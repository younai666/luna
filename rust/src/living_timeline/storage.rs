use rusqlite::{params, Connection, OptionalExtension};

use super::{
    apply_night_chat, find_slot_index, normalize_slots, resolve_local_clock, DailyPlan,
    LiveCharacterState, LiveContext, LocalClock, PlanSource, TimelineSlot,
};
use crate::api::provider_config::CharacterCardDto;
use crate::memory::{DbResult, Store};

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

pub(super) fn read_plan(conn: &Connection, card_id: &str, local_date: &str) -> DbResult<Option<DailyPlan>> {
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
        slot_index: usize::try_from(row.get::<_, i64>(4)?).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(4, row.get::<_, i64>(4).unwrap_or_default()))?,
        source: PlanSource::from_str(&row.get::<_, String>(5)?),
        updated_at_ms: row.get(6)?,
        context,
    }))
}

pub(super) fn write_plan(conn: &Connection, plan: &DailyPlan) -> DbResult<()> {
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

pub(super) fn persona_is_current(db: &Connection, card: &CharacterCardDto) -> DbResult<bool> {
    let expected: Option<String> = db.prepare_cached(
        "SELECT persona_hash FROM character_persona_versions WHERE card_id=?1",
    )?.query_row([&card.id], |row| row.get(0)).optional()?;
    Ok(expected.is_none_or(|hash| hash == crate::api::group_chat::character_persona_hash(card)))
}

pub(super) fn write_live(conn: &Connection, live: &LiveCharacterState) -> DbResult<()> {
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
            live.slot_index as i64,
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

pub(super) fn slot_state(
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

pub(super) fn project_live(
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

pub(super) fn advance_plan(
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
