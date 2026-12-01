use std::sync::{Arc, OnceLock};
use std::time::Duration;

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
use crate::provider_endpoint::{dns_error_message, ProviderDns};

pub(super) type Reply = Result<(u16, String), (u16, String)>;

pub(super) struct ChatModel<'a> {
    pub protocol: ApiProtocol,
    pub endpoint: &'a str,
    pub model: &'a str,
    pub secret: &'a str,
    pub effort: ReasoningEffort,
    pub local_time: Option<&'a str>,
    pub reply_targets: Option<&'a ReplyTargets<'a>>,
}

impl ChatModel<'_> {
    pub async fn complete(
        &self,
        system: &str,
        turns: &[ChatTurnInput],
        context: Option<&str>,
    ) -> Reply {
        let wire_turns = build_provider_turns(self.protocol, turns, self.local_time, context);
        match self.protocol {
            ApiProtocol::OpenAiCompatible => self.openai(system, wire_turns).await,
            ApiProtocol::Anthropic => self.anthropic(system, wire_turns).await,
            ApiProtocol::Gemini => self.gemini(system, wire_turns).await,
        }
    }

    pub(super) async fn complete_json(
        &self,
        system: &str,
        input: &str,
        max_tokens: u32,
    ) -> Result<String, String> {
        let payload = match self.protocol {
            ApiProtocol::OpenAiCompatible => json!({"model":self.model,"messages":[
                {"role":"system","content":system},{"role":"user","content":input}
            ],"max_tokens":max_tokens,"stream":false}),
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
        };
        self.post(&payload, false)
            .await
            .map(|(_, reply)| reply)
            .map_err(|(status, _)| {
                if status == 0 {
                    "记忆整理网络请求失败".to_owned()
                } else {
                    format!("记忆整理请求失败（HTTP {status}）")
                }
            })
    }

    async fn post(&self, payload: &impl serde::Serialize, stream_requested: bool) -> Reply {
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
            (0, message.to_owned())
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
            let mut stream = OpenAiStream::new();
            let mut remaining = MAX_RESPONSE_BYTES as usize;
            while !stream.is_done() {
                let Some(chunk) = response
                    .chunk()
                    .await
                    .map_err(|_| (code, "读取响应失败".into()))?
                else {
                    break;
                };
                remaining = remaining
                    .checked_sub(chunk.len())
                    .ok_or_else(|| (code, "响应体积超出 2 MiB 限制".into()))?;
                stream
                    .push(&chunk)
                    .map_err(|error| (code, error.message().into()))?;
            }
            return stream
                .finish()
                .map(|reply| (code, reply))
                .map_err(|error| (code, error.message().into()));
        }
        let success = status.is_success();
        let html_error = !success && is_html_content_type(content_type);
        let limit = if success {
            MAX_RESPONSE_BYTES
        } else {
            MAX_ERROR_RESPONSE_BYTES
        } as usize;
        // Chunk the response to enforce the limit even without Content-Length.
        let content_length = response.content_length();
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| (code, "读取响应失败".into()))?
        {
            let remaining = limit - body.len();
            if success && chunk.len() > remaining {
                return Err((code, "响应体积超出 2 MiB 限制".into()));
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
            let (summary, detail) = upstream_status_message(
                code,
                &String::from_utf8_lossy(&body),
                self.secret,
                html_error,
            );
            return Err((code, format!("{summary}：{detail}")));
        }
        let root = serde_json::from_slice(&body).map_err(|_| (code, "非有效 JSON 响应".into()))?;
        let text = match self.protocol {
            ApiProtocol::OpenAiCompatible => extract_openai_reply(&root),
            ApiProtocol::Anthropic => extract_anthropic_reply(&root).ok_or(MISSING_REPLY_TEXT),
            ApiProtocol::Gemini => extract_gemini_reply(&root).ok_or(MISSING_REPLY_TEXT),
        }
        .map_err(|error| (code, error.into()))?;
        Ok((code, text))
    }

    async fn openai(&self, system_prompt: &str, wire_messages: Vec<Value>) -> Reply {
        let (model, effort) = (self.model, self.effort);
        let wire_messages = openai_messages(system_prompt, wire_messages);

        // Some compatible providers reject newer levels or the optional controls.
        let preferred = Some(effort.openai_wire_value());
        let attempt_values: &[Option<&str>] = match effort {
            ReasoningEffort::XHigh | ReasoningEffort::Max => &[preferred, Some("high"), None],
            _ => &[preferred, None],
        };
        let mut stream = self
            .reply_targets
            .is_some_and(|targets| !targets.is_empty());
        let mut payload = serde_json::Map::from_iter([
            ("model".to_string(), Value::String(model.to_string())),
            ("messages".to_string(), Value::Array(wire_messages)),
            ("stream".to_string(), Value::Bool(stream)),
        ]);
        let mut attempt = 0;
        let mut rejected_efforts = [false; 3];
        loop {
            if !stream && rejected_efforts[attempt] {
                attempt += 1;
                continue;
            }
            if let Some(val) = attempt_values[attempt] {
                payload.insert("reasoning_effort".to_string(), json!(val));
                if matches!(effort, ReasoningEffort::Off) {
                    payload.insert("enable_thinking".to_string(), Value::Bool(false));
                }
            } else {
                payload.remove("reasoning_effort");
                payload.remove("enable_thinking");
            }
            match self.post(&payload, stream).await {
                Err((400, detail)) if attempt + 1 < attempt_values.len() => {
                    if stream {
                        rejected_efforts[attempt] = rejects_reasoning_control(&detail);
                    }
                    attempt += 1;
                }
                Err((400 | 415 | 422 | 501, _)) if stream => {
                    stream = false;
                    payload.insert("stream".to_string(), Value::Bool(false));
                    // An ambiguous 400 can be specific to SSE. JSON keeps the
                    // provider preference order among the unconfirmed options.
                    attempt = 0;
                }
                reply => return reply,
            }
        }
    }

    async fn anthropic(&self, system_prompt: &str, wire_messages: Vec<Value>) -> Reply {
        let (model, effort) = (self.model, self.effort);

        let mut payload = anthropic_payload(model, system_prompt, wire_messages, 4096);
        if let Some(budget) = effort.anthropic_budget_tokens() {
            payload["thinking"] = json!({
                "type": "enabled",
                "budget_tokens": budget
            });
            payload["max_tokens"] = json!(budget + 2048);
        }

        self.post(&payload, false).await
    }

    async fn gemini(&self, system_prompt: &str, contents: Vec<Value>) -> Reply {
        let effort = self.effort;

        let mut payload = gemini_payload(system_prompt, contents);
        payload["generationConfig"] =
            json!({"thinkingConfig": {"thinkingBudget": effort.gemini_thinking_budget()}});

        self.post(&payload, false).await
    }
}

fn openai_messages(system: &str, mut turns: Vec<Value>) -> Vec<Value> {
    if !system.is_empty() {
        turns.insert(0, json!({"role":"system","content":system}));
    }
    turns
}

fn anthropic_payload(model: &str, system: &str, turns: Vec<Value>, limit: u32) -> Value {
    let mut payload = json!({"model":model,"max_tokens":limit,"messages":turns});
    if !system.is_empty() {
        payload["system"] = json!(system);
    }
    payload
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
    wire.truncate(historical);
    let prefix = match protocol {
        ApiProtocol::OpenAiCompatible => Value::Array(openai_messages(system, wire)),
        ApiProtocol::Anthropic => anthropic_payload("fixture", system, wire, 4096),
        ApiProtocol::Gemini => gemini_payload(system, wire),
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

fn rejects_reasoning_control(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();
    let words = lower.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'));
    if lower.contains("流式")
        || words
            .clone()
            .any(|word| matches!(word, "stream" | "streaming" | "streamed" | "sse"))
        || !words
            .clone()
            .any(|word| matches!(word, "reasoning_effort" | "enable_thinking"))
    {
        return false;
    }
    words.clone().any(|word| {
        matches!(
            word,
            "unsupported" | "invalid" | "unknown" | "unrecognized" | "unexpected"
        )
    }) || ["not supported", "not allowed", "不支持", "不允许", "无效"]
        .iter()
        .any(|phrase| lower.contains(phrase))
}

fn chat_client() -> Result<&'static Client, (u16, String)> {
    static CLIENT: OnceLock<Result<Client, reqwest::Error>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .user_agent("Luna-Android/1.0")
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .dns_resolver(Arc::new(ProviderDns))
                .connect_timeout(Duration::from_secs(10))
                .read_timeout(Duration::from_secs(60))
                .timeout(Duration::from_secs(90))
                .build()
        })
        .as_ref()
        .map_err(|_| (0, "无法初始化网络连接".into()))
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
                    _ => match &mut message["content"] {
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

    async fn provider_exchange(
        responses: Vec<Vec<u8>>,
        effort: ReasoningEffort,
        streaming: bool,
        secret: &str,
    ) -> (Reply, Vec<Value>) {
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
                requests.push(serde_json::from_slice(&payload).unwrap());
                reader.get_mut().write_all(&wire).await.unwrap();
            }
            requests
        });
        let turns = [ChatTurnInput {
            reply_targets: Some(vec![ReplyTargetInput {
                message_id: "msg_1".into(),
                after_bytes: 2,
                photo_index: None,
            }]),
            ..text_turn("user", "hi")
        }];
        let targets = ReplyTargets::new(&turns, None);
        let model = ChatModel {
            protocol: ApiProtocol::OpenAiCompatible,
            endpoint: &endpoint,
            model: "fixture",
            secret,
            effort,
            local_time: None,
            reply_targets: streaming.then_some(&targets),
        };
        let (reply, requests) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(model.complete("", &turns, None), server)
        })
        .await
        .expect("provider fixture did not receive its scripted requests");
        (reply, requests.unwrap())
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
    async fn all_400_fallback_removes_rejected_controls_but_keeps_ambiguous_efforts() {
        let (result, requests) = provider_exchange(
            vec![
                response(
                    400,
                    &[br#"{"error":{"message":"Invalid reasoning_effort: xhigh"}}"#],
                ),
                response(400, &[b"Bad request"]),
                response(400, &[b"Bad request"]),
                response(200, &[JSON_REPLY]),
            ],
            ReasoningEffort::XHigh,
            true,
            "",
        )
        .await;
        assert_eq!(result, Ok((200, "reply".into())));
        assert_eq!(
            modes(&requests),
            [
                (true, Some("xhigh")),
                (true, Some("high")),
                (true, None),
                (false, Some("high"))
            ]
        );
    }

    #[tokio::test]
    async fn ambiguous_rejections_do_not_discard_the_preferred_json_effort() {
        for (status, message) in [(400, &b"Bad request"[..]), (422, &b"No SSE"[..])] {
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
    async fn omitting_off_effort_drops_both_controls_in_json_fallback() {
        let (result, requests) = provider_exchange(
            vec![
                response(400, &[b"Unknown parameter: enable_thinking"]),
                response(400, &[b"Bad request"]),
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
            [(true, Some("none")), (true, None), (false, None)]
        );
        assert_eq!(requests[0]["enable_thinking"], false);
        assert!(requests[1..]
            .iter()
            .all(|request| request.get("enable_thinking").is_none()
                && request.get("reasoning_effort").is_none()));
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
                _ => assert!(first[1]["content"]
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
            if protocol == ApiProtocol::Gemini {
                assert_eq!(
                    timed[2]["parts"],
                    json!([{"text": "现在几点？"}, {"text": NOTE}])
                );
            } else {
                assert_eq!(timed[2]["content"], format!("现在几点？\n\n{NOTE}"));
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
                _ => {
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
                base64_data: "dGVzdA==".into()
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
                {"index":1,"turns_back":0,"image":1}, {"index":2,"turns_back":0,"excerpt":"第一句"},
                {"index":3,"turns_back":0,"image":2}, {"index":4,"turns_back":0,"excerpt":"第二句"}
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
        assert_eq!(targets.resolve(3), Some("second-photo"));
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
}
