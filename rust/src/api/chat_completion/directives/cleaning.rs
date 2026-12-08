use crate::api::chat_completion::recall;
use crate::api::chat_completion::segmentation::{preserves_layout, Fence, ReplyBody};
use std::borrow::Cow;

use super::media::{is_fake_media_placeholder_token, INLINE_FAKE_MEDIA_PHRASES};
use super::syntax::{copy_quote_anchors, QuoteAnchor};
use super::syntax::{
    memory_header, memory_payload, trim_horizontal_start, CLOSE, FORGET_TAG, MEM_SEARCH_TAG, OPEN,
    REMEMBER_TAG,
};

pub(super) fn strip_bare_memory_commands<'a>(
    text: &'a str,
    quotes: &mut Vec<QuoteAnchor>,
) -> Cow<'a, str> {
    let mut remaining = std::mem::take(quotes).into_iter().peekable();
    let mut keep_from = 0;
    let mut clean = String::new();
    let mut after_line = 0;
    for line in text.split_inclusive('\n') {
        let start = after_line;
        after_line += line.len();
        let trimmed = trim_horizontal_start(line).trim_start_matches('`');
        if [REMEMBER_TAG, FORGET_TAG, MEM_SEARCH_TAG]
            .iter()
            .any(|&tag| {
                trimmed.get(..tag.len()).is_some_and(|label| {
                    label.eq_ignore_ascii_case(tag)
                        && trim_horizontal_start(&trimmed[tag.len()..])
                            .strip_prefix([':', '：'])
                            .is_some_and(|payload| {
                                tag != REMEMBER_TAG || label == tag || payload.contains(['|', '｜'])
                            })
                })
            })
        {
            copy_quote_anchors(&mut remaining, keep_from..start, clean.len(), quotes);
            clean.push_str(&text[keep_from..start]);
            keep_from = after_line;
        }
    }
    copy_quote_anchors(
        &mut remaining,
        keep_from..text.len() + 1,
        clean.len(),
        quotes,
    );
    if keep_from == 0 {
        return Cow::Borrowed(text);
    }
    clean.push_str(&text[keep_from..]);
    Cow::Owned(clean)
}

pub(super) fn strip_memory_echoes(text: &str) -> Cow<'_, str> {
    let text = strip_bare_memory_commands(text, &mut Vec::new());
    let mut copied = 0;
    let mut scan = text.as_ref();
    let mut clean = String::new();
    while let Some(open) = scan.find(OPEN) {
        let start = text.len() - scan.len() + open;
        let tag = &text[start..];
        scan = tag.trim_start_matches(OPEN);
        let count = tag[..tag.len() - scan.len()].chars().count();
        let Some((_, header)) = memory_header(scan, count) else {
            continue;
        };
        let after = &scan[header..];
        let (payload, closer) = memory_payload(after);
        scan = &after[payload.len() + closer.len()..];
        let prefix = &text[copied..start];
        if let Some(unquoted) = prefix.strip_suffix('`') {
            clean.push_str(unquoted);
            scan = scan.strip_prefix('`').unwrap_or(scan);
        } else {
            clean.push_str(prefix);
        }
        copied = text.len() - scan.len();
    }
    if copied == 0 {
        return text;
    }
    clean.push_str(&text[copied..]);
    Cow::Owned(clean)
}

pub(super) fn first_close_outside_memory(line: &str) -> Option<usize> {
    let mut rest = line;
    while let Some(mark) = rest.find(|ch| OPEN.contains(&ch) || CLOSE.contains(&ch)) {
        let tag = &rest[mark..];
        if tag.starts_with(CLOSE) {
            if tag.starts_with([']', '】']) {
                return Some(line.len() - tag.len());
            }
            rest = &tag['］'.len_utf8()..];
            continue;
        }
        rest = tag.trim_start_matches(OPEN);
        let open_count = tag[..tag.len() - rest.len()].chars().count();
        if let Some((_, header)) = memory_header(rest, open_count) {
            rest = &rest[header..];
            let (body, closer) = memory_payload(rest);
            rest = &rest[body.len() + closer.len()..];
        }
    }
    None
}

fn contains_ascii_ignore_case(haystack: &str, needle: &[u8]) -> bool {
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

pub(super) fn scrub_leaked_directives(
    text: &str,
    start: usize,
    quotes: &[QuoteAnchor],
) -> (ReplyBody, Option<usize>) {
    let mut out = String::with_capacity(text.len());
    let preserve_layout = preserves_layout(text);
    let mut scratch = String::new();
    let mut clean_quotes = Vec::new();
    let mut quotes = quotes.iter().peekable();
    let mut pending = None;
    let mut fence = Fence::default();
    let mut end = start;
    for line in text.split_inclusive('\n').chain(std::iter::once("")) {
        end += line.len();
        while quotes
            .peek()
            .is_some_and(|quote| quote.offset < end || line.is_empty())
        {
            let quote = quotes.next().unwrap();
            pending = Some(if pending.is_none() { quote.slot } else { None });
        }
        let raw_line = line
            .strip_suffix('\n')
            .unwrap_or(line)
            .trim_end_matches('\r');
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            if preserve_layout && !line.is_empty() && !out.is_empty() {
                out.push('\n');
                out.push_str(raw_line);
            }
            continue;
        }
        let quote = pending.take().flatten();
        if super::sticker::bare_command(trimmed)
            || super::syntax::bare_web_search_command(trimmed)
            || super::syntax::bare_media_command(trimmed)
        {
            continue;
        }
        // Drop lines that are purely a fake image placeholder (e.g. `[用户发送了一张图片]`).
        let unwrapped = trimmed
            .trim_matches('`')
            .trim_start_matches(['[', '【', '(', '（'])
            .trim_end_matches([']', '】', ')', '）']);
        if trimmed != unwrapped && is_fake_media_placeholder_token(unwrapped) {
            continue;
        }
        // Drop standalone leaked JSON image payloads if brackets were completely stripped/omitted.
        if trimmed
            .strip_prefix('{')
            .map(str::trim_start)
            .unwrap_or_default()
            .as_bytes()
            .get(..8)
            .is_some_and(|head| head.eq_ignore_ascii_case(b"\"prompt\""))
            && (contains_ascii_ignore_case(trimmed, b"\"img2img\"") || trimmed.ends_with('}'))
        {
            continue;
        }

        // Remove any inline fake media placeholders like `[用户发送了一张图片]`.
        let bare_cleaned = recall::strip_bare_commands(raw_line);
        let line_str: &str = if bare_cleaned.contains(['[', '【']) {
            scratch.clear();
            let src = bare_cleaned.as_ref();
            let mut cursor = 0usize;
            let mut changed = false;
            while let Some(rel) = src[cursor..].find(['[', '【']) {
                let start = cursor + rel;
                let rest = &src[start..];
                let (open_len, close) = if rest.starts_with('[') {
                    (1, ']')
                } else {
                    ('【'.len_utf8(), '】')
                };
                let after_open = &rest[open_len..];
                let matched = INLINE_FAKE_MEDIA_PHRASES.iter().find_map(|phrase| {
                    let tail = after_open.strip_prefix(phrase)?;
                    tail.starts_with(close)
                        .then_some(open_len + phrase.len() + close.len_utf8())
                });
                if let Some(token_len) = matched {
                    if !changed {
                        scratch.reserve(src.len());
                        changed = true;
                    }
                    scratch.push_str(&src[cursor..start]);
                    cursor = start + token_len;
                } else {
                    if changed {
                        scratch.push_str(&src[cursor..start + open_len]);
                    }
                    cursor = start + open_len;
                }
            }
            if changed {
                scratch.push_str(&src[cursor..]);
                scratch.as_str()
            } else {
                src
            }
        } else {
            bare_cleaned.as_ref()
        };

        let trimmed_line = line_str.trim();
        if trimmed_line.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        if !fence.inside() {
            if let Some(slot) = quote {
                clean_quotes.push((out.len(), slot));
            }
        }
        fence.consume(trimmed_line);
        if preserve_layout {
            out.push_str(line_str);
        } else if !trimmed_line.contains([' ', '\t']) {
            out.push_str(trimmed_line);
        } else {
            let mut prev_space = false;
            for ch in trimmed_line.chars() {
                if ch == ' ' || ch == '\t' {
                    if !prev_space {
                        out.push(' ');
                        prev_space = true;
                    }
                } else {
                    out.push(ch);
                    prev_space = false;
                }
            }
        }
    }
    if preserve_layout {
        out.truncate(out.trim_end().len());
    }
    (
        ReplyBody {
            text: out,
            quotes: clean_quotes,
        },
        pending.flatten(),
    )
}
