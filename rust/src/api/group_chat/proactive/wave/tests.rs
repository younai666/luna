use super::*;
use crate::api::group_chat::{
    tests::{message, seed, Temp},
    GroupUserMessageInput,
};
use crate::api::provider_config::ApiProtocol;
use crate::background_inbox::{ack_inbox_events_internal, list_pending_inbox_events_internal};
use crate::memory::SCHEMA_VERSION;
use crate::chat_time::Offset;

const GROUP: &str = "group_test";

fn at(hour: u32, minute: u32) -> i64 {
    Offset::UTC
        .to_timestamp(jiff::civil::date(2026, 12, 8).at(hour as i8, minute as i8, 0, 0))
        .unwrap()
        .as_millisecond()
}

fn card(id: &str, scene: &str) -> CharacterCardDto {
    CharacterCardDto {
        id: id.into(),
        scene: scene.into(),
        ..Default::default()
    }
}

fn cards() -> [CharacterCardDto; 2] {
    [card("card_0", "夜猫子"), card("card_1", "早睡早起")]
}

fn state(db: &Connection, now: i64) -> DbResult<State> {
    let state = State {
        enabled: true,
        target: 4,
        date: resolve_local_clock(now, 0).local_date,
        wake_at: Some(now),
        ..Default::default()
    };
    write_state(db, GROUP, &state)?;
    Ok(state)
}

fn new_wave(id: &str, now: i64, rows: Vec<Step>) -> Wave {
    Wave {
        id: id.to_owned(),
        start: now,
        next: now,
        typing: Some("晚晚".into()),
        payload: WavePayload {
            seed: 100,
            starter: "card_0".into(),
            offset: 0,
            event_count: 0,
            message_count: 0,
            steps: Some(rows.into()),
        },
    }
}

fn step(row: GroupMessageDto) -> Step {
    Step {
        message: Some(row),
        reactions: Vec::new(),
    }
}

#[test]
fn v15_upgrade_is_opt_in_and_discards_only_deleted_group_state() {
    let temp = Temp::new();
    {
        let store = Store::at(&temp.0).unwrap();
        store.write_with(|db| {
            seed(db)?;
            storage::insert(db, GROUP, "old", message("preserved", Some("card_0"), "晚晚", "老照片"))?;
            crate::memory::remove_memory_context_schema_for_test(db)?;
            db.execute_batch(
                "DROP TABLE proactive_group_waves; DROP TABLE proactive_group_state; PRAGMA user_version=15;
                 INSERT INTO proactive_role_state(card_id,enabled) VALUES('card_0',1);"
            )?;
            Ok(())
        }).unwrap();
    }
    for _ in 0..2 {
        let store = Store::at(&temp.0).unwrap();
        let cfg = load_config(&store, GROUP, at(18, 0), 0).unwrap();
        assert!(!cfg.enabled && cfg.next_wake_at_ms.is_none());
        let groups = list_configs(&store, at(18, 0), 0).unwrap();
        assert_eq!(groups, [cfg]);
        store
            .read_with(|db| {
                assert_eq!(
                    db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?,
                    SCHEMA_VERSION
                );
                assert_eq!(
                    storage::message(db, GROUP, "preserved")?.unwrap().content,
                    "老照片"
                );
                assert!(db.query_row(
                    "SELECT enabled FROM proactive_role_state WHERE card_id='card_0'",
                    [],
                    |row| row.get::<_, bool>(0)
                )?);
                Ok(())
            })
            .unwrap();
    }
    let store = Store::at(&temp.0).unwrap();
    let cfg = set_enabled(&store, GROUP, true, at(18, 0), 0).unwrap();
    assert!(cfg.enabled && cfg.next_wake_at_ms.is_some());
    execution::clear(&store, GROUP, true).unwrap();
    assert!(!load_config(&store, GROUP, at(18, 0), 0).unwrap().enabled);
    assert!(restore_schedules(&store, at(18, 0), 0).unwrap().is_empty());
}

#[test]
fn waking_windows_follow_individual_routines_and_daily_wave_budget() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let [late, early] = cards();
    store
        .read_with(|db| {
            let late = group_wake_plan(db, &late, at(0, 40), 0)?;
            let early = group_wake_plan(db, &early, at(0, 40), 0)?;
            assert!(is_awake(&late, at(1, 0), 0));
            assert!(!is_awake(&early, at(1, 0), 0));
            assert!(!is_awake(&late, at(6, 0), 0));
            assert!(is_awake(&early, at(6, 0), 0));
            assert!(wake_minute(&[&late.slots], 0, 0, 4, 0).unwrap() < 180);
            assert!(wake_minute(&[&early.slots], 0, 0, 4, 0).unwrap() >= 330);
            let slots = [&late.slots[..], &early.slots[..]];
            for seed in 0..24_u64 {
                let target = daily_target(seed);
                assert!((3..=4).contains(&target));
                let mut earliest = 0;
                for sent in 0..target {
                    let minute = wake_minute(&slots, earliest, sent, target, seed).unwrap();
                    assert!(minute * MINUTE >= earliest);
                    assert!(
                        is_awake(&late, at(0, 0) + minute * MINUTE, 0)
                            || is_awake(&early, at(0, 0) + minute * MINUTE, 0)
                    );
                    earliest = minute * MINUTE + WAVE_GAP;
                }
            }
            let candidate = |card: CharacterCardDto, plan: &crate::living_timeline::DailyPlan| {
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(Candidate {
                    live: group_wake_live(db, &card, plan, at(18, 0), 0)?,
                    card,
                    nickname: String::new(),
                    weather: String::new(),
                    cached_plan: false,
                    weight: 100,
                })
            };
            let [late_card, early_card] = cards();
            let options = [candidate(late_card, &late)?, candidate(early_card, &early)?];
            assert_eq!(
                select_starter(&options, Some("card_0"), 0).unwrap().card.id,
                "card_1"
            );
            assert!(select_starter(&options[..1], Some("card_0"), 0).is_none());
            Ok(())
        })
        .unwrap();
    assert_eq!(
        (0..100)
            .map(|roll| wave_limit(roll << 15))
            .collect::<HashSet<_>>(),
        HashSet::from([1, 2, 3])
    );
    assert!((0..40).all(|seed| (6_000..=15_000).contains(&message_delay_ms(seed, 2))));
}

#[test]
fn boot_timezone_recovery_keeps_the_absolute_pending_step_and_excludes_disabled_groups() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let now = at(18, 0);
    let step_at = now + 10_000;
    store.write_with(|db| {
        seed(db)?;
        state(db, now)?;
        db.execute(
            "INSERT INTO chat_groups(group_id,name,created_at_ms,updated_at_ms) VALUES('disabled','关闭',1,1)",
            [],
        )?;
        let pending = message("queued", Some("card_0"), "晚晚", "我还在");
        let mut wave = new_wave("in_progress", now, vec![step(pending)]);
        wave.next = step_at;
        save_wave(db, GROUP, &wave)
    }).unwrap();
    let restored = restore_schedules(&store, now + 300, -480).unwrap();
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].active_wave_id.as_deref(), Some("in_progress"));
    assert_eq!(restored[0].next_step_at_ms, Some(step_at));
    assert!(restored[0].next_wake_at_ms.unwrap() > step_at);
    store
        .read_with(|db| {
            assert_eq!(read_state(db, GROUP)?.offset, -480);
            Ok(())
        })
        .unwrap();
    assert!(
        !set_enabled(&store, GROUP, false, now + 400, -480)
            .unwrap()
            .enabled
    );
    assert!(restore_schedules(&store, now + 500, -480)
        .unwrap()
        .is_empty());
}

#[test]
fn cached_private_plan_controls_timing_but_its_text_stays_out_of_the_group_prompt() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let card = &cards()[0];
    let now = at(18, 0);
    store.write_with(|db| {
        seed(db)?;
        let date = resolve_local_clock(now, 0).local_date;
        let base = group_wake_plan(db, card, now, 0)?;
        let mut slot = base.slots[find_slot_index(&base.slots, 18 * 60)].clone();
        slot.start_minute = 0;
        slot.end_minute = 1440;
        slot.condition.availability = Availability::Available;
        slot.source = crate::living_timeline::PlanSource::DailyPlan;
        slot.group_scene = false;
        slot.location = "保密地址 XXX".into();
        slot.activity = "私聊心事 YYY".into();
        db.execute(
            "INSERT INTO character_daily_plans(card_id,local_date,slots_json,generated_at_ms) VALUES(?1,?2,?3,1)",
            params![card.id, date, serde_json::to_string(&[slot])?],
        )?;
        let plan = group_wake_plan(db, card, now, 0)?;
        assert!(is_awake(&plan, now, 0));
        let live = group_wake_live(db, card, &plan, now, 0)?;
        assert!(!live.location.contains("XXX") && !live.activity.contains("YYY"));
        let group = storage::details(db, GROUP)?;
        storage::insert(db, GROUP, "earlier", message("old", None, "我", "收好蓝色雨伞"))?;
        storage::insert(db, GROUP, "today", message("fresh", Some("card_1"), "群友1", "周二晚上吃什么"))?;
        db.execute(
            "UPDATE chat_groups SET retained_position=2,recent_threads=?2 WHERE group_id=?1",
            params![GROUP, r#"[{"text":"下小雨时有人记得带伞。","message_ids":["old"]}]"#],
        )?;
        let window = storage::prompt_window(db, GROUP)?;
        let speaker = GroupSpeakerPlanDto {
            card_id: card.id.clone(), after_card_id: None, wave: GroupReplyWave::First,
            not_before_ms: now, brief: true, intent: "自然冒泡".into(),
        };
        let current = |image| formatter::Current {
            speaker: &speaker, search_user_id: None, local_offset_minutes: 0, is_system_event: false,
            quoted: None, after: &[], now, live: Some(&live), condition: live.condition_at(now),
            sticker_allowed: false, sticker_labels: &[], sticker_requested: false, image: Some(image),
            recall_allowed: false, photos: Vec::new(), bubbles: 1, memory: Default::default(), recent_threads: &window.recent_threads,
            addressed_card_ids: &[], merged_user_message_ids: &[], away_members: &[],
            interrupted_mid_wave: false, self_followup: false,
        };
        let regular = formatter::format(card, &group, &window.messages, current(formatter::ImagePermission::Requested));
        let proactive = formatter::format_with_proactive(card, &group, &window.messages, current(formatter::ImagePermission::Blocked), Some(formatter::ProactiveCurrent {
            weather: "小雨", mention_user: false,
        }));
        assert!(proactive.tail.contains("小雨") && !proactive.tail.contains("XXX") && !proactive.tail.contains("YYY"));
        for prompt in [&regular, &proactive] {
            assert_eq!(prompt.quote_ids, ["fresh"]);
            assert!(prompt.tail.contains(r#""recent_threads":["下小雨时有人记得带伞。"]"#));
            assert!(!prompt.turns.iter().any(|turn| turn.content.contains("收好蓝色雨伞")));
        }
        assert_ne!(regular.tail, proactive.tail);
        assert!(regular.tail.contains("\"image_allowed\":true"));
        assert!(proactive.tail.contains("\"image_allowed\":false"));
        for protocol in [ApiProtocol::OpenAiCompatible, ApiProtocol::Anthropic, ApiProtocol::Gemini] {
            use crate::api::chat_completion::group_wire_prefix;
            assert_eq!(
                group_wire_prefix(protocol, &regular.system, &regular.turns, &regular.tail),
                group_wire_prefix(protocol, &proactive.system, &proactive.turns, &proactive.tail),
            );
        }
        Ok(())
    }).unwrap();
}

#[test]
fn relationships_and_peer_mentions_weight_awake_followups() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    store.write_with(|db| {
        seed(db)?;
        let now = at(18, 0);
        let pool = cards().into_iter().map(|card| {
            let plan = group_wake_plan(db, &card, now, 0)?;
            Ok(Candidate {
                live: group_wake_live(db, &card, &plan, now, 0)?,
                card, nickname: String::new(), weather: String::new(),
                cached_plan: false, weight: 100,
            })
        }).collect::<DbResult<Vec<_>>>()?;
        db.execute("INSERT INTO group_member_relations VALUES(?1,'card_0','first','总能听懂对方的梗',?2)", params![GROUP, now])?;
        let plain = peer_weights(db, GROUP, &pool, "first", &HashSet::new(), &[], now)?;
        assert_eq!((plain[0].1, plain[1].1), (12_500, 10_000));
        db.execute("UPDATE group_member_relations SET impression='不喜欢别人说他俩不对付' WHERE group_id=?1", [GROUP])?;
        assert!(familiarity(365 * DAY) > 100 && familiarity(365 * DAY) < familiarity(0));
        let ping = peer_weights(db, GROUP, &pool, "first", &HashSet::new(), &["card_1".into()], now)?;
        assert_eq!((ping[0].1, ping[1].1), (12_500, 40_000));
        assert_eq!(weighted_pick(&ping, 31_000).unwrap().card.id, "card_1");
        Ok(())
    }).unwrap();
}

#[test]
fn commits_are_durable_staggered_and_idempotent_between_foreground_and_background() {
    let temp = Temp::new();
    let start = at(18, 0);
    let mut first = message("one", Some("card_0"), "晚晚", "@你 去不去");
    first.mentions_user = true;
    let first = first;
    let next_at;
    {
        let store = Store::at(&temp.0).unwrap();
        next_at = store
            .write_with(|db| {
                seed(db)?;
                state(db, start)?;
                let mut second = message("two", Some("card_1"), "群友1", "我来！");
                second.reply_to_message_id = Some("one".into());
                let wave = new_wave(
                    "wave",
                    start,
                    vec![
                        step(first),
                        Step {
                            message: Some(second),
                            reactions: vec![GroupReactionDto {
                                card_id: "card_1".into(),
                                emoji: "👀".into(),
                                message_id: Some("one".into()),
                            }],
                        },
                    ],
                );
                save_wave(db, GROUP, &wave)?;
                let (published, message) = commit(&store, db, GROUP, "wave", start, 0, &cards())?;
                assert_eq!(published.delivery.unwrap().wave_message_index, Some(0));
                assert_eq!(
                    message.as_ref().map(|row| row.message_id.as_str()),
                    Some("one")
                );
                let next_at = published.next_step_at_ms.unwrap();
                assert!((6_000..=15_000).contains(&(next_at - start)));
                let (early, _) = commit(&store, db, GROUP, "wave", next_at - 1, 0, &cards())?;
                assert!(early.delivery.is_none());
                assert_eq!(
                    storage::unread(db, GROUP, None)?,
                    crate::api::group_chat::GroupUnreadDto {
                        first_message_id: Some("one".into()),
                        mentions_user: true,
                    }
                );
                Ok(next_at)
            })
            .unwrap();
    }
    let store = Store::at(&temp.0).unwrap();
    let opened = record_open(&store, GROUP, start + 1, 0).unwrap();
    assert_eq!(opened.active_wave_id.as_deref(), Some("wave"));
    assert_eq!(opened.next_step_at_ms, Some(next_at));
    assert_eq!(opened.consecutive_unread, 0);
    store
        .write_with(|db| {
            let (published, second) = commit(&store, db, GROUP, "wave", next_at, 0, &cards())?;
            assert_eq!(published.delivery.unwrap().wave_message_index, Some(1));
            assert_eq!(second.unwrap().reply_to_message_id.as_deref(), Some("one"));
            assert!(published.next_step_at_ms.is_none());
            assert!(commit(&store, db, GROUP, "wave", next_at, 0, &cards())?
                .0
                .delivery
                .is_none());
            assert_eq!(storage::page(db, GROUP, None, 10)?.len(), 2);
            assert_eq!(
                storage::unread(db, GROUP, Some("one"))?,
                crate::api::group_chat::GroupUnreadDto {
                    first_message_id: Some("two".into()),
                    mentions_user: false,
                }
            );
            Ok(())
        })
        .unwrap();
    let inbox = list_pending_inbox_events_internal(&store).unwrap();
    assert_eq!(inbox.len(), 2);
    let first_event = &inbox[0];
    assert_eq!(first_event.kind, "group_proactive");
    assert_eq!(
        first_event.group_message.as_ref().unwrap().message_id,
        "one"
    );
    assert_eq!(
        inbox[1].group_reaction_message.as_ref().unwrap().reactions[0].emoji,
        "👀"
    );
    ack_inbox_events_internal(
        &store,
        &[first_event.event_id.clone(), first_event.event_id.clone()],
    )
    .unwrap();
    assert_eq!(list_pending_inbox_events_internal(&store).unwrap().len(), 1);
    execution::clear(&store, GROUP, false).unwrap();
    assert!(list_pending_inbox_events_internal(&store)
        .unwrap()
        .is_empty());
    assert!(load_config(&store, GROUP, next_at, 0).unwrap().enabled);
}

#[test]
fn three_unread_waves_pause_until_open_and_user_send_interrupts_pending_delivery() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let now = at(18, 0);
    store
        .write_with(|db| {
            seed(db)?;
            state(db, now)?;
            for i in 0..3 {
                let at = now + i * 3_000;
                let id = format!("wave{i}");
                let line = message(&format!("line{i}"), Some("card_0"), "晚晚", "路过");
                save_wave(db, GROUP, &new_wave(&id, at, vec![step(line)]))?;
                assert!(commit(&store, db, GROUP, &id, at, 0, &cards())?
                    .0
                    .delivery
                    .is_some());
            }
            let state = read_state(db, GROUP)?;
            assert_eq!(state.sent, 3);
            assert_eq!(state.unread, 3);
            assert!(state.paused() && state.wake_at.is_none());
            assert!(claim(db, GROUP, "", now + 60 * MINUTE, 0)?.is_none());
            Ok(())
        })
        .unwrap();
    let opened = record_open(&store, GROUP, now + MINUTE, 0).unwrap();
    assert_eq!(opened.consecutive_unread, 0);
    assert!(opened.next_wake_at_ms.is_some());
    store
        .write_with(|db| {
            let new = now + 2 * MINUTE;
            let pending = message("stale", Some("card_0"), "晚晚", "还在排队");
            save_wave(db, GROUP, &new_wave("final_wave", new, vec![step(pending)]))?;
            storage::begin(
                db,
                GROUP,
                GroupUserMessageInput {
                    message_id: "interrupt".into(),
                    sender_name: "我".into(),
                    content: "等我一下".into(),
                    mentioned_card_ids: Vec::new(),
                    is_mention_all: false,
                    sticker: None,
                    photo_count: 0,
                    reply_to_message_id: None,
                    local_offset_minutes: 0,
                },
                Ok,
                new + 1,
            )?;
            assert!(
                commit(&store, db, GROUP, "final_wave", new + 5_000, 0, &cards())?
                    .0
                    .delivery
                    .is_none()
            );
            assert!(storage::message(db, GROUP, "stale")?.is_none());
            assert!(storage::message(db, GROUP, "interrupt")?.is_some());
            assert!(read_state(db, GROUP)?.wake_at.unwrap() > new);
            Ok(())
        })
        .unwrap();
}
