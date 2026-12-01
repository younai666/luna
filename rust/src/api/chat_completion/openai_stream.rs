use serde_json::Value;

const MAX_LINE_BYTES: usize = 256 * 1024;
const MAX_EVENT_BYTES: usize = 512 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum StreamError {
    LineTooLong,
    EventTooLong,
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
            Self::InvalidUtf8 | Self::InvalidJson => "无法解析上游流式回复",
            Self::UpstreamError => "上游流式回复返回错误",
            Self::LengthLimit => "上游回复达到长度限制",
            Self::ContentFiltered => "上游回复被内容过滤",
            Self::Incomplete => "上游流式回复不完整",
            Self::Empty => "上游流式回复为空",
        }
    }
}

pub(super) struct OpenAiStream {
    line: Vec<u8>,
    event: Vec<u8>,
    output: String,
    done: bool,
    finish_reason_seen: bool,
}

impl OpenAiStream {
    pub(super) fn new() -> Self {
        Self {
            line: Vec::new(),
            event: Vec::new(),
            output: String::new(),
            done: false,
            finish_reason_seen: false,
        }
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

    pub(super) fn finish(mut self) -> Result<String, StreamError> {
        if !self.done {
            self.read_line()?;
            self.read_event()?;
        }
        if !self.done && !self.finish_reason_seen {
            return Err(StreamError::Incomplete);
        }
        if self.output.trim().is_empty() {
            return Err(StreamError::Empty);
        }
        Ok(self.output)
    }

    fn read_line(&mut self) -> Result<(), StreamError> {
        let line = self.line.strip_suffix(b"\r").unwrap_or(&self.line);
        let line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
        if line.is_empty() {
            return self.read_event();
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

    fn read_event(&mut self) -> Result<(), StreamError> {
        let data = std::str::from_utf8(&self.event)
            .map_err(|_| StreamError::InvalidUtf8)?
            .trim();
        if data == "[DONE]" {
            self.done = true;
        } else if !data.is_empty() {
            let event: Value = serde_json::from_str(data).map_err(|_| StreamError::InvalidJson)?;
            if event.get("error").is_some_and(|value| !value.is_null()) {
                return Err(StreamError::UpstreamError);
            }
            if let Some(choice) = event["choices"].get(0) {
                if let Some(reason) = choice["finish_reason"].as_str().map(str::trim) {
                    if let Some(error) = StreamError::from_finish_reason(reason) {
                        return Err(error);
                    }
                    self.finish_reason_seen |= !reason.is_empty();
                }
                let content = &choice["delta"]["content"];
                if let Some(text) = content.as_str() {
                    self.output.push_str(text);
                } else if let Some(parts) = content.as_array() {
                    for text in parts.iter().filter_map(|part| part["text"].as_str()) {
                        self.output.push_str(text);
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
    use super::super::{parse_model_reply, ReplyTypingRhythm};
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
            "data: {\"delta\":{\"content\":\"事呀。\"},\"finish_reason\":\"stop\"}]}\r\n\r\n",
            "data: [DONE]\r\n\r\n"
        );
        let mut stream = OpenAiStream::new();
        for byte in events.as_bytes().chunks(1) {
            stream.push(byte).unwrap();
        }
        assert!(stream.is_done());
        let result = parse_model_reply(&stream.finish().unwrap());
        assert_eq!(result.visible_text, "那件事呀。");
        assert_eq!(result.ai_quote_slot, Some(2));
        assert_eq!(result.typing_rhythm, ReplyTypingRhythm::DoublePause);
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
}
