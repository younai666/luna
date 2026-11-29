use std::collections::BTreeSet;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use super::history::{history, usable_threads};
use super::{valid_day, DbResult, Store};
use crate::memory::evidence::{normalize, search_terms};
use crate::memory::MAX_RECALL;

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

pub(crate) fn dialogue_context(
    card: &str,
    conversation: Option<&str>,
    start: u32,
    today: &str,
    query: &str,
) -> DbResult<DialogueContext> {
    Store::current()?.context(card, conversation, start, today, query)
}

impl Store {
    pub(in crate::memory) fn context(
        &self,
        card: &str,
        conversation: Option<&str>,
        start: u32,
        today: &str,
        query: &str,
    ) -> DbResult<DialogueContext> {
        let today = valid_day(today)?;
        let mut connection = self.connect()?;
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
        let recent_background = if let Some(old) =
            history(&snapshot, conversation)?.filter(|old| old.card_id == card && !old.deleted)
        {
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
        let impression = clean(&impression, 360);
        let mut output = DialogueContext {
            impression,
            recent_background,
            ..DialogueContext::default()
        };
        let mut pinned = snapshot.prepare("SELECT content FROM observations WHERE card_id=?1 AND state='active' AND pinned=1
            AND (expires_on IS NULL OR expires_on>=?2) ORDER BY importance DESC,updated_at_ms DESC LIMIT ?3")?;
        for row in pinned.query_map(params![card, today, MAX_RECALL], |row| {
            row.get::<_, String>(0)
        })? {
            add_unique(&mut output.observations, &mut seen, &row?, 180);
        }
        let terms = search_terms(&query.chars().take(950).collect::<String>());
        if output.observations.len() >= MAX_RECALL || terms.is_empty() {
            return Ok(output);
        }
        let fts_query = terms
            .iter()
            .take(18)
            .map(|term| format!("\"{term}\""))
            .collect::<Vec<_>>()
            .join(" OR ");
        let mut related = snapshot.prepare("SELECT o.content FROM observation_fts f JOIN observations o ON o.row_id=f.rowid
            WHERE observation_fts MATCH ?1 AND o.card_id=?2 AND o.state='active' AND (o.expires_on IS NULL OR o.expires_on>=?3)
            ORDER BY bm25(observation_fts), o.importance DESC, o.updated_at_ms DESC LIMIT 16")?;
        let mut matched_observations = false;
        for row in related.query_map(params![fts_query, card, today], |row| {
            row.get::<_, String>(0)
        })? {
            let content = row?;
            if !relevant(&terms, &content) {
                continue;
            }
            matched_observations = true;
            add_unique(&mut output.observations, &mut seen, &content, 180);
            if output.observations.len() == MAX_RECALL {
                return Ok(output);
            }
        }
        if !matched_observations {
            archived(
                &snapshot,
                &mut output,
                &mut seen,
                &terms,
                &fts_query,
                ArchiveScope {
                    card,
                    conversation,
                    start,
                    today,
                    cutoff,
                },
            )?;
        }
        Ok(output)
    }
}

struct ArchiveScope<'a> {
    card: &'a str,
    conversation: &'a str,
    start: u32,
    today: &'a str,
    cutoff: i64,
}

fn archived(
    conn: &Connection,
    output: &mut DialogueContext,
    seen: &mut BTreeSet<String>,
    terms: &BTreeSet<String>,
    fts_query: &str,
    scope: ArchiveScope<'_>,
) -> DbResult<()> {
    let mut statement = conn.prepare("SELECT m.searchable FROM chat_fts f JOIN chat_messages m ON m.row_id=f.rowid
        JOIN conversations c ON c.conversation_id=m.conversation_id
        WHERE chat_fts MATCH ?1 AND c.card_id=?2 AND c.deleted=0 AND m.position<c.ready_count
          AND (c.conversation_id<>?3 OR m.position<?4) AND (m.expires_on IS NULL OR m.expires_on>=?5)
          AND (?6=0 OR m.sent_at_ms>?6)
          AND NOT EXISTS (SELECT 1 FROM observations o WHERE o.card_id=?2 AND o.source_conversation=m.conversation_id AND o.source_message=m.message_id)
          AND NOT EXISTS (SELECT 1 FROM repeated_evidence e WHERE e.card_id=?2 AND e.conversation_id=m.conversation_id AND e.message_id=m.message_id)
        ORDER BY bm25(chat_fts),m.sent_at_ms DESC LIMIT 14")?;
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
        for sentence in excerpt.lines().filter(|sentence| relevant(terms, sentence)) {
            add_unique(&mut output.earlier_user_words, seen, sentence, 180);
            if output.earlier_user_words.len() == 2
                || output.observations.len() + output.earlier_user_words.len() == MAX_RECALL
            {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn relevant(query: &BTreeSet<String>, candidate: &str) -> bool {
    let shared: Vec<_> = search_terms(candidate)
        .intersection(query)
        .cloned()
        .collect();
    shared.len() >= 2 || shared.first().is_some_and(|term| term.len() >= 4)
}

fn add_unique(list: &mut Vec<String>, seen: &mut BTreeSet<String>, text: &str, length: usize) {
    let text = clean(text, length);
    if !text.is_empty() && seen.insert(normalize(&text)) {
        list.push(text);
    }
}

fn clean(text: &str, length: usize) -> String {
    // Closing brackets cannot be embedded in the transport tag, even in a manually edited note.
    crate::api::chat_completion::sanitize_assistant_history_content(text)
        .replace(['[', ']'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(length)
        .collect()
}
