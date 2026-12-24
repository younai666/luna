//! Build the private, per-turn tail once. Cached persona and history never change here.
use super::{
    ai_reply_quote, directives, ChatInteractionContextDto, ChatTurnInput, DialogueContext,
};
pub(super) type ContextFields = serde_json::Map<String, serde_json::Value>;

pub(super) fn set_section_field(
    context: &mut ContextFields,
    section: &str,
    key: &str,
    value: serde_json::Value,
) {
    let entry = context
        .entry(section.to_owned())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    if !entry.is_object() {
        *entry = serde_json::Value::Object(serde_json::Map::new());
    }
    entry
        .as_object_mut()
        .expect("section is object")
        .insert(key.to_owned(), value);
}

pub(super) fn remove_recall_option(context: &mut ContextFields) {
    context.remove("recall_window");
    context.remove("recall_option");
    if let Some(turn) = context.get_mut("turn").and_then(|v| v.as_object_mut()) {
        turn.remove("recall_window");
        turn.remove("recall_option");
        if turn.is_empty() {
            context.remove("turn");
        }
    }
}

pub(super) fn runtime_context(
    memory: &DialogueContext,
    quotes: &[ai_reply_quote::CatalogEntry],
    recall: bool,
    search: Option<&str>,
    time_gap: Option<&crate::chat_time::MessageGap>,
) -> ContextFields {
    let mut context = serde_json::Map::new();
    let mut mem_section = serde_json::Map::new();
    if let Some(dialogue_quotes) = &memory.dialogue_quotes {
        mem_section.insert("dialogue_quotes".into(), serde_json::json!(dialogue_quotes));
    }
    if !memory.background_is_empty() {
        mem_section.insert("background".into(), serde_json::json!(memory));
    }
    if !memory.learned_expressions.is_empty() {
        mem_section.insert(
            "learned_expressions".into(),
            serde_json::json!(memory.learned_expressions),
        );
    }
    if !mem_section.is_empty() {
        context.insert("memory".into(), serde_json::Value::Object(mem_section));
    }
    if let Some(time_gap) = time_gap {
        set_section_field(
            &mut context,
            "status",
            "time_gap",
            directives::time_gap_note(time_gap),
        );
    }
    if !quotes.is_empty() {
        set_section_field(&mut context, "turn", "quote_targets", serde_json::json!(quotes));
    }
    if recall {
        set_section_field(
            &mut context,
            "turn",
            "recall_option",
            super::recall::DYNAMIC_PROMPT.into(),
        );
    }
    if let Some(search) = search {
        set_section_field(&mut context, "turn", "search_results", search.into());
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
        "系统续发信号（非用户新发消息）：这是最后一条，说完刚才未完的话即止。"
    } else if state.sustain {
        "系统续发信号（非用户新发消息）：接着上一句继续；若仍有下文附 [[FOLLOWUP:sustain]]。"
    } else {
        "系统续发信号（非用户新发消息）：顺着上句补充；说完即止。"
    }
    .into();
    set_section_field(&mut context, "turn", "short_followup", status);
    context
}

#[cfg(test)]
pub(super) fn short_followup_tail(state: super::ShortFollowupDto, context: ContextFields) -> String {
    encode_context(short_followup_tail_fields(state, context))
        .expect("short_followup is always present")
}

#[cfg(test)]
pub(super) fn set_current_turn_boundary(
    context: &mut ContextFields,
    boundary: &super::message_flow::CurrentTurnBoundary,
) {
    if let Ok(value) = serde_json::to_value(boundary) {
        set_section_field(context, "turn", "current_turn", value);
    }
}

pub(super) fn is_closing(turns: &[ChatTurnInput]) -> bool {
    let canonical = super::message_flow::normalize_turns(turns);
    let Some((last, earlier)) = canonical.split_last() else {
        return false;
    };
    if last.wire_role != "user"
        || earlier.last().is_some_and(|turn| turn.wire_role == "user")
        || last.has_wire_images()
    {
        return false;
    }
    let authored: Vec<_> = last
        .bubbles
        .iter()
        .filter(|bubble| !bubble.is_empty_for_wire(last.wire_role))
        .collect();
    let [bubble] = authored.as_slice() else {
        return false;
    };
    bubble.source.is_human_authored()
        && bubble.kind == super::message_flow::BubbleKind::Normal
        && bubble.images.is_empty()
        && bubble.sticker_caption.is_none()
        && !bubble.has_snapshot
        && !bubble.has_unencoded_photo
        && bubble.reply_quote.is_none()
        && crate::api::group_chat::is_farewell(&bubble.pure_text)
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
        set_section_field(context, "turn", "last_reply_reacted", true.into());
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
        set_section_field(context, "turn", "recent_reactions", recent_reactions.into());
    }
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
        let structured = |bubbles: Vec<super::super::ChatBubbleInput>| ChatTurnInput {
            role: "user".into(),
            content: String::new(),
            images: Vec::new(),
            reply_quotes: None,
            reply_targets: None,
            message_times: None,
            bubbles: Some(bubbles),
        };
        assert!(is_closing(&[structured(vec![super::super::ChatBubbleInput {
            text: "晚安啦～".into(),
            ..Default::default()
        }])]));
        assert!(!is_closing(&[structured(vec![
            super::super::ChatBubbleInput {
                text: "明早几点见？".into(),
                ..Default::default()
            },
            super::super::ChatBubbleInput {
                text: "晚安".into(),
                ..Default::default()
            },
        ])]));
        assert!(!is_closing(&[structured(vec![super::super::ChatBubbleInput {
            text: "晚安".into(),
            kind: super::super::ChatBubbleKind::SyntheticTrigger,
            ..Default::default()
        }])]));
        assert!(!is_closing(&[structured(vec![super::super::ChatBubbleInput {
            text: "晚安".into(),
            reply_quote: Some(super::super::ReplyQuoteInput {
                source: super::super::ReplyQuoteSource::Assistant,
                after_bytes: 0,
                text: "好的".into(),
                image_count: 0,
                target_message_id: Some("a1".into()),
                speaker_name: None,
            }),
            ..Default::default()
        }])]));
        let mut fields = ContextFields::new();
        set_current_turn_boundary(
            &mut fields,
            &super::super::message_flow::CurrentTurnBoundary {
                earlier_count: 2,
                new_messages: vec!["晚上吃啥".into()],
            },
        );
        assert_eq!(
            fields["turn"]["current_turn"],
            serde_json::json!({"earlier_count": 2, "new_messages": ["晚上吃啥"]})
        );
    }
}
