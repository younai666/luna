use super::ai_reply_quote::{ModelReply, ReplyBuffer};
use serde_json::Value;

pub(super) struct OpenAiStream {
    line: Vec<u8>,
    event: Vec<u8>,
    output: ReplyBuffer,
    done: bool,
    finish_reason_seen: bool,
}

impl OpenAiStream {
    pub(super) fn new() -> Self {
        Self {
            line: Vec::new(),
            event: Vec::new(),
            output: ReplyBuffer::new(),
            done: false,
            finish_reason_seen: false,
        }
    }

    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<(), ()> {
        for part in bytes.split_inclusive(|byte| *byte == b'\n') {
            if self.done {
                break;
            }
            if let Some(line) = part.strip_suffix(b"\n") {
                self.line.extend_from_slice(line);
                self.read_line()?;
                self.line.clear();
            } else {
                self.line.extend_from_slice(part);
            }
        }
        Ok(())
    }

    pub(super) fn is_done(&self) -> bool {
        self.done
    }

    pub(super) fn finish(mut self) -> Result<ModelReply, ()> {
        if !self.done {
            self.read_line()?;
            self.read_event()?;
        }
        if !self.done && !self.finish_reason_seen {
            return Err(());
        }
        let reply = self.output.finish();
        if reply.text.trim().is_empty() {
            return Err(());
        }
        Ok(reply)
    }

    fn read_line(&mut self) -> Result<(), ()> {
        let line = self.line.strip_suffix(b"\r").unwrap_or(&self.line);
        let line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
        if line.is_empty() {
            return self.read_event();
        }
        if let Some(data) = line.strip_prefix(b"data:") {
            if !self.event.is_empty() {
                self.event.push(b'\n');
            }
            self.event
                .extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
        }
        Ok(())
    }

    fn read_event(&mut self) -> Result<(), ()> {
        let data = std::mem::take(&mut self.event);
        let data = std::str::from_utf8(&data).map_err(|_| ())?.trim();
        if data == "[DONE]" {
            self.done = true;
        } else if !data.is_empty() {
            let event: Value = serde_json::from_str(data).map_err(|_| ())?;
            if event.get("error").is_some_and(|value| !value.is_null()) {
                return Err(());
            }
            if let Some(choice) = event["choices"].get(0) {
                if let Some(reason) = choice["finish_reason"].as_str().map(str::trim) {
                    if matches!(reason, "length" | "content_filter") {
                        return Err(());
                    }
                    self.finish_reason_seen |= !reason.is_empty();
                }
                let content = &choice["delta"]["content"];
                if let Some(text) = content.as_str() {
                    self.output.push(text);
                } else if let Some(parts) = content.as_array() {
                    for text in parts.iter().filter_map(|part| part["text"].as_str()) {
                        self.output.push(text);
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consumes_fragmented_utf8_and_a_quote_split_across_events() {
        let events = concat!(
            "\u{feff}: ping\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"隐去\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"[[QR\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"EF:2]]\\n那件\"}}]}\r\n\r\n",
            "data: {\"choices\":[\r\n",
            "data: {\"delta\":{\"content\":\"事呀。\"},\"finish_reason\":\"stop\"}]}\r\n\r\n",
            "data: [DONE]\r\n\r\n"
        );
        let mut stream = OpenAiStream::new();
        for byte in events.as_bytes().chunks(1) {
            stream.push(byte).unwrap();
        }
        assert!(stream.is_done());
        let result = stream.finish().ok().unwrap();
        assert_eq!(result.text, "那件事呀。");
        assert_eq!(result.quote_slot, Some(2));
    }

    #[test]
    fn rejects_truncation_and_in_band_errors_after_content() {
        for terminal in [
            r#"{"choices":[{"finish_reason":"length"}]}"#,
            r#"{"choices":[{"finish_reason":"content_filter"}]}"#,
            r#"{"error":{"message":"upstream failure"}}"#,
        ] {
            let mut stream = OpenAiStream::new();
            stream
                .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"prefix\"}}]}\n\n")
                .unwrap();
            assert!(stream
                .push(format!("data: {terminal}\n\ndata: [DONE]\n\n").as_bytes())
                .is_err());
        }
    }

    #[test]
    fn accepts_an_explicit_finish_reason_without_done() {
        let mut stream = OpenAiStream::new();
        stream
            .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"complete\"},\"finish_reason\":\"stop\"}]}")
            .unwrap();
        assert_eq!(stream.finish().unwrap().text, "complete");
    }

    #[test]
    fn does_not_commit_an_incomplete_stream() {
        for terminal in ["", "data: {\"choices\":[{\"finish_reason\":\"\"}]}\n\n"] {
            let mut stream = OpenAiStream::new();
            stream
                .push(b"data: {\"choices\":[{\"delta\":{\"content\":\"unfinished\"}}]}\n\n")
                .unwrap();
            stream.push(terminal.as_bytes()).unwrap();
            assert!(stream.finish().is_err());
        }
    }
}
