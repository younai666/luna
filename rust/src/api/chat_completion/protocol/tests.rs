use std::time::{Duration, Instant};

use super::*;
use crate::api::chat_completion::{ChatImageInput, ChatMessageTimeInput, ReplyTargetInput};
use std::io::Write;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

const PROTOCOLS: [ApiProtocol; 3] = [
    ApiProtocol::OpenAiCompatible,
    ApiProtocol::Anthropic,
    ApiProtocol::Gemini,
];
const DEVICE_TIME: &str = "2026-11-30T08:15:00+05:45";
const NOTE: &str = "[[LOCAL_TIME:2026-11-30T08:15:00+05:45]]";

fn text_turn(role: &str, content: &str) -> ChatTurnInput {
    ChatTurnInput {
        message_times: None,
        reply_quotes: None,
        reply_targets: None,
        bubbles: None,
        role: role.into(),
        content: content.into(),
        images: Vec::new(),
    }
}

#[test]
fn followup_appends_one_user_message_after_identical_wire_history_for_all_protocols() {
    use crate::api::chat_completion::{short_followup_tail, ShortFollowupDto};
    let turns = [
        text_turn("user", "Tell a story"),
        text_turn("assistant", "Once upon a time"),
    ];
    for protocol in PROTOCOLS {
        let prefix = build_provider_turns(protocol, &turns, None, None);
        let bytes = serde_json::to_vec(&prefix).unwrap();
        for wrap_up in [false, true] {
            let note = short_followup_tail(
                ShortFollowupDto {
                    elapsed_sec: 20,
                    budget_sec: 30,
                    sustain: false,
                    wrap_up,
                },
                [("live_timeline".into(), "傍晚".into())].into_iter().collect(),
            );
            if let ApiProtocol::Anthropic = protocol {
                let original = anthropic_chat_payload("model", "persona", prefix.clone(), None);
                let mut request = anthropic_chat_payload("model", "persona", prefix.clone(), Some(&note));
                let tail = request["messages"].as_array_mut().unwrap().pop().unwrap();
                assert_eq!(tail["content"][0]["text"], note);
                assert_eq!(
                    serde_json::to_vec(&request).unwrap(),
                    serde_json::to_vec(&original).unwrap()
                );
            }
            let mut wire = prefix.clone();
            append_followup_tail(protocol, &mut wire, &note);
            let tail = wire.pop().unwrap();
            assert_eq!(tail["role"], "user");
            assert_eq!(serde_json::to_vec(&wire).unwrap(), bytes);
            let context = match protocol {
                ApiProtocol::Gemini => &tail["parts"][0]["text"],
                _ => &tail["content"],
            };
            assert_eq!(context.as_str(), Some(note.as_str()));
            let data: Value = serde_json::from_str(
                note.strip_prefix("[[LUNA_CONTEXT:")
                    .unwrap()
                    .strip_suffix("]]")
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(data["turn"]["short_followup"]["wrap_up"], wrap_up);
            assert_eq!(data["live_timeline"], "傍晚");
            assert_eq!(data.as_object().unwrap().len(), 2);
        }
    }
}

fn timed_turn(role: &str, bubbles: &[(&str, &str)]) -> ChatTurnInput {
    let mut content = String::new();
    let times = bubbles
        .iter()
        .map(|(text, time)| {
            if !content.is_empty() {
                content.push('\n');
            }
            content.push_str(text);
            ChatMessageTimeInput {
                after_bytes: content.len() as u32,
                sent_at: Some((*time).into()),
            }
        })
        .collect();
    ChatTurnInput {
        message_times: Some(times),
        ..text_turn(role, &content)
    }
}

const JSON_REPLY: &[u8] = br#"{"choices":[{"message":{"content":"reply"}}]}"#;

fn response(status: u16, chunks: &[&[u8]]) -> Vec<u8> {
    let mut wire = format!(
            "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
        )
        .into_bytes();
    for chunk in chunks {
        write!(wire, "{:x}\r\n", chunk.len()).unwrap();
        wire.extend_from_slice(chunk);
        wire.extend_from_slice(b"\r\n");
    }
    wire.extend_from_slice(b"0\r\n\r\n");
    wire
}

async fn read_request(reader: &mut BufReader<tokio::net::TcpStream>) -> (Value, usize) {
    let mut length = None;
    let mut line = String::new();
    loop {
        assert!(reader.read_line(&mut line).await.unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        if let Some(len) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = Some(len.trim().parse::<usize>().unwrap());
        }
        line.clear();
    }
    let mut payload = vec![0; length.unwrap()];
    reader.read_exact(&mut payload).await.unwrap();
    (serde_json::from_slice(&payload).unwrap(), payload.len())
}

async fn provider_fixture(
    responses: Vec<Vec<u8>>,
) -> (String, tokio::task::JoinHandle<Vec<(Instant, Value, usize)>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1/chat/completions", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for wire in responses {
            let (socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(socket);
            let (payload, bytes) = read_request(&mut reader).await;
            requests.push((Instant::now(), payload, bytes));
            reader.get_mut().write_all(&wire).await.unwrap();
        }
        requests
    });
    (endpoint, server)
}

fn stream_turn() -> ChatTurnInput {
    ChatTurnInput {
        reply_targets: Some(vec![ReplyTargetInput {
            message_id: "msg_1".into(),
            after_bytes: 2,
            photo_index: None,
        }]),
        ..text_turn("user", "hi")
    }
}

async fn provider_exchange(
    responses: Vec<Vec<u8>>,
    effort: ReasoningEffort,
    streaming: bool,
    secret: &str,
) -> (Reply, Vec<Value>) {
    let (endpoint, server) = provider_fixture(responses).await;
    let turns = [stream_turn()];
    let targets = ReplyTargets::new(&turns, None);
    let model = ChatModel {
        protocol: ApiProtocol::OpenAiCompatible,
        endpoint: &endpoint,
        model: "fixture",
        secret,
        effort,
        local_time: None,
        reply_targets: streaming.then_some(&targets),
        prompt_cache_key: None,
    };
    let (reply, requests) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(model.complete("", &turns, None), server)
    })
    .await
    .expect("provider fixture did not receive its scripted requests");
    (
        reply,
        requests
            .unwrap()
            .into_iter()
            .map(|(_, request, _)| request)
            .collect(),
    )
}

fn modes(requests: &[Value]) -> Vec<(bool, Option<&str>)> {
    requests
        .iter()
        .map(|request| {
            (
                request["stream"].as_bool().unwrap(),
                request["reasoning_effort"].as_str(),
            )
        })
        .collect()
}

#[tokio::test]
async fn http_ok_does_not_deliver_failed_or_empty_openai_json() {
    let parts = json!({"choices":[{"message":{"content":[
        {"type":"reasoning","text":"private"},
        {"type":"text","text":"visible"},
        {"type":"thinking","text":"private"}
    ]}}]});
    assert_eq!(extract_openai_reply(&parts).unwrap(), "visible");
    let truncated = json!({"choices":[{
        "message":{"content":"partial reply"}, "finish_reason":"length"
    }]});
    let mut filtered = truncated.clone();
    filtered["choices"][0]["finish_reason"] = json!("content_filter");
    let mut rejected = truncated.clone();
    rejected["choices"][0]["finish_reason"] = json!("stop");
    rejected["error"] = json!({"message":"private provider detail"});
    let empty = json!({"choices":[{
        "message":{"content":null,"reasoning_content":"private scratch text"},
        "finish_reason":"stop"
    }]});
    for (body, error) in [
        (truncated, "上游回复达到长度限制"),
        (filtered, "上游回复被内容过滤"),
        (rejected, "上游对话服务返回错误"),
        (empty, "模型返回内容为空"),
    ] {
        let body = body.to_string();
        let (reply, requests) = provider_exchange(
            vec![response(200, &[body.as_bytes()])],
            ReasoningEffort::Low,
            false,
            "",
        )
        .await;
        assert_eq!(reply, Err((200, error.into())));
        assert_eq!(modes(&requests), [(false, Some("low"))]);
    }
}

#[tokio::test]
async fn stream_fallback_skips_efforts_already_rejected_by_provider() {
    let (result, requests) = provider_exchange(
        vec![
            response(
                400,
                &[br#"{"error":{"message":"Unsupported value for reasoning_effort: max"}}"#],
            ),
            response(415, &[b"SSE is unavailable"]),
            response(200, &[JSON_REPLY]),
        ],
        ReasoningEffort::Max,
        true,
        "",
    )
    .await;
    assert_eq!(result, Ok((200, "reply".into())));
    assert_eq!(
        modes(&requests),
        [(true, Some("max")), (true, Some("high")), (false, Some("high"))]
    );
}

#[tokio::test]
async fn business_errors_and_ambiguous_400_do_not_resend() {
    for body in [
            &b"Bad request"[..],
            br#"{"error":{"code":"context_length_exceeded","param":"reasoning_effort","message":"Invalid reasoning_effort: xhigh. Prompt exceeds the maximum context length."}}"#,
            br#"{"error":{"code":"model_not_found","message":"Unsupported model for this endpoint (stream=true)"}}"#,
            br#"{"error":{"code":"insufficient_quota","message":"Streaming unavailable"}}"#,
        ] {
            let (result, requests) = provider_exchange(
                vec![response(400, &[body])],
                ReasoningEffort::XHigh,
                true,
                "",
            ).await;
            assert_eq!(result.unwrap_err().0, 400);
            assert_eq!(modes(&requests), [(true, Some("xhigh"))]);
        }
    for status in [401, 403, 404] {
        let (result, requests) = provider_exchange(
            vec![response(status, &[b"Unknown parameter: stream"])],
            ReasoningEffort::XHigh,
            true,
            "",
        )
        .await;
        assert_eq!(result.unwrap_err().0, status);
        assert_eq!(modes(&requests), [(true, Some("xhigh"))]);
    }
}

#[tokio::test]
async fn optional_json_completion_has_one_turn_and_never_retries_a_rate_limit() {
    let response = b"HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nRetry-After: 2\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}".to_vec();
    let (endpoint, server) = provider_fixture(vec![response]).await;
    let model = ChatModel {
        protocol: ApiProtocol::OpenAiCompatible,
        endpoint: &endpoint,
        model: "fixture",
        secret: "",
        effort: ReasoningEffort::Off,
        local_time: Some("not part of the auxiliary call"),
        reply_targets: None,
        prompt_cache_key: None,
    };
    let (reply, requests) = tokio::time::timeout(Duration::from_secs(1), async {
        tokio::join!(model.complete_json_once("split", r#"["source"]"#, 200, 8192), server)
    })
    .await
    .expect("auxiliary request must skip Retry-After and return immediately");
    assert_eq!(reply, None);
    let requests = requests.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].1["messages"],
        json!([
            {"role":"system","content":"split"}, {"role":"user","content":r#"["source"]"#}
        ])
    );
    assert_eq!(requests[0].1["model"], "fixture");
    assert_eq!(requests[0].1["stream"], false);
}

#[tokio::test]
async fn complete_json_once_forces_non_thinking_across_protocols() {
    let openai_ok = response(200, &[br#"{"choices":[{"message":{"content":"no_split"}}]}"#]);
    let gemini_ok = response(
        200,
        &[br#"{"candidates":[{"content":{"parts":[{"text":"no_split"}]}}]}"#],
    );
    let anthropic_ok = response(200, &[br#"{"content":[{"type":"text","text":"no_split"}]}"#]);
    for (protocol, wire, check) in [
        (
            ApiProtocol::OpenAiCompatible,
            openai_ok,
            (|req: &Value| {
                assert_eq!(req["reasoning_effort"], "none");
                assert_eq!(req["enable_thinking"], false);
            }) as fn(&Value),
        ),
        (
            ApiProtocol::Gemini,
            gemini_ok,
            (|req: &Value| {
                assert_eq!(req["generationConfig"]["thinkingConfig"]["thinkingBudget"], 0);
            }) as fn(&Value),
        ),
        (
            ApiProtocol::Anthropic,
            anthropic_ok,
            (|req: &Value| {
                assert!(req.get("thinking").is_none());
            }) as fn(&Value),
        ),
    ] {
        let (endpoint, server) = provider_fixture(vec![wire]).await;
        let model = ChatModel {
            protocol,
            endpoint: &endpoint,
            model: "fixture",
            secret: "",
            effort: ReasoningEffort::High,
            local_time: None,
            reply_targets: None,
            prompt_cache_key: None,
        };
        let (reply, requests) = tokio::time::timeout(Duration::from_secs(1), async {
            tokio::join!(model.complete_json_once("split", r#"["source"]"#, 256, 8192), server)
        })
        .await
        .expect("complete_json_once must finish quickly");
        assert_eq!(reply.as_deref(), Some("no_split"));
        let requests = requests.unwrap();
        assert_eq!(requests.len(), 1);
        check(&requests[0].1);
    }
}

#[tokio::test]
async fn streaming_only_effort_rejections_keep_the_preferred_json_effort() {
    for (status, message) in [(400, &b"Streaming is not supported"[..]), (422, &b"No SSE"[..])] {
        let (result, requests) = provider_exchange(
            vec![
                response(400, &[b"Unsupported reasoning_effort while streaming"]),
                response(status, &[message]),
                response(200, &[JSON_REPLY]),
            ],
            ReasoningEffort::Medium,
            true,
            "",
        )
        .await;
        assert_eq!(result, Ok((200, "reply".into())));
        assert_eq!(
            modes(&requests),
            [(true, Some("medium")), (true, None), (false, Some("medium"))]
        );
    }
}

#[tokio::test]
async fn openai_drops_only_the_explicitly_rejected_controls() {
    let (result, requests) = provider_exchange(
            vec![
                response(400, &[b"Unknown parameter: enable_thinking"]),
                response(400, &[br#"{"error":{"param":"reasoning_effort","code":"unsupported_parameter","message":"The field is not supported."}}"#]),
                response(200, &[JSON_REPLY]),
            ],
            ReasoningEffort::Off,
            true,
            "",
        )
        .await;
    assert_eq!(result, Ok((200, "reply".into())));
    assert_eq!(
        modes(&requests),
        [(true, Some("none")), (true, Some("none")), (true, None)]
    );
    assert_eq!(requests[0]["enable_thinking"], false);
    assert!(requests[1..]
        .iter()
        .all(|request| request.get("enable_thinking").is_none()));
}

#[test]
fn anthropic_marks_system_and_penultimate_content_without_touching_the_tail() {
    let history = json!({"role":"user","content":[
        {"type":"image","source":{"type":"base64","media_type":"image/png","data":"aA=="}},
        {"type":"text","text":"image caption"}
    ]});
    let tail = json!({"role":"user","content":"latest\n\n[[LUNA_CONTEXT:dynamic]]"});
    let first = anthropic_payload("fixture", "persona", vec![tail.clone()], 4096);
    let cache = json!({"type":"ephemeral"});
    assert_eq!(first["system"][0]["cache_control"], cache);
    assert_eq!(first["system"][0]["text"], "persona");
    assert_eq!(first["messages"][0]["content"][0]["text"], tail["content"]);
    assert_eq!(first.to_string().matches("cache_control").count(), 1);

    let mut payload = anthropic_payload(
        "fixture",
        "persona",
        vec![
            json!({"role":"assistant","content":"earlier"}),
            history.clone(),
            tail.clone(),
        ],
        4096,
    );
    assert_eq!(payload["messages"][1]["content"][0], history["content"][0]);
    assert_eq!(payload["messages"][1]["content"][1]["cache_control"], cache);
    assert_eq!(payload["messages"][2], first["messages"][0]);
    assert_eq!(payload.to_string().matches("cache_control").count(), 2);
    strip_anthropic_cache(&mut payload);
    assert_eq!(payload["system"], "persona");
    assert_eq!(payload["messages"][0]["content"], "earlier");
    assert_eq!(payload["messages"][1], history);
    assert_eq!(payload["messages"][2], tail);

    let mut text_only = anthropic_payload(
        "fixture",
        "",
        vec![json!({"role":"assistant","content":"historical reply"}), tail],
        4096,
    );
    assert!(text_only.get("system").is_none());
    assert_eq!(text_only["messages"][0]["content"][0]["cache_control"], cache);
    strip_anthropic_cache(&mut text_only);
    assert_eq!(text_only["messages"][0]["content"], "historical reply");
}

#[tokio::test]
async fn anthropic_caches_independent_downgrades_across_chat_and_json_calls() {
    const REPLY: &[u8] = br#"{"content":[{"type":"text","text":"reply"}]}"#;
    let (endpoint, server) = provider_fixture(vec![
        response(
            400,
            &[br#"{"error":{"message":"system.0.cache_control: Extra inputs are not permitted"}}"#],
        ),
        response(400, &[b"thinking is not supported by this model"]),
        response(200, &[REPLY]),
        response(200, &[REPLY]),
        response(200, &[REPLY]),
    ])
    .await;
    let model = ChatModel {
        protocol: ApiProtocol::Anthropic,
        endpoint: &endpoint,
        model: "fixture",
        secret: "first-key",
        effort: ReasoningEffort::High,
        local_time: None,
        reply_targets: None,
        prompt_cache_key: None,
    };
    let turns = [
        text_turn("user", "first"),
        text_turn("assistant", "past"),
        text_turn("user", "latest"),
    ];
    for model in [
        &model,
        &ChatModel {
            secret: "second-key",
            ..model
        },
    ] {
        assert_eq!(
            model.complete("persona", &turns, None).await,
            Ok((200, "reply".into()))
        );
    }
    assert_eq!(
        model.complete_json("persona", "input", 800).await,
        Ok("reply".into())
    );
    let requests = server.await.unwrap();
    let [first, second, third, cached, json]: [&Value; 5] = std::array::from_fn(|i| &requests[i].1);
    assert_eq!(first.to_string().matches("cache_control").count(), 2);
    assert_eq!(first["thinking"]["type"], "enabled");
    assert_eq!(second["system"], "persona");
    assert_eq!(second["thinking"], first["thinking"]);
    assert!(third.get("thinking").is_none());
    assert_eq!(third["max_tokens"], ANTHROPIC_CHAT_TOKENS);
    assert_eq!(cached, third);
    assert_eq!(json["max_tokens"], 800);
    assert_eq!(json["system"], "persona");
}

#[tokio::test]
async fn gemini_remembers_thinking_config_rejection_for_only_that_model() {
    const REPLY: &[u8] = br#"{"candidates":[{"content":{"parts":[{"text":"reply"}]}}]}"#;
    let (endpoint, server) = provider_fixture(vec![
            response(400, &[br#"{"error":{"status":"INVALID_ARGUMENT","message":"Unknown name \"thinkingConfig\" at 'generation_config': Cannot find field."}}"#]),
            response(200, &[REPLY]),
            response(200, &[REPLY]),
            response(200, &[REPLY]),
        ]).await;
    let model = ChatModel {
        protocol: ApiProtocol::Gemini,
        endpoint: &endpoint,
        model: "fixture",
        secret: "",
        effort: ReasoningEffort::High,
        local_time: None,
        reply_targets: None,
        prompt_cache_key: None,
    };
    let turns = [text_turn("user", "latest")];
    assert!(model.complete("persona", &turns, None).await.is_ok());
    assert!(model.complete("persona", &turns, None).await.is_ok());
    let other_model = ChatModel {
        model: "other",
        ..model
    };
    assert!(other_model.complete("persona", &turns, None).await.is_ok());
    let requests = server.await.unwrap();
    assert!(requests[0].1["generationConfig"]["thinkingConfig"].is_object());
    assert!(requests[1].1.get("generationConfig").is_none());
    assert_eq!(requests[1].1, requests[2].1);
    assert_eq!(requests[0].1, requests[3].1);
}

#[tokio::test]
async fn openai_caches_field_rejections_before_the_next_chat() {
    let (endpoint, server) = provider_fixture(vec![
        response(400, &[b"Unknown parameter: stream"]),
        response(400, &[b"Unknown parameter: enable_thinking"]),
        response(400, &[b"Unknown parameter: reasoning_effort"]),
        response(200, &[JSON_REPLY]),
        response(200, &[JSON_REPLY]),
    ])
    .await;
    let turns = [stream_turn()];
    let targets = ReplyTargets::new(&turns, None);
    let model = ChatModel {
        protocol: ApiProtocol::OpenAiCompatible,
        endpoint: &endpoint,
        model: "fixture",
        secret: "",
        effort: ReasoningEffort::Off,
        local_time: None,
        reply_targets: Some(&targets),
        prompt_cache_key: None,
    };
    for _ in 0..2 {
        assert!(model.complete("persona", &turns, None).await.is_ok());
    }
    let requests = server.await.unwrap();
    assert_eq!(requests[0].1["stream"], true);
    assert!(requests[1].1.get("stream").is_none());
    assert_eq!(requests[1].1["enable_thinking"], false);
    assert!(requests[2].1.get("enable_thinking").is_none());
    assert_eq!(requests[2].1["reasoning_effort"], "none");
    assert!(requests[3].1.get("reasoning_effort").is_none());
    assert_eq!(requests[3].1, requests[4].1);
}

#[test]
fn retry_after_accepts_seconds_and_http_dates_with_a_cap() {
    let date = "Wed, 21 Oct 2015 07:28:00 GMT";
    let deadline = crate::chat_time::MessageTime::parse_from_rfc2822(date)
        .unwrap()
        .into_system_time();
    assert_eq!(
        parse_retry_after(date, deadline - Duration::from_millis(800)),
        Some(Duration::from_millis(800))
    );
    assert_eq!(
        parse_retry_after(date, deadline + Duration::from_secs(10)),
        Some(Duration::ZERO)
    );
    assert_eq!(parse_retry_after(" 1 ", deadline), Some(Duration::from_secs(1)));
    assert_eq!(
        parse_retry_after("999999999999999999999999", deadline),
        Some(MAX_RETRY_WAIT)
    );
    assert_eq!(parse_retry_after("later", deadline), None);
}

#[tokio::test]
async fn retries_rate_limit_and_service_unavailable_with_retry_after_then_backoff() {
    let (endpoint, server) = provider_fixture(vec![
        b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .to_vec(),
        response(503, &[b"overload"]),
        response(200, &[JSON_REPLY]),
    ])
    .await;
    let model = ChatModel {
        protocol: ApiProtocol::OpenAiCompatible,
        endpoint: &endpoint,
        model: "fixture",
        secret: "",
        effort: ReasoningEffort::Low,
        local_time: None,
        reply_targets: None,
        prompt_cache_key: None,
    };
    assert_eq!(model.complete("", &[], None).await, Ok((200, "reply".into())));
    let requests = server.await.unwrap();
    assert!(requests[1].0 - requests[0].0 >= Duration::from_secs(1));
    assert!(requests[2].0 - requests[1].0 >= Duration::from_millis(400));
    assert!(requests.windows(2).all(|pair| pair[0].1 == pair[1].1));
}

#[tokio::test]
async fn caps_transient_retries_across_parameter_downgrades_and_preserves_final_error() {
    let (reply, requests) = provider_exchange(
        vec![
            response(503, &[b"overload"]),
            response(400, &[b"Unknown parameter: reasoning_effort"]),
            response(429, &[b"rate limited"]),
            response(529, &[b"still overloaded"]),
        ],
        ReasoningEffort::Low,
        false,
        "",
    )
    .await;
    let (status, detail) = reply.unwrap_err();
    assert_eq!(status, 529);
    assert!(detail.ends_with("still overloaded"));
    assert_eq!(
        modes(&requests),
        [
            (false, Some("low")),
            (false, Some("low")),
            (false, None),
            (false, None)
        ]
    );
}

fn sse_response(body: &str, truncated_http: bool) -> Vec<u8> {
    format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len() + if truncated_http { 100 } else { 0 }
        ).into_bytes()
}

#[tokio::test]
async fn retries_connection_loss_and_incomplete_sse_before_content() {
    for first_response in [
        Vec::new(),
        sse_response(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"private\"}}]}\n\n",
            true,
        ),
        sse_response("data: {\"choices\":[{\"delta\":", false),
    ] {
        let (reply, requests) = provider_exchange(
            vec![
                first_response,
                sse_response(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"reply\"}}]}\n\ndata: [DONE]\n\n",
                    false,
                ),
            ],
            ReasoningEffort::Low,
            true,
            "",
        )
        .await;
        assert_eq!(reply, Ok((200, "reply".into())));
        assert_eq!(modes(&requests), [(true, Some("low")); 2]);
    }
}

#[tokio::test]
async fn incomplete_sse_with_content_or_explicit_errors_never_resends() {
    for (body, truncated_http) in [
        (
            "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
            false,
        ),
        (
            "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}",
            true,
        ),
        ("data: {\"error\":{\"message\":\"provider error\"}}\n\n", false),
        ("data: [DONE]\n\n", false),
    ] {
        let (reply, requests) = provider_exchange(
            vec![sse_response(body, truncated_http)],
            ReasoningEffort::Low,
            true,
            "",
        )
        .await;
        assert_eq!(reply.unwrap_err().0, 200);
        assert_eq!(modes(&requests), [(true, Some("low"))]);
    }
}

#[tokio::test]
async fn cancellation_interrupts_retry_after_wait_without_resending() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1/chat/completions", listener.local_addr().unwrap());
    let id = crate::request_tasks::start();
    let task = tokio::spawn(async move {
        let model = ChatModel {
            protocol: ApiProtocol::OpenAiCompatible,
            endpoint: &endpoint,
            model: "fixture",
            secret: "",
            effort: ReasoningEffort::Low,
            local_time: None,
            reply_targets: None,
            prompt_cache_key: None,
        };
        crate::request_tasks::run(Some(id), model.complete("", &[], None)).await
    });
    let (socket, _) = tokio::time::timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();
    let mut reader = BufReader::new(socket);
    read_request(&mut reader).await;
    reader
        .get_mut()
        .write_all(
            b"HTTP/1.1 503 Unavailable\r\nRetry-After: 120\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err()
    );
    assert!(!task.is_finished());
    crate::request_tasks::cancel(id);
    assert!(tokio::time::timeout(Duration::from_millis(500), task)
        .await
        .unwrap()
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn oversized_error_retains_prefix_across_chunks_and_handles_split_utf8() {
    let limit = MAX_ERROR_RESPONSE_BYTES as usize;
    let secret = "fixture-token-2468";
    let spaces = vec![b' '; limit - 64];
    let explanation = format!(" rejected {secret}");
    let padding = vec![b' '; limit - spaces.len() - explanation.len() - 1];
    let (result, _) = provider_exchange(
        vec![response(
            401,
            &[
                &spaces,
                explanation.as_bytes(),
                &padding,
                "夜unread tail".as_bytes(),
            ],
        )],
        ReasoningEffort::Off,
        false,
        secret,
    )
    .await;
    let (status, detail) = result.unwrap_err();
    assert_eq!(status, 401);
    assert!(detail.contains("rejected [REDACTED]"), "{detail:?}");
    assert!(detail.ends_with('\u{fffd}'), "{detail:?}");
    assert!(!detail.contains(secret) && !detail.contains("unread tail"));
}

#[tokio::test]
async fn oversized_html_error_returns_a_readable_title() {
    let markup = "<script>internal data</script>".repeat(1200);
    let (result, requests) = provider_exchange(
        vec![response(
            404,
            &[
                b"<!DOCTYPE html><html><head><title>Page not found</title></head>",
                markup.as_bytes(),
            ],
        )],
        ReasoningEffort::Off,
        false,
        "",
    )
    .await;
    let (status, detail) = result.unwrap_err();
    assert_eq!(status, 404);
    assert!(detail.ends_with("Page not found"), "{detail:?}");
    assert!(!detail.contains('<') && !detail.contains("internal data"));
    assert_eq!(requests.len(), 1);
}

#[tokio::test]
async fn oversized_error_does_not_expose_a_key_cut_at_the_byte_limit() {
    let secret = "fixture-token-2468";
    let partial_len = "fixture-token".len();
    let first = b"Token rejected:";
    let padding = vec![b' '; MAX_ERROR_RESPONSE_BYTES as usize - first.len() - partial_len];
    let (result, _) = provider_exchange(
        vec![response(401, &[&padding, first, secret.as_bytes()])],
        ReasoningEffort::Off,
        false,
        secret,
    )
    .await;
    let (status, detail) = result.unwrap_err();
    assert_eq!(status, 401);
    assert!(detail.ends_with("Token rejected:"), "{detail:?}");
}

#[tokio::test]
async fn oversized_success_is_still_rejected() {
    let padding = vec![b' '; MAX_RESPONSE_BYTES as usize - JSON_REPLY.len()];
    let (result, _) = provider_exchange(
        vec![response(200, &[JSON_REPLY, &padding, b" "])],
        ReasoningEffort::Off,
        false,
        "",
    )
    .await;
    assert_eq!(
        result,
        Err((
            200,
            "\u{54cd}\u{5e94}\u{4f53}\u{79ef}\u{8d85}\u{51fa} 2 MiB \u{9650}\u{5236}".into()
        ))
    );
}

#[test]
fn history_has_absolute_anchors_at_twenty_minutes_and_across_midnight() {
    let turns = [
        timed_turn("user", &[("上一轮", "2026-12-01T08:00:00.250+09:00")]),
        timed_turn(
            "assistant",
            &[
                ("不到二十分钟", "2026-12-01T08:20:00.249+09:00"),
                ("刚好二十分钟", "2026-12-01T08:40:00.249+09:00"),
            ],
        ),
        timed_turn("user", &[("接着聊", "2026-12-01T08:42:02+09:00")]),
        timed_turn("assistant", &[("睡前最后一句", "2026-12-01T23:59:50+09:00")]),
        timed_turn("user", &[("过了零点", "2026-12-02T00:00:20+09:00")]),
    ];
    let expected = [
        "上一轮",
        "不到二十分钟\n[[CHAT_TIME:2026-12-01 08:40]]\n刚好二十分钟",
        "接着聊",
        "[[CHAT_TIME:2026-12-01 23:59]]\n睡前最后一句",
        "[[CHAT_TIME:2026-12-02 00:00]]\n过了零点",
    ];
    for protocol in PROTOCOLS {
        let wire = build_provider_turns(protocol, &turns, None, None);
        for (turn, text) in wire.iter().zip(expected) {
            let encoded = match protocol {
                ApiProtocol::Gemini => &turn["parts"][0]["text"],
                _ => &turn["content"],
            };
            assert_eq!(encoded, text, "{protocol:?}");
        }
    }
}

#[test]
fn timeline_ignores_backwards_and_unavailable_times() {
    let turns = [
        timed_turn("user", &[("用户", "2026-12-02T00:01:00+09:00")]),
        timed_turn("assistant", &[("系统时间回拨", "2026-12-01T23:59:00+09:00")]),
        timed_turn("user", &[("时间无效", "invalid")]),
        timed_turn("assistant", &[("缺少上一条时间", "2026-12-02T20:00:00+09:00")]),
    ];
    let wire = build_provider_turns(ApiProtocol::OpenAiCompatible, &turns, None, None);
    assert!(!serde_json::to_string(&wire).unwrap().contains("CHAT_TIME"));
}

#[test]
fn promoted_history_keeps_its_anchors_and_only_the_tail_gets_the_new_gap() {
    let turns = [
        timed_turn("assistant", &[("晚安", "2026-11-30T23:00:00+09:00")]),
        timed_turn("user", &[("早上好", "2026-12-01T08:00:00+09:00")]),
        timed_turn("assistant", &[("早呀", "2026-12-01T08:01:00+09:00")]),
        timed_turn("user", &[("好久没聊", "2026-12-08T20:00:00+09:00")]),
    ];
    let yesterday = r#"[[LUNA_CONTEXT:{"time_gap":{"elapsed":"9小时"}}]]"#;
    let today = r#"[[LUNA_CONTEXT:{"time_gap":{"elapsed":"7天11小时"}}]]"#;
    for protocol in PROTOCOLS {
        let first = build_provider_turns(protocol, &turns[..2], Some(DEVICE_TIME), Some(yesterday));
        let historical = build_provider_turns(protocol, &turns[..2], None, None);
        let later = build_provider_turns(protocol, &turns, Some("2026-12-08T20:00:01+09:00"), Some(today));
        assert_eq!(later[..2], historical);
        match protocol {
            ApiProtocol::Gemini => assert_eq!(first[1]["parts"][0], later[1]["parts"][0]),
            ApiProtocol::Anthropic => {
                assert_eq!(first[1]["content"][0]["text"], later[1]["content"]);
            }
            ApiProtocol::OpenAiCompatible => assert!(first[1]["content"]
                .as_str()
                .unwrap()
                .starts_with(later[1]["content"].as_str().unwrap())),
        }
        assert_ne!(first[1], later[1]);
        let anchor = serde_json::to_string(&later[1]).unwrap();
        assert!(anchor.contains("[[CHAT_TIME:2026-12-01 08:00]]"));
        assert!(!anchor.contains("time_gap"));
        let tail = serde_json::to_string(&later[3]).unwrap();
        assert!(tail.find("time_gap").unwrap() > tail.find("好久没聊").unwrap());
    }
}

#[test]
fn local_time_is_only_added_to_the_current_user_text_tail() {
    let turns = [
        text_turn("user", "你好"),
        text_turn("assistant", "我在"),
        text_turn("user", "现在几点？"),
    ];
    for protocol in PROTOCOLS {
        let plain = build_provider_turns(protocol, &turns, None, None);
        let timed = build_provider_turns(protocol, &turns, Some(DEVICE_TIME), None);
        assert_eq!(timed.len(), plain.len());
        assert_eq!(&timed[..2], &plain[..2], "{protocol:?}");
        assert_eq!(timed[2]["role"], "user");
        match protocol {
            ApiProtocol::Gemini => {
                assert_eq!(timed[2]["parts"], json!([{"text": "现在几点？"}, {"text": NOTE}]));
            }
            ApiProtocol::Anthropic => {
                assert_eq!(
                    timed[2]["content"],
                    json!([{"type": "text", "text": "现在几点？"}, {"type": "text", "text": NOTE}])
                );
            }
            ApiProtocol::OpenAiCompatible => {
                assert_eq!(timed[2]["content"], format!("现在几点？\n\n{NOTE}"));
            }
        }
        assert_eq!(
            build_provider_turns(protocol, &turns[..2], Some(DEVICE_TIME), None),
            &plain[..2],
            "a request ending in assistant must leave historical users intact"
        );
    }
}

#[test]
fn reply_quotes_follow_their_own_bubbles_and_time_stays_at_the_tail() {
    use super::super::{ReplyQuoteInput, ReplyQuoteSource};

    let mut user = text_turn("user", "这句更好\n你那张呢");
    user.reply_quotes = Some(vec![
        ReplyQuoteInput {
            after_bytes: 1,
            source: ReplyQuoteSource::User,
            text: "Invalid byte offset".into(),
            image_count: 0,
            target_message_id: None,
            speaker_name: None,
        },
        ReplyQuoteInput {
            after_bytes: "这句更好".len() as u32,
            source: ReplyQuoteSource::Assistant,
            text: "先去看海[约定]".into(),
            image_count: 0,
            target_message_id: None,
            speaker_name: None,
        },
        ReplyQuoteInput {
            after_bytes: user.content.len() as u32,
            source: ReplyQuoteSource::Assistant,
            text: String::new(),
            image_count: 2,
            target_message_id: None,
            speaker_name: None,
        },
    ]);
    let turns = [text_turn("assistant", "之前的消息"), user];
    for protocol in PROTOCOLS {
        let wire = build_provider_turns(protocol, &turns, Some(DEVICE_TIME), None);
        let text = match protocol {
            ApiProtocol::Gemini => {
                assert_eq!(wire[0]["parts"][0]["text"], "之前的消息");
                assert_eq!(wire[1]["parts"][1]["text"], NOTE);
                wire[1]["parts"][0]["text"].as_str().unwrap()
            }
            ApiProtocol::Anthropic => {
                assert_eq!(wire[0]["content"], "之前的消息");
                assert_eq!(wire[1]["content"][1]["text"], NOTE);
                wire[1]["content"][0]["text"].as_str().unwrap()
            }
            ApiProtocol::OpenAiCompatible => {
                assert_eq!(wire[0]["content"], "之前的消息");
                wire[1]["content"]
                    .as_str()
                    .unwrap()
                    .strip_suffix(NOTE)
                    .unwrap()
                    .trim_end()
            }
        };
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0], "这句更好");
        assert!(lines[1].starts_with("[[REPLY_QUOTE:"));
        assert!(lines[1].contains(r"先去看海\u005b约定\u005d"));
        assert_eq!(lines[2], "你那张呢");
        assert!(lines[3].contains(r#""images":2"#));
    }
    assert_eq!(turns[1].content, "这句更好\n你那张呢");
}

#[test]
fn active_reply_slots_follow_each_coalesced_text_and_photo_bubble() {
    use super::super::ReplyTargetInput;

    let mut user = text_turn("user", "第一句\n第二句");
    user.images = vec![
        ChatImageInput {
            mime_type: "image/png".into(),
            base64_data: "dGVzdA==".into(),
            file_path: None,
            is_sticker: None,
            source_message_id: None,
        };
        2
    ];
    user.reply_targets = Some(vec![
        ReplyTargetInput {
            message_id: "first-photo".into(),
            after_bytes: 0,
            photo_index: Some(1),
        },
        ReplyTargetInput {
            message_id: "first-text".into(),
            after_bytes: "第一句".len() as u32,
            photo_index: None,
        },
        ReplyTargetInput {
            message_id: "second-photo".into(),
            after_bytes: "第一句".len() as u32,
            photo_index: Some(2),
        },
        ReplyTargetInput {
            message_id: "second-text".into(),
            after_bytes: user.content.len() as u32,
            photo_index: None,
        },
        ReplyTargetInput {
            message_id: "missing-image".into(),
            after_bytes: user.content.len() as u32,
            photo_index: Some(3),
        },
    ]);
    let turns = [user];
    let targets = ReplyTargets::new(&turns, None);
    let catalog = serde_json::to_value(targets.catalog(&turns)).unwrap();
    assert_eq!(
        catalog,
        json!([
            {"index":1,"turns_back":0,"excerpt":"第二句"}, {"index":2,"turns_back":0,"image":2},
            {"index":3,"turns_back":0,"excerpt":"第一句"}, {"index":4,"turns_back":0,"image":1}
        ])
    );
    let note = format!("[[LUNA_CONTEXT:{{\"quote_targets\":{catalog}}}]]");
    for protocol in PROTOCOLS {
        let mut added = build_provider_turns(protocol, &turns, None, Some(&note));
        let parts = match protocol {
            ApiProtocol::Gemini => &mut added[0]["parts"],
            _ => &mut added[0]["content"],
        };
        assert_eq!(parts.as_array_mut().unwrap().pop().unwrap()["text"], note);
        assert_eq!(added, build_provider_turns(protocol, &turns, None, None));
    }
    assert_eq!(targets.resolve(2), Some("second-photo"));
    assert_eq!(targets.resolve(5), None);
    assert_eq!(turns[0].content, "第一句\n第二句");
}

#[test]
fn recalled_reply_source_keeps_its_state_without_the_original_content() {
    use super::super::{ReplyQuoteInput, ReplyQuoteSource};

    let mut user = text_turn("user", "刚才那句？");
    user.reply_quotes = Some(vec![ReplyQuoteInput {
        after_bytes: user.content.len() as u32,
        source: ReplyQuoteSource::Recalled,
        text: "withdrawn text".into(),
        image_count: 1,
        target_message_id: None,
        speaker_name: None,
    }]);
    assert_eq!(
        build_provider_turns(ApiProtocol::OpenAiCompatible, &[user], None, None)[0]["content"],
        "刚才那句？\n[[REPLY_QUOTE:{\"source\":\"recalled\"}]]"
    );
}

#[test]
fn local_time_follows_existing_multimodal_parts_with_or_without_text() {
    for caption in ["", "看看这张图"] {
        let turns = [ChatTurnInput {
            images: vec![ChatImageInput {
                mime_type: "image/png".into(),
                base64_data: "aGVsbG8=".into(),
                file_path: None,
                is_sticker: None,
                source_message_id: None,
            }],
            ..text_turn("user", caption)
        }];
        for protocol in PROTOCOLS {
            let plain = build_provider_turns(protocol, &turns, None, None);
            let timed = build_provider_turns(protocol, &turns, Some(DEVICE_TIME), None);
            let (field, note) = if protocol == ApiProtocol::Gemini {
                ("parts", json!({"text": NOTE}))
            } else {
                ("content", json!({"type": "text", "text": NOTE}))
            };
            let original = plain[0][field].as_array().unwrap();
            let with_note = timed[0][field].as_array().unwrap();
            assert_eq!(with_note.len(), original.len() + 1, "{protocol:?}");
            assert_eq!(&with_note[..original.len()], original, "{protocol:?}");
            assert_eq!(with_note.last(), Some(&note));
        }
    }
}

#[test]
fn distinguishes_unknown_cache_counts_from_reported_zero() {
    for (protocol, root) in [
        (ApiProtocol::Anthropic, json!({"usage":{"input_tokens":80}})),
        (
            ApiProtocol::Anthropic,
            json!({"usage":{"input_tokens":60,"cache_creation_input_tokens":20}}),
        ),
        (
            ApiProtocol::Gemini,
            json!({"usageMetadata":{"promptTokenCount":80}}),
        ),
        (
            ApiProtocol::OpenAiCompatible,
            json!({"usage":{"prompt_tokens":80,"prompt_cache_hit_tokens":81}}),
        ),
    ] {
        assert_eq!(
            extract_usage(protocol, &root),
            Some(PromptUsage {
                input_tokens: 80,
                cached_tokens: None
            })
        );
    }
    let zero = json!({"usage":{"input_tokens":80,"input_tokens_details":{"cached_tokens":0}}});
    assert_eq!(
        extract_usage(ApiProtocol::OpenAiCompatible, &zero)
            .unwrap()
            .cached_tokens,
        Some(0)
    );
}

#[test]
fn extracts_prompt_cache_usage_across_all_three_protocols() {
    assert_eq!(
        extract_usage(
            ApiProtocol::OpenAiCompatible,
            &json!({"usage": {"prompt_tokens": 4800, "prompt_tokens_details": {"cached_tokens": 4120}}}),
        ),
        Some(PromptUsage {
            cached_tokens: Some(4120),
            input_tokens: 4800,
        })
    );
    assert_eq!(
        extract_usage(
            ApiProtocol::OpenAiCompatible,
            &json!({"usage": {"prompt_tokens": 3000, "prompt_cache_hit_tokens": 2400}}),
        ),
        Some(PromptUsage {
            cached_tokens: Some(2400),
            input_tokens: 3000,
        })
    );
    assert_eq!(
        extract_usage(
            ApiProtocol::OpenAiCompatible,
            &json!({"usage": {"prompt_tokens": 500, "completion_tokens": 20}}),
        ),
        Some(PromptUsage { input_tokens: 500, cached_tokens: None })
    );
    assert_eq!(
        extract_usage(
            ApiProtocol::Anthropic,
            &json!({"usage": {"input_tokens": 180, "cache_read_input_tokens": 4120, "cache_creation_input_tokens": 500}}),
        ),
        Some(PromptUsage {
            cached_tokens: Some(4120),
            input_tokens: 4800,
        })
    );
    assert_eq!(
        extract_usage(
            ApiProtocol::Gemini,
            &json!({"usageMetadata": {"promptTokenCount": 4800, "cachedContentTokenCount": 4120}}),
        ),
        Some(PromptUsage {
            cached_tokens: Some(4120),
            input_tokens: 4800,
        })
    );
}

#[tokio::test]
async fn openai_downgrades_rejected_prompt_cache_key_and_stream_options_on_400() {
    let (endpoint, server) = provider_fixture(vec![
            response(400, &[b"Unknown parameter: prompt_cache_key"]),
            response(400, &[b"Unknown parameter: stream_options"]),
            sse_response(
                "data: {\"choices\":[{\"delta\":{\"content\":\"reply\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                false,
            ),
            sse_response(
                "data: {\"choices\":[{\"delta\":{\"content\":\"next\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                false,
            ),
        ])
        .await;
    let turns = [stream_turn()];
    let targets = ReplyTargets::new(&turns, None);
    let cache_key = stable_cache_key("group:g1:card_a");
    assert!(cache_key.starts_with("luna-") && !cache_key.contains("card_a"));
    assert_eq!(cache_key, stable_cache_key("group:g1:card_a"));
    let model = ChatModel {
        protocol: ApiProtocol::OpenAiCompatible,
        endpoint: &endpoint,
        model: "fixture-cache",
        secret: "",
        effort: ReasoningEffort::Off,
        local_time: None,
        reply_targets: Some(&targets),
        prompt_cache_key: Some(&cache_key),
    };
    assert_eq!(
        model.complete("persona", &turns, None).await,
        Ok((200, "reply".into()))
    );
    assert_eq!(
        model.complete("persona", &turns, None).await,
        Ok((200, "next".into()))
    );
    let requests = server.await.unwrap();
    assert_eq!(requests[0].1["prompt_cache_key"], cache_key);
    assert_eq!(requests[0].1["stream_options"], json!({"include_usage": true}));
    assert!(requests[1].1.get("prompt_cache_key").is_none());
    assert_eq!(requests[1].1["stream_options"], json!({"include_usage": true}));
    assert!(requests[2].1.get("prompt_cache_key").is_none());
    assert!(requests[2].1.get("stream_options").is_none());
    assert_eq!(requests[2].1, requests[3].1);
}

#[test]
fn anthropic_and_gemini_isolate_trailing_context_across_reroutes() {
    let turns = [
        text_turn("user", "早安"),
        text_turn("assistant", "早安呀"),
        text_turn("user", "帮我查查今天有什么热点"),
    ];
    let first_ctx = r#"[[LUNA_CONTEXT:{"time_gap":"1小时"}]]"#;
    let second_ctx = r#"[[LUNA_CONTEXT:{"search_results":"公开头条"}]]"#;
    for protocol in PROTOCOLS {
        let p1 = prefix_for_test(protocol, "sys", &turns, first_ctx, 2);
        let p2 = prefix_for_test(protocol, "sys", &turns, second_ctx, 2);
        assert_eq!(p1, p2, "{protocol:?}");
    }
    let w1 = build_provider_turns(ApiProtocol::Anthropic, &turns, Some(DEVICE_TIME), Some(first_ctx));
    let w2 = build_provider_turns(
        ApiProtocol::Anthropic,
        &turns,
        Some(DEVICE_TIME),
        Some(second_ctx),
    );
    assert_eq!(w1[2]["content"][0], w2[2]["content"][0]);
    assert_eq!(w1[2]["content"][1], w2[2]["content"][1]);
    assert_ne!(w1[2]["content"][2], w2[2]["content"][2]);
}

#[tokio::test]
async fn native_tool_calling_works_and_preserves_exchange_shapes_across_all_protocols() {
    let openai_call = response(
        200,
        &[br#"{"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[{"id":"call_1","type":"function","function":{"name":"web_search","arguments":"{\"query\":\"Animal Well\",\"category\":\"wiki\"}"}}]},"finish_reason":"tool_calls"}]}"#],
    );
    let openai_final = response(
        200,
        &[r#"{"choices":[{"message":{"role":"assistant","content":"查到了，是解谜机制。"},"finish_reason":"stop"}]}"#.as_bytes()],
    );
    let anthropic_call = response(
        200,
        &[br#"{"content":[{"type":"thinking","thinking":"need lookup","signature":"sig_123"},{"type":"tool_use","id":"toolu_1","name":"web_search","input":{"query":"Animal Well","category":"wiki"}}]}"#],
    );
    let anthropic_final = response(
        200,
        &[r#"{"content":[{"type":"text","text":"查到了，是解谜机制。"}]}"#.as_bytes()],
    );
    let gemini_call = response(
        200,
        &[br#"{"candidates":[{"content":{"role":"model","parts":[{"thought":true,"text":"plan","thoughtSignature":"tsig_1"},{"functionCall":{"id":"gcall_1","name":"web_search","args":{"query":"Animal Well","category":"wiki"}}}]}}]}"#],
    );
    let gemini_final = response(
        200,
        &[r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"查到了，是解谜机制。"}]}}]}"#.as_bytes()],
    );

    for (protocol, first_resp, second_resp) in [
        (ApiProtocol::OpenAiCompatible, openai_call, openai_final),
        (ApiProtocol::Anthropic, anthropic_call, anthropic_final),
        (ApiProtocol::Gemini, gemini_call, gemini_final),
    ] {
        let (endpoint, server) = provider_fixture(vec![first_resp, second_resp]).await;
        let model = ChatModel {
            protocol,
            endpoint: &endpoint,
            model: "tool-fixture",
            secret: "",
            effort: ReasoningEffort::Off,
            local_time: None,
            reply_targets: None,
            prompt_cache_key: None,
        };
        let turns = [text_turn("user", "最近在玩 Animal Well")];
        let (_, first_turn, _) = model
            .complete_turn_with_usage(
                "sys",
                &turns,
                None,
                ToolSet::WebAndMemory,
                ToolChoice::Auto,
                &[],
            )
            .await
            .unwrap();
        assert_eq!(first_turn.tool_calls.len(), 1);
        assert_eq!(first_turn.tool_calls[0].name, "web_search");
        assert_eq!(first_turn.tool_calls[0].arguments["query"], "Animal Well");

        let exchange = ToolExchange {
            assistant_turn: first_turn.raw_assistant_turn.clone().unwrap(),
            results: vec![ToolResult {
                call_id: first_turn.tool_calls[0].id.clone(),
                provider_id: first_turn.tool_calls[0].provider_id.clone(),
                name: first_turn.tool_calls[0].name.clone(),
                content: "wiki summary".into(),
            }],
        };
        let (_, second_turn, _) = model
            .complete_turn_with_usage(
                "sys",
                &turns,
                None,
                ToolSet::WebAndMemory,
                ToolChoice::None,
                &[exchange],
            )
            .await
            .unwrap();
        assert_eq!(second_turn.text, "查到了，是解谜机制。");

        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].1["tools"].is_array(), "{protocol:?}");
        assert!(requests[1].1["tools"].is_array(), "{protocol:?}");
        match protocol {
            ApiProtocol::OpenAiCompatible => {
                assert_eq!(requests[1].1["tool_choice"], "none");
                let msgs = requests[1].1["messages"].as_array().unwrap();
                assert_eq!(msgs[msgs.len() - 2]["role"], "assistant");
                assert_eq!(msgs[msgs.len() - 1]["role"], "tool");
                assert_eq!(msgs[msgs.len() - 1]["tool_call_id"], "call_1");
            }
            ApiProtocol::Anthropic => {
                assert_eq!(requests[1].1["tool_choice"]["type"], "none");
                let msgs = requests[1].1["messages"].as_array().unwrap();
                let prev = &msgs[msgs.len() - 2];
                assert_eq!(prev["content"][0]["signature"], "sig_123");
                let res = &msgs[msgs.len() - 1];
                assert_eq!(res["role"], "user");
                assert_eq!(res["content"][0]["type"], "tool_result");
                assert_eq!(res["content"][0]["tool_use_id"], "toolu_1");
            }
            ApiProtocol::Gemini => {
                assert_eq!(
                    requests[1].1["toolConfig"]["functionCallingConfig"]["mode"],
                    "NONE"
                );
                let contents = requests[1].1["contents"].as_array().unwrap();
                let prev = &contents[contents.len() - 2];
                assert_eq!(prev["parts"][0]["thoughtSignature"], "tsig_1");
                let res = &contents[contents.len() - 1];
                assert_eq!(res["parts"][0]["functionResponse"]["name"], "web_search");
                assert_eq!(res["parts"][0]["functionResponse"]["id"], "gcall_1");
            }
        }
    }
}

#[tokio::test]
async fn unsupported_native_tools_auto_downgrade_and_cache_across_protocols() {
    for (protocol, reject_status, reject_body, ok_body) in [
        (
            ApiProtocol::OpenAiCompatible,
            400u16,
            &br#"{"error":{"message":"This model does not support tool calling","param":"tools"}}"#[..],
            JSON_REPLY,
        ),
        (
            ApiProtocol::Anthropic,
            400u16,
            &br#"{"error":{"message":"tools is not supported by this model"}}"#[..],
            &br#"{"content":[{"type":"text","text":"reply"}]}"#[..],
        ),
        (
            ApiProtocol::Gemini,
            400u16,
            &br#"{"error":{"message":"Unknown field: functionDeclarations"}}"#[..],
            &br#"{"candidates":[{"content":{"parts":[{"text":"reply"}]}}]}"#[..],
        ),
    ] {
        let (endpoint, server) = provider_fixture(vec![
            response(reject_status, &[reject_body]),
            response(200, &[ok_body]),
            response(200, &[ok_body]),
        ])
        .await;
        let model = ChatModel {
            protocol,
            endpoint: &endpoint,
            model: "legacy-no-tools",
            secret: "",
            effort: ReasoningEffort::Off,
            local_time: None,
            reply_targets: None,
            prompt_cache_key: None,
        };
        let turns = [text_turn("user", "hi")];
        let (_, first, _) = model
            .complete_turn_with_usage(
                "sys",
                &turns,
                None,
                ToolSet::WebAndMemory,
                ToolChoice::Auto,
                &[],
            )
            .await
            .unwrap();
        assert_eq!(first.text, "reply");
        let (_, second, _) = model
            .complete_turn_with_usage(
                "sys",
                &turns,
                None,
                ToolSet::WebAndMemory,
                ToolChoice::Auto,
                &[],
            )
            .await
            .unwrap();
        assert_eq!(second.text, "reply");

        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 3, "{protocol:?}");
        assert!(requests[0].1.get("tools").is_some(), "{protocol:?}");
        assert!(requests[1].1.get("tools").is_none(), "{protocol:?}");
        assert!(requests[2].1.get("tools").is_none(), "{protocol:?}");
    }
}

mod budget;
