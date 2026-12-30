//! Reuse the chat wire protocols and silent directives. Group memory is supplied
//! in the request tail by the group engine.
use std::collections::HashMap;
use std::future::Future;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::Duration;

use ring::digest::{digest, SHA256};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{error::Elapsed, timeout};
use zeroize::Zeroizing;

use super::{
    complete_native_routed_fields_ext, decode_context, directives, message_flow,
    parse_model_reply, protocol, search_grounding, segmentation, turn_context, ChatTurnInput,
    ImageGenDirectiveDto, SearchTarget, LOCAL_COMPLETION_DEADLINE,
};
use crate::api::provider_config::{
    normalize_and_validate_endpoint, sanitize_model_id, text_request_config, ApiProtocol,
    ReasoningEffort,
};
use crate::memory::{now_ms, DialogueContext, MemorySearch};
use crate::api::web_search::current_date_ymd;

type ProviderKey = (String, [u8; 32]);
type ProviderQueues = HashMap<ProviderKey, Weak<Semaphore>>;
static PROVIDER_QUEUES: LazyLock<Mutex<ProviderQueues>> = LazyLock::new(Default::default);
const PROVIDER_CONCURRENCY: u32 = 3;

pub(crate) struct GroupProvider {
    protocol: ApiProtocol,
    endpoint: String,
    model: String,
    secret: Zeroizing<String>,
    effort: ReasoningEffort,
    capacity: usize,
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
            config.context_length as usize,
        )
    }

    fn new(
        protocol: ApiProtocol,
        url: String,
        model: &str,
        secret: Zeroizing<String>,
        effort: ReasoningEffort,
        capacity: usize,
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
            capacity,
        })
    }

    fn model<'a>(
        &'a self,
        effort: ReasoningEffort,
        prompt_cache_key: Option<&'a str>,
    ) -> super::protocol::ChatModel<'a> {
        super::protocol::ChatModel {
            protocol: self.protocol,
            endpoint: &self.endpoint,
            model: &self.model,
            secret: &self.secret,
            effort,
            local_time: None,
            reply_targets: None,
            prompt_cache_key,
        }
    }

    fn queue(&self) -> Arc<Semaphore> {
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
        let queue = Arc::new(Semaphore::new(PROVIDER_CONCURRENCY as usize));
        queues.insert(key, Arc::downgrade(&queue));
        queue
    }

    async fn acquire(&self) -> OwnedSemaphorePermit {
        self.queue()
            .acquire_owned()
            .await
            .expect("group provider semaphore is never closed")
    }

    async fn request<T>(
        &self,
        budget: Duration,
        operation: impl Future<Output = T>,
    ) -> Result<T, Elapsed> {
        let _permit = self.acquire().await;
        timeout(budget, operation).await
    }

    async fn complete_chat_turn(
        &self,
        req: GroupTurnRequest<'_>,
    ) -> Result<protocol::DetailedTurnReply, Elapsed> {
        self.request(
            req.budget,
            self.model(self.effort, Some(req.cache_key))
                .complete_bounded_turn(
                    req.system,
                    req.turns,
                    protocol::BoundedChat {
                        fields: req.fields,
                        retained_start: 0,
                        capacity: self.capacity,
                        mode: protocol::ChatMode::Group,
                    },
                    req.tool_set,
                    req.tool_choice,
                    req.exchanges,
                ),
        )
        .await
    }

    pub(crate) async fn direct(&self, system: &str, input: &str) -> Option<String> {
        let _permit = self.acquire().await;
        self.model(ReasoningEffort::Off, None)
            .complete_group_director(system, input, self.capacity)
            .await
    }

    pub(crate) async fn reply(
        &self,
        scope: (&str, &str),
        system: &str,
        turns: Vec<ChatTurnInput>,
        tail: &str,
        user_turns: &[ChatTurnInput],
        budget: Duration,
    ) -> Option<String> {
        let (group_id, card_id) = scope;
        let turns = &turns;
        let current_owned = user_turns.last().map(message_flow::turn_plain_text);
        let current = current_owned.as_deref().unwrap_or("");
        let cache_key = super::protocol::stable_cache_key(&format!("group:{group_id}:{card_id}"));
        let memory = DialogueContext::default();
        let initial_fields = Some(decode_context(tail)?);
        let deadline = std::time::Instant::now() + budget;
        let search_group_id = group_id.to_owned();
        let search_card_id = card_id.to_owned();
        let search_day = current_date_ymd();
        let search_before = now_ms();
        let (result, _) = complete_native_routed_fields_ext(
            search_grounding::plan_preflight_for_tools(user_turns, current),
            initial_fields,
            current.is_ascii(),
            protocol::ToolSet::WebAndGroupMemory,
            |args, taint| {
                search_grounding::from_web_search_tool_with_taint(
                    args,
                    current,
                    user_turns,
                    &memory,
                    taint,
                )
            },
            |args, refs| {
                search_grounding::from_read_url_tool_with_refs(
                    args,
                    current,
                    user_turns,
                    refs,
                    2_400,
                )
            },
            |args| search_grounding::from_web_trends_tool(args, current),
            Some(|raw: &str| search_grounding::from_directive(raw, current, user_turns, &memory)),
            Some(move |search: MemorySearch| {
                let group = search_group_id.clone();
                let card = search_card_id.clone();
                let today = search_day.clone();
                async move {
                    let scoped = search.for_group(group);
                    tokio::task::spawn_blocking(move || scoped.run(&card, &today, search_before))
                        .await
                        .ok()
                        .and_then(Result::ok)
                }
            }),
            |note: Option<turn_context::ContextFields>,
             active_tools: protocol::ToolSet,
             tool_choice: protocol::ToolChoice,
             exchanges: Vec<protocol::ToolExchange>| {
                let cache_key = cache_key.as_str();
                async move {
                    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                    if remaining.is_zero() {
                        let (status, message) = LOCAL_COMPLETION_DEADLINE;
                        return Err((status, message.into()));
                    }
                    self.complete_chat_turn(GroupTurnRequest {
                        system,
                        turns,
                        fields: note,
                        cache_key,
                        budget: remaining,
                        tool_set: active_tools,
                        tool_choice,
                        exchanges: &exchanges,
                    })
                    .await
                    .unwrap_or_else(|_| {
                        let (status, message) = LOCAL_COMPLETION_DEADLINE;
                        Err((status, message.into()))
                    })
                }
            },
            SearchTarget::run,
            4_000,
        )
        .await;
        result.ok().map(|(_, output, _)| output)
    }

    pub(crate) async fn proactive_reply(
        &self,
        group_id: &str,
        card_id: &str,
        system: &str,
        turns: &[ChatTurnInput],
        tail: &str,
        budget: Duration,
    ) -> Option<String> {
        let cache_key = super::protocol::stable_cache_key(&format!("group:{group_id}:{card_id}"));
        // A background wave has no human query authorizing W1 search.
        self.complete_chat_turn(GroupTurnRequest {
            system,
            turns,
            fields: Some(decode_context(tail)?),
            cache_key: &cache_key,
            budget,
            tool_set: protocol::ToolSet::None,
            tool_choice: protocol::ToolChoice::Auto,
            exchanges: &[],
        })
            .await
            .ok()?
            .ok()
            .map(|(_, turn, _)| turn.text)
    }
}

struct GroupTurnRequest<'a> {
    system: &'a str,
    turns: &'a [ChatTurnInput],
    fields: Option<turn_context::ContextFields>,
    cache_key: &'a str,
    budget: Duration,
    tool_set: protocol::ToolSet,
    tool_choice: protocol::ToolChoice,
    exchanges: &'a [protocol::ToolExchange],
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
    mention_ranges: impl Fn(&str) -> Vec<Range<usize>>,
) {
    let mut index = 0;
    while let Some(piece) = pieces.get_mut(index) {
        let cut = if piece.is_text() && !piece.recalled {
            segmentation::group_clause_cut(&piece.content, &mention_ranges)
        } else {
            None
        };
        if let Some(cut) = cut {
            let tail = piece.content.split_off(cut);
            pieces.insert(index + 1, GroupPiece {
                content: tail.trim_start().to_owned(),
                reply_to: None,
                kind: GroupPieceKind::Text,
                recalled: false,
            });
        } else {
            index += 1;
        }
    }
}

pub(crate) fn group_directive_draft(raw: &str) -> GroupDraft {
    GroupDraft(parse_model_reply(raw))
}

impl GroupDraft {
    pub(crate) fn take_sticker_query(&mut self) -> Option<crate::stickers::StickerQuery> {
        self.0.take_sticker_query()
    }

    pub(crate) fn take_state_update(&mut self) -> Option<crate::living_timeline::ScheduleMutationCue> {
        self.0.state.take()
    }

    pub(crate) fn take_remember_notes(&mut self) -> Vec<crate::memory::RememberNote> {
        std::mem::take(&mut self.0.remember)
    }

    pub(crate) fn take_followup(&mut self) -> bool {
        self.0.followup.take().is_some()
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
        let mut parsed = self.0;
        if !sticker {
            parsed.discard_localized_sticker_boundary();
        }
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
        .finish_with(
            |slot| quote_ids.get(slot.checked_sub(1)?).map(String::as_str),
            std::convert::identity,
        );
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
    pub(crate) fn proactive_piece(
        self,
        sticker: bool,
        quote_ids: &[String],
        _mention_ranges: impl FnOnce(&str) -> Vec<Range<usize>>,
    ) -> Option<GroupPiece> {
        self.pieces(sticker, false, quote_ids, false)
            .into_iter()
            .find(|piece| piece.is_sticker() == sticker)
    }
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
    use std::future::{pending, ready};

    use super::*;
    use crate::request_tasks;

    #[test]
    fn brief_replies_keep_short_phrases_and_close_at_sentence_or_clause_ends() {
        let short = "Robin's right — the goose owns the picnic now";
        let piece = group_directive_draft(&format!("{short}\nAnd that settles it"))
            .proactive_piece(false, &[], |_| vec![])
            .unwrap();
        assert_eq!(piece.content, short);

        let long = concat!(
            "Robin is very right: the goose owns the picnic now, ",
            "so nobody should retake the chips without a signed agreement"
        );
        let brief = |raw: &str| {
            group_directive_draft(raw).proactive_piece(false, &[], |_| vec![]).unwrap().content
        };
        assert_eq!(brief(long), long);

        let tail = "楼下的店新开了还排着长队我回来的时候路过了好几次".repeat(3);
        let sentence = "今天一起散步回来，还给大家带了零食。";
        assert_eq!(brief(&format!("{sentence}{tail}")), format!("{sentence}{tail}"));
        let clause = "我把水果留在窗边那个大家都找得到的篮子里";
        assert_eq!(brief(&format!("{clause}，{tail}")), format!("{clause}，{tail}"));
        assert_eq!(brief(&tail), tail);

        let long_sentence = format!("{tail}。");
        assert_eq!(brief(&format!("{long_sentence}下次去看看")), format!("{long_sentence}下次去看看"));
    }

    fn provider(model: &str, secret: &str) -> Option<GroupProvider> {
        GroupProvider::new(
            ApiProtocol::OpenAiCompatible,
            "http://127.0.0.1:1/v1".into(),
            model,
            Zeroizing::new(secret.into()),
            ReasoningEffort::Low,
            8192,
        )
    }

    #[test]
    fn group_provider_requires_key_model_and_shares_three_permits_across_models() {
        assert!(provider("fake", "").is_none());
        assert!(provider("", "local-key").is_none());
        let first = provider("one", "local-key").unwrap().queue();
        let other_model = provider("two", "local-key").unwrap().queue();
        let other_key = provider("one", "another-test-key").unwrap().queue();
        assert!(Arc::ptr_eq(&first, &other_model));
        assert!(!Arc::ptr_eq(&first, &other_key));

        let first_request = first.try_acquire().unwrap();
        let _second_request = other_model.try_acquire().unwrap();
        let _third_request = first.try_acquire().unwrap();
        assert!(other_model.try_acquire().is_err());
        assert!(other_key.try_acquire().is_ok());
        drop(first_request);
        assert!(other_model.try_acquire().is_ok());
    }

    #[tokio::test]
    async fn queue_wait_does_not_spend_request_budget() {
        let provider = provider("one", "queued-test-key").unwrap();
        let queue = provider.queue();
        let held = queue.try_acquire_many(PROVIDER_CONCURRENCY).unwrap();
        let budget = Duration::from_millis(25);
        let queued = provider.request(budget, ready("reply"));
        tokio::pin!(queued);

        assert!(timeout(budget * 2, &mut queued).await.is_err());
        drop(held);
        assert_eq!(queued.await.unwrap(), "reply");
    }

    #[tokio::test]
    async fn cancelling_a_queued_request_completes_immediately_and_releases_its_place() {
        let provider = provider("one", "cancel-test-key").unwrap();
        let queue = provider.queue();
        let held = queue.try_acquire_many(PROVIDER_CONCURRENCY).unwrap();
        let id = request_tasks::start();
        let request = provider.request(Duration::from_secs(1), ready("reply"));
        let queued = request_tasks::run(Some(id), request);
        tokio::pin!(queued);

        tokio::select! {
            biased;
            _ = &mut queued => panic!("request must wait for a permit"),
            () = ready(()) => {}
        }
        request_tasks::cancel(id);
        tokio::select! {
            biased;
            result = queued => assert!(result.is_none()),
            () = ready(()) => panic!("cancellation must wake the waiting task"),
        }

        drop(held);
        assert!(queue.try_acquire_many(PROVIDER_CONCURRENCY).is_ok());
    }

    #[tokio::test]
    async fn request_timeout_releases_its_permit() {
        let provider = provider("one", "timeout-test-key").unwrap();
        let queue = provider.queue();
        assert!(provider.request(Duration::ZERO, pending::<()>()).await.is_err());
        assert!(queue.try_acquire_many(PROVIDER_CONCURRENCY).is_ok());
    }
}
