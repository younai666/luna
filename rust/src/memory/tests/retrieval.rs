use super::*;

#[test]
fn suggestions_keep_ranked_pins_and_reserve_two_slots_for_fts() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-01";
    let matches = [
        "用户练冬泳时习惯带保温杯。",
        "用户的冬泳泳帽是蓝色的。",
        "用户休息日喜欢去西湾冬泳。",
        "用户跟朋友一起参加冬泳活动。",
    ];
    for text in matches {
        store
            .save_note(CARD, None, text, 2, false, today, 100)
            .unwrap();
    }
    let pinned = [
        "用户偏好绿色的帆布包。",
        "用户喜欢在书店买手账。",
        "用户习惯戴银色手表。",
        "用户收藏旧公交票。",
        "用户喜欢清晨逛菜市场。",
    ];
    for (i, text) in pinned.iter().enumerate() {
        let importance = if i == 0 { 5 } else { 3 };
        store
            .save_note(CARD, None, text, importance, true, today, 200 + i as i64)
            .unwrap();
        if i == 1 {
            let recall = store.context(CARD, None, 0, today, "冬泳").unwrap();
            assert_eq!(recall.observations.len(), MAX_RECALL);
            assert_eq!(recall.observations[..2], pinned[..2]);
            assert!(recall.observations[2..]
                .iter()
                .all(|text| matches.contains(&text.as_str())));
        }
    }
    let recall = store.context(CARD, None, 0, today, "冬泳").unwrap();
    assert_eq!(recall.observations.len(), MAX_RECALL);
    assert_eq!(recall.observations[..3], [pinned[0], pinned[4], pinned[3]]);
    assert!(recall.observations[3..]
        .iter()
        .all(|text| matches.contains(&text.as_str())));
    let no_terms = store.context(CARD, None, 0, today, "嗯").unwrap();
    assert_eq!(no_terms.observations.len(), MAX_RECALL);
    assert!(no_terms
        .observations
        .iter()
        .all(|text| pinned.contains(&text.as_str())));
    let explicit = store
        .context(CARD, None, 0, today, "你还记得冬泳吗？")
        .unwrap();
    assert_eq!(explicit.observations.len(), matches.len());
    assert!(explicit
        .observations
        .iter()
        .all(|text| matches.contains(&text.as_str())));
}

#[test]
fn short_quotes_keep_names_and_stage_directions_without_turning_them_into_facts() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let tin = "My sister Bea gave me a yellow tin with a blue latch for spare buttons. I call it Second because it clicks twice.";
    let scene = "Let's rehearse. Pretend you're my first customer and your chain skips in third gear.";
    let messages = [exchange(1, tin, EARLIER), exchange(2, scene, EARLIER)].concat();
    append(&store, CHAT, CARD, messages, 30000);
    for (query, expected) in [
        ("I found a loose brass button under the counter. Where would you put it?", tin),
        ("Did anyone bring in a bike with a slipping chain?", scene),
    ] {
        let ctx = store.context(CARD, Some(CHAT), 4, TODAY, query).unwrap();
        assert!(ctx.observations.is_empty());
        assert_eq!(ctx.earlier_user_words, [expected]);
    }
    assert!(!super::super::input::grounded("button", &["buttons"]));
}

#[test]
fn a_pinned_fts_duplicate_still_leaves_room_for_archived_evidence() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-01";
    let pinned = "用户冬泳前喜欢喝热咖啡。";
    store
        .save_note(CARD, None, pinned, 5, true, today, 100)
        .unwrap();
    for i in 0..MAX_RECALL {
        let text = format!("用户常在第{i}个书架找漫画。");
        store
            .save_note(CARD, None, &text, 3, true, today, 101 + i as i64)
            .unwrap();
    }
    let source = "我最近在西湾练冬泳。";
    append(&store, CHAT, CARD, exchange(1, source, today), 100_000);
    let recall = store.context(CARD, Some(CHAT), 2, today, "冬泳").unwrap();
    assert_eq!(recall.observations.len(), 3);
    assert_eq!(recall.observations[0], pinned);
    assert_eq!(recall.earlier_user_words, [source]);
}

#[test]
fn recent_user_messages_resolve_followups_and_prune_weak_fts_matches() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-01";
    let glass = "用户收藏月球风化玻璃样本，来自静海。";
    let noise = "用户在海边收集风化岩石。";
    let baskets = "用户周末会练习竹编篮子。";
    for note in [glass, noise, baskets] {
        store
            .save_note(CARD, None, note, 3, false, today, 100)
            .unwrap();
    }

    let lookup = |messages: &[&str]| {
        store
            .context_for_query(
                CARD,
                Some(CHAT),
                0,
                today,
                &RecallQuery::new(false, messages.iter().map(|text| (*text, None))),
                None,
            )
            .unwrap()
            .observations
    };
    assert!(lookup(&["它呢？"]).is_empty());
    assert_eq!(lookup(&["它呢？", "嗯", "好", "月球风化玻璃样本"]), [glass]);
    assert_eq!(lookup(&["月球风化玻璃样本", "竹编篮子"]), [glass]);
    assert_eq!(lookup(&["竹编篮子", "嗯", "月球风化玻璃样本"]), [baskets]);
    assert!(!lookup(&["月球风化玻璃样本"]).contains(&noise.to_owned()));
}

#[test]
fn long_and_overnight_gaps_stop_old_fts_anchors_but_allow_explicit_recall() {
    use crate::chat_time::parse_message_time;
    use crate::memory::asks_about_chat;

    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-02";
    let note = "用户收藏月球风化玻璃样本，来自静海。";
    store
        .save_note(CARD, None, note, 3, false, today, 100)
        .unwrap();
    let lookup = |text, current, previous| {
        let query = RecallQuery::new(
            asks_about_chat(text),
            [
                (text, parse_message_time(Some(current))),
                ("月球风化玻璃样本", parse_message_time(previous)),
            ],
        );
        store
            .context_for_query(CARD, Some(CHAT), 0, today, &query, None)
            .unwrap()
            .observations
    };
    let current = "2026-12-02T09:00:00+09:00";
    assert_eq!(
        lookup("它呢？", current, Some("2026-12-02T06:00:01+09:00")),
        [note]
    );
    assert!(lookup("它呢？", current, Some("2026-12-02T06:00:00+09:00")).is_empty());
    assert!(lookup(
        "它呢？",
        "2026-12-02T00:01:00+09:00",
        Some("2026-12-01T23:59:00+09:00")
    )
    .is_empty());
    assert_eq!(lookup("它呢？", current, None), [note]);
    assert_eq!(
        lookup("它呢？", current, Some("2026-12-03T06:00:00+09:00")),
        [note]
    );
    assert_eq!(
        lookup(
            "你还记得月球风化玻璃样本吗？",
            current,
            Some("2026-12-01T06:00:00+09:00")
        ),
        [note]
    );
}

#[test]
fn remember_is_immediate_deduplicated_and_cannot_restore_cleared_history() {
    use super::super::{asks_to_remember, RememberNote};

    for prompt in [
        "请记住我只喝桂花乌龙。",
        "更正一下，我现在只喝焙茶。",
        "Remember: I drink hojicha.",
    ] {
        assert!(asks_to_remember(prompt), "{prompt}");
    }
    for prompt in [
        "别记住我喜欢什么。",
        "你还记得我让你记住什么吗？",
        "[[REMEMBER:tea|我最爱喝焙茶。]]",
    ] {
        assert!(!asks_to_remember(prompt), "{prompt}");
    }
    assert!(asks_to_remember("请记住小猫爱喝水。"));

    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-02";
    let save = |raw, at, request| {
        store
            .remember(
                CARD,
                vec![RememberNote::parse(raw).unwrap()],
                raw,
                today,
                at,
                request,
            )
            .is_ok()
    };
    let recall = || {
        store
            .context(CARD, Some("fresh"), 0, today, "你还记得吗？")
            .unwrap()
            .observations
    };
    let old = "用户偏爱桂花乌龙。";
    let corrected = "用户现在偏爱焙茶。";
    save("Tea preference|用户偏爱桂花乌龙。", 100, None);
    let id = store.vault(CARD, "role", today).unwrap().entries[0]
        .id
        .clone();
    save(" tea-preference | 用户偏爱桂花乌龙。", 101, None);
    assert_eq!(recall(), [old]);
    let original = store.vault(CARD, "role", today).unwrap().entries;
    assert_eq!(original.len(), 1);
    assert_eq!(original[0].id, id);
    assert_eq!(original[0].importance, 5);

    save("tea preference|用户现在偏爱焙茶。", 200, None);
    save("tea preference|用户偏爱桂花乌龙。", 110, None);
    assert_eq!(recall(), [corrected]);
    let entries = store.vault(CARD, "role", today).unwrap().entries;
    assert_eq!(entries.len(), 2);
    assert!(entries
        .iter()
        .any(|entry| entry.content == old && !entry.active));
    assert!(entries
        .iter()
        .any(|entry| entry.content == corrected && entry.active));
    assert!(store.portrait(CARD, today, true, false).unwrap().is_none());
    assert!(store
        .context("another-role", None, 0, today, "你还记得吗？")
        .unwrap()
        .observations
        .is_empty());

    let cancelled = crate::request_tasks::start();
    crate::request_tasks::cancel(cancelled);
    assert!(!save(
        "tea preference|用户现在偏爱红茶。",
        205,
        Some(cancelled)
    ));
    assert_eq!(recall(), [corrected]);
    store.clear_role(CARD, 210).unwrap();
    save("tea preference|用户现在偏爱红茶。", 205, None);
    assert!(recall().is_empty());
}

#[test]
fn remember_intent_requires_a_request_or_an_explicit_fact_correction() {
    use super::super::asks_to_remember;

    for text in [
        "记住小猫爱喝水。",
        "请你记下来：我每周三练琴。",
        "把我的饮茶偏好记下来。",
        "麻烦你记一下，我周末一般起得很晚。",
        "更正一下，我现在只喝焙茶。",
        "Remember: I drink hojicha.",
        "Please remember that I drink hojicha.",
    ] {
        assert!(asks_to_remember(text), "{text}");
    }
    for text in [
        "你居然还记住我的口味啦 宝宝",
        "我会记住今天的",
        "记住了这次的经历",
        "记住这句话真的好难",
        "记住这件事不容易",
        "记住了吗",
        "你刚才说错了吧，查一下 Flutter 最新版本。",
        "我说错了，是东京，帮我查一下东京天气。",
        "更正一下，我看错了，搜一下八股鱼。",
        "更正一下，我说的是 Flutter。",
        "我下次更正一下",
        "如果我让你记住呢",
        "I meant Flutter",
        "I was wrong.",
        "That song helps me remember this summer.",
        "Remember me",
        "Do you remember that?",
        "请记住我喜欢咖啡，但不要保存。",
        "请不要记住这个。",
    ] {
        assert!(!asks_to_remember(text), "{text}");
    }
}

#[test]
fn explicit_memory_recalls_a_bare_value_by_the_users_attribute_words() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-02";
    store
        .remember(
            CARD,
            vec![super::super::RememberNote::parse("最喜欢的虚构鸟类|Lapis Railbird").unwrap()],
            "Please remember this about me: my favorite fictional bird is the Lapis Railbird.",
            today,
            100,
            None,
        )
        .unwrap();
    let recalled = store
        .context(
            CARD,
            Some("fresh"),
            0,
            today,
            "What is my favorite fictional bird?",
        )
        .unwrap();
    assert_eq!(recalled.observations, ["Lapis Railbird"]);
}

#[test]
fn dialogue_positions_use_exact_local_windows_then_fall_back() {
    use crate::chat_time::parse_message_time;

    let fixture = Fixture::new();
    let store = fixture.open();
    let message = |id: &str, text: &str, when: &str, is_user, recalled| {
        use chrono::Timelike;
        let at = parse_message_time(Some(when)).unwrap();
        MemoryHistoryMessageDto {
            id: id.into(),
            content: text.into(),
            is_user,
            recalled,
            images: 0,
            sent_at_ms: at.timestamp_millis(),
            local_date: at.date_naive().to_string(),
            local_minute: Some(at.hour() * 60 + at.minute()),
            sticker_sha256: None,
            reply_to_message_id: None,
            call_id: None,
        }
    };
    let write = |chat, card, messages: Vec<MemoryHistoryMessageDto>| {
        store
            .sync_history(request(&store, chat, card, messages), 123)
            .unwrap()
            .unwrap();
    };
    write(
        "yesterday",
        CARD,
        vec![
            message(
                "outside",
                "晨雾过河了。",
                "2026-12-01T09:20:00+09:00",
                true,
                false,
            ),
            message(
                "recall",
                "这条撤回了。",
                "2026-12-01T13:00:00+09:00",
                true,
                true,
            ),
            message(
                "opening",
                "纸月亮掉进水里了吗？",
                "2026-12-01T13:01:00+09:00",
                true,
                false,
            ),
            message(
                "reply",
                "它漂到西边的石桥了。",
                "2026-12-01T13:02:00+09:00",
                false,
                false,
            ),
            message(
                "closing",
                "我在桥头等天晴。",
                "2026-12-01T15:10:00+09:00",
                true,
                false,
            ),
        ],
    );
    write(
        "other-role",
        "other",
        vec![message(
            "private",
            "另一个角色的秘密。",
            "2026-12-01T16:00:00+09:00",
            true,
            false,
        )],
    );
    write(
        "deleted",
        CARD,
        vec![message(
            "deleted",
            "已删除会话。",
            "2026-12-01T17:00:00+09:00",
            true,
            false,
        )],
    );
    store.delete_conversation("deleted", CARD).unwrap();
    let today = "2026-12-02";
    let context = |question: &str| {
        let query = RecallQuery::new(
            true,
            [(
                question,
                parse_message_time(Some("2026-12-02T12:02:00-06:00")),
            )],
        );
        let result = store
            .context_for_query(CARD, Some("fresh"), 0, today, &query, None)
            .unwrap();
        serde_json::to_value(result.dialogue_quotes).unwrap()
    };
    let opening = context("那我昨天下午那个聊天，第一句话是什么？");
    assert_eq!(opening["scope"], "requested");
    assert_eq!(
        opening["lines"],
        json!([{"position":"first","at":"2026-12-01 13:01","speaker":"user","text":"纸月亮掉进水里了吗？"}])
    );
    let both =
        context("What was the first message and last message of our chat yesterday afternoon?");
    assert_eq!(both["lines"].as_array().unwrap().len(), 2);
    assert_eq!(both["lines"][1]["text"], "我在桥头等天晴。");
    let late = context("昨天晚上那段聊天第一句话是什么？");
    assert_eq!(late["scope"], "same_day");
    assert_eq!(late["lines"][0]["text"], "晨雾过河了。");
    let recent = context("前天中午的对话最后一句是什么？");
    assert_eq!(recent["scope"], "recent_conversation");
    assert_eq!(recent["lines"][0]["text"], "我在桥头等天晴。");
    assert_eq!(
        context("上次最后聊了什么？")["lines"][0]["text"],
        "我在桥头等天晴。"
    );

    let after_opening = parse_message_time(Some("2026-12-01T13:01:00+09:00"))
        .unwrap()
        .timestamp_millis();
    store.clear_role(CARD, after_opening).unwrap();
    let after_clear = context("昨天下午聊天第一句话是什么？");
    assert_eq!(after_clear["lines"][0]["text"], "它漂到西边的石桥了。");
    assert_eq!(after_clear["lines"][0]["speaker"], "assistant");
}

#[test]
fn edited_impression_keeps_its_last_sentence_through_recall() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-01";
    let ending = "。最后的角色设定🪐。";
    let impression = "月".repeat(IMPRESSION_LIMIT - ending.chars().count()) + ending;
    store.set_impression(CARD, &impression, 10).unwrap();
    assert!(store
        .set_impression(CARD, &(impression.clone() + "🪐"), 11)
        .is_err());
    let recalled = store.context(CARD, None, 0, today, "嗯").unwrap();
    assert_eq!(recalled.impression, impression);
    assert_eq!(
        store.vault(CARD, "Moon", today).unwrap().impression_limit as usize,
        IMPRESSION_LIMIT
    );
}

#[test]
fn manual_archive_is_reversible_and_keeps_retired_versions_out_of_recall() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-01";
    let note = "用户练习制作月球玻璃标本。";
    let replacement = "用户练习修复月球玻璃标本。";
    store
        .save_note(CARD, None, note, 4, true, today, 100)
        .unwrap();
    let entry = || {
        store
            .vault(CARD, "Moon", today)
            .unwrap()
            .entries
            .into_iter()
            .find(|entry| entry.active)
            .unwrap()
    };
    let first = entry();
    store
        .set_note_archived(CARD, &first.id, true, today, 101)
        .unwrap();
    assert!(!entry().pinned);
    assert_eq!(entry().activation, MemoryActivation::Archived);
    assert!(store
        .context(CARD, None, 0, today, "月球玻璃标本")
        .unwrap()
        .background_is_empty());
    store
        .save_note(CARD, Some(&first.id), replacement, 4, false, today, 102)
        .unwrap();
    let second = entry();
    assert_eq!(second.activation, MemoryActivation::Archived);
    assert_eq!(first.id, second.id);
    store
        .set_note_archived(CARD, &second.id, false, today, 104)
        .unwrap();
    assert_eq!(entry().activation, MemoryActivation::Active);
    assert_eq!(
        store
            .context(CARD, None, 0, today, "月球玻璃标本")
            .unwrap()
            .observations,
        [replacement]
    );
    store
        .set_note_archived(CARD, &second.id, true, today, 105)
        .unwrap();
    store.pin(CARD, &second.id, today, 106).unwrap();
    assert!(entry().pinned);
    assert_eq!(entry().activation, MemoryActivation::Active);
}

#[test]
fn legacy_migration_ignores_unsafe_rows_and_preserves_pins_and_raw_files() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let folder = fixture.0.join("memories");
    fs::create_dir(&folder).unwrap();
    let bytes = json!({"summary":"fake old concatenated summary","entries":[
        {"id":"bad1","content":"What did you almost call me?"},
        {"id":"bad2","content":"用户：Send only the code"},
        {"id":"bad3","content":"Would Saturday work for you"},
        {"id":"bad4","content":"用户询问周六是否可以"},
        {"id":"old","content":"用户家住旧港!","updated_at_ms":30},
        {"id":"star","content":"用户家住旧港。","pinned":true,"created_at_ms":20,"updated_at_ms":21}
    ]})
    .to_string();
    let old = folder.join("moon.json");
    fs::write(&old, &bytes).unwrap();
    let vault = store.vault(CARD, "Moon", "2026-12-01").unwrap();
    assert!(vault.summary.is_empty());
    assert_eq!(vault.entries.len(), 1);
    assert_eq!(vault.entries[0].id, "star");
    assert!(vault.entries[0].pinned);
    assert_eq!(vault.entries[0].created_at_ms, 20);
    assert_eq!(fs::read_to_string(&old).unwrap(), bytes);
    assert_eq!(
        fixture
            .open()
            .vault(CARD, "Moon", "2026-12-01")
            .unwrap()
            .entries,
        vault.entries
    );
    let broken = folder.join("broken.json");
    fs::write(&broken, [0xff, 0x12]).unwrap();
    assert!(store
        .vault("broken", "Broken", "2026-12-01")
        .unwrap()
        .entries
        .is_empty());
    assert!(fs::read_dir(&folder)
        .unwrap()
        .filter_map(Result::ok)
        .any(|file| file
            .file_name()
            .to_string_lossy()
            .starts_with("broken.json.corrupt-")));
}

#[test]
fn a_history_replacement_rejects_old_index_work_even_when_ids_are_reused() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-01";
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "I live in York.", today),
        15_000,
    );
    let queued = request(&store, CHAT, CARD, exchange(2, "I work in York.", today));
    let mut restored = request(&store, CHAT, CARD, exchange(1, "I live in Osaka.", today));
    restored.reset = true;
    restored.messages[1].sent_at_ms += 10;
    let checkpoint = store.sync_history(restored, 16_000).unwrap().unwrap();
    assert_eq!(checkpoint.last_message_id, queued.expected_last_id);
    assert_eq!(checkpoint.indexed_count, queued.expected_count);
    assert_eq!(checkpoint.last_sent_at_ms, 10_011);
    assert!(store.sync_history(queued, 17_000).unwrap().is_none());
}
