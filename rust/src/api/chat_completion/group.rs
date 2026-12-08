//! Reuse the chat wire protocols and silent directives. Group memory is supplied
//! in the request tail by the group engine.
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex, Weak};

use ring::digest::{digest, SHA256};
use tokio::sync::Mutex as AsyncMutex;
use zeroize::Zeroizing;

use super::{
    complete_routed, directives, parse_model_reply, sanitize_chat_turn, search_grounding,
    segmentation, ChatTurnInput, ImageGenDirectiveDto, SearchTarget,
};
use crate::api::provider_config::{
    normalize_and_validate_endpoint, sanitize_model_id, text_request_config, ApiProtocol,
    ReasoningEffort,
};
use crate::memory::{DialogueContext, MemorySearch};

type ProviderKey = (String, [u8; 32]);
type ProviderQueues = HashMap<ProviderKey, Weak<AsyncMutex<()>>>;
static PROVIDER_QUEUES: LazyLock<Mutex<ProviderQueues>> = LazyLock::new(Default::default);

pub(crate) struct GroupProvider {
    protocol: ApiProtocol,
    endpoint: String,
    model: String,
    secret: Zeroizing<String>,
    effort: ReasoningEffort,
}

impl GroupProvider {
    pub(crate) fn configured(card: &str) -> Option<Self> {
        let (config, secret) = text_request_config(Some(card), None)?;
        Self::new(
            config.protocol,
            config.base_url,
            &config.primary_model,
            secret,
            config.reasoning_effort,
        )
    }

    pub(crate) fn new(
        protocol: ApiProtocol,
        url: String,
        model: &str,
        secret: Zeroizing<String>,
        effort: ReasoningEffort,
    ) -> Option<Self> {
        let model = sanitize_model_id(model);
        if model.is_empty() || secret.trim().is_empty() {
            return None;
        }
        let endpoint = normalize_and_validate_endpoint(protocol, url);
        if !endpoint.is_valid {
            return None;
        }
        Some(Self {
            protocol,
            endpoint: endpoint.chat_endpoint,
            model,
            secret,
            effort,
        })
    }

    fn model(&self, effort: ReasoningEffort) -> super::protocol::ChatModel<'_> {
        super::protocol::ChatModel {
            protocol: self.protocol,
            endpoint: &self.endpoint,
            model: &self.model,
            secret: &self.secret,
            effort,
            local_time: None,
            reply_targets: None,
        }
    }

    fn queue(&self) -> Arc<AsyncMutex<()>> {
        // Same normalized chat endpoint and secret share a queue across groups,
        // even when the selected model or per-role reasoning settings differ.
        let hash = digest(&SHA256, self.secret.as_bytes());
        let key = (
            self.endpoint.clone(),
            hash.as_ref().try_into().expect("SHA-256 length"),
        );
        let mut queues = PROVIDER_QUEUES.lock().expect("group provider queues");
        if let Some(queue) = queues.get(&key).and_then(Weak::upgrade) {
            return queue;
        }
        queues.retain(|_, queue| queue.strong_count() > 0);
        let queue = Arc::new(AsyncMutex::new(()));
        queues.insert(key, Arc::downgrade(&queue));
        queue
    }

    pub(crate) async fn direct(&self, system: &str, input: &str) -> Option<String> {
        let queue = self.queue();
        let _slot = queue.lock().await;
        self.model(ReasoningEffort::Off)
            .complete_group_director(system, input)
            .await
    }

    pub(crate) async fn reply(
        &self,
        system: &str,
        mut turns: Vec<ChatTurnInput>,
        tail: &str,
        user_turns: &[ChatTurnInput],
    ) -> Option<String> {
        if let Some(last) = turns.pop() {
            turns.push(sanitize_chat_turn(last));
        }
        let queue = self.queue();
        let queue = &queue;
        let model = &self.model(self.effort);
        let turns = &turns;
        let current = user_turns.last().map_or("", |turn| turn.content.as_str());
        let memory = DialogueContext::default();
        let (result, _) = complete_routed(
            search_grounding::plan(user_turns, current),
            Some(tail.to_owned()),
            current.is_ascii(),
            Some(|raw: &str| search_grounding::from_directive(raw, current, user_turns, &memory)),
            None::<fn(MemorySearch) -> std::future::Ready<Option<Vec<String>>>>,
            |note: Option<String>| async move {
                let _slot = queue.lock().await;
                model.complete_group_chat(system, turns, note.as_deref().unwrap_or(tail)).await
            },
            SearchTarget::run,
        ).await;
        result.ok().map(|(_, output)| output)
    }

    pub(crate) async fn proactive_reply(
        &self, system: &str, turns: &[ChatTurnInput], tail: &str,
    ) -> Option<String> {
        // A background wave has no human query authorizing W1 search.
        let queue = self.queue();
        let _slot = queue.lock().await;
        self.model(self.effort).complete_group_chat(system, turns, tail).await.ok().map(|(_, text)| text)
    }
}

pub(crate) fn group_reaction_emoji(value: &str) -> bool {
    directives::valid_reaction_emoji(value)
}

pub(crate) struct GroupDraft(directives::ParsedSilentDirectives);

pub(crate) enum GroupPieceKind {
    Text,
    Sticker,
    Image(ImageGenDirectiveDto),
}

pub(crate) struct GroupPiece {
    pub content: String,
    pub reply_to: Option<String>,
    pub kind: GroupPieceKind,
    pub recalled: bool,
}

impl GroupPiece {
    pub(crate) fn is_sticker(&self) -> bool {
        matches!(self.kind, GroupPieceKind::Sticker)
    }

    pub(crate) fn is_text(&self) -> bool {
        matches!(self.kind, GroupPieceKind::Text)
    }
}

pub(crate) fn pace_group_bubbles(
    pieces: &mut Vec<GroupPiece>,
    budget: usize,
    mention_ranges: impl Fn(&str) -> Vec<Range<usize>>,
) {
    while pieces.len() > budget {
        // Keep authored order and leave media and explicit quotes at their
        // original boundaries. Coalesce the trailing beats first.
        let adjacent_text = pieces.windows(2).rposition(|pair| {
            pair[0].is_text()
                && pair[1].is_text()
                && !pair[0].recalled
                && !pair[1].recalled
                && pair[1].reply_to.is_none()
        });
        if let Some(index) = adjacent_text {
            let trailing = pieces.remove(index + 1);
            join_group_text(&mut pieces[index].content, &trailing.content);
        } else if let Some(index) = pieces.iter().position(|piece| piece.recalled) {
            // A transient draft can yield its slot to the actual correction.
            pieces.remove(index);
        } else {
            break;
        }
    }

    while pieces.len() < budget {
        let split = pieces
            .iter()
            .enumerate()
            .filter(|(_, piece)| piece.is_text() && !piece.recalled)
            .filter_map(|(index, piece)| {
                let cut = segmentation::group_clause_cut(&piece.content, &mention_ranges)?;
                Some((index, cut, piece.content.chars().count()))
            })
            .max_by_key(|&(_, _, length)| length);
        let Some((index, cut, _)) = split else {
            break;
        };
        let tail = pieces[index].content.split_off(cut);
        pieces.insert(
            index + 1,
            GroupPiece {
                content: tail.trim_start().to_owned(),
                reply_to: None,
                kind: GroupPieceKind::Text,
                recalled: false,
            },
        );
    }
}

fn join_group_text(head: &mut String, tail: &str) {
    let cjk = |ch: char| ('\u{3400}'..='\u{9fff}').contains(&ch);
    let before = head.chars().next_back().expect("nonempty text bubble");
    let after = tail.chars().next().expect("nonempty text bubble");
    if segmentation::preserves_layout(head) || segmentation::preserves_layout(tail) {
        head.push('\n');
    } else if !before.is_whitespace() && !after.is_whitespace()
        && !"，、。？！…；：".contains(before) && !"，、。？！…；：,.!?;:".contains(after)
    {
        head.push(if cjk(before) && cjk(after) { '，' } else { ' ' });
    }
    head.push_str(tail);
}

pub(crate) fn group_directive_draft(raw: &str) -> GroupDraft {
    GroupDraft(parse_model_reply(raw))
}

impl GroupDraft {
    pub(crate) fn rhythm(&self) -> super::ReplyTypingRhythm {
        self.0.typing_rhythm
    }

    pub(crate) fn sticker_keyword(&self) -> Option<&str> {
        self.0.sticker_keyword.as_deref()
    }

    pub(crate) fn reaction(&self, quote_ids: &[String]) -> Option<(String, Option<String>)> {
        let emoji = self.0.reaction_emoji.clone()?;
        let target = self.0.reaction_quote_slot.and_then(|slot| quote_ids.get(slot.checked_sub(1)?)).cloned();
        Some((emoji, target))
    }

    pub(crate) fn pieces(
        self,
        sticker: bool,
        image_allowed: bool,
        quote_ids: &[String],
        recall_allowed: bool,
    ) -> Vec<GroupPiece> {
        let parsed = self.0;
        let kind = if sticker {
            Some(GroupPieceKind::Sticker)
        } else {
            parsed.image_gen_request.filter(|_| image_allowed).map(GroupPieceKind::Image)
        };
        let result = segmentation::ReplyPlan::authored(
            parsed.visible,
            parsed.post_image,
            parsed.image_quote_slot,
            kind.is_some(),
            parsed.recall.filter(|_| recall_allowed),
        )
        .finish_with(|slot| quote_ids.get(slot.checked_sub(1)?).map(String::as_str));
        let quote = |index| {
            result
                .segment_quotes
                .iter()
                .find(|quote| quote.segment_index.map(|index| index as usize) == index)
                .map(|quote| quote.message_id.clone())
        };
        let mut media = kind.map(|kind| GroupPiece {
            content: String::new(),
            reply_to: quote(None),
            kind,
            recalled: false,
        });
        let count = result.segments.len();
        let mut pieces = Vec::new();
        for (index, content) in result
            .segments
            .into_iter()
            .chain(result.post_image_segments)
            .enumerate()
        {
            if index == count {
                pieces.extend(media.take());
            }
            if let Some(recall) = result
                .recall_directive
                .as_ref()
                .filter(|recall| recall.preceding_segments as usize == index)
            {
                pieces.push(GroupPiece {
                    content: recall.draft.clone(),
                    reply_to: None,
                    kind: GroupPieceKind::Text,
                    recalled: true,
                });
            }
            pieces.push(GroupPiece {
                content,
                reply_to: quote(Some(index)),
                kind: GroupPieceKind::Text,
                recalled: false,
            });
        }
        pieces.extend(media);
        pieces
    }

    /// Scheduled background waves reserve one message per speaker.
    pub(crate) fn proactive_piece(self, sticker: bool, quote_ids: &[String]) -> Option<GroupPiece> {
        let mut piece = self
            .pieces(sticker, false, quote_ids, false)
            .into_iter()
            .find(|piece| piece.is_sticker() == sticker)?;
        shorten_brief_reply(&mut piece.content);
        Some(piece)
    }
}

fn shorten_brief_reply(text: &mut String) {
    const BRIEF_BODY_CHARS: usize = 64;
    let Some((limit, next)) = text.char_indices().nth(BRIEF_BODY_CHARS) else {
        return;
    };
    let prefix = &text[..limit];
    let end = if next.is_whitespace() || prefix.ends_with(char::is_whitespace) {
        limit
    } else {
        prefix
            .rfind(char::is_whitespace)
            .filter(|&boundary| boundary >= limit / 2)
            .unwrap_or(limit)
    };
    text.truncate(prefix[..end].trim_end().len());
    text.push('…');
}

#[cfg(test)]
pub(crate) fn group_wire_prefix(
    protocol: ApiProtocol,
    system: &str,
    turns: &[ChatTurnInput],
    tail: &str,
) -> Vec<u8> {
    super::protocol::prefix_for_test(protocol, system, turns, tail, turns.len().saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_replies_keep_short_phrases_and_shorten_long_lines_at_word_boundaries() {
        let short = "Robin's right — the goose owns the picnic now";
        let piece = group_directive_draft(&format!("{short}\nAnd that settles it"))
            .proactive_piece(false, &[])
            .unwrap();
        assert_eq!(piece.content, short);

        let long = concat!(
            "Robin is very right: the goose owns the picnic now, ",
            "so nobody should retake the chips without a signed agreement"
        );
        let piece = group_directive_draft(long).proactive_piece(false, &[]).unwrap();
        assert_eq!(
            piece.content,
            "Robin is very right: the goose owns the picnic now, so nobody…"
        );

        let chinese = "今天一起散步回来还给大家带了零食".repeat(5);
        let piece = group_directive_draft(&chinese).proactive_piece(false, &[]).unwrap();
        assert_eq!(piece.content.chars().count(), 65);
        assert!(piece.content.ends_with('…'));
    }

    #[test]
    fn group_provider_requires_key_model_and_shares_queue_by_endpoint_and_key() {
        let provider = |model, secret: &str| {
            GroupProvider::new(
                ApiProtocol::OpenAiCompatible,
                "http://127.0.0.1:1/v1".into(),
                model,
                Zeroizing::new(secret.into()),
                ReasoningEffort::Low,
            )
        };
        assert!(provider("fake", "").is_none());
        assert!(provider("", "local-key").is_none());
        let first = provider("one", "local-key").unwrap().queue();
        let other_model = provider("two", "local-key").unwrap().queue();
        let other_key = provider("one", "another-test-key").unwrap().queue();
        assert!(Arc::ptr_eq(&first, &other_model));
        assert!(!Arc::ptr_eq(&first, &other_key));
    }
}
