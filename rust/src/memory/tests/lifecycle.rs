use super::*;

#[test]
fn incremental_observation_and_archival_keep_the_raw_tail_and_cached_prefix() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let mut turns = Vec::new();
    for turn in 1..=50 {
        let text = if turn == 1 {
            "我一直喜欢收集纸做的蓝月亮。"
        } else {
            "晚安。"
        };
        append(
            &store,
            CHAT,
            CARD,
            exchange(turn, text, TODAY),
            i64::from(turn) * 10_000,
        );
        turns.extend(
            transcript(turn, text, "嗯，我在听。", TODAY)
                .into_iter()
                .map(|message| ChatTurnInput {
                    role: if message.is_user { "user" } else { "assistant" }.to_owned(),
                    content: message.content,
                    images: Vec::new(),
                    reply_targets: None,
                    reply_quotes: None,
                    message_times: None,
                    bubbles: None,
                }),
        );
        let at = i64::from(turn) * 10_000 + 2_000;
        // Short exchanges must not evict each other just because 24 turns passed.
        if turn == 24 || turn == 40 {
            assert!(store
                .observation(CHAT, CARD, TODAY, at, Mode::Archive { threshold: LIMIT })
                .unwrap()
                .is_none());
        }
        let mode = Mode::Archive {
            threshold: if turn == 24 || turn == 40 { 440 } else { LIMIT },
        };
        if let Some(plan) = store.observation(CHAT, CARD, TODAY, at, mode).unwrap() {
            let background = if plan.retained == 0 {
                json!([{"text":"用户长期收集纸做的蓝月亮。","refs":["u1.1"]}])
            } else {
                json!([{"text":"用户长期收集纸做的蓝月亮。","refs":["p1"]}])
            };
            batch(&store, &plan, json!([]), background);
        } else if let Some(plan) = store
            .observation(CHAT, CARD, TODAY, at, Mode::Incremental { through: None })
            .unwrap()
        {
            let entries = if plan.observed == 0 {
                json!([fact_entry(1, "纸月亮收藏", "我一直喜欢收集纸做的蓝月亮。", 4, 2)])
            } else {
                json!([])
            };
            batch(&store, &plan, entries, json!([]));
        }
        if turn == 5 || turn == 24 || turn == 40 {
            let checkpoint = store.checkpoint(CHAT, CARD).unwrap();
            assert_eq!(
                checkpoint.retained_start,
                match turn {
                    5 => 0,
                    24 => 18,
                    _ => 50,
                }
            );
            assert_eq!(store.count_entries(CARD).unwrap(), 1);
        }
    }
    let checkpoint = store.checkpoint(CHAT, CARD).unwrap();
    let recall = store
        .context(
            CARD,
            Some(CHAT),
            checkpoint.retained_start,
            TODAY,
            "你还记得纸做的蓝月亮吗？",
        )
        .unwrap();
    assert_eq!(recall.earlier_user_words[0], "我一直喜欢收集纸做的蓝月亮。");
    assert!(recall
        .recent_background
        .iter()
        .any(|line| line.contains("蓝月亮")));
    let tail = &turns[checkpoint.retained_start as usize..];
    for protocol in [
        ApiProtocol::OpenAiCompatible,
        ApiProtocol::Anthropic,
        ApiProtocol::Gemini,
    ] {
        let history = tail.len() - 1;
        assert_eq!(
            memory_prefix_hash(protocol, tail, "old output", history),
            memory_prefix_hash(
                protocol,
                tail,
                &serde_json::to_string(&recall).unwrap(),
                history
            )
        );
    }
}

#[test]
fn manual_impression_clear_cancellation_and_role_tombstone_win_over_in_flight_jobs() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "我一直喜欢冬天喝枫糖拿铁。", TODAY),
        10_100,
    );
    let observe = incremental(&store, CHAT, TODAY);
    let output = || {
        observe
            .input()
            .validate(
                &json!({
                    "entries":[fact_entry(1,"冬天的饮品","我一直喜欢冬天喝枫糖拿铁。",5,4)],"threads":[]
                })
                .to_string(),
            )
            .unwrap()
    };
    let request = crate::request_tasks::start();
    crate::request_tasks::cancel(request);
    assert!(store
        .commit_observation(&observe, output(), 10_200, Some(request))
        .is_err());
    assert!(
        store
            .commit_observation(&observe, output(), 10_200, None)
            .unwrap()
            .committed
    );
    assert!(
        !store
            .commit_observation(&observe, output(), 10_200, None)
            .unwrap()
            .committed
    );
    let pending = store.portrait(CARD, TODAY, true, true).unwrap().unwrap();
    let blank = pending.validate(r#"{"refs":[],"impression":""}"#).unwrap();
    assert_eq!(blank.impression.as_deref(), Some(""));
    store
        .set_impression(CARD, "我手动保留的那句。", 10_300)
        .unwrap();
    assert!(!store
        .commit_portrait(&pending, blank, 10_400, None)
        .unwrap());
    assert!(store.portrait(CARD, TODAY, true, true).unwrap().is_none());
    assert_eq!(
        store.vault(CARD, "月亮", TODAY).unwrap().summary,
        "我手动保留的那句。"
    );
    append(
        &store,
        CHAT,
        CARD,
        exchange(2, "我长期练习油画。", TODAY),
        20_100,
    );
    let observe = incremental(&store, CHAT, TODAY);
    store.clear_role(CARD, 20_200).unwrap();
    assert!(
        !store
            .commit_observation(&observe, observe.input().local(), 20_300, None)
            .unwrap()
            .committed
    );
    assert!(store
        .context(CARD, Some(CHAT), 4, TODAY, "你还记得枫糖拿铁吗？")
        .unwrap()
        .background_is_empty());
    store.delete_role(CARD).unwrap();
    assert!(store.ensure_role(CARD).is_err());
    assert_eq!(store.checkpoint(CHAT, CARD).unwrap().indexed_count, 0);
    assert_eq!(store.count_entries(CARD).unwrap(), 0);
}

#[test]
fn schema_v1_to_v4_upgrade_keeps_index_pins_and_manual_impression() {
    for version in 1..=4 {
        let fixture = Fixture::new();
        let connection = Connection::open(fixture.0.join("memory.sqlite3")).unwrap();
        connection
            .execute_batch(include_str!("../schema.sql"))
            .unwrap();
        connection.execute_batch("INSERT INTO role_memory(card_id,impression,manual_impression,migrated)
            VALUES('moon','我的手写印象。',1,1);
            INSERT INTO conversations(conversation_id,card_id,indexed_count,ready_count,last_message_id,retained_start)
            VALUES('legacy','moon',2,2,'m2',2);
            INSERT INTO chat_messages(conversation_id,position,message_id,is_user,starts_turn,content,image_count,recalled,
                sent_at_ms,local_date,searchable,terms)
            VALUES('legacy',0,'m1',1,1,'用户经常望着赤狐星云。',0,0,1760000000000,'2026-12-03','',''),
                  ('legacy',1,'m2',0,0,'确实会这样。',0,0,1760000000001,'2026-12-03','','');
            INSERT INTO observations(card_id,note_id,topic,content,normalized,terms,importance,pinned,created_at_ms,updated_at_ms)
            VALUES('moon','pin','tea','固定喝焙茶','固定喝焙茶','焙茶',5,1,65,67),
                  ('moon','fact','friend','用户的姐姐住在京都。','用户的姐姐住在京都','京都',4,0,70,71),
                  ('moon','fault','api','用户在吐槽模型 API 报错。','模型报错','模型',4,0,72,73),
                  ('moon','moment','rest','用户有点睡不着。','用户有点睡不着','睡不着',3,0,74,75);").unwrap();
        for (threshold, sql) in [
            (2, include_str!("../schema_v2.sql")),
            (3, include_str!("../schema_v3.sql")),
            (4, include_str!("../schema_v4.sql")),
        ] {
            if version >= threshold {
                connection.execute_batch(sql).unwrap();
            }
        }
        connection
            .pragma_update(None, "user_version", version)
            .unwrap();
        drop(connection);
        let store = fixture.open();
        let vault = store.vault(CARD, "月亮", TODAY).unwrap();
        assert_eq!(vault.summary, "我的手写印象。");
        assert_eq!(vault.entries.len(), 2, "v{version}");
        assert!(vault
            .entries
            .iter()
            .any(|note| note.id == "pin" && note.pinned && note.created_at_ms == 65));
        assert_eq!(store.checkpoint("legacy", CARD).unwrap().retained_start, 2);
        let recall = store.context(CARD, None, 0, TODAY, "赤狐星云").unwrap();
        assert_eq!(recall.earlier_user_words, ["用户经常望着赤狐星云。"]);
        let mut times = request(&store, "legacy", CARD, Vec::new());
        times.local_minutes = vec![Some(700), Some(701)];
        assert_eq!(
            store
                .sync_history(times, 20_000)
                .unwrap()
                .unwrap()
                .timed_count,
            2
        );
        let conn = store.connect(None).unwrap();
        assert_eq!(
            conn.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            super::super::SCHEMA_VERSION
        );
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name='observations'",
                [],
                |row| row.get::<_, u32>(0)
            )
            .unwrap(),
            0
        );
    }
}

#[test]
fn request_cancel_while_transaction_is_prepared_rolls_back_and_store_recovers() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store.ensure_role(CARD).unwrap();
    let request = crate::request_tasks::start();
    let result: super::super::store::DbResult<()> = store.write(Some(request), |tx| {
        tx.execute(
            "UPDATE role_memory SET impression='stale' WHERE card_id=?1",
            [CARD],
        )?;
        crate::request_tasks::cancel(request);
        Ok(())
    });
    assert!(result.is_err());
    assert!(store.vault(CARD, "月亮", TODAY).unwrap().summary.is_empty());
    store.set_impression(CARD, "still writable", 1).unwrap();
}

#[test]
fn withdrawn_message_cannot_return_after_history_reset_reconcile_or_archival() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let original = transcript(1, "我每年秋天收集麒麟座落叶。", "我记得。", TODAY);
    append(&store, CHAT, CARD, original.clone(), 10_100);
    let plan = incremental(&store, CHAT, TODAY);
    batch(
        &store,
        &plan,
        json!([fact_entry(1, "秋天的落叶", "我每年秋天收集麒麟座落叶。", 4, 3)]),
        json!([]),
    );
    let mut reset = request(&store, CHAT, CARD, original);
    reset.reset = true;
    reset.messages[0].recalled = true;
    assert!(store.sync_history(reset, 10_200).unwrap().is_some());
    assert!(store
        .vault(CARD, "月亮", TODAY)
        .unwrap()
        .entries
        .iter()
        .all(|note| !note.active));
    assert!(store
        .context(CARD, Some(CHAT), 2, TODAY, "麒麟座落叶")
        .unwrap()
        .background_is_empty());
    assert!(store
        .context(CARD, Some(CHAT), 0, TODAY, "这次聊天第一句话是什么？")
        .unwrap()
        .dialogue_quotes
        .is_some_and(|quotes| !serde_json::to_string(&quotes).unwrap().contains("麒麟座")));
    let stale = request(&store, CHAT, CARD, exchange(2, "过期的写入", TODAY));
    store.reconcile_conversations(&[]).unwrap();
    assert_eq!(store.checkpoint(CHAT, CARD).unwrap().indexed_count, 0);
    assert!(store.sync_history(stale, 10_300).unwrap().is_none());
    let recovered = store
        .sync_history(
            request(&store, CHAT, CARD, exchange(1, "新的开头", TODAY)),
            10_300
        )
        .unwrap()
        .unwrap();
    assert_eq!(recovered.indexed_count, 2);
    assert!(store.vault(CARD, "月亮", TODAY).unwrap().entries.iter().all(|note| !note.active));
}

#[test]
fn history_recovers_a_tombstone_and_rebinds_a_migrated_conversation() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let stale_at_zero = request(&store, CHAT, CARD, exchange(1, "过期的空起点", TODAY));
    append(&store, CHAT, CARD, exchange(1, "以前的历史", TODAY), 10_100);
    store.delete_conversation(CHAT, CARD).unwrap();
    assert!(store.sync_history(stale_at_zero, 10_200).unwrap().is_none());
    let empty = store.checkpoint(CHAT, CARD).unwrap();
    append(&store, CHAT, CARD, exchange(1, "清空后的历史", TODAY), 10_300);
    let restored = store.checkpoint(CHAT, CARD).unwrap();
    assert!(restored.history_version > empty.history_version);
    let queued = request(&store, CHAT, CARD, exchange(2, "旧角色的并发写入", TODAY));
    append(&store, CHAT, "migrated", exchange(1, "迁移后的历史", TODAY), 10_400);
    let rebound = store.checkpoint(CHAT, "migrated").unwrap();
    assert_eq!(rebound.indexed_count, 2);
    assert!(rebound.history_version > restored.history_version);
    assert!(store.sync_history(queued, 10_500).unwrap().is_none());
    assert_eq!(store.checkpoint(CHAT, CARD).unwrap().indexed_count, 0);
    assert_eq!(store.checkpoint(CHAT, "migrated").unwrap(), rebound);
}

#[test]
fn explicit_forget_and_removed_background_cannot_be_recreated_by_stale_observation() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let mut contents = vec![];
    for turn in 1..=24 {
        let text = match turn {
            1 => "我最喜欢在炉边喝焙茶。",
            2 => "我周末会做手工拼布。",
            _ => "晚安。",
        };
        contents.extend(exchange(turn, text, TODAY));
    }
    append(&store, CHAT, CARD, contents, 240_100);
    let plan = store
        .observation(CHAT, CARD, TODAY, 242_000, Mode::Archive { threshold: 240 })
        .unwrap()
        .unwrap();
    batch(
        &store,
        &plan,
        json!([fact_entry(1, "炉边焙茶", "我最喜欢在炉边喝焙茶。", 5, 3)]),
        json!([{"text":"在炉边喝焙茶是用户的偏好","refs":["u1.1"]},{"text":"用户周末会做手工拼布","refs":["u3.1"]}]),
    );
    let view = store.vault(CARD, "月亮", TODAY).unwrap();
    assert_eq!(view.recent_background.len(), 2);
    append(
        &store,
        CHAT,
        CARD,
        exchange(25, "我喜欢傍晚在山坡看飞鸟。", TODAY),
        250_100,
    );
    let stale = incremental(&store, CHAT, TODAY);
    let background = view
        .recent_background
        .iter()
        .find(|bg| bg.text.contains("手工拼布"))
        .unwrap();
    store
        .remove_background(CARD, CHAT, &background.id, 250_200)
        .unwrap();
    assert!(
        !store
            .commit_observation(&stale, stale.input().local(), 250_300, None)
            .unwrap()
            .committed
    );

    let forget = super::super::ForgetTarget::from_request("请忘记炉边焙茶").unwrap();
    assert!(forget.authorizes("炉边焙茶") && !forget.authorizes("手工拼布"));
    assert!(store.forget(CARD, &forget, TODAY, 250_400, None).unwrap());
    let context = store
        .context(CARD, Some(CHAT), 32, TODAY, "你还记得炉边喝焙茶吗？")
        .unwrap();
    assert!(context.background_is_empty(), "{context:?}");
    assert_eq!(
        store.vault(CARD, "月亮", TODAY).unwrap().entries[0].activation,
        MemoryActivation::Archived
    );
}
