use std::collections::BTreeSet;

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::api::character_memory::{
    CharacterMemoryPageDto, CharacterMemoryVaultDto, DreamTopicDto, MemoryActivation,
    MemoryEntryDto, MemoryVaultCountDto, PortraitSourceDto, RecentMemoryBackgroundDto,
};

use super::{background, changed, recent_states, valid_day, Activity, DbResult, Store};
use crate::memory::commands::{ForgetTarget, RememberNote};
use crate::memory::input::{subject_boundary, MAX_NOTE};
use crate::memory::lifecycle::{Phase, State};
use crate::memory::observer::explicitly_private;
use crate::memory::terms::{index, normalize};
use crate::memory::{now_ms, IMPRESSION_LIMIT};

pub(in crate::memory) const ROW_FIELDS: &str =
    "m.note_id,m.kind,m.origin,m.topic,m.subject,m.content,
    m.normalized,m.terms,m.importance,m.emotion,m.pinned,m.archived,m.retired,m.expires_on,
    m.created_at_ms,m.updated_at_ms,m.strength,m.strength_on,m.evidence_count,
    m.evidence_on,m.accessed_at,m.pending,m.role_quote,m.role_first,
    m.source_scope,m.is_private,m.group_summary,m.self_contained,m.tags,
    m.is_current";

#[derive(Debug, Clone)]
pub(in crate::memory) struct Memory {
    pub id: String,
    pub kind: u8,
    pub origin: u8,
    pub topic: String,
    pub subject: String,
    pub content: String,
    pub normalized: String,
    pub terms: String,
    pub tags: String,
    pub importance: u8,
    pub emotion: u8,
    pub pinned: bool,
    pub archived: bool,
    pub retired: bool,
    pub expires_on: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub state: State,
    pub strength_on: String,
    pub evidence_on: String,
    pub pending: bool,
    pub role_quote: Option<String>,
    pub role_first: bool,
    pub source_scope: String,
    pub is_private: bool,
    pub group_summary: Option<String>,
    pub self_contained: bool,
    pub is_current: bool,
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
            state: State {
                strength: row.get(16)?,
                evidence: row.get(18)?,
                accessed_at: row.get(20)?,
            },
            strength_on: row.get(17)?,
            evidence_on: row.get(19)?,
            pending: row.get(21)?,
            role_quote: row.get(22)?,
            role_first: row.get(23)?,
            source_scope: row.get(24)?,
            is_private: row.get(25)?,
            group_summary: row.get(26)?,
            self_contained: row.get(27)?,
            tags: row.get(28)?,
            is_current: row.get(29)?,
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
        self.kind != 2
            && !self.retired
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

    pub fn portrait_text(&self) -> String {
        if self.role_quote.is_some()
            || (self.origin == 0
                && !self.self_contained
                && self.kind != 2
                && !self.id.starts_with("import:"))
        {
            format!("对方说「{}」", self.user_words())
        } else if self.kind == 2 {
            format!("你提过：{}", self.content)
        } else {
            self.display_text()
        }
    }

    pub fn continuity_text(&self) -> String {
        if self.kind == 2 {
            self.content.clone()
        } else {
            self.wire_text()
        }
    }

    pub fn wire_text(&self) -> String {
        if let Some(role) = self.role_quote.as_deref().filter(|r| {
            (self.role_first || self.expires_on.is_some()) && crate::memory::input::commitment(r)
        }) {
            return format!(
                "{}；彼此约定（不代表已发生）「{role}」",
                self.portrait_text()
            );
        }
        self.portrait_text()
    }

    fn display_text(&self) -> String {
        if self.id.starts_with("import:") {
            let text = super::super::input::prompt_text(&self.content);
            let date = if text.contains(&self.evidence_on) { "" } else { &self.evidence_on };
            return format!("过往资料{date}（以近况为准）：{text}");
        }
        if self.kind == 2 {
            return format!("你近期自述：{}", self.content);
        }
        if let Some(role) = &self.role_quote {
            let user = self.user_words();
            if self.role_first {
                format!("角色说「{role}」，用户回应「{user}」")
            } else {
                format!("用户说「{user}」，角色回应「{role}」")
            }
        } else if self.origin == 0 && !self.self_contained {
            format!("用户说「{}」", self.user_words())
        } else {
            self.content.clone()
        }
    }

    fn dto(
        &self,
        today: &str,
        clock: &Activity,
        pending_review: bool,
        source_group_name: Option<String>,
        shared_group_count: u32,
        previous_content: Option<String>,
    ) -> MemoryEntryDto {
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
            content: if self.id.starts_with("import:") {
                self.content.clone()
            } else {
                self.display_text()
            },
            editable_content: self.content.clone(),
            importance: self.importance,
            pinned: self.pinned,
            active,
            activation,
            pending_review,
            created_at_ms: self.created_at,
            updated_at_ms: self.updated_at,
            source_scope: self.source_scope.clone(),
            source_group_name,
            origin: self.origin,
            evidence_count: self.state.evidence,
            evidence_on: self.evidence_on.clone(),
            shared_group_count,
            previous_content,
        }
    }
}

pub(in crate::memory) fn impression(
    conn: &Connection,
    card: &str,
    today: &str,
    clock: &Activity,
) -> DbResult<String> {
    Ok(portrait_status(conn, card, today, clock)?.text)
}

#[derive(Default)]
pub(in crate::memory) struct PortraitStatus {
    pub text: String,
    pub sources: Vec<String>,
    pub newly_faded: Vec<String>,
}

pub(in crate::memory) fn portrait_status(
    conn: &Connection,
    card: &str,
    today: &str,
    clock: &Activity,
) -> DbResult<PortraitStatus> {
    let (text, manual): (String, bool) = conn.query_row(
        "SELECT impression,manual_impression FROM role_memory WHERE card_id=?1",
        [card],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut status = PortraitStatus { text, ..Default::default() };
    if manual || status.text.is_empty() {
        return Ok(status);
    }
    let mut query = conn.prepare_cached(&format!(
        "SELECT {ROW_FIELDS},p.faded_at_reflection,({}) AS valid_source
         FROM portrait_sources p JOIN memories m USING(card_id,note_id) WHERE p.card_id=?1",
        super::maintenance::portrait_source()
    ))?;
    for row in query.query_map([card], |r| {
        Ok((Memory::read(r)?, r.get::<_, bool>("faded_at_reflection")?, r.get::<_, bool>("valid_source")?))
    })? {
        let (record, already_faded, valid) = row?;
        if !valid || !record.current(today) {
            return Ok(PortraitStatus::default());
        }
        if !already_faded && record.state(clock).phase() != Phase::Active {
            status.newly_faded.push(record.id.clone());
        }
        status.sources.push(record.id);
    }
    if status.sources.is_empty() {
        return Ok(PortraitStatus::default());
    }
    Ok(status)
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
    conn.execute(
        "UPDATE role_memory SET epoch=epoch+1 WHERE card_id=?1",
        [card],
    )?;
    changed(conn, card, at)
}

struct VaultMeta {
    clock: Activity,
    summary: String,
    updated_at_ms: i64,
    manual_impression: bool,
    last_dream_at_ms: i64,
    impression_sources: Vec<PortraitSourceDto>,
    dream_topics: Vec<DreamTopicDto>,
    total_turns_ingested: u32,
    recent_background: Vec<RecentMemoryBackgroundDto>,
}

const VAULT_ENTRY_SELECT: &str = "SELECT {ROW_FIELDS},
                    c.phase IS 'review' AS review,
                    g.name AS source_group_name,
                    (SELECT count(*) FROM note_sharing p WHERE p.card_id=m.card_id AND p.note_id=m.note_id) AS shared_count,
                    old.content AS previous_content
                 FROM memories m
                 LEFT JOIN note_context c USING(card_id,note_id)
                 LEFT JOIN chat_groups g
                    ON m.source_scope='group:'||g.group_id AND g.deleted=0
                 LEFT JOIN memories old
                    ON old.card_id=m.card_id AND old.note_id=c.previous_id
                   AND c.phase='review' AND old.retired=0 AND old.archived=0";

type VaultEntryRow = (Memory, bool, Option<String>, u32, Option<String>);

fn map_vault_entry(row: &Row<'_>) -> rusqlite::Result<VaultEntryRow> {
    Ok((
        Memory::read(row)?,
        row.get::<_, bool>("review")?,
        row.get::<_, Option<String>>("source_group_name")?,
        row.get::<_, u32>("shared_count")?,
        row.get::<_, Option<String>>("previous_content")?,
    ))
}

fn read_vault_meta(tx: &Connection, card: &str, today: &str) -> DbResult<VaultMeta> {
    let clock = Activity::read(tx, card, today)?;
    let summary = impression(tx, card, today, &clock)?;
    let (updated_at_ms, cutoff, manual_impression, last_dream_at_ms): (i64, i64, bool, i64) = tx
        .query_row(
            "SELECT updated_at_ms, cleared_at_ms, manual_impression, last_dream_at_ms
             FROM role_memory WHERE card_id=?1 AND deleted=0",
            [card],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
    let impression_sources = if summary.is_empty() {
        Vec::new()
    } else {
        let mut q = tx.prepare_cached(
            "SELECT m.note_id, m.content, p.faded_at_reflection
             FROM portrait_sources p
             JOIN memories m USING(card_id, note_id)
             WHERE p.card_id=?1 AND m.retired=0 AND m.archived=0
             ORDER BY m.pinned DESC, m.importance DESC, m.updated_at_ms DESC",
        )?;
        let rows = q.query_map([card], |r| {
            Ok(PortraitSourceDto {
                note_id: r.get(0)?,
                content: r.get(1)?,
                faded: r.get(2)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let dream_topics =
        crate::memory::consolidation::load_dream_topic_dtos(tx, card, today, cutoff, i64::MAX)?;
    let total_turns_ingested = tx.query_row(
        "SELECT count(*) FROM chat_messages m JOIN conversations c USING(conversation_id)
         WHERE c.card_id=?1 AND c.deleted=0 AND m.starts_turn=1 AND m.recalled=0
           AND m.position<c.observed_count AND (?2=0 OR m.sent_at_ms>?2)",
        params![card, cutoff],
        |row| row.get(0),
    )?;
    let mut recent_background = recent_states(tx, card, None, now_ms())?;
    recent_background.extend(background(tx, card, today, cutoff)?);
    Ok(VaultMeta {
        clock,
        summary,
        updated_at_ms,
        manual_impression,
        last_dream_at_ms,
        impression_sources,
        dream_topics,
        total_turns_ingested,
        recent_background,
    })
}

fn vault_select_sql() -> String {
    VAULT_ENTRY_SELECT.replace("{ROW_FIELDS}", ROW_FIELDS)
}

impl Store {
    pub(crate) fn detach_group_evidence(conn: &Connection, group: &str, at: i64) -> DbResult<()> {
        let mut retire = conn.prepare_cached(
            "UPDATE memories AS m SET retired=2,pending=0,updated_at_ms=?2
             WHERE source_scope='group:'||?1 AND retired=0 AND EXISTS (
                SELECT 1 FROM memory_evidence e JOIN group_messages s
                ON s.group_id=e.conversation_id AND s.message_id=e.message_id
                WHERE e.card_id=m.card_id AND e.note_id=m.note_id AND s.group_id=?1 AND s.recalled=1)
             RETURNING card_id",
        )?;
        let cards = retire.query_map(params![group, at], |row| row.get::<_, String>(0))?
            .collect::<Result<BTreeSet<_>, _>>()?;
        for card in cards {
            changed(conn, &card, at)?;
        }
        conn.execute(
            "DELETE FROM memory_evidence AS e WHERE e.conversation_id=?1 AND EXISTS (
                SELECT 1 FROM memories m WHERE m.card_id=e.card_id AND m.note_id=e.note_id
                AND m.source_scope='group:'||?1)",
            [group],
        )?;
        Ok(())
    }

    pub(crate) fn count_entries(&self, card: &str) -> DbResult<u32> {
        let today = crate::memory::calendar::utc_day(now_ms()).unwrap_or_else(|| "9999-12-31".into());
        Ok(self.count_summary(card, &today)?.visible_count)
    }

    pub(crate) fn count_summary(&self, card: &str, today: &str) -> DbResult<MemoryVaultCountDto> {
        valid_day(today)?;
        let conn = self.connect(None)?;
        let visible_count: u32 = conn.query_row(
            "SELECT count(*) FROM memories
             WHERE card_id=?1 AND retired=0 AND (expires_on IS NULL OR expires_on>=?2)",
            params![card, today],
            |row| row.get(0),
        )?;
        let pending_review_count: u32 = conn.query_row(
            "SELECT count(*) FROM memories m
             JOIN note_context c USING(card_id, note_id)
             WHERE m.card_id=?1 AND m.retired=0 AND c.phase='review'
               AND (m.expires_on IS NULL OR m.expires_on>=?2)",
            params![card, today],
            |row| row.get(0),
        )?;
        Ok(MemoryVaultCountDto {
            visible_count,
            pending_review_count,
        })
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
        let meta = read_vault_meta(&tx, card, today)?;
        let entries = {
            let sql = format!(
                "{} WHERE m.card_id=?1 ORDER BY m.retired,m.pinned DESC,m.created_at_ms DESC,m.row_id DESC",
                vault_select_sql()
            );
            let mut query = tx.prepare_cached(&sql)?;
            let rows = query.query_map([card], map_vault_entry)?;
            rows.map(|row| {
                let (entry, review, group_name, shared_count, prev_content) = row?;
                Ok(entry.dto(
                    today,
                    &meta.clock,
                    review,
                    group_name,
                    shared_count,
                    prev_content,
                ))
            })
            .collect::<DbResult<_>>()?
        };
        Ok(CharacterMemoryVaultDto {
            card_id: card.to_owned(),
            card_name: name.to_owned(),
            summary: meta.summary,
            impression_limit: IMPRESSION_LIMIT as u32,
            entries,
            recent_background: meta.recent_background,
            updated_at_ms: meta.updated_at_ms,
            total_turns_ingested: meta.total_turns_ingested,
            manual_impression: meta.manual_impression,
            impression_sources: meta.impression_sources,
            dream_topics: meta.dream_topics,
            last_dream_at_ms: meta.last_dream_at_ms,
        })
    }

    pub(crate) fn vault_page(
        &self,
        card: &str,
        name: &str,
        today: &str,
        query_text: Option<&str>,
        offset: u32,
        limit: u32,
    ) -> DbResult<CharacterMemoryPageDto> {
        valid_day(today)?;
        self.ensure_role(card)?;
        let normalized_query = query_text
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(str::to_lowercase)
            .unwrap_or_default();
        let page_limit = limit.clamp(1, 200);
        let mut conn = self.connect(None)?;
        let tx = conn.transaction()?;
        let meta = read_vault_meta(&tx, card, today)?;
        let pending_reviews = {
            let sql = format!(
                "{} WHERE m.card_id=?1 AND m.retired=0 AND c.phase='review'
                   AND (m.expires_on IS NULL OR m.expires_on>=?2)
                 ORDER BY m.created_at_ms DESC,m.row_id DESC",
                vault_select_sql()
            );
            let mut query = tx.prepare_cached(&sql)?;
            let rows = query.query_map(params![card, today], map_vault_entry)?;
            rows.map(|row| {
                let (entry, review, group_name, shared_count, prev_content) = row?;
                Ok(entry.dto(
                    today,
                    &meta.clock,
                    review,
                    group_name,
                    shared_count,
                    prev_content,
                ))
            })
            .collect::<DbResult<_>>()?
        };
        let total_all_entries: u32 = tx
            .prepare_cached("SELECT count(*) FROM memories WHERE card_id=?1")?
            .query_row([card], |r| r.get(0))?;
        let total_entries: u32 = tx
            .prepare_cached(
                "SELECT count(*) FROM memories m
                 LEFT JOIN note_context c USING(card_id,note_id)
                 LEFT JOIN chat_groups g
                    ON m.source_scope='group:'||g.group_id AND g.deleted=0
                 WHERE m.card_id=?1 AND m.retired=0 AND c.phase IS NOT 'review'
                   AND (m.expires_on IS NULL OR m.expires_on>=?2)
                   AND (?3='' OR instr(lower(m.content), ?3)>0 OR instr(lower(coalesce(g.name,'')), ?3)>0)",
            )?
            .query_row(params![card, today, normalized_query], |r| r.get(0))?;
        let entries: Vec<MemoryEntryDto> = {
            let sql = format!(
                "{} WHERE m.card_id=?1 AND m.retired=0 AND c.phase IS NOT 'review'
                   AND (m.expires_on IS NULL OR m.expires_on>=?2)
                   AND (?3='' OR instr(lower(m.content), ?3)>0 OR instr(lower(coalesce(g.name,'')), ?3)>0)
                 ORDER BY m.pinned DESC,m.created_at_ms DESC,m.row_id DESC
                 LIMIT ?4 OFFSET ?5",
                vault_select_sql()
            );
            let mut query = tx.prepare_cached(&sql)?;
            let rows = query.query_map(
                params![card, today, normalized_query, i64::from(page_limit), i64::from(offset)],
                map_vault_entry,
            )?;
            rows.map(|row| {
                let (entry, review, group_name, shared_count, prev_content) = row?;
                Ok(entry.dto(
                    today,
                    &meta.clock,
                    review,
                    group_name,
                    shared_count,
                    prev_content,
                ))
            })
            .collect::<DbResult<Vec<_>>>()?
        };
        let next_offset = offset.saturating_add(entries.len() as u32);
        let has_more = next_offset < total_entries;
        Ok(CharacterMemoryPageDto {
            card_id: card.to_owned(),
            card_name: name.to_owned(),
            summary: meta.summary,
            impression_limit: IMPRESSION_LIMIT as u32,
            pending_reviews,
            entries,
            recent_background: meta.recent_background,
            updated_at_ms: meta.updated_at_ms,
            total_turns_ingested: meta.total_turns_ingested,
            manual_impression: meta.manual_impression,
            impression_sources: meta.impression_sources,
            dream_topics: meta.dream_topics,
            last_dream_at_ms: meta.last_dream_at_ms,
            total_entries,
            total_all_entries,
            has_more,
            next_offset,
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
            let subject = subject_boundary(text);
            if let Some(key) = key {
                if pending_review(tx,card,key)? {return Err("请先确认记忆变更".into());}
                let previous: Option<(String, Option<String>, String)> = tx.query_row(
                    "SELECT subject,role_quote,content FROM memories WHERE card_id=?1 AND note_id=?2
                     AND retired=0 AND (expires_on IS NULL OR expires_on>=?3)", params![card,key,today],
                    |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
                let (previous_subject, role, previous_content) = previous.ok_or("这条记忆已变更")?;
                let subject = subject.unwrap_or(&previous_subject);
                let terms = index(&[text,subject,role.as_deref().unwrap_or("")]);
                tx.execute("INSERT INTO note_context(card_id,note_id,phase)
                    SELECT card_id,note_id,'edited' FROM memories WHERE card_id=?1 AND note_id=?2 AND content<>?3
                    ON CONFLICT(card_id,note_id) DO UPDATE SET phase='edited',previous_id=NULL",params![card,key,text])?;
                tx.execute("UPDATE memories SET content=?3,subject=?4,normalized=?5,terms=?6,importance=?7,
                    topic=CASE WHEN origin=1 AND topic LIKE 'manual:%' THEN 'manual:'||?5 ELSE topic END,
                    tags=CASE WHEN content<>?3 THEN '' ELSE tags END,
                    group_summary=CASE WHEN content=?3 THEN group_summary END,
                    is_private=is_private OR (source_scope<>'dm' AND content<>?3),
                    pinned=?8,archived=archived AND NOT ?8,updated_at_ms=?9,pending=1
                    WHERE card_id=?1 AND note_id=?2",params![card,key,text,subject,normalized,terms,importance,pinned,at])?;
                tx.execute("DELETE FROM memory_entities WHERE card_id=?1 AND note_id=?2 AND instr(?3,entity)=0",
                    params![card,key,format!("{subject} {text} {}",role.as_deref().unwrap_or(""))])?;
                tx.execute("UPDATE role_memory SET impression='' WHERE card_id=?1 AND manual_impression=0
                    AND EXISTS(SELECT 1 FROM portrait_sources WHERE card_id=?1 AND note_id=?2)",params![card,key])?;
                if previous_content != text {
                    crate::memory::consolidation::delete_topics_for_note(tx, card, key, false)?;
                }
            } else {
                if tx.query_row("SELECT EXISTS(SELECT 1 FROM memories WHERE card_id=?1 AND normalized=?2 AND retired=0 AND source_scope='dm'
                    AND (expires_on IS NULL OR expires_on>=?3))", params![card,normalized,today], |row| row.get::<_, bool>(0))? {
                    return Ok(());
                }
                tx.execute("INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                    importance,pinned,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,pending)
                    VALUES(?1,?2,0,1,?3,?4,?5,?6,?7,?8,?9,?10,?10,?10,?11,?11,1)",
                    params![card,id()?,format!("manual:{normalized}"),subject.unwrap_or_default(),text,normalized,index(&[text]),importance,pinned,at,today])?;
            }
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
        self.remember_in_scope(card, notes, "dm", None, request_text, today, source_at, request)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn remember_in_scope(
        &self,
        card: &str,
        notes: Vec<RememberNote>,
        source_scope: &str,
        source_evidence: Option<(&str, &str)>,
        request_text: &str,
        today: &str,
        source_at: i64,
        request: Option<u32>,
    ) -> DbResult<()> {
        let is_dm = source_scope == "dm";
        if !is_dm
            && !(source_scope.starts_with("group:")
                && source_scope.len() > "group:".len())
        {
            return Err("记忆作用域无效".into());
        }
        valid_day(today)?;
        self.ensure_role(card)?;
        let at = now_ms();
        let private_request =
            is_dm && explicitly_private(&crate::stickers::without_captions(request_text));
        self.write(request, |tx| {
            let cutoff: i64 = tx.query_row("SELECT cleared_at_ms FROM role_memory WHERE card_id=?1 AND deleted=0", [card], |row| row.get(0))?;
            if cutoff != 0 && source_at <= cutoff {
                return Ok(());
            }
            let mut wrote = false;
            for note in notes.into_iter().filter_map(|note| {
                if is_dm {
                    note.grounded(request_text, today)
                } else {
                    note.grounded_in_group(request_text, today)
                }
            }) {
                let normalized = normalize(&note.fact);
                let subject = subject_boundary(&note.fact).unwrap_or_default();
                let mut is_private = private_request;
                let mut previous = None;
                let mut review = false;
                let existing: Option<(String, String, i64, bool, u8, bool)> = tx.query_row(
                    "SELECT note_id,normalized,source_at_ms,pinned OR EXISTS(
                         SELECT 1 FROM note_context c WHERE c.card_id=memories.card_id AND c.note_id=memories.note_id AND c.phase='edited'),origin,is_private FROM memories
                     WHERE card_id=?1 AND retired=0 AND kind=0 AND source_scope=?5
                     AND NOT EXISTS(SELECT 1 FROM note_context c WHERE c.card_id=memories.card_id AND c.note_id=memories.note_id AND c.phase='review')
                     AND ((topic=?2 AND subject=?3) OR normalized=?4)
                     ORDER BY topic=?2 DESC,source_at_ms DESC LIMIT 1",
                    params![card,note.topic,subject,normalized,source_scope],
                    |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?)),
                ).optional()?;
                if let Some((old_id, old_key, old_at, pinned, origin, old_private)) = existing {
                    is_private |= old_private;
                    if private_request && !old_private && old_key == normalized {
                        tx.execute("UPDATE memories SET is_private=1,group_summary=NULL WHERE card_id=?1 AND note_id=?2",
                            params![card,old_id])?;
                        wrote = true;
                    }
                    if old_at > source_at {continue;}
                    if pinned || origin == 1 {
                        if !is_dm || old_key==normalized {continue;}
                        review=true;
                        is_private=true;
                        if tx.query_row("SELECT EXISTS(SELECT 1 FROM note_context JOIN memories USING(card_id,note_id)
                            WHERE card_id=?1 AND previous_id=?2 AND phase='review' AND normalized=?3 AND retired=0)",
                            params![card,old_id,normalized],|r|r.get::<_,bool>(0))? {continue;}
                    }
                    if origin == 2 && old_key == normalized {
                        wrote |= tx.execute("UPDATE memories SET archived=0,source_at_ms=?3,updated_at_ms=?4,
                            strength=1,strength_on=?5,expires_on=?6,
                            followed_up_at_ms=CASE WHEN expires_on IS ?6 THEN followed_up_at_ms END,
                            checkin_lease_ms=CASE WHEN expires_on IS ?6 THEN checkin_lease_ms END,
                            checkin_delivery=CASE WHEN expires_on IS ?6 THEN checkin_delivery END WHERE card_id=?1 AND note_id=?2
                            AND (source_at_ms<?3 OR archived=1)",
                            params![card,old_id,source_at,at,today,note.expires_on])? != 0;
                        if is_dm {
                            link_at(tx, card, &old_id, source_at)?;
                        } else if let Some((group_id, msg_id)) = source_evidence {
                            tx.execute(
                                "INSERT OR IGNORE INTO memory_evidence(card_id,note_id,conversation_id,message_id) VALUES(?1,?2,?3,?4)",
                                params![card, old_id, group_id, msg_id],
                            )?;
                        }
                        continue;
                    }
                    if origin == 2 && is_dm {
                        link_at(tx, card, &old_id, old_at)?;
                    }
                    if !review {retire(tx, card, &old_id, at)?;}
                    if is_dm {previous=Some(old_id);}
                }
                let id = id()?;
                tx.execute("INSERT INTO memories(card_id,note_id,kind,origin,topic,subject,content,normalized,
                    terms,importance,created_at_ms,updated_at_ms,source_at_ms,strength_on,evidence_on,expires_on,is_private,source_scope,self_contained)
                    VALUES(?1,?2,0,2,?3,?4,?5,?6,?7,5,?8,?9,?8,?10,?10,?11,?12,?13,?14)", params![
                    card,id,note.topic,subject,note.fact,normalized,note.request_terms(request_text),
                    source_at,at,today,note.expires_on,is_private,source_scope,!is_dm])?;
                if let Some(old)=previous {
                    if review {tx.execute("UPDATE memories SET archived=1,pending=0 WHERE card_id=?1 AND note_id=?2",params![card,id])?;}
                    tx.execute("INSERT INTO note_context(card_id,note_id,phase,previous_id) VALUES(?1,?2,?3,?4)",
                        params![card,id,if review {"review"} else {"update"},old])?;
                }
                if is_dm {
                    link_at(tx, card, &id, source_at)?;
                } else if let Some((group_id, msg_id)) = source_evidence {
                    tx.execute(
                        "INSERT OR IGNORE INTO memory_evidence(card_id,note_id,conversation_id,message_id) VALUES(?1,?2,?3,?4)",
                        params![card, id, group_id, msg_id],
                    )?;
                }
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
            let eligible: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM role_memory WHERE card_id=?1 AND deleted=0
                AND (cleared_at_ms=0 OR cleared_at_ms<?2))",
                params![card, source_at],
                |r| r.get(0),
            )?;
            if !eligible {
                return Ok(false);
            }
            let mut query = tx.prepare_cached(&format!(
                "SELECT {ROW_FIELDS} FROM memories m
                WHERE m.card_id=?1 AND m.retired=0 AND m.archived=0 AND m.source_at_ms<=?2
                AND (m.expires_on IS NULL OR m.expires_on>=?3)"
            ))?;
            let mut matched: Vec<Memory> = Vec::new();
            for record in query.query_map(params![card, source_at, today], Memory::read)? {
                let record = record?;
                if target.matches(&record.topic) || target.matches(&record.display_text()) {
                    if matched.first().is_some_and(|first| {
                        first.kind != record.kind || first.normalized != record.normalized
                    }) {
                        matched.clear();
                        break;
                    }
                    matched.push(record);
                }
            }
            let at = now_ms();
            let mut history=tx.prepare_cached("SELECT n.note_id,n.content,n.topic FROM note_context c JOIN memories n
                ON n.card_id=c.card_id AND n.note_id=c.previous_id WHERE n.card_id=?1 AND n.retired=1 AND c.phase<>'review'")?;
            let mut removed=false;
            for old in history.query_map([card], |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?)))? {
                let (id,text,topic)=old?;
                if target.matches(&text)||target.matches(&topic){
                    tx.execute("UPDATE note_context SET previous_id=NULL WHERE card_id=?1 AND previous_id=?2 AND phase<>'review'",params![card,id])?;
                    removed=true;
                }
            }
            let background = super::history::forget_background(tx, card, target)? || removed;
            if background {
                crate::memory::consolidation::delete_topics_with_dead_sources(
                    tx,
                    card,
                    today,
                    0,
                    i64::MAX,
                )?;
            }
            if !matched.is_empty() {
                for note in matched {
                    clear_dm_raw_terms_for_note(tx, card, &note.id)?;
                    set_visibility(tx, card, &note.id, false, true, today, at)?;
                }
                Ok(true)
            } else if background {
                revisions(tx, card, at)?;
                Ok(true)
            } else {
                Ok(false)
            }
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
            if pending_review(tx, card, id)? {
                return Err("请先确认记忆变更".into());
            }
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

    pub(crate) fn resolve_review(
        &self,
        card: &str,
        entry_id: &str,
        accept: bool,
        edited_content: Option<&str>,
        today: &str,
        at: i64,
    ) -> DbResult<()> {
        valid_day(today)?;
        self.write(None, |tx| {
            let previous: Option<String> = tx
                .query_row(
                    "SELECT previous_id FROM note_context
                     WHERE card_id=?1 AND note_id=?2 AND phase='review'",
                    params![card, entry_id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(old_id) = previous else {
                return Err("这条记忆变更已处理".into());
            };
            if !accept {
                tx.execute(
                    "UPDATE memories SET retired=1, is_current=0, pending=0, updated_at_ms=max(updated_at_ms+1, ?3)
                     WHERE card_id=?1 AND note_id=?2 AND retired=0",
                    params![card, entry_id, at],
                )?;
                tx.execute(
                    "DELETE FROM note_context WHERE card_id=?1 AND note_id=?2 AND phase='review'",
                    params![card, entry_id],
                )?;
                return revisions(tx, card, at);
            }
            let edited = edited_content.map(str::trim).filter(|s| !s.is_empty());
            if let Some(text) = edited
                && text.chars().count() > MAX_NOTE {
                    return Err("记忆内容或重要度无效".into());
                }
            tx.execute(
                "UPDATE note_context SET phase=?3 WHERE card_id=?1 AND note_id=?2",
                params![card, entry_id, if edited.is_some() { "edited" } else { "update" }],
            )?;
            let old_pinned: bool = tx
                .query_row(
                    "UPDATE memories SET retired=1, is_current=0, pending=0, updated_at_ms=max(updated_at_ms+1, ?3)
                     WHERE card_id=?1 AND note_id=?2 AND retired=0 AND archived=0
                     RETURNING pinned",
                    params![card, old_id, at],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or("原记忆已变更，请重新检查")?;
            if let Some(text) = edited {
                let normalized = normalize(text);
                let subject = subject_boundary(text).unwrap_or_default();
                let terms = index(&[text, subject]);
                tx.execute(
                    "UPDATE memories SET content=?3, subject=?4, normalized=?5, terms=?6,
                        origin=1, archived=0, pinned=?7, strength=1, strength_on=?8,
                        pending=1, tags='', group_summary=NULL, updated_at_ms=max(updated_at_ms+1, ?9)
                     WHERE card_id=?1 AND note_id=?2 AND retired=0",
                    params![card, entry_id, text, subject, normalized, terms, old_pinned, today, at],
                )?;
            } else {
                tx.execute(
                    "UPDATE memories SET archived=0, pinned=?3, strength=1, strength_on=?4,
                        pending=1, updated_at_ms=max(updated_at_ms+1, ?5)
                     WHERE card_id=?1 AND note_id=?2 AND retired=0",
                    params![card, entry_id, old_pinned, today, at],
                )?;
            }
            link_explicit_source(tx, card, entry_id)?;
            crate::memory::consolidation::delete_topics_for_note(tx, card, &old_id, true)?;
            super::recompute_card_is_current(tx, card)?;
            revisions(tx, card, at)
        })
    }

    pub(crate) fn remove_note(&self, card: &str, id: &str, at: i64) -> DbResult<()> {
        self.write(None, |tx| {
            link_explicit_source(tx, card, id)?;
            clear_dm_raw_terms_for_note(tx, card, id)?;
            if !retire(tx, card, id, at)? {
                return Err("这条记忆已变更".into());
            }
            crate::memory::consolidation::delete_topics_for_note(tx, card, id, true)?;
            revisions(tx, card, at)
        })
    }

    pub(crate) fn clear_role(&self, card: &str, at: i64) -> DbResult<()> {
        self.ensure_role(card)?;
        self.write(None, |tx| {
            delete_contents(tx, card)?;
            tx.execute("UPDATE conversations SET rolling_summary='[]',observed_count=max(observed_count,ready_count)
                WHERE card_id=?1", [card])?;
            tx.execute("UPDATE role_memory SET impression='',manual_impression=0,last_dream_at_ms=0,revoice_pending=0,cleared_at_ms=?2 WHERE card_id=?1", params![card,at])?;
            revisions(tx, card, at)
        })?;
        self.clear_expression_cooldown(crate::memory::ExpressionScope::Dm, card);
        self.discard_legacy(card)
    }

    pub(crate) fn delete_role(&self, card: &str) -> DbResult<()> {
        self.write(None, |tx| {
            delete_contents(tx, card)?;
            tx.execute("DELETE FROM moments WHERE author=?1", [card])?;
            tx.execute("DELETE FROM moment_comments WHERE author=?1", [card])?;
            tx.execute("DELETE FROM muted_authors WHERE card_id=?1", [card])?;
            tx.execute("DELETE FROM conversations WHERE card_id=?1", [card])?;
            tx.execute("DELETE FROM character_daily_plans WHERE card_id=?1", [card])?;
            tx.execute("DELETE FROM role_sticker_taste WHERE card_id=?1", [card])?;
            tx.execute("DELETE FROM role_sticker_pocket WHERE card_id=?1", [card])?;
            crate::api::group_chat::remove_card_memberships(tx, card)?;
            tx.execute("DELETE FROM character_live_states WHERE card_id=?1", [card])?;
            tx.execute("DELETE FROM proactive_role_state WHERE card_id=?1", [card])?;
            tx.execute("DELETE FROM detached_jobs WHERE card_id=?1", [card])?;
            tx.execute("DELETE FROM background_inbox WHERE card_id=?1", [card])?;
            tx.execute("INSERT INTO role_memory(card_id,migrated,deleted) VALUES(?1,1,1)
                ON CONFLICT(card_id) DO UPDATE SET deleted=1,impression='',manual_impression=0,last_dream_at_ms=0,revoice_pending=0,projection_epoch=projection_epoch+1,epoch=epoch+1,revision=revision+1", [card])?;
            Ok(())
        })?;
        self.clear_expression_cooldown(crate::memory::ExpressionScope::Dm, card);
        self.discard_legacy(card)
    }
}

fn pending_review(db: &Connection, card: &str, id: &str) -> DbResult<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM note_context WHERE card_id=?1 AND note_id=?2 AND phase='review')",params![card,id],|r|r.get(0))?)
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
    if !archived {
        let previous: Option<String> = conn.query_row("SELECT previous_id FROM note_context WHERE card_id=?1 AND note_id=?2 AND phase='review'",
            params![card,id],|r|r.get(0)).optional()?;
        if let Some(old) = previous {
            conn.execute(
                "UPDATE note_context SET phase='update' WHERE card_id=?1 AND note_id=?2",
                params![card, id],
            )?;
            if conn.execute("UPDATE memories SET retired=1,pending=0,updated_at_ms=?3 WHERE card_id=?1 AND note_id=?2 AND archived=0 AND retired=0",params![card,old,at])?!=1 {
                return Err("原记忆已变更，请重新检查".into());
            }
        }
    }
    if conn.execute(
        "UPDATE memories SET pinned=?3,archived=?4,strength=1,strength_on=?5,
        updated_at_ms=?6,pending=NOT ?4 WHERE card_id=?1 AND note_id=?2 AND retired=0
        AND (expires_on IS NULL OR expires_on>=?5)",
        params![card, id, pinned, archived, today, at],
    )? != 1
    {
        return Err("这条记忆已变更".into());
    }
    link_explicit_source(conn, card, id)?;
    if archived {
        clear_dm_raw_terms_for_note(conn, card, id)?;
        crate::memory::consolidation::delete_topics_for_note(conn, card, id, true)?;
    }
    revisions(conn, card, at)
}

fn clear_dm_raw_terms_for_note(conn: &Connection, card: &str, note_id: &str) -> DbResult<()> {
    let sources: Vec<(String, String)> = {
        let mut stmt = conn.prepare_cached(
            "SELECT e.conversation_id, e.message_id FROM memory_evidence e
             JOIN memories m USING(card_id, note_id)
             WHERE e.card_id=?1 AND e.note_id=?2 AND m.source_scope='dm'",
        )?;
        
        stmt
            .query_map(params![card, note_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?
    };
    for (conv, msg_id) in sources {
        super::history::clear_dm_message_raw_terms(conn, &conv, &msg_id)?;
    }
    Ok(())
}

fn link_explicit_source(conn: &Connection, card: &str, id: &str) -> DbResult<()> {
    let at = conn
        .query_row(
            "SELECT source_at_ms FROM memories WHERE card_id=?1 AND note_id=?2 AND origin=2 AND source_scope='dm'",
            params![card, id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(at) = at {
        link_at(conn, card, id, at)?;
    }
    Ok(())
}

fn delete_contents(conn: &Connection, card: &str) -> DbResult<()> {
    conn.execute(
        "DELETE FROM forgotten_chat_sources WHERE conversation_id IN
        (SELECT conversation_id FROM conversations WHERE card_id=?1)",
        [card],
    )?;
    for table in [
        "memories",
        "recent_states",
        "memory_activity_days",
        "dream_topics",
        "dream_runs",
        "dream_staging",
    ] {
        conn.execute(&format!("DELETE FROM {table} WHERE card_id=?1"), [card])?;
    }
    conn.execute(
        "DELETE FROM learned_expressions WHERE scope_type='dm' AND scope_id=?1",
        [card],
    )?;
    Ok(())
}
