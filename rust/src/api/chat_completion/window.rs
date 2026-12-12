//! Final per-attempt guard: archive maintenance, search and delivery run independently.
use super::ChatTurnInput;

// Providers do not share a tokenizer. Count CJK at about one unit per character,
// include per-bubble time/quote wrappers and reserve generation space separately.
fn units(text: &str) -> usize {
    (text.len() + text.chars().count()).div_ceil(4)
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
