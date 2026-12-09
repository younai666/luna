use std::ops::Range;

use crate::api::chat_completion::segmentation::Fence;

use super::syntax::{
    consume_closing_brackets, matching_brackets, trim_horizontal_start, CLOSE, OPEN,
};

const TAG: &str = "STICKER";

pub(super) fn header(raw: &str, brackets: usize) -> Option<usize> {
    let rest = trim_horizontal_start(raw);
    let label = rest.split(|ch: char| !ch.is_ascii_alphabetic()).next()?;
    let suffix = trim_horizontal_start(&rest[label.len()..]);
    let full = label.eq_ignore_ascii_case(TAG);
    let partial = brackets >= 2
        && label.len() >= 3
        && TAG.starts_with(&label.to_ascii_uppercase())
        && (suffix.is_empty() || suffix.starts_with([':', '：', '\r', '\n', ']', '】', '］']));
    let colon = suffix.starts_with([':', '：']);
    if (full && colon) || (full && brackets >= 2) || partial {
        Some(raw.len() - suffix.len())
    } else {
        None
    }
}

pub(super) fn localized_header(raw: &str) -> Option<usize> {
    let label = trim_horizontal_start(raw).strip_prefix("表情")?;
    let suffix = trim_horizontal_start(label.strip_prefix('包').unwrap_or(label));
    (suffix.is_empty() || suffix.starts_with([':', '：', '\r', '\n', ']', '】', '］']))
        .then_some(raw.len() - suffix.len())
}

pub(super) fn payload<'a>(raw: &'a str, opening: &str, localized: bool) -> (&'a str, usize) {
    let end = raw.find(['\r', '\n', ']', '】', '］']).unwrap_or(raw.len());
    let close_len = consume_closing_brackets(&raw[end..], usize::MAX);
    let closing = raw[end..end + close_len].trim();
    let value = raw[..end].strip_prefix([':', '：']).unwrap_or("").trim();
    let limit = if localized { 24 } else { 48 };
    let valid = (localized || opening.chars().count() == 2)
        && matching_brackets(opening, closing)
        && !value.contains(OPEN)
        && !value.contains(CLOSE)
        && (!localized || !value.contains('`'))
        && value.chars().count() <= limit
        && value.chars().any(char::is_alphanumeric);
    (if valid { value } else { "" }, end + close_len)
}

pub(super) fn literal_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut fence = Fence::default();
    let mut offset = 0;
    let mut prose_start = 0;
    for line in text.split_inclusive('\n') {
        let end = offset + line.len();
        let fenced = fence.consume(line);
        if fenced || line.trim().is_empty() {
            inline_spans(&text[prose_start..offset], prose_start, &mut spans);
            if fenced {
                spans.push(offset..end);
            }
            prose_start = end;
        }
        offset = end;
    }
    inline_spans(&text[prose_start..], prose_start, &mut spans);
    spans
}

fn inline_spans(text: &str, offset: usize, spans: &mut Vec<Range<usize>>) {
    let end = offset + text.len();
    let mut rest = text;
    while let Some(at) = rest.find('`') {
        let opening = &rest[at..];
        rest = opening.trim_start_matches('`');
        let width = opening.len() - rest.len();
        let mut scan = rest;
        while let Some(at) = scan.find('`') {
            let closing = &scan[at..];
            scan = closing.trim_start_matches('`');
            if closing.len() - scan.len() == width {
                spans.push(end - opening.len()..end - scan.len());
                rest = scan;
                break;
            }
        }
    }
}

const JOINERS: [char; 4] = ['—', '–', '-', '－'];

pub(super) fn trim_trailing_joiner(text: &str) -> &str {
    let tail = text.trim_end_matches(|ch: char| ch.is_whitespace() && !matches!(ch, '\r' | '\n'));
    let prefix = tail.trim_end_matches(JOINERS);
    if prefix.len() == tail.len() { text } else { prefix }
}

pub(super) fn trim_leading_joiner(text: &str) -> &str {
    let head = trim_horizontal_start(text);
    let suffix = head.trim_start_matches(JOINERS);
    if suffix.len() == head.len() { text } else { suffix }
}

pub(super) fn delivery_separator(before: &str, after: &str) -> &'static str {
    let left = before.rsplit(['\r', '\n']).next().unwrap();
    let right = after.split(['\r', '\n']).next().unwrap();
    if left.trim().is_empty() || right.trim().is_empty() {
        "\n"
    } else if left.ends_with(char::is_whitespace) || right.starts_with(char::is_whitespace) {
        " "
    } else {
        ""
    }
}

pub(super) fn bare_command(line: &str) -> bool {
    let line = line.trim_start_matches('`').trim_start();
    line.get(..TAG.len())
        .is_some_and(|tag| tag.eq_ignore_ascii_case(TAG))
        && trim_horizontal_start(&line[TAG.len()..]).starts_with([':', '：'])
}
