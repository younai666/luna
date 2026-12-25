use super::super::{batch, exchange, Mode};
use super::*;
use crate::api::chat_completion::{call::realtime_call_context, send_chat_completion};
use crate::background_inbox::{
    ack_inbox_events_internal, execute_detached_job, list_pending_inbox_events_internal,
};

const AT: i64 = 1_796_356_800_000;
const LOCAL: &str = "2026-12-04T12:00:00+08:00";
const SUMMARY: &str = "用户长期收集纸做的蓝月亮。";
const MID: &str = "我一直喜欢收集木刻明信片。";
const LAST: &str = "我一直喜欢收集手绘星图。";
const UPDATE: &str = "乐团面试已经取消了，别再提醒我了。";

fn archive_three_batches(store: &Store) -> u32 {
    let history = (1..=60)
        .flat_map(|n| {
            let text = match n {
                1 => "我一直喜欢收集纸做的蓝月亮。",
                17 => MID,
                33 => LAST,
                58 => "撤回标识石榴灯",
                _ => "晚安。",
            };
            exchange(n, text, TODAY)
        })
        .collect();
    append(store, CHAT, CARD, history, AT - 10_000);
    let plan = || {
        store
            .observation(CHAT, CARD, TODAY, AT, Mode::Archive { threshold: 180 })
            .unwrap()
            .unwrap()
    };
    let boundary = || store.checkpoint(CHAT, CARD).unwrap().retained_start;
    let first = plan();
    assert!(first.input().validate("incomplete").is_err());
    assert_eq!(boundary(), 0);
    // Sync while the first archive is still in flight.
    append(store, CHAT, CARD, exchange(61, UPDATE, TODAY), AT - 8000);
    batch(
        store,
        &first,
        json!([]),
        json!([{"text":SUMMARY,"refs":["u1.1"]}]),
    );
    assert_eq!(boundary(), 32);
    let stale = plan();
    let output = stale.input().validate(r#"{"entries":[],"threads":[]}"#).unwrap();
    store
        .sync_retractions(CHAT, CARD, &["m58-0".into()], stale.history_version, AT - 6000)
        .unwrap()
        .unwrap();
    assert!(
        !store
            .commit_observation(&stale, output, AT, None)
            .unwrap()
            .committed
    );
    assert_eq!(boundary(), 32);
    for (end, text, source) in [(64, MID, "u33.1"), (96, LAST, "u65.1")] {
        let next = plan();
        batch(store, &next, json!([]), json!([{"text":text,"refs":[source]}]));
        assert_eq!(boundary(), end);
    }
    boundary()
}

#[test]
fn archived_session_survives_calls_and_both_detached_paths() {
    let _guard = STATE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let server = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let req = read_http_request(&mut sock).await;
                tx.send(req.split_once("\r\n\r\n").unwrap().1.to_owned()).unwrap();
                send_json_reply(&mut sock, "我知道啦。").await;
            }
        });
        let store = init_test_app_env(&fixture.0, &url);
        let start = archive_three_batches(&store);
        save_provider_config(
            ApiProtocol::OpenAiCompatible, url, "mock-model".into(), vec![], 8192, 0,
            ReasoningEffort::Off, Some(CARD.into()), Some("bench-slot".into()),
        ).unwrap();
        seed_plan(&store, AT).await;
        let reopened = Store::at(store.data_dir()).unwrap();
        let visible = reopened.role_context_for_proactive(CARD, TODAY, AT, 14).unwrap();
        assert_eq!(visible.recent_start, 107); // 122 rows, one retracted inside this window.
        let ctx = reopened.context(CARD, Some(CHAT), start, TODAY, "说点别的吧").unwrap();
        assert!(ctx.recent_background.iter().any(|s| s.contains(SUMMARY)), "{ctx:?}");
        let messages = json!([{"role":"user","content":UPDATE},{"role":"assistant","content":"嗯，我在听。"},{"role":"user","content":"说点别的吧"}]);
        let turns = || serde_json::from_value(messages.clone()).unwrap();
        let verify = |channel: &str, body: &str| {
            assert!(body.contains("整理画册"), "{channel} lost the role schedule");
            assert!(body.contains(UPDATE), "{channel} lost the correction");
            assert!(!body.contains("石榴灯"), "{channel} revived a retraction");
            for line in [SUMMARY, MID, LAST] {
                assert!(body.contains(line), "{channel} lost a committed summary");
            }
        };
        let call = realtime_call_context(CARD.into(), Some(CHAT.into()), turns(), start, LOCAL.into()).await.unwrap();
        verify("call", &call);
        let reply = send_chat_completion(turns(), Some(CHAT.into()), start, None, None, Some(CARD.into()), None, Default::default(), Some(LOCAL.into()), None).await;
        assert!(reply.ok, "{}", reply.error_message);
        verify("foreground", &rx.try_recv().unwrap());

        let root = fixture.0.join("files");
        let dir = root.join("luna_detached_jobs");
        fs::create_dir_all(&dir).unwrap();
        for kind in ["chat_reply", "quick_reply"] {
            let mut job = json!({"kind":kind,"card_id":CARD, "user_sent_at_ms":AT,"user_text":"说点别的吧","local_offset_minutes":480});
            if kind == "chat_reply" {
                job["conversation_id"] = json!(CHAT);
                job["retained_start"] = json!(start);
                job["messages"] = messages.clone();
                job["local_time"] = json!(LOCAL);
            }
            fs::write(dir.join(format!("{kind}.json")), job.to_string()).unwrap();
            let run = || execute_detached_job(root.to_str().unwrap(), kind);
            let result = serde_json::to_value(run().await.unwrap()).unwrap();
            assert_eq!(result["ok"], true, "{result}");
            assert_eq!(result["conversation_id"], CHAT);
            verify(kind, &rx.try_recv().unwrap());
            let resumed = serde_json::to_value(run().await.unwrap()).unwrap();
            assert_eq!(resumed["resumed"], true);
            assert_eq!(resumed["event_id"], result["event_id"]);
            assert!(rx.try_recv().is_err());
            let events = list_pending_inbox_events_internal(&reopened).unwrap();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].event_id, result["event_id"]);
            ack_inbox_events_internal(&reopened, &[events[0].event_id.clone()]).unwrap();
            assert!(list_pending_inbox_events_internal(&reopened).unwrap().is_empty());
        }
        server.abort();
    });
}

async fn seed_plan(store: &Store, at: i64) {
    let role = store
        .role_context_for_proactive(
            CARD,
            &crate::living_timeline::resolve_local_clock(at, 480).local_date,
            at,
            6,
        )
        .unwrap();
    let (card, _) = crate::api::provider_config::character_reply_context(Some(CARD)).unwrap();
    let (plan, _) = ensure_daily_plan_with_runner(
        store, &card, &role, "晴", at, 480, |_, _| async {
            Ok(r#"{"slots":[{"start":"00:00","end":"24:00","label":"全天","location":"家里","activity":"整理画册","mood":"温和","availability":"available","energy":"normal","tone":"neutral"}]}"#.into())
        },
    ).await.unwrap();
    assert_ne!(plan.generated_at_ms, 0);
}

#[test]
#[ignore = "Offline scale test. Indexes 100k synthetic messages, then uses loopback HTTP."]
fn long_history_scale() {
    let _guard = STATE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let server = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let req = read_http_request(&mut sock).await;
                let body = req.split_once("\r\n\r\n").unwrap().1;
                let payload: Value = serde_json::from_str(body).unwrap();
                let last = payload["messages"].as_array().unwrap().last().unwrap();
                let tool = last["role"] == "tool";
                let units = (body.len() + body.chars().count()).div_ceil(4) + 64;
                tx.send((tool, units, last.to_string().contains("竹影七九"), body.contains(UPDATE))).unwrap();
                if tool {
                    send_json_reply(&mut sock, "找到了。").await;
                } else {
                    let answer = json!({"choices":[{"message":{"role":"assistant","tool_calls":[{
                        "id":"lookup","type":"function","function":{"name":"memory_search","arguments":r#"{"keyword":"青瓷票根"}"#}
                    }]},"finish_reason":"tool_calls"}]}).to_string();
                    let response = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len());
                    sock.write_all(response.as_bytes()).await.unwrap();
                }
            }
        });
        let store = init_test_app_env(&fixture.0, &url);
        seed_plan(&store, AT).await;
        let mut pos = 0u32;
        for count in [10_000, 50_000, 100_000] {
            while pos < count {
                let end = (pos + 128).min(count);
                let rows = (pos..end).map(|idx| {
                    let text = if idx == 42 { "那张青瓷票根背面写的是竹影七九。" } else { "晚风吹过湖面。" };
                    dm_msg(&format!("s{idx}"), idx % 2 == 0, text, AT - 200_000 + i64::from(idx), TODAY)
                }).collect();
                append(&store, CHAT, CARD, rows, AT - 1000);
                pos = end;
            }
            assert_eq!(store.checkpoint(CHAT, CARD).unwrap().indexed_count, count);
            for capacity in [8192, 32768, 262144] {
                let config = save_provider_config(ApiProtocol::OpenAiCompatible, url.clone(), "mock-model".into(), vec![], capacity, 0, ReasoningEffort::Off, Some(CARD.into()), Some("bench-slot".into())).unwrap();
                assert_eq!(config.context_length, capacity);
                let mut elapsed = Vec::new();
                let mut total_units = 0;
                let mut peak = 0;
                for _ in 0..20 {
                    let turns = serde_json::from_value(json!([
                        {"role":"user","content":UPDATE},{"role":"assistant","content":"知道了。"},
                        {"role":"user","content":"我上次说那张票根背面写的是什么来着？"}
                    ])).unwrap();
                    let began = Instant::now();
                    let reply = send_chat_completion(turns, Some(CHAT.into()), count, None, None, Some(CARD.into()), None, Default::default(), Some(LOCAL.into()), None).await;
                    elapsed.push(began.elapsed().as_secs_f64() * 1000.0);
                    assert!(reply.ok && !reply.memory_unavailable, "{}", reply.error_message);
                    let a = rx.try_recv().unwrap();
                    let b = rx.try_recv().unwrap();
                    assert!(!a.0 && b.0 && b.2 && a.3 && b.3 && rx.try_recv().is_err(), "{a:?} {b:?}");
                    total_units += a.1 + b.1;
                    peak = peak.max(a.1).max(b.1);
                }
                eprintln!("rows={count} cap={capacity} hits=20/20 requests=40 units={total_units} peak={peak} p50={:.2}ms p95={:.2}ms", percentile_ms(&mut elapsed, 0.50), percentile_ms(&mut elapsed, 0.95));
                assert!(peak + ((capacity as usize / 8).clamp(512, 8192)) <= capacity as usize);
            }
        }
        server.abort();
    });
}

#[test]
fn cancelled_interview_stops_due_gate_and_next_day_checkin_after_reopen() {
    use super::super::{fact_entry, incremental};
    use crate::proactive_engine::*;
    let _guard = STATE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let store = init_test_app_env(&fixture.0, "http://127.0.0.1:1/v1");
    let mut old: Option<String> = None;
    for (n, text, date) in [
        (1, "2026-12-05要去参加乐团面试。", Some("2026-12-05")),
        (2, "乐团面试改到2026-12-06了。", Some("2026-12-06")),
        (3, UPDATE, None),
    ] {
        append(&store, CHAT, CARD, exchange(n, text, TODAY), AT);
        let plan = incremental(&store, CHAT, TODAY);
        let mut entry = fact_entry(2 * n - 1, "乐团面试", text, 4, 1);
        entry["event_date"] = json!(date);
        entry["phase"] = json!(if date.is_some() { "open" } else { "closed" });
        if let Some(previous) = &old {
            entry["replaces"] = json!(previous);
            entry["new_value"] = json!(text);
        }
        batch(&store, &plan, json!([entry]), json!([]));
        let (id, fact): (String,String) = store.read_with(|db| Ok(db.query_row(
            "SELECT note_id,content FROM memories WHERE card_id=?1 AND retired=0 AND topic='乐团面试' ORDER BY source_at_ms DESC LIMIT 1",
            [CARD], |r| Ok((r.get(0)?,r.get(1)?)))?)).unwrap();
        assert_eq!(fact, text);
        old = Some(id);
        for day in ["2026-12-05", "2026-12-06"] {
            let role = store
                .role_context_for_proactive(CARD, day, AT + 86400000, 10)
                .unwrap();
            assert_eq!(has_due_commitment(&role, day), date == Some(day), "{n} {day}");
            assert_eq!(
                store.has_due_commitment_fast(CARD, day, AT + 86400000).unwrap(),
                date == Some(day)
            );
        }
    }
    // Move the entire event out of both the raw prompt window and the
    // proactive engine's ten most recent rows before checking the next tick.
    let filler = (4..=20).flat_map(|n| exchange(n, "晚安。", TODAY)).collect();
    append(&store, CHAT, CARD, filler, AT);
    let archive = store
        .observation(CHAT, CARD, TODAY, AT + 2000, Mode::Archive { threshold: 180 })
        .unwrap()
        .unwrap();
    batch(&store, &archive, json!([]), json!([]));
    let reopened = Store::at(store.data_dir()).unwrap();
    let start = reopened.checkpoint(CHAT, CARD).unwrap().retained_start;
    assert!(start >= 6);
    let now = AT + 3 * 86400000;
    for day in ["2026-12-05", "2026-12-06"] {
        let role = reopened.role_context_for_proactive(CARD, day, now, 10).unwrap();
        assert!(!has_due_commitment(&role, day));
        assert!(!reopened.has_due_commitment_fast(CARD, day, now).unwrap());
    }
    assert!(reopened
        .reserve_event_checkin(CARD, "2026-12-07", now)
        .unwrap()
        .is_none());
    let (card, _) = crate::api::provider_config::character_reply_context(Some(CARD)).unwrap();
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        seed_plan(&reopened, now).await;
        // No recent utterance can supply the correction when the call connects.
        let opening = realtime_call_context(
            CARD.into(), Some(CHAT.into()), Vec::new(), start, "2026-12-07T12:00:00+08:00".into(),
        ).await.unwrap();
        assert!(opening.contains("已结束，勿追问") && opening.contains("取消"), "{opening}");
        assert!(!opening.contains("改到2026-12-06"));
        let mut state = set_role_proactive_enabled_internal(&reopened, CARD, true, now, 480, 1).unwrap();
        state.next_wake_at_ms = Some(now - 1000);
        save_proactive_state(&reopened, &state).unwrap();
        let result =
            execute_proactive_tick_with_runner(&reopened, &card, now, 480, 10, |_, prompt| async move {
                assert!(prompt.contains("已结束，勿追问") && prompt.contains("取消"));
                assert!(!prompt.contains("改到2026-12-06"));
                assert!(!prompt.contains("post_event_checkins"));
                Ok("SKIP".into())
            })
            .await;
        assert_eq!(result.skip_reason, "value_gate_skip", "{result:?}");
        assert_eq!(load_proactive_state(&reopened, CARD).unwrap().sent_today_count, 0);
        assert!(list_pending_inbox_events_internal(&reopened).unwrap().is_empty());
    });
}
