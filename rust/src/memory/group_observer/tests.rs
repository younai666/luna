use std::path::PathBuf;

use super::*;

const AT: i64 = 1_796_676_000_000;
pub(in crate::memory) const GROUP: &str = "group_observer_fixture";
pub(in crate::memory) const ONE_FACT: &str =
    r#"{"facts":[{"ref":"m1","quote":"我每周日都跑步。","text":"每周日跑步。","topic":"每周日跑步","importance":4}]}"#;

pub(in crate::memory) struct Fixture(PathBuf);

impl Fixture {
    pub(in crate::memory) fn new() -> (Self, Store) {
        let root = std::env::temp_dir().join(unique_id("group_observer_test"));
        let store = Store::at(&root).unwrap();
        store.write_with(|tx| {
            tx.execute(
                "INSERT INTO chat_groups(group_id,name,created_at_ms,updated_at_ms) VALUES(?1,'跑步群',1,1)",
                [GROUP],
            )?;
            for (id, name) in [("a","林"),("b","晚"),("silent","潜水")] {
                tx.execute(
                    "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
                     VALUES(?1,?2,?3,'',1)",
                    params![GROUP,id,name],
                )?;
            }
            Ok(())
        }).unwrap();
        (Self(root), store)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(in crate::memory) fn row(
    conn: &Connection,
    position: i64,
    speaker: Option<&str>,
    text: &str,
    quote: Option<&str>,
    recalled: bool,
) -> DbResult<()> {
    conn.execute(
        "INSERT INTO group_messages(group_id,position,message_id,sender_card_id,sender_name,content,
            mentions_json,sent_at_ms,local_date,local_offset_minutes,reply_to_message_id,recalled,turn_id,search_terms)
         VALUES(?1,?2,?3,?4,'name',?5,'{}',?6,'2026-12-08',540,?7,?8,'turn','')",
        params![GROUP,position,format!("raw_{position}"),speaker,text,AT+position,quote,recalled],
    )?;
    Ok(())
}

pub(in crate::memory) fn seed(store: &Store) {
    store
        .write_with(|tx| {
            row(
                tx,
                1,
                None,
                "我每周日都跑步。[表情包: 我中彩票。]",
                None,
                false,
            )?;
            row(tx, 2, Some("a"), "跑步打卡，我给你留茶。", None, false)?;
            row(
                tx,
                3,
                Some("b"),
                "跑步打卡，我负责提醒。",
                Some("raw_2"),
                false,
            )?;
            tx.execute("UPDATE group_messages SET local_date='2026-12-07' WHERE position=2", [])?;
            row(tx, 4, Some("a"), "用户已经中彩票。", None, false)?;
            row(tx, 5, None, "晚安。", None, false)?;
            row(tx, 6, None, "假装我住在月球。", None, false)?;
            row(tx, 7, Some("silent"), "看见了。", None, true)
        })
        .unwrap();
}

fn read<T>(store: &Store, sql: &str) -> T
where
    T: rusqlite::types::FromSql,
{
    store
        .read_with(|tx| Ok(tx.query_row(sql, [], |r| r.get(0))?))
        .unwrap()
}

#[test]
fn system_events_are_skipped_but_do_not_hold_the_watermark_open() {
    let (_fixture, store) = Fixture::new();
    store.write_with(|tx| {
        row(tx, 1, None, "我每周日都跑步。", None, false)?;
        tx.execute("UPDATE group_messages SET message_kind='system_event' WHERE group_id=?1", [GROUP])?;
        row(tx, 2, Some("a"), "欢迎来群里", None, false)?;
        Ok(())
    }).unwrap();
    let plan = GroupPlan::load(&store, GROUP, true, AT + 10).unwrap().unwrap();
    assert_eq!(plan.end, 2);
    assert_eq!(plan.sources.len(), 1);
    assert_eq!(plan.sources[0].card.as_deref(), Some("a"));
    assert!(plan.sources[0].fact_sentences().next().is_none());
}

#[test]
fn flush_grounds_output_and_fans_out_to_participants_without_touching_dm() {
    let (_temp, store) = Fixture::new();
    seed(&store);
    store
        .save_note("a", None, "我每周日都跑步。", 5, true, "2026-12-08", AT)
        .unwrap();
    let dm = read::<String>(
        &store,
        "SELECT note_id FROM memories WHERE source_scope='dm'",
    );
    assert!(GroupPlan::load(&store, GROUP, false, AT).unwrap().is_none());
    let plan = GroupPlan::load(&store, GROUP, true, AT).unwrap().unwrap();
    let prompt = plan.call().unwrap().data.to_string();
    assert!(!prompt.contains("我中彩票"));
    assert!(!prompt.contains("晚安"));
    assert!(!prompt.contains("看见了"));
    let result = plan.validate(r#"{
        "facts":[
          {"ref":"m1","quote":"我每周日都跑步。","text":"每周日跑步。","topic":"每周日跑步","importance":4},
          {"ref":"m1","quote":"我每周日都跑步。","text":"每周日跑步已经中彩票。","topic":"跑步中奖","importance":4},
          {"ref":"m1","quote":"我中彩票。","text":"中了彩票。","topic":"中奖","importance":4},
          {"ref":"m4","quote":"用户已经中彩票。","text":"中了彩票。","topic":"中奖","importance":4},
          {"ref":"m5","quote":"晚安。","text":"已经入睡。","topic":"入睡","importance":4},
          {"ref":"m6","quote":"假装我住在月球。","text":"住在月球。","topic":"住在月球","importance":4}
        ],
        "lore":[
          {"topic":"跑步打卡","text":"群里的跑步打卡有人留茶、有人提醒。","refs":["m2","m3"]},
          {"topic":"彩票","text":"用户中了彩票。","refs":["m4"]}
        ],
        "relations":[
          {"from":"p1","to":"p2","impression":"会提醒跑步打卡","refs":["m2","m3"]},
          {"from":"p1","to":"p3","impression":"会提醒跑步打卡","refs":["m2","m3"]},
          {"from":"p1","to":"p2","impression":"这个关系印象太长了而且没有任何证据能证明两人在生活中是久别重逢的朋友","refs":["m2","m3"]}
        ]
    }"#).unwrap();
    assert_eq!(result.facts.len(), 1);
    assert_eq!(result.lore.len(), 1);
    assert_eq!(result.relations.len(), 1);
    assert!(
        plan.commit(&store, result, AT + 50, None)
            .unwrap()
            .committed
    );
    assert_eq!(read::<usize>(&store,"SELECT count(*) FROM memories WHERE source_scope='group:group_observer_fixture' AND is_private=0"),2);
    assert_eq!(
        read::<usize>(
            &store,
            "SELECT count(*) FROM memories WHERE card_id='silent'"
        ),
        0
    );
    assert_eq!(read::<usize>(&store,"SELECT count(*) FROM memory_evidence WHERE conversation_id='group_observer_fixture' AND message_id='raw_1'"),2);
    assert_eq!(
        read::<usize>(
            &store,
            "SELECT count(*) FROM memories WHERE source_scope='dm' AND pinned=1"
        ),
        1
    );
    assert_eq!(
        read::<String>(
            &store,
            "SELECT note_id FROM memories WHERE source_scope='dm'"
        ),
        dm
    );
    assert!(
        !read::<bool>(&store, "SELECT migrated FROM role_memory WHERE card_id='b'")
    );
    assert_eq!(
        read::<i64>(&store, "SELECT observed_position FROM chat_groups"),
        7
    );
    assert!(GroupPlan::load(&store, GROUP, true, AT).unwrap().is_none());

    store
        .write_with(|tx| {
            row(tx, 8, None, "我每周日都跑步。", None, false)?;
            row(tx, 9, Some("a"), "继续跑步打卡。", None, false)?;
            row(
                tx,
                10,
                Some("b"),
                "我继续提醒跑步打卡。",
                Some("raw_9"),
                false,
            )
        })
        .unwrap();
    let plan = GroupPlan::load(&store, GROUP, true, AT).unwrap().unwrap();
    let duplicate = plan.validate(r#"{
        "facts":[{"ref":"m8","quote":"我每周日都跑步。","text":"每周日跑步。","topic":"每周日跑步","importance":4}],
        "lore":[{"topic":"跑步打卡","text":"群里的跑步打卡有人留茶、有人提醒。","refs":["m9","m10"]}],
        "relations":[{"from":"p1","to":"p2","impression":"继续提醒跑步打卡","refs":["m9","m10"]}]
    }"#).unwrap();
    assert!(
        plan.commit(&store, duplicate, AT + 51, None)
            .unwrap()
            .committed
    );
    assert_eq!(
        read::<usize>(
            &store,
            "SELECT count(*) FROM memories WHERE source_scope LIKE 'group:%'"
        ),
        2
    );
    assert_eq!(
        read::<usize>(
            &store,
            "SELECT count(*) FROM memory_evidence WHERE conversation_id='group_observer_fixture'"
        ),
        4
    );
    assert_eq!(
        read::<i64>(&store, "SELECT updated_at_ms FROM group_lore"),
        AT + 50
    );
    assert_eq!(
        read::<String>(&store, "SELECT impression FROM group_member_relations"),
        "会提醒跑步打卡"
    );
}

#[test]
fn group_epoch_blocks_writeback_with_reused_positions_and_ids() {
    let (_temp, store) = Fixture::new();
    seed(&store);
    let plan = GroupPlan::load(&store, GROUP, true, AT).unwrap().unwrap();
    let result = plan.validate(ONE_FACT).unwrap();
    store
        .write_with(|tx| {
            tx.execute("DELETE FROM group_messages", [])?;
            tx.execute(
                "UPDATE chat_groups SET observed_position=0,observation_epoch=observation_epoch+1",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    seed(&store);
    assert!(!plan.commit(&store, result, AT, None).unwrap().committed);
    assert_eq!(
        read::<i64>(&store, "SELECT observed_position FROM chat_groups"),
        0
    );
    assert_eq!(read::<usize>(&store, "SELECT count(*) FROM memories"), 0);
}

#[test]
fn member_epoch_changes_do_not_restore_forgotten_notes() {
    let (_temp, store) = Fixture::new();
    seed(&store);
    let plan = GroupPlan::load(&store, GROUP, true, AT).unwrap().unwrap();
    let result = plan.validate(ONE_FACT).unwrap();
    store
        .write_with(|tx| {
            tx.execute("INSERT INTO role_memory(card_id,epoch) VALUES('b',1)", [])?;
            Ok(())
        })
        .unwrap();
    assert!(plan.commit(&store, result, AT, None).unwrap().committed);
    assert_eq!(read::<usize>(&store, "SELECT count(*) FROM memories"), 1);
    assert_eq!(read::<String>(&store, "SELECT card_id FROM memories"), "a");
}

#[test]
fn explicit_group_confidences_are_not_portable_facts() {
    let (_temp, store) = Fixture::new();
    store
        .write_with(|tx| {
            row(tx, 1, None, "我每周日都跑步。替我保密。", None, false)?;
            row(tx, 2, Some("a"), "跑步提醒收到。", None, false)
        })
        .unwrap();
    let plan = GroupPlan::load(&store, GROUP, true, AT).unwrap().unwrap();
    assert!(plan.call().is_some());
    let proposed = plan.validate(ONE_FACT).unwrap();
    assert!(proposed.facts.is_empty());
    assert!(plan.commit(&store, proposed, AT, None).unwrap().committed);
    assert_eq!(read::<usize>(&store, "SELECT count(*) FROM memories"), 0);
}

#[test]
fn backlog_does_not_restore_notes_older_than_role_memory_clear() {
    let (_temp, store) = Fixture::new();
    seed(&store);
    store.clear_role("b", AT + 50).unwrap();
    let plan = GroupPlan::load(&store, GROUP, true, AT).unwrap().unwrap();
    let observed = plan.validate(ONE_FACT).unwrap();
    assert!(
        plan.commit(&store, observed, AT + 100, None)
            .unwrap()
            .committed
    );
    assert_eq!(read::<usize>(&store, "SELECT count(*) FROM memories"), 1);
    assert_eq!(read::<String>(&store, "SELECT card_id FROM memories"), "a");
}

#[test]
fn eligible_threshold_runs_once_and_filler_advances_without_model() {
    let (_temp, store) = Fixture::new();
    store
        .write_with(|tx| {
            for position in 1..=12 {
                row(
                    tx,
                    position,
                    None,
                    "哈哈。[表情包: 我刚出门。]",
                    None,
                    false,
                )?;
            }
            Ok(())
        })
        .unwrap();
    let local = GroupPlan::load(&store, GROUP, false, AT).unwrap().unwrap();
    assert!(local.call().is_none());
    assert!(
        local
            .commit(&store, Observed::default(), AT, None)
            .unwrap()
            .committed
    );
    assert_eq!(
        read::<i64>(&store, "SELECT observed_position FROM chat_groups"),
        12
    );
    store
        .write_with(|tx| {
            for position in 13..=22 {
                row(
                    tx,
                    position,
                    (position != 13).then_some("a"),
                    "固定周日跑步。",
                    None,
                    false,
                )?;
            }
            Ok(())
        })
        .unwrap();
    let scheduled = GroupPlan::load(&store, GROUP, false, AT).unwrap().unwrap();
    assert_eq!(
        scheduled.call().unwrap().data["new_messages"]
            .as_array()
            .unwrap()
            .len(),
        10
    );
}

#[test]
fn grounded_group_answers_and_directed_preferences_have_distinct_recipients() {
    let (_temp, store) = Fixture::new();
    store.write_with(|tx| {
        row(tx, 1, None, "我回来啦。", None, false)?;
        row(tx, 2, Some("b"), "晚饭吃了什么？", None, false)?;
        tx.execute("UPDATE chat_groups SET observed_position=2 WHERE group_id=?1", [GROUP])?;
        row(tx, 3, None, "面条和白菜", Some("raw_2"), false)?;
        row(tx, 4, None, "@林，希望以后说话简洁一点，字别太多。以后叫我阿禾。", None, false)?;
        row(tx, 5, None, "@所有人 我平时喝热焙茶。", None, false)?;
        row(tx, 6, None, "@林 @晚 以后喊我阿禾。", None, false)?;
        row(tx, 7, None, "这张表情包好好笑。", None, false)?;
        row(tx, 8, None, "今天的茶喝起来还行。", None, false)?;
        row(tx, 9, Some("a"), "收到，下次说短点。", None, false)?;
        row(tx, 10, Some("b"), "焙茶很好喝呀。", None, false)?;
        row(tx, 11, Some("silent"), "我也来喝茶。", None, false)?;
        tx.execute_batch(
            r#"UPDATE group_messages SET mentions_json='{"cards":["a"],"all":false}' WHERE position=4;
               UPDATE group_messages SET mentions_json='{"cards":["a"],"all":true}' WHERE position=5;
               UPDATE group_messages SET mentions_json='{"cards":["a","b"],"all":false}' WHERE position=6;"#,
        )?;
        Ok(())
    }).unwrap();
    let plan = GroupPlan::load(&store, GROUP, true, AT).unwrap().unwrap();
    let call = plan.call().unwrap();
    assert_eq!(call.data["new_messages"][0]["reply_to"], "m2");
    assert_eq!(call.data["new_messages"][0]["reply_to_text"], "晚饭吃了什么？");
    assert_eq!(call.data["new_messages"][1]["text"], "希望以后说话简洁一点，字别太多。 以后叫我阿禾。");
    let observed = plan.validate(r#"{"facts":[
        {"ref":"m3","context":"m2","quote":"面条和白菜","text":"晚饭在京都吃了面条和白菜","topic":"臆造地点","importance":4},
        {"ref":"m3","context":"m2","quote":"面条和白菜","text":"晚饭吃了面条和白菜","topic":"晚饭","importance":3},
        {"ref":"m3","context":"m1","quote":"面条和白菜","text":"晚饭吃了面条和白菜","topic":"错误引用","importance":4},
        {"ref":"m4","quote":"希望以后说话简洁一点，字别太多。以后叫我阿禾。","text":"希望以后说话简洁、字别太多。","topic":"回复长度","importance":4},
        {"ref":"m4","quote":"希望以后说话简洁一点，字别太多。","text":"以后说话简洁一点。","topic":"回复长度","importance":4},
        {"ref":"m5","quote":"喝热焙茶","text":"平时喝热焙茶。","topic":"焙茶","importance":4},
        {"ref":"m6","quote":"以后喊我阿禾。","text":"希望以后喊阿禾。","topic":"称呼","importance":4},
        {"ref":"m7","quote":"这张表情包好好笑。","text":"很喜欢这张表情包。","topic":"表情","importance":5},
        {"ref":"m8","quote":"今天的茶喝起来还行。","text":"今天的茶喝起来还行。","topic":"今天的茶","importance":2}
    ]}"#).unwrap();
    assert_eq!(observed.facts.len(), 4);
    assert!(plan.commit(&store, observed, AT + 20, None).unwrap().committed);
    assert_eq!(read::<String>(&store,
        "SELECT group_concat(card_id) FROM (SELECT card_id FROM memories WHERE topic='回复长度' ORDER BY card_id)"),
        "a");
    assert_eq!(read::<String>(&store,
        "SELECT group_concat(card_id) FROM (SELECT card_id FROM memories WHERE topic='称呼' ORDER BY card_id)"),
        "a,b");
    assert_eq!(read::<usize>(&store, "SELECT count(*) FROM memories WHERE topic='焙茶'"), 3);
    assert_eq!(read::<usize>(&store, "SELECT count(*) FROM memory_evidence WHERE message_id='raw_2'"), 3);
    let vault = store.vault("a", "林", "2026-12-08").unwrap();
    let dinner = vault.entries.iter().find(|note| note.content == "晚饭吃了面条和白菜").unwrap();
    assert_eq!(dinner.content, dinner.editable_content);
}

#[test]
fn overnight_relation_requires_a_new_direct_reply_and_live_evidence() {
    for withdraw in [false, true] {
        let (_temp, store) = Fixture::new();
        store.write_with(|tx| {
            row(tx, 1, Some("b"), "明天跑步我来提醒。", None, false)?;
            row(tx, 2, Some("b"), "晚饭吃面。", None, false)?;
            tx.execute("UPDATE group_messages SET local_date='2026-12-07'", [])?;
            tx.execute("UPDATE chat_groups SET observed_position=2", [])?;
            row(tx, 3, Some("a"), "跑步还真没忘，谢啦。", Some("raw_1"), false)?;
            row(tx, 4, None, "我每周日都去游泳。", None, false)
        }).unwrap();
        let plan = GroupPlan::load(&store, GROUP, true, AT).unwrap().unwrap();
        assert_eq!(plan.call().unwrap().data["new_messages"][0]["reply_to"], "m1");
        let observed = plan.validate(r#"{"relations":[
            {"from":"p2","to":"p1","impression":"喜欢跑步","refs":["m1","m3"]},
            {"from":"p1","to":"p2","impression":"晚饭吃面","refs":["m2","m3"]},
            {"from":"p1","to":"p2","impression":"记得提醒跑步","refs":["m1","m3"]}
        ]}"#).unwrap();
        assert_eq!(observed.relations.len(), 1);
        assert_eq!(observed.relations[0].impression, "记得提醒跑步");
        if withdraw {
            store.write_with(|tx| {
                tx.execute("UPDATE group_messages SET recalled=1 WHERE position=1", [])?;
                Ok(())
            }).unwrap();
        }
        plan.commit(&store, observed, AT+100, None).unwrap();
        assert_eq!(read::<usize>(&store, "SELECT count(*) FROM group_member_relations"), usize::from(!withdraw));
    }
}

#[test]
fn lore_requires_cross_day_evidence_and_can_cite_an_already_observed_day() {
    let (_temp, store) = Fixture::new();
    store.write_with(|tx| {
        row(tx, 1, Some("a"), "把灯塔钥匙叫雾铃。", None, false)?;
        tx.execute("UPDATE group_messages SET local_date='2026-12-07' WHERE position=1", [])?;
        tx.execute("UPDATE chat_groups SET observed_position=1 WHERE group_id=?1", [GROUP])?;
        row(tx, 2, Some("b"), "今天又想起灯塔钥匙雾铃了。", None, false)?;
        row(tx, 3, Some("a"), "帽子今天差点被吹跑。", None, false)?;
        row(tx, 4, Some("b"), "帽子被我按住了。", None, false)
    }).unwrap();
    let plan = GroupPlan::load(&store, GROUP, true, AT).unwrap().unwrap();
    assert_eq!(plan.call().unwrap().data["lore_history"][0]["id"], "m1");
    let observed = plan.validate(r#"{"lore":[
        {"topic":"雾铃","text":"群友两天都把灯塔钥匙叫雾铃。","refs":["m1","m2"]},
        {"topic":"帽子","text":"群友抢救被吹走的帽子。","refs":["m3","m4"]}
    ]}"#).unwrap();
    assert_eq!(observed.lore.len(), 1);
    assert_eq!(observed.lore[0].0, "雾铃");
}
