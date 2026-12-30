use crate::api::provider_config::{character_reply_context, storage_dir_clone};
use crate::memory::{now_ms, observe, reflect, refresh, Store};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryActivation {
    Active,
    Faded,
    Archived,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryEntryDto {
    pub id: String,
    pub content: String,
    pub editable_content: String,
    pub importance: u8,
    pub pinned: bool,
    pub active: bool,
    pub activation: MemoryActivation,
    pub pending_review: bool,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub source_scope: String,
    pub source_group_name: Option<String>,
    pub origin: u8,
    pub evidence_count: u32,
    pub evidence_on: String,
    pub shared_group_count: u32,
    pub previous_content: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortraitSourceDto {
    pub note_id: String,
    pub content: String,
    pub faded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DreamTopicDto {
    pub slug: String,
    pub title: String,
    pub summary: String,
    pub body: String,
    pub source_count: u32,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryVaultCountDto {
    pub visible_count: u32,
    pub pending_review_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupLoreDto {
    pub lore_id: String,
    pub content: String,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupRelationDto {
    pub from_card_id: String,
    pub from_name: String,
    pub to_card_id: String,
    pub to_name: String,
    pub impression: String,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupSharedNoteDto {
    pub card_id: String,
    pub card_name: String,
    pub note_id: String,
    pub summary: String,
    pub evidence_on: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupMemoryVaultDto {
    pub group_id: String,
    pub lore: Vec<GroupLoreDto>,
    pub relations: Vec<GroupRelationDto>,
    pub shared_notes: Vec<GroupSharedNoteDto>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupMemoryPageDto {
    pub group_id: String,
    pub lore: Vec<GroupLoreDto>,
    pub lore_total: u32,
    pub lore_has_more: bool,
    pub relations: Vec<GroupRelationDto>,
    pub relations_total: u32,
    pub relations_has_more: bool,
    pub shared_notes: Vec<GroupSharedNoteDto>,
    pub shared_notes_total: u32,
    pub shared_notes_has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivateChatSearchHitDto {
    pub conversation_id: String,
    pub message_id: String,
    pub position: u32,
    pub is_user: bool,
    pub content: String,
    pub sent_at_ms: i64,
    pub local_date: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentMemoryBackgroundDto {
    pub conversation_id: String,
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterMemoryVaultDto {
    pub card_id: String,
    pub card_name: String,
    pub summary: String,
    pub impression_limit: u32,
    pub entries: Vec<MemoryEntryDto>,
    pub recent_background: Vec<RecentMemoryBackgroundDto>,
    pub updated_at_ms: i64,
    pub total_turns_ingested: u32,
    pub manual_impression: bool,
    pub impression_sources: Vec<PortraitSourceDto>,
    pub dream_topics: Vec<DreamTopicDto>,
    pub last_dream_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterMemoryPageDto {
    pub card_id: String,
    pub card_name: String,
    pub summary: String,
    pub impression_limit: u32,
    pub pending_reviews: Vec<MemoryEntryDto>,
    pub entries: Vec<MemoryEntryDto>,
    pub recent_background: Vec<RecentMemoryBackgroundDto>,
    pub updated_at_ms: i64,
    pub total_turns_ingested: u32,
    pub manual_impression: bool,
    pub impression_sources: Vec<PortraitSourceDto>,
    pub dream_topics: Vec<DreamTopicDto>,
    pub last_dream_at_ms: i64,
    pub total_entries: u32,
    pub total_all_entries: u32,
    pub has_more: bool,
    pub next_offset: u32,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MemoryCheckpointDto {
    pub indexed_count: u32,
    pub recalled_count: u32,
    pub timed_count: u32,
    pub last_message_id: String,
    pub last_sent_at_ms: i64,
    pub last_is_user: bool,
    pub history_version: i64,
    pub retained_start: u32,
}

#[derive(Debug, Clone)]
pub struct MemoryHistoryMessageDto {
    pub id: String,
    pub is_user: bool,
    pub content: String,
    pub images: u32,
    pub recalled: bool,
    pub sent_at_ms: i64,
    pub local_date: String,
    pub local_minute: Option<u32>,
    pub sticker_sha256: Option<String>,
    pub reply_to_message_id: Option<String>,
    pub call_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MemoryHistorySyncDto {
    pub conversation_id: String,
    pub card_id: String,
    pub expected_count: u32,
    pub expected_last_id: String,
    pub expected_history_version: i64,
    pub reset: bool,
    pub messages: Vec<MemoryHistoryMessageDto>,
    pub expected_timed_count: u32,
    pub local_minutes: Vec<Option<u32>>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MemoryMaintenanceDto {
    pub committed: bool,
    pub has_more: bool,
    pub reflection_due: bool,
}

fn card_name(card_id: &str) -> Result<String, String> {
    character_reply_context(Some(card_id))
        .map(|(card, _)| card.name)
        .ok_or_else(|| "该角色卡已删除".into())
}

fn storage() -> Result<Store, String> {
    Store::current().map_err(|error| error.to_string())
}

fn vault(store: &Store, card_id: &str, today: &str) -> Result<CharacterMemoryVaultDto, String> {
    let name = card_name(card_id)?;
    store
        .vault(card_id, &name, today)
        .map_err(|error| error.to_string())
}

pub fn load_character_memory(
    card_id: String,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    vault(&storage()?, &card_id, &today)
}

pub fn load_character_memory_page(
    card_id: String,
    today: String,
    query: Option<String>,
    offset: u32,
    limit: u32,
) -> Result<CharacterMemoryPageDto, String> {
    let name = card_name(&card_id)?;
    storage()?
        .vault_page(&card_id, &name, &today, query.as_deref(), offset, limit)
        .map_err(|error| error.to_string())
}

pub fn count_character_memory_entries(card_id: String) -> Result<u32, String> {
    card_name(&card_id)?;
    storage()?
        .count_entries(&card_id)
        .map_err(|error| error.to_string())
}

pub fn count_character_memory_summary(
    card_id: String,
    today: String,
) -> Result<MemoryVaultCountDto, String> {
    card_name(&card_id)?;
    storage()?
        .count_summary(&card_id, &today)
        .map_err(|error| error.to_string())
}

pub fn resolve_pending_review(
    card_id: String,
    entry_id: String,
    accept: bool,
    edited_content: Option<String>,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    mutate_vault(&card_id, &today, |store| {
        store.resolve_review(
            &card_id,
            &entry_id,
            accept,
            edited_content.as_deref(),
            &today,
            now_ms(),
        )
    })
}

fn mutate_vault(
    card_id: &str,
    today: &str,
    edit: impl FnOnce(&Store) -> crate::memory::DbResult<()>,
) -> Result<CharacterMemoryVaultDto, String> {
    card_name(card_id)?;
    let store = storage()?;
    edit(&store).map_err(|error| error.to_string())?;
    vault(&store, card_id, today)
}

pub fn add_or_update_memory_entry(
    card_id: String,
    entry_id: Option<String>,
    content: String,
    importance: u8,
    pinned: bool,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    mutate_vault(&card_id, &today, |store| {
        store.save_note(&card_id, entry_id.as_deref(), &content, importance, pinned, &today, now_ms())
    })
}

pub fn toggle_memory_entry_pin(
    card_id: String,
    entry_id: String,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    mutate_vault(&card_id, &today, |store| store.pin(&card_id, &entry_id, &today, now_ms()))
}

pub fn delete_memory_entry(
    card_id: String,
    entry_id: String,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    mutate_vault(&card_id, &today, |store| store.remove_note(&card_id, &entry_id, now_ms()))
}

pub fn set_memory_entry_archived(
    card_id: String,
    entry_id: String,
    archived: bool,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    mutate_vault(&card_id, &today, |store| {
        store.set_note_archived(&card_id, &entry_id, archived, &today, now_ms())
    })
}

pub fn delete_recent_memory_background(
    card_id: String,
    conversation_id: String,
    background_id: String,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    mutate_vault(&card_id, &today, |store| {
        store.remove_background(&card_id, &conversation_id, &background_id, now_ms())
    })
}

pub fn update_character_memory_summary(
    card_id: String,
    summary: String,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    mutate_vault(&card_id, &today, |store| store.set_impression(&card_id, &summary, now_ms()))
}

pub fn clear_character_memory(
    card_id: String,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    mutate_vault(&card_id, &today, |store| store.clear_role(&card_id, now_ms()))
}

pub fn read_memory_checkpoint(
    conversation_id: String,
    card_id: String,
) -> Result<MemoryCheckpointDto, String> {
    storage()?
        .checkpoint(&conversation_id, &card_id)
        .map_err(|error| error.to_string())
}

pub fn sync_conversation_memory_history(
    history: MemoryHistorySyncDto,
) -> Result<Option<MemoryCheckpointDto>, String> {
    card_name(&history.card_id)?;
    storage()?
        .sync_history(history, now_ms())
        .map_err(|error| error.to_string())
}

pub fn sync_memory_retractions(
    conversation_id: String,
    card_id: String,
    message_ids: Vec<String>,
    history_version: i64,
) -> Result<Option<MemoryCheckpointDto>, String> {
    storage()?
        .sync_retractions(
            &conversation_id,
            &card_id,
            &message_ids,
            history_version,
            now_ms(),
        )
        .map_err(|e| e.to_string())
}

pub fn reconcile_memory_history(conversation_ids: Vec<String>) -> Result<(), String> {
    storage()?
        .reconcile_conversations(&conversation_ids)
        .map_err(|error| error.to_string())
}

pub fn delete_conversation_memory_history(
    conversation_id: String,
    card_id: String,
) -> Result<(), String> {
    if character_reply_context(Some(&card_id)).is_none() {
        return Ok(());
    }
    storage()?
        .delete_conversation(&conversation_id, &card_id)
        .map_err(|error| error.to_string())
}

pub async fn observe_conversation_memory(
    conversation_id: String,
    card_id: String,
    today: String,
    request_id: Option<u32>,
    flush_tail: bool,
) -> Result<MemoryMaintenanceDto, String> {
    observe(conversation_id, card_id, today, request_id, flush_tail).await
}

pub async fn reflect_character_memory(
    card_id: String,
    today: String,
    idle: bool,
    allow_remote: bool,
    request_id: Option<u32>,
) -> Result<bool, String> {
    card_name(&card_id)?;
    reflect(card_id, today, idle, false, allow_remote, request_id).await
}

pub async fn refresh_character_memory_summary(
    card_id: String,
    today: String,
    request_id: Option<u32>,
    overwrite_manual_impression: bool,
) -> Result<CharacterMemoryVaultDto, String> {
    card_name(&card_id)?;
    refresh(
        card_id.clone(),
        today.clone(),
        request_id,
        overwrite_manual_impression,
    )
    .await?;
    tokio::task::spawn_blocking(move || vault(&storage()?, &card_id, &today))
        .await
        .map_err(|error| error.to_string())?
}

const SHARED_NOTES_FILTER_SQL: &str = "
    FROM memories m
    JOIN note_sharing p ON p.card_id=m.card_id AND p.note_id=m.note_id
    JOIN role_memory r ON r.card_id=m.card_id AND r.deleted=0
    LEFT JOIN chat_group_members gm ON gm.group_id=p.group_id AND gm.card_id=m.card_id
    WHERE p.group_id=:group_id
      AND m.source_scope='dm'
      AND m.retired=0 AND m.archived=0 AND m.is_private=0 AND m.is_current=1
      AND (m.expires_on IS NULL OR m.expires_on>=:today)
      AND m.group_summary IS NOT NULL
      AND m.kind=0 AND m.emotion<4
      AND EXISTS(SELECT 1 FROM memory_evidence e
                 WHERE e.card_id=m.card_id AND e.note_id=m.note_id)
      AND NOT EXISTS(
          SELECT 1 FROM memory_evidence e
          LEFT JOIN chat_messages s
            ON s.conversation_id=e.conversation_id AND s.message_id=e.message_id
          LEFT JOIN conversations c
            ON c.conversation_id=e.conversation_id AND c.card_id=m.card_id
          WHERE e.card_id=m.card_id AND e.note_id=m.note_id AND (
              s.row_id IS NULL OR c.card_id IS NULL OR c.deleted=1
              OR s.recalled=1 OR s.is_user=0
              OR (r.cleared_at_ms>0 AND s.sent_at_ms<=r.cleared_at_ms)
              OR s.sent_at_ms>=:before
              OR (s.expires_on IS NOT NULL AND s.expires_on<:today)
              OR EXISTS(SELECT 1 FROM hidden_memory_sources h
                        WHERE h.conversation_id=e.conversation_id AND h.message_id=e.message_id)
              OR EXISTS(SELECT 1 FROM forgotten_chat_sources f
                        WHERE f.conversation_id=e.conversation_id AND f.message_id=e.message_id)
          )
      )";

#[allow(clippy::too_many_arguments)]
fn load_group_memory_page_from(
    store: &Store,
    group_id: String,
    lore_offset: u32,
    lore_limit: Option<u32>,
    relations_offset: u32,
    relations_limit: Option<u32>,
    shared_offset: u32,
    shared_limit: Option<u32>,
) -> crate::memory::DbResult<GroupMemoryPageDto> {
    use rusqlite::{named_params, params};
    store.read_with(|db| {
        let exists: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM chat_groups WHERE group_id=?1 AND deleted=0)",
            [&group_id],
            |r| r.get(0),
        )?;
        if !exists {
            return Err("群聊不存在".into());
        }
        let lore_total: u32 = db
            .prepare_cached("SELECT count(*) FROM group_lore WHERE group_id=?1")?
            .query_row([&group_id], |r| r.get(0))?;
        let lore = if lore_limit == Some(0) {
            Vec::new()
        } else {
            let limit = lore_limit.map(|v| i64::from(v.min(200))).unwrap_or(-1);
            let mut stmt = db.prepare_cached(
                "SELECT lore_id, content, updated_at_ms
                 FROM group_lore WHERE group_id=?1
                 ORDER BY updated_at_ms DESC, lore_id ASC
                 LIMIT ?2 OFFSET ?3",
            )?;
            let rows = stmt.query_map(params![&group_id, limit, i64::from(lore_offset)], |r| {
                Ok(GroupLoreDto {
                    lore_id: r.get(0)?,
                    content: r.get(1)?,
                    updated_at_ms: r.get(2)?,
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let lore_has_more = lore_offset.saturating_add(lore.len() as u32) < lore_total;

        let relations_total: u32 = db
            .prepare_cached("SELECT count(*) FROM group_member_relations WHERE group_id=?1")?
            .query_row([&group_id], |r| r.get(0))?;
        let relations = if relations_limit == Some(0) {
            Vec::new()
        } else {
            let limit = relations_limit.map(|v| i64::from(v.min(200))).unwrap_or(-1);
            let mut stmt = db.prepare_cached(
                "SELECT r.from_card_id, coalesce(mf.nickname, r.from_card_id),
                        r.to_card_id, coalesce(mt.nickname, r.to_card_id),
                        r.impression, r.updated_at_ms
                 FROM group_member_relations r
                 LEFT JOIN chat_group_members mf
                    ON mf.group_id=r.group_id AND mf.card_id=r.from_card_id
                 LEFT JOIN chat_group_members mt
                    ON mt.group_id=r.group_id AND mt.card_id=r.to_card_id
                 WHERE r.group_id=?1
                 ORDER BY r.updated_at_ms DESC, r.from_card_id ASC, r.to_card_id ASC
                 LIMIT ?2 OFFSET ?3",
            )?;
            let rows =
                stmt.query_map(params![&group_id, limit, i64::from(relations_offset)], |r| {
                    Ok(GroupRelationDto {
                        from_card_id: r.get(0)?,
                        from_name: r.get(1)?,
                        to_card_id: r.get(2)?,
                        to_name: r.get(3)?,
                        impression: r.get(4)?,
                        updated_at_ms: r.get(5)?,
                    })
                })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let relations_has_more =
            relations_offset.saturating_add(relations.len() as u32) < relations_total;

        let before = now_ms().saturating_add(1);
        let today = crate::memory::calendar::utc_day(now_ms())
            .unwrap_or_else(|| "9999-12-31".into());
        let shared_count_sql = format!("SELECT count(*) {SHARED_NOTES_FILTER_SQL}");
        let shared_notes_total: u32 = db
            .prepare_cached(&shared_count_sql)?
            .query_row(
                named_params! {
                    ":group_id": &group_id,
                    ":before": before,
                    ":today": &today,
                },
                |r| r.get(0),
            )?;
        let shared_notes = if shared_limit == Some(0) {
            Vec::new()
        } else {
            let limit = shared_limit.map(|v| i64::from(v.min(200))).unwrap_or(-1);
            let shared_sql = format!(
                "SELECT m.card_id, coalesce(gm.nickname, m.card_id), m.note_id,
                        m.group_summary, m.evidence_on
                 {SHARED_NOTES_FILTER_SQL}
                 ORDER BY m.evidence_on DESC, m.updated_at_ms DESC, m.card_id ASC, m.note_id ASC
                 LIMIT :limit OFFSET :offset"
            );
            let mut stmt = db.prepare_cached(&shared_sql)?;
            let rows = stmt.query_map(
                named_params! {
                    ":group_id": &group_id,
                    ":before": before,
                    ":today": &today,
                    ":limit": limit,
                    ":offset": i64::from(shared_offset),
                },
                |r| {
                    Ok(GroupSharedNoteDto {
                        card_id: r.get(0)?,
                        card_name: r.get(1)?,
                        note_id: r.get(2)?,
                        summary: r.get(3)?,
                        evidence_on: r.get(4)?,
                    })
                },
            )?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let shared_notes_has_more =
            shared_offset.saturating_add(shared_notes.len() as u32) < shared_notes_total;
        Ok(GroupMemoryPageDto {
            group_id,
            lore,
            lore_total,
            lore_has_more,
            relations,
            relations_total,
            relations_has_more,
            shared_notes,
            shared_notes_total,
            shared_notes_has_more,
        })
    })
}

pub fn load_group_memory(group_id: String) -> Result<GroupMemoryVaultDto, String> {
    let page = load_group_memory_page_from(&storage()?, group_id, 0, None, 0, None, 0, None)
        .map_err(|e| e.to_string())?;
    Ok(GroupMemoryVaultDto {
        group_id: page.group_id,
        lore: page.lore,
        relations: page.relations,
        shared_notes: page.shared_notes,
    })
}

pub fn load_group_memory_page(
    group_id: String,
    lore_offset: u32,
    lore_limit: u32,
    relations_offset: u32,
    relations_limit: u32,
    shared_offset: u32,
    shared_limit: u32,
) -> Result<GroupMemoryPageDto, String> {
    load_group_memory_page_from(
        &storage()?,
        group_id,
        lore_offset,
        Some(lore_limit),
        relations_offset,
        Some(relations_limit),
        shared_offset,
        Some(shared_limit),
    )
    .map_err(|e| e.to_string())
}

pub fn delete_group_lore(group_id: String, lore_id: String) -> Result<(), String> {
    use rusqlite::params;
    storage()?
        .write_with(|tx| {
            tx.execute(
                "DELETE FROM group_lore WHERE group_id=?1 AND lore_id=?2",
                params![group_id, lore_id],
            )?;
            Ok(())
        })
        .map_err(|e| e.to_string())
}

pub fn delete_group_relation(
    group_id: String,
    from_card_id: String,
    to_card_id: String,
) -> Result<(), String> {
    use rusqlite::params;
    storage()?
        .write_with(|tx| {
            tx.execute(
                "DELETE FROM group_member_relations
                 WHERE group_id=?1 AND from_card_id=?2 AND to_card_id=?3",
                params![group_id, from_card_id, to_card_id],
            )?;
            Ok(())
        })
        .map_err(|e| e.to_string())
}

pub fn search_private_chat_messages(
    conversation_id: String,
    card_id: String,
    query: String,
    speaker_filter: Option<String>,
    limit: u32,
) -> Result<Vec<PrivateChatSearchHitDto>, String> {
    card_name(&card_id)?;
    storage()?
        .search_private_chat(
            &conversation_id,
            &card_id,
            &query,
            speaker_filter.as_deref(),
            limit,
        )
        .map_err(|e| e.to_string())
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn delete_character_memory_storage(card_id: &str) -> Result<(), String> {
    if storage_dir_clone().is_none() {
        return Ok(());
    }
    storage()?
        .delete_role(card_id)
        .map_err(|error| error.to_string())
}

#[derive(Debug, Clone)]
pub struct NoteAudienceDto {
    pub group_id: String,
    pub name: String,
    pub allowed: bool,
}

#[derive(Debug, Clone)]
pub struct NoteDetailDto {
    pub source: String,
    pub evidence: Option<String>,
    pub conversation_id: Option<String>,
    pub message_id: Option<String>,
    pub previous: Option<String>,
    pub projection: Option<String>,
    pub audience: Vec<NoteAudienceDto>,
}

pub fn memory_detail(card_id: String, entry_id: String) -> Result<NoteDetailDto, String> {
    card_name(&card_id)?;
    storage()?
        .read_with(|db| detail(db, &card_id, &entry_id))
        .map_err(|e| e.to_string())
}

pub(crate) fn detail(
    db: &rusqlite::Connection,
    card_id: &str,
    entry_id: &str,
) -> crate::memory::DbResult<NoteDetailDto> {
    use rusqlite::{params, OptionalExtension};
    let (source, projection, previous) = db.query_row("SELECT
            CASE WHEN c.phase='review' THEN '待确认的变更' WHEN c.phase='edited' THEN '手动修订' WHEN m.origin=1 THEN '手动记录'
            WHEN m.source_scope<>'dm' THEN '群聊' WHEN m.kind=1 THEN '共同经历' WHEN m.kind=2 THEN '角色近况'
            WHEN c.phase='boundary' THEN '相处边界' WHEN c.phase='open' THEN '进行中' WHEN c.phase='closed' THEN '已结束'
            ELSE '私聊' END || ' · ' || m.evidence_on,
            CASE WHEN m.kind=0 AND m.emotion<4 AND m.is_private=0 AND m.archived=0 AND m.source_scope='dm' THEN m.group_summary END,
            old.content FROM memories m LEFT JOIN note_context c USING(card_id,note_id)
            LEFT JOIN memories old ON old.card_id=m.card_id AND old.note_id=c.previous_id AND old.archived=0
              AND c.phase='review' AND old.retired=0
            WHERE m.card_id=?1 AND m.note_id=?2 AND m.retired=0",params![card_id,entry_id],
            |r|Ok((r.get(0)?,r.get::<_,Option<String>>(1)?,r.get(2)?)))?;
    let evidence=db.query_row("SELECT substr(s.content,1,360),s.conversation_id,s.message_id FROM memory_evidence e
            JOIN memories m USING(card_id,note_id) JOIN chat_messages s USING(conversation_id,message_id)
            JOIN conversations h ON h.conversation_id=e.conversation_id AND h.card_id=e.card_id
            WHERE e.card_id=?1 AND e.note_id=?2 AND m.source_scope='dm' AND s.recalled=0 AND h.deleted=0
            AND NOT EXISTS(SELECT 1 FROM forgotten_chat_sources x WHERE x.conversation_id=s.conversation_id AND x.message_id=s.message_id)
            AND (EXISTS(SELECT 1 FROM note_context c WHERE c.card_id=e.card_id AND c.note_id=e.note_id AND c.phase='review') OR
            NOT EXISTS(SELECT 1 FROM hidden_memory_sources x WHERE x.conversation_id=s.conversation_id AND x.message_id=s.message_id)) AND s.is_user=(m.kind<>2) ORDER BY s.sent_at_ms DESC LIMIT 1",params![card_id,entry_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
    let (evidence, conversation_id, message_id) = evidence
        .map(|(text, c, m)| (Some(text), Some(c), Some(m)))
        .unwrap_or_default();
    let mut audience = Vec::new();
    if projection.is_some() && evidence.is_some() {
        let mut q=db.prepare_cached("SELECT g.group_id,g.name,p.note_id IS NOT NULL FROM chat_groups g
                JOIN chat_group_members a USING(group_id) LEFT JOIN note_sharing p ON p.group_id=g.group_id
                AND p.card_id=a.card_id AND p.note_id=?2 WHERE a.card_id=?1 AND g.deleted=0 ORDER BY g.name")?;
        audience = q
            .query_map(params![card_id, entry_id], |r| {
                Ok(NoteAudienceDto {
                    group_id: r.get(0)?,
                    name: r.get(1)?,
                    allowed: r.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
    }
    Ok(NoteDetailDto {
        source,
        evidence,
        conversation_id,
        message_id,
        previous,
        projection,
        audience,
    })
}

pub fn set_memory_audience(
    card_id: String,
    entry_id: String,
    projection: String,
    groups: Vec<String>,
) -> Result<(), String> {
    card_name(&card_id)?;
    storage()?
        .write_with(|db| share(db, &card_id, &entry_id, &projection, &groups))
        .map_err(|e| e.to_string())
}

pub(crate) fn share(
    db: &rusqlite::Transaction,
    card_id: &str,
    entry_id: &str,
    projection: &str,
    groups: &[String],
) -> crate::memory::DbResult<()> {
    use rusqlite::params;
    let note = detail(db, card_id, entry_id)?;
    if !groups.is_empty()
        && (note.projection.as_deref() != Some(projection)
            || groups
                .iter()
                .any(|id| !note.audience.iter().any(|g| g.group_id == *id)))
    {
        return Err("记忆或群聊已变更".into());
    }
    db.execute(
        "DELETE FROM note_sharing WHERE card_id=?1 AND note_id=?2",
        params![card_id, entry_id],
    )?;
    for group in groups {
        db.execute(
            "INSERT OR IGNORE INTO note_sharing(card_id,note_id,group_id) VALUES(?1,?2,?3)",
            params![card_id, entry_id, group],
        )?;
    }
    db.execute(
        "UPDATE role_memory SET updated_at_ms=max(updated_at_ms+1,?2) WHERE card_id=?1 AND deleted=0",
        params![card_id, now_ms()],
    )?;
    Ok(())
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct PortableMemory {
    pub content: String,
    pub date: Option<String>,
    #[serde(default)]
    pub expires_on: Option<String>,
    pub importance: u8,
    pub archived: bool,
    pub topic: String,
    pub phase: String,
    #[serde(skip)]
    pub conflict: Option<String>,
}

pub struct MemoryPreview {
    pub entries: Vec<PortableMemory>,
    pub skipped: u32,
}

pub struct MemoryBatch {
    pub id: String,
    pub imported: i64,
    pub count: u32,
}

pub async fn preview_memories(
    card_id: String,
    source: String,
    smart: bool,
) -> Result<MemoryPreview, String> {
    let name = card_name(&card_id)?;
    let notes = crate::memory::transfer::parse(&card_id, &name, &source, smart).await?;
    storage()?
        .preview_notes(&card_id, notes)
        .map_err(|e| e.to_string())
}

pub fn import_memories(
    card_id: String,
    entries: Vec<PortableMemory>,
    today: String,
) -> Result<u32, String> {
    card_name(&card_id)?;
    storage()?
        .import_notes(&card_id, entries, &today, now_ms())
        .map_err(|e| e.to_string())
}

pub fn export_memories(card_id: String, plain: bool, today: String) -> Result<String, String> {
    card_name(&card_id)?;
    storage()?
        .export_notes(&card_id, plain, &today)
        .map_err(|e| e.to_string())
}

pub fn memory_batches(card_id: String) -> Result<Vec<MemoryBatch>, String> {
    card_name(&card_id)?;
    storage()?.batches(&card_id).map_err(|e| e.to_string())
}

pub fn undo_memory_batch(card_id: String, batch: String) -> Result<u32, String> {
    card_name(&card_id)?;
    storage()?
        .undo_notes(&card_id, &batch, now_ms())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::share;
    use crate::memory::Store;
    use rusqlite::params;

    #[test]
    fn share_bumps_updated_at_ms_without_changing_revision() {
        let root = std::env::temp_dir().join(format!(
            "luna-char-mem-share-{}-{}",
            std::process::id(),
            crate::memory::now_ms()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::at(&root).unwrap();
        store.ensure_role("c1").unwrap();
        let initial_ts = 10_000_i64;
        store
            .write_with(|tx| {
                tx.execute(
                    "UPDATE role_memory SET updated_at_ms=?1, revision=7 WHERE card_id='c1'",
                    [initial_ts],
                )?;
                tx.execute(
                    "INSERT INTO conversations(conversation_id,card_id,changed_at_ms) VALUES('conv1','c1',100)",
                    [],
                )?;
                tx.execute(
                    "INSERT INTO chat_messages(
                        conversation_id,message_id,position,is_user,starts_turn,
                        content,image_count,recalled,sent_at_ms,local_date,searchable,terms
                    ) VALUES('conv1','m1',0,1,1,'我喜欢乌龙茶',0,0,100,'2026-12-24','我喜欢乌龙茶','乌龙茶')",
                    [],
                )?;
                tx.execute(
                    "INSERT INTO memories(
                        card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                        importance,emotion,created_at_ms,updated_at_ms,source_at_ms,
                        strength_on,evidence_on,source_scope,is_private,group_summary
                    ) VALUES(
                        'c1','n1',0,0,'茶','用户','喜欢乌龙茶','喜欢乌龙茶','乌龙茶',
                        4,1,100,100,100,'2026-12-24','2026-12-24','dm',0,'喜欢喝茶'
                    )",
                    [],
                )?;
                tx.execute(
                    "INSERT INTO memory_evidence(card_id,note_id,conversation_id,message_id) VALUES('c1','n1','conv1','m1')",
                    [],
                )?;
                tx.execute(
                    "INSERT INTO chat_groups(group_id,name,announcement,created_at_ms,updated_at_ms) VALUES('g1','茶友群','',100,100)",
                    [],
                )?;
                tx.execute(
                    "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms) VALUES('g1','c1','星河','',100)",
                    [],
                )?;
                Ok(())
            })
            .unwrap();

        let (ts_after_grant, rev_after_grant): (i64, i64) = store
            .write_with(|tx| {
                share(tx, "c1", "n1", "喜欢喝茶", &["g1".to_owned()])?;
                share(tx, "c1", "n1", "喜欢喝茶", &["g1".to_owned(), "g1".to_owned()])?;
                Ok(tx.query_row(
                    "SELECT updated_at_ms, revision FROM role_memory WHERE card_id='c1'",
                    params![],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap();
        assert!(ts_after_grant > initial_ts);
        assert_eq!(rev_after_grant, 7);

        let (ts_after_revoke, rev_after_revoke): (i64, i64) = store
            .write_with(|tx| {
                share(tx, "c1", "n1", "喜欢喝茶", &[])?;
                Ok(tx.query_row(
                    "SELECT updated_at_ms, revision FROM role_memory WHERE card_id='c1'",
                    params![],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap();
        assert!(ts_after_revoke > ts_after_grant);
        assert_eq!(rev_after_revoke, 7);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn vault_page_paginates_filters_and_keeps_pending_reviews_separate() {
        let root = std::env::temp_dir().join(format!(
            "luna-char-mem-page-{}-{}",
            std::process::id(),
            crate::memory::now_ms()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::at(&root).unwrap();
        store.ensure_role("c1").unwrap();
        let today = "2026-12-30";
        store
            .write_with(|tx| {
                for i in 0..5_i64 {
                    let content = if i % 2 == 0 {
                        format!("喜欢抹茶拿铁 #{i}")
                    } else {
                        format!("周末去爬山 #{i}")
                    };
                    tx.execute(
                        "INSERT INTO memories(
                            card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                            importance,emotion,pinned,created_at_ms,updated_at_ms,source_at_ms,
                            strength_on,evidence_on,source_scope,is_private
                        ) VALUES('c1',?1,0,1,'t','',?2,?2,?2,4,0,?3,?4,?4,?4,?5,?5,'dm',0)",
                        params![format!("n{i}"), content, i == 0, 100 + i, today],
                    )?;
                }
                tx.execute(
                    "INSERT INTO memories(
                        card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                        importance,emotion,pinned,created_at_ms,updated_at_ms,source_at_ms,
                        strength_on,evidence_on,source_scope,is_private
                    ) VALUES('c1','rev1',0,0,'t','','待确认搬家','待确认搬家','搬家',4,0,0,999,999,999,?1,?1,'dm',0)",
                    params![today],
                )?;
                tx.execute(
                    "INSERT INTO note_context(card_id,note_id,phase) VALUES('c1','rev1','review')",
                    [],
                )?;
                tx.execute(
                    "INSERT INTO memories(
                        card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                        importance,emotion,retired,created_at_ms,updated_at_ms,source_at_ms,
                        strength_on,evidence_on,source_scope,is_private
                    ) VALUES('c1','ret1',0,1,'t','','已退休','已退休','已退休',3,0,1,500,500,500,?1,?1,'dm',0)",
                    params![today],
                )?;
                tx.execute(
                    "INSERT INTO memories(
                        card_id,note_id,kind,origin,topic,subject,content,normalized,terms,
                        importance,emotion,expires_on,created_at_ms,updated_at_ms,source_at_ms,
                        strength_on,evidence_on,source_scope,is_private
                    ) VALUES('c1','exp1',0,1,'t','','已过期','已过期','已过期',3,0,'2020-01-01',600,600,600,'2020-01-01','2020-01-01','dm',0)",
                    [],
                )?;
                Ok(())
            })
            .unwrap();

        let p1 = store.vault_page("c1", "星河", today, None, 0, 2).unwrap();
        assert_eq!(p1.total_entries, 5);
        assert_eq!(p1.total_all_entries, 8);
        assert!(p1.has_more);
        assert_eq!(p1.next_offset, 2);
        assert_eq!(p1.pending_reviews.len(), 1);
        assert_eq!(p1.pending_reviews[0].id, "rev1");
        assert_eq!(
            p1.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            vec!["n0", "n4"]
        );

        let p2 = store.vault_page("c1", "星河", today, None, p1.next_offset, 2).unwrap();
        assert!(p2.has_more);
        assert_eq!(p2.next_offset, 4);
        assert_eq!(
            p2.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            vec!["n3", "n2"]
        );

        let p3 = store.vault_page("c1", "星河", today, None, p2.next_offset, 2).unwrap();
        assert!(!p3.has_more);
        assert_eq!(p3.next_offset, 5);
        assert_eq!(
            p3.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            vec!["n1"]
        );

        let filtered = store.vault_page("c1", "星河", today, Some("抹茶"), 0, 2).unwrap();
        assert_eq!(filtered.total_entries, 3);
        assert!(filtered.has_more);
        assert_eq!(
            filtered.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            vec!["n0", "n4"]
        );
        let filtered2 = store.vault_page("c1", "星河", today, Some("抹茶"), 2, 2).unwrap();
        assert!(!filtered2.has_more);
        assert_eq!(
            filtered2.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            vec!["n2"]
        );
        // Wildcard characters must match literally, not as SQL LIKE wildcards.
        let literal = store.vault_page("c1", "星河", today, Some("%"), 0, 10).unwrap();
        assert_eq!(literal.total_entries, 0);

        // Mutation across pages immediately updates pagination order and totals.
        store.remove_note("c1", "n4", 2000).unwrap();
        let after = store.vault_page("c1", "星河", today, None, 0, 2).unwrap();
        assert_eq!(after.total_entries, 4);
        assert_eq!(
            after.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            vec!["n0", "n3"]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn group_memory_page_paginates_sections_independently() {
        let root = std::env::temp_dir().join(format!(
            "luna-group-mem-page-{}-{}",
            std::process::id(),
            crate::memory::now_ms()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::at(&root).unwrap();
        store
            .write_with(|tx| {
                tx.execute(
                    "INSERT INTO chat_groups(group_id,name,announcement,created_at_ms,updated_at_ms) VALUES('g1','测试群','',100,100)",
                    [],
                )?;
                tx.execute(
                    "INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms) VALUES('g1','c1','甲','',100),('g1','c2','乙','',100),('g1','c3','丙','',100)",
                    [],
                )?;
                for i in 0..4_i64 {
                    tx.execute(
                        "INSERT INTO group_lore(group_id,lore_id,content,updated_at_ms) VALUES('g1',?1,?2,?3)",
                        params![format!("l{i}"), format!("梗{i}"), 100 + i],
                    )?;
                }
                tx.execute(
                    "INSERT INTO group_member_relations(group_id,from_card_id,to_card_id,impression,updated_at_ms) VALUES('g1','c1','c2','很熟',200),('g1','c2','c3','爱拌嘴',190),('g1','c3','c1','靠谱',180)",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        let page1 = super::load_group_memory_page_from(&store, "g1".into(), 0, Some(2), 0, Some(1), 0, Some(10)).unwrap();
        assert_eq!(page1.lore_total, 4);
        assert!(page1.lore_has_more);
        assert_eq!(page1.lore.iter().map(|l| l.lore_id.as_str()).collect::<Vec<_>>(), vec!["l3", "l2"]);
        assert_eq!(page1.relations_total, 3);
        assert!(page1.relations_has_more);
        assert_eq!(page1.relations.len(), 1);
        assert_eq!(page1.shared_notes_total, 0);
        assert!(!page1.shared_notes_has_more);

        let lore_only = super::load_group_memory_page_from(&store, "g1".into(), 2, Some(2), 0, Some(0), 0, Some(0)).unwrap();
        assert!(!lore_only.lore_has_more);
        assert_eq!(lore_only.lore.iter().map(|l| l.lore_id.as_str()).collect::<Vec<_>>(), vec!["l1", "l0"]);
        assert!(lore_only.relations.is_empty());
        assert_eq!(lore_only.relations_total, 3);
        let _ = std::fs::remove_dir_all(&root);
    }
}
