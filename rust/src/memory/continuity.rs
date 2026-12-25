use super::{
    lifecycle::Phase,
    store::{Activity, DbResult, Memory, ROW_FIELDS},
};
use rusqlite::{params, Connection};
use std::collections::BTreeSet;
use std::sync::LazyLock;

#[derive(Debug, Default, Clone)]
pub(crate) struct Continuity {
    pub note_ids: BTreeSet<String>,
    pub relationship: Vec<String>,
    pub self_events: Vec<String>,
}
impl Continuity {
    pub fn lines(mut self) -> Vec<String> {
        self.relationship.append(&mut self.self_events);
        self.relationship
    }
}

// A later event supersedes prior states, not timeless facts sharing its topic.
// `before` is a SQL parameter, never user text.
pub(super) fn current_state(before: &str) -> String {
    format!("((m.kind<>2 AND m.event_on IS NULL AND m.expires_on IS NULL AND NOT EXISTS (
                SELECT 1 FROM note_context x WHERE x.card_id=m.card_id AND x.note_id=m.note_id
                AND x.phase IN ('open','closed','boundary','bond'))) OR NOT EXISTS (
                SELECT 1 FROM memories n INDEXED BY memories_topic_current LEFT JOIN note_context v USING(card_id,note_id)
                WHERE n.card_id=m.card_id AND n.topic=m.topic AND n.subject=m.subject
                AND n.retired=0 AND n.archived=0 AND n.source_scope='dm' AND n.source_at_ms<{before}
                AND (n.source_at_ms,n.row_id)>(m.source_at_ms,m.row_id)
                AND ((n.kind=m.kind AND (m.kind=2 OR v.phase IN ('open','closed','boundary','bond')))
                     OR (m.kind=1 AND v.phase='boundary'))))")
}

// One bounded stream per role. The newest grounded state wins; never feed a
// private life event to the group planner or treat it as the user's commitment.
pub(super) fn current(
    db: &Connection,
    card: &str,
    day: &str,
    before: i64,
    activity: &Activity,
) -> DbResult<Continuity> {
    let use_materialized = super::pipeline::can_use_materialized_current(db, card, before)?;
    static SQL_MAT: LazyLock<String> = LazyLock::new(|| build_current_sql("m.is_current=1"));
    static SQL_HIST: LazyLock<String> =
        LazyLock::new(|| build_current_sql(&current_state("?3")));
    let sql = if use_materialized {
        &*SQL_MAT
    } else {
        &*SQL_HIST
    };
    let mut query = db.prepare_cached(sql)?;
    let mut seen = BTreeSet::new();
    let mut result = Continuity::default();
    let mut counts = [0usize; 4];
    for row in query.query_map(params![card, day, before], |r| {
        Ok((Memory::read(r)?, r.get::<_, Option<String>>("phase")?))
    })? {
        let (note, phase) = row?;
        if !seen.insert((note.kind, note.subject.clone(), note.topic.clone()))
            || note.state(activity).phase() == Phase::Dormant
        {
            continue;
        }
        let (bucket, label) = match phase.as_deref() {
            Some("boundary") => (0, "相处边界"),
            Some("bond") if note.role_quote.is_some() => (1, "相处片段"),
            Some("bond") if note.evidence_on.as_str() < day => (1, "过往共同经历"),
            Some("bond") => (1, "共同经历"),
            Some("closed") if note.kind == 2 => (3, "你的近况，已结束"),
            Some("open") if note.kind == 2 => (3, "你的近况，上次仍在进行"),
            _ if note.kind == 2 => (3, "你的近况"),
            Some("closed") => (2, "已结束，勿追问"),
            _ => (2, "尚未结束，结果未知"),
        };
        if counts[bucket] >= 2 {
            continue;
        }
        counts[bucket] += 1;
        result.note_ids.insert(note.id.clone());
        let target = if bucket == 3 {
            &mut result.self_events
        } else {
            &mut result.relationship
        };
        if note.id.starts_with("import:") {
            target.push(note.continuity_text());
            continue;
        }
        target.push(format!(
            "{} · {}：{}",
            note.evidence_on,
            label,
            note.continuity_text()
        ));
    }
    Ok(result)
}

fn build_current_sql(current: &str) -> String {
    format!(
        "WITH recent AS (
            SELECT m.row_id FROM memories m LEFT JOIN note_context c USING(card_id,note_id)
            WHERE m.card_id=?1 AND m.retired=0 AND m.archived=0 AND m.source_scope='dm'
            AND m.source_at_ms<?3 AND (m.expires_on IS NULL OR m.expires_on>=?2)
            AND (m.kind=2 OR c.phase IN ('open','closed','bond','boundary'))
            AND (c.phase IS NOT 'open' OR m.followed_up_at_ms IS NULL)
            AND {current}
            ORDER BY m.source_at_ms DESC,m.row_id DESC LIMIT 32
        ), ranked AS (
            SELECT m.row_id, row_number() OVER (PARTITION BY c.phase ORDER BY
                m.pinned DESC,m.importance DESC,m.source_at_ms DESC,m.row_id DESC) AS priority
            FROM note_context c INDEXED BY context_phase CROSS JOIN memories m USING(card_id,note_id)
            WHERE c.card_id=?1 AND c.phase IN ('boundary','open') AND m.source_scope='dm'
            AND m.retired=0 AND m.archived=0 AND m.source_at_ms<?3
            AND (m.expires_on IS NULL OR m.expires_on>=?2)
            AND (c.phase='boundary' OR m.kind=2 OR (m.event_on BETWEEN ?2 AND date(?2,'+1 day') AND m.followed_up_at_ms IS NULL))
            AND {current}
        ), anchor AS (
            SELECT m.row_id FROM memories m JOIN note_context c USING(card_id,note_id)
            WHERE m.card_id=?1 AND (m.kind=1 OR m.note_id LIKE 'import:%') AND c.phase='bond' AND m.source_scope='dm'
            AND m.retired=0 AND m.archived=0 AND m.source_at_ms<?3 AND m.evidence_on<?2
            AND (m.expires_on IS NULL OR m.expires_on>=?2) AND (m.pinned OR m.importance>=4)
            AND NOT EXISTS (SELECT 1 FROM memories n INDEXED BY memories_topic_current
                WHERE n.card_id=m.card_id AND n.topic=m.topic AND n.subject=m.subject
                AND n.retired=0 AND n.archived=0 AND n.source_scope='dm' AND n.source_at_ms<?3
                AND (n.source_at_ms,n.row_id)>(m.source_at_ms,m.row_id))
            ORDER BY m.pinned DESC,m.importance DESC,m.evidence_count DESC,m.source_at_ms DESC LIMIT 1
        ), focus AS MATERIALIZED (
            SELECT row_id FROM ranked WHERE priority<=4 UNION SELECT row_id FROM anchor
        ) SELECT {ROW_FIELDS}, c.phase FROM memories m LEFT JOIN note_context c USING(card_id,note_id)
        WHERE m.row_id IN (SELECT row_id FROM recent UNION SELECT row_id FROM focus)
        ORDER BY m.row_id IN (SELECT row_id FROM focus) DESC,m.source_at_ms DESC,m.row_id DESC"
    )
}

// An old value is never a normal candidate. Traverse only a live, unbroken
// supersession chain and require every old source to still be present.
pub(super) fn previous(
    db: &Connection,
    card: &str,
    day: &str,
    cutoff: i64,
    query: &str,
) -> DbResult<Vec<String>> {
    use super::terms::terms;
    let q = query.to_ascii_lowercase();
    if ![
        "以前",
        "之前",
        "原来",
        "最早",
        "过去",
        "变化",
        "曾经",
        "曾住",
        "搬过",
        "used to",
        "previously",
        "before",
    ]
    .iter()
    .any(|cue| q.contains(cue))
        || !q.contains(['?', '？'])
            && !super::timeline::asks_about_chat(query)
            && !["哪", "什么", "怎么", "几次", "回顾"]
                .iter()
                .any(|cue| q.contains(cue))
    {
        return Ok(vec![]);
    }
    let words = terms(&q);
    if words.is_empty() {
        return Ok(vec![]);
    }
    let mut stmt=db.prepare_cached("WITH RECURSIVE versions(id,latest,depth) AS (
       SELECT c.previous_id,n.note_id,1 FROM note_context c JOIN memories n USING(card_id,note_id)
       WHERE n.card_id=?1 AND n.retired=0 AND n.archived=0 AND n.kind=0 AND n.source_scope='dm'
       AND n.source_at_ms>?3 AND (n.expires_on IS NULL OR n.expires_on>=?2) AND c.previous_id IS NOT NULL AND c.phase<>'review'
       UNION ALL SELECT c.previous_id,v.latest,v.depth+1 FROM versions v JOIN note_context c ON c.card_id=?1 AND c.note_id=v.id
       JOIN memories p ON p.card_id=c.card_id AND p.note_id=c.note_id
       WHERE v.depth<3 AND c.previous_id IS NOT NULL AND c.phase<>'review' AND p.retired=1 AND p.archived=0)
       SELECT n.content,o.content,o.evidence_on,n.topic,n.note_id FROM versions v
       JOIN memories o ON o.card_id=?1 AND o.note_id=v.id JOIN memories n ON n.card_id=?1 AND n.note_id=v.latest
       WHERE o.retired=1 AND o.archived=0 AND o.source_scope='dm' AND o.kind=0 AND o.source_at_ms>?3
       AND o.topic=n.topic AND o.subject=n.subject AND (o.expires_on IS NULL OR o.expires_on>=?2)
       AND NOT EXISTS(SELECT 1 FROM memory_evidence e LEFT JOIN chat_messages s USING(conversation_id,message_id)
         LEFT JOIN conversations h ON h.conversation_id=e.conversation_id AND h.card_id=e.card_id
         WHERE e.card_id=?1 AND e.note_id=o.note_id AND (s.row_id IS NULL OR s.recalled=1 OR h.deleted IS NOT 0 OR s.sent_at_ms<=?3))
       ORDER BY n.source_at_ms DESC,v.depth LIMIT 48")?;
    let mut rows = stmt.query(params![card, day, cutoff])?;
    let mut best = 0;
    let mut chain = String::new();
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(4)?;
        let tokens = terms(&format!(
            "{} {} {}",
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(3)?
        ));
        let topic = terms(&row.get::<_, String>(3)?);
        let score = words
            .intersection(&tokens)
            .filter(|word| {
                topic.contains(*word)
                    || !matches!(
                        word.as_str(),
                        "以前"
                            | "原来"
                            | "之前"
                            | "现在"
                            | "曾经"
                            | "过去"
                            | "那时"
                            | "后来"
                            | "before"
                            | "previously"
                            | "used"
                    )
            })
            .count();
        if id != chain {
            if score <= best {
                continue;
            }
            best = score;
            chain = id;
            result.clear();
            result.push(format!("当前：{}", row.get::<_, String>(0)?));
        }
        result.push(format!(
            "历史版本（{}，已被更正）：{}",
            row.get::<_, String>(2)?,
            row.get::<_, String>(1)?
        ));
    }
    Ok(result)
}
