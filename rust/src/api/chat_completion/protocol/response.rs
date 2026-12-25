use super::{ApiProtocol, ModelTurn, NativeToolCall, PromptUsage, StreamError, Value};
use super::tools::parse_tool_arguments;

pub(super) const MISSING_REPLY_TEXT: &str = "未能从上游响应解析回复文本";

fn join_text_parts(parts: &[Value], include: impl Fn(&Value) -> bool) -> Option<String> {
    let joined = parts
        .iter()
        .filter(|p| include(p))
        .filter_map(|p| p.get("text").and_then(Value::as_str))
        .collect::<Vec<&str>>()
        .join("\n");
    let trimmed = joined.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

pub(super) fn extract_openai_turn(root: &Value) -> Result<ModelTurn, &'static str> {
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
    let text = msg
        .get("content")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            msg.get("content")
                .and_then(Value::as_array)
                .and_then(|parts| {
                    join_text_parts(parts, |p| {
                        super::super::openai_stream::visible_text_part(p["type"].as_str())
                    })
                })
        })
        .unwrap_or_default();
    let (tool_calls, raw_tool_calls) = extract_openai_tool_calls(msg);
    if !tool_calls.is_empty() {
        let mut assistant_turn = msg.clone();
        if let Some(map) = assistant_turn.as_object_mut() {
            map.entry("role").or_insert_with(|| serde_json::json!("assistant"));
            map.insert("tool_calls".to_owned(), Value::Array(raw_tool_calls));
        }
        return Ok(ModelTurn {
            text,
            tool_calls,
            raw_assistant_turn: Some(assistant_turn),
        });
    }
    if !text.is_empty() {
        return Ok(ModelTurn::text_only(text));
    }
    Err("模型返回内容为空")
}

fn extract_openai_tool_calls(msg: &Value) -> (Vec<NativeToolCall>, Vec<Value>) {
    let mut calls = Vec::new();
    let mut raw_calls = Vec::new();
    for (index, item) in msg
        .get("tool_calls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let Some(function) = item.get("function") else {
            continue;
        };
        let Some(name) = function
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("call_{index}"));
        let arguments = function
            .get("arguments")
            .map(parse_tool_arguments)
            .unwrap_or_else(|| serde_json::json!({}));
        let mut raw_item = item.clone();
        if let Some(map) = raw_item.as_object_mut() {
            map.insert("id".to_owned(), Value::String(id.clone()));
        }
        raw_calls.push(raw_item);
        calls.push(NativeToolCall {
            id,
            provider_id: None,
            name: name.to_owned(),
            arguments,
        });
    }
    (calls, raw_calls)
}

#[cfg(test)]
pub(super) fn extract_openai_reply(root: &Value) -> Result<String, &'static str> {
    let turn = extract_openai_turn(root)?;
    if turn.text.is_empty() {
        Err("模型返回内容为空")
    } else {
        Ok(turn.text)
    }
}

pub(super) fn extract_anthropic_turn(root: &Value) -> Option<ModelTurn> {
    let parts = root.get("content")?.as_array()?;
    let text = join_text_parts(parts, |p| {
        p.get("type").and_then(Value::as_str) == Some("text")
    })
    .unwrap_or_default();
    let mut tool_calls = Vec::new();
    let mut kept_parts = Vec::with_capacity(parts.len());
    for (index, part) in parts.iter().enumerate() {
        if part.get("type").and_then(Value::as_str) != Some("tool_use") {
            kept_parts.push(part.clone());
            continue;
        }
        let Some(name) = part
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let id = part
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("toolu_{index}"));
        let arguments = part
            .get("input")
            .map(parse_tool_arguments)
            .unwrap_or_else(|| serde_json::json!({}));
        let mut raw_part = part.clone();
        if let Some(map) = raw_part.as_object_mut() {
            map.insert("id".to_owned(), Value::String(id.clone()));
        }
        kept_parts.push(raw_part);
        tool_calls.push(NativeToolCall {
            id,
            provider_id: None,
            name: name.to_owned(),
            arguments,
        });
    }
    if !tool_calls.is_empty() {
        return Some(ModelTurn {
            text,
            tool_calls,
            raw_assistant_turn: Some(serde_json::json!({
                "role": "assistant",
                "content": kept_parts,
            })),
        });
    }
    (!text.is_empty()).then(|| ModelTurn::text_only(text))
}

pub(super) fn extract_usage(protocol: ApiProtocol, root: &Value) -> Option<PromptUsage> {
    match protocol {
        ApiProtocol::OpenAiCompatible => PromptUsage::openai(&root["usage"]),
        ApiProtocol::Anthropic => {
            let usage = root.get("usage")?;
            let read = usage["cache_read_input_tokens"].as_u64();
            let created = usage["cache_creation_input_tokens"].as_u64().unwrap_or(0);
            let input = usage["input_tokens"]
                .as_u64()?
                .checked_add(read.unwrap_or(0))?
                .checked_add(created)?;
            PromptUsage::new(input, read)
        }
        ApiProtocol::Gemini => {
            let meta = root.get("usageMetadata")?;
            PromptUsage::new(
                meta["promptTokenCount"].as_u64()?,
                meta["cachedContentTokenCount"].as_u64(),
            )
        }
    }
}

pub(super) fn extract_gemini_turn(root: &Value) -> Option<ModelTurn> {
    let content = root
        .get("candidates")?
        .as_array()?
        .first()?
        .get("content")?;
    let parts = content.get("parts")?.as_array()?;
    let text = join_text_parts(parts, |p| {
        p.get("thought").and_then(Value::as_bool) != Some(true)
    })
    .unwrap_or_default();
    let mut tool_calls = Vec::new();
    let mut kept_parts = Vec::with_capacity(parts.len());
    for (index, part) in parts.iter().enumerate() {
        let Some(call) = part.get("functionCall") else {
            kept_parts.push(part.clone());
            continue;
        };
        let Some(name) = call
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let provider_id = call
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        let id = provider_id
            .clone()
            .unwrap_or_else(|| format!("gemini_call_{index}"));
        let arguments = call
            .get("args")
            .map(parse_tool_arguments)
            .unwrap_or_else(|| serde_json::json!({}));
        kept_parts.push(part.clone());
        tool_calls.push(NativeToolCall {
            id,
            provider_id,
            name: name.to_owned(),
            arguments,
        });
    }
    if !tool_calls.is_empty() {
        let mut assistant_turn = content.clone();
        if let Some(map) = assistant_turn.as_object_mut() {
            map.entry("role").or_insert_with(|| serde_json::json!("model"));
            map.insert("parts".to_owned(), Value::Array(kept_parts));
        }
        return Some(ModelTurn {
            text,
            tool_calls,
            raw_assistant_turn: Some(assistant_turn),
        });
    }
    (!text.is_empty()).then(|| ModelTurn::text_only(text))
}
