use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;
use std::time::Instant;

use chrono::{FixedOffset, TimeDelta};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::chat_time::{MessageGap, MessageTime};
use crate::request_tasks;

use super::continuity::current_state;
use super::input::{meta, prompt_text, signal, Signal};
use super::lifecycle::{Event, Phase};
use super::store::{
    history, impression, recent_states, visible_threads, Activity, DbResult, Memory, Store,
    ROW_FIELDS,
};
use super::terms::{normalize, Keywords, Match};
use super::timeline::{
    asks_about_recent_memory, recall_cue, timeline_quotes, DialogueQuotes, HistoryIntent, Timeline,
};
use super::{now_ms, IMPRESSION_LIMIT, RECENT_QUERY_MESSAGES};

const MAX_RECALL: usize = 5;
const GAP: TimeDelta = TimeDelta::hours(3);

mod group;
mod social;
pub(super) use group::group_excerpt;
use group::recent_group_updates;
pub(crate) use group::{group_dialogue_context, GroupDialogueContext};

// Saved notes survive a history clear. A matching, explicitly recalled source
// withdraws a group note. Join on both scope and message ID.
const UNWITHDRAWN_GROUP_NOTE: &str = "(m.source_scope='dm' OR NOT EXISTS(
    SELECT 1 FROM memory_evidence e JOIN group_messages s
        ON s.group_id=e.conversation_id AND s.message_id=e.message_id
    WHERE e.card_id=m.card_id AND e.note_id=m.note_id
        AND m.source_scope='group:'||e.conversation_id AND s.recalled=1))";

pub(super) fn visible_note(before: &str) -> String {
    let current = current_state(before);
    format!("m.source_at_ms<{before} AND {UNWITHDRAWN_GROUP_NOTE} AND (m.source_scope<>'dm' OR {current})")
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct DialogueContext {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub impression: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recent_background: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ambient_group: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub observations: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub earlier_user_words: Vec<String>,
    #[serde(skip)]
    pub dialogue_quotes: Option<DialogueQuotes>,
    #[serde(skip)]
    pub learned_expressions: Vec<super::ExpressionHabit>,
}

impl DialogueContext {
    // Keep the dated, attributed version when a note has also matched FTS.
    // Never collapse similar wording, quoted evidence or different speakers.
    pub(crate) fn compact(&mut self) {
        let mut seen = BTreeSet::new();
        self.recent_background.retain(|line| seen.insert(line.clone()));
        // An impression is revisable, not a replacement for its evidence.
        for line in &self.recent_background {
            if let Some(("相处边界" | "相处片段" | "共同经历" | "过往共同经历" | "已结束，勿追问" | "尚未结束，结果未知" | "你的近况" | "你的近况，已结束" | "你的近况，上次仍在进行", text)) =
                line.split_once(" · ").and_then(|(_, entry)| entry.split_once('：'))
            {
                seen.insert(text.to_owned());
            }
        }
        self.observations.retain(|note| seen.insert(note.clone()));
        if seen.contains(self.impression.trim()) {
            self.impression.clear();
        }
    }

    pub(crate) fn background_is_empty(&self) -> bool {
        self.impression.is_empty()
            && self.recent_background.is_empty()
            && self.ambient_group.is_empty()
            && self.observations.is_empty()
            && self.earlier_user_words.is_empty()
    }
}

pub(crate) struct RecallQuery {
    keywords: Keywords,
    raw_text: String,
    explicit: bool,
    recent: bool,
    history: Option<HistoryIntent>,
    local_offset: Option<FixedOffset>,
    before_ms: i64,
}

impl RecallQuery {
    pub(crate) fn new<'a>(
        explicit: bool,
        newest_first: impl IntoIterator<Item = (&'a str, Option<MessageTime>)>,
    ) -> Self {
        let mut newest_first = newest_first.into_iter().peekable();
        let (text, time) = newest_first.peek().copied().unwrap_or_default();
        let mut queries = Vec::with_capacity(RECENT_QUERY_MESSAGES);
        let mut previous = None;
        for (message, date) in newest_first.take(RECENT_QUERY_MESSAGES) {
            if MessageGap::between(date, previous).is_some_and(|gap| gap.is_break(GAP)) {
                break;
            }
            let bounded: String = message.chars().take(950).collect();
            queries.push(match recall_cue(&bounded) {
                Some(cue) => bounded
                    .to_ascii_lowercase()
                    .replace(cue, " ")
                    .replace(['吗', '呢'], " "),
                None => bounded,
            });
            previous = date;
        }
        Self {
            keywords: Keywords::new(queries),
            raw_text: text.to_owned(),
            explicit,
            history: HistoryIntent::parse(text),
            recent: asks_about_recent_memory(text),
            local_offset: time.map(|time| *time.offset()),
            before_ms: time.map_or_else(now_ms, |time| time.timestamp_millis()),
        }
    }

    pub(crate) fn with_current_text(
        mut self,
        text: &str,
        offset: Option<FixedOffset>,
        before_ms: i64,
    ) -> Self {
        self.raw_text = text.to_owned();
        self.history = HistoryIntent::parse(text);
        self.recent = asks_about_recent_memory(text);
        self.local_offset = offset.or(self.local_offset);
        self.before_ms = before_ms;
        self
    }
}

pub(crate) fn dialogue_context(
    card: &str,
    conversation: Option<&str>,
    start: u32,
    today: &str,
    query: RecallQuery,
    request: Option<u32>,
    deadline: Instant,
) -> DbResult<DialogueContext> {
    Store::current_with_deadline(Some(deadline))?.recall(
        card,
        conversation,
        start,
        today,
        &query,
        request,
        Some(deadline),
    )
}

struct Scope<'a> {
    represented: &'a BTreeSet<String>,
    card: &'a str,
    conversation: &'a str,
    today: &'a str,
    start: u32,
    cutoff: i64,
}

impl Store {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn recall(
        &self,
        card: &str,
        conversation: Option<&str>,
        start: u32,
        today: &str,
        query: &RecallQuery,
        request: Option<u32>,
        deadline: Option<Instant>,
    ) -> DbResult<DialogueContext> {
        let (output, ()) = self.recall_with_snapshot(
            card,
            conversation,
            start,
            today,
            query,
            request,
            deadline,
            |_| Ok(()),
        )?;
        Ok(output)
    }

    /// Runs DM recall and an optional caller read inside a single SQLite
    /// connection lease and consistent read snapshot transaction.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn recall_with_snapshot<T>(
        &self,
        card: &str,
        conversation: Option<&str>,
        start: u32,
        today: &str,
        query: &RecallQuery,
        request: Option<u32>,
        deadline: Option<Instant>,
        extra: impl FnOnce(&Connection) -> DbResult<T>,
    ) -> DbResult<(DialogueContext, T)> {
        let mut conn = self.connect(deadline)?;
        let tx = conn.transaction()?;
        let output = self.recall_in_tx(&tx, card, conversation, start, today, query)?;
        let side = extra(&tx)?;
        tx.commit()?;
        if request_tasks::cancelled(request) {
            return Err("请求已取消".into());
        }
        Ok((output, side))
    }

    fn recall_in_tx(
        &self,
        tx: &Connection,
        card: &str,
        conversation: Option<&str>,
        start: u32,
        today: &str,
        query: &RecallQuery,
    ) -> DbResult<DialogueContext> {
        let mut group_names = HashMap::<String, String>::new();
        let role: Option<(i64, i64, bool)> = tx
            .prepare_cached("SELECT cleared_at_ms,epoch,deleted FROM role_memory WHERE card_id=?1")?
            .query_row([card], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        if role.is_some_and(|(_, _, deleted)| deleted) {
            return Ok(DialogueContext::default());
        }
        let cutoff = role.map_or(0, |(cutoff, _, _)| cutoff);
        let (mut recent_group, ambient_group) = recent_group_updates(tx, card, query, cutoff)?;
        recent_group.extend(social::moments(tx, card, query, cutoff)?);
        let Some((cutoff, epoch, _)) = role else {
            return Ok(DialogueContext {
                recent_background: recent_group,
                ambient_group,
                ..DialogueContext::default()
            });
        };
        let activity = Activity::read(tx, card, today)?;
        let mut continuity =
            super::continuity::current(tx, card, today, query.before_ms, &activity)?;
        let represented = std::mem::take(&mut continuity.note_ids);
        let mut output = DialogueContext {
            recent_background: continuity.lines(),
            ambient_group,
            impression: clean(&impression(tx, card, today, &activity)?, IMPRESSION_LIMIT),
            learned_expressions: if !query.explicit {
                self.select_expressions(tx, super::ExpressionScope::Dm, card, &query.raw_text)?
            } else {
                Vec::new()
            },
            ..DialogueContext::default()
        };
        output.recent_background.extend(super::continuity::previous(
            tx,
            card,
            today,
            cutoff,
            &query.raw_text,
        )?);
        let conversation = conversation.unwrap_or("");
        let scope = Scope {
            represented: &represented,
            card,
            conversation,
            today,
            start,
            cutoff,
        };
        let current = if conversation.is_empty() {
            None
        } else {
            history(tx, conversation)?
        }
        .filter(|old| old.card == card && !old.deleted);
        if let Some(old) = &current {
            for thread in visible_threads(
                tx,
                conversation,
                &old.summary,
                start.min(old.retained),
                cutoff,
                today,
            )? {
                let text = clean(&thread.text, 165);
                output.recent_background.push(if thread.narrative {
                    format!("会话进展（含角色叙述）：{text}")
                } else {
                    text
                });
            }
            output.recent_background.extend(
                recent_states(tx, card, Some(conversation), query.before_ms)?
                    .into_iter()
                    .map(|state| format!("用户近况：{}", clean(&state.text, 180))),
            );
        }
        output.recent_background.extend(recent_group);
        if let Some(intent) = query.history {
            output.dialogue_quotes = timeline_quotes(
                tx,
                &Timeline {
                    card,
                    conversation,
                    today,
                    cutoff,
                    offset: query.local_offset,
                    before_ms: query.before_ms,
                },
                intent,
            )?;
        }
        let slots = MAX_RECALL
            - output
                .dialogue_quotes
                .as_ref()
                .map_or(0, |quotes| quotes.lines.len());
        let mut seen = BTreeSet::new();
        let expression = query.keywords.expression();
        static PINS_SQL: LazyLock<String> = LazyLock::new(|| {
            let visible = visible_note("?3");
            format!(
                "SELECT {ROW_FIELDS} FROM memories m
                 WHERE card_id=?1 AND pinned=1 AND retired=0 AND archived=0 AND (expires_on IS NULL OR expires_on>=?2)
                 AND {visible}
                 ORDER BY importance DESC,updated_at_ms DESC LIMIT ?4"
            )
        });
        if !query.explicit {
            let mut pins = tx.prepare_cached(&PINS_SQL)?;
            let pin_count = if expression.is_empty() {
                slots
            } else {
                slots.saturating_sub(2)
            };
            for row in pins.query_map(
                params![card, today, query.before_ms, pin_count + represented.len()],
                Memory::read,
            )? {
                if output.observations.len() >= pin_count {
                    break;
                }
                let note = row?;
                if represented.contains(&note.id) {
                    continue;
                }
                add_dm_memory(
                    tx,
                    &mut group_names,
                    &mut output.observations,
                    &mut seen,
                    &note,
                    &activity,
                    today,
                )?;
            }
        }
        if query.explicit && !expression.is_empty() && output.dialogue_quotes.is_none() {
            if let Some(old) = current {
                earlier_words(
                    tx,
                    &scope,
                    start.min(old.ready),
                    query,
                    &mut output.earlier_user_words,
                    &mut seen,
                    slots.min(4),
                )?;
            }
            if output.earlier_user_words.is_empty() {
                search_history(
                    tx,
                    &scope,
                    query,
                    &mut output.earlier_user_words,
                    &mut seen,
                    slots.min(2),
                )?;
            }
        }
        let limit = slots - output.earlier_user_words.len();
        let prior = output.observations.len();

        if !expression.is_empty() && prior < limit {
            let ranked = direct(tx, &scope, &expression, query, &activity)?;
            let score_floor = ranked.first().map_or(0.0, |rank| rank.score * 0.56);
            let seed = ranked.first().map(|hit| &hit.note);
            for hit in ranked.iter().take_while(|hit| hit.score >= score_floor) {
                if represented.contains(&hit.note.id) || !add_dm_memory(
                    tx,
                    &mut group_names,
                    &mut output.observations,
                    &mut seen,
                    &hit.note,
                    &activity,
                    today,
                )? {
                    continue;
                }
                if output.observations.len() == limit {
                    break;
                }
            }
            if let Some(seed) = seed.filter(|_| output.observations.len() < limit) {
                if let Some(note) = associated(tx, &scope, seed, &activity, &seen, query)? {
                    if self.allow_association(card, epoch, &seed.topic) {
                        add_dm_memory(
                            tx,
                            &mut group_names,
                            &mut output.observations,
                            &mut seen,
                            &note,
                            &activity,
                            today,
                        )?;
                    }
                }
            }
        }
        if output.observations.len() == prior && query.recent {
            static RECENT_SQL: LazyLock<String> = LazyLock::new(|| {
                let visible = visible_note("?3");
                format!(
                    "SELECT {ROW_FIELDS} FROM memories m
                     WHERE card_id=?1 AND (origin=2 OR kind=2) AND retired=0 AND archived=0 AND (expires_on IS NULL OR expires_on>=?2)
                     AND {visible}
                     ORDER BY updated_at_ms DESC LIMIT ?4"
                )
            });
            let mut recent = tx.prepare_cached(&RECENT_SQL)?;
            let remaining = limit.saturating_sub(prior).min(2);
            for row in recent.query_map(
                params![card, today, query.before_ms, remaining + represented.len()],
                Memory::read,
            )? {
                if output.observations.len() - prior >= remaining {
                    break;
                }
                let note = row?;
                if represented.contains(&note.id) {
                    continue;
                }
                add_dm_memory(
                    tx,
                    &mut group_names,
                    &mut output.observations,
                    &mut seen,
                    &note,
                    &activity,
                    today,
                )?;
            }
        }
        if !query.explicit && prior == output.observations.len() && !expression.is_empty() {
            search_history(
                tx,
                &scope,
                query,
                &mut output.earlier_user_words,
                &mut seen,
                slots.saturating_sub(prior).min(2),
            )?;
        }
        Ok(output)
    }
}

struct Hit {
    note: Memory,
    score: f64,
}

fn direct(
    conn: &Connection,
    scope: &Scope<'_>,
    expression: &str,
    query: &RecallQuery,
    activity: &Activity,
) -> DbResult<Vec<Hit>> {
    static DIRECT_SQL: LazyLock<String> = LazyLock::new(|| {
        let visible = visible_note("?3");
        format!(
            "SELECT {ROW_FIELDS}
            FROM memory_fts JOIN memories m ON m.row_id=memory_fts.rowid
            WHERE memory_fts MATCH ?1 AND m.card_id=?2 AND m.retired=0 AND m.archived=0
            AND (m.expires_on IS NULL OR m.expires_on>=?4) AND {visible}
            ORDER BY bm25(memory_fts),m.updated_at_ms DESC LIMIT 36"
        )
    });
    let mut statement = conn.prepare_cached(&DIRECT_SQL)?;
    let current = Keywords::new([query.raw_text.chars().take(950).collect()]);
    let query_terms: BTreeSet<&str> = query.keywords.query_terms().into_iter().collect();
    let mut candidates = Vec::new();
    let mut entity_ids = Vec::new();
    for row in statement.query_map(
        params![expression, scope.card, query.before_ms, scope.today],
        Memory::read,
    )? {
        let note = row?;
        let matched = query.keywords.grade_indexed(
            &note.normalized,
            note.terms.split_ascii_whitespace(),
            query.explicit,
        );
        let needs_entity_check = matched.relevance > 0.0
            && query.keywords.grade(&note.content, query.explicit).relevance <= 0.0
            && {
                let core_text = format!("{} {} {}", note.topic, note.subject, note.content);
                query.keywords.grade(&core_text, query.explicit).relevance <= 0.0
            };
        if needs_entity_check && !query_terms.is_empty() {
            entity_ids.push(note.id.clone());
        }
        candidates.push((note, matched, needs_entity_check));
    }
    let mut entities_by_note: HashMap<String, Vec<String>> = HashMap::new();
    if !entity_ids.is_empty() {
        let mut stmt = conn.prepare_cached(
            "SELECT e.note_id,e.entity FROM json_each(?2) ids
             JOIN memory_entities e ON e.card_id=?1 AND e.note_id=ids.value",
        )?;
        let rows = stmt.query_map(
            params![scope.card, serde_json::to_string(&entity_ids)?],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )?;
        for row in rows {
            let (note_id, entity) = row?;
            entities_by_note.entry(note_id).or_default().push(entity);
        }
    }
    let normalized_raw = if !entity_ids.is_empty() {
        normalize(&query.raw_text)
    } else {
        String::new()
    };
    let mut hits = Vec::with_capacity(candidates.len());
    for (note, mut matched, needs_entity_check) in candidates {
        if needs_entity_check
            && !pure_tag_allowed_cached(
                entities_by_note.get(&note.id).map(Vec::as_slice),
                &note,
                &query_terms,
                &normalized_raw,
            )
        {
            continue;
        }
        // Prefer a distinctive new topic without suppressing short followups or
        // changing the group director’s explicit quotation/peer anchors.
        if current.grade(&note.content, query.explicit).precise {
            matched.relevance *= 1.35;
        }
        hits.extend(rank_hit(note, matched, activity, query));
    }
    sort_hits(&mut hits);
    Ok(hits)
}

fn pure_tag_allowed_cached(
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
            if !super::terms::terms(entity)
                .iter()
                .all(|t| !query_terms.contains(t.as_str()))
                || normalized_raw.contains(entity.as_str())
            {
                return true;
            }
        }
    }
    if !note.tags.is_empty() {
        let mut matched_tags = 0usize;
        for tag in note.tags.split_ascii_whitespace() {
            let tag_terms = super::terms::terms(tag);
            let hits = tag_terms.iter().any(|t| query_terms.contains(t.as_str()));
            if !hits {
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

fn rank_hit(note: Memory, matched: Match, activity: &Activity, query: &RecallQuery) -> Option<Hit> {
    let state = note.state(activity);
    if matched.relevance == 0.0 || state.phase() == Phase::Dormant && !matched.precise {
        return None;
    }
    let strength = if state.phase() == Phase::Dormant {
        0.40
    } else {
        state.strength
    };
    let novelty = if query.explicit || note.pinned || state.cooled(query.before_ms) {
        1.0
    } else {
        0.82
    };
    let salience = 0.76 + f64::from(note.salience()) * 0.06;
    Some(Hit {
        note,
        score: matched.relevance * (0.45 + 0.55 * strength) * salience * novelty,
    })
}

fn sort_hits(hits: &mut [Hit]) {
    hits.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| b.note.updated_at.cmp(&a.note.updated_at))
    });
}

fn associated(
    conn: &Connection,
    scope: &Scope<'_>,
    seed: &Memory,
    activity: &Activity,
    seen: &BTreeSet<String>,
    query: &RecallQuery,
) -> DbResult<Option<Memory>> {
    static ALL_SQL: LazyLock<String> = LazyLock::new(|| {
        let visible = visible_note("?3");
        format!(
            "SELECT {ROW_FIELDS} FROM memories m WHERE m.card_id=?1
             AND m.note_id<>?2 AND m.archived=0 AND m.retired=0 AND (m.expires_on IS NULL OR m.expires_on>=?4)
             AND {visible}
             AND (m.topic=?5 OR m.note_id IN (
                 SELECT b.note_id FROM memory_entities a JOIN memory_entities b USING(card_id,entity)
                 WHERE a.card_id=?1 AND a.note_id=?2))
             ORDER BY m.importance+m.emotion DESC,m.updated_at_ms DESC LIMIT 8"
        )
    });
    static NON_SELF_SQL: LazyLock<String> = LazyLock::new(|| {
        let visible = visible_note("?3");
        format!(
            "SELECT {ROW_FIELDS} FROM memories m WHERE m.card_id=?1
             AND m.note_id<>?2 AND m.archived=0 AND m.retired=0 AND m.kind IN (0,1) AND (m.expires_on IS NULL OR m.expires_on>=?4)
             AND {visible}
             AND (m.topic=?5 OR m.note_id IN (
                 SELECT b.note_id FROM memory_entities a JOIN memory_entities b USING(card_id,entity)
                 WHERE a.card_id=?1 AND a.note_id=?2))
             ORDER BY m.importance+m.emotion DESC,m.updated_at_ms DESC LIMIT 8"
        )
    });
    let sql = if seed.kind == 2 {
        &*ALL_SQL
    } else {
        &*NON_SELF_SQL
    };
    let mut related = conn.prepare_cached(sql)?;
    for row in related.query_map(
        params![
            scope.card,
            seed.id,
            query.before_ms,
            scope.today,
            seed.topic
        ],
        Memory::read,
    )? {
        let note = row?;
        let text = note.wire_text();
        if !scope.represented.contains(&note.id)
            && note.state(activity).phase() == Phase::Active
            && (query.explicit || note.pinned || note.state.cooled(query.before_ms))
            && !seen.contains(&normalize(&clean(&text, 180)))
        {
            return Ok(Some(note));
        }
    }
    Ok(None)
}

// Retrieval is read-only. Only a distinctive match in a delivered bubble counts
// as access, never as a new user confirmation. Replays pre-dating the note cannot
// revive it. This runs in the same transaction as the incremental message index.
pub(super) fn delivered_access(
    db: &Connection,
    card: &str,
    today: &str,
    at: i64,
    text: &str,
) -> DbResult<()> {
    if today.is_empty() || at <= 0 || text.chars().nth(3).is_none() || meta(text) {
        return Ok(());
    }
    let query = Keywords::new([text.chars().take(640).collect()]);
    let expression = query.expression();
    if expression.is_empty() {
        return Ok(());
    }
    static ACCESS_SQL: LazyLock<String> = LazyLock::new(|| {
        let visible = visible_note("?3");
        format!(
            "SELECT {ROW_FIELDS} FROM memory_fts
             JOIN memories m ON m.row_id=memory_fts.rowid WHERE memory_fts MATCH ?1
             AND m.card_id=?2 AND m.updated_at_ms<?3 AND m.pinned=0 AND m.retired=0 AND m.archived=0
             AND (m.expires_on IS NULL OR m.expires_on>=?4) AND {visible}
             ORDER BY rank LIMIT 8"
        )
    });
    let mut stmt = db.prepare_cached(&ACCESS_SQL)?;
    let rows = stmt.query_map(params![expression, card, at, today], Memory::read)?;
    for row in rows {
        let note = row?;
        if !note.state.cooled(at) || !query.grade(&note.content, false).precise {
            continue;
        }
        let old = note.state(&Activity::read(db, card, today)?);
        let asleep = old.phase() == Phase::Dormant;
        let next = old.apply(if asleep {
            Event::Revive { at }
        } else {
            Event::Access { at }
        });
        db.execute(
            "UPDATE memories SET strength=?3,strength_on=?4,accessed_at=?5,pending=pending OR ?6
            WHERE card_id=?1 AND note_id=?2",
            params![card, note.id, next.strength, today, at, asleep],
        )?;
        if next.phase() != old.phase() {
            super::store::changed(db, card, at)?;
        }
        break;
    }
    Ok(())
}

fn earlier_words(
    conn: &Connection,
    scope: &Scope<'_>,
    end: u32,
    query: &RecallQuery,
    output: &mut Vec<String>,
    seen: &mut BTreeSet<String>,
    limit: usize,
) -> DbResult<()> {
    if end == 0 || limit == 0 {
        return Ok(());
    }
    let mut statement = conn.prepare_cached("SELECT position,substr(content,1,501),searchable FROM chat_messages m
        WHERE conversation_id=?1 AND position>=?2 AND position<?3 AND is_user=1 AND recalled=0 AND sent_at_ms<?6
        AND (expires_on IS NULL OR expires_on>=?4) AND (?5=0 OR sent_at_ms>?5)
        AND NOT EXISTS(SELECT 1 FROM hidden_memory_sources h WHERE h.conversation_id=m.conversation_id
            AND h.message_id=m.message_id) ORDER BY position")?;
    let mut excerpts = Vec::new();
    let mut best = None;
    for row in statement.query_map(
        params![
            scope.conversation,
            end.saturating_sub(240),
            end,
            scope.today,
            scope.cutoff,
            query.before_ms
        ],
        |r| {
            Ok((
                r.get::<_, u32>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        },
    )? {
        let (position, text, searchable) = row?;
        let text = crate::stickers::without_captions(&text);
        if text.trim().is_empty() || text.chars().nth(500).is_some() || meta(&text) || signal(&text) == Some(Signal::Moment) {
            continue;
        }
        let matched = query.keywords.grade_history(&searchable, true);
        if matched.relevance > 0.0 && best.is_none_or(|(score, _)| matched.relevance >= score) {
            best = Some((matched.relevance, position));
        }
        excerpts.push((position, text.into_owned()));
    }
    if let Some((_, position)) = best {
        for (_, text) in excerpts.into_iter().filter(|(near, _)| {
            *near >= position.saturating_sub(3) && *near <= position.saturating_add(6)
        }) {
            if add(output, seen, &text) && output.len() == limit {
                break;
            }
        }
    }
    Ok(())
}

fn search_history(
    conn: &Connection,
    scope: &Scope<'_>,
    query: &RecallQuery,
    output: &mut Vec<String>,
    seen: &mut BTreeSet<String>,
    limit: usize,
) -> DbResult<()> {
    if limit == 0 {
        return Ok(());
    }
    let mut select = conn.prepare_cached("SELECT m.searchable,substr(m.content,1,181) FROM chat_fts JOIN chat_messages m ON m.row_id=chat_fts.rowid
        JOIN conversations c USING(conversation_id) WHERE chat_fts MATCH ?1 AND c.card_id=?2 AND c.deleted=0
        AND m.recalled=0 AND m.is_user=1 AND m.position<c.ready_count AND
        (c.conversation_id<>?3 OR m.position<?4) AND (m.expires_on IS NULL OR m.expires_on>=?5)
        AND (?6=0 OR m.sent_at_ms>?6) AND m.sent_at_ms<?7 AND NOT EXISTS(SELECT 1 FROM hidden_memory_sources h
            WHERE h.conversation_id=m.conversation_id AND h.message_id=m.message_id)
        ORDER BY bm25(chat_fts),m.sent_at_ms DESC LIMIT 14")?;
    let mut ranked = Vec::new();
    for row in select.query_map(
        params![
            query.keywords.history_expression(),
            scope.card,
            scope.conversation,
            scope.start,
            scope.today,
            scope.cutoff,
            query.before_ms
        ],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )? {
        let (searchable, original) = row?;
        // A short message may name the object in one sentence and explain it
        // in the next. Never reconstruct a quote across filtered-out text.
        let whole = searchable.contains('\n') && original.chars().count() <= 180
            && searchable.split_whitespace().eq(original.split_whitespace());
        for line in searchable.lines() {
            let matched = query.keywords.grade_history(line, query.explicit);
            if matched.relevance > 0.0 && !meta(line) {
                ranked.push((matched.relevance, if whole { original.clone() } else { line.to_owned() }));
            }
        }
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let floor = ranked.first().map_or(0.0, |(score, _)| score * 0.62);
    for (_, text) in ranked.into_iter().take_while(|(score, _)| *score >= floor) {
        if add(output, seen, &text) && output.len() == limit {
            break;
        }
    }
    Ok(())
}

fn clean(text: &str, limit: usize) -> String {
    prompt_text(text).chars().take(limit).collect()
}

fn add(output: &mut Vec<String>, seen: &mut BTreeSet<String>, text: &str) -> bool {
    let text = clean(text, 180);
    if !text.is_empty() && seen.insert(normalize(&text)) {
        output.push(text);
        true
    } else {
        false
    }
}

fn add_dm_memory(
    conn: &Connection,
    group_names: &mut HashMap<String, String>,
    output: &mut Vec<String>,
    seen: &mut BTreeSet<String>,
    note: &Memory,
    activity: &Activity,
    today: &str,
) -> DbResult<bool> {
    if !add_memory(output, seen, note, activity, today) {
        return Ok(false);
    }
    if let Some(group) = note.source_scope.strip_prefix("group:") {
        let label = match group_names.get(group) {
            Some(cached) => cached.as_str(),
            None => {
                let name: Option<String> = conn
                    .prepare_cached("SELECT name FROM chat_groups WHERE group_id=?1")?
                    .query_row([group], |r| r.get(0))
                    .optional()?;
                let formatted = group_citation(name.as_deref().unwrap_or_default());
                group_names.entry(group.to_owned()).or_insert(formatted).as_str()
            }
        };
        output.last_mut().unwrap().insert_str(0, &format!("{label} "));
    }
    Ok(true)
}

fn add_memory(
    output: &mut Vec<String>,
    seen: &mut BTreeSet<String>,
    note: &Memory,
    activity: &Activity,
    today: &str,
) -> bool {
    if !add(output, seen, &note.wire_text()) {
        return false;
    }
    if !note.pinned {
        let age = super::lifecycle::spacing(&note.evidence_on, today);
        let hint = match (age, note.state(activity).phase()) {
            (365.., _) => "一年多以前提过，细节可能记不真切",
            (90.., _) => "几个月前提过，细节可能记不真切",
            (30.., _) => "前阵子提过",
            (_, Phase::Faded | Phase::Dormant) => "依稀记得",
            _ => return true,
        };
        output.last_mut().unwrap().push_str(&format!("（{hint}）"));
    }
    true
}

pub(super) fn group_citation(name: &str) -> String {
    let name = clean(name, 64);
    if name.is_empty() {
        "[群聊]".into()
    } else {
        format!("[群聊·{name}]")
    }
}

pub(super) fn source_citation(conn: &Connection, source: &str) -> DbResult<Option<String>> {
    let Some(group) = source.strip_prefix("group:") else {
        return Ok(None);
    };
    let name: Option<String> = conn
        .prepare_cached("SELECT name FROM chat_groups WHERE group_id=?1")?
        .query_row([group], |r| r.get(0))
        .optional()?;
    Ok(Some(group_citation(name.as_deref().unwrap_or_default())))
}
