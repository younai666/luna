use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use serde_json::json;

use super::storage::{bounded, SocialContext};
use super::{director, GroupDetailsDto, GroupMessageDto, GroupSpeakerPlanDto};
use crate::api::chat_completion::message_flow::{
    detect_mixed_tail, group_bubble_input, normalize_turns, synthetic_trigger_turn,
};
use crate::api::chat_completion::{
    is_chat_timestamp, sanitize_assistant_history_content, status_tag_len,
    strip_recalled_placeholders, ChatBubbleInput, ChatBubbleKind, ChatImageInput, ChatTurnInput,
    Fence, ReplyQuoteInput, ReplyQuoteSource, GROUP_WEB_SEARCH_GUIDANCE,
};
use crate::api::provider_config::{
    compose_role_system_prompt_with, strip_thinking_blocks, CharacterCardDto, RolePromptOptions,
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
image_allowed 为 true 且需发图、自拍、改图或动图时，附 [[GEN_IMAGE:{"prompt":"英文画面描述","img2img":false}]] 或 [[GEN_GIF:{"prompt":"英文动作描述","img2img":false}]]（image_requested 为 true 表示该图由你发出；沿用群内照片或参考图设 img2img 为 true；指令放在图片出现位置，不写入正文）。
</image_gen>"#;

fn system(card: &CharacterCardDto, group: &GroupDetailsDto, image_ready: bool) -> String {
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
    let mut protocol = format!(
        "<group>{}</group>\n<group_announcement>{}</group_announcement>\n<group_chat_rules>\n\
         像在熟人群里随口聊天一样自然接话，长短随兴致走，说完就停，角色卡是性格底色而非台词本。\n\
         你是群里的 {}。正文直接发出，省去前缀、时间与推理；每个换行单独发一条气泡（参考 bubble_budget，brief 为 true 只发一条）。assistant 是你，他人有署名，群动态是通知。只依据群内可见内容，不透露私聊，不输出 [[STATUS:...]] 或状态栏。\n\
         LUNA_CONTEXT 仅作参考资料（status 含时间与状态，memory 含群记忆与习惯，turn 含意图、引用、媒体开关与检索结果）。\n\
         点名直接写 @昵称（不套方括号，后接空格或标点）；叫对方用 @你 或 @加 user_nickname，提到群友用完整群昵称。\n\
         引用用 [[QREF:编号]]，贴表情用 [[REACT:单个Unicode表情]]；sticker_allowed 为 true 时可从 sticker_labels 选图附 [[STICKER:编号]]（sticker_requested 为 true 优先回图）。\n\
         自身状态确有变化附 [[STATE:地点|在做的事|心情]]；明确约定或长期事实时按需附 [[REMEMBER:topic|fact]]（最多两条）；有下文附 [[FOLLOWUP]]；interrupted_mid_wave 为 true 优先回新插话。\n\
         </group_chat_rules>\n{GROUP_WEB_SEARCH_GUIDANCE}",
        json!({"name": group.group.name, "members": roster}),
        json!(group.group.announcement),
        json!(own)
    );
    if image_ready {
        protocol.push_str(IMAGE_GUIDANCE);
    }
    if crate::api::voice::available() {
        protocol.push_str(&format!("\n<voice>{}</voice>", crate::api::voice::GUIDANCE));
    }
    compose_role_system_prompt_with(
        card,
        RolePromptOptions {
            include_user_identity: true,
            include_private_relationship: false,
        },
        &protocol,
    )
}

fn inline(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn pure_group_text(message: &GroupMessageDto) -> String {
    if message.recalled {
        return String::new();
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
    bounded(&content, 2_000)
}

fn sticker_caption(message: &GroupMessageDto) -> Option<String> {
    if message.recalled
        || (message.sticker_id.is_none()
            && message.sticker.is_none()
            && message.sticker_desc.is_none())
    {
        return None;
    }
    Some(
        message
            .sticker_desc
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(|description| bounded(&inline(description), 240))
            .unwrap_or_default(),
    )
}

fn photo_caption(message: &GroupMessageDto) -> Option<String> {
    if message.recalled || message.photo_count == 0 {
        return None;
    }
    message
        .photo_desc
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .map(|description| bounded(&inline(description), 160))
}

fn message_rfc3339(message: &GroupMessageDto) -> Option<String> {
    let utc = crate::chat_time::MessageTime::from_timestamp_millis(message.sent_at_ms)?;
    let offset = crate::chat_time::offset_east_seconds(message.local_offset_minutes * 60)?;
    Some(utc.with_timezone(offset).to_rfc3339())
}

pub(super) fn body(message: &GroupMessageDto) -> String {
    if message.recalled {
        return "［已撤回一条消息］".into();
    }
    let mut result = pure_group_text(message);
    if let Some(caption) = sticker_caption(message) {
        if !result.is_empty() {
            result.push('\n');
        }
        if caption.is_empty() {
            result.push_str("[表情包]");
        } else {
            result.push_str(&format!("[表情包: {caption}]"));
        }
    }
    if message.photo_count > 0 {
        if !result.is_empty() {
            result.push('\n');
        }
        match photo_caption(message) {
            Some(description) => result.push_str(&format!("[图片: {description}]")),
            None => result.push_str("[图片]"),
        }
    }
    result
}

fn labeled(message: &GroupMessageDto, text: &str, include_date: bool) -> String {
    let time = resolve_local_clock(message.sent_at_ms, message.local_offset_minutes);
    if message.is_system_event {
        return format!("[群动态 | {} {}]: {text}", message.local_date, time.hhmm);
    }
    let speaker = inline(&message.sender_name).replace(['[', ']', '|'], "");
    if include_date {
        format!("[{} {} | {speaker}]: {text}", message.local_date, time.hhmm)
    } else {
        format!("[{} | {speaker}]: {text}", time.hhmm)
    }
}

fn turn(role: &str, content: String, bubbles: Vec<ChatBubbleInput>) -> ChatTurnInput {
    ChatTurnInput {
        role: role.into(),
        content,
        images: Vec::new(),
        reply_quotes: None,
        reply_targets: None,
        message_times: None,
        bubbles: Some(bubbles),
    }
}

fn plain_search_turn(message: &GroupMessageDto, text: String, is_current_turn: bool) -> ChatTurnInput {
    let bubble = ChatBubbleInput {
        text: text.clone(),
        message_id: Some(message.message_id.clone()),
        kind: ChatBubbleKind::Normal,
        is_current_turn,
        ..Default::default()
    };
    turn("user", text, vec![bubble])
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
    current_ids: &HashSet<&str>,
) -> Vec<ChatTurnInput> {
    let mut turns: Vec<ChatTurnInput> = Vec::new();
    if rows.first().is_some_and(|(row, _)| row.sender_card_id.is_some()) {
        // A quiet gap can begin with an AI wave. Keep the same opening across views.
        turns.push(synthetic_trigger_turn("群聊正在进行。"));
    }
    // Anchor the first visible date and each date change. Never use today's
    // date to abbreviate history: yesterday's wire prefix must survive midnight.
    let mut labeled_date = None;
    for (message, text) in rows {
        let own = message.sender_card_id.as_deref() == Some(card);
        let is_peer = !own && message.sender_card_id.is_some();
        let cleaned_text = match (message.sender_card_id.as_deref(), group) {
            (Some(sender), Some(group)) if !message.recalled => {
                Cow::Owned(super::social::unwrap_bracketed_mentions(text, sender, group))
            }
            _ => Cow::Borrowed(text.as_str()),
        };
        let pure_text = if message.recalled {
            String::new()
        } else {
            let raw_pure = pure_group_text(message);
            match (message.sender_card_id.as_deref(), group) {
                (Some(sender), Some(group)) => {
                    super::social::unwrap_bracketed_mentions(&raw_pure, sender, group)
                }
                _ => raw_pure,
            }
        };
        let quote_target = (!own && !message.recalled)
            .then_some(message.reply_to_message_id.as_deref())
            .flatten()
            .and_then(|id| lookup.get(id).copied());
        let reply_quote = quote_target.map(|target| ReplyQuoteInput {
            source: if target.recalled {
                ReplyQuoteSource::Recalled
            } else if target.sender_card_id.is_some() {
                ReplyQuoteSource::Assistant
            } else {
                ReplyQuoteSource::User
            },
            after_bytes: 0,
            text: if target.recalled {
                String::new()
            } else {
                body(target)
            },
            image_count: target.photo_count,
            target_message_id: Some(target.message_id.clone()),
            speaker_name: Some(quote_speaker_name(target, user_name)),
        });
        let quote_prefix = quote_target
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
        let clock = resolve_local_clock(message.sent_at_ms, message.local_offset_minutes);
        let kind = if message.recalled {
            ChatBubbleKind::Recalled
        } else if message.is_system_event {
            ChatBubbleKind::SystemEvent
        } else {
            ChatBubbleKind::Normal
        };
        let addressed: Vec<String> = group
            .map(|g| {
                message
                    .mentioned_card_ids
                    .iter()
                    .filter_map(|id| {
                        g.members
                            .iter()
                            .find(|member| &member.card_id == id)
                            .map(|member| member.nickname.clone())
                    })
                    .collect()
            })
            .unwrap_or_default();
        let bubble = group_bubble_input(
            Some(message.message_id.clone()),
            pure_text,
            kind,
            Some(message.sender_name.clone()),
            is_peer,
            (!addressed.is_empty()).then_some(addressed),
            message.is_mention_all,
            message_rfc3339(message),
            Some(message.local_date.clone()),
            Some(clock.hhmm),
            reply_quote,
            sticker_caption(message),
            photo_caption(message),
            !message.recalled && message.photo_count > 0,
            !message.recalled && !message.is_system_event && current_ids.contains(message.message_id.as_str()),
        );
        let rendered_line = if own {
            with_quote.into_owned()
        } else {
            let date = message.local_date.as_str();
            labeled(message, &with_quote, labeled_date.replace(date) != Some(date))
        };
        if let Some(last) = turns.last_mut().filter(|last| last.role == role) {
            last.content.push('\n');
            last.content.push_str(&rendered_line);
            last.bubbles.get_or_insert_with(Vec::new).push(bubble);
        } else {
            turns.push(turn(role, rendered_line, vec![bubble]));
        }
    }
    turns
}

fn attach_group_photos(
    turns: &mut [ChatTurnInput],
    photos: Vec<ChatImageInput>,
    quoted: Option<&GroupMessageDto>,
) {
    if photos.is_empty() {
        return;
    }
    let mut visible_by_id: HashMap<String, (usize, usize, bool, bool)> = HashMap::new();
    for (ti, turn) in turns.iter().enumerate() {
        let is_assistant = turn.role == "assistant";
        if let Some(bubbles) = &turn.bubbles {
            for (bi, bubble) in bubbles.iter().enumerate() {
                if let Some(id) = bubble.message_id.as_deref().filter(|s| !s.is_empty()) {
                    let is_non_attachable = matches!(
                        bubble.kind,
                        ChatBubbleKind::SyntheticTrigger
                            | ChatBubbleKind::SystemEvent
                            | ChatBubbleKind::Recalled
                    );
                    visible_by_id.insert(id.to_owned(), (ti, bi, is_assistant, is_non_attachable));
                }
            }
        }
    }
    let off_window_quote_id = quoted
        .map(|q| q.message_id.as_str())
        .filter(|id| !id.is_empty() && !visible_by_id.contains_key(*id));
    let last_real_user_pos = turns.iter().enumerate().rev().find_map(|(ti, turn)| {
        if turn.role != "user" {
            return None;
        }
        let bubbles = turn.bubbles.as_deref()?;
        bubbles.iter().enumerate().rev().find_map(|(bi, b)| {
            (!matches!(
                b.kind,
                ChatBubbleKind::SyntheticTrigger
                    | ChatBubbleKind::SystemEvent
                    | ChatBubbleKind::Recalled
            ))
            .then_some((ti, bi))
        })
    });
    for photo in photos {
        if let Some(source_id) = photo.source_message_id.as_deref().filter(|s| !s.is_empty()) {
            if let Some(&(ti, bi, is_assistant, is_non_attachable)) = visible_by_id.get(source_id) {
                if is_assistant && !is_non_attachable {
                    if let Some(last) = turns.last_mut().filter(|t| t.role == "user") {
                        last.images.push(photo);
                    }
                } else if !is_non_attachable
                    && let Some(bubbles) = turns[ti].bubbles.as_mut() {
                        bubbles[bi].images.push(photo);
                    }
                continue;
            }
            if off_window_quote_id == Some(source_id) {
                if let Some(last) = turns.last_mut().filter(|t| t.role == "user") {
                    last.images.push(photo);
                }
                continue;
            }
        }
        // Legacy unattributed (or unmatched) photo attaches only to the last real
        // non-synthetic `user`-role bubble, never onto "接续当前群聊。" / "群聊正在进行。".
        if let Some((ti, bi)) = last_real_user_pos
            && let Some(bubbles) = turns[ti].bubbles.as_mut() {
                bubbles[bi].images.push(photo);
            }
    }
}

#[cfg(test)]
pub(super) fn history(card: &str, messages: &[GroupMessageDto]) -> Vec<ChatTurnInput> {
    let lookup: HashMap<&str, &GroupMessageDto> = messages
        .iter()
        .map(|row| (row.message_id.as_str(), row))
        .collect();
    history_turns(card, &visible_history(messages), &lookup, None, None, &HashSet::new())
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
        .map(|message| {
            plain_search_turn(
                message,
                search_text(message, group),
                message.message_id == user_message_id,
            )
        })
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
    let mut current_ids: HashSet<&str> = HashSet::new();
    if !current.is_system_event && proactive.is_none() {
        if let Some(id) = current.search_user_id {
            current_ids.insert(id);
        }
        for id in current.merged_user_message_ids {
            current_ids.insert(id.as_str());
        }
    }
    let history = visible_history(history_messages);
    let mut turns = history_turns(
        &card.id,
        &history,
        &lookup,
        Some(group.effective_user_name.as_str()),
        Some(group),
        &current_ids,
    );
    if turns.last().is_none_or(|last| last.role != "user") {
        // Keep the previous assistant message, but place a user trigger after it.
        turns.push(synthetic_trigger_turn("接续当前群聊。"));
    }
    attach_group_photos(&mut turns, current.photos, current.quoted);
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
        .map(|message| labeled(message, &bounded(&body(message), 240), true));
    let state = current.live.map(|live| {
        json!({
            "location": live.location, "activity": live.activity, "mood": live.mood_at(current.now)
        })
    });
    let intent = match current.speaker.intent.as_str() {
        director::BRIEF_SPEAKER_INTENT if !current.sticker_allowed => "只顺口回应一句。",
        intent => intent,
    };
    let mut status = json!({
        "local_time": format!("{} {} {}", clock.local_date, clock.hhmm, clock.weekday_label),
        "condition": current.condition,
        "live": state,
    });
    if let Some(obj) = status.as_object_mut() {
        obj.retain(|_, value| !value.is_null());
    }

    let mut turn_ctx = json!({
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
    // Only enabled options carry instructions. Keep explicit image denials below.
    if let Some(obj) = turn_ctx.as_object_mut() {
        obj.retain(|_, value| {
            !value.is_null() && value.as_bool() != Some(false) && !value.as_array().is_some_and(Vec::is_empty)
        });
    }
    if current.recall_allowed {
        turn_ctx["recall_option"] =
            json!("本轮允许纯文字撤回改口一次：分三行写 原短句、[[RECALL:slip]]、改口。");
    }
    let after_messages = current.after.iter().map(body).filter(|text| !text.is_empty()).collect::<Vec<_>>();
    if !after_messages.is_empty() {
        turn_ctx["after_messages"] = json!(after_messages);
    }
    let canonical = normalize_turns(&turns);
    if let Some(boundary) = detect_mixed_tail(&canonical)
        && let Ok(value) = serde_json::to_value(boundary) {
            turn_ctx["current_turn"] = value;
        }
    if !group.group.user_group_nickname.trim().is_empty() {
        turn_ctx["user_nickname"] = json!(group.effective_user_name);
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
            turn_ctx["user_talking_to"] = json!(talking_to);
            turn_ctx["bystander_hint"] = json!(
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
        turn_ctx["recent_reactions"] = json!(recent_reactions);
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
        let delta = crate::chat_time::SignedDuration::from_millis(current_at_ms.saturating_sub(prev.sent_at_ms));
        if delta >= crate::api::chat_completion::CHAT_SEPARATOR_GAP {
            let prev_clock = resolve_local_clock(prev.sent_at_ms, prev.local_offset_minutes);
            let curr_clock = resolve_local_clock(current_at_ms, current.local_offset_minutes);
            status["time_gap"] = json!({
                "previous_at": format!("{} {}", prev_clock.local_date, prev_clock.hhmm),
                "current_at": format!("{} {}", curr_clock.local_date, curr_clock.hhmm),
                "elapsed": crate::api::chat_completion::format_elapsed(delta),
            });
        } else if delta >= crate::chat_time::SignedDuration::from_mins(5) {
            status["time_gap"] = json!({"elapsed": crate::api::chat_completion::format_elapsed(delta)});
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
            let delta = crate::chat_time::SignedDuration::from_millis(current.now.saturating_sub(ts));
            if delta.as_mins() == 0 {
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
    status["my_last_spoke_ago"] = json!(my_last_spoke_ago);
    if !current.away_members.is_empty() {
        status["away_members"] = json!(current.away_members);
    }
    if current.interrupted_mid_wave && proactive.is_none() && !current.is_system_event {
        turn_ctx["interrupted_mid_wave"] = json!(true);
    }
    if current.self_followup {
        turn_ctx["self_followup"] = json!(true);
    }
    if current.sticker_allowed && !current.sticker_labels.is_empty() {
        turn_ctx["sticker_labels"] = json!(current.sticker_labels);
    }
    if current.sticker_requested {
        turn_ctx["sticker_requested"] = json!(true);
    }
    let mut mem_ctx = serde_json::Map::new();
    if !current.memory.is_empty() || !current.recent_threads.is_empty() {
        let mut memory = json!(current.memory);
        if !current.recent_threads.is_empty() {
            memory["recent_threads"] = json!(current.recent_threads);
        }
        mem_ctx.insert("group_memory".into(), memory);
    }
    if let Some(image) = current.image {
        turn_ctx["image_allowed"] = json!(image != ImagePermission::Blocked);
        turn_ctx["image_requested"] = json!(image == ImagePermission::Requested);
    }
    if !current.memory.expressions.is_empty() {
        mem_ctx.insert("learned_expressions".into(), json!(current.memory.expressions));
    }
    if let Some(scene) = proactive {
        let old_slot = current.quoted.and_then(|old| quote_ids.iter().position(|id| id == &old.message_id))
            .map(|index| index + 1);
        turn_ctx["proactive"] = json!({
            "weather": scene.weather,
            "may_address_user": scene.mention_user,
            "old_quote_slot": old_slot,
        });
    }
    let mut context = serde_json::Map::new();
    if !mem_ctx.is_empty() {
        context.insert("memory".into(), serde_json::Value::Object(mem_ctx));
    }
    context.insert("status".into(), status);
    context.insert("turn".into(), turn_ctx);
    let context = serde_json::Value::Object(context);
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

pub(super) fn matching_close(open: char) -> Option<char> {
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
