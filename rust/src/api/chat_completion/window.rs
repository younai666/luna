//! Final per-attempt guard: archive maintenance, search and delivery run independently.
use super::ChatTurnInput;

// Providers do not share a tokenizer. Count CJK at about one unit per character,
// include per-bubble time/quote wrappers and reserve generation space separately.
fn units(text: &str) -> usize {
    (text.len() + text.chars().count()).div_ceil(4)
}

// Only under pressure, trade ambient context and style hints for a complete exchange.
// Never discard a directive, a quote, a boundary or a search result.
pub(super) fn prepare<'a>(
    turns: &'a [ChatTurnInput],
    capacity: usize,
    system: &str,
    note: &mut Option<String>,
) -> Result<&'a [ChatTurnInput], (u16, String)> {
    let original = fit(turns, capacity, system, note.as_deref());
    let kept = original.as_ref().map_or(0, |window| window.len());
    if kept == turns.len()
        || note.is_none()
        || original.as_ref().is_ok_and(|window| {
            window
                .windows(2)
                .any(|pair| pair[0].role == "assistant" && pair[1].role == "user")
        })
    {
        return original;
    }
    let Some(mut fields) = note.as_deref().and_then(super::decode_context) else {
        return original;
    };
    let before = fields.len();
    for key in [
        "learned_expressions",
        "recent_reactions",
        "expression_hint",
        "sticker_labels",
    ] {
        fields.remove(key);
    }
    let mut trimmed = fields.len() != before;
    if let Some(background) = fields.get_mut("background").and_then(|v| v.as_object_mut()) {
        trimmed |= background.remove("ambient_group").is_some();
        if background.is_empty() {
            fields.remove("background");
        }
    }
    if trimmed {
        let lean = super::encode_context(fields);
        if let Ok(window) = fit(turns, capacity, system, lean.as_deref()) {
            if window.len() > kept {
                *note = lean;
                return Ok(window);
            }
        }
    }
    original
}

pub(super) fn fit<'a>(
    turns: &'a [ChatTurnInput],
    capacity: usize,
    system: &str,
    tail: Option<&str>,
) -> Result<&'a [ChatTurnInput], (u16, String)> {
    let reserve = (capacity / 8).clamp(512, 8192);
    let mut left =
        capacity.saturating_sub(reserve + units(system) + units(tail.unwrap_or_default()) + 64);
    let mut start = turns.len();
    for (i, turn) in turns.iter().enumerate().rev() {
        let quotes: usize = turn
            .reply_quotes
            .iter()
            .flatten()
            .map(|q| units(&q.text) + 32)
            .sum();
        let cost = units(&turn.content)
            + quotes
            + turn.images.len() * 768
            + 12
            + turn
                .message_times
                .as_ref()
                .map_or(0, |times| times.len() * 12);
        let Some(rest) = left.checked_sub(cost) else {
            break;
        };
        left = rest;
        // Never start a truncated window midway through an exchange. A followup
        // needs its user anchor as well as the last assistant delivery.
        if i == 0 || turn.role == "user" && turns[i - 1].role != "user" {
            start = i;
        }
    }
    if start == turns.len() {
        return Err((
            0,
            "本轮消息与角色上下文超出模型容量，请缩短消息、减少图片或调整上下文长度".into(),
        ));
    }
    Ok(&turns[start..])
}

#[cfg(test)]
mod tests {
    use super::*;
    fn turn(role: &str, n: usize) -> ChatTurnInput {
        serde_json::from_value(serde_json::json!({"role":role,"content":"月".repeat(n)})).unwrap()
    }
    #[test]
    fn pressure_removes_only_style_and_only_when_it_recovers_a_turn() {
        let turns = [
            turn("user", 2200),
            turn("assistant", 400),
            turn("user", 400),
        ];
        let mut note = Some(super::super::update_runtime_context(None, |fields| {
            fields.insert("learned_expressions".into(), "月".repeat(900).into());
            fields.insert("search_results".into(), "搜索结果".into());
            fields.insert("background".into(), "不要叫小名".into());
            fields.insert("quote_targets".into(), "引用".into());
        }));
        let before = note.clone();
        assert_eq!(prepare(&turns, 8192, "", &mut note).unwrap(), turns);
        assert_eq!(before, note);
        assert_eq!(prepare(&turns, 4096, "", &mut note).unwrap(), turns);
        let kept = note.as_deref().unwrap();
        assert!(!kept.contains("learned_expressions"));
        for field in ["搜索结果", "不要叫小名", "引用"] {
            assert!(kept.contains(field));
        }
        assert!(prepare(&turns, 4096, &"月".repeat(3500), &mut note).is_err());
    }

    #[test]
    fn ambient_group_can_yield_to_history_but_explicit_sources_and_followup_survive() {
        let turns = [
            turn("user", 2200),
            turn("assistant", 475),
            turn("user", 570),
        ];
        let mut note = Some(super::super::update_runtime_context(None, |fields| {
            fields.insert("background".into(), serde_json::json!({"ambient_group":["闲聊".repeat(120)],
                 "recent_background":["相处边界：别叫小名","用户发的朋友圈：贝壳"],"earlier_user_words":["蓝色"]}));
            fields.insert("short_followup".into(), serde_json::json!({"wrap_up":true}));
        }));
        assert_eq!(prepare(&turns, 4096, "", &mut note).unwrap(), turns);
        let tail = note.unwrap();
        assert!(!tail.contains("闲聊"));
        for cue in ["别叫小名", "贝壳", "蓝色", "wrap_up"] {
            assert!(tail.contains(cue));
        }
    }
    #[test]
    fn hundred_turn_habit_hint_expires_after_a_change_of_tone() {
        let mut turns = Vec::new();
        for _ in 0..100 {
            turns.push(turn("user", 8));
            let mut reply = turn("assistant", 12);
            reply.content.push('？');
            turns.push(reply);
        }
        assert!(super::super::repeated_habit(&turns).is_some());
        turns.push(turn("user", 3));
        let mut answer = turn("assistant", 4);
        answer.content = "刚听到窗外的雨声了。".into();
        turns.push(answer);
        assert!(super::super::repeated_habit(&turns).is_none());
    }
    #[test]
    fn keeps_whole_turns_and_rebudgets_for_search_and_followup() {
        let turns = [
            turn("user", 2100),
            turn("assistant", 500),
            turn("user", 450),
            turn("assistant", 100),
        ];
        assert_eq!(fit(&turns, 4096, "", None).unwrap().len(), 4);
        assert_eq!(
            fit(&turns, 4096, "", Some(&"月".repeat(500))).unwrap(),
            &turns[2..]
        );
        assert!(fit(&turns, 4096, &"月".repeat(3000), None).is_err());
        assert!(fit(&[turn("user", 5000)], 4096, "", None).is_err());
    }
}
