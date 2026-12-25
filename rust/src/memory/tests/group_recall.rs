use rusqlite::{params, Connection};

use super::super::terms::{index, normalize};
use super::super::{group_dialogue_context, GroupDialogueContext, MemorySearch};
use super::{append, exchange, Fixture, RecallQuery, Store, CARD, CHAT, TODAY};

const NOW: i64 = 100_000_000;
const RECENT: i64 = NOW - 60_000;
const OLD: i64 = NOW - 4 * 3_600_000;

fn setup_group(db: &Connection, id: &str, name: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO chat_groups(group_id,name,created_at_ms,updated_at_ms) VALUES(?1,?2,1,1)",
        params![id, name],
    )?;
    db.execute(
        "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
         VALUES(?1,?2,'月','群友',1)",
        params![id, CARD],
    )?;
    Ok(())
}

fn group_line(
    db: &Connection,
    group: &str,
    turn: &str,
    id: &str,
    card: Option<&str>,
    content: &str,
    at: i64,
) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO group_messages(group_id,position,message_id,sender_card_id,sender_name,
            content,mentions_json,sent_at_ms,local_date,local_offset_minutes,turn_id,search_terms)
         VALUES(?1,(SELECT coalesce(max(position),0)+1 FROM group_messages WHERE group_id=?1),
            ?2,?3,'月',?4,'[]',?5,?6,0,?7,?8)",
        params![group, id, card, content, at, TODAY, turn, index(&[content])],
    )?;
    Ok(())
}

fn note(db: &Connection, id: &str, scope: &str, content: &str, at: i64) -> rusqlite::Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO role_memory(card_id) VALUES(?1)",
        [CARD],
    )?;
    db.execute(
        "INSERT INTO memories(card_id,note_id,source_scope,content,normalized,terms,topic,
            kind,origin,importance,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
         VALUES(?1,?2,?3,?4,?5,?6,'共同话题',0,0,4,?7,?7,?7,?8,?8)",
        params![
            CARD,
            id,
            scope,
            content,
            normalize(content),
            index(&[content]),
            at,
            TODAY
        ],
    )?;
    Ok(())
}

fn evidence(db: &Connection, note: &str, source: &str, id: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO memory_evidence(card_id,note_id,conversation_id,message_id) VALUES(?1,?2,?3,?4)",
        params![CARD, note, source, id],
    )?;
    Ok(())
}

fn query(text: &str) -> RecallQuery {
    RecallQuery::new(false, [(text, None)]).with_current_text(text, None, NOW)
}

fn group_recall(store: &Store, text: &str) -> GroupDialogueContext {
    store
        .read_with(|db| group_dialogue_context(db, CARD, "river", TODAY, &query(text)))
        .unwrap()
}

#[test]
fn group_recall_only_matches_the_projection_of_live_dm_facts() {
    let fixture = Fixture::new();
    let store = fixture.open();
    let mut dm = exchange(1, "私信细节在这里", TODAY);
    dm[0].sent_at_ms = OLD;
    dm[1].sent_at_ms = OLD + 1;
    let mut recent = exchange(2, "用户在河边遛狗", TODAY);
    recent[0].sent_at_ms = RECENT;
    recent[1].sent_at_ms = RECENT + 1;
    dm.extend(recent);
    append(&store, CHAT, CARD, dm, RECENT + 2);
    store
        .write_with(|db| {
            setup_group(db, "river", "河边群")?;
            setup_group(db, CHAT, "同名 ID 群")?;
            group_line(db, CHAT, "fake", "missing", None, "这是群聊来源", RECENT)?;
            for (id, text, at) in [
                ("safe", "只有私聊知道的紫藤街门牌号", OLD),
                ("daily", "私聊原文包含湖滨地址和狗的品种", RECENT),
                ("private", "私密排除项", RECENT),
                ("shared", "共享约定排除项", RECENT),
                ("heated", "高情绪排除项", RECENT),
                ("legacy", "旧库未分类排除项", RECENT),
                ("missing", "已缺失证据排除项", RECENT),
            ] {
                note(db, id, "dm", text, at)?;
                evidence(
                    db,
                    id,
                    CHAT,
                    match id {
                        "safe" => "m1-0",
                        "missing" => "missing",
                        _ => "m2-0",
                    },
                )?;
            }
            db.execute_batch(
                "UPDATE memories SET group_summary='排除项即使有摘要也不能透传',pinned=1
                    WHERE note_id IN ('private','shared','heated','missing');
                 UPDATE memories SET group_summary='用户在学竹笛' WHERE note_id='safe';
                 UPDATE memories SET group_summary='用户常遛小狗' WHERE note_id='daily';
                 UPDATE memories SET is_private=1 WHERE note_id='private';
                 UPDATE memories SET kind=1 WHERE note_id='shared';
                 UPDATE memories SET emotion=4 WHERE note_id='heated';
                 UPDATE memories SET pinned=1 WHERE note_id='legacy';",
            )?;
            Ok(())
        })
        .unwrap();

    let private = group_recall(&store, "竹笛");
    assert!(private.observations.is_empty() && private.recent_daily.is_empty());
    store
        .write_with(|db| {
            use crate::api::character_memory::{detail, share};
            let groups = ["river".to_string()];
            assert_eq!(
                detail(db, CARD, "safe")?.message_id.as_deref(),
                Some("m1-0")
            );
            assert!(share(db, CARD, "safe", "过期摘要", &groups).is_err());
            for id in ["private", "missing", "shared", "heated"] {
                assert!(share(db, CARD, id, "排除项即使有摘要也不能透传", &groups).is_err());
            }
            share(db, CARD, "safe", "用户在学竹笛", &groups)?;
            share(db, CARD, "daily", "用户常遛小狗", &groups)?;
            assert!(detail(db, CARD, "safe")?
                .audience
                .iter()
                .any(|g| g.group_id == "river" && g.allowed));
            Ok(())
        })
        .unwrap();
    let matched = group_recall(&store, "竹笛");
    assert_eq!(matched.observations, ["用户在学竹笛"]);
    assert_eq!(matched.recent_daily, ["用户常遛小狗"]);
    assert!(
        group_recall(&store, "紫藤街门牌号").observations.is_empty(),
        "keywords from the raw DM must not trigger a group's summary"
    );
    assert!(group_recall(&store, "排除项").observations.is_empty());
    assert!(group_recall(&store, "").observations.is_empty());
    let lookup = || store.read_with(|db| {
        MemorySearch::parse("竹笛").unwrap().for_group("river".into()).lookup(db, CARD, TODAY, NOW)
    }).unwrap();
    assert!(lookup().iter().any(|line| line.contains("用户在学竹笛")));
    let audience = |groups: &[String]| store.write_with(|tx| {
        crate::api::character_memory::share(tx, CARD, "safe", "用户在学竹笛", groups)
    }).unwrap();
    audience(&[]);
    let revoked = group_recall(&store, "竹笛");
    assert!(revoked.observations.is_empty() && lookup().is_empty());
    assert_eq!(revoked.recent_daily, ["用户常遛小狗"]);
    audience(&["river".into()]);
    assert_eq!(group_recall(&store, "竹笛").observations, ["用户在学竹笛"]);
    store
        .write_with(|db| {
            db.execute(
                "UPDATE chat_messages SET recalled=1 WHERE message_id='m1-0'",
                [],
            )?;
            db.execute("DELETE FROM chat_messages WHERE message_id='m2-0'", [])?;
            Ok(())
        })
        .unwrap();
    assert!(group_recall(&store, "竹笛").is_empty());
}

#[test]
fn group_recall_filters_pinned_related_and_recent_notes_with_the_same_scope_rules() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store
        .write_with(|db| {
            setup_group(db, "river", "河边群")?;
            setup_group(db, "hill", "山间群")?;
            for (id, scope, text) in [
                ("seed", "group:river", "虎斑猫趴在窗户上"),
                ("same_shared", "group:river", "群里的重要纪念日"),
                ("same_private", "group:river", "本群手改私密笔记"),
                ("foreign_fact", "group:hill", "去看春天的草地"),
                ("foreign_shared", "group:hill", "外群高分共同约定"),
                ("foreign_heated", "group:hill", "外群高情绪经历"),
                ("foreign_private", "group:hill", "外群私密来源"),
                ("withdrawn", "group:river", "已撤回的私事曾出现在公屏"),
            ] {
                note(db, id, scope, text, RECENT)?;
            }
            db.execute_batch(
                "UPDATE memories SET pinned=1 WHERE note_id IN
                    ('same_shared','same_private','foreign_shared','foreign_heated','foreign_private','withdrawn');
                 UPDATE memories SET kind=1 WHERE note_id IN ('same_shared','foreign_shared');
                 UPDATE memories SET emotion=5 WHERE note_id IN ('same_shared','foreign_heated');
                 UPDATE memories SET is_private=1 WHERE note_id IN ('same_private','foreign_private');",
            )?;
            group_line(db, "river", "turn", "shared-id", None, "已撤回的私事曾出现在公屏", RECENT)?;
            group_line(db, "hill", "turn", "shared-id", None, "另一个群使用同样的消息 ID", RECENT)?;
            evidence(db, "withdrawn", "river", "shared-id")?;
            evidence(db, "foreign_fact", "hill", "shared-id")?;
            db.execute("UPDATE group_messages SET recalled=1 WHERE group_id='river'", [])?;
            Ok(())
        })
        .unwrap();

    let related = group_recall(&store, "虎斑猫").observations.join(" ");
    assert!(related.contains("对方说「虎斑猫"));
    assert!(related.contains("对方说「群里的重要纪念日"));
    assert!(related.contains("对方说「去看春天的草地"));
    assert!(!related.contains("山间群") && !related.contains("河边群"));
    assert!(!related.contains("私密") && !related.contains("外群") && !related.contains("已撤回"));
    let latest = group_recall(&store, "还记得吗").observations.join(" ");
    assert!(!latest.contains("私密") && !latest.contains("外群") && !latest.contains("已撤回"));

    // Group-derived facts remain available when clear has dropped the original
    // messages. They are memories, not historical quotes.
    store
        .write_with(|db| {
            db.execute("DELETE FROM group_messages WHERE group_id='hill'", [])?;
            Ok(())
        })
        .unwrap();
    assert!(group_recall(&store, "去看春天")
        .observations
        .join(" ")
        .contains("去看春天的草地"));
    assert!(store
        .context_for_query(CARD, None, 0, TODAY, &query("去看春天"), None)
        .unwrap()
        .observations
        .join(" ")
        .contains("[群聊·山间群]"));
}

#[test]
fn dm_group_activity_and_explicit_quotes_only_include_participated_turns() {
    let fixture = Fixture::new();
    let store = fixture.open();
    store
        .write_with(|db| {
            setup_group(db, "river", "河边群")?;
            setup_group(db, "hill", "山间群")?;
            setup_group(db, "quiet", "潜水群")?;
            group_line(
                db,
                "river",
                "heard",
                "heard-user",
                None,
                "先聊河畔竹筏",
                RECENT,
            )?;
            group_line(
                db,
                "river",
                "heard",
                "heard-role",
                Some(CARD),
                "我答应看竹筏",
                RECENT + 1,
            )?;
            group_line(
                db,
                "river",
                "heard",
                "unheard-role",
                Some("other"),
                "接着谈秘密暗号",
                RECENT + 2,
            )?;
            group_line(
                db,
                "river",
                "old",
                "old-role",
                Some(CARD),
                "昨天的灯塔",
                OLD,
            )?;
            group_line(
                db,
                "river",
                "again",
                "again-role",
                Some(CARD),
                "我带蓝雨伞",
                RECENT + 10,
            )?;
            group_line(
                db,
                "river",
                "third",
                "third-role",
                Some(CARD),
                "周六看芦苇",
                RECENT + 20,
            )?;
            group_line(
                db,
                "hill",
                "hill",
                "hill-role",
                Some(CARD),
                "山顶云海[表情包: 假的旅行]",
                RECENT,
            )?;
            group_line(
                db,
                "quiet",
                "never",
                "never-user",
                None,
                "潜水群秘密话题",
                RECENT,
            )?;
            group_line(
                db,
                "quiet",
                "never",
                "never-role",
                Some("other"),
                "只有其他人回",
                RECENT + 1,
            )?;
            group_line(
                db,
                "river",
                "withdrawn",
                "withdrawn-user",
                None,
                "已经撤回的码头约定",
                RECENT,
            )?;
            group_line(
                db,
                "river",
                "withdrawn",
                "withdrawn-role",
                Some(CARD),
                "刚才的约定我知道了",
                RECENT + 2,
            )?;
            db.execute(
                "UPDATE group_messages SET recalled=1 WHERE message_id='withdrawn-user'",
                [],
            )?;
            Ok(())
        })
        .unwrap();

    let ambient = store.context_for_query(CARD,None,0,TODAY,&query("你好"),None).unwrap();
    assert!(ambient.recent_background.is_empty());
    assert_eq!(ambient.ambient_group.len(),1);
    let focused = store.context_for_query(CARD,None,0,TODAY,&query("河畔竹筏"),None).unwrap();
    assert_eq!(focused.recent_background.len(),1);
    assert!(focused.recent_background[0].contains("河畔竹筏"));
    let dm = || {
        store
            .context_for_query(CARD, None, 0, TODAY, &query("群里聊什么了"), None)
            .unwrap()
    };
    // A character with group activity alone has no role_memory row yet.
    let updates = dm().recent_background;
    assert_eq!(updates.len(), 4, "{updates:?}");
    assert!(updates
        .iter()
        .any(|line| line.contains("[群聊·河边群] 对方聊到「先聊河畔竹筏」，你说「我答应看竹筏」")));
    assert!(updates
        .iter()
        .any(|line| line.contains("[群聊·山间群] 你说「山顶云海」")));
    assert!(!updates.join(" ").contains("假的旅行"));
    assert!(!updates.join(" ").contains("已经撤回"));
    let search = |term: &str| {
        store
            .read_with(|db| {
                MemorySearch::parse(term)
                    .unwrap()
                    .lookup(db, CARD, TODAY, NOW)
            })
            .unwrap()
            .join(" ")
    };
    assert!(search("竹筏").contains("[群聊·河边群] 对方说「先聊河畔竹筏」"));
    assert!(search("秘密暗号").is_empty());
    assert!(search("秘密话题").is_empty());
    assert!(search("码头约定").is_empty());
    assert!(search("假的旅行").is_empty());

    store
        .write_with(|db| {
            note(db, "forgotten", "group:river", "芦苇", RECENT)?;
            evidence(db, "forgotten", "river", "third-role")?;
            db.execute(
                "UPDATE memories SET archived=1 WHERE note_id='forgotten'",
                [],
            )?;
            db.execute("UPDATE chat_groups SET deleted=1 WHERE group_id='hill'", [])?;
            Ok(())
        })
        .unwrap();
    assert_eq!(dm().recent_background.len(), 2);
    assert!(search("芦苇").is_empty());
    assert!(search("云海").is_empty());
}

#[tokio::test]
async fn transfer_keeps_private_history_out_of_groups_and_checkins() {
    let f = Fixture::new();
    let store = f.open();
    let notes = super::super::transfer::parse(
        CARD,
        "月",
        "我们在白沙湾相识。\n2020-01-02 用户去医院复查。",
        false,
    )
    .await
    .unwrap();
    store.import_notes(CARD, notes, TODAY, OLD).unwrap();
    store
        .write_with(|db| {
            setup_group(db, "river", "河边群")?;
            Ok(())
        })
        .unwrap();
    assert!(group_recall(&store, "白沙湾相识 医院复查").is_empty());
    let proactive = store
        .role_context_for_proactive(CARD, TODAY, i64::MAX, 5)
        .unwrap();
    assert!(proactive.memories.is_empty());
    assert!(proactive
        .continuity
        .relationship
        .join("")
        .contains("白沙湾"));
}
