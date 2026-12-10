use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Deserialize;

use super::history::index_message;
use super::{changed, DbResult, Store};
use crate::memory::calendar::{anchor, day, utc_day};
use crate::memory::input::{meta, signal, subject_boundary, Signal, MAX_NOTE, MOMENT_LIFETIME};
use crate::memory::terms::{index, normalize};
use crate::memory::{now_ms, IMPRESSION_LIMIT};

const CHECKIN_SCHEMA_VERSION: i64 = 7;
const HISTORY_VISIBILITY_VERSION: i64 = CHECKIN_SCHEMA_VERSION + 1;
const MEMORY_EVENT_VERSION: i64 = HISTORY_VISIBILITY_VERSION + 1;
const LIVE_CONTEXT_VERSION: i64 = MEMORY_EVENT_VERSION + 1;
const STICKER_LIBRARY_VERSION: i64 = LIVE_CONTEXT_VERSION + 1;
const SCOPED_STICKER_LIBRARY_VERSION: i64 = STICKER_LIBRARY_VERSION + 1;
const GROUP_CHAT_VERSION: i64 = SCOPED_STICKER_LIBRARY_VERSION + 1;
const GROUP_MEMORY_VERSION: i64 = GROUP_CHAT_VERSION + 1;
const GROUP_SOCIAL_VERSION: i64 = GROUP_MEMORY_VERSION + 1;
const GROUP_PROACTIVE_VERSION: i64 = GROUP_SOCIAL_VERSION + 1;
const STICKER_HISTORY_VERSION: i64 = GROUP_PROACTIVE_VERSION + 1;
const MEMORY_CONTEXT_VERSION: i64 = STICKER_HISTORY_VERSION + 1;
const GROUP_PHOTO_DESC_VERSION: i64 = MEMORY_CONTEXT_VERSION + 1;
pub(crate) const SCHEMA_VERSION: i64 = GROUP_PHOTO_DESC_VERSION + 1;

pub(super) fn upgrade(conn: &mut Connection) -> DbResult<()> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version == SCHEMA_VERSION {
        return Ok(());
    }
    if !(0..SCHEMA_VERSION).contains(&version) {
        return Err("记忆数据库版本不受支持".into());
    }
    if version == 0 {
        conn.pragma_update(None, "journal_mode", "WAL")?;
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version == SCHEMA_VERSION {
        return Ok(());
    }
    if version == 0 {
        tx.execute_batch(include_str!("history.sql"))?;
        tx.execute_batch(include_str!("records.sql"))?;
        tx.execute_batch(include_str!("schema_v6.sql"))?;
    } else {
        if version < 5 {
            let now = now_ms();
            let today = utc_day(now).ok_or("无法确定迁移日期")?;
            if version < 2 {
                tx.execute_batch(include_str!("../schema_v2.sql"))?;
                tx.execute("UPDATE observations SET engaged_on=coalesce(
                    (SELECT max(d.local_date) FROM memory_activity_days d WHERE d.card_id=observations.card_id AND d.local_date<=?1),?1)",
                    [&today])?;
            }
            if version < 3 {
                tx.execute_batch(include_str!("../schema_v3.sql"))?;
            }
            if version < 4 {
                tx.execute_batch(include_str!("../schema_v4.sql"))?;
            }
            tx.execute_batch(include_str!("records.sql"))?;
            migrate_observations(&tx, &today, now)?;
            reindex_history(&tx)?;
            tx.execute_batch(
                "
                DROP TABLE repeated_evidence;
                DROP TABLE observation_fts;
                DROP TABLE observations;
                ALTER TABLE role_memory DROP COLUMN dirty;
                UPDATE role_memory SET impression='' WHERE manual_impression=0;
            ",
            )?;
        }
        if version < 6 {
            tx.execute_batch(include_str!("schema_v6.sql"))?;
        }
    }
    // Fresh and pre-v5 databases already used the current records.sql above.
    if (5..7).contains(&version) && !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('memories') WHERE name='followed_up_at_ms')",
        [], |row| row.get::<_, bool>(0),
    )? {
        tx.execute_batch("ALTER TABLE memories ADD COLUMN followed_up_at_ms INTEGER;
            ALTER TABLE memories ADD COLUMN checkin_lease_ms INTEGER;
            ALTER TABLE memories ADD COLUMN checkin_delivery TEXT;")?;
    }
    tx.execute_batch("CREATE INDEX IF NOT EXISTS memories_checkin ON memories(card_id,expires_on)
        WHERE expires_on IS NOT NULL AND followed_up_at_ms IS NULL AND retired=0 AND archived=0;
        CREATE INDEX IF NOT EXISTS memories_checkin_delivery ON memories(card_id,checkin_delivery) WHERE checkin_delivery IS NOT NULL;")?;
    if version < HISTORY_VISIBILITY_VERSION {
        tx.execute_batch(include_str!("history_visibility.sql"))?;
    }
    if version < MEMORY_EVENT_VERSION {
        tx.execute_batch(
            "ALTER TABLE memories ADD COLUMN event_on TEXT;
            ALTER TABLE portrait_sources ADD COLUMN faded_at_reflection INTEGER NOT NULL DEFAULT 0;
            CREATE INDEX memories_event_day ON memories(card_id,coalesce(event_on,expires_on))
            WHERE expires_on IS NOT NULL AND retired=0 AND archived=0;",
        )?;
    }
    if version < LIVE_CONTEXT_VERSION {
        tx.execute(
            "ALTER TABLE character_live_states ADD COLUMN context_json TEXT",
            [],
        )?;
    }
    if version < SCOPED_STICKER_LIBRARY_VERSION {
        if version == STICKER_LIBRARY_VERSION {
            tx.execute_batch("DROP INDEX stickers_order; ALTER TABLE stickers RENAME TO stickers_v11;")?;
        }
        tx.execute_batch(include_str!("stickers.sql"))?;
        if version == STICKER_LIBRARY_VERSION {
            tx.execute_batch(
                "INSERT INTO stickers(sticker_id,file_path,thumb_path,mime_type,is_animated,
                     width,height,sha256,sort_order,created_at_ms)
                 SELECT sticker_id,file_path,thumb_path,mime_type,is_animated,
                     width,height,sha256,sort_order,created_at_ms FROM stickers_v11;
                 DROP TABLE stickers_v11;",
            )?;
        }
    }
    if version < GROUP_CHAT_VERSION {
        tx.execute_batch(include_str!("groups.sql"))?;
    }
    if version < GROUP_MEMORY_VERSION {
        tx.execute_batch(include_str!("group_memory.sql"))?;
    }
    if version < GROUP_SOCIAL_VERSION {
        tx.execute_batch(include_str!("group_social.sql"))?;
    }
    if version < GROUP_PROACTIVE_VERSION {
        tx.execute_batch(include_str!("group_proactive.sql"))?;
    }
    // Earlier S2 validation builds could advance user_version before these
    // side tables existed. Preserve rows in either table if already present.
    tx.execute_batch(include_str!("sticker_history.sql"))?;
    if version < MEMORY_CONTEXT_VERSION {
        tx.execute_batch(
            "ALTER TABLE memories ADD COLUMN self_contained INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE chat_groups ADD COLUMN retained_position INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE chat_groups ADD COLUMN recent_threads TEXT NOT NULL DEFAULT '[]';",
        )?;
    }
    if version < GROUP_PHOTO_DESC_VERSION
        && !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('group_messages') WHERE name='photo_desc')",
            [],
            |row| row.get::<_, bool>(0),
        )?
    {
        tx.execute("ALTER TABLE group_messages ADD COLUMN photo_desc TEXT", [])?;
    }
    if version < SCHEMA_VERSION
        && !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('chat_groups') WHERE name='history_cut_position')",
            [],
            |row| row.get::<_, bool>(0),
        )?
    {
        tx.execute(
            "ALTER TABLE chat_groups ADD COLUMN history_cut_position INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn remove_memory_context_schema_for_test(db: &Connection) -> DbResult<()> {
    db.execute_batch(
        "ALTER TABLE memories DROP COLUMN self_contained;
         ALTER TABLE chat_groups DROP COLUMN retained_position;
         ALTER TABLE chat_groups DROP COLUMN recent_threads;",
    )?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn remove_group_memory_schema_for_test(db: &Connection) -> DbResult<()> {
    remove_group_social_schema_for_test(db)?;
    db.execute_batch(
        "DROP VIEW hidden_group_memory_sources;
         DROP INDEX group_messages_own_recent;
         DROP INDEX memories_group_daily;
         DROP TABLE group_member_relations;
         DROP TABLE group_lore;
         ALTER TABLE chat_groups DROP COLUMN observation_epoch;
         ALTER TABLE chat_groups DROP COLUMN observed_position;",
    )?;
    db.execute_batch(include_str!("history_visibility.sql"))?;
    db.execute_batch(
        "ALTER TABLE memories DROP COLUMN group_summary;
         ALTER TABLE memories DROP COLUMN is_private;
         ALTER TABLE memories DROP COLUMN source_scope;",
    )?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn remove_group_social_schema_for_test(db: &Connection) -> DbResult<()> {
    remove_memory_context_schema_for_test(db)?;
    db.execute_batch(
        "DROP TABLE proactive_group_waves;
         DROP TABLE proactive_group_state;
         DROP TRIGGER group_messages_insert;
         DROP TRIGGER group_messages_delete;
         DROP TRIGGER group_messages_search_update;
         DROP VIEW group_messages_search_content;
         DROP TABLE character_persona_versions;
         ALTER TABLE group_messages DROP COLUMN system_event_type;
         ALTER TABLE group_messages DROP COLUMN message_kind;
         ALTER TABLE chat_groups DROP COLUMN user_group_nickname;
         ALTER TABLE chat_group_members DROP COLUMN persona_hash;
         ALTER TABLE chat_group_members DROP COLUMN participation_ema;
         ALTER TABLE chat_group_members DROP COLUMN participation_at_ms;
         ALTER TABLE chat_group_members DROP COLUMN turns_seen;
         ALTER TABLE chat_group_members DROP COLUMN style_ema_json;
         ALTER TABLE group_active_turns DROP COLUMN mention_hops;",
    )?;
    let sql = include_str!("groups.sql");
    let start = sql.find("CREATE VIEW group_messages_search_content").unwrap();
    let end = sql.find("-- One resumable plan").unwrap();
    // The FTS5 table is still intact. Recreate the legacy view and triggers.
    let fts = sql.find("CREATE VIRTUAL TABLE group_messages_fts").unwrap();
    let triggers = sql.find("CREATE TRIGGER group_messages_insert").unwrap();
    db.execute_batch(&sql[start..fts])?;
    db.execute_batch(&sql[triggers..end])?;
    Ok(())
}

fn migrate_observations(tx: &Connection, today: &str, now: i64) -> DbResult<()> {
    let mut rows = tx.prepare(
        "SELECT card_id,note_id,topic,content,terms,importance,pinned,manually_archived,state,
            created_at_ms,updated_at_ms,source_at_ms,source_conversation,source_message,expires_on,
            engaged_on,recall_days,explicit FROM observations ORDER BY row_id",
    )?;
    let mut source = rows.query([])?;
    let mut insert = tx.prepare_cached(
        "INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,
        normalized,terms,importance,pinned,archived,retired,expires_on,created_at_ms,updated_at_ms,
        source_at_ms,strength_on,evidence_count,evidence_on,pending)
        VALUES(?1,?2,0,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?17,?19)",
    )?;
    let mut add_evidence = tx.prepare_cached(
        "INSERT OR IGNORE INTO memory_evidence(card_id,note_id,conversation_id,message_id)
         SELECT ?1,?2,?3,?4 WHERE ?3 IS NOT NULL AND ?4 IS NOT NULL",
    )?;
    while let Some(row) = source.next()? {
        let card: &str = row.get_ref(0)?.as_str()?;
        let id: &str = row.get_ref(1)?.as_str()?;
        let text: &str = row.get_ref(3)?.as_str()?;
        let pinned: bool = row.get(6)?;
        let retired = row.get_ref(8)?.as_str()? != "active";
        let source_at: i64 = row.get(11)?;
        let conv: Option<String> = row.get(12)?;
        let message: Option<String> = row.get(13)?;
        let expires: Option<String> = row.get(14)?;
        let engaged_on: &str = row.get_ref(15)?.as_str()?;
        let explicit: bool = row.get(17)?;
        if !pinned && (meta(text) || signal(text).is_none()) {
            continue;
        }
        if !pinned && signal(text) == Some(Signal::Moment) {
            if !retired
                && !row.get::<_, bool>(7)?
                && source_at.saturating_add(MOMENT_LIFETIME) > now
            {
                tx.execute("INSERT OR IGNORE INTO recent_states(card_id,conversation_id,message_id,content,expires_at_ms)
                    SELECT ?1,c.conversation_id,m.message_id,?4,?5 FROM conversations c JOIN chat_messages m USING(conversation_id)
                    WHERE c.card_id=?1 AND c.conversation_id=?2 AND m.message_id=?3 AND c.deleted=0 AND m.recalled=0",
                    params![card,conv,message,text,source_at.saturating_add(MOMENT_LIFETIME)])?;
            }
            continue;
        }
        let evidence: u32 = tx.query_row(
            "SELECT count(*)+1 FROM repeated_evidence WHERE card_id=?1 AND note_id=?2
            AND NOT (conversation_id IS ?3 AND message_id IS ?4)",
            params![card, id, conv, message],
            |row| row.get(0),
        )?;
        insert.execute(params![
            card,
            id,
            if explicit {
                2
            } else if conv.is_some() {
                3
            } else {
                1
            },
            row.get_ref(2)?.as_str()?,
            subject_boundary(text).unwrap_or_default(),
            text,
            normalize(text),
            row.get_ref(4)?.as_str()?,
            row.get::<_, u8>(5)?,
            pinned,
            row.get::<_, bool>(7)?,
            retired,
            expires.filter(|_| !pinned),
            row.get::<_, i64>(9)?,
            row.get::<_, i64>(10)?,
            source_at,
            if day(engaged_on).is_some() {
                engaged_on
            } else {
                today
            },
            evidence,
            !retired
        ])?;
        add_evidence.execute(params![card, id, conv, message])?;
    }
    tx.execute(
        "INSERT OR IGNORE INTO memory_evidence(card_id,note_id,conversation_id,message_id)
         SELECT e.card_id,e.note_id,e.conversation_id,e.message_id
         FROM repeated_evidence e JOIN memories m USING(card_id,note_id)",
        [],
    )?;
    Ok(())
}

fn reindex_history(tx: &Connection) -> DbResult<()> {
    let mut cursor = 0_i64;
    loop {
        let batch = {
            let mut query = tx.prepare_cached(
                "SELECT row_id,content,local_date,is_user,recalled FROM chat_messages
                WHERE row_id>?1 ORDER BY row_id LIMIT 256",
            )?;
            let rows = query.query_map([cursor], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, bool>(3)?,
                    r.get::<_, bool>(4)?,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        if batch.is_empty() {
            break;
        }
        let mut replace = tx.prepare_cached(
            "UPDATE chat_messages SET searchable=?2,terms=?3,expires_on=?4 WHERE row_id=?1",
        )?;
        for (id, text, local_date, user, recalled) in batch {
            let indexed = index_message(&text, &local_date, user && !recalled);
            replace.execute(params![
                id,
                indexed.words,
                indexed.terms,
                indexed.expires_on
            ])?;
            cursor = id;
        }
    }
    tx.execute("INSERT INTO chat_fts(chat_fts) VALUES('rebuild')", [])?;
    Ok(())
}

#[derive(Deserialize)]
struct LegacyVault {
    #[serde(default)]
    entries: Vec<LegacyEntry>,
    #[serde(default, alias = "impression")]
    summary: String,
    #[serde(default, alias = "manualImpression")]
    manual_impression: bool,
}

#[derive(Deserialize)]
struct LegacyEntry {
    id: String,
    content: String,
    importance: Option<u8>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    created_at_ms: i64,
    #[serde(default)]
    updated_at_ms: i64,
}

impl Store {
    fn legacy_path(&self, card: &str) -> DbResult<PathBuf> {
        if card.is_empty()
            || !card
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err("角色 ID 无效".into());
        }
        Ok(self
            .path
            .with_file_name("memories")
            .join(format!("{card}.json")))
    }

    pub(crate) fn ensure_role(&self, card: &str) -> DbResult<()> {
        let flags = self
            .connect(None)?
            .query_row(
                "SELECT migrated,deleted FROM role_memory WHERE card_id=?1",
                [card],
                |r| Ok((r.get::<_, bool>(0)?, r.get::<_, bool>(1)?)),
            )
            .optional()?;
        match flags {
            Some((true, false)) => return Ok(()),
            Some((_, true)) => return Err("该角色已删除".into()),
            _ => {}
        }
        let path = self.legacy_path(card)?;
        let legacy = match fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<LegacyVault>(&bytes) {
                Ok(vault) => Some(vault),
                Err(_) => {
                    crate::atomic_file::write_unique(&path, "corrupt", &bytes)?;
                    None
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        self.write(None, |tx| {
            let claimed = tx.execute("INSERT INTO role_memory(card_id,migrated) VALUES(?1,1)
                ON CONFLICT(card_id) DO UPDATE SET migrated=1 WHERE migrated=0 AND deleted=0", [card])?;
            if claimed == 0 {
                let deleted: bool = tx.query_row("SELECT deleted FROM role_memory WHERE card_id=?1", [card], |row| row.get(0))?;
                return if deleted { Err("该角色已删除".into()) } else { Ok(()) };
            }
            let Some(mut legacy) = legacy else { return Ok(()); };
            if legacy.manual_impression {
                let text: String = legacy.summary.trim().chars().take(IMPRESSION_LIMIT).collect();
                tx.execute("UPDATE role_memory SET impression=?2,manual_impression=1 WHERE card_id=?1", params![card,text])?;
            }
            let at = now_ms();
            let today = utc_day(at).ok_or("无法确定迁移日期")?;
            legacy.entries.sort_by_key(|entry| (entry.pinned,entry.updated_at_ms));
            let mut seen = BTreeSet::new();
            for entry in legacy.entries.into_iter().rev() {
                let text = entry.content.trim();
                let normalized = normalize(text);
                if entry.id.is_empty() || text.is_empty() || text.chars().count() > MAX_NOTE
                    || !entry.pinned && (!matches!(signal(text), Some(Signal::Fact))
                        || anchor(text, None).is_none())
                    || !seen.insert(normalized.clone()) {
                    continue;
                }
                tx.execute("INSERT OR IGNORE INTO memories(card_id,note_id,kind,origin,topic,subject,content,
                    normalized,terms,importance,pinned,created_at_ms,updated_at_ms,source_at_ms,
                    strength_on,evidence_on,pending) VALUES(?1,?2,0,1,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11,?12,?12,1)",
                    params![card,entry.id,format!("legacy:{normalized}"),subject_boundary(text).unwrap_or_default(),text,
                        normalized,index(&[text]),entry.importance.unwrap_or(3).clamp(1,5),entry.pinned,
                        entry.created_at_ms,entry.updated_at_ms,today])?;
            }
            changed(tx, card, at)
        })
    }

    pub(super) fn discard_legacy(&self, card: &str) -> DbResult<()> {
        match fs::remove_file(self.legacy_path(card)?) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}
