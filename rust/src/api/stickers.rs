use serde::{Deserialize, Serialize};

use crate::memory::Store;
use crate::stickers;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StickerLibraryScope {
    User,
    Ai,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StickerDto {
    pub sticker_id: String,
    pub file_path: String,
    pub thumb_path: String,
    pub mime_type: String,
    pub is_animated: bool,
    pub width: i32,
    pub height: i32,
    pub sha256: String,
    pub sort_order: i32,
    pub created_at_ms: i64,
    pub description: Option<String>,
}

/// Media already owned by the conversation. The library can delete its copy
/// independently, including while a detached reply is being delivered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StickerMediaDto {
    pub sticker_id: Option<String>,
    pub file_path: String,
    pub thumb_path: String,
    pub mime_type: String,
    pub is_animated: bool,
    pub width: i32,
    pub height: i32,
    pub sha256: String,
    pub description: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct StickerAddResultDto {
    pub added_ids: Vec<String>,
    pub limit_reached: bool,
}

fn read_store<T>(f: impl FnOnce(&rusqlite::Connection) -> crate::memory::DbResult<T>) -> Result<T, String> {
    Store::current()
        .and_then(|store| store.read_with(f))
        .map_err(|err| err.to_string())
}

fn write_store<T>(f: impl FnOnce(&rusqlite::Transaction<'_>) -> crate::memory::DbResult<T>) -> Result<T, String> {
    Store::current()
        .and_then(|store| store.write_with(f))
        .map_err(|err| err.to_string())
}

pub fn list_stickers(scope: StickerLibraryScope) -> Result<Vec<StickerDto>, String> {
    read_store(|conn| stickers::list(conn, scope))
}

pub fn add_stickers(
    scope: StickerLibraryScope,
    stickers: Vec<StickerDto>,
) -> Result<StickerAddResultDto, String> {
    write_store(|tx| stickers::add(tx, scope, stickers))
}

pub fn move_stickers_to_front(sticker_ids: Vec<String>) -> Result<(), String> {
    write_store(|tx| stickers::move_to_front(tx, sticker_ids))
}

pub fn delete_stickers(
    scope: StickerLibraryScope,
    sticker_ids: Vec<String>,
) -> Result<Vec<StickerDto>, String> {
    write_store(|tx| stickers::delete(tx, scope, sticker_ids))
}

pub fn sticker_descriptions(sha256: Vec<String>) -> Result<Vec<Option<String>>, String> {
    read_store(|conn| stickers::descriptions(conn, sha256))
}

pub async fn schedule_ai_sticker_tagging() {
    stickers::schedule_library();
}

pub fn record_sticker_delivery(
    card_id: String,
    sticker_id: String,
    sent_at_ms: i64,
) -> Result<(), String> {
    write_store(|tx| stickers::record_delivery(tx, &card_id, &sticker_id, sent_at_ms))
}
