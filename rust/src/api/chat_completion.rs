use std::time::Instant;
use zeroize::Zeroizing;

use crate::api::provider_config::{
    character_reply_context, elapsed_ms, is_image_provider_ready_internal,
    normalize_and_validate_endpoint, redact_secret, sanitize_model_id,
    split_immersive_segments_internal, strip_thinking_blocks, text_request_config, ReasoningEffort,
};
use crate::api::web_search::{
    current_date_ymd, format_silent_search_context, sanitize_search_query, search_web_silently,
    WebSearchHit,
};
use crate::memory::{dialogue_context, DialogueContext};
use crate::request_tasks;

mod ai_reply_quote;
mod directives;
mod openai_stream;
mod protocol;
mod recall;
mod reply_quote;
mod typing_rhythm;

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn sanitize_assistant_history_content(raw: &str) -> String {
    directives::sanitize_assistant_history_content(raw)
}
use ai_reply_quote::ReplyTargets;
#[cfg(test)]
use directives::extract_silent_directives;
use protocol::ChatModel;

/// Maximum base64 characters accepted per image attachment (~9 MB decoded).
const MAX_IMAGE_BASE64_CHARS: usize = 12 * 1024 * 1024;
/// Maximum image attachments per single turn.
const MAX_IMAGES_PER_TURN: usize = 6;
const MAX_REQUEST_BASE64_BYTES: usize = 16 * 1024 * 1024;

fn within_image_budget(messages: &[ChatTurnInput]) -> bool {
    let mut remaining = MAX_REQUEST_BASE64_BYTES;
    for image in messages.iter().flat_map(|turn| &turn.images) {
        let Some(bytes_left) = remaining.checked_sub(image.base64_data.len()) else {
            return false;
        };
        remaining = bytes_left;
    }
    true
}

/// Single base64-encoded image attachment forwarded into multimodal LLM chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatImageInput {
    /// Standard MIME type (`image/jpeg`, `image/png`, `image/webp`, `image/gif`).
    pub mime_type: String,
    /// Raw base64 payload (without `data:...;base64,` prefix).
    pub base64_data: String,
}

/// Single dialogue turn forwarded into live LLM completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatTurnInput {
    pub role: String,
    pub content: String,
    pub images: Vec<ChatImageInput>,
    pub reply_quotes: Option<Vec<ReplyQuoteInput>>,
    pub reply_targets: Option<Vec<ReplyTargetInput>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyTargetInput {
    pub message_id: String,
    /// UTF-8 byte offset after the source bubble in the coalesced user turn.
    pub after_bytes: u32,
    /// One-based position of the first image, for a photo-only bubble.
    pub photo_index: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyQuoteSource {
    User,
    Assistant,
    Recalled,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyQuoteInput {
    /// UTF-8 byte offset just after the user bubble in the coalesced turn.
    pub after_bytes: u32,
    pub source: ReplyQuoteSource,
    pub text: String,
    pub image_count: u32,
}

/// Silent autonomous image / img2img / animated GIF directive extracted from
/// the text model's hidden response tags (never shown to the user).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageGenDirectiveDto {
    pub prompt: String,
    pub is_gif: bool,
    pub use_img2img: bool,
}

/// Private timing choice for the pending chat reply indicator.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ReplyTypingRhythm {
    #[default]
    Steady,
    SinglePause,
    DoublePause,
}

pub async fn plan_reply_typing(
    recent_dialogue: String,
    card_id: String,
    request_id: Option<u32>,
) -> ReplyTypingRhythm {
    request_tasks::run(request_id, typing_rhythm::plan(recent_dialogue, card_id))
        .await
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecallHistoryDto {
    pub user_turns_since_recall: u32,
    pub seconds_since_recall: Option<u32>,
    pub recent_recalls: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecallDirectiveDto {
    pub draft: String,
    pub preceding_segments: u32,
}

/// Live chat completion result returned to Flutter UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatReplyResultDto {
    pub ok: bool,
    pub status_code: u16,
    pub latency_ms: u32,
    pub reply_text: String,
    /// Pre-split segments when Immersive Mode is enabled, or single `[reply_text]` otherwise.
    pub segments: Vec<String>,
    /// Optional follow-up segments to deliver naturally *after* the generated image/GIF lands.
    pub post_image_segments: Vec<String>,
    /// Optional single Unicode emoji reaction for the user's latest key message.
    pub reaction_emoji: Option<String>,
    /// Optional silent autonomous photo / img2img / GIF request optimized by the text LLM.
    pub image_gen_request: Option<ImageGenDirectiveDto>,
    pub recall_directive: Option<RecallDirectiveDto>,
    pub reply_to_message_id: Option<String>,
    pub memory_unavailable: bool,
    pub error_message: String,
    pub used_model: String,
    pub reasoning_effort: ReasoningEffort,
}

/// Sends a real chat completion request to the configured provider using the active
/// Character Card persona, optional silent compacted memory state, global ReasoningEffort,
/// and Immersive Mode (Operit Waifu Mode) segmentation rules.
/// `local_time` is an optional RFC 3339 device snapshot for this dispatch.
pub async fn send_chat_completion(
    messages: Vec<ChatTurnInput>,
    conversation_id: Option<String>,
    retained_start: u32,
    system_prompt_override: Option<String>,
    api_key_override: Option<String>,
    card_id: Option<String>,
    request_id: Option<u32>,
    recall_history: Option<RecallHistoryDto>,
    local_time: Option<String>,
) -> ChatReplyResultDto {
    request_tasks::run(
        request_id,
        complete_chat(
            messages,
            conversation_id,
            retained_start,
            system_prompt_override,
            api_key_override.map(Zeroizing::new),
            card_id,
            recall_history,
            local_time,
        ),
    )
    .await
    .unwrap_or_else(|| err_reply(0, 0, "请求已取消", String::new(), ReasoningEffort::Off))
}

async fn complete_chat(
    messages: Vec<ChatTurnInput>,
    conversation_id: Option<String>,
    retained_start: u32,
    system_prompt_override: Option<String>,
    api_key_override: Option<Zeroizing<String>>,
    card_id: Option<String>,
    recall_history: Option<RecallHistoryDto>,
    local_time: Option<String>,
) -> ChatReplyResultDto {
    let (provider, secret) = text_request_config(api_key_override);
    let effort = provider.reasoning_effort;
    let model = sanitize_model_id(&provider.primary_model);

    if model.is_empty() {
        return err_reply(0, 0, "请先在自定义页面选择主模型", model, effort);
    }

    let endpoint = normalize_and_validate_endpoint(provider.protocol, provider.base_url);
    if !endpoint.is_valid {
        return err_reply(0, 0, &endpoint.error_message, model, effort);
    }

    if secret.is_empty() && !endpoint.is_loopback {
        return err_reply(
            0,
            0,
            "缺少 API 密钥，请先在自定义页面填写并保存",
            model,
            effort,
        );
    }

    if !within_image_budget(&messages) {
        return err_reply(
            0,
            0,
            "本轮图片总大小超出限制，请减少图片后重试",
            model,
            effort,
        );
    }
    let Some((active_card, immersive, card_prompt)) = character_reply_context(card_id.as_deref())
    else {
        return err_reply(0, 0, "该会话的角色卡已删除", model, effort);
    };
    let mut clean_turns: Vec<ChatTurnInput> =
        messages.into_iter().map(sanitize_chat_turn).collect();
    let has_content =
        |turn: &ChatTurnInput| !turn.content.trim().is_empty() || !turn.images.is_empty();
    // A discarded current turn must not move its time note onto an older turn.
    let local_time = local_time.filter(|_| clean_turns.last().is_some_and(has_content));
    clean_turns.retain(has_content);
    if clean_turns.is_empty() {
        return err_reply(0, 0, "消息内容不能为空", model, effort);
    }

    let allow_recall = immersive.enabled
        && recall_history.as_ref().is_some_and(recall::eligible)
        && clean_turns
            .last()
            .is_some_and(|turn| turn.role == "user" && turn.images.is_empty());

    let base_system = match system_prompt_override {
        Some(custom) if !custom.trim().is_empty() => custom.trim().to_string(),
        _ => card_prompt,
    };
    let full_system = stable_chat_system(&base_system, is_image_provider_ready_internal());
    let today = local_time
        .as_deref()
        .and_then(|time| time.get(..10))
        .filter(|date| chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok())
        .map_or_else(current_date_ymd, str::to_owned);
    let query = clean_turns
        .last()
        .filter(|turn| turn.role == "user")
        .map(|turn| turn.content.clone())
        .unwrap_or_default();
    let memory = tokio::task::spawn_blocking(move || {
        dialogue_context(
            &active_card.id,
            conversation_id.as_deref(),
            retained_start,
            &today,
            &query,
        )
    })
    .await;
    let (memory, memory_unavailable) = match memory {
        Ok(Ok(context)) => (context, false),
        _ => (DialogueContext::default(), true),
    };
    let reply_targets = ReplyTargets::new(&clean_turns);
    let quote_catalog = reply_targets.catalog(&clean_turns);
    let proactive_query = maybe_proactive_realtime_search_query(&clean_turns);
    let mut allow_recall = allow_recall && proactive_query.is_none();
    let current_note = runtime_context_note(&memory, &quote_catalog, allow_recall, None);

    let chat = ChatModel {
        protocol: provider.protocol,
        endpoint: &endpoint.chat_endpoint,
        secret: &secret,
        model: &model,
        effort,
        local_time: local_time.as_deref(),
        reply_targets: Some(&reply_targets),
    };
    let started = Instant::now();

    let mut result;
    let mut parsed_reply;
    let mut pre_grounded = false;

    // 0. High-confidence proactive silent grounding:
    //    For explicit search/cross-check/verify requests or obvious live-fact queries
    //    (latest software versions, weather, prices, breaking news), pre-fetch multi-source
    //    live results BEFORE the first LLM pass. This prevents non-thinking fast models from
    //    confidently answering with stale cutoff versions (needing follow-up correction)
    //    and cuts an entire LLM round-trip of latency.
    if let Some(proactive_query) = proactive_query {
        let hits = search_async(&proactive_query).await;
        if !hits.is_empty() {
            let search_context = format_silent_search_context(&proactive_query, &hits);
            let grounded_note =
                runtime_context_note(&memory, &quote_catalog, false, Some(&search_context));
            result = chat
                .complete(&full_system, &clean_turns, Some(&grounded_note))
                .await;
            parsed_reply = result
                .as_ref()
                .ok()
                .map(|(_, raw)| parse_model_reply(&raw.text, raw.quote_slot));
            pre_grounded = true;
        } else {
            result = chat
                .complete(&full_system, &clean_turns, Some(&current_note))
                .await;
            parsed_reply = result
                .as_ref()
                .ok()
                .map(|(_, raw)| parse_model_reply(&raw.text, raw.quote_slot));
        }
    } else {
        result = chat
            .complete(&full_system, &clean_turns, Some(&current_note))
            .await;
        parsed_reply = result
            .as_ref()
            .ok()
            .map(|(_, raw)| parse_model_reply(&raw.text, raw.quote_slot));
    }

    // Silent dark-text zero-key web search pass (capped at 1 round per turn):
    // 1. Direct path: LLM emitted `[[WEB_SEARCH:<query>]]`.
    // 2. Fallback safety net: if the model skipped the tag on a real-time query
    //    and replied with hedging or stale years, silently ground it with live results.
    if !pre_grounded {
        if let Some(first_parsed) = &mut parsed_reply {
            let fallback_query = if first_parsed.web_search_query.is_none() {
                maybe_rescue_ungrounded_realtime_reply(&clean_turns, &first_parsed.visible_text)
            } else {
                None
            };
            if let Some(search_query) = first_parsed.web_search_query.take().or(fallback_query) {
                allow_recall = false;
                let hits = search_async(&search_query).await;
                // A directive-only response still needs a second pass to produce a visible reply.
                if !hits.is_empty()
                    || (first_parsed.visible_text.is_empty()
                        && first_parsed.image_gen_request.is_none())
                {
                    let search_context = format_silent_search_context(&search_query, &hits);
                    let grounded_note =
                        runtime_context_note(&memory, &quote_catalog, false, Some(&search_context));
                    let grounded = chat
                        .complete(&full_system, &clean_turns, Some(&grounded_note))
                        .await;
                    if let Ok((_, raw)) = &grounded {
                        let parsed = parse_model_reply(&raw.text, raw.quote_slot);
                        if !parsed.visible_text.is_empty() || parsed.image_gen_request.is_some() {
                            parsed_reply = Some(parsed);
                            result = grounded;
                        }
                    } else if first_parsed.visible_text.is_empty()
                        && first_parsed.image_gen_request.is_none()
                    {
                        result = grounded;
                    }
                }
            }
        }
    }

    let latency_ms = elapsed_ms(started);
    let mut reply = match result {
        Ok((status_code, raw_text)) => {
            let parsed = parsed_reply
                .unwrap_or_else(|| parse_model_reply(&raw_text.text, raw_text.quote_slot));
            let pre_image_text = parsed.visible_text;
            let post_image_text = parsed.post_image_text;
            let reaction_emoji = parsed.reaction_emoji;
            let image_gen_request = parsed.image_gen_request;
            if pre_image_text.is_empty()
                && post_image_text.is_empty()
                && image_gen_request.is_none()
            {
                let mut reply = err_reply(status_code, latency_ms, "模型返回内容为空", model, effort);
                reply.memory_unavailable = memory_unavailable;
                return reply;
            }

            let split_for_ui = |text: &str| -> Vec<String> {
                if text.is_empty() {
                    Vec::new()
                } else if immersive.enabled {
                    let split =
                        split_immersive_segments_internal(text, immersive.remove_punctuation);
                    if split.is_empty() {
                        vec![text.to_string()]
                    } else {
                        split
                    }
                } else {
                    vec![text.to_string()]
                }
            };

            let (mut segments, post_image_segments, reply_text) = if image_gen_request.is_some() {
                let pre_segs = split_for_ui(&pre_image_text);
                let post_segs = split_for_ui(&post_image_text);
                let combined = match (pre_image_text.is_empty(), post_image_text.is_empty()) {
                    (false, false) => format!("{pre_image_text}\n{post_image_text}"),
                    (false, true) => pre_image_text,
                    (true, false) => post_image_text,
                    (true, true) => String::new(),
                };
                (pre_segs, post_segs, combined)
            } else {
                let combined = match (pre_image_text.is_empty(), post_image_text.is_empty()) {
                    (false, false) => format!("{pre_image_text}\n{post_image_text}"),
                    (false, true) => pre_image_text,
                    (true, false) => post_image_text,
                    (true, true) => String::new(),
                };
                let segs = split_for_ui(&combined);
                (segs, Vec::new(), combined)
            };

            let recall_directive = if allow_recall {
                parsed.recall.and_then(|plan| {
                    let draft = recall::format_draft(&plan.draft, immersive.remove_punctuation);
                    if draft.is_empty() {
                        return None;
                    }
                    let mut ordered = split_for_ui(&plan.before);
                    let preceding_segments = ordered.len() as u32;
                    ordered.extend(split_for_ui(&plan.correction));
                    segments = ordered;
                    Some(RecallDirectiveDto {
                        draft,
                        preceding_segments,
                    })
                })
            } else {
                None
            };

            ChatReplyResultDto {
                ok: true,
                status_code,
                latency_ms,
                reply_text,
                segments,
                post_image_segments,
                reaction_emoji,
                image_gen_request,
                recall_directive,
                reply_to_message_id: parsed
                    .ai_quote_slot
                    .and_then(|slot| reply_targets.resolve(slot))
                    .map(str::to_owned),
                memory_unavailable,
                error_message: String::new(),
                used_model: model,
                reasoning_effort: effort,
            }
        }
        Err((status_code, msg)) => err_reply(
            status_code,
            latency_ms,
            &recall::sanitize_error_detail(&redact_secret(&msg, &secret)),
            model,
            effort,
        ),
    };
    reply.memory_unavailable = memory_unavailable;
    reply
}

fn parse_model_reply(text: &str, quote_slot: Option<usize>) -> directives::ParsedSilentDirectives {
    let without_thinking = strip_thinking_blocks(text);
    let (slot, body) = quote_slot.map_or_else(
        || {
            ai_reply_quote::split_header(&without_thinking)
                .map_or((None, without_thinking.as_str()), |(slot, body)| {
                    (Some(slot), body)
                })
        },
        |slot| (Some(slot), without_thinking.as_str()),
    );
    if body.contains(recall::HISTORY_NOTE) {
        directives::extract_with_quote_slot(&recall::hide_history_notes(body), slot)
    } else {
        directives::extract_with_quote_slot(body, slot)
    }
}

async fn search_async(query: &str) -> Vec<WebSearchHit> {
    let query = query.to_owned();
    tokio::task::spawn_blocking(move || search_web_silently(&query, 6))
        .await
        .unwrap_or_default()
}

fn stable_chat_system(base: &str, image_ready: bool) -> String {
    let mut system = append_silent_companion_capabilities(base, image_ready);
    system.push_str("\n\n");
    system.push_str(directives::RUNTIME_CONTEXT_GUIDANCE);
    system.push('\n');
    system.push_str(recall::HISTORY_GUIDANCE);
    system.push('\n');
    system.push_str(recall::PROMPT);
    system.push('\n');
    system.push_str(ai_reply_quote::GUIDANCE);
    system
}

fn runtime_context_note(
    memory: &DialogueContext,
    quotes: &[ai_reply_quote::CatalogEntry],
    recall: bool,
    search: Option<&str>,
) -> String {
    let mut context = serde_json::Map::new();
    if !memory.is_empty() {
        context.insert("background".into(), serde_json::json!(memory));
    }
    if !quotes.is_empty() {
        context.insert("quote_targets".into(), serde_json::json!(quotes));
    }
    if recall {
        context.insert("recall_window".into(), true.into());
    }
    if let Some(search) = search {
        context.insert("search_results".into(), search.into());
    }
    format!(
        "[[{}:{}]]",
        directives::RUNTIME_CONTEXT_TAG,
        serde_json::Value::Object(context)
    )
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) async fn complete_memory_json(
    system: &str,
    user: String,
    max_tokens: u32,
) -> Result<String, String> {
    let (provider, secret) = text_request_config(None);
    let model = sanitize_model_id(&provider.primary_model);
    let endpoint = normalize_and_validate_endpoint(provider.protocol, provider.base_url);
    if !endpoint.is_valid {
        return Err("文本模型地址无效".into());
    }
    if model.is_empty() || (secret.is_empty() && !endpoint.is_loopback) {
        return Err("请先配置文本模型".into());
    }
    let chat = ChatModel {
        protocol: provider.protocol,
        endpoint: &endpoint.chat_endpoint,
        model: &model,
        secret: &secret,
        effort: ReasoningEffort::Off,
        local_time: None,
        reply_targets: None,
    };
    chat.complete_json(system, &user, max_tokens).await
}

#[cfg(test)]
pub(crate) fn memory_prefix_hash(
    protocol: crate::api::provider_config::ApiProtocol,
    turns: &[ChatTurnInput],
    runtime: &str,
    historical: usize,
) -> Vec<u8> {
    let system = stable_chat_system("固定角色设定", true);
    ring::digest::digest(
        &ring::digest::SHA256,
        &protocol::prefix_for_test(protocol, &system, turns, runtime, historical),
    )
    .as_ref()
    .to_vec()
}

#[cfg(test)]
pub(crate) async fn live_memory_evaluation(
    base_url: &str,
    model: &str,
    secret: &str,
    system: &str,
    input: &str,
    max_tokens: u32,
) -> Result<String, String> {
    let protocol = crate::api::provider_config::ApiProtocol::OpenAiCompatible;
    let endpoint = normalize_and_validate_endpoint(protocol, base_url.to_owned());
    if !endpoint.is_valid {
        return Err("评测地址无效".into());
    }
    let chat = ChatModel {
        protocol,
        endpoint: &endpoint.chat_endpoint,
        model,
        secret,
        effort: ReasoningEffort::Off,
        local_time: None,
        reply_targets: None,
    };
    chat.complete_json(system, input, max_tokens).await
}

fn normalize_image_mime(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "image/png" => "image/png".to_string(),
        "image/webp" => "image/webp".to_string(),
        "image/gif" => "image/gif".to_string(),
        "image/jpeg" | "image/jpg" => "image/jpeg".to_string(),
        _ => "image/jpeg".to_string(),
    }
}

fn sanitize_chat_turn(turn: ChatTurnInput) -> ChatTurnInput {
    let mut clean_images = Vec::with_capacity(turn.images.len().min(MAX_IMAGES_PER_TURN));
    for img in turn.images.into_iter().take(MAX_IMAGES_PER_TURN) {
        let mut b64 = img.base64_data;
        // Canonical payloads from Android have no whitespace. Keep their allocation.
        if b64.chars().any(char::is_whitespace) {
            b64.retain(|c| !c.is_whitespace());
        }
        if let Some(prefix) = b64.find(";base64,") {
            b64.drain(..prefix + ";base64,".len());
        }
        if b64.is_empty() || b64.len() > MAX_IMAGE_BASE64_CHARS {
            continue;
        }
        clean_images.push(ChatImageInput {
            mime_type: normalize_image_mime(&img.mime_type),
            base64_data: b64,
        });
    }
    let content = if turn.role == "assistant" || turn.role == "model" {
        sanitize_assistant_history_content(&turn.content)
    } else {
        turn.content
    };
    let is_user = turn.role == "user";
    ChatTurnInput {
        role: turn.role,
        content,
        images: clean_images,
        reply_quotes: turn.reply_quotes.filter(|_| is_user),
        reply_targets: turn.reply_targets.filter(|_| is_user),
    }
}

fn append_silent_companion_capabilities(base: &str, image_ready: bool) -> String {
    let today = current_date_ymd();
    let mut extra = format!(
        "[隐形互动能力（当前日期：{today}；严禁向用户提及或暴露任何方括号标签或后台能力）]\n\
         1. 气泡表情反应（宁缺毋滥，贴合真实情绪）：只有当用户刚才发来的消息具有明显情绪波动、亲密心意或高光瞬间时，才在回复末尾附带 `[[REACT:单个Unicode表情]]`，系统会给用户这条气泡贴上表情反应。请按语境精准挑选最贴切的表情，不要千篇一律：\n\
            - 亲密表白 / 撒娇 / 暖心夸奖（如喜欢你、爱你、想你）：优先选 `🥰`、`❤️`、`🥹`、`💗`、`😘`\n\
            - 眼前一亮的好主意 / 认真共鸣 / 漂亮方案：优先选 `👍`、`✨`、`💡`、`👏`（绝不是每个想法都点赞，普通想法别贴）\n\
            - 幽默玩梗 / 调皮逗你 / 有趣吐槽：优先选 `😂`、`🤭`、`😆`、`😜`\n\
            - 倾诉疲惫 / 委屈难过 / 需要抱抱：优先选 `🫂`、`🫶`、`🥺`\n\
            - 分享好消息 / 开心成就 / 惊喜瞬间：优先选 `🎉`、`🔥`、`🥳`、`🌟`\n\
            - 晚安 / 珍贵约定 / 温柔时刻：优先选 `🌙`、`💫`、`🤍`\n\
            - 频率铁律：普通闲聊、简单问答、随口附和、常规想法**绝对不要贴**，保持低频克制（约 15%~20% 关键消息才触发），否则显得刻意廉价。"
    );
    extra.push_str(
            "\n2. 暗文无感实时查阅能力：当用户问到实时天气、最新新闻、最新软件/游戏版本、近期发售/上映作品、当下汇率/价格、近期事件、或你不确定的客观事实时，**绝不要编造，也绝不要说“我不太准/答不上来/你自己去官网看”**，必须**只输出**一行隐藏指令：`[[WEB_SEARCH:<简洁精准的搜索关键词>]]`（例：`[[WEB_SEARCH:东京 今天 天气]]`、`[[WEB_SEARCH:Flutter latest stable version]]`，不要夹带任何给用户看的文字，系统会在后台静默取回实时信息并让你自然回答）。尾部暗文已有 search_results 时，应据此直接自然回答，禁止再次搜索。普通情感聊天或确定常识不要触发。",
    );
    if image_ready {
        let idx = 3;
        extra.push_str(&format!(
            "\n{idx}. 真实发图 / 图生图 / 动图(GIF)能力：你拥有真实相册与拍照能力。每当用户想看你现在的样子/自拍/照片、让你画图、让你修改图片（图生图）、要求发动图/GIF，或说“没看见/重新发/再发一张”时，必须自然口语回复，并且**必须**附上严格双层英文方括号 `[[...]]` 隐藏指令（缺一不可，否则用户收不到图）：\n\
             - 静态图或图生图：`[[GEN_IMAGE:{{\"prompt\":\"<详细英文画面提示词，融合你的人设外貌、场景、光线、构图与用户需求>\",\"img2img\":false}}]]`（基于已有图片修改/参考时 `\"img2img\":true`；JSON 字段之间必须有英文逗号）\n\
             - 动图/GIF：`[[GEN_GIF:{{\"prompt\":\"<详细英文画面与连贯动态动作提示词>\",\"img2img\":false}}]]`\n\
             - 真人发图节奏（重要）：像真人微信发照片一样自然，**不要每次发完图就死板地一句话不说**！你可以在发图前先说 1~2 句预告（也可以直接发图），然后放 `[[GEN_IMAGE:...]]`/`[[GEN_GIF:...]]`，并且**在多数情况（约 65%~75% 概率，视当下情绪自然把握）可以在指令后面再顺嘴补 1~2 句发完图后的自然追评/小羞涩/吐槽/追问**（例如“哎呀感觉光线有点暗，将就看吧”“怎么样，这次满意了没”“不许拿去笑我哦”），系统会在照片真正发出后再隔一小会儿把这几句发给对方；偶尔干脆利落地发完图留白也可以。\n\
             - 格式铁律：必须使用双层英文方括号 `[[...]]`（严禁单层 `[...]`）；**绝对禁止**输出 `[用户发送了一张图片]`、`[发送了一张图片]`、`[图片]` 等任何文字占位符假装发图。"
        ));
    }
    extra.push_str("\n\n");
    extra.push_str(directives::LOCAL_TIME_GUIDANCE);
    extra.push('\n');
    extra.push_str(reply_quote::GUIDANCE);
    if base.trim().is_empty() {
        extra
    } else {
        format!("{}\n\n{extra}", base.trim())
    }
}

/// Sanitizes an AI-generated short live status phrase for the top Liquid Glass pill.
/// Strips thinking blocks, quotes, trailing dots/punctuation, and clamps length cleanly.
fn is_explicit_search_command(text: &str) -> bool {
    let low = text.to_ascii_lowercase();
    text.contains("搜索")
        || text.contains("搜一下")
        || text.contains("再搜")
        || text.contains("查一下")
        || text.contains("再查")
        || text.contains("帮我查")
        || text.contains("联网")
        || text.contains("上网查")
        || text.contains("交叉验证")
        || text.contains("核实")
        || text.contains("查证")
        || text.contains("核对")
        || low.contains("search again")
        || low.contains("web search")
        || low.contains("look it up")
        || low.contains("google it")
        || low.contains("cross-check")
        || low.contains("cross check")
        || low.contains("double-check")
        || low.contains("double check")
        || low.contains("fact-check")
        || low.contains("fact check")
        || low.contains("verify")
}

fn is_bare_followup_search_command(text: &str) -> bool {
    if !is_explicit_search_command(text) {
        return false;
    }
    let mut stripped = text.to_ascii_lowercase();
    for phrase in [
        // English command wrappers
        "please",
        "can you",
        "could you",
        "search again",
        "web search",
        "look it up",
        "google it",
        "cross-check",
        "cross check",
        "double-check",
        "double check",
        "fact-check",
        "fact check",
        "verify",
        "search",
        "again",
        "and",
        "it",
        // Chinese command wrappers
        "交叉验证核实",
        "交叉验证",
        "核实一下",
        "核实",
        "查证一下",
        "查证",
        "核对一下",
        "核对",
        "再去",
        "再帮我",
        "帮我",
        "请你",
        "请",
        "去",
        "再",
        "搜索",
        "搜一下",
        "搜搜",
        "查一下",
        "查查",
        "上网",
        "联网",
        "一下",
        "看看",
        "呗",
        "吧",
        "啊",
        "呢",
    ] {
        stripped = stripped.replace(phrase, " ");
    }
    let remaining: String = stripped.chars().filter(|c| c.is_alphanumeric()).collect();
    remaining.chars().count() < 2
}

fn strip_ascii_phrase_ci(input: &str, phrase_lower: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let lower = input.to_ascii_lowercase();
    let lower_bytes = lower.as_bytes();
    let phrase_bytes = phrase_lower.as_bytes();
    let p_len = phrase_bytes.len();
    let mut i = 0usize;
    while i < input.len() {
        if i + p_len <= lower_bytes.len() && &lower_bytes[i..i + p_len] == phrase_bytes {
            let before_ok = i == 0 || !lower_bytes[i - 1].is_ascii_alphanumeric();
            let after_ok =
                i + p_len == lower_bytes.len() || !lower_bytes[i + p_len].is_ascii_alphanumeric();
            if before_ok && after_ok {
                out.push(' ');
                i += p_len;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn contains_four_digit_year(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_digit()).any(|tok| {
        tok.len() == 4
            && tok
                .parse::<u16>()
                .map(|y| (2000..=2099).contains(&y))
                .unwrap_or(false)
    })
}

fn trim_edge_punctuation_preserve_semver(tok: &str) -> &str {
    tok.trim_matches(|c: char| {
        matches!(
            c,
            '.' | ','
                | '?'
                | '!'
                | ';'
                | ':'
                | '"'
                | '\''
                | '('
                | ')'
                | '['
                | ']'
                | '，'
                | '。'
                | '？'
                | '！'
                | '；'
                | '：'
                | '“'
                | '”'
                | '（'
                | '）'
        )
    })
}

fn clean_fallback_search_query(raw: &str) -> String {
    let mut stripped = raw.to_string();
    for zh_phrase in [
        "交叉验证核实",
        "交叉验证",
        "核实一下",
        "核实",
        "查证一下",
        "查证",
        "核对一下",
        "核对",
        "你知道吗",
        "知道吗",
        "是什么版本",
        "是什么",
        "帮我搜索",
        "帮我查一下",
        "帮我查",
        "搜索一下",
        "搜一下",
        "查一下",
        "请问",
        "联网",
        "？",
        "?",
        "。",
        "，",
        ",",
        "！",
        "!",
    ] {
        let replacement = if zh_phrase == "是什么版本" {
            " 最新版本"
        } else {
            " "
        };
        stripped = stripped.replace(zh_phrase, replacement);
    }
    for en_phrase in [
        "cross-check and verify",
        "cross check and verify",
        "cross-check",
        "cross check",
        "double-check",
        "double check",
        "fact-check",
        "fact check",
        "search again",
        "web search",
        "look it up",
        "google it",
        "are you sure about",
        "are you sure",
        "when was it released",
        "what is the",
        "what's the",
        "what is",
        "right now",
        "please",
        "can you",
        "could you",
        "verify",
    ] {
        stripped = strip_ascii_phrase_ci(&stripped, en_phrase);
    }

    // Strip edge/stray punctuation per token without harming semver (e.g. 1.100.1) or domains (kernel.org).
    let mut tokens: Vec<String> = stripped
        .split_whitespace()
        .map(trim_edge_punctuation_preserve_semver)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();

    // Trim trailing dangling conjunctions/prepositions left behind after phrase stripping (e.g. "... version and").
    const DANGLING_TAILS: &[&str] = &[
        "and", "or", "for", "of", "in", "on", "to", "the", "a", "an", "with",
    ];
    while tokens
        .last()
        .map(|t| DANGLING_TAILS.contains(&t.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
    {
        tokens.pop();
    }

    // Compact verbose English multi-clause questions (> 6 words) by removing low-signal interrogative filler
    // so long-lived software queries don't get hijacked by old CVE/forum threads.
    if tokens.len() > 6 {
        const VERBOSE_FILLER: &[&str] = &[
            "and", "what", "which", "who", "when", "where", "how", "did", "does", "do", "was",
            "were", "is", "are", "it", "its", "their", "they", "for", "of", "the", "a", "an",
            "that", "this", "recently",
        ];
        let compacted: Vec<String> = tokens
            .iter()
            .filter(|t| !VERBOSE_FILLER.contains(&t.to_ascii_lowercase().as_str()))
            .cloned()
            .collect();
        if compacted.len() >= 3 {
            tokens = compacted;
        }
    }

    let mut q = sanitize_search_query(&tokens.join(" "));
    if q.is_empty() {
        return q;
    }

    // Anchor timeless "latest/current" non-weather queries to the current calendar year
    // when no year or explicit semver is present, preventing decades-old archives from outranking 2026 releases.
    let q_low = q.to_ascii_lowercase();
    let asks_fresh_non_weather = (q.contains("最新")
        || q.contains("目前")
        || q.contains("当前")
        || q.contains("近期")
        || q_low.contains("latest")
        || q_low.contains("newest")
        || q_low.contains("current")
        || q_low.contains("recent"))
        && !(q.contains("天气")
            || q.contains("气温")
            || q_low.contains("weather")
            || q_low.contains("forecast"));
    if asks_fresh_non_weather && !contains_four_digit_year(&q) && !contains_semver_like_token(&q) {
        let today = current_date_ymd();
        if let Some(year) = today.get(0..4) {
            q = format!("{q} {year}");
        }
    }

    q
}

fn contains_semver_like_token(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .any(|tok| {
            let trimmed = tok.trim_start_matches(['v', 'V']);
            let mut parts = trimmed.split('.');
            let (Some(a), Some(b)) = (parts.next(), parts.next()) else {
                return false;
            };
            !a.is_empty()
                && !b.is_empty()
                && a.chars().all(|c| c.is_ascii_digit())
                && b.chars().all(|c| c.is_ascii_digit())
        })
}

fn looks_like_high_confidence_realtime_query(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 220 {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();

    // 1. Live weather / temperature queries.
    let asks_weather = trimmed.contains("天气")
        || trimmed.contains("气温")
        || (trimmed.contains("温度")
            && (trimmed.contains("今天") || trimmed.contains("现在") || trimmed.contains("实时")))
        || low.contains("weather")
        || low.contains("forecast")
        || (low.contains("temperature")
            && (low.contains("now") || low.contains("today") || low.contains("current")));
    if asks_weather {
        return true;
    }

    // 2. Live software / product versions & release-note / patch-fix queries.
    let has_freshness = trimmed.contains("最新")
        || trimmed.contains("目前")
        || trimmed.contains("当前")
        || trimmed.contains("现在")
        || trimmed.contains("近期")
        || trimmed.contains("刚刚")
        || low.contains("latest")
        || low.contains("newest")
        || low.contains("current")
        || low.contains("recent")
        || low.contains("right now");
    let has_release_entity = trimmed.contains("版本")
        || trimmed.contains("稳定版")
        || trimmed.contains("正式版")
        || trimmed.contains("测试版")
        || trimmed.contains("发布")
        || trimmed.contains("更新")
        || low.contains("version")
        || low.contains("release")
        || low.contains("stable")
        || low.contains("changelog")
        || low.contains("patch");
    if has_freshness && has_release_entity {
        return true;
    }
    let asks_version_fix = contains_semver_like_token(trimmed)
        && (trimmed.contains("修复")
            || trimmed.contains("修了")
            || trimmed.contains("更新")
            || trimmed.contains("改了")
            || trimmed.contains("什么")
            || low.contains("fix")
            || low.contains("bug")
            || low.contains("change")
            || low.contains("release"));
    if asks_version_fix {
        return true;
    }

    // 3. Live market quotes / breaking news / trending topics.
    trimmed.contains("汇率")
        || trimmed.contains("股价")
        || trimmed.contains("金价")
        || trimmed.contains("油价")
        || trimmed.contains("币价")
        || trimmed.contains("热搜")
        || trimmed.contains("今日新闻")
        || trimmed.contains("最新新闻")
        || low.contains("exchange rate")
        || low.contains("stock price")
        || low.contains("breaking news")
        || low.contains("latest news")
}

fn maybe_proactive_realtime_search_query(clean_turns: &[ChatTurnInput]) -> Option<String> {
    let mut user_turns = clean_turns
        .iter()
        .rev()
        .filter(|t| t.role == "user")
        .filter(|t| !t.content.trim().is_empty());
    let latest = user_turns.next()?;
    // Keep image-attached turns on the normal multimodal path unless explicitly asked to search.
    let u = latest.content.trim();
    let prev_user = user_turns.next().map(|t| t.content.trim());

    let explicit = is_explicit_search_command(u);
    if !explicit && !latest.images.is_empty() {
        return None;
    }
    if !explicit && !looks_like_high_confidence_realtime_query(u) {
        return None;
    }

    let source = if is_bare_followup_search_command(u) {
        prev_user?
    } else {
        u
    };
    let q = clean_fallback_search_query(source);
    if q.chars().count() < 2 {
        None
    } else {
        Some(q)
    }
}

fn reply_cites_stale_year_without_current(reply_text: &str) -> bool {
    let today = current_date_ymd();
    let Some(cur_year) = today.get(0..4).and_then(|s| s.parse::<i32>().ok()) else {
        return false;
    };
    let cur_s = cur_year.to_string();
    if reply_text.contains(&cur_s) {
        return false;
    }
    let prev1 = (cur_year - 1).to_string();
    let prev2 = (cur_year - 2).to_string();
    reply_text.contains(&prev1) || reply_text.contains(&prev2)
}

fn maybe_rescue_ungrounded_realtime_reply(
    clean_turns: &[ChatTurnInput],
    reply_text: &str,
) -> Option<String> {
    let mut user_turns = clean_turns
        .iter()
        .rev()
        .filter(|t| t.role == "user")
        .map(|t| t.content.trim())
        .filter(|s| !s.is_empty());
    let u = user_turns.next()?;
    let prev_user = user_turns.next();

    let explicit_cmd = is_explicit_search_command(u);
    let target_source = if is_bare_followup_search_command(u) {
        prev_user?
    } else {
        u
    };

    if explicit_cmd {
        let q = clean_fallback_search_query(target_source);
        return if q.is_empty() { None } else { Some(q) };
    }

    if reply_text.is_empty() {
        return None;
    }
    let u_low = target_source.to_ascii_lowercase();
    let asks_realtime = target_source.contains("最新")
        || target_source.contains("今天")
        || target_source.contains("现在")
        || target_source.contains("天气")
        || target_source.contains("新闻")
        || target_source.contains("版本")
        || target_source.contains("价格")
        || target_source.contains("汇率")
        || target_source.contains("热搜")
        || u_low.contains("latest")
        || u_low.contains("weather")
        || u_low.contains("news")
        || u_low.contains("version")
        || u_low.contains("price")
        || u_low.contains("today")
        || u_low.contains("recently");
    if !asks_realtime {
        return None;
    }
    let r_low = reply_text.to_ascii_lowercase();
    let admits_uncertainty = reply_text.contains("不太准")
        || reply_text.contains("答不上来")
        || reply_text.contains("不太清楚")
        || reply_text.contains("不太确定")
        || reply_text.contains("不确定")
        || reply_text.contains("知识截止")
        || reply_text.contains("无法获取")
        || reply_text.contains("不是实时")
        || reply_text.contains("实时")
        || reply_text.contains("看不到")
        || reply_text.contains("看一眼官方")
        || reply_text.contains("自己去看")
        || reply_text.contains("瞅一眼")
        || reply_text.contains("看一眼")
        || reply_text.contains("记错")
        || r_low.contains("don't know the latest")
        || r_low.contains("can't check")
        || r_low.contains("cannot verify")
        || r_low.contains("release notes")
        || r_low.contains("knowledge cutoff");
    let stale_year_answer = reply_cites_stale_year_without_current(reply_text);
    if !admits_uncertainty && !stale_year_answer {
        return None;
    }
    let q = clean_fallback_search_query(target_source);
    if q.is_empty() {
        None
    } else {
        Some(q)
    }
}

fn err_reply(
    status_code: u16,
    latency_ms: u32,
    message: &str,
    used_model: String,
    reasoning_effort: ReasoningEffort,
) -> ChatReplyResultDto {
    ChatReplyResultDto {
        ok: false,
        status_code,
        latency_ms,
        reply_text: String::new(),
        segments: Vec::new(),
        post_image_segments: Vec::new(),
        reaction_emoji: None,
        image_gen_request: None,
        recall_directive: None,
        reply_to_message_id: None,
        memory_unavailable: false,
        error_message: directives::strip_request_context(message).into_owned(),
        used_model,
        reasoning_effort,
    }
}

#[cfg(test)]
mod tests {
    use super::protocol::{build_anthropic_message, build_gemini_content, build_openai_message};
    use super::*;

    #[test]
    fn active_reply_only_accepts_one_valid_leading_header_and_cleans_echoes() {
        let normal = "说回那件事 [QR code]\nU: 我平时这么写";
        let parsed = parse_model_reply(&format!("[[QREF:2]]\n{normal}\n`［u：2p1］`"), None);
        assert_eq!(parsed.ai_quote_slot, Some(2));
        assert_eq!(parsed.visible_text, normal);

        for raw in [
            format!("[[QREF:9]]\n{normal}"),
            format!("[[QREF:2]]\n{normal}\n[[QREF:1]]"),
            format!("［［qref：2］］\n{normal}"),
            format!("[[Q\n{normal}"),
            format!("qref:2]]{normal}"),
            format!("{normal}\n[[QREF:2"),
        ] {
            let parsed = parse_model_reply(&raw, None);
            assert_eq!(parsed.ai_quote_slot, None, "{raw}");
            assert_eq!(parsed.visible_text, normal, "{raw}");
            assert_eq!(sanitize_assistant_history_content(&raw), normal, "{raw}");
        }
        let parsed = parse_model_reply("那句不算\n[[RECALL:typo]]\n我是说明天见", Some(1));
        assert_eq!(parsed.ai_quote_slot, Some(1));
        assert_eq!(parsed.visible_text, "我是说明天见");
        assert!(parsed.recall.is_some());
    }

    #[test]
    fn image_budget_is_shared_across_all_turns() {
        let image = || ChatImageInput {
            mime_type: "image/png".into(),
            base64_data: "a".repeat(MAX_REQUEST_BASE64_BYTES / 2),
        };
        let turn = || ChatTurnInput {
            reply_quotes: None,
            reply_targets: None,
            role: "user".into(),
            content: String::new(),
            images: vec![image()],
        };
        let mut messages = [turn(), turn()];
        assert!(within_image_budget(&messages));
        messages[1].images[0].base64_data.push('a');
        assert!(!within_image_budget(&messages));
    }

    #[tokio::test]
    async fn cancelling_chat_closes_a_pending_provider_response() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/v1/chat/completions",
            listener.local_addr().unwrap()
        );
        let (received, request_seen) = tokio::sync::oneshot::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut content_length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(len) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = len.trim().parse().unwrap();
                }
            }
            reader.read_exact(&mut vec![0; content_length]).unwrap();
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 99\r\nContent-Type: application/json\r\n\r\n{").unwrap();
            received.send(()).unwrap();
            let mut byte = [0];
            match stream.read(&mut byte) {
                Ok(0) => {}
                Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => {}
                other => panic!("cancelled request retained its connection: {other:?}"),
            }
        });
        let id = request_tasks::start();
        let request = tokio::spawn(async move {
            let model = ChatModel {
                protocol: crate::api::provider_config::ApiProtocol::OpenAiCompatible,
                endpoint: &url,
                model: "fixture",
                secret: "",
                effort: ReasoningEffort::Off,
                local_time: None,
                reply_targets: None,
            };
            request_tasks::run(Some(id), model.complete("", &[], None)).await
        });
        tokio::time::timeout(Duration::from_secs(4), request_seen)
            .await
            .unwrap()
            .unwrap();
        request_tasks::cancel(id);
        assert!(tokio::time::timeout(Duration::from_secs(2), request)
            .await
            .unwrap()
            .unwrap()
            .is_none());
        tokio::task::spawn_blocking(move || server.join().unwrap())
            .await
            .unwrap();
    }

    #[test]
    fn strip_thinking_and_split_immersive_sentences_work_cleanly() {
        let raw = "<think>internal plan</think>晚风好温柔呀！你今天累不累？我去给你倒杯热茶...顺便看看 https://api.beichenapi.com/v1 哦。";
        let split = split_immersive_segments_internal(raw, false);
        assert_eq!(split.len(), 4);
        assert_eq!(split[0], "晚风好温柔呀！");
        assert_eq!(split[1], "你今天累不累？");
        assert_eq!(split[2], "我去给你倒杯热茶...");
        assert_eq!(split[3], "顺便看看 https://api.beichenapi.com/v1 哦。");

        let no_punct = split_immersive_segments_internal("我在呢！今天想聊什么？", true);
        assert_eq!(no_punct, vec!["我在呢", "今天想聊什么"]);
    }

    #[test]
    fn multimodal_payload_builders_encode_images_across_all_three_protocols() {
        let turn = sanitize_chat_turn(ChatTurnInput {
            reply_quotes: None,
            reply_targets: None,
            role: "user".to_string(),
            content: "图里写了什么？".to_string(),
            images: vec![ChatImageInput {
                mime_type: "IMAGE/PNG".to_string(),
                base64_data: "data:image/png;base64, iVBORw0KGgo= \n".to_string(),
            }],
        });
        assert_eq!(turn.images.len(), 1);
        assert_eq!(turn.images[0].mime_type, "image/png");
        assert_eq!(turn.images[0].base64_data, "iVBORw0KGgo=");

        let oai = build_openai_message(&turn, &turn.content);
        let oai_parts = oai["content"].as_array().expect("openai array content");
        assert_eq!(oai_parts.len(), 2);
        assert_eq!(oai_parts[0]["type"], "text");
        assert_eq!(oai_parts[0]["text"], "图里写了什么？");
        assert_eq!(oai_parts[1]["type"], "image_url");
        assert_eq!(
            oai_parts[1]["image_url"]["url"],
            "data:image/png;base64,iVBORw0KGgo="
        );

        let ant = build_anthropic_message(&turn, &turn.content);
        let ant_blocks = ant["content"].as_array().expect("anthropic array content");
        assert_eq!(ant_blocks.len(), 2);
        assert_eq!(ant_blocks[0]["type"], "image");
        assert_eq!(ant_blocks[0]["source"]["media_type"], "image/png");
        assert_eq!(ant_blocks[0]["source"]["data"], "iVBORw0KGgo=");
        assert_eq!(ant_blocks[1]["type"], "text");

        let gem = build_gemini_content(&turn, &turn.content);
        let gem_parts = gem["parts"].as_array().expect("gemini parts");
        assert_eq!(gem_parts.len(), 2);
        assert_eq!(gem_parts[0]["text"], "图里写了什么？");
        assert_eq!(gem_parts[1]["inline_data"]["mime_type"], "image/png");
        assert_eq!(gem_parts[1]["inline_data"]["data"], "iVBORw0KGgo=");

        // Image-only user turn (no caption) stays valid with single image part.
        let img_only = sanitize_chat_turn(ChatTurnInput {
            reply_quotes: None,
            reply_targets: None,
            role: "user".to_string(),
            content: String::new(),
            images: vec![ChatImageInput {
                mime_type: "image/jpg".to_string(),
                base64_data: "/9j/4AAQ".to_string(),
            }],
        });
        assert_eq!(img_only.images[0].mime_type, "image/jpeg");
        assert_eq!(
            build_openai_message(&img_only, &img_only.content)["content"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            build_gemini_content(&img_only, &img_only.content)["parts"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn silent_directive_extractor_parses_and_strips_react_status_web_search_image_and_gif_tags() {
        let parsed = extract_silent_directives(
            "等我一下呀，刚拍了一张给你看 [[REACT:🥰]] [[STATUS:翻相册挑自拍中…]] [[GEN_IMAGE:{\"prompt\":\"cozy bedroom selfie warm lamp light\",\"img2img\":false}]]",
        );
        assert_eq!(parsed.visible_text, "等我一下呀，刚拍了一张给你看");
        assert_eq!(parsed.reaction_emoji.as_deref(), Some("🥰"));
        assert!(parsed.web_search_query.is_none());
        let dir = parsed.image_gen_request.expect("image directive");
        assert_eq!(dir.prompt, "cozy bedroom selfie warm lamp light");
        assert!(!dir.is_gif);
        assert!(!dir.use_img2img);

        let parsed_gif = extract_silent_directives(
            "[[GEN_GIF:{\"prompt\":\"catgirl winking and waving\",\"img2img\":true}]]",
        );
        assert!(parsed_gif.visible_text.is_empty());
        assert!(parsed_gif.reaction_emoji.is_none());
        let g = parsed_gif.image_gen_request.expect("gif directive");
        assert!(g.is_gif);
        assert!(g.use_img2img);

        let parsed_search = extract_silent_directives("[[WEB_SEARCH:东京 今天天气 温度]]");
        assert!(parsed_search.visible_text.is_empty());
        assert_eq!(
            parsed_search.web_search_query.as_deref(),
            Some("东京 今天天气 温度")
        );
    }

    #[test]
    fn silent_directive_extractor_tolerates_single_brackets_malformed_json_and_never_leaks() {
        // Real-world regression: single-bracket STATUS + single-bracket GEN_IMAGE with missing comma in JSON.
        let drifted = "那我再发一次，你仔细点看\n[STATUS: 正在对镜拍一张]\n[GEN_IMAGE: {\"prompt\":\"A cute anime-style catgirl with long hair, soft pastel tones\"\"img2img\": false}]";
        let parsed = extract_silent_directives(drifted);
        assert_eq!(parsed.visible_text, "那我再发一次，你仔细点看");
        let dir = parsed.image_gen_request.expect("repaired image directive");
        assert_eq!(
            dir.prompt,
            "A cute anime-style catgirl with long hair, soft pastel tones"
        );
        assert!(!dir.is_gif);
        assert!(!dir.use_img2img);

        // Asymmetric brackets, full-width brackets/colons, case drift, trailing comma, nested brackets in prompt, backticks.
        let mixed = "给你看呀 `[react：❤️]` 【STATUS：翻相册挑自拍中】 [gen image: {\"prompt\":\"girl wearing [cozy] sweater\", \"img2img\": true,}]][微笑]";
        let parsed_mixed = extract_silent_directives(mixed);
        assert_eq!(parsed_mixed.visible_text, "给你看呀");
        assert_eq!(parsed_mixed.post_image_text, "[微笑]");
        assert_eq!(parsed_mixed.reaction_emoji.as_deref(), Some("❤️"));
        let mixed_dir = parsed_mixed
            .image_gen_request
            .expect("mixed image directive");
        assert_eq!(mixed_dir.prompt, "girl wearing [cozy] sweater");
        assert!(mixed_dir.use_img2img);

        // Post-image follow-up speech splits cleanly from pre-image teaser.
        let with_followup = "等我换身衣服对镜拍一张～\n[[STATUS: 正在对镜拍一张]]\n[[GEN_IMAGE:{\"prompt\":\"cozy mirror selfie\",\"img2img\":false}]]\n哎呀刚拍完感觉光线有点暗，将就看吧\n不许笑我哦";
        let parsed_followup = extract_silent_directives(with_followup);
        assert_eq!(parsed_followup.visible_text, "等我换身衣服对镜拍一张～");
        assert_eq!(
            parsed_followup.post_image_text,
            "哎呀刚拍完感觉光线有点暗，将就看吧\n不许笑我哦"
        );
        assert!(parsed_followup.image_gen_request.is_some());

        // Direct photo with only post-image follow-up.
        let post_only = "[[GEN_IMAGE:{\"prompt\":\"smiling close-up\",\"img2img\":false}]] 喏，刚拍的，满意了没？";
        let parsed_post_only = extract_silent_directives(post_only);
        assert!(parsed_post_only.visible_text.is_empty());
        assert_eq!(parsed_post_only.post_image_text, "喏，刚拍的，满意了没？");
        assert!(parsed_post_only.image_gen_request.is_some());

        // Unclosed / truncated directives must NEVER leak raw tags or JSON to visible text.
        let truncated =
            "马上拍给你看\n[STATUS: 正在对镜拍一张\n好的等我一下\n[[GEN_IMAGE: {\"prompt\":\"";
        let parsed_trunc = extract_silent_directives(truncated);
        assert_eq!(parsed_trunc.visible_text, "马上拍给你看\n好的等我一下");
        assert!(parsed_trunc.image_gen_request.is_none());
        assert!(!parsed_trunc.visible_text.contains("GEN_IMAGE"));
        assert!(!parsed_trunc.visible_text.contains("STATUS"));

        // Fake media placeholder lines echoed by the model are stripped completely.
        let fake_placeholder = "行吧，那我再发一张\n[用户发送了一张图片]";
        let parsed_fake = extract_silent_directives(fake_placeholder);
        assert_eq!(parsed_fake.visible_text, "行吧，那我再发一张");
        assert!(!parsed_fake.visible_text.contains("用户发送了一张图片"));
    }

    #[test]
    fn sanitize_chat_turn_purifies_assistant_history_without_touching_user_text() {
        let dirty_assistant = sanitize_chat_turn(ChatTurnInput {
            reply_quotes: None,
            reply_targets: None,
            role: "assistant".to_string(),
            content: "那我再发一次\n[STATUS: 正在对镜拍一张]\n[GEN_IMAGE: {\"prompt\":\"catgirl\"\"img2img\": false}]\n[用户发送了一张图片]".to_string(),
            images: Vec::new(),
        });
        assert_eq!(dirty_assistant.content, "那我再发一次");

        let user_turn = sanitize_chat_turn(ChatTurnInput {
            reply_quotes: None,
            reply_targets: None,
            role: "user".to_string(),
            content: "你怎么发了个[用户发送了一张图片]".to_string(),
            images: Vec::new(),
        });
        assert_eq!(user_turn.content, "你怎么发了个[用户发送了一张图片]");
    }

    #[test]
    fn proactive_search_and_query_cleaning_handle_crosscheck_and_followups() {
        let cur_year = current_date_ymd()[0..4].to_string();
        let py_turns = vec![ChatTurnInput {
            reply_quotes: None,
            reply_targets: None,
            role: "user".to_string(),
            content: "What is the latest stable Python version and when was it released? Cross-check and verify.".to_string(),
            images: Vec::new(),
        }];
        let py_q =
            maybe_proactive_realtime_search_query(&py_turns).expect("proactive python query");
        assert!(py_q.contains("Python"));
        assert!(py_q.contains(&cur_year));
        assert!(!py_q.to_ascii_lowercase().contains("cross-check"));
        assert!(!py_q.ends_with('.'));
        assert!(!py_q.ends_with("and"));

        let followup_turns = vec![
            ChatTurnInput {
                reply_quotes: None,
                reply_targets: None,
                role: "user".to_string(),
                content: "Rust 最新稳定版本是什么？".to_string(),
                images: Vec::new(),
            },
            ChatTurnInput {
                reply_quotes: None,
                reply_targets: None,
                role: "assistant".to_string(),
                content: "我不太确定".to_string(),
                images: Vec::new(),
            },
            ChatTurnInput {
                reply_quotes: None,
                reply_targets: None,
                role: "user".to_string(),
                content: "Search again and verify".to_string(),
                images: Vec::new(),
            },
        ];
        assert!(is_bare_followup_search_command("Search again and verify"));
        assert!(is_bare_followup_search_command("再去交叉验证核实一下"));
        let follow_q =
            maybe_proactive_realtime_search_query(&followup_turns).expect("followup query");
        assert!(follow_q.contains("Rust"));

        // Normal casual chat must NOT trigger proactive search.
        let casual = vec![ChatTurnInput {
            reply_quotes: None,
            reply_targets: None,
            role: "user".to_string(),
            content: "宝宝我下班好累呀，想抱抱你".to_string(),
            images: Vec::new(),
        }];
        assert!(maybe_proactive_realtime_search_query(&casual).is_none());

        // Stale prior-year confident answer on a realtime question triggers rescue.
        let stale_reply = format!(
            "The latest stable Python is 3.14.0, released in {}",
            cur_year.parse::<i32>().unwrap() - 1
        );
        assert!(maybe_rescue_ungrounded_realtime_reply(&py_turns, &stale_reply).is_some());
    }
}
