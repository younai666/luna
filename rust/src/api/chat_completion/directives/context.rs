use crate::api::chat_completion::{ai_reply_quote, reply_quote, segmentation::Fence};
use serde_json::Value;
use std::borrow::Cow;

use super::cleaning::strip_memory_echoes;
use super::syntax::{
    consume_closing_brackets, copy_quote_anchors, is_ai_quote_label, is_partial_marker,
    leading_headers, matching_brackets, reply_header, trim_horizontal_start, QuoteAnchor, CLOSE,
    OPEN, PACE_TAG, REACTION_TAG,
};
use super::time::{HISTORY_TIME_TAG, LOCAL_TIME_TAG};
use super::{BUBBLE_TAG, RUNTIME_CONTEXT_TAG, TOOL_FALLBACK_TAG};

const REQUEST_CONTEXT_TAGS: &[&str] = &[
    LOCAL_TIME_TAG,
    HISTORY_TIME_TAG,
    reply_quote::TAG,
    RUNTIME_CONTEXT_TAG,
    TOOL_FALLBACK_TAG,
    BUBBLE_TAG,
];

pub(in crate::api::chat_completion) fn strip_request_context(raw: &str) -> Cow<'_, str> {
    match strip_context(raw, false).0 {
        Cow::Borrowed(text) => strip_memory_echoes(text),
        Cow::Owned(text) => Cow::Owned(strip_memory_echoes(&text).into_owned()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::api::chat_completion) struct FollowupDirective {
    pub delay_sec: Option<u32>,
    pub sustain: bool,
}

fn parse_followup_value(suffix: &str) -> Option<FollowupDirective> {
    let suffix = suffix.trim();
    if suffix.is_empty() {
        return Some(FollowupDirective { delay_sec: None, sustain: false });
    }
    let value = suffix.strip_prefix([':', '：'])?.trim();
    if value.eq_ignore_ascii_case("sustain") {
        return Some(FollowupDirective { delay_sec: None, sustain: true });
    }
    let (seconds, mode) = match value.split_once([':', '：']) {
        Some((seconds, mode)) if mode.trim().eq_ignore_ascii_case("sustain") => (seconds.trim(), true),
        Some(_) => return None,
        None => (value, false),
    };
    Some(FollowupDirective {
        delay_sec: Some(seconds.parse::<i64>().ok()?.clamp(3, 10) as u32),
        sustain: mode,
    })
}

fn is_pace_marker(label: &str, suffix: &str, open_count: usize) -> bool {
    (label.eq_ignore_ascii_case(PACE_TAG)
        && (open_count >= 2
            || suffix.is_empty()
            || suffix.starts_with([':', '：', '\r', '\n', ']', '】', '］', '`'])))
        || is_partial_marker(label, suffix, open_count, PACE_TAG)
}

fn wrapped_pace_value_end(suffix: &str, line_end: usize) -> Option<usize> {
    let value = suffix[..line_end].strip_prefix([':', '：'])?.trim();
    if !value.is_empty() {
        return None;
    }
    let next = suffix[line_end..]
        .strip_prefix("\r\n")
        .or_else(|| suffix[line_end..].strip_prefix('\n'))?
        .trim_start_matches([' ', '\t']);
    let close = next.find(['\r', '\n', ']', '】', '］'])?;
    let code = next[..close].trim_end_matches([' ', '\t']);
    (next[close..].starts_with(CLOSE)
        && matches!(
            code,
            "A" | "a" | "B" | "b" | "C" | "c" | "Ａ" | "ａ" | "Ｂ" | "ｂ" | "Ｃ" | "ｃ"
        ))
    .then_some(suffix.len() - next.len() + close)
}

fn quote_value_end(suffix: &str, first_boundary: usize, open_count: usize) -> usize {
    let rest = &suffix[first_boundary..];
    if !suffix.starts_with([':', '：']) {
        return first_boundary;
    }
    if rest.starts_with(OPEN) {
        // A slot cannot contain brackets. Drain nested junk on this line
        // without letting it become a separate directive.
        let mut depth = 0;
        for (offset, ch) in rest.char_indices() {
            if matches!(ch, '\r' | '\n') {
                return first_boundary + offset;
            }
            if OPEN.contains(&ch) {
                depth += 1;
            } else if CLOSE.contains(&ch) {
                if depth == 0 {
                    return first_boundary + offset;
                }
                depth -= 1;
            }
        }
        return suffix.len();
    }
    if rest.starts_with(['\r', '\n']) {
        let end = rest
            .find(|ch| OPEN.contains(&ch) || CLOSE.contains(&ch))
            .unwrap_or(rest.len());
        let closing = consume_closing_brackets(&rest[end..], open_count);
        if closing > 0
            && rest[end..end + closing]
                .chars()
                .filter(|ch| CLOSE.contains(ch))
                .count()
                == open_count
        {
            return first_boundary + end;
        }
    }
    first_boundary
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Default)]
pub(super) struct ReplyMarkers {
    pub(in crate::api::chat_completion::directives) state:
        Option<crate::living_timeline::ScheduleMutationCue>,
    pub(in crate::api::chat_completion::directives) silent: bool,
    pub(in crate::api::chat_completion::directives) checkin: bool,
    pub(in crate::api::chat_completion::directives) followup: Option<FollowupDirective>,
    pub(in crate::api::chat_completion::directives) quotes: Vec<QuoteAnchor>,
}

pub(super) fn strip_context(raw: &str, collect_quotes: bool) -> (Cow<'_, str>, ReplyMarkers) {
    if let Some(clean) = hide_bare_runtime_context(raw) {
        let (clean, markers) = strip_bracketed_context(&clean, collect_quotes);
        return (Cow::Owned(clean.into_owned()), markers);
    }
    strip_bracketed_context(raw, collect_quotes)
}

fn hide_bare_runtime_context(raw: &str) -> Option<String> {
    if !raw.as_bytes().contains(&b'_') {
        return None;
    }
    let mut clean = String::new();
    let mut line_start = 0;
    let mut copied = 0;
    let mut fence = Fence::default();
    for line in raw.split_inclusive('\n') {
        let start = line_start;
        line_start += line.len();
        let inside_fence = fence.inside();
        let is_delim = fence.consume(line);
        if start < copied || inside_fence || is_delim {
            continue;
        }
        let rest = line.trim_start_matches([' ', '\t', '\x60']);
        let Some(tag) = rest.get(..RUNTIME_CONTEXT_TAG.len()) else {
            continue;
        };
        let Some(_) = rest[RUNTIME_CONTEXT_TAG.len()..]
            .trim_start_matches([' ', '\t'])
            .strip_prefix([':', '：'])
        else {
            continue;
        };
        if !tag.eq_ignore_ascii_case(RUNTIME_CONTEXT_TAG) {
            continue;
        }
        let after_tag = start + line.len() - rest.len() + RUNTIME_CONTEXT_TAG.len();
        let payload = raw[after_tag..]
            .trim_start_matches([' ', '\t'])
            .strip_prefix([':', '：'])
            .expect("validated separator");
        let end = if payload.trim_start().starts_with('{') {
            let mut json = serde_json::Deserializer::from_str(payload).into_iter::<Value>();
            if json.next().is_some_and(|value| value.is_ok()) {
                let tail =
                    payload[json.byte_offset()..].trim_start_matches([']', '】', '］', '\x60']);
                raw.len() - tail.len()
            } else {
                raw.len()
            }
        } else {
            line_start
        };
        clean.push_str(&raw[copied..start]);
        copied = end;
    }
    if copied == 0 {
        return None;
    }
    clean.push_str(&raw[copied..]);
    Some(clean)
}

fn strip_bracketed_context(raw: &str, collect_quotes: bool) -> (Cow<'_, str>, ReplyMarkers) {
    let mut scan = raw;
    let mut copied = 0;
    let mut clean = String::new();
    let mut markers = ReplyMarkers::default();
    let mut header_end = 0;
    let mut line_end = 0;
    while let Some(open) = scan.find(OPEN) {
        let start = raw.len() - scan.len() + open;
        let tag = &raw[start..];
        scan = tag.trim_start_matches(OPEN);
        let open_count = tag[..tag.len() - scan.len()].chars().count();
        let rest = trim_horizontal_start(scan);
        let label = rest
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or_default();
        let is_runtime = label.eq_ignore_ascii_case(RUNTIME_CONTEXT_TAG);
        let is_tool_fallback = label.eq_ignore_ascii_case(TOOL_FALLBACK_TAG);
        let is_json = [reply_quote::TAG, RUNTIME_CONTEXT_TAG]
            .iter()
            .any(|tag| label.eq_ignore_ascii_case(tag));
        let is_time = [LOCAL_TIME_TAG, HISTORY_TIME_TAG]
            .iter()
            .any(|tag| label.eq_ignore_ascii_case(tag));
        let suffix = trim_horizontal_start(&rest[label.len()..]);
        let partial_at_boundary = open_count >= 2
            && (label.len() >= 8
                || label.len() >= 7
                    && HISTORY_TIME_TAG
                        .get(..label.len())
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(label))
                || label.len() >= 5
                    && RUNTIME_CONTEXT_TAG
                        .get(..label.len())
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(label)))
            && (suffix.is_empty() || suffix.starts_with(['\r', '\n', ']', '】', '］']))
            && REQUEST_CONTEXT_TAGS.iter().any(|tag| {
                tag.get(..label.len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(label))
            });
        let is_ai_quote = is_ai_quote_label(label)
            || is_partial_marker(label, suffix, open_count, ai_reply_quote::COMMAND_TAG);
        let is_pace = is_pace_marker(label, suffix, open_count);
        let is_index = label.eq_ignore_ascii_case(ai_reply_quote::INDEX_TAG)
            && (suffix.starts_with([':', '：']) || open_count >= 2);
        let is_incomplete_reaction = (open_count >= 2
            && label.eq_ignore_ascii_case(REACTION_TAG)
            && !suffix.starts_with([':', '：']))
            || ((3..REACTION_TAG.len()).contains(&label.len())
                && is_partial_marker(label, suffix, open_count, REACTION_TAG));
        let is_followup = label.eq_ignore_ascii_case("FOLLOWUP")
            || is_partial_marker(label, suffix, open_count, "FOLLOWUP");
        let companion_marker = ["STATE", "SILENT", "CHECKIN", BUBBLE_TAG].iter().any(|name| {
            label.eq_ignore_ascii_case(name) || is_partial_marker(label, suffix, open_count, name)
        });
        let is_reply_marker = companion_marker
            || is_followup
            || is_ai_quote
            || is_pace
            || is_index
            || is_incomplete_reaction;
        let (payload, stop) = if is_reply_marker {
            let end = suffix
                .find(['\r', '\n', '[', '【', '［', ']', '】', '］'])
                .unwrap_or(suffix.len());
            let end = if is_ai_quote {
                quote_value_end(suffix, end, open_count)
            } else if is_pace {
                wrapped_pace_value_end(suffix, end).unwrap_or(end)
            } else {
                end
            };
            (suffix, end)
        } else if let Some(payload) = suffix.strip_prefix([':', '：']) {
            if is_json {
                let mut json = serde_json::Deserializer::from_str(payload).into_iter::<Value>();
                if json.next().is_some_and(|value| value.is_ok()) {
                    (payload, json.byte_offset())
                } else {
                    let end = if is_runtime && payload.trim_start().starts_with('{') {
                        // A partial structured echo may put private values on following lines.
                        payload.len()
                    } else {
                        payload.find(['\r', '\n']).unwrap_or(payload.len())
                    };
                    let closer = if is_runtime && end == payload.len() {
                        None
                    } else if open_count == 1 {
                        payload[..end].find(CLOSE)
                    } else {
                        payload[..end]
                            .find("]]")
                            .or_else(|| payload[..end].find("］］"))
                            .or_else(|| payload[..end].find("】】"))
                    };
                    (payload, closer.unwrap_or(end))
                }
            } else if is_tool_fallback {
                let end = payload.find(['\r', '\n']).unwrap_or(payload.len());
                let line = &payload[..end];
                let mut depth = 0usize;
                let mut stop = end;
                let mut idx = 0usize;
                while idx < line.len() {
                    let rest = &line[idx..];
                    if rest.starts_with("[[") {
                        depth += 1;
                        idx += 2;
                    } else if rest.starts_with("]]") {
                        if depth == 0 {
                            stop = idx;
                            break;
                        }
                        depth -= 1;
                        idx += 2;
                    } else {
                        let ch = rest.chars().next().unwrap();
                        if open_count == 1 && CLOSE.contains(&ch) && depth == 0 {
                            stop = idx;
                            break;
                        }
                        idx += ch.len_utf8();
                    }
                }
                (payload, stop)
            } else if is_time {
                (
                    payload,
                    payload
                        .find(['\n', '\r', '[', '【', '［', ']', '】', '］'])
                        .unwrap_or(payload.len()),
                )
            } else {
                continue;
            }
        } else if partial_at_boundary {
            (suffix, 0)
        } else {
            continue;
        };
        scan = &payload[stop..];
        let closer = scan.trim_start_matches([' ', '\t']);
        if is_json && closer.starts_with(CLOSE) {
            scan = closer;
        }
        if is_reply_marker {
            scan = &scan[consume_closing_brackets(scan, usize::MAX)..];
        } else {
            for _ in 0..open_count {
                let Some(tail) = scan.strip_prefix(CLOSE) else {
                    break;
                };
                scan = tail;
            }
        }
        let prefix = &raw[copied..start];
        if collect_quotes
            && companion_marker
            && open_count == 2
            && !prefix.ends_with(['\x60', '\\'])
        {
            let opening = &tag[..tag.len() - tag.trim_start_matches(OPEN).len()];
            let closing = &payload[stop..payload.len() - scan.len()];
            if matching_brackets(opening, closing) {
                let value = suffix[..stop].trim();
                if label.eq_ignore_ascii_case("STATE") {
                    markers.state = value
                        .strip_prefix([':', '：'])
                        .and_then(crate::living_timeline::ScheduleMutationCue::from_directive);
                } else if value.is_empty() {
                    markers.silent |= label.eq_ignore_ascii_case("SILENT");
                    markers.checkin |= label.eq_ignore_ascii_case("CHECKIN");
                }
            }
        }
        if collect_quotes
            && is_followup
            && label.eq_ignore_ascii_case("FOLLOWUP")
            && open_count == 2
            && !prefix.ends_with(['`', '\\'])
        {
            let opening = &tag[..tag.len() - tag.trim_start_matches(OPEN).len()];
            let closing = &payload[stop..payload.len() - scan.len()];
            if matching_brackets(opening, closing)
                && strip_memory_echoes(&strip_context(scan, false).0)
                    .trim()
                    .is_empty()
            {
                markers.followup = parse_followup_value(&suffix[..stop]);
            }
        }
        if let Some(unquoted) = prefix.strip_suffix('`') {
            clean.push_str(unquoted);
            scan = scan.strip_prefix('`').unwrap_or(scan);
        } else {
            clean.push_str(if is_reply_marker {
                prefix.strip_suffix('\\').unwrap_or(prefix)
            } else {
                prefix
            });
        }
        if collect_quotes && is_ai_quote {
            if start >= line_end {
                let line_start = raw[..start].rfind(['\r', '\n']).map_or(0, |end| end + 1);
                line_end = start + raw[start..].find(['\r', '\n']).unwrap_or(raw.len() - start);
                let line = &raw[line_start..line_end];
                let tail = leading_headers(line)
                    .last()
                    .map_or(line, |header| header.tail);
                header_end = line_end - tail.trim_start().len();
            }
            // The scrub also sees quoted or malformed tags. Count those in a
            // leading group, but only an unwrapped, balanced command is actionable.
            if start - usize::from(prefix.ends_with('`')) <= header_end {
                let slot = reply_header(tag).and_then(|header| {
                    (!prefix.ends_with(['`', '\\']) && header.complete)
                        .then(|| ai_reply_quote::header_slot(header.label, header.value))
                        .flatten()
                });
                markers.quotes.push(QuoteAnchor {
                    offset: clean.len(),
                    slot,
                });
            }
        }
        copied = raw.len() - scan.len();
    }
    let clean = if copied == 0 {
        Cow::Borrowed(raw)
    } else {
        clean.push_str(&raw[copied..]);
        Cow::Owned(clean)
    };
    #[derive(Clone, Copy)]
    enum BareMarker {
        Context,
        Quote,
        Pace,
        Reaction,
        State,
        Followup,
        Silent,
        Checkin,
    }
    fn bare_kind(line: &str) -> Option<BareMarker> {
        let line = line.trim().trim_start_matches('`');
        let &first = line.as_bytes().first()?;
        if !matches!(
            first.to_ascii_uppercase(),
            b'Q' | b'U' | b'P' | b'R' | b'L' | b'C' | b'S' | b'F'
        ) {
            return None;
        }
        let end = line
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(line.len());
        let label = &line[..end];
        let suffix = line[end..].trim_start_matches([' ', '\t']);
        let payload = suffix.strip_prefix([':', '：']);
        let before_close = suffix.split(CLOSE).next().unwrap_or(suffix).trim_end_matches('`');
        let exact_standalone = suffix.trim_end_matches('`').is_empty();
        let empty_payload = payload.is_some_and(|value| value.trim_end_matches('`').trim().is_empty());
        if is_ai_quote_label(label)
            && (payload.is_some()
                || suffix.is_empty()
                || suffix.starts_with(CLOSE)
                || suffix == "`")
        {
            Some(BareMarker::Quote)
        } else if label.eq_ignore_ascii_case(PACE_TAG)
            && (payload.is_some() || suffix.starts_with(CLOSE))
        {
            Some(BareMarker::Pace)
        } else if label.eq_ignore_ascii_case(REACTION_TAG)
            && (payload.is_some() || suffix.starts_with(CLOSE))
        {
            Some(BareMarker::Reaction)
        } else if label.eq_ignore_ascii_case("STATE")
            && payload.is_some_and(|p| label == "STATE" || p.contains(['|', '｜']) || p.contains(CLOSE))
        {
            Some(BareMarker::State)
        } else if label.eq_ignore_ascii_case("FOLLOWUP")
            && (suffix.starts_with(CLOSE)
                || (payload.is_some() && parse_followup_value(before_close).is_some())
                || (label == "FOLLOWUP" && (exact_standalone || empty_payload)))
        {
            Some(BareMarker::Followup)
        } else if label.eq_ignore_ascii_case("SILENT")
            && (suffix.starts_with(CLOSE) || (label == "SILENT" && (exact_standalone || empty_payload)))
        {
            Some(BareMarker::Silent)
        } else if label.eq_ignore_ascii_case("CHECKIN")
            && (suffix.starts_with(CLOSE) || (label == "CHECKIN" && (exact_standalone || empty_payload)))
        {
            Some(BareMarker::Checkin)
        } else if (payload.is_some()
            && REQUEST_CONTEXT_TAGS
                .iter()
                .any(|tag| tag.eq_ignore_ascii_case(label)))
            || (label.eq_ignore_ascii_case(ai_reply_quote::INDEX_TAG)
            && payload.is_some_and(|payload| {
                let index = payload.trim().trim_end_matches(['`', ']', '】', '］']);
                !index.is_empty()
                    && index.as_bytes()[0].is_ascii_digit()
                    && index
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'p' | b'P'))
            }))
        {
            Some(BareMarker::Context)
        } else {
            None
        }
    }
    let mut fence = Fence::default();
    let mut remaining = std::mem::take(&mut markers.quotes).into_iter().peekable();
    let mut stripped = String::new();
    let mut copied = 0;
    let mut end = 0;
    for line in clean.split_inclusive('\n') {
        let start = end;
        end += line.len();
        let inside = fence.inside();
        let delimiter = fence.consume(line);
        let Some(marker) = bare_kind(line).filter(|marker| {
            !(inside || delimiter)
                && (!matches!(marker, BareMarker::State) || !line.trim_start().starts_with('`'))
        }) else {
            continue;
        };
        let retained_start = if !matches!(marker, BareMarker::Context) {
            // A missing opening bracket can still have an unambiguous end.
            line.find(CLOSE).map_or(end, |close| {
                end - line[close..].trim_start_matches(CLOSE).trim_start_matches('`').len()
            })
        } else {
            end
        };
        copy_quote_anchors(&mut remaining, copied..start, stripped.len(), &mut markers.quotes);
        stripped.push_str(&clean[copied..start]);
        copied = retained_start;
    }
    copy_quote_anchors(&mut remaining, copied..clean.len() + 1, stripped.len(), &mut markers.quotes);
    if copied == 0 {
        (clean, markers)
    } else {
        stripped.push_str(&clean[copied..]);
        (Cow::Owned(stripped), markers)
    }
}
