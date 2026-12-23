use zeroize::Zeroizing;

use super::http::truncate_chars;
use super::storage::{
    commit_state, lock_state, lock_unpoisoned, update_state, CardModels, PersistedState,
    STATE_WRITES,
};
use super::vault::key_pool;
use super::{
    default_character_card_id, default_persona_name, CharacterCardDto, PersonaConfigDto,
    PersonaDraftRequestDto, PersonaDraftResultDto, PersonaLibraryDto, SceneDraftRequestDto,
    SceneDraftResultDto, DEFAULT_IMMERSIVE_PROMPT,
};

fn library_dto(state: &PersistedState) -> PersonaLibraryDto {
    PersonaLibraryDto {
        active_card_id: state.active_character_id.clone(),
        cards: state.character_cards.clone(),
    }
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn all_character_cards_snapshot() -> Vec<CharacterCardDto> {
    let mut guard = lock_state();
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
    let mut guard = lock_state();
    ensure_character_cards_locked(&mut guard);
    active_card_ref(&guard).clone()
}

#[cfg(test)]
pub(super) fn load_persona_config() -> PersonaConfigDto {
    let guard = lock_state();
    let active = active_card_ref(&guard);
    PersonaConfigDto {
        name: active.name.clone(),
        system_prompt: compile_character_system_prompt(active, false),
    }
}

pub(super) fn load_persona_library() -> PersonaLibraryDto {
    let mut guard = lock_state();
    ensure_character_cards_locked(&mut guard);
    library_dto(&guard)
}

pub(super) fn save_character_card(
    card: CharacterCardDto,
    set_active: bool,
) -> Result<PersonaLibraryDto, String> {
    let mut clean = sanitize_character_card(card);
    let (library, previous) = update_state(|guard| {
        ensure_character_cards_locked(guard);

        if clean.id.is_empty() {
            clean.id = new_card_id()?;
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
            let template = new_card_models(guard);
            guard.models_by_card.insert(clean.id.clone(), template);
            guard.character_cards.push(clean.clone());
            None
        };

        if set_active {
            guard.active_character_id = clean.id.clone();
        }
        sync_legacy_persona_locked(guard);

        Ok((library_dto(guard), previous))
    })?;
    crate::api::group_chat::refresh_character_persona(&clean.id, previous.as_deref())?;
    Ok(library)
}

pub(super) fn new_card_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes)
        .map_err(|_| "无法生成角色卡 ID".to_string())?;
    Ok(format!("card_{:032x}", u128::from_be_bytes(bytes)))
}

pub(super) fn new_card_models(state: &PersistedState) -> CardModels {
    let mut template = state.models_for(None).unwrap_or(&state.default_models).clone();
    // Freeze the legacy vault selection as part of the new card's template.
    if template.text_key_slot.is_none() {
        let pool = lock_unpoisoned(key_pool(false));
        template.text_key_slot = Some(pool.legacy_slot.clone().unwrap_or_default());
    }
    if template.image_key_slot.is_none() {
        let pool = lock_unpoisoned(key_pool(true));
        template.image_key_slot = Some(pool.legacy_slot.clone().unwrap_or_default());
    }
    template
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
        Ok(library_dto(guard))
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
        guard.chat_backgrounds_by_card.remove(trimmed);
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
        Ok(library_dto(guard))
    })?;
    finish_memory_deletion(trimmed)?;
    Ok(library)
}

pub(super) fn finish_pending_character_deletions() -> Result<(), String> {
    let pending = lock_state().pending_memory_deletions.clone();
    for card_id in pending {
        finish_memory_deletion(&card_id)?;
    }
    Ok(())
}

fn finish_memory_deletion(card_id: &str) -> Result<(), String> {
    let _writer = lock_unpoisoned(&STATE_WRITES);
    let mut draft = lock_state().clone();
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
        let mut state = lock_state();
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
        let simple = lower
            .find("<think>")
            .map(|i| (i, "</think>"))
            .into_iter()
            .chain(lower.find("<thinking>").map(|i| (i, "</thinking>")))
            .chain(lower.find("<tool_call>").map(|i| (i, "</tool_call>")))
            .min_by_key(|(i, _)| *i);
        let dsml = ["<｜｜dsml｜｜", "<｜dsml｜", "</｜｜dsml｜｜", "</｜dsml｜"]
            .into_iter()
            .filter_map(|marker| lower.find(marker).map(|i| (i, marker)))
            .min_by_key(|(i, _)| *i);

        enum MatchKind<'a> {
            Simple(usize, &'a str),
            Dsml(usize, &'a str),
        }
        let next = match (simple, dsml) {
            (Some((si, sc)), Some((di, dm))) => {
                if si <= di {
                    Some(MatchKind::Simple(si, sc))
                } else {
                    Some(MatchKind::Dsml(di, dm))
                }
            }
            (Some((si, sc)), None) => Some(MatchKind::Simple(si, sc)),
            (None, Some((di, dm))) => Some(MatchKind::Dsml(di, dm)),
            (None, None) => None,
        };

        let Some(kind) = next else {
            out.push_str(rest);
            break;
        };
        match kind {
            MatchKind::Simple(start_idx, close_tag) => {
                out.push_str(&rest[..start_idx]);
                let after_start = &lower[start_idx..];
                if let Some(close_rel) = after_start.find(close_tag) {
                    let resume = start_idx + close_rel + close_tag.len();
                    rest = &rest[resume..];
                } else {
                    // Unclosed thinking/tool block at end — drop trailing internal monologue.
                    break;
                }
            }
            MatchKind::Dsml(start_idx, marker) => {
                out.push_str(&rest[..start_idx]);
                let after_marker = &lower[start_idx + marker.len()..];
                let Some(open_end_rel) = after_marker.find('>') else {
                    break;
                };
                if marker.starts_with("</") {
                    rest = &rest[start_idx + marker.len() + open_end_rel + 1..];
                    continue;
                }
                let tag_word = after_marker[..open_end_rel]
                    .split_whitespace()
                    .next()
                    .unwrap_or_default();
                let close_prefix = if marker.starts_with("<｜｜") {
                    "</｜｜dsml｜｜"
                } else {
                    "</｜dsml｜"
                };
                let search_from = start_idx + marker.len() + open_end_rel + 1;
                let mut cursor = search_from;
                let mut closed_at = None;
                while let Some(rel) = lower[cursor..].find(close_prefix) {
                    let pos = cursor + rel;
                    let tail = &lower[pos + close_prefix.len()..];
                    if let Some(gt) = tail.find('>') {
                        let close_word = tail[..gt].split_whitespace().next().unwrap_or_default();
                        if tag_word.is_empty() || close_word == tag_word {
                            closed_at = Some(pos + close_prefix.len() + gt + 1);
                            break;
                        }
                        cursor = pos + close_prefix.len() + gt + 1;
                    } else {
                        break;
                    }
                }
                if let Some(resume) = closed_at {
                    rest = &rest[resume..];
                } else {
                    break;
                }
            }
        }
    }
    out.trim().to_string()
}

pub(super) fn sanitize_character_card(card: CharacterCardDto) -> CharacterCardDto {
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

pub(super) const SCENE_WRITER_SYSTEM_PROMPT: &str = "顺着角色卡里的身份、性格、世界观和说话口吻，写一段清楚呈现角色平时生活状态的场景设定。\
可按简短小标题或要点清晰分块（例如住处与常待角落、日常作息节奏、平时相处场景），方便用户后续直接修改。\
人设已有城市或地名时沿用；给不同日子的变化留出余地，不列死板时刻表，不凝固在单一瞬间。\
仅输出可直接保存的场景内容，约 120～360 字，不附开场白或额外说明。";

fn push_labeled_fields(sections: &mut Vec<String>, fields: &[(&str, &str)]) {
    for &(label, value) in fields {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            sections.push(format!("{label}：{trimmed}"));
        }
    }
}

pub(super) fn scene_writer_user_prompt(request: &SceneDraftRequestDto) -> String {
    let mut sections = Vec::new();
    push_labeled_fields(
        &mut sections,
        &[
            ("角色名称", &request.name),
            ("角色简介", &request.description),
            ("核心人设", &request.character_setting),
            ("对话风格", &request.chat_style),
        ],
    );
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

pub(super) const PERSONA_WRITER_SYSTEM_PROMPT: &str = "写一份可以直接保存的核心人设。沿用填写的角色名称，清晰写出身份背景、性格底色、与用户的关系、说话口吻和行为习惯。\
可用简洁的小标题或要点分块组织，方便用户后续直接查看和增改。\
底稿为空时，全程用第二人称“你”直接描述角色（例如“你是闻溪……”），并用“用户”指代对方，不要写成第三人称“她/他”或第一人称“我”。\
有底稿时，以用户底稿为主干，保留原有核心设定、关系、边界及对用户的称呼，并全程沿用底稿人称（第二人称“你”/第一人称“我”/第三人称）进行理顺与充实。\
场景已单独保存在角色卡里，仅供核对设定、避免冲突；核心人设不复述或扩写居住环境、地点细节或作息安排。\
仅输出可直接保存的核心人设内容，不附寒暄或额外说明。";

pub(super) fn persona_writer_user_prompt(request: &PersonaDraftRequestDto) -> String {
    let draft = request.current_persona.trim();
    let previous = request
        .previous_persona
        .as_deref()
        .map(str::trim)
        .filter(|preview| !preview.is_empty());
    let task = match (draft, previous) {
        ("", None) => "从零构思一份完整的核心人设。全文必须用第二人称“你”描述角色，并用“用户”指代对方。".to_owned(),
        ("", Some(previous)) => format!(
            "从零构思一份完整的核心人设，全文必须用第二人称“你”描述角色、并用“用户”指代对方，换一个切入点，避开上一版的构思和行文。\n\n上一版人设\n{previous}"
        ),
        (draft, None) => format!(
            "以核心人设底稿为主干，逐条保留原有核心设定、关系与边界，全文沿用底稿人称，打磨语言并充实细节。\n\n核心人设底稿\n{draft}"
        ),
        (draft, Some(previous)) => {
            let previous_opening = truncate_chars(previous, 64);
            format!(
                "以核心人设底稿为主干，逐条保留原有核心设定、关系与边界，全文沿用底稿人称，用不同于上一版的开头、行文顺序和句式来润色原稿。\n\n核心人设底稿\n{draft}\n\n上一版开头（仅供对照行文）\n{previous_opening}"
            )
        }
    };
    let mut sections = vec![task];
    push_labeled_fields(
        &mut sections,
        &[
            ("角色名称", &request.name),
            ("角色简介", &request.description),
            ("对话风格", &request.chat_style),
            ("用户补充要求", &request.user_hint),
        ],
    );
    let scene = request.scene.trim();
    if !scene.is_empty() {
        sections.push(format!("角色卡场景（仅供核对设定，避免冲突）\n{scene}"));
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
        let effective_card = card_id
            .as_deref()
            .map(str::trim)
            .filter(|id| lock_state().models_for(Some(id)).is_some());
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
    let protocol = if chat_format {
        format!("你就是角色卡里的角色。{DEFAULT_IMMERSIVE_PROMPT}")
    } else {
        String::new()
    };
    compose_role_system_prompt(card, false, &protocol)
}

pub(crate) fn character_card_sections(card: &CharacterCardDto) -> Vec<String> {
    let mut sections = vec![String::from("<character_card>")];
    for (tag, value) in [
        ("name", &card.name),
        ("profile", &card.description),
        ("persona", &card.character_setting),
        ("scene", &card.scene),
        ("chat_style", &card.chat_style),
    ] {
        if !value.trim().is_empty() {
            sections.push(format!("<{tag}>{value}</{tag}>"));
        }
    }
    sections.push("</character_card>".into());
    sections
}

pub(crate) fn append_custom_rules(system: &mut String, card: &CharacterCardDto) {
    let rules = card.advanced_prompt.trim();
    if !rules.is_empty() {
        system.push_str("\n\n<custom_rules>\n");
        system.push_str(rules);
        system.push_str("\n</custom_rules>");
    }
}

pub(crate) fn compose_role_system_prompt(
    card: &CharacterCardDto,
    include_user_identity: bool,
    protocol_block: &str,
) -> String {
    let mut system = character_card_sections(card).join("\n");
    if include_user_identity {
        super::append_user_identity(&mut system);
    }
    let protocol = protocol_block.trim();
    if !protocol.is_empty() {
        system.push_str("\n\n");
        system.push_str(protocol);
    }
    append_custom_rules(&mut system, card);
    system
}
