use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex};

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex as AsyncMutex;

use crate::api::provider_config::{
    display_name_for_card,
    strip_thinking_blocks, CharacterCardDto,
};
use crate::background_inbox::{insert_proactive_inbox_event, pending_turns_for_card};
use crate::living_timeline::{
    ensure_daily_plan_and_live_state, format_live_timeline_tail, resolve_local_clock, DailyPlan,
    LiveCharacterState,
};
use crate::memory::{RoleProactiveContext, Store};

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
}

impl SkipReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::DailyCapReached => "daily_cap_reached",
            Self::UnreadBackoff => "unread_backoff",
            Self::TooSoonAfterLast => "too_soon",
            Self::NotYetDue => "not_yet_due",
            Self::ValueGateSkip => "value_gate_skip",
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
        .read_with(|conn| {
            let row = conn
                .prepare_cached(
                    "SELECT enabled, daily_cap, unread_backoff_limit, consecutive_unread,
                            sent_today_date, sent_today_count, last_proactive_at_ms,
                            last_user_msg_at_ms, last_assistant_msg_at_ms, next_wake_at_ms,
                            pending_followup, last_slot_triggered
                     FROM proactive_role_state WHERE card_id=?1",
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
                    })
                })
                .optional()?;
            Ok(row.unwrap_or_else(|| ProactiveRoleState::default_for(card_id)))
        })
        .map_err(|e| e.to_string())
}

pub(crate) fn save_proactive_state(
    store: &Store,
    state: &ProactiveRoleState,
) -> Result<(), String> {
    store
        .write_with(|tx| {
            tx.execute(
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
    let mut state = load_proactive_state(store, card_id)?;
    state.enabled = enabled;
    let clock = resolve_local_clock(now_ms, offset_minutes);
    if enabled {
        let plan = crate::living_timeline::load_daily_plan(store, card_id, &clock.local_date)?;
        let role_ctx = store
            .role_context_for_proactive(card_id, &clock.local_date, now_ms, 2)
            .map_err(|e| e.to_string())?;
        let has_due = has_due_commitment(&role_ctx, &clock.local_date);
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
    save_proactive_state(store, &state)?;
    Ok(state)
}

/// Resets `consecutive_unread = 0`, marks recent user chat activity, and schedules
/// optional low-probability post-chat follow-up if enabled.
pub(crate) fn record_user_activity_internal(
    store: &Store,
    card_id: &str,
    now_ms: i64,
    offset_minutes: i32,
    rng_roll: u64,
) -> Result<Option<i64>, String> {
    let mut state = load_proactive_state(store, card_id)?;
    state.consecutive_unread = 0;
    state.last_user_msg_at_ms = now_ms;
    if state.enabled {
        state.pending_followup = true;
        let clock = resolve_local_clock(now_ms, offset_minutes);
        let plan = crate::living_timeline::load_daily_plan(store, card_id, &clock.local_date)?;
        let role_ctx = store
            .role_context_for_proactive(card_id, &clock.local_date, now_ms, 2)
            .map_err(|e| e.to_string())?;
        let has_due = has_due_commitment(&role_ctx, &clock.local_date);
        state.next_wake_at_ms = compute_next_wake_at_ms(
            &state,
            plan.as_ref(),
            has_due,
            now_ms,
            offset_minutes,
            rng_roll,
        );
    }
    save_proactive_state(store, &state)?;
    Ok(state.next_wake_at_ms)
}

pub(crate) fn has_due_commitment(role_ctx: &RoleProactiveContext, today: &str) -> bool {
    role_ctx.memories.iter().any(|m| {
        m.expires_on.as_deref() == Some(today)
            || (m.kind == 1 && m.content.contains(today))
    })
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

    let display_name = display_name_for_card(card);
    let clock = resolve_local_clock(now_ms, offset_minutes);
    let state_and_memory = load_proactive_state(store, &card.id).and_then(|state| {
        let context = store.role_context_for_proactive(&card.id, &clock.local_date, now_ms, 10)
            .map_err(|e| e.to_string())?;
        Ok((state, context))
    });
    let (mut state, role_ctx) = match state_and_memory {
        Ok(pair) => pair,
        Err(e) => {
            return ProactiveTickOutcome {
                action: ProactiveTickAction::Error,
                skip_reason: String::new(),
                event_id: String::new(),
                card_id: card.id.clone(),
                conversation_id: String::new(),
                display_name,
                avatar_path: card.avatar_path.clone(),
                bubbles: Vec::new(),
                next_wake_epoch_ms: None,
                error_message: e,
            }
        }
    };

    let has_due = has_due_commitment(&role_ctx, &clock.local_date);

    // Stage 1: 0-Token gate
    match evaluate_stage1_gate(&state, has_due, now_ms, &clock.local_date) {
        Stage1Decision::Skip(reason) => {
            let plan = crate::living_timeline::load_daily_plan(store, &card.id, &clock.local_date)
                .ok()
                .flatten();
            if state.enabled && reason != SkipReason::NotYetDue {
                state.pending_followup = false;
                state.next_wake_at_ms = compute_next_wake_at_ms(
                    &state,
                    plan.as_ref(),
                    has_due,
                    now_ms,
                    offset_minutes,
                    rng_roll,
                );
                let _ = save_proactive_state(store, &state);
            }
            return ProactiveTickOutcome {
                action: ProactiveTickAction::Skip,
                skip_reason: reason.as_str().to_string(),
                event_id: String::new(),
                card_id: card.id.clone(),
                conversation_id: role_ctx
                    .conversation_id
                    .unwrap_or_else(|| format!("chat_proactive_{}", card.id)),
                display_name,
                avatar_path: card.avatar_path.clone(),
                bubbles: Vec::new(),
                next_wake_epoch_ms: state.next_wake_at_ms,
                error_message: String::new(),
            };
        }
        Stage1Decision::Eligible { .. } => {}
    }

    // Ensure lazy L2 timeline + live state (0-Token if already generated today).
    let (plan, live) =
        match ensure_daily_plan_and_live_state(store, card, now_ms, offset_minutes).await {
            Ok(v) => v,
            Err(e) => {
                return ProactiveTickOutcome {
                    action: ProactiveTickAction::Error,
                    skip_reason: String::new(),
                    event_id: String::new(),
                    card_id: card.id.clone(),
                    conversation_id: role_ctx
                        .conversation_id
                        .unwrap_or_else(|| format!("chat_proactive_{}", card.id)),
                    display_name,
                    avatar_path: card.avatar_path.clone(),
                    bubbles: Vec::new(),
                    next_wake_epoch_ms: state.next_wake_at_ms,
                    error_message: e,
                }
            }
        };

    let conv_id = role_ctx
        .conversation_id
        .clone()
        .unwrap_or_else(|| format!("chat_proactive_{}", card.id));
    let pending_turns = pending_turns_for_card(store, &card.id).unwrap_or_default();
    let (system, mut user) = build_stage2_prompt(
        card,
        &role_ctx,
        &pending_turns,
        &plan,
        &live,
        now_ms,
        offset_minutes,
    );

    let mut checkin = store.reserve_event_checkin(&card.id, &clock.local_date, now_ms).unwrap_or(None);
    if let Some(event) = &checkin {
        user.push_str(&format!("\npost_event_checkins: {}\n{}", serde_json::json!([{"date":event.date,"event":event.content}]), crate::memory::CHECKIN_GUIDANCE));
    }
    let raw_reply = match stage2_runner(system, user).await {
        Ok(r) => r,
        Err(e) => {
            state.pending_followup = false;
            state.next_wake_at_ms = compute_next_wake_at_ms(
                &state,
                Some(&plan),
                false,
                now_ms,
                offset_minutes,
                rng_roll,
            );
            let _ = save_proactive_state(store, &state);
            return ProactiveTickOutcome {
                action: ProactiveTickAction::Error,
                skip_reason: String::new(),
                event_id: String::new(),
                card_id: card.id.clone(),
                conversation_id: conv_id,
                display_name,
                avatar_path: card.avatar_path.clone(),
                bubbles: Vec::new(),
                next_wake_epoch_ms: state.next_wake_at_ms,
                error_message: e,
            };
        }
    };

    let cleaned = strip_thinking_blocks(&raw_reply);
    let (body, checked) = crate::api::chat_completion::proactive_reply_body(&cleaned);
    let trimmed = body.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("SKIP")
        || trimmed.eq_ignore_ascii_case("[[SKIP]]")
    {
        state.pending_followup = false;
        state.next_wake_at_ms = compute_next_wake_at_ms(
            &state,
            Some(&plan),
            false,
            now_ms,
            offset_minutes,
            rng_roll,
        );
        let _ = save_proactive_state(store, &state);
        return ProactiveTickOutcome {
            action: ProactiveTickAction::Skip,
            skip_reason: SkipReason::ValueGateSkip.as_str().to_string(),
            event_id: String::new(),
            card_id: card.id.clone(),
            conversation_id: conv_id,
            display_name,
            avatar_path: card.avatar_path.clone(),
            bubbles: Vec::new(),
            next_wake_epoch_ms: state.next_wake_at_ms,
            error_message: String::new(),
        };
    }

    let bubbles = crate::api::chat_completion::segmentation::local_bubbles(trimmed);
    if bubbles.is_empty() {
        state.pending_followup = false;
        state.next_wake_at_ms = compute_next_wake_at_ms(
            &state,
            Some(&plan),
            false,
            now_ms,
            offset_minutes,
            rng_roll,
        );
        let _ = save_proactive_state(store, &state);
        return ProactiveTickOutcome {
            action: ProactiveTickAction::Skip,
            skip_reason: SkipReason::ValueGateSkip.as_str().to_string(),
            event_id: String::new(),
            card_id: card.id.clone(),
            conversation_id: conv_id,
            display_name,
            avatar_path: card.avatar_path.clone(),
            bubbles: Vec::new(),
            next_wake_epoch_ms: state.next_wake_at_ms,
            error_message: String::new(),
        };
    }

    if let Some(event) = &mut checkin {
        if let Err(error) = event.prepare_delivery(&bubbles, checked) {
            return ProactiveTickOutcome {
                action: ProactiveTickAction::Error, error_message: error.to_string(), card_id: card.id.clone(),
                conversation_id: conv_id, display_name, avatar_path: card.avatar_path.clone(),
                bubbles: Vec::new(), event_id: String::new(), skip_reason: String::new(), next_wake_epoch_ms: state.next_wake_at_ms,
            };
        }
    }

    // Update counters and persist into shared background_inbox atomically.
    if state.sent_today_date != clock.local_date {
        state.sent_today_date = clock.local_date.clone();
        state.sent_today_count = 0;
    }
    state.sent_today_count += 1;
    state.consecutive_unread += 1;
    state.last_proactive_at_ms = now_ms;
    state.last_assistant_msg_at_ms = now_ms;
    state.pending_followup = false;
    state.last_slot_triggered = format!("{}:{}", clock.local_date, live.slot_index);
    state.next_wake_at_ms = compute_next_wake_at_ms(
        &state,
        Some(&plan),
        false,
        now_ms,
        offset_minutes,
        rng_roll,
    );
    if let Err(e) = save_proactive_state(store, &state) {
        return ProactiveTickOutcome {
            action: ProactiveTickAction::Error,
            skip_reason: String::new(),
            event_id: String::new(),
            card_id: card.id.clone(),
            conversation_id: conv_id,
            display_name,
            avatar_path: card.avatar_path.clone(),
            bubbles: Vec::new(),
            next_wake_epoch_ms: state.next_wake_at_ms,
            error_message: e,
        };
    }

    let event_id = match insert_proactive_inbox_event(
        store,
        &card.id,
        &conv_id,
        &bubbles,
        now_ms,
        offset_minutes,
    ) {
        Ok(id) => id,
        Err(e) => {
            return ProactiveTickOutcome {
                action: ProactiveTickAction::Error,
                skip_reason: String::new(),
                event_id: String::new(),
                card_id: card.id.clone(),
                conversation_id: conv_id,
                display_name,
                avatar_path: card.avatar_path.clone(),
                bubbles: Vec::new(),
                next_wake_epoch_ms: state.next_wake_at_ms,
                error_message: e,
            }
        }
    };

    ProactiveTickOutcome {
        action: ProactiveTickAction::Sent,
        skip_reason: String::new(),
        event_id,
        card_id: card.id.clone(),
        conversation_id: conv_id,
        display_name,
        avatar_path: card.avatar_path.clone(),
        bubbles,
        next_wake_epoch_ms: state.next_wake_at_ms,
        error_message: String::new(),
    }
}

fn build_stage2_prompt(
    card: &CharacterCardDto,
    role_ctx: &RoleProactiveContext,
    pending_turns: &[(bool, String, i64)],
    plan: &DailyPlan,
    live: &LiveCharacterState,
    now_ms: i64,
    offset_minutes: i32,
) -> (String, String) {
    let mut system = format!(
        "你是「{}」，正在决定是否主动给用户发一条微信/即时消息。\n",
        card.name.trim()
    );
    if !card.description.trim().is_empty() {
        system.push_str(&format!("[角色简介]\n{}\n", card.description.trim()));
    }
    if !card.character_setting.trim().is_empty() {
        system.push_str(&format!("[核心人设]\n{}\n", card.character_setting.trim()));
    }
    if !card.scene.trim().is_empty() {
        system.push_str(&format!(
            "[生活场景与日常作息]\n{}\n",
            card.scene.trim()
        ));
    }
    if !card.chat_style.trim().is_empty() {
        system.push_str(&format!("[对话风格]\n{}\n", card.chat_style.trim()));
    }
    system.push_str(
        "\n[主动消息价值门控]\n\
1. 结合你的当前生活时间线、实时情绪、今天天气/周末、最近聊过的话题、以及今天到期的约定或重要记忆，判断是否真的有自然、真挚、不打扰的小事或关心想主动发给对方。\n\
2. 允许偶尔分享小确幸、日常切片（刚喝到的咖啡、路边看到的猫、刚忙完喘口气等）或轻声惦记约定。\n\
3. 如果当前时段角色正在深睡/极其忙碌，或者此刻没有真正自然想说的话，请严格只输出：SKIP\n\
4. 若决定发送：用角色口吻写 1~2 条简短自然的口语气泡（换行分隔即可，每条简短像真人发微信，禁用星号/括号动作描写，不要系统标签）。",
    );

    let timeline_tail = format_live_timeline_tail(now_ms, offset_minutes, None, plan, live);
    let mut user_sections = vec![format!("[实时生活脉搏]\n{timeline_tail}")];

    if !role_ctx.impression.trim().is_empty() {
        user_sections.push(format!("[长期印象]\n{}", role_ctx.impression.trim()));
    }
    if !role_ctx.memories.is_empty() {
        let mems: Vec<String> = role_ctx
            .memories
            .iter()
            .take(8)
            .map(|m| {
                if let Some(exp) = &m.expires_on {
                    format!("- [{}到期] {}", exp, m.content)
                } else {
                    format!("- {}", m.content)
                }
            })
            .collect();
        user_sections.push(format!("[重要记忆与待跟进约定]\n{}", mems.join("\n")));
    }

    let mut history_lines = Vec::new();
    for t in role_ctx.recent_turns.iter().rev().take(8).rev() {
        let who = if t.is_user { "用户" } else { "我" };
        history_lines.push(format!("{who}：{}", t.content.trim()));
    }
    for (is_user, text, _) in pending_turns {
        let who = if *is_user { "用户" } else { "我" };
        history_lines.push(format!("{who}：{}", text.trim()));
    }
    if !history_lines.is_empty() {
        user_sections.push(format!("[最近对话]\n{}", history_lines.join("\n")));
    }

    user_sections.push("请判断此刻是否主动发消息。不发请只回复 SKIP；发送请直接写消息内容。".into());
    (system, user_sections.join("\n\n"))
}
