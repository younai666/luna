use std::borrow::Cow;
use std::fmt;

use serde::de::{IgnoredAny, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

const MAX_LINE_BYTES: usize = 256 * 1024;
const MAX_EVENT_BYTES: usize = 512 * 1024;
const MAX_OUTPUT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum StreamError {
    LineTooLong,
    EventTooLong,
    OutputTooLong,
    InvalidUtf8,
    InvalidJson,
    UpstreamError,
    LengthLimit,
    ContentFiltered,
    Incomplete,
    Empty,
}

impl StreamError {
    pub(super) fn from_finish_reason(reason: &str) -> Option<Self> {
        match reason.trim() {
            "length" => Some(Self::LengthLimit),
            "content_filter" => Some(Self::ContentFiltered),
            _ => None,
        }
    }

    pub(super) fn message(&self) -> &'static str {
        match self {
            Self::LineTooLong => "上游流式单行超出大小限制",
            Self::EventTooLong => "上游流式事件超出大小限制",
            Self::OutputTooLong => "上游流式回复超出大小限制",
            Self::InvalidUtf8 | Self::InvalidJson => "无法解析上游流式回复",
            Self::UpstreamError => "上游流式回复返回错误",
            Self::LengthLimit => "上游回复达到长度限制",
            Self::ContentFiltered => "上游回复被内容过滤",
            Self::Incomplete => "上游流式回复不完整",
            Self::Empty => "上游流式回复为空",
        }
    }
}

struct NonNullField;

impl<'de> Deserialize<'de> for NonNullField {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        IgnoredAny::deserialize(deserializer)?;
        Ok(Self)
    }
}

struct FirstChoice<'a>(Option<StreamChoice<'a>>);

impl<'de: 'a, 'a> Deserialize<'de> for FirstChoice<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ChoicesVisitor<'a>(std::marker::PhantomData<&'a ()>);

        impl<'de: 'a, 'a> Visitor<'de> for ChoicesVisitor<'a> {
            type Value = FirstChoice<'a>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("choices array")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let first = seq.next_element()?;
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(FirstChoice(first))
            }

            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(FirstChoice(None))
            }

            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(FirstChoice(None))
            }
        }

        deserializer.deserialize_any(ChoicesVisitor(std::marker::PhantomData))
    }
}

#[derive(Deserialize)]
struct ContentPart<'a> {
    #[serde(default, borrow, rename = "type")]
    kind: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    text: Option<Cow<'a, str>>,
}

pub(super) fn visible_text_part(kind: Option<&str>) -> bool {
    matches!(kind, None | Some("text" | "output_text"))
}

fn merge_stream_token(acc: &mut String, piece: &str) {
    if piece.is_empty() {
        return;
    }
    if acc.is_empty() {
        acc.push_str(piece);
    } else if acc == piece {
        // Relay repeated the full id/name across chunks.
    } else if piece.starts_with(acc.as_str()) {
        // Relay sent cumulative id/name prefix.
        acc.clear();
        acc.push_str(piece);
    } else {
        acc.push_str(piece);
    }
}

enum DeltaContent<'a> {
    Text(Cow<'a, str>),
    Parts(Vec<ContentPart<'a>>),
    Other,
}

impl<'de: 'a, 'a> Deserialize<'de> for DeltaContent<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ContentVisitor<'a>(std::marker::PhantomData<&'a ()>);

        impl<'de: 'a, 'a> Visitor<'de> for ContentVisitor<'a> {
            type Value = DeltaContent<'a>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("delta content string or array")
            }

            fn visit_borrowed_str<E: serde::de::Error>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(DeltaContent::Text(Cow::Borrowed(v)))
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(DeltaContent::Text(Cow::Owned(v.to_owned())))
            }

            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(DeltaContent::Text(Cow::Owned(v)))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut parts = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(part) = seq.next_element()? {
                    parts.push(part);
                }
                Ok(DeltaContent::Parts(parts))
            }

            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(DeltaContent::Other)
            }

            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(DeltaContent::Other)
            }

            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(DeltaContent::Other)
            }

            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(DeltaContent::Other)
            }

            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(DeltaContent::Other)
            }

            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(DeltaContent::Other)
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(DeltaContent::Other)
            }
        }

        deserializer.deserialize_any(ContentVisitor(std::marker::PhantomData))
    }
}

#[derive(Deserialize)]
struct StreamFunctionDelta<'a> {
    #[serde(default, borrow)]
    name: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    arguments: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct StreamToolCallDelta<'a> {
    #[serde(default)]
    index: Option<usize>,
    #[serde(default, borrow)]
    id: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    function: Option<StreamFunctionDelta<'a>>,
}

#[derive(Default)]
struct ToolCallAcc {
    id: String,
    name: String,
    arguments: String,
}

#[derive(Deserialize)]
struct StreamDelta<'a> {
    #[serde(default, borrow)]
    content: Option<DeltaContent<'a>>,
    #[serde(default, borrow)]
    reasoning_content: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    tool_calls: Option<Vec<StreamToolCallDelta<'a>>>,
}

#[derive(Deserialize)]
struct StreamChoice<'a> {
    #[serde(default, borrow)]
    finish_reason: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    delta: Option<StreamDelta<'a>>,
}

#[derive(Deserialize)]
struct StreamEvent<'a> {
    #[serde(default)]
    error: Option<NonNullField>,
    #[serde(default, borrow)]
    choices: Option<FirstChoice<'a>>,
    #[serde(default)]
    usage: Option<serde_json::Value>,
}

pub(super) struct OpenAiStream {
    line: Vec<u8>,
    event: Vec<u8>,
    output: String,
    reasoning: String,
    tool_calls: Vec<ToolCallAcc>,
    usage: Option<super::protocol::PromptUsage>,
    done: bool,
    finish_reason_seen: bool,
    bom_checked: bool,
}

impl OpenAiStream {
    pub(super) fn new() -> Self {
        Self {
            line: Vec::new(),
            event: Vec::new(),
            output: String::new(),
            reasoning: String::new(),
            tool_calls: Vec::new(),
            usage: None,
            done: false,
            finish_reason_seen: false,
            bom_checked: false,
        }
    }

    fn push_output(output: &mut String, text: &str) -> Result<(), StreamError> {
        if text.len() > MAX_OUTPUT_BYTES - output.len() {
            return Err(StreamError::OutputTooLong);
        }
        output.push_str(text);
        if text.contains(super::call::PAUSES) {
            super::call::on_progress(output);
        }
        Ok(())
    }

    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<(), StreamError> {
        for part in bytes.split_inclusive(|byte| *byte == b'\n') {
            if self.done {
                break;
            }
            let complete = part.strip_suffix(b"\n");
            let line = complete.unwrap_or(part);
            if line.len() > MAX_LINE_BYTES - self.line.len() {
                return Err(StreamError::LineTooLong);
            }
            self.line.extend_from_slice(line);
            if complete.is_some() {
                self.read_line()?;
                self.line.clear();
            }
        }
        Ok(())
    }

    pub(super) fn is_done(&self) -> bool {
        self.done
    }

    pub(super) fn has_content(&self) -> bool {
        !self.output.trim().is_empty()
            || self
                .tool_calls
                .iter()
                .any(|call| !call.name.trim().is_empty())
    }

    pub(super) fn take_usage(&mut self) -> Option<super::protocol::PromptUsage> {
        self.usage.take()
    }

    #[cfg(test)]
    pub(super) fn finish(&mut self) -> Result<String, StreamError> {
        let turn = self.finish_turn()?;
        if turn.text.trim().is_empty() {
            return Err(StreamError::Empty);
        }
        Ok(turn.text)
    }

    #[flutter_rust_bridge::frb(ignore)]
    pub(super) fn finish_turn(&mut self) -> Result<super::protocol::ModelTurn, StreamError> {
        if !self.done {
            if !self.line.is_empty() {
                self.read_line()?;
            }
            self.read_event(true)?;
        }
        if !self.done && !self.finish_reason_seen {
            return Err(StreamError::Incomplete);
        }
        if !self.has_content() {
            return Err(StreamError::Empty);
        }
        let text = std::mem::take(&mut self.output);
        let reasoning = std::mem::take(&mut self.reasoning);
        let acc = std::mem::take(&mut self.tool_calls);
        let mut tool_calls = Vec::new();
        let mut raw_calls = Vec::new();
        for (index, item) in acc.into_iter().enumerate() {
            let name = item.name.trim().to_owned();
            if name.is_empty() {
                continue;
            }
            let id = if item.id.trim().is_empty() {
                format!("call_{index}")
            } else {
                item.id
            };
            let raw_args = if item.arguments.trim().is_empty() {
                "{}".to_owned()
            } else {
                item.arguments
            };
            let arguments = super::protocol::parse_tool_arguments(&serde_json::Value::String(
                raw_args.clone(),
            ));
            raw_calls.push(serde_json::json!({
                "id": id,
                "type": "function",
                "function": {
                    "name": name,
                    "arguments": raw_args,
                }
            }));
            tool_calls.push(super::protocol::NativeToolCall {
                id,
                provider_id: None,
                name,
                arguments,
            });
        }
        if !tool_calls.is_empty() {
            let content_val = if text.trim().is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(text.clone())
            };
            let mut turn_obj = serde_json::json!({
                "role": "assistant",
                "content": content_val,
                "tool_calls": raw_calls,
            });
            if !reasoning.is_empty() {
                turn_obj["reasoning_content"] = serde_json::Value::String(reasoning);
            }
            return Ok(super::protocol::ModelTurn {
                text,
                tool_calls,
                raw_assistant_turn: Some(turn_obj),
            });
        }
        Ok(super::protocol::ModelTurn::text_only(text))
    }

    fn read_line(&mut self) -> Result<(), StreamError> {
        let line = self.line.strip_suffix(b"\r").unwrap_or(&self.line);
        let line = if !self.bom_checked {
            self.bom_checked = true;
            line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line)
        } else {
            line
        };
        if line.is_empty() {
            return self.read_event(false);
        }
        if let Some(data) = line.strip_prefix(b"data:") {
            let data = data.strip_prefix(b" ").unwrap_or(data);
            let separator = !self.event.is_empty();
            if data.len() + usize::from(separator) > MAX_EVENT_BYTES - self.event.len() {
                return Err(StreamError::EventTooLong);
            }
            if separator {
                self.event.push(b'\n');
            }
            self.event.extend_from_slice(data);
        }
        Ok(())
    }

    fn read_event(&mut self, eof: bool) -> Result<(), StreamError> {
        let data = std::str::from_utf8(&self.event)
            .map_err(|error| {
                if eof && error.error_len().is_none() {
                    StreamError::Incomplete
                } else {
                    StreamError::InvalidUtf8
                }
            })?
            .trim();
        if data == "[DONE]" {
            self.done = true;
        } else if !data.is_empty() {
            let event: StreamEvent<'_> = serde_json::from_str(data).map_err(|error| {
                if eof && error.is_eof() {
                    StreamError::Incomplete
                } else {
                    StreamError::InvalidJson
                }
            })?;
            if event.error.is_some() {
                return Err(StreamError::UpstreamError);
            }
            if let Some(usage) = event.usage.as_ref().and_then(super::protocol::PromptUsage::openai) {
                // A later totals-only event must not erase the cache breakdown.
                if usage.cached_tokens.is_some()
                    || self.usage.is_none_or(|prev| prev.input_tokens != usage.input_tokens)
                {
                    self.usage = Some(usage);
                }
            }
            if let Some(choice) = event.choices.and_then(|choices| choices.0) {
                if let Some(reason) = choice.finish_reason.as_deref().map(str::trim) {
                    if let Some(error) = StreamError::from_finish_reason(reason) {
                        return Err(error);
                    }
                    self.finish_reason_seen |= !reason.is_empty();
                }
                if let Some(delta) = choice.delta {
                    if let Some(reasoning) = delta.reasoning_content.as_deref() {
                        if !reasoning.is_empty() {
                            if reasoning.len() > MAX_OUTPUT_BYTES - self.reasoning.len() {
                                return Err(StreamError::OutputTooLong);
                            }
                            self.reasoning.push_str(reasoning);
                        }
                    }
                    if let Some(content) = delta.content {
                        match content {
                            DeltaContent::Text(text) => Self::push_output(&mut self.output, &text)?,
                            DeltaContent::Parts(parts) => {
                                for text in parts
                                    .iter()
                                    .filter(|part| visible_text_part(part.kind.as_deref()))
                                    .filter_map(|part| part.text.as_deref())
                                {
                                    Self::push_output(&mut self.output, text)?;
                                }
                            }
                            DeltaContent::Other => {}
                        }
                    }
                    if let Some(calls) = delta.tool_calls {
                        for call in calls {
                            let incoming_id = call.id.as_deref().filter(|id| !id.is_empty());
                            let idx = match call.index {
                                Some(index) => index.min(15),
                                None => {
                                    if self.tool_calls.is_empty() {
                                        0
                                    } else if let Some(id) = incoming_id {
                                        let last_id = &self.tool_calls.last().unwrap().id;
                                        if !last_id.is_empty()
                                            && last_id != id
                                            && !id.starts_with(last_id.as_str())
                                        {
                                            self.tool_calls.len().min(15)
                                        } else {
                                            self.tool_calls.len() - 1
                                        }
                                    } else {
                                        self.tool_calls.len() - 1
                                    }
                                }
                            };
                            if self.tool_calls.len() <= idx {
                                self.tool_calls.resize_with(idx + 1, ToolCallAcc::default);
                            }
                            let slot = &mut self.tool_calls[idx];
                            if let Some(id) = incoming_id {
                                merge_stream_token(&mut slot.id, id);
                            }
                            if let Some(function) = call.function {
                                if let Some(name) = function.name.as_deref().filter(|n| !n.is_empty()) {
                                    merge_stream_token(&mut slot.name, name);
                                }
                                if let Some(arguments) = function.arguments.as_deref() {
                                    if arguments.len() > MAX_OUTPUT_BYTES - slot.arguments.len() {
                                        return Err(StreamError::OutputTooLong);
                                    }
                                    slot.arguments.push_str(arguments);
                                }
                            }
                        }
                    }
                }
            }
        }
        self.event.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse_model_reply;
    use super::*;

    #[test]
    fn consumes_fragmented_utf8_and_leading_tags_split_across_events() {
        let events = concat!(
            "\u{feff}: ping\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"隐去\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"[[QR\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"EF:2]]\\n[[PA\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":[{\"text\":\"CE:C]]\"},{\"text\":\"[[REACT:\"}]}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"🌙]]\\n那件\"}}]}\r\n\r\n",
            "data: {\"choices\":[\r\n",
            "data: {\"delta\":{\"content\":\"事呀。\\n[[QREF:1\"}}]}\r\n",
            "\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"]]还记得\\n[[QREF:99]]晚安\"},\"finish_reason\":\"stop\"}]}\r\n\r\n",
            "data: [DONE]\r\n\r\n"
        );
        let mut stream = OpenAiStream::new();
        for byte in events.as_bytes().chunks(1) {
            stream.push(byte).unwrap();
        }
        assert!(stream.is_done());
        let result = parse_model_reply(&stream.finish().unwrap());
        assert_eq!(result.visible.text, "那件事呀。\n还记得\n晚安");
        assert_eq!(result.visible.quotes, [(0, 2), ("那件事呀。\n".len(), 1)]);
        assert_eq!(result.reaction_emoji.as_deref(), Some("🌙"));
    }

    #[test]
    fn rejects_truncation_and_in_band_errors_after_content() {
        for (terminal, expected) in [
            (
                r#"{"choices":[{"finish_reason":"length"}]}"#,
                StreamError::LengthLimit,
            ),
            (
                r#"{"choices":[{"finish_reason":"content_filter"}]}"#,
                StreamError::ContentFiltered,
            ),
            (
                r#"{"error":{"message":"upstream failure"}}"#,
                StreamError::UpstreamError,
            ),
        ] {
            let mut stream = OpenAiStream::new();
            stream
                .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"prefix\"}}]}\n\n")
                .unwrap();
            assert_eq!(
                stream.push(format!("data: {terminal}\n\ndata: [DONE]\n\n").as_bytes()),
                Err(expected),
            );
        }
    }

    #[test]
    fn bounds_fragmented_lines_and_multiline_events_before_allocating_more() {
        let mut stream = OpenAiStream::new();
        stream.push(&vec![b'x'; MAX_LINE_BYTES]).unwrap();
        assert_eq!(stream.push(b"x"), Err(StreamError::LineTooLong));
        assert_eq!(stream.line.len(), MAX_LINE_BYTES);

        let mut stream = OpenAiStream::new();
        let mut line = b"data: ".to_vec();
        line.resize(MAX_LINE_BYTES, b'x');
        line.push(b'\n');
        stream.push(&line).unwrap();
        stream.push(&line).unwrap();
        assert_eq!(
            stream.push(b"data: 12345678901\n"),
            Err(StreamError::EventTooLong)
        );
        assert_eq!(stream.event.len(), (MAX_LINE_BYTES - 6) * 2 + 1);
    }

    #[test]
    fn typed_reasoning_is_never_visible_in_stream() {
        let parts = serde_json::json!([
            {"type":"reasoning","text":"private"},
            {"type":"output_text","text":"hello"},
            {"type":"thinking","text":"private"}
        ]);
        let mut stream = OpenAiStream::new();
        let chunk = serde_json::json!({"choices":[{"delta":{"content":parts},"finish_reason":"stop"}]});
        stream.push(format!("data: {chunk}\n\n").as_bytes()).unwrap();
        assert_eq!(stream.finish().unwrap(), "hello");
    }

    #[test]
    fn accepts_an_explicit_finish_reason_without_done() {
        let mut stream = OpenAiStream::new();
        stream
            .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"complete\"},\"finish_reason\":\"stop\"}]}")
            .unwrap();
        assert_eq!(stream.finish().unwrap(), "complete");
    }

    #[test]
    fn does_not_commit_an_incomplete_stream() {
        for terminal in ["", "data: {\"choices\":[{\"finish_reason\":\"\"}]}\n\n"] {
            let mut stream = OpenAiStream::new();
            stream
                .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"unfinished\"}}]}\n\n")
                .unwrap();
            stream.push(terminal.as_bytes()).unwrap();
            assert_eq!(stream.finish(), Err(StreamError::Incomplete));
        }
    }

    #[test]
    fn enforces_output_limit_and_strips_bom_only_on_first_line() {
        let mut stream = OpenAiStream::new();
        let chunk = "a".repeat(32 * 1024);
        let event = format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{chunk}\"}}}}]}}\n\n");
        for _ in 0..(MAX_OUTPUT_BYTES / chunk.len()) {
            stream.push(event.as_bytes()).unwrap();
        }
        assert_eq!(
            stream.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n"),
            Err(StreamError::OutputTooLong),
        );

        let mut bom_stream = OpenAiStream::new();
        bom_stream
            .push("\u{feff}data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n".as_bytes())
            .unwrap();
        bom_stream
            .push("\u{feff}data: {\"choices\":[{\"delta\":{\"content\":\"ignored\"}}]}\n\n".as_bytes())
            .unwrap();
        bom_stream.push(b"data: [DONE]\n\n").unwrap();
        assert_eq!(bom_stream.finish().unwrap(), "hi");
    }

    #[test]
    fn streaming_usage_preserves_totals_without_inventing_misses() {
        let mut stream = OpenAiStream::new();
        stream
            .push(b"data: {\"usage\":{\"prompt_tokens\":42}}\n\n")
            .unwrap();
        let usage = stream.take_usage().unwrap();
        assert_eq!((usage.input_tokens, usage.cached_tokens), (42, None));
    }

    #[test]
    fn captures_usage_from_final_sse_chunk_including_cached_tokens() {
        let mut openai = OpenAiStream::new();
        openai
            .push(
                concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"你好\"},\"finish_reason\":\"stop\"}]}\n\n",
                    "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":4800,\"prompt_tokens_details\":{\"cached_tokens\":4120}}}\n\n",
                    "data: {\"usage\":{\"prompt_tokens\":4800}}\n\n",
                    "data: [DONE]\n\n",
                )
                .as_bytes(),
            )
            .unwrap();
        assert_eq!(openai.finish().unwrap(), "你好");
        assert_eq!(
            openai.take_usage(),
            Some(super::super::protocol::PromptUsage {
                cached_tokens: Some(4120),
                input_tokens: 4800,
            })
        );

        let mut deepseek = OpenAiStream::new();
        deepseek
            .push(
                concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"早\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":1000,\"prompt_cache_hit_tokens\":800}}\n\n",
                    "data: [DONE]\n\n",
                )
                .as_bytes(),
            )
            .unwrap();
        assert_eq!(deepseek.finish().unwrap(), "早");
        assert_eq!(
            deepseek.take_usage(),
            Some(super::super::protocol::PromptUsage {
                cached_tokens: Some(800),
                input_tokens: 1000,
            })
        );
    }

    #[test]
    fn aggregates_fragmented_openai_tool_calls_without_visible_text() {
        let sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"think step 1 \"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"step 2\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_abc\",\"type\":\"function\",\"function\":{\"name\":\"web_\",\"arguments\":\"{\\\"qu\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_abc\",\"function\":{\"name\":\"web_search\",\"arguments\":\"ery\\\":\\\"八股鱼\\\",\\\"category\\\":\\\"meme\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let mut stream = OpenAiStream::new();
        for chunk in sse.as_bytes().chunks(7) {
            stream.push(chunk).unwrap();
        }
        assert!(stream.has_content());
        let turn = stream.finish_turn().unwrap();
        assert!(turn.text.is_empty());
        assert_eq!(turn.tool_calls.len(), 1);
        assert_eq!(turn.tool_calls[0].id, "call_abc");
        assert_eq!(turn.tool_calls[0].name, "web_search");
        assert_eq!(turn.tool_calls[0].arguments["query"], "八股鱼");
        assert_eq!(turn.tool_calls[0].arguments["category"], "meme");
        let raw = turn.raw_assistant_turn.unwrap();
        assert_eq!(raw["role"], "assistant");
        assert_eq!(raw["reasoning_content"], "think step 1 step 2");
        assert_eq!(raw["tool_calls"][0]["id"], "call_abc");
        assert_eq!(raw["tool_calls"][0]["function"]["name"], "web_search");
    }

    #[test]
    fn preserves_malformed_streamed_tool_arguments_instead_of_empty_object() {
        let sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_bad\",\"type\":\"function\",\"function\":{\"name\":\"web_search\",\"arguments\":\"{\\\"query\\\":\\\"未闭合\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let mut stream = OpenAiStream::new();
        stream.push(sse.as_bytes()).unwrap();
        let turn = stream.finish_turn().unwrap();
        assert_eq!(turn.tool_calls.len(), 1);
        assert!(!turn.tool_calls[0].arguments.is_object());
        assert_eq!(
            turn.tool_calls[0].arguments.as_str(),
            Some("{\"query\":\"未闭合")
        );

        let empty_sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_empty\",\"type\":\"function\",\"function\":{\"name\":\"web_trends\",\"arguments\":\"\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let mut empty_stream = OpenAiStream::new();
        empty_stream.push(empty_sse.as_bytes()).unwrap();
        let empty_turn = empty_stream.finish_turn().unwrap();
        assert_eq!(empty_turn.tool_calls[0].arguments, serde_json::json!({}));
    }
}
