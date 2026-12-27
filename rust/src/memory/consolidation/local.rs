//! Deterministic $0 offline maintenance, candidate clustering, and exact dedup.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension, Transaction};

use super::{
    new_run_id, ConflictPair, DuplicateCluster, LocalMaintenanceReport, TopicSummaryRow,
    AUTO_DREAM_THROTTLE_MS, MAX_CLUSTER_CANDIDATES, MAX_CONFLICT_PAIRS, MAX_VAULT_SCAN,
};
use crate::memory::input::meta;
use crate::memory::store::{
    changed, recompute_card_is_current, valid_day, Activity, DbResult, Memory, Store, ROW_FIELDS,
};
use crate::memory::terms::normalize;

pub(super) fn note_is_protected(note: &Memory, edited_ids: &HashSet<String>) -> bool {
    note.pinned || note.origin == 1 || edited_ids.contains(&note.id)
}

pub(super) fn load_edited_ids(conn: &Connection, card: &str) -> DbResult<HashSet<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT note_id FROM note_context WHERE card_id=?1 AND phase='edited'",
    )?;
    let rows = stmt.query_map([card], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn char_bigrams(text: &str) -> HashSet<(char, char)> {
    let chars: Vec<char> = normalize(text).chars().collect();
    if chars.len() < 2 {
        return HashSet::new();
    }
    chars.windows(2).map(|w| (w[0], w[1])).collect()
}

fn jaccard(a: &HashSet<(char, char)>, b: &HashSet<(char, char)>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count() as f64;
    let union = a.union(b).count() as f64;
    if union == 0.0 {
        0.0
    } else {
        inter / union
    }
}

pub(super) fn load_note_entities(
    conn: &Connection,
    card: &str,
) -> DbResult<HashMap<String, HashSet<String>>> {
    let mut map: HashMap<String, HashSet<String>> = HashMap::new();
    let mut stmt = conn.prepare_cached(
        "SELECT note_id, entity FROM memory_entities WHERE card_id=?1",
    )?;
    for row in stmt.query_map([card], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (note_id, entity) = row?;
        map.entry(note_id).or_default().insert(entity);
    }
    Ok(map)
}

pub(super) fn detect_candidates(
    notes: &[Memory],
    entities: &HashMap<String, HashSet<String>>,
) -> (Vec<DuplicateCluster>, Vec<ConflictPair>) {
    let bigrams: Vec<_> = notes.iter().map(|n| char_bigrams(&n.content)).collect();
    let mut seen_cluster = HashSet::new();
    let mut clusters = Vec::new();
    let mut conflicts = Vec::new();

    for i in 0..notes.len() {
        let a = &notes[i];
        let mut group = Vec::new();
        for j in (i + 1)..notes.len() {
            let b = &notes[j];
            if a.kind != b.kind {
                continue;
            }
            let same_topic_subject = !a.topic.is_empty()
                && a.topic == b.topic
                && a.subject == b.subject;
            let shared_entity = entities.get(&a.id).zip(entities.get(&b.id)).is_some_and(
                |(ea, eb)| ea.intersection(eb).next().is_some(),
            );
            let sim = jaccard(&bigrams[i], &bigrams[j]);
            if sim >= 0.55 || (a.normalized == b.normalized && !a.normalized.is_empty()) {
                if !seen_cluster.contains(&j) {
                    group.push(j);
                }
            } else if conflicts.len() < MAX_CONFLICT_PAIRS
                && (same_topic_subject || (shared_entity && sim >= 0.15))
                && a.normalized != b.normalized
            {
                let (older, newer) = if a.created_at <= b.created_at {
                    (a, b)
                } else {
                    (b, a)
                };
                conflicts.push(ConflictPair {
                    older_id: older.id.clone(),
                    newer_id: newer.id.clone(),
                    topic: older.topic.clone(),
                    subject: older.subject.clone(),
                });
            }
        }
        if !group.is_empty() && clusters.len() < MAX_CLUSTER_CANDIDATES {
            let mut ids = vec![a.id.clone()];
            seen_cluster.insert(i);
            for j in group {
                seen_cluster.insert(j);
                ids.push(notes[j].id.clone());
            }
            clusters.push(DuplicateCluster { ids });
        }
    }
    (clusters, conflicts)
}

pub(super) fn load_existing_topics(conn: &Connection, card: &str) -> DbResult<Vec<TopicSummaryRow>> {
    let mut stmt = conn.prepare_cached(
        "SELECT slug, title, summary, updated_at_ms
         FROM dream_topics WHERE card_id=?1
         ORDER BY display_order ASC, updated_at_ms DESC, slug ASC",
    )?;
    let rows = stmt.query_map([card], |r| {
        Ok(TopicSummaryRow {
            slug: r.get(0)?,
            title: r.get(1)?,
            summary: r.get(2)?,
            updated_at_ms: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(super) fn load_consolidation_notes(
    conn: &Connection,
    card: &str,
    today: &str,
) -> DbResult<Vec<Memory>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {ROW_FIELDS} FROM memories m
         WHERE m.card_id=?1 AND m.source_scope='dm' AND m.retired=0 AND m.archived=0
         AND m.kind IN (0,1)
         AND (m.expires_on IS NULL OR m.expires_on>=?2)
         AND NOT EXISTS (
             SELECT 1 FROM note_context c
             WHERE c.card_id=m.card_id AND c.note_id=m.note_id AND c.phase='review'
         )
         ORDER BY m.pinned DESC, m.pending DESC,
                  m.importance + m.emotion + min(m.evidence_count - 1, 3) DESC,
                  m.updated_at_ms DESC
         LIMIT ?3"
    ))?;
    let rows = stmt.query_map(params![card, today, MAX_VAULT_SCAN as i64], Memory::read)?;
    let mut out = Vec::new();
    for row in rows {
        let note = row?;
        if !meta(&note.wire_text()) {
            out.push(note);
        }
    }
    Ok(out)
}

pub(in crate::memory) fn has_consolidation_notes(
    conn: &Connection,
    card: &str,
    today: &str,
) -> DbResult<bool> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {ROW_FIELDS} FROM memories m
         WHERE m.card_id=?1 AND m.source_scope='dm' AND m.retired=0 AND m.archived=0
         AND m.kind IN (0,1)
         AND (m.expires_on IS NULL OR m.expires_on>=?2)
         AND NOT EXISTS (
             SELECT 1 FROM note_context c
             WHERE c.card_id=m.card_id AND c.note_id=m.note_id AND c.phase='review'
         )
         ORDER BY m.pinned DESC, m.pending DESC,
                  m.importance + m.emotion + min(m.evidence_count - 1, 3) DESC,
                  m.updated_at_ms DESC
         LIMIT ?3"
    ))?;
    let rows = stmt.query_map(params![card, today, MAX_VAULT_SCAN as i64], Memory::read)?;
    for row in rows {
        if !meta(&row?.wire_text()) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn merge_notes_tx(
    tx: &Transaction<'_>,
    card: &str,
    keep_id: &str,
    drop_id: &str,
    today: &str,
    at: i64,
    edited: &HashSet<String>,
) -> DbResult<bool> {
    if keep_id == drop_id {
        return Ok(false);
    }
    let read_sql = format!(
        "SELECT {ROW_FIELDS} FROM memories m
         WHERE m.card_id=?1 AND m.note_id=?2 AND m.retired=0 AND m.archived=0 AND m.source_scope='dm'"
    );
    let Some(keep) = tx
        .query_row(&read_sql, params![card, keep_id], Memory::read)
        .optional()?
    else {
        return Ok(false);
    };
    let Some(drop) = tx
        .query_row(&read_sql, params![card, drop_id], Memory::read)
        .optional()?
    else {
        return Ok(false);
    };
    // Never silently overwrite or retire a protected note.
    if note_is_protected(&drop, edited) {
        return Ok(false);
    }
    tx.execute(
        "INSERT OR IGNORE INTO memory_evidence(card_id, note_id, conversation_id, message_id)
         SELECT card_id, ?2, conversation_id, message_id
         FROM memory_evidence WHERE card_id=?1 AND note_id=?3",
        params![card, keep_id, drop_id],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO memory_entities(card_id, entity, note_id)
         SELECT card_id, entity, ?2
         FROM memory_entities WHERE card_id=?1 AND note_id=?3",
        params![card, keep_id, drop_id],
    )?;
    // Repoint any portrait source referencing the retired duplicate to the canonical note.
    tx.execute(
        "INSERT OR IGNORE INTO portrait_sources(card_id, note_id, faded_at_reflection)
         SELECT card_id, ?2, faded_at_reflection
         FROM portrait_sources WHERE card_id=?1 AND note_id=?3",
        params![card, keep_id, drop_id],
    )?;
    tx.execute(
        "DELETE FROM portrait_sources WHERE card_id=?1 AND note_id=?2",
        params![card, drop_id],
    )?;
    // Repoint any topic source referencing the retired duplicate to the canonical note.
    tx.execute(
        "INSERT OR IGNORE INTO dream_topic_sources(card_id, slug, source_type, source_id, conversation_id)
         SELECT card_id, slug, 'note', ?2, ''
         FROM dream_topic_sources WHERE card_id=?1 AND source_type='note' AND source_id=?3",
        params![card, keep_id, drop_id],
    )?;
    tx.execute(
        "DELETE FROM dream_topic_sources WHERE card_id=?1 AND source_type='note' AND source_id=?2",
        params![card, drop_id],
    )?;
    let merged_terms: String = keep
        .terms
        .split_ascii_whitespace()
        .chain(drop.terms.split_ascii_whitespace())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join(" ");
    let merged_tags: String = keep
        .tags
        .split_ascii_whitespace()
        .chain(drop.tags.split_ascii_whitespace())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(6)
        .collect::<Vec<_>>()
        .join(" ");
    let new_evidence_count = keep.state.evidence.saturating_add(drop.state.evidence);
    let new_strength = (keep.state.strength.max(drop.state.strength) + 0.1).min(1.0);
    let new_importance = keep.importance.max(drop.importance);
    let new_emotion = keep.emotion.max(drop.emotion);
    let new_evidence_on = keep.evidence_on.as_str().max(drop.evidence_on.as_str());
    let new_strength_on = keep.strength_on.as_str().max(drop.strength_on.as_str()).max(today);
    let new_source_at = keep.created_at.max(drop.created_at);
    let is_private = keep.is_private || drop.is_private;
    let group_summary = if is_private {
        None
    } else {
        keep.group_summary.as_deref()
    };
    tx.execute(
        "UPDATE memories SET
            evidence_count=?3, strength=?4, strength_on=?5, evidence_on=?6,
            importance=?7, emotion=?8, terms=?9, tags=?10,
            is_private=?11, group_summary=?12, source_at_ms=max(source_at_ms, ?13),
            updated_at_ms=max(updated_at_ms+1, ?14)
         WHERE card_id=?1 AND note_id=?2",
        params![
            card,
            keep_id,
            new_evidence_count,
            new_strength,
            new_strength_on,
            new_evidence_on,
            new_importance,
            new_emotion,
            merged_terms,
            merged_tags,
            is_private,
            group_summary,
            new_source_at,
            at,
        ],
    )?;
    tx.execute(
        "UPDATE memories SET retired=1, is_current=0, pending=0, updated_at_ms=max(updated_at_ms+1, ?3)
         WHERE card_id=?1 AND note_id=?2",
        params![card, drop_id, at],
    )?;
    Ok(true)
}

pub(super) fn check_consolidation_needed_in_tx(
    tx: &Connection,
    card: &str,
    today: &str,
    at: i64,
    allow_throttled: bool,
) -> DbResult<(bool, bool)> {
    let row: Option<(i64, bool, i64, bool)> = tx
        .query_row(
            "SELECT last_dream_at_ms, manual_impression, revoice_pending, deleted
             FROM role_memory WHERE card_id=?1",
            [card],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, bool>(3)?)),
        )
        .optional()?;
    let Some((last_dream_at_ms, manual_impression, revoice_pending, deleted)) = row else {
        return Ok((false, false));
    };
    if deleted {
        return Ok((false, false));
    }
    let revoice = revoice_pending != 0;
    if !allow_throttled
        && last_dream_at_ms > 0
        && at.saturating_sub(last_dream_at_ms) < AUTO_DREAM_THROTTLE_MS
    {
        return Ok((false, revoice));
    }
    let notes = load_consolidation_notes(tx, card, today)?;
    if notes.is_empty() {
        if !manual_impression {
            let stored: String = tx.query_row(
                "SELECT impression FROM role_memory WHERE card_id=?1",
                [card],
                |r| r.get(0),
            )?;
            let clock = Activity::read(tx, card, today)?;
            let status = crate::memory::store::portrait_status(tx, card, today, &clock)?;
            if stored != status.text || !status.newly_faded.is_empty() {
                return Ok((true, revoice));
            }
        }
        return Ok((false, false));
    }
    if revoice {
        return Ok((true, true));
    }
    if notes.iter().any(|n| n.pending) {
        return Ok((true, false));
    }
    let entities = load_note_entities(tx, card)?;
    let (clusters, conflicts) = detect_candidates(&notes, &entities);
    if !clusters.is_empty() || !conflicts.is_empty() {
        return Ok((true, false));
    }
    let topics = load_existing_topics(tx, card)?;
    if notes.len() >= 3 && topics.is_empty() {
        return Ok((true, false));
    }
    if !topics.is_empty() {
        let latest_note_ms = notes.iter().map(|n| n.updated_at).max().unwrap_or(0);
        let oldest_topic_ms = topics.iter().map(|t| t.updated_at_ms).min().unwrap_or(0);
        if latest_note_ms.saturating_sub(oldest_topic_ms) >= AUTO_DREAM_THROTTLE_MS {
            return Ok((true, false));
        }
    }
    if !manual_impression {
        let stored: String = tx.query_row(
            "SELECT impression FROM role_memory WHERE card_id=?1",
            [card],
            |r| r.get(0),
        )?;
        let clock = Activity::read(tx, card, today)?;
        let status = crate::memory::store::portrait_status(tx, card, today, &clock)?;
        if stored != status.text || !status.newly_faded.is_empty() {
            return Ok((true, false));
        }
    }
    Ok((false, false))
}

impl Store {
    /// Zero-cost offline maintenance: deletes expired `recent_states`, prunes
    /// dead `portrait_sources` and `dream_topic_sources`, performs exact
    /// `normalized` deduplication preserving all `memory_evidence`, recomputes
    /// `memories.is_current`, and records `dream_runs(mode='local')`.
    pub(crate) fn run_local_maintenance(
        &self,
        card: &str,
        today: &str,
        at: i64,
    ) -> DbResult<LocalMaintenanceReport> {
        valid_day(today)?;
        self.ensure_role(card)?;
        let run_id = new_run_id("local")?;
        self.write(None, |tx| {
            let expired = tx.execute(
                "DELETE FROM recent_states WHERE card_id=?1 AND expires_at_ms<=?2",
                params![card, at],
            )? as u32;

            let portrait_sql = crate::memory::store::portrait_source();
            let (manual_impression, has_impression, cleared_at_ms): (bool, bool, i64) = tx.query_row(
                "SELECT manual_impression, impression <> '', cleared_at_ms FROM role_memory WHERE card_id=?1",
                [card],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let dead_portrait_exists: bool = tx.query_row(
                &format!(
                    "SELECT EXISTS(
                        SELECT 1 FROM portrait_sources
                        WHERE card_id=?1 AND NOT EXISTS (
                            SELECT 1 FROM memories m
                            WHERE m.card_id=portrait_sources.card_id
                              AND m.note_id=portrait_sources.note_id
                              AND ({portrait_sql})
                        )
                    )"
                ),
                [card],
                |r| r.get(0),
            )?;
            let mut cleared_auto_impression = false;
            let dead_portrait = if dead_portrait_exists && !manual_impression && has_impression {
                // Immediately erase the invalidated auto impression and all its
                // portrait_sources rows (PRAGMA secure_delete=ON overwrites pages).
                tx.execute(
                    "UPDATE role_memory SET impression='' WHERE card_id=?1 AND manual_impression=0",
                    [card],
                )?;
                let deleted =
                    tx.execute("DELETE FROM portrait_sources WHERE card_id=?1", [card])? as u32;
                cleared_auto_impression = true;
                deleted
            } else {
                tx.execute(
                    &format!(
                        "DELETE FROM portrait_sources
                         WHERE card_id=?1 AND NOT EXISTS (
                             SELECT 1 FROM memories m
                             WHERE m.card_id=portrait_sources.card_id
                               AND m.note_id=portrait_sources.note_id
                               AND ({portrait_sql})
                         )"
                    ),
                    [card],
                )? as u32
            };

            // Enforce the all-sources-must-be-live invariant on dream_topics BEFORE
            // pruning any individual source row so a multi-source summary never
            // survives after one of its citations dies.
            let dead_topics = super::delete_topics_with_dead_sources(
                tx,
                card,
                today,
                cleared_at_ms,
                i64::MAX,
            )? as u32;

            let dead_topic_notes = tx.execute(
                "DELETE FROM dream_topic_sources
                 WHERE card_id=?1 AND source_type='note' AND NOT EXISTS (
                     SELECT 1 FROM memories m
                     WHERE m.card_id=dream_topic_sources.card_id
                       AND m.note_id=dream_topic_sources.source_id
                       AND m.source_scope='dm' AND m.retired=0 AND m.archived=0
                       AND (m.expires_on IS NULL OR m.expires_on>=?2)
                 )",
                params![card, today],
            )? as u32;

            let dead_topic_msgs = tx.execute(
                "DELETE FROM dream_topic_sources
                 WHERE card_id=?1 AND source_type='message' AND NOT EXISTS (
                     SELECT 1 FROM chat_messages s
                     JOIN conversations c ON c.conversation_id=s.conversation_id
                     WHERE c.card_id=?1 AND c.deleted=0
                       AND s.conversation_id=dream_topic_sources.conversation_id
                       AND s.message_id=dream_topic_sources.source_id
                       AND s.recalled=0
                       AND NOT EXISTS (
                           SELECT 1 FROM forgotten_chat_sources f
                           WHERE f.conversation_id=s.conversation_id AND f.message_id=s.message_id
                       )
                       AND NOT EXISTS (
                           SELECT 1 FROM hidden_memory_sources h
                           WHERE h.conversation_id=s.conversation_id AND h.message_id=s.message_id
                       )
                 )",
                [card],
            )? as u32;

            let empty_topics = dead_topics
                + tx.execute(
                    "DELETE FROM dream_topics
                     WHERE card_id=?1 AND NOT EXISTS (
                         SELECT 1 FROM dream_topic_sources s
                         WHERE s.card_id=dream_topics.card_id AND s.slug=dream_topics.slug
                     )",
                    [card],
                )? as u32;

            // Exact normalized dedup across live DM notes of the same kind.
            let edited = load_edited_ids(tx, card)?;
            let mut by_key: BTreeMap<(u8, String), Vec<Memory>> = BTreeMap::new();
            {
                let mut stmt = tx.prepare_cached(&format!(
                    "SELECT {ROW_FIELDS} FROM memories m
                     WHERE m.card_id=?1 AND m.source_scope='dm' AND m.retired=0 AND m.archived=0
                       AND m.normalized<>''
                       AND (m.expires_on IS NULL OR m.expires_on>=?2)
                       AND NOT EXISTS (
                           SELECT 1 FROM note_context c
                           WHERE c.card_id=m.card_id AND c.note_id=m.note_id AND c.phase='review'
                       )
                     ORDER BY m.pinned DESC, (m.origin=1) DESC, m.evidence_count DESC, m.created_at_ms ASC"
                ))?;
                for row in stmt.query_map(params![card, today], Memory::read)? {
                    let note = row?;
                    by_key
                        .entry((note.kind, note.normalized.clone()))
                        .or_default()
                        .push(note);
                }
            }
            let mut exact_merged = 0u32;
            for (_, group) in by_key {
                if group.len() < 2 {
                    continue;
                }
                // Pick best canonical: protected notes stay ahead in ORDER BY.
                let canonical = &group[0];
                for dup in &group[1..] {
                    if note_is_protected(dup, &edited) {
                        continue;
                    }
                    if merge_notes_tx(tx, card, &canonical.id, &dup.id, today, at, &edited)? {
                        exact_merged += 1;
                    }
                }
            }

            recompute_card_is_current(tx, card)?;

            // Clear stale pending flags on SelfEvent (`kind=2`) notes and clear
            // `revoice_pending` when there are no consolidation notes and no impression.
            tx.execute(
                "UPDATE memories SET pending=0 WHERE card_id=?1 AND source_scope='dm' AND kind=2 AND pending=1",
                [card],
            )?;
            let impression_empty = cleared_auto_impression || !has_impression;
            if impression_empty && !has_consolidation_notes(tx, card, today)? {
                tx.execute(
                    "UPDATE role_memory SET revoice_pending=0 WHERE card_id=?1 AND revoice_pending<>0",
                    [card],
                )?;
            }

            // Wake consolidation cleanly on the surviving highest-salience note
            // after dedup without touching `revoice_pending`.
            if cleared_auto_impression {
                tx.execute(
                    &format!(
                        "UPDATE memories SET pending=1
                         WHERE card_id=?1 AND note_id=(
                             SELECT m.note_id FROM memories m
                             WHERE m.card_id=?1 AND ({portrait_sql})
                               AND NOT EXISTS (
                                   SELECT 1 FROM note_context nc
                                   WHERE nc.card_id=m.card_id AND nc.note_id=m.note_id AND nc.phase='review'
                               )
                             ORDER BY m.pinned DESC,
                                      m.importance + m.emotion + min(m.evidence_count - 1, 3) DESC,
                                      m.updated_at_ms DESC
                             LIMIT 1
                         )"
                    ),
                    [card],
                )?;
            }

            let dead_sources_pruned =
                dead_portrait + dead_topic_notes + dead_topic_msgs + empty_topics;
            let did_change = expired > 0 || dead_sources_pruned > 0 || exact_merged > 0;

            tx.execute(
                "INSERT INTO dream_runs(
                    run_id, card_id, mode, status, started_at_ms, finished_at_ms,
                    merged_count, superseded_count, review_count, topics_updated,
                    impression_updated, error_code
                ) VALUES (?1, ?2, 'local', 'committed', ?3, ?3, ?4, 0, 0, 0, 0, '')",
                params![run_id, card, at, exact_merged],
            )?;
            if did_change {
                changed(tx, card, at)?;
            }
            Ok(LocalMaintenanceReport {
                run_id,
                expired_states_deleted: expired,
                dead_sources_pruned,
                exact_merged,
                changed: did_change,
            })
        })
    }

    /// Read-only check used by `dream_delay()` to see whether automatic deep
    /// dreaming has work to do under the internal 24h throttle.
    pub(in crate::memory) fn needs_consolidation(
        &self,
        card: &str,
        today: &str,
        at: i64,
    ) -> DbResult<bool> {
        valid_day(today)?;
        self.read_with(|db| {
            let (needed, _) = check_consolidation_needed_in_tx(db, card, today, at, false)?;
            Ok(needed)
        })
    }
}
