use chrono::{Datelike, FixedOffset, TimeZone, Timelike, Utc, Weekday};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::api::provider_config::CharacterCardDto;
use crate::api::reply_delivery::ReplyAttention;
use crate::memory::DbResult;

mod planner;
mod reactive;
mod storage;

use planner::{fallback_slots, normalize_mood_label};
#[cfg(test)]
pub(crate) use planner::{
    build_daily_plan_prompt_for_test, ensure_daily_plan_with_runner, fallback_slots_for_test,
    parse_hhmm, parse_slots_from_llm,
};
pub(crate) use planner::{ensure_daily_plan_and_live_state, normalize_slots};
use reactive::{apply_night_chat, apply_recovery};
pub(crate) use reactive::{
    apply_reactive_replan, record_observer_aftereffect, ScheduleMutationCue,
};
use storage::{
    advance_plan, persona_is_current, project_live, read_plan, slot_state, write_live, write_plan,
};
pub(crate) use storage::advance_live_state_0token;
#[cfg(test)]
pub(crate) use storage::load_live_state;
pub(crate) use storage::{load_daily_plan, read_live};

pub(super) const MINUTE_MS: i64 = 60_000;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Availability {
    #[default]
    Available,
    Distracted,
    Busy,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Energy {
    Low,
    #[default]
    Normal,
    High,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MoodTone {
    #[default]
    Neutral,
    Excited,
    Reflective,
    Upset,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct CharacterCondition {
    pub availability: Availability,
    pub energy: Energy,
    pub tone: MoodTone,
}

impl CharacterCondition {
    pub(crate) fn attention(self) -> ReplyAttention {
        match self {
            Self {
                energy: Energy::Low,
                ..
            } => ReplyAttention::Drowsy,
            Self {
                availability: Availability::Busy | Availability::Distracted,
                ..
            } => ReplyAttention::Busy,
            Self {
                tone: MoodTone::Reflective | MoodTone::Upset,
                ..
            } => ReplyAttention::Reflective,
            Self {
                tone: MoodTone::Excited,
                ..
            }
            | Self {
                energy: Energy::High,
                ..
            } => ReplyAttention::Engaged,
            _ => ReplyAttention::Regular,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct ChatAftereffect {
    pub(super) mood: String,
    pub(super) condition: CharacterCondition,
    pub(super) started_at_ms: i64,
    pub(super) expires_at_ms: i64,
    #[serde(default)]
    pub(super) from_observer: bool,
}

impl ChatAftereffect {
    pub(super) fn strength_at(&self, now_ms: i64) -> u8 {
        if now_ms < self.started_at_ms || now_ms >= self.expires_at_ms {
            return 0;
        }
        ((100 * (self.expires_at_ms - now_ms)) / (self.expires_at_ms - self.started_at_ms)) as u8
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct NightChat {
    pub(super) ended_at_ms: i64,
    pub(super) mood: String,
    pub(super) condition: CharacterCondition,
}

impl NightChat {
    pub(super) fn recovery(&self, day: &str, now_ms: i64, offset_minutes: i32) -> Option<(u16, u16)> {
        if self.ended_at_ms > now_ms {
            return None;
        }
        let wake = resolve_local_clock(self.ended_at_ms + 6 * 60 * MINUTE_MS, offset_minutes);
        if wake.local_date != day {
            return None;
        }
        let bedtime = resolve_local_clock(self.ended_at_ms + 15 * MINUTE_MS, offset_minutes);
        let rest_from = if bedtime.local_date == day {
            bedtime.minute_of_day
        } else {
            0
        };
        Some((rest_from, wake.minute_of_day))
    }
}

pub(crate) fn is_late_night(minute: u16) -> bool {
    !(5 * 60..23 * 60 + 30).contains(&minute)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct LiveContext {
    pub(super) condition: CharacterCondition,
    pub(super) aftereffect: Option<ChatAftereffect>,
    pub(super) night_chat: Option<NightChat>,
}

/// Priority order for schedule slots:
/// `ChatMutation (4) > MemoryPlan (3) > DailyPlan (2) > StaticRoutine (1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub(crate) enum PlanSource {
    StaticRoutine = 1,
    #[default]
    DailyPlan = 2,
    MemoryPlan = 3,
    ChatMutation = 4,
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
    #[serde(flatten)]
    pub condition: CharacterCondition,
    #[serde(default)]
    pub source: PlanSource,
    // Older or DM-derived plans can still inform availability. Only slots
    // generated without private inputs may share their scene text in groups.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub group_scene: bool,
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
    pub(super) context: LiveContext,
}

impl LiveCharacterState {
    pub(crate) fn emotion_strength(&self, now_ms: i64) -> u8 {
        self.context
            .aftereffect
            .as_ref()
            .map_or(0, |effect| effect.strength_at(now_ms))
    }

    pub(crate) fn mood_at(&self, now_ms: i64) -> String {
        let base_mood = normalize_mood_label(&self.mood);
        if let Some(effect) = &self.context.aftereffect {
            let effect_mood = normalize_mood_label(&effect.mood);
            match effect.strength_at(now_ms) {
                55..=100 if effect_mood != base_mood => {
                    return format!("还带着之前的{effect_mood}，正慢慢回到{base_mood}");
                }
                1..=54 if effect_mood != base_mood => {
                    return format!("{base_mood}，还带一点之前的{effect_mood}");
                }
                _ => {}
            }
        }
        base_mood
    }

    pub(crate) fn condition_at(&self, now_ms: i64) -> CharacterCondition {
        let mut condition = self.context.condition;
        if let Some(effect) = &self.context.aftereffect {
            let strength = effect.strength_at(now_ms);
            if strength >= 55 {
                if condition.availability == Availability::Available {
                    condition.availability = effect.condition.availability;
                }
                if condition.energy == Energy::Normal {
                    condition.energy = effect.condition.energy;
                }
            }
            if strength >= 25 && effect.condition.tone != MoodTone::Neutral {
                condition.tone = effect.condition.tone;
            }
        }
        condition
    }

    pub(crate) fn attention_at(&self, now_ms: i64) -> ReplyAttention {
        self.condition_at(now_ms).attention()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalClock {
    pub local_date: String,
    pub minute_of_day: u16,
    pub is_weekend: bool,
    pub weekday_label: String,
    pub hhmm: String,
}

impl LocalClock {
    pub(crate) fn label(&self) -> String {
        format!("当前时间：{} {}（{}）", self.local_date, self.hhmm, self.weekday_label)
    }
}

pub(crate) fn local_datetime(now_ms: i64, offset_minutes: i32) -> chrono::DateTime<FixedOffset> {
    let clamped_offset = offset_minutes.clamp(-12 * 60, 14 * 60);
    let offset = FixedOffset::east_opt(clamped_offset * 60)
        .unwrap_or_else(|| FixedOffset::east_opt(8 * 3600).unwrap());
    let utc = Utc
        .timestamp_millis_opt(now_ms)
        .single()
        .or_else(|| Utc.timestamp_millis_opt(crate::memory::now_ms()).single())
        .unwrap_or_default();
    utc.with_timezone(&offset)
}

pub(crate) fn resolve_local_clock(now_ms: i64, offset_minutes: i32) -> LocalClock {
    let local = local_datetime(now_ms, offset_minutes);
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
    LocalClock {
        local_date: local.date_naive().to_string(),
        minute_of_day: (local.hour() * 60 + local.minute()) as u16,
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
    slots
        .iter()
        .position(|s| minute_of_day >= s.start_minute && minute_of_day < s.end_minute)
        .expect("timeline slots cover the entire local day")
}

mod group_routine;
use group_routine::group_fallback_slots;
pub(crate) use group_routine::group_wake_awake;

pub(super) fn overlay_slot(slots: &mut Vec<TimelineSlot>, local: TimelineSlot) {
    let mut merged = Vec::new();
    for slot in slots.drain(..) {
        if slot.end_minute <= local.start_minute
            || slot.start_minute >= local.end_minute
        {
            merged.push(slot);
            continue;
        }
        if slot.start_minute < local.start_minute {
            merged.push(TimelineSlot {
                end_minute: local.start_minute,
                ..slot.clone()
            });
        }
        if slot.end_minute > local.end_minute {
            merged.push(TimelineSlot {
                start_minute: local.end_minute,
                ..slot
            });
        }
    }
    merged.push(local);
    merged.sort_by_key(|s| s.start_minute);
    *slots = merged;
}

/// Project only the static portions of today's schedule from the card. A
/// private replan at noon must not replace a night owl's entire morning.
fn group_schedule(
    db: &Connection, card: &CharacterCardDto, clock: &LocalClock, at: i64, offset: i32,
) -> DbResult<(DailyPlan, LiveContext)> {
    let mut plan = read_plan(db, &card.id, &clock.local_date)?.unwrap_or_else(|| DailyPlan {
        card_id: card.id.clone(),
        local_date: clock.local_date.clone(),
        weekday_label: clock.weekday_label.clone(),
        weather_summary: String::new(),
        slots: Vec::new(),
        generated_at_ms: 0,
    });
    if plan.slots.is_empty() || plan.slots.iter().any(|s| s.source == PlanSource::StaticRoutine) {
        let mut slots = group_fallback_slots(card, clock);
        for local in plan.slots.into_iter().filter(|s| s.source != PlanSource::StaticRoutine) {
            overlay_slot(&mut slots, local);
        }
        plan.slots = slots;
    }
    let context = read_live(db, &card.id)?.map_or_else(LiveContext::default, |live| live.context);
    if let Some((rest_from, earliest)) = context.night_chat.as_ref()
        .and_then(|night| night.recovery(&plan.local_date, at, offset))
    {
        // A late sleeper's first slot may be awake. Six hours of recovery
        // must not insert a 75-minute wake-up inside their normal sleep.
        let mut wake = earliest;
        for slot in &plan.slots[find_slot_index(&plan.slots, earliest)..] {
            if group_wake_awake(slot) { break; }
            wake = slot.end_minute;
        }
        apply_recovery(&mut plan, rest_from, wake);
    }
    Ok((plan, context))
}

pub(crate) fn group_wake_plan(
    db: &Connection, card: &CharacterCardDto, at: i64, offset: i32,
) -> DbResult<DailyPlan> {
    Ok(group_schedule(db, card, &resolve_local_clock(at, offset), at, offset)?.0)
}

pub(crate) fn group_wake_live(
    db: &Connection, card: &CharacterCardDto, plan: &DailyPlan, at: i64, offset: i32,
) -> DbResult<LiveCharacterState> {
    let context = read_live(db, &plan.card_id)?.map_or_else(LiveContext::default, |live| live.context);
    Ok(group_scene(card, plan, resolve_local_clock(at, offset), at, context).0)
}

/// Recent speech is evidence of attention in this group only. Never change
/// the stored day plan, private live state, or proactive wake forecast.
pub(crate) fn group_presence(
    db: &Connection, card: &CharacterCardDto, at: i64, offset: i32, recent: bool,
) -> DbResult<(LiveCharacterState, bool)> {
    let clock = resolve_local_clock(at, offset);
    let (plan, context) = group_schedule(db, card, &clock, at, offset)?;
    let (mut live, awake) = group_scene(card, &plan, clock, at, context);
    // Only a selected speaker's scene is sent to the model. A possible
    // wake-up here is not evidence of speech and cannot make a peer online.
    if !awake {
        live.context.condition.availability = Availability::Distracted;
        live.context.condition.energy = Energy::Low;
        live.activity = if recent { "还醒着，顺手看着刚聊的群消息" } else { "短暂醒来，看了一眼群消息" }.into();
        live.mood = "有点困".into();
    } else if recent && live.context.condition.availability == Availability::Busy {
        live.context.condition.availability = Availability::Distracted;
    }
    Ok((live, awake || recent))
}

fn group_scene(
    card: &CharacterCardDto, plan: &DailyPlan, clock: LocalClock, at: i64, mut context: LiveContext,
) -> (LiveCharacterState, bool) {
    let slot_index = find_slot_index(&plan.slots, clock.minute_of_day);
    let slot = &plan.slots[slot_index];
    let awake = group_wake_awake(slot);
    let fallback;
    let public = slot.group_scene && matches!(slot.source, PlanSource::StaticRoutine | PlanSource::DailyPlan);
    let scene = if public {
        slot
    } else {
        fallback = group_fallback_slots(card, &clock);
        &fallback[find_slot_index(&fallback, clock.minute_of_day)]
    };
    context.condition = slot.condition;
    let mut projected = LiveCharacterState {
        card_id: plan.card_id.clone(),
        local_date: clock.local_date,
        location: scene.location.clone(),
        activity: scene.activity.clone(),
        mood: scene.mood.clone(),
        slot_index,
        source: slot.source,
        updated_at_ms: at,
        context,
    };
    // Keep the current readiness, without DM-derived aftereffect wording.
    // Observer-derived emotional aftereffects are strictly private (never leak to group chat).
    if projected
        .context
        .aftereffect
        .as_ref()
        .is_some_and(|effect| effect.from_observer)
    {
        projected.context.aftereffect = None;
    }
    projected.context = LiveContext { condition: projected.condition_at(at), ..Default::default() };
    if !public && awake != group_wake_awake(scene) {
        projected.location = "日常活动范围".into();
        projected.activity = if awake { "还醒着，手边有事" } else { "正在休息睡觉" }.into();
        projected.mood = if awake { "平静" } else { "困倦" }.into();
    }
    (projected, awake)
}

// Calls may be interrupted or superseded while a worker is reading. Project
// the same slot as a DM without taking a writer lock or advancing the clock.
pub(crate) fn call_timeline_note(
    conn: &Connection, card: &str, now: i64, offset: i32, opening: bool,
) -> DbResult<String> {
    let clock = resolve_local_clock(now, offset);
    let Some(mut plan) = read_plan(conn, card, &clock.local_date)? else {
        return Ok(clock.label());
    };
    let previous = read_live(conn, card)?;
    let context = previous.as_ref().map_or_else(LiveContext::default, |live| live.context.clone());
    apply_night_chat(&mut plan, &context, now, offset);
    let live = slot_state(&plan, &clock, previous.as_ref(), context, now);
    Ok(format_live_timeline_tail(now, offset, opening, &plan, &live))
}

/// Formats 1–2 concise natural sentences for L3 `@ Depth 0` dynamic user-tail injection.
/// NEVER injected into the static System Prompt.
pub(crate) fn format_live_timeline_tail(
    now_ms: i64,
    offset_minutes: i32,
    include_outlook: bool,
    plan: &DailyPlan,
    live: &LiveCharacterState,
) -> String {
    let clock = resolve_local_clock(now_ms, offset_minutes);
    let condition = live.condition_at(now_ms);
    let availability = match condition.availability {
        Availability::Available => "有空",
        Availability::Distracted => "手边有事",
        Availability::Busy => "正忙",
    };
    let loc = live.location.trim();
    let act = live.activity.trim();
    let where_doing = if loc.is_empty()
        || act.starts_with(loc)
        || act.starts_with(&format!("在{loc}"))
        || (loc == "家里" && act.contains("在家"))
    {
        act.to_owned()
    } else {
        format!("在{loc}{act}")
    };
    let mut meta = vec![availability];
    match condition.energy {
        Energy::Low => meta.push("精力偏低"),
        Energy::Normal => {}
        Energy::High => meta.push("精力充沛"),
    }
    if live.source == PlanSource::ChatMutation {
        meta.push("刚在对话更新");
    }
    let mut note = format!(
        "{} {} {} · {where_doing}，状态{}（{}）",
        clock.local_date,
        clock.hhmm,
        clock.weekday_label,
        live.mood_at(now_ms),
        meta.join("，"),
    );
    if include_outlook {
        let mut extras = Vec::new();
        if let Some(next) = plan.slots.get(live.slot_index + 1) {
            let next_act = next.activity.trim();
            if !next_act.is_empty() {
                extras.push(format!("待会儿打算{next_act}"));
            }
        }
        let weather = plan.weather_summary.trim();
        if !weather.is_empty() {
            extras.push(format!("天气：{weather}"));
        }
        if !extras.is_empty() {
            note.push('\n');
            note.push_str(&extras.join("；"));
        }
    }
    note
}
