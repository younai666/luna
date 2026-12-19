use super::*;

pub(super) fn group_recall_query(
    text: &str,
    context: &Context,
    after: &[GroupMessageDto],
    history: &[GroupMessageDto],
    at: i64,
) -> RecallQuery {
    let fragment = |row: &GroupMessageDto| {
        let text = crate::stickers::without_captions(&row.content);
        storage::bounded(&[text.as_ref(), row.photo_desc.as_deref().unwrap_or_default()].join(" "), 260)
    };
    let peer = after.iter().map(fragment).collect::<Vec<_>>().join("\n");
    let quote = context.quote.as_ref().filter(|quoted| !after.iter().any(|row| row.message_id == quoted.message_id));
    let nearby = history.iter().rev().filter(|row| {
        row.position < context.user.position && !row.recalled && !row.is_system_event
            && !context.merged_ids.contains(&row.message_id)
            && quote.is_none_or(|quote| quote.message_id != row.message_id)
            && context.user.sent_at_ms.saturating_sub(row.sent_at_ms)
                < crate::api::chat_completion::CHAT_SEPARATOR_GAP.num_milliseconds()
    });
    let current = [text, context.user.photo_desc.as_deref().unwrap_or_default()].join(" ");
    let fragments = std::iter::once(current)
        .chain((!peer.trim().is_empty()).then_some(peer))
        .chain(quote.into_iter().chain(nearby).map(fragment).filter(|text| !text.is_empty()))
        .take(crate::memory::RECENT_QUERY_MESSAGES).collect::<Vec<_>>();
    RecallQuery::new(false, fragments.iter().map(|text| (text.as_str(), None)))
        .with_current_text(text, chrono::FixedOffset::east_opt(context.user.local_offset_minutes * 60), at)
}

pub(super) async fn prepare_current(
    store: &Store,
    group: &str,
    turn: &str,
    card: &str,
    current_photos: Vec<ChatImageInput>,
    activity: &Arc<Activity>,
    request: Option<u32>,
) -> DbResult<GroupPreparedReplyDto> {
    let (mut slot, delivered, claim) = loop {
        enum ClaimStep {
            Return(GroupPreparedReplyDto),
            Wait(watch::Receiver<()>),
            Claimed(Slot, Vec<GroupMessageDto>, watch::Sender<()>),
        }
        let step = {
            let activity = activity.clone();
            let store = store.clone();
            let group = group.to_owned();
            let turn = turn.to_owned();
            let card = card.to_owned();
            tokio::task::spawn_blocking(move || -> DbResult<ClaimStep> {
                let mut drafts = activity.writer.lock().expect("group writer");
                let (slot, delivered) = store.read_with(|db| {
                    let tx = db.unchecked_transaction()?;
                    let slot = read_slot(&tx, &group, &turn, &card, request.is_none())?;
                    Ok((slot, storage::replies(&tx, &group, &turn, &card)?))
                })?;
                let slot = match slot {
                    Ok(slot) => slot,
                    Err(result) => return Ok(ClaimStep::Return(finished_draft(result))),
                };
                match drafts.entry(ReplyKey::new(&turn, &card)) {
                    Entry::Occupied(entry) => match entry.get() {
                        DraftSlot::Ready(existing) => Ok(ClaimStep::Return(existing.clone())),
                        DraftSlot::Loading(wait) => Ok(ClaimStep::Wait(wait.clone())),
                    },
                    Entry::Vacant(entry) => {
                        let (loading, receiver) = watch::channel(());
                        entry.insert(DraftSlot::Loading(receiver));
                        drop(drafts);
                        Ok(ClaimStep::Claimed(slot, delivered, loading))
                    }
                }
            })
            .await
            .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })??
        };
        match step {
            ClaimStep::Return(dto) => return Ok(dto),
            ClaimStep::Wait(mut wait) => {
                // Closing the claim wakes callers to read its result or take over.
                let _closed = wait.changed().await;
            }
            ClaimStep::Claimed(slot, delivered, loading) => {
                break (
                    slot,
                    delivered,
                    DraftClaim {
                        activity: activity.as_ref(),
                        key: ReplyKey::new(turn, card),
                        _loading: loading,
                    },
                );
            }
        }
    };
    // A process restart can lose a draft after its first bubble is delivered.
    // Finish that slot without asking the model to repeat the published part.
    if !delivered.is_empty() {
        return finish_empty(
            store,
            group,
            turn,
            card,
            activity,
            request,
            GroupReplyStatus::Sent,
        );
    }
    if request.is_none() {
        // Legacy G2 callers still rely on Rust honoring plan timing.
        let delay = slot.start_at.saturating_sub(now_ms()).max(0);
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay as u64)).await;
        }
    }
    let at = now_ms();
    let voice_available = crate::api::voice::available();
    let Some((updated_plan, context, window, after, persona, condition, live, away_members, sticker_menu, recall_allowed, recent_voice_senders)) = ({
        let store = store.clone();
        let group = group.to_owned();
        let turn = turn.to_owned();
        let card = card.to_owned();
        let active = slot.active.clone();
        let mut plan = slot.plan.clone();
        let sticker_budget = slot.sticker_budget;
        let brief = slot.plan.brief;
        tokio::task::spawn_blocking(move || -> DbResult<_> {
            let loaded = store.read_with(|db| {
                let tx = db.unchecked_transaction()?;
                if !storage::active(&tx, &group)?.is_some_and(|active| active.id == turn)
                    || !storage::is_member(&tx, &group, &card)?
                {
                    return Ok(None);
                }
                let mut cards = all_character_cards_snapshot();
                let Some(index) = cards.iter().position(|p| p.id == card) else { return Ok(None); };
                let persona = cards.swap_remove(index);
                let mut after = match &plan.after_card_id {
                    Some(after_card) => storage::replies(&tx, &group, &turn, after_card)?,
                    None => Vec::new(),
                };
                after.retain(|row| !row.recalled);
                if after.is_empty() {
                    plan.after_card_id = None;
                    if let Some(intent) = plan.intent.strip_prefix(PEER_CUE) {
                        plan.intent = if intent.is_empty() { director::BRIEF_SPEAKER_INTENT } else { intent }.into();
                    }
                }
                let merged = active
                    .plan
                    .as_ref()
                    .and_then(|plan| plan.merged_user_message_ids.as_deref())
                    .unwrap_or_default();
                let context = context(&tx, &group, &active, at, merged)?;
                let window = storage::prompt_window(&tx, &group)?;
                let offset = context.user.local_offset_minutes;
                let Some(speaker) = context.details.members.iter().find(|member| member.card_id == card) else { return Ok(None); };
                let (live, _) = member_presence(&tx, speaker, &persona, at, offset)?;
                let condition = live.condition_at(at);
                let mut away_members = Vec::new();
                for member in &context.details.members {
                    let Some(other) = cards.iter().find(|p| p.id == member.card_id) else { continue; };
                    let (state, awake) = member_presence(&tx, member, other, at, offset)?;
                    if let Some(status) = away_status(state.condition_at(at), awake) {
                        away_members.push(formatter::AwayMember { name: member.nickname.clone(), status });
                    }
                }
                let allow_repeat = sticker_budget == 3 && director::sticker_duel(&context.user);
                let (used, excluded) = storage::sticker_context(&tx, &group, &turn, allow_repeat)?;
                let sticker_menu = if used < sticker_budget && crate::stickers::playful_context(&context.user.content) {
                    let cue = formatter::body(after.last().unwrap_or(&context.user));
                    let styles = social::style_weights(&tx, &group, &card, at)?;
                    crate::stickers::StickerMenu::suggest(&tx, &persona, &cue, &excluded, styles)?
                } else {
                    crate::stickers::StickerMenu::default()
                };
                let recall_allowed = !active.plan.as_ref().expect("planned slot").self_followup
                    && context.event.is_none() && !brief
                    && active.plan.as_ref().expect("planned slot").speakers[0].card_id == card
                    && crate::proactive_engine::secure_random_u64().is_multiple_of(45)
                    && !storage::recent_recall(&tx, &group, at - 60 * 60_000)?;
                Ok(Some((plan, context, window, after, persona, condition, live, away_members, sticker_menu, recall_allowed)))
            })?;
            let Some((plan, context, window, after, persona, condition, live, away_members, sticker_menu, recall_allowed)) = loaded else {
                return Ok(None);
            };
            let recent_voice_senders = if voice_available {
                let media = store.data_dir().with_file_name("luna_group_media").join(&group);
                window.messages.iter().rev().take(8)
                    .filter(|row| !row.recalled && media.join(&row.message_id).join("voice.wav").is_file())
                    .map(|row| row.sender_name.clone()).collect()
            } else {
                Vec::new()
            };
            Ok(Some((plan, context, window, after, persona, condition, live, away_members, sticker_menu, recall_allowed, recent_voice_senders)))
        })
        .await
        .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })??
    })
    else {
        return finish_empty(
            store,
            group,
            turn,
            card,
            activity,
            request,
            GroupReplyStatus::Failed,
        );
    };
    slot.plan = updated_plan;
    let Some(provider) = GroupProvider::configured(card) else {
        return finish_empty(
            store,
            group,
            turn,
            card,
            activity,
            request,
            GroupReplyStatus::Failed,
        );
    };
    let mut bytes = 0usize;
    let recent_window_photos: u32 = context
        .quote
        .iter()
        .filter(|q| !q.recalled)
        .map(|q| q.photo_count)
        .sum::<u32>()
        + window
            .messages
            .iter()
            .rev()
            .take(6)
            .filter(|m| !m.recalled && m.message_id != context.user.message_id)
            .map(|m| m.photo_count)
            .sum::<u32>();
    let mut photos_left = (context.user.photo_count + recent_window_photos).min(6);
    let mut frames_left = context.frames;
    let photos = current_photos
        .into_iter()
        .filter(|photo| {
            let size = photo.base64_data.len();
            if size == 0 || size > MAX_IMAGE_BASE64_CHARS || bytes + size > MAX_REQUEST_BASE64_BYTES
            {
                return false;
            }
            let available = if photo.is_sticker == Some(true) {
                if frames_left == 0 {
                    false
                } else {
                    frames_left -= 1;
                    true
                }
            } else if photos_left == 0 {
                false
            } else {
                photos_left -= 1;
                true
            };
            if available {
                bytes += size;
            }
            available
        })
        .take(6)
        .collect();
    let mut memory = {
        let store = store.clone();
        let group = group.to_owned();
        let card = card.to_owned();
        let today = context.clock.local_date.clone();
        let text = crate::stickers::without_captions(&context.user.content).into_owned();
        let query = group_recall_query(&text, &context, &after, &window.messages, at);
        let deadline = Instant::now() + MEMORY_READ_BUDGET;
        let mut read = tokio::task::spawn_blocking(move || {
            store.read_with_deadline(deadline, |db| {
                let tx = db.unchecked_transaction()?;
                let mut memory = storage::social_context(&tx, &group, &card, &today, &query)?;
                memory.expressions = store.select_expressions(
                    &tx,
                    crate::memory::ExpressionScope::Group,
                    &group,
                    &text,
                )?;
                Ok(memory)
            })
        });
        match tokio::time::timeout_at(deadline.into(), &mut read).await {
            Ok(Ok(Ok(memory))) => memory,
            _ => {
                read.abort();
                Default::default()
            }
        }
    };
    let plan_ref = slot.active.plan.as_ref().expect("active speaker has a plan");
    let image_policy = images::ImagePolicy::from_turn(&context.user, plan_ref.image_speakers.as_deref());
    let sticker_allowed = !sticker_menu.labels.is_empty();
    let prefers_sticker = image_policy.prefers_library_sticker();
    let image = image_policy.permission(
        card,
        is_image_provider_ready_internal(card),
        context.user.is_system_event,
        request.is_some(),
        plan_ref.image_attempts.as_deref().unwrap_or_default(),
    );
    if !recent_voice_senders.is_empty() {
        memory.recent_voice_senders = recent_voice_senders;
    }
    let mut prompt = formatter::format(
        &persona,
        &context.details,
        &window.messages,
        formatter::Current {
            speaker: &slot.plan,
            search_user_id: Some(&context.user.message_id),
            local_offset_minutes: context.user.local_offset_minutes,
            is_system_event: context.user.is_system_event,
            quoted: context.quote.as_ref(),
            after: &after,
            now: at,
            live: Some(&live),
            condition,
            sticker_allowed,
            sticker_labels: &sticker_menu.labels,
            sticker_requested: sticker_allowed && prefers_sticker,
            image,
            recall_allowed,
            photos,
            bubbles: slot.bubbles,
            memory,
            recent_threads: &window.recent_threads,
            addressed_card_ids: plan_ref.addressed_card_ids.as_deref().unwrap_or(&[]),
            merged_user_message_ids: plan_ref.merged_user_message_ids.as_deref().unwrap_or(&[]),
            away_members: &away_members,
            interrupted_mid_wave: plan_ref.interrupted_mid_wave,
            self_followup: plan_ref.self_followup,
        },
    );
    let voice_enabled = crate::api::voice::guide(&mut prompt.system);
    let Some(raw) = provider
        .reply(group, card, &prompt.system, prompt.turns, &prompt.tail, &prompt.search_turns, REPLY_DEADLINE)
        .await
    else {
        return finish_empty(
            store,
            group,
            turn,
            card,
            activity,
            request,
            GroupReplyStatus::Failed,
        );
    };
    let (voice, raw) = crate::api::voice::choice(&raw, voice_enabled);
    let persona_reply = formatter::clean_reply(&raw, &persona, &context.details);
    let mut parsed = group_directive_draft(&persona_reply);
    let state_update = parsed.take_state_update();
    let remember_notes = parsed.take_remember_notes();
    let requested_followup = parsed.take_followup();
    let (draft, stored) = {
        let store = store.clone();
        let activity = activity.clone();
        let group = group.to_owned();
        let turn = turn.to_owned();
        let card = card.to_owned();
        let claim_key = ReplyKey::new(&claim.key.turn, &claim.key.card);
        let persona = persona.clone();
        let user_msg = context.user.clone();
        let details = context.details.clone();
        let quote_msg = context.quote.clone();
        let messages_window = window.messages.clone();
        let sticker_budget = slot.sticker_budget;
        let quote_ids = prompt.quote_ids.clone();
        let finalized = tokio::task::spawn_blocking(move || -> DbResult<Result<(GroupPreparedReplyDto, Option<()>), GroupPreparedReplyDto>> {
            let mut pending = activity.writer.lock().expect("group writer");
            let current = store.read_with(|db| read_slot(db, &group, &turn, &card, request.is_none()))?;
            let current = match current {
                Ok(slot) => slot,
                Err(existing) => return Ok(Err(finished_draft(existing))),
            };
            let plan = current.active.plan.as_ref().expect("planned slot");
            let candidate = match parsed.take_sticker_query().filter(|_| sticker_allowed) {
                Some(query) if !request_tasks::cancelled(request) => {
                    let (used, mut excluded) = store.read_with(|db| {
                        let allow_repeat = sticker_budget == 3 && director::sticker_duel(&user_msg);
                        storage::sticker_context(db, &group, &turn, allow_repeat)
                    })?;
                    // Count prepared stickers until their individual bubbles land.
                    let reserved = pending.values().filter_map(|entry| match entry {
                        DraftSlot::Ready(draft) => Some(draft),
                        DraftSlot::Loading(_) => None,
                    }).flat_map(|draft| draft.messages.iter().skip(draft.next_message_index as usize))
                        .filter_map(|row| row.sticker_id.clone()).collect::<Vec<_>>();
                    if used as usize + reserved.len() < sticker_budget as usize {
                        excluded.extend(reserved);
                        sticker_menu.retrieve(&store, &persona, &query, &excluded)?
                    } else {
                        None
                    }
                }
                _ => None,
            };
            let nickname = details
                .members
                .iter()
                .find(|member| member.card_id == card)
                .map(|member| &member.nickname)
                .ok_or("群成员已移除")?;
            let reaction = parsed.reaction(&quote_ids);
            let image_allowed = matches!(image, Some(formatter::ImagePermission::Allowed | formatter::ImagePermission::Requested))
                && images::ImagePolicy::from_turn(&user_msg, plan.image_speakers.as_deref())
                    .allowed_for(&card, plan.image_attempts.as_deref().unwrap_or_default());
            let quote_candidates: Vec<&GroupMessageDto> =
                messages_window.iter().chain(quote_msg.as_ref()).collect();
            let mut pieces = parsed.pieces(candidate.is_some(), image_allowed, &quote_ids, recall_allowed);
            pieces.retain_mut(|piece| {
                if piece.is_text() {
                    let own_cleaned = formatter::clean_own_label(
                        &piece.content,
                        [nickname, &persona.name, &persona.remark_name],
                    );
                    let (quote_cleaned, inline_quote) =
                        formatter::strip_inline_quote_prefix(&own_cleaned);
                    if piece.reply_to.is_none() {
                        if let Some((who, excerpt)) = inline_quote {
                            piece.reply_to = formatter::resolve_inline_quote_target(
                                &who,
                                &excerpt,
                                &quote_ids,
                                &quote_candidates,
                                &details,
                            );
                        }
                    }
                    piece.content =
                        social::unwrap_bracketed_mentions(&quote_cleaned, &card, &details);
                }
                !piece.is_text() || !piece.content.is_empty()
            });
            if !voice {
                pace_group_bubbles(&mut pieces, |text| {
                    social::mention_ranges(text, &card, &details)
                });
            }
            if !voice && !plan.self_followup
                && !user_msg.is_system_event
                && !pieces.iter().any(|piece| piece.recalled)
            {
                if let Ok(roll) = ring::rand::generate::<[u8; 1]>(&ring::rand::SystemRandom::new()) {
                    let mut blocked: Vec<&str> = details
                        .members
                        .iter()
                        .map(|member| member.nickname.as_str())
                        .collect();
                    blocked.extend([
                        persona.name.as_str(),
                        persona.remark_name.as_str(),
                        details.effective_user_name.as_str(),
                    ]);
                    crate::api::chat_completion::maybe_apply_group_typo(
                        &group,
                        &user_msg.content,
                        &blocked,
                        &mut pieces,
                        roll.expose()[0],
                    );
                }
            }
            let pending_reaction = reaction.and_then(|(emoji, target)| {
                let id = target.as_ref().into_iter().chain(pieces.iter().filter_map(|piece| piece.reply_to.as_ref()))
                    .find(|target| messages_window.iter().chain(quote_msg.as_ref()).any(|row| row.message_id == **target && row.sender_card_id.as_deref() != Some(&card)))
                    .cloned().or_else(|| (!user_msg.is_system_event).then(|| user_msg.message_id.clone()))?;
                Some(GroupReactionDto { card_id: card.clone(), emoji, message_id: Some(id) })
            });
            if pieces.is_empty() && pending_reaction.is_none() {
                drop(pending);
                return Ok(Err(finish_empty(
                    &store,
                    &group,
                    &turn,
                    &card,
                    &activity,
                    request,
                    GroupReplyStatus::Silent,
                )?));
            }
            let mut image_out = None;
            let messages: Vec<GroupMessageDto> = pieces
                .into_iter()
                .enumerate()
                .map(|(index, piece)| {
                    let (media, photo_count, photo_desc) = match piece.kind {
                        GroupPieceKind::Text => (None, 0, None),
                        GroupPieceKind::Sticker => (candidate.clone(), 0, None),
                        GroupPieceKind::Image(directive) => {
                            let desc = (!directive.prompt.trim().is_empty())
                                .then(|| storage::bounded(directive.prompt.trim(), 160));
                            image_out = Some(GroupReplyImageDto { message_index: index as u32, directive });
                            (None, 1, desc)
                        }
                    };
                    let tags = if piece.recalled { vec![] } else { social::mentions(&piece.content, &card, &details) };
                    GroupMessageDto {
                        position: 0,
                        message_id: unique_id("group_msg"),
                        sender_card_id: Some(card.clone()),
                        sender_name: nickname.clone(),
                        content: piece.content,
                        mentioned_card_ids: social::mentioned_cards(&tags),
                        is_mention_all: false,
                        is_system_event: false,
                        mentions_user: tags.iter().any(|tag| tag.is_user),
                        mention_tags: (!tags.is_empty()).then_some(tags),
                        reactions: Vec::new(),
                        sticker_id: media.as_ref().and_then(|media| media.sticker_id.clone()),
                        sticker_desc: media.as_ref().and_then(|media| media.description.clone()),
                        sticker: media,
                        photo_count,
                        photo_desc,
                        reply_to_message_id: piece.reply_to,
                        sent_at_ms: 0,
                        local_date: String::new(),
                        local_offset_minutes: user_msg.local_offset_minutes,
                        recalled: piece.recalled,
                    }
                })
                .collect();
            let followup = !plan.self_followup && !messages.is_empty() && requested_followup;
            let draft = GroupPreparedReplyDto {
                voice_requested: (voice && messages.first().is_some_and(|r| !r.recalled && !r.content.is_empty())).then_some(true),
                status: GroupReplyStatus::Sent,
                messages,
                next_message_index: 0,
                completed: false,
                attention: condition.attention(),
                rhythm: ReplyTypingRhythm::Steady,
                pending_reaction,
                image: image_out,
                followup,
            };
            if draft.image.is_some() {
                // Book the attempt before handing the draft to Flutter. The next
                // speaker (or a restarted process) sees the same spent budget.
                store.write(request, |db| storage::reserve_image(db, &group, plan, &card))?;
            }
            let stored = request_tasks::commit_if_active(request, || {
                *pending.get_mut(&claim_key).expect("claimed reply slot") = DraftSlot::Ready(draft.clone());
            });
            Ok(Ok((draft, stored)))
        })
        .await
        .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })??;
        match finalized {
            Ok(pair) => pair,
            Err(existing) => return Ok(existing),
        }
    };
    if stored.is_some() && (state_update.is_some() || !remember_notes.is_empty()) {
        let store = store.clone();
        let group = group.to_owned();
        let persona = persona.clone();
        let user = context.user.clone();
        let recent_context = window
            .messages
            .iter()
            .rev()
            .take(6)
            .filter(|m| !m.recalled && !m.is_system_event)
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .chain(std::iter::once(user.content.as_str()))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        // Detach side effects so DraftSlot::Ready returns immediately to Flutter.
        tokio::task::spawn_blocking(move || {
            apply_reply_side_effects(
                &store,
                &group,
                &persona,
                &user,
                &recent_context,
                state_update,
                remember_notes,
                at,
                request,
            );
        });
    }
    Ok(if stored.is_some() {
        draft
    } else {
        superseded_draft()
    })
}
