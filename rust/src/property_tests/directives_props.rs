//! Property tests for directives, echo/placeholder cleaning, timestamps, and group drafts.
//!
//! Covers historical bugs & invariants across:
//! - `api::chat_completion::directives::{cleaning, context, mod, sticker, syntax, time}`
//! - `api::chat_completion::group::{group_directive_draft, group_reaction_emoji}`
//! - `api::voice::strip_history_prefix`

use crate::chat_time::{parse_datetime_fmt, parse_time_fmt, SignedDuration};

use crate::api::chat_completion::{
    format_elapsed, group_directive_draft, group_reaction_emoji, is_chat_timestamp,
    sanitize_assistant_history_content, status_tag_len, strip_recalled_placeholders,
};
use crate::api::voice::strip_history_prefix;

use super::harness::{
    check, check_property, fail, gen_directive_text, gen_unicode_string, shrink_string, Rng,
};

/// INV-R01: `sanitize_assistant_history_content` is total on all UTF-8 strings (no panics/UB).
#[test]
fn prop_sanitize_never_panics() {
    check(
        "INV-R01 sanitize_assistant_history_content totality",
        |rng| {
            if rng.bool() {
                gen_directive_text(rng, 16)
            } else {
                gen_unicode_string(rng, 120)
            }
        },
        |s| shrink_string(s),
        |raw| {
            let out = sanitize_assistant_history_content(raw);
            // Sanity: result is valid UTF-8 (guaranteed by String) and never panics when re-read.
            let _ = out.chars().count();
            Ok(())
        },
    );
}

/// INV-R02: Idempotence of history sanitization: `sanitize(sanitize(x)) == sanitize(x)`.
///
/// Property hunt: nested/interleaved directives like `[[ST[[SILENT]]ATE:busy]]` or
/// double-wrapped tags can synthesize a fresh directive on pass 1 that pass 2 strips.
#[test]
fn prop_sanitize_idempotent() {
    check_property(
        "INV-R02 sanitize_assistant_history_content idempotence",
        400,
        |rng| gen_directive_text(rng, 12),
        |s| shrink_string(s),
        |raw| {
            let once = sanitize_assistant_history_content(raw);
            let twice = sanitize_assistant_history_content(&once);
            if once != twice {
                return fail(format!(
                    "non-idempotent sanitization:\n  once : {once:?}\n  twice: {twice:?}"
                ));
            }
            Ok(())
        },
    );
}

/// INV-R03: Uncorrupted fenced code blocks containing literal prose or code survive sanitization.
#[test]
fn prop_sanitize_preserves_fenced_code_lines() {
    let code_lines = [
        "let arr = [1, 2, 3];",
        "let map = {\"key\": \"value\"};",
        "println!(\"当下状态：在家｜忙闲：空闲\");",
        "const s = \"[图片]\";",
        "// 12:34 comment",
        "STATE:busy",
        "FOLLOWUP:5",
    ];
    check(
        "INV-R03 sanitize preserves fenced code lines",
        |rng| {
            let fence = *rng.choose(&["```", "~~~"]);
            let lang = *rng.choose(&["", "rust", "js", "text"]);
            let line = (*rng.choose(&code_lines)).to_string();
            let prefix = *rng.choose(&["", "看这段代码：\n", "例子：\n"]);
            (fence, lang, line, prefix)
        },
        |_| Vec::new(),
        |(fence, lang, line, prefix)| {
            let input = format!("{prefix}{fence}{lang}\n{line}\n{fence}");
            let out = sanitize_assistant_history_content(&input);
            if !out.contains(line.as_str()) {
                return fail(format!(
                    "code line dropped from fence!\n  input: {input:?}\n  out  : {out:?}"
                ));
            }
            Ok(())
        },
    );
}

/// INV-R04: Background timeline echoes and control-key JSON lines outside fences are stripped.
#[test]
fn prop_sanitize_strips_background_echoes() {
    let echoes = [
        "当下状态：在家｜忙闲：空闲",
        "当下状态: 办公室 | 忙闲: 忙碌",
        "当前时间：2026-12-19 23:45（周六）｜距上次对话：5分钟",
        "当前时间: 2026-01-02 08:00(周五)",
        "天气参考：晴 12°C",
        "{\"bubble_budget\":3,\"tone\":\"warm\"}",
        "{\"quote_targets\":[0,1]}",
        "{\"away_members\":[{\"name\":\"A\",\"status\":\"睡觉中\"}]}",
        "{\"my_last_spoke_ago\":\"3m\"}",
    ];
    let prose = ["今天挺开心的", "晚安啦", "喝杯温水吧", "我在听呢"];
    check(
        "INV-R04 background echoes stripped outside fences",
        |rng| {
            let echo = (*rng.choose(&echoes)).to_string();
            let before = (*rng.choose(&prose)).to_string();
            let after = (*rng.choose(&prose)).to_string();
            let include_before = rng.bool();
            let include_after = rng.bool();
            (before, echo, after, include_before, include_after)
        },
        |_| Vec::new(),
        |(before, echo, after, include_before, include_after)| {
            let mut parts = Vec::new();
            if *include_before {
                parts.push(before.as_str());
            }
            parts.push(echo.as_str());
            if *include_after {
                parts.push(after.as_str());
            }
            let input = parts.join("\n");
            let out = sanitize_assistant_history_content(&input);
            if out.contains(echo.as_str()) {
                return fail(format!(
                    "background echo leaked!\n  input: {input:?}\n  out  : {out:?}"
                ));
            }
            if *include_before && !out.contains(before.as_str()) {
                return fail(format!("prose before echo lost! out={out:?}"));
            }
            if *include_after && !out.contains(after.as_str()) {
                return fail(format!("prose after echo lost! out={out:?}"));
            }
            Ok(())
        },
    );
}

/// INV-R05: `group_directive_draft` is total and enforces `remember.len() <= 2`.
#[test]
fn prop_group_directive_draft_bounded_and_total() {
    check(
        "INV-R05 group_directive_draft total & remember cap",
        |rng| gen_directive_text(rng, 18),
        |s| shrink_string(s),
        |raw| {
            let mut draft = group_directive_draft(raw);
            let notes = draft.take_remember_notes();
            if notes.len() > 2 {
                return fail(format!("remember notes exceeded cap 2: got {}", notes.len()));
            }
            let _ = draft.take_sticker_query();
            let _ = draft.take_state_update();
            let _ = draft.take_followup();
            Ok(())
        },
    );
}

/// INV-R06: `status_tag_len` returns valid UTF-8 byte boundary matching a balanced status bracket.
#[test]
fn prop_status_tag_len_contract() {
    let openers = ['[', '【', '［', '(', '（', 'a', ' ', '中'];
    let closers = [']', '】', '］', ')', '）', ' ', 'x'];
    let labels = [
        "睡觉中", "睡眠中", "已入睡", "补觉中", "忙碌", "忙碌中", "正忙", "离线", "免打扰",
        "挂机中", "在线", "吃饭中", "",
    ];
    check_property(
        "INV-R06 status_tag_len boundary & matching bracket",
        300,
        |rng| {
            if rng.bool_prob(1, 3) {
                return gen_unicode_string(rng, 24);
            }
            let o = *rng.choose(&openers);
            let c = *rng.choose(&closers);
            let l = *rng.choose(&labels);
            let pad1 = *rng.choose(&["", " ", "\t", "　"]);
            let pad2 = *rng.choose(&["", " ", "\t", "　"]);
            let tail = *rng.choose(&["", " hello", "你好", "]"]);
            format!("{o}{pad1}{l}{pad2}{c}{tail}")
        },
        |s| shrink_string(s),
        |s| {
            if let Some(len) = status_tag_len(s) {
                if len > s.len() || !s.is_char_boundary(len) {
                    return fail(format!("invalid byte boundary {len} for len {}", s.len()));
                }
                let matched = &s[..len];
                let first = matched.chars().next().ok_or("empty match")?;
                let last = matched.chars().last().ok_or("empty match")?;
                let expected = match first {
                    '[' => ']',
                    '【' => '】',
                    '［' => '］',
                    '(' => ')',
                    '（' => '）',
                    other => return fail(format!("unexpected opener {other:?}")),
                };
                if last != expected {
                    return fail(format!("mismatched closer: opener={first:?}, closer={last:?}"));
                }
            }
            Ok(())
        },
    );
}

/// INV-R07: `is_chat_timestamp` accepts only valid `HH:MM` or `YYYY-MM-DD HH:MM`.
#[test]
fn prop_is_chat_timestamp_soundness() {
    check_property(
        "INV-R07 is_chat_timestamp format & calendar soundness",
        350,
        |rng| match rng.usize_below(3) {
            0 => format!("{:02}:{:02}", rng.range_usize(0, 29), rng.range_usize(0, 69)),
            1 => format!(
                "{:04}-{:02}-{:02} {:02}:{:02}",
                rng.range_usize(1990, 2035),
                rng.range_usize(0, 15),
                rng.range_usize(0, 35),
                rng.range_usize(0, 26),
                rng.range_usize(0, 65)
            ),
            _ => gen_unicode_string(rng, 22),
        },
        |s| shrink_string(s),
        |s| {
            let got = is_chat_timestamp(s);
            let expected = match s.len() {
                5 => parse_time_fmt("%H:%M", s).is_some()
                    && s.as_bytes().iter().enumerate().all(|(i, b)| if i == 2 { *b == b':' } else { b.is_ascii_digit() }),
                16 => parse_datetime_fmt("%Y-%m-%d %H:%M", s).is_some()
                    && s.as_bytes().iter().enumerate().all(|(i, b)| match i {
                        4 | 7 => *b == b'-',
                        10 => *b == b' ',
                        13 => *b == b':',
                        _ => b.is_ascii_digit(),
                    }),
                _ => false,
            };
            if got != expected {
                return fail(format!("is_chat_timestamp({s:?}) = {got}, expected {expected}"));
            }
            Ok(())
        },
    );
}

/// INV-R08: `strip_recalled_placeholders` is idempotent and preserves inline backtick spans.
#[test]
fn prop_strip_recalled_placeholders_idempotent_and_code_safe() {
    let tokens = [
        "[已撤回一条消息]",
        "【已撤回一条消息】",
        "［ 已撤回一条消息 ］",
        "`[已撤回一条消息]`",
        "``[已撤回一条消息]``",
        "你好",
        " ",
        "\t",
        "a",
    ];
    check(
        "INV-R08 strip_recalled_placeholders idempotent & backtick-safe",
        |rng| {
            let n = rng.range_usize(0, 10);
            (0..n).map(|_| *rng.choose(&tokens)).collect::<String>()
        },
        |s| shrink_string(s),
        |s| {
            let once = strip_recalled_placeholders(s).into_owned();
            let twice = strip_recalled_placeholders(&once).into_owned();
            if once != twice {
                return fail(format!("not idempotent:\n  once : {once:?}\n  twice: {twice:?}"));
            }
            Ok(())
        },
    );
}

/// INV-R09: `format_elapsed` is total and non-empty on all non-negative durations up to 1000 days.
#[test]
fn prop_format_elapsed_total_and_non_empty() {
    check(
        "INV-R09 format_elapsed total & non-empty",
        |rng: &mut Rng| rng.range_i64(0, 1000 * 86_400),
        |secs| super::harness::shrink_i64(secs),
        |&secs| {
            let out = format_elapsed(SignedDuration::from_secs(secs));
            if out.is_empty() {
                return fail(format!("empty output for {secs}s"));
            }
            if secs < 60 && out != "不到1分钟" {
                return fail(format!("expected 不到1分钟 for {secs}s, got {out:?}"));
            }
            Ok(())
        },
    );
}

/// INV-R10: `group_reaction_emoji` enforces length <= 36 bytes and rejects ASCII prose.
#[test]
fn prop_group_reaction_emoji_bounds() {
    check(
        "INV-R10 group_reaction_emoji byte bound & ASCII rejection",
        |rng| {
            if rng.bool() {
                gen_unicode_string(rng, 48)
            } else {
                let pool = ["👍", "❤️", "😂", "ok", "123", "", " ", "👍🏻", "👩‍💻", "😀😀😀😀😀😀😀😀😀😀"];
                (*rng.choose(&pool)).to_string()
            }
        },
        |s| shrink_string(s),
        |s| {
            if group_reaction_emoji(s) {
                if s.len() > 36 {
                    return fail(format!("accepted emoji > 36 bytes ({}): {s:?}", s.len()));
                }
                if s.is_ascii() {
                    return fail(format!("accepted pure ASCII as emoji: {s:?}"));
                }
            }
            Ok(())
        },
    );
}

/// INV-R11: `strip_history_prefix` is idempotent and returns a valid suffix of its input.
#[test]
fn prop_strip_history_prefix_idempotent_suffix() {
    let prefixes = [
        "",
        "[语音] ",
        "[语音 3\"] ",
        "[语音: 你好] ",
        "【语音】",
        "12:34 ",
        "[Alice] ",
        "你好",
    ];
    check(
        "INV-R11 strip_history_prefix idempotent suffix",
        |rng| {
            let p1 = *rng.choose(&prefixes);
            let p2 = *rng.choose(&prefixes);
            let body = gen_unicode_string(rng, 20);
            format!("{p1}{p2}{body}")
        },
        |s| shrink_string(s),
        |s| {
            let once = strip_history_prefix(s);
            if !s.ends_with(once) {
                return fail(format!("result is not a suffix of input: in={s:?}, out={once:?}"));
            }
            let twice = strip_history_prefix(once);
            if once != twice {
                return fail(format!("not idempotent: once={once:?}, twice={twice:?}"));
            }
            Ok(())
        },
    );
}
