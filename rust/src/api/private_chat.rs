use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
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
    path: PathBuf,
    connection: Mutex<Connection>,
    readers: Arc<Mutex<Vec<Connection>>>,
}

#[cfg_attr(frb_expand, frb(ignore))]
mod pool {
    use super::*;

    impl Drop for PrivateChatDatabase {
        fn drop(&mut self) {
            evict_if_same(&self.readers);
        }
    }

    type SharedReadPool = (PathBuf, Arc<Mutex<Vec<Connection>>>);
    static SHARED_POOL: LazyLock<Mutex<Option<SharedReadPool>>> =
        LazyLock::new(|| Mutex::new(None));

    pub(super) struct ReadLease {
        connection: Option<Connection>,
        readers: Option<Arc<Mutex<Vec<Connection>>>>,
    }

    impl Deref for ReadLease {
        type Target = Connection;

        fn deref(&self) -> &Connection {
            self.connection.as_ref().expect("leased private chat reader")
        }
    }

    impl DerefMut for ReadLease {
        fn deref_mut(&mut self) -> &mut Connection {
            self.connection.as_mut().expect("leased private chat reader")
        }
    }

    impl Drop for ReadLease {
        fn drop(&mut self) {
            let connection = self.connection.take().expect("leased private chat reader");
            if let Some(readers) = self.readers.take() {
                let mut pool = readers.lock().unwrap_or_else(|e| e.into_inner());
                if connection.is_autocommit() && pool.len() < 4 {
                    pool.push(connection);
                }
            }
        }
    }

    fn normalize_path(path: &Path) -> PathBuf {
        fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }

    pub(super) fn configure_read_pragmas(db: &Connection) -> DbResult<()> {
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -8000;
             PRAGMA mmap_size = 67108864;",
        )?;
        Ok(())
    }

    pub(super) fn open_reader(path: &Path) -> DbResult<Connection> {
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        configure_read_pragmas(&connection)?;
        Ok(connection)
    }

    pub(super) fn register_shared(path: &Path, initial: Connection) -> Arc<Mutex<Vec<Connection>>> {
        let key = normalize_path(path);
        let mut slot = SHARED_POOL.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((existing_path, existing_pool)) = slot.as_ref()
            && *existing_path == key {
                let mut idle = existing_pool.lock().unwrap_or_else(|e| e.into_inner());
                if idle.len() < 4 {
                    idle.push(initial);
                }
                return Arc::clone(existing_pool);
            }
        let pool = Arc::new(Mutex::new(vec![initial]));
        *slot = Some((key, Arc::clone(&pool)));
        pool
    }

    pub(super) fn evict_if_same(pool: &Arc<Mutex<Vec<Connection>>>) {
        let mut slot = SHARED_POOL.lock().unwrap_or_else(|e| e.into_inner());
        if slot
            .as_ref()
            .is_some_and(|(_, current)| Arc::ptr_eq(current, pool))
        {
            *slot = None;
        }
    }

    pub(super) fn lease_for_path(path: &Path) -> DbResult<ReadLease> {
        let key = normalize_path(path);
        let readers = {
            let mut slot = SHARED_POOL.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((existing_path, existing_pool)) = slot.as_ref() {
                if *existing_path == key {
                    Some(Arc::clone(existing_pool))
                } else if cfg!(not(test)) {
                    let pool = Arc::new(Mutex::new(Vec::new()));
                    *slot = Some((key, Arc::clone(&pool)));
                    Some(pool)
                } else {
                    None
                }
            } else if cfg!(not(test)) {
                let pool = Arc::new(Mutex::new(Vec::new()));
                *slot = Some((key, Arc::clone(&pool)));
                Some(pool)
            } else {
                None
            }
        };
        let idle = readers
            .as_ref()
            .and_then(|pool| pool.lock().unwrap_or_else(|e| e.into_inner()).pop());
        let connection = match idle {
            Some(connection) => connection,
            None => open_reader(path)?,
        };
        Ok(ReadLease {
            connection: Some(connection),
            readers,
        })
    }

    impl PrivateChatDatabase {
        pub(super) fn lease_reader(&self) -> DbResult<ReadLease> {
            let idle = self.readers.lock().unwrap_or_else(|e| e.into_inner()).pop();
            let connection = match idle {
                Some(connection) => connection,
                None => open_reader(&self.path)?,
            };
            Ok(ReadLease {
                connection: Some(connection),
                readers: Some(Arc::clone(&self.readers)),
            })
        }
    }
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
    let db = pool::lease_for_path(&path)?;
    let mut query = db.prepare_cached(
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

/// Reads up to `limit` newest completed DM bubbles for `card_id` directly from
/// `private_chat.sqlite3` in chronological order.
/// Returns `Ok(None)` only when `private_chat.sqlite3` does not exist yet so callers
/// never fall back to stale memory indices after a user clears or deletes a chat.
pub(crate) fn recent_completed_turns(
    data_dir: &Path,
    card_id: &str,
    cleared_at_ms: i64,
    hidden_ids: &HashSet<(String, String)>,
    limit: usize,
) -> DbResult<Option<(Option<String>, Vec<PrivateChatMessageDto>)>> {
    let path = data_dir.join("luna_core").join("private_chat.sqlite3");
    if !path.try_exists()? {
        return Ok(None);
    }
    let db = pool::lease_for_path(&path)?;
    let conv_id: Option<String> = db
        .prepare_cached(
            "SELECT id FROM private_chat_conversations
             WHERE card_id = ?1 ORDER BY list_order ASC LIMIT 1",
        )?
        .query_row([card_id], |row| row.get(0))
        .optional()?;
    let Some(conv_id) = conv_id else {
        return Ok(Some((None, Vec::new())));
    };
    if limit == 0 {
        return Ok(Some((Some(conv_id), Vec::new())));
    }
    let hidden_in_conv: HashSet<&str> = hidden_ids
        .iter()
        .filter(|(c, _)| c == &conv_id)
        .map(|(_, id)| id.as_str())
        .collect();
    let mut stmt = db.prepare_cached(
        "SELECT payload FROM private_chat_messages
         WHERE conversation_id = ?1 AND deferred = 0 ORDER BY position DESC",
    )?;
    let mut rows = stmt.query([&conv_id])?;
    let mut messages = Vec::with_capacity(limit);
    while messages.len() < limit {
        let Some(row) = rows.next()? else { break };
        let message = decode_payload(row.get(0)?)?;
        if message.call_id.as_deref() == Some(message.id.as_str())
            || message.recall.is_some()
            || message.reply_state == Some(PrivateChatReplyState::Failed)
            || message.is_system_event == Some(true)
            || hidden_in_conv.contains(message.id.as_str())
            || (cleared_at_ms > 0
                && message.sent_at_ms.is_some_and(|ms| ms <= cleared_at_ms))
        {
            continue;
        }
        let has_content = !message.text.trim().is_empty()
            || message.sticker.is_some()
            || !message.photos.is_empty();
        if !has_content {
            continue;
        }
        messages.push(message);
    }
    messages.reverse();
    Ok(Some((Some(conv_id), messages)))
}

impl PrivateChatDatabase {
    fn open(root: &Path) -> DbResult<Self> {
        fs::create_dir_all(root)?;
        let path = root.join("private_chat.sqlite3");
        let mut db = Connection::open(&path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -8000;
             PRAGMA mmap_size = 67108864;",
        )?;
        legacy::initialize(&mut db, root)?;
        let reader = pool::open_reader(&path)?;
        let readers = pool::register_shared(&path, reader);
        Ok(Self {
            path,
            connection: Mutex::new(db),
            readers,
        })
    }

    pub fn catalog(&self) -> Result<PrivateChatCatalogDto, String> {
        let mut db = self
            .lease_reader()
            .map_err(|error| format!("无法读取单聊会话：{error}"))?;
        read_catalog(&mut db).map_err(|error| format!("无法读取单聊会话：{error}"))
    }

    pub fn page(
        &self,
        conversation_id: String,
        before: Option<i64>,
        limit: u32,
    ) -> Result<PrivateChatPageDto, String> {
        let db = self
            .lease_reader()
            .map_err(|error| format!("无法读取单聊消息：{error}"))?;
        read_page(&db, &conversation_id, before, limit)
            .map_err(|error| format!("无法读取单聊消息：{error}"))
    }

    /// Use the order index and the sparse exception index. Do not decode the
    /// transcript just to translate a memory checkpoint into page coordinates.
    pub fn history_prefix(&self, conversation_id: String, before: i64) -> Result<PrivateChatPrefixDto, String> {
        let db = self
            .lease_reader()
            .map_err(|e| format!("无法读取单聊索引位置：{e}"))?;
        let read = || -> rusqlite::Result<PrivateChatPrefixDto> {
            let mut indexed_rows: u32 = db
                .prepare_cached(
                    // Call records are UI-only. Scan the covering partial index so
                    // neither count needs JSON parsing at read time.
                    "SELECT count(*) - (SELECT count(*) FROM private_chat_messages INDEXED BY private_chat_call_records
                        WHERE conversation_id=?1 AND id GLOB 'call_*' AND position<?2
                        AND id=json_extract(payload,'$.callId'))
                     FROM private_chat_messages WHERE conversation_id=?1 AND position<?2",
                )?
                .query_row(params![conversation_id, before], |r| r.get(0))?;
            let mut stmt = db.prepare_cached(
                "SELECT id, json_extract(payload,'$.replyTurnId') IS NOT NULL
                    AND lower(json_extract(payload,'$.sender'))='ai', json_extract(payload,'$.recall') IS NOT NULL
                 FROM private_chat_messages INDEXED BY private_chat_memory_exceptions_cov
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
        let db = self
            .lease_reader()
            .map_err(|e| format!("无法读取单聊引用：{e}"))?;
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
        let db = self
            .lease_reader()
            .map_err(|e| format!("无法读取来源：{e}"))?;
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
        let db = self
            .lease_reader()
            .map_err(|error| format!("无法读取单聊引用：{error}"))?;
        db.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM private_chat_messages
             WHERE conversation_id = ?1 AND id = ?2 AND deferred = 0
             AND json_extract(payload, '$.recall') IS NULL)",
        )
        .and_then(|mut stmt| stmt.query_row(params![conversation_id, id], |row| row.get(0)))
        .map_err(|error| format!("无法读取单聊引用：{error}"))
    }

    pub fn commit(&self, batch: PrivateChatBatchDto) -> Result<(), String> {
        let mut db = self.connection.lock().expect("private chat connection");
        apply_batch(&mut db, batch).map_err(|error| format!("无法保存单聊记录：{error}"))
    }

    pub fn composer_drafts(&self) -> Result<Vec<PrivateChatComposerDraftDto>, String> {
        let db = self
            .lease_reader()
            .map_err(|error| format!("无法读取单聊草稿：{error}"))?;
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
            if !deleted_scopes.is_empty() {
                let mut del = tx.prepare_cached(
                    "DELETE FROM private_chat_composer_drafts WHERE scope = ?1",
                )?;
                for scope in deleted_scopes {
                    del.execute([scope])?;
                }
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
    let mut conversations = {
        let mut stmt = tx.prepare_cached(
            "SELECT id, card_id, title, pinned, archived, unread_count,
                 (SELECT payload FROM private_chat_messages
                  WHERE conversation_id = c.id AND deferred = 0 ORDER BY position DESC LIMIT 1),
                 EXISTS(SELECT 1 FROM private_chat_messages WHERE conversation_id = c.id AND deferred = 1)
                 OR EXISTS(SELECT 1 FROM private_chat_messages INDEXED BY private_chat_memory_exceptions_cov
                     WHERE conversation_id = c.id
                       AND (json_extract(payload,'$.recall') IS NOT NULL OR json_extract(payload,'$.replyTurnId') IS NOT NULL)
                       AND json_extract(payload,'$.replyTurnId') IS NOT NULL
                       AND lower(json_extract(payload,'$.sender')) = 'ai'
                       AND position >= coalesce(
                           (SELECT position FROM private_chat_messages
                            WHERE conversation_id = c.id ORDER BY position DESC LIMIT 1 OFFSET 191),
                           -9223372036854775808
                       ))
              FROM private_chat_conversations c ORDER BY list_order",
        )?;
        let rows = stmt.query_map([], |row| {
            let latest = row
                .get::<_, Option<String>>(6)?
                .map(decode_payload)
                .transpose()?;
            let last_at_ms = latest
                .as_ref()
                .and_then(|msg| msg.sent_at_ms)
                .filter(|ms| *ms > 0);
            Ok(PrivateChatHeadDto {
                conversation: PrivateChatConversationDto {
                    id: row.get(0)?,
                    card_id: row.get(1)?,
                    title: row.get(2)?,
                    pinned: row.get(3)?,
                    archived: row.get(4)?,
                    unread_count: row.get(5)?,
                },
                latest,
                last_at_ms,
                has_deferred_reply: row.get(7)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    {
        let mut fallback_time = None;
        for head in &mut conversations {
            if head.latest.is_some() && head.last_at_ms.is_none() {
                let stmt = match fallback_time.as_mut() {
                    Some(stmt) => stmt,
                    None => fallback_time.insert(tx.prepare_cached(
                        "SELECT sent_at_ms FROM private_chat_messages
                         WHERE conversation_id = ?1 AND deferred = 0 AND sent_at_ms > 0
                         ORDER BY position DESC LIMIT 1",
                    )?),
                };
                head.last_at_ms = stmt
                    .query_row([&head.conversation.id], |row| row.get(0))
                    .optional()?;
            }
        }
    }
    let state = tx
        .prepare_cached(
            "SELECT active_conversation_id, conversation_seq, message_seq, unique_message_ids
             FROM private_chat_state WHERE singleton = 1",
        )?
        .query_row([], |row| {
            Ok(PrivateChatStateDto {
                active_conversation_id: row.get(0)?,
                conversation_seq: row.get(1)?,
                message_seq: row.get(2)?,
                unique_message_ids: row.get(3)?,
            })
        })?;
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
    let limit = limit.clamp(1, 4096) as usize;
    let mut stmt = db.prepare_cached(
        "SELECT position, payload FROM private_chat_messages
         WHERE conversation_id = ?1 AND position < ?2 ORDER BY position DESC LIMIT ?3",
    )?;
    let mut rows = stmt.query(params![
        conversation_id,
        before.unwrap_or(i64::MAX),
        limit.saturating_add(1) as i64
    ])?;
    let mut messages = Vec::with_capacity(limit);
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
    if !batch.deleted_ids.is_empty() {
        let mut del = tx.prepare_cached("DELETE FROM private_chat_conversations WHERE id = ?1")?;
        for id in batch.deleted_ids {
            del.execute([id])?;
        }
    }
    if !batch.conversations.is_empty() {
        let mut upsert = tx.prepare_cached(
            "INSERT INTO private_chat_conversations(id, card_id, title, pinned, archived, unread_count, list_order)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, (SELECT coalesce(min(list_order), 1) - 1 FROM private_chat_conversations))
             ON CONFLICT(id) DO UPDATE SET card_id = excluded.card_id, title = excluded.title,
                 pinned = excluded.pinned, archived = excluded.archived, unread_count = excluded.unread_count",
        )?;
        for conversation in batch.conversations {
            upsert.execute(params![
                conversation.id,
                conversation.card_id,
                conversation.title,
                conversation.pinned,
                conversation.archived,
                conversation.unread_count
            ])?;
        }
    }
    for edit in batch.edits {
        apply_edit(&tx, edit)?;
    }
    if let Some(state) = batch.state {
        write_state(&tx, &state)?;
    }
    if !batch.drafts.is_empty() {
        let mut upsert = tx.prepare_cached(
            "INSERT INTO private_chat_sent_drafts(scope, revision) VALUES (?1, ?2)
             ON CONFLICT(scope) DO UPDATE SET revision = excluded.revision",
        )?;
        let mut del = tx.prepare_cached("DELETE FROM private_chat_sent_drafts WHERE scope = ?1")?;
        for draft in batch.drafts {
            match draft.revision {
                Some(revision) => {
                    upsert.execute(params![draft.scope, revision])?;
                }
                None => {
                    del.execute([draft.scope])?;
                }
            }
        }
    }
    tx.commit()?;
    Ok(())
}

fn write_state(db: &Connection, state: &PrivateChatStateDto) -> DbResult<()> {
    db.prepare_cached(
        "UPDATE private_chat_state SET active_conversation_id = ?1, conversation_seq = ?2,
                 message_seq = ?3, unique_message_ids = ?4 WHERE singleton = 1",
    )?
    .execute(params![
        state.active_conversation_id,
        state.conversation_seq,
        state.message_seq,
        state.unique_message_ids
    ])?;
    Ok(())
}

fn apply_edit(db: &Connection, edit: PrivateChatEditDto) -> DbResult<()> {
    let chat = &edit.conversation_id;
    if !edit.removed_ids.is_empty() {
        let mut delete = db.prepare_cached(
            "DELETE FROM private_chat_messages WHERE conversation_id = ?1 AND id = ?2",
        )?;
        for id in edit.removed_ids {
            delete.execute(params![chat, id])?;
        }
    }
    if !edit.updates.is_empty() {
        let mut update = db.prepare_cached(
            "UPDATE private_chat_messages SET payload = ?3 WHERE conversation_id = ?1 AND id = ?2",
        )?;
        for row in edit.updates {
            if update.execute(params![chat, row.id, serde_json::to_string(&row)?])? != 1 {
                return Err("待更新的单聊消息不存在".into());
            }
        }
    }
    if !edit.insertions.is_empty() {
        let mut pos_by_id = db.prepare_cached(
            "SELECT position FROM private_chat_messages WHERE conversation_id = ?1 AND id = ?2",
        )?;
        let mut next_pos = db.prepare_cached(
            "SELECT min(position) FROM private_chat_messages WHERE conversation_id = ?1 AND position > ?2",
        )?;
        for run in edit.insertions {
            let left = match run.after_id {
                Some(id) => pos_by_id.query_row(params![chat, id], |row| row.get(0))?,
                None => 0,
            };
            let right = next_pos.query_row(params![chat, left], |row| row.get::<_, Option<i64>>(0))?;
            let count = i64::try_from(run.messages.len())?;
            let step = match right {
                None => POSITION_STEP,
                Some(right) if right - left > count => (right - left) / (count + 1),
                Some(_) => {
                    // Reopen a gap only when insertions between the same neighbors
                    // have used up their spacing. Existing row payloads stay intact.
                    db.prepare_cached(
                        "UPDATE private_chat_messages SET position = position + ?3
                         WHERE conversation_id = ?1 AND position > ?2",
                    )?
                    .execute(params![chat, left, POSITION_STEP * count])?;
                    POSITION_STEP
                }
            };
            insert_messages(db, chat, left, step, run.messages)?;
        }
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
