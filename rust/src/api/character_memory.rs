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
