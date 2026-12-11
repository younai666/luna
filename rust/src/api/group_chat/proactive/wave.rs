use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::{watch, Mutex as AsyncMutex};

use super::*;
use crate::api::chat_completion::{group_directive_draft, GroupProvider};
use crate::api::group_chat::{
    execution, formatter, social, GroupDetailsDto, GroupMessageDto, GroupReactionDto,
    GroupReplyWave, GroupSpeakerPlanDto,
};
use crate::api::provider_config::{is_image_provider_ready_internal, CharacterCardDto};
use crate::api::web_search::quick_city_weather;
use crate::background_inbox::{unique_id, write_group_inbox_event, GroupInbox};
use crate::living_timeline::{
    ensure_daily_plan_and_live_state, group_wake_live, Energy, LiveCharacterState,
};
use crate::memory::{now_ms, RecallQuery};

#[cfg(test)]
mod tests;

const WAVE_TTL: i64 = 4 * MINUTE;
const PREPARE_BUDGET: Duration = Duration::from_secs(62);
const REPLY_BUDGET: Duration = Duration::from_secs(17);
const PLAN_BUDGET: Duration = Duration::from_secs(8);

struct Flight {
    lane: AsyncMutex<()>,
    changes: watch::Sender<()>,
}

fn flight(store: &Store, group: &str) -> Arc<Flight> {
    type Key = (PathBuf, String);
    static FLIGHTS: LazyLock<Mutex<HashMap<Key, Weak<Flight>>>> = LazyLock::new(Default::default);
    let mut flights = FLIGHTS.lock().expect("proactive groups");
    let key = (store.data_dir().to_owned(), group.to_owned());
    if let Some(flight) = flights.get(&key).and_then(Weak::upgrade) {
        return flight;
    }
    flights.retain(|_, value| value.strong_count() > 0);
    let active = Arc::new(Flight {
        lane: AsyncMutex::new(()),
        changes: watch::channel(()).0,
    });
    flights.insert(key, Arc::downgrade(&active));
    active
}

pub(in crate::api::group_chat) fn wake_changed(store: &Store, group: &str) {
    flight(store, group).changes.send_replace(());
}

#[derive(Deserialize, Serialize)]
struct Step {
    message: Option<GroupMessageDto>,
    reactions: Vec<GroupReactionDto>,
}

#[derive(Deserialize, Serialize)]
struct WavePayload {
    seed: u64,
    starter: String,
    offset: i32,
    event_count: u8,
    message_count: u8,
    steps: Option<VecDeque<Step>>,
}

struct Wave {
    id: String,
    start: i64,
    next: i64,
    typing: Option<String>,
    payload: WavePayload,
}

#[derive(Serialize)]
pub(crate) struct Tick {
    ok: bool,
    group_id: String,
    enabled: bool,
    wave_id: Option<String>,
    typing_name: Option<String>,
    next_step_at_ms: Option<i64>,
    next_wake_at_ms: Option<i64>,
    #[serde(flatten)]
    delivery: Option<Notification>,
}

#[derive(Serialize)]
struct Notification {
    notification_worthy: bool,
    group_name: String,
    effective_user_name: String,
    event_id: String,
    message_id: Option<String>,
    sender_card_id: Option<String>,
    sender_name: Option<String>,
    sender_avatar_path: Option<String>,
    text: Option<String>,
    mentions_user: bool,
    sent_at_ms: Option<i64>,
    wave_message_index: Option<u8>,
}

impl Tick {
    fn new(config: ProactiveGroupConfigDto) -> Self {
        Self {
            ok: true,
            group_id: config.group_id,
            enabled: config.enabled,
            wave_id: config.active_wave_id,
            typing_name: config.typing_name,
            next_step_at_ms: config.next_step_at_ms,
            next_wake_at_ms: config.next_wake_at_ms,
            delivery: None,
        }
    }
}

fn read_wave(db: &Connection, group: &str) -> DbResult<Option<Wave>> {
    let row = db.prepare_cached(
        "SELECT wave_id,started_at_ms,next_step_at_ms,typing_name,payload_json FROM proactive_group_waves WHERE group_id=?1",
    )?.query_row([group], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get::<_, String>(4)?))
    }).optional()?;
    row.map(|(id, start, next, typing, json)| {
        Ok(Wave {
            id,
            start,
            next,
            typing,
            payload: serde_json::from_str(&json)?,
        })
    })
    .transpose()
}

fn save_wave(db: &Connection, group: &str, wave: &Wave) -> DbResult<()> {
    db.prepare_cached(
        "INSERT INTO proactive_group_waves(group_id,wave_id,started_at_ms,next_step_at_ms,typing_name,payload_json)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(group_id) DO UPDATE SET next_step_at_ms=excluded.next_step_at_ms,
              typing_name=excluded.typing_name,payload_json=excluded.payload_json",
    )?.execute(params![group, wave.id, wave.start, wave.next, wave.typing, serde_json::to_string(&wave.payload)?])?;
    Ok(())
}

struct Candidate {
    card: CharacterCardDto,
    nickname: String,
    live: LiveCharacterState,
    weather: String,
    cached_plan: bool,
    weight: u64,
}

fn is_awake(plan: &crate::living_timeline::DailyPlan, at: i64, offset: i32) -> bool {
    let minute = resolve_local_clock(at, offset).minute_of_day;
    group_wake_awake(&plan.slots[find_slot_index(&plan.slots, minute)])
}

fn candidates(
    db: &Connection,
    group: &GroupDetailsDto,
    cards: &[CharacterCardDto],
    at: i64,
    offset: i32,
) -> DbResult<Vec<Candidate>> {
    let mut pool = Vec::new();
    for member in &group.members {
        let Some(card) = cards.iter().find(|card| card.id == member.card_id) else {
            continue;
        };
        if GroupProvider::configured(&card.id).is_none() {
            continue;
        }
        let plan = group_wake_plan(db, card, at, offset)?;
        if !is_awake(&plan, at, offset) {
            continue;
        }
        let live = group_wake_live(db, card, &plan, at, offset)?;
        let condition = live.condition_at(at);
        if condition.availability == Availability::Busy {
            continue;
        }
        let weight = match (condition.availability, condition.energy) {
            (Availability::Available, Energy::High) => 150,
            (Availability::Available, Energy::Normal) => 115,
            (Availability::Available, Energy::Low) => 70,
            _ => 48,
        };
        let recent = member
            .last_spoke_at_ms
            .is_some_and(|last| at - last < 25 * MINUTE);
        pool.push(Candidate {
            card: card.clone(),
            nickname: member.nickname.clone(),
            live,
            weather: plan.weather_summary,
            cached_plan: plan.generated_at_ms > 0,
            weight: if recent { weight * 3 / 4 } else { weight },
        });
    }
    Ok(pool)
}

fn weighted_pick<T>(options: &[(T, u64)], roll: u64) -> Option<&T> {
    let total = options.iter().map(|(_, weight)| *weight).sum::<u64>();
    if total == 0 {
        return None;
    }
    let mut needle = roll % total;
    for (candidate, weight) in options {
        if needle < *weight {
            return Some(candidate);
        }
        needle -= weight;
    }
    unreachable!("nonempty positive weight")
}

fn select_starter<'a>(
    options: &'a [Candidate],
    last: Option<&str>,
    roll: u64,
) -> Option<&'a Candidate> {
    let weighted = options
        .iter()
        .filter(|candidate| Some(candidate.card.id.as_str()) != last)
        .map(|candidate| (candidate, candidate.weight))
        .collect::<Vec<_>>();
    weighted_pick(&weighted, roll).copied()
}

fn wave_limit(seed: u64) -> usize {
    match (seed >> 15) % 100 {
        0..=33 => 1,
        34..=72 => 2,
        _ => 3,
    }
}

fn message_delay_ms(seed: u64, delivered: u8) -> i64 {
    6_000 + ((seed.rotate_right(u32::from(delivered) * 13) % 9_001) as i64)
}

fn claim(
    db: &Connection,
    group_id: &str,
    expected: &str,
    at: i64,
    offset: i32,
) -> DbResult<Option<Wave>> {
    let mut state = read_state(db, group_id)?;
    if !state.enabled {
        return Ok(None);
    }
    if let Some(wave) = read_wave(db, group_id)? {
        if at - wave.start > WAVE_TTL {
            cancel_wave(db, group_id)?;
            if wave.payload.message_count == 0 {
                state.wake_at = next_wake(
                    db,
                    group_id,
                    &state,
                    at,
                    offset,
                    RETRY_GAP,
                    secure_random_u64(),
                )?;
                write_state(db, group_id, &state)?;
            }
            return Ok(None);
        }
        return Ok(
            ((expected.is_empty() || expected == wave.id) && wave.next <= at).then_some(wave),
        );
    }
    if !expected.is_empty() || state.paused() {
        return Ok(None);
    }
    let seed = secure_random_u64();
    let local_date = resolve_local_clock(at, offset).local_date;
    if state.offset != offset {
        state.offset = offset;
        state.roll_day(group_id, &local_date);
        state.wake_at = next_wake(db, group_id, &state, at, offset, RETRY_GAP, seed)?;
        write_state(db, group_id, &state)?;
        return Ok(None);
    }
    if state.wake_at.is_none_or(|wake| wake > at) {
        return Ok(None);
    }
    state.roll_day(group_id, &local_date);
    let group = storage::details(db, group_id)?;
    let pool = candidates(db, &group, &all_character_cards_snapshot(), at, offset)?;
    let proposed = select_starter(&pool, state.last_starter.as_deref(), seed.rotate_right(25));
    if let Some(starter) =
        proposed.filter(|_| group.members.len() >= 2 && state.sent < state.target)
    {
        let wave = Wave {
            id: unique_id("group_proactive"),
            start: at,
            next: at,
            typing: Some(starter.nickname.clone()),
            payload: WavePayload {
                seed,
                starter: starter.card.id.clone(),
                offset,
                event_count: 0,
                message_count: 0,
                steps: None,
            },
        };
        write_state(db, group_id, &state)?;
        save_wave(db, group_id, &wave)?;
        Ok(Some(wave))
    } else {
        state.wake_at = next_wake(db, group_id, &state, at, offset, RETRY_GAP, seed)?;
        write_state(db, group_id, &state)?;
        Ok(None)
    }
}

pub(crate) async fn tick(
    store: &Store,
    group: &str,
    expected: &str,
    at: i64,
    offset: i32,
) -> DbResult<Tick> {
    let active = flight(store, group);
    let _lane = active.lane.lock().await;
    let mut changes = active.changes.subscribe();
    let offset = normalize_offset(offset);
    let Some(mut wave) = store.write_with(|db| claim(db, group, expected, at, offset))? else {
        return Ok(Tick::new(load_config(store, group, at, offset)?));
    };
    if wave.payload.steps.is_none() {
        let prepared = tokio::select! {
            biased;
            _ = changes.changed() => return Ok(Tick::new(load_config(store, group, at, offset)?)),
            result = tokio::time::timeout(PREPARE_BUDGET, prepare(store, group, &wave)) => result,
        };
        let prepared = prepared.unwrap_or_else(|_| Ok(VecDeque::new()))?;
        let ready_at = now_ms().max(at);
        let valid = store.write_with(|db| {
            if !wave_status(db, group)?.is_some_and(|(id, _, _)| id == wave.id) {
                return Ok(false);
            }
            if prepared.is_empty() {
                cancel_wave(db, group)?;
                let mut state = read_state(db, group)?;
                state.wake_at = next_wake(
                    db,
                    group,
                    &state,
                    ready_at,
                    offset,
                    RETRY_GAP,
                    wave.payload.seed,
                )?;
                write_state(db, group, &state)?;
                return Ok(false);
            }
            wave.payload.steps = Some(prepared);
            save_wave(db, group, &wave)?;
            Ok(true)
        })?;
        if !valid {
            return Ok(Tick::new(load_config(store, group, ready_at, offset)?));
        }
    }
    let cards = all_character_cards_snapshot();
    let (result, message) = store
        .write_with(|db| commit(store, db, group, &wave.id, now_ms().max(at), offset, &cards))?;
    if let Some(message) = &message {
        execution::observe_sticker(store, group, message);
    }
    Ok(result)
}

fn relation_strength(impression: &str, age_ms: i64) -> u64 {
    let fresh = (14 * DAY - age_ms.max(0)).max(0) as u64 * 100 / (14 * DAY) as u64;
    let negative = ["回避", "不对付", "疏远", "反感", "不喜欢", "敌对", "不熟"]
        .iter()
        .any(|hint| impression.contains(hint));
    if negative {
        100 - fresh / 2
    } else {
        100 + fresh * 2
    }
}

fn peer_weights<'a>(
    db: &Connection,
    group: &str,
    pool: &'a [Candidate],
    previous: &str,
    used: &HashSet<String>,
    mentions: &[String],
    at: i64,
) -> DbResult<Vec<(&'a Candidate, u64)>> {
    let mut relation = db.prepare_cached(
        "SELECT impression,updated_at_ms FROM group_member_relations
         WHERE group_id=?1 AND from_card_id=?2 AND to_card_id=?3",
    )?;
    let mut available = Vec::new();
    for candidate in pool.iter().filter(|item| !used.contains(&item.card.id)) {
        let card = &candidate.card.id;
        let score = relation
            .query_row(params![group, card, previous], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .optional()?
            .map_or(100, |(impression, updated)| {
                relation_strength(&impression, at - updated)
            });
        let mention = if mentions.contains(card) { 4 } else { 1 };
        available.push((candidate, candidate.weight * score * mention));
    }
    Ok(available)
}

async fn prepare(store: &Store, group_id: &str, wave: &Wave) -> DbResult<VecDeque<Step>> {
    let at = wave.start;
    let offset = wave.payload.offset;
    let cards = all_character_cards_snapshot();
    let (details, pool) = store.read_with(|db| {
        let details = storage::details(db, group_id)?;
        let pool = candidates(db, &details, &cards, at, offset)?;
        Ok((details, pool))
    })?;
    let Some(starter) = pool
        .iter()
        .find(|candidate| candidate.card.id == wave.payload.starter)
    else {
        return Ok(VecDeque::new());
    };
    // Only the reserved starter can lazily generate today's plan. Scheduling
    // still uses cached private-plan readiness, without reusing its scene text.
    let refreshed = !starter.cached_plan
        && tokio::time::timeout(
            PLAN_BUDGET,
            ensure_daily_plan_and_live_state(store, &starter.card, at, offset),
        )
        .await
        .is_ok_and(|res| res.is_ok());
    let pool = if refreshed {
        store.read_with(|db| candidates(db, &details, &cards, at, offset))?
    } else {
        pool
    };
    let Some(starter) = pool
        .iter()
        .find(|candidate| candidate.card.id == wave.payload.starter)
    else {
        return Ok(VecDeque::new());
    };
    let weather = if starter.weather.is_empty() {
        let hint = if starter.card.scene.is_empty() {
            &starter.card.character_setting
        } else {
            &starter.card.scene
        };
        quick_city_weather(hint).await.unwrap_or_default()
    } else {
        starter.weather.clone()
    };
    let seed = wave.payload.seed;
    let (mut window, mut excluded, old, stickers_ready, sticker_labels) = store.read_with(|db| {
        let tx = db.unchecked_transaction()?;
        let window = storage::prompt_window(&tx, group_id)?;
        let (_, excluded) = storage::sticker_context(&tx, group_id, &wave.id, false)?;
        let old = if (seed >> 37) % 100 < 24 {
            storage::older_proactive_quote(&tx, group_id, &starter.card.id, at, seed >> 49)?
        } else {
            None
        };
        Ok((window, excluded, old, crate::stickers::ready(&tx)?, crate::stickers::label_summary(&tx)?))
    })?;
    for id in window.messages
        .iter()
        .rev()
        .filter_map(|row| row.sticker_id.as_ref())
        .take(8)
    {
        if !excluded.contains(id) {
            excluded.push(id.clone());
        }
    }
    let limit = wave_limit(seed);
    let mention_user = (seed >> 25) % 100 < 28;
    let scene_exchange = (seed >> 45) % 100 < 72;
    let let_react = limit == 3 && !(seed >> 55).is_multiple_of(3);
    let mut used = HashSet::from([starter.card.id.clone()]);
    let mut steps = VecDeque::new();
    let mut current = starter;
    let mut previous: Option<GroupMessageDto> = None;
    let mut has_sticker = false;
    let mut has_ping = false;
    for index in 0..limit {
        let first = index == 0;
        let when = at + if first { 0 } else { index as i64 * 10_000 };
        if let Some(step) = draft(
            store,
            &details,
            &window,
            current,
            previous.as_ref(),
            Scene {
                at: when,
                offset,
                weather: &weather,
                old: old.as_ref().filter(|_| first),
                scene_exchange,
                mention_user: mention_user && !has_ping,
                allow_sticker: stickers_ready && !has_sticker,
                sticker_labels: &sticker_labels,
                can_react: let_react && !first,
            },
            &excluded,
        )
        .await?
        {
            if let Some(row) = &step.message {
                has_sticker |= row.sticker.is_some();
                has_ping |= row.mentions_user;
                window.messages.push(row.clone());
                previous = Some(row.clone());
            }
            if previous.is_some() {
                steps.push_back(step);
            }
        }
        if index + 1 == limit {
            break;
        }
        let last = previous.as_ref();
        let previous_card = last
            .and_then(|row| row.sender_card_id.as_deref())
            .unwrap_or(&current.card.id);
        let mentioned = last.map_or(&[][..], |row| row.mentioned_card_ids.as_slice());
        let pool = store.read_with(|db| {
            peer_weights(db, group_id, &pool, previous_card, &used, mentioned, when)
        })?;
        let Some(peer) = weighted_pick(&pool, seed.rotate_right(11 + index as u32 * 17)).copied()
        else {
            break;
        };
        current = peer;
        used.insert(peer.card.id.clone());
    }
    // In a livelier wave one or two other awake members can react to a
    // peer's line without another model call.
    if let Some(step) = steps.back_mut().filter(|_| let_react) {
        let target = step
            .reactions
            .first()
            .and_then(|reaction| reaction.message_id.clone())
            .or_else(|| previous.as_ref().map(|row| row.message_id.clone()));
        if let Some(target) = target {
            let actor = window.messages
                .iter()
                .find(|row| row.message_id == target)
                .and_then(|row| row.sender_card_id.as_deref());
            let emoji = step
                .reactions
                .first()
                .map_or("😂", |reaction| reaction.emoji.as_str())
                .to_owned();
            let standbys = pool.iter().filter(|candidate| {
                !used.contains(&candidate.card.id) && Some(candidate.card.id.as_str()) != actor
            });
            for candidate in standbys.take(1 + (seed & 1) as usize) {
                step.reactions.push(GroupReactionDto {
                    card_id: candidate.card.id.clone(),
                    emoji: emoji.clone(),
                    message_id: Some(target.clone()),
                });
            }
        }
    }
    Ok(steps)
}

struct Scene<'a> {
    at: i64,
    offset: i32,
    weather: &'a str,
    old: Option<&'a GroupMessageDto>,
    scene_exchange: bool,
    mention_user: bool,
    allow_sticker: bool,
    sticker_labels: &'a [String],
    can_react: bool,
}

async fn draft(
    store: &Store,
    group: &GroupDetailsDto,
    window: &storage::PromptWindow,
    candidate: &Candidate,
    previous: Option<&GroupMessageDto>,
    scene: Scene<'_>,
    excluded: &[String],
) -> DbResult<Option<Step>> {
    let card = &candidate.card;
    let Some(provider) = GroupProvider::configured(&card.id) else {
        return Ok(None);
    };
    let group_id = &group.group.group_id;
    let mut intent = if let Some(peer) = previous {
        format!(
            "这是群友自己顺嘴接茬的一刻。接{}刚发的那句，从你现在的处境自然搭话。",
            peer.sender_name
        )
    } else if scene.scene_exchange {
        "你正好有空，随手在群里发一句。优先聊此刻手边的事、星期几、已知天气，或群里自己人才懂的梗。"
            .into()
    } else {
        "你正好有空，在群里丢个随手吐槽、闪念或表情，像朋友自己冒泡。".into()
    };
    intent.push_str(" 只发一个简短气泡。");
    if scene.mention_user {
        intent.push_str(" 真和用户有关时可以顺嘴艾特一次。");
    } else {
        intent.push_str(" 话是对群友说的，别艾特用户。");
    }
    if scene.old.is_some() {
        intent.push_str(" 有自然的接点就用 old_quote_slot 翻一下群里的旧茬。");
    }
    if scene.can_react {
        intent.push_str(" 可以顺手用 REACT 给上一位群友，也允许只点表情。");
    }
    let speaker = GroupSpeakerPlanDto {
        card_id: card.id.clone(),
        after_card_id: previous.and_then(|row| row.sender_card_id.clone()),
        wave: GroupReplyWave::First,
        not_before_ms: scene.at,
        brief: true,
        intent,
    };
    let date = resolve_local_clock(scene.at, scene.offset).local_date;
    let query_text = crate::stickers::without_captions(
        previous.map_or(&candidate.live.activity, |row| &row.content),
    );
    let query = RecallQuery::new(false, [(query_text.as_ref(), None)]).with_current_text(
        &query_text,
        None,
        scene.at,
    );
    let memory =
        store.read_with(|db| storage::social_context(db, group_id, &card.id, &date, &query))?;
    let prompt = formatter::format_with_proactive(
        card,
        group,
        &window.messages,
        formatter::Current {
            speaker: &speaker,
            search_user_id: None,
            local_offset_minutes: scene.offset,
            is_system_event: false,
            quoted: scene.old,
            after: previous.map_or(&[], std::slice::from_ref),
            now: scene.at,
            live: Some(&candidate.live),
            condition: candidate.live.condition_at(scene.at),
            sticker_allowed: scene.allow_sticker,
            sticker_labels: scene.sticker_labels,
            sticker_requested: false,
            image: is_image_provider_ready_internal(&card.id).then_some(formatter::ImagePermission::Blocked),
            recall_allowed: false,
            photos: Vec::new(),
            bubbles: 1,
            memory,
            recent_threads: &window.recent_threads,
            addressed_card_ids: &[],
            merged_user_message_ids: &[],
            away_members: &[],
            interrupted_mid_wave: false,
            self_followup: false,
        },
        Some(formatter::ProactiveCurrent {
            weather: scene.weather,
            mention_user: scene.mention_user,
        }),
    );
    let Some(raw) = provider
        .proactive_reply(group_id, &card.id, &prompt.system, &prompt.turns, &prompt.tail, REPLY_BUDGET)
        .await
    else {
        return Ok(None);
    };
    let clean = formatter::clean_reply(&raw, card, group);
    let mut parsed = group_directive_draft(&clean);
    let media = if let Some(query) = parsed.take_sticker_query().filter(|_| scene.allow_sticker) {
        let style =
            store.read_with(|db| social::style_weights(db, group_id, &card.id, scene.at))?;
        crate::stickers::retrieve_with_style(store, card, &query, excluded, &style)?
    } else {
        None
    };
    let reaction = scene
        .can_react
        .then(|| parsed.reaction(&prompt.quote_ids))
        .flatten()
        .and_then(|(emoji, reference)| {
            let target = reference
                .and_then(|id| {
                    window.messages
                        .iter()
                        .chain(scene.old)
                        .find(|row| row.message_id == id)
                })
                .or(previous)
                .filter(|row| {
                    !row.recalled
                        && !row.is_system_event
                        && row.sender_card_id.as_deref() != Some(&card.id)
                })?;
            Some(GroupReactionDto {
                card_id: card.id.clone(),
                emoji,
                message_id: Some(target.message_id.clone()),
            })
        });
    let quote_candidates: Vec<&GroupMessageDto> =
        window.messages.iter().chain(scene.old).collect();
    let message = parsed
        .proactive_piece(media.is_some(), &prompt.quote_ids, |text| {
            social::mention_ranges(text, &card.id, group)
        })
        .and_then(|mut piece| {
            let own_cleaned = formatter::clean_own_label(
                &piece.content,
                [&candidate.nickname, &card.name, &card.remark_name],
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
                        group,
                    );
                }
            }
            let mut text = social::unwrap_bracketed_mentions(&quote_cleaned, &card.id, group);
            if !scene.mention_user {
                strip_user_pings(&mut text, &card.id, group);
            }
            let sticker = media.as_ref().filter(|_| piece.is_sticker()).cloned();
            if text.is_empty() && sticker.is_none() {
                return None;
            }
            let tags = social::mentions(&text, &card.id, group);
            Some(GroupMessageDto {
                position: 0,
                message_id: unique_id("group_msg"),
                sender_card_id: Some(card.id.clone()),
                sender_name: candidate.nickname.clone(),
                content: text,
                mentioned_card_ids: social::mentioned_cards(&tags),
                is_mention_all: false,
                is_system_event: false,
                mentions_user: tags.iter().any(|tag| tag.is_user),
                mention_tags: (!tags.is_empty()).then_some(tags),
                reactions: Vec::new(),
                sticker_id: sticker.as_ref().and_then(|item| item.sticker_id.clone()),
                sticker_desc: sticker.as_ref().and_then(|item| item.description.clone()),
                sticker,
                photo_count: 0,
                photo_desc: None,
                reply_to_message_id: piece.reply_to,
                sent_at_ms: scene.at,
                local_date: date.clone(),
                local_offset_minutes: scene.offset,
                recalled: false,
            })
        });
    Ok((message.is_some() || reaction.is_some()).then(|| Step {
        message,
        reactions: reaction.into_iter().collect(),
    }))
}

fn strip_user_pings(text: &mut String, card: &str, group: &GroupDetailsDto) {
    for tag in social::mentions(text, card, group)
        .iter()
        .rev()
        .filter(|tag| tag.is_user)
    {
        let mut utf16 = 0;
        if let Some((start, marker)) = text.char_indices().find(|(_, ch)| {
            let before = utf16;
            utf16 += ch.len_utf16() as u32;
            before == tag.start
        }) {
            text.replace_range(start..start + marker.len_utf8(), "");
        }
    }
}

fn commit(
    store: &Store,
    db: &Connection,
    group: &str,
    wave_id: &str,
    at: i64,
    offset: i32,
    cards: &[CharacterCardDto],
) -> DbResult<(Tick, Option<GroupMessageDto>)> {
    let local_date = resolve_local_clock(at, offset).local_date;
    let Some(mut wave) = read_wave(db, group)?.filter(|wave| wave.id == wave_id && wave.next <= at)
    else {
        return Ok((Tick::new(config(db, group, &local_date)?), None));
    };
    let steps = wave.payload.steps.as_mut().ok_or("群聊波次尚未准备完成")?;
    let step = steps.pop_front().ok_or("群聊波次为空")?;
    let mut message = None;
    let mut notification = None;
    let mut state = read_state(db, group)?;
    if let Some(mut row) = step.message {
        let card_id = row.sender_card_id.clone().ok_or("群聊主动消息缺少角色")?;
        if let Some(nickname) = storage::member_name(db, group, &card_id)? {
            let card = cards.iter().find(|card| card.id == card_id);
            let alive = if let Some(card) = card {
                let plan = group_wake_plan(db, card, at, offset)?;
                is_awake(&plan, at, offset)
                    && group_wake_live(db, card, &plan, at, offset)?
                        .condition_at(at)
                        .availability
                        != Availability::Busy
            } else {
                false
            };
            if alive && execution::archive_ai_sticker(store, db, group, &card_id, &mut row, at)? {
                row.sender_name = nickname;
                row.sent_at_ms = at;
                row.local_date = local_date.clone();
                row.local_offset_minutes = offset;
                if let Some(target) = row.reply_to_message_id.as_ref() {
                    if storage::message(db, group, target)?.is_none() {
                        row.reply_to_message_id = None;
                    }
                }
                row.mention_tags = row
                    .mention_tags
                    .take()
                    .map(|tags| {
                        tags.into_iter()
                            .filter_map(|tag| {
                                let valid = tag
                                    .card_id
                                    .as_deref()
                                    .map(|id| storage::is_member(db, group, id))
                                    .transpose();
                                match valid {
                                    Ok(Some(false)) => None,
                                    Ok(_) => Some(Ok(tag)),
                                    Err(error) => Some(Err(error)),
                                }
                            })
                            .collect::<DbResult<Vec<_>>>()
                    })
                    .transpose()?
                    .filter(|tags| !tags.is_empty());
                row.mentioned_card_ids =
                    social::mentioned_cards(row.mention_tags.as_deref().unwrap_or_default());
                let row = storage::insert(db, group, &wave.id, row)?;
                if wave.payload.message_count == 0 {
                    state.sent_wave(group, &local_date, &card_id, wave.start, at);
                    state.wake_at = next_wake(
                        db,
                        group,
                        &state,
                        at,
                        offset,
                        WAVE_GAP,
                        wave.payload.seed.rotate_right(17),
                    )?;
                    write_state(db, group, &state)?;
                }
                notification = Some((
                    wave.payload.message_count,
                    card.map(|card| card.avatar_path.clone()),
                ));
                wave.payload.message_count += 1;
                message = Some(row);
            }
        }
    }
    let mut reaction_message = None;
    for reaction in step.reactions {
        let Some(target) = reaction.message_id.as_deref() else {
            continue;
        };
        let Some(row) = storage::message(db, group, target)?.filter(|row| {
            !row.recalled
                && !row.is_system_event
                && row.sender_card_id.as_deref() != Some(&reaction.card_id)
                && row
                    .reactions
                    .iter()
                    .all(|saved| saved.card_id != reaction.card_id)
        }) else {
            continue;
        };
        if !storage::is_member(db, group, &reaction.card_id)? {
            continue;
        }
        storage::set_reaction(db, group, target, &reaction)?;
        if let Some(actor) = &row.sender_card_id {
            social::record_participation(db, group, actor, at, 0.62)?;
            if let Some(sticker) = &row.sticker {
                social::record_style(db, group, actor, &sticker.sha256, at)?;
            }
        }
        reaction_message = storage::message(db, group, target)?;
    }
    if !steps.is_empty() {
        wave.next = at + message_delay_ms(wave.payload.seed, wave.payload.event_count + 1);
        wave.typing = steps
            .front()
            .and_then(|step| step.message.as_ref())
            .map(|row| row.sender_name.clone());
        wave.payload.event_count += 1;
        save_wave(db, group, &wave)?;
    } else {
        cancel_wave(db, group)?;
        if wave.payload.message_count == 0 {
            state.wake_at = next_wake(db, group, &state, at, offset, RETRY_GAP, wave.payload.seed)?;
            write_state(db, group, &state)?;
        }
    }
    let mut result = Tick::new(config(db, group, &local_date)?);
    if message.is_some() || reaction_message.is_some() {
        let details = storage::details(db, group)?;
        let event_id = unique_id("evt_group_pro");
        write_group_inbox_event(
            db,
            group,
            &event_id,
            at,
            offset,
            GroupInbox {
                message: message.clone(),
                reaction_message,
                wave_id: wave.id.clone(),
                typing_name: result.typing_name.clone(),
                next_step_at_ms: result.next_step_at_ms,
            },
        )?;
        let row = message.as_ref();
        result.wave_id = Some(wave.id);
        result.delivery = Some(Notification {
            notification_worthy: row.is_some(),
            group_name: details.group.name,
            effective_user_name: details.effective_user_name,
            event_id,
            message_id: row.map(|row| row.message_id.clone()),
            sender_card_id: row.and_then(|row| row.sender_card_id.clone()),
            sender_name: row.map(|row| row.sender_name.clone()),
            sender_avatar_path: notification.as_ref().and_then(|(_, avatar)| avatar.clone()),
            text: row.map(|row| {
                if row.content.is_empty() && row.sticker.is_some() {
                    "[表情包]".into()
                } else {
                    row.content.clone()
                }
            }),
            mentions_user: row.is_some_and(|row| row.mentions_user),
            sent_at_ms: row.map(|row| row.sent_at_ms),
            wave_message_index: notification.map(|(index, _)| index),
        });
    }
    Ok((result, message))
}
