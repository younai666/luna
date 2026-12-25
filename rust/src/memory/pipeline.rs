//! Deterministic 6-stage retrieval pipeline inspired by HawDB:
//! `search_candidate -> metadata_filter -> authorized_graph_expand -> rerank -> top_k -> canonical_hydration`.
//!
//! Derived projections (FTS5, materialized `is_current`, 1-hop entities) never bypass
//! canonical authority: every candidate is re-bound against `memories` and checked for
//! scope/visibility before hydration, within the caller's read deadline and byte budget.

use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

use rusqlite::{params, Connection};

use super::calendar::day;
use super::continuity::current_state;
use super::lifecycle::{spacing, Phase};
use super::store::{Activity, DbResult, Memory, ROW_FIELDS};
use super::terms::{normalize, terms, Keywords, Match};

#[derive(Clone, Copy, Debug)]
pub(crate) struct ScoringSpec {
    pub lexical_weight: f64,
    pub strength_weight: f64,
    pub salience_weight: f64,
    pub graph_seed_weight: f64,
    pub recency_half_life_days: f64,
    pub min_decay_factor: f64,
}

impl Default for ScoringSpec {
    fn default() -> Self {
        Self {
            lexical_weight: 1.0,
            strength_weight: 0.55,
            salience_weight: 0.06,
            graph_seed_weight: 0.15,
            recency_half_life_days: 90.0,
            min_decay_factor: 0.45,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PipelineReport {
    #[cfg_attr(not(test), allow(dead_code))]
    pub projection_epoch: i64,
    pub canonical_filtered_out: usize,
    pub missing_features: Vec<&'static str>,
    pub truncated_by_budget: bool,
}

impl PipelineReport {
    fn record_missing(&mut self, feature: &'static str) {
        if !self.missing_features.contains(&feature) {
            self.missing_features.push(feature);
        }
    }
}

#[derive(Debug)]
pub(crate) struct PipelineQuery<'a> {
    pub card: &'a str,
    pub today: &'a str,
    pub before_ms: i64,
    pub cutoff_ms: i64,
    pub scope: &'a str,
    pub keywords: &'a Keywords,
    pub expression: &'a str,
    pub raw_text: &'a str,
    pub explicit: bool,
    pub top_k: usize,
    pub byte_budget: usize,
    pub allow_graph_expand: bool,
    pub use_materialized_current: bool,
    pub deadline: Option<Instant>,
    pub spec: ScoringSpec,
}

#[derive(Debug)]
pub(crate) struct PipelineCandidate {
    pub note: Memory,
    pub matched: Match,
    pub from_graph: bool,
    pub has_entities: bool,
    pub score: f64,
}

#[derive(Debug)]
pub(crate) struct HydratedHit {
    pub note: Memory,
    pub score: f64,
    pub from_graph: bool,
}

#[derive(Debug)]
pub(crate) struct PipelineOutput {
    pub hits: Vec<HydratedHit>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub report: PipelineReport,
}

fn budget_exceeded(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|at| Instant::now() >= at)
}

/// Fast B-tree check determining whether materialized `memories.is_current`
/// accurately represents visibility at `before_ms`.
pub(super) fn can_use_materialized_current(
    conn: &Connection,
    card: &str,
    before_ms: i64,
) -> DbResult<bool> {
    if before_ms == i64::MAX {
        return Ok(true);
    }
    let has_newer: bool = conn
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM memories
             WHERE card_id=?1 AND source_scope='dm' AND retired=0 AND archived=0 AND source_at_ms>=?2)",
        )?
        .query_row(params![card, before_ms], |r| r.get(0))?;
    Ok(!has_newer)
}

fn read_projection_epoch(conn: &Connection, card: &str) -> DbResult<i64> {
    Ok(conn
        .prepare_cached("SELECT coalesce(projection_epoch,0) FROM role_memory WHERE card_id=?1")?
        .query_row([card], |r| r.get(0))
        .unwrap_or(0))
}

/// Executes the full 6-stage retrieval pipeline on a consistent read snapshot.
pub(crate) fn run(
    conn: &Connection,
    query: &PipelineQuery<'_>,
    activity: &Activity,
) -> DbResult<PipelineOutput> {
    let mut report = PipelineReport {
        projection_epoch: read_projection_epoch(conn, query.card)?,
        ..Default::default()
    };
    if query.top_k == 0 || query.expression.is_empty() {
        return Ok(PipelineOutput {
            hits: Vec::new(),
            report,
        });
    }
    if budget_exceeded(query.deadline) {
        report.truncated_by_budget = true;
        return Ok(PipelineOutput {
            hits: Vec::new(),
            report,
        });
    }

    // Stage 1: search_candidate
    let raw_candidates = search_candidate(conn, query)?;

    // Stage 2: metadata_filter
    let filtered = metadata_filter(raw_candidates, query, &mut report);

    // Stage 3: authorized_graph_expand
    let expanded = if budget_exceeded(query.deadline) {
        report.truncated_by_budget = true;
        return Ok(PipelineOutput {
            hits: Vec::new(),
            report,
        });
    } else {
        authorized_graph_expand(conn, filtered, query, &mut report)?
    };

    // Stage 4: rerank
    let ranked = rerank(expanded, query, activity, &mut report);

    // Stage 5: top_k (truncate before loading full context/phase hydration)
    let selected = top_k(ranked, query.top_k);

    // Stage 6: canonical_hydration
    let hits = canonical_hydration(conn, selected, query, &mut report)?;

    Ok(PipelineOutput { hits, report })
}

/// Stage 1: collect candidate IDs and rows via FTS5 projection.
fn search_candidate(conn: &Connection, query: &PipelineQuery<'_>) -> DbResult<Vec<Memory>> {
    let visibility = if query.use_materialized_current {
        "m.is_current=1".to_owned()
    } else {
        let current = current_state("?3");
        format!("(m.source_scope<>'dm' OR {current})")
    };
    let sql = format!(
        "SELECT {ROW_FIELDS}
         FROM memory_fts JOIN memories m ON m.row_id=memory_fts.rowid
         WHERE memory_fts MATCH ?1 AND m.card_id=?2 AND m.retired=0 AND m.archived=0
         AND (m.expires_on IS NULL OR m.expires_on>=?4)
         AND m.source_at_ms<?3 AND {visibility}
         AND (?6='dm' OR (
             m.source_scope<>'dm' AND m.is_private=0
             AND (?5=0 OR m.source_at_ms>?5)
             AND (m.source_scope=?6 OR (m.kind=0 AND m.emotion<4))
         ))
         AND (m.source_scope='dm' OR NOT EXISTS(
             SELECT 1 FROM memory_evidence e JOIN group_messages s
                 ON s.group_id=e.conversation_id AND s.message_id=e.message_id
             WHERE e.card_id=m.card_id AND e.note_id=m.note_id
                 AND m.source_scope='group:'||e.conversation_id AND s.recalled=1))
         ORDER BY bm25(memory_fts), m.updated_at_ms DESC LIMIT 36"
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map(
        params![
            query.expression,
            query.card,
            query.before_ms,
            query.today,
            query.cutoff_ms,
            query.scope,
        ],
        Memory::read,
    )?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Stage 2: enforce canonical metadata predicates (scope, privacy, retired, archived, expiry).
/// Non-DM `source_at_ms > cutoff_ms` is enforced in SQL in stages 1 and 3.
fn metadata_filter(
    candidates: Vec<Memory>,
    query: &PipelineQuery<'_>,
    report: &mut PipelineReport,
) -> Vec<Memory> {
    let mut kept = Vec::with_capacity(candidates.len());
    for note in candidates {
        let valid_scope = if query.scope == "dm" {
            true
        } else {
            !note.is_private
                && (note.source_scope == query.scope
                    || (note.source_scope != "dm" && note.kind == 0 && note.emotion < 4))
        };
        let valid_current = !query.use_materialized_current || note.is_current;
        let valid_expiry = note.expires_on.as_deref().is_none_or(|d| d >= query.today);
        if note.retired || note.archived || !valid_scope || !valid_current || !valid_expiry {
            report.canonical_filtered_out += 1;
            continue;
        }
        kept.push(note);
    }
    kept
}

/// Stage 3: re-bind entities, enforce authorization/scope isolation, and perform
/// bounded 1-hop entity graph expansion when allowed.
fn authorized_graph_expand(
    conn: &Connection,
    candidates: Vec<Memory>,
    query: &PipelineQuery<'_>,
    report: &mut PipelineReport,
) -> DbResult<Vec<PipelineCandidate>> {
    let current_kw = Keywords::new([query.raw_text.chars().take(950).collect()]);
    let query_terms: BTreeSet<&str> = query.keywords.query_terms().into_iter().collect();
    let normalized_raw = normalize(query.raw_text);

    let mut ids: Vec<String> = Vec::with_capacity(candidates.len());
    let mut scored_raw = Vec::with_capacity(candidates.len());
    for note in candidates {
        let matched = query.keywords.grade_indexed(
            &note.normalized,
            note.terms.split_ascii_whitespace(),
            query.explicit,
        );
        let needs_entity_check = matched.relevance > 0.0
            && query.keywords.grade(&note.content, query.explicit).relevance <= 0.0
            && query
                .keywords
                .grade(&format!("{} {} {}", note.topic, note.subject, note.content), query.explicit)
                .relevance
                <= 0.0;
        ids.push(note.id.clone());
        scored_raw.push((note, matched, needs_entity_check));
    }

    let mut entities_by_note: HashMap<String, Vec<String>> = HashMap::new();
    if !ids.is_empty() {
        let mut stmt = conn.prepare_cached(
            "SELECT e.note_id, e.entity FROM json_each(?2) ids
             JOIN memory_entities e ON e.card_id=?1 AND e.note_id=ids.value",
        )?;
        let rows = stmt.query_map(
            params![query.card, serde_json::to_string(&ids)?],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?;
        for row in rows {
            let (note_id, entity) = row?;
            entities_by_note.entry(note_id).or_default().push(entity);
        }
    }

    let mut out = Vec::with_capacity(scored_raw.len() + 4);
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut seed_for_expand: Option<(String, String, u8)> = None;

    for (note, mut matched, needs_entity_check) in scored_raw {
        let entities = entities_by_note.get(&note.id).map(Vec::as_slice);
        let has_entities = entities.is_some_and(|list| !list.is_empty());
        if needs_entity_check
            && !pure_tag_allowed(entities, &note, &query_terms, &normalized_raw)
        {
            report.canonical_filtered_out += 1;
            continue;
        }
        if current_kw.grade(&note.content, query.explicit).precise {
            matched.relevance *= 1.35;
        }
        if seed_for_expand.is_none() && matched.precise {
            seed_for_expand = Some((note.id.clone(), note.topic.clone(), note.kind));
        }
        seen_ids.insert(note.id.clone());
        out.push(PipelineCandidate {
            note,
            matched,
            from_graph: false,
            has_entities,
            score: 0.0,
        });
    }

    if query.allow_graph_expand && !budget_exceeded(query.deadline) {
        if let Some((seed_id, seed_topic, seed_kind)) = seed_for_expand {
            let kind_filter = if seed_kind == 2 { "" } else { "AND m.kind IN (0,1)" };
            let visibility = if query.use_materialized_current {
                "m.is_current=1".to_owned()
            } else {
                let current = current_state("?3");
                format!("(m.source_scope<>'dm' OR {current})")
            };
            let scope_guard = "(?7='dm' OR (
                m.source_scope<>'dm' AND m.is_private=0
                AND (?6=0 OR m.source_at_ms>?6)
                AND (m.source_scope=?7 OR (m.kind=0 AND m.emotion<4))
            ))";
            let sql = format!(
                "SELECT {ROW_FIELDS} FROM memories m
                 WHERE m.card_id=?1 AND m.note_id<>?2 AND m.archived=0 AND m.retired=0
                 {kind_filter} AND {scope_guard}
                 AND (m.expires_on IS NULL OR m.expires_on>=?4)
                 AND m.source_at_ms<?3 AND {visibility}
                 AND (m.topic=?5 OR m.note_id IN (
                     SELECT b.note_id FROM memory_entities a
                     JOIN memory_entities b USING(card_id, entity)
                     WHERE a.card_id=?1 AND a.note_id=?2))
                 ORDER BY m.importance+m.emotion DESC, m.updated_at_ms DESC LIMIT 4"
            );
            let mut stmt = conn.prepare_cached(&sql)?;
            for row in stmt.query_map(
                params![
                    query.card,
                    seed_id,
                    query.before_ms,
                    query.today,
                    seed_topic,
                    query.cutoff_ms,
                    query.scope,
                ],
                Memory::read,
            )? {
                let neighbor = row?;
                if seen_ids.contains(&neighbor.id) {
                    continue;
                }
                // Authorize neighbor evidence has no forgotten/hidden source.
                if is_hidden_note(conn, query.card, &neighbor.id, &neighbor.source_scope)? {
                    report.canonical_filtered_out += 1;
                    continue;
                }
                seen_ids.insert(neighbor.id.clone());
                out.push(PipelineCandidate {
                    note: neighbor,
                    matched: Match {
                        relevance: query.spec.graph_seed_weight,
                        precise: false,
                    },
                    from_graph: true,
                    has_entities: true,
                    score: 0.0,
                });
            }
        }
    }

    Ok(out)
}

fn is_hidden_note(conn: &Connection, card: &str, note_id: &str, scope: &str) -> DbResult<bool> {
    if scope == "dm" {
        Ok(conn
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM memory_evidence e
                 JOIN hidden_memory_sources h USING(conversation_id, message_id)
                 WHERE e.card_id=?1 AND e.note_id=?2)",
            )?
            .query_row(params![card, note_id], |r| r.get(0))?)
    } else {
        Ok(conn
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM memory_evidence e
                 JOIN group_messages s ON s.group_id=e.conversation_id AND s.message_id=e.message_id
                 WHERE e.card_id=?1 AND e.note_id=?2 AND s.recalled=1)",
            )?
            .query_row(params![card, note_id], |r| r.get(0))?)
    }
}

fn pure_tag_allowed(
    entities: Option<&[String]>,
    note: &Memory,
    query_terms: &BTreeSet<&str>,
    normalized_raw: &str,
) -> bool {
    if query_terms.is_empty() {
        return false;
    }
    if let Some(entities) = entities {
        for entity in entities {
            if terms(entity).iter().any(|t| query_terms.contains(t.as_str()))
                || normalized_raw.contains(entity.as_str())
            {
                return true;
            }
        }
    }
    if !note.tags.is_empty() {
        let mut matched_tags = 0usize;
        for tag in note.tags.split_ascii_whitespace() {
            let tag_terms = terms(tag);
            if !tag_terms.iter().any(|t| query_terms.contains(t.as_str())) {
                continue;
            }
            let high_distinction = (tag.is_ascii() && tag.len() >= 4)
                || (tag.chars().count() >= 4 && normalized_raw.contains(&normalize(tag)));
            if high_distinction {
                return true;
            }
            matched_tags += 1;
            if matched_tags >= 2 {
                return true;
            }
        }
        return false;
    }
    let matched_terms = note
        .terms
        .split_ascii_whitespace()
        .filter(|term| query_terms.contains(term))
        .collect::<BTreeSet<_>>();
    matched_terms.len() >= 2
        || matched_terms
            .iter()
            .any(|term| term.is_ascii() && term.len() >= 4)
}

/// Stage 4: deterministic scoring with `ScoringSpec` and explicit `missing_features`.
fn rerank(
    candidates: Vec<PipelineCandidate>,
    query: &PipelineQuery<'_>,
    activity: &Activity,
    report: &mut PipelineReport,
) -> Vec<PipelineCandidate> {
    let spec = query.spec;
    let mut ranked = Vec::with_capacity(candidates.len());
    for mut cand in candidates {
        let state = cand.note.state(activity);
        if !cand.from_graph && (cand.matched.relevance == 0.0 || (state.phase() == Phase::Dormant && !cand.matched.precise)) {
            continue;
        }
        if cand.from_graph && state.phase() != Phase::Active {
            continue;
        }

        // Explicitly track missing features rather than silently filling 0.
        if !cand.has_entities {
            report.record_missing("entities");
        }
        if cand.note.evidence_on.is_empty() || day(&cand.note.evidence_on).is_none() {
            report.record_missing("evidence_on");
        }
        if !state.strength.is_finite() || state.strength <= 0.0 {
            report.record_missing("strength");
        }
        if cand.note.updated_at <= 0 {
            report.record_missing("updated_at");
        }

        let strength = if !state.strength.is_finite() || state.strength <= 0.0 {
            spec.min_decay_factor
        } else if state.phase() == Phase::Dormant {
            0.40_f64.max(spec.min_decay_factor * 0.85)
        } else {
            state.strength.clamp(0.0, 1.0)
        };
        let recency_factor = if cand.note.evidence_on.is_empty() || day(&cand.note.evidence_on).is_none() {
            1.0
        } else {
            let age_days = f64::from(spacing(&cand.note.evidence_on, query.today));
            let half_life = spec.recency_half_life_days.max(1.0);
            let decayed = 0.5_f64.powf(age_days / half_life);
            decayed.max(spec.min_decay_factor)
        };
        let novelty = if query.explicit || cand.note.pinned || state.cooled(query.before_ms) {
            1.0
        } else {
            0.82
        };
        let salience = 0.76 + f64::from(cand.note.salience()) * spec.salience_weight;
        let lexical = cand.matched.relevance * spec.lexical_weight;
        let strength_term = spec.min_decay_factor + spec.strength_weight * strength;
        cand.score = lexical * strength_term * salience * novelty * (0.85 + 0.15 * recency_factor);
        ranked.push(cand);
    }

    ranked.sort_by(|a, b| {
        a.from_graph
            .cmp(&b.from_graph)
            .then_with(|| b.score.total_cmp(&a.score))
            .then_with(|| b.note.updated_at.cmp(&a.note.updated_at))
    });
    if let Some(best_direct) = ranked.iter().find(|c| !c.from_graph) {
        let floor = best_direct.score * 0.56;
        ranked.retain(|c| c.from_graph || c.score >= floor);
    }
    ranked
}

/// Stage 5: hard slot cap before hydrating full metadata/context.
fn top_k(mut ranked: Vec<PipelineCandidate>, limit: usize) -> Vec<PipelineCandidate> {
    ranked.truncate(limit);
    ranked
}

/// Stage 6: hydrate candidates under deadline & byte budget.
fn canonical_hydration(
    _conn: &Connection,
    selected: Vec<PipelineCandidate>,
    query: &PipelineQuery<'_>,
    report: &mut PipelineReport,
) -> DbResult<Vec<HydratedHit>> {
    if selected.is_empty() {
        return Ok(Vec::new());
    }
    let mut used_bytes = 0usize;
    let mut hits = Vec::with_capacity(selected.len());
    for cand in selected {
        if budget_exceeded(query.deadline) {
            report.truncated_by_budget = true;
            break;
        }
        let line_len = cand.note.content.len() + cand.note.role_quote.as_deref().map_or(0, str::len);
        if query.byte_budget > 0 && !hits.is_empty() && used_bytes + line_len > query.byte_budget {
            report.truncated_by_budget = true;
            break;
        }
        used_bytes += line_len;
        hits.push(HydratedHit {
            note: cand.note,
            score: cand.score,
            from_graph: cand.from_graph,
        });
    }
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::store::Store;

    #[test]
    fn pipeline_reports_missing_features_and_respects_top_k_and_budget() {
        let root = std::env::temp_dir().join(format!(
            "luna-pipeline-test-{}-{}",
            std::process::id(),
            crate::memory::now_ms()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::at(&root).unwrap();
        let today = "2026-12-24";
        for i in 0..6 {
            store
                .save_note("card1", None, &format!("用户喜欢第{i}种手冲咖啡豆"), 4, false, today, 100 + i)
                .unwrap();
        }
        let kw = Keywords::new(["手冲咖啡".to_owned()]);
        let expr = kw.expression();
        let output = store
            .read_with(|conn| {
                let activity = Activity::read(conn, "card1", today)?;
                let q = PipelineQuery {
                    card: "card1",
                    today,
                    before_ms: 999_999,
                    cutoff_ms: 0,
                    scope: "dm",
                    keywords: &kw,
                    expression: &expr,
                    raw_text: "手冲咖啡",
                    explicit: false,
                    top_k: 3,
                    byte_budget: 2048,
                    allow_graph_expand: false,
                    use_materialized_current: true,
                    deadline: None,
                    spec: ScoringSpec::default(),
                };
                run(conn, &q, &activity)
            })
            .unwrap();
        assert_eq!(output.hits.len(), 3);
        assert!(output.report.projection_epoch >= 1);
        assert!(output.report.missing_features.contains(&"entities"));

        // Fail-closed on expired deadline
        let expired = store
            .read_with(|conn| {
                let activity = Activity::read(conn, "card1", today)?;
                let q = PipelineQuery {
                    card: "card1",
                    today,
                    before_ms: 999_999,
                    cutoff_ms: 0,
                    scope: "dm",
                    keywords: &kw,
                    expression: &expr,
                    raw_text: "手冲咖啡",
                    explicit: false,
                    top_k: 3,
                    byte_budget: 2048,
                    allow_graph_expand: false,
                    use_materialized_current: true,
                    deadline: Some(Instant::now() - std::time::Duration::from_millis(1)),
                    spec: ScoringSpec::default(),
                };
                run(conn, &q, &activity)
            })
            .unwrap();
        assert!(expired.hits.is_empty());
        assert!(expired.report.truncated_by_budget);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn non_dm_pipeline_blocks_cross_group_high_emotion_shared_and_pre_cutoff_graph_leaks() {
        let root = std::env::temp_dir().join(format!(
            "luna-pipeline-group-leak-{}-{}",
            std::process::id(),
            crate::memory::now_ms()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::at(&root).unwrap();
        store.ensure_role("card1").unwrap();
        let today = "2026-12-24";

        store
            .write_with(|tx| {
                // Seed note in group:g1 after cutoff.
                tx.execute(
                    "INSERT INTO memories(
                        card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                        importance,emotion,pinned,created_at_ms,updated_at_ms,source_at_ms,
                        strength,strength_on,evidence_count,evidence_on,source_scope,is_private
                    ) VALUES(
                        'card1','g1_seed',0,0,'露营','用户','群一聊到山谷露营','群一聊到山谷露营','山谷 露营',
                        4,1,0,2000,2000,2000,1.0,?1,1,?1,'group:g1',0
                    )",
                    [today],
                )?;
                // Cross-group G2 high-emotion note sharing topic & entity.
                tx.execute(
                    "INSERT INTO memories(
                        card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                        importance,emotion,pinned,created_at_ms,updated_at_ms,source_at_ms,
                        strength,strength_on,evidence_count,evidence_on,source_scope,is_private
                    ) VALUES(
                        'card1','g2_high_emo',0,0,'露营','用户','群二秘密高情绪露营','群二秘密高情绪露营','山谷 露营',
                        5,4,0,2100,2100,2100,1.0,?1,1,?1,'group:g2',0
                    )",
                    [today],
                )?;
                // Cross-group G2 shared-experience (kind=1) note sharing topic & entity.
                tx.execute(
                    "INSERT INTO memories(
                        card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                        importance,emotion,pinned,created_at_ms,updated_at_ms,source_at_ms,
                        strength,strength_on,evidence_count,evidence_on,source_scope,is_private
                    ) VALUES(
                        'card1','g2_shared',1,0,'露营','用户','群二共同经历露营','群二共同经历露营','山谷 露营',
                        5,1,0,2200,2200,2200,1.0,?1,1,?1,'group:g2',0
                    )",
                    [today],
                )?;
                // Cross-group G2 low-emotion user_fact (allowed).
                tx.execute(
                    "INSERT INTO memories(
                        card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                        importance,emotion,pinned,created_at_ms,updated_at_ms,source_at_ms,
                        strength,strength_on,evidence_count,evidence_on,source_scope,is_private
                    ) VALUES(
                        'card1','g2_public_fact',0,0,'露营','用户','群二普通偏好带保温杯','群二普通偏好带保温杯','保温杯',
                        4,1,0,2300,2300,2300,1.0,?1,1,?1,'group:g2',0
                    )",
                    [today],
                )?;
                // Same-group G1 pre-cutoff note whose updated_at_ms was bumped past cutoff.
                tx.execute(
                    "INSERT INTO memories(
                        card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                        importance,emotion,pinned,created_at_ms,updated_at_ms,source_at_ms,
                        strength,strength_on,evidence_count,evidence_on,source_scope,is_private
                    ) VALUES(
                        'card1','g1_old_cleared',0,0,'露营','用户','清空前旧山谷露营记录','清空前旧山谷露营记录','山谷 露营',
                        5,2,1,500,3000,500,1.0,?1,1,?1,'group:g1',0
                    )",
                    [today],
                )?;
                // Same-group G1 private note (must stay hidden).
                tx.execute(
                    "INSERT INTO memories(
                        card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                        importance,emotion,pinned,created_at_ms,updated_at_ms,source_at_ms,
                        strength,strength_on,evidence_count,evidence_on,source_scope,is_private
                    ) VALUES(
                        'card1','g1_private',0,0,'露营','用户','群一私密露营备注','群一私密露营备注','山谷 露营',
                        5,1,0,2400,2400,2400,1.0,?1,1,?1,'group:g1',1
                    )",
                    [today],
                )?;
                for nid in [
                    "g1_seed",
                    "g2_high_emo",
                    "g2_shared",
                    "g2_public_fact",
                    "g1_old_cleared",
                    "g1_private",
                ] {
                    tx.execute(
                        "INSERT INTO memory_entities(card_id,entity,note_id) VALUES('card1','山谷',?1)",
                        [nid],
                    )?;
                }
                Ok(())
            })
            .unwrap();

        let kw = Keywords::new(["山谷露营".to_owned()]);
        let expr = kw.expression();
        let output = store
            .read_with(|conn| {
                let activity = Activity::read(conn, "card1", today)?;
                let q = PipelineQuery {
                    card: "card1",
                    today,
                    before_ms: 999_999,
                    cutoff_ms: 1_000,
                    scope: "group:g1",
                    keywords: &kw,
                    expression: &expr,
                    raw_text: "山谷露营",
                    explicit: false,
                    top_k: 10,
                    byte_budget: 4096,
                    allow_graph_expand: true,
                    use_materialized_current: true,
                    deadline: None,
                    spec: ScoringSpec::default(),
                };
                run(conn, &q, &activity)
            })
            .unwrap();

        let ids: BTreeSet<&str> = output.hits.iter().map(|h| h.note.id.as_str()).collect();
        assert!(ids.contains("g1_seed"));
        assert!(ids.contains("g2_public_fact"));
        assert!(!ids.contains("g2_high_emo"), "leaked G2 high-emotion note: {ids:?}");
        assert!(!ids.contains("g2_shared"), "leaked G2 shared-experience note: {ids:?}");
        assert!(!ids.contains("g1_old_cleared"), "leaked pre-cutoff note: {ids:?}");
        assert!(!ids.contains("g1_private"), "leaked private note: {ids:?}");

        let _ = std::fs::remove_dir_all(&root);
    }
}
