use rusqlite::{params, OptionalExtension};

use super::{DbResult, Store};

#[derive(Debug, Clone)]
pub(crate) struct ProactiveMemorySummary {
    pub kind: u8,
    pub content: String,
    pub expires_on: Option<String>,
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
    pub memories: Vec<ProactiveMemorySummary>,
    pub recent_states: Vec<String>,
    pub conversation_id: Option<String>,
    pub recent_turns: Vec<StoredChatTurn>,
}

impl Store {
    pub(crate) fn role_context_for_proactive(
        &self,
        card_id: &str,
        today: &str,
        before_ms: i64,
        max_turns: usize,
    ) -> DbResult<RoleProactiveContext> {
        self.read_with(|conn| {
            let mut out = RoleProactiveContext::default();
            let impression: Option<(String, bool)> = conn
                .prepare_cached(
                    "SELECT impression, deleted FROM role_memory WHERE card_id=?1",
                )?
                .query_row([card_id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            if let Some((imp, deleted)) = impression {
                if deleted {
                    return Ok(out);
                }
                out.impression = imp;
            }

            {
                let mut stmt = conn.prepare_cached(
                    "SELECT kind, content, expires_on
                     FROM memories
                     WHERE card_id=?1 AND retired=0 AND archived=0
                       AND (expires_on IS NULL OR expires_on>=?2)
                     ORDER BY
                       CASE WHEN expires_on=?2 THEN 0 ELSE 1 END ASC,
                       pinned DESC,
                       (importance + emotion) DESC,
                       updated_at_ms DESC
                     LIMIT 18",
                )?;
                let rows = stmt.query_map(params![card_id, today], |r| {
                    Ok(ProactiveMemorySummary {
                        kind: r.get(0)?,
                        content: r.get(1)?,
                        expires_on: r.get(2)?,
                    })
                })?;
                for row in rows {
                    out.memories.push(row?);
                }
            }

            {
                let mut stmt = conn.prepare_cached(
                    "SELECT content FROM recent_states
                     WHERE card_id=?1 AND expires_at_ms>?2
                     ORDER BY expires_at_ms DESC LIMIT 4",
                )?;
                let rows = stmt.query_map(params![card_id, before_ms], |r| r.get::<_, String>(0))?;
                for row in rows {
                    out.recent_states.push(row?);
                }
            }

            let conv_id: Option<String> = conn
                .prepare_cached(
                    "SELECT conversation_id FROM conversations
                     WHERE card_id=?1 AND deleted=0
                     ORDER BY changed_at_ms DESC LIMIT 1",
                )?
                .query_row([card_id], |r| r.get(0))
                .optional()?;
            out.conversation_id = conv_id.clone();

            if let Some(cid) = conv_id {
                let mut stmt = conn.prepare_cached(
                    "SELECT is_user, content, sent_at_ms
                     FROM chat_messages
                     WHERE conversation_id=?1 AND recalled=0
                     ORDER BY position DESC LIMIT ?2",
                )?;
                let mut turns = stmt
                    .query_map(params![cid, max_turns as i64], |r| {
                        Ok(StoredChatTurn {
                            is_user: r.get(0)?,
                            content: r.get(1)?,
                            sent_at_ms: r.get(2)?,
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                turns.reverse();
                out.recent_turns = turns;
            }
            Ok(out)
        })
    }
}
