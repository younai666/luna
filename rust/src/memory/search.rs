//! A single model-requested lookup in the character's local, visible history.
use rusqlite::{params, Connection};

use super::calendar::day;
use super::input::{meta, prompt_text, safe_field};
use super::recall::{group_citation, group_excerpt, source_citation, visible_note};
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
        let keywords = Keywords::new([self.words.clone()]);
        let expression = keywords.expression();
        let (source, order) = if words.is_empty() {
            ("memories m", "m.source_at_ms DESC")
        } else {
            ("(SELECT rowid,rank FROM memory_fts WHERE memory_fts MATCH ?5) hits JOIN memories m ON m.row_id=hits.rowid", "hits.rank")
        };
        let visible = visible_note("?6");
        let mut notes = tx.prepare_cached(&format!(
            "SELECT {ROW_FIELDS} FROM {source}
            JOIN role_memory r ON r.card_id=m.card_id WHERE m.card_id=?1 AND r.deleted=0
            AND m.archived=0 AND m.retired=0 AND (expires_on IS NULL OR expires_on>=?2)
            AND (?3 IS NULL OR m.evidence_on BETWEEN ?3 AND ?4 OR m.event_on BETWEEN ?3 AND ?4)
            AND (r.cleared_at_ms=0 OR m.source_at_ms>r.cleared_at_ms OR m.note_id LIKE 'import:%') AND {visible}
            ORDER BY {order} LIMIT 18"
        ))?;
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
                    output.push(match source_citation(&tx, &note.source_scope)? {
                        Some(label) => format!("{} · {label} {line}", note.evidence_on),
                        None if note.id.starts_with("import:") => line,
                        None => format!("{} · {line}", note.evidence_on),
                    });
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
            substr(m.content,1,1200),m.sent_at_ms FROM chat_messages m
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
            expression.clone().into(),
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
                r.get::<_, i64>(3)?,
            ))
        })?;
        let mut quotes = Vec::new();
        for hit in hits {
            let (date, user, text, sent_at) = hit?;
            if user && ForgetTarget::from_request(&text).is_some() {
                continue;
            }
            let text = crate::stickers::without_captions(&text);
            let line = if user {
                text.into_owned()
            } else {
                prompt_text(&text)
            };
            let score = keywords.grade(&line, false).relevance;
            if !line.is_empty() && !meta(&line) && (words.is_empty() || score > 0.0) {
                quotes.push((
                    score,
                    sent_at,
                    format!(
                        "{date} · {}说「{}」",
                        if user { "对方" } else { "你" },
                        line.chars().take(180).collect::<String>()
                    ),
                ));
            }
        }
        let matches = if words.is_empty() {
            "1"
        } else {
            "m.row_id IN (SELECT rowid FROM group_messages_fts WHERE group_messages_fts MATCH ?5)"
        };
        // Read only turns where this role actually spoke. Bound the set before
        // joining the message log, and exclude later lines the role never saw.
        let mut group_history = tx.prepare_cached(&format!(
            "WITH participated AS (
                 SELECT group_id,turn_id,max(position) AS through FROM (
                     SELECT a.group_id,a.turn_id,a.position FROM group_messages a
                     JOIN chat_groups g USING(group_id)
                     LEFT JOIN role_memory r ON r.card_id=a.sender_card_id
                     WHERE a.sender_card_id=?1 AND a.recalled=0 AND g.deleted=0
                     AND coalesce(r.deleted,0)=0 AND a.sent_at_ms>coalesce(r.cleared_at_ms,0)
                     AND a.sent_at_ms<?6
                     AND (?3 IS NULL OR a.local_date BETWEEN ?3 AND date(?4,'+1 day'))
                     AND NOT EXISTS(SELECT 1 FROM hidden_group_memory_sources h
                         WHERE h.card_id=?1 AND h.group_id=a.group_id AND h.message_id=a.message_id)
                     ORDER BY a.sent_at_ms DESC LIMIT 128
                 ) GROUP BY group_id,turn_id
             )
             SELECT g.name,m.local_date,m.sender_card_id,m.sender_name,substr(m.content,1,1200),m.sent_at_ms
             FROM participated p JOIN group_messages m USING(group_id,turn_id)
             JOIN chat_groups g USING(group_id) LEFT JOIN role_memory r ON r.card_id=?1
             WHERE m.position<=p.through AND m.recalled=0 AND m.content<>'' AND m.message_kind='chat'
             AND m.sent_at_ms>coalesce(r.cleared_at_ms,0) AND m.sent_at_ms<?6
             AND (?3 IS NULL OR m.local_date BETWEEN ?3 AND ?4)
             AND NOT EXISTS(SELECT 1 FROM hidden_group_memory_sources h
                 WHERE h.card_id=?1 AND h.group_id=m.group_id AND h.message_id=m.message_id)
             AND NOT EXISTS(SELECT 1 FROM group_messages u
                 WHERE u.group_id=m.group_id AND u.turn_id=m.turn_id
                 AND u.sender_card_id IS NULL AND u.message_kind='chat' AND u.position<m.position AND (u.recalled=1
                 OR EXISTS(SELECT 1 FROM hidden_group_memory_sources h
                     WHERE h.card_id=?1 AND h.group_id=u.group_id AND h.message_id=u.message_id)))
             AND {matches} ORDER BY m.sent_at_ms DESC LIMIT 12"
        ))?;
        let rows = group_history.query_map(
            params![card, today, self.from, self.until, expression, before],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            },
        )?;
        for row in rows {
            let (group, date, sender, name, text, sent_at) = row?;
            if sender.is_none() && ForgetTarget::from_request(&text).is_some() {
                continue;
            }
            let Some(line) = group_excerpt(&text, 180) else {
                continue;
            };
            let score = keywords.grade(&line, false).relevance;
            if !words.is_empty() && score == 0.0 {
                continue;
            }
            let speaker = match sender.as_deref() {
                None => "对方".into(),
                Some(id) if id == card => "你".into(),
                _ => prompt_text(&name),
            };
            let label = group_citation(&group);
            quotes.push((
                score,
                sent_at,
                format!("{date} · {label} {speaker}说「{line}」"),
            ));
        }
        quotes.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        output.extend(quotes.into_iter().take(3).map(|(_, _, line)| line));
        Ok(output)
    }
}
