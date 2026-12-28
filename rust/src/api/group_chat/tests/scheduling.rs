use super::*;

#[tokio::test]
async fn ten_person_daily_and_hot_turns_are_ranked_and_capped() {
    let members = members();
    let daily = message("daily", None, "我", "我下班之后想做饭");
    let mut saw_single = false;
    let mut saw_pair = false;
    for n in 0..40 {
        let id = format!("turn_{n}");
        let selection = select(
            &id,
            &daily,
            None,
            &members,
            800,
            1,
            |_| CharacterCondition::default(),
            |i| i != 0,
        );
        let candidate_payload: serde_json::Value =
            serde_json::from_str(&selection.director_input()).unwrap();
        assert_eq!(candidate_payload["candidates"].as_array().unwrap().len(), 6);
        let plan = selection
            .schedule(director::DEADLINE, async |_, _| None)
            .await;
        assert!((1..=3).contains(&plan.speakers.len()));
        assert!(!plan.hot);
        assert!(plan
            .speakers
            .iter()
            .all(|speaker| speaker.card_id != "card_0"));
        saw_single |= plan.speakers.len() == 1;
        saw_pair |= plan.speakers.len() == 2;
    }
    assert!(saw_single && saw_pair);
    let mut hot = message("hot", None, "我", "这也太离谱了，笑死！！");
    hot.photo_count = 1;
    let selection = select(
        "hot",
        &hot,
        None,
        &members,
        820,
        2,
        |_| CharacterCondition::default(),
        |_| true,
    );
    let plan = selection.schedule(director::DEADLINE, async |_, _| Some(
        r#"{"mode":"respond","speakers":[{"n":1},{"n":1},{"n":2,"after":1},{"n":3,"after":2},{"n":4,"after":3},{"n":5,"after":4},{"n":8}],"reactions":[{"n":1,"emoji":"😂"},{"n":5,"emoji":"text"},{"n":6,"emoji":"👍"}]}"#.into()
    )).await;
    assert_eq!(plan.speakers.len(), 4);
    assert!(plan.hot);
    assert_eq!(
        plan.speakers
            .iter()
            .filter(|speaker| speaker.after_card_id.is_some())
            .count(),
        2
    );
    assert!(plan
        .speakers
        .windows(2)
        .all(|pair| pair[0].not_before_ms < pair[1].not_before_ms));
    assert_eq!(plan.reactions.len(), 1);
    assert_eq!(plan.reactions[0].emoji, "👍");
    assert!(plan
        .speakers
        .iter()
        .all(|speaker| speaker.card_id != plan.reactions[0].card_id));
}

#[tokio::test]
async fn director_angles_keep_distinct_intents_and_ground_after_in_recent_context() {
    let (card, group, _) = prompt_fixture();
    let members = &group.members[..4];
    let mut user = message("now", None, "我", "这也太离谱了，笑死！！");
    user.position = 8;
    let mut history: Vec<_> = (1..=7).map(|i| {
        let mut row = message(&format!("old{i}"), (i > 1).then_some("card_1"), "群友1", "路牌下面还有半张地图");
        row.position = i;
        row
    }).collect();
    history.push(user.clone());
    let relations = [("card_0".into(), "card_1".into(), "一直互相拆台".into())];
    let plan = director::Preselection::new(
        director::TurnContext {
            turn_id: "angle-test", user: &user, quote: history.first(), history: &history,
            relations: &relations, now: user.sent_at_ms, minute: 800, density: 5,
            event: None, sticker_requested: false,
        },
        members.iter().map(|member| director::Eligible {
            member, awake: true, configured: true, condition: CharacterCondition::default(),
            social_weight: 0, can_image: false,
        }),
    ).schedule(director::DEADLINE, async |_, raw| {
        let payload: serde_json::Value = serde_json::from_str(raw).unwrap();
        let candidates = payload["candidates"].as_array().unwrap();
        let first = payload["relations"][0]["to"].as_u64().unwrap();
        let second = payload["relations"][0]["from"].as_u64().unwrap();
        let third = candidates.iter().filter_map(|candidate| candidate["n"].as_u64())
            .find(|&id| id != first && id != second);
        assert_eq!(payload["history"].as_array().unwrap().len(), 6);
        assert_eq!(payload["history"][0]["text"], "路牌下面还有半张地图");
        assert_eq!(payload["relations"][0]["impression"], "一直互相拆台");
        assert!(payload.get("quoted").is_some());
        let mut speakers = vec![serde_json::json!({"n": first, "angle": "吐槽"}),
            serde_json::json!({"n": second, "after": first, "intent": "追问地图"})];
        if let Some(third) = third {
            speakers.push(serde_json::json!({"n": third, "angle": "不要让这条超过十二个字的说明进入回复"}));
        }
        Some(serde_json::json!({"mode": "respond", "speakers": speakers}).to_string())
    }).await;
    assert_eq!(plan.speakers[0].intent, "吐槽");
    let speaker = &plan.speakers[1];
    assert_eq!(speaker.intent, "追问地图");
    assert_eq!(speaker.after_card_id.as_deref(), Some("card_1"));
    assert!(plan.speakers.iter().any(|slot| slot.card_id == "card_2" || slot.card_id == "card_3"));
    assert!(plan.speakers.iter().all(|slot| !slot.intent.contains("十二个字")));
    let after = [message("landed", Some("card_1"), "群友1", "路牌下面还有半张地图，背面有一串坐标")];
    let format = |after| formatter::format(&card, &group, &history, formatter::Current { after, search_user_id: Some("now"), ..base_current(speaker, user.sent_at_ms) });
    let plain = format(&[]);
    let prompt = format(&after);
    assert_eq!(prompt.system, plain.system);
    assert_eq!(prompt.turns.iter().map(|row| &row.content).collect::<Vec<_>>(),
        plain.turns.iter().map(|row| &row.content).collect::<Vec<_>>());
    assert!(prompt.tail.contains(r#""intent":"追问地图""#));
    assert!(prompt.tail.contains(&after[0].content));
    assert!(!prompt.tail.contains("一直互相拆台"));
}

#[tokio::test]
async fn offline_user_turns_have_one_delayed_lead_but_closings_and_events_do_not_wake_people() {
    let members = members();
    for (text, everyone, busy, event, configured, expect_reply) in [
        ("有人在吗？", false, 0, None, true, true),
        ("笑死，刚发生了一件事", false, 0, None, true, true),
        ("大家还醒着吗", true, 0, None, true, true),
        ("hi", false, 0, None, true, true),
        ("明天几点走", false, 1, None, true, true),
        ("集合", true, 3, None, true, true),
        ("晚安", false, 0, None, true, false),
        ("收到", false, 3, None, true, false),
        ("群公告变更", false, 0, Some(social::Event::Settings), true, false),
        ("集合", true, 0, None, false, false),
    ] {
        let mut user = message("offline", None, "我", text);
        user.is_mention_all = everyone;
        let selection = director::Preselection::new(
            director::TurnContext {
                turn_id: "offline", user: &user, quote: None, history: &[], relations: &[],
                now: user.sent_at_ms, minute: if busy > 0 { 840 } else { 90 }, density: 0,
                event, sticker_requested: false,
            },
            members.iter().take(3).enumerate().map(|(i, member)| director::Eligible {
                member, awake: i < busy, configured, social_weight: 0, can_image: false,
                condition: CharacterCondition {
                    availability: if i < busy { Availability::Busy } else { Availability::Available },
                    ..Default::default()
                },
            }),
        );
        let plan = selection.schedule(director::DEADLINE, async |_, _| panic!("offline director")).await;
        assert!(plan.reactions.is_empty() && plan.late_lurker.is_none());
        assert_eq!(plan.speakers.len(), usize::from(expect_reply), "{text}");
        if expect_reply {
            let lead = &plan.speakers[0];
            assert_eq!(plan.mode, GroupTurnMode::Respond);
            assert_eq!(lead.wave, GroupReplyWave::First);
            assert!(lead.not_before_ms >= user.sent_at_ms + 7_000);
            if busy == 1 { assert_eq!(lead.card_id, "card_0"); }
        } else {
            assert_eq!(plan.mode, GroupTurnMode::Silent);
        }
    }
}

#[tokio::test]
async fn asleep_distracted_member_cannot_speak_react_or_lurk() {
    let members = members();
    let mut user = message("everyone", None, "我", "大家都来聊聊");
    user.is_mention_all = true;
    let selection = director::Preselection::new(
        director::TurnContext {
            turn_id: "sleep", user: &user, quote: None, history: &[], relations: &[],
            now: user.sent_at_ms, minute: 90, density: 1, event: None, sticker_requested: false,
        },
        members.iter().take(2).enumerate().map(|(i, member)| director::Eligible {
            member, awake: i == 1, configured: true, condition: drowsy(),
            social_weight: 0, can_image: false,
        }),
    );
    let plan = selection.schedule(director::DEADLINE, async |_, raw| {
        let payload: serde_json::Value = serde_json::from_str(raw).unwrap();
        let candidates = payload["candidates"].as_array().unwrap();
        assert_eq!(candidates[1]["name"], "群友0");
        assert_eq!(candidates[1]["online"], false);
        Some(r#"{"mode":"respond","speakers":[{"n":2}],"late_lurker":2,"reactions":[{"n":2,"emoji":"👍"}]}"#.into())
    }).await;
    assert_eq!(plan.speakers.len(), 1);
    assert_eq!(plan.speakers[0].card_id, "card_1");
    assert!(plan.reactions.is_empty() && plan.late_lurker.is_none());
}

#[tokio::test]
async fn director_recognizes_distinctive_expertise_and_recent_activity_and_can_stay_quiet() {
    let mut members = members();
    members[0].role_summary = "研究篆刻与拓片".into();
    let mut recent = message("peer", Some("card_2"), "群友2", "我在修篆刻刀，这把专门刻石头");
    let user = message("ask", None, "我", "篆刻刀好玩吗");
    recent.sent_at_ms = user.sent_at_ms - 1_000;
    let history = [recent];
    let selection = director::Preselection::new(
        director::TurnContext {
            turn_id: "expertise", user: &user, quote: None, history: &history, relations: &[],
            now: user.sent_at_ms, minute: 800, density: 2, event: None, sticker_requested: false,
        },
        members.iter().take(3).map(|member| director::Eligible {
            member, awake: true, configured: true, condition: CharacterCondition::default(),
            social_weight: 0, can_image: false,
        }),
    );
    let payload: serde_json::Value = serde_json::from_str(&selection.director_input()).unwrap();
    assert_eq!(payload["candidates"].as_array().unwrap().iter()
        .find(|candidate| candidate["name"] == "群友0").unwrap()["related"], true);
    assert_eq!(payload["candidates"].as_array().unwrap().iter()
        .find(|candidate| candidate["name"] == "群友1").unwrap()["related"], false);
    assert_eq!(payload["candidates"].as_array().unwrap().iter()
        .find(|candidate| candidate["name"] == "群友2").unwrap()["related"], true);
    let reactor = payload["candidates"].as_array().unwrap().iter()
        .find(|candidate| candidate["name"] == "群友0").unwrap()["n"].as_u64().unwrap();
    let plan = selection.schedule(director::DEADLINE, async |_, _| {
        Some(serde_json::json!({"mode":"react_only","reactions":[{"n":reactor,"emoji":"👀","target":1}]}).to_string())
    }).await;
    assert_eq!(plan.mode, GroupTurnMode::ReactOnly);
    assert_eq!(plan.reactions[0].message_id.as_deref(), Some("peer"));
}

#[tokio::test]
async fn hot_everyone_keeps_early_voices_independent_and_sets_aside_one_planned_lurker() {
    let members = members();
    let mut hot = message("everyone", None, "我", "哈哈哈，这个群梗太好笑了");
    hot.is_mention_all = true;
    let plan = select(
        "crew", &hot, None, &members, 800, 1,
        |_| CharacterCondition::default(), |_| true,
    ).schedule(director::DEADLINE, async |_, _| None).await;
    assert!(plan.speakers.len() >= 4 && plan.speakers.len() <= 6);
    assert!(plan.speakers[..2].iter().all(|speaker| {
        speaker.wave == GroupReplyWave::First && speaker.after_card_id.is_none()
    }));
    let last = plan.speakers.last().unwrap();
    assert_eq!(plan.late_lurker.as_deref(), Some(last.card_id.as_str()));
    assert_eq!(last.wave, GroupReplyWave::Later);
    assert!(last.brief);
    assert!(plan.speakers[2].after_card_id.is_some());
}

#[tokio::test]
async fn named_and_quoted_turns_skip_the_director_even_when_target_is_busy() {
    let members = members();
    let mut user = message("named", None, "我", "你那边方便吗？");
    user.mentioned_card_ids = vec!["card_3".into()];
    let expect_direct = |index| {
        if index == 3 {
            CharacterCondition {
                availability: Availability::Busy,
                energy: Energy::Low,
                ..CharacterCondition::default()
            }
        } else {
            CharacterCondition::default()
        }
    };
    let plan = select(
        "mention",
        &user,
        None,
        &members,
        90,
        20,
        expect_direct,
        |_| true,
    )
    .schedule(director::DEADLINE, async |_, _| {
        panic!("target must skip the provider")
    })
    .await;
    assert_eq!(plan.speakers.len(), 1);
    assert_eq!(plan.speakers[0].card_id, "card_3");
    assert!(plan.speakers[0].not_before_ms > user.sent_at_ms);
    user.mentioned_card_ids.clear();
    let quote = message("old", Some("card_3"), "群友3", "你好");
    let plan = select(
        "quoted",
        &user,
        Some(&quote),
        &members,
        800,
        0,
        expect_direct,
        |_| true,
    )
    .schedule(director::DEADLINE, async |_, _| {
        panic!("quoted target must skip the provider")
    })
    .await;
    assert_eq!(plan.speakers[0].card_id, "card_3");
    let fallback = select(
        "no-key",
        &user,
        Some(&quote),
        &members,
        800,
        0,
        expect_direct,
        |index| index != 3,
    )
    .schedule(director::DEADLINE, async |_, _| None)
    .await;
    assert!(fallback
        .speakers
        .iter()
        .all(|speaker| speaker.card_id != "card_3"));
}

#[tokio::test]
async fn everyone_has_two_waves_and_busy_members_wait() {
    let members = members();
    let mut user = message("all", None, "我", "说一下你们今晚想吃什么");
    user.is_mention_all = true;
    let selection = select(
        "all-wave",
        &user,
        None,
        &members,
        810,
        3,
        |i| CharacterCondition {
            availability: if i == 5 {
                Availability::Busy
            } else {
                Availability::Available
            },
            ..CharacterCondition::default()
        },
        |i| i <= 5,
    );
    let plan = selection.schedule(director::DEADLINE, async |_, _| Some(
        r#"{"mode":"respond","speakers":[{"n":1},{"n":2},{"n":3},{"n":4},{"n":6}],"late_lurker":6}"#.into()
    )).await;
    let (first, later): (Vec<_>, Vec<_>) = plan
        .speakers
        .iter()
        .partition(|speaker| speaker.wave == GroupReplyWave::First);
    assert!((3..=4).contains(&first.len()));
    assert!((1..=2).contains(&later.len()));
    assert!(first
        .iter()
        .all(|speaker| !speaker.brief && speaker.card_id != "card_5"));
    assert!(later.iter().all(
        |speaker| speaker.brief && speaker.not_before_ms > first.last().unwrap().not_before_ms
    ));
    let busy = later
        .iter()
        .find(|speaker| speaker.card_id == "card_5")
        .unwrap();
    assert!(busy.not_before_ms >= user.sent_at_ms + 27_000);
}

#[tokio::test]
async fn everyone_honors_a_reaction_only_plan_with_valid_reactions() {
    let members = members();
    let mut user = message("all-react", None, "我", "@所有人 都只回表情");
    user.is_mention_all = true;
    let selection = select(
        "all-react",
        &user,
        None,
        &members,
        810,
        3,
        |_| CharacterCondition::default(),
        |_| true,
    );
    let plan = selection.schedule(director::DEADLINE, async |_, _| Some(
        r#"{"mode":"react_only","speakers":[{"n":1}],"reactions":[{"n":1,"emoji":"👀"},{"n":2,"emoji":"😂"}],"late_lurker":3}"#.into()
    )).await;
    assert_eq!(plan.mode, GroupTurnMode::ReactOnly);
    assert!(plan.speakers.is_empty() && plan.late_lurker.is_none());
    assert_eq!(plan.reactions.iter().map(|item| item.emoji.as_str()).collect::<Vec<_>>(), ["👀", "😂"]);

    let invalid = selection.schedule(director::DEADLINE, async |_, _| Some(
        r#"{"mode":"react_only","reactions":[{"n":99,"emoji":"👀"},{"n":2,"emoji":"text"}]}"#.into()
    )).await;
    assert_eq!(invalid.mode, GroupTurnMode::Respond);
    assert!(!invalid.speakers.is_empty() && invalid.reactions.is_empty());
}

#[tokio::test]
async fn deep_night_goes_quiet_and_bad_json_or_timeout_falls_back() {
    let members = members();
    let farewell = message("night", None, "我", "晚安！");
    let plan = select(
        "night",
        &farewell,
        None,
        &members,
        100,
        0,
        |_| drowsy(),
        |_| true,
    )
    .schedule(director::DEADLINE, async |_, _| {
        panic!("night closing skips the director")
    })
    .await;
    assert_eq!(plan.mode, GroupTurnMode::Silent);
    assert!(plan.speakers.is_empty() && plan.reactions.is_empty());
    let reaction = select(
        "end",
        &farewell,
        None,
        &members,
        800,
        0,
        |_| CharacterCondition::default(),
        |_| true,
    )
    .schedule(director::DEADLINE, async |_, _| {
        Some(
            r#"{"mode":"react_only","reactions":[{"n":1,"emoji":"👍"},{"n":2,"emoji":"👍"}]}"#
                .into(),
        )
    })
    .await;
    assert_eq!(reaction.mode, GroupTurnMode::ReactOnly);
    assert_eq!(reaction.reactions.len(), 1);
    let chat = message("hot", None, "我", "我真要笑死了！！");
    let selection = select(
        "same-fallback",
        &chat,
        None,
        &members,
        800,
        2,
        |_| CharacterCondition::default(),
        |_| true,
    );
    let fallback = selection
        .schedule(director::DEADLINE, async |_, _| None)
        .await;
    let bad = selection
        .schedule(director::DEADLINE, async |_, _| Some("bad json".into()))
        .await;
    let timed_out = tokio::time::timeout(
        Duration::from_secs(1),
        selection.schedule(Duration::from_millis(16), async |_, _| {
            std::future::pending().await
        }),
    )
    .await
    .unwrap();
    assert_eq!(fallback, bad);
    assert_eq!(fallback, timed_out);
    assert!((2..=4).contains(&fallback.speakers.len()));
}

#[tokio::test]
async fn multi_brief_waves_keep_first_before_later_and_isolate_offline_floors() {
    let members = members();
    // 1. Busy/offline earlier speaker's 27s floor must NOT leak into subsequent online speakers.
    let mut all_msg = message("all-floor", None, "我", "大家报个名看看今晚去哪吃！");
    all_msg.is_mention_all = true;
    let plan = select(
        "floor-isolation",
        &all_msg,
        None,
        &members,
        810,
        3,
        |i| CharacterCondition {
            availability: if i == 4 {
                Availability::Busy
            } else {
                Availability::Available
            },
            ..CharacterCondition::default()
        },
        |_| true,
    )
    .schedule(director::DEADLINE, async |_, _| None)
    .await;
    let mut saw_later = false;
    for sp in &plan.speakers {
        if sp.wave == GroupReplyWave::Later {
            saw_later = true;
        } else {
            assert!(
                !saw_later,
                "First-wave speaker {} appeared after Later wave: {:?}",
                sp.card_id, plan.speakers
            );
        }
    }
    let online_later: Vec<_> = plan
        .speakers
        .iter()
        .filter(|s| s.wave == GroupReplyWave::Later && s.card_id != "card_4")
        .collect();
    for sp in online_later {
        assert!(
            sp.not_before_ms < all_msg.sent_at_ms + 27_000,
            "busy speaker 27s floor leaked into online speaker {}: {:?}",
            sp.card_id,
            plan.speakers
        );
    }

    // 2. Topic::Named with 5 required pings + hot turn keeps First wave strictly before Later wave.
    let mut named = message("named-5", None, "我", "@成员0 @成员1 @成员2 @成员3 @成员4 快来帮我看下！");
    named.mentioned_card_ids = vec![
        "card_0".into(),
        "card_1".into(),
        "card_2".into(),
        "card_3".into(),
        "card_4".into(),
    ];
    let named_plan = select(
        "named-order",
        &named,
        None,
        &members,
        810,
        2,
        |_| CharacterCondition::default(),
        |_| true,
    )
    .schedule(director::DEADLINE, async |_, _| None)
    .await;
    let mut saw_later_named = false;
    for sp in &named_plan.speakers {
        if sp.wave == GroupReplyWave::Later {
            saw_later_named = true;
        } else {
            assert!(
                !saw_later_named,
                "Topic::Named First-wave speaker {} appeared after Later wave",
                sp.card_id
            );
        }
    }
}
