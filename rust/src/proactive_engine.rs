use crate::api::reply_delivery::ReplyDeliveryTiming;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex as AsyncMutex;

use crate::api::provider_config::{display_name_for_card, CharacterCardDto};
use crate::background_inbox::{insert_proactive_inbox_event, pending_turns_for_card};
use crate::living_timeline::{
    advance_live_state_0token, ensure_daily_plan_and_live_state, format_live_timeline_tail,
    load_daily_plan, resolve_local_clock, DailyPlan, LiveCharacterState,
};
use crate::memory::{DbResult, RoleProactiveContext, Store};

static ROLE_LOCKS: LazyLock<Mutex<HashMap<String, Arc<AsyncMutex<()>>>>> =
    LazyLock::new(Mutex::default);

pub(crate) fn role_flight_lock(card_id: &str) -> Arc<AsyncMutex<()>> {
    let mut map = ROLE_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    map.entry(card_id.to_owned())
        .or_insert_with(|| Arc::new(AsyncMutex::new(())))
        .clone()
}

pub(crate) fn secure_random_u64() -> u64 {
    let mut bytes = [0u8; 8];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes);
    u64::from_le_bytes(bytes)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ProactiveRoleState {
    pub card_id: String,
    pub enabled: bool,
    pub daily_cap: u32,
    pub unread_backoff_limit: u32,
    pub consecutive_unread: u32,
    pub sent_today_date: String,
    pub sent_today_count: u32,
    pub last_proactive_at_ms: i64,
    pub last_user_msg_at_ms: i64,
    pub last_assistant_msg_at_ms: i64,
    pub next_wake_at_ms: Option<i64>,
    pub pending_followup: bool,
    pub last_slot_triggered: String,
    pub quiet_until_ms: i64,
    pub quiet_nights: bool,
}

impl ProactiveRoleState {
    pub(crate) fn default_for(card_id: &str) -> Self {
        Self {
            card_id: card_id.to_owned(),
            enabled: false, // Strictly OFF by default
            daily_cap: 2,
            unread_backoff_limit: 2,
            consecutive_unread: 0,
            sent_today_date: String::new(),
            sent_today_count: 0,
            last_proactive_at_ms: 0,
            last_user_msg_at_ms: 0,
            last_assistant_msg_at_ms: 0,
            next_wake_at_ms: None,
            pending_followup: false,
            last_slot_triggered: String::new(),
            quiet_until_ms: 0,
            quiet_nights: false,
        }
    }

    fn allowed_at(&self, at: i64, offset: i32) -> i64 {
        let at = at.max(self.quiet_until_ms);
        if !self.quiet_nights {
            return at;
        }
        let minute = i64::from(resolve_local_clock(at, offset).minute_of_day);
        if (480..1380).contains(&minute) {
            at
        } else {
            at - at.rem_euclid(60_000) + (480 - minute).rem_euclid(1440) * 60_000
        }
    }

    pub(crate) fn sent_count_for_day(&self, local_date: &str) -> u32 {
        if self.sent_today_date == local_date {
            self.sent_today_count
        } else {
            0
        }
    }

    pub(crate) fn is_paused_for_unread(&self) -> bool {
        self.consecutive_unread >= self.unread_backoff_limit.max(1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkipReason {
    Disabled,
    DailyCapReached,
    UnreadBackoff,
    TooSoonAfterLast,
    NotYetDue,
    ValueGateSkip,
    Quiet,
    UserActive,
}

impl SkipReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::DailyCapReached => "daily_cap_reached",
            Self::UnreadBackoff => "unread_backoff",
            Self::TooSoonAfterLast => "too_soon",
            Self::NotYetDue => "not_yet_due",
            Self::Quiet => "quiet",
            Self::ValueGateSkip => "value_gate_skip",
            Self::UserActive => "user_active",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stage1Decision {
    Eligible { priority_commitment: bool },
    Skip(SkipReason),
}

/// Pure 0-Token Stage 1 Gate.
/// Note: Intentionally contains NO hardcoded quiet-hours / sleep cutoff;
/// OS DND handles muting and role activity naturally follows persona + scene + daily timeline.
pub(crate) fn evaluate_stage1_gate(
    state: &ProactiveRoleState,
    has_due_commitment: bool,
    now_ms: i64,
    local_date: &str,
) -> Stage1Decision {
    if !state.enabled {
        return Stage1Decision::Skip(SkipReason::Disabled);
    }
    if state.sent_count_for_day(local_date) >= state.daily_cap.max(1) {
        return Stage1Decision::Skip(SkipReason::DailyCapReached);
    }
    if state.is_paused_for_unread() {
        return Stage1Decision::Skip(SkipReason::UnreadBackoff);
    }
    if state.last_proactive_at_ms > 0
        && !state.pending_followup
        && !has_due_commitment
        && now_ms.saturating_sub(state.last_proactive_at_ms) < 45 * 60_000
    {
        return Stage1Decision::Skip(SkipReason::TooSoonAfterLast);
    }
    if let Some(wake) = state.next_wake_at_ms {
        if !has_due_commitment && now_ms < wake {
            return Stage1Decision::Skip(SkipReason::NotYetDue);
        }
    }
    Stage1Decision::Eligible {
        priority_commitment: has_due_commitment,
    }
}

/// Computes the next independent wake timestamp for `state` using multi-rhythm rules:
/// 1. Due commitment priority trigger
/// 2. Low-probability 10–25 min post-chat follow-up check
/// 3. Natural alignment with timeline slot transitions + per-role ±20–45 min random jitter.
pub(crate) fn compute_next_wake_at_ms(
    state: &ProactiveRoleState,
    plan: Option<&DailyPlan>,
    has_due_commitment: bool,
    now_ms: i64,
    offset_minutes: i32,
    rng_roll: u64,
) -> Option<i64> {
    next_candidate(
        state,
        plan,
        has_due_commitment,
        now_ms,
        offset_minutes,
        rng_roll,
    )
    .map(|at| state.allowed_at(at, offset_minutes))
}

fn next_candidate(
    state: &ProactiveRoleState,
    plan: Option<&DailyPlan>,
    has_due_commitment: bool,
    now_ms: i64,
    offset_minutes: i32,
    rng_roll: u64,
) -> Option<i64> {
    if !state.enabled || state.is_paused_for_unread() {
        return None;
    }
    let clock = resolve_local_clock(now_ms, offset_minutes);
    let sent_today = state.sent_count_for_day(&clock.local_date);

    // If daily cap reached, schedule for tomorrow's morning active window + jitter.
    if sent_today >= state.daily_cap.max(1) {
        let minutes_left_today = (1440 - i64::from(clock.minute_of_day)).max(1);
        let morning_minute = 8 * 60 + 30 + ((rng_roll % 46) as i64); // 08:30..09:15
        return Some(now_ms + (minutes_left_today + morning_minute) * 60_000);
    }

    // Priority 1: Due commitment trigger (within 5-15 min if not sent very recently).
    if has_due_commitment && now_ms.saturating_sub(state.last_proactive_at_ms) >= 20 * 60_000 {
        let delay_min = 4 + ((rng_roll % 11) as i64); // 4..14 min
        return Some(now_ms + delay_min * 60_000);
    }

    // Priority 2: Low-probability (~25%) post-chat follow-up check (10..25 min).
    if state.pending_followup && (rng_roll % 100) < 25 {
        let delay_min = 10 + (((rng_roll >> 8) % 16) as i64); // 10..25 min
        return Some(now_ms + delay_min * 60_000);
    }

    // Priority 3: Natural timeline slot transition + signed jitter ±(20..=45) min.
    let jitter_mag = 20 + (((rng_roll >> 16) % 26) as i64); // 20..=45
    let jitter_signed = if ((rng_roll >> 24) & 1) == 0 {
        jitter_mag
    } else {
        -jitter_mag
    };

    let current_min = i64::from(clock.minute_of_day);
    let target_delta_min = if let Some(p) = plan {
        let next_slot_start = p
            .slots
            .iter()
            .map(|s| i64::from(s.start_minute))
            .find(|&start| start > current_min + 25);
        match next_slot_start {
            Some(start) => (start - current_min + jitter_signed).max(30),
            None => {
                // Near end of day -> next daytime slot tomorrow morning + jitter.
                let minutes_left_today = (1440 - current_min).max(1);
                (minutes_left_today + 9 * 60 + jitter_signed).max(60)
            }
        }
    } else {
        // Fallback 2-3 hour natural interval + jitter.
        (150 + jitter_signed).max(35)
    };

    Some(now_ms + target_delta_min * 60_000)
}

pub(crate) fn load_proactive_state(
    store: &Store,
    card_id: &str,
) -> Result<ProactiveRoleState, String> {
    store
        .read_with(|conn| read_proactive_state(conn, card_id))
        .map_err(|e| e.to_string())
}

fn read_proactive_state(conn: &Connection, card_id: &str) -> DbResult<ProactiveRoleState> {
    let row = conn
        .prepare_cached(
            "SELECT enabled, daily_cap, unread_backoff_limit, consecutive_unread,
                    sent_today_date, sent_today_count, last_proactive_at_ms,
                    last_user_msg_at_ms, last_assistant_msg_at_ms, next_wake_at_ms,
                    pending_followup, last_slot_triggered, coalesce(q.until_ms,0), coalesce(q.nights,0)
             FROM proactive_role_state LEFT JOIN role_quiet q USING(card_id) WHERE card_id=?1",
        )?
        .query_row([card_id], |r| {
            Ok(ProactiveRoleState {
                card_id: card_id.to_owned(),
                enabled: r.get::<_, i64>(0)? != 0,
                daily_cap: r.get::<_, i64>(1)?.max(1) as u32,
                unread_backoff_limit: r.get::<_, i64>(2)?.max(1) as u32,
                consecutive_unread: r.get::<_, i64>(3)?.max(0) as u32,
                sent_today_date: r.get(4)?,
                sent_today_count: r.get::<_, i64>(5)?.max(0) as u32,
                last_proactive_at_ms: r.get(6)?,
                last_user_msg_at_ms: r.get(7)?,
                last_assistant_msg_at_ms: r.get(8)?,
                next_wake_at_ms: r.get(9)?,
                pending_followup: r.get::<_, i64>(10)? != 0,
                last_slot_triggered: r.get(11)?,
                quiet_until_ms: r.get(12)?,
                quiet_nights: r.get(13)?,
            })
        })
        .optional()?;
    Ok(row.unwrap_or_else(|| ProactiveRoleState::default_for(card_id)))
}

#[cfg(test)]
pub(crate) fn save_proactive_state(
    store: &Store,
    state: &ProactiveRoleState,
) -> Result<(), String> {
    store
        .write_with(|tx| write_proactive_state(tx, state))
        .map_err(|e| e.to_string())
}

fn write_proactive_state(conn: &Connection, state: &ProactiveRoleState) -> DbResult<()> {
    conn.execute(
        "INSERT INTO proactive_role_state(
            card_id, enabled, daily_cap, unread_backoff_limit, consecutive_unread,
            sent_today_date, sent_today_count, last_proactive_at_ms,
            last_user_msg_at_ms, last_assistant_msg_at_ms, next_wake_at_ms,
            pending_followup, last_slot_triggered
         ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
         ON CONFLICT(card_id) DO UPDATE SET
           enabled=excluded.enabled,
           daily_cap=excluded.daily_cap,
           unread_backoff_limit=excluded.unread_backoff_limit,
           consecutive_unread=excluded.consecutive_unread,
           sent_today_date=excluded.sent_today_date,
           sent_today_count=excluded.sent_today_count,
           last_proactive_at_ms=excluded.last_proactive_at_ms,
           last_user_msg_at_ms=excluded.last_user_msg_at_ms,
           last_assistant_msg_at_ms=excluded.last_assistant_msg_at_ms,
           next_wake_at_ms=excluded.next_wake_at_ms,
           pending_followup=excluded.pending_followup,
           last_slot_triggered=excluded.last_slot_triggered",
        params![
            state.card_id,
            if state.enabled { 1 } else { 0 },
            i64::from(state.daily_cap),
            i64::from(state.unread_backoff_limit),
            i64::from(state.consecutive_unread),
            state.sent_today_date,
            i64::from(state.sent_today_count),
            state.last_proactive_at_ms,
            state.last_user_msg_at_ms,
            state.last_assistant_msg_at_ms,
            state.next_wake_at_ms,
            if state.pending_followup { 1 } else { 0 },
            state.last_slot_triggered,
        ],
    )?;
    Ok(())
}

pub(crate) enum TickCommit<T> {
    Committed(T),
    Skipped(SkipReason, Option<i64>),
}

// Both the activity check and the inbox write hold the same SQLite write lock.
pub(crate) fn commit_tick<T>(
    store: &Store,
    state: &ProactiveRoleState,
    write: impl FnOnce(&Transaction<'_>) -> DbResult<T>,
) -> Result<TickCommit<T>, String> {
    store
        .write_with(|tx| {
            let current = read_proactive_state(tx, &state.card_id)?;
            if current.last_user_msg_at_ms > state.last_user_msg_at_ms {
                return Ok(TickCommit::Skipped(
                    SkipReason::UserActive,
                    current.next_wake_at_ms,
                ));
            }
            if !current.enabled {
                return Ok(TickCommit::Skipped(SkipReason::Disabled, None));
            }
            if (current.quiet_until_ms, current.quiet_nights)
                != (state.quiet_until_ms, state.quiet_nights)
            {
                return Ok(TickCommit::Skipped(
                    SkipReason::Quiet,
                    current.next_wake_at_ms,
                ));
            }
            write_proactive_state(tx, state)?;
            Ok(TickCommit::Committed(write(tx)?))
        })
        .map_err(|e| e.to_string())
}

pub(crate) fn set_quiet(
    store: &Store,
    card: &str,
    until: i64,
    nights: bool,
    now: i64,
    offset: i32,
) -> Result<ProactiveRoleState, String> {
    if until > now.saturating_add(48 * 3_600_000) {
        return Err("暂停时间不正确".into());
    }
    let plan = load_daily_plan(store, card, now, offset)?;
    let due = due_for_role(store, card, now, offset)?;
    store
        .write_with(|tx| {
            let mut state = read_proactive_state(tx, card)?;
            if !state.enabled {
                return Err("该角色未开启主动消息".into());
            }
            state.quiet_nights = nights;
            state.quiet_until_ms = if until > now { until } else { 0 };
            tx.execute(
                "INSERT INTO role_quiet(card_id,until_ms,nights) VALUES(?1,?2,?3)
            ON CONFLICT(card_id) DO UPDATE SET until_ms=excluded.until_ms,nights=excluded.nights",
                params![card, state.quiet_until_ms, nights],
            )?;
            state.next_wake_at_ms = compute_next_wake_at_ms(
                &state,
                plan.as_ref(),
                due,
                now,
                offset,
                secure_random_u64(),
            );
            write_proactive_state(tx, &state)?;
            Ok(state)
        })
        .map_err(|e| e.to_string())
}

pub(crate) fn set_role_proactive_enabled_internal(
    store: &Store,
    card_id: &str,
    enabled: bool,
    now_ms: i64,
    offset_minutes: i32,
    rng_roll: u64,
) -> Result<ProactiveRoleState, String> {
    let plan = if enabled {
        load_daily_plan(store, card_id, now_ms, offset_minutes)?
    } else {
        None
    };
    let has_due = enabled && due_for_role(store, card_id, now_ms, offset_minutes)?;
    store
        .write_with(|tx| {
            let mut state = read_proactive_state(tx, card_id)?;
            state.enabled = enabled;
            if enabled {
                if state.next_wake_at_ms.is_none() {
                    state.next_wake_at_ms = compute_next_wake_at_ms(
                        &state,
                        plan.as_ref(),
                        has_due,
                        now_ms,
                        offset_minutes,
                        rng_roll,
                    );
                }
            } else {
                state.next_wake_at_ms = None;
                state.pending_followup = false;
            }
            write_proactive_state(tx, &state)?;
            Ok(state)
        })
        .map_err(|e| e.to_string())
}

/// Marks a user send immediately and resets unread backoff.
/// Only the newest send can change the clock, including when a job retries.
pub(crate) fn record_user_activity_internal(
    store: &Store,
    card_id: &str,
    now_ms: i64,
    offset_minutes: i32,
    rng_roll: u64,
) -> Result<Option<i64>, String> {
    let (state, is_new) = store
        .write_with(|tx| {
            let mut state = read_proactive_state(tx, card_id)?;
            if now_ms <= state.last_user_msg_at_ms {
                return Ok((state, false));
            }
            state.consecutive_unread = 0;
            state.last_user_msg_at_ms = now_ms;
            if state.enabled {
                state.pending_followup = true;
                state.next_wake_at_ms =
                    compute_next_wake_at_ms(&state, None, false, now_ms, offset_minutes, rng_roll);
            }
            write_proactive_state(tx, &state)?;
            Ok((state, true))
        })
        .map_err(|e| e.to_string())?;
    if !is_new || !state.enabled {
        return Ok(state.next_wake_at_ms);
    }
    let plan = load_daily_plan(store, card_id, now_ms, offset_minutes)?;
    let has_due = due_for_role(store, card_id, now_ms, offset_minutes)?;
    let next = compute_next_wake_at_ms(
        &state,
        plan.as_ref(),
        has_due,
        now_ms,
        offset_minutes,
        rng_roll,
    );
    store
        .write_with(|tx| {
            let current = read_proactive_state(tx, card_id)?;
            if current != state {
                return Ok(current.next_wake_at_ms);
            }
            tx.execute(
                "UPDATE proactive_role_state SET next_wake_at_ms=?2 WHERE card_id=?1",
                params![card_id, next],
            )?;
            Ok(next)
        })
        .map_err(|e| e.to_string())
}

fn due_for_role(
    store: &Store,
    card_id: &str,
    now_ms: i64,
    offset_minutes: i32,
) -> Result<bool, String> {
    let clock = resolve_local_clock(now_ms, offset_minutes);
    store
        .has_due_commitment_fast(card_id, &clock.local_date, now_ms)
        .map_err(|e| e.to_string())
}

pub(crate) fn has_due_commitment(role_ctx: &RoleProactiveContext, today: &str) -> bool {
    role_ctx.memories.iter().any(|m| m.due_on(today))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProactiveTickAction {
    Sent,
    Skip,
    Error,
}

#[derive(Debug, Clone)]
pub(crate) struct ProactiveTickOutcome {
    pub action: ProactiveTickAction,
    pub skip_reason: String,
    pub event_id: String,
    pub card_id: String,
    pub conversation_id: String,
    pub display_name: String,
    pub avatar_path: String,
    pub bubbles: Vec<String>,
    pub delivery_timing: Vec<ReplyDeliveryTiming>,
    pub next_wake_epoch_ms: Option<i64>,
    pub error_message: String,
}

pub(crate) async fn execute_proactive_tick(
    store: &Store,
    card: &CharacterCardDto,
    now_ms: i64,
    offset_minutes: i32,
) -> ProactiveTickOutcome {
    let card_id = card.id.clone();
    execute_proactive_tick_with_runner(
        store,
        card,
        now_ms,
        offset_minutes,
        secure_random_u64(),
        |system, user| async move {
            crate::api::chat_completion::complete_plain_prompt(
                Some(&card_id),
                None,
                &system,
                &user,
                320,
                0.75,
            )
            .await
            .map(|(text, _)| text)
            .map_err(|(err, _)| err)
        },
    )
    .await
}

pub(crate) async fn execute_proactive_tick_with_runner<F, Fut>(
    store: &Store,
    card: &CharacterCardDto,
    now_ms: i64,
    offset_minutes: i32,
    rng_roll: u64,
    stage2_runner: F,
) -> ProactiveTickOutcome
where
    F: FnOnce(String, String) -> Fut,
    Fut: Future<Output = Result<String, String>>,
{
    let lock = role_flight_lock(&card.id);
    let _guard = lock.lock().await;
    let started = Instant::now();
    let clock = resolve_local_clock(now_ms, offset_minutes);
    let mut outcome = ProactiveTickOutcome {
        action: ProactiveTickAction::Skip,
        skip_reason: String::new(),
        event_id: String::new(),
        card_id: card.id.clone(),
        conversation_id: format!("chat_proactive_{}", card.id),
        display_name: display_name_for_card(card),
        avatar_path: card.avatar_path.clone(),
        bubbles: Vec::new(),
        delivery_timing: Vec::new(),
        next_wake_epoch_ms: None,
        error_message: String::new(),
    };

    let result: Result<(), String> = async {
        let mut state = load_proactive_state(store, &card.id)?;
        outcome.next_wake_epoch_ms = state.next_wake_at_ms;
        if state.enabled && state.allowed_at(now_ms, offset_minutes) > now_ms {
            outcome.skip_reason = SkipReason::Quiet.as_str().to_owned();
            state.next_wake_at_ms = state
                .next_wake_at_ms
                .map(|wake| state.allowed_at(wake.max(now_ms), offset_minutes));
            outcome.accept_commit(&state, commit_tick(store, &state, |_| Ok(()))?);
            return Ok(());
        }
        // Stage 1 fast path: skip memory scans entirely when disabled, capped,
        // or paused for unread backoff.
        if !state.enabled
            || state.sent_count_for_day(&clock.local_date) >= state.daily_cap.max(1)
            || state.is_paused_for_unread()
        {
            let Stage1Decision::Skip(reason) =
                evaluate_stage1_gate(&state, false, now_ms, &clock.local_date)
            else {
                unreachable!("fast path covers only disabled/cap/unread skips");
            };
            outcome.skip_reason = reason.as_str().to_owned();
            if state.enabled {
                let has_due = store
                    .has_due_commitment_fast(&card.id, &clock.local_date, now_ms)
                    .map_err(|e| e.to_string())?;
                let plan = load_daily_plan(store, &card.id, now_ms, offset_minutes)?;
                state.pending_followup = false;
                state.next_wake_at_ms = compute_next_wake_at_ms(
                    &state,
                    plan.as_ref(),
                    has_due,
                    now_ms,
                    offset_minutes,
                    rng_roll,
                );
                outcome.accept_commit(&state, commit_tick(store, &state, |_| Ok(()))?);
            }
            return Ok(());
        }
        let has_due = store
            .has_due_commitment_fast(&card.id, &clock.local_date, now_ms)
            .map_err(|e| e.to_string())?;
        if let Stage1Decision::Skip(reason) =
            evaluate_stage1_gate(&state, has_due, now_ms, &clock.local_date)
        {
            outcome.skip_reason = reason.as_str().to_owned();
            if reason != SkipReason::NotYetDue {
                let plan = load_daily_plan(store, &card.id, now_ms, offset_minutes)?;
                state.pending_followup = false;
                state.next_wake_at_ms = compute_next_wake_at_ms(
                    &state,
                    plan.as_ref(),
                    has_due,
                    now_ms,
                    offset_minutes,
                    rng_roll,
                );
                outcome.accept_commit(&state, commit_tick(store, &state, |_| Ok(()))?);
            }
            return Ok(());
        }
        let role_ctx = store
            .role_context_for_proactive(&card.id, &clock.local_date, now_ms, 10)
            .map_err(|e| e.to_string())?;
        if let Some(conversation_id) = &role_ctx.conversation_id {
            outcome.conversation_id.clone_from(conversation_id);
        }

        let (plan, live) =
            ensure_daily_plan_and_live_state(store, card, now_ms, offset_minutes).await?;
        let pending_turns = pending_turns_for_card(store, &card.id)?;
        let (system, mut user) = build_stage2_prompt(
            card,
            &role_ctx,
            &state,
            &pending_turns,
            &plan,
            &live,
            now_ms,
            offset_minutes,
        );
        let checkin = store
            .reserve_event_checkin(&card.id, &clock.local_date, now_ms)
            .map_err(|e| e.to_string())?;
        if let Some(event) = &checkin {
            user.push_str(&format!(
                "\npost_event_checkins: {}\n{}",
                event.prompt(),
                crate::memory::CHECKIN_GUIDANCE,
            ));
        }

        let response = stage2_runner(system, user).await.map(|raw| {
            let (body, checked) = crate::api::chat_completion::proactive_reply_body(&raw);
            let trimmed = body.trim();
            let bubbles = if trimmed.eq_ignore_ascii_case("SKIP")
                || trimmed.eq_ignore_ascii_case("[[SKIP]]")
            {
                Vec::new()
            } else {
                crate::api::chat_completion::segmentation::local_bubbles(trimmed)
            };
            (bubbles, checked)
        });
        let finished_at_ms = now_ms + started.elapsed().as_millis() as i64;
        state.pending_followup = false;
        let (bubbles, checked) = match response {
            Ok((bubbles, checked)) if !bubbles.is_empty() => (bubbles, checked),
            response => {
                state.next_wake_at_ms = compute_next_wake_at_ms(
                    &state,
                    Some(&plan),
                    false,
                    finished_at_ms,
                    offset_minutes,
                    rng_roll,
                );
                outcome.skip_reason = SkipReason::ValueGateSkip.as_str().to_owned();
                if outcome
                    .accept_commit(&state, commit_tick(store, &state, |_| Ok(()))?)
                    .is_some()
                {
                    response?;
                }
                return Ok(());
            }
        };

        let (plan, live) =
            advance_live_state_0token(store, &card.id, finished_at_ms, offset_minutes)?
                .unwrap_or((plan, live));
        let resume = state.allowed_at(finished_at_ms, offset_minutes);
        if resume > finished_at_ms {
            outcome.skip_reason = SkipReason::Quiet.as_str().to_owned();
            state.next_wake_at_ms = Some(resume);
            outcome.accept_commit(&state, commit_tick(store, &state, |_| Ok(()))?);
            return Ok(());
        }
        let attention = live.attention_at(finished_at_ms);
        let sent_day = resolve_local_clock(finished_at_ms, offset_minutes).local_date;
        if state.sent_today_date != sent_day {
            state.sent_today_date = sent_day;
            state.sent_today_count = 0;
        }
        state.sent_today_count += 1;
        state.consecutive_unread += 1;
        state.last_proactive_at_ms = finished_at_ms;
        state.last_assistant_msg_at_ms = finished_at_ms;
        state.last_slot_triggered = format!("{}:{}", live.local_date, live.slot_index);
        state.next_wake_at_ms = compute_next_wake_at_ms(
            &state,
            Some(&plan),
            false,
            finished_at_ms,
            offset_minutes,
            rng_roll,
        );

        let commit = insert_proactive_inbox_event(
            store,
            &state,
            &outcome.conversation_id,
            &bubbles,
            attention,
            now_ms,
            finished_at_ms,
            offset_minutes,
            |tx| {
                if let Some(event) = &checkin {
                    if let Some(line) = event.delivery_line(&bubbles, checked) {
                        event.stage_delivery(tx, line)?;
                    }
                }
                Ok(())
            },
        )?;
        if let Some((event_id, delivery_timing)) = outcome.accept_commit(&state, commit) {
            outcome.action = ProactiveTickAction::Sent;
            outcome.event_id = event_id;
            outcome.delivery_timing = delivery_timing;
            outcome.bubbles = bubbles;
        }
        Ok(())
    }
    .await;

    if let Err(error) = result {
        outcome.action = ProactiveTickAction::Error;
        outcome.skip_reason.clear();
        outcome.error_message = error;
    }
    outcome
}

impl ProactiveTickOutcome {
    fn accept_commit<T>(&mut self, state: &ProactiveRoleState, commit: TickCommit<T>) -> Option<T> {
        match commit {
            TickCommit::Committed(value) => {
                self.next_wake_epoch_ms = state.next_wake_at_ms;
                Some(value)
            }
            TickCommit::Skipped(reason, wake) => {
                self.skip_reason = reason.as_str().to_owned();
                self.next_wake_epoch_ms = wake;
                None
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::too_many_arguments, reason = "keep the private proactive prompt contract explicit")]
pub(crate) fn build_stage2_prompt_for_test(
    card: &CharacterCardDto,
    role_ctx: &RoleProactiveContext,
    state: &ProactiveRoleState,
    pending_turns: &[(bool, String, i64)],
    plan: &DailyPlan,
    live: &LiveCharacterState,
    now_ms: i64,
    offset_minutes: i32,
) -> (String, String) {
    build_stage2_prompt(card, role_ctx, state, pending_turns, plan, live, now_ms, offset_minutes)
}

#[allow(clippy::too_many_arguments, reason = "keep the private proactive prompt contract explicit")]
fn build_stage2_prompt(
    card: &CharacterCardDto,
    role_ctx: &RoleProactiveContext,
    state: &ProactiveRoleState,
    pending_turns: &[(bool, String, i64)],
    plan: &DailyPlan,
    live: &LiveCharacterState,
    now_ms: i64,
    offset_minutes: i32,
) -> (String, String) {
    let system = crate::api::provider_config::compose_role_system_prompt_with(
        card,
        crate::api::provider_config::RolePromptOptions {
            include_user_identity: true,
            include_private_relationship: true,
        },
        "<proactive_protocols>\n\
像熟人突然想起对方一样自然发消息，长短随兴致走，说完就停，角色卡是性格底色而非台词本。\n\
- 睡眠、正忙或没有自然由头时，严格只输出：SKIP\n\
- 发送时直接输出正文，每个换行一条气泡，不输出内部标签；仅需明显停顿时首行附 [[PACE:B]] 或 [[PACE:C]]。\n\
</proactive_protocols>",
    );

    let timeline_tail = format_live_timeline_tail(now_ms, offset_minutes, true, plan, live);
    let last_user_at = role_ctx.recent_turns.iter().filter(|turn| turn.is_user)
        .map(|turn| turn.sent_at_ms)
        .chain(pending_turns.iter().filter(|(user, _, _)| *user).map(|(_, _, at)| *at))
        .fold(state.last_user_msg_at_ms, i64::max);
    let since_user = if last_user_at > 0 {
        let delta = crate::chat_time::SignedDuration::from_millis((now_ms - last_user_at).max(0));
        crate::api::chat_completion::format_elapsed(delta)
    } else {
        "尚未记录对方发言".into()
    };
    let mut user_sections = vec![
        format!("[实时生活脉搏]\n{timeline_tail}"),
        format!(
            "[联系分寸]\n连续未读的主动消息：{} 条。距对方上次发言：{since_user}。",
            state.consecutive_unread
        ),
    ];

    if !role_ctx.impression.trim().is_empty() {
        user_sections.push(format!("[长期印象]\n{}", role_ctx.impression.trim()));
    }
    if !role_ctx.dream_topics.is_empty() {
        user_sections.push(format!(
            "[近期沉淀的主题脉络]\n{}",
            role_ctx.dream_topics.join("\n")
        ));
    }
    if !role_ctx.memories.is_empty() {
        user_sections.push(format!(
            "[重要记忆与待跟进约定]\n{}",
            role_ctx.memory_lines(8)
        ));
    }
    if !role_ctx.continuity.relationship.is_empty() {
        user_sections.push(format!(
            "[关系与进展]\n{}",
            role_ctx.continuity.relationship.join("\n")
        ));
    }
    if !role_ctx.continuity.self_events.is_empty() {
        user_sections.push(format!(
            "[你已说过的近况，有新进展再提，不要重复播报]\n{}",
            role_ctx.continuity.self_events.join("\n")
        ));
    }
    if !role_ctx.recent_states.is_empty() {
        user_sections.push(format!(
            "[对方临时近况，不推断长期性格]\n{}",
            role_ctx.recent_states.join("\n")
        ));
    }

    let mut history_lines = Vec::new();
    for t in role_ctx.recent_turns.iter().rev().take(8).rev() {
        let who = if t.is_user { "对方" } else { "你" };
        history_lines.push(format!("{who}：{}", t.content.trim()));
    }
    for (is_user, text, _) in pending_turns {
        let who = if *is_user { "对方" } else { "你" };
        history_lines.push(format!("{who}：{}", text.trim()));
    }
    if !history_lines.is_empty() {
        user_sections.push(format!("[最近对话]\n{}", history_lines.join("\n")));
    }

    user_sections
        .push("请判断此刻是否主动发消息。不发请只回复 SKIP；发送请直接写消息内容。".into());
    (system, user_sections.join("\n\n"))
}
