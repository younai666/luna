use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::api::provider_config::storage_dir_clone;
use crate::api::stickers::{StickerDto, StickerMediaDto};
use crate::atomic_file;
use crate::memory::DbResult;

use super::{extension, is_hash, path_string};

const MAX_ORIGINAL_BYTES: u64 = 48 * 1024 * 1024;
const MAX_THUMB_BYTES: u64 = 2 * 1024 * 1024;

fn files_dir() -> Option<PathBuf> {
    storage_dir_clone().and_then(|core| core.parent().map(Path::to_path_buf))
}

pub(super) fn valid_chat_media(sticker: &StickerMediaDto) -> bool {
    let Some(root) =
        files_dir().and_then(|root| root.join("luna_chat_media").canonicalize().ok())
    else {
        return false;
    };
    if !is_hash(&sticker.sha256) || sticker.width <= 0 || sticker.height <= 0 {
        return false;
    }
    let Some(ext) = extension(&sticker.mime_type) else {
        return false;
    };
    let prefix = format!("sticker_{}", sticker.sha256);
    let valid_path = |raw: &str, name: &str| {
        Path::new(raw).canonicalize().is_ok_and(|path| {
            path.starts_with(&root)
                && path
                    .file_name()
                    .is_some_and(|file| file == std::ffi::OsStr::new(name))
        })
    };
    valid_path(&sticker.file_path, &format!("{prefix}.{ext}"))
        && valid_path(&sticker.thumb_path, &format!("{prefix}.thumb.png"))
}

fn read_bounded(source: &str, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(source)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Sticker exceeds the size limit",
        ));
    }
    Ok(bytes)
}

pub(super) fn first_frame(path: &str) -> io::Result<Vec<u8>> {
    let bytes = read_bounded(path, MAX_THUMB_BYTES)?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Sticker first frame is not PNG",
        ));
    }
    Ok(bytes)
}

pub(crate) fn archive(
    sticker: StickerMediaDto,
    conversation: &str,
) -> DbResult<StickerMediaDto> {
    let root = files_dir().ok_or("未初始化表情存储")?;
    let name = crate::background_inbox::sanitize_path_segment(conversation);
    archive_in(sticker, &root.join("luna_chat_media").join(name))
}

fn group_dir(core: &Path, group: &str) -> PathBuf {
    core.with_file_name("luna_group_media").join(group)
}

pub(crate) fn archive_group(
    sticker: StickerMediaDto,
    core: &Path,
    group: &str,
    check_source: bool,
) -> DbResult<StickerMediaDto> {
    if !is_hash(&sticker.sha256) || sticker.width <= 0 || sticker.height <= 0 {
        return Err("群聊表情无效".into());
    }
    if check_source {
        let allowed: Vec<_> = ["luna_stickers", "luna_chat_media", "luna_group_media"]
            .into_iter()
            .filter_map(|name| core.with_file_name(name).canonicalize().ok())
            .collect();
        for source in [&sticker.file_path, &sticker.thumb_path] {
            let source = Path::new(source).canonicalize()?;
            if !allowed.iter().any(|root| source.starts_with(root)) {
                return Err("群聊表情文件无效".into());
            }
        }
    }
    archive_in(sticker, &group_dir(core, group))
}

pub(crate) fn clear_group_media(core: &Path, group: &str) -> DbResult<()> {
    let root = core.with_file_name("luna_group_media");
    let target = match root.join(group).canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    if target.parent() != Some(root.canonicalize()?.as_path())
        || target.file_name() != Some(std::ffi::OsStr::new(group))
    {
        return Err("群聊媒体目录无效".into());
    }
    match fs::remove_dir_all(target) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn archive_in(mut sticker: StickerMediaDto, dir: &Path) -> DbResult<StickerMediaDto> {
    let ext = extension(&sticker.mime_type).ok_or("表情格式无效")?;
    let stem = format!("sticker_{}", sticker.sha256);
    let image = dir.join(format!("{stem}.{ext}"));
    let frame = dir.join(format!("{stem}.thumb.png"));
    if !image.is_file() {
        atomic_file::replace(
            &image,
            &read_bounded(&sticker.file_path, MAX_ORIGINAL_BYTES)?,
        )?;
    }
    if !frame.is_file() {
        atomic_file::replace(&frame, &first_frame(&sticker.thumb_path)?)?;
    }
    sticker.file_path = path_string(&image);
    sticker.thumb_path = path_string(&frame);
    Ok(sticker)
}

pub(super) fn copy_into_ai(sticker: &StickerMediaDto, core: &Path) -> DbResult<StickerDto> {
    let dir = core.with_file_name("luna_stickers").join("ai");
    let ext = extension(&sticker.mime_type).ok_or("表情格式无效")?;
    let id = crate::background_inbox::unique_id("sticker");
    let image = dir.join(format!("{id}.{ext}"));
    let frame = dir.join(format!("{id}.thumb.png"));
    atomic_file::replace(
        &image,
        &read_bounded(&sticker.file_path, MAX_ORIGINAL_BYTES)?,
    )?;
    if let Err(error) =
        first_frame(&sticker.thumb_path).and_then(|bytes| atomic_file::replace(&frame, &bytes))
    {
        let _ = fs::remove_file(&image);
        return Err(error.into());
    }
    Ok(StickerDto {
        sticker_id: id,
        file_path: path_string(&image),
        thumb_path: path_string(&frame),
        mime_type: sticker.mime_type.clone(),
        is_animated: sticker.is_animated,
        width: sticker.width,
        height: sticker.height,
        sha256: sticker.sha256.clone(),
        sort_order: 0,
        created_at_ms: 0,
        description: None,
    })
}
