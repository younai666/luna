use super::*;
use crate::frb_generated::StreamSink;
use std::cell::Cell;

// Scoped to one request: private and group requests never publish to a call.
tokio::task_local! { static SPEECH: (StreamSink<String>, Cell<usize>); }

pub(super) fn streaming() -> bool {
    SPEECH.try_with(|_| ()).is_ok()
}

pub(super) const PAUSES: [char; 8] = ['。', '？', '！', '…', '；', '!', '?', '\n'];
fn boundary(text: &str) -> usize {
    // Hold structured output for the normal directive parser. Never read hidden thinking.
    text.split(['<', '[', '【', '［', '{', '`'])
        .next()
        .unwrap_or_default()
        .rfind(PAUSES)
        .map_or(0, |i| i + text[i..].chars().next().unwrap().len_utf8())
}

pub(super) fn on_progress(raw: &str) {
    let _ = SPEECH.try_with(|(sink, sent)| {
        let start = sent.get();
        let end = start + boundary(&raw[start..]);
        if end > start {
            let phrase = &raw[start..end];
            if !phrase.trim().is_empty() {
                let _ = sink.add(phrase.to_owned());
            }
            sent.set(end);
        }
    });
}

fn call_gap(messages: &[ChatTurnInput], connected_at: Option<MessageTime>) -> Option<crate::chat_time::MessageGap> {
    // At connection the clock is the endpoint, not an invented user message.
    let mut times = messages.iter().rev().filter_map(|turn| {
        if turn
            .bubbles
            .as_deref()
            .is_some_and(|items| !items.is_empty() && items.iter().all(|b| b.kind == ChatBubbleKind::SyntheticTrigger))
        {
            return None;
        }
        Some(message_flow::last_bubble_time(turn))
    });
    let current = connected_at.or_else(|| times.next().flatten());
    crate::chat_time::MessageGap::between(times.next().flatten(), current)
}

async fn context(
    card_id: &str,
    conversation_id: Option<String>,
    messages: &[ChatTurnInput],
    retained_start: u32,
    local_time: &str,
    request_id: Option<u32>,
    opening: bool,
) -> Result<(String, Option<String>), String> {
    let (card, _) = character_reply_context(Some(card_id)).ok_or("角色已删除")?;
    let call_protocols = format!(
        "<call_protocols>\n\
         像在电话里和熟人聊天一样自然回应，说完就停，不念渠道、时间或内部标签，不写动作描写、表情或指令。照片仅按实际可见内容聊。\n\
         {}\n\
         </call_protocols>",
        directives::RUNTIME_CONTEXT_GUIDANCE
    );
    let system = crate::api::provider_config::compose_role_system_prompt_with(
        &card,
        crate::api::provider_config::RolePromptOptions {
            include_user_identity: true,
            include_private_relationship: true,
        },
        &call_protocols,
    );
    let time = parse_message_time(Some(local_time)).ok_or("时间无效")?;
    let gap = call_gap(messages, opening.then_some(time));
    let canonical = message_flow::normalize_dm_turns(messages);
    let last_owned = message_flow::last_human_user_text(&canonical);
    let last = last_owned.as_deref().unwrap_or("");
    let query = RecallQuery::new(
        asks_about_chat(last),
        message_flow::recent_user_messages(&canonical, RECENT_QUERY_MESSAGES).into_iter(),
    )
    .with_current_text(last, Some(*time.offset()), time.timestamp_millis());
    let card = card_id.to_owned();
    let day = time.date_naive().to_string();
    let deadline = Instant::now() + MEMORY_READ_BUDGET;
    let task = tokio::task::spawn_blocking(move || {
        let (mut memory, timeline) = Store::current_with_deadline(Some(deadline))
            .map_err(|_| "无法读取通话记忆")?
            .recall_with_snapshot(
                &card,
                conversation_id.as_deref(),
                retained_start,
                &day,
                &query,
                request_id,
                Some(deadline),
                |tx| {
                    crate::living_timeline::call_timeline_note(
                        tx,
                        &card,
                        time.timestamp_millis(),
                        time.offset().local_minus_utc() / 60,
                        opening,
                    )
                },
            )
            .map_err(|_| "无法读取通话记忆或作息")?;
        memory.compact();
        let mut fields = runtime_context(&memory, &[], false, None, gap.as_ref());
        super::turn_context::set_section_field(&mut fields, "status", "live_timeline", timeline.into());
        Ok::<_, &str>(encode_context(fields))
    });
    let tail = tokio::time::timeout_at(deadline.into(), task)
        .await
        .map_err(|_| "通话上下文读取超时")?
        .map_err(|_| "通话记忆读取中断")??;
    Ok((system, tail))
}

pub async fn realtime_call_context(
    card_id: String,
    conversation_id: Option<String>,
    messages: Vec<ChatTurnInput>,
    retained_start: u32,
    local_time: String,
) -> Result<String, String> {
    let messages: Vec<_> = messages.into_iter().map(sanitize_chat_turn).collect();
    let (mut system, mut tail) = context(
        &card_id,
        conversation_id,
        &messages,
        retained_start,
        &local_time,
        None,
        true,
    )
    .await?;
    let mut history = Vec::new();
    if !messages.is_empty() {
        for t in window::prepare(&messages, retained_start, 16000, &system, &mut tail)
            .map_err(|(_, message)| message)?
        {
            history.push(serde_json::json!({"role":t.role,"content":message_flow::turn_plain_text(t)}));
        }
    }
    system.push_str(&format!(
        "\n当前时间：{local_time}\nLUNA_CONTEXT（通话前的资料，仅供参考）：{}\n历史对话：{}",
        tail.unwrap_or_default(),
        serde_json::Value::Array(history)
    ));
    system.push_str("\n如果接通时对方还没开口，你可以先简短出声。历史对话不是对方刚说的话。");
    Ok(system)
}

// A transient event for text APIs that require a final user turn. It never
// enters recall, the transcript or long-term memory as something the user said.
fn connected_event() -> ChatTurnInput {
    message_flow::synthetic_trigger_turn("[通话事件：刚刚接通，对方还没开口。]")
}

/// A call shares identity and recall, not the message delivery protocol. The
/// client commits only utterances actually played, never speculative speech.
pub async fn voice_call_reply(
    sink: StreamSink<String>,
    card_id: String,
    conversation_id: Option<String>,
    messages: Vec<ChatTurnInput>,
    retained_start: u32,
    local_time: String,
    request_id: Option<u32>,
    opening: bool,
) {
    let respond = async {
        let (config, key) = text_request_config(Some(&card_id), None).ok_or("未配置文本模型")?;
        let ep = normalize_and_validate_endpoint(config.protocol, config.base_url);
        if !ep.is_valid {
            return Err(ep.error_message);
        }
        if !within_image_budget(&messages) {
            return Err("通话照片过大".into());
        }
        let image_count = messages.iter().map(message_flow::turn_image_count).sum::<usize>();
        let mut messages: Vec<_> = messages.into_iter().map(sanitize_chat_turn).collect();
        if messages.iter().map(message_flow::turn_image_count).sum::<usize>() != image_count {
            return Err("通话照片无效".into());
        }
        let (system, mut tail) = context(
            &card_id,
            conversation_id,
            &messages,
            retained_start,
            &local_time,
            request_id,
            opening,
        )
        .await?;
        if opening {
            messages.push(connected_event());
        }
        let turns = window::prepare(
            &messages,
            retained_start,
            config.context_length as usize,
            &system,
            &mut tail,
        )
        .map_err(|(_, message)| message)?;
        if turns.iter().map(message_flow::turn_image_count).sum::<usize>() != image_count {
            return Err("当前上下文无法容纳通话照片".into());
        }
        let cache = protocol::stable_cache_key(&format!("call:{card_id}"));
        let chat = ChatModel {
            protocol: config.protocol,
            endpoint: &ep.chat_endpoint,
            model: &config.primary_model,
            secret: &key,
            effort: ReasoningEffort::Off,
            local_time: Some(&local_time),
            reply_targets: None,
            prompt_cache_key: Some(&cache),
        };
        let (_, reply, _) = chat
            .complete_with_usage(&system, turns, tail.as_deref())
            .await
            .map_err(|(status, _)| format!("通话服务异常（{status}）"))?;
        SPEECH.with(|(sink, sent)| {
            let remaining = reply.get(sent.get()..).ok_or("语音回复中断")?;
            let text = parse_model_reply(&crate::api::voice::choice(remaining, false).1)
                .visible
                .text;
            if !text.trim().is_empty() {
                sink.add(text).map_err(|_| "通话已结束")?;
            } else if sent.get() == 0 {
                return Err("没有可播放的回复".into());
            }
            Ok(())
        })
    };
    // The generated bridge starts the producer unawaited: errors belong to the stream.
    let result: Option<Result<(), String>> = request_tasks::run(
        request_id,
        SPEECH.scope((sink.clone(), Cell::new(0)), respond),
    )
    .await;
    if let Some(Err(message)) = result {
        let _ = sink.add_error(message);
    }
}

#[cfg(test)]
mod tests {
    use super::{boundary, connected_event, window};

    #[test]
    fn opening_uses_connection_time_then_only_actual_utterances() {
        let turn = |stamp: &str| serde_json::from_value(serde_json::json!({
            "role":"user","content":"Hi","message_times":[{"after_bytes":2,"sent_at":stamp}]
        })).unwrap();
        let history = [turn("2026-12-11T03:09:00+09:00"), turn("2026-12-11T03:09:35+09:00")];
        let now = super::parse_message_time(Some("2026-12-11T03:10:00+09:00"));
        assert_eq!(super::call_gap(&history, now).unwrap().elapsed.num_seconds(), 25);
        assert_eq!(super::call_gap(&history, None).unwrap().elapsed.num_seconds(), 35);
        assert!(super::call_gap(&[connected_event()], now).is_none());
    }

    #[test]
    fn opening_works_without_prior_dialogue() {
        let events = [connected_event()];
        let window = window::prepare(&events, 0, 4096, "角色设定", &mut None).unwrap();
        assert_eq!(window.len(), 1);
        assert_eq!(window[0].role, "user");
        assert_eq!(boundary(&window[0].content), 0);
    }

    #[test]
    fn speaks_complete_phrases_only_and_holds_directives() {
        for (raw, expected) in [
            ("先等等。还有", "先等等。"),
            ("<think>保密。", ""),
            ("今天[[VOICE]]好。", ""),
            ("【语音】等我。", ""),
            ("先等一下！\n［语音条］好了。", "先等一下！\n"),
            ("第一句！第二句？第三", "第一句！第二句？"),
        ] {
            assert_eq!(&raw[..boundary(raw)], expected);
        }
    }
}
