use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::*;
use crate::api::chat_completion::clean_assistant_display;

const MANIFEST: &str = "chat_history.json";
const BACKUP: &str = "chat_history.json.bak";
const BLOCK_SIZE: usize = 64;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    version: u32,
    conversations: Vec<LegacyConversation>,
    active_conversation_id: Option<String>,
    #[serde(default)]
    conversation_seq: i64,
    #[serde(default)]
    message_seq: i64,
    #[serde(default)]
    unique_message_ids: bool,
    #[serde(default)]
    sent_composer_drafts: BTreeMap<String, i64>,
    messages_by_conversation: Option<BTreeMap<String, serde_json::Value>>,
    blocks: Option<BTreeMap<String, Vec<Block>>>,
    token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyConversation {
    id: String,
    title: Option<String>,
    character_card_id: Option<String>,
    group_id: Option<String>,
    #[serde(default)]
    is_pinned: bool,
    #[serde(default)]
    is_archived: bool,
    #[serde(default)]
    has_unread: bool,
    unread_count: Option<u32>,
}

#[derive(Deserialize)]
struct Block(String, usize, u32);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyDraft {
    revision: i64,
    #[serde(default)]
    text: String,
    quote_id: Option<String>,
    #[serde(default)]
    photos: Vec<LegacyDraftPhoto>,
}

#[derive(Deserialize)]
struct LegacyDraftPhoto {
    file: String,
    name: String,
}

#[derive(Default)]
struct Import {
    active: Option<String>,
    conversation_seq: i64,
    message_seq: i64,
    drafts: BTreeMap<String, i64>,
    conversations: Vec<(PrivateChatConversationDto, Vec<PrivateChatMessageDto>)>,
}

enum ManifestRead {
    Missing,
    Valid(Import),
    Damaged(String),
}

#[derive(Debug)]
struct UnsupportedManifest(u32);

impl std::fmt::Display for UnsupportedManifest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "旧版聊天记录版本 {} 不受支持", self.0)
    }
}

impl std::error::Error for UnsupportedManifest {}

pub(super) fn initialize(db: &mut Connection, root: &Path) -> DbResult<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    match tx.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))? {
        0 => tx.execute_batch(include_str!("schema.sql"))?,
        1 => (),
        _ => return Err("单聊数据库版本不受支持".into()),
    }
    // Optional indexes only: old v1 files and backups remain readable.
    tx.execute_batch(
        "CREATE INDEX IF NOT EXISTS private_chat_memory_exceptions
            ON private_chat_messages(conversation_id,position)
            WHERE json_extract(payload,'$.recall') IS NOT NULL OR json_extract(payload,'$.replyTurnId') IS NOT NULL;
         CREATE INDEX IF NOT EXISTS private_chat_memory_exceptions_cov
            ON private_chat_messages(
                conversation_id,
                position,
                id,
                json_extract(payload,'$.replyTurnId') IS NOT NULL AND lower(json_extract(payload,'$.sender'))='ai',
                json_extract(payload,'$.recall') IS NOT NULL
            )
            WHERE json_extract(payload,'$.recall') IS NOT NULL OR json_extract(payload,'$.replyTurnId') IS NOT NULL;
         CREATE INDEX IF NOT EXISTS private_chat_call_records
            ON private_chat_messages(conversation_id,position)
            WHERE id GLOB 'call_*' AND id=json_extract(payload,'$.callId');",
    )?;
    let archive: Option<Option<String>> = tx
        .query_row(
            "SELECT legacy_to_archive FROM private_chat_state WHERE singleton = 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let archive = match archive {
        Some(archive) => archive,
        None => {
            let (import, archive) = read_history(root)?;
            write_import(&tx, import, archive)?;
            write_composer_drafts(&tx, read_drafts(root)?)?;
            archive.map(str::to_owned)
        }
    };
    tx.commit()?;
    if archive.is_some() {
        let finish = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let source: Option<String> = finish.query_row(
            "SELECT legacy_to_archive FROM private_chat_state WHERE singleton = 1",
            [],
            |row| row.get(0),
        )?;
        if let Some(source) = source {
            archive_history(root, &source)?;
            finish.execute(
                "UPDATE private_chat_state SET legacy_to_archive = NULL WHERE singleton = 1",
                [],
            )?;
        }
        finish.commit()?;
    }
    Ok(())
}

fn read_drafts(root: &Path) -> DbResult<Vec<PrivateChatComposerDraftDto>> {
    let bytes = match fs::read(root.join("composer_drafts.json")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let entries = serde_json::from_slice::<BTreeMap<String, serde_json::Value>>(&bytes)
        .map_err(|error| format!("旧版输入草稿格式无效：{error}"))?;
    entries
        .into_iter()
        .filter(|(scope, _)| {
            ["chat/", "role/", "merged/"]
                .iter()
                .any(|prefix| scope.starts_with(prefix))
        })
        .map(|(scope, value)| {
            let draft = serde_json::from_value::<LegacyDraft>(value)
                .map_err(|error| format!("旧版单聊草稿格式无效：{error}"))?;
            if draft.revision <= 0
                || draft
                    .photos
                    .iter()
                    .any(|photo| !draft_photo_name(&photo.file))
            {
                return Err("旧版单聊草稿的序号或图片名称无效".into());
            }
            Ok(PrivateChatComposerDraftDto {
                scope,
                revision: draft.revision,
                text: draft.text,
                quote_id: draft.quote_id,
                photos: draft
                    .photos
                    .into_iter()
                    .map(|photo| PrivateChatPhotoDto {
                        path: photo.file,
                        name: photo.name,
                    })
                    .collect(),
            })
        })
        .collect()
}

fn draft_photo_name(name: &str) -> bool {
    let Some((stem, ext)) = name.split_once('.') else {
        return false;
    };
    let Some((time, nonce)) = stem.split_once('_') else {
        return false;
    };
    !time.is_empty()
        && !nonce.is_empty()
        && time
            .bytes()
            .chain(nonce.bytes())
            .all(|b| b.is_ascii_digit())
        && (1..=10).contains(&ext.len())
        && ext
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

fn read_history(root: &Path) -> DbResult<(Import, Option<&'static str>)> {
    match read_manifest(root, MANIFEST)? {
        ManifestRead::Valid(history) => Ok((history, Some(MANIFEST))),
        ManifestRead::Missing => match read_manifest(root, BACKUP)? {
            ManifestRead::Valid(history) => Ok((history, Some(BACKUP))),
            ManifestRead::Missing => Ok((Import::default(), None)),
            ManifestRead::Damaged(error) => Err(error.into()),
        },
        ManifestRead::Damaged(primary) => match read_manifest(root, BACKUP)? {
            // Older Luna recovered the previous complete commit after damage.
            // Keep both the rejected primary and the usable backup on disk.
            ManifestRead::Valid(history) => Ok((history, Some(MANIFEST))),
            ManifestRead::Missing | ManifestRead::Damaged(_) => Err(primary.into()),
        },
    }
}

fn read_manifest(root: &Path, name: &str) -> DbResult<ManifestRead> {
    let bytes = match fs::read(root.join(name)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(ManifestRead::Missing),
        Err(error) => return Err(error.into()),
    };
    match parse_manifest(root, &bytes) {
        Ok(history) => Ok(ManifestRead::Valid(history)),
        Err(error) if error.is::<UnsupportedManifest>() => Err(error),
        Err(error) => Ok(ManifestRead::Damaged(format!(
            "旧版聊天记录 {name} 格式无效：{error}"
        ))),
    }
}

fn parse_manifest(root: &Path, bytes: &[u8]) -> DbResult<Import> {
    let mut manifest: Manifest = serde_json::from_slice(bytes)?;
    match manifest.version {
        1 if manifest.messages_by_conversation.is_some() => (),
        2 if manifest.blocks.is_some() && manifest.token.is_some() => (),
        1 | 2 => return Err("缺少消息清单".into()),
        version => return Err(UnsupportedManifest(version).into()),
    }
    if manifest.conversation_seq < 0
        || manifest.message_seq < 0
        || manifest
            .sent_composer_drafts
            .values()
            .any(|revision| *revision <= 0)
    {
        return Err("会话或草稿序号无效".into());
    }
    let mut history = Import {
        active: manifest.active_conversation_id,
        conversation_seq: manifest.conversation_seq,
        message_seq: manifest.message_seq,
        drafts: manifest.sent_composer_drafts,
        conversations: Vec::with_capacity(manifest.conversations.len()),
    };
    let mut conversation_ids = HashSet::new();
    for conversation in manifest.conversations {
        let id = conversation.id.trim();
        if id.is_empty() || !conversation_ids.insert(id.to_owned()) {
            return Err("会话 ID 缺失或重复".into());
        }
        if conversation.group_id.is_some_and(|id| !id.is_empty()) {
            continue;
        }
        let mut messages = if manifest.version == 1 {
            match manifest
                .messages_by_conversation
                .as_mut()
                .unwrap()
                .remove(id)
            {
                Some(raw) => serde_json::from_value::<Vec<PrivateChatMessageDto>>(raw)?,
                None => Vec::new(),
            }
        } else {
            let blocks = manifest
                .blocks
                .as_mut()
                .unwrap()
                .remove(id)
                .unwrap_or_default();
            read_blocks(root, blocks)?
        };
        let mut previous = None;
        for message in &mut messages {
            normalize_message(message, previous.as_ref())?;
            history.message_seq = history
                .message_seq
                .max(sequence(&message.id, "msg_").unwrap_or(0));
            previous = Some((
                sequence(&message.id, "msg_"),
                message.sender,
                message.reply_group_id.clone(),
                message.id.clone(),
            ));
        }
        history.conversation_seq = history
            .conversation_seq
            .max(sequence(id, "chat_").unwrap_or(0));
        history.conversations.push((
            PrivateChatConversationDto {
                id: id.to_owned(),
                card_id: conversation.character_card_id,
                title: conversation
                    .title
                    .as_deref()
                    .map(str::trim)
                    .filter(|title| !title.is_empty())
                    .unwrap_or("新对话")
                    .to_owned(),
                pinned: conversation.is_pinned,
                archived: conversation.is_archived,
                unread_count: conversation
                    .unread_count
                    .unwrap_or(u32::from(conversation.has_unread)),
            },
            messages,
        ));
    }
    let remaining_ids = manifest
        .messages_by_conversation
        .iter()
        .flat_map(|rows| rows.keys())
        .chain(manifest.blocks.iter().flat_map(|rows| rows.keys()));
    if remaining_ids
        .into_iter()
        .any(|id| !conversation_ids.contains(id))
    {
        return Err("消息清单包含不存在的会话".into());
    }
    if history
        .active
        .as_ref()
        .is_some_and(|id| !history.conversations.iter().any(|(chat, _)| &chat.id == id))
    {
        history.active = None;
    }
    for (_, messages) in &mut history.conversations {
        normalize_ids(
            messages,
            &mut history.message_seq,
            manifest.unique_message_ids,
        )?;
    }
    Ok(history)
}

fn read_blocks(root: &Path, blocks: Vec<Block>) -> DbResult<Vec<PrivateChatMessageDto>> {
    let mut messages = Vec::new();
    let len = blocks.len();
    let directory = root.join("chat_history_parts");
    for (index, Block(name, count, hash)) in blocks.into_iter().enumerate() {
        let valid_name = name.strip_suffix(".json").is_some_and(|stem| {
            let fields: Vec<_> = stem.split('_').collect();
            fields.len() == 3
                && fields
                    .iter()
                    .all(|field| !field.is_empty() && field.bytes().all(|c| c.is_ascii_digit()))
        });
        if !valid_name
            || !(1..=BLOCK_SIZE).contains(&count)
            || (index + 1 < len && count != BLOCK_SIZE)
        {
            return Err("旧版消息分块清单无效".into());
        }
        let bytes = fs::read(directory.join(name))?;
        if block_hash(&bytes) != hash {
            return Err("旧版消息分块校验失败".into());
        }
        let mut rows = serde_json::from_slice::<Vec<PrivateChatMessageDto>>(&bytes)?;
        if rows.len() != count {
            return Err("旧版消息分块数量不一致".into());
        }
        messages.append(&mut rows);
    }
    Ok(messages)
}

pub(super) fn block_hash(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c9dc5, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x01000193)
    })
}

fn sequence(id: &str, prefix: &str) -> Option<i64> {
    id.strip_prefix(prefix)?.parse().ok()
}

fn normalize_message(
    message: &mut PrivateChatMessageDto,
    previous: Option<&(Option<i64>, PrivateChatSender, Option<String>, String)>,
) -> DbResult<()> {
    message.id = message.id.trim().to_owned();
    if message.id.is_empty() {
        return Err("消息 ID 缺失".into());
    }
    if message
        .photos
        .iter()
        .any(|photo| photo.path.trim().is_empty())
        || message.sticker.as_ref().is_some_and(|sticker| {
            sticker.file_path.is_empty()
                || sticker.thumb_path.is_empty()
                || sticker.width == 0
                || sticker.height == 0
        })
    {
        return Err("旧版消息的图片或表情附件无效".into());
    }
    message.sent_at_ms = message
        .sent_at_ms
        .filter(|time| (0..=8_640_000_000_000_000).contains(time));
    message.sent_at_offset_minutes = message
        .sent_at_offset_minutes
        .filter(|offset| (-1439..=1439).contains(offset));
    message.reply_group_id = message.reply_group_id.take().filter(|id| !id.is_empty());
    message.reply_turn_id = message.reply_turn_id.take().filter(|id| !id.is_empty());
    message.reply_to_message_id = message
        .reply_to_message_id
        .take()
        .filter(|id| !id.is_empty() && id != &message.id);
    if message.sender == PrivateChatSender::Ai {
        message.text = clean_assistant_display(&message.text);
        if let Some(recall) = message.recall.as_mut() {
            recall.text = clean_assistant_display(&recall.text);
            message.text.clear();
        }
        if message.reply_group_id.is_none() {
            message.reply_group_id = message.reply_turn_id.clone();
        }
        if message.reply_group_id.is_none() && message.sent_at_ms.is_some() {
            if let (Some(seq), Some((Some(prior), sender, group, id))) =
                (sequence(&message.id, "msg_"), previous)
            {
                if prior.checked_add(1) == Some(seq) {
                    message.reply_group_id = if *sender == PrivateChatSender::User {
                        Some(id.clone())
                    } else {
                        group.clone()
                    };
                }
            }
        }
    }
    Ok(())
}

fn normalize_ids(
    messages: &mut [PrivateChatMessageDto],
    next_sequence: &mut i64,
    marked_unique: bool,
) -> DbResult<()> {
    let mut used = HashSet::with_capacity(messages.len());
    let mut remapped = HashMap::new();
    for message in messages {
        if !used.insert(message.id.clone()) {
            if marked_unique {
                return Err("标记为唯一的消息 ID 出现重复".into());
            }
            *next_sequence = next_sequence.checked_add(1).ok_or("消息序号超出范围")?;
            let id = format!("msg_{next_sequence}");
            remapped.insert(std::mem::replace(&mut message.id, id.clone()), id.clone());
            used.insert(id);
        }
        for link in [
            &mut message.reply_to_message_id,
            &mut message.reply_group_id,
            &mut message.interjected_during_reply_id,
            &mut message.reply_turn_id,
        ] {
            if let Some(id) = link.as_ref().and_then(|id| remapped.get(id)) {
                *link = Some(id.clone());
            }
        }
    }
    Ok(())
}

fn write_import(db: &Connection, history: Import, archive: Option<&str>) -> DbResult<()> {
    let conversation_count = history.conversations.len();
    let mut message_count = 0;
    {
        let mut stmt = db.prepare_cached(
            "INSERT INTO private_chat_conversations(id, card_id, title, pinned, archived, unread_count, list_order)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for (index, (chat, rows)) in history.conversations.into_iter().enumerate() {
            stmt.execute(params![
                chat.id,
                chat.card_id,
                chat.title,
                chat.pinned,
                chat.archived,
                chat.unread_count,
                index as i64
            ])?;
            message_count += rows.len();
            insert_messages(db, &chat.id, 0, POSITION_STEP, rows)?;
        }
    }
    let actual: (i64, i64) = db.query_row(
        "SELECT (SELECT count(*) FROM private_chat_conversations),
                (SELECT count(*) FROM private_chat_messages)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if actual != (conversation_count as i64, message_count as i64) {
        return Err("迁移前后会话或消息数量不一致".into());
    }
    let mut draft = db.prepare_cached("INSERT INTO private_chat_sent_drafts VALUES (?1, ?2)")?;
    for (scope, revision) in history.drafts {
        draft.execute(params![scope, revision])?;
    }
    db.execute(
        "INSERT INTO private_chat_state VALUES (1, ?1, ?2, ?3, 1, ?4)",
        params![
            history.active,
            history.conversation_seq,
            history.message_seq,
            archive
        ],
    )?;
    Ok(())
}

fn archive_history(root: &Path, name: &str) -> DbResult<()> {
    let source = root.join(name);
    let backup: PathBuf = root.join(format!("{name}.migrated"));
    if source.try_exists()? {
        if backup.try_exists()? {
            return Err("旧版聊天记录的迁移备份已存在".into());
        }
        fs::rename(&source, &backup).map_err(|error| format!("无法归档旧版聊天记录：{error}"))?;
    }
    Ok(())
}
