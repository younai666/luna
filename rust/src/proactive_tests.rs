use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use rusqlite::Connection;
use serde_json::json;

use crate::api::chat_completion::{ChatTurnInput, ReplyTypingRhythm};
use crate::api::proactive::{
    ack_inbox_events, list_pending_inbox_events, set_role_proactive_enabled,
};
use crate::api::provider_config::{
    init_storage, reset_foreground_keys_flag_for_test, save_character_card, save_provider_config,
    set_runtime_model_keys, text_request_config, ApiProtocol, CharacterCardDto, ReasoningEffort,
    STATE_TEST_LOCK,
};
use crate::background_inbox::{
    ack_inbox_events_internal, finalize_inbox_media_internal, insert_proactive_inbox_event,
    list_pending_inbox_events_internal, pending_turns_for_card,
};
use crate::jni_bridge::{
    jni_exec_detached_job, jni_exec_proactive_tick,
    jni_finalize_inbox_media, jni_get_detached_job_status, jni_list_proactive_schedules,
    JbyteArray, JniEnv,
};
use crate::living_timeline::{
    advance_live_state_0token, apply_reactive_replan, build_daily_plan_prompt_for_test,
    ensure_daily_plan_with_runner, fallback_slots_for_test, format_live_timeline_tail,
    group_wake_awake, group_wake_live, group_wake_plan, load_live_state, merge_slot_with_priority,
    record_observer_aftereffect, resolve_local_clock, MoodTone, PlanSource, ScheduleMutationCue,
    TimelineSlot,
};
use crate::memory::{ProactiveMemorySummary, RoleProactiveContext, Store, StoredChatTurn};
use crate::proactive_engine::{
    build_stage2_prompt_for_test, compute_next_wake_at_ms, evaluate_stage1_gate,
    execute_proactive_tick_with_runner, load_proactive_state, record_user_activity_internal,
    save_proactive_state, set_role_proactive_enabled_internal, ProactiveRoleState,
    ProactiveTickAction, SkipReason, Stage1Decision, TickCommit,
};

fn plain_turn(role: impl Into<String>, content: impl Into<String>) -> ChatTurnInput {
    ChatTurnInput {
        role: role.into(),
        content: content.into(),
        images: Vec::new(),
        reply_quotes: None,
        reply_targets: None,
        message_times: None,
        bubbles: None,
    }
}

struct TempFixture(PathBuf);

impl TempFixture {
    fn new(tag: &str) -> Self {
        let mut bytes = [0u8; 6];
        let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes);
        let dir = std::env::temp_dir().join(format!(
            "luna_proactive_{tag}_{}_{}",
            std::process::id(),
            u64::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], 0, 0])
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ts_ms(year: i32, month: u32, day: u32, hour: u32, min: u32) -> i64 {
    use chrono::{FixedOffset, TimeZone};
    let offset = FixedOffset::east_opt(8 * 3600).unwrap();
    offset
        .with_ymd_and_hms(year, month, day, hour, min, 0)
        .single()
        .unwrap()
        .timestamp_millis()
}

#[tokio::test]
async fn lazy_daily_plan_and_0token_slot_progression() {
    let fixture = TempFixture::new("lazy_plan");
    let store = Store::at(&fixture.0).unwrap();
    let card = CharacterCardDto {
        id: "card_lazy".into(),
        name: "苏晚".into(),
        scene: "住在上海老洋房阁楼，工作日去设计工作室，周末常去街角咖啡馆画画。".into(),
        ..CharacterCardDto::default()
    };
    let ctx = RoleProactiveContext::default();
    let calls = Arc::new(AtomicUsize::new(0));

    // Morning 09:30 -> triggers lazy generation ONCE.
    let t1 = ts_ms(2026, 12, 5, 9, 30);
    let calls_ref = calls.clone();
    let (plan1, live1) = ensure_daily_plan_with_runner(
        &store,
        &card,
        &ctx,
        "上海：晴 14°C",
        t1,
        8 * 60,
        move |_sys, _usr| {
            calls_ref.fetch_add(1, Ordering::SeqCst);
            async {
                Ok(r#"{"slots":[
                    {"start":"00:00","end":"08:00","label":"凌晨","location":"卧室","activity":"熟睡休息","mood":"安稳"},
                    {"start":"08:00","end":"12:00","label":"上午","location":"阁楼窗边","activity":"喝手冲咖啡画草图","mood":"清爽"},
                    {"start":"12:00","end":"18:00","label":"午后","location":"街角咖啡馆","activity":"晒太阳看画册","mood":"惬意"},
                    {"start":"18:00","end":"22:30","label":"傍晚","location":"淮海路步道","activity":"散步买夜宵","mood":"轻松"},
                    {"start":"22:30","end":"24:00","label":"夜间","location":"阁楼客厅","activity":"听黑胶准备睡","mood":"温柔"}
                ]}"#.to_string())
            }
        },
    )
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(plan1.slots.len(), 5);
    assert_eq!(live1.location, "阁楼窗边");

    // Afternoon 14:15 same day -> 0 LLM calls, progresses locally!
    let t2 = ts_ms(2026, 12, 5, 14, 15);
    let calls_ref2 = calls.clone();
    let (_, live2) = ensure_daily_plan_with_runner(
        &store,
        &card,
        &ctx,
        "",
        t2,
        8 * 60,
        move |_sys, _usr| {
            calls_ref2.fetch_add(1, Ordering::SeqCst);
            async { panic!("LLM must not be called twice on the same day!") }
        },
    )
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(live2.location, "街角咖啡馆");
    assert_eq!(live2.activity, "晒太阳看画册");

    // Evening 20:00 via pure 0-token advance -> updates live state cleanly.
    let t3 = ts_ms(2026, 12, 5, 20, 0);
    let call = store.read_with(|db| {
        crate::living_timeline::call_timeline_note(db, &card.id, t3, 8 * 60, true)
    }).unwrap();
    assert!(call.contains("淮海路步道"));
    assert_eq!(load_live_state(&store, &card.id).unwrap().unwrap(), live2);
    let (plan3, live3) = advance_live_state_0token(&store, &card.id, t3, 8 * 60)
        .unwrap()
        .unwrap();
    assert_eq!(call, format_live_timeline_tail(t3, 8 * 60, true, &plan3, &live3));
    assert!(call.contains("在淮海路步道") && call.contains("待会儿打算听黑胶准备睡"));
    assert!(!call.contains("当下状态：") && !call.contains("｜") && !call.contains("精力："));
    assert!(!call.contains("晒太阳看画册"));
    let ongoing = format_live_timeline_tail(t3, 8 * 60, false, &plan3, &live3);
    assert!(ongoing.contains("淮海路步道") && !ongoing.contains("听黑胶"));
    assert_eq!(live3.location, "淮海路步道");
    assert_eq!(load_live_state(&store, &card.id).unwrap().unwrap().location, "淮海路步道");

    // Inactive role has zero plan generated and zero cost.
    assert!(advance_live_state_0token(&store, "inactive_role", t3, 8 * 60)
        .unwrap()
        .is_none());
}

#[test]
fn reactive_replanning_respects_priority_order() {
    let fixture = TempFixture::new("replan_priority");
    let store = Store::at(&fixture.0).unwrap();
    let card = CharacterCardDto {
        id: "card_prio".into(),
        name: "林眠".into(),
        ..CharacterCardDto::default()
    };

    // Mathematical priority order check: ChatMutation > MemoryPlan > DailyPlan > StaticRoutine
    let base = TimelineSlot {
        start_minute: 720,
        end_minute: 1080,
        label: "午后".into(),
        location: "图书馆".into(),
        activity: "看书".into(),
        mood: "安静".into(),
        condition: Default::default(),
        source: PlanSource::DailyPlan,
        group_scene: false,
    };
    let static_cand = TimelineSlot {
        activity: "常规摸鱼".into(),
        source: PlanSource::StaticRoutine,
        ..base.clone()
    };
    assert_eq!(merge_slot_with_priority(&base, static_cand).activity, "看书");

    let mem_cand = TimelineSlot {
        activity: "去花店取花".into(),
        source: PlanSource::MemoryPlan,
        ..base.clone()
    };
    let after_mem = merge_slot_with_priority(&base, mem_cand);
    assert_eq!(after_mem.activity, "去花店取花");

    let chat_cand = TimelineSlot {
        activity: "临时加班赶方案".into(),
        source: PlanSource::ChatMutation,
        ..base.clone()
    };
    let after_chat = merge_slot_with_priority(&after_mem, chat_cand);
    assert_eq!(after_chat.activity, "临时加班赶方案");

    // MemoryPlan cannot overwrite ChatMutation!
    let lower_mem = TimelineSlot {
        activity: "被拒绝的低优先级计划".into(),
        source: PlanSource::MemoryPlan,
        ..base.clone()
    };
    assert_eq!(
        merge_slot_with_priority(&after_chat, lower_mem).activity,
        "临时加班赶方案"
    );

    // End-to-end reactive replanning in SQLite:
    let t_overtime = ts_ms(2026, 12, 5, 19, 10);
    let cue = ScheduleMutationCue::from_directive("工作室|加班赶图|专注|busy|normal|neutral").unwrap();
    let (plan, live) = apply_reactive_replan(
        &store,
        &card,
        t_overtime,
        8 * 60,
        Some(&cue),
        PlanSource::ChatMutation,
        None,
    )
    .unwrap()
    .unwrap();
    assert_eq!(live.source, PlanSource::ChatMutation);
    assert!(live.activity.contains("加班"));
    assert!(format_live_timeline_tail(t_overtime, 480, false, &plan, &live).contains("刚在对话更新"));
    assert!(!plan.slots.last().unwrap().activity.contains("加班"));
    // Earlier morning slot remains untouched (StaticRoutine).
    assert_eq!(plan.slots[0].source, PlanSource::StaticRoutine);

    // Now attempting a lower-priority MemoryPlan replan over the same slot MUST NOT overwrite ChatMutation!
    let lower_cue = ScheduleMutationCue::from_directive("家里|看书|平静").unwrap();
    let (_, live_after) = apply_reactive_replan(
        &store,
        &card,
        t_overtime + 60_000,
        8 * 60,
        Some(&lower_cue),
        PlanSource::MemoryPlan,
        None,
    )
    .unwrap()
    .unwrap();
    assert!(live_after.activity.contains("加班"));
    assert_eq!(live_after.source, PlanSource::ChatMutation);
    let semantic = crate::living_timeline::ScheduleMutationCue::from_directive("排练厅|试琴|轻松").unwrap();
    apply_reactive_replan(&store, &card, t_overtime + 120_000, 480, Some(&semantic), PlanSource::ChatMutation, None).unwrap();
    let live = load_live_state(&store, &card.id).unwrap().unwrap();
    assert_eq!((live.location.as_str(), live.activity.as_str(), live.mood.as_str()), ("排练厅","试琴","轻松"));
}

#[tokio::test]
async fn personal_plans_and_undated_promises_do_not_rewrite_the_roles_day() {
    let fixture = TempFixture::new("plan_source");
    let store = Store::at(&fixture.0).unwrap();
    let card = CharacterCardDto { id: "plan_source".into(), ..Default::default() };
    let today = "2026-12-05";
    let ctx = RoleProactiveContext {
        memories: vec![
            ProactiveMemorySummary { kind: 0, content: "我今天要参加面试".into(), expires_on: Some(today.into()) },
            ProactiveMemorySummary { kind: 1, content: "今晚一起看电影".into(), expires_on: None },
            ProactiveMemorySummary { kind: 1, content: "从2026-12-05改到下周".into(), expires_on: Some("2026-12-12".into()) },
        ],
        ..Default::default()
    };
    assert!(ctx.memories[0].due_on(today));
    assert!(!ctx.memories[2].due_on(today));
    let (plan, _) = ensure_daily_plan_with_runner(&store, &card, &ctx, "", ts_ms(2026, 12, 5, 9, 0), 480,
        |_, _| async { Err("offline".into()) }).await.unwrap();
    assert!(plan.slots.iter().all(|slot| slot.source != PlanSource::MemoryPlan));
}

#[tokio::test]
async fn emotion_decays_across_slot_changes_and_reopen() {
    use crate::api::reply_delivery::ReplyAttention;
    let fixture = TempFixture::new("emotion");
    let store = Store::at(&fixture.0).unwrap();
    let card = CharacterCardDto { id: "emotion".into(), ..Default::default() };
    let now = ts_ms(2026, 12, 5, 11, 55);
    ensure_daily_plan_with_runner(&store, &card, &RoleProactiveContext::default(), "", now, 480, |_, _| async {
        Ok(r#"{"slots":[
            {"start":"00:00","end":"12:00","location":"家里","mood":"平和"},
            {"start":"12:00","end":"24:00","location":"公园","mood":"轻松","availability":"available","energy":"normal","tone":"neutral"}
        ]}"#.into())
    }).await.unwrap();
    let cue = ScheduleMutationCue::from_directive("家里|收起信|委屈|available|normal|upset").unwrap();
    apply_reactive_replan(&store, &card, now, 480, Some(&cue), PlanSource::ChatMutation, None).unwrap();
    drop(store);

    let store = Store::at(&fixture.0).unwrap();
    let state_at = |minutes: i64| {
        advance_live_state_0token(&store, &card.id, now + minutes * 60_000, 480).unwrap().unwrap().1
    };
    let after_boundary = state_at(20);
    assert_eq!(after_boundary.location, "公园");
    assert!(after_boundary.mood_at(now + 20 * 60_000).contains("委屈"));
    assert_eq!(after_boundary.attention_at(now + 20 * 60_000), ReplyAttention::Reflective);
    let fading = state_at(95);
    assert!(fading.mood_at(now + 95 * 60_000).contains("一点"));
    assert!(after_boundary.emotion_strength(now + 20 * 60_000) > fading.emotion_strength(now + 95 * 60_000));
    let expired = state_at(151);
    assert_eq!(expired.mood_at(now + 151 * 60_000), "轻松");
    assert_eq!(expired.emotion_strength(now + 151 * 60_000), 0);
    assert_eq!(expired.attention_at(now + 151 * 60_000), ReplyAttention::Regular);
}

#[tokio::test]
async fn late_chat_moves_recovery_even_when_todays_plan_already_exists() {
    use crate::api::reply_delivery::ReplyAttention;
    let fixture = TempFixture::new("late_chat");
    let store = Store::at(&fixture.0).unwrap();
    let card = CharacterCardDto { id: "sleeper".into(), ..Default::default() };
    let yesterday = ts_ms(2026, 12, 5, 23, 52);
    let cue = ScheduleMutationCue::from_directive("家里|准备关灯|安心|available|low|neutral").unwrap();
    apply_reactive_replan(&store, &card, yesterday, 480, Some(&cue), PlanSource::ChatMutation, None).unwrap();
    let late = ts_ms(2026, 12, 6, 3, 0);
    ensure_daily_plan_with_runner(&store, &card, &RoleProactiveContext::default(), "", late, 480, |_, user| async move {
        assert!(user.contains("2026-12-05 23:52"));
        assert!(user.contains("收尾心情：安心，精力：疲惫"));
        Ok(r#"{"slots":[
            {"start":"00:00","end":"07:00","activity":"睡觉","energy":"low"},
            {"start":"07:00","end":"12:00","activity":"早饭出门","energy":"high"},
            {"start":"12:00","end":"24:00","activity":"平常安排","energy":"normal"}
        ]}"#.into())
    }).await.unwrap();
    apply_reactive_replan(&store, &card, late, 480, None, PlanSource::ChatMutation, None).unwrap();

    let morning = ts_ms(2026, 12, 6, 8, 0);
    let (plan, early) = advance_live_state_0token(&store, &card.id, morning, 480).unwrap().unwrap();
    assert!(early.activity.contains("补觉"));
    assert_eq!(plan.slots[early.slot_index].end_minute, 9 * 60);
    let waking = ts_ms(2026, 12, 6, 9, 10);
    let (_, waking_state) = advance_live_state_0token(&store, &card.id, waking, 480).unwrap().unwrap();
    assert!(waking_state.activity.contains("刚醒"));
    assert_eq!(waking_state.attention_at(waking), ReplyAttention::Drowsy);
    let recovered = ts_ms(2026, 12, 6, 10, 30);
    let (_, rested) = advance_live_state_0token(&store, &card.id, recovered, 480).unwrap().unwrap();
    assert_eq!(rested.activity, "早饭出门");
    assert_eq!(rested.attention_at(recovered), ReplyAttention::Engaged);
}

#[test]
fn stage1_gate_no_hardcoded_quiet_hours_and_unread_backoff_reset() {
    let fixture = TempFixture::new("stage1_gate");
    let store = Store::at(&fixture.0).unwrap();
    let card_id = "card_night";

    // Default state is strictly OFF!
    let def = load_proactive_state(&store, card_id).unwrap();
    assert!(!def.enabled);
    assert_eq!(
        evaluate_stage1_gate(&def, false, ts_ms(2026, 12, 5, 15, 0), "2026-12-05"),
        Stage1Decision::Skip(SkipReason::Disabled)
    );

    // Enable at 02:30 AM -> NO hardcoded quiet-hours cutoff! Must be Eligible when wake is due.
    let late_night = ts_ms(2026, 12, 5, 2, 30);
    let mut state = ProactiveRoleState {
        enabled: true,
        next_wake_at_ms: Some(late_night - 1_000),
        ..ProactiveRoleState::default_for(card_id)
    };
    save_proactive_state(&store, &state).unwrap();
    assert_eq!(
        evaluate_stage1_gate(&state, false, late_night, "2026-12-05"),
        Stage1Decision::Eligible {
            priority_commitment: false
        }
    );

    // Consecutive unread backoff: after 2 unanswered proactive sends, gate pauses until user replies.
    state.consecutive_unread = 2;
    save_proactive_state(&store, &state).unwrap();
    assert_eq!(
        evaluate_stage1_gate(&state, true, late_night + 3_600_000, "2026-12-05"),
        Stage1Decision::Skip(SkipReason::UnreadBackoff)
    );
    assert_eq!(
        compute_next_wake_at_ms(&state, None, false, late_night, 8 * 60, 42),
        None
    );

    // User sends a message -> resets consecutive_unread to 0 and schedules next wake.
    let next_wake =
        record_user_activity_internal(&store, card_id, late_night + 4_000_000, 8 * 60, 10).unwrap();
    assert!(next_wake.is_some());
    let reloaded = load_proactive_state(&store, card_id).unwrap();
    assert_eq!(reloaded.consecutive_unread, 0);
    assert!(reloaded.pending_followup);

    // Daily cap check + next-day reset:
    let capped = ProactiveRoleState {
        enabled: true,
        daily_cap: 2,
        sent_today_date: "2026-12-05".into(),
        sent_today_count: 2,
        next_wake_at_ms: Some(late_night),
        ..ProactiveRoleState::default_for(card_id)
    };
    assert_eq!(
        evaluate_stage1_gate(&capped, false, late_night + 5_000_000, "2026-12-05"),
        Stage1Decision::Skip(SkipReason::DailyCapReached)
    );
    assert_eq!(
        evaluate_stage1_gate(&capped, false, ts_ms(2026, 12, 6, 9, 0), "2026-12-06"),
        Stage1Decision::Eligible {
            priority_commitment: false
        }
    );
}

#[test]
fn scheduler_followup_jitter_and_due_commitment_priority() {
    let now = ts_ms(2026, 12, 5, 14, 0);
    let mut state = ProactiveRoleState {
        enabled: true,
        pending_followup: true,
        last_proactive_at_ms: now - 3 * 3600 * 1000,
        ..ProactiveRoleState::default_for("card_sched")
    };

    // Short follow-up (10..25 min) when low-probability roll hits (< 25).
    let wakeup_followup = compute_next_wake_at_ms(&state, None, false, now, 8 * 60, 5).unwrap();
    let delta_min = (wakeup_followup - now) / 60_000;
    assert!((10..=25).contains(&delta_min), "got {delta_min}m");

    // Due commitment priority trigger overrides future scheduled wake in Stage 1.
    state.pending_followup = false;
    state.next_wake_at_ms = Some(now + 4 * 3600 * 1000);
    assert_eq!(
        evaluate_stage1_gate(&state, false, now, "2026-12-05"),
        Stage1Decision::Skip(SkipReason::NotYetDue)
    );
    assert_eq!(
        evaluate_stage1_gate(&state, true, now, "2026-12-05"),
        Stage1Decision::Eligible {
            priority_commitment: true
        }
    );
    let wakeup_commit = compute_next_wake_at_ms(&state, None, true, now, 8 * 60, 7).unwrap();
    let commit_min = (wakeup_commit - now) / 60_000;
    assert!((4..=15).contains(&commit_min), "got {commit_min}m");

    // Long-silence / slot-transition jitter differs per rng_roll (±20..45 min).
    let w_pos = compute_next_wake_at_ms(&state, None, false, now, 8 * 60, 0).unwrap();
    let w_neg = compute_next_wake_at_ms(&state, None, false, now, 8 * 60, (1 << 24) | (15 << 16)).unwrap();
    assert_ne!(w_pos, w_neg);
    assert!(w_pos > now + 30 * 60_000);
    assert!(w_neg >= now + 35 * 60_000);
}

#[tokio::test]
async fn value_gate_skip_and_concurrent_multi_role_independence() {
    let fixture = TempFixture::new("multi_role");
    let store = Store::at(&fixture.0).unwrap();

    let now = ts_ms(2026, 12, 5, 16, 0);
    let card_a = CharacterCardDto {
        id: "role_a".into(),
        name: "角色A".into(),
        remark_name: "阿A".into(),
        scene: "咖啡师，下午在店里做拉花".into(),
        ..CharacterCardDto::default()
    };
    let card_b = CharacterCardDto {
        id: "role_b".into(),
        name: "角色B".into(),
        scene: "插画师，下午去公园写生".into(),
        ..CharacterCardDto::default()
    };

    // Pre-seed daily plans so Stage 2 runs without external LLM calls for timeline.
    for c in [&card_a, &card_b] {
        let _ = ensure_daily_plan_with_runner(
            &store,
            c,
            &RoleProactiveContext::default(),
            "",
            now,
            8 * 60,
            |_, _| async { Err("use fallback".into()) },
        )
        .await
        .unwrap();
        let mut st = set_role_proactive_enabled_internal(&store, &c.id, true, now, 8 * 60, 1).unwrap();
        st.next_wake_at_ms = Some(now - 1_000);
        if c.id == card_a.id {
            st.consecutive_unread = 1;
            st.last_user_msg_at_ms = now - 15 * 60_000;
        }
        save_proactive_state(&store, &st).unwrap();
    }

    seed_checkin(&store, &card_b.id, "event-b", "2026-12-03");
    // Run role_a (outputs SKIP) and role_b (outputs 2 segmented bubbles) CONCURRENTLY!
    let (res_a, res_b) = tokio::join!(
        execute_proactive_tick_with_runner(&store, &card_a, now, 8 * 60, 10, |system, user| async move {
            assert!(system.contains("严格只输出：SKIP"));
            assert!(user.contains("连续未读的主动消息：1 条"));
            assert!(user.contains("15分钟"));
            Ok("<think>此刻没什么特别想打扰的</think>\nSKIP".to_string())
        }),
        execute_proactive_tick_with_runner(&store, &card_b, now, 8 * 60, 20, |_, user| async move {
            assert!(user.contains("post_event_checkins") && user.contains("参加乐团面试"));
            assert!(!user.contains("[[CHECKIN]]"));
            Ok("其实刚在公园看到一只三花猫。\n过来了！\n给你看看～\n前两天乐团面试怎么样？".to_string())
        }),
    );

    assert_eq!(res_a.action, ProactiveTickAction::Skip);
    assert_eq!(res_a.skip_reason, "value_gate_skip");
    let st_a = load_proactive_state(&store, &card_a.id).unwrap();
    assert_eq!(st_a.sent_today_count, 0);
    assert_eq!(st_a.consecutive_unread, 1);

    assert_eq!(res_b.action, ProactiveTickAction::Sent);
    assert_eq!(res_b.bubbles, ["其实刚在公园看到一只三花猫", "过来了！", "给你看看～", "前两天乐团面试怎么样？"]);
    assert!(store.reserve_event_checkin(&card_b.id,"2026-12-05",now+3_600_000).unwrap().is_none());
    let st_b = load_proactive_state(&store, &card_b.id).unwrap();
    assert_eq!(st_b.sent_today_count, 1);
    assert_eq!(st_b.consecutive_unread, 1);

    // Background inbox contains ONLY role_b's proactive message.
    let pending = list_pending_inbox_events_internal(&store).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].card_id, "role_b");
    assert_eq!(pending[0].kind, "proactive");
    assert_eq!(pending[0].ai_segments, res_b.bubbles);
    assert_eq!(pending[0].typing_rhythm, ReplyTypingRhythm::Steady);
    assert!(res_b.delivery_timing[0].pause_at_ms.is_some());
    assert_eq!(pending[0].delivery_timing.as_deref(), Some(res_b.delivery_timing.as_slice()));
}

#[tokio::test]
async fn user_activity_during_stage2_keeps_new_schedule_and_discards_candidate() {
    let fixture = TempFixture::new("proactive_user_race");
    let store = Store::at(&fixture.0).unwrap();
    let card = CharacterCardDto { id: "race".into(), ..Default::default() };
    let now = ts_ms(2026, 12, 5, 16, 0);
    ensure_daily_plan_with_runner(&store, &card, &RoleProactiveContext::default(), "", now, 480, |_, _| async {
        Err("use local plan".into())
    }).await.unwrap();
    let mut state = set_role_proactive_enabled_internal(&store, &card.id, true, now, 480, 0).unwrap();
    state.next_wake_at_ms = Some(now - 1000);
    state.consecutive_unread = 1;
    state.sent_today_count = 1;
    state.sent_today_date = "2026-12-05".into();
    state.last_user_msg_at_ms = now - 14 * 3_600_000 - 3_000;
    save_proactive_state(&store, &state).unwrap();
    seed_checkin(&store, &card.id, "race-checkin", "2026-12-03");

    let result = execute_proactive_tick_with_runner(&store, &card, now, 480, 0, |_, user| {
        assert!(user.contains("14小时"));
        assert!(user.contains("连续未读的主动消息：1 条"));
        assert!(user.contains("参加乐团面试"));
        record_user_activity_internal(&store, &card.id, now + 1, 480, 0).unwrap();
        async { Ok("前两天的面试怎么样？[[CHECKIN]]".into()) }
    }).await;
    let current = load_proactive_state(&store, &card.id).unwrap();
    assert_eq!(result.action, ProactiveTickAction::Skip);
    assert_eq!(result.skip_reason, "user_active");
    assert_eq!(result.next_wake_epoch_ms, current.next_wake_at_ms);
    assert_eq!(current.last_user_msg_at_ms, now + 1);
    assert_eq!(current.sent_today_count, 1);
    assert_eq!(current.consecutive_unread, 0);
    assert!(current.pending_followup);
    assert!(list_pending_inbox_events_internal(&store).unwrap().is_empty());
    assert!(store.reserve_event_checkin(&card.id, "2026-12-05", now + 2).unwrap().is_some());
}

fn seed_checkin(store: &Store, card: &str, note: &str, date: &str) {
    store.ensure_role(card).unwrap();
    store.write_with(|tx| {
        tx.execute("INSERT INTO memories(card_id,note_id,kind,origin,topic,content,normalized,terms,importance,
          expires_on,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on)
          VALUES(?1,?2,0,2,'面试','参加乐团面试',?2,'面试',4,?3,1,1,1,?3,?3)",
          rusqlite::params![card,note,date])?;
        Ok(())
    }).unwrap();
}

#[test]
fn checkin_reservations_expire_release_or_commit_once_after_delivery() {
    let fixture = TempFixture::new("checkin");
    let root = &fixture.0;
    // Construct the actual v6 schema without any of the three new columns.
    let db = Connection::open(root.join("memory.sqlite3")).unwrap();
    db.execute_batch(include_str!("memory/store/history.sql"))
        .unwrap();
    let schema = include_str!("memory/store/records.sql")
        .lines()
        .filter(|l| {
            !["followed_up_at_ms", "checkin_lease_ms", "checkin_delivery"]
                .iter()
                .any(|name| l.contains(name))
        })
        .collect::<Vec<_>>()
        .join("\n");
    db.execute_batch(&schema).unwrap();
    db.execute_batch(include_str!("memory/store/schema_v6.sql"))
        .unwrap();
    db.pragma_update(None, "user_version", 6).unwrap();
    drop(db);
    let store = Store::at(root).unwrap();
    let other = Store::at(root).unwrap(); // Reopening a migrated database is idempotent.
    let day = "2026-12-05";
    let now = ts_ms(2026, 12, 5, 12, 0);
    for (id, date) in [
        ("past", "2026-12-01"),
        ("three", "2026-12-02"),
        ("one", "2026-12-04"),
        ("today", day),
    ] {
        seed_checkin(&store, "role", id, date);
    }
    let mut first = store
        .reserve_event_checkin("role", day, now)
        .unwrap()
        .unwrap();
    assert_eq!(first.prompt(), serde_json::json!([{"date":"2026-12-04", "event":"参加乐团面试"}]));
    let second = other
        .reserve_event_checkin("role", day, now)
        .unwrap()
        .unwrap();
    assert_eq!(second.date, "2026-12-02");
    assert!(other
        .reserve_event_checkin("role", day, now)
        .unwrap()
        .is_none());
    first.prepare_delivery(&["下次聊".into()], false).unwrap();
    drop(first);
    let mut retry = other
        .reserve_event_checkin("role", day, now + 10)
        .unwrap()
        .unwrap();
    let line = "那天发挥得怎么样？".to_string();
    retry
        .prepare_delivery(std::slice::from_ref(&line), true)
        .unwrap();
    drop(retry);
    assert!(store
        .reserve_event_checkin("role", day, now + 11)
        .unwrap()
        .is_none());
    store
        .write_with(|tx| Store::record_checkin_delivery(tx, "role", &line, now + 12, day))
        .unwrap();
    drop(second);
    let status: Vec<(String, Option<i64>)> = store
        .read_with(|conn| {
            let mut q =
                conn.prepare("SELECT note_id,followed_up_at_ms FROM memories ORDER BY note_id")?;
            let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .unwrap();
    assert_eq!(
        status,
        [
            ("one".into(), Some(now + 12)),
            ("past".into(), Some(now)),
            ("three".into(), None),
            ("today".into(), None)
        ]
    );
    let later = store
        .reserve_event_checkin("role", day, now + 3_600_000)
        .unwrap()
        .unwrap();
    assert_eq!(later.date, "2026-12-02");
}

#[test]
fn dm_checkins_ignore_matching_group_events_and_never_mutate_them() {
    let fixture = TempFixture::new("checkin-scope");
    let store = Store::at(&fixture.0).unwrap();
    let at = ts_ms(2026, 12, 5, 12, 0);
    for (id, date) in [("dm", "2026-12-04"), ("group", "2026-12-04"), ("old", "2026-11-30")] {
        seed_checkin(&store, "role", id, date);
    }
    store.write_with(|tx| {
        tx.execute("UPDATE memories SET source_scope='group:g',normalized='dm' WHERE note_id<>'dm'", [])?;
        tx.execute("UPDATE memories SET followed_up_at_ms=1 WHERE note_id='group'", [])?;
        Ok(())
    }).unwrap();
    let day = "2026-12-05";
    assert!(store.reserve_event_checkin("role", day, at).unwrap().is_some());
    store.write_with(|tx| {
        tx.execute("UPDATE memories SET followed_up_at_ms=NULL WHERE note_id='group'", [])?;
        Store::record_checkin_delivery(tx, "role", "面试还顺利吗？", at + 1, day)?;
        let followed: String = tx.query_row("SELECT group_concat(note_id) FROM memories WHERE followed_up_at_ms IS NOT NULL", [], |r| r.get(0))?;
        assert_eq!(followed, "dm");
        Ok(())
    }).unwrap();
}

#[test]
fn natural_checkin_records_a_keyword_match_after_the_matching_bubble_lands() {
    let fixture = TempFixture::new("keyword-checkin");
    let store = Store::at(&fixture.0).unwrap();
    let day = "2026-12-05";
    let at = ts_ms(2026, 12, 5, 12, 0);
    seed_checkin(&store, "role", "event", "2026-12-04");
    store.write_with(|tx| {
        tx.execute(
            "UPDATE memories SET content='参加城市青少年乐团的春季试音' WHERE note_id='event'",
            [],
        )?;
        Ok(())
    }).unwrap();
    let mut event = store.reserve_event_checkin("role", day, at).unwrap().unwrap();
    let small_talk = "昨天过得还顺利吗？".to_owned();
    let witness = "青少年乐团那边，试音顺利吗？".to_owned();
    assert_eq!(event.prepare_delivery(std::slice::from_ref(&small_talk), false).unwrap(), None);
    assert_eq!(
        event.prepare_delivery(&[witness.clone(), small_talk.clone()], false).unwrap(),
        Some(witness.clone()),
    );
    store.write_with(|tx| {
        assert_eq!(Store::confirm_reserved_checkin(tx, "role", &small_talk, at + 1)?, 0);
        assert_eq!(Store::confirm_reserved_checkin(tx, "role", &witness, at + 2)?, 1);
        assert_eq!(Store::confirm_reserved_checkin(tx, "role", &witness, at + 3)?, 0);
        Ok(())
    }).unwrap();
}

#[test]
fn sqlite_v5_to_v7_smooth_upgrade_and_inbox_merge_consistency() {
    let fixture = TempFixture::new("v5_upgrade");
    let db_path = fixture.0.join("memory.sqlite3");
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(include_str!("memory/store/history.sql")).unwrap();
        conn.execute_batch(include_str!("memory/store/records.sql")).unwrap();
        conn.execute(
            "INSERT INTO role_memory(card_id, impression, migrated) VALUES('luna_default', '温柔体贴', 1)",
            [],
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 5).unwrap();
    }

    // Opening Store::at automatically upgrades v5 -> v6 preserving role_memory!
    let store = Store::at(&fixture.0).unwrap();
    let version: i64 = store
        .read_with(|c| Ok(c.pragma_query_value(None, "user_version", |r| r.get(0))?))
        .unwrap();
    assert_eq!(version, crate::memory::SCHEMA_VERSION);
    let imp: String = store
        .read_with(|c| {
            Ok(c.query_row(
                "SELECT impression FROM role_memory WHERE card_id='luna_default'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(imp, "温柔体贴");

    // Inbox insert -> pending_turns -> finalize media -> ack consistency
    let state = set_role_proactive_enabled_internal(
        &store, "luna_default", true, 1_733_324_400_000, 8 * 60, 100,
    ).unwrap();
    let TickCommit::Committed((evt_id, timing)) = insert_proactive_inbox_event(
        &store,
        &state,
        "chat_1",
        &["早呀宝宝".into(), "起床了吗".into()],
        crate::api::reply_delivery::ReplyAttention::Regular,
        1_733_324_400_000,
        1_733_324_400_000,
        8 * 60,
        |_| Ok(()),
    ).unwrap() else { panic!("expected queued proactive event") };
    assert!(timing[0].deliver_at_ms < timing[1].deliver_at_ms);
    let pending = list_pending_inbox_events_internal(&store).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].event_id, evt_id);
    assert_eq!(pending[0].typing_rhythm, ReplyTypingRhythm::Steady);

    let turns = pending_turns_for_card(&store, "luna_default").unwrap();
    assert_eq!(turns.len(), 1);
    assert!(!turns[0].0);
    assert!(turns[0].1.contains("早呀宝宝"));

    // Finalize media updates path & clears sprite flag
    assert!(finalize_inbox_media_internal(
        &store,
        Some(&fixture.0),
        &evt_id,
        "/data/luna_chat_media/chat_1/anim.gif",
    )
    .unwrap());
    let updated = list_pending_inbox_events_internal(&store).unwrap();
    assert_eq!(
        updated[0].generated_image_path.as_deref(),
        Some("/data/luna_chat_media/chat_1/anim.gif")
    );
    assert_eq!(updated[0].generated_image_mime.as_deref(), Some("image/gif"));
    assert!(!updated[0].generated_image_is_sprite_sheet);

    ack_inbox_events_internal(&store, &[evt_id]).unwrap();
    assert!(list_pending_inbox_events_internal(&store).unwrap().is_empty());
}

#[tokio::test]
async fn live_timeline_never_pollutes_static_system_prompt_prefix() {
    use crate::api::chat_completion::memory_prefix_hash;
    let h1 = memory_prefix_hash(
        ApiProtocol::OpenAiCompatible,
        &[
            plain_turn("user", "hi"),
            plain_turn("assistant", "hello"),
            plain_turn("user", "在干嘛"),
        ],
        r#"[[LUNA_CONTEXT:{"live_timeline":"当前时间：2026-12-05 09:00"}]]"#,
        2,
    );
    let h2 = memory_prefix_hash(
        ApiProtocol::OpenAiCompatible,
        &[
            plain_turn("user", "hi"),
            plain_turn("assistant", "hello"),
            plain_turn("user", "在干嘛"),
        ],
        r#"[[LUNA_CONTEXT:{"live_timeline":"当前时间：2026-12-05 21:45｜当下状态：散步"}]]"#,
        2,
    );
    assert_eq!(h1, h2);
}

#[test]
fn headless_jni_roundtrip_and_vault_zeroize() {
    use tokio::net::TcpListener;

    let _guard = STATE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fixture = TempFixture::new("jni_headless");
    let data_dir = fixture.0.to_string_lossy().into_owned();

    // Start a tiny local OpenAI-compatible mock HTTP server to verify headless detached job,
    // proactive tick, and quick reply all the way through real HTTP + SQLite inbox!
    let rt = tokio::runtime::Runtime::new().unwrap();
    let canceled_requests = Arc::new(AtomicUsize::new(0));
    let stalled_requests = canceled_requests.clone();
    let dream_calls = Arc::new(AtomicUsize::new(0));
    let dream_counter = dream_calls.clone();
    let addr = rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..10 {
                if let Ok((mut sock, _)) = listener.accept().await {
                    let stalled_requests = stalled_requests.clone();
                    let dream_counter = dream_counter.clone();
                    tokio::spawn(async move {
                        use tokio::io::{AsyncReadExt, AsyncWriteExt};
                        let mut buf = vec![0u8; 32768];
                        let n = sock.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        if req.contains("A2-cancel-while-http") {
                            stalled_requests.fetch_add(1, Ordering::SeqCst);
                            std::future::pending::<()>().await;
                            return;
                        }
                        let portrait;
                        let reply = if req.contains("海边捡贝壳") {
                            dream_counter.fetch_add(1, Ordering::SeqCst);
                            let payload: serde_json::Value = serde_json::from_str(req.split_once("\r\n\r\n").unwrap().1).unwrap();
                            let input = payload["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap();
                            let notes: serde_json::Value = serde_json::from_str(input).unwrap();
                            let shell = notes["notes"].as_array().unwrap().iter()
                                .find(|n| n["content"].as_str().is_some_and(|s| s.contains("贝壳"))).unwrap();
                            portrait = json!({"refs":[shell["id"]],"impression":"我想起你喜欢在海边捡贝壳。"}).to_string();
                            &portrait
                        } else if req.contains("\"slots\"") {
                            r#"{"slots":[{"start":"00:00","end":"08:00","label":"夜间","location":"家","activity":"休息","mood":"平静"},{"start":"08:00","end":"12:00","label":"上午","location":"花店","activity":"修剪花枝","mood":"愉快"},{"start":"12:00","end":"18:00","label":"午后","location":"花店","activity":"接待客人","mood":"温柔"},{"start":"18:00","end":"24:00","label":"晚间","location":"家","activity":"看书喝茶","mood":"放松"}]}"#
                        } else if req.contains("跳过请只回复 SKIP") || req.contains("SKIP") {
                            "刚好路过花店\n顺手买了枝洋甘菊"
                        } else {
                            "刚收到你的消息啦\n我还在忙一会儿"
                        };
                        let body = json!({
                            "choices": [{"message": {"content": reply}}]
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    });
                }
            }
        });
        addr
    });

    init_storage(data_dir.clone()).unwrap();
    let card = save_character_card(
        CharacterCardDto {
            id: "jni_role".into(),
            name: "小星".into(),
            remark_name: "星星".into(),
            scene: "在市区开一家小花店".into(),
            is_default: false,
            ..CharacterCardDto::default()
        },
        true,
    )
    .unwrap();
    let cid = card.active_card_id;
    set_runtime_model_keys(
        false,
        vec!["slot-1".into()],
        vec!["sk-setup-placeholder".into()],
        Some("slot-1".into()),
    );
    save_provider_config(
        ApiProtocol::OpenAiCompatible,
        format!("http://{addr}/v1"),
        "test-model".into(),
        vec![],
        32_768,
        24_000,
        ReasoningEffort::Off,
        Some(cid.clone()),
        Some("slot-1".into()),
    )
    .unwrap();
    set_role_proactive_enabled(cid.clone(), true, ts_ms(2026, 12, 5, 10, 0), 8 * 60).unwrap();

    // Clear foreground keys & flag to simulate cold headless JNI execution where keys must be zeroized after use!
    set_runtime_model_keys(false, vec![], vec![], None);
    reset_foreground_keys_flag_for_test();
    assert!(text_request_config(Some(&cid), None).unwrap().1.is_empty());

    let vault_payload = json!({
        "version": 3,
        "value": json!({
            "ids": ["slot-1"],
            "keys": ["sk-headless-secret-key-9999"],
            "legacy": "slot-1"
        }).to_string()
    })
    .to_string();

    // 1. nativeListProactiveSchedules
    let sched_bytes = jni_list_proactive_schedules(data_dir.as_bytes(), 1_733_370_000_000, 8 * 60);
    let sched_val: serde_json::Value = serde_json::from_slice(&sched_bytes).unwrap();
    assert_eq!(sched_val["ok"], true);
    let role_sched = sched_val["schedules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["card_id"] == cid)
        .unwrap();
    assert_eq!(role_sched["enabled"], true);
    assert_eq!(role_sched["display_name"], "星星");

    // 2. nativeExecuteDetachedJob
    let job_json = json!({
        "job_id": "job_test_1",
        "kind": "chat_reply",
        "card_id": cid,
        "conversation_id": "chat_jni_1",
        "reply_turn_id": "turn_test_1",
        "user_message_id": "msg_u1",
        "auto_generate_image": false,
        "messages": [{"role": "user", "content": "宝宝在干嘛"}],
    })
    .to_string();
    let jobs = std::path::Path::new(&data_dir).join("luna_detached_jobs");
    std::fs::create_dir_all(&jobs).unwrap();
    std::fs::write(jobs.join("job_test_1.json"), job_json).unwrap();
    let job_res = jni_exec_detached_job(
        data_dir.as_bytes(),
        vault_payload.as_bytes(),
        &[],
        b"job_test_1",
    );
    let job_val: serde_json::Value = serde_json::from_slice(&job_res).unwrap();
    assert_eq!(job_val["ok"], true, "job failed: {job_val}");
    assert_eq!(job_val["status"], "completed");
    assert_eq!(job_val["reply_turn_id"], "turn_test_1");
    assert!(!job_val["bubbles"].as_array().unwrap().is_empty());
    // Keys must be zeroized & cleared immediately after headless JNI exit!
    assert!(text_request_config(Some(&cid), None).unwrap().1.is_empty());

    // 3. nativeGetDetachedJobStatus
    let st_bytes = jni_get_detached_job_status(data_dir.as_bytes(), b"job_test_1");
    let st_val: serde_json::Value = serde_json::from_slice(&st_bytes).unwrap();
    assert_eq!(st_val["found"], true);
    assert_eq!(st_val["status"], "completed");

    std::fs::remove_file(jobs.join("job_test_1.json")).unwrap();
    let duplicate = jni_exec_detached_job(data_dir.as_bytes(), vault_payload.as_bytes(), &[], b"job_test_1");
    let duplicate: serde_json::Value = serde_json::from_slice(&duplicate).unwrap();
    assert_eq!(duplicate["event_id"], job_val["event_id"]);
    assert_eq!(duplicate["resumed"], true);

    let request = crate::request_tasks::start();
    let process = crate::request_tasks::process_id();
    std::fs::write(jobs.join("job_canceled.json"), json!({
        "kind": "chat_reply", "card_id": cid, "conversation_id": "chat_jni_1",
        "reply_turn_id": "turn_canceled", "request_id": request, "request_process_id": process,
        "messages": [{"role": "user", "content": "A2-cancel-while-http"}]
    }).to_string()).unwrap();
    let execution = std::thread::scope(|scope| {
        let execution = scope.spawn(|| jni_exec_detached_job(data_dir.as_bytes(), vault_payload.as_bytes(), &[], b"job_canceled"));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while canceled_requests.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let concurrent = jni_exec_detached_job(data_dir.as_bytes(), vault_payload.as_bytes(), &[], b"job_canceled");
        crate::request_tasks::cancel(request);
        let concurrent: serde_json::Value = serde_json::from_slice(&concurrent).unwrap();
        assert_eq!(concurrent["status"], "in_flight");
        execution.join().unwrap()
    });
    assert_eq!(canceled_requests.load(Ordering::SeqCst), 1);
    let execution: serde_json::Value = serde_json::from_slice(&execution).unwrap();
    assert_eq!(execution["status"], "canceled");
    assert!(execution.get("event_id").is_none());
    let st = jni_get_detached_job_status(data_dir.as_bytes(), b"job_canceled");
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&st).unwrap()["status"], "canceled");

    // 4. Quick reply uses the same durable job receipt.
    std::fs::write(jobs.join("qr_test_1.json"), json!({
        "kind": "quick_reply", "card_id": cid, "user_text": "晚点回家哦",
        "user_sent_at_ms": ts_ms(2026, 12, 5, 18, 0), "local_offset_minutes": 8 * 60
    }).to_string()).unwrap();
    let qr_bytes = jni_exec_detached_job(
        data_dir.as_bytes(),
        vault_payload.as_bytes(),
        &[],
        b"qr_test_1",
    );
    let qr_val: serde_json::Value = serde_json::from_slice(&qr_bytes).unwrap();
    assert_eq!(qr_val["ok"], true, "quick reply failed: {qr_val}");
    assert!(!qr_val["bubbles"].as_array().unwrap().is_empty());
    assert!(text_request_config(Some(&cid), None).unwrap().1.is_empty());

    // 5. Verify background_inbox has both events in order and Flutter ack clears them!
    let inbox = list_pending_inbox_events().unwrap();
    assert_eq!(inbox.len(), 2);
    assert_eq!(inbox[0].kind, "detached_reply");
    assert_eq!(inbox[1].kind, "quick_reply");
    assert_eq!(inbox[1].user_text.as_deref(), Some("晚点回家哦"));

    let event_ids: Vec<String> = inbox.iter().map(|e| e.event_id.clone()).collect();
    ack_inbox_events(event_ids).unwrap();
    assert!(list_pending_inbox_events().unwrap().is_empty());

    // 6. Test fake JNINativeInterface vtable marshalling directly!
    unsafe {
        std::thread_local! {
            static MOCK_BUF: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        unsafe extern "system" fn mock_len(_env: JniEnv, arr: JbyteArray) -> i32 {
            let slice = unsafe { &*(arr as *const Vec<u8>) };
            slice.len() as i32
        }
        unsafe extern "system" fn mock_new(_env: JniEnv, len: i32) -> JbyteArray {
            MOCK_BUF.with(|buf| {
                let mut guard = buf.borrow_mut();
                *guard = vec![0u8; len as usize];
                (&mut *guard as *mut Vec<u8>).cast::<std::ffi::c_void>()
            })
        }
        unsafe extern "system" fn mock_get(
            _env: JniEnv,
            arr: JbyteArray,
            start: i32,
            len: i32,
            out: *mut i8,
        ) {
            unsafe {
                let slice = &*(arr as *const Vec<u8>);
                std::ptr::copy_nonoverlapping(
                    slice[start as usize..].as_ptr(),
                    out.cast::<u8>(),
                    len as usize,
                );
            }
        }
        unsafe extern "system" fn mock_set(
            _env: JniEnv,
            arr: JbyteArray,
            start: i32,
            len: i32,
            src: *const i8,
        ) {
            unsafe {
                let slice = &mut *(arr as *mut Vec<u8>);
                std::ptr::copy_nonoverlapping(
                    src.cast::<u8>(),
                    slice[start as usize..].as_mut_ptr(),
                    len as usize,
                );
            }
        }
        let mut vtable = [std::ptr::null::<std::ffi::c_void>(); 220];
        vtable[171] = mock_len as *const std::ffi::c_void;
        vtable[176] = mock_new as *const std::ffi::c_void;
        vtable[200] = mock_get as *const std::ffi::c_void;
        vtable[208] = mock_set as *const std::ffi::c_void;
        let vtable_ptr = vtable.as_ptr();
        let env: JniEnv = &vtable_ptr;

        let mut dir_vec = data_dir.as_bytes().to_vec();
        let out_arr = crate::jni_bridge::Java_com_luna_luna_LunaNativeBridge_nativeListProactiveSchedules(
            env,
            std::ptr::null_mut(),
            (&raw mut dir_vec).cast(),
            1_733_370_000_000,
            8 * 60,
        );
        let out_vec = &*(out_arr as *const Vec<u8>);
        let parsed: serde_json::Value = serde_json::from_slice(out_vec).unwrap();
        assert_eq!(parsed["ok"], true);

        // A cold worker sees only the card ID. Repeated planning and delivery
        // must not multiply calls or put a reflection into the user's inbox.
        let store = Store::current().unwrap();
        let at = ts_ms(2026, 12, 5, 2, 0);
        for note in ["喜欢去海边捡贝壳", "每周三练吉他", "最近搬到了杭州"] {
            store.save_note(&cid, None, note, 5, false, "2026-12-05", at).unwrap();
        }
        let mut dream = |execute: bool| {
            let mut card = cid.as_bytes().to_vec();
            let mut text = vault_payload.as_bytes().to_vec();
            let result = crate::jni_bridge::Java_com_luna_luna_LunaNativeBridge_nativeDream(
                env, std::ptr::null_mut(), (&raw mut dir_vec).cast(), (&raw mut card).cast(),
                if execute { (&raw mut text).cast() } else { std::ptr::null_mut() }, at, 480,
            );
            serde_json::from_slice::<serde_json::Value>(&*(result as *const Vec<u8>)).unwrap()
        };
        assert!(dream(false)["delay_ms"].as_i64().unwrap() > 0);
        assert_eq!(dream_calls.load(Ordering::SeqCst), 0);
        let first = dream(true);
        assert_eq!(first["changed"], true, "{first}");
        assert_eq!(dream(true)["changed"], false);
        assert_eq!(dream_calls.load(Ordering::SeqCst), 1);
        assert!(store.vault(&cid, "小星", "2026-12-05").unwrap().summary.contains("贝壳"));
        assert!(text_request_config(Some(&cid), None).unwrap().1.is_empty());
        assert!(list_pending_inbox_events().unwrap().is_empty());
    }

    // Drop unused imports cleanly
    let _ = (
        resolve_local_clock,
        ProactiveMemorySummary {
            kind: 0,
            content: String::new(),
            expires_on: None,
        },
        jni_exec_proactive_tick,
        jni_finalize_inbox_media,
    );
}

#[tokio::test]
async fn role_quiet_blocks_generation_and_racing_delivery() {
    use crate::proactive_engine::{commit_tick, set_quiet, TickCommit};
    let fixture = TempFixture::new("quiet");
    let store = Store::at(&fixture.0).unwrap();
    let card = CharacterCardDto {
        id: "quiet".into(),
        ..Default::default()
    };
    let now = ts_ms(2026, 12, 5, 23, 30);
    let active = set_role_proactive_enabled_internal(&store, &card.id, true, now, 480, 0).unwrap();
    let quiet = set_quiet(&store, &card.id, now + 3_600_000, true, now, 480).unwrap();
    let morning = ts_ms(2026, 12, 6, 8, 0);
    assert_eq!(
        compute_next_wake_at_ms(&quiet, None, true, now, 480, 0),
        Some(morning)
    );
    assert!(matches!(
        commit_tick(&store, &active, |_| -> crate::memory::DbResult<()> {
            panic!("stale delivery")
        })
        .unwrap(),
        TickCommit::Skipped(SkipReason::Quiet, _)
    ));
    let outcome = execute_proactive_tick_with_runner(&store, &card, now, 480, 0, |_, _| async {
        panic!("muted role called model")
    })
    .await;
    assert_eq!(outcome.skip_reason, "quiet");
    let resumed = set_quiet(&store, &card.id, 0, false, now, 480).unwrap();
    assert!(compute_next_wake_at_ms(&resumed, None, true, now, 480, 0).unwrap() < morning);
}

#[tokio::test]
async fn cold_chat_keeps_its_activity_when_daily_plan_arrives() {
    let fixture = TempFixture::new("chat_before_plan");
    let store = Store::at(&fixture.0).unwrap();
    let card = CharacterCardDto {
        id: "cold".into(),
        ..Default::default()
    };
    let now = ts_ms(2026, 12, 5, 19, 10);
    let cue = ScheduleMutationCue::from_directive("工作室|加班赶图|专注").unwrap();
    let (pending, _) = apply_reactive_replan(
        &store,
        &card,
        now,
        480,
        Some(&cue),
        PlanSource::ChatMutation,
        None,
    )
    .unwrap()
    .unwrap();
    assert_eq!(pending.generated_at_ms, 0);
    let ctx = RoleProactiveContext::default();
    let (done, live) =
        ensure_daily_plan_with_runner(&store, &card, &ctx, "晴", now, 480, |_, _| async {
            Err("offline".into())
        })
        .await
        .unwrap();
    assert_eq!(live.source, PlanSource::ChatMutation);
    assert!(done
        .slots
        .windows(2)
        .all(|p| p[0].end_minute == p[1].start_minute));
    let (cached, _) =
        ensure_daily_plan_with_runner(&store, &card, &ctx, "", now, 480, |_, _| async {
            panic!("double generation")
        })
        .await
        .unwrap();
    assert_eq!(cached.generated_at_ms, now);
    assert_eq!(cached.weather_summary, "晴");
}

#[test]
fn rescheduled_event_suppresses_the_old_checkin_only_after_the_update() {
    let fixture = TempFixture::new("rescheduled");
    let store = Store::at(&fixture.0).unwrap();
    seed_checkin(&store, "role", "old", "2026-12-04");
    seed_checkin(&store, "role", "new", "2026-12-08");
    store.write_with(|tx| {
        tx.execute_batch("UPDATE memories SET source_at_ms=50 WHERE note_id='new';
            INSERT INTO note_context(card_id,note_id,phase) VALUES('role','old','open'),('role','new','open');")?;
        Ok(())
    }).unwrap();
    let reserve = |at| {
        store
            .reserve_event_checkin("role", "2026-12-05", at)
            .unwrap()
    };
    let mut held = reserve(30).unwrap();
    assert!(held
        .prepare_delivery(&["面试怎么样？".to_owned()], true)
        .unwrap()
        .is_none());
    drop(held);
    assert!(reserve(60).is_none());
}

#[tokio::test]
async fn living_timeline_and_proactive_integrate_impression_and_dream_topics() {
    let fixture = TempFixture::new("phase3-ecosystem-lt");
    let store = Store::at(&fixture.0).unwrap();
    let card = CharacterCardDto {
        id: "eco_role".into(),
        name: "月".into(),
        ..Default::default()
    };
    let now = ts_ms(2026, 12, 24, 14, 0);
    let day = "2026-12-24";

    store.ensure_role(&card.id).unwrap();
    store
        .write_with(|tx| {
            tx.execute(
                "UPDATE role_memory SET impression='私密印象：对方最近加班很累', manual_impression=1 WHERE card_id=?1",
                [&card.id],
            )?;
            tx.execute(
                "INSERT INTO dream_topics(card_id,slug,title,summary,body,display_order,updated_at_ms)
                 VALUES(?1,'rest','好好休息','提醒早点睡别熬夜','详情',0,?2)",
                rusqlite::params![card.id, now],
            )?;
            tx.execute(
                "INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,importance,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,expires_on,source_scope,is_private)
                 VALUES(?1,'due_1',1,0,'meet','','下午复诊','下午复诊','复诊',4,?2,?2,?2,?3,?3,?3,'dm',0)",
                rusqlite::params![card.id, now - 10_000, day],
            )?;
            tx.execute(
                "INSERT INTO dream_topic_sources(card_id,slug,source_type,source_id,conversation_id)
                 VALUES(?1,'rest','note','due_1','')",
                [&card.id],
            )?;
            Ok(())
        })
        .unwrap();

    // Fast due-commitment check matches true due state.
    assert!(store.has_due_commitment_fast(&card.id, day, now).unwrap());

    // RoleProactiveContext loads L0 impression + compact L1 dream_topics.
    let role_ctx = store
        .role_context_for_proactive(&card.id, day, now, 6)
        .unwrap();
    assert!(role_ctx.impression.contains("加班很累"));
    assert!(!role_ctx.dream_topics.is_empty());

    // Daily plan built with private impression/dream_topics MUST keep group_scene = false!
    let mut captured_prompt = String::new();
    let (plan, _) = ensure_daily_plan_with_runner(
        &store,
        &card,
        &role_ctx,
        "晴",
        now,
        480,
        |_, user| {
            captured_prompt = user;
            async { Ok(r#"{"slots":[{"start":"00:00","end":"24:00","label":"全天","location":"家里","activity":"休息","mood":"温和","availability":"available","energy":"normal","tone":"neutral"}]}"#.into()) }
        },
    )
    .await
    .unwrap();
    assert!(captured_prompt.contains("长期印象摘要"));
    assert!(captured_prompt.contains("好好休息"));
    assert!(plan.slots.iter().all(|s| !s.group_scene));

    // Proactive Stage 1 skips immediately when disabled without invoking runner.
    let disabled = execute_proactive_tick_with_runner(&store, &card, now, 480, 1, |_, _| async {
        panic!("disabled role must skip in Stage 1")
    })
    .await;
    assert_eq!(disabled.action, ProactiveTickAction::Skip);
    assert_eq!(disabled.skip_reason, "disabled");

    // Stage 2 prompt includes dream_topics directory.
    let mut state = ProactiveRoleState::default_for(&card.id);
    state.enabled = true;
    save_proactive_state(&store, &state).unwrap();
    let mut stage2_user = String::new();
    let sent = execute_proactive_tick_with_runner(&store, &card, now, 480, 1, |_, user| {
        stage2_user = user;
        async { Ok("下午复诊记得带水呀".into()) }
    })
    .await;
    assert_eq!(sent.action, ProactiveTickAction::Sent);
    assert!(stage2_user.contains("近期沉淀的主题脉络"));
    assert!(stage2_user.contains("好好休息"));
}

#[test]
fn fallback_slots_have_no_ooc_and_tail_formats_naturally() {
    let fixture = TempFixture::new("fallback_natural_tail");
    let store = Store::at(&fixture.0).unwrap();
    let card = CharacterCardDto {
        id: "neutral_card".into(),
        name: "陈默".into(),
        character_setting: "话少冷静的建筑师。".into(),
        ..Default::default()
    };
    let forbidden = ["洗完澡", "窝在床边", "温柔黏人", "赖床刷会手机", "街区咖啡馆", "迷糊"];
    for (year, month, day) in [(2026, 12, 24), (2026, 12, 26)] {
        let now = ts_ms(year, month, day, 22, 15);
        let clock = resolve_local_clock(now, 480);
        let slots = fallback_slots_for_test(&card, &clock);
        assert_eq!(slots.len(), 5);
        assert_eq!(slots[0].start_minute, 0);
        assert_eq!(slots.last().unwrap().end_minute, 1440);
        assert!(!group_wake_awake(&slots[0]), "slot 0 must stay asleep-compatible");
        for slot in &slots {
            for bad in forbidden {
                assert!(
                    !slot.activity.contains(bad) && !slot.mood.contains(bad) && !slot.location.contains(bad),
                    "OOC marker {bad} leaked into fallback slot: {slot:?}"
                );
            }
        }
        let normal_cue = ScheduleMutationCue::from_directive("家里|整理录音|平静|available|normal|neutral").unwrap();
        let (plan_normal, live_normal) = apply_reactive_replan(
            &store,
            &card,
            now,
            480,
            Some(&normal_cue),
            PlanSource::DailyPlan,
            None,
        )
        .unwrap()
        .unwrap();
        let tail_normal = format_live_timeline_tail(now, 480, false, &plan_normal, &live_normal);
        assert!(tail_normal.contains("在家里整理录音，状态平静（有空）"));
        assert!(!tail_normal.contains("｜") && !tail_normal.contains("精力"));

        let low_cue = ScheduleMutationCue::from_directive("家里|整理录音|平静|available|low|neutral").unwrap();
        let (plan_low, live_low) = apply_reactive_replan(
            &store,
            &card,
            now + 60_000,
            480,
            Some(&low_cue),
            PlanSource::DailyPlan,
            None,
        )
        .unwrap()
        .unwrap();
        let tail_low = format_live_timeline_tail(now + 60_000, 480, false, &plan_low, &live_low);
        assert!(tail_low.contains("精力偏低"));
    }
}

#[test]
fn observer_aftereffect_respects_chat_mutation_priority_and_group_isolation() {
    let fixture = TempFixture::new("observer_aftereffect");
    let store = Store::at(&fixture.0).unwrap();
    let card = CharacterCardDto {
        id: "obs_card".into(),
        name: "阿宁".into(),
        ..Default::default()
    };
    let t0 = ts_ms(2026, 12, 24, 15, 0);

    // Cold role with no live state yet returns Ok(false).
    assert!(!store
        .write_with(|tx| record_observer_aftereffect(tx, &card.id, "有点开心", MoodTone::Excited, t0))
        .unwrap());

    // Seed a normal DailyPlan/StaticRoutine live state.
    let cue = ScheduleMutationCue::from_directive("工作室|画稿|专注|available|normal|neutral").unwrap();
    apply_reactive_replan(&store, &card, t0, 480, Some(&cue), PlanSource::DailyPlan, None)
        .unwrap()
        .unwrap();

    // Blank/control mood ignored.
    assert!(!store
        .write_with(|tx| record_observer_aftereffect(tx, &card.id, "   ", MoodTone::Upset, t0 + 1000))
        .unwrap());

    // Observer aftereffect writes 2h TTL mood without changing activity/location, and stays invisible to group_wake_live.
    let t_obs = t0 + 60_000;
    assert!(store
        .write_with(|tx| record_observer_aftereffect(tx, &card.id, "有点委屈", MoodTone::Upset, t_obs))
        .unwrap());
    let live = load_live_state(&store, &card.id).unwrap().unwrap();
    assert_eq!(live.location, "工作室");
    assert_eq!(live.activity, "画稿");
    assert!(live.mood_at(t_obs + 5 * 60_000).contains("有点委屈"));
    assert_eq!(live.condition_at(t_obs + 5 * 60_000).tone, MoodTone::Upset);
    assert_eq!(live.emotion_strength(t_obs + 120 * 60_000), 0);

    let group_live = store
        .read_with(|db| {
            let plan = group_wake_plan(db, &card, t_obs + 5 * 60_000, 480)?;
            group_wake_live(db, &card, &plan, t_obs + 5 * 60_000, 480)
        })
        .unwrap();
    assert!(!group_live.mood_at(t_obs + 5 * 60_000).contains("有点委屈"));
    assert_eq!(group_live.condition_at(t_obs + 5 * 60_000).tone, MoodTone::Neutral);

    // Older delayed observation cannot overwrite newer observation.
    assert!(!store
        .write_with(|tx| record_observer_aftereffect(tx, &card.id, "旧情绪", MoodTone::Excited, t_obs - 5_000))
        .unwrap());
    assert!(load_live_state(&store, &card.id)
        .unwrap()
        .unwrap()
        .mood_at(t_obs + 60_000)
        .contains("有点委屈"));

    // Newer explicit ChatMutation overrides and blocks observer aftereffect while active.
    let t_mut = t_obs + 120_000;
    let mut_cue = ScheduleMutationCue::from_directive("书店|挑书|轻松|available|normal|excited").unwrap();
    apply_reactive_replan(&store, &card, t_mut, 480, Some(&mut_cue), PlanSource::ChatMutation, None)
        .unwrap()
        .unwrap();
    assert!(!store
        .write_with(|tx| record_observer_aftereffect(tx, &card.id, "晚到的观察", MoodTone::Upset, t_mut + 60_000))
        .unwrap());
    assert!(load_live_state(&store, &card.id)
        .unwrap()
        .unwrap()
        .mood_at(t_mut + 60_000)
        .contains("轻松"));
    assert!(!store
        .write_with(|tx| record_observer_aftereffect(tx, &card.id, "更早的观察", MoodTone::Upset, t_mut - 10_000))
        .unwrap());

    // After the ChatMutation aftereffect expires (90m for Excited), a fresh observation succeeds.
    let t_later = t_mut + 95 * 60_000;
    assert!(store
        .write_with(|tx| record_observer_aftereffect(tx, &card.id, "平静下来", MoodTone::Reflective, t_later))
        .unwrap());
    assert!(load_live_state(&store, &card.id)
        .unwrap()
        .unwrap()
        .mood_at(t_later + 60_000)
        .contains("平静下来"));
}

#[test]
fn proactive_stage2_prompt_uses_relationship_start_and_unified_pronouns() {
    let fixture = TempFixture::new("proactive_pronouns");
    let store = Store::at(&fixture.0).unwrap();
    let card = CharacterCardDto {
        id: "pro_pronoun".into(),
        name: "苏晚".into(),
        relationship_baseline: "老朋友，偶尔斗嘴。".into(),
        ..Default::default()
    };
    let now = ts_ms(2026, 12, 24, 20, 0);
    let cue = ScheduleMutationCue::from_directive("家里|看电影|轻松|available|normal|neutral").unwrap();
    let (plan, live) = apply_reactive_replan(
        &store,
        &card,
        now,
        480,
        Some(&cue),
        PlanSource::DailyPlan,
        None,
    )
    .unwrap()
    .unwrap();
    let ctx = RoleProactiveContext {
        conversation_id: Some("c1".into()),
        impression: "挺熟".into(),
        recent_turns: vec![StoredChatTurn {
            is_user: true,
            content: "刚到家".into(),
            sent_at_ms: now - 3600_000,
        }],
        ..Default::default()
    };
    let state = ProactiveRoleState::default_for(&card.id);
    let (system, user) = build_stage2_prompt_for_test(
        &card,
        &ctx,
        &state,
        &[(false, "早点歇着".into(), now - 3500_000)],
        &plan,
        &live,
        now,
        480,
    );
    assert!(system.contains("<relationship_start>老朋友，偶尔斗嘴。</relationship_start>"));
    assert!(user.contains("距对方上次发言：1小时"));
    assert!(user.contains("对方：刚到家"));
    assert!(user.contains("你：早点歇着"));
    assert!(!user.contains("用户：") && !user.contains("\n我：") && !user.contains("距用户上次发言"));
}

#[test]
fn daily_plan_prompt_has_no_escaped_newline_and_normalizes_english_mood_labels() {
    let fixture = TempFixture::new("daily_plan_mood_norm");
    let store = Store::at(&fixture.0).unwrap();
    let card = CharacterCardDto {
        id: "mood_norm".into(),
        name: "林舟".into(),
        ..Default::default()
    };
    let now = ts_ms(2026, 12, 25, 14, 0);
    let clock = resolve_local_clock(now, 480);
    let (system, _) = build_daily_plan_prompt_for_test(
        &card,
        &RoleProactiveContext::default(),
        &clock,
        "杭州 11.2℃（未来24小时 8.5~12.1℃，无明显降水）",
        480,
    );
    assert!(!system.contains(r"\n"), "system prompt must not contain literal \\n");
    assert!(system.contains("简短中文情绪"));
    assert!(system.contains("禁止写 normal/neutral"));

    let bad_cue = ScheduleMutationCue::from_directive("家里|歇着|normal|available|low|neutral").unwrap();
    let (plan, live) = apply_reactive_replan(
        &store,
        &card,
        now,
        480,
        Some(&bad_cue),
        PlanSource::DailyPlan,
        None,
    )
    .unwrap()
    .unwrap();
    let tail = format_live_timeline_tail(now, 480, false, &plan, &live);
    assert!(tail.contains("状态平稳（有空，精力偏低）"), "got: {tail}");
    assert!(!tail.contains("normal"));
}
