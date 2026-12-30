use crate::api::chat_completion::recall;
use crate::api::chat_completion::segmentation::{preserves_layout, Fence, ReplyBody};
use std::borrow::Cow;

const STATUS_LABELS: &[&str] = &[
    "睡觉中", "睡眠中", "已入睡", "补觉中", "忙碌", "忙碌中", "正忙", "离线", "免打扰", "挂机中",
];

pub(crate) fn status_tag_len(text: &str) -> Option<usize> {
    let close = match text.chars().next()? {
        '[' => ']',
        '【' => '】',
        '［' => '］',
        '(' => ')',
        '（' => '）',
        _ => return None,
    };
    let body = &text[close.len_utf8()..];
    let trimmed = body.trim_start_matches([' ', '\t', '　']);
    STATUS_LABELS.iter().find_map(|label| {
        let after = trimmed.strip_prefix(label)?.trim_start_matches([' ', '\t', '　']);
        after.strip_prefix(close).map(|tail| text.len() - tail.len())
    })
}

pub(crate) fn is_chat_timestamp(text: &str) -> bool {
    match text.as_bytes() {
        [h1, h2, b':', m1, m2] => [h1, h2, m1, m2].into_iter().all(u8::is_ascii_digit)
            && crate::chat_time::parse_time_fmt("%H:%M", text).is_some(),
        [year @ .., b' ', h1, h2, b':', m1, m2] if year.len() == 10 => {
            [h1, h2, m1, m2].into_iter().all(u8::is_ascii_digit)
                && year.iter().enumerate().all(|(i, b)| if i == 4 || i == 7 { *b == b'-' } else { b.is_ascii_digit() })
                && crate::chat_time::parse_datetime_fmt("%Y-%m-%d %H:%M", text).is_some()
        }
        _ => false,
    }
}

use super::media::{
    is_fake_media_placeholder_token, match_described_media_placeholder, INLINE_FAKE_MEDIA_PHRASES,
};
use super::syntax::{copy_quote_anchors, QuoteAnchor};
use super::syntax::{
    memory_header, memory_payload, trim_horizontal_start, CLOSE, FORGET_TAG, MEM_SEARCH_TAG, OPEN,
    REMEMBER_TAG,
};

fn match_recalled_placeholder(after_open: &str, close: char) -> Option<usize> {
    let trimmed = after_open.trim_start_matches([' ', '\t']);
    let rest = trimmed.strip_prefix("已撤回一条消息")?.trim_start_matches([' ', '\t']);
    rest.starts_with(close)
        .then_some(after_open.len() - rest.len() + close.len_utf8())
}

fn find_closing_backticks(s: &str, count: usize) -> Option<usize> {
    let mut i = 0usize;
    while let Some(rel) = s[i..].find('`') {
        let start = i + rel;
        let run = s[start..].bytes().take_while(|&b| b == b'`').count();
        if run == count {
            return Some(start + run);
        }
        i = start + run;
    }
    None
}

fn strip_bracketed_placeholders(src: &str, strip_media: bool) -> Cow<'_, str> {
    let openers: &[char] = if strip_media { &['[', '【', '［', '(', '（'] } else { &OPEN };
    if !src.contains(openers) {
        return Cow::Borrowed(src);
    }
    let mut out = String::new();
    let mut copied = 0usize;
    let mut cursor = 0usize;
    let mut stripped_leading_line = None;
    while cursor < src.len() {
        let rest = &src[cursor..];
        let Some(rel) = rest.find(|ch| ch == '`' || openers.contains(&ch)) else {
            break;
        };
        let pos = cursor + rel;
        let at = &src[pos..];
        if at.starts_with('`') {
            let ticks = at.bytes().take_while(|&b| b == b'`').count();
            if let Some(close_end) = find_closing_backticks(&at[ticks..], ticks) {
                cursor = pos + ticks + close_end;
            } else {
                cursor = pos + ticks;
            }
            continue;
        }
        let open_ch = at.chars().next().expect("non-empty open match");
        let open_len = open_ch.len_utf8();
        let after_open = &at[open_len..];
        let line_start_pos = src[..pos].rfind('\n').map_or(0, |idx| idx + 1);
        let at_line_start = src[line_start_pos..pos].trim().is_empty()
            || (stripped_leading_line == Some(line_start_pos) && src[copied..pos].trim().is_empty());
        let matched = (strip_media && at_line_start)
            .then(|| status_tag_len(at))
            .flatten()
            .map(|len| len - open_len)
            .or_else(|| {
                let close_ch = match open_ch {
                    '[' => ']',
                    '【' => '】',
                    '［' => '］',
                    _ => return None,
                };
                match_recalled_placeholder(after_open, close_ch).or_else(|| {
                    if !strip_media || !at_line_start {
                        return None;
                    }
                    INLINE_FAKE_MEDIA_PHRASES
                        .iter()
                        .find_map(|phrase| {
                            let tail = after_open.strip_prefix(phrase)?;
                            tail.starts_with(close_ch)
                                .then_some(phrase.len() + close_ch.len_utf8())
                        })
                        .or_else(|| match_described_media_placeholder(after_open, close_ch))
                })
            });
        if let Some(inner_and_close_len) = matched {
            if at_line_start {
                stripped_leading_line = Some(line_start_pos);
            }
            if out.is_empty() {
                out.reserve(src.len());
            }
            out.push_str(&src[copied..pos]);
            let mut after_token = pos + open_len + inner_and_close_len;
            let prev_space = out.ends_with([' ', '\t']);
            let next_space = src[after_token..].starts_with([' ', '\t']);
            if (prev_space || out.is_empty()) && next_space {
                after_token += 1;
            }
            if out.ends_with('`') && src[after_token..].starts_with('`') {
                out.push(' ');
            }
            copied = after_token;
            cursor = after_token;
        } else {
            cursor = pos + open_len;
        }
    }
    if copied == 0 {
        return Cow::Borrowed(src);
    }
    out.push_str(&src[copied..]);
    Cow::Owned(out)
}

pub(crate) fn strip_recalled_placeholders(line: &str) -> Cow<'_, str> {
    strip_bracketed_placeholders(line, false)
}

pub(super) fn strip_bare_memory_commands<'a>(
    text: &'a str,
    quotes: &mut Vec<QuoteAnchor>,
) -> Cow<'a, str> {
    let mut remaining = std::mem::take(quotes).into_iter().peekable();
    let mut keep_from = 0;
    let mut clean = String::new();
    let mut after_line = 0;
    let mut fence = Fence::default();
    for line in text.split_inclusive('\n') {
        let start = after_line;
        after_line += line.len();
        let inside_fence = fence.inside();
        let is_delim = fence.consume(line);
        if inside_fence || is_delim {
            continue;
        }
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

fn timeline_echo(line: &str) -> bool {
    if let Some(state) = line.strip_prefix("当下状态").and_then(|s| s.strip_prefix(['：', ':'])) {
        return state.split(['｜', '|']).skip(1).any(|field| {
            field.trim_start().strip_prefix("忙闲").is_some_and(|s| s.starts_with(['：', ':']))
        });
    }
    if let Some(time) = line.strip_prefix("当前时间").and_then(|s| s.strip_prefix(['：', ':'])) {
        let time = time.trim_start();
        return time.get(..16).is_some_and(is_chat_timestamp)
            && (time[16..].starts_with("（周") || time[16..].starts_with("(周")
                || time[16..].split(['｜', '|']).skip(1).any(|field| {
                    field.trim_start().strip_prefix("距上次对话").is_some_and(|s| s.starts_with(['：', ':']))
                }));
    }
    line.strip_prefix("天气参考").and_then(|s| s.strip_prefix(['：', ':']))
        .is_some_and(|s| {
            let s = s.trim();
            !s.is_empty()
                && (s.contains(['｜', '|'])
                    || s.contains("℃")
                    || s.contains("°C")
                    || s.contains("°F"))
        })
}

fn runtime_json_echo(line: &str) -> bool {
    if !line.starts_with('{') || !line.ends_with('}') {
        return false;
    }
    serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(line).is_ok_and(|object| {
        ["bubble_budget", "quote_targets", "away_members", "my_last_spoke_ago"]
            .iter().any(|key| object.contains_key(*key))
    })
}

pub(super) fn strip_background_echoes<'a>(
    raw: &'a str,
    mut quotes: Option<&mut Vec<QuoteAnchor>>,
) -> Cow<'a, str> {
    let mut fence = Fence::default();
    let mut copied = 0;
    let mut end = 0;
    let mut clean = String::new();
    let mut remaining = quotes
        .as_deref_mut()
        .map(|q| std::mem::take(q).into_iter().peekable());
    let mut shifted = Vec::new();
    for line in raw.split_inclusive('\n') {
        let start = end;
        end += line.len();
        let is_code = fence.consume(line);
        let trimmed = line.trim();
        if !is_code && (timeline_echo(trimmed) || runtime_json_echo(trimmed)) {
            if let Some(rem) = remaining.as_mut() {
                copy_quote_anchors(rem, copied..start, clean.len(), &mut shifted);
            }
            clean.push_str(&raw[copied..start]);
            copied = end;
        }
    }
    if copied == 0 {
        if let (Some(out), Some(rem)) = (quotes, remaining) {
            *out = rem.collect();
        }
        Cow::Borrowed(raw)
    } else {
        if let (Some(out), Some(mut rem)) = (quotes, remaining) {
            copy_quote_anchors(&mut rem, copied..raw.len() + 1, clean.len(), &mut shifted);
            *out = shifted;
        }
        clean.push_str(&raw[copied..]);
        Cow::Owned(clean)
    }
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
        let inside_fence = fence.inside();
        let raw_line = if inside_fence {
            raw_line
        } else {
            crate::api::voice::strip_history_prefix(raw_line)
        };
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            if preserve_layout && !line.is_empty() && !out.is_empty() {
                out.push('\n');
                out.push_str(raw_line);
            }
            continue;
        }
        let quote = pending.take().flatten();
        if !inside_fence
            && (super::sticker::bare_command(trimmed)
                || super::syntax::bare_web_search_command(trimmed)
                || super::syntax::bare_media_command(trimmed))
        {
            continue;
        }
        // Drop standalone lines that are purely a fake image placeholder (e.g. `[图片]` / `[用户发送了一张图片]`),
        // skipping code blocks and inline backticks.
        if !inside_fence && !trimmed.starts_with('`') {
            let unwrapped = trimmed
                .trim_start_matches(['[', '【', '［', '(', '（'])
                .trim_end_matches([']', '】', '］', ')', '）']);
            if trimmed != unwrapped && is_fake_media_placeholder_token(unwrapped) {
                continue;
            }
        }
        // Drop standalone leaked JSON image payloads if brackets were completely stripped/omitted.
        if !inside_fence
            && trimmed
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

        // Remove inline placeholders (`[图片: 描述]`, `[用户发送了一张图片]`, `[已撤回一条消息]`)
        // outside code blocks and inline backticks.
        let bare_cleaned = if inside_fence {
            Cow::Borrowed(raw_line)
        } else {
            recall::strip_bare_commands(raw_line)
        };
        let stripped = if inside_fence {
            bare_cleaned
        } else {
            strip_bracketed_placeholders(bare_cleaned.as_ref(), true)
        };
        let line_str: &str = stripped.as_ref();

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
