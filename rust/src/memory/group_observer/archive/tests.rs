use super::super::tests::{row, Fixture, GROUP};
use super::super::GroupPlan;
use super::*;
use crate::memory::Store;

const NOW: i64 = 1_796_676_010_000;
const SYNOPSIS: &str = r#"{"recent_threads":[
    {"text":"用户提议周六去旧渡口露营。","refs":["m2"]},
    {"text":"林当时接下了准备吊床的事，谁带灯还没定。","refs":["m3"]}
]}"#;

fn add_rows(store: &Store, positions: std::ops::RangeInclusive<i64>, long: bool) {
    store
        .write_with(|db| {
            for position in positions {
                let user = position % 5 == 2;
                let text = match position {
                    2 => "我提议周六去旧渡口露营。".into(),
                    3 => "我负责准备吊床，谁带灯还没定。".into(),
                    _ if long => "冷杉".repeat(182),
                    _ => "旧渡口的路线等周五再确认。".into(),
                };
                row(db, position, (!user).then_some("a"), &text, None, false)?;
            }
            Ok(())
        })
        .unwrap();
}

fn state(store: &Store) -> (i64, Vec<String>) {
    store
        .read_with(|db| {
            let (retained, threads): (i64, String) = db.query_row(
                "SELECT retained_position,recent_threads FROM chat_groups WHERE group_id=?1",
                [GROUP],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            Ok((retained, group_recent_threads(db, GROUP, &threads)?))
        })
        .unwrap()
}

#[test]
fn count_boundary_archives_even_when_the_observer_already_processed_the_rows() {
    let (_fixture, store) = Fixture::new();
    add_rows(&store, 1..=83, false);
    assert!(store
        .read_with(|db| Archive::load(db, GROUP))
        .unwrap()
        .is_none());
    add_rows(&store, 84..=84, false);
    store
        .write_with(|db| {
            db.execute(
                "UPDATE chat_groups SET observed_position=84 WHERE group_id=?1",
                [GROUP],
            )?;
            Ok(())
        })
        .unwrap();
    let plan = GroupPlan::load(&store, GROUP, false, NOW).unwrap().unwrap();
    let call = plan.call().unwrap();
    assert!(call.data["new_messages"].as_array().unwrap().is_empty());
    let block = call.data["archive"]["messages"].as_array().unwrap();
    assert_eq!(block.last().unwrap()["id"], "m36");
    assert_eq!(block[1]["text"], "我提议周六去旧渡口露营。");
    let observed = plan.validate(SYNOPSIS).unwrap();
    let result = plan.commit(&store, observed, NOW, None).unwrap();
    assert!(result.committed && !result.has_more);
    assert_eq!(
        state(&store),
        (
            37,
            vec![
                "用户提议周六去旧渡口露营。".into(),
                "林当时接下了准备吊床的事，谁带灯还没定。".into(),
            ]
        )
    );
    store.read_with(|db| {
        let (human, total): (bool, usize) = db.query_row(
            "SELECT (SELECT sender_card_id IS NULL FROM group_messages WHERE group_id=?1 AND position=37),
                    (SELECT count(*) FROM group_messages WHERE group_id=?1)",
            [GROUP], |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert!(human);
        assert_eq!(total, 84);
        Ok(())
    }).unwrap();
}

#[test]
fn byte_threshold_archives_before_the_count_threshold() {
    let (_fixture, store) = Fixture::new();
    add_rows(&store, 1..=27, true);
    assert!(store
        .read_with(|db| Archive::load(db, GROUP))
        .unwrap()
        .is_none());
    add_rows(&store, 28..=32, true);
    let archive = store
        .read_with(|db| Archive::load(db, GROUP))
        .unwrap()
        .unwrap();
    assert_eq!(archive.boundary, 17);
    assert!(!archive.more);
}

#[test]
fn a_directed_user_request_stays_out_of_shared_archive_evidence() {
    let (_fixture, store) = Fixture::new();
    add_rows(&store, 1..=84, false);
    store.write_with(|db| {
        db.execute(
            r#"UPDATE group_messages SET content='@林 以后叫我阿禾。',
                   mentions_json='{"cards":["a"],"all":false}'
               WHERE position=7 AND group_id=?1"#, [GROUP],
        )?;
        db.execute("UPDATE chat_groups SET observed_position=84 WHERE group_id=?1", [GROUP])?;
        Ok(())
    }).unwrap();
    let plan = GroupPlan::load(&store, GROUP, false, NOW).unwrap().unwrap();
    let call = plan.call().unwrap();
    let messages = call.data["archive"]["messages"].as_array().unwrap();
    assert!(messages.iter().all(|line| line["id"] != "m7"));
    assert!(messages.iter().any(|line| line["id"] == "m8"));
    let observed = plan.validate(r#"{"recent_threads":[
        {"text":"用户提议周六去旧渡口露营。","refs":["m2"]},
        {"text":"以后管用户叫阿禾。","refs":["m7","m8"]}
    ]}"#).unwrap();
    assert!(plan.commit(&store, observed, NOW, None).unwrap().committed);
    assert_eq!(state(&store), (37, vec!["用户提议周六去旧渡口露营。".into()]));
}

#[test]
fn a_quiet_gap_can_open_the_window_with_a_peer_message() {
    let (_fixture, store) = Fixture::new();
    store
        .write_with(|db| {
            for position in 1..=84 {
                row(
                    db,
                    position,
                    Some("a"),
                    "旧渡口的路线等周五再确认。",
                    None,
                    false,
                )?;
            }
            assert!(Archive::load(db, GROUP)?.is_none());
            db.execute(
            "UPDATE group_messages SET sent_at_ms=sent_at_ms+?2 WHERE group_id=?1 AND position>=41",
            params![GROUP, QUIET_MS],
        )?;
            assert_eq!(Archive::load(db, GROUP)?.unwrap().boundary, 41);
            Ok(())
        })
        .unwrap();
}

#[test]
fn one_grounded_thread_is_enough_to_archive_a_single_topic() {
    let (_fixture, store) = Fixture::new();
    add_rows(&store, 1..=84, false);
    let plan = GroupPlan::load(&store, GROUP, false, NOW).unwrap().unwrap();
    let synopsis = plan.validate(r#"{"recent_threads":[
        {"text":"用户提议周六去旧渡口露营。","refs":["m2"]}
    ]}"#).unwrap();
    assert!(plan.commit(&store, synopsis, NOW, None).unwrap().committed);
    assert_eq!(state(&store), (37, vec!["用户提议周六去旧渡口露营。".into()]));
}

#[test]
fn synopsis_requires_grounded_new_paragraphs_and_rejects_stale_writeback() {
    let (_fixture, store) = Fixture::new();
    add_rows(&store, 1..=84, false);
    let plan = GroupPlan::load(&store, GROUP, false, NOW).unwrap().unwrap();
    for invalid in [
        r#"{"recent_threads":[]}"#,
        r#"{"recent_threads":[{"text":"群友准备 900 张吊床。","refs":["m3"]}]}"#,
        r#"{"recent_threads":[{"text":"旧渡口路线周五确认。","refs":["m42"]}]}"#,
    ] {
        assert!(plan.validate(invalid).unwrap().recent_threads.is_none());
    }
    let threads = plan.validate(SYNOPSIS).unwrap();
    store
        .write_with(|db| {
            // Clearing the conversation increments this epoch, even if row positions are reused.
            db.execute(
                "UPDATE chat_groups SET observation_epoch=observation_epoch+1 WHERE group_id=?1",
                [GROUP],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(!plan.commit(&store, threads, NOW, None).unwrap().committed);
    assert_eq!(state(&store), (0, vec![]));
}

#[test]
fn subsequent_archive_uses_prior_threads_and_recalled_evidence_hides_older_context() {
    let (_fixture, store) = Fixture::new();
    add_rows(&store, 1..=84, false);
    let plan = GroupPlan::load(&store, GROUP, true, NOW).unwrap().unwrap();
    plan.commit(&store, plan.validate(SYNOPSIS).unwrap(), NOW, None)
        .unwrap();
    add_rows(&store, 85..=120, false);
    let next = GroupPlan::load(&store, GROUP, true, NOW).unwrap().unwrap();
    let data = next.call().unwrap().data;
    assert_eq!(data["archive"]["previous"][0]["id"], "t1");
    assert_eq!(data["archive"]["messages"][0]["id"], "m37");
    let valid = next
        .validate(
            r#"{"recent_threads":[
        {"text":"旧渡口露营先约在周六，路线周五确认。","refs":["t1","m37"]},
        {"text":"林负责准备吊床，谁带灯还没定。","refs":["t2"]}
    ]}"#,
        )
        .unwrap();
    store
        .write_with(|db| {
            db.execute(
                "UPDATE group_messages SET recalled=1 WHERE group_id=?1 AND position=2",
                [GROUP],
            )?;
            Ok(())
        })
        .unwrap();
    next.commit(&store, valid, NOW, None).unwrap();
    assert_eq!(
        state(&store),
        (37, vec!["林当时接下了准备吊床的事，谁带灯还没定。".into()])
    );
}
