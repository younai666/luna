use std::{collections::BTreeSet, time::{Duration, Instant}};

use chrono::{FixedOffset, TimeDelta};
use rusqlite::{named_params, params, Connection, ErrorCode, OptionalExtension, TransactionBehavior};
use serde::Serialize;

use super::activation::{reinforce, ActivityClock};
use super::history::{history, usable_threads};
use super::{touch_vault, valid_day, DbResult, Store};
use crate::api::character_memory::MemoryActivation;
use crate::chat_time::{MessageGap, MessageTime};
use crate::memory::evidence::{
    asks_about_recent_memory, normalize, recall_statements, ContextEvidence, HistoryDate,
    HistoryIntent, HistoryPosition,
};
use crate::memory::{now_ms, IMPRESSION_LIMIT, MAX_RECALL, RECENT_QUERY_MESSAGES};
use crate::request_tasks;

const MIN_DYNAMIC_RECALL: usize = 2;

const RAW_HISTORY_WINDOW: u32 = 240;
const MAX_HISTORY_EXCERPTS: usize = 4;
const RELATIVE_CUTOFF: f64 = 0.62;
const RECALL_CONTEXT_GAP: TimeDelta = TimeDelta::hours(3);

pub(crate) fn asks_about_chat(text: &str) -> bool {
    recall_cue(text).is_some() || HistoryIntent::parse(text).is_some() || asks_about_recent_memory(text)
}

fn recall_cue(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    [
        "你还记得",
        "你记得我",
        "你记得上次",
        "还记得",
        "记不记得",
        "我之前说过",
        "我以前说过",
        "我上次说过",
        "我刚才说过",
        "我说过",
        "跟你说过",
        "跟你提过",
        "跟你提到过",
        "跟你聊过",
        "我上次提到",
        "我们之前聊",
        "我们上次聊",
        "回想一下",
        "do you remember",
        "what did i tell you",
        "did i tell you",
        "i told you earlier",
    ]
    .into_iter()
    .find(|cue| lower.contains(cue))
}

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
}

impl DialogueContext {
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.background_is_empty() && self.dialogue_quotes.is_none()
    }

    pub(crate) fn background_is_empty(&self) -> bool {
        self.impression.is_empty()
            && self.recent_background.is_empty()
            && self.observations.is_empty()
            && self.earlier_user_words.is_empty()
    }
}

pub(crate) struct RecallQuery {
    evidence: ContextEvidence,
    explicit: bool,
    history: Option<HistoryIntent>,
    recent_memory: bool,
    local_offset: Option<FixedOffset>,
    before_ms: i64,
}

impl RecallQuery {
    pub(crate) fn new<'a>(
        explicit: bool,
        newest_first: impl IntoIterator<Item = (&'a str, Option<MessageTime>)>,
    ) -> Self {
        let mut messages = Vec::with_capacity(RECENT_QUERY_MESSAGES);
        let mut newer = None;
        let mut newest_first = newest_first.into_iter().peekable();
        let (latest, time) = newest_first
            .peek()
            .copied()
            .unwrap_or_default();
        for (message, time) in newest_first.take(RECENT_QUERY_MESSAGES) {
            if MessageGap::between(time, newer).is_some_and(|gap| gap.is_break(RECALL_CONTEXT_GAP))
            {
                break;
            }
            newer = time;
            let text: String = message.chars().take(950).collect();
            messages.push(match recall_cue(&text) {
                Some(cue) => text
                    .to_ascii_lowercase()
                    .replace(cue, " ")
                    .replace(['吗', '呢'], " "),
                None => text,
            });
        }
        Self {
            evidence: ContextEvidence::new(messages),
            explicit,
            history: HistoryIntent::parse(latest),
            recent_memory: asks_about_recent_memory(latest),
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
        self.history = HistoryIntent::parse(text);
        self.recent_memory = asks_about_recent_memory(text);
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
    Store::current_with_deadline(Some(deadline))?
        .context_with_deadline(card, conversation, start, today, &query, request, Some(deadline))
}

impl Store {
    #[cfg(test)]
    pub(in crate::memory) fn context(
        &self,
        card: &str,
        conversation: Option<&str>,
        start: u32,
        today: &str,
        query: &str,
    ) -> DbResult<DialogueContext> {
        self.context_for_query(
            card,
            conversation,
            start,
            today,
            &RecallQuery::new(asks_about_chat(query), [(query, None)]),
            None,
        )
    }

    #[cfg(test)]
    pub(in crate::memory) fn context_for_query(
        &self,
        card: &str,
        conversation: Option<&str>,
        start: u32,
        today: &str,
        query: &RecallQuery,
        request: Option<u32>,
    ) -> DbResult<DialogueContext> {
        self.context_with_deadline(card, conversation, start, today, query, request, None)
    }

    fn context_with_deadline(
        &self,
        card: &str,
        conversation: Option<&str>,
        start: u32,
        today: &str,
        query: &RecallQuery,
        request: Option<u32>,
        deadline: Option<Instant>,
    ) -> DbResult<DialogueContext> {
        let today = valid_day(today)?;
        let mut connection = self.connect_with_deadline(deadline)?;
        let snapshot = connection.transaction()?;
        let role: Option<(String, i64)> = snapshot
            .query_row(
                "SELECT impression,cleared_at_ms FROM role_memory WHERE card_id=?1 AND deleted=0",
                [card],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((impression, cutoff)) = role else {
            return Ok(DialogueContext::default());
        };
        let conversation = conversation.unwrap_or_default();
        let current =
            history(&snapshot, conversation)?.filter(|old| old.card_id == card && !old.deleted);
        let recent_background = if let Some(old) = &current {
            usable_threads(
                &snapshot,
                conversation,
                card,
                &old.rolling,
                today,
                start.min(old.retained),
            )?
            .into_iter()
            .map(|thread| {
                if thread.narrative {
                    format!("会话进展（含角色叙述）：{}", thread.text)
                } else {
                    thread.text
                }
            })
            .collect()
        } else {
            Vec::new()
        };
        let mut seen = BTreeSet::new();
        let impression = bound_impression(clean_text(&impression));
        let mut output = DialogueContext {
            impression,
            recent_background,
            ..DialogueContext::default()
        };
        let evidence = &query.evidence;
        let fts_query = evidence.fts_query();
        let scope = ArchiveScope {
            card,
            conversation,
            start,
            today,
            cutoff,
            explicit: query.explicit,
        };
        if let Some(intent) = query.history {
            output.dialogue_quotes = timeline_quotes(&snapshot, &scope, intent, query)?;
        }
        let quote_count = output.dialogue_quotes.as_ref().map_or(0, |result| result.lines.len());
        let recall_capacity = MAX_RECALL - quote_count;
        if !query.explicit {
            let mut pinned = snapshot.prepare_cached("SELECT content FROM observations WHERE card_id=?1 AND state='active' AND pinned=1
                AND (expires_on IS NULL OR expires_on>=?2) ORDER BY importance DESC,updated_at_ms DESC LIMIT ?3")?;
            let limit = if fts_query.is_empty() {
                MAX_RECALL
            } else {
                MAX_RECALL - MIN_DYNAMIC_RECALL
            };
            for row in
                pinned.query_map(params![card, today, limit], |row| row.get::<_, String>(0))?
            {
                add_unique(&mut output.observations, &mut seen, &row?, 180);
            }
        }
        if fts_query.is_empty() {
            if query.recent_memory {
                recent_explicit_notes(&snapshot, &scope, &mut output, &mut seen, recall_capacity)?;
            }
            return Ok(output);
        }
        if output.observations.len() >= recall_capacity {
            return Ok(output);
        }
        if scope.explicit && output.dialogue_quotes.is_none() {
            if let Some(old) = current {
                nearby_user_words(
                    &snapshot,
                    &scope,
                    old.ready.min(start),
                    evidence,
                    &mut output,
                    &mut seen,
                )?;
            }
            if output.earlier_user_words.is_empty() {
                archived(
                    &snapshot,
                    &mut output,
                    &mut seen,
                    evidence,
                    &fts_query,
                    &scope,
                )?;
            }
        }
        let capacity = recall_capacity - output.earlier_user_words.len();
        let before_fts = output.observations.len();
        let mut warm = Vec::new();
        if capacity > before_fts {
            let candidates = related_observations(&snapshot, &seen, evidence, &fts_query, &scope)?;
            for candidate in within_score_gap(candidates) {
                if seen.insert(candidate.normalized) {
                    output.observations.push(candidate.content);
                    warm.extend(candidate.warm_id);
                    if output.observations.len() == capacity {
                        break;
                    }
                }
            }
        }
        if !scope.explicit && output.observations.len() == before_fts {
            archived(
                &snapshot,
                &mut output,
                &mut seen,
                evidence,
                &fts_query,
                &scope,
            )?;
        }
        if query.recent_memory && output.observations.len() == before_fts {
            recent_explicit_notes(&snapshot, &scope, &mut output, &mut seen, capacity)?;
        }
        snapshot.commit()?;
        if !warm.is_empty()
            && deadline.is_none_or(|deadline| Instant::now() < deadline)
            && !request_tasks::cancelled(request)
        {
            remember_matches(&mut connection, card, today, &warm, request)?;
        }
        Ok(output)
    }
}

fn recent_explicit_notes(
    conn: &Connection,
    scope: &ArchiveScope<'_>,
    output: &mut DialogueContext,
    seen: &mut BTreeSet<String>,
    capacity: usize,
) -> DbResult<()> {
    let limit = capacity.saturating_sub(output.observations.len()).min(2);
    if limit == 0 {
        return Ok(());
    }
    let mut query = conn.prepare_cached(
        "SELECT content FROM observations WHERE card_id=?1 AND explicit=1 AND state='active' AND manually_archived=0
         AND (expires_on IS NULL OR expires_on>=?2) ORDER BY updated_at_ms DESC LIMIT ?3",
    )?;
    for row in query.query_map(params![scope.card, scope.today, limit], |row| row.get::<_, String>(0))? {
        add_unique(&mut output.observations, seen, &row?, 180);
    }
    Ok(())
}

fn remember_matches(
    conn: &mut Connection,
    card: &str,
    today: &str,
    warm: &[String],
    request: Option<u32>,
) -> DbResult<()> {
    // A busy writer must not delay returning the read snapshot to chat.
    conn.busy_timeout(Duration::ZERO)?;
    let transaction = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
        Ok(transaction) => transaction,
        Err(error)
            if matches!(
                error.sqlite_error_code(),
                Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
            ) =>
        {
            return Ok(())
        }
        Err(error) => return Err(error.into()),
    };
    if reinforce(&transaction, card, today, warm)? != 0 && !request_tasks::cancelled(request) {
        touch_vault(&transaction, card, now_ms())?;
        transaction.commit()?;
    }
    Ok(())
}

struct RankedRecall {
    content: String,
    normalized: String,
    score: f64,
    warm_id: Option<String>,
}

impl RankedRecall {
    fn new(
        text: &str,
        score: f64,
        warm_id: Option<String>,
        seen: &BTreeSet<String>,
    ) -> Option<Self> {
        let content = clean(text, 180);
        let normalized = normalize(&content);
        (!content.is_empty() && !seen.contains(&normalized)).then_some(Self {
            content,
            normalized,
            score,
            warm_id,
        })
    }
}

fn within_score_gap(mut candidates: Vec<RankedRecall>) -> impl Iterator<Item = RankedRecall> {
    candidates.sort_by(|left, right| right.score.total_cmp(&left.score));
    let cutoff = candidates
        .first()
        .map_or(0.0, |best| best.score * RELATIVE_CUTOFF);
    candidates
        .into_iter()
        .take_while(move |candidate| candidate.score >= cutoff)
}

fn related_observations(
    conn: &Connection,
    seen: &BTreeSet<String>,
    evidence: &ContextEvidence,
    fts_query: &str,
    scope: &ArchiveScope<'_>,
) -> DbResult<Vec<RankedRecall>> {
    let mut related = conn.prepare_cached("SELECT o.note_id,o.content,o.pinned,o.engaged_on,o.recall_days,o.last_recalled_on,
        o.terms,o.normalized
        FROM observation_fts f JOIN observations o ON o.row_id=f.rowid
        WHERE observation_fts MATCH ?1 AND o.card_id=?2 AND o.state='active' AND o.manually_archived=0
          AND (o.expires_on IS NULL OR o.expires_on>=?3)
        ORDER BY bm25(observation_fts), o.importance DESC, o.updated_at_ms DESC LIMIT 40")?;
    let mut rows = related.query(params![fts_query, scope.card, scope.today])?;
    let mut activity = None;
    let mut candidates = Vec::new();
    while let Some(row) = rows.next()? {
        let content = row.get_ref(1)?.as_str()?;
        let matched = evidence.matches_indexed_terms(
            row.get_ref(7)?.as_str()?,
            row.get_ref(6)?.as_str()?,
            scope.explicit,
        );
        if matched.score == 0.0 {
            continue;
        }
        let pinned: bool = row.get(2)?;
        let strength = if pinned {
            1.0
        } else {
            if activity.is_none() {
                activity = Some(ActivityClock::read(conn, scope.card, scope.today)?);
            }
            activity
                .as_ref()
                .unwrap()
                .strength(false, row.get_ref(3)?.as_str()?, row.get(4)?)
        };
        if !matched.exact
            && MemoryActivation::from_strength(strength, false) == MemoryActivation::Archived
        {
            continue;
        }
        let warm = if !pinned && matched.exact && row.get_ref(5)?.as_str()? < scope.today {
            Some(row.get(0)?)
        } else {
            None
        };
        candidates.extend(RankedRecall::new(
            content,
            matched.score * (0.55 + 0.45 * strength),
            warm,
            seen,
        ));
    }
    Ok(candidates)
}

struct ArchiveScope<'a> {
    card: &'a str,
    conversation: &'a str,
    start: u32,
    today: &'a str,
    cutoff: i64,
    explicit: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct DialogueQuotes {
    scope: &'static str,
    lines: Vec<DialogueLine>,
}

#[derive(Debug, Serialize)]
struct DialogueLine {
    position: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    at: String,
    speaker: &'static str,
    text: String,
}

type QuoteRow = (u32, bool, String, i64, String, Option<u32>);

const PRIOR_LINE_FILTER: &str = "m.recalled=0 AND (:cutoff=0 OR m.sent_at_ms>:cutoff)
    AND m.sent_at_ms<:before AND m.content<>'' AND (:day IS NULL OR m.local_date=:day)
    AND (:from IS NULL OR coalesce(m.local_minute, CASE WHEN :offset IS NOT NULL
        AND strftime('%Y-%m-%d',m.sent_at_ms/1000+:offset,'unixepoch')=m.local_date
        THEN ((m.sent_at_ms/1000+:offset) % 86400)/60 END) BETWEEN :from AND :through-1)";

fn timeline_quotes(
    conn: &Connection,
    scope: &ArchiveScope<'_>,
    intent: HistoryIntent,
    query: &RecallQuery,
) -> DbResult<Option<DialogueQuotes>> {
    let day = intent.local_day(scope.today).map(|day| day.to_string());
    let seconds = query.local_offset.map(|offset| offset.local_minus_utc());
    let (from, through) = intent.period.unzip();
    let current_only = intent.date == HistoryDate::CurrentConversation;
    for (label, day, from, through) in [
        ("requested", day.as_deref(), from, through),
        ("same_day", if current_only { Some(scope.today) } else { day.as_deref() }, None, None),
        ("recent_conversation", None, None, None),
    ] {
        if (label == "same_day" && (day.is_none() || intent.period.is_none()))
            || (label == "recent_conversation" && intent.date == HistoryDate::PreviousConversation && intent.period.is_none())
        {
            continue;
        }
        let current_only = current_only && label != "recent_conversation";
        let day = if current_only && from.is_some() { Some(scope.today) } else { day };
        // Pick one conversation by its most recent visible, in-scope bubble.
        let mut previous = conn.prepare_cached(&format!("SELECT c.conversation_id FROM conversations c
             JOIN chat_messages m ON m.row_id=(SELECT row_id FROM chat_messages m
                WHERE m.conversation_id=c.conversation_id AND {PRIOR_LINE_FILTER}
                ORDER BY m.sent_at_ms DESC LIMIT 1)
             WHERE c.card_id=:card AND c.deleted=0 AND (c.conversation_id=:current)=:current_only
             ORDER BY m.sent_at_ms DESC,c.changed_at_ms DESC,c.conversation_id LIMIT 1"))?;
        let conversation: Option<String> = previous.query_row(
            named_params! { ":card": scope.card, ":current": scope.conversation,
                ":current_only": current_only, ":cutoff": scope.cutoff, ":before": query.before_ms,
                ":day": day, ":from": from, ":through": through, ":offset": seconds },
            |row| row.get(0),
        ).optional()?;
        let Some(conversation) = conversation else { continue };
        let mut rows = Vec::new();
        let (earliest, latest) = match intent.position {
            HistoryPosition::First => (1, 0),
            HistoryPosition::Last => (0, 1),
            HistoryPosition::Both => (1, 1),
            HistoryPosition::Recent => (0, 3),
        };
        for (position, limit, order) in [("first", earliest, "ASC"), ("last", latest, "DESC")] {
            if limit == 0 {
                continue;
            }
            let mut statement = conn.prepare_cached(&format!(
                "SELECT position,is_user,substr(content,1,501),sent_at_ms,local_date,local_minute
                 FROM chat_messages m WHERE m.conversation_id=:conversation AND {PRIOR_LINE_FILTER}
                 ORDER BY position {order} LIMIT :limit"
            ))?;
            let messages = statement.query_map(
                named_params! { ":conversation": conversation, ":cutoff": scope.cutoff,
                    ":before": query.before_ms, ":day": day, ":from": from,
                    ":through": through, ":offset": seconds, ":limit": limit },
                |row| -> rusqlite::Result<QuoteRow> {
                    Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?))
                },
            )?;
            for row in messages {
                let (index, is_user, text, at_ms, local_day, minute) = row?;
                let mut text = if is_user {
                    text.trim().to_owned()
                } else {
                    crate::api::chat_completion::sanitize_assistant_history_content(&text)
                };
                if let Some((end, _)) = text.char_indices().nth(500) {
                    text.truncate(end);
                    text.push('…');
                }
                if text.is_empty() {
                    continue;
                }
                if let Some((_, previous)) = rows.iter_mut().find(|(i, _)| *i == index) {
                    let previous: &mut DialogueLine = previous;
                    previous.position = "first_and_last";
                    continue;
                }
                let at = quote_time(&local_day, minute, at_ms, query.local_offset);
                rows.push((index, DialogueLine {
                    position: if limit > 1 { "recent" } else { position },
                    at,
                    speaker: if is_user { "user" } else { "assistant" },
                    text,
                }));
            }
        }
        if !rows.is_empty() {
            rows.sort_by_key(|(position, _)| *position);
            if intent.position == HistoryPosition::Recent {
                if let Some((_, last)) = rows.last_mut() {
                    last.position = "last";
                }
            }
            return Ok(Some(DialogueQuotes {
                scope: label,
                lines: rows.into_iter().map(|(_, quote)| quote).collect(),
            }));
        }
    }
    Ok(None)
}

fn quote_time(day: &str, minute: Option<u32>, at: i64, offset: Option<FixedOffset>) -> String {
    use chrono::Timelike;
    let estimated = offset.and_then(|offset| {
        chrono::DateTime::from_timestamp_millis(at).map(|time| time.with_timezone(&offset))
    });
    if let Some(minute) = minute {
        format!("{day} {:02}:{:02}", minute / 60, minute % 60)
    } else if let Some(local) = estimated.filter(|time| at > 0 && (day.is_empty() || time.date_naive().to_string() == day)) {
        format!("{} {:02}:{:02}", local.date_naive(), local.hour(), local.minute())
    } else {
        day.to_owned()
    }
}

fn nearby_user_words(
    conn: &Connection,
    scope: &ArchiveScope<'_>,
    end: u32,
    evidence: &ContextEvidence,
    output: &mut DialogueContext,
    seen: &mut BTreeSet<String>,
) -> DbResult<()> {
    if end == 0 {
        return Ok(());
    }
    let mut statement = conn.prepare_cached("SELECT m.position,substr(m.content,1,501),m.local_date FROM chat_messages m
        WHERE m.conversation_id=?1 AND m.position>=?2 AND m.position<?3 AND m.is_user=1 AND m.recalled=0
          AND (m.expires_on IS NULL OR m.expires_on>=?4) AND (?5=0 OR m.sent_at_ms>?5)
          AND NOT EXISTS (SELECT 1 FROM observations o WHERE o.card_id=?6 AND o.source_conversation=?1
                          AND o.source_message=m.message_id AND (o.state='superseded' OR o.manually_archived=1))
          AND NOT EXISTS (SELECT 1 FROM repeated_evidence e JOIN observations o USING(card_id,note_id)
                          WHERE e.card_id=?6 AND e.conversation_id=?1 AND e.message_id=m.message_id AND (o.state='superseded' OR o.manually_archived=1))
        ORDER BY m.position")?;
    let rows = statement.query_map(
        params![
            scope.conversation,
            end.saturating_sub(RAW_HISTORY_WINDOW),
            end,
            scope.today,
            scope.cutoff,
            scope.card,
        ],
        |row| {
            Ok((
                row.get::<_, u32>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        },
    )?;
    let mut excerpts = Vec::new();
    let mut anchor = None;
    for row in rows {
        let (position, text, local_date) = row?;
        if text.chars().nth(500).is_some() {
            continue;
        }
        let excerpt = recall_statements(&text, &local_date, scope.today);
        if excerpt.is_empty() {
            continue;
        }
        let score = evidence.matches(&excerpt, true).score;
        if score > 0.0 && anchor.is_none_or(|(best, _)| score >= best) {
            anchor = Some((score, excerpts.len()));
        }
        excerpts.push((position, excerpt));
    }
    let Some((_, index)) = anchor else {
        return Ok(());
    };
    let position = excerpts[index].0;
    // Follow the original order so corrections and references retain their meaning.
    for (near, text) in &excerpts[index.saturating_sub(1)..] {
        if *near < position.saturating_sub(3) {
            continue;
        }
        if *near > position.saturating_add(6)
            || output.earlier_user_words.len() == MAX_HISTORY_EXCERPTS
        {
            break;
        }
        add_unique(&mut output.earlier_user_words, seen, text, 180);
    }
    Ok(())
}

fn archived(
    conn: &Connection,
    output: &mut DialogueContext,
    seen: &mut BTreeSet<String>,
    evidence: &ContextEvidence,
    fts_query: &str,
    scope: &ArchiveScope<'_>,
) -> DbResult<()> {
    let mut statement = conn.prepare_cached("SELECT m.searchable FROM chat_fts f JOIN chat_messages m ON m.row_id=f.rowid
        JOIN conversations c ON c.conversation_id=m.conversation_id
        WHERE chat_fts MATCH ?1 AND c.card_id=?2 AND c.deleted=0 AND m.position<c.ready_count
          AND (c.conversation_id<>?3 OR m.position<?4) AND (m.expires_on IS NULL OR m.expires_on>=?5)
          AND (?6=0 OR m.sent_at_ms>?6)
          AND NOT EXISTS (SELECT 1 FROM observations o WHERE o.card_id=?2 AND o.source_conversation=m.conversation_id AND o.source_message=m.message_id)
          AND NOT EXISTS (SELECT 1 FROM repeated_evidence e WHERE e.card_id=?2 AND e.conversation_id=m.conversation_id AND e.message_id=m.message_id)
        ORDER BY bm25(chat_fts),m.sent_at_ms DESC LIMIT 14")?;
    let mut candidates = Vec::new();
    for row in statement.query_map(
        params![
            fts_query,
            scope.card,
            scope.conversation,
            scope.start,
            scope.today,
            scope.cutoff
        ],
        |row| row.get::<_, String>(0),
    )? {
        let excerpt = row?;
        for sentence in excerpt.lines() {
            let score = evidence.matches(sentence, scope.explicit).score;
            if score > 0.0 {
                candidates.extend(RankedRecall::new(sentence, score, None, seen));
            }
        }
    }
    for candidate in within_score_gap(candidates) {
        if seen.insert(candidate.normalized) {
            output.earlier_user_words.push(candidate.content);
            if output.earlier_user_words.len() == 2
                || output.observations.len() + output.earlier_user_words.len() == MAX_RECALL
            {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn add_unique(list: &mut Vec<String>, seen: &mut BTreeSet<String>, text: &str, length: usize) {
    let text = clean(text, length);
    if !text.is_empty() && seen.insert(normalize(&text)) {
        list.push(text);
    }
}

fn clean(text: &str, length: usize) -> String {
    let mut clean = clean_text(text);
    if let Some((end, _)) = clean.char_indices().nth(length) {
        clean.truncate(end);
    }
    clean
}

fn clean_text(text: &str) -> String {
    // Closing brackets cannot be embedded in the transport tag, even in a manually edited note.
    crate::api::chat_completion::sanitize_assistant_history_content(text)
        .replace(['[', ']'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn bound_impression(mut text: String) -> String {
    let Some((limit, _)) = text.char_indices().nth(IMPRESSION_LIMIT) else {
        return text;
    };
    let mut boundary = None;
    // Prefer a nearby complete sentence, preserving long passages without a usable boundary.
    for (offset, character) in text[..limit].char_indices().skip(IMPRESSION_LIMIT * 3 / 4) {
        if !matches!(character, '。' | '！' | '？' | '.' | '!' | '?') {
            continue;
        }
        let tail = &text[offset + character.len_utf8()..];
        let after = tail.trim_start_matches(['”', '’', '」', '』', '》', '"', '\'', ')', '）']);
        let end = text.len() - after.len();
        if end <= limit
            && (character != '.' || after.starts_with(char::is_whitespace) || after.is_empty())
        {
            boundary = Some(end);
        }
    }
    text.truncate(boundary.unwrap_or(limit));
    text.truncate(text.trim_end().len());
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impression_bound_prefers_nearby_complete_sentences_and_preserves_utf8() {
        let complete = format!("{}。』", "月".repeat(500));
        let overflow = format!("{complete}{}", "🪐".repeat(80));
        assert_eq!(bound_impression(overflow), complete);
        let long_sentence = format!("短句。{}", "🪐".repeat(IMPRESSION_LIMIT));
        assert_eq!(
            bound_impression(long_sentence).chars().count(),
            IMPRESSION_LIMIT
        );
        let exact = "🪐".repeat(IMPRESSION_LIMIT);
        assert_eq!(bound_impression(exact.clone()), exact);
    }
}
