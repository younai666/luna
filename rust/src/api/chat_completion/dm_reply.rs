use super::*;

struct PrivateTimeline {
    note: String,
    attention: Option<ReplyAttention>,
    cold: Option<Store>,
}

pub(super) fn turn_times(source: Option<MessageTime>, device: Option<MessageTime>) -> (i64, i64) {
    let sent = source.map(|time| time.timestamp_millis());
    let dispatch = device.map_or_else(now_ms, |time| time.timestamp_millis());
    let source_at = sent.unwrap_or(dispatch);
    (source_at, source_at.max(dispatch))
}

// Only the normal DM scheduler may use a cold snapshot to enqueue a plan.
// Calls read the same slot through living_timeline::call_timeline_note.
fn private_timeline(
    store: Store,
    card: &str,
    now: i64,
    offset: i32,
    include_outlook: bool,
) -> Result<PrivateTimeline, String> {
    use crate::living_timeline::{advance_live_state_0token, format_live_timeline_tail, resolve_local_clock};
    let state = advance_live_state_0token(&store, card, now, offset)?;
    Ok(match state {
        Some((plan, live)) => PrivateTimeline {
            note: format_live_timeline_tail(now, offset, include_outlook, &plan, &live),
            attention: Some(live.attention_at(now)),
            cold: (plan.generated_at_ms == 0).then_some(store),
        },
        None => {
            let clock = resolve_local_clock(now, offset);
            PrivateTimeline {
                note: clock.label(),
                attention: None,
                cold: Some(store),
            }
        }
    })
}

#[flutter_rust_bridge::frb(ignore)]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn complete_chat_internal(
    messages: Vec<ChatTurnInput>,
    conversation_id: Option<String>,
    retained_start: u32,
    system_prompt_override: Option<String>,
    api_key_override: Option<Zeroizing<String>>,
    card_id: Option<String>,
    interaction_context: ChatInteractionContextDto,
    local_time: Option<String>,
    time_context: Option<ChatTimeContextDto>,
    request_id: Option<u32>,
) -> ChatReplyResultDto {
    let Some((active_card, _)) = character_reply_context(card_id.as_deref()) else {
        return err_reply(0, 0, "该会话的角色卡已删除", String::new(), ReasoningEffort::Off);
    };
    let Some((provider, secret)) = text_request_config(Some(&active_card.id), api_key_override) else {
        return err_reply(0, 0, "该会话的角色卡已删除", String::new(), ReasoningEffort::Off);
    };
    let context_length = provider.context_length as usize;
    let effort = provider.reasoning_effort;
    let model = sanitize_model_id(&provider.primary_model);

    if model.is_empty() {
        return err_reply(0, 0, "请先在角色的文本模型设置中选择主模型", model, effort);
    }

    let endpoint = normalize_and_validate_endpoint(provider.protocol, provider.base_url);
    if !endpoint.is_valid {
        return err_reply(0, 0, &endpoint.error_message, model, effort);
    }

    if !within_image_budget(&messages) {
        return err_reply(
            0,
            0,
            "本轮图片总大小超出限制，请减少图片后重试",
            model,
            effort,
        );
    }
    let mut clean_turns: Vec<ChatTurnInput> =
        messages.into_iter().map(sanitize_chat_turn).collect();
    let has_content = message_flow::turn_has_wire_content;
    // A discarded current turn must not move its time note onto an older turn.
    let time_context = time_context.as_ref().filter(|_| {
        clean_turns
            .last()
            .is_some_and(|turn| turn.role == "user" && has_content(turn))
    });
    let device_time = local_time
        .as_deref()
        .filter(|_| clean_turns.last().is_some_and(has_content))
        .and_then(|raw| parse_message_time(Some(raw)).map(|time| (raw, time)));
    clean_turns.retain(has_content);
    clean_turns = message_flow::coalesce_adjacent_turns(clean_turns);
    if clean_turns.is_empty() {
        return err_reply(0, 0, "消息内容不能为空", model, effort);
    }

    let followup = interaction_context.short_followup;
    let style = format!(
        "{}\n{}",
        active_card.chat_style, active_card.advanced_prompt
    );
    if followup.is_some()
        && clean_turns
            .last()
            .is_none_or(|turn| turn.role != "assistant")
    {
        return err_reply(0, 0, "续发轮缺少已投递的角色回复", model, effort);
    }
    // Sticker suggestions should not predict typing pauses, reactions or recalls.
    let (interaction_roll, sticker_roll) =
        ring::rand::generate::<[u8; 2]>(&ring::rand::SystemRandom::new())
            .map(|value| {
                let [interaction, sticker] = value.expose();
                (Some(interaction), Some(sticker))
            })
            .unwrap_or_default();
    let allow_recall = followup.is_none() && clean_turns
        .last()
        .is_some_and(|turn| turn.role == "user" && !message_flow::turn_has_images(turn))
        && interaction_roll.is_some_and(|roll| recall::window_open(&interaction_context, roll));

    let canonical = message_flow::normalize_dm_turns(&clean_turns);
    let current_text_owned = message_flow::current_turn_user_text(&canonical);
    let query_fallback_owned = (current_text_owned.is_none() && time_context.is_none())
        .then(|| {
            clean_turns
                .last()
                .filter(|turn| turn.role == "user")
                .map(|turn| message_flow::turn_plain_text(turn).into_owned())
        })
        .flatten();
    let today = device_time
        .as_ref()
        .map_or_else(current_date_ymd, |(_, time)| time.date_naive().to_string());
    let query = current_text_owned
        .as_deref()
        .or_else(|| time_context.map(|context| context.current_user_text.as_str()))
        .or(query_fallback_owned.as_deref())
        .unwrap_or_default();
    let plain_query = crate::stickers::without_captions(query);
    let query = plain_query.trim();
    let history_recall = asks_about_chat(query);
    let prefers_english = query.is_ascii();
    let local_offset = device_time.as_ref().map(|(_, time)| *time.offset());
    let forget_request = ForgetTarget::from_request(query);
    let remember_request = forget_request.is_none() && asks_to_remember(query);
    let current_stickers = interaction_context.current_stickers.as_deref().unwrap_or_default();
    let has_images = clean_turns.last().is_some_and(message_flow::turn_has_images);
    let memory_command = forget_request.is_some() || remember_request;
    let social = followup.is_none() && !memory_command && !history_recall;
    let need_labels = social && should_inject_sticker_labels(
        &active_card,
        query,
        &interaction_context,
        has_images,
        sticker_roll,
    );
    let lookup = (followup.is_none() && !memory_command)
        .then(|| search_grounding::plan_preflight_for_tools(&clean_turns, query))
        .flatten();
    let time_gap = time_context.and_then(directives::current_message_gap);
    let opening = time_context.map_or_else(
        || clean_turns.iter().all(|turn| turn.role == "user"),
        |ctx| ctx.is_first_turn || time_gap.as_ref().is_some_and(|gap| gap.is_break(CHAT_SEPARATOR_GAP)),
    );
    let closing = followup.is_none() && !memory_command && !history_recall && lookup.is_none()
        && current_stickers.is_empty() && turn_context::is_closing(&clean_turns);
    let need_checkin = opening && !closing && followup.is_none() && !memory_command && !history_recall && lookup.is_none();
    let need_timeline = !memory_command;
    let source_time = parse_message_time(time_context.and_then(|context| context.current_message_at.as_deref()));
    let (source_at, timeline_now_ms) = turn_times(source_time, device_time.map(|(_, time)| time));
    let card_id = active_card.id.clone();
    let timeline_card = active_card;
    let timeline_offset_minutes = local_offset.map_or(8 * 60, |o| o.local_minus_utc() / 60);
    // Independent reads (stickers, memory recall, timeline/check-in) share one wall-clock budget.
    let deadline = Instant::now() + MEMORY_READ_BUDGET;
    let sticker_input = need_labels.then(|| {
        // A caption may guide a visual reply, but it isn't the user's utterance for memory.
        let cue = if !current_stickers.is_empty() {
            message_flow::current_sticker_cue(&canonical)
                .or_else(|| {
                    clean_turns
                        .last()
                        .filter(|turn| turn.role == "user")
                        .map(|turn| message_flow::turn_plain_text(turn).into_owned())
                })
                .unwrap_or_else(|| query.to_owned())
        } else {
            query.to_owned()
        };
        (
            timeline_card.clone(),
            cue.chars().take(240).collect::<String>(),
            interaction_context.excluded_sticker_ids.clone().unwrap_or_default(),
        )
    });
    let sticker_task = tokio::task::spawn_blocking(move || {
        Store::read_current_with_deadline(deadline, |db| {
            let ready = crate::stickers::ready(db)?;
            let menu = match sticker_input {
                Some((card, text, excluded)) if ready => {
                    let mood = crate::living_timeline::read_live(db, &card.id)
                        .ok()
                        .flatten()
                        .map(|live| {
                            let cond = live.condition_at(timeline_now_ms);
                            crate::stickers::StickerMood {
                                tone: cond.tone,
                                energy: cond.energy,
                            }
                        });
                    StickerMenu::suggest_with_mood(
                        db,
                        &card,
                        &text,
                        &excluded,
                        Default::default(),
                        mood,
                    )?
                }
                _ => StickerMenu::default(),
            };
            Ok((ready, menu))
        })
    });
    let timeline_task = (need_checkin || need_timeline).then(|| {
        let card = card_id.clone();
        let day = today.clone();
        tokio::task::spawn_blocking(move || {
            let store = match Store::current() {
                Ok(store) => store,
                Err(_) => return (None, None, true),
            };
            let mut failed = false;
            let checkin = if need_checkin {
                if Instant::now() >= deadline {
                    failed = true;
                    None
                } else {
                    match store.reserve_event_checkin(&card, &day, timeline_now_ms) {
                        Ok(event) => event,
                        Err(_) => {
                            failed = true;
                            None
                        }
                    }
                }
            } else {
                None
            };
            let timeline = if need_timeline {
                match private_timeline(
                    store,
                    &card,
                    timeline_now_ms,
                    timeline_offset_minutes,
                    opening,
                ) {
                    Ok(snapshot) => Some(snapshot),
                    Err(_) => {
                        failed = true;
                        None
                    }
                }
            } else {
                None
            };
            (checkin, timeline, failed)
        })
    });
    let (mut memory, mut memory_unavailable) = if forget_request.is_some() {
        (DialogueContext::default(), false)
    } else {
        let memory_messages: Vec<_> = message_flow::recent_user_messages(&canonical, RECENT_QUERY_MESSAGES)
            .into_iter().map(|(text, time)| (crate::stickers::without_captions(text), time)).collect();
        let recall_query = RecallQuery::new(history_recall, memory_messages.iter().map(|(text, time)| (text.as_ref(), *time)))
            .with_current_text(query, local_offset, source_at);
        let recall_card = card_id.clone();
        let recall_day = today.clone();
        let memory_conversation = conversation_id.clone();
        let mut memory_task = tokio::task::spawn_blocking(move || {
            dialogue_context(
                &recall_card,
                memory_conversation.as_deref(),
                retained_start,
                &recall_day,
                recall_query,
                request_id,
                deadline,
            )
        });
        match tokio::time::timeout_at(deadline.into(), &mut memory_task).await {
            Ok(Ok(Ok(context))) => (context, false),
            _ => {
                memory_task.abort();
                (DialogueContext::default(), true)
            }
        }
    };
    let (sticker_ready, sticker_menu) = match tokio::time::timeout_at(deadline.into(), sticker_task).await {
        Ok(Ok(Ok((ready, menu)))) => {
            LAST_STICKER_READY.store(ready, std::sync::atomic::Ordering::Relaxed);
            (ready, menu)
        }
        _ => {
            memory_unavailable = true;
            // Preserve the last known sticker readiness on transient SQLite timeouts
            // so the static system prompt prefix does not flap and bust Prompt Cache.
            (
                LAST_STICKER_READY.load(std::sync::atomic::Ordering::Relaxed),
                StickerMenu::default(),
            )
        }
    };
    let (mut checkin, timeline_snapshot) = if let Some(mut task) = timeline_task {
        match tokio::time::timeout_at(deadline.into(), &mut task).await {
            Ok(Ok((checkin, timeline, failed))) => {
                memory_unavailable |= failed;
                (checkin, timeline)
            }
            _ => {
                task.abort();
                memory_unavailable = true;
                (None, None)
            }
        }
    } else {
        (None, None)
    };
    let voice_available = crate::api::voice::available();
    let voice_enabled = social && voice_available;
    let full_system = compose_role_system_prompt_with(
        &timeline_card,
        RolePromptOptions {
            include_user_identity: true,
            include_private_relationship: true,
        },
        &chat_protocols_block(
            is_image_provider_ready_internal(&card_id),
            sticker_ready,
            voice_available,
            timeline_card.chat_style.trim().is_empty()
                && timeline_card.advanced_prompt.trim().is_empty(),
        ),
    );
    if followup.is_some() {
        // Carry the relationship and current events across a short continuation,
        // without creating a second set of topics, quotes, or stylistic cues.
        memory.learned_expressions.clear();
        memory.earlier_user_words.clear();
        memory.dialogue_quotes = None;
    }
    let reply_targets = ReplyTargets::new(
        if followup.is_some() { &[] } else { &clean_turns },
        interaction_context.single_user_message_id.as_deref(),
    );
    let quote_catalog = reply_targets.catalog(&clean_turns);
    let mut state_attention: Option<ReplyAttention> = None;
    let mut deferred_plan = None;
    let live_timeline_note = timeline_snapshot.map(|snapshot| {
        state_attention = snapshot.attention;
        if followup.is_none() {
            deferred_plan = snapshot.cold.map(|store| (store, timeline_card.clone()));
        }
        snapshot.note
    });
    memory.compact();
    let mut fields = runtime_context(&memory, &quote_catalog, allow_recall, None, time_gap.as_ref());
    if let Some(boundary) = message_flow::detect_mixed_tail(&canonical) {
        if let Ok(value) = serde_json::to_value(boundary) {
            set_section_field(&mut fields, "turn", "current_turn", value);
        }
    }
    if let Some(live) = live_timeline_note {
        set_section_field(&mut fields, "status", "live_timeline", live.into());
    }
    let extra = system_prompt_override.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(extra) = extra {
        set_section_field(&mut fields, "turn", "turn_override", extra.into());
    }
    if memory_unavailable {
        set_section_field(&mut fields, "memory", "memory_unavailable", true.into());
    }
    if followup.is_none() {
        add_reactions(&mut fields, &interaction_context);
        if !current_stickers.is_empty() {
            set_section_field(&mut fields, "turn", "sticker_exchange", true.into());
        }
    }
    if let Some(event) = &checkin {
        set_section_field(&mut fields, "memory", "post_event_checkins", event.prompt());
    }
    if !sticker_menu.labels.is_empty() {
        set_section_field(
            &mut fields,
            "turn",
            "sticker_labels",
            serde_json::json!(sticker_menu.labels),
        );
    }
    if let Some(target) = &forget_request {
        set_section_field(&mut fields, "turn", "forget_target", target.text().into());
        set_section_field(
            &mut fields,
            "turn",
            "memory_action",
            "原样复制 forget_target，另起一行输出 [[FORGET:目标原文]]。只复制这个目标。".into(),
        );
    } else if remember_request {
        set_section_field(
            &mut fields,
            "turn",
            "memory_action",
            "本轮有明确的记忆请求。对已确认的相关人物、事实或约定可输出 [[REMEMBER:topic|fact]]。相对日期保留用户原词，已有明确日期照录。".into(),
        );
    }

    let cache_key = protocol::stable_cache_key(&card_id);
    let chat = ChatModel {
        protocol: provider.protocol,
        endpoint: &endpoint.chat_endpoint,
        secret: &secret,
        model: &model,
        effort,
        local_time: device_time
            .filter(|_| time_context.is_some_and(|ctx| directives::needs_local_time(ctx, time_gap.as_ref())))
            .map(|(raw, _)| raw),
        reply_targets: Some(&reply_targets),
        prompt_cache_key: Some(&cache_key),
    };
    let started = Instant::now();

    let (chat, system, turns) = (&chat, full_system.as_str(), clean_turns.as_slice());
    let search_card = &card_id;
    let search_day = &today;
    let memory_search_failed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (result, searched) = if let Some(state) = followup {
        let result = chat.complete_bounded_turn(
            system,
            turns,
            protocol::BoundedChat {
                fields: Some(short_followup_tail_fields(state, fields)),
                retained_start,
                capacity: context_length,
                mode: protocol::ChatMode::Followup,
            },
            protocol::ToolSet::None,
            protocol::ToolChoice::Auto,
            &[],
        ).await.map(|(code, turn, usage)| (code, turn.text, usage));
        (result, false)
    } else {
        let initial_fields = (!fields.is_empty()).then_some(fields);
        let tool_set = if memory_command {
            protocol::ToolSet::None
        } else {
            protocol::ToolSet::WebAndMemory
        };
        let memory_ref = &memory;
        let max_read_chars = if context_length <= 8_192 {
            2_400
        } else if context_length >= 16_384 {
            4_200
        } else {
            crate::api::web_search::DEFAULT_READ_URL_CHARS
        };
        complete_native_routed_fields_ext(
            lookup,
            initial_fields,
            prefers_english,
            tool_set,
            |args, taint| {
                search_grounding::from_web_search_tool_with_taint(
                    args,
                    query,
                    &clean_turns,
                    memory_ref,
                    taint,
                )
            },
            |args, refs| {
                search_grounding::from_read_url_tool_with_refs(
                    args,
                    query,
                    &clean_turns,
                    refs,
                    max_read_chars,
                )
            },
            |args| search_grounding::from_web_trends_tool(args, query),
            (!history_recall && !memory_command).then_some(|raw: &str| {
                search_grounding::from_directive(raw, query, &clean_turns, memory_ref)
            }),
            (!memory_command).then_some({
                let failed = memory_search_failed.clone();
                move |search: MemorySearch| {
                    let card = search_card.clone();
                    let today = search_day.clone();
                    let failed = failed.clone();
                    async move {
                        match tokio::task::spawn_blocking(move || search.run(&card, &today, source_at))
                            .await
                        {
                            Ok(Ok(lines)) => Some(lines),
                            _ => {
                                failed.store(true, std::sync::atomic::Ordering::Relaxed);
                                None
                            }
                        }
                    }
                }
            }),
            move |note: Option<turn_context::ContextFields>,
                  active_tools: protocol::ToolSet,
                  tool_choice: protocol::ToolChoice,
                  exchanges: Vec<protocol::ToolExchange>| async move {
                chat.complete_bounded_turn(
                    system,
                    turns,
                    protocol::BoundedChat {
                        fields: note,
                        retained_start,
                        capacity: context_length,
                        mode: protocol::ChatMode::Dialog,
                    },
                    active_tools,
                    tool_choice,
                    &exchanges,
                )
                .await
            },
            SearchTarget::run,
            max_read_chars.max(4_000),
        )
        .await
    };
    let latency_ms = elapsed_ms(started);
    memory_unavailable |= memory_search_failed.load(std::sync::atomic::Ordering::Relaxed);
    let mut reply = match result {
        Ok((status_code, raw_text, usage)) => {
            let (cached_input_tokens, total_input_tokens) = usage.map_or((None, None), |usage| {
                (
                    usage.cached_tokens.map(|count| count.min(u32::MAX as u64) as u32),
                    Some(usage.input_tokens.min(u32::MAX as u64) as u32),
                )
            });
            let (voice, raw_text) = crate::api::voice::choice(&raw_text, voice_enabled);
            let mut parsed = parse_model_reply(&raw_text);
            if closing { parsed.followup = None; }
            let requested_sticker = parsed.sticker_keyword.is_some();
            if let Some(state) = followup {
                parsed.restrict_followup(state.wrap_up);
            }
            if history_recall
                && !searched
                && !parsed.has_delivery()
                && parsed.web_search_query.is_some()
            {
                parsed.visible.text = if prefers_english {
                    "I can't quite remember."
                } else {
                    "想不起来了。"
                }
                .into();
            }
            if let Some(target) = forget_request {
                let authorized = parsed.forget.as_deref().is_some_and(|value| target.authorizes(value));
                let archived = if authorized {
                    let user_text = query.to_owned();
                    let committed = tokio::task::spawn_blocking({
                        let card_id = card_id.clone();
                        let today = today.clone();
                        move || match ForgetTarget::from_request(&user_text) {
                            Some(target) => Store::current()?.forget(&card_id, &target, &today, source_at, request_id),
                            None => Ok(false),
                        }
                    }).await;
                    memory_unavailable |= !matches!(committed, Ok(Ok(_)));
                    matches!(committed, Ok(Ok(true)))
                } else {
                    false
                };
                parsed = directives::extract_silent_directives(match (archived, prefers_english) {
                    (true, true) => "I archived that memory.",
                    (true, false) => "那条记忆已经归档。",
                    (false, true) => "I couldn't confirm which memory to archive.",
                    (false, false) => "没有找到能确认的对应记忆。",
                });
            }
            if requested_sticker && !parsed.has_delivery() {
                parsed.silent = true;
            }
            if !parsed.has_delivery() {
                let mut reply =
                    err_reply(status_code, latency_ms, "模型返回内容为空", model, effort);
                reply.memory_unavailable = memory_unavailable;
                return reply;
            }
            let sent_sticker = !current_stickers.is_empty();
            if social {
                if let (Some(id), Some(message)) = (
                    interaction_context.previous_ai_sticker_id,
                    interaction_context.sticker_feedback_message_id,
                ) {
                    let (card, query) = (card_id.clone(), query.to_owned());
                    tokio::task::spawn_blocking(move || {
                        Store::current().and_then(|store| {
                            crate::stickers::feedback(&store, &card, &id, &message, &query, sent_sticker)
                        })
                    });
                }
            }
            let had_sticker_directive = parsed.sticker_keyword.is_some();
            let sticker = if let (Some(conversation), Some(query)) = (
                conversation_id.filter(|_| !sticker_menu.labels.is_empty()), parsed.take_sticker_query(),
            ) {
                let persona = timeline_card.clone();
                let excluded = interaction_context.excluded_sticker_ids.unwrap_or_default();
                tokio::task::spawn_blocking(move || {
                    let store = Store::current().ok()?;
                    let item = sticker_menu.retrieve(&store, &persona, &query, &excluded).ok()??;
                    crate::stickers::archive(item, &conversation).ok()
                }).await.ok().flatten()
            } else { None };
            if sticker.is_none() {
                parsed.discard_localized_sticker_boundary();
            }
            if followup.is_none() && !request_tasks::cancelled(request_id) {
                let allow_steal = social && crate::stickers::playful_context(query);
                for media in current_stickers.iter().take(MAX_IMAGES_PER_TURN) {
                    crate::stickers::schedule_user(timeline_card.clone(), media.clone(), allow_steal);
                }
            }
            if remember_request
                && !parsed.remember.is_empty() {
                    let remember_card = card_id.clone();
                    let user_text: String = query.chars().take(500).collect();
                    let source_day = source_time.map_or(today, |time| time.date_naive().to_string());
                    let committed = tokio::task::spawn_blocking(move || {
                        Store::current()?.remember(&remember_card, parsed.remember, &user_text, &source_day, source_at, request_id)
                    }).await;
                    memory_unavailable |= !matches!(committed, Ok(Ok(())));
                }
            let image_gen_request = parsed.image_gen_request;
            // The character owns short pauses. A comma is not a send action.
            let mut plan = segmentation::ReplyPlan::authored(
                parsed.visible,
                parsed.post_image,
                parsed.image_quote_slot,
                image_gen_request.is_some() || sticker.is_some(),
                parsed.recall.filter(|_| allow_recall),
            );
            if !voice {
                plan.refine(request_id, |input| async move {
                    chat.complete_json_once(
                        segmentation::SYSTEM,
                        &input,
                        segmentation::MAX_OUTPUT_TOKENS,
                        context_length,
                    ).await
                }).await;
            }
            let delivery = plan.finish(&reply_targets);
            let segmentation::Delivery {
                segments,
                post_image_segments,
                reply_text,
                segment_quotes,
                reply_to_message_id,
                recall_directive,
            } = delivery;
            let checkin_delivery = if let Some(event) = &mut checkin {
                let bubbles: Vec<_> = segments.iter().chain(&post_image_segments).cloned().collect();
                match event.prepare_delivery(&bubbles, parsed.checkin) {
                    Ok(witness) => witness,
                    Err(_) => { memory_unavailable = true; None }
                }
            } else { None };
            // A suppressed reaction-only reply has already passed the provider
            // delivery check and can complete quietly.
            let reaction_emoji = parsed.reaction_emoji.filter(|_| {
                keep_reaction(
                    interaction_context.consecutive_reactions,
                    recall_directive.is_some(),
                    interaction_roll,
                    reply_text.is_empty() && image_gen_request.is_none() && sticker.is_none(),
                )
            });

            if had_sticker_directive
                && sticker.is_none()
                && reply_text.is_empty()
                && image_gen_request.is_none()
                && reaction_emoji.is_none()
            {
                let mut reply =
                    err_reply(status_code, latency_ms, "模型返回内容为空", model, effort);
                reply.memory_unavailable = memory_unavailable;
                return reply;
            }
            let silent_completion =
                reaction_emoji.is_none() && reply_text.is_empty()
                && image_gen_request.is_none() && sticker.is_none();
            let followup_delay_sec = parsed.followup.map(|command| {
                command.delay_sec.unwrap_or_else(|| {
                    let gap = time_context.and_then(|context| {
                        let previous = parse_message_time(context.previous_message_at.as_deref())?;
                        Some(source_time?.signed_duration_since(previous).num_milliseconds())
                    });
                    state_attention.unwrap_or_default().with_chat_gap(gap).followup_delay_sec()
                })
            });
            if followup.is_none() {
                let ended_at = now_ms();
                // A topic mentioned by either speaker is not a change in the role's life.
                let cue = parsed.state.filter(|_| !crate::memory::has_scene_direction(query));
                if cue.is_some() || (!memory_command && crate::living_timeline::is_late_night(
                    crate::living_timeline::resolve_local_clock(ended_at, timeline_offset_minutes).minute_of_day,
                )) {
                    // Commit reactive timeline updates off the reply critical path;
                    // Store::write still honors request cancellation.
                    tokio::task::spawn_blocking(move || {
                        if let Ok(store) = Store::current() {
                            let _ = crate::living_timeline::apply_reactive_replan(
                                &store, &timeline_card, ended_at, timeline_offset_minutes, cue.as_ref(),
                                crate::living_timeline::PlanSource::ChatMutation, request_id,
                            );
                        }
                    });
                }
            }
            if let Some((store, card)) =
                deferred_plan.filter(|_| !request_tasks::cancelled(request_id))
            {
                // Start only after the chat and its segmentation have finished. A
                // concurrent replan or proactive worker may already own this day.
                tokio::spawn(async move {
                    if crate::living_timeline::ensure_daily_plan_and_live_state(
                        &store,
                        &card,
                        timeline_now_ms,
                        timeline_offset_minutes,
                    )
                    .await
                    .is_err()
                    {
                        eprintln!("未能保存今日角色日程");
                    }
                });
            }
            ChatReplyResultDto {
                snapshot_requested: None,
                voice_requested: (voice && recall_directive.is_none() && !segments.is_empty()).then_some(true),
                checkin_delivery,
                followup_delay_sec,
                followup_sustain: parsed.followup.map(|command| command.sustain),
                ok: true,
                status_code,
                latency_ms: elapsed_ms(started),
                reply_text,
                segments,
                post_image_segments,
                reaction_emoji,
                silent_completion,
                image_gen_request,
                sticker,
                recall_directive,
                reply_to_message_id,
                segment_quotes: (!segment_quotes.is_empty()).then_some(segment_quotes),
                typing_rhythm: if ["慢热", "斟酌", "犹豫"]
                    .iter()
                    .any(|cue| style.contains(cue))
                    && !memory_command
                    && !history_recall
                    && interaction_roll.is_some_and(|n| n < 64)
                {
                    ReplyTypingRhythm::SinglePause
                } else {
                    ReplyTypingRhythm::Steady
                },
                memory_unavailable,
                error_message: String::new(),
                used_model: model,
                reasoning_effort: effort,
                cached_input_tokens,
                total_input_tokens,
            }
        }
        Err((status_code, msg)) => err_reply(
            status_code,
            latency_ms,
            &recall::sanitize_error_detail(&redact_secret(&msg, &secret)),
            model,
            effort,
        ),
    };
    reply.memory_unavailable = memory_unavailable;
    reply
}
