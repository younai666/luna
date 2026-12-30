//! CoW staging (`dream_staging`), deterministic proposal validation, and CAS
//! atomic commit (`epoch` & `revision`) with immediate cleanup on abort/cancel.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use super::local::{
    check_consolidation_needed_in_tx, detect_candidates, load_consolidation_notes, load_edited_ids,
    load_existing_topics, load_note_entities, merge_notes_tx, note_is_protected,
};
use super::{
    new_run_id, DreamMode, DreamOutcome, RawProposal, StagingPlan, ValidatedMerge,
    ValidatedProposal, ValidatedSupersession, ValidatedTopic, ValidatedTopicSource,
    AUTO_DREAM_THROTTLE_MS, MAX_TOPICS, MAX_TOPIC_BODY_CHARS, MAX_TOPIC_SLUG_CHARS,
    MAX_TOPIC_SUMMARY_CHARS, MAX_TOPIC_TITLE_CHARS,
};
use crate::memory::input::safe_field;
use crate::memory::lifecycle::Phase;
use crate::memory::observer::parse_json;
use crate::memory::portrait::{validate_impression_fields, Reflection, MAX_PORTRAIT_REFS};
use crate::memory::store::{
    recompute_card_is_current, valid_day, Activity, DbResult, Memory, Store,
};

fn has_live_note_source(conn: &Connection, card: &str, note_id: &str, today: &str) -> DbResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM memories m
            WHERE m.card_id=?1 AND m.note_id=?2 AND m.source_scope='dm'
              AND m.retired=0 AND m.archived=0
              AND (m.expires_on IS NULL OR m.expires_on>=?3)
              AND NOT EXISTS (
                  SELECT 1 FROM note_context c
                  WHERE c.card_id=m.card_id AND c.note_id=m.note_id AND c.phase='review'
              )
        )",
        params![card, note_id, today],
        |r| r.get(0),
    )?)
}

fn has_live_message_source(
    conn: &Connection,
    card: &str,
    conversation_id: &str,
    message_id: &str,
) -> DbResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM chat_messages s
            JOIN conversations c ON c.conversation_id=s.conversation_id
            WHERE c.card_id=?1 AND c.deleted=0
              AND s.conversation_id=?2 AND s.message_id=?3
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
        params![card, conversation_id, message_id],
        |r| r.get(0),
    )?)
}

impl Store {
    /// Stages a CoW consolidation snapshot (`dream_runs(status='staged')` +
    /// `dream_staging`) under `base_revision` and `base_epoch`.
    pub(in crate::memory) fn stage_consolidation(
        &self,
        card: &str,
        today: &str,
        mode: DreamMode,
        overwrite_manual_impression: bool,
        at: i64,
    ) -> DbResult<Option<StagingPlan>> {
        valid_day(today)?;
        self.ensure_role(card)?;
        let run_id = new_run_id("dream")?;
        self.write(None, |tx| {
            let (revision, epoch, manual, revoice_raw, stored_impression, last_dream_at_ms, deleted):
                (i64, i64, bool, i64, String, i64, bool) = tx.query_row(
                "SELECT revision, epoch, manual_impression, revoice_pending, impression, last_dream_at_ms, deleted
                 FROM role_memory WHERE card_id=?1",
                [card],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )?;
            if deleted {
                return Ok(None);
            }
            let revoice_pending = revoice_raw != 0;
            if mode.is_automatic()
                && last_dream_at_ms > 0
                && at.saturating_sub(last_dream_at_ms) < AUTO_DREAM_THROTTLE_MS
            {
                return Ok(None);
            }
            let (needed, _) = check_consolidation_needed_in_tx(
                tx,
                card,
                today,
                at,
                !mode.is_automatic(),
            )?;
            if !needed && !overwrite_manual_impression {
                return Ok(None);
            }

            let notes = load_consolidation_notes(tx, card, today)?;
            let clock = Activity::read(tx, card, today)?;
            let status = crate::memory::store::portrait_status(tx, card, today, &clock)?;
            let invalidated_impression =
                !manual && !stored_impression.is_empty() && status.text.is_empty();
            if notes.is_empty() && !invalidated_impression {
                return Ok(None);
            }

            let edited_ids = load_edited_ids(tx, card)?;
            let protected_ids: HashSet<String> = notes
                .iter()
                .filter(|n| note_is_protected(n, &edited_ids))
                .map(|n| n.id.clone())
                .collect();
            let entities = load_note_entities(tx, card)?;
            let (clusters, conflicts) = detect_candidates(&notes, &entities);
            let existing_topics = load_existing_topics(tx, card)?;
            let update_impression = !manual || overwrite_manual_impression || revoice_pending;
            let prior_supported = !status.sources.is_empty()
                && status.sources.iter().all(|id| {
                    notes
                        .iter()
                        .any(|n| n.id == *id && n.state(&clock).phase() == Phase::Active)
                });

            let payload_json = serde_json::to_string(&json!({
                "mode": mode.as_str(),
                "note_ids": notes.iter().map(|n| &n.id).collect::<Vec<_>>(),
                "clusters": clusters,
                "conflicts": conflicts,
                "update_impression": update_impression,
            }))?;

            tx.execute(
                "INSERT INTO dream_runs(
                    run_id, card_id, mode, status, started_at_ms, finished_at_ms,
                    merged_count, superseded_count, review_count, topics_updated,
                    impression_updated, error_code
                ) VALUES (?1, ?2, ?3, 'staged', ?4, 0, 0, 0, 0, 0, 0, '')",
                params![run_id, card, mode.as_str(), at],
            )?;
            tx.execute(
                "INSERT INTO dream_staging(run_id, card_id, base_revision, base_epoch, payload_json, created_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![run_id, card, revision, epoch, payload_json, at],
            )?;

            Ok(Some(StagingPlan {
                run_id,
                card: card.to_owned(),
                today: today.to_owned(),
                base_revision: revision,
                base_epoch: epoch,
                revoice_pending,
                overwrite_manual_impression,
                update_impression,
                prior_impression: status.text,
                prior_supported,
                faded_sources: status.newly_faded,
                notes,
                protected_ids,
                clusters,
                conflicts,
                existing_topics,
                activity: clock,
                invalidated_impression,
            }))
        })
    }

    /// Marks a staged run as failed with a sanitized error code and deletes its
    /// staging row so zero plaintext residue remains.
    pub(in crate::memory) fn fail_staged_run(&self, run_id: &str, error_code: &str, at: i64) -> DbResult<()> {
        self.finish_staged_run(run_id, "failed", error_code, at)
    }

    /// Marks a staged run as aborted (e.g. task cancelled mid-flight) and
    /// immediately deletes its `dream_staging` row.
    pub(in crate::memory) fn abort_staged_run(&self, run_id: &str, error_code: &str, at: i64) -> DbResult<()> {
        self.finish_staged_run(run_id, "aborted", error_code, at)
    }

    fn finish_staged_run(
        &self,
        run_id: &str,
        status: &str,
        error_code: &str,
        at: i64,
    ) -> DbResult<()> {
        self.write(None, |tx| {
            tx.execute(
                "UPDATE dream_runs SET status=?2, finished_at_ms=?3, error_code=?4
                 WHERE run_id=?1 AND status='staged'",
                params![run_id, status, at, error_code],
            )?;
            tx.execute("DELETE FROM dream_staging WHERE run_id=?1", [run_id])?;
            Ok(())
        })
    }

    /// Deterministically validates raw LLM output against the staged snapshot
    /// and SQLite source records BEFORE attempting commit.
    pub(in crate::memory) fn validate_proposal(
        &self,
        plan: &StagingPlan,
        raw: &str,
    ) -> Result<ValidatedProposal, String> {
        let parsed: RawProposal = parse_json(raw)?;
        let note_map: HashMap<&str, &Memory> =
            plan.notes.iter().map(|n| (n.id.as_str(), n)).collect();

        // 1. Validate merges: never silently drop/overwrite protected notes.
        let mut merges = Vec::new();
        let mut dropped_ids = HashSet::new();
        for m in parsed.merges {
            let keep = m.keep_id.trim();
            if !note_map.contains_key(keep) || dropped_ids.contains(keep) {
                continue;
            }
            let mut drops = Vec::new();
            for d in m.drop_ids {
                let id = d.trim();
                if id == keep || !note_map.contains_key(id) || dropped_ids.contains(id) {
                    continue;
                }
                if plan.protected_ids.contains(id) {
                    continue;
                }
                dropped_ids.insert(id.to_owned());
                drops.push(id.to_owned());
            }
            if !drops.is_empty() {
                merges.push(ValidatedMerge {
                    keep_id: keep.to_owned(),
                    drop_ids: drops,
                });
            }
        }

        // 2. Validate supersessions: protected old notes route to `review`.
        let mut supersessions = Vec::new();
        let mut superseded_pairs = HashSet::new();
        for s in parsed.supersessions {
            let old_id = s.old_id.trim();
            let new_id = s.new_id.trim();
            if old_id == new_id
                || !note_map.contains_key(old_id)
                || !note_map.contains_key(new_id)
                || dropped_ids.contains(old_id)
                || dropped_ids.contains(new_id)
                || !superseded_pairs.insert((old_id.to_owned(), new_id.to_owned()))
            {
                continue;
            }
            supersessions.push(ValidatedSupersession {
                old_id: old_id.to_owned(),
                new_id: new_id.to_owned(),
                protect_old: plan.protected_ids.contains(old_id),
            });
        }

        // 3. Validate topics: EVERY topic MUST cite >= 1 live, non-recalled,
        // non-hidden source verified in SQLite. Any fabricated/recalled source
        // invalidates that topic so hallucinated summaries never commit.
        let mut topics = Vec::new();
        let mut seen_slugs = HashSet::new();
        let conn = self.connect(None).map_err(|e| e.to_string())?;
        for t in parsed.topics {
            if topics.len() >= MAX_TOPICS {
                break;
            }
            let slug = t.slug.trim().to_ascii_lowercase();
            let title = t.title.trim();
            let summary = t.summary.trim();
            let body = t.body.trim();
            if slug.is_empty()
                || slug.chars().count() > MAX_TOPIC_SLUG_CHARS
                || !slug
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                || !seen_slugs.insert(slug.clone())
                || !safe_field(title, 1..=MAX_TOPIC_TITLE_CHARS)
                || !safe_field(summary, 1..=MAX_TOPIC_SUMMARY_CHARS)
                || !safe_field(body, 1..=MAX_TOPIC_BODY_CHARS)
                || t.sources.is_empty()
            {
                continue;
            }
            let mut verified = Vec::new();
            let mut all_valid = true;
            let mut seen_src = HashSet::new();
            for src in t.sources {
                let stype = src.source_type.trim().to_ascii_lowercase();
                let sid = src.id.trim();
                let cid = src.conversation_id.trim();
                if sid.is_empty() {
                    all_valid = false;
                    break;
                }
                match stype.as_str() {
                    "note" => {
                        if dropped_ids.contains(sid) {
                            all_valid = false;
                            break;
                        }
                        let ok = has_live_note_source(&conn, &plan.card, sid, &plan.today)
                            .map_err(|e| e.to_string())?;
                        if !ok {
                            all_valid = false;
                            break;
                        }
                        if seen_src.insert(("note", sid.to_owned(), String::new())) {
                            verified.push(ValidatedTopicSource {
                                source_type: "note",
                                source_id: sid.to_owned(),
                                conversation_id: String::new(),
                            });
                        }
                    }
                    "message" => {
                        if cid.is_empty() {
                            all_valid = false;
                            break;
                        }
                        let ok = has_live_message_source(&conn, &plan.card, cid, sid)
                            .map_err(|e| e.to_string())?;
                        if !ok {
                            all_valid = false;
                            break;
                        }
                        if seen_src.insert(("message", sid.to_owned(), cid.to_owned())) {
                            verified.push(ValidatedTopicSource {
                                source_type: "message",
                                source_id: sid.to_owned(),
                                conversation_id: cid.to_owned(),
                            });
                        }
                    }
                    _ => {
                        all_valid = false;
                        break;
                    }
                }
            }
            if all_valid && !verified.is_empty() {
                topics.push(ValidatedTopic {
                    slug,
                    title: title.to_owned(),
                    summary: summary.to_owned(),
                    body: body.to_owned(),
                    sources: verified,
                });
            }
        }
        drop(conn);

        // 4. Validate impression (up to 12 supporting refs) when permitted.
        // An impression validation failure must NOT abort valid merges,
        // supersessions, or topics from the same dream run.
        let mut impression_error = None;
        let reflection = if plan.update_impression {
            let parsed_imp = match parsed.impression {
                Some(Value::String(text)) => Ok((text, parsed.refs)),
                Some(Value::Object(obj)) => {
                    let text = obj
                        .get("text")
                        .or_else(|| obj.get("impression"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let refs = obj
                        .get("refs")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_owned)
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or(parsed.refs);
                    Ok((text, refs))
                }
                None => Ok((String::new(), Vec::new())),
                Some(_) => Err("核心印象格式无效".to_owned()),
            };
            match parsed_imp {
                Ok((imp_text, imp_refs))
                    if imp_refs.is_empty() && imp_text.trim().is_empty() =>
                {
                    Some(Reflection {
                        impression: plan.prior_impression.is_empty().then(String::new),
                        sources: Vec::new(),
                    })
                }
                Ok((imp_text, imp_refs)) => {
                    // Keep validation strictly aligned with portrait.rs (up to 12 refs)
                    // and maintenance::portrait_source() so expiring/superseded notes
                    // never silently wipe the entire impression on recall.
                    const { assert!(MAX_PORTRAIT_REFS == 12) };
                    let superseded_old_ids: HashSet<&str> = supersessions
                        .iter()
                        .filter(|s| !s.protect_old)
                        .map(|s| s.old_id.as_str())
                        .collect();
                    let impression_notes: Vec<Memory> = plan
                        .notes
                        .iter()
                        .filter(|n| {
                            !dropped_ids.contains(&n.id)
                                && !superseded_old_ids.contains(n.id.as_str())
                                && n.source_scope == "dm"
                                && !n.archived
                                && !n.retired
                                && matches!(n.kind, 0 | 1)
                                && n.expires_on.is_none()
                                && n.is_current
                        })
                        .cloned()
                        .collect();
                    match validate_impression_fields(
                        &imp_text,
                        &imp_refs,
                        &impression_notes,
                        &plan.prior_impression,
                    ) {
                        Ok(validated) => Some(validated),
                        Err(err) => {
                            impression_error = Some(err);
                            None
                        }
                    }
                }
                Err(err) => {
                    impression_error = Some(err);
                    None
                }
            }
        } else {
            None
        };

        Ok(ValidatedProposal {
            merges,
            supersessions,
            topics,
            reflection,
            impression_error,
        })
    }

    /// Atomic CAS commit: verifies `role_memory.epoch == base_epoch` and
    /// `revision == base_revision` inside `BEGIN IMMEDIATE`. On drift, marks
    /// `dream_runs.status='aborted'` and immediately clears `dream_staging`.
    /// On success, applies all validated writes, updates `last_dream_at_ms`,
    /// sets `dream_runs.status='committed'`, and clears `dream_staging`.
    pub(in crate::memory) fn commit_consolidation(
        &self,
        plan: &StagingPlan,
        proposal: ValidatedProposal,
        at: i64,
        request: Option<u32>,
    ) -> DbResult<DreamOutcome> {
        self.write(request, |tx| {
            let current: Option<(i64, i64, bool)> = tx
                .query_row(
                    "SELECT revision, epoch, deleted FROM role_memory WHERE card_id=?1",
                    [&plan.card],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((rev, ep, deleted)) = current else {
                tx.execute(
                    "UPDATE dream_runs SET status='aborted', finished_at_ms=?2, error_code='role_missing'
                     WHERE run_id=?1",
                    params![plan.run_id, at],
                )?;
                tx.execute("DELETE FROM dream_staging WHERE run_id=?1", [&plan.run_id])?;
                return Ok(DreamOutcome {
                    run_id: plan.run_id.clone(),
                    status: "aborted",
                    changed: false,
                    error_code: "role_missing".into(),
                    ..Default::default()
                });
            };
            if deleted || rev != plan.base_revision || ep != plan.base_epoch {
                tx.execute(
                    "UPDATE dream_runs SET status='aborted', finished_at_ms=?2, error_code='cas_drift'
                     WHERE run_id=?1",
                    params![plan.run_id, at],
                )?;
                tx.execute("DELETE FROM dream_staging WHERE run_id=?1", [&plan.run_id])?;
                return Ok(DreamOutcome {
                    run_id: plan.run_id.clone(),
                    status: "aborted",
                    changed: false,
                    error_code: "cas_drift".into(),
                    ..Default::default()
                });
            }

            // 1. Apply merges.
            let edited = load_edited_ids(tx, &plan.card)?;
            let mut merged_count = 0u32;
            for merge in &proposal.merges {
                for drop_id in &merge.drop_ids {
                    if merge_notes_tx(tx, &plan.card, &merge.keep_id, drop_id, &plan.today, at, &edited)? {
                        merged_count += 1;
                    }
                }
            }

            // 2. Apply supersessions (ordinary -> retire + update; protected -> review).
            let mut superseded_count = 0u32;
            let mut review_count = 0u32;
            for s in &proposal.supersessions {
                let old_row: Option<(bool, u8)> = tx
                    .query_row(
                        "SELECT pinned, origin FROM memories
                         WHERE card_id=?1 AND note_id=?2 AND source_scope='dm'
                           AND retired=0 AND archived=0",
                        params![plan.card, s.old_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((old_pinned, old_origin)) = old_row else {
                    continue;
                };
                let new_exists: bool = tx.query_row(
                    "SELECT EXISTS(
                        SELECT 1 FROM memories
                        WHERE card_id=?1 AND note_id=?2 AND source_scope='dm'
                          AND retired=0 AND archived=0
                    )",
                    params![plan.card, s.new_id],
                    |r| r.get(0),
                )?;
                if !new_exists {
                    continue;
                }
                let is_protected = s.protect_old
                    || old_pinned
                    || old_origin == 1
                    || edited.contains(&s.old_id);
                if is_protected {
                    let already_review: bool = tx.query_row(
                        "SELECT EXISTS(
                            SELECT 1 FROM note_context
                            WHERE card_id=?1 AND note_id=?2 AND phase='review' AND previous_id=?3
                        )",
                        params![plan.card, s.new_id, s.old_id],
                        |r| r.get(0),
                    )?;
                    if !already_review {
                        tx.execute(
                            "UPDATE memories SET archived=1, is_private=1, pending=0, updated_at_ms=max(updated_at_ms+1, ?3)
                             WHERE card_id=?1 AND note_id=?2",
                            params![plan.card, s.new_id, at],
                        )?;
                        tx.execute(
                            "INSERT INTO note_context(card_id, note_id, phase, previous_id)
                             VALUES(?1, ?2, 'review', ?3)
                             ON CONFLICT(card_id, note_id) DO UPDATE SET phase='review', previous_id=excluded.previous_id",
                            params![plan.card, s.new_id, s.old_id],
                        )?;
                        review_count += 1;
                    }
                } else {
                    tx.execute(
                        "UPDATE memories SET retired=1, is_current=0, pending=0, updated_at_ms=max(updated_at_ms+1, ?3)
                         WHERE card_id=?1 AND note_id=?2",
                        params![plan.card, s.old_id, at],
                    )?;
                    tx.execute(
                        "INSERT INTO note_context(card_id, note_id, phase, previous_id)
                         VALUES(?1, ?2, 'update', ?3)
                         ON CONFLICT(card_id, note_id) DO UPDATE SET phase='update', previous_id=excluded.previous_id",
                        params![plan.card, s.new_id, s.old_id],
                    )?;
                    superseded_count += 1;
                }
            }

            // 3. Apply topics (re-verify every source inside the write tx!).
            let mut topics_updated = 0u32;
            for (idx, topic) in proposal.topics.iter().enumerate() {
                let mut valid_sources = Vec::new();
                let mut all_live = true;
                for src in &topic.sources {
                    let ok = match src.source_type {
                        "note" => has_live_note_source(tx, &plan.card, &src.source_id, &plan.today)?,
                        "message" => {
                            has_live_message_source(tx, &plan.card, &src.conversation_id, &src.source_id)?
                        }
                        _ => false,
                    };
                    if !ok {
                        all_live = false;
                        break;
                    }
                    valid_sources.push(src);
                }
                if !all_live || valid_sources.is_empty() {
                    continue;
                }
                tx.execute(
                    "INSERT INTO dream_topics(card_id, slug, title, summary, body, display_order, updated_at_ms)
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(card_id, slug) DO UPDATE SET
                        title=excluded.title,
                        summary=excluded.summary,
                        body=excluded.body,
                        display_order=excluded.display_order,
                        updated_at_ms=excluded.updated_at_ms",
                    params![
                        plan.card,
                        topic.slug,
                        topic.title,
                        topic.summary,
                        topic.body,
                        idx as i64,
                        at,
                    ],
                )?;
                tx.execute(
                    "DELETE FROM dream_topic_sources WHERE card_id=?1 AND slug=?2",
                    params![plan.card, topic.slug],
                )?;
                for src in valid_sources {
                    tx.execute(
                        "INSERT OR IGNORE INTO dream_topic_sources(card_id, slug, source_type, source_id, conversation_id)
                         VALUES(?1, ?2, ?3, ?4, ?5)",
                        params![
                            plan.card,
                            topic.slug,
                            src.source_type,
                            src.source_id,
                            src.conversation_id,
                        ],
                    )?;
                }
                topics_updated += 1;
            }

            // 4. Apply impression if permitted. Re-verify every source against
            // `portrait_source()` inside the write tx so recall never wipes the portrait.
            let mut impression_updated = false;
            let mut impression_skipped_tx = false;
            let clear_manual = plan.overwrite_manual_impression;
            if let Some(reflection) = proposal.reflection {
                if let Some(new_text) = reflection.impression {
                    let all_sources_valid = if new_text.is_empty() {
                        true
                    } else if reflection.sources.is_empty() {
                        false
                    } else {
                        let mut check_src = tx.prepare_cached(&format!(
                            "SELECT 1 FROM memories m WHERE m.card_id=?1 AND m.note_id=?2 AND ({})",
                            crate::memory::store::portrait_source()
                        ))?;
                        let mut valid = true;
                        for id in &reflection.sources {
                            if !check_src.exists(params![plan.card, id])? {
                                valid = false;
                                break;
                            }
                        }
                        valid
                    };
                    if all_sources_valid {
                        tx.execute(
                            "UPDATE role_memory SET
                                impression=?2,
                                manual_impression=CASE WHEN ?3 THEN 0 ELSE manual_impression END,
                                revoice_pending=0
                             WHERE card_id=?1",
                            params![plan.card, new_text, clear_manual],
                        )?;
                        tx.execute(
                            "DELETE FROM portrait_sources WHERE card_id=?1",
                            [&plan.card],
                        )?;
                        for id in reflection.sources {
                            let faded = plan
                                .notes
                                .iter()
                                .any(|n| n.id == id && n.state(&plan.activity).phase() != Phase::Active);
                            tx.execute(
                                "INSERT OR IGNORE INTO portrait_sources(card_id, note_id, faded_at_reflection)
                                 VALUES(?1, ?2, ?3)",
                                params![plan.card, id, faded],
                            )?;
                        }
                        impression_updated = true;
                    } else {
                        impression_skipped_tx = true;
                    }
                } else {
                    for id in &plan.faded_sources {
                        tx.execute(
                            "UPDATE portrait_sources SET faded_at_reflection=1
                             WHERE card_id=?1 AND note_id=?2",
                            params![plan.card, id],
                        )?;
                    }
                    if plan.revoice_pending || clear_manual {
                        tx.execute(
                            "UPDATE role_memory SET
                                manual_impression=CASE WHEN ?2 THEN 0 ELSE manual_impression END,
                                revoice_pending=0
                             WHERE card_id=?1",
                            params![plan.card, clear_manual],
                        )?;
                    }
                }
            }

            // Clear pending flag on processed notes so they don't immediately re-trigger.
            let mut clear_pending = tx.prepare_cached(
                "UPDATE memories SET pending=0 WHERE card_id=?1 AND note_id=?2 AND pending=1",
            )?;
            for note in &plan.notes {
                clear_pending.execute(params![plan.card, note.id])?;
            }
            drop(clear_pending);

            recompute_card_is_current(tx, &plan.card)?;

            let any_change = merged_count > 0
                || superseded_count > 0
                || review_count > 0
                || topics_updated > 0
                || impression_updated;

            tx.execute(
                "UPDATE role_memory SET
                    last_dream_at_ms=?2,
                    revision=revision+1,
                    projection_epoch=projection_epoch+CASE WHEN ?3 THEN 1 ELSE 0 END,
                    updated_at_ms=max(updated_at_ms+1, ?2)
                 WHERE card_id=?1",
                params![plan.card, at, any_change],
            )?;

            let error_code = if proposal.impression_error.is_some() || impression_skipped_tx {
                "impression_skipped"
            } else {
                ""
            };
            tx.execute(
                "UPDATE dream_runs SET
                    status='committed', finished_at_ms=?2,
                    merged_count=?3, superseded_count=?4, review_count=?5,
                    topics_updated=?6, impression_updated=?7, error_code=?8
                 WHERE run_id=?1",
                params![
                    plan.run_id,
                    at,
                    merged_count,
                    superseded_count,
                    review_count,
                    topics_updated,
                    impression_updated,
                    error_code,
                ],
            )?;
            tx.execute("DELETE FROM dream_staging WHERE run_id=?1", [&plan.run_id])?;

            Ok(DreamOutcome {
                run_id: plan.run_id.clone(),
                status: "committed",
                changed: any_change,
                merged: merged_count,
                superseded: superseded_count,
                reviews: review_count,
                topics_updated,
                impression_updated,
                error_code: error_code.to_owned(),
            })
        })
    }
}
