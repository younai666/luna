//! Read-only model-requested lookup in local, visible memory and raw history.
//! Supports three safe modes without exposing arbitrary SQL:
//! - `search` (default): FTS5 lookup over `memory_fts`, `chat_raw_fts` (DM only),
//!   and `group_messages_fts` (turns where the role participated, or a single group).
//! - `describe`: compact timeline overview + `dream_topics` directory map.
//! - `around_ref`: 1-hop drill-down into verbatim L2 turns around `msg:<conv>:<pos>`.

use rusqlite::{named_params, params, Connection, OptionalExtension};
use serde_json::Value;

use super::calendar::day;
use super::continuity::current_state;
use super::input::{meta, prompt_text, safe_field};
use super::recall::{
    group_citation, group_excerpt, source_citation, visible_note_fast, PUBLIC_DM_LIVE_EVIDENCE,
};
use super::store::{DbResult, Memory, Store, ROW_FIELDS};
use super::terms::{raw_query_expression, terms, Keywords};
use super::ForgetTarget;

const MAX_NOTES: usize = 5;
const MAX_RAW_HITS: usize = 5;
const DEFAULT_AROUND_WINDOW: u32 = 3;
const MAX_AROUND_WINDOW: u32 = 6;
const MAX_PAYLOAD_CHARS: usize = 2_400;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SearchMode {
    #[default]
    Search,
    Describe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpeakerFilter {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AroundRef {
    pub conversation_id: String,
    pub position: u32,
}

impl AroundRef {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let body = trimmed.strip_prefix("msg:")?;
        let (conv, pos_str) = body.rsplit_once(':')?;
        if conv.is_empty() || conv.len() > 128 || !safe_field(conv, 1..=128) {
            return None;
        }
        let position = pos_str.parse::<u32>().ok()?;
        Some(Self {
            conversation_id: conv.to_owned(),
            position,
        })
    }
}

#[derive(Debug)]
pub(crate) struct MemorySearch {
    pub mode: SearchMode,
    words: String,
    from: Option<String>,
    until: Option<String>,
    speaker: Option<SpeakerFilter>,
    around_ref: Option<AroundRef>,
    window: u32,
    group_id: Option<String>,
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
            mode: SearchMode::Search,
            words: words.into(),
            from,
            until,
            speaker: None,
            around_ref: None,
            window: DEFAULT_AROUND_WINDOW,
            group_id: None,
        })
    }

    pub(crate) fn from_tool_args(args: &Value) -> Option<Self> {
        let mode = match args
            .get("mode")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("") | Some("search") => SearchMode::Search,
            Some("describe") => SearchMode::Describe,
            _ => return None,
        };
        let keyword = args
            .get("keyword")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if !safe_field(keyword, 0..=96) {
            return None;
        }
        let from_date = args
            .get("from_date")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let to_date = args
            .get("to_date")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let (from, until) = match (from_date, to_date) {
            (Some(start), Some(end)) if day(start)? <= day(end)? => {
                (Some(start.to_owned()), Some(end.to_owned()))
            }
            (Some(start), None) if day(start).is_some() => {
                (Some(start.to_owned()), Some(start.to_owned()))
            }
            (None, Some(end)) if day(end).is_some() => {
                (Some(end.to_owned()), Some(end.to_owned()))
            }
            (None, None) => (None, None),
            _ => return None,
        };
        let speaker = match args
            .get("speaker")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("") | Some("all") => None,
            Some("user") => Some(SpeakerFilter::User),
            Some("assistant") | Some("self") => Some(SpeakerFilter::Assistant),
            _ => return None,
        };
        let around_ref = match args
            .get("around_ref")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => Some(AroundRef::parse(raw)?),
            None => None,
        };
        let window = args
            .get("window")
            .and_then(Value::as_u64)
            .map(|w| (w as u32).clamp(1, MAX_AROUND_WINDOW))
            .unwrap_or(DEFAULT_AROUND_WINDOW);

        if mode == SearchMode::Search && around_ref.is_none() && keyword.is_empty() && from.is_none()
        {
            return None;
        }
        Some(Self {
            mode,
            words: keyword.to_owned(),
            from,
            until,
            speaker,
            around_ref,
            window,
            group_id: None,
        })
    }

    pub(crate) fn for_group(mut self, group_id: String) -> Self {
        self.group_id = Some(group_id);
        self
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
        let lines = if let Some(ref anchor) = self.around_ref {
            self.lookup_around(&tx, card, today, before, anchor)?
        } else if self.mode == SearchMode::Describe {
            self.lookup_describe(&tx, card, today, before)?
        } else {
            self.lookup_search(&tx, card, today, before)?
        };
        Ok(cap_payload(lines, MAX_PAYLOAD_CHARS))
    }

    fn lookup_describe(
        &self,
        tx: &Connection,
        card: &str,
        today: &str,
        before: i64,
    ) -> DbResult<Vec<String>> {
        if let Some(ref gid) = self.group_id {
            return self.describe_group(tx, card, gid, before);
        }
        let mut out = Vec::new();
        let summary: Option<(i64, Option<String>, Option<String>)> = tx
            .prepare_cached(
                "SELECT count(*), min(m.local_date), max(m.local_date)
                 FROM chat_messages m
                 JOIN conversations c USING(conversation_id)
                 JOIN role_memory r ON r.card_id=c.card_id
                 WHERE c.card_id=?1 AND r.deleted=0 AND c.deleted=0
                 AND m.position<c.ready_count AND m.recalled=0
                 AND m.sent_at_ms<?2 AND (r.cleared_at_ms=0 OR m.sent_at_ms>r.cleared_at_ms)
                 AND (?3 IS NULL OR m.local_date BETWEEN ?3 AND ?4)",
            )?
            .query_row(params![card, before, self.from, self.until], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        if let Some((total, Some(min_date), Some(max_date))) = summary {
            if total > 0 {
                out.push(format!("私聊跨度：{min_date} 至 {max_date}（共 {total} 条可见消息）"));
            }
        }
        let mut months = tx.prepare_cached(
            "SELECT substr(m.local_date,1,7) AS ym, count(*)
             FROM chat_messages m
             JOIN conversations c USING(conversation_id)
             JOIN role_memory r ON r.card_id=c.card_id
             WHERE c.card_id=?1 AND r.deleted=0 AND c.deleted=0
             AND m.position<c.ready_count AND m.recalled=0 AND m.local_date<>''
             AND m.sent_at_ms<?2 AND (r.cleared_at_ms=0 OR m.sent_at_ms>r.cleared_at_ms)
             AND (?3 IS NULL OR m.local_date BETWEEN ?3 AND ?4)
             GROUP BY ym ORDER BY ym DESC LIMIT 6",
        )?;
        let buckets: Vec<String> = months
            .query_map(params![card, before, self.from, self.until], |r| {
                Ok(format!("{}({}条)", r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?
            .collect::<Result<_, _>>()?;
        if !buckets.is_empty() {
            out.push(format!("月度分布：{}", buckets.join("、")));
        }
        let live_sql = crate::memory::consolidation::topic_all_sources_live_sql(
            "t",
            "?2",
            "r.cleared_at_ms",
            "?3",
        );
        let mut topics = tx.prepare_cached(&format!(
            "SELECT t.slug, t.title, t.summary FROM dream_topics t
             JOIN role_memory r ON r.card_id=t.card_id AND r.deleted=0
             WHERE t.card_id=?1 AND {live_sql}
             ORDER BY t.display_order ASC, t.updated_at_ms DESC LIMIT 6"
        ))?;
        let topic_rows: Vec<(String, String, String)> = topics
            .query_map(params![card, today, before], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<_, _>>()?;
        for (slug, title, summary) in topic_rows {
            let clean_title = prompt_text(&title);
            let clean_sum = prompt_text(&summary);
            if !clean_title.is_empty() {
                out.push(format!("[topic:{slug}] {clean_title}：{clean_sum}"));
            }
        }
        Ok(out)
    }

    fn describe_group(
        &self,
        tx: &Connection,
        card: &str,
        group_id: &str,
        before: i64,
    ) -> DbResult<Vec<String>> {
        let mut out = Vec::new();
        let summary: Option<(String, i64, Option<String>, Option<String>)> = tx
            .prepare_cached(
                "SELECT g.name, count(m.row_id), min(m.local_date), max(m.local_date)
                 FROM chat_groups g
                 JOIN chat_group_members gm USING(group_id)
                 LEFT JOIN group_messages m ON m.group_id=g.group_id AND m.recalled=0
                     AND m.message_kind='chat' AND m.sent_at_ms<?3
                     AND (?4 IS NULL OR m.local_date BETWEEN ?4 AND ?5)
                 WHERE g.group_id=?1 AND gm.card_id=?2 AND g.deleted=0
                 GROUP BY g.group_id",
            )?
            .query_row(params![group_id, card, before, self.from, self.until], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .optional()?;
        if let Some((name, total, Some(min_date), Some(max_date))) = summary {
            if total > 0 {
                out.push(format!(
                    "{} 跨度：{min_date} 至 {max_date}（共 {total} 条可见消息）",
                    group_citation(&name)
                ));
            }
        }
        let mut lore = tx.prepare_cached(
            "SELECT content FROM group_lore WHERE group_id=?1
             ORDER BY updated_at_ms DESC LIMIT 6",
        )?;
        for row in lore.query_map([group_id], |r| r.get::<_, String>(0))? {
            let line = prompt_text(&row?);
            if !line.is_empty() && !meta(&line) {
                out.push(format!("群内记忆：{line}"));
            }
        }
        Ok(out)
    }

    fn lookup_around(
        &self,
        tx: &Connection,
        card: &str,
        today: &str,
        before: i64,
        anchor: &AroundRef,
    ) -> DbResult<Vec<String>> {
        if let Some(ref gid) = self.group_id {
            if anchor.conversation_id != *gid {
                return Ok(Vec::new());
            }
            return self.around_group(tx, card, gid, before, anchor.position);
        }
        let start = anchor.position.saturating_sub(self.window);
        let end = anchor.position.saturating_add(self.window);
        let mut stmt = tx.prepare_cached(
            "SELECT m.position, m.local_date, m.is_user, substr(m.content,1,600)
             FROM chat_messages m
             JOIN conversations c USING(conversation_id)
             JOIN role_memory r ON r.card_id=c.card_id
             WHERE c.conversation_id=?1 AND c.card_id=?2 AND r.deleted=0 AND c.deleted=0
             AND m.position BETWEEN ?3 AND ?4 AND m.position<c.ready_count AND m.recalled=0
             AND m.sent_at_ms<?5 AND (r.cleared_at_ms=0 OR m.sent_at_ms>r.cleared_at_ms)
             AND (m.expires_on IS NULL OR m.expires_on>=?6)
             AND NOT EXISTS(SELECT 1 FROM hidden_memory_sources h
                 WHERE h.conversation_id=m.conversation_id AND h.message_id=m.message_id)
             AND (m.is_user=1 OR NOT coalesce((SELECT p.recalled OR EXISTS(SELECT 1 FROM hidden_memory_sources h
                 WHERE h.conversation_id=p.conversation_id AND h.message_id=p.message_id)
                 FROM chat_messages p WHERE p.conversation_id=m.conversation_id AND p.is_user=1
                 AND p.position<m.position ORDER BY p.position DESC LIMIT 1),0))
             ORDER BY m.position ASC",
        )?;
        let mut out = Vec::new();
        let rows = stmt.query_map(
            params![anchor.conversation_id, card, start, end, before, today],
            |r| {
                Ok((
                    r.get::<_, u32>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )?;
        for row in rows {
            let (pos, date, is_user, content) = row?;
            if is_user && ForgetTarget::from_request(&content).is_some() {
                continue;
            }
            let text = crate::stickers::without_captions(&content);
            let line = if is_user {
                text.into_owned()
            } else {
                prompt_text(&text)
            };
            if !line.is_empty() && !meta(&line) {
                out.push(format!(
                    "[ref: msg:{}:{pos}] {date} · {}说「{}」",
                    anchor.conversation_id,
                    if is_user { "对方" } else { "你" },
                    line.chars().take(240).collect::<String>()
                ));
            }
        }
        Ok(out)
    }

    fn around_group(
        &self,
        tx: &Connection,
        card: &str,
        group_id: &str,
        before: i64,
        pos: u32,
    ) -> DbResult<Vec<String>> {
        let start = pos.saturating_sub(self.window);
        let end = pos.saturating_add(self.window);
        let mut stmt = tx.prepare_cached(
            "SELECT g.name, m.position, m.local_date, m.sender_card_id, m.sender_name, substr(m.content,1,600)
             FROM group_messages m
             JOIN chat_groups g USING(group_id)
             JOIN chat_group_members gm ON gm.group_id=g.group_id AND gm.card_id=?2
             LEFT JOIN role_memory r ON r.card_id=?2
             WHERE m.group_id=?1 AND g.deleted=0 AND m.recalled=0 AND m.message_kind='chat'
             AND m.position BETWEEN ?3 AND ?4
             AND m.sent_at_ms>coalesce(r.cleared_at_ms,0) AND m.sent_at_ms<?5
             AND NOT EXISTS(SELECT 1 FROM hidden_group_memory_sources h
                 WHERE h.card_id=?2 AND h.group_id=m.group_id AND h.message_id=m.message_id)
             AND NOT EXISTS(SELECT 1 FROM group_messages u
                 WHERE u.group_id=m.group_id AND u.turn_id=m.turn_id
                 AND u.sender_card_id IS NULL AND u.message_kind='chat' AND u.position<m.position AND (u.recalled=1
                 OR EXISTS(SELECT 1 FROM hidden_group_memory_sources h
                     WHERE h.card_id=?2 AND h.group_id=u.group_id AND h.message_id=u.message_id)))
             ORDER BY m.position ASC",
        )?;
        let mut out = Vec::new();
        for row in stmt.query_map(params![group_id, card, start, end, before], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u32>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })? {
            let (group, p, date, sender, name, content) = row?;
            if sender.is_none() && ForgetTarget::from_request(&content).is_some() {
                continue;
            }
            let Some(line) = group_excerpt(&content, 240) else {
                continue;
            };
            let speaker = match sender.as_deref() {
                None => "对方".into(),
                Some(id) if id == card => "你".into(),
                _ => prompt_text(&name),
            };
            out.push(format!(
                "[ref: msg:{group_id}:{p}] {date} · {} {speaker}说「{line}」",
                group_citation(&group)
            ));
        }
        Ok(out)
    }

    fn lookup_search(
        &self,
        tx: &Connection,
        card: &str,
        today: &str,
        before: i64,
    ) -> DbResult<Vec<String>> {
        if let Some(ref gid) = self.group_id {
            return self.search_group_only(tx, card, gid, today, before);
        }
        let words = terms(&self.words);
        let raw_expr = raw_query_expression(&self.words);
        if !self.words.is_empty() && words.is_empty() && raw_expr.is_empty() {
            return Ok(Vec::new());
        }
        let keywords = Keywords::new([self.words.clone()]);
        let expression = keywords.expression();
        let mut output = Vec::new();

        // 1. Atomic notes from memory_fts (up to MAX_NOTES)
        if !self.words.is_empty() && !expression.is_empty() || self.words.is_empty() {
            let (source, order) = if self.words.is_empty() {
                ("memories m", "m.source_at_ms DESC")
            } else {
                (
                    "(SELECT rowid,rank FROM memory_fts WHERE memory_fts MATCH ?5) hits JOIN memories m ON m.row_id=hits.rowid",
                    "hits.rank",
                )
            };
            let use_mat = super::pipeline::can_use_materialized_current(tx, card, before)?;
            let visible = if use_mat {
                visible_note_fast("?6")
            } else {
                super::recall::visible_note("?6")
            };
            let mut notes = tx.prepare_cached(&format!(
                "SELECT {ROW_FIELDS} FROM {source}
                 JOIN role_memory r ON r.card_id=m.card_id WHERE m.card_id=?1 AND r.deleted=0
                 AND m.archived=0 AND m.retired=0 AND (expires_on IS NULL OR expires_on>=?2)
                 AND (?3 IS NULL OR m.evidence_on BETWEEN ?3 AND ?4 OR m.event_on BETWEEN ?3 AND ?4)
                 AND (r.cleared_at_ms=0 OR m.source_at_ms>r.cleared_at_ms OR m.note_id LIKE 'import:%') AND {visible}
                 ORDER BY {order} LIMIT 24"
            ))?;
            for row in notes.query_map(
                params![card, today, self.from, self.until, expression, before],
                Memory::read,
            )? {
                let note = row?;
                if self.words.is_empty()
                    || keywords
                        .grade_indexed(&note.normalized, note.terms.split_ascii_whitespace(), false)
                        .relevance
                        > 0.0
                {
                    let line = note.wire_text();
                    if !meta(&line) {
                        let ref_tag = format!("[ref: note:{}]", note.id);
                        output.push(match source_citation(tx, &note.source_scope)? {
                            Some(label) => {
                                format!("{ref_tag} {} · {label} {line}", note.evidence_on)
                            }
                            None if note.id.starts_with("import:") => format!("{ref_tag} {line}"),
                            None => format!("{ref_tag} {} · {line}", note.evidence_on),
                        });
                    }
                }
                if output.len() == MAX_NOTES {
                    break;
                }
            }
        }

        // 2. Lossless visible DM raw history via chat_raw_fts (NO instr() full-table scan!)
        let mut quotes = Vec::new();
        let speaker_clause = match self.speaker {
            None => "",
            Some(SpeakerFilter::User) => "AND m.is_user=1",
            Some(SpeakerFilter::Assistant) => "AND m.is_user=0",
        };
        let (raw_source, raw_order) = if self.words.is_empty() {
            ("chat_messages m", "m.sent_at_ms DESC")
        } else {
            (
                "(SELECT rowid, bm25(chat_raw_fts) AS rank FROM chat_raw_fts WHERE chat_raw_fts MATCH ?5) raw_hits JOIN chat_messages m ON m.row_id=raw_hits.rowid",
                "raw_hits.rank, m.sent_at_ms DESC",
            )
        };
        if self.words.is_empty() || !raw_expr.is_empty() {
            let mut history = tx.prepare_cached(&format!(
                "SELECT m.conversation_id,m.position,m.local_date,m.is_user,
                 substr(m.content,1,1200),m.sent_at_ms FROM {raw_source}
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
                 {speaker_clause} ORDER BY {raw_order} LIMIT 20"
            ))?;
            let hits = history.query_map(
                params![card, today, self.from, self.until, raw_expr, before],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, u32>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, bool>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, i64>(5)?,
                    ))
                },
            )?;
            for hit in hits {
                let (conv, pos, date, user, text, sent_at) = hit?;
                if user && ForgetTarget::from_request(&text).is_some() {
                    continue;
                }
                let text = crate::stickers::without_captions(&text);
                let line = if user {
                    text.into_owned()
                } else {
                    prompt_text(&text)
                };
                let score = if self.words.is_empty() {
                    1.0
                } else {
                    keywords.grade(&line, false).relevance.max(0.1)
                };
                if !line.is_empty() && !meta(&line) {
                    quotes.push((
                        score,
                        sent_at,
                        format!(
                            "[ref: msg:{conv}:{pos}] {date} · {}说「{}」",
                            if user { "对方" } else { "你" },
                            line.chars().take(180).collect::<String>()
                        ),
                    ));
                }
            }
        }

        // 3. Group turns where this role actually participated
        let group_matches = if self.words.is_empty() {
            "1"
        } else {
            "m.row_id IN (SELECT rowid FROM group_messages_fts WHERE group_messages_fts MATCH ?5)"
        };
        let group_speaker_clause = match self.speaker {
            None => "",
            Some(SpeakerFilter::User) => "AND m.sender_card_id IS NULL",
            Some(SpeakerFilter::Assistant) => "AND m.sender_card_id=?1",
        };
        if self.words.is_empty() || !expression.is_empty() {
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
                 SELECT m.group_id,m.position,g.name,m.local_date,m.sender_card_id,m.sender_name,substr(m.content,1,1200),m.sent_at_ms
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
                 {group_speaker_clause} AND {group_matches} ORDER BY m.sent_at_ms DESC LIMIT 12"
            ))?;
            let rows = group_history.query_map(
                params![card, today, self.from, self.until, expression, before],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, u32>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, i64>(7)?,
                    ))
                },
            )?;
            for row in rows {
                let (gid, pos, group, date, sender, name, text, sent_at) = row?;
                if sender.is_none() && ForgetTarget::from_request(&text).is_some() {
                    continue;
                }
                let Some(line) = group_excerpt(&text, 180) else {
                    continue;
                };
                let score = keywords.grade(&line, false).relevance;
                if !self.words.is_empty() && score == 0.0 {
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
                    format!("[ref: msg:{gid}:{pos}] {date} · {label} {speaker}说「{line}」"),
                ));
            }
        }
        // 4. Older (>3 day) interacted Moments body text only (DM scope ONLY).
        let cutoff: i64 = tx
            .prepare_cached("SELECT cleared_at_ms FROM role_memory WHERE card_id=?1 AND deleted=0")?
            .query_row([card], |r| r.get(0))
            .optional()?
            .unwrap_or(0);
        let author_only_user = self.speaker.map(|s| s == SpeakerFilter::User);
        if let Ok(moment_hits) = super::recall::search_moments(
            tx,
            card,
            &keywords,
            !self.words.is_empty(),
            self.from.as_deref(),
            self.until.as_deref(),
            author_only_user,
            cutoff,
            before,
            2,
        ) {
            quotes.extend(moment_hits);
        }
        quotes.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        output.extend(quotes.into_iter().take(MAX_RAW_HITS).map(|(_, _, line)| line));
        Ok(output)
    }

    /// Strict group-isolated lookup: NEVER touches DM `chat_raw_fts` or DM `memories`.
    fn search_group_only(
        &self,
        tx: &Connection,
        card: &str,
        group_id: &str,
        today: &str,
        before: i64,
    ) -> DbResult<Vec<String>> {
        let keywords = Keywords::new([self.words.clone()]);
        let expression = keywords.expression();
        let mut output = Vec::new();

        // Only group_lore belonging to this group (scan deeper when filtering by keywords so older lore isn't starved).
        let lore_limit: i64 = if self.words.is_empty() { 24 } else { 256 };
        let mut lore = tx.prepare_cached(
            "SELECT lore_id, content FROM group_lore
             WHERE group_id=?1 ORDER BY updated_at_ms DESC LIMIT ?2",
        )?;
        for row in lore.query_map(params![group_id, lore_limit], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })? {
            let (lore_id, content) = row?;
            let line = prompt_text(&content);
            if line.is_empty() || meta(&line) {
                continue;
            }
            if self.words.is_empty() || keywords.grade(&line, false).relevance > 0.0 {
                output.push(format!("[ref: lore:{lore_id}] 群内记忆：{line}"));
                if output.len() == MAX_NOTES {
                    break;
                }
            }
        }

        // Only explicitly shared DM group_summary passing the exact same
        // PUBLIC_DM_FACT live-evidence guard as group recall (never raw DM text!).
        let cutoff: i64 = tx
            .prepare_cached(
                "SELECT coalesce(r.cleared_at_ms,0) FROM chat_group_members a
                 JOIN chat_groups g USING(group_id) LEFT JOIN role_memory r USING(card_id)
                 WHERE a.group_id=?1 AND a.card_id=?2 AND g.deleted=0 AND coalesce(r.deleted,0)=0",
            )?
            .query_row(params![group_id, card], |r| r.get(0))
            .optional()?
            .unwrap_or(i64::MAX);
        if cutoff < i64::MAX && output.len() < MAX_NOTES {
            let cur = if super::pipeline::can_use_materialized_current(tx, card, before)? {
                "m.is_current=1".to_owned()
            } else {
                current_state(":before")
            };
            let shared_limit: i64 = if self.words.is_empty() { 12 } else { 128 };
            let mut shared = tx.prepare_cached(&format!(
                "SELECT m.note_id, m.group_summary FROM note_sharing p
                 JOIN memories m ON m.card_id=p.card_id AND m.note_id=p.note_id
                 WHERE p.card_id=:card AND p.group_id=:group_id
                 AND m.retired=0 AND m.archived=0 AND m.is_private=0
                 AND (m.expires_on IS NULL OR m.expires_on>=:today)
                 AND (:from IS NULL OR m.evidence_on BETWEEN :from AND :until OR m.event_on BETWEEN :from AND :until)
                 AND m.source_at_ms>:cutoff AND m.source_at_ms<:before
                 AND {cur} AND {PUBLIC_DM_LIVE_EVIDENCE}
                 ORDER BY m.source_at_ms DESC LIMIT :limit"
            ))?;
            for row in shared.query_map(
                named_params! {
                    ":card": card, ":group_id": group_id, ":today": today,
                    ":from": self.from, ":until": self.until,
                    ":cutoff": cutoff, ":before": before, ":limit": shared_limit,
                },
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )? {
                let (note_id, summary) = row?;
                let line = prompt_text(&summary);
                if line.is_empty() || meta(&line) {
                    continue;
                }
                if output.len() < MAX_NOTES
                    && (self.words.is_empty() || keywords.grade(&line, false).relevance > 0.0)
                {
                    output.push(format!("[ref: note:{note_id}] {line}"));
                }
            }
        }

        // Only this group's visible group_messages_fts
        if self.words.is_empty() || !expression.is_empty() {
            let matches = if self.words.is_empty() {
                "1"
            } else {
                "m.row_id IN (SELECT rowid FROM group_messages_fts WHERE group_messages_fts MATCH ?4)"
            };
            let speaker_clause = match self.speaker {
                None => "",
                Some(SpeakerFilter::User) => "AND m.sender_card_id IS NULL",
                Some(SpeakerFilter::Assistant) => "AND m.sender_card_id=?2",
            };
            let mut stmt = tx.prepare_cached(&format!(
                "SELECT g.name, m.position, m.local_date, m.sender_card_id, m.sender_name, substr(m.content,1,1200)
                 FROM group_messages m
                 JOIN chat_groups g USING(group_id)
                 JOIN chat_group_members gm ON gm.group_id=g.group_id AND gm.card_id=?2
                 LEFT JOIN role_memory r ON r.card_id=?2
                 WHERE m.group_id=?1 AND g.deleted=0 AND m.recalled=0 AND m.content<>'' AND m.message_kind='chat'
                 AND m.sent_at_ms>coalesce(r.cleared_at_ms,0) AND m.sent_at_ms<?3
                 AND (?5 IS NULL OR m.local_date BETWEEN ?5 AND ?6)
                 AND NOT EXISTS(SELECT 1 FROM hidden_group_memory_sources h
                     WHERE h.card_id=?2 AND h.group_id=m.group_id AND h.message_id=m.message_id)
                 {speaker_clause} AND {matches} ORDER BY m.sent_at_ms DESC LIMIT 12"
            ))?;
            let mut added = 0;
            for row in stmt.query_map(
                params![group_id, card, before, expression, self.from, self.until],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, u32>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                    ))
                },
            )? {
                let (group, pos, date, sender, name, content) = row?;
                if sender.is_none() && ForgetTarget::from_request(&content).is_some() {
                    continue;
                }
                let Some(line) = group_excerpt(&content, 180) else {
                    continue;
                };
                if !self.words.is_empty() && keywords.grade(&line, false).relevance == 0.0 {
                    continue;
                }
                let speaker = match sender.as_deref() {
                    None => "对方".into(),
                    Some(id) if id == card => "你".into(),
                    _ => prompt_text(&name),
                };
                output.push(format!(
                    "[ref: msg:{group_id}:{pos}] {date} · {} {speaker}说「{line}」",
                    group_citation(&group)
                ));
                added += 1;
                if added == MAX_RAW_HITS {
                    break;
                }
            }
        }
        Ok(output)
    }
}

fn cap_payload(lines: Vec<String>, max_chars: usize) -> Vec<String> {
    let mut used = 0usize;
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let len = line.chars().count();
        if !out.is_empty() && used + len + 1 > max_chars {
            break;
        }
        used += len + 1;
        out.push(line);
    }
    out
}
