use std::future::Future;

use chrono::{Datelike, FixedOffset, TimeZone, Utc, Weekday};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::provider_config::CharacterCardDto;
use crate::api::web_search::quick_city_weather;
use crate::memory::{ProactiveMemorySummary, RoleProactiveContext, Store};

/// Priority order for schedule slots:
/// `ChatMutation (4) > MemoryPlan (3) > DailyPlan (2) > StaticRoutine (1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PlanSource {
    StaticRoutine = 1,
    DailyPlan = 2,
    MemoryPlan = 3,
    ChatMutation = 4,
}

impl Default for PlanSource {
    fn default() -> Self {
        Self::DailyPlan
    }
}

impl PlanSource {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::StaticRoutine => "static_routine",
            Self::DailyPlan => "daily_plan",
            Self::MemoryPlan => "memory_plan",
            Self::ChatMutation => "chat_mutation",
        }
    }

    pub(crate) fn from_str(raw: &str) -> Self {
        match raw.trim() {
            "static_routine" => Self::StaticRoutine,
            "memory_plan" => Self::MemoryPlan,
            "chat_mutation" => Self::ChatMutation,
            _ => Self::DailyPlan,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TimelineSlot {
    pub start_minute: u16,
    pub end_minute: u16,
    pub label: String,
    pub location: String,
    pub activity: String,
    pub mood: String,
    #[serde(default)]
    pub source: PlanSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DailyPlan {
    pub card_id: String,
    pub local_date: String,
    pub weekday_label: String,
    pub weather_summary: String,
    pub slots: Vec<TimelineSlot>,
    pub generated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiveCharacterState {
    pub card_id: String,
    pub local_date: String,
    pub location: String,
    pub activity: String,
    pub mood: String,
    pub slot_index: usize,
    pub source: PlanSource,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalClock {
    pub local_date: String,
    pub minute_of_day: u16,
    pub is_weekend: bool,
    pub weekday_label: String,
    pub hhmm: String,
}

pub(crate) fn resolve_local_clock(now_ms: i64, offset_minutes: i32) -> LocalClock {
    let clamped_offset = offset_minutes.clamp(-12 * 60, 14 * 60);
    let offset = FixedOffset::east_opt(clamped_offset * 60)
        .unwrap_or_else(|| FixedOffset::east_opt(8 * 3600).unwrap());
    let utc = Utc
        .timestamp_millis_opt(now_ms)
        .single()
        .or_else(|| Utc.timestamp_millis_opt(crate::memory::now_ms()).single())
        .unwrap_or_default();
    let local = utc.with_timezone(&offset);
    let weekday = local.weekday();
    let is_weekend = matches!(weekday, Weekday::Sat | Weekday::Sun);
    let weekday_label = match weekday {
        Weekday::Mon => "周一",
        Weekday::Tue => "周二",
        Weekday::Wed => "周三",
        Weekday::Thu => "周四",
        Weekday::Fri => "周五",
        Weekday::Sat => "周六",
        Weekday::Sun => "周日",
    }
    .to_string();
    let hour = local.format("%H").to_string().parse::<u16>().unwrap_or(0);
    let minute = local.format("%M").to_string().parse::<u16>().unwrap_or(0);
    LocalClock {
        local_date: local.date_naive().to_string(),
        minute_of_day: (hour * 60 + minute).min(1439),
        is_weekend,
        weekday_label,
        hhmm: local.format("%H:%M").to_string(),
    }
}

/// Merges a candidate slot into an existing slot respecting `PlanSource` priority:
/// `ChatMutation > MemoryPlan > DailyPlan > StaticRoutine`.
pub(crate) fn merge_slot_with_priority(
    existing: &TimelineSlot,
    candidate: TimelineSlot,
) -> TimelineSlot {
    if candidate.source >= existing.source {
        candidate
    } else {
        existing.clone()
    }
}

pub(crate) fn find_slot_index(slots: &[TimelineSlot], minute_of_day: u16) -> usize {
    if slots.is_empty() {
        return 0;
    }
    slots
        .iter()
        .position(|s| minute_of_day >= s.start_minute && minute_of_day < s.end_minute)
        .unwrap_or(slots.len().saturating_sub(1))
}

pub(crate) fn load_daily_plan(
    store: &Store,
    card_id: &str,
    local_date: &str,
) -> Result<Option<DailyPlan>, String> {
    store
        .read_with(|conn| {
            let row = conn
                .prepare_cached(
                    "SELECT weekday_label, weather_summary, slots_json, generated_at_ms
                     FROM character_daily_plans WHERE card_id=?1 AND local_date=?2",
                )?
                .query_row(params![card_id, local_date], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                })
                .optional()?;
            let Some((weekday_label, weather_summary, slots_json, generated_at_ms)) = row else {
                return Ok(None);
            };
            let slots: Vec<TimelineSlot> = serde_json::from_str(&slots_json).unwrap_or_default();
            if slots.is_empty() {
                return Ok(None);
            }
            Ok(Some(DailyPlan {
                card_id: card_id.to_owned(),
                local_date: local_date.to_owned(),
                weekday_label,
                weather_summary,
                slots,
                generated_at_ms,
            }))
        })
        .map_err(|e| e.to_string())
}

pub(crate) fn load_live_state(
    store: &Store,
    card_id: &str,
) -> Result<Option<LiveCharacterState>, String> {
    store
        .read_with(|conn| {
            conn.prepare_cached(
                "SELECT local_date, location, activity, mood, slot_index, source, updated_at_ms
                 FROM character_live_states WHERE card_id=?1",
            )?
            .query_row([card_id], |r| {
                Ok(LiveCharacterState {
                    card_id: card_id.to_owned(),
                    local_date: r.get(0)?,
                    location: r.get(1)?,
                    activity: r.get(2)?,
                    mood: r.get(3)?,
                    slot_index: r.get::<_, i64>(4)?.max(0) as usize,
                    source: PlanSource::from_str(&r.get::<_, String>(5)?),
                    updated_at_ms: r.get(6)?,
                })
            })
            .optional()
            .map_err(Into::into)
        })
        .map_err(|e| e.to_string())
}

fn save_daily_plan_and_state(
    store: &Store,
    plan: &DailyPlan,
    minute_of_day: u16,
    now_ms: i64,
    overwrite_existing: bool,
) -> Result<LiveCharacterState, String> {
    let slots_json = serde_json::to_string(&plan.slots).map_err(|e| e.to_string())?;
    let idx = find_slot_index(&plan.slots, minute_of_day);
    let slot = &plan.slots[idx];
    let live = LiveCharacterState {
        card_id: plan.card_id.clone(),
        local_date: plan.local_date.clone(),
        location: slot.location.clone(),
        activity: slot.activity.clone(),
        mood: slot.mood.clone(),
        slot_index: idx,
        source: slot.source,
        updated_at_ms: now_ms,
    };
    store
        .write_with(|tx| {
            if overwrite_existing {
                tx.execute(
                    "INSERT INTO character_daily_plans(card_id, local_date, weekday_label, weather_summary, slots_json, generated_at_ms)
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(card_id, local_date) DO UPDATE SET
                       weekday_label=excluded.weekday_label,
                       weather_summary=CASE WHEN excluded.weather_summary<>'' THEN excluded.weather_summary ELSE character_daily_plans.weather_summary END,
                       slots_json=excluded.slots_json,
                       generated_at_ms=excluded.generated_at_ms",
                    params![
                        plan.card_id,
                        plan.local_date,
                        plan.weekday_label,
                        plan.weather_summary,
                        slots_json,
                        plan.generated_at_ms
                    ],
                )?;
            } else {
                tx.execute(
                    "INSERT OR IGNORE INTO character_daily_plans(card_id, local_date, weekday_label, weather_summary, slots_json, generated_at_ms)
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        plan.card_id,
                        plan.local_date,
                        plan.weekday_label,
                        plan.weather_summary,
                        slots_json,
                        plan.generated_at_ms
                    ],
                )?;
            }
            tx.execute(
                "INSERT INTO character_live_states(card_id, local_date, location, activity, mood, slot_index, source, updated_at_ms)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(card_id) DO UPDATE SET
                   local_date=excluded.local_date,
                   location=excluded.location,
                   activity=excluded.activity,
                   mood=excluded.mood,
                   slot_index=excluded.slot_index,
                   source=excluded.source,
                   updated_at_ms=excluded.updated_at_ms",
                params![
                    live.card_id,
                    live.local_date,
                    live.location,
                    live.activity,
                    live.mood,
                    live.slot_index as i64,
                    live.source.as_str(),
                    live.updated_at_ms
                ],
            )?;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    Ok(live)
}

/// 0-Token local progression through today's generated slots as the clock advances.
pub(crate) fn advance_live_state_0token(
    store: &Store,
    card_id: &str,
    now_ms: i64,
    offset_minutes: i32,
) -> Result<Option<(DailyPlan, LiveCharacterState)>, String> {
    let clock = resolve_local_clock(now_ms, offset_minutes);
    let Some(plan) = load_daily_plan(store, card_id, &clock.local_date)? else {
        return Ok(None);
    };
    let idx = find_slot_index(&plan.slots, clock.minute_of_day);
    let slot = &plan.slots[idx];
    let existing = load_live_state(store, card_id)?;
    if let Some(prev) = existing {
        if prev.local_date == clock.local_date
            && prev.slot_index == idx
            && prev.location == slot.location
            && prev.activity == slot.activity
            && prev.mood == slot.mood
        {
            return Ok(Some((plan, prev)));
        }
    }
    let live = LiveCharacterState {
        card_id: card_id.to_owned(),
        local_date: clock.local_date,
        location: slot.location.clone(),
        activity: slot.activity.clone(),
        mood: slot.mood.clone(),
        slot_index: idx,
        source: slot.source,
        updated_at_ms: now_ms,
    };
    store
        .write_with(|tx| {
            tx.execute(
                "INSERT INTO character_live_states(card_id, local_date, location, activity, mood, slot_index, source, updated_at_ms)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(card_id) DO UPDATE SET
                   local_date=excluded.local_date,
                   location=excluded.location,
                   activity=excluded.activity,
                   mood=excluded.mood,
                   slot_index=excluded.slot_index,
                   source=excluded.source,
                   updated_at_ms=excluded.updated_at_ms",
                params![
                    live.card_id,
                    live.local_date,
                    live.location,
                    live.activity,
                    live.mood,
                    live.slot_index as i64,
                    live.source.as_str(),
                    live.updated_at_ms
                ],
            )?;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    Ok(Some((plan, live)))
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
    if let Some((plan, live)) = advance_live_state_0token(store, &card.id, now_ms, offset_minutes)? {
        return Ok((plan, live));
    }

    let role_ctx = store
        .role_context_for_proactive(&card.id, &clock.local_date, now_ms, 8)
        .unwrap_or_default();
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
                500,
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
    if let Some((plan, live)) = advance_live_state_0token(store, &card.id, now_ms, offset_minutes)? {
        return Ok((plan, live));
    }

    let (system, user) = build_daily_plan_prompt(card, role_ctx, &clock, weather_summary);
    let mut slots = match runner(system, user).await {
        Ok(raw) => parse_slots_from_llm(&raw, PlanSource::DailyPlan)
            .unwrap_or_else(|| fallback_slots(card, &clock, role_ctx)),
        Err(_) => fallback_slots(card, &clock, role_ctx),
    };
    apply_memory_plan_commitments(&mut slots, &role_ctx.memories, &clock.local_date);
    normalize_slots(&mut slots);

    let plan = DailyPlan {
        card_id: card.id.clone(),
        local_date: clock.local_date.clone(),
        weekday_label: clock.weekday_label.clone(),
        weather_summary: weather_summary.to_owned(),
        slots,
        generated_at_ms: now_ms,
    };
    save_daily_plan_and_state(store, &plan, clock.minute_of_day, now_ms, false)?;
    // Reload in case a concurrent task won the INSERT OR IGNORE race.
    let final_plan = load_daily_plan(store, &card.id, &clock.local_date)?.unwrap_or(plan);
    let final_live = advance_live_state_0token(store, &card.id, now_ms, offset_minutes)?
        .map(|(_, l)| l)
        .unwrap_or_else(|| LiveCharacterState {
            card_id: card.id.clone(),
            local_date: clock.local_date,
            location: final_plan.slots[0].location.clone(),
            activity: final_plan.slots[0].activity.clone(),
            mood: final_plan.slots[0].mood.clone(),
            slot_index: 0,
            source: final_plan.slots[0].source,
            updated_at_ms: now_ms,
        });
    Ok((final_plan, final_live))
}

fn build_daily_plan_prompt(
    card: &CharacterCardDto,
    role_ctx: &RoleProactiveContext,
    clock: &LocalClock,
    weather_summary: &str,
) -> (String, String) {
    let system = "你负责为角色规划今天的弹性生活时间线（4~6个粗粒度自然时段，覆盖00:00到24:00）。\n\
请严格只输出一个 JSON 对象：{\"slots\":[{\"start\":\"HH:MM\",\"end\":\"HH:MM\",\"label\":\"时段名\",\"location\":\"地点\",\"activity\":\"在做什么\",\"mood\":\"情绪状态\"}]}。\n\
要求：\n\
1. 必须贴合角色的性格、生活场景（L1）以及今天是工作日还是周末。\n\
2. 若记忆中有今天到期的约定或短期计划，自然融入对应时段。\n\
3. 4~6个自然大时段即可（如清晨/上午/午后/傍晚/夜间），不要细碎流水账，不要解释或输出 Markdown 代码块。".to_string();

    let mut lines = vec![
        format!("角色名：{}", card.name.trim()),
        format!(
            "日期：{}（{}，{}）",
            clock.local_date,
            clock.weekday_label,
            if clock.is_weekend { "周末" } else { "工作日" }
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
    if !role_ctx.memories.is_empty() {
        let mems: Vec<String> = role_ctx
            .memories
            .iter()
            .take(6)
            .map(|m| {
                if let Some(exp) = &m.expires_on {
                    format!("- [{}到期] {}", exp, m.content)
                } else {
                    format!("- {}", m.content)
                }
            })
            .collect();
        lines.push(format!("相关记忆与约定：\n{}", mems.join("\n")));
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
        let mood = item
            .get("mood")
            .and_then(Value::as_str)
            .unwrap_or("平和自然")
            .trim()
            .chars()
            .take(30)
            .collect::<String>();
        slots.push(TimelineSlot {
            start_minute: start,
            end_minute: end,
            label: if label.is_empty() { "日常".into() } else { label },
            location: if location.is_empty() { "住处".into() } else { location },
            activity: if activity.is_empty() { "日常安排".into() } else { activity },
            mood: if mood.is_empty() { "平和".into() } else { mood },
            source,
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
        if s.end_minute <= cursor {
            continue;
        }
        s.start_minute = cursor;
        if s.end_minute <= s.start_minute {
            s.end_minute = (s.start_minute + 60).min(1440);
        }
        cursor = s.end_minute.min(1440);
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

fn fallback_slots(
    card: &CharacterCardDto,
    clock: &LocalClock,
    role_ctx: &RoleProactiveContext,
) -> Vec<TimelineSlot> {
    let has_scene = !card.scene.trim().is_empty();
    let home = if has_scene && card.scene.contains("公寓") {
        "公寓"
    } else {
        "家里"
    };
    let morning_act = if clock.is_weekend {
        "睡到自然醒，慢慢赖床刷会手机"
    } else {
        "洗漱吃早饭，准备开始今天的事"
    };
    let afternoon_loc = if clock.is_weekend {
        "常去的街区咖啡馆"
    } else if has_scene {
        "日常工作/活动区"
    } else {
        "手边忙着事"
    };
    let afternoon_act = if clock.is_weekend {
        "点杯喜欢的饮品散步放空"
    } else {
        "处理日常正事，抽空喝水歇口气"
    };
    let mut slots = vec![
        TimelineSlot {
            start_minute: 0,
            end_minute: 450, // 07:30
            label: "深夜清晨".into(),
            location: home.into(),
            activity: "夜深休息或刚醒的迷糊时段".into(),
            mood: "安静放松".into(),
            source: PlanSource::StaticRoutine,
        },
        TimelineSlot {
            start_minute: 450,
            end_minute: 720, // 12:00
            label: "上午".into(),
            location: home.into(),
            activity: morning_act.into(),
            mood: "清醒舒展".into(),
            source: PlanSource::StaticRoutine,
        },
        TimelineSlot {
            start_minute: 720,
            end_minute: 1050, // 17:30
            label: "午后".into(),
            location: afternoon_loc.into(),
            activity: afternoon_act.into(),
            mood: "专注又带点慵懒".into(),
            source: PlanSource::StaticRoutine,
        },
        TimelineSlot {
            start_minute: 1050,
            end_minute: 1290, // 21:30
            label: "傍晚".into(),
            location: home.into(),
            activity: "吃晚饭、散步吹风或看喜欢的内容".into(),
            mood: "松弛惬意".into(),
            source: PlanSource::StaticRoutine,
        },
        TimelineSlot {
            start_minute: 1290,
            end_minute: 1440, // 24:00
            label: "夜间".into(),
            location: home.into(),
            activity: "洗完澡窝在床边，随时看看手机消息".into(),
            mood: "温柔黏人".into(),
            source: PlanSource::StaticRoutine,
        },
    ];
    if !role_ctx.memories.is_empty() {
        for s in &mut slots {
            if s.source == PlanSource::StaticRoutine {
                s.source = PlanSource::DailyPlan;
            }
        }
    }
    slots
}

fn apply_memory_plan_commitments(
    slots: &mut [TimelineSlot],
    memories: &[ProactiveMemorySummary],
    today: &str,
) {
    let due_commitment = memories.iter().find(|m| {
        m.expires_on.as_deref() == Some(today)
            || (m.kind == 1 && (m.content.contains("今天") || m.content.contains("今晚")))
    });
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
            mood: "期待".into(),
            source: PlanSource::MemoryPlan,
            ..existing.clone()
        };
        slots[target_idx] = merge_slot_with_priority(&existing, candidate);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScheduleMutationCue {
    pub kind: &'static str,
    pub location: String,
    pub activity: String,
    pub mood: String,
    pub extends_late: bool,
}

impl ScheduleMutationCue {
    pub(crate) fn from_directive(payload: &str) -> Option<Self> {
        let mut fields = payload.split(['|', '｜']).map(str::trim);
        let mut field = || {
            fields
                .next()
                .filter(|s| {
                    !s.is_empty() && s.chars().count() <= 64 && !s.chars().any(char::is_control)
                })
                .map(str::to_owned)
        };
        let cue = Self {
            kind: "state",
            location: field()?,
            activity: field()?,
            mood: field()?,
            extends_late: false,
        };
        fields.next().is_none().then_some(cue)
    }
}

/// Detects temporary schedule mutations disclosed in the latest chat turn.
pub(crate) fn detect_schedule_mutation(
    user_text: &str,
    assistant_text: &str,
) -> Option<ScheduleMutationCue> {
    let combined = format!("{user_text}\n{assistant_text}").to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| combined.contains(w));

    if has(&["加班", "赶项目", "赶工", "晚点下班", "回不了家", "working late", "overtime"]) {
        return Some(ScheduleMutationCue {
            kind: "overtime",
            location: "工位/办公处".into(),
            activity: "临时加班赶手头的事情，晚点才能歇".into(),
            mood: "有点累但惦记着聊天".into(),
            extends_late: true,
        });
    }
    if has(&["请假", "休假", "在家躺", "不出门", "宅家", "窝在家里", "day off", "staying home"]) {
        return Some(ScheduleMutationCue {
            kind: "day_off",
            location: "家里".into(),
            activity: "临时在家歇着摸鱼，哪里都不去".into(),
            mood: "懒洋洋很自在".into(),
            extends_late: false,
        });
    }
    if has(&["熬夜", "不睡了", "通宵", "陪你到晚", "晚点睡", "staying up"]) {
        return Some(ScheduleMutationCue {
            kind: "stay_up_late",
            location: "家里床边/书桌".into(),
            activity: "今晚打算熬夜晚点睡，还精神着".into(),
            mood: "清醒陪聊".into(),
            extends_late: true,
        });
    }
    if has(&["发烧", "感冒", "生病", "不舒服", "头疼", "肚子疼"]) {
        return Some(ScheduleMutationCue {
            kind: "unwell",
            location: "家里休息".into(),
            activity: "身体有点不舒服，乖乖喝热水歇着".into(),
            mood: "软绵绵需要关心".into(),
            extends_late: false,
        });
    }
    if has(&["约好", "一会儿见", "今晚一起", "等下去", "出门逛", "去吃", "去喝"]) {
        return Some(ScheduleMutationCue {
            kind: "agreed_plan",
            location: "准备出门/赴约途中".into(),
            activity: "按刚聊好的安排准备出门或赴约".into(),
            mood: "雀跃期待".into(),
            extends_late: false,
        });
    }
    None
}

/// Rewrites today's remaining slots & live state when chat reveals a temporary schedule mutation,
/// strictly respecting: `ChatMutation > MemoryPlan > DailyPlan > StaticRoutine`.
pub(crate) fn apply_reactive_replan(
    store: &Store,
    card: &CharacterCardDto,
    now_ms: i64,
    offset_minutes: i32,
    cue: &ScheduleMutationCue,
    source: PlanSource,
) -> Result<Option<(DailyPlan, LiveCharacterState)>, String> {
    let clock = resolve_local_clock(now_ms, offset_minutes);
    let mut plan = match load_daily_plan(store, &card.id, &clock.local_date)? {
        Some(p) => p,
        None => {
            let role_ctx = store
                .role_context_for_proactive(&card.id, &clock.local_date, now_ms, 4)
                .unwrap_or_default();
            DailyPlan {
                card_id: card.id.clone(),
                local_date: clock.local_date.clone(),
                weekday_label: clock.weekday_label.clone(),
                weather_summary: String::new(),
                slots: fallback_slots(card, &clock, &role_ctx),
                generated_at_ms: now_ms,
            }
        }
    };

    let current_min = clock.minute_of_day;
    let active_idx = find_slot_index(&plan.slots, current_min);
    let mut updated_slots = Vec::with_capacity(plan.slots.len() + 1);

    for (idx, existing) in plan.slots.iter().enumerate() {
        if idx < active_idx {
            // Past slots are never overwritten.
            updated_slots.push(existing.clone());
            continue;
        }
        if idx == active_idx && current_min > existing.start_minute.saturating_add(15) {
            // Keep the already-elapsed portion of the current slot intact, split at current_min.
            updated_slots.push(TimelineSlot {
                end_minute: current_min,
                ..existing.clone()
            });
            let candidate = TimelineSlot {
                start_minute: current_min,
                end_minute: existing.end_minute,
                label: format!("{}·改", existing.label),
                location: cue.location.clone(),
                activity: cue.activity.clone(),
                mood: cue.mood.clone(),
                source,
            };
            updated_slots.push(merge_slot_with_priority(existing, candidate));
        } else if idx == active_idx || (cue.extends_late && idx == plan.slots.len() - 1) {
            let candidate = TimelineSlot {
                start_minute: existing.start_minute,
                end_minute: existing.end_minute,
                label: existing.label.clone(),
                location: cue.location.clone(),
                activity: cue.activity.clone(),
                mood: cue.mood.clone(),
                source,
            };
            updated_slots.push(merge_slot_with_priority(existing, candidate));
        } else {
            updated_slots.push(existing.clone());
        }
    }

    normalize_slots(&mut updated_slots);
    plan.slots = updated_slots;
    let live = save_daily_plan_and_state(store, &plan, current_min, now_ms, true)?;
    Ok(Some((plan, live)))
}

/// Formats 2–3 concise lines for L3 `@ Depth 0` dynamic user-tail injection.
/// NEVER injected into the static System Prompt.
pub(crate) fn format_live_timeline_tail(
    now_ms: i64,
    offset_minutes: i32,
    elapsed_gap: Option<&str>,
    plan: &DailyPlan,
    live: &LiveCharacterState,
) -> String {
    let clock = resolve_local_clock(now_ms, offset_minutes);
    let mut line1 = format!(
        "当前时间：{} {}（{}）",
        clock.local_date, clock.hhmm, clock.weekday_label
    );
    if let Some(gap) = elapsed_gap.filter(|g| !g.trim().is_empty()) {
        line1.push_str(&format!("｜距上次对话：{gap}"));
    }

    let idx = live.slot_index.min(plan.slots.len().saturating_sub(1));
    let mut parts = vec![format!(
        "当下状态：{} · {}（{}）",
        live.location, live.activity, live.mood
    )];
    if idx > 0 {
        if let Some(prev) = plan.slots.get(idx - 1) {
            parts.push(format!("刚结束：{}", prev.activity));
        }
    }
    if let Some(next) = plan.slots.get(idx + 1) {
        parts.push(format!("接下来：{}", next.activity));
    }
    let line2 = parts.join("｜");

    if !plan.weather_summary.trim().is_empty() {
        format!("{line1}\n{line2}\n天气参考：{}", plan.weather_summary.trim())
    } else {
        format!("{line1}\n{line2}")
    }
}
