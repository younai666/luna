//! Canonical structured message flow IR shared by DM, group chat, voice call,
//! detached job hydration, ecosystem consumers, and the 3-protocol wire renderer.

use std::borrow::Cow;
use std::collections::HashSet;

use crate::chat_time::{parse_message_time, MessageGap, MessageTime};

use super::directives::{
    history_time_note, BUBBLE_SEPARATOR, CHAT_SEPARATOR_GAP,
};
use super::{
    recall, ChatBubbleInput, ChatBubbleKind, ChatImageInput, ChatTurnInput, ReplyQuoteInput,
    ReplyQuoteSource, ReplyTargetInput,
};

pub(crate) const FALLBACK_LABEL_QUOTED_HISTORY: &str = "[所引用历史消息的附图]";
pub(crate) const FALLBACK_LABEL_ASSISTANT_PHOTO: &str = "[你此前发出的图片]";
const QUOTE_TAG: &str = "REPLY_QUOTE";
const MAX_QUOTE_CHARS: usize = 800;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BubbleSource {
    UserAuthored,
    AssistantAuthored,
    PeerAuthored,
    SystemEvent,
    SyntheticTrigger,
}

impl BubbleSource {
    pub(crate) fn is_human_authored(self) -> bool {
        self == Self::UserAuthored
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BubbleKind {
    Normal,
    Voice,
    Call,
    Recalled,
    SystemEvent,
    SyntheticTrigger,
}

impl From<ChatBubbleKind> for BubbleKind {
    fn from(value: ChatBubbleKind) -> Self {
        match value {
            ChatBubbleKind::Normal => Self::Normal,
            ChatBubbleKind::Voice => Self::Voice,
            ChatBubbleKind::Call => Self::Call,
            ChatBubbleKind::Recalled => Self::Recalled,
            ChatBubbleKind::SystemEvent => Self::SystemEvent,
            ChatBubbleKind::SyntheticTrigger => Self::SyntheticTrigger,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CanonicalQuote<'a> {
    pub target_message_id: Option<&'a str>,
    pub source: ReplyQuoteSource,
    pub speaker_name: Option<Cow<'a, str>>,
    pub text: Cow<'a, str>,
    pub image_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CanonicalBubble<'a> {
    pub message_id: Option<&'a str>,
    pub source: BubbleSource,
    pub kind: BubbleKind,
    pub sender_name: Option<Cow<'a, str>>,
    pub addressed_names: Vec<Cow<'a, str>>,
    pub is_mention_all: bool,
    pub batch_id: Option<&'a str>,
    /// Strictly ignored when rendering historical turns to keep Prompt Cache byte-stable.
    pub is_current_turn: bool,
    /// Pure authored text without `[语音]`, `[通话]`, `[表情包: ...]`, `[附图#N]`, or `[聊天截图]`.
    pub pure_text: Cow<'a, str>,
    pub sent_at: Option<MessageTime>,
    pub local_date: Option<&'a str>,
    pub local_hhmm: Option<String>,
    pub reply_quote: Option<CanonicalQuote<'a>>,
    pub images: Vec<&'a ChatImageInput>,
    pub sticker_caption: Option<Cow<'a, str>>,
    pub photo_caption: Option<Cow<'a, str>>,
    pub has_snapshot: bool,
    /// Photo-only bubble whose pixels were evicted by the 6-image / 16 MiB visual budget.
    pub has_unencoded_photo: bool,
    /// Assistant recalled summary text (kept outside `pure_text`).
    pub recalled_text: Option<Cow<'a, str>>,
    /// Legacy one-based turn-level photo index from `ReplyTargetInput`.
    pub photo_index_override: Option<u32>,
}

impl<'a> CanonicalBubble<'a> {
    pub(crate) fn is_group(&self) -> bool {
        self.sender_name.is_some() || self.local_date.is_some()
    }

    pub(crate) fn is_empty_for_wire(&self, wire_role: &str) -> bool {
        match self.kind {
            BubbleKind::Recalled => {
                if self.is_group() {
                    false
                } else {
                    wire_role != "assistant"
                        || self
                            .recalled_text
                            .as_deref()
                            .is_none_or(|s| s.trim().is_empty())
                }
            }
            _ => {
                self.pure_text.trim().is_empty()
                    && self.images.is_empty()
                    && self.sticker_caption.is_none()
                    && self.photo_caption.is_none()
                    && !self.has_snapshot
                    && !self.has_unencoded_photo
                    && self.reply_quote.is_none()
            }
        }
    }

    pub(crate) fn boundary_summary(&self) -> String {
        let mut parts = Vec::new();
        let text = self.pure_text.trim();
        if !text.is_empty() {
            let line = match self.kind {
                BubbleKind::Voice => format!("[语音] {text}"),
                BubbleKind::Call => format!("[通话] {text}"),
                BubbleKind::SystemEvent => format!("[系统场景] {text}"),
                _ => text.to_owned(),
            };
            parts.push(line);
        } else if self.kind == BubbleKind::Recalled {
            parts.push("[已撤回]".to_owned());
        }
        if let Some(cap) = self.sticker_caption.as_deref() {
            parts.push(format_sticker_caption(cap));
        }
        if self.has_snapshot {
            parts.push("[聊天截图]".to_owned());
        }
        let photo_count = self
            .images
            .iter()
            .filter(|img| img.is_sticker != Some(true))
            .count();
        if photo_count == 1 {
            parts.push("[图片]".to_owned());
        } else if photo_count > 1 {
            parts.push(format!("[{photo_count}张图片]"));
        } else if let Some(cap) = self.photo_caption.as_deref() {
            parts.push(format_photo_caption(cap));
        } else if self.has_unencoded_photo && text.is_empty() {
            parts.push("[图片]".to_owned());
        }
        parts.join(" ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CanonicalTurn<'a> {
    /// Wire role: `"user"`, `"assistant"`, or `"system"`.
    pub wire_role: &'static str,
    pub bubbles: Vec<CanonicalBubble<'a>>,
    /// Images that cannot sit on their original bubble (e.g. off-window quoted photo or
    /// role's own prior `assistant` photo in group chat), paired with explicit wire labels.
    pub fallback_images: Vec<(&'a str, &'a ChatImageInput)>,
    /// True when normalized from a legacy `bubbles: None` `ChatTurnInput`.
    pub is_legacy: bool,
    /// Original turn-level images for legacy turns (`bubbles: None`).
    pub legacy_images: &'a [ChatImageInput],
}

impl<'a> CanonicalTurn<'a> {
    pub(crate) fn has_wire_images(&self) -> bool {
        self.wire_role == "user"
            && (if self.is_legacy {
                !self.legacy_images.is_empty()
            } else {
                !self.fallback_images.is_empty()
                    || self.bubbles.iter().any(|b| !b.images.is_empty())
            })
    }

    pub(crate) fn total_image_count(&self) -> usize {
        if self.is_legacy {
            self.legacy_images.len()
        } else {
            self.fallback_images.len() + self.bubbles.iter().map(|b| b.images.len()).sum::<usize>()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct CurrentTurnBoundary {
    pub earlier_count: usize,
    pub new_messages: Vec<String>,
}

/// Normalizes DM turns into canonical structured bubbles while seamlessly supporting
/// legacy `bubbles: None` turns (from old detached jobs or historical unit tests).
pub(crate) fn normalize_dm_turns<'a>(turns: &'a [ChatTurnInput]) -> Vec<CanonicalTurn<'a>> {
    normalize_turns(turns)
}

/// Shared normalization entry for DM, group chat, call, and 3-protocol wire rendering.
pub(crate) fn normalize_turns<'a>(turns: &'a [ChatTurnInput]) -> Vec<CanonicalTurn<'a>> {
    let mut assistant_ids = HashSet::new();
    let mut speaker_by_id = std::collections::HashMap::new();
    for turn in turns {
        let is_assistant = matches!(turn.role.as_str(), "assistant" | "model");
        if let Some(bubbles) = &turn.bubbles {
            for b in bubbles {
                if let Some(id) = b.message_id.as_deref().filter(|s| !s.is_empty()) {
                    if is_assistant {
                        assistant_ids.insert(id);
                    }
                    if let Some(name) = b.sender_name.as_deref().filter(|s| !s.is_empty()) {
                        speaker_by_id.insert(id, name);
                    }
                }
            }
        }
    }
    turns
        .iter()
        .map(|turn| normalize_one_turn(turn, &assistant_ids, &speaker_by_id))
        .collect()
}

fn wire_role_of(role: &str) -> &'static str {
    match role {
        "assistant" | "model" => "assistant",
        "system" => "system",
        _ => "user",
    }
}

fn normalize_one_turn<'a>(
    turn: &'a ChatTurnInput,
    assistant_ids: &HashSet<&'a str>,
    speaker_by_id: &std::collections::HashMap<&'a str, &'a str>,
) -> CanonicalTurn<'a> {
    let wire_role = wire_role_of(&turn.role);
    let Some(raw_bubbles) = turn.bubbles.as_deref() else {
        return normalize_legacy_turn(turn, wire_role);
    };
    let bubbles = raw_bubbles
        .iter()
        .map(|b| {
            let kind = BubbleKind::from(b.kind);
            let source = match kind {
                BubbleKind::SyntheticTrigger => BubbleSource::SyntheticTrigger,
                BubbleKind::SystemEvent => BubbleSource::SystemEvent,
                _ => match wire_role {
                    "assistant" => BubbleSource::AssistantAuthored,
                    "system" => BubbleSource::SystemEvent,
                    _ if b.is_peer == Some(true) => BubbleSource::PeerAuthored,
                    _ => BubbleSource::UserAuthored,
                },
            };
            let sent_at = parse_message_time(b.sent_at.as_deref());
            let local_hhmm = b
                .local_hhmm
                .clone()
                .or_else(|| sent_at.map(|t| t.format("%H:%M").to_string()));
            let (pure_text, recalled_text) = if kind == BubbleKind::Recalled {
                let raw = b.text.trim();
                let cleaned = raw
                    .strip_prefix(recall::HISTORY_NOTE)
                    .unwrap_or(raw)
                    .trim();
                let recalled = (wire_role == "assistant" && !cleaned.is_empty())
                    .then_some(Cow::Borrowed(cleaned));
                (Cow::Borrowed(""), recalled)
            } else {
                (Cow::Borrowed(b.text.as_str()), None)
            };
            let reply_quote = b.reply_quote.as_ref().map(|q| {
                let target_id = q
                    .target_message_id
                    .as_deref()
                    .filter(|s| !s.is_empty());
                let speaker_name = q
                    .speaker_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .or_else(|| target_id.and_then(|id| speaker_by_id.get(id).copied()))
                    .map(Cow::Borrowed);
                CanonicalQuote {
                    target_message_id: target_id,
                    source: q.source,
                    speaker_name,
                    text: Cow::Borrowed(q.text.as_str()),
                    image_count: q.image_count,
                }
            });
            CanonicalBubble {
                message_id: b.message_id.as_deref().filter(|s| !s.is_empty()),
                source,
                kind,
                sender_name: b
                    .sender_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(Cow::Borrowed),
                addressed_names: b
                    .addressed_names
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .filter(|s| !s.is_empty())
                    .map(|s| Cow::Borrowed(s.as_str()))
                    .collect(),
                is_mention_all: b.is_mention_all,
                batch_id: b.batch_id.as_deref().filter(|s| !s.is_empty()),
                is_current_turn: b.is_current_turn,
                pure_text,
                sent_at,
                local_date: b.local_date.as_deref().filter(|s| !s.is_empty()),
                local_hhmm,
                reply_quote,
                images: b.images.iter().collect(),
                sticker_caption: b
                    .sticker_caption
                    .as_deref()
                    .map(Cow::Borrowed),
                photo_caption: b
                    .photo_caption
                    .as_deref()
                    .map(Cow::Borrowed),
                has_snapshot: b.has_snapshot,
                has_unencoded_photo: b.has_unencoded_photo,
                recalled_text,
                photo_index_override: None,
            }
        })
        .collect();
    let fallback_images = turn
        .images
        .iter()
        .map(|img| {
            let label = if img
                .source_message_id
                .as_deref()
                .is_some_and(|id| assistant_ids.contains(id))
            {
                FALLBACK_LABEL_ASSISTANT_PHOTO
            } else {
                FALLBACK_LABEL_QUOTED_HISTORY
            };
            (label, img)
        })
        .collect();
    CanonicalTurn {
        wire_role,
        bubbles,
        fallback_images,
        is_legacy: false,
        legacy_images: &[],
    }
}

fn valid_message_times(turn: &ChatTurnInput) -> Option<&[super::ChatMessageTimeInput]> {
    let times = turn.message_times.as_deref()?;
    let mut end = 0usize;
    if times.is_empty() {
        return None;
    }
    let ok = times.iter().all(|time| {
        let next = time.after_bytes as usize;
        let valid = end <= next && turn.content.is_char_boundary(next);
        end = next;
        valid
    });
    (ok && end == turn.content.len()).then_some(times)
}

fn valid_reply_targets(turn: &ChatTurnInput) -> Vec<&ReplyTargetInput> {
    let mut targets: Vec<&ReplyTargetInput> = turn
        .reply_targets
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter(|target| {
            let off = target.after_bytes as usize;
            !target.message_id.is_empty()
                && off <= turn.content.len()
                && turn.content.is_char_boundary(off)
        })
        .collect();
    // Preserve relative order for equal byte offsets (e.g. text + photo at same end).
    targets.sort_by_key(|target| target.after_bytes);
    targets
}

fn legacy_quote<'a>(quote: &'a ReplyQuoteInput) -> CanonicalQuote<'a> {
    CanonicalQuote {
        target_message_id: quote
            .target_message_id
            .as_deref()
            .filter(|s| !s.is_empty()),
        source: quote.source,
        speaker_name: quote
            .speaker_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(Cow::Borrowed),
        text: Cow::Borrowed(quote.text.as_str()),
        image_count: quote.image_count,
    }
}

fn strip_single_leading_newline(slice: &str) -> &str {
    slice.strip_prefix('\n').unwrap_or(slice)
}

fn normalize_legacy_turn<'a>(turn: &'a ChatTurnInput, wire_role: &'static str) -> CanonicalTurn<'a> {
    let source = match wire_role {
        "assistant" => BubbleSource::AssistantAuthored,
        "system" => BubbleSource::SystemEvent,
        _ => BubbleSource::UserAuthored,
    };
    let valid_quotes: Vec<&'a ReplyQuoteInput> = turn
        .reply_quotes
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter(|q| {
            let off = q.after_bytes as usize;
            off <= turn.content.len() && turn.content.is_char_boundary(off)
        })
        .collect();
    let targets = valid_reply_targets(turn);
    let mut bubbles = Vec::new();
    let mut used_quotes = vec![false; valid_quotes.len()];

    if let Some(times) = valid_message_times(turn) {
        let mut cursor = 0usize;
        for time in times {
            let end = time.after_bytes as usize;
            let raw_slice = &turn.content[cursor..end];
            let pure = if cursor > 0 {
                strip_single_leading_newline(raw_slice)
            } else {
                raw_slice
            };
            let sent_at = parse_message_time(time.sent_at.as_deref());
            let local_hhmm = sent_at.map(|t| t.format("%H:%M").to_string());
            let quote = valid_quotes.iter().enumerate().find_map(|(qi, q)| {
                (!used_quotes[qi] && q.after_bytes as usize == end).then(|| {
                    used_quotes[qi] = true;
                    legacy_quote(q)
                })
            });
            let matching_target = targets
                .iter()
                .copied()
                .find(|t| {
                    t.after_bytes as usize == end
                        && !t.message_id.is_empty()
                        && t.photo_index.is_none()
                })
                .or_else(|| {
                    pure.trim().is_empty().then(|| {
                        targets
                            .iter()
                            .copied()
                            .find(|t| {
                                t.after_bytes as usize == end
                                    && !t.message_id.is_empty()
                                    && t.photo_index.is_some()
                            })
                    })?
                });
            bubbles.push(CanonicalBubble {
                message_id: matching_target.map(|t| t.message_id.as_str()),
                source,
                kind: BubbleKind::Normal,
                sender_name: None,
                addressed_names: Vec::new(),
                is_mention_all: false,
                batch_id: None,
                is_current_turn: false,
                pure_text: Cow::Borrowed(pure),
                sent_at,
                local_date: None,
                local_hhmm,
                reply_quote: quote,
                images: Vec::new(),
                sticker_caption: None,
                photo_caption: None,
                has_snapshot: false,
                has_unencoded_photo: false,
                recalled_text: None,
                photo_index_override: matching_target.and_then(|t| t.photo_index),
            });
            cursor = end;
        }
        // Preserve any valid quote whose offset fell strictly inside a timed bubble.
        for (qi, q) in valid_quotes.iter().enumerate() {
            if !used_quotes[qi] {
                if let Some(last) = bubbles.last_mut().filter(|b| b.reply_quote.is_none()) {
                    last.reply_quote = Some(legacy_quote(q));
                    used_quotes[qi] = true;
                }
            }
        }
    } else if !targets.is_empty() {
        let mut cursor = 0usize;
        for target in targets {
            let end = target.after_bytes as usize;
            let is_photo_only = target.photo_index.is_some();
            let raw_slice = if is_photo_only {
                ""
            } else {
                &turn.content[cursor..end]
            };
            let pure = if !is_photo_only && cursor > 0 {
                strip_single_leading_newline(raw_slice)
            } else {
                raw_slice
            };
            let quote = valid_quotes.iter().enumerate().find_map(|(qi, q)| {
                (!used_quotes[qi] && !is_photo_only && q.after_bytes as usize == end).then(|| {
                    used_quotes[qi] = true;
                    legacy_quote(q)
                })
            });
            bubbles.push(CanonicalBubble {
                message_id: (!target.message_id.is_empty()).then_some(target.message_id.as_str()),
                source,
                kind: BubbleKind::Normal,
                sender_name: None,
                addressed_names: Vec::new(),
                is_mention_all: false,
                batch_id: None,
                is_current_turn: false,
                pure_text: Cow::Borrowed(pure),
                sent_at: None,
                local_date: None,
                local_hhmm: None,
                reply_quote: quote,
                images: Vec::new(),
                sticker_caption: None,
                photo_caption: None,
                has_snapshot: false,
                has_unencoded_photo: false,
                recalled_text: None,
                photo_index_override: target.photo_index,
            });
            if !is_photo_only {
                cursor = end;
            }
        }
        if cursor < turn.content.len() {
            let raw_slice = &turn.content[cursor..];
            let pure = if cursor > 0 {
                strip_single_leading_newline(raw_slice)
            } else {
                raw_slice
            };
            let quote = valid_quotes.iter().enumerate().find_map(|(qi, q)| {
                (!used_quotes[qi] && q.after_bytes as usize == turn.content.len()).then(|| {
                    used_quotes[qi] = true;
                    legacy_quote(q)
                })
            });
            bubbles.push(CanonicalBubble {
                message_id: None,
                source,
                kind: BubbleKind::Normal,
                sender_name: None,
                addressed_names: Vec::new(),
                is_mention_all: false,
                batch_id: None,
                is_current_turn: false,
                pure_text: Cow::Borrowed(pure),
                sent_at: None,
                local_date: None,
                local_hhmm: None,
                reply_quote: quote,
                images: Vec::new(),
                sticker_caption: None,
                photo_caption: None,
                has_snapshot: false,
                has_unencoded_photo: false,
                recalled_text: None,
                photo_index_override: None,
            });
        }
    } else if !valid_quotes.is_empty() {
        let mut boundaries: Vec<usize> = valid_quotes
            .iter()
            .map(|q| q.after_bytes as usize)
            .collect();
        boundaries.sort_unstable();
        boundaries.dedup();
        let mut cursor = 0usize;
        for end in boundaries {
            let raw_slice = &turn.content[cursor..end];
            let pure = if cursor > 0 {
                strip_single_leading_newline(raw_slice)
            } else {
                raw_slice
            };
            let quote = valid_quotes.iter().enumerate().find_map(|(qi, q)| {
                (!used_quotes[qi] && q.after_bytes as usize == end).then(|| {
                    used_quotes[qi] = true;
                    legacy_quote(q)
                })
            });
            bubbles.push(CanonicalBubble {
                message_id: None,
                source,
                kind: BubbleKind::Normal,
                sender_name: None,
                addressed_names: Vec::new(),
                is_mention_all: false,
                batch_id: None,
                is_current_turn: false,
                pure_text: Cow::Borrowed(pure),
                sent_at: None,
                local_date: None,
                local_hhmm: None,
                reply_quote: quote,
                images: Vec::new(),
                sticker_caption: None,
                photo_caption: None,
                has_snapshot: false,
                has_unencoded_photo: false,
                recalled_text: None,
                photo_index_override: None,
            });
            cursor = end;
        }
        if cursor < turn.content.len() {
            let pure = if cursor > 0 {
                strip_single_leading_newline(&turn.content[cursor..])
            } else {
                &turn.content[cursor..]
            };
            bubbles.push(CanonicalBubble {
                message_id: None,
                source,
                kind: BubbleKind::Normal,
                sender_name: None,
                addressed_names: Vec::new(),
                is_mention_all: false,
                batch_id: None,
                is_current_turn: false,
                pure_text: Cow::Borrowed(pure),
                sent_at: None,
                local_date: None,
                local_hhmm: None,
                reply_quote: None,
                images: Vec::new(),
                sticker_caption: None,
                photo_caption: None,
                has_snapshot: false,
                has_unencoded_photo: false,
                recalled_text: None,
                photo_index_override: None,
            });
        }
    } else if !turn.content.is_empty() || !turn.images.is_empty() {
        bubbles.push(CanonicalBubble {
            message_id: None,
            source,
            kind: BubbleKind::Normal,
            sender_name: None,
            addressed_names: Vec::new(),
            is_mention_all: false,
            batch_id: None,
            is_current_turn: false,
            pure_text: Cow::Borrowed(turn.content.as_str()),
            sent_at: None,
            local_date: None,
            local_hhmm: None,
            reply_quote: None,
            images: Vec::new(),
            sticker_caption: None,
            photo_caption: None,
            has_snapshot: false,
            has_unencoded_photo: false,
            recalled_text: None,
            photo_index_override: None,
        });
    }

    CanonicalTurn {
        wire_role,
        bubbles,
        fallback_images: Vec::new(),
        is_legacy: true,
        legacy_images: &turn.images,
    }
}

/// Detects whether the final `user` turn mixes earlier/unanswered (or peer) bubbles
/// with `is_current_turn == true` bubbles. Returns `None` on normal alternating turns
/// so Prompt Cache and token budget stay untouched.
pub(crate) fn detect_mixed_tail(turns: &[CanonicalTurn<'_>]) -> Option<CurrentTurnBoundary> {
    let last = turns.last().filter(|t| t.wire_role == "user")?;
    let mut earlier_count = 0usize;
    let mut new_messages = Vec::new();
    for bubble in &last.bubbles {
        if bubble.kind == BubbleKind::SyntheticTrigger || bubble.is_empty_for_wire(last.wire_role) {
            continue;
        }
        if bubble.is_current_turn {
            let summary = bubble.boundary_summary();
            if !summary.is_empty() {
                new_messages.push(summary);
            }
        } else {
            earlier_count += 1;
        }
    }
    (earlier_count > 0 && !new_messages.is_empty()).then_some(CurrentTurnBoundary {
        earlier_count,
        new_messages,
    })
}

/// Counts logical bubbles in a turn for `window.rs` block alignment and capacity budgeting.
pub(crate) fn bubble_count(turn: &ChatTurnInput) -> usize {
    if let Some(bubbles) = &turn.bubbles {
        bubbles.len().max(1)
    } else {
        turn.message_times.as_ref().map_or(1, |v| v.len().max(1))
    }
}

pub(crate) fn turn_images<'a>(
    turn: &'a ChatTurnInput,
) -> impl Iterator<Item = &'a ChatImageInput> + 'a {
    turn.images
        .iter()
        .chain(turn.bubbles.iter().flatten().flat_map(|b| b.images.iter()))
}

pub(crate) fn turn_images_mut<'a>(
    turn: &'a mut ChatTurnInput,
) -> impl Iterator<Item = &'a mut ChatImageInput> + 'a {
    turn.images.iter_mut().chain(
        turn.bubbles
            .iter_mut()
            .flatten()
            .flat_map(|b| b.images.iter_mut()),
    )
}

pub(crate) fn turn_image_count(turn: &ChatTurnInput) -> usize {
    turn.images.len()
        + turn
            .bubbles
            .as_deref()
            .map_or(0, |items| items.iter().map(|b| b.images.len()).sum())
}

pub(crate) fn turn_has_images(turn: &ChatTurnInput) -> bool {
    !turn.images.is_empty()
        || turn
            .bubbles
            .as_deref()
            .is_some_and(|items| items.iter().any(|b| !b.images.is_empty()))
}

pub(crate) fn turn_has_stickers(turn: &ChatTurnInput) -> bool {
    turn_images(turn).any(|img| img.is_sticker == Some(true))
}

pub(crate) fn strip_turn_stickers(turn: &mut ChatTurnInput) {
    turn.images.retain(|img| img.is_sticker != Some(true));
    if let Some(bubbles) = &mut turn.bubbles {
        for bubble in bubbles {
            bubble.images.retain(|img| img.is_sticker != Some(true));
        }
    }
}

pub(crate) fn clear_turn_images(turn: &mut ChatTurnInput) {
    turn.images.clear();
    if let Some(bubbles) = &mut turn.bubbles {
        for bubble in bubbles {
            bubble.images.clear();
        }
    }
}

pub(crate) fn turn_has_content(turn: &ChatTurnInput) -> bool {
    if !turn.content.trim().is_empty() || !turn.images.is_empty() {
        return true;
    }
    turn.bubbles.as_deref().is_some_and(|items| {
        items.iter().any(|b| {
            !b.text.trim().is_empty()
                || !b.images.is_empty()
                || b.sticker_caption.is_some()
                || b.photo_caption.is_some()
                || b.has_snapshot
                || b.has_unencoded_photo
                || b.reply_quote.is_some()
                || b.kind == ChatBubbleKind::Recalled
        })
    })
}

/// Checks whether a DM turn renders any non-empty content on the wire.
/// Unlike group chat, recalled DM user bubbles emit an empty string and must not
/// survive as empty turns after sanitization.
pub(crate) fn turn_has_wire_content(turn: &ChatTurnInput) -> bool {
    if !turn.content.trim().is_empty() || !turn.images.is_empty() {
        return true;
    }
    turn.bubbles.as_deref().is_some_and(|items| {
        items.iter().any(|b| match b.kind {
            ChatBubbleKind::Recalled => {
                turn.role == "assistant" && !b.text.trim().is_empty()
            }
            _ => {
                !b.text.trim().is_empty()
                    || !b.images.is_empty()
                    || b.sticker_caption.is_some()
                    || b.photo_caption.is_some()
                    || b.has_snapshot
                    || b.has_unencoded_photo
                    || b.reply_quote.is_some()
            }
        })
    })
}

/// Coalesces adjacent same-role turns produced when an intervening empty turn is
/// dropped before wire rendering. Preserves structured bubbles and `is_current_turn`.
pub(crate) fn coalesce_adjacent_turns(turns: Vec<ChatTurnInput>) -> Vec<ChatTurnInput> {
    let mut merged: Vec<ChatTurnInput> = Vec::with_capacity(turns.len());
    for mut turn in turns {
        if let Some(prev) = merged.last_mut().filter(|p| p.role == turn.role) {
            let prev_plain_legacy = prev.bubbles.is_none()
                && prev.reply_quotes.is_none()
                && prev.reply_targets.is_none()
                && prev.message_times.is_none();
            let curr_plain_legacy = turn.bubbles.is_none()
                && turn.reply_quotes.is_none()
                && turn.reply_targets.is_none()
                && turn.message_times.is_none();
            match (&mut prev.bubbles, &mut turn.bubbles) {
                (Some(prev_bubbles), Some(curr_bubbles)) => {
                    prev_bubbles.append(curr_bubbles);
                    continue;
                }
                (None, None) if prev_plain_legacy && curr_plain_legacy => {
                    if !prev.content.is_empty() && !turn.content.is_empty() {
                        prev.content.push('\n');
                    }
                    prev.content.push_str(&turn.content);
                    prev.images.append(&mut turn.images);
                    continue;
                }
                _ => {}
            }
        }
        merged.push(turn);
    }
    merged
}

/// Extracts pure authored text across a turn without rendering decorators.
pub(crate) fn turn_plain_text(turn: &ChatTurnInput) -> Cow<'_, str> {
    if let Some(bubbles) = &turn.bubbles {
        let texts: Vec<&str> = bubbles
            .iter()
            .filter(|b| {
                !matches!(
                    b.kind,
                    ChatBubbleKind::SyntheticTrigger
                        | ChatBubbleKind::SystemEvent
                        | ChatBubbleKind::Recalled
                )
            })
            .map(|b| b.text.trim())
            .filter(|s| !s.is_empty())
            .collect();
        return match texts.as_slice() {
            [] => Cow::Borrowed(""),
            [only] => Cow::Borrowed(only),
            many => Cow::Owned(many.join("\n")),
        };
    }
    Cow::Borrowed(turn.content.as_str())
}

/// Extracts pure authored text of `is_current_turn == true` `UserAuthored` bubbles in the
/// final user turn. Returns `None` for legacy turns or when no bubble is marked current.
pub(crate) fn current_turn_user_text(turns: &[CanonicalTurn<'_>]) -> Option<String> {
    let last = turns.last().filter(|t| t.wire_role == "user" && !t.is_legacy)?;
    if !last.bubbles.iter().any(|b| b.is_current_turn) {
        return None;
    }
    let lines: Vec<&str> = last
        .bubbles
        .iter()
        .filter(|b| b.is_current_turn && b.source.is_human_authored())
        .map(|b| b.pure_text.trim())
        .filter(|s| !s.is_empty())
        .collect();
    Some(lines.join("\n"))
}

/// Builds a sticker-suggestion cue containing pure text plus sticker captions for the
/// current user batch (or last user turn for legacy input).
pub(crate) fn current_sticker_cue(turns: &[CanonicalTurn<'_>]) -> Option<String> {
    let last = turns.last().filter(|t| t.wire_role == "user" && !t.is_legacy)?;
    let has_marked = last.bubbles.iter().any(|b| b.is_current_turn);
    let mut parts = Vec::new();
    for b in &last.bubbles {
        if has_marked && !b.is_current_turn {
            continue;
        }
        if !b.source.is_human_authored() {
            continue;
        }
        let text = b.pure_text.trim();
        if !text.is_empty() {
            parts.push(text.to_owned());
        }
        if let Some(cap) = b.sticker_caption.as_deref() {
            parts.push(format_sticker_caption(cap));
        }
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// Finds the latest human-authored non-synthetic user utterance across canonical turns.
pub(crate) fn last_human_user_text<'a>(turns: &'a [CanonicalTurn<'a>]) -> Option<Cow<'a, str>> {
    for turn in turns.iter().rev() {
        if turn.wire_role != "user" {
            continue;
        }
        if turn.is_legacy {
            let text = turn
                .bubbles
                .iter()
                .rev()
                .map(|b| b.pure_text.trim())
                .find(|s| !s.is_empty());
            if let Some(text) = text {
                return Some(Cow::Borrowed(text));
            }
            continue;
        }
        for bubble in turn.bubbles.iter().rev() {
            if bubble.source.is_human_authored() && bubble.kind != BubbleKind::Recalled {
                let text = bubble.pure_text.trim();
                if !text.is_empty() {
                    return Some(Cow::Borrowed(text));
                }
            }
        }
    }
    None
}

/// Returns the last dated non-synthetic bubble timestamp in a turn (for voice call gaps).
pub(crate) fn last_bubble_time(turn: &ChatTurnInput) -> Option<MessageTime> {
    if let Some(bubbles) = &turn.bubbles {
        return bubbles
            .iter()
            .rev()
            .filter(|b| b.kind != ChatBubbleKind::SyntheticTrigger)
            .find_map(|b| parse_message_time(b.sent_at.as_deref()));
    }
    parse_message_time(turn.message_times.as_ref()?.last()?.sent_at.as_deref())
}

/// Extracts up to `limit` newest human-authored (`UserAuthored`) pure-text bubbles with timestamps
/// for memory recall, excluding `SystemEvent`, `SyntheticTrigger`, `PeerAuthored`, and `Recalled`.
pub(crate) fn recent_user_messages<'a>(
    turns: &'a [CanonicalTurn<'a>],
    limit: usize,
) -> Vec<(&'a str, Option<MessageTime>)> {
    let mut messages = Vec::with_capacity(limit);
    if turns.last().is_none_or(|turn| {
        turn.wire_role != "user"
            || (!turn.is_legacy
                && turn
                    .bubbles
                    .iter()
                    .all(|b| b.kind == BubbleKind::SyntheticTrigger))
    }) {
        return messages;
    }
    for turn in turns.iter().rev().filter(|turn| turn.wire_role == "user") {
        if messages.len() >= limit {
            break;
        }
        for bubble in turn.bubbles.iter().rev() {
            if messages.len() >= limit {
                break;
            }
            if !bubble.source.is_human_authored() || bubble.kind == BubbleKind::Recalled {
                continue;
            }
            if let Cow::Borrowed(raw) = bubble.pure_text {
                let text = raw.trim();
                if !text.is_empty() {
                    messages.push((text, bubble.sent_at));
                }
            }
        }
    }
    messages
}

/// Convenience builder for synthetic trigger turns (e.g. voice call connected event or
/// group continuation anchors) that must never enter memory, search, quotes, or image attachment.
pub(crate) fn synthetic_trigger_turn(text: &str) -> ChatTurnInput {
    ChatTurnInput {
        role: "user".into(),
        content: text.to_owned(),
        images: Vec::new(),
        reply_quotes: None,
        reply_targets: None,
        message_times: None,
        bubbles: Some(vec![ChatBubbleInput {
            text: text.to_owned(),
            kind: ChatBubbleKind::SyntheticTrigger,
            ..Default::default()
        }]),
    }
}

/// Convenience builder for a group chat bubble with separated speaker, addressing, quote, and time metadata.
#[allow(clippy::too_many_arguments)]
pub(crate) fn group_bubble_input(
    message_id: Option<String>,
    text: String,
    kind: ChatBubbleKind,
    sender_name: Option<String>,
    is_peer: bool,
    addressed_names: Option<Vec<String>>,
    is_mention_all: bool,
    sent_at: Option<String>,
    local_date: Option<String>,
    local_hhmm: Option<String>,
    reply_quote: Option<ReplyQuoteInput>,
    sticker_caption: Option<String>,
    photo_caption: Option<String>,
    has_unencoded_photo: bool,
    is_current_turn: bool,
) -> ChatBubbleInput {
    ChatBubbleInput {
        text,
        message_id,
        sent_at,
        kind,
        batch_id: None,
        is_current_turn,
        images: Vec::new(),
        reply_quote,
        sticker_caption,
        photo_caption,
        has_snapshot: false,
        has_unencoded_photo,
        sender_name,
        is_peer: is_peer.then_some(true),
        addressed_names,
        is_mention_all,
        local_date,
        local_hhmm,
    }
}

pub(crate) fn format_sticker_caption(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "[表情包]".to_owned()
    } else if trimmed.starts_with("[表情包") && trimmed.ends_with(']') {
        trimmed.to_owned()
    } else {
        format!("[表情包: {trimmed}]")
    }
}

pub(crate) fn format_photo_caption(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "[图片]".to_owned()
    } else if trimmed.starts_with("[图片") && trimmed.ends_with(']') {
        trimmed.to_owned()
    } else {
        format!("[图片: {trimmed}]")
    }
}

fn inline_clean(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn bounded_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

pub(crate) fn format_quote_note(quote: &CanonicalQuote<'_>) -> String {
    let (source, visible) = match quote.source {
        ReplyQuoteSource::User => ("user", true),
        ReplyQuoteSource::Assistant => ("assistant", true),
        ReplyQuoteSource::Recalled => ("recalled", false),
        ReplyQuoteSource::Unavailable => ("unavailable", false),
    };
    let payload = if visible {
        let text = super::directives::strip_request_context(&quote.text);
        let text: String = text.trim().chars().take(MAX_QUOTE_CHARS).collect();
        serde_json::json!({"source": source, "text": text, "images": quote.image_count})
    } else {
        serde_json::json!({"source": source})
    };
    let payload = payload
        .to_string()
        .replace('[', r"\u005b")
        .replace(']', r"\u005d");
    format!("[[{QUOTE_TAG}:{payload}]]")
}

pub(crate) fn format_group_quote_prefix(quote: &CanonicalQuote<'_>) -> String {
    let who = inline_clean(quote.speaker_name.as_deref().unwrap_or_default())
        .replace(['[', ']', '|'], "");
    let excerpt = if quote.source == ReplyQuoteSource::Recalled {
        "已撤回".to_owned()
    } else {
        bounded_chars(&inline_clean(&quote.text), 60).replace('"', "”")
    };
    format!("[回复 {who}: \"{excerpt}\"] ")
}

/// Renders one bubble's wire text body (without cross-bubble time/separator annotations).
pub(crate) fn render_bubble_body(
    bubble: &CanonicalBubble<'_>,
    wire_role: &str,
    is_legacy: bool,
) -> String {
    if is_legacy {
        return bubble.pure_text.as_ref().to_owned();
    }
    if bubble.kind == BubbleKind::SyntheticTrigger {
        return bubble.pure_text.as_ref().to_owned();
    }
    if bubble.kind == BubbleKind::Recalled {
        return if bubble.is_group() {
            "［已撤回一条消息］".to_owned()
        } else if wire_role == "assistant" {
            bubble
                .recalled_text
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| format!("{}{}", recall::HISTORY_NOTE, s.replace('\n', " ")))
                .unwrap_or_default()
        } else {
            String::new()
        };
    }
    let mut lines = Vec::new();
    let text = bubble.pure_text.trim();
    if bubble.is_group() {
        if !text.is_empty() {
            lines.push(text.to_owned());
        }
        if let Some(cap) = bubble.sticker_caption.as_deref() {
            lines.push(format_sticker_caption(cap));
        }
        if let Some(cap) = bubble.photo_caption.as_deref() {
            lines.push(format_photo_caption(cap));
        } else if bubble.images.is_empty() && bubble.has_unencoded_photo {
            lines.push("[图片]".to_owned());
        }
        if bubble.has_snapshot {
            lines.push("[聊天截图]".to_owned());
        }
        return lines.join("\n");
    }
    let has_encoded_photo = bubble.images.iter().any(|img| img.is_sticker != Some(true));
    // DM compact natural format
    if bubble.kind == BubbleKind::SystemEvent {
        if !text.is_empty() {
            lines.push(format!("（初遇时：{text}）"));
        }
    } else if !text.is_empty() {
        let decorated = match (wire_role, bubble.kind) {
            ("user", BubbleKind::Voice) => format!("[语音] {text}"),
            (_, BubbleKind::Call) => format!("[通话] {text}"),
            _ => text.to_owned(),
        };
        lines.push(decorated);
    } else if bubble.has_unencoded_photo && !has_encoded_photo {
        lines.push(if wire_role == "user" {
            "（分享了一张图片）".to_owned()
        } else {
            "（发出了一张图片）".to_owned()
        });
    }
    if bubble.has_snapshot {
        lines.push("[聊天截图]".to_owned());
    }
    if let Some(cap) = bubble.sticker_caption.as_deref() {
        lines.push(format_sticker_caption(cap));
    }
    lines.join("\n")
}

pub(crate) fn render_group_labeled_line<'a>(
    bubble: &CanonicalBubble<'a>,
    wire_role: &str,
    body: String,
    labeled_group_date: &mut Option<&'a str>,
) -> String {
    if bubble.kind == BubbleKind::SyntheticTrigger || wire_role == "assistant" {
        return body;
    }
    let with_quote = match &bubble.reply_quote {
        Some(q) if bubble.kind != BubbleKind::Recalled => {
            format!("{}{body}", format_group_quote_prefix(q))
        }
        _ => body,
    };
    let hhmm = bubble
        .local_hhmm
        .as_deref()
        .unwrap_or_default();
    let date = bubble.local_date;
    if bubble.kind == BubbleKind::SystemEvent {
        return match (date, hhmm.is_empty()) {
            (Some(d), false) => format!("[群动态 | {d} {hhmm}]: {with_quote}"),
            (Some(d), true) => format!("[群动态 | {d}]: {with_quote}"),
            _ => format!("[群动态]: {with_quote}"),
        };
    }
    let speaker = inline_clean(bubble.sender_name.as_deref().unwrap_or_default())
        .replace(['[', ']', '|'], "");
    let include_date = date.is_some_and(|d| labeled_group_date.replace(d) != Some(d));
    match (date, include_date) {
        (Some(d), true) => format!("[{d} {hhmm} | {speaker}]: {with_quote}"),
        _ => format!("[{hhmm} | {speaker}]: {with_quote}"),
    }
}

pub(crate) fn needs_bubble_boundary(turn: &CanonicalTurn<'_>) -> bool {
    if turn.bubbles.len() < 2 {
        return false;
    }
    let mut non_empty = 0usize;
    let mut has_multiline = false;
    for b in &turn.bubbles {
        if b.is_group() || b.kind == BubbleKind::SyntheticTrigger {
            return false;
        }
        let body = render_bubble_body(b, turn.wire_role, turn.is_legacy);
        if !body.trim().is_empty() {
            non_empty += 1;
            if body.contains('\n') {
                has_multiline = true;
            }
        }
    }
    non_empty >= 2 && has_multiline
}

/// Computes the optional boundary/time annotation preceding a DM bubble.
pub(crate) fn dm_bubble_prefix_note(
    bubble: &CanonicalBubble<'_>,
    prev_bubble: Option<&CanonicalBubble<'_>>,
    previous_time: &mut Option<MessageTime>,
    needs_boundary: bool,
) -> Option<String> {
    if bubble.is_group() || bubble.kind == BubbleKind::SyntheticTrigger {
        return None;
    }
    let gap = MessageGap::between(*previous_time, bubble.sent_at);
    if bubble.sent_at.is_some() {
        *previous_time = bubble.sent_at;
    }
    if let Some(gap) = gap.filter(|g| g.is_break(CHAT_SEPARATOR_GAP)) {
        return Some(history_time_note(gap.current));
    }
    if needs_boundary && prev_bubble.is_some_and(|p| p.images.is_empty()) {
        if let Some(prev) = prev_bubble {
            let prev_non_empty = !prev.pure_text.trim().is_empty()
                || prev.sticker_caption.is_some()
                || prev.has_snapshot
                || prev.has_unencoded_photo;
            let curr_non_empty = !bubble.pure_text.trim().is_empty()
                || bubble.sticker_caption.is_some()
                || bubble.has_snapshot
                || bubble.has_unencoded_photo;
            if prev_non_empty && curr_non_empty && prev.reply_quote.is_none() {
                return Some(BUBBLE_SEPARATOR.to_owned());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;
