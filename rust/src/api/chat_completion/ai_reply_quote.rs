use serde::Serialize;

use super::message_flow::{normalize_turns, BubbleKind};
use super::ChatTurnInput;

pub(super) const INDEX_TAG: &str = "U";
pub(super) const COMMAND_TAG: &str = "QREF";
const MAX_TARGETS: usize = 8;
const MAX_TURNS_BACK: usize = 4;
pub(super) const MAX_QUOTES_PER_REPLY: usize = 2;

#[derive(Serialize)]
pub(super) struct CatalogEntry {
    index: usize,
    turns_back: usize,
    #[serde(skip_serializing_if = "String::is_empty")]
    excerpt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<u32>,
}

struct TargetEntry<'a> {
    turn_index: usize,
    message_id: &'a str,
    excerpt: String,
    photo_index: Option<u32>,
}

pub(super) struct ReplyTargets<'a> {
    entries: Vec<TargetEntry<'a>>,
}

impl<'a> ReplyTargets<'a> {
    pub(super) fn new(turns: &'a [ChatTurnInput], single_user_message_id: Option<&str>) -> Self {
        let canonical = normalize_turns(turns);
        let mut entries: Vec<TargetEntry<'a>> = Vec::with_capacity(MAX_TARGETS);
        let mut ambiguous = false;
        for (turn_index, turn) in canonical.iter().enumerate().rev().take(MAX_TURNS_BACK + 1) {
            if turn.wire_role != "user" {
                continue;
            }
            let mut image_cursor = 1u32;
            let bubble_photo_indices: Vec<Option<u32>> = if turn.is_legacy {
                turn.bubbles
                    .iter()
                    .map(|bubble| bubble.photo_index_override)
                    .collect()
            } else {
                turn.bubbles
                    .iter()
                    .map(|bubble| {
                        let start = image_cursor;
                        image_cursor += bubble.images.len() as u32;
                        bubble
                            .images
                            .iter()
                            .position(|img| img.is_sticker != Some(true))
                            .map(|offset| start + offset as u32)
                    })
                    .collect()
            };
            let initial_count = entries.len();
            let includes_current = turn
                .bubbles
                .iter()
                .any(|bubble| bubble.message_id.is_some() && single_user_message_id == bubble.message_id);
            for (bubble_pos, bubble) in turn.bubbles.iter().enumerate().rev() {
                if !bubble.source.is_human_authored()
                    || matches!(
                        bubble.kind,
                        BubbleKind::SyntheticTrigger | BubbleKind::SystemEvent | BubbleKind::Recalled
                    )
                {
                    continue;
                }
                let Some(message_id) = bubble.message_id.filter(|id| !id.is_empty()) else {
                    continue;
                };
                let photo_index = if turn.is_legacy {
                    match bubble_photo_indices[bubble_pos] {
                        Some(first) if first == 0 || first as usize > turn.legacy_images.len() => {
                            continue;
                        }
                        other => other,
                    }
                } else {
                    bubble_photo_indices[bubble_pos]
                };
                if photo_index.is_none() && bubble.pure_text.trim().is_empty() {
                    continue;
                }
                if single_user_message_id == Some(message_id)
                    || entries.iter().any(|entry| entry.message_id == message_id)
                {
                    continue;
                }
                let excerpt = if (turn.is_legacy && photo_index.is_some())
                    || bubble.pure_text.trim().is_empty()
                {
                    String::new()
                } else {
                    summarize(&bubble.pure_text)
                };
                entries.push(TargetEntry {
                    turn_index,
                    message_id,
                    excerpt,
                    photo_index,
                });
                if entries.len() == MAX_TARGETS {
                    break;
                }
            }
            let added = entries.len() - initial_count;
            ambiguous |= added + usize::from(includes_current) > 1;
            if entries.len() == MAX_TARGETS {
                break;
            }
        }
        if single_user_message_id.is_some() && !ambiguous {
            // Keep a recent image available without numbering ordinary text exchanges.
            entries.retain(|entry| {
                turns.len() - 1 - entry.turn_index <= 2 && entry.photo_index.is_some()
            });
            entries.truncate(1);
        }
        Self { entries }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn catalog(&self, turns: &[ChatTurnInput]) -> Vec<CatalogEntry> {
        self.entries
            .iter()
            .enumerate()
            .map(|(slot, entry)| CatalogEntry {
                index: slot + 1,
                turns_back: turns.len() - 1 - entry.turn_index,
                excerpt: entry.excerpt.clone(),
                image: entry.photo_index,
            })
            .collect()
    }

    pub(super) fn resolve(&self, slot: usize) -> Option<&str> {
        self.entries
            .get(slot.checked_sub(1)?)
            .map(|entry| entry.message_id)
    }
}

fn summarize(text: &str) -> String {
    const MAX_EXCERPT_CHARS: usize = 58;
    let mut excerpt = String::new();
    let mut length = 0;
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            pending_space = length > 0;
            continue;
        }
        if pending_space {
            excerpt.push(' ');
            length += 1;
            if length == MAX_EXCERPT_CHARS {
                break;
            }
            pending_space = false;
        }
        excerpt.push(ch);
        length += 1;
        if length == MAX_EXCERPT_CHARS {
            break;
        }
    }
    excerpt
}

pub(super) fn header_slot(label: &str, value: &str) -> Option<usize> {
    if !label.eq_ignore_ascii_case(COMMAND_TAG) {
        return None;
    }
    let mut chars = value.chars();
    let digit = match chars.next()? {
        digit @ '1'..='8' => digit as usize - '0' as usize,
        digit @ '１'..='８' => digit as usize - '０' as usize,
        _ => return None,
    };
    (chars.next().is_none() && digit <= MAX_TARGETS).then_some(digit)
}

#[cfg(test)]
mod tests {
    use super::super::{ChatBubbleInput, ChatBubbleKind, ChatImageInput, ReplyTargetInput};
    use super::*;

    #[test]
    fn slots_start_from_the_newest_bubble_and_never_fill_from_stale_turns() {
        let mut turns: Vec<_> = (0..10)
            .map(|index| ChatTurnInput {
                role: "user".into(),
                content: "今晚".into(),
                images: vec![],
                message_times: None,
                reply_quotes: None,
                bubbles: None,
                reply_targets: Some(vec![
                    ReplyTargetInput {
                        message_id: format!("message-{index}"),
                        after_bytes: "今晚".len() as u32,
                        photo_index: None,
                    },
                    ReplyTargetInput {
                        message_id: "middle-of-a-character".into(),
                        after_bytes: 1,
                        photo_index: None,
                    },
                ]),
            })
            .collect();
        let mut assistant = turns[0].clone();
        assistant.role = "assistant".into();
        turns.push(assistant);

        let targets = ReplyTargets::new(&turns, None);
        let catalog = targets.catalog(&turns);
        assert_eq!(catalog.len(), 4);
        assert_eq!(targets.resolve(1), Some("message-9"));
        assert_eq!(targets.resolve(4), Some("message-6"));
        assert_eq!(targets.resolve(5), None);
        assert_eq!(
            catalog
                .iter()
                .map(|entry| entry.turns_back)
                .collect::<Vec<_>>(),
            [1, 2, 3, 4]
        );
        assert_eq!(targets.resolve(0), None);
        assert_eq!(targets.resolve(9), None);
    }

    #[test]
    fn single_current_bubble_is_excluded_before_numbering_even_in_a_coalesced_turn() {
        let single = ChatTurnInput {
            role: "user".into(),
            content: "晚安".into(),
            images: vec![],
            message_times: None,
            reply_quotes: None,
            bubbles: None,
            reply_targets: Some(vec![ReplyTargetInput {
                message_id: "current".into(),
                after_bytes: "晚安".len() as u32,
                photo_index: None,
            }]),
        };
        assert!(ReplyTargets::new(std::slice::from_ref(&single), Some("current")).is_empty());

        let mut coalesced = single;
        let current_target = coalesced.reply_targets.take().unwrap().pop().unwrap();
        coalesced.content = "旧消息\n晚安".into();
        coalesced.reply_targets = Some(vec![
            ReplyTargetInput {
                message_id: "earlier".into(),
                after_bytes: "旧消息".len() as u32,
                photo_index: None,
            },
            ReplyTargetInput {
                after_bytes: coalesced.content.len() as u32,
                ..current_target
            },
        ]);
        let turns = [coalesced];
        let targets = ReplyTargets::new(&turns, Some("current"));
        let catalog = targets.catalog(&turns);
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog[0].excerpt, "旧消息");
        assert_eq!(targets.resolve(1), Some("earlier"));
        assert_eq!(targets.resolve(2), None);
        let targets = ReplyTargets::new(&turns, None);
        assert_eq!(targets.resolve(1), Some("current"));
        assert_eq!(targets.resolve(2), Some("earlier"));
    }

    #[test]
    fn a_single_current_bubble_only_lists_a_recent_image_callback() {
        let turn = |role: &str, id: &str| ChatTurnInput {
            role: role.into(),
            content: "一句".into(),
            images: vec![],
            message_times: None,
            reply_quotes: None,
            bubbles: None,
            reply_targets: Some(vec![ReplyTargetInput {
                message_id: id.into(),
                after_bytes: "一句".len() as u32,
                photo_index: None,
            }]),
        };
        let mut turns = [
            turn("user", "older"),
            turn("assistant", "older-response"),
            turn("user", "previous"),
            turn("assistant", "previous-response"),
            turn("user", "current"),
        ];
        let targets = ReplyTargets::new(&turns, Some("current"));
        assert!(targets.catalog(&turns).is_empty());
        assert_eq!(targets.resolve(1), None);
        assert!(!super::super::runtime_context_note(
            &crate::memory::DialogueContext::default(), &targets.catalog(&turns), false, None, None,
        ).is_some_and(|note| note.contains("quote_targets")));

        turns[2].images.push(ChatImageInput {
            mime_type: "image/png".into(),
            base64_data: "AA==".into(),
            file_path: None,
            is_sticker: None,
            source_message_id: None,
        });
        turns[2].reply_targets.as_mut().unwrap()[0].photo_index = Some(1);
        let targets = ReplyTargets::new(&turns, Some("current"));
        assert_eq!(targets.resolve(1), Some("previous"));
        assert_eq!(targets.resolve(2), None);
        assert_eq!(targets.catalog(&turns)[0].image, Some(1));
        let sparse = [
            turns[0].clone(),
            turns[1].clone(),
            turns[3].clone(),
            turns[4].clone(),
        ];
        assert!(ReplyTargets::new(&sparse, Some("current")).is_empty());
    }

    #[test]
    fn structured_bubbles_index_interleaved_photos_and_skip_non_human_sources() {
        let img = |is_sticker: Option<bool>| ChatImageInput {
            mime_type: "image/png".into(),
            base64_data: "AA==".into(),
            file_path: None,
            is_sticker,
            source_message_id: None,
        };
        let turns = [ChatTurnInput {
            role: "user".into(),
            content: String::new(),
            images: vec![],
            message_times: None,
            reply_quotes: None,
            reply_targets: None,
            bubbles: Some(vec![
                ChatBubbleInput {
                    message_id: Some("sys".into()),
                    text: "系统开场".into(),
                    kind: ChatBubbleKind::SystemEvent,
                    ..Default::default()
                },
                ChatBubbleInput {
                    message_id: Some("syn".into()),
                    text: "接续当前群聊。".into(),
                    kind: ChatBubbleKind::SyntheticTrigger,
                    ..Default::default()
                },
                ChatBubbleInput {
                    message_id: Some("sticker".into()),
                    sticker_caption: Some("笑猫".into()),
                    images: vec![img(Some(true))],
                    ..Default::default()
                },
                ChatBubbleInput {
                    message_id: Some("photo_msg".into()),
                    text: "窗外下雪了".into(),
                    images: vec![img(Some(false))],
                    ..Default::default()
                },
                ChatBubbleInput {
                    message_id: Some("current".into()),
                    text: "你看".into(),
                    is_current_turn: true,
                    ..Default::default()
                },
            ]),
        }];
        let targets = ReplyTargets::new(&turns, Some("current"));
        let catalog = targets.catalog(&turns);
        assert_eq!(catalog.len(), 1);
        assert_eq!(targets.resolve(1), Some("photo_msg"));
        assert_eq!(catalog[0].image, Some(2));
        assert_eq!(catalog[0].excerpt, "窗外下雪了");
    }

    #[test]
    fn excerpts_collapse_whitespace_and_stop_at_fifty_eight_unicode_scalars() {
        let text = format!("   上一句\n\t{}尾巴", "猫".repeat(100));
        assert_eq!(summarize(&text), format!("上一句 {}", "猫".repeat(54)));
    }
}
