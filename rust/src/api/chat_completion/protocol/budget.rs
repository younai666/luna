use super::*;
use crate::api::chat_completion::{turn_context::ContextFields, window};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::api::chat_completion) enum ChatMode {
    Dialog,
    Followup,
    Group,
    Call,
}

pub(in crate::api::chat_completion) struct BoundedChat {
    pub fields: Option<ContextFields>,
    pub retained_start: u32,
    pub capacity: usize,
    pub mode: ChatMode,
}

impl ChatModel<'_> {
    pub(in crate::api::chat_completion) async fn complete_bounded_turn(
        &self,
        system: &str,
        turns: &[ChatTurnInput],
        request: BoundedChat,
        tool_set: ToolSet,
        tool_choice: ToolChoice,
        exchanges: &[ToolExchange],
    ) -> DetailedTurnReply {
        if turns.is_empty() {
            return Err((0, "消息内容不能为空".into()));
        }
        let can_strip = match request.mode {
            ChatMode::Group => turns.iter().any(message_flow::turn_has_images),
            ChatMode::Dialog => turns.iter().any(message_flow::turn_has_stickers),
            ChatMode::Followup | ChatMode::Call => false,
        };
        if !can_strip || self.accepts_vision() {
            let result = self
                .send_bounded(system, turns, &request, tool_set, tool_choice, exchanges)
                .await;
            if !can_strip
                || !result
                    .as_ref()
                    .is_err_and(|(status, error)| self.record_vision_error(*status, error))
            {
                return result;
            }
        }
        let mut text = turns.to_vec();
        for turn in &mut text {
            if request.mode == ChatMode::Group {
                message_flow::clear_turn_images(turn);
            } else {
                message_flow::strip_turn_stickers(turn);
            }
        }
        self.send_bounded(system, &text, &request, tool_set, tool_choice, exchanges)
            .await
    }

    async fn send_bounded(
        &self,
        system: &str,
        turns: &[ChatTurnInput],
        request: &BoundedChat,
        tool_set: ToolSet,
        tool_choice: ToolChoice,
        exchanges: &[ToolExchange],
    ) -> DetailedTurnReply {
        let group = request.mode == ChatMode::Group;
        let followup = request.mode == ChatMode::Followup;
        let has_history = !exchanges.is_empty();
        let keep_from = required_turn(turns, request.mode);
        self.send_attempts(Value::Null, has_history, |body, known| {
            let make_payload = |start, tail: Option<&str>| {
                let local_time = if group || followup {
                    None
                } else {
                    self.local_time
                };
                let (wire, patches) = request::build_provider_window(
                    self.protocol,
                    &turns[start..],
                    if group { &turns[..start] } else { &[] },
                    local_time,
                    tail.filter(|_| !followup),
                    !system.is_empty(),
                );
                let mut payload = self.conversation_payload(
                    system,
                    wire,
                    tail.filter(|_| followup),
                    group,
                    tool_set,
                    tool_choice,
                    exchanges,
                );
                self.apply_capabilities(&mut payload, known, tool_set, tool_choice, has_history);
                let reserve = self.reserve_output(&mut payload, request, tool_set, has_history);
                (payload, patches, reserve)
            };

            // Count the shaped request, without variable context. The history slice
            // retains its protocol wrappers, and tool history is outside that slice.
            let (draft, patches, reserve) = make_payload(0, None);
            let input_limit = request.capacity.saturating_sub(reserve);
            let draft_units = input_units(self.protocol, &draft, patches.len());
            if draft_units <= input_limit && request.fields.is_none() {
                *body = draft;
                return Ok(Cow::Owned(patches));
            }
            let offset =
                usize::from(self.protocol == ApiProtocol::OpenAiCompatible && !system.is_empty());
            let mut costs: Vec<_> = messages(self.protocol, &draft)[offset..offset + turns.len()]
                .iter()
                .map(message_units)
                .collect();
            for patch in patches {
                costs[patch.turn_index - offset] += window::IMAGE_UNITS;
            }
            let fixed = draft_units - costs.iter().sum::<usize>();
            let mut left = input_limit.saturating_sub(fixed);
            drop(draft);

            loop {
                let mut fields = request.fields.clone();
                let kept = window::prepare_costed(
                    turns,
                    &costs,
                    request.retained_start,
                    left,
                    keep_from,
                    &mut fields,
                )?;
                let tail = fields.and_then(crate::api::chat_completion::encode_context);
                let start = turns.len() - kept.len();
                let (payload, patches, _) = make_payload(start, tail.as_deref());
                let cost = input_units(self.protocol, &payload, patches.len());
                let excess = cost.saturating_sub(input_limit);
                if excess == 0 {
                    *body = payload;
                    return Ok(Cow::Owned(patches));
                }
                // A new first message may gain a date anchor and adding depth-0
                // context or carrying a quoted photo can change the envelope.
                if group && start > 0 {
                    let selected = costs[start..].iter().sum::<usize>()
                        + tail.as_deref().map_or(0, window::units);
                    left = left.min(selected);
                }
                left = left
                    .checked_sub(excess)
                    .ok_or_else(|| (0, window::CAPACITY_ERROR.into()))?;
            }
        })
        .await
    }

    fn reserve_output(
        &self,
        payload: &mut Value,
        request: &BoundedChat,
        tool_set: ToolSet,
        has_history: bool,
    ) -> usize {
        let group = request.mode == ChatMode::Group;
        let visible = (request.capacity / 8).clamp(512, 8192) as u32;
        let actual_tools = if payload.get("tools").is_some() {
            tool_set
        } else {
            ToolSet::None
        };
        let group_output = Self::group_output(actual_tools, has_history);
        match self.protocol {
            ApiProtocol::Anthropic => {
                let thinking = payload["thinking"]["budget_tokens"]
                    .as_u64()
                    .unwrap_or_default() as u32;
                let visible = if group {
                    group_output
                } else {
                    visible.min(if thinking > 0 {
                        2048
                    } else {
                        ANTHROPIC_CHAT_TOKENS
                    })
                };
                payload["max_tokens"] = json!(visible + thinking);
                (visible + thinking) as usize
            }
            ApiProtocol::Gemini => {
                let thinking = payload["generationConfig"]["thinkingConfig"]["thinkingBudget"]
                    .as_u64()
                    .unwrap_or_default() as u32;
                if group {
                    payload["generationConfig"]["maxOutputTokens"] = json!(group_output + thinking);
                    (group_output + thinking) as usize
                } else {
                    // Keep the configured text endpoint's generation defaults.
                    (visible + thinking) as usize
                }
            }
            ApiProtocol::OpenAiCompatible => {
                let reasoning = if payload.get("reasoning_effort").is_some() {
                    self.openai_reasoning_allowance()
                } else {
                    0
                };
                if group {
                    payload["max_tokens"] = json!(group_output + reasoning);
                    (group_output + reasoning) as usize
                } else {
                    (visible + reasoning) as usize
                }
            }
        }
    }
}

fn required_turn(turns: &[ChatTurnInput], mode: ChatMode) -> usize {
    turns
        .iter()
        .position(|turn| {
            (mode == ChatMode::Call && message_flow::turn_has_images(turn))
                || turn
                    .bubbles
                    .as_ref()
                    .is_some_and(|bubbles| bubbles.iter().any(|bubble| bubble.is_current_turn))
        })
        .unwrap_or_else(|| {
            if mode == ChatMode::Group
                && turns.last().is_some_and(|turn| {
                    turn.bubbles.as_ref().is_some_and(|bubbles| {
                        !bubbles.is_empty() && bubbles.iter().all(|b| {
                            b.kind == crate::api::chat_completion::ChatBubbleKind::SyntheticTrigger
                        })
                    })
                })
            {
                turns.len().saturating_sub(2)
            } else {
                turns.len()
            }
        })
}

fn messages(protocol: ApiProtocol, payload: &Value) -> &[Value] {
    let key = if protocol == ApiProtocol::Gemini {
        "contents"
    } else {
        "messages"
    };
    payload[key].as_array().expect("provider messages")
}

fn message_units(message: &Value) -> usize {
    window::json_units(message) + 1 // array delimiter
}

pub(super) fn input_units(protocol: ApiProtocol, payload: &Value, images: usize) -> usize {
    // Approximate tokenizer cost, with a fixed allowance for provider-side framing.
    // The wire uses empty image placeholders here. Count the visual input budget
    // instead of treating the base64 transport as text consumed by a tokenizer.
    64 + images * window::IMAGE_UNITS
        + messages(protocol, payload)
            .iter()
            .map(message_units)
            .sum::<usize>()
        + [
            "system",
            "systemInstruction",
            "tools",
            "toolConfig",
            "tool_choice",
        ]
        .into_iter()
        .filter_map(|key| payload.get(key))
        .map(window::json_units)
        .sum::<usize>()
}
