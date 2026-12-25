use super::*;

#[test]
fn group_formatter_renders_history_quotes_reactions_time_gap_last_spoke_and_away() {
    let (card, mut group, speaker) = prompt_fixture();
    let base = 1_796_663_400_000;
    group.members[0].last_spoke_at_ms = Some(base); // 2h ago relative to `now` below
    let u0 = message("u0", None, "我", "今晚谁来带路");
    let mut ai_reply_user = message("a0", Some("card_0"), "晚晚", "我来吧");
    ai_reply_user.reply_to_message_id = Some("u0".into());
    ai_reply_user.sent_at_ms = base;
    let mut ai_reply_ai = message("a1", Some("card_1"), "群友1", "顺便带上伞");
    ai_reply_ai.reply_to_message_id = Some("a0".into());
    ai_reply_ai.sent_at_ms = base + 5_000;
    ai_reply_ai.reactions.push(GroupReactionDto {
        card_id: "card_2".into(),
        emoji: "👍".into(),
        message_id: None,
    });
    let now = base + 2 * 60 * 60_000;
    let mut u1 = message("u1", None, "我", "我刚才是不是漏看那句");
    u1.reply_to_message_id = Some("a1".into());
    u1.sent_at_ms = now;

    let rows = [u0, ai_reply_user, ai_reply_ai, u1];
    let away = [
        formatter::AwayMember { name: "群友3".into(), status: "忙碌" },
        formatter::AwayMember { name: "群友4".into(), status: "睡眠中" },
    ];
    let prompt = formatter::format(
        &card,
        &group,
        &rows,
        formatter::Current { search_user_id: Some("u1"), bubbles: 2, away_members: &away, ..base_current(&speaker, now) },
    );
    // Assistant turns preserve no [date hh:mm | name] prefix or own [回复 ...] leak,
    // while keeping [回复 ...] prefixes on non-own ("user" role) turns.
    let wire: Vec<_> = prompt.turns.iter().map(|t| (t.role.as_str(), t.content.as_str())).collect();
    assert_eq!(wire[1].0, "assistant");
    assert!(!wire[1].1.contains("| 晚晚]"));
    assert_eq!(wire[1].1, "我来吧");
    assert!(!wire[1].1.contains("2026-12-08"));
    assert!(wire[2].1.contains(r#"群友1]: [回复 晚晚: "我来吧"] 顺便带上伞"#));
    assert!(wire[2].1.contains(r#"我]: [回复 群友1: "顺便带上伞"] 我刚才是不是漏看那句"#));

    // Depth-0 LUNA_CONTEXT carries recent_reactions, time_gap, my_last_spoke_ago, and away_members.
    assert!(prompt.tail.contains(r#""recent_reactions":[{"by":"群友2","emoji":"👍","excerpt":"顺便带上伞","to":"群友1"}]"#));
    assert!(prompt.tail.contains(r#""time_gap":{"#));
    assert!(prompt.tail.contains(r#""my_last_spoke_ago":"2小时前""#));
    assert!(prompt.tail.contains(r#""away_members":[{"name":"群友3","status":"忙碌"},{"name":"群友4","status":"睡眠中"}]"#));

    // Unspoken member reports "未发过言", and < 5 min gaps omit time_gap.
    let mut rows = rows;
    rows[2].sent_at_ms = now - 25_000;
    let mut silent_card = card.clone();
    silent_card.id = "card_5".into();
    silent_card.relationship_baseline = "私聊里非常亲近，彼此叫专属昵称".into();
    let silent_prompt = formatter::format(
        &silent_card,
        &group,
        &rows,
        formatter::Current { search_user_id: Some("u1"), ..base_current(&speaker, now) },
    );
    assert!(silent_prompt.tail.contains(r#""my_last_spoke_ago":"未发过言""#));
    assert!(!silent_prompt.tail.contains(r#""time_gap""#));
    assert!(!silent_prompt.system.contains("<relationship_start>"));
    assert!(!silent_prompt.system.contains("私聊里非常亲近"));

    // >= 5 min and < 20 min emits human-readable elapsed without elapsed_seconds.
    rows[2].sent_at_ms = now - 7 * 60_000;
    let gap_prompt = formatter::format(
        &silent_card,
        &group,
        &rows,
        formatter::Current { search_user_id: Some("u1"), ..base_current(&speaker, now) },
    );
    assert!(gap_prompt.tail.contains(r#""time_gap":{"elapsed":"7分钟"}"#));
    assert!(!gap_prompt.tail.contains("elapsed_seconds"));
}

#[test]
fn bidirectional_photo_desc_and_group_state_and_remember_directives() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let (card, group, _) = prompt_fixture();
    let group_id = group.group.group_id.as_str();
    let at = 1_796_698_800_000;
    store
        .write_with(|db| {
            seed(db)?;
            let mut user_photo = message("u_photo", None, "我", "刚拍的窗台");
            user_photo.photo_count = 1;
            storage::insert(db, group_id, "t_u", user_photo)?;
            assert!(storage::set_photo_desc(db, group_id, "u_photo", "一只橘猫趴在阳光下的窗台上")?);

            let mut ai_photo = message("a_photo", Some("card_0"), "晚晚", "给你看我画的");
            ai_photo.photo_count = 1;
            ai_photo.photo_desc = Some("harbor sketch with a blue boat".into());
            storage::insert(db, group_id, "t_a", ai_photo)?;
            Ok(())
        })
        .unwrap();

    let rows = store
        .read_with(|db| storage::page(db, group_id, None, 10))
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(formatter::body(&rows[0]).contains("[图片: 一只橘猫趴在阳光下的窗台上]"));
    assert!(formatter::body(&rows[1]).contains("[图片: harbor sketch with a blue boat]"));
    assert!(formatter::body(&message("bare", None, "我", "")).is_empty());
    let mut bare_photo = message("bare_p", None, "我", "");
    bare_photo.photo_count = 1;
    assert_eq!(formatter::body(&bare_photo), "[图片]");

    let mut draft = group_directive_draft(
        "我去洗个澡先\n[[STATE:浴室|准备去洗澡|轻松]]\n[[REMEMBER:饮品偏好|用户喜欢喝无糖乌龙茶]]",
    );
    let state_update = draft.take_state_update();
    let remember_notes = draft.take_remember_notes();
    assert!(state_update.is_some());
    assert_eq!(remember_notes.len(), 1);
    let pieces = draft.pieces(false, false, &[], false);
    assert_eq!(pieces.len(), 1);
    assert_eq!(pieces[0].content, "我去洗个澡先");

    store.ensure_role(&card.id).unwrap();
    let user_msg = message("u_msg", None, "我", "我其实只喝无糖乌龙茶，你们记得点单时别加糖");
    execution::apply_reply_side_effects(
        &store,
        group_id,
        &card,
        &user_msg,
        &user_msg.content,
        state_update,
        remember_notes,
        at,
        None,
    );
    store
        .read_with(|db| {
            let live = crate::living_timeline::read_live(db, &card.id)?.unwrap();
            assert_eq!(live.location, "浴室");
            assert_eq!(live.activity, "准备去洗澡");
            assert_eq!(live.mood, "轻松");

            let (scope, is_private): (String, bool) = db.query_row(
                "SELECT source_scope,is_private FROM memories WHERE card_id=?1 AND topic='饮品偏好'",
                [&card.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            assert_eq!(scope, "group:group_test");
            assert!(!is_private);
            Ok(())
        })
        .unwrap();
}

#[test]
fn group_interrupted_mid_wave_and_self_followup_depth0_and_followup_stripping() {
    let (card, group, speaker) = prompt_fixture();
    let user = message("u1", None, "我", "等会儿先聊聊这个");
    let rows = [user];
    let make = |interrupted_mid_wave, self_followup| {
        formatter::format(
            &card,
            &group,
            &rows,
            formatter::Current { search_user_id: Some("u1"), bubbles: 2, interrupted_mid_wave, self_followup, ..base_current(&speaker, rows[0].sent_at_ms) },
        )
    };
    let normal = make(false, false);
    let interrupted = make(true, false);
    let followup = make(false, true);
    assert_eq!(normal.system.as_bytes(), interrupted.system.as_bytes());
    assert_eq!(normal.system.as_bytes(), followup.system.as_bytes());
    assert!(!normal.tail.contains("interrupted_mid_wave"));
    assert!(!normal.tail.contains("self_followup"));
    assert!(interrupted.tail.contains(r#""interrupted_mid_wave":true"#));
    assert!(followup.tail.contains(r#""self_followup":true"#));

    let mut first_draft = group_directive_draft("等一下我去翻照片\n[[FOLLOWUP]]");
    assert!(first_draft.take_followup());
    let first_pieces = first_draft.pieces(false, false, &[], false);
    assert_eq!(first_pieces.len(), 1);
    assert_eq!(first_pieces[0].content, "等一下我去翻照片");

    // In a self_followup turn, any secondary [[FOLLOWUP]] is stripped silently.
    let mut nested = group_directive_draft("补完这一句\n[[FOLLOWUP]]");
    let _ = nested.take_followup();
    let nested_pieces = nested.pieces(false, false, &[], false);
    assert_eq!(nested_pieces.len(), 1);
    assert_eq!(nested_pieces[0].content, "补完这一句");

    let legacy: GroupTurnPlanDto = serde_json::from_str(
        r#"{"turn_id":"t","user_message_id":"u","mode":"respond","speakers":[],"reactions":[],"late_lurker":null,"ai_sticker_budget":1}"#,
    )
    .unwrap();
    assert!(!legacy.interrupted_mid_wave);
    assert!(!legacy.self_followup);
}

#[test]
fn group_hysteresis_cut_keeps_wire_prefix_identical_for_many_turns_after_36kb_overflow() {
    let _identity = crate::api::provider_config::STATE_TEST_LOCK.lock().unwrap();
    let (card, group, speaker) = prompt_fixture();
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let id = "group_test";
    let pad = "群聊历史正文缓存测试".repeat(38);
    store
        .write_with(|db| {
            seed(db)?;
            for position in 1..=36 {
                let row = message(
                    &format!("m_{position}"),
                    (position % 2 == 0).then_some("card_0"),
                    if position % 2 == 0 { "晚晚" } else { "我" },
                    &format!("第{position}句 {pad}"),
                );
                storage::insert(db, id, &format!("t_{position}"), row)?;
            }
            Ok(())
        })
        .unwrap();

    // Crossing 36_000 bytes during begin() steps history_cut_position down to ~26_000 bytes.
    execution::append(
        &store,
        id,
        GroupUserMessageInput {
            message_id: "overflow_trigger".into(),
            sender_name: "我".into(),
            content: format!("触发步进截断 {pad}"),
            mentioned_card_ids: vec![],
            is_mention_all: false,
            sticker: None,
            photo_count: 0,
            reply_to_message_id: None,
            local_offset_minutes: 540,
        },
    )
    .unwrap();

    let (initial_cut, initial_start) = store
        .read_with(|db| {
            let tx = db.unchecked_transaction()?;
            let cut: i64 = tx.query_row(
                "SELECT history_cut_position FROM chat_groups WHERE group_id=?1",
                [id],
                |row| row.get(0),
            )?;
            let window = storage::prompt_window(&tx, id)?;
            Ok((cut, window.messages[0].position))
        })
        .unwrap();
    assert!(initial_cut > 1 && initial_cut == initial_start);

    let wire = |turn_id: &str| {
        store
            .read_with(|db| {
                let tx = db.unchecked_transaction()?;
                let window = storage::prompt_window(&tx, id)?;
                Ok(formatter::format(
                    &card,
                    &group,
                    &window.messages,
                    formatter::Current { search_user_id: Some(turn_id), ..base_current(&speaker, 1_796_663_400_000) },
                ))
            })
            .unwrap()
    };

    let base_prompt = wire("overflow_trigger");
    let base_prefix = group_wire_prefix(
        ApiProtocol::Anthropic,
        &base_prompt.system,
        &base_prompt.turns,
        &base_prompt.tail,
    );

    // Over several subsequent short turns (<36KB total), cut stays locked and prefix bytes stay identical.
    for step in 1..=6 {
        let user_id = format!("follow_{step}");
        execution::append(
            &store,
            id,
            GroupUserMessageInput {
                message_id: user_id.clone(),
                sender_name: "我".into(),
                content: format!("短消息 {step}"),
                mentioned_card_ids: vec![],
                is_mention_all: false,
                sticker: None,
                photo_count: 0,
                reply_to_message_id: None,
                local_offset_minutes: 540,
            },
        )
        .unwrap();
        let next_cut: i64 = store
            .read_with(|db| {
                db.query_row(
                    "SELECT history_cut_position FROM chat_groups WHERE group_id=?1",
                    [id],
                    |row| row.get(0),
                )
                .map_err(Into::into)
            })
            .unwrap();
        assert_eq!(next_cut, initial_cut);
        let next_prompt = wire(&user_id);
        let next_prefix = group_wire_prefix(
            ApiProtocol::Anthropic,
            &next_prompt.system,
            &next_prompt.turns,
            &next_prompt.tail,
        );
        assert!(next_prefix.starts_with(&base_prefix));
    }
}

#[test]
fn group_context_dedups_static_rules_members_and_caps_quote_targets_at_5x28() {
    let (card, mut group, mut speaker) = prompt_fixture();
    speaker.after_card_id = Some("card_1".into());
    let rows: Vec<_> = (1..=8)
        .map(|i| {
            let sender = (i % 2 == 0).then_some("card_1");
            message(
                &format!("msg_{i}"),
                sender,
                if sender.is_some() { "群友1" } else { "我" },
                &format!("第{i}条超过二十八个字符的长聊天消息正文内容用来测试截断效果"),
            )
        })
        .collect();
    let prompt_default_nick = formatter::format(
        &card,
        &group,
        &rows,
        formatter::Current { search_user_id: Some("msg_7"), quoted: Some(&rows[0]), ..base_current(&speaker, 1_796_663_400_000) },
    );
    assert!(prompt_default_nick.system.contains("提到群友用完整群昵称"));
    assert!(prompt_default_nick.system.contains("sticker_requested 为 true"));
    assert!(!prompt_default_nick.tail.contains("\"mention_names\""));
    assert!(!prompt_default_nick.tail.contains("\"peer_exchange\""));
    assert!(!prompt_default_nick.tail.contains("\"user_nickname\""));
    let json_ctx: serde_json::Value = serde_json::from_str(
        prompt_default_nick
            .tail
            .strip_prefix("[[LUNA_CONTEXT:")
            .and_then(|s| s.strip_suffix("]]"))
            .unwrap(),
    )
    .unwrap();
    assert!(json_ctx.get("status").is_some() && json_ctx.get("turn").is_some());
    let targets = json_ctx["turn"]["quote_targets"].as_array().unwrap();
    assert_eq!(targets.len(), 6);
    assert!(targets
        .iter()
        .all(|t| t["excerpt"].as_str().unwrap().chars().count() <= 28));
    assert_eq!(
        prompt_default_nick.quote_ids,
        ["msg_8", "msg_7", "msg_6", "msg_5", "msg_4", "msg_1"]
    );

    group.group.user_group_nickname = "阿茶".into();
    group.effective_user_name = "阿茶".into();
    let prompt_custom_nick = formatter::format(
        &card,
        &group,
        &rows,
        formatter::Current { search_user_id: Some("msg_7"), quoted: Some(&rows[0]), ..base_current(&speaker, 1_796_663_400_000) },
    );
    assert!(prompt_custom_nick.tail.contains(r#""user_nickname":"阿茶""#));
}

#[test]
fn w1_unwraps_bracketed_mentions_and_purifies_persisted_history() {
    let (mut card, mut group, mut speaker) = prompt_fixture();
    card.id = "card_a".into();
    card.name = "晚晚".into();
    group.effective_user_name = "阿茶".into();
    group.members = vec![
        GroupMemberDto {
            card_id: "card_a".into(),
            nickname: "晚晚".into(),
            joined_at_ms: 0,
            role_summary: String::new(),
            last_spoke_at_ms: None,
        },
        GroupMemberDto {
            card_id: "card_b".into(),
            nickname: "Claude".into(),
            joined_at_ms: 0,
            role_summary: String::new(),
            last_spoke_at_ms: None,
        },
    ];

    assert_eq!(
        social::unwrap_bracketed_mentions("[@Claude]在吗", "card_a", &group),
        "@Claude 在吗"
    );
    assert_eq!(
        social::unwrap_bracketed_mentions(
            "[[@Claude]]，【@阿茶】晚上好 [笑死] [关于 @Claude]",
            "card_a",
            &group
        ),
        "@Claude，@阿茶 晚上好 [笑死] [关于 @Claude]"
    );

    let history_rows = vec![
        message("m1", None, "我", "今晚谁值班"),
        message("m2", Some("card_b"), "Claude", "[[@晚晚]]来接一下 [@阿茶]一起看 [笑死]"),
    ];
    speaker.card_id = "card_a".into();
    speaker.after_card_id = None;
    let prompt = formatter::format(
        &card,
        &group,
        &history_rows,
        formatter::Current { search_user_id: Some("m1"), ..base_current(&speaker, 1_796_663_120_000) },
    );
    assert!(prompt.system.contains("点名直接写 @昵称（不套方括号"));
    assert!(prompt.turns.iter().any(|t| t.content.contains("@晚晚 来接一下 @阿茶 一起看 [笑死]")));
    assert!(!prompt.turns.iter().any(|t| t.content.contains("[[@晚晚]]") || t.content.contains("[@阿茶]")));
}

#[test]
fn w1_strips_inline_quote_prefixes_backfills_reply_to_and_cleans_body() {
    let (_, mut group, _) = prompt_fixture();
    group.effective_user_name = "阿茶".into();
    let msg_ai = message("msg_ai_1", Some("card_b"), "Claude", "[回复 阿茶: \"早点睡\"] 夜猫子上线了");
    let msg_user = message("msg_user_2", None, "我", "今晚一起打游戏吗？");
    // formatter::body strips leaked inline quote prefixes on stored AI messages.
    assert_eq!(formatter::body(&msg_ai), "夜猫子上线了");

    let (stripped, quote) = formatter::strip_inline_quote_prefix(r#"【回复 阿茶：“今晚一起打游戏”】算我一个"#);
    assert_eq!(stripped, "算我一个");
    let (who, excerpt) = quote.unwrap();
    assert_eq!(who, "阿茶");
    assert_eq!(excerpt, "今晚一起打游戏");

    let resolved = formatter::resolve_inline_quote_target(
        &who,
        &excerpt,
        &["msg_user_2".into(), "msg_ai_1".into()],
        &[&msg_ai, &msg_user],
        &group,
    );
    assert_eq!(resolved.as_deref(), Some("msg_user_2"));

    // Normal bracketed text with no 回复 speaker: is left untouched.
    let (plain, no_quote) = formatter::strip_inline_quote_prefix("[回复率还行] 真的吗");
    assert_eq!(plain, "[回复率还行] 真的吗");
    assert!(no_quote.is_none());
}

#[test]
fn w1_strips_timestamped_speaker_system_events_and_recalled_placeholders() {
    let (mut card, mut group, _) = prompt_fixture();
    card.id = "card_a".into();
    card.name = "晚[晚]|".into();
    group.effective_user_name = "阿茶".into();
    group.members = vec![
        GroupMemberDto {
            card_id: "card_a".into(),
            nickname: "晚[晚]|".into(),
            joined_at_ms: 0,
            role_summary: String::new(),
            last_spoke_at_ms: None,
        },
        GroupMemberDto {
            card_id: "card_b".into(),
            nickname: "群友B".into(),
            joined_at_ms: 0,
            role_summary: String::new(),
            last_spoke_at_ms: None,
        },
    ];

    let raw = concat!(
        "[群动态 | 2026-12-10 20:20]: 阿茶 拍了拍 你\n",
        "【群动态】：群友B 加入了群聊\n",
        "[2026-12-10 20:20 | 群友B]: 这句替别人说的话要删\n",
        "【2026-12-10 20:20｜晚晚】：这句是我的话\n",
        "［已撤回一条消息］\n",
        "前面 [已撤回一条消息] 后面\n",
        "保留 `[已撤回一条消息]` 反引号\n",
        "```text\n",
        "[已撤回一条消息]\n",
        "```"
    );
    let cleaned = formatter::clean_reply(raw, &card, &group);
    assert_eq!(
        cleaned,
        "这句是我的话\n前面 后面\n保留 `[已撤回一条消息]` 反引号\n```text\n[已撤回一条消息]\n```"
    );

    let own_cleaned = formatter::clean_own_label(
        "[2026-12-10 20:20 | 晚晚]: 你好\n【已撤回一条消息】\n继续说",
        [&card.name, &String::new(), &String::new()],
    );
    assert_eq!(own_cleaned, "你好\n继续说");
}

#[test]
fn group_schedule_headers_are_cleaned_in_delivery_and_assistant_history_only() {
    let (card, group, _) = prompt_fixture();
    let safe = concat!(
        "[24:10]: 不可能的时刻\n",
        "[2026-02-30 23:10]: 不可能的日期\n",
        "[23:10] 没有冒号，不当作发言头\n",
        "[晚晚（睡眠中心）]：不是状态标签\n",
        "[回复率还行] 不该删\n",
        "【回复率：不错】 不该删\n",
        "`[晚晚(睡眠中)]: 示例`\n",
        "~~~text\n[晚晚(睡眠中)]: 代码里的标签\n[23:10]: 代码里的时间\n~~~"
    );
    let raw = format!(
        "[晚晚(睡眠中)]: 刚来\n【2026-12-11 23:10｜晚晚（忙碌）】：在呢\n\
         [2026-12-11 23:10]: [回复晚晚: \"刚来\"] 听见了\n\
          ［23:10］：还在\n【睡觉中】[23:11]: [回复 晚晚: \"刚来\"] 我也听到了\n{safe}"
    );
    let delivery = formatter::clean_reply(&raw, &card, &group);
    let expected = format!("刚来\n在呢\n听见了\n还在\n我也听到了\n{safe}");
    assert!(delivery.contains("[回复晚晚: \"刚来\"] 听见了"));
    assert_eq!(formatter::body(&message("ai", Some(&card.id), "晚晚", &raw)), expected);
    assert_eq!(formatter::body(&message("user", None, "晚晚", &raw)), raw);
    let (cleaned, target) = formatter::strip_inline_quote_prefix(r#"【回复晚晚：“刚来”】听见了"#);
    assert_eq!(cleaned, "听见了");
    let (who, excerpt) = target.unwrap();
    let source = message("quoted", Some(&card.id), "晚晚", "刚来");
    assert_eq!(formatter::resolve_inline_quote_target(
        &who, &excerpt, &["quoted".into()], &[&source], &group,
    ).as_deref(), Some("quoted"));
    assert_eq!(formatter::clean_reply(&format!("[群友1(睡觉中)]: 假冒发言\n{safe}"), &card, &group), safe);
}

#[test]
fn group_prompt_removes_model_typo_and_keeps_dynamic_hints_in_luna_context_only() {
    let (card, group, speaker) = prompt_fixture();
    let user = message("user", None, "你", "周末去公园散步吧");
    let rows = [user.clone()];
    let mut mem = storage::SocialContext::default();
    mem.expressions = vec![crate::memory::ExpressionHabit {
        situation: "约出门时".into(),
        style: "会顺口说「走起」".into(),
    }];
    let prompt = formatter::format(
        &card,
        &group,
        &rows,
        formatter::Current { search_user_id: Some("user"), local_offset_minutes: user.local_offset_minutes, recall_allowed: true, memory: mem, ..base_current(&speaker, user.sent_at_ms) },
    );
    assert!(!prompt.system.contains("RECALL:typo"));
    assert!(!prompt.system.contains("RECALL:slip"));
    assert!(prompt.tail.contains("RECALL:slip"));
    assert!(!prompt.system.contains("走起"));
    assert!(prompt.tail.contains("learned_expressions"));
    assert!(prompt.tail.contains("走起"));
}

#[test]
fn only_standalone_farewells_end_the_exchange() {
    for end in ["晚安", "我去睡了", "明天见", "先不聊了", "Good Night", "Bye", "不用回了", "我先去忙了"] {
        for tail in ["", "。", "～", "…", "！", "👋", "😴"] {
            let line = format!(" {end}{tail} ");
            assert!(director::is_farewell(&line) && director::quiet_text(&line));
        }
        for tail in ["？", "?", "，还有件事", "\n明天几点？", "是什么意思", "了吗", "我说着玩的"] {
            assert!(!director::is_farewell(&format!("{end}{tail}")));
        }
    }
    assert!(!director::quiet_text("好？"));
}

#[test]
fn earlier_peer_exchange_is_directional_and_disappears_on_recall() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    store.write_with(|db| {
        seed(db)?;
        db.execute("INSERT INTO group_member_relations VALUES('group_test','card_0','card_1','常聊旧地图',1)",[])?;
        storage::insert(db,"group_test","turn",message("source",Some("card_1"),"群友1","带上旧地图"))?;
        let mut reply=message("answer",Some("card_0"),"晚晚","我来找路");
        reply.reply_to_message_id=Some("source".into());
        storage::insert(db,"group_test","turn",reply)?;
        let query=crate::memory::RecallQuery::new(false,[("周末",None)]);
        let read=|card|storage::social_context(db,"group_test",card,"2026-12-09",&query).map(|m|serde_json::json!(m).to_string());
        let first=read("card_0")?;
        assert!(first.contains("带上旧地图") && first.contains("我来找路"),"{first}");
        assert!(!read("card_1")?.contains("earlier_exchanges"));
        db.execute("UPDATE group_messages SET recalled=1 WHERE message_id='source'",[])?;
        assert!(!read("card_0")?.contains("earlier_exchanges"));
        Ok(())
    }).unwrap();
}

#[test]
fn group_photo_attribution_assistant_fallback_and_synthetic_isolation() {
    let (card, mut group, speaker) = prompt_fixture();
    group.members[1].nickname = "Luna".into();
    group.members[2].nickname = "Momo".into();
    let img = |id: Option<&str>, data: &str| crate::api::chat_completion::ChatImageInput {
        mime_type: "image/png".into(),
        base64_data: data.into(),
        file_path: None,
        is_sticker: Some(false),
        source_message_id: id.map(str::to_owned),
    };

    // 1. Visible user photo, own assistant photo, off-window quoted photo, and bubble-level @addressed.
    let mut off_window = message("q_off", Some("card_2"), "Momo", "很久前的海边");
    off_window.photo_count = 1;
    off_window.photo_desc = Some("sunset beach".into());

    let mut u_hist = message("u_hist", None, "我", "@Luna 看这张");
    u_hist.mentioned_card_ids = vec!["card_1".into()];
    u_hist.photo_count = 1;
    u_hist.photo_desc = Some("window cat".into());

    let mut a_self = message("a_self", Some("card_0"), "晚晚", "这是我之前拍的");
    a_self.photo_count = 1;
    a_self.photo_desc = Some("my tea cup".into());

    let mut peer = message("p_old", Some("card_1"), "Luna", "@Momo 收到");
    peer.mentioned_card_ids = vec!["card_2".into()];

    let mut u_curr = message("u_curr", None, "我", "@所有人 对比一下");
    u_curr.is_mention_all = true;
    u_curr.reply_to_message_id = Some("q_off".into());

    let rows = [u_hist, a_self, peer, u_curr];
    let prompt = formatter::format(
        &card,
        &group,
        &rows,
        formatter::Current {
            search_user_id: Some("u_curr"),
            quoted: Some(&off_window),
            photos: vec![
                img(Some("u_hist"), "VV9ISVNU"),
                img(Some("a_self"), "QV9TRUxG"),
                img(Some("q_off"), "UV9PRkY="),
            ],
            ..base_current(&speaker, rows[3].sent_at_ms)
        },
    );

    // Bubble-level addressed_names, is_peer, and is_mention_all are preserved.
    let hist_bubbles = prompt.turns[0].bubbles.as_ref().unwrap();
    assert_eq!(hist_bubbles[0].addressed_names.as_deref(), Some(&["Luna".to_owned()][..]));
    assert_eq!(hist_bubbles[0].is_peer, None);
    assert_eq!(hist_bubbles[0].images.len(), 1);
    assert_eq!(hist_bubbles[0].images[0].base64_data, "VV9ISVNU");
    assert_eq!(hist_bubbles[0].photo_caption.as_deref(), Some("window cat"));

    let assistant_bubbles = prompt.turns[1].bubbles.as_ref().unwrap();
    assert!(assistant_bubbles[0].images.is_empty());
    assert!(assistant_bubbles[0].has_unencoded_photo);
    assert_eq!(assistant_bubbles[0].photo_caption.as_deref(), Some("my tea cup"));

    let tail_bubbles = prompt.turns[2].bubbles.as_ref().unwrap();
    assert_eq!(tail_bubbles[0].is_peer, Some(true));
    assert_eq!(tail_bubbles[0].addressed_names.as_deref(), Some(&["Momo".to_owned()][..]));
    assert!(!tail_bubbles[0].is_current_turn);
    assert!(tail_bubbles[1].is_mention_all);
    assert!(tail_bubbles[1].is_current_turn);
    assert!(prompt.turns[2].images.iter().any(|p| p.source_message_id.as_deref() == Some("a_self")));
    assert!(prompt.turns[2].images.iter().any(|p| p.source_message_id.as_deref() == Some("q_off")));

    // Mixed old peer + current user batch populates LUNA_CONTEXT.turn.current_turn.
    assert!(prompt.tail.contains(r#""current_turn":{"earlier_count":1,"new_messages":["#));

    // Wire payload puts assistant photo under [你此前发出的图片] and off-window quote under [所引用历史消息的附图].
    let wire = String::from_utf8(group_wire_prefix(
        ApiProtocol::OpenAiCompatible,
        &prompt.system,
        &prompt.turns,
        &prompt.tail,
    ))
    .unwrap();
    // Full rendered turn check via message_flow normalization (prefix stops before final turn).
    let canonical = crate::api::chat_completion::message_flow::normalize_turns(&prompt.turns);
    assert_eq!(canonical[2].fallback_images.len(), 2);
    assert_eq!(
        canonical[2].fallback_images[0].0,
        crate::api::chat_completion::message_flow::FALLBACK_LABEL_ASSISTANT_PHOTO
    );
    assert_eq!(
        canonical[2].fallback_images[1].0,
        crate::api::chat_completion::message_flow::FALLBACK_LABEL_QUOTED_HISTORY
    );
    assert!(wire.contains("[图片: window cat]"));
    assert!(wire.contains("[图片: my tea cup]"));

    // 2. Legacy unattributed photo attaches to last real non-synthetic user bubble, NEVER to "接续当前群聊。".
    let trail_rows = [
        message("u_real", None, "我", "刚拍的猫"),
        message("a_last", Some("card_0"), "晚晚", "让我看看"),
    ];
    let trail_prompt = formatter::format(
        &card,
        &group,
        &trail_rows,
        formatter::Current {
            photos: vec![img(None, "TEVHQUNZ")],
            ..base_current(&speaker, trail_rows[1].sent_at_ms)
        },
    );
    let last_turn = trail_prompt.turns.last().unwrap();
    assert_eq!(
        last_turn.bubbles.as_ref().unwrap()[0].kind,
        crate::api::chat_completion::ChatBubbleKind::SyntheticTrigger
    );
    assert!(last_turn.bubbles.as_ref().unwrap()[0].images.is_empty());
    assert!(last_turn.images.is_empty());
    assert_eq!(trail_prompt.turns[0].bubbles.as_ref().unwrap()[0].images.len(), 1);
    assert_eq!(trail_prompt.turns[0].bubbles.as_ref().unwrap()[0].images[0].base64_data, "TEVHQUNZ");

    // 3. Real human search turns strictly exclude peer AI bubbles and synthetic triggers.
    assert!(formatter::user_search_turns(&trail_rows, "a_last", &group).is_empty());
    let search = formatter::user_search_turns(&rows, "u_curr", &group);
    assert_eq!(search.len(), 2);
    assert!(search.iter().all(|t| t.bubbles.as_ref().unwrap()[0].is_peer != Some(true)));

    // 4. Uncaptioned attached photo omits duplicate [图片] with vision and restores [图片]
    //    after clear_turn_images (non-vision fallback); system/recalled bubbles reject photos.
    let mut uncaptioned = message("u_nocap", None, "我", "快看");
    uncaptioned.photo_count = 1;
    let mut sys_event = message("sys_ev", None, "我", "改了群名");
    sys_event.is_system_event = true;
    let mut recalled_msg = message("rec_msg", None, "我", "撤回内容");
    recalled_msg.recalled = true;
    let mut nv_prompt = formatter::format(
        &card,
        &group,
        &[uncaptioned, sys_event, recalled_msg],
        formatter::Current {
            search_user_id: Some("u_nocap"),
            photos: vec![
                img(Some("u_nocap"), "Tk9DQVA="),
                img(Some("sys_ev"), "U1lT"),
                img(Some("rec_msg"), "UkVD"),
            ],
            ..base_current(&speaker, rows[3].sent_at_ms)
        },
    );
    let nv_bubbles = nv_prompt.turns[0].bubbles.as_ref().unwrap();
    assert_eq!(nv_bubbles[0].images.len(), 1);
    assert!(nv_bubbles[0].has_unencoded_photo);
    assert!(nv_bubbles[1].images.is_empty());
    assert!(nv_bubbles[2].images.is_empty());
    let with_vision = crate::api::chat_completion::message_flow::normalize_turns(&nv_prompt.turns);
    assert_eq!(
        crate::api::chat_completion::message_flow::render_bubble_body(
            &with_vision[0].bubbles[0],
            "user",
            false,
        ),
        "快看"
    );
    crate::api::chat_completion::message_flow::clear_turn_images(&mut nv_prompt.turns[0]);
    let no_vision = crate::api::chat_completion::message_flow::normalize_turns(&nv_prompt.turns);
    assert_eq!(
        crate::api::chat_completion::message_flow::render_bubble_body(
            &no_vision[0].bubbles[0],
            "user",
            false,
        ),
        "快看\n[图片]"
    );
}
