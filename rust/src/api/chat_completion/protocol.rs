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
    directives::local_time_note,
    message_flow,
    openai_stream::{OpenAiStream, StreamError},
    ChatTurnInput,
};
use crate::api::provider_config::{
    is_html_content_type, upstream_status_message, ApiProtocol, ReasoningEffort,
    MAX_ERROR_RESPONSE_BYTES, MAX_RESPONSE_BYTES,
};
use crate::provider_endpoint::dns_error_message;

mod capabilities;
mod request;
mod response;
#[cfg_attr(frb_expand, flutter_rust_bridge::frb(ignore))]
mod tools;

use request::{anthropic_chat_payload, anthropic_payload, append_followup_tail,
    gemini_payload, openai_messages, strip_anthropic_cache, ImagePatch};
pub(super) use request::build_provider_turns_borrowed;
#[cfg(test)]
use request::build_provider_turns;
#[cfg(test)]
pub(super) use request::serialize_payload;
pub(super) use request::{build_anthropic_message, build_gemini_content, build_openai_message};
use response::{extract_anthropic_turn, extract_gemini_turn, extract_openai_turn, extract_usage, MISSING_REPLY_TEXT};
#[cfg(test)]
use response::extract_openai_reply;
pub(super) use tools::{ModelTurn, NativeToolCall, ToolChoice, ToolExchange, ToolResult, ToolSet};
use capabilities::{Feature, Rejection};
use ring::digest::{digest, SHA256};

pub(super) type Reply = Result<(u16, String), (u16, String)>;
pub(super) type DetailedReply = Result<(u16, String, Option<PromptUsage>), (u16, String)>;
pub(super) type DetailedTurnReply = Result<(u16, ModelTurn, Option<PromptUsage>), (u16, String)>;
type Attempt = Result<(u16, ModelTurn, Option<PromptUsage>), AttemptError>;

#[flutter_rust_bridge::frb(ignore)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct PromptUsage {
    /// Missing usage is not a cache miss. Some gateways only report input.
    pub cached_tokens: Option<u64>,
    pub input_tokens: u64,
}

impl PromptUsage {
    fn new(input_tokens: u64, cached: Option<u64>) -> Option<Self> {
        (input_tokens > 0).then(|| Self {
            input_tokens,
            cached_tokens: cached.filter(|&count| count <= input_tokens),
        })
    }

    pub(super) fn openai(usage: &Value) -> Option<Self> {
        let input = usage["prompt_tokens"]
            .as_u64()
            .or_else(|| usage["input_tokens"].as_u64())?;
        let cached = usage["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .or_else(|| usage["input_tokens_details"]["cached_tokens"].as_u64())
            .or_else(|| usage["prompt_cache_hit_tokens"].as_u64());
        Self::new(input, cached)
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
        self.complete_turn_with_usage(system, turns, context, ToolSet::None, ToolChoice::Auto, &[])
            .await
            .map(|(code, turn, usage)| (code, turn.text, usage))
    }

    pub(super) async fn complete_turn_with_usage(
        &self,
        system: &str,
        turns: &[ChatTurnInput],
        context: Option<&str>,
        tool_set: ToolSet,
        tool_choice: ToolChoice,
        exchanges: &[ToolExchange],
    ) -> DetailedTurnReply {
        let has_stickers = turns.iter().any(message_flow::turn_has_stickers);
        if !has_stickers || self.accepts_vision() {
            let (wire, patches) = build_provider_turns_borrowed(
                self.protocol,
                turns,
                self.local_time,
                context,
                !system.is_empty(),
            );
            let result = self
                .send_turns(system, wire, None, tool_set, tool_choice, exchanges, &patches)
                .await;
            if !has_stickers
                || !result
                    .as_ref()
                    .is_err_and(|(status, error)| self.record_vision_error(*status, error))
            {
                return result;
            }
        }
        let text_turns: Vec<_> = turns
            .iter()
            .cloned()
            .map(|mut turn| {
                message_flow::strip_turn_stickers(&mut turn);
                turn
            })
            .collect();
        let (wire, patches) = build_provider_turns_borrowed(
            self.protocol,
            &text_turns,
            self.local_time,
            context,
            !system.is_empty(),
        );
        self.send_turns(system, wire, None, tool_set, tool_choice, exchanges, &patches)
            .await
    }

    pub(super) async fn complete_followup_with_usage(
        &self,
        system: &str,
        turns: &[ChatTurnInput],
        tail: &str,
    ) -> DetailedReply {
        let (wire, patches) = build_provider_turns_borrowed(
            self.protocol,
            turns,
            None,
            None,
            !system.is_empty(),
        );
        self.send_turns(system, wire, Some(tail), ToolSet::None, ToolChoice::Auto, &[], &patches)
            .await
            .map(|(code, turn, usage)| (code, turn.text, usage))
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_turns(
        &self,
        system: &str,
        mut wire: Vec<Value>,
        tail: Option<&str>,
        tool_set: ToolSet,
        tool_choice: ToolChoice,
        exchanges: &[ToolExchange],
        patches: &[ImagePatch<'_>],
    ) -> DetailedTurnReply {
        match self.protocol {
            ApiProtocol::Anthropic => {
                self.anthropic(system, wire, tail, tool_set, tool_choice, exchanges, patches)
                    .await
            }
            ApiProtocol::OpenAiCompatible => {
                if let Some(tail) = tail {
                    append_followup_tail(self.protocol, &mut wire, tail);
                }
                if !exchanges.is_empty() {
                    tools::append_exchanges(self.protocol, &mut wire, exchanges);
                }
                self.openai(system, wire, tool_set, tool_choice, !exchanges.is_empty(), patches)
                    .await
            }
            ApiProtocol::Gemini => {
                if let Some(tail) = tail {
                    append_followup_tail(self.protocol, &mut wire, tail);
                }
                if !exchanges.is_empty() {
                    tools::append_exchanges(self.protocol, &mut wire, exchanges);
                }
                self.gemini(system, wire, tool_set, tool_choice, !exchanges.is_empty(), patches)
                    .await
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
        reply.map(|(_, turn, _)| turn.text).map_err(|(status, error)| {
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
        model.apply_capabilities(&mut payload, &known, ToolSet::None, ToolChoice::Auto, false);
        match model.post(&payload, false, false).await {
            Ok((_, turn, _)) => Some(turn.text),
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
        self.complete_group_turn(system, turns, context, ToolSet::None, ToolChoice::Auto, &[])
            .await
            .map(|(code, turn, usage)| (code, turn.text, usage))
    }

    pub(super) async fn complete_group_turn(
        &self,
        system: &str,
        turns: &[ChatTurnInput],
        context: &str,
        tool_set: ToolSet,
        tool_choice: ToolChoice,
        exchanges: &[ToolExchange],
    ) -> DetailedTurnReply {
        let has_images = turns.iter().any(message_flow::turn_has_images);
        if !has_images || self.accepts_vision() {
            let result = self
                .send_group_chat(system, turns, context, tool_set, tool_choice, exchanges)
                .await;
            if !has_images
                || !result
                    .as_ref()
                    .is_err_and(|(status, error)| self.record_vision_error(*status, error))
            {
                return result;
            }
        }
        // The group history already carries the caption or media marker.
        let mut text = turns.to_vec();
        for turn in &mut text {
            message_flow::clear_turn_images(turn);
        }
        self.send_group_chat(system, &text, context, tool_set, tool_choice, exchanges)
            .await
    }

    async fn send_group_chat(
        &self,
        system: &str,
        turns: &[ChatTurnInput],
        context: &str,
        tool_set: ToolSet,
        tool_choice: ToolChoice,
        exchanges: &[ToolExchange],
    ) -> DetailedTurnReply {
        let output_tokens: u32 = if tool_set != ToolSet::None || !exchanges.is_empty() {
            640
        } else {
            384
        };
        let reasoning_allowance = match self.effort {
            ReasoningEffort::Off => 0,
            ReasoningEffort::Low => 1_024,
            ReasoningEffort::Medium => 2_048,
            _ => 4_096,
        };
        let (mut wire, patches) = build_provider_turns_borrowed(
            self.protocol,
            turns,
            None,
            Some(context),
            !system.is_empty(),
        );
        let mut payload = match self.protocol {
            ApiProtocol::OpenAiCompatible => {
                if !exchanges.is_empty() {
                    tools::append_exchanges(self.protocol, &mut wire, exchanges);
                }
                json!({
                    "model": self.model,
                    "messages": openai_messages(system, wire),
                    "stream": false,
                    "max_tokens": output_tokens + reasoning_allowance,
                })
            }
            ApiProtocol::Anthropic => {
                let budget = self.effort.anthropic_budget_tokens();
                let mut body = anthropic_payload(
                    self.model,
                    system,
                    wire,
                    output_tokens + budget.unwrap_or_default(),
                );
                if !exchanges.is_empty() {
                    if let Some(messages) = body["messages"].as_array_mut() {
                        tools::append_exchanges(self.protocol, messages, exchanges);
                    }
                }
                if let Some(budget) = budget {
                    body["thinking"] = json!({"type":"enabled","budget_tokens":budget});
                }
                body
            }
            ApiProtocol::Gemini => {
                if !exchanges.is_empty() {
                    tools::append_exchanges(self.protocol, &mut wire, exchanges);
                }
                let mut body = gemini_payload(system, wire);
                let budget = self.effort.gemini_thinking_budget();
                body["generationConfig"] = json!({
                    "maxOutputTokens": output_tokens + budget as u32,
                    "thinkingConfig": {"thinkingBudget": budget},
                });
                body
            }
        };
        tools::apply_tool_config(self.protocol, &mut payload, tool_set, tool_choice);
        self.send_with_patches(payload, &patches, tool_set, tool_choice, !exchanges.is_empty())
            .await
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
            self.apply_capabilities(&mut payload, &known, ToolSet::None, ToolChoice::Auto, false);
        }
        match self.post(&payload, false, false).await {
            Ok((_, turn, _)) => Ok(turn.text),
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
        self.send(payload)
            .await
            .map(|(code, turn, _)| (code, turn.text))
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

    async fn send(&self, payload: Value) -> DetailedTurnReply {
        self.send_with_patches(payload, &[], ToolSet::None, ToolChoice::Auto, false)
            .await
    }

    async fn send_with_patches(
        &self,
        mut payload: Value,
        patches: &[ImagePatch<'_>],
        tool_set: ToolSet,
        tool_choice: ToolChoice,
        has_tool_history: bool,
    ) -> DetailedTurnReply {
        let key = capabilities::key(self.protocol, self.endpoint, self.model);
        let mut known = capabilities::known(key);
        let mut retries = 0;
        loop {
            self.apply_capabilities(&mut payload, &known, tool_set, tool_choice, has_tool_history);
            let stream = payload["stream"].as_bool() == Some(true);
            match self.post_with_patches(&payload, patches, stream, retries < MAX_RETRIES).await {
                Err(AttemptError::Rejected(error, rejection)) => {
                    if has_tool_history
                        && matches!(
                            rejection,
                            Rejection::Field(Feature::Tools)
                                | Rejection::StreamingField(Feature::Tools)
                        )
                    {
                        return Err(error);
                    }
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

    fn apply_capabilities(
        &self,
        payload: &mut Value,
        known: &[Rejection],
        tool_set: ToolSet,
        tool_choice: ToolChoice,
        has_tool_history: bool,
    ) {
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
        let streaming_for_tools = payload["stream"].as_bool() == Some(true);
        if !has_tool_history && Rejection::disables(known, Feature::Tools, streaming_for_tools) {
            if let Some(obj) = payload.as_object_mut() {
                obj.remove("tools");
                obj.remove("tool_choice");
                obj.remove("toolConfig");
            }
            if tool_set != ToolSet::None && tool_choice != ToolChoice::None {
                append_tool_fallback_hint(self.protocol, payload, tool_set);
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
        self.post_with_patches(payload, &[], stream_requested, may_retry).await
    }

    async fn post_with_patches(
        &self,
        payload: &Value,
        patches: &[ImagePatch<'_>],
        stream_requested: bool,
        may_retry: bool,
    ) -> Attempt {
        let client = chat_client()?;
        let url = if self.protocol == ApiProtocol::Gemini {
            std::borrow::Cow::Owned(self.endpoint.replace("{model}", self.model))
        } else {
            std::borrow::Cow::Borrowed(self.endpoint)
        };
        let body = request::serialize_payload(self.protocol, payload, patches)
            .map_err(|_| (0, "请求序列化失败".into()))?;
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
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body);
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
            if matches!(code, 400 | 422 | 501) && !html_error {
                if let Some(rejection) = capabilities::classify(self.protocol, payload, &raw) {
                    if code == 400
                        || matches!(
                            rejection,
                            Rejection::Field(Feature::Tools)
                                | Rejection::StreamingField(Feature::Tools)
                        )
                    {
                        return Err(AttemptError::Rejected(reply, rejection));
                    }
                }
            }
            return Err(reply.into());
        }
        let root = serde_json::from_slice(&body).map_err(|_| (code, "非有效 JSON 响应".into()))?;
        let turn = match self.protocol {
            ApiProtocol::OpenAiCompatible => extract_openai_turn(&root),
            ApiProtocol::Anthropic => extract_anthropic_turn(&root).ok_or(MISSING_REPLY_TEXT),
            ApiProtocol::Gemini => extract_gemini_turn(&root).ok_or(MISSING_REPLY_TEXT),
        }
        .map_err(|error| (code, error.to_owned()))?;
        let usage = extract_usage(self.protocol, &root);
        Ok((code, turn, usage))
    }

    async fn openai(
        &self,
        system_prompt: &str,
        wire_messages: Vec<Value>,
        tool_set: ToolSet,
        tool_choice: ToolChoice,
        has_tool_history: bool,
        patches: &[ImagePatch<'_>],
    ) -> DetailedTurnReply {
        let wire_messages = openai_messages(system_prompt, wire_messages);
        let stream = super::call::streaming() || self
            .reply_targets
            .is_some_and(|targets| !targets.is_empty());
        let mut payload =
            json!({"model": self.model, "messages": wire_messages, "stream": stream});
        tools::apply_tool_config(self.protocol, &mut payload, tool_set, tool_choice);
        self.send_with_patches(payload, patches, tool_set, tool_choice, has_tool_history)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn anthropic(
        &self,
        system_prompt: &str,
        wire_messages: Vec<Value>,
        tail: Option<&str>,
        tool_set: ToolSet,
        tool_choice: ToolChoice,
        exchanges: &[ToolExchange],
        patches: &[ImagePatch<'_>],
    ) -> DetailedTurnReply {
        let (model, effort) = (self.model, self.effort);

        let mut payload =
            anthropic_chat_payload(model, system_prompt, wire_messages, tail);
        if !exchanges.is_empty() {
            if let Some(messages) = payload["messages"].as_array_mut() {
                tools::append_exchanges(self.protocol, messages, exchanges);
            }
        }
        tools::apply_tool_config(self.protocol, &mut payload, tool_set, tool_choice);
        if let Some(budget) = effort.anthropic_budget_tokens() {
            payload["thinking"] = json!({
                "type": "enabled",
                "budget_tokens": budget
            });
            payload["max_tokens"] = json!(budget + 2048);
        }

        self.send_with_patches(payload, patches, tool_set, tool_choice, !exchanges.is_empty())
            .await
    }

    async fn gemini(
        &self,
        system_prompt: &str,
        contents: Vec<Value>,
        tool_set: ToolSet,
        tool_choice: ToolChoice,
        has_tool_history: bool,
        patches: &[ImagePatch<'_>],
    ) -> DetailedTurnReply {
        let effort = self.effort;

        let mut payload = gemini_payload(system_prompt, contents);
        tools::apply_tool_config(self.protocol, &mut payload, tool_set, tool_choice);
        payload["generationConfig"] =
            json!({"thinkingConfig": {"thinkingBudget": effort.gemini_thinking_budget()}});

        self.send_with_patches(payload, patches, tool_set, tool_choice, has_tool_history)
            .await
    }
}

pub(super) fn tool_fallback_hint(tool_set: ToolSet) -> Option<&'static str> {
    match tool_set {
        ToolSet::None => None,
        ToolSet::WebOnly => Some(
            "[[LUNA_TOOL_FALLBACK:当前模型不支持工具调用。需要联网查公开信息时可单发 [[WEB_SEARCH:公开实体与限定]]。]]",
        ),
        ToolSet::WebAndMemory => Some(
            "[[LUNA_TOOL_FALLBACK:当前模型不支持工具调用。需要联网查公开信息时可单发 [[WEB_SEARCH:公开实体与限定]]；需要核对本地旧聊原话时可单发 [[MEM_SEARCH:关键词]] 或 [[MEM_SEARCH:关键词|起始日期|结束日期]]。]]",
        ),
        ToolSet::WebAndGroupMemory => Some(
            "[[LUNA_TOOL_FALLBACK:当前模型不支持工具调用。需要联网查公开信息时可单发 [[WEB_SEARCH:公开实体与限定]]；需要核对本群旧聊原话时可单发 [[MEM_SEARCH:关键词]] 或 [[MEM_SEARCH:关键词|起始日期|结束日期]]。]]",
        ),
    }
}

/// Appends the legacy text-directive search fallback note to the final user turn
/// (Depth-0) only when native tools are rejected/disabled for this model, so the
/// static system prompt prefix and Prompt Cache remain untouched.
#[cfg(test)]
pub(super) fn apply_tools_rejection_for_test(
    protocol: ApiProtocol,
    payload: &mut Value,
    tool_set: ToolSet,
    tool_choice: ToolChoice,
    has_tool_history: bool,
) {
    let model = ChatModel {
        protocol,
        endpoint: "",
        model: "fixture",
        secret: "",
        effort: ReasoningEffort::Off,
        local_time: None,
        reply_targets: None,
        prompt_cache_key: None,
    };
    model.apply_capabilities(
        payload,
        &[Rejection::Field(Feature::Tools)],
        tool_set,
        tool_choice,
        has_tool_history,
    );
}

#[cfg(test)]
pub(super) fn append_tool_fallback_hint_for_test(
    protocol: ApiProtocol,
    payload: &mut Value,
    tool_set: ToolSet,
) {
    append_tool_fallback_hint(protocol, payload, tool_set);
}

fn append_tool_fallback_hint(protocol: ApiProtocol, payload: &mut Value, tool_set: ToolSet) {
    let Some(hint) = tool_fallback_hint(tool_set) else {
        return;
    };
    let marker = super::directives::TOOL_FALLBACK_TAG;
    match protocol {
        ApiProtocol::OpenAiCompatible | ApiProtocol::Anthropic => {
            let Some(messages) = payload.get_mut("messages").and_then(Value::as_array_mut) else {
                return;
            };
            let Some(last_user) = messages
                .iter_mut()
                .rev()
                .find(|msg| msg["role"].as_str() == Some("user"))
            else {
                return;
            };
            match last_user.get_mut("content") {
                Some(Value::String(text)) => {
                    if !text.contains(marker) {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(hint);
                    }
                }
                Some(Value::Array(parts)) => {
                    let already = parts.iter().any(|part| {
                        part["text"]
                            .as_str()
                            .is_some_and(|text| text.contains(marker))
                    });
                    if !already {
                        parts.push(json!({"type": "text", "text": hint}));
                    }
                }
                _ => {}
            }
        }
        ApiProtocol::Gemini => {
            let Some(contents) = payload.get_mut("contents").and_then(Value::as_array_mut) else {
                return;
            };
            let Some(last_user) = contents
                .iter_mut()
                .rev()
                .find(|msg| msg["role"].as_str() == Some("user"))
            else {
                return;
            };
            if let Some(parts) = last_user.get_mut("parts").and_then(Value::as_array_mut) {
                let already = parts.iter().any(|part| {
                    part["text"]
                        .as_str()
                        .is_some_and(|text| text.contains(marker))
                });
                if !already {
                    parts.push(json!({"text": hint}));
                }
            }
        }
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
                let finish = stream.finish_turn();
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
    match stream.finish_turn() {
        Ok(turn) => Ok((code, turn, stream.take_usage())),
        Err(StreamError::Incomplete) if !stream.has_content() => Err(AttemptError::Retry(
            (code, StreamError::Incomplete.message().into()),
            None,
        )),
        Err(error) => Err((code, error.message().into()).into()),
    }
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

#[cfg(test)]
mod tests;
