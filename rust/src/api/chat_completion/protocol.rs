use std::sync::{Arc, OnceLock};
use std::time::Duration;

use reqwest::{header::HeaderValue, Client};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::{
    ai_reply_quote::{ModelReply, ReplyBuffer, ReplyTargets},
    directives::local_time_note,
    openai_stream::OpenAiStream,
    reply_quote, ChatTurnInput,
};
use crate::api::provider_config::{
    upstream_status_message, ApiProtocol, ReasoningEffort, MAX_ERROR_RESPONSE_BYTES,
    MAX_RESPONSE_BYTES,
};
use crate::provider_endpoint::{dns_error_message, ProviderDns};

pub(super) type Reply = Result<(u16, ModelReply), (u16, String)>;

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
        let (payload, extract): (Value, fn(&Value) -> Option<String>) = match self.protocol {
            ApiProtocol::OpenAiCompatible => (
                json!({"model":self.model,"messages":[
                {"role":"system","content":system},{"role":"user","content":input}
            ],"max_tokens":max_tokens,"stream":false}),
                extract_openai_reply,
            ),
            ApiProtocol::Anthropic => (
                anthropic_payload(
                    self.model,
                    system,
                    vec![json!({"role":"user","content":input})],
                    max_tokens,
                ),
                extract_anthropic_reply,
            ),
            ApiProtocol::Gemini => {
                let mut payload = gemini_payload(
                    system,
                    vec![json!({"role":"user","parts":[{"text":input}]})],
                );
                payload["generationConfig"] = json!({"maxOutputTokens":max_tokens});
                (payload, extract_gemini_reply)
            }
        };
        self.post(&payload, extract, false)
            .await
            .map(|(_, reply)| reply.text)
            .map_err(|(status, _)| {
                if status == 0 {
                    "记忆整理网络请求失败".to_owned()
                } else {
                    format!("记忆整理请求失败（HTTP {status}）")
                }
            })
    }

    async fn post(
        &self,
        payload: &impl serde::Serialize,
        extract: fn(&Value) -> Option<String>,
        stream_requested: bool,
    ) -> Reply {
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
        let event_stream = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("text/event-stream"));
        if status.is_success() && event_stream && self.protocol == ApiProtocol::OpenAiCompatible {
            let bad_stream = || (code, "上游流式回复不完整或无法解析".to_string());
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
                stream.push(&chunk).map_err(|_| bad_stream())?;
            }
            return stream
                .finish()
                .map(|reply| (code, reply))
                .map_err(|_| bad_stream());
        }
        let limit = if status.is_success() {
            MAX_RESPONSE_BYTES
        } else {
            MAX_ERROR_RESPONSE_BYTES
        } as usize;
        // Chunk the response to enforce the limit even without Content-Length.
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| (code, "读取响应失败".into()))?
        {
            if chunk.len() > limit - body.len() {
                if status.is_success() {
                    return Err((code, "响应体积超出 2 MiB 限制".into()));
                }
                body.clear();
                break;
            }
            body.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            let (summary, detail) =
                upstream_status_message(code, &String::from_utf8_lossy(&body), self.secret);
            return Err((code, format!("{summary}：{detail}")));
        }
        let root = serde_json::from_slice(&body).map_err(|_| (code, "非有效 JSON 响应".into()))?;
        let text = extract(&root).ok_or((code, "未能从上游响应解析回复文本".into()))?;
        let mut buffer = ReplyBuffer::new();
        buffer.push(&text);
        Ok((code, buffer.finish()))
    }

    async fn openai(&self, system_prompt: &str, wire_messages: Vec<Value>) -> Reply {
        let (model, effort) = (self.model, self.effort);
        let wire_messages = openai_messages(system_prompt, wire_messages);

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
        let streaming = self
            .reply_targets
            .is_some_and(|targets| !targets.is_empty());
        let modes: &[bool] = if streaming { &[true, false] } else { &[false] };
        for &stream in modes {
            payload.insert("stream".to_string(), Value::Bool(stream));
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
                match self.post(&payload, extract_openai_reply, stream).await {
                    Ok(reply) => return Ok(reply),
                    Err((400, _)) if idx + 1 < attempt_values.len() => continue,
                    Err((400 | 415 | 422 | 501, _)) if stream => break,
                    Err(error) => return Err(error),
                }
            }
        }
        unreachable!("the final JSON mode always returns a result")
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

        self.post(&payload, extract_anthropic_reply, false).await
    }

    async fn gemini(&self, system_prompt: &str, contents: Vec<Value>) -> Reply {
        let effort = self.effort;

        let mut payload = gemini_payload(system_prompt, contents);
        payload["generationConfig"] =
            json!({"thinkingConfig": {"thinkingBudget": effort.gemini_thinking_budget()}});

        self.post(&payload, extract_gemini_reply, false).await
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
    let mut encoded: Vec<Value> = turns
        .iter()
        .map(|turn| {
            let content = reply_quote::annotate(turn, std::iter::empty());
            encode(turn, &content)
        })
        .collect();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::chat_completion::ChatImageInput;

    const PROTOCOLS: [ApiProtocol; 3] = [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::Anthropic,
        ApiProtocol::Gemini,
    ];
    const DEVICE_TIME: &str = "2026-11-30T08:15:00+05:45";
    const NOTE: &str = "[[LOCAL_TIME:2026-11-30T08:15:00+05:45]]";

    fn text_turn(role: &str, content: &str) -> ChatTurnInput {
        ChatTurnInput {
            reply_quotes: None,
            reply_targets: None,
            role: role.into(),
            content: content.into(),
            images: Vec::new(),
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
        let targets = ReplyTargets::new(&turns);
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
