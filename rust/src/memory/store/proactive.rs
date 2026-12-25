use crate::memory::continuity::current_state;
use rusqlite::{params, OptionalExtension};

use super::{DbResult, Store};
use crate::memory::terms::Keywords;

#[derive(Debug, Clone)]
pub(crate) struct ProactiveMemorySummary {
    pub kind: u8,
    pub content: String,
    pub expires_on: Option<String>,
}

impl ProactiveMemorySummary {
    pub(crate) fn due_on(&self, day: &str) -> bool {
        self.expires_on.as_deref().map_or_else(
            || self.kind == 1 && self.content.contains(day),
            |date| date == day,
        )
    }
}

#[derive(Debug, Clone)]
pub(crate) struct StoredChatTurn {
    pub is_user: bool,
    pub content: String,
    pub sent_at_ms: i64,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct RoleProactiveContext {
    pub impression: String,
    pub dream_topics: Vec<String>,
    pub memories: Vec<ProactiveMemorySummary>,
    pub recent_states: Vec<String>,
    pub continuity: crate::memory::continuity::Continuity,
    pub conversation_id: Option<String>,
    /// Absolute start of the visible tail, before any pending inbox turns.
    pub recent_start: u32,
    pub recent_turns: Vec<StoredChatTurn>,
}

impl RoleProactiveContext {
    pub(crate) fn memory_lines(&self, limit: usize) -> String {
        self.memories
            .iter()
            .take(limit)
            .map(|m| match &m.expires_on {
                Some(date) => format!("- [{date}到期] {}", m.content),
                None => format!("- {}", m.content),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

// Only one channel may offer an event while a reply is being generated. A crash or
// interrupted draft releases the reservation on timeout. Delivery consumes it.
const CHECKIN_LEASE_MS: i64 = 15 * 60_000;

pub(crate) struct EventCheckin {
    store: Store,
    row: i64,
    lease: i64,
    pub content: String,
    pub date: String,
    parked: bool,
}

const EVENT_WORDS: &[&[&str]] = &[
    &[
        "考试",
        "考得",
        "考完",
        "考场",
        "测验",
        "exam",
        "test result",
    ],
    &["面试", "面谈", "interview"],
    &[
        "看病",
        "复诊",
        "医院",
        "就诊",
        "检查结果",
        "doctor",
        "appointment",
    ],
    &["约会", "相亲", "date night"],
    &["答辩", "答辩会", "defense"],
    &["比赛", "决赛", "赛场", "match", "tournament"],
    &["手术", "术后", "surgery"],
];

impl EventCheckin {
    pub(crate) fn prompt(&self) -> serde_json::Value {
        serde_json::json!([{"date": self.date, "event": self.content}])
    }

    // Stage a witness from the actual bubble so only its delivery consumes the lease.
    pub(crate) fn prepare_delivery(
        &mut self,
        bubbles: &[String],
        flagged: bool,
    ) -> DbResult<Option<String>> {
        if let Some(line) = self.delivery_line(bubbles, flagged) {
            self.parked = self.store.write_with(|tx| self.stage_delivery(tx, line))?;
            if self.parked {
                return Ok(Some(line.to_owned()));
            }
        }
        Ok(None)
    }

    pub(crate) fn delivery_line<'a>(&self, bubbles: &'a [String], flagged: bool) -> Option<&'a str> {
        let content = self.content.to_lowercase();
        let keywords = Keywords::new([self.content.clone()]);
        let matched = bubbles.iter().rev().find(|line| {
            let text = line.to_lowercase();
            EVENT_WORDS.iter().any(|group| {
                group.iter().any(|w| content.contains(w)) && group.iter().any(|w| text.contains(w))
            }) || (!text.is_empty() && text.contains(content.trim()))
                || keywords.grade(line, true).relevance >= 1.2
        });
        matched
            .or_else(|| bubbles.last().filter(|_| flagged))
            .map(|line| line.trim())
            .filter(|line| !line.is_empty())
    }

    pub(crate) fn stage_delivery(&self, conn: &rusqlite::Connection, line: &str) -> DbResult<bool> {
        Ok(conn.execute(
            &format!("UPDATE memories AS m SET checkin_delivery=?3 WHERE row_id=?1 AND checkin_lease_ms=?2
                AND retired=0 AND archived=0 AND followed_up_at_ms IS NULL AND {}", current_state("?4")),
            params![self.row, self.lease, line, i64::MAX],
        )? == 1)
    }
}

impl Drop for EventCheckin {
    fn drop(&mut self) {
        if !self.parked {
            let _ = self.store.write_with(|tx| Ok(tx.execute(
                "UPDATE memories SET checkin_lease_ms=NULL, checkin_delivery=NULL WHERE row_id=?1 AND checkin_lease_ms=?2",
                params![self.row, self.lease],
            )?));
        }
    }
}

// Unlabelled legacy events are eligible too, but not superseded plans,
// boundaries, or updates made after the turn being processed.
const CHECKIN_CANDIDATE: &str = "m.card_id=?1 AND m.kind IN (0,1) AND m.source_scope='dm'
    AND m.retired=0 AND m.archived=0 AND m.source_at_ms<?3
    AND m.expires_on IS NOT NULL AND coalesce(m.event_on,m.expires_on) BETWEEN date(?2,'-3 days') AND date(?2,'-1 day')
    AND NOT EXISTS (SELECT 1 FROM note_context c WHERE c.card_id=m.card_id AND c.note_id=m.note_id
        AND c.phase IN ('closed','boundary','bond','review'))";

impl Store {
    pub(crate) fn reserve_event_checkin(
        &self,
        card: &str,
        today: &str,
        now: i64,
    ) -> DbResult<Option<EventCheckin>> {
        self.write_with(|tx| {
            tx.execute("UPDATE memories SET followed_up_at_ms=?3,checkin_lease_ms=NULL,checkin_delivery=NULL
                WHERE card_id=?1 AND source_scope='dm' AND expires_on IS NOT NULL AND coalesce(event_on,expires_on)<date(?2,'-3 days') AND followed_up_at_ms IS NULL
                AND retired=0 AND archived=0", params![card,today,now])?;
            let current = current_state("?3");
            let mut query = tx.prepare_cached(&format!("SELECT m.row_id,m.content,coalesce(m.event_on,m.expires_on),m.importance,m.pinned FROM memories m
                WHERE {CHECKIN_CANDIDATE} AND {current} AND followed_up_at_ms IS NULL
                AND (checkin_lease_ms IS NULL OR checkin_lease_ms<=?3)
                AND NOT EXISTS (SELECT 1 FROM memories twin WHERE twin.card_id=m.card_id AND twin.source_scope=m.source_scope
                    AND coalesce(twin.event_on,twin.expires_on)=coalesce(m.event_on,m.expires_on) AND twin.normalized=m.normalized AND twin.row_id<>m.row_id
                    AND twin.retired=0 AND twin.archived=0 AND (twin.followed_up_at_ms IS NOT NULL OR twin.checkin_lease_ms>?3))
                ORDER BY pinned DESC,importance DESC,coalesce(event_on,expires_on) DESC,row_id DESC"))?;
            let mut rows = query.query(params![card,today,now])?;
            while let Some(r) = rows.next()? {
                let content: String = r.get(1)?;
                let lower = content.to_lowercase();
                if r.get::<_,i64>(3)? < 4 && !r.get::<_,bool>(4)? &&
                    !EVENT_WORDS.iter().flat_map(|group| group.iter()).any(|w| lower.contains(w)) { continue; }
                let row: i64 = r.get(0)?;
                let date = r.get(2)?;
                let lease = now + CHECKIN_LEASE_MS;
                tx.execute("UPDATE memories SET checkin_lease_ms=?2,checkin_delivery=NULL WHERE row_id=?1",
                    params![row,lease])?;
                return Ok(Some(EventCheckin { store:self.clone(), row, lease, content, date, parked:false }));
            }
            Ok(None)
        })
    }

    pub(crate) fn confirm_reserved_checkin(
        conn: &rusqlite::Connection,
        card: &str,
        text: &str,
        at: i64,
    ) -> DbResult<usize> {
        Ok(conn.execute("UPDATE memories SET followed_up_at_ms=?3,checkin_lease_ms=NULL,checkin_delivery=NULL
            WHERE card_id=?1 AND source_scope='dm' AND checkin_delivery=?2 AND checkin_lease_ms<=?4 AND followed_up_at_ms IS NULL AND retired=0 AND archived=0",
            params![card,text.trim(),at,at.saturating_add(CHECKIN_LEASE_MS)])?)
    }

    pub(crate) fn record_checkin_delivery(
        conn: &rusqlite::Connection,
        card: &str,
        text: &str,
        at: i64,
        day: &str,
    ) -> DbResult<()> {
        if Self::confirm_reserved_checkin(conn, card, text, at)? == 0 {
            // A role can bring up a known event on its own during an ongoing
            // conversation, before either channel offers it as a check-in.
            let lower = text.to_lowercase();
            let groups: Vec<_> = EVENT_WORDS
                .iter()
                .filter(|group| group.iter().any(|w| lower.contains(w)))
                .collect();
            if !groups.is_empty() {
                let current = current_state("?3");
                let mut stmt = conn.prepare_cached(&format!(
                    "SELECT m.row_id,m.content FROM memories m WHERE {CHECKIN_CANDIDATE} AND {current}"
                ))?;
                let mut rows = stmt.query(params![card, day, at])?;
                let mut event_id = None;
                while let Some(row) = rows.next()? {
                    let content: String = row.get(1)?;
                    if groups
                        .iter()
                        .any(|group| group.iter().any(|w| content.to_lowercase().contains(w)))
                    {
                        if event_id.is_some() {
                            return Ok(());
                        } // Ambiguous unmarked reference.
                        event_id = Some(row.get::<_, i64>(0)?);
                    }
                }
                if let Some(id) = event_id {
                    conn.execute("UPDATE memories SET followed_up_at_ms=?2,checkin_lease_ms=NULL,checkin_delivery=NULL
                        WHERE row_id=?1 AND followed_up_at_ms IS NULL", params![id,at])?;
                }
            }
        }
        Ok(())
    }

    /// Lightweight Stage-1 check: tests whether any active commitment is due
    /// today without loading impressions, continuity, topics, or chat turns.
    pub(crate) fn has_due_commitment_fast(
        &self,
        card_id: &str,
        today: &str,
        before_ms: i64,
    ) -> DbResult<bool> {
        let conn = self.connect(None)?;
        let active: Option<i64> = conn
            .prepare_cached(
                "SELECT cleared_at_ms FROM role_memory WHERE card_id=?1 AND deleted=0",
            )?
            .query_row([card_id], |row| row.get(0))
            .optional()?;
        if active.is_none() {
            return Ok(false);
        }
        let use_mat = crate::memory::pipeline::can_use_materialized_current(&conn, card_id, before_ms)?;
        let cur = if use_mat {
            "m.is_current=1".to_owned()
        } else {
            current_state("?3")
        };
        let sql = format!(
            "SELECT EXISTS(
                SELECT 1 FROM memories m
                WHERE m.card_id=?1 AND m.kind IN (0,1) AND m.retired=0 AND m.archived=0
                  AND m.source_scope='dm' AND m.note_id NOT LIKE 'import:%'
                  AND m.source_at_ms<?3 AND m.followed_up_at_ms IS NULL AND {cur}
                  AND NOT EXISTS(SELECT 1 FROM note_context c WHERE c.card_id=m.card_id AND c.note_id=m.note_id
                      AND (c.phase IN ('closed','boundary','bond') OR (c.phase='open' AND coalesce(m.event_on,m.expires_on) IS NULL)))
                  AND (coalesce(m.event_on, m.expires_on)=?2
                       OR (m.expires_on IS NULL AND m.event_on IS NULL AND m.kind=1 AND instr(m.content, ?2)>0))
            )"
        );
        Ok(conn.query_row(&sql, params![card_id, today, before_ms], |r| r.get(0))?)
    }

    pub(crate) fn role_context_for_proactive(
        &self,
        card_id: &str,
        today: &str,
        before_ms: i64,
        max_turns: usize,
    ) -> DbResult<RoleProactiveContext> {
        let mut conn = self.connect(None)?;
        let tx = conn.transaction()?;
        let mut out = RoleProactiveContext::default();
        let cutoff: Option<i64> = tx.query_row(
            "SELECT cleared_at_ms FROM role_memory WHERE card_id=?1 AND deleted=0",
            [card_id], |row| row.get(0),
        ).optional()?;
        let Some(cutoff) = cutoff else { return Ok(out) };
        let activity = super::Activity::read(&tx, card_id, today)?;
        out.continuity =
            crate::memory::continuity::current(&tx, card_id, today, before_ms, &activity)?;
        out.impression = super::records::impression(&tx, card_id, today, &activity)?;
        out.dream_topics = crate::memory::consolidation::load_topic_directory_lines(
            &tx, card_id, today, cutoff, before_ms,
        )?;
        let current = current_state("?3");
        {
            let mut stmt = tx.prepare_cached(&format!(
                "SELECT {},coalesce(event_on,expires_on) AS event_date FROM memories m WHERE card_id=?1 AND m.kind IN (0,1) AND retired=0 AND archived=0
                 AND m.source_scope='dm' AND m.note_id NOT LIKE 'import:%' AND m.source_at_ms<?3 AND m.followed_up_at_ms IS NULL AND {current}
                 AND NOT EXISTS(SELECT 1 FROM note_context c WHERE c.card_id=m.card_id AND c.note_id=m.note_id
                    AND (c.phase IN ('closed','boundary','bond') OR (c.phase='open' AND coalesce(m.event_on,m.expires_on) IS NULL)))
                 AND (expires_on IS NULL OR expires_on>=?2)
                 ORDER BY CASE WHEN coalesce(event_on,expires_on)=?2 THEN 0 ELSE 1 END,pinned DESC,
                 importance+emotion DESC,updated_at_ms DESC", super::ROW_FIELDS))?;
            for row in stmt.query_map(params![card_id, today, before_ms], |r| {
                Ok((super::Memory::read(r)?, r.get("event_date")?))
            })? {
                let (memory, event_date) = row?;
                if memory.state(&activity).phase() == crate::memory::lifecycle::Phase::Dormant {
                    continue;
                }
                out.memories.push(ProactiveMemorySummary {
                    kind: memory.kind,
                    content: memory.wire_text(),
                    expires_on: event_date,
                });
                if out.memories.len() == 18 {
                    break;
                }
            }
        }
        out.recent_states = super::recent_states(&tx, card_id, None, before_ms)?.into_iter().map(|s| s.text).collect();
            let conv_id: Option<String> = tx
                .prepare_cached(
                    "SELECT conversation_id FROM conversations
                     WHERE card_id=?1 AND deleted=0
                     ORDER BY changed_at_ms DESC LIMIT 1",
                )?
                .query_row([card_id], |r| r.get(0))
                .optional()?;
            out.conversation_id = conv_id;

            if let Some(cid) = &out.conversation_id {
                let mut stmt = tx.prepare_cached(
                    "SELECT is_user, content, sent_at_ms, sticker.sha256, m.position
                     FROM chat_messages m
                     LEFT JOIN sticker_history_media sticker USING(conversation_id,message_id)
                     WHERE m.conversation_id=?1 AND recalled=0 AND (?3=0 OR sent_at_ms>?3) AND sent_at_ms<=?4
                     AND NOT EXISTS(SELECT 1 FROM hidden_memory_sources h WHERE h.conversation_id=m.conversation_id AND h.message_id=m.message_id)
                     ORDER BY position DESC LIMIT ?2",
                )?;
                let mut turns = stmt
                    .query_map(params![cid, max_turns as i64,cutoff,before_ms], |r| {
                        Ok((StoredChatTurn {
                            is_user: r.get(0)?,
                            content: r.get(1)?,
                            sent_at_ms: r.get(2)?,
                        }, r.get::<_, Option<String>>(3)?, r.get::<_, u32>(4)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                // Hidden or recalled rows create gaps. A count cannot give the start.
                out.recent_start = turns.last().map_or(0, |t| t.2);
                turns.reverse();
                for (mut turn, hash, _) in turns {
                    if let Some(hash) = hash {
                        if !turn.content.is_empty() {
                            turn.content.push('\n');
                        }
                        let description = crate::stickers::description(&tx, &hash)?;
                        turn.content.push_str(&crate::stickers::caption(description.as_deref()));
                    }
                    out.recent_turns.push(turn);
                }
            }
            Ok(out)
    }
}
