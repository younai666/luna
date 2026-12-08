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

pub(super) fn payload<'a>(raw: &'a str, opening: &str) -> (&'a str, usize) {
    let end = raw.find(['\r', '\n', ']', '】', '］']).unwrap_or(raw.len());
    let close_len = consume_closing_brackets(&raw[end..], usize::MAX);
    let closing = raw[end..end + close_len].trim();
    let value = raw[..end].strip_prefix([':', '：']).unwrap_or("").trim();
    let valid = opening.chars().count() == 2
        && matching_brackets(opening, closing)
        && !value.contains(OPEN)
        && !value.contains(CLOSE)
        && value.chars().count() <= 48
        && value.chars().any(char::is_alphanumeric);
    (if valid { value } else { "" }, end + close_len)
}

pub(super) fn bare_command(line: &str) -> bool {
    let line = line.trim_start_matches('`').trim_start();
    line.get(..TAG.len())
        .is_some_and(|tag| tag.eq_ignore_ascii_case(TAG))
        && trim_horizontal_start(&line[TAG.len()..]).starts_with([':', '：'])
}
