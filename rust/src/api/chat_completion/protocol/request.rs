use super::*;

pub(super) fn openai_messages(system: &str, mut turns: Vec<Value>) -> Vec<Value> {
    if !system.is_empty() {
        turns.insert(0, json!({"role":"system","content":system}));
    }
    turns
}

pub(super) fn anthropic_payload(model: &str, system: &str, mut turns: Vec<Value>, limit: u32) -> Value {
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
        payload["system"] = json!([{"type":"text","text":system,"cache_control":{"type":"ephemeral"}}]);
    }
    payload
}

pub(super) fn anthropic_chat_payload(
    model: &str,
    system: &str,
    wire: Vec<Value>,
    tail: Option<&str>,
) -> Value {
    let mut payload = anthropic_payload(model, system, wire, ANTHROPIC_CHAT_TOKENS);
    if let Some(tail) = tail {
        // Add the volatile tail after applying the normal history cache breakpoint.
        payload["messages"]
            .as_array_mut()
            .expect("messages array")
            .push(json!({"role":"user","content":[{"type":"text","text":tail}]}));
    }
    payload
}

pub(super) fn strip_anthropic_cache(payload: &mut Value) {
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

pub(super) fn gemini_payload(system: &str, turns: Vec<Value>) -> Value {
    let mut payload = json!({"contents":turns});
    if !system.is_empty() {
        payload["systemInstruction"] = json!({"parts":[{"text":system}]});
    }
    payload
}

pub(super) fn append_followup_tail(protocol: ApiProtocol, wire: &mut Vec<Value>, tail: &str) {
    wire.push(match protocol {
        ApiProtocol::Gemini => json!({"role":"user","parts":[{"text":tail}]}),
        _ => json!({"role":"user","content":tail}),
    });
}

pub(super) fn build_provider_turns(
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

pub(in crate::api::chat_completion) fn build_openai_message(turn: &ChatTurnInput, content: &str) -> Value {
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

pub(in crate::api::chat_completion) fn build_anthropic_message(turn: &ChatTurnInput, content: &str) -> Value {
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

pub(in crate::api::chat_completion) fn build_gemini_content(turn: &ChatTurnInput, content: &str) -> Value {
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
