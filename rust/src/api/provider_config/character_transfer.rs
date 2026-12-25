use std::{
    fs::{self, File, OpenOptions},
    io::{Cursor, Read, Write},
    path::PathBuf,
};

use base64::{engine::general_purpose, Engine};
use serde::{Deserialize, Serialize};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

use super::{
    character::{new_card_id, new_card_models, sanitize_character_card},
    storage::{storage_dir_clone, update_state, CardModels},
    CharacterCardDto, CharacterCardExportDto, CharacterCardExportSourceDto, CharacterCardImportDto,
    PersonaLibraryDto,
};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const MAX_FILE: usize = 96 * 1024 * 1024;
const MAX_PNG: usize = 16 * 1024 * 1024;
const MAX_METADATA: usize = 512 * 1024;
const MAX_ENCODED_METADATA: usize = MAX_METADATA.div_ceil(3) * 4;
const MAX_PIXELS: u64 = 16 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 512;

#[flutter_rust_bridge::frb(ignore)]
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct LunaFields {
    description: String,
    character_setting: String,
    remark_name: String,
    chat_style: String,
    advanced_prompt: String,
    marks: String,
    scene: String,
    relationship_baseline: String,
    generated_avatar: bool,
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Extensions {
    #[serde(skip_serializing_if = "Option::is_none")]
    luna: Option<LunaFields>,
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct TavernCard {
    name: String,
    description: String,
    personality: String,
    scenario: String,
    first_mes: String,
    mes_example: String,
    system_prompt: String,
    post_history_instructions: String,
    creator_notes: String,
    alternate_greetings: Vec<String>,
    tags: Vec<String>,
    creator: String,
    character_version: String,
    extensions: Extensions,
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Serialize, Deserialize)]
struct TaggedCard {
    spec: String,
    spec_version: String,
    data: TavernCard,
}

impl TavernCard {
    fn from_luna(card: CharacterCardDto) -> Self {
        let generated_avatar = card.avatar_path.is_empty();
        let description = if card.character_setting.is_empty() {
            card.description.clone()
        } else {
            card.character_setting.clone()
        };
        Self {
            name: card.name,
            description,
            personality: String::new(),
            scenario: card.scene.clone(),
            first_mes: card.opening_statement,
            mes_example: String::new(),
            system_prompt: String::new(),
            post_history_instructions: card.advanced_prompt.clone(),
            extensions: Extensions {
                luna: Some(LunaFields {
                    description: card.description,
                    character_setting: card.character_setting,
                    remark_name: card.remark_name,
                    chat_style: card.chat_style,
                    advanced_prompt: card.advanced_prompt,
                    marks: card.marks,
                    scene: card.scene,
                    relationship_baseline: card.relationship_baseline,
                    generated_avatar,
                }),
            },
            ..Self::default()
        }
    }

    fn into_luna(self, avatar_png: Vec<u8>) -> Result<CharacterCardImportDto, String> {
        if self.name.trim().is_empty() {
            return Err("角色卡缺少有效的名称".into());
        }
        let name = self.name.trim().to_owned();
        let native = self.extensions.luna;
        let is_native = native.is_some();
        let (fields, opening_statement) = match native {
            Some(fields) => (fields, self.first_mes),
            None => {
                let expand = |text: &str| text.replace("{{char}}", &name);
                let join = |fields: &[&str]| {
                    fields
                        .iter()
                        .filter(|text| !text.trim().is_empty())
                        .map(|text| expand(text))
                        .collect::<Vec<_>>()
                        .join("\n\n")
                };
                let description = expand(&self.description);
                let summary = description
                    .lines()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or(&description);
                (
                    LunaFields {
                        description: super::http::truncate_chars(summary.trim(), 240),
                        character_setting: join(&[&self.description, &self.personality]),
                        chat_style: expand(&self.mes_example),
                        advanced_prompt: join(&[
                            &self.system_prompt,
                            &self.post_history_instructions,
                        ]),
                        scene: expand(&self.scenario),
                        ..LunaFields::default()
                    },
                    expand(&self.first_mes),
                )
            }
        };
        let card = CharacterCardDto {
            id: String::new(),
            name,
            remark_name: fields.remark_name,
            description: fields.description,
            character_setting: fields.character_setting,
            opening_statement,
            chat_style: fields.chat_style,
            advanced_prompt: fields.advanced_prompt,
            marks: fields.marks,
            avatar_path: String::new(),
            is_default: false,
            scene: fields.scene,
            relationship_baseline: fields.relationship_baseline,
        };
        Ok(CharacterCardImportDto {
            card: if is_native {
                card
            } else {
                sanitize_character_card(card)
            },
            avatar_png,
        })
    }
}

fn read_card_json(bytes: &[u8]) -> Result<TavernCard, String> {
    if bytes.len() > MAX_METADATA {
        return Err("角色卡设定超过 512 KiB".into());
    }
    let value: serde_json::Value =
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
            .map_err(|_| "角色卡 JSON 无效，请使用 UTF-8 编码")?;
    if let Some(spec) = value.get("spec") {
        if !matches!(spec.as_str(), Some("chara_card_v2" | "chara_card_v3")) {
            return Err("不支持此角色卡版本".into());
        }
        let card: TaggedCard = serde_json::from_value(value).map_err(|_| "角色卡设定字段无效")?;
        return Ok(card.data);
    }
    if ![
        "description",
        "personality",
        "scenario",
        "first_mes",
        "mes_example",
    ]
    .iter()
    .any(|field| value.get(field).is_some())
    {
        return Err("JSON 未包含有效的角色设定".into());
    }
    serde_json::from_value(value).map_err(|_| "角色卡设定字段无效".into())
}

type DecodedPng<'a> = (png::Reader<Cursor<&'a [u8]>>, png::OutputInfo, Vec<u8>);

fn decode_pixels(bytes: &[u8], read_metadata: bool) -> Result<DecodedPng<'_>, String> {
    if bytes.len() > MAX_PNG {
        return Err("角色卡 PNG 超过 16 MiB".into());
    }
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: 72 * 1024 * 1024,
        },
    );
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    decoder.set_ignore_text_chunk(!read_metadata);
    decoder.set_ignore_iccp_chunk(true);
    let header = decoder
        .read_header_info()
        .map_err(|_| "角色卡 PNG 已损坏")?;
    if u64::from(header.width) * u64::from(header.height) > MAX_PIXELS {
        return Err("角色卡 PNG 分辨率过大".into());
    }
    let mut reader = decoder.read_info().map_err(|_| "角色卡 PNG 已损坏")?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("角色卡 PNG 分辨率过大")?];
    let image = reader
        .next_frame(&mut pixels)
        .map_err(|_| "角色卡 PNG 图像数据已损坏")?;
    pixels.truncate(image.buffer_size());
    reader.finish().map_err(|_| "角色卡 PNG 已损坏")?;
    Ok((reader, image, pixels))
}

fn read_png(bytes: &[u8]) -> Result<(Vec<u8>, TavernCard), String> {
    let (reader, image, pixels) = decode_pixels(bytes, true)?;
    let info = reader.info();
    let mut metadata = None;
    // Luna exports V2. When both tags occur in an external PNG, use its V3 card.
    for key in ["ccv3", "chara"] {
        let encoded = if let Some(chunk) = info
            .utf8_text
            .iter()
            .find(|chunk| chunk.keyword.eq_ignore_ascii_case(key))
        {
            let mut chunk = chunk.clone();
            chunk
                .decompress_text_with_limit(MAX_ENCODED_METADATA)
                .map_err(|_| "角色卡 PNG 的 iTXt 数据无效或过大")?;
            Some(
                chunk
                    .get_text()
                    .map_err(|_| "角色卡 PNG 的 iTXt 编码无效")?,
            )
        } else {
            info.uncompressed_latin1_text
                .iter()
                .find(|chunk| chunk.keyword.eq_ignore_ascii_case(key))
                .map(|chunk| chunk.text.clone())
        };
        if let Some(encoded) = encoded {
            let encoded = encoded.trim().as_bytes();
            if encoded.len() > MAX_ENCODED_METADATA {
                return Err("角色卡 PNG 的元数据过大".into());
            }
            let json = if encoded.starts_with(b"{") {
                encoded.to_vec()
            } else {
                general_purpose::STANDARD
                    .decode(encoded)
                    .or_else(|_| general_purpose::STANDARD_NO_PAD.decode(encoded))
                    .map_err(|_| "角色卡 PNG 的 Base64 编码无效")?
            };
            metadata = Some(read_card_json(&json)?);
            break;
        }
    }
    let metadata = metadata.ok_or("PNG 未包含 chara 或 ccv3 角色卡数据")?;
    // A fresh PNG contains only decoded pixels, never embedded third-party metadata.
    let avatar = if metadata
        .extensions
        .luna
        .as_ref()
        .is_some_and(|fields| fields.generated_avatar)
    {
        Vec::new()
    } else {
        write_png(&image, &pixels, None)?
    };
    Ok((avatar, metadata))
}

fn write_png(
    image: &png::OutputInfo,
    pixels: &[u8],
    metadata: Option<String>,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, image.width, image.height);
    encoder.set_color(image.color_type);
    encoder.set_depth(image.bit_depth);
    if let Some(metadata) = metadata {
        encoder
            .add_text_chunk("chara".into(), metadata)
            .map_err(|_| "无法编码角色卡设定")?;
    }
    let mut writer = encoder.write_header().map_err(|_| "无法编码角色卡 PNG")?;
    writer
        .write_image_data(pixels)
        .map_err(|_| "无法写入角色卡 PNG")?;
    writer.finish().map_err(|_| "无法完成角色卡 PNG")?;
    Ok(bytes)
}

fn encode_card(source: CharacterCardExportSourceDto) -> Result<Vec<u8>, String> {
    let generated_avatar = source.card.avatar_path.is_empty();
    let metadata = TaggedCard {
        spec: "chara_card_v2".into(),
        spec_version: "2.0".into(),
        data: TavernCard::from_luna(source.card),
    };
    let json = serde_json::to_vec(&metadata).map_err(|_| "无法编码角色卡设定")?;
    if json.len() > MAX_METADATA {
        return Err("角色卡设定超过 512 KiB".into());
    }
    let text = general_purpose::STANDARD.encode(json);
    // Android supplies just the initial's alpha mask for the placeholder.
    // Rust creates the colored carrier and encodes the PNG in both cases.
    let (image, pixels) = if generated_avatar {
        const SIDE: usize = 128;
        if source.artwork.len() != SIDE * SIDE {
            return Err("首字头像尺寸无效".into());
        }
        let image = png::OutputInfo {
            width: SIDE as u32,
            height: SIDE as u32,
            color_type: png::ColorType::Rgb,
            bit_depth: png::BitDepth::Eight,
            line_size: SIDE * 3,
        };
        let mut pixels = Vec::with_capacity(SIDE * SIDE * 3);
        for alpha in source.artwork {
            for (background, foreground) in [(65u16, 253u16), (49, 232), (74, 247)] {
                pixels.push(
                    ((background * (255 - u16::from(alpha)) + foreground * u16::from(alpha)) / 255)
                        as u8,
                );
            }
        }
        (image, pixels)
    } else {
        decode_export_artwork(&source.artwork)?
    };
    let png = write_png(&image, &pixels, Some(text))?;
    if png.len() > MAX_PNG {
        return Err("角色卡 PNG 超过 16 MiB".into());
    }
    Ok(png)
}

fn decode_export_artwork(bytes: &[u8]) -> Result<(png::OutputInfo, Vec<u8>), String> {
    let (_, image, pixels) = decode_pixels(bytes, false)?;
    Ok((image, pixels))
}

fn file_stem(name: &str) -> String {
    name.chars()
        .take(48)
        .map(|ch| {
            if ch.is_control() || "\\/:*?\"<>|".contains(ch) {
                '_'
            } else {
                ch
            }
        })
        .collect::<String>()
        .trim_matches([' ', '.'])
        .to_owned()
}

pub(super) fn export(
    cards: Vec<CharacterCardExportSourceDto>,
    archive: bool,
) -> Result<CharacterCardExportDto, String> {
    if archive {
        if cards.len() > MAX_ZIP_ENTRIES {
            return Err("角色卡数量超过 512 张，请改为单张导出".into());
        }
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let mut png_bytes = 0;
        for (index, source) in cards.into_iter().enumerate() {
            let name = format!("{:03}-{}.png", index + 1, file_stem(&source.card.name));
            let bytes = encode_card(source)?;
            png_bytes += bytes.len();
            if png_bytes > MAX_FILE {
                return Err("角色卡压缩包超过 96 MiB，请改为单张导出".into());
            }
            writer
                .start_file(
                    name,
                    SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
                )
                .and_then(|()| writer.write_all(&bytes).map_err(Into::into))
                .map_err(|_| "无法写入角色卡 ZIP")?;
        }
        let bytes = writer
            .finish()
            .map_err(|_| "无法完成角色卡 ZIP")?
            .into_inner();
        if bytes.len() > MAX_FILE {
            return Err("角色卡压缩包超过 96 MiB，请改为单张导出".into());
        }
        Ok(CharacterCardExportDto {
            name: "Luna-角色卡.zip".into(),
            mime_type: "application/zip".into(),
            bytes,
        })
    } else {
        let [source] = <[_; 1]>::try_from(cards).map_err(|_| "请选择一张角色卡")?;
        let name = format!("Luna-{}.png", file_stem(&source.card.name));
        Ok(CharacterCardExportDto {
            name,
            mime_type: "image/png".into(),
            bytes: encode_card(source)?,
        })
    }
}

fn decode_document(bytes: &[u8]) -> Result<CharacterCardImportDto, String> {
    if bytes.starts_with(PNG) {
        let (avatar, metadata) = read_png(bytes)?;
        metadata.into_luna(avatar)
    } else {
        read_card_json(bytes)?.into_luna(Vec::new())
    }
}

fn read_archive(bytes: &[u8]) -> Result<Vec<CharacterCardImportDto>, String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| "角色卡 ZIP 已损坏")?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err("角色卡 ZIP 的文件数量过多".into());
    }
    let mut cards = Vec::new();
    let mut uncompressed = 0usize;
    let mut avatar_bytes = 0usize;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|_| "无法读取角色卡 ZIP 条目")?;
        let path = entry.enclosed_name().ok_or("角色卡 ZIP 包含非法路径")?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("角色卡 ZIP 文件名无效")?;
        if !entry.is_file() || name.starts_with('.') || path.starts_with("__MACOSX") {
            continue;
        }
        let lower_name = name.to_ascii_lowercase();
        let limit = if lower_name.ends_with(".png") {
            MAX_PNG
        } else if lower_name.ends_with(".json") {
            MAX_METADATA
        } else {
            continue;
        };
        let entry_limit = limit.min(MAX_FILE - uncompressed);
        if entry.size() > entry_limit as u64 {
            return Err(format!("{name}：角色卡 ZIP 解压后过大"));
        }
        let mut document = Vec::new();
        (&mut entry)
            .take(entry_limit as u64 + 1)
            .read_to_end(&mut document)
            .map_err(|_| format!("{name}：角色卡 ZIP 条目已损坏"))?;
        if document.len() > entry_limit {
            return Err(format!("{name}：角色卡 ZIP 解压后过大"));
        }
        uncompressed += document.len();
        let card = decode_document(&document).map_err(|error| format!("{name}：{error}"))?;
        avatar_bytes += card.avatar_png.len();
        if avatar_bytes > MAX_FILE {
            return Err("角色卡 ZIP 中的头像数据过大".into());
        }
        cards.push(card);
    }
    if cards.is_empty() {
        return Err("ZIP 中没有可导入的 PNG 或 JSON 角色卡".into());
    }
    Ok(cards)
}

pub(super) fn preview(path: &str) -> Result<Vec<CharacterCardImportDto>, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| "无法打开所选角色卡文件")?
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "无法读取所选角色卡文件")?;
    if bytes.len() > MAX_FILE {
        return Err("角色卡文件超过 96 MiB".into());
    }
    if bytes.starts_with(b"PK") {
        read_archive(&bytes)
    } else {
        decode_document(&bytes).map(|card| vec![card])
    }
}

pub(super) fn import(cards: Vec<CharacterCardImportDto>) -> Result<PersonaLibraryDto, String> {
    let storage = storage_dir_clone().ok_or("本地角色库尚未就绪")?;
    let avatar_dir = storage.with_file_name("luna_avatars");
    let mut prepared = Vec::with_capacity(cards.len());
    let mut avatar_paths = Vec::<PathBuf>::new();
    let result = (|| {
        for imported in cards {
            let mut card = imported.card;
            card.id = new_card_id()?;
            card.is_default = false;
            card.avatar_path.clear();
            if !imported.avatar_png.is_empty() {
                fs::create_dir_all(&avatar_dir).map_err(|_| "无法创建角色头像目录")?;
                let path = avatar_dir.join(format!("{}.png", card.id));
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .map_err(|_| "无法新建角色头像")?;
                avatar_paths.push(path.clone());
                file.write_all(&imported.avatar_png)
                    .and_then(|()| file.sync_all())
                    .map_err(|_| "无法写入角色头像")?;
                card.avatar_path = path.to_string_lossy().into_owned();
            }
            prepared.push(card);
        }
        update_state(|state| {
            let template = CardModels {
                image_provider: Default::default(),
                image_key_slot: Some(String::new()),
                ..new_card_models(state)
            };
            for card in prepared {
                state
                    .models_by_card
                    .insert(card.id.clone(), template.clone());
                state.character_cards.push(card);
            }
            Ok(PersonaLibraryDto {
                active_card_id: state.active_character_id.clone(),
                cards: state.character_cards.clone(),
            })
        })
    })();
    if result.is_err() {
        for path in avatar_paths {
            if let Err(error) = fs::remove_file(&path) {
                eprintln!("无法清理未导入的角色头像：{error}");
            }
        }
    }
    result
}

#[cfg(test)]
mod tests;
