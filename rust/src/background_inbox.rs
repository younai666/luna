use std::collections::HashSet;
use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};

use crate::api::chat_completion::{
    complete_chat_internal, ChatBubbleInput, ChatBubbleKind, ChatImageInput,
    ChatInteractionContextDto, ChatTimeContextDto, ChatTurnInput, RecallDirectiveDto,
    ReplyQuoteSource, ReplySegmentQuoteDto, ReplyTypingRhythm, MAX_IMAGE_BASE64_CHARS,
    MAX_REQUEST_BASE64_BYTES,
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
use crate::living_timeline::{
    advance_live_state_0token, load_daily_plan, local_datetime, resolve_local_clock,
};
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
    local_datetime(ms, offset_minutes).to_rfc3339()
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

fn save_generated_image_file_from_path(
    data_dir: &Path,
    conversation_id: &str,
    mime_type: &str,
    spool_path: &str,
) -> Result<String, String> {
    let spool_root = data_dir
        .join(crate::api::image_generation::GEN_SPOOL_DIR)
        .canonicalize()
        .map_err(|e| format!("无法读取生图暂存目录：{e}"))?;
    let canonical = fs::canonicalize(spool_path).map_err(|e| format!("无法读取生图文件：{e}"))?;
    if !canonical.starts_with(&spool_root) || !canonical.is_file() {
        return Err("生图文件不在私有暂存目录内".to_string());
    }
    let media_dir = data_dir
        .join("luna_chat_media")
        .join(sanitize_path_segment(conversation_id));
    fs::create_dir_all(&media_dir).map_err(|e| format!("创建图片目录失败：{e}"))?;
    let ext = extension_for_mime(mime_type);
    let file_name = format!("{}_bg.{ext}", unique_id("img"));
    let target = media_dir.join(file_name);
    let moved = match fs::rename(&canonical, &target) {
        Ok(()) => Ok(()),
        Err(_) => {
            let result = fs::copy(&canonical, &target).map(|_| ());
            let _ = fs::remove_file(&canonical);
            result
        }
    };
    moved.map_err(|e| format!("保存生成图片失败：{e}"))?;
    Ok(target.to_string_lossy().into_owned())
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
    let saved = match img.saved_path.as_deref() {
        Some(path) if !path.is_empty() => {
            save_generated_image_file_from_path(data_dir, conversation_id, &img.mime_type, path)
        }
        _ => save_generated_image_file(data_dir, conversation_id, &img.mime_type, &img.base64_data),
    };
    match saved {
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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
    pub snapshot_requested: Option<bool>,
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
            saved_path: None,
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
    let notification = detached::detached_result("job", "角色".into(), String::new(), media.clone());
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
            if !has_image
                && let Some(recall) = self
                    .recall_directive
                    .as_ref()
                    .filter(|r| r.preceding_segments as usize == index)
                {
                    bubbles.push(ReplyDeliveryBubble {
                        text: recall.draft.clone(),
                        recalled: true,
                    });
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
            snapshot_requested: self.snapshot_requested,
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
        event_id,
        kind: "proactive".to_owned(),
        card_id: state.card_id.clone(),
        conversation_id: conversation_id.to_owned(),
        ai_segments: bubbles.to_vec(),
        typing_rhythm: typing_rhythm_label(ReplyTypingRhythm::Steady).to_owned(),
        created_at_ms,
        local_offset_minutes,
        ok: true,
        ..Default::default()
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
        event_id: event_id.to_owned(),
        kind: "group_proactive".into(),
        conversation_id: group.into(),
        typing_rhythm: "Steady".into(),
        created_at_ms,
        local_offset_minutes,
        ok: true,
        ..Default::default()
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

pub(crate) struct PendingInboxTurn {
    pub is_user: bool,
    pub text: String,
    pub sent_at_ms: i64,
    pub user_message_id: Option<String>,
    pub reply_turn_id: Option<String>,
}

/// Returns un-acknowledged background turns (`(is_user, text, sent_at_ms)`) for `card_id`
/// in chronological order so headless quick-replies and proactive ticks stay coherent
/// even before Flutter merges `background_inbox`.
pub(crate) fn pending_turns_for_card(
    store: &Store,
    card_id: &str,
) -> Result<Vec<(bool, String, i64)>, String> {
    Ok(pending_turns_with_ids_for_card(store, card_id)?
        .into_iter()
        .map(|turn| (turn.is_user, turn.text, turn.sent_at_ms))
        .collect())
}

pub(crate) fn pending_turns_with_ids_for_card(
    store: &Store,
    card_id: &str,
) -> Result<Vec<PendingInboxTurn>, String> {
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
                let turn_id = p.reply_turn_id.clone().or_else(|| Some(p.event_id.clone()));
                if let Some(utext) = p.user_text.as_ref().filter(|t| !t.trim().is_empty()) {
                    turns.push(PendingInboxTurn {
                        is_user: true,
                        text: utext.clone(),
                        sent_at_ms: p.user_sent_at_ms.unwrap_or(p.created_at_ms),
                        user_message_id: p.user_message_id.clone(),
                        reply_turn_id: turn_id.clone(),
                    });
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
                    turns.push(PendingInboxTurn {
                        is_user: false,
                        text: joined,
                        sent_at_ms: at,
                        user_message_id: None,
                        reply_turn_id: turn_id,
                    });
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
    if let (Some(prev), Some(root)) = (maybe_prev, data_dir)
        && prev != trimmed {
            let media_root = root.join("luna_chat_media");
            let prev_path = PathBuf::from(&prev);
            if prev_path.starts_with(&media_root) {
                let _ = fs::remove_file(prev_path);
            }
        }
    Ok(true)
}

fn typing_rhythm_label(r: ReplyTypingRhythm) -> &'static str {
    match r {
        ReplyTypingRhythm::Steady => "Steady",
        ReplyTypingRhythm::SinglePause => "SinglePause",
        ReplyTypingRhythm::DoublePause => "DoublePause",
    }
}

mod detached;
pub(crate) use detached::{
    execute_detached_job, get_detached_job_status_internal, list_active_detached_jobs_internal,
    register_detached_job, stop_detached_job,
};
