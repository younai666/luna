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
struct StreamDelta<'a> {
    #[serde(default, borrow)]
    content: Option<DeltaContent<'a>>,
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
    }

    pub(super) fn take_usage(&mut self) -> Option<super::protocol::PromptUsage> {
        self.usage.take()
    }

    pub(super) fn finish(&mut self) -> Result<String, StreamError> {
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
        Ok(std::mem::take(&mut self.output))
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
                if let Some(content) = choice.delta.and_then(|delta| delta.content) {
                    match content {
                        DeltaContent::Text(text) => Self::push_output(&mut self.output, &text)?,
                        DeltaContent::Parts(parts) => {
                            for text in parts.iter()
                                .filter(|part| visible_text_part(part.kind.as_deref()))
                                .filter_map(|part| part.text.as_deref())
                            {
                                Self::push_output(&mut self.output, text)?;
                            }
                        }
                        DeltaContent::Other => {}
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
}
