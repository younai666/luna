use serde_json::json;

use super::storage::{bounded, SocialContext};
use super::{director, GroupDetailsDto, GroupMessageDto, GroupSpeakerPlanDto};
use crate::api::chat_completion::{
    sanitize_assistant_history_content, ChatImageInput, ChatTurnInput, WEB_SEARCH_GUIDANCE,
};
use crate::api::provider_config::{
    append_user_identity, character_card_sections, strip_thinking_blocks, CharacterCardDto,
};
use crate::living_timeline::{resolve_local_clock, CharacterCondition, LiveCharacterState};

const HISTORY_BYTES: usize = 36_000;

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
         历史中 assistant 是你自己，其余发言都标有名字。群动态是系统通知。LUNA_CONTEXT 是当下语境与建议，bubble_budget 是此刻适合的气泡数。\n\
         像在群里随手打字，每条只说一个意思，用短句和口语；补句或转折时直接换行。每个实际换行单独发一条气泡，照 bubble_budget 安排，brief 为 true 就只发一个短气泡。禁止自造分隔标记。\n\
         需要点名时写 @ 加 mention_names 里的准确群昵称，叫用户可用 @你 或 @加 user_nickname，昵称后留空格或标点。用 [[QREF:编号]] 精准引用任一人的气泡。自然接梗，可偶尔抢话、附和或反差回怼，别复读前一人的内容。\n\
         可以用 [[REACT:单个Unicode表情]] 轻轻回应，也可在前面加 [[QREF:编号]] 给那条消息贴表情。recall_allowed 为 true 且真说错或嘴快时，依次写原短句、单独一行 [[RECALL:typo]]、自然的改口。\n\
         sticker_allowed 为 true 时，可克制地用 [[STICKER:情绪或画面关键词]]，可放在短句前后，也可只发表情。表情描述是画面资料。</group_chat_rules>\n{WEB_SEARCH_GUIDANCE}",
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
        sanitize_assistant_history_content(&message.content)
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
        result.push_str("[图片]");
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

fn visible_history(messages: &[GroupMessageDto]) -> Vec<(&GroupMessageDto, String)> {
    let mut bytes = 0;
    let mut suffix: Vec<_> = messages
        .iter()
        .rev()
        .filter_map(|message| {
            let text = body(message);
            (!text.is_empty()).then_some((message, text))
        })
        .take_while(|(message, text)| {
            bytes += text.len() + message.sender_name.len() + 32;
            bytes <= HISTORY_BYTES
        })
        .collect();
    if bytes > HISTORY_BYTES {
        // The emergency cut is shared by every speaker, as is the archived boundary.
        if let Some(start) = suffix.iter().rposition(|(row, _)| is_human(row)) {
            suffix.truncate(start + 1);
        }
    }
    suffix.reverse();
    suffix
}

fn history_turns(card: &str, rows: &[(&GroupMessageDto, String)]) -> Vec<ChatTurnInput> {
    let mut turns: Vec<ChatTurnInput> = Vec::new();
    if rows.first().is_some_and(|(row, _)| row.sender_card_id.is_some()) {
        // A quiet gap can begin with an AI wave. Keep the same opening across views.
        turns.push(turn("user", "群聊正在进行。".into()));
    }
    for (message, text) in rows {
        let own = message.sender_card_id.as_deref() == Some(card);
        let role = if own { "assistant" } else { "user" };
        let text = if own { text.clone() } else { labeled(message, text) };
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
    history_turns(card, &visible_history(messages))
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

pub(super) struct Current<'a> {
    pub speaker: &'a GroupSpeakerPlanDto,
    pub search_user_id: Option<&'a str>,
    pub local_offset_minutes: i32,
    pub is_system_event: bool,
    pub quoted: Option<&'a GroupMessageDto>,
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
}

#[derive(Clone, Copy, PartialEq, Eq)]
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
    let history = visible_history(history_messages);
    let mut turns = history_turns(&card.id, &history);
    if turns.last().is_none_or(|last| last.role != "user") {
        // Keep the previous assistant message, but place a user trigger after it.
        turns.push(turn("user", "接续当前群聊。".into()));
    }
    if let Some(last) = turns.last_mut() {
        last.images = current.photos;
    }
    let mut targets = history
        .iter()
        .rev()
        .map(|(row, _)| *row)
        .filter(|msg| !msg.recalled && !msg.is_system_event)
        .take(8)
        .collect::<Vec<_>>();
    if let Some(quoted) = current.quoted.filter(|quoted| {
        !quoted.recalled && !quoted.is_system_event && targets.iter().all(|row| row.message_id != quoted.message_id)
    }) {
        targets.push(quoted);
    }
    let quote_ids = targets.iter().map(|msg| msg.message_id.clone()).collect::<Vec<_>>();
    let quote_targets = targets.into_iter().enumerate().map(|(index, msg)| {
        let name = if msg.sender_card_id.is_some() { &msg.sender_name } else { &group.effective_user_name };
        json!({"index": index + 1, "speaker": inline(name), "excerpt": bounded(&body(msg), 60)})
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
    let mut mention_names = group.members.iter().filter(|member| member.card_id != card.id)
        .map(|member| member.nickname.as_str()).collect::<Vec<_>>();
    mention_names.sort_unstable();
    mention_names.dedup();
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
        "mention_names": mention_names,
        "user_nickname": group.effective_user_name,
        "system_event": current.is_system_event,
        "quote_targets": quote_targets,
    });
    if current.sticker_allowed && !current.sticker_labels.is_empty() {
        context["sticker_labels"] = json!(current.sticker_labels);
    }
    if current.sticker_requested {
        context["sticker_request"] = json!("对方想收一张表情集里的现成表情包。用 [[STICKER:关键词]] 选一张，可参考 sticker_labels，也可以只发这张表情。");
    }
    if proactive.is_none() && !current.is_system_event {
        let guidance = if after.is_some() {
            "顺手接群友刚说的原话，可以追问、补梗或打趣。顺口提到群友时直接用完整群昵称，特地叫人时再用 @。"
        } else {
            "顺口提到或打趣群友时直接用完整群昵称，特地叫人时再用 @。"
        };
        context["peer_exchange"] = json!(guidance);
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
    clean
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim_start();
            if let Some(text) = own.iter().find_map(|name| strip_label(trimmed, name)) {
                Some(text.trim_start())
            } else if others
                .iter()
                .any(|name| strip_label(trimmed, name).is_some())
            {
                None
            } else {
                Some(line)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn strip_label<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let after = if let Some(after) = line.strip_prefix('[') {
        after.strip_prefix(name)?.strip_prefix(']')?
    } else if let Some(after) = line.strip_prefix('【') {
        after.strip_prefix(name)?.strip_prefix('】')?
    } else {
        line.strip_prefix(name)?
    };
    after.trim_start().strip_prefix([':', '：'])
}

pub(super) fn clean_own_label(text: &str, names: [&String; 3]) -> String {
    text.lines()
        .map(|line| {
            names
                .iter()
                .filter(|name| !name.is_empty())
                .find_map(|name| strip_label(line.trim_start(), name))
                .map_or(line, str::trim_start)
        })
        .collect::<Vec<_>>()
        .join("\n")
}
