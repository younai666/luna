use super::*;
use crate::api::group_chat::tests::{message, seed, Temp};
use crate::living_timeline::read_live;

#[tokio::test]
async fn a_published_mention_reply_keeps_only_this_group_active_across_midnight() {
    use crate::living_timeline::{group_wake_awake, group_wake_plan};
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let card = CharacterCardDto {
        id: "card_0".into(),
        scene: "早睡早起".into(),
        ..Default::default()
    };
    let offset = 540;
    let midnight = 20_800 * 86_400_000_i64 - i64::from(offset) * 60_000;
    let at = midnight - 30_000;
    let mut user = message("ping", None, "我", "@晚晚 还在吗");
    user.mentioned_card_ids.push(card.id.clone());
    user.sent_at_ms = at;
    let group = "group_test";
    let member = |db: &rusqlite::Connection, group: &str| -> DbResult<GroupMemberDto> {
        Ok(storage::details(db, group)?
            .members
            .into_iter()
            .find(|m| m.card_id == card.id)
            .unwrap())
    };
    let before = store
        .write_with(|db| {
            seed(db)?;
            db.execute_batch(
                "INSERT INTO chat_groups(group_id,name,announcement,created_at_ms,updated_at_ms)
                VALUES('other','另一个群','',1,1);
                INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
                VALUES('other','card_0','晚晚','',1);",
            )?;
            member(db, group)
        })
        .unwrap();
    let (live, awake) = store
        .read_with(|db| member_presence(db, &before, &card, at, offset))
        .unwrap();
    assert!(!awake && live.activity.contains("短暂醒来"));
    let named = director::Preselection::new(
        director::TurnContext {
            turn_id: "ping",
            user: &user,
            quote: None,
            history: &[],
            relations: &[],
            now: at,
            minute: 1439,
            density: 0,
            event: None,
            sticker_requested: false,
        },
        [director::Eligible {
            member: &before,
            condition: live.condition_at(at),
            awake,
            configured: true,
            social_weight: 0,
            can_image: false,
        }],
    )
    .schedule(director::DEADLINE, async |_, _| panic!("direct ping"))
    .await;
    assert_eq!(named.speakers[0].card_id, card.id);
    let sent = at + 10_000;
    let mut reply = message("answer", Some(&card.id), "晚晚", "刚看到，怎么了");
    reply.sent_at_ms = sent;
    reply.local_date = resolve_local_clock(sent, offset).local_date;
    let reply = store
        .write_with(|db| {
            assert_eq!(member(db, group)?.last_spoke_at_ms, None);
            storage::insert(db, group, "ping", reply)
        })
        .unwrap();
    let now = midnight + 10_000;
    let (speaker, live, awake) = store
        .read_with(|db| {
            let speaker = member(db, group)?;
            assert_eq!(speaker.last_spoke_at_ms, Some(sent));
            let (live, awake) = member_presence(db, &speaker, &card, now, offset)?;
            assert!(director::is_online(live.condition_at(now), awake));
            assert!(live.activity.contains("还醒着"));
            assert!(!member_presence(db, &member(db, "other")?, &card, now, offset)?.1);
            assert!(!member_presence(db, &speaker, &card, sent - 1, offset)?.1);
            assert!(!member_presence(db, &speaker, &card, sent + 180_001, offset)?.1);
            assert!(!group_wake_awake(
                &group_wake_plan(db, &card, now, offset)?.slots[0]
            ));
            assert!(read_live(db, &card.id)?.is_none());
            Ok((speaker, live, awake))
        })
        .unwrap();
    let mut followup = message("next", None, "我", "然后呢？");
    followup.sent_at_ms = now;
    let history = [reply];
    let selection = director::Preselection::new(
        director::TurnContext {
            turn_id: "next",
            user: &followup,
            quote: None,
            history: &history,
            relations: &[],
            now,
            minute: 0,
            density: 2,
            event: None,
            sticker_requested: false,
        },
        [director::Eligible {
            member: &speaker,
            condition: live.condition_at(now),
            awake,
            configured: true,
            social_weight: 0,
            can_image: false,
        }],
    );
    for proposal in [
        None,
        Some(r#"{"mode":"silent","tempo":"quiet"}"#),
        Some(r#"{"mode":"silent"}"#),
    ] {
        let next = selection
            .schedule(director::DEADLINE, async |_, input| {
                let json: serde_json::Value = serde_json::from_str(input).unwrap();
                assert_eq!(json["last_speaker"], 1);
                assert_eq!(json["candidates"][0]["online"], true);
                proposal.map(str::to_owned)
            })
            .await;
        assert_eq!(next.speakers.len(), 1);
        assert_eq!(next.speakers[0].card_id, card.id);
        assert!(next.speakers[0].not_before_ms < now + 7_000);
    }
}

#[test]
fn group_projection_tracks_the_current_slot_not_a_stale_private_snapshot() {
    use crate::living_timeline::{
        apply_reactive_replan, group_wake_live, group_wake_plan, PlanSource, ScheduleMutationCue,
    };
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let day = 20_800 * 86_400_000_i64;
    let hour = 3_600_000;
    let card = CharacterCardDto {
        id: "card_0".into(),
        character_setting: "夜猫子".into(),
        ..Default::default()
    };
    let cue = ScheduleMutationCue::from_directive("私密卧室|已经熟睡|安静|available|low|neutral").unwrap();
    apply_reactive_replan(
        &store,
        &card,
        day + hour,
        0,
        Some(&cue),
        PlanSource::ChatMutation,
        None,
    )
    .unwrap();
    store
        .read_with(|db| {
            let original = read_live(db, &card.id)?.unwrap();
            let (live, awake) = group_presence(db, &card, day + hour, 0, false)?;
            assert!(!awake && !live.location.contains("私密"));
            // Sunday: the owl sleeps until 11:30; the private 01:00
            // snapshot does not keep the group asleep past that boundary.
            assert!(!group_presence(db, &card, day + 11 * hour, 0, false)?.1);
            let (later, awake) = group_presence(db, &card, day + 11 * hour + hour / 2, 0, false)?;
            assert!(awake && !later.activity.contains("熟睡"));
            assert_eq!(read_live(db, &card.id)?, Some(original));
            Ok(())
        })
        .unwrap();

    // A late private conversation without a state directive creates a
    // static plan. Recovery and the card's 03:00–10:30 sleep must agree.
    let day = day + 24 * hour;
    apply_reactive_replan(&store, &card, day + hour, 0, None, PlanSource::ChatMutation, None).unwrap();
    store
        .read_with(|db| {
            assert!(group_presence(db, &card, day + hour, 0, false)?.1);
            for at in [day + 2 * hour, day + 8 * hour, day + 10 * hour] {
                let plan = group_wake_plan(db, &card, at, 0)?;
                assert!(!group_wake_live(db, &card, &plan, at, 0)?
                    .activity
                    .contains("昨夜聊"));
                assert!(!group_presence(db, &card, at, 0, false)?.1);
            }
            assert!(group_presence(db, &card, day + 10 * hour + hour / 2, 0, false)?.1);
            Ok(())
        })
        .unwrap();
}

#[test]
fn normal_group_reply_keeps_a_dm_replan_private_and_distinguishes_busy_from_sleep() {
    use crate::living_timeline::{apply_reactive_replan, Availability, PlanSource, ScheduleMutationCue};

    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let at = 1_797_012_000_000;
    let clock = resolve_local_clock(at, 0);
    assert!(!is_late_night(clock.minute_of_day));
    let card = CharacterCardDto {
        id: "card_0".into(),
        ..Default::default()
    };
    let cue =
        ScheduleMutationCue::from_directive("私密地点A|私密活动B|私密余韵C|busy|low|reflective").unwrap();
    apply_reactive_replan(&store, &card, at, 0, Some(&cue), PlanSource::ChatMutation, None)
        .unwrap()
        .unwrap();
    store
        .read_with(|db| {
            let dm = read_live(db, &card.id)?.unwrap();
            assert_eq!(dm.source, PlanSource::ChatMutation);
            assert_eq!(dm.location, cue.location);
            assert_eq!(dm.activity, cue.activity);
            assert_eq!(dm.mood_at(at), cue.mood);
            assert!(dm.emotion_strength(at) > 0);
            let (group, awake) = group_presence(db, &card, at, 0, false)?;
            let condition = dm.condition_at(at);
            assert_eq!(condition.availability, Availability::Busy);
            assert!(awake);
            assert_eq!(away_status(condition, awake), Some("忙碌"));

            assert!(!group.location.is_empty() && !group.activity.is_empty());
            assert_ne!(group.location, dm.location);
            assert_ne!(group.activity, dm.activity);
            assert!(!group.mood_at(at).contains(&cue.mood));
            assert_eq!(group.condition_at(at), condition);
            assert_eq!(group.emotion_strength(at), 0);
            assert_eq!(read_live(db, &card.id)?, Some(dm.clone()));

            let (active, awake) = group_presence(db, &card, at, 0, true)?;
            assert!(director::is_online(active.condition_at(at), awake));
            assert_eq!(read_live(db, &card.id)?, Some(dm));
            Ok(())
        })
        .unwrap();
}

fn input(id: &str, text: &str) -> GroupUserMessageInput {
    GroupUserMessageInput {
        message_id: id.into(),
        sender_name: "我".into(),
        content: text.into(),
        mentioned_card_ids: Vec::new(),
        is_mention_all: false,
        sticker: None,
        photo_count: 0,
        reply_to_message_id: None,
        local_offset_minutes: 540,
    }
}

fn slots(store: &Store, user: &str, cards: &[&str]) -> GroupTurnPlanDto {
    store
        .write_with(|db| {
            let active = storage::active(db, "group_test")?.unwrap();
            storage::set_plan(
                db,
                "group_test",
                GroupTurnPlanDto {
                    turn_id: active.id,
                    user_message_id: user.into(),
                    mode: GroupTurnMode::Respond,
                    hot: false,
                    speakers: cards
                        .iter()
                        .map(|&card| GroupSpeakerPlanDto {
                            card_id: card.into(),
                            after_card_id: None,
                            wave: GroupReplyWave::First,
                            not_before_ms: now_ms(),
                            brief: false,
                            intent: String::new(),
                        })
                        .collect(),
                    reactions: Vec::new(),
                    late_lurker: None,
                    ai_sticker_budget: 1,
                    merged_user_message_ids: None,
                    image_attempts: None,
                    image_speakers: None,
                    addressed_card_ids: None,
                    interrupted_mid_wave: false,
                    self_followup: false,
                },
            )
        })
        .unwrap()
}

fn draft(messages: Vec<GroupMessageDto>) -> GroupPreparedReplyDto {
    GroupPreparedReplyDto {
        voice_requested: None,
        status: GroupReplyStatus::Sent,
        messages,
        next_message_index: 0,
        completed: false,
        attention: ReplyAttention::Regular,
        rhythm: ReplyTypingRhythm::Steady,
        pending_reaction: None,
        image: None,
        followup: false,
    }
}

#[tokio::test]
async fn group_image_commit_requires_archive_and_records_the_picture_for_peers() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    store.write_with(|db| seed(db)).unwrap();
    let group = "group_test";
    let card = "card_0";
    for (ask, photo, saved) in [
        ("first-ask", "missing-image", false),
        ("second-ask", "saved-image", true),
    ] {
        append(&store, group, input(ask, "发张图")).unwrap();
        let plan = slots(&store, ask, &[card]);
        assert!(serde_json::to_value(&plan)
            .unwrap()
            .get("image_attempts")
            .is_none());
        store
            .write_with(|db| storage::reserve_image(db, group, &plan, card))
            .unwrap();
        let active = store.read_with(|db| storage::active(db, group)).unwrap().unwrap();
        assert_eq!(active.plan.unwrap().image_attempts.unwrap(), [card]);

        let groups = activity(&store, group);
        let mut row = message(photo, Some(card), "晚晚", "");
        row.reply_to_message_id = Some(ask.into());
        row.photo_count = 1;
        groups.writer.lock().unwrap().insert(
            ReplyKey::new(&plan.turn_id, card),
            DraftSlot::Ready(GroupPreparedReplyDto {
                voice_requested: None,
                status: GroupReplyStatus::Sent,
                messages: vec![row],
                next_message_index: 0,
                completed: false,
                attention: ReplyAttention::Regular,
                rhythm: ReplyTypingRhythm::Steady,
                pending_reaction: None,
                image: Some(GroupReplyImageDto {
                    message_index: 0,
                    directive: ImageGenDirectiveDto {
                        prompt: "blue cat".into(),
                        is_gif: false,
                        use_img2img: false,
                    },
                }),
                followup: false,
            }),
        );
        let delivered = deliver(
            store.clone(),
            group.into(),
            plan.turn_id,
            card.into(),
            0,
            saved,
            false,
            None,
        )
        .await
        .unwrap();
        let archived = store.read_with(|db| storage::message(db, group, photo)).unwrap();
        if saved {
            let archived = archived.unwrap();
            assert_eq!(delivered.messages.as_slice(), std::slice::from_ref(&archived));
            assert_eq!(archived.reply_to_message_id.as_deref(), Some(ask));
            let peer = formatter::history("card_1", &[archived]);
            assert!(peer[0].content.contains("晚晚]: [图片]"));
            let reacted = store
                .write_with(|db| {
                    storage::set_reaction(
                        db,
                        group,
                        photo,
                        &GroupReactionDto {
                            card_id: "card_1".into(),
                            emoji: "👍".into(),
                            message_id: Some(photo.into()),
                        },
                    )?;
                    storage::message(db, group, photo)
                })
                .unwrap()
                .unwrap();
            assert_eq!(reacted.reactions[0].emoji, "👍");
        } else {
            assert_eq!(delivered.status, GroupReplyStatus::Failed);
            assert!(archived.is_none());
        }
    }
}

#[tokio::test]
async fn active_event_interrupts_an_old_turn_and_a_new_user_message_replaces_it() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    store.write_with(|db| seed(db)).unwrap();
    let group = "group_test";
    append(&store, group, input("ask", "在忙吗")).unwrap();
    let old = slots(&store, "ask", &["card_0"]);
    let state = activity(&store, group);
    let mut revision = state.changes.subscribe();
    let event = pat(&store, group, "card_0", 540).unwrap();
    assert!(revision.has_changed().unwrap());
    revision.borrow_and_update();
    assert!(store
        .read_with(|db| read_slot(db, group, &old.turn_id, "card_0", false))
        .unwrap()
        .is_err());
    let active = store.read_with(|db| storage::active(db, group)).unwrap().unwrap();
    assert_eq!(active.user_id, event.message_id);
    assert!(active.plan.is_none());
    append(&store, group, input("interrupt", "先等一等")).unwrap();
    assert!(revision.has_changed().unwrap());
    assert!(schedule(
        store.clone(),
        group.into(),
        event.message_id,
        vec![],
        false,
        request_tasks::start()
    )
    .await
    .is_err());
}

#[test]
fn peer_pings_promote_once_within_budget_and_skip_cooled_members() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let group = "group_test";
    store
        .write_with(|db| {
            seed(db)?;
            for (id, nickname) in [(2, "青梅"), (3, "松果")] {
                db.execute(
                    "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
                    VALUES(?1,?2,?3,'',1)",
                    rusqlite::params![group, format!("card_{id}"), nickname],
                )?;
            }
            Ok(())
        })
        .unwrap();
    append(&store, group, input("hot", "笑死了，这是谁干的")).unwrap();
    let plan = slots(&store, "hot", &["card_0", "card_1"]);
    let noon = 1_796_698_800_000;
    store
        .write_with(|db| {
            let turn = &plan.turn_id;
            let person = |db, card: &str, target: &str| -> DbResult<()> {
                let mut row = message(card, Some(card), card, "顺口点名");
                row.mentioned_card_ids.push(target.into());
                storage::insert(db, group, turn, row)?;
                let mut active = storage::active(db, group)?.unwrap();
                complete(db, group, &mut active, card, GroupReplyStatus::Sent)
            };
            let mut first = message(
                "first",
                Some("card_0"),
                "晚晚",
                "@松果 看这里。青梅，你把杯子藏哪了？",
            );
            first.mentioned_card_ids = vec!["card_3".into()];
            storage::insert(db, group, turn, first)?;
            db.execute(
                "UPDATE chat_group_members SET last_spoke_at_ms=?1 WHERE card_id='card_3'",
                [noon - 10_000],
            )?;
            let mut active = storage::active(db, group)?.unwrap();
            complete(db, group, &mut active, "card_0", GroupReplyStatus::Sent)?;
            assert!(promote_mention(db, group, turn, "card_0", noon, |_, _| Ok(false))?.is_none());
            let first = promote_mention(db, group, turn, "card_0", noon, |_, _| Ok(true))?.unwrap();
            assert_eq!(first.card_id, "card_2");
            assert_eq!(first.after_card_id.as_deref(), Some("card_0"));
            assert!(read_slot(db, group, turn, "card_2", false)?.is_ok());
            assert_eq!(
                promote_mention(db, group, turn, "card_0", noon, |_, _| Ok(true))?.unwrap(),
                first
            );
            person(db, "card_2", "card_3")?;
            assert!(promote_mention(db, group, turn, "card_2", noon + 30_000, |_, _| Ok(true))?.is_none());
            let active = storage::active(db, group)?.unwrap();
            assert_eq!(active.mention_hops, 1);
            assert_eq!(active.plan.unwrap().speakers.len(), 3);
            Ok(())
        })
        .unwrap();
}

#[test]
fn short_group_followup_recalls_recent_topic_explicit_quote_and_peer_anchor() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let group = "group_test";
    let at = 1_796_698_800_000;
    store
        .write_with(|db| {
            seed(db)?;
            let mut quoted = message("quoted", Some("card_1"), "群友1", "黄铜罗盘");
            quoted.sent_at_ms = at - 3_600_000;
            let mut stale = message("stale", None, "我", "橡木抽屉");
            stale.sent_at_ms = at - 3_600_000;
            let mut nearby = message("nearby", None, "我", "青瓷茶壶");
            nearby.sent_at_ms = at - 5_000;
            for row in [quoted, stale, nearby] {
                storage::insert(db, group, "old", row)?;
            }
            let mut hidden = message("recalled", Some("card_1"), "群友1", "银色怀表");
            hidden.sent_at_ms = at - 4_000;
            hidden.recalled = true;
            storage::insert(db, group, "old", hidden)?;
            let mut ask = input("follow", "后来呢？");
            ask.reply_to_message_id = Some("quoted".into());
            let (active, _) = storage::begin(db, group, ask, Ok, at)?;
            let context = context(db, group, &active, at, &[])?;
            let mut peer = message("peer", Some("card_1"), "群友1", "琉璃灯罩");
            peer.sent_at_ms = at + 1;
            let peer = storage::insert(db, group, &active.id, peer)?;
            let history = storage::page(db, group, None, 20)?;
            let today = &context.clock.local_date;
            db.execute("INSERT INTO role_memory(card_id) VALUES('card_0')", [])?;
            for (id, topic) in [
                ("quote", "黄铜罗盘"),
                ("recent", "青瓷茶壶"),
                ("peer", "琉璃灯罩"),
                ("stale", "橡木抽屉"),
                ("recalled", "银色怀表"),
            ] {
                db.execute(
                    "INSERT INTO memories(card_id,note_id,source_scope,content,normalized,terms,topic,
                     kind,origin,importance,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
                     VALUES('card_0',?1,'group:group_test',?2,?2,?3,?4,0,0,5,?5,?5,?5,?6,?6)",
                    rusqlite::params![
                        id,
                        topic,
                        crate::memory::terms::index(&[topic]),
                        id,
                        at - 86_400_000,
                        today
                    ],
                )?;
            }
            let text = &context.user.content;
            let observations = |query: &RecallQuery| -> DbResult<Vec<String>> {
                Ok(crate::memory::group_dialogue_context(db, "card_0", group, today, query)?.observations)
            };
            assert!(observations(
                &RecallQuery::new(false, [(text.as_str(), None)]).with_current_text(text, None, at)
            )?
            .is_empty());
            let without_peer = observations(&group_recall_query(text, &context, &[], &history, at + 2))?;
            assert!(without_peer.iter().any(|item| item.contains("黄铜罗盘")));
            assert!(without_peer.iter().any(|item| item.contains("青瓷茶壶")));
            assert!(!without_peer.iter().any(|item| item.contains("琉璃灯罩")));
            let with_peer = observations(&group_recall_query(text, &context, &[peer], &history, at + 2))?;
            assert!(with_peer.first().is_some_and(|item| item.contains("琉璃灯罩")));
            assert!(with_peer.iter().any(|item| item.contains("黄铜罗盘")));
            assert!(!with_peer
                .iter()
                .any(|item| item.contains("橡木抽屉") || item.contains("银色怀表")));
            Ok(())
        })
        .unwrap();
}

#[tokio::test]
async fn independent_drafts_interleave_while_dependent_slot_waits_for_its_actor() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let group = "group_test";
    store
        .write_with(|db| {
            seed(db)?;
            db.execute(
                "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
                VALUES('group_test','card_2','青梅','',1)",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    append(&store, group, input("ask", "群友们看看")).unwrap();
    let mut plan = slots(&store, "ask", &["card_0", "card_1", "card_2"]);
    plan.speakers[1].after_card_id = Some("card_0".into());
    store
        .write_with(|db| {
            db.execute(
                "UPDATE group_active_turns SET plan_json=?1",
                [serde_json::to_string(&plan)?],
            )?;
            Ok(())
        })
        .unwrap();
    let turn = &plan.turn_id;
    let state = activity(&store, group);
    {
        let mut drafts = state.writer.lock().unwrap();
        for (card, ids) in [("card_0", ["a0", "a1"]), ("card_2", ["c0", "c1"])] {
            drafts.insert(
                ReplyKey::new(turn, card),
                DraftSlot::Ready(draft(
                    ids.into_iter()
                        .map(|id| message(id, Some(card), card, id))
                        .collect(),
                )),
            );
        }
    }
    let commit = |card, index, request| {
        commit_due(&store, group, turn, card, index, false, false, request).map(|outcome| outcome.reply)
    };
    let dependency_ready = || {
        store
            .read_with(|db| read_slot(db, group, turn, "card_1", false))
            .unwrap()
            .is_ok()
    };
    assert!(!dependency_ready());
    assert_eq!(
        commit("card_2", 1, None).unwrap().status,
        GroupReplyStatus::Waiting
    );
    let c0 = commit("card_2", 0, None).unwrap();
    let a0 = commit("card_0", 0, None).unwrap();
    assert_eq!(commit("card_2", 0, None).unwrap(), c0);
    assert!(!dependency_ready());
    assert_eq!(commit("card_0", 1, None).unwrap().messages[0].position, 4);
    assert!(dependency_ready());
    assert_eq!(c0.messages[0].position, 2);
    assert_eq!(a0.messages[0].position, 3);
    let canceled = request_tasks::start();
    request_tasks::cancel(canceled);
    let out = deliver(
        store.clone(),
        group.into(),
        turn.clone(),
        "card_2".into(),
        1,
        false,
        false,
        Some(canceled),
    )
    .await
    .unwrap();
    assert_eq!(out.status, GroupReplyStatus::Superseded);
    assert!(state
        .writer
        .lock()
        .unwrap()
        .contains_key(&ReplyKey::new(turn, "card_2")));
    append(&store, group, input("new", "等等")).unwrap();
    assert!(state.writer.lock().unwrap().is_empty());
    assert_eq!(
        commit("card_2", 1, None).unwrap().status,
        GroupReplyStatus::Superseded
    );
    let history = store.read_with(|db| storage::page(db, group, None, 20)).unwrap();
    assert_eq!(
        history
            .iter()
            .map(|row| row.message_id.as_str())
            .collect::<Vec<_>>(),
        ["ask", "c0", "a0", "a1", "new"]
    );
}

#[test]
fn observer_reacts_only_to_a_current_committed_cue_with_one_turn_budget() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let group = "group_test";
    store
        .write_with(|db| {
            seed(db)?;
            db.execute(
                "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
                VALUES('group_test','card_2','青梅','',1), ('group_test','card_3','松果','',1)",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    append(&store, group, input("ask", "来看群里的热梗")).unwrap();
    let plan = slots(&store, "ask", &["card_0", "card_1"]);
    let at = 1_796_698_800_000;
    let reaction = store
        .write_with(|db| {
            let mut active = storage::active(db, group)?.unwrap();
            let mut neutral = message("neutral", Some("card_0"), "晚晚", "我看看");
            neutral.sent_at_ms = at;
            let neutral = storage::insert(db, group, &plan.turn_id, neutral)?;
            let online = |member: &GroupMemberDto, _: i32| Ok(member.card_id != "card_3");
            assert!(observe_reply(db, group, &mut active, &neutral, online)?.is_empty());
            let mut photo = message("photo", Some("card_0"), "晚晚", "");
            photo.photo_count = 1;
            photo.sent_at_ms = at;
            let photo = storage::insert(db, group, &plan.turn_id, photo)?;
            let reactions = observe_reply(db, group, &mut active, &photo, online)?;
            assert_eq!(reactions.len(), 1);
            assert_eq!(reactions[0].card_id, "card_2");
            assert_eq!(reactions[0].emoji, "👀");
            assert_eq!(reactions[0].message_id.as_deref(), Some("photo"));
            assert!(observe_reply(db, group, &mut active, &photo, online)?.is_empty());
            Ok(reactions[0].clone())
        })
        .unwrap();
    let row = apply_reaction(&store, group, &plan.turn_id, reaction.clone(), None)
        .unwrap()
        .unwrap();
    assert_eq!(row.reactions[0].emoji, "👀");
    assert!(
        apply_reaction(&store, group, &plan.turn_id, reaction.clone(), None)
            .unwrap()
            .is_none()
    );
    append(&store, group, input("interrupt", "换话题")).unwrap();
    assert!(apply_reaction(&store, group, &plan.turn_id, reaction, None)
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn draft_is_unpublished_until_due_and_new_burst_discards_remaining_items() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    store.write_with(|db| seed(db)).unwrap();
    let group = "group_test";
    let card = "card_0";
    append(&store, group, input("ask", "看这个")).unwrap();
    let plan = slots(&store, "ask", &[card, "card_1"]);
    let id = &plan.turn_id;
    let activity = activity(&store, group);
    let mut first = message("out1", Some(card), "晚晚", "第一条");
    first.reply_to_message_id = Some("ask".into());
    let second = message("out2", Some(card), "晚晚", "第二条");
    let draft = GroupPreparedReplyDto {
        voice_requested: None,
        status: GroupReplyStatus::Sent,
        messages: vec![first, second],
        next_message_index: 0,
        completed: false,
        attention: ReplyAttention::Engaged,
        rhythm: ReplyTypingRhythm::Steady,
        pending_reaction: Some(GroupReactionDto {
            card_id: card.into(),
            emoji: "😂".into(),
            message_id: Some("ask".into()),
        }),
        image: None,
        followup: false,
    };
    activity
        .writer
        .lock()
        .unwrap()
        .insert(ReplyKey::new(id, card), DraftSlot::Ready(draft));
    let page = || store.read_with(|db| storage::page(db, group, None, 10)).unwrap();
    assert_eq!(page().len(), 1);
    let future = request_tasks::start();
    let skipped = deliver(
        store.clone(),
        group.into(),
        id.clone(),
        card.into(),
        1,
        false,
        false,
        Some(future),
    )
    .await
    .unwrap();
    assert_eq!(skipped.status, GroupReplyStatus::Waiting);
    let request = request_tasks::start();
    let arrived = deliver(
        store.clone(),
        group.into(),
        id.clone(),
        card.into(),
        0,
        false,
        false,
        Some(request),
    )
    .await
    .unwrap();
    assert_eq!(arrived.messages[0].reply_to_message_id.as_deref(), Some("ask"));
    let repeated = deliver(
        store.clone(),
        group.into(),
        id.clone(),
        card.into(),
        0,
        false,
        false,
        None,
    )
    .await
    .unwrap();
    assert_eq!(repeated.messages, arrived.messages);
    assert_eq!(page().len(), 2);
    let stage = prepare(
        store.clone(),
        group.into(),
        id.clone(),
        card.into(),
        vec![],
        Some(request_tasks::start()),
    )
    .await
    .unwrap();
    assert_eq!(stage.next_message_index, 1);
    assert!(!stage.completed);
    let canceled = request_tasks::start();
    request_tasks::cancel(canceled);
    let late = deliver(
        store.clone(),
        group.into(),
        id.clone(),
        card.into(),
        1,
        false,
        false,
        Some(canceled),
    )
    .await
    .unwrap();
    assert_eq!(late.status, GroupReplyStatus::Superseded);
    assert_eq!(page().len(), 2);
    assert!(page()[0].reactions.is_empty());
    append(&store, group, input("new", "换个话题")).unwrap();
    let stale = deliver(
        store.clone(),
        group.into(),
        id.clone(),
        card.into(),
        1,
        false,
        false,
        None,
    )
    .await
    .unwrap();
    assert_eq!(stale.status, GroupReplyStatus::Superseded);
    assert_eq!(
        page()
            .iter()
            .map(|row| row.message_id.as_str())
            .collect::<Vec<_>>(),
        ["ask", "out1", "new"]
    );
    assert!(activity.writer.lock().unwrap().is_empty());
}

#[tokio::test]
async fn unavailable_member_finalizes_only_the_failed_slot() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    store.write_with(|db| seed(db)).unwrap();
    let group = "group_test";
    append(&store, group, input("ask", "还在吗")).unwrap();
    let plan = slots(&store, "ask", &["card_0", "card_1"]);
    // The plan may outlive a role's existence or provider configuration.
    store
        .write_with(|db| storage::remove_card_memberships(db, "card_0"))
        .unwrap();
    let failed = prepare(
        store.clone(),
        group.into(),
        plan.turn_id.clone(),
        "card_0".into(),
        Vec::new(),
        Some(request_tasks::start()),
    )
    .await
    .unwrap();
    assert!(failed.completed && failed.status == GroupReplyStatus::Failed);
    assert!(store
        .read_with(|db| read_slot(db, group, &plan.turn_id, "card_1", false))
        .unwrap()
        .is_ok());
}

#[tokio::test]
async fn merged_director_context_preserves_earlier_mentions_and_latest_row() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    store.write_with(|db| seed(db)).unwrap();
    let group = "group_test";
    let mut first = input("one", "@晚晚 你看这个");
    first.mentioned_card_ids.push("card_0".into());
    first.photo_count = 1;
    let first = append(&store, group, first).unwrap();
    let last = append(&store, group, input("two", "刚拍的")).unwrap();
    let active = store.read_with(|db| storage::active(db, group)).unwrap().unwrap();
    let context = store
        .read_with(|db| {
            context(
                db,
                group,
                &active,
                now_ms(),
                std::slice::from_ref(&first.message_id),
            )
        })
        .unwrap();
    assert_eq!(context.user.content, "@晚晚 你看这个\n刚拍的");
    assert_eq!(context.user.mentioned_card_ids, ["card_0"]);
    assert_eq!(context.user.photo_count, 1);
    let canceled = request_tasks::start();
    request_tasks::cancel(canceled);
    assert!(schedule(
        store.clone(),
        group.into(),
        last.message_id.clone(),
        vec![first.message_id.clone()],
        false,
        canceled
    )
    .await
    .is_err());
    let planned = schedule(
        store.clone(),
        group.into(),
        last.message_id.clone(),
        vec![
            first.message_id.clone(),
            first.message_id.clone(),
            last.message_id.clone(),
        ],
        false,
        request_tasks::start(),
    )
    .await
    .unwrap();
    assert_eq!(planned.user_message, last);
    assert_eq!(planned.plan.merged_user_message_ids, Some(vec![first.message_id]));
    clear(&store, group, false).unwrap();
    assert!(schedule(
        store.clone(),
        group.into(),
        last.message_id,
        Vec::new(),
        false,
        request_tasks::start()
    )
    .await
    .is_err());
    assert!(store
        .read_with(|db| storage::page(db, group, None, 5))
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn cancel_wakes_duplicate_prepare_without_blocking_a_second_card() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    store.write_with(|db| seed(db)).unwrap();
    let group = "group_test";
    append(&store, group, input("ask", "在吗")).unwrap();
    let plan = slots(&store, "ask", &["card_0", "card_1"]);
    let state = activity(&store, group);
    let (_loading, receiver) = watch::channel(());
    {
        let mut slots = state.writer.lock().unwrap();
        slots.insert(
            ReplyKey::new(&plan.turn_id, "card_0"),
            DraftSlot::Loading(receiver),
        );
        slots.insert(
            ReplyKey::new(&plan.turn_id, "card_1"),
            DraftSlot::Ready(draft(vec![message("second", Some("card_1"), "群友1", "我先来")])),
        );
    }
    let id = request_tasks::start();
    let prepare = prepare(
        store.clone(),
        group.into(),
        plan.turn_id.clone(),
        "card_0".into(),
        Vec::new(),
        Some(id),
    );
    tokio::pin!(prepare);
    tokio::select! {
        biased;
        _ = &mut prepare => panic!("The duplicate slot is still occupied"),
        _ = tokio::task::yield_now() => {}
    }
    let other = super::prepare(
        store.clone(),
        group.into(),
        plan.turn_id.clone(),
        "card_1".into(),
        vec![],
        Some(request_tasks::start()),
    )
    .await
    .unwrap();
    assert_eq!(other.messages[0].message_id, "second");
    request_tasks::cancel(id);
    let canceled = tokio::time::timeout(Duration::from_millis(300), &mut prepare)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(canceled.status, GroupReplyStatus::Superseded);
    assert!(store
        .read_with(|db| read_slot(db, group, &plan.turn_id, "card_0", false))
        .unwrap()
        .is_ok());
}

#[test]
fn an_abandoned_interrupted_bubble_does_not_keep_the_group_alive() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let state = activity(&store, "expired");
    state.draining.lock().unwrap().insert(
        ReplyKey::new("t", "card"),
        InterruptedBubble {
            index: 0,
            row: message("m", Some("card"), "晚晚", "旧消息"),
            queued: Instant::now() - REPLY_DEADLINE,
        },
    );
    drop(state);
    assert!(activity(&store, "expired").draining.lock().unwrap().is_empty());
}

#[tokio::test]
async fn graceful_single_bubble_drain_commits_one_imminent_bubble_after_interjection_and_rejects_second() {
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    store.write_with(|db| seed(db)).unwrap();
    let group = "group_test";
    let card = "card_0";
    append(&store, group, input("ask", "刚才说什么")).unwrap();
    let plan = slots(&store, "ask", &[card, "card_1"]);
    let state = activity(&store, group);
    state.writer.lock().unwrap().insert(
        ReplyKey::new(&plan.turn_id, card),
        DraftSlot::Ready(draft(vec![
            message("imm_0", Some(card), "晚晚", "这一句马上发"),
            message("imm_1", Some(card), "晚晚", "下一句不该发"),
        ])),
    );
    // No caller holds an Activity across separate bridge calls.
    drop(state);
    // User interjects mid-wave, which moves Ready slots into `draining`.
    append(&store, group, input("interject", "等一下先看我")).unwrap();

    let non_graceful = deliver(
        store.clone(),
        group.into(),
        plan.turn_id.clone(),
        card.into(),
        0,
        false,
        false,
        None,
    )
    .await
    .unwrap();
    assert_eq!(non_graceful.status, GroupReplyStatus::Superseded);

    let drained = deliver(
        store.clone(),
        group.into(),
        plan.turn_id.clone(),
        card.into(),
        0,
        false,
        true,
        None,
    )
    .await
    .unwrap();
    assert_eq!(drained.status, GroupReplyStatus::Sent);
    assert_eq!(drained.messages[0].message_id, "imm_0");

    let second = deliver(
        store.clone(),
        group.into(),
        plan.turn_id,
        card.into(),
        1,
        false,
        true,
        None,
    )
    .await
    .unwrap();
    assert_eq!(second.status, GroupReplyStatus::Superseded);
    let history = store.read_with(|db| storage::page(db, group, None, 10)).unwrap();
    assert_eq!(
        history
            .iter()
            .map(|row| row.message_id.as_str())
            .collect::<Vec<_>>(),
        ["ask", "interject", "imm_0"]
    );
}
