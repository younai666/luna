use super::*;

#[test]
fn continuous_chat_dates_and_three_hour_exchange_boundaries() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let base = jiff::tz::Offset::UTC
        .to_timestamp(jiff::civil::date(2026, 12, 3).at(8, 0, 0, 0))
        .unwrap()
        .as_millisecond();
    let hour = 3_600_000;
    let mut messages = vec![];
    for (i, (offset, date, text)) in [
        (0, EARLIER, "第一段"),
        (24, TODAY, "第二段开头"),
        (26, TODAY, "第二段结尾"),
        (30, TODAY, "本次提问"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut m = exchange(i as u32 + 1, text, date).remove(0);
        m.sent_at_ms = base + offset * hour;
        messages.push(m);
    }
    append(&store, CHAT, CARD, messages, base + 30 * hour);
    let lines = |question: &str, at: i64| {
        let query =
            RecallQuery::new(true, [(question, None)]).with_current_text(question, None, at);
        let ctx = store
            .context_for_query(CARD, Some(CHAT), 0, TODAY, &query, None)
            .unwrap();
        serde_json::to_value(ctx.dialogue_quotes).unwrap()["lines"].clone()
    };
    assert_eq!(
        lines("昨天聊天第一句是什么？", base + 30 * hour)[0]["text"],
        "第一段"
    );
    assert_eq!(
        lines("今天最后一句说了什么？", base + 30 * hour)[0]["text"],
        "第二段结尾"
    );
    for at in [base + 29 * hour, base + 30 * hour + 1000] {
        let prev = lines("上次聊了什么？", at);
        assert_eq!(prev[0]["text"], "第二段开头");
        assert_eq!(prev[1]["text"], "第二段结尾");
    }
    let mut earlier = exchange(8, "同一天另一个归档会话的第一句", EARLIER).remove(0);
    earlier.sent_at_ms = base - 1000;
    append(&store, "archive", CARD, vec![earlier], base);
    let both = lines("昨天聊天的第一句和最后一句是什么？", base + 30 * hour);
    assert_eq!(both[0]["text"], "同一天另一个归档会话的第一句");
    assert_eq!(both[1]["text"], "第一段");
}

#[test]
fn incremental_retraction_updates_fts_states_and_invalidates_observer() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "我喜欢收藏水晶沙漏。昨晚没睡好。", TODAY),
        10_002,
    );
    let plan = incremental(&store, CHAT, TODAY);
    let before = store.checkpoint(CHAT, CARD).unwrap();
    let count = |sql: &str| {
        store
            .read_with(|c| Ok(c.query_row(sql, [], |r| r.get::<_, u32>(0))?))
            .unwrap()
    };
    assert_eq!(
        count("SELECT count(*) FROM chat_fts WHERE chat_fts MATCH '沙漏'"),
        1
    );
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT OR REPLACE INTO recent_states VALUES(?1,?2,'m1-0','昨晚没睡好',999999)",
                [CARD, CHAT],
            )?;
            Ok(())
        })
        .unwrap();
    let ids = ["m1-0".into()];
    let after = store
        .sync_retractions(CHAT, CARD, &ids, before.history_version, 10_100)
        .unwrap()
        .unwrap();
    assert_eq!(after.recalled_count, 1);
    assert_eq!(after.last_message_id, before.last_message_id);
    assert_eq!(
        count("SELECT count(*) FROM chat_fts WHERE chat_fts MATCH '沙漏'"),
        0
    );
    assert_eq!(count("SELECT count(*) FROM recent_states"), 0);
    assert_eq!(
        store
            .sync_retractions(CHAT, CARD, &ids, after.history_version, 10_101)
            .unwrap()
            .unwrap(),
        after
    );
    assert!(
        !store
            .commit_observation(&plan, plan.input().local(), 10_102, None)
            .unwrap()
            .committed
    );
}

#[test]
fn editing_shared_evidence_keeps_subject_and_source_and_explicit_deletion_hides_it() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "姐姐喜欢纸灯笼。", TODAY),
        10_002,
    );
    store.write_with(|tx|{
        tx.execute("INSERT INTO memories(card_id,note_id,origin,kind,topic,subject,content,normalized,terms,importance,
         created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,role_quote)
         VALUES(?1,'shared',0,1,'灯笼','姐姐',?2,'灯','灯',4,1,1,10000,?3,?3,'我们一起去挑')",rusqlite::params![CARD,"月".repeat(179),TODAY])?;
        tx.execute("INSERT INTO memory_evidence VALUES(?1,'shared',?2,'m1-0')",[CARD,CHAT])?;
        Ok(())}).unwrap();
    let entry = store.vault(CARD, "月", TODAY).unwrap().entries.remove(0);
    assert!(entry.content.chars().count() > 180);
    assert_eq!(entry.editable_content.chars().count(), 179);
    store
        .save_note(CARD, Some("shared"), "改成新灯笼。", 4, false, TODAY, 10100)
        .unwrap();
    let view = store.vault(CARD, "月", TODAY).unwrap();
    assert_eq!(view.entries.len(), 1);
    assert!(view.entries[0].content.contains("关于姐姐，改成新灯笼。"));
    store
        .read_with(|c| {
            assert_eq!(
                c.query_row("SELECT count(*) FROM hidden_memory_sources", [], |r| r
                    .get::<_, u32>(0))?,
                0
            );
            assert_eq!(
                c.query_row("SELECT count(*) FROM memory_evidence", [], |r| r
                    .get::<_, u32>(0))?,
                1
            );
            Ok(())
        })
        .unwrap();
    // An explicit memory may have been created before its source was indexed.
    store
        .write_with(|tx| {
            tx.execute("UPDATE memories SET origin=2", [])?;
            tx.execute("DELETE FROM memory_evidence", [])?;
            Ok(())
        })
        .unwrap();
    store.remove_note(CARD, "shared", 10101).unwrap();
    assert!(store
        .role_context_for_proactive(CARD, TODAY, 10102, 14)
        .unwrap()
        .recent_turns
        .iter()
        .all(|t| !t.is_user));
}

#[test]
fn background_and_moment_only_forget_hide_the_original_message() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "信封里有一枚木徽章。", TODAY),
        10002,
    );
    append(
        &store,
        CHAT,
        CARD,
        exchange(2, "我在等青瓷雨伞。", TODAY),
        20002,
    );
    store
        .write_with(|tx| {
            tx.execute(
                "UPDATE conversations SET rolling_summary=?1",
                [
                    json!([{"text":"木徽章放在信封","message_ids":["m1-0"],"expires_on":null}])
                        .to_string(),
                ],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO recent_states VALUES(?1,?2,'m2-0','正等青瓷雨伞',90000)",
                [CARD, CHAT],
            )?;
            Ok(())
        })
        .unwrap();
    for name in ["木徽章", "青瓷雨伞"] {
        let f = super::super::ForgetTarget::selector(name).unwrap();
        assert!(store.forget(CARD, &f, TODAY, 30000, None).unwrap());
        assert!(!store.forget(CARD, &f, TODAY, 30001, None).unwrap());
    }
    let out = store
        .role_context_for_proactive(CARD, TODAY, 30002, 14)
        .unwrap();
    assert!(out.recent_states.is_empty() && out.recent_turns.iter().all(|t| !t.is_user));
}

#[test]
fn background_respects_activity_portrait_sources_clear_and_anchored_date() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(&store, CHAT, CARD, exchange(1, "旧口令", TODAY), 10002);
    store
        .save_note(CARD, None, "我喜欢杯子。", 5, false, TODAY, 10003)
        .unwrap();
    store
        .write_with(|tx| {
            tx.execute("UPDATE memories SET strength=0.01", [])?;
            tx.execute("UPDATE role_memory SET impression='以前的印象'", [])?;
            tx.execute(
                "INSERT INTO portrait_sources(card_id,note_id) SELECT card_id,note_id FROM memories",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    let mut ctx = store
        .role_context_for_proactive(CARD, TODAY, 11000, 10)
        .unwrap();
    assert_eq!(ctx.impression, "以前的印象");
    assert!(ctx.memories.is_empty());
    ctx.memories.push(super::super::ProactiveMemorySummary {
        kind: 1,
        content: format!("{TODAY}一起看展"),
        expires_on: None,
    });
    assert!(crate::proactive_engine::has_due_commitment(&ctx, TODAY));
    assert!(!crate::proactive_engine::has_due_commitment(&ctx, EARLIER));
    store.clear_role(CARD, 11001).unwrap();
    assert!(store
        .role_context_for_proactive(CARD, TODAY, 11002, 10)
        .unwrap()
        .recent_turns
        .is_empty());
}

#[test]
fn observer_omitted_arrays_emotion_and_numeric_sentence_order() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, &"我喜欢收集路边的石头。".repeat(12), TODAY),
        10002,
    );
    let plan = incremental(&store, CHAT, TODAY);
    let input = plan.input();
    let call = input.call().unwrap();
    assert_eq!(call.data["transcript"][1]["id"], "u1.2");
    assert_eq!(call.data["transcript"][9]["id"], "u1.10");
    let output = input
        .validate(
            r#"{"entries":[{"kind":"fact","user":"u1.1","text":"喜欢收集路边的石头。","topic":"收集石头","importance":4}]}"#,
        )
        .unwrap();
    assert_eq!(output.notes[0].emotion, 0);
    assert!(plan.input().validate("{}").unwrap().notes.is_empty());
}

#[test]
fn reinforcement_write_failure_does_not_discard_a_hit() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store
        .save_note(CARD, None, "我喜欢制作绯红琉璃风铃。", 4, false, TODAY, 1)
        .unwrap();
    store.write_with(|tx|{tx.execute_batch("CREATE TRIGGER fail_access BEFORE UPDATE OF accessed_at ON memories BEGIN SELECT raise(ABORT,'read only'); END;")?;Ok(())}).unwrap();
    let ctx = store
        .context(CARD, None, 0, TODAY, "你还记得绯红琉璃风铃吗？")
        .unwrap();
    assert!(ctx.observations.iter().any(|s| s.contains("绯红琉璃风铃")));
}

#[test]
fn release_v17_keeps_legacy_memory_format_and_existing_group_rows() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store.write_with(|tx| {
        tx.execute_batch(
            "INSERT INTO role_memory(card_id,migrated) VALUES('moon',1);
             INSERT INTO memories(card_id,note_id,kind,origin,topic,content,normalized,terms,
                importance,pinned,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
             VALUES('moon','old',0,0,'焙茶','我喜欢焙茶。','我喜欢焙茶','焙茶',4,1,1,1,1,'2026-12-04','2026-12-04');
             INSERT INTO chat_groups(group_id,name,created_at_ms,updated_at_ms,observed_position)
             VALUES('old_group','焙茶群',1,1,1);
             INSERT INTO group_messages(group_id,position,message_id,sender_name,content,mentions_json,
                sent_at_ms,local_date,local_offset_minutes,turn_id,search_terms)
             VALUES('old_group',1,'old_message','用户','今天喝焙茶。','{}',1,'2026-12-04',540,'old_turn','焙茶');",
        )?;
        super::super::remove_memory_context_schema_for_test(tx)?;
        tx.pragma_update(None, "user_version", 17)?;
        Ok(())
    }).unwrap();
    drop(store);

    let store = fixture.open();
    let old = store.vault(CARD, "月亮", TODAY).unwrap().entries.remove(0);
    assert_eq!(old.content, "用户说「我喜欢焙茶。」");
    assert_eq!(old.editable_content, "我喜欢焙茶。");
    assert!(old.pinned);
    store.read_with(|db| {
        assert_eq!(db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?, super::super::SCHEMA_VERSION);
        let group: (i64, String, i64, String) = db.query_row(
            "SELECT retained_position,recent_threads,observed_position,content
             FROM chat_groups JOIN group_messages USING(group_id) WHERE message_id='old_message'",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        assert_eq!(group, (0, "[]".into(), 1, "今天喝焙茶。".into()));
        let fts: i64 = db.query_row("SELECT count(*) FROM memory_fts WHERE memory_fts MATCH '焙茶'", [], |row| row.get(0))?;
        assert_eq!(fts, 1);
        Ok(())
    }).unwrap();
}

#[test]
fn release_v10_upgrade_keeps_chat_index_and_saved_memory_on_reopen() {
    let fixture = Fixture::new();
    let db = rusqlite::Connection::open(fixture.0.join("memory.sqlite3")).unwrap();
    for sql in [
        include_str!("../store/history.sql"),
        include_str!("../store/records.sql"),
        include_str!("../store/schema_v6.sql"),
        include_str!("../store/history_visibility.sql"),
    ] {
        db.execute_batch(sql).unwrap();
    }
    db.execute_batch(
        "ALTER TABLE memories ADD COLUMN event_on TEXT;
         ALTER TABLE portrait_sources ADD COLUMN faded_at_reflection INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE character_live_states ADD COLUMN context_json TEXT;
         INSERT INTO role_memory(card_id,migrated) VALUES('moon',1);
         INSERT INTO conversations(conversation_id,card_id,indexed_count,last_message_id)
             VALUES('chat_50','moon',1,'old');
         INSERT INTO chat_messages(conversation_id,position,message_id,is_user,starts_turn,content,
             image_count,recalled,sent_at_ms,local_date,searchable,terms)
             VALUES('chat_50',0,'old',1,1,'我养了一只猫',1,0,1,'2026-12-04','我养了一只猫','cat');
         INSERT INTO memories(card_id,note_id,kind,origin,topic,content,normalized,terms,importance,
             pinned,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
             VALUES('moon','pet',0,0,'猫','我养了一只猫','我养了一只猫','cat',4,1,1,1,1,
                 '2026-12-04','2026-12-04');
         INSERT INTO memory_evidence VALUES('moon','pet','chat_50','old');
         PRAGMA user_version=10;",
    ).unwrap();
    drop(db);

    for _ in 0..2 {
        let store = fixture.open();
        let checkpoint = store.checkpoint(CHAT, CARD).unwrap();
        assert_eq!(checkpoint.indexed_count, 1);
        assert_eq!(checkpoint.last_message_id, "old");
        store.read_with(|db| {
            let version = db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?;
            assert_eq!(version, super::super::SCHEMA_VERSION);
            let row: (String, i64, String, bool) = db.query_row(
                "SELECT s.content,s.image_count,m.source_scope,m.is_private
                 FROM memory_fts f JOIN memories m ON m.row_id=f.rowid
                 JOIN memory_evidence e USING(card_id,note_id)
                 JOIN chat_messages s USING(conversation_id,message_id)
                 WHERE memory_fts MATCH 'cat' AND m.pinned=1 AND s.row_id IN
                    (SELECT rowid FROM chat_fts WHERE chat_fts MATCH 'cat')",
                [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
            )?;
            assert_eq!(row, ("我养了一只猫".into(), 1, "dm".into(), false));
            assert_eq!(db.pragma_query_value(None, "quick_check", |r| r.get::<_, String>(0))?, "ok");
            Ok(())
        }).unwrap();
    }
}

#[test]
fn schema_upgrade_installs_the_fts_update_trigger_on_an_existing_database() {
    let fixture = Fixture::new();
    let conn = rusqlite::Connection::open(fixture.0.join("memory.sqlite3")).unwrap();
    conn.execute_batch(include_str!("../store/history.sql"))
        .unwrap();
    conn.execute_batch(include_str!("../store/records.sql"))
        .unwrap();
    conn.execute_batch(include_str!("../store/schema_v6.sql"))
        .unwrap();
    conn.pragma_update(None, "user_version", 7).unwrap();
    conn.execute_batch("INSERT INTO role_memory(card_id,migrated) VALUES('moon',1);
      INSERT INTO conversations(conversation_id,card_id,indexed_count,last_message_id) VALUES('chat_50','moon',1,'hidden');
      INSERT INTO chat_messages(conversation_id,position,message_id,is_user,starts_turn,content,image_count,recalled,
      sent_at_ms,local_date,searchable,terms) VALUES('chat_50',0,'hidden',1,0,'old withdrawn',0,1,1,'2026-12-04','old','withdrawn');").unwrap();
    drop(conn);
    for _ in 0..2 {
        let store = fixture.open();
        let checkpoint = store.checkpoint(CHAT, CARD).unwrap();
        assert_eq!(checkpoint.recalled_count, 1);
        store
            .read_with(|c| {
                assert_eq!(
                    c.query_row(
                        "SELECT count(*) FROM chat_fts WHERE chat_fts MATCH 'withdrawn'",
                        [],
                        |r| r.get::<_, u32>(0)
                    )?,
                    0
                );
                assert_eq!(
                    c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
                    super::super::SCHEMA_VERSION
                );
                Ok(())
            })
            .unwrap();
    }
}
#[test]
fn reversed_activity_window_has_no_decay() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "最近在做手工。", TODAY),
        10002,
    );
    store
        .read_with(|conn| {
            let clock = super::super::store::Activity::read(conn, CARD, TODAY)?;
            let state = super::super::lifecycle::State::NEW;
            assert_eq!(clock.age_until(state, TODAY, EARLIER), state);
            Ok(())
        })
        .unwrap();
}
