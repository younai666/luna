use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{watch, Mutex as AsyncMutex};

use super::*;
use crate::api::chat_completion::{
    group_directive_draft, GroupPiece, GroupProvider, MAX_IMAGE_BASE64_CHARS,
    MAX_REQUEST_BASE64_BYTES, MEMORY_READ_BUDGET,
};
use crate::api::provider_config::all_character_cards_snapshot;
use crate::background_inbox::unique_id;
use crate::living_timeline::{is_late_night, read_live, resolve_local_clock, Availability, CharacterCondition, LiveCharacterState, LocalClock};
use crate::memory::{now_ms, DbResult, RecallQuery};
use crate::request_tasks;

const REPLY_DEADLINE: Duration = Duration::from_secs(65);
const SUPERSEDED: &str = "群聊回合已更新";

#[flutter_rust_bridge::frb(ignore)]
struct Activity {
    writer: Mutex<Option<PreparedReply>>,
    lane: AsyncMutex<()>,
    changes: watch::Sender<()>,
}

impl Default for Activity {
    #[flutter_rust_bridge::frb(ignore)]
    fn default() -> Self {
        Self {
            writer: Mutex::new(None),
            lane: AsyncMutex::new(()),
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
        Arc::strong_count(state) > 1 || state.writer.try_lock().is_ok_and(|draft| draft.is_some())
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
    }
}

pub(super) fn clear(store: &Store, group: &str, delete: bool) -> Result<(), String> {
    let activity = activity(store, group);
    let mut draft = activity.writer.lock().expect("group writer");
    store
        .write_with(|tx| storage::clear(tx, group, delete))
        .map_err(|e| e.to_string())?;
    *draft = None;
    activity.changes.send_replace(());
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
        *draft = None;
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
    *draft = None;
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
    history: Vec<GroupMessageDto>,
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
    history_limit: u32,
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
        history: storage::page(db, group, None, history_limit)?,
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
    let awake = condition.availability != Availability::Busy && live.map_or_else(
        || !is_late_night(clock.minute_of_day),
        |state| {
            let activity = state.activity.to_lowercase();
            !["睡觉", "入睡", "补觉", "睡着", "asleep", "sleeping"].iter().any(|cue| activity.contains(cue))
        },
    );
    (condition, awake)
}

pub(super) fn prioritize_mention(
    store: &Store, group: &str, turn: &str, actor: &str,
) -> DbResult<Option<GroupSpeakerPlanDto>> {
    let activity = activity(store, group);
    let _writer = activity.writer.lock().expect("group writer");
    let at = now_ms();
    store.write_with(|tx| {
        promote_mention(tx, group, turn, actor, at, |card, clock| {
            let live = live_today(tx, card, clock)?;
            Ok(GroupProvider::configured(card).is_some() && condition_for(live.as_ref(), clock, at).1)
        })
    })
}

fn promote_mention(
    db: &rusqlite::Connection, group: &str, turn: &str, actor: &str, at: i64,
    available: impl Fn(&str, &LocalClock) -> DbResult<bool>,
) -> DbResult<Option<GroupSpeakerPlanDto>> {
    let Some(mut active) = storage::active(db, group)?.filter(|active| active.id == turn) else { return Ok(None); };
    let Some((last, GroupReplyStatus::Sent)) = active.completed.last() else { return Ok(None); };
    if last != actor { return Ok(None); }
    let Some(mut plan) = active.plan.take() else { return Ok(None); };
    let next = active.completed.len();
    let prior = storage::replies(db, group, turn, actor)?;
    let mut mentioned = prior.into_iter().filter(|row| !row.recalled).flat_map(|row| row.mentioned_card_ids);
    let Some(anchor) = storage::message(db, group, &plan.user_message_id)? else { return Ok(None); };
    let clock = resolve_local_clock(at, anchor.local_offset_minutes);
    let current_targets = &anchor.mentioned_card_ids;
    let quote_card = if let Some(id) = &anchor.reply_to_message_id {
        storage::message(db, group, id)?.and_then(|quote| quote.sender_card_id)
    } else { None };
    let explicit = !current_targets.is_empty() || quote_card.is_some();
    // Explicit human pings for this wave retain priority over a peer nudge.
    if !anchor.is_system_event && explicit && plan.speakers.get(next).is_some_and(|step| {
        current_targets.contains(&step.card_id) || quote_card.as_deref() == Some(&step.card_id)
    }) { return Ok(None); }

    let restrained = is_late_night(clock.minute_of_day)
        || storage::recent_count(db, group, at - director::DENSITY_WINDOW_MS)? >= 12;
    let max_speakers = if anchor.is_system_event || explicit || anchor.is_mention_all {
        plan.speakers.len()
    } else if director::visual(&anchor) || director::hot_text(&anchor.content) && !director::quiet_text(&anchor.content) {
        if restrained { 3 } else { 4 }
    } else if restrained || director::quiet_text(&anchor.content) {
        1
    } else { 2 };

    let mut checked = BTreeSet::new();
    let mut pick = None;
    for target in mentioned.by_ref() {
        if !checked.insert(target.clone()) || active.completed.iter().any(|(card, _)| card == &target)
            || !storage::is_member(db, group, &target)? || !available(&target, &clock)? {
            continue;
        }
        let position = plan.speakers.iter().position(|speaker| speaker.card_id == target);
        if position == Some(next) && plan.speakers[next].after_card_id.as_deref() == Some(actor)
            && plan.late_lurker.as_deref() != Some(&target) {
            return Ok(Some(plan.speakers[next].clone()));
        }
        if active.mention_hops < 2 && (position.is_some() || plan.speakers.len() < max_speakers) {
            pick = Some((target, position));
            break;
        }
    }
    let Some((target, position)) = pick else { return Ok(None); };
    let mut speaker = position.map(|position| plan.speakers.remove(position)).unwrap_or(GroupSpeakerPlanDto {
        card_id: target.clone(), after_card_id: None, wave: GroupReplyWave::First,
        not_before_ms: at, brief: true, intent: String::new(),
    });
    speaker.after_card_id = Some(actor.into());
    speaker.not_before_ms = at + 950;
    speaker.wave = GroupReplyWave::First;
    speaker.intent = "刚才那位群友点名了你，接住对方的原话，顺口回应。".into();
    plan.speakers.insert(next, speaker.clone());
    plan.reactions.retain(|reaction| reaction.card_id != target);
    if plan.late_lurker.as_deref() == Some(&target) {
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
        *draft = None;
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
    }
    if let Some(plan) = turn.plan {
        return Ok(plan);
    }
    tokio::select! {
        biased;
        _ = reset.changed() => Err(SUPERSEDED.into()),
        result = prepare_plan(&store, &group, &activity, &turn.id, Vec::new(), None) =>
            result.map(|scheduled| scheduled.plan),
    }
}

pub(super) async fn schedule(
    store: Store,
    group: String,
    user_message: String,
    earlier: Vec<String>,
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
            result = prepare_plan(&store, &group, &activity, &turn.id, earlier, Some(request)) =>
                result,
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
    request: Option<u32>,
) -> Result<GroupScheduledTurnDto, String> {
    // Only callers of the same turn can reach the provider together. A second
    // request for that user message uses the first caller's persisted result.
    let _slot = activity.lane.lock().await;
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
            let context = context(&tx, group, &active, at, 5, &earlier)?;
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
            Ok(Ok((context, eligible, density)))
        })
        .map_err(|e| e.to_string())?;
    let (context, eligible, density) = match result {
        Ok(data) => data,
        Err(saved) => return Ok(saved),
    };
    let selection = director::Preselection::new(
        director::TurnContext {
            turn_id,
            user: &context.user,
            quote: context.quote.as_ref(),
            history: &context.history,
            now: at,
            minute: context.clock.minute_of_day,
            density,
            event: context.event,
        },
        context.details.members.iter().zip(eligible.iter()).map(
            |(member, (provider, condition, awake, weight))| director::Eligible {
                member,
                condition: *condition,
                configured: provider.is_some(),
                awake: *awake,
                social_weight: *weight,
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
        }));
    }
    if index != active.completed.len() {
        return Ok(Err(dto(GroupReplyStatus::Waiting)));
    }
    let mut start_at = speaker.not_before_ms;
    if let Some((previous, GroupReplyStatus::Sent)) = active.completed.last() {
        let last: Option<i64> = db.query_row(
            "SELECT max(sent_at_ms) FROM group_messages WHERE group_id=?1 AND turn_id=?2 AND sender_card_id=?3",
            rusqlite::params![group, turn, previous], |row| row.get(0),
        )?;
        if let Some(last) = last {
            start_at = start_at.max(last + 850);
        }
    }
    let sticker_budget = plan.ai_sticker_budget;
    let bubbles = if speaker.brief {
        1
    } else if plan.speakers.len() <= 3 {
        // Give each pending speaker room for one bubble. A one- or two-person
        // exchange can still fit a sticker or a short second thought.
        let used = storage::reply_count(db, group, turn)?;
        let reserved = plan.speakers.len() - index - 1;
        3_usize.saturating_sub(used + reserved).max(1)
    } else {
        2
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
            None,
        )
        .await?;
        result.status = item.status;
        result.messages.extend(item.messages);
        result.reaction_message = item.reaction_message.or(result.reaction_message);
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

fn finished_draft(result: GroupReplyResultDto) -> GroupPreparedReplyDto {
    GroupPreparedReplyDto {
        next_message_index: result.messages.len() as u32,
        status: result.status,
        messages: result.messages,
        completed: !matches!(result.status, GroupReplyStatus::Waiting),
        attention: ReplyAttention::Regular,
        rhythm: ReplyTypingRhythm::Steady,
        pending_reaction: None,
    }
}

fn superseded_draft() -> GroupPreparedReplyDto {
    finished_draft(dto(GroupReplyStatus::Superseded))
}

struct PreparedReply {
    turn: String,
    card: String,
    draft: GroupPreparedReplyDto,
}

impl PreparedReply {
    fn matches(&self, turn: &str, card: &str) -> bool {
        self.turn == turn && self.card == card
    }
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
    let _lane = activity.lane.lock().await;
    let (mut slot, delivered) = {
        let pending = activity.writer.lock().expect("group writer");
        let result = store.read_with(|db| {
            let tx = db.unchecked_transaction()?;
            let slot = read_slot(&tx, group, turn, card)?;
            Ok((slot, storage::replies(&tx, group, turn, card)?))
        })?;
        let (slot, delivered) = result;
        let slot = match slot {
            Ok(slot) => slot,
            Err(result) => return Ok(finished_draft(result)),
        };
        if let Some(existing) = pending.as_ref().filter(|reply| reply.matches(turn, card)) {
            return Ok(existing.draft.clone());
        }
        (slot, delivered)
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
    let Some((context, persona, condition, live, sticker_allowed, recall_allowed)) = store.read_with(|db| {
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
        if let Some(after) = slot.plan.after_card_id.as_ref() {
            if storage::replies(&tx, group, turn, after)?.is_empty() {
                slot.plan.after_card_id = None;
                slot.plan.intent = "从自己的角度自然接当前群聊，分寸简短。".into();
            }
        }
        let merged = slot
            .active
            .plan
            .as_ref()
            .and_then(|plan| plan.merged_user_message_ids.as_deref())
            .unwrap_or_default();
        let context = context(
            &tx,
            group,
            &slot.active,
            at,
            formatter::HISTORY_LIMIT,
            merged,
        )?;
        let live = live_today(&tx, card, &context.clock)?;
        let condition = live.as_ref().map_or_else(
            || director::clock_condition(context.clock.minute_of_day),
            |live| live.condition_at(at),
        );
        let (used, _) = storage::sticker_context(&tx, group, turn, slot.sticker_budget)?;
        let sticker_allowed = used < slot.sticker_budget && crate::stickers::ready(&tx)?;
        let recall_allowed = context.event.is_none() && !slot.plan.brief && slot.bubbles >= 2
            && slot.active.completed.is_empty() && crate::proactive_engine::secure_random_u64().is_multiple_of(45)
            && !storage::recent_recall(&tx, group, at - 60 * 60_000)?;
        Ok(Some((context, persona, condition, live, sticker_allowed, recall_allowed)))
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
    let mut photos_left = context.user.photo_count;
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
        let text = crate::stickers::without_captions(&context.user.content);
        let query = RecallQuery::new(false, [(text.as_ref(), None)])
            .with_current_text(&text, None, at);
        let deadline = Instant::now() + MEMORY_READ_BUDGET;
        let mut read = tokio::task::spawn_blocking(move || {
            store.read_with_deadline(deadline, |db| {
                let tx = db.unchecked_transaction()?;
                storage::social_context(&tx, &group, &card, &today, &query)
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
    let prompt = formatter::format(
        &persona,
        &context.details,
        &context.history,
        formatter::Current {
            speaker: &slot.plan,
            local_offset_minutes: context.user.local_offset_minutes,
            is_system_event: context.user.is_system_event,
            quoted: context.quote.as_ref(),
            now: at,
            live: live.as_ref(),
            condition,
            sticker_allowed,
                recall_allowed,
            photos,
            bubbles: slot.bubbles,
            memory,
        },
    );
    let search_turns = formatter::user_search_turns(
        &context.history, &context.user.message_id, &context.details,
    );
    let Some(raw) = tokio::time::timeout(
        REPLY_DEADLINE,
        provider.reply(&prompt.system, prompt.turns, &prompt.tail, &search_turns),
    )
    .await
    .ok()
    .flatten() else {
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
    let parsed = group_directive_draft(&persona_reply);
    let candidate = match parsed.sticker_keyword().filter(|_| sticker_allowed) {
        Some(keyword) if !request_tasks::cancelled(request) => {
            // A peer may have just saved a user's sticker by hash while the
            // provider was responding. Resolve cooldown against the new AI ID.
            let (used, excluded, styles) = store.read_with(|db| {
                let (used, excluded) = storage::sticker_context(db, group, turn, slot.sticker_budget)?;
                Ok((used, excluded, social::style_weights(db, group, card, at)?))
            })?;
            if used < slot.sticker_budget {
                crate::stickers::retrieve_with_style(store, &persona, keyword, &excluded, &styles)?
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
    let rhythm = parsed.rhythm();
    let reaction = parsed.reaction(&prompt.quote_ids);
    let mut pieces = parsed.pieces(candidate.is_some(), &prompt.quote_ids, slot.plan.brief);
    pieces.retain_mut(|piece| {
        if !piece.sticker {
            piece.content = formatter::clean_own_label(
                &piece.content,
                [nickname, &persona.name, &persona.remark_name],
            );
        }
        (!piece.recalled || recall_allowed) && (piece.sticker || !piece.content.is_empty())
    });
    cap_pieces(&mut pieces, slot.bubbles);
    let pending_reaction = reaction.and_then(|(emoji, target)| {
        let id = target.as_ref().into_iter().chain(pieces.iter().filter_map(|piece| piece.reply_to.as_ref()))
            .find(|target| context.history.iter().chain(context.quote.as_ref()).any(|row| row.message_id == **target && row.sender_card_id.as_deref() != Some(card)))
            .cloned().or_else(|| (!context.user.is_system_event).then(|| context.user.message_id.clone()))?;
        Some(GroupReactionDto { card_id: card.into(), emoji, message_id: Some(id) })
    });
    if pieces.is_empty() && pending_reaction.is_none() {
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
    let messages = pieces
        .into_iter()
        .map(|piece| {
            let media = candidate.as_ref().filter(|_| piece.sticker).cloned();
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
                photo_count: 0,
                reply_to_message_id: piece.reply_to,
                sent_at_ms: 0,
                local_date: String::new(),
                local_offset_minutes: context.user.local_offset_minutes,
                recalled: piece.recalled,
            }
        })
        .collect();
    let draft = GroupPreparedReplyDto {
        status: GroupReplyStatus::Sent,
        messages,
        next_message_index: 0,
        completed: false,
        attention: condition.attention(),
        rhythm,
        pending_reaction,
    };
    let mut pending = activity.writer.lock().expect("group writer");
    let current = store.read_with(|db| read_slot(db, group, turn, card))?;
    if let Err(existing) = current {
        return Ok(finished_draft(existing));
    }
    let stored = request_tasks::commit_if_active(request, || {
        *pending = Some(PreparedReply {
            turn: turn.into(),
            card: card.into(),
            draft: draft.clone(),
        });
    });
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
        let mut slot = match read_slot(tx, group, turn, card)? {
            Ok(slot) => slot,
            Err(result) => return Ok(finished_draft(result)),
        };
        complete(tx, group, &mut slot.active, card, status)?;
        Ok(finished_draft(dto(status)))
    })
}

pub(super) async fn deliver(
    store: Store,
    group: String,
    turn: String,
    card: String,
    index: usize,
    request: Option<u32>,
) -> Result<GroupReplyResultDto, String> {
    request_tasks::run(request, async {
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let result = commit_due(&store, &group, &turn, &card, index, request)
                .map_err(|error| error.to_string())?;
            if let Some(row) = result.new_row.as_ref() {
                // The exposure belongs to the committed bubble, even if the
                // Dart request gets interrupted before it receives the row.
                let _runtime = runtime.enter();
                observe_sticker(&store, &group, row);
            }
            Ok(result.reply)
        })
        .await
        .map_err(|e| e.to_string())?
    })
    .await
    .unwrap_or_else(|| Ok(dto(GroupReplyStatus::Superseded)))
}

struct CommittedReply {
    reply: GroupReplyResultDto,
    new_row: Option<GroupMessageDto>,
}

fn commit_due(
    store: &Store,
    group: &str,
    turn: &str,
    card: &str,
    index: usize,
    request: Option<u32>,
) -> DbResult<CommittedReply> {
    let activity = activity(store, group);
    let mut pending = activity.writer.lock().expect("group writer");
    let prepared = pending.as_mut().filter(|reply| reply.matches(turn, card));
    let result = store.write(request, |db| {
        let mut slot = match read_slot(db, group, turn, card)? {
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
        let next = prepared.draft.next_message_index as usize;
        if index > next || index >= prepared.draft.messages.len().max(1) {
            return Ok((dto(GroupReplyStatus::Waiting), None, false, false));
        }
        let target = prepared.draft.messages.get(index);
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
        let new_row = target
            .cloned()
            .map(|row| publish(store, db, group, &slot, nickname, row))
            .transpose()?
            .flatten();
        let last = index + 1 >= prepared.draft.messages.len();
        let mut result = dto(GroupReplyStatus::Sent);
        result.messages.extend(new_row.clone());
        if last {
            let reaction_pending = if let Some(reaction) = &prepared.draft.pending_reaction {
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
        *pending = None;
    } else if advanced {
        if let Some(prepared) = prepared {
            prepared.draft.next_message_index += 1;
        }
    }
    Ok(CommittedReply { reply, new_row })
}

fn publish(
    store: &Store,
    db: &rusqlite::Connection,
    group: &str,
    slot: &Slot,
    nickname: String,
    mut row: GroupMessageDto,
) -> DbResult<Option<GroupMessageDto>> {
    let at = now_ms();
    if !archive_ai_sticker(store, db, group, &slot.plan.card_id, &mut row, at)? {
        return Ok(None);
    }
    row.sender_name = nickname;
    row.sent_at_ms = at;
    row.local_date = resolve_local_clock(at, row.local_offset_minutes).local_date;
    Ok(Some(storage::insert(db, group, &slot.active.id, row)?))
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

pub(super) fn cap_pieces(pieces: &mut Vec<GroupPiece>, limit: usize) {
    if pieces.len() <= limit {
        return;
    }
    if pieces[limit - 1].recalled {
        // Keep the correction when the draft would consume the final bubble.
        pieces.remove(limit - 1);
    }
    if let Some(index) = pieces
        .iter()
        .position(|piece| piece.sticker)
        .filter(|&index| index >= limit)
    {
        let sticker = pieces.swap_remove(index);
        pieces.truncate(limit - 1);
        pieces.push(sticker);
    } else {
        pieces.truncate(limit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::group_chat::tests::{message, seed, Temp};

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
                    },
                )
            })
            .unwrap()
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
        assert!(store.read_with(|db| read_slot(db, group, &old.turn_id, "card_0")).unwrap().is_err());
        let active = store.read_with(|db| storage::active(db, group)).unwrap().unwrap();
        assert_eq!(active.user_id, event.message_id);
        assert!(active.plan.is_none());
        append(&store, group, input("interrupt", "先等一等")).unwrap();
        assert!(revision.has_changed().unwrap());
        assert!(schedule(store.clone(), group.into(), event.message_id, vec![], request_tasks::start()).await.is_err());
    }

    #[test]
    fn peer_pings_promote_an_awake_member_and_respect_two_hops() {
        let temp = Temp::new();
        let store = Store::at(&temp.0).unwrap();
        let group = "group_test";
        store.write_with(|db| {
            seed(db)?;
            for id in [2, 3] {
                db.execute("INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
                    VALUES(?1,?2,?2,'',1)", rusqlite::params![group, format!("card_{id}")])?;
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
            person(db, "card_0", "card_2")?;
            assert!(promote_mention(db, group, turn, "card_0", noon, |_, _| Ok(false))?.is_none());
            let first = promote_mention(db, group, turn, "card_0", noon, |_, _| Ok(true))?.unwrap();
            assert_eq!(first.card_id, "card_2");
            assert_eq!(first.after_card_id.as_deref(), Some("card_0"));
            assert!(read_slot(db, group, turn, "card_2")?.is_ok());
            assert_eq!(promote_mention(db, group, turn, "card_0", noon, |_, _| Ok(true))?.unwrap(), first);
            person(db, "card_2", "card_3")?;
            let second = promote_mention(db, group, turn, "card_2", noon, |_, _| Ok(true))?.unwrap();
            assert_eq!(second.card_id, "card_3");
            person(db, "card_3", "card_1")?;
            assert!(promote_mention(db, group, turn, "card_3", noon, |_, _| Ok(true))?.is_none());
            let active = storage::active(db, group)?.unwrap();
            assert_eq!(active.mention_hops, 2);
            assert_eq!(active.plan.unwrap().speakers.len(), 4);
            Ok(())
        }).unwrap();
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
        };
        *activity.writer.lock().unwrap() = Some(PreparedReply {
            turn: id.clone(),
            card: card.into(),
            draft,
        });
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
        assert!(activity.writer.lock().unwrap().is_none());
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
            .read_with(|db| read_slot(db, group, &plan.turn_id, "card_1"))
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
            .read_with(|db| context(db, group, &active, now_ms(), 5, std::slice::from_ref(&first.message_id)))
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
    async fn cancel_wakes_a_request_already_waiting_in_the_group_lane() {
        let temp = Temp::new();
        let store = Store::at(&temp.0).unwrap();
        store.write_with(|db| seed(db)).unwrap();
        let group = "group_test";
        append(&store, group, input("ask", "在吗")).unwrap();
        let plan = slots(&store, "ask", &["card_0"]);
        let state = activity(&store, group);
        let lane = state.lane.lock().await;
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
            _ = &mut prepare => panic!("The group lane is still occupied"),
            _ = tokio::task::yield_now() => {}
        }
        request_tasks::cancel(id);
        let canceled = tokio::time::timeout(Duration::from_millis(300), &mut prepare)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(canceled.status, GroupReplyStatus::Superseded);
        drop(lane);
        assert!(store
            .read_with(|db| read_slot(db, group, &plan.turn_id, "card_0"))
            .unwrap()
            .is_ok());
    }
}
