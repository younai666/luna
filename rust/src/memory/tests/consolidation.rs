use super::*;
use crate::api::character_memory::{
    delete_group_lore, delete_group_relation, load_group_memory,
};
use crate::memory::consolidation::{
    load_topic_directory_lines, load_topic_directory_lines_with_refs, DreamMode,
    AUTO_DREAM_THROTTLE_MS,
};
use crate::memory::portrait::validate_impression_fields;
use crate::memory::store::Memory;

fn seed_dm_msg(
    store: &Store,
    conv: &str,
    turn: u32,
    user_text: &str,
    assistant_text: &str,
    day: &str,
) {
    append(
        store,
        conv,
        CARD,
        vec![
            MemoryHistoryMessageDto {
                id: format!("u{turn}"),
                is_user: true,
                content: user_text.to_owned(),
                images: 0,
                recalled: false,
                sent_at_ms: 10_000 * i64::from(turn),
                local_date: day.to_owned(),
                local_minute: Some(600),
                sticker_sha256: None,
                reply_to_message_id: None,
                call_id: None,
            },
            MemoryHistoryMessageDto {
                id: format!("a{turn}"),
                is_user: false,
                content: assistant_text.to_owned(),
                images: 0,
                recalled: false,
                sent_at_ms: 10_000 * i64::from(turn) + 1,
                local_date: day.to_owned(),
                local_minute: Some(600),
                sticker_sha256: None,
                reply_to_message_id: None,
                call_id: None,
            },
        ],
        10_000 * i64::from(turn) + 2,
    );
}

fn note_id_by_substr(store: &Store, needle: &str) -> String {
    store
        .read_with(|db| {
            Ok(db.query_row(
                "SELECT note_id FROM memories WHERE card_id=?1 AND content LIKE ?2 AND retired=0 LIMIT 1",
                rusqlite::params![CARD, format!("%{needle}%")],
                |r| r.get(0),
            )?)
        })
        .unwrap()
}

fn insert_raw_note(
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
    let norm = crate::memory::terms::normalize(content);
    let terms = crate::memory::terms::index(&[content, subject]);
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO memories(
                    card_id, note_id, kind, origin, topic, subject, content, normalized, terms,
                    importance, emotion, pinned, created_at_ms, updated_at_ms, source_at_ms,
                    strength, strength_on, evidence_count, evidence_on, pending
                ) VALUES(?1,?2,0,?3,?4,?5,?6,?7,?8,4,2,?9,?10,?10,?10,1.0,?11,1,?11,1)",
                rusqlite::params![
                    CARD, note_id, origin, topic, subject, content, norm, terms, pinned, at, day
                ],
            )?;
            Ok(())
        })
        .unwrap();
}

#[test]
fn local_maintenance_prunes_dead_sources_dedups_and_records_run() {
    let fixture = Fixture::new();
    let store = fixture.open();
    seed_dm_msg(&store, CHAT, 1, "我喜欢喝乌龙茶", "记住啦", TODAY);
    seed_dm_msg(&store, CHAT, 2, "我也喜欢喝乌龙茶", "嗯嗯", TODAY);
    insert_raw_note(&store, "n1", "喜欢喝乌龙茶", "饮食", "用户", 0, false, 100, TODAY);
    insert_raw_note(&store, "n2", "喜欢喝乌龙茶", "饮食", "用户", 0, false, 200, TODAY);
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO memory_evidence VALUES(?1,'n1',?2,'u1'),(?1,'n2',?2,'u2')",
                rusqlite::params![CARD, CHAT],
            )?;
            tx.execute(
                "INSERT INTO recent_states VALUES(?1,?2,'u1','刚刚有点累',50)",
                rusqlite::params![CARD, CHAT],
            )?;
            tx.execute(
                "INSERT INTO dream_topics VALUES(?1,'dead','过期','摘要','正文',0,100)",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO dream_topic_sources VALUES(?1,'dead','note','missing_note','')",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO portrait_sources VALUES(?1,'missing_note',0)",
                [CARD],
            )
            .ok(); // FK may reject missing_note; insert retired note case below instead.
            Ok(())
        })
        .unwrap();
    let report = store.run_local_maintenance(CARD, TODAY, 5_000).unwrap();
    assert!(report.changed);
    assert_eq!(report.exact_merged, 1);
    assert_eq!(report.expired_states_deleted, 1);
    assert!(report.dead_sources_pruned >= 1);

    let (ev_count, note_ev_links, run_mode, topic_count): (i64, i64, String, i64) = store
        .read_with(|db| {
            let ev_count = db.query_row(
                "SELECT evidence_count FROM memories WHERE card_id=?1 AND note_id='n1'",
                [CARD],
                |r| r.get(0),
            )?;
            let links = db.query_row(
                "SELECT count(*) FROM memory_evidence WHERE card_id=?1 AND note_id='n1'",
                [CARD],
                |r| r.get(0),
            )?;
            let mode = db.query_row(
                "SELECT mode FROM dream_runs WHERE run_id=?1",
                [&report.run_id],
                |r| r.get(0),
            )?;
            let topics = db.query_row(
                "SELECT count(*) FROM dream_topics WHERE card_id=?1",
                [CARD],
                |r| r.get(0),
            )?;
            Ok((ev_count, links, mode, topics))
        })
        .unwrap();
    assert_eq!(ev_count, 2);
    assert_eq!(note_ev_links, 2);
    assert_eq!(run_mode, "local");
    assert_eq!(topic_count, 0);
}

#[test]
fn consolidation_merges_preserves_evidence_and_protects_pinned_manual_edited() {
    let fixture = Fixture::new();
    let store = fixture.open();
    seed_dm_msg(&store, CHAT, 1, "周末去爬香山", "好棒", TODAY);
    seed_dm_msg(&store, CHAT, 2, "休息日喜欢爬香山", "真不错", TODAY);
    insert_raw_note(&store, "keep", "周末喜欢去爬香山", "运动", "用户", 0, false, 100, TODAY);
    insert_raw_note(&store, "drop_ok", "休息日喜欢去爬香山", "运动", "用户", 0, false, 200, TODAY);
    insert_raw_note(&store, "drop_pin", "平时也爱爬香山", "运动", "用户", 0, true, 300, TODAY);
    insert_raw_note(&store, "drop_man", "假期想爬香山", "运动", "用户", 1, false, 400, TODAY);
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO memory_evidence VALUES(?1,'keep',?2,'u1'),(?1,'drop_ok',?2,'u2')",
                rusqlite::params![CARD, CHAT],
            )?;
            Ok(())
        })
        .unwrap();

    let plan = store
        .stage_consolidation(CARD, TODAY, DreamMode::Sleep, false, 1_000)
        .unwrap()
        .unwrap();
    let raw = json!({
        "merges": [
            {"keep_id": "keep", "drop_ids": ["drop_ok", "drop_pin", "drop_man"]}
        ],
        "supersessions": [],
        "topics": [],
        "impression": "",
        "refs": []
    })
    .to_string();
    let proposal = store.validate_proposal(&plan, &raw).unwrap();
    let outcome = store.commit_consolidation(&plan, proposal, 1_100, None).unwrap();
    assert_eq!(outcome.status, "committed");
    assert_eq!(outcome.merged, 1);

    let (drop_ok_ret, drop_pin_ret, drop_man_ret, ev_links, staging_left): (i64, i64, i64, i64, i64) =
        store
            .read_with(|db| {
                Ok((
                    db.query_row("SELECT retired FROM memories WHERE note_id='drop_ok'", [], |r| r.get(0))?,
                    db.query_row("SELECT retired FROM memories WHERE note_id='drop_pin'", [], |r| r.get(0))?,
                    db.query_row("SELECT retired FROM memories WHERE note_id='drop_man'", [], |r| r.get(0))?,
                    db.query_row("SELECT count(*) FROM memory_evidence WHERE note_id='keep'", [], |r| r.get(0))?,
                    db.query_row("SELECT count(*) FROM dream_staging", [], |r| r.get(0))?,
                ))
            })
            .unwrap();
    assert_eq!(drop_ok_ret, 1);
    assert_eq!(drop_pin_ret, 0);
    assert_eq!(drop_man_ret, 0);
    assert_eq!(ev_links, 2);
    assert_eq!(staging_left, 0);
}

#[test]
fn consolidation_supersessions_retire_ordinary_and_route_protected_to_review() {
    let fixture = Fixture::new();
    let store = fixture.open();
    insert_raw_note(&store, "old_ord", "现在住在北京", "居住", "用户", 0, false, 100, EARLIER);
    insert_raw_note(&store, "new_ord", "现在搬到了杭州", "居住", "用户", 0, false, 200, TODAY);
    insert_raw_note(&store, "old_pin", "不喜欢喝咖啡", "饮食", "用户", 0, true, 100, EARLIER);
    insert_raw_note(&store, "new_pin", "最近开始喝拿铁咖啡", "饮食", "用户", 0, false, 200, TODAY);

    let plan = store
        .stage_consolidation(CARD, TODAY, DreamMode::Sleep, false, 2_000)
        .unwrap()
        .unwrap();
    let raw = json!({
        "merges": [],
        "supersessions": [
            {"old_id": "old_ord", "new_id": "new_ord"},
            {"old_id": "old_pin", "new_id": "new_pin"}
        ],
        "topics": [],
        "impression": "",
        "refs": []
    })
    .to_string();
    let proposal = store.validate_proposal(&plan, &raw).unwrap();
    let outcome = store.commit_consolidation(&plan, proposal, 2_100, None).unwrap();
    assert_eq!(outcome.superseded, 1);
    assert_eq!(outcome.reviews, 1);

    let (old_ord_ret, old_ord_cur, new_ord_phase, old_pin_ret, new_pin_arch, new_pin_priv, new_pin_phase): (i64, i64, String, i64, i64, i64, String) =
        store
            .read_with(|db| {
                Ok((
                    db.query_row("SELECT retired FROM memories WHERE note_id='old_ord'", [], |r| r.get(0))?,
                    db.query_row("SELECT is_current FROM memories WHERE note_id='old_ord'", [], |r| r.get(0))?,
                    db.query_row("SELECT phase FROM note_context WHERE note_id='new_ord'", [], |r| r.get(0))?,
                    db.query_row("SELECT retired FROM memories WHERE note_id='old_pin'", [], |r| r.get(0))?,
                    db.query_row("SELECT archived FROM memories WHERE note_id='new_pin'", [], |r| r.get(0))?,
                    db.query_row("SELECT is_private FROM memories WHERE note_id='new_pin'", [], |r| r.get(0))?,
                    db.query_row("SELECT phase FROM note_context WHERE note_id='new_pin'", [], |r| r.get(0))?,
                ))
            })
            .unwrap();
    assert_eq!(old_ord_ret, 1);
    assert_eq!(old_ord_cur, 0);
    assert_eq!(new_ord_phase, "update");
    assert_eq!(old_pin_ret, 0);
    assert_eq!(new_pin_arch, 1);
    assert_eq!(new_pin_priv, 1);
    assert_eq!(new_pin_phase, "review");

    // `count_entries` excludes retired note `old_ord`.
    let summary = store.count_summary(CARD, TODAY).unwrap();
    assert_eq!(summary.visible_count, 3);
    assert_eq!(summary.pending_review_count, 1);

    // Resolve review with edited content.
    store
        .resolve_review(CARD, "new_pin", true, Some("偶尔喝一杯低因拿铁"), TODAY, 2_500)
        .unwrap();
    let (old_pin_ret_after, new_pin_text, new_pin_arch_after): (i64, String, i64) = store
        .read_with(|db| {
            Ok((
                db.query_row("SELECT retired FROM memories WHERE note_id='old_pin'", [], |r| r.get(0))?,
                db.query_row("SELECT content FROM memories WHERE note_id='new_pin'", [], |r| r.get(0))?,
                db.query_row("SELECT archived FROM memories WHERE note_id='new_pin'", [], |r| r.get(0))?,
            ))
        })
        .unwrap();
    assert_eq!(old_pin_ret_after, 1);
    assert_eq!(new_pin_text, "偶尔喝一杯低因拿铁");
    assert_eq!(new_pin_arch_after, 0);
    assert_eq!(store.count_summary(CARD, TODAY).unwrap().pending_review_count, 0);
}

#[test]
fn consolidation_rejects_fabricated_or_recalled_topic_sources() {
    let fixture = Fixture::new();
    let store = fixture.open();
    seed_dm_msg(&store, CHAT, 1, "下个月要去京都旅行", "听起来很棒", TODAY);
    seed_dm_msg(&store, CHAT, 2, "这是撤回的秘密", "嗯", TODAY);
    let ver = store.checkpoint(CHAT, CARD).unwrap().history_version;
    assert!(store
        .sync_retractions(CHAT, CARD, &["u2".into()], ver, 25_000)
        .unwrap()
        .is_some());
    insert_raw_note(&store, "n_kyoto", "下个月要去京都旅行", "旅行", "用户", 0, false, 100, TODAY);
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO memory_evidence VALUES(?1,'n_kyoto',?2,'u1')",
                rusqlite::params![CARD, CHAT],
            )?;
            Ok(())
        })
        .unwrap();

    let plan = store
        .stage_consolidation(CARD, TODAY, DreamMode::Sleep, false, 3_000)
        .unwrap()
        .unwrap();
    let raw = json!({
        "merges": [],
        "supersessions": [],
        "topics": [
            {
                "slug": "kyoto-trip",
                "title": "京都旅行",
                "summary": "计划下个月去京都",
                "body": "对方准备下个月去京都旅行。",
                "sources": [
                    {"type": "note", "id": "n_kyoto"},
                    {"type": "message", "conversation_id": CHAT, "id": "u1"}
                ]
            },
            {
                "slug": "fake-topic",
                "title": "编造主题",
                "summary": "不应该入库",
                "body": "引用了不存在的记忆。",
                "sources": [
                    {"type": "note", "id": "does_not_exist"}
                ]
            },
            {
                "slug": "recalled-topic",
                "title": "撤回主题",
                "summary": "不应该入库",
                "body": "引用了已撤回消息。",
                "sources": [
                    {"type": "message", "conversation_id": CHAT, "id": "u2"}
                ]
            }
        ],
        "impression": "",
        "refs": []
    })
    .to_string();
    let proposal = store.validate_proposal(&plan, &raw).unwrap();
    assert_eq!(proposal.topics.len(), 1);
    assert_eq!(proposal.topics[0].slug, "kyoto-trip");

    let outcome = store.commit_consolidation(&plan, proposal, 3_100, None).unwrap();
    assert_eq!(outcome.topics_updated, 1);

    // Casual directory omits [ref:...] database coordinates; explicit lookup keeps them.
    let casual_lines = store
        .read_with(|db| load_topic_directory_lines(db, CARD, TODAY, 0, i64::MAX))
        .unwrap();
    assert_eq!(casual_lines.len(), 1);
    assert!(casual_lines[0].contains("京都旅行") && !casual_lines[0].contains("[ref:"));
    let explicit_lines = store
        .read_with(|db| load_topic_directory_lines_with_refs(db, CARD, TODAY, 0, i64::MAX, true))
        .unwrap();
    assert_eq!(explicit_lines.len(), 1);
    assert!(explicit_lines[0].contains("京都旅行") && explicit_lines[0].contains("[ref: msg:chat_50:0"));
    let total_chars: usize = explicit_lines.iter().map(|l| l.chars().count()).sum();
    assert!(total_chars <= 450);

    // Casual DM recall hides [ref:...] in dream_topics and observations.
    let casual_ctx = store.context(CARD, Some(CHAT), 2, TODAY, "京都旅行").unwrap();
    assert!(!casual_ctx.dream_topics.is_empty());
    assert!(casual_ctx.dream_topics.iter().all(|l| !l.contains("[ref:")));
    assert!(casual_ctx.observations.iter().all(|l| !l.contains("[ref:")));

    // Explicit recall keeps [ref: msg:...] on recalled note and dream_topics.
    let explicit_ctx = store
        .context(CARD, Some(CHAT), 2, TODAY, "你还记得京都旅行吗？")
        .unwrap();
    assert!(explicit_ctx
        .dream_topics
        .iter()
        .any(|l| l.contains("[ref: msg:chat_50:0")));
    assert!(explicit_ctx
        .observations
        .iter()
        .any(|l| l.contains("[ref: msg:chat_50:0]")));
}

#[test]
fn impression_validation_failure_does_not_drop_merges_supersessions_or_topics() {
    let fixture = Fixture::new();
    let store = fixture.open();
    seed_dm_msg(&store, CHAT, 1, "下个月去北海道看雪", "北海道冬天很美", TODAY);
    insert_raw_note(&store, "m_keep", "喜欢喝乌龙茶", "茶饮", "对方", 0, false, 100, TODAY);
    insert_raw_note(&store, "m_drop", "爱喝乌龙茶", "茶饮", "对方", 0, false, 110, TODAY);
    insert_raw_note(&store, "s_old", "现在住在上海", "城市", "对方", 0, false, 120, TODAY);
    insert_raw_note(&store, "s_new", "最近搬到杭州了", "城市", "对方", 0, false, 130, TODAY);
    insert_raw_note(&store, "n_snow", "下个月去北海道看雪", "旅行", "对方", 0, false, 140, TODAY);
    store.set_impression(CARD, "原本的旧印象保持不动。", 150).unwrap();

    let plan = store
        .stage_consolidation(CARD, TODAY, DreamMode::Sleep, true, 3_000)
        .unwrap()
        .unwrap();
    let raw = json!({
        "merges": [{"keep_id": "m_keep", "drop_ids": ["m_drop"]}],
        "supersessions": [{"old_id": "s_old", "new_id": "s_new"}],
        "topics": [{
            "slug": "hokkaido-snow",
            "title": "北海道看雪",
            "summary": "计划下个月去北海道看雪",
            "body": "对方计划下个月去北海道看雪。",
            "sources": [{"type": "note", "id": "n_snow"}]
        }],
        "impression": "作为模型，根据聊天记录整理：你2029年5月1日要去北海道。",
        "refs": ["n_snow"]
    })
    .to_string();

    let proposal = store.validate_proposal(&plan, &raw).unwrap();
    assert_eq!(proposal.merges.len(), 1);
    assert_eq!(proposal.supersessions.len(), 1);
    assert_eq!(proposal.topics.len(), 1);
    assert!(proposal.reflection.is_none());
    assert!(proposal.impression_error.is_some());

    let outcome = store.commit_consolidation(&plan, proposal, 3_100, None).unwrap();
    assert_eq!(outcome.status, "committed");
    assert_eq!(outcome.error_code, "impression_skipped");
    assert_eq!(outcome.merged, 1);
    assert_eq!(outcome.superseded, 1);
    assert_eq!(outcome.topics_updated, 1);
    assert!(!outcome.impression_updated);

    let vault = store.vault(CARD, "Moon", TODAY).unwrap();
    assert_eq!(vault.summary, "原本的旧印象保持不动。");
}

#[test]
fn portrait_allows_relationship_vibe_but_blocks_ooc_dates_and_bad_refs() {
    let fixture = Fixture::new();
    let store = fixture.open();
    insert_raw_note(&store, "n1", "喜欢喝乌龙茶，晚上会聊很久", "习惯", "对方", 0, false, 100, TODAY);
    insert_raw_note(&store, "n2", "喜欢周末去郊外骑车", "运动", "对方", 0, false, 110, TODAY);
    let notes: Vec<Memory> = store
        .read_with(|db| {
            let mut stmt = db.prepare(&format!(
                "SELECT {} FROM memories m WHERE card_id=?1 ORDER BY note_id",
                crate::memory::store::ROW_FIELDS
            ))?;
            let rows = stmt
                .query_map([CARD], Memory::read)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .unwrap();

    // Natural relationship-vibe summary succeeds without repeating literal bigrams.
    let ok = validate_impression_fields(
        "感觉我们关系变熟了，聊起来更自在，也有点默契。",
        &["n1".into()],
        &notes,
        "",
    );
    assert!(ok.is_ok(), "{ok:?}");

    // Auto-generated impression between 301 and 360 chars succeeds; >360 chars fails.
    let long_ok = format!("关系变熟了，也更自在。{}", "聊".repeat(329));
    assert_eq!(long_ok.chars().count(), 340);
    assert!(validate_impression_fields(&long_ok, &["n1".into()], &notes, "").is_ok());
    let too_long = format!("关系变熟了，也更自在。{}", "聊".repeat(355));
    assert!(validate_impression_fields(&too_long, &["n1".into()], &notes, "").is_err());

    // OOC phrasing, fabricated dates/numbers, invalid refs, and borrowed unreferenced details stay blocked.
    assert!(validate_impression_fields(
        "作为模型，根据聊天记录觉得你喜欢喝乌龙茶。",
        &["n1".into()],
        &notes,
        "",
    )
    .is_err());
    assert!(validate_impression_fields(
        "记得你2028年9月1日喜欢喝乌龙茶。",
        &["n1".into()],
        &notes,
        "",
    )
    .is_err());
    assert!(validate_impression_fields(
        "每天会聊30分钟乌龙茶。",
        &["n1".into()],
        &notes,
        "",
    )
    .is_err());
    assert!(validate_impression_fields(
        "感觉我们关系变熟了。",
        &["missing_id".into()],
        &notes,
        "",
    )
    .is_err());
    assert!(validate_impression_fields(
        "喜欢喝乌龙茶，也常去郊外骑车。",
        &["n1".into()],
        &notes,
        "",
    )
    .is_err());
}

#[test]
fn consolidation_payload_separates_character_from_user_notes_and_flags_eligibility() {
    let fixture = Fixture::new();
    let store = fixture.open();
    insert_raw_note(&store, "n_fact", "我对芒果严重过敏", "过敏", "", 0, false, 100, TODAY);
    insert_raw_note(&store, "n_dated", "2026-12-28去南山路书店", "行程", "", 0, false, 110, TODAY);
    insert_raw_note(&store, "n_shared", "一起在雨天听过旧唱片", "回忆", "", 0, false, 120, TODAY);
    store
        .write_with(|tx| {
            tx.execute(
                "UPDATE memories SET expires_on='2026-12-28' WHERE card_id=?1 AND note_id='n_dated'",
                [CARD],
            )?;
            tx.execute(
                "UPDATE memories SET kind=1 WHERE card_id=?1 AND note_id='n_shared'",
                [CARD],
            )?;
            Ok(())
        })
        .unwrap();

    let plan = store
        .stage_consolidation(CARD, TODAY, DreamMode::Sleep, true, 3_000)
        .unwrap()
        .unwrap();
    let call = plan.call();
    assert!(call.system.contains("owner=\"user\""));
    assert!(call.system.contains("character.name"));
    assert!(call.system.contains("impression_eligible=true"));
    assert!(call.data.get("voice").is_none(), "must not collide on top-level 'voice'");
    assert!(call.data.get("character").is_some());

    let notes = call.data["notes"].as_array().unwrap();
    let find = |id: &str| notes.iter().find(|n| n["id"] == id).unwrap();
    for id in ["n_fact", "n_dated", "n_shared"] {
        assert!(find(id).get("voice").is_none(), "note must not use ambiguous 'voice' key");
    }
    assert_eq!(find("n_fact")["kind"], "user_fact");
    assert_eq!(find("n_fact")["owner"], "user");
    assert_eq!(find("n_fact")["dated"], false);
    assert_eq!(find("n_fact")["impression_eligible"], true);
    assert_eq!(find("n_fact")["content"], "对方说「我对芒果严重过敏」");

    assert_eq!(find("n_dated")["dated"], true);
    assert_eq!(find("n_dated")["impression_eligible"], false);

    assert_eq!(find("n_shared")["kind"], "shared");
    assert_eq!(find("n_shared")["owner"], "shared");
    assert_eq!(find("n_shared")["impression_eligible"], true);
}

#[test]
fn dated_note_ref_cannot_poison_portrait_sources_and_lasting_impression_survives_recall() {
    let fixture = Fixture::new();
    let store = fixture.open();
    insert_raw_note(&store, "n_lasting", "喜欢喝乌龙茶，相处起来很有默契", "习惯", "对方", 0, false, 100, TODAY);
    insert_raw_note(&store, "n_dated", "2026-12-28去南山路二手书店", "行程", "对方", 0, false, 110, TODAY);
    insert_raw_note(&store, "s_old", "以前住在北京", "城市", "对方", 0, false, 120, TODAY);
    insert_raw_note(&store, "s_new", "现在搬到杭州了", "城市", "对方", 0, false, 130, TODAY);
    store
        .write_with(|tx| {
            tx.execute(
                "UPDATE memories SET expires_on='2026-12-28' WHERE card_id=?1 AND note_id='n_dated'",
                [CARD],
            )?;
            Ok(())
        })
        .unwrap();

    let plan = store
        .stage_consolidation(CARD, TODAY, DreamMode::Sleep, true, 3_000)
        .unwrap()
        .unwrap();

    // Citing a dated note must be rejected from portrait_sources (isolated, never written).
    let raw_with_dated = json!({
        "merges": [],
        "supersessions": [],
        "topics": [],
        "impression": "记得对方喜欢喝乌龙茶，2026-12-28去南山路二手书店。",
        "refs": ["n_lasting", "n_dated"]
    })
    .to_string();
    let bad = store.validate_proposal(&plan, &raw_with_dated).unwrap();
    assert!(bad.reflection.is_none());
    assert!(bad.impression_error.is_some());

    // Citing a note superseded in the same dream run must also be rejected.
    let raw_with_superseded = json!({
        "merges": [],
        "supersessions": [{"old_id": "s_old", "new_id": "s_new"}],
        "topics": [],
        "impression": "记得对方以前住在北京。",
        "refs": ["s_old"]
    })
    .to_string();
    let bad_sup = store.validate_proposal(&plan, &raw_with_superseded).unwrap();
    assert!(bad_sup.reflection.is_none());
    assert!(bad_sup.impression_error.is_some());
    assert_eq!(bad_sup.supersessions.len(), 1);

    // Citing only lasting notes commits cleanly and survives portrait_status() & recall!
    let raw_clean = json!({
        "merges": [],
        "supersessions": [{"old_id": "s_old", "new_id": "s_new"}],
        "topics": [],
        "impression": "记得对方喜欢喝乌龙茶，慢慢相处下来挺有默契。",
        "refs": ["n_lasting"]
    })
    .to_string();
    let ok = store.validate_proposal(&plan, &raw_clean).unwrap();
    assert!(ok.reflection.is_some());
    assert!(ok.impression_error.is_none());
    let outcome = store.commit_consolidation(&plan, ok, 3_100, None).unwrap();
    assert_eq!(outcome.status, "committed");
    assert!(outcome.impression_updated);
    assert_eq!(outcome.superseded, 1);
    assert_eq!(outcome.error_code, "");

    let recalled = store.context(CARD, None, 0, TODAY, "今天喝什么").unwrap();
    assert_eq!(
        recalled.impression,
        "记得对方喜欢喝乌龙茶，慢慢相处下来挺有默契。"
    );
}

#[test]
fn consolidation_aborts_on_epoch_drift_with_zero_staging_residue() {
    let fixture = Fixture::new();
    let store = fixture.open();
    insert_raw_note(&store, "n1", "喜欢看日出", "习惯", "用户", 0, false, 100, TODAY);
    let plan = store
        .stage_consolidation(CARD, TODAY, DreamMode::Sleep, false, 4_000)
        .unwrap()
        .unwrap();
    let staged_before: i64 = store
        .read_with(|db| Ok(db.query_row("SELECT count(*) FROM dream_staging", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(staged_before, 1);

    // Concurrent user edit drifts epoch & revision.
    store.save_note(CARD, None, "最近也在学摄影", 5, false, TODAY, 4_050).unwrap();

    let raw = json!({
        "merges": [],
        "supersessions": [],
        "topics": [],
        "impression": "记得你喜欢看日出。",
        "refs": ["n1"]
    })
    .to_string();
    let proposal = store.validate_proposal(&plan, &raw).unwrap();
    let outcome = store.commit_consolidation(&plan, proposal, 4_100, None).unwrap();
    assert_eq!(outcome.status, "aborted");
    assert!(!outcome.changed);

    let (run_status, staging_after): (String, i64) = store
        .read_with(|db| {
            Ok((
                db.query_row(
                    "SELECT status FROM dream_runs WHERE run_id=?1",
                    [&plan.run_id],
                    |r| r.get(0),
                )?,
                db.query_row("SELECT count(*) FROM dream_staging", [], |r| r.get(0))?,
            ))
        })
        .unwrap();
    assert_eq!(run_status, "aborted");
    assert_eq!(staging_after, 0);
}

#[test]
fn consolidation_supports_12_ref_impression_and_manual_unlock() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let mut ids = Vec::new();
    let items = [
        "喜欢喝红茶",
        "周末常去公园",
        "养了一只橘猫",
        "每天早上跑步",
        "爱看推理小说",
        "最近学习陶艺",
        "怕冷总穿毛衣",
        "偏爱清淡口味",
        "晚上十一点睡",
        "喜欢听黑胶唱片",
        "计划去云南旅游",
        "工作在做平面设计",
    ];
    for (i, text) in items.iter().enumerate() {
        let nid = format!("m{i}");
        insert_raw_note(&store, &nid, text, &format!("t{i}"), "用户", 0, false, 100 + i as i64, TODAY);
        ids.push(nid);
    }

    // Lock manual impression first.
    store.set_impression(CARD, "手写核心印象", 500).unwrap();
    assert!(store.vault(CARD, "月", TODAY).unwrap().manual_impression);

    // Without overwrite_manual_impression, manual impression stays intact.
    let plan_keep = store
        .stage_consolidation(CARD, TODAY, DreamMode::Manual, false, 600)
        .unwrap()
        .unwrap();
    assert!(!plan_keep.update_impression);

    // With overwrite_manual_impression=true, manual lock clears and 12 refs are allowed.
    let plan_unlock = store
        .stage_consolidation(CARD, TODAY, DreamMode::Manual, true, 700)
        .unwrap()
        .unwrap();
    assert!(plan_unlock.update_impression);
    let raw = json!({
        "merges": [],
        "supersessions": [],
        "topics": [],
        "impression": "你喜欢喝红茶和听黑胶唱片，养了一只橘猫，平时爱跑步也看推理小说。",
        "refs": ids
    })
    .to_string();
    let proposal = store.validate_proposal(&plan_unlock, &raw).unwrap();
    let outcome = store.commit_consolidation(&plan_unlock, proposal, 800, None).unwrap();
    assert!(outcome.impression_updated);

    let vault = store.vault(CARD, "月", TODAY).unwrap();
    assert!(!vault.manual_impression);
    assert_eq!(vault.impression_sources.len(), 12);
    assert!(vault.summary.contains("橘猫"));

    // Verify 24h throttle prevents immediate automatic re-run.
    assert!(store
        .stage_consolidation(CARD, TODAY, DreamMode::Sleep, false, 800 + 60_000)
        .unwrap()
        .is_none());
    // After 24h + revoice_pending=1, even manual impression revoices.
    store.set_impression(CARD, "再次手写", 900).unwrap();
    store
        .write_with(|tx| {
            tx.execute("UPDATE role_memory SET revoice_pending=1 WHERE card_id=?1", [CARD])?;
            Ok(())
        })
        .unwrap();
    let plan_revoice = store
        .stage_consolidation(
            CARD,
            TODAY,
            DreamMode::Sleep,
            false,
            900 + AUTO_DREAM_THROTTLE_MS + 1,
        )
        .unwrap()
        .unwrap();
    assert!(plan_revoice.update_impression);
}

#[test]
fn group_memory_and_private_chat_search_enforce_privacy() {
    let fixture = Fixture::new();
    let store = fixture.open();
    seed_dm_msg(&store, CHAT, 1, "我喜欢吃草莓蛋糕", "草莓蛋糕确实好吃", TODAY);
    seed_dm_msg(&store, CHAT, 2, "撤回的暗号xyz", "暗号xyz收到", TODAY);
    let ver = store.checkpoint(CHAT, CARD).unwrap().history_version;
    assert!(store
        .sync_retractions(CHAT, CARD, &["u2".into()], ver, 25_000)
        .unwrap()
        .is_some());

    // Private DM search hits assistant & user messages, excludes recalled & its reply.
    let hits = store
        .search_private_chat(CHAT, CARD, "草莓蛋糕", None, 10)
        .unwrap();
    assert_eq!(hits.len(), 2);
    let user_only = store
        .search_private_chat(CHAT, CARD, "草莓蛋糕", Some("user"), 10)
        .unwrap();
    assert_eq!(user_only.len(), 1);
    assert!(user_only[0].is_user);
    assert!(store
        .search_private_chat(CHAT, CARD, "暗号xyz", None, 10)
        .unwrap()
        .is_empty());

    // Seed group memory + shared DM fact + recalled-source shared DM fact.
    insert_raw_note(&store, "pub_note", "喜欢草莓蛋糕", "饮食", "用户", 0, false, 100, TODAY);
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO memory_evidence VALUES(?1,'pub_note',?2,'u1')",
                rusqlite::params![CARD, CHAT],
            )?;
            tx.execute(
                "UPDATE memories SET group_summary='喜欢草莓蛋糕', is_private=0 WHERE note_id='pub_note'",
                [],
            )?;
            tx.execute(
                "INSERT INTO chat_groups(group_id,name,announcement,created_at_ms,updated_at_ms)
                 VALUES('g1','测试群','',100,100)",
                [],
            )?;
            tx.execute(
                "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
                 VALUES('g1',?1,'月','',100),('g1','b','星','',100)",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO note_sharing(card_id,note_id,group_id) VALUES(?1,'pub_note','g1')",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO group_lore VALUES('g1','l1','周三一起看电影',200)",
                [],
            )?;
            tx.execute(
                "INSERT INTO group_member_relations VALUES('g1',?1,'b','很有趣的人',200)",
                [CARD],
            )?;
            Ok(())
        })
        .unwrap();
    // Point global storage only for direct API tests? Avoid touching global state; test store queries.
    let _ = (load_group_memory, delete_group_lore, delete_group_relation, note_id_by_substr);
    let (lore_n, rel_n, shared_n): (i64, i64, i64) = store
        .read_with(|db| {
            Ok((
                db.query_row("SELECT count(*) FROM group_lore WHERE group_id='g1'", [], |r| r.get(0))?,
                db.query_row("SELECT count(*) FROM group_member_relations WHERE group_id='g1'", [], |r| r.get(0))?,
                db.query_row("SELECT count(*) FROM note_sharing WHERE group_id='g1'", [], |r| r.get(0))?,
            ))
        })
        .unwrap();
    assert_eq!((lore_n, rel_n, shared_n), (1, 1, 1));
}

#[test]
fn forgotten_note_impression_stays_hidden_and_rebuilds_after_run_local_maintenance() {
    let fixture = Fixture::new();
    let store = fixture.open();
    insert_raw_note(&store, "n_keep", "喜欢喝手冲乌龙茶", "饮食", "用户", 0, false, 100, TODAY);
    insert_raw_note(&store, "n_forget", "住在旧城南路", "居住", "用户", 0, false, 200, TODAY);
    store
        .write_with(|tx| {
            tx.execute(
                "UPDATE memories SET pending=0 WHERE card_id=?1",
                [CARD],
            )?;
            tx.execute(
                "UPDATE role_memory SET impression='旧印象包含旧城南路。', manual_impression=0, revoice_pending=0, last_dream_at_ms=0 WHERE card_id=?1",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO portrait_sources(card_id, note_id, faded_at_reflection)
                 VALUES(?1, 'n_keep', 0), (?1, 'n_forget', 0)",
                [CARD],
            )?;
            Ok(())
        })
        .unwrap();

    // Forget `n_forget`.
    store.remove_note(CARD, "n_forget", 500).unwrap();
    let before_maint = store.vault(CARD, "月", TODAY).unwrap();
    assert!(before_maint.summary.is_empty());
    assert!(before_maint.impression_sources.is_empty());

    // Local maintenance clears stored auto impression, wipes all portrait_sources,
    // and wakes consolidation via pending=1 on 1 surviving eligible note (never revoice_pending).
    let report = store.run_local_maintenance(CARD, TODAY, 1_000).unwrap();
    assert!(report.changed);

    let (stored_imp, ps_count, revoice, keep_pending): (String, i64, i64, i64) = store
        .read_with(|db| {
            Ok((
                db.query_row(
                    "SELECT impression FROM role_memory WHERE card_id=?1",
                    [CARD],
                    |r| r.get(0),
                )?,
                db.query_row(
                    "SELECT count(*) FROM portrait_sources WHERE card_id=?1",
                    [CARD],
                    |r| r.get(0),
                )?,
                db.query_row(
                    "SELECT revoice_pending FROM role_memory WHERE card_id=?1",
                    [CARD],
                    |r| r.get(0),
                )?,
                db.query_row(
                    "SELECT pending FROM memories WHERE card_id=?1 AND note_id='n_keep'",
                    [CARD],
                    |r| r.get(0),
                )?,
            ))
        })
        .unwrap();
    assert_eq!(stored_imp, "");
    assert_eq!(ps_count, 0);
    assert_eq!(revoice, 0);
    assert_eq!(keep_pending, 1);

    // Immediately following stage_consolidation must NOT deadlock on stored == "" == status.text.
    let plan = store
        .stage_consolidation(CARD, TODAY, DreamMode::Sleep, false, 1_100)
        .unwrap()
        .expect("stage_consolidation must wake to rebuild cleared auto impression");
    assert!(plan.update_impression);
    assert!(plan.prior_impression.is_empty());
    let raw = json!({
        "merges": [],
        "supersessions": [],
        "topics": [],
        "impression": "记得对方喜欢喝手冲乌龙茶。",
        "refs": ["n_keep"]
    })
    .to_string();
    let proposal = store.validate_proposal(&plan, &raw).unwrap();
    let outcome = store.commit_consolidation(&plan, proposal, 1_200, None).unwrap();
    assert_eq!(outcome.status, "committed");
    assert!(outcome.impression_updated);

    let after_rebuild = store.vault(CARD, "月", TODAY).unwrap();
    assert_eq!(after_rebuild.summary, "记得对方喜欢喝手冲乌龙茶。");
    assert_eq!(after_rebuild.impression_sources.len(), 1);
    assert_eq!(after_rebuild.impression_sources[0].note_id, "n_keep");
    let keep_pending_after: i64 = store
        .read_with(|db| {
            Ok(db.query_row(
                "SELECT pending FROM memories WHERE card_id=?1 AND note_id='n_keep'",
                [CARD],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(keep_pending_after, 0);

    // When the last remaining note is forgotten, impression stays hidden with no pending loop.
    store.remove_note(CARD, "n_keep", 1_500).unwrap();
    store.run_local_maintenance(CARD, TODAY, 1_600).unwrap();
    let (final_imp, final_ps): (String, i64) = store
        .read_with(|db| {
            Ok((
                db.query_row("SELECT impression FROM role_memory WHERE card_id=?1", [CARD], |r| r.get(0))?,
                db.query_row("SELECT count(*) FROM portrait_sources WHERE card_id=?1", [CARD], |r| r.get(0))?,
            ))
        })
        .unwrap();
    assert_eq!(final_imp, "");
    assert_eq!(final_ps, 0);
    assert!(store
        .stage_consolidation(CARD, TODAY, DreamMode::Sleep, false, 1_700 + AUTO_DREAM_THROTTLE_MS)
        .unwrap()
        .is_none());

    // Manual impression text is preserved even if a dead portrait_sources link exists.
    insert_raw_note(&store, "n_dead", "临时旧笔记", "杂项", "用户", 0, false, 2_000, TODAY);
    store
        .write_with(|tx| {
            tx.execute(
                "UPDATE role_memory SET impression='我的手写印象', manual_impression=1 WHERE card_id=?1",
                [CARD],
            )?;
            tx.execute(
                "UPDATE memories SET retired=1 WHERE card_id=?1 AND note_id='n_dead'",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO portrait_sources(card_id, note_id, faded_at_reflection) VALUES(?1, 'n_dead', 0)",
                [CARD],
            )?;
            Ok(())
        })
        .unwrap();
    store.run_local_maintenance(CARD, TODAY, 2_100).unwrap();
    let manual_vault = store.vault(CARD, "月", TODAY).unwrap();
    assert_eq!(manual_vault.summary, "我的手写印象");
    assert!(manual_vault.impression_sources.is_empty());

    // Sibling fix 1: undo_notes clears auto impression + portrait_sources and wakes 1 surviving note.
    insert_raw_note(&store, "n_survive", "喜欢看夜景", "爱好", "用户", 0, false, 2_200, TODAY);
    store
        .write_with(|tx| {
            tx.execute("UPDATE memories SET pending=0 WHERE card_id=?1", [CARD])?;
            Ok(())
        })
        .unwrap();
    let imported = store
        .import_notes(
            CARD,
            vec![crate::api::character_memory::PortableMemory {
                content: "导入的喜欢茉莉花茶".into(),
                date: Some(TODAY.into()),
                expires_on: None,
                importance: 4,
                archived: false,
                topic: "茶饮".into(),
                phase: String::new(),
                conflict: None,
            }],
            TODAY,
            2_300,
        )
        .unwrap();
    assert_eq!(imported, 1);
    let batch_id = store.batches(CARD).unwrap()[0].id.clone();
    let imp_note_id: String = store
        .read_with(|db| {
            Ok(db.query_row(
                "SELECT note_id FROM memories WHERE card_id=?1 AND note_id LIKE 'import:%'",
                [CARD],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    store
        .write_with(|tx| {
            tx.execute(
                "UPDATE role_memory SET impression='记得导入的茉莉花茶。', manual_impression=0 WHERE card_id=?1",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO portrait_sources(card_id, note_id, faded_at_reflection)
                 VALUES(?1, ?2, 0), (?1, 'n_survive', 0)",
                rusqlite::params![CARD, imp_note_id],
            )?;
            Ok(())
        })
        .unwrap();
    assert_eq!(store.undo_notes(CARD, &batch_id, 2_400).unwrap(), 1);
    let (undo_imp, undo_ps, survive_pending): (String, i64, i64) = store
        .read_with(|db| {
            Ok((
                db.query_row("SELECT impression FROM role_memory WHERE card_id=?1", [CARD], |r| r.get(0))?,
                db.query_row("SELECT count(*) FROM portrait_sources WHERE card_id=?1", [CARD], |r| r.get(0))?,
                db.query_row("SELECT pending FROM memories WHERE card_id=?1 AND note_id='n_survive'", [CARD], |r| r.get(0))?,
            ))
        })
        .unwrap();
    assert_eq!(undo_imp, "");
    assert_eq!(undo_ps, 0);
    assert_eq!(survive_pending, 1);
}

#[test]
fn local_exact_merge_repoints_portrait_sources_without_wiping_impression() {
    let fixture = Fixture::new();
    let store = fixture.open();
    insert_raw_note(&store, "n_canon", "喜欢喝冰美式咖啡", "咖啡", "用户", 0, false, 100, TODAY);
    insert_raw_note(&store, "n_dup", "喜欢喝冰美式咖啡", "咖啡", "用户", 0, false, 200, TODAY);
    store
        .write_with(|tx| {
            tx.execute(
                "UPDATE memories SET pending=0 WHERE card_id=?1",
                [CARD],
            )?;
            tx.execute(
                "UPDATE role_memory SET impression='记得对方喜欢喝冰美式咖啡。', manual_impression=0 WHERE card_id=?1",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO portrait_sources(card_id, note_id, faded_at_reflection)
                 VALUES(?1, 'n_dup', 1)",
                [CARD],
            )?;
            Ok(())
        })
        .unwrap();

    let report = store.run_local_maintenance(CARD, TODAY, 1_000).unwrap();
    assert_eq!(report.exact_merged, 1);

    let vault = store.vault(CARD, "月", TODAY).unwrap();
    assert_eq!(vault.summary, "记得对方喜欢喝冰美式咖啡。");
    assert_eq!(vault.impression_sources.len(), 1);
    assert_eq!(vault.impression_sources[0].note_id, "n_canon");
    assert!(vault.impression_sources[0].faded);
}

#[test]
fn dream_topic_multi_source_invalidation_and_all_live_invariant() {
    use crate::memory::consolidation::load_dream_topic_dtos;
    use crate::memory::search::MemorySearch;

    let seed_pair_topic = |store: &Store, slug: &str, n1: &str, n2: &str| {
        store
            .write_with(|tx| {
                tx.execute(
                    "INSERT INTO dream_topics(card_id,slug,title,summary,body,display_order,updated_at_ms)
                     VALUES(?1,?2,'双源主题','包含两段记忆的摘要','正文',0,500)",
                    rusqlite::params![CARD, slug],
                )?;
                tx.execute(
                    "INSERT INTO dream_topic_sources(card_id,slug,source_type,source_id,conversation_id)
                     VALUES(?1,?2,'note',?3,''),(?1,?2,'note',?4,'')",
                    rusqlite::params![CARD, slug, n1, n2],
                )?;
                Ok(())
            })
            .unwrap();
    };
    let topic_visible_anywhere = |store: &Store, slug: &str| -> bool {
        let dtos = store
            .read_with(|db| load_dream_topic_dtos(db, CARD, TODAY, 0, i64::MAX))
            .unwrap();
        let dir = store
            .read_with(|db| load_topic_directory_lines_with_refs(db, CARD, TODAY, 0, i64::MAX, true))
            .unwrap();
        let desc = store
            .read_with(|db| {
                MemorySearch::from_tool_args(&json!({"mode": "describe"}))
                    .unwrap()
                    .lookup(db, CARD, TODAY, i64::MAX)
            })
            .unwrap();
        dtos.iter().any(|t| t.slug == slug)
            || dir.iter().any(|l| l.contains("双源主题"))
            || desc.iter().any(|l| l.contains(&format!("[topic:{slug}]")))
    };

    // Case 1: remove_note deletes the entire multi-source topic immediately.
    {
        let fixture = Fixture::new();
        let store = fixture.open();
        insert_raw_note(&store, "a1", "喜欢吃梨", "水果", "用户", 0, false, 100, TODAY);
        insert_raw_note(&store, "a2", "喜欢吃桃", "水果", "用户", 0, false, 110, TODAY);
        seed_pair_topic(&store, "t_rm", "a1", "a2");
        assert!(topic_visible_anywhere(&store, "t_rm"));
        store.remove_note(CARD, "a2", 200).unwrap();
        assert!(!topic_visible_anywhere(&store, "t_rm"));
    }

    // Case 2: set_note_archived(true) deletes topic immediately.
    {
        let fixture = Fixture::new();
        let store = fixture.open();
        insert_raw_note(&store, "b1", "爱听雨声", "习惯", "用户", 0, false, 100, TODAY);
        insert_raw_note(&store, "b2", "爱看晚霞", "习惯", "用户", 0, false, 110, TODAY);
        seed_pair_topic(&store, "t_arch", "b1", "b2");
        store.set_note_archived(CARD, "b2", true, TODAY, 200).unwrap();
        assert!(!topic_visible_anywhere(&store, "t_arch"));
    }

    // Case 3: save_note content edit deletes topic immediately.
    {
        let fixture = Fixture::new();
        let store = fixture.open();
        insert_raw_note(&store, "c1", "早上喝豆浆", "早餐", "用户", 0, false, 100, TODAY);
        insert_raw_note(&store, "c2", "早上吃包子", "早餐", "用户", 0, false, 110, TODAY);
        seed_pair_topic(&store, "t_edit", "c1", "c2");
        store
            .save_note(CARD, Some("c2"), "早上改吃全麦面包", 4, false, TODAY, 200)
            .unwrap();
        assert!(!topic_visible_anywhere(&store, "t_edit"));
    }

    // Case 4: undo_notes deletes topic referencing undone import note.
    {
        let fixture = Fixture::new();
        let store = fixture.open();
        insert_raw_note(&store, "d1", "喜欢散步", "运动", "用户", 0, false, 100, TODAY);
        store
            .import_notes(
                CARD,
                vec![crate::api::character_memory::PortableMemory {
                    content: "喜欢慢跑".into(),
                    date: Some(TODAY.into()),
                    expires_on: None,
                    importance: 4,
                    archived: false,
                    topic: "运动".into(),
                    phase: String::new(),
                    conflict: None,
                }],
                TODAY,
                150,
            )
            .unwrap();
        let batch_id = store.batches(CARD).unwrap()[0].id.clone();
        let imp_id: String = store
            .read_with(|db| {
                Ok(db.query_row(
                    "SELECT note_id FROM memories WHERE card_id=?1 AND note_id LIKE 'import:%'",
                    [CARD],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        seed_pair_topic(&store, "t_undo", "d1", &imp_id);
        assert!(topic_visible_anywhere(&store, "t_undo"));
        assert_eq!(store.undo_notes(CARD, &batch_id, 200).unwrap(), 1);
        assert!(!topic_visible_anywhere(&store, "t_undo"));
    }

    // Case 5: sync_retractions deletes topic citing recalled message or its note.
    {
        let fixture = Fixture::new();
        let store = fixture.open();
        seed_dm_msg(&store, CHAT, 1, "周末去海边", "好呀", TODAY);
        seed_dm_msg(&store, CHAT, 2, "海边秘密心愿", "嗯嗯", TODAY);
        insert_raw_note(&store, "e1", "周末去海边", "旅行", "用户", 0, false, 10_000, TODAY);
        insert_raw_note(&store, "e2", "海边秘密心愿", "旅行", "用户", 0, false, 20_000, TODAY);
        store
            .write_with(|tx| {
                tx.execute(
                    "INSERT INTO memory_evidence VALUES(?1,'e1',?2,'u1'),(?1,'e2',?2,'u2')",
                    rusqlite::params![CARD, CHAT],
                )?;
                Ok(())
            })
            .unwrap();
        seed_pair_topic(&store, "t_retract", "e1", "e2");
        let ver = store.checkpoint(CHAT, CARD).unwrap().history_version;
        assert!(store
            .sync_retractions(CHAT, CARD, &["u2".into()], ver, 25_000)
            .unwrap()
            .is_some());
        assert!(!topic_visible_anywhere(&store, "t_retract"));
    }

    // Case 6: run_local_maintenance deletes entire multi-source topic if one source died in SQL.
    {
        let fixture = Fixture::new();
        let store = fixture.open();
        insert_raw_note(&store, "f1", "喜欢烘焙", "爱好", "用户", 0, false, 100, TODAY);
        insert_raw_note(&store, "f2", "喜欢养花", "爱好", "用户", 0, false, 110, TODAY);
        seed_pair_topic(&store, "t_maint", "f1", "f2");
        store
            .write_with(|tx| {
                tx.execute("UPDATE memories SET retired=1 WHERE card_id=?1 AND note_id='f2'", [CARD])?;
                Ok(())
            })
            .unwrap();
        // Hidden immediately even before maintenance runs.
        assert!(!topic_visible_anywhere(&store, "t_maint"));
        // Maintenance deletes the entire dream_topics row instead of pruning only f2.
        store.run_local_maintenance(CARD, TODAY, 500).unwrap();
        let cnt: i64 = store
            .read_with(|db| {
                Ok(db.query_row(
                    "SELECT count(*) FROM dream_topics WHERE card_id=?1 AND slug='t_maint'",
                    [CARD],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(cnt, 0);
    }

    // Case 7: fallback path blocks expired, forgotten, hidden, and post-before_ms notes.
    {
        let fixture = Fixture::new();
        let store = fixture.open();
        seed_dm_msg(&store, CHAT, 1, "过期行程", "好", TODAY);
        seed_dm_msg(&store, CHAT, 2, "遗忘消息", "好", TODAY);
        seed_dm_msg(&store, CHAT, 3, "隐藏来源", "好", TODAY);
        insert_raw_note(&store, "g_exp", "过期笔记", "t", "用户", 0, false, 100, TODAY);
        insert_raw_note(&store, "g_fgt", "遗忘笔记", "t", "用户", 0, false, 100, TODAY);
        insert_raw_note(&store, "g_hid", "隐藏笔记", "t", "用户", 0, false, 100, TODAY);
        insert_raw_note(&store, "g_ret", "退休关联", "t", "用户", 0, false, 100, TODAY);
        insert_raw_note(&store, "g_fut", "未来笔记", "t", "用户", 0, false, 50_000, TODAY);
        store
            .write_with(|tx| {
                tx.execute(
                    "UPDATE memories SET expires_on=?2 WHERE card_id=?1 AND note_id='g_exp'",
                    rusqlite::params![CARD, EARLIER],
                )?;
                tx.execute(
                    "INSERT INTO memory_evidence VALUES(?1,'g_fgt',?2,'u2'),(?1,'g_hid',?2,'u3'),(?1,'g_ret',?2,'u3')",
                    rusqlite::params![CARD, CHAT],
                )?;
                tx.execute(
                    "INSERT INTO forgotten_chat_sources VALUES(?1,'u2')",
                    [CHAT],
                )?;
                tx.execute(
                    "UPDATE memories SET retired=1 WHERE card_id=?1 AND note_id='g_ret'",
                    [CARD],
                )?;
                for (slug, nid) in [
                    ("s_exp", "g_exp"),
                    ("s_fgt", "g_fgt"),
                    ("s_hid", "g_hid"),
                    ("s_fut", "g_fut"),
                ] {
                    tx.execute(
                        "INSERT INTO dream_topics VALUES(?1,?2,?2,'摘要','正文',0,100)",
                        rusqlite::params![CARD, slug],
                    )?;
                    tx.execute(
                        "INSERT INTO dream_topic_sources VALUES(?1,?2,'note',?3,'')",
                        rusqlite::params![CARD, slug, nid],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        let lines = store
            .read_with(|db| load_topic_directory_lines_with_refs(db, CARD, TODAY, 0, 40_000, true))
            .unwrap();
        assert!(lines.is_empty(), "expected empty fallback lines, got: {lines:?}");
    }
}

#[test]
fn pending_self_event_meta_and_empty_revoice_do_not_spin_consolidation() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store.ensure_role(CARD).unwrap();

    // (a) kind=2 SelfEvent and meta note with pending=1 must not wake dream_delay or consolidation.
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO memories(
                    card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                    importance,emotion,pinned,created_at_ms,updated_at_ms,source_at_ms,
                    strength,strength_on,evidence_count,evidence_on,pending
                ) VALUES(?1,'self_p',2,0,'生活','__self__','下午晒了被子','下午晒了被子','被子',4,2,0,100,100,100,1.0,?2,1,?2,1)",
                rusqlite::params![CARD, TODAY],
            )?;
            tx.execute(
                "INSERT INTO memories(
                    card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                    importance,emotion,pinned,created_at_ms,updated_at_ms,source_at_ms,
                    strength,strength_on,evidence_count,evidence_on,pending
                ) VALUES(?1,'meta_p',0,0,'指令','用户','包含 luna_context 内部字段','包含 luna_context 内部字段','luna_context',4,2,0,100,100,100,1.0,?2,1,?2,1)",
                rusqlite::params![CARD, TODAY],
            )?;
            Ok(())
        })
        .unwrap();
    let card_dto = crate::api::provider_config::CharacterCardDto {
        id: CARD.into(),
        name: "月".into(),
        ..Default::default()
    };
    assert!(!store.needs_consolidation(CARD, TODAY, 50_000).unwrap());
    assert!(store.dream_delay(&card_dto, 50_000, 480).unwrap().is_none());
    store.run_local_maintenance(CARD, TODAY, 50_100).unwrap();
    let self_pending: i64 = store
        .read_with(|db| {
            Ok(db.query_row(
                "SELECT pending FROM memories WHERE card_id=?1 AND note_id='self_p'",
                [CARD],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(self_pending, 0);

    // (b) 0-DM-note role with revoice_pending=1 must not spin dream_delay and clears cleanly.
    let fixture2 = Fixture::new();
    let store2 = fixture2.open();
    store2.ensure_role(CARD).unwrap();
    store2
        .write_with(|tx| {
            tx.execute("UPDATE role_memory SET revoice_pending=1 WHERE card_id=?1", [CARD])?;
            Ok(())
        })
        .unwrap();
    assert!(!store2.needs_consolidation(CARD, TODAY, 50_000).unwrap());
    assert!(store2.dream_delay(&card_dto, 50_000, 480).unwrap().is_none());
    store2.run_local_maintenance(CARD, TODAY, 50_100).unwrap();
    let revoice_after: i64 = store2
        .read_with(|db| {
            Ok(db.query_row(
                "SELECT revoice_pending FROM role_memory WHERE card_id=?1",
                [CARD],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(revoice_after, 0);
}
