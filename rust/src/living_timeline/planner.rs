use std::future::Future;

use serde::Deserialize;
use serde_json::Value;

use super::{
    advance_live_state_0token, advance_plan, merge_slot_with_priority, overlay_slot,
    persona_is_current, read_live, read_plan, resolve_local_clock, write_plan, Availability,
    CharacterCondition, DailyPlan, Energy, LiveCharacterState, LocalClock, NightChat, PlanSource,
    TimelineSlot,
};
use crate::api::provider_config::CharacterCardDto;
use crate::api::web_search::quick_city_weather;
use crate::memory::{ProactiveMemorySummary, RoleProactiveContext, Store};

pub(super) fn normalize_mood_label(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "" => "平和".into(),
        "normal" | "available" => "平稳".into(),
        "neutral" | "calm" => "平静".into(),
        "relaxed" => "放松".into(),
        "excited" | "happy" => "开心".into(),
        "reflective" => "若有所思".into(),
        "upset" => "有些低落".into(),
        "tired" => "有点累".into(),
        "sleepy" | "drowsy" => "犯困".into(),
        "busy" => "专注".into(),
        _ => trimmed.chars().take(30).collect(),
    }
}

// A DM, a proactive tick and a group wake can all encounter the same cold day.
// Serialize only their cold generation and recheck SQLite once inside the gate.
fn plan_gate(card: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    use std::{
        collections::HashMap,
        sync::{Arc, LazyLock, Mutex, Weak},
    };
    type Gates = HashMap<String, Weak<tokio::sync::Mutex<()>>>;
    static GATES: LazyLock<Mutex<Gates>> = LazyLock::new(Mutex::default);
    let mut gates = GATES.lock().expect("plan gates");
    gates.retain(|_, gate| gate.strong_count() != 0);
    if let Some(gate) = gates.get(card).and_then(Weak::upgrade) {
        return gate;
    }
    let gate = Arc::new(tokio::sync::Mutex::new(()));
    gates.insert(card.into(), Arc::downgrade(&gate));
    gate
}

// Chat may establish a local activity before the daily model job runs. It
// controls the affected slots but is not a completed plan for the whole day.
fn completed_plan(
    store: &Store,
    id: &str,
    at: i64,
    offset: i32,
) -> Result<Option<(DailyPlan, LiveCharacterState)>, String> {
    Ok(advance_live_state_0token(store, id, at, offset)?
        .filter(|(plan, _)| plan.generated_at_ms != 0))
}

/// Ensures today's L2 Daily Plan & Live State exist for `card_id` (lazy generation:
/// at most 1 lightweight LLM call/day/role; subsequent calls use 0-Token local progression).
pub(crate) async fn ensure_daily_plan_and_live_state(
    store: &Store,
    card: &CharacterCardDto,
    now_ms: i64,
    offset_minutes: i32,
) -> Result<(DailyPlan, LiveCharacterState), String> {
    let clock = resolve_local_clock(now_ms, offset_minutes);
    if let Some((plan, live)) = completed_plan(store, &card.id, now_ms, offset_minutes)? {
        return Ok((plan, live));
    }

    let _generation = plan_gate(&card.id).lock_owned().await;
    if let Some(cached) = completed_plan(store, &card.id, now_ms, offset_minutes)? {
        return Ok(cached);
    }
    if !store
        .read_with(|db| persona_is_current(db, card))
        .map_err(|e| e.to_string())?
    {
        return Err("角色卡已更新".into());
    }
    let role_ctx = store
        .role_context_for_proactive(&card.id, &clock.local_date, now_ms, 8)
        .map_err(|e| e.to_string())?;
    let weather_hint = if !card.scene.trim().is_empty() {
        card.scene.as_str()
    } else {
        card.character_setting.as_str()
    };
    let weather = quick_city_weather(weather_hint).await.unwrap_or_default();
    let card_id = card.id.clone();

    ensure_daily_plan_with_runner(
        store,
        card,
        &role_ctx,
        &weather,
        now_ms,
        offset_minutes,
        |system, user| async move {
            crate::api::chat_completion::complete_plain_prompt(
                Some(&card_id),
                None,
                &system,
                &user,
                1500,
                0.4,
            )
            .await
            .map(|(text, _)| text)
            .map_err(|(err, _)| err)
        },
    )
    .await
}

pub(crate) async fn ensure_daily_plan_with_runner<F, Fut>(
    store: &Store,
    card: &CharacterCardDto,
    role_ctx: &RoleProactiveContext,
    weather_summary: &str,
    now_ms: i64,
    offset_minutes: i32,
    runner: F,
) -> Result<(DailyPlan, LiveCharacterState), String>
where
    F: FnOnce(String, String) -> Fut,
    Fut: Future<Output = Result<String, String>>,
{
    let clock = resolve_local_clock(now_ms, offset_minutes);
    if let Some((plan, live)) = completed_plan(store, &card.id, now_ms, offset_minutes)? {
        return Ok((plan, live));
    }

    let night_chat = store
        .read_with(|conn| Ok(read_live(conn, &card.id)?.and_then(|live| live.context.night_chat)))
        .map_err(|e| e.to_string())?;
    let night_chat = night_chat.as_ref().filter(|chat| {
        chat.recovery(&clock.local_date, now_ms, offset_minutes)
            .is_some()
    });
    let (system, user) = build_daily_plan_prompt(
        card,
        role_ctx,
        &clock,
        weather_summary,
        night_chat,
        offset_minutes,
    );
    let mut slots = match runner(system, user).await {
        Ok(raw) => match parse_slots_from_llm(&raw, PlanSource::DailyPlan) {
            Some(parsed) => parsed,
            None => {
                eprintln!(
                    "[living_timeline] daily plan parse failed or truncated (len={}); using fallback slots",
                    raw.len()
                );
                fallback_slots(card, &clock)
            }
        },
        Err(err) => {
            eprintln!("[living_timeline] daily plan request failed ({err}); using fallback slots");
            fallback_slots(card, &clock)
        }
    };
    if role_ctx.memories.is_empty()
        && role_ctx.continuity.self_events.is_empty()
        && role_ctx.impression.trim().is_empty()
        && role_ctx.dream_topics.is_empty()
        && night_chat.is_none()
    {
        for slot in &mut slots {
            slot.group_scene = true;
        }
    }
    apply_memory_plan_commitments(&mut slots, &role_ctx.memories, &clock.local_date);

    let plan = DailyPlan {
        card_id: card.id.clone(),
        local_date: clock.local_date.clone(),
        weekday_label: clock.weekday_label.clone(),
        weather_summary: weather_summary.to_owned(),
        slots,
        generated_at_ms: now_ms,
    };
    store
        .write_with(|tx| {
            if !persona_is_current(tx, card)? {
                return Err("角色卡已更新".into());
            }
            let mut plan = plan;
            if let Some(existing) = read_plan(tx, &card.id, &clock.local_date)? {
                if existing.generated_at_ms != 0 {
                    return advance_plan(tx, existing, &clock, now_ms, offset_minutes);
                }
                for local in existing
                    .slots
                    .into_iter()
                    .filter(|s| s.source >= PlanSource::MemoryPlan)
                {
                    overlay_slot(&mut plan.slots, local);
                }
            }
            write_plan(tx, &plan)?;
            advance_plan(tx, plan, &clock, now_ms, offset_minutes)
        })
        .map_err(|e| e.to_string())
}

#[cfg(test)]
pub(crate) fn build_daily_plan_prompt_for_test(
    card: &CharacterCardDto,
    role_ctx: &RoleProactiveContext,
    clock: &LocalClock,
    weather_summary: &str,
    offset_minutes: i32,
) -> (String, String) {
    build_daily_plan_prompt(card, role_ctx, clock, weather_summary, None, offset_minutes)
}

fn build_daily_plan_prompt(
    card: &CharacterCardDto,
    role_ctx: &RoleProactiveContext,
    clock: &LocalClock,
    weather_summary: &str,
    night_chat: Option<&NightChat>,
    offset_minutes: i32,
) -> (String, String) {
    let system = "你负责为角色规划今天的弹性生活时间线（4~6个粗粒度自然时段，覆盖00:00到24:00）。\n\
请严格只输出一个 JSON 对象：{\"slots\":[{\"start\":\"HH:MM\",\"end\":\"HH:MM\",\"label\":\"时段名\",\"location\":\"地点\",\"activity\":\"在做什么\",\"mood\":\"简短中文情绪，如松弛、专注、有点困\",\"availability\":\"available\",\"energy\":\"normal\",\"tone\":\"neutral\"}]}。\n\
要求：\n\
1. 必须贴合角色的性格、生活场景（L1）以及今天是工作日还是周末。\n\
2. 只把角色自己或双方今天的安排融入作息；对方个人的行程不是角色的行程。\n\
3. 4~6个自然大时段即可（如清晨/上午/午后/傍晚/夜间），不要细碎流水账，不要解释或输出 Markdown 代码块。\n\
4. mood 字段只写简短自然的中文情绪词（禁止写 normal/neutral 等英文枚举）；忙闲 availability（available/distracted/busy）、精力 energy（low/normal/high）和情绪走向 tone（neutral/excited/reflective/upset）单独填写。睡着、刚醒或明显疲惫时 energy 为 low。".to_string();

    let mut lines = vec![
        format!("角色名：{}", card.name.trim()),
        format!(
            "日期：{}（{}，{}）",
            clock.local_date,
            clock.weekday_label,
            if clock.is_weekend {
                "周末"
            } else {
                "工作日"
            }
        ),
    ];
    if !card.description.trim().is_empty() {
        lines.push(format!("角色简介：{}", card.description.trim()));
    }
    if !card.scene.trim().is_empty() {
        lines.push(format!("生活场景与作息：\n{}", card.scene.trim()));
    } else if !card.character_setting.trim().is_empty() {
        let brief: String = card.character_setting.trim().chars().take(360).collect();
        lines.push(format!("核心人设：{brief}"));
    }
    if !weather_summary.trim().is_empty() {
        lines.push(format!("今日天气参考：{}", weather_summary.trim()));
    }
    if let Some(chat) = night_chat {
        let ended = resolve_local_clock(chat.ended_at_ms, offset_minutes);
        lines.push(format!(
            "昨夜到 {} {} 才聊完，收尾心情：{}，精力：{}。早晨安排相应的补觉、晚起或慢慢清醒，保留已有约定。",
            ended.local_date, ended.hhmm, chat.mood,
            match chat.condition.energy {
                Energy::Low => "疲惫",
                Energy::Normal => "平常",
                Energy::High => "还很精神",
            },
        ));
    }
    if !role_ctx.impression.trim().is_empty() {
        let brief_imp: String = role_ctx.impression.trim().chars().take(180).collect();
        lines.push(format!("长期印象摘要（私密，仅影响节奏与心境）：{brief_imp}"));
    }
    if !role_ctx.dream_topics.is_empty() {
        lines.push(format!(
            "近期沉淀主题脉络：\n{}",
            role_ctx.dream_topics.join("\n")
        ));
    }
    if !role_ctx.memories.is_empty() {
        lines.push(format!("相关记忆与约定：\n{}", role_ctx.memory_lines(6)));
    }
    let ongoing = &role_ctx.continuity.self_events;
    if !ongoing.is_empty() {
        lines.push(format!(
            "延续自己的生活，计划不是已发生的事：\n{}",
            ongoing.join("\n")
        ));
    }
    (system, lines.join("\n"))
}

pub(crate) fn parse_hhmm(raw: &str) -> Option<u16> {
    let trimmed = raw.trim();
    if trimmed == "24:00" {
        return Some(1440);
    }
    let (h, m) = trimmed.split_once(':')?;
    let hour: u16 = h.trim().parse().ok()?;
    let min: u16 = m.trim().parse().ok()?;
    if hour < 24 && min < 60 {
        Some(hour * 60 + min)
    } else {
        None
    }
}

pub(crate) fn parse_slots_from_llm(raw: &str, source: PlanSource) -> Option<Vec<TimelineSlot>> {
    let cleaned = crate::api::provider_config::strip_thinking_blocks(raw);
    let start_idx = cleaned.find('{')?;
    let end_idx = cleaned.rfind('}')?;
    if end_idx <= start_idx {
        return None;
    }
    let json_slice = &cleaned[start_idx..=end_idx];
    let val: Value = serde_json::from_str(json_slice).ok()?;
    let arr = val.get("slots")?.as_array()?;
    let mut slots = Vec::with_capacity(arr.len());
    for item in arr.iter().take(6) {
        let start = item
            .get("start")
            .and_then(Value::as_str)
            .and_then(parse_hhmm)
            .or_else(|| {
                item.get("start_minute")
                    .and_then(Value::as_u64)
                    .map(|v| (v as u16).min(1439))
            })?;
        let end = item
            .get("end")
            .and_then(Value::as_str)
            .and_then(parse_hhmm)
            .or_else(|| {
                item.get("end_minute")
                    .and_then(Value::as_u64)
                    .map(|v| (v as u16).min(1440))
            })?;
        if end <= start {
            continue;
        }
        let label = item
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("日常")
            .trim()
            .chars()
            .take(24)
            .collect::<String>();
        let location = item
            .get("location")
            .and_then(Value::as_str)
            .unwrap_or("住处")
            .trim()
            .chars()
            .take(40)
            .collect::<String>();
        let activity = item
            .get("activity")
            .and_then(Value::as_str)
            .unwrap_or("日常安排")
            .trim()
            .chars()
            .take(80)
            .collect::<String>();
        let mood = normalize_mood_label(
            item.get("mood").and_then(Value::as_str).unwrap_or("平和自然"),
        );
        slots.push(TimelineSlot {
            start_minute: start,
            end_minute: end,
            label: if label.is_empty() {
                "日常".into()
            } else {
                label
            },
            location: if location.is_empty() {
                "住处".into()
            } else {
                location
            },
            activity: if activity.is_empty() {
                "日常安排".into()
            } else {
                activity
            },
            mood: if mood.is_empty() {
                "平和".into()
            } else {
                mood
            },
            condition: CharacterCondition::deserialize(item).unwrap_or_default(),
            source,
            group_scene: false,
        });
    }
    if slots.is_empty() {
        return None;
    }
    normalize_slots(&mut slots);
    Some(slots)
}

/// Ensures contiguous, sorted, non-overlapping coverage of `[0, 1440)` with 4..=6 slots.
pub(crate) fn normalize_slots(slots: &mut Vec<TimelineSlot>) {
    if slots.is_empty() {
        return;
    }
    slots.sort_by_key(|s| (s.start_minute, s.end_minute));
    // Clamp bounds and eliminate overlaps sequentially.
    let mut cursor = 0u16;
    let mut cleaned = Vec::with_capacity(slots.len());
    for mut s in slots.drain(..) {
        let end = s.end_minute.min(1440);
        if cursor >= 1440 || end <= cursor {
            continue;
        }
        s.start_minute = cursor;
        s.end_minute = end;
        cursor = end;
        cleaned.push(s);
    }
    if cleaned.is_empty() {
        return;
    }
    cleaned[0].start_minute = 0;
    if let Some(last) = cleaned.last_mut() {
        last.end_minute = 1440;
    }
    *slots = cleaned;
}

#[cfg(test)]
pub(crate) fn fallback_slots_for_test(
    card: &CharacterCardDto,
    clock: &LocalClock,
) -> Vec<TimelineSlot> {
    fallback_slots(card, clock)
}

pub(super) fn fallback_slots(card: &CharacterCardDto, clock: &LocalClock) -> Vec<TimelineSlot> {
    let has_scene = !card.scene.trim().is_empty();
    let home = if has_scene && card.scene.contains("公寓") {
        "公寓"
    } else {
        "家里"
    };
    let morning_act = if clock.is_weekend {
        "睡到自然醒，慢慢开启周末"
    } else {
        "洗漱吃早饭，准备开始今天的事"
    };
    let afternoon_loc = if clock.is_weekend {
        "常去的地方或住处"
    } else if has_scene {
        "日常工作/活动区"
    } else {
        "平时常待的地方"
    };
    let afternoon_act = if clock.is_weekend {
        "处理个人兴趣或出门转转"
    } else {
        "处理日常正事，偶尔抽空歇一会儿"
    };
    vec![
        TimelineSlot {
            start_minute: 0,
            end_minute: 450, // 07:30
            label: "深夜清晨".into(),
            location: home.into(),
            activity: "夜深休息，或安静待着".into(),
            mood: "安静平稳".into(),
            condition: CharacterCondition {
                energy: Energy::Low,
                ..Default::default()
            },
            source: PlanSource::StaticRoutine,
            group_scene: true,
        },
        TimelineSlot {
            start_minute: 450,
            end_minute: 720, // 12:00
            label: "上午".into(),
            location: home.into(),
            activity: morning_act.into(),
            mood: "清醒平稳".into(),
            condition: CharacterCondition::default(),
            source: PlanSource::StaticRoutine,
            group_scene: true,
        },
        TimelineSlot {
            start_minute: 720,
            end_minute: 1050, // 17:30
            label: "午后".into(),
            location: afternoon_loc.into(),
            activity: afternoon_act.into(),
            mood: if clock.is_weekend {
                "轻松".into()
            } else {
                "专注".into()
            },
            condition: CharacterCondition {
                availability: if clock.is_weekend {
                    Availability::Available
                } else {
                    Availability::Busy
                },
                ..Default::default()
            },
            source: PlanSource::StaticRoutine,
            group_scene: true,
        },
        TimelineSlot {
            start_minute: 1050,
            end_minute: 1290, // 21:30
            label: "傍晚".into(),
            location: home.into(),
            activity: "吃晚饭、收拾收尾或做点自己的事".into(),
            mood: "平静松弛".into(),
            condition: CharacterCondition::default(),
            source: PlanSource::StaticRoutine,
            group_scene: true,
        },
        TimelineSlot {
            start_minute: 1290,
            end_minute: 1440, // 24:00
            label: "夜间".into(),
            location: home.into(),
            activity: "结束一天的事，休息或随手看看消息".into(),
            mood: "平静放松".into(),
            condition: CharacterCondition::default(),
            source: PlanSource::StaticRoutine,
            group_scene: true,
        },
    ]
}

fn apply_memory_plan_commitments(
    slots: &mut [TimelineSlot],
    memories: &[ProactiveMemorySummary],
    today: &str,
) {
    let due_commitment = memories.iter().find(|m| m.kind == 1 && m.due_on(today));
    let Some(mem) = due_commitment else {
        return;
    };
    let target_idx = if mem.content.contains("早") || mem.content.contains("上午") {
        1
    } else if mem.content.contains("晚") || mem.content.contains("夜") {
        3.min(slots.len().saturating_sub(1))
    } else {
        2.min(slots.len().saturating_sub(1))
    };
    if let Some(existing) = slots.get(target_idx).cloned() {
        let summary: String = mem.content.chars().take(42).collect();
        let candidate = TimelineSlot {
            activity: format!("记挂着约定：{summary}"),
            source: PlanSource::MemoryPlan,
            group_scene: false,
            ..existing.clone()
        };
        slots[target_idx] = merge_slot_with_priority(&existing, candidate);
    }
}
