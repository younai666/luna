use serde::Serialize;

use super::{ChatTurnInput, ReplyTargetInput};

pub(super) const INDEX_TAG: &str = "U";
pub(super) const COMMAND_TAG: &str = "QREF";
const MAX_TARGETS: usize = 8;
const HEAD_PREFIX: &str = "[[QREF:";
const MAX_HEAD_BYTES: usize = 32;

pub(super) const GUIDANCE: &str = "[可选气泡引用] 本轮尾部 LUNA_CONTEXT 的 quote_targets 提供局部编号、用户气泡短摘要、距离最新消息的轮数，纯图片额外标记 image。只有用户连发不同话题需要明确接哪句、回到较早旧话，或精准吐槽必须指明原话时，才在回复第一行单独放 [[QREF:1]]（数字须替换为本轮实际编号，最多一次）。下一行照常回复。普通一问一答直接说话。不要解释或复述编号及暗文，也不要猜编号。";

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
    pub(super) fn new(turns: &'a [ChatTurnInput]) -> Self {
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
        if entries.len() < 2 {
            entries.clear();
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
                    turn.content[start..end]
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(58)
                        .collect()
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

pub(super) fn split_header(text: &str) -> Option<(usize, &str)> {
    let (head, body) = text
        .trim_start()
        .strip_prefix(HEAD_PREFIX)?
        .split_once('\n')?;
    if head.len() + HEAD_PREFIX.len() > MAX_HEAD_BYTES {
        return None;
    }
    let [digit] = head
        .trim_end_matches([' ', '\t', '\r'])
        .strip_suffix("]]")?
        .as_bytes()
    else {
        return None;
    };
    let index = digit.checked_sub(b'0')? as usize;
    (1..=MAX_TARGETS).contains(&index).then_some((index, body))
}

pub(super) struct ReplyBuffer {
    text: String,
    head_checked: bool,
    slot: Option<usize>,
}

pub(super) struct ModelReply {
    pub(super) text: String,
    pub(super) quote_slot: Option<usize>,
}

impl ReplyBuffer {
    pub(super) fn new() -> Self {
        Self {
            text: String::new(),
            head_checked: false,
            slot: None,
        }
    }

    pub(super) fn push(&mut self, delta: &str) {
        self.text.push_str(delta);
        if self.head_checked {
            return;
        }
        if let Some((slot, body)) = split_header(&self.text) {
            let consumed = self.text.len() - body.len();
            self.text.drain(..consumed);
            self.slot = Some(slot);
            self.head_checked = true;
        } else {
            let head = self.text.trim_start();
            if head.is_empty() {
                self.text.clear();
            } else if head.len() > MAX_HEAD_BYTES
                || head.contains('\n')
                || !(HEAD_PREFIX.starts_with(head) || head.starts_with(HEAD_PREFIX))
            {
                self.head_checked = true;
            }
        }
    }

    pub(super) fn finish(self) -> ModelReply {
        ModelReply {
            text: self.text,
            quote_slot: self.slot,
        }
    }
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

        let targets = ReplyTargets::new(&turns);
        assert_eq!(targets.catalog(&turns).len(), 8);
        assert_eq!(targets.resolve(1), Some("message-2"));
        assert_eq!(targets.resolve(8), Some("message-9"));
        assert_eq!(targets.resolve(0), None);
        assert_eq!(targets.resolve(9), None);
        assert!(ReplyTargets::new(&turns[..1]).is_empty());
        assert_eq!(ReplyTargets::new(&turns[..2]).resolve(8), None);
    }

    #[test]
    fn a_canonical_head_is_removed_at_any_delta_boundary() {
        let raw = "\n[[QREF:3]]\r\n说到这个，我想起来了。";
        for split in (0..raw.len()).filter(|&pos| raw.is_char_boundary(pos)) {
            let mut buffer = ReplyBuffer::new();
            buffer.push(&raw[..split]);
            buffer.push(&raw[split..]);
            let reply = buffer.finish();
            assert_eq!(reply.quote_slot, Some(3));
            assert_eq!(reply.text, "说到这个，我想起来了。");
        }
    }

    #[test]
    fn rejects_unterminated_invalid_and_nonleading_commands() {
        for raw in [
            "[[QREF:0]]\n好",
            "[[QREF:9]]\n好",
            "[[QREF:01]]\n好",
            "[[QREF:2]]好",
            "先回答\n[[QREF:1]]\n好",
            "[[QREF:1]]]\n好",
            "[[QREF:1]",
        ] {
            let mut buffer = ReplyBuffer::new();
            buffer.push(raw);
            assert_eq!(buffer.finish().quote_slot, None, "{raw}");
        }
    }
}
