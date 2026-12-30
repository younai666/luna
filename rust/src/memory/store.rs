//! SQLite storage layer index (`memory.sqlite3`):
//! - `migration`: schema upgrades up to `SCHEMA_VERSION` (DDL in `store/*.sql`).
//! - `records`: note CRUD, `portrait_status`, `vault`, review resolution, and role clear/delete.
//! - `history`: conversation sync, retractions, rolling background, and hidden source guards.
//! - `maintenance`: incremental observer planning/commits and `portrait_source()` eligibility SQL.
//! - `proactive`: proactive check-in context summaries and stored chat turn lookups.
//! - `transfer`: portable memory import preview, batch tracking, undo, and export.
//!
//! Connection pool leases enforce `foreign_keys=ON`, `secure_delete=ON`, and bounded read deadlines.

mod history;
mod maintenance;
mod migration;
pub(crate) use migration::SCHEMA_VERSION;
#[cfg(test)]
pub(crate) use migration::{
    remove_group_memory_schema_for_test, remove_group_social_schema_for_test,
    remove_memory_context_schema_for_test,
};
mod proactive;
mod records;
mod transfer;

pub(crate) use proactive::{ProactiveMemorySummary, RoleProactiveContext};
#[cfg(test)]
pub(crate) use proactive::StoredChatTurn;

use std::fs;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OpenFlags, Transaction, TransactionBehavior};

use crate::api::provider_config::storage_dir_clone;
use crate::request_tasks;

use super::calendar::day;
use super::expressions::{select as select_expressions, ExpressionCooldowns, ExpressionHabit, ExpressionScope};
use super::lifecycle::{Event, State};

pub(super) use history::{background, history, recent_states, visible_threads};
pub(in crate::memory) use maintenance::portrait_source;
pub(in crate::memory) use records::{impression, portrait_status, Memory, ROW_FIELDS};

pub(crate) type DbResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const BUSY_TIMEOUT: Duration = Duration::from_secs(3);

type RecentAssociations = std::collections::HashMap<(String, i64, String), Instant>;

#[derive(Clone, Debug)]
pub(crate) struct Store {
    path: Arc<PathBuf>,
    idle: Arc<Mutex<Vec<Connection>>>,
    associations: Arc<Mutex<RecentAssociations>>,
    expressions: Arc<Mutex<ExpressionCooldowns>>,
}

pub(super) struct Lease<'a> {
    connection: Option<Connection>,
    idle: &'a Mutex<Vec<Connection>>,
}

impl Deref for Lease<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.connection.as_ref().expect("leased SQLite connection")
    }
}

impl DerefMut for Lease<'_> {
    fn deref_mut(&mut self) -> &mut Connection {
        self.connection.as_mut().expect("leased SQLite connection")
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let mut connection = self.connection.take().expect("leased SQLite connection");
        let _ = connection.progress_handler(0, None::<fn() -> bool>);
        let mut idle = self.idle.lock().expect("memory connection pool");
        if connection.is_autocommit() && idle.len() < 4 {
            idle.push(connection);
        }
    }
}

impl Store {
    pub(crate) fn select_expressions(
        &self,
        conn: &Connection,
        scope: ExpressionScope,
        scope_id: &str,
        query_text: &str,
    ) -> DbResult<Vec<ExpressionHabit>> {
        select_expressions(conn, &self.expressions, scope, scope_id, query_text)
    }

    pub(crate) fn clear_expression_cooldown(&self, scope: ExpressionScope, scope_id: &str) {
        self.expressions
            .lock()
            .expect("expression cooldowns")
            .clear_scope(scope, scope_id);
    }

    pub(super) fn allow_association(&self, card: &str, epoch: i64, topic: &str) -> bool {
        let mut recent = self.associations.lock().expect("association cooldown");
        let now = Instant::now();
        recent.retain(|_, at| now.duration_since(*at) < Duration::from_secs(90));
        match recent.entry((card.to_owned(), epoch, topic.to_owned())) {
            std::collections::hash_map::Entry::Occupied(_) => false,
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(now);
                true
            }
        }
    }

    pub(crate) fn current() -> DbResult<Self> {
        Self::current_with_deadline(None)
    }

    pub(crate) fn current_with_deadline(_deadline: Option<Instant>) -> DbResult<Self> {
        static CURRENT: Mutex<Option<Store>> = Mutex::new(None);
        let root = storage_dir_clone().ok_or("记忆存储尚未初始化")?;
        let path = root.join("memory.sqlite3");
        // Serialize first open and schema upgrades in-process so concurrent cold-start
        // readers cannot race into SQLITE_BUSY during v26 -> v27 migration. Callers
        // enforce their read deadline on the leased connection after open finishes.
        let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(store) = current.as_ref().filter(|store| *store.path == path) {
            return Ok(store.clone());
        }
        let opened = Self::open(path)?;
        *current = Some(opened.clone());
        Ok(opened)
    }

    fn open(path: PathBuf) -> DbResult<Self> {
        fs::create_dir_all(path.parent().expect("memory database parent directory"))?;
        let mut connection = Connection::open(&path)?;
        // Never attach a caller's short recall deadline before migration completes.
        configure(&mut connection, None)?;
        migration::upgrade(&mut connection)?;
        ensure_optional_indexes(&connection)?;
        Ok(Self {
            path: Arc::new(path),
            idle: Arc::new(Mutex::new(vec![connection])),
            associations: Default::default(),
            expressions: Default::default(),
        })
    }

    pub(crate) fn at(root: &Path) -> DbResult<Self> {
        Self::open(root.join("memory.sqlite3"))
    }

    pub(crate) fn read_with<T>(
        &self,
        read: impl FnOnce(&Connection) -> DbResult<T>,
    ) -> DbResult<T> {
        let conn = self.connect(None)?;
        read(&conn)
    }

    pub(crate) fn data_dir(&self) -> &std::path::Path {
        self.path.parent().expect("memory database parent directory")
    }

    pub(crate) fn read_current_with_deadline<T>(
        deadline: Instant,
        read: impl FnOnce(&Connection) -> DbResult<T>,
    ) -> DbResult<T> {
        Self::current_with_deadline(Some(deadline))?.read_with_deadline(deadline, read)
    }

    pub(crate) fn read_with_deadline<T>(
        &self,
        deadline: Instant,
        read: impl FnOnce(&Connection) -> DbResult<T>,
    ) -> DbResult<T> {
        let conn = self.connect(Some(deadline))?;
        read(&conn)
    }

    pub(crate) fn write_with<T>(
        &self,
        write: impl FnOnce(&Transaction<'_>) -> DbResult<T>,
    ) -> DbResult<T> {
        self.write(None, write)
    }

    pub(super) fn connect(&self, deadline: Option<Instant>) -> DbResult<Lease<'_>> {
        let idle = self.idle.lock().expect("memory connection pool").pop();
        let connection = match idle {
            Some(mut connection) => {
                limit(&mut connection, deadline)?;
                connection
            }
            None => {
                let mut connection = Connection::open_with_flags(
                    self.path.as_path(),
                    OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )?;
                configure(&mut connection, deadline)?;
                connection
            }
        };
        Ok(Lease {
            connection: Some(connection),
            idle: &self.idle,
        })
    }

    pub(crate) fn write<T>(
        &self,
        request: Option<u32>,
        write: impl FnOnce(&Transaction<'_>) -> DbResult<T>,
    ) -> DbResult<T> {
        if request_tasks::cancelled(request) {
            return Err("记忆操作已取消".into());
        }
        let mut conn = self.connect(None)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = write(&tx)?;
        request_tasks::commit_if_active(request, || tx.commit()).ok_or("记忆操作已取消")??;
        Ok(result)
    }
}

fn limit(conn: &mut Connection, deadline: Option<Instant>) -> DbResult<()> {
    if let Some(deadline) = deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("记忆读取超时".into());
        }
        conn.busy_timeout(remaining.min(Duration::from_millis(10)))?;
        conn.progress_handler(256, Some(move || Instant::now() >= deadline))?;
    } else {
        conn.busy_timeout(BUSY_TIMEOUT)?;
    }
    Ok(())
}

fn ensure_optional_indexes(conn: &Connection) -> DbResult<()> {
    // Optional read-acceleration indexes only: memory schema user_version stays v27.
    conn.execute_batch(
        "DROP INDEX IF EXISTS chat_messages_recalled;
         CREATE INDEX IF NOT EXISTS dream_topic_sources_by_source
            ON dream_topic_sources(card_id,source_type,source_id);
         CREATE INDEX IF NOT EXISTS memories_topic_current
            ON memories(card_id,topic,subject,source_at_ms DESC,row_id DESC,kind,note_id)
            WHERE retired=0 AND archived=0 AND source_scope='dm';
         CREATE INDEX IF NOT EXISTS moment_comments_author_post
            ON moment_comments(post,author,created_ms);",
    )?;
    Ok(())
}

fn configure(conn: &mut Connection, deadline: Option<Instant>) -> DbResult<()> {
    limit(conn, deadline)?;
    conn.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON; PRAGMA synchronous=NORMAL;
         PRAGMA temp_store=MEMORY; PRAGMA cache_size=-8000;
         PRAGMA mmap_size=67108864;",
    )?;
    Ok(())
}

pub(super) fn valid_day(value: &str) -> DbResult<()> {
    day(value).map(|_| ()).ok_or_else(|| "本地日期无效".into())
}

pub(super) fn touch(conn: &Connection, card: &str, at: i64) -> DbResult<()> {
    conn.execute("UPDATE role_memory SET updated_at_ms=max(updated_at_ms+1,?2) WHERE card_id=?1 AND deleted=0",
        params![card,at])?;
    Ok(())
}

pub(super) fn changed(conn: &Connection, card: &str, at: i64) -> DbResult<()> {
    conn.execute(
        "UPDATE role_memory SET revision=revision+1,projection_epoch=projection_epoch+1,updated_at_ms=max(updated_at_ms+1,?2)
                  WHERE card_id=?1 AND deleted=0",
        params![card, at],
    )?;
    Ok(())
}

/// Recomputes materialized `memories.is_current` for a single role using the
/// exact same supersession contract as `continuity::current_state`.
pub(super) fn recompute_card_is_current(conn: &Connection, card: &str) -> DbResult<()> {
    const EXPR: &str = "CASE
            WHEN retired<>0 OR archived<>0 THEN 0
            WHEN source_scope<>'dm' THEN 1
            WHEN (kind<>2 AND event_on IS NULL AND expires_on IS NULL AND NOT EXISTS (
                SELECT 1 FROM note_context x WHERE x.card_id=memories.card_id AND x.note_id=memories.note_id
                AND x.phase IN ('open','closed','boundary','bond'))) THEN 1
            WHEN NOT EXISTS (
                SELECT 1 FROM memories n LEFT JOIN note_context v USING(card_id,note_id)
                WHERE n.card_id=memories.card_id AND n.topic=memories.topic AND n.subject=memories.subject
                AND n.retired=0 AND n.archived=0 AND n.source_scope='dm'
                AND (n.source_at_ms,n.row_id)>(memories.source_at_ms,memories.row_id)
                AND ((n.kind=memories.kind AND (memories.kind=2 OR v.phase IN ('open','closed','boundary','bond')))
                     OR (memories.kind=1 AND v.phase='boundary'))) THEN 1
            ELSE 0
         END";
    conn.execute(
        &format!("UPDATE memories SET is_current = ({EXPR}) WHERE card_id=?1 AND is_current IS NOT ({EXPR})"),
        [card],
    )?;
    Ok(())
}

#[derive(Debug)]
pub(super) struct Activity(Vec<String>);

impl Activity {
    pub fn read(conn: &Connection, card: &str, today: &str) -> DbResult<Self> {
        let mut query = conn.prepare_cached(
            "SELECT local_date FROM memory_activity_days
            WHERE card_id=?1 AND local_date<=?2 ORDER BY local_date DESC LIMIT 160",
        )?;
        let dates = query
            .query_map(params![card, today], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(Self(dates))
    }

    pub fn age(&self, state: State, since: &str) -> State {
        let active_days = self.0.partition_point(|value| value.as_str() > since) as u32;
        state.apply(Event::Decay { active_days })
    }

    pub fn age_until(&self, state: State, since: &str, through: &str) -> State {
        let first = self.0.partition_point(|value| value.as_str() > through);
        let last = self.0.partition_point(|value| value.as_str() > since);
        state.apply(Event::Decay {
            active_days: last.saturating_sub(first) as u32,
        })
    }
}

#[cfg(test)]
mod audit_index_tests {
    use super::*;

    #[test]
    fn optional_indexes_drop_duplicate_add_reverse_index_and_guard_is_current_updates() {
        let dir = std::env::temp_dir().join(format!(
            "luna_store_audit_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::at(&dir).unwrap();
        store
            .write_with(|tx| {
                let version: i64 =
                    tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
                assert_eq!(version, 27);
                let has_recalled_dup: i64 = tx.query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type='index' AND name='chat_messages_recalled'",
                    [],
                    |r| r.get(0),
                )?;
                let has_reverse: i64 = tx.query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type='index' AND name='dream_topic_sources_by_source'",
                    [],
                    |r| r.get(0),
                )?;
                assert_eq!(has_recalled_dup, 0);
                assert_eq!(has_reverse, 1);

                tx.execute(
                    "INSERT INTO role_memory(card_id,migrated,deleted,revoice_pending)
                     VALUES('c1',1,0,0)",
                    [],
                )?;
                tx.execute(
                    "INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                     importance,pinned,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,pending)
                     VALUES('c1','n1',0,1,'manual:meta','','[[MEM]]','[[mem]]','',1,0,1,1,1,'2026-12-01','2026-12-01',0)",
                    [],
                )?;
                assert!(!super::super::consolidation::has_consolidation_notes(tx, "c1", "2026-12-27")?);
                tx.execute(
                    "UPDATE memories SET content='喜欢冬天喝热拿铁', normalized='喜欢冬天喝热拿铁' WHERE card_id='c1' AND note_id='n1'",
                    [],
                )?;
                assert!(super::super::consolidation::has_consolidation_notes(tx, "c1", "2026-12-27")?);

                recompute_card_is_current(tx, "c1")?;
                let first_changes = tx.changes();
                recompute_card_is_current(tx, "c1")?;
                assert_eq!(first_changes, 0);
                assert_eq!(tx.changes(), 0);
                Ok(())
            })
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
