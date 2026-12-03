use rusqlite::{params, Connection, OptionalExtension};

use super::history::{block_messages, history, usable_threads};
use super::{
    dirty_role, next_note_id, retire_note, touch_vault, valid_day, DbResult, Store,
};
use crate::memory::evidence::normalize;
use crate::memory::model::{
    Note, Observed, ObserverMode, ObserverPlan, ReflectNote, ReflectPlan, Reflected, Topic,
};
use crate::memory::{BLOCK_TURNS, OBSERVER_DEBOUNCE_MS, REFLECTOR_THRESHOLD, RETAIN_TURNS};

const OBSERVE_TURNS: usize = 5;

impl Store {
    pub(in crate::memory) fn observer_delay(
        &self,
        conversation: &str,
        card: &str,
        at: i64,
    ) -> DbResult<u64> {
        let changed: Option<i64> = self.connect()?.query_row(
            "SELECT changed_at_ms FROM conversations
             WHERE conversation_id=?1 AND card_id=?2 AND deleted=0",
            params![conversation, card],
            |row| row.get(0),
        ).optional()?;
        Ok(changed.map_or(0, |changed| {
            let elapsed = at.saturating_sub(changed).max(0);
            OBSERVER_DEBOUNCE_MS.saturating_sub(elapsed).max(0) as u64
        }))
    }

    pub(in crate::memory) fn prepare_observer(
        &self,
        conversation: &str,
        card: &str,
        today: &str,
        at: i64,
        threshold: u32,
    ) -> DbResult<Option<ObserverPlan>> {
        self.prepare_observation(conversation, card, today, at, ObserverMode::Archive { threshold })
    }

    pub(in crate::memory) fn prepare_incremental(
        &self,
        conversation: &str,
        card: &str,
        today: &str,
        at: i64,
        through: Option<u32>,
    ) -> DbResult<Option<ObserverPlan>> {
        self.prepare_observation(conversation, card, today, at, ObserverMode::Incremental { through })
    }

    fn prepare_observation(
        &self,
        conversation: &str,
        card: &str,
        today: &str,
        at: i64,
        mode: ObserverMode,
    ) -> DbResult<Option<ObserverPlan>> {
        valid_day(today)?;
        let mut connection = self.connect()?;
        let snapshot = connection.transaction()?;
        let Some(old) = history(&snapshot, conversation)? else {
            return Ok(None);
        };
        if old.deleted
            || old.card_id != card
            || (!matches!(mode, ObserverMode::Incremental { through: Some(_) })
                && at.saturating_sub(old.changed) < OBSERVER_DEBOUNCE_MS)
        {
            return Ok(None);
        }
        let (epoch, cutoff): (i64, i64) = snapshot.query_row(
            "SELECT epoch,cleared_at_ms FROM role_memory WHERE card_id=?1 AND deleted=0",
            [card],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let (start, end) = match mode {
            ObserverMode::Archive { threshold } => (
                old.retained,
                next_boundary(&snapshot, conversation, old.retained, old.ready, threshold)?,
            ),
            ObserverMode::Incremental { through } => (
                old.observed,
                next_observation(&snapshot, conversation, old.observed, old.ready, through)?,
            ),
        };
        let Some(end) = end else {
            return Ok(None);
        };
        let start = if matches!(mode, ObserverMode::Incremental { .. }) {
            // Include at most two preceding user turns for entity resolution.
            // Never replay the archived prefix of a migrated conversation.
            let preceding: Option<u32> = snapshot.query_row(
                "SELECT min(position) FROM (
                    SELECT position FROM chat_messages WHERE conversation_id=?1
                    AND starts_turn=1 AND position>=?2 AND position<?3
                    ORDER BY position DESC LIMIT 2
                )",
                params![conversation, old.retained, start],
                |row| row.get(0),
            )?;
            preceding.unwrap_or(start).max(start.saturating_sub(16))
        } else {
            start
        };
        let previous = usable_threads(
            &snapshot,
            conversation,
            card,
            &old.rolling,
            today,
            old.retained,
        )?;
        let messages = block_messages(&snapshot, conversation, start, end)?;
        let topics = {
            let mut query = snapshot.prepare_cached(
                "SELECT topic,content FROM observations
                WHERE card_id=?1 AND state='active' AND manually_archived=0 AND (expires_on IS NULL OR expires_on>=?2)
                ORDER BY pinned DESC, updated_at_ms DESC LIMIT 40",
            )?;
            let topics = query
                .query_map(params![card, today], |row| {
                    Ok(Topic {
                        key: row.get(0)?,
                        text: row.get(1)?,
                    })
                })?
                .collect::<Result<_, _>>()?;
            topics
        };
        Ok(Some(ObserverPlan {
            card_id: card.to_owned(),
            conversation_id: conversation.to_owned(),
            epoch,
            history_version: old.revision,
            start,
            end,
            observed: old.observed,
            messages,
            previous,
            topics,
            cutoff,
            mode,
            today: today.to_owned(),
        }))
    }

    pub(in crate::memory) fn pending_observations(&self, card: &str) -> DbResult<Vec<(String, u32)>> {
        let conn = self.connect()?;
        let mut query = conn.prepare_cached(
            "SELECT conversation_id,ready_count FROM conversations
             WHERE card_id=?1 AND deleted=0 AND ready_count>observed_count
             ORDER BY changed_at_ms,conversation_id",
        )?;
        let pending = query.query_map([card], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(pending)
    }

    pub(in crate::memory) fn commit_observer(
        &self,
        plan: &ObserverPlan,
        result: Observed,
        at: i64,
        request: Option<u32>,
    ) -> DbResult<(bool, bool, bool)> {
        self.write(request, |tx| {
            let role: Option<(i64, u32)> = tx.query_row("SELECT epoch,dirty FROM role_memory WHERE card_id=?1 AND deleted=0", [&plan.card_id],
                |row| Ok((row.get(0)?,row.get(1)?))).optional()?;
            let Some((epoch, dirty)) = role else { return Ok((false,false,false)) };
            let Some(old) = history(tx, &plan.conversation_id)? else { return Ok((false,false,false)) };
            // Appends do not alter the claimed block. Resets, role changes, clear,
            // and a competing commit all invalidate it before any notes are written.
            if old.deleted || old.card_id != plan.card_id || epoch != plan.epoch || old.revision != plan.history_version
                || old.observed != plan.observed || plan.end > old.ready
                || (matches!(plan.mode, ObserverMode::Archive { .. }) && old.retained != plan.start) {
                return Ok((false,false,false));
            }
            let (expired, mut invalidate) = expire_notes(tx, &plan.card_id, &plan.today, at)?;
            let mut changes = expired;
            let mut notes = result.notes;
            notes.sort_by_key(|note| note.sent_at_ms);
            for note in notes {
                if note.expires_on.as_ref().is_some_and(|date| date < &plan.today) {
                    // Keep the confirmed historical commitment as an inactive observation.
                    insert_observation(tx, plan, note, (false, false), "superseded", None, at)?;
                    changes += 1;
                    continue;
                }
                let normalized = normalize(&note.text);
                let current: Option<(String, String, bool, i64, bool)> = tx.query_row(
                    "SELECT note_id,normalized,pinned,source_at_ms,manually_archived FROM observations
                     WHERE row_id=coalesce(
                         (SELECT row_id FROM observations WHERE card_id=?1 AND state='active' AND topic=?2),
                         (SELECT row_id FROM observations WHERE card_id=?1 AND state='active' AND normalized=?3 LIMIT 1))",
                    params![plan.card_id,note.key,normalized],
                    |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?)),
                ).optional()?;
                let mut visibility = (false, false);
                let id = match current {
                    Some((id, ref old_text, _, _, _)) if *old_text == normalized => {
                        tx.execute("INSERT OR IGNORE INTO repeated_evidence(card_id,note_id,conversation_id,message_id)
                                    VALUES(?1,?2,?3,?4)", params![plan.card_id,id,plan.conversation_id,note.message_id])?;
                        continue;
                    }
                    Some((id, _, _, source_at, _)) if source_at > note.sent_at_ms => {
                        insert_observation(tx, plan, note, (false, false), "superseded", Some(&id), at)?;
                        changes += 1;
                        continue;
                    }
                    Some((old_id, _, pinned, _, manually_archived)) => {
                        let next_id = next_note_id(tx, &plan.card_id)?;
                        retire_note(tx, &plan.card_id, &old_id, Some(&next_id), at)?;
                        invalidate = true;
                        visibility = (pinned, manually_archived);
                        Some(next_id)
                    }
                    None => None,
                };
                insert_observation(tx, plan, note, visibility, "active", id.as_deref(), at)?;
                changes += 1;
            }
            let observed = old.observed.max(plan.end);
            let (more, changed_background) = match plan.mode {
                ObserverMode::Archive { threshold } => {
                    let threads = serde_json::to_string(&result.threads)?;
                    tx.execute("UPDATE conversations SET retained_start=?2,rolling_summary=?3,observed_count=?4 WHERE conversation_id=?1",
                        params![plan.conversation_id,plan.end,threads,observed])?;
                    (next_boundary(tx, &plan.conversation_id, plan.end, old.ready, threshold)?.is_some(), threads != old.rolling)
                }
                ObserverMode::Incremental { through } => {
                    tx.execute("UPDATE conversations SET observed_count=?2 WHERE conversation_id=?1",
                        params![plan.conversation_id,observed])?;
                    (next_observation(tx, &plan.conversation_id, observed, old.ready, through)?.is_some(), false)
                }
            };
            if changes > 0 { dirty_role(tx, &plan.card_id, at, changes, invalidate)?; }
            else if changed_background || observed != old.observed { touch_vault(tx, &plan.card_id, at)?; }
            Ok((true,more,dirty.saturating_add(changes)>=REFLECTOR_THRESHOLD))
        })
    }

    pub(in crate::memory) fn prepare_reflector(
        &self,
        card: &str,
        today: &str,
        at: i64,
        idle: bool,
        force: bool,
    ) -> DbResult<Option<ReflectPlan>> {
        valid_day(today)?;
        self.ensure_role(card)?;
        self.write(None, |tx| {
            let (expired, invalidate) = expire_notes(tx, card, today, at)?;
            if expired != 0 {
                dirty_role(tx, card, at, expired, invalidate)?;
            }
            let (revision, dirty, manual): (i64, u32, bool) = tx.query_row(
                "SELECT revision,dirty,manual_impression FROM role_memory
                WHERE card_id=?1 AND deleted=0",
                [card],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            if !force && (dirty == 0 || !idle && dirty < REFLECTOR_THRESHOLD) {
                return Ok(None);
            }
            let notes = {
                let mut query = tx.prepare_cached(
                    "SELECT note_id,topic,content,source_at_ms,expires_on,pinned FROM observations
                    WHERE card_id=?1 AND state='active' AND manually_archived=0
                    ORDER BY pinned DESC, importance DESC, updated_at_ms DESC LIMIT 48",
                )?;
                let notes = query
                    .query_map([card], |row| {
                        Ok(ReflectNote {
                            id: row.get(0)?,
                            key: row.get(1)?,
                            text: row.get(2)?,
                            at: row.get(3)?,
                            expires_on: row.get(4)?,
                            pinned: row.get(5)?,
                        })
                    })?
                    .collect::<Result<_, _>>()?;
                notes
            };
            Ok(Some(ReflectPlan {
                card_id: card.to_owned(),
                revision,
                manual,
                force,
                notes,
            }))
        })
    }

    pub(in crate::memory) fn commit_reflector(
        &self,
        plan: &ReflectPlan,
        result: Reflected,
        at: i64,
        request: Option<u32>,
    ) -> DbResult<bool> {
        self.write(request, |tx| {
            let current: Option<i64> = tx.query_row("SELECT revision FROM role_memory WHERE card_id=?1 AND deleted=0", [&plan.card_id],
                |row| row.get(0)).optional()?;
            if current != Some(plan.revision) { return Ok(false); }
            for (old, keep) in result.retire {
                tx.execute("UPDATE observations SET pinned=pinned OR EXISTS(SELECT 1 FROM observations WHERE card_id=?1 AND note_id=?3 AND pinned=1)
                      WHERE card_id=?1 AND note_id=?2 AND state='active'", params![plan.card_id,keep,old])?;
                retire_note(tx, &plan.card_id, &old, Some(&keep), at)?;
            }
            let unresolved = result.impression.is_none() && (!plan.manual || plan.force);
            tx.execute("UPDATE role_memory SET impression=coalesce(?2, impression), manual_impression=manual_impression AND ?2 IS NULL,
                revision=revision+1, dirty=?4, updated_at_ms=max(updated_at_ms+1,?3) WHERE card_id=?1",
                params![plan.card_id,result.impression,at,unresolved])?;
            Ok(true)
        })
    }
}

fn next_observation(
    tx: &Connection,
    conversation: &str,
    start: u32,
    ready: u32,
    through: Option<u32>,
) -> DbResult<Option<u32>> {
    let ready = through.map_or(ready, |through| ready.min(through));
    if start >= ready {
        return Ok(None);
    }
    let mut query = tx.prepare_cached(
        "SELECT position FROM chat_messages WHERE conversation_id=?1 AND starts_turn=1
         AND position>=?2 AND position<?3 ORDER BY position LIMIT 2 OFFSET ?4",
    )?;
    let mut rows = query.query(params![conversation, start, ready, OBSERVE_TURNS - 1])?;
    if rows.next()?.is_some() {
        return Ok(Some(rows.next()?.map_or(Ok(ready), |row| row.get(0))?));
    }
    Ok(through.map(|_| ready))
}

fn next_boundary(
    tx: &Connection,
    conversation: &str,
    start: u32,
    ready: u32,
    threshold: u32,
) -> DbResult<Option<u32>> {
    if start >= ready {
        return Ok(None);
    }
    let (batch_end, tail_start): (Option<u32>, Option<u32>) = tx.query_row(
        "SELECT
            (SELECT position FROM chat_messages WHERE conversation_id=?1 AND starts_turn=1
             AND position>=?2 AND position<?3 ORDER BY position LIMIT 1 OFFSET ?4),
            (SELECT position FROM chat_messages WHERE conversation_id=?1 AND starts_turn=1
             AND position>=?2 AND position<?3 ORDER BY position DESC LIMIT 1 OFFSET ?5)",
        params![conversation, start, ready, BLOCK_TURNS, RETAIN_TURNS - 1],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if let Some(end) = batch_end.filter(|end| tail_start.is_some_and(|tail| *end <= tail)) {
        return Ok(Some(end));
    }

    // A smaller block is eligible under token pressure regardless of turn count.
    // Leave headroom for the following exchange, preserving whole turns where they fit.
    let threshold = u64::from(threshold);
    let target = threshold * 2 / 3;
    let mut query = tx.prepare_cached(
        "SELECT position,starts_turn,CASE WHEN recalled=0 THEN
             length(CAST(content AS BLOB))/4 + length(content)/4 + 6 + image_count*256 ELSE 0 END
         FROM chat_messages WHERE conversation_id=?1 AND position>=?2 AND position<?3
         ORDER BY position DESC",
    )?;
    let mut rows = query.query(params![conversation, start, ready])?;
    let mut retained = 0u64;
    let mut boundary = ready;
    while let Some(row) = rows.next()? {
        retained += row.get::<_, u64>(2)?;
        if retained >= threshold {
            return Ok(Some(batch_end.map_or(boundary, |end| end.min(boundary))));
        }
        if retained <= target && row.get::<_, bool>(1)? {
            boundary = row.get(0)?;
        }
    }
    Ok(None)
}

fn expire_notes(tx: &Connection, card: &str, today: &str, at: i64) -> DbResult<(u32, bool)> {
    let expired = tx.execute(
        "UPDATE observations SET state='superseded',updated_at_ms=?3 WHERE card_id=?1
        AND state='active' AND expires_on<?2",
        params![card, today, at],
    )? as u32;
    // Generated impressions are grounded exclusively in notes without expiry dates.
    Ok((expired, false))
}

fn insert_observation(
    tx: &Connection,
    plan: &ObserverPlan,
    note: Note,
    (pinned, manually_archived): (bool, bool),
    state: &str,
    id_or_replacement: Option<&str>,
    at: i64,
) -> DbResult<()> {
    let id = if state == "active" {
        id_or_replacement.map(str::to_owned)
    } else {
        None
    };
    let id = match id {
        Some(id) => id,
        None => next_note_id(tx, &plan.card_id)?,
    };
    let superseded_by = if state == "superseded" {
        id_or_replacement
    } else {
        None
    };
    tx.execute("INSERT INTO observations(card_id,note_id,topic,content,normalized,terms,importance,pinned,state,superseded_by,
                created_at_ms,updated_at_ms,source_conversation,source_message,source_at_ms,expires_on,engaged_on,manually_archived)
               VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?11,?15,?16,?17)",
        params![plan.card_id,id,note.key,note.text,normalize(&note.text),note.terms,note.importance,pinned,state,
            superseded_by,note.sent_at_ms,at,plan.conversation_id,note.message_id,note.expires_on,plan.today,manually_archived])?;
    Ok(())
}
