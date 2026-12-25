use serde::Deserialize;
use zeroize::Zeroizing;

use super::http::truncate_chars;
use super::storage::{
    commit_state, lock_state, lock_unpoisoned, update_state, CardModels, PersistedState,
    STATE_WRITES,
};
use super::vault::key_pool;
use super::{
    default_character_card_id, default_persona_name, CharacterCardDto, PersonaConfigDto,
    PersonaDraftRequestDto, PersonaDraftResultDto, PersonaLibraryDto, QuickPersonaDraftRequestDto,
    QuickPersonaDraftResultDto, SceneDraftRequestDto, SceneDraftResultDto,
    DEFAULT_IMMERSIVE_PROMPT,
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
    let mut in_fence = false;
    loop {
        if let Some(fence_pos) = rest.find("```") {
            let prefix = &rest[..fence_pos];
            if in_fence {
                out.push_str(prefix);
                out.push_str("```");
                rest = &rest[fence_pos + 3..];
                in_fence = false;
                continue;
            }
            let lower = prefix.to_ascii_lowercase();
            let has_tag = ["<think>", "<thinking>", "<tool_call>", "<｜｜dsml｜｜", "<｜dsml｜", "</｜｜dsml｜｜", "</｜dsml｜"]
                .iter()
                .any(|m| lower.contains(m));
            if !has_tag {
                out.push_str(prefix);
                out.push_str("```");
                rest = &rest[fence_pos + 3..];
                in_fence = true;
                continue;
            }
        } else if in_fence {
            out.push_str(rest);
            break;
        }
        let lower = rest.to_ascii_lowercase();
        let simple = lower
            .find("<think>")
            .map(|i| (i, "<think>", "</think>"))
            .into_iter()
            .chain(lower.find("<thinking>").map(|i| (i, "<thinking>", "</thinking>")))
            .chain(lower.find("<tool_call>").map(|i| (i, "<tool_call>", "</tool_call>")))
            .min_by_key(|(i, _, _)| *i);
        let dsml = ["<｜｜dsml｜｜", "<｜dsml｜", "</｜｜dsml｜｜", "</｜dsml｜"]
            .into_iter()
            .filter_map(|marker| lower.find(marker).map(|i| (i, marker)))
            .min_by_key(|(i, _)| *i);

        enum MatchKind<'a> {
            Simple(usize, &'a str, &'a str),
            Dsml(usize, &'a str),
        }
        let next = match (simple, dsml) {
            (Some((si, so, sc)), Some((di, dm))) => {
                if si <= di {
                    Some(MatchKind::Simple(si, so, sc))
                } else {
                    Some(MatchKind::Dsml(di, dm))
                }
            }
            (Some((si, so, sc)), None) => Some(MatchKind::Simple(si, so, sc)),
            (None, Some((di, dm))) => Some(MatchKind::Dsml(di, dm)),
            (None, None) => None,
        };

        let Some(kind) = next else {
            out.push_str(rest);
            break;
        };
        match kind {
            MatchKind::Simple(start_idx, open_tag, close_tag) => {
                out.push_str(&rest[..start_idx]);
                let after_start = &lower[start_idx..];
                if let Some(close_rel) = after_start.find(close_tag) {
                    let resume = start_idx + close_rel + close_tag.len();
                    rest = &rest[resume..];
                } else {
                    // Preserve trailing prose if an opening tag was unclosed (e.g. examples/debug).
                    out.push_str(&rest[start_idx..start_idx + open_tag.len()]);
                    rest = &rest[start_idx + open_tag.len()..];
                }
            }
            MatchKind::Dsml(start_idx, marker) => {
                out.push_str(&rest[..start_idx]);
                let after_marker = &lower[start_idx + marker.len()..];
                let Some(open_end_rel) = after_marker.find('>') else {
                    out.push_str(&rest[start_idx..start_idx + marker.len()]);
                    rest = &rest[start_idx + marker.len()..];
                    continue;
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
                    out.push_str(&rest[start_idx..search_from]);
                    rest = &rest[search_from..];
                }
            }
        }
    }
    out.trim().to_string()
}

pub(super) fn sanitize_character_card(card: CharacterCardDto) -> CharacterCardDto {
    let clean_name = truncate_chars(card.name.trim(), 96);
    CharacterCardDto {
        id: truncate_chars(card.id.trim(), 64),
        name: if clean_name.is_empty() {
            default_persona_name()
        } else {
            clean_name
        },
        remark_name: truncate_chars(card.remark_name.trim(), 48),
        description: truncate_chars(card.description.trim(), 1024),
        character_setting: truncate_chars(card.character_setting.trim(), 64 * 1024),
        opening_statement: truncate_chars(card.opening_statement.trim(), 8 * 1024),
        chat_style: truncate_chars(card.chat_style.trim(), 16 * 1024),
        advanced_prompt: truncate_chars(card.advanced_prompt.trim(), 32 * 1024),
        marks: truncate_chars(card.marks.trim(), 8 * 1024),
        avatar_path: truncate_chars(card.avatar_path.trim(), 512),
        is_default: card.is_default,
        scene: truncate_chars(card.scene.trim(), 32 * 1024),
        relationship_baseline: truncate_chars(card.relationship_baseline.trim(), 8 * 1024),
    }
}

pub(super) const SCENE_WRITER_SYSTEM_PROMPT: &str = "顺着角色卡里的身份、性格与说话口吻，用 120～300 字自然勾勒这个角色平时的生活场景与节奏。\
挑 2～3 个具体的生活切面（常待的地方、手边常做的事、平日和闲时的松紧变化），留出随日子流动的余地，不要列时刻表，也不要定格在单一瞬间。\
人设已有城市或地名时沿用；若提到身边来往的人或互动对象，统一用“对方”。写成散文般的轻巧素描，留有呼吸感，不堆砌标签与形容词。\
仅输出可直接保存的场景正文，不附开场白或额外说明。";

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
        sections.push(format!("补充要求：{}", request.user_hint.trim()));
    }
    let relationship = request.relationship_baseline.trim();
    if !relationship.is_empty() {
        sections.push(format!(
            "私聊关系起点（仅供核对设定，避免冲突）\n{relationship}"
        ));
    }
    sections.join("\n\n")
}

pub(super) const PERSONA_WRITER_SYSTEM_PROMPT: &str = "写一份可直接保存的核心人设素描，精炼在 150～350 字（底稿本身较长且需要保留细节时顺势理顺即可）。\
沿用填写的角色名称，用 2～3 个具体的生活切面、真实偏爱或小固执把人物立起来，留出自然生长的空间。\
不要堆砌性格形容词，不要分条凑清单，也不要写“遇到某情况就必须怎样”的机械反应剧本或“不要反问/不要排比”等写作禁令。\
关系起点与生活场景已单独存放，仅供核对设定、避免冲突；核心人设不复述或扩写居住环境、地点细节、作息安排或详细关系条规。\
底稿为空时，全程用第二人称“你”直接描述角色（例如“你是闻溪……”），提到互动对象时用“对方”，不要写成第三人称“她/他”或第一人称“我”。\
有底稿时，以底稿为主干，保留原有核心设定、称呼与边界，并沿用底稿人称进行理顺与充实。\
仅输出可直接保存的核心人设内容，不附寒暄或额外说明。";

pub(super) fn persona_writer_user_prompt(request: &PersonaDraftRequestDto) -> String {
    let draft = request.current_persona.trim();
    let previous = request
        .previous_persona
        .as_deref()
        .map(str::trim)
        .filter(|preview| !preview.is_empty());
    let task = match (draft, previous) {
        ("", None) => "从零构思一份精炼且留白充足的核心人设素描。全文用第二人称“你”描述角色，提到互动对象时用“对方”。".to_owned(),
        ("", Some(previous)) => format!(
            "从零构思一份精炼且留白充足的核心人设素描，全文用第二人称“你”描述角色、提到互动对象时用“对方”，换一个切入点，避开上一版的构思和行文。\n\n上一版人设\n{previous}"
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
            ("补充要求", &request.user_hint),
        ],
    );
    let relationship = request.relationship_baseline.trim();
    if !relationship.is_empty() {
        sections.push(format!(
            "私聊关系起点（仅供核对设定，避免冲突）\n{relationship}"
        ));
    }
    let scene = request.scene.trim();
    if !scene.is_empty() {
        sections.push(format!("角色卡场景（仅供核对设定，避免冲突）\n{scene}"));
    }
    sections.join("\n\n")
}

pub(super) const QUICK_CARD_WRITER_SYSTEM_PROMPT: &str = "根据角色名称与一句灵感，为日常聊天起草一份轻盈、有活人感、留白充足的角色卡。\
仅输出一个合法 JSON 对象，键名固定为 description、character_setting、relationship_baseline、scene、chat_style（全部为字符串），不附代码块或额外说明。\
各字段要求：\
1. description（15～40 字）：一句自然的人物素描，不喊口号。\
2. character_setting（150～320 字）：用第二人称“你”写角色，通过 2～3 个具体的生活切面、真实偏爱或小固执立住人物，不堆形容词、不分条凑清单、不写条件反应剧本，也不写入写作禁令；提到互动对象时用“对方”。\
3. relationship_baseline（25～90 字）：轻巧写出私聊刚开头时的关系距离与相处分寸，明示只是起点、会随真实相处慢慢变化，不写僵硬服从条规。\
4. scene（80～200 字）：写出 2～3 个弹性的日常角落与节奏变化，不列时刻表，不重复核心人设。\
5. chat_style（60～180 字）：1～2 句简短口吻与节奏描述，另附 2～3 句角色平时随口会说的自然短句作为语感样例（贴近日常闲聊，不做作不喊口号）。\
保持自然松弛、贴合灵感气质，不套固定模板或常见陈词。";

pub(super) fn quick_card_writer_user_prompt(request: &QuickPersonaDraftRequestDto) -> String {
    let mut sections = Vec::new();
    let name = request.name.trim();
    if !name.is_empty() {
        sections.push(format!("角色名称：{name}"));
    }
    let hint = request.idea_hint.trim();
    if !hint.is_empty() {
        sections.push(format!("灵感方向：{hint}"));
    } else {
        sections.push("灵感方向：请自由构思一个有生活感、辨识度高且不落俗套的原创角色。".to_owned());
    }
    if let Some(previous) = request
        .previous_summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        sections.push(format!(
            "请换一个明显不同的人物气质与生活切面重新起草。上一版梗概（仅用于避开重复）：\n{previous}"
        ));
    }
    sections.join("\n\n")
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct QuickPersonaJson {
    description: String,
    character_setting: String,
    relationship_baseline: String,
    scene: String,
    chat_style: String,
}

pub(super) fn parse_quick_persona_json(raw: &str) -> Option<QuickPersonaDraftResultDto> {
    let cleaned = strip_thinking_blocks(raw);
    let trimmed = cleaned.trim();
    let stripped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```JSON"))
        .or_else(|| trimmed.strip_prefix("```"))
        .map(str::trim)
        .and_then(|s| s.strip_suffix("```"))
        .map(str::trim)
        .unwrap_or(trimmed);
    let (start, end) = stripped.find('{').zip(stripped.rfind('}'))?;
    let json_slice = stripped.get(start..=end)?;
    let parsed: QuickPersonaJson = serde_json::from_str(json_slice).ok()?;
    let description = truncate_chars(parsed.description.trim(), 1024);
    let character_setting = truncate_chars(parsed.character_setting.trim(), 64 * 1024);
    let relationship_baseline = truncate_chars(parsed.relationship_baseline.trim(), 8 * 1024);
    let scene = truncate_chars(parsed.scene.trim(), 32 * 1024);
    let chat_style = truncate_chars(parsed.chat_style.trim(), 16 * 1024);
    if character_setting.is_empty() && description.is_empty() {
        return None;
    }
    Some(QuickPersonaDraftResultDto {
        ok: true,
        description,
        character_setting,
        relationship_baseline,
        scene,
        chat_style,
        error_message: String::new(),
        used_model: String::new(),
    })
}

pub(super) async fn generate_quick_character_draft(
    request: QuickPersonaDraftRequestDto,
    api_key_override: Option<String>,
    request_id: Option<u32>,
) -> QuickPersonaDraftResultDto {
    let user_prompt = quick_card_writer_user_prompt(&request);
    let card_id = request.card_id;
    let failed = |error_message: String, used_model: String| QuickPersonaDraftResultDto {
        ok: false,
        description: String::new(),
        character_setting: String::new(),
        relationship_baseline: String::new(),
        scene: String::new(),
        chat_style: String::new(),
        error_message,
        used_model,
    };
    crate::request_tasks::run(request_id, async move {
        let effective_card = card_id
            .as_deref()
            .map(str::trim)
            .filter(|id| lock_state().models_for(Some(id)).is_some());
        match crate::api::chat_completion::complete_plain_prompt(
            effective_card,
            api_key_override.map(Zeroizing::new),
            QUICK_CARD_WRITER_SYSTEM_PROMPT,
            &user_prompt,
            1_800,
            0.7,
        )
        .await
        {
            Ok((text, used_model)) => match parse_quick_persona_json(&text) {
                Some(mut result) => {
                    result.used_model = used_model;
                    result
                }
                None => failed("模型未返回有效的角色草案 JSON".into(), used_model),
            },
            Err((error, used_model)) => failed(error, used_model),
        }
    })
    .await
    .unwrap_or_else(|| failed("请求已取消".into(), String::new()))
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RolePromptOptions {
    pub include_user_identity: bool,
    pub include_private_relationship: bool,
}

fn character_card_sections_with(
    card: &CharacterCardDto,
    include_private_relationship: bool,
) -> Vec<String> {
    let mut sections = vec![String::from("<character_card>")];
    for (tag, value, include) in [
        ("name", &card.name, true),
        ("profile", &card.description, true),
        ("persona", &card.character_setting, true),
        (
            "relationship_start",
            &card.relationship_baseline,
            include_private_relationship,
        ),
        ("scene", &card.scene, true),
        ("chat_style", &card.chat_style, true),
    ] {
        if include && !value.trim().is_empty() {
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

pub(crate) fn compose_role_system_prompt_with(
    card: &CharacterCardDto,
    options: RolePromptOptions,
    protocol_block: &str,
) -> String {
    let mut system =
        character_card_sections_with(card, options.include_private_relationship).join("\n");
    if options.include_user_identity {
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

pub(crate) fn compose_role_system_prompt(
    card: &CharacterCardDto,
    include_user_identity: bool,
    protocol_block: &str,
) -> String {
    compose_role_system_prompt_with(
        card,
        RolePromptOptions {
            include_user_identity,
            include_private_relationship: false,
        },
        protocol_block,
    )
}
