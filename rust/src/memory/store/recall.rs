use std::{collections::BTreeSet, time::Duration};

use chrono::TimeDelta;
use rusqlite::{params, Connection, ErrorCode, OptionalExtension, TransactionBehavior};
use serde::Serialize;

use super::activation::{reinforce, ActivityClock};
use super::history::{history, usable_threads};
use super::{touch_vault, valid_day, DbResult, Store};
use crate::api::character_memory::MemoryActivation;
use crate::chat_time::{MessageGap, MessageTime};
use crate::memory::evidence::{normalize, recall_statements, ContextEvidence};
use crate::memory::{now_ms, IMPRESSION_LIMIT, MAX_RECALL, RECENT_QUERY_MESSAGES};
use crate::request_tasks;

const MIN_DYNAMIC_RECALL: usize = 2;

const RAW_HISTORY_WINDOW: u32 = 240;
const MAX_HISTORY_EXCERPTS: usize = 4;
const RELATIVE_CUTOFF: f64 = 0.62;
const RECALL_CONTEXT_GAP: TimeDelta = TimeDelta::hours(3);

pub(crate) fn asks_about_chat(text: &str) -> bool {
    recall_cue(text).is_some()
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
}

impl DialogueContext {
    pub(crate) fn is_empty(&self) -> bool {
        self.impression.is_empty()
            && self.recent_background.is_empty()
            && self.observations.is_empty()
            && self.earlier_user_words.is_empty()
    }
}

pub(crate) struct RecallQuery {
    evidence: ContextEvidence,
    explicit: bool,
}

impl RecallQuery {
    pub(crate) fn new<'a>(
        explicit: bool,
        newest_first: impl IntoIterator<Item = (&'a str, Option<MessageTime>)>,
    ) -> Self {
        let mut messages = Vec::with_capacity(RECENT_QUERY_MESSAGES);
        let mut newer = None;
        for (message, time) in newest_first.into_iter().take(RECENT_QUERY_MESSAGES) {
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
        }
    }
}

pub(crate) fn dialogue_context(
    card: &str,
    conversation: Option<&str>,
    start: u32,
    today: &str,
    query: RecallQuery,
    request: Option<u32>,
) -> DbResult<DialogueContext> {
    Store::current()?.context_for_query(card, conversation, start, today, &query, request)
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

    pub(in crate::memory) fn context_for_query(
        &self,
        card: &str,
        conversation: Option<&str>,
        start: u32,
        today: &str,
        query: &RecallQuery,
        request: Option<u32>,
    ) -> DbResult<DialogueContext> {
        let today = valid_day(today)?;
        let mut connection = self.connect()?;
        connection.busy_timeout(Duration::from_millis(60))?;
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
            .map(|thread| thread.text)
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
        if output.observations.len() >= MAX_RECALL || fts_query.is_empty() {
            return Ok(output);
        }
        let scope = ArchiveScope {
            card,
            conversation,
            start,
            today,
            cutoff,
            explicit: query.explicit,
        };
        if scope.explicit {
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
        let capacity = MAX_RECALL - output.earlier_user_words.len();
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
        snapshot.commit()?;
        if !warm.is_empty() && !request_tasks::cancelled(request) {
            remember_matches(&mut connection, card, today, &warm, request)?;
        }
        Ok(output)
    }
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
    let mut related = conn.prepare_cached("SELECT o.note_id,o.content,o.pinned,o.engaged_on,o.recall_days,o.last_recalled_on
        FROM observation_fts f JOIN observations o ON o.row_id=f.rowid
        WHERE observation_fts MATCH ?1 AND o.card_id=?2 AND o.state='active' AND o.manually_archived=0
          AND (o.expires_on IS NULL OR o.expires_on>=?3)
        ORDER BY bm25(observation_fts), o.importance DESC, o.updated_at_ms DESC LIMIT 40")?;
    let mut rows = related.query(params![fts_query, scope.card, scope.today])?;
    let mut activity = None;
    let mut candidates = Vec::new();
    while let Some(row) = rows.next()? {
        let content = row.get_ref(1)?.as_str()?;
        let matched = evidence.matches(content, scope.explicit);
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
