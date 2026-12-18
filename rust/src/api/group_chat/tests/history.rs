use super::*;

#[test]
fn group_history_remaps_roles_and_preserves_the_static_wire_prefix() {
    let _identity = crate::api::provider_config::STATE_TEST_LOCK.lock().unwrap();
    let (card, mut group, mut speaker) = prompt_fixture();
    group.effective_user_name = "远舟".into();
    let mut sticker = message("sticker", Some("card_2"), "群友2", "");
    sticker.sticker_id = Some("img".into());
    sticker.sticker_desc = Some("偷笑的小猫".into());
    let own = message(
        "own",
        Some("card_0"),
        "晚晚",
        "<think>隐私推理</think>我到港边了。\n[[STICKER:海鸥]]\n[[REMEMBER:隐私记忆]]",
    );
    let user = message("latest", None, "我", "那我也去");
    let rows = [
        message("old", None, "我", "明天见"),
        message(
            "other",
            Some("card_1"),
            "群友1",
            "<thinking>朋友秘密</thinking>好",
        ),
        own,
        sticker,
        user.clone(),
    ];
    let make = |group: &GroupDetailsDto, speaker: &GroupSpeakerPlanDto, now, sticker_allowed, memory| {
        formatter::format(
            &card,
            group,
            &rows,
            formatter::Current {
                speaker,
                search_user_id: Some(&user.message_id),
                local_offset_minutes: user.local_offset_minutes,
                is_system_event: false,
                quoted: None, after: &[],
                now,
                live: None,
                condition: if sticker_allowed { drowsy() } else { CharacterCondition::default() },
                sticker_allowed,
                sticker_labels: &["惊讶".into(), "偷笑".into()],
                sticker_requested: sticker_allowed,
                image: Some(if sticker_allowed { formatter::ImagePermission::Requested } else { formatter::ImagePermission::Blocked }),
                recall_allowed: false,
                photos: vec![],
                bubbles: 2,
                memory,
                recent_threads: &[],
                addressed_card_ids: &[],
                merged_user_message_ids: &[],
                away_members: &[],
                interrupted_mid_wave: false,
                self_followup: false,
            },
        )
    };
    let first = make(&group, &speaker, user.sent_at_ms, true, Default::default());
    group.members.reverse();
    group.group.updated_at_ms += 1_000;
    group.members[0].last_spoke_at_ms = Some(9_000);
    speaker.intent = "不同的瞬态意图".into();
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    store.ensure_role("card_0").unwrap();
    let memory = store.write_with(|db| {
        seed(db)?;
        db.execute_batch("INSERT INTO group_lore VALUES('group_test','l1','周五的旧地图成为接头暗号',3);
           INSERT INTO group_member_relations VALUES('group_test','card_0','card_1','接梗快，会给台阶',3);
           INSERT INTO group_member_relations VALUES('group_test','card_1','card_0','别人的视角',3);
           INSERT INTO group_member_relations VALUES('group_test','card_0','ex_member','已离群的印象',3);")?;
        db.execute("INSERT INTO memories(card_id,note_id,kind,origin,topic,content,normalized,terms,importance,
               strength_on,evidence_on,created_at_ms,updated_at_ms,source_at_ms,source_scope)
           VALUES('card_0','m1',0,0,'赤狐星云','用户喜欢看赤狐星云。','用户喜欢看赤狐星云',
               ?1,4,'2026-12-08','2026-12-08',1,1,1,'group:group_test')",
            [crate::memory::terms::index(&["用户喜欢看赤狐星云。", "赤狐星云"])])?;
        let query = crate::memory::RecallQuery::new(false, [("赤狐星云", None)]);
        storage::social_context(db, "group_test", "card_0", "2026-12-08", &query)
    }).unwrap();
    let next = make(&group, &speaker, user.sent_at_ms + 71_000, false, memory);
    assert_eq!(first.system.as_bytes(), next.system.as_bytes());
    assert!(first.system.contains("<image_gen>"));
    assert!(first.tail.contains("\"image_requested\":true"));
    assert!(next.tail.contains("\"image_allowed\":false"));
    assert!(first.tail.contains("\"sticker_labels\":[\"惊讶\",\"偷笑\"]"));
    assert!(!first.system.contains("惊讶") && !next.tail.contains("sticker_labels"));
    assert!(first.tail.contains("\"sticker_requested\":true"));
    assert!(!first.system.contains("sticker_requested\":true") && !next.tail.contains("sticker_requested"));
    assert_ne!(first.tail, next.tail);
    assert!(next.tail.contains("周五的旧地图成为接头暗号"));
    assert!(next.tail.contains("接梗快，会给台阶"));
    assert!(next.tail.contains("用户喜欢看赤狐星云"));
    assert!(next.tail.contains("远舟") && !next.system.contains("远舟"));
    assert!(!next.tail.contains("别人的视角") && !next.tail.contains("已离群的印象"));
    assert_eq!(first.turns, next.turns);
    assert_eq!(
        first
            .turns
            .iter()
            .map(|turn| turn.role.as_str())
            .collect::<Vec<_>>(),
        ["user", "assistant", "user"]
    );
    assert!(first.turns[0].content.contains("| 我]: 明天见"));
    assert!(first.turns[0].content.contains("| 群友1]: 好"));
    assert_eq!(first.turns[1].content, "我到港边了。");
    assert!(first.turns[2]
        .content
        .contains("| 群友2]: [表情包: 偷笑的小猫]"));
    assert!(first
        .turns
        .iter()
        .all(|turn| turn.images.is_empty() && !turn.content.contains("隐私")));
    assert!(first.system.find("修复旧地图").unwrap() < first.system.find("周五见").unwrap());
    assert!(!first.system.contains("私有备注") && !first.system.contains("2026-12-08"));
    assert!(!first.system.contains(&"很长".repeat(22)));
    assert!(first.system.contains("[[WEB_SEARCH:"));
    assert!(first.system.contains("每个实际换行单独发一条气泡"));
    let grounded = crate::api::chat_completion::update_runtime_context(Some(&next.tail), |context| {
        context.insert("search_results".into(), "公开索引证据".into());
    });
    for protocol in [ApiProtocol::OpenAiCompatible, ApiProtocol::Anthropic, ApiProtocol::Gemini] {
        assert_eq!(
            group_wire_prefix(protocol, &first.system, &first.turns, &first.tail),
            group_wire_prefix(protocol, &next.system, &next.turns, &next.tail),
        );
        assert_eq!(
            group_wire_prefix(protocol, &next.system, &next.turns, &next.tail),
            group_wire_prefix(protocol, &next.system, &next.turns, &grounded),
        );
    }
    assert!(grounded.contains("公开索引证据") && grounded.contains("周五的旧地图"));
    let next_trigger = formatter::format(
        &card,
        &group,
        &rows[..3],
        formatter::Current {
            speaker: &speaker,
            search_user_id: None,
            local_offset_minutes: user.local_offset_minutes,
            is_system_event: false,
            quoted: None, after: &[],
            now: user.sent_at_ms,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
            sticker_labels: &[],
            sticker_requested: false,
            image: None,
            recall_allowed: false,
            photos: vec![],
            bubbles: 1,
            memory: Default::default(),
            recent_threads: &[],
            addressed_card_ids: &[],
            merged_user_message_ids: &[],
            away_members: &[],
            interrupted_mid_wave: false,
            self_followup: false,
        },
    );
    assert_eq!(next_trigger.turns.last().unwrap().role, "user");
    assert_eq!(next_trigger.turns[1].role, "assistant");
    assert!(!next_trigger.system.contains("<image_gen>"));
}

#[test]
fn retained_group_window_preserves_wire_prefix_and_does_not_change_pagination() {
    let _identity = crate::api::provider_config::STATE_TEST_LOCK.lock().unwrap();
    let (card, group, speaker) = prompt_fixture();
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let id = "group_test";
    store.write_with(|db| {
        seed(db)?;
        for position in 1..=80 {
            let row = message(
                &format!("line_{position}"),
                (position % 2 == 0).then_some("card_0"),
                "晚晚",
                &format!("路线话题 {position}"),
            );
            storage::insert(db, id, "window", row)?;
        }
        db.execute(
            "UPDATE chat_groups SET retained_position=21,recent_threads=?2 WHERE group_id=?1",
            rusqlite::params![id, r#"[{"text":"旧渡口说好等晚晚认路。","message_ids":["line_1"]}]"#],
        )?;
        Ok(())
    }).unwrap();
    let prompt = |latest| store.read_with(|db| {
        let tx = db.unchecked_transaction()?;
        let window = storage::prompt_window(&tx, id)?;
        assert_eq!(window.messages[0].position, 21);
        assert!(window.messages.len() > 48);
        let oldest = storage::page(&tx, id, Some(21), 200)?;
        assert_eq!((oldest[0].position, oldest.len()), (1, 20));
        Ok(formatter::format(&card, &group, &window.messages, formatter::Current {
            speaker: &speaker,
            search_user_id: Some(latest),
            local_offset_minutes: 540,
            is_system_event: false,
            quoted: None, after: &[],
            now: 1_796_663_400_000,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
            sticker_labels: &[],
            sticker_requested: false,
            image: None,
            recall_allowed: false,
            photos: vec![],
            bubbles: 1,
            memory: Default::default(),
            recent_threads: &window.recent_threads,
            addressed_card_ids: &[],
            merged_user_message_ids: &[],
            away_members: &[],
            interrupted_mid_wave: false,
            self_followup: false,
        }))
    }).unwrap();

    let first = prompt("line_79");
    store.write_with(|db| {
        storage::insert(db, id, "window", message("line_81", None, "我", "那晚上见吧。"))?;
        Ok(())
    }).unwrap();
    let next = prompt("line_81");
    assert_eq!(first.turns.len(), next.turns.len());
    assert_eq!(first.turns[0].role, "user");
    assert!(first.turns[0].content.ends_with("路线话题 21"));
    assert_eq!(next.search_turns.last().unwrap().content, "那晚上见吧。");
    assert!(next.tail.contains(r#""recent_threads":["旧渡口说好等晚晚认路。"]"#));
    assert!(!next.system.contains("旧渡口"));
    for protocol in [ApiProtocol::OpenAiCompatible, ApiProtocol::Anthropic, ApiProtocol::Gemini] {
        assert_eq!(
            group_wire_prefix(protocol, &first.system, &first.turns, &first.tail),
            group_wire_prefix(protocol, &next.system, &next.turns, &next.tail),
            "{protocol:?}"
        );
    }
    store.write_with(|db| {
        storage::clear(db, id, false)?;
        let window = storage::prompt_window(db, id)?;
        assert!(window.messages.is_empty() && window.recent_threads.is_empty());
        assert_eq!(db.query_row(
            "SELECT retained_position FROM chat_groups WHERE group_id=?1", [id], |row| row.get::<_, i64>(0),
        )?, 0);
        Ok(())
    }).unwrap();
}

#[test]
fn oversized_group_window_uses_a_shared_human_start_and_scopes_prompt_evidence() {
    let (mut card, group, speaker) = prompt_fixture();
    let long = "连续话题".repeat(400);
    let rows: Vec<_> = (1..=14).map(|index| {
        let sender = (index % 3 != 0).then_some(if index % 2 == 0 { "card_0" } else { "card_1" });
        message(&format!("row_{index}"), sender, "成员", &format!("消息 {index} {long}"))
    }).collect();
    for card_id in ["card_0", "card_1"] {
        card.id = card_id.to_owned();
        let prompt = formatter::format(&card, &group, &rows, formatter::Current {
            speaker: &speaker,
            search_user_id: Some("row_12"),
            local_offset_minutes: 540,
            is_system_event: false,
            quoted: Some(&rows[5]), after: &[],
            now: 1_796_663_400_000,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
            sticker_labels: &[],
            sticker_requested: false,
            image: None,
            recall_allowed: false,
            photos: vec![],
            bubbles: 1,
            memory: Default::default(),
            recent_threads: &[],
            addressed_card_ids: &[],
            merged_user_message_ids: &[],
            away_members: &[],
            interrupted_mid_wave: false,
            self_followup: false,
        });
        assert_eq!(prompt.turns[0].role, "user");
        assert!(prompt.turns[0].content.contains("消息 9 "));
        assert!(prompt.turns.iter().all(|turn| !turn.content.contains("消息 8 ")));
        assert_eq!(
            prompt.quote_ids, ["row_14", "row_13", "row_12", "row_11", "row_10", "row_6"],
        );
        assert_eq!(prompt.search_turns.len(), 2);
        assert!(prompt.search_turns[0].content.starts_with("消息 9 "));
        assert!(prompt.search_turns[1].content.starts_with("消息 12 "));
        assert!(prompt.turns.iter().map(|turn| turn.content.len()).sum::<usize>() <= 36_000);
    }
}

#[test]
fn group_history_preserves_a_cold_start_wave_for_each_speaker() {
    let rows = [
        message("first", Some("card_0"), "晚晚", "我先把群里灯打开。"),
        message("peer", Some("card_1"), "群友1", "我给你把灯调暗。"),
        message("user", None, "我", "晚上好"),
    ];
    for card in ["card_0", "card_1"] {
        let wave = formatter::history(card, &rows[..2]);
        let later = formatter::history(card, &rows);
        assert_eq!(wave[0].role, "user");
        assert!(wave[0].content.starts_with("群聊正在进行。"));
        let wire = wave.into_iter().map(|turn| turn.content).collect::<Vec<_>>().join("\n");
        assert!(wire.contains("我先把群里灯打开。") && wire.contains("我给你把灯调暗。"));
        assert_eq!(later[..2], formatter::history(card, &rows[..2])[..2]);
    }
}
