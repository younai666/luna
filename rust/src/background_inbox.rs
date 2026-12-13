use std::collections::HashSet;
use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use chrono::{FixedOffset, TimeZone, Utc};
use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};

use crate::api::chat_completion::{
    complete_chat_internal, ChatImageInput, ChatInteractionContextDto, ChatMessageTimeInput,
    ChatTimeContextDto, ChatTurnInput, RecallDirectiveDto, ReplyQuoteSource, ReplySegmentQuoteDto,
    ReplyTargetInput, ReplyTypingRhythm, MAX_IMAGE_BASE64_CHARS, MAX_REQUEST_BASE64_BYTES,
};
use crate::api::image_generation::{decode_base64_bytes, encode_downloaded_image, generate_luna_image};
use crate::api::group_chat::GroupMessageDto;
use crate::api::proactive::{BackgroundInboxEventDto, DetachedJobStatusDto};
use crate::api::provider_config::{
    character_reply_context, display_name_for_card, ensure_headless_storage,
};
use crate::api::reply_delivery::{
    plan_reply_delivery, reply_reading_ms, ReplyAttention, ReplyDeliveryBubble,
    ReplyDeliveryTiming,
};
use crate::api::stickers::StickerMediaDto;
use crate::atomic_file;
use crate::living_timeline::{advance_live_state_0token, load_daily_plan, resolve_local_clock};
use crate::memory::{now_ms, DbResult, Store};
use crate::proactive_engine::{
    commit_tick, compute_next_wake_at_ms, has_due_commitment, load_proactive_state,
    record_user_activity_internal, role_flight_lock, secure_random_u64, ProactiveRoleState, TickCommit,
};
use crate::request_tasks;

pub(crate) fn unique_id(prefix: &str) -> String {
    let mut bytes = [0u8; 8];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes);
    format!("{prefix}_{}_{:016x}", now_ms(), u64::from_le_bytes(bytes))
}

pub(crate) fn sanitize_path_segment(raw: &str) -> String {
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
    let bytes =
        decode_base64_bytes(base64_data).ok_or_else(|| "生成图片 base64 解码失败".to_string())?;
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

#[derive(Default)]
struct DetachedImageOutcome {
    path: Option<String>,
    mime: Option<String>,
    is_sprite_sheet: bool,
    failed: bool,
}

fn finalize_detached_image(
    data_dir: &Path,
    conversation_id: &str,
    result: Option<crate::api::image_generation::GeneratedImageResultDto>,
) -> DetachedImageOutcome {
    let Some(img) = result.filter(|r| r.ok) else {
        return DetachedImageOutcome {
            failed: true,
            ..Default::default()
        };
    };
    match save_generated_image_file(data_dir, conversation_id, &img.mime_type, &img.base64_data) {
        Ok(path) => DetachedImageOutcome {
            path: Some(path),
            mime: Some(img.mime_type),
            is_sprite_sheet: img.is_sprite_sheet_for_gif,
            failed: false,
        },
        Err(_) => DetachedImageOutcome {
            failed: true,
            ..Default::default()
        },
    }
}

async fn resolve_detached_image(
    data_dir: &Path,
    conversation_id: &str,
    card_id: String,
    prompt: String,
    is_gif: bool,
) -> DetachedImageOutcome {
    let result = tokio::task::spawn_blocking(move || {
        generate_luna_image(prompt, is_gif, None, None, Some(card_id))
    })
    .await
    .ok();
    finalize_detached_image(data_dir, conversation_id, result)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct GroupInbox {
    pub message: Option<GroupMessageDto>,
    pub reaction_message: Option<GroupMessageDto>,
    pub wave_id: String,
    pub typing_name: Option<String>,
    pub next_step_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct InboxPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group: Option<GroupInbox>,
    #[serde(default)]
    pub delivery_timing: Vec<ReplyDeliveryTiming>,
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
    pub voice_requested: Option<bool>,
    pub ai_segments: Vec<String>,
    pub post_image_segments: Vec<String>,
    pub reaction_emoji: Option<String>,
    pub reply_to_message_id: Option<String>,
    pub segment_quotes: Vec<ReplySegmentQuoteDto>,
    pub recall_directive: Option<RecallDirectiveDto>,
    pub typing_rhythm: String,
    pub generated_image_path: Option<String>,
    #[serde(default)]
    pub sticker: Option<StickerMediaDto>,
    pub generated_image_mime: Option<String>,
    pub generated_image_is_sprite_sheet: bool,
    #[serde(default)]
    pub image_failed: bool,
    #[serde(default)]
    pub cached_input_tokens: Option<u32>,
    #[serde(default)]
    pub total_input_tokens: Option<u32>,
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
    assert_eq!(
        serde_json::from_str::<InboxPayload>(&saved)
            .unwrap()
            .into_dto(2)
            .silent_completion,
        Some(true)
    );
    assert_eq!(dto.followup_delay_sec, None);
    assert_eq!(dto.followup_sustain, None);
    assert_eq!(dto.delivery_timing, None);
    assert_eq!(dto.image_failed, Some(false));
    assert_eq!(dto.ai_segments, ["old"]);

    payload.image_failed = true;
    let saved_failed = serde_json::to_string(&payload).unwrap();
    assert_eq!(
        serde_json::from_str::<InboxPayload>(&saved_failed)
            .unwrap()
            .into_dto(3)
            .image_failed,
        Some(true)
    );
}

#[test]
fn detached_image_failures_are_marked_instead_of_silently_dropped() {
    let root = std::env::temp_dir().join(unique_id("luna_detached_img_test"));
    fs::create_dir_all(&root).unwrap();

    let img = |ok: bool, mime_type: &str, base64_data: &str, error_message: &str| {
        crate::api::image_generation::GeneratedImageResultDto {
            ok,
            status_code: if ok { 200 } else { 500 },
            latency_ms: 10,
            mime_type: mime_type.into(),
            base64_data: base64_data.into(),
            is_sprite_sheet_for_gif: false,
            error_message: error_message.into(),
            used_model: "fixture".into(),
        }
    };

    assert!(finalize_detached_image(&root, "chat_1", None).failed);
    let provider_failed = finalize_detached_image(
        &root,
        "chat_1",
        Some(img(false, "", "", "upstream failed")),
    );
    assert!(provider_failed.failed);
    assert_eq!(provider_failed.path, None);

    let decode_failed = finalize_detached_image(
        &root,
        "chat_1",
        Some(img(true, "image/png", "!!!not-base64!!!", "")),
    );
    assert!(decode_failed.failed);
    assert_eq!(decode_failed.path, None);

    let ok = finalize_detached_image(
        &root,
        "chat_1",
        Some(img(
            true,
            "image/png",
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAACklEQVR4nGMAAQAABQABDQottAAAAABJRU5ErkJggg==",
            "",
        )),
    );
    assert!(!ok.failed);
    assert!(ok.path.as_deref().is_some_and(|p| Path::new(p).is_file()));
    assert_eq!(ok.mime.as_deref(), Some("image/png"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn inbox_and_headless_context_share_the_due_times() {
    let root = std::env::temp_dir().join(unique_id("luna_delivery_test"));
    fs::create_dir_all(&root).unwrap();
    let store = Store::at(&root).unwrap();
    let now = now_ms();
    let mut payload: InboxPayload = serde_json::from_value(serde_json::json!({
        "event_id":"scheduled","kind":"detached_reply","card_id":"role_a","conversation_id":"chat",
        "ai_segments":["已到点","还没到点"],"post_image_segments":[],"segment_quotes":[],
        "typing_rhythm":"Steady","generated_image_is_sprite_sheet":false,
        "created_at_ms":now-1000,"local_offset_minutes":0,"ok":true,"error_message":""
    }))
    .unwrap();
    payload.delivery_timing = [-300, 60_000]
        .into_iter()
        .map(|offset| ReplyDeliveryTiming {
            typing_at_ms: now + offset - 250,
            deliver_at_ms: now + offset,
            pause_at_ms: None,
            resume_at_ms: None,
            recall_until_ms: None,
        })
        .collect();
    insert_inbox_event(&store, &payload).unwrap();
    let events = list_pending_inbox_events_internal(&store).unwrap();
    assert_eq!(
        events[0].delivery_timing.as_ref(),
        Some(&payload.delivery_timing)
    );
    assert_eq!(
        pending_turns_for_card(&store, "role_a").unwrap(),
        [(false, "已到点".into(), now - 300)]
    );

    payload.event_id = "same_role".into();
    payload.created_at_ms = now;
    payload
        .schedule(&store, ReplyAttention::Regular, now)
        .unwrap();
    assert!(payload.delivery_timing[0].typing_at_ms > now + 60_000);

    payload.card_id = "role_b".into();
    payload
        .schedule(&store, ReplyAttention::Regular, now)
        .unwrap();
    assert!(payload.delivery_timing[0].deliver_at_ms < now + 60_000);
    drop(store);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn legacy_hidden_bubbles_keep_visible_quotes_and_delivery_times() {
    let payload: InboxPayload = serde_json::from_value(serde_json::json!({
        "event_id":"legacy","kind":"detached_reply","card_id":"role_a","conversation_id":"chat",
        "ai_segments":["[[STATUS:busy]]", "画好了"], "post_image_segments":["[[PACE:B]]", "看看窗边"],
        "generated_image_path":"photo.png", "segment_quotes":[
            {"segment_index":0,"message_id":"hidden"}, {"segment_index":1,"message_id":"pre"},
            {"segment_index":null,"message_id":"photo"}, {"segment_index":3,"message_id":"post"}
        ], "typing_rhythm":"Steady","generated_image_is_sprite_sheet":false,
        "created_at_ms":1,"local_offset_minutes":0,"ok":true,"error_message":""
    }))
    .unwrap();
    let timings = |n| -> Vec<_> {
        (1..=n)
            .map(|at| ReplyDeliveryTiming {
                typing_at_ms: at,
                deliver_at_ms: at + 100,
                pause_at_ms: None,
                resume_at_ms: None,
                recall_until_ms: None,
            })
            .collect()
    };
    let mut media = payload.clone();
    media.delivery_timing = timings(5);
    let notification = detached_result("job", "角色".into(), String::new(), media.clone());
    let event = media.into_dto(1);
    assert_eq!(event.ai_segments, ["画好了"]);
    assert_eq!(event.post_image_segments, ["看看窗边"]);
    assert_eq!(notification.bubbles, event.ai_segments);
    assert_eq!(notification.post_image_bubbles, event.post_image_segments);
    assert_eq!(notification.delivery_timing, event.delivery_timing.unwrap());
    assert_eq!(
        notification.delivery_timing.iter().map(|row| row.deliver_at_ms).collect::<Vec<_>>(),
        [102, 103, 105]
    );
    assert_eq!(
        event.segment_quotes.iter().map(|quote| (quote.segment_index, quote.message_id.as_str())).collect::<Vec<_>>(),
        [(Some(0), "pre"), (None, "photo"), (Some(1), "post")]
    );

    let mut recall = payload;
    recall.generated_image_path = None;
    recall.post_image_segments.clear();
    recall.recall_directive = Some(RecallDirectiveDto {
        draft: "没画完[[STATUS:busy]]".into(),
        preceding_segments: 1,
    });
    recall.delivery_timing = timings(3);
    recall.delivery_timing[1].recall_until_ms = Some(103);
    let event = recall.into_dto(2);
    let plan = event.recall_directive.unwrap();
    assert_eq!(plan.preceding_segments, 0);
    assert_eq!(plan.draft, "没画完");
    let timing = event.delivery_timing.unwrap();
    assert_eq!(timing[0].recall_until_ms, Some(103));
    assert_eq!(timing[1].deliver_at_ms, 103);
}

impl InboxPayload {
    fn has_media(&self) -> bool {
        self.generated_image_path.is_some() || self.sticker.is_some()
    }

    fn rhythm(&self) -> ReplyTypingRhythm {
        match self.typing_rhythm.as_str() {
            "SinglePause" | "single_pause" => ReplyTypingRhythm::SinglePause,
            "DoublePause" | "double_pause" => ReplyTypingRhythm::DoublePause,
            _ => ReplyTypingRhythm::Steady,
        }
    }

    fn timed_text_slots(&self) -> impl Iterator<Item = (usize, &str)> {
        let has_image = self.has_media();
        let recall = self.recall_directive.as_ref().filter(|_| !has_image);
        let post_start = self.ai_segments.len() + usize::from(has_image);
        self.ai_segments
            .iter()
            .enumerate()
            .chain(
                self.post_image_segments
                    .iter()
                    .enumerate()
                    .map(move |(i, text)| (post_start + i, text)),
            )
            .map(move |(i, text)| {
                let recalled = recall.is_some_and(|r| i >= r.preceding_segments as usize);
                (i + usize::from(recalled), text.as_str())
            })
    }

    fn schedule(
        &mut self,
        store: &Store,
        attention: ReplyAttention,
        ready_ms: i64,
    ) -> Result<(), String> {
        if !self.ok || self.kind == "short_followup" {
            return Ok(());
        }
        let has_image = self.has_media();
        let mut bubbles = Vec::new();
        for (index, text) in self.ai_segments.iter().enumerate() {
            if !has_image {
                if let Some(recall) = self
                    .recall_directive
                    .as_ref()
                    .filter(|r| r.preceding_segments as usize == index)
                {
                    bubbles.push(ReplyDeliveryBubble {
                        text: recall.draft.clone(),
                        recalled: true,
                    });
                }
            }
            bubbles.push(ReplyDeliveryBubble {
                text: text.clone(),
                recalled: false,
            });
        }
        if has_image {
            bubbles.push(ReplyDeliveryBubble {
                text: String::new(),
                recalled: false,
            });
        }
        bubbles.extend(
            self.post_image_segments
                .iter()
                .map(|text| ReplyDeliveryBubble {
                    text: text.clone(),
                    recalled: false,
                }),
        );
        if bubbles.is_empty() {
            return Ok(());
        }
        // Headless turns for the same role share a flight lock. Give each turn
        // the same order in SQLite, the feed and the notification card.
        let previous_end: Option<i64> = store
            .read_with(|conn| {
                conn.query_row(
                    "SELECT json_extract(payload_json,'$.delivery_timing[#-1].deliver_at_ms')
                 FROM background_inbox WHERE card_id=?1 AND created_at_ms>=?2
                   AND json_array_length(json_extract(payload_json,'$.delivery_timing'))>0
                 ORDER BY seq DESC LIMIT 1",
                    params![self.card_id, self.created_at_ms - 3 * 60_000],
                    |row| row.get(0),
                )
                .optional()
                .map(|value| value.flatten())
                .map_err(Into::into)
            })
            .map_err(|e| e.to_string())?;
        let ready_ms = previous_end
            .filter(|end| *end >= self.created_at_ms)
            .map_or(ready_ms, |end| ready_ms.max(end + 330));
        self.delivery_timing = plan_reply_delivery(
            bubbles,
            attention,
            self.rhythm(),
            ready_ms,
            self.created_at_ms,
            0,
            true,
        );
        Ok(())
    }

    fn clean_assistant_text(&mut self) {
        use crate::api::chat_completion::clean_assistant_display;

        let pre_count = self.ai_segments.len();
        let has_media = self.has_media();
        let mut text_slots = Vec::with_capacity(pre_count + self.post_image_segments.len());
        let mut next = 0;
        for text in self.ai_segments.iter_mut().chain(&mut self.post_image_segments) {
            *text = clean_assistant_display(text);
            let kept = !text.is_empty();
            text_slots.push(kept.then_some(next));
            next += u32::from(kept);
        }

        // Quotes index text segments only. Delivery timing also includes the media or recalled draft.
        let had_segment_quotes = !self.segment_quotes.is_empty();
        self.segment_quotes.retain_mut(|quote| {
            let Some(index) = quote.segment_index else {
                return true;
            };
            let Some(&Some(index)) = text_slots.get(index as usize) else {
                return false;
            };
            quote.segment_index = Some(index);
            true
        });
        if had_segment_quotes && self.segment_quotes.is_empty() {
            self.reply_to_message_id = None;
        }
        let mut timing_slots: Vec<_> = text_slots.iter().map(Option::is_some).collect();
        let recall = self.recall_directive.take();
        if has_media {
            timing_slots.insert(pre_count, true);
        } else if let Some(mut recall) = recall {
            let index = recall.preceding_segments as usize;
            if index < pre_count {
                recall.draft = clean_assistant_display(&recall.draft);
                let correction = text_slots[index..pre_count].iter().flatten().next();
                let kept = correction.filter(|_| !recall.draft.is_empty());
                timing_slots.insert(index, kept.is_some());
                if let Some(&index) = kept {
                    recall.preceding_segments = index;
                    self.recall_directive = Some(recall);
                }
            }
        }
        if self.delivery_timing.len() == timing_slots.len() {
            self.delivery_timing = std::mem::take(&mut self.delivery_timing)
                .into_iter()
                .zip(timing_slots)
                .filter_map(|(timing, kept)| kept.then_some(timing))
                .collect();
        }
        self.ai_segments.retain(|text| !text.is_empty());
        self.post_image_segments.retain(|text| !text.is_empty());
        if let Some(group) = &mut self.group {
            for message in group.message.iter_mut().chain(&mut group.reaction_message) {
                if message.sender_card_id.is_some() {
                    message.content = clean_assistant_display(&message.content);
                }
            }
        }
    }

    fn into_dto(mut self, seq: i64) -> BackgroundInboxEventDto {
        self.clean_assistant_text();
        let rhythm = self.rhythm();
        let delivery_timing = if self.delivery_timing.is_empty() {
            None
        } else {
            Some(self.delivery_timing)
        };
        let (group_message, group_reaction_message, group_wave_id, group_typing_name, group_next_step_at_ms) = self.group.map_or(
            (None, None, None, None, None),
            |group| (group.message, group.reaction_message, Some(group.wave_id), group.typing_name, group.next_step_at_ms),
        );
        BackgroundInboxEventDto {
            group_message,
            group_reaction_message,
            group_wave_id,
            group_typing_name,
            group_next_step_at_ms,
            delivery_timing,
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
            voice_requested: self.voice_requested,
            ai_segments: self.ai_segments,
            post_image_segments: self.post_image_segments,
            reaction_emoji: self.reaction_emoji,
            reply_to_message_id: self.reply_to_message_id,
            segment_quotes: self.segment_quotes,
            recall_directive: self.recall_directive,
            typing_rhythm: rhythm,
            generated_image_path: self.generated_image_path,
            sticker: self.sticker,
            generated_image_mime: self.generated_image_mime,
            generated_image_is_sprite_sheet: self.generated_image_is_sprite_sheet,
            image_failed: Some(self.image_failed),
            cached_input_tokens: self.cached_input_tokens,
            total_input_tokens: self.total_input_tokens,
            created_at_ms: self.created_at_ms,
            local_offset_minutes: self.local_offset_minutes,
            ok: self.ok,
            error_message: self.error_message,
        }
    }
}

fn write_inbox_event(
    tx: &Transaction<'_>,
    payload: &InboxPayload,
    json: &str,
) -> crate::memory::DbResult<()> {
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
        if let Some(id) = payload.sticker.as_ref().and_then(|item| item.sticker_id.as_deref()) {
            let at = payload.delivery_timing.get(payload.ai_segments.len())
                .map_or(payload.created_at_ms, |timing| timing.deliver_at_ms);
            crate::stickers::record_delivery(tx, &payload.card_id, id, at)?;
        }
        for (index, text) in payload.timed_text_slots() {
            let at = payload
                .delivery_timing
                .get(index)
                .map_or(payload.created_at_ms, |timing| timing.deliver_at_ms);
            let day = resolve_local_clock(at, payload.local_offset_minutes).local_date;
            Store::record_checkin_delivery(tx, &payload.card_id, text, at, &day)?;
        }
    }
    Ok(())
}

#[cfg(test)]
fn insert_inbox_event(store: &Store, payload: &InboxPayload) -> Result<(), String> {
    let json = serde_json::to_string(payload).map_err(|e| e.to_string())?;
    store
        .write_with(|tx| write_inbox_event(tx, payload, &json))
        .map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments, reason = "keeps the commit callback and its delivery inputs explicit")]
pub(crate) fn insert_proactive_inbox_event(
    store: &Store,
    state: &ProactiveRoleState,
    conversation_id: &str,
    bubbles: &[String],
    attention: ReplyAttention,
    started_at_ms: i64,
    created_at_ms: i64,
    local_offset_minutes: i32,
    prepare_delivery: impl FnOnce(&Transaction<'_>) -> DbResult<()>,
) -> Result<TickCommit<(String, Vec<ReplyDeliveryTiming>)>, String> {
    let event_id = unique_id("evt_pro");
    let mut payload = InboxPayload {
        group: None,
        delivery_timing: Vec::new(),
        silent_completion: false,
        followup_delay_sec: None,
        followup_sustain: None,
        event_id,
        kind: "proactive".to_owned(),
        card_id: state.card_id.clone(),
        conversation_id: conversation_id.to_owned(),
        reply_turn_id: None,
        user_message_id: None,
        user_text: None,
        user_sent_at_ms: None,
        voice_requested: None,
        ai_segments: bubbles.to_vec(),
        post_image_segments: Vec::new(),
        reaction_emoji: None,
        reply_to_message_id: None,
        segment_quotes: Vec::new(),
        recall_directive: None,
        typing_rhythm: typing_rhythm_label(ReplyTypingRhythm::Steady).to_owned(),
        generated_image_path: None,
        sticker: None,
        generated_image_mime: None,
        generated_image_is_sprite_sheet: false,
        image_failed: false,
        cached_input_tokens: None,
        total_input_tokens: None,
        created_at_ms,
        local_offset_minutes,
        ok: true,
        error_message: String::new(),
    };
    payload.schedule(
        store,
        attention,
        started_at_ms + reply_reading_ms(attention, 0, 0),
    )?;
    let json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
    commit_tick(store, state, |tx| {
        prepare_delivery(tx)?;
        write_inbox_event(tx, &payload, &json)?;
        Ok((payload.event_id, payload.delivery_timing))
    })
}

pub(crate) fn write_group_inbox_event(
    db: &rusqlite::Connection, group: &str, event_id: &str, created_at_ms: i64,
    local_offset_minutes: i32, delivery: GroupInbox,
) -> DbResult<()> {
    let payload = InboxPayload {
        group: Some(delivery),
        delivery_timing: Vec::new(),
        silent_completion: false,
        followup_delay_sec: None,
        followup_sustain: None,
        event_id: event_id.to_owned(),
        kind: "group_proactive".into(),
        card_id: String::new(),
        conversation_id: group.into(),
        reply_turn_id: None,
        user_message_id: None,
        user_text: None,
        user_sent_at_ms: None,
        voice_requested: None,
        ai_segments: Vec::new(),
        post_image_segments: Vec::new(),
        reaction_emoji: None,
        reply_to_message_id: None,
        segment_quotes: Vec::new(),
        recall_directive: None,
        typing_rhythm: "Steady".into(),
        generated_image_path: None,
        sticker: None,
        generated_image_mime: None,
        generated_image_is_sprite_sheet: false,
        image_failed: false,
        cached_input_tokens: None,
        total_input_tokens: None,
        created_at_ms,
        local_offset_minutes,
        ok: true,
        error_message: String::new(),
    };
    db.prepare_cached(
        "INSERT INTO background_inbox(event_id,kind,card_id,conversation_id,payload_json,created_at_ms)
         VALUES(?1,'group_proactive','',?2,?3,?4)",
    )?.execute(params![event_id, group, serde_json::to_string(&payload)?, created_at_ms])?;
    Ok(())
}

pub(crate) fn clear_group_inbox(db: &rusqlite::Connection, group: &str) -> DbResult<()> {
    db.execute("DELETE FROM background_inbox WHERE kind='group_proactive' AND conversation_id=?1", [group])?;
    Ok(())
}

pub(crate) fn list_pending_inbox_events_internal(
    store: &Store,
) -> Result<Vec<BackgroundInboxEventDto>, String> {
    store
        .read_with(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT p.seq,p.payload_json FROM background_inbox p
                 LEFT JOIN role_memory r ON r.card_id=p.card_id
                 WHERE p.consumed=0 AND coalesce(r.deleted,0)=0
                 AND (coalesce(r.cleared_at_ms,0)=0 OR
                      coalesce(json_extract(p.payload_json,'$.user_sent_at_ms'),p.created_at_ms) > r.cleared_at_ms)
                 ORDER BY p.seq ASC",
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
            tx.execute(
                "DELETE FROM detached_jobs WHERE status!='running' AND updated_at_ms<?1",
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
    let now = now_ms();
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
                let mut p: InboxPayload = serde_json::from_str(&json)?;
                p.clean_assistant_text();
                // Foreground followup drafts may still be interrupted before delivery.
                if p.kind == "short_followup" || cutoff != 0 && p.user_sent_at_ms.is_some_and(|at| at <= cutoff) { continue; }
                if let Some(utext) = p.user_text.as_ref().filter(|t| !t.trim().is_empty()) {
                    turns.push((true, utext.clone(), p.user_sent_at_ms.unwrap_or(p.created_at_ms)));
                }
                let mut at = p.created_at_ms;
                let media_caption = p.sticker.as_ref().map(|item| crate::stickers::caption(item.description.as_deref()));
                let mut ai_lines: Vec<_> = p.timed_text_slots().collect();
                if let Some(caption) = &media_caption {
                    ai_lines.insert(p.ai_segments.len(), (p.ai_segments.len(), caption.as_str()));
                }
                let mut due = Vec::new();
                for (index, text) in ai_lines {
                    if let Some(timing) = p.delivery_timing.get(index) {
                        if timing.deliver_at_ms > now { break; }
                        at = timing.deliver_at_ms;
                    }
                    due.push(text);
                }
                let joined = due.join("\n");
                if !joined.trim().is_empty() {
                    turns.push((false, joined, at));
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

fn register_job(
    store: &Store,
    job_id: &str,
    meta: &DetachedJobMetadata,
) -> Result<(), String> {
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT OR IGNORE INTO detached_jobs(
                    job_id, kind, card_id, conversation_id, reply_turn_id,
                    status, created_at_ms, updated_at_ms
                 ) VALUES(?1,?2,?3,?4,?5,'running',?6,?6)",
                params![
                    job_id,
                    meta.kind,
                    meta.card_id.as_deref().unwrap_or_default(),
                    meta.conversation_id.as_deref().unwrap_or_default(),
                    meta.reply_turn_id,
                    now_ms(),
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
struct DetachedJobMetadata {
    #[serde(default)]
    ready_to_type_ms: Option<i64>,
    #[serde(default = "default_job_kind")]
    kind: String,
    #[serde(default)]
    card_id: Option<String>,
    #[serde(default)]
    conversation_id: Option<String>,
    #[serde(default)]
    reply_turn_id: Option<String>,
    request_id: Option<u32>,
    request_process_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DetachedJobInput {
    #[serde(flatten)]
    meta: DetachedJobMetadata,
    #[serde(default)]
    attention: ReplyAttention,
    user_text: Option<String>,
    #[serde(default)]
    user_message_id: Option<String>,
    #[serde(default)]
    user_sent_at_ms: Option<i64>,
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
    }))
    .unwrap();
    assert!(input.messages[0].images.is_empty() && input.messages[0].content.is_empty());
    assert_eq!(
        input.interaction_context,
        ChatInteractionContextDto::default()
    );
    assert_eq!(input.time_context, Some(ChatTimeContextDto::default()));
    let quotes = input.messages[1].reply_quotes.as_ref().unwrap();
    assert!(quotes.iter().all(|q| q.image_count == 0));
    assert_eq!(
        quotes.iter().map(|q| q.source).collect::<Vec<_>>(),
        [
            ReplyQuoteSource::Assistant,
            ReplyQuoteSource::User,
            ReplyQuoteSource::Recalled,
            ReplyQuoteSource::Unavailable
        ]
    );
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

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct DetachedJobResultJson {
    #[serde(default)]
    pub resumed: bool,
    #[serde(default)]
    pub next_wake_epoch_ms: Option<i64>,
    #[serde(default)]
    pub delivery_timing: Vec<ReplyDeliveryTiming>,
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
    #[serde(default)]
    pub sticker: Option<StickerMediaDto>,
    pub generated_image_mime: Option<String>,
    pub generated_image_is_sprite_sheet: bool,
    pub error_message: String,
}

const JOBS_DIR: &str = "luna_detached_jobs";

fn read_job<T: serde::de::DeserializeOwned>(root: &Path, job_id: &str) -> Result<T, String> {
    if job_id.is_empty() || job_id.len() > 100 ||
        !job_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
        return Err("后台任务 ID 无效".into());
    }
    let file = fs::File::open(root.join(JOBS_DIR).join(format!("{job_id}.json")))
        .map_err(|e| format!("无法读取后台任务：{e}"))?;
    serde_json::from_reader(BufReader::new(file)).map_err(|e| format!("无法解析后台任务：{e}"))
}

#[test]
fn detached_payload_reads_large_context_and_private_image_files() {
    let root = std::env::temp_dir().join(unique_id("luna_job_test"));
    let job_id = "job_large";
    let directory = root.join(JOBS_DIR).join(job_id);
    fs::create_dir_all(&directory).unwrap();
    let first = directory.join("first.png");
    let second = directory.join("second.jpg");
    fs::write(&first, [0x89, 0x50, 0x4e, 0x47]).unwrap();
    fs::write(&second, [0xff, 0xd8, 0xff]).unwrap();
    let body = "长截图的背景资料。".repeat(50_000);
    let json = serde_json::to_vec(&serde_json::json!({"messages": [{"role": "user", "content": body, "images": [
        {"mime_type":"image/png", "file_path": first},
        {"mime_type":"image/jpeg", "file_path": second},
        {"mime_type":"image/png", "base64_data":"YQ=="}
    ]}]})).unwrap();
    fs::write(root.join(JOBS_DIR).join("job_large.json"), &json).unwrap();
    assert!(json.len() > 1_048_576);
    let mut input: DetachedJobInput = read_job(&root, job_id).unwrap();
    assert_eq!(input.messages[0].content, body);
    let images = &mut input.messages[0].images;
    prepare_images(&root, job_id, images.iter_mut()).unwrap();
    assert_eq!(images.iter().map(|image| image.base64_data.as_str()).collect::<Vec<_>>(), ["iVBORw==", "/9j/", "YQ=="]);
    assert!(images.iter().all(|image| image.file_path.is_none()));
    let outside = root.join("outside.png");
    fs::write(&outside, b"outside").unwrap();
    images[0].file_path = Some(outside.to_string_lossy().into_owned());
    assert!(prepare_images(&root, job_id, images.iter_mut()).is_err());
    fs::remove_dir_all(root).unwrap();
}

pub(crate) fn register_detached_job(data_dir: &str, job_id: &str) -> Result<Option<i64>, String> {
    ensure_headless_storage(data_dir)?;
    let store = Store::current().map_err(|e| e.to_string())?;
    let meta: DetachedJobMetadata = read_job(Path::new(data_dir), job_id)?;
    register_job(&store, job_id, &meta)?;
    Ok(meta.ready_to_type_ms)
}

fn set_job_terminal(store: &Store, job_id: &str, status: &str, error: &str) -> Result<(), String> {
    store.write_with(|tx| {
        if status == "canceled" {
            tx.execute(
                "UPDATE background_inbox SET consumed=1 WHERE event_id=(
                    SELECT result_json FROM detached_jobs WHERE job_id=?1)",
                [job_id],
            )?;
        }
        tx.execute(
            "UPDATE detached_jobs SET status=?2,error_message=?3,updated_at_ms=?4
             WHERE job_id=?1 AND (status='running' OR (?2='canceled' AND status='completed'))",
            params![job_id, status, error, now_ms()],
        )?;
        Ok(())
    }).map_err(|e| e.to_string())
}

pub(crate) fn stop_detached_job(data_dir: &str, job_id: &str, error: &str) -> Result<(), String> {
    ensure_headless_storage(data_dir)?;
    let store = Store::current().map_err(|e| e.to_string())?;
    let status = if error.is_empty() { "canceled" } else { "failed" };
    set_job_terminal(&store, job_id, status, error)
}

static ACTIVE_JOBS: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

struct ActiveJob<'a>(&'a str);

impl<'a> ActiveJob<'a> {
    fn claim(job_id: &'a str) -> Option<Self> {
        ACTIVE_JOBS.lock().expect("detached job registry").insert(job_id.to_owned())
            .then(|| Self(job_id))
    }
}

impl Drop for ActiveJob<'_> {
    fn drop(&mut self) {
        ACTIVE_JOBS.lock().expect("detached job registry").remove(self.0);
    }
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum DetachedJobExecution {
    Reply(Box<DetachedJobResultJson>),
    State { status: String, ok: bool, error_message: String },
}

impl DetachedJobExecution {
    fn state(status: &str, error: String) -> Self {
        Self::State { status: status.into(), ok: status == "completed", error_message: error }
    }
}

fn recover_job(store: &Store, job_id: &str) -> Result<Option<DetachedJobExecution>, String> {
    type Receipt = (String, String, String, Option<String>);
    let receipt: Option<Receipt> = store.read_with(|conn| {
        conn.query_row(
            "SELECT j.status,j.error_message,j.result_json,i.payload_json FROM detached_jobs j
             LEFT JOIN background_inbox i ON i.event_id=j.result_json AND i.consumed=0
             WHERE j.job_id=?1 AND j.status<>'running'", [job_id],
             |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ).optional().map_err(Into::into)
    }).map_err(|e| e.to_string())?;
    let Some((status, error, legacy_result, json)) = receipt else { return Ok(None) };
    if status != "completed" {
        return Ok(Some(DetachedJobExecution::state(&status, error)));
    }
    let mut reply = if let Some(json) = json {
        let payload: InboxPayload = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        let Some((card, _)) = character_reply_context(Some(&payload.card_id)) else {
            return Ok(Some(DetachedJobExecution::state(&status, error)));
        };
        detached_result(job_id, display_name_for_card(&card), card.avatar_path, payload)
    } else if legacy_result.starts_with('{') {
        let mut reply: DetachedJobResultJson = serde_json::from_str(&legacy_result).map_err(|e| e.to_string())?;
        // Old receipts may outlive their consumed inbox rows.
        reply.delivery_timing.clear();
        reply
    } else {
        return Ok(Some(DetachedJobExecution::state(&status, error)));
    };
    reply.resumed = true;
    Ok(Some(DetachedJobExecution::Reply(Box::new(reply))))
}

pub(crate) async fn execute_detached_job(data_dir: &str, job_id: &str) -> Result<DetachedJobExecution, String> {
    ensure_headless_storage(data_dir)?;
    let store = Store::current().map_err(|e| e.to_string())?;
    let Some(_claim) = ActiveJob::claim(job_id) else {
        return Ok(DetachedJobExecution::state("in_flight", String::new()));
    };
    if let Some(result) = recover_job(&store, job_id)? {
        return Ok(result);
    }
    let root = Path::new(data_dir);
    let result = async {
        let input: DetachedJobInput = read_job(root, job_id)?;
        register_job(&store, job_id, &input.meta)?;
        let request = input.meta.bound_request();
        // Wrapping the full operation also cancels time spent queued behind a
        // role's other work. The final SQLite commit shares this request lock.
        match request_tasks::run(request, execute_registered_job(&store, job_id, input, root, request)).await {
            Some(Ok(Some(reply))) => Ok(DetachedJobExecution::Reply(Box::new(reply))),
            Some(Err(error)) => Err(error),
            Some(Ok(None)) | None => {
                set_job_terminal(&store, job_id, "canceled", "")?;
                Ok(DetachedJobExecution::state("canceled", String::new()))
            }
        }
    }.await;
    if let Err(error) = &result {
        set_job_terminal(&store, job_id, "failed", error)?;
    }
    result
}

#[test]
fn duplicate_claim_does_not_release_the_owner() {
    let job_id = "job_claim_fixture";
    let owner = ActiveJob::claim(job_id).unwrap();
    assert!(ActiveJob::claim(job_id).is_none());
    assert!(ActiveJob::claim(job_id).is_none());
    drop(owner);
    assert!(ActiveJob::claim(job_id).is_some());
}

impl DetachedJobMetadata {
    fn bound_request(&self) -> Option<u32> {
        self.request_id.filter(|_| self.request_process_id.as_deref() == Some(request_tasks::process_id()))
    }
}

fn prepare_images<'a>(
    root: &Path, job_id: &str, images: impl Iterator<Item = &'a mut ChatImageInput>,
) -> Result<(), String> {
    let mut remaining = MAX_REQUEST_BASE64_BYTES;
    let mut private_root = None;
    for image in images {
        if let Some(path) = image.file_path.take() {
            if private_root.is_none() {
                private_root = Some(root.join(JOBS_DIR).join(job_id).canonicalize()
                    .map_err(|e| format!("无法读取任务图片目录：{e}"))?);
            }
            let canonical = fs::canonicalize(path).map_err(|e| format!("无法读取任务图片：{e}"))?;
            if !canonical.starts_with(private_root.as_ref().unwrap()) || !canonical.is_file() {
                return Err("任务图片不在私有任务目录内".into());
            }
            let file = fs::File::open(canonical).map_err(|e| format!("无法打开任务图片：{e}"))?;
            let max_bytes = remaining.min(MAX_IMAGE_BASE64_CHARS) / 4 * 3;
            image.base64_data = encode_downloaded_image(file, max_bytes)?.1;
        }
        remaining = remaining.checked_sub(image.base64_data.len()).ok_or("任务图片总量超出限制")?;
    }
    Ok(())
}

async fn execute_registered_job(
    store: &Store, job_id: &str, mut input: DetachedJobInput, data_root: &Path, request: Option<u32>,
) -> Result<Option<DetachedJobResultJson>, String> {
    // Old queued work may still carry a foreground-only continuation.
    if input.meta.kind == "short_followup" || input.interaction_context.short_followup.is_some() {
        return Ok(None);
    }
    let (card, _) = character_reply_context(input.meta.card_id.as_deref())
        .ok_or_else(|| "该会话的角色卡已删除".to_string())?;
    let card_id = card.id.clone();
    let display_name = display_name_for_card(&card);
    let created_ms = now_ms();
    let user_sent_at = input.user_sent_at_ms.unwrap_or(created_ms);
    let next_wake = record_user_activity_internal(
        store, &card_id, user_sent_at, input.local_offset_minutes, secure_random_u64(),
    )?;
    let lock = role_flight_lock(&card_id);
    let _guard = lock.lock().await;
    if input.meta.kind == "quick_reply" {
        let text = input.user_text.as_deref().ok_or("缺少快捷回复内容")?;
        return execute_quick_reply(
            store, job_id, data_root, card, text, user_sent_at, input.local_offset_minutes, next_wake,
        ).await;
    }
    let conversation_id = input.meta.conversation_id.take().filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("chat_{card_id}"));

    if input.meta.kind == "image_gen" {
        let mut req = input.image_request.ok_or("缺少生图请求参数")?;
        prepare_images(data_root, job_id, req.reference_image.iter_mut())?;
        let cid = card_id.clone();
        let img_res = tokio::task::spawn_blocking(move || {
            generate_luna_image(req.prompt, req.is_gif, req.reference_image, None, Some(cid))
        })
        .await
        .map_err(|e| e.to_string())?;

        let done_ms = now_ms();
        let (event_prefix, path, mime, error) = if img_res.ok {
            let path = save_generated_image_file(
                data_root,
                &conversation_id,
                &img_res.mime_type,
                &img_res.base64_data,
            )?;
            (
                "evt_img",
                Some(path),
                Some(img_res.mime_type),
                String::new(),
            )
        } else {
            ("evt_img_err", None, None, img_res.error_message)
        };
        let mut payload = InboxPayload {
            group: None,
            delivery_timing: Vec::new(),
            silent_completion: false,
            followup_delay_sec: None,
            followup_sustain: None,
            event_id: unique_id(event_prefix),
            kind: "detached_image".into(),
            card_id,
            conversation_id,
            reply_turn_id: input.meta.reply_turn_id,
            user_message_id: input.user_message_id,
            user_text: None,
            user_sent_at_ms: input.user_sent_at_ms,
            voice_requested: None,
            ai_segments: Vec::new(),
            post_image_segments: Vec::new(),
            reaction_emoji: None,
            reply_to_message_id: None,
            segment_quotes: Vec::new(),
            recall_directive: None,
            typing_rhythm: "Steady".into(),
            generated_image_path: path,
            sticker: None,
            generated_image_mime: mime,
            generated_image_is_sprite_sheet: img_res.ok && img_res.is_sprite_sheet_for_gif,
            image_failed: !img_res.ok,
            cached_input_tokens: None,
            total_input_tokens: None,
            created_at_ms: done_ms,
            local_offset_minutes: input.local_offset_minutes,
            ok: img_res.ok,
            error_message: error,
        };
        payload.schedule(store, input.attention, created_ms)?;
        return finish_detached_job(store, job_id, display_name, card.avatar_path, payload, request);
    }

    // Default: `"chat_reply"`
    let mut interaction_ctx = input.interaction_context;
    if interaction_ctx.single_user_message_id.is_none() {
        interaction_ctx.single_user_message_id = input.user_message_id.clone();
    }
    let local_time = input
        .local_time
        .or_else(|| Some(rfc3339_from_ms(created_ms, input.local_offset_minutes)));

    prepare_images(data_root, job_id, input.messages.iter_mut().flat_map(|turn| &mut turn.images))?;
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
    )
    .await;

    let outcome = if reply.ok && input.auto_generate_image {
        if let Some(img_req) = reply.image_gen_request.clone() {
            let is_gif = img_req.is_gif || input.user_asked_for_gif;
            resolve_detached_image(
                data_root,
                &conversation_id,
                card_id.clone(),
                img_req.prompt,
                is_gif,
            )
            .await
        } else {
            DetachedImageOutcome::default()
        }
    } else {
        DetachedImageOutcome::default()
    };

    let done_ms = now_ms();
    let event_id = unique_id("evt_rep");
    let rhythm_str = typing_rhythm_label(reply.typing_rhythm).to_owned();
    let quotes = reply.segment_quotes.unwrap_or_default();
    let recall = reply.recall_directive;

    let mut payload = InboxPayload {
        group: None,
        delivery_timing: Vec::new(),
        silent_completion: reply.silent_completion,
        followup_delay_sec: reply.followup_delay_sec,
        followup_sustain: reply.followup_sustain,
        event_id,
        kind: "detached_reply".to_owned(),
        card_id,
        conversation_id,
        reply_turn_id: input.meta.reply_turn_id,
        user_message_id: input.user_message_id,
        user_text: None,
        user_sent_at_ms: input.user_sent_at_ms,
        voice_requested: reply.voice_requested,
        ai_segments: reply.segments,
        post_image_segments: reply.post_image_segments,
        reaction_emoji: reply.reaction_emoji,
        reply_to_message_id: reply.reply_to_message_id,
        segment_quotes: quotes,
        recall_directive: recall,
        typing_rhythm: rhythm_str,
        generated_image_path: outcome.path,
        sticker: reply.sticker,
        generated_image_mime: outcome.mime,
        generated_image_is_sprite_sheet: outcome.is_sprite_sheet,
        image_failed: outcome.failed,
        cached_input_tokens: reply.cached_input_tokens,
        total_input_tokens: reply.total_input_tokens,
        created_at_ms: done_ms,
        local_offset_minutes: input.local_offset_minutes,
        ok: reply.ok,
        error_message: reply.error_message,
    };
    payload.schedule(
        store,
        input.attention,
        input.meta.ready_to_type_ms.unwrap_or(created_ms),
    )?;
    finish_detached_job(store, job_id, display_name, card.avatar_path, payload, request)
}

fn finish_detached_job(
    store: &Store,
    job_id: &str,
    display_name: String,
    avatar_path: String,
    payload: InboxPayload,
    request: Option<u32>,
) -> Result<Option<DetachedJobResultJson>, String> {
    let event_json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
    let status = if payload.ok { "completed" } else { "failed" };
    let result = store
        .write(request, |tx| {
            // Store only a receipt. The inbox remains the source of the result
            // payload and is also where GIF finalization updates its path.
            let updated = tx.execute(
                "UPDATE detached_jobs SET status=?2,error_message=?3,result_json=?4,updated_at_ms=?5
                 WHERE job_id=?1 AND status='running'",
                params![job_id, status, payload.error_message, payload.event_id, payload.created_at_ms],
            )?;
            if updated == 1 { write_inbox_event(tx, &payload, &event_json)?; }
            Ok(updated == 1)
        });
    if !matches!(result, Ok(true)) {
        if let Some(path) = &payload.generated_image_path {
            let _ = fs::remove_file(path);
        }
    }
    match result {
        Ok(true) => Ok(Some(detached_result(job_id, display_name, avatar_path, payload))),
        Ok(false) => Ok(None),
        Err(_) if request_tasks::cancelled(request) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn detached_result(
    job_id: &str,
    display_name: String,
    avatar_path: String,
    mut payload: InboxPayload,
) -> DetachedJobResultJson {
    payload.clean_assistant_text();
    DetachedJobResultJson {
        resumed: false,
        next_wake_epoch_ms: None,
        delivery_timing: payload.delivery_timing,
        ok: payload.ok,
        job_id: job_id.to_owned(),
        status: if payload.ok { "completed" } else { "failed" }.to_owned(),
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
        sticker: payload.sticker,
        generated_image_mime: payload.generated_image_mime,
        generated_image_is_sprite_sheet: payload.generated_image_is_sprite_sheet,
        error_message: payload.error_message,
    }
}

#[allow(clippy::too_many_arguments, reason = "existing headless quick-reply dispatch inputs")]
async fn execute_quick_reply(
    store: &Store,
    job_id: &str,
    data_root: &Path,
    card: crate::api::provider_config::CharacterCardDto,
    user_text: &str,
    user_sent_at_ms: i64,
    local_offset_minutes: i32,
    next_wake: Option<i64>,
) -> Result<Option<DetachedJobResultJson>, String> {
    let trimmed_text = user_text.trim();
    if trimmed_text.is_empty() {
        return Err("快捷回复内容不能为空".to_string());
    }
    let display_name = display_name_for_card(&card);

    let clock = crate::living_timeline::resolve_local_clock(user_sent_at_ms, local_offset_minutes);
    let role_ctx = store
        .role_context_for_proactive(&card.id, &clock.local_date, user_sent_at_ms, 14)
        .map_err(|e| e.to_string())?;
    let conversation_id = role_ctx
        .conversation_id
        .clone()
        .unwrap_or_else(|| format!("chat_proactive_{}", card.id));

    let user_message_id = format!("msg_{job_id}");
    let mut turns = Vec::new();
    let mut previous_msg_at: Option<i64> = None;

    for t in &role_ctx.recent_turns {
        let role = if t.is_user { "user" } else { "assistant" };
        let sent_rfc =
            (t.sent_at_ms > 0).then(|| rfc3339_from_ms(t.sent_at_ms, local_offset_minutes));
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
    for (is_user, text, ts) in pending_turns_for_card(store, &card.id)? {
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

    let attention = advance_live_state_0token(store, &card.id, user_sent_at_ms, local_offset_minutes)?
        .map_or(ReplyAttention::Regular, |(_, live)| live.attention_at(user_sent_at_ms))
        .with_chat_gap(previous_msg_at.map(|at| user_sent_at_ms - at));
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
            ..Default::default()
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

    let outcome = if reply.ok {
        if let Some(img_req) = reply.image_gen_request.clone() {
            resolve_detached_image(
                data_root,
                &conversation_id,
                card.id.clone(),
                img_req.prompt,
                img_req.is_gif,
            )
            .await
        } else {
            DetachedImageOutcome::default()
        }
    } else {
        DetachedImageOutcome::default()
    };

    let done_ms = now_ms();
    let mut payload = InboxPayload {
        group: None,
        delivery_timing: Vec::new(),
        silent_completion: reply.silent_completion,
        followup_delay_sec: reply.followup_delay_sec,
        followup_sustain: reply.followup_sustain,
        event_id: unique_id("evt_qr"),
        kind: "quick_reply".to_owned(),
        card_id: card.id.clone(),
        conversation_id,
        reply_turn_id: Some(job_id.to_owned()),
        user_message_id: Some(user_message_id),
        user_text: Some(trimmed_text.to_owned()),
        user_sent_at_ms: Some(user_sent_at_ms),
        voice_requested: reply.voice_requested,
        ai_segments: reply.segments,
        post_image_segments: reply.post_image_segments,
        reaction_emoji: reply.reaction_emoji,
        reply_to_message_id: reply.reply_to_message_id,
        segment_quotes: reply.segment_quotes.unwrap_or_default(),
        recall_directive: reply.recall_directive,
        typing_rhythm: typing_rhythm_label(reply.typing_rhythm).to_owned(),
        generated_image_path: outcome.path,
        sticker: reply.sticker,
        generated_image_mime: outcome.mime,
        generated_image_is_sprite_sheet: outcome.is_sprite_sheet,
        image_failed: outcome.failed,
        cached_input_tokens: reply.cached_input_tokens,
        total_input_tokens: reply.total_input_tokens,
        created_at_ms: done_ms,
        local_offset_minutes,
        ok: reply.ok,
        error_message: reply.error_message,
    };
    payload.schedule(
        store,
        attention,
        user_sent_at_ms + reply_reading_ms(attention, trimmed_text.chars().count() as u32, 0),
    )?;

    // Recompute next wake cleanly if proactive is enabled.
    let pstate = load_proactive_state(store, &card.id)?;
    let effective_wake = if pstate.enabled {
        let plan = load_daily_plan(store, &card.id, done_ms, local_offset_minutes)?;
        compute_next_wake_at_ms(
            &pstate, plan.as_ref(), has_due_commitment(&role_ctx, &clock.local_date),
            done_ms, local_offset_minutes, secure_random_u64(),
        ).or(next_wake)
    } else {
        None
    };

    let mut result = finish_detached_job(store, job_id, display_name, card.avatar_path, payload, None)?;
    if let Some(result) = &mut result {
        result.next_wake_epoch_ms = effective_wake;
    }
    Ok(result)
}
