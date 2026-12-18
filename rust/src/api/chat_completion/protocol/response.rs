use super::{ApiProtocol, PromptUsage, StreamError, Value};

pub(super) const MISSING_REPLY_TEXT: &str = "未能从上游响应解析回复文本";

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
    if let Some(text) = msg.get("content").and_then(Value::as_str) {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    if let Some(parts) = msg.get("content").and_then(Value::as_array) {
        let joined: String = parts
            .iter()
            .filter(|p| super::super::openai_stream::visible_text_part(p["type"].as_str()))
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

pub(super) fn extract_anthropic_reply(root: &Value) -> Option<String> {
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
