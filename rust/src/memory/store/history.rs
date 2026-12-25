use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, Connection, OptionalExtension};

use crate::api::character_memory::{
    MemoryCheckpointDto, MemoryHistoryMessageDto, MemoryHistorySyncDto, RecentMemoryBackgroundDto,
};
use crate::memory::calendar::utc_day;
use crate::memory::commands::ForgetTarget;
use crate::memory::input::{
    ambiguous, meta, scene_direction, sentences, signal, statements, Signal, MAX_NOTE, MOMENT_LIFETIME,
};
use crate::memory::observer::{Message, Thread};
use crate::memory::terms::{index, index_raw_message};

use super::{changed, touch, valid_day, DbResult, Store};

#[derive(Debug)]
pub(in crate::memory) struct History {
    pub card: String,
    pub version: i64,
    pub deleted: bool,
    pub indexed: u32,
    pub recalled: u32,
    pub timed: u32,
    pub last_id: String,
    pub last_at: i64,
    pub last_user: bool,
    pub ready: u32,
    pub retained: u32,
    pub observed: u32,
    pub summary: String,
    pub changed_at: i64,
}

impl History {
    fn checkpoint(self) -> MemoryCheckpointDto {
        MemoryCheckpointDto {
            indexed_count: self.indexed,
            recalled_count: self.recalled,
            timed_count: self.timed,
            last_message_id: self.last_id,
            last_sent_at_ms: self.last_at,
            last_is_user: self.last_user,
            history_version: self.version,
            retained_start: self.retained,
        }
    }
}

pub(in crate::memory) fn history(conn: &Connection, id: &str) -> DbResult<Option<History>> {
    Ok(conn.prepare_cached("SELECT c.card_id,c.history_version,c.deleted,c.indexed_count,c.timed_count,
        c.last_message_id,coalesce(m.sent_at_ms,0),coalesce(m.is_user,0),c.ready_count,
        c.retained_start,c.observed_count,c.rolling_summary,c.changed_at_ms,
        (SELECT count(*) FROM chat_messages r WHERE r.conversation_id=c.conversation_id AND r.recalled=1)
        FROM conversations c LEFT JOIN chat_messages m
        ON m.conversation_id=c.conversation_id AND m.position=c.indexed_count-1 WHERE c.conversation_id=?1")?
        .query_row([id], |row| Ok(History {
            card:row.get(0)?,version:row.get(1)?,deleted:row.get(2)?,indexed:row.get(3)?,timed:row.get(4)?,
            last_id:row.get(5)?,last_at:row.get(6)?,last_user:row.get(7)?,ready:row.get(8)?,retained:row.get(9)?,
            observed:row.get(10)?,summary:row.get(11)?,changed_at:row.get(12)?,recalled:row.get(13)?,
        })).optional()?)
}

pub(super) struct Indexed {
    pub words: String,
    pub terms: String,
    pub raw_terms: String,
    pub expires_on: Option<String>,
    moment: Option<String>,
}

pub(super) fn index_message(text: &str, local_date: &str, authorized: bool) -> Indexed {
    let raw_terms = index_raw_message(text);
    let text = crate::stickers::without_captions(text);
    let mut raw = Vec::new();
    let mut anchored = Vec::new();
    let mut expiry = None;
    let mut moment = None;
    if authorized {
        for statement in statements(&text, local_date) {
            if statement.signal == Signal::Moment {
                moment = Some(statement.anchored.text.chars().take(MAX_NOTE).collect());
            } else if !ambiguous(statement.raw) {
                raw.push(statement.raw);
                anchored.push(statement.anchored.text);
                if let Some(end) = statement.anchored.expires_on {
                    if expiry.as_ref().is_none_or(|previous| end < *previous) {
                        expiry = Some(end);
                    }
                }
            }
        }
        // The user's direction can identify who played which part. Keep it as
        // a searchable quotation, never as evidence of the ensuing dialogue.
        if !meta(&text) {
            for line in sentences(&text).filter(|line| scene_direction(line) && line.chars().count() <= MAX_NOTE) {
                raw.push(line);
                anchored.push(line.to_owned());
            }
        }
    }
    Indexed {
        words: raw.join("\n"),
        terms: index(&anchored.iter().map(String::as_str).collect::<Vec<_>>()),
        raw_terms,
        expires_on: expiry,
        moment,
    }
}

impl Store {
    pub(crate) fn checkpoint(
        &self,
        conversation: &str,
        card: &str,
    ) -> DbResult<MemoryCheckpointDto> {
        Ok(match history(&*self.connect(None)?, conversation)? {
            Some(row) if row.card == card && !row.deleted => row.checkpoint(),
            Some(row) => MemoryCheckpointDto {
                history_version: row.version,
                ..MemoryCheckpointDto::default()
            },
            None => MemoryCheckpointDto::default(),
        })
    }

    pub(crate) fn sync_history(
        &self,
        incoming: MemoryHistorySyncDto,
        at: i64,
    ) -> DbResult<Option<MemoryCheckpointDto>> {
        let MemoryHistorySyncDto {
            conversation_id: conversation,
            card_id: card,
            expected_count,
            expected_last_id,
            expected_history_version,
            reset,
            messages,
            expected_timed_count,
            local_minutes,
        } = incoming;
        if conversation.is_empty()
            || conversation.len() > 128
            || messages.len() > 128
            || local_minutes.len() > 128
            || local_minutes.iter().flatten().any(|minute| *minute >= 1440)
            || reset && !local_minutes.is_empty()
        {
            return Err("聊天索引批次无效".into());
        }
        let indexed = messages
            .into_iter()
            .map(|message| {
                validate(&message)?;
                let prepared = index_message(
                    &message.content,
                    &message.local_date,
                    message.is_user && !message.recalled,
                );
                Ok((message, prepared))
            })
            .collect::<DbResult<Vec<_>>>()?;
        self.ensure_role(&card)?;
        self.write(None, |tx| {
            establish(tx, &conversation, &card)?;
            let Some(mut current) = history(tx, &conversation)? else { return Ok(None); };
            if current.version != expected_history_version {
                return Ok(None);
            }
            let reestablish = current.deleted || current.card != card;
            if reestablish {
                // A new owner receives an empty checkpoint carrying the old row's
                // version. Work queued before a delete or rebind cannot revive it.
                if (!reset && (expected_count != 0 || !expected_last_id.is_empty()))
                    || !local_minutes.is_empty() {
                    return Ok(None);
                }
                purge_history(tx, &conversation)?;
                tx.execute("UPDATE conversations SET card_id=?2,deleted=0,changed_at_ms=?3
                    WHERE conversation_id=?1", params![conversation,card,at])?;
                current = history(tx, &conversation)?.expect("reestablished conversation");
            } else if current.indexed != expected_count || current.last_id != expected_last_id {
                return Ok(None);
            }
            let old_timed = current.timed;
            if !local_minutes.is_empty() {
                let end = expected_timed_count.saturating_add(local_minutes.len() as u32);
                if expected_timed_count != current.timed || end > current.indexed { return Ok(None); }
                let mut update = tx.prepare_cached("UPDATE chat_messages SET local_minute=?3
                    WHERE conversation_id=?1 AND position=?2 AND sent_at_ms>0 AND local_date<>'' AND local_minute IS NULL")?;
                for (offset, minute) in (current.timed..end).zip(local_minutes) {
                    if let Some(minute) = minute { update.execute(params![conversation,offset,minute])?; }
                }
                current.timed = end;
            }
            let cutoff: i64 = tx.query_row("SELECT cleared_at_ms FROM role_memory WHERE card_id=?1", [&card], |row| row.get(0))?;
            if reset && !reestablish {
                retire_replaced_history(tx, &card, &conversation, at)?;
                purge_history(tx, &conversation)?;
                current = history(tx, &conversation)?.expect("reset conversation");
            }
            if current.indexed == 0 && indexed.is_empty() && current.timed == old_timed {
                return Ok(Some(current.checkpoint()));
            }
            let mut days = BTreeSet::new();
            let mut moments = 0;
            let mut prior_user = if current.indexed == 0 {
                false
            } else {
                tx.query_row("SELECT is_user FROM chat_messages WHERE conversation_id=?1 AND recalled=0
                    ORDER BY position DESC LIMIT 1", [&conversation], |row| row.get(0)).optional()?.unwrap_or(false)
            };
            let mut insert = tx.prepare_cached("INSERT INTO chat_messages(conversation_id,position,message_id,
                is_user,starts_turn,content,image_count,recalled,sent_at_ms,local_date,searchable,terms,raw_terms,expires_on,local_minute,reply_to_message_id,call_id)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)")?;
            let mut link_sticker = tx.prepare_cached(
                "INSERT INTO sticker_history_media(conversation_id,message_id,sha256) VALUES(?1,?2,?3)",
            )?;
            let mut add_state = tx.prepare_cached("INSERT INTO recent_states(card_id,conversation_id,message_id,content,expires_at_ms)
                VALUES(?1,?2,?3,?4,?5)")?;
            let mut link_explicit = tx.prepare_cached("INSERT OR IGNORE INTO memory_evidence(card_id,note_id,conversation_id,message_id)
                SELECT card_id,note_id,?3,?4 FROM memories WHERE card_id=?1 AND origin=2
                AND source_scope='dm' AND source_at_ms=?2 AND source_at_ms>0")?;
            let appended = !indexed.is_empty();
            for (message, data) in indexed {
                current.recalled += u32::from(message.recalled);
                let starts_turn = message.is_user && !message.recalled && !prior_user;
                let raw_terms = if message.recalled { "" } else { &data.raw_terms };
                let reply_to = message
                    .reply_to_message_id
                    .as_deref()
                    .filter(|_| !message.recalled);
                let call_id = message.call_id.as_deref().filter(|_| !message.recalled);
                insert.execute(params![conversation,current.indexed,message.id,message.is_user,starts_turn,if message.recalled { "" } else { &message.content },
                    message.images,message.recalled,message.sent_at_ms,message.local_date,data.words,data.terms,raw_terms,data.expires_on,message.local_minute,reply_to,call_id])?;
                if let Some(hash) = message.sticker_sha256.as_deref().filter(|_| !message.recalled) {
                    link_sticker.execute(params![conversation,message.id,hash])?;
                }
                if !message.is_user && !message.recalled && !message.content.is_empty() {
                    if !reset && message.sent_at_ms > cutoff && message.sent_at_ms >= at.saturating_sub(86_400_000) {
                        crate::memory::recall::delivered_access(tx, &card, &message.local_date, message.sent_at_ms, &message.content)?;
                    }
                    Store::record_checkin_delivery(tx, &card, &message.content, message.sent_at_ms, &message.local_date)?;
                }
                if message.is_user && !message.recalled && (cutoff == 0 || message.sent_at_ms > cutoff) {
                    link_explicit.execute(params![card,message.sent_at_ms,conversation,message.id])?;
                    if message.local_date.is_empty() {
                        days.extend(utc_day(message.sent_at_ms));
                    } else {
                        days.insert(message.local_date);
                    }
                    let expiry = message.sent_at_ms.saturating_add(MOMENT_LIFETIME);
                    if let Some(text) = data.moment.filter(|_| message.sent_at_ms > 0 && expiry > at) {
                        moments += add_state.execute(params![card,conversation,message.id,text,expiry])?;
                    }
                }
                if !message.recalled { prior_user = message.is_user; }
                if current.timed == current.indexed { current.timed += 1; }
                current.indexed += 1;
                if !message.is_user && !message.recalled { current.ready = current.indexed; }
                current.last_id = message.id;
                current.last_at = message.sent_at_ms;
                current.last_user = message.is_user;
            }
            let mut active_changed = false;
            if !days.is_empty() {
                let mut record = tx.prepare_cached("INSERT OR IGNORE INTO memory_activity_days(card_id,local_date) VALUES(?1,?2)")?;
                for day in days { active_changed |= record.execute(params![card,day])? != 0; }
            }
            if appended {
                tx.execute("UPDATE conversations SET indexed_count=?2,timed_count=?3,last_message_id=?4,ready_count=?5,changed_at_ms=?6
                    WHERE conversation_id=?1", params![conversation,current.indexed,current.timed,current.last_id,current.ready,at])?;
            } else if current.timed != old_timed {
                tx.execute("UPDATE conversations SET timed_count=?2 WHERE conversation_id=?1", params![conversation,current.timed])?;
            }
            if active_changed {
                changed(tx, &card, at)?;
            } else if moments > 0 {
                touch(tx, &card, at)?;
            }
            Ok(Some(current.checkpoint()))
        })
    }

    pub(crate) fn sync_retractions(
        &self,
        conversation: &str,
        card: &str,
        ids: &[String],
        version: i64,
        at: i64,
    ) -> DbResult<Option<MemoryCheckpointDto>> {
        self.write(None, |tx| {
            let Some(old) = history(tx, conversation)? else { return Ok(None) };
            if old.deleted || old.card != card || old.version != version { return Ok(None); }
            let mut updated = false;
            for id in ids {
                let position: Option<u32> = tx.query_row("UPDATE chat_messages SET recalled=1,starts_turn=0,
                    content='',searchable='',terms='',raw_terms='',expires_on=NULL WHERE conversation_id=?1 AND message_id=?2
                    AND recalled=0 RETURNING position", params![conversation,id], |r| r.get(0)).optional()?;
                if let Some(pos) = position {
                    updated = true;
                    tx.execute("DELETE FROM recent_states WHERE conversation_id=?1 AND message_id=?2",params![conversation,id])?;
                    tx.execute("UPDATE memories SET retired=2,pending=0,updated_at_ms=?4 WHERE card_id=?1 AND retired=0 AND source_scope='dm'
                        AND origin<>1 AND pinned=0 AND (note_id IN (SELECT note_id FROM memory_evidence WHERE card_id=?1
                        AND conversation_id=?2 AND message_id=?3) OR (origin=2 AND source_at_ms IN (SELECT sent_at_ms
                        FROM chat_messages WHERE conversation_id=?2 AND message_id=?3 AND is_user=1 AND sent_at_ms>0)))",
                        params![card,conversation,id,at])?;
                    crate::memory::consolidation::delete_topics_for_message(tx, card, conversation, id)?;
                    tx.execute("UPDATE chat_messages SET starts_turn=is_user AND NOT coalesce((SELECT is_user FROM chat_messages
                        WHERE conversation_id=?1 AND position<?2 AND recalled=0 ORDER BY position DESC LIMIT 1),0)
                        WHERE conversation_id=?1 AND position=(SELECT min(position) FROM chat_messages WHERE conversation_id=?1 AND position>?2 AND recalled=0)", params![conversation,pos])?;
                }
            }
            if updated {
                tx.execute("UPDATE conversations SET history_version=history_version+1,ready_count=coalesce(
                    (SELECT max(position)+1 FROM chat_messages WHERE conversation_id=?1 AND is_user=0 AND recalled=0),0)
                    WHERE conversation_id=?1",[conversation])?;
                super::records::revisions(tx,card,at)?;
            }
            Ok(history(tx, conversation)?.map(History::checkpoint))
        })
    }

    pub(crate) fn reconcile_conversations(&self, present: &[String]) -> DbResult<()> {
        let present = serde_json::to_string(present)?;
        self.write(None, |tx| {
            tx.execute_batch("CREATE TEMP TABLE IF NOT EXISTS missing_memory_history(id TEXT PRIMARY KEY) WITHOUT ROWID")?;
            tx.execute("INSERT INTO missing_memory_history SELECT conversation_id FROM conversations
                WHERE deleted=0 AND conversation_id NOT IN (SELECT value FROM json_each(?1))", [&present])?;
            tx.execute("DELETE FROM chat_messages WHERE conversation_id IN missing_memory_history", [])?;
            tx.execute("DELETE FROM recent_states WHERE conversation_id IN missing_memory_history", [])?;
            tx.execute("UPDATE conversations SET deleted=1,indexed_count=0,timed_count=0,last_message_id='',ready_count=0,
                retained_start=0,observed_count=0,rolling_summary='[]',history_version=history_version+1
                WHERE conversation_id IN missing_memory_history", [])?;
            tx.execute("DELETE FROM missing_memory_history", [])?;
            Ok(())
        })
    }

    pub(crate) fn delete_conversation(&self, conversation: &str, card: &str) -> DbResult<()> {
        self.ensure_role(card)?;
        self.write(None, |tx| {
            establish(tx, conversation, card)?;
            if history(tx, conversation)?.is_some_and(|row| row.card == card && !row.deleted) {
                purge_history(tx, conversation)?;
                tx.execute(
                    "UPDATE conversations SET deleted=1 WHERE conversation_id=?1",
                    [conversation],
                )?;
                touch(tx, card, crate::memory::now_ms())?;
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
            if let Some(id) = id.strip_prefix("state:") {
                if tx.execute("DELETE FROM recent_states WHERE card_id=?1 AND conversation_id=?2 AND message_id=?3",
                    params![card,conversation,id])? != 1 { return Err("这段语境已变更".into()); }
            } else {
                let old = history(tx, conversation)?.filter(|old| old.card == card && !old.deleted)
                    .ok_or("这段语境已变更")?;
                let mut threads: Vec<Thread> = serde_json::from_str(&old.summary)?;
                let index = threads.iter().position(|thread| background_id(thread) == id).ok_or("这段语境已变更")?;
                threads.remove(index);
                tx.execute("UPDATE conversations SET rolling_summary=?2,history_version=history_version+1
                    WHERE conversation_id=?1", params![conversation,serde_json::to_string(&threads)?])?;
            }
            touch(tx, card, at)
        })
    }
}

fn validate(message: &MemoryHistoryMessageDto) -> DbResult<()> {
    if message.id.is_empty()
        || message.id.len() > 128
        || message.sent_at_ms < 0
        || message
            .local_minute
            .is_some_and(|minute| minute >= 1440 || message.local_date.is_empty())
        || message
            .reply_to_message_id
            .as_deref()
            .is_some_and(|id| id.len() > 128)
        || message
            .call_id
            .as_deref()
            .is_some_and(|id| id.len() > 128 || id == message.id)
    {
        return Err("聊天索引消息无效".into());
    }
    if !message.local_date.is_empty() {
        valid_day(&message.local_date)?;
    }
    Ok(())
}

fn establish(tx: &Connection, conversation: &str, card: &str) -> DbResult<()> {
    tx.execute(
        "INSERT OR IGNORE INTO conversations(conversation_id,card_id) SELECT ?1,?2
        WHERE EXISTS(SELECT 1 FROM role_memory WHERE card_id=?2 AND deleted=0)",
        params![conversation, card],
    )?;
    Ok(())
}

fn purge_history(tx: &Connection, conversation: &str) -> DbResult<()> {
    tx.execute(
        "DELETE FROM chat_messages WHERE conversation_id=?1",
        [conversation],
    )?;
    tx.execute(
        "DELETE FROM recent_states WHERE conversation_id=?1",
        [conversation],
    )?;
    tx.execute(
        "UPDATE conversations SET indexed_count=0,timed_count=0,last_message_id='',ready_count=0,
        retained_start=0,observed_count=0,rolling_summary='[]',history_version=history_version+1
        WHERE conversation_id=?1",
        [conversation],
    )?;
    Ok(())
}

fn retire_replaced_history(
    tx: &Connection,
    card: &str,
    conversation: &str,
    at: i64,
) -> DbResult<()> {
    let count = tx.execute("UPDATE memories SET retired=2,pending=0,updated_at_ms=?3
        WHERE card_id=?1 AND retired=0 AND pinned=0 AND origin<>1 AND source_scope='dm' AND (
            EXISTS(SELECT 1 FROM memory_evidence e WHERE e.card_id=?1 AND e.note_id=memories.note_id
                AND e.conversation_id=?2)
            OR (origin=2 AND source_at_ms>0 AND EXISTS(SELECT 1 FROM chat_messages m
                WHERE m.conversation_id=?2 AND m.is_user=1 AND m.sent_at_ms=memories.source_at_ms)))",
        params![card,conversation,at])?;
    if count > 0 {
        changed(tx, card, at)?;
    }
    Ok(())
}

pub(super) fn block(
    conn: &Connection,
    id: &str,
    start: u32,
    end: u32,
    cutoff: i64,
) -> DbResult<Vec<Message>> {
    let mut query = conn.prepare_cached(
        "SELECT position,message_id,is_user,substr(content,1,5000),sent_at_ms,local_date
        FROM chat_messages m WHERE conversation_id=?1 AND position>=?2 AND position<?3
          AND recalled=0 AND (?4=0 OR sent_at_ms>?4)
          AND NOT EXISTS(SELECT 1 FROM hidden_memory_sources h
              WHERE h.conversation_id=m.conversation_id AND h.message_id=m.message_id)
        ORDER BY position",
    )?;
    let rows = query.query_map(params![id, start, end, cutoff], read_message)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn read_message(row: &rusqlite::Row<'_>) -> rusqlite::Result<Message> {
    Ok(Message {
        position: row.get(0)?,
        id: row.get(1)?,
        is_user: row.get(2)?,
        content: row.get(3)?,
        sent_at_ms: row.get(4)?,
        local_date: row.get(5)?,
    })
}

pub(super) fn quoted_messages(
    conn: &Connection,
    id: &str,
    start: u32,
    cutoff: i64,
    targets: &BTreeSet<&str>,
) -> DbResult<Vec<Message>> {
    let mut query = conn.prepare_cached(
        "SELECT m.position,m.message_id,m.is_user,substr(m.content,1,5000),m.sent_at_ms,m.local_date
         FROM json_each(?4) ids JOIN chat_messages m ON m.conversation_id=?1 AND m.message_id=ids.value
         WHERE m.position<?2 AND m.recalled=0 AND (?3=0 OR m.sent_at_ms>?3)
           AND NOT EXISTS(SELECT 1 FROM hidden_memory_sources h
               WHERE h.conversation_id=m.conversation_id AND h.message_id=m.message_id)",
    )?;
    let rows = query.query_map(params![id, start, cutoff, serde_json::to_string(targets)?], read_message)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(in crate::memory) fn visible_threads(
    conn: &Connection,
    id: &str,
    raw: &str,
    before: u32,
    cutoff: i64,
    today: &str,
) -> DbResult<Vec<Thread>> {
    let mut threads: Vec<Thread> = serde_json::from_str(raw)?;
    threads.retain(|thread| {
        !thread.message_ids.is_empty()
            && !meta(&thread.text)
            && signal(&thread.text) != Some(Signal::Moment)
            && thread
                .expires_on
                .as_deref()
                .is_none_or(|expiry| expiry >= today)
    });
    if threads.is_empty() {
        return Ok(threads);
    }
    let ids: BTreeSet<_> = threads
        .iter()
        .flat_map(|thread| thread.message_ids.iter())
        .collect();
    let mut query = conn.prepare_cached(
        "SELECT m.message_id,m.is_user FROM json_each(?4) ids
        JOIN chat_messages m ON m.conversation_id=?1 AND m.message_id=ids.value
        WHERE m.recalled=0 AND m.position<?2 AND (?3=0 OR m.sent_at_ms>?3)
        AND NOT EXISTS(SELECT 1 FROM hidden_memory_sources h
            WHERE h.conversation_id=m.conversation_id AND h.message_id=m.message_id)",
    )?;
    let visible: BTreeMap<String, bool> = query
        .query_map(
            params![id, before, cutoff, serde_json::to_string(&ids)?],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?
        .collect::<Result<_, _>>()?;
    threads.retain_mut(|thread| {
        thread.narrative = thread
            .message_ids
            .iter()
            .any(|key| visible.get(key) == Some(&false));
        thread
            .message_ids
            .iter()
            .all(|key| visible.contains_key(key))
    });
    Ok(threads)
}

fn background_id(thread: &Thread) -> String {
    use ring::digest::{Context, SHA256};
    let mut hash = Context::new(&SHA256);
    for field in std::iter::once(thread.text.as_str())
        .chain(std::iter::once(thread.expires_on.as_deref().unwrap_or("")))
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

pub(in crate::memory) fn background(
    conn: &Connection,
    card: &str,
    today: &str,
    cutoff: i64,
) -> DbResult<Vec<RecentMemoryBackgroundDto>> {
    let mut query = conn.prepare_cached("SELECT conversation_id,retained_start,rolling_summary FROM conversations
        WHERE card_id=?1 AND deleted=0 AND rolling_summary<>'[]' ORDER BY changed_at_ms DESC,conversation_id")?;
    let mut rows = query.query([card])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let conversation = row.get_ref(0)?.as_str()?;
        for thread in visible_threads(
            conn,
            conversation,
            row.get_ref(2)?.as_str()?,
            row.get(1)?,
            cutoff,
            today,
        )? {
            result.push(RecentMemoryBackgroundDto {
                conversation_id: conversation.to_owned(),
                id: background_id(&thread),
                text: thread.text,
            });
        }
    }
    Ok(result)
}

pub(in crate::memory) fn recent_states(
    conn: &Connection,
    card: &str,
    conversation: Option<&str>,
    at: i64,
) -> DbResult<Vec<RecentMemoryBackgroundDto>> {
    let mut query = conn.prepare_cached("SELECT s.conversation_id,s.message_id,s.content FROM recent_states s
        JOIN conversations c USING(conversation_id) WHERE s.card_id=?1 AND c.deleted=0 AND s.expires_at_ms>?2
        AND NOT EXISTS(SELECT 1 FROM hidden_memory_sources h WHERE h.conversation_id=s.conversation_id AND h.message_id=s.message_id)
        AND (?3 IS NULL OR s.conversation_id=?3) ORDER BY s.expires_at_ms DESC,s.message_id LIMIT 4")?;
    let rows = query.query_map(params![card, at, conversation], |row| {
        Ok(RecentMemoryBackgroundDto {
            conversation_id: row.get(0)?,
            id: format!("state:{}", row.get_ref(1)?.as_str()?),
            text: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(super) fn clear_dm_message_raw_terms(
    conn: &Connection,
    conversation_id: &str,
    message_id: &str,
) -> DbResult<()> {
    conn.execute(
        "UPDATE chat_messages SET raw_terms=''
         WHERE conversation_id=?1 AND raw_terms<>'' AND (
             message_id=?2 OR (
                 is_user=0
                 AND position > (SELECT p.position FROM chat_messages p WHERE p.conversation_id=?1 AND p.message_id=?2 AND p.is_user=1)
                 AND NOT EXISTS (
                     SELECT 1 FROM chat_messages u
                     WHERE u.conversation_id=?1 AND u.is_user=1
                     AND u.position > (SELECT p.position FROM chat_messages p WHERE p.conversation_id=?1 AND p.message_id=?2 AND p.is_user=1)
                     AND u.position < chat_messages.position
                 )
             )
         )",
        params![conversation_id, message_id],
    )?;
    Ok(())
}

pub(super) fn forget_background(
    conn: &Connection,
    card: &str,
    target: &ForgetTarget<'_>,
) -> DbResult<bool> {
    let mut removed = false;
    let mut query = conn.prepare_cached(
        "SELECT conversation_id,rolling_summary FROM conversations
        WHERE card_id=?1 AND deleted=0 AND rolling_summary<>'[]'",
    )?;
    let rows = query
        .query_map([card], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, summary) in rows {
        let threads: Vec<Thread> = serde_json::from_str(&summary)?;
        let (forgotten, kept): (Vec<_>, Vec<_>) =
            threads.into_iter().partition(|t| target.matches(&t.text));
        if forgotten.is_empty() {
            continue;
        }
        for thread in forgotten {
            for source in &thread.message_ids {
                conn.execute(
                    "INSERT OR IGNORE INTO forgotten_chat_sources VALUES(?1,?2)",
                    params![id, source],
                )?;
                clear_dm_message_raw_terms(conn, &id, &source)?;
            }
        }
        removed = true;
        conn.execute(
            "UPDATE conversations SET rolling_summary=?2,history_version=history_version+1 WHERE conversation_id=?1",
            params![id, serde_json::to_string(&kept)?],
        )?;
    }
    let mut states = conn.prepare_cached(
        "SELECT conversation_id,message_id,content FROM recent_states WHERE card_id=?1",
    )?;
    let rows = states
        .query_map([card], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, source, text) in rows {
        if target.matches(&text) {
            conn.execute(
                "INSERT OR IGNORE INTO forgotten_chat_sources VALUES(?1,?2)",
                params![id, source],
            )?;
            clear_dm_message_raw_terms(conn, &id, &source)?;
            conn.execute(
                "DELETE FROM recent_states WHERE conversation_id=?1 AND message_id=?2",
                params![id, source],
            )?;
            removed = true;
        }
    }
    Ok(removed)
}

impl Store {
    pub(crate) fn search_private_chat(
        &self,
        conversation_id: &str,
        card_id: &str,
        query: &str,
        speaker_filter: Option<&str>,
        limit: u32,
    ) -> DbResult<Vec<crate::api::character_memory::PrivateChatSearchHitDto>> {
        let trimmed = query.trim();
        let expression = crate::memory::terms::raw_query_expression(trimmed);
        if expression.is_empty() && !(trimmed.is_empty() && speaker_filter.is_some()) {
            return Ok(Vec::new());
        }
        let speaker_flag: Option<bool> = match speaker_filter.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            None | Some("") | Some("all") => None,
            Some("user") => Some(true),
            Some("assistant") => Some(false),
            Some(_) => return Err("说话人筛选参数无效".into()),
        };
        let cap = limit.clamp(1, 100);
        let conn = self.connect(None)?;
        let cutoff: i64 = conn
            .query_row(
                "SELECT cleared_at_ms FROM role_memory WHERE card_id=?1 AND deleted=0",
                [card_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        let mut out = Vec::new();
        let guard_sql = "c.card_id=?1 AND c.conversation_id=?2 AND c.deleted=0
            AND m.recalled=0 AND m.content<>''
            AND (?3=0 OR m.sent_at_ms>?3)
            AND (?4 IS NULL OR m.is_user=?4)
            AND NOT EXISTS (SELECT 1 FROM forgotten_chat_sources f
                            WHERE f.conversation_id=m.conversation_id AND f.message_id=m.message_id)
            AND NOT EXISTS (SELECT 1 FROM hidden_memory_sources h
                            WHERE h.conversation_id=m.conversation_id AND h.message_id=m.message_id)
            AND (m.is_user=1 OR NOT EXISTS (
                SELECT 1 FROM chat_messages prev
                WHERE prev.conversation_id=m.conversation_id
                  AND prev.is_user=1
                  AND prev.position = (
                      SELECT max(p.position) FROM chat_messages p
                      WHERE p.conversation_id=m.conversation_id AND p.is_user=1 AND p.position<m.position
                  )
                  AND (prev.recalled=1
                       OR EXISTS (SELECT 1 FROM forgotten_chat_sources f
                                  WHERE f.conversation_id=prev.conversation_id AND f.message_id=prev.message_id)
                       OR EXISTS (SELECT 1 FROM hidden_memory_sources h
                                  WHERE h.conversation_id=prev.conversation_id AND h.message_id=prev.message_id))
            ))";
        if expression.is_empty() {
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT m.conversation_id, m.message_id, m.position, m.is_user, m.content, m.sent_at_ms, m.local_date
                 FROM chat_messages m
                 JOIN conversations c USING(conversation_id)
                 WHERE {guard_sql}
                 ORDER BY m.sent_at_ms DESC, m.position DESC LIMIT ?5"
            ))?;
            for row in stmt.query_map(params![card_id, conversation_id, cutoff, speaker_flag, cap], |r| {
                Ok(crate::api::character_memory::PrivateChatSearchHitDto {
                    conversation_id: r.get(0)?,
                    message_id: r.get(1)?,
                    position: r.get(2)?,
                    is_user: r.get(3)?,
                    content: r.get(4)?,
                    sent_at_ms: r.get(5)?,
                    local_date: r.get(6)?,
                })
            })? {
                out.push(row?);
            }
        } else {
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT m.conversation_id, m.message_id, m.position, m.is_user, m.content, m.sent_at_ms, m.local_date
                 FROM chat_raw_fts
                 JOIN chat_messages m ON m.row_id=chat_raw_fts.rowid
                 JOIN conversations c USING(conversation_id)
                 WHERE chat_raw_fts MATCH ?5 AND {guard_sql}
                 ORDER BY bm25(chat_raw_fts), m.sent_at_ms DESC LIMIT ?6"
            ))?;
            for row in stmt.query_map(params![card_id, conversation_id, cutoff, speaker_flag, expression, cap], |r| {
                Ok(crate::api::character_memory::PrivateChatSearchHitDto {
                    conversation_id: r.get(0)?,
                    message_id: r.get(1)?,
                    position: r.get(2)?,
                    is_user: r.get(3)?,
                    content: r.get(4)?,
                    sent_at_ms: r.get(5)?,
                    local_date: r.get(6)?,
                })
            })? {
                out.push(row?);
            }
        }
        Ok(out)
    }
}
