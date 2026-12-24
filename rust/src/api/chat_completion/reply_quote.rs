pub(super) const TAG: &str = "REPLY_QUOTE";

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::super::message_flow::{format_quote_note, CanonicalQuote};

    fn format_note(quote: &CanonicalQuote<'_>) -> String {
        format_quote_note(quote)
    }

    #[test]
    fn formats_quote_note_escaping_brackets_and_redacting_hidden_sources() {
        let visible = format_note(&CanonicalQuote {
            target_message_id: Some("u1"),
            source: super::super::ReplyQuoteSource::User,
            speaker_name: None,
            text: Cow::Borrowed("窗边看雪 [约好]"),
            image_count: 1,
        });
        assert!(visible.starts_with("[[REPLY_QUOTE:") && visible.ends_with("]]"));
        assert!(visible.contains(r"\u005b约好\u005d"));

        let recalled = format_note(&CanonicalQuote {
            target_message_id: Some("u2"),
            source: super::super::ReplyQuoteSource::Recalled,
            speaker_name: None,
            text: Cow::Borrowed("隐私正文"),
            image_count: 2,
        });
        assert!(!recalled.contains("隐私正文"));
        assert!(recalled.contains(r#""source":"recalled""#));
    }
}
