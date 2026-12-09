use crate::api::chat_completion::{ai_reply_quote, ReplyTypingRhythm};

pub(super) const REMEMBER_TAG: &str = "REMEMBER";

pub(super) const MEM_SEARCH_TAG: &str = "MEM_SEARCH";

pub(super) const FORGET_TAG: &str = "FORGET";

pub(super) const PACE_TAG: &str = "PACE";
pub(super) const WEB_SEARCH_TAG: &str = "WEB_SEARCH";

pub(super) const REACTION_TAG: &str = "REACT";

pub(in crate::api::chat_completion) const OPEN: [char; 3] = ['[', '【', '［'];

pub(in crate::api::chat_completion) const CLOSE: [char; 3] = [']', '】', '］'];

include!(concat!(env!("OUT_DIR"), "/reaction_emojis.rs"));

pub(super) fn is_valid_reaction_emoji(candidate: &str) -> bool {
    // Match the complete Unicode emoji, including any joiners and modifiers.
    // The fully qualified form keeps bare punctuation in text presentation out.
    candidate.len() <= 36
        && EMOJI_OFFSETS
            .binary_search_by(|&offset| {
                let sequence = EMOJI_TEXT[usize::from(offset)..]
                    .split_once('\n')
                    .expect("generated emoji separator")
                    .0;
                sequence.cmp(candidate)
            })
            .is_ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DirectiveKind {
    React,
    Status,
    Recall,
    Remember,
    Forget,
    MemorySearch,
    WebSearch,
    GenImage,
    GenGif,
    Sticker,
    LocalizedSticker,
}

pub(super) fn match_directive_header(after_open: &str) -> Option<(DirectiveKind, usize)> {
    let ws_len = after_open.len() - after_open.trim_start().len();
    let rest = &after_open[ws_len..];
    const HEADERS: &[(&str, DirectiveKind)] = &[
        ("GEN_IMAGE", DirectiveKind::GenImage),
        ("GEN IMAGE", DirectiveKind::GenImage),
        ("GEN_GIF", DirectiveKind::GenGif),
        ("GEN GIF", DirectiveKind::GenGif),
        ("STATUS", DirectiveKind::Status),
        (REACTION_TAG, DirectiveKind::React),
    ];
    for &(kw, kind) in HEADERS {
        if rest.len() >= kw.len()
            && rest.is_char_boundary(kw.len())
            && rest[..kw.len()].eq_ignore_ascii_case(kw)
        {
            let after_kw = &rest[kw.len()..];
            let sep_ws = after_kw.len() - after_kw.trim_start().len();
            let after_sep_ws = &after_kw[sep_ws..];
            if let Some(colon) = after_sep_ws.chars().next() {
                if colon == ':' || colon == '：' {
                    return Some((kind, ws_len + kw.len() + sep_ws + colon.len_utf8()));
                }
                // Tolerate missing colon for JSON image directives, e.g. `[GEN_IMAGE {"prompt":...}]`.
                if matches!(kind, DirectiveKind::GenImage | DirectiveKind::GenGif) && colon == '{' {
                    return Some((kind, ws_len + kw.len() + sep_ws));
                }
            }
        }
    }
    None
}

pub(super) fn partial_media_header(after_open: &str, open_count: usize) -> Option<usize> {
    let rest = trim_horizontal_start(after_open);
    let label = rest
        .split(|ch: char| !ch.is_ascii_alphabetic() && ch != '_')
        .next()?;
    let suffix = trim_horizontal_start(&rest[label.len()..]);
    (label.len() >= 3
        && ["GEN_IMAGE", "GEN_GIF", "STATUS"]
            .into_iter()
            .any(|name| is_partial_marker(label, suffix, open_count, name)))
    .then_some(after_open.len() - suffix.len())
}

pub(super) fn bare_media_command(line: &str) -> bool {
    let line = line.trim_start_matches('`').trim_start();
    matches!(
        match_directive_header(line),
        Some((DirectiveKind::GenImage | DirectiveKind::GenGif | DirectiveKind::Status, _))
    )
}

pub(super) fn web_search_header(after_open: &str, open_count: usize) -> Option<usize> {
    let rest = trim_horizontal_start(after_open);
    for name in [WEB_SEARCH_TAG, "WEB SEARCH"] {
        let Some(label) = rest
            .get(..name.len())
            .filter(|label| label.eq_ignore_ascii_case(name))
        else {
            continue;
        };
        let tail = &rest[label.len()..];
        let suffix = trim_horizontal_start(tail);
        let payload = suffix.strip_prefix([':', '：']);
        if let Some(payload) = payload {
            return Some(after_open.len() - payload.len());
        }
        if open_count >= 2
            && (tail.is_empty() || tail.starts_with(char::is_whitespace) || tail.starts_with(CLOSE))
        {
            return Some(after_open.len() - suffix.len());
        }
    }
    let label = rest
        .split(|ch: char| !ch.is_ascii_alphabetic() && ch != '_')
        .next()?;
    let suffix = trim_horizontal_start(&rest[label.len()..]);
    (open_count >= 2
        && (4..WEB_SEARCH_TAG.len()).contains(&label.len())
        && WEB_SEARCH_TAG.starts_with(&label.to_ascii_uppercase())
        && (suffix.is_empty() || suffix.starts_with([':', '：', '\r', '\n', ']', '】', '］'])))
    .then_some(after_open.len() - suffix.len())
}

pub(super) fn bare_web_search_command(line: &str) -> bool {
    let line = line.trim_start_matches('`').trim_start();
    web_search_header(line, 0).is_some()
}

pub(super) fn memory_header(after_open: &str, open_count: usize) -> Option<(DirectiveKind, usize)> {
    let rest = trim_horizontal_start(after_open);
    let label = rest
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()?;
    let suffix = trim_horizontal_start(&rest[label.len()..]);
    [
        (REMEMBER_TAG, DirectiveKind::Remember),
        (FORGET_TAG, DirectiveKind::Forget),
        (MEM_SEARCH_TAG, DirectiveKind::MemorySearch),
    ]
    .into_iter()
    .find_map(|(tag, kind)| {
        ((label.eq_ignore_ascii_case(tag) && (open_count >= 2 || suffix.starts_with([':', '：'])))
            || ((3..tag.len()).contains(&label.len())
                && is_partial_marker(label, suffix, open_count, tag)))
        .then_some((kind, after_open.len() - suffix.len()))
    })
}

pub(super) fn memory_payload(body: &str) -> (&str, &str) {
    let same_line = body
        .find(['\r', '\n', ']', '】', '］'])
        .unwrap_or(body.len());
    let rest = &body[same_line..];
    let end = if rest.starts_with(['\r', '\n']) {
        // A malformed wrapped tag is still private when its closer is on a later line.
        rest.find(|c| OPEN.contains(&c) || CLOSE.contains(&c))
            .filter(|next| {
                ["]]", "】】", "］］"]
                    .iter()
                    .any(|close| rest[*next..].starts_with(close))
            })
            .map_or(same_line, |next| same_line + next)
    } else if body[..same_line].contains(OPEN) && rest.starts_with(CLOSE) {
        // Keep a malformed nested payload hidden through its outer closer.
        let line = &rest[..rest.find(['\r', '\n']).unwrap_or(rest.len())];
        ["]]", "】】", "］］"]
            .iter()
            .filter_map(|close| line.find(close))
            .min()
            .map_or(same_line, |next| same_line + next)
    } else {
        same_line
    };
    let closing_len = consume_closing_brackets(&body[end..], usize::MAX);
    (&body[..end], &body[end..end + closing_len])
}

pub(in crate::api::chat_completion) fn trim_horizontal_start(text: &str) -> &str {
    text.trim_start_matches(|ch: char| ch.is_whitespace() && !matches!(ch, '\n' | '\r'))
}

pub(in crate::api::chat_completion) fn matching_brackets(opening: &str, closing: &str) -> bool {
    (1..=2).contains(&opening.chars().count())
        && opening
            .chars()
            .rev()
            .map(|ch| match ch {
                '[' => ']',
                '［' => '］',
                _ => '】',
            })
            .eq(closing.chars().filter(|ch| !ch.is_whitespace()))
}

pub(super) fn consume_closing_brackets(s: &str, max_brackets: usize) -> usize {
    let mut rest = s;
    for _ in 0..max_brackets {
        let Some(tail) = trim_horizontal_start(rest).strip_prefix(CLOSE) else {
            break;
        };
        rest = tail;
    }
    s.len() - rest.len()
}

pub(super) fn is_ai_quote_label(label: &str) -> bool {
    let canonical = ai_reply_quote::COMMAND_TAG;
    label.get(..canonical.len()).is_some_and(|prefix| {
        prefix.eq_ignore_ascii_case(canonical)
            && label[canonical.len()..]
                .trim_start_matches('_')
                .bytes()
                .all(|byte| byte.is_ascii_digit())
    })
}

pub(super) struct ReplyHeader<'a> {
    pub(in crate::api::chat_completion::directives) label: &'a str,
    pub(in crate::api::chat_completion::directives) value: &'a str,
    pub(in crate::api::chat_completion::directives) tail: &'a str,
    pub(in crate::api::chat_completion::directives) complete: bool,
    pub(in crate::api::chat_completion::directives) closed: &'a str,
}

pub(super) fn reply_header(raw: &str) -> Option<ReplyHeader<'_>> {
    let head = raw.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}');
    let tag = head.strip_prefix('`').unwrap_or(head);
    let opened = tag.trim_start_matches(OPEN);
    if opened.len() == tag.len() {
        return None;
    }
    let open = &tag[..tag.len() - opened.len()];
    let (payload, closing) = opened.split_at(
        opened
            .find(['\r', '\n', '[', '【', '［', ']', '】', '］'])
            .unwrap_or(opened.len()),
    );
    let (closed, tail) = closing.split_at(consume_closing_brackets(closing, usize::MAX));
    let (label, value) = payload
        .split_once([':', '：'])
        .map_or((payload.trim(), ""), |(label, value)| {
            (label.trim(), value.trim())
        });
    if closed.is_empty()
        || !(is_ai_quote_label(label)
            || label.eq_ignore_ascii_case(PACE_TAG)
            || label.eq_ignore_ascii_case(REACTION_TAG))
    {
        return None;
    }
    let wrapped = tag.len() != head.len();
    Some(ReplyHeader {
        label,
        value,
        tail: if wrapped {
            tail.strip_prefix('`').unwrap_or(tail)
        } else {
            tail
        },
        complete: matching_brackets(open, closed) && (!wrapped || tail.starts_with('`')),
        closed,
    })
}

pub(super) fn leading_headers(mut raw: &str) -> impl Iterator<Item = ReplyHeader<'_>> {
    std::iter::from_fn(move || {
        let header = reply_header(raw)?;
        raw = header.tail;
        Some(header)
    })
}

pub(super) fn leading_typing_rhythm(raw: &str) -> ReplyTypingRhythm {
    leading_headers(raw)
        .find(|header| {
            header.complete
                && header.label.eq_ignore_ascii_case(PACE_TAG)
                && header.closed.chars().all(|ch| CLOSE.contains(&ch))
        })
        .map_or(ReplyTypingRhythm::Steady, |header| match header.value {
            "B" | "b" | "Ｂ" | "ｂ" => ReplyTypingRhythm::SinglePause,
            "C" | "c" | "Ｃ" | "ｃ" => ReplyTypingRhythm::DoublePause,
            _ => ReplyTypingRhythm::Steady,
        })
}

pub(super) fn is_partial_marker(label: &str, suffix: &str, open_count: usize, tag: &str) -> bool {
    open_count >= 2
        && !label.is_empty()
        && (suffix.is_empty() || suffix.starts_with([':', '：', '\r', '\n', ']', '】', '］', '`']))
        && tag
            .get(..label.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(label))
}

#[derive(Clone, Copy)]
pub(super) struct QuoteAnchor {
    pub(in crate::api::chat_completion::directives) offset: usize,
    pub(in crate::api::chat_completion::directives) slot: Option<usize>,
}

// Move anchors alongside retained text. Anything inside a discarded payload
// is skipped, so hidden instructions cannot contribute a quote to the reply.
pub(super) fn copy_quote_anchors(
    remaining: &mut std::iter::Peekable<impl Iterator<Item = QuoteAnchor>>,
    range: std::ops::Range<usize>,
    output_start: usize,
    output: &mut Vec<QuoteAnchor>,
) {
    while remaining
        .peek()
        .is_some_and(|quote| quote.offset < range.end)
    {
        let quote = remaining.next().unwrap();
        if quote.offset >= range.start {
            output.push(QuoteAnchor {
                offset: output_start + quote.offset - range.start,
                slot: quote.slot,
            });
        }
    }
}
