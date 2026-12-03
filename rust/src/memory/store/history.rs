use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, Connection, OptionalExtension};

use crate::api::character_memory::{
    MemoryCheckpointDto, MemoryHistoryMessageDto, RecentMemoryBackgroundDto,
};

use super::{dirty_role, index_terms, touch_vault, utc_day, valid_day, DbResult, Store};
use crate::memory::evidence::{ambiguous_referent, proofs};
use crate::memory::model::{Message, Thread};

pub(super) struct History {
    pub card_id: String,
    pub revision: i64,
    pub deleted: bool,
    pub indexed: u32,
    pub timed: u32,
    pub last_id: String,
    pub last_at: i64,
    pub last_is_user: bool,
    pub ready: u32,
    pub retained: u32,
    pub observed: u32,
    pub rolling: String,
    pub changed: i64,
}

impl History {
    fn checkpoint(self) -> MemoryCheckpointDto {
        MemoryCheckpointDto {
            indexed_count: self.indexed,
            timed_count: self.timed,
            last_message_id: self.last_id,
            last_sent_at_ms: self.last_at,
            last_is_user: self.last_is_user,
            history_version: self.revision,
            retained_start: self.retained,
        }
    }
}

pub(super) fn history(connection: &Connection, conversation: &str) -> DbResult<Option<History>> {
    Ok(connection.query_row(
        "SELECT c.card_id,c.history_version,c.deleted,c.indexed_count,c.last_message_id,c.ready_count,c.retained_start,c.rolling_summary,c.changed_at_ms,
                coalesce(m.sent_at_ms,0),coalesce(m.is_user,0),c.timed_count,c.observed_count
         FROM conversations c LEFT JOIN chat_messages m ON m.conversation_id=c.conversation_id AND m.position=c.indexed_count-1
         WHERE c.conversation_id=?1", [conversation], |row| Ok(History {
            card_id: row.get(0)?, revision: row.get(1)?, deleted: row.get(2)?, indexed: row.get(3)?,
            last_id: row.get(4)?, ready: row.get(5)?, retained: row.get(6)?, rolling: row.get(7)?, changed: row.get(8)?, last_at: row.get(9)?, last_is_user: row.get(10)?, timed: row.get(11)?, observed: row.get(12)?,
        }),
    ).optional()?)
}

impl Store {
    pub(crate) fn checkpoint(
        &self,
        conversation: &str,
        card: &str,
    ) -> DbResult<MemoryCheckpointDto> {
        let value = history(&*self.connect()?, conversation)?;
        Ok(value
            .filter(|value| value.card_id == card && !value.deleted)
            .map(History::checkpoint)
            .unwrap_or_default())
    }

    pub(crate) fn sync_history(
        &self,
        request: crate::api::character_memory::MemoryHistorySyncDto,
        at: i64,
    ) -> DbResult<Option<MemoryCheckpointDto>> {
        let crate::api::character_memory::MemoryHistorySyncDto {
            conversation_id,
            card_id,
            expected_count,
            expected_last_id,
            expected_history_version,
            reset,
            messages,
            expected_timed_count,
            local_minutes,
        } = request;
        let conversation = &conversation_id;
        let card = &card_id;
        if conversation.is_empty() || conversation.len() > 128 || messages.len() > 128
            || local_minutes.len() > 128 || local_minutes.iter().flatten().any(|minute| *minute >= 1440)
            || reset && !local_minutes.is_empty()
        {
            return Err("聊天索引批次无效".into());
        }
        let rows = messages
            .into_iter()
            .map(IndexedMessage::new)
            .collect::<DbResult<Vec<_>>>()?;
        self.ensure_role(card)?;
        self.write(None, |tx| {
            let Some(mut old) = establish_history(tx, conversation, card)? else { return Ok(None) };
            if old.deleted || old.card_id != *card || old.indexed != expected_count || old.last_id != expected_last_id || old.revision != expected_history_version {
                return Ok(None);
            }
            let mut timing_updated = false;
            if !local_minutes.is_empty() {
                let end = expected_timed_count.saturating_add(local_minutes.len() as u32);
                if old.timed != expected_timed_count || end > old.indexed {
                    return Ok(None);
                }
                let mut update = tx.prepare_cached(
                    "UPDATE chat_messages SET local_minute=?3 WHERE conversation_id=?1 AND position=?2
                      AND local_date<>'' AND sent_at_ms>0 AND local_minute IS NULL",
                )?;
                for (position, minute) in (old.timed..end).zip(local_minutes) {
                    if let Some(minute) = minute {
                        update.execute(params![conversation, position, minute])?;
                    }
                }
                old.timed = end;
                timing_updated = true;
            }
            if reset {
                tx.execute("DELETE FROM chat_messages WHERE conversation_id=?1", [conversation])?;
                let invalidated = tx.execute("UPDATE observations SET state='superseded',updated_at_ms=?3
                    WHERE card_id=?1 AND source_conversation=?2 AND state='active'", params![card,conversation,at])?;
                if invalidated != 0 { dirty_role(tx, card, at, invalidated as u32, true)?; }
                old.indexed = 0;
                old.timed = 0;
                old.last_id.clear();
                old.last_at = 0;
                old.last_is_user = false;
                old.ready = 0;
                old.retained = 0;
                old.observed = 0;
                old.rolling = "[]".to_owned();
                old.revision += 1;
            }
            let mut preceding_user = old.indexed > 0 && tx.query_row(
                "SELECT is_user FROM chat_messages WHERE conversation_id=?1 AND position=?2",
                params![conversation,old.indexed.saturating_sub(1)], |row| row.get::<_, bool>(0),
            )?;
            let cutoff: i64 = tx.query_row("SELECT cleared_at_ms FROM role_memory WHERE card_id=?1", [card], |row| row.get(0))?;
            let mut days = BTreeSet::new();
            {
                let mut insert = tx.prepare_cached(
                    "INSERT INTO chat_messages(conversation_id,position,message_id,is_user,starts_turn,content,
                        image_count,recalled,sent_at_ms,local_date,searchable,terms,expires_on,local_minute)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
                )?;
                for row in &rows {
                    let message = &row.message;
                    insert.execute(params![conversation,old.indexed,message.id,message.is_user,
                        message.is_user && !preceding_user,message.content,message.images,message.recalled,message.sent_at_ms,
                        message.local_date,row.searchable,row.terms,row.expiration,message.local_minute])?;
                    if message.is_user && !message.recalled && (cutoff == 0 || message.sent_at_ms > cutoff) {
                        if message.local_date.is_empty() {
                            days.extend(utc_day(message.sent_at_ms).map(Cow::Owned));
                        } else {
                            days.insert(Cow::Borrowed(message.local_date.as_str()));
                        }
                    }
                    if old.timed == old.indexed { old.timed += 1; }
                    old.indexed += 1;
                    if !message.is_user && !message.recalled { old.ready = old.indexed; }
                    old.last_id.clone_from(&message.id);
                    old.last_at = message.sent_at_ms;
                    old.last_is_user = message.is_user;
                    preceding_user = message.is_user;
                }
            }
            if !days.is_empty() {
                let mut insert = tx.prepare_cached("INSERT OR IGNORE INTO memory_activity_days(card_id,local_date) VALUES(?1,?2)")?;
                let mut changed = 0;
                for day in days {
                    changed += insert.execute(params![card,day.as_ref()])?;
                }
                if changed != 0 { touch_vault(tx, card, at)?; }
            }
            if reset || old.indexed != expected_count {
                tx.execute("UPDATE conversations SET indexed_count=?2,last_message_id=?3,ready_count=?4,
                    retained_start=?5,rolling_summary=?6,history_version=?7,changed_at_ms=?8,timed_count=?9,observed_count=?10 WHERE conversation_id=?1",
                    params![conversation,old.indexed,old.last_id,old.ready,old.retained,old.rolling,old.revision,at,old.timed,old.observed])?;
            } else if timing_updated {
                tx.execute("UPDATE conversations SET timed_count=?2 WHERE conversation_id=?1", params![conversation,old.timed])?;
            }
            Ok(Some(old.checkpoint()))
        })
    }

    pub(crate) fn reconcile_conversations(&self, present: &[String]) -> DbResult<()> {
        let present = serde_json::to_string(present)?;
        self.write(None, |tx| {
            let missing = "SELECT conversation_id FROM conversations WHERE deleted=0
                           AND conversation_id NOT IN (SELECT value FROM json_each(?1))";
            tx.execute(&format!("DELETE FROM chat_messages WHERE conversation_id IN ({missing})"), [&present])?;
            tx.execute(&format!("UPDATE conversations SET deleted=1,rolling_summary='[]',history_version=history_version+1,
                indexed_count=0,timed_count=0,last_message_id='',ready_count=0,retained_start=0,observed_count=0 WHERE conversation_id IN ({missing})"), [&present])?;
            Ok(())
        })
    }

    pub(crate) fn delete_conversation(&self, conversation: &str, card: &str) -> DbResult<()> {
        self.ensure_role(card)?;
        self.write(None, |tx| {
            if let Some(old) = establish_history(tx, conversation, card)? {
                if old.card_id == card && !old.deleted {
                    tx.execute("DELETE FROM chat_messages WHERE conversation_id=?1", [conversation])?;
                    tx.execute("UPDATE conversations SET deleted=1,rolling_summary='[]', history_version=history_version+1,
                        indexed_count=0,timed_count=0,last_message_id='',ready_count=0,retained_start=0,observed_count=0 WHERE conversation_id=?1", [conversation])?;
                }
            }
            Ok(())
        })
    }

    pub(crate) fn remove_background(
        &self,
        card: &str,
        conversation: &str,
        id: &str,
        at: i64,
    ) -> DbResult<()> {
        self.write(None, |tx| {
            let Some(old) = history(tx, conversation)?.filter(|old| old.card_id == card && !old.deleted) else {
                return Err("这段语境已变更".into());
            };
            let mut threads: Vec<Thread> = serde_json::from_str(&old.rolling)?;
            let index = threads.iter().position(|thread| background_id(thread) == id)
                .ok_or("这段语境已变更")?;
            threads.remove(index);
            // Invalidate a pending Observer or history reset using the removed paragraph.
            tx.execute("UPDATE conversations SET rolling_summary=?2,history_version=history_version+1 WHERE conversation_id=?1",
                       params![conversation,serde_json::to_string(&threads)?])?;
            touch_vault(tx, card, at)
        })
    }
}

fn establish_history(tx: &Connection, conversation: &str, card: &str) -> DbResult<Option<History>> {
    tx.execute(
        "INSERT OR IGNORE INTO conversations(conversation_id,card_id)
        SELECT ?1,?2 WHERE EXISTS (SELECT 1 FROM role_memory WHERE card_id=?2 AND deleted=0)",
        params![conversation, card],
    )?;
    history(tx, conversation)
}

struct IndexedMessage {
    message: MemoryHistoryMessageDto,
    searchable: String,
    terms: String,
    expiration: Option<String>,
}

impl IndexedMessage {
    fn new(message: MemoryHistoryMessageDto) -> DbResult<Self> {
        if message.id.is_empty() || message.id.len() > 128 || message.sent_at_ms < 0
            || message.local_minute.is_some_and(|minute| minute >= 1440 || message.local_date.is_empty())
        {
            return Err("聊天索引消息无效".into());
        }
        if !message.local_date.is_empty() {
            valid_day(&message.local_date)?;
        }
        let usable = if message.is_user && !message.recalled {
            proofs(&message.content, &message.local_date)
                .into_iter()
                .filter(|proof| !ambiguous_referent(&proof.text))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let searchable = usable
            .iter()
            .map(|proof| proof.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let terms = index_terms(&searchable);
        // An expired fragment invalidates a mixed fallback excerpt as a whole.
        let expiration = usable
            .into_iter()
            .filter_map(|proof| proof.expires_on)
            .min();
        Ok(Self {
            message,
            searchable,
            terms,
            expiration,
        })
    }
}

pub(super) fn block_messages(
    conn: &Connection,
    conversation: &str,
    start: u32,
    end: u32,
) -> DbResult<Vec<Message>> {
    let mut query = conn.prepare_cached(
        "SELECT m.message_id,m.is_user,substr(m.content,1,5000),m.image_count,
            m.recalled OR EXISTS(SELECT 1 FROM observations o WHERE o.card_id=c.card_id
                AND o.source_conversation=m.conversation_id AND o.source_message=m.message_id AND o.manually_archived=1)
            OR EXISTS(SELECT 1 FROM repeated_evidence e JOIN observations o USING(card_id,note_id)
                WHERE e.card_id=c.card_id AND e.conversation_id=m.conversation_id
                  AND e.message_id=m.message_id AND o.manually_archived=1),
            m.sent_at_ms,m.local_date
         FROM chat_messages m JOIN conversations c USING(conversation_id)
         WHERE m.conversation_id=?1 AND m.position>=?2 AND m.position<?3 ORDER BY m.position",
    )?;
    let messages = query
        .query_map(params![conversation, start, end], |row| {
            Ok(Message {
                id: row.get(0)?,
                is_user: row.get(1)?,
                content: row.get(2)?,
                images: row.get(3)?,
                recalled: row.get(4)?,
                sent_at_ms: row.get(5)?,
                local_date: row.get(6)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(messages)
}

pub(super) fn usable_threads(
    conn: &Connection,
    conversation: &str,
    card: &str,
    serialized: &str,
    today: &str,
    hidden_before: u32,
) -> DbResult<Vec<Thread>> {
    let mut threads: Vec<Thread> = serde_json::from_str(serialized)?;
    threads.retain(|thread| !thread.message_ids.is_empty()
        && thread.expires_on.as_deref().is_none_or(|expiry| expiry >= today));
    if threads.is_empty() {
        return Ok(threads);
    }
    let ids: BTreeSet<_> = threads.iter().flat_map(|thread| &thread.message_ids).collect();
    let mut query = conn.prepare_cached(
        "SELECT m.message_id,m.is_user FROM json_each(?4) ids
         JOIN chat_messages m ON m.conversation_id=?1 AND m.message_id=ids.value
         WHERE m.recalled=0 AND m.position<?3
           AND NOT EXISTS(SELECT 1 FROM observations o WHERE o.card_id=?2 AND
               o.source_conversation=?1 AND o.source_message=m.message_id
               AND (o.state='superseded' OR o.manually_archived=1))
           AND NOT EXISTS(SELECT 1 FROM repeated_evidence e JOIN observations o USING(card_id,note_id)
               WHERE e.card_id=?2 AND e.conversation_id=?1 AND e.message_id=m.message_id
               AND (o.state='superseded' OR o.manually_archived=1))",
    )?;
    let known: BTreeMap<String, bool> = query
        .query_map(params![conversation, card, hidden_before, serde_json::to_string(&ids)?], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<Result<_, _>>()?;
    threads.retain_mut(|thread| {
        thread.narrative = thread.message_ids.iter().any(|id| known.get(id) == Some(&false));
        thread.message_ids.iter().all(|id| known.contains_key(id))
    });
    Ok(threads)
}

fn background_id(thread: &Thread) -> String {
    use ring::digest::{Context, SHA256};
    let mut hash = Context::new(&SHA256);
    for field in std::iter::once(thread.text.as_str())
        .chain(std::iter::once(
            thread.expires_on.as_deref().unwrap_or_default(),
        ))
        .chain(thread.message_ids.iter().map(String::as_str))
    {
        hash.update(&(field.len() as u64).to_le_bytes());
        hash.update(field.as_bytes());
    }
    hash.finish()
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(super) fn recent_background(
    conn: &Connection,
    card: &str,
    today: &str,
) -> DbResult<Vec<RecentMemoryBackgroundDto>> {
    let mut query = conn.prepare_cached("SELECT conversation_id,rolling_summary,retained_start FROM conversations
        WHERE card_id=?1 AND deleted=0 AND rolling_summary<>'[]' ORDER BY changed_at_ms DESC,conversation_id")?;
    let mut rows = query.query([card])?;
    let mut background = Vec::new();
    while let Some(row) = rows.next()? {
        let conversation = row.get_ref(0)?.as_str()?;
        for thread in usable_threads(
            conn,
            conversation,
            card,
            row.get_ref(1)?.as_str()?,
            today,
            row.get(2)?,
        )? {
            background.push(RecentMemoryBackgroundDto {
                conversation_id: conversation.to_owned(),
                id: background_id(&thread),
                text: thread.text,
            });
        }
    }
    Ok(background)
}
