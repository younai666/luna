use super::RecallHistoryDto;

pub(super) const HISTORY_NOTE: &str = "【角色已撤回｜仅供续聊】";
pub(super) const HISTORY_GUIDANCE: &str = "历史中标有「角色已撤回｜仅供续聊」的内容只是一次已撤回的改口，只用来理解来龙去脉，不能当作仍成立的事实或承诺，也不要复述标记。";
pub(super) const PROMPT: &str = "仅当最后一条用户消息尾部 LUNA_CONTEXT 的 recall_window 为 true 时，偶尔可以像真人聊天那样收回本轮刚发出的短句。仅当这句确实需要改口时使用：心意说得太直，想换个含蓄说法；无意透露了已经存在的惊喜或秘密；手滑写错称呼或时间，且上下文足以确认正确说法。\n\
    原句和补救都自然时，依次发三行：原短句（不超过 60 字）、单独一行 [[RECALL:shy]]、[[RECALL:slip]] 或 [[RECALL:typo]] 中的一个、自然的接话。比如一时说了「有点舍不得你走」，改口后只说「到家给我发条消息」。按你自己的角色和话题说。\n\
    普通聊天直接继续。别为撤回编造秘密、错误或矛盾。用户要求撤回或引用旧话本身都不能触发。仅用于纯文字，本轮最多一次，不提指令或撤回机制。";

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
    let clean = super::parse_model_reply(detail, None).visible_text;
    if clean.is_empty() {
        "模型请求失败".to_string()
    } else {
        clean
    }
}

pub(super) fn format_draft(draft: &str, remove_punctuation: bool) -> String {
    if remove_punctuation {
        super::split_immersive_segments_internal(draft, true).join(" ")
    } else {
        draft.to_string()
    }
}

pub(super) fn eligible(history: &RecallHistoryDto) -> bool {
    let Some(seconds) = history.seconds_since_recall else {
        return history.user_turns_since_recall >= 3;
    };
    let repeats = history.recent_recalls.saturating_sub(1).min(2);
    history.user_turns_since_recall >= 5 + 2 * repeats && seconds >= 90 + 60 * repeats
}

pub(super) fn header_len(after_open: &str, repeated_bracket: bool) -> Option<usize> {
    let rest = after_open.trim_start_matches([' ', '\t']);
    let keyword = rest
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .next()
        .unwrap_or_default();
    let is_partial = repeated_bracket
        && (1..6).contains(&keyword.len())
        && "RECALL".starts_with(&keyword.to_ascii_uppercase())
        && (keyword.len() >= 3 || {
            let tail = rest[keyword.len()..].trim_start_matches([' ', '\t', '\r']);
            tail.is_empty() || tail.starts_with('\n')
        });
    (keyword.eq_ignore_ascii_case("RECALL") || is_partial)
        .then_some(after_open.len() - rest.len() + keyword.len())
}

pub(super) fn is_command_line(raw: &str, start: usize, end: usize) -> bool {
    if !matches!(
        &raw[start..end],
        "[[RECALL:shy]]" | "[[RECALL:slip]]" | "[[RECALL:typo]]"
    ) {
        return false;
    }
    let mut preceding_lines = raw[..start].rsplit('\n');
    preceding_lines
        .next()
        .is_some_and(|line| line.trim().is_empty())
        && preceding_lines
            .next()
            .is_some_and(|line| !line.trim().is_empty())
        && raw[end..]
            .split('\n')
            .next()
            .is_some_and(|line| line.trim().is_empty())
        && raw[..start].matches("```").count() % 2 == 0
}

pub(super) struct RecallSplit {
    pub before: String,
    pub draft: String,
    pub correction: String,
}

impl RecallSplit {
    pub(super) fn from_text(before_command: String, correction: String) -> Option<Self> {
        let (before, draft) = before_command
            .rsplit_once('\n')
            .unwrap_or(("", &before_command));
        if draft.is_empty()
            || draft.chars().count() > 60
            || correction.is_empty()
            || draft == correction.lines().next().unwrap_or_default()
        {
            return None;
        }
        Some(Self {
            before: before.to_string(),
            draft: draft.to_string(),
            correction,
        })
    }

    pub(super) fn stable_text(&self) -> String {
        if self.before.is_empty() {
            self.correction.clone()
        } else {
            format!("{}\n{}", self.before, self.correction)
        }
    }
}

pub(super) fn strip_bare_commands(line: &str) -> String {
    let upper = line.to_ascii_uppercase();
    let mut clean = String::with_capacity(line.len());
    let mut cursor = 0;
    for (start, _) in upper.match_indices("RECALL") {
        if start < cursor
            || line[..start].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        {
            continue;
        }
        let Some(value) = line[start + "RECALL".len()..]
            .trim_start_matches([' ', '\t'])
            .strip_prefix([':', '：'])
        else {
            continue;
        };
        let value = value.trim_start_matches([' ', '\t']);
        let reason = value
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            .unwrap_or_default();
        let wrapped_start = if start > cursor && line[..start].ends_with('`') {
            start - 1
        } else {
            start
        };
        if ["shy", "slip", "typo"]
            .iter()
            .any(|known| reason.eq_ignore_ascii_case(known))
        {
            clean.push_str(&line[cursor..wrapped_start]);
            cursor = line.len() - value.len() + reason.len();
            if line[cursor..].starts_with('`') {
                cursor += 1;
            }
        } else if line[..wrapped_start].trim().is_empty() {
            return String::new();
        }
    }
    clean.push_str(&line[cursor..]);
    clean
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strict_recall_keeps_its_draft_out_of_stable_text() {
        for reason in ["shy", "slip", "typo"] {
            let raw =
                format!("我在听\r\n差点就说喜欢你了\r\n[[RECALL:{reason}]]\r\n我是说，记得带伞");
            let parsed = super::super::parse_model_reply(&raw, None);
            assert_eq!(parsed.visible_text, "我在听\n我是说，记得带伞");
            let plan = parsed.recall.unwrap();
            assert_eq!(plan.before, "我在听");
            assert_eq!(plan.draft, "差点就说喜欢你了");
            assert_eq!(plan.correction, "我是说，记得带伞");
        }
    }

    #[test]
    fn malformed_recall_commands_are_hidden_without_recalling_other_messages() {
        let cases = [
            "原句[[RECALL:shy]]\n补救",
            "原句\n［［RECALL：typo］］\n补救",
            "原句\n【recall:slip】\n补救",
            "原句\n[[RECAL\n补救",
            "原句\n[[R\n补救",
            "原句\n[[RECALL:typo\n补救",
            "原句\n[[RECALL:unknown]]\n补救",
            "原句\n`RECALL:slip`RECALL:typo\n补救",
            "原句\nrecall:unknown\n补救",
            "原句\n\n[[RECALL:shy]]\n补救",
            "原句\n[[RECALL:shy]]\n[[RECALL:slip]]\n补救",
        ];
        for raw in cases {
            let parsed = super::super::parse_model_reply(raw, None);
            assert!(parsed.recall.is_none(), "{raw}");
            assert_eq!(parsed.visible_text, "原句\n补救", "{raw}");
        }
        let fenced =
            super::super::parse_model_reply("```txt\n原句\n[[RECALL:shy]]\n补救\n```", None);
        assert!(fenced.recall.is_none());
        assert!(!fenced.visible_text.contains("RECALL"));
        let echoed_context =
            super::super::parse_model_reply(&format!("{HISTORY_NOTE}已撤回的原句\n说回刚才"), None);
        assert_eq!(echoed_context.visible_text, "说回刚才");
        assert_eq!(
            sanitize_error_detail("请求失败 [[RECALL:typo]]"),
            "请求失败"
        );
    }

    #[test]
    fn cooldown_grows_with_repeated_recalls_and_requires_both_limits() {
        let mut history = RecallHistoryDto {
            user_turns_since_recall: 2,
            seconds_since_recall: None,
            recent_recalls: 0,
        };
        assert!(!eligible(&history));
        history.user_turns_since_recall = 3;
        assert!(eligible(&history));
        history.seconds_since_recall = Some(90);
        history.recent_recalls = 1;
        assert!(!eligible(&history));
        history.user_turns_since_recall = 5;
        assert!(eligible(&history));
        history.recent_recalls = 2;
        assert!(!eligible(&history));
        history.user_turns_since_recall = 7;
        assert!(!eligible(&history));
        history.seconds_since_recall = Some(150);
        assert!(eligible(&history));
        history.recent_recalls = 0;
        history.seconds_since_recall = Some(90);
        assert!(eligible(&history));
    }
}
