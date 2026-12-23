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

pub(super) struct ImagePatch<'a> {
    pub(super) turn_index: usize,
    pub(super) part_index: usize,
    pub(super) mime_type: &'a str,
    pub(super) base64_data: &'a str,
}

struct DataUrlDisplay<'a>(&'a str, &'a str);

impl std::fmt::Display for DataUrlDisplay<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("data:")?;
        f.write_str(self.0)?;
        f.write_str(";base64,")?;
        f.write_str(self.1)
    }
}

fn annotate_turn(
    turn: &ChatTurnInput,
    previous: &mut Option<crate::chat_time::MessageTime>,
) -> String {
    let mut start = 0;
    let times = turn.message_times.as_deref().unwrap_or_default();
    if times.is_empty() {
        *previous = None;
    }
    // Insert explicit [[BUBBLE]] boundaries only when a coalesced turn mixes
    // multiple bubbles AND at least one bubble contains an internal newline
    // (where a bare `\n` separator would otherwise blur bubble boundaries).
    let needs_bubble_boundary = times.len() >= 2 && {
        let mut cursor = 0usize;
        let mut non_empty = 0usize;
        let mut has_multiline_bubble = false;
        for bubble in times {
            let end = bubble.after_bytes as usize;
            if let Some(slice) = turn.content.get(cursor..end) {
                let text = slice.trim_matches('\n');
                if !text.is_empty() {
                    non_empty += 1;
                    if text.contains('\n') {
                        has_multiline_bubble = true;
                    }
                }
            }
            cursor = end;
        }
        non_empty >= 2 && has_multiline_bubble
    };
    let mut notes = Vec::new();
    for (index, bubble) in times.iter().enumerate() {
        let before = start;
        let end = bubble.after_bytes as usize;
        start = end;
        let current = parse_message_time(bubble.sent_at.as_deref());
        let gap = MessageGap::between(*previous, current);
        *previous = current;
        if let Some(gap) = gap.filter(|gap| gap.is_break(CHAT_SEPARATOR_GAP)) {
            notes.push((before, history_time_note(gap.current)));
            continue;
        }
        if needs_bubble_boundary && index > 0 {
            let prev_end = times[index - 1].after_bytes as usize;
            let prev_start = index
                .checked_sub(2)
                .map_or(0, |i| times[i].after_bytes as usize);
            let prev_non_empty = turn
                .content
                .get(prev_start..prev_end)
                .is_some_and(|s| !s.trim().is_empty());
            let curr_non_empty = turn
                .content
                .get(before..end)
                .is_some_and(|s| !s.trim().is_empty());
            let has_quote_at_boundary = turn
                .reply_quotes
                .as_deref()
                .is_some_and(|quotes| quotes.iter().any(|q| q.after_bytes as usize == before));
            if prev_non_empty && curr_non_empty && !has_quote_at_boundary {
                notes.push((before, super::super::directives::BUBBLE_SEPARATOR.to_owned()));
            }
        }
    }
    reply_quote::annotate(turn, notes.into_iter()).into_owned()
}

fn push_image_patch<'a>(
    patches: &mut Vec<ImagePatch<'a>>,
    turn_index: usize,
    part_index: usize,
    img: &'a crate::api::chat_completion::ChatImageInput,
) {
    patches.push(ImagePatch {
        turn_index,
        part_index,
        mime_type: &img.mime_type,
        base64_data: &img.base64_data,
    });
}

/// Build provider turns without copying multi-MB base64 image payloads into `Value`.
/// Returned patches carry borrowed references into `turns` to be spliced during serialization.
pub(super) fn build_provider_turns_borrowed<'a>(
    protocol: ApiProtocol,
    turns: &'a [ChatTurnInput],
    local_time: Option<&str>,
    context: Option<&str>,
    system_present: bool,
) -> (Vec<Value>, Vec<ImagePatch<'a>>) {
    let mut encoded = Vec::with_capacity(turns.len());
    let mut patches = Vec::new();
    let mut previous = None;
    let index_offset = usize::from(protocol == ApiProtocol::OpenAiCompatible && system_present);
    for (turn_pos, turn) in turns.iter().enumerate() {
        let content = annotate_turn(turn, &mut previous);
        let role = match (protocol, turn.role.as_str()) {
            (_, "assistant" | "model") if protocol == ApiProtocol::Gemini => "model",
            (_, "assistant" | "model") => "assistant",
            (ApiProtocol::OpenAiCompatible, "system") => "system",
            _ => "user",
        };
        if turn.images.is_empty() || role != "user" {
            encoded.push(match protocol {
                ApiProtocol::Gemini => build_gemini_content(turn, &content),
                ApiProtocol::Anthropic => build_anthropic_message(turn, &content),
                ApiProtocol::OpenAiCompatible => build_openai_message(turn, &content),
            });
            continue;
        }
        let turn_index = turn_pos + index_offset;
        let mut parts: Vec<Value> = Vec::with_capacity(turn.images.len() + 1);
        let has_text = !content.trim().is_empty();
        if has_text && protocol != ApiProtocol::Anthropic {
            parts.push(match protocol {
                ApiProtocol::OpenAiCompatible => json!({"type": "text", "text": content}),
                ApiProtocol::Gemini => json!({"text": content}),
                ApiProtocol::Anthropic => unreachable!(),
            });
        }
        for img in &turn.images {
            push_image_patch(&mut patches, turn_index, parts.len(), img);
            parts.push(match protocol {
                ApiProtocol::OpenAiCompatible => {
                    json!({"type": "image_url", "image_url": {"url": "", "detail": "auto"}})
                }
                ApiProtocol::Anthropic => json!({
                    "type": "image",
                    "source": {"type": "base64", "media_type": img.mime_type, "data": ""}
                }),
                ApiProtocol::Gemini => {
                    json!({"inline_data": {"mime_type": img.mime_type, "data": ""}})
                }
            });
        }
        if has_text && protocol == ApiProtocol::Anthropic {
            parts.push(json!({"type": "text", "text": content}));
        }
        let key = if protocol == ApiProtocol::Gemini { "parts" } else { "content" };
        encoded.push(json!({"role": role, key: parts}));
    }
    append_tail_notes(protocol, turns, &mut encoded, local_time, context);
    (encoded, patches)
}

pub(super) fn serialize_payload(
    protocol: ApiProtocol,
    payload: &Value,
    patches: &[ImagePatch<'_>],
) -> Result<Vec<u8>, serde_json::Error> {
    if patches.is_empty() {
        return serde_json::to_vec(payload);
    }
    let approx_b64: usize = patches
        .iter()
        .map(|p| p.base64_data.len() + p.mime_type.len() + 16)
        .sum();
    let mut buf = Vec::with_capacity(approx_b64 + 1024);
    let mut ser = serde_json::Serializer::new(&mut buf);
    let list_key = if protocol == ApiProtocol::Gemini { "contents" } else { "messages" };
    PatchedMap::new(payload, list_key, |v| {
        v.as_array()
            .map(|items| PatchedTurns { protocol, items, patches })
    })
    .serialize(&mut ser)?;
    Ok(buf)
}

use serde::Serialize;

/// Serializes a JSON object while lazily substituting one key's value without cloning.
struct PatchedMap<'a, F, T> {
    value: &'a Value,
    target_key: &'static str,
    replacement: F,
    _marker: std::marker::PhantomData<T>,
}

impl<'a, F, T> PatchedMap<'a, F, T>
where
    F: Fn(&'a Value) -> Option<T>,
    T: Serialize,
{
    fn new(value: &'a Value, target_key: &'static str, replacement: F) -> Self {
        Self {
            value,
            target_key,
            replacement,
            _marker: std::marker::PhantomData,
        }
    }
}

impl<'a, F, T> Serialize for PatchedMap<'a, F, T>
where
    F: Fn(&'a Value) -> Option<T>,
    T: Serialize,
{
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let Some(map) = self.value.as_object() else {
            return self.value.serialize(serializer);
        };
        let mut s = serializer.serialize_map(Some(map.len()))?;
        for (k, v) in map {
            if k == self.target_key {
                if let Some(patched) = (self.replacement)(v) {
                    s.serialize_entry(k, &patched)?;
                    continue;
                }
            }
            s.serialize_entry(k, v)?;
        }
        s.end()
    }
}

struct PatchedTurns<'a> {
    protocol: ApiProtocol,
    items: &'a [Value],
    patches: &'a [ImagePatch<'a>],
}

impl Serialize for PatchedTurns<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let parts_key = if self.protocol == ApiProtocol::Gemini { "parts" } else { "content" };
        let mut seq = serializer.serialize_seq(Some(self.items.len()))?;
        let mut cursor = 0usize;
        for (turn_index, item) in self.items.iter().enumerate() {
            let start = cursor;
            while cursor < self.patches.len() && self.patches[cursor].turn_index == turn_index {
                cursor += 1;
            }
            if start == cursor {
                seq.serialize_element(item)?;
            } else {
                let slice = &self.patches[start..cursor];
                let protocol = self.protocol;
                seq.serialize_element(&PatchedMap::new(item, parts_key, move |v| {
                    v.as_array().map(|parts| PatchedParts { protocol, parts, patches: slice })
                }))?;
            }
        }
        seq.end()
    }
}

struct PatchedParts<'a> {
    protocol: ApiProtocol,
    parts: &'a [Value],
    patches: &'a [ImagePatch<'a>],
}

impl Serialize for PatchedParts<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let (outer_key, inner_key, is_data_url) = match self.protocol {
            ApiProtocol::OpenAiCompatible => ("image_url", "url", true),
            ApiProtocol::Anthropic => ("source", "data", false),
            ApiProtocol::Gemini => ("inline_data", "data", false),
        };
        let mut seq = serializer.serialize_seq(Some(self.parts.len()))?;
        let mut cursor = 0usize;
        for (part_index, part) in self.parts.iter().enumerate() {
            if cursor < self.patches.len() && self.patches[cursor].part_index == part_index {
                let patch = &self.patches[cursor];
                seq.serialize_element(&PatchedMap::new(part, outer_key, move |v| {
                    v.as_object().map(|inner| PatchedInner { inner, inner_key, is_data_url, patch })
                }))?;
                cursor += 1;
            } else {
                seq.serialize_element(part)?;
            }
        }
        seq.end()
    }
}

struct PatchedInner<'a> {
    inner: &'a serde_json::Map<String, Value>,
    inner_key: &'static str,
    is_data_url: bool,
    patch: &'a ImagePatch<'a>,
}

impl Serialize for PatchedInner<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut s = serializer.serialize_map(Some(self.inner.len()))?;
        for (k, v) in self.inner {
            if k == self.inner_key && self.is_data_url {
                s.serialize_entry(k, &DataUrlDisplayAdapter(self.patch.mime_type, self.patch.base64_data))?;
            } else if k == self.inner_key {
                s.serialize_entry(k, self.patch.base64_data)?;
            } else {
                s.serialize_entry(k, v)?;
            }
        }
        s.end()
    }
}

struct DataUrlDisplayAdapter<'a>(&'a str, &'a str);

impl Serialize for DataUrlDisplayAdapter<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&DataUrlDisplay(self.0, self.1))
    }
}

fn append_tail_notes(
    protocol: ApiProtocol,
    turns: &[ChatTurnInput],
    encoded: &mut [Value],
    local_time: Option<&str>,
    context: Option<&str>,
) {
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
}

#[cfg(test)]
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
        let content = annotate_turn(turn, &mut previous);
        encoded.push(encode(turn, &content));
    }
    append_tail_notes(protocol, turns, &mut encoded, local_time, context);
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
