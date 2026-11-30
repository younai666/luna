use std::{collections::BTreeSet, time::Duration};

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use super::history::{history, usable_threads};
use super::{valid_day, DbResult, Store};
use crate::memory::evidence::{normalize, recall_statements, search_terms};
use crate::memory::MAX_RECALL;

const RAW_HISTORY_WINDOW: u32 = 240;
const MAX_HISTORY_EXCERPTS: usize = 4;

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
        let current = history(&snapshot, conversation)?
            .filter(|old| old.card_id == card && !old.deleted);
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
        let impression = clean(&impression, 360);
        let mut output = DialogueContext {
            impression,
            recent_background,
            ..DialogueContext::default()
        };
        let query: String = query.chars().take(950).collect();
        let cue = recall_cue(&query);
        let terms = if let Some(cue) = cue {
            search_terms(&query.to_ascii_lowercase().replace(cue, " ").replace(['吗', '呢'], " "))
        } else {
            search_terms(&query)
        };
        if cue.is_none() {
            let mut pinned = snapshot.prepare("SELECT content FROM observations WHERE card_id=?1 AND state='active' AND pinned=1
                AND (expires_on IS NULL OR expires_on>=?2) ORDER BY importance DESC,updated_at_ms DESC LIMIT ?3")?;
            for row in pinned.query_map(params![card, today, MAX_RECALL], |row| {
                row.get::<_, String>(0)
            })? {
                add_unique(&mut output.observations, &mut seen, &row?, 180);
            }
        }
        if output.observations.len() >= MAX_RECALL || terms.is_empty() {
            return Ok(output);
        }
        let scope = ArchiveScope {
            card,
            conversation,
            start,
            today,
            cutoff,
            explicit: cue.is_some(),
        };
        let fts_query = terms
            .iter()
            .take(if cue.is_some() { 36 } else { 18 })
            .map(|term| format!("\"{term}\""))
            .collect::<Vec<_>>()
            .join(" OR ");
        if cue.is_some() {
            if let Some(old) = current {
                nearby_user_words(
                    &snapshot,
                    &scope,
                    old.ready.min(start),
                    &terms,
                    &mut output,
                    &mut seen,
                )?;
            }
            if output.earlier_user_words.is_empty() {
                archived(&snapshot, &mut output, &mut seen, &terms, &fts_query, &scope)?;
            }
        }
        let mut related = snapshot.prepare("SELECT o.content FROM observation_fts f JOIN observations o ON o.row_id=f.rowid
            WHERE observation_fts MATCH ?1 AND o.card_id=?2 AND o.state='active' AND (o.expires_on IS NULL OR o.expires_on>=?3)
            ORDER BY bm25(observation_fts), o.importance DESC, o.updated_at_ms DESC LIMIT 16")?;
        let capacity = MAX_RECALL - output.earlier_user_words.len();
        let mut matched_observations = false;
        for row in related.query_map(params![fts_query, card, today], |row| {
            row.get::<_, String>(0)
        })? {
            let content = row?;
            if match_score(&terms, &content, scope.explicit) == 0 {
                continue;
            }
            matched_observations = true;
            add_unique(&mut output.observations, &mut seen, &content, 180);
            if output.observations.len() == capacity {
                return Ok(output);
            }
        }
        if cue.is_none() && !matched_observations {
            archived(&snapshot, &mut output, &mut seen, &terms, &fts_query, &scope)?;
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
    explicit: bool,
}

fn nearby_user_words(
    conn: &Connection,
    scope: &ArchiveScope<'_>,
    end: u32,
    terms: &BTreeSet<String>,
    output: &mut DialogueContext,
    seen: &mut BTreeSet<String>,
) -> DbResult<()> {
    if end == 0 {
        return Ok(());
    }
    let mut statement = conn.prepare("SELECT m.position,substr(m.content,1,501),m.local_date FROM chat_messages m
        WHERE m.conversation_id=?1 AND m.position>=?2 AND m.position<?3 AND m.is_user=1 AND m.recalled=0
          AND (m.expires_on IS NULL OR m.expires_on>=?4) AND (?5=0 OR m.sent_at_ms>?5)
          AND NOT EXISTS (SELECT 1 FROM observations o WHERE o.card_id=?6 AND o.source_conversation=?1
                          AND o.source_message=m.message_id AND o.state='superseded')
          AND NOT EXISTS (SELECT 1 FROM repeated_evidence e JOIN observations o USING(card_id,note_id)
                          WHERE e.card_id=?6 AND e.conversation_id=?1 AND e.message_id=m.message_id AND o.state='superseded')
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
        |row| Ok((row.get::<_, u32>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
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
        let score = match_score(terms, &excerpt, true);
        if score > 0 && anchor.is_none_or(|(best, _)| score >= best) {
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
    terms: &BTreeSet<String>,
    fts_query: &str,
    scope: &ArchiveScope<'_>,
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
        for sentence in excerpt
            .lines()
            .filter(|sentence| match_score(terms, sentence, scope.explicit) != 0)
        {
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

fn match_score(query: &BTreeSet<String>, candidate: &str, explicit: bool) -> usize {
    let candidate = search_terms(candidate);
    let mut shared = query.intersection(&candidate);
    let Some(first) = shared.next() else {
        return 0;
    };
    let score = 1 + shared.count();
    // An isolated Han bigram can be a coincidental match in a long recall question.
    if score >= 2 || (explicit && query.len() == 1) || (first.len() >= 4 && (!explicit || first.is_ascii())) {
        score
    } else {
        0
    }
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
