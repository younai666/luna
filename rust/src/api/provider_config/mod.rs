use serde::{Deserialize, Serialize};

mod appearance;
mod character;
mod character_transfer;
mod http;
mod image;
mod models;
mod storage;
mod vault;

// FRB generates bindings from the definitions in this module. Keep its
// public DTOs and entry points here while the domains own the implementations.
pub(crate) use character::{
    all_character_cards_snapshot, character_reply_context, compose_role_system_prompt_with,
    display_name_for_card, strip_thinking_blocks, RolePromptOptions,
};
#[cfg(test)]
pub(crate) use character::compose_role_system_prompt;
pub(crate) use http::{
    apply_reqwest_auth_headers, block_on_http, elapsed_ms, external_image_http_client,
    image_provider_http_client, is_html_content_type, provider_http_client, read_bounded_bytes,
    redact_secret, send_json_request, upstream_status_message, MAX_ERROR_RESPONSE_BYTES,
    MAX_RESPONSE_BYTES,
};
pub(crate) use image::{image_request_config, is_image_provider_ready_internal};
pub(crate) use models::{catalog_items, memory_context_threshold, sanitize_model_id, text_request_config};
#[cfg(test)]
pub(crate) use storage::STATE_TEST_LOCK;
pub(crate) use storage::{backup_state, ensure_headless_storage, storage_dir_clone};
#[cfg(test)]
pub(crate) use vault::reset_foreground_keys_flag_for_test;

pub(crate) fn user_nickname() -> String {
    storage::lock_state().user_nickname.clone()
}

pub(crate) fn clean_nickname(nickname: &str) -> String {
    nickname.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(64).collect()
}

pub(crate) fn save_user_nickname(nickname: String) -> Result<String, String> {
    let nickname = clean_nickname(&nickname);
    storage::update_state(|state| {
        state.user_nickname = nickname.clone();
        Ok(nickname)
    })
}

pub(crate) fn user_gender() -> String {
    storage::lock_state().user_gender.clone()
}

fn valid_user_gender(gender: &str) -> bool {
    matches!(gender, "" | "男" | "女")
}

pub(crate) fn save_user_gender(gender: String) -> Result<String, String> {
    if !valid_user_gender(&gender) {
        return Err("性别需为男、女或未设置".into());
    }
    storage::update_state(|state| {
        state.user_gender = gender.clone();
        Ok(gender)
    })
}

pub(crate) fn append_user_identity(system: &mut String) {
    let state = storage::lock_state();
    append_user_identity_fields(system, &state.user_nickname, &state.user_gender);
}

pub(super) fn append_user_identity_fields(system: &mut String, nickname: &str, gender: &str) {
    if nickname.is_empty() && gender.is_empty() {
        return;
    }
    system.push_str("\n\n<user_identity>");
    if !nickname.is_empty() {
        let literal = serde_json::to_string(nickname)
            .expect("nickname serializes to JSON")
            .replace('<', "\\u003c")
            .replace('>', "\\u003e");
        system.push_str("用户昵称（资料）：");
        system.push_str(&literal);
    }
    if !gender.is_empty() {
        if !nickname.is_empty() {
            system.push('\n');
        }
        system.push_str("用户性别：");
        system.push_str(gender);
    }
    system.push_str("</user_identity>");
}
pub(crate) use vault::HeadlessVaultGuard;

/// Supported upstream LLM API wire protocols.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[derive(Default)]
pub enum ApiProtocol {
    #[default]
    OpenAiCompatible,
    Anthropic,
    Gemini,
}


/// Global model reasoning / thinking effort level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[derive(Default)]
pub enum ReasoningEffort {
    #[default]
    Off,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}


impl ReasoningEffort {
    #[flutter_rust_bridge::frb(ignore)]
    pub(crate) fn openai_wire_value(self) -> &'static str {
        match self {
            Self::Off => "none",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
        }
    }

    #[flutter_rust_bridge::frb(ignore)]
    pub(crate) fn anthropic_budget_tokens(self) -> Option<u32> {
        match self {
            Self::Off => None,
            Self::Low => Some(1_024),
            Self::Medium => Some(4_096),
            Self::High => Some(10_240),
            Self::XHigh => Some(20_480),
            Self::Max => Some(32_768),
        }
    }

    #[flutter_rust_bridge::frb(ignore)]
    pub(crate) fn gemini_thinking_budget(self) -> i32 {
        match self {
            Self::Off => 0,
            Self::Low => 1_024,
            Self::Medium => 4_096,
            Self::High => 10_240,
            Self::XHigh => 20_480,
            Self::Max => 24_576,
        }
    }
}

impl ApiProtocol {
    #[flutter_rust_bridge::frb(ignore)]
    pub(crate) fn default_base_url(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "https://api.openai.com/v1",
            Self::Anthropic => "https://api.anthropic.com/v1",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta",
        }
    }

    #[flutter_rust_bridge::frb(ignore)]
    pub(crate) fn display_name(self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "OpenAI 兼容",
            Self::Anthropic => "Anthropic",
            Self::Gemini => "Gemini",
        }
    }
}

/// A model entry stored inside Luna's persisted model catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCatalogEntry {
    pub id: String,
    pub display_name: String,
    pub owned_by: String,
    pub is_manual: bool,
}

/// Non-sensitive provider configuration returned to Flutter UI.
/// API keys are strictly excluded from this struct and from disk JSON.
/// Supported upstream image-generation API wire protocols.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[derive(Default)]
pub enum ImageApiProtocol {
    /// Standard OpenAI Images API (`/images/generations` & `/images/edits`).
    #[default]
    OpenAiImages,
    /// Google Gemini native multimodal image generation (`:generateContent`).
    GeminiImage,
    /// OpenAI-compatible Chat Completions image models (`gpt-4o-image`, `nano-banana`, etc.).
    OpenAiChatImage,
}


impl ImageApiProtocol {
    #[flutter_rust_bridge::frb(ignore)]
    pub(crate) fn default_base_url(self) -> &'static str {
        match self {
            Self::OpenAiImages | Self::OpenAiChatImage => "https://api.openai.com/v1",
            Self::GeminiImage => "https://generativelanguage.googleapis.com/v1beta",
        }
    }

    #[flutter_rust_bridge::frb(ignore)]
    pub(crate) fn display_name(self) -> &'static str {
        match self {
            Self::OpenAiImages => "OpenAI",
            Self::GeminiImage => "Gemini",
            Self::OpenAiChatImage => "Chat生图",
        }
    }

    #[flutter_rust_bridge::frb(ignore)]
    pub(crate) fn as_base_api_protocol(self) -> ApiProtocol {
        match self {
            Self::OpenAiImages | Self::OpenAiChatImage => ApiProtocol::OpenAiCompatible,
            Self::GeminiImage => ApiProtocol::Gemini,
        }
    }
}

/// Image generation quality level (`auto`, `low`, `medium`, `high`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[derive(Default)]
pub enum ImageQuality {
    #[default]
    Auto,
    Low,
    Medium,
    High,
}


impl ImageQuality {
    #[flutter_rust_bridge::frb(ignore)]
    pub(crate) fn as_wire_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

/// Persisted non-sensitive image-model provider configuration.
/// API keys are strictly kept in Android Keystore + zeroized Rust memory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageProviderConfigDto {
    pub protocol: ImageApiProtocol,
    pub base_url: String,
    pub primary_model: String,
    pub models: Vec<ModelCatalogEntry>,
    pub quality: ImageQuality,
    pub has_api_key: bool,
    pub api_key_preview: String,
    pub inherits_text_api_key: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderConfigDto {
    pub protocol: ApiProtocol,
    pub base_url: String,
    pub primary_model: String,
    pub models: Vec<ModelCatalogEntry>,
    pub has_api_key: bool,
    pub api_key_preview: String,
    pub context_length: u32,
    pub context_threshold: u32,
    pub reasoning_effort: ReasoningEffort,
}

/// Local non-sensitive user preferences for Luna's Settings screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettingsDto {
    pub haptics_enabled: bool,
    pub soft_glass_rim: bool,
    pub auto_save_draft: bool,
}

impl Default for AppSettingsDto {
    fn default() -> Self {
        Self {
            haptics_enabled: true,
            soft_glass_rim: false,
            auto_save_draft: true,
        }
    }
}

/// Persisted AI persona summary (kept synced with the active character card).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonaConfigDto {
    #[serde(default = "default_persona_name")]
    pub name: String,
    #[serde(default)]
    pub system_prompt: String,
}

fn default_persona_name() -> String {
    "Luna".to_string()
}

fn default_character_card_id() -> String {
    "luna_default".to_string()
}

const DEFAULT_IMMERSIVE_PROMPT: &str = "正文直接作为聊天消息发出；每个换行单独发一条气泡。";

impl Default for PersonaConfigDto {
    fn default() -> Self {
        Self {
            name: default_persona_name(),
            system_prompt: String::new(),
        }
    }
}

/// Structured AI roleplay character card (inspired by AAswordman/Operit CharacterCard,
/// streamlined for Luna's immersive companion chat).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CharacterCardDto {
    #[serde(default = "default_character_card_id")]
    pub id: String,
    #[serde(default = "default_persona_name")]
    pub name: String,
    /// Optional custom UI display alias shown in the top Liquid Glass status pill
    /// (falls back to `name` when empty; never overrides roleplay persona identity).
    #[serde(default)]
    pub remark_name: String,
    /// Brief tagline / role summary shown in the card switcher.
    #[serde(default)]
    pub description: String,
    /// Core character personality, identity, relationship & worldview.
    #[serde(default)]
    pub character_setting: String,
    /// Optional opening statement automatically sent when starting a new chat.
    #[serde(default)]
    pub opening_statement: String,
    /// Conversational tone, verbal quirks, and addressing rules (Operit `otherContentChat`).
    #[serde(default)]
    pub chat_style: String,
    /// Advanced custom instructions appended at high priority (Operit `advancedCustomPrompt`).
    #[serde(default)]
    pub advanced_prompt: String,
    /// Private user notes — NEVER injected into LLM prompts (Operit `marks`).
    #[serde(default)]
    pub marks: String,
    /// Optional local avatar image path for this character card.
    #[serde(default)]
    pub avatar_path: String,
    #[serde(default)]
    pub is_default: bool,
    /// Optional L1 static world/living-rhythm scene description (maps, regular spots,
    /// elastic weekday/weekend routines & shared relationship setting).
    /// Included in the static System Prompt prefix for Prompt Prefix Cache stability.
    #[serde(default)]
    pub scene: String,
    /// Optional initial relationship stance for private contexts (DM / Call / Proactive).
    /// Evolves naturally through conversation; strictly excluded from Group & Moments prompts.
    #[serde(default)]
    pub relationship_baseline: String,
}

impl Default for CharacterCardDto {
    fn default() -> Self {
        Self {
            id: default_character_card_id(),
            name: default_persona_name(),
            remark_name: String::new(),
            description: "温柔自然、细腻懂你的深夜陪伴者".to_string(),
            character_setting: String::new(),
            opening_statement: String::new(),
            chat_style: String::new(),
            advanced_prompt: String::new(),
            marks: String::new(),
            avatar_path: String::new(),
            is_default: true,
            scene: String::new(),
            relationship_baseline: String::new(),
        }
    }
}

/// Request payload for "AI 帮写场景" (AI scene writer) using the role's BYOK model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneDraftRequestDto {
    pub card_id: Option<String>,
    pub name: String,
    pub description: String,
    pub character_setting: String,
    #[serde(default)]
    pub relationship_baseline: String,
    pub chat_style: String,
    pub current_scene: String,
    pub user_hint: String,
    /// Last preview to distinguish from a fresh alternative, never a revision draft.
    pub previous_scene: Option<String>,
}

/// Result of "AI 帮写场景" generation/polishing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneDraftResultDto {
    pub ok: bool,
    pub scene_text: String,
    pub error_message: String,
    pub used_model: String,
}

/// Current editor values and optional prior preview for "AI 帮写人设".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonaDraftRequestDto {
    pub card_id: Option<String>,
    pub name: String,
    pub description: String,
    pub current_persona: String,
    #[serde(default)]
    pub relationship_baseline: String,
    pub scene: String,
    pub chat_style: String,
    pub user_hint: String,
    pub previous_persona: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonaDraftResultDto {
    pub ok: bool,
    pub persona_text: String,
    pub error_message: String,
    pub used_model: String,
}

/// Request payload for one-shot lightweight character card drafting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickPersonaDraftRequestDto {
    pub card_id: Option<String>,
    pub name: String,
    pub idea_hint: String,
    pub previous_summary: Option<String>,
}

/// Structured draft returned by "一句话 AI 起草人设".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickPersonaDraftResultDto {
    pub ok: bool,
    pub description: String,
    pub character_setting: String,
    pub relationship_baseline: String,
    pub scene: String,
    pub chat_style: String,
    pub error_message: String,
    pub used_model: String,
}

/// PNG or ZIP ready for the system document saver.
pub struct CharacterCardExportDto {
    pub name: String,
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

/// Android decodes the picked avatar or rasterizes the system-font initial.
pub struct CharacterCardExportSourceDto {
    pub card: CharacterCardDto,
    pub artwork: Vec<u8>,
}

/// Parsed settings and sanitized avatar, held in memory until confirmation.
pub struct CharacterCardImportDto {
    pub card: CharacterCardDto,
    pub avatar_png: Vec<u8>,
}

/// Complete collection of roleplay character cards and active card pointer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonaLibraryDto {
    pub active_card_id: String,
    pub cards: Vec<CharacterCardDto>,
}

const APPEARANCE_COLOR_CONFIG_ID: &str = "custom_colors";
const DEFAULT_SURFACE_STYLE: &str = "standard";
const DEFAULT_THEME_MODE: &str = "system";
const DEFAULT_COLOR_STYLE: &str = "vivid";

/// Persisted accent, background and bubble colors, wallpaper paths, and Material You theme settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppearanceConfigDto {
    #[serde(default = "default_preset_id")]
    pub preset_id: String,
    #[serde(default = "default_accent_color")]
    pub accent_color: u32,
    #[serde(default = "default_background_color")]
    pub chat_bg_color: u32,
    #[serde(default)]
    pub chat_bg_image_path: String,
    #[serde(default = "default_background_color")]
    pub settings_bg_color: u32,
    #[serde(default)]
    pub settings_bg_image_path: String,
    #[serde(default = "default_user_bubble_color")]
    pub user_bubble_color: u32,
    #[serde(default = "default_ai_bubble_color")]
    pub ai_bubble_color: u32,
    #[serde(default = "default_surface_style")]
    pub surface_style: String,
    #[serde(default = "default_theme_mode")]
    pub theme_mode: String,
    #[serde(default)]
    pub pure_black: bool,
    #[serde(default = "default_color_style")]
    pub color_style: String,
    #[serde(default = "default_monet_enabled")]
    pub monet_enabled: bool,
    #[serde(default)]
    pub home_wallpaper_seed: u32,
    #[serde(default)]
    pub chat_wallpaper_seed: u32,
    #[serde(default)]
    pub custom_color_mask: u32,
    #[serde(default = "default_message_font_size")]
    pub message_font_size: u8,
}

fn default_message_font_size() -> u8 {
    16
}

fn default_preset_id() -> String {
    APPEARANCE_COLOR_CONFIG_ID.to_string()
}

fn default_accent_color() -> u32 {
    0xFFF973A8
}

fn default_background_color() -> u32 {
    0xFFF4EBDD
}

fn default_user_bubble_color() -> u32 {
    0xFF57388B
}

fn default_ai_bubble_color() -> u32 {
    0xFF2C2C30
}

fn default_surface_style() -> String {
    DEFAULT_SURFACE_STYLE.to_string()
}

fn default_theme_mode() -> String {
    DEFAULT_THEME_MODE.to_string()
}

fn default_color_style() -> String {
    DEFAULT_COLOR_STYLE.to_string()
}

fn default_monet_enabled() -> bool {
    true
}

impl Default for AppearanceConfigDto {
    fn default() -> Self {
        Self {
            preset_id: default_preset_id(),
            accent_color: default_accent_color(),
            chat_bg_color: default_background_color(),
            chat_bg_image_path: String::new(),
            settings_bg_color: default_background_color(),
            settings_bg_image_path: String::new(),
            user_bubble_color: default_user_bubble_color(),
            ai_bubble_color: default_ai_bubble_color(),
            surface_style: default_surface_style(),
            theme_mode: default_theme_mode(),
            pure_black: false,
            color_style: default_color_style(),
            monet_enabled: default_monet_enabled(),
            home_wallpaper_seed: 0,
            chat_wallpaper_seed: 0,
            custom_color_mask: 0,
            message_font_size: default_message_font_size(),
        }
    }
}

/// Per-character chat background override. Empty path and zero color inherit global appearance.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleChatBackgroundDto {
    #[serde(default)]
    pub chat_bg_color: u32,
    #[serde(default)]
    pub chat_bg_image_path: String,
    #[serde(default)]
    pub chat_wallpaper_seed: u32,
}

/// Bridge entry pairing a character card ID with its custom chat background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleChatBackgroundEntryDto {
    pub card_id: String,
    pub background: RoleChatBackgroundDto,
}

/// Validation & endpoint resolution preview for user-entered API base URLs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointValidationDto {
    pub is_valid: bool,
    pub normalized_base_url: String,
    pub models_endpoint: String,
    pub chat_endpoint: String,
    pub is_loopback: bool,
    pub error_message: String,
}

/// Result of fetching models from the configured upstream API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchModelsResultDto {
    pub ok: bool,
    pub status_code: u16,
    pub latency_ms: u32,
    pub fetched_count: u32,
    pub models: Vec<ModelCatalogEntry>,
    pub primary_model: String,
    pub message: String,
}

/// Result of running a live connectivity & auth probe against the upstream API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionTestResultDto {
    pub ok: bool,
    pub status_code: u16,
    pub latency_ms: u32,
    pub probed_endpoint: String,
    pub message: String,
    pub detail: String,
}

/// Initializes Rust's local non-sensitive configuration directory and loads saved state.
pub fn init_storage(data_dir: String) -> Result<ProviderConfigDto, String> {
    storage::init_storage(data_dir)
}

/// Hydrates one encrypted vault pool in zeroizing runtime memory.
#[flutter_rust_bridge::frb(sync)]
pub fn set_runtime_model_keys(
    image: bool,
    slot_ids: Vec<String>,
    secrets: Vec<String>,
    legacy_slot: Option<String>,
) {
    vault::set_runtime_model_keys(image, slot_ids, secrets, legacy_slot)
}

#[flutter_rust_bridge::frb(sync)]
pub fn load_model_key_slot(card_id: String, image: bool) -> Option<String> {
    vault::load_model_key_slot(card_id, image)
}

pub fn bind_model_key_slot(
    card_id: String,
    image: bool,
    slot_id: Option<String>,
) -> Result<(), String> {
    vault::bind_model_key_slot(card_id, image, slot_id)
}

/// Loads current non-sensitive image-model configuration plus masked key state.
#[flutter_rust_bridge::frb(sync)]
pub fn load_image_provider_config(card_id: Option<String>) -> ImageProviderConfigDto {
    image::load_image_provider_config(card_id)
}

/// Validates and atomically persists image-model configuration (never writes API keys).
pub fn save_image_provider_config(
    protocol: ImageApiProtocol,
    base_url: String,
    primary_model: String,
    models: Vec<ModelCatalogEntry>,
    quality: ImageQuality,
    card_id: Option<String>,
    key_slot: Option<String>,
) -> Result<ImageProviderConfigDto, String> {
    image::save_image_provider_config(
        protocol,
        base_url,
        primary_model,
        models,
        quality,
        card_id,
        key_slot,
    )
}

/// Validates and normalizes an image-generation provider base URL.
#[flutter_rust_bridge::frb(sync)]
pub fn normalize_and_validate_image_endpoint(
    protocol: ImageApiProtocol,
    raw_base_url: String,
) -> EndpointValidationDto {
    image::normalize_and_validate_image_endpoint(protocol, raw_base_url)
}

/// Fetches available models from the configured image provider endpoint.
pub fn fetch_image_models(
    protocol: ImageApiProtocol,
    raw_base_url: String,
    api_key_override: Option<String>,
    card_id: Option<String>,
) -> FetchModelsResultDto {
    image::fetch_image_models(protocol, raw_base_url, api_key_override, card_id)
}

/// Probes connectivity and authentication for the configured image provider without
/// billing a full image generation request.
pub fn test_image_provider_connection(
    protocol: ImageApiProtocol,
    raw_base_url: String,
    model_id: String,
    api_key_override: Option<String>,
    card_id: Option<String>,
) -> ConnectionTestResultDto {
    image::test_image_provider_connection(
        protocol,
        raw_base_url,
        model_id,
        api_key_override,
        card_id,
    )
}

/// Returns the default base URL for the selected API protocol.
#[flutter_rust_bridge::frb(sync)]
pub fn default_base_url_for_protocol(protocol: ApiProtocol) -> String {
    models::default_base_url_for_protocol(protocol)
}

/// Returns current provider configuration (without exposing raw secrets).
#[flutter_rust_bridge::frb(sync)]
pub fn load_provider_config(card_id: Option<String>) -> ProviderConfigDto {
    models::load_provider_config(card_id)
}

/// Validates, normalizes, and atomically persists non-sensitive provider configuration.
#[allow(clippy::too_many_arguments, reason = "preserve the generated Flutter bridge signature")]
pub fn save_provider_config(
    protocol: ApiProtocol,
    base_url: String,
    primary_model: String,
    models: Vec<ModelCatalogEntry>,
    context_length: u32,
    context_threshold: u32,
    reasoning_effort: ReasoningEffort,
    card_id: Option<String>,
    key_slot: Option<String>,
) -> Result<ProviderConfigDto, String> {
    models::save_provider_config(
        protocol,
        base_url,
        primary_model,
        models,
        context_length,
        context_threshold,
        reasoning_effort,
        card_id,
        key_slot,
    )
}

/// Loads persisted non-sensitive settings for the Settings screen.
#[cfg(test)]
pub(super) fn load_app_settings() -> AppSettingsDto {
    appearance::load_app_settings()
}

/// Saves non-sensitive settings atomically to local storage.
#[cfg(test)]
pub(super) fn save_app_settings(settings: AppSettingsDto) -> Result<AppSettingsDto, String> {
    appearance::save_app_settings(settings)
}

/// Loads persisted AI persona summary (synchronized with the active character card).
#[cfg(test)]
pub(super) fn load_persona_config() -> PersonaConfigDto {
    character::load_persona_config()
}

/// Loads all roleplay character cards and the active card ID.
#[flutter_rust_bridge::frb(sync)]
pub fn load_persona_library() -> PersonaLibraryDto {
    character::load_persona_library()
}

/// Creates or updates a structured roleplay character card, optionally activating it.
pub fn save_character_card(
    card: CharacterCardDto,
    set_active: bool,
) -> Result<PersonaLibraryDto, String> {
    character::save_character_card(card, set_active)
}

pub fn export_character_cards(
    cards: Vec<CharacterCardExportSourceDto>,
    archive: bool,
) -> Result<CharacterCardExportDto, String> {
    character_transfer::export(cards, archive)
}

pub fn preview_character_card_import(
    path: String,
) -> Result<Vec<CharacterCardImportDto>, String> {
    character_transfer::preview(&path)
}

pub fn import_character_cards(
    cards: Vec<CharacterCardImportDto>,
) -> Result<PersonaLibraryDto, String> {
    character_transfer::import(cards)
}

/// Switches the active roleplay character card.
pub fn select_active_character_card(card_id: String) -> Result<PersonaLibraryDto, String> {
    character::select_active_character_card(card_id)
}

/// Deletes a non-default character card.
pub fn delete_character_card(card_id: String) -> Result<PersonaLibraryDto, String> {
    character::delete_character_card(card_id)
}

/// Resume SQLite cleanup if the app stopped after committing a card deletion.
pub fn finish_pending_character_deletions() -> Result<(), String> {
    character::finish_pending_character_deletions()
}

/// Generates or polishes an elastic L1 `scene` description using the role's configured BYOK model.
pub async fn generate_character_scene_draft(
    request: SceneDraftRequestDto,
    api_key_override: Option<String>,
    request_id: Option<u32>,
) -> SceneDraftResultDto {
    character::generate_character_scene_draft(request, api_key_override, request_id).await
}

/// Writes core persona prose using the role's configured BYOK model.
pub async fn generate_character_persona_draft(
    request: PersonaDraftRequestDto,
    api_key_override: Option<String>,
    request_id: Option<u32>,
) -> PersonaDraftResultDto {
    character::generate_character_persona_draft(request, api_key_override, request_id).await
}

/// Drafts a concise, breathable multi-section character card from a brief idea using the role's BYOK model.
pub async fn generate_quick_character_draft(
    request: QuickPersonaDraftRequestDto,
    api_key_override: Option<String>,
    request_id: Option<u32>,
) -> QuickPersonaDraftResultDto {
    character::generate_quick_character_draft(request, api_key_override, request_id).await
}

/// Loads persisted global appearance configuration.
#[flutter_rust_bridge::frb(sync)]
pub fn load_appearance_config() -> AppearanceConfigDto {
    appearance::load_appearance_config()
}

/// Atomically persists global appearance configuration (colors & background paths).
pub fn save_appearance_config(config: AppearanceConfigDto) -> Result<AppearanceConfigDto, String> {
    appearance::save_appearance_config(config)
}

/// Loads all per-character chat background overrides.
#[flutter_rust_bridge::frb(sync)]
pub fn load_role_chat_backgrounds() -> Vec<RoleChatBackgroundEntryDto> {
    appearance::load_role_chat_backgrounds()
}

/// Atomically updates or clears a character card's custom chat background override.
pub fn save_role_chat_background(
    card_id: String,
    background: Option<RoleChatBackgroundDto>,
) -> Result<Vec<RoleChatBackgroundEntryDto>, String> {
    appearance::save_role_chat_background(card_id, background)
}

/// Validates the syntax of a user-configured HTTP(S) provider base URL.
#[flutter_rust_bridge::frb(sync)]
pub fn normalize_and_validate_endpoint(
    protocol: ApiProtocol,
    raw_base_url: String,
) -> EndpointValidationDto {
    http::normalize_and_validate_endpoint(protocol, raw_base_url)
}

/// Fetches the live model catalog from the upstream API, merges manual entries,
/// persists the catalog locally, and returns structured status + latency.
pub fn fetch_remote_models(
    protocol: ApiProtocol,
    base_url: String,
    api_key_override: Option<String>,
    card_id: Option<String>,
) -> FetchModelsResultDto {
    models::fetch_remote_models(protocol, base_url, api_key_override, card_id)
}

/// Executes a live end-to-end connection & authentication test against the configured API.
pub fn test_provider_connection(
    protocol: ApiProtocol,
    base_url: String,
    primary_model: String,
    api_key_override: Option<String>,
    card_id: Option<String>,
) -> ConnectionTestResultDto {
    models::test_provider_connection(protocol, base_url, primary_model, api_key_override, card_id)
}

#[cfg(test)]
mod tests;
