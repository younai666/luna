use std::collections::{hash_map::Entry, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{watch, Mutex as AsyncMutex};

use super::*;
mod turn_context;
use turn_context::{away_status, batch_rows, combined_user, context, member_presence, online_member};
use crate::api::chat_completion::{
    group_directive_draft, pace_group_bubbles, GroupPieceKind, GroupProvider, MAX_IMAGE_BASE64_CHARS,
    MAX_REQUEST_BASE64_BYTES, MEMORY_READ_BUDGET,
};
use crate::api::provider_config::{all_character_cards_snapshot, is_image_provider_ready_internal, CharacterCardDto};
use crate::background_inbox::unique_id;
use crate::living_timeline::{group_presence, is_late_night, resolve_local_clock, CharacterCondition, LiveCharacterState, LocalClock};
use crate::memory::{now_ms, DbResult, RecallQuery};
use crate::request_tasks;

const REPLY_DEADLINE: Duration = Duration::from_secs(65);
const SUPERSEDED: &str = "群聊回合已更新";
const PEER_CUE: &str = "刚才那位群友提到了你，可以直接回他那句话。";

#[flutter_rust_bridge::frb(ignore)]
struct Activity {
    writer: Mutex<HashMap<ReplyKey, DraftSlot>>,
    draining: Mutex<HashMap<ReplyKey, InterruptedBubble>>,
    planning: AsyncMutex<()>,
    changes: watch::Sender<()>,
}

// Flutter alone decides which typing bubbles are imminent. Keep at most the
// next row per speaker across bridge calls, never the rest of a canceled draft.
struct InterruptedBubble {
    index: usize,
    row: GroupMessageDto,
    queued: Instant,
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
        let Some(state) = Arc::get_mut(state) else { return true };
        // No outstanding callers: the registry is the sole owner in between
        // append and deliver. Also retire abandoned rows after one reply budget.
        let draining = state.draining.get_mut().expect("group draining");
        draining.retain(|_, bubble| bubble.queued.elapsed() < REPLY_DEADLINE);
        !draining.is_empty() || !state.writer.get_mut().expect("group writer").is_empty()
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

pub(super) fn prioritize_mention(
    store: &Store, group: &str, turn: &str, actor: &str, request: u32,
) -> DbResult<Option<GroupSpeakerPlanDto>> {
    let activity = activity(store, group);
    let drafts = activity.writer.lock().expect("group writer");
    let at = now_ms();
    store.write(Some(request), |tx| {
        let cards = std::cell::LazyCell::new(all_character_cards_snapshot);
        promote_mention(tx, group, turn, actor, at, |member, offset| {
            if drafts.contains_key(&ReplyKey::new(turn, &member.card_id)) {
                return Ok(false);
            }
            online_member(tx, &cards, member, at, offset)
        })
    })
}

fn promote_mention(
    db: &rusqlite::Connection, group: &str, turn: &str, actor: &str, at: i64,
    available: impl Fn(&GroupMemberDto, i32) -> DbResult<bool>,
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
            || !available(member, anchor.local_offset_minutes)?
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
            let DraftSlot::Ready(ready) = slot else { continue };
            let index = ready.next_message_index as usize;
            if let Some(row) = ready.messages.into_iter().nth(index) {
                draining.insert(key, InterruptedBubble { index, row, queued: Instant::now() });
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

#[cfg(test)]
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
    activity: &Arc<Activity>,
    turn_id: &str,
    earlier: Vec<String>,
    interrupted_mid_wave: bool,
    request: Option<u32>,
) -> Result<GroupScheduledTurnDto, String> {
    // Only callers of the same turn can reach the provider together. A second
    // request for that user message uses the first caller's persisted result.
    let _slot = activity.planning.lock().await;
    let at = now_ms();
    let result = {
        let store = store.clone();
        let group = group.to_owned();
        let turn_id = turn_id.to_owned();
        tokio::task::spawn_blocking(move || -> Result<_, String> {
            store
                .read_with(|db| {
                    let tx = db.unchecked_transaction()?;
                    let active = storage::active(&tx, &group)?
                        .filter(|state| state.id == turn_id)
                        .ok_or(SUPERSEDED)?;
                    if let Some(plan) = active.plan {
                        let user_message =
                            storage::message(&tx, &group, &active.user_id)?.ok_or(SUPERSEDED)?;
                        return Ok(Err(GroupScheduledTurnDto { plan, user_message }));
                    }
                    let context = context(&tx, &group, &active, at, &earlier)?;
                    let history = storage::page(&tx, &group, None, 12)?;
                    let relations = storage::director_relations(&tx, &group)?;
                    let weights = social::activity_weights(&tx, &group, at)?;
                    let cards = all_character_cards_snapshot();
                    let mut eligible = Vec::with_capacity(context.details.members.len());
                    for (index, member) in context.details.members.iter().enumerate() {
                        let Some(card) = cards.iter().find(|card| card.id == member.card_id) else { continue; };
                        let Some(provider) = GroupProvider::configured(&member.card_id) else { continue; };
                        let (live, awake) = member_presence(&tx, member, card, at, context.user.local_offset_minutes)?;
                        let weight = weights.get(&member.card_id).copied().unwrap_or_default();
                        eligible.push((index, provider, live.condition_at(at), awake, weight));
                    }
                    let density = storage::recent_count(&tx, &group, at - director::DENSITY_WINDOW_MS)?
                        .saturating_sub(1);
                    Ok(Ok((context, history, relations, eligible, density)))
                })
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())??
    };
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
        eligible.iter().map(|&(index, _, condition, awake, social_weight)| {
            let member = &context.details.members[index];
            director::Eligible {
                member, condition, configured: true, awake, social_weight,
                can_image: is_image_provider_ready_internal(&member.card_id),
            }
        }),
    );
    let provider = eligible.first().map(|(_, provider, ..)| provider);
    let mut plan = selection
        .schedule(director::DEADLINE, async |system, input| match provider {
            Some(provider) => provider.direct(system, input).await,
            None => None,
        })
        .await;
    plan.merged_user_message_ids = (!context.merged_ids.is_empty()).then_some(context.merged_ids);
    plan.interrupted_mid_wave = interrupted_mid_wave;
    let store = store.clone();
    let group = group.to_owned();
    let activity = activity.clone();
    tokio::task::spawn_blocking(move || {
        let _writer = activity.writer.lock().expect("group writer");
        store
            .write(request, |tx| {
                let plan = storage::set_plan(tx, &group, plan)?;
                let user_message =
                    storage::message(tx, &group, &plan.user_message_id)?.ok_or(SUPERSEDED)?;
                Ok(GroupScheduledTurnDto { plan, user_message })
            })
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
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
        voice_requested: None,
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

mod prepare;
use prepare::prepare_current;
#[cfg(test)]
use prepare::group_recall_query;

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
        // Serialize with begin/clear until the commit, just like normal delivery.
        let mut draining = activity.draining.lock().expect("group draining");
        let Some(bubble) = draining.remove(&key).filter(|b| b.index == index && b.queued.elapsed() < REPLY_DEADLINE) else {
            return Ok(CommittedReply {
                reply: dto(GroupReplyStatus::Superseded),
                new_row: None,
            });
        };
        drop(draining);
        let row = bubble.row;
        if row.photo_count != 0 && !image_saved {
            return Ok(CommittedReply {
                reply: dto(GroupReplyStatus::Failed),
                new_row: None,
            });
        }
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
            let cards = std::cell::LazyCell::new(all_character_cards_snapshot);
            result.observer_reactions = observe_reply(db, group, &mut slot.active, row, |member, offset| {
                online_member(db, &cards, member, row.sent_at_ms, offset)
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
    online: impl Fn(&GroupMemberDto, i32) -> DbResult<bool>,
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
        if online(member, row.local_offset_minutes)? {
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
mod tests;
