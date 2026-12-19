use super::{ApiProtocol, PromptUsage, StreamError, Value};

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

pub(super) fn extract_openai_reply(root: &Value) -> Result<String, &'static str> {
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
    if let Some(text) = msg
        .get("content")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(text.to_string());
    }
    if let Some(text) = msg
        .get("content")
        .and_then(Value::as_array)
        .and_then(|parts| {
            join_text_parts(parts, |p| {
                super::super::openai_stream::visible_text_part(p["type"].as_str())
            })
        })
    {
        return Ok(text);
    }
    Err("模型返回内容为空")
}

pub(super) fn extract_anthropic_reply(root: &Value) -> Option<String> {
    let parts = root.get("content")?.as_array()?;
    join_text_parts(parts, |p| p.get("type").and_then(Value::as_str) == Some("text"))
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

pub(super) fn extract_gemini_reply(root: &Value) -> Option<String> {
    let parts = root
        .get("candidates")?
        .as_array()?
        .first()?
        .get("content")?
        .get("parts")?
        .as_array()?;
    join_text_parts(parts, |p| {
        p.get("thought").and_then(Value::as_bool) != Some(true)
    })
}
