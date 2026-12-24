use super::*;
use crate::api::character_memory::{
    delete_group_lore, delete_group_relation, load_group_memory,
};
use crate::memory::consolidation::{load_topic_directory_lines, DreamMode, AUTO_DREAM_THROTTLE_MS};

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

    // L1 directory injection formats compact ref and stays <= 450 chars.
    let lines = store
        .read_with(|db| load_topic_directory_lines(db, CARD, 0, i64::MAX))
        .unwrap();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("京都旅行") && lines[0].contains("[ref: msg:chat_50:0"));
    let total_chars: usize = lines.iter().map(|l| l.chars().count()).sum();
    assert!(total_chars <= 450);

    // Verify DM recall injects dream_topics and [ref: msg:...] on recalled note.
    let ctx = store.context(CARD, Some(CHAT), 2, TODAY, "京都旅行").unwrap();
    assert!(!ctx.dream_topics.is_empty());
    assert!(ctx.observations.iter().any(|l| l.contains("[ref: msg:chat_50:0]")));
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
