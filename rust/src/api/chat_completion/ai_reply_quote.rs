use serde::Serialize;

use super::{ChatTurnInput, ReplyTargetInput};

pub(super) const INDEX_TAG: &str = "U";
pub(super) const COMMAND_TAG: &str = "QREF";
const MAX_TARGETS: usize = 8;

pub(super) const GUIDANCE: &str = "[可选气泡引用] 本轮尾部 LUNA_CONTEXT 的 quote_targets 提供局部编号、用户气泡短摘要、距离最新消息的轮数，纯图片额外标记 image。只有用户连发不同话题需要明确接哪句、回到较早旧话，或精准吐槽必须指明原话时，才在正文前放 [[QREF:1]]（数字须替换为本轮实际编号，最多一次）。普通一问一答直接说话。不要解释或复述编号及暗文，也不要猜编号。";

#[derive(Serialize)]
pub(super) struct CatalogEntry {
    index: usize,
    turns_back: usize,
    #[serde(skip_serializing_if = "String::is_empty")]
    excerpt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<u32>,
}

pub(super) struct ReplyTargets<'a> {
    entries: Vec<(usize, &'a ReplyTargetInput)>,
}

impl<'a> ReplyTargets<'a> {
    pub(super) fn new(turns: &'a [ChatTurnInput], single_user_message_id: Option<&str>) -> Self {
        let mut entries = Vec::with_capacity(MAX_TARGETS);
        for (turn_index, turn) in turns.iter().enumerate().rev() {
            if turn.role != "user" {
                continue;
            }
            for target in turn
                .reply_targets
                .as_deref()
                .unwrap_or_default()
                .iter()
                .rev()
            {
                let offset = target.after_bytes as usize;
                if target.message_id.is_empty()
                    || single_user_message_id == Some(target.message_id.as_str())
                    || !turn.content.is_char_boundary(offset)
                    || match target.photo_index {
                        Some(first) => first == 0 || first as usize > turn.images.len(),
                        None => offset == 0,
                    }
                {
                    continue;
                }
                entries.push((turn_index, target));
                if entries.len() == MAX_TARGETS {
                    break;
                }
            }
            if entries.len() == MAX_TARGETS {
                break;
            }
        }
        entries.reverse();
        Self { entries }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn catalog(&self, turns: &[ChatTurnInput]) -> Vec<CatalogEntry> {
        self.entries
            .iter()
            .enumerate()
            .map(|(slot, (turn_index, target))| {
                let turn = &turns[*turn_index];
                let end = target.after_bytes as usize;
                let start = turn
                    .reply_targets
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .map(|earlier| earlier.after_bytes as usize)
                    .filter(|&offset| offset < end && turn.content.is_char_boundary(offset))
                    .max()
                    .unwrap_or(0);
                let excerpt = if target.photo_index.is_some() {
                    String::new()
                } else {
                    summarize(&turn.content[start..end])
                };
                CatalogEntry {
                    index: slot + 1,
                    turns_back: turns.len() - 1 - *turn_index,
                    excerpt,
                    image: target.photo_index,
                }
            })
            .collect()
    }

    pub(super) fn resolve(&self, slot: usize) -> Option<&str> {
        self.entries
            .get(slot.checked_sub(1)?)
            .map(|(_, target)| target.message_id.as_str())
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
    use super::*;

    #[test]
    fn only_the_latest_eight_valid_user_bubbles_get_local_slots() {
        let mut turns: Vec<_> = (0..10)
            .map(|index| ChatTurnInput {
                role: "user".into(),
                content: "今晚".into(),
                images: vec![],
                message_times: None,
                reply_quotes: None,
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
        assert_eq!(targets.catalog(&turns).len(), 8);
        assert_eq!(targets.resolve(1), Some("message-2"));
        assert_eq!(targets.resolve(8), Some("message-9"));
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
        assert_eq!(targets.resolve(1), Some("earlier"));
        assert_eq!(targets.resolve(2), Some("current"));
    }

    #[test]
    fn excerpts_collapse_whitespace_and_stop_at_fifty_eight_unicode_scalars() {
        let text = format!("   上一句\n\t{}尾巴", "猫".repeat(100));
        assert_eq!(summarize(&text), format!("上一句 {}", "猫".repeat(54)));
    }
}
