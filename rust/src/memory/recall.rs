use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use chrono::{FixedOffset, TimeDelta};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;

use crate::chat_time::{MessageGap, MessageTime};
use crate::request_tasks;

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
pub(super) use group::group_excerpt;
use group::recent_group_updates;
pub(crate) use group::{group_dialogue_context, GroupDialogueContext};

// Saved notes survive a history clear. A matching, explicitly recalled source
// withdraws a group note. Join on both scope and message ID.
pub(super) const UNWITHDRAWN_GROUP_NOTE: &str = "(m.source_scope='dm' OR NOT EXISTS(
    SELECT 1 FROM memory_evidence e JOIN group_messages s
        ON s.group_id=e.conversation_id AND s.message_id=e.message_id
    WHERE e.card_id=m.card_id AND e.note_id=m.note_id
        AND m.source_scope='group:'||e.conversation_id AND s.recalled=1))";

#[derive(Debug, Default, Serialize)]
pub(crate) struct DialogueContext {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub impression: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recent_background: Vec<String>,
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
    pub(crate) fn background_is_empty(&self) -> bool {
        self.impression.is_empty()
            && self.recent_background.is_empty()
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
        let mut conn = self.connect(deadline)?;
        let tx = conn.transaction()?;
        let role: Option<(i64, i64, bool)> = tx
            .prepare_cached("SELECT cleared_at_ms,epoch,deleted FROM role_memory WHERE card_id=?1")?
            .query_row([card], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        if role.is_some_and(|(_, _, deleted)| deleted) {
            return Ok(DialogueContext::default());
        }
        let recent_group = recent_group_updates(
            &tx,
            card,
            query.before_ms,
            role.map_or(0, |(cutoff, _, _)| cutoff),
        )?;
        let Some((cutoff, epoch, _)) = role else {
            return Ok(DialogueContext {
                recent_background: recent_group,
                ..DialogueContext::default()
            });
        };
        let activity = Activity::read(&tx, card, today)?;
        let mut output = DialogueContext {
            impression: clean(&impression(&tx, card, today, &activity)?, IMPRESSION_LIMIT),
            learned_expressions: if !query.explicit {
                self.select_expressions(&tx, super::ExpressionScope::Dm, card, &query.raw_text)?
            } else {
                Vec::new()
            },
            ..DialogueContext::default()
        };
        let conversation = conversation.unwrap_or("");
        let scope = Scope {
            card,
            conversation,
            today,
            start,
            cutoff,
        };
        let current = if conversation.is_empty() {
            None
        } else {
            history(&tx, conversation)?
        }
        .filter(|old| old.card == card && !old.deleted);
        if let Some(old) = &current {
            for thread in visible_threads(
                &tx,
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
                recent_states(&tx, card, Some(conversation), query.before_ms)?
                    .into_iter()
                    .map(|state| format!("用户近况：{}", clean(&state.text, 180))),
            );
        }
        output.recent_background.extend(recent_group);
        if let Some(intent) = query.history {
            output.dialogue_quotes = timeline_quotes(
                &tx,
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
        if !query.explicit {
            let mut pins = tx.prepare_cached(&format!("SELECT {ROW_FIELDS} FROM memories m
                WHERE card_id=?1 AND pinned=1 AND retired=0 AND archived=0 AND (expires_on IS NULL OR expires_on>=?2)
                AND {UNWITHDRAWN_GROUP_NOTE}
                ORDER BY importance DESC,updated_at_ms DESC LIMIT ?3"))?;
            let pin_count = if expression.is_empty() {
                slots
            } else {
                slots.saturating_sub(2)
            };
            for row in pins.query_map(params![card, today, pin_count], Memory::read)? {
                add_dm_memory(
                    &tx,
                    &mut output.observations,
                    &mut seen,
                    &row?,
                    &activity,
                    today,
                )?;
            }
        }
        if query.explicit && !expression.is_empty() && output.dialogue_quotes.is_none() {
            if let Some(old) = current {
                earlier_words(
                    &tx,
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
                    &tx,
                    &scope,
                    query,
                    &expression,
                    &mut output.earlier_user_words,
                    &mut seen,
                    slots.min(2),
                )?;
            }
        }
        let limit = slots - output.earlier_user_words.len();
        let prior = output.observations.len();
        let mut warm = Vec::new();
        if !expression.is_empty() && prior < limit {
            let ranked = direct(&tx, &scope, &expression, query, &activity)?;
            let score_floor = ranked.first().map_or(0.0, |rank| rank.score * 0.56);
            let seed = ranked.first().map(|hit| &hit.note);
            for hit in ranked.iter().take_while(|hit| hit.score >= score_floor) {
                if !add_dm_memory(
                    &tx,
                    &mut output.observations,
                    &mut seen,
                    &hit.note,
                    &activity,
                    today,
                )? {
                    continue;
                }
                if hit.precise && !hit.note.pinned && hit.state.cooled(query.before_ms) {
                    warm.push(hit.note.id.clone());
                }
                if output.observations.len() == limit {
                    break;
                }
            }
            if let Some(seed) = seed.filter(|_| output.observations.len() < limit) {
                if let Some(note) = associated(&tx, &scope, seed, &activity, &seen)? {
                    if self.allow_association(card, epoch, &seed.topic) {
                        add_dm_memory(
                            &tx,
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
            let mut recent = tx.prepare_cached(&format!("SELECT {ROW_FIELDS} FROM memories m
                WHERE card_id=?1 AND (origin=2 OR kind=2) AND retired=0 AND archived=0 AND (expires_on IS NULL OR expires_on>=?2)
                AND {UNWITHDRAWN_GROUP_NOTE}
                ORDER BY updated_at_ms DESC LIMIT ?3"))?;
            for row in recent.query_map(
                params![card, today, limit.saturating_sub(prior).min(2)],
                Memory::read,
            )? {
                add_dm_memory(
                    &tx,
                    &mut output.observations,
                    &mut seen,
                    &row?,
                    &activity,
                    today,
                )?;
            }
        }
        if !query.explicit && prior == output.observations.len() && !expression.is_empty() {
            search_history(
                &tx,
                &scope,
                query,
                &expression,
                &mut output.earlier_user_words,
                &mut seen,
                slots.saturating_sub(prior).min(2),
            )?;
        }
        tx.commit()?;
        if !warm.is_empty()
            && deadline.is_none_or(|end| Instant::now() < end)
            && !request_tasks::cancelled(request)
        {
            conn.progress_handler(0, None::<fn() -> bool>);
            let at = query.before_ms;
            if deadline.is_some() {
                // The caller's wall-clock budget also ends here. Hand the optional write to
                // a separate lease so a slow commit cannot time out the completed read.
                let (store, card, today) = (self.clone(), card.to_owned(), today.to_owned());
                tokio::task::spawn_blocking(move || {
                    let mut conn = store.connect(None)?;
                    reinforce(
                        &mut conn, &card, &today, &activity, epoch, at, &warm, request,
                    )
                });
            } else {
                let _ = reinforce(&mut conn, card, today, &activity, epoch, at, &warm, request);
            }
        }
        Ok(output)
    }
}

struct Hit {
    note: Memory,
    state: super::lifecycle::State,
    score: f64,
    precise: bool,
}

fn direct(
    conn: &Connection,
    scope: &Scope<'_>,
    expression: &str,
    query: &RecallQuery,
    activity: &Activity,
) -> DbResult<Vec<Hit>> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {ROW_FIELDS}
        FROM memory_fts JOIN memories m ON m.row_id=memory_fts.rowid
        WHERE memory_fts MATCH ?1 AND m.card_id=?2 AND m.retired=0 AND m.archived=0
        AND (m.expires_on IS NULL OR m.expires_on>=?3) AND {UNWITHDRAWN_GROUP_NOTE}
        ORDER BY bm25(memory_fts),m.updated_at_ms DESC LIMIT 36"
    ))?;
    let mut hits = Vec::new();
    for row in statement.query_map(params![expression, scope.card, scope.today], Memory::read)? {
        let note = row?;
        let matched = query.keywords.grade_indexed(
            &note.normalized,
            note.terms.split_ascii_whitespace(),
            query.explicit,
        );
        if matched.relevance > 0.0 && !pure_tag_allowed(conn, scope.card, &note, query)? {
            continue;
        }
        hits.extend(rank_hit(note, matched, activity, query));
    }
    sort_hits(&mut hits);
    Ok(hits)
}

fn pure_tag_allowed(
    conn: &Connection,
    card: &str,
    note: &Memory,
    query: &RecallQuery,
) -> DbResult<bool> {
    let core_text = format!(
        "{} {} {} {}",
        note.topic,
        note.subject,
        note.content,
        note.role_quote.as_deref().unwrap_or("")
    );
    if query.keywords.grade(&core_text, query.explicit).relevance > 0.0 {
        return Ok(true);
    }
    let query_terms: BTreeSet<&str> = query.keywords.query_terms().into_iter().collect();
    if query_terms.is_empty() {
        return Ok(false);
    }
    let mut stmt = conn.prepare_cached(
        "SELECT entity FROM memory_entities WHERE card_id=?1 AND note_id=?2",
    )?;
    for entity in stmt.query_map(params![card, note.id], |row| row.get::<_, String>(0))? {
        let entity = entity?;
        if !super::terms::terms(&entity)
            .iter()
            .all(|t| !query_terms.contains(t.as_str()))
            || normalize(&query.raw_text).contains(&entity)
        {
            return Ok(true);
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
                || (tag.chars().count() >= 4 && normalize(&query.raw_text).contains(&normalize(tag)));
            if high_distinction {
                return Ok(true);
            }
            matched_tags += 1;
            if matched_tags >= 2 {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    let matched_terms = note
        .terms
        .split_ascii_whitespace()
        .filter(|term| query_terms.contains(term))
        .collect::<BTreeSet<_>>();
    Ok(matched_terms.len() >= 2
        || matched_terms
            .iter()
            .any(|term| term.is_ascii() && term.len() >= 4))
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
        state,
        score: matched.relevance * (0.45 + 0.55 * strength) * salience * novelty,
        precise: matched.precise,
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
) -> DbResult<Option<Memory>> {
    let kind_filter = if seed.kind == 2 { "" } else { "AND m.kind IN (0,1)" };
    let mut related = conn.prepare_cached(&format!("SELECT {ROW_FIELDS} FROM memories m WHERE m.card_id=?1
        AND m.note_id<>?2 AND m.archived=0 AND m.retired=0 {kind_filter} AND (m.expires_on IS NULL OR m.expires_on>=?4)
        AND {UNWITHDRAWN_GROUP_NOTE}
        AND (m.topic=?3 OR m.note_id IN (
            SELECT b.note_id FROM memory_entities a JOIN memory_entities b USING(card_id,entity)
            WHERE a.card_id=?1 AND a.note_id=?2))
        ORDER BY m.importance+m.emotion DESC,m.updated_at_ms DESC LIMIT 8"))?;
    for row in related.query_map(
        params![scope.card, seed.id, seed.topic, scope.today],
        Memory::read,
    )? {
        let note = row?;
        let text = note.wire_text();
        if note.state(activity).phase() == Phase::Active
            && !seen.contains(&normalize(&clean(&text, 180)))
        {
            return Ok(Some(note));
        }
    }
    Ok(None)
}

#[allow(clippy::too_many_arguments, reason = "explicit recall snapshot and cancellation inputs")]
fn reinforce(
    conn: &mut Connection,
    card: &str,
    today: &str,
    activity: &Activity,
    epoch: i64,
    at: i64,
    ids: &[String],
    request: Option<u32>,
) -> DbResult<()> {
    // A recall's opportunistic reinforcement never waits for a busy writer.
    conn.busy_timeout(Duration::ZERO)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let actual: Option<i64> = tx
        .query_row(
            "SELECT epoch FROM role_memory WHERE card_id=?1 AND deleted=0",
            [card],
            |row| row.get(0),
        )
        .optional()?;
    if actual != Some(epoch) {
        return Ok(());
    }
    let mut changed = false;
    let mut revived = false;
    {
        let mut read = tx.prepare_cached(&format!(
            "SELECT {ROW_FIELDS} FROM memories m WHERE card_id=?1 AND note_id=?2
            AND retired=0 AND archived=0 AND pinned=0 AND (expires_on IS NULL OR expires_on>=?3)
            AND {UNWITHDRAWN_GROUP_NOTE}"
        ))?;
        let mut update = tx.prepare_cached(
            "UPDATE memories SET strength=?3,strength_on=?4,
            accessed_at=?5,pending=pending OR ?6 WHERE card_id=?1 AND note_id=?2",
        )?;
        for id in ids {
            let Some(note) = read
                .query_row(params![card, id, today], Memory::read)
                .optional()?
            else {
                continue;
            };
            let old = note.state(activity);
            let asleep = old.phase() == Phase::Dormant;
            let state = old.apply(if asleep {
                Event::Revive { at }
            } else {
                Event::Access { at }
            });
            if old != state {
                update.execute(params![
                    card,
                    id,
                    state.strength,
                    today,
                    state.accessed_at,
                    asleep
                ])?;
                revived |= old.phase() != state.phase();
                changed = true;
            }
        }
    }
    if changed {
        if revived {
            super::store::changed(&tx, card, at)?;
        }
        if let Some(result) = request_tasks::commit_if_active(request, || tx.commit()) {
            result?;
        }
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
        WHERE conversation_id=?1 AND position>=?2 AND position<?3 AND is_user=1 AND recalled=0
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
            scope.cutoff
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
        if text.chars().nth(500).is_some() || meta(&text) || signal(&text) == Some(Signal::Moment) {
            continue;
        }
        let matched = query.keywords.grade(&searchable, true);
        if matched.relevance > 0.0 && best.is_none_or(|(score, _)| matched.relevance >= score) {
            best = Some((matched.relevance, position));
        }
        excerpts.push((position, text));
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
    expression: &str,
    output: &mut Vec<String>,
    seen: &mut BTreeSet<String>,
    limit: usize,
) -> DbResult<()> {
    if limit == 0 {
        return Ok(());
    }
    let mut select = conn.prepare_cached("SELECT m.searchable FROM chat_fts JOIN chat_messages m ON m.row_id=chat_fts.rowid
        JOIN conversations c USING(conversation_id) WHERE chat_fts MATCH ?1 AND c.card_id=?2 AND c.deleted=0
        AND m.recalled=0 AND m.is_user=1 AND m.position<c.ready_count AND
        (c.conversation_id<>?3 OR m.position<?4) AND (m.expires_on IS NULL OR m.expires_on>=?5)
        AND (?6=0 OR m.sent_at_ms>?6) AND NOT EXISTS(SELECT 1 FROM hidden_memory_sources h
            WHERE h.conversation_id=m.conversation_id AND h.message_id=m.message_id)
        ORDER BY bm25(chat_fts),m.sent_at_ms DESC LIMIT 14")?;
    let mut ranked = Vec::new();
    for row in select.query_map(
        params![
            expression,
            scope.card,
            scope.conversation,
            scope.start,
            scope.today,
            scope.cutoff
        ],
        |row| row.get::<_, String>(0),
    )? {
        for line in row?.lines() {
            let matched = query.keywords.grade(line, query.explicit);
            if matched.relevance > 0.0 && !meta(line) {
                ranked.push((matched.relevance, line.to_owned()));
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
    output: &mut Vec<String>,
    seen: &mut BTreeSet<String>,
    note: &Memory,
    activity: &Activity,
    today: &str,
) -> DbResult<bool> {
    if !add_memory(output, seen, note, activity, today) {
        return Ok(false);
    }
    if let Some(label) = source_citation(conn, &note.source_scope)? {
        output
            .last_mut()
            .unwrap()
            .insert_str(0, &format!("{label} "));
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
