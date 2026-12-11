use std::collections::{hash_map::Entry, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{watch, Mutex as AsyncMutex};

use super::*;
use crate::api::chat_completion::{
    group_directive_draft, pace_group_bubbles, GroupPieceKind, GroupProvider, MAX_IMAGE_BASE64_CHARS,
    MAX_REQUEST_BASE64_BYTES, MEMORY_READ_BUDGET,
};
use crate::api::provider_config::{all_character_cards_snapshot, is_image_provider_ready_internal, CharacterCardDto};
use crate::background_inbox::unique_id;
use crate::living_timeline::{group_wake_live, group_wake_plan, is_late_night, is_sleeping, read_live, resolve_local_clock, CharacterCondition, LiveCharacterState, LocalClock};
use crate::memory::{now_ms, DbResult, RecallQuery};
use crate::request_tasks;

const REPLY_DEADLINE: Duration = Duration::from_secs(65);
const SUPERSEDED: &str = "群聊回合已更新";
const PEER_CUE: &str = "刚才那位群友提到你了，直接接住话头。";

#[flutter_rust_bridge::frb(ignore)]
struct Activity {
    writer: Mutex<HashMap<ReplyKey, DraftSlot>>,
    draining: Mutex<HashMap<ReplyKey, DraftSlot>>,
    planning: AsyncMutex<()>,
    changes: watch::Sender<()>,
}

impl Default for Activity {
    #[flutter_rust_bridge::frb(ignore)]
    fn default() -> Self {
        Self {
            writer: Mutex::new(HashMap::new()),
            draining: Mutex::new(HashMap::new()),
            planning: AsyncMutex::new(()),
            changes: watch::channel(()).0,
        }
    }
}

fn activity(store: &Store, group: &str) -> Arc<Activity> {
    type GroupKey = (PathBuf, String);
    static GROUPS: LazyLock<Mutex<HashMap<GroupKey, Arc<Activity>>>> =
        LazyLock::new(Default::default);
    let mut groups = GROUPS.lock().expect("group activity");
    groups.retain(|_, state| {
        Arc::strong_count(state) > 1 || state.writer.try_lock().is_ok_and(|drafts| !drafts.is_empty())
    });
    groups
        .entry((store.data_dir().to_owned(), group.to_owned()))
        .or_default()
        .clone()
}

fn dto(status: GroupReplyStatus) -> GroupReplyResultDto {
    GroupReplyResultDto {
        status,
        messages: Vec::new(),
        reaction_message: None,
        observer_reactions: Vec::new(),
    }
}

pub(super) fn clear(store: &Store, group: &str, delete: bool) -> Result<(), String> {
    let activity = activity(store, group);
    let mut draft = activity.writer.lock().expect("group writer");
    store
        .write_with(|tx| storage::clear(tx, group, delete))
        .map_err(|e| e.to_string())?;
    draft.clear();
    activity.draining.lock().expect("group draining").clear();
    activity.changes.send_replace(());
    if delete {
        store.clear_expression_cooldown(crate::memory::ExpressionScope::Group, group);
    }
    proactive::wake_changed(store, group);
    crate::stickers::clear_group_media(store.data_dir(), group).map_err(|e| e.to_string())
}

fn mutate_group(
    store: &Store, group: &str, run: impl FnOnce() -> DbResult<GroupMutationDto>,
) -> DbResult<GroupMutationDto> {
    let activity = activity(store, group);
    let mut draft = activity.writer.lock().expect("group writer");
    let result = run()?;
    if result.event.is_some() {
        draft.clear();
        activity.draining.lock().expect("group draining").clear();
        activity.changes.send_replace(());
        proactive::wake_changed(store, group);
    }
    Ok(result)
}

pub(super) fn update_group(store: &Store, group: &str, name: String, announcement: String, offset: i32) -> DbResult<GroupMutationDto> {
    mutate_group(store, group, || storage::update_with_event(store, group, name, announcement, Some(offset)))
}

pub(super) fn add_members(store: &Store, group: &str, members: Vec<GroupMemberInput>, offset: i32) -> DbResult<GroupMutationDto> {
    mutate_group(store, group, || storage::add_members(store, group, members, Some(offset)))
}

pub(super) fn remove_members(store: &Store, group: &str, cards: Vec<String>, offset: i32) -> DbResult<GroupMutationDto> {
    // A leave notice is informational. Existing slots check membership at
    // their next publication and the remaining participants can continue.
    storage::remove_members(store, group, &cards, Some(offset))
}

pub(super) fn pat(store: &Store, group: &str, card: &str, offset: i32) -> DbResult<GroupMessageDto> {
    let activity = activity(store, group);
    let mut draft = activity.writer.lock().expect("group writer");
    let row = storage::pat(store, group, card, offset)?;
    draft.clear();
    activity.draining.lock().expect("group draining").clear();
    activity.changes.send_replace(());
    proactive::wake_changed(store, group);
    Ok(row)
}

pub(super) fn apply_reaction(
    store: &Store, group: &str, turn: &str, reaction: GroupReactionDto, request: Option<u32>,
) -> DbResult<Option<GroupMessageDto>> {
    store.write(request, |tx| storage::apply_reaction(tx, group, turn, reaction))
}

struct Context {
    details: GroupDetailsDto,
    user: GroupMessageDto,
    quote: Option<GroupMessageDto>,
    clock: LocalClock,
    merged_ids: Vec<String>,
    frames: usize,
    event: Option<social::Event>,
}

fn batch_rows(
    db: &rusqlite::Connection,
    group: &str,
    turn: &str,
    user: &GroupMessageDto,
    earlier: &[String],
) -> DbResult<Vec<GroupMessageDto>> {
    let ids: BTreeSet<_> = earlier.iter().collect();
    let mut messages = Vec::new();
    for id in ids {
        if let Some(row) = storage::mergeable_user_message(db, group, turn, user.position, id)? {
            messages.push(row);
        }
    }
    messages.sort_unstable_by_key(|row| row.position);
    Ok(messages)
}

fn combined_user(user: &GroupMessageDto, earlier: &[GroupMessageDto]) -> GroupMessageDto {
    let mut combined = user.clone();
    if !earlier.is_empty() {
        let remaining = 8_000usize.saturating_sub(user.content.chars().count() + 1);
        let prior = earlier
            .iter()
            .map(|row| row.content.as_str())
            .filter(|content| !content.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let suffix_start = prior
            .char_indices()
            .rev()
            .nth(remaining.saturating_sub(1))
            .map_or(0, |(index, _)| index);
        if remaining > 0 && !prior.is_empty() {
            combined.content = [&prior[suffix_start..], &user.content]
                .into_iter()
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
        }
        let mut mentions: BTreeSet<_> = user.mentioned_card_ids.iter().cloned().collect();
        for row in earlier.iter().rev() {
            mentions.extend(row.mentioned_card_ids.iter().cloned());
            combined.is_mention_all |= row.is_mention_all;
            combined.photo_count = (combined.photo_count + row.photo_count).min(6);
            if combined.sticker.is_none() {
                combined.sticker = row.sticker.clone();
                combined.sticker_id = row.sticker_id.clone();
                combined.sticker_desc = row.sticker_desc.clone();
            }
            if combined.reply_to_message_id.is_none() {
                combined.reply_to_message_id = row.reply_to_message_id.clone();
            }
        }
        combined.mentioned_card_ids = mentions.into_iter().collect();
    }
    combined
}

fn context(
    db: &rusqlite::Connection,
    group: &str,
    turn: &storage::ActiveTurn,
    at: i64,
    earlier: &[String],
) -> DbResult<Context> {
    let user = storage::message(db, group, &turn.user_id)?.ok_or(SUPERSEDED)?;
    let event = storage::event_for(db, group, &turn.user_id)?;
    let earlier = if event.is_none() { batch_rows(db, group, &turn.id, &user, earlier)? } else { vec![] };
    let frames = earlier
        .iter()
        .chain([&user])
        .filter(|row| {
            row.sticker.is_some() && row.sticker_desc.as_deref().is_none_or(str::is_empty)
        })
        .count();
    let user = combined_user(&user, &earlier);
    let quote = user
        .reply_to_message_id
        .as_deref()
        .map(|id| storage::message(db, group, id))
        .transpose()?
        .flatten()
        .filter(|message| !message.recalled && !message.is_system_event);
    let clock = resolve_local_clock(at, user.local_offset_minutes);
    Ok(Context {
        details: storage::details(db, group)?,
        user,
        quote,
        clock,
        merged_ids: earlier.into_iter().map(|row| row.message_id).collect(),
        frames,
        event,
    })
}

fn live_today(
    db: &rusqlite::Connection,
    card: &str,
    clock: &LocalClock,
) -> DbResult<Option<LiveCharacterState>> {
    Ok(read_live(db, card)?.filter(|live| live.local_date == clock.local_date))
}

fn condition_for(live: Option<&LiveCharacterState>, clock: &LocalClock, at: i64) -> (CharacterCondition, bool) {
    let condition = live.map_or_else(|| director::clock_condition(clock.minute_of_day), |live| live.condition_at(at));
    let awake = live.map_or_else(
        || !is_late_night(clock.minute_of_day),
        |state| !is_sleeping(&state.activity),
    );
    (condition, awake)
}

fn reply_live(
    db: &rusqlite::Connection, card: &CharacterCardDto, at: i64, offset: i32,
) -> DbResult<LiveCharacterState> {
    let plan = group_wake_plan(db, card, at, offset)?;
    group_wake_live(db, card, &plan, at, offset)
}

fn away_status(condition: CharacterCondition, awake: bool) -> Option<&'static str> {
    (!director::is_online(condition, awake)).then_some(if awake { "忙碌" } else { "睡眠中" })
}

pub(super) fn prioritize_mention(
    store: &Store, group: &str, turn: &str, actor: &str, request: u32,
) -> DbResult<Option<GroupSpeakerPlanDto>> {
    let activity = activity(store, group);
    let drafts = activity.writer.lock().expect("group writer");
    let at = now_ms();
    store.write(Some(request), |tx| {
        promote_mention(tx, group, turn, actor, at, |card, clock| {
            if drafts.contains_key(&ReplyKey::new(turn, card)) {
                return Ok(false);
            }
            let live = live_today(tx, card, clock)?;
            let (condition, awake) = condition_for(live.as_ref(), clock, at);
            Ok(GroupProvider::configured(card).is_some() && director::is_online(condition, awake))
        })
    })
}

fn promote_mention(
    db: &rusqlite::Connection, group: &str, turn: &str, actor: &str, at: i64,
    available: impl Fn(&str, &LocalClock) -> DbResult<bool>,
) -> DbResult<Option<GroupSpeakerPlanDto>> {
    let Some(mut active) = storage::active(db, group)?.filter(|active| active.id == turn) else { return Ok(None); };
    let completed = |id: &str| active.completed.iter().any(|(card, _)| card == id);
    if !active.completed.iter().any(|(card, status)| card == actor && *status == GroupReplyStatus::Sent) {
        return Ok(None);
    }
    let Some(mut plan) = active.plan.take().filter(|plan| !plan.self_followup) else { return Ok(None); };
    let next = plan.speakers.iter().position(|speaker| !completed(&speaker.card_id)).unwrap_or(plan.speakers.len());
    if active.mention_hops != 0
        && plan.speakers.get(next).is_none_or(|speaker| speaker.after_card_id.as_deref() != Some(actor))
    {
        return Ok(None);
    }
    let prior = storage::replies(db, group, turn, actor)?;
    let context = context(db, group, &active, at, plan.merged_user_message_ids.as_deref().unwrap_or_default())?;
    let mentioned = prior.iter().filter(|row| !row.recalled)
        .flat_map(|row| social::peer_targets(row, actor, &context.details));
    let anchor = &context.user;
    let clock = &context.clock;
    let current_targets = &anchor.mentioned_card_ids;
    let quote_card = context.quote.as_ref().and_then(|quote| quote.sender_card_id.as_deref());
    let explicit = !current_targets.is_empty() || quote_card.is_some();
    // Explicit human pings for this wave retain priority over a peer nudge.
    if !anchor.is_system_event && plan.speakers.get(next).is_some_and(|step| {
        current_targets.contains(&step.card_id) || quote_card == Some(&step.card_id)
            || plan.addressed_card_ids.as_deref().is_some_and(|ids| ids.contains(&step.card_id))
    }) { return Ok(None); }

    let restrained = is_late_night(clock.minute_of_day)
        || storage::recent_count(db, group, at - director::DENSITY_WINDOW_MS)? >= 12;
    let max_speakers = if anchor.is_system_event || explicit || anchor.is_mention_all {
        plan.speakers.len()
    } else if plan.hot || director::visual(anchor) || director::hot_text(&anchor.content) && !director::quiet_text(&anchor.content) {
        if restrained { 3 } else { 4 }
    } else if restrained || director::quiet_text(&anchor.content) {
        1
    } else { 2 };

    let mut checked = BTreeSet::new();
    let mut pick = None;
    for target in mentioned {
        if target == actor || !checked.insert(target) || completed(target) {
            continue;
        }
        let position = plan.speakers.iter().position(|speaker| speaker.card_id == target);
        if position == Some(next) && plan.speakers[next].after_card_id.as_deref() == Some(actor)
            && plan.late_lurker.as_deref() != Some(target)
        {
            return Ok(Some(plan.speakers[next].clone()));
        }
        if active.mention_hops != 0 {
            continue;
        }
        let Some(member) = context.details.members.iter().find(|member| member.card_id == target) else { continue; };
        if position.is_none() && (plan.speakers.len() >= max_speakers
            || member.last_spoke_at_ms.is_some_and(|last| at.saturating_sub(last) < 20_000))
            || current_targets.contains(&member.card_id) || quote_card == Some(target)
            || plan.addressed_card_ids.as_deref().is_some_and(|ids| ids.contains(&member.card_id))
            || !available(target, clock)?
        {
            continue;
        }
        if let Some(reaction) = plan.reactions.iter().find(|reaction| reaction.card_id == target) {
            let id = reaction.message_id.as_deref().unwrap_or(&anchor.message_id);
            if storage::message(db, group, id)?.is_some_and(|row| {
                row.reactions.iter().any(|reaction| reaction.card_id == target)
            }) {
                continue;
            }
        }
        pick = Some((target, position));
        break;
    }
    let Some((target, position)) = pick else { return Ok(None); };
    let mut speaker = position.map(|position| plan.speakers.remove(position)).unwrap_or(GroupSpeakerPlanDto {
        card_id: target.into(), after_card_id: None, wave: GroupReplyWave::First,
        not_before_ms: at, brief: true, intent: String::new(),
    });
    speaker.after_card_id = Some(actor.into());
    speaker.not_before_ms = at + 800 + (director::hash((turn, target)) % 700) as i64;
    speaker.wave = GroupReplyWave::First;
    speaker.intent.insert_str(0, PEER_CUE);
    plan.speakers.insert(next, speaker.clone());
    plan.reactions.retain(|reaction| reaction.card_id != target);
    if plan.late_lurker.as_deref() == Some(target) {
        plan.late_lurker = None;
    }
    db.execute(
        "UPDATE group_active_turns SET plan_json=?2,mention_hops=mention_hops+1 WHERE group_id=?1",
        rusqlite::params![group, serde_json::to_string(&plan)?],
    )?;
    Ok(Some(speaker))
}

fn begin(
    store: &Store,
    group: &str,
    activity: &Activity,
    input: GroupUserMessageInput,
) -> DbResult<(
    storage::ActiveTurn,
    GroupMessageDto,
    watch::Receiver<()>,
    bool,
)> {
    let mut draft = activity.writer.lock().expect("group writer");
    let (turn, appended, message) = store.write_with(|db| {
        let (turn, appended) = storage::begin(
            db,
            group,
            input,
            |mut media| {
                let descriptions = crate::stickers::descriptions(db, vec![media.sha256.clone()])?;
                if let Some(description) = descriptions.into_iter().flatten().next() {
                    media.description = Some(description);
                }
                crate::stickers::archive_group(media, store.data_dir(), group, true)
            },
            now_ms(),
        )?;
        let message = storage::message(db, group, &turn.user_id)?.ok_or(SUPERSEDED)?;
        Ok((turn, appended, message))
    })?;
    if appended {
        let mut draining = activity.draining.lock().expect("group draining");
        draining.clear();
        for (key, slot) in draft.drain() {
            if matches!(slot, DraftSlot::Ready(_)) {
                draining.insert(key, slot);
            }
        }
        activity.changes.send_replace(());
        proactive::wake_changed(store, group);
    }
    Ok((turn, message, activity.changes.subscribe(), appended))
}

#[cfg(test)]
pub(super) fn append(
    store: &Store,
    group: &str,
    input: GroupUserMessageInput,
) -> DbResult<GroupMessageDto> {
    let (_, message, _, _) = begin(store, group, &activity(store, group), input)?;
    Ok(message)
}

pub(super) async fn append_and_observe(
    store: Store,
    group: String,
    input: GroupUserMessageInput,
) -> Result<GroupMessageDto, String> {
    let activity = activity(&store, &group);
    let (_, row, _, appended) = {
        let store = store.clone();
        let group = group.clone();
        tokio::task::spawn_blocking(move || begin(&store, &group, &activity, input))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?
    };
    if appended {
        observe_sticker(&store, &group, &row);
        observe_photo(&store, &group, &row);
    }
    Ok(row)
}

pub(super) async fn plan(
    store: Store,
    group: String,
    input: GroupUserMessageInput,
) -> Result<GroupTurnPlanDto, String> {
    let activity = activity(&store, &group);
    let (turn, row, mut reset, appended) = {
        let activity = activity.clone();
        let store = store.clone();
        let group = group.clone();
        tokio::task::spawn_blocking(move || begin(&store, &group, &activity, input))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?
    };
    if appended {
        observe_sticker(&store, &group, &row);
        observe_photo(&store, &group, &row);
    }
    if let Some(plan) = turn.plan {
        return Ok(plan);
    }
    tokio::select! {
        biased;
        _ = reset.changed() => Err(SUPERSEDED.into()),
        result = prepare_plan(&store, &group, &activity, &turn.id, Vec::new(), false, None) =>
            result.map(|scheduled| scheduled.plan),
    }
}

pub(super) async fn schedule(
    store: Store,
    group: String,
    user_message: String,
    earlier: Vec<String>,
    interrupted_mid_wave: bool,
    request: u32,
) -> Result<GroupScheduledTurnDto, String> {
    request_tasks::run(Some(request), async {
        let activity = activity(&store, &group);
        let (turn, mut reset) = {
            let _writer = activity.writer.lock().expect("group writer");
            let active = store
                .read_with(|db| storage::active(db, &group))
                .map_err(|e| e.to_string())?
                .filter(|active| active.user_id == user_message)
                .ok_or(SUPERSEDED)?;
            (active, activity.changes.subscribe())
        };
        tokio::select! {
            biased;
            _ = reset.changed() => Err(SUPERSEDED.into()),
            result = prepare_plan(
                &store,
                &group,
                &activity,
                &turn.id,
                earlier,
                interrupted_mid_wave,
                Some(request),
            ) => result,
        }
    })
    .await
    .ok_or_else(|| SUPERSEDED.to_owned())?
}

async fn prepare_plan(
    store: &Store,
    group: &str,
    activity: &Activity,
    turn_id: &str,
    earlier: Vec<String>,
    interrupted_mid_wave: bool,
    request: Option<u32>,
) -> Result<GroupScheduledTurnDto, String> {
    // Only callers of the same turn can reach the provider together. A second
    // request for that user message uses the first caller's persisted result.
    let _slot = activity.planning.lock().await;
    let at = now_ms();
    let result = store
        .read_with(|db| {
            let tx = db.unchecked_transaction()?;
            let active = storage::active(&tx, group)?
                .filter(|state| state.id == turn_id)
                .ok_or(SUPERSEDED)?;
            if let Some(plan) = active.plan {
                let user_message =
                    storage::message(&tx, group, &active.user_id)?.ok_or(SUPERSEDED)?;
                return Ok(Err(GroupScheduledTurnDto { plan, user_message }));
            }
            let context = context(&tx, group, &active, at, &earlier)?;
            let history = storage::page(&tx, group, None, 12)?;
            let relations = storage::director_relations(&tx, group)?;
            let weights = social::activity_weights(&tx, group, at)?;
            let eligible = context
                .details
                .members
                .iter()
                .map(|member| {
                    let live = live_today(&tx, &member.card_id, &context.clock)?;
                    let (condition, awake) = condition_for(live.as_ref(), &context.clock, at);
                    Ok((GroupProvider::configured(&member.card_id), condition, awake,
                        weights.get(&member.card_id).copied().unwrap_or_default()))
                })
                .collect::<DbResult<Vec<_>>>()?;
            let density = storage::recent_count(&tx, group, at - director::DENSITY_WINDOW_MS)?
                .saturating_sub(1);
            Ok(Ok((context, history, relations, eligible, density)))
        })
        .map_err(|e| e.to_string())?;
    let (context, history, relations, eligible, density) = match result {
        Ok(data) => data,
        Err(saved) => return Ok(saved),
    };
    let selection = director::Preselection::new(
        director::TurnContext {
            turn_id,
            user: &context.user,
            quote: context.quote.as_ref(),
            history: &history,
            relations: &relations,
            now: at,
            minute: context.clock.minute_of_day,
            density,
            event: context.event,
            sticker_requested: images::prefers_library_sticker(&context.user),
        },
        context.details.members.iter().zip(eligible.iter()).map(
            |(member, (provider, condition, awake, weight))| director::Eligible {
                member,
                condition: *condition,
                configured: provider.is_some(),
                awake: *awake,
                social_weight: *weight,
                can_image: is_image_provider_ready_internal(&member.card_id),
            },
        ),
    );
    let provider = eligible.iter().find_map(|(provider, ..)| provider.as_ref());
    let mut plan = selection
        .schedule(director::DEADLINE, async |system, input| match provider {
            Some(provider) => provider.direct(system, input).await,
            None => None,
        })
        .await;
    plan.merged_user_message_ids = (!context.merged_ids.is_empty()).then_some(context.merged_ids);
    plan.interrupted_mid_wave = interrupted_mid_wave;
    let _writer = activity.writer.lock().expect("group writer");
    store
        .write(request, |tx| {
            let plan = storage::set_plan(tx, group, plan)?;
            let user_message =
                storage::message(tx, group, &plan.user_message_id)?.ok_or(SUPERSEDED)?;
            Ok(GroupScheduledTurnDto { plan, user_message })
        })
        .map_err(|e| e.to_string())
}

struct Slot {
    active: storage::ActiveTurn,
    plan: GroupSpeakerPlanDto,
    start_at: i64,
    sticker_budget: u32,
    bubbles: usize,
}

fn read_slot(
    db: &rusqlite::Connection,
    group: &str,
    turn: &str,
    card: &str,
    serial: bool,
) -> DbResult<Result<Slot, GroupReplyResultDto>> {
    let Some(active) = storage::active(db, group)?.filter(|active| active.id == turn) else {
        return Ok(Err(dto(GroupReplyStatus::Superseded)));
    };
    let plan = active.plan.as_ref().ok_or("群聊尚未完成排片")?;
    let Some((index, speaker)) = plan
        .speakers
        .iter()
        .enumerate()
        .find(|(_, step)| step.card_id == card)
    else {
        return Err("角色不在本轮排片中".into());
    };
    if let Some((_, status)) = active
        .completed
        .iter()
        .find(|(completed, _)| completed == card)
    {
        return Ok(Err(GroupReplyResultDto {
            status: *status,
            messages: storage::replies(db, group, turn, card)?,
            reaction_message: None,
            observer_reactions: Vec::new(),
        }));
    }
    let completed = |id: &str| active.completed.iter().any(|(card, _)| card == id);
    if speaker.after_card_id.as_deref().is_some_and(|after| !completed(after))
        || (serial || speaker.wave == GroupReplyWave::Later)
            && plan.speakers[..index].iter().any(|earlier| !completed(&earlier.card_id))
    {
        return Ok(Err(dto(GroupReplyStatus::Waiting)));
    }
    let mut start_at = speaker.not_before_ms;
    if let Some(previous) = serial.then(|| active.completed.last()).flatten()
        .and_then(|(card, status)| (*status == GroupReplyStatus::Sent).then_some(card))
    {
        let last: Option<i64> = db.query_row(
            "SELECT max(sent_at_ms) FROM group_messages WHERE group_id=?1 AND turn_id=?2 AND sender_card_id=?3",
            rusqlite::params![group, turn, previous], |row| row.get(0),
        )?;
        if let Some(last) = last {
            start_at = start_at.max(last + 850);
        }
    }
    let sticker_budget = plan.ai_sticker_budget;
    let bubbles = match (speaker.brief, plan.speakers.len()) {
        (true, _) => 1,
        (false, 1) => 3,
        (false, _) => 2,
    };
    let speaker = speaker.clone();
    Ok(Ok(Slot {
        active,
        plan: speaker,
        start_at,
        sticker_budget,
        bubbles,
    }))
}

pub(super) async fn generate(
    store: Store,
    group: String,
    turn: String,
    card: String,
    current_photos: Vec<ChatImageInput>,
) -> Result<GroupReplyResultDto, String> {
    // The G2 entry point still publishes the whole slot. G3 schedules these
    // same increments in the app engine.
    let prepared = prepare(
        store.clone(),
        group.clone(),
        turn.clone(),
        card.clone(),
        current_photos,
        None,
    )
    .await?;
    let mut result = dto(prepared.status);
    if prepared.completed {
        result.messages = prepared.messages;
        return Ok(result);
    }
    for index in prepared.next_message_index as usize..prepared.messages.len().max(1) {
        let item = deliver(
            store.clone(),
            group.clone(),
            turn.clone(),
            card.clone(),
            index,
            false,
            false,
            None,
        )
        .await?;
        result.status = item.status;
        result.messages.extend(item.messages);
        result.reaction_message = item.reaction_message.or(result.reaction_message);
        result.observer_reactions.extend(item.observer_reactions);
        if matches!(
            item.status,
            GroupReplyStatus::Superseded | GroupReplyStatus::Waiting
        ) {
            break;
        }
    }
    if result.status == GroupReplyStatus::Sent {
        if let Some(reaction) = prepared.pending_reaction {
            result.reaction_message = apply_reaction(&store, &group, &turn, reaction, None).map_err(|e| e.to_string())?;
        }
    }
    Ok(result)
}

pub(super) async fn prepare(
    store: Store,
    group: String,
    turn: String,
    card: String,
    current_photos: Vec<ChatImageInput>,
    request: Option<u32>,
) -> Result<GroupPreparedReplyDto, String> {
    request_tasks::run(request, async {
        let activity = activity(&store, &group);
        let mut reset = activity.changes.subscribe();
        tokio::select! {
            biased;
            _ = reset.changed() => Ok(superseded_draft()),
            result = prepare_current(&store, &group, &turn, &card, current_photos, &activity, request) =>
                result.map_err(|e| e.to_string()),
        }
    }).await.unwrap_or_else(|| Ok(superseded_draft()))
}

pub(super) async fn prepare_followup(
    store: Store,
    group: String,
    turn: String,
    card: String,
    request: Option<u32>,
) -> Result<GroupPreparedReplyDto, String> {
    request_tasks::run(request, async {
        let activity = activity(&store, &group);
        let followup_turn_id = format!("{turn}:followup");
        let reset = {
            let _writer = activity.writer.lock().expect("group writer");
            let ready = store
                .write(request, |db| {
                    let Some(active) = storage::active(db, &group)?
                        .filter(|active| active.id == turn)
                    else {
                        return Ok(false);
                    };
                    let Some(old_plan) = active.plan.as_ref().filter(|p| !p.self_followup)
                    else {
                        return Ok(false);
                    };
                    if !active
                        .completed
                        .iter()
                        .any(|(c, status)| c == &card && *status == GroupReplyStatus::Sent)
                        || !storage::is_member(db, &group, &card)?
                        || GroupProvider::configured(&card).is_none()
                    {
                        return Ok(false);
                    }
                    let followup_plan = GroupTurnPlanDto {
                        turn_id: followup_turn_id.clone(),
                        user_message_id: old_plan.user_message_id.clone(),
                        mode: GroupTurnMode::Respond,
                        hot: false,
                        speakers: vec![GroupSpeakerPlanDto {
                            card_id: card.clone(),
                            after_card_id: None,
                            wave: GroupReplyWave::First,
                            not_before_ms: now_ms(),
                            brief: false,
                            intent: "把你刚才留话头或预告的内容自然补完这一步。".into(),
                        }],
                        reactions: Vec::new(),
                        late_lurker: None,
                        ai_sticker_budget: 0,
                        merged_user_message_ids: old_plan.merged_user_message_ids.clone(),
                        image_attempts: old_plan.image_attempts.clone(),
                        image_speakers: None,
                        addressed_card_ids: None,
                        interrupted_mid_wave: false,
                        self_followup: true,
                    };
                    db.execute(
                        "UPDATE group_active_turns SET turn_id=?2,plan_json=?3,completed_json='[]'
                         WHERE group_id=?1 AND turn_id=?4",
                        rusqlite::params![
                            &group,
                            &followup_turn_id,
                            serde_json::to_string(&followup_plan)?,
                            &turn,
                        ],
                    )?;
                    Ok(true)
                })
                .map_err(|e| e.to_string())?;
            if !ready {
                return Ok(superseded_draft());
            }
            activity.changes.subscribe()
        };
        let mut reset = reset;
        tokio::select! {
            biased;
            _ = reset.changed() => Ok(superseded_draft()),
            result = prepare_current(&store, &group, &followup_turn_id, &card, Vec::new(), &activity, request) =>
                result.map_err(|e| e.to_string()),
        }
    })
    .await
    .unwrap_or_else(|| Ok(superseded_draft()))
}

fn finished_draft(result: GroupReplyResultDto) -> GroupPreparedReplyDto {
    GroupPreparedReplyDto {
        next_message_index: result.messages.len() as u32,
        status: result.status,
        messages: result.messages,
        completed: !matches!(result.status, GroupReplyStatus::Waiting),
        attention: ReplyAttention::Regular,
        rhythm: ReplyTypingRhythm::Steady,
        pending_reaction: None,
        image: None,
        followup: false,
    }
}

fn superseded_draft() -> GroupPreparedReplyDto {
    finished_draft(dto(GroupReplyStatus::Superseded))
}

#[derive(PartialEq, Eq, Hash)]
struct ReplyKey {
    turn: String,
    card: String,
}

impl ReplyKey {
    fn new(turn: &str, card: &str) -> Self {
        Self { turn: turn.into(), card: card.into() }
    }
}

enum DraftSlot {
    Loading(watch::Receiver<()>),
    Ready(GroupPreparedReplyDto),
}

/// The claim signals duplicate callers when preparation ends, including when
/// a canceled HTTP future is dropped. Other cards never wait on this claim.
struct DraftClaim<'a> {
    activity: &'a Activity,
    key: ReplyKey,
    _loading: watch::Sender<()>,
}

impl Drop for DraftClaim<'_> {
    fn drop(&mut self) {
        let mut drafts = self.activity.writer.lock().expect("group writer");
        if let Entry::Occupied(entry) = drafts.entry(ReplyKey::new(&self.key.turn, &self.key.card)) {
            if matches!(entry.get(), DraftSlot::Loading(_)) {
                entry.remove();
            }
        }
    }
}

fn group_recall_query(
    text: &str,
    context: &Context,
    after: &[GroupMessageDto],
    history: &[GroupMessageDto],
    at: i64,
) -> RecallQuery {
    let fragment = |row: &GroupMessageDto| {
        let text = crate::stickers::without_captions(&row.content);
        storage::bounded(&[text.as_ref(), row.photo_desc.as_deref().unwrap_or_default()].join(" "), 260)
    };
    let peer = after.iter().map(fragment).collect::<Vec<_>>().join("\n");
    let quote = context.quote.as_ref().filter(|quoted| !after.iter().any(|row| row.message_id == quoted.message_id));
    let nearby = history.iter().rev().filter(|row| {
        row.position < context.user.position && !row.recalled && !row.is_system_event
            && !context.merged_ids.contains(&row.message_id)
            && quote.is_none_or(|quote| quote.message_id != row.message_id)
            && context.user.sent_at_ms.saturating_sub(row.sent_at_ms)
                < crate::api::chat_completion::CHAT_SEPARATOR_GAP.num_milliseconds()
    });
    let current = [text, context.user.photo_desc.as_deref().unwrap_or_default()].join(" ");
    let fragments = std::iter::once(current)
        .chain((!peer.trim().is_empty()).then_some(peer))
        .chain(quote.into_iter().chain(nearby).map(fragment).filter(|text| !text.is_empty()))
        .take(crate::memory::RECENT_QUERY_MESSAGES).collect::<Vec<_>>();
    RecallQuery::new(false, fragments.iter().map(|text| (text.as_str(), None)))
        .with_current_text(text, chrono::FixedOffset::east_opt(context.user.local_offset_minutes * 60), at)
}

async fn prepare_current(
    store: &Store,
    group: &str,
    turn: &str,
    card: &str,
    current_photos: Vec<ChatImageInput>,
    activity: &Activity,
    request: Option<u32>,
) -> DbResult<GroupPreparedReplyDto> {
    let (mut slot, delivered, claim) = loop {
        let mut wait = {
            let mut drafts = activity.writer.lock().expect("group writer");
            let (slot, delivered) = store.read_with(|db| {
                let tx = db.unchecked_transaction()?;
                let slot = read_slot(&tx, group, turn, card, request.is_none())?;
                Ok((slot, storage::replies(&tx, group, turn, card)?))
            })?;
            let slot = match slot {
                Ok(slot) => slot,
                Err(result) => return Ok(finished_draft(result)),
            };
            match drafts.entry(ReplyKey::new(turn, card)) {
                Entry::Occupied(entry) => match entry.get() {
                    DraftSlot::Ready(existing) => return Ok(existing.clone()),
                    DraftSlot::Loading(wait) => wait.clone(),
                },
                Entry::Vacant(entry) => {
                    let (_loading, receiver) = watch::channel(());
                    entry.insert(DraftSlot::Loading(receiver));
                    break (slot, delivered, DraftClaim { activity, key: ReplyKey::new(turn, card), _loading });
                }
            }
        };
        // Closing the claim wakes callers to read its result or take over.
        let _closed = wait.changed().await;
    };
    // A process restart can lose a draft after its first bubble is delivered.
    // Finish that slot without asking the model to repeat the published part.
    if !delivered.is_empty() {
        return finish_empty(
            store,
            group,
            turn,
            card,
            activity,
            request,
            GroupReplyStatus::Sent,
        );
    }
    if request.is_none() {
        // Legacy G2 callers still rely on Rust honoring plan timing.
        let delay = slot.start_at.saturating_sub(now_ms()).max(0);
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay as u64)).await;
        }
    }
    let at = now_ms();
    let Some((context, window, after, persona, condition, live, away_members, sticker_allowed, sticker_labels, recall_allowed)) = store.read_with(|db| {
        let tx = db.unchecked_transaction()?;
        if !storage::active(&tx, group)?.is_some_and(|active| active.id == turn)
            || !storage::is_member(&tx, group, card)?
        {
            return Ok(None);
        }
        let Some(persona) = all_character_cards_snapshot()
            .into_iter()
            .find(|member| member.id == card)
        else {
            return Ok(None);
        };
        let mut after = match &slot.plan.after_card_id {
            Some(card) => storage::replies(&tx, group, turn, card)?,
            None => Vec::new(),
        };
        after.retain(|row| !row.recalled);
        if after.is_empty() {
            slot.plan.after_card_id = None;
            if let Some(intent) = slot.plan.intent.strip_prefix(PEER_CUE) {
                slot.plan.intent = if intent.is_empty() { director::BRIEF_SPEAKER_INTENT } else { intent }.into();
            }
        }
        let merged = slot
            .active
            .plan
            .as_ref()
            .and_then(|plan| plan.merged_user_message_ids.as_deref())
            .unwrap_or_default();
        let context = context(&tx, group, &slot.active, at, merged)?;
        let window = storage::prompt_window(&tx, group)?;
        let live = reply_live(&tx, &persona, at, context.user.local_offset_minutes)?;
        let condition = live.condition_at(at);
        let mut away_members = Vec::new();
        for member in &context.details.members {
            if member.card_id == card {
                continue;
            }
            let member_live = live_today(&tx, &member.card_id, &context.clock)?;
            let (member_cond, member_awake) = condition_for(member_live.as_ref(), &context.clock, at);
            if let Some(status) = away_status(member_cond, member_awake) {
                away_members.push(formatter::AwayMember { name: member.nickname.clone(), status });
            }
        }
        let (used, _) = storage::sticker_context(&tx, group, turn, false)?;
        let sticker_allowed = used < slot.sticker_budget && crate::stickers::ready(&tx)?;
        let sticker_labels = if sticker_allowed { crate::stickers::label_summary(&tx)? } else { vec![] };
        let recall_allowed = !slot.active.plan.as_ref().expect("planned slot").self_followup
            && context.event.is_none() && !slot.plan.brief
            && slot.active.plan.as_ref().expect("planned slot").speakers[0].card_id == card
            && crate::proactive_engine::secure_random_u64().is_multiple_of(45)
            && !storage::recent_recall(&tx, group, at - 60 * 60_000)?;
        Ok(Some((context, window, after, persona, condition, live, away_members, sticker_allowed, sticker_labels, recall_allowed)))
    })?
    else {
        return finish_empty(
            store,
            group,
            turn,
            card,
            activity,
            request,
            GroupReplyStatus::Failed,
        );
    };
    let Some(provider) = GroupProvider::configured(card) else {
        return finish_empty(
            store,
            group,
            turn,
            card,
            activity,
            request,
            GroupReplyStatus::Failed,
        );
    };
    let mut bytes = 0usize;
    let recent_window_photos: u32 = context
        .quote
        .iter()
        .filter(|q| !q.recalled)
        .map(|q| q.photo_count)
        .sum::<u32>()
        + window
            .messages
            .iter()
            .rev()
            .take(6)
            .filter(|m| !m.recalled && m.message_id != context.user.message_id)
            .map(|m| m.photo_count)
            .sum::<u32>();
    let mut photos_left = (context.user.photo_count + recent_window_photos).min(6);
    let mut frames_left = context.frames;
    let photos = current_photos
        .into_iter()
        .filter(|photo| {
            let size = photo.base64_data.len();
            if size == 0 || size > MAX_IMAGE_BASE64_CHARS || bytes + size > MAX_REQUEST_BASE64_BYTES
            {
                return false;
            }
            let available = if photo.is_sticker == Some(true) {
                if frames_left == 0 {
                    false
                } else {
                    frames_left -= 1;
                    true
                }
            } else if photos_left == 0 {
                false
            } else {
                photos_left -= 1;
                true
            };
            if available {
                bytes += size;
            }
            available
        })
        .take(6)
        .collect();
    let memory = {
        let store = store.clone();
        let group = group.to_owned();
        let card = card.to_owned();
        let today = context.clock.local_date.clone();
        let text = crate::stickers::without_captions(&context.user.content).into_owned();
        let query = group_recall_query(&text, &context, &after, &window.messages, at);
        let deadline = Instant::now() + MEMORY_READ_BUDGET;
        let mut read = tokio::task::spawn_blocking(move || {
            store.read_with_deadline(deadline, |db| {
                let tx = db.unchecked_transaction()?;
                let mut memory = storage::social_context(&tx, &group, &card, &today, &query)?;
                memory.expressions = store.select_expressions(
                    &tx,
                    crate::memory::ExpressionScope::Group,
                    &group,
                    &text,
                )?;
                Ok(memory)
            })
        });
        match tokio::time::timeout_at(deadline.into(), &mut read).await {
            Ok(Ok(Ok(memory))) => memory,
            _ => {
                read.abort();
                Default::default()
            }
        }
    };
    let plan_ref = slot.active.plan.as_ref().expect("active speaker has a plan");
    let image_policy = images::ImagePolicy::from_turn(&context.user, plan_ref.image_speakers.as_deref());
    let prefers_sticker = image_policy.prefers_library_sticker();
    let image = image_policy.permission(
        card,
        is_image_provider_ready_internal(card),
        context.user.is_system_event,
        request.is_some(),
        plan_ref.image_attempts.as_deref().unwrap_or_default(),
    );
    let prompt = formatter::format(
        &persona,
        &context.details,
        &window.messages,
        formatter::Current {
            speaker: &slot.plan,
            search_user_id: Some(&context.user.message_id),
            local_offset_minutes: context.user.local_offset_minutes,
            is_system_event: context.user.is_system_event,
            quoted: context.quote.as_ref(),
            after: &after,
            now: at,
            live: Some(&live),
            condition,
            sticker_allowed,
            sticker_labels: &sticker_labels,
            sticker_requested: sticker_allowed && prefers_sticker,
            image,
            recall_allowed,
            photos,
            bubbles: slot.bubbles,
            memory,
            recent_threads: &window.recent_threads,
            addressed_card_ids: plan_ref.addressed_card_ids.as_deref().unwrap_or(&[]),
            merged_user_message_ids: plan_ref.merged_user_message_ids.as_deref().unwrap_or(&[]),
            away_members: &away_members,
            interrupted_mid_wave: plan_ref.interrupted_mid_wave,
            self_followup: plan_ref.self_followup,
        },
    );
    let Some(raw) = provider
        .reply(group, card, &prompt.system, prompt.turns, &prompt.tail, &prompt.search_turns, REPLY_DEADLINE)
        .await
    else {
        return finish_empty(
            store,
            group,
            turn,
            card,
            activity,
            request,
            GroupReplyStatus::Failed,
        );
    };
    let persona_reply = formatter::clean_reply(&raw, &persona, &context.details);
    let mut parsed = group_directive_draft(&persona_reply);
    let state_update = parsed.take_state_update();
    let remember_notes = parsed.take_remember_notes();
    let requested_followup = parsed.take_followup();
    let (draft, stored) = {
        let mut pending = activity.writer.lock().expect("group writer");
        let current = store.read_with(|db| read_slot(db, group, turn, card, request.is_none()))?;
        let current = match current {
            Ok(slot) => slot,
            Err(existing) => return Ok(finished_draft(existing)),
        };
        let plan = current.active.plan.as_ref().expect("planned slot");
        let candidate = match parsed.take_sticker_query().filter(|_| sticker_allowed) {
            Some(query) if !request_tasks::cancelled(request) => {
                let (used, mut excluded, styles) = store.read_with(|db| {
                    let allow_repeat = slot.sticker_budget == 3 && director::sticker_duel(&context.user);
                    let (used, excluded) = storage::sticker_context(db, group, turn, allow_repeat)?;
                    Ok((used, excluded, social::style_weights(db, group, card, at)?))
                })?;
                // Count prepared stickers until their individual bubbles land.
                let reserved = pending.values().filter_map(|entry| match entry {
                    DraftSlot::Ready(draft) => Some(draft),
                    DraftSlot::Loading(_) => None,
                }).flat_map(|draft| draft.messages.iter().skip(draft.next_message_index as usize))
                    .filter_map(|row| row.sticker_id.clone()).collect::<Vec<_>>();
                if used as usize + reserved.len() < slot.sticker_budget as usize {
                    excluded.extend(reserved);
                    crate::stickers::retrieve_with_style(store, &persona, &query, &excluded, &styles)?
                } else {
                    None
                }
            }
            _ => None,
        };
        let nickname = context
            .details
            .members
            .iter()
            .find(|member| member.card_id == card)
            .map(|member| &member.nickname)
            .ok_or("群成员已移除")?;
        let reaction = parsed.reaction(&prompt.quote_ids);
        let image_allowed = matches!(image, Some(formatter::ImagePermission::Allowed | formatter::ImagePermission::Requested))
            && images::ImagePolicy::from_turn(&context.user, plan.image_speakers.as_deref())
                .allowed_for(card, plan.image_attempts.as_deref().unwrap_or_default());
        let quote_candidates: Vec<&GroupMessageDto> =
            window.messages.iter().chain(context.quote.as_ref()).collect();
        let mut pieces = parsed.pieces(candidate.is_some(), image_allowed, &prompt.quote_ids, recall_allowed);
        pieces.retain_mut(|piece| {
            if piece.is_text() {
                let own_cleaned = formatter::clean_own_label(
                    &piece.content,
                    [nickname, &persona.name, &persona.remark_name],
                );
                let (quote_cleaned, inline_quote) =
                    formatter::strip_inline_quote_prefix(&own_cleaned);
                if piece.reply_to.is_none() {
                    if let Some((who, excerpt)) = inline_quote {
                        piece.reply_to = formatter::resolve_inline_quote_target(
                            &who,
                            &excerpt,
                            &prompt.quote_ids,
                            &quote_candidates,
                            &context.details,
                        );
                    }
                }
                piece.content =
                    social::unwrap_bracketed_mentions(&quote_cleaned, card, &context.details);
            }
            !piece.is_text() || !piece.content.is_empty()
        });
        pace_group_bubbles(&mut pieces, |text| {
            social::mention_ranges(text, card, &context.details)
        });
        if !plan.self_followup
            && !context.user.is_system_event
            && !pieces.iter().any(|piece| piece.recalled)
        {
            if let Ok(roll) = ring::rand::generate::<[u8; 1]>(&ring::rand::SystemRandom::new()) {
                let mut blocked: Vec<&str> = context
                    .details
                    .members
                    .iter()
                    .map(|member| member.nickname.as_str())
                    .collect();
                blocked.extend([
                    persona.name.as_str(),
                    persona.remark_name.as_str(),
                    context.details.effective_user_name.as_str(),
                ]);
                crate::api::chat_completion::maybe_apply_group_typo(
                    group,
                    &context.user.content,
                    &blocked,
                    &mut pieces,
                    roll.expose()[0],
                );
            }
        }
        let pending_reaction = reaction.and_then(|(emoji, target)| {
            let id = target.as_ref().into_iter().chain(pieces.iter().filter_map(|piece| piece.reply_to.as_ref()))
                .find(|target| window.messages.iter().chain(context.quote.as_ref()).any(|row| row.message_id == **target && row.sender_card_id.as_deref() != Some(card)))
                .cloned().or_else(|| (!context.user.is_system_event).then(|| context.user.message_id.clone()))?;
            Some(GroupReactionDto { card_id: card.into(), emoji, message_id: Some(id) })
        });
        if pieces.is_empty() && pending_reaction.is_none() {
            drop(pending);
            return finish_empty(
                store,
                group,
                turn,
                card,
                activity,
                request,
                GroupReplyStatus::Silent,
            );
        }
        let mut image = None;
        let messages: Vec<GroupMessageDto> = pieces
            .into_iter()
            .enumerate()
            .map(|(index, piece)| {
                let (media, photo_count, photo_desc) = match piece.kind {
                    GroupPieceKind::Text => (None, 0, None),
                    GroupPieceKind::Sticker => (candidate.clone(), 0, None),
                    GroupPieceKind::Image(directive) => {
                        let desc = (!directive.prompt.trim().is_empty())
                            .then(|| storage::bounded(directive.prompt.trim(), 160));
                        image = Some(GroupReplyImageDto { message_index: index as u32, directive });
                        (None, 1, desc)
                    }
                };
                let tags = if piece.recalled { vec![] } else { social::mentions(&piece.content, card, &context.details) };
                GroupMessageDto {
                    position: 0,
                    message_id: unique_id("group_msg"),
                    sender_card_id: Some(card.to_owned()),
                    sender_name: nickname.clone(),
                    content: piece.content,
                    mentioned_card_ids: social::mentioned_cards(&tags),
                    is_mention_all: false,
                    is_system_event: false,
                    mentions_user: tags.iter().any(|tag| tag.is_user),
                    mention_tags: (!tags.is_empty()).then_some(tags),
                    reactions: Vec::new(),
                    sticker_id: media.as_ref().and_then(|media| media.sticker_id.clone()),
                    sticker_desc: media.as_ref().and_then(|media| media.description.clone()),
                    sticker: media,
                    photo_count,
                    photo_desc,
                    reply_to_message_id: piece.reply_to,
                    sent_at_ms: 0,
                    local_date: String::new(),
                    local_offset_minutes: context.user.local_offset_minutes,
                    recalled: piece.recalled,
                }
            })
            .collect();
        let followup = !plan.self_followup && !messages.is_empty() && requested_followup;
        let draft = GroupPreparedReplyDto {
            status: GroupReplyStatus::Sent,
            messages,
            next_message_index: 0,
            completed: false,
            attention: condition.attention(),
            rhythm: ReplyTypingRhythm::Steady,
            pending_reaction,
            image,
            followup,
        };
        if draft.image.is_some() {
            // Book the attempt before handing the draft to Flutter. The next
            // speaker (or a restarted process) sees the same spent budget.
            store.write(request, |db| storage::reserve_image(db, group, plan, card))?;
        }
        let stored = request_tasks::commit_if_active(request, || {
            *pending.get_mut(&claim.key).expect("claimed reply slot") = DraftSlot::Ready(draft.clone());
        });
        (draft, stored)
    };
    if stored.is_some() && (state_update.is_some() || !remember_notes.is_empty()) {
        let store = store.clone();
        let group = group.to_owned();
        let persona = persona.clone();
        let user = context.user.clone();
        let recent_context = window
            .messages
            .iter()
            .rev()
            .take(6)
            .filter(|m| !m.recalled && !m.is_system_event)
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .chain(std::iter::once(user.content.as_str()))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let _ = tokio::task::spawn_blocking(move || {
            apply_reply_side_effects(
                &store,
                &group,
                &persona,
                &user,
                &recent_context,
                state_update,
                remember_notes,
                at,
                request,
            );
        })
        .await;
    }
    Ok(if stored.is_some() {
        draft
    } else {
        superseded_draft()
    })
}

fn complete(
    db: &rusqlite::Connection,
    group: &str,
    turn: &mut storage::ActiveTurn,
    card: &str,
    status: GroupReplyStatus,
) -> DbResult<()> {
    if let Some(observation) = match status {
        GroupReplyStatus::Sent => Some(0.64),
        GroupReplyStatus::Silent => Some(0.43),
        _ => None,
    } {
        social::record_participation(db, group, card, now_ms(), observation)?;
    }
    turn.completed.push((card.into(), status));
    storage::set_completed(db, group, turn)
}

fn finish_empty(
    store: &Store,
    group: &str,
    turn: &str,
    card: &str,
    activity: &Activity,
    request: Option<u32>,
    status: GroupReplyStatus,
) -> DbResult<GroupPreparedReplyDto> {
    let _writer = activity.writer.lock().expect("group writer");
    store.write(request, |tx| {
        let mut slot = match read_slot(tx, group, turn, card, request.is_none())? {
            Ok(slot) => slot,
            Err(result) => return Ok(finished_draft(result)),
        };
        complete(tx, group, &mut slot.active, card, status)?;
        Ok(finished_draft(dto(status)))
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn deliver(
    store: Store,
    group: String,
    turn: String,
    card: String,
    index: usize,
    image_saved: bool,
    graceful: bool,
    request: Option<u32>,
) -> Result<GroupReplyResultDto, String> {
    let runtime = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        // The archive needs the transaction's actual outcome to decide file
        // ownership. Store::write still orders the commit against cancellation.
        let result = commit_due(&store, &group, &turn, &card, index, image_saved, graceful, request);
        let cancelled = request_tasks::cancelled(request);
        if let Some(id) = request {
            request_tasks::cancel(id);
        }
        let result = match result {
            Err(_) if cancelled => return Ok(dto(GroupReplyStatus::Superseded)),
            result => result.map_err(|error| error.to_string())?,
        };
        if let Some(row) = result.new_row.as_ref() {
            let _runtime = runtime.enter();
            observe_sticker(&store, &group, row);
        }
        Ok(result.reply)
    })
    .await
    .map_err(|e| e.to_string())?
}

struct CommittedReply {
    reply: GroupReplyResultDto,
    new_row: Option<GroupMessageDto>,
}

#[allow(clippy::too_many_arguments)]
fn commit_due(
    store: &Store,
    group: &str,
    turn: &str,
    card: &str,
    index: usize,
    image_saved: bool,
    graceful: bool,
    request: Option<u32>,
) -> DbResult<CommittedReply> {
    let activity = activity(store, group);
    let key = ReplyKey::new(turn, card);
    let mut pending = activity.writer.lock().expect("group writer");
    let has_active_draft = matches!(pending.get(&key), Some(DraftSlot::Ready(_)));
    if !has_active_draft && graceful {
        drop(pending);
        let draining_draft = {
            let mut draining = activity.draining.lock().expect("group draining");
            match draining.remove(&key) {
                Some(DraftSlot::Ready(draft)) => Some(draft),
                _ => None,
            }
        };
        let Some(draft) = draining_draft else {
            return Ok(CommittedReply {
                reply: dto(GroupReplyStatus::Superseded),
                new_row: None,
            });
        };
        if draft.next_message_index as usize != index {
            return Ok(CommittedReply {
                reply: dto(GroupReplyStatus::Superseded),
                new_row: None,
            });
        }
        let Some(target) = draft.messages.get(index) else {
            return Ok(CommittedReply {
                reply: dto(GroupReplyStatus::Superseded),
                new_row: None,
            });
        };
        if target.photo_count != 0 && !image_saved {
            return Ok(CommittedReply {
                reply: dto(GroupReplyStatus::Failed),
                new_row: None,
            });
        }
        let row = target.clone();
        let new_row = store.write(request, |db| {
            let Some(nickname) = storage::member_name(db, group, card)? else {
                return Ok(None);
            };
            publish_row(store, db, group, turn, card, nickname, row)
        })?;
        let mut reply = dto(GroupReplyStatus::Sent);
        reply.messages.extend(new_row.clone());
        return Ok(CommittedReply { reply, new_row });
    }
    let prepared = pending.get_mut(&key).and_then(|entry| match entry {
        DraftSlot::Ready(draft) => Some(draft),
        DraftSlot::Loading(_) => None,
    });
    let result = store.write(request, |db| {
        let mut slot = match read_slot(db, group, turn, card, false)? {
            Ok(slot) => slot,
            Err(mut existing) => {
                // A retry can return the committed last bubble without re-publishing it.
                if existing.status == GroupReplyStatus::Sent {
                    existing.messages = existing
                        .messages
                        .into_iter()
                        .nth(index)
                        .into_iter()
                        .collect();
                }
                return Ok((existing, None, false, false));
            }
        };
        let Some(prepared) = prepared.as_deref() else {
            return Ok((dto(GroupReplyStatus::Waiting), None, false, false));
        };
        let next = prepared.next_message_index as usize;
        if index > next || index >= prepared.messages.len().max(1) {
            return Ok((dto(GroupReplyStatus::Waiting), None, false, false));
        }
        let target = prepared.messages.get(index);
        if index < next {
            let mut result = dto(GroupReplyStatus::Sent);
            if let Some(row) = target {
                result
                    .messages
                    .extend(storage::message(db, group, &row.message_id)?);
            }
            return Ok((result, None, false, false));
        }
        let Some(nickname) = storage::member_name(db, group, card)? else {
            complete(db, group, &mut slot.active, card, GroupReplyStatus::Failed)?;
            return Ok((dto(GroupReplyStatus::Failed), None, true, false));
        };
        if target.is_some_and(|row| row.photo_count != 0) && !image_saved {
            // The remaining pieces were authored to follow the image. Finish
            // this speaker here and let the next member see what actually landed.
            let status = if storage::replies(db, group, turn, card)?.is_empty() {
                GroupReplyStatus::Failed
            } else {
                GroupReplyStatus::Sent
            };
            complete(db, group, &mut slot.active, card, status)?;
            return Ok((dto(GroupReplyStatus::Failed), None, true, false));
        }
        let new_row = target
            .cloned()
            .map(|row| publish_row(store, db, group, &slot.active.id, &slot.plan.card_id, nickname, row))
            .transpose()?
            .flatten();
        let last = index + 1 >= prepared.messages.len();
        let mut result = dto(GroupReplyStatus::Sent);
        if let Some(row) = &new_row {
            result.observer_reactions = observe_reply(db, group, &mut slot.active, row, |card, clock| {
                let live = live_today(db, card, clock)?;
                let (condition, awake) = condition_for(live.as_ref(), clock, row.sent_at_ms);
                Ok(director::is_online(condition, awake) && GroupProvider::configured(card).is_some())
            })?;
        }
        result.messages.extend(new_row.clone());
        if last {
            let reaction_pending = if let Some(reaction) = &prepared.pending_reaction {
                storage::record_pending_reaction(db, group, &mut slot.active, reaction.clone())?
            } else { false };
            if !reaction_pending && storage::replies(db, group, turn, card)?.is_empty()
            {
                result.status = GroupReplyStatus::Silent;
            }
            complete(db, group, &mut slot.active, card, result.status)?;
        }
        Ok((result, new_row, last, true))
    })?;
    let (reply, new_row, finished, advanced) = result;
    if finished {
        pending.remove(&key);
    } else if advanced {
        prepared.expect("published draft").next_message_index += 1;
    }
    Ok(CommittedReply { reply, new_row })
}

fn observe_reply(
    db: &rusqlite::Connection,
    group: &str,
    active: &mut storage::ActiveTurn,
    row: &GroupMessageDto,
    online: impl Fn(&str, &LocalClock) -> DbResult<bool>,
) -> DbResult<Vec<GroupReactionDto>> {
    if row.recalled {
        return Ok(vec![]);
    }
    let plan = active.plan.as_ref().expect("committed speaker's plan");
    let user = storage::message(db, group, &active.user_id)?.ok_or(SUPERSEDED)?;
    if user.is_system_event {
        return Ok(vec![]);
    }
    let earlier = batch_rows(db, group, &active.id, &user, plan.merged_user_message_ids.as_deref().unwrap_or_default())?;
    let actor = row.sender_card_id.as_deref().expect("published role message");
    let prior = storage::replies(db, group, &active.id, actor)?;
    let previous = prior.iter().rev().skip(1).find(|row| !row.recalled);
    let Some(emoji) = director::observer_emoji(
        &combined_user(&user, &earlier).content,
        previous.map_or("", |row| &row.content),
        row,
    ) else { return Ok(vec![]); };
    let speaks = |id: &str| plan.speakers.iter().any(|speaker| speaker.card_id == id);
    // The director runs before these messages exist. A reaction planned by a
    // nonspeaker on a message in this turn uses the observer budget.
    for reaction in plan.reactions.iter().filter(|reaction| !speaks(&reaction.card_id)) {
        if let Some(message) = &reaction.message_id {
            if storage::turn_reply(db, group, &active.id, message)?.is_some() {
                return Ok(vec![]);
            }
        }
    }
    let at = row.sent_at_ms;
    let clock = resolve_local_clock(at, row.local_offset_minutes);
    let details = storage::details(db, group)?;
    let addressed: BTreeSet<_> = social::peer_targets(row, actor, &details).collect();
    let mut members = details.members.iter().filter(|member| {
        !speaks(&member.card_id) && !addressed.contains(member.card_id.as_str())
            && plan.reactions.iter().all(|reaction| reaction.card_id != member.card_id)
    }).collect::<Vec<_>>();
    members.sort_by_key(|member| {
        // Vary who reacts without putting the same roster order on every turn.
        director::hash((&active.id, &member.card_id))
    });
    let budget = if director::hash(&active.id).is_multiple_of(4) { 2 } else { 1 };
    let mut observers = Vec::new();
    for member in members {
        if online(&member.card_id, &clock)? {
            observers.push(GroupReactionDto {
                card_id: member.card_id.clone(),
                emoji: emoji.into(),
                message_id: Some(row.message_id.clone()),
            });
            if observers.len() == budget {
                break;
            }
        }
    }
    if !observers.is_empty() {
        storage::record_reactions(db, group, active, observers.iter().cloned())?;
    }
    Ok(observers)
}

fn publish_row(
    store: &Store,
    db: &rusqlite::Connection,
    group: &str,
    turn_id: &str,
    card_id: &str,
    nickname: String,
    mut row: GroupMessageDto,
) -> DbResult<Option<GroupMessageDto>> {
    let at = now_ms();
    if !archive_ai_sticker(store, db, group, card_id, &mut row, at)? {
        return Ok(None);
    }
    row.sender_name = nickname;
    row.sent_at_ms = at;
    row.local_date = resolve_local_clock(at, row.local_offset_minutes).local_date;
    Ok(Some(storage::insert(db, group, turn_id, row)?))
}

pub(super) fn archive_ai_sticker(
    store: &Store, db: &rusqlite::Connection, group: &str, card: &str,
    row: &mut GroupMessageDto, at: i64,
) -> DbResult<bool> {
    if let Some(candidate) = row.sticker.take() {
        let id = row.sticker_id.as_deref().ok_or("表情包缺少标识")?;
        let still_in_library = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM stickers WHERE sticker_id=?1 AND library_scope='ai')",
            [id],
            |row| row.get::<_, bool>(0),
        )?;
        if !still_in_library {
            return Ok(false);
        }
        match crate::stickers::archive_group(candidate, store.data_dir(), group, false) {
            Ok(archived) => row.sticker = Some(archived),
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
            {
                return Ok(false)
            }
            Err(error) => return Err(error),
        }
        crate::stickers::record_delivery(db, card, id, at)?;
    }
    Ok(true)
}

pub(super) fn observe_sticker(store: &Store, group: &str, row: &GroupMessageDto) {
    if row.sticker.is_some() && !row.recalled {
        crate::stickers::schedule_group(store.clone(), group.to_owned(), row.message_id.clone());
    }
}

pub(super) fn observe_photo(store: &Store, group: &str, row: &GroupMessageDto) {
    if row.sender_card_id.is_some()
        || row.photo_count == 0
        || row.photo_desc.is_some()
        || row.recalled
    {
        return;
    }
    let store = store.clone();
    let group = group.to_owned();
    let message_id = row.message_id.clone();
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    handle.spawn(async move {
        let Ok(Ok(Some((encoded, cards)))) = tokio::task::spawn_blocking({
            let store = store.clone();
            let group = group.clone();
            let message_id = message_id.clone();
            move || -> DbResult<Option<((&'static str, String), Vec<String>)>> {
                let media_dir = store
                    .data_dir()
                    .with_file_name("luna_group_media")
                    .join(&group)
                    .join(&message_id);
                let manifest = std::fs::read_to_string(media_dir.join("photos.json")).ok();
                let Some(manifest) = manifest else {
                    return Ok(None);
                };
                #[derive(serde::Deserialize)]
                struct Entry {
                    file: String,
                }
                let Ok(entries) = serde_json::from_str::<Vec<Entry>>(&manifest) else {
                    return Ok(None);
                };
                let Some(leaf) = entries.into_iter().next().map(|e| e.file) else {
                    return Ok(None);
                };
                let safe = crate::background_inbox::sanitize_path_segment(&leaf);
                let Ok(bytes) = std::fs::read(media_dir.join(safe)) else {
                    return Ok(None);
                };
                let Ok(encoded) = crate::api::image_generation::encode_downloaded_image(
                    bytes.as_slice(),
                    bytes.len(),
                ) else {
                    return Ok(None);
                };
                let cards = store.read_with(|db| {
                    Ok(storage::details(db, &group)?
                        .members
                        .into_iter()
                        .map(|m| m.card_id)
                        .collect::<Vec<_>>())
                })?;
                Ok(Some((encoded, cards)))
            }
        })
        .await
        else {
            return;
        };
        let (mime, base64) = encoded;
        for card_id in cards {
            let Some(provider) = crate::api::chat_completion::sticker_vision_provider(&card_id)
            else {
                continue;
            };
            if let Ok(Some(desc)) = provider.describe_photo(&mime, &base64).await {
                let _ = tokio::task::spawn_blocking(move || {
                    store.write_with(|db| storage::set_photo_desc(db, &group, &message_id, &desc))
                })
                .await;
                break;
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_reply_side_effects(
    store: &Store,
    group: &str,
    persona: &crate::api::provider_config::CharacterCardDto,
    user: &GroupMessageDto,
    recent_context: &str,
    state_update: Option<crate::living_timeline::ScheduleMutationCue>,
    remember_notes: Vec<crate::memory::RememberNote>,
    at: i64,
    request: Option<u32>,
) {
    if let Some(cue) = state_update {
        let _ = crate::living_timeline::apply_reactive_replan(
            store,
            persona,
            at,
            user.local_offset_minutes,
            Some(&cue),
            crate::living_timeline::PlanSource::ChatMutation,
            request,
        );
    }
    if !remember_notes.is_empty() && !user.is_system_event {
        let today = resolve_local_clock(at, user.local_offset_minutes).local_date;
        let scope = format!("group:{group}");
        let _ = store.remember_in_scope(
            &persona.id,
            remember_notes,
            &scope,
            Some((group, &user.message_id)),
            recent_context,
            &today,
            at,
            request,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::group_chat::tests::{message, seed, Temp};

    #[test]
    fn normal_group_reply_keeps_a_dm_replan_private_and_distinguishes_busy_from_sleep() {
        use crate::living_timeline::{apply_reactive_replan, Availability, PlanSource, ScheduleMutationCue};

        let temp = Temp::new();
        let store = Store::at(&temp.0).unwrap();
        let at = 1_797_012_000_000;
        let clock = resolve_local_clock(at, 0);
        assert!(!is_late_night(clock.minute_of_day));
        let card = CharacterCardDto { id: "card_0".into(), ..Default::default() };
        let cue = ScheduleMutationCue::from_directive("私密地点A|私密活动B|私密余韵C|busy|low|reflective").unwrap();
        apply_reactive_replan(&store, &card, at, 0, Some(&cue), PlanSource::ChatMutation, None)
            .unwrap().unwrap();
        store.read_with(|db| {
            let dm = live_today(db, &card.id, &clock)?.unwrap();
            assert_eq!(dm.source, PlanSource::ChatMutation);
            assert_eq!(dm.location, cue.location);
            assert_eq!(dm.activity, cue.activity);
            assert_eq!(dm.mood_at(at), cue.mood);
            assert!(dm.emotion_strength(at) > 0);
            let (condition, awake) = condition_for(Some(&dm), &clock, at);
            assert_eq!(condition.availability, Availability::Busy);
            assert!(awake);
            assert_eq!(away_status(condition, awake), Some("忙碌"));

            let group = reply_live(db, &card, at, 0)?;
            assert!(!group.location.is_empty() && !group.activity.is_empty());
            assert_ne!(group.location, dm.location);
            assert_ne!(group.activity, dm.activity);
            assert!(!group.mood_at(at).contains(&cue.mood));
            assert_eq!(group.condition_at(at), condition);
            assert_eq!(group.emotion_strength(at), 0);
            assert_eq!(read_live(db, &card.id)?, Some(dm.clone()));

            let mut sleep = dm;
            for activity in ["午睡中", "刚睡着", "熟睡", "night, ASLEEP"] {
                sleep.activity = activity.into();
                let (condition, awake) = condition_for(Some(&sleep), &clock, at);
                assert_eq!(away_status(condition, awake), Some("睡眠中"));
            }
            sleep.activity = "working on the sleepiness survey".into();
            assert!(condition_for(Some(&sleep), &clock, at).1);
            let (condition, awake) = condition_for(None, &clock, at);
            assert!(away_status(condition, awake).is_none());
            Ok(())
        }).unwrap();
    }

    fn input(id: &str, text: &str) -> GroupUserMessageInput {
        GroupUserMessageInput {
            message_id: id.into(),
            sender_name: "我".into(),
            content: text.into(),
            mentioned_card_ids: Vec::new(),
            is_mention_all: false,
            sticker: None,
            photo_count: 0,
            reply_to_message_id: None,
            local_offset_minutes: 540,
        }
    }

    fn slots(store: &Store, user: &str, cards: &[&str]) -> GroupTurnPlanDto {
        store
            .write_with(|db| {
                let active = storage::active(db, "group_test")?.unwrap();
                storage::set_plan(
                    db,
                    "group_test",
                    GroupTurnPlanDto {
                        turn_id: active.id,
                        user_message_id: user.into(),
                        mode: GroupTurnMode::Respond,
                        hot: false,
                        speakers: cards
                            .iter()
                            .map(|&card| GroupSpeakerPlanDto {
                                card_id: card.into(),
                                after_card_id: None,
                                wave: GroupReplyWave::First,
                                not_before_ms: now_ms(),
                                brief: false,
                                intent: String::new(),
                            })
                            .collect(),
                        reactions: Vec::new(),
                        late_lurker: None,
                        ai_sticker_budget: 1,
                        merged_user_message_ids: None,
                        image_attempts: None,
                        image_speakers: None,
                        addressed_card_ids: None,
                        interrupted_mid_wave: false,
                        self_followup: false,
                    },
                )
            })
            .unwrap()
    }

    fn draft(messages: Vec<GroupMessageDto>) -> GroupPreparedReplyDto {
        GroupPreparedReplyDto {
            status: GroupReplyStatus::Sent,
            messages,
            next_message_index: 0,
            completed: false,
            attention: ReplyAttention::Regular,
            rhythm: ReplyTypingRhythm::Steady,
            pending_reaction: None,
            image: None,
            followup: false,
        }
    }

    #[tokio::test]
    async fn group_image_commit_requires_archive_and_records_the_picture_for_peers() {
        let temp = Temp::new();
        let store = Store::at(&temp.0).unwrap();
        store.write_with(|db| seed(db)).unwrap();
        let group = "group_test";
        let card = "card_0";
        for (ask, photo, saved) in [("first-ask", "missing-image", false), ("second-ask", "saved-image", true)] {
            append(&store, group, input(ask, "发张图")).unwrap();
            let plan = slots(&store, ask, &[card]);
            assert!(serde_json::to_value(&plan).unwrap().get("image_attempts").is_none());
            store.write_with(|db| storage::reserve_image(db, group, &plan, card)).unwrap();
            let active = store.read_with(|db| storage::active(db, group)).unwrap().unwrap();
            assert_eq!(active.plan.unwrap().image_attempts.unwrap(), [card]);

            let groups = activity(&store, group);
            let mut row = message(photo, Some(card), "晚晚", "");
            row.reply_to_message_id = Some(ask.into());
            row.photo_count = 1;
            groups.writer.lock().unwrap().insert(
                ReplyKey::new(&plan.turn_id, card),
                DraftSlot::Ready(GroupPreparedReplyDto {
                    status: GroupReplyStatus::Sent,
                    messages: vec![row],
                    next_message_index: 0,
                    completed: false,
                    attention: ReplyAttention::Regular,
                    rhythm: ReplyTypingRhythm::Steady,
                    pending_reaction: None,
                    image: Some(GroupReplyImageDto {
                        message_index: 0,
                        directive: ImageGenDirectiveDto { prompt: "blue cat".into(), is_gif: false, use_img2img: false },
                    }),
                    followup: false,
                }),
            );
            let delivered = deliver(store.clone(), group.into(), plan.turn_id, card.into(), 0, saved, false, None).await.unwrap();
            let archived = store.read_with(|db| storage::message(db, group, photo)).unwrap();
            if saved {
                let archived = archived.unwrap();
                assert_eq!(delivered.messages.as_slice(), std::slice::from_ref(&archived));
                assert_eq!(archived.reply_to_message_id.as_deref(), Some(ask));
                let peer = formatter::history("card_1", &[archived]);
                assert!(peer[0].content.contains("晚晚]: [图片]"));
                let reacted = store.write_with(|db| {
                    storage::set_reaction(db, group, photo, &GroupReactionDto {
                        card_id: "card_1".into(), emoji: "👍".into(), message_id: Some(photo.into()),
                    })?;
                    storage::message(db, group, photo)
                }).unwrap().unwrap();
                assert_eq!(reacted.reactions[0].emoji, "👍");
            } else {
                assert_eq!(delivered.status, GroupReplyStatus::Failed);
                assert!(archived.is_none());
            }
        }
    }

    #[tokio::test]
    async fn active_event_interrupts_an_old_turn_and_a_new_user_message_replaces_it() {
        let temp = Temp::new();
        let store = Store::at(&temp.0).unwrap();
        store.write_with(|db| seed(db)).unwrap();
        let group = "group_test";
        append(&store, group, input("ask", "在忙吗")).unwrap();
        let old = slots(&store, "ask", &["card_0"]);
        let state = activity(&store, group);
        let mut revision = state.changes.subscribe();
        let event = pat(&store, group, "card_0", 540).unwrap();
        assert!(revision.has_changed().unwrap());
        revision.borrow_and_update();
        assert!(store.read_with(|db| read_slot(db, group, &old.turn_id, "card_0", false)).unwrap().is_err());
        let active = store.read_with(|db| storage::active(db, group)).unwrap().unwrap();
        assert_eq!(active.user_id, event.message_id);
        assert!(active.plan.is_none());
        append(&store, group, input("interrupt", "先等一等")).unwrap();
        assert!(revision.has_changed().unwrap());
        assert!(schedule(store.clone(), group.into(), event.message_id, vec![], false, request_tasks::start()).await.is_err());
    }

    #[test]
    fn peer_pings_promote_once_within_budget_and_skip_cooled_members() {
        let temp = Temp::new();
        let store = Store::at(&temp.0).unwrap();
        let group = "group_test";
        store.write_with(|db| {
            seed(db)?;
            for (id, nickname) in [(2, "青梅"), (3, "松果")] {
                db.execute("INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
                    VALUES(?1,?2,?3,'',1)", rusqlite::params![group, format!("card_{id}"), nickname])?;
            }
            Ok(())
        }).unwrap();
        append(&store, group, input("hot", "笑死了，这是谁干的")).unwrap();
        let plan = slots(&store, "hot", &["card_0", "card_1"]);
        let noon = 1_796_698_800_000;
        store.write_with(|db| {
            let turn = &plan.turn_id;
            let person = |db, card: &str, target: &str| -> DbResult<()> {
                let mut row = message(card, Some(card), card, "顺口点名");
                row.mentioned_card_ids.push(target.into());
                storage::insert(db, group, turn, row)?;
                let mut active = storage::active(db, group)?.unwrap();
                complete(db, group, &mut active, card, GroupReplyStatus::Sent)
            };
            let mut first = message("first", Some("card_0"), "晚晚", "@松果 看这里。青梅，你把杯子藏哪了？");
            first.mentioned_card_ids = vec!["card_3".into()];
            storage::insert(db, group, turn, first)?;
            db.execute("UPDATE chat_group_members SET last_spoke_at_ms=?1 WHERE card_id='card_3'", [noon - 10_000])?;
            let mut active = storage::active(db, group)?.unwrap();
            complete(db, group, &mut active, "card_0", GroupReplyStatus::Sent)?;
            assert!(promote_mention(db, group, turn, "card_0", noon, |_, _| Ok(false))?.is_none());
            let first = promote_mention(db, group, turn, "card_0", noon, |_, _| Ok(true))?.unwrap();
            assert_eq!(first.card_id, "card_2");
            assert_eq!(first.after_card_id.as_deref(), Some("card_0"));
            assert!(read_slot(db, group, turn, "card_2", false)?.is_ok());
            assert_eq!(promote_mention(db, group, turn, "card_0", noon, |_, _| Ok(true))?.unwrap(), first);
            person(db, "card_2", "card_3")?;
            assert!(promote_mention(db, group, turn, "card_2", noon + 30_000, |_, _| Ok(true))?.is_none());
            let active = storage::active(db, group)?.unwrap();
            assert_eq!(active.mention_hops, 1);
            assert_eq!(active.plan.unwrap().speakers.len(), 3);
            Ok(())
        }).unwrap();
    }

    #[test]
    fn short_group_followup_recalls_recent_topic_explicit_quote_and_peer_anchor() {
        let temp = Temp::new();
        let store = Store::at(&temp.0).unwrap();
        let group = "group_test";
        let at = 1_796_698_800_000;
        store.write_with(|db| {
            seed(db)?;
            let mut quoted = message("quoted", Some("card_1"), "群友1", "黄铜罗盘");
            quoted.sent_at_ms = at - 3_600_000;
            let mut stale = message("stale", None, "我", "橡木抽屉");
            stale.sent_at_ms = at - 3_600_000;
            let mut nearby = message("nearby", None, "我", "青瓷茶壶");
            nearby.sent_at_ms = at - 5_000;
            for row in [quoted, stale, nearby] {
                storage::insert(db, group, "old", row)?;
            }
            let mut hidden = message("recalled", Some("card_1"), "群友1", "银色怀表");
            hidden.sent_at_ms = at - 4_000;
            hidden.recalled = true;
            storage::insert(db, group, "old", hidden)?;
            let mut ask = input("follow", "后来呢？");
            ask.reply_to_message_id = Some("quoted".into());
            let (active, _) = storage::begin(db, group, ask, Ok, at)?;
            let context = context(db, group, &active, at, &[])?;
            let mut peer = message("peer", Some("card_1"), "群友1", "琉璃灯罩");
            peer.sent_at_ms = at + 1;
            let peer = storage::insert(db, group, &active.id, peer)?;
            let history = storage::page(db, group, None, 20)?;
            let today = &context.clock.local_date;
            db.execute("INSERT INTO role_memory(card_id) VALUES('card_0')", [])?;
            for (id, topic) in [("quote", "黄铜罗盘"), ("recent", "青瓷茶壶"), ("peer", "琉璃灯罩"),
                ("stale", "橡木抽屉"), ("recalled", "银色怀表")]
            {
                db.execute(
                    "INSERT INTO memories(card_id,note_id,source_scope,content,normalized,terms,topic,
                     kind,origin,importance,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
                     VALUES('card_0',?1,'group:group_test',?2,?2,?3,?4,0,0,5,?5,?5,?5,?6,?6)",
                    rusqlite::params![id, topic, crate::memory::terms::index(&[topic]), id, at - 86_400_000, today],
                )?;
            }
            let text = &context.user.content;
            let observations = |query: &RecallQuery| -> DbResult<Vec<String>> {
                Ok(crate::memory::group_dialogue_context(db, "card_0", group, today, query)?.observations)
            };
            assert!(observations(&RecallQuery::new(false, [(text.as_str(), None)]).with_current_text(text, None, at))?.is_empty());
            let without_peer = observations(&group_recall_query(text, &context, &[], &history, at + 2))?;
            assert!(without_peer.iter().any(|item| item.contains("黄铜罗盘")));
            assert!(without_peer.iter().any(|item| item.contains("青瓷茶壶")));
            assert!(!without_peer.iter().any(|item| item.contains("琉璃灯罩")));
            let with_peer = observations(&group_recall_query(text, &context, &[peer], &history, at + 2))?;
            assert!(with_peer.first().is_some_and(|item| item.contains("琉璃灯罩")));
            assert!(with_peer.iter().any(|item| item.contains("黄铜罗盘")));
            assert!(!with_peer.iter().any(|item| item.contains("橡木抽屉") || item.contains("银色怀表")));
            Ok(())
        }).unwrap();
    }

    #[tokio::test]
    async fn independent_drafts_interleave_while_dependent_slot_waits_for_its_actor() {
        let temp = Temp::new();
        let store = Store::at(&temp.0).unwrap();
        let group = "group_test";
        store.write_with(|db| {
            seed(db)?;
            db.execute("INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
                VALUES('group_test','card_2','青梅','',1)", [])?;
            Ok(())
        }).unwrap();
        append(&store, group, input("ask", "群友们看看")).unwrap();
        let mut plan = slots(&store, "ask", &["card_0", "card_1", "card_2"]);
        plan.speakers[1].after_card_id = Some("card_0".into());
        store.write_with(|db| {
            db.execute("UPDATE group_active_turns SET plan_json=?1", [serde_json::to_string(&plan)?])?;
            Ok(())
        }).unwrap();
        let turn = &plan.turn_id;
        let state = activity(&store, group);
        {
            let mut drafts = state.writer.lock().unwrap();
            for (card, ids) in [("card_0", ["a0", "a1"]), ("card_2", ["c0", "c1"])] {
                drafts.insert(ReplyKey::new(turn, card), DraftSlot::Ready(draft(
                    ids.into_iter().map(|id| message(id, Some(card), card, id)).collect(),
                )));
            }
        }
        let commit = |card, index, request| {
            commit_due(&store, group, turn, card, index, false, false, request)
                .map(|outcome| outcome.reply)
        };
        let dependency_ready = || store.read_with(|db| read_slot(db, group, turn, "card_1", false)).unwrap().is_ok();
        assert!(!dependency_ready());
        assert_eq!(commit("card_2", 1, None).unwrap().status, GroupReplyStatus::Waiting);
        let c0 = commit("card_2", 0, None).unwrap();
        let a0 = commit("card_0", 0, None).unwrap();
        assert_eq!(commit("card_2", 0, None).unwrap(), c0);
        assert!(!dependency_ready());
        assert_eq!(commit("card_0", 1, None).unwrap().messages[0].position, 4);
        assert!(dependency_ready());
        assert_eq!(c0.messages[0].position, 2);
        assert_eq!(a0.messages[0].position, 3);
        let canceled = request_tasks::start();
        request_tasks::cancel(canceled);
        let out = deliver(store.clone(), group.into(), turn.clone(), "card_2".into(), 1, false, false, Some(canceled)).await.unwrap();
        assert_eq!(out.status, GroupReplyStatus::Superseded);
        assert!(state.writer.lock().unwrap().contains_key(&ReplyKey::new(turn, "card_2")));
        append(&store, group, input("new", "等等")).unwrap();
        assert!(state.writer.lock().unwrap().is_empty());
        assert_eq!(commit("card_2", 1, None).unwrap().status, GroupReplyStatus::Superseded);
        let history = store.read_with(|db| storage::page(db, group, None, 20)).unwrap();
        assert_eq!(history.iter().map(|row| row.message_id.as_str()).collect::<Vec<_>>(), ["ask", "c0", "a0", "a1", "new"]);
    }

    #[test]
    fn observer_reacts_only_to_a_current_committed_cue_with_one_turn_budget() {
        let temp = Temp::new();
        let store = Store::at(&temp.0).unwrap();
        let group = "group_test";
        store.write_with(|db| {
            seed(db)?;
            db.execute("INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
                VALUES('group_test','card_2','青梅','',1), ('group_test','card_3','松果','',1)", [])?;
            Ok(())
        }).unwrap();
        append(&store, group, input("ask", "来看群里的热梗")).unwrap();
        let plan = slots(&store, "ask", &["card_0", "card_1"]);
        let at = 1_796_698_800_000;
        let reaction = store.write_with(|db| {
            let mut active = storage::active(db, group)?.unwrap();
            let mut neutral = message("neutral", Some("card_0"), "晚晚", "我看看");
            neutral.sent_at_ms = at;
            let neutral = storage::insert(db, group, &plan.turn_id, neutral)?;
            let online = |id: &str, _: &LocalClock| Ok(id != "card_3");
            assert!(observe_reply(db, group, &mut active, &neutral, online)?.is_empty());
            let mut photo = message("photo", Some("card_0"), "晚晚", "");
            photo.photo_count = 1;
            photo.sent_at_ms = at;
            let photo = storage::insert(db, group, &plan.turn_id, photo)?;
            let reactions = observe_reply(db, group, &mut active, &photo, online)?;
            assert_eq!(reactions.len(), 1);
            assert_eq!(reactions[0].card_id, "card_2");
            assert_eq!(reactions[0].emoji, "👀");
            assert_eq!(reactions[0].message_id.as_deref(), Some("photo"));
            assert!(observe_reply(db, group, &mut active, &photo, online)?.is_empty());
            Ok(reactions[0].clone())
        }).unwrap();
        let row = apply_reaction(&store, group, &plan.turn_id, reaction.clone(), None).unwrap().unwrap();
        assert_eq!(row.reactions[0].emoji, "👀");
        assert!(apply_reaction(&store, group, &plan.turn_id, reaction.clone(), None).unwrap().is_none());
        append(&store, group, input("interrupt", "换话题")).unwrap();
        assert!(apply_reaction(&store, group, &plan.turn_id, reaction, None).unwrap().is_none());
    }

    #[tokio::test]
    async fn draft_is_unpublished_until_due_and_new_burst_discards_remaining_items() {
        let temp = Temp::new();
        let store = Store::at(&temp.0).unwrap();
        store.write_with(|db| seed(db)).unwrap();
        let group = "group_test";
        let card = "card_0";
        append(&store, group, input("ask", "看这个")).unwrap();
        let plan = slots(&store, "ask", &[card, "card_1"]);
        let id = &plan.turn_id;
        let activity = activity(&store, group);
        let mut first = message("out1", Some(card), "晚晚", "第一条");
        first.reply_to_message_id = Some("ask".into());
        let second = message("out2", Some(card), "晚晚", "第二条");
        let draft = GroupPreparedReplyDto {
            status: GroupReplyStatus::Sent,
            messages: vec![first, second],
            next_message_index: 0,
            completed: false,
            attention: ReplyAttention::Engaged,
            rhythm: ReplyTypingRhythm::Steady,
            pending_reaction: Some(GroupReactionDto { card_id: card.into(), emoji: "😂".into(), message_id: Some("ask".into()) }),
            image: None,
            followup: false,
        };
        activity.writer.lock().unwrap().insert(ReplyKey::new(id, card), DraftSlot::Ready(draft));
        let page = || {
            store
                .read_with(|db| storage::page(db, group, None, 10))
                .unwrap()
        };
        assert_eq!(page().len(), 1);
        let future = request_tasks::start();
        let skipped = deliver(
            store.clone(),
            group.into(),
            id.clone(),
            card.into(),
            1,
            false,
            false,
            Some(future),
        )
        .await
        .unwrap();
        assert_eq!(skipped.status, GroupReplyStatus::Waiting);
        let request = request_tasks::start();
        let arrived = deliver(
            store.clone(),
            group.into(),
            id.clone(),
            card.into(),
            0,
            false,
            false,
            Some(request),
        )
        .await
        .unwrap();
        assert_eq!(
            arrived.messages[0].reply_to_message_id.as_deref(),
            Some("ask")
        );
        let repeated = deliver(
            store.clone(),
            group.into(),
            id.clone(),
            card.into(),
            0,
            false,
            false,
            None,
        )
        .await
        .unwrap();
        assert_eq!(repeated.messages, arrived.messages);
        assert_eq!(page().len(), 2);
        let stage = prepare(
            store.clone(),
            group.into(),
            id.clone(),
            card.into(),
            vec![],
            Some(request_tasks::start()),
        )
        .await
        .unwrap();
        assert_eq!(stage.next_message_index, 1);
        assert!(!stage.completed);
        let canceled = request_tasks::start();
        request_tasks::cancel(canceled);
        let late = deliver(
            store.clone(),
            group.into(),
            id.clone(),
            card.into(),
            1,
            false,
            false,
            Some(canceled),
        )
        .await
        .unwrap();
        assert_eq!(late.status, GroupReplyStatus::Superseded);
        assert_eq!(page().len(), 2);
        assert!(page()[0].reactions.is_empty());
        append(&store, group, input("new", "换个话题")).unwrap();
        let stale = deliver(
            store.clone(),
            group.into(),
            id.clone(),
            card.into(),
            1,
            false,
            false,
            None,
        )
        .await
        .unwrap();
        assert_eq!(stale.status, GroupReplyStatus::Superseded);
        assert_eq!(
            page()
                .iter()
                .map(|row| row.message_id.as_str())
                .collect::<Vec<_>>(),
            ["ask", "out1", "new"]
        );
        assert!(activity.writer.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn unavailable_member_finalizes_only_the_failed_slot() {
        let temp = Temp::new();
        let store = Store::at(&temp.0).unwrap();
        store.write_with(|db| seed(db)).unwrap();
        let group = "group_test";
        append(&store, group, input("ask", "还在吗")).unwrap();
        let plan = slots(&store, "ask", &["card_0", "card_1"]);
        // The plan may outlive a role's existence or provider configuration.
        store
            .write_with(|db| storage::remove_card_memberships(db, "card_0"))
            .unwrap();
        let failed = prepare(
            store.clone(),
            group.into(),
            plan.turn_id.clone(),
            "card_0".into(),
            Vec::new(),
            Some(request_tasks::start()),
        )
        .await
        .unwrap();
        assert!(failed.completed && failed.status == GroupReplyStatus::Failed);
        assert!(store
            .read_with(|db| read_slot(db, group, &plan.turn_id, "card_1", false))
            .unwrap()
            .is_ok());
    }

    #[tokio::test]
    async fn merged_director_context_preserves_earlier_mentions_and_latest_row() {
        let temp = Temp::new();
        let store = Store::at(&temp.0).unwrap();
        store.write_with(|db| seed(db)).unwrap();
        let group = "group_test";
        let mut first = input("one", "@晚晚 你看这个");
        first.mentioned_card_ids.push("card_0".into());
        first.photo_count = 1;
        let first = append(&store, group, first).unwrap();
        let last = append(&store, group, input("two", "刚拍的")).unwrap();
        let active = store
            .read_with(|db| storage::active(db, group))
            .unwrap()
            .unwrap();
        let context = store
            .read_with(|db| context(db, group, &active, now_ms(), std::slice::from_ref(&first.message_id)))
            .unwrap();
        assert_eq!(context.user.content, "@晚晚 你看这个\n刚拍的");
        assert_eq!(context.user.mentioned_card_ids, ["card_0"]);
        assert_eq!(context.user.photo_count, 1);
        let canceled = request_tasks::start();
        request_tasks::cancel(canceled);
        assert!(schedule(
            store.clone(),
            group.into(),
            last.message_id.clone(),
            vec![first.message_id.clone()],
            false,
            canceled
        )
        .await
        .is_err());
        let planned = schedule(
            store.clone(),
            group.into(),
            last.message_id.clone(),
            vec![
                first.message_id.clone(),
                first.message_id.clone(),
                last.message_id.clone(),
            ],
            false,
            request_tasks::start(),
        )
        .await
        .unwrap();
        assert_eq!(planned.user_message, last);
        assert_eq!(
            planned.plan.merged_user_message_ids,
            Some(vec![first.message_id])
        );
        clear(&store, group, false).unwrap();
        assert!(schedule(
            store.clone(),
            group.into(),
            last.message_id,
            Vec::new(),
            false,
            request_tasks::start()
        )
        .await
        .is_err());
        assert!(store
            .read_with(|db| storage::page(db, group, None, 5))
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn cancel_wakes_duplicate_prepare_without_blocking_a_second_card() {
        let temp = Temp::new();
        let store = Store::at(&temp.0).unwrap();
        store.write_with(|db| seed(db)).unwrap();
        let group = "group_test";
        append(&store, group, input("ask", "在吗")).unwrap();
        let plan = slots(&store, "ask", &["card_0", "card_1"]);
        let state = activity(&store, group);
        let (_loading, receiver) = watch::channel(());
        {
            let mut slots = state.writer.lock().unwrap();
            slots.insert(ReplyKey::new(&plan.turn_id, "card_0"), DraftSlot::Loading(receiver));
            slots.insert(ReplyKey::new(&plan.turn_id, "card_1"), DraftSlot::Ready(draft(
                vec![message("second", Some("card_1"), "群友1", "我先来")],
            )));
        }
        let id = request_tasks::start();
        let prepare = prepare(
            store.clone(),
            group.into(),
            plan.turn_id.clone(),
            "card_0".into(),
            Vec::new(),
            Some(id),
        );
        tokio::pin!(prepare);
        tokio::select! {
            biased;
            _ = &mut prepare => panic!("The duplicate slot is still occupied"),
            _ = tokio::task::yield_now() => {}
        }
        let other = super::prepare(
            store.clone(), group.into(), plan.turn_id.clone(), "card_1".into(), vec![],
            Some(request_tasks::start()),
        ).await.unwrap();
        assert_eq!(other.messages[0].message_id, "second");
        request_tasks::cancel(id);
        let canceled = tokio::time::timeout(Duration::from_millis(300), &mut prepare)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(canceled.status, GroupReplyStatus::Superseded);
        assert!(store
            .read_with(|db| read_slot(db, group, &plan.turn_id, "card_0", false))
            .unwrap()
            .is_ok());
    }

    #[tokio::test]
    async fn graceful_single_bubble_drain_commits_one_imminent_bubble_after_interjection_and_rejects_second() {
        let temp = Temp::new();
        let store = Store::at(&temp.0).unwrap();
        store.write_with(|db| seed(db)).unwrap();
        let group = "group_test";
        let card = "card_0";
        append(&store, group, input("ask", "刚才说什么")).unwrap();
        let plan = slots(&store, "ask", &[card, "card_1"]);
        let state = activity(&store, group);
        state.writer.lock().unwrap().insert(
            ReplyKey::new(&plan.turn_id, card),
            DraftSlot::Ready(draft(vec![
                message("imm_0", Some(card), "晚晚", "这一句马上发"),
                message("imm_1", Some(card), "晚晚", "下一句不该发"),
            ])),
        );
        // User interjects mid-wave, which moves Ready slots into `draining`.
        append(&store, group, input("interject", "等一下先看我")).unwrap();

        let non_graceful = deliver(
            store.clone(),
            group.into(),
            plan.turn_id.clone(),
            card.into(),
            0,
            false,
            false,
            None,
        )
        .await
        .unwrap();
        assert_eq!(non_graceful.status, GroupReplyStatus::Superseded);

        let drained = deliver(
            store.clone(),
            group.into(),
            plan.turn_id.clone(),
            card.into(),
            0,
            false,
            true,
            None,
        )
        .await
        .unwrap();
        assert_eq!(drained.status, GroupReplyStatus::Sent);
        assert_eq!(drained.messages[0].message_id, "imm_0");

        let second = deliver(
            store.clone(),
            group.into(),
            plan.turn_id,
            card.into(),
            1,
            false,
            true,
            None,
        )
        .await
        .unwrap();
        assert_eq!(second.status, GroupReplyStatus::Superseded);
        let history = store.read_with(|db| storage::page(db, group, None, 10)).unwrap();
        assert_eq!(
            history.iter().map(|row| row.message_id.as_str()).collect::<Vec<_>>(),
            ["ask", "interject", "imm_0"]
        );
    }
}
