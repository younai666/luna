mod activation;
mod history;
mod maintenance;
mod recall;

use std::fs;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::{
    params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
};
use serde::Deserialize;

use crate::api::character_memory::{CharacterMemoryVaultDto, MemoryActivation, MemoryEntryDto};
use crate::api::provider_config::storage_dir_clone;
use crate::request_tasks;

use super::evidence::{
    absolute_dates, date, is_commitment, is_noise, normalize, search_terms, unresolved_time,
    ForgetTarget, RememberNote,
};
use super::{now_ms, IMPRESSION_LIMIT};
use activation::{utc_day, ActivityClock};

pub(crate) use recall::{asks_about_chat, dialogue_context, DialogueContext, RecallQuery};

pub(super) type DbResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Clone, Debug)]
pub(crate) struct Store {
    path: PathBuf,
    pool: Arc<Mutex<Vec<Connection>>>,
}

pub(super) struct PooledConnection {
    connection: Option<Connection>,
    read_limited: bool,
    pool: Arc<Mutex<Vec<Connection>>>,
}

impl Deref for PooledConnection {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        self.connection.as_ref().expect("connection taken")
    }
}

impl DerefMut for PooledConnection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.connection.as_mut().expect("connection taken")
    }
}

impl Drop for PooledConnection {
    fn drop(&mut self) {
        let Some(connection) = self.connection.take() else {
            return;
        };
        if !connection.is_autocommit() {
            return;
        }
        if self.read_limited {
            connection.progress_handler(0, None::<fn() -> bool>);
        }
        let mut pool = self.pool.lock().unwrap_or_else(|error| error.into_inner());
        if pool.len() < 4 {
            pool.push(connection);
        }
    }
}

#[derive(Deserialize)]
struct LegacyVault {
    #[serde(default)]
    entries: Vec<LegacyEntry>,
}

#[derive(Deserialize)]
struct LegacyEntry {
    id: String,
    content: String,
    #[serde(default)]
    importance: Option<u8>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    created_at_ms: i64,
    #[serde(default)]
    updated_at_ms: i64,
}

impl Store {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            pool: Arc::new(Mutex::new(Vec::with_capacity(4))),
        }
    }

    pub(crate) fn current() -> DbResult<Self> {
        Self::current_with_deadline(None)
    }

    fn current_with_deadline(deadline: Option<Instant>) -> DbResult<Self> {
        static CURRENT: Mutex<Option<Store>> = Mutex::new(None);
        let root = storage_dir_clone().ok_or("记忆存储尚未初始化")?;
        let path = root.join("memory.sqlite3");
        {
            let current = CURRENT.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(store) = current.as_ref().filter(|store| store.path == path) {
                return Ok(store.clone());
            }
        }
        let store = Self::new(path);
        store.initialize(&root, deadline)?;
        let mut current = CURRENT.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(existing) = current.as_ref().filter(|existing| existing.path == store.path) {
            return Ok(existing.clone());
        }
        *current = Some(store.clone());
        Ok(store)
    }

    #[cfg(test)]
    pub(super) fn at(root: &Path) -> DbResult<Self> {
        let store = Self::new(root.join("memory.sqlite3"));
        store.initialize(root, None)?;
        Ok(store)
    }

    fn initialize(&self, root: &Path, deadline: Option<Instant>) -> DbResult<()> {
        const SCHEMA_VERSION: i64 = 4;
        fs::create_dir_all(root)?;
        let mut connection = Self::configure(Connection::open(&self.path)?, deadline)?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == SCHEMA_VERSION {
            return Ok(());
        }
        if !(0..SCHEMA_VERSION).contains(&version) {
            return Err("记忆数据库版本不受支持".into());
        }
        if version == 0 {
            connection.pragma_update(None, "journal_mode", "WAL")?;
        }
        let migration = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = migration.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match version {
            SCHEMA_VERSION => return Ok(()),
            0 => migration.execute_batch(include_str!("schema.sql"))?,
            1..=3 => (),
            _ => return Err("记忆数据库版本不受支持".into()),
        }
        if version < 2 {
            migration.execute_batch(include_str!("schema_v2.sql"))?;
            let today = utc_day(now_ms()).ok_or("无法读取当前日期")?;
            // Start existing observations at the latest indexed day, without aging them at upgrade.
            migration.execute(
                "UPDATE observations SET engaged_on=coalesce(
               (SELECT max(local_date) FROM memory_activity_days d WHERE d.card_id=observations.card_id AND local_date<=?1),?1)",
                [today],
            )?;
        }
        if version < 3 {
            migration.execute_batch(include_str!("schema_v3.sql"))?;
        }
        migration.execute_batch(include_str!("schema_v4.sql"))?;
        migration.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        migration.commit()?;
        Ok(())
    }

    fn configure(connection: Connection, deadline: Option<Instant>) -> DbResult<Connection> {
        if let Some(deadline) = deadline {
            Self::limit_read(&connection, deadline)?;
        } else {
            connection.busy_timeout(Duration::from_secs(3))?;
        }
        connection.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -8000;",
        )?;
        Ok(connection)
    }

    fn limit_read(connection: &Connection, deadline: Instant) -> DbResult<()> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("记忆读取超时".into());
        }
        connection.busy_timeout(remaining.min(Duration::from_millis(12)))?;
        connection.progress_handler(256, Some(move || Instant::now() >= deadline));
        Ok(())
    }

    fn connect(&self) -> DbResult<PooledConnection> {
        self.connect_with_deadline(None)
    }

    fn connect_with_deadline(&self, deadline: Option<Instant>) -> DbResult<PooledConnection> {
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err("记忆读取超时".into());
        }
        let cached = {
            let mut pool = self.pool.lock().unwrap_or_else(|error| error.into_inner());
            pool.pop()
        };
        let connection = match cached {
            Some(connection) => {
                if let Some(deadline) = deadline {
                    Self::limit_read(&connection, deadline)?;
                } else {
                    connection.busy_timeout(Duration::from_secs(3))?;
                }
                connection
            }
            None => Self::configure(
                Connection::open_with_flags(
                    &self.path,
                    OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )?,
                deadline,
            )?,
        };
        Ok(PooledConnection {
            connection: Some(connection),
            read_limited: deadline.is_some(),
            pool: Arc::clone(&self.pool),
        })
    }

    fn write<T: Default>(
        &self,
        request: Option<u32>,
        operation: impl FnOnce(&Transaction<'_>) -> DbResult<T>,
    ) -> DbResult<T> {
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if request_tasks::cancelled(request) {
            return Ok(T::default());
        }
        let result = operation(&transaction)?;
        if request_tasks::cancelled(request) {
            return Ok(T::default());
        }
        transaction.commit()?;
        Ok(result)
    }

    fn legacy_path(&self, card_id: &str) -> DbResult<PathBuf> {
        let clean: String = card_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            .collect();
        if clean != card_id || clean.is_empty() {
            return Err("角色 ID 无效".into());
        }
        Ok(self
            .path
            .with_file_name("memories")
            .join(format!("{card_id}.json")))
    }

    pub(crate) fn ensure_role(&self, card_id: &str) -> DbResult<()> {
        let connection = self.connect()?;
        let flags: Option<(bool, bool)> = connection
            .query_row(
                "SELECT migrated, deleted FROM role_memory WHERE card_id = ?1",
                [card_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if flags == Some((true, false)) {
            return Ok(());
        }
        if flags.is_some_and(|(_, deleted)| deleted) {
            return Err("该角色已删除".into());
        }
        let legacy_path = self.legacy_path(card_id)?;
        let mut legacy = match fs::read(&legacy_path) {
            Ok(bytes) => match serde_json::from_slice::<LegacyVault>(&bytes) {
                Ok(vault) => vault.entries,
                Err(_) => {
                    // The legacy source stays intact. Keep a unique backup of malformed bytes.
                    crate::atomic_file::write_unique(&legacy_path, "corrupt", &bytes)?;
                    Vec::new()
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error.into()),
        };
        legacy.sort_by_key(|entry| (entry.pinned, entry.updated_at_ms));
        self.write(None, |tx| {
            let inserted = tx.execute("INSERT OR IGNORE INTO role_memory(card_id, migrated) VALUES (?1, 1)", [card_id])?;
            if inserted == 0 {
                let deleted: bool = tx.query_row("SELECT deleted FROM role_memory WHERE card_id = ?1", [card_id], |r| r.get(0))?;
                return if deleted { Err("该角色已删除".into()) } else { Ok(()) };
            }
            let mut seen = std::collections::HashSet::new();
            let today = utc_day(now_ms()).ok_or("无法读取当前日期")?;
            for entry in legacy.into_iter().rev() {
                let text = entry.content.trim();
                let normalized = normalize(text);
                if text.chars().count() > 180 || normalized.chars().count() < 3 || is_noise(text)
                    || unresolved_time(text) || !seen.insert(normalized.clone()) || entry.id.is_empty()
                { continue; }
                tx.execute(
                    "INSERT OR IGNORE INTO observations(card_id, note_id, topic, content, normalized, terms, importance, pinned, created_at_ms, updated_at_ms, source_at_ms, expires_on, engaged_on)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10,?11,?12)",
                    params![card_id, entry.id, format!("legacy:{normalized}"), text, normalized, index_terms(text), entry.importance.unwrap_or(3).clamp(1,5), entry.pinned, entry.created_at_ms, entry.updated_at_ms, is_commitment(text).then(|| absolute_dates(text).last().cloned()).flatten(),today],
                )?;
            }
            if !seen.is_empty() { dirty_role(tx, card_id, now_ms(), seen.len() as u32, false)?; }
            Ok(())
        })
    }

    pub(crate) fn count_entries(&self, card_id: &str) -> DbResult<u32> {
        let count = self.connect()?.query_row(
            "SELECT count(*) FROM observations WHERE card_id=?1",
            [card_id],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    pub(crate) fn vault(
        &self,
        card_id: &str,
        name: &str,
        today: &str,
    ) -> DbResult<CharacterMemoryVaultDto> {
        valid_day(today)?;
        self.ensure_role(card_id)?;
        let mut connection = self.connect()?;
        let snapshot = connection.transaction()?;
        let (summary, updated_at_ms, cutoff): (String, i64, i64) = snapshot.query_row(
            "SELECT impression,updated_at_ms,cleared_at_ms FROM role_memory WHERE card_id=?1 AND deleted=0",
            [card_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let activity = ActivityClock::read(&snapshot, card_id, today)?;
        let entries = {
            let mut statement = snapshot.prepare_cached(
                "SELECT note_id, content, importance, pinned, created_at_ms, updated_at_ms,
                        state='active' AND (expires_on IS NULL OR expires_on>=?2) AS current,
                        engaged_on,recall_days,manually_archived
                 FROM observations WHERE card_id=?1 ORDER BY current DESC, pinned DESC, created_at_ms DESC, row_id DESC",
            )?;
            let entries = statement
                .query_map(params![card_id, today], |row| {
                    let pinned = row.get(3)?;
                    let strength =
                        activity.strength(pinned, row.get_ref(7)?.as_str()?, row.get(8)?);
                    Ok(MemoryEntryDto {
                        id: row.get(0)?,
                        content: row.get(1)?,
                        importance: row.get(2)?,
                        pinned,
                        created_at_ms: row.get(4)?,
                        updated_at_ms: row.get(5)?,
                        active: row.get(6)?,
                        activation: MemoryActivation::from_strength(strength, row.get(9)?),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            entries
        };
        let count = snapshot.query_row(
            "SELECT count(*) FROM chat_messages m JOIN conversations c USING(conversation_id)
             WHERE c.card_id=?1 AND m.starts_turn=1 AND m.position<c.observed_count
             AND (?2=0 OR m.sent_at_ms>?2)",
            params![card_id, cutoff],
            |row| row.get(0),
        )?;
        Ok(CharacterMemoryVaultDto {
            card_id: card_id.to_owned(),
            card_name: name.to_owned(),
            summary,
            impression_limit: IMPRESSION_LIMIT as u32,
            entries,
            recent_background: history::recent_background(&snapshot, card_id, today)?,
            updated_at_ms,
            total_turns_ingested: count,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn save_note(
        &self,
        card_id: &str,
        entry_id: Option<&str>,
        text: &str,
        importance: u8,
        pin: bool,
        today: &str,
        at: i64,
    ) -> DbResult<()> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > 180 || !(1..=5).contains(&importance) {
            return Err("记忆内容或重要度无效".into());
        }
        valid_day(today)?;
        self.ensure_role(card_id)?;
        self.write(None, |tx| {
            let normalized = normalize(text);
            if let Some(id) = entry_id {
                // Preserve the note's topic but veto its old evidence in rolling and FTS recall.
                let (topic, created, archived): (String, i64, bool) = tx.query_row(
                    "SELECT topic, created_at_ms,manually_archived FROM observations
                     WHERE card_id=?1 AND note_id=?2 AND state='active' AND (expires_on IS NULL OR expires_on>=?3)",
                    params![card_id, id, today], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                ).optional()?.ok_or("这条记忆已变更")?;
                let next = next_note_id(tx, card_id)?;
                retire_note(tx, card_id, id, Some(&next), at)?;
                tx.execute("INSERT INTO observations(card_id,note_id,topic,content,normalized,terms,importance,pinned,created_at_ms,updated_at_ms,source_at_ms,engaged_on,manually_archived)
                            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10,?11,?12)",
                    params![card_id,next,topic,text,normalized,index_terms(text),importance,pin,created,at,today,archived && !pin])?;
            } else {
                let duplicate: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM observations WHERE card_id=?1 AND normalized=?2 AND state='active')", params![card_id,normalized], |r| r.get(0))?;
                if duplicate { return Ok(()); }
                let id = next_note_id(tx, card_id)?;
                tx.execute("INSERT INTO observations(card_id,note_id,topic,content,normalized,terms,importance,pinned,created_at_ms,updated_at_ms,source_at_ms,engaged_on)
                            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?9,?9,?10)",
                    params![card_id,id,format!("manual:{id}"),text,normalized,index_terms(text),importance,pin,at,today])?;
            }
            dirty_role(tx, card_id, at, 1, entry_id.is_some())
        })
    }

    pub(crate) fn remember(
        &self,
        card: &str,
        notes: Vec<RememberNote>,
        user_text: &str,
        today: &str,
        source_at: i64,
        request: Option<u32>,
    ) -> DbResult<()> {
        valid_day(today)?;
        self.ensure_role(card)?;
        let at = now_ms();
        self.write(request, |tx| {
            let cutoff: i64 = tx.query_row(
                "SELECT cleared_at_ms FROM role_memory WHERE card_id=?1 AND deleted=0",
                [card],
                |row| row.get(0),
            )?;
            if cutoff != 0 && source_at <= cutoff {
                return Ok(());
            }
            let mut changed = false;
            let mut invalidate = false;
            for note in notes.into_iter().filter_map(|note| note.grounded(user_text, today)) {
                let normalized = normalize(&note.fact);
                let current: Option<(String, String, String, bool, i64, bool, bool)> = tx.query_row(
                    "SELECT note_id,topic,normalized,pinned,source_at_ms,explicit,manually_archived FROM observations
                     WHERE card_id=?1 AND state='active' AND (topic=?2 OR normalized=?3)
                     ORDER BY topic=?2 DESC,updated_at_ms DESC LIMIT 1",
                    params![card,note.topic,normalized],
                    |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?,row.get(6)?)),
                ).optional()?;
                let mut pinned = false;
                if let Some((old_id, topic, old_text, was_pinned, previous, explicit, archived)) = current.as_ref() {
                    if *previous > source_at {
                        continue;
                    }
                    if topic == &note.topic && old_text == &normalized && *explicit && !*archived {
                        if *previous < source_at {
                            tx.execute(
                                "UPDATE observations SET source_at_ms=?3, updated_at_ms=?4, engaged_on=max(engaged_on,?5)
                                 WHERE card_id=?1 AND note_id=?2",
                                params![card,old_id,source_at,at,today],
                            )?;
                            changed = true;
                        }
                        continue;
                    }
                    pinned = *was_pinned;
                    invalidate |= topic == &note.topic && old_text != &normalized;
                }
                let id = next_note_id(tx, card)?;
                if let Some((old_id, ..)) = current {
                    retire_note(tx, card, &old_id, Some(&id), at)?;
                }
                tx.execute(
                    "INSERT INTO observations(card_id,note_id,topic,content,normalized,terms,importance,pinned,
                        created_at_ms,updated_at_ms,source_at_ms,engaged_on,explicit,expires_on)
                     VALUES(?1,?2,?3,?4,?5,?6,5,?7,?8,?9,?8,?10,1,?11)",
                    params![card,id,note.topic,note.fact,normalized,note.request_terms(user_text),pinned,source_at,at,today,note.expires_on],
                )?;
                changed = true;
            }
            if changed {
                // Invalidate a stale Reflector plan without scheduling a new model call.
                dirty_role(tx, card, at, 0, invalidate)?;
            }
            Ok(())
        })
    }

    pub(crate) fn forget(
        &self,
        card: &str,
        target: &ForgetTarget<'_>,
        today: &str,
        source_at: i64,
        request: Option<u32>,
    ) -> DbResult<bool> {
        valid_day(today)?;
        let at = now_ms();
        self.write(request, |tx| {
            let mut query = tx.prepare_cached(
                "SELECT o.note_id,o.topic,o.content FROM observations o JOIN role_memory r USING(card_id)
                 WHERE o.card_id=?1 AND o.state='active' AND o.manually_archived=0
                   AND o.source_at_ms<=?2 AND r.deleted=0
                   AND (r.cleared_at_ms=0 OR r.cleared_at_ms<?2)",
            )?;
            let rows = query.query_map(params![card, source_at], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
            })?;
            let mut matched = None;
            for row in rows {
                let (id, topic, text) = row?;
                if target.matches(&topic) || target.matches(&text) {
                    if matched.is_some() {
                        return Ok(false);
                    }
                    matched = Some(id);
                }
            }
            let Some(id) = matched else { return Ok(false) };
            tx.execute(
                "UPDATE observations SET manually_archived=1,pinned=0,updated_at_ms=?3
                 WHERE card_id=?1 AND note_id=?2",
                params![card, id, at],
            )?;
            // Explicit notes have no history message ID. Associate the indexed
            // source, when present, using the original user message timestamp.
            tx.execute(
                "INSERT OR IGNORE INTO repeated_evidence(card_id,note_id,conversation_id,message_id)
                 SELECT o.card_id,o.note_id,c.conversation_id,m.message_id
                 FROM observations o JOIN conversations c USING(card_id)
                 JOIN chat_messages m USING(conversation_id)
                 WHERE o.card_id=?1 AND o.note_id=?2 AND o.explicit=1 AND o.source_at_ms>0
                   AND m.sent_at_ms=o.source_at_ms AND m.is_user=1",
                params![card,id],
            )?;
            let histories = {
                let mut query = tx.prepare_cached(
                    "SELECT conversation_id,retained_start,rolling_summary FROM conversations
                     WHERE card_id=?1 AND deleted=0 AND rolling_summary<>'[]'",
                )?;
                let rows = query.query_map([card], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?, row.get::<_, String>(2)?))
                })?.collect::<Result<Vec<_>, _>>()?;
                rows
            };
            for (conversation, retained, summary) in histories {
                let mut threads = history::usable_threads(tx, &conversation, card, &summary, today, retained)?;
                threads.retain(|thread| !target.matches(&thread.text));
                let updated = serde_json::to_string(&threads)?;
                if updated != summary {
                    tx.execute(
                        "UPDATE conversations SET rolling_summary=?2 WHERE conversation_id=?1",
                        params![conversation, updated],
                    )?;
                }
            }
            // A running Observer could otherwise restore a thread from its old snapshot.
            tx.execute("UPDATE role_memory SET epoch=epoch+1 WHERE card_id=?1", [card])?;
            dirty_role(tx, card, at, 1, true)?;
            Ok(true)
        })
    }

    pub(crate) fn set_impression(&self, card_id: &str, summary: &str, at: i64) -> DbResult<()> {
        let summary = summary.trim();
        if summary.chars().count() > IMPRESSION_LIMIT {
            return Err(format!("核心印象最多 {IMPRESSION_LIMIT} 字").into());
        }
        self.ensure_role(card_id)?;
        self.write(None, |tx| {
            tx.execute("UPDATE role_memory SET impression=?2, manual_impression=1,
                   revision=revision+1, updated_at_ms=max(updated_at_ms+1,?3) WHERE card_id=?1 AND deleted=0", params![card_id, summary, at])?;
            Ok(())
        })
    }

    pub(crate) fn pin(&self, card_id: &str, id: &str, today: &str, at: i64) -> DbResult<()> {
        valid_day(today)?;
        self.write(None, |tx| {
            if tx.execute("UPDATE observations SET pinned=NOT pinned, updated_at_ms=?3,engaged_on=?4,manually_archived=0
                          WHERE card_id=?1 AND note_id=?2 AND state='active' AND (expires_on IS NULL OR expires_on>=?4)",
                          params![card_id,id,at,today])? != 1 {
                return Err("这条记忆已变更".into());
            }
            dirty_role(tx, card_id, at, 1, false)
        })
    }

    pub(crate) fn set_note_archived(
        &self,
        card_id: &str,
        id: &str,
        archived: bool,
        today: &str,
        at: i64,
    ) -> DbResult<()> {
        valid_day(today)?;
        self.write(None, |tx| {
            if tx.execute("UPDATE observations SET manually_archived=?3,pinned=pinned AND NOT ?3,
                            engaged_on=?4,updated_at_ms=?5
                           WHERE card_id=?1 AND note_id=?2 AND state='active' AND (expires_on IS NULL OR expires_on>=?4)",
                          params![card_id,id,archived,today,at])? != 1 {
                return Err("这条记忆已变更".into());
            }
            dirty_role(tx, card_id, at, 0, false)
        })
    }

    pub(crate) fn remove_note(&self, card_id: &str, id: &str, at: i64) -> DbResult<()> {
        self.write(None, |tx| {
            if !retire_note(tx, card_id, id, None, at)? {
                return Err("这条记忆已变更".into());
            }
            dirty_role(tx, card_id, at, 1, true)
        })
    }

    pub(crate) fn clear_role(&self, card_id: &str, at: i64) -> DbResult<()> {
        self.ensure_role(card_id)?;
        self.write(None, |tx| {
            tx.execute("DELETE FROM observations WHERE card_id=?1", [card_id])?;
            tx.execute("DELETE FROM memory_activity_days WHERE card_id=?1", [card_id])?;
            tx.execute("UPDATE role_memory SET impression='', manual_impression=0, epoch=epoch+1,
                cleared_at_ms=?2, dirty=0, revision=revision+1, updated_at_ms=max(updated_at_ms+1, ?2) WHERE card_id=?1 AND deleted=0", params![card_id, at])?;
            tx.execute("UPDATE conversations SET rolling_summary='[]',
                observed_count=max(observed_count,ready_count) WHERE card_id=?1", [card_id])?;
            Ok(())
        })?;
        self.discard_legacy(card_id)
    }

    pub(crate) fn delete_role(&self, card_id: &str) -> DbResult<()> {
        self.write(None, |tx| {
            tx.execute("DELETE FROM conversations WHERE card_id=?1", [card_id])?;
            tx.execute("DELETE FROM observations WHERE card_id=?1", [card_id])?;
            tx.execute(
                "DELETE FROM memory_activity_days WHERE card_id=?1",
                [card_id],
            )?;
            tx.execute(
                "INSERT INTO role_memory(card_id,migrated,deleted) VALUES(?1,1,1)
                ON CONFLICT(card_id) DO UPDATE SET deleted=1, impression='', epoch=epoch+1",
                [card_id],
            )?;
            Ok(())
        })?;
        self.discard_legacy(card_id)
    }

    fn discard_legacy(&self, card_id: &str) -> DbResult<()> {
        match fs::remove_file(self.legacy_path(card_id)?) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

fn touch_vault(tx: &Connection, card_id: &str, at: i64) -> DbResult<()> {
    tx.execute("UPDATE role_memory SET updated_at_ms=max(updated_at_ms+1,?2) WHERE card_id=?1 AND deleted=0",
        params![card_id, at])?;
    Ok(())
}

fn dirty_role(
    tx: &Connection,
    card_id: &str,
    at: i64,
    changes: u32,
    invalidate_impression: bool,
) -> DbResult<()> {
    tx.execute("UPDATE role_memory SET revision=revision+1, dirty=dirty+?3, updated_at_ms=max(updated_at_ms+1,?2),
        impression=CASE WHEN ?4 AND NOT manual_impression THEN '' ELSE impression END WHERE card_id=?1 AND deleted=0",
        params![card_id, at, changes, invalidate_impression])?;
    Ok(())
}

fn retire_note(
    tx: &Connection,
    card_id: &str,
    id: &str,
    keep: Option<&str>,
    at: i64,
) -> DbResult<bool> {
    let updated = tx.execute(
        "UPDATE observations SET state='superseded',superseded_by=?3,updated_at_ms=?4
        WHERE card_id=?1 AND note_id=?2 AND state='active'",
        params![card_id, id, keep, at],
    )?;
    Ok(updated != 0)
}

fn index_terms(text: &str) -> String {
    search_terms(text).into_iter().collect::<Vec<_>>().join(" ")
}

fn next_note_id(tx: &Connection, card_id: &str) -> DbResult<String> {
    for _ in 0..4 {
        use ring::rand::{SecureRandom, SystemRandom};
        let mut random = [0u8; 12];
        SystemRandom::new()
            .fill(&mut random)
            .map_err(|_| "无法生成记忆 ID")?;
        let id = random
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM observations WHERE card_id=?1 AND note_id=?2)",
            params![card_id, id],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(id);
        }
    }
    Err("无法分配记忆 ID".into())
}

fn valid_day(value: &str) -> DbResult<&str> {
    if date(value).is_some() {
        Ok(value)
    } else {
        Err("本地日期无效".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recall_deadline_interrupts_sql_and_releases_the_connection() {
        let root = std::env::temp_dir().join(next_test_root());
        fs::create_dir(&root).unwrap();
        let store = Store::at(&root).unwrap();
        let start = Instant::now();
        let limited = store
            .connect_with_deadline(Some(start + Duration::from_millis(30)))
            .unwrap();
        let error = limited.query_row(
            "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<1000000000)
             SELECT sum(x) FROM n",
            [],
            |row| row.get::<_, i64>(0),
        ).unwrap_err();
        assert_eq!(error.sqlite_error_code(), Some(rusqlite::ErrorCode::OperationInterrupted));
        drop(limited);
        assert!(start.elapsed() < Duration::from_secs(2));
        let normal = store.connect().unwrap();
        assert_eq!(normal.query_row("SELECT 1", [], |row| row.get::<_, i64>(0)).unwrap(), 1);
        drop(normal);
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn schema_upgrade_preserves_notes_and_rejects_future_versions() {
        let root = std::env::temp_dir().join(next_test_root());
        fs::create_dir(&root).unwrap();
        let connection = Connection::open(root.join("memory.sqlite3")).unwrap();
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .unwrap();
        connection
            .execute_batch(include_str!("schema.sql"))
            .unwrap();
        connection
            .execute_batch("INSERT INTO role_memory(card_id,migrated) VALUES('fixture',1);
                INSERT INTO conversations(conversation_id,card_id) VALUES('chat','fixture');
                INSERT INTO observations(card_id,note_id,topic,content,normalized,terms,importance,pinned,created_at_ms,updated_at_ms)
                VALUES('fixture','note','tea','I prefer mint tea.','ipreferminttea','mint tea',3,1,10,10);
                INSERT INTO chat_messages(conversation_id,position,message_id,is_user,starts_turn,content,image_count,recalled,sent_at_ms,local_date,searchable,terms)
                VALUES('chat',0,'u1',1,1,'mint tea',0,0,1,'2026-10-01','',''),
                      ('chat',1,'u2',1,0,'another tea',0,0,2,'2026-10-01','',''),
                      ('chat',2,'a3',0,0,'reply',0,0,3,'2026-10-02','',''),
                      ('chat',3,'u4',1,0,'recalled',0,1,4,'2026-10-03','','');
                PRAGMA user_version=1")
            .unwrap();
        drop(connection);

        let store = Store::at(&root).unwrap();
        let connection = store.connect().unwrap();
        let (version, activity_count, pinned, archived): (i64, i64, bool, bool) = connection.query_row(
            "SELECT (SELECT user_version FROM pragma_user_version), (SELECT count(*) FROM memory_activity_days),pinned,manually_archived
             FROM observations WHERE card_id='fixture' AND note_id='note'", [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        ).unwrap();
        assert_eq!(
            (version, activity_count, pinned, archived),
            (4, 1, true, false)
        );
        let plan: String = connection.query_row(
            "EXPLAIN QUERY PLAN SELECT row_id FROM observations WHERE card_id='fixture' AND state='active' AND normalized='ipreferminttea' LIMIT 1",
            [], |row| row.get(3),
        ).unwrap();
        assert!(plan.contains("observations_active_normalized"));
        assert_eq!(
            store
                .context("fixture", None, 0, "2026-12-01", "mint tea")
                .unwrap()
                .observations,
            ["I prefer mint tea."]
        );
        connection.pragma_update(None, "user_version", 5).unwrap();
        assert!(Store::at(&root).is_err());
        drop(connection);
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn v2_time_backfill_keeps_history_checkpoint_and_observation_evidence() {
        use crate::api::character_memory::MemoryHistorySyncDto;
        use crate::chat_time::parse_message_time;

        let root = std::env::temp_dir().join(next_test_root());
        fs::create_dir(&root).unwrap();
        let at = parse_message_time(Some("2026-12-01T13:05:00+14:00"))
            .unwrap()
            .timestamp_millis();
        {
            let old = Connection::open(root.join("memory.sqlite3")).unwrap();
            old.execute_batch(include_str!("schema.sql")).unwrap();
            old.execute_batch(include_str!("schema_v2.sql")).unwrap();
            old.execute_batch("PRAGMA user_version=2;
                INSERT INTO role_memory(card_id,migrated) VALUES('fixture',1);
                INSERT INTO conversations(conversation_id,card_id,indexed_count,last_message_id,history_version,retained_start)
                VALUES('chat','fixture',1,'first',8,1);
                INSERT INTO observations(card_id,note_id,topic,content,normalized,terms,importance,pinned,created_at_ms,updated_at_ms,source_conversation,source_message)
                VALUES('fixture','note','tea','用户喜欢焙茶。','用户喜欢焙茶','焙茶',4,1,10,10,'chat','first');").unwrap();
            old.execute("INSERT INTO chat_messages(row_id,conversation_id,position,message_id,is_user,starts_turn,content,image_count,recalled,sent_at_ms,local_date,searchable,terms)
                         VALUES(20,'chat',0,'first',1,1,'第一行里只有纸月亮。',0,0,?1,'2026-12-01','','')", [at]).unwrap();
        }
        let store = Store::at(&root).unwrap();
        let initial = store.checkpoint("chat", "fixture").unwrap();
        assert_eq!(initial.timed_count, 0);
        let sync = || MemoryHistorySyncDto {
            conversation_id: "chat".into(), card_id: "fixture".into(),
            expected_count: initial.indexed_count,
            expected_last_id: initial.last_message_id.clone(),
            expected_history_version: initial.history_version,
            reset: false, messages: Vec::new(), expected_timed_count: 0, local_minutes: vec![Some(785)],
        };
        let checkpoint = store.sync_history(sync(), at).unwrap().unwrap();
        assert_eq!(checkpoint.timed_count, 1);
        assert_eq!(checkpoint.history_version, initial.history_version);
        assert_eq!(checkpoint.retained_start, 1);
        assert!(store.sync_history(sync(), at).unwrap().is_none());
        let conn = store.connect().unwrap();
        let observed: u32 = conn.query_row(
            "SELECT observed_count FROM conversations WHERE conversation_id='chat'",
            [],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(observed, 1);
        let untouched: (i64, String, u32) = conn.query_row(
            "SELECT m.row_id,o.source_message,m.local_minute FROM chat_messages m
             JOIN observations o ON o.source_conversation=m.conversation_id AND o.source_message=m.message_id WHERE m.row_id=20",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        assert_eq!(untouched, (20, "first".into(), 785));
        let context = store.context("fixture", Some("fresh"), 0, "2026-12-02", "昨天下午那段聊天第一句话是什么？").unwrap();
        let recall = serde_json::to_value(context.dialogue_quotes).unwrap();
        assert_eq!(recall["lines"][0]["at"], "2026-12-01 13:05");
        drop(conn);
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancellation_before_commit_rolls_back_the_write() {
        let root = std::env::temp_dir().join(next_test_root());
        let store = Store::at(&root).unwrap();
        let request = request_tasks::start();
        let committed = store
            .write(Some(request), |tx| {
                tx.execute("INSERT INTO role_memory(card_id) VALUES ('cancelled')", [])?;
                request_tasks::cancel(request);
                Ok(true)
            })
            .unwrap();
        assert!(!committed);
        let count: i64 = store
            .connect()
            .unwrap()
            .query_row("SELECT count(*) FROM role_memory", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    fn next_test_root() -> String {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        format!(
            "luna-store-{}-{}-{}",
            std::process::id(),
            now_ms(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )
    }
}
