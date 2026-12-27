use super::*;
use crate::api::chat_completion::{
    decode_context, message_flow, routing, search_grounding, short_followup_tail_fields, window,
    ChatBubbleInput, ReplyQuoteInput, ReplyQuoteSource, ShortFollowupDto,
};
use std::cell::Cell;
use std::future::ready;

const PROTOCOLS: [ApiProtocol; 3] = [
    ApiProtocol::OpenAiCompatible,
    ApiProtocol::Anthropic,
    ApiProtocol::Gemini,
];
const CAPACITY: usize = 8192;
const OUTPUT: usize = CAPACITY / 8;
const NOW: &str = "2026-12-25T12:00:00+08:00";

fn history() -> (String, Vec<ChatTurnInput>) {
    let mut turns: Vec<_> = (0..14)
        .map(|i| {
            text_turn(
                if i % 2 == 0 { "user" } else { "assistant" },
                &format!("S-1{i:02} {}", "江水晚风灯".repeat(90)),
            )
        })
        .collect();
    turns.push(text_turn(
        "user",
        &format!("S-299 {}", "路上见月亮".repeat(60)),
    ));
    (format!("S-001 {}", "听风看云海".repeat(60)), turns)
}

fn chat(protocol: ApiProtocol, endpoint: &str) -> ChatModel<'_> {
    ChatModel {
        protocol,
        endpoint,
        model: "budget-fixture",
        secret: "",
        effort: ReasoningEffort::Off,
        local_time: Some(NOW),
        reply_targets: None,
        prompt_cache_key: None,
    }
}

fn budget_fixture_reply(protocol: ApiProtocol, call: Option<&str>) -> Vec<u8> {
    let body = match (protocol, call) {
        (ApiProtocol::OpenAiCompatible, Some(id)) => json!({"choices":[{"message":{
            "role":"assistant", "tool_calls":[{"id":id,"type":"function","function":{
                "name":"memory_search","arguments":"{\"keyword\":\"S-310\"}"
            }}]
        }, "finish_reason":"tool_calls"}]}),
        (ApiProtocol::Anthropic, Some(id)) => json!({"content":[{
            "type":"tool_use","id":id,"name":"memory_search","input":{"keyword":"S-310"}
        }]}),
        (ApiProtocol::Gemini, Some(id)) => {
            json!({"candidates":[{"content":{"role":"model","parts":[{
                "functionCall":{"id":id,"name":"memory_search","args":{"keyword":"S-310"}}
            }]}}]})
        }
        (_, None) => return fixture_text(protocol, "S-390"),
    };
    response(200, &[&serde_json::to_vec(&body).unwrap()])
}

fn fixture_text(protocol: ApiProtocol, text: &str) -> Vec<u8> {
    let body = match protocol {
        ApiProtocol::OpenAiCompatible => {
            json!({"choices":[{"message":{"role":"assistant","content":text},"finish_reason":"stop"}],"usage":{"prompt_tokens":39}})
        }
        ApiProtocol::Anthropic => {
            json!({"content":[{"type":"text","text":text}],"usage":{"input_tokens":39}})
        }
        ApiProtocol::Gemini => {
            json!({"candidates":[{"content":{"parts":[{"text":text}]}}],"usageMetadata":{"promptTokenCount":39}})
        }
    };
    response(200, &[&serde_json::to_vec(&body).unwrap()])
}

fn budget_fixture_units(payload: &Value) -> usize {
    64 + [
        "system",
        "systemInstruction",
        "messages",
        "contents",
        "tools",
        "toolConfig",
        "tool_choice",
    ]
    .iter()
    .filter_map(|key| payload.get(key))
    .map(|value| {
        let text = value.to_string();
        (text.len() + text.chars().count()).div_ceil(4)
    })
    .sum::<usize>()
}

#[tokio::test]
async fn request_budget_covers_native_tool_definitions_and_two_rounds() {
    let (system, turns) = history();
    for protocol in PROTOCOLS {
        let (endpoint, server) = provider_fixture(vec![
            budget_fixture_reply(protocol, None),
            budget_fixture_reply(protocol, Some("S-311")),
            budget_fixture_reply(protocol, Some("S-312")),
            budget_fixture_reply(protocol, None),
        ])
        .await;
        let model = chat(protocol, &endpoint);
        let mut exchanges = Vec::new();
        let fields = decode_context("[[LUNA_CONTEXT:{\"turn_override\":\"S-210\"}]]");
        for (index, (tool_set, tool_choice)) in [
            (ToolSet::None, ToolChoice::Auto),
            (ToolSet::WebAndMemory, ToolChoice::Auto),
            (ToolSet::WebAndMemory, ToolChoice::Auto),
            (ToolSet::WebAndMemory, ToolChoice::None),
        ]
        .into_iter()
        .enumerate()
        {
            let (_, turn, usage) = model
                .complete_bounded_turn(
                    &system,
                    &turns,
                    BoundedChat {
                        fields: fields.clone(),
                        capacity: CAPACITY,
                        retained_start: 0,
                        mode: ChatMode::Dialog,
                    },
                    tool_set,
                    tool_choice,
                    &exchanges,
                )
                .await
                .unwrap();
            if let Some(call) = turn.tool_calls.first() {
                exchanges.push(ToolExchange {
                    assistant_turn: turn.raw_assistant_turn.unwrap(),
                    results: vec![ToolResult {
                        call_id: call.id.clone(),
                        provider_id: call.provider_id.clone(),
                        name: call.name.clone(),
                        content: format!("S-32{index} {}", "证据来自旧聊".repeat(150)),
                    }],
                });
            } else {
                assert_eq!(turn.text, "S-390");
                assert_eq!(usage.unwrap().input_tokens, 39);
            }
        }
        for (index, (_, payload, bytes)) in server.await.unwrap().into_iter().enumerate() {
            let body = payload.to_string();
            let units = budget_fixture_units(&payload);
            assert!(body.contains("S-001") && body.contains("S-210") && body.contains("S-299"));
            assert_eq!(payload.get("tools").is_some(), index > 0);
            let ids = fixture_result_ids(protocol, &payload);
            assert_eq!(ids, &["S-311", "S-312"][..index.saturating_sub(1)]);
            for id in &ids {
                assert_eq!(body.matches(id).count(), 2);
            }
            assert_eq!(body.contains("S-321"), index >= 2);
            assert_eq!(body.contains("S-322"), index == 3);
            if index == 3 {
                match protocol {
                    ApiProtocol::OpenAiCompatible => assert_eq!(payload["tool_choice"], "none"),
                    ApiProtocol::Anthropic => assert_eq!(payload["tool_choice"]["type"], "none"),
                    ApiProtocol::Gemini => assert_eq!(
                        payload["toolConfig"]["functionCallingConfig"]["mode"],
                        "NONE"
                    ),
                }
            }
            println!("S-300 {protocol:?} round={index} input_estimate={units} output_reserve={OUTPUT} request_bytes={bytes} retained_history_turns={} call_ids={:?}",
                (0..14).filter(|i| body.contains(&format!("S-1{i:02}"))).count(),
                ids);
            assert!(
                units + OUTPUT <= CAPACITY,
                "{protocol:?} round {index}: {units}"
            );
        }
    }
}

fn fixture_result_ids(protocol: ApiProtocol, payload: &Value) -> Vec<&str> {
    let wire = if protocol == ApiProtocol::Gemini {
        &payload["contents"]
    } else {
        &payload["messages"]
    };
    wire.as_array()
        .unwrap()
        .iter()
        .flat_map(|message| match protocol {
            ApiProtocol::OpenAiCompatible => message["tool_call_id"].as_str().into_iter().collect(),
            ApiProtocol::Anthropic => message["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|block| block["tool_use_id"].as_str())
                .collect::<Vec<_>>(),
            ApiProtocol::Gemini => message["parts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|part| part["functionResponse"]["id"].as_str())
                .collect(),
        })
        .collect()
}

#[tokio::test]
async fn request_budget_reselects_after_tool_rejection_and_text_recovery() {
    let (system, mut turns) = history();
    let current = turns.last_mut().unwrap();
    current.reply_quotes = Some(vec![serde_json::from_value(json!({
        "source":"user", "after_bytes":current.content.len(), "text":"S-215", "image_count":0,
    }))
    .unwrap()]);
    for protocol in PROTOCOLS {
        let rejection = match protocol {
            ApiProtocol::OpenAiCompatible => br#"{"error":{"message":"This model does not support tool calling","param":"tools"}}"#.as_slice(),
            ApiProtocol::Anthropic => br#"{"error":{"message":"tools is not supported by this model"}}"#.as_slice(),
            ApiProtocol::Gemini => br#"{"error":{"message":"Unknown field: functionDeclarations"}}"#.as_slice(),
        };
        let (endpoint, server) = provider_fixture(vec![
            response(400, &[rejection]),
            fixture_text(protocol, r#"<tool_call>{"name":"memory_search","arguments":{"keyword":"S-310"}}</tool_call>"#),
            response(429, &[b"{}"]),
            fixture_text(protocol, "S-390"),
        ]).await;
        let model = chat(protocol, &endpoint);
        let local_count = Cell::new(0);
        let (reply, searched) = routing::complete_native_routed_fields(
            None,
            decode_context("[[LUNA_CONTEXT:{\"turn\":{\"turn_override\":\"S-210\"}}]]"),
            false,
            ToolSet::WebAndMemory,
            |_, _| search_grounding::ToolDecision::Blocked("S-214"),
            |_| search_grounding::ToolDecision::Blocked("S-214"),
            None::<fn(&str) -> Option<_>>,
            Some(|_| {
                local_count.set(local_count.get() + 1);
                ready(Some(vec![format!("S-323 {}", "近况见旧聊".repeat(190))]))
            }),
            |fields, tool_set, tool_choice, exchanges| {
                let (system, turns) = (&system, &turns);
                async move {
                    model
                        .complete_bounded_turn(
                            system,
                            turns,
                            BoundedChat {
                                fields,
                                retained_start: 0,
                                capacity: CAPACITY,
                                mode: ChatMode::Dialog,
                            },
                            tool_set,
                            tool_choice,
                            &exchanges,
                        )
                        .await
                }
            },
            |_| -> std::future::Ready<Vec<_>> {
                panic!("the local fixture must make zero web calls")
            },
        )
        .await;
        let (_, text, usage) = reply.unwrap();
        assert_eq!(text, "S-390");
        assert_eq!(usage.unwrap().input_tokens, 39);
        assert_eq!(local_count.get(), 1);
        assert!(!searched);
        let requests = server.await.unwrap();
        assert_eq!(requests[2].1, requests[3].1);
        for (index, (_, payload, bytes)) in requests.iter().enumerate() {
            let body = payload.to_string();
            let units = budget_fixture_units(payload);
            assert!(units + OUTPUT <= CAPACITY);
            assert!(
                body.contains("S-001")
                    && body.contains("S-210")
                    && body.contains("S-215")
                    && body.contains("S-299")
            );
            assert_eq!(payload.get("tools").is_some(), index == 0);
            assert_eq!(body.contains("LUNA_TOOL_FALLBACK"), index == 1);
            assert_eq!(body.contains("S-323"), index >= 2);
            assert!(fixture_result_ids(protocol, payload).is_empty());
            println!("S-324 {protocol:?} attempt={index} input_estimate={units} output_reserve={OUTPUT} request_bytes={bytes}");
        }
        assert!(requests[1].1.to_string().contains("S-102"));
        assert!(!requests[0].1.to_string().contains("S-102"));
    }
}

#[tokio::test]
async fn request_budget_keeps_group_anchor_behind_a_synthetic_trigger() {
    let mut current = text_turn("user", "");
    current.bubbles = Some(vec![ChatBubbleInput {
        text: "S-413".into(),
        sender_name: Some("S-412".into()),
        local_date: Some("2026-12-25".into()),
        local_hhmm: Some("12:00".into()),
        is_current_turn: true,
        ..Default::default()
    }]);
    let turns = [
        text_turn("user", &format!("S-410 {}", "长".repeat(7000))),
        text_turn("assistant", "S-411"),
        current,
        text_turn("assistant", &format!("S-414 {}", "新".repeat(3500))),
        message_flow::synthetic_trigger_turn("S-415"),
    ];
    for protocol in PROTOCOLS {
        let (endpoint, server) = provider_fixture(vec![budget_fixture_reply(protocol, None)]).await;
        let model = chat(protocol, &endpoint);
        let (_, turn, _) = model
            .complete_bounded_turn(
                "S-401",
                &turns,
                BoundedChat {
                    fields: decode_context("[[LUNA_CONTEXT:{\"turn_override\":\"S-402\"}]]"),
                    retained_start: 0,
                    capacity: CAPACITY,
                    mode: ChatMode::Group,
                },
                ToolSet::None,
                ToolChoice::Auto,
                &[],
            )
            .await
            .unwrap();
        assert_eq!(turn.text, "S-390");
        let captures = server.await.unwrap();
        let wire = captures[0].1.to_string();
        for kept in ["S-401", "S-402", "S-412", "S-413", "S-414", "S-415"] {
            assert!(wire.contains(kept));
        }
        assert!(!wire.contains("S-410") && !wire.contains("S-411"));
        assert!(!wire.contains(NOW));
    }
}

const QUOTED_PHOTO: &str = "U01MT1BIT1RP";
const UNQUOTED_PHOTO: &str = "T1RIRVJQSE9UTw==";

fn group_quote_photo_history(current: &str) -> [ChatTurnInput; 5] {
    let photo_bubble = |id: &str, text: &str, data: &str| ChatBubbleInput {
        message_id: Some(id.into()),
        text: text.into(),
        sender_name: Some("S-451".into()),
        images: vec![ChatImageInput {
            mime_type: "image/png".into(),
            base64_data: data.into(),
            file_path: None,
            is_sticker: Some(false),
            source_message_id: Some(id.into()),
        }],
        ..Default::default()
    };
    let mut history = text_turn("user", "");
    history.bubbles = Some(vec![
        photo_bubble("p1", "S-452", QUOTED_PHOTO),
        photo_bubble("p2", "S-453", UNQUOTED_PHOTO),
    ]);
    let mut latest = text_turn("user", "");
    latest.bubbles = Some(vec![ChatBubbleInput {
        text: current.into(),
        sender_name: Some("S-457".into()),
        is_current_turn: true,
        reply_quote: Some(ReplyQuoteInput {
            after_bytes: 0,
            source: ReplyQuoteSource::User,
            text: "S-458".into(),
            image_count: 1,
            target_message_id: Some("p1".into()),
            speaker_name: Some("S-451".into()),
        }),
        ..Default::default()
    }]);
    [
        history,
        text_turn("assistant", &format!("S-454 {}", "旧".repeat(2400))),
        text_turn("user", &format!("S-455 {}", "风".repeat(2000))),
        text_turn("assistant", "S-456"),
        latest,
    ]
}

#[tokio::test]
async fn request_budget_preserves_only_the_quoted_group_photo_when_cropping_history() {
    let turns = group_quote_photo_history("S-459");
    for protocol in PROTOCOLS {
        let (endpoint, server) = provider_fixture(vec![budget_fixture_reply(protocol, None); 2]).await;
        let model = chat(protocol, &endpoint);
        for capacity in [4096, CAPACITY + 512] {
            let (_, reply, _) = model
                .complete_bounded_turn(
                    "S-450",
                    &turns,
                    BoundedChat {
                        fields: decode_context("[[LUNA_CONTEXT:{\"turn\":{\"intent\":\"S-460\"}}]]"),
                        retained_start: 0,
                        capacity,
                        mode: ChatMode::Group,
                    },
                    ToolSet::WebAndGroupMemory,
                    ToolChoice::Auto,
                    &[],
                )
                .await
                .unwrap();
            assert_eq!(reply.text, "S-390");
        }

        let requests = server.await.unwrap();
        for ((_, payload, _), capacity) in requests.iter().zip([4096, CAPACITY + 512]) {
            let wire = payload.to_string();
            let messages = match protocol {
                ApiProtocol::Gemini => &payload["contents"],
                _ => &payload["messages"],
            };
            let latest = messages.as_array().unwrap().last().unwrap().to_string();
            let cropped = capacity == 4096;
            assert!(latest.contains("S-451") && latest.contains("S-458") && latest.contains("S-459"));
            assert!(latest.contains("S-460"));
            for value in ["S-452", "S-454", "S-455", UNQUOTED_PHOTO] {
                assert_eq!(wire.contains(value), !cropped, "{protocol:?} {capacity}: {value}");
            }
            assert_eq!(wire.matches(QUOTED_PHOTO).count(), 1, "{protocol:?} {capacity}");
            assert_eq!(latest.contains(QUOTED_PHOTO), cropped);
            assert_eq!(latest.contains(message_flow::FALLBACK_LABEL_QUOTED_HISTORY), cropped);
            assert!(payload.get("tools").is_some());
            let image_units = window::IMAGE_UNITS * if cropped { 1 } else { 2 };
            assert!(budget_fixture_units(payload) + image_units + 512 <= capacity);
        }
    }
}

#[tokio::test]
async fn request_budget_rejects_group_turn_when_its_quoted_photo_does_not_fit() {
    let turns = group_quote_photo_history(&format!("S-461 {}", "月".repeat(2100)));
    for protocol in PROTOCOLS {
        let (endpoint, server) = provider_fixture(vec![budget_fixture_reply(protocol, None)]).await;
        let model = chat(protocol, &endpoint);
        let request = |turns| {
            model.complete_bounded_turn(
                "S-450",
                turns,
                BoundedChat {
                    fields: None,
                    retained_start: 0,
                    capacity: 4096,
                    mode: ChatMode::Group,
                },
                ToolSet::WebAndGroupMemory,
                ToolChoice::Auto,
                &[],
            )
        };
        assert_eq!(
            request(&turns).await.unwrap_err(),
            (0, window::CAPACITY_ERROR.into()),
            "{protocol:?}",
        );

        let mut text_only = turns.clone();
        for turn in &mut text_only {
            message_flow::clear_turn_images(turn);
        }
        let (_, reply, _) = request(&text_only).await.unwrap();
        assert_eq!(reply.text, "S-390");
        let requests = server.await.unwrap();
        assert!(requests[0].1.to_string().contains("S-461"));
    }
}

#[tokio::test]
async fn request_budget_keeps_text_call_photo_or_reports_capacity_error() {
    const PHOTO: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRdcAAAAASUVORK5CYII=";
    let mut photo = text_turn("user", &format!("S-433 {}", "湖".repeat(2250)));
    photo.images.push(ChatImageInput {
        mime_type: "image/png".into(),
        base64_data: PHOTO.into(),
        file_path: None,
        is_sticker: None,
        source_message_id: None,
    });
    let turns = [
        text_turn("user", &format!("S-431 {}", "旧".repeat(3900))),
        text_turn("assistant", "S-432"),
        photo,
        text_turn("assistant", "S-434"),
        text_turn("user", &format!("S-435 {}", "新".repeat(610))),
    ];
    for protocol in PROTOCOLS {
        let (endpoint, server) = provider_fixture(vec![budget_fixture_reply(protocol, None)]).await;
        let model = chat(protocol, &endpoint);
        let call = |capacity| {
            model.complete_bounded_turn(
                "S-430",
                &turns,
                BoundedChat {
                    fields: None,
                    retained_start: 0,
                    capacity,
                    mode: ChatMode::Call,
                },
                ToolSet::None,
                ToolChoice::Auto,
                &[],
            )
        };
        assert_eq!(
            call(4096).await.unwrap_err(),
            (0, window::CAPACITY_ERROR.into()),
            "{protocol:?}",
        );
        let (_, reply, _) = call(CAPACITY).await.unwrap();
        assert_eq!(reply.text, "S-390");

        let requests = server.await.unwrap();
        let payload = &requests[0].1;
        let wire = payload.to_string();
        assert!(!wire.contains("S-431") && !wire.contains("S-432"));
        for id in ["S-430", "S-433", "S-434", "S-435"] {
            assert!(wire.contains(id), "{protocol:?}: {id}");
        }
        assert_eq!(wire.matches(PHOTO).count(), 1);
        assert!(budget_fixture_units(payload) + window::IMAGE_UNITS + OUTPUT <= CAPACITY);
    }
}

#[tokio::test]
async fn request_budget_keeps_short_followup_after_its_user_and_assistant_turns() {
    let turns = [
        text_turn("user", &format!("S-441 {}", "旧".repeat(4600))),
        text_turn("assistant", "S-442"),
        text_turn("user", &format!("S-443 {}", "问".repeat(600))),
        text_turn("assistant", &format!("S-444 {}", "答".repeat(650))),
    ];
    let timeline = format!("S-445 {}", "暮".repeat(1500));
    let fields = short_followup_tail_fields(
        ShortFollowupDto {
            elapsed_sec: 20,
            budget_sec: 30,
            sustain: false,
            wrap_up: true,
        },
        [("status".into(), json!({"live_timeline": timeline}))].into_iter().collect(),
    );
    for protocol in PROTOCOLS {
        let (endpoint, server) = provider_fixture(vec![budget_fixture_reply(protocol, None)]).await;
        let model = chat(protocol, &endpoint);
        let (_, reply, _) = model
            .complete_bounded_turn(
                "S-440",
                &turns,
                BoundedChat {
                    fields: Some(fields.clone()),
                    retained_start: 0,
                    capacity: CAPACITY,
                    mode: ChatMode::Followup,
                },
                ToolSet::None,
                ToolChoice::Auto,
                &[],
            )
            .await
            .unwrap();
        assert_eq!(reply.text, "S-390");

        let requests = server.await.unwrap();
        let payload = &requests[0].1;
        let messages = match protocol {
            ApiProtocol::Gemini => &payload["contents"],
            _ => &payload["messages"],
        }
        .as_array()
        .unwrap();
        let offset = usize::from(protocol == ApiProtocol::OpenAiCompatible);
        let [user, assistant, tail] = &messages[offset..] else {
            panic!("{protocol:?} must keep one exchange and the follow-up signal");
        };
        assert_eq!(user["role"], "user");
        assert_eq!(assistant["role"], if protocol == ApiProtocol::Gemini { "model" } else { "assistant" });
        assert!(user.to_string().contains("S-443") && assistant.to_string().contains("S-444"));
        assert_eq!(tail["role"], "user");
        let context = match protocol {
            ApiProtocol::OpenAiCompatible => &tail["content"],
            ApiProtocol::Anthropic => &tail["content"][0]["text"],
            ApiProtocol::Gemini => &tail["parts"][0]["text"],
        };
        assert_eq!(decode_context(context.as_str().unwrap()).unwrap(), fields);
        assert!(!payload.to_string().contains(NOW));
        assert!(budget_fixture_units(payload) + OUTPUT <= CAPACITY);
    }
}

#[tokio::test]
async fn request_budget_never_sends_when_required_content_exceeds_capacity() {
    let (system, turns) = history();
    for protocol in PROTOCOLS {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!(
            "http://{}/v1/chat/completions",
            listener.local_addr().unwrap()
        );
        let model = chat(protocol, &endpoint);
        let fields = decode_context(&format!(
            "[[LUNA_CONTEXT:{{\"search_results\":\"S-421 {}\"}}]]",
            "证据".repeat(4096)
        ));
        let reply = model
            .complete_bounded_turn(
                &system,
                &turns,
                BoundedChat {
                    fields,
                    retained_start: 0,
                    capacity: CAPACITY,
                    mode: ChatMode::Dialog,
                },
                ToolSet::None,
                ToolChoice::Auto,
                &[],
            )
            .await;
        assert_eq!(reply.unwrap_err(), (0, window::CAPACITY_ERROR.into()));
        assert!(
            tokio::time::timeout(Duration::from_millis(20), listener.accept())
                .await
                .is_err()
        );
    }
}

#[test]
fn context_overflow_parser_extracts_provider_limits_and_prompts() {
    let openai = r#"{"error":{"message":"This model's maximum context length is 32768 tokens. However, your messages resulted in 41234 tokens.","code":"context_length_exceeded"}}"#;
    assert_eq!(
        capabilities::parse_context_overflow(openai),
        Some(capabilities::ContextOverflowInfo {
            limit_tokens: Some(32768),
            prompt_tokens: Some(41234),
        })
    );
    let anthropic = r#"{"error":{"type":"invalid_request_error","message":"prompt is too long: 135210 tokens > 128000 maximum"}}"#;
    assert_eq!(
        capabilities::parse_context_overflow(anthropic),
        Some(capabilities::ContextOverflowInfo {
            limit_tokens: Some(128000),
            prompt_tokens: Some(135210),
        })
    );
    let generic = r#"{"error":{"code":"context_length_exceeded","message":"context_length_exceeded"}}"#;
    assert_eq!(
        capabilities::parse_context_overflow(generic),
        Some(capabilities::ContextOverflowInfo {
            limit_tokens: None,
            prompt_tokens: None,
        })
    );
    assert_eq!(
        capabilities::parse_context_overflow(r#"{"error":{"message":"quota exceeded"}}"#),
        None
    );
}

#[tokio::test]
async fn context_overflow_retries_with_trimmed_history_without_losing_current_turn() {
    let (system, turns) = history();
    let (endpoint, server) = provider_fixture(vec![
        response(
            400,
            &[br#"{"error":{"code":"context_length_exceeded","message":"context_length_exceeded"}}"#],
        ),
        fixture_text(ApiProtocol::OpenAiCompatible, "S-900"),
    ])
    .await;
    let model = chat(ApiProtocol::OpenAiCompatible, &endpoint);
    let reply = model
        .complete_bounded_turn(
            &system,
            &turns,
            BoundedChat {
                fields: None,
                retained_start: 0,
                capacity: CAPACITY,
                mode: ChatMode::Dialog,
            },
            ToolSet::None,
            ToolChoice::Auto,
            &[],
        )
        .await;
    assert_eq!(reply.unwrap().1.text, "S-900");
    let requests = server.await.unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[1].2 < requests[0].2);
    assert!(requests[1].1.to_string().contains("S-299"));
}
