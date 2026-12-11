//! Opt-in group schedules and the durable cursor for one background wave.
mod wave;

use rusqlite::{params, Connection, OptionalExtension};

use super::{storage, Store};
use crate::api::proactive::ProactiveGroupConfigDto;
use crate::api::provider_config::{all_character_cards_snapshot, CharacterCardDto};
use crate::living_timeline::{
    find_slot_index, group_wake_awake, group_wake_plan, resolve_local_clock, Availability,
    TimelineSlot,
};
use crate::memory::DbResult;
use crate::proactive_engine::secure_random_u64;

pub(crate) use wave::tick;
pub(super) use wave::wake_changed;

const MINUTE: i64 = 60_000;
const DAY: i64 = 1440 * MINUTE;
const USER_GAP: i64 = 45 * MINUTE;
const WAVE_GAP: i64 = 65 * MINUTE;
const RETRY_GAP: i64 = 30 * MINUTE;
const UNREAD_LIMIT: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
#[flutter_rust_bridge::frb(ignore)]
struct State {
    enabled: bool,
    target: u32,
    backoff: u32,
    unread: u32,
    date: String,
    sent: u32,
    last_at: Option<i64>,
    last_starter: Option<String>,
    user_at: i64,
    wake_at: Option<i64>,
    offset: i32,
}

impl Default for State {
    #[flutter_rust_bridge::frb(ignore)]
    fn default() -> Self {
        Self {
            enabled: false,
            target: 3,
            backoff: UNREAD_LIMIT,
            unread: 0,
            date: String::new(),
            sent: 0,
            last_at: None,
            last_starter: None,
            user_at: 0,
            wake_at: None,
            offset: 0,
        }
    }
}

impl State {
    fn paused(&self) -> bool {
        self.unread >= self.backoff
    }

    fn roll_day(&mut self, group: &str, date: &str) {
        if self.date != date {
            self.date = date.to_owned();
            self.target = daily_target(forecast_seed(group, date));
            self.sent = 0;
        }
    }

    fn sent_wave(&mut self, group: &str, date: &str, speaker: &str, started_at: i64, at: i64) {
        self.roll_day(group, date);
        self.sent += 1;
        if self.user_at < started_at {
            self.unread += 1;
        }
        self.last_at = Some(at);
        self.last_starter = Some(speaker.to_owned());
    }
}

fn daily_target(seed: u64) -> u32 {
    3 + (seed & 1) as u32
}

fn read_state(db: &Connection, group: &str) -> DbResult<State> {
    Ok(db
        .prepare_cached(
            "SELECT enabled,daily_target_waves,unread_backoff_limit,consecutive_unread,
                sent_today_date,sent_today_count,last_proactive_at_ms,last_starter_card_id,
                last_user_activity_at_ms,next_wake_at_ms,local_offset_minutes
         FROM proactive_group_state WHERE group_id=?1",
        )?
        .query_row([group], |row| {
            Ok(State {
                enabled: row.get(0)?,
                target: row.get(1)?,
                backoff: row.get(2)?,
                unread: row.get(3)?,
                date: row.get(4)?,
                sent: row.get(5)?,
                last_at: row.get(6)?,
                last_starter: row.get(7)?,
                user_at: row.get(8)?,
                wake_at: row.get(9)?,
                offset: row.get(10)?,
            })
        })
        .optional()?
        .unwrap_or_default())
}

fn write_state(db: &Connection, group: &str, state: &State) -> DbResult<()> {
    db.prepare_cached(
        "INSERT INTO proactive_group_state(group_id,enabled,daily_target_waves,unread_backoff_limit,
             consecutive_unread,sent_today_date,sent_today_count,last_proactive_at_ms,
             last_starter_card_id,last_user_activity_at_ms,next_wake_at_ms,local_offset_minutes)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
         ON CONFLICT(group_id) DO UPDATE SET enabled=excluded.enabled,
             daily_target_waves=excluded.daily_target_waves,consecutive_unread=excluded.consecutive_unread,
             sent_today_date=excluded.sent_today_date,sent_today_count=excluded.sent_today_count,
             last_proactive_at_ms=excluded.last_proactive_at_ms,last_starter_card_id=excluded.last_starter_card_id,
             last_user_activity_at_ms=excluded.last_user_activity_at_ms,next_wake_at_ms=excluded.next_wake_at_ms,
             local_offset_minutes=excluded.local_offset_minutes",
    )?.execute(params![group, state.enabled, state.target, state.backoff, state.unread, state.date,
        state.sent, state.last_at, state.last_starter, state.user_at, state.wake_at, state.offset])?;
    Ok(())
}

fn wave_status(db: &Connection, group: &str) -> DbResult<Option<(String, Option<String>, i64)>> {
    Ok(db.prepare_cached("SELECT wave_id,typing_name,next_step_at_ms FROM proactive_group_waves WHERE group_id=?1")?
        .query_row([group], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).optional()?)
}

fn config(db: &Connection, group: &str, date: &str) -> DbResult<ProactiveGroupConfigDto> {
    let state = read_state(db, group)?;
    let (active_wave_id, typing_name, next_step_at_ms) = match wave_status(db, group)? {
        Some((id, name, at)) => (Some(id), name, Some(at)),
        None => (None, None, None),
    };
    Ok(ProactiveGroupConfigDto {
        group_id: group.into(),
        enabled: state.enabled,
        daily_target_waves: state.target,
        unread_backoff_limit: state.backoff,
        consecutive_unread: state.unread,
        sent_today_count: if state.date == date { state.sent } else { 0 },
        paused_for_unread: state.paused(),
        next_wake_at_ms: state.wake_at,
        last_proactive_at_ms: state.last_at,
        active_wave_id,
        typing_name,
        next_step_at_ms,
    })
}

pub(crate) fn list_configs(
    store: &Store,
    at: i64,
    offset: i32,
) -> DbResult<Vec<ProactiveGroupConfigDto>> {
    store.read_with(|db| {
        let tx = db.unchecked_transaction()?;
        let date = resolve_local_clock(at, offset).local_date;
        storage::list(&tx)?
            .iter()
            .map(|group| config(&tx, &group.group_id, &date))
            .collect()
    })
}

pub(crate) fn load_config(
    store: &Store,
    group: &str,
    at: i64,
    offset: i32,
) -> DbResult<ProactiveGroupConfigDto> {
    store.read_with(|db| {
        let tx = db.unchecked_transaction()?;
        config(&tx, group, &resolve_local_clock(at, offset).local_date)
    })
}

pub(crate) fn set_enabled(
    store: &Store,
    group: &str,
    enabled: bool,
    at: i64,
    offset: i32,
) -> DbResult<ProactiveGroupConfigDto> {
    let updated = store.write_with(|db| {
        storage::require_group(db, group)?;
        let mut state = read_state(db, group)?;
        state.enabled = enabled;
        let date = resolve_local_clock(at, offset).local_date;
        state.roll_day(group, &date);
        let offset = normalize_offset(offset);
        if !enabled {
            cancel_wave(db, group)?;
            state.wake_at = None;
        } else if state.wake_at.is_none() || state.offset != offset {
            state.wake_at = next_wake(
                db,
                group,
                &state,
                at,
                offset,
                RETRY_GAP,
                secure_random_u64(),
            )?;
        }
        state.offset = offset;
        write_state(db, group, &state)?;
        config(db, group, &date)
    })?;
    if !enabled {
        wake_changed(store, group);
    }
    Ok(updated)
}

pub(crate) fn record_open(
    store: &Store,
    group: &str,
    at: i64,
    offset: i32,
) -> DbResult<ProactiveGroupConfigDto> {
    store.write_with(|db| {
        let mut state = read_state(db, group)?;
        if state.enabled && at > state.user_at {
            reset_activity(db, group, &mut state, at, offset, false)?;
        }
        config(db, group, &resolve_local_clock(at, offset).local_date)
    })
}

fn reset_activity(
    db: &Connection,
    group: &str,
    state: &mut State,
    at: i64,
    offset: i32,
    interrupt: bool,
) -> DbResult<()> {
    let offset = normalize_offset(offset);
    state.roll_day(group, &resolve_local_clock(at, offset).local_date);
    state.unread = 0;
    state.user_at = state.user_at.max(at);
    if interrupt {
        cancel_wave(db, group)?;
    }
    if interrupt || state.offset != offset || state.wake_at.is_none_or(|wake| wake < at + USER_GAP)
    {
        state.wake_at = next_wake(db, group, state, at, offset, USER_GAP, secure_random_u64())?;
    }
    state.offset = offset;
    write_state(db, group, state)
}

pub(super) fn interrupt(db: &Connection, group: &str, at: i64, offset: i32) -> DbResult<()> {
    let mut state = read_state(db, group)?;
    if state.enabled {
        reset_activity(db, group, &mut state, at, offset, true)?;
    }
    Ok(())
}

pub(super) fn clear(db: &Connection, group: &str, delete: bool, at: i64) -> DbResult<()> {
    crate::background_inbox::clear_group_inbox(db, group)?;
    if delete {
        db.execute(
            "DELETE FROM proactive_group_state WHERE group_id=?1",
            [group],
        )?;
    } else {
        let state = read_state(db, group)?;
        interrupt(db, group, at, state.offset)?;
    }
    Ok(())
}

fn cancel_wave(db: &Connection, group: &str) -> DbResult<()> {
    db.execute(
        "DELETE FROM proactive_group_waves WHERE group_id=?1",
        [group],
    )?;
    Ok(())
}

fn normalize_offset(offset: i32) -> i32 {
    offset.clamp(-720, 840)
}

/// A timezone change invalidates the forecast, while an already-started wave
/// keeps its absolute delivery cursor across reboot and app upgrades.
pub(crate) fn restore_schedules(
    store: &Store,
    at: i64,
    offset: i32,
) -> DbResult<Vec<ProactiveGroupConfigDto>> {
    let offset = normalize_offset(offset);
    let date = resolve_local_clock(at, offset).local_date;
    store.write_with(|db| {
        let mut query = db.prepare_cached(
            "SELECT s.group_id FROM proactive_group_state s JOIN chat_groups g USING(group_id)
             WHERE s.enabled=1 AND g.deleted=0",
        )?;
        let groups = query
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        groups
            .into_iter()
            .map(|group| {
                let mut state = read_state(db, &group)?;
                if state.offset != offset || (!state.paused() && state.wake_at.is_none()) {
                    state.offset = offset;
                    state.roll_day(&group, &date);
                    state.wake_at = next_wake(
                        db,
                        &group,
                        &state,
                        at,
                        offset,
                        RETRY_GAP,
                        secure_random_u64(),
                    )?;
                    write_state(db, &group, &state)?;
                }
                config(db, &group, &date)
            })
            .collect()
    })
}

fn group_cards(db: &Connection, group: &str) -> DbResult<Vec<CharacterCardDto>> {
    let roster = storage::details(db, group)?;
    let cards = all_character_cards_snapshot();
    Ok(roster
        .members
        .into_iter()
        .filter_map(|member| cards.iter().find(|card| card.id == member.card_id).cloned())
        .collect())
}

fn forecast_seed(group: &str, date: &str) -> u64 {
    let digest = ring::digest::digest(&ring::digest::SHA256, format!("{group}:{date}").as_bytes());
    u64::from_le_bytes(digest.as_ref()[..8].try_into().expect("SHA-256 prefix"))
}

fn next_wake(
    db: &Connection,
    group: &str,
    state: &State,
    at: i64,
    offset: i32,
    gap: i64,
    seed: u64,
) -> DbResult<Option<i64>> {
    if !state.enabled || state.paused() {
        return Ok(None);
    }
    let cards = group_cards(db, group)?;
    let clock = resolve_local_clock(at, offset);
    let day_start = at - i64::from(clock.minute_of_day) * MINUTE - at.rem_euclid(MINUTE);
    let earliest = (at + gap)
        .max(state.user_at + USER_GAP)
        .max(state.last_at.unwrap_or_default() + WAVE_GAP);
    for day in 0..2 {
        if day == 0 && state.sent >= state.target {
            continue;
        }
        let start = day_start + day * DAY;
        let forecast_at = start.max(at);
        let plans = cards
            .iter()
            .map(|card| group_wake_plan(db, card, forecast_at, offset))
            .collect::<DbResult<Vec<_>>>()?;
        let slots = plans
            .iter()
            .map(|plan| plan.slots.as_slice())
            .collect::<Vec<_>>();
        let sent = if day == 0 { state.sent } else { 0 };
        let target = if day == 0 {
            state.target
        } else {
            daily_target(forecast_seed(
                group,
                &resolve_local_clock(start, offset).local_date,
            ))
        };
        if let Some(minute) = wake_minute(&slots, earliest - start, sent, target, seed) {
            return Ok(Some(start + minute * MINUTE));
        }
    }
    // A group without any current schedules or usable roles will recheck
    // later, even if every current member is busy all day.
    Ok(Some(if state.sent >= state.target {
        (day_start + DAY).max(earliest)
    } else {
        earliest.max(at + 3 * 60 * MINUTE)
    }))
}

fn wake_minute(
    slots: &[&[TimelineSlot]],
    earliest: i64,
    sent: u32,
    target: u32,
    seed: u64,
) -> Option<i64> {
    let windows = (0..1440_u16)
        .step_by(15)
        .filter_map(|minute| {
            let weight = slots
                .iter()
                .map(|plan| {
                    let slot = &plan[find_slot_index(plan, minute)];
                    if slot.condition.availability == Availability::Busy || !group_wake_awake(slot) {
                        return 0;
                    }
                    let available = if slot.condition.availability == Availability::Available {
                        3
                    } else {
                        1
                    };
                    let transition = if minute.saturating_sub(slot.start_minute) < 25 {
                        2
                    } else {
                        0
                    };
                    available + transition
                })
                .sum::<u64>();
            (weight > 0).then_some((minute, weight))
        })
        .collect::<Vec<_>>();
    let total = windows.iter().map(|(_, weight)| weight).sum::<u64>();
    // Place each wave in a different part of the day's available time mass.
    // When the device missed a slot, catch up at the next awake window.
    let quantile = total * (u64::from(sent) * 100 + 18 + seed % 65) / (u64::from(target) * 100);
    let mut cumulative = 0;
    let jitter = i64::try_from((seed >> 9) % 12).unwrap();
    windows.into_iter().find_map(|(minute, weight)| {
        cumulative += weight;
        let when = i64::from(minute) + jitter;
        (cumulative > quantile && when * MINUTE >= earliest).then_some(when)
    })
}
