use rusqlite::{params, Connection, OptionalExtension};

use crate::api::character_memory::MemoryMaintenanceDto;
use crate::memory::input::{grounded, has, meta};
use crate::memory::lifecycle::{spacing, Event, Phase};
use crate::memory::observer::{Kind, Mode, Note, Observed, Plan, Topic};
#[cfg(test)]
use crate::memory::portrait::{Plan as PortraitPlan, Reflection};
use crate::memory::portrait::REFLECTION_THRESHOLD;
use crate::memory::terms::{normalize, terms};

use super::history::{block, history, quoted_messages, visible_threads, History};
use super::records::id;
use super::{changed, touch, valid_day, Activity, DbResult, Memory, Store, ROW_FIELDS};

const SYNC_SETTLE_MS: i64 = 1_400;
const OBSERVE_TURNS: u32 = 5;
// Bound an observer call, not the amount of live conversation the model sees.
const ARCHIVE_BATCH_TURNS: u32 = 16;

impl Store {
    pub(in crate::memory) fn observer_delay(
        &self,
        conversation: &str,
        card: &str,
        at: i64,
    ) -> DbResult<u64> {
        let last: Option<i64> = self
            .connect(None)?
            .query_row(
                "SELECT changed_at_ms FROM conversations
            WHERE conversation_id=?1 AND card_id=?2 AND deleted=0",
                params![conversation, card],
                |row| row.get(0),
            )
            .optional()?;
        Ok(last.map_or(0, |changed| {
            (SYNC_SETTLE_MS - at.saturating_sub(changed).max(0)).max(0) as u64
        }))
    }

    pub(in crate::memory) fn observation(
        &self,
        conversation: &str,
        card: &str,
        today: &str,
        at: i64,
        mode: Mode,
    ) -> DbResult<Option<Plan>> {
        valid_day(today)?;
        let mut conn = self.connect(None)?;
        let tx = conn.transaction()?;
        let Some(old) = history(&tx, conversation)?.filter(|row| row.card == card && !row.deleted)
        else {
            return Ok(None);
        };
        if !matches!(mode, Mode::Incremental { through: Some(_) })
            && at.saturating_sub(old.changed_at) < SYNC_SETTLE_MS
        {
            return Ok(None);
        }
        let Some(end) = boundary(&tx, conversation, &old, mode)? else {
            return Ok(None);
        };
        let (epoch, cutoff): (i64, i64) = tx.query_row(
            "SELECT epoch,cleared_at_ms FROM role_memory
            WHERE card_id=?1 AND deleted=0",
            [card],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let archive = matches!(mode, Mode::Archive { .. });
        let start = if archive {
            old.retained
        } else {
            // Latest completed turns are context for pronouns and mutual confirmations.
            old.retained.max(old.observed.saturating_sub(12))
        };
        let previous = if archive {
            visible_threads(&tx, conversation, &old.summary, old.retained, cutoff, today)?
        } else {
            Vec::new()
        };
        let mut messages = block(&tx, conversation, start, end, cutoff)?;
        // Quote IDs live in the durable chat rows, including messages indexed before v18.
        let data_dir = self.data_dir().parent().expect("Luna data directory");
        let user_ids: Vec<_> = messages
            .iter()
            .filter(|message| message.is_user && message.position >= old.observed)
            .map(|message| message.id.as_str())
            .collect();
        let quotes = crate::api::private_chat::observer_reply_targets(data_dir, conversation, &user_ids)?;
        if !quotes.is_empty() {
            let targets = quotes.values().map(String::as_str).collect();
            messages.extend(quoted_messages(&tx, conversation, start, cutoff, &targets)?);
            messages.sort_by_key(|message| message.position);
        }
        let topics = {
            // Give every newly observed user message some representation, including
            // short corrections late in a long batch.
            let tokens: std::collections::BTreeSet<_> = messages
                .iter()
                .filter(|m| m.is_user && m.position >= old.observed)
                .flat_map(|m| terms(&m.content).into_iter().take(24))
                .collect();
            let entity_tokens: Vec<String> = tokens
                .iter()
                .take(32)
                .map(|word| normalize(word))
                .filter(|word| word.chars().count() >= 2)
                .collect();
            let expression = tokens
                .into_iter()
                .take(256)
                .map(|word| format!("\"{word}\""))
                .collect::<Vec<_>>()
                .join(" OR ");
            let entity_json = serde_json::to_string(&entity_tokens)?;
            let mut query = tx.prepare_cached(&format!("WITH relevant AS MATERIALIZED (
                SELECT m.row_id,rank AS relevance FROM memory_fts JOIN memories m ON memory_fts.rowid=m.row_id
                WHERE memory_fts MATCH ?3 AND m.card_id=?1 AND m.retired=0 AND m.archived=0
                AND m.source_scope='dm'
                AND (expires_on IS NULL OR expires_on>=?2) ORDER BY rank LIMIT 36),
                entity_hits AS MATERIALIZED (
                SELECT DISTINCT m.row_id FROM memory_entities e
                JOIN json_each(?4) t ON e.entity=t.value
                JOIN memories m ON m.card_id=e.card_id AND m.note_id=e.note_id
                WHERE e.card_id=?1 AND m.retired=0 AND m.archived=0
                AND m.source_scope='dm'
                AND (m.expires_on IS NULL OR m.expires_on>=?2) LIMIT 24),
                recent AS (SELECT row_id FROM memories WHERE card_id=?1 AND retired=0 AND archived=0
                    AND source_scope='dm' AND kind IN (0,1)
                    AND (expires_on IS NULL OR expires_on>=?2) ORDER BY pinned DESC,updated_at_ms DESC LIMIT 32)
                SELECT {ROW_FIELDS} FROM memories m LEFT JOIN relevant r ON m.row_id=r.row_id
                LEFT JOIN entity_hits eh ON m.row_id=eh.row_id
                WHERE m.row_id IN (SELECT row_id FROM recent UNION SELECT row_id FROM relevant UNION SELECT row_id FROM entity_hits)
                ORDER BY pinned DESC,(r.row_id IS NOT NULL OR eh.row_id IS NOT NULL) DESC,r.relevance,updated_at_ms DESC LIMIT 48"))?;
            let rows = query.query_map(
                params![
                    card,
                    today,
                    if expression.is_empty() {
                        "\"\""
                    } else {
                        &expression
                    },
                    entity_json
                ],
                Memory::read,
            )?;
            rows.map(|row| {
                row.map(|note| {
                    let text = note.wire_text();
                    Topic {
                        id: note.id,
                        topic: note.topic,
                        text,
                    }
                })
            })
            .collect::<Result<_, _>>()?
        };
        Ok(Some(Plan {
            card: card.to_owned(),
            conversation: conversation.to_owned(),
            epoch,
            history_version: old.version,
            retained: old.retained,
            observed: old.observed,
            end,
            messages,
            quotes,
            previous,
            topics,
            mode,
            today: today.to_owned(),
        }))
    }

    pub(in crate::memory) fn pending_observations(
        &self,
        card: &str,
    ) -> DbResult<Vec<(String, u32)>> {
        let conn = self.connect(None)?;
        let mut query = conn.prepare_cached("SELECT conversation_id,ready_count FROM conversations
            WHERE card_id=?1 AND deleted=0 AND ready_count>observed_count ORDER BY changed_at_ms,conversation_id")?;
        let rows = query.query_map([card], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub(in crate::memory) fn commit_observation(
        &self,
        plan: &Plan,
        result: Observed,
        at: i64,
        request: Option<u32>,
    ) -> DbResult<MemoryMaintenanceDto> {
        self.write(request, |tx| {
            let current_epoch: Option<i64> = tx.query_row("SELECT epoch FROM role_memory
                WHERE card_id=?1 AND deleted=0", [&plan.card], |row| row.get(0)).optional()?;
            let Some(mut old) = history(tx, &plan.conversation)? else { return Ok(MemoryMaintenanceDto::default()); };
            if current_epoch != Some(plan.epoch) || old.deleted || old.card != plan.card || old.version != plan.history_version
                || old.observed != plan.observed || old.retained != plan.retained || plan.end > old.ready {
                return Ok(MemoryMaintenanceDto::default());
            }
            let mut reflection_due = false;
            let mut durable_changed = false;
            let aftereffect = crate::memory::observer::aftereffect_hint(&result.notes);
            if !result.notes.is_empty() {
                let clock = Activity::read(tx, &plan.card, &plan.today)?;
                let mut notes = result.notes;
                notes.sort_by_key(|note| note.at);
                for note in notes {
                    durable_changed |= persist(tx, plan, note, &clock, at)?;
                }
                if durable_changed {
                    let manual: bool = tx.query_row("SELECT manual_impression FROM role_memory WHERE card_id=?1",
                        [&plan.card], |row| row.get(0))?;
                    reflection_due = !manual && portrait_candidates(tx, &plan.card, &clock, false)?.0 >= REFLECTION_THRESHOLD;
                }
            }
            if let Some((mood, tone, note_at)) = aftereffect {
                let _ = crate::living_timeline::record_observer_aftereffect(
                    tx,
                    &plan.card,
                    mood,
                    tone,
                    note_at,
                )?;
            }
            if !result.expressions.is_empty() {
                let batch_key = format!("{}:{}", plan.conversation, plan.observed);
                crate::memory::expressions::persist(
                    tx,
                    crate::memory::ExpressionScope::Dm,
                    &plan.card,
                    &batch_key,
                    &result.expressions,
                    at,
                )?;
            }
            tx.execute("DELETE FROM recent_states WHERE card_id=?1 AND expires_at_ms<=?2", params![plan.card,at])?;
            old.observed = old.observed.max(plan.end);
            let archive = matches!(plan.mode, Mode::Archive { .. });
            if archive {
                old.retained = plan.end;
                old.summary = serde_json::to_string(&result.threads)?;
            }
            tx.execute("UPDATE conversations SET retained_start=?2,observed_count=?3,rolling_summary=?4 WHERE conversation_id=?1",
                params![plan.conversation,old.retained,old.observed,old.summary])?;
            if durable_changed { changed(tx, &plan.card, at)?; } else { touch(tx, &plan.card, at)?; }
            Ok(MemoryMaintenanceDto { committed:true, has_more:archive || boundary(tx, &plan.conversation, &old, plan.mode)?.is_some(),
                reflection_due })
        })
    }

    #[cfg(test)]
    pub(in crate::memory) fn portrait(
        &self,
        card: &str,
        today: &str,
        idle: bool,
        force: bool,
    ) -> DbResult<Option<PortraitPlan>> {
        valid_day(today)?;
        self.ensure_role(card)?;
        let mut conn = self.connect(None)?;
        let tx = conn.transaction()?;
        let (revision, manual, stored): (i64, bool, String) = tx.query_row(
            "SELECT revision,manual_impression,impression
            FROM role_memory WHERE card_id=?1 AND deleted=0",
            [card],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        if manual {
            return Ok(None);
        }
        let clock = Activity::read(&tx, card, today)?;
        let super::records::PortraitStatus { text: previous, sources, newly_faded: faded_sources } =
            super::records::portrait_status(&tx, card, today, &clock)?;
        let stale = stored != previous || !faded_sources.is_empty();
        let (points, mut notes) = portrait_candidates(&tx, card, &clock, stale)?;
        if points < REFLECTION_THRESHOLD
            && !(force && (points > 0 || stored != previous))
            && !(stale && !notes.is_empty() && (idle || force))
        {
            if idle && !stored.is_empty() && previous.is_empty() {
                notes.clear();
            } else {
                return Ok(None);
            }
        }
        // Corroborating details never qualify a pass on their own.
        if notes.iter().any(|n| n.pending) {
            add_related_days(&tx, card, &clock, &mut notes)?;
        }
        // A prior impression must not smuggle dormant or out-of-window sources back in.
        let prior_supported = !sources.is_empty() && sources.iter().all(|id| {
            notes.iter().any(|note| note.id == *id && note.state(&clock).phase() == Phase::Active)
        });
        Ok(Some(PortraitPlan {
            card: card.to_owned(),
            revision,
            previous,
            prior_supported,
            faded_sources,
            notes,
            activity: clock,
        }))
    }

    #[cfg(test)]
    pub(in crate::memory) fn commit_portrait(
        &self,
        plan: &PortraitPlan,
        output: Reflection,
        at: i64,
        request: Option<u32>,
    ) -> DbResult<bool> {
        self.write(request, |tx| {
            let updated = tx.execute(
                "UPDATE role_memory SET impression=coalesce(?3,impression),revision=revision+1,
                updated_at_ms=max(updated_at_ms+1,?4) WHERE card_id=?1 AND revision=?2
                AND deleted=0 AND manual_impression=0",
                params![plan.card, plan.revision, output.impression, at],
            )?;
            if updated == 0 {
                return Ok(false);
            }
            if output.impression.is_some() {
                tx.execute(
                    "DELETE FROM portrait_sources WHERE card_id=?1",
                    [&plan.card],
                )?;
                for id in output.sources {
                    let faded = plan.notes.iter().any(|n| n.id == id && n.state(&plan.activity).phase() != Phase::Active);
                    tx.execute("INSERT INTO portrait_sources(card_id,note_id,faded_at_reflection) VALUES(?1,?2,?3)",
                        params![plan.card,id,faded])?;
                }
            } else {
                // A no-change reply also acknowledges dormant sources omitted from
                // the prompt. Otherwise every subsequent idle pass would pay again.
                for id in &plan.faded_sources {
                    tx.execute("UPDATE portrait_sources SET faded_at_reflection=1 WHERE card_id=?1 AND note_id=?2",
                        params![plan.card,id])?;
                }
            }
            let mut prepared = tx.prepare_cached(
                "UPDATE memories SET pending=0 WHERE card_id=?1 AND note_id=?2 AND pending=1",
            )?;
            for note in &plan.notes {
                prepared.execute(params![plan.card, note.id])?;
            }
            Ok(true)
        })
    }
}

const PORTRAIT_LIMIT: usize = 24;

// Use the same supersession rule as live recall. A resolved issue must not
// become a permanent trait just because the earlier note was more salient.
pub(in crate::memory) fn portrait_source() -> String {
    let current = crate::memory::continuity::current_state(&i64::MAX.to_string());
    format!("m.source_scope='dm' AND m.archived=0 AND m.retired=0 AND m.kind IN (0,1)
        AND m.expires_on IS NULL AND {current}")
}

#[cfg(test)]
fn add_related_days(
    conn: &Connection,
    card: &str,
    activity: &Activity,
    notes: &mut Vec<Memory>,
) -> DbResult<()> {
    let limit = PORTRAIT_LIMIT.min(notes.len() + 4);
    if notes.len() == limit {
        return Ok(());
    }
    let mut query = conn.prepare_cached(&format!(
        "SELECT {ROW_FIELDS} FROM memories m WHERE m.card_id=?1 AND {}
         AND importance=3 AND emotion<4 AND pinned=0 AND evidence_count=1
         ORDER BY source_at_ms DESC,row_id DESC LIMIT 40", portrait_source()
    ))?;
    let anchors = notes.len();
    for row in query.query_map([card], Memory::read)? {
        let detail = row?;
        if detail.state(activity).phase() != Phase::Active
            || meta(&detail.content)
            || notes.iter().any(|n| n.subject == detail.subject && n.normalized == detail.normalized)
        {
            continue;
        }
        if notes[..anchors].iter().any(|n| {
            n.pending && n.subject == detail.subject && n.evidence_on != detail.evidence_on
                && (n.topic == detail.topic || crate::memory::terms::words_share(&n.content, &detail.content))
        }) {
            notes.push(detail);
            if notes.len() == limit {
                break;
            }
        }
    }
    Ok(())
}

fn portrait_candidates(
    conn: &Connection,
    card: &str,
    activity: &Activity,
    reconsider: bool,
) -> DbResult<(u32, Vec<Memory>)> {
    let mut query = conn.prepare_cached(&format!("SELECT {ROW_FIELDS},EXISTS(SELECT 1 FROM portrait_sources p WHERE p.card_id=m.card_id AND p.note_id=m.note_id) AS was_source FROM memories m
        WHERE m.card_id=?1 AND {}
        AND (pinned=1 OR importance>=4 OR evidence_count>=2 OR (importance>=3 AND emotion>=4) OR was_source)
        ORDER BY pinned DESC,pending DESC,was_source DESC,importance+emotion+min(evidence_count-1,3) DESC,updated_at_ms DESC
        LIMIT 80", portrait_source()))?;
    let mut points = 0;
    let mut eligible = Vec::new();
    for row in query.query_map([card], |r| {
        Ok((Memory::read(r)?, r.get::<_, bool>("was_source")?))
    })? {
        let (note, was_source) = row?;
        let phase = note.state(activity).phase();
        let retained = was_source && (phase == Phase::Active || reconsider && phase == Phase::Faded);
        let eligible_now = note.portrait_eligible(activity);
        if (eligible_now || retained) && !meta(&note.wire_text()) {
            if note.pending && eligible_now {
                points += note.salience();
            }
            eligible.push(note);
            if eligible.len() == PORTRAIT_LIMIT {
                break;
            }
        }
    }
    Ok((points, eligible))
}

fn boundary(
    conn: &Connection,
    conversation: &str,
    history: &History,
    mode: Mode,
) -> DbResult<Option<u32>> {
    let start = if matches!(mode, Mode::Archive { .. }) {
        history.retained
    } else {
        history.observed
    };
    let ready = match mode {
        Mode::Incremental { through: Some(end) } => end.min(history.ready),
        _ => history.ready,
    };
    if start >= ready {
        return Ok(None);
    }
    let position = |offset: u32| -> rusqlite::Result<Option<u32>> {
        conn.prepare_cached(
            "SELECT position FROM chat_messages WHERE conversation_id=?1
            AND starts_turn=1 AND position>=?2 AND position<?3 ORDER BY position LIMIT 1 OFFSET ?4",
        )?
        .query_row(params![conversation, start, ready, offset], |row| {
            row.get(0)
        })
        .optional()
    };
    if let Mode::Archive { threshold } = mode {
        let end = position(ARCHIVE_BATCH_TURNS)?;
        let mut query = conn.prepare_cached("SELECT position,starts_turn,CASE WHEN recalled=0 THEN
            length(CAST(content AS BLOB))/4+length(content)/4+6+image_count*256 ELSE 0 END
            FROM chat_messages WHERE conversation_id=?1 AND position>=?2 AND position<?3 ORDER BY position DESC")?;
        let mut rows = query.query(params![conversation, start, ready])?;
        let target = u64::from(threshold) * 2 / 3;
        let (mut retained, mut boundary) = (0, None);
        while let Some(row) = rows.next()? {
            retained += u64::try_from(row.get::<_, i64>(2)?.max(0)).unwrap_or(0);
            if retained >= u64::from(threshold) {
                // Never discard the most recent complete exchange, even when
                // a single oversized turn accounts for the entire threshold.
                return Ok(boundary.map(|tail| end.map_or(tail, |cap| cap.min(tail))));
            }
            if (retained <= target || boundary.is_none()) && row.get::<_, bool>(1)? {
                boundary = Some(row.get::<_, u32>(0)?);
            }
        }
        return Ok(None);
    }
    if position(OBSERVE_TURNS - 1)?.is_some() {
        return Ok(Some(position(OBSERVE_TURNS)?.unwrap_or(ready)));
    }
    Ok(matches!(mode, Mode::Incremental { through: Some(_) }).then_some(ready))
}

fn persist(
    conn: &Connection,
    plan: &Plan,
    note: Note,
    activity: &Activity,
    at: i64,
) -> DbResult<bool> {
    if note
        .expires_on
        .as_ref()
        .is_some_and(|date| date < &plan.today)
    {
        return Ok(false);
    }
    let key = normalize(&note.text)
        + &note
            .role_quote
            .as_deref()
            .map(normalize)
            .unwrap_or_default();
    let mut find = conn.prepare_cached(&format!(
        "SELECT {ROW_FIELDS} FROM memories m
        WHERE card_id=?1 AND kind=?2 AND retired=0 AND source_scope='dm'
        AND (normalized=?3 OR (topic=?4 AND EXISTS(
            SELECT 1 FROM memory_evidence e WHERE e.card_id=m.card_id AND e.note_id=m.note_id
            AND e.conversation_id=?5 AND e.message_id=?6)))
        ORDER BY pinned DESC,updated_at_ms DESC LIMIT 1"
    ))?;
    let anchor_id = if note.kind == Kind::SelfEvent {
        note.role_id.as_deref().unwrap_or("")
    } else {
        &note.user_id
    };
    let mut existing = find
        .query_row(
            params![plan.card, note.kind as u8, key, note.topic, plan.conversation, anchor_id],
            Memory::read,
        )
        .optional()?;
    if let (None, Some(id)) = (&existing, &note.corroborates) {
        existing = conn
            .prepare_cached(&format!(
                "SELECT {ROW_FIELDS} FROM memories m
            WHERE card_id=?1 AND note_id=?2 AND retired=0 AND kind=0 AND subject=?3 AND topic=?4
            AND source_scope='dm'"
            ))?
            .query_row(
                params![plan.card, id, note.subject, note.topic],
                Memory::read,
            )
            .optional()?
            .filter(|old| same_claim(&old.content, &note.text));
    }
    if let Some(old) = existing {
        let mut inserted = if !note.user_id.is_empty() {
            link(conn, plan, &old.id, &note.user_id)?
        } else {
            false
        };
        for evidence in [&note.role_id, &note.context_id].into_iter().flatten() {
            inserted |= link(conn, plan, &old.id, evidence)?;
        }
        let is_private = old.is_private || note.is_private;
        let emotion = if note.emotion >= 4 { old.emotion.max(note.emotion) } else { old.emotion };
        let group_summary = if !is_private && emotion < 4 && note.kind != Kind::SelfEvent {
            old.group_summary.as_ref().or_else(|| {
                (old.normalized == key).then_some(note.group_summary.as_ref()).flatten()
            })
        } else {
            None
        };
        let privacy_changed = is_private != old.is_private
            || emotion != old.emotion
            || group_summary != old.group_summary.as_ref();
        if privacy_changed {
            conn.execute("UPDATE memories SET is_private=?3,emotion=?4,group_summary=?5
                WHERE card_id=?1 AND note_id=?2", params![plan.card,old.id,is_private,emotion,group_summary])?;
        }
        if old.archived || old.pinned || !inserted || note.day <= old.evidence_on {
            return Ok(privacy_changed);
        }
        let strength_on = old.strength_on.as_str().max(&note.day);
        let state = activity
            .age_until(old.state, &old.strength_on, strength_on)
            .apply(Event::Evidence {
                separation_days: spacing(&old.evidence_on, &note.day),
            });
        let terms = old
            .terms
            .split_ascii_whitespace()
            .chain(note.terms.split_ascii_whitespace())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(" ");
        let tags = old
            .tags
            .split_ascii_whitespace()
            .chain(note.tags.split_ascii_whitespace())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .take(6)
            .collect::<Vec<_>>()
            .join(" ");
        conn.execute(
            "UPDATE memories SET strength=?3,strength_on=?4,evidence_count=?5,evidence_on=?6,
            importance=max(importance,?7),emotion=max(emotion,?8),pending=1,updated_at_ms=?9,
            terms=?11,tags=?12,source_at_ms=max(source_at_ms,?10) WHERE card_id=?1 AND note_id=?2",
            params![
                plan.card,
                old.id,
                state.strength,
                strength_on,
                state.evidence,
                note.day,
                note.importance,
                note.emotion,
                at,
                note.at,
                terms,
                tags
            ],
        )?;
        return Ok(true);
    }
    let mut is_private = note.is_private;
    let mut review = false;
    if let Some(ref id) = note.replaces {
        let previous_privacy: Option<bool> = conn.query_row(
            "UPDATE memories SET retired=1,pending=0,updated_at_ms=?4
            WHERE card_id=?1 AND note_id=?2 AND kind=0 AND retired=0 AND origin<>1 AND pinned=0 AND archived=0
            AND NOT EXISTS(SELECT 1 FROM note_context WHERE card_id=?1 AND note_id=?2 AND phase='edited')
            AND subject=?3 AND source_at_ms<?5 AND topic=?6 AND source_scope='dm'
            RETURNING is_private",
            params![plan.card, id, note.subject, at, note.at, note.topic],
            |row| row.get(0),
        ).optional()?;
        if let Some(private) = previous_privacy {
            is_private |= private;
        } else {
            // Keep the user's protected value in force. The alternative is visible
            // only in the vault, never to recall or to a group before confirmation.
            review = conn.query_row("SELECT EXISTS(SELECT 1 FROM memories WHERE card_id=?1 AND note_id=?2
                AND kind=0 AND subject=?3 AND topic=?4 AND source_at_ms<?5 AND source_scope='dm'
                AND retired=0 AND archived=0 AND (pinned=1 OR origin=1 OR EXISTS(
                    SELECT 1 FROM note_context WHERE card_id=?1 AND note_id=?2 AND phase='edited')))",
                params![plan.card,id,note.subject,note.topic,note.at], |row| row.get(0))?;
            if !review {
                return Ok(false);
            }
            is_private = true;
        }
    }
    let group_summary = note.group_summary.filter(|_| !is_private);
    let id = id()?;
    conn.execute("INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,tags,
        importance,emotion,expires_on,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,
        pending,role_quote,role_first,event_on,is_private,group_summary,self_contained)
        VALUES(?1,?2,?3,0,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?13,?15,?15,1,?16,?17,?18,?19,?20,?21)",
        params![plan.card,id,note.kind as u8,note.topic,note.subject,note.text,key,note.terms,note.tags,note.importance,note.emotion,
            note.expires_on,note.at,at,note.day,note.role_quote,note.role_first,note.event_on,is_private,group_summary,note.self_contained])?;
    let row_id = conn.last_insert_rowid();
    if review {
        conn.execute(
            "UPDATE memories SET archived=1,pending=0 WHERE card_id=?1 AND note_id=?2",
            params![plan.card, id],
        )?;
    }
    let phase = if review {
        Some("review")
    } else {
        note.phase
            .as_deref()
            .or(note.replaces.as_ref().map(|_| "update"))
    };
    if let Some(phase) = phase {
        conn.execute(
            "INSERT INTO note_context(card_id,note_id,phase,previous_id) VALUES(?1,?2,?3,?4)",
            params![plan.card, id, phase, note.replaces],
        )?;
        if matches!(phase, "open" | "closed" | "boundary") {
            conn.execute(
                "UPDATE memories SET checkin_delivery=NULL,checkin_lease_ms=NULL
                WHERE card_id=?1 AND subject=?2 AND topic=?3 AND kind=?4 AND source_scope='dm'
                AND checkin_lease_ms IS NOT NULL AND (source_at_ms,row_id)<(?5,?6)",
                params![
                    plan.card,
                    note.subject,
                    note.topic,
                    note.kind as u8,
                    note.at,
                    row_id
                ],
            )?;
        }
    }
    if !note.user_id.is_empty() {
        link(conn, plan, &id, &note.user_id)?;
    }
    for evidence in [&note.role_id, &note.context_id].into_iter().flatten() {
        link(conn, plan, &id, evidence)?;
    }
    let mut entities = conn
        .prepare_cached("INSERT INTO memory_entities(card_id,entity,note_id) VALUES(?1,?2,?3)")?;
    for entity in &note.entities {
        entities.execute(params![plan.card, entity, id])?;
    }
    Ok(true)
}

fn link(conn: &Connection, plan: &Plan, id: &str, message: &str) -> DbResult<bool> {
    Ok(conn.execute(
        "INSERT OR IGNORE INTO memory_evidence(card_id,note_id,conversation_id,message_id)
        VALUES(?1,?2,?3,?4)",
        params![plan.card, id, plan.conversation, message],
    )? != 0)
}

fn same_claim(previous: &str, later: &str) -> bool {
    let negation = |text: &str| {
        has(
            &text.to_lowercase(),
            &[
                "不",
                "从没",
                "没有",
                "从未",
                " not ",
                "n't ",
                "never ",
                "no longer",
            ],
        )
    };
    let old = terms(previous);
    let new = terms(later);
    negation(previous) == negation(later)
        && old.intersection(&new).count() >= 2
        && grounded(previous, &[later])
        && grounded(later, &[previous])
}
