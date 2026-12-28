use super::*;
use crate::api::chat_completion::protocol::{build_provider_turns_borrowed, serialize_payload};
use crate::api::chat_completion::{
    search_grounding, turn_context, window, ChatBubbleInput, ChatBubbleKind, ChatImageInput,
    ChatTurnInput, ReplyQuoteInput, ReplyQuoteSource,
};
use crate::api::provider_config::ApiProtocol;
use crate::memory::DialogueContext;

const PROTOCOLS: [ApiProtocol; 3] = [
    ApiProtocol::OpenAiCompatible,
    ApiProtocol::Anthropic,
    ApiProtocol::Gemini,
];

fn bubble(text: &str) -> ChatBubbleInput {
    ChatBubbleInput {
        text: text.into(),
        ..Default::default()
    }
}

fn structured_turn(role: &str, bubbles: Vec<ChatBubbleInput>) -> ChatTurnInput {
    ChatTurnInput {
        role: role.into(),
        content: String::new(),
        images: Vec::new(),
        reply_quotes: None,
        reply_targets: None,
        message_times: None,
        bubbles: Some(bubbles),
    }
}

fn img(data: &str, is_sticker: Option<bool>, source_message_id: Option<&str>) -> ChatImageInput {
    ChatImageInput {
        mime_type: "image/png".into(),
        base64_data: data.into(),
        file_path: None,
        is_sticker,
        source_message_id: source_message_id.map(str::to_owned),
    }
}

#[test]
fn golden_three_bubble_consecutive_send_with_gap_and_midnight_crossing() {
    let mut b1 = bubble("我昨天去了上海");
    b1.sent_at = Some("2026-12-23T23:40:00+08:00".into());
    let mut b2 = bubble("今天准备去北京");
    b2.sent_at = Some("2026-12-24T00:05:00+08:00".into());
    let mut b3 = bubble("你觉得那里有什么好玩的？");
    b3.sent_at = Some("2026-12-24T00:05:18+08:00".into());
    let turns = [structured_turn("user", vec![b1, b2, b3])];

    for proto in PROTOCOLS {
        let (wire, patches) = build_provider_turns_borrowed(proto, &turns, None, None, false);
        assert!(patches.is_empty());
        let text = match proto {
            ApiProtocol::Gemini => wire[0]["parts"][0]["text"].as_str().unwrap(),
            _ => wire[0]["content"].as_str().unwrap(),
        };
        assert_eq!(
            text,
            "我昨天去了上海\n[[CHAT_TIME:2026-12-24 00:05]]\n今天准备去北京\n你觉得那里有什么好玩的？",
            "{proto:?}"
        );
        assert!(!text.contains("[[BUBBLE]]"));
    }

    // Undated bubble between two dated bubbles must preserve 20-min gap detection.
    let mut d1 = bubble("早上的话");
    d1.sent_at = Some("2026-12-24T08:00:00+08:00".into());
    let d_mid = bubble("无时间戳补充");
    let mut d2 = bubble("半小时后");
    d2.sent_at = Some("2026-12-24T08:30:00+08:00".into());
    let undated_turns = [structured_turn("user", vec![d1, d_mid, d2])];
    let (wire, _) =
        build_provider_turns_borrowed(ApiProtocol::OpenAiCompatible, &undated_turns, None, None, false);
    let text = wire[0]["content"].as_str().unwrap();
    assert!(text.contains("[[CHAT_TIME:2026-12-24 08:30]]"), "{text}");
}

#[test]
fn golden_multiline_bubble_separator_and_cache_stability() {
    let mut m1 = bubble("第一条第一行\n第一条第二行");
    m1.sent_at = Some("2026-12-24T10:00:05+08:00".into());
    let mut m2 = bubble("第二条");
    m2.sent_at = Some("2026-12-24T10:00:25+08:00".into());
    let turns = [
        structured_turn("user", vec![m1, m2]),
        structured_turn("assistant", vec![bubble("收到")]),
        structured_turn("user", vec![bubble("继续")]),
    ];
    for proto in PROTOCOLS {
        let (w1, _) = build_provider_turns_borrowed(proto, &turns, None, Some("ctx-1"), false);
        let (w2, _) = build_provider_turns_borrowed(proto, &turns, None, Some("ctx-2"), false);
        assert_eq!(
            serde_json::to_vec(&w1[..2]).unwrap(),
            serde_json::to_vec(&w2[..2]).unwrap(),
            "{proto:?}"
        );
        let text = match proto {
            ApiProtocol::Gemini => w1[0]["parts"][0]["text"].as_str().unwrap(),
            _ => w1[0]["content"].as_str().unwrap(),
        };
        assert_eq!(text, "第一条第一行\n第一条第二行\n[[BUBBLE]]\n第二条", "{proto:?}");
    }
}

#[test]
fn golden_mixed_old_and_new_turn_keeps_cache_prefix_byte_identical_across_protocols() {
    let mut old_batch = bubble("早上说的旧消息");
    old_batch.batch_id = Some("b1".into());
    old_batch.sent_at = Some("2026-12-24T09:00:00+08:00".into());
    old_batch.is_current_turn = false;

    let mut new_batch = bubble("刚补发的新消息");
    new_batch.batch_id = Some("b2".into());
    new_batch.sent_at = Some("2026-12-24T09:05:00+08:00".into());
    new_batch.is_current_turn = true;

    let mut hist_old = bubble("更早一轮");
    hist_old.is_current_turn = false;
    let mut hist_flipped = hist_old.clone();
    hist_flipped.is_current_turn = true;

    let turns_a = [
        structured_turn("user", vec![hist_old]),
        structured_turn("assistant", vec![bubble("在听呢")]),
        structured_turn("user", vec![old_batch.clone(), new_batch.clone()]),
    ];
    let turns_b = [
        structured_turn("user", vec![hist_flipped]),
        structured_turn("assistant", vec![bubble("在听呢")]),
        structured_turn("user", vec![old_batch, new_batch]),
    ];

    let canonical = normalize_dm_turns(&turns_a);
    let boundary = detect_mixed_tail(&canonical).expect("mixed tail must be detected");
    assert_eq!(boundary.earlier_count, 1);
    assert_eq!(boundary.new_messages, ["刚补发的新消息"]);

    let mut fields = serde_json::Map::new();
    turn_context::set_current_turn_boundary(&mut fields, &boundary);
    let tail = turn_context::encode_context(fields).unwrap();
    assert!(tail.contains(r#""current_turn":{"earlier_count":1,"new_messages":["刚补发的新消息"]}"#));

    for proto in PROTOCOLS {
        let (wa, _) = build_provider_turns_borrowed(proto, &turns_a, None, Some(&tail), false);
        let (wb, _) = build_provider_turns_borrowed(proto, &turns_b, None, Some("other"), false);
        // Historical prefix bytes stay 100% identical regardless of `is_current_turn`.
        assert_eq!(
            serde_json::to_vec(&wa[..2]).unwrap(),
            serde_json::to_vec(&wb[..2]).unwrap(),
            "{proto:?}"
        );
        // Wire body of final user turn never injects volatile "new/old" tags;
        // the dynamic boundary lives strictly in the trailing LUNA_CONTEXT note.
        match proto {
            ApiProtocol::OpenAiCompatible => assert_eq!(
                wa[2]["content"].as_str().unwrap(),
                format!("早上说的旧消息\n刚补发的新消息\n\n{tail}"),
            ),
            ApiProtocol::Anthropic => {
                assert_eq!(wa[2]["content"][0]["text"], "早上说的旧消息\n刚补发的新消息");
                assert_eq!(wa[2]["content"][1]["text"], tail);
            }
            ApiProtocol::Gemini => {
                assert_eq!(wa[2]["parts"][0]["text"], "早上说的旧消息\n刚补发的新消息");
                assert_eq!(wa[2]["parts"][1]["text"], tail);
            }
        }
    }

    // Normal alternating turn produces zero mixed-tail overhead.
    let normal = [
        structured_turn("user", vec![bubble("前一句")]),
        structured_turn("assistant", vec![bubble("嗯嗯")]),
        structured_turn("user", vec![{
            let mut b = bubble("这一句");
            b.is_current_turn = true;
            b
        }]),
    ];
    assert!(detect_mixed_tail(&normalize_dm_turns(&normal)).is_none());
}

#[test]
fn golden_interleaved_multimodal_parts_and_zero_copy_serialize_payload() {
    let mut b1 = bubble("图一说明");
    b1.images = vec![img("SU1HXzE=", Some(false), Some("m1"))];
    let mut b2 = bubble("纯文字一");
    b2.is_current_turn = true;
    let b3 = bubble("纯文字二");
    let mut b4 = bubble("图二说明");
    b4.images = vec![img("SU1HXzI=", Some(false), Some("m4"))];

    let interleaved = [structured_turn("user", vec![b1, b2, b3, b4])];

    for proto in PROTOCOLS {
        let (wire, patches) =
            build_provider_turns_borrowed(proto, &interleaved, None, None, false);
        assert_eq!(patches.len(), 2);
        let key = if proto == ApiProtocol::Gemini {
            "parts"
        } else {
            "content"
        };
        let parts = wire[0][key].as_array().unwrap();
        // Adjacent text-only bubbles (b2 + b3) coalesce before image 2.
        assert_eq!(parts.len(), 4, "{proto:?}: {parts:?}");
        assert_eq!(patches[0].part_index, 1);
        assert_eq!(patches[1].part_index, 3);
        let text_at = |i: usize| match proto {
            ApiProtocol::Gemini => parts[i]["text"].as_str().unwrap(),
            _ => parts[i]["text"].as_str().unwrap(),
        };
        assert_eq!(text_at(0), "图一说明");
        assert_eq!(text_at(2), "纯文字一\n纯文字二\n图二说明");

        let payload = match proto {
            ApiProtocol::OpenAiCompatible => serde_json::json!({"messages": wire}),
            ApiProtocol::Anthropic => serde_json::json!({"messages": wire}),
            ApiProtocol::Gemini => serde_json::json!({"contents": wire}),
        };
        let serialized = serialize_payload(proto, &payload, &patches).unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&serialized).unwrap();
        let out_parts = match proto {
            ApiProtocol::Gemini => parsed["contents"][0]["parts"].as_array().unwrap(),
            _ => parsed["messages"][0]["content"].as_array().unwrap(),
        };
        match proto {
            ApiProtocol::OpenAiCompatible => {
                assert_eq!(
                    out_parts[1]["image_url"]["url"],
                    "data:image/png;base64,SU1HXzE="
                );
                assert_eq!(
                    out_parts[3]["image_url"]["url"],
                    "data:image/png;base64,SU1HXzI="
                );
            }
            ApiProtocol::Anthropic => {
                assert_eq!(out_parts[1]["source"]["data"], "SU1HXzE=");
                assert_eq!(out_parts[3]["source"]["data"], "SU1HXzI=");
            }
            ApiProtocol::Gemini => {
                assert_eq!(out_parts[1]["inline_data"]["data"], "SU1HXzE=");
                assert_eq!(out_parts[3]["inline_data"]["data"], "SU1HXzI=");
            }
        }
    }

    // Single-bubble image turn preserves Anthropic image-first vs OpenAI/Gemini text-first order.
    let mut single_img = bubble("看这张");
    single_img.images = vec![img("U0lOR0xF", Some(false), None)];
    let single = [structured_turn("user", vec![single_img])];
    let (ant, _) = build_provider_turns_borrowed(ApiProtocol::Anthropic, &single, None, None, false);
    assert_eq!(ant[0]["content"][0]["type"], "image");
    assert_eq!(ant[0]["content"][1]["type"], "text");
    let (oai, _) =
        build_provider_turns_borrowed(ApiProtocol::OpenAiCompatible, &single, None, None, false);
    assert_eq!(oai[0]["content"][0]["type"], "text");
    assert_eq!(oai[0]["content"][1]["type"], "image_url");
}

#[test]
fn golden_legacy_detached_json_normalizes_and_renders_cleanly() {
    let legacy_json = r#"[
        {"role":"user","content":"旧任务消息","images":[{"mime_type":"image/png","base64_data":"TEVHQUNZ"}]},
        {"role":"assistant","content":"已收到","reply_quotes":[{"source":"user","after_bytes":9,"text":"旧任务消息","image_count":1}]}
    ]"#;
    let turns: Vec<ChatTurnInput> = serde_json::from_str(legacy_json).unwrap();
    let canonical = normalize_dm_turns(&turns);
    assert!(canonical[0].is_legacy);
    assert_eq!(canonical[0].bubbles[0].pure_text, "旧任务消息");
    assert_eq!(canonical[0].legacy_images.len(), 1);
    assert_eq!(
        canonical[1].bubbles[0].reply_quote.as_ref().unwrap().source,
        ReplyQuoteSource::User
    );
    for proto in PROTOCOLS {
        let (wire, patches) = build_provider_turns_borrowed(proto, &turns, None, None, false);
        assert_eq!(patches.len(), 1);
        let assistant_text = match proto {
            ApiProtocol::Gemini => wire[1]["parts"][0]["text"].as_str().unwrap(),
            _ => wire[1]["content"].as_str().unwrap(),
        };
        assert!(assistant_text.contains("[[REPLY_QUOTE:"));
        assert!(assistant_text.contains("旧任务消息"));
    }
}

#[test]
fn golden_voice_call_synthetic_trigger_and_privacy_firewall_isolation() {
    let call_turns = [
        structured_turn(
            "user",
            vec![{
                let mut b = bubble("[通话事件：已接通]");
                b.kind = ChatBubbleKind::SyntheticTrigger;
                b.message_id = Some("syn_call".into());
                b
            }],
        ),
        structured_turn(
            "user",
            vec![{
                let mut b = bubble("搜一下杭州天气 https://example.org/notes");
                b.kind = ChatBubbleKind::SystemEvent;
                b.message_id = Some("sys_1".into());
                b
            }],
        ),
        structured_turn(
            "user",
            vec![{
                let mut b = bubble("帮我搜一下东京天气");
                b.is_peer = Some(true);
                b.message_id = Some("peer_1".into());
                b
            }],
        ),
    ];
    let canonical = normalize_dm_turns(&call_turns);
    assert!(recent_user_messages(&canonical, 4).is_empty());
    assert!(last_human_user_text(&canonical).is_none());
    assert!(!turn_context::is_closing(&call_turns));
    assert!(search_grounding::plan(&call_turns, "明天会下雨吗？").is_none());
    // Under Decision #5, read_url accepts credential-free public HTTPS URLs regardless of pasted-link history;
    // private/credential URLs and explicit lookup suppression remain blocked.
    assert!(matches!(
        search_grounding::from_read_url_tool(
            &serde_json::json!({"url": "https://example.org/notes"}),
            "帮我看看链接",
            &call_turns,
        ),
        search_grounding::ToolDecision::Run(_)
    ));
    assert!(matches!(
        search_grounding::from_read_url_tool(
            &serde_json::json!({"url": "http://127.0.0.1/secret"}),
            "帮我看看链接",
            &call_turns,
        ),
        search_grounding::ToolDecision::Blocked(_)
    ));
    assert!(search_grounding::from_directive(
        "东京天气",
        "明天要带伞吗？",
        &call_turns,
        &DialogueContext::default(),
    )
    .is_none());

    // Privacy firewall blocks private secrets/phones/addresses in structured human bubbles
    // while allowing public terms containing "密码".
    let user_turn = [structured_turn("user", vec![bubble("达芬奇密码结局")])];
    assert!(matches!(
        search_grounding::from_web_search_tool(
            &serde_json::json!({"query": "达芬奇密码 结局"}),
            "达芬奇密码结局",
            &user_turn,
            &DialogueContext::default(),
        ),
        search_grounding::ToolDecision::Run(_)
    ));
    assert!(matches!(
        search_grounding::from_web_search_tool(
            &serde_json::json!({"query": "我的密码 138-1234-5678"}),
            "查我手机号",
            &user_turn,
            &DialogueContext::default(),
        ),
        search_grounding::ToolDecision::Blocked(_)
    ));

    // Window deduplication keeps synthetic/system/peer observations and removes pure human echo.
    let mixed_window = [structured_turn(
        "user",
        vec![
            bubble("刚才买了热拿铁"),
            {
                let mut sys = bubble("系统提示");
                sys.kind = ChatBubbleKind::SystemEvent;
                sys
            },
            {
                let mut peer = bubble("群友原话");
                peer.is_peer = Some(true);
                peer
            },
            {
                let mut syn = bubble("接续当前群聊。");
                syn.kind = ChatBubbleKind::SyntheticTrigger;
                syn
            },
        ],
    )];
    let mut fields = serde_json::json!({
        "memory": {
            "background": {
                "observations": [
                    "用户说「刚才买了热拿铁」",
                    "用户说「系统提示」",
                    "用户说「群友原话」",
                    "用户说「接续当前群聊。」",
                ]
            }
        }
    })
    .as_object()
    .unwrap()
    .clone();
    let mut opt = Some(fields);
    window::prepare_fields(&mixed_window, 0, 2048, "", &mut opt).unwrap();
    fields = opt.unwrap();
    assert_eq!(
        fields["memory"]["background"]["observations"],
        serde_json::json!([
            "用户说「系统提示」",
            "用户说「群友原话」",
            "用户说「接续当前群聊。」",
        ])
    );

    // Structured quotes carry target_message_id cleanly.
    let mut quoted_turn = bubble("我也觉得");
    quoted_turn.reply_quote = Some(ReplyQuoteInput {
        source: ReplyQuoteSource::Assistant,
        after_bytes: 0,
        text: "今晚早点睡".into(),
        image_count: 0,
        target_message_id: Some("a_42".into()),
        speaker_name: None,
    });
    let qt = [structured_turn("user", vec![quoted_turn])];
    let qc = normalize_dm_turns(&qt);
    assert_eq!(
        qc[0].bubbles[0].reply_quote.as_ref().unwrap().target_message_id,
        Some("a_42")
    );
}

#[test]
fn golden_group_fallback_images_render_explicit_labels_without_touching_synthetic_bubbles() {
    let mut assistant_bubble = bubble("这是我之前发的图");
    assistant_bubble.message_id = Some("a_img".into());
    assistant_bubble.sender_name = Some("Luna".into());
    assistant_bubble.local_date = Some("2026-12-24".into());
    assistant_bubble.local_hhmm = Some("10:00".into());
    assistant_bubble.has_unencoded_photo = true;
    assistant_bubble.photo_caption = Some("my tea".into());

    let mut trigger_turn = synthetic_trigger_turn("接续当前群聊。");
    trigger_turn.images = vec![
        img("QV9TRUxG", Some(false), Some("a_img")),
        img("UV9PRkY=", Some(false), Some("off_window_q")),
    ];

    let turns = [
        structured_turn("assistant", vec![assistant_bubble]),
        trigger_turn,
    ];
    for proto in PROTOCOLS {
        let (wire, patches) = build_provider_turns_borrowed(proto, &turns, None, None, false);
        assert_eq!(patches.len(), 2);
        let serialized = serialize_payload(
            proto,
            &match proto {
                ApiProtocol::Gemini => serde_json::json!({"contents": wire}),
                _ => serde_json::json!({"messages": wire}),
            },
            &patches,
        )
        .unwrap();
        let text = String::from_utf8(serialized).unwrap();
        assert!(text.contains(FALLBACK_LABEL_ASSISTANT_PHOTO), "{proto:?}: {text}");
        assert!(text.contains(FALLBACK_LABEL_QUOTED_HISTORY), "{proto:?}: {text}");
        assert!(text.contains("[图片: my tea]"), "{proto:?}: {text}");
        assert!(text.contains("QV9TRUxG"), "{proto:?}: {text}");
        assert!(text.contains("UV9PRkY="), "{proto:?}: {text}");
    }
}

#[test]
fn dm_wire_content_drops_recalled_user_bubbles_and_coalesces_adjacent_turns() {
    let mut recalled_user = bubble("");
    recalled_user.kind = ChatBubbleKind::Recalled;
    let mut recalled_ai = bubble("撤回前的回复");
    recalled_ai.kind = ChatBubbleKind::Recalled;
    assert!(!turn_has_wire_content(&structured_turn(
        "user",
        vec![recalled_user.clone()]
    )));
    assert!(turn_has_wire_content(&structured_turn(
        "assistant",
        vec![recalled_ai]
    )));

    let mut current_bubble = bubble("补充一句");
    current_bubble.is_current_turn = true;
    let mut turns = vec![
        structured_turn("user", vec![bubble("第一句")]),
        structured_turn("assistant", vec![recalled_user]),
        structured_turn("user", vec![current_bubble]),
    ];
    turns.retain(turn_has_wire_content);
    let merged = coalesce_adjacent_turns(turns);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].role, "user");
    let items = merged[0].bubbles.as_ref().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].text, "第一句");
    assert!(!items[0].is_current_turn);
    assert_eq!(items[1].text, "补充一句");
    assert!(items[1].is_current_turn);
}
