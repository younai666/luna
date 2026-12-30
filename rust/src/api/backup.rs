//! Android SAF moves only the sealed file. Databases are copied with SQLite, not by
//! copying a live main file and racing its WAL. Restore never opens the live DBs.
use super::provider_config::{backup_state, storage_dir_clone};
use crate::memory::{DbResult, Store, SCHEMA_VERSION};
use ring::{
    aead, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs::{self, File},
    io::{Read, Write},
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use zeroize::Zeroizing;

const HEADER: &[u8; 8] = b"LUNABK01";
const CHUNK: usize = 256 * 1024;
const CONFIG: &str = "luna_config/luna_state_v1.json";
const DB: [(&str, i64); 2] = [
    ("luna_config/memory.sqlite3", SCHEMA_VERSION),
    ("luna_core/private_chat.sqlite3", 1),
];
const MEDIA: [&str; 5] = [
    "luna_avatars",
    "luna_backgrounds",
    "luna_stickers",
    "luna_chat_media",
    "luna_group_media",
];
static TRANSFER: Mutex<()> = Mutex::new(());

// Every record has an authenticated ordinal. A sealed empty terminator makes a
// truncated file invalid even if it ended exactly on a chunk boundary.
struct Stream {
    key: aead::LessSafeKey,
    index: u64,
}
impl Stream {
    fn new(password: &str, salt: &[u8; 16]) -> DbResult<Self> {
        if password.chars().count() < 8 {
            return Err("密码至少需要 8 个字符".into());
        }
        let mut key = Zeroizing::new([0u8; 32]);
        const PBKDF2_ROUNDS: NonZeroU32 = match NonZeroU32::new(600_000) {
            Some(v) => v,
            None => panic!("PBKDF2 round count must be non-zero"),
        };
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            PBKDF2_ROUNDS,
            salt,
            password.as_bytes(),
            &mut *key,
        );
        let key =
            aead::UnboundKey::new(&aead::AES_256_GCM, &*key).map_err(|_| "无法创建备份密钥")?;
        Ok(Self {
            key: aead::LessSafeKey::new(key),
            index: 0,
        })
    }
    fn next(&mut self) -> aead::Nonce {
        self.index += 1;
        let mut bytes = [0u8; 12];
        bytes[4..].copy_from_slice(&self.index.to_be_bytes());
        aead::Nonce::assume_unique_for_key(bytes)
    }
    fn seal(&mut self, out: &mut File, mut data: Vec<u8>) -> DbResult<()> {
        let nonce = self.next();
        self.key
            .seal_in_place_append_tag(nonce, aead::Aad::from(HEADER), &mut data)
            .map_err(|_| "备份加密失败")?;
        out.write_all(&(data.len() as u32).to_be_bytes())?;
        out.write_all(&data)?;
        Ok(())
    }
    fn open(&mut self, input: &mut File) -> DbResult<Vec<u8>> {
        let mut len = [0u8; 4];
        input.read_exact(&mut len)?;
        let size = u32::from_be_bytes(len) as usize;
        if !(16..=CHUNK + 16).contains(&size) {
            return Err("备份记录无效".into());
        }
        let mut data = vec![0u8; size];
        input.read_exact(&mut data)?;
        let nonce = self.next();
        self.key
            .open_in_place(nonce, aead::Aad::from(HEADER), &mut data)
            .map_err(|_| "密码错误或备份已损坏")?;
        data.truncate(size - 16);
        Ok(data)
    }
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn scratch(path: PathBuf) -> DbResult<Scratch> {
    if path.exists() {
        fs::remove_dir_all(&path)?;
    }
    fs::create_dir_all(&path)?;
    Ok(Scratch(path))
}
fn media_files(root: &Path, dir: &Path, result: &mut Vec<(String, PathBuf)>) -> DbResult<()> {
    if !dir.exists() {
        return Ok(());
    }
    if dir.symlink_metadata()?.file_type().is_symlink() {
        return Err("媒体路径异常".into());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            media_files(root, &path, result)?;
        } else if kind.is_file() {
            result.push((
                path.strip_prefix(root)?
                    .to_str()
                    .ok_or("文件名无效")?
                    .replace('\\', "/"),
                path,
            ));
        }
    }
    Ok(())
}
fn export(root: &Path, cache: &Path, password: &str, config: &[u8]) -> DbResult<()> {
    let stage = scratch(cache.join("snapshot"))?;
    let mut files = Vec::new();
    let state = stage.0.join("state");
    fs::write(&state, config)?;
    files.push((CONFIG.into(), state));
    let sources = DB.map(|(path, _)| root.join(path));
    let locks = sources
        .iter()
        .map(|src| {
            let db = Connection::open_with_flags(src, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            db.busy_timeout(std::time::Duration::from_millis(5000))?;
            Ok::<_, rusqlite::Error>(db)
        })
        .collect::<Result<Vec<_>, _>>()?;
    for db in &locks {
        db.execute_batch("BEGIN IMMEDIATE")?;
    }
    for ((name, _), src) in DB.into_iter().zip(sources) {
        let target = stage.0.join(src.file_name().ok_or("路径无效")?);
        let db = Connection::open_with_flags(src, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(std::time::Duration::from_millis(5000))?;
        db.execute("VACUUM INTO ?1", [target.to_str().ok_or("路径无效")?])?;
        if name == DB[0].0 {
            // Discard transient jobs and uncommitted dream drafts from the snapshot, never from the live DB.
            let snapshot = Connection::open(&target)?;
            snapshot.execute_batch("PRAGMA secure_delete=ON; DELETE FROM detached_jobs; DELETE FROM background_inbox WHERE consumed=1;")?;
            let has_staging: bool = snapshot.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='dream_staging')",
                [],
                |r| r.get(0),
            )?;
            if has_staging {
                snapshot.execute_batch("DELETE FROM dream_staging;")?;
            }
        }
        files.push((name.into(), target));
    }
    drop(locks);
    for dir in MEDIA {
        media_files(root, &root.join(dir), &mut files)?;
    }
    media_files(root, &root.join("luna_core/group_history"), &mut files)?;
    for name in [
        "luna_core/group_list.json",
        "luna_core/composer_drafts.json",
    ] {
        let path = root.join(name);
        if path.is_file() {
            files.push((name.into(), path));
        }
    }
    files.retain(|(name, _)| !name.ends_with(".tmp"));
    if files.iter().any(|(name, _)| !allowed(name)) {
        return Err("备份文件路径无效".into());
    }
    let mut salt = [0u8; 16];
    SystemRandom::new()
        .fill(&mut salt)
        .map_err(|_| "无法创建备份")?;
    let mut stream = Stream::new(password, &salt)?;
    let mut out = File::create(cache.join("backup.luna"))?;
    out.write_all(HEADER)?;
    out.write_all(&salt)?;
    stream.seal(&mut out, serde_json::to_vec(&(root, files.len()))?)?;
    for (name, path) in files {
        let mut file = File::open(path)?;
        let mut len = file.metadata()?.len();
        stream.seal(&mut out, serde_json::to_vec(&(name, len))?)?;
        while len > 0 {
            let mut data = vec![0; len.min(CHUNK as u64) as usize];
            file.read_exact(&mut data)?;
            len -= data.len() as u64;
            stream.seal(&mut out, data)?;
        }
    }
    stream.seal(&mut out, vec![])?;
    out.sync_all()?;
    Ok(())
}
fn allowed(name: &str) -> bool {
    name == CONFIG
        || matches!(
            name,
            "luna_core/group_list.json" | "luna_core/composer_drafts.json"
        )
        || name
            .strip_prefix("luna_core/group_history/group_")
            .and_then(|name| name.strip_suffix(".json"))
            .is_some_and(|id| {
                !id.is_empty()
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
        || DB.iter().any(|(path, _)| *path == name)
        || media_path(name)
}
fn media_path(name: &str) -> bool {
    !name.contains(['\\', ':', '\0'])
        && name.split('/').all(|p| !matches!(p, "" | "." | ".."))
        && name
            .split_once('/')
            .is_some_and(|(dir, _)| MEDIA.contains(&dir))
}
// VACUUM preserves schema objects. Reject foreign triggers, views and virtual
// tables before the first write, including otherwise valid, re-sealed archives.
fn executable_schema(db: &Connection) -> DbResult<Vec<String>> {
    let mut stmt=db.prepare("SELECT sql FROM sqlite_schema WHERE type IN ('trigger','view') OR sql LIKE 'CREATE VIRTUAL TABLE %' ORDER BY type,name")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows
        .map(|row| row.map(|sql| sql.split_whitespace().collect::<String>()))
        .collect::<Result<_, _>>()?)
}
fn executable_schema_named(db: &Connection) -> DbResult<Vec<(String, String)>> {
    let mut stmt = db.prepare(
        "SELECT name, sql FROM sqlite_schema WHERE type IN ('trigger','view') OR sql LIKE 'CREATE VIRTUAL TABLE %' ORDER BY type,name",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?
                .split_whitespace()
                .collect::<String>(),
        ))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}
const V27_EXEC_NAMES: &[&str] = &[
    "chat_raw_fts",
    "chat_raw_fts_ai",
    "chat_raw_fts_ad",
    "chat_raw_fts_au",
    "memories_is_current_ai",
    "memories_is_current_au",
    "memories_is_current_ad",
    "note_context_is_current_ai",
    "note_context_is_current_au",
    "note_context_is_current_ad",
];
fn check(path: &Path, version: i64, expected: &[String]) -> DbResult<Connection> {
    check_with_v27_objects(path, version, expected, &[])
}
fn check_with_v27_objects(
    path: &Path,
    version: i64,
    expected: &[String],
    v27_only: &[String],
) -> DbResult<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let actual = db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?;
    // Only additive tables/indexes since v22 (plus v27 chat_raw_fts objects).
    // Still check every trigger, view and virtual table strictly before migrating.
    let upgrade = matches!((actual, version), (22..=26, SCHEMA_VERSION));
    if actual != version && !upgrade {
        return Err("备份数据库版本不兼容".into());
    }
    let pre_expected: Vec<String> = if upgrade && actual < 27 && !v27_only.is_empty() {
        expected
            .iter()
            .filter(|sql| !v27_only.contains(sql))
            .cloned()
            .collect()
    } else {
        expected.to_vec()
    };
    if executable_schema(&db)? != pre_expected {
        return Err("备份数据库结构异常".into());
    }
    db.execute_batch("PRAGMA foreign_keys=ON")?;
    if db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? != "ok"
        || db.prepare("PRAGMA foreign_key_check")?.exists([])?
    {
        return Err("备份完整性校验失败".into());
    }
    if upgrade {
        // Never migrate a live DB or an unchecked snapshot. Re-open and check
        // the staged copy after running the normal transactional migration.
        drop(db);
        let directory = path.parent().ok_or("备份路径无效")?;
        drop(Store::at(directory)?);
        let upgraded = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        if upgraded.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? != version
            || executable_schema(&upgraded)? != expected
        {
            return Err("备份迁移校验失败".into());
        }
        upgraded.execute_batch("PRAGMA foreign_keys=ON")?;
        return Ok(upgraded);
    }
    Ok(db)
}
// Check references against the staged archive, never the running install.
// Missing media should not block recovery of the remaining conversation.
struct RestoreMedia {
    stage: PathBuf,
    from: String,
    to: String,
    missing: AtomicBool,
}
impl RestoreMedia {
    fn check(&self, relative: &str) -> DbResult<()> {
        if !media_path(relative) {
            return Err("媒体路径无效".into());
        }
        if !self.stage.join(relative).is_file() {
            self.missing.store(true, Ordering::Relaxed);
        }
        Ok(())
    }
    fn path(&self, path: &str) -> DbResult<String> {
        if path.is_empty() {
            return Ok(String::new());
        }
        let leaf = path
            .strip_prefix(&self.from)
            .ok_or("备份媒体路径不属于 Luna")?;
        self.check(&format!("luna_{leaf}"))?;
        Ok(format!("{}{leaf}", self.to))
    }
    fn photos(&self, photos: &serde_json::Value, dir: &str, key: &str) -> DbResult<()> {
        for item in photos.as_array().into_iter().flatten() {
            let leaf = item[key].as_str().ok_or("备份图片索引无效")?;
            if leaf.contains('/') {
                return Err("备份图片路径无效".into());
            }
            self.check(&format!("{dir}/{leaf}"))?;
        }
        Ok(())
    }
    fn relocate(&self, raw: &str) -> DbResult<String> {
        use serde_json::Value;
        fn visit(value: &mut Value, media: &RestoreMedia) -> DbResult<()> {
            match value {
                Value::Object(map) => {
                    for (name, v) in map {
                        if name == "voicePath" {
                            // Unlike photos, clip references are relative to the app root.
                            if let Value::String(path) = v {
                                media.check(path)?;
                            }
                        } else if matches!(
                            name.as_str(),
                            "path"
                                | "filePath"
                                | "thumbPath"
                                | "file_path"
                                | "thumb_path"
                                | "generated_image_path"
                                | "avatar_path"
                                | "chat_bg_image_path"
                                | "settings_bg_image_path"
                        ) {
                            if let Value::String(path) = v {
                                *path = media.path(path)?;
                            }
                        } else {
                            visit(v, media)?;
                        }
                    }
                }
                Value::Array(items) => {
                    for item in items {
                        visit(item, media)?;
                    }
                }
                _ => {}
            }
            Ok(())
        }
        let mut value = serde_json::from_str(raw)?;
        visit(&mut value, self)?;
        Ok(serde_json::to_string(&value)?)
    }
}
fn restore(root: &Path, cache: &Path, password: &str) -> DbResult<String> {
    let prepared = cache.join("prepared");
    if prepared.exists() {
        fs::remove_dir_all(&prepared)?;
    }
    let stage = scratch(cache.join("verified"))?;
    let mut input = File::open(cache.join("backup.luna"))?;
    let mut header = [0; 8];
    input.read_exact(&mut header)?;
    if &header != HEADER {
        return Err("不是支持的 Luna 备份".into());
    }
    let mut salt = [0; 16];
    input.read_exact(&mut salt)?;
    let mut stream = Stream::new(password, &salt)?;
    let (source, count): (String, usize) = serde_json::from_slice(&stream.open(&mut input)?)?;
    if source.is_empty() || !(3..=500_000).contains(&count) {
        return Err("备份目录无效".into());
    }
    let media = Arc::new(RestoreMedia {
        stage: stage.0.clone(),
        from: format!("{source}/luna_"),
        to: format!("{}/luna_", root.to_str().ok_or("路径无效")?),
        missing: AtomicBool::new(false),
    });
    let mut manifests = Vec::new();
    for _ in 0..count {
        let (name, mut len): (String, u64) = serde_json::from_slice(&stream.open(&mut input)?)?;
        if !allowed(&name) || (name == CONFIG && len > 32 * 1024 * 1024) {
            return Err("备份文件无效".into());
        }
        if name.starts_with("luna_group_media/") && name.ends_with("/photos.json") {
            manifests.push(name.clone());
        }
        let path = stage.0.join(name);
        fs::create_dir_all(path.parent().ok_or("路径无效")?)?;
        let mut out = File::create_new(path)?;
        while len > 0 {
            let data = stream.open(&mut input)?;
            if data.len() != len.min(CHUNK as u64) as usize {
                return Err("备份不完整".into());
            }
            out.write_all(&data)?;
            len -= data.len() as u64;
        }
        out.sync_all()?;
    }
    if !stream.open(&mut input)?.is_empty() || input.read(&mut [0])? != 0 {
        return Err("备份结尾无效".into());
    }
    let config = stage.0.join(CONFIG);
    for name in manifests {
        let photos = serde_json::from_reader(File::open(stage.0.join(&name))?)?;
        media.photos(&photos, name.trim_end_matches("/photos.json"), "file")?;
    }
    const DRAFTS: &str = "luna_chat_media/@composer";
    let drafts = stage.0.join("luna_core/composer_drafts.json");
    if drafts.try_exists()? {
        let entries: serde_json::Map<String, serde_json::Value> =
            serde_json::from_reader(File::open(drafts)?)?;
        for entry in entries.values() {
            media.photos(&entry["photos"], DRAFTS, "file")?;
        }
    }
    let raw = media.relocate(&fs::read_to_string(&config)?)?;
    let mut history = Vec::new();
    media_files(
        &stage.0,
        &stage.0.join("luna_core/group_history"),
        &mut history,
    )?;
    for (_, path) in history {
        let data = media.relocate(&fs::read_to_string(&path)?)?;
        fs::write(path, data)?;
    }
    let (state, roles) = backup_state(Some(raw.as_bytes()))?;
    fs::write(config, state)?;
    let reference = scratch(cache.join("schema"))?;
    let schema_named = Store::at(&reference.0)?.read_with(executable_schema_named)?;
    let schema: Vec<String> = schema_named.iter().map(|(_, sql)| sql.clone()).collect();
    let v27_only: Vec<String> = schema_named
        .iter()
        .filter(|(name, _)| V27_EXEC_NAMES.contains(&name.as_str()))
        .map(|(_, sql)| sql.clone())
        .collect();
    let memory = check_with_v27_objects(&stage.0.join(DB[0].0), DB[0].1, &schema, &v27_only)?;
    let chat = check(&stage.0.join(DB[1].0), DB[1].1, &[])?;
    let mut drafts = chat.prepare("SELECT photos FROM private_chat_composer_drafts")?;
    for raw in drafts.query_map([], |row| row.get::<_, String>(0))? {
        media.photos(&serde_json::from_str(&raw?)?, DRAFTS, "path")?;
    }
    drop(drafts);
    let posts: i64 = memory.query_row("SELECT count(*) FROM moments", [], |r| r.get(0))?;
    let messages: i64 = chat.query_row("SELECT count(*) FROM private_chat_messages", [], |r| {
        r.get(0)
    })?;
    let groups: i64 = memory.query_row(
        "SELECT count(*) FROM chat_groups WHERE deleted=0",
        [],
        |r| r.get(0),
    )?;
    memory.execute_batch("DELETE FROM detached_jobs; DELETE FROM group_active_turns; DELETE FROM proactive_group_waves;
        UPDATE proactive_role_state SET enabled=0; UPDATE proactive_group_state SET enabled=0;
        UPDATE memories SET checkin_lease_ms=NULL,checkin_delivery=NULL;")?;
    memory.create_scalar_function(
        "relocate_path",
        1,
        rusqlite::functions::FunctionFlags::SQLITE_DIRECTONLY,
        {
            let media = Arc::clone(&media);
            move |ctx| {
                media
                    .path(&ctx.get::<String>(0)?)
                    .map_err(|_| rusqlite::Error::InvalidQuery)
            }
        },
    )?;
    for db in [&memory, &chat] {
        let media = Arc::clone(&media);
        db.create_scalar_function(
            "relocate_media",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_DIRECTONLY,
            move |ctx| {
                media
                    .relocate(&ctx.get::<String>(0)?)
                    .map_err(|_| rusqlite::Error::InvalidQuery)
            },
        )?;
    }
    chat.execute_batch("UPDATE private_chat_state SET legacy_to_archive=NULL;
        UPDATE private_chat_messages SET payload=relocate_media(payload) WHERE json_array_length(payload,'$.photos')>0 OR json_type(payload,'$.sticker')='object';")?;
    memory.execute_batch("UPDATE group_messages SET sticker_media_json=relocate_media(sticker_media_json) WHERE sticker_media_json IS NOT NULL;
        UPDATE background_inbox SET payload_json=relocate_media(payload_json);
        UPDATE stickers SET file_path=relocate_path(file_path),thumb_path=relocate_path(thumb_path);")?;
    drop(memory);
    drop(chat);
    // Nothing is installed until Android receives a separate confirmation.
    fs::rename(&stage.0, prepared)?;
    let warning = if media.missing.load(Ordering::Relaxed) {
        "\n部分媒体文件缺失，无法随备份恢复。"
    } else {
        ""
    };
    Ok(format!(
        "{roles} 个角色 · {groups} 个群聊 · {messages} 条私聊消息 · {posts} 条动态{warning}"
    ))
}
fn transfer(password: String, import: bool) -> DbResult<String> {
    let _guard = TRANSFER.try_lock().map_err(|_| "正在处理备份")?;
    let password = Zeroizing::new(password);
    let config = storage_dir_clone().ok_or("尚未初始化")?;
    let root = config.parent().ok_or("路径无效")?;
    let cache = root
        .parent()
        .ok_or("路径无效")?
        .join("no_backup/luna-transfer");
    if import {
        return restore(root, &cache, &password);
    }
    let store = Store::current()?;
    for card in super::provider_config::all_character_cards_snapshot() {
        store.ensure_role(&card.id)?;
    }
    if !root.join(DB[1].0).try_exists()? {
        super::private_chat::open_private_chat_database(root.to_string_lossy().into_owned())?;
    }
    let (state, _) = backup_state(None)?;
    export(root, &cache, &password, &state)?;
    Ok(String::new())
}
pub fn prepare_local_backup(password: String, importing: bool) -> Result<String, String> {
    transfer(password, importing).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sealed_snapshot_includes_wal_and_media_and_rejects_tampering() -> DbResult<()> {
        let temp = scratch(std::env::temp_dir().join(format!(
            "luna-backup-{}-{}",
            std::process::id(),
            crate::memory::now_ms()
        )))?;
        let root = temp.0.join("files");
        let cache = temp.0.join("cache");
        fs::create_dir_all(root.join("luna_config"))?;
        let _store = Store::at(&root.join("luna_config"))?;
        let _chat = super::super::private_chat::open_private_chat_database(
            root.to_string_lossy().into_owned(),
        )?;
        let db = Connection::open(root.join(DB[0].0))?;
        let chat = Connection::open(root.join(DB[1].0))?;
        chat.execute(
            "INSERT INTO private_chat_conversations VALUES('chat','luna','test',0,0,0,0)",
            [],
        )?;
        let original = format!("{}/luna_chat_media/test", root.display());
        let voice = "luna_chat_media/chat/voice_m.wav";
        let payload = serde_json::json!({"photos":[{"path":original}],"text":original,"voicePath":voice});
        chat.execute("INSERT INTO private_chat_messages(conversation_id,id,position,payload) VALUES('chat','m',1,?1)",[payload.to_string()])?;
        db.execute(
            "INSERT INTO proactive_role_state(card_id,enabled) VALUES('luna',1)",
            [],
        )?;
        db.execute(
            "INSERT INTO moments(author,body,created_ms) VALUES('','test post',1)",
            [],
        )?;
        fs::create_dir_all(root.join("luna_chat_media"))?;
        fs::write(root.join("luna_chat_media/test"), vec![9; CHUNK + 2])?;
        fs::create_dir_all(root.join("luna_core/group_history"))?;
        fs::write(root.join("luna_core/group_history/group_123.json"), "{}")?;
        let (state, _) = backup_state(Some(
            br#"{"character_cards":[{}],"text_key_slot":"NOT_FOR_EXPORT"}"#,
        ))?;
        assert!(!String::from_utf8_lossy(&state).contains("NOT_FOR_EXPORT"));
        let destination = temp.0.join("new_device/files");
        chat.execute(r#"INSERT INTO private_chat_composer_drafts VALUES('chat',1,'text',NULL,'[{"path":"lost.jpg"}]')"#,[])?;
        export(&root, &cache, "test password", &state)?;
        assert!(restore(&destination, &cache, "test password")?.contains("媒体文件缺失"));
        chat.execute("DELETE FROM private_chat_composer_drafts", [])?;
        export(&root, &cache, "test password", &state)?;
        assert!(restore(&destination, &cache, "test password")?.contains("媒体文件缺失"));
        fs::create_dir_all(root.join("luna_chat_media/chat"))?;
        fs::write(root.join(voice), b"clip")?;
        drop_v27_for_test(&db)?;
        db.execute_batch("DROP TABLE plays; PRAGMA user_version=25;")?;
        export(&root, &cache, "test password", &state)?;
        restore(&destination, &cache, "test password")?;
        {
            let upgraded = Connection::open(cache.join("prepared").join(DB[0].0))?;
            assert!(!upgraded.prepare("SELECT 1 FROM plays")?.exists([])?);
        }
        db.execute_batch("DROP TABLE moment_draft_photo; DROP TABLE moment_drafts; DROP TABLE moment_comment_links;
            DROP INDEX moments_recent; PRAGMA user_version=23;
            INSERT INTO moments(author,body,created_ms) VALUES('','旧动态',1);
            INSERT INTO moment_comments(post,author,body,created_ms) VALUES(1,'','回复 旧昵称：早安',2);")?;
        export(&root, &cache, "test password", &state)?;
        restore(&destination, &cache, "test password")?;
        {
            let upgraded = Connection::open(cache.join("prepared").join(DB[0].0))?;
            assert_eq!(upgraded.query_row("SELECT body FROM moment_comments", [], |r|r.get::<_,String>(0))?,"回复 旧昵称：早安");
            assert!(!upgraded.prepare("SELECT 1 FROM moment_drafts")?.exists([])?);
        }
        db.execute_batch("DROP INDEX context_phase; DROP INDEX moments_author; DROP INDEX memories_dm_recent; PRAGMA user_version=22;")?;
        export(&root, &cache, "test password", &state)?;
        assert!(restore(&root, &cache, "wrong password").is_err());
        assert!(!restore(&destination, &cache, "test password")?.contains("媒体文件缺失"));
        let prepared = cache.join("prepared");
        let migrated = Connection::open(prepared.join(DB[0].0))?;
        assert_eq!(
            migrated.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
            SCHEMA_VERSION
        );
        assert_eq!(
            db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
            22
        );
        assert!(migrated
            .prepare("SELECT 1 FROM sqlite_master WHERE name='memories_dm_recent'")?
            .exists([])?);
        drop(migrated);
        let restored: String = Connection::open(prepared.join(DB[1].0))?.query_row(
            "SELECT payload FROM private_chat_messages",
            [],
            |r| r.get(0),
        )?;
        let restored: serde_json::Value = serde_json::from_str(&restored)?;
        assert_eq!(restored["text"], original);
        assert_eq!(restored["voicePath"], voice);
        assert_eq!(fs::read(prepared.join(voice))?, b"clip");
        assert_eq!(
            restored["photos"][0]["path"],
            format!("{}/luna_chat_media/test", destination.display())
        );
        assert_eq!(
            Connection::open(prepared.join(DB[0].0))?.query_row(
                "SELECT enabled FROM proactive_role_state",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            0
        );
        assert_eq!(
            db.query_row("SELECT enabled FROM proactive_role_state", [], |r| r
                .get::<_, i64>(0))?,
            1
        );
        assert!(prepared
            .join("luna_core/group_history/group_123.json")
            .exists());
        assert_eq!(
            fs::read(prepared.join("luna_chat_media/test"))?,
            vec![9; CHUNK + 2]
        );
        assert_eq!(
            Connection::open(prepared.join(DB[0].0))?.query_row(
                "SELECT body FROM moments",
                [],
                |r| r.get::<_, String>(0)
            )?,
            "test post"
        );
        let file = cache.join("backup.luna");
        let mut data = fs::read(&file)?;
        data.pop();
        fs::write(&file, data)?;
        assert!(restore(&root, &cache, "test password").is_err());
        assert!(
            !allowed("luna_avatars/../secret")
                && !allowed("luna_core/group_history/group_../a.json")
        );
        let media = RestoreMedia {
            stage: prepared,
            from: "/old/luna_".into(),
            to: "/new/luna_".into(),
            missing: AtomicBool::new(false),
        };
        assert!(media.path("/old/luna_config/luna_state_v1.json").is_err());
        assert!(media.path("/old/luna_avatars/../secret").is_err());
        let expected = executable_schema(&db)?;
        db.execute_batch(
            "CREATE TRIGGER unrecognized AFTER DELETE ON moments BEGIN SELECT 1; END;",
        )?;
        assert!(check(&root.join(DB[0].0), DB[0].1, &expected).is_err());
        let raw = r#"{"path":"/old/luna_avatars/a","text":"/old/luna_avatars/a"}"#;
        assert_eq!(media.relocate(raw)?, raw.replacen("old", "new", 1));
        Ok(())
    }

    #[test]
    fn v26_backup_upgrades_to_v27_and_export_strips_dream_staging() -> DbResult<()> {
        let temp = scratch(std::env::temp_dir().join(format!(
            "luna-backup-v27-{}-{}",
            std::process::id(),
            crate::memory::now_ms()
        )))?;
        let root = temp.0.join("files");
        let cache = temp.0.join("cache");
        fs::create_dir_all(root.join("luna_config"))?;
        let _store = Store::at(&root.join("luna_config"))?;
        let _chat = super::super::private_chat::open_private_chat_database(
            root.to_string_lossy().into_owned(),
        )?;
        let db = Connection::open(root.join(DB[0].0))?;
        let (state, _) = backup_state(Some(br#"{"character_cards":[{}]}"#))?;

        // Export strips dream_staging rows from snapshot while leaving live DB untouched.
        db.execute(
            "INSERT INTO dream_staging(run_id,card_id,base_revision,base_epoch,payload_json,created_at_ms)
             VALUES('r1','luna',1,1,'{\"secret\":true}',100)",
            [],
        )?;
        export(&root, &cache, "test password", &state)?;
        let destination = temp.0.join("restored/files");
        restore(&destination, &cache, "test password")?;
        let restored_staging: i64 = Connection::open(cache.join("prepared").join(DB[0].0))?
            .query_row("SELECT count(*) FROM dream_staging", [], |r| r.get(0))?;
        assert_eq!(restored_staging, 0);
        let live_staging: i64 =
            db.query_row("SELECT count(*) FROM dream_staging", [], |r| r.get(0))?;
        assert_eq!(live_staging, 1);

        // Downgrade DB to exact v26 executable schema and verify backup restore migrates to v27.
        drop_v27_for_test(&db)?;
        db.execute_batch("PRAGMA user_version=26;")?;
        export(&root, &cache, "test password", &state)?;
        restore(&destination, &cache, "test password")?;
        let migrated = Connection::open(cache.join("prepared").join(DB[0].0))?;
        assert_eq!(
            migrated.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
            SCHEMA_VERSION
        );
        let ref_dir = scratch(temp.0.join("ref"))?;
        let ref_schema = Store::at(&ref_dir.0)?.read_with(executable_schema)?;
        assert_eq!(executable_schema(&migrated)?, ref_schema);
        Ok(())
    }

    fn drop_v27_for_test(db: &Connection) -> DbResult<()> {
        db.execute_batch(
            "DROP TRIGGER chat_raw_fts_ai;
             DROP TRIGGER chat_raw_fts_ad;
             DROP TRIGGER chat_raw_fts_au;
             DROP TABLE chat_raw_fts;
             DROP TRIGGER memories_is_current_ai;
             DROP TRIGGER memories_is_current_au;
             DROP TRIGGER memories_is_current_ad;
             DROP TRIGGER note_context_is_current_ai;
             DROP TRIGGER note_context_is_current_au;
             DROP TRIGGER note_context_is_current_ad;
             DROP INDEX memories_card_current_idx;
             DROP TABLE dream_topic_sources;
             DROP TABLE dream_topics;
             DROP TABLE dream_runs;
             DROP TABLE dream_staging;
             ALTER TABLE chat_messages DROP COLUMN reply_to_message_id;
             ALTER TABLE chat_messages DROP COLUMN call_id;
             ALTER TABLE chat_messages DROP COLUMN raw_terms;
             ALTER TABLE memories DROP COLUMN is_current;
             ALTER TABLE memories DROP COLUMN access_count;
             ALTER TABLE role_memory DROP COLUMN last_dream_at_ms;
             ALTER TABLE role_memory DROP COLUMN projection_epoch;
             ALTER TABLE role_memory DROP COLUMN revoice_pending;",
        )?;
        Ok(())
    }
}
