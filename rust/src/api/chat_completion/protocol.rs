use std::{
    error::Error,
    io::ErrorKind,
    time::{Duration, SystemTime},
};

use reqwest::{header::HeaderValue, Client};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::{
    ai_reply_quote::ReplyTargets,
    directives::{history_time_note, local_time_note, CHAT_SEPARATOR_GAP},
    openai_stream::{OpenAiStream, StreamError},
    reply_quote, ChatTurnInput,
};
use crate::api::provider_config::{
    is_html_content_type, upstream_status_message, ApiProtocol, ReasoningEffort,
    MAX_ERROR_RESPONSE_BYTES, MAX_RESPONSE_BYTES,
};
use crate::chat_time::{parse_message_time, MessageGap};
use crate::provider_endpoint::dns_error_message;

mod capabilities;
use capabilities::{Feature, Rejection};
use ring::digest::{digest, SHA256};

pub(super) type Reply = Result<(u16, String), (u16, String)>;
pub(super) type DetailedReply = Result<(u16, String, Option<PromptUsage>), (u16, String)>;
type Attempt = Result<(u16, String, Option<PromptUsage>), AttemptError>;

#[flutter_rust_bridge::frb(ignore)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct PromptUsage {
    pub cached_tokens: u64,
    pub input_tokens: u64,
}

impl PromptUsage {
    pub(super) fn from_openai_fields(input: Option<u64>, cached: Option<u64>) -> Option<Self> {
        let input = input.filter(|&count| count > 0)?;
        let cached = cached?;
        Some(Self {
            cached_tokens: cached,
            input_tokens: input,
        })
    }
}

pub(super) fn stable_cache_key(scope: &str) -> String {
    let hash = digest(&SHA256, scope.as_bytes());
    let mut key = String::from("luna-");
    for byte in &hash.as_ref()[..12] {
        use std::fmt::Write;
        let _ = write!(key, "{byte:02x}");
    }
    key
}

const MAX_RETRIES: usize = 2;
const MAX_RETRY_WAIT: Duration = Duration::from_secs(2);
const ANTHROPIC_CHAT_TOKENS: u32 = 4096;

enum AttemptError {
    Final((u16, String)),
    Retry((u16, String), Option<Duration>),
    Rejected((u16, String), Rejection),
}

impl From<(u16, String)> for AttemptError {
    fn from(error: (u16, String)) -> Self {
        Self::Final(error)
    }
}

#[derive(Clone, Copy)]
pub(super) struct ChatModel<'a> {
    pub protocol: ApiProtocol,
    pub endpoint: &'a str,
    pub model: &'a str,
    pub secret: &'a str,
    pub effort: ReasoningEffort,
    pub local_time: Option<&'a str>,
    pub reply_targets: Option<&'a ReplyTargets<'a>>,
    pub prompt_cache_key: Option<&'a str>,
}

impl ChatModel<'_> {
    #[cfg(test)]
    pub async fn complete(
        &self,
        system: &str,
        turns: &[ChatTurnInput],
        context: Option<&str>,
    ) -> Reply {
        self.complete_with_usage(system, turns, context)
            .await
            .map(|(code, text, _)| (code, text))
    }

    pub(super) async fn complete_with_usage(
        &self,
        system: &str,
        turns: &[ChatTurnInput],
        context: Option<&str>,
    ) -> DetailedReply {
        let has_stickers = turns.iter().flat_map(|turn| &turn.images)
            .any(|image| image.is_sticker == Some(true));
        if !has_stickers || self.accepts_vision() {
            let wire = build_provider_turns(self.protocol, turns, self.local_time, context);
            let result = self.send_turns(system, wire, None).await;
            if !has_stickers || !result.as_ref().is_err_and(|(status, error)| self.record_vision_error(*status, error)) {
                return result;
            }
        }
        let text_turns: Vec<_> = turns.iter().cloned().map(|mut turn| {
            turn.images.retain(|image| image.is_sticker != Some(true));
            turn
        }).collect();
        let wire = build_provider_turns(self.protocol, &text_turns, self.local_time, context);
        self.send_turns(system, wire, None).await
    }

    pub(super) async fn complete_followup_with_usage(
        &self,
        system: &str,
        turns: &[ChatTurnInput],
        tail: &str,
    ) -> DetailedReply {
        let wire = build_provider_turns(self.protocol, turns, None, None);
        self.send_turns(system, wire, Some(tail)).await
    }

    async fn send_turns(&self, system: &str, mut wire: Vec<Value>, tail: Option<&str>) -> DetailedReply {
        match self.protocol {
            ApiProtocol::Anthropic => self.anthropic(system, wire, tail).await,
            ApiProtocol::OpenAiCompatible => {
                if let Some(tail) = tail { append_followup_tail(self.protocol, &mut wire, tail); }
                self.openai(system, wire).await
            }
            ApiProtocol::Gemini => {
                if let Some(tail) = tail { append_followup_tail(self.protocol, &mut wire, tail); }
                self.gemini(system, wire).await
            }
        }
    }

    pub(super) async fn complete_json(
        &self,
        system: &str,
        input: &str,
        max_tokens: u32,
    ) -> Result<String, String> {
        let mut payload = self.json_payload(system, input, max_tokens);
        if self.protocol == ApiProtocol::Gemini {
            payload["generationConfig"]["temperature"] = json!(0.1);
        } else {
            payload["temperature"] = json!(0.1);
        }
        let reply = self.send(payload).await;
        reply.map(|(_, reply, _)| reply).map_err(|(status, error)| {
            if status == 0 {
                "记忆整理网络请求失败".to_owned()
            } else if status == 200 {
                format!("记忆整理响应无效：{error}")
            } else {
                format!("记忆整理请求失败（HTTP {status}）")
            }
        })
    }

    /// Best-effort formatting uses one HTTP attempt under the caller's deadline.
    pub(super) async fn complete_json_once(
        &self,
        system: &str,
        input: &str,
        max_tokens: u32,
    ) -> Option<String> {
        let model = ChatModel {
            effort: ReasoningEffort::Off,
            prompt_cache_key: None,
            ..*self
        };
        let mut payload = model.json_payload(system, input, max_tokens);
        if model.protocol == ApiProtocol::Gemini {
            payload["generationConfig"]["thinkingConfig"] = json!({"thinkingBudget": 0});
        }
        let key = capabilities::key(model.protocol, model.endpoint, model.model);
        let known = capabilities::known(key);
        model.apply_capabilities(&mut payload, &known);
        match model.post(&payload, false, false).await {
            Ok((_, content, _)) => Some(content),
            Err(AttemptError::Rejected(_, rejection)) => {
                capabilities::record(key, rejection);
                None
            }
            Err(_) => None,
        }
    }

    pub(super) async fn complete_group_director(&self, system: &str, input: &str) -> Option<String> {
        debug_assert_eq!(self.effort, ReasoningEffort::Off);
        self.complete_json_once(system, input, 384).await
    }

    pub(super) async fn complete_group_chat(
        &self,
        system: &str,
        turns: &[ChatTurnInput],
        context: &str,
    ) -> DetailedReply {
        let has_images = turns.iter().any(|turn| !turn.images.is_empty());
        if !has_images || self.accepts_vision() {
            let result = self.send_group_chat(system, turns, context).await;
            if !has_images
                || !result.as_ref().is_err_and(|(status, error)| self.record_vision_error(*status, error))
            {
                return result;
            }
        }
        // The group history already carries the caption or media marker.
        let mut text = turns.to_vec();
        for turn in &mut text {
            turn.images.clear();
        }
        self.send_group_chat(system, &text, context).await
    }

    async fn send_group_chat(
        &self,
        system: &str,
        turns: &[ChatTurnInput],
        context: &str,
    ) -> DetailedReply {
        const OUTPUT_TOKENS: u32 = 384;
        let reasoning_allowance = match self.effort {
            ReasoningEffort::Off => 0,
            ReasoningEffort::Low => 1_024,
            ReasoningEffort::Medium => 2_048,
            _ => 4_096,
        };
        let wire = build_provider_turns(self.protocol, turns, None, Some(context));
        let payload = match self.protocol {
            ApiProtocol::OpenAiCompatible => json!({
                "model": self.model,
                "messages": openai_messages(system, wire),
                "stream": false,
                "max_tokens": OUTPUT_TOKENS + reasoning_allowance,
            }),
            ApiProtocol::Anthropic => {
                let budget = self.effort.anthropic_budget_tokens();
                let mut body = anthropic_payload(self.model, system, wire, OUTPUT_TOKENS + budget.unwrap_or_default());
                if let Some(budget) = budget {
                    body["thinking"] = json!({"type":"enabled","budget_tokens":budget});
                }
                body
            }
            ApiProtocol::Gemini => {
                let mut body = gemini_payload(system, wire);
                let budget = self.effort.gemini_thinking_budget();
                body["generationConfig"] = json!({
                    "maxOutputTokens": OUTPUT_TOKENS + budget as u32,
                    "thinkingConfig": {"thinkingBudget": budget},
                });
                body
            }
        };
        self.send(payload).await
    }

    pub(super) fn accepts_vision(&self) -> bool {
        let key = capabilities::key(self.protocol, self.endpoint, self.model);
        !capabilities::known(key).contains(&Rejection::Field(Feature::Vision))
    }

    fn record_vision_error(&self, status: u16, detail: &str) -> bool {
        let detail = detail.to_lowercase();
        let unsupported = matches!(status, 400 | 415 | 422)
            && ["not support", "unsupported", "text-only", "text only", "only supports text", "不支持"]
                .iter().any(|value| detail.contains(value))
            && ["image", "vision", "multimodal", "图片", "图像", "视觉"]
                .iter().any(|value| detail.contains(value));
        if unsupported {
            let key = capabilities::key(self.protocol, self.endpoint, self.model);
            capabilities::record(key, Rejection::Field(Feature::Vision));
        }
        unsupported
    }

    pub(super) async fn label_sticker(
        &self,
        system: &str,
        turn: &ChatTurnInput,
    ) -> Result<String, (u16, String)> {
        let limit = 420;
        let mut payload = match self.protocol {
            ApiProtocol::OpenAiCompatible => json!({
                "model": self.model,
                "messages": openai_messages(system, vec![build_openai_message(turn, &turn.content)]),
                "stream": false,
                "max_tokens": limit,
            }),
            ApiProtocol::Anthropic => anthropic_payload(
                self.model, system, vec![build_anthropic_message(turn, &turn.content)], limit,
            ),
            ApiProtocol::Gemini => {
                let mut payload = gemini_payload(system, vec![build_gemini_content(turn, &turn.content)]);
                payload["generationConfig"] = json!({"maxOutputTokens": limit});
                payload
            }
        };
        // This vision task only needs a short caption. Keep the main model's
        // configured reasoning in the chat path. OpenAI's native vision
        // endpoints don't accept the relay-specific enable_thinking field.
        if self.protocol == ApiProtocol::OpenAiCompatible
            && self.model.to_ascii_lowercase().contains("deepseek")
        {
            let known = capabilities::known(capabilities::key(self.protocol, self.endpoint, self.model));
            self.apply_capabilities(&mut payload, &known);
        }
        match self.post(&payload, false, false).await {
            Ok((_, reply, _)) => Ok(reply),
            Err(AttemptError::Final(error) | AttemptError::Retry(error, _) | AttemptError::Rejected(error, _)) => {
                self.record_vision_error(error.0, &error.1);
                Err(error)
            }
        }
    }

    pub(super) async fn complete_text(
        &self,
        system: &str,
        input: &str,
        max_tokens: u32,
        temperature: f32,
    ) -> Reply {
        let mut payload = self.json_payload(system, input, max_tokens);
        if self.protocol == ApiProtocol::Gemini {
            payload["generationConfig"]["temperature"] = json!(temperature);
        } else {
            payload["temperature"] = json!(temperature);
        }
        self.send(payload).await.map(|(code, text, _)| (code, text))
    }

    fn json_payload(&self, system: &str, input: &str, max_tokens: u32) -> Value {
        match self.protocol {
            ApiProtocol::OpenAiCompatible => json!({
                "model": self.model,
                "messages": openai_messages(system, vec![json!({"role":"user","content":input})]),
                "stream": false,
                "max_tokens": max_tokens,
            }),
            ApiProtocol::Anthropic => anthropic_payload(
                self.model,
                system,
                vec![json!({"role":"user","content":input})],
                max_tokens,
            ),
            ApiProtocol::Gemini => {
                let mut payload = gemini_payload(
                    system,
                    vec![json!({"role":"user","parts":[{"text":input}]})],
                );
                payload["generationConfig"] = json!({"maxOutputTokens":max_tokens});
                payload
            }
        }
    }

    async fn send(&self, mut payload: Value) -> DetailedReply {
        let key = capabilities::key(self.protocol, self.endpoint, self.model);
        let mut known = capabilities::known(key);
        let mut retries = 0;
        loop {
            self.apply_capabilities(&mut payload, &known);
            let stream = payload["stream"].as_bool() == Some(true);
            match self.post(&payload, stream, retries < MAX_RETRIES).await {
                Err(AttemptError::Rejected(error, rejection)) => {
                    if known.contains(&rejection) {
                        return Err(error);
                    }
                    capabilities::record(key, rejection);
                    known.push(rejection);
                }
                Err(AttemptError::Final((415 | 422 | 501, _))) if stream => {
                    // Retain the older SSE-to-JSON fallback for this request.
                    known.push(Rejection::Streaming);
                }
                Err(AttemptError::Retry(_, after)) if retries < MAX_RETRIES => {
                    let delay = after.unwrap_or(Duration::from_millis(200 << retries));
                    retries += 1;
                    // The request task owns this future and drops the timer on cancellation.
                    tokio::time::sleep(delay).await;
                }
                Err(AttemptError::Final(error) | AttemptError::Retry(error, _)) => {
                    return Err(error);
                }
                Ok(reply) => return Ok(reply),
            }
        }
    }

    fn apply_capabilities(&self, payload: &mut Value, known: &[Rejection]) {
        if Rejection::disables(known, Feature::Temperature, false) {
            let arguments = if self.protocol == ApiProtocol::Gemini {
                payload.get_mut("generationConfig").and_then(Value::as_object_mut)
            } else {
                payload.as_object_mut()
            };
            if let Some(arguments) = arguments {
                arguments.remove("temperature");
            }
        }
        match self.protocol {
            ApiProtocol::OpenAiCompatible => {
                if Rejection::disables(known, Feature::Stream, false) {
                    payload.as_object_mut().unwrap().remove("stream");
                } else if known.contains(&Rejection::Streaming) {
                    payload["stream"] = json!(false);
                }
                let stream = payload["stream"].as_bool() == Some(true);
                let preferred = self.effort.openai_wire_value();
                let values: &[_] = match self.effort {
                    ReasoningEffort::XHigh | ReasoningEffort::Max => &[preferred, "high"],
                    _ => &[preferred],
                };
                let effort = values.iter().find(|&&value| {
                    !known.contains(&Rejection::EffortValue(value, false))
                        && !(stream && known.contains(&Rejection::EffortValue(value, true)))
                });
                let payload = payload.as_object_mut().unwrap();
                match effort {
                    Some(value)
                        if !Rejection::disables(known, Feature::ReasoningEffort, stream) =>
                    {
                        payload.insert("reasoning_effort".into(), json!(value));
                    }
                    _ => {
                        payload.remove("reasoning_effort");
                    }
                }
                if self.effort == ReasoningEffort::Off
                    && !Rejection::disables(known, Feature::EnableThinking, stream)
                {
                    payload.insert("enable_thinking".into(), json!(false));
                } else {
                    payload.remove("enable_thinking");
                }
                if stream && !Rejection::disables(known, Feature::StreamOptions, true) {
                    payload.insert("stream_options".into(), json!({"include_usage": true}));
                } else {
                    payload.remove("stream_options");
                }
                match self.prompt_cache_key {
                    Some(cache_key)
                        if !Rejection::disables(known, Feature::PromptCacheKey, stream) =>
                    {
                        payload.insert("prompt_cache_key".into(), json!(cache_key));
                    }
                    _ => {
                        payload.remove("prompt_cache_key");
                    }
                }
            }
            ApiProtocol::Anthropic => {
                if Rejection::disables(known, Feature::CacheControl, false) {
                    strip_anthropic_cache(payload);
                }
                if Rejection::disables(known, Feature::Thinking, false)
                    && payload
                        .as_object_mut()
                        .unwrap()
                        .remove("thinking")
                        .is_some()
                {
                    payload["max_tokens"] = json!(ANTHROPIC_CHAT_TOKENS);
                }
            }
            ApiProtocol::Gemini => {
                if Rejection::disables(known, Feature::ThinkingConfig, false) {
                    if let Some(config) = payload
                        .get_mut("generationConfig")
                        .and_then(Value::as_object_mut)
                    {
                        config.remove("thinkingConfig");
                        if config.is_empty() {
                            payload.as_object_mut().unwrap().remove("generationConfig");
                        }
                    }
                }
            }
        }
    }

    async fn post(&self, payload: &Value, stream_requested: bool, may_retry: bool) -> Attempt {
        let client = chat_client()?;
        let url = if self.protocol == ApiProtocol::Gemini {
            std::borrow::Cow::Owned(self.endpoint.replace("{model}", self.model))
        } else {
            std::borrow::Cow::Borrowed(self.endpoint)
        };
        let mut request = client
            .post(url.as_ref())
            .header(
                "Accept",
                if stream_requested {
                    "text/event-stream, application/json"
                } else {
                    "application/json"
                },
            )
            .json(payload);
        if self.protocol == ApiProtocol::Anthropic {
            request = request.header("anthropic-version", "2023-06-01");
        }
        if !self.secret.is_empty() {
            let (name, value) = match self.protocol {
                ApiProtocol::OpenAiCompatible => {
                    let bearer = Zeroizing::new(format!("Bearer {}", self.secret));
                    ("Authorization", HeaderValue::from_str(&bearer))
                }
                ApiProtocol::Anthropic => ("x-api-key", HeaderValue::from_str(self.secret)),
                ApiProtocol::Gemini => ("x-goog-api-key", HeaderValue::from_str(self.secret)),
            };
            let mut value = value.map_err(|_| (0, "API 密钥包含无效字符".into()))?;
            value.set_sensitive(true);
            request = request.header(name, value);
        }
        let mut response = request.send().await.map_err(|error| {
            let message = if let Some(message) = dns_error_message(&error) {
                message
            } else if error.is_timeout() {
                "连接超时，请检查网络或代理"
            } else {
                "网络连接失败，请检查 API 地址和网络"
            };
            let reply = (0, message.to_owned());
            if transient_transport_error(&error) {
                AttemptError::Retry(reply, None)
            } else {
                AttemptError::Final(reply)
            }
        })?;
        let status = response.status();
        let code = status.as_u16();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok());
        let event_stream = content_type
            .and_then(|value| value.split(';').next())
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("text/event-stream"));
        if status.is_success() && event_stream && self.protocol == ApiProtocol::OpenAiCompatible {
            return read_openai_stream(response).await;
        }
        let success = status.is_success();
        let transient_status = matches!(code, 429 | 502 | 503 | 504 | 529);
        if transient_status && may_retry {
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| parse_retry_after(value, SystemTime::now()));
            let (summary, detail) = upstream_status_message(code, "", self.secret, false);
            return Err(AttemptError::Retry(
                (code, format!("{summary}：{detail}")),
                retry_after,
            ));
        }
        let html_error = !success && is_html_content_type(content_type);
        let limit = if success {
            MAX_RESPONSE_BYTES
        } else {
            MAX_ERROR_RESPONSE_BYTES
        } as usize;
        // Chunk the response to enforce the limit even without Content-Length.
        let content_length = response.content_length();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|error| {
            let reply = (code, "读取响应失败".into());
            if success && body.is_empty() && transient_transport_error(&error) {
                AttemptError::Retry(reply, None)
            } else {
                AttemptError::Final(reply)
            }
        })? {
            let remaining = limit - body.len();
            if success && chunk.len() > remaining {
                return Err((code, "响应体积超出 2 MiB 限制".into()).into());
            }
            body.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
            if !success && body.len() == limit {
                if content_length != Some(limit as u64) {
                    trim_truncated_secret(&mut body, self.secret);
                }
                break;
            }
        }
        if !success {
            let raw = String::from_utf8_lossy(&body);
            let (summary, detail) = upstream_status_message(code, &raw, self.secret, html_error);
            let reply = (code, format!("{summary}：{detail}"));
            if code == 400 && !html_error {
                if let Some(rejection) = capabilities::classify(self.protocol, payload, &raw) {
                    return Err(AttemptError::Rejected(reply, rejection));
                }
            }
            return Err(reply.into());
        }
        let root = serde_json::from_slice(&body).map_err(|_| (code, "非有效 JSON 响应".into()))?;
        let text = match self.protocol {
            ApiProtocol::OpenAiCompatible => extract_openai_reply(&root),
            ApiProtocol::Anthropic => extract_anthropic_reply(&root).ok_or(MISSING_REPLY_TEXT),
            ApiProtocol::Gemini => extract_gemini_reply(&root).ok_or(MISSING_REPLY_TEXT),
        }
        .map_err(|error| (code, error.to_owned()))?;
        let usage = extract_usage(self.protocol, &root);
        Ok((code, text, usage))
    }

    async fn openai(&self, system_prompt: &str, wire_messages: Vec<Value>) -> DetailedReply {
        let wire_messages = openai_messages(system_prompt, wire_messages);
        let stream = self
            .reply_targets
            .is_some_and(|targets| !targets.is_empty());
        self.send(json!({"model": self.model, "messages": wire_messages, "stream": stream}))
            .await
    }

    async fn anthropic(&self, system_prompt: &str, wire_messages: Vec<Value>, tail: Option<&str>) -> DetailedReply {
        let (model, effort) = (self.model, self.effort);

        let mut payload =
            anthropic_chat_payload(model, system_prompt, wire_messages, tail);
        if let Some(budget) = effort.anthropic_budget_tokens() {
            payload["thinking"] = json!({
                "type": "enabled",
                "budget_tokens": budget
            });
            payload["max_tokens"] = json!(budget + 2048);
        }

        self.send(payload).await
    }

    async fn gemini(&self, system_prompt: &str, contents: Vec<Value>) -> DetailedReply {
        let effort = self.effort;

        let mut payload = gemini_payload(system_prompt, contents);
        payload["generationConfig"] =
            json!({"thinkingConfig": {"thinkingBudget": effort.gemini_thinking_budget()}});

        self.send(payload).await
    }
}

fn parse_retry_after(value: &str, now: SystemTime) -> Option<Duration> {
    let value = value.trim();
    let delay = if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        Duration::from_secs(value.parse().unwrap_or(u64::MAX))
    } else {
        let date = chrono::DateTime::parse_from_rfc2822(value).ok()?;
        SystemTime::from(date)
            .duration_since(now)
            .unwrap_or_default()
    };
    Some(delay.min(MAX_RETRY_WAIT))
}

fn transient_transport_error(error: &reqwest::Error) -> bool {
    if error.is_timeout() {
        return true;
    }
    let mut cause = error.source();
    while let Some(error) = cause {
        if error.downcast_ref::<std::io::Error>().is_some_and(|error| {
            matches!(
                error.kind(),
                ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::BrokenPipe
                    | ErrorKind::UnexpectedEof
            )
        }) || error.to_string() == "connection closed before message completed"
        {
            return true;
        }
        cause = error.source();
    }
    false
}

async fn read_openai_stream(mut response: reqwest::Response) -> Attempt {
    let code = response.status().as_u16();
    let mut stream = OpenAiStream::new();
    let mut remaining = MAX_RESPONSE_BYTES as usize;
    while !stream.is_done() {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                remaining = remaining
                    .checked_sub(chunk.len())
                    .ok_or_else(|| (code, "响应体积超出 2 MiB 限制".into()))?;
                stream
                    .push(&chunk)
                    .map_err(|error| (code, error.message().to_owned()))?;
            }
            Ok(None) => break,
            Err(error) => {
                let reply = (code, "读取响应失败".into());
                // Check any buffered final event before deciding whether a resend is safe.
                let finish = stream.finish();
                if transient_transport_error(&error)
                    && !stream.has_content()
                    && matches!(finish, Err(StreamError::Incomplete))
                {
                    return Err(AttemptError::Retry(reply, None));
                }
                return Err(reply.into());
            }
        }
    }
    match stream.finish() {
        Ok(text) => Ok((code, text, stream.take_usage())),
        Err(StreamError::Incomplete) if !stream.has_content() => Err(AttemptError::Retry(
            (code, StreamError::Incomplete.message().into()),
            None,
        )),
        Err(error) => Err((code, error.message().into()).into()),
    }
}

fn openai_messages(system: &str, mut turns: Vec<Value>) -> Vec<Value> {
    if !system.is_empty() {
        turns.insert(0, json!({"role":"system","content":system}));
    }
    turns
}

fn anthropic_payload(model: &str, system: &str, mut turns: Vec<Value>, limit: u32) -> Value {
    // Keep block encoding stable as the history breakpoint moves forward.
    for turn in &mut turns {
        if let Some(text) = turn["content"].as_str().filter(|text| !text.is_empty()) {
            turn["content"] = json!([{"type":"text","text":text}]);
        }
    }
    if let Some(history_tail) = turns.len().checked_sub(2).map(|index| &mut turns[index]) {
        if let Some(tail_block) = history_tail["content"]
            .as_array_mut()
            .and_then(|blocks| blocks.last_mut())
        {
            tail_block["cache_control"] = json!({"type":"ephemeral"});
        }
    }
    let mut payload = json!({"model":model,"max_tokens":limit,"messages":turns});
    if !system.is_empty() {
        payload["system"] =
            json!([{"type":"text","text":system,"cache_control":{"type":"ephemeral"}}]);
    }
    payload
}

fn anthropic_chat_payload(model: &str, system: &str, wire: Vec<Value>, tail: Option<&str>) -> Value {
    let mut payload = anthropic_payload(model, system, wire, ANTHROPIC_CHAT_TOKENS);
    if let Some(tail) = tail {
        // Add the volatile tail after applying the normal history cache breakpoint.
        payload["messages"].as_array_mut().expect("messages array").push(
            json!({"role":"user","content":[{"type":"text","text":tail}]}),
        );
    }
    payload
}

fn strip_anthropic_cache(payload: &mut Value) {
    if let Some(text) = payload["system"][0]["text"].as_str() {
        payload["system"] = json!(text);
    }
    for turn in payload["messages"].as_array_mut().unwrap() {
        if let Some(blocks) = turn["content"].as_array_mut() {
            if blocks.len() == 1 && blocks[0]["type"] == "text" {
                turn["content"] = blocks[0]["text"].take();
            } else if let Some(tail) = blocks.last_mut().and_then(Value::as_object_mut) {
                tail.remove("cache_control");
            }
        }
    }
}

fn gemini_payload(system: &str, turns: Vec<Value>) -> Value {
    let mut payload = json!({"contents":turns});
    if !system.is_empty() {
        payload["systemInstruction"] = json!({"parts":[{"text":system}]});
    }
    payload
}

#[cfg(test)]
pub(super) fn prefix_for_test(
    protocol: ApiProtocol,
    system: &str,
    turns: &[ChatTurnInput],
    context: &str,
    historical: usize,
) -> Vec<u8> {
    let mut wire = build_provider_turns(protocol, turns, None, Some(context));
    let prefix = match protocol {
        ApiProtocol::Anthropic => {
            let mut payload = anthropic_payload("fixture", system, wire, ANTHROPIC_CHAT_TOKENS);
            payload["messages"]
                .as_array_mut()
                .unwrap()
                .truncate(historical);
            payload
        }
        _ => {
            wire.truncate(historical);
            match protocol {
                ApiProtocol::OpenAiCompatible => Value::Array(openai_messages(system, wire)),
                _ => gemini_payload(system, wire),
            }
        }
    };
    serde_json::to_vec(&prefix).unwrap()
}

fn trim_truncated_secret(body: &mut Vec<u8>, secret: &str) {
    let key = secret.as_bytes();
    if key.len() < 2 || body.ends_with(key) {
        return;
    }
    // A clipped key cannot be matched by the usual full-key redaction.
    if let Some(length) = (1..key.len()).rev().find(|&n| body.ends_with(&key[..n])) {
        body.truncate(body.len() - length);
    }
}

fn chat_client() -> Result<&'static Client, (u16, String)> {
    crate::api::provider_config::provider_http_client().map_err(|msg| (0, msg))
}

fn append_followup_tail(protocol: ApiProtocol, wire: &mut Vec<Value>, tail: &str) {
    wire.push(match protocol {
        ApiProtocol::Gemini => json!({"role":"user","parts":[{"text":tail}]}),
        _ => json!({"role":"user","content":tail}),
    });
}

fn build_provider_turns(
    protocol: ApiProtocol,
    turns: &[ChatTurnInput],
    local_time: Option<&str>,
    context: Option<&str>,
) -> Vec<Value> {
    let encode: fn(&ChatTurnInput, &str) -> Value = match protocol {
        ApiProtocol::OpenAiCompatible => build_openai_message,
        ApiProtocol::Anthropic => build_anthropic_message,
        ApiProtocol::Gemini => build_gemini_content,
    };
    let mut encoded = Vec::with_capacity(turns.len());
    let mut previous = None;
    for turn in turns {
        let mut start = 0;
        let times = turn.message_times.as_deref().unwrap_or_default();
        if times.is_empty() {
            previous = None;
        }
        // Annotate the current turn by the same rule as history. It will keep
        // these anchors when it becomes part of the prefix of the next request.
        let notes = times.iter().filter_map(|bubble| {
            let before = start;
            start = bubble.after_bytes as usize;
            let current = parse_message_time(bubble.sent_at.as_deref());
            let gap = MessageGap::between(previous, current);
            previous = current;
            gap.filter(|gap| gap.is_break(CHAT_SEPARATOR_GAP))
                .map(|gap| (before, history_time_note(gap.current)))
        });
        let content = reply_quote::annotate(turn, notes);
        encoded.push(encode(turn, &content));
    }
    if turns.last().is_some_and(|turn| turn.role == "user") {
        if let Some(message) = encoded.last_mut() {
            for note in local_time
                .map(local_time_note)
                .as_deref()
                .into_iter()
                .chain(context)
            {
                // Keep prior turns and the current turn's text/images ahead of volatile notes.
                match protocol {
                    ApiProtocol::Gemini => message["parts"]
                        .as_array_mut()
                        .expect("Gemini parts")
                        .push(json!({"text":note})),
                    ApiProtocol::Anthropic => match &mut message["content"] {
                        Value::Array(parts) => parts.push(json!({"type":"text","text":note})),
                        Value::String(text) => {
                            let mut parts = Vec::new();
                            if !text.is_empty() {
                                parts.push(json!({"type":"text","text":std::mem::take(text)}));
                            }
                            parts.push(json!({"type":"text","text":note}));
                            message["content"] = Value::Array(parts);
                        }
                        _ => unreachable!("provider content is text or blocks"),
                    },
                    ApiProtocol::OpenAiCompatible => match &mut message["content"] {
                        Value::Array(parts) => parts.push(json!({"type":"text","text":note})),
                        Value::String(text) => {
                            text.push_str("\n\n");
                            text.push_str(note);
                        }
                        _ => unreachable!("provider content is text or blocks"),
                    },
                }
            }
        }
    }
    encoded
}

pub(super) fn build_openai_message(turn: &ChatTurnInput, content: &str) -> Value {
    let role = match turn.role.as_str() {
        "assistant" | "model" => "assistant",
        "system" => "system",
        _ => "user",
    };
    if turn.images.is_empty() || role != "user" {
        return json!({"role": role, "content": content});
    }
    let mut parts: Vec<Value> = Vec::with_capacity(turn.images.len() + 1);
    if !content.trim().is_empty() {
        parts.push(json!({"type": "text", "text": content}));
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

pub(super) fn build_anthropic_message(turn: &ChatTurnInput, content: &str) -> Value {
    let role = if turn.role == "assistant" || turn.role == "model" {
        "assistant"
    } else {
        "user"
    };
    if turn.images.is_empty() || role != "user" {
        return json!({"role": role, "content": content});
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
    if !content.trim().is_empty() {
        blocks.push(json!({"type": "text", "text": content}));
    }
    json!({"role": role, "content": blocks})
}

pub(super) fn build_gemini_content(turn: &ChatTurnInput, content: &str) -> Value {
    let role = if turn.role == "assistant" || turn.role == "model" {
        "model"
    } else {
        "user"
    };
    let mut parts: Vec<Value> = Vec::with_capacity(turn.images.len() + 1);
    if !content.trim().is_empty() {
        parts.push(json!({"text": content}));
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

const MISSING_REPLY_TEXT: &str = "未能从上游响应解析回复文本";

fn extract_openai_reply(root: &Value) -> Result<String, &'static str> {
    if root.get("error").is_some_and(|error| !error.is_null()) {
        return Err("上游对话服务返回错误");
    }
    let choice = root["choices"].get(0).ok_or(MISSING_REPLY_TEXT)?;
    if let Some(error) = choice["finish_reason"]
        .as_str()
        .and_then(StreamError::from_finish_reason)
    {
        return Err(error.message());
    }
    let msg = choice.get("message").ok_or(MISSING_REPLY_TEXT)?;
    if let Some(text) = msg.get("content").and_then(Value::as_str) {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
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
            return Ok(trimmed.to_string());
        }
    }
    Err("模型返回内容为空")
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

fn extract_usage(protocol: ApiProtocol, root: &Value) -> Option<PromptUsage> {
    match protocol {
        ApiProtocol::OpenAiCompatible => {
            let usage = root.get("usage")?;
            let input = usage
                .get("prompt_tokens")
                .and_then(Value::as_u64)
                .or_else(|| usage.get("input_tokens").and_then(Value::as_u64));
            let cached = usage
                .get("prompt_tokens_details")
                .and_then(|details| details.get("cached_tokens"))
                .and_then(Value::as_u64)
                .or_else(|| usage.get("prompt_cache_hit_tokens").and_then(Value::as_u64));
            PromptUsage::from_openai_fields(input, cached)
        }
        ApiProtocol::Anthropic => {
            let usage = root.get("usage")?;
            let read = usage.get("cache_read_input_tokens").and_then(Value::as_u64);
            let create = usage.get("cache_creation_input_tokens").and_then(Value::as_u64);
            if read.is_none() && create.is_none() {
                return None;
            }
            let input = usage
                .get("input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                + read.unwrap_or(0)
                + create.unwrap_or(0);
            (input > 0).then_some(PromptUsage {
                cached_tokens: read.unwrap_or(0),
                input_tokens: input,
            })
        }
        ApiProtocol::Gemini => {
            let meta = root.get("usageMetadata")?;
            let input = meta.get("promptTokenCount").and_then(Value::as_u64)?;
            let cached = meta.get("cachedContentTokenCount").and_then(Value::as_u64)?;
            (input > 0).then_some(PromptUsage {
                cached_tokens: cached,
                input_tokens: input,
            })
        }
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

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::api::chat_completion::{ChatImageInput, ChatMessageTimeInput, ReplyTargetInput};
    use std::io::Write;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    const PROTOCOLS: [ApiProtocol; 3] = [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::Anthropic,
        ApiProtocol::Gemini,
    ];
    const DEVICE_TIME: &str = "2026-11-30T08:15:00+05:45";
    const NOTE: &str = "[[LOCAL_TIME:2026-11-30T08:15:00+05:45]]";

    fn text_turn(role: &str, content: &str) -> ChatTurnInput {
        ChatTurnInput {
            message_times: None,
            reply_quotes: None,
            reply_targets: None,
            role: role.into(),
            content: content.into(),
            images: Vec::new(),
        }
    }

    #[test]
    fn followup_appends_one_user_message_after_identical_wire_history_for_all_protocols() {
        use crate::api::chat_completion::{short_followup_tail, ShortFollowupDto};
        let turns = [text_turn("user", "Tell a story"), text_turn("assistant", "Once upon a time")];
        for protocol in PROTOCOLS {
            let prefix = build_provider_turns(protocol, &turns, None, None);
            let bytes = serde_json::to_vec(&prefix).unwrap();
            for wrap_up in [false, true] {
                let note = short_followup_tail(
                    ShortFollowupDto {
                        elapsed_sec: 20,
                        budget_sec: 30,
                        sustain: false,
                        wrap_up,
                    },
                    Some(r#"[[LUNA_CONTEXT:{"live_timeline":"傍晚"}]]"#),
                );
                if let ApiProtocol::Anthropic = protocol {
                    let original = anthropic_chat_payload("model", "persona", prefix.clone(), None);
                    let mut request = anthropic_chat_payload("model", "persona", prefix.clone(), Some(&note));
                    let tail = request["messages"].as_array_mut().unwrap().pop().unwrap();
                    assert_eq!(tail["content"][0]["text"], note);
                    assert_eq!(serde_json::to_vec(&request).unwrap(), serde_json::to_vec(&original).unwrap());
                }
                let mut wire = prefix.clone();
                append_followup_tail(protocol, &mut wire, &note);
                let tail = wire.pop().unwrap();
                assert_eq!(tail["role"], "user");
                assert_eq!(serde_json::to_vec(&wire).unwrap(), bytes);
                let context = match protocol {
                    ApiProtocol::Gemini => &tail["parts"][0]["text"],
                    _ => &tail["content"],
                };
                assert_eq!(context.as_str(), Some(note.as_str()));
                let data: Value = serde_json::from_str(note.strip_prefix("[[LUNA_CONTEXT:").unwrap().strip_suffix("]]").unwrap()).unwrap();
                assert_eq!(data["short_followup"]["wrap_up"], wrap_up);
                assert_eq!(data["live_timeline"], "傍晚");
                assert_eq!(data.as_object().unwrap().len(), 2);
            }
        }
    }

    fn timed_turn(role: &str, bubbles: &[(&str, &str)]) -> ChatTurnInput {
        let mut content = String::new();
        let times = bubbles
            .iter()
            .map(|(text, time)| {
                if !content.is_empty() {
                    content.push('\n');
                }
                content.push_str(text);
                ChatMessageTimeInput {
                    after_bytes: content.len() as u32,
                    sent_at: Some((*time).into()),
                }
            })
            .collect();
        ChatTurnInput {
            message_times: Some(times),
            ..text_turn(role, &content)
        }
    }

    const JSON_REPLY: &[u8] = br#"{"choices":[{"message":{"content":"reply"}}]}"#;

    fn response(status: u16, chunks: &[&[u8]]) -> Vec<u8> {
        let mut wire = format!(
            "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
        )
        .into_bytes();
        for chunk in chunks {
            write!(wire, "{:x}\r\n", chunk.len()).unwrap();
            wire.extend_from_slice(chunk);
            wire.extend_from_slice(b"\r\n");
        }
        wire.extend_from_slice(b"0\r\n\r\n");
        wire
    }

    async fn read_request(reader: &mut BufReader<tokio::net::TcpStream>) -> Value {
        let mut length = None;
        let mut line = String::new();
        loop {
            assert!(reader.read_line(&mut line).await.unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            if let Some(len) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = Some(len.trim().parse::<usize>().unwrap());
            }
            line.clear();
        }
        let mut payload = vec![0; length.unwrap()];
        reader.read_exact(&mut payload).await.unwrap();
        serde_json::from_slice(&payload).unwrap()
    }

    async fn provider_fixture(
        responses: Vec<Vec<u8>>,
    ) -> (String, tokio::task::JoinHandle<Vec<(Instant, Value)>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!(
            "http://{}/v1/chat/completions",
            listener.local_addr().unwrap()
        );
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for wire in responses {
                let (socket, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(socket);
                requests.push((Instant::now(), read_request(&mut reader).await));
                reader.get_mut().write_all(&wire).await.unwrap();
            }
            requests
        });
        (endpoint, server)
    }

    fn stream_turn() -> ChatTurnInput {
        ChatTurnInput {
            reply_targets: Some(vec![ReplyTargetInput {
                message_id: "msg_1".into(),
                after_bytes: 2,
                photo_index: None,
            }]),
            ..text_turn("user", "hi")
        }
    }

    async fn provider_exchange(
        responses: Vec<Vec<u8>>,
        effort: ReasoningEffort,
        streaming: bool,
        secret: &str,
    ) -> (Reply, Vec<Value>) {
        let (endpoint, server) = provider_fixture(responses).await;
        let turns = [stream_turn()];
        let targets = ReplyTargets::new(&turns, None);
        let model = ChatModel {
            protocol: ApiProtocol::OpenAiCompatible,
            endpoint: &endpoint,
            model: "fixture",
            secret,
            effort,
            local_time: None,
            reply_targets: streaming.then_some(&targets),
            prompt_cache_key: None,
        };
        let (reply, requests) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(model.complete("", &turns, None), server)
        })
        .await
        .expect("provider fixture did not receive its scripted requests");
        (
            reply,
            requests
                .unwrap()
                .into_iter()
                .map(|(_, request)| request)
                .collect(),
        )
    }

    fn modes(requests: &[Value]) -> Vec<(bool, Option<&str>)> {
        requests
            .iter()
            .map(|request| {
                (
                    request["stream"].as_bool().unwrap(),
                    request["reasoning_effort"].as_str(),
                )
            })
            .collect()
    }

    #[tokio::test]
    async fn http_ok_does_not_deliver_failed_or_empty_openai_json() {
        let truncated = json!({"choices":[{
            "message":{"content":"partial reply"}, "finish_reason":"length"
        }]});
        let mut filtered = truncated.clone();
        filtered["choices"][0]["finish_reason"] = json!("content_filter");
        let mut rejected = truncated.clone();
        rejected["choices"][0]["finish_reason"] = json!("stop");
        rejected["error"] = json!({"message":"private provider detail"});
        let empty = json!({"choices":[{
            "message":{"content":null,"reasoning_content":"private scratch text"},
            "finish_reason":"stop"
        }]});
        for (body, error) in [
            (truncated, "上游回复达到长度限制"),
            (filtered, "上游回复被内容过滤"),
            (rejected, "上游对话服务返回错误"),
            (empty, "模型返回内容为空"),
        ] {
            let body = body.to_string();
            let (reply, requests) = provider_exchange(
                vec![response(200, &[body.as_bytes()])],
                ReasoningEffort::Low,
                false,
                "",
            )
            .await;
            assert_eq!(reply, Err((200, error.into())));
            assert_eq!(modes(&requests), [(false, Some("low"))]);
        }
    }

    #[tokio::test]
    async fn stream_fallback_skips_efforts_already_rejected_by_provider() {
        let (result, requests) = provider_exchange(
            vec![
                response(
                    400,
                    &[br#"{"error":{"message":"Unsupported value for reasoning_effort: max"}}"#],
                ),
                response(415, &[b"SSE is unavailable"]),
                response(200, &[JSON_REPLY]),
            ],
            ReasoningEffort::Max,
            true,
            "",
        )
        .await;
        assert_eq!(result, Ok((200, "reply".into())));
        assert_eq!(
            modes(&requests),
            [
                (true, Some("max")),
                (true, Some("high")),
                (false, Some("high"))
            ]
        );
    }

    #[tokio::test]
    async fn business_errors_and_ambiguous_400_do_not_resend() {
        for body in [
            &b"Bad request"[..],
            br#"{"error":{"code":"context_length_exceeded","param":"reasoning_effort","message":"Invalid reasoning_effort: xhigh. Prompt exceeds the maximum context length."}}"#,
            br#"{"error":{"code":"model_not_found","message":"Unsupported model for this endpoint (stream=true)"}}"#,
            br#"{"error":{"code":"insufficient_quota","message":"Streaming unavailable"}}"#,
        ] {
            let (result, requests) = provider_exchange(
                vec![response(400, &[body])],
                ReasoningEffort::XHigh,
                true,
                "",
            ).await;
            assert_eq!(result.unwrap_err().0, 400);
            assert_eq!(modes(&requests), [(true, Some("xhigh"))]);
        }
        for status in [401, 403, 404] {
            let (result, requests) = provider_exchange(
                vec![response(status, &[b"Unknown parameter: stream"])],
                ReasoningEffort::XHigh,
                true,
                "",
            )
            .await;
            assert_eq!(result.unwrap_err().0, status);
            assert_eq!(modes(&requests), [(true, Some("xhigh"))]);
        }
    }

    #[tokio::test]
    async fn optional_json_completion_has_one_turn_and_never_retries_a_rate_limit() {
        let response = b"HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nRetry-After: 2\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}".to_vec();
        let (endpoint, server) = provider_fixture(vec![response]).await;
        let model = ChatModel {
            protocol: ApiProtocol::OpenAiCompatible,
            endpoint: &endpoint,
            model: "fixture",
            secret: "",
            effort: ReasoningEffort::Off,
            local_time: Some("not part of the auxiliary call"),
            reply_targets: None,
            prompt_cache_key: None,
        };
        let (reply, requests) = tokio::time::timeout(Duration::from_secs(1), async {
            tokio::join!(
                model.complete_json_once("split", r#"["source"]"#, 200),
                server
            )
        })
        .await
        .expect("auxiliary request must skip Retry-After and return immediately");
        assert_eq!(reply, None);
        let requests = requests.unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].1["messages"],
            json!([
                {"role":"system","content":"split"}, {"role":"user","content":r#"["source"]"#}
            ])
        );
        assert_eq!(requests[0].1["model"], "fixture");
        assert_eq!(requests[0].1["stream"], false);
    }

    #[tokio::test]
    async fn complete_json_once_forces_non_thinking_across_protocols() {
        let openai_ok = response(200, &[br#"{"choices":[{"message":{"content":"no_split"}}]}"#]);
        let gemini_ok = response(
            200,
            &[br#"{"candidates":[{"content":{"parts":[{"text":"no_split"}]}}]}"#],
        );
        let anthropic_ok = response(
            200,
            &[br#"{"content":[{"type":"text","text":"no_split"}]}"#],
        );
        for (protocol, wire, check) in [
            (
                ApiProtocol::OpenAiCompatible,
                openai_ok,
                (|req: &Value| {
                    assert_eq!(req["reasoning_effort"], "none");
                    assert_eq!(req["enable_thinking"], false);
                }) as fn(&Value),
            ),
            (
                ApiProtocol::Gemini,
                gemini_ok,
                (|req: &Value| {
                    assert_eq!(req["generationConfig"]["thinkingConfig"]["thinkingBudget"], 0);
                }) as fn(&Value),
            ),
            (
                ApiProtocol::Anthropic,
                anthropic_ok,
                (|req: &Value| {
                    assert!(req.get("thinking").is_none());
                }) as fn(&Value),
            ),
        ] {
            let (endpoint, server) = provider_fixture(vec![wire]).await;
            let model = ChatModel {
                protocol,
                endpoint: &endpoint,
                model: "fixture",
                secret: "",
                effort: ReasoningEffort::High,
                local_time: None,
                reply_targets: None,
                prompt_cache_key: None,
            };
            let (reply, requests) = tokio::time::timeout(Duration::from_secs(1), async {
                tokio::join!(
                    model.complete_json_once("split", r#"["source"]"#, 256),
                    server
                )
            })
            .await
            .expect("complete_json_once must finish quickly");
            assert_eq!(reply.as_deref(), Some("no_split"));
            let requests = requests.unwrap();
            assert_eq!(requests.len(), 1);
            check(&requests[0].1);
        }
    }

    #[tokio::test]
    async fn streaming_only_effort_rejections_keep_the_preferred_json_effort() {
        for (status, message) in [
            (400, &b"Streaming is not supported"[..]),
            (422, &b"No SSE"[..]),
        ] {
            let (result, requests) = provider_exchange(
                vec![
                    response(400, &[b"Unsupported reasoning_effort while streaming"]),
                    response(status, &[message]),
                    response(200, &[JSON_REPLY]),
                ],
                ReasoningEffort::Medium,
                true,
                "",
            )
            .await;
            assert_eq!(result, Ok((200, "reply".into())));
            assert_eq!(
                modes(&requests),
                [
                    (true, Some("medium")),
                    (true, None),
                    (false, Some("medium"))
                ]
            );
        }
    }

    #[tokio::test]
    async fn openai_drops_only_the_explicitly_rejected_controls() {
        let (result, requests) = provider_exchange(
            vec![
                response(400, &[b"Unknown parameter: enable_thinking"]),
                response(400, &[br#"{"error":{"param":"reasoning_effort","code":"unsupported_parameter","message":"The field is not supported."}}"#]),
                response(200, &[JSON_REPLY]),
            ],
            ReasoningEffort::Off,
            true,
            "",
        )
        .await;
        assert_eq!(result, Ok((200, "reply".into())));
        assert_eq!(
            modes(&requests),
            [(true, Some("none")), (true, Some("none")), (true, None)]
        );
        assert_eq!(requests[0]["enable_thinking"], false);
        assert!(requests[1..]
            .iter()
            .all(|request| request.get("enable_thinking").is_none()));
    }

    #[test]
    fn anthropic_marks_system_and_penultimate_content_without_touching_the_tail() {
        let history = json!({"role":"user","content":[
            {"type":"image","source":{"type":"base64","media_type":"image/png","data":"aA=="}},
            {"type":"text","text":"image caption"}
        ]});
        let tail = json!({"role":"user","content":"latest\n\n[[LUNA_CONTEXT:dynamic]]"});
        let first = anthropic_payload("fixture", "persona", vec![tail.clone()], 4096);
        let cache = json!({"type":"ephemeral"});
        assert_eq!(first["system"][0]["cache_control"], cache);
        assert_eq!(first["system"][0]["text"], "persona");
        assert_eq!(first["messages"][0]["content"][0]["text"], tail["content"]);
        assert_eq!(first.to_string().matches("cache_control").count(), 1);

        let mut payload = anthropic_payload(
            "fixture",
            "persona",
            vec![
                json!({"role":"assistant","content":"earlier"}),
                history.clone(),
                tail.clone(),
            ],
            4096,
        );
        assert_eq!(payload["messages"][1]["content"][0], history["content"][0]);
        assert_eq!(payload["messages"][1]["content"][1]["cache_control"], cache);
        assert_eq!(payload["messages"][2], first["messages"][0]);
        assert_eq!(payload.to_string().matches("cache_control").count(), 2);
        strip_anthropic_cache(&mut payload);
        assert_eq!(payload["system"], "persona");
        assert_eq!(payload["messages"][0]["content"], "earlier");
        assert_eq!(payload["messages"][1], history);
        assert_eq!(payload["messages"][2], tail);

        let mut text_only = anthropic_payload(
            "fixture",
            "",
            vec![
                json!({"role":"assistant","content":"historical reply"}),
                tail,
            ],
            4096,
        );
        assert!(text_only.get("system").is_none());
        assert_eq!(
            text_only["messages"][0]["content"][0]["cache_control"],
            cache
        );
        strip_anthropic_cache(&mut text_only);
        assert_eq!(text_only["messages"][0]["content"], "historical reply");
    }

    #[tokio::test]
    async fn anthropic_caches_independent_downgrades_across_chat_and_json_calls() {
        const REPLY: &[u8] = br#"{"content":[{"type":"text","text":"reply"}]}"#;
        let (endpoint, server) = provider_fixture(vec![
            response(400, &[br#"{"error":{"message":"system.0.cache_control: Extra inputs are not permitted"}}"#]),
            response(400, &[b"thinking is not supported by this model"]),
            response(200, &[REPLY]),
            response(200, &[REPLY]),
            response(200, &[REPLY]),
        ]).await;
        let model = ChatModel {
            protocol: ApiProtocol::Anthropic,
            endpoint: &endpoint,
            model: "fixture",
            secret: "first-key",
            effort: ReasoningEffort::High,
            local_time: None,
            reply_targets: None,
            prompt_cache_key: None,
        };
        let turns = [
            text_turn("user", "first"),
            text_turn("assistant", "past"),
            text_turn("user", "latest"),
        ];
        for model in [
            &model,
            &ChatModel {
                secret: "second-key",
                ..model
            },
        ] {
            assert_eq!(
                model.complete("persona", &turns, None).await,
                Ok((200, "reply".into()))
            );
        }
        assert_eq!(
            model.complete_json("persona", "input", 800).await,
            Ok("reply".into())
        );
        let requests = server.await.unwrap();
        let [first, second, third, cached, json]: [&Value; 5] =
            std::array::from_fn(|i| &requests[i].1);
        assert_eq!(first.to_string().matches("cache_control").count(), 2);
        assert_eq!(first["thinking"]["type"], "enabled");
        assert_eq!(second["system"], "persona");
        assert_eq!(second["thinking"], first["thinking"]);
        assert!(third.get("thinking").is_none());
        assert_eq!(third["max_tokens"], ANTHROPIC_CHAT_TOKENS);
        assert_eq!(cached, third);
        assert_eq!(json["max_tokens"], 800);
        assert_eq!(json["system"], "persona");
    }

    #[tokio::test]
    async fn gemini_remembers_thinking_config_rejection_for_only_that_model() {
        const REPLY: &[u8] = br#"{"candidates":[{"content":{"parts":[{"text":"reply"}]}}]}"#;
        let (endpoint, server) = provider_fixture(vec![
            response(400, &[br#"{"error":{"status":"INVALID_ARGUMENT","message":"Unknown name \"thinkingConfig\" at 'generation_config': Cannot find field."}}"#]),
            response(200, &[REPLY]),
            response(200, &[REPLY]),
            response(200, &[REPLY]),
        ]).await;
        let model = ChatModel {
            protocol: ApiProtocol::Gemini,
            endpoint: &endpoint,
            model: "fixture",
            secret: "",
            effort: ReasoningEffort::High,
            local_time: None,
            reply_targets: None,
            prompt_cache_key: None,
        };
        let turns = [text_turn("user", "latest")];
        assert!(model.complete("persona", &turns, None).await.is_ok());
        assert!(model.complete("persona", &turns, None).await.is_ok());
        let other_model = ChatModel {
            model: "other",
            ..model
        };
        assert!(other_model.complete("persona", &turns, None).await.is_ok());
        let requests = server.await.unwrap();
        assert!(requests[0].1["generationConfig"]["thinkingConfig"].is_object());
        assert!(requests[1].1.get("generationConfig").is_none());
        assert_eq!(requests[1].1, requests[2].1);
        assert_eq!(requests[0].1, requests[3].1);
    }

    #[tokio::test]
    async fn openai_caches_field_rejections_before_the_next_chat() {
        let (endpoint, server) = provider_fixture(vec![
            response(400, &[b"Unknown parameter: stream"]),
            response(400, &[b"Unknown parameter: enable_thinking"]),
            response(400, &[b"Unknown parameter: reasoning_effort"]),
            response(200, &[JSON_REPLY]),
            response(200, &[JSON_REPLY]),
        ])
        .await;
        let turns = [stream_turn()];
        let targets = ReplyTargets::new(&turns, None);
        let model = ChatModel {
            protocol: ApiProtocol::OpenAiCompatible,
            endpoint: &endpoint,
            model: "fixture",
            secret: "",
            effort: ReasoningEffort::Off,
            local_time: None,
            reply_targets: Some(&targets),
            prompt_cache_key: None,
        };
        for _ in 0..2 {
            assert!(model.complete("persona", &turns, None).await.is_ok());
        }
        let requests = server.await.unwrap();
        assert_eq!(requests[0].1["stream"], true);
        assert!(requests[1].1.get("stream").is_none());
        assert_eq!(requests[1].1["enable_thinking"], false);
        assert!(requests[2].1.get("enable_thinking").is_none());
        assert_eq!(requests[2].1["reasoning_effort"], "none");
        assert!(requests[3].1.get("reasoning_effort").is_none());
        assert_eq!(requests[3].1, requests[4].1);
    }

    #[test]
    fn retry_after_accepts_seconds_and_http_dates_with_a_cap() {
        let date = "Wed, 21 Oct 2015 07:28:00 GMT";
        let deadline = SystemTime::from(chrono::DateTime::parse_from_rfc2822(date).unwrap());
        assert_eq!(
            parse_retry_after(date, deadline - Duration::from_millis(800)),
            Some(Duration::from_millis(800))
        );
        assert_eq!(
            parse_retry_after(date, deadline + Duration::from_secs(10)),
            Some(Duration::ZERO)
        );
        assert_eq!(
            parse_retry_after(" 1 ", deadline),
            Some(Duration::from_secs(1))
        );
        assert_eq!(
            parse_retry_after("999999999999999999999999", deadline),
            Some(MAX_RETRY_WAIT)
        );
        assert_eq!(parse_retry_after("later", deadline), None);
    }

    #[tokio::test]
    async fn retries_rate_limit_and_service_unavailable_with_retry_after_then_backoff() {
        let (endpoint, server) = provider_fixture(vec![
            b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
            response(503, &[b"overload"]),
            response(200, &[JSON_REPLY]),
        ]).await;
        let model = ChatModel {
            protocol: ApiProtocol::OpenAiCompatible,
            endpoint: &endpoint,
            model: "fixture",
            secret: "",
            effort: ReasoningEffort::Low,
            local_time: None,
            reply_targets: None,
            prompt_cache_key: None,
        };
        assert_eq!(
            model.complete("", &[], None).await,
            Ok((200, "reply".into()))
        );
        let requests = server.await.unwrap();
        assert!(requests[1].0 - requests[0].0 >= Duration::from_secs(1));
        assert!(requests[2].0 - requests[1].0 >= Duration::from_millis(400));
        assert!(requests.windows(2).all(|pair| pair[0].1 == pair[1].1));
    }

    #[tokio::test]
    async fn caps_transient_retries_across_parameter_downgrades_and_preserves_final_error() {
        let (reply, requests) = provider_exchange(
            vec![
                response(503, &[b"overload"]),
                response(400, &[b"Unknown parameter: reasoning_effort"]),
                response(429, &[b"rate limited"]),
                response(529, &[b"still overloaded"]),
            ],
            ReasoningEffort::Low,
            false,
            "",
        )
        .await;
        let (status, detail) = reply.unwrap_err();
        assert_eq!(status, 529);
        assert!(detail.ends_with("still overloaded"));
        assert_eq!(
            modes(&requests),
            [
                (false, Some("low")),
                (false, Some("low")),
                (false, None),
                (false, None)
            ]
        );
    }

    fn sse_response(body: &str, truncated_http: bool) -> Vec<u8> {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len() + if truncated_http { 100 } else { 0 }
        ).into_bytes()
    }

    #[tokio::test]
    async fn retries_connection_loss_and_incomplete_sse_before_content() {
        for first_response in [
            Vec::new(),
            sse_response(
                "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"private\"}}]}\n\n",
                true,
            ),
            sse_response("data: {\"choices\":[{\"delta\":", false),
        ] {
            let (reply, requests) = provider_exchange(vec![
                first_response,
                sse_response("data: {\"choices\":[{\"delta\":{\"content\":\"reply\"}}]}\n\ndata: [DONE]\n\n", false),
            ], ReasoningEffort::Low, true, "").await;
            assert_eq!(reply, Ok((200, "reply".into())));
            assert_eq!(modes(&requests), [(true, Some("low")); 2]);
        }
    }

    #[tokio::test]
    async fn incomplete_sse_with_content_or_explicit_errors_never_resends() {
        for (body, truncated_http) in [
            (
                "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
                false,
            ),
            (
                "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}",
                true,
            ),
            (
                "data: {\"error\":{\"message\":\"provider error\"}}\n\n",
                false,
            ),
            ("data: [DONE]\n\n", false),
        ] {
            let (reply, requests) = provider_exchange(
                vec![sse_response(body, truncated_http)],
                ReasoningEffort::Low,
                true,
                "",
            )
            .await;
            assert_eq!(reply.unwrap_err().0, 200);
            assert_eq!(modes(&requests), [(true, Some("low"))]);
        }
    }

    #[tokio::test]
    async fn cancellation_interrupts_retry_after_wait_without_resending() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!(
            "http://{}/v1/chat/completions",
            listener.local_addr().unwrap()
        );
        let id = crate::request_tasks::start();
        let task = tokio::spawn(async move {
            let model = ChatModel {
                protocol: ApiProtocol::OpenAiCompatible,
                endpoint: &endpoint,
                model: "fixture",
                secret: "",
                effort: ReasoningEffort::Low,
                local_time: None,
                reply_targets: None,
                prompt_cache_key: None,
            };
            crate::request_tasks::run(Some(id), model.complete("", &[], None)).await
        });
        let (socket, _) = tokio::time::timeout(Duration::from_secs(2), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let mut reader = BufReader::new(socket);
        read_request(&mut reader).await;
        reader.get_mut().write_all(
            b"HTTP/1.1 503 Unavailable\r\nRetry-After: 120\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ).await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(100), listener.accept())
                .await
                .is_err()
        );
        assert!(!task.is_finished());
        crate::request_tasks::cancel(id);
        assert!(tokio::time::timeout(Duration::from_millis(500), task)
            .await
            .unwrap()
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn oversized_error_retains_prefix_across_chunks_and_handles_split_utf8() {
        let limit = MAX_ERROR_RESPONSE_BYTES as usize;
        let secret = "fixture-token-2468";
        let spaces = vec![b' '; limit - 64];
        let explanation = format!(" rejected {secret}");
        let padding = vec![b' '; limit - spaces.len() - explanation.len() - 1];
        let (result, _) = provider_exchange(
            vec![response(
                401,
                &[
                    &spaces,
                    explanation.as_bytes(),
                    &padding,
                    "夜unread tail".as_bytes(),
                ],
            )],
            ReasoningEffort::Off,
            false,
            secret,
        )
        .await;
        let (status, detail) = result.unwrap_err();
        assert_eq!(status, 401);
        assert!(detail.contains("rejected [REDACTED]"), "{detail:?}");
        assert!(detail.ends_with('\u{fffd}'), "{detail:?}");
        assert!(!detail.contains(secret) && !detail.contains("unread tail"));
    }

    #[tokio::test]
    async fn oversized_html_error_returns_a_readable_title() {
        let markup = "<script>internal data</script>".repeat(1200);
        let (result, requests) = provider_exchange(
            vec![response(404, &[
                b"<!DOCTYPE html><html><head><title>Page not found</title></head>",
                markup.as_bytes(),
            ])],
            ReasoningEffort::Off,
            false,
            "",
        ).await;
        let (status, detail) = result.unwrap_err();
        assert_eq!(status, 404);
        assert!(detail.ends_with("Page not found"), "{detail:?}");
        assert!(!detail.contains('<') && !detail.contains("internal data"));
        assert_eq!(requests.len(), 1);
    }

    #[tokio::test]
    async fn oversized_error_does_not_expose_a_key_cut_at_the_byte_limit() {
        let secret = "fixture-token-2468";
        let partial_len = "fixture-token".len();
        let first = b"Token rejected:";
        let padding = vec![b' '; MAX_ERROR_RESPONSE_BYTES as usize - first.len() - partial_len];
        let (result, _) = provider_exchange(
            vec![response(401, &[&padding, first, secret.as_bytes()])],
            ReasoningEffort::Off,
            false,
            secret,
        )
        .await;
        let (status, detail) = result.unwrap_err();
        assert_eq!(status, 401);
        assert!(detail.ends_with("Token rejected:"), "{detail:?}");
    }

    #[tokio::test]
    async fn oversized_success_is_still_rejected() {
        let padding = vec![b' '; MAX_RESPONSE_BYTES as usize - JSON_REPLY.len()];
        let (result, _) = provider_exchange(
            vec![response(200, &[JSON_REPLY, &padding, b" "])],
            ReasoningEffort::Off,
            false,
            "",
        )
        .await;
        assert_eq!(
            result,
            Err((
                200,
                "\u{54cd}\u{5e94}\u{4f53}\u{79ef}\u{8d85}\u{51fa} 2 MiB \u{9650}\u{5236}".into()
            ))
        );
    }

    #[test]
    fn history_has_absolute_anchors_at_twenty_minutes_and_across_midnight() {
        let turns = [
            timed_turn("user", &[("上一轮", "2026-12-01T08:00:00.250+09:00")]),
            timed_turn(
                "assistant",
                &[
                    ("不到二十分钟", "2026-12-01T08:20:00.249+09:00"),
                    ("刚好二十分钟", "2026-12-01T08:40:00.249+09:00"),
                ],
            ),
            timed_turn("user", &[("接着聊", "2026-12-01T08:42:02+09:00")]),
            timed_turn(
                "assistant",
                &[("睡前最后一句", "2026-12-01T23:59:50+09:00")],
            ),
            timed_turn("user", &[("过了零点", "2026-12-02T00:00:20+09:00")]),
        ];
        let expected = [
            "上一轮",
            "不到二十分钟\n[[CHAT_TIME:2026-12-01 08:40]]\n刚好二十分钟",
            "接着聊",
            "[[CHAT_TIME:2026-12-01 23:59]]\n睡前最后一句",
            "[[CHAT_TIME:2026-12-02 00:00]]\n过了零点",
        ];
        for protocol in PROTOCOLS {
            let wire = build_provider_turns(protocol, &turns, None, None);
            for (turn, text) in wire.iter().zip(expected) {
                let encoded = match protocol {
                    ApiProtocol::Gemini => &turn["parts"][0]["text"],
                    _ => &turn["content"],
                };
                assert_eq!(encoded, text, "{protocol:?}");
            }
        }
    }

    #[test]
    fn timeline_ignores_backwards_and_unavailable_times() {
        let turns = [
            timed_turn("user", &[("用户", "2026-12-02T00:01:00+09:00")]),
            timed_turn(
                "assistant",
                &[("系统时间回拨", "2026-12-01T23:59:00+09:00")],
            ),
            timed_turn("user", &[("时间无效", "invalid")]),
            timed_turn(
                "assistant",
                &[("缺少上一条时间", "2026-12-02T20:00:00+09:00")],
            ),
        ];
        let wire = build_provider_turns(ApiProtocol::OpenAiCompatible, &turns, None, None);
        assert!(!serde_json::to_string(&wire).unwrap().contains("CHAT_TIME"));
    }

    #[test]
    fn promoted_history_keeps_its_anchors_and_only_the_tail_gets_the_new_gap() {
        let turns = [
            timed_turn("assistant", &[("晚安", "2026-11-30T23:00:00+09:00")]),
            timed_turn("user", &[("早上好", "2026-12-01T08:00:00+09:00")]),
            timed_turn("assistant", &[("早呀", "2026-12-01T08:01:00+09:00")]),
            timed_turn("user", &[("好久没聊", "2026-12-08T20:00:00+09:00")]),
        ];
        let yesterday = r#"[[LUNA_CONTEXT:{"time_gap":{"elapsed":"9小时"}}]]"#;
        let today = r#"[[LUNA_CONTEXT:{"time_gap":{"elapsed":"7天11小时"}}]]"#;
        for protocol in PROTOCOLS {
            let first =
                build_provider_turns(protocol, &turns[..2], Some(DEVICE_TIME), Some(yesterday));
            let historical = build_provider_turns(protocol, &turns[..2], None, None);
            let later = build_provider_turns(
                protocol,
                &turns,
                Some("2026-12-08T20:00:01+09:00"),
                Some(today),
            );
            assert_eq!(later[..2], historical);
            match protocol {
                ApiProtocol::Gemini => assert_eq!(first[1]["parts"][0], later[1]["parts"][0]),
                ApiProtocol::Anthropic => {
                    assert_eq!(first[1]["content"][0]["text"], later[1]["content"]);
                }
                ApiProtocol::OpenAiCompatible => assert!(first[1]["content"]
                    .as_str()
                    .unwrap()
                    .starts_with(later[1]["content"].as_str().unwrap())),
            }
            assert_ne!(first[1], later[1]);
            let anchor = serde_json::to_string(&later[1]).unwrap();
            assert!(anchor.contains("[[CHAT_TIME:2026-12-01 08:00]]"));
            assert!(!anchor.contains("time_gap"));
            let tail = serde_json::to_string(&later[3]).unwrap();
            assert!(tail.find("time_gap").unwrap() > tail.find("好久没聊").unwrap());
        }
    }

    #[test]
    fn local_time_is_only_added_to_the_current_user_text_tail() {
        let turns = [
            text_turn("user", "你好"),
            text_turn("assistant", "我在"),
            text_turn("user", "现在几点？"),
        ];
        for protocol in PROTOCOLS {
            let plain = build_provider_turns(protocol, &turns, None, None);
            let timed = build_provider_turns(protocol, &turns, Some(DEVICE_TIME), None);
            assert_eq!(timed.len(), plain.len());
            assert_eq!(&timed[..2], &plain[..2], "{protocol:?}");
            assert_eq!(timed[2]["role"], "user");
            match protocol {
                ApiProtocol::Gemini => {
                    assert_eq!(
                        timed[2]["parts"],
                        json!([{"text": "现在几点？"}, {"text": NOTE}])
                    );
                }
                ApiProtocol::Anthropic => {
                    assert_eq!(
                        timed[2]["content"],
                        json!([{"type": "text", "text": "现在几点？"}, {"type": "text", "text": NOTE}])
                    );
                }
                ApiProtocol::OpenAiCompatible => {
                    assert_eq!(timed[2]["content"], format!("现在几点？\n\n{NOTE}"));
                }
            }
            assert_eq!(
                build_provider_turns(protocol, &turns[..2], Some(DEVICE_TIME), None),
                &plain[..2],
                "a request ending in assistant must leave historical users intact"
            );
        }
    }

    #[test]
    fn reply_quotes_follow_their_own_bubbles_and_time_stays_at_the_tail() {
        use super::super::{ReplyQuoteInput, ReplyQuoteSource};

        let mut user = text_turn("user", "这句更好\n你那张呢");
        user.reply_quotes = Some(vec![
            ReplyQuoteInput {
                after_bytes: 1,
                source: ReplyQuoteSource::User,
                text: "Invalid byte offset".into(),
                image_count: 0,
            },
            ReplyQuoteInput {
                after_bytes: "这句更好".len() as u32,
                source: ReplyQuoteSource::Assistant,
                text: "先去看海[约定]".into(),
                image_count: 0,
            },
            ReplyQuoteInput {
                after_bytes: user.content.len() as u32,
                source: ReplyQuoteSource::Assistant,
                text: String::new(),
                image_count: 2,
            },
        ]);
        let turns = [text_turn("assistant", "之前的消息"), user];
        for protocol in PROTOCOLS {
            let wire = build_provider_turns(protocol, &turns, Some(DEVICE_TIME), None);
            let text = match protocol {
                ApiProtocol::Gemini => {
                    assert_eq!(wire[0]["parts"][0]["text"], "之前的消息");
                    assert_eq!(wire[1]["parts"][1]["text"], NOTE);
                    wire[1]["parts"][0]["text"].as_str().unwrap()
                }
                ApiProtocol::Anthropic => {
                    assert_eq!(wire[0]["content"], "之前的消息");
                    assert_eq!(wire[1]["content"][1]["text"], NOTE);
                    wire[1]["content"][0]["text"].as_str().unwrap()
                }
                ApiProtocol::OpenAiCompatible => {
                    assert_eq!(wire[0]["content"], "之前的消息");
                    wire[1]["content"]
                        .as_str()
                        .unwrap()
                        .strip_suffix(NOTE)
                        .unwrap()
                        .trim_end()
                }
            };
            let lines: Vec<_> = text.lines().collect();
            assert_eq!(lines.len(), 4);
            assert_eq!(lines[0], "这句更好");
            assert!(lines[1].starts_with("[[REPLY_QUOTE:"));
            assert!(lines[1].contains(r"先去看海\u005b约定\u005d"));
            assert_eq!(lines[2], "你那张呢");
            assert!(lines[3].contains(r#""images":2"#));
        }
        assert_eq!(turns[1].content, "这句更好\n你那张呢");
    }

    #[test]
    fn active_reply_slots_follow_each_coalesced_text_and_photo_bubble() {
        use super::super::ReplyTargetInput;

        let mut user = text_turn("user", "第一句\n第二句");
        user.images = vec![
            ChatImageInput {
                mime_type: "image/png".into(),
                base64_data: "dGVzdA==".into(),
                file_path: None,
                is_sticker: None,
            };
            2
        ];
        user.reply_targets = Some(vec![
            ReplyTargetInput {
                message_id: "first-photo".into(),
                after_bytes: 0,
                photo_index: Some(1),
            },
            ReplyTargetInput {
                message_id: "first-text".into(),
                after_bytes: "第一句".len() as u32,
                photo_index: None,
            },
            ReplyTargetInput {
                message_id: "second-photo".into(),
                after_bytes: "第一句".len() as u32,
                photo_index: Some(2),
            },
            ReplyTargetInput {
                message_id: "second-text".into(),
                after_bytes: user.content.len() as u32,
                photo_index: None,
            },
            ReplyTargetInput {
                message_id: "missing-image".into(),
                after_bytes: user.content.len() as u32,
                photo_index: Some(3),
            },
        ]);
        let turns = [user];
        let targets = ReplyTargets::new(&turns, None);
        let catalog = serde_json::to_value(targets.catalog(&turns)).unwrap();
        assert_eq!(
            catalog,
            json!([
                {"index":1,"turns_back":0,"excerpt":"第二句"}, {"index":2,"turns_back":0,"image":2},
                {"index":3,"turns_back":0,"excerpt":"第一句"}, {"index":4,"turns_back":0,"image":1}
            ])
        );
        let note = format!("[[LUNA_CONTEXT:{{\"quote_targets\":{catalog}}}]]");
        for protocol in PROTOCOLS {
            let mut added = build_provider_turns(protocol, &turns, None, Some(&note));
            let parts = match protocol {
                ApiProtocol::Gemini => &mut added[0]["parts"],
                _ => &mut added[0]["content"],
            };
            assert_eq!(parts.as_array_mut().unwrap().pop().unwrap()["text"], note);
            assert_eq!(added, build_provider_turns(protocol, &turns, None, None));
        }
        assert_eq!(targets.resolve(2), Some("second-photo"));
        assert_eq!(targets.resolve(5), None);
        assert_eq!(turns[0].content, "第一句\n第二句");
    }

    #[test]
    fn recalled_reply_source_keeps_its_state_without_the_original_content() {
        use super::super::{ReplyQuoteInput, ReplyQuoteSource};

        let mut user = text_turn("user", "刚才那句？");
        user.reply_quotes = Some(vec![ReplyQuoteInput {
            after_bytes: user.content.len() as u32,
            source: ReplyQuoteSource::Recalled,
            text: "withdrawn text".into(),
            image_count: 1,
        }]);
        assert_eq!(
            build_provider_turns(ApiProtocol::OpenAiCompatible, &[user], None, None)[0]["content"],
            "刚才那句？\n[[REPLY_QUOTE:{\"source\":\"recalled\"}]]"
        );
    }

    #[test]
    fn local_time_follows_existing_multimodal_parts_with_or_without_text() {
        for caption in ["", "看看这张图"] {
            let turns = [ChatTurnInput {
                images: vec![ChatImageInput {
                    mime_type: "image/png".into(),
                    base64_data: "aGVsbG8=".into(),
                    file_path: None,
                    is_sticker: None,
                }],
                ..text_turn("user", caption)
            }];
            for protocol in PROTOCOLS {
                let plain = build_provider_turns(protocol, &turns, None, None);
                let timed = build_provider_turns(protocol, &turns, Some(DEVICE_TIME), None);
                let (field, note) = if protocol == ApiProtocol::Gemini {
                    ("parts", json!({"text": NOTE}))
                } else {
                    ("content", json!({"type": "text", "text": NOTE}))
                };
                let original = plain[0][field].as_array().unwrap();
                let with_note = timed[0][field].as_array().unwrap();
                assert_eq!(with_note.len(), original.len() + 1, "{protocol:?}");
                assert_eq!(&with_note[..original.len()], original, "{protocol:?}");
                assert_eq!(with_note.last(), Some(&note));
            }
        }
    }

    #[test]
    fn extracts_prompt_cache_usage_across_all_three_protocols() {
        assert_eq!(
            extract_usage(
                ApiProtocol::OpenAiCompatible,
                &json!({"usage": {"prompt_tokens": 4800, "prompt_tokens_details": {"cached_tokens": 4120}}}),
            ),
            Some(PromptUsage {
                cached_tokens: 4120,
                input_tokens: 4800,
            })
        );
        assert_eq!(
            extract_usage(
                ApiProtocol::OpenAiCompatible,
                &json!({"usage": {"prompt_tokens": 3000, "prompt_cache_hit_tokens": 2400}}),
            ),
            Some(PromptUsage {
                cached_tokens: 2400,
                input_tokens: 3000,
            })
        );
        assert_eq!(
            extract_usage(
                ApiProtocol::OpenAiCompatible,
                &json!({"usage": {"prompt_tokens": 500, "completion_tokens": 20}}),
            ),
            None
        );
        assert_eq!(
            extract_usage(
                ApiProtocol::Anthropic,
                &json!({"usage": {"input_tokens": 180, "cache_read_input_tokens": 4120, "cache_creation_input_tokens": 500}}),
            ),
            Some(PromptUsage {
                cached_tokens: 4120,
                input_tokens: 4800,
            })
        );
        assert_eq!(
            extract_usage(
                ApiProtocol::Gemini,
                &json!({"usageMetadata": {"promptTokenCount": 4800, "cachedContentTokenCount": 4120}}),
            ),
            Some(PromptUsage {
                cached_tokens: 4120,
                input_tokens: 4800,
            })
        );
    }

    #[tokio::test]
    async fn openai_downgrades_rejected_prompt_cache_key_and_stream_options_on_400() {
        let (endpoint, server) = provider_fixture(vec![
            response(400, &[b"Unknown parameter: prompt_cache_key"]),
            response(400, &[b"Unknown parameter: stream_options"]),
            sse_response(
                "data: {\"choices\":[{\"delta\":{\"content\":\"reply\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                false,
            ),
            sse_response(
                "data: {\"choices\":[{\"delta\":{\"content\":\"next\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                false,
            ),
        ])
        .await;
        let turns = [stream_turn()];
        let targets = ReplyTargets::new(&turns, None);
        let cache_key = stable_cache_key("group:g1:card_a");
        assert!(cache_key.starts_with("luna-") && !cache_key.contains("card_a"));
        assert_eq!(cache_key, stable_cache_key("group:g1:card_a"));
        let model = ChatModel {
            protocol: ApiProtocol::OpenAiCompatible,
            endpoint: &endpoint,
            model: "fixture-cache",
            secret: "",
            effort: ReasoningEffort::Off,
            local_time: None,
            reply_targets: Some(&targets),
            prompt_cache_key: Some(&cache_key),
        };
        assert_eq!(model.complete("persona", &turns, None).await, Ok((200, "reply".into())));
        assert_eq!(model.complete("persona", &turns, None).await, Ok((200, "next".into())));
        let requests = server.await.unwrap();
        assert_eq!(requests[0].1["prompt_cache_key"], cache_key);
        assert_eq!(requests[0].1["stream_options"], json!({"include_usage": true}));
        assert!(requests[1].1.get("prompt_cache_key").is_none());
        assert_eq!(requests[1].1["stream_options"], json!({"include_usage": true}));
        assert!(requests[2].1.get("prompt_cache_key").is_none());
        assert!(requests[2].1.get("stream_options").is_none());
        assert_eq!(requests[2].1, requests[3].1);
    }

    #[test]
    fn anthropic_and_gemini_isolate_trailing_context_across_reroutes() {
        let turns = [
            text_turn("user", "早安"),
            text_turn("assistant", "早安呀"),
            text_turn("user", "帮我查查今天有什么热点"),
        ];
        let first_ctx = r#"[[LUNA_CONTEXT:{"time_gap":"1小时"}]]"#;
        let second_ctx = r#"[[LUNA_CONTEXT:{"search_results":"公开头条"}]]"#;
        for protocol in PROTOCOLS {
            let p1 = prefix_for_test(protocol, "sys", &turns, first_ctx, 2);
            let p2 = prefix_for_test(protocol, "sys", &turns, second_ctx, 2);
            assert_eq!(p1, p2, "{protocol:?}");
        }
        let w1 = build_provider_turns(ApiProtocol::Anthropic, &turns, Some(DEVICE_TIME), Some(first_ctx));
        let w2 = build_provider_turns(ApiProtocol::Anthropic, &turns, Some(DEVICE_TIME), Some(second_ctx));
        assert_eq!(w1[2]["content"][0], w2[2]["content"][0]);
        assert_eq!(w1[2]["content"][1], w2[2]["content"][1]);
        assert_ne!(w1[2]["content"][2], w2[2]["content"][2]);
    }
}
