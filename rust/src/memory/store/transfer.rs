use super::{
    records::{id, revisions},
    valid_day, DbResult, Store,
};
use crate::api::character_memory::{MemoryBatch, MemoryPreview, PortableMemory as Note};
use crate::memory::{
    calendar::day,
    input::subject_boundary,
    terms::{index, normalize, topic_key},
    transfer::validate,
};
use rusqlite::{params, Connection};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

fn unique(db: &Connection, card: &str, notes: Vec<Note>) -> DbResult<MemoryPreview> {
    // Punctuation can be meaningful (e.g. 1.5 vs 15). Only skip exact matches.
    let mut seen: HashSet<Rc<str>> = HashSet::new();
    let mut topics: HashMap<String, Rc<str>> = HashMap::new();
    let mut query = db.prepare_cached(
        "SELECT content,topic FROM memories WHERE card_id=?1 AND source_scope='dm'
         AND retired=0 ORDER BY source_at_ms,row_id",
    )?;
    let mut rows = query.query([card])?;
    while let Some(row) = rows.next()? {
        let raw = row.get_ref(0)?.as_str()?;
        let content: Rc<str> = Rc::from(raw.trim());
        seen.insert(Rc::clone(&content));
        topics.insert(row.get::<_, String>(1)?, content);
    }
    let mut preview = MemoryPreview {
        entries: vec![],
        skipped: 0,
    };
    for mut note in notes {
        let trimmed = note.content.trim();
        if trimmed.len() != note.content.len() {
            note.content = trimmed.to_owned();
        }
        validate(&note)?;
        let content: Rc<str> = Rc::from(note.content.as_str());
        if !seen.insert(Rc::clone(&content)) {
            preview.skipped += 1;
            continue;
        }
        if !note.topic.is_empty() && !note.archived {
            note.conflict = topics
                .insert(topic_key(&note.topic), content)
                .map(|old| old.to_string());
        }
        preview.entries.push(note);
    }
    Ok(preview)
}

// A later edit, pin, archive or new chat evidence makes the note independent.
const UNCHANGED: &str = "m.retired=0 AND m.updated_at_ms=i.imported AND NOT EXISTS(SELECT 1 FROM memory_evidence e WHERE e.card_id=m.card_id AND e.note_id=m.note_id)";
impl Store {
    pub(crate) fn preview_notes(&self, card: &str, notes: Vec<Note>) -> DbResult<MemoryPreview> {
        self.ensure_role(card)?;
        self.read_with(|db| unique(db, card, notes))
    }
    pub(crate) fn import_notes(
        &self,
        card: &str,
        entries: Vec<Note>,
        today: &str,
        at: i64,
    ) -> DbResult<u32> {
        valid_day(today)?;
        self.ensure_role(card)?;
        self.write(None, |tx| {
            // Recheck duplicates under the writer lock; the preview is not a snapshot.

            let notes = unique(tx, card, entries)?.entries;
            if notes.is_empty() {
                return Ok(0);
            }
            let batch = id()?;
            let mut insert = tx.prepare_cached(
                "INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,
                 terms,importance,archived,created_at_ms,updated_at_ms,source_at_ms,strength_on,
                 evidence_on,is_private,self_contained,expires_on)
                 VALUES(?1,?2,0,0,?3,?4,?5,?6,?7,?8,?9,?10,?10,?11,?12,?13,1,1,?14)",
            )?;
            let mut context = tx.prepare_cached(
                "INSERT INTO note_context(card_id,note_id,phase) VALUES(?1,?2,?3)",
            )?;
            let mut track = tx.prepare_cached("INSERT INTO memory_imports VALUES(?1,?2,?3,?4)")?;
            for n in &notes {
                let key = format!("import:{}", id()?);
                let date = n.date.as_deref().unwrap_or("");
                // Unknown chronology sorts before live evidence, never as a new event.
                let source = day(date).filter(|_| date < today).map_or(0, |d| {
                    d.and_time(chrono::NaiveTime::MIN)
                        .and_utc()
                        .timestamp_millis()
                });
                let normalized = normalize(&n.content);
                let topic = if n.topic.is_empty() {
                    normalized.chars().take(48).collect()
                } else {
                    topic_key(&n.topic)
                };
                insert.execute(params![
                    card,
                    key,
                    topic,
                    subject_boundary(&n.content).unwrap_or_default(),
                    n.content,
                    normalized,
                    index(&[&n.content, &topic]),
                    n.importance,
                    n.archived,
                    at,
                    source,
                    today,
                    date,
                    n.expires_on
                ])?;
                track.execute(params![card, key, batch, at])?;
                if !n.phase.is_empty() {
                    context.execute(params![card, key, n.phase])?;
                }
            }
            revisions(tx, card, at)?;
            Ok(notes.len() as u32)
        })
    }
    pub(crate) fn batches(&self, card: &str) -> DbResult<Vec<MemoryBatch>> {
        self.read_with(|db| {
            let mut q = db.prepare(&format!(
                "SELECT i.batch,i.imported,count(*) FROM memory_imports i
                 JOIN memories m USING(card_id,note_id) WHERE i.card_id=?1 AND {UNCHANGED}
                 GROUP BY i.batch ORDER BY i.imported DESC"
            ))?;
            let batches = q
                .query_map([card], |r| {
                    Ok(MemoryBatch {
                        id: r.get(0)?,
                        imported: r.get(1)?,
                        count: r.get(2)?,
                    })
                })?
                .collect::<Result<_, _>>()?;
            Ok(batches)
        })
    }
    pub(crate) fn undo_notes(&self, card: &str, batch: &str, at: i64) -> DbResult<u32> {
        self.write(None, |tx| {
            let targets = format!(
                "SELECT m.note_id FROM memory_imports i JOIN memories m USING(card_id,note_id)
                 WHERE i.card_id=?1 AND i.batch=?2 AND {UNCHANGED}"
            );
            let cleared = tx.execute(&format!(
                "UPDATE role_memory SET impression='' WHERE card_id=?1 AND manual_impression=0 AND impression<>''
                 AND EXISTS(SELECT 1 FROM portrait_sources WHERE card_id=?1 AND note_id IN ({targets}))"
            ),params![card,batch])?;
            if cleared > 0 {
                tx.execute("DELETE FROM portrait_sources WHERE card_id=?1", [card])?;
            }
            tx.execute(&format!(
                "DELETE FROM dream_topics WHERE card_id=?1 AND EXISTS(
                     SELECT 1 FROM dream_topic_sources s
                     WHERE s.card_id=dream_topics.card_id AND s.slug=dream_topics.slug
                       AND s.source_type='note' AND s.source_id IN ({targets})
                 )"
            ),params![card,batch])?;
            let count=tx.execute(&format!("DELETE FROM memories WHERE card_id=?1 AND note_id IN ({targets})"),params![card,batch])?;
            if cleared > 0 {
                let portrait_sql = crate::memory::store::portrait_source();
                tx.execute(
                    &format!(
                        "UPDATE memories SET pending=1
                         WHERE card_id=?1 AND note_id=(
                             SELECT m.note_id FROM memories m
                             WHERE m.card_id=?1 AND ({portrait_sql})
                             ORDER BY m.pinned DESC,
                                      m.importance + m.emotion + min(m.evidence_count - 1, 3) DESC,
                                      m.updated_at_ms DESC
                             LIMIT 1
                         )"
                    ),
                    [card],
                )?;
            }
            if count>0 {revisions(tx,card,at)?;}
            Ok(count as u32)
        })
    }
    pub(crate) fn export_notes(&self, card: &str, plain: bool, today: &str) -> DbResult<String> {
        valid_day(today)?;
        self.ensure_role(card)?;
        self.read_with(|db| {
            let mut q = db.prepare(
                "SELECT m.content,m.evidence_on,m.importance,m.archived,m.topic,c.phase,m.expires_on
                 FROM memories m LEFT JOIN note_context c USING(card_id,note_id)
                 WHERE m.card_id=?1 AND m.retired=0 AND m.source_scope='dm'
                 AND (m.expires_on IS NULL OR m.expires_on>=?2) AND c.phase IS NOT 'review'
                 ORDER BY m.source_at_ms,m.row_id",
            )?;
            let mut notes = Vec::new();
            let mut rows = q.query(params![card, today])?;
            while let Some(r) = rows.next()? {
                let date: String = r.get(1)?;
                let topic: String = r.get(4)?;
                let phase = r.get::<_, Option<String>>(5)?.unwrap_or_default();
                let n = Note {
                    content: r.get(0)?,
                    expires_on: r.get(6)?,
                    date: (!date.is_empty()).then_some(date),
                    importance: r.get(2)?,
                    archived: r.get(3)?,
                    topic: if topic.starts_with("manual:") {
                        String::new()
                    } else {
                        topic
                    },
                    phase: if matches!(phase.as_str(), "bond" | "boundary") {
                        phase
                    } else {
                        String::new()
                    },
                    conflict: None,
                };
                validate(&n)?;
                notes.push(n);
            }
            if notes.is_empty() {
                return Err("暂无可导出的私聊记忆".into());
            }
            if plain {
                return Ok(notes
                    .iter()
                    .map(|n| n.content.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"));
            }
            Ok(serde_json::to_string_pretty(
                &serde_json::json!({"format":"luna.memory.v1","memories":notes}),
            )?)
        })
    }
}
