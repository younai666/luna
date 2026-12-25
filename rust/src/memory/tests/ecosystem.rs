//! Phase 3 ecosystem integration tests (offline, deterministic, zero live HTTP).

use std::time::Instant;

use rusqlite::params;

use super::{request, Fixture, CARD, CHAT};
use crate::api::character_memory::MemoryHistoryMessageDto;
use crate::api::group_chat::refresh_persona_for_test;
use crate::api::provider_config::CharacterCardDto;
use crate::memory::consolidation::DreamMode;
use crate::memory::{MemorySearch, RecallQuery};

fn msg(
    id: &str,
    is_user: bool,
    content: &str,
    sent_at_ms: i64,
    local_date: &str,
    reply_to: Option<&str>,
    call_id: Option<&str>,
) -> MemoryHistoryMessageDto {
    MemoryHistoryMessageDto {
        id: id.to_owned(),
        is_user,
        content: content.to_owned(),
        images: 0,
        recalled: false,
        sent_at_ms,
        local_date: local_date.to_owned(),
        local_minute: Some(600),
        sticker_sha256: None,
        reply_to_message_id: reply_to.map(str::to_owned),
        call_id: call_id.map(str::to_owned),
    }
}

#[test]
fn call_snapshot_is_read_only_loads_l0_l1_and_persists_call_id() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let day = "2026-12-24";
    let t0 = 1_798_000_000_000_i64;

    // 1. Real played call lines persist call_id & reply_to_message_id.
    store
        .sync_history(
            request(
                &store,
                CHAT,
                CARD,
                vec![
                    msg("c_u1", true, "今晚一起看星星吧", t0, day, None, Some("call_42")),
                    msg("c_a1", false, "好呀，我带热可可", t0 + 1000, day, Some("c_u1"), Some("call_42")),
                ],
            ),
            t0 + 2000,
        )
        .unwrap()
        .unwrap();

    // 2. Reject finishCall record bubble (call_id == message.id).
    let rejected = store.sync_history(
        request(
            &store,
            CHAT,
            CARD,
            vec![msg("call_99", false, "通话时长 02:13", t0 + 5000, day, None, Some("call_99"))],
        ),
        t0 + 6000,
    );
    assert!(rejected.is_err());

    // Seed L0 impression + L1 dream topic.
    store
        .write_with(|tx| {
            tx.execute(
                "UPDATE role_memory SET impression='喜欢晚上看星星和喝热可可', manual_impression=1 WHERE card_id=?1",
                [CARD],
            )?;
            tx.execute(
                "INSERT INTO dream_topics(card_id,slug,title,summary,body,display_order,updated_at_ms)
                 VALUES(?1,'stargaze','观星约定','聊到想一起看星星带热可可','详情',0,?2)",
                params![CARD, t0],
            )?;
            tx.execute(
                "INSERT INTO dream_topic_sources(card_id,slug,source_type,source_id,conversation_id)
                 VALUES(?1,'stargaze','message','c_u1',?2)",
                params![CARD, CHAT],
            )?;
            Ok(())
        })
        .unwrap();

    // Verify stored call_id / reply_to_message_id.
    let (stored_reply, stored_call): (Option<String>, Option<String>) = store
        .read_with(|db| {
            Ok(db.query_row(
                "SELECT reply_to_message_id, call_id FROM chat_messages WHERE message_id='c_a1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(stored_reply.as_deref(), Some("c_u1"));
    assert_eq!(stored_call.as_deref(), Some("call_42"));

    // Read-only call snapshot completes well within 250ms, returns L0+L1, and creates NO daily plan.
    let deadline = Instant::now() + std::time::Duration::from_millis(250);
    let query = RecallQuery::new(false, std::iter::empty()).with_current_text("", None, t0 + 10_000);
    let (ctx, timeline) = store
        .recall_with_snapshot(CARD, Some(CHAT), 0, day, &query, None, Some(deadline), |tx| {
            crate::living_timeline::call_timeline_note(tx, CARD, t0 + 10_000, 480, true)
        })
        .unwrap();
    assert!(ctx.impression.contains("热可可"));
    assert!(!ctx.dream_topics.is_empty());
    assert!(ctx.dream_topics[0].contains("观星约定"));
    assert!(!timeline.is_empty());
    let plan_count: i64 = store
        .read_with(|db| {
            Ok(db.query_row(
                "SELECT count(*) FROM character_daily_plans WHERE card_id=?1",
                [CARD],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(plan_count, 0, "voice call snapshot must never schedule a daily plan");
}

#[test]
fn dm_search_recalls_older_interacted_moments_and_blocks_group_and_muted() {
    let _guard = crate::api::provider_config::STATE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = Fixture::new();
    crate::api::provider_config::init_storage(fixture.0.to_string_lossy().into_owned()).unwrap();
    let store = crate::memory::Store::current().unwrap();
    let now = 1_798_000_000_000_i64;
    let ten_days_ago = now - 10 * 86_400_000;
    let day = "2026-12-24";

    store.ensure_role(CARD).unwrap();
    store
        .write_with(|tx| {
            // Own post > 3 days ago
            tx.execute(
                "INSERT INTO moments(id,author,body,created_ms,liked) VALUES(1,?1,'去海边捡了蓝色贝壳',?2,0)",
                params![CARD, ten_days_ago],
            )?;
            // User post > 3 days ago that CARD commented on
            tx.execute(
                "INSERT INTO moments(id,author,body,created_ms,liked) VALUES(2,'','烤了抹茶司康超级香',?1,0)",
                [ten_days_ago + 1000],
            )?;
            tx.execute(
                "INSERT INTO moment_comments(post,author,body,created_ms) VALUES(2,?1,'看起来好棒',?2)",
                params![CARD, ten_days_ago + 2000],
            )?;
            // User post > 3 days ago WITHOUT card comment (MUST NOT appear!)
            tx.execute(
                "INSERT INTO moments(id,author,body,created_ms,liked) VALUES(3,'','私密测试抹茶饼干未互动',?1,0)",
                [ten_days_ago + 3000],
            )?;
            // Group setup for isolation check
            tx.execute(
                "INSERT INTO chat_groups(group_id,name,announcement,created_at_ms,updated_at_ms)
                 VALUES('g_mom','测试群','',?1,?1)",
                [now],
            )?;
            tx.execute(
                "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
                 VALUES('g_mom',?1,'月','',?2)",
                params![CARD, now],
            )?;
            Ok(())
        })
        .unwrap();

    // DM search finds both own and commented user posts older than 3 days.
    let hits = store
        .read_with(|db| {
            MemorySearch::parse("贝壳").unwrap().lookup(db, CARD, day, now)
        })
        .unwrap();
    assert!(hits.iter().any(|h| h.contains("蓝色贝壳") && h.contains("moment:1")));

    let matcha = store
        .read_with(|db| {
            MemorySearch::parse("抹茶").unwrap().lookup(db, CARD, day, now)
        })
        .unwrap();
    assert!(matcha.iter().any(|h| h.contains("抹茶司康") && h.contains("moment:2")));
    assert!(!matcha.iter().any(|h| h.contains("未互动")));

    // Group search NEVER returns Moments.
    let group_hits = store
        .read_with(|db| {
            MemorySearch::parse("贝壳")
                .unwrap()
                .for_group("g_mom".into())
                .lookup(db, CARD, day, now)
        })
        .unwrap();
    assert!(group_hits.is_empty());

    assert!(crate::api::moments::change_moment(2, true).unwrap().is_none());
    let after_delete = store
        .read_with(|db| MemorySearch::parse("抹茶").unwrap().lookup(db, CARD, day, now))
        .unwrap();
    assert!(after_delete.is_empty(), "{after_delete:?}");

    // Muting author suppresses Moments recall completely.
    store
        .write_with(|tx| {
            tx.execute("INSERT INTO muted_authors VALUES(?1)", [CARD])?;
            Ok(())
        })
        .unwrap();
    let muted_hits = store
        .read_with(|db| {
            MemorySearch::parse("贝壳").unwrap().lookup(db, CARD, day, now)
        })
        .unwrap();
    assert!(muted_hits.is_empty());
}

#[test]
fn group_web_and_group_memory_search_is_strictly_isolated_from_dm() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let now = 1_798_000_000_000_i64;
    let day = "2026-12-24";

    store
        .sync_history(
            request(
                &store,
                CHAT,
                CARD,
                vec![
                    msg("dm_u1", true, "秘密代号是琥珀极光", now - 5000, day, None, None),
                    msg("dm_a1", false, "记住了", now - 4000, day, None, None),
                ],
            ),
            now,
        )
        .unwrap()
        .unwrap();

    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO chat_groups(group_id,name,announcement,created_at_ms,updated_at_ms)
                 VALUES('g_iso','读书群','',?1,?1)",
                [now],
            )?;
            tx.execute(
                "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
                 VALUES('g_iso',?1,'月','',?2)",
                params![CARD, now],
            )?;
            tx.execute(
                "INSERT INTO group_lore(group_id,lore_id,content,updated_at_ms)
                 VALUES('g_iso','lore1','每周五一起读科幻小说',?1)",
                [now],
            )?;
            // Private DM memory (NOT shared to group)
            tx.execute(
                "INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,importance,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,source_scope,is_private)
                 VALUES(?1,'n_priv',0,0,'secret','','琥珀极光私密备注','琥珀极光私密备注','琥珀 极光 私密 备注',5,?2,?2,?2,?3,?3,'dm',1)",
                params![CARD, now - 3000, day],
            )?;
            // Explicitly shared DM fact with PUBLIC_DM_FACT live evidence
            tx.execute(
                "INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,importance,emotion,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,source_scope,is_private,group_summary)
                 VALUES(?1,'n_pub',0,0,'drink','','喜欢乌龙茶','喜欢乌龙茶','喜欢 乌龙茶',3,1,?2,?2,?2,?3,?3,'dm',0,'对方平时爱喝乌龙茶')",
                params![CARD, now - 4500, day],
            )?;
            tx.execute(
                "INSERT INTO memory_evidence(card_id,note_id,conversation_id,message_id)
                 VALUES(?1,'n_pub',?2,'dm_u1')",
                params![CARD, CHAT],
            )?;
            tx.execute(
                "INSERT INTO note_sharing(card_id,note_id,group_id) VALUES(?1,'n_pub','g_iso')",
                [CARD],
            )?;
            // Group message
            tx.execute(
                "INSERT INTO group_messages(group_id,position,message_id,sender_card_id,sender_name,content,mentions_json,photo_count,sent_at_ms,local_date,local_offset_minutes,recalled,turn_id,search_terms,message_kind)
                 VALUES('g_iso',1,'gm1',NULL,'用户','周五晚上读三体','{}',0,?1,?2,480,0,'t1','周五 晚上 三体','chat')",
                params![now - 1000, day],
            )?;
            Ok(())
        })
        .unwrap();

    // Group search finds group lore, group message, and opted-in PUBLIC_DM_FACT summary.
    let lore = store
        .read_with(|db| {
            MemorySearch::parse("科幻")
                .unwrap()
                .for_group("g_iso".into())
                .lookup(db, CARD, day, now)
        })
        .unwrap();
    assert!(lore.iter().any(|l| l.contains("科幻小说")));

    let shared = store
        .read_with(|db| {
            MemorySearch::parse("乌龙茶")
                .unwrap()
                .for_group("g_iso".into())
                .lookup(db, CARD, day, now)
        })
        .unwrap();
    assert!(shared.iter().any(|l| l.contains("对方平时爱喝乌龙茶")));

    let gm = store
        .read_with(|db| {
            MemorySearch::parse("三体")
                .unwrap()
                .for_group("g_iso".into())
                .lookup(db, CARD, day, now)
        })
        .unwrap();
    assert!(gm.iter().any(|l| l.contains("周五晚上读三体")));

    // ZERO DM raw or unshared DM note leakage!
    let leaked = store
        .read_with(|db| {
            MemorySearch::parse("琥珀极光")
                .unwrap()
                .for_group("g_iso".into())
                .lookup(db, CARD, day, now)
        })
        .unwrap();
    assert!(leaked.is_empty(), "group search leaked DM data: {leaked:?}");
}

#[test]
fn refresh_persona_sets_revoice_pending_and_delete_role_cleans_v27_tables() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let now = 1_798_000_000_000_i64;
    let day = "2026-12-24";

    store
        .sync_history(
            request(
                &store,
                CHAT,
                CARD,
                vec![msg("u1", true, "我养了一只橘猫", now, day, None, None)],
            ),
            now,
        )
        .unwrap()
        .unwrap();
    store
        .save_note(CARD, None, "用户养了一只橘猫", 4, false, day, now)
        .unwrap();
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO dream_topics(card_id,slug,title,summary,body,display_order,updated_at_ms)
                 VALUES(?1,'cat','橘猫','用户养了橘猫','详情',0,?2)",
                params![CARD, now],
            )?;
            tx.execute(
                "INSERT INTO dream_topic_sources(card_id,slug,source_type,source_id,conversation_id)
                 VALUES(?1,'cat','message','u1',?2)",
                params![CARD, CHAT],
            )?;
            Ok(())
        })
        .unwrap();

    // First persona snapshot initializes version; second with modified setting sets revoice_pending=1.
    let mut card = CharacterCardDto {
        id: CARD.into(),
        name: "月".into(),
        character_setting: "温柔安静".into(),
        ..Default::default()
    };
    store
        .write_with(|tx| {
            refresh_persona_for_test(tx, &card, None, now)?;
            Ok(())
        })
        .unwrap();
    card.character_setting = "俏皮傲娇".into();
    store
        .write_with(|tx| {
            refresh_persona_for_test(tx, &card, None, now + 1000)?;
            Ok(())
        })
        .unwrap();

    let (revoice, notes_left, topics_left): (i64, i64, i64) = store
        .read_with(|db| {
            Ok((
                db.query_row(
                    "SELECT revoice_pending FROM role_memory WHERE card_id=?1",
                    [CARD],
                    |r| r.get(0),
                )?,
                db.query_row(
                    "SELECT count(*) FROM memories WHERE card_id=?1 AND retired=0",
                    [CARD],
                    |r| r.get(0),
                )?,
                db.query_row(
                    "SELECT count(*) FROM dream_topics WHERE card_id=?1",
                    [CARD],
                    |r| r.get(0),
                )?,
            ))
        })
        .unwrap();
    assert_eq!(revoice, 1, "persona change must set revoice_pending=1");
    assert_eq!(notes_left, 1, "persona change must preserve L1 memories");
    assert_eq!(topics_left, 1, "persona change must preserve dream topics");

    // Stage and abort a dream run (mirrors StagingGuard Drop cleanup).
    let plan = store
        .stage_consolidation(CARD, day, DreamMode::Sleep, false, now + 2000)
        .unwrap()
        .expect("should stage when revoice_pending=1");
    let staged_before: i64 = store
        .read_with(|db| {
            Ok(db.query_row("SELECT count(*) FROM dream_staging", [], |r| r.get(0))?)
        })
        .unwrap();
    assert_eq!(staged_before, 1);
    store
        .abort_staged_run(&plan.run_id, "cancelled", now + 2100)
        .unwrap();
    let (staged_after, run_status): (i64, String) = store
        .read_with(|db| {
            Ok((
                db.query_row("SELECT count(*) FROM dream_staging", [], |r| r.get(0))?,
                db.query_row(
                    "SELECT status FROM dream_runs WHERE run_id=?1",
                    [&plan.run_id],
                    |r| r.get(0),
                )?,
            ))
        })
        .unwrap();
    assert_eq!(staged_after, 0);
    assert_eq!(run_status, "aborted");

    // Delete role wipes all v27 tables + chat_raw_fts.
    store.delete_role(CARD).unwrap();
    let counts: (i64, i64, i64, i64, i64) = store
        .read_with(|db| {
            Ok((
                db.query_row("SELECT count(*) FROM dream_topics WHERE card_id=?1", [CARD], |r| r.get(0))?,
                db.query_row("SELECT count(*) FROM dream_topic_sources WHERE card_id=?1", [CARD], |r| r.get(0))?,
                db.query_row("SELECT count(*) FROM dream_runs WHERE card_id=?1", [CARD], |r| r.get(0))?,
                db.query_row("SELECT count(*) FROM dream_staging WHERE card_id=?1", [CARD], |r| r.get(0))?,
                db.query_row("SELECT count(*) FROM chat_raw_fts", [], |r| r.get(0))?,
            ))
        })
        .unwrap();
    assert_eq!(counts, (0, 0, 0, 0, 0));
}
