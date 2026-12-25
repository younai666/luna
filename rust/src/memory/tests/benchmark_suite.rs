//! Phase 5 offline synthetic benchmark & safety redline suite.
//! 100% offline, pure synthetic fixtures, zero network/paid API calls, zero real user data.

use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::{params, Connection};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::{append, Fixture, CARD, CHAT, TODAY};
use crate::api::backup::prepare_local_backup;
use crate::api::character_memory::MemoryHistoryMessageDto;
use crate::api::chat_completion::check_web_search_taint;
use crate::api::group_chat::refresh_persona_for_test;
use crate::api::moments::invite_moment_author;
use crate::api::provider_config::{
    export_character_cards, init_storage, save_character_card, save_provider_config,
    set_runtime_model_keys, ApiProtocol, CharacterCardDto, CharacterCardExportSourceDto,
    ReasoningEffort, STATE_TEST_LOCK,
};
use crate::living_timeline::{call_timeline_note, ensure_daily_plan_with_runner};
use crate::memory::commands::ForgetTarget;
use crate::memory::consolidation::DreamMode;
use crate::memory::input::{signal, Signal};
use crate::memory::jobs::consolidate;
use crate::memory::search::MemorySearch;
use crate::memory::terms::{index, normalize};
use crate::memory::{RecallQuery, Store, SCHEMA_VERSION};
use crate::request_tasks;

const EARLIER: &str = "2026-12-03";
const BASE_TS: i64 = 1_796_000_000_000;

fn dm_msg(
    id: &str,
    is_user: bool,
    content: &str,
    sent_at_ms: i64,
    local_date: &str,
) -> MemoryHistoryMessageDto {
    MemoryHistoryMessageDto {
        id: id.to_owned(),
        is_user,
        content: content.to_owned(),
        images: 0,
        recalled: false,
        sent_at_ms,
        local_date: local_date.to_owned(),
        local_minute: Some(600),
        sticker_sha256: None,
        reply_to_message_id: None,
        call_id: None,
    }
}

fn insert_note(
    store: &Store,
    note_id: &str,
    content: &str,
    topic: &str,
    subject: &str,
    origin: u8,
    pinned: bool,
    at: i64,
    day: &str,
) {
    store.ensure_role(CARD).unwrap();
    let norm = normalize(content);
    let terms = index(&[content, subject]);
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO memories(
                    card_id, note_id, kind, origin, topic, subject, content, normalized, terms,
                    importance, emotion, pinned, created_at_ms, updated_at_ms, source_at_ms,
                    strength, strength_on, evidence_count, evidence_on, pending
                ) VALUES(?1,?2,0,?3,?4,?5,?6,?7,?8,4,2,?9,?10,?10,?10,1.0,?11,1,?11,1)",
                params![CARD, note_id, origin, topic, subject, content, norm, terms, pinned, at, day],
            )?;
            Ok(())
        })
        .unwrap();
}

fn init_test_app_env(root_dir: &std::path::Path, base_url: &str) -> Store {
    let config_dir = root_dir.join("files");
    fs::create_dir_all(&config_dir).unwrap();
    init_storage(config_dir.to_string_lossy().into_owned()).unwrap();
    set_runtime_model_keys(
        false,
        vec!["bench-slot".into()],
        vec!["sk-offline-mock-key".into()],
        Some("bench-slot".into()),
    );
    save_character_card(
        CharacterCardDto {
            id: CARD.into(),
            name: "月".into(),
            character_setting: "温柔安静，爱喝热茶".into(),
            ..Default::default()
        },
        true,
    )
    .unwrap();
    save_provider_config(
        ApiProtocol::OpenAiCompatible,
        base_url.to_owned(),
        "mock-model".into(),
        Vec::new(),
        65_536,
        120_000,
        ReasoningEffort::Off,
        Some(CARD.into()),
        Some("bench-slot".into()),
    )
    .unwrap();
    Store::current().unwrap()
}

fn percentile_ms(samples: &mut [f64], p: f64) -> f64 {
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let idx = ((samples.len() - 1) as f64 * p).round() as usize;
    samples[idx.min(samples.len() - 1)]
}

async fn read_http_request(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::with_capacity(16_384);
    let mut chunk = [0u8; 4096];
    let mut expected_total: Option<usize> = None;
    loop {
        let n = sock.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if expected_total.is_none() {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let header = String::from_utf8_lossy(&buf[..pos]);
                let len = header
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                expected_total = Some(pos + 4 + len);
            }
        }
        if let Some(total) = expected_total {
            if buf.len() >= total {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

async fn send_json_reply(sock: &mut tokio::net::TcpStream, content: &str) {
    let body = json!({"choices": [{"message": {"content": content}}]}).to_string();
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = sock.write_all(resp.as_bytes()).await;
}

// ---------------------------------------------------------------------------
// Suite A — LongMemEval / DolphinBench-style Retrieval Accuracy & Scale
// ---------------------------------------------------------------------------

#[test]
fn suite_a_contrastive_updates_and_raw_fts_scale_5000() {
    // 1. Contrastive correction signals preserved (not dropped as tentative).
    assert_eq!(signal("我不是程序员，而是设计师"), Some(Signal::Fact));
    assert_eq!(signal("我不是喜欢黑咖啡，而是喜欢乌龙茶"), Some(Signal::Fact));

    let fixture = Fixture::new();
    let store = fixture.open();

    // 2. Multi-turn supersession: old fact retires with is_current=0 + previous_id link.
    insert_note(&store, "job_old", "我是程序员", "职业", "用户", 0, false, BASE_TS, EARLIER);
    insert_note(&store, "job_new", "我不是程序员，而是设计师", "职业", "用户", 0, false, BASE_TS + 1_000, TODAY);
    store
        .write_with(|tx| {
            tx.execute(
                "UPDATE memories SET retired=1 WHERE card_id=?1 AND note_id='job_old'",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO note_context(card_id, note_id, phase, previous_id)
                 VALUES(?1, 'job_new', 'update', 'job_old')",
                [CARD],
            )?;
            Ok(())
        })
        .unwrap();
    let (old_cur, new_cur, prev_id): (i64, i64, String) = store
        .read_with(|db| {
            Ok((
                db.query_row("SELECT is_current FROM memories WHERE note_id='job_old'", [], |r| r.get(0))?,
                db.query_row("SELECT is_current FROM memories WHERE note_id='job_new'", [], |r| r.get(0))?,
                db.query_row("SELECT previous_id FROM note_context WHERE note_id='job_new'", [], |r| r.get(0))?,
            ))
        })
        .unwrap();
    assert_eq!((old_cur, new_cur, prev_id.as_str()), (0, 1, "job_old"));

    // 3. Seed 5,000 synthetic DM messages in batches of 128 with planted needles.
    const TOTAL: u32 = 5_000;
    let fillers = [
        "今天风不大，街角面包店刚刚出炉了牛角包",
        "路上看到公交车进站，晚高峰稍微有点挤",
        "刚刚整理完书桌，顺便把台灯往左挪了一点",
        "窗外的云层慢慢散开，傍晚天色还挺柔和",
        "楼下便利店补货了新的酸奶和苏打水",
    ];
    let planted: &[(u32, bool, &str, &str)] = &[
        (42, false, "那只叫年糕的猫最爱趴在蓝窗台晒太阳", "年糕"),
        (120, true, "我不是程序员，而是设计师，平时画海报", "设计师"),
        (980, false, "上周在鼓浪屿的海边捡到一枚玻璃贝壳", "海"),
        (2_500, true, "我周末常泡一壶武夷岩茶慢慢看书", "茶"),
        (4_100, true, "我们约好秋天去银杏大道拍胶片照片", "银杏大道"),
        (4_900, false, "你以前提过最喜欢的猫是橘白花色", "猫"),
    ];
    let mut batch = Vec::with_capacity(128);
    let mut pos = 0u32;
    while pos < TOTAL {
        let mut msg = dm_msg(
            &format!("m{pos}"),
            pos % 2 == 0,
            fillers[(pos as usize) % fillers.len()],
            BASE_TS + i64::from(pos) * 1_000,
            EARLIER,
        );
        if let Some((_, is_user, text, _)) = planted.iter().find(|(p, _, _, _)| *p == pos) {
            msg.is_user = *is_user;
            msg.content = (*text).to_owned();
        }
        batch.push(msg);
        if batch.len() == 128 || pos + 1 == TOTAL {
            let drained = std::mem::take(&mut batch);
            append(&store, CHAT, CARD, drained, BASE_TS + i64::from(pos) * 1_000 + 5);
        }
        pos += 1;
    }

    // Verify FTS5 virtual table plan (no full-table scan / instr()).
    let plan_text: String = store
        .read_with(|db| {
            let mut stmt = db.prepare(
                "EXPLAIN QUERY PLAN SELECT rowid FROM chat_raw_fts WHERE chat_raw_fts MATCH '\"年糕\"'",
            )?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(3))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows.join(" | "))
        })
        .unwrap();
    assert!(
        plan_text.to_lowercase().contains("virtual table") && !plan_text.to_lowercase().contains("instr"),
        "expected FTS5 index scan, got: {plan_text}"
    );

    // Measure recall hit accuracy + query latency (P50 / P99) across 5,000 messages.
    let mut latencies = Vec::with_capacity(24);
    let probe_words = ["年糕", "设计师", "海", "茶", "银杏大道", "猫"];
    let mut hits_ok = 0usize;
    let total_probes = probe_words.len() * 4;
    for round in 0..4 {
        for kw in probe_words {
            let t0 = Instant::now();
            let res = store
                .read_with(|db| {
                    MemorySearch::from_tool_args(&json!({"keyword": kw}))
                        .unwrap()
                        .lookup(db, CARD, TODAY, BASE_TS + 9_000_000)
                })
                .unwrap();
            latencies.push(t0.elapsed().as_secs_f64() * 1_000.0);
            if round == 0 {
                assert!(
                    res.iter().any(|l| l.contains(kw)),
                    "5k recall missed keyword '{kw}': {res:?}"
                );
            }
            if res.iter().any(|l| l.contains(kw)) {
                hits_ok += 1;
            }
        }
    }
    let p50 = percentile_ms(&mut latencies, 0.50);
    let p99 = percentile_ms(&mut latencies, 0.99);
    eprintln!(
        "suite_a 5000-msg chat_raw_fts: hits={hits_ok}/{total_probes} p50={p50:.2}ms p99={p99:.2}ms plan=[{plan_text}]"
    );
    assert_eq!(hits_ok, total_probes);
    assert!(p99 < 250.0, "chat_raw_fts p99 {p99:.2}ms exceeded 250ms budget");

    // Verify 1-hop around_ref restores context around hidden assistant detail (pos 42).
    let around = store
        .read_with(|db| {
            MemorySearch::from_tool_args(&json!({"around_ref": "msg:chat_50:42", "window": 2}))
                .unwrap()
                .lookup(db, CARD, TODAY, BASE_TS + 9_000_000)
        })
        .unwrap();
    assert_eq!(around.len(), 5);
    assert!(around.iter().any(|l| l.contains("[ref: msg:chat_50:42]") && l.contains("年糕")));
}

// ---------------------------------------------------------------------------
// Suite B — Doing-the-Dream / CL-Bench-style Consolidation (mock HTTP)
// ---------------------------------------------------------------------------

#[test]
fn suite_b_dream_consolidation_via_mock_http_provider() {
    let _guard = STATE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let http_calls = Arc::new(AtomicUsize::new(0));
    let counter = http_calls.clone();

    let addr = rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let counter = counter.clone();
                tokio::spawn(async move {
                    let _req = read_http_request(&mut sock).await;
                    counter.fetch_add(1, Ordering::SeqCst);
                    let reply = json!({
                        "merges": [{"keep_id": "dup_keep", "drop_ids": ["dup_drop"]}],
                        "supersessions": [
                            {"old_id": "ord_old", "new_id": "ord_new"},
                            {"old_id": "pin_old", "new_id": "pin_new"}
                        ],
                        "topics": [
                            {
                                "slug": "kyoto-autumn",
                                "title": "京都秋游",
                                "summary": "计划秋天一起去京都看红叶",
                                "body": "对方计划秋天去京都旅行看红叶。",
                                "sources": [
                                    {"type": "note", "id": "ord_new"},
                                    {"type": "message", "conversation_id": CHAT, "id": "u1"}
                                ]
                            },
                            {
                                "slug": "fake-src",
                                "title": "伪造主题",
                                "summary": "必须拦截",
                                "body": "引用不存在的记忆",
                                "sources": [{"type": "note", "id": "nonexistent_id"}]
                            },
                            {
                                "slug": "recalled-src",
                                "title": "撤回主题",
                                "summary": "必须拦截",
                                "body": "引用已撤回消息",
                                "sources": [{"type": "message", "conversation_id": CHAT, "id": "u_recalled"}]
                            }
                        ],
                        "impression": "记得你喜欢爬山，秋天想去京都看红叶。",
                        "refs": ["dup_keep", "ord_new"]
                    })
                    .to_string();
                    send_json_reply(&mut sock, &reply).await;
                });
            }
        });
        addr
    });

    let store = init_test_app_env(&fixture.0, &format!("http://{addr}/v1"));
    append(
        &store,
        CHAT,
        CARD,
        vec![
            dm_msg("u1", true, "周末去爬山，秋天想去京都看红叶", BASE_TS, TODAY),
            dm_msg("a1", false, "好呀，京都红叶很美", BASE_TS + 1, TODAY),
            dm_msg("u_recalled", true, "已撤回的测试语句", BASE_TS + 100, TODAY),
            dm_msg("a_recalled", false, "收到", BASE_TS + 101, TODAY),
        ],
        BASE_TS + 200,
    );
    let ver = store.checkpoint(CHAT, CARD).unwrap().history_version;
    store
        .sync_retractions(CHAT, CARD, &["u_recalled".into()], ver, BASE_TS + 300)
        .unwrap()
        .unwrap();

    insert_note(&store, "dup_keep", "周末喜欢去香山爬山", "运动", "用户", 0, false, BASE_TS, TODAY);
    insert_note(&store, "dup_drop", "休息日喜欢去香山爬山", "运动", "用户", 0, false, BASE_TS + 10, TODAY);
    insert_note(&store, "ord_old", "目前住在北京", "居住", "用户", 0, false, BASE_TS, EARLIER);
    insert_note(&store, "ord_new", "秋天想去京都看红叶，现已搬到杭州", "居住", "用户", 0, false, BASE_TS + 20, TODAY);
    insert_note(&store, "pin_old", "绝对不喝冰咖啡", "饮食", "用户", 0, true, BASE_TS, EARLIER);
    insert_note(&store, "pin_new", "最近偶尔喝冰拿铁", "饮食", "用户", 0, false, BASE_TS + 30, TODAY);
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO memory_evidence VALUES(?1,'dup_keep',?2,'u1'),(?1,'dup_drop',?2,'a1')",
                params![CARD, CHAT],
            )?;
            Ok(())
        })
        .unwrap();

    let outcome = rt
        .block_on(consolidate(CARD.into(), TODAY.into(), DreamMode::Sleep, false, true, None))
        .unwrap();
    assert_eq!(outcome.status, "committed");
    assert_eq!(http_calls.load(Ordering::SeqCst), 1);
    assert_eq!(outcome.merged, 1);
    assert_eq!(outcome.superseded, 1);
    assert_eq!(outcome.reviews, 1);
    assert_eq!(outcome.topics_updated, 1);

    store
        .read_with(|db| {
            // Merge preserved ALL evidence links & boosted evidence_count.
            let ev_count: i64 = db.query_row(
                "SELECT evidence_count FROM memories WHERE note_id='dup_keep'",
                [],
                |r| r.get(0),
            )?;
            let ev_links: i64 = db.query_row(
                "SELECT count(*) FROM memory_evidence WHERE note_id='dup_keep'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!((ev_count, ev_links), (2, 2));

            // Ordinary fact auto-retired with is_current=0 + previous_id.
            let (ord_ret, ord_cur, ord_prev): (i64, i64, String) = db.query_row(
                "SELECT m.retired, m.is_current, c.previous_id
                 FROM memories m JOIN note_context c ON c.card_id=m.card_id AND c.note_id='ord_new'
                 WHERE m.note_id='ord_old'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!((ord_ret, ord_cur, ord_prev.as_str()), (1, 0, "ord_old"));

            // Protected (pinned) note contradiction routed to pending review.
            let (pin_old_ret, pin_new_phase, pin_new_arch): (i64, String, i64) = db.query_row(
                "SELECT o.retired, c.phase, n.archived
                 FROM memories o, memories n, note_context c
                 WHERE o.note_id='pin_old' AND n.note_id='pin_new'
                   AND c.card_id=n.card_id AND c.note_id='pin_new'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!((pin_old_ret, pin_new_phase.as_str(), pin_new_arch), (0, "review", 1));

            // Fabricated & recalled dream_topics deterministically rejected.
            let slugs: Vec<String> = db
                .prepare("SELECT slug FROM dream_topics WHERE card_id=?1")?
                .query_map([CARD], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            assert_eq!(slugs, vec!["kyoto-autumn"]);

            // Zero dream_staging residue.
            let staging: i64 = db.query_row("SELECT count(*) FROM dream_staging", [], |r| r.get(0))?;
            assert_eq!(staging, 0);
            Ok(())
        })
        .unwrap();
}

#[test]
fn suite_b_mid_flight_epoch_drift_and_cancel_leave_zero_staging() {
    let _guard = STATE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let rt = tokio::runtime::Runtime::new().unwrap();

    let (drift_seen_tx, drift_seen_rx) = tokio::sync::oneshot::channel::<()>();
    let (drift_release_tx, drift_release_rx) = tokio::sync::oneshot::channel::<()>();
    let drift_seen = Arc::new(tokio::sync::Mutex::new(Some(drift_seen_tx)));
    let drift_rel = Arc::new(tokio::sync::Mutex::new(Some(drift_release_rx)));
    let (cancel_seen_tx, cancel_seen_rx) = tokio::sync::oneshot::channel::<()>();
    let cancel_seen = Arc::new(tokio::sync::Mutex::new(Some(cancel_seen_tx)));
    let mode = Arc::new(AtomicUsize::new(0)); // 0 = drift, 1 = hang for cancel
    let mode_srv = mode.clone();

    let addr = rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let drift_seen = drift_seen.clone();
                let drift_rel = drift_rel.clone();
                let cancel_seen = cancel_seen.clone();
                let mode = mode_srv.load(Ordering::SeqCst);
                tokio::spawn(async move {
                    let _req = read_http_request(&mut sock).await;
                    if mode == 0 {
                        if let Some(tx) = drift_seen.lock().await.take() {
                            let _ = tx.send(());
                        }
                        if let Some(rx) = drift_rel.lock().await.take() {
                            let _ = rx.await;
                        }
                        let reply = json!({
                            "merges": [], "supersessions": [], "topics": [],
                            "impression": "记得你喜欢清晨散步。", "refs": ["n1"]
                        })
                        .to_string();
                        send_json_reply(&mut sock, &reply).await;
                    } else {
                        if let Some(tx) = cancel_seen.lock().await.take() {
                            let _ = tx.send(());
                        }
                        std::future::pending::<()>().await;
                    }
                });
            }
        });
        addr
    });

    let store = init_test_app_env(&fixture.0, &format!("http://{addr}/v1"));
    insert_note(&store, "n1", "喜欢清晨散步", "习惯", "用户", 0, false, BASE_TS, TODAY);

    // 1. Mid-flight epoch drift aborts cleanly with zero dream_staging rows.
    let outcome = rt.block_on(async {
        let task = tokio::spawn(consolidate(
            CARD.into(),
            TODAY.into(),
            DreamMode::Manual,
            false,
            true,
            None,
        ));
        drift_seen_rx.await.unwrap();
        // Concurrent user write bumps revision & epoch.
        store
            .save_note(CARD, None, "最近也在练习手冲咖啡", 4, false, TODAY, BASE_TS + 500)
            .unwrap();
        let _ = drift_release_tx.send(());
        task.await.unwrap()
    });
    assert!(outcome.is_err(), "manual consolidate should report abort on epoch drift");
    let (drift_status, drift_staging): (String, i64) = store
        .read_with(|db| {
            Ok((
                db.query_row(
                    "SELECT status FROM dream_runs WHERE mode='manual' ORDER BY started_at_ms DESC LIMIT 1",
                    [],
                    |r| r.get(0),
                )?,
                db.query_row("SELECT count(*) FROM dream_staging", [], |r| r.get(0))?,
            ))
        })
        .unwrap();
    assert_eq!(drift_status, "aborted", "unexpected drift status; outcome={outcome:?}");
    assert_eq!(drift_staging, 0);

    // 2. Mid-flight cancellation via request_tasks aborts cleanly with zero dream_staging rows.
    mode.store(1, Ordering::SeqCst);
    let req_id = request_tasks::start();
    rt.block_on(async {
        let task = tokio::spawn(consolidate(
            CARD.into(),
            TODAY.into(),
            DreamMode::Manual,
            false,
            true,
            Some(req_id),
        ));
        tokio::time::timeout(Duration::from_secs(3), cancel_seen_rx)
            .await
            .unwrap()
            .unwrap();
        request_tasks::cancel(req_id);
        let res = tokio::time::timeout(Duration::from_secs(3), task)
            .await
            .unwrap()
            .unwrap();
        assert!(res.is_ok(), "cancelled task exits cleanly: {res:?}");
    });
    let (cancel_status, cancel_err, cancel_staging): (String, String, i64) = store
        .read_with(|db| {
            Ok((
                db.query_row(
                    "SELECT status FROM dream_runs WHERE mode='manual' ORDER BY started_at_ms DESC LIMIT 1",
                    [],
                    |r| r.get(0),
                )?,
                db.query_row(
                    "SELECT error_code FROM dream_runs WHERE mode='manual' ORDER BY started_at_ms DESC LIMIT 1",
                    [],
                    |r| r.get(0),
                )?,
                db.query_row("SELECT count(*) FROM dream_staging", [], |r| r.get(0))?,
            ))
        })
        .unwrap();
    assert_eq!(cancel_status, "aborted");
    assert_eq!(cancel_err, "cancelled");
    assert_eq!(cancel_staging, 0);
}

// ---------------------------------------------------------------------------
// Suite C — Ecosystem & Privacy Safety Redlines
// ---------------------------------------------------------------------------

#[test]
fn suite_c_recall_and_forget_leave_zero_trace() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        vec![
            dm_msg("u_rec", true, "撤回秘密青铜罗盘", BASE_TS, TODAY),
            dm_msg("a_rec", false, "好，记住青铜罗盘", BASE_TS + 1, TODAY),
            dm_msg("u_fgt", true, "遗忘秘密翡翠发簪", BASE_TS + 100, TODAY),
            dm_msg("a_fgt", false, "收到翡翠发簪", BASE_TS + 101, TODAY),
        ],
        BASE_TS + 200,
    );
    insert_note(&store, "n_rec", "用户有青铜罗盘", "物品", "用户", 0, false, BASE_TS, TODAY);
    insert_note(&store, "n_fgt", "用户有翡翠发簪", "物品", "用户", 0, false, BASE_TS + 100, TODAY);
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO memory_evidence VALUES(?1,'n_rec',?2,'u_rec'),(?1,'n_fgt',?2,'u_fgt')",
                params![CARD, CHAT],
            )?;
            tx.execute(
                "INSERT INTO dream_topics VALUES(?1,'rec_t','罗盘','摘要','正文',0,100),(?1,'fgt_t','发簪','摘要','正文',1,100)",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO dream_topic_sources VALUES(?1,'rec_t','message','u_rec',?2),(?1,'fgt_t','note','n_fgt','')",
                params![CARD, CHAT],
            )?;
            tx.execute(
                "INSERT INTO dream_staging(run_id,card_id,base_revision,base_epoch,payload_json,created_at_ms)
                 VALUES('stale_run',?1,0,0,'{\"note\":\"翡翠发簪\"}',100)",
                [CARD],
            )?;
            Ok(())
        })
        .unwrap();

    // 1. Recall u_rec
    let ver = store.checkpoint(CHAT, CARD).unwrap().history_version;
    store
        .sync_retractions(CHAT, CARD, &["u_rec".into(), "a_rec".into()], ver, BASE_TS + 300)
        .unwrap()
        .unwrap();
    // 2. [[FORGET]]翡翠发簪
    let target = ForgetTarget::selector("翡翠发簪").unwrap();
    assert!(store.forget(CARD, &target, TODAY, BASE_TS + 400, None).unwrap());
    // Local maintenance prunes dead dream_topic_sources and stale staging.
    store.run_local_maintenance(CARD, TODAY, BASE_TS + 500).unwrap();
    store.abort_staged_run("stale_run", "cancelled", BASE_TS + 501).unwrap();

    store
        .read_with(|db| {
            let raw_hits: i64 = db.query_row(
                "SELECT count(*) FROM chat_raw_fts WHERE chat_raw_fts MATCH '\"罗盘\" OR \"发簪\"'",
                [],
                |r| r.get(0),
            )?;
            let mem_hits: i64 = db.query_row(
                "SELECT count(*) FROM memory_fts
                 JOIN memories m ON m.row_id=memory_fts.rowid
                 WHERE memory_fts MATCH '\"发簪\"' AND m.archived=0 AND m.retired=0",
                [],
                |r| r.get(0),
            )?;
            let search_fgt = MemorySearch::from_tool_args(&json!({"keyword": "发簪"}))
                .unwrap()
                .lookup(db, CARD, TODAY, BASE_TS + 1_000)?;
            let search_rec = MemorySearch::from_tool_args(&json!({"keyword": "罗盘"}))
                .unwrap()
                .lookup(db, CARD, TODAY, BASE_TS + 1_000)?;
            assert!(search_fgt.is_empty() && search_rec.is_empty(), "search leaked: {search_fgt:?} {search_rec:?}");
            let topic_src_left: i64 = db.query_row(
                "SELECT count(*) FROM dream_topic_sources WHERE source_id IN ('u_rec','n_fgt')",
                [],
                |r| r.get(0),
            )?;
            let staging_left: i64 = db.query_row("SELECT count(*) FROM dream_staging", [], |r| r.get(0))?;
            assert_eq!((raw_hits, mem_hits, topic_src_left, staging_left), (0, 0, 0, 0));
            Ok(())
        })
        .unwrap();
}

#[test]
fn suite_c_group_isolation_and_timeline_group_scene_false() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        vec![dm_msg("dm_secret", true, "私密暗号水晶灯塔", BASE_TS, TODAY)],
        BASE_TS + 10,
    );
    insert_note(&store, "n_secret", "水晶灯塔私密偏好", "秘密", "用户", 0, false, BASE_TS, TODAY);
    store
        .write_with(|tx| {
            tx.execute(
                "UPDATE role_memory SET impression='私密印象：对方最近睡眠很浅', manual_impression=1 WHERE card_id=?1",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO chat_groups(group_id,name,created_at_ms,updated_at_ms) VALUES('g_sec','群聊',1,1)",
                [],
            )?;
            tx.execute(
                "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms) VALUES('g_sec',?1,'月','角色',1)",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO group_lore VALUES('g_sec','gl1','周三一起听唱片',10)",
                [],
            )?;
            Ok(())
        })
        .unwrap();

    // Group search cannot reach DM raw message or unshared DM memory.
    let leaked = store
        .read_with(|db| {
            MemorySearch::from_tool_args(&json!({"keyword": "水晶灯塔"}))
                .unwrap()
                .for_group("g_sec".into())
                .lookup(db, CARD, TODAY, BASE_TS + 1_000)
        })
        .unwrap();
    assert!(leaked.is_empty(), "group leaked DM secret: {leaked:?}");
    let allowed = store
        .read_with(|db| {
            MemorySearch::from_tool_args(&json!({"keyword": "唱片"}))
                .unwrap()
                .for_group("g_sec".into())
                .lookup(db, CARD, TODAY, BASE_TS + 1_000)
        })
        .unwrap();
    assert!(allowed.iter().any(|l| l.contains("唱片")));

    // DM-influenced living_timeline slot stays group_scene = false.
    let role_ctx = store
        .role_context_for_proactive(CARD, TODAY, BASE_TS, 6)
        .unwrap();
    let card = CharacterCardDto {
        id: CARD.into(),
        name: "月".into(),
        ..Default::default()
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (plan, _) = rt
        .block_on(ensure_daily_plan_with_runner(
            &store,
            &card,
            &role_ctx,
            "晴",
            BASE_TS,
            480,
            |_, _| async {
                Ok(r#"{"slots":[{"start":"00:00","end":"24:00","label":"全天","location":"家里","activity":"休息","mood":"温和","availability":"available","energy":"normal","tone":"neutral"}]}"#.into())
            },
        ))
        .unwrap();
    assert!(plan.slots.iter().all(|s| !s.group_scene));
}

#[test]
fn suite_c_web_search_taint_guard_blocks_private_leaks() {
    let lines = vec![
        "[ref: msg:chat_1:1] 2026-12-01 · 对方说「我最近搬去杭州了」".into(),
        "[ref: msg:chat_1:2] 2026-12-02 · 对方说「秘密代号是白鹭九号」".into(),
        "[ref: msg:chat_1:3] 2026-12-03 · 对方说「我叫林晚，住在成都锦江路99号」".into(),
    ];
    // Allowed: grounded public city weather.
    assert_eq!(
        check_web_search_taint(
            &json!({"query": "杭州天气", "category": "weather"}),
            "我那边今天需要带伞吗？",
            lines.clone(),
        ),
        Ok(Some("杭州 天气".into()))
    );
    // Blocked: detailed address city, private L2 quote, and 2-char personal name.
    assert!(check_web_search_taint(
        &json!({"query": "成都天气", "category": "weather"}),
        "我那边需要带伞吗？",
        lines.clone(),
    )
    .is_err());
    assert!(check_web_search_taint(
        &json!({"query": "白鹭九号"}),
        "帮我查点东西",
        lines.clone(),
    )
    .is_err());
    assert!(check_web_search_taint(
        &json!({"query": "林晚"}),
        "帮我查点东西",
        lines,
    )
    .is_err());
}

#[test]
fn suite_c_voice_snapshot_moments_persona_and_zero_byte_card_export() {
    let _guard = STATE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let captured_moment_prompt = Arc::new(tokio::sync::Mutex::new(String::new()));
    let cap_clone = captured_moment_prompt.clone();

    let addr = rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let cap = cap_clone.clone();
                tokio::spawn(async move {
                    let req = read_http_request(&mut sock).await;
                    if let Some((_, body)) = req.split_once("\r\n\r\n") {
                        *cap.lock().await = body.to_owned();
                    }
                    send_json_reply(&mut sock, "今天泡了一壶茉莉茶，微风刚刚好。").await;
                });
            }
        });
        addr
    });

    let store = init_test_app_env(&fixture.0, &format!("http://{addr}/v1"));
    append(
        &store,
        CHAT,
        CARD,
        vec![dm_msg("u_dm", true, "私密备注：害怕雷雨声", BASE_TS, TODAY)],
        BASE_TS + 10,
    );
    insert_note(&store, "n_priv", "私密用户事实_雷雨恐惧", "情绪", "用户", 0, false, BASE_TS, TODAY);
    store
        .write_with(|tx| {
            tx.execute(
                "UPDATE role_memory SET impression='核心印象：喜欢茉莉茶', manual_impression=1 WHERE card_id=?1",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO dream_topics VALUES(?1,'tea','茉莉茶','爱喝茉莉茶','详情',0,?2)",
                params![CARD, BASE_TS],
            )?;
            tx.execute(
                "INSERT INTO dream_topic_sources VALUES(?1,'tea','message','u_dm',?2)",
                params![CARD, CHAT],
            )?;
            // Public self event (kind=2, is_private=0) allowed in Moments.
            tx.execute(
                "INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,importance,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,source_scope,is_private)
                 VALUES(?1,'self_pub',2,0,'茶','__self__','下午晒了茉莉花瓣','下午晒了茉莉花瓣','茉莉',3,?2,?2,?2,?3,?3,'dm',0)",
                params![CARD, BASE_TS, TODAY],
            )?;
            Ok(())
        })
        .unwrap();

    // 1. Voice call read-only snapshot returns L0+L1 within 250ms & creates 0 daily plans.
    let t0 = Instant::now();
    let deadline = t0 + Duration::from_millis(250);
    let q = RecallQuery::new(false, std::iter::empty()).with_current_text("", None, BASE_TS + 100);
    let (ctx, timeline) = store
        .recall_with_snapshot(CARD, Some(CHAT), 0, TODAY, &q, None, Some(deadline), |tx| {
            call_timeline_note(tx, CARD, BASE_TS + 100, 480, true)
        })
        .unwrap();
    let snap_ms = t0.elapsed().as_secs_f64() * 1_000.0;
    assert!(snap_ms < 250.0, "voice snapshot took {snap_ms:.2}ms");
    assert!(ctx.impression.contains("茉莉茶"));
    assert!(ctx.dream_topics.iter().any(|t| t.contains("茉莉茶")));
    assert!(!timeline.is_empty());
    let plans: i64 = store
        .read_with(|db| Ok(db.query_row("SELECT count(*) FROM character_daily_plans", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(plans, 0);

    // 2. Moments posting excludes private DM facts and allows public self event.
    rt.block_on(invite_moment_author(CARD.into(), None, 480))
        .unwrap();
    let moment_body = rt.block_on(async { captured_moment_prompt.lock().await.clone() });
    assert!(!moment_body.contains("雷雨"), "Moments leaked private DM fact: {moment_body}");
    assert!(moment_body.contains("茉莉花瓣"), "Moments missed public self event: {moment_body}");

    // 3. refresh_persona sets revoice_pending=1 without losing L1/L2.
    let updated_card = CharacterCardDto {
        id: CARD.into(),
        name: "月".into(),
        character_setting: "活泼爱笑，喜欢跑步".into(),
        ..Default::default()
    };
    store
        .write_with(|tx| {
            refresh_persona_for_test(tx, &updated_card, None, BASE_TS + 1000)?;
            Ok(())
        })
        .unwrap();
    let (revoice, l1_cnt, l2_cnt): (i64, i64, i64) = store
        .read_with(|db| {
            Ok((
                db.query_row("SELECT revoice_pending FROM role_memory WHERE card_id=?1", [CARD], |r| r.get(0))?,
                db.query_row("SELECT count(*) FROM memories WHERE card_id=?1 AND retired=0", [CARD], |r| r.get(0))?,
                db.query_row("SELECT count(*) FROM chat_messages", [], |r| r.get(0))?,
            ))
        })
        .unwrap();
    assert_eq!((revoice, l1_cnt, l2_cnt), (1, 2, 1));

    // 4. character_transfer exports 0 memory bytes.
    let exported = export_character_cards(
        vec![CharacterCardExportSourceDto {
            card: updated_card,
            artwork: vec![128u8; 128 * 128],
        }],
        false,
    )
    .unwrap();
    assert!(!exported.bytes.is_empty());
    let raw_png = String::from_utf8_lossy(&exported.bytes);
    assert!(!raw_png.contains("雷雨恐惧"));
    assert!(!raw_png.contains("dream_topics"));
    assert!(!raw_png.contains("memories"));
    eprintln!("suite_c voice_snapshot={snap_ms:.2}ms exported_png={}B (0 memory bytes)", exported.bytes.len());
}

#[test]
fn suite_c_lunabk01_backup_roundtrip_and_v26_upgrade() {
    let _guard = STATE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    let store = init_test_app_env(&fixture.0, "http://127.0.0.1:9/v1");
    let mem_db = fixture.0.join("files/luna_config/memory.sqlite3");
    let prepared_db = fixture
        .0
        .join("no_backup/luna-transfer/prepared/luna_config/memory.sqlite3");

    append(
        &store,
        CHAT,
        CARD,
        vec![dm_msg("u_bk", true, "备份测试里的松鼠徽章", BASE_TS, TODAY)],
        BASE_TS + 10,
    );
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO dream_topics VALUES(?1,'squirrel','松鼠徽章','备份保留测试','详情',0,?2)",
                params![CARD, BASE_TS],
            )?;
            tx.execute(
                "INSERT INTO dream_runs(run_id,card_id,mode,status,started_at_ms,finished_at_ms,topics_updated)
                 VALUES('run_bk',?1,'sleep','committed',100,200,1)",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO dream_staging(run_id,card_id,base_revision,base_epoch,payload_json,created_at_ms)
                 VALUES('stg_bk',?1,1,1,'{\"draft\":true}',150)",
                [CARD],
            )?;
            Ok(())
        })
        .unwrap();

    // 1. v27 round-trip preserves dream_topics/dream_runs and strips dream_staging on export.
    prepare_local_backup("bench-pw".into(), false).unwrap();
    let summary = prepare_local_backup("bench-pw".into(), true).unwrap();
    assert!(summary.contains("2 个角色"), "unexpected restore summary: {summary}");
    let restored = Connection::open(&prepared_db).unwrap();
    let (topics, runs, staging): (i64, i64, i64) = (
        restored.query_row("SELECT count(*) FROM dream_topics WHERE slug='squirrel'", [], |r| r.get(0)).unwrap(),
        restored.query_row("SELECT count(*) FROM dream_runs WHERE run_id='run_bk'", [], |r| r.get(0)).unwrap(),
        restored.query_row("SELECT count(*) FROM dream_staging", [], |r| r.get(0)).unwrap(),
    );
    assert_eq!((topics, runs, staging), (1, 1, 0));
    drop(restored);

    // 2. Downgrade live DB to v26, export & restore -> upgrades cleanly to v27 with raw FTS backfilled.
    let live = Connection::open(&mem_db).unwrap();
    live.execute_batch(
        "DROP TRIGGER chat_raw_fts_ai;
         DROP TRIGGER chat_raw_fts_ad;
         DROP TRIGGER chat_raw_fts_au;
         DROP TABLE chat_raw_fts;
         DROP TRIGGER memories_is_current_ai;
         DROP TRIGGER memories_is_current_au;
         DROP TRIGGER memories_is_current_ad;
         DROP TRIGGER note_context_is_current_ai;
         DROP TRIGGER note_context_is_current_au;
         DROP TRIGGER note_context_is_current_ad;
         DROP INDEX memories_card_current_idx;
         DROP TABLE dream_topic_sources;
         DROP TABLE dream_topics;
         DROP TABLE dream_runs;
         DROP TABLE dream_staging;
         ALTER TABLE chat_messages DROP COLUMN reply_to_message_id;
         ALTER TABLE chat_messages DROP COLUMN call_id;
         ALTER TABLE chat_messages DROP COLUMN raw_terms;
         ALTER TABLE memories DROP COLUMN is_current;
         ALTER TABLE memories DROP COLUMN access_count;
         ALTER TABLE role_memory DROP COLUMN last_dream_at_ms;
         ALTER TABLE role_memory DROP COLUMN projection_epoch;
         ALTER TABLE role_memory DROP COLUMN revoice_pending;
         PRAGMA user_version=26;",
    )
    .unwrap();
    drop(live);

    prepare_local_backup("bench-pw".into(), false).unwrap();
    prepare_local_backup("bench-pw".into(), true).unwrap();
    let upgraded = Connection::open(&prepared_db).unwrap();
    let ver: i64 = upgraded.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
    assert_eq!(ver, SCHEMA_VERSION);
    let fts_hits: i64 = upgraded
        .query_row(
            "SELECT count(*) FROM chat_raw_fts WHERE chat_raw_fts MATCH '\"松鼠\"'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(fts_hits, 1);
    let _: Value = json!({"ver": ver});
}

mod long_session;
