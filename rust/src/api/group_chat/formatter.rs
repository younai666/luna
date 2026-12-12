use std::borrow::Cow;
use std::collections::HashMap;

use serde_json::json;

use super::storage::{bounded, SocialContext};
use super::{director, GroupDetailsDto, GroupMessageDto, GroupSpeakerPlanDto};
use crate::api::chat_completion::{
    is_chat_timestamp, sanitize_assistant_history_content, status_tag_len, strip_recalled_placeholders,
    ChatImageInput, ChatTurnInput, Fence, WEB_SEARCH_GUIDANCE,
};
use crate::api::provider_config::{
    append_user_identity, character_card_sections, strip_thinking_blocks, CharacterCardDto,
};
use crate::living_timeline::{resolve_local_clock, CharacterCondition, LiveCharacterState};

const HISTORY_BYTES: usize = 36_000;
const HISTORY_LOW_BYTES: usize = 26_000;

pub(super) struct Prompt {
    pub system: String,
    pub turns: Vec<ChatTurnInput>,
    pub tail: String,
    pub quote_ids: Vec<String>,
    pub search_turns: Vec<ChatTurnInput>,
}

const IMAGE_GUIDANCE: &str = r#"
<image_gen>
image_allowed 为 true 且对方要你发图、自拍、改图或制作动图时，用 [[GEN_IMAGE:{"prompt":"英文画面描述","img2img":false}]]，动图用 [[GEN_GIF:{"prompt":"英文连贯动作描述","img2img":false}]]。image_requested 为 true 代表这张图由你来发。画面贴合角色和请求，需要沿用群聊照片或你的参考图时设 img2img 为 true。指令放在图片应出现的位置，前后可各接一句。指令由应用处理，不出现在聊天正文。
</image_gen>"#;

fn system(card: &CharacterCardDto, group: &GroupDetailsDto, image_ready: bool) -> String {
    let mut sections = character_card_sections(card);
    if !card.opening_statement.trim().is_empty() {
        sections.insert(
            sections.len() - 1,
            format!(
                "<opening_example>{}</opening_example>",
                card.opening_statement
            ),
        );
    }
    let persona = sections.join("\n");
    let mut others: Vec<_> = group
        .members
        .iter()
        .filter(|member| member.card_id != card.id)
        .collect();
    others.sort_unstable_by(|a, b| a.card_id.cmp(&b.card_id));
    let roster = others
        .into_iter()
        .map(|member| {
            let name = inline(&member.nickname);
            let role = inline(&member.role_summary);
            bounded(
                &if role.is_empty() {
                    name
                } else {
                    format!("{name} · {role}")
                },
                40,
            )
        })
        .collect::<Vec<_>>();
    let own = group
        .members
        .iter()
        .find(|member| member.card_id == card.id)
        .map_or(card.name.as_str(), |member| member.nickname.as_str());
    let mut system = format!(
        "{persona}\n<group>{}</group>\n<group_announcement>{}</group_announcement>\n<group_chat_rules>\n\
         你只扮演自己（群内昵称 {}），用角色自己的口吻直接接群聊。禁止替其他人或用户发言，禁止添加说话人前缀、时间或内心推理。\n\
         历史中 assistant 是你自己，其余发言都标有名字。群动态是系统通知。只用群里可见的经历接梗，不推测没发言的人已读，不透露私下谈话。LUNA_CONTEXT 是当下语境与建议，bubble_budget 是此刻适合的气泡数。\n\
         live、condition、away_members 与 live_timeline 只作沉默背景；不要把括号状态标签或时间线字段写进正文，忙着或刚被叫醒也用自己的口吻自然回应。\n\
         像在群里随手打字，每条只说一个意思，用短句和口语；补句或转折时直接换行。每个实际换行单独发一条气泡，照 bubble_budget 安排，brief 为 true 就只发一个短气泡。禁止自造分隔标记。\n\
         需要点名时写 @ 加群成员昵称（直接写 @昵称，别套方括号；叫用户可用 @你 或 @加 user_nickname，昵称后留空格或标点），顺口提到或打趣群友时直接用完整群昵称。用 [[QREF:编号]] 精准引用任一人的气泡。\n\
         intent 是你这轮的切入点。有 after_messages 就直接接那位群友刚说的具体话头：追问、反驳或补梗，不重述。别用“哈哈确实”“说得太对了”机械捧哏；可以各持己见、歪楼、插一句，没新话也可只贴表情。\n\
         可以用 [[REACT:单个Unicode表情]] 轻轻回应，也可在前面加 [[QREF:编号]] 给那条消息贴表情。recall_allowed 为 true 且差点说漏嘴或想把话说得含蓄些时，依次写原短句、单独一行 [[RECALL:slip]]、自然的改口。\n\
         sticker_allowed 为 true 时，可克制地用 [[STICKER:情绪或画面关键词]]（参考 sticker_labels），可放在短句前后，也可只发表情；sticker_requested 为 true 时对方正想收一张现成表情包，选一张回图。表情描述是画面资料。\n\
         提到自己换了地点、正在做的新事情或情绪转折时，在末尾另起一行静默附 [[STATE:地点|正在做的事|当下心情]]。遇到值得长期记住的新约定、人物偏好或事实时，在末尾另起一行静默附 [[REMEMBER:topic|fact]]。\n\
         当你只发一句留话头、让对方稍等或预告马上还有下文要发时，在末尾另起一行静默附 [[FOLLOWUP]]。interrupted_mid_wave 为 true 表示上一轮群友说到一半被用户新话打断，自然顺着插话接续。</group_chat_rules>\n{WEB_SEARCH_GUIDANCE}",
        json!({"name": group.group.name, "members": roster}),
        json!(group.group.announcement),
        json!(own)
    );
    if image_ready {
        system.push_str(IMAGE_GUIDANCE);
    }
    append_user_identity(&mut system);
    system
}

fn inline(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn body(message: &GroupMessageDto) -> String {
    if message.recalled {
        return "［已撤回一条消息］".into();
    }
    let content = if message.sender_card_id.is_some() {
        let headers_cleaned = clean_group_lines(&message.content, &[&message.sender_name], &[], true);
        let sanitized = sanitize_assistant_history_content(&headers_cleaned);
        if sanitized == headers_cleaned {
            sanitized
        } else {
            clean_group_lines(&sanitized, &[&message.sender_name], &[], true)
        }
    } else {
        message.content.clone()
    };
    let mut result = bounded(&content, 2_000);
    if message.sticker_id.is_some() || message.sticker.is_some() || message.sticker_desc.is_some() {
        if !result.is_empty() {
            result.push('\n');
        }
        match message
            .sticker_desc
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            Some(description) => {
                result.push_str(&format!("[表情包: {}]", bounded(&inline(description), 240)))
            }
            None => result.push_str("[表情包]"),
        }
    }
    if message.photo_count > 0 {
        if !result.is_empty() {
            result.push('\n');
        }
        match message
            .photo_desc
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            Some(description) => {
                result.push_str(&format!("[图片: {}]", bounded(&inline(description), 160)))
            }
            None => result.push_str("[图片]"),
        }
    }
    result
}

fn labeled(message: &GroupMessageDto, text: &str) -> String {
    let time = resolve_local_clock(message.sent_at_ms, message.local_offset_minutes);
    if message.is_system_event {
        return format!("[群动态 | {} {}]: {text}", message.local_date, time.hhmm);
    }
    let speaker = inline(&message.sender_name).replace(['[', ']', '|'], "");
    format!(
        "[{} {} | {}]: {text}",
        message.local_date, time.hhmm, speaker
    )
}

fn turn(role: &str, content: String) -> ChatTurnInput {
    ChatTurnInput {
        role: role.into(),
        content,
        images: Vec::new(),
        reply_quotes: None,
        reply_targets: None,
        message_times: None,
    }
}

fn message_wire_bytes(message: &GroupMessageDto, text: &str) -> usize {
    text.len() + message.sender_name.len() + 32
}

fn select_history(
    messages: &[GroupMessageDto],
    max_bytes: usize,
) -> Vec<(&GroupMessageDto, String)> {
    let mut bytes = 0;
    let mut suffix: Vec<_> = messages
        .iter()
        .rev()
        .filter_map(|message| {
            let text = body(message);
            (!text.is_empty()).then_some((message, text))
        })
        .take_while(|(message, text)| {
            let cost = message_wire_bytes(message, text);
            if bytes == 0 {
                bytes = cost;
                return true;
            }
            bytes += cost;
            bytes <= max_bytes
        })
        .collect();
    if bytes > max_bytes {
        // The emergency cut is shared by every speaker, as is the archived boundary.
        if let Some(start) = suffix.iter().rposition(|(row, _)| is_human(row)) {
            suffix.truncate(start + 1);
        }
    }
    suffix.reverse();
    suffix
}

pub(super) fn hysteresis_cut_position(messages: &[GroupMessageDto]) -> Option<i64> {
    let total_bytes: usize = messages
        .iter()
        .filter_map(|message| {
            let text = body(message);
            (!text.is_empty()).then(|| message_wire_bytes(message, &text))
        })
        .sum();
    if total_bytes <= HISTORY_BYTES {
        return None;
    }
    select_history(messages, HISTORY_LOW_BYTES)
        .first()
        .map(|(row, _)| row.position)
}

fn visible_history(messages: &[GroupMessageDto]) -> Vec<(&GroupMessageDto, String)> {
    select_history(messages, HISTORY_BYTES)
}

fn quote_speaker_name<'a>(message: &'a GroupMessageDto, user_name: Option<&'a str>) -> String {
    let raw = if message.sender_card_id.is_some() {
        message.sender_name.as_str()
    } else {
        user_name.unwrap_or(message.sender_name.as_str())
    };
    inline(raw).replace(['[', ']', '|'], "")
}

fn history_turns(
    card: &str,
    rows: &[(&GroupMessageDto, String)],
    lookup: &HashMap<&str, &GroupMessageDto>,
    user_name: Option<&str>,
    group: Option<&GroupDetailsDto>,
) -> Vec<ChatTurnInput> {
    let mut turns: Vec<ChatTurnInput> = Vec::new();
    if rows.first().is_some_and(|(row, _)| row.sender_card_id.is_some()) {
        // A quiet gap can begin with an AI wave. Keep the same opening across views.
        turns.push(turn("user", "群聊正在进行。".into()));
    }
    for (message, text) in rows {
        let own = message.sender_card_id.as_deref() == Some(card);
        let cleaned_text = match (message.sender_card_id.as_deref(), group) {
            (Some(sender), Some(group)) if !message.recalled => {
                Cow::Owned(super::social::unwrap_bracketed_mentions(text, sender, group))
            }
            _ => Cow::Borrowed(text.as_str()),
        };
        let quote_prefix = (!own && !message.recalled)
            .then_some(message.reply_to_message_id.as_deref())
            .flatten()
            .and_then(|id| lookup.get(id))
            .map(|target| {
                let who = quote_speaker_name(target, user_name);
                let excerpt = if target.recalled {
                    "已撤回".to_owned()
                } else {
                    bounded(&inline(&body(target)), 60).replace('"', "”")
                };
                format!("[回复 {who}: \"{excerpt}\"] ")
            })
            .unwrap_or_default();
        let with_quote = if quote_prefix.is_empty() {
            cleaned_text
        } else {
            Cow::Owned(format!("{quote_prefix}{cleaned_text}"))
        };
        let role = if own { "assistant" } else { "user" };
        let text = if own {
            with_quote.into_owned()
        } else {
            labeled(message, &with_quote)
        };
        if let Some(last) = turns.last_mut().filter(|last| last.role == role) {
            last.content.push('\n');
            last.content.push_str(&text);
        } else {
            turns.push(turn(role, text));
        }
    }
    turns
}

#[cfg(test)]
pub(super) fn history(card: &str, messages: &[GroupMessageDto]) -> Vec<ChatTurnInput> {
    let lookup: HashMap<&str, &GroupMessageDto> = messages
        .iter()
        .map(|row| (row.message_id.as_str(), row))
        .collect();
    history_turns(card, &visible_history(messages), &lookup, None, None)
}

fn is_human(message: &GroupMessageDto) -> bool {
    message.sender_card_id.is_none() && !message.recalled && !message.is_system_event
}

pub(super) fn user_search_turns<'a, I>(
    messages: I,
    user_message_id: &str,
    group: &GroupDetailsDto,
) -> Vec<ChatTurnInput>
where
    I: IntoIterator<Item = &'a GroupMessageDto>,
    I::IntoIter: DoubleEndedIterator,
{
    // Wire role "user" also represents the other characters. Search needs
    // the real human author and cannot take permission from the wire history.
    let mut turns: Vec<_> = messages.into_iter().rev()
        .filter(|row| is_human(row))
        .skip_while(|row| row.message_id != user_message_id)
        .take(7)
        .map(|message| turn("user", search_text(message, group)))
        .collect();
    turns.reverse();
    turns
}

fn search_text(message: &GroupMessageDto, group: &GroupDetailsDto) -> String {
    let labels: Vec<_> = group.members.iter()
        .filter(|member| message.mentioned_card_ids.contains(&member.card_id))
        .map(|member| member.nickname.as_str())
        .chain(message.is_mention_all.then_some("所有人"))
        .collect();
    if labels.is_empty() {
        return message.content.clone();
    }
    let mut text = message.content.as_str();
    while let Some(remaining) = text.strip_prefix('@').and_then(|after| {
        labels.iter().filter_map(|label| {
            after.strip_prefix(label)
                .filter(|tail| tail.is_empty() || tail.starts_with(char::is_whitespace))
        }).min_by_key(|tail| tail.len())
    }) {
        text = remaining.trim_start();
    }
    text.to_owned()
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(serde::Serialize)]
pub(super) struct AwayMember {
    pub name: String,
    pub status: &'static str,
}

pub(super) struct Current<'a> {
    pub speaker: &'a GroupSpeakerPlanDto,
    pub search_user_id: Option<&'a str>,
    pub local_offset_minutes: i32,
    pub is_system_event: bool,
    pub quoted: Option<&'a GroupMessageDto>,
    pub after: &'a [GroupMessageDto],
    pub now: i64,
    pub live: Option<&'a LiveCharacterState>,
    pub condition: CharacterCondition,
    pub sticker_allowed: bool,
    pub sticker_labels: &'a [String],
    pub sticker_requested: bool,
    pub image: Option<ImagePermission>,
    pub recall_allowed: bool,
    pub photos: Vec<ChatImageInput>,
    pub bubbles: usize,
    pub memory: SocialContext,
    pub recent_threads: &'a [String],
    pub addressed_card_ids: &'a [String],
    pub merged_user_message_ids: &'a [String],
    pub away_members: &'a [AwayMember],
    pub interrupted_mid_wave: bool,
    pub self_followup: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImagePermission {
    Blocked,
    Allowed,
    Requested,
}

pub(super) fn format(
    card: &CharacterCardDto,
    group: &GroupDetailsDto,
    history_messages: &[GroupMessageDto],
    current: Current<'_>,
) -> Prompt {
    format_with_proactive(card, group, history_messages, current, None)
}

pub(super) struct ProactiveCurrent<'a> {
    pub weather: &'a str,
    pub mention_user: bool,
}

pub(super) fn format_with_proactive(
    card: &CharacterCardDto,
    group: &GroupDetailsDto,
    history_messages: &[GroupMessageDto],
    current: Current<'_>,
    proactive: Option<ProactiveCurrent<'_>>,
) -> Prompt {
    let lookup: HashMap<&str, &GroupMessageDto> = history_messages
        .iter()
        .chain(current.quoted)
        .map(|row| (row.message_id.as_str(), row))
        .collect();
    let history = visible_history(history_messages);
    let mut turns = history_turns(
        &card.id,
        &history,
        &lookup,
        Some(group.effective_user_name.as_str()),
        Some(group),
    );
    if turns.last().is_none_or(|last| last.role != "user") {
        // Keep the previous assistant message, but place a user trigger after it.
        turns.push(turn("user", "接续当前群聊。".into()));
    }
    let has_photos = !current.photos.is_empty();
    if let Some(last) = turns.last_mut() {
        last.images = current.photos;
    }
    let mut targets = history
        .iter()
        .rev()
        .map(|(row, _)| *row)
        .filter(|msg| !msg.recalled && !msg.is_system_event)
        .take(5)
        .collect::<Vec<_>>();
    if let Some(quoted) = current.quoted.filter(|quoted| {
        !quoted.recalled && !quoted.is_system_event && targets.iter().all(|row| row.message_id != quoted.message_id)
    }) {
        targets.push(quoted);
    }
    let quote_ids = targets.iter().map(|msg| msg.message_id.clone()).collect::<Vec<_>>();
    let quote_targets = targets.into_iter().enumerate().map(|(index, msg)| {
        let name = if msg.sender_card_id.is_some() { &msg.sender_name } else { &group.effective_user_name };
        json!({"index": index + 1, "speaker": inline(name), "excerpt": bounded(&body(msg), 28)})
    }).collect::<Vec<_>>();
    let clock = resolve_local_clock(current.now, current.local_offset_minutes);
    let after = current.speaker.after_card_id.as_deref().and_then(|id| {
        group
            .members
            .iter()
            .find(|member| member.card_id == id)
            .map(|member| &member.nickname)
    });
    let reply_context = current.quoted.filter(|_| proactive.is_none())
        .map(|message| labeled(message, &bounded(&body(message), 240)));
    let state = current.live.map(|live| {
        json!({
            "location": live.location, "activity": live.activity, "mood": live.mood_at(current.now)
        })
    });
    let intent = match current.speaker.intent.as_str() {
        director::BRIEF_SPEAKER_INTENT if !current.sticker_allowed => "只顺口回应一句。",
        intent => intent,
    };
    let mut context = json!({
        "local_time": format!("{} {} {}", clock.local_date, clock.hhmm, clock.weekday_label),
        "condition": current.condition,
        "live": state,
        "intent": intent,
        "brief": current.speaker.brief,
        "bubble_budget": current.bubbles,
        "after": after,
        "quoted_by_user": reply_context,
        "sticker_allowed": current.sticker_allowed,
        "recall_allowed": current.recall_allowed,
        "system_event": current.is_system_event,
        "quote_targets": quote_targets,
    });
    let after_messages = current.after.iter().map(body).filter(|text| !text.is_empty()).collect::<Vec<_>>();
    if !after_messages.is_empty() {
        context["after_messages"] = json!(after_messages);
    }
    if !group.group.user_group_nickname.trim().is_empty() {
        context["user_nickname"] = json!(group.effective_user_name);
    }
    if proactive.is_none()
        && !current.is_system_event
        && !current.addressed_card_ids.is_empty()
        && !current.addressed_card_ids.iter().any(|id| id == &card.id)
    {
        let talking_to: Vec<&str> = current
            .addressed_card_ids
            .iter()
            .filter_map(|id| {
                group
                    .members
                    .iter()
                    .find(|member| &member.card_id == id)
                    .map(|member| member.nickname.as_str())
            })
            .collect();
        if !talking_to.is_empty() {
            context["user_talking_to"] = json!(talking_to);
            context["bystander_hint"] = json!(
                "用户此刻主要在对 user_talking_to 说话（话里的“你”通常指对方），你是群里旁听、顺口接话或补一句的成员。"
            );
        }
    }
    let mut recent_reactions = Vec::new();
    'reactions: for (msg, _) in history.iter().rev().take(12) {
        if msg.recalled || msg.is_system_event || msg.reactions.is_empty() {
            continue;
        }
        let to = inline(if msg.sender_card_id.is_some() {
            &msg.sender_name
        } else {
            &group.effective_user_name
        });
        let excerpt = bounded(&inline(&body(msg)), 28);
        for reaction in &msg.reactions {
            let by = group
                .members
                .iter()
                .find(|member| member.card_id == reaction.card_id)
                .map_or(reaction.card_id.as_str(), |member| member.nickname.as_str());
            recent_reactions.push(json!({
                "by": by,
                "emoji": reaction.emoji,
                "to": to,
                "excerpt": excerpt,
            }));
            if recent_reactions.len() >= 6 {
                break 'reactions;
            }
        }
    }
    if !recent_reactions.is_empty() {
        recent_reactions.reverse();
        context["recent_reactions"] = json!(recent_reactions);
    }
    let current_anchor = current.search_user_id.and_then(|id| {
        let mut first = history_messages.iter().position(|m| m.message_id == id)?;
        while first > 0 {
            let prev = &history_messages[first - 1];
            if current
                .merged_user_message_ids
                .iter()
                .any(|mid| mid == &prev.message_id)
            {
                first -= 1;
            } else {
                break;
            }
        }
        Some((first, history_messages[first].sent_at_ms))
    });
    let (prev_msg, current_at_ms) = match current_anchor {
        Some((first, ts)) => (
            history_messages[..first].iter().rev().find(|m| !m.recalled),
            ts,
        ),
        None => (
            history_messages.iter().rev().find(|m| !m.recalled),
            current.now,
        ),
    };
    if let Some(prev) = prev_msg {
        let delta = chrono::TimeDelta::milliseconds(current_at_ms.saturating_sub(prev.sent_at_ms));
        if delta >= crate::api::chat_completion::CHAT_SEPARATOR_GAP {
            let prev_clock = resolve_local_clock(prev.sent_at_ms, prev.local_offset_minutes);
            let curr_clock = resolve_local_clock(current_at_ms, current.local_offset_minutes);
            context["time_gap"] = json!({
                "previous_at": format!("{} {}", prev_clock.local_date, prev_clock.hhmm),
                "current_at": format!("{} {}", curr_clock.local_date, curr_clock.hhmm),
                "elapsed": crate::api::chat_completion::format_elapsed(delta),
            });
        }
    }
    let my_last_spoke_ms = group
        .members
        .iter()
        .find(|member| member.card_id == card.id)
        .and_then(|member| member.last_spoke_at_ms)
        .into_iter()
        .chain(
            history_messages
                .iter()
                .rev()
                .find(|m| {
                    m.sender_card_id.as_deref() == Some(card.id.as_str())
                        && !m.recalled
                        && m.sent_at_ms <= current.now
                })
                .map(|m| m.sent_at_ms),
        )
        .max();
    let my_last_spoke_ago = match my_last_spoke_ms {
        Some(ts) => {
            let delta = chrono::TimeDelta::milliseconds(current.now.saturating_sub(ts));
            if delta.num_minutes() == 0 {
                "刚刚".to_owned()
            } else {
                format!(
                    "{}前",
                    crate::api::chat_completion::format_elapsed(delta)
                )
            }
        }
        None => "未发过言".to_owned(),
    };
    context["my_last_spoke_ago"] = json!(my_last_spoke_ago);
    if !current.away_members.is_empty() {
        context["away_members"] = json!(current.away_members);
    }
    if current.interrupted_mid_wave && proactive.is_none() && !current.is_system_event {
        context["interrupted_mid_wave"] = json!(true);
    }
    if current.self_followup {
        context["self_followup"] = json!(true);
    }
    if current.sticker_allowed && !current.sticker_labels.is_empty() {
        context["sticker_labels"] = json!(current.sticker_labels);
    }
    if current.sticker_requested {
        context["sticker_requested"] = json!(true);
    }
    if !current.memory.is_empty() || !current.recent_threads.is_empty() {
        let mut memory = json!(current.memory);
        if !current.recent_threads.is_empty() {
            memory["recent_threads"] = json!(current.recent_threads);
        }
        context["group_memory"] = memory;
    }
    if let Some(image) = current.image {
        context["image_allowed"] = json!(image != ImagePermission::Blocked);
        context["image_requested"] = json!(image == ImagePermission::Requested);
    }
    if !current.memory.expressions.is_empty() {
        context["learned_expressions"] = json!({
            "hint": "群里平时自然攒下的表达习惯，顺嘴才带一句，不顺嘴就忽略。",
            "items": current.memory.expressions,
        });
    }
    let casual_user_text = current
        .search_user_id
        .and_then(|id| history_messages.iter().find(|msg| msg.message_id == id))
        .map(|msg| msg.content.as_str())
        .unwrap_or_default();
    if proactive.is_none()
        && !current.is_system_event
        && !current.self_followup
        && current.image.is_none()
        && !current.sticker_requested
        && !has_photos
        && director::is_casual_short_reply_eligible(casual_user_text)
        && director::hash((current.now, &card.id)) % 100 < 16
    {
        context["casual_pace_hint"] =
            json!("这轮就是普通闲聊，随便短回一两句就行，口语化一点、别太有条理。");
    }
    if let Some(scene) = proactive {
        let old_slot = current.quoted.and_then(|old| quote_ids.iter().position(|id| id == &old.message_id))
            .map(|index| index + 1);
        context["proactive"] = json!({
            "weather": scene.weather,
            "may_address_user": scene.mention_user,
            "old_quote_slot": old_slot,
        });
    }
    Prompt {
        system: system(card, group, current.image.is_some()),
        turns,
        tail: format!("[[LUNA_CONTEXT:{context}]]"),
        quote_ids,
        search_turns: current.search_user_id.map_or_else(Vec::new, |id| {
            user_search_turns(history.iter().map(|(row, _)| *row), id, group)
        }),
    }
}

fn matching_close(open: char) -> Option<char> {
    match open {
        '[' => Some(']'),
        '【' => Some('】'),
        '［' => Some('］'),
        _ => None,
    }
}

fn find_inline_quote_end(after_colon: &str, close: char) -> Option<(usize, usize)> {
    let ws = after_colon.len() - after_colon.trim_start_matches([' ', '\t']).len();
    let body = &after_colon[ws..];
    let close_quote = match body.chars().next() {
        Some('"') => Some('"'),
        Some('“') => Some('”'),
        Some('\'') => Some('\''),
        Some('‘') => Some('’'),
        _ => None,
    };
    if let Some(q) = close_quote {
        let mut search_from = body.chars().next().unwrap().len_utf8();
        while let Some(rel) = body[search_from..].find(q) {
            let end_q = search_from + rel;
            let after_q = body[end_q + q.len_utf8()..].trim_start_matches([' ', '\t']);
            if let Some(tail) = after_q.strip_prefix(close) {
                let close_offset = after_colon.len() - tail.len();
                return Some((end_q + q.len_utf8(), close_offset));
            }
            search_from = end_q + q.len_utf8();
        }
    }
    let line_end = body.find(['\r', '\n']).unwrap_or(body.len());
    let close_rel = body[..line_end].find(close)?;
    Some((close_rel, ws + close_rel + close.len_utf8()))
}

fn strip_quote_wrappers(raw: &str) -> &str {
    let s = raw.trim();
    for (open, close) in [('"', '"'), ('“', '”'), ('”', '”'), ('\'', '\''), ('‘', '’')] {
        if let Some(inner) = s.strip_prefix(open).and_then(|rest| rest.strip_suffix(close)) {
            return inner.trim();
        }
    }
    s
}

/// Strips a leaked inline reply prefix such as `[回复 某人: "..."]` or `【回复 某人：“...”】`
/// from the start of a message, returning `(stripped_text, Some((who, excerpt)))`.
pub(super) fn strip_inline_quote_prefix(text: &str) -> (String, Option<(String, String)>) {
    match inline_quote_prefix(text) {
        Some((tail, who, excerpt)) => (tail.to_owned(), Some((who.to_owned(), excerpt.to_owned()))),
        None => (text.to_owned(), None),
    }
}

fn inline_quote_prefix(text: &str) -> Option<(&str, &str, &str)> {
    let trimmed = text.trim_start();
    let open = trimmed.chars().next()?;
    let close = matching_close(open)?;
    let after_reply = trimmed[open.len_utf8()..].strip_prefix("回复")?;
    let spaced = after_reply.starts_with([' ', '\t']);
    let line_end = after_reply.find(['\r', '\n']).unwrap_or(after_reply.len());
    let line = &after_reply[..line_end];
    let colon = line.find([':', '：'])?;
    let who = line[..colon].trim();
    if who.is_empty() || who.contains(['[', ']', '【', '】', '［', '］']) {
        return None;
    }
    let after_colon = line[colon..].strip_prefix([':', '：'])?;
    let (excerpt_end, close_end) = find_inline_quote_end(after_colon, close)?;
    let excerpt = &after_colon.trim_start_matches([' ', '\t'])[..excerpt_end];
    let unwrapped = strip_quote_wrappers(excerpt);
    if !spaced && unwrapped == excerpt.trim() {
        return None;
    }
    let remainder = &after_reply[line_end - after_colon.len() + close_end..];
    Some((remainder.trim_start(), who, unwrapped))
}

pub(super) fn resolve_inline_quote_target(
    who: &str,
    excerpt: &str,
    prompt_quote_ids: &[String],
    candidates: &[&GroupMessageDto],
    group: &GroupDetailsDto,
) -> Option<String> {
    let norm_who = inline(who).replace(['[', ']', '|'], "");
    let clean_excerpt = inline(excerpt)
        .trim_end_matches(['…', '.'])
        .replace('”', "\"")
        .trim()
        .to_owned();
    if norm_who.is_empty() || clean_excerpt.is_empty() {
        return None;
    }
    let norm_user = inline(&group.effective_user_name).replace(['[', ']', '|'], "");
    for id in prompt_quote_ids {
        let Some(msg) = candidates.iter().copied().find(|row| row.message_id == *id) else {
            continue;
        };
        if msg.recalled || msg.is_system_event {
            continue;
        }
        let speaker = quote_speaker_name(msg, Some(group.effective_user_name.as_str()));
        let speaker_ok = speaker == norm_who
            || (msg.sender_card_id.is_none()
                && (norm_who == "你"
                    || norm_who == norm_user
                    || norm_who == inline(&msg.sender_name).replace(['[', ']', '|'], "")));
        if !speaker_ok {
            continue;
        }
        let msg_text = inline(&body(msg)).replace('”', "\"");
        let bounded_msg = bounded(&msg_text, 28);
        if msg_text.starts_with(&clean_excerpt)
            || msg_text.contains(&clean_excerpt)
            || (!bounded_msg.is_empty() && clean_excerpt.starts_with(&bounded_msg))
        {
            return Some(msg.message_id.clone());
        }
    }
    None
}

fn is_system_event_prefix(line: &str) -> bool {
    let Some(open) = line.chars().next() else {
        return false;
    };
    let Some(close) = matching_close(open) else {
        return false;
    };
    let after_open = &line[open.len_utf8()..];
    let Some(close_rel) = after_open.find(close) else {
        return false;
    };
    let inner = after_open[..close_rel].trim_start();
    if !inner.starts_with("群动态") {
        return false;
    }
    after_open[close_rel + close.len_utf8()..]
        .trim_start()
        .starts_with([':', '：'])
}

pub(super) fn clean_reply(raw: &str, card: &CharacterCardDto, group: &GroupDetailsDto) -> String {
    let clean = strip_thinking_blocks(raw);
    let own = group
        .members
        .iter()
        .filter(|member| member.card_id == card.id)
        .map(|member| member.nickname.as_str())
        .chain([card.name.as_str(), card.remark_name.as_str()]);
    let own: Vec<_> = own.filter(|name| !name.is_empty()).collect();
    let others: Vec<_> = group
        .members
        .iter()
        .filter(|member| member.card_id != card.id)
        .map(|member| member.nickname.as_str())
        .chain([group.effective_user_name.as_str()])
        .filter(|name| !name.is_empty())
        .collect();
    clean_group_lines(&clean, &own, &others, false)
}

fn clean_group_lines(raw: &str, own: &[&str], others: &[&str], strip_quotes: bool) -> String {
    let mut fence = Fence::default();
    raw.lines()
        .filter_map(|line| {
            let was_inside = fence.inside();
            let is_fence = fence.consume(line);
            if was_inside || is_fence {
                return Some(line.to_owned());
            }
            let mut selected = line;
            loop {
                let trimmed = selected.trim_start();
                if is_system_event_prefix(trimmed) {
                    return None;
                }
                if let Some(tail) = strip_timestamp(trimmed)
                    .or_else(|| own.iter().find_map(|name| strip_label(trimmed, name)))
                    .or_else(|| strip_quotes.then(|| inline_quote_prefix(trimmed)).flatten().map(|(tail, _, _)| tail))
                {
                    selected = tail.trim_start();
                } else if others.iter().any(|name| strip_label(trimmed, name).is_some()) {
                    return None;
                } else {
                    break;
                }
            }
            if fence.consume(selected) {
                return Some(selected.to_owned());
            }
            let stripped = strip_recalled_placeholders(selected);
            if !line.trim().is_empty() && stripped.trim().is_empty() {
                None
            } else {
                Some(stripped.into_owned())
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn bracketed_header(line: &str) -> Option<(&str, &str)> {
    let open = line.chars().next()?;
    let close = matching_close(open)?;
    let body = &line[open.len_utf8()..];
    body.split_once(close)
}

fn strip_timestamp(line: &str) -> Option<&str> {
    let (timestamp, after) = bracketed_header(line)?;
    if !is_chat_timestamp(timestamp.trim()) {
        return None;
    }
    after.trim_start().strip_prefix([':', '：'])
}

fn strip_label<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let norm = inline(name).replace(['[', ']', '|'], "");
    if norm.is_empty() {
        return None;
    }
    let after = if let Some((inner, after)) = bracketed_header(line) {
        let speaker = inner.rsplit_once(['|', '｜']).map_or(inner, |(_, speaker)| speaker).trim();
        let bare_speaker = speaker.rfind(['(', '（']).and_then(|start| {
            (status_tag_len(&speaker[start..]) == Some(speaker.len() - start))
                .then_some(speaker[..start].trim_end())
        });
        if ![Some(speaker), bare_speaker].into_iter().flatten().any(|speaker| {
            inline(speaker).replace(['[', ']', '|'], "") == norm
        }) {
            return None;
        }
        after
    } else {
        line.strip_prefix(name).or_else(|| line.strip_prefix(&norm))?
    };
    after.trim_start().strip_prefix([':', '：'])
}

pub(super) fn clean_own_label(text: &str, names: [&String; 3]) -> String {
    clean_group_lines(text, &names.map(String::as_str), &[], false)
}
