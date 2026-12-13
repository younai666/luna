use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use super::*;
use crate::api::chat_completion::{group_directive_draft, group_wire_prefix, pace_group_bubbles};
use crate::api::provider_config::{ApiProtocol, CharacterCardDto};
use crate::background_inbox::unique_id;
use crate::living_timeline::{Availability, CharacterCondition, Energy};
use crate::memory::{now_ms, SCHEMA_VERSION};

fn drowsy() -> CharacterCondition {
    CharacterCondition {
        availability: Availability::Distracted,
        energy: Energy::Low,
        tone: crate::living_timeline::MoodTone::Reflective,
    }
}

fn members() -> Vec<GroupMemberDto> {
    (0..10)
        .map(|index| GroupMemberDto {
            card_id: format!("card_{index}"),
            nickname: format!("群友{index}"),
            role_summary: "会拍照也会修自行车".into(),
            joined_at_ms: 1,
            last_spoke_at_ms: None,
        })
        .collect()
}

pub(super) fn message(
    id: &str,
    sender: Option<&str>,
    name: &str,
    content: &str,
) -> GroupMessageDto {
    GroupMessageDto {
        position: 0,
        message_id: id.into(),
        sender_card_id: sender.map(str::to_owned),
        sender_name: name.into(),
        content: content.into(),
        mentioned_card_ids: vec![],
        is_mention_all: false,
        is_system_event: false,
        mentions_user: false,
        mention_tags: None,
        reactions: vec![],
        sticker_id: None,
        sticker_desc: None,
        sticker: None,
        photo_count: 0,
        photo_desc: None,
        reply_to_message_id: None,
        sent_at_ms: 1_796_663_400_000,
        local_date: "2026-12-08".into(),
        local_offset_minutes: 540,
        recalled: false,
    }
}

#[allow(clippy::too_many_arguments, reason = "fixture for policy and caller-controlled eligibility")]
fn select<'a>(
    id: &'a str,
    user: &'a GroupMessageDto,
    quote: Option<&'a GroupMessageDto>,
    members: &'a [GroupMemberDto],
    minute: u16,
    density: u32,
    condition: impl Fn(usize) -> CharacterCondition,
    configured: impl Fn(usize) -> bool,
) -> director::Preselection<'a> {
    director::Preselection::new(
        director::TurnContext {
            turn_id: id,
            user,
            quote,
            history: &[], relations: &[],
            now: user.sent_at_ms,
            minute,
            density,
            event: None,
            sticker_requested: false,
        },
        members
            .iter()
            .enumerate()
            .map(|(index, member)| director::Eligible {
                member,
                condition: condition(index),
                configured: configured(index),
                social_weight: 0,
                awake: true,
                can_image: false,
            }),
    )
}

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
    let format = |after| formatter::format(&card, &group, &history, formatter::Current {
        speaker, after, quoted: None, search_user_id: Some("now"), local_offset_minutes: 540,
        is_system_event: false, now: user.sent_at_ms, live: None, condition: CharacterCondition::default(),
        sticker_allowed: false, sticker_labels: &[], sticker_requested: false, image: None,
        recall_allowed: false, photos: vec![], bubbles: 1, memory: Default::default(),
        recent_threads: &[], addressed_card_ids: &[], merged_user_message_ids: &[], away_members: &[],
        interrupted_mid_wave: false, self_followup: false,
    });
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

fn prompt_fixture() -> (CharacterCardDto, GroupDetailsDto, GroupSpeakerPlanDto) {
    let card = CharacterCardDto {
        id: "card_0".into(),
        name: "林晚".into(),
        character_setting: "修复旧地图。".into(),
        scene: "港边阁楼".into(),
        marks: "私有备注".into(),
        ..CharacterCardDto::default()
    };
    let mut members = members();
    members[0].nickname = "晚晚".into();
    members[1].role_summary = "很长".repeat(32);
    (
        card,
        GroupDetailsDto {
            group: GroupSummaryDto {
                group_id: "group_test".into(),
                name: "旧港口".into(),
                announcement: "周五见".into(),
                created_at_ms: 0,
                updated_at_ms: 1,
                member_count: 10,
                user_group_nickname: String::new(),
            },
            members,
            effective_user_name: "我".into(),
        },
        GroupSpeakerPlanDto {
            card_id: "card_0".into(),
            after_card_id: None,
            wave: GroupReplyWave::First,
            not_before_ms: 0,
            brief: false,
            intent: "接梗".into(),
        },
    )
}

#[test]
fn nickname_scope_and_group_mention_spans_use_exact_labels() {
    assert_eq!(storage::preferred_user_name("", ""), "你");
    assert_eq!(storage::preferred_user_name("", "林间"), "林间");
    assert_eq!(storage::preferred_user_name("白茶", "林间"), "白茶");
    let (_, mut group, _) = prompt_fixture();
    group.effective_user_name = "白茶".into();
    group.members[1].nickname = "小鱼".into();
    group.members[2].nickname = "小鱼干".into();
    group.members[3].nickname = "同名".into();
    group.members[4].nickname = "同名".into();
    let raw = "🤣@小鱼干，＠小鱼 @白茶 @你 @同名 @小鱼干多 @晚晚 a@小鱼";
    let tags = social::mentions(raw, "card_0", &group);
    let expected = ["@小鱼干", "＠小鱼", "@白茶", "@你"];
    assert_eq!(tags.iter().map(|tag| tag.label.as_str()).collect::<Vec<_>>(), expected);
    assert_eq!(social::mentioned_cards(&tags), ["card_2", "card_1"]);
    assert_eq!(tags[0].start, 2);
    assert!(tags[2].is_user && tags[3].is_user);
    let utf16 = raw.encode_utf16().collect::<Vec<_>>();
    for tag in tags {
        assert_eq!(String::from_utf16(&utf16[tag.start as usize..tag.end as usize]).unwrap(), tag.label);
    }
}

#[test]
fn history_dates_are_absolute_at_each_boundary_and_on_a_new_page() {
    let mut rows = [
        message("1", None, "我", "昨天"),
        message("2", Some("peer"), "小林", "过会儿说"),
        message("3", None, "我", "今天见"),
    ];
    rows[2].local_date = "2026-12-09".into();
    rows[2].sent_at_ms += 86_400_000;
    let full = formatter::history("card_0", &rows);
    let text = &full[0].content;
    assert_eq!(text.matches("2026-12-08").count(), 1);
    assert_eq!(text.matches("2026-12-09").count(), 1);
    assert!(text.contains("| 小林]: 过会儿说"));
    assert!(text.starts_with(&formatter::history("card_0", &rows[..2])[0].content));
    assert!(formatter::history("card_0", &rows[1..])
        .iter()
        .any(|t| t.content.contains("2026-12-08")));
}

#[test]
fn group_events_enter_context_without_authorizing_search_or_occupying_quotes() {
    let (card, group, speaker) = prompt_fixture();
    let user = message("user", None, "你", "周五见啦");
    let peer = message("peer", Some("card_1"), "群友1", "你带伞啊");
    let mut event = message("event", None, "你", "你将群名改成了今天热搜 https://www.example.org/");
    event.is_system_event = true;
    let rows = [user.clone(), peer, event.clone()];
    let prompt = formatter::format(&card, &group, &rows, formatter::Current {
        speaker: &speaker, search_user_id: Some("event"), local_offset_minutes: event.local_offset_minutes, is_system_event: true, quoted: None, after: &[], live: None,
        now: event.sent_at_ms, condition: CharacterCondition::default(),
        sticker_allowed: false, sticker_labels: &[], sticker_requested: false, image: None, recall_allowed: false, photos: vec![], bubbles: 1,
        memory: Default::default(), recent_threads: &[],
        addressed_card_ids: &[], merged_user_message_ids: &[], away_members: &[],
        interrupted_mid_wave: false, self_followup: false,
    });
    assert!(prompt.turns.last().unwrap().content.contains("[群动态 | 2026-12-08 "));
    assert_eq!(prompt.quote_ids, ["peer", "user"]);
    let pieces = group_directive_draft("[[QREF:1]]\n@群友1 多谢提醒")
        .pieces(false, false, &prompt.quote_ids, false);
    assert_eq!(pieces[0].reply_to.as_deref(), Some("peer"));
    assert!(!pieces[0].content.contains("QREF"));
    assert!(prompt.search_turns.is_empty());
    let turns = formatter::user_search_turns(&rows, "user", &group);
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].content, "周五见啦");
}

#[tokio::test]
async fn foreground_events_schedule_one_small_awake_wave() {
    let members = members();
    for (event, max) in [(social::Event::Invite, 3), (social::Event::Settings, 2), (social::Event::Pat, 1)] {
        let mut trigger = message("event", None, "你", "群资料变了");
        trigger.is_system_event = true;
        trigger.mentioned_card_ids = vec!["card_1".into()];
        let selection = director::Preselection::new(director::TurnContext {
            turn_id: "event-turn", user: &trigger, quote: None, history: &[], relations: &[],
            now: trigger.sent_at_ms, minute: 14*60, density: 0, event: Some(event),
            sticker_requested: false,
        }, members.iter().enumerate().map(|(index, member)| director::Eligible {
            member, condition: CharacterCondition::default(), configured: index != 2,
            social_weight: 0, awake: index != 0, can_image: false,
        }));
        let plan = selection.schedule(Duration::from_millis(10), async |_, _| panic!("local event needs no director call")).await;
        assert!((1..=max).contains(&plan.speakers.len()));
        assert!(plan.speakers.iter().all(|speaker| speaker.brief && speaker.card_id != "card_0" && speaker.card_id != "card_2"));
        assert!(plan.reactions.is_empty() && plan.late_lurker.is_none());
        if event == social::Event::Pat {
            assert_eq!(plan.speakers[0].card_id, "card_1");
        }
    }
}

#[test]
fn v14_groups_gain_user_nickname_events_and_older_author_filtered_search() {
    let temp = Temp::new();
    let group = "group_test";
    {
        let store = Store::at(&temp.0).unwrap();
        store.write_with(|db| {
            seed(db)?;
            storage::insert(db, group, "old", message("late", Some("card_0"), "原昵称", "老街稀有纸地图"))?;
            storage::insert(db, group, "old", message("peer", Some("card_1"), "同群", "老街稀有纸地图"))?;
            crate::memory::remove_group_social_schema_for_test(db)?;
            db.pragma_update(None, "user_version", 14)?;
            Ok(())
        }).unwrap();
    }
    let store = Store::at(&temp.0).unwrap();
    let info = storage::set_user_nickname(&store, group, "  白茶  ").unwrap();
    assert_eq!(info.group.user_group_nickname, "白茶");
    assert_eq!(info.effective_user_name, "白茶");
    let event = execution::update_group(&store, group, "老街稀有纸地图".into(), "公告".into(), 540).unwrap().event.unwrap();
    assert!(event.is_system_event && event.content.starts_with("白茶修改群名"));
    let pat = execution::pat(&store, group, "card_0", 540).unwrap();
    assert!(pat.is_system_event);
    assert_eq!(pat.content, "白茶拍了拍“晚晚”");
    assert!(execution::pat(&store, group, "card_0", 540).is_err());
    assert!(execution::remove_members(&store, group, vec!["card_0".into()], 540).is_err());
    store.write_with(|db| {
        for i in 0..205 {
            storage::insert(db, group, "newer", message(&format!("m{i}"), Some("card_1"), "同群", "已经走啦"))?;
        }
        let page = storage::page(db, group, None, 200)?;
        let hits = storage::search_filtered(db, group, "稀有纸地图", Some("card_0"), 40)?;
        assert_eq!(hits.len(), 1);
        assert!(hits[0].position < page[0].position);
        assert_eq!(hits[0].sender_name, "原昵称");
        assert_eq!(hits[0].message_id, "late");
        assert!(!hits[0].is_system_event);
        assert_eq!(storage::search_filtered(db, group, "", Some("card_0"), 10)?.len(), 1);
        assert_eq!(storage::search(db, group, "稀有纸地图", 40)?.len(), 2);
        assert_eq!(storage::active(db, group)?.unwrap().user_id, pat.message_id);
        assert!(storage::unfinished_plan(db, group)?.is_none());
        Ok(())
    }).unwrap();
}

#[test]
fn group_style_and_participation_drift_then_persona_update_reanchors() {
    let root = Temp::new();
    let store = Store::at(&root.0).unwrap();
    let group = "group_test";
    let at = 1_800_000_000_000;
    let before = CharacterCardDto { id: "card_0".into(), name: "旧名字".into(), ..Default::default() };
    let after = CharacterCardDto { remark_name: "新备注".into(), description: "喜欢即兴接梗".into(), ..before.clone() };
    let old_hash = social::persona_hash(&before);
    assert_ne!(old_hash, social::persona_hash(&after));
    store.save_note("card_0", None, "我喜欢骑车", 5, true, "2026-12-08", at).unwrap();
    store.write_with(|db| {
        seed(db)?;
        social::refresh_persona(db, &before, None, at)?;
        storage::insert(db, group, "old", message("historical", Some("card_0"), "旧名字", "我到了"))?;
        db.execute_batch("INSERT INTO character_daily_plans(card_id,local_date,slots_json,generated_at_ms)
           VALUES('card_0','2026-12-08','[]',10);
           INSERT INTO character_live_states(card_id) VALUES('card_0');
           INSERT INTO sticker_history_labels(sha256,emotion,vibe,description,tags)
           VALUES('style','开心','二次元','我笑了','[]');
           UPDATE chat_group_members SET turns_seen=5 WHERE card_id='card_0';")?;
        let neutral = social::activity_weights(db, group, at)?;
        assert_eq!(neutral["card_0"], 0);
        assert!(neutral["card_1"] > neutral["card_0"], "unseen newcomers get a small boost");
        for pass in 0..12 {
            social::record_participation(db, group, "card_0", at + pass, 0.70)?;
            social::record_style(db, group, "card_0", "style", at + pass)?;
        }
        let active = social::activity_weights(db, group, at + 13)?;
        let weight = social::style_weights(db, group, "card_0", at + 13)?["二次元"];
        assert!((0.1..0.65).contains(&weight));
        assert!(active["card_0"] > 0);
        let future = at + 30*24*60*60_000;
        assert!(social::activity_weights(db, group, future)?["card_0"] < active["card_0"]);
        assert!(social::style_weights(db, group, "card_0", future)?["二次元"] < 0.02);

        social::refresh_persona(db, &after, Some(&old_hash), at + 14)?;
        let details = storage::details(db, group)?;
        assert_eq!(details.members[0].nickname, "新备注");
        assert_eq!(details.members[0].role_summary, "喜欢即兴接梗");
        assert!(social::style_weights(db, group, "card_0", at + 14)?["二次元"] < weight / 2.0);
        let stored: (String, f64) = db.query_row("SELECT persona_hash,participation_ema FROM chat_group_members WHERE group_id=?1 AND card_id='card_0'", [group], |row| Ok((row.get(0)?, row.get(1)?)))?;
        assert_eq!(stored.0, social::persona_hash(&after));
        assert!((0.5..0.58).contains(&stored.1));
        assert_eq!(db.query_row("SELECT count(*) FROM character_daily_plans", [], |row| row.get::<_, u32>(0))?, 0);
        assert_eq!(db.query_row("SELECT count(*) FROM character_live_states", [], |row| row.get::<_, u32>(0))?, 0);
        assert_eq!(db.query_row("SELECT count(*) FROM memories WHERE card_id='card_0'", [], |row| row.get::<_, u32>(0))?, 1);
        assert_eq!(storage::message(db, group, "historical")?.unwrap().sender_name, "旧名字");
        Ok(())
    }).unwrap();
}

#[test]
fn planned_reactions_target_peer_media_and_commit_at_most_once() {
    let root = Temp::new();
    let store = Store::at(&root.0).unwrap();
    let group = "group_test";
    store.write_with(|db| {
        seed(db)?;
        let mut peer = message("photo", Some("card_1"), "同群", "");
        peer.photo_count = 1;
        storage::insert(db, group, "earlier", peer)?;
        Ok(())
    }).unwrap();
    let user = execution::append(&store, group, GroupUserMessageInput {
        message_id: "new".into(), sender_name: "我".into(), content: "真好看".into(),
        mentioned_card_ids: vec![], is_mention_all: false, sticker: None,
        photo_count: 0, reply_to_message_id: None, local_offset_minutes: 540,
    }).unwrap();
    store.write_with(|db| {
        let turn = storage::active(db, group)?.unwrap();
        let reaction = GroupReactionDto { card_id: "card_0".into(), emoji: "👀".into(), message_id: Some("photo".into()) };
        let plan = storage::set_plan(db, group, GroupTurnPlanDto {
            turn_id: turn.id.clone(), user_message_id: user.message_id.clone(), mode: GroupTurnMode::ReactOnly,
            hot: false,
            speakers: vec![], reactions: vec![reaction.clone()], late_lurker: None,
            ai_sticker_budget: 1, merged_user_message_ids: None, image_attempts: None,
            image_speakers: None, addressed_card_ids: None,
            interrupted_mid_wave: false, self_followup: false,
        })?;
        assert_eq!(plan.reactions.as_slice(), std::slice::from_ref(&reaction));
        assert!(storage::message(db, group, "photo")?.unwrap().reactions.is_empty());
        assert!(storage::apply_reaction(db, group, "old", reaction.clone())?.is_none());
        let row = storage::apply_reaction(db, group, &turn.id, reaction.clone())?.unwrap();
        assert_eq!(row.reactions[0].emoji, "👀");
        assert_eq!(row.reactions[0].card_id, "card_0");
        assert!(storage::unfinished_plan(db, group)?.unwrap().reactions.is_empty());
        assert!(storage::apply_reaction(db, group, &turn.id, reaction)?.is_none());
        Ok(())
    }).unwrap();
}

#[test]
fn group_history_remaps_roles_and_preserves_the_static_wire_prefix() {
    let _identity = crate::api::provider_config::STATE_TEST_LOCK.lock().unwrap();
    let (card, mut group, mut speaker) = prompt_fixture();
    group.effective_user_name = "远舟".into();
    let mut sticker = message("sticker", Some("card_2"), "群友2", "");
    sticker.sticker_id = Some("img".into());
    sticker.sticker_desc = Some("偷笑的小猫".into());
    let own = message(
        "own",
        Some("card_0"),
        "晚晚",
        "<think>隐私推理</think>我到港边了。\n[[STICKER:海鸥]]\n[[REMEMBER:隐私记忆]]",
    );
    let user = message("latest", None, "我", "那我也去");
    let rows = [
        message("old", None, "我", "明天见"),
        message(
            "other",
            Some("card_1"),
            "群友1",
            "<thinking>朋友秘密</thinking>好",
        ),
        own,
        sticker,
        user.clone(),
    ];
    let make = |group: &GroupDetailsDto, speaker: &GroupSpeakerPlanDto, now, sticker_allowed, memory| {
        formatter::format(
            &card,
            group,
            &rows,
            formatter::Current {
                speaker,
                search_user_id: Some(&user.message_id),
                local_offset_minutes: user.local_offset_minutes,
                is_system_event: false,
                quoted: None, after: &[],
                now,
                live: None,
                condition: if sticker_allowed { drowsy() } else { CharacterCondition::default() },
                sticker_allowed,
                sticker_labels: &["惊讶".into(), "偷笑".into()],
                sticker_requested: sticker_allowed,
                image: Some(if sticker_allowed { formatter::ImagePermission::Requested } else { formatter::ImagePermission::Blocked }),
                recall_allowed: false,
                photos: vec![],
                bubbles: 2,
                memory,
                recent_threads: &[],
                addressed_card_ids: &[],
                merged_user_message_ids: &[],
                away_members: &[],
                interrupted_mid_wave: false,
                self_followup: false,
            },
        )
    };
    let first = make(&group, &speaker, user.sent_at_ms, true, Default::default());
    group.members.reverse();
    group.group.updated_at_ms += 1_000;
    group.members[0].last_spoke_at_ms = Some(9_000);
    speaker.intent = "不同的瞬态意图".into();
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    store.ensure_role("card_0").unwrap();
    let memory = store.write_with(|db| {
        seed(db)?;
        db.execute_batch("INSERT INTO group_lore VALUES('group_test','l1','周五的旧地图成为接头暗号',3);
           INSERT INTO group_member_relations VALUES('group_test','card_0','card_1','接梗快，会给台阶',3);
           INSERT INTO group_member_relations VALUES('group_test','card_1','card_0','别人的视角',3);
           INSERT INTO group_member_relations VALUES('group_test','card_0','ex_member','已离群的印象',3);")?;
        db.execute("INSERT INTO memories(card_id,note_id,kind,origin,topic,content,normalized,terms,importance,
               strength_on,evidence_on,created_at_ms,updated_at_ms,source_at_ms,source_scope)
           VALUES('card_0','m1',0,0,'赤狐星云','用户喜欢看赤狐星云。','用户喜欢看赤狐星云',
               ?1,4,'2026-12-08','2026-12-08',1,1,1,'group:group_test')",
            [crate::memory::terms::index(&["用户喜欢看赤狐星云。", "赤狐星云"])])?;
        let query = crate::memory::RecallQuery::new(false, [("赤狐星云", None)]);
        storage::social_context(db, "group_test", "card_0", "2026-12-08", &query)
    }).unwrap();
    let next = make(&group, &speaker, user.sent_at_ms + 71_000, false, memory);
    assert_eq!(first.system.as_bytes(), next.system.as_bytes());
    assert!(first.system.contains("<image_gen>"));
    assert!(first.tail.contains("\"image_requested\":true"));
    assert!(next.tail.contains("\"image_allowed\":false"));
    assert!(first.tail.contains("\"sticker_labels\":[\"惊讶\",\"偷笑\"]"));
    assert!(!first.system.contains("惊讶") && !next.tail.contains("sticker_labels"));
    assert!(first.tail.contains("\"sticker_requested\":true"));
    assert!(!first.system.contains("sticker_requested\":true") && !next.tail.contains("sticker_requested"));
    assert_ne!(first.tail, next.tail);
    assert!(next.tail.contains("周五的旧地图成为接头暗号"));
    assert!(next.tail.contains("接梗快，会给台阶"));
    assert!(next.tail.contains("用户喜欢看赤狐星云"));
    assert!(next.tail.contains("远舟") && !next.system.contains("远舟"));
    assert!(!next.tail.contains("别人的视角") && !next.tail.contains("已离群的印象"));
    assert_eq!(first.turns, next.turns);
    assert_eq!(
        first
            .turns
            .iter()
            .map(|turn| turn.role.as_str())
            .collect::<Vec<_>>(),
        ["user", "assistant", "user"]
    );
    assert!(first.turns[0].content.contains("| 我]: 明天见"));
    assert!(first.turns[0].content.contains("| 群友1]: 好"));
    assert_eq!(first.turns[1].content, "我到港边了。");
    assert!(first.turns[2]
        .content
        .contains("| 群友2]: [表情包: 偷笑的小猫]"));
    assert!(first
        .turns
        .iter()
        .all(|turn| turn.images.is_empty() && !turn.content.contains("隐私")));
    assert!(first.system.find("修复旧地图").unwrap() < first.system.find("周五见").unwrap());
    assert!(!first.system.contains("私有备注") && !first.system.contains("2026-12-08"));
    assert!(!first.system.contains(&"很长".repeat(22)));
    assert!(first.system.contains("[[WEB_SEARCH:"));
    assert!(first.system.contains("每个实际换行单独发一条气泡"));
    let grounded = crate::api::chat_completion::update_runtime_context(Some(&next.tail), |context| {
        context.insert("search_results".into(), "公开索引证据".into());
    });
    for protocol in [ApiProtocol::OpenAiCompatible, ApiProtocol::Anthropic, ApiProtocol::Gemini] {
        assert_eq!(
            group_wire_prefix(protocol, &first.system, &first.turns, &first.tail),
            group_wire_prefix(protocol, &next.system, &next.turns, &next.tail),
        );
        assert_eq!(
            group_wire_prefix(protocol, &next.system, &next.turns, &next.tail),
            group_wire_prefix(protocol, &next.system, &next.turns, &grounded),
        );
    }
    assert!(grounded.contains("公开索引证据") && grounded.contains("周五的旧地图"));
    let next_trigger = formatter::format(
        &card,
        &group,
        &rows[..3],
        formatter::Current {
            speaker: &speaker,
            search_user_id: None,
            local_offset_minutes: user.local_offset_minutes,
            is_system_event: false,
            quoted: None, after: &[],
            now: user.sent_at_ms,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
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
        },
    );
    assert_eq!(next_trigger.turns.last().unwrap().role, "user");
    assert_eq!(next_trigger.turns[1].role, "assistant");
    assert!(!next_trigger.system.contains("<image_gen>"));
}

#[test]
fn retained_group_window_preserves_wire_prefix_and_does_not_change_pagination() {
    let _identity = crate::api::provider_config::STATE_TEST_LOCK.lock().unwrap();
    let (card, group, speaker) = prompt_fixture();
    let temp = Temp::new();
    let store = Store::at(&temp.0).unwrap();
    let id = "group_test";
    store.write_with(|db| {
        seed(db)?;
        for position in 1..=80 {
            let row = message(
                &format!("line_{position}"),
                (position % 2 == 0).then_some("card_0"),
                "晚晚",
                &format!("路线话题 {position}"),
            );
            storage::insert(db, id, "window", row)?;
        }
        db.execute(
            "UPDATE chat_groups SET retained_position=21,recent_threads=?2 WHERE group_id=?1",
            rusqlite::params![id, r#"[{"text":"旧渡口说好等晚晚认路。","message_ids":["line_1"]}]"#],
        )?;
        Ok(())
    }).unwrap();
    let prompt = |latest| store.read_with(|db| {
        let tx = db.unchecked_transaction()?;
        let window = storage::prompt_window(&tx, id)?;
        assert_eq!(window.messages[0].position, 21);
        assert!(window.messages.len() > 48);
        let oldest = storage::page(&tx, id, Some(21), 200)?;
        assert_eq!((oldest[0].position, oldest.len()), (1, 20));
        Ok(formatter::format(&card, &group, &window.messages, formatter::Current {
            speaker: &speaker,
            search_user_id: Some(latest),
            local_offset_minutes: 540,
            is_system_event: false,
            quoted: None, after: &[],
            now: 1_796_663_400_000,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
            sticker_labels: &[],
            sticker_requested: false,
            image: None,
            recall_allowed: false,
            photos: vec![],
            bubbles: 1,
            memory: Default::default(),
            recent_threads: &window.recent_threads,
            addressed_card_ids: &[],
            merged_user_message_ids: &[],
            away_members: &[],
            interrupted_mid_wave: false,
            self_followup: false,
        }))
    }).unwrap();

    let first = prompt("line_79");
    store.write_with(|db| {
        storage::insert(db, id, "window", message("line_81", None, "我", "那晚上见吧。"))?;
        Ok(())
    }).unwrap();
    let next = prompt("line_81");
    assert_eq!(first.turns.len(), next.turns.len());
    assert_eq!(first.turns[0].role, "user");
    assert!(first.turns[0].content.ends_with("路线话题 21"));
    assert_eq!(next.search_turns.last().unwrap().content, "那晚上见吧。");
    assert!(next.tail.contains(r#""recent_threads":["旧渡口说好等晚晚认路。"]"#));
    assert!(!next.system.contains("旧渡口"));
    for protocol in [ApiProtocol::OpenAiCompatible, ApiProtocol::Anthropic, ApiProtocol::Gemini] {
        assert_eq!(
            group_wire_prefix(protocol, &first.system, &first.turns, &first.tail),
            group_wire_prefix(protocol, &next.system, &next.turns, &next.tail),
            "{protocol:?}"
        );
    }
    store.write_with(|db| {
        storage::clear(db, id, false)?;
        let window = storage::prompt_window(db, id)?;
        assert!(window.messages.is_empty() && window.recent_threads.is_empty());
        assert_eq!(db.query_row(
            "SELECT retained_position FROM chat_groups WHERE group_id=?1", [id], |row| row.get::<_, i64>(0),
        )?, 0);
        Ok(())
    }).unwrap();
}

#[test]
fn oversized_group_window_uses_a_shared_human_start_and_scopes_prompt_evidence() {
    let (mut card, group, speaker) = prompt_fixture();
    let long = "连续话题".repeat(400);
    let rows: Vec<_> = (1..=14).map(|index| {
        let sender = (index % 3 != 0).then_some(if index % 2 == 0 { "card_0" } else { "card_1" });
        message(&format!("row_{index}"), sender, "成员", &format!("消息 {index} {long}"))
    }).collect();
    for card_id in ["card_0", "card_1"] {
        card.id = card_id.to_owned();
        let prompt = formatter::format(&card, &group, &rows, formatter::Current {
            speaker: &speaker,
            search_user_id: Some("row_12"),
            local_offset_minutes: 540,
            is_system_event: false,
            quoted: Some(&rows[5]), after: &[],
            now: 1_796_663_400_000,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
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
        });
        assert_eq!(prompt.turns[0].role, "user");
        assert!(prompt.turns[0].content.contains("消息 9 "));
        assert!(prompt.turns.iter().all(|turn| !turn.content.contains("消息 8 ")));
        assert_eq!(
            prompt.quote_ids, ["row_14", "row_13", "row_12", "row_11", "row_10", "row_6"],
        );
        assert_eq!(prompt.search_turns.len(), 2);
        assert!(prompt.search_turns[0].content.starts_with("消息 9 "));
        assert!(prompt.search_turns[1].content.starts_with("消息 12 "));
        assert!(prompt.turns.iter().map(|turn| turn.content.len()).sum::<usize>() <= 36_000);
    }
}

#[test]
fn group_history_preserves_a_cold_start_wave_for_each_speaker() {
    let rows = [
        message("first", Some("card_0"), "晚晚", "我先把群里灯打开。"),
        message("peer", Some("card_1"), "群友1", "我给你把灯调暗。"),
        message("user", None, "我", "晚上好"),
    ];
    for card in ["card_0", "card_1"] {
        let wave = formatter::history(card, &rows[..2]);
        let later = formatter::history(card, &rows);
        assert_eq!(wave[0].role, "user");
        assert!(wave[0].content.starts_with("群聊正在进行。"));
        let wire = wave.into_iter().map(|turn| turn.content).collect::<Vec<_>>().join("\n");
        assert!(wire.contains("我先把群里灯打开。") && wire.contains("我给你把灯调暗。"));
        assert_eq!(later[..2], formatter::history(card, &rows[..2])[..2]);
    }
}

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
    assert!(query.allow_fallback);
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

pub(super) struct Temp(pub(super) PathBuf);

impl Temp {
    pub(super) fn new() -> Self {
        let root = std::env::temp_dir().join(unique_id("luna_group_test"));
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn seed(db: &rusqlite::Connection) -> crate::memory::DbResult<()> {
    db.execute_batch(
        "INSERT INTO chat_groups(group_id,name,announcement,created_at_ms,updated_at_ms)
             VALUES('group_test','测试','公告',1,1);
         INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms)
             VALUES('group_test','card_0','晚晚','旧地图',1),('group_test','card_1','群友1','拍照',1);",
    )?;
    Ok(())
}

#[test]
fn v12_upgrade_preserves_private_and_sticker_rows_and_can_reopen() {
    let root = Temp::new();
    let schema = |db: &rusqlite::Connection| -> crate::memory::DbResult<Vec<(String, String)>> {
        let mut stmt = db.prepare("SELECT name,sql FROM sqlite_master WHERE name IN
            ('conversations','stickers','stickers_order','ai_stickers_fts') ORDER BY name")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    };
    let before = {
        let store = Store::at(&root.0).unwrap();
        store.write_with(|db| {
            crate::memory::remove_group_memory_schema_for_test(db)?;
            db.execute_batch(
                "DROP TABLE group_active_turns; DROP TABLE group_messages; DROP TABLE group_messages_fts;
                 DROP VIEW group_messages_search_content;
                 DROP TABLE chat_group_members; DROP TABLE chat_groups;
                 PRAGMA user_version=12;
                 INSERT INTO role_memory(card_id,migrated) VALUES('keep',1);
                 INSERT INTO conversations(conversation_id,card_id) VALUES('private','keep');
                 INSERT INTO stickers(sticker_id,file_path,thumb_path,mime_type,is_animated,width,height,sha256,
                 sort_order,created_at_ms,library_scope,description,use_count)
                 VALUES('a','a.gif','a.png','image/gif',1,64,48,printf('%064d',1),0,1,'ai','偷笑',2);
                 INSERT INTO ai_stickers_fts VALUES('a','偷笑');
                 INSERT INTO role_sticker_pocket(card_id,sticker_id,affinity) VALUES('keep','a',0.9);"
            )?;
            schema(db)
        }).unwrap()
    };
    for _ in 0..2 {
        let store = Store::at(&root.0).unwrap();
        store
            .read_with(|db| {
                assert_eq!(
                    db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?,
                    SCHEMA_VERSION
                );
                assert_eq!(schema(db)?, before);
                assert_eq!(
                    db.query_row(
                        "SELECT card_id FROM conversations WHERE conversation_id='private'",
                        [],
                        |r| r.get::<_, String>(0)
                    )?,
                    "keep"
                );
                let stored: (String, u32) = db.query_row(
                    "SELECT description,use_count FROM stickers WHERE sticker_id='a'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                assert_eq!(stored, ("偷笑".into(), 2));
                assert_eq!(
                    db.query_row(
                        "SELECT count(*) FROM ai_stickers_fts WHERE ai_stickers_fts MATCH '偷笑'",
                        [],
                        |r| r.get::<_, u32>(0)
                    )?,
                    1
                );
                assert_eq!(
                    db.query_row(
                        "SELECT count(*) FROM role_sticker_pocket WHERE sticker_id='a'",
                        [],
                        |r| r.get::<_, u32>(0)
                    )?,
                    1
                );
                assert!(storage::list(db)?.is_empty());
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn v13_upgrade_preserves_group_history_and_defaults_existing_notes_to_dm() {
    let root = Temp::new();
    {
        let store = Store::at(&root.0).unwrap();
        store.save_note("card_0", None, "周末去观鸟", 4, true, "2026-12-08", 10).unwrap();
        store.write_with(|db| {
            seed(db)?;
            storage::insert(db, "group_test", "turn", message("kept", None, "我", "今天去观鸟"))?;
            crate::memory::remove_group_memory_schema_for_test(db)?;
            db.pragma_update(None, "user_version", 13)?;
            Ok(())
        }).unwrap();
    }
    for _ in 0..2 {
        let store = Store::at(&root.0).unwrap();
        store.read_with(|db| {
            assert_eq!(db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?, SCHEMA_VERSION);
            let memory = db.query_row("SELECT source_scope,is_private,group_summary,pinned FROM memories", [], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, bool>(3)?))
            })?;
            assert_eq!(memory, ("dm".into(), false, None, true));
            assert_eq!(db.query_row("SELECT observed_position FROM chat_groups", [], |r| r.get::<_, i64>(0))?, 0);
            assert_eq!(storage::details(db, "group_test")?.members.len(), 2);
            assert_eq!(storage::search(db, "group_test", "观鸟", 10)?[0].message_id, "kept");
            Ok(())
        }).unwrap();
        assert_eq!(store.vault("card_0", "晚晚", "2026-12-08").unwrap().entries[0].content, "周末去观鸟");
    }
}

#[test]
fn clearing_group_history_detaches_evidence_without_reviving_withdrawn_notes() {
    let root = Temp::new();
    let store = Store::at(&root.0).unwrap();
    store.ensure_role("card_0").unwrap();
    store.write_with(|db| {
        seed(db)?;
        storage::insert(db, "group_test", "turn", message("withdrawn", None, "我", "已撤回事实"))?;
        db.execute_batch("UPDATE group_messages SET recalled=1 WHERE message_id='withdrawn';
           INSERT INTO memories(card_id,note_id,kind,origin,topic,content,normalized,terms,importance,
               strength_on,evidence_on,created_at_ms,updated_at_ms,source_at_ms,source_scope)
           VALUES('card_0','group-note',0,0,'测试','已撤回事实','已撤回事实','',3,
               '2026-12-08','2026-12-08',1,1,1,'group:group_test'),
               ('card_0','private-note',0,0,'测试','私聊事实','私聊事实','',3,
               '2026-12-08','2026-12-08',1,1,1,'dm');
           INSERT INTO memory_evidence VALUES('card_0','group-note','group_test','withdrawn'),
               ('card_0','private-note','group_test','withdrawn');")?;
        storage::clear(db, "group_test", false)?;
        let flags = db.query_row("SELECT m.retired,count(e.message_id) FROM memories m
           LEFT JOIN memory_evidence e USING(card_id,note_id) WHERE m.note_id='group-note'", [], |r| {
            Ok((r.get::<_, u8>(0)?, r.get::<_, u8>(1)?))
        })?;
        assert_eq!(flags, (2, 0));
        assert_eq!(db.query_row("SELECT count(*) FROM memory_evidence WHERE note_id='private-note'", [], |r| r.get::<_, u32>(0))?, 1);
        Ok(())
    }).unwrap();
}

#[test]
fn deleting_character_keeps_historical_name_fts_and_group_media_scoped() {
    let root = Temp::new();
    let core = root.0.join("luna_core");
    let store = Store::at(&core).unwrap();
    let library = root.0.join("luna_stickers");
    let private = root.0.join("luna_chat_media");
    fs::create_dir_all(&library).unwrap();
    fs::create_dir_all(&private).unwrap();
    let gif = library.join("sample.gif");
    let frame = library.join("sample.png");
    fs::write(&gif, b"GIF89a").unwrap();
    fs::write(&frame, [137, 80, 78, 71, 13, 10, 26, 10]).unwrap();
    let private_image = private.join("picture.jpg");
    fs::write(&private_image, b"private image").unwrap();
    let archived = crate::stickers::archive_group(
        StickerMediaDto {
            sticker_id: Some("library-item".into()),
            file_path: gif.to_string_lossy().into(),
            thumb_path: frame.to_string_lossy().into(),
            mime_type: "image/gif".into(),
            is_animated: true,
            width: 24,
            height: 32,
            sha256: "c".repeat(64),
            description: Some("偷笑的小猫".into()),
        },
        &core,
        "group_test",
        true,
    )
    .unwrap();
    let archived_path = PathBuf::from(&archived.file_path);
    store
        .write_with(|db| {
            seed(db)?;
            db.execute_batch("INSERT INTO group_lore VALUES('group_test','lore','共同去过海边',4);
                INSERT INTO group_member_relations VALUES('group_test','card_1','card_0','很擅长接话',4);
                UPDATE chat_groups SET observed_position=2 WHERE group_id='group_test';")?;
            let mut historical = message("posted", Some("card_0"), "晚晚", "青柠可乐");
            historical.sticker_id = archived.sticker_id.clone();
            historical.sticker_desc = archived.description.clone();
            historical.sticker = Some(archived);
            storage::insert(db, "group_test", "turn", historical)?;
        let recalled = message("recalled", Some("card_1"), "群友1", "撤回私密信息");
            storage::insert(db, "group_test", "turn", recalled)?;
        db.execute("UPDATE group_messages SET recalled=1 WHERE message_id='recalled'", [])?;
        db.execute("INSERT INTO group_messages_fts(group_messages_fts,rank) VALUES('integrity-check',1)", [])?;
            Ok(())
        })
        .unwrap();
    store.delete_role("card_0").unwrap();
    store
        .read_with(|db| {
            assert_eq!(storage::details(db, "group_test")?.members.len(), 1);
            let history = storage::search(db, "group_test", "青柠可乐", 20)?;
            assert_eq!(history[0].sender_card_id.as_deref(), Some("card_0"));
            assert_eq!(history[0].sender_name, "晚晚");
            assert!(storage::search(db, "group_test", "撤回私密信息", 20)?.is_empty());
            assert_eq!(storage::page(db, "group_test", Some(2), 20)?.len(), 1);
            assert_eq!(db.query_row("SELECT count(*) FROM group_member_relations", [], |r| r.get::<_, u32>(0))?, 0);
            Ok(())
        })
        .unwrap();
    assert!(archived_path.is_file());
    execution::clear(&store, "group_test", false).unwrap();
    store.read_with(|db| {
        let state = db.query_row("SELECT observed_position,observation_epoch FROM chat_groups WHERE group_id='group_test'", [], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        })?;
        assert_eq!(state, (0, 1));
        Ok(())
    }).unwrap();
    assert!(!archived_path.exists());
    assert!(gif.is_file() && private_image.is_file());
    assert!(store
        .read_with(|db| storage::search(db, "group_test", "青柠可乐", 20))
        .unwrap()
        .is_empty());
    execution::clear(&store, "group_test", true).unwrap();
    assert!(store.read_with(storage::list).unwrap().is_empty());
    store.read_with(|db| {
        assert_eq!(db.query_row("SELECT count(*) FROM group_lore", [], |r| r.get::<_, u32>(0))?, 0);
        Ok(())
    }).unwrap();
}

#[test]
fn replay_does_not_revive_an_old_turn_and_sticker_cooldown_is_group_scoped() {
    let root = Temp::new();
    let store = Store::at(&root.0).unwrap();
    let input = |id: &str| GroupUserMessageInput {
        message_id: id.into(),
        sender_name: "我".into(),
        content: "这样发".into(),
        mentioned_card_ids: vec!["card_0".into(), "unknown".into(), "card_0".into()],
        is_mention_all: false,
        sticker: None,
        photo_count: 0,
        reply_to_message_id: None,
        local_offset_minutes: 480,
    };
    store
        .write_with(|db| {
            seed(db)?;
            let at = now_ms();
            let (first, new) =
                storage::begin(db, "group_test", input("first"), |_| unreachable!(), at)?;
            assert!(new);
            let (repeat, new) =
                storage::begin(db, "group_test", input("first"), |_| unreachable!(), at)?;
            assert_eq!(first.id, repeat.id);
            assert!(!new);
            assert_eq!(
                storage::message(db, "group_test", "first")?
                    .unwrap()
                    .mentioned_card_ids,
                ["card_0"]
            );
            let (next, _) =
                storage::begin(db, "group_test", input("next"), |_| unreachable!(), at)?;
            assert_ne!(first.id, next.id);
            assert!(
                storage::begin(db, "group_test", input("first"), |_| unreachable!(), at).is_err()
            );
            for (group, id, turn, elapsed) in [
                ("group_test", "fresh", next.id.as_str(), 1_000),
                ("group_test", "older", first.id.as_str(), 60_000),
                ("other_group", "others", next.id.as_str(), 1_000),
            ] {
                let mut row = message(id, Some("card_0"), "晚晚", "");
                row.sticker_id = Some(id.into());
                row.sent_at_ms = at - elapsed;
                storage::insert(db, group, turn, row)?;
            }
            let (used, excluded) = storage::sticker_context(db, "group_test", &next.id, false)?;
            assert_eq!((used, excluded), (1, vec!["fresh".into(), "older".into()]));
            Ok(())
        })
        .unwrap();
}

#[tokio::test]
async fn user_bubble_commits_before_scheduling_and_reuses_the_same_turn() {
    let root = Temp::new();
    let store = Store::at(&root.0).unwrap();
    store.write_with(|db| seed(db)).unwrap();
    let input = GroupUserMessageInput {
        message_id: "gmsg_immediate".into(),
        sender_name: "我".into(),
        content: "@所有人 晚安".into(),
        mentioned_card_ids: vec!["card_0".into()],
        is_mention_all: true,
        sticker: None,
        photo_count: 1,
        reply_to_message_id: None,
        local_offset_minutes: 540,
    };
    let row = execution::append(&store, "group_test", input.clone()).unwrap();
    let active = store
        .read_with(|db| storage::active(db, "group_test"))
        .unwrap()
        .unwrap();
    assert_eq!(row.message_id, active.user_id);
    assert_eq!(row.mentioned_card_ids, ["card_0"]);
    assert!(row.is_mention_all);
    assert_eq!(row.photo_count, 1);
    assert!(active.plan.is_none());
    assert_eq!(
        row,
        execution::append(&store, "group_test", input.clone()).unwrap()
    );
    let plan = execution::plan(store.clone(), "group_test".into(), input)
        .await
        .unwrap();
    assert_eq!(plan.turn_id, active.id);
    let messages = store
        .read_with(|db| storage::page(db, "group_test", None, 10))
        .unwrap();
    assert_eq!(messages.len(), 1);
}

#[test]
fn sticker_cooldown_uses_five_previous_turns_and_allows_one_exact_encore() {
    let root = Temp::new();
    let store = Store::at(&root.0).unwrap();
    store
        .write_with(|db| {
            seed(db)?;
            for i in 0..7 {
                let turn = format!("turn_{i}");
                let mut user = message(&format!("ask_{i}"), None, "我", "继续");
                user.sticker_id = Some(format!("user_{i}"));
                storage::insert(db, "group_test", &turn, user)?;
                let mut ai = message(&format!("reply_{i}"), Some("card_0"), "晚晚", "");
                ai.sticker_id = Some(format!("image_{i}"));
                storage::insert(db, "group_test", &turn, ai)?;
            }
            let mut second = message("second", Some("card_1"), "群友1", "");
            second.sticker_id = Some("last".into());
            storage::insert(db, "group_test", "turn_6", second)?;

            let (used, cooling) = storage::sticker_context(db, "group_test", "turn_6", false)?;
            assert_eq!(used, 2);
            assert!(!cooling.contains(&"image_0".into()));
            assert!(cooling.contains(&"image_1".into()));
            assert!(cooling.contains(&"user_6".into()));
            assert!(cooling.contains(&"last".into()));
            let (used, encore) = storage::sticker_context(db, "group_test", "turn_6", true)?;
            assert_eq!(used, 2);
            assert_eq!(cooling.len(), encore.len() + 1);
            assert!(!encore.contains(&"last".into()));
            assert!(encore.contains(&"image_6".into()));
            Ok(())
        })
        .unwrap();
}

#[test]
fn merged_burst_keeps_earlier_rounds_in_sticker_cooldown() {
    let root = Temp::new();
    let store = Store::at(&root.0).unwrap();
    store
        .write_with(|db| {
            let group = "group_test";
            seed(db)?;
            for i in 0..6 {
                let turn = format!("turn_{i}");
                let user = message(&format!("ask_{i}"), None, "我", "之前消息");
                storage::insert(db, group, &turn, user)?;
                let mut ai = message(&format!("reply_{i}"), Some("card_0"), "晚晚", "");
                ai.sticker_id = Some(format!("image_{i}"));
                storage::insert(db, group, &turn, ai)?;
            }
            let mut earlier = Vec::new();
            for i in 0..6 {
                let id = format!("burst_{i}");
                let row = message(&id, None, "我", "连发青梅");
                storage::insert(db, group, &format!("pending_{i}"), row)?;
                earlier.push(id);
            }
            let input = GroupUserMessageInput {
                message_id: "anchor".into(),
                sender_name: "我".into(),
                content: "最后一条".into(),
                mentioned_card_ids: vec![],
                is_mention_all: false,
                sticker: None,
                photo_count: 0,
                reply_to_message_id: None,
                local_offset_minutes: 540,
            };
            let (turn, _) = storage::begin(db, group, input.clone(), |_| unreachable!(), now_ms())?;
            let mut candidates = earlier.clone();
            candidates.push("ask_4".into());
            let plan = storage::set_plan(
                db,
                group,
                GroupTurnPlanDto {
                    turn_id: turn.id.clone(),
                    user_message_id: turn.user_id,
                    mode: GroupTurnMode::Silent,
                    hot: false,
                    speakers: Vec::new(),
                    reactions: Vec::new(),
                    late_lurker: None,
                    ai_sticker_budget: 1,
                    merged_user_message_ids: Some(candidates),
                    image_attempts: None,
                    image_speakers: None,
                    addressed_card_ids: None,
                    interrupted_mid_wave: false,
                    self_followup: false,
                },
            )?;
            assert_eq!(plan.merged_user_message_ids, Some(earlier));
            assert_eq!(
                db.query_row(
                    "SELECT count(*) FROM group_messages WHERE group_id=?1 AND turn_id=?2",
                    rusqlite::params![group, turn.id],
                    |row| row.get::<_, usize>(0)
                )?,
                7
            );
            assert_eq!(
                storage::sticker_context(db, group, &turn.id, false)?,
                (0, (1..=5).map(|i| format!("image_{i}")).collect())
            );
            assert_eq!(storage::search(db, group, "青梅", 10)?.len(), 6);
            let stale = GroupUserMessageInput {
                message_id: "burst_0".into(),
                ..input
            };
            assert!(storage::begin(db, group, stale, |_| unreachable!(), now_ms()).is_err());
            Ok(())
        })
        .unwrap();
}

#[tokio::test]
async fn last_ai_speaker_protection_and_addressed_to_bypass_cooldown_and_feed_bystanders() {
    let (card, group, _) = prompt_fixture();
    let members = members();
    let now = 1_796_698_800_000;
    // Card_9 just spoke 10 seconds ago so it incurs a cooldown penalty and loses on social_weight
    // against 6 other members, yet last_ai_speaker protection keeps it in CANDIDATES=6.
    let mut recent_ai = message("ai_recent", Some("card_9"), "群友9", "我刚才把东西放桌上了");
    recent_ai.sent_at_ms = now - 10_000;
    let user = message("user_q", None, "我", "为什么放那里呀？");
    let history = [recent_ai];
    let selection = director::Preselection::new(
        director::TurnContext {
            turn_id: "last-speaker-turn",
            user: &user,
            quote: None,
            history: &history,
            relations: &[],
            now,
            minute: 90, // deep night (restrained)
            density: 15, // dense chat (restrained + cooldown penalty)
            event: None,
            sticker_requested: false,
        },
        members.iter().enumerate().map(|(index, member)| director::Eligible {
            member,
            condition: CharacterCondition {
                availability: if index == 8 { Availability::Busy } else { Availability::Available },
                ..CharacterCondition::default()
            },
            configured: true,
            social_weight: if index == 9 { -20 } else { 20 },
            awake: index != 8,
            can_image: false,
        }),
    );
    let payload: serde_json::Value = serde_json::from_str(&selection.director_input()).unwrap();
    let last_n = payload["last_speaker"]
        .as_u64()
        .expect("last_ai_speaker must be present in director_input") as usize;
    let candidates = payload["candidates"].as_array().unwrap();
    assert_eq!(candidates[last_n - 1]["name"], "群友9");

    // Director infers single int `addressed_to` pointing to cooled last_speaker plus a bystander speaker.
    let bystander_n = (1..=candidates.len()).find(|&n| n != last_n).unwrap();
    let plan = selection
        .schedule(director::DEADLINE, async move |_, _| {
            Some(format!(
                r#"{{"mode":"respond","addressed_to":{last_n},"speakers":[{{"n":{bystander_n}}}]}}"#
            ))
        })
        .await;
    assert_eq!(plan.addressed_card_ids.as_deref(), Some(&["card_9".to_owned()][..]));
    let addressee_slot = plan.speakers.iter().find(|s| s.card_id == "card_9").expect("cooled addressee promoted to primary");
    assert_eq!(addressee_slot.wave, GroupReplyWave::First);
    assert!(!addressee_slot.brief);

    // Non-addressee sees user_talking_to & bystander_hint, while addressee does not.
    let bystander_slot = GroupSpeakerPlanDto {
        card_id: "card_0".into(),
        after_card_id: None,
        wave: GroupReplyWave::First,
        not_before_ms: now,
        brief: false,
        intent: "自然接当前群聊，分寸简短。".into(),
    };
    let bystander_prompt = formatter::format(
        &card,
        &group,
        &[user.clone()],
        formatter::Current {
            speaker: &bystander_slot,
            search_user_id: Some("user_q"),
            local_offset_minutes: 540,
            is_system_event: false,
            quoted: None, after: &[],
            now,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
            sticker_labels: &[],
            sticker_requested: false,
            image: None,
            recall_allowed: false,
            photos: vec![],
            bubbles: 1,
            memory: Default::default(),
            recent_threads: &[],
            addressed_card_ids: plan.addressed_card_ids.as_deref().unwrap_or(&[]),
            merged_user_message_ids: &[],
            away_members: &[],
            interrupted_mid_wave: false,
            self_followup: false,
        },
    );
    assert!(bystander_prompt.tail.contains(r#""user_talking_to":["群友9"]"#));
    assert!(bystander_prompt.tail.contains("bystander_hint"));

    let mut addressee_card = card.clone();
    addressee_card.id = "card_9".into();
    let addressee_prompt = formatter::format(
        &addressee_card,
        &group,
        &[user.clone()],
        formatter::Current {
            speaker: addressee_slot,
            search_user_id: Some("user_q"),
            local_offset_minutes: 540,
            is_system_event: false,
            quoted: None, after: &[],
            now,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
            sticker_labels: &[],
            sticker_requested: false,
            image: None,
            recall_allowed: false,
            photos: vec![],
            bubbles: 1,
            memory: Default::default(),
            recent_threads: &[],
            addressed_card_ids: plan.addressed_card_ids.as_deref().unwrap_or(&[]),
            merged_user_message_ids: &[],
            away_members: &[],
            interrupted_mid_wave: false,
            self_followup: false,
        },
    );
    assert!(!addressee_prompt.tail.contains("user_talking_to"));
    assert!(!addressee_prompt.tail.contains("bystander_hint"));

    // List syntax `"addressed_to":[n1,n2]` with an offline Busy addressee in the shortlist
    // still records both addressed IDs so an online substitute knows who the user was addressing.
    let busy_selection = director::Preselection::new(
        director::TurnContext {
            turn_id: "busy-addressed-turn",
            user: &user,
            quote: None,
            history: &history,
            relations: &[],
            now,
            minute: 720,
            density: 0,
            event: None,
            sticker_requested: false,
        },
        members.iter().take(6).enumerate().map(|(index, member)| director::Eligible {
            member,
            condition: CharacterCondition {
                availability: if index == 3 { Availability::Busy } else { Availability::Available },
                ..CharacterCondition::default()
            },
            configured: true,
            social_weight: 0,
            awake: index != 3,
            can_image: false,
        }),
    );
    let busy_payload: serde_json::Value =
        serde_json::from_str(&busy_selection.director_input()).unwrap();
    let busy_candidates = busy_payload["candidates"].as_array().unwrap();
    let busy_n = busy_candidates
        .iter()
        .position(|c| c["name"] == "群友3")
        .map(|i| i + 1)
        .unwrap();
    let online_n = busy_candidates
        .iter()
        .position(|c| c["name"] == "群友1")
        .map(|i| i + 1)
        .unwrap();
    let substitute_n = busy_candidates
        .iter()
        .position(|c| c["name"] == "群友2")
        .map(|i| i + 1)
        .unwrap();
    let multi_plan = busy_selection
        .schedule(director::DEADLINE, async move |_, _| {
            Some(format!(
                r#"{{"mode":"respond","addressed_to":[{busy_n},{online_n}],"speakers":[{{"n":{substitute_n}}}]}}"#
            ))
        })
        .await;
    assert_eq!(
        multi_plan.addressed_card_ids.as_deref(),
        Some(&["card_3".to_owned(), "card_1".to_owned()][..])
    );
    assert!(multi_plan.speakers.iter().any(|s| s.card_id == "card_1"));
    assert!(multi_plan.speakers.iter().any(|s| s.card_id == "card_2"));
    assert!(multi_plan.speakers.iter().all(|s| s.card_id != "card_3"));
}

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
        formatter::Current {
            speaker: &speaker,
            search_user_id: Some("u1"),
            local_offset_minutes: 540,
            is_system_event: false,
            quoted: None, after: &[],
            now,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
            sticker_labels: &[],
            sticker_requested: false,
            image: None,
            recall_allowed: false,
            photos: vec![],
            bubbles: 2,
            memory: Default::default(),
            recent_threads: &[],
            addressed_card_ids: &[],
            merged_user_message_ids: &[],
            away_members: &away,
            interrupted_mid_wave: false,
            self_followup: false,
        },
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

    // Unspoken member reports "未发过言".
    let mut silent_card = card.clone();
    silent_card.id = "card_5".into();
    let silent_prompt = formatter::format(
        &silent_card,
        &group,
        &rows,
        formatter::Current {
            speaker: &speaker,
            search_user_id: Some("u1"),
            local_offset_minutes: 540,
            is_system_event: false,
            quoted: None, after: &[],
            now,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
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
        },
    );
    assert!(silent_prompt.tail.contains(r#""my_last_spoke_ago":"未发过言""#));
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
            formatter::Current {
                speaker: &speaker,
                search_user_id: Some("u1"),
                local_offset_minutes: 540,
                is_system_event: false,
                quoted: None, after: &[],
                now: rows[0].sent_at_ms,
                live: None,
                condition: CharacterCondition::default(),
                sticker_allowed: false,
                sticker_labels: &[],
                sticker_requested: false,
                image: None,
                recall_allowed: false,
                photos: vec![],
                bubbles: 2,
                memory: Default::default(),
                recent_threads: &[],
                addressed_card_ids: &[],
                merged_user_message_ids: &[],
                away_members: &[],
                interrupted_mid_wave,
                self_followup,
            },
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
                    formatter::Current {
                        speaker: &speaker,
                        search_user_id: Some(turn_id),
                        local_offset_minutes: 540,
                        is_system_event: false,
                        quoted: None, after: &[],
                        now: 1_796_663_400_000,
                        live: None,
                        condition: CharacterCondition::default(),
                        sticker_allowed: false,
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
                    },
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
        formatter::Current {
            speaker: &speaker,
            search_user_id: Some("msg_7"),
            local_offset_minutes: 540,
            is_system_event: false,
            quoted: Some(&rows[0]), after: &[],
            now: 1_796_663_400_000,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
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
        },
    );
    assert!(prompt_default_nick.system.contains("顺口提到或打趣群友时直接用完整群昵称"));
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
    let targets = json_ctx["quote_targets"].as_array().unwrap();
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
        formatter::Current {
            speaker: &speaker,
            search_user_id: Some("msg_7"),
            local_offset_minutes: 540,
            is_system_event: false,
            quoted: Some(&rows[0]), after: &[],
            now: 1_796_663_400_000,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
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
        },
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
        formatter::Current {
            speaker: &speaker,
            search_user_id: Some("m1"),
            local_offset_minutes: 540,
            is_system_event: false,
            quoted: None, after: &[],
            now: 1_796_663_120_000,
            live: None,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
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
        },
    );
    assert!(prompt.system.contains("直接写 @昵称，别套方括号"));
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
        formatter::Current {
            speaker: &speaker,
            search_user_id: Some("user"),
            local_offset_minutes: user.local_offset_minutes,
            is_system_event: false,
            quoted: None, after: &[],
            live: None,
            now: user.sent_at_ms,
            condition: CharacterCondition::default(),
            sticker_allowed: false,
            sticker_labels: &[],
            sticker_requested: false,
            image: None,
            recall_allowed: true,
            photos: vec![],
            bubbles: 1,
            memory: mem,
            recent_threads: &[],
            addressed_card_ids: &[],
            merged_user_message_ids: &[],
            away_members: &[],
            interrupted_mid_wave: false,
            self_followup: false,
        },
    );
    assert!(!prompt.system.contains("RECALL:typo"));
    assert!(prompt.system.contains("RECALL:slip"));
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
