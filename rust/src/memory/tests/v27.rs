use super::*;
use crate::memory::input::{signal, Signal};
use crate::memory::search::MemorySearch;
use crate::memory::terms::{index_raw_message, terms};
use crate::memory::SCHEMA_VERSION;
use serde_json::json;

#[test]
fn contrastive_corrections_are_not_dropped_as_tentative() {
    for fact in [
        "我不是喜欢焙茶而是更喜欢乌龙",
        "我不是程序员才是产品经理",
        "I am not a designer but an engineer.",
        "我不是讨厌下雨，而是不喜欢湿鞋",
    ] {
        assert_eq!(signal(fact), Some(Signal::Fact), "should keep: {fact}");
    }
    // True hedges and jokes must remain filtered.
    for hedge in ["也许我以后会喜欢日出", "开玩笑的，逗你玩的", "假设我明天搬家"]
    {
        assert_eq!(signal(hedge), None, "should drop: {hedge}");
    }
    // Single-char high-signal CJK nouns stay searchable in raw index while generic/sticker terms contracts stay unchanged.
    assert!(index_raw_message("我养了一只橘猫").contains("猫"));
    assert!(crate::memory::terms::raw_query_expression("猫").contains("\"猫\""));
    assert!(terms("吃饭").is_empty());
    assert!(index_raw_message("周末在窗边喝茶看书").contains("茶"));
}

#[test]
fn chat_raw_fts_indexes_assistant_and_questions_and_clears_on_recall() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let pair = transcript(
        1,
        "你还记得那只叫橘子汽水的猫吗？",
        "记得呀，它最爱趴在飘窗上晒太阳。",
        TODAY,
    );
    append(&store, CHAT, CARD, pair, 10_000);

    // Search finds both user question and assistant reply via chat_raw_fts (including single-char 猫).
    let hits = store
        .read_with(|c| {
            MemorySearch::from_tool_args(&json!({"keyword": "飘窗"}))
                .unwrap()
                .lookup(c, CARD, TODAY, 50_000)
        })
        .unwrap();
    assert!(
        hits.iter().any(|l| l.contains("[ref: msg:chat_50:1]") && l.contains("飘窗")),
        "{hits:?}"
    );
    let user_only = store
        .read_with(|c| {
            MemorySearch::from_tool_args(&json!({"keyword": "橘子汽水", "speaker": "user"}))
                .unwrap()
                .lookup(c, CARD, TODAY, 50_000)
        })
        .unwrap();
    assert_eq!(user_only.len(), 1);
    assert!(user_only[0].contains("对方说"));

    let assistant_only = store
        .read_with(|c| {
            MemorySearch::from_tool_args(&json!({"keyword": "橘子汽水", "speaker": "assistant"}))
                .unwrap()
                .lookup(c, CARD, TODAY, 50_000)
        })
        .unwrap();
    assert!(assistant_only.is_empty());

    // Recall wipes raw_terms and chat_raw_fts completely.
    let cp = store.checkpoint(CHAT, CARD).unwrap();
    store
        .sync_retractions(CHAT, CARD, &["m1-0".to_owned(), "m1-1".to_owned()], cp.history_version, 20_000)
        .unwrap();
    store
        .read_with(|c| {
            let fts_hits: i64 = c.query_row(
                "SELECT count(*) FROM chat_raw_fts WHERE chat_raw_fts MATCH '\"飘窗\" OR \"汽水\"'",
                [],
                |r| r.get(0),
            )?;
            let raw_left: i64 = c.query_row(
                "SELECT count(*) FROM chat_messages WHERE raw_terms<>''",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(fts_hits, 0);
            assert_eq!(raw_left, 0);
            Ok(())
        })
        .unwrap();
}

#[test]
fn memory_search_supports_describe_around_ref_and_group_isolation() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let mut msgs = Vec::new();
    for i in 1..=5 {
        let mut pair = transcript(
            i,
            &format!("第{i}天聊到琥珀松果"),
            &format!("第{i}天记住琥珀松果"),
            TODAY,
        );
        pair[0].sent_at_ms = 10_000 * i64::from(i);
        pair[1].sent_at_ms = 10_000 * i64::from(i) + 1;
        msgs.extend(pair);
    }
    let topic_src_id = msgs[0].id.clone();
    append(&store, CHAT, CARD, msgs, 100_000);
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO dream_topics(card_id,slug,title,summary,body,display_order,updated_at_ms)
                 VALUES(?1,'pinecone','琥珀松果','记录了松果的故事','详细内容',0,50000)",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO dream_topic_sources(card_id,slug,source_type,source_id,conversation_id)
                 VALUES(?1,'pinecone','message',?2,?3)",
                params![CARD, topic_src_id, CHAT],
            )?;
            tx.execute(
                "INSERT INTO chat_groups(group_id,name,created_at_ms,updated_at_ms) VALUES('g1','松林群',1,1)",
                [],
            )?;
            tx.execute(
                "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms) VALUES('g1',?1,'月','角色',1)",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO group_lore(group_id,lore_id,content,updated_at_ms) VALUES('g1','l1','群里爱聊观星',10)",
                [],
            )?;
            Ok(())
        })
        .unwrap();

    // describe returns timeline span + dream_topics directory
    let described = store
        .read_with(|c| {
            MemorySearch::from_tool_args(&json!({"mode": "describe"}))
                .unwrap()
                .lookup(c, CARD, TODAY, 200_000)
        })
        .unwrap()
        .join("\n");
    assert!(described.contains("私聊跨度") && described.contains("[topic:pinecone] 琥珀松果"), "{described}");

    // around_ref expands verbatim L2 window around msg:chat_50:4
    let around = store
        .read_with(|c| {
            MemorySearch::from_tool_args(&json!({"around_ref": "msg:chat_50:4", "window": 2}))
                .unwrap()
                .lookup(c, CARD, TODAY, 200_000)
        })
        .unwrap();
    assert_eq!(around.len(), 5);
    assert!(around.iter().any(|l| l.contains("[ref: msg:chat_50:2]")));
    assert!(around.iter().any(|l| l.contains("[ref: msg:chat_50:6]")));

    // Group-scoped search NEVER leaks DM chat_raw_fts or DM dream_topics
    let group_res = store
        .read_with(|c| {
            MemorySearch::from_tool_args(&json!({"keyword": "琥珀松果"}))
                .unwrap()
                .for_group("g1".to_owned())
                .lookup(c, CARD, TODAY, 200_000)
        })
        .unwrap();
    assert!(group_res.is_empty(), "group must not see DM hits: {group_res:?}");

    let group_lore = store
        .read_with(|c| {
            MemorySearch::from_tool_args(&json!({"keyword": "观星"}))
                .unwrap()
                .for_group("g1".to_owned())
                .lookup(c, CARD, TODAY, 200_000)
        })
        .unwrap();
    assert!(group_lore.iter().any(|l| l.contains("观星")), "{group_lore:?}");
}

#[test]
fn upgrade_from_v26_backfills_raw_fts_and_is_current_and_matches_fresh_schema() {
    let fixture = Fixture::new();
    let fresh = fixture.open();
    let exec_sql = |db: &Connection| -> Vec<String> {
        let mut stmt = db
            .prepare("SELECT sql FROM sqlite_schema WHERE type IN ('trigger','view') OR sql LIKE 'CREATE VIRTUAL TABLE %' ORDER BY type,name")
            .unwrap();
        stmt.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|r| r.unwrap().split_whitespace().collect())
            .collect()
    };
    let expected_schema = fresh.read_with(|c| Ok(exec_sql(c))).unwrap();
    drop(fresh);

    let legacy_dir = Fixture::new();
    let legacy_store = legacy_dir.open();
    let mut pair = transcript(1, "老版本里的雪松香气", "我也记得那股雪松味", TODAY);
    pair[0].sent_at_ms = 10_000;
    pair[1].sent_at_ms = 10_001;
    append(&legacy_store, CHAT, CARD, pair, 11_000);
    legacy_store
        .write_with(|tx| {
            // Simulate a v26 DB by dropping v27 objects & columns and setting user_version=26
            tx.execute_batch(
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
                 INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,importance,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
                 VALUES('moon','old_s',2,0,'围巾','__self__','在织围巾','old','',4,1,1,1,'2026-12-02','2026-12-02'),
                       ('moon','new_s',2,0,'围巾','__self__','织完了','new','',4,2,2,2,'2026-12-03','2026-12-03');
                 INSERT INTO note_context(card_id,note_id,phase) VALUES('moon','old_s','open'),('moon','new_s','closed');
                 PRAGMA user_version=26;",
            )?;
            Ok(())
        })
        .unwrap();
    drop(legacy_store);

    let upgraded = legacy_dir.open();
    upgraded
        .read_with(|c| {
            assert_eq!(
                c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
                SCHEMA_VERSION
            );
            assert_eq!(exec_sql(c), expected_schema);
            let raw_hits: i64 = c.query_row(
                "SELECT count(*) FROM chat_raw_fts WHERE chat_raw_fts MATCH '\"雪松\"'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(raw_hits, 2);
            let old_cur: i64 = c.query_row(
                "SELECT is_current FROM memories WHERE note_id='old_s'",
                [],
                |r| r.get(0),
            )?;
            let new_cur: i64 = c.query_row(
                "SELECT is_current FROM memories WHERE note_id='new_s'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!((old_cur, new_cur), (0, 1));
            Ok(())
        })
        .unwrap();
}

#[test]
fn group_search_enforces_public_dm_fact_guards() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let pair = transcript(1, "我周末常去海边骑行", "听起来很惬意", TODAY);
    append(&store, CHAT, CARD, pair, 10_000);
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO chat_groups(group_id,name,created_at_ms,updated_at_ms) VALUES('g1','海边群',1,1)",
                [],
            )?;
            tx.execute(
                "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms) VALUES('g1',?1,'月','角色',1)",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,importance,emotion,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,source_scope,is_private,group_summary)
                 VALUES(?1,'shared1',0,0,'周末','用户','我周末常去海边骑行','我周末常去海边骑行','海边 骑行',4,1,10000,10000,10000,?2,?2,'dm',0,'周末爱去海边骑行')",
                params![CARD, TODAY],
            )?;
            tx.execute(
                "INSERT INTO memory_evidence(card_id,note_id,conversation_id,message_id) VALUES(?1,'shared1',?2,'m1-0')",
                params![CARD, CHAT],
            )?;
            tx.execute(
                "INSERT INTO note_sharing(card_id,note_id,group_id) VALUES(?1,'shared1','g1')",
                [CARD],
            )?;
            Ok(())
        })
        .unwrap();

    // Visible when source DM message is live and unhidden.
    let before = store
        .read_with(|c| {
            MemorySearch::from_tool_args(&json!({"keyword": "海边"}))
                .unwrap()
                .for_group("g1".to_owned())
                .lookup(c, CARD, TODAY, 50_000)
        })
        .unwrap();
    assert!(before.iter().any(|l| l.contains("周末爱去海边骑行")), "{before:?}");

    // Hidden immediately when source DM message is added to forgotten_chat_sources.
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO forgotten_chat_sources VALUES(?1,'m1-0')",
                [CHAT],
            )?;
            Ok(())
        })
        .unwrap();
    let after = store
        .read_with(|c| {
            MemorySearch::from_tool_args(&json!({"keyword": "海边"}))
                .unwrap()
                .for_group("g1".to_owned())
                .lookup(c, CARD, TODAY, 50_000)
        })
        .unwrap();
    assert!(after.is_empty(), "hidden DM source must not leak to group: {after:?}");
}

#[test]
fn around_ref_hides_assistant_reply_after_recalled_user_message() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let p1 = transcript(1, "秘密口令是蓝莓松饼", "收到，记住蓝莓松饼", TODAY);
    let p2 = transcript(2, "今天天气不错", "是的，适合散步", TODAY);
    append(&store, CHAT, CARD, [p1, p2].concat(), 20_000);
    let cp = store.checkpoint(CHAT, CARD).unwrap();
    store
        .sync_retractions(CHAT, CARD, &["m1-0".to_owned()], cp.history_version, 21_000)
        .unwrap();

    let around = store
        .read_with(|c| {
            MemorySearch::from_tool_args(&json!({"around_ref": "msg:chat_50:2", "window": 2}))
                .unwrap()
                .lookup(c, CARD, TODAY, 50_000)
        })
        .unwrap()
        .join("\n");
    assert!(!around.contains("蓝莓松饼"), "assistant echo must stay hidden: {around}");
    assert!(around.contains("天气不错"), "{around}");

    // Same guard for group around_ref.
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO chat_groups(group_id,name,created_at_ms,updated_at_ms) VALUES('g2','茶话群',1,1)",
                [],
            )?;
            tx.execute(
                "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms) VALUES('g2',?1,'月','角色',1)",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO group_messages(group_id,position,message_id,sender_card_id,sender_name,content,mentions_json,sent_at_ms,local_date,local_offset_minutes,recalled,turn_id,search_terms)
                 VALUES('g2',0,'gu1',NULL,'用户','秘密暗号樱桃派','[]',1000,?2,0,1,'t1',''),
                       ('g2',1,'ga1',?1,'月','记住樱桃派啦','[]',1001,?2,0,0,'t1','记住 樱桃')",
                params![CARD, TODAY],
            )?;
            Ok(())
        })
        .unwrap();
    let group_around = store
        .read_with(|c| {
            MemorySearch::from_tool_args(&json!({"around_ref": "msg:g2:1", "window": 2}))
                .unwrap()
                .for_group("g2".to_owned())
                .lookup(c, CARD, TODAY, 50_000)
        })
        .unwrap()
        .join("\n");
    assert!(!group_around.contains("樱桃派"), "group assistant echo must stay hidden: {group_around}");
}

#[test]
fn forget_clears_chat_raw_fts_and_delete_trigger_restores_is_current() {
    use crate::memory::commands::ForgetTarget;
    let fixture = Fixture::new();
    let store = fixture.open();
    let pair = transcript(1, "我有紫晶胸针", "紫晶胸针很漂亮", TODAY);
    append(&store, CHAT, CARD, pair, 10_000);
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,importance,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
                 VALUES(?1,'n_amethyst',0,0,'胸针','','用户有紫晶胸针','用户有紫晶胸针','紫晶 胸针',4,10000,10000,10000,?2,?2)",
                params![CARD, TODAY],
            )?;
            tx.execute(
                "INSERT INTO memory_evidence(card_id,note_id,conversation_id,message_id) VALUES(?1,'n_amethyst',?2,'m1-0')",
                params![CARD, CHAT],
            )?;
            // Also verify delete trigger restores is_current=1 on superseded older row.
            tx.execute(
                "INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,importance,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
                 VALUES(?1,'old_sc',2,0,'围巾','__self__','在织围巾','old','',4,1,1,1,?2,?2),
                       (?1,'new_sc',2,0,'围巾','__self__','织完了','new','',4,2,2,2,?2,?2)",
                params![CARD, TODAY],
            )?;
            tx.execute(
                "INSERT INTO note_context(card_id,note_id,phase) VALUES(?1,'old_sc','open'),(?1,'new_sc','closed')",
                [CARD],
            )?;
            Ok(())
        })
        .unwrap();

    // Confirm forget wipes raw_terms and chat_raw_fts immediately.
    let target = ForgetTarget::selector("紫晶胸针").unwrap();
    assert!(store.forget(CARD, &target, TODAY, 20_000, None).unwrap());
    store
        .read_with(|c| {
            let fts_left: i64 = c.query_row(
                "SELECT count(*) FROM chat_raw_fts WHERE chat_raw_fts MATCH '\"紫晶\"'",
                [],
                |r| r.get(0),
            )?;
            let raw_left: String = c.query_row(
                "SELECT raw_terms FROM chat_messages WHERE conversation_id=?1 AND message_id='m1-0'",
                [CHAT],
                |r| r.get(0),
            )?;
            assert_eq!(fts_left, 0);
            assert!(raw_left.is_empty());

            // Deleting new_sc restores old_sc.is_current = 1 via memories_is_current_ad.
            let before_del: i64 = c.query_row(
                "SELECT is_current FROM memories WHERE note_id='old_sc'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(before_del, 0);
            Ok(())
        })
        .unwrap();
    store
        .write_with(|tx| {
            tx.execute("DELETE FROM memories WHERE note_id='new_sc'", [])?;
            Ok(())
        })
        .unwrap();
    let after_del: i64 = store
        .read_with(|c| {
            Ok(c.query_row(
                "SELECT is_current FROM memories WHERE note_id='old_sc'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(after_del, 1);
}

fn downgrade_to_v26(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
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
}

#[test]
fn upgrade_from_v26_skips_forgotten_and_hidden_dm_sources_in_raw_fts() {
    let legacy_dir = Fixture::new();
    let legacy_store = legacy_dir.open();
    let msgs = [
        transcript(1, "可见的翡翠书签", "翡翠书签确实好看", TODAY),
        transcript(2, "要撤回的琥珀胸针", "撤回后不该搜到琥珀胸针", TODAY),
        transcript(3, "忘记的珊瑚发夹", "遗忘回复里的珊瑚发夹也要隐藏", TODAY),
        transcript(4, "归档来源的琉璃铃铛", "归档回复里的琉璃铃铛也要隐藏", TODAY),
    ]
    .concat();
    append(&legacy_store, CHAT, CARD, msgs, 20_000);
    legacy_store
        .write_with(|tx| {
            tx.execute(
                "UPDATE chat_messages SET recalled=1, content='', searchable='', terms=''
                 WHERE conversation_id=?1 AND message_id='m2-0'",
                [CHAT],
            )?;
            tx.execute(
                "INSERT INTO forgotten_chat_sources(conversation_id, message_id) VALUES(?1, 'm3-0')",
                [CHAT],
            )?;
            tx.execute(
                "INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,importance,archived,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,source_scope)
                 VALUES(?1,'arch_note',0,0,'铃铛','','归档来源的琉璃铃铛','琉璃铃铛','琉璃 铃铛',3,1,1,1,1,?2,?2,'dm')",
                params![CARD, TODAY],
            )?;
            tx.execute(
                "INSERT INTO memory_evidence(card_id,note_id,conversation_id,message_id) VALUES(?1,'arch_note',?2,'m4-0')",
                params![CARD, CHAT],
            )?;
            downgrade_to_v26(tx)?;
            Ok(())
        })
        .unwrap();
    drop(legacy_store);

    let upgraded = legacy_dir.open();
    upgraded
        .read_with(|c| {
            assert_eq!(
                c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
                SCHEMA_VERSION
            );
            let fts_count = |term: &str| -> i64 {
                c.query_row(
                    "SELECT count(*) FROM chat_raw_fts WHERE chat_raw_fts MATCH ?1",
                    [format!("\"{term}\"")],
                    |r| r.get(0),
                )
                .unwrap()
            };
            assert_eq!(fts_count("翡翠"), 2);
            assert_eq!(fts_count("琥珀"), 0);
            assert_eq!(fts_count("珊瑚"), 0);
            assert_eq!(fts_count("琉璃"), 0);
            let hidden_raw: i64 = c.query_row(
                "SELECT count(*) FROM chat_messages
                 WHERE message_id IN ('m2-0','m2-1','m3-0','m3-1','m4-0','m4-1') AND raw_terms<>''",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(hidden_raw, 0);
            Ok(())
        })
        .unwrap();
}

#[test]
fn concurrent_first_open_with_short_deadline_upgrades_v26_without_busy_or_interrupt() {
    use std::sync::{Arc, Barrier};
    use std::time::{Duration, Instant};

    let _guard = crate::api::provider_config::STATE_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let temp = Fixture::new();
    let config_root = temp.0.join("luna_config");
    std::fs::create_dir_all(&config_root).unwrap();
    let store = Store::at(&config_root).unwrap();
    let mut msgs = Vec::new();
    for i in 1..=320 {
        msgs.extend(transcript(
            i,
            &format!("第{i}轮聊到老版本里的白桦树林"),
            &format!("第{i}轮记得白桦树林的雪景"),
            TODAY,
        ));
    }
    for chunk in msgs.chunks(100) {
        append(&store, CHAT, CARD, chunk.to_vec(), 50_000);
    }
    store
        .write_with(|tx| {
            downgrade_to_v26(tx)?;
            Ok(())
        })
        .unwrap();
    drop(store);

    crate::api::provider_config::ensure_headless_storage(temp.0.to_str().unwrap()).unwrap();
    let barrier = Arc::new(Barrier::new(6));
    let handles: Vec<_> = (0..6)
        .map(|idx| {
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                if idx % 2 == 0 {
                    // Intentionally tiny deadline must NOT abort the one-time v26 -> v27 migration.
                    Store::current_with_deadline(Some(Instant::now() + Duration::from_millis(1)))
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                } else {
                    Store::current().map(|_| ()).map_err(|e| e.to_string())
                }
            })
        })
        .collect();
    for handle in handles {
        let res = handle.join().expect("thread panicked");
        assert!(res.is_ok(), "concurrent cold open failed: {res:?}");
    }

    // Subsequent expired read fails closed on the leased connection without rolling back v27.
    let expired_res = Store::read_current_with_deadline(
        Instant::now() - Duration::from_millis(1),
        |c| Ok(c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?),
    );
    assert!(expired_res.is_err());

    let upgraded = Store::current().unwrap();
    upgraded
        .read_with(|c| {
            assert_eq!(
                c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
                SCHEMA_VERSION
            );
            let hits: i64 = c.query_row(
                "SELECT count(*) FROM chat_raw_fts WHERE chat_raw_fts MATCH '\"白桦\"'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(hits, 640);
            Ok(())
        })
        .unwrap();
}

#[test]
fn sql_filter_pushdown_finds_older_moments_and_group_lore_past_limit() {
    let fixture = Fixture::new();
    let store = fixture.open();
    // Day 1 (2026-01-05 UTC): 1767571200000 ms; Day 2 (2026-03-01 UTC): 1772323200000 ms
    let old_ms: i64 = 1_767_571_200_000;
    let newer_base: i64 = 1_772_323_200_000;
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO role_memory(card_id,cleared_at_ms,deleted) VALUES(?1,0,0)",
                [CARD],
            )?;
            // Insert one older user-authored Moment commented on by the role.
            tx.execute(
                "INSERT INTO moments(id,author,body,created_ms) VALUES(1,'','我在冬夜里煮了热红酒',?1)",
                [old_ms],
            )?;
            tx.execute(
                "INSERT INTO moment_comments(post,author,body,created_ms) VALUES(1,?1,'真香',?2)",
                params![CARD, old_ms + 1000],
            )?;
            // Insert 70 newer role-authored Moments that would crowd out LIMIT 64 without SQL pushdown.
            for i in 2..=72_i64 {
                tx.execute(
                    "INSERT INTO moments(id,author,body,created_ms) VALUES(?1,?2,'今天天气普通',?3)",
                    params![i, CARD, newer_base + i * 1000],
                )?;
            }
            // Insert group + 30 newer non-matching group_lore + 1 older matching group_lore.
            tx.execute(
                "INSERT INTO chat_groups(group_id,name,created_at_ms,updated_at_ms) VALUES('g_push','推动群',1,1)",
                [],
            )?;
            tx.execute(
                "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms) VALUES('g_push',?1,'月','角色',1)",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO group_lore(group_id,lore_id,content,updated_at_ms) VALUES('g_push','lore_old','群里约定年底去北海道看雪',1000)",
                [],
            )?;
            for i in 1..=30_i64 {
                tx.execute(
                    "INSERT INTO group_lore(group_id,lore_id,content,updated_at_ms) VALUES('g_push',?1,'日常水群记录',?2)",
                    params![format!("lore_new_{i}"), 2000 + i * 100],
                )?;
            }
            Ok(())
        })
        .unwrap();

    // 1. Filtering Moments by speaker=user finds the older post past 70 newer role posts.
    let user_hits = store
        .read_with(|c| {
            MemorySearch::from_tool_args(&json!({"keyword": "热红酒", "speaker": "user"}))
                .unwrap()
                .lookup(c, CARD, "2026-04-01", newer_base + 1_000_000)
        })
        .unwrap();
    assert!(
        user_hits.iter().any(|l| l.contains("热红酒")),
        "expected older user moment past 70 newer card moments: {user_hits:?}"
    );

    // 2. Filtering Moments by date window [2026-01-01, 2026-01-10] finds the older post past 70 newer posts.
    let date_hits = store
        .read_with(|c| {
            MemorySearch::from_tool_args(&json!({"from_date": "2026-01-01", "to_date": "2026-01-10"}))
                .unwrap()
                .lookup(c, CARD, "2026-04-01", newer_base + 1_000_000)
        })
        .unwrap();
    assert!(
        date_hits.iter().any(|l| l.contains("热红酒")),
        "expected date-filtered moment past 70 newer moments: {date_hits:?}"
    );

    // 3. Keyword group_lore lookup finds older matching lore past 30 newer non-matching entries.
    let lore_hits = store
        .read_with(|c| {
            MemorySearch::from_tool_args(&json!({"keyword": "北海道"}))
                .unwrap()
                .for_group("g_push".to_owned())
                .lookup(c, CARD, "2026-04-01", newer_base + 1_000_000)
        })
        .unwrap();
    assert!(
        lore_hits.iter().any(|l| l.contains("北海道")),
        "expected older matching group_lore past 30 newer entries: {lore_hits:?}"
    );
}
