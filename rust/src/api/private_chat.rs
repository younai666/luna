use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use flutter_rust_bridge::frb;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

#[cfg_attr(frb_expand, frb(ignore))]
mod legacy;
#[cfg(test)]
mod tests;

type DbResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivateChatPhotoDto {
    pub path: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivateChatStickerDto {
    pub file_path: String,
    pub thumb_path: String,
    pub is_animated: bool,
    pub width: u32,
    pub height: u32,
    pub sticker_id: Option<String>,
    pub sha256: Option<String>,
    pub mime_type: Option<String>,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivateChatRecallDto {
    pub text: String,
    pub at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivateChatTimingDto {
    pub typing_at_ms: i64,
    pub deliver_at_ms: i64,
    pub pause_at_ms: Option<i64>,
    pub resume_at_ms: Option<i64>,
    pub recall_until_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrivateChatSender {
    #[serde(alias = "User", alias = "USER")]
    User,
    #[serde(alias = "Ai", alias = "AI")]
    Ai,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrivateChatReplyState {
    Pending,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivateChatMessageDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_system_event: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_ids: Option<Vec<String>>,
    pub id: String,
    pub sender: PrivateChatSender,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub photos: Vec<PrivateChatPhotoDto>,
    pub sticker: Option<PrivateChatStickerDto>,
    pub sender_card_id: Option<String>,
    pub sender_name: Option<String>,
    #[serde(default)]
    pub mentioned_card_ids: Vec<String>,
    #[serde(default)]
    pub is_mention_all: bool,
    pub reaction_emoji: Option<String>,
    pub sent_at_ms: Option<i64>,
    pub sent_at_offset_minutes: Option<i32>,
    pub local_date: Option<String>,
    pub recall: Option<PrivateChatRecallDto>,
    pub reply_to_message_id: Option<String>,
    pub reply_group_id: Option<String>,
    pub interjected_during_reply_id: Option<String>,
    pub reply_turn_id: Option<String>,
    pub reply_state: Option<PrivateChatReplyState>,
    #[serde(default)]
    pub reply_deferred: bool,
    pub delivery_timing: Option<PrivateChatTimingDto>,
}

pub struct PrivateChatConversationDto {
    pub id: String,
    pub card_id: Option<String>,
    pub title: String,
    pub pinned: bool,
    pub archived: bool,
    pub unread_count: u32,
}

pub struct PrivateChatHeadDto {
    pub conversation: PrivateChatConversationDto,
    pub latest: Option<PrivateChatMessageDto>,
    pub last_at_ms: Option<i64>,
    pub has_deferred_reply: bool,
}

pub struct PrivateChatStateDto {
    pub active_conversation_id: Option<String>,
    pub conversation_seq: i64,
    pub message_seq: i64,
    pub unique_message_ids: bool,
}

pub struct PrivateChatDraftDto {
    pub scope: String,
    pub revision: Option<i64>,
}

pub struct PrivateChatComposerDraftDto {
    pub scope: String,
    pub revision: i64,
    pub text: String,
    pub quote_id: Option<String>,
    /// File names in the existing composer media directory.
    pub photos: Vec<PrivateChatPhotoDto>,
}

pub struct PrivateChatCatalogDto {
    pub conversations: Vec<PrivateChatHeadDto>,
    pub state: PrivateChatStateDto,
    pub sent_drafts: Vec<PrivateChatDraftDto>,
}

/// Metadata for the part of a conversation that is not resident in Flutter.
pub struct PrivateChatPrefixDto {
    pub indexed_rows: u32,
    pub recalled_ids: Vec<String>,
}

pub struct PrivateChatPageDto {
    pub messages: Vec<PrivateChatMessageDto>,
    pub next_before: Option<i64>,
}

/// Inserts an ordered run after an existing message, or at the beginning.
pub struct PrivateChatInsertionDto {
    pub after_id: Option<String>,
    pub messages: Vec<PrivateChatMessageDto>,
}

pub struct PrivateChatEditDto {
    pub conversation_id: String,
    pub removed_ids: Vec<String>,
    pub updates: Vec<PrivateChatMessageDto>,
    pub insertions: Vec<PrivateChatInsertionDto>,
}

/// Each commit can acknowledge a sent draft together with its user bubble,
/// or replace a cleared pinned conversation together with its active ID.
pub struct PrivateChatBatchDto {
    pub conversations: Vec<PrivateChatConversationDto>,
    pub deleted_ids: Vec<String>,
    pub edits: Vec<PrivateChatEditDto>,
    pub state: Option<PrivateChatStateDto>,
    pub drafts: Vec<PrivateChatDraftDto>,
}

#[frb(opaque)]
pub struct PrivateChatDatabase {
    connection: Mutex<Connection>,
}

pub fn open_private_chat_database(data_dir: String) -> Result<PrivateChatDatabase, String> {
    PrivateChatDatabase::open(&Path::new(&data_dir).join("luna_core"))
        .map_err(|error| format!("无法打开单聊记录：{error}"))
}

pub(crate) fn observer_reply_targets(
    data_dir: &Path,
    conversation: &str,
    ids: &[&str],
) -> DbResult<BTreeMap<String, String>> {
    let path = data_dir.join("luna_core").join("private_chat.sqlite3");
    if ids.is_empty() || !path.try_exists()? {
        return Ok(BTreeMap::new());
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_secs(5))?;
    let mut query = db.prepare(
        "SELECT m.id,json_extract(m.payload,'$.replyToMessageId')
         FROM json_each(?2) ids JOIN private_chat_messages m
            ON m.conversation_id=?1 AND m.id=ids.value
         WHERE m.deferred=0 AND json_extract(m.payload,'$.replyToMessageId') IS NOT NULL",
    )?;
    let rows = query.query_map(params![conversation, serde_json::to_string(ids)?], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

impl PrivateChatDatabase {
    fn open(root: &Path) -> DbResult<Self> {
        fs::create_dir_all(root)?;
        let mut db = Connection::open(root.join("private_chat.sqlite3"))?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;",
        )?;
        legacy::initialize(&mut db, root)?;
        Ok(Self {
            connection: Mutex::new(db),
        })
    }

    pub fn catalog(&self) -> Result<PrivateChatCatalogDto, String> {
        let mut db = self.connection.lock().expect("private chat connection");
        read_catalog(&mut db).map_err(|error| format!("无法读取单聊会话：{error}"))
    }

    pub fn page(
        &self,
        conversation_id: String,
        before: Option<i64>,
        limit: u32,
    ) -> Result<PrivateChatPageDto, String> {
        let db = self.connection.lock().expect("private chat connection");
        read_page(&db, &conversation_id, before, limit)
            .map_err(|error| format!("无法读取单聊消息：{error}"))
    }

    /// Use the order index and the sparse exception index. Do not decode the
    /// transcript just to translate a memory checkpoint into page coordinates.
    pub fn history_prefix(&self, conversation_id: String, before: i64) -> Result<PrivateChatPrefixDto, String> {
        let db = self.connection.lock().expect("private chat connection");
        let read = || -> rusqlite::Result<PrivateChatPrefixDto> {
            let mut indexed_rows: u32 = db.query_row(
                // Call records are UI-only. Narrow the JSON reads to the call ID
                // range of the primary key; the normal count stays index-only.
                "SELECT count(*) - (SELECT count(*) FROM private_chat_messages
                    WHERE conversation_id=?1 AND id GLOB 'call_*' AND position<?2
                    AND id=json_extract(payload,'$.callId'))
                 FROM private_chat_messages WHERE conversation_id=?1 AND position<?2",
                params![conversation_id, before], |r| r.get(0),
            )?;
            let mut stmt = db.prepare_cached(
                "SELECT id, json_extract(payload,'$.replyTurnId') IS NOT NULL
                    AND lower(json_extract(payload,'$.sender'))='ai', json_extract(payload,'$.recall') IS NOT NULL
                 FROM private_chat_messages INDEXED BY private_chat_memory_exceptions
                 WHERE conversation_id=?1 AND position<?2 AND
                    (json_extract(payload,'$.recall') IS NOT NULL OR json_extract(payload,'$.replyTurnId') IS NOT NULL)
                 ORDER BY position",
            )?;
            let mut rows = stmt.query(params![conversation_id, before])?;
            let mut recalled_ids = Vec::new();
            while let Some(row) = rows.next()? {
                if row.get::<_, bool>(1)? {
                    indexed_rows -= 1;
                } else if row.get::<_, bool>(2)? {
                    recalled_ids.push(row.get(0)?);
                }
            }
            Ok(PrivateChatPrefixDto { indexed_rows, recalled_ids })
        };
        read().map_err(|e| format!("无法读取单聊索引位置：{e}"))
    }

    pub fn quote_sources(&self, conversation_id: String, ids: Vec<String>, before: i64) -> Result<Vec<PrivateChatMessageDto>, String> {
        let db = self.connection.lock().expect("private chat connection");
        let read = || -> DbResult<Vec<PrivateChatMessageDto>> {
            let mut stmt = db.prepare_cached(
                "SELECT m.payload FROM json_each(?2) ids CROSS JOIN private_chat_messages m
                 ON m.conversation_id=?1 AND m.id=ids.value WHERE m.position<?3 AND m.deferred=0",
            )?;
            let rows = stmt.query_map(params![conversation_id, serde_json::to_string(&ids)?, before], |r| decode_payload(r.get(0)?))?;
            Ok(rows.collect::<Result<_, _>>()?)
        };
        read().map_err(|e| format!("无法读取单聊引用：{e}"))
    }

    /// A bounded, read-only window around a grounded memory, never a text search.
    pub fn source_window(
        &self,
        conversation_id: String,
        id: String,
    ) -> Result<Vec<PrivateChatMessageDto>, String> {
        let db = self.connection.lock().expect("private chat connection");
        let read = || -> DbResult<Vec<PrivateChatMessageDto>> {
            let mut q=db.prepare_cached("WITH anchor AS (SELECT position FROM private_chat_messages
                WHERE conversation_id=?1 AND id=?2 AND deferred=0 AND json_extract(payload,'$.recall') IS NULL),
                earlier AS (SELECT position,payload FROM private_chat_messages WHERE conversation_id=?1
                AND position<=(SELECT position FROM anchor) AND deferred=0 ORDER BY position DESC LIMIT 9),
                later AS (SELECT position,payload FROM private_chat_messages WHERE conversation_id=?1
                AND position>(SELECT position FROM anchor) AND deferred=0 ORDER BY position LIMIT 8)
                SELECT position,payload FROM earlier UNION ALL SELECT position,payload FROM later ORDER BY position")?;
            let rows = q.query_map(params![conversation_id, id], |r| decode_payload(r.get(1)?))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        };
        read().map_err(|e| format!("无法读取来源：{e}"))
    }

    pub fn has_quote(&self, conversation_id: String, id: String) -> Result<bool, String> {
        let db = self.connection.lock().expect("private chat connection");
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM private_chat_messages
             WHERE conversation_id = ?1 AND id = ?2 AND deferred = 0
             AND json_extract(payload, '$.recall') IS NULL)",
            params![conversation_id, id],
            |row| row.get(0),
        )
        .map_err(|error| format!("无法读取单聊引用：{error}"))
    }

    pub fn commit(&self, batch: PrivateChatBatchDto) -> Result<(), String> {
        let mut db = self.connection.lock().expect("private chat connection");
        apply_batch(&mut db, batch).map_err(|error| format!("无法保存单聊记录：{error}"))
    }

    pub fn composer_drafts(&self) -> Result<Vec<PrivateChatComposerDraftDto>, String> {
        let db = self.connection.lock().expect("private chat connection");
        read_composer_drafts(&db).map_err(|error| format!("无法读取单聊草稿：{error}"))
    }

    pub fn save_composer_drafts(
        &self,
        drafts: Vec<PrivateChatComposerDraftDto>,
        deleted_scopes: Vec<String>,
    ) -> Result<(), String> {
        let mut db = self.connection.lock().expect("private chat connection");
        let save = || -> DbResult<()> {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for scope in deleted_scopes {
                tx.execute(
                    "DELETE FROM private_chat_composer_drafts WHERE scope = ?1",
                    [scope],
                )?;
            }
            write_composer_drafts(&tx, drafts)?;
            tx.commit()?;
            Ok(())
        };
        save().map_err(|error| format!("无法保存单聊草稿：{error}"))
    }
}

fn read_composer_drafts(db: &Connection) -> DbResult<Vec<PrivateChatComposerDraftDto>> {
    let mut stmt = db.prepare_cached(
        "SELECT scope, revision, text, quote_id, photos FROM private_chat_composer_drafts",
    )?;
    let mut rows = stmt.query([])?;
    let mut drafts = Vec::new();
    while let Some(row) = rows.next()? {
        drafts.push(PrivateChatComposerDraftDto {
            scope: row.get(0)?,
            revision: row.get(1)?,
            text: row.get(2)?,
            quote_id: row.get(3)?,
            photos: serde_json::from_str(&row.get::<_, String>(4)?)?,
        });
    }
    Ok(drafts)
}

fn write_composer_drafts(
    db: &Connection,
    drafts: Vec<PrivateChatComposerDraftDto>,
) -> DbResult<()> {
    let mut stmt = db.prepare_cached(
        "INSERT INTO private_chat_composer_drafts(scope, revision, text, quote_id, photos)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(scope) DO UPDATE SET revision = excluded.revision, text = excluded.text,
             quote_id = excluded.quote_id, photos = excluded.photos",
    )?;
    for draft in drafts {
        stmt.execute(params![
            draft.scope,
            draft.revision,
            draft.text,
            draft.quote_id,
            serde_json::to_string(&draft.photos)?
        ])?;
    }
    Ok(())
}

fn read_catalog(db: &mut Connection) -> DbResult<PrivateChatCatalogDto> {
    let tx = db.transaction()?;
    let conversations = {
        let mut stmt = tx.prepare_cached(
            "SELECT id, card_id, title, pinned, archived, unread_count,
                (SELECT payload FROM private_chat_messages
                 WHERE conversation_id = c.id AND deferred = 0 ORDER BY position DESC LIMIT 1),
                (SELECT sent_at_ms FROM private_chat_messages
                 WHERE conversation_id = c.id AND deferred = 0 AND sent_at_ms > 0
                 ORDER BY position DESC LIMIT 1),
                EXISTS(SELECT 1 FROM private_chat_messages WHERE conversation_id = c.id AND deferred = 1)
             FROM private_chat_conversations c ORDER BY list_order",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(PrivateChatHeadDto {
                conversation: PrivateChatConversationDto {
                    id: row.get(0)?,
                    card_id: row.get(1)?,
                    title: row.get(2)?,
                    pinned: row.get(3)?,
                    archived: row.get(4)?,
                    unread_count: row.get(5)?,
                },
                latest: row
                    .get::<_, Option<String>>(6)?
                    .map(decode_payload)
                    .transpose()?,
                last_at_ms: row.get(7)?,
                has_deferred_reply: row.get(8)?,
            })
        })?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let state = tx.query_row(
        "SELECT active_conversation_id, conversation_seq, message_seq, unique_message_ids
         FROM private_chat_state WHERE singleton = 1",
        [],
        |row| {
            Ok(PrivateChatStateDto {
                active_conversation_id: row.get(0)?,
                conversation_seq: row.get(1)?,
                message_seq: row.get(2)?,
                unique_message_ids: row.get(3)?,
            })
        },
    )?;
    let sent_drafts = {
        let mut stmt = tx.prepare_cached("SELECT scope, revision FROM private_chat_sent_drafts")?;
        let rows = stmt.query_map([], |row| {
            Ok(PrivateChatDraftDto {
                scope: row.get(0)?,
                revision: Some(row.get(1)?),
            })
        })?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    tx.commit()?;
    Ok(PrivateChatCatalogDto {
        conversations,
        state,
        sent_drafts,
    })
}

fn decode_payload(payload: String) -> rusqlite::Result<PrivateChatMessageDto> {
    let mut message: PrivateChatMessageDto = serde_json::from_str(&payload).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
    })?;
    if message.sender == PrivateChatSender::Ai {
        let text = message.recall.as_mut().map_or(&mut message.text, |r| &mut r.text);
        let prefix = text.len() - crate::api::voice::strip_history_prefix(text).len();
        if prefix > 0 {
            text.drain(..prefix);
        }
    }
    Ok(message)
}

fn read_page(
    db: &Connection,
    conversation_id: &str,
    before: Option<i64>,
    limit: u32,
) -> DbResult<PrivateChatPageDto> {
    let limit = limit.clamp(1, 512) as usize;
    let mut stmt = db.prepare_cached(
        "SELECT position, payload FROM private_chat_messages
         WHERE conversation_id = ?1 AND position < ?2 ORDER BY position DESC LIMIT ?3",
    )?;
    let mut rows = stmt.query(params![
        conversation_id,
        before.unwrap_or(i64::MAX),
        limit + 1
    ])?;
    let mut messages = Vec::new();
    let mut oldest = None;
    while messages.len() < limit {
        let Some(row) = rows.next()? else { break };
        oldest = Some(row.get(0)?);
        messages.push(decode_payload(row.get(1)?)?);
    }
    let next_before = if rows.next()?.is_some() { oldest } else { None };
    messages.reverse();
    Ok(PrivateChatPageDto {
        messages,
        next_before,
    })
}

fn apply_batch(db: &mut Connection, batch: PrivateChatBatchDto) -> DbResult<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for id in batch.deleted_ids {
        tx.execute("DELETE FROM private_chat_conversations WHERE id = ?1", [id])?;
    }
    for conversation in batch.conversations {
        tx.execute(
            "INSERT INTO private_chat_conversations(id, card_id, title, pinned, archived, unread_count, list_order)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT coalesce(min(list_order), 1) - 1 FROM private_chat_conversations))
             ON CONFLICT(id) DO UPDATE SET card_id = excluded.card_id, title = excluded.title,
                 pinned = excluded.pinned, archived = excluded.archived, unread_count = excluded.unread_count",
            params![conversation.id, conversation.card_id, conversation.title, conversation.pinned,
                conversation.archived, conversation.unread_count],
        )?;
    }
    for edit in batch.edits {
        apply_edit(&tx, edit)?;
    }
    if let Some(state) = batch.state {
        write_state(&tx, &state)?;
    }
    for draft in batch.drafts {
        match draft.revision {
            Some(revision) => {
                tx.execute(
                    "INSERT INTO private_chat_sent_drafts(scope, revision) VALUES (?1, ?2)
                     ON CONFLICT(scope) DO UPDATE SET revision = excluded.revision",
                    params![draft.scope, revision],
                )?;
            }
            None => {
                tx.execute(
                    "DELETE FROM private_chat_sent_drafts WHERE scope = ?1",
                    [draft.scope],
                )?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

fn write_state(db: &Connection, state: &PrivateChatStateDto) -> DbResult<()> {
    db.execute(
        "UPDATE private_chat_state SET active_conversation_id = ?1, conversation_seq = ?2,
                 message_seq = ?3, unique_message_ids = ?4 WHERE singleton = 1",
        params![
            state.active_conversation_id,
            state.conversation_seq,
            state.message_seq,
            state.unique_message_ids
        ],
    )?;
    Ok(())
}

fn apply_edit(db: &Connection, edit: PrivateChatEditDto) -> DbResult<()> {
    let chat = &edit.conversation_id;
    {
        let mut delete = db.prepare_cached(
            "DELETE FROM private_chat_messages WHERE conversation_id = ?1 AND id = ?2",
        )?;
        for id in edit.removed_ids {
            delete.execute(params![chat, id])?;
        }
    }
    {
        let mut update = db.prepare_cached(
            "UPDATE private_chat_messages SET payload = ?3 WHERE conversation_id = ?1 AND id = ?2",
        )?;
        for row in edit.updates {
            if update.execute(params![chat, row.id, serde_json::to_string(&row)?])? != 1 {
                return Err("待更新的单聊消息不存在".into());
            }
        }
    }
    for run in edit.insertions {
        let left = match run.after_id {
            Some(id) => db.query_row(
                "SELECT position FROM private_chat_messages WHERE conversation_id = ?1 AND id = ?2",
                params![chat, id],
                |row| row.get(0),
            )?,
            None => 0,
        };
        let right = db.query_row(
            "SELECT min(position) FROM private_chat_messages WHERE conversation_id = ?1 AND position > ?2",
            params![chat, left],
            |row| row.get::<_, Option<i64>>(0),
        )?;
        let count = i64::try_from(run.messages.len())?;
        let step = match right {
            None => POSITION_STEP,
            Some(right) if right - left > count => (right - left) / (count + 1),
            Some(_) => {
                // Reopen a gap only when insertions between the same neighbors
                // have used up their spacing. Existing row payloads stay intact.
                db.execute(
                    "UPDATE private_chat_messages SET position = position + ?3
                     WHERE conversation_id = ?1 AND position > ?2",
                    params![chat, left, POSITION_STEP * count],
                )?;
                POSITION_STEP
            }
        };
        insert_messages(db, chat, left, step, run.messages)?;
    }
    Ok(())
}

const POSITION_STEP: i64 = 1 << 20;

fn insert_messages(
    db: &Connection,
    chat: &str,
    after: i64,
    step: i64,
    messages: impl IntoIterator<Item = PrivateChatMessageDto>,
) -> DbResult<()> {
    let mut stmt = db.prepare_cached(
        "INSERT INTO private_chat_messages(conversation_id, id, position, payload) VALUES (?1, ?2, ?3, ?4)",
    )?;
    let mut position = after;
    for message in messages {
        position += step;
        stmt.execute(params![
            chat,
            message.id,
            position,
            serde_json::to_string(&message)?
        ])?;
    }
    Ok(())
}
