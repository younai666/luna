use std::fs;
use std::path::{Path, PathBuf};

use chrono::{FixedOffset, TimeZone, Utc};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::api::chat_completion::{
    complete_chat_internal, ChatImageInput, ChatInteractionContextDto, ChatMessageTimeInput,
    ChatTimeContextDto, ChatTurnInput, RecallDirectiveDto, ReplyQuoteSource,
    ReplySegmentQuoteDto, ReplyTargetInput, ReplyTypingRhythm,
};
use crate::api::image_generation::{decode_base64_bytes, generate_luna_image};
use crate::api::proactive::{BackgroundInboxEventDto, DetachedJobStatusDto};
use crate::api::provider_config::{
    character_reply_context, display_name_for_card, ensure_headless_storage,
};
use crate::atomic_file;
use crate::memory::{now_ms, Store};
use crate::proactive_engine::{
    compute_next_wake_at_ms, has_due_commitment, load_proactive_state,
    record_user_activity_internal, role_flight_lock, secure_random_u64,
};

fn unique_id(prefix: &str) -> String {
    let mut bytes = [0u8; 8];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes);
    format!("{prefix}_{}_{:016x}", now_ms(), u64::from_le_bytes(bytes))
}

fn sanitize_path_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "conv".to_owned()
    } else {
        cleaned
    }
}

fn rfc3339_from_ms(ms: i64, offset_minutes: i32) -> String {
    let clamped = offset_minutes.clamp(-12 * 60, 14 * 60);
    let offset = FixedOffset::east_opt(clamped * 60)
        .unwrap_or_else(|| FixedOffset::east_opt(8 * 3600).unwrap());
    let utc = Utc
        .timestamp_millis_opt(ms)
        .single()
        .or_else(|| Utc.timestamp_millis_opt(now_ms()).single())
        .unwrap_or_default();
    utc.with_timezone(&offset).to_rfc3339()
}

fn extension_for_mime(mime: &str) -> &'static str {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "jpg",
    }
}

fn save_generated_image_file(
    data_dir: &Path,
    conversation_id: &str,
    mime_type: &str,
    base64_data: &str,
) -> Result<String, String> {
    let bytes = decode_base64_bytes(base64_data)
        .ok_or_else(|| "生成图片 base64 解码失败".to_string())?;
    let media_dir = data_dir
        .join("luna_chat_media")
        .join(sanitize_path_segment(conversation_id));
    fs::create_dir_all(&media_dir).map_err(|e| format!("创建图片目录失败：{e}"))?;
    let ext = extension_for_mime(mime_type);
    let file_name = format!("{}_bg.{ext}", unique_id("img"));
    let target = media_dir.join(file_name);
    atomic_file::replace(&target, &bytes).map_err(|e| format!("保存生成图片失败：{e}"))?;
    Ok(target.to_string_lossy().into_owned())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct InboxPayload {
    #[serde(default)]
    pub silent_completion: bool,
    #[serde(default)]
    pub followup_delay_sec: Option<u32>,
    #[serde(default)]
    pub followup_sustain: Option<bool>,
    pub event_id: String,
    pub kind: String,
    pub card_id: String,
    pub conversation_id: String,
    pub reply_turn_id: Option<String>,
    pub user_message_id: Option<String>,
    pub user_text: Option<String>,
    pub user_sent_at_ms: Option<i64>,
    pub ai_segments: Vec<String>,
    pub post_image_segments: Vec<String>,
    pub reaction_emoji: Option<String>,
    pub reply_to_message_id: Option<String>,
    pub segment_quotes: Vec<ReplySegmentQuoteDto>,
    pub recall_directive: Option<RecallDirectiveDto>,
    pub typing_rhythm: String,
    pub generated_image_path: Option<String>,
    pub generated_image_mime: Option<String>,
    pub generated_image_is_sprite_sheet: bool,
    pub created_at_ms: i64,
    pub local_offset_minutes: i32,
    pub ok: bool,
    pub error_message: String,
}

#[cfg(test)]
#[test]
fn old_inbox_rows_have_no_followup() {
    let row = serde_json::json!({"event_id":"e","kind":"detached_reply","card_id":"c",
        "conversation_id":"chat","ai_segments":["old"],"post_image_segments":[],"segment_quotes":[],
        "typing_rhythm":"Steady","generated_image_is_sprite_sheet":false,"created_at_ms":1,
        "local_offset_minutes":0,"ok":true,"error_message":""});
    let mut payload = serde_json::from_value::<InboxPayload>(row).unwrap();
    let dto = payload.clone().into_dto(1);
    assert_eq!(dto.silent_completion, Some(false));
    payload.silent_completion = true;
    let saved = serde_json::to_string(&payload).unwrap();
    assert_eq!(serde_json::from_str::<InboxPayload>(&saved).unwrap().into_dto(2).silent_completion, Some(true));
    assert_eq!(dto.followup_delay_sec, None);
    assert_eq!(dto.followup_sustain, None);
    assert_eq!(dto.ai_segments, ["old"]);
}

impl InboxPayload {
    fn into_dto(self, seq: i64) -> BackgroundInboxEventDto {
        let rhythm = match self.typing_rhythm.as_str() {
            "SinglePause" | "single_pause" => ReplyTypingRhythm::SinglePause,
            "DoublePause" | "double_pause" => ReplyTypingRhythm::DoublePause,
            _ => ReplyTypingRhythm::Steady,
        };
        BackgroundInboxEventDto {
            seq,
            silent_completion: Some(self.silent_completion),
            followup_delay_sec: self.followup_delay_sec,
            followup_sustain: self.followup_sustain,
            event_id: self.event_id,
            kind: self.kind,
            card_id: self.card_id,
            conversation_id: self.conversation_id,
            reply_turn_id: self.reply_turn_id,
            user_message_id: self.user_message_id,
            user_text: self.user_text,
            user_sent_at_ms: self.user_sent_at_ms,
            ai_segments: self.ai_segments,
            post_image_segments: self.post_image_segments,
            reaction_emoji: self.reaction_emoji,
            reply_to_message_id: self.reply_to_message_id,
            segment_quotes: self.segment_quotes,
            recall_directive: self.recall_directive,
            typing_rhythm: rhythm,
            generated_image_path: self.generated_image_path,
            generated_image_mime: self.generated_image_mime,
            generated_image_is_sprite_sheet: self.generated_image_is_sprite_sheet,
            created_at_ms: self.created_at_ms,
            local_offset_minutes: self.local_offset_minutes,
            ok: self.ok,
            error_message: self.error_message,
        }
    }
}

pub(crate) fn insert_inbox_event(store: &Store, payload: &InboxPayload) -> Result<(), String> {
    let json = serde_json::to_string(payload).map_err(|e| e.to_string())?;
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO background_inbox(event_id, kind, card_id, conversation_id, payload_json, consumed, created_at_ms)
                 VALUES(?1, ?2, ?3, ?4, ?5, 0, ?6)",
                params![
                    payload.event_id,
                    payload.kind,
                    payload.card_id,
                    payload.conversation_id,
                    json,
                    payload.created_at_ms,
                ],
            )?;
            if payload.ok && payload.kind != "short_followup" {
                let day = crate::living_timeline::resolve_local_clock(payload.created_at_ms, payload.local_offset_minutes).local_date;
                for text in payload.ai_segments.iter().chain(&payload.post_image_segments) {
                    Store::record_checkin_delivery(tx, &payload.card_id, text, payload.created_at_ms, &day)?;
                }
            }
            Ok(())
        })
        .map_err(|e| e.to_string())
}

pub(crate) fn insert_proactive_inbox_event(
    store: &Store,
    card_id: &str,
    conversation_id: &str,
    bubbles: &[String],
    created_at_ms: i64,
    local_offset_minutes: i32,
) -> Result<String, String> {
    let event_id = unique_id("evt_pro");
    let payload = InboxPayload {
        silent_completion: false,
        followup_delay_sec: None,
        followup_sustain: None,
        event_id: event_id.clone(),
        kind: "proactive".to_owned(),
        card_id: card_id.to_owned(),
        conversation_id: conversation_id.to_owned(),
        reply_turn_id: None,
        user_message_id: None,
        user_text: None,
        user_sent_at_ms: None,
        ai_segments: bubbles.to_vec(),
        post_image_segments: Vec::new(),
        reaction_emoji: None,
        reply_to_message_id: None,
        segment_quotes: Vec::new(),
        recall_directive: None,
        typing_rhythm: "Steady".to_owned(),
        generated_image_path: None,
        generated_image_mime: None,
        generated_image_is_sprite_sheet: false,
        created_at_ms,
        local_offset_minutes,
        ok: true,
        error_message: String::new(),
    };
    insert_inbox_event(store, &payload)?;
    Ok(event_id)
}

pub(crate) fn list_pending_inbox_events_internal(
    store: &Store,
) -> Result<Vec<BackgroundInboxEventDto>, String> {
    store
        .read_with(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT seq, payload_json FROM background_inbox WHERE consumed=0 ORDER BY seq ASC",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            let mut out = Vec::new();
            for row in rows {
                let (seq, json) = row?;
                if let Ok(payload) = serde_json::from_str::<InboxPayload>(&json) {
                    out.push(payload.into_dto(seq));
                }
            }
            Ok(out)
        })
        .map_err(|e| e.to_string())
}

pub(crate) fn ack_inbox_events_internal(store: &Store, event_ids: &[String]) -> Result<(), String> {
    if event_ids.is_empty() {
        return Ok(());
    }
    store
        .write_with(|tx| {
            let mut stmt =
                tx.prepare_cached("UPDATE background_inbox SET consumed=1 WHERE event_id=?1")?;
            for id in event_ids {
                stmt.execute([id])?;
            }
            // Keep inbox table bounded by pruning consumed rows older than 7 days.
            let cutoff = now_ms() - 7 * 24 * 3600 * 1000;
            tx.execute(
                "DELETE FROM background_inbox WHERE consumed=1 AND created_at_ms<?1",
                [cutoff],
            )?;
            Ok(())
        })
        .map_err(|e| e.to_string())
}

/// Returns un-acknowledged background turns (`(is_user, text, sent_at_ms)`) for `card_id`
/// in chronological order so headless quick-replies and proactive ticks stay coherent
/// even before Flutter merges `background_inbox`.
pub(crate) fn pending_turns_for_card(
    store: &Store,
    card_id: &str,
) -> Result<Vec<(bool, String, i64)>, String> {
    store
        .read_with(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT p.payload_json,coalesce(r.cleared_at_ms,0) FROM background_inbox p
                 LEFT JOIN role_memory r ON r.card_id=p.card_id WHERE p.consumed=0 AND p.card_id=?1
                 AND coalesce(r.deleted,0)=0 AND (coalesce(r.cleared_at_ms,0)=0 OR p.created_at_ms>r.cleared_at_ms)
                 AND NOT EXISTS(SELECT 1 FROM hidden_memory_sources h WHERE h.conversation_id=p.conversation_id
                   AND h.message_id=json_extract(p.payload_json,'$.user_message_id'))
                 ORDER BY p.seq ASC",
            )?;
            let rows = stmt.query_map([card_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            let mut turns = Vec::new();
            for row in rows {
                let (json,cutoff) = row?;
                let p: InboxPayload = serde_json::from_str(&json)?;
                // Foreground followup drafts may still be interrupted before delivery.
                if p.kind == "short_followup" || cutoff != 0 && p.user_sent_at_ms.is_some_and(|at| at <= cutoff) { continue; }
                if let Some(utext) = p.user_text.filter(|t| !t.trim().is_empty()) {
                    turns.push((true, utext, p.user_sent_at_ms.unwrap_or(p.created_at_ms)));
                }
                let mut ai_lines = p.ai_segments;
                ai_lines.extend(p.post_image_segments);
                let joined = ai_lines.join("\n");
                if !joined.trim().is_empty() {
                    turns.push((false, joined, p.created_at_ms));
                }
            }
            Ok(turns)
        })
        .map_err(|e| e.to_string())
}

pub(crate) fn finalize_inbox_media_internal(
    store: &Store,
    data_dir: Option<&Path>,
    event_id: &str,
    final_path: &str,
) -> Result<bool, String> {
    let trimmed = final_path.trim();
    if trimmed.is_empty() {
        return Err("媒体路径不能为空".to_string());
    }
    let old_path = store
        .write_with(|tx| {
            let row: Option<String> = tx
                .prepare_cached("SELECT payload_json FROM background_inbox WHERE event_id=?1")?
                .query_row([event_id], |r| r.get(0))
                .optional()?;
            let Some(json) = row else {
                return Ok(None);
            };
            let mut payload: InboxPayload =
                serde_json::from_str(&json).map_err(|e| e.to_string())?;
            let previous = payload.generated_image_path.clone();
            payload.generated_image_path = Some(trimmed.to_owned());
            payload.generated_image_mime = Some("image/gif".to_owned());
            payload.generated_image_is_sprite_sheet = false;
            let updated_json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE background_inbox SET payload_json=?2 WHERE event_id=?1",
                params![event_id, updated_json],
            )?;
            Ok(Some(previous))
        })
        .map_err(|e| e.to_string())?;

    let Some(maybe_prev) = old_path else {
        return Ok(false);
    };
    if let (Some(prev), Some(root)) = (maybe_prev, data_dir) {
        if prev != trimmed {
            let media_root = root.join("luna_chat_media");
            let prev_path = PathBuf::from(&prev);
            if prev_path.starts_with(&media_root) {
                let _ = fs::remove_file(prev_path);
            }
        }
    }
    Ok(true)
}

fn upsert_detached_job(
    store: &Store,
    job_id: &str,
    kind: &str,
    card_id: &str,
    conversation_id: &str,
    reply_turn_id: Option<&str>,
    status: &str,
    error_message: &str,
    result_json: &str,
    created_at_ms: i64,
    updated_at_ms: i64,
) -> Result<(), String> {
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO detached_jobs(
                    job_id, kind, card_id, conversation_id, reply_turn_id,
                    status, error_message, result_json, created_at_ms, updated_at_ms
                 ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
                 ON CONFLICT(job_id) DO UPDATE SET
                   status=excluded.status,
                   error_message=excluded.error_message,
                   result_json=excluded.result_json,
                   updated_at_ms=excluded.updated_at_ms",
                params![
                    job_id,
                    kind,
                    card_id,
                    conversation_id,
                    reply_turn_id,
                    status,
                    error_message,
                    result_json,
                    created_at_ms,
                    updated_at_ms,
                ],
            )?;
            Ok(())
        })
        .map_err(|e| e.to_string())
}

pub(crate) fn get_detached_job_status_internal(
    store: &Store,
    job_id: &str,
) -> Result<Option<DetachedJobStatusDto>, String> {
    store
        .read_with(|conn| {
            conn.prepare_cached(
                "SELECT job_id, kind, card_id, conversation_id, reply_turn_id,
                        status, error_message, created_at_ms, updated_at_ms
                 FROM detached_jobs WHERE job_id=?1",
            )?
            .query_row([job_id], |r| {
                Ok(DetachedJobStatusDto {
                    job_id: r.get(0)?,
                    kind: r.get(1)?,
                    card_id: r.get(2)?,
                    conversation_id: r.get(3)?,
                    reply_turn_id: r.get(4)?,
                    status: r.get(5)?,
                    error_message: r.get(6)?,
                    created_at_ms: r.get(7)?,
                    updated_at_ms: r.get(8)?,
                })
            })
            .optional()
            .map_err(Into::into)
        })
        .map_err(|e| e.to_string())
}

pub(crate) fn list_active_detached_jobs_internal(
    store: &Store,
) -> Result<Vec<DetachedJobStatusDto>, String> {
    store
        .read_with(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT job_id, kind, card_id, conversation_id, reply_turn_id,
                        status, error_message, created_at_ms, updated_at_ms
                 FROM detached_jobs WHERE status='running' ORDER BY created_at_ms ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(DetachedJobStatusDto {
                    job_id: r.get(0)?,
                    kind: r.get(1)?,
                    card_id: r.get(2)?,
                    conversation_id: r.get(3)?,
                    reply_turn_id: r.get(4)?,
                    status: r.get(5)?,
                    error_message: r.get(6)?,
                    created_at_ms: r.get(7)?,
                    updated_at_ms: r.get(8)?,
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        })
        .map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
struct WireImageRequest {
    prompt: String,
    #[serde(default)]
    is_gif: bool,
    #[serde(default)]
    reference_image: Option<ChatImageInput>,
}

#[derive(Debug, Deserialize)]
struct DetachedJobInput {
    #[serde(default)]
    request_id: Option<u32>,
    #[serde(default)]
    request_process_id: Option<u32>,
    #[serde(default)]
    job_id: Option<String>,
    #[serde(default = "default_job_kind")]
    kind: String,
    #[serde(default)]
    card_id: Option<String>,
    #[serde(default)]
    conversation_id: Option<String>,
    #[serde(default)]
    reply_turn_id: Option<String>,
    #[serde(default)]
    user_message_id: Option<String>,
    #[serde(default)]
    user_asked_for_gif: bool,
    #[serde(default)]
    retained_start: u32,
    #[serde(default)]
    system_prompt_override: Option<String>,
    #[serde(default)]
    local_time: Option<String>,
    #[serde(default = "default_offset_minutes")]
    local_offset_minutes: i32,
    #[serde(default = "default_true")]
    auto_generate_image: bool,
    #[serde(default)]
    messages: Vec<ChatTurnInput>,
    #[serde(default)]
    interaction_context: ChatInteractionContextDto,
    #[serde(default)]
    time_context: Option<ChatTimeContextDto>,
    #[serde(default)]
    image_request: Option<WireImageRequest>,
}

#[test]
fn detached_input_preserves_legacy_defaults_and_quote_sources() {
    let input: DetachedJobInput = serde_json::from_value(serde_json::json!({
        "messages": [{"role":"user"}, {"role":"assistant","reply_quotes":[
            {"after_bytes":0,"source":" Model ","text":"a"},
            {"after_bytes":0,"source":"USER","text":"b"},
            {"after_bytes":0,"source":"recalled","text":"c"},
            {"after_bytes":0,"source":"unknown","text":"d"}
        ]}], "time_context":{}
    })).unwrap();
    assert!(input.messages[0].images.is_empty() && input.messages[0].content.is_empty());
    assert_eq!(input.interaction_context, ChatInteractionContextDto::default());
    assert_eq!(input.time_context, Some(ChatTimeContextDto::default()));
    let quotes = input.messages[1].reply_quotes.as_ref().unwrap();
    assert!(quotes.iter().all(|q| q.image_count == 0));
    assert_eq!(quotes.iter().map(|q| q.source).collect::<Vec<_>>(), [
        ReplyQuoteSource::Assistant, ReplyQuoteSource::User, ReplyQuoteSource::Recalled, ReplyQuoteSource::Unavailable
    ]);
    assert!(serde_json::from_str::<ChatTurnInput>("{}").is_err());
}

fn default_job_kind() -> String {
    "chat_reply".to_owned()
}
fn default_offset_minutes() -> i32 {
    8 * 60
}
fn default_true() -> bool {
    true
}

impl From<String> for ReplyQuoteSource {
    fn from(raw: String) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "user" => Self::User,
            "assistant" | "model" => Self::Assistant,
            "recalled" => Self::Recalled,
            _ => Self::Unavailable,
        }
    }
}

fn typing_rhythm_label(r: ReplyTypingRhythm) -> &'static str {
    match r {
        ReplyTypingRhythm::Steady => "Steady",
        ReplyTypingRhythm::SinglePause => "SinglePause",
        ReplyTypingRhythm::DoublePause => "DoublePause",
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct DetachedJobResultJson {
    pub ok: bool,
    pub job_id: String,
    pub status: String,
    pub card_id: String,
    pub conversation_id: String,
    pub reply_turn_id: Option<String>,
    pub event_id: String,
    pub display_name: String,
    pub avatar_path: String,
    pub bubbles: Vec<String>,
    pub post_image_bubbles: Vec<String>,
    pub reaction_emoji: Option<String>,
    pub reply_to_message_id: Option<String>,
    pub segment_quotes: Vec<ReplySegmentQuoteDto>,
    pub recall_directive: Option<RecallDirectiveDto>,
    pub typing_rhythm: String,
    pub generated_image_path: Option<String>,
    pub generated_image_mime: Option<String>,
    pub generated_image_is_sprite_sheet: bool,
    pub error_message: String,
}

pub(crate) async fn execute_detached_job(
    data_dir: &str,
    job_bytes: &[u8],
) -> Result<DetachedJobResultJson, String> {
    ensure_headless_storage(data_dir)?;
    let store = Store::current().map_err(|e| e.to_string())?;
    let input: DetachedJobInput =
        serde_json::from_slice(job_bytes).map_err(|e| format!("无法解析后台任务：{e}"))?;

    let job_id = input
        .job_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| unique_id("job"));

    // FRB and JNI share the request registry in the live Android process.
    // A WorkManager retry after process death has no foreground waiter to cancel it.
    let request = input.interaction_context.short_followup
        .filter(|_| input.request_process_id == Some(std::process::id()))
        .and(input.request_id);
    let result = crate::request_tasks::run(request, execute_registered_job(
        &store, &job_id, input, data_dir, request,
    )).await;
    if let Some(result) = result {
        return result;
    }
    store.write_with(|tx| {
        tx.execute(
            "UPDATE detached_jobs SET status='failed',error_message=?2,updated_at_ms=?3
             WHERE job_id=?1 AND status='running'",
            params![job_id, "续发已取消", now_ms()],
        )?;
        Ok(())
    }).map_err(|e| e.to_string())?;
    Err("续发已取消".into())
}

async fn execute_registered_job(
    store: &Store,
    job_id: &str,
    input: DetachedJobInput,
    data_dir: &str,
    request: Option<u32>,
) -> Result<DetachedJobResultJson, String> {
    let (card, _) = character_reply_context(input.card_id.as_deref())
        .ok_or_else(|| "该会话的角色卡已删除".to_string())?;
    let card_id = card.id.clone();
    let display_name = display_name_for_card(&card);
    let conversation_id = input
        .conversation_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("chat_{card_id}"));

    let created_ms = now_ms();
    upsert_detached_job(
        store,
        job_id,
        &input.kind,
        &card_id,
        &conversation_id,
        input.reply_turn_id.as_deref(),
        "running",
        "",
        "",
        created_ms,
        created_ms,
    )?;

    let lock = role_flight_lock(&card_id);
    let _guard = lock.lock().await;

    if input.interaction_context.short_followup.is_none() {
        let _ = record_user_activity_internal(
            store,
            &card_id,
            created_ms,
            input.local_offset_minutes,
            secure_random_u64(),
        );
    }

    let data_root = PathBuf::from(data_dir.trim());

    if input.kind == "image_gen" {
        let Some(req) = input.image_request else {
            let err = "缺少生图请求参数".to_string();
            upsert_detached_job(
                store,
                job_id,
                &input.kind,
                &card_id,
                &conversation_id,
                input.reply_turn_id.as_deref(),
                "failed",
                &err,
                "",
                created_ms,
                now_ms(),
            )?;
            return Err(err);
        };
        let cid = card_id.clone();
        let img_res = tokio::task::spawn_blocking(move || {
            generate_luna_image(req.prompt, req.is_gif, req.reference_image, None, Some(cid))
        })
        .await
        .map_err(|e| e.to_string())?;

        let done_ms = now_ms();
        let (event_prefix, path, mime, error) = if img_res.ok {
            let path = save_generated_image_file(
                &data_root, &conversation_id, &img_res.mime_type, &img_res.base64_data,
            )?;
            ("evt_img", Some(path), Some(img_res.mime_type), String::new())
        } else {
            ("evt_img_err", None, None, img_res.error_message)
        };
        let payload = InboxPayload {
            silent_completion: false,
            followup_delay_sec: None,
            followup_sustain: None,
            event_id: unique_id(event_prefix),
            kind: "detached_image".into(),
            card_id,
            conversation_id,
            reply_turn_id: input.reply_turn_id,
            user_message_id: input.user_message_id,
            user_text: None,
            user_sent_at_ms: None,
            ai_segments: Vec::new(),
            post_image_segments: Vec::new(),
            reaction_emoji: None,
            reply_to_message_id: None,
            segment_quotes: Vec::new(),
            recall_directive: None,
            typing_rhythm: "Steady".into(),
            generated_image_path: path,
            generated_image_mime: mime,
            generated_image_is_sprite_sheet: img_res.ok && img_res.is_sprite_sheet_for_gif,
            created_at_ms: done_ms,
            local_offset_minutes: input.local_offset_minutes,
            ok: img_res.ok,
            error_message: error,
        };
        return finish_detached_job(store, job_id, &input.kind, created_ms, display_name, card.avatar_path, payload);
    }

    // Default: `"chat_reply"`
    let short_followup = input.interaction_context.short_followup.is_some();
    let mut interaction_ctx = input.interaction_context;
    if interaction_ctx.single_user_message_id.is_none() {
        interaction_ctx.single_user_message_id = input.user_message_id.clone();
    }
    let local_time = input
        .local_time
        .or_else(|| Some(rfc3339_from_ms(created_ms, input.local_offset_minutes)));

    let reply = complete_chat_internal(
        input.messages,
        Some(conversation_id.clone()),
        input.retained_start,
        input.system_prompt_override,
        None,
        Some(card_id.clone()),
        interaction_ctx,
        local_time,
        input.time_context,
        request,
    ).await;

    let mut generated_image_path = None;
    let mut generated_image_mime = None;
    let mut generated_image_is_sprite_sheet = false;

    if reply.ok && input.auto_generate_image {
        if let Some(img_req) = reply.image_gen_request.clone() {
            let is_gif = img_req.is_gif || input.user_asked_for_gif;
            let cid = card_id.clone();
            let img_res = tokio::task::spawn_blocking(move || {
                generate_luna_image(img_req.prompt, is_gif, None, None, Some(cid))
            })
            .await
            .ok();
            if let Some(img) = img_res.filter(|r| r.ok) {
                if let Ok(path) = save_generated_image_file(
                    &data_root,
                    &conversation_id,
                    &img.mime_type,
                    &img.base64_data,
                ) {
                    generated_image_path = Some(path);
                    generated_image_mime = Some(img.mime_type);
                    generated_image_is_sprite_sheet = img.is_sprite_sheet_for_gif;
                }
            }
        }
    }

    let done_ms = now_ms();
    let event_id = unique_id("evt_rep");
    let rhythm_str = typing_rhythm_label(reply.typing_rhythm).to_owned();
    let quotes = reply.segment_quotes.unwrap_or_default();
    let recall = reply.recall_directive;

    let payload = InboxPayload {
        silent_completion: reply.silent_completion,
        followup_delay_sec: reply.followup_delay_sec,
        followup_sustain: reply.followup_sustain,
        event_id,
        kind: if short_followup { "short_followup" } else { "detached_reply" }.to_owned(),
        card_id,
        conversation_id,
        reply_turn_id: input.reply_turn_id,
        user_message_id: input.user_message_id,
        user_text: None,
        user_sent_at_ms: None,
        ai_segments: reply.segments,
        post_image_segments: reply.post_image_segments,
        reaction_emoji: reply.reaction_emoji,
        reply_to_message_id: reply.reply_to_message_id,
        segment_quotes: quotes,
        recall_directive: recall,
        typing_rhythm: rhythm_str,
        generated_image_path,
        generated_image_mime,
        generated_image_is_sprite_sheet,
        created_at_ms: done_ms,
        local_offset_minutes: input.local_offset_minutes,
        ok: reply.ok,
        error_message: reply.error_message,
    };
    finish_detached_job(store, job_id, &input.kind, created_ms, display_name, card.avatar_path, payload)
}

fn finish_detached_job(
    store: &Store, job_id: &str, kind: &str, created_ms: i64,
    display_name: String, avatar_path: String, payload: InboxPayload,
) -> Result<DetachedJobResultJson, String> {
    insert_inbox_event(store, &payload)?;
    let status = if payload.ok { "completed" } else { "failed" };
    let out = DetachedJobResultJson {
        ok: payload.ok,
        job_id: job_id.to_owned(),
        status: status.to_owned(),
        card_id: payload.card_id,
        conversation_id: payload.conversation_id,
        reply_turn_id: payload.reply_turn_id,
        event_id: payload.event_id,
        display_name,
        avatar_path,
        bubbles: payload.ai_segments,
        post_image_bubbles: payload.post_image_segments,
        reaction_emoji: payload.reaction_emoji,
        reply_to_message_id: payload.reply_to_message_id,
        segment_quotes: payload.segment_quotes,
        recall_directive: payload.recall_directive,
        typing_rhythm: payload.typing_rhythm,
        generated_image_path: payload.generated_image_path,
        generated_image_mime: payload.generated_image_mime,
        generated_image_is_sprite_sheet: payload.generated_image_is_sprite_sheet,
        error_message: payload.error_message,
    };
    let json = serde_json::to_string(&out).map_err(|e| e.to_string())?;
    upsert_detached_job(
        store, job_id, kind, &out.card_id, &out.conversation_id, out.reply_turn_id.as_deref(),
        status, &out.error_message, &json, created_ms, payload.created_at_ms,
    )?;
    Ok(out)
}

#[derive(Debug, Serialize)]
pub(crate) struct QuickReplyResultJson {
    pub ok: bool,
    pub job_id: String,
    pub event_id: String,
    pub card_id: String,
    pub conversation_id: String,
    pub display_name: String,
    pub avatar_path: String,
    pub user_message_id: String,
    pub user_sent_at_ms: i64,
    pub bubbles: Vec<String>,
    pub post_image_bubbles: Vec<String>,
    pub reaction_emoji: Option<String>,
    pub generated_image_path: Option<String>,
    pub generated_image_mime: Option<String>,
    pub generated_image_is_sprite_sheet: bool,
    pub next_wake_epoch_ms: Option<i64>,
    pub error_message: String,
}

pub(crate) async fn execute_quick_reply(
    data_dir: &str,
    card_id: &str,
    user_text: &str,
    user_sent_at_ms: i64,
    local_offset_minutes: i32,
) -> Result<QuickReplyResultJson, String> {
    ensure_headless_storage(data_dir)?;
    let store = Store::current().map_err(|e| e.to_string())?;
    let trimmed_text = user_text.trim();
    if trimmed_text.is_empty() {
        return Err("快捷回复内容不能为空".to_string());
    }
    let (card, _) =
        character_reply_context(Some(card_id)).ok_or_else(|| "未找到对应的角色卡".to_string())?;
    let display_name = display_name_for_card(&card);

    let lock = role_flight_lock(&card.id);
    let _guard = lock.lock().await;

    let clock = crate::living_timeline::resolve_local_clock(user_sent_at_ms, local_offset_minutes);
    let role_ctx = store
        .role_context_for_proactive(&card.id, &clock.local_date, user_sent_at_ms, 14)
        .map_err(|e| e.to_string())?;
    let conversation_id = role_ctx
        .conversation_id
        .clone()
        .unwrap_or_else(|| format!("chat_proactive_{}", card.id));

    let next_wake = record_user_activity_internal(
        &store,
        &card.id,
        user_sent_at_ms,
        local_offset_minutes,
        secure_random_u64(),
    )?;

    let user_message_id = unique_id("msg_qr");
    let job_id = unique_id("qr_job");
    let mut turns = Vec::new();
    let mut previous_msg_at: Option<i64> = None;

    for t in &role_ctx.recent_turns {
        let role = if t.is_user { "user" } else { "assistant" };
        let sent_rfc = (t.sent_at_ms > 0).then(|| rfc3339_from_ms(t.sent_at_ms, local_offset_minutes));
        if t.sent_at_ms > 0 {
            previous_msg_at = Some(t.sent_at_ms);
        }
        turns.push(ChatTurnInput {
            role: role.to_owned(),
            content: t.content.clone(),
            images: Vec::new(),
            reply_quotes: None,
            reply_targets: None,
            message_times: Some(vec![ChatMessageTimeInput {
                after_bytes: t.content.len() as u32,
                sent_at: sent_rfc,
            }]),
        });
    }
    for (is_user, text, ts) in pending_turns_for_card(&store, &card.id)? {
        let role = if is_user { "user" } else { "assistant" };
        previous_msg_at = Some(ts);
        turns.push(ChatTurnInput {
            role: role.to_owned(),
            content: text.clone(),
            images: Vec::new(),
            reply_quotes: None,
            reply_targets: None,
            message_times: Some(vec![ChatMessageTimeInput {
                after_bytes: text.len() as u32,
                sent_at: Some(rfc3339_from_ms(ts, local_offset_minutes)),
            }]),
        });
    }

    let current_rfc = rfc3339_from_ms(user_sent_at_ms, local_offset_minutes);
    let prev_rfc = previous_msg_at.map(|ts| rfc3339_from_ms(ts, local_offset_minutes));
    let is_first = turns.is_empty();
    turns.push(ChatTurnInput {
        role: "user".to_owned(),
        content: trimmed_text.to_owned(),
        images: Vec::new(),
        reply_quotes: None,
        reply_targets: Some(vec![ReplyTargetInput {
            message_id: user_message_id.clone(),
            after_bytes: trimmed_text.len() as u32,
            photo_index: None,
        }]),
        message_times: Some(vec![ChatMessageTimeInput {
            after_bytes: trimmed_text.len() as u32,
            sent_at: Some(current_rfc.clone()),
        }]),
    });

    let reply = complete_chat_internal(
        turns,
        Some(conversation_id.clone()),
        0,
        None,
        None,
        Some(card.id.clone()),
        ChatInteractionContextDto {
            short_followup: None,
            single_user_message_id: Some(user_message_id.clone()),
            consecutive_reactions: 0,
            last_recall_at_ms: None,
            user_turns_since_recall: None,
        },
        Some(current_rfc.clone()),
        Some(ChatTimeContextDto {
            is_first_turn: is_first,
            current_message_at: Some(current_rfc),
            previous_message_at: prev_rfc,
            current_user_text: trimmed_text.to_owned(),
        }),
        None,
    )
    .await;

    let mut generated_image_path = None;
    let mut generated_image_mime = None;
    let mut generated_image_is_sprite_sheet = false;
    if reply.ok {
        if let Some(img_req) = reply.image_gen_request.clone() {
            let cid = card.id.clone();
            let img_res = tokio::task::spawn_blocking(move || {
                generate_luna_image(img_req.prompt, img_req.is_gif, None, None, Some(cid))
            })
            .await
            .ok();
            if let Some(img) = img_res.filter(|r| r.ok) {
                let data_root = PathBuf::from(data_dir.trim());
                if let Ok(path) = save_generated_image_file(
                    &data_root,
                    &conversation_id,
                    &img.mime_type,
                    &img.base64_data,
                ) {
                    generated_image_path = Some(path);
                    generated_image_mime = Some(img.mime_type);
                    generated_image_is_sprite_sheet = img.is_sprite_sheet_for_gif;
                }
            }
        }
    }

    let done_ms = now_ms();
    let event_id = unique_id("evt_qr");
    let payload = InboxPayload {
        silent_completion: reply.silent_completion,
        followup_delay_sec: reply.followup_delay_sec,
        followup_sustain: reply.followup_sustain,
        event_id: event_id.clone(),
        kind: "quick_reply".to_owned(),
        card_id: card.id.clone(),
        conversation_id: conversation_id.clone(),
        reply_turn_id: Some(job_id.clone()),
        user_message_id: Some(user_message_id.clone()),
        user_text: Some(trimmed_text.to_owned()),
        user_sent_at_ms: Some(user_sent_at_ms),
        ai_segments: reply.segments.clone(),
        post_image_segments: reply.post_image_segments.clone(),
        reaction_emoji: reply.reaction_emoji.clone(),
        reply_to_message_id: reply.reply_to_message_id.clone(),
        segment_quotes: reply.segment_quotes.unwrap_or_default(),
        recall_directive: reply.recall_directive,
        typing_rhythm: typing_rhythm_label(reply.typing_rhythm).to_owned(),
        generated_image_path: generated_image_path.clone(),
        generated_image_mime: generated_image_mime.clone(),
        generated_image_is_sprite_sheet,
        created_at_ms: done_ms,
        local_offset_minutes,
        ok: reply.ok,
        error_message: reply.error_message.clone(),
    };
    insert_inbox_event(&store, &payload)?;

    // Recompute next wake cleanly if proactive is enabled.
    let effective_wake = if let Ok(pstate) = load_proactive_state(&store, &card.id) {
        if pstate.enabled {
            let plan = crate::living_timeline::load_daily_plan(&store, &card.id, &clock.local_date)
                .ok()
                .flatten();
            compute_next_wake_at_ms(
                &pstate,
                plan.as_ref(),
                has_due_commitment(&role_ctx, &clock.local_date),
                done_ms,
                local_offset_minutes,
                secure_random_u64(),
            )
            .or(next_wake)
        } else {
            None
        }
    } else {
        next_wake
    };

    Ok(QuickReplyResultJson {
        ok: reply.ok,
        job_id,
        event_id,
        card_id: card.id,
        conversation_id,
        display_name,
        avatar_path: card.avatar_path,
        user_message_id,
        user_sent_at_ms,
        bubbles: reply.segments,
        post_image_bubbles: reply.post_image_segments,
        reaction_emoji: reply.reaction_emoji,
        generated_image_path,
        generated_image_mime,
        generated_image_is_sprite_sheet,
        next_wake_epoch_ms: effective_wake,
        error_message: reply.error_message,
    })
}
