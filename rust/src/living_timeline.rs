use std::future::Future;

use chrono::{Datelike, FixedOffset, TimeZone, Timelike, Utc, Weekday};
use rusqlite::{params, Connection, OptionalExtension};
use serde::de::{value::StrDeserializer, DeserializeOwned};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::provider_config::CharacterCardDto;
use crate::api::reply_delivery::ReplyAttention;
use crate::api::web_search::quick_city_weather;
use crate::memory::{DbResult, ProactiveMemorySummary, RoleProactiveContext, Store};

const MINUTE_MS: i64 = 60_000;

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
struct ChatAftereffect {
    mood: String,
    condition: CharacterCondition,
    started_at_ms: i64,
    expires_at_ms: i64,
    #[serde(default)]
    from_observer: bool,
}

impl ChatAftereffect {
    fn strength_at(&self, now_ms: i64) -> u8 {
        if now_ms < self.started_at_ms || now_ms >= self.expires_at_ms {
            return 0;
        }
        ((100 * (self.expires_at_ms - now_ms)) / (self.expires_at_ms - self.started_at_ms)) as u8
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
struct NightChat {
    ended_at_ms: i64,
    mood: String,
    condition: CharacterCondition,
}

impl NightChat {
    fn recovery(&self, day: &str, now_ms: i64, offset_minutes: i32) -> Option<(u16, u16)> {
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
struct LiveContext {
    condition: CharacterCondition,
    aftereffect: Option<ChatAftereffect>,
    night_chat: Option<NightChat>,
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
    context: LiveContext,
}

fn normalize_mood_label(raw: &str) -> String {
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

pub(crate) fn load_daily_plan(
    store: &Store,
    card_id: &str,
    now_ms: i64,
    offset_minutes: i32,
) -> Result<Option<DailyPlan>, String> {
    let clock = resolve_local_clock(now_ms, offset_minutes);
    store
        .read_with(|conn| effective_plan(conn, card_id, &clock, now_ms, offset_minutes))
        .map_err(|e| e.to_string())
}

fn read_plan(conn: &Connection, card_id: &str, local_date: &str) -> DbResult<Option<DailyPlan>> {
    let Some((weekday_label, weather_summary, slots_json, generated_at_ms)) = conn
        .prepare_cached(
            "SELECT weekday_label, weather_summary, slots_json, generated_at_ms
             FROM character_daily_plans WHERE card_id=?1 AND local_date=?2",
        )?
        .query_row(params![card_id, local_date], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get::<_, String>(2)?,
                row.get(3)?,
            ))
        })
        .optional()?
    else {
        return Ok(None);
    };
    let mut slots: Vec<TimelineSlot> = serde_json::from_str(&slots_json)?;
    normalize_slots(&mut slots);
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
}

#[cfg(test)]
pub(crate) fn load_live_state(
    store: &Store,
    card_id: &str,
) -> Result<Option<LiveCharacterState>, String> {
    store
        .read_with(|conn| read_live(conn, card_id))
        .map_err(|e| e.to_string())
}

pub(crate) fn read_live(conn: &Connection, card_id: &str) -> DbResult<Option<LiveCharacterState>> {
    let mut query = conn.prepare_cached(
        "SELECT local_date, location, activity, mood, slot_index, source, updated_at_ms, context_json
         FROM character_live_states WHERE card_id=?1",
    )?;
    let mut rows = query.query([card_id])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let context = match row.get::<_, Option<String>>(7)? {
        Some(json) => serde_json::from_str(&json)?,
        None => LiveContext::default(),
    };
    Ok(Some(LiveCharacterState {
        card_id: card_id.to_owned(),
        local_date: row.get(0)?,
        location: row.get(1)?,
        activity: row.get(2)?,
        mood: row.get(3)?,
        slot_index: row.get::<_, usize>(4)?,
        source: PlanSource::from_str(&row.get::<_, String>(5)?),
        updated_at_ms: row.get(6)?,
        context,
    }))
}

fn write_plan(conn: &Connection, plan: &DailyPlan) -> DbResult<()> {
    conn.execute(
        "INSERT INTO character_daily_plans(card_id, local_date, weekday_label, weather_summary,
                                           slots_json, generated_at_ms)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(card_id, local_date) DO UPDATE SET slots_json=excluded.slots_json,
             weather_summary=excluded.weather_summary,generated_at_ms=excluded.generated_at_ms",
        params![
            plan.card_id,
            plan.local_date,
            plan.weekday_label,
            plan.weather_summary,
            serde_json::to_string(&plan.slots)?,
            plan.generated_at_ms
        ],
    )?;
    Ok(())
}

fn persona_is_current(db: &Connection, card: &CharacterCardDto) -> DbResult<bool> {
    let expected: Option<String> = db.prepare_cached(
        "SELECT persona_hash FROM character_persona_versions WHERE card_id=?1",
    )?.query_row([&card.id], |row| row.get(0)).optional()?;
    Ok(expected.is_none_or(|hash| hash == crate::api::group_chat::character_persona_hash(card)))
}

fn write_live(conn: &Connection, live: &LiveCharacterState) -> DbResult<()> {
    conn.execute(
        "INSERT INTO character_live_states(card_id, local_date, location, activity, mood,
                                           slot_index, source, updated_at_ms, context_json)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(card_id) DO UPDATE SET
            local_date=excluded.local_date, location=excluded.location, activity=excluded.activity,
            mood=excluded.mood, slot_index=excluded.slot_index, source=excluded.source,
            updated_at_ms=excluded.updated_at_ms, context_json=excluded.context_json",
        params![
            live.card_id,
            live.local_date,
            live.location,
            live.activity,
            live.mood,
            live.slot_index,
            live.source.as_str(),
            live.updated_at_ms,
            serde_json::to_string(&live.context)?
        ],
    )?;
    Ok(())
}

fn effective_plan(
    conn: &Connection,
    card_id: &str,
    clock: &LocalClock,
    now_ms: i64,
    offset_minutes: i32,
) -> DbResult<Option<DailyPlan>> {
    let Some(mut plan) = read_plan(conn, card_id, &clock.local_date)? else {
        return Ok(None);
    };
    if let Some(live) = read_live(conn, card_id)? {
        apply_night_chat(&mut plan, &live.context, now_ms, offset_minutes);
    }
    Ok(Some(plan))
}

mod group_routine;
use group_routine::group_fallback_slots;
pub(crate) use group_routine::group_wake_awake;

fn overlay_slot(slots: &mut Vec<TimelineSlot>, local: TimelineSlot) {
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

// Recompute from the original schedule when a later conversation pushes bedtime back.
// This also covers a plan already generated while the role was still awake after midnight.
fn apply_night_chat(plan: &mut DailyPlan, context: &LiveContext, now_ms: i64, offset_minutes: i32) {
    let Some((rest_from, earliest_wake)) = context
        .night_chat
        .as_ref()
        .and_then(|night| night.recovery(&plan.local_date, now_ms, offset_minutes))
    else {
        return;
    };
    let overnight = &plan.slots[0];
    let usual_wake = if overnight.condition.energy == Energy::Low && overnight.end_minute <= 12 * 60 {
        overnight.end_minute
    } else {
        7 * 60 + 30
    };
    apply_recovery(plan, rest_from, earliest_wake.max(usual_wake));
}

fn apply_recovery(plan: &mut DailyPlan, rest_from: u16, wake_at: u16) {
    let recovered_at = wake_at + 75;
    let mut slots = Vec::with_capacity(plan.slots.len() + 3);
    for slot in plan.slots.drain(..) {
        if slot.source == PlanSource::MemoryPlan
            || (slot.source == PlanSource::ChatMutation && slot.start_minute >= rest_from)
            || slot.end_minute <= rest_from
            || slot.start_minute >= recovered_at
        {
            slots.push(slot);
            continue;
        }
        let mut start = slot.start_minute;
        let boundaries = [rest_from, wake_at, recovered_at]
            .into_iter()
            .filter(|end| *end > slot.start_minute && *end < slot.end_minute);
        for end in boundaries.chain([slot.end_minute]) {
            let mut piece = TimelineSlot {
                start_minute: start,
                end_minute: end,
                ..slot.clone()
            };
            if (rest_from..wake_at).contains(&start) {
                piece.group_scene = false;
                piece.label = "补觉".into();
                piece.location = "住处".into();
                piece.activity = "昨夜聊得太晚，还在补觉".into();
                piece.mood = "困倦".into();
                piece.condition = CharacterCondition {
                    energy: Energy::Low,
                    ..Default::default()
                };
            } else if (wake_at..recovered_at).contains(&start) {
                piece.group_scene = false;
                piece.label = "晚起".into();
                piece.activity = "昨夜睡得晚，刚醒还有点迷糊，慢慢缓过来".into();
                piece.mood = "刚醒，还没回过神".into();
                piece.condition.energy = Energy::Low;
            }
            slots.push(piece);
            start = end;
        }
    }
    plan.slots = slots;
}

fn slot_state(
    plan: &DailyPlan,
    clock: &LocalClock,
    previous: Option<&LiveCharacterState>,
    mut context: LiveContext,
    now_ms: i64,
) -> LiveCharacterState {
    let slot_index = find_slot_index(&plan.slots, clock.minute_of_day);
    let slot = &plan.slots[slot_index];
    context.condition = slot.condition;
    LiveCharacterState {
        card_id: plan.card_id.clone(),
        local_date: plan.local_date.clone(),
        location: slot.location.clone(),
        activity: slot.activity.clone(),
        mood: slot.mood.clone(),
        slot_index,
        source: slot.source,
        updated_at_ms: previous
            .map_or(now_ms, |state| state.updated_at_ms),
        context,
    }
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

fn project_live(
    conn: &Connection,
    plan: &DailyPlan,
    clock: &LocalClock,
    previous: Option<LiveCharacterState>,
    context: LiveContext,
    now_ms: i64,
) -> DbResult<LiveCharacterState> {
    let mut live = slot_state(plan, clock, previous.as_ref(), context, now_ms);
    if previous.as_ref() != Some(&live) && live.updated_at_ms <= now_ms {
        live.updated_at_ms = now_ms;
        write_live(conn, &live)?;
    }
    Ok(live)
}

/// Advances today's timeline without a model call. Chat context survives slot changes.
pub(crate) fn advance_live_state_0token(
    store: &Store,
    card_id: &str,
    now_ms: i64,
    offset_minutes: i32,
) -> Result<Option<(DailyPlan, LiveCharacterState)>, String> {
    let clock = resolve_local_clock(now_ms, offset_minutes);
    // Read-first fast path: skip the exclusive SQLite writer transaction when
    // the projected live state already matches what is persisted.
    let fast = store
        .read_with(|tx| {
            let Some(mut plan) = read_plan(tx, card_id, &clock.local_date)? else {
                return Ok(None);
            };
            let previous = read_live(tx, &plan.card_id)?;
            let context = previous
                .as_ref()
                .map_or_else(LiveContext::default, |live| live.context.clone());
            apply_night_chat(&mut plan, &context, now_ms, offset_minutes);
            let live = slot_state(&plan, &clock, previous.as_ref(), context, now_ms);
            let unchanged = previous.as_ref() == Some(&live) || live.updated_at_ms > now_ms;
            Ok(Some((unchanged, plan, live)))
        })
        .map_err(|e| e.to_string())?;
    match fast {
        None => Ok(None),
        Some((true, plan, live)) => Ok(Some((plan, live))),
        Some((false, _, _)) => store
            .write_with(|tx| {
                let Some(plan) = read_plan(tx, card_id, &clock.local_date)? else {
                    return Ok(None);
                };
                Ok(Some(advance_plan(
                    tx,
                    plan,
                    &clock,
                    now_ms,
                    offset_minutes,
                )?))
            })
            .map_err(|e| e.to_string()),
    }
}

fn advance_plan(
    conn: &Connection,
    mut plan: DailyPlan,
    clock: &LocalClock,
    now_ms: i64,
    offset_minutes: i32,
) -> DbResult<(DailyPlan, LiveCharacterState)> {
    let previous = read_live(conn, &plan.card_id)?;
    let context = previous
        .as_ref()
        .map_or_else(LiveContext::default, |live| live.context.clone());
    apply_night_chat(&mut plan, &context, now_ms, offset_minutes);
    let live = project_live(conn, &plan, clock, previous, context, now_ms)?;
    Ok((plan, live))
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
    let mut slots = runner(system, user)
        .await
        .ok()
        .and_then(|raw| parse_slots_from_llm(&raw, PlanSource::DailyPlan))
        .unwrap_or_else(|| fallback_slots(card, &clock));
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

fn fallback_slots(card: &CharacterCardDto, clock: &LocalClock) -> Vec<TimelineSlot> {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScheduleMutationCue {
    pub location: String,
    pub activity: String,
    pub mood: String,
    pub condition: Option<CharacterCondition>,
}

fn parse_condition<T: DeserializeOwned>(raw: &str) -> Option<T> {
    T::deserialize(StrDeserializer::<serde::de::value::Error>::new(raw)).ok()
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
        let mut cue = Self {
            location: field()?,
            activity: field()?,
            mood: field()?,
            condition: None,
        };
        if let Some(value) = fields.next() {
            cue.condition = Some(CharacterCondition {
                availability: parse_condition(value)?,
                energy: parse_condition(fields.next()?)?,
                tone: parse_condition(fields.next()?)?,
            });
        }
        fields.next().is_none().then_some(cue)
    }
}

/// Persists the character's chat-driven changes and the latest late-night conversation.
pub(crate) fn apply_reactive_replan(
    store: &Store,
    card: &CharacterCardDto,
    now_ms: i64,
    offset_minutes: i32,
    cue: Option<&ScheduleMutationCue>,
    source: PlanSource,
    request: Option<u32>,
) -> Result<Option<(DailyPlan, LiveCharacterState)>, String> {
    let clock = resolve_local_clock(now_ms, offset_minutes);
    let late = source == PlanSource::ChatMutation && is_late_night(clock.minute_of_day);
    if cue.is_none() && !late {
        return Ok(None);
    }
    store
        .write(request, |tx| {
            if !persona_is_current(tx, card)? {
                return Ok(None);
            }
            let persisted = read_plan(tx, &card.id, &clock.local_date)?;
            let is_new = persisted.is_none();
            let mut plan = persisted.unwrap_or_else(|| DailyPlan {
                card_id: card.id.clone(),
                local_date: clock.local_date.clone(),
                weekday_label: clock.weekday_label.clone(),
                weather_summary: String::new(),
                slots: fallback_slots(card, &clock),
                generated_at_ms: 0,
            });
            let previous = read_live(tx, &card.id)?;
            let mut context = previous
                .as_ref()
                .map_or_else(LiveContext::default, |live| live.context.clone());
            if let Some(effect) = &context.aftereffect {
                if effect.expires_at_ms <= now_ms {
                    context.aftereffect = None;
                }
            }

            if let Some(cue) = cue {
                let active_idx = find_slot_index(&plan.slots, clock.minute_of_day);
                let existing = &plan.slots[active_idx];
                if source >= existing.source && source == PlanSource::ChatMutation {
                    let condition = cue.condition.unwrap_or(existing.condition);
                    if cue.mood != existing.mood || condition != existing.condition {
                        let minutes = match condition.tone {
                            MoodTone::Neutral => 60,
                            MoodTone::Excited => 90,
                            MoodTone::Reflective | MoodTone::Upset => 150,
                        };
                        context.aftereffect = Some(ChatAftereffect {
                            mood: cue.mood.clone(),
                            condition,
                            started_at_ms: now_ms,
                            expires_at_ms: now_ms + minutes * MINUTE_MS,
                            from_observer: false,
                        });
                    }
                }
                replan_slots(
                    &mut plan.slots,
                    active_idx,
                    clock.minute_of_day,
                    cue,
                    source,
                );
            }
            if is_new || cue.is_some() {
                write_plan(tx, &plan)?;
            }
            if late
                && context
                    .night_chat
                    .as_ref()
                    .is_none_or(|chat| chat.ended_at_ms < now_ms)
            {
                let slot = &plan.slots[find_slot_index(&plan.slots, clock.minute_of_day)];
                let aftereffect = context
                    .aftereffect
                    .as_ref()
                    .filter(|effect| effect.strength_at(now_ms) >= 25);
                context.night_chat = Some(NightChat {
                    ended_at_ms: now_ms,
                    mood: aftereffect
                        .map_or_else(|| slot.mood.clone(), |effect| effect.mood.clone()),
                    condition: aftereffect.map_or(slot.condition, |effect| effect.condition),
                });
            }
            apply_night_chat(&mut plan, &context, now_ms, offset_minutes);
            let live = project_live(tx, &plan, &clock, previous, context, now_ms)?;
            Ok(Some((plan, live)))
        })
        .map_err(|e| e.to_string())
}

fn replan_slots(
    slots: &mut Vec<TimelineSlot>,
    active_idx: usize,
    minute: u16,
    cue: &ScheduleMutationCue,
    source: PlanSource,
) {
    let slot = &mut slots[active_idx];
    if slot.source > source {
        return;
    }
    let elapsed = (minute > slot.start_minute + 15).then(|| {
        let past = TimelineSlot { end_minute: minute, ..slot.clone() };
        slot.start_minute = minute;
        slot.label.push_str("·改");
        past
    });
    slot.location.clone_from(&cue.location);
    slot.activity.clone_from(&cue.activity);
    slot.mood.clone_from(&cue.mood);
    slot.condition = cue.condition.unwrap_or(slot.condition);
    slot.source = source;
    slot.group_scene = false;
    if let Some(elapsed) = elapsed {
        slots.insert(active_idx, elapsed);
    }
}

/// Records a short-TTL (2h) gentle emotional aftereffect from background observation.
/// Runs inside the caller's existing SQLite transaction so it stays atomic with memory writes.
/// Never overrides a newer `ChatMutation` state change or an active non-observer aftereffect,
/// never mutates slot activities/locations, and marks the aftereffect `from_observer = true`
/// so it never leaks into group scenes.
pub(crate) fn record_observer_aftereffect(
    tx: &Connection,
    card_id: &str,
    mood: &str,
    tone: MoodTone,
    started_at_ms: i64,
) -> DbResult<bool> {
    let clean_mood: String = mood.trim().chars().take(24).collect();
    if clean_mood.is_empty() || clean_mood.chars().any(char::is_control) {
        return Ok(false);
    }
    let Some(mut live) = read_live(tx, card_id)? else {
        return Ok(false);
    };
    if live.source == PlanSource::ChatMutation && live.updated_at_ms > started_at_ms {
        return Ok(false);
    }
    if let Some(existing) = &live.context.aftereffect {
        let active = existing.expires_at_ms > started_at_ms;
        if active && (!existing.from_observer || existing.started_at_ms >= started_at_ms) {
            return Ok(false);
        }
    }
    live.context.aftereffect = Some(ChatAftereffect {
        mood: clean_mood,
        condition: CharacterCondition {
            tone,
            ..Default::default()
        },
        started_at_ms,
        expires_at_ms: started_at_ms + 120 * MINUTE_MS,
        from_observer: true,
    });
    write_live(tx, &live)?;
    Ok(true)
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
