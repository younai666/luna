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

#[derive(Clone, Copy)]
pub(in crate::api::chat_completion) struct ImagePatch<'a> {
    pub(in crate::api::chat_completion) turn_index: usize,
    pub(in crate::api::chat_completion) part_index: usize,
    pub(in crate::api::chat_completion) mime_type: &'a str,
    pub(in crate::api::chat_completion) base64_data: &'a str,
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

use super::super::message_flow::{
    dm_bubble_prefix_note, format_quote_note, needs_bubble_boundary, normalize_turns,
    render_bubble_body, render_group_labeled_line, turn_images, CanonicalTurn,
    FALLBACK_LABEL_QUOTED_HISTORY,
};
use super::super::ReplyQuoteSource;

fn render_turn_text<'a>(
    turn: &CanonicalTurn<'a>,
    previous_time: &mut Option<crate::chat_time::MessageTime>,
    labeled_group_date: &mut Option<&'a str>,
) -> String {
    if turn.bubbles.is_empty() {
        *previous_time = None;
        return String::new();
    }
    if turn.bubbles.iter().all(|b| b.sent_at.is_none()) && turn.is_legacy {
        *previous_time = None;
    }
    let needs_boundary = needs_bubble_boundary(turn);
    let mut out = String::new();
    let mut prev_bubble = None;
    for bubble in &turn.bubbles {
        let body = render_bubble_body(bubble, turn.wire_role, turn.is_legacy);
        let line = if bubble.is_group() {
            render_group_labeled_line(bubble, turn.wire_role, body, labeled_group_date)
        } else {
            body
        };
        let prefix = dm_bubble_prefix_note(bubble, prev_bubble, previous_time, needs_boundary);
        let quote_note = (!bubble.is_group())
            .then_some(bubble.reply_quote.as_ref())
            .flatten()
            .map(format_quote_note);
        if let Some(note) = prefix {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&note);
        }
        if !line.is_empty() {
            if !out.is_empty() && !out.ends_with('\n') && !line.starts_with('\n') {
                out.push('\n');
            }
            out.push_str(&line);
        }
        if let Some(note) = quote_note {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&note);
        }
        if !turn.is_legacy || !line.is_empty() || bubble.reply_quote.is_some() {
            prev_bubble = Some(bubble);
        }
    }
    out
}

fn image_part_placeholder(protocol: ApiProtocol, img: &crate::api::chat_completion::ChatImageInput) -> Value {
    match protocol {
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
    }
}

fn text_part(protocol: ApiProtocol, text: String) -> Value {
    match protocol {
        ApiProtocol::OpenAiCompatible | ApiProtocol::Anthropic => json!({"type": "text", "text": text}),
        ApiProtocol::Gemini => json!({"text": text}),
    }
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

fn push_fallback_images<'a>(
    protocol: ApiProtocol,
    turn_index: usize,
    fallback: &[(&'a str, &'a crate::api::chat_completion::ChatImageInput)],
    parts: &mut Vec<Value>,
    patches: &mut Vec<ImagePatch<'a>>,
) {
    let mut last_label: Option<&str> = None;
    for &(label, img) in fallback {
        if last_label != Some(label) && !label.is_empty() {
            parts.push(text_part(protocol, label.to_owned()));
            last_label = Some(label);
        }
        push_image_patch(patches, turn_index, parts.len(), img);
        parts.push(image_part_placeholder(protocol, img));
    }
}

fn encode_text_turn(protocol: ApiProtocol, wire_role: &str, content: &str) -> Value {
    let role = match (protocol, wire_role) {
        (ApiProtocol::Gemini, "assistant") => "model",
        (ApiProtocol::Gemini, _) => "user",
        (ApiProtocol::OpenAiCompatible, "system") => "system",
        (_, "assistant") => "assistant",
        _ => "user",
    };
    match protocol {
        ApiProtocol::Gemini => json!({"role": role, "parts": [{"text": content}]}),
        _ => json!({"role": role, "content": content}),
    }
}

/// Build provider turns from the canonical bubble IR without copying multi-MB base64
/// payloads into `Value`. Historical turns NEVER inspect `is_current_turn`.
#[cfg(test)]
pub(in crate::api::chat_completion) fn build_provider_turns_borrowed<'a>(
    protocol: ApiProtocol,
    turns: &'a [ChatTurnInput],
    local_time: Option<&str>,
    context: Option<&str>,
    system_present: bool,
) -> (Vec<Value>, Vec<ImagePatch<'a>>) {
    build_provider_window(protocol, turns, &[], local_time, context, system_present)
}

pub(super) fn build_provider_window<'a>(
    protocol: ApiProtocol,
    turns: &'a [ChatTurnInput],
    evicted_group_turns: &'a [ChatTurnInput],
    local_time: Option<&str>,
    context: Option<&str>,
    system_present: bool,
) -> (Vec<Value>, Vec<ImagePatch<'a>>) {
    let mut canonical = normalize_turns(turns);
    carry_group_quote_images(&mut canonical, evicted_group_turns);
    let mut encoded = Vec::with_capacity(canonical.len());
    let mut patches = Vec::new();
    let mut previous_time = None;
    let mut labeled_group_date: Option<&'a str> = None;
    let index_offset = usize::from(protocol == ApiProtocol::OpenAiCompatible && system_present);
    for (turn_pos, turn) in canonical.iter().enumerate() {
        let role = match (protocol, turn.wire_role) {
            (ApiProtocol::Gemini, "assistant") => "model",
            (_, "assistant") => "assistant",
            (ApiProtocol::OpenAiCompatible, "system") => "system",
            _ => "user",
        };
        if !turn.has_wire_images() {
            let content = render_turn_text(turn, &mut previous_time, &mut labeled_group_date);
            encoded.push(encode_text_turn(protocol, turn.wire_role, &content));
            continue;
        }
        let turn_index = turn_pos + index_offset;
        let single_or_legacy = turn.is_legacy
            || (turn.bubbles.len() == 1 && turn.fallback_images.is_empty());
        if single_or_legacy {
            let content = render_turn_text(turn, &mut previous_time, &mut labeled_group_date);
            let images: Vec<&'a crate::api::chat_completion::ChatImageInput> = if turn.is_legacy {
                turn.legacy_images.iter().collect()
            } else {
                turn.bubbles[0].images.clone()
            };
            let mut parts: Vec<Value> = Vec::with_capacity(images.len() + 1);
            let has_text = !content.trim().is_empty();
            if has_text && protocol != ApiProtocol::Anthropic {
                parts.push(text_part(protocol, content));
                for img in &images {
                    push_image_patch(&mut patches, turn_index, parts.len(), img);
                    parts.push(image_part_placeholder(protocol, img));
                }
            } else {
                for img in &images {
                    push_image_patch(&mut patches, turn_index, parts.len(), img);
                    parts.push(image_part_placeholder(protocol, img));
                }
                if has_text {
                    parts.push(text_part(protocol, content));
                }
            }
            let key = if protocol == ApiProtocol::Gemini { "parts" } else { "content" };
            encoded.push(json!({"role": role, key: parts}));
            continue;
        }
        // Multi-bubble turn with images (or single bubble + fallback images):
        // interleave [text, image, text, image], coalescing adjacent text-only bubbles.
        let needs_boundary = needs_bubble_boundary(turn);
        let mut parts: Vec<Value> = Vec::with_capacity(turn.total_image_count() + 2);
        let mut pending_text = String::new();
        let mut prev_bubble = None;
        for bubble in &turn.bubbles {
            let body = render_bubble_body(bubble, turn.wire_role, false);
            let line = if bubble.is_group() {
                render_group_labeled_line(bubble, turn.wire_role, body, &mut labeled_group_date)
            } else {
                body
            };
            let prefix =
                dm_bubble_prefix_note(bubble, prev_bubble, &mut previous_time, needs_boundary);
            let quote_note = (!bubble.is_group())
                .then_some(bubble.reply_quote.as_ref())
                .flatten()
                .map(format_quote_note);
            if let Some(note) = prefix {
                if !pending_text.is_empty() {
                    pending_text.push('\n');
                }
                pending_text.push_str(&note);
            }
            if !line.is_empty() {
                if !pending_text.is_empty()
                    && !pending_text.ends_with('\n')
                    && !line.starts_with('\n')
                {
                    pending_text.push('\n');
                }
                pending_text.push_str(&line);
            }
            if let Some(note) = quote_note {
                if !pending_text.is_empty() && !pending_text.ends_with('\n') {
                    pending_text.push('\n');
                }
                pending_text.push_str(&note);
            }
            if !bubble.images.is_empty() {
                if !pending_text.trim().is_empty() {
                    parts.push(text_part(protocol, std::mem::take(&mut pending_text)));
                } else {
                    pending_text.clear();
                }
                for &img in &bubble.images {
                    push_image_patch(&mut patches, turn_index, parts.len(), img);
                    parts.push(image_part_placeholder(protocol, img));
                }
                prev_bubble = Some(bubble);
            } else {
                prev_bubble = Some(bubble);
            }
        }
        if !pending_text.trim().is_empty() {
            parts.push(text_part(protocol, pending_text));
        }
        if !turn.fallback_images.is_empty() {
            push_fallback_images(
                protocol,
                turn_index,
                &turn.fallback_images,
                &mut parts,
                &mut patches,
            );
        }
        let key = if protocol == ApiProtocol::Gemini { "parts" } else { "content" };
        encoded.push(json!({"role": role, key: parts}));
    }
    append_tail_notes(protocol, turns, &mut encoded, local_time, context);
    (encoded, patches)
}

fn carry_group_quote_images<'a>(
    retained: &mut [CanonicalTurn<'a>],
    evicted: &'a [ChatTurnInput],
) {
    // Group formatting puts photos on their original bubbles when possible.
    // Once that bubble leaves the window, use the existing quoted-photo label.
    for photo in evicted
        .iter()
        .filter(|turn| turn.role == "user")
        .flat_map(turn_images)
        .filter(|photo| photo.is_sticker != Some(true))
    {
        let Some(id) = photo.source_message_id.as_deref() else {
            continue;
        };
        let Some(destination) = retained.iter().rposition(|turn| {
            turn.wire_role == "user"
                && turn.bubbles.iter().any(|bubble| {
                    bubble.is_current_turn
                        && bubble.reply_quote.as_ref().is_some_and(|quote| {
                            quote.target_message_id == Some(id)
                                && quote.image_count > 0
                                && matches!(quote.source, ReplyQuoteSource::User | ReplyQuoteSource::Assistant)
                        })
                })
        }) else {
            continue;
        };
        let already_visible = retained
            .iter()
            .filter(|turn| turn.has_wire_images())
            .flat_map(|turn| {
                turn.legacy_images
                    .iter()
                    .chain(turn.bubbles.iter().flat_map(|bubble| bubble.images.iter().copied()))
                    .chain(turn.fallback_images.iter().map(|&(_, image)| image))
            })
            .any(|image| {
                image.source_message_id.as_deref() == Some(id)
                    && image.mime_type == photo.mime_type
                    && image.base64_data == photo.base64_data
            });
        if !already_visible {
            retained[destination].fallback_images.push((FALLBACK_LABEL_QUOTED_HISTORY, photo));
        }
    }
}

pub(in crate::api::chat_completion) fn serialize_payload(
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
    let (wire, patches) = build_provider_turns_borrowed(protocol, turns, local_time, context, false);
    if patches.is_empty() {
        return wire;
    }
    let key = if protocol == ApiProtocol::Gemini { "contents" } else { "messages" };
    let mut wrapper = json!({ key: wire });
    let bytes = serialize_payload(protocol, &wrapper, &patches).expect("serialize wire");
    wrapper = serde_json::from_slice(&bytes).expect("parse wire");
    wrapper[key].take().as_array().cloned().unwrap_or_default()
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
