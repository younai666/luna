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
    /// Local minutes for an already indexed prefix, starting at expected_timed_count.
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

pub fn count_character_memory_entries(card_id: String) -> Result<u32, String> {
    card_name(&card_id)?;
    storage()?
        .count_entries(&card_id)
        .map_err(|error| error.to_string())
}

pub fn add_or_update_memory_entry(
    card_id: String,
    entry_id: Option<String>,
    content: String,
    importance: u8,
    pinned: bool,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    card_name(&card_id)?;
    let store = storage()?;
    store
        .save_note(
            &card_id,
            entry_id.as_deref(),
            &content,
            importance,
            pinned,
            &today,
            now_ms(),
        )
        .map_err(|error| error.to_string())?;
    vault(&store, &card_id, &today)
}

pub fn toggle_memory_entry_pin(
    card_id: String,
    entry_id: String,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    card_name(&card_id)?;
    let store = storage()?;
    store
        .pin(&card_id, &entry_id, &today, now_ms())
        .map_err(|error| error.to_string())?;
    vault(&store, &card_id, &today)
}

pub fn delete_memory_entry(
    card_id: String,
    entry_id: String,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    card_name(&card_id)?;
    let store = storage()?;
    store
        .remove_note(&card_id, &entry_id, now_ms())
        .map_err(|error| error.to_string())?;
    vault(&store, &card_id, &today)
}

pub fn set_memory_entry_archived(
    card_id: String,
    entry_id: String,
    archived: bool,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    card_name(&card_id)?;
    let store = storage()?;
    store
        .set_note_archived(&card_id, &entry_id, archived, &today, now_ms())
        .map_err(|error| error.to_string())?;
    vault(&store, &card_id, &today)
}

pub fn delete_recent_memory_background(
    card_id: String,
    conversation_id: String,
    background_id: String,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    card_name(&card_id)?;
    let store = storage()?;
    store
        .remove_background(&card_id, &conversation_id, &background_id, now_ms())
        .map_err(|error| error.to_string())?;
    vault(&store, &card_id, &today)
}

pub fn update_character_memory_summary(
    card_id: String,
    summary: String,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    card_name(&card_id)?;
    let store = storage()?;
    store
        .set_impression(&card_id, &summary, now_ms())
        .map_err(|error| error.to_string())?;
    vault(&store, &card_id, &today)
}

pub fn clear_character_memory(
    card_id: String,
    today: String,
) -> Result<CharacterMemoryVaultDto, String> {
    card_name(&card_id)?;
    let store = storage()?;
    store
        .clear_role(&card_id, now_ms())
        .map_err(|error| error.to_string())?;
    vault(&store, &card_id, &today)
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
) -> Result<CharacterMemoryVaultDto, String> {
    card_name(&card_id)?;
    refresh(card_id.clone(), today.clone(), request_id).await?;
    tokio::task::spawn_blocking(move || vault(&storage()?, &card_id, &today))
        .await
        .map_err(|error| error.to_string())?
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
        let mut q=db.prepare("SELECT g.group_id,g.name,p.note_id IS NOT NULL FROM chat_groups g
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
            "INSERT INTO note_sharing(card_id,note_id,group_id) VALUES(?1,?2,?3)",
            params![card_id, entry_id, group],
        )?;
    }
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
