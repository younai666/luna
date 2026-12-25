use super::*;

#[test]
fn expressions_count_across_batches_isolate_scopes_filter_profanity_and_cool_down_10_turns() {
    let fixture = Fixture::new();
    let store = fixture.open();

    // Batch 1 in DM conv1: filters profanity/venting and caps to 2 items.
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "最近加班好多，周末终于能喝杯咖啡啦。", TODAY),
        1_000,
    );
    let plan1 = incremental(&store, CHAT, TODAY);
    let raw1 = json!({
        "entries": [],
        "threads": [],
        "expressions": [
            {"situation": "对方吐槽加班时", "style": "卧槽太惨了"},
            {"situation": "聊到咖啡时", "style": "句尾爱带个「呀」"},
            {"situation": "平时道别时", "style": "说「早点歇着」"},
            {"situation": "随便聊天时", "style": "第三条应被截断"}
        ]
    })
    .to_string();
    let obs1 = plan1.input().validate(&raw1).unwrap();
    // Hardcoded BLOCKED_WORDS list was removed; validate keeps first 2 proposed habits.
    assert_eq!(obs1.expressions.len(), 2);
    assert_eq!(obs1.expressions[0].style, "卧槽太惨了");
    assert_eq!(obs1.expressions[1].style, "句尾爱带个「呀」");
    store.commit_observation(&plan1, obs1, 1_500, None).unwrap();

    // Same expression appearing only once (seen_count = 1) must NOT activate yet.
    let first_draw = store
        .context(CARD, Some(CHAT), 0, TODAY, "喝咖啡")
        .unwrap()
        .learned_expressions;
    assert!(first_draw.is_empty());

    // Repeating within the exact same batch key must not double-count;
    // a different DM conversation (chat_2) increments seen_count to 2 and activates.
    append(
        &store,
        "chat_2",
        CARD,
        exchange(1, "今天也去买了杯冰美式咖啡。", TODAY),
        2_000,
    );
    let plan2 = incremental(&store, "chat_2", TODAY);
    let raw2 = json!({
        "entries": [],
        "threads": [],
        "expressions": [
            {"situation": "聊到喝咖啡时", "style": "句尾爱带个「呀」"}
        ]
    })
    .to_string();
    let obs2 = plan2.input().validate(&raw2).unwrap();
    store.commit_observation(&plan2, obs2, 2_500, None).unwrap();

    // Group scope must stay strictly isolated from DM scope.
    store.read_with(|db| {
        let group_hits = store.select_expressions(db, super::super::ExpressionScope::Group, "group_a", "喝咖啡")?;
        assert!(group_hits.is_empty());
        Ok(())
    }).unwrap();

    // Turn 1: activated expression is drawn in DM!
    let turn1 = store
        .context(CARD, Some(CHAT), 0, TODAY, "喝咖啡")
        .unwrap()
        .learned_expressions;
    assert_eq!(turn1.len(), 1);
    assert_eq!(turn1[0].style, "句尾爱带个「呀」");

    // Next 10 turns (turns 2..=11): cooled down, must NOT be drawn.
    for t in 2..=11 {
        let cooled = store
            .context(CARD, Some(CHAT), 0, TODAY, "喝咖啡")
            .unwrap()
            .learned_expressions;
        assert!(cooled.is_empty(), "turn {t} should still be cooled down");
    }

    // Turn 12: 10-turn cooldown elapsed, eligible again!
    let turn12 = store
        .context(CARD, Some(CHAT), 0, TODAY, "喝咖啡")
        .unwrap()
        .learned_expressions;
    assert_eq!(turn12.len(), 1);
    assert_eq!(turn12[0].style, "句尾爱带个「呀」");
}

#[test]
fn generic_terms_are_filtered_and_pure_tag_recall_requires_two_words_or_one_entity() {
    for generic in [
        "回家", "吃饭", "睡觉", "今天", "昨天", "明天", "开心", "难过", "累了", "觉得", "感觉", "真的",
    ] {
        assert!(super::super::terms::terms(generic).is_empty(), "{generic} should be filtered");
    }

    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        exchange(1, "周末在露台用 Switch 打游戏和折腾盆栽。", TODAY),
        1_000,
    );
    let plan = incremental(&store, CHAT, TODAY);
    let raw = json!({
        "entries": [{
            "kind": "fact",
            "user": "u1.1",
            "text": "周末在露台用它打游戏和折腾盆栽。",
            "topic": "周末兴趣",
            "importance": 4,
            "entities": ["Switch"],
            "tags": ["开心", "回家", "磨豆机", "滤纸", "喷壶", "营养土", "陶土盆", "手摇磨", "多余第七词"]
        }],
        "threads": []
    })
    .to_string();
    let observed = plan.input().validate(&raw).unwrap();
    assert_eq!(observed.notes.len(), 1);
    let tags: Vec<&str> = observed.notes[0].tags.split_ascii_whitespace().collect();
    assert_eq!(tags, ["磨豆机", "滤纸", "喷壶", "营养土", "陶土盆", "手摇磨"]);
    store.commit_observation(&plan, observed, 1_500, None).unwrap();

    // Generic filler query or single common tag must NOT pull up the memory.
    assert!(store.context(CARD, Some(CHAT), 0, TODAY, "今天回家吃饭开心").unwrap().observations.is_empty());
    assert!(store.context(CARD, Some(CHAT), 0, TODAY, "买了个磨豆机").unwrap().observations.is_empty());

    // 2 common scene tags DO pull up the memory.
    let two_tags = store.context(CARD, Some(CHAT), 0, TODAY, "买磨豆机和滤纸").unwrap().observations;
    assert_eq!(two_tags.len(), 1);
    assert!(two_tags[0].contains("露台"));

    // 1 high-distinction entity DOES pull up the memory.
    let one_entity = store.context(CARD, Some(CHAT), 0, TODAY, "想借 Switch 玩").unwrap().observations;
    assert_eq!(one_entity.len(), 1);
    assert!(one_entity[0].contains("露台"));
}

#[test]
fn self_event_anchors_assistant_locks_subject_expires_and_stays_isolated() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        [
            exchange(1, "最近有什么新鲜事呀。", TODAY),
            transcript(2, "我昨天刚去巷口书店买了一本旧胶片画册。", "听起来好有意思。", TODAY),
        ]
        .concat(),
        1_000,
    );
    // Add an assistant line directly via transcript helper (role = a2.1).
    let fixture2 = Fixture::new();
    let store2 = fixture2.open();
    append(
        &store2,
        CHAT,
        CARD,
        [
            transcript(1, "今天忙吗。", "我刚把阳台的薄荷换了个陶盆，这两天准备再晒晒太阳。", TODAY),
            transcript(2, "我明天要去医院复查。", "好，复查完告诉我。", TODAY),
        ]
        .concat(),
        2_000,
    );
    let plan = incremental(&store2, CHAT, TODAY);
    let raw = json!({
        "entries": [
            // Invalid: user-subject hijack on self_event must be rejected.
            {"kind": "self_event", "role": "a2.1", "text": "用户把薄荷换了陶盆。", "topic": "植物", "importance": 4},
            // Invalid: anchoring user line instead of assistant line must be rejected.
            {"kind": "self_event", "role": "u3.1", "text": "明天要去医院复查。", "topic": "复查", "importance": 4},
            // Valid self_event anchored to assistant a2.1.
            {"kind": "self_event", "role": "a2.1", "text": "把阳台的薄荷换了个陶盆，这两天准备晒晒太阳。", "topic": "阳台薄荷", "importance": 4, "tags": ["薄荷", "陶盆"]}
        ],
        "threads": []
    })
    .to_string();
    let observed = plan.input().validate(&raw).unwrap();
    assert_eq!(observed.notes.len(), 1);
    assert_eq!(observed.notes[0].subject, "__self__");
    assert!(observed.notes[0].user_id.is_empty());
    assert!(observed.notes[0].role_id.is_some());
    assert_eq!(observed.notes[0].expires_on.as_deref(), Some("2026-12-14")); // TODAY(12-04) + 10 days (7..=14)
    assert!(!observed.notes[0].is_private);
    store2.commit_observation(&plan, observed, 2_500, None).unwrap();

    // Must never leak into portrait candidates, proactive memories, or group recall.
    assert!(store2.portrait(CARD, TODAY, true, true).unwrap().is_none());
    let proactive = store2
        .role_context_for_proactive(CARD, TODAY, 25_000, 4)
        .unwrap();
    assert!(proactive.memories.is_empty());
    assert_eq!(proactive.continuity.self_events.len(), 1);
    assert!(proactive.continuity.relationship.is_empty());
    assert!(store2.reserve_event_checkin(CARD, "2026-12-16", 5_000).unwrap().is_none());
    store2.read_with(|db| {
        let group = super::super::group_dialogue_context(
            db,
            CARD,
            "any_group",
            TODAY,
            &super::super::RecallQuery::new(false, [("薄荷 陶盆", None)]),
        )?;
        assert!(group.observations.is_empty());
        Ok(())
    }).unwrap();

    // Must be recalled in DM continuity as character self-report, without double prefix or user attribution.
    let recalled = store2
        .context(CARD, Some(CHAT), 0, TODAY, "你阳台薄荷和陶盆怎么样了")
        .unwrap();
    assert!(recalled.observations.is_empty(), "the same note must not spend a second slot");
    let background = recalled.recent_background.join(" ");
    assert!(background.contains("你的近况："), "{background}");
    assert!(!background.contains("你的近况：你近期自述："), "{background}");
    assert!(background.contains("薄荷") && !background.contains("用户说") && !background.contains("对方说"));
    drop(store);
}

#[test]
fn self_event_privacy_distinguishes_public_daily_from_private_bond() {
    let fixture = Fixture::new();
    let store = fixture.open();
    append(
        &store,
        CHAT,
        CARD,
        [
            transcript(1, "今天过得怎么样。", "我下午买了盆绿植，刚剪完一段录音。", TODAY),
            transcript(2, "晚上呢。", "我刚试着烤了个蛋糕，稍微焦了一点。别跟别人说。", TODAY),
            transcript(3, "还有吗。", "想到我们约好一起见面，心里一直挺惦记。", TODAY),
            transcript(4, "还好吗。", "晚上一个人有点崩溃哭了好久。", TODAY),
            transcript(5, "最近忙什么。", "我今天刚去修好了自行车。", TODAY),
        ]
        .concat(),
        5_000,
    );
    let plan = incremental(&store, CHAT, TODAY);
    let raw = json!({
        "entries": [
            {"kind": "self_event", "role": "a2.1", "text": "下午买了盆绿植，刚剪完一段录音。", "topic": "日常绿植", "importance": 4},
            {"kind": "self_event", "role": "a4.1", "text": "试着烤了个蛋糕，稍微焦了一点。", "topic": "烘焙", "importance": 4},
            {"kind": "self_event", "role": "a6.1", "text": "想到约好一起见面心里挺惦记。", "topic": "见面", "importance": 4},
            {"kind": "self_event", "role": "a8.1", "text": "晚上一个人有点崩溃哭了好久。", "topic": "低落", "importance": 4},
            {"kind": "self_event", "role": "a10.1", "text": "今天刚去修好了自行车。", "topic": "修车", "importance": 4, "private": true}
        ],
        "threads": []
    })
    .to_string();
    let observed = plan.input().validate(&raw).unwrap();
    let by_topic = |topic: &str| {
        observed
            .notes
            .iter()
            .find(|n| n.topic == topic)
            .unwrap_or_else(|| panic!("missing topic {topic} in {:?}", observed.notes))
    };
    assert!(!by_topic("日常绿植").is_private);
    assert!(by_topic("烘焙").is_private, "neighbor '别跟别人说' must keep event private");
    assert!(!by_topic("见面").is_private, "generic bond cue no longer forces privacy without explicit request");
    assert!(!by_topic("低落").is_private, "generic distress cue no longer forces privacy without explicit request");
    assert!(by_topic("修车").is_private, "explicit private:true must be honored");
}

#[test]
fn clear_card_expressions_clears_only_target_card_dm_scope() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store
        .write_with(|db| {
            db.execute_batch(
                "INSERT INTO learned_expressions(scope_type, scope_id, normalized, situation, style, seen_count, last_batch_key, updated_at_ms)
                 VALUES
                   ('dm', 'moon', '好家伙', '惊讶时', '好家伙', 3, 'b1', 100),
                   ('group', 'moon', '冲呀', '起哄时', '冲呀', 3, 'b2', 101),
                   ('dm', 'sun', '哎呀妈呀', '感叹时', '哎呀妈呀', 3, 'b3', 102);",
            )?;
            let deleted = crate::memory::expressions::clear_card_expressions(db, "moon")?;
            assert_eq!(deleted, 1);
            let remaining: Vec<(String, String)> = db
                .prepare("SELECT scope_type, scope_id FROM learned_expressions ORDER BY scope_id, scope_type")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            assert_eq!(
                remaining,
                vec![
                    ("group".to_owned(), "moon".to_owned()),
                    ("dm".to_owned(), "sun".to_owned()),
                ]
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn observer_aftereffect_hint_filters_by_emotion_and_masks_raw_text() {
    use crate::living_timeline::MoodTone;
    use crate::memory::observer::{aftereffect_hint, Kind, Note};
    let make = |emotion: u8, text: &str, at: i64, phase: Option<&str>| Note {
        kind: Kind::Fact,
        phase: phase.map(str::to_owned),
        topic: "t".into(),
        subject: String::new(),
        text: text.into(),
        self_contained: true,
        importance: 4,
        emotion,
        is_private: true,
        group_summary: None,
        user_id: "u1".into(),
        context_id: None,
        role_id: None,
        role_quote: None,
        role_first: false,
        day: TODAY.into(),
        at,
        expires_on: None,
        terms: String::new(),
        tags: String::new(),
        entities: Vec::new(),
        event_on: None,
        replaces: None,
        corroborates: None,
    };
    assert!(aftereffect_hint(&[make(3, "今天有点委屈", 100, None)]).is_none());
    let (mood, tone, at) = aftereffect_hint(&[
        make(4, "拿到录取通知太开心了", 100, None),
        make(5, "和同事吵架了很委屈，具体秘密xyz", 200, None),
    ])
    .unwrap();
    assert_eq!(tone, MoodTone::Upset);
    assert_eq!(at, 200);
    assert!(!mood.contains("xyz") && !mood.contains("同事"));
    let (_, excited, _) = aftereffect_hint(&[make(4, "通过考试太好了", 300, None)]).unwrap();
    assert_eq!(excited, MoodTone::Excited);
    let (_, reflective, _) = aftereffect_hint(&[make(4, "想起外婆留下的信", 400, None)]).unwrap();
    assert_eq!(reflective, MoodTone::Reflective);
}

#[test]
fn v20_to_v21_migration_preserves_memories_and_enables_self_event_and_expressions() {
    let fixture = Fixture::new();
    let db = rusqlite::Connection::open(fixture.0.join("memory.sqlite3")).unwrap();
    db.execute_batch(include_str!("../store/history.sql")).unwrap();
    // Simulate a real v20 database without `tags` and with old `CHECK(kind IN (0,1))`.
    let old_records = include_str!("../store/records.sql")
        .replace("CHECK(kind IN (0,1,2))", "CHECK(kind IN (0,1))")
        .replace("    tags TEXT NOT NULL DEFAULT '',\n", "")
        .replace("    tags TEXT NOT NULL DEFAULT '',\r\n", "");
    db.execute_batch(&old_records).unwrap();
    db.execute_batch(include_str!("../store/schema_v6.sql")).unwrap();
    db.execute_batch(include_str!("../store/history_visibility.sql")).unwrap();
    db.execute_batch(
        "ALTER TABLE memories ADD COLUMN event_on TEXT;
         ALTER TABLE portrait_sources ADD COLUMN faded_at_reflection INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE character_live_states ADD COLUMN context_json TEXT;",
    ).unwrap();
    db.execute_batch(include_str!("../store/stickers.sql")).unwrap();
    db.execute_batch(include_str!("../store/groups.sql")).unwrap();
    db.execute_batch(include_str!("../store/group_memory.sql")).unwrap();
    db.execute_batch(include_str!("../store/group_social.sql")).unwrap();
    db.execute_batch(include_str!("../store/group_proactive.sql")).unwrap();
    db.execute_batch(include_str!("../store/sticker_history.sql")).unwrap();
    db.execute_batch(
        "ALTER TABLE memories ADD COLUMN self_contained INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE chat_groups ADD COLUMN retained_position INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE chat_groups ADD COLUMN recent_threads TEXT NOT NULL DEFAULT '[]';
         INSERT INTO role_memory(card_id,migrated) VALUES('moon',1);
         INSERT INTO memories(card_id,note_id,kind,origin,topic,content,normalized,terms,importance,
             pinned,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
         VALUES('moon','legacy_1',0,0,'焙茶','我喜欢焙茶。','我喜欢焙茶','焙茶',4,1,1,1,1,'2026-12-04','2026-12-04');
         INSERT INTO portrait_sources(card_id,note_id) VALUES('moon','legacy_1');
         PRAGMA user_version=20;",
    ).unwrap();
    drop(db);

    let store = fixture.open();
    store.read_with(|db| {
        let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        assert_eq!(version, super::super::SCHEMA_VERSION);
        let fk_issues: i64 = db.prepare("PRAGMA foreign_key_check")?.query_map([], |_| Ok(())).unwrap().count() as i64;
        assert_eq!(fk_issues, 0);
        let fts_hits: i64 = db.query_row("SELECT count(*) FROM memory_fts WHERE memory_fts MATCH '焙茶'", [], |r| r.get(0))?;
        assert_eq!(fts_hits, 1);
        db.execute(
            "INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,tags,importance,
                created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,expires_on,is_private,self_contained)
             VALUES('moon','se_1',2,0,'薄荷','__self__','给薄荷换盆','给薄荷换盆','薄荷','薄荷 陶盆',4,2,2,2,'2026-12-05','2026-12-05','2026-12-15',1,1)",
            [],
        )?;
        db.execute(
            "INSERT INTO learned_expressions(scope_type,scope_id,normalized,situation,style,seen_count,last_batch_key,updated_at_ms)
             VALUES('dm','moon','呀','闲聊','句尾加呀',2,'b1',1)",
            [],
        )?;
        Ok(())
    }).unwrap();
}

#[test]
fn pinned_correction_requires_activation_not_an_edit_or_pin() {
    use super::super::RememberNote;
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-12";
    let save = |text, at| {
        store
            .remember(
                CARD,
                vec![RememberNote::parse(text).unwrap()],
                text,
                today,
                at,
                None,
            )
            .unwrap()
    };
    save("tea|用户喜欢乌龙茶。", 100);
    let entries = || store.vault(CARD, "Luna", today).unwrap().entries;
    let old = entries()[0].id.clone();
    store.pin(CARD, &old, today, 110).unwrap();
    save("tea|用户喜欢茉莉茶。", 200);
    save("tea|用户喜欢茉莉茶。", 210);
    let notes = entries();
    assert_eq!(notes.len(), 2);
    let review = notes.iter().find(|n| n.id != old).unwrap();
    assert_eq!(review.activation, MemoryActivation::Archived);
    assert!(review.pending_review);
    assert!(store.pin(CARD, &review.id, today, 230).is_err());
    assert!(store
        .save_note(CARD, Some(&review.id), &review.content, 5, true, today, 240)
        .is_err());
    assert!(entries()
        .iter()
        .any(|n| n.id == old && n.active && n.pinned));
    store
        .set_note_archived(CARD, &review.id, false, today, 250)
        .unwrap();
    assert!(!entries().iter().any(|n| n.id == old && n.active));
    assert!(entries()
        .iter()
        .any(|n| n.id == review.id && n.activation == MemoryActivation::Active));
}

#[test]
fn manual_revision_is_protected_without_changing_source() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-12";
    let save = |text, at| {
        store
            .remember(
                CARD,
                vec![super::super::RememberNote::parse(text).unwrap()],
                text,
                today,
                at,
                None,
            )
            .unwrap()
    };
    save("tea|用户喜欢乌龙茶。", 100);
    let old = store.vault(CARD, "Luna", today).unwrap().entries.remove(0);
    store
        .save_note(
            CARD,
            Some(&old.id),
            "用户喜欢冷泡乌龙茶。",
            4,
            false,
            today,
            110,
        )
        .unwrap();
    save("tea|用户喜欢茉莉茶。", 200);
    let entries = store.vault(CARD, "Luna", today).unwrap().entries;
    assert!(entries
        .iter()
        .any(|n| n.active && n.id == old.id && !n.pinned));
    let pending = entries
        .iter()
        .find(|n| n.pending_review && n.activation == MemoryActivation::Archived)
        .unwrap();
    store
        .save_note(
            CARD,
            Some(&old.id),
            "用户喜欢热乌龙茶。",
            4,
            false,
            today,
            210,
        )
        .unwrap();
    assert!(store
        .set_note_archived(CARD, &pending.id, false, today, 220)
        .is_err());
    assert!(!store
        .vault(CARD, "Luna", today)
        .unwrap()
        .entries
        .iter()
        .any(|n| n.active && n.pending_review));
}

#[test]
fn prior_values_are_private_explicit_and_forgettable() {
    use super::super::{ForgetTarget, RememberNote};
    let fixture = Fixture::new();
    let store = fixture.open();
    let today = "2026-12-12";
    for (at, raw) in [
        (100, "住址|我住在杭州。"),
        (200, "住址|我住在成都。"),
        (300, "住址|我住在南京。"),
    ] {
        store
            .remember(
                CARD,
                vec![RememberNote::parse(raw).unwrap()],
                raw,
                today,
                at,
                None,
            )
            .unwrap();
    }
    let history = |q| {
        store
            .context(CARD, None, 0, today, q)
            .unwrap()
            .recent_background
            .join(" ")
    };
    assert!(!history("我住在哪里？").contains("杭州"));
    assert!(!history("以前喜欢的饮料是什么？").contains("杭州"));
    let raw = history("我以前住在哪些城市？");
    assert!(
        raw.contains("杭州") && raw.contains("成都") && raw.contains("当前：我住在南京"),
        "{raw}"
    );
    assert!(store
        .forget(
            CARD,
            &ForgetTarget::from_request("请忘记杭州").unwrap(),
            today,
            400,
            None
        )
        .unwrap());
    assert!(!history("我以前住在哪里？").contains("杭州"));
}
