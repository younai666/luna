use zeroize::Zeroizing;

use super::http::truncate_chars;
use super::storage::{commit_state, state_mutex, update_state, PersistedState, STATE_WRITES};
use super::vault::key_pool;
use super::{
    default_character_card_id, default_persona_name, CharacterCardDto, PersonaConfigDto,
    PersonaDraftRequestDto, PersonaDraftResultDto, PersonaLibraryDto, SceneDraftRequestDto,
    SceneDraftResultDto, DEFAULT_IMMERSIVE_PROMPT,
};

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn all_character_cards_snapshot() -> Vec<CharacterCardDto> {
    let mut guard = state_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ensure_character_cards_locked(&mut guard);
    guard.character_cards.clone()
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn display_name_for_card(card: &CharacterCardDto) -> String {
    let remark = card.remark_name.trim();
    if !remark.is_empty() {
        remark.to_owned()
    } else {
        card.name.trim().to_owned()
    }
}

#[cfg(test)]
pub(super) fn active_character_card_snapshot() -> CharacterCardDto {
    let mut guard = state_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ensure_character_cards_locked(&mut guard);
    active_card_ref(&guard).clone()
}

pub(super) fn load_persona_config() -> PersonaConfigDto {
    let guard = state_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let active = active_card_ref(&guard);
    PersonaConfigDto {
        name: active.name.clone(),
        system_prompt: compile_character_system_prompt(active, false),
    }
}

pub(super) fn load_persona_library() -> PersonaLibraryDto {
    let mut guard = state_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ensure_character_cards_locked(&mut guard);
    PersonaLibraryDto {
        active_card_id: guard.active_character_id.clone(),
        cards: guard.character_cards.clone(),
    }
}

pub(super) fn save_character_card(
    card: CharacterCardDto,
    set_active: bool,
) -> Result<PersonaLibraryDto, String> {
    let mut clean = sanitize_character_card(card);
    let (library, previous) = update_state(|guard| {
        ensure_character_cards_locked(guard);

        if clean.id.is_empty() {
            let mut bytes = [0u8; 16];
            ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes)
                .map_err(|_| "无法生成角色卡 ID".to_string())?;
            clean.id = format!("card_{:032x}", u128::from_be_bytes(bytes));
        }
        if guard.pending_memory_deletions.contains(&clean.id) {
            return Err("此角色卡正在清理".into());
        }

        let previous = if let Some(existing) = guard.character_cards.iter_mut().find(|c| c.id == clean.id) {
            let previous = crate::api::group_chat::character_persona_hash(existing);
            clean.is_default = existing.is_default;
            *existing = clean.clone();
            Some(previous)
        } else {
            clean.is_default = false;
            let mut template = guard
                .models_for(None)
                .unwrap_or(&guard.default_models)
                .clone();
            // Freeze the legacy vault selection as part of the new card's template.
            if template.text_key_slot.is_none() {
                let pool = key_pool(false).lock().unwrap_or_else(|e| e.into_inner());
                template.text_key_slot = Some(pool.legacy_slot.clone().unwrap_or_default());
            }
            if template.image_key_slot.is_none() {
                let pool = key_pool(true).lock().unwrap_or_else(|e| e.into_inner());
                template.image_key_slot = Some(pool.legacy_slot.clone().unwrap_or_default());
            }
            guard.models_by_card.insert(clean.id.clone(), template);
            guard.character_cards.push(clean.clone());
            None
        };

        if set_active {
            guard.active_character_id = clean.id.clone();
        }
        sync_legacy_persona_locked(guard);

        Ok((PersonaLibraryDto {
            active_card_id: guard.active_character_id.clone(),
            cards: guard.character_cards.clone(),
        }, previous))
    })?;
    crate::api::group_chat::refresh_character_persona(&clean.id, previous.as_deref())?;
    Ok(library)
}

pub(super) fn select_active_character_card(card_id: String) -> Result<PersonaLibraryDto, String> {
    let trimmed = card_id.trim();
    update_state(|guard| {
        ensure_character_cards_locked(guard);
        if !guard.character_cards.iter().any(|c| c.id == trimmed) {
            return Err("未找到对应的角色卡".to_string());
        }
        guard.active_character_id = trimmed.to_string();
        sync_legacy_persona_locked(guard);
        Ok(PersonaLibraryDto {
            active_card_id: guard.active_character_id.clone(),
            cards: guard.character_cards.clone(),
        })
    })
}

pub(super) fn delete_character_card(card_id: String) -> Result<PersonaLibraryDto, String> {
    let trimmed = card_id.trim();
    let library = update_state(|guard| {
        ensure_character_cards_locked(guard);
        if guard.character_cards.len() <= 1 {
            return Err("至少需要保留一张角色卡".to_string());
        }
        let card = guard
            .character_cards
            .iter()
            .find(|c| c.id == trimmed)
            .ok_or("未找到对应的角色卡")?;
        if card.is_default {
            return Err("默认角色卡不支持删除".to_string());
        }
        guard.character_cards.retain(|c| c.id != trimmed);
        guard.models_by_card.remove(trimmed);
        guard.pending_memory_deletions.push(trimmed.to_owned());
        if guard.active_character_id == trimmed {
            guard.active_character_id = guard
                .character_cards
                .iter()
                .find(|c| c.is_default)
                .map(|c| c.id.clone())
                .unwrap_or_else(default_character_card_id);
        }
        sync_legacy_persona_locked(guard);
        Ok(PersonaLibraryDto {
            active_card_id: guard.active_character_id.clone(),
            cards: guard.character_cards.clone(),
        })
    })?;
    finish_memory_deletion(trimmed)?;
    Ok(library)
}

pub(super) fn finish_pending_character_deletions() -> Result<(), String> {
    let pending = state_mutex()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .pending_memory_deletions
        .clone();
    for card_id in pending {
        finish_memory_deletion(&card_id)?;
    }
    Ok(())
}

fn finish_memory_deletion(card_id: &str) -> Result<(), String> {
    let _writer = STATE_WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let mut draft = state_mutex()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if !draft
        .pending_memory_deletions
        .iter()
        .any(|id| id == card_id)
    {
        return Ok(());
    }
    crate::api::character_memory::delete_character_memory_storage(card_id)?;
    draft.pending_memory_deletions.retain(|id| id != card_id);
    commit_state(draft)
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn character_reply_context(card_id: Option<&str>) -> Option<(CharacterCardDto, String)> {
    let card = {
        let mut state = state_mutex()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        ensure_character_cards_locked(&mut state);
        match card_id {
            Some(id) => state.character_cards.iter().find(|card| card.id == id)?,
            None => active_card_ref(&state),
        }
        .clone()
    };
    let prompt = compile_character_system_prompt(&card, true);
    Some((card, prompt))
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn strip_thinking_blocks(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    loop {
        let lower = rest.to_ascii_lowercase();
        let start_opt = lower
            .find("<think>")
            .map(|i| (i, "</think>"))
            .into_iter()
            .chain(lower.find("<thinking>").map(|i| (i, "</thinking>")))
            .min_by_key(|(i, _)| *i);

        let Some((start_idx, close_tag)) = start_opt else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start_idx]);
        let after_start = &lower[start_idx..];
        if let Some(close_rel) = after_start.find(close_tag) {
            let resume = start_idx + close_rel + close_tag.len();
            rest = &rest[resume..];
        } else {
            // Unclosed thinking block at end — drop trailing internal monologue.
            break;
        }
    }
    out.trim().to_string()
}

fn sanitize_character_card(card: CharacterCardDto) -> CharacterCardDto {
    let clean_name = truncate_chars(card.name.trim(), 48);
    CharacterCardDto {
        id: truncate_chars(card.id.trim(), 64),
        name: if clean_name.is_empty() {
            default_persona_name()
        } else {
            clean_name
        },
        remark_name: truncate_chars(card.remark_name.trim(), 28),
        description: truncate_chars(card.description.trim(), 240),
        character_setting: truncate_chars(card.character_setting.trim(), 16 * 1024),
        opening_statement: truncate_chars(card.opening_statement.trim(), 2 * 1024),
        chat_style: truncate_chars(card.chat_style.trim(), 4 * 1024),
        advanced_prompt: truncate_chars(card.advanced_prompt.trim(), 8 * 1024),
        marks: truncate_chars(card.marks.trim(), 4 * 1024),
        avatar_path: truncate_chars(card.avatar_path.trim(), 512),
        is_default: card.is_default,
        scene: truncate_chars(card.scene.trim(), 8 * 1024),
    }
}

pub(super) const SCENE_WRITER_SYSTEM_PROMPT: &str = "顺着角色卡里的身份、性格、世界观和说话口吻，写一段让人看得见这个角色平时怎么过日子的文字。\
挑贴合此人的生活细节，自然带出住处周围的气息、常待的角落、日常习惯和作息的大致节奏，以及平时和对方怎样来往。人设已有城市或地名时沿用。\
把这些写进连贯的叙述里，给不同日子的变化留出余地；不要列作息表，也不要写成凝固在此时此刻的单一瞬间。\
仅输出可保存的场景正文，建议 120～360 字，省略标题、说明和 Markdown 标记。";

pub(super) fn scene_writer_user_prompt(request: &SceneDraftRequestDto) -> String {
    let mut sections = Vec::new();
    for (label, value) in [
        ("角色名称", &request.name),
        ("角色简介", &request.description),
        ("核心人设", &request.character_setting),
        ("对话风格", &request.chat_style),
    ] {
        if !value.trim().is_empty() {
            sections.push(format!("{label}：{}", value.trim()));
        }
    }
    let draft = request.current_scene.trim();
    if !draft.is_empty() {
        sections.push(format!(
            "结合人设，在这份底稿上自然扩写润色，保留已有设定和具体细节：\n{draft}"
        ));
    } else if let Some(previous) = request
        .previous_scene
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        sections.push(format!("只依据角色卡换个切入点重新构思。下面是上一版，仅用来避开相同的生活细节与行文，不作底稿：\n{previous}"));
    } else {
        sections.push("从零构思一段角色的日常生活。".to_owned());
    }
    if !request.user_hint.trim().is_empty() {
        sections.push(format!("用户补充要求：{}", request.user_hint.trim()));
    }
    sections.join("\n\n")
}

pub(super) const PERSONA_WRITER_SYSTEM_PROMPT: &str = "根据角色资料写一份可以直接保存的核心人设。用连贯的角色设定正文，把身份背景、性格底色、与用户的关系、说话习惯和自然的小动作融在一起。用具体细节表现性格，不堆砌形容词。\
沿用填写的角色名称。有底稿时沿用其人称，保留原有设定、关系与边界，自然扩写润色。底稿中角色用“我”自述时，全文继续用“我”自述；底稿用第三人称描述角色时，全文仍用第三人称。只有底稿为空时才自行选择自然的角色设定口吻。\
仅输出核心人设正文，省略标题、说明、列表和 Markdown 标记。";

pub(super) fn persona_writer_user_prompt(request: &PersonaDraftRequestDto) -> String {
    let mut sections = Vec::new();
    for (label, value) in [
        ("角色名称", &request.name),
        ("角色简介", &request.description),
        ("场景", &request.scene),
        ("对话风格", &request.chat_style),
    ] {
        if !value.trim().is_empty() {
            sections.push(format!("{label}：{}", value.trim()));
        }
    }
    let draft = request.current_persona.trim();
    if draft.is_empty() {
        sections.push("从零构思一份完整的核心人设。".to_owned());
    } else {
        sections.push(format!("沿用底稿的叙述视角与自称，保留并自然扩写润色这份核心人设底稿：\n{draft}"));
    }
    if let Some(previous) = request.previous_persona.as_deref() {
        sections.push(format!(
            "换一个切入点重新构思。有底稿时仍以底稿的人称与设定为准。下面是上一版，仅用于避开相同的结构和行文，不作底稿：\n{previous}"
        ));
    }
    if !request.user_hint.trim().is_empty() {
        sections.push(format!("用户补充要求：{}", request.user_hint.trim()));
    }
    sections.join("\n\n")
}

pub(super) async fn generate_character_scene_draft(
    request: SceneDraftRequestDto,
    api_key_override: Option<String>,
    request_id: Option<u32>,
) -> SceneDraftResultDto {
    let user_prompt = scene_writer_user_prompt(&request);
    let draft = write_character_draft(
        DraftKind::Scene,
        request.card_id,
        api_key_override,
        request_id,
        user_prompt,
    )
    .await;
    SceneDraftResultDto {
        ok: draft.ok,
        scene_text: draft.text,
        error_message: draft.error_message,
        used_model: draft.used_model,
    }
}

pub(super) async fn generate_character_persona_draft(
    request: PersonaDraftRequestDto,
    api_key_override: Option<String>,
    request_id: Option<u32>,
) -> PersonaDraftResultDto {
    let user_prompt = persona_writer_user_prompt(&request);
    let draft = write_character_draft(
        DraftKind::Persona,
        request.card_id,
        api_key_override,
        request_id,
        user_prompt,
    )
    .await;
    PersonaDraftResultDto {
        ok: draft.ok,
        persona_text: draft.text,
        error_message: draft.error_message,
        used_model: draft.used_model,
    }
}

enum DraftKind {
    Scene,
    Persona,
}

struct WrittenDraft {
    ok: bool,
    text: String,
    error_message: String,
    used_model: String,
}

impl WrittenDraft {
    fn failed(error_message: String, used_model: String) -> Self {
        Self {
            ok: false,
            text: String::new(),
            error_message,
            used_model,
        }
    }
}

async fn write_character_draft(
    kind: DraftKind,
    card_id: Option<String>,
    api_key_override: Option<String>,
    request_id: Option<u32>,
    user_prompt: String,
) -> WrittenDraft {
    let (system, max_tokens, max_chars, empty_error) = match kind {
        DraftKind::Scene => (
            SCENE_WRITER_SYSTEM_PROMPT,
            700,
            8 * 1024,
            "模型未返回有效的场景内容",
        ),
        DraftKind::Persona => (
            PERSONA_WRITER_SYSTEM_PROMPT,
            1600,
            16 * 1024,
            "模型未返回有效的人设内容",
        ),
    };
    crate::request_tasks::run(request_id, async move {
        // If creating a new unsaved card, fall back to active/default card's model config.
        let effective_card = card_id.as_deref().map(str::trim).filter(|id| {
            let state = state_mutex().lock().unwrap_or_else(|e| e.into_inner());
            state.models_for(Some(id)).is_some()
        });
        match crate::api::chat_completion::complete_plain_prompt(
            effective_card,
            api_key_override.map(Zeroizing::new),
            system,
            &user_prompt,
            max_tokens,
            0.7,
        )
        .await
        {
            Ok((text, used_model)) => {
                let cleaned = strip_thinking_blocks(&text);
                if cleaned.is_empty() {
                    WrittenDraft::failed(empty_error.into(), used_model)
                } else {
                    WrittenDraft {
                        ok: true,
                        text: truncate_chars(&cleaned, max_chars),
                        error_message: String::new(),
                        used_model,
                    }
                }
            }
            Err((error, used_model)) => WrittenDraft::failed(error, used_model),
        }
    })
    .await
    .unwrap_or_else(|| WrittenDraft::failed("请求已取消".into(), String::new()))
}

pub(super) fn ensure_character_cards_locked(state: &mut PersistedState) {
    if state.character_cards.is_empty() {
        let mut default_card = CharacterCardDto::default();
        if !state.persona.name.trim().is_empty() {
            default_card.name = state.persona.name.trim().to_string();
        }
        if !state.persona.system_prompt.trim().is_empty() {
            default_card.character_setting = state.persona.system_prompt.trim().to_string();
        }
        state.active_character_id = default_card.id.clone();
        state.character_cards.push(default_card);
    }
    if !state
        .character_cards
        .iter()
        .any(|c| c.id == state.active_character_id)
    {
        state.active_character_id = state.character_cards[0].id.clone();
    }
}

pub(super) fn active_card_ref(state: &PersistedState) -> &CharacterCardDto {
    state
        .character_cards
        .iter()
        .find(|c| c.id == state.active_character_id)
        .unwrap_or(&state.character_cards[0])
}

pub(super) fn sync_legacy_persona_locked(state: &mut PersistedState) {
    let active = active_card_ref(state).clone();
    state.persona = PersonaConfigDto {
        name: active.name.clone(),
        system_prompt: compile_character_system_prompt(&active, false),
    };
}

pub(super) fn compile_character_system_prompt(
    card: &CharacterCardDto,
    chat_format: bool,
) -> String {
    let mut sections = character_card_sections(card);
    sections.push(String::from(
        "\n<chat_guidelines>\n你就是角色卡里的人。用自己的称呼、用词和口吻接话，关系、态度和边界以角色卡为准。\n引用里的 source:\"assistant\" 是你自己说的话或发的图，source:\"user\" 是对方说的话或发的图。接话前分清谁说了哪句。",
    ));
    if chat_format {
        sections.push(DEFAULT_IMMERSIVE_PROMPT.to_owned());
    }
    sections.push(String::from("</chat_guidelines>"));
    sections.join("\n")
}

pub(crate) fn character_card_sections(card: &CharacterCardDto) -> Vec<String> {
    let mut sections = vec![String::from("<character_card>")];
    for (tag, value) in [
        ("name", &card.name),
        ("profile", &card.description),
        ("persona", &card.character_setting),
        ("scene", &card.scene),
        ("chat_style", &card.chat_style),
        ("custom_rules", &card.advanced_prompt),
    ] {
        if !value.trim().is_empty() {
            sections.push(format!("<{tag}>{value}</{tag}>"));
        }
    }
    sections.push("</character_card>".into());
    sections
}
