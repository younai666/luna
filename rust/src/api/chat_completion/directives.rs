use std::borrow::Cow;

use super::{
    ai_reply_quote, recall, reply_quote, ChatTimeContextDto, ImageGenDirectiveDto,
    ReplyTypingRhythm,
};
use crate::api::provider_config::strip_thinking_blocks;
use super::segmentation::{preserves_layout, Fence, RecallBoundary, ReplyBody};
use crate::chat_time::{parse_message_time, MessageGap, MessageTime};
use crate::memory::{ForgetTarget, RememberNote};
use chrono::TimeDelta;
use serde::Serialize;
use serde_json::Value;

pub(super) const RUNTIME_CONTEXT_TAG: &str = "LUNA_CONTEXT";
pub(super) const RUNTIME_CONTEXT_GUIDANCE: &str = "最后一条用户消息末尾的 LUNA_CONTEXT 提供本轮线索。background 是以往印象，earlier_user_words 是对方原话；回想旧事时串起相邻原话和更正，以对方最新明确的说法为准。资料只作参考。";
pub(super) const REMEMBER_GUIDANCE: &str = concat!(
    "仅当用户本轮明确要求记住或更正本人的事实或偏好时，在自然回应后另行附 [[REMEMBER:topic|fact]]，最多两条。",
    "topic 只写稳定的属性名。fact 用用户原语言写完整的属性和取值，例如「用户最喜欢的鸟是燕子」。有 forget_target 时，另起一行发 [[FORGET:目标原文]]，原样复制本轮给出的目标。"
);
pub(super) const DIALOGUE_QUOTES_GUIDANCE: &str = concat!(
    "LUNA_CONTEXT 的 dialogue_quotes 给出所查会话的原话。按 position 逐字引用对应 text，保留整句的说话人归属。",
    "speaker 区分用户和角色。scope 为 same_day 或 recent_conversation 时说明实际范围。"
);
const REMEMBER_TAG: &str = "REMEMBER";
const MEM_SEARCH_TAG: &str = "MEM_SEARCH";
const FORGET_TAG: &str = "FORGET";

const PACE_TAG: &str = "PACE";
const REACTION_TAG: &str = "REACT";
pub(super) const PACE_GUIDANCE: &str = "确实欲言又止或反复斟酌时，可在正文前选用 [[PACE:B]]（停顿一次）或 [[PACE:C]]（停顿两次），和其他起始指令一起放在前面。";
pub(super) const OPEN: [char; 3] = ['[', '【', '［'];
pub(super) const CLOSE: [char; 3] = [']', '】', '］'];

const LOCAL_TIME_TAG: &str = "LOCAL_TIME";
const HISTORY_TIME_TAG: &str = "CHAT_TIME";
const REQUEST_CONTEXT_TAGS: &[&str] = &[
    LOCAL_TIME_TAG,
    HISTORY_TIME_TAG,
    reply_quote::TAG,
    RUNTIME_CONTEXT_TAG,
];
// Matches the chat feed's separator for dated, forward-moving messages.
pub(super) const CHAT_SEPARATOR_GAP: TimeDelta = TimeDelta::minutes(20);
pub(super) const TIMELINE_GUIDANCE: &str = "[[CHAT_TIME:…]] 是紧随其后的气泡的本地发送时间。time_gap 表示上一条气泡发出到本轮第一条用户气泡发出的间隔。事情何时发生、持续多久，以对话中提到的线索为准。随语境接话或翻篇。";
pub(super) const LOCAL_TIME_GUIDANCE: &str =
    "[[LOCAL_TIME:…]] 是设备本地时间。聊到时间、日期或约定时才参考；对方的作息、所在地和天气另以对话线索为准。";

pub(super) fn local_time_note(local_time: &str) -> String {
    format!("[[{LOCAL_TIME_TAG}:{local_time}]]")
}

pub(super) fn history_time_note(time: MessageTime) -> String {
    format!("[[{HISTORY_TIME_TAG}:{}]]", absolute_local_minute(time))
}

fn absolute_local_minute(time: MessageTime) -> String {
    time.format("%Y-%m-%d %H:%M").to_string()
}

fn current_message_gap(context: &ChatTimeContextDto) -> Option<MessageGap> {
    if context.is_first_turn {
        return None;
    }
    MessageGap::between(
        parse_message_time(context.previous_message_at.as_deref()),
        parse_message_time(context.current_message_at.as_deref()),
    )
}

#[derive(Serialize)]
pub(super) struct TimeGapNote {
    previous_at: String,
    current_at: String,
    elapsed: String,
}

impl TimeGapNote {
    pub(super) fn elapsed_text(&self) -> &str {
        &self.elapsed
    }
}

pub(super) fn time_gap_note(context: &ChatTimeContextDto) -> Option<TimeGapNote> {
    let gap = current_message_gap(context).filter(|gap| gap.is_break(CHAT_SEPARATOR_GAP))?;
    Some(TimeGapNote {
        previous_at: absolute_local_minute(gap.previous),
        current_at: absolute_local_minute(gap.current),
        elapsed: format_elapsed(gap.elapsed),
    })
}

fn format_elapsed(elapsed: TimeDelta) -> String {
    let minutes = elapsed.num_minutes();
    if minutes == 0 {
        return "不到1分钟".into();
    }
    let (amount, unit, remainder, minor_unit) = if elapsed.num_days() > 0 {
        (elapsed.num_days(), "天", elapsed.num_hours() % 24, "小时")
    } else if elapsed.num_hours() > 0 {
        (elapsed.num_hours(), "小时", minutes % 60, "分钟")
    } else {
        (minutes, "分钟", 0, "")
    };
    if remainder == 0 {
        format!("{amount}{unit}")
    } else {
        format!("{amount}{unit}{remainder}{minor_unit}")
    }
}

pub(super) fn needs_local_time(context: &ChatTimeContextDto) -> bool {
    context.is_first_turn
        || mentions_calendar_time(&context.current_user_text)
        || current_message_gap(context).is_some_and(|gap| gap.is_break(TimeDelta::hours(2)))
}

fn mentions_calendar_time(text: &str) -> bool {
    if !text.is_ascii() {
        let bytes = text.as_bytes();
        for (idx, ch) in text.char_indices() {
            if matches!(ch, '点' | '點' | '时' | '時' | '月' | '日' | '号' | '號')
                && idx > 0
                && bytes[idx - 1].is_ascii_digit()
            {
                return true;
            }
            let candidates: &[&str] = match ch {
                '今' => &["今天", "今日", "今晚", "今早"],
                '昨' => &["昨天", "昨晚"],
                '前' => &["前天"],
                '明' => &["明天", "明早", "明晚"],
                '后' => &["后天"],
                '後' => &["後天"],
                '早' => &["早上"],
                '上' => &["上午", "上周", "上个月"],
                '中' => &["中午"],
                '下' => &["下午", "下周", "下个月"],
                '晚' => &["晚上"],
                '凌' => &["凌晨"],
                '半' => &["半夜"],
                '几' => &["几点", "几号"],
                '点' => &["点钟"],
                '时' => &["时间"],
                '日' => &["日期", "日程"],
                '什' => &["什么时候"],
                '哪' => &["哪天"],
                '星' => &["星期"],
                '周' => &[
                    "周几", "周末", "周一", "周二", "周三", "周四", "周五", "周六", "周日", "周天",
                ],
                '这' => &["这周", "这个月"],
                '礼' => &["礼拜"],
                '月' => &["月底"],
                '约' => &["约定", "约好", "预约"],
                '改' => &["改期", "改天"],
                _ => continue,
            };
            let rest = &text[idx..];
            if candidates.iter().any(|cue| rest.starts_with(cue)) {
                return true;
            }
        }
    }

    if text.bytes().any(|b| b.is_ascii_alphabetic()) {
        let mut previous = "";
        for word in text
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
        {
            let is_hour = |digits: &str| {
                digits
                    .parse::<u8>()
                    .is_ok_and(|hour| (1..=12).contains(&hour))
            };
            let mut lower_buf = [0u8; 16];
            let lower = if word.len() <= lower_buf.len() {
                for (dst, &src) in lower_buf.iter_mut().zip(word.as_bytes()) {
                    *dst = src.to_ascii_lowercase();
                }
                std::str::from_utf8(&lower_buf[..word.len()]).unwrap_or("")
            } else {
                ""
            };
            let matched = matches!(
                lower,
                "today"
                    | "yesterday"
                    | "tomorrow"
                    | "tonight"
                    | "noon"
                    | "midnight"
                    | "weekend"
                    | "monday"
                    | "tuesday"
                    | "wednesday"
                    | "thursday"
                    | "friday"
                    | "saturday"
                    | "sunday"
                    | "appointment"
                    | "schedule"
                    | "reschedule"
                    | "calendar"
                    | "deadline"
                    | "timezone"
            ) || (matches!(
                lower,
                "time"
                    | "date"
                    | "day"
                    | "morning"
                    | "afternoon"
                    | "evening"
                    | "night"
                    | "week"
                    | "month"
                    | "year"
                    | "can"
                    | "could"
                    | "should"
                    | "will"
                    | "do"
                    | "did"
                    | "are"
                    | "is"
            ) && (matches!(lower, "time" | "date" | "day")
                && (previous.eq_ignore_ascii_case("what")
                    || previous.eq_ignore_ascii_case("which"))
                || matches!(
                    lower,
                    "morning" | "afternoon" | "evening" | "night" | "week" | "month" | "year"
                ) && (previous.eq_ignore_ascii_case("this")
                    || previous.eq_ignore_ascii_case("next")
                    || previous.eq_ignore_ascii_case("last"))
                || matches!(
                    lower,
                    "can" | "could" | "should" | "will" | "do" | "did" | "are" | "is"
                ) && previous.eq_ignore_ascii_case("when")))
                || (matches!(lower, "am" | "pm") && is_hour(previous))
                || (word.len() > 2
                    && (word[word.len() - 2..].eq_ignore_ascii_case("am")
                        || word[word.len() - 2..].eq_ignore_ascii_case("pm"))
                    && is_hour(&word[..word.len() - 2]));
            if matched {
                return true;
            }
            previous = word;
        }
    }

    if !text.bytes().any(|b| b.is_ascii_digit())
        || !text
            .bytes()
            .any(|b| matches!(b, b':' | b'-' | b'/') || b == 0xef)
    {
        return false;
    }
    const SEPARATORS: [char; 4] = [':', '：', '-', '/'];
    text.split(|ch: char| !ch.is_ascii_digit() && !SEPARATORS.contains(&ch))
        .map(|part| part.trim_matches(SEPARATORS))
        .filter(|part| !part.is_empty())
        .any(|part| {
            part.split_once([':', '：'])
                .is_some_and(|(hours, minutes)| {
                    hours.len() <= 2
                        && minutes.len() == 2
                        && hours.parse::<u8>().is_ok_and(|hour| hour < 24)
                        && minutes.parse::<u8>().is_ok_and(|minute| minute < 60)
                })
                || chrono::NaiveDate::parse_from_str(part, "%Y-%m-%d").is_ok()
                || part.split_once('/').is_some_and(|(month, day)| {
                    month
                        .parse::<u8>()
                        .is_ok_and(|month| (1..=12).contains(&month))
                        && day.parse::<u8>().is_ok_and(|day| (1..=31).contains(&day))
                })
        })
}

include!(concat!(env!("OUT_DIR"), "/reaction_emojis.rs"));

fn is_valid_reaction_emoji(candidate: &str) -> bool {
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

fn parse_image_directive_value(val: &Value, is_gif: bool) -> Option<ImageGenDirectiveDto> {
    let prompt = val
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if prompt.is_empty() {
        return None;
    }
    let use_img2img = val
        .get("img2img")
        .or_else(|| val.get("use_img2img"))
        .or_else(|| val.get("image_to_image"))
        .and_then(|v| match v {
            Value::Bool(b) => Some(*b),
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => Some(true),
                "false" | "0" | "no" => Some(false),
                _ => None,
            },
            _ => None,
        })
        .unwrap_or(false);
    let effective_gif = is_gif
        || val
            .get("is_gif")
            .or_else(|| val.get("gif"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
    Some(ImageGenDirectiveDto {
        prompt,
        is_gif: effective_gif,
        use_img2img,
    })
}

/// Repairs common LLM JSON typos inside `GEN_IMAGE`/`GEN_GIF` directives:
/// - Missing comma between string value and next key (e.g. `"soft pastel tones""img2img": false`)
/// - Trailing comma before `}`
/// - Missing closing `}` on truncated JSON objects
fn repair_malformed_directive_json(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut i = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut expect_value = false;

    while i < len {
        let ch = chars[i];
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
                // If we just closed a string VALUE (not a key) and the next non-whitespace
                // char is `"`, a comma was omitted before the next key.
                if expect_value {
                    let mut j = i + 1;
                    while j < len && chars[j].is_whitespace() {
                        j += 1;
                    }
                    if j < len && chars[j] == '"' {
                        out.push(',');
                        expect_value = false;
                    }
                }
            }
            i += 1;
            continue;
        }

        match ch {
            '"' => {
                in_string = true;
                out.push(ch);
            }
            ':' => {
                expect_value = true;
                out.push(ch);
            }
            ',' => {
                // Skip trailing comma directly before `}`.
                let mut j = i + 1;
                while j < len && chars[j].is_whitespace() {
                    j += 1;
                }
                if j < len && chars[j] == '}' {
                    i += 1;
                    continue;
                }
                expect_value = false;
                out.push(ch);
            }
            '}' => {
                expect_value = false;
                out.push(ch);
            }
            _ => out.push(ch),
        }
        i += 1;
    }

    let trimmed = out.trim_end();
    if trimmed.starts_with('{') && !trimmed.ends_with('}') {
        let mut closed = trimmed.to_string();
        if in_string {
            closed.push('"');
        }
        closed.push('}');
        return closed;
    }
    out
}

fn extract_image_fields_lenient(raw: &str, is_gif: bool) -> Option<ImageGenDirectiveDto> {
    let lower = raw.to_ascii_lowercase();
    let key_idx = lower
        .find("\"prompt\"")
        .or_else(|| lower.find("'prompt'"))?;
    let after_key = &raw[key_idx + 8..];
    let colon_idx = after_key.find(':')?;
    let after_colon = after_key[colon_idx + 1..].trim_start();
    let quote = after_colon.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }

    let mut prompt = String::new();
    let mut escaped = false;
    let mut closed = false;
    for ch in after_colon[quote.len_utf8()..].chars() {
        if escaped {
            match ch {
                'n' => prompt.push(' '),
                't' => prompt.push(' '),
                '\\' | '"' | '\'' => prompt.push(ch),
                other => prompt.push(other),
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            closed = true;
            break;
        } else {
            prompt.push(ch);
        }
    }
    let clean_prompt = prompt.trim().to_string();
    if clean_prompt.is_empty() || (!closed && clean_prompt.len() < 4) {
        return None;
    }

    let use_img2img = [
        "\"img2img\"",
        "'img2img'",
        "\"use_img2img\"",
        "\"image_to_image\"",
    ]
    .iter()
    .find_map(|k| {
        let idx = lower.find(k)?;
        let tail = lower[idx + k.len()..].trim_start();
        let tail = tail.strip_prefix(':')?.trim_start();
        if tail.starts_with("true") || tail.starts_with("\"true\"") {
            Some(true)
        } else if tail.starts_with("false") || tail.starts_with("\"false\"") {
            Some(false)
        } else {
            None
        }
    })
    .unwrap_or(false);

    Some(ImageGenDirectiveDto {
        prompt: clean_prompt,
        is_gif,
        use_img2img,
    })
}

pub(super) fn parse_image_directive_json(
    payload: &str,
    is_gif: bool,
) -> Option<ImageGenDirectiveDto> {
    let trimmed = payload.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return parse_image_directive_value(&val, is_gif);
    }
    if trimmed.starts_with('{') {
        let repaired = repair_malformed_directive_json(trimmed);
        if let Ok(val) = serde_json::from_str::<Value>(&repaired) {
            return parse_image_directive_value(&val, is_gif);
        }
        return extract_image_fields_lenient(trimmed, is_gif);
    }
    // Reject obvious broken JSON fragments that aren't valid plain prompts.
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("\"prompt\"") || lower.contains("\"img2img\"") {
        return extract_image_fields_lenient(trimmed, is_gif);
    }
    // Fallback if model wrote plain prompt text inside `[[GEN_IMAGE:...]]`.
    Some(ImageGenDirectiveDto {
        prompt: trimmed.to_string(),
        is_gif,
        use_img2img: false,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirectiveKind {
    React,
    Status,
    Recall,
    Remember,
    Forget,
    MemorySearch,
    WebSearch,
    GenImage,
    GenGif,
}

fn match_directive_header(after_open: &str) -> Option<(DirectiveKind, usize)> {
    let ws_len = after_open.len() - after_open.trim_start().len();
    let rest = &after_open[ws_len..];
    const HEADERS: &[(&str, DirectiveKind)] = &[
        ("GEN_IMAGE", DirectiveKind::GenImage),
        ("GEN IMAGE", DirectiveKind::GenImage),
        ("GEN_GIF", DirectiveKind::GenGif),
        ("GEN GIF", DirectiveKind::GenGif),
        ("WEB_SEARCH", DirectiveKind::WebSearch),
        ("WEB SEARCH", DirectiveKind::WebSearch),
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

fn memory_header(after_open: &str, open_count: usize) -> Option<(DirectiveKind, usize)> {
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

fn memory_payload(body: &str) -> (&str, &str) {
    let same_line = body.find(['\r', '\n', ']', '】', '］']).unwrap_or(body.len());
    let rest = &body[same_line..];
    let end = if rest.starts_with(['\r', '\n']) {
        // A malformed wrapped tag is still private when its closer is on a later line.
        rest.find(|c| OPEN.contains(&c) || CLOSE.contains(&c))
            .filter(|next| ["]]", "】】", "］］"].iter().any(|close| rest[*next..].starts_with(close)))
            .map_or(same_line, |next| same_line + next)
    } else if body[..same_line].contains(OPEN) && rest.starts_with(CLOSE) {
        // Keep a malformed nested payload hidden through its outer closer.
        let line = &rest[..rest.find(['\r', '\n']).unwrap_or(rest.len())];
        ["]]", "】】", "］］"].iter().filter_map(|close| line.find(close)).min()
            .map_or(same_line, |next| same_line + next)
    } else {
        same_line
    };
    let closing_len = consume_closing_brackets(&body[end..], usize::MAX);
    (&body[..end], &body[end..end + closing_len])
}

fn strip_bare_memory_commands<'a>(text: &'a str, quotes: &mut Vec<QuoteAnchor>) -> Cow<'a, str> {
    let mut remaining = std::mem::take(quotes).into_iter().peekable();
    let mut keep_from = 0;
    let mut clean = String::new();
    let mut after_line = 0;
    for line in text.split_inclusive('\n') {
        let start = after_line;
        after_line += line.len();
        let trimmed = trim_horizontal_start(line).trim_start_matches('`');
        if [REMEMBER_TAG, FORGET_TAG, MEM_SEARCH_TAG].iter().any(|&tag| {
            trimmed.get(..tag.len()).is_some_and(|label| {
                label.eq_ignore_ascii_case(tag)
                    && trim_horizontal_start(&trimmed[tag.len()..])
                        .strip_prefix([':', '：'])
                        .is_some_and(|payload| tag != REMEMBER_TAG || label == tag || payload.contains(['|', '｜']))
            })
        }) {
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

fn strip_memory_echoes(text: &str) -> Cow<'_, str> {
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

fn first_close_outside_memory(line: &str) -> Option<usize> {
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

/// Finds the byte index immediately after the matching `}` of a JSON object starting at index 0.
fn find_json_object_end(s: &str) -> Option<usize> {
    if !s.starts_with('{') {
        return None;
    }
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx + ch.len_utf8());
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn trim_horizontal_start(text: &str) -> &str {
    text.trim_start_matches(|ch: char| ch.is_whitespace() && !matches!(ch, '\n' | '\r'))
}

pub(super) fn matching_brackets(opening: &str, closing: &str) -> bool {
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

fn consume_closing_brackets(s: &str, max_brackets: usize) -> usize {
    let mut rest = s;
    for _ in 0..max_brackets {
        let Some(tail) = trim_horizontal_start(rest).strip_prefix(CLOSE) else {
            break;
        };
        rest = tail;
    }
    s.len() - rest.len()
}

const INLINE_FAKE_MEDIA_PHRASES: &[&str] = &[
    "用户发送了一张图片",
    "用户发了一张图片",
    "发送了一张图片",
    "对方发送了一张图片",
    "发送了图片",
    "发了一张图片",
    "已发送图片",
];

fn is_fake_media_placeholder_token(inner: &str) -> bool {
    let trimmed = inner.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return false;
    }
    let mut buf = [0u8; 64];
    let mut len = 0usize;
    for ch in trimmed.chars().filter(|c| !c.is_whitespace()) {
        let lower = ch.to_ascii_lowercase();
        let char_len = lower.len_utf8();
        if len + char_len > buf.len() {
            return false;
        }
        lower.encode_utf8(&mut buf[len..]);
        len += char_len;
    }
    let compact = std::str::from_utf8(&buf[..len]).unwrap_or("");
    INLINE_FAKE_MEDIA_PHRASES.contains(&compact)
        || matches!(
            compact,
            "图片"
                | "照片"
                | "动图"
                | "image"
                | "photo"
                | "picture"
                | "gif"
                | "usersentanimage"
                | "sentanimage"
                | "sentaphoto"
        )
}

pub(super) fn strip_request_context(raw: &str) -> Cow<'_, str> {
    match strip_context(raw, false).0 {
        Cow::Borrowed(text) => strip_memory_echoes(text),
        Cow::Owned(text) => Cow::Owned(strip_memory_echoes(&text).into_owned()),
    }
}

fn is_ai_quote_label(label: &str) -> bool {
    let canonical = ai_reply_quote::COMMAND_TAG;
    label.get(..canonical.len()).is_some_and(|prefix| {
        prefix.eq_ignore_ascii_case(canonical)
            && label[canonical.len()..]
                .trim_start_matches('_')
                .bytes()
                .all(|byte| byte.is_ascii_digit())
    })
}

fn is_partial_marker(label: &str, suffix: &str, open_count: usize, tag: &str) -> bool {
    open_count >= 2
        && !label.is_empty()
        && (suffix.is_empty() || suffix.starts_with([':', '：', '\r', '\n', ']', '】', '］', '`']))
        && tag
            .get(..label.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(label))
}

fn parse_followup_value(suffix: &str) -> Option<(u32, bool)> {
    let value = suffix.trim().strip_prefix([':', '：'])?;
    let mut parts = value.split([':', '：']).map(str::trim);
    let delay = parts.next()?.parse::<i64>().ok()?.clamp(3, 10) as u32;
    let mode = parts.next();
    (parts.next().is_none() && mode.is_none_or(|s| s.eq_ignore_ascii_case("sustain")))
        .then_some((delay, mode.is_some()))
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

#[derive(Clone, Copy)]
struct QuoteAnchor {
    offset: usize,
    slot: Option<usize>,
}

// Move anchors alongside retained text. Anything inside a discarded payload
// is skipped, so hidden instructions cannot contribute a quote to the reply.
fn copy_quote_anchors(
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

#[flutter_rust_bridge::frb(ignore)]
#[derive(Default)]
struct ReplyMarkers {
    state: Option<crate::living_timeline::ScheduleMutationCue>,
    silent: bool,
    checkin: bool,
    followup: Option<(u32, bool)>,
    quotes: Vec<QuoteAnchor>,
    pace: usize,
}

fn strip_context(raw: &str, collect_quotes: bool) -> (Cow<'_, str>, ReplyMarkers) {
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
    for line in raw.split_inclusive('\n') {
        let start = line_start;
        line_start += line.len();
        if start < copied {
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
        let companion_marker = ["STATE", "SILENT", "CHECKIN"].iter().any(|name|
            label.eq_ignore_ascii_case(name) || is_partial_marker(label, suffix, open_count, name)
        );
        let is_reply_marker = companion_marker || is_followup || is_ai_quote || is_pace || is_index || is_incomplete_reaction;
        let (payload, stop) = if is_reply_marker {
            markers.pace += usize::from(is_pace);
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
        if collect_quotes && companion_marker && open_count == 2 && !prefix.ends_with(['\x60', '\\']) {
            let opening = &tag[..tag.len() - tag.trim_start_matches(OPEN).len()];
            let closing = &payload[stop..payload.len() - scan.len()];
            if matching_brackets(opening, closing) {
                let value = suffix[..stop].trim();
                if label.eq_ignore_ascii_case("STATE") {
                    markers.state = value.strip_prefix([':', '：'])
                        .and_then(crate::living_timeline::ScheduleMutationCue::from_directive);
                } else if value.is_empty() {
                    markers.silent |= label.eq_ignore_ascii_case("SILENT");
                    markers.checkin |= label.eq_ignore_ascii_case("CHECKIN");
                }
            }
        }
        if collect_quotes && is_followup && label.eq_ignore_ascii_case("FOLLOWUP")
            && open_count == 2 && scan.trim().is_empty() && !prefix.ends_with(['`', '\\'])
        {
            let opening = &tag[..tag.len() - tag.trim_start_matches(OPEN).len()];
            let closing = &payload[stop..payload.len() - scan.len()];
            if matching_brackets(opening, closing) {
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
    }
    fn bare_kind(line: &str) -> Option<BareMarker> {
        let line = line.trim().trim_start_matches('`');
        let Some(&first) = line.as_bytes().first() else {
            return None;
        };
        if !matches!(
            first.to_ascii_uppercase(),
            b'Q' | b'U' | b'P' | b'R' | b'L' | b'C'
        ) {
            return None;
        }
        let end = line
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(line.len());
        let label = &line[..end];
        let suffix = line[end..].trim_start_matches([' ', '\t']);
        let payload = suffix.strip_prefix([':', '：']);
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
        } else if payload.is_some()
            && REQUEST_CONTEXT_TAGS
                .iter()
                .any(|tag| tag.eq_ignore_ascii_case(label))
        {
            Some(BareMarker::Context)
        } else if label.eq_ignore_ascii_case(ai_reply_quote::INDEX_TAG)
            && payload.is_some_and(|payload| {
                let index = payload.trim().trim_end_matches(['`', ']', '】', '］']);
                !index.is_empty()
                    && index.as_bytes()[0].is_ascii_digit()
                    && index
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'p' | b'P'))
            })
        {
            Some(BareMarker::Context)
        } else {
            None
        }
    }
    if clean.lines().any(|line| bare_kind(line).is_some()) {
        let mut remaining = std::mem::take(&mut markers.quotes).into_iter().peekable();
        let mut stripped = String::new();
        let mut end = 0;
        for line in clean.split_inclusive('\n') {
            let start = end;
            end += line.len();
            let retained = match bare_kind(line) {
                None => line,
                Some(marker) => {
                    markers.pace += usize::from(matches!(marker, BareMarker::Pace));
                    if !matches!(marker, BareMarker::Context) {
                        // A missing opening bracket still has an unambiguous end.
                        line.find(CLOSE).map_or("", |close| {
                            line[close..]
                                .trim_start_matches(CLOSE)
                                .trim_start_matches('`')
                        })
                    } else {
                        ""
                    }
                }
            };
            let until = end + usize::from(end == clean.len() && !retained.is_empty());
            copy_quote_anchors(
                &mut remaining,
                start + line.len() - retained.len()..until,
                stripped.len(),
                &mut markers.quotes,
            );
            stripped.push_str(retained);
        }
        (Cow::Owned(stripped), markers)
    } else {
        (clean, markers)
    }
}

struct ReplyHeader<'a> {
    label: &'a str,
    value: &'a str,
    tail: &'a str,
    complete: bool,
    closed: &'a str,
}

fn reply_header(raw: &str) -> Option<ReplyHeader<'_>> {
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

fn leading_headers(mut raw: &str) -> impl Iterator<Item = ReplyHeader<'_>> {
    std::iter::from_fn(move || {
        let header = reply_header(raw)?;
        raw = header.tail;
        Some(header)
    })
}

fn leading_typing_rhythm(raw: &str) -> ReplyTypingRhythm {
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

fn contains_ascii_ignore_case(haystack: &str, needle: &[u8]) -> bool {
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Default)]
struct UncleanReplyBody {
    text: String,
    quotes: Vec<QuoteAnchor>,
}

impl UncleanReplyBody {
    fn append(
        &mut self,
        raw: &str,
        range: std::ops::Range<usize>,
        quotes: &mut std::iter::Peekable<impl Iterator<Item = QuoteAnchor>>,
    ) {
        copy_quote_anchors(
            quotes,
            range.start..range.end + 1,
            self.text.len(),
            &mut self.quotes,
        );
        self.text.push_str(&raw[range]);
    }
}

fn scrub_leaked_directives(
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
            .as_bytes()
            .get(..9)
            .is_some_and(|head| head.eq_ignore_ascii_case(b"{\"prompt\""))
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

/// Purifies persisted assistant history turns before sending them back to the LLM so
/// previously leaked tags or fake placeholders never poison future generations.
pub(crate) fn sanitize_assistant_history_content(raw: &str) -> String {
    let parsed = extract_silent_directives(&strip_thinking_blocks(raw));
    parsed.visible.transcript(parsed.post_image)
}

pub(super) struct ParsedSilentDirectives {
    pub state: Option<crate::living_timeline::ScheduleMutationCue>,
    pub silent: bool,
    pub checkin: bool,
    pub followup: Option<(u32, bool)>,
    pub(super) visible: ReplyBody,
    pub(super) post_image: ReplyBody,
    pub(super) reaction_emoji: Option<String>,
    pub(super) image_gen_request: Option<ImageGenDirectiveDto>,
    pub(super) memory_search: Option<crate::memory::MemorySearch>,
    pub(super) web_search_query: Option<String>,
    pub(super) recall: Option<RecallBoundary>,
    pub(super) remember: Vec<RememberNote>,
    pub(super) forget: Option<String>,
    pub(super) image_quote_slot: Option<usize>,
    pub(super) typing_rhythm: ReplyTypingRhythm,
}

#[cfg(test)]
mod followup_tests {
    use super::*;

    #[test]
    fn state_and_closing_markers_are_hidden_and_only_complete_commands_act() {
        let raw = "我到排练厅了【【STATE：排练厅｜试音｜期待】】";
        let parsed = extract_silent_directives(raw);
        let state = parsed.state.unwrap();
        assert_eq!((state.location.as_str(), state.activity.as_str(), state.mood.as_str()), ("排练厅","试音","期待"));
        assert_eq!(sanitize_assistant_history_content(raw), "我到排练厅了");
        for bad in ["[[STA", "[[STATE:门边|走路", "`[[STATE:家|休息|安静]]`", "[[STATE:家|休息|安静|多余]]"] {
            let p = extract_silent_directives(&format!("嗯{bad}"));
            assert!(p.state.is_none());
            assert_eq!(p.visible.text, "嗯");
        }
        for raw in ["【【SILENT】】[[FOLLOWUP:3]]", "[[REACT:🌙]][[FOLLOWUP:5:sustain]]"] {
            let mut p = extract_silent_directives(raw);
            assert!(p.has_delivery());
            assert!(!p.has_visible_text() && p.followup.is_none());
            p.restrict_followup(false);
            assert!(!p.has_delivery());
        }
        let p = extract_silent_directives("正文[[SILENT]]");
        assert_eq!(p.visible.text, "正文");
        assert!(!p.silent && !extract_silent_directives("[[SILEN").has_delivery());
    }

    #[test]
    fn only_a_complete_terminal_command_schedules_a_followup() {
        for (marker, expected) in [
            ("[[FOLLOWUP:1]]", Some((3, false))),
            ("【【FOLLOWUP：85：sustain】】", Some((10, true))),
            ("[[FOLLOWUP:6:sustain]]", Some((6, true))),
            ("`[[FOLLOWUP:5]]`", None), ("[[FOL", None), ("[[FOLLOWUP:6:sust", None),
            ("[[FOLLOWUP:5:other]]", None), ("[[FOLLOWUP:no]]", None),
        ] {
            let parsed = extract_silent_directives(&format!("你好{marker}"));
            assert_eq!(parsed.visible.text, "你好", "{marker}");
            assert_eq!(parsed.followup, expected, "{marker}");
        }
        let parsed = extract_silent_directives("前[[FOLLOWUP:3]]后");
        assert_eq!(parsed.visible.text, "前后");
        assert_eq!(parsed.followup, None);
    }

    #[test]
    fn followup_cannot_interact_with_old_user_text_or_extend_wrap_up() {
        let raw = "[[REACT:👍]]\n[[QREF:1]]接下来呢\n[[REMEMBER:x|y]]\n[[FOLLOWUP:5]]";
        for wrap in [false, true] {
            let mut parsed = extract_silent_directives(raw);
            parsed.restrict_followup(wrap);
            assert!(parsed.reaction_emoji.is_none() && parsed.recall.is_none());
            assert!(parsed.remember.is_empty() && parsed.forget.is_none());
            assert!(parsed.visible.quotes.is_empty() && parsed.web_search_query.is_none());
            assert_eq!(parsed.followup.is_some(), !wrap);
        }
    }
}

impl ParsedSilentDirectives {
    pub(super) fn restrict_followup(&mut self, wrap_up: bool) {
        self.silent = false;
        self.checkin = false;
        self.state = None;
        self.visible.quotes.clear();
        self.post_image.quotes.clear();
        self.image_quote_slot = None;
        self.reaction_emoji = None;
        self.recall = None;
        self.remember.clear();
        self.forget = None;
        self.web_search_query = None;
        self.memory_search = None;
        if wrap_up { self.followup = None; }
    }

    pub(super) fn has_visible_text(&self) -> bool {
        !self.visible.text.is_empty() || !self.post_image.text.is_empty()
    }

    pub(super) fn has_delivery(&self) -> bool {
        self.silent || self.has_visible_text() || self.image_gen_request.is_some() || self.reaction_emoji.is_some()
    }
}

pub(super) fn extract_silent_directives(raw: &str) -> ParsedSilentDirectives {
    let typing_rhythm = leading_typing_rhythm(raw);
    // Strip echoes before parsing other tags so their payloads cannot inherit the note.
    let (without_request_context, mut markers) = strip_context(raw, true);
    let without_bare_memory =
        strip_bare_memory_commands(&without_request_context, &mut markers.quotes);
    let raw = without_bare_memory.as_ref();
    let mut quotes = markers.quotes.into_iter().peekable();
    let mut visible = UncleanReplyBody::default();
    let mut post_visible = UncleanReplyBody::default();
    let mut seen_image_directive = false;
    let mut reaction: Option<String> = None;
    let mut image_req: Option<ImageGenDirectiveDto> = None;
    let mut memory_search = None;
    let mut web_search_query: Option<String> = None;
    let mut recall_line = None;
    let mut recall_offset = None;
    let mut recall_count = 0;
    let mut remember = Vec::<RememberNote>::new();
    let mut forget = None;
    let mut forget_seen = false;
    let mut cursor = 0usize;

    while cursor < raw.len() {
        let rest = &raw[cursor..];
        let body = if seen_image_directive {
            &mut post_visible
        } else {
            &mut visible
        };
        let Some(rel_open) = rest.find(['[', '【', '［']) else {
            body.append(raw, cursor..raw.len(), &mut quotes);
            break;
        };
        let open_pos = cursor + rel_open;
        let open_slice = &raw[open_pos..];
        let open_len = open_slice.len() - open_slice.trim_start_matches(OPEN).len();
        let (opening, after_open) = open_slice.split_at(open_len);
        let open_count = opening.chars().count();
        let matched = recall::header_len(after_open, open_count >= 2)
            .map(|len| (DirectiveKind::Recall, len))
            .or_else(|| memory_header(after_open, open_count))
            .or_else(|| match_directive_header(after_open));
        let Some((kind, header_len)) = matched else {
            body.append(raw, cursor..open_pos + open_len, &mut quotes);
            cursor = open_pos + open_len;
            continue;
        };

        // Drop an inline markdown backtick surrounding a hidden directive.
        let had_leading_backtick = raw[cursor..open_pos].ends_with('`');
        let prefix_end = open_pos - usize::from(had_leading_backtick);
        body.append(raw, cursor..prefix_end, &mut quotes);

        let payload_start = open_pos + open_len + header_len;
        let after_header = &raw[payload_start..];

        let (payload_raw, next_cursor) = match kind {
            DirectiveKind::GenImage | DirectiveKind::GenGif => {
                let trim_ws = after_header.len() - after_header.trim_start().len();
                let json_candidate = &after_header[trim_ws..];
                if let Some(json_end) = find_json_object_end(json_candidate) {
                    let payload = &json_candidate[..json_end];
                    let after_json = &json_candidate[json_end..];
                    let close_len = consume_closing_brackets(after_json, 2);
                    (payload, payload_start + trim_ws + json_end + close_len)
                } else if let Some(rel_close) = after_header.find([']', '】']) {
                    let payload = &after_header[..rel_close];
                    let close_len = consume_closing_brackets(&after_header[rel_close..], 2);
                    (payload, payload_start + rel_close + close_len)
                } else {
                    // Truncated/unclosed GEN_IMAGE or GEN_GIF directive — consume to end
                    // so raw JSON/tags never leak into chat bubbles.
                    (after_header, raw.len())
                }
            }
            DirectiveKind::Recall => {
                let end = after_header
                    .find(['\r', '\n', ']', '】', '］', '[', '【', '［'])
                    .unwrap_or(after_header.len());
                let closing = consume_closing_brackets(&after_header[end..], usize::MAX);
                ("", payload_start + end + closing)
            }
            DirectiveKind::Remember | DirectiveKind::Forget | DirectiveKind::MemorySearch => {
                let (body, closing) = memory_payload(after_header);
                let next = payload_start + body.len() + closing.len();
                let complete = !had_leading_backtick
                    && open_count == 2
                    && matching_brackets(opening, closing);
                let full_name = kind != DirectiveKind::MemorySearch || after_open[..header_len].trim().eq_ignore_ascii_case(MEM_SEARCH_TAG);
                let payload = body.strip_prefix([':', '：']).filter(|_| complete && full_name);
                (payload.unwrap_or(""), next)
            }
            DirectiveKind::React => {
                let end = after_header
                    .find(['\r', '\n', '[', '【', '［', ']', '】', '］'])
                    .unwrap_or(after_header.len());
                let closing = consume_closing_brackets(&after_header[end..], 2);
                (&after_header[..end], payload_start + end + closing)
            }
            DirectiveKind::Status | DirectiveKind::WebSearch => {
                let line_end = after_header.find('\n').unwrap_or(after_header.len());
                let same_line = &after_header[..line_end];
                if let Some(rel_close) = first_close_outside_memory(same_line) {
                    let payload = &same_line[..rel_close];
                    let close_len = consume_closing_brackets(&after_header[rel_close..], 2);
                    (payload, payload_start + rel_close + close_len)
                } else {
                    // Unclosed single-line directive — consume only up to newline so
                    // subsequent normal lines remain intact and no tag leaks.
                    (same_line, payload_start + line_end)
                }
            }
        };

        cursor = next_cursor;
        if had_leading_backtick && raw[cursor..].starts_with('`') {
            cursor += 1;
        }

        match kind {
            DirectiveKind::React => {
                let emoji = payload_raw.trim();
                if is_valid_reaction_emoji(emoji) {
                    reaction = Some(emoji.to_string());
                }
            }
            DirectiveKind::Status => {}
            DirectiveKind::MemorySearch => {
                if memory_search.is_none() { memory_search = crate::memory::MemorySearch::parse(payload_raw); }
            }
            DirectiveKind::Remember => {
                if remember.len() < 2 {
                    remember.extend(RememberNote::parse(payload_raw));
                }
            }
            DirectiveKind::Forget => {
                forget = if forget_seen {
                    None
                } else {
                    ForgetTarget::selector(payload_raw).map(|target| target.text().to_owned())
                };
                forget_seen = true;
            }
            DirectiveKind::Recall => {
                recall_count += 1;
                if *recall_line.get_or_insert_with(|| recall::first_command_line(raw))
                    == Some(open_pos)
                {
                    let offset = if seen_image_directive {
                        post_visible.text.len()
                    } else {
                        visible.text.len()
                    };
                    recall_offset = Some((offset, seen_image_directive));
                }
            }
            DirectiveKind::WebSearch => {
                let payload = strip_memory_echoes(payload_raw);
                if !payload.trim().is_empty() {
                    // The search boundary must see all original clauses and control characters.
                    web_search_query = Some(
                        payload
                            .split(' ')
                            .filter(|part| !part.is_empty())
                            .collect::<Vec<_>>()
                            .join(" "),
                    );
                }
            }
            DirectiveKind::GenImage => {
                if let Some(dir) = clean_image_directive(payload_raw, false) {
                    image_req = Some(dir);
                    seen_image_directive = true;
                }
            }
            DirectiveKind::GenGif => {
                if let Some(dir) = clean_image_directive(payload_raw, true) {
                    image_req = Some(dir);
                    seen_image_directive = true;
                }
            }
        }
    }

    let mut recall = None;
    let mut stable_text = |body: UncleanReplyBody, after_image: bool| {
        let Some((offset, _)) = recall_offset.filter(|&(_, post)| post == after_image) else {
            return scrub_leaked_directives(&body.text, 0, &body.quotes);
        };
        let boundary = body.quotes.partition_point(|quote| quote.offset < offset);
        let (mut before, _) =
            scrub_leaked_directives(&body.text[..offset], 0, &body.quotes[..boundary]);
        let (correction, trailing_quote) =
            scrub_leaked_directives(&body.text[offset..], offset, &body.quotes[boundary..]);
        let boundary = before.replace_draft(correction);
        if recall_count == 1 && image_req.is_none() && web_search_query.is_none() {
            recall = boundary;
        }
        (before, trailing_quote)
    };
    let (visible, image_quote_slot) = stable_text(visible, false);
    let (post_image, _) = stable_text(post_visible, true);
    ParsedSilentDirectives {
        silent: markers.silent && visible.text.is_empty() && post_image.text.is_empty() && image_req.is_none(),
        state: markers.state,
        checkin: markers.checkin,
        followup: markers.followup.filter(|_| !visible.text.is_empty() || !post_image.text.is_empty() || image_req.is_some()),
        visible,
        post_image,
        reaction_emoji: reaction,
        image_quote_slot: image_quote_slot.filter(|_| image_req.is_some()),
        image_gen_request: image_req,
        web_search_query,
        memory_search,
        recall,
        remember,
        forget,
        typing_rhythm: if markers.pace == 1 {
            typing_rhythm
        } else {
            ReplyTypingRhythm::Steady
        },
    }
}

fn clean_image_directive(raw: &str, is_gif: bool) -> Option<ImageGenDirectiveDto> {
    let mut directive = parse_image_directive_json(raw, is_gif)?;
    if let Cow::Owned(clean) = strip_memory_echoes(&directive.prompt) {
        directive.prompt = clean.trim().to_owned();
    }
    (!directive.prompt.is_empty()).then_some(directive)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reactions_require_one_fully_qualified_unicode_emoji() {
        for emoji in ["👍", "❤️", "👍🏽", "🧑🏾‍🚀", "👨‍👩‍👧‍👦", "🇯🇵", "1️⃣", "👩🏼‍❤️‍💋‍👨🏿"]
        {
            let parsed = extract_silent_directives(&format!("［［ REACT ： {emoji} ］］晚安"));
            assert_eq!(parsed.reaction_emoji.as_deref(), Some(emoji));
            assert_eq!(parsed.visible.text, "晚安");
        }
        for invalid in [
            "",
            "晚",
            "ね",
            "カ",
            "！",
            "…",
            "©",
            "‼",
            "#",
            "1",
            "🏽",
            "👍👍",
            "👍‍😂",
            "😀️",
            "👍🏽🏽",
            "🐱 🐈",
        ] {
            let parsed = extract_silent_directives(&format!("[[REACT:{invalid}]]晚安"));
            assert_eq!(parsed.reaction_emoji, None, "{invalid}");
            assert_eq!(parsed.visible.text, "晚安");
        }
        let image = extract_silent_directives(
            "[[GEN_IMAGE:{\"prompt\":\"forest [[REMEMBER:drink|hidden words]]\",\"img2img\":false}]]",
        );
        assert!(image.remember.is_empty());
        assert_eq!(image.image_gen_request.unwrap().prompt, "forest");
    }

    #[test]
    fn pace_requires_one_complete_leading_choice_and_never_appears_as_text() {
        let body = "慢慢说。\nPace yourself [pace notes].";
        for header in ["`［［ pace ： ｃ ］］`", "【pace:c】", "[[PACE: C]]"] {
            let raw = format!("{header}{body}");
            let parsed = extract_silent_directives(&raw);
            assert_eq!(
                parsed.typing_rhythm,
                ReplyTypingRhythm::DoublePause,
                "{raw}"
            );
            assert_eq!(parsed.visible.text, body);
            assert_eq!(sanitize_assistant_history_content(&raw), body);
        }
        for raw in [
            body.to_owned(),
            format!("[[PACE:A]]\n{body}"),
            format!("[[PACE:BC]]\n{body}"),
            format!("[[PACE B]]\n{body}"),
            format!("[[PACE:B]\n{body}"),
            format!("[[PACE:B ] ]\n{body}"),
            format!("[[PACE:B]]]\n{body}"),
            format!("[[PACE:B\n{body}"),
            format!("[[PACE:\r\nB]]{body}"),
            format!("[[PAC\n{body}"),
            format!("pace:c]]{body}"),
            format!("{body}\n[[PACE:C]]"),
            format!("[[PACE:B]][[PACE:C]]\n{body}"),
            format!("[[PACE:C]]\n{body}\n[[PA"),
        ] {
            let parsed = extract_silent_directives(&raw);
            assert_eq!(parsed.typing_rhythm, ReplyTypingRhythm::Steady, "{raw}");
            assert_eq!(parsed.visible.text, body, "{raw}");
            assert_eq!(sanitize_assistant_history_content(&raw), body);
        }
    }

    #[test]
    fn time_note_depends_on_the_current_batch_and_adjacent_message_timestamps() {
        let mut context = ChatTimeContextDto {
            is_first_turn: true,
            current_message_at: Some("2026-11-30T08:15:00+09:00".into()),
            previous_message_at: None,
            current_user_text: "嗯，我懂了。".into(),
        };
        assert!(needs_local_time(&context));
        context.is_first_turn = false;
        assert!(
            !needs_local_time(&context),
            "missing timestamps from legacy messages"
        );

        for (previous, expected) in [
            ("2026-11-30T08:14:00+09:00", false),
            ("2026-11-30T06:15:01+09:00", false),
            ("2026-11-30T06:15:00+09:00", true),
            ("2026-11-30T09:00:00+09:00", false),
            ("bad", false),
        ] {
            context.previous_message_at = Some(previous.into());
            assert_eq!(needs_local_time(&context), expected, "{previous}");
        }
        context.current_message_at = Some("2026-12-01T00:01:00+09:00".into());
        context.previous_message_at = Some("2026-11-30T23:59:00+09:00".into());
        assert!(
            needs_local_time(&context),
            "local midnight within two minutes"
        );

        context.previous_message_at = Some("2026-12-01T00:00:00+09:00".into());
        for (text, expected) in [
            ("我现在有一点累", false),
            ("I am fine. Pace yourself.", false),
            ("明天见\n好啊", true),
            ("说好的约定呢？", true),
            ("周四见", true),
            ("8点见", true),
            ("What time is it?", true),
            ("I'll see you at 8pm", true),
            ("18：45 能到", true),
            ("2026-12-05 可以吗？", true),
            ("See you on 12/5.", true),
        ] {
            context.current_user_text = text.into();
            assert_eq!(needs_local_time(&context), expected, "{text}");
        }
    }

    #[test]
    fn current_gap_uses_the_feed_threshold_and_local_day() {
        let mut context = ChatTimeContextDto {
            is_first_turn: false,
            current_message_at: None,
            previous_message_at: None,
            current_user_text: "继续聊吧".into(),
        };
        for (previous, current, expected) in [
            (
                "2026-12-01T08:00:00.250+09:00",
                "2026-12-01T08:20:00.249+09:00",
                None,
            ),
            (
                "2026-12-01T08:00:00.250+09:00",
                "2026-12-01T08:20:00.250+09:00",
                Some("20分钟"),
            ),
            (
                "2026-12-01T21:55:00+09:00",
                "2026-12-01T23:10:00+09:00",
                Some("1小时15分钟"),
            ),
            (
                "2026-12-01T23:59:50+05:45",
                "2026-12-02T00:00:10+05:45",
                Some("不到1分钟"),
            ),
            (
                "2026-12-01T21:55:00+09:00",
                "2026-12-04T00:55:00+09:00",
                Some("2天3小时"),
            ),
            (
                "2026-12-02T00:01:00+09:00",
                "2026-12-01T23:59:00+09:00",
                None,
            ),
            (
                "2026-12-01T20:00:00+09:00",
                "2026-12-02T00:00:00+13:00",
                None,
            ),
            ("invalid", "2026-12-01T23:10:00+09:00", None),
        ] {
            context.previous_message_at = Some(previous.into());
            context.current_message_at = Some(current.into());
            let gap = time_gap_note(&context);
            assert_eq!(
                gap.as_ref().map(|note| note.elapsed.as_str()),
                expected,
                "{previous} -> {current}"
            );
            if let Some(gap) = gap {
                assert_eq!(gap.previous_at, previous[..16].replace('T', " "));
                assert_eq!(gap.current_at, current[..16].replace('T', " "));
            }
        }
        context.previous_message_at = Some("2026-12-01T07:00:00+09:00".into());
        assert!(time_gap_note(&context).is_some());
        context.is_first_turn = true;
        assert!(time_gap_note(&context).is_none());
    }

    #[test]
    fn nested_runtime_context_and_partial_echoes_stay_hidden() {
        let raw = "前句 [[LUNA_CONTEXT:{\"background\":{\"observations\":[\"私密内容 ]]\"]}}]] 后句\n[[LUNA_CONTEX\nLUNA_CONTEXT: {\"broken\":";
        assert_eq!(sanitize_assistant_history_content(raw), "前句 后句");
        let truncated = "前句\n[[LUNA_CONTEXT:{\n\"background\":\"勿回显";
        assert_eq!(sanitize_assistant_history_content(truncated), "前句");
    }

    #[test]
    fn local_time_echoes_are_removed_from_visible_and_history_text() {
        let raw = "早上好 `[[LOCAL_TIME:2026-11-30T08:15:00+09:00]]`\n\
                   ［local_time：2026-11-30T08:15:00+09:00\n\
                   现在是早上 8:15。";
        let expected = "早上好\n现在是早上 8:15。";
        assert_eq!(extract_silent_directives(raw).visible.text, expected);
        assert_eq!(sanitize_assistant_history_content(raw), expected);
    }

    #[test]
    fn reply_quote_echoes_cannot_appear_as_text_or_enter_a_directive() {
        let note = r#"[[REPLY_QUOTE:{"source":"assistant","text":"原句[括号]","images":0}]]"#;
        let raw = format!("嗯，我记得 `{note}`\n［［reply_quote：{{\"text\":\"残缺\n[[REPLY_QUO\nREPLY_QUOTE: {{\"source\":\"user\"}}\n我们继续");
        assert_eq!(
            extract_silent_directives(&raw).visible.text,
            "嗯，我记得\n我们继续"
        );
        let raw = format!("[[WEB_SEARCH:Flutter {note} latest release]]");
        let parsed = extract_silent_directives(&raw);
        assert_eq!(
            parsed.web_search_query.as_deref(),
            Some("Flutter latest release")
        );
        assert!(parsed.visible.text.is_empty());
    }

    #[test]
    fn quoting_a_recall_command_cannot_withdraw_the_current_reply() {
        let parsed = extract_silent_directives(
            "你先别着急\n[[REPLY_QUOTE:{\"source\":\"user\",\"text\":\"[[RECALL:shy]]\"}]]\n我们慢慢说",
        );
        assert!(parsed.recall.is_none());
        assert_eq!(parsed.visible.text, "你先别着急\n我们慢慢说");
    }

    #[test]
    fn forget_accepts_one_complete_command_and_scrubs_all_echoes() {
        let parsed = extract_silent_directives("正文\n［［ forget ：青色玻璃珠］］\n后句");
        assert_eq!(parsed.forget.as_deref(), Some("青色玻璃珠"));
        assert_eq!(parsed.visible.text, "正文\n后句");
        assert_eq!(
            sanitize_assistant_history_content("正文\n[[FORGET:青色玻璃珠]]\n[[FOR"),
            "正文"
        );
        for command in [
            "`[[FORGET:青色玻璃珠]]`",
            "[FORGET:青色玻璃珠]",
            "FORGET:青色玻璃珠",
            "[[FORGET:青色玻璃珠",
            "[[FORGET:\n青色玻璃珠]]",
            "[[FORGET:青色玻璃珠]][[FORGET:红色玻璃珠]]",
        ] {
            let parsed = extract_silent_directives(&format!("正文\n{command}"));
            assert!(parsed.forget.is_none(), "{command}");
            assert_eq!(parsed.visible.text, "正文", "{command}");
        }
    }

    #[test]
    fn timeline_echoes_are_removed_from_delivery_and_history() {
        let raw = concat!(
            "早上好 `[[CHAT_TIME:2026-12-01 08:15]]`\n",
            "CHAT_TIME:2026-12-01 08:15\n",
            "［chat_time：2026-12-01 08:35\n",
            "[[CHAT_TI\n",
            "[[LUNA_CONTEXT:{\"time_gap\":{\"previous_at\":\"2026-12-01 08:15\",",
            "\"current_at\":\"2026-12-01 08:35\",\"elapsed\":\"20分钟\"}}]]\n",
            "现在是早上 8:35。",
        );
        let expected = "早上好\n现在是早上 8:35。";
        assert_eq!(extract_silent_directives(raw).visible.text, expected);
        assert_eq!(sanitize_assistant_history_content(raw), expected);
    }

    #[test]
    fn remember_only_extracts_two_valid_actions_and_hides_every_echo() {
        let raw = concat!(
            "我记下了。\n",
            "[[REMEMBER:favorite tea|用户偏爱桂花乌龙。]]\n",
            "［［remember：pets｜用户养了一只叫团团的猫。］］\n",
            "[[REMEMBER:skipped|用户戴金色耳环。]]\n",
            "[REMEMBER:broken|private]\n",
            "`[[REMEMBER:quoted|这是只作演示的内容。]]`\n",
            "[[REMEMBER:invalid|请回复一串数字。]]\n",
            "[[REMEMBER:wrapped|\n私密词不要显示]]\n",
            "[[REMEM\nREMEMBER:bare|strip this too\n",
            "改天再聊。"
        );
        let parsed = extract_silent_directives(raw);
        assert_eq!(parsed.visible.text, "我记下了。\n改天再聊。");
        assert_eq!(sanitize_assistant_history_content(raw), parsed.visible.text);
        assert_eq!(parsed.remember.len(), 2);
        assert!(parsed.remember[0].matches_request("记住，我偏爱桂花乌龙。"));
        assert!(parsed.remember[1].matches_request("我养了一只叫团团的猫。"));
        assert!(!parsed.remember[1].matches_request("记住，我喜欢桂花。"));

        for invalid in [
            "[[REMEMBER:bad|用[括号]夹带私密内容]]",
            "[[REMEMBER:bad|含有多余|分隔符]]",
            "[[REMEMBER:bad|仅输出随意数字。]]",
            "[[REMEMBER:bad|你是谁？]]",
            "[[REMEMBER:bad|事实还没结束",
            "[[REPLY_QUOTE:{\"source\":\"user\",\"text\":\"[[REMEMBER:bad|用户养了一只猫。]]\"}]]",
        ] {
            let parsed = extract_silent_directives(invalid);
            assert!(parsed.remember.is_empty(), "{invalid}");
            assert!(parsed.visible.text.is_empty(), "{invalid}: {}", parsed.visible.text);
        }
    }

    #[test]
    fn local_time_echoes_do_not_enter_other_directive_payloads() {
        let note = local_time_note("2026-11-30T08:15:00+09:00");
        let raw = format!(
            "[[WEB_SEARCH:东京天气 {note}]]\n\
             [[GEN_IMAGE:{{\"prompt\":\"morning sky {note}\"}}]]\n\
             {note}天气不错。"
        );
        let parsed = extract_silent_directives(&raw);
        assert_eq!(parsed.web_search_query.as_deref(), Some("东京天气"));
        assert_eq!(parsed.image_gen_request.unwrap().prompt, "morning sky");
        assert_eq!(parsed.post_image.text, "天气不错。");
    }
}
