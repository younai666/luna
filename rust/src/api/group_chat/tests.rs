use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use super::*;
use crate::api::chat_completion::{group_directive_draft, group_wire_prefix, pace_group_bubbles};
use crate::api::provider_config::{ApiProtocol, CharacterCardDto};
use crate::background_inbox::unique_id;
use crate::living_timeline::{Availability, CharacterCondition, Energy};
use crate::memory::{now_ms, SCHEMA_VERSION};

fn base_current<'a>(speaker: &'a GroupSpeakerPlanDto, now: i64) -> formatter::Current<'a> {
    formatter::Current {
        speaker,
        search_user_id: None,
        local_offset_minutes: 540,
        is_system_event: false,
        quoted: None,
        after: &[],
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
    }
}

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
    let prompt = formatter::format(&card, &group, &rows, formatter::Current { search_user_id: Some("event"), local_offset_minutes: event.local_offset_minutes, is_system_event: true, ..base_current(&speaker, event.sent_at_ms) });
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
    let rel_changed = CharacterCardDto { relationship_baseline: "初识朋友".into(), ..before.clone() };
    let old_hash = social::persona_hash(&before);
    assert_ne!(old_hash, social::persona_hash(&after));
    assert_ne!(old_hash, social::persona_hash(&rel_changed));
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
           INSERT INTO learned_expressions(scope_type,scope_id,normalized,situation,style,seen_count,last_batch_key,updated_at_ms)
           VALUES('dm','card_0','k1','打招呼','嗨呀',2,'b1',10),('group','group_test','k2','接梗','好家伙',2,'b2',10);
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
        assert_eq!(db.query_row("SELECT count(*) FROM learned_expressions WHERE scope_type='dm' AND scope_id='card_0'", [], |row| row.get::<_, u32>(0))?, 0);
        assert_eq!(db.query_row("SELECT count(*) FROM learned_expressions WHERE scope_type='group' AND scope_id='group_test'", [], |row| row.get::<_, u32>(0))?, 1);
        assert_eq!(db.query_row("SELECT count(*) FROM memories WHERE card_id='card_0'", [], |row| row.get::<_, u32>(0))?, 1);
        assert_eq!(storage::message(db, group, "historical")?.unwrap().sender_name, "旧名字");
        Ok(())
    }).unwrap();
}

#[test]
fn beta_021_nine_field_persona_hash_stays_compatible_and_preserves_state() {
    use ring::digest::{digest, SHA256};

    let root = Temp::new();
    let store = Store::at(&root.0).unwrap();
    let at = 1_798_000_000_000_i64;
    let legacy_card = CharacterCardDto {
        id: "card_0".into(),
        name: "林溪".into(),
        remark_name: "溪溪".into(),
        description: "喜欢胶片摄影".into(),
        character_setting: "你是林溪，温柔安静。".into(),
        relationship_baseline: String::new(),
        scene: "住在杭州老小区".into(),
        chat_style: "短句自然".into(),
        advanced_prompt: String::new(),
        opening_statement: "你好呀".into(),
        marks: "慢热".into(),
        ..Default::default()
    };
    let legacy_bytes = serde_json::to_vec(&[
        &legacy_card.name,
        &legacy_card.remark_name,
        &legacy_card.description,
        &legacy_card.character_setting,
        &legacy_card.scene,
        &legacy_card.chat_style,
        &legacy_card.advanced_prompt,
        &legacy_card.opening_statement,
        &legacy_card.marks,
    ])
    .unwrap();
    let beta_021_hash: String = digest(&SHA256, &legacy_bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    assert_eq!(social::persona_hash(&legacy_card), beta_021_hash);
    let whitespace_rel = CharacterCardDto {
        relationship_baseline: "   ".into(),
        ..legacy_card.clone()
    };
    assert_eq!(social::persona_hash(&whitespace_rel), beta_021_hash);
    let with_rel = CharacterCardDto {
        relationship_baseline: "刚认识的朋友".into(),
        ..legacy_card.clone()
    };
    assert_ne!(social::persona_hash(&with_rel), beta_021_hash);

    store.ensure_role("card_0").unwrap();
    store
        .write_with(|db| {
            seed(db)?;
            db.execute(
                "INSERT INTO character_persona_versions(card_id,persona_hash) VALUES('card_0',?1)",
                [&beta_021_hash],
            )?;
            db.execute(
                "UPDATE chat_group_members SET persona_hash=?1,participation_ema=0.82,turns_seen=6
                 WHERE group_id='group_test' AND card_id='card_0'",
                [&beta_021_hash],
            )?;
            db.execute_batch(
                "INSERT INTO character_daily_plans(card_id,local_date,slots_json,generated_at_ms)
                   VALUES('card_0','2026-12-24','[]',10);
                 INSERT INTO character_live_states(card_id,local_date,location,activity,mood,slot_index,source,updated_at_ms)
                   VALUES('card_0','2026-12-24','咖啡馆','看书','放松',0,'daily_plan',10);
                 INSERT INTO learned_expressions(scope_type,scope_id,normalized,situation,style,seen_count,last_batch_key,updated_at_ms)
                   VALUES('dm','card_0','k1','招呼','嗨呀',3,'b1',10);",
            )?;
            // No-op save of legacy Beta 0.2.1 card must NOT clear plans/states/expressions,
            // decay group weights, or mark revoice_pending=1.
            social::refresh_persona(db, &legacy_card, Some(&beta_021_hash), at)?;
            assert_eq!(
                db.query_row("SELECT count(*) FROM character_daily_plans WHERE card_id='card_0'", [], |r| r.get::<_, u32>(0))?,
                1
            );
            assert_eq!(
                db.query_row("SELECT count(*) FROM character_live_states WHERE card_id='card_0'", [], |r| r.get::<_, u32>(0))?,
                1
            );
            assert_eq!(
                db.query_row("SELECT count(*) FROM learned_expressions WHERE scope_type='dm' AND scope_id='card_0'", [], |r| r.get::<_, u32>(0))?,
                1
            );
            assert_eq!(
                db.query_row("SELECT revoice_pending FROM role_memory WHERE card_id='card_0'", [], |r| r.get::<_, i64>(0))?,
                0
            );
            let ema: f64 = db.query_row(
                "SELECT participation_ema FROM chat_group_members WHERE group_id='group_test' AND card_id='card_0'",
                [],
                |r| r.get(0),
            )?;
            assert!((ema - 0.82).abs() < 1e-9);
            Ok(())
        })
        .unwrap();

    // Living timeline reactive replan must accept the legacy 9-field hash (not silently return Ok(None)).
    let cue = crate::living_timeline::ScheduleMutationCue {
        location: "书店".into(),
        activity: "挑画册".into(),
        mood: "开心".into(),
        condition: None,
    };
    let replanned = crate::living_timeline::apply_reactive_replan(
        &store,
        &legacy_card,
        at,
        480,
        Some(&cue),
        crate::living_timeline::PlanSource::ChatMutation,
        None,
    )
    .unwrap();
    assert!(replanned.is_some(), "legacy 9-field hash must be treated as current");
    assert_eq!(replanned.unwrap().1.location, "书店");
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
                    |row| row.get::<_, i64>(0)
                )?,
                7i64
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
        std::slice::from_ref(&user),
        formatter::Current { search_user_id: Some("user_q"), addressed_card_ids: plan.addressed_card_ids.as_deref().unwrap_or(&[]), ..base_current(&bystander_slot, now) },
    );
    assert!(bystander_prompt.tail.contains(r#""user_talking_to":["群友9"]"#));
    assert!(bystander_prompt.tail.contains("bystander_hint"));

    let mut addressee_card = card.clone();
    addressee_card.id = "card_9".into();
    let addressee_prompt = formatter::format(
        &addressee_card,
        &group,
        std::slice::from_ref(&user),
        formatter::Current { search_user_id: Some("user_q"), addressed_card_ids: plan.addressed_card_ids.as_deref().unwrap_or(&[]), ..base_current(addressee_slot, now) },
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

mod delivery;
mod formatting;
mod history;
mod scheduling;
