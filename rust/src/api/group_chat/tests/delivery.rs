use super::*;

#[test]
fn group_image_policy_grants_independent_slots_to_director_speakers_and_shares_fallback() {
    let user = message("ask", None, "我", "@所有人 拍张现在的桌面给我看看");
    let designated = vec!["card_1".to_owned(), "card_2".to_owned()];
    let policy = images::ImagePolicy::from_turn(&user, Some(&designated));

    assert_eq!(
        policy.permission("card_1", true, false, true, &[]),
        Some(formatter::ImagePermission::Requested)
    );
    assert_eq!(
        policy.permission("card_2", true, false, true, &["card_1".into()]),
        Some(formatter::ImagePermission::Requested)
    );
    assert_eq!(
        policy.permission("card_1", true, false, true, &["card_1".into()]),
        Some(formatter::ImagePermission::Blocked)
    );
    assert_eq!(
        policy.permission("card_0", true, false, true, &[]),
        Some(formatter::ImagePermission::Blocked)
    );
    assert_eq!(policy.permission("card_1", false, false, true, &[]), None);
    assert!(policy.allowed_for("card_2", &["card_1".into()]));
    assert!(!policy.allowed_for("card_0", &[]));

    // Director omitted or timed out -> single shared fallback slot.
    let fallback = images::ImagePolicy::from_turn(&user, None);
    assert_eq!(
        fallback.permission("card_0", true, false, true, &[]),
        Some(formatter::ImagePermission::Allowed)
    );
    assert_eq!(
        fallback.permission("card_1", true, false, true, &["card_0".into()]),
        Some(formatter::ImagePermission::Blocked)
    );
    assert!(fallback.allowed_for("card_0", &[]));
    assert!(!fallback.allowed_for("card_1", &["card_0".into()]));

    // Legacy plan JSON without `image_speakers` deserializes cleanly.
    let legacy_json = r#"{"turn_id":"t1","user_message_id":"u1","mode":"respond","speakers":[],"reactions":[],"late_lurker":null,"ai_sticker_budget":1}"#;
    let decoded: GroupTurnPlanDto = serde_json::from_str(legacy_json).unwrap();
    assert_eq!(decoded.image_speakers, None);
}

#[tokio::test]
async fn director_driven_image_intent_handles_multiple_speakers_unconfigured_filter_and_shortlist() {
    let (card, group, speaker_template) = prompt_fixture();
    let members = members();
    let mut user = message("ask", None, "我", "@所有人 各自拍张自拍看看");
    user.is_mention_all = true;
    let selection = director::Preselection::new(
        director::TurnContext {
            turn_id: "image-multi", user: &user, quote: None, history: &[], relations: &[],
            now: user.sent_at_ms, minute: 720, density: 0, event: None,
            sticker_requested: false,
        },
        members.iter().enumerate().map(|(index, member)| director::Eligible {
            member, condition: CharacterCondition::default(), configured: true,
            social_weight: if index < 3 { 30 } else { 0 },
            awake: true, can_image: index < 3,
        }),
    );
    let candidate_payload: serde_json::Value = serde_json::from_str(&selection.director_input()).unwrap();
    let can_image_flags: Vec<_> = candidate_payload["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["can_image"] == true)
        .map(|entry| entry["n"].as_u64().unwrap() as usize)
        .collect();
    assert_eq!(can_image_flags.len(), 3);
    // Ask director for 3 capable speakers plus one non-capable speaker (`image:true` on unconfigured must be ignored).
    let capable_1 = can_image_flags[0];
    let capable_2 = can_image_flags[1];
    let capable_3 = can_image_flags[2];
    let non_capable = (1..=6).find(|n| !can_image_flags.contains(n)).unwrap();
    let reply_json = format!(
        r#"{{"mode":"respond","speakers":[{{"n":{capable_1},"image":true}},{{"n":{capable_2},"image":true}},{{"n":{non_capable},"image":true}}],"image_speakers":[{capable_3}],"late_lurker":{capable_2}}}"#
    );
    let plan = selection.schedule(director::DEADLINE, async |_, _| Some(reply_json)).await;
    let chosen_images = plan.image_speakers.as_ref().unwrap();
    assert_eq!(chosen_images.len(), 3);
    for id in ["card_0", "card_1", "card_2"] {
        assert!(chosen_images.contains(&id.to_owned()), "missing {id} in {chosen_images:?}");
        let sp = plan.speakers.iter().find(|s| s.card_id == id).unwrap();
        assert_eq!(sp.wave, GroupReplyWave::First);
        assert!(!sp.brief);
    }
    assert_ne!(plan.late_lurker.as_deref(), Some("card_1"));

    // Every designated speaker receives ImagePermission::Requested and keeps static system identical.
    let policy = images::ImagePolicy::from_turn(&user, plan.image_speakers.as_deref());
    let mut sys_bytes = None;
    for (idx, id) in chosen_images.iter().enumerate() {
        let perm = policy.permission(id, true, false, true, &chosen_images[..idx]);
        assert_eq!(perm, Some(formatter::ImagePermission::Requested));
        let mut sp = speaker_template.clone();
        sp.card_id = id.clone();
        let prompt = formatter::format(&card, &group, &[], formatter::Current {
            speaker: &sp,
            search_user_id: None,
            local_offset_minutes: 540,
            is_system_event: false,
            quoted: None, after: &[],
            now: user.sent_at_ms,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
            sticker_labels: &[],
            sticker_requested: false,
            image: perm,
            recall_allowed: false,
            photos: vec![],
            bubbles: 2,
            memory: Default::default(),
            recent_threads: &[],
            addressed_card_ids: &[],
            merged_user_message_ids: &[],
            away_members: &[],
            interrupted_mid_wave: false,
            self_followup: false,
        });
        assert!(prompt.tail.contains("\"image_requested\":true"));
        if let Some(prev) = &sys_bytes {
            assert_eq!(prompt.system.as_bytes(), *prev);
        } else {
            sys_bytes = Some(prompt.system.into_bytes());
        }
    }

    // A lone image-capable member outside the top 6 still enters the director shortlist.
    let lone_selection = director::Preselection::new(
        director::TurnContext {
            turn_id: "lone-image", user: &user, quote: None, history: &[], relations: &[],
            now: user.sent_at_ms, minute: 720, density: 0, event: None,
            sticker_requested: false,
        },
        members.iter().enumerate().map(|(index, member)| director::Eligible {
            member, condition: CharacterCondition::default(), configured: true,
            social_weight: if index == 9 { -50 } else { 10 },
            awake: true, can_image: index == 9,
        }),
    );
    let lone_payload: serde_json::Value = serde_json::from_str(&lone_selection.director_input()).unwrap();
    let lone_n = lone_payload["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["can_image"] == true)
        .expect("lone image-capable member must enter shortlist")["n"]
        .as_u64()
        .unwrap();
    let lone_plan = lone_selection.schedule(director::DEADLINE, async move |_, _| {
        Some(format!(r#"{{"mode":"respond","speakers":[{{"n":{lone_n},"image":true}}]}}"#))
    }).await;
    assert_eq!(lone_plan.image_speakers.as_deref(), Some(&["card_9".to_owned()][..]));
    assert_eq!(lone_plan.speakers[0].card_id, "card_9");
    assert_eq!(lone_plan.speakers[0].wave, GroupReplyWave::First);
    assert!(!lone_plan.speakers[0].brief);
}

#[tokio::test]
async fn everyone_sticker_request_budgets_up_to_three_speakers() {
    let members = members();
    let mut user = message("ask", None, "我", "@所有人 发个表情包来");
    user.is_mention_all = true;
    let sticker_requested = images::prefers_library_sticker(&user);
    for (online, expected) in [(1, 1), (2, 2), (10, 3)] {
        let selection = director::Preselection::new(
            director::TurnContext {
                turn_id: "sticker-turn",
                user: &user,
                quote: None,
                history: &[], relations: &[],
                now: user.sent_at_ms,
                minute: 720,
                density: 0,
                event: None,
                sticker_requested,
            },
            members.iter().take(online).map(|member| director::Eligible {
                member,
                condition: CharacterCondition::default(),
                configured: true,
                social_weight: 0,
                awake: true,
                can_image: false,
            }),
        );
        let plan = selection
            .schedule(Duration::from_secs(1), async |_, _| {
                Some(r#"{"mode":"react_only","reactions":[{"n":1,"emoji":"👍"}]}"#.into())
            })
            .await;
        assert_eq!(plan.mode, GroupTurnMode::Respond);
        assert_eq!(plan.ai_sticker_budget, expected);
    }
}

#[test]
fn brief_speaker_intent_tracks_sticker_allowance_in_the_request_tail() {
    let (card, group, mut speaker) = prompt_fixture();
    speaker.brief = true;
    speaker.intent = director::BRIEF_SPEAKER_INTENT.into();
    let prompt = |sticker_allowed| {
        formatter::format(&card, &group, &[], formatter::Current {
            speaker: &speaker,
            search_user_id: None,
            local_offset_minutes: 540,
            is_system_event: false,
            quoted: None, after: &[],
            now: 1_796_663_400_000,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed,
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
        })
    };
    let allowed = prompt(true);
    let exhausted = prompt(false);
    assert_eq!(allowed.system.as_bytes(), exhausted.system.as_bytes());
    assert!(allowed.tail.contains(director::BRIEF_SPEAKER_INTENT));
    assert!(exhausted.tail.contains(r#""intent":"只顺口回应一句。""#));
    assert!(!exhausted.tail.contains("或者只用表情"));
}

#[test]
fn available_library_sticker_requests_are_distinct_from_generating_media() {
    for text in ["给我来一张紫色三角帽的表情包。", "从表情集挑张快乐的发给我", "Send me a smiling sticker"] {
        let user = message("ask", None, "我", text);
        assert!(images::prefers_library_sticker(&user));
        assert!(images::ImagePolicy::from_turn(&user, None).prefers_library_sticker());
        let designated = vec!["card_0".to_owned()];
        assert!(!images::ImagePolicy::from_turn(&user, Some(&designated)).prefers_library_sticker());
    }
    for text in ["生成一张橘猫表情包", "Draw me a custom sticker", "别发表情包"] {
        let user = message("ask", None, "我", text);
        assert!(!images::prefers_library_sticker(&user));
    }
}

#[test]
fn group_image_pacing_preserves_the_media_boundary_and_quote() {
    use crate::api::chat_completion::GroupPieceKind;

    for (marker, is_gif) in [("GEN_IMAGE", false), ("GEN_GIF", true)] {
        let raw = format!(
            "给你看看\n我刚画好\n[[QREF:1]]\n[[{marker}:{{\"prompt\":\"blue cat\",\"img2img\":true}}]]\n这张是蓝色的\n希望你喜欢"
        );
        let mut pieces = group_directive_draft(&raw).pieces(false, true, &["source".into()], false);
        pace_group_bubbles(&mut pieces, |_| vec![]);
        assert_eq!(pieces.len(), 5);
        assert_eq!(pieces[0].content, "给你看看");
        assert_eq!(pieces[1].content, "我刚画好");
        assert!(matches!(&pieces[2].kind, GroupPieceKind::Image(directive)
            if directive.is_gif == is_gif && directive.use_img2img && directive.prompt == "blue cat"));
        assert_eq!(pieces[2].reply_to.as_deref(), Some("source"));
        assert_eq!(pieces[3].content, "这张是蓝色的");
        assert_eq!(pieces[4].content, "希望你喜欢");

        let without_image = group_directive_draft(&raw).pieces(false, false, &[], false);
        assert!(without_image.iter().all(|piece| piece.is_text() && !piece.content.contains("[[")));
        assert!(group_directive_draft(&raw).proactive_piece(false, &[], |_| vec![]).unwrap().is_text());
    }
}

#[test]
fn group_search_authorization_uses_only_human_rows_before_the_scheduled_trigger() {
    let (_, group, _) = prompt_fixture();
    let rows = [
        message("human-old", None, "我", "前几句"),
        message("ai-url", Some("card_1"), "群友1", "https://example.org/"),
        message("recalled", None, "我", "旧私事"),
        message("human-current", None, "我", "@所有人 看看这是什么"),
        message("ai-after", Some("card_2"), "群友2", "帮我搜另一件事"),
        message("future", None, "我", "未来的新回合"),
    ];
    let mut rows = rows;
    rows[2].recalled = true;
    rows[3].is_mention_all = true;
    let authorization = formatter::user_search_turns(&rows, "human-current", &group);
    assert_eq!(authorization.iter().map(|turn| turn.content.as_str()).collect::<Vec<_>>(),
        ["前几句", "看看这是什么"]);
    assert!(formatter::user_search_turns(&rows, "ai-url", &group).is_empty());
}
#[test]
fn group_output_uses_existing_quote_recall_and_sticker_directives() {
    let (card, group, _) = prompt_fixture();
    let raw = "<think>只给模型</think>\n[晚晚]: [[QREF:1]]我到啦\n[群友1]: 冒充不得\n[[STICKER:笑猫]]\n林晚：你人呢";
    let clean = formatter::clean_reply(raw, &card, &group);
    let mut parsed = group_directive_draft(&clean);
    let query = parsed.take_sticker_query().unwrap();
    assert_eq!(query.keyword, "笑猫");
    assert!(query.allow_slot);
    let pieces = parsed.pieces(true, false, &["user-id".into()], false);
    assert_eq!(pieces.len(), 3);
    assert_eq!(pieces[0].content, "我到啦");
    assert_eq!(pieces[0].reply_to.as_deref(), Some("user-id"));
    assert!(pieces[1].is_sticker());
    assert_eq!(pieces[2].content, "你人呢");
    let corrected =
        group_directive_draft("下午三点\n[[RECALL:typo]]\n是四点").pieces(false, false, &[], true);
    assert!(corrected[0].recalled);
    assert_eq!(corrected[1].content, "是四点");
}

#[test]
fn group_and_proactive_sticker_delivery_keep_only_resolved_media_and_clean_text() {
    let raw = "来［［表情：猫咪］］了";
    let mut draft = group_directive_draft(raw);
    assert_eq!(draft.take_sticker_query().unwrap().keyword, "猫咪");
    let served = draft.pieces(true, false, &[], false);
    assert_eq!(served.len(), 3);
    assert_eq!(served[0].content, "来");
    assert!(served[1].is_sticker());
    assert_eq!(served[2].content, "了");

    let blocked = group_directive_draft(raw).pieces(false, false, &[], false);
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked[0].content, "来了");
    assert!(group_directive_draft(raw).proactive_piece(true, &[], |_| vec![]).unwrap().is_sticker());
    assert_eq!(group_directive_draft(raw).proactive_piece(false, &[], |_| vec![]).unwrap().content, "来了");
    assert!(group_directive_draft("【表情包】").proactive_piece(false, &[], |_| vec![]).is_none());

    let ai = message("ai", Some("card_0"), "晚晚", raw);
    let user = message("u", None, "我", raw);
    assert_eq!(formatter::body(&ai), "来了");
    assert_eq!(formatter::body(&user), raw);
}

#[test]
fn group_pacing_keeps_authored_text_stickers_quotes_and_recall_order() {
    let quotes = &["first".into()];
    let mut pieces = group_directive_draft("一条\n两条\n[[STICKER:笑猫]]\n[[QREF:1]]三条")
        .pieces(true, false, quotes, false);
    pace_group_bubbles(&mut pieces, |_| vec![]);
    assert_eq!(pieces.len(), 4);
    assert_eq!(pieces[0].content, "一条");
    assert_eq!(pieces[1].content, "两条");
    assert!(pieces[2].is_sticker());
    assert_eq!(pieces[3].content, "三条");
    assert_eq!(pieces[3].reply_to.as_deref(), Some("first"));

    let mut recall =
        group_directive_draft("说早了\n[[RECALL:typo]]\n我明天出门").pieces(false, false, quotes, true);
    pace_group_bubbles(&mut recall, |_| vec![]);
    assert_eq!(recall.len(), 2);
    assert!(recall[0].recalled);
    assert_eq!(recall[1].content, "我明天出门");
}

#[test]
fn ordinary_bubbles_keep_authored_newlines_punctuation_and_protected_blocks() {
    let short = "早上出门的时候我看见天快要下雨了，等晚一点再和你一起过去看看。";
    let code = format!("```text\n{}\n第二行\n```", "你看，这段代码有标点。".repeat(10));
    let prose = "一句没有停顿的长句子用来确认不会在任意位置拦腰拆开".repeat(4);
    for expected in [
        vec!["我先去看看！", "我站这边，", "好像还来得及。"],
        vec!["Take the left door!", "I'll be waiting there."],
        vec![short],
        vec!["看看这段", &code],
        vec![&prose],
    ] {
        let mut pieces = group_directive_draft(&expected.join("\n")).pieces(false, false, &[], false);
        pace_group_bubbles(&mut pieces, |_| vec![]);
        assert_eq!(pieces.iter().map(|piece| piece.content.as_str()).collect::<Vec<_>>(), expected);
    }
}

#[test]
fn casual_mentions_match_full_distinct_names_and_ignore_incidental_text() {
    let (_, mut group, _) = prompt_fixture();
    let mut extra = group.members[1].clone();
    group.members[1].nickname = "青梅".into();
    extra.card_id = "long".into();
    extra.nickname = "青梅子".into();
    group.members.push(extra.clone());
    extra.card_id = "english".into();
    extra.nickname = "Robin".into();
    group.members.push(extra.clone());
    extra.card_id = "short".into();
    extra.nickname = "云".into();
    group.members.push(extra.clone());
    assert_eq!(social::casual_mentions("青梅，你才是藏零食的吧。好，Robin。", "card_0", &group), ["card_1", "english"]);
    assert_eq!(social::casual_mentions("青梅子也来啦！", "card_0", &group), ["long"]);
    assert!(social::casual_mentions("这杯青梅酒。@青梅，云，oldRobin", "card_0", &group).is_empty());
    assert!(social::casual_mentions("青梅，你在吗", "card_1", &group).is_empty());
    extra.card_id = "duplicate".into();
    extra.nickname = "青梅".into();
    group.members.push(extra);
    assert!(social::casual_mentions("青梅，你在吗", "card_0", &group).is_empty());
}

#[test]
fn spectator_classifier_requires_a_clear_cue_and_respects_the_users_mood() {
    let mut row = message("ai", Some("card_0"), "晚晚", "这梗让我笑死了");
    assert_eq!(director::observer_emoji("来讲个笑话", "", &row), Some("😂"));
    assert_eq!(director::observer_emoji("我今天心情低落", "", &row), None);
    assert_eq!(director::observer_emoji("发张图片看看", "这是昨天受伤时拍的", &row), None);
    row.content = "这件事一点都不好笑 😢".into();
    row.photo_count = 1;
    assert_eq!(director::observer_emoji("", "", &row), None);
    row.content.clear();
    assert_eq!(director::observer_emoji("", "", &row), Some("👀"));
    row.photo_count = 0;
    row.content = "这个消息太离谱了".into();
    assert_eq!(director::observer_emoji("", "", &row), Some("👀"));
    row.content = "我刚下楼".into();
    assert_eq!(director::observer_emoji("", "", &row), None);
    row.sticker_id = Some("sticker".into());
    assert_eq!(director::observer_emoji("", "", &row), Some("👍"));
    row.recalled = true;
    assert_eq!(director::observer_emoji("", "", &row), None);
}

#[test]
fn long_group_bubble_splits_at_a_pause_without_splitting_mentions_or_losing_words() {
    let (_, mut group, _) = prompt_fixture();
    group.members[1].nickname = "小鱼，尾巴".into();
    let line = "我刚把冰箱里剩下的麦茶都拿出来了，@小鱼，尾巴 记得把昨天楼下那群等雨停的人也都喊来一起喝一杯再回家吧！";
    let mut pieces = group_directive_draft(&format!("[[QREF:1]]{line}"))
        .pieces(false, false, &["first".into()], false);
    let ranges = |text: &str| social::mention_ranges(text, "card_0", &group);
    pace_group_bubbles(&mut pieces, ranges);
    assert_eq!(pieces.len(), 2);
    assert_eq!(pieces.iter().map(|piece| piece.content.as_str()).collect::<String>(), line);
    assert_eq!(pieces[0].reply_to.as_deref(), Some("first"));
    assert!(pieces[1].reply_to.is_none());
    assert!(pieces[1].content.starts_with("@小鱼，尾巴 "));
    let mentions = pieces.iter()
        .flat_map(|piece| social::mentions(&piece.content, "card_0", &group))
        .collect::<Vec<_>>();
    assert_eq!(mentions[0].label, "@小鱼，尾巴");
}

#[test]
fn long_group_bubble_prefers_sentence_ends_and_keeps_splitting_until_short() {
    let sentences = [
        "我刚刚下楼看了眼，外面刮着大风还在下雨你们先别急着出门。",
        "昨天那把绿色雨伞我帮你留在门口的架子上，顺手把带子系起来了！",
        "等晚一点雨停了我们再一起下去逛逛买点热乎的东西回来吃吧？",
        "楼下那间便利店的灯和门口的牌子都还亮着，看起来应该还没有打烊。",
    ];
    let mut pieces = group_directive_draft(&sentences.concat()).pieces(false, false, &[], false);
    pace_group_bubbles(&mut pieces, |_| vec![]);
    assert_eq!(pieces.iter().map(|piece| piece.content.as_str()).collect::<Vec<_>>(), sentences);
}
