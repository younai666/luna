use std::collections::HashSet;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Deserialize;

use crate::api::stickers::{StickerAddResultDto, StickerDto, StickerLibraryScope, StickerMediaDto};
use crate::memory::{now_ms, terms, DbResult};

mod media;
mod selection;
mod tagging;

pub(crate) use media::{archive, archive_group, clear_group_media};
pub(crate) use selection::{
    feedback, playful_context, record_delivery, retrieve, retrieve_with_style, StickerQuery,
};
pub(crate) use tagging::{schedule_group, schedule_library, schedule_user};

const LIMIT: usize = 200;
const COLUMNS: &str = "sticker_id,file_path,thumb_path,mime_type,is_animated,width,height,
                      sha256,sort_order,created_at_ms,description";

impl StickerLibraryScope {
    fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Ai => "ai",
        }
    }
}

impl StickerDto {
    fn media(self) -> StickerMediaDto {
        StickerMediaDto {
            sticker_id: Some(self.sticker_id),
            file_path: self.file_path,
            thumb_path: self.thumb_path,
            mime_type: self.mime_type,
            is_animated: self.is_animated,
            width: self.width,
            height: self.height,
            sha256: self.sha256,
            description: self.description,
        }
    }
}

fn decode_sticker(row: &Row<'_>) -> rusqlite::Result<StickerDto> {
    Ok(StickerDto {
        sticker_id: row.get(0)?,
        file_path: row.get(1)?,
        thumb_path: row.get(2)?,
        mime_type: row.get(3)?,
        is_animated: row.get(4)?,
        width: row.get(5)?,
        height: row.get(6)?,
        sha256: row.get(7)?,
        sort_order: row.get(8)?,
        created_at_ms: row.get(9)?,
        description: row.get(10)?,
    })
}

pub(crate) fn list(conn: &Connection, scope: StickerLibraryScope) -> DbResult<Vec<StickerDto>> {
    let mut query = conn.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM stickers WHERE library_scope=?1 ORDER BY sort_order,sticker_id"
    ))?;
    let rows = query.query_map([scope.as_str()], decode_sticker)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn add(
    conn: &Connection,
    scope: StickerLibraryScope,
    stickers: Vec<StickerDto>,
) -> DbResult<StickerAddResultDto> {
    let mut known = list(conn, scope)?
        .into_iter()
        .map(|row| row.sha256)
        .collect::<HashSet<_>>();
    let mut insert = conn.prepare_cached(
        "INSERT INTO stickers(sticker_id,file_path,thumb_path,mime_type,is_animated,width,
                              height,sha256,sort_order,created_at_ms,library_scope)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
    )?;
    let mut result = StickerAddResultDto {
        added_ids: Vec::new(),
        limit_reached: false,
    };
    for row in stickers {
        if known.contains(&row.sha256) {
            continue;
        }
        if known.len() >= LIMIT {
            result.limit_reached = true;
            break;
        }
        insert.execute(params![
            row.sticker_id,
            row.file_path,
            row.thumb_path,
            row.mime_type,
            row.is_animated,
            row.width,
            row.height,
            row.sha256,
            known.len() as i32,
            now_ms(),
            scope.as_str(),
        ])?;
        known.insert(row.sha256);
        result.added_ids.push(row.sticker_id);
    }
    Ok(result)
}

pub(crate) fn move_to_front(conn: &Connection, ids: Vec<String>) -> DbResult<()> {
    let ids: HashSet<_> = ids.into_iter().collect();
    let (front, rest): (Vec<_>, Vec<_>) = list(conn, StickerLibraryScope::User)?
        .into_iter()
        .partition(|row| ids.contains(&row.sticker_id));
    set_order(conn, front.into_iter().chain(rest))
}

pub(crate) fn delete(
    conn: &Connection,
    scope: StickerLibraryScope,
    ids: Vec<String>,
) -> DbResult<Vec<StickerDto>> {
    let ids: HashSet<_> = ids.into_iter().collect();
    let (removed, rest): (Vec<_>, Vec<_>) = list(conn, scope)?
        .into_iter()
        .partition(|row| ids.contains(&row.sticker_id));
    for row in &removed {
        conn.execute(
            "DELETE FROM stickers WHERE sticker_id=?1",
            [&row.sticker_id],
        )?;
    }
    set_order(conn, rest.into_iter())?;
    Ok(removed)
}

fn set_order(conn: &Connection, rows: impl Iterator<Item = StickerDto>) -> DbResult<()> {
    let mut update =
        conn.prepare_cached("UPDATE stickers SET sort_order=?1 WHERE sticker_id=?2")?;
    for (index, row) in rows.enumerate() {
        let next = index as i32;
        if next != row.sort_order {
            update.execute(params![next, row.sticker_id])?;
        }
    }
    Ok(())
}

pub(crate) fn ready(conn: &Connection) -> DbResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM stickers WHERE library_scope='ai')",
        [],
        |row| row.get(0),
    )?)
}

pub(crate) fn label_summary(conn: &Connection) -> DbResult<Vec<String>> {
    let mut query = conn.prepare_cached(
        "WITH catalog AS (
            SELECT emotion,tags FROM stickers
            WHERE library_scope='ai' AND tagged_at_ms IS NOT NULL
         ), labels(word,emotion) AS (
            SELECT emotion,1 FROM catalog UNION ALL
            SELECT tag.value,0 FROM catalog, json_each(catalog.tags) tag
         )
         SELECT word FROM labels WHERE length(word) BETWEEN 2 AND 12
         GROUP BY word ORDER BY count(*) DESC,max(emotion) DESC,word LIMIT 8",
    )?;
    let rows = query.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Labels {
    emotion: String,
    vibe: String,
    description: String,
    tags: Vec<String>,
}

impl Labels {
    pub(crate) fn clean(mut self) -> Option<Self> {
        fn field(value: &str, max: usize) -> String {
            value
                .chars()
                .map(|ch| match ch {
                    '[' | '［' | '【' | '<' => '（',
                    ']' | '］' | '】' | '>' => '）',
                    ch if ch.is_whitespace() || ch.is_control() => ' ',
                    ch => ch,
                })
                .take(max)
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        }
        self.emotion = field(&self.emotion, 24);
        self.vibe = selection::category(&field(&self.vibe, 48)).to_owned();
        self.description = field(&self.description, 120);
        self.tags = self
            .tags
            .iter()
            .take(8)
            .map(|tag| field(tag, 24))
            .filter(|tag| !tag.is_empty())
            .collect();
        (!self.description.is_empty() && !self.emotion.is_empty()).then_some(self)
    }

    fn terms(&self) -> String {
        terms::index(&[
            &self.emotion,
            &self.vibe,
            &self.description,
            &self.tags.join(" "),
        ])
    }
}

fn known_labels(conn: &Connection, sha256: &str) -> DbResult<Option<Labels>> {
    Ok(conn
        .prepare_cached(
            "SELECT emotion,vibe,description,tags FROM sticker_history_labels WHERE sha256=?1
             UNION ALL SELECT emotion,vibe,description,tags FROM stickers
              WHERE sha256=?1 AND tagged_at_ms IS NOT NULL LIMIT 1",
        )?
        .query_row([sha256], |row| {
            let tags: String = row.get(3)?;
            Ok(Labels {
                emotion: row.get(0)?,
                vibe: row.get(1)?,
                description: row.get(2)?,
                tags: serde_json::from_str(&tags).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        3,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })?,
            })
        })
        .optional()?)
}

pub(crate) fn descriptions(
    conn: &Connection,
    hashes: Vec<String>,
) -> DbResult<Vec<Option<String>>> {
    hashes
        .into_iter()
        .map(|hash| description(conn, &hash))
        .collect()
}

pub(crate) fn description(conn: &Connection, hash: &str) -> DbResult<Option<String>> {
    let mut query = conn.prepare_cached(
        "SELECT description FROM sticker_history_labels WHERE sha256=?1
         UNION ALL SELECT description FROM stickers
          WHERE sha256=?1 AND tagged_at_ms IS NOT NULL LIMIT 1",
    )?;
    Ok(query.query_row([hash], |row| row.get(0)).optional()?)
}

fn tag_ai(conn: &Connection, id: &str, labels: &Labels) -> DbResult<()> {
    let tags = serde_json::to_string(&labels.tags)?;
    let changed = conn.execute(
        "UPDATE stickers SET emotion=?2,vibe=?3,description=?4,tags=?5,tagged_at_ms=?6
         WHERE sticker_id=?1 AND library_scope='ai' AND tagged_at_ms IS NULL",
        params![
            id,
            labels.emotion,
            labels.vibe,
            labels.description,
            tags,
            now_ms()
        ],
    )?;
    if changed != 0 {
        conn.execute(
            "INSERT INTO ai_stickers_fts(rowid,sticker_id,terms)
             SELECT rowid,sticker_id,?2 FROM stickers WHERE sticker_id=?1",
            params![id, labels.terms()],
        )?;
    }
    Ok(())
}

fn tag_user(conn: &Connection, sha: &str, labels: &Labels) -> DbResult<()> {
    let tags = serde_json::to_string(&labels.tags)?;
    conn.execute(
        "UPDATE stickers SET emotion=?2,vibe=?3,description=?4,tags=?5,tagged_at_ms=?6
         WHERE sha256=?1 AND library_scope='user' AND tagged_at_ms IS NULL",
        params![
            sha,
            labels.emotion,
            labels.vibe,
            labels.description,
            tags,
            now_ms()
        ],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO sticker_history_labels(sha256,emotion,vibe,description,tags)
         VALUES(?1,?2,?3,?4,?5)",
        params![sha, labels.emotion, labels.vibe, labels.description, tags],
    )?;
    Ok(())
}

pub(crate) fn extension(mime: &str) -> Option<&'static str> {
    match mime {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        "image/bmp" => Some("bmp"),
        "image/avif" => Some("avif"),
        "image/heif" => Some("heif"),
        _ => None,
    }
}

fn is_hash(sha: &str) -> bool {
    sha.len() == 64 && sha.bytes().all(|ch| ch.is_ascii_hexdigit())
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(crate) fn caption(description: Option<&str>) -> String {
    description.map_or_else(|| "[表情包]".into(), |text| format!("[表情包: {text}]"))
}

/// Sticker captions are image-derived context. Strip them before any evidence,
/// durable memory search, explicit remember/forget or public search routing.
pub(crate) fn without_captions(text: &str) -> std::borrow::Cow<'_, str> {
    let Some(start) = text.find("[表情包") else {
        return text.into();
    };
    let mut result = String::from(&text[..start]);
    let mut rest = &text[start..];
    while let Some(at) = rest.find("[表情包") {
        result.push_str(&rest[..at]);
        let tail = &rest[at + "[表情包".len()..];
        rest = match tail.strip_prefix(']') {
            Some(after) => after,
            None if tail.starts_with([':', '：']) => {
                let end = tail.find([']', '\n', '\r']).unwrap_or(tail.len());
                tail[end..].strip_prefix(']').unwrap_or(&tail[end..])
            }
            None => {
                result.push_str("[表情包");
                tail
            }
        };
    }
    result.push_str(rest);
    result.into()
}

#[cfg(test)]
mod tests;
