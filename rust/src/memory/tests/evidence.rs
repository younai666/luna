use super::*;

#[test]
fn pending_quick_reply_context_obeys_the_same_memory_cutoff_and_source_mask() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(&store, CHAT, CARD, exchange(1, "旧消息", TODAY), 10002);
    store.clear_role(CARD, 15000).unwrap();
    store.write_with(|tx|{
        tx.execute("INSERT INTO forgotten_chat_sources VALUES(?1,'forgotten')",[CHAT])?;
        for (id,event_at,user_at) in [("old",14000,13000),("inflight",16000,14000),("forgotten",17000,16500),("allowed",18000,17500)] {
            let payload=json!({"event_id":id,"kind":"quick_reply","card_id":CARD,"conversation_id":CHAT,
                "user_message_id":id,"user_sent_at_ms":user_at,"user_text":id,"ai_segments":["收到"],
                "post_image_segments":[],"segment_quotes":[],"typing_rhythm":"Steady","generated_image_is_sprite_sheet":false,
                "created_at_ms":event_at,"local_offset_minutes":0,"ok":true,"error_message":""});
            tx.execute("INSERT INTO background_inbox(event_id,kind,card_id,conversation_id,payload_json,created_at_ms)
                VALUES(?1,'quick_reply',?2,?3,?4,?5)",rusqlite::params![id,CARD,CHAT,payload.to_string(),event_at])?;
        } Ok(())
    }).unwrap();
    assert_eq!(
        crate::background_inbox::pending_turns_for_card(&store, CARD).unwrap(),
        [
            (true, "allowed".to_owned(), 17500),
            (false, "收到".to_owned(), 18000)
        ]
    );
}

#[test]
fn natural_updates_select_old_evidence_beyond_the_recent_window() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "目前在东京做独立开发。", EARLIER),
        11_000,
    );
    let plan = incremental(&store, CHAT, EARLIER);
    let mut first = fact_entry(1, "工作地点", "目前在东京做独立开发。", 4, 1);
    first["tags"] = json!(["搬家", "住所"]);
    batch(&store, &plan, json!([first]), json!([]));
    let old = &store.vault(CARD, "月", EARLIER).unwrap().entries[0].id;
    for n in 0..36 {
        store
            .save_note(
                CARD,
                None,
                &format!("雨天喜欢看第{n}册画集"),
                3,
                n == 0,
                TODAY,
                now_ms() + n,
            )
            .unwrap();
    }
    append(
        &store,
        CHAT,
        CARD,
        exchange(
            2,
            "也许会买张书桌。东西拆了一半。我搬家去大阪做独立开发了。",
            TODAY,
        ),
        22_000,
    );
    let plan = incremental(&store, CHAT, TODAY);
    assert_eq!(plan.topics.len(), 32);
    assert!(plan.topics.iter().any(|t| t.id == *old));
    let input = plan.input();
    let raw = input.call().unwrap().data.to_string();
    assert!(!raw.contains("买张书桌") && raw.contains("大阪"));
    // Model selected the neighbouring sentence, but quoted the new value correctly.
    let replacement = json!({"kind":"fact","user":"u3.2","text":"搬到大阪做独立开发。","topic":"工作地点","new_value":"大阪","replaces":old,"importance":4});
    batch(&store, &plan, json!([replacement]), json!([]));
    let entries = store.vault(CARD, "月", TODAY).unwrap().entries;
    assert!(entries.iter().any(|n| n.id == *old && !n.active));
    assert!(entries
        .iter()
        .any(|n| n.active && n.editable_content.contains("大阪")));
}

#[test]
fn grounded_events_associations_and_implicit_pairs() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        [
            exchange(1, "美式一喝就心悸。", TODAY),
            transcript(2, "车站东门碰头。", "我在东门等你。", TODAY),
            exchange(3, "明天复查。", TODAY),
            exchange(4, "深烘那款会让我手抖。", TODAY),
        ]
        .concat(),
        45_000,
    );
    let plan = incremental(&store, CHAT, TODAY);
    batch(
        &store,
        &plan,
        json!([
            {"kind":"fact","user":"u1.1","text":"美式一喝就心悸。","topic":"饮品反应","importance":4,"tags":["咖啡因","咖啡"]},
            {"kind":"shared","user":"u3.1","role":"a4.1","topic":"车站见面","importance":4},
            {"kind":"fact","user":"u5.1","text":"明天复查。","topic":"个人行程","importance":4,"event_date":"2026-12-05"},
            {"kind":"fact","user":"u7.1","text":"深烘那款会让我手抖。","topic":"饮品反应","importance":4}
        ]),
        json!([]),
    );
    let recall = || {
        store
            .context(CARD, Some(CHAT), 0, TODAY, "要喝咖啡吗")
            .unwrap()
            .observations
    };
    let first = recall();
    assert!(first
        .iter()
        .any(|v| v.contains("美式") && !v.contains("咖啡因")));
    assert!(first.iter().any(|v| v.contains("手抖")));
    // Moving briefly to a different subject does not re-enable the first one.
    assert!(store.allow_association(CARD, 0, "见面"));
    assert!(!recall().iter().any(|v| v.contains("手抖")));
    let ctx = store
        .role_context_for_proactive(CARD, "2026-12-05", 60_000, 1)
        .unwrap();
    assert!(crate::proactive_engine::has_due_commitment(
        &ctx,
        "2026-12-05"
    ));
    assert!(!crate::proactive_engine::has_due_commitment(
        &ctx,
        "2026-12-07"
    ));
    assert_eq!(
        store
            .reserve_event_checkin(CARD, "2026-12-06", 60_000)
            .unwrap()
            .unwrap()
            .date,
        "2026-12-05"
    );
    store
        .read_with(|c| {
            let (event, expiry): (String, String) = c.query_row(
                "SELECT event_on,expires_on FROM memories WHERE topic='个人行程'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(
                (event.as_str(), expiry.as_str()),
                ("2026-12-05", "2026-12-07")
            );
            Ok(())
        })
        .unwrap();
    assert!(store
        .vault(CARD, "月", TODAY)
        .unwrap()
        .entries
        .iter()
        .any(|n| n.content.contains("角色回应") && n.content.contains("东门")));
}

#[test]
fn fading_keeps_grounded_portrait_until_reconsidered_and_archiving_hides_it() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store
        .save_note(CARD, None, "每周在海边捡贝壳", 5, false, EARLIER, 1000)
        .unwrap();
    let p = store.portrait(CARD, TODAY, true, true).unwrap().unwrap();
    let id = p.notes[0].id.clone();
    let reflect = |p: &super::super::portrait::Plan, refs: Value, text: &str| {
        p.validate(&json!({"refs":refs,"impression":text}).to_string())
    };
    for (refs, text) in [
        (json!(["unknown"]), "我总想到海边"),
        (json!([id]), "我记得你捡了999个贝壳"),
        (json!([id]), "根据聊天记录你常去海边"),
        (json!([id]), "我记得你七月十九日去了海边"),
    ] {
        assert!(reflect(&p, refs, text).is_err());
    }
    let text = "我想到你，总会想到潮水退下去以后留在沙子里的贝壳。";
    store
        .commit_portrait(&p, reflect(&p, json!([id]), text).unwrap(), 1100, None)
        .unwrap();
    store
        .write_with(|c| {
            c.execute("UPDATE memories SET strength=0.4", [])?;
            Ok(())
        })
        .unwrap();
    assert_eq!(store.vault(CARD, "月", TODAY).unwrap().summary, text);
    let q = store.portrait(CARD, TODAY, true, false).unwrap().unwrap();
    store
        .commit_portrait(&q, reflect(&q, json!([id]), text).unwrap(), 1200, None)
        .unwrap();
    assert!(store.portrait(CARD, TODAY, true, false).unwrap().is_none());
    let old = store
        .context(CARD, None, 0, "2027-05-10", "海边捡贝壳")
        .unwrap();
    assert!(old.observations[0].contains("几个月前"));
    store
        .set_note_archived(CARD, &id, true, TODAY, 1300)
        .unwrap();
    assert!(store.vault(CARD, "月", TODAY).unwrap().summary.is_empty());
}

#[test]
fn private_search_reads_sleeping_notes_and_speaker_scoped_visible_history() {
    use super::super::MemorySearch;
    let fixture = Fixture::new();
    let store = fixture.open();
    store
        .save_note(CARD, None, "翠微茶盏", 4, false, EARLIER, 1000)
        .unwrap();
    store
        .write_with(|c| {
            c.execute("UPDATE memories SET strength=0.05", [])?;
            Ok(())
        })
        .unwrap();
    append(
        &store,
        CHAT,
        CARD,
        transcript(1, "木书架刚搬进屋。", "书架就叫小松塔。", TODAY),
        12_000,
    );
    let find = |value: &str| {
        store
            .read_with(|c| {
                MemorySearch::parse(value)
                    .unwrap()
                    .lookup(c, CARD, TODAY, 29_000)
            })
            .unwrap()
            .join(" ")
    };
    assert!(find("翠微").contains("翠微茶盏"));
    assert!(find("书架|2026-12-04|2026-12-04").contains("你说「书架就叫小松塔"));
    assert!(find("|2026-12-04|2026-12-04").contains("对方说「木书架"));
    assert!(find("书架|2026-12-01|2026-12-02").is_empty());
    assert!(MemorySearch::parse("|2026-02-30|2026-12-04").is_none());
    append(
        &store,
        "another",
        "another-card",
        transcript(1, "书架藏着彩虹扇。", "收到彩虹扇。", TODAY),
        12_001,
    );
    assert!(!find("彩虹扇").contains("彩虹扇"));
    append(
        &store,
        CHAT,
        CARD,
        transcript(2, "我有紫铜钥匙。", "紫铜钥匙就在盒子里。", TODAY),
        22_000,
    );
    store
        .write_with(|c| {
            c.execute(
                "INSERT INTO forgotten_chat_sources VALUES(?1,?2)",
                params![CHAT, "m2-0"],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(!find("紫铜钥匙").contains("紫铜钥匙"));
    let c = store.checkpoint(CHAT, CARD).unwrap();
    store
        .sync_retractions(CHAT, CARD, &["m1-1".to_owned()], c.history_version, 30_000)
        .unwrap();
    assert!(!find("书架").contains("小松塔"));
    store.clear_role(CARD, 31_000).unwrap();
    assert!(find("书架").is_empty() && find("翠微").is_empty());
}

#[test]
fn v18_upgrade_adds_photo_desc_idempotently_and_group_remember_isolates_from_dm() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store
        .write_with(|tx| {
            tx.execute_batch(
                "INSERT INTO role_memory(card_id,migrated) VALUES('moon',1);
                 INSERT INTO chat_groups(group_id,name,created_at_ms,updated_at_ms)
                 VALUES('g_v18','旧群',1,1);
                 INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
                 VALUES('g_v18','moon','月亮','',1);
                 INSERT INTO group_messages(group_id,position,message_id,sender_name,content,mentions_json,
                    photo_count,sent_at_ms,local_date,local_offset_minutes,turn_id,search_terms)
                 VALUES('g_v18',1,'old_photo','用户','给你看照片','{}',1,1,'2026-12-08',540,'t0','照片');
                 ALTER TABLE group_messages DROP COLUMN photo_desc;",
            )?;
            tx.pragma_update(None, "user_version", 18)?;
            Ok(())
        })
        .unwrap();
    drop(store);

    for _ in 0..2 {
        let reopened = fixture.open();
        reopened
            .read_with(|db| {
                assert_eq!(
                    db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?,
                    super::super::SCHEMA_VERSION
                );
                let has_col: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info('group_messages') WHERE name='photo_desc')",
                    [],
                    |row| row.get(0),
                )?;
                assert!(has_col);
                let desc: Option<String> = db.query_row(
                    "SELECT photo_desc FROM group_messages WHERE message_id='old_photo'",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(desc, None);
                Ok(())
            })
            .unwrap();
    }

    let store = fixture.open();
    let note = super::super::RememberNote::parse("火锅约定|周五晚上七点在老街吃火锅").unwrap();
    store
        .remember_in_scope(
            CARD,
            vec![note],
            "group:g_v18",
            Some(("g_v18", "old_photo")),
            "我们周五晚上七点在老街吃火锅好不好？",
            TODAY,
            10_000,
            None,
        )
        .unwrap();
    store
        .read_with(|db| {
            let (scope, is_private, content): (String, bool, String) = db.query_row(
                "SELECT source_scope,is_private,content FROM memories WHERE card_id=?1 AND topic='火锅约定'",
                [CARD],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            assert_eq!(scope, "group:g_v18");
            assert!(!is_private);
            assert!(content.contains("老街吃火锅"));
            let dm_count: i64 = db.query_row(
                "SELECT count(*) FROM memories WHERE card_id=?1 AND source_scope='dm'",
                [CARD],
                |row| row.get(0),
            )?;
            assert_eq!(dm_count, 0);
            let ctx = super::super::group_dialogue_context(
                db,
                CARD,
                "g_v18",
                TODAY,
                &super::super::RecallQuery::new(false, [("老街 火锅", None)]),
            )?;
            assert!(ctx.observations.iter().any(|item| item.contains("老街吃火锅")));
            Ok(())
        })
        .unwrap();
}
