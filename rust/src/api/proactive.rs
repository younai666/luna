use crate::api::chat_completion::{RecallDirectiveDto, ReplySegmentQuoteDto, ReplyTypingRhythm};
use crate::api::group_chat::{proactive as group_proactive, GroupMessageDto};
use crate::api::provider_config::all_character_cards_snapshot;
use crate::api::reply_delivery::{ReplyAttention, ReplyDeliveryTiming};
use crate::api::stickers::StickerMediaDto;
use crate::background_inbox::{
    ack_inbox_events_internal, get_detached_job_status_internal,
    list_active_detached_jobs_internal, list_pending_inbox_events_internal,
};
use crate::living_timeline::{advance_live_state_0token, resolve_local_clock};
use crate::memory::Store;
use crate::proactive_engine::{
    load_proactive_state, record_user_activity_internal, secure_random_u64,
    set_role_proactive_enabled_internal, ProactiveRoleState,
};

/// Per-role proactive messaging configuration & status (pure local BYOK, default OFF).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProactiveRoleConfigDto {
    pub card_id: String,
    pub enabled: bool,
    pub quiet_until_ms: i64,
    pub quiet_nights: bool,
    pub daily_cap: u32,
    pub unread_backoff_limit: u32,
    pub consecutive_unread: u32,
    pub sent_today_count: u32,
    pub paused_for_unread: bool,
    pub next_wake_at_ms: Option<i64>,
    pub last_proactive_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProactiveGroupConfigDto {
    pub group_id: String,
    pub enabled: bool,
    pub daily_target_waves: u32,
    pub unread_backoff_limit: u32,
    pub consecutive_unread: u32,
    pub sent_today_count: u32,
    pub paused_for_unread: bool,
    pub next_wake_at_ms: Option<i64>,
    pub last_proactive_at_ms: Option<i64>,
    pub active_wave_id: Option<String>,
    pub typing_name: Option<String>,
    pub next_step_at_ms: Option<i64>,
}

/// Persistent live character state derived from L2 daily plan & reactive updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveCharacterStateDto {
    pub card_id: String,
    pub local_date: String,
    pub location: String,
    pub activity: String,
    pub mood: String,
    pub attention: ReplyAttention,
    pub emotion_strength: u8,
    pub updated_at_ms: i64,
}

/// Durable background completion event produced by Kotlin/Rust headless workers
/// (`detached_reply`, `detached_image`, `proactive`, `quick_reply`) for atomic merge by Flutter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundInboxEventDto {
    pub group_message: Option<GroupMessageDto>,
    pub group_reaction_message: Option<GroupMessageDto>,
    pub group_wave_id: Option<String>,
    pub group_typing_name: Option<String>,
    pub group_next_step_at_ms: Option<i64>,
    pub delivery_timing: Option<Vec<ReplyDeliveryTiming>>,
    pub silent_completion: Option<bool>,
    pub followup_delay_sec: Option<u32>,
    pub followup_sustain: Option<bool>,
    pub seq: i64,
    pub event_id: String,
    pub kind: String,
    pub card_id: String,
    pub conversation_id: String,
    pub reply_turn_id: Option<String>,
    pub user_message_id: Option<String>,
    pub user_text: Option<String>,
    pub user_sent_at_ms: Option<i64>,
    pub snapshot_requested: Option<bool>,
    pub voice_requested: Option<bool>,
    pub ai_segments: Vec<String>,
    pub post_image_segments: Vec<String>,
    pub reaction_emoji: Option<String>,
    pub reply_to_message_id: Option<String>,
    pub segment_quotes: Vec<ReplySegmentQuoteDto>,
    pub recall_directive: Option<RecallDirectiveDto>,
    pub typing_rhythm: ReplyTypingRhythm,
    pub generated_image_path: Option<String>,
    pub sticker: Option<StickerMediaDto>,
    pub generated_image_mime: Option<String>,
    pub generated_image_is_sprite_sheet: bool,
    pub image_failed: Option<bool>,
    pub cached_input_tokens: Option<u32>,
    pub total_input_tokens: Option<u32>,
    pub created_at_ms: i64,
    pub local_offset_minutes: i32,
    pub ok: bool,
    pub error_message: String,
}

/// Persisted execution state of a detached background job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetachedJobStatusDto {
    pub job_id: String,
    pub kind: String,
    pub card_id: String,
    pub conversation_id: String,
    pub reply_turn_id: Option<String>,
    pub status: String,
    pub error_message: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

fn to_config_dto(state: ProactiveRoleState, local_date: &str) -> ProactiveRoleConfigDto {
    let sent_today = state.sent_count_for_day(local_date);
    let paused = state.is_paused_for_unread();
    ProactiveRoleConfigDto {
        card_id: state.card_id,
        enabled: state.enabled,
        quiet_until_ms: state.quiet_until_ms,
        quiet_nights: state.quiet_nights,
        daily_cap: state.daily_cap,
        unread_backoff_limit: state.unread_backoff_limit,
        consecutive_unread: state.consecutive_unread,
        sent_today_count: sent_today,
        paused_for_unread: paused,
        next_wake_at_ms: state.next_wake_at_ms,
        last_proactive_at_ms: (state.last_proactive_at_ms > 0)
            .then_some(state.last_proactive_at_ms),
    }
}

pub fn load_proactive_role_config(
    card_id: String,
    now_ms: i64,
    local_offset_minutes: i32,
) -> Result<ProactiveRoleConfigDto, String> {
    let store = Store::current().map_err(|e| e.to_string())?;
    let clock = resolve_local_clock(now_ms, local_offset_minutes);
    let state = load_proactive_state(&store, &card_id)?;
    Ok(to_config_dto(state, &clock.local_date))
}

pub fn list_proactive_group_configs(
    now_ms: i64,
    local_offset_minutes: i32,
) -> Result<Vec<ProactiveGroupConfigDto>, String> {
    Store::current()
        .and_then(|store| group_proactive::list_configs(&store, now_ms, local_offset_minutes))
        .map_err(|e| e.to_string())
}

pub fn load_proactive_group_config(
    group_id: String,
    now_ms: i64,
    local_offset_minutes: i32,
) -> Result<ProactiveGroupConfigDto, String> {
    Store::current()
        .and_then(|store| {
            group_proactive::load_config(&store, &group_id, now_ms, local_offset_minutes)
        })
        .map_err(|e| e.to_string())
}

pub fn set_group_proactive_enabled(
    group_id: String,
    enabled: bool,
    now_ms: i64,
    local_offset_minutes: i32,
) -> Result<ProactiveGroupConfigDto, String> {
    Store::current()
        .and_then(|store| {
            group_proactive::set_enabled(&store, &group_id, enabled, now_ms, local_offset_minutes)
        })
        .map_err(|e| e.to_string())
}

pub fn record_group_proactive_activity(
    group_id: String,
    now_ms: i64,
    local_offset_minutes: i32,
) -> Result<ProactiveGroupConfigDto, String> {
    Store::current()
        .and_then(|store| {
            group_proactive::record_open(&store, &group_id, now_ms, local_offset_minutes)
        })
        .map_err(|e| e.to_string())
}

pub fn list_proactive_role_configs(
    now_ms: i64,
    local_offset_minutes: i32,
) -> Result<Vec<ProactiveRoleConfigDto>, String> {
    let store = Store::current().map_err(|e| e.to_string())?;
    let clock = resolve_local_clock(now_ms, local_offset_minutes);
    let cards = all_character_cards_snapshot();
    let mut out = Vec::with_capacity(cards.len());
    for card in cards {
        let state = load_proactive_state(&store, &card.id)?;
        out.push(to_config_dto(state, &clock.local_date));
    }
    Ok(out)
}

pub fn set_role_quiet(
    card_id: String,
    until_ms: i64,
    nights: bool,
    now_ms: i64,
    local_offset_minutes: i32,
) -> Result<ProactiveRoleConfigDto, String> {
    let store = Store::current().map_err(|e| e.to_string())?;
    let state = crate::proactive_engine::set_quiet(
        &store,
        &card_id,
        until_ms,
        nights,
        now_ms,
        local_offset_minutes,
    )?;
    Ok(to_config_dto(
        state,
        &resolve_local_clock(now_ms, local_offset_minutes).local_date,
    ))
}

pub fn set_role_proactive_enabled(
    card_id: String,
    enabled: bool,
    now_ms: i64,
    local_offset_minutes: i32,
) -> Result<ProactiveRoleConfigDto, String> {
    let store = Store::current().map_err(|e| e.to_string())?;
    let clock = resolve_local_clock(now_ms, local_offset_minutes);
    let state = set_role_proactive_enabled_internal(
        &store,
        &card_id,
        enabled,
        now_ms,
        local_offset_minutes,
        secure_random_u64(),
    )?;
    Ok(to_config_dto(state, &clock.local_date))
}

pub fn record_user_message_activity(
    card_id: String,
    _conversation_id: String,
    now_ms: i64,
    local_offset_minutes: i32,
) -> Result<Option<i64>, String> {
    let store = Store::current().map_err(|e| e.to_string())?;
    record_user_activity_internal(
        &store,
        &card_id,
        now_ms,
        local_offset_minutes,
        secure_random_u64(),
    )
}

/// Confirms the precise check-in bubble after Flutter has persisted a direct reply.
pub fn confirm_event_checkin(card_id: String, text: String, sent_at_ms: i64) -> Result<(), String> {
    Store::current()
        .and_then(|s| {
            s.write_with(|tx| {
                Store::confirm_reserved_checkin(tx, &card_id, &text, sent_at_ms).map(|_| ())
            })
        })
        .map_err(|e| e.to_string())
}

pub fn load_live_character_state(
    card_id: String,
    now_ms: i64,
    local_offset_minutes: i32,
) -> Result<Option<LiveCharacterStateDto>, String> {
    let store = Store::current().map_err(|e| e.to_string())?;
    Ok(
        advance_live_state_0token(&store, &card_id, now_ms, local_offset_minutes)?.map(
            |(_, live)| {
                let attention = live.attention_at(now_ms);
                let emotion_strength = live.emotion_strength(now_ms);
                let mood = live.mood_at(now_ms);
                LiveCharacterStateDto {
                    card_id: live.card_id,
                    local_date: live.local_date,
                    location: live.location,
                    activity: live.activity,
                    mood,
                    attention,
                    emotion_strength,
                    updated_at_ms: live.updated_at_ms,
                }
            },
        ),
    )
}

pub fn list_pending_inbox_events() -> Result<Vec<BackgroundInboxEventDto>, String> {
    let store = Store::current().map_err(|e| e.to_string())?;
    list_pending_inbox_events_internal(&store)
}

pub fn ack_inbox_events(event_ids: Vec<String>) -> Result<(), String> {
    let store = Store::current().map_err(|e| e.to_string())?;
    ack_inbox_events_internal(&store, &event_ids)
}

pub fn get_detached_job_status(job_id: String) -> Result<Option<DetachedJobStatusDto>, String> {
    let store = Store::current().map_err(|e| e.to_string())?;
    get_detached_job_status_internal(&store, &job_id)
}

pub fn list_active_detached_jobs() -> Result<Vec<DetachedJobStatusDto>, String> {
    let store = Store::current().map_err(|e| e.to_string())?;
    list_active_detached_jobs_internal(&store)
}
