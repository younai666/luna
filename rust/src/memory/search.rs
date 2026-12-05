//! A single model-requested lookup in the character's local, visible history.
use rusqlite::{params, Connection};

use super::calendar::day;
use super::input::{meta, prompt_text, safe_field};
use super::store::{DbResult, Memory, Store, ROW_FIELDS};
use super::terms::{terms, Keywords};
use super::ForgetTarget;

#[derive(Debug)]
pub(crate) struct MemorySearch {
    words: String,
    from: Option<String>,
    until: Option<String>,
}

impl MemorySearch {
    pub(crate) fn parse(payload: &str) -> Option<Self> {
        let mut fields = payload.split(['|', '｜']).map(str::trim);
        let words = fields.next()?;
        let (from, until) = match (fields.next(), fields.next(), fields.next()) {
            (None, None, None) if !words.is_empty() => (None, None),
            (Some(start), Some(end), None) if day(start)? <= day(end)? => {
                (Some(start.to_owned()), Some(end.to_owned()))
            }
            _ => return None,
        };
        safe_field(words, 0..=96).then(|| Self {
            words: words.into(),
            from,
            until,
        })
    }

    pub(crate) fn run(&self, card: &str, today: &str, before: i64) -> DbResult<Vec<String>> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(650);
        let store = Store::current_with_deadline(Some(deadline))?;
        let conn = store.connect(Some(deadline))?;
        self.lookup(&conn, card, today, before)
    }

    pub(crate) fn lookup(
        &self,
        conn: &Connection,
        card: &str,
        today: &str,
        before: i64,
    ) -> DbResult<Vec<String>> {
        let tx = conn.unchecked_transaction()?;
        let words = terms(&self.words);
        if !self.words.is_empty() && words.is_empty() {
            return Ok(Vec::new());
        }
        let expression = Keywords::new([self.words.clone()]).expression();
        let (source, order) = if words.is_empty() {
            ("memories m", "m.source_at_ms DESC")
        } else {
            ("(SELECT rowid,rank FROM memory_fts WHERE memory_fts MATCH ?5) hits JOIN memories m ON m.row_id=hits.rowid", "hits.rank")
        };
        let mut notes = tx.prepare_cached(&format!(
            "SELECT {ROW_FIELDS} FROM {source}
            JOIN role_memory r ON r.card_id=m.card_id WHERE m.card_id=?1 AND r.deleted=0
            AND m.archived=0 AND m.retired=0 AND (expires_on IS NULL OR expires_on>=?2)
            AND (?3 IS NULL OR m.evidence_on BETWEEN ?3 AND ?4 OR m.event_on BETWEEN ?3 AND ?4)
            AND (r.cleared_at_ms=0 OR m.source_at_ms>r.cleared_at_ms) AND m.source_at_ms<?6
            ORDER BY {order} LIMIT 18"
        ))?;
        let keywords = Keywords::new([self.words.clone()]);
        let mut output = Vec::new();
        for row in notes.query_map(
            params![card, today, self.from, self.until, expression, before],
            Memory::read,
        )? {
            let note = row?;
            if words.is_empty()
                || keywords
                    .grade_indexed(&note.normalized, note.terms.split_ascii_whitespace(), false)
                    .relevance
                    > 0.0
            {
                let line = note.wire_text();
                if !meta(&line) {
                    output.push(format!("{} · {line}", note.evidence_on));
                }
            }
            if output.len() == 3 {
                break;
            }
        }
        // The ordinary index intentionally omits questions and assistant lines.
        // A private lookup can also retrieve these as dated quotes, never as facts.
        let matches = if words.is_empty() {
            "1"
        } else {
            "(m.row_id IN
            (SELECT rowid FROM chat_fts WHERE chat_fts MATCH ?5)
            OR EXISTS (SELECT 1 FROM json_each(?7) WHERE instr(lower(m.content),value)>0))"
        };
        let mut history = tx.prepare_cached(&format!("SELECT m.local_date,m.is_user,
            substr(m.content,1,1200) FROM chat_messages m
            JOIN conversations c USING(conversation_id) JOIN role_memory r ON r.card_id=c.card_id
            WHERE c.card_id=?1 AND r.deleted=0 AND c.deleted=0 AND m.position<c.ready_count AND m.recalled=0
            AND m.sent_at_ms<?6 AND (r.cleared_at_ms=0 OR m.sent_at_ms>r.cleared_at_ms)
            AND (m.expires_on IS NULL OR m.expires_on>=?2) AND (?3 IS NULL OR m.local_date BETWEEN ?3 AND ?4)
            AND NOT EXISTS(SELECT 1 FROM hidden_memory_sources h
                WHERE h.conversation_id=m.conversation_id AND h.message_id=m.message_id)
            AND (m.is_user=1 OR NOT coalesce((SELECT p.recalled OR EXISTS(SELECT 1 FROM hidden_memory_sources h
                WHERE h.conversation_id=p.conversation_id AND h.message_id=p.message_id)
                FROM chat_messages p WHERE p.conversation_id=m.conversation_id AND p.is_user=1
                AND p.position<m.position ORDER BY p.position DESC LIMIT 1),0))
            AND {matches} ORDER BY m.sent_at_ms DESC LIMIT 12"))?;
        let mut args = vec![
            rusqlite::types::Value::from(card.to_owned()),
            today.to_owned().into(),
            self.from.clone().into(),
            self.until.clone().into(),
            expression.into(),
            before.into(),
        ];
        if !words.is_empty() {
            args.push(serde_json::to_string(&words)?.into());
        }
        let hits = history.query_map(rusqlite::params_from_iter(args), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, bool>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut quotes = Vec::new();
        for hit in hits {
            let (date, user, text) = hit?;
            if user && ForgetTarget::from_request(&text).is_some() {
                continue;
            }
            let line = if user { text } else { prompt_text(&text) };
            let score = keywords.grade(&line, false).relevance;
            if !line.is_empty() && !meta(&line) && (words.is_empty() || score > 0.0) {
                quotes.push((
                    score,
                    format!(
                        "{date} · {}说「{}」",
                        if user { "对方" } else { "你" },
                        line.chars().take(180).collect::<String>()
                    ),
                ));
            }
        }
        quotes.sort_by(|a, b| b.0.total_cmp(&a.0));
        output.extend(quotes.into_iter().take(3).map(|(_, line)| line));
        Ok(output)
    }
}
