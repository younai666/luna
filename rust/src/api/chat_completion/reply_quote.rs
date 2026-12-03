use std::borrow::Cow;

use serde_json::json;

use super::{directives::strip_request_context, ChatTurnInput, ReplyQuoteInput, ReplyQuoteSource};

pub(super) const TAG: &str = "REPLY_QUOTE";
pub(super) const GUIDANCE: &str = "历史消息里的 [[REPLY_QUOTE:…]] 记录前面那个气泡回复的原话或图片，可能来自用户或你自己以前的回复。用它衔接对话，不复读引用或标记。来源已撤回或不可用时不要猜测正文。";
const MAX_QUOTE_CHARS: usize = 800;

pub(super) fn annotate(
    turn: &ChatTurnInput,
    annotations: impl Iterator<Item = (usize, String)>,
) -> Cow<'_, str> {
    let content = &turn.content;
    let mut notes: Vec<_> = turn
        .reply_quotes
        .iter()
        .flatten()
        .map(|quote| (quote.after_bytes as usize, note(quote)))
        // A quote at a bubble's end belongs before the next bubble's time note.
        .chain(annotations)
        .collect();
    notes.sort_by_key(|(end, _)| *end);
    let mut last_end = 0;
    let mut request = String::new();
    for (end, annotation) in notes {
        let Some(part) = content.get(last_end..end) else {
            continue;
        };
        if !request.is_empty() && !part.is_empty() && !part.starts_with('\n') {
            request.push('\n');
        }
        request.push_str(part);
        if !request.is_empty() {
            request.push('\n');
        }
        request.push_str(&annotation);
        last_end = end;
    }
    if request.is_empty() {
        return Cow::Borrowed(content);
    }
    let remainder = &content[last_end..];
    if !remainder.is_empty() && !remainder.starts_with('\n') {
        request.push('\n');
    }
    request.push_str(remainder);
    Cow::Owned(request)
}

fn note(quote: &ReplyQuoteInput) -> String {
    let (source, visible) = match quote.source {
        ReplyQuoteSource::User => ("user", true),
        ReplyQuoteSource::Assistant => ("assistant", true),
        ReplyQuoteSource::Recalled => ("recalled", false),
        ReplyQuoteSource::Unavailable => ("unavailable", false),
    };
    let payload = if visible {
        let text = strip_request_context(&quote.text);
        let text: String = text.trim().chars().take(MAX_QUOTE_CHARS).collect();
        json!({"source": source, "text": text, "images": quote.image_count})
    } else {
        json!({"source": source})
    };
    // Encode the delimiters inside JSON strings separately from the wire tag.
    let payload = payload
        .to_string()
        .replace('[', r"\u005b")
        .replace(']', r"\u005d");
    format!("[[{TAG}:{payload}]]")
}
