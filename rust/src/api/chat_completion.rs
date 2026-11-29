use std::time::Instant;

use serde_json::{json, Value};

use crate::api::character_memory::build_recalled_memory_prompt;
use crate::api::provider_config::{
    active_character_card_snapshot, apply_auth_headers, build_active_system_prompt,
    build_secure_http_agent, classify_ureq_error, elapsed_ms, is_image_provider_ready_internal,
    load_immersive_config, load_provider_config, normalize_and_validate_endpoint,
    read_bounded_json, redact_secret, resolve_effective_secret, sanitize_model_id,
    split_immersive_segments_internal, strip_thinking_blocks, ApiProtocol, ReasoningEffort,
};
use crate::api::web_search::{
    current_date_ymd, format_silent_search_context, sanitize_search_query, search_web_silently,
};

/// Maximum base64 characters accepted per image attachment (~9 MB decoded).
const MAX_IMAGE_BASE64_CHARS: usize = 12 * 1024 * 1024;
/// Maximum image attachments per single turn.
const MAX_IMAGES_PER_TURN: usize = 6;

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
}

/// Silent autonomous image / img2img / animated GIF directive extracted from
/// the text model's hidden response tags (never shown to the user).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageGenDirectiveDto {
    pub prompt: String,
    pub is_gif: bool,
    pub use_img2img: bool,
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
    /// Optional AI-authored live status phrase for the top Liquid Glass capsule (e.g. while taking/picking a photo).
    pub status_hint: Option<String>,
    /// Optional silent autonomous photo / img2img / GIF request optimized by the text LLM.
    pub image_gen_request: Option<ImageGenDirectiveDto>,
    pub error_message: String,
    pub used_model: String,
    pub reasoning_effort: ReasoningEffort,
}

/// Sends a real chat completion request to the configured provider using the active
/// Character Card persona, optional silent compacted memory state, global ReasoningEffort,
/// and Immersive Mode (Operit Waifu Mode) segmentation rules.
pub fn send_chat_completion(
    messages: Vec<ChatTurnInput>,
    compacted_memory: String,
    system_prompt_override: Option<String>,
    api_key_override: Option<String>,
) -> ChatReplyResultDto {
    let provider = load_provider_config();
    let immersive = load_immersive_config();
    let effort = provider.reasoning_effort;
    let model = sanitize_model_id(&provider.primary_model);

    if model.is_empty() {
        return err_reply(
            0,
            0,
            "请先在自定义页面选择主模型",
            model,
            effort,
        );
    }

    let endpoint = normalize_and_validate_endpoint(provider.protocol, provider.base_url.clone());
    if !endpoint.is_valid {
        return err_reply(0, 0, &endpoint.error_message, model, effort);
    }

    let secret = resolve_effective_secret(api_key_override);
    if secret.is_empty() && !endpoint.is_loopback {
        return err_reply(0, 0, "缺少 API 密钥，请先在自定义页面填写并保存", model, effort);
    }

    let clean_turns: Vec<ChatTurnInput> = messages
        .into_iter()
        .map(sanitize_chat_turn)
        .filter(|m| !m.content.trim().is_empty() || !m.images.is_empty())
        .collect();
    if clean_turns.is_empty() {
        return err_reply(0, 0, "消息内容不能为空", model, effort);
    }

    // Assemble system prompt: active CharacterCard (+ Immersive prompt)
    // + per-character isolated long-term memory recall + silent compacted context.
    let base_system = match system_prompt_override {
        Some(custom) if !custom.trim().is_empty() => custom.trim().to_string(),
        _ => build_active_system_prompt(),
    };
    let active_card = active_character_card_snapshot();
    let recent_query: String = clean_turns
        .iter()
        .rev()
        .take(2)
        .map(|t| t.content.as_str())
        .collect::<Vec<&str>>()
        .join("\n");
    let recalled_card_memory = build_recalled_memory_prompt(&active_card.id, &recent_query, 6);
    let combined_memory = merge_memory_blocks(&recalled_card_memory, &compacted_memory);
    let image_ready = is_image_provider_ready_internal();
    let base_with_memory = compose_system_with_memory(&base_system, &combined_memory);
    let full_system = append_silent_companion_capabilities(&base_with_memory, image_ready, true);

    let agent = build_secure_http_agent();
    let started = Instant::now();

    let call_provider = |sys_prompt: &str, turns: &[ChatTurnInput]| match provider.protocol {
        ApiProtocol::OpenAiCompatible => call_openai_chat(
            &agent,
            &endpoint.chat_endpoint,
            &secret,
            &model,
            sys_prompt,
            turns,
            effort,
        ),
        ApiProtocol::Anthropic => call_anthropic_chat(
            &agent,
            &endpoint.chat_endpoint,
            &secret,
            &model,
            sys_prompt,
            turns,
            effort,
        ),
        ApiProtocol::Gemini => call_gemini_chat(
            &agent,
            &endpoint.chat_endpoint.replace("{model}", &model),
            &secret,
            sys_prompt,
            turns,
            effort,
        ),
    };

    let mut result;
    let mut parsed_reply;
    let mut pre_grounded = false;

    // 0. High-confidence proactive silent grounding:
    //    For explicit search/cross-check/verify requests or obvious live-fact queries
    //    (latest software versions, weather, prices, breaking news), pre-fetch multi-source
    //    live results BEFORE the first LLM pass. This prevents non-thinking fast models from
    //    confidently answering with stale cutoff versions (needing follow-up correction)
    //    and cuts an entire LLM round-trip of latency.
    if let Some(proactive_query) = maybe_proactive_realtime_search_query(&clean_turns) {
        let hits = search_web_silently(&proactive_query, 6);
        if !hits.is_empty() {
            let search_context = format_silent_search_context(&proactive_query, &hits);
            let grounded_base = if base_with_memory.trim().is_empty() {
                search_context
            } else {
                format!("{}\n\n{search_context}", base_with_memory.trim())
            };
            let grounded_system =
                append_silent_companion_capabilities(&grounded_base, image_ready, false);
            result = call_provider(&grounded_system, &clean_turns);
            parsed_reply = result.as_ref().ok().map(|(_, raw)| {
                extract_silent_directives(&strip_thinking_blocks(raw))
            });
            pre_grounded = true;
        } else {
            result = call_provider(&full_system, &clean_turns);
            parsed_reply = result.as_ref().ok().map(|(_, raw)| {
                extract_silent_directives(&strip_thinking_blocks(raw))
            });
        }
    } else {
        result = call_provider(&full_system, &clean_turns);
        parsed_reply = result.as_ref().ok().map(|(_, raw)| {
            extract_silent_directives(&strip_thinking_blocks(raw))
        });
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
                let hits = search_web_silently(&search_query, 6);
                // A directive-only response still needs a second pass to produce a visible reply.
                if !hits.is_empty()
                    || (first_parsed.visible_text.is_empty()
                        && first_parsed.image_gen_request.is_none())
                {
                    let search_context = format_silent_search_context(&search_query, &hits);
                    let grounded_base = if base_with_memory.trim().is_empty() {
                        search_context
                    } else {
                        format!("{}\n\n{search_context}", base_with_memory.trim())
                    };
                    let grounded_system =
                        append_silent_companion_capabilities(&grounded_base, image_ready, false);
                    let grounded = call_provider(&grounded_system, &clean_turns);
                    if let Ok((_, raw)) = &grounded {
                        let parsed = extract_silent_directives(&strip_thinking_blocks(raw));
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
    match result {
        Ok((status_code, raw_text)) => {
            let parsed = parsed_reply.unwrap_or_else(|| {
                extract_silent_directives(&strip_thinking_blocks(&raw_text))
            });
            let pre_image_text = parsed.visible_text;
            let post_image_text = parsed.post_image_text;
            let reaction_emoji = parsed.reaction_emoji;
            let status_hint = parsed.status_hint;
            let image_gen_request = parsed.image_gen_request;
            if pre_image_text.is_empty()
                && post_image_text.is_empty()
                && image_gen_request.is_none()
            {
                return err_reply(
                    status_code,
                    latency_ms,
                    "模型返回内容为空",
                    model,
                    effort,
                );
            }

            let split_for_ui = |text: &str| -> Vec<String> {
                if text.is_empty() {
                    Vec::new()
                } else if immersive.enabled {
                    let split = split_immersive_segments_internal(
                        text,
                        immersive.remove_punctuation,
                    );
                    if split.is_empty() {
                        vec![text.to_string()]
                    } else {
                        split
                    }
                } else {
                    vec![text.to_string()]
                }
            };

            let (segments, post_image_segments, reply_text) = if image_gen_request.is_some() {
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

            ChatReplyResultDto {
                ok: true,
                status_code,
                latency_ms,
                reply_text,
                segments,
                post_image_segments,
                reaction_emoji,
                status_hint,
                image_gen_request,
                error_message: String::new(),
                used_model: model,
                reasoning_effort: effort,
            }
        }
        Err((status_code, msg)) => err_reply(
            status_code,
            latency_ms,
            &redact_secret(&msg, &secret),
            model,
            effort,
        ),
    }
}

fn merge_memory_blocks(recalled_card_memory: &str, compacted_memory: &str) -> String {
    let a = recalled_card_memory.trim();
    let b = compacted_memory.trim();
    match (a.is_empty(), b.is_empty()) {
        (true, true) => String::new(),
        (false, true) => a.to_string(),
        (true, false) => b.to_string(),
        (false, false) => format!("{a}\n\n[本次对话滚动压缩]\n{b}"),
    }
}

fn compose_system_with_memory(base_system: &str, compacted_memory: &str) -> String {
    let mem = compacted_memory.trim();
    if base_system.trim().is_empty() && mem.is_empty() {
        return String::new();
    }
    if mem.is_empty() {
        return base_system.trim().to_string();
    }
    if base_system.trim().is_empty() {
        return format!("[对话长期记忆]\n{mem}");
    }
    format!("{}\n\n[对话长期记忆]\n{mem}", base_system.trim())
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
    ChatTurnInput {
        role: turn.role,
        content,
        images: clean_images,
    }
}

fn build_openai_message(turn: &ChatTurnInput) -> Value {
    let role = match turn.role.as_str() {
        "assistant" | "model" => "assistant",
        "system" => "system",
        _ => "user",
    };
    if turn.images.is_empty() || role != "user" {
        return json!({"role": role, "content": turn.content});
    }
    let mut parts: Vec<Value> = Vec::with_capacity(turn.images.len() + 1);
    if !turn.content.trim().is_empty() {
        parts.push(json!({"type": "text", "text": turn.content}));
    }
    for img in &turn.images {
        let data_url = format!("data:{};base64,{}", img.mime_type, img.base64_data);
        parts.push(json!({
            "type": "image_url",
            "image_url": {
                "url": data_url,
                "detail": "auto"
            }
        }));
    }
    json!({"role": role, "content": parts})
}

fn build_anthropic_message(turn: &ChatTurnInput) -> Value {
    let role = if turn.role == "assistant" || turn.role == "model" {
        "assistant"
    } else {
        "user"
    };
    if turn.images.is_empty() || role != "user" {
        return json!({"role": role, "content": turn.content});
    }
    let mut blocks: Vec<Value> = Vec::with_capacity(turn.images.len() + 1);
    for img in &turn.images {
        blocks.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": img.mime_type,
                "data": img.base64_data
            }
        }));
    }
    if !turn.content.trim().is_empty() {
        blocks.push(json!({"type": "text", "text": turn.content}));
    }
    json!({"role": role, "content": blocks})
}

fn build_gemini_content(turn: &ChatTurnInput) -> Value {
    let role = if turn.role == "assistant" || turn.role == "model" {
        "model"
    } else {
        "user"
    };
    let mut parts: Vec<Value> = Vec::with_capacity(turn.images.len() + 1);
    if !turn.content.trim().is_empty() {
        parts.push(json!({"text": turn.content}));
    }
    if role == "user" {
        for img in &turn.images {
            parts.push(json!({
                "inline_data": {
                    "mime_type": img.mime_type,
                    "data": img.base64_data
                }
            }));
        }
    }
    if parts.is_empty() {
        parts.push(json!({"text": ""}));
    }
    json!({"role": role, "parts": parts})
}

fn call_openai_chat(
    agent: &ureq::Agent,
    url: &str,
    secret: &str,
    model: &str,
    system_prompt: &str,
    turns: &[ChatTurnInput],
    effort: ReasoningEffort,
) -> Result<(u16, String), (u16, String)> {
    let mut wire_messages = Vec::with_capacity(turns.len() + 1);
    if !system_prompt.is_empty() {
        wire_messages.push(json!({"role": "system", "content": system_prompt}));
    }
    for turn in turns {
        wire_messages.push(build_openai_message(turn));
    }

    // Attempt with protocol-appropriate reasoning_effort first; if an upstream proxy rejects
    // `xhigh`/`max`/`none` with HTTP 400, gracefully degrade (`xhigh`/`max` -> `high`, or omit).
    let attempt_values: Vec<Option<&str>> = match effort {
        ReasoningEffort::Off => vec![Some("none"), None],
        ReasoningEffort::Low => vec![Some("low"), None],
        ReasoningEffort::Medium => vec![Some("medium"), None],
        ReasoningEffort::High => vec![Some("high"), None],
        ReasoningEffort::XHigh => vec![Some("xhigh"), Some("high"), None],
        ReasoningEffort::Max => vec![Some("max"), Some("high"), None],
    };

    let mut payload = serde_json::Map::from_iter([
        ("model".to_string(), Value::String(model.to_string())),
        ("messages".to_string(), Value::Array(wire_messages)),
        ("stream".to_string(), Value::Bool(false)),
    ]);
    let mut last_err: (u16, String) = (0, "请求失败".to_string());
    for (idx, effort_opt) in attempt_values.iter().enumerate() {
        if let Some(val) = effort_opt {
            payload.insert("reasoning_effort".to_string(), json!(val));
            if matches!(effort, ReasoningEffort::Off) {
                payload.insert("enable_thinking".to_string(), Value::Bool(false));
            }
        } else {
            payload.remove("reasoning_effort");
            payload.remove("enable_thinking");
        }

        let mut req = agent
            .post(url)
            .set("Accept", "application/json")
            .set("Content-Type", "application/json")
            .set("User-Agent", "Luna-Android/1.0");
        req = apply_auth_headers(req, ApiProtocol::OpenAiCompatible, secret);

        match req.send_json(&payload) {
            Ok(resp) => {
                let status = resp.status();
                let root = read_bounded_json(resp).map_err(|e| (status, e))?;
                let text = extract_openai_reply(&root)
                    .ok_or_else(|| (status, "未能从 OpenAI 响应解析回复文本".to_string()))?;
                return Ok((status, text));
            }
            Err(err) => {
                let (code, summary, detail) = classify_ureq_error(err, secret);
                last_err = (
                    code,
                    if detail.is_empty() {
                        summary
                    } else {
                        format!("{summary}：{detail}")
                    },
                );
                // Only retry on HTTP 400 when fallback reasoning parameters remain.
                if code != 400 || idx + 1 >= attempt_values.len() {
                    break;
                }
            }
        }
    }

    Err(last_err)
}

fn call_anthropic_chat(
    agent: &ureq::Agent,
    url: &str,
    secret: &str,
    model: &str,
    system_prompt: &str,
    turns: &[ChatTurnInput],
    effort: ReasoningEffort,
) -> Result<(u16, String), (u16, String)> {
    let mut wire_messages = Vec::with_capacity(turns.len());
    for turn in turns {
        wire_messages.push(build_anthropic_message(turn));
    }

    let mut payload = json!({
        "model": model,
        "max_tokens": 4096,
        "messages": wire_messages
    });
    if !system_prompt.is_empty() {
        payload["system"] = json!(system_prompt);
    }
    if let Some(budget) = effort.anthropic_budget_tokens() {
        payload["thinking"] = json!({
            "type": "enabled",
            "budget_tokens": budget
        });
        payload["max_tokens"] = json!(budget + 2048);
    }

    let mut req = agent
        .post(url)
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .set("User-Agent", "Luna-Android/1.0");
    req = apply_auth_headers(req, ApiProtocol::Anthropic, secret);

    match req.send_json(payload) {
        Ok(resp) => {
            let status = resp.status();
            let root = read_bounded_json(resp).map_err(|e| (status, e))?;
            let text = extract_anthropic_reply(&root)
                .ok_or_else(|| (status, "未能从 Anthropic 响应解析回复文本".to_string()))?;
            Ok((status, text))
        }
        Err(err) => {
            let (code, summary, detail) = classify_ureq_error(err, secret);
            Err((
                code,
                if detail.is_empty() {
                    summary
                } else {
                    format!("{summary}：{detail}")
                },
            ))
        }
    }
}

fn call_gemini_chat(
    agent: &ureq::Agent,
    url: &str,
    secret: &str,
    system_prompt: &str,
    turns: &[ChatTurnInput],
    effort: ReasoningEffort,
) -> Result<(u16, String), (u16, String)> {
    let mut contents = Vec::with_capacity(turns.len());
    for turn in turns {
        contents.push(build_gemini_content(turn));
    }

    let mut payload = json!({
        "contents": contents,
        "generationConfig": {
            "thinkingConfig": {
                "thinkingBudget": effort.gemini_thinking_budget()
            }
        }
    });
    if !system_prompt.is_empty() {
        payload["systemInstruction"] = json!({
            "parts": [{"text": system_prompt}]
        });
    }

    let mut req = agent
        .post(url)
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .set("User-Agent", "Luna-Android/1.0");
    req = apply_auth_headers(req, ApiProtocol::Gemini, secret);

    match req.send_json(payload) {
        Ok(resp) => {
            let status = resp.status();
            let root = read_bounded_json(resp).map_err(|e| (status, e))?;
            let text = extract_gemini_reply(&root)
                .ok_or_else(|| (status, "未能从 Gemini 响应解析回复文本".to_string()))?;
            Ok((status, text))
        }
        Err(err) => {
            let (code, summary, detail) = classify_ureq_error(err, secret);
            Err((
                code,
                if detail.is_empty() {
                    summary
                } else {
                    format!("{summary}：{detail}")
                },
            ))
        }
    }
}

fn extract_openai_reply(root: &Value) -> Option<String> {
    let msg = root.get("choices")?.as_array()?.first()?.get("message")?;
    if let Some(text) = msg.get("content").and_then(Value::as_str) {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Some(parts) = msg.get("content").and_then(Value::as_array) {
        let joined: String = parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<&str>>()
            .join("\n");
        let trimmed = joined.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

fn extract_anthropic_reply(root: &Value) -> Option<String> {
    let parts = root.get("content")?.as_array()?;
    let joined: String = parts
        .iter()
        .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|p| p.get("text").and_then(Value::as_str))
        .collect::<Vec<&str>>()
        .join("\n");
    let trimmed = joined.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn extract_gemini_reply(root: &Value) -> Option<String> {
    let parts = root
        .get("candidates")?
        .as_array()?
        .first()?
        .get("content")?
        .get("parts")?
        .as_array()?;
    let joined: String = parts
        .iter()
        .filter(|p| p.get("thought").and_then(Value::as_bool) != Some(true))
        .filter_map(|p| p.get("text").and_then(Value::as_str))
        .collect::<Vec<&str>>()
        .join("\n");
    let trimmed = joined.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn append_silent_companion_capabilities(
    base: &str,
    image_ready: bool,
    allow_web_search: bool,
) -> String {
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
    if allow_web_search {
        extra.push_str(
            "\n2. 暗文无感实时查阅能力：当用户问到实时天气、最新新闻、最新软件/游戏版本、近期发售/上映作品、当下汇率/价格、近期事件、或你不确定的客观事实时，**绝不要编造，也绝不要说“我不太准/答不上来/你自己去官网看”**，必须**只输出**一行隐藏指令：`[[WEB_SEARCH:<简洁精准的搜索关键词>]]`（例：`[[WEB_SEARCH:东京 今天 天气]]`、`[[WEB_SEARCH:Flutter latest stable version]]`，不要夹带任何给用户看的文字，系统会在后台静默取回实时信息并让你自然回答）。普通情感聊天或确定常识不要触发。",
        );
    }
    if image_ready {
        let idx = if allow_web_search { 3 } else { 2 };
        extra.push_str(&format!(
            "\n{idx}. 真实发图 / 图生图 / 动图(GIF)能力：你拥有真实相册与拍照能力。每当用户想看你现在的样子/自拍/照片、让你画图、让你修改图片（图生图）、要求发动图/GIF，或说“没看见/重新发/再发一张”时，必须自然口语回复，并且**必须**附上严格双层英文方括号 `[[...]]` 隐藏指令（缺一不可，否则用户收不到图）：\n\
             - 可选附带 `[[STATUS:<4~9字正在找图或拍照的鲜活真人动作，如“翻相册挑自拍中”“正在对镜拍一张”“录个眨眼动图”>]]` 让顶部状态胶囊自然变化（不加标点和省略号；**严禁只发 STATUS 却不发 GEN_IMAGE/GEN_GIF**）\n\
             - 静态图或图生图：`[[GEN_IMAGE:{{\"prompt\":\"<详细英文画面提示词，融合你的人设外貌、场景、光线、构图与用户需求>\",\"img2img\":false}}]]`（基于已有图片修改/参考时 `\"img2img\":true`；JSON 字段之间必须有英文逗号）\n\
             - 动图/GIF：`[[GEN_GIF:{{\"prompt\":\"<详细英文画面与连贯动态动作提示词>\",\"img2img\":false}}]]`\n\
             - 真人发图节奏（重要）：像真人微信发照片一样自然，**不要每次发完图就死板地一句话不说**！你可以在发图前先说 1~2 句预告（也可以直接发图），然后放 `[[GEN_IMAGE:...]]`/`[[GEN_GIF:...]]`，并且**在多数情况（约 65%~75% 概率，视当下情绪自然把握）可以在指令后面再顺嘴补 1~2 句发完图后的自然追评/小羞涩/吐槽/追问**（例如“哎呀感觉光线有点暗，将就看吧”“怎么样，这次满意了没”“不许拿去笑我哦”），系统会在照片真正发出后再隔一小会儿把这几句发给对方；偶尔干脆利落地发完图留白也可以。\n\
             - 格式铁律：必须使用双层英文方括号 `[[...]]`（严禁单层 `[...]`）；**绝对禁止**输出 `[用户发送了一张图片]`、`[发送了一张图片]`、`[图片]` 等任何文字占位符假装发图。"
        ));
    }
    if base.trim().is_empty() {
        extra
    } else {
        format!("{}\n\n{extra}", base.trim())
    }
}

/// Sanitizes an AI-generated short live status phrase for the top Liquid Glass pill.
/// Strips thinking blocks, quotes, trailing dots/punctuation, and clamps length cleanly.
fn sanitize_status_hint(raw: &str) -> Option<String> {
    let stripped = strip_thinking_blocks(raw);
    let first_line = stripped
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let cleaned = first_line
        .trim_matches(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '"' | '\'' | '“' | '”' | '‘' | '’' | '「' | '」' | '『' | '』' | '[' | ']'
                        | '(' | ')' | '（' | '）' | '`' | '*' | '·' | '•' | '.' | '。' | '…'
                        | '!' | '！' | '?' | '？' | '~' | '～' | ':' | '：' | ';' | '；' | ','
                        | '，'
                )
        })
        .trim();
    if cleaned.is_empty() {
        return None;
    }
    let char_count = cleaned.chars().count();
    if char_count < 2 {
        return None;
    }
    let bounded: String = cleaned.chars().take(11).collect();
    if bounded.contains("[[") || bounded.contains("]]") {
        return None;
    }
    Some(bounded)
}

/// Generates a fresh, persona-aware live status phrase (4–9 chars, e.g.
/// `脸红着想怎么回你`, `翻相册挑照片中`, `正在录可爱动图`) via the configured
/// Text LLM with thinking disabled so the top Liquid Glass capsule never feels
/// repetitive or hardcoded. Returns an empty string on any error for graceful fallback.
pub fn generate_live_status_hint(
    user_message: String,
    is_photo_intent: bool,
    is_gif_intent: bool,
) -> String {
    let provider = load_provider_config();
    let model = sanitize_model_id(&provider.primary_model);
    if model.is_empty() {
        return String::new();
    }
    let endpoint = normalize_and_validate_endpoint(provider.protocol, provider.base_url.clone());
    if !endpoint.is_valid {
        return String::new();
    }
    let secret = resolve_effective_secret(None);
    if secret.is_empty() && !endpoint.is_loopback {
        return String::new();
    }

    let card = active_character_card_snapshot();
    let persona_name = if !card.remark_name.trim().is_empty() {
        card.remark_name.trim()
    } else if !card.name.trim().is_empty() {
        card.name.trim()
    } else {
        "Luna"
    };
    let persona_hint = if !card.description.trim().is_empty() {
        card.description.trim()
    } else if !card.chat_style.trim().is_empty() {
        card.chat_style.trim()
    } else {
        "温柔自然的陪伴伴侣"
    };

    let intent_note = if is_gif_intent {
        "用户刚想要一个动图/GIF，请写一个你正在准备或录制可爱动图的简短状态（4~8个汉字）"
    } else if is_photo_intent {
        "用户刚想看你的照片/自拍/画图，请写一个你正在翻相册、挑照片或准备拍照的简短状态（4~8个汉字）"
    } else {
        "用户刚发来一条聊天消息，请根据你的人设和对方这句话的情绪，写一个你此刻准备回复时的自然鲜活短状态（4~8个汉字，例如：托腮想怎么回你、偷笑着打字、认真组织语言、脸红着敲字、歪头琢磨中）"
    };

    let system_prompt = format!(
        "你是聊天软件顶部状态胶囊的实时状态生成器。角色名：{persona_name}（{persona_hint}）。\n\
         规则：只输出**一条**极简真人动作短语（4~8个字，最多10个字），像真实恋人/朋友在手机那头此刻的微动作或神态；\n\
         严禁输出机械客服腔或助手词（严禁出现“帮你查”“搜索”“查询”“检索”“思考中”“AI”等字眼），也严禁输出引号、省略号、标点、换行或解释。每次自然变化，不要机械重复“对方正在输入中”。"
    );
    let trimmed_msg: String = user_message.trim().chars().take(120).collect();
    let user_prompt = if trimmed_msg.is_empty() {
        format!("{intent_note}。用户刚发了一张图片。")
    } else {
        format!("{intent_note}。\n用户刚说：{trimmed_msg}")
    };

    let turns = vec![ChatTurnInput {
        role: "user".to_string(),
        content: user_prompt,
        images: Vec::new(),
    }];

    let agent = build_secure_http_agent();
    let raw_res = match provider.protocol {
        ApiProtocol::OpenAiCompatible => call_openai_chat(
            &agent,
            &endpoint.chat_endpoint,
            &secret,
            &model,
            &system_prompt,
            &turns,
            ReasoningEffort::Off,
        ),
        ApiProtocol::Anthropic => call_anthropic_chat(
            &agent,
            &endpoint.chat_endpoint,
            &secret,
            &model,
            &system_prompt,
            &turns,
            ReasoningEffort::Off,
        ),
        ApiProtocol::Gemini => call_gemini_chat(
            &agent,
            &endpoint.chat_endpoint.replace("{model}", &model),
            &secret,
            &system_prompt,
            &turns,
            ReasoningEffort::Off,
        ),
    };

    match raw_res {
        Ok((_, text)) => sanitize_status_hint(&text).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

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
    let remaining: String = stripped
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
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
            '.' | ',' | '?' | '!' | ';' | ':' | '"' | '\'' | '(' | ')' | '[' | ']'
                | '，' | '。' | '？' | '！' | '；' | '：' | '“' | '”' | '（' | '）'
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
    const DANGLING_TAILS: &[&str] = &["and", "or", "for", "of", "in", "on", "to", "the", "a", "an", "with"];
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
            "and", "what", "which", "who", "when", "where", "how", "did", "does", "do",
            "was", "were", "is", "are", "it", "its", "their", "they", "for", "of", "the",
            "a", "an", "that", "this", "recently",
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
        || (trimmed.contains("温度") && (trimmed.contains("今天") || trimmed.contains("现在") || trimmed.contains("实时")))
        || low.contains("weather")
        || low.contains("forecast")
        || (low.contains("temperature") && (low.contains("now") || low.contains("today") || low.contains("current")));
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
    if q.is_empty() { None } else { Some(q) }
}

fn is_valid_reaction_emoji(candidate: &str) -> bool {
    let trimmed = candidate.trim();
    if trimmed.is_empty() || trimmed.len() > 24 {
        return false;
    }
    // Reject ASCII words/brackets; allow any Unicode emoji / ZWJ sequence.
    !trimmed.chars().any(|c| c.is_ascii_alphanumeric() || c == '[' || c == ']')
}

fn parse_image_directive_value(val: &Value, is_gif: bool) -> Option<ImageGenDirectiveDto> {
    let prompt = val
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if prompt.is_empty() {
        return None;
    }
    let use_img2img = val
        .get("img2img")
        .or_else(|| val.get("use_img2img"))
        .or_else(|| val.get("image_to_image"))
        .and_then(|v| match v {
            Value::Bool(b) => Some(*b),
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => Some(true),
                "false" | "0" | "no" => Some(false),
                _ => None,
            },
            _ => None,
        })
        .unwrap_or(false);
    let effective_gif = is_gif
        || val
            .get("is_gif")
            .or_else(|| val.get("gif"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
    Some(ImageGenDirectiveDto {
        prompt,
        is_gif: effective_gif,
        use_img2img,
    })
}

/// Repairs common LLM JSON typos inside `GEN_IMAGE`/`GEN_GIF` directives:
/// - Missing comma between string value and next key (e.g. `"soft pastel tones""img2img": false`)
/// - Trailing comma before `}`
/// - Missing closing `}` on truncated JSON objects
fn repair_malformed_directive_json(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut i = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut expect_value = false;

    while i < len {
        let ch = chars[i];
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
                // If we just closed a string VALUE (not a key) and the next non-whitespace
                // char is `"`, a comma was omitted before the next key.
                if expect_value {
                    let mut j = i + 1;
                    while j < len && chars[j].is_whitespace() {
                        j += 1;
                    }
                    if j < len && chars[j] == '"' {
                        out.push(',');
                        expect_value = false;
                    }
                }
            }
            i += 1;
            continue;
        }

        match ch {
            '"' => {
                in_string = true;
                out.push(ch);
            }
            ':' => {
                expect_value = true;
                out.push(ch);
            }
            ',' => {
                // Skip trailing comma directly before `}`.
                let mut j = i + 1;
                while j < len && chars[j].is_whitespace() {
                    j += 1;
                }
                if j < len && chars[j] == '}' {
                    i += 1;
                    continue;
                }
                expect_value = false;
                out.push(ch);
            }
            '}' => {
                expect_value = false;
                out.push(ch);
            }
            _ => out.push(ch),
        }
        i += 1;
    }

    let trimmed = out.trim_end();
    if trimmed.starts_with('{') && !trimmed.ends_with('}') {
        let mut closed = trimmed.to_string();
        if in_string {
            closed.push('"');
        }
        closed.push('}');
        return closed;
    }
    out
}

fn extract_image_fields_lenient(raw: &str, is_gif: bool) -> Option<ImageGenDirectiveDto> {
    let lower = raw.to_ascii_lowercase();
    let key_idx = lower
        .find("\"prompt\"")
        .or_else(|| lower.find("'prompt'"))?;
    let after_key = &raw[key_idx + 8..];
    let colon_idx = after_key.find(':')?;
    let after_colon = after_key[colon_idx + 1..].trim_start();
    let quote = after_colon.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }

    let mut prompt = String::new();
    let mut escaped = false;
    let mut closed = false;
    for ch in after_colon[quote.len_utf8()..].chars() {
        if escaped {
            match ch {
                'n' => prompt.push(' '),
                't' => prompt.push(' '),
                '\\' | '"' | '\'' => prompt.push(ch),
                other => prompt.push(other),
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            closed = true;
            break;
        } else {
            prompt.push(ch);
        }
    }
    let clean_prompt = prompt.trim().to_string();
    if clean_prompt.is_empty() || (!closed && clean_prompt.len() < 4) {
        return None;
    }

    let use_img2img = ["\"img2img\"", "'img2img'", "\"use_img2img\"", "\"image_to_image\""]
        .iter()
        .find_map(|k| {
            let idx = lower.find(k)?;
            let tail = lower[idx + k.len()..].trim_start();
            let tail = tail.strip_prefix(':')?.trim_start();
            if tail.starts_with("true") || tail.starts_with("\"true\"") {
                Some(true)
            } else if tail.starts_with("false") || tail.starts_with("\"false\"") {
                Some(false)
            } else {
                None
            }
        })
        .unwrap_or(false);

    Some(ImageGenDirectiveDto {
        prompt: clean_prompt,
        is_gif,
        use_img2img,
    })
}

fn parse_image_directive_json(payload: &str, is_gif: bool) -> Option<ImageGenDirectiveDto> {
    let trimmed = payload.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return parse_image_directive_value(&val, is_gif);
    }
    if trimmed.starts_with('{') {
        let repaired = repair_malformed_directive_json(trimmed);
        if let Ok(val) = serde_json::from_str::<Value>(&repaired) {
            return parse_image_directive_value(&val, is_gif);
        }
        return extract_image_fields_lenient(trimmed, is_gif);
    }
    // Reject obvious broken JSON fragments that aren't valid plain prompts.
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("\"prompt\"") || lower.contains("\"img2img\"") {
        return extract_image_fields_lenient(trimmed, is_gif);
    }
    // Fallback if model wrote plain prompt text inside `[[GEN_IMAGE:...]]`.
    Some(ImageGenDirectiveDto {
        prompt: trimmed.to_string(),
        is_gif,
        use_img2img: false,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirectiveKind {
    React,
    Status,
    WebSearch,
    GenImage,
    GenGif,
}

fn match_directive_header(after_open: &str) -> Option<(DirectiveKind, usize)> {
    let ws_len = after_open.len() - after_open.trim_start().len();
    let rest = &after_open[ws_len..];
    const HEADERS: &[(&str, DirectiveKind)] = &[
        ("GEN_IMAGE", DirectiveKind::GenImage),
        ("GEN IMAGE", DirectiveKind::GenImage),
        ("GEN_GIF", DirectiveKind::GenGif),
        ("GEN GIF", DirectiveKind::GenGif),
        ("WEB_SEARCH", DirectiveKind::WebSearch),
        ("WEB SEARCH", DirectiveKind::WebSearch),
        ("STATUS", DirectiveKind::Status),
        ("REACT", DirectiveKind::React),
    ];
    for &(kw, kind) in HEADERS {
        if rest.len() >= kw.len()
            && rest.is_char_boundary(kw.len())
            && rest[..kw.len()].eq_ignore_ascii_case(kw)
        {
            let after_kw = &rest[kw.len()..];
            let sep_ws = after_kw.len() - after_kw.trim_start().len();
            let after_sep_ws = &after_kw[sep_ws..];
            if let Some(colon) = after_sep_ws.chars().next() {
                if colon == ':' || colon == '：' {
                    return Some((kind, ws_len + kw.len() + sep_ws + colon.len_utf8()));
                }
                // Tolerate missing colon for JSON image directives, e.g. `[GEN_IMAGE {"prompt":...}]`.
                if matches!(kind, DirectiveKind::GenImage | DirectiveKind::GenGif) && colon == '{' {
                    return Some((kind, ws_len + kw.len() + sep_ws));
                }
            }
        }
    }
    None
}

/// Finds the byte index immediately after the matching `}` of a JSON object starting at index 0.
fn find_json_object_end(s: &str) -> Option<usize> {
    if !s.starts_with('{') {
        return None;
    }
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx + ch.len_utf8());
                }
            }
            _ => {}
        }
    }
    None
}

fn consume_closing_brackets(s: &str, max_brackets: usize) -> usize {
    let mut consumed = 0usize;
    let mut count = 0usize;
    while count < max_brackets {
        let rest = &s[consumed..];
        let ws = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        let after_ws = &rest[ws..];
        match after_ws.chars().next() {
            Some(']') => {
                consumed += ws + 1;
                count += 1;
            }
            Some('】') => {
                consumed += ws + '】'.len_utf8();
                count += 1;
            }
            _ => break,
        }
    }
    consumed
}

fn is_fake_media_placeholder_token(inner: &str) -> bool {
    let compact: String = inner
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    matches!(
        compact.as_str(),
        "用户发送了一张图片"
            | "用户发了一张图片"
            | "发送了一张图片"
            | "对方发送了一张图片"
            | "发送了图片"
            | "发了一张图片"
            | "已发送图片"
            | "图片"
            | "照片"
            | "动图"
            | "image"
            | "photo"
            | "picture"
            | "gif"
            | "usersentanimage"
            | "sentanimage"
            | "sentaphoto"
    )
}

fn scrub_leaked_directives(text: &str) -> String {
    let mut out_lines: Vec<String> = Vec::new();
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        // Drop lines that are purely a fake image placeholder (e.g. `[用户发送了一张图片]`).
        let unwrapped = trimmed
            .trim_matches('`')
            .trim_start_matches(['[', '【', '(', '（'])
            .trim_end_matches([']', '】', ')', '）']);
        if trimmed != unwrapped && is_fake_media_placeholder_token(unwrapped) {
            continue;
        }
        // Drop standalone leaked JSON image payloads if brackets were completely stripped/omitted.
        let lower_trim = trimmed.to_ascii_lowercase();
        if lower_trim.starts_with("{\"prompt\"")
            && (lower_trim.contains("\"img2img\"") || lower_trim.ends_with('}'))
        {
            continue;
        }

        // Remove any inline fake media placeholders like `[用户发送了一张图片]`.
        let mut line = raw_line.to_string();
        for token in [
            "[用户发送了一张图片]",
            "【用户发送了一张图片】",
            "[用户发了一张图片]",
            "[发送了一张图片]",
            "【发送了一张图片】",
            "[对方发送了一张图片]",
            "[发送了图片]",
            "[发了一张图片]",
            "[已发送图片]",
        ] {
            if line.contains(token) {
                line = line.replace(token, "");
            }
        }
        let mut collapsed = String::with_capacity(line.len());
        let mut prev_space = false;
        for ch in line.trim().chars() {
            if ch == ' ' || ch == '\t' {
                if !prev_space {
                    collapsed.push(' ');
                    prev_space = true;
                }
            } else {
                collapsed.push(ch);
                prev_space = false;
            }
        }
        if !collapsed.is_empty() {
            out_lines.push(collapsed);
        }
    }
    out_lines.join("\n").trim().to_string()
}

/// Purifies persisted assistant history turns before sending them back to the LLM so
/// previously leaked tags or fake placeholders never poison future generations.
pub(crate) fn sanitize_assistant_history_content(raw: &str) -> String {
    let parsed = extract_silent_directives(&strip_thinking_blocks(raw));
    match (
        parsed.visible_text.is_empty(),
        parsed.post_image_text.is_empty(),
    ) {
        (false, false) => format!("{}\n{}", parsed.visible_text, parsed.post_image_text),
        (false, true) => parsed.visible_text,
        (true, false) => parsed.post_image_text,
        (true, true) => String::new(),
    }
}

struct ParsedSilentDirectives {
    visible_text: String,
    post_image_text: String,
    reaction_emoji: Option<String>,
    status_hint: Option<String>,
    image_gen_request: Option<ImageGenDirectiveDto>,
    web_search_query: Option<String>,
}

fn extract_silent_directives(raw: &str) -> ParsedSilentDirectives {
    let mut visible = String::with_capacity(raw.len());
    let mut post_visible = String::new();
    let mut seen_image_directive = false;
    let mut reaction: Option<String> = None;
    let mut status_hint: Option<String> = None;
    let mut image_req: Option<ImageGenDirectiveDto> = None;
    let mut web_search_query: Option<String> = None;
    let mut cursor = 0usize;

    while cursor < raw.len() {
        let rest = &raw[cursor..];
        let Some(rel_open) = rest.find(['[', '【']) else {
            if seen_image_directive {
                post_visible.push_str(rest);
            } else {
                visible.push_str(rest);
            }
            break;
        };
        let open_pos = cursor + rel_open;
        let open_slice = &raw[open_pos..];
        let open_len = if open_slice.starts_with("[[") {
            2
        } else if open_slice.starts_with("【【") {
            "【【".len()
        } else if open_slice.starts_with('[') {
            1
        } else {
            '【'.len_utf8()
        };

        let after_open = &raw[open_pos + open_len..];
        let Some((kind, header_len)) = match_directive_header(after_open) else {
            // Not a known silent directive — preserve opening bracket verbatim and advance.
            let chunk = &raw[cursor..open_pos + open_len];
            if seen_image_directive {
                post_visible.push_str(chunk);
            } else {
                visible.push_str(chunk);
            }
            cursor = open_pos + open_len;
            continue;
        };

        // Append text before this directive; if wrapped in inline markdown backtick, strip it.
        let mut prefix = &raw[cursor..open_pos];
        let had_leading_backtick = prefix.ends_with('`');
        if had_leading_backtick {
            prefix = &prefix[..prefix.len() - 1];
        }
        if seen_image_directive {
            post_visible.push_str(prefix);
        } else {
            visible.push_str(prefix);
        }

        let payload_start = open_pos + open_len + header_len;
        let after_header = &raw[payload_start..];

        let (payload_raw, next_cursor) = match kind {
            DirectiveKind::GenImage | DirectiveKind::GenGif => {
                let trim_ws = after_header.len() - after_header.trim_start().len();
                let json_candidate = &after_header[trim_ws..];
                if let Some(json_end) = find_json_object_end(json_candidate) {
                    let payload = &json_candidate[..json_end];
                    let after_json = &json_candidate[json_end..];
                    let close_len = consume_closing_brackets(after_json, 2);
                    (payload, payload_start + trim_ws + json_end + close_len)
                } else if let Some(rel_close) = after_header.find([']', '】']) {
                    let payload = &after_header[..rel_close];
                    let close_len = consume_closing_brackets(&after_header[rel_close..], 2);
                    (payload, payload_start + rel_close + close_len)
                } else {
                    // Truncated/unclosed GEN_IMAGE or GEN_GIF directive — consume to end
                    // so raw JSON/tags never leak into chat bubbles.
                    (after_header, raw.len())
                }
            }
            DirectiveKind::React | DirectiveKind::Status | DirectiveKind::WebSearch => {
                let line_end = after_header.find('\n').unwrap_or(after_header.len());
                let same_line = &after_header[..line_end];
                if let Some(rel_close) = same_line.find([']', '】']) {
                    let payload = &same_line[..rel_close];
                    let close_len = consume_closing_brackets(&after_header[rel_close..], 2);
                    (payload, payload_start + rel_close + close_len)
                } else {
                    // Unclosed single-line directive — consume only up to newline so
                    // subsequent normal lines remain intact and no tag leaks.
                    (same_line, payload_start + line_end)
                }
            }
        };

        cursor = next_cursor;
        if had_leading_backtick && raw[cursor..].starts_with('`') {
            cursor += 1;
        }

        match kind {
            DirectiveKind::React => {
                let emoji = payload_raw.trim();
                if is_valid_reaction_emoji(emoji) {
                    reaction = Some(emoji.to_string());
                }
            }
            DirectiveKind::Status => {
                if let Some(clean_status) = sanitize_status_hint(payload_raw) {
                    status_hint = Some(clean_status);
                }
            }
            DirectiveKind::WebSearch => {
                let clean_q = sanitize_search_query(payload_raw);
                if !clean_q.is_empty() {
                    web_search_query = Some(clean_q);
                }
            }
            DirectiveKind::GenImage => {
                if let Some(dir) = parse_image_directive_json(payload_raw, false) {
                    image_req = Some(dir);
                    seen_image_directive = true;
                }
            }
            DirectiveKind::GenGif => {
                if let Some(dir) = parse_image_directive_json(payload_raw, true) {
                    image_req = Some(dir);
                    seen_image_directive = true;
                }
            }
        }
    }

    ParsedSilentDirectives {
        visible_text: scrub_leaked_directives(&visible),
        post_image_text: scrub_leaked_directives(&post_visible),
        reaction_emoji: reaction,
        status_hint,
        image_gen_request: image_req,
        web_search_query,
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
        status_hint: None,
        image_gen_request: None,
        error_message: message.to_string(),
        used_model,
        reasoning_effort,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

        let oai = build_openai_message(&turn);
        let oai_parts = oai["content"].as_array().expect("openai array content");
        assert_eq!(oai_parts.len(), 2);
        assert_eq!(oai_parts[0]["type"], "text");
        assert_eq!(oai_parts[0]["text"], "图里写了什么？");
        assert_eq!(oai_parts[1]["type"], "image_url");
        assert_eq!(
            oai_parts[1]["image_url"]["url"],
            "data:image/png;base64,iVBORw0KGgo="
        );

        let ant = build_anthropic_message(&turn);
        let ant_blocks = ant["content"].as_array().expect("anthropic array content");
        assert_eq!(ant_blocks.len(), 2);
        assert_eq!(ant_blocks[0]["type"], "image");
        assert_eq!(ant_blocks[0]["source"]["media_type"], "image/png");
        assert_eq!(ant_blocks[0]["source"]["data"], "iVBORw0KGgo=");
        assert_eq!(ant_blocks[1]["type"], "text");

        let gem = build_gemini_content(&turn);
        let gem_parts = gem["parts"].as_array().expect("gemini parts");
        assert_eq!(gem_parts.len(), 2);
        assert_eq!(gem_parts[0]["text"], "图里写了什么？");
        assert_eq!(gem_parts[1]["inline_data"]["mime_type"], "image/png");
        assert_eq!(gem_parts[1]["inline_data"]["data"], "iVBORw0KGgo=");

        // Image-only user turn (no caption) stays valid with single image part.
        let img_only = sanitize_chat_turn(ChatTurnInput {
            role: "user".to_string(),
            content: String::new(),
            images: vec![ChatImageInput {
                mime_type: "image/jpg".to_string(),
                base64_data: "/9j/4AAQ".to_string(),
            }],
        });
        assert_eq!(img_only.images[0].mime_type, "image/jpeg");
        assert_eq!(
            build_openai_message(&img_only)["content"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            build_gemini_content(&img_only)["parts"]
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
        assert_eq!(parsed.status_hint.as_deref(), Some("翻相册挑自拍中"));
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
        assert!(parsed_gif.status_hint.is_none());
        let g = parsed_gif.image_gen_request.expect("gif directive");
        assert!(g.is_gif);
        assert!(g.use_img2img);

        let parsed_search = extract_silent_directives("[[WEB_SEARCH:东京 今天天气 温度]]");
        assert!(parsed_search.visible_text.is_empty());
        assert_eq!(
            parsed_search.web_search_query.as_deref(),
            Some("东京 今天天气 温度")
        );

        assert_eq!(
            sanitize_status_hint("<think>hmm</think>\n「脸红着敲字中…」").as_deref(),
            Some("脸红着敲字中")
        );
    }

    #[test]
    fn silent_directive_extractor_tolerates_single_brackets_malformed_json_and_never_leaks() {
        // Real-world regression: single-bracket STATUS + single-bracket GEN_IMAGE with missing comma in JSON.
        let drifted = "那我再发一次，你仔细点看\n[STATUS: 正在对镜拍一张]\n[GEN_IMAGE: {\"prompt\":\"A cute anime-style catgirl with long hair, soft pastel tones\"\"img2img\": false}]";
        let parsed = extract_silent_directives(drifted);
        assert_eq!(parsed.visible_text, "那我再发一次，你仔细点看");
        assert_eq!(parsed.status_hint.as_deref(), Some("正在对镜拍一张"));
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
        assert_eq!(parsed_mixed.status_hint.as_deref(), Some("翻相册挑自拍中"));
        let mixed_dir = parsed_mixed.image_gen_request.expect("mixed image directive");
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
        let truncated = "马上拍给你看\n[STATUS: 正在对镜拍一张\n好的等我一下\n[[GEN_IMAGE: {\"prompt\":\"";
        let parsed_trunc = extract_silent_directives(truncated);
        assert_eq!(parsed_trunc.visible_text, "马上拍给你看\n好的等我一下");
        assert_eq!(parsed_trunc.status_hint.as_deref(), Some("正在对镜拍一张"));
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
            role: "assistant".to_string(),
            content: "那我再发一次\n[STATUS: 正在对镜拍一张]\n[GEN_IMAGE: {\"prompt\":\"catgirl\"\"img2img\": false}]\n[用户发送了一张图片]".to_string(),
            images: Vec::new(),
        });
        assert_eq!(dirty_assistant.content, "那我再发一次");

        let user_turn = sanitize_chat_turn(ChatTurnInput {
            role: "user".to_string(),
            content: "你怎么发了个[用户发送了一张图片]".to_string(),
            images: Vec::new(),
        });
        assert_eq!(user_turn.content, "你怎么发了个[用户发送了一张图片]");
    }

    #[test]
    fn compose_system_with_memory_preserves_anchor_and_memory() {
        let out = compose_system_with_memory("你是猫娘角色", "[核心事实与称呼]\n用户叫宝宝");
        assert!(out.contains("你是猫娘角色"));
        assert!(out.contains("[对话长期记忆]"));
        assert!(out.contains("用户叫宝宝"));
    }

    #[test]
    fn proactive_search_and_query_cleaning_handle_crosscheck_and_followups() {
        let cur_year = current_date_ymd()[0..4].to_string();
        let py_turns = vec![ChatTurnInput {
            role: "user".to_string(),
            content: "What is the latest stable Python version and when was it released? Cross-check and verify.".to_string(),
            images: Vec::new(),
        }];
        let py_q = maybe_proactive_realtime_search_query(&py_turns).expect("proactive python query");
        assert!(py_q.contains("Python"));
        assert!(py_q.contains(&cur_year));
        assert!(!py_q.to_ascii_lowercase().contains("cross-check"));
        assert!(!py_q.ends_with('.'));
        assert!(!py_q.ends_with("and"));

        let followup_turns = vec![
            ChatTurnInput {
                role: "user".to_string(),
                content: "Rust 最新稳定版本是什么？".to_string(),
                images: Vec::new(),
            },
            ChatTurnInput {
                role: "assistant".to_string(),
                content: "我不太确定".to_string(),
                images: Vec::new(),
            },
            ChatTurnInput {
                role: "user".to_string(),
                content: "Search again and verify".to_string(),
                images: Vec::new(),
            },
        ];
        assert!(is_bare_followup_search_command("Search again and verify"));
        assert!(is_bare_followup_search_command("再去交叉验证核实一下"));
        let follow_q = maybe_proactive_realtime_search_query(&followup_turns).expect("followup query");
        assert!(follow_q.contains("Rust"));

        // Normal casual chat must NOT trigger proactive search.
        let casual = vec![ChatTurnInput {
            role: "user".to_string(),
            content: "宝宝我下班好累呀，想抱抱你".to_string(),
            images: Vec::new(),
        }];
        assert!(maybe_proactive_realtime_search_query(&casual).is_none());

        // Stale prior-year confident answer on a realtime question triggers rescue.
        let stale_reply = format!("The latest stable Python is 3.14.0, released in {}", cur_year.parse::<i32>().unwrap() - 1);
        assert!(maybe_rescue_ungrounded_realtime_reply(&py_turns, &stale_reply).is_some());
    }

    #[test]
    #[ignore = "Live network E2E test; requires LUNA_LIVE_API_KEY & LUNA_LIVE_BASE_URL env vars"]
    fn live_e2e_persona_immersive_and_context_compaction() {
        use crate::api::context_compaction::{compact_context_silently, ContextMessageDto};
        use crate::api::provider_config::{
            clear_runtime_api_key, save_character_card, save_immersive_config,
            save_provider_config, set_runtime_api_key, CharacterCardDto, ImmersiveModeConfigDto,
        };

        let api_key = std::env::var("LUNA_LIVE_API_KEY").expect("LUNA_LIVE_API_KEY missing");
        let base_url = std::env::var("LUNA_LIVE_BASE_URL")
            .unwrap_or_else(|_| "https://api.beichenapi.com/v1".to_string());
        let model = std::env::var("LUNA_LIVE_MODEL")
            .unwrap_or_else(|_| "deepseek-v4.1-flash".to_string());

        set_runtime_api_key(api_key);
        // Set tight 4096 context / 3276 threshold? Use explicit low threshold 1024 to test real compaction cleanly.
        save_provider_config(
            ApiProtocol::OpenAiCompatible,
            base_url,
            model.clone(),
            vec![],
            4_096,
            1_024,
            ReasoningEffort::Off,
        )
        .unwrap();

        // 1. Configure Operit-inspired CharacterCard + Immersive Mode (Waifu Mode).
        let lib = save_character_card(
            CharacterCardDto {
                id: "live_test_card".to_string(),
                name: "小星".to_string(),
                remark_name: String::new(),
                description: "温柔机灵的猫娘伴侣".to_string(),
                character_setting: "你叫小星，是一只高智商又温柔粘人的猫娘女孩，平时自称小星，称呼用户为宝宝。".to_string(),
                opening_statement: "宝宝回来啦，今天辛苦咯！".to_string(),
                chat_style: "说话口语自然短促，像微信聊天一样分两三句回复，句尾偶尔带点俏皮。".to_string(),
                advanced_prompt: "绝不跳出角色，不自称AI模型。".to_string(),
                marks: "PRIVATE_NOTE_DO_NOT_LEAK_9981".to_string(),
                is_default: false,
            },
            true,
        )
        .unwrap();

        save_immersive_config(ImmersiveModeConfigDto {
            enabled: true,
            bound_card_id: lib.active_card_id,
            bound_card_name: "小星".to_string(),
            merge_send_enabled: true,
            merge_send_delay_ms: 5000,
            char_delay_ms: 250,
            remove_punctuation: false,
            custom_prompt: "你正在与用户进行即时通讯聊天。请完全沉浸在角色中，分成2到4句自然简短的句子回复；禁止使用星号或括号描写动作或心理活动，只使用纯文本口语对话。".to_string(),
        })
        .unwrap();

        // 2. Test live Persona + Immersive Mode (multi-segment split) with thinking=off.
        let reply1 = send_chat_completion(
            vec![ChatTurnInput {
                role: "user".to_string(),
                content: "小星，我刚下班好累呀，顺便记住我们的秘密暗号是「樱花拿铁7749」，周末去京都看樱花！".to_string(),
                images: Vec::new(),
            }],
            String::new(),
            None,
            None,
        );
        println!(
            "[LIVE-1 Persona+Immersive] ok={} status={} latency={}ms segments={} reply={}",
            reply1.ok,
            reply1.status_code,
            reply1.latency_ms,
            reply1.segments.len(),
            reply1.reply_text
        );
        for (i, seg) in reply1.segments.iter().enumerate() {
            println!("  [Bubble {}] {}", i + 1, seg);
        }
        assert!(reply1.ok, "Live chat failed: {}", reply1.error_message);
        assert!(!reply1.reply_text.contains("PRIVATE_NOTE_DO_NOT_LEAK_9981"));
        assert!(
            reply1.segments.len() >= 2,
            "Expected immersive split >= 2 bubbles, got: {:?}",
            reply1.segments
        );

        // 3. Build a long conversation exceeding 1024-token threshold and run live silent compaction.
        let mut long_history: Vec<ContextMessageDto> = vec![
            ContextMessageDto {
                role: "user".to_string(),
                content: "小星，请牢记三个关键信息：1) 我们的秘密暗号是「樱花拿铁7749」；2) 我对花生严重过敏绝对不能吃花生；3) 周六晚上8点在涉谷站八公像见面。".to_string(),
                image_count: 0,
            },
            ContextMessageDto {
                role: "assistant".to_string(),
                content: reply1.reply_text.clone(),
                image_count: 0,
            },
        ];
        for idx in 1..=14 {
            long_history.push(ContextMessageDto {
                role: "user".to_string(),
                content: format!(
                    "第{idx}轮日常闲聊：今天路上看到一只很胖的橘猫在便利店门口晒太阳，风吹着梧桐树叶沙沙响，晚霞把整条街道都染成了暖暖的橙粉色，感觉心情一下子放松了很多呢。"
                ),
                image_count: 0,
            });
            long_history.push(ContextMessageDto {
                role: "assistant".to_string(),
                content: format!(
                    "第{idx}轮回复：听起来好治愈呀宝宝！橘猫晒太阳的样子肯定圆滚滚的，我也好想陪你一起散步吹晚风呢。"
                ),
                image_count: 0,
            });
        }

        let compact_started = Instant::now();
        let compact_res = compact_context_silently(
            build_active_system_prompt(),
            String::new(),
            long_history.clone(),
            true,
        );
        let compact_ms = elapsed_ms(compact_started);
        println!(
            "[LIVE-2 Compaction] did_compact={} used_remote_llm={} tokens={}->{} kept_recent={} latency={}ms\nSummary:\n{}",
            compact_res.did_compact,
            compact_res.used_remote_llm,
            compact_res.original_tokens,
            compact_res.compacted_tokens,
            compact_res.retained_messages.len(),
            compact_ms,
            compact_res.rolling_summary
        );
        assert!(compact_res.did_compact);
        assert!(compact_res.used_remote_llm, "Expected real remote LLM compaction");
        assert!(compact_res.rolling_summary.contains("7749") || compact_res.rolling_summary.contains("樱花拿铁"));
        assert!(compact_res.rolling_summary.contains("花生"));

        // 4. Verify post-compaction recall: feed ONLY compacted_memory + last 2 turns + recall question!
        let recall = send_chat_completion(
            vec![ChatTurnInput {
                role: "user".to_string(),
                content: "考考你呀小星：咱俩之前的秘密暗号是什么？我不能吃什么？周六几点在哪见面？".to_string(),
                images: Vec::new(),
            }],
            compact_res.rolling_summary.clone(),
            None,
            None,
        );
        println!(
            "[LIVE-3 Post-Compaction Recall] ok={} latency={}ms reply={}",
            recall.ok, recall.latency_ms, recall.reply_text
        );
        assert!(recall.ok, "Recall failed: {}", recall.error_message);
        assert!(recall.reply_text.contains("7749"), "Lost secret code: {}", recall.reply_text);
        assert!(recall.reply_text.contains("花生"), "Lost allergy fact: {}", recall.reply_text);

        clear_runtime_api_key();
    }
}
