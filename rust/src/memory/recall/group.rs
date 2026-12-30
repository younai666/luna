use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use rusqlite::{named_params, params, Connection, OptionalExtension};
use serde::Serialize;

use super::super::input::meta;
use super::super::lifecycle::Phase;
use super::super::store::{Activity, DbResult, Memory, ROW_FIELDS};
use super::super::ForgetTarget;
use super::{
    add, add_memory, clean, group_citation, rank_hit, sort_hits, RecallQuery, GAP, MAX_RECALL,
    UNWITHDRAWN_GROUP_NOTE,
};

// Unlike durable group facts, a DM projection always needs current evidence.
// A cleared, expired or withdrawn private source cannot cross into a group.
pub(in crate::memory) const PUBLIC_DM_LIVE_EVIDENCE: &str = "m.source_scope='dm' AND m.group_summary IS NOT NULL
    AND m.kind=0 AND m.emotion<4
    AND EXISTS(SELECT 1 FROM memory_evidence e WHERE e.card_id=m.card_id AND e.note_id=m.note_id)
    AND NOT EXISTS(
        SELECT 1 FROM memory_evidence e
        LEFT JOIN chat_messages s ON s.conversation_id=e.conversation_id AND s.message_id=e.message_id
        LEFT JOIN conversations c ON c.conversation_id=e.conversation_id AND c.card_id=m.card_id
        WHERE e.card_id=m.card_id AND e.note_id=m.note_id AND (
            s.row_id IS NULL OR c.card_id IS NULL OR c.deleted=1 OR s.recalled=1 OR s.is_user=0
            OR s.sent_at_ms<=:cutoff OR s.sent_at_ms>=:before
            OR s.expires_on<:today OR EXISTS(
                SELECT 1 FROM hidden_memory_sources h
                WHERE h.conversation_id=e.conversation_id AND h.message_id=e.message_id)))";

pub(in crate::memory) const PUBLIC_DM_FACT: &str = "m.source_scope='dm' AND m.group_summary IS NOT NULL
    AND m.kind=0 AND m.emotion<4
    AND EXISTS(SELECT 1 FROM note_sharing p WHERE p.card_id=m.card_id AND p.note_id=m.note_id
        AND p.group_id=:group_id)
    AND EXISTS(SELECT 1 FROM memory_evidence e WHERE e.card_id=m.card_id AND e.note_id=m.note_id)
    AND NOT EXISTS(
        SELECT 1 FROM memory_evidence e
        LEFT JOIN chat_messages s ON s.conversation_id=e.conversation_id AND s.message_id=e.message_id
        LEFT JOIN conversations c ON c.conversation_id=e.conversation_id AND c.card_id=m.card_id
        WHERE e.card_id=m.card_id AND e.note_id=m.note_id AND (
            s.row_id IS NULL OR c.card_id IS NULL OR c.deleted=1 OR s.recalled=1 OR s.is_user=0
            OR s.sent_at_ms<=:cutoff OR s.sent_at_ms>=:before
            OR s.expires_on<:today OR EXISTS(
                SELECT 1 FROM hidden_memory_sources h
                WHERE h.conversation_id=e.conversation_id AND h.message_id=e.message_id)))";

#[derive(Debug, Default, Serialize)]
pub(crate) struct GroupDialogueContext {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub observations: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recent_daily: Vec<String>,
}

impl GroupDialogueContext {
    pub(crate) fn is_empty(&self) -> bool {
        self.observations.is_empty() && self.recent_daily.is_empty()
    }
}

pub(crate) fn group_dialogue_context(
    db: &Connection,
    card: &str,
    group_id: &str,
    today: &str,
    query: &RecallQuery,
) -> DbResult<GroupDialogueContext> {
    let cutoff: Option<i64> = db
        .prepare_cached(
            "SELECT coalesce(r.cleared_at_ms,0) FROM chat_group_members a
             JOIN chat_groups g USING(group_id) LEFT JOIN role_memory r USING(card_id)
             WHERE a.group_id=?1 AND a.card_id=?2 AND g.deleted=0 AND coalesce(r.deleted,0)=0",
        )?
        .query_row(params![group_id, card], |r| r.get(0))
        .optional()?;
    let Some(cutoff) = cutoff else {
        return Ok(GroupDialogueContext::default());
    };
    let group_scope = format!("group:{group_id}");
    let before = query.before_ms;
    let use_materialized =
        super::super::pipeline::can_use_materialized_current(db, card, before)?;
    let pick = |pair: &'static (String, String)| -> &'static str {
        if use_materialized { &pair.0 } else { &pair.1 }
    };
    static PINS_SQL: LazyLock<(String, String)> = LazyLock::new(|| {
        let make = |cur: &str| {
            format!(
                "SELECT {ROW_FIELDS} FROM memories m WHERE m.card_id=:card AND m.retired=0 AND m.archived=0 AND m.is_private=0
                 AND (m.expires_on IS NULL OR m.expires_on>=:today) AND m.source_at_ms>:cutoff
                 AND m.source_at_ms<:before AND (m.source_scope<>'dm' OR {cur}) AND m.pinned=1
                 AND ((m.source_scope<>'dm' AND (m.source_scope=:group_scope OR (m.kind=0 AND m.emotion<4))
                 AND {UNWITHDRAWN_GROUP_NOTE}) OR ({PUBLIC_DM_FACT}))
                 ORDER BY m.importance DESC,m.updated_at_ms DESC LIMIT :limit"
            )
        };
        let hist = super::current_state(":before");
        (make("m.is_current=1"), make(&hist))
    });
    static FTS_SQL: LazyLock<(String, String)> = LazyLock::new(|| {
        let make = |cur: &str| {
            format!(
                "SELECT {ROW_FIELDS} FROM memory_fts JOIN memories m ON m.row_id=memory_fts.rowid
                 WHERE memory_fts MATCH :expression AND m.card_id=:card AND m.retired=0 AND m.archived=0 AND m.is_private=0
                 AND (m.expires_on IS NULL OR m.expires_on>=:today) AND m.source_at_ms>:cutoff
                 AND m.source_at_ms<:before AND (m.source_scope<>'dm' OR {cur})
                 AND m.source_scope<>'dm' AND (m.source_scope=:group_scope OR (m.kind=0 AND m.emotion<4))
                 AND {UNWITHDRAWN_GROUP_NOTE}
                 ORDER BY bm25(memory_fts),m.updated_at_ms DESC LIMIT 36"
            )
        };
        let hist = super::current_state(":before");
        (make("m.is_current=1"), make(&hist))
    });
    static SUMMARY_SQL: LazyLock<(String, String)> = LazyLock::new(|| {
        let make = |cur: &str| {
            format!(
                "SELECT {ROW_FIELDS} FROM note_sharing p
                 JOIN memories m ON m.card_id=p.card_id AND m.note_id=p.note_id
                 WHERE p.card_id=:card AND p.group_id=:group_id
                 AND m.retired=0 AND m.archived=0 AND m.is_private=0
                 AND (m.expires_on IS NULL OR m.expires_on>=:today) AND m.source_at_ms>:cutoff
                 AND m.source_at_ms<:before AND {cur} AND {PUBLIC_DM_LIVE_EVIDENCE}
                 AND EXISTS(SELECT 1 FROM json_each(:words) WHERE instr(lower(m.group_summary),value)>0)
                 ORDER BY m.source_at_ms DESC LIMIT 36"
            )
        };
        let hist = super::current_state(":before");
        (make("m.is_current=1"), make(&hist))
    });
    let activity = Activity::read(db, card, today)?;
    let mut output = GroupDialogueContext::default();
    let mut seen = BTreeSet::new();
    let expression = query.keywords.expression();
    if !query.explicit {
        let pin_limit = if expression.is_empty() {
            MAX_RECALL
        } else {
            MAX_RECALL - 2
        };
        let mut statement = db.prepare_cached(pick(&PINS_SQL))?;
        let rows = statement.query_map(
            named_params! {
                ":card": card, ":group_id": group_id, ":group_scope": group_scope, ":today": today,
                ":cutoff": cutoff, ":before": before, ":limit": pin_limit as i64,
            },
            Memory::read,
        )?;
        for note in rows {
            add_group_memory(
                &mut output.observations,
                &mut seen,
                &note?,
                &activity,
                today,
            );
        }
    }

    let prior = output.observations.len();
    if !expression.is_empty() {
        let mut statement = db.prepare_cached(pick(&FTS_SQL))?;
        let mut hits = Vec::new();
        for note in statement.query_map(
            named_params! {
                ":card": card, ":group_scope": group_scope, ":today": today,
                ":cutoff": cutoff, ":before": before, ":expression": expression,
            },
            Memory::read,
        )? {
            let note = note?;
            let matched = query.keywords.grade_indexed(
                &note.normalized,
                note.terms.split_ascii_whitespace(),
                query.explicit,
            );
            hits.extend(rank_hit(note, matched, &activity, query));
        }

        // Match the projection itself. The raw DM text and its tags must not
        // act as a keyword side channel into the group.
        let query_words = query.keywords.query_terms();
        if !query_words.is_empty() {
            let words = serde_json::to_string(&query_words)?;
            let mut statement = db.prepare_cached(pick(&SUMMARY_SQL))?;
            for note in statement.query_map(
                named_params! {
                    ":card": card, ":group_id": group_id, ":today": today, ":cutoff": cutoff, ":before": before, ":words": words,
                },
                Memory::read,
            )? {
                let note = note?;
                let matched = query.keywords.grade(note.group_summary.as_deref().unwrap_or_default(), query.explicit);
                hits.extend(rank_hit(note, matched, &activity, query));
            }
        }
        sort_hits(&mut hits);
        if let Some(best) = hits.first() {
            for hit in hits.iter().take_while(|hit| hit.score >= best.score * 0.56) {
                add_group_memory(
                    &mut output.observations,
                    &mut seen,
                    &hit.note,
                    &activity,
                    today,
                );
                if output.observations.len() == MAX_RECALL {
                    break;
                }
            }

            if output.observations.len() < MAX_RECALL && best.note.source_scope != "dm" {
                static RELATED_SQL: LazyLock<(String, String)> = LazyLock::new(|| {
                    let make = |cur: &str| {
                        format!(
                            "SELECT {ROW_FIELDS} FROM memories m WHERE m.card_id=:card AND m.retired=0 AND m.archived=0 AND m.is_private=0
                             AND (m.expires_on IS NULL OR m.expires_on>=:today) AND m.source_at_ms>:cutoff
                             AND m.source_at_ms<:before AND (m.source_scope<>'dm' OR {cur})
                             AND m.source_scope<>'dm' AND (m.source_scope=:group_scope OR (m.kind=0 AND m.emotion<4))
                             AND {UNWITHDRAWN_GROUP_NOTE}
                             AND m.note_id<>:seed AND (m.topic=:topic OR m.note_id IN (
                                 SELECT b.note_id FROM memory_entities a JOIN memory_entities b USING(card_id,entity)
                                 WHERE a.card_id=:card AND a.note_id=:seed))
                             ORDER BY m.importance+m.emotion DESC,m.updated_at_ms DESC LIMIT 8"
                        )
                    };
                    let hist = super::current_state(":before");
                    (make("m.is_current=1"), make(&hist))
                });
                let mut related = db.prepare_cached(pick(&RELATED_SQL))?;
                for note in related.query_map(
                    named_params! {
                        ":card": card, ":group_scope": group_scope, ":today": today,
                        ":cutoff": cutoff, ":before": before, ":seed": best.note.id, ":topic": best.note.topic,
                    },
                    Memory::read,
                )? {
                    let note = note?;
                    if note.state(&activity).phase() == Phase::Active
                        && add_group_memory(&mut output.observations, &mut seen, &note, &activity, today)
                    {
                        break;
                    }
                }
            }
        }
    }

    if query.recent && prior == output.observations.len() && prior < MAX_RECALL {
        static RECENT_SQL: LazyLock<(String, String)> = LazyLock::new(|| {
            let make = |cur: &str| {
                format!(
                    "SELECT {ROW_FIELDS} FROM memories m WHERE m.card_id=:card AND m.retired=0 AND m.archived=0 AND m.is_private=0
                     AND (m.expires_on IS NULL OR m.expires_on>=:today) AND m.source_at_ms>:cutoff
                     AND m.source_at_ms<:before AND (m.source_scope<>'dm' OR {cur})
                     AND m.source_scope<>'dm' AND (m.source_scope=:group_scope OR (m.kind=0 AND m.emotion<4))
                     AND {UNWITHDRAWN_GROUP_NOTE}
                     ORDER BY m.source_at_ms DESC LIMIT :limit"
                )
            };
            let hist = super::current_state(":before");
            (make("m.is_current=1"), make(&hist))
        });
        let limit = (MAX_RECALL - prior).min(2);
        let mut statement = db.prepare_cached(pick(&RECENT_SQL))?;
        for note in statement.query_map(
            named_params! {
                ":card": card, ":group_scope": group_scope, ":today": today,
                ":cutoff": cutoff, ":before": before, ":limit": limit as i64,
            },
            Memory::read,
        )? {
            add_group_memory(
                &mut output.observations,
                &mut seen,
                &note?,
                &activity,
                today,
            );
        }
    }

    static DAILY_SQL: LazyLock<(String, String)> = LazyLock::new(|| {
        let make = |cur: &str| {
            format!(
                "SELECT m.group_summary FROM note_sharing p
                 JOIN memories m ON m.card_id=p.card_id AND m.note_id=p.note_id
                 WHERE p.card_id=:card AND p.group_id=:group_id
                 AND m.retired=0 AND m.archived=0 AND m.is_private=0
                 AND (m.expires_on IS NULL OR m.expires_on>=:today) AND m.source_at_ms>:cutoff
                 AND m.source_at_ms<:before AND {cur} AND {PUBLIC_DM_LIVE_EVIDENCE} AND m.source_at_ms>:after
                 ORDER BY m.source_at_ms DESC LIMIT 18"
            )
        };
        let hist = super::current_state(":before");
        (make("m.is_current=1"), make(&hist))
    });
    let after = cutoff.max(before - GAP.as_millis() as i64);
    let mut daily = db.prepare_cached(pick(&DAILY_SQL))?;
    for summary in daily.query_map(
        named_params! {
            ":card": card, ":group_id": group_id, ":today": today, ":cutoff": cutoff, ":before": before, ":after": after,
        },
        |r| r.get::<_, String>(0),
    )? {
        if add(&mut output.recent_daily, &mut seen, &summary?)
            && output.recent_daily.len() == MAX_RECALL
        {
            break;
        }
    }
    Ok(output)
}

fn add_group_memory(
    output: &mut Vec<String>,
    seen: &mut BTreeSet<String>,
    note: &Memory,
    activity: &Activity,
    today: &str,
) -> bool {
    if note.source_scope == "dm" {
        return note
            .group_summary
            .as_ref()
            .is_some_and(|summary| add(output, seen, summary));
    }
    add_memory(output, seen, note, activity, today)
}

pub(super) fn recent_group_updates(
    db: &Connection,
    card: &str,
    query: &RecallQuery,
    cutoff: i64,
) -> DbResult<(Vec<String>, Vec<String>)> {
    let before = query.before_ms;
    let mut statement = db.prepare_cached(
        "SELECT m.group_id,g.name,m.turn_id,substr(m.content,1,1200), (
             SELECT substr(t.content,1,1200) FROM group_messages t
             WHERE t.group_id=m.group_id AND t.turn_id=m.turn_id AND t.sender_card_id IS NULL AND t.message_kind='chat'
             AND t.position<m.position AND t.recalled=0 AND t.sent_at_ms>?4 AND t.sent_at_ms<?3
             AND NOT EXISTS(SELECT 1 FROM hidden_group_memory_sources h
                 WHERE h.card_id=?1 AND h.group_id=t.group_id AND h.message_id=t.message_id)
             ORDER BY t.position DESC LIMIT 1)
         FROM group_messages m JOIN chat_groups g USING(group_id)
         WHERE m.sender_card_id=?1 AND m.recalled=0 AND g.deleted=0
         AND m.sent_at_ms>?2 AND m.sent_at_ms<?3 AND m.content<>''
         AND NOT EXISTS(SELECT 1 FROM hidden_group_memory_sources h
             WHERE h.card_id=?1 AND h.group_id=m.group_id AND h.message_id=m.message_id)
         AND NOT EXISTS(SELECT 1 FROM group_messages u
             WHERE u.group_id=m.group_id AND u.turn_id=m.turn_id
             AND u.sender_card_id IS NULL AND u.message_kind='chat' AND u.position<m.position AND (u.recalled=1
             OR EXISTS(SELECT 1 FROM hidden_group_memory_sources h
                 WHERE h.card_id=?1 AND h.group_id=u.group_id AND h.message_id=u.message_id)))
         ORDER BY m.sent_at_ms DESC,m.row_id DESC LIMIT 30",
    )?;
    let after = cutoff.max(before - GAP.as_millis() as i64);
    let rows = statement.query_map(params![card, after, before, cutoff], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, Option<String>>(4)?,
        ))
    })?;
    let mut seen_turns = BTreeSet::new();
    let mut candidates = Vec::new();
    for row in rows {
        let (id, name, turn, own, topic) = row?;
        let Some(own) = group_excerpt(&own, 100) else {
            continue;
        };
        let label = group_citation(&name);
        let detail = topic
            .as_deref()
            .filter(|topic| ForgetTarget::from_request(topic).is_none())
            .and_then(|topic| group_excerpt(topic, 60));
        let line = match detail {
            Some(detail) => format!("{label} 对方聊到「{detail}」，你说「{own}」"),
            None => format!("{label} 你说「{own}」"),
        };
        let hit = query.keywords.grade(&line, false);
        let score = if hit.precise { hit.relevance } else { 0.0 };
        candidates.push((hit.precise, score, id, turn, line));
    }
    // Stable sort keeps recency on ties; apply per-group limits after ranking.
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)));
    let mut counts = BTreeMap::<_, usize>::new();
    let mut updates = Vec::new();
    let mut ambient = Vec::new();
    let explicit = query.raw_text.contains("群里") || query.raw_text.contains("群聊");
    for (precise, _, id, turn, line) in candidates {
        let count = counts.entry(id.clone()).or_default();
        if *count == 3 || !seen_turns.insert((id, turn)) {
            continue;
        }
        *count += 1;
        if explicit || precise {
            updates.push(line);
        } else if updates.is_empty() {
            ambient.push(line);
            break;
        } else {
            break;
        }
        if updates.len() == MAX_RECALL {
            break;
        }
    }
    Ok((updates, ambient))
}

pub(in crate::memory) fn group_excerpt(raw: &str, limit: usize) -> Option<String> {
    let text = crate::stickers::without_captions(raw);
    let text = clean(&text.replace("[图片]", ""), limit);
    (!text.is_empty() && !meta(&text)).then_some(text)
}
