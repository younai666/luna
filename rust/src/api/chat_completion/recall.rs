use std::borrow::Cow;

use super::directives::{matching_brackets, trim_horizontal_start, CLOSE, OPEN};
use super::ChatInteractionContextDto;

pub(super) const HISTORY_NOTE: &str = "【角色已撤回｜仅供续聊】";
pub(super) const HISTORY_GUIDANCE: &str = "历史中「角色已撤回｜仅供续聊」仅作背景，事实以改口为准。";
pub(super) const DYNAMIC_PROMPT: &str =
    "本轮允许纯文字撤回改口一次：分三行写 原短句（≤60字）、[[RECALL]]、改口。";

pub(super) fn hide_history_notes(raw: &str) -> String {
    raw.lines()
        .map(|line| {
            line.split_once(HISTORY_NOTE)
                .map_or(line, |(before, _)| before)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn sanitize_error_detail(detail: &str) -> String {
    let clean: String = detail
        .trim()
        .chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'))
        .take(600)
        .collect();
    if clean.trim().is_empty() {
        "模型请求失败".to_string()
    } else {
        clean
    }
}

pub(super) fn window_open(context: &ChatInteractionContextDto, roll: u8) -> bool {
    let Some(turns) = context.user_turns_since_recall else {
        return false;
    };
    // Use the same threshold after one recall, including after a restart.
    let cooled_down = context
        .last_recall_at_ms
        .is_none_or(|at| turns >= 12 + at.rem_euclid(7) as u32);
    cooled_down && roll < 64
}

pub(super) fn header_len(after_open: &str, repeated_bracket: bool) -> Option<usize> {
    let rest = trim_horizontal_start(after_open);
    let keyword = rest
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .next()
        .unwrap_or_default();
    let is_partial = repeated_bracket
        && (1..6).contains(&keyword.len())
        && "RECALL".starts_with(&keyword.to_ascii_uppercase())
        && (keyword.len() >= 3 || {
            let tail = trim_horizontal_start(&rest[keyword.len()..]);
            tail.is_empty() || tail.starts_with(['\r', '\n'])
        });
    (keyword.eq_ignore_ascii_case("RECALL") || is_partial)
        .then_some(after_open.len() - rest.len() + keyword.len())
}

fn is_command_line(line: &str) -> bool {
    let line = line.trim();
    let body = line.trim_start_matches(OPEN);
    let opening = &line[..line.len() - body.len()];
    let Some(end) = body.find(CLOSE) else {
        return false;
    };
    let command = body[..end].trim();
    matching_brackets(opening, &body[end..])
        && match command.split_once([':', '：']) {
            Some((label, reason)) => {
                label.trim().eq_ignore_ascii_case("RECALL") && is_reason(reason.trim())
            }
            None => command.eq_ignore_ascii_case("RECALL"),
        }
}

/// Locate the first explicit command with an authored draft outside a code fence.
pub(super) fn first_command_line(raw: &str) -> Option<usize> {
    let mut fence = super::segmentation::Fence::default();
    let mut offset = 0;
    let mut has_draft = false;
    for line in raw.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let start = offset + line.len() - trimmed.len();
        offset += line.len();
        if fence.consume(trimmed) {
            has_draft = false;
            continue;
        }
        if is_command_line(trimmed) {
            if has_draft {
                return Some(start);
            }
        } else if !trimmed.is_empty() {
            has_draft = true;
        }
    }
    None
}

fn is_reason(value: &str) -> bool {
    ["shy", "slip", "typo"]
        .iter()
        .any(|known| value.eq_ignore_ascii_case(known))
}

pub(super) fn strip_bare_commands(line: &str) -> Cow<'_, str> {
    let mut clean = String::new();
    let mut cursor = 0;
    const LABEL: &str = "RECALL";
    let in_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    for (start, _) in line.match_indices(['r', 'R']) {
        if start < cursor
            || !line[start..]
                .get(..LABEL.len())
                .is_some_and(|label| label.eq_ignore_ascii_case(LABEL))
            || line[..start].ends_with(in_word)
        {
            continue;
        }
        let Some(value) =
            trim_horizontal_start(&line[start + LABEL.len()..]).strip_prefix([':', '：'])
        else {
            continue;
        };
        let value = trim_horizontal_start(value);
        let reason = value
            .split(|ch: char| !in_word(ch))
            .next()
            .unwrap_or_default();
        let wrapped_start = if start > cursor && line[..start].ends_with('`') {
            start - 1
        } else {
            start
        };
        if is_reason(reason) {
            clean.push_str(&line[cursor..wrapped_start]);
            cursor = line.len() - value.len() + reason.len();
            if line[cursor..].starts_with('`') {
                cursor += 1;
            }
        } else if line[..wrapped_start].trim().is_empty() {
            return Cow::Borrowed("");
        }
    }
    if cursor == 0 {
        Cow::Borrowed(line)
    } else {
        clean.push_str(&line[cursor..]);
        Cow::Owned(clean)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strict_recall_keeps_its_draft_out_of_stable_text() {
        for command in ["[[RECALL]]", "[[RECALL:shy]]", "[[RECALL:slip]]", "[[RECALL:typo]]"] {
            let raw =
                format!("我在听\r\n差点就说喜欢你了\r\n{command}\r\n我是说，记得带伞");
            let parsed = super::super::parse_model_reply(&raw);
            assert_eq!(parsed.visible.text, "我在听\n我是说，记得带伞");
            let plan = parsed.recall.unwrap();
            assert_eq!(plan.correction_at, "我在听\n".len());
            assert_eq!(plan.draft, "差点就说喜欢你了");
        }
    }

    #[test]
    fn malformed_recall_commands_are_hidden_without_recalling_other_messages() {
        let cases = [
            "原句[[RECALL:shy]]\n补救",
            "原句\n[[RECAL\n补救",
            "原句\n[[R\n补救",
            "原句\n[[RECALL:typo\n补救",
            "原句\n[[RECALL:unknown]]\n补救",
            "原句\n`RECALL:slip`RECALL:typo\n补救",
            "原句\nrecall:unknown\n补救",
            "原句\n`[[RECALL:shy]]`\n补救",
            "原句\n[[RECALL:shy]\n补救",
            "原句\n[[RECALL:shy]] 引用\n补救",
        ];
        for raw in cases {
            let parsed = super::super::parse_model_reply(raw);
            assert!(parsed.recall.is_none(), "{raw}");
            let expected = if raw.contains(" 引用") {
                "原句\n引用\n补救"
            } else {
                "原句\n补救"
            };
            assert_eq!(parsed.visible.text, expected, "{raw}");
        }
        let fenced = super::super::parse_model_reply("```txt\n原句\n[[RECALL:shy]]\n补救\n```");
        assert!(fenced.recall.is_none());
        assert!(!fenced.visible.text.contains("RECALL"));
        let echoed_context =
            super::super::parse_model_reply(&format!("{HISTORY_NOTE}已撤回的原句\n说回刚才"));
        assert_eq!(echoed_context.visible.text, "说回刚才");
        assert_eq!(
            sanitize_error_detail("请求失败 [[RECALL:typo]]"),
            "请求失败 [[RECALL:typo]]"
        );
    }

    #[test]
    fn independent_commands_tolerate_case_fullwidth_brackets_and_spaces() {
        for command in [
            "  ［［ reCALL ： TyPo ］ ］  ",
            "　【recall: Slip】　",
            "[ RECALL : SHY ]",
        ] {
            let raw = format!("一句照常发\n原句\n\n{command}\n补救");
            let parsed = super::super::parse_model_reply(&raw);
            assert_eq!(parsed.visible.text, "一句照常发\n补救", "{raw}");
            let plan = parsed.recall.unwrap();
            assert_eq!(plan.draft, "原句");
        }
    }

    #[test]
    fn a_clear_command_drops_discarded_text_even_when_the_animation_is_ineligible() {
        for raw in [
            format!("前文\n{}\n[[RECALL:typo]]\n补救", "错".repeat(61)),
            "前文\n原句\n[[RECALL:shy]]\n[[RECALL:typo]]\n补救".into(),
            "前文\n补救\n[[RECALL:slip]]\n补救".into(),
            "前文\n原句\n[[RECALL:slip]]\n补救\n[[WEB_SEARCH:查找新闻]]".into(),
        ] {
            let parsed = super::super::parse_model_reply(&raw);
            assert!(parsed.recall.is_none(), "{raw}");
            assert_eq!(parsed.visible.text, "前文\n补救", "{raw}");
        }
        let parsed = super::super::parse_model_reply("前文\n原句\n[[RECALL:typo]]");
        assert!(parsed.recall.is_none());
        assert_eq!(parsed.visible.text, "前文");
    }

    #[test]
    fn the_fence_uses_matching_markers_and_ignores_inline_backticks() {
        let raw = "```txt\n原句\n~~~\n[[RECALL:shy]]\n```\n补救";
        let parsed = super::super::parse_model_reply(raw);
        assert!(parsed.recall.is_none());
        assert!(parsed.visible.text.contains("原句"));

        let raw = "~~~text\n原句\n[[RECALL:shy]]\n~~~~\n这句只是在展示代码\n`代码`以外的口误\n[[RECALL:typo]]\n补救";
        assert_eq!(first_command_line(raw), raw.rfind("[[RECALL:typo]]"));
        let raw = "这几个符号 ``` 在行内\n原句\n[[RECALL:shy]]\n补救";
        assert!(super::super::parse_model_reply(raw).recall.is_some());
        assert!(matches!(
            strip_bare_commands("I recall that too"),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn cooldown_is_stable_for_each_recall_and_uses_a_quarter_of_rolls_afterward() {
        let mut context = ChatInteractionContextDto {
            short_followup: None,
            single_user_message_id: None,
            consecutive_reactions: 0,
            last_recall_at_ms: None,
            user_turns_since_recall: Some(1),
            ..Default::default()
        };
        assert!(window_open(&context, 0));
        context.user_turns_since_recall = None;
        assert!(!window_open(&context, 0));
        for (timestamp, cooldown) in [(1001, 12), (1007, 18)] {
            context.last_recall_at_ms = Some(timestamp);
            context.user_turns_since_recall = Some(cooldown - 1);
            assert!(!window_open(&context, 0));
            context.user_turns_since_recall = Some(cooldown);
            assert!(window_open(&context, 63));
            assert!(!window_open(&context, 64));
            assert_eq!(
                (0..=255)
                    .filter(|&roll| window_open(&context, roll))
                    .count(),
                64
            );
            context.user_turns_since_recall = Some(cooldown + 1);
            assert!(window_open(&context, 0));
        }
    }
}
