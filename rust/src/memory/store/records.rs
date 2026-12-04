use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::api::character_memory::{CharacterMemoryVaultDto, MemoryActivation, MemoryEntryDto};

use super::{background, changed, recent_states, valid_day, Activity, DbResult, Store};
use crate::memory::commands::{ForgetTarget, RememberNote};
use crate::memory::input::{subject_boundary, MAX_NOTE};
use crate::memory::lifecycle::{Phase, State};
use crate::memory::terms::{index, normalize};
use crate::memory::{now_ms, IMPRESSION_LIMIT};

pub(in crate::memory) const ROW_FIELDS: &str =
    "m.note_id,m.kind,m.origin,m.topic,m.subject,m.content,
    m.normalized,m.terms,m.importance,m.emotion,m.pinned,m.archived,m.retired,m.expires_on,
    m.created_at_ms,m.updated_at_ms,m.source_at_ms,m.strength,m.strength_on,m.evidence_count,
    m.evidence_on,m.accessed_at,m.pending,m.role_quote,m.role_first";

#[derive(Debug)]
pub(in crate::memory) struct Memory {
    pub id: String,
    pub kind: u8,
    pub origin: u8,
    pub topic: String,
    pub subject: String,
    pub content: String,
    pub normalized: String,
    pub terms: String,
    pub importance: u8,
    pub emotion: u8,
    pub pinned: bool,
    pub archived: bool,
    pub retired: bool,
    pub expires_on: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub source_at: i64,
    pub state: State,
    pub strength_on: String,
    pub evidence_on: String,
    pub pending: bool,
    pub role_quote: Option<String>,
    pub role_first: bool,
}

impl Memory {
    pub fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            kind: row.get(1)?,
            origin: row.get(2)?,
            topic: row.get(3)?,
            subject: row.get(4)?,
            content: row.get(5)?,
            normalized: row.get(6)?,
            terms: row.get(7)?,
            importance: row.get(8)?,
            emotion: row.get(9)?,
            pinned: row.get(10)?,
            archived: row.get(11)?,
            retired: row.get(12)?,
            expires_on: row.get(13)?,
            created_at: row.get(14)?,
            updated_at: row.get(15)?,
            source_at: row.get(16)?,
            state: State {
                strength: row.get(17)?,
                evidence: row.get(19)?,
                accessed_at: row.get(21)?,
            },
            strength_on: row.get(18)?,
            evidence_on: row.get(20)?,
            pending: row.get(22)?,
            role_quote: row.get(23)?,
            role_first: row.get(24)?,
        })
    }

    pub fn state(&self, activity: &Activity) -> State {
        if self.pinned {
            State {
                strength: 1.0,
                ..self.state
            }
        } else {
            activity.age(self.state, &self.strength_on)
        }
    }

    pub fn salience(&self) -> u32 {
        u32::from(self.importance)
            + u32::from(self.emotion)
            + self.state.evidence.saturating_sub(1).min(3)
            + u32::from(self.kind == 1 && self.emotion >= 4)
    }

    pub fn current(&self, today: &str) -> bool {
        !self.retired
            && self
                .expires_on
                .as_deref()
                .is_none_or(|expires| expires >= today)
    }

    pub fn portrait_eligible(&self, activity: &Activity) -> bool {
        !self.retired
            && !self.archived
            && self.expires_on.is_none()
            && (self.pinned
                || self.importance >= 4
                || self.state.evidence >= 2
                || self.importance >= 3 && self.emotion >= 4)
            && self.state(activity).phase() == Phase::Active
    }

    fn user_words(&self) -> String {
        if self.subject.is_empty() || subject_boundary(&self.content).is_some() {
            self.content.clone()
        } else {
            format!("关于{}，{}", self.subject, self.content)
        }
    }

    pub fn wire_text(&self) -> String {
        if let Some(role) = &self.role_quote {
            let user = self.user_words();
            if self.role_first {
                format!("角色说「{role}」，用户回应「{user}」")
            } else {
                format!("用户说「{user}」，角色回应「{role}」")
            }
        } else if self.origin == 0 {
            format!("用户说「{}」", self.user_words())
        } else {
            self.content.clone()
        }
    }

    pub fn portrait_text(&self) -> String {
        if let Some(role) = &self.role_quote {
            let user = self.user_words();
            if self.role_first {
                format!("我记得我说「{role}」，你回了我「{user}」。")
            } else {
                format!("我记得你说「{user}」，我当时回你「{role}」。")
            }
        } else {
            let utterance = self.user_words();
            if self.origin == 0 {
                format!("我记得你说过「{utterance}」。")
            } else {
                format!("我记着这件事：「{utterance}」。")
            }
        }
    }

    fn dto(&self, today: &str, clock: &Activity) -> MemoryEntryDto {
        let active = self.current(today);
        let activation = if self.archived || !active {
            MemoryActivation::Archived
        } else {
            match self.state(clock).phase() {
                Phase::Active => MemoryActivation::Active,
                Phase::Faded => MemoryActivation::Faded,
                Phase::Dormant => MemoryActivation::Archived,
            }
        };
        MemoryEntryDto {
            id: self.id.clone(),
            content: self.wire_text(),
            importance: self.importance,
            pinned: self.pinned,
            active,
            activation,
            created_at_ms: self.created_at,
            updated_at_ms: self.updated_at,
        }
    }
}

pub(in crate::memory) fn impression(
    conn: &Connection,
    card: &str,
    today: &str,
    clock: &Activity,
) -> DbResult<String> {
    let (text, manual): (String, bool) = conn.query_row(
        "SELECT impression,manual_impression FROM role_memory WHERE card_id=?1",
        [card],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if manual || text.is_empty() {
        return Ok(text);
    }
    let mut query = conn.prepare_cached(&format!(
        "SELECT {ROW_FIELDS}
         FROM portrait_sources p JOIN memories m USING(card_id,note_id) WHERE p.card_id=?1"
    ))?;
    for record in query.query_map([card], Memory::read)? {
        let record = record?;
        if !record.current(today) || !record.portrait_eligible(clock) {
            return Ok(String::new());
        }
    }
    Ok(text)
}

pub(super) fn id() -> DbResult<String> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut bytes = [0; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "无法分配记忆 ID")?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn retire(conn: &Connection, card: &str, note: &str, at: i64) -> DbResult<bool> {
    let updated = conn.execute(
        "UPDATE memories SET retired=1,pending=0,updated_at_ms=?3
        WHERE card_id=?1 AND note_id=?2 AND retired=0",
        params![card, note, at],
    )?;
    Ok(updated != 0)
}

pub(super) fn link_at(conn: &Connection, card: &str, id: &str, at: i64) -> DbResult<()> {
    if at > 0 {
        conn.execute("INSERT OR IGNORE INTO memory_evidence(card_id,note_id,conversation_id,message_id)
            SELECT ?1,?2,c.conversation_id,m.message_id FROM conversations c JOIN chat_messages m USING(conversation_id)
            WHERE c.card_id=?1 AND c.deleted=0 AND m.is_user=1 AND m.sent_at_ms=?3", params![card,id,at])?;
    }
    Ok(())
}

pub(super) fn revisions(conn: &Connection, card: &str, at: i64) -> DbResult<()> {
    // Editing, forgetting or pinning invalidates in-flight observation as
    // well as reflection so an older remote reply cannot undo that action.
    conn.execute(
        "UPDATE role_memory SET epoch=epoch+1 WHERE card_id=?1",
        [card],
    )?;
    changed(conn, card, at)
}

impl Store {
    pub(crate) fn count_entries(&self, card: &str) -> DbResult<u32> {
        Ok(self.connect(None)?.query_row(
            "SELECT count(*) FROM memories WHERE card_id=?1",
            [card],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn vault(
        &self,
        card: &str,
        name: &str,
        today: &str,
    ) -> DbResult<CharacterMemoryVaultDto> {
        valid_day(today)?;
        self.ensure_role(card)?;
        let mut conn = self.connect(None)?;
        let tx = conn.transaction()?;
        let clock = Activity::read(&tx, card, today)?;
        let summary = impression(&tx, card, today, &clock)?;
        let entries = {
            let mut query = tx.prepare_cached(&format!("SELECT {ROW_FIELDS} FROM memories m
                WHERE m.card_id=?1 ORDER BY m.retired,m.pinned DESC,m.created_at_ms DESC,m.row_id DESC"))?;
            let rows = query.query_map([card], Memory::read)?;
            rows.map(|row| Ok(row?.dto(today, &clock)))
                .collect::<DbResult<_>>()?
        };
        let (updated_at_ms, cutoff): (i64, i64) = tx.query_row(
            "SELECT updated_at_ms,cleared_at_ms FROM role_memory
            WHERE card_id=?1 AND deleted=0",
            [card],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let turns = tx.query_row(
            "SELECT count(*) FROM chat_messages m JOIN conversations c USING(conversation_id)
            WHERE c.card_id=?1 AND c.deleted=0 AND m.starts_turn=1 AND m.recalled=0
              AND m.position<c.observed_count AND (?2=0 OR m.sent_at_ms>?2)",
            params![card, cutoff],
            |row| row.get(0),
        )?;
        let mut recent_background = recent_states(&tx, card, None, now_ms())?;
        recent_background.extend(background(&tx, card, today, cutoff)?);
        Ok(CharacterMemoryVaultDto {
            card_id: card.to_owned(),
            card_name: name.to_owned(),
            summary,
            impression_limit: IMPRESSION_LIMIT as u32,
            entries,
            recent_background,
            updated_at_ms,
            total_turns_ingested: turns,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn save_note(
        &self,
        card: &str,
        key: Option<&str>,
        text: &str,
        importance: u8,
        pinned: bool,
        today: &str,
        at: i64,
    ) -> DbResult<()> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > MAX_NOTE || !(1..=5).contains(&importance) {
            return Err("记忆内容或重要度无效".into());
        }
        valid_day(today)?;
        self.ensure_role(card)?;
        self.write(None, |tx| {
            let normalized = normalize(text);
            let (topic, created, archived) = match key {
                Some(key) => {
                    let (topic, created, archived): (String, i64, bool) = tx.query_row(
                        "SELECT topic,created_at_ms,archived FROM memories WHERE card_id=?1 AND note_id=?2
                         AND retired=0 AND (expires_on IS NULL OR expires_on>=?3)", params![card,key,today],
                        |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
                    ).optional()?.ok_or("这条记忆已变更")?;
                    retire(tx, card, key, at)?;
                    (topic, created, archived && !pinned)
                }
                None => {
                    if tx.query_row("SELECT EXISTS(SELECT 1 FROM memories WHERE card_id=?1 AND normalized=?2 AND retired=0
                        AND (expires_on IS NULL OR expires_on>=?3))", params![card,normalized,today], |row| row.get::<_, bool>(0))? {
                        return Ok(());
                    }
                    (format!("manual:{normalized}"), at, false)
                }
            };
            tx.execute("INSERT INTO memories(card_id,note_id,kind,origin,topic,content,normalized,terms,
                importance,pinned,archived,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,pending)
                VALUES(?1,?2,0,1,?3,?4,?5,?6,?7,?8,?9,?10,?11,?11,?12,?12,1)",
                params![card,id()?,topic,text,normalized,index(&[text]),importance,pinned,archived,created,at,today])?;
            revisions(tx, card, at)
        })
    }

    pub(crate) fn remember(
        &self,
        card: &str,
        notes: Vec<RememberNote>,
        request_text: &str,
        today: &str,
        source_at: i64,
        request: Option<u32>,
    ) -> DbResult<()> {
        valid_day(today)?;
        self.ensure_role(card)?;
        let at = now_ms();
        self.write(request, |tx| {
            let cutoff: i64 = tx.query_row("SELECT cleared_at_ms FROM role_memory WHERE card_id=?1 AND deleted=0", [card], |row| row.get(0))?;
            if cutoff != 0 && source_at <= cutoff {
                return Ok(());
            }
            let mut wrote = false;
            for note in notes.into_iter().filter_map(|note| note.grounded(request_text, today)) {
                let normalized = normalize(&note.fact);
                let subject = subject_boundary(&note.fact).unwrap_or_default();
                let existing: Option<(String, String, i64, bool, u8)> = tx.query_row(
                    "SELECT note_id,normalized,source_at_ms,pinned,origin FROM memories
                     WHERE card_id=?1 AND retired=0 AND kind=0
                     AND ((topic=?2 AND subject=?3) OR normalized=?4)
                     ORDER BY topic=?2 DESC,source_at_ms DESC LIMIT 1",
                    params![card,note.topic,subject,normalized],
                    |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?)),
                ).optional()?;
                if let Some((old_id, old_key, old_at, pinned, origin)) = existing {
                    if pinned || origin == 1 || old_at > source_at {
                        continue;
                    }
                    if origin == 2 && old_key == normalized {
                        wrote |= tx.execute("UPDATE memories SET archived=0,source_at_ms=?3,updated_at_ms=?4,
                            strength=1,strength_on=?5,expires_on=?6 WHERE card_id=?1 AND note_id=?2
                            AND (source_at_ms<?3 OR archived=1)",
                            params![card,old_id,source_at,at,today,note.expires_on])? != 0;
                        link_at(tx, card, &old_id, source_at)?;
                        continue;
                    }
                    if origin == 2 {
                        link_at(tx, card, &old_id, old_at)?;
                    }
                    retire(tx, card, &old_id, at)?;
                }
                let id = id()?;
                tx.execute("INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,
                    terms,importance,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,expires_on)
                    VALUES(?1,?2,0,2,?3,?4,?5,?6,?7,5,?8,?9,?8,?10,?10,?11)", params![
                    card,id,note.topic,subject,note.fact,normalized,note.request_terms(request_text),
                    source_at,at,today,note.expires_on])?;
                link_at(tx, card, &id, source_at)?;
                wrote = true;
            }
            if wrote { revisions(tx, card, at)?; }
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
        self.write(request, |tx| {
            let mut query = tx.prepare_cached(&format!("SELECT {ROW_FIELDS} FROM memories m JOIN role_memory r USING(card_id)
                WHERE m.card_id=?1 AND m.retired=0 AND m.archived=0 AND m.source_at_ms<=?2 AND r.deleted=0
                  AND (r.cleared_at_ms=0 OR r.cleared_at_ms<?2)"))?;
            let mut matched = None;
            for record in query.query_map(params![card,source_at], Memory::read)? {
                let record = record?;
                if target.matches(&record.topic) || target.matches(&record.wire_text()) {
                    if matched.replace(record).is_some() { return Ok(false); }
                }
            }
            let Some(note) = matched else { return Ok(false); };
            if note.origin == 2 {
                link_at(tx, card, &note.id, note.source_at)?;
            }
            set_visibility(tx, card, &note.id, false, true, today, now_ms())?;
            super::history::forget_background(tx, card, target)?;
            Ok(true)
        })
    }

    pub(crate) fn set_impression(&self, card: &str, summary: &str, at: i64) -> DbResult<()> {
        let summary = summary.trim();
        if summary.chars().count() > IMPRESSION_LIMIT {
            return Err(format!("核心印象最多 {IMPRESSION_LIMIT} 字").into());
        }
        self.ensure_role(card)?;
        self.write(None, |tx| {
            tx.execute("DELETE FROM portrait_sources WHERE card_id=?1", [card])?;
            tx.execute("UPDATE role_memory SET impression=?2,manual_impression=1 WHERE card_id=?1 AND deleted=0",
                params![card,summary])?;
            changed(tx, card, at)
        })
    }

    pub(crate) fn pin(&self, card: &str, id: &str, today: &str, at: i64) -> DbResult<()> {
        valid_day(today)?;
        self.write(None, |tx| {
            let pinned: bool = tx
                .query_row(
                    "SELECT pinned FROM memories WHERE card_id=?1 AND note_id=?2",
                    params![card, id],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or("这条记忆已变更")?;
            set_visibility(tx, card, id, !pinned, false, today, at)
        })
    }

    pub(crate) fn set_note_archived(
        &self,
        card: &str,
        id: &str,
        archived: bool,
        today: &str,
        at: i64,
    ) -> DbResult<()> {
        valid_day(today)?;
        self.write(None, |tx| {
            let pinned: bool = tx
                .query_row(
                    "SELECT pinned FROM memories WHERE card_id=?1 AND note_id=?2",
                    params![card, id],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or("这条记忆已变更")?;
            set_visibility(tx, card, id, pinned && !archived, archived, today, at)
        })
    }

    pub(crate) fn remove_note(&self, card: &str, id: &str, at: i64) -> DbResult<()> {
        self.write(None, |tx| {
            if !retire(tx, card, id, at)? {
                return Err("这条记忆已变更".into());
            }
            revisions(tx, card, at)
        })
    }

    pub(crate) fn clear_role(&self, card: &str, at: i64) -> DbResult<()> {
        self.ensure_role(card)?;
        self.write(None, |tx| {
            delete_contents(tx, card)?;
            tx.execute("UPDATE conversations SET rolling_summary='[]',observed_count=max(observed_count,ready_count)
                WHERE card_id=?1", [card])?;
            tx.execute("UPDATE role_memory SET impression='',manual_impression=0,cleared_at_ms=?2 WHERE card_id=?1", params![card,at])?;
            revisions(tx, card, at)
        })?;
        self.discard_legacy(card)
    }

    pub(crate) fn delete_role(&self, card: &str) -> DbResult<()> {
        self.write(None, |tx| {
            delete_contents(tx, card)?;
            tx.execute("DELETE FROM conversations WHERE card_id=?1", [card])?;
            tx.execute("DELETE FROM character_daily_plans WHERE card_id=?1", [card])?;
            tx.execute("DELETE FROM character_live_states WHERE card_id=?1", [card])?;
            tx.execute("DELETE FROM proactive_role_state WHERE card_id=?1", [card])?;
            tx.execute("DELETE FROM detached_jobs WHERE card_id=?1", [card])?;
            tx.execute("DELETE FROM background_inbox WHERE card_id=?1", [card])?;
            tx.execute("INSERT INTO role_memory(card_id,migrated,deleted) VALUES(?1,1,1)
                ON CONFLICT(card_id) DO UPDATE SET deleted=1,impression='',manual_impression=0,epoch=epoch+1,revision=revision+1", [card])?;
            Ok(())
        })?;
        self.discard_legacy(card)
    }
}

fn set_visibility(
    conn: &Connection,
    card: &str,
    id: &str,
    pinned: bool,
    archived: bool,
    today: &str,
    at: i64,
) -> DbResult<()> {
    if conn.execute(
        "UPDATE memories SET pinned=?3,archived=?4,strength=1,strength_on=?5,
        updated_at_ms=?6,pending=NOT ?4 WHERE card_id=?1 AND note_id=?2 AND retired=0
        AND (expires_on IS NULL OR expires_on>=?5)",
        params![card, id, pinned, archived, today, at],
    )? != 1
    {
        return Err("这条记忆已变更".into());
    }
    let record: (u8, i64) = conn.query_row(
        "SELECT origin,source_at_ms FROM memories WHERE card_id=?1 AND note_id=?2",
        params![card, id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if record.0 == 2 {
        link_at(conn, card, id, record.1)?;
    }
    revisions(conn, card, at)
}

fn delete_contents(conn: &Connection, card: &str) -> DbResult<()> {
    for table in ["memories", "recent_states", "memory_activity_days"] {
        conn.execute(&format!("DELETE FROM {table} WHERE card_id=?1"), [card])?;
    }
    Ok(())
}
