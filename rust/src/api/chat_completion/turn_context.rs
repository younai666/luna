//! Build the private, per-turn tail once. Cached persona and history never change here.
use super::{
    ai_reply_quote, directives, ChatInteractionContextDto, ChatTurnInput, DialogueContext,
};
pub(super) type ContextFields = serde_json::Map<String, serde_json::Value>;

pub(super) fn runtime_context(
    memory: &DialogueContext,
    quotes: &[ai_reply_quote::CatalogEntry],
    recall: bool,
    search: Option<&str>,
    time_gap: Option<&crate::chat_time::MessageGap>,
) -> ContextFields {
    let mut context = serde_json::Map::new();
    if let Some(dialogue_quotes) = &memory.dialogue_quotes {
        context.insert("dialogue_quotes".into(), serde_json::json!(dialogue_quotes));
    }
    if !memory.background_is_empty() {
        context.insert("background".into(), serde_json::json!(memory));
    }
    if !memory.learned_expressions.is_empty() {
        context.insert(
            "learned_expressions".into(),
            serde_json::json!({
                "hint": "过往习惯，随意取舍。",
                "items": memory.learned_expressions,
            }),
        );
    }
    if !quotes.is_empty() {
        context.insert("quote_targets".into(), serde_json::json!(quotes));
    }
    if recall {
        context.insert("recall_window".into(), true.into());
    }
    if let Some(search) = search {
        context.insert("search_results".into(), search.into());
    }
    if let Some(time_gap) = time_gap {
        context.insert("time_gap".into(), directives::time_gap_note(time_gap));
    }
    context
}

pub(super) fn encode_context(context: ContextFields) -> Option<String> {
    (!context.is_empty()).then(|| {
        format!(
            "[[{}:{}]]",
            directives::RUNTIME_CONTEXT_TAG,
            serde_json::Value::Object(context)
        )
    })
}

pub(super) fn short_followup_tail_fields(
    state: super::ShortFollowupDto,
    mut context: ContextFields,
) -> ContextFields {
    let mut status = serde_json::json!(state);
    status["direction"] = if state.wrap_up {
        "系统续发信号（非用户新发消息）：这是最后一条。只把刚才没说完的话说完，以正文收尾，不另起话题。"
    } else if state.sustain {
        "系统续发信号（非用户新发消息）：对方正等你持续说。接着上一句推进一小步，事情还在继续就附 [[FOLLOWUP:sustain]]。"
    } else {
        "系统续发信号（非用户新发消息）：顺着你刚才的话多说一点；说完整了就停。"
    }
    .into();
    context.insert("short_followup".into(), status);
    context
}

#[cfg(test)]
pub(super) fn short_followup_tail(state: super::ShortFollowupDto, context: ContextFields) -> String {
    encode_context(short_followup_tail_fields(state, context))
        .expect("short_followup is always present")
}

pub(super) fn is_closing(turns: &[ChatTurnInput]) -> bool {
    let Some((last, earlier)) = turns.split_last() else {
        return false;
    };
    last.role == "user"
        && earlier.last().is_none_or(|turn| turn.role != "user")
        && last.images.is_empty()
        && last.reply_quotes.as_ref().is_none_or(Vec::is_empty)
        && crate::api::group_chat::is_farewell(&last.content)
}

#[cfg(test)]
pub(super) fn runtime_context_note(
    memory: &DialogueContext,
    quotes: &[ai_reply_quote::CatalogEntry],
    recall: bool,
    search: Option<&str>,
    time_gap: Option<&crate::chat_time::MessageGap>,
) -> Option<String> {
    encode_context(runtime_context(memory, quotes, recall, search, time_gap))
}

pub(super) fn add_reactions(context: &mut ContextFields, interaction_context: &ChatInteractionContextDto) {
    if interaction_context.consecutive_reactions > 0 {
        context.insert("last_reply_reacted".into(), true.into());
    }
    let recent_reactions = interaction_context
        .recent_reactions
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter(|r| !r.emoji.trim().is_empty())
        .map(|r| {
            serde_json::json!({
                "by": if r.from_user { "对方" } else { "你" },
                "emoji": r.emoji.trim(),
                "to": if r.from_user { "你" } else { "对方" },
                "excerpt": r.excerpt,
            })
        })
        .collect::<Vec<_>>();
    if !recent_reactions.is_empty() {
        context.insert("recent_reactions".into(), recent_reactions.into());
    }
}

// Intervene only on a run of the same conversational move. A repeated
// salutation or pet name alone is not evidence of a canned response.
pub(super) fn repeated_habit(turns: &[ChatTurnInput]) -> Option<&'static str> {
    let mut replies = turns
        .rsplit(|t| t.role == "user")
        .filter(|exchange| !exchange.is_empty());
    let exchanges = [replies.next()?, replies.next()?, replies.next()?];
    let first = exchanges.map(|e| e[0].content.trim());
    let last = exchanges.map(|e| e.last().unwrap().content.trim());
    if first.iter().chain(&last).any(|s| s.is_empty()) {
        return None;
    }
    if last.iter().all(|s| s.ends_with(['？', '?'])) {
        return Some("最近几次都用问句收尾，这次看话头就好。");
    }
    for (patterns, hint) in [
        (
            &["我懂你", "我理解", "我能理解", "听起来你", "能感受到你"][..],
            "最近几次都先表态理解，可以从具体的事聊起。",
        ),
        (
            &["你可以试试", "建议你", "不妨试试", "你不妨", "要不你试试"][..],
            "最近几次都先给了建议，看看对方这次想聊什么。",
        ),
    ] {
        if first
            .iter()
            .all(|s| patterns.iter().any(|prefix| s.starts_with(prefix)))
        {
            return Some(hint);
        }
    }
    let opening: String = first[0].chars().take(6).collect();
    if opening.chars().count() == 6
        && !opening.contains(['，', ',', '！', '!', '～', '~', '\n'])
        && first.iter().all(|s| s.starts_with(&opening))
    {
        return Some("最近开头相似，可以换个说法。");
    }
    fn ending(s: &str) -> &str {
        s.trim_end_matches(['。', '.', '！', '!'])
            .rsplit(['。', '！', '!', '\n'])
            .next()
            .unwrap_or_default()
            .trim()
    }
    let tail = ending(last[0]);
    (tail.chars().count() >= 6 && last[1..].iter().all(|s| ending(s) == tail))
        .then_some("最近收尾相似，不必每次都补同一句。")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_standalone_goodbye_closes_the_turn() {
        let user = |text: &str| {
            serde_json::from_value(serde_json::json!({"role":"user","content":text})).unwrap()
        };
        assert!(is_closing(&[user("晚安啦～")]));
        assert!(!is_closing(&[user("明早几点见？"), user("晚安")]));
        assert!(!is_closing(&[user("明天见？\n晚安")]));
        assert!(!is_closing(&[serde_json::from_value(
            serde_json::json!({"role":"user","content":"晚安","images":[{"mime_type":"image/png"}]})
        )
        .unwrap()]));
    }

    #[test]
    fn detects_repeated_advice_across_multi_bubble_exchanges() {
        let turns = ["一", "二", "三"].into_iter().flat_map(|tail| {
            [("user", "嗯"), ("assistant", "你可以试试换个时间"), ("assistant", tail)]
                .map(|(role, content)| serde_json::from_value(serde_json::json!({ "role":role, "content":content })).unwrap())
        }).collect::<Vec<_>>();
        assert!(repeated_habit(&turns).unwrap().contains("建议"));
    }

    #[test]
    fn conversation_habits_are_not_pet_names() {
        let bubbles = ["在哪？", "到了？", "吃了没？"].map(|content| {
            serde_json::from_value(serde_json::json!({"role":"assistant","content":content}))
                .unwrap()
        });
        assert!(repeated_habit(&bubbles).is_none());
        let hint = |lines: [&str; 3]| {
            let turns = lines
                .into_iter()
                .flat_map(|content| {
                    [
                        serde_json::from_value(serde_json::json!({"role":"user","content":"嗯"}))
                            .unwrap(),
                        serde_json::from_value(
                            serde_json::json!({"role":"assistant","content":content}),
                        )
                        .unwrap(),
                    ]
                })
                .collect::<Vec<_>>();
            repeated_habit(&turns)
        };
        assert!(hint(["我懂你啊", "我能理解你的心情", "听起来你很累"]).is_some());
        assert!(hint(["你可以试试散步", "建议你休息", "不妨试试睡一觉"]).is_some());
        assert!(hint(["小朋友，饿了没", "小朋友，晚安", "小朋友，回来啦"]).is_none());
        assert!(hint([
            "嗯。我会一直在这里。",
            "好！我会一直在这里",
            "知道啦。我会一直在这里！"
        ])
        .is_some());
        assert!(hint(["好的。晚安", "明天聊。晚安", "去睡了。晚安"]).is_none());
        assert!(hint(["你说呢？", "吃了没？", "嗯。"]).is_none());
    }
}
