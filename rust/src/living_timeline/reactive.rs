use rusqlite::Connection;
use serde::de::{value::StrDeserializer, DeserializeOwned};

use super::{
    fallback_slots, find_slot_index, is_late_night, persona_is_current, project_live, read_live,
    read_plan, resolve_local_clock, write_live, write_plan, CharacterCondition, ChatAftereffect,
    DailyPlan, Energy, LiveCharacterState, LiveContext, MoodTone, NightChat, PlanSource,
    TimelineSlot, MINUTE_MS,
};
use crate::api::provider_config::CharacterCardDto;
use crate::memory::{DbResult, Store};

// Recompute from the original schedule when a later conversation pushes bedtime back.
// This also covers a plan already generated while the role was still awake after midnight.
pub(super) fn apply_night_chat(plan: &mut DailyPlan, context: &LiveContext, now_ms: i64, offset_minutes: i32) {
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

pub(super) fn apply_recovery(plan: &mut DailyPlan, rest_from: u16, wake_at: u16) {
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
