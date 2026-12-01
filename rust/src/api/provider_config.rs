use std::collections::BTreeMap;
use std::fs;
use std::future::Future;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;
use zeroize::Zeroizing;

use super::web_search::decode_xml_entities;
use crate::{atomic_file, provider_endpoint};

const STATE_FILE_NAME: &str = "luna_state_v1.json";
const CONFIG_SUBDIR: &str = "luna_config";
const MAX_URL_BYTES: usize = 512;
const MAX_MODEL_ID_BYTES: usize = 160;
const MAX_MODELS_CATALOG: usize = 256;
pub(crate) const MAX_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;
pub(crate) const MAX_ERROR_RESPONSE_BYTES: u64 = 16 * 1024;
const MAX_API_KEY_BYTES: usize = 4096;
const DEFAULT_CONTEXT_LENGTH: u32 = 262_144; // 256K
const MIN_CONTEXT_LENGTH: u32 = 4_096;
const MAX_CONTEXT_LENGTH: u32 = 4_194_304; // 4M

fn default_context_length() -> u32 {
    DEFAULT_CONTEXT_LENGTH
}

fn default_threshold_for(context_length: u32) -> u32 {
    ((u64::from(context_length) * 80) / 100) as u32
}

fn default_context_threshold() -> u32 {
    default_threshold_for(DEFAULT_CONTEXT_LENGTH)
}

static STATE_WRITES: Mutex<()> = Mutex::new(());
static STORAGE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
static PERSISTED_STATE: OnceLock<Mutex<PersistedState>> = OnceLock::new();
static RUNTIME_API_KEY: OnceLock<Mutex<Zeroizing<String>>> = OnceLock::new();
static RUNTIME_IMAGE_API_KEY: OnceLock<Mutex<Zeroizing<String>>> = OnceLock::new();

fn state_mutex() -> &'static Mutex<PersistedState> {
    PERSISTED_STATE.get_or_init(|| Mutex::new(PersistedState::default()))
}

fn api_key_mutex() -> &'static Mutex<Zeroizing<String>> {
    RUNTIME_API_KEY.get_or_init(|| Mutex::new(Zeroizing::new(String::new())))
}

fn image_api_key_mutex() -> &'static Mutex<Zeroizing<String>> {
    RUNTIME_IMAGE_API_KEY.get_or_init(|| Mutex::new(Zeroizing::new(String::new())))
}

/// Supported upstream LLM API wire protocols.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApiProtocol {
    OpenAiCompatible,
    Anthropic,
    Gemini,
}

impl Default for ApiProtocol {
    fn default() -> Self {
        Self::OpenAiCompatible
    }
}

/// Global model reasoning / thinking effort level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReasoningEffort {
    Off,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

impl Default for ReasoningEffort {
    fn default() -> Self {
        Self::Off
    }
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
pub enum ImageApiProtocol {
    /// Standard OpenAI Images API (`/images/generations` & `/images/edits`).
    OpenAiImages,
    /// Google Gemini native multimodal image generation (`:generateContent`).
    GeminiImage,
    /// OpenAI-compatible Chat Completions image models (`gpt-4o-image`, `nano-banana`, etc.).
    OpenAiChatImage,
}

impl Default for ImageApiProtocol {
    fn default() -> Self {
        Self::OpenAiImages
    }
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
pub enum ImageQuality {
    Auto,
    Low,
    Medium,
    High,
}

impl Default for ImageQuality {
    fn default() -> Self {
        Self::Auto
    }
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

#[flutter_rust_bridge::frb(ignore)]
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedImageProvider {
    #[serde(default)]
    protocol: ImageApiProtocol,
    #[serde(default = "default_openai_url")]
    base_url: String,
    #[serde(default)]
    primary_model: String,
    #[serde(default)]
    models: Vec<ModelCatalogEntry>,
    #[serde(default)]
    quality: ImageQuality,
}

#[flutter_rust_bridge::frb(ignore)]
impl Default for PersistedImageProvider {
    fn default() -> Self {
        Self {
            protocol: ImageApiProtocol::OpenAiImages,
            base_url: default_openai_url(),
            primary_model: String::new(),
            models: Vec::new(),
            quality: ImageQuality::Auto,
        }
    }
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

const LEGACY_IMMERSIVE_PROMPT: &str = "你正在与用户进行日常即时通讯聊天。请完全沉浸在角色中，像真人聊天一样分成自然简短的句子回复；禁止使用星号或括号描写动作、神态或心理活动，只使用纯文本口语对话。";
const PREVIOUS_IMMERSIVE_PROMPT: &str = "用角色的口吻发消息，只写对话，不写动作、神态或心理旁白。";
const BETA_4_IMMERSIVE_PROMPT: &str = "你正在和用户发即时消息。保持角色的口吻，用自然简短的口语接话。遇到情绪、细节或需要解释的事，就顺着说完整。只写对话，不用星号或括号描写动作、神态或心理。";
const BETA_4_REFRESH_IMMERSIVE_PROMPT: &str = "你正在和用户进行日常即时消息通讯聊天。请完全沉浸在角色中，像真人聊天一样分成自然简短的消息回复，遇到情绪、细节或需要解释的事，就顺着说完整。只写文本对话，不用星号或括号描写动作、神态或心理。";
const DEFAULT_IMMERSIVE_PROMPT: &str = "你正在和用户用即时消息日常聊天。完全沉浸在角色中，像真人发消息一样自然回复，长短和条数随当下对话决定。只写纯文本口语对话，不用星号或括号描写动作、神态或心理。";

fn default_immersive_prompt() -> String {
    DEFAULT_IMMERSIVE_PROMPT.to_string()
}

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
    #[serde(default)]
    pub is_default: bool,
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
            is_default: true,
        }
    }
}

/// Complete collection of roleplay character cards and active card pointer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonaLibraryDto {
    pub active_card_id: String,
    pub cards: Vec<CharacterCardDto>,
}

/// Per-character-card Immersive Mode (Operit Waifu Mode) configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImmersiveModeConfigDto {
    #[serde(default = "default_immersive_enabled")]
    pub enabled: bool,
    #[serde(default = "default_character_card_id")]
    pub bound_card_id: String,
    #[serde(default = "default_persona_name")]
    pub bound_card_name: String,
    #[serde(default)]
    pub merge_send_enabled: bool,
    #[serde(default = "default_merge_send_delay_ms")]
    pub merge_send_delay_ms: u32,
    #[serde(default = "default_char_delay_ms")]
    pub char_delay_ms: u32,
    #[serde(default)]
    pub remove_punctuation: bool,
    #[serde(default = "default_immersive_prompt")]
    pub custom_prompt: String,
}

fn default_immersive_enabled() -> bool {
    true
}

fn default_merge_send_delay_ms() -> u32 {
    5_000
}

fn default_char_delay_ms() -> u32 {
    500
}

impl Default for ImmersiveModeConfigDto {
    fn default() -> Self {
        Self {
            enabled: default_immersive_enabled(),
            bound_card_id: default_character_card_id(),
            bound_card_name: default_persona_name(),
            merge_send_enabled: false,
            merge_send_delay_ms: default_merge_send_delay_ms(),
            char_delay_ms: default_char_delay_ms(),
            remove_punctuation: false,
            custom_prompt: default_immersive_prompt(),
        }
    }
}

const APPEARANCE_COLOR_CONFIG_ID: &str = "custom_colors";

/// Persisted accent, background and bubble colors, plus wallpaper paths.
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
}

fn default_preset_id() -> String {
    APPEARANCE_COLOR_CONFIG_ID.to_string()
}

fn default_accent_color() -> u32 {
    0xFFF973A8
}

fn default_background_color() -> u32 {
    0xFF0D0C0B
}

fn default_user_bubble_color() -> u32 {
    0xFF57388B
}

fn default_ai_bubble_color() -> u32 {
    0xFF2C2C30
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
        }
    }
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

#[flutter_rust_bridge::frb(ignore)]
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedState {
    #[serde(default)]
    protocol: ApiProtocol,
    #[serde(default = "default_openai_url")]
    base_url: String,
    #[serde(default)]
    primary_model: String,
    #[serde(default)]
    models: Vec<ModelCatalogEntry>,
    #[serde(default = "default_context_length")]
    context_length: u32,
    #[serde(default = "default_context_threshold")]
    context_threshold: u32,
    #[serde(default)]
    reasoning_effort: ReasoningEffort,
    #[serde(default)]
    settings: AppSettingsDto,
    #[serde(default)]
    persona: PersonaConfigDto,
    #[serde(default = "default_character_card_id")]
    active_character_id: String,
    #[serde(default)]
    character_cards: Vec<CharacterCardDto>,
    #[serde(default)]
    immersive_by_card: BTreeMap<String, ImmersiveModeConfigDto>,
    #[serde(default)]
    appearance: AppearanceConfigDto,
    #[serde(default)]
    image_provider: PersistedImageProvider,
}

fn default_openai_url() -> String {
    ApiProtocol::OpenAiCompatible.default_base_url().to_string()
}

#[flutter_rust_bridge::frb(ignore)]
impl Default for PersistedState {
    fn default() -> Self {
        let default_card = CharacterCardDto::default();
        let default_id = default_card.id.clone();
        let mut immersive_by_card = BTreeMap::new();
        immersive_by_card.insert(default_id.clone(), ImmersiveModeConfigDto::default());
        Self {
            protocol: ApiProtocol::OpenAiCompatible,
            base_url: default_openai_url(),
            primary_model: String::new(),
            models: Vec::new(),
            context_length: DEFAULT_CONTEXT_LENGTH,
            context_threshold: default_context_threshold(),
            reasoning_effort: ReasoningEffort::Off,
            settings: AppSettingsDto::default(),
            persona: PersonaConfigDto::default(),
            active_character_id: default_id,
            character_cards: vec![default_card],
            immersive_by_card,
            appearance: AppearanceConfigDto::default(),
            image_provider: PersistedImageProvider::default(),
        }
    }
}

/// Initializes Rust's local non-sensitive configuration directory and loads saved state.
pub fn init_storage(data_dir: String) -> Result<ProviderConfigDto, String> {
    let trimmed = data_dir.trim();
    if trimmed.is_empty() {
        return Err("Storage directory path cannot be empty.".to_string());
    }
    let config_dir = PathBuf::from(trimmed).join(CONFIG_SUBDIR);
    let _writer = STATE_WRITES.lock().unwrap_or_else(|error| error.into_inner());
    fs::create_dir_all(&config_dir)
        .map_err(|e| format!("Failed to prepare config directory: {e}"))?;
    let state_path = config_dir.join(STATE_FILE_NAME);
    let mut state = match fs::read(&state_path) {
        Ok(raw) => serde_json::from_slice::<PersistedState>(&raw)
            .map_err(|error| format!("无法读取配置：{error}"))?,
        Err(error) if error.kind() == ErrorKind::NotFound => PersistedState::default(),
        Err(error) => return Err(format!("无法读取配置：{error}")),
    };
    sanitize_persisted_state(&mut state);
    *STORAGE_DIR.lock().unwrap_or_else(|error| error.into_inner()) = Some(config_dir);
    *state_mutex().lock().unwrap_or_else(|error| error.into_inner()) = state;

    Ok(load_provider_config())
}

/// Stores the active text credential in zeroizing runtime memory.
#[flutter_rust_bridge::frb(sync)]
pub fn set_runtime_api_key(api_key: String) {
    set_runtime_key(api_key_mutex(), api_key);
}

#[flutter_rust_bridge::frb(sync)]
pub fn clear_runtime_api_key() {
    set_runtime_key(api_key_mutex(), String::new());
}

/// Stores the active image credential in zeroizing runtime memory.
#[flutter_rust_bridge::frb(sync)]
pub fn set_runtime_image_api_key(api_key: String) {
    set_runtime_key(image_api_key_mutex(), api_key);
}

#[flutter_rust_bridge::frb(sync)]
pub fn clear_runtime_image_api_key() {
    set_runtime_key(image_api_key_mutex(), String::new());
}

fn set_runtime_key(slot: &Mutex<Zeroizing<String>>, raw: String) {
    let key = normalize_secret(Zeroizing::new(raw));
    *slot.lock().unwrap_or_else(|error| error.into_inner()) = key;
}

fn normalize_secret(raw: Zeroizing<String>) -> Zeroizing<String> {
    let trimmed = raw.trim();
    let end = trimmed.floor_char_boundary(MAX_API_KEY_BYTES.min(trimmed.len()));
    if end == raw.len() {
        raw
    } else {
        Zeroizing::new(trimmed[..end].to_owned())
    }
}

fn same_origin(left: &str, right: &str) -> bool {
    match (Url::parse(left), Url::parse(right)) {
        (Ok(left), Ok(right)) => left.origin() == right.origin(),
        _ => false,
    }
}

fn image_key_for(
    state: &PersistedState,
    url: &str,
) -> Option<(MutexGuard<'static, Zeroizing<String>>, bool)> {
    let dedicated = image_api_key_mutex().lock().unwrap_or_else(|error| error.into_inner());
    if !dedicated.is_empty() {
        return same_origin(url, &state.image_provider.base_url).then_some((dedicated, false));
    }
    drop(dedicated);
    if !same_origin(url, &state.base_url) {
        return None;
    }
    let text = api_key_mutex().lock().unwrap_or_else(|error| error.into_inner());
    (!text.is_empty()).then_some((text, true))
}

fn request_secret(
    explicit: Option<Zeroizing<String>>,
    saved: impl FnOnce() -> Zeroizing<String>,
) -> Zeroizing<String> {
    explicit.map(normalize_secret).filter(|key| !key.is_empty()).unwrap_or_else(saved)
}

fn image_secret_for(
    state: &PersistedState,
    url: &str,
    explicit: Option<Zeroizing<String>>,
) -> Zeroizing<String> {
    request_secret(explicit, || {
        image_key_for(state, url).map_or_else(Default::default, |(key, _)| key.clone())
    })
}

pub(crate) struct ImageRequestConfig {
    pub protocol: ImageApiProtocol,
    pub base_url: String,
    pub primary_model: String,
    pub quality: ImageQuality,
}

pub(crate) fn image_request_config(
    explicit: Option<Zeroizing<String>>,
) -> (ImageRequestConfig, Zeroizing<String>) {
    let state = state_mutex().lock().unwrap_or_else(|error| error.into_inner());
    let image = &state.image_provider;
    let secret = image_secret_for(&state, &image.base_url, explicit);
    (ImageRequestConfig {
        protocol: image.protocol,
        base_url: image.base_url.clone(),
        primary_model: image.primary_model.clone(),
        quality: image.quality,
    }, secret)
}

/// Reports whether autonomous image generation is configured and authenticated.
#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn is_image_provider_ready_internal() -> bool {
    let state = state_mutex().lock().unwrap_or_else(|error| error.into_inner());
    let image = &state.image_provider;
    if image.primary_model.is_empty() {
        return false;
    }
    let endpoint = normalize_and_validate_image_endpoint(image.protocol, image.base_url.clone());
    endpoint.is_valid && (endpoint.is_loopback || image_key_for(&state, &endpoint.normalized_base_url).is_some())
}

/// Loads current non-sensitive image-model configuration plus masked key state.
#[flutter_rust_bridge::frb(sync)]
pub fn load_image_provider_config() -> ImageProviderConfigDto {
    let state = state_mutex().lock().unwrap_or_else(|error| error.into_inner());
    let image = &state.image_provider;
    let (preview, inherits_text) = image_key_for(&state, &image.base_url)
        .map(|(key, inherits)| (mask_secret_preview_internal(&key), inherits))
        .unwrap_or_default();
    ImageProviderConfigDto {
        protocol: image.protocol,
        base_url: image.base_url.clone(),
        primary_model: image.primary_model.clone(),
        models: image.models.clone(),
        quality: image.quality,
        has_api_key: !preview.is_empty(),
        api_key_preview: preview,
        inherits_text_api_key: inherits_text,
    }
}

/// Validates and atomically persists image-model configuration (never writes API keys).
pub fn save_image_provider_config(
    protocol: ImageApiProtocol,
    base_url: String,
    primary_model: String,
    models: Vec<ModelCatalogEntry>,
    quality: ImageQuality,
) -> Result<ImageProviderConfigDto, String> {
    let check = normalize_and_validate_image_endpoint(protocol, base_url);
    if !check.is_valid {
        return Err(check.error_message);
    }

    let clean_primary = sanitize_model_id(&primary_model);
    let mut clean_models = normalize_catalog_entries(models);
    if !clean_primary.is_empty() && !clean_models.iter().any(|m| m.id == clean_primary) {
        clean_models.insert(
            0,
            ModelCatalogEntry {
                id: clean_primary.clone(),
                display_name: clean_primary.clone(),
                owned_by: "manual".to_string(),
                is_manual: true,
            },
        );
    }

    update_state(|guard| {
        guard.image_provider = PersistedImageProvider {
            protocol,
            base_url: check.normalized_base_url,
            primary_model: clean_primary,
            models: clean_models,
            quality,
        };
        Ok(())
    })?;

    Ok(load_image_provider_config())
}

/// Validates and normalizes an image-generation provider base URL.
#[flutter_rust_bridge::frb(sync)]
pub fn normalize_and_validate_image_endpoint(
    protocol: ImageApiProtocol,
    raw_base_url: String,
) -> EndpointValidationDto {
    let mut cleaned = raw_base_url.trim().to_string();
    if cleaned.is_empty() {
        cleaned = protocol.default_base_url().to_string();
    }
    for leaf in ["/images/generations", "/images/edits"] {
        if cleaned.to_ascii_lowercase().ends_with(leaf) {
            let cut = cleaned.len().saturating_sub(leaf.len());
            cleaned.truncate(cut);
        }
    }
    let mut base = normalize_and_validate_endpoint(protocol.as_base_api_protocol(), cleaned);
    if base.is_valid {
        let trimmed = base.normalized_base_url.trim_end_matches('/');
        base.chat_endpoint = match protocol {
            ImageApiProtocol::OpenAiImages => format!("{trimmed}/images/generations"),
            ImageApiProtocol::GeminiImage => format!("{trimmed}/models/{{model}}:generateContent"),
            ImageApiProtocol::OpenAiChatImage => format!("{trimmed}/chat/completions"),
        };
    }
    base
}

/// Fetches available models from the configured image provider endpoint.
pub fn fetch_image_models(
    protocol: ImageApiProtocol,
    raw_base_url: String,
    api_key_override: Option<String>,
) -> FetchModelsResultDto {
    let explicit = api_key_override.map(Zeroizing::new);
    let endpoint = normalize_and_validate_image_endpoint(protocol, raw_base_url);
    let secret = image_probe_secret(&endpoint, explicit);
    let (status_code, latency_ms, result) = request_model_catalog(
        protocol.as_base_api_protocol(),
        &endpoint,
        &secret,
    );
    match result {
        Ok(models) => {
            let primary_model = models[0].id.clone();
            model_catalog_success(status_code, latency_ms, models.len() as u32, models, primary_model)
        }
        Err(message) => {
            let current = load_image_provider_config();
            FetchModelsResultDto {
                ok: false,
                status_code,
                latency_ms,
                fetched_count: 0,
                models: current.models,
                primary_model: current.primary_model,
                message,
            }
        }
    }
}

/// Probes connectivity and authentication for the configured image provider without
/// billing a full image generation request.
pub fn test_image_provider_connection(
    protocol: ImageApiProtocol,
    raw_base_url: String,
    model_id: String,
    api_key_override: Option<String>,
) -> ConnectionTestResultDto {
    let explicit = api_key_override.map(Zeroizing::new);
    let endpoint = normalize_and_validate_image_endpoint(protocol, raw_base_url);
    if !endpoint.is_valid {
        return ConnectionTestResultDto {
            ok: false,
            status_code: 0,
            latency_ms: 0,
            probed_endpoint: endpoint.normalized_base_url,
            message: "API 地址无效".to_string(),
            detail: endpoint.error_message,
        };
    }

    let secret = image_probe_secret(&endpoint, explicit);
    if secret.is_empty() && !endpoint.is_loopback {
        return ConnectionTestResultDto {
            ok: false,
            status_code: 0,
            latency_ms: 0,
            probed_endpoint: endpoint.models_endpoint,
            message: "缺少 API 密钥".to_string(),
            detail: "请填写生图模型密钥。同源服务可共用已保存的文本密钥。".to_string(),
        };
    }

    let clean_model = sanitize_model_id(&model_id);
    let client = match provider_http_client() {
        Ok(client) => client,
        Err(err) => {
            return ConnectionTestResultDto {
                ok: false,
                status_code: 0,
                latency_ms: 0,
                probed_endpoint: endpoint.models_endpoint,
                message: "网络连接初始化失败".to_string(),
                detail: err,
            };
        }
    };
    let started = Instant::now();
    let req = apply_reqwest_auth_headers(
        client
            .get(&endpoint.models_endpoint)
            .header(ACCEPT, "application/json"),
        protocol.as_base_api_protocol(),
        &secret,
    );

    let outcome = block_on_http(send_json_request(
        req,
        MAX_RESPONSE_BYTES as usize,
        &secret,
        "响应体积超出 2 MiB 限制",
    ));
    let latency_ms = elapsed_ms(started);
    match outcome {
        Ok((status, json_result)) => {
            let detail = match json_result {
                Ok(json) => {
                    let parsed = parse_models_response(protocol.as_base_api_protocol(), &json);
                    if !clean_model.is_empty()
                        && parsed.iter().any(|m| m.id == clean_model)
                    {
                        format!(
                            "{} 鉴权通过，已确认生图模型 {} 可用 (HTTP {status})",
                            protocol.display_name(),
                            clean_model
                        )
                    } else if !parsed.is_empty() {
                        format!(
                            "{} 网关与密钥验证通过，检测到 {} 个模型 (HTTP {status})",
                            protocol.display_name(),
                            parsed.len()
                        )
                    } else {
                        format!("{} 网关与密钥验证通过 (HTTP {status})", protocol.display_name())
                    }
                }
                Err(_) => format!("{} 网关与密钥验证通过 (HTTP {status})", protocol.display_name()),
            };
            ConnectionTestResultDto {
                ok: true,
                status_code: status,
                latency_ms,
                probed_endpoint: endpoint.models_endpoint,
                message: format!("连接成功 · {latency_ms} ms"),
                detail,
            }
        }
        Err((status, summary, detail)) => ConnectionTestResultDto {
            ok: false,
            status_code: status,
            latency_ms,
            probed_endpoint: endpoint.models_endpoint,
            message: summary,
            detail,
        },
    }
}

fn image_probe_secret(endpoint: &EndpointValidationDto, explicit: Option<Zeroizing<String>>) -> Zeroizing<String> {
    let state = state_mutex().lock().unwrap_or_else(|error| error.into_inner());
    image_secret_for(&state, &endpoint.normalized_base_url, explicit)
}

pub(crate) fn memory_context_threshold() -> u32 {
    state_mutex().lock().unwrap_or_else(|error| error.into_inner()).context_threshold
}

pub(crate) struct TextRequestConfig {
    pub protocol: ApiProtocol,
    pub base_url: String,
    pub primary_model: String,
    pub reasoning_effort: ReasoningEffort,
}

pub(crate) fn text_request_config(
    explicit: Option<Zeroizing<String>>,
) -> (TextRequestConfig, Zeroizing<String>) {
    let state = state_mutex().lock().unwrap_or_else(|error| error.into_inner());
    let secret = request_secret(explicit, clone_text_key);
    (TextRequestConfig {
        protocol: state.protocol,
        base_url: state.base_url.clone(),
        primary_model: state.primary_model.clone(),
        reasoning_effort: state.reasoning_effort,
    }, secret)
}

fn clone_text_key() -> Zeroizing<String> {
    api_key_mutex().lock().unwrap_or_else(|error| error.into_inner()).clone()
}

fn text_probe_secret(state: &PersistedState, endpoint: &EndpointValidationDto, explicit: Option<Zeroizing<String>>) -> Zeroizing<String> {
    request_secret(explicit, || {
        if same_origin(&endpoint.normalized_base_url, &state.base_url) {
            clone_text_key()
        } else {
            Zeroizing::default()
        }
    })
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn storage_dir_clone() -> Option<PathBuf> {
    STORAGE_DIR
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn active_character_card_snapshot() -> CharacterCardDto {
    let mut guard = state_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ensure_character_cards_locked(&mut guard);
    active_card_ref(&guard).clone()
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn character_card_name_by_id(card_id: &str) -> String {
    let mut guard = state_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ensure_character_cards_locked(&mut guard);
    guard
        .character_cards
        .iter()
        .find(|c| c.id == card_id)
        .map(|c| c.name.clone())
        .unwrap_or_else(default_persona_name)
}

fn mask_secret_preview_internal(trimmed: &str) -> String {
    if trimmed.is_empty() {
        return String::new();
    }
    let char_count = trimmed.chars().count();
    if char_count <= 8 {
        return "••••••••".to_string();
    }
    let prefix_len = if trimmed.starts_with("sk-ant-") {
        7
    } else if trimmed.starts_with("sk-") || trimmed.starts_with("AIza") {
        4
    } else {
        3
    };
    let prefix_end = trimmed.char_indices().nth(prefix_len.min(char_count - 5)).unwrap().0;
    let suffix_start = trimmed.char_indices().rev().nth(3).unwrap().0;
    format!("{}••••••{}", &trimmed[..prefix_end], &trimmed[suffix_start..])
}

/// Returns the default base URL for the selected API protocol.
#[flutter_rust_bridge::frb(sync)]
pub fn default_base_url_for_protocol(protocol: ApiProtocol) -> String {
    protocol.default_base_url().to_string()
}

/// Returns current provider configuration (without exposing raw secrets).
#[flutter_rust_bridge::frb(sync)]
pub fn load_provider_config() -> ProviderConfigDto {
    let mut config = {
        let state = state_mutex()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ProviderConfigDto {
            protocol: state.protocol,
            base_url: state.base_url.clone(),
            primary_model: state.primary_model.clone(),
            models: state.models.clone(),
            has_api_key: false,
            api_key_preview: String::new(),
            context_length: state.context_length,
            context_threshold: state.context_threshold,
            reasoning_effort: state.reasoning_effort,
        }
    };
    let key_guard = api_key_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    config.has_api_key = !key_guard.is_empty();
    config.api_key_preview = mask_secret_preview_internal(&key_guard);
    config
}

/// Validates, normalizes, and atomically persists non-sensitive provider configuration.
pub fn save_provider_config(
    protocol: ApiProtocol,
    base_url: String,
    primary_model: String,
    models: Vec<ModelCatalogEntry>,
    context_length: u32,
    context_threshold: u32,
    reasoning_effort: ReasoningEffort,
) -> Result<ProviderConfigDto, String> {
    let trimmed_url = base_url.trim();
    let effective_url = if trimmed_url.is_empty() {
        protocol.default_base_url().to_string()
    } else {
        let check = normalize_and_validate_endpoint(protocol, trimmed_url.to_string());
        if !check.is_valid {
            return Err(check.error_message);
        }
        check.normalized_base_url
    };

    let clean_primary = sanitize_model_id(&primary_model);
    let clean_models = normalize_catalog_entries(models);
    let clean_ctx_len = context_length.clamp(MIN_CONTEXT_LENGTH, MAX_CONTEXT_LENGTH);
    let clean_threshold = if context_threshold == 0 {
        default_threshold_for(clean_ctx_len)
    } else {
        context_threshold.clamp(1_024, clean_ctx_len)
    };

    update_state(|guard| {
        guard.protocol = protocol;
        guard.base_url = effective_url;
        guard.primary_model = clean_primary;
        guard.models = clean_models;
        guard.context_length = clean_ctx_len;
        guard.context_threshold = clean_threshold;
        guard.reasoning_effort = reasoning_effort;
        Ok(())
    })?;

    Ok(load_provider_config())
}

/// Adds or updates a manual model ID inside the persisted model catalog.
pub fn add_manual_model(model_id: String, set_as_primary: bool) -> Result<ProviderConfigDto, String> {
    let clean_id = sanitize_model_id(&model_id);
    if clean_id.is_empty() {
        return Err("模型 ID 不能为空".to_string());
    }
    if clean_id.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("模型 ID 不能包含空格或控制字符".to_string());
    }

    update_state(|guard| {
        if let Some(existing) = guard.models.iter_mut().find(|m| m.id == clean_id) {
            existing.is_manual = true;
        } else {
            guard.models.insert(
                0,
                ModelCatalogEntry {
                    id: clean_id.clone(),
                    display_name: clean_id.clone(),
                    owned_by: "手动添加".to_string(),
                    is_manual: true,
                },
            );
            guard.models.truncate(MAX_MODELS_CATALOG);
        }
        if set_as_primary || guard.primary_model.is_empty() {
            guard.primary_model = clean_id;
        }
        Ok(())
    })?;

    Ok(load_provider_config())
}

/// Removes a model from the persisted catalog (clears primary model if it matched).
pub fn remove_catalog_model(model_id: String) -> Result<ProviderConfigDto, String> {
    let clean_id = sanitize_model_id(&model_id);
    update_state(|guard| {
        guard.models.retain(|m| m.id != clean_id);
        if guard.primary_model == clean_id {
            guard.primary_model.clear();
        }
        Ok(())
    })?;
    Ok(load_provider_config())
}

/// Loads persisted non-sensitive settings for the Settings screen.
#[flutter_rust_bridge::frb(sync)]
pub fn load_app_settings() -> AppSettingsDto {
    state_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .settings
        .clone()
}

/// Saves non-sensitive settings atomically to local storage.
pub fn save_app_settings(settings: AppSettingsDto) -> Result<AppSettingsDto, String> {
    update_state(|guard| {
        guard.settings = settings.clone();
        Ok(settings)
    })
}

/// Loads persisted AI persona summary (synchronized with the active character card).
#[flutter_rust_bridge::frb(sync)]
pub fn load_persona_config() -> PersonaConfigDto {
    let guard = state_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let active = active_card_ref(&guard);
    PersonaConfigDto {
        name: active.name.clone(),
        system_prompt: compile_character_system_prompt(active, None),
    }
}

/// Loads all roleplay character cards and the active card ID.
#[flutter_rust_bridge::frb(sync)]
pub fn load_persona_library() -> PersonaLibraryDto {
    let mut guard = state_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ensure_character_cards_locked(&mut guard);
    PersonaLibraryDto {
        active_card_id: guard.active_character_id.clone(),
        cards: guard.character_cards.clone(),
    }
}

/// Creates or updates a structured roleplay character card (Operit-inspired) and activates it.
pub fn save_character_card(
    card: CharacterCardDto,
    set_active: bool,
) -> Result<PersonaLibraryDto, String> {
    let mut clean = sanitize_character_card(card);
    update_state(|guard| {
        ensure_character_cards_locked(guard);

        if clean.id.is_empty() {
            let mut bytes = [0u8; 16];
            ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes)
                .map_err(|_| "无法生成角色卡 ID".to_string())?;
            clean.id = format!("card_{:032x}", u128::from_be_bytes(bytes));
        }

        if let Some(existing) = guard.character_cards.iter_mut().find(|c| c.id == clean.id) {
            clean.is_default = existing.is_default;
            *existing = clean.clone();
        } else {
            clean.is_default = false;
            guard.character_cards.push(clean.clone());
        }

        if let Some(imm) = guard.immersive_by_card.get_mut(&clean.id) {
            imm.bound_card_name = clean.name.clone();
        }

        if set_active {
            guard.active_character_id = clean.id.clone();
        }
        sync_legacy_persona_locked(guard);

        Ok(PersonaLibraryDto {
            active_card_id: guard.active_character_id.clone(),
            cards: guard.character_cards.clone(),
        })
    })
}

/// Switches the active roleplay character card (and automatically switches bound Immersive Mode settings).
pub fn select_active_character_card(card_id: String) -> Result<PersonaLibraryDto, String> {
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

/// Deletes a non-default character card and cleans up its bound immersive settings.
pub fn delete_character_card(card_id: String) -> Result<PersonaLibraryDto, String> {
    let trimmed = card_id.trim();
    let library = update_state(|guard| {
        ensure_character_cards_locked(guard);
        if guard.character_cards.len() <= 1 {
            return Err("至少需要保留一张角色卡".to_string());
        }
        let is_default = guard
            .character_cards
            .iter()
            .find(|c| c.id == trimmed)
            .map(|c| c.is_default)
            .unwrap_or(false);
        if is_default {
            return Err("默认角色卡不支持删除".to_string());
        }
        guard.character_cards.retain(|c| c.id != trimmed);
        guard.immersive_by_card.remove(trimmed);
        if guard.active_character_id == trimmed {
            guard.active_character_id = guard
                .character_cards
                .first()
                .map(|c| c.id.clone())
                .unwrap_or_else(default_character_card_id);
        }
        sync_legacy_persona_locked(guard);
        Ok(PersonaLibraryDto {
            active_card_id: guard.active_character_id.clone(),
            cards: guard.character_cards.clone(),
        })
    })?;
    crate::api::character_memory::delete_character_memory_storage(trimmed)?;
    Ok(library)
}

/// Loads the Immersive Mode (Operit Waifu Mode) configuration bound to the active character card.
#[flutter_rust_bridge::frb(sync)]
pub fn load_immersive_config() -> ImmersiveModeConfigDto {
    let mut guard = state_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ensure_character_cards_locked(&mut guard);
    active_immersive_config_locked(&guard)
}

/// Saves Immersive Mode configuration bound to the currently active character card.
pub fn save_immersive_config(
    config: ImmersiveModeConfigDto,
) -> Result<ImmersiveModeConfigDto, String> {
    update_state(|guard| {
        ensure_character_cards_locked(guard);
        let active = active_card_ref(guard).clone();
        let sanitized = ImmersiveModeConfigDto {
            enabled: config.enabled,
            bound_card_id: active.id.clone(),
            bound_card_name: active.name.clone(),
            merge_send_enabled: config.merge_send_enabled,
            merge_send_delay_ms: config.merge_send_delay_ms.clamp(500, 10_000),
            char_delay_ms: config.char_delay_ms.clamp(50, 1_000),
            remove_punctuation: config.remove_punctuation,
            custom_prompt: truncate_chars(config.custom_prompt.trim(), 4 * 1024),
        };
        guard
            .immersive_by_card
            .insert(active.id.clone(), sanitized.clone());
        Ok(sanitized)
    })
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn character_reply_context(card_id: Option<&str>) -> Option<(CharacterCardDto, ImmersiveModeConfigDto, String)> {
    let (card, immersive) = {
        let mut state = state_mutex().lock().unwrap_or_else(|error| error.into_inner());
        ensure_character_cards_locked(&mut state);
        let card = match card_id {
            Some(id) => state.character_cards.iter().find(|card| card.id == id)?,
            None => active_card_ref(&state),
        };
        (card.clone(), immersive_for_card(&state, card))
    };
    let prompt = compile_character_system_prompt(&card, immersive.enabled.then_some(&immersive));
    Some((card, immersive, prompt))
}

fn immersive_for_card(state: &PersistedState, card: &CharacterCardDto) -> ImmersiveModeConfigDto {
    state.immersive_by_card.get(&card.id).cloned().unwrap_or_else(|| ImmersiveModeConfigDto {
        bound_card_id: card.id.clone(), bound_card_name: card.name.clone(), ..Default::default()
    })
}

#[flutter_rust_bridge::frb(sync)]
pub fn load_immersive_config_for_card(card_id: String) -> Option<ImmersiveModeConfigDto> {
    let state = state_mutex().lock().unwrap_or_else(|error| error.into_inner());
    let card = state.character_cards.iter().find(|card| card.id == card_id)?;
    Some(immersive_for_card(&state, card))
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn character_card_exists(id: &str) -> bool {
    state_mutex().lock().unwrap_or_else(|error| error.into_inner())
        .character_cards.iter().any(|card| card.id == id)
}

/// Splits an AI reply into natural short chat segments (inspired by Operit `WaifuMessageProcessor`),
/// protecting fenced code blocks, URLs, emails, decimals, and ellipses (`...`).
#[flutter_rust_bridge::frb(sync)]
pub fn split_immersive_segments(content: String, remove_punctuation: bool) -> Vec<String> {
    split_immersive_segments_internal(&content, remove_punctuation)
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

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn split_immersive_segments_internal(
    raw: &str,
    remove_punctuation: bool,
) -> Vec<String> {
    let cleaned = strip_thinking_blocks(raw);
    if cleaned.trim().is_empty() {
        return Vec::new();
    }

    let mut segments: Vec<String> = Vec::new();
    let mut rest = cleaned.as_str();

    // Preserve fenced code blocks intact without splitting their internal punctuation.
    while let Some(fence_start) = rest.find("```") {
        let before = &rest[..fence_start];
        if !before.trim().is_empty() {
            push_bubble_lines(before, remove_punctuation, &mut segments);
        }
        let after_open = &rest[fence_start + 3..];
        if let Some(fence_end_rel) = after_open.find("```") {
            let block_end = fence_start + 3 + fence_end_rel + 3;
            let code_block = rest[fence_start..block_end].trim();
            if !code_block.is_empty() {
                segments.push(code_block.to_string());
            }
            rest = &rest[block_end..];
        } else {
            let code_block = rest[fence_start..].trim();
            if !code_block.is_empty() {
                segments.push(code_block.to_string());
            }
            rest = "";
            break;
        }
    }
    if !rest.trim().is_empty() {
        push_bubble_lines(rest, remove_punctuation, &mut segments);
    }

    merge_punctuation_only_segments(segments)
}

fn push_bubble_lines(text: &str, remove_punctuation: bool, out: &mut Vec<String>) {
    for line in text.lines() {
        push_cleaned_segment(line, remove_punctuation, out);
    }
}

fn push_cleaned_segment(raw: &str, remove_punctuation: bool, out: &mut Vec<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    if remove_punctuation && !trimmed.ends_with("...") && !trimmed.ends_with('…') {
        let stripped = trimmed
            .trim_end_matches(|c: char| matches!(c, '。' | '！' | '？' | '.' | '!' | '?'))
            .trim();
        if !stripped.is_empty() {
            out.push(stripped.to_string());
        }
    } else {
        out.push(trimmed.to_string());
    }
}

fn merge_punctuation_only_segments(segments: Vec<String>) -> Vec<String> {
    let mut merged: Vec<String> = Vec::with_capacity(segments.len());
    for seg in segments {
        let is_punct_only = !seg.is_empty()
            && seg.chars().all(|c| {
                matches!(
                    c,
                    '。' | '！' | '？' | '~' | '～' | '.' | '!' | '?' | '…' | ',' | '，'
                )
            });
        if is_punct_only {
            if let Some(last) = merged.last_mut() {
                if !last.contains('\n') {
                    last.push_str(&seg);
                    continue;
                }
            }
        }
        merged.push(seg);
    }
    merged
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
        is_default: card.is_default,
    }
}

fn ensure_character_cards_locked(state: &mut PersistedState) {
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

fn active_card_ref(state: &PersistedState) -> &CharacterCardDto {
    state
        .character_cards
        .iter()
        .find(|c| c.id == state.active_character_id)
        .unwrap_or(&state.character_cards[0])
}

fn active_immersive_config_locked(state: &PersistedState) -> ImmersiveModeConfigDto {
    let active = active_card_ref(state);
    let mut cfg = state
        .immersive_by_card
        .get(&active.id)
        .cloned()
        .unwrap_or_default();
    cfg.bound_card_id = active.id.clone();
    cfg.bound_card_name = active.name.clone();
    cfg
}

fn sync_legacy_persona_locked(state: &mut PersistedState) {
    let active = active_card_ref(state).clone();
    state.persona = PersonaConfigDto {
        name: active.name.clone(),
        system_prompt: compile_character_system_prompt(&active, None),
    };
}

fn compile_character_system_prompt(
    card: &CharacterCardDto,
    immersive: Option<&ImmersiveModeConfigDto>,
) -> String {
    let mut sections: Vec<String> = Vec::new();
    let name = card.name.trim();
    if !name.is_empty() {
        sections.push(format!(
            "你是「{name}」，正在和对方发消息。用这张角色卡确定你的身份、关系、态度和边界；用对话风格决定称呼、用词和句长。接着对方刚才的意思说，不复述设定，也不从历史回复或参考资料继承另一种人设。"
        ));
    }
    if !card.description.trim().is_empty() {
        sections.push(format!("[角色简介]\n{}", card.description.trim()));
    }
    if !card.character_setting.trim().is_empty() {
        sections.push(format!("[核心人设]\n{}", card.character_setting.trim()));
    }
    if !card.chat_style.trim().is_empty() {
        sections.push(format!("[对话风格与称呼]\n{}", card.chat_style.trim()));
    }
    if !card.advanced_prompt.trim().is_empty() {
        sections.push(format!("[角色的具体行为要求]\n{}", card.advanced_prompt.trim()));
    }
    if let Some(imm) = immersive.filter(|imm| imm.enabled) {
        let format = imm.custom_prompt.trim();
        if !format.is_empty() {
            sections.push(format!("[沉浸聊天格式，沿用角色卡的身份与口吻]\n{format}"));
        }
    }
    sections.join("\n\n")
}

/// Loads persisted global appearance configuration.
#[flutter_rust_bridge::frb(sync)]
pub fn load_appearance_config() -> AppearanceConfigDto {
    state_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .appearance
        .clone()
}

/// Atomically persists global appearance configuration (colors & background paths).
pub fn save_appearance_config(config: AppearanceConfigDto) -> Result<AppearanceConfigDto, String> {
    let sanitized = AppearanceConfigDto {
        preset_id: default_preset_id(),
        accent_color: config.accent_color | 0xFF000000,
        chat_bg_color: config.chat_bg_color | 0xFF000000,
        chat_bg_image_path: truncate_chars(config.chat_bg_image_path.trim(), 512),
        settings_bg_color: config.settings_bg_color | 0xFF000000,
        settings_bg_image_path: truncate_chars(config.settings_bg_image_path.trim(), 512),
        user_bubble_color: config.user_bubble_color | 0xFF000000,
        ai_bubble_color: config.ai_bubble_color | 0xFF000000,
    };
    update_state(|guard| {
        guard.appearance = sanitized.clone();
        Ok(sanitized)
    })
}

/// Validates and normalizes an API Base URL according to strict TLS & safety rules.
#[flutter_rust_bridge::frb(sync)]
pub fn normalize_and_validate_endpoint(
    protocol: ApiProtocol,
    raw_base_url: String,
) -> EndpointValidationDto {
    let trimmed = raw_base_url.trim();
    if trimmed.is_empty() {
        return invalid_endpoint("请输入 API 地址（例如 https://api.openai.com/v1）");
    }
    if trimmed.len() > MAX_URL_BYTES {
        return invalid_endpoint("API 地址过长（上限 512 字符）");
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return invalid_endpoint("API 地址不能包含空格或换行符");
    }

    let mut parsed = match Url::parse(trimmed) {
        Ok(u) => u,
        Err(_) => return invalid_endpoint("API 地址格式不正确，请包含 https:// 前缀"),
    };

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return invalid_endpoint("出于安全规范，禁止在 API 地址中内嵌用户名或密码");
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return invalid_endpoint("API 基础地址不应包含查询参数或锚点");
    }

    let Some(host) = parsed.host() else {
        return invalid_endpoint("API 地址缺少有效主机名");
    };
    let Some(is_loopback) = provider_endpoint::loopback_or_public(host) else {
        return invalid_endpoint("API 地址不能指向私网或云平台内部服务");
    };

    match parsed.scheme() {
        "https" => {}
        "http" if is_loopback => {}
        "http" => {
            return invalid_endpoint("出于密钥传输安全，公网 API 必须使用 HTTPS（仅本地回环允许 HTTP）");
        }
        _ => {
            return invalid_endpoint("仅支持 HTTPS 协议（本地调试支持 HTTP 回环）");
        }
    }

    // Strip known leaf endpoint suffixes if the user pasted a full chat/models URL.
    let mut path = parsed.path().trim_end_matches('/').to_string();
    for suffix in [
        "/chat/completions",
        "/responses",
        "/messages",
        "/models",
    ] {
        if path.ends_with(suffix) {
            let new_len = path.len() - suffix.len();
            path.truncate(new_len);
            path = path.trim_end_matches('/').to_string();
        }
    }
    parsed.set_path(if path.is_empty() { "" } else { &path });

    let normalized_base = parsed.as_str().trim_end_matches('/').to_string();
    let (models_endpoint, chat_endpoint) = resolve_protocol_endpoints(protocol, &normalized_base, &path);

    EndpointValidationDto {
        is_valid: true,
        normalized_base_url: normalized_base,
        models_endpoint,
        chat_endpoint,
        is_loopback,
        error_message: String::new(),
    }
}

fn resolve_protocol_endpoints(
    protocol: ApiProtocol,
    normalized_base: &str,
    clean_path: &str,
) -> (String, String) {
    let has_version_segment = clean_path
        .split('/')
        .any(|seg| matches!(seg, "v1" | "v1beta" | "v1alpha" | "v2" | "v3" | "v4"));

    match protocol {
        ApiProtocol::OpenAiCompatible => {
            let prefix = if clean_path.is_empty() {
                format!("{normalized_base}/v1")
            } else {
                normalized_base.to_string()
            };
            (
                format!("{prefix}/models"),
                format!("{prefix}/chat/completions"),
            )
        }
        ApiProtocol::Anthropic => {
            let prefix = if clean_path.is_empty() || !has_version_segment {
                if clean_path.is_empty() {
                    format!("{normalized_base}/v1")
                } else {
                    normalized_base.to_string()
                }
            } else {
                normalized_base.to_string()
            };
            (format!("{prefix}/models"), format!("{prefix}/messages"))
        }
        ApiProtocol::Gemini => {
            let prefix = if clean_path.is_empty() {
                format!("{normalized_base}/v1beta")
            } else {
                normalized_base.to_string()
            };
            (
                format!("{prefix}/models"),
                format!("{prefix}/models/{{model}}:generateContent"),
            )
        }
    }
}

fn invalid_endpoint(msg: &str) -> EndpointValidationDto {
    EndpointValidationDto {
        is_valid: false,
        normalized_base_url: String::new(),
        models_endpoint: String::new(),
        chat_endpoint: String::new(),
        is_loopback: false,
        error_message: msg.to_string(),
    }
}

/// Fetches the live model catalog from the upstream API, merges manual entries,
/// persists the catalog locally, and returns structured status + latency.
pub fn fetch_remote_models(
    protocol: ApiProtocol,
    base_url: String,
    api_key_override: Option<String>,
) -> FetchModelsResultDto {
    let explicit = api_key_override.map(Zeroizing::new);
    let endpoint = normalize_and_validate_endpoint(protocol, base_url);
    let (secret, should_persist) = {
        let state = state_mutex().lock().unwrap_or_else(|error| error.into_inner());
        (text_probe_secret(&state, &endpoint, explicit),
            state.protocol == protocol && state.base_url == endpoint.normalized_base_url)
    };
    let (status_code, latency_ms, result) = request_model_catalog(protocol, &endpoint, &secret);
    let result = result.and_then(|remote_models| {
        let fetched_count = remote_models.len() as u32;
        let (models, primary_model) = if should_persist {
            merge_and_persist_fetched_models(protocol, &endpoint.normalized_base_url, remote_models)?
        } else {
            let primary = remote_models[0].id.clone();
            (remote_models, primary)
        };
        Ok(model_catalog_success(status_code, latency_ms, fetched_count, models, primary_model))
    });
    match result {
        Ok(success) => success,
        Err(message) => {
            let current = load_provider_config();
            FetchModelsResultDto {
                ok: false,
                status_code,
                latency_ms,
                fetched_count: 0,
                models: current.models,
                primary_model: current.primary_model,
                message,
            }
        }
    }
}

fn request_model_catalog(
    protocol: ApiProtocol,
    endpoint: &EndpointValidationDto,
    secret: &str,
) -> (u16, u32, Result<Vec<ModelCatalogEntry>, String>) {
    if !endpoint.is_valid {
        return (0, 0, Err(endpoint.error_message.clone()));
    }
    if secret.is_empty() && !endpoint.is_loopback {
        return (0, 0, Err("请先填写 API 密钥后再获取模型列表".to_string()));
    }

    let Ok(client) = provider_http_client() else {
        return (0, 0, Err("无法初始化网络连接".to_string()));
    };
    let started = Instant::now();
    let req = apply_reqwest_auth_headers(
        client
            .get(&endpoint.models_endpoint)
            .header(ACCEPT, "application/json"),
        protocol,
        secret,
    );
    match block_on_http(send_json_request(
        req,
        MAX_RESPONSE_BYTES as usize,
        secret,
        "响应体积超出 2 MiB 限制",
    )) {
        Ok((status, json_result)) => {
            let result = json_result
                .map_err(|err| redact_secret(&format!("模型列表解析失败：{err}"), secret))
                .and_then(|json| {
                    let models = parse_models_response(protocol, &json);
                    if models.is_empty() {
                        Err("接口已连通，但未解析到可用模型（可在下方手动添加）".to_string())
                    } else {
                        Ok(models)
                    }
                });
            (status, elapsed_ms(started), result)
        }
        Err((status, summary, _)) => (status, elapsed_ms(started), Err(summary)),
    }
}

fn model_catalog_success(
    status_code: u16,
    latency_ms: u32,
    fetched_count: u32,
    models: Vec<ModelCatalogEntry>,
    primary_model: String,
) -> FetchModelsResultDto {
    FetchModelsResultDto {
        ok: true,
        status_code,
        latency_ms,
        fetched_count,
        models,
        primary_model,
        message: format!("已获取 {fetched_count} 个模型（{latency_ms} ms）"),
    }
}

/// Executes a live end-to-end connection & authentication test against the configured API.
pub fn test_provider_connection(
    protocol: ApiProtocol,
    base_url: String,
    primary_model: String,
    api_key_override: Option<String>,
) -> ConnectionTestResultDto {
    let explicit = api_key_override.map(Zeroizing::new);
    let endpoint = normalize_and_validate_endpoint(protocol, base_url);
    if !endpoint.is_valid {
        return ConnectionTestResultDto {
            ok: false,
            status_code: 0,
            latency_ms: 0,
            probed_endpoint: String::new(),
            message: "地址校验未通过".to_string(),
            detail: endpoint.error_message,
        };
    }

    let secret = {
        let state = state_mutex().lock().unwrap_or_else(|error| error.into_inner());
        text_probe_secret(&state, &endpoint, explicit)
    };
    if secret.is_empty() && !endpoint.is_loopback {
        return ConnectionTestResultDto {
            ok: false,
            status_code: 0,
            latency_ms: 0,
            probed_endpoint: endpoint.models_endpoint,
            message: "缺少 API 密钥".to_string(),
            detail: "请先输入并保存 API 密钥再进行连接测试".to_string(),
        };
    }

    let clean_model = sanitize_model_id(&primary_model);
    let client = match provider_http_client() {
        Ok(client) => client,
        Err(err) => {
            return ConnectionTestResultDto {
                ok: false,
                status_code: 0,
                latency_ms: 0,
                probed_endpoint: endpoint.models_endpoint,
                message: "网络连接初始化失败".to_string(),
                detail: err,
            };
        }
    };
    let started = Instant::now();

    // If a primary model is chosen, run a tiny 1-token chat probe so URL, protocol,
    // auth key, and primary model availability are all verified together.
    if !clean_model.is_empty() {
        let (target_url, payload) = match protocol {
            ApiProtocol::OpenAiCompatible => (
                endpoint.chat_endpoint.clone(),
                serde_json::json!({
                    "model": clean_model,
                    "messages": [{"role": "user", "content": "ping"}],
                    "max_tokens": 1,
                    "stream": false
                }),
            ),
            ApiProtocol::Anthropic => (
                endpoint.chat_endpoint.clone(),
                serde_json::json!({
                    "model": clean_model,
                    "messages": [{"role": "user", "content": "ping"}],
                    "max_tokens": 1
                }),
            ),
            ApiProtocol::Gemini => (
                endpoint.chat_endpoint.replace("{model}", &clean_model),
                serde_json::json!({
                    "contents": [{"parts": [{"text": "ping"}]}],
                    "generationConfig": {"maxOutputTokens": 1}
                }),
            ),
        };

        let req = apply_reqwest_auth_headers(
            client
                .post(&target_url)
                .header(ACCEPT, "application/json")
                .json(&payload),
            protocol,
            &secret,
        );

        let response = block_on_http(send_status_only(req, &secret));
        let latency_ms = elapsed_ms(started);

        return match response {
            Ok(status) => ConnectionTestResultDto {
                ok: true,
                status_code: status,
                latency_ms,
                probed_endpoint: target_url,
                message: format!("连接成功 · {latency_ms} ms"),
                detail: format!(
                    "{} 鉴权与主模型 {} 响应正常 (HTTP {status})",
                    protocol.display_name(),
                    clean_model
                ),
            },
            Err((status, summary, detail)) => ConnectionTestResultDto {
                ok: false,
                status_code: status,
                latency_ms,
                probed_endpoint: target_url,
                message: summary,
                detail,
            },
        };
    }

    // No primary model selected yet: verify endpoint & auth via GET models list.
    let req = apply_reqwest_auth_headers(
        client
            .get(&endpoint.models_endpoint)
            .header(ACCEPT, "application/json"),
        protocol,
        &secret,
    );

    let response = block_on_http(send_json_request(
        req,
        MAX_RESPONSE_BYTES as usize,
        &secret,
        "响应体积超出 2 MiB 限制",
    ));
    let latency_ms = elapsed_ms(started);

    match response {
        Ok((status, json_result)) => {
            let count_note = match json_result {
                Ok(json) => {
                    let parsed = parse_models_response(protocol, &json);
                    if parsed.is_empty() {
                        "网关与密钥验证通过".to_string()
                    } else {
                        format!("网关与密钥验证通过，检测到 {} 个可用模型", parsed.len())
                    }
                }
                Err(_) => "网关与密钥验证通过".to_string(),
            };
            ConnectionTestResultDto {
                ok: true,
                status_code: status,
                latency_ms,
                probed_endpoint: endpoint.models_endpoint,
                message: format!("连接成功 · {latency_ms} ms"),
                detail: format!("{count_note} (HTTP {status})"),
            }
        }
        Err((status, summary, detail)) => ConnectionTestResultDto {
            ok: false,
            status_code: status,
            latency_ms,
            probed_endpoint: endpoint.models_endpoint,
            message: summary,
            detail,
        },
    }
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn block_on_http<F: Future>(fut: F) -> F::Output
where
    F: Send,
    F::Output: Send,
{
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    let runtime = RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("luna-http")
            .enable_all()
            .build()
            .expect("tokio runtime for HTTP requests")
    });
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|scope| {
            scope
                .spawn(|| runtime.block_on(fut))
                .join()
                .expect("HTTP worker thread panicked")
        })
    } else {
        runtime.block_on(fut)
    }
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn provider_http_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, reqwest::Error>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .user_agent("Luna-Android/1.0")
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .dns_resolver(Arc::new(provider_endpoint::ProviderDns))
                .connect_timeout(Duration::from_secs(10))
                .read_timeout(Duration::from_secs(120))
                .timeout(Duration::from_secs(90))
                .build()
        })
        .as_ref()
        .map_err(|_| "无法初始化网络连接".to_string())
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn apply_reqwest_auth_headers(
    req: reqwest::RequestBuilder,
    protocol: ApiProtocol,
    secret: &str,
) -> reqwest::RequestBuilder {
    if secret.is_empty() {
        return req;
    }
    match protocol {
        ApiProtocol::OpenAiCompatible => {
            let header = Zeroizing::new(format!("Bearer {secret}"));
            req.header(reqwest::header::AUTHORIZATION, header.as_str())
        }
        ApiProtocol::Anthropic => req
            .header("x-api-key", secret)
            .header("anthropic-version", "2023-06-01"),
        // Send Gemini API key via header rather than URL query to avoid proxy/log leaks.
        ApiProtocol::Gemini => req.header("x-goog-api-key", secret),
    }
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) async fn read_bounded_bytes(
    resp: &mut reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if resp.content_length().is_some_and(|len| len > max_bytes as u64) {
        return Err("size_limit".to_string());
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("读取响应流失败: {e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err("size_limit".to_string());
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) async fn read_bounded_json_response(
    mut resp: reqwest::Response,
    max_bytes: usize,
    too_large_msg: &str,
) -> Result<Value, String> {
    let buf = read_bounded_bytes(&mut resp, max_bytes)
        .await
        .map_err(|err| {
            if err == "size_limit" {
                too_large_msg.to_string()
            } else {
                err
            }
        })?;
    serde_json::from_slice::<Value>(&buf).map_err(|e| format!("非有效 JSON 响应: {e}"))
}

async fn send_status_only(
    req: reqwest::RequestBuilder,
    secret: &str,
) -> Result<u16, (u16, String, String)> {
    let resp = req
        .send()
        .await
        .map_err(|err| classify_reqwest_error(err, secret))?;
    let status = resp.status();
    if status.is_success() {
        Ok(status.as_u16())
    } else {
        Err(read_error_status_response(resp, secret).await)
    }
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) async fn send_json_request(
    req: reqwest::RequestBuilder,
    max_json_bytes: usize,
    secret: &str,
    too_large_msg: &str,
) -> Result<(u16, Result<Value, String>), (u16, String, String)> {
    let resp = req
        .send()
        .await
        .map_err(|err| classify_reqwest_error(err, secret))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(read_error_status_response(resp, secret).await);
    }
    let json = read_bounded_json_response(resp, max_json_bytes, too_large_msg).await;
    Ok((status.as_u16(), json))
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) async fn read_error_status_response(
    mut resp: reqwest::Response,
    secret: &str,
) -> (u16, String, String) {
    let code = resp.status().as_u16();
    let html = is_html_content_type(
        resp.headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
    );
    let body = read_bounded_bytes(&mut resp, MAX_ERROR_RESPONSE_BYTES as usize).await;
    let raw = match &body {
        Ok(bytes) => String::from_utf8_lossy(bytes),
        Err(_) => "".into(),
    };
    let (summary, detail) = upstream_status_message(code, &raw, secret, html);
    (code, summary, detail)
}

fn parse_models_response(protocol: ApiProtocol, root: &Value) -> Vec<ModelCatalogEntry> {
    let mut by_id: BTreeMap<String, ModelCatalogEntry> = BTreeMap::new();

    let items: Option<&Vec<Value>> = match protocol {
        ApiProtocol::Gemini => root
            .get("models")
            .and_then(Value::as_array)
            .or_else(|| root.get("data").and_then(Value::as_array)),
        ApiProtocol::OpenAiCompatible | ApiProtocol::Anthropic => root
            .get("data")
            .and_then(Value::as_array)
            .or_else(|| root.get("models").and_then(Value::as_array))
            .or_else(|| root.as_array()),
    };

    if let Some(list) = items {
        for item in list {
            let raw_id = match item {
                Value::String(s) => s.as_str(),
                Value::Object(map) => {
                    let candidate = match protocol {
                        ApiProtocol::Gemini => map
                            .get("name")
                            .or_else(|| map.get("id"))
                            .and_then(Value::as_str),
                        ApiProtocol::OpenAiCompatible | ApiProtocol::Anthropic => map
                            .get("id")
                            .or_else(|| map.get("name"))
                            .and_then(Value::as_str),
                    };
                    match candidate {
                        Some(s) => s,
                        None => continue,
                    }
                }
                _ => continue,
            };

            let stripped_id = if protocol == ApiProtocol::Gemini {
                raw_id.strip_prefix("models/").unwrap_or(raw_id)
            } else {
                raw_id
            };
            let clean_id = sanitize_model_id(stripped_id);
            if clean_id.is_empty() {
                continue;
            }

            let display_name = item
                .get("displayName")
                .or_else(|| item.get("display_name"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&clean_id)
                .to_string();

            let owned_by = item
                .get("owned_by")
                .or_else(|| item.get("owner"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(protocol.display_name())
                .to_string();

            by_id.entry(clean_id.clone()).or_insert(ModelCatalogEntry {
                id: clean_id,
                display_name,
                owned_by,
                is_manual: false,
            });

            if by_id.len() >= MAX_MODELS_CATALOG {
                break;
            }
        }
    }

    by_id.into_values().collect()
}

fn merge_and_persist_fetched_models(
    protocol: ApiProtocol,
    normalized_base_url: &str,
    remote_models: Vec<ModelCatalogEntry>,
) -> Result<(Vec<ModelCatalogEntry>, String), String> {
    update_state(|guard| {
    if guard.protocol != protocol || guard.base_url != normalized_base_url {
        return Err("API 配置已更改，请重新获取模型列表".to_string());
    }

    // Preserve user's manually added models alongside freshly fetched ones.
    let manual_models: Vec<ModelCatalogEntry> = guard
        .models
        .iter()
        .filter(|m| m.is_manual)
        .cloned()
        .collect();

    let mut combined = Vec::with_capacity(manual_models.len() + remote_models.len());
    for m in manual_models {
        if !remote_models.iter().any(|r| r.id == m.id) {
            combined.push(m);
        }
    }
    combined.extend(remote_models);
    combined.truncate(MAX_MODELS_CATALOG);

    guard.models = combined;
    if guard.primary_model.is_empty() {
        if let Some(first) = guard.models.first() {
            guard.primary_model = first.id.clone();
        }
    }

    Ok((guard.models.clone(), guard.primary_model.clone()))
    })
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn classify_reqwest_error(err: reqwest::Error, secret: &str) -> (u16, String, String) {
    let raw_msg = redact_secret(&err.to_string(), secret);
    let lower = raw_msg.to_ascii_lowercase();
    let summary = if let Some(message) = provider_endpoint::dns_error_message(&err) {
        message
    } else if err.is_timeout() || lower.contains("timed out") || lower.contains("timeout") {
        "连接超时，请检查网络或代理"
    } else if lower.contains("tls")
        || lower.contains("certificate")
        || lower.contains("rustls")
        || lower.contains("webpki")
    {
        "TLS 证书校验失败，请确认服务端证书有效"
    } else if lower.contains("dns") || lower.contains("resolve") {
        "无法解析 API 域名，请检查网络和代理 DNS"
    } else {
        "网络连接失败"
    };
    (0, summary.to_string(), raw_msg)
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn upstream_status_message(
    code: u16,
    body_snippet: &str,
    secret: &str,
    html: bool,
) -> (String, String) {
    let message = extract_upstream_error_message(body_snippet, html);
    let safe_snippet = truncate_chars(&redact_secret(&message, secret), 180);
    let summary = match code {
        301 | 302 | 307 | 308 => format!("拒绝重定向 (HTTP {code})"),
        400 => format!("请求参数或协议不匹配 (HTTP {code})"),
        401 => "鉴权失败：API 密钥无效 (HTTP 401)".to_string(),
        403 => "拒绝访问：权限不足或地区受限 (HTTP 403)".to_string(),
        404 => "接口或模型不存在 (HTTP 404)".to_string(),
        429 => "触发限流或配额不足 (HTTP 429)".to_string(),
        500..=599 => format!("上游服务暂时异常 (HTTP {code})"),
        _ => format!("请求失败 (HTTP {code})"),
    };
    let detail = if safe_snippet.is_empty() {
        match code {
            301 | 302 | 307 | 308 => {
                "出于密钥安全未自动跟随重定向，请核对最终的 HTTPS 地址".to_string()
            }
            401 => "请检查 API 密钥是否粘贴完整或已过期".to_string(),
            404 => "请检查 API 地址路径（如是否需要 /v1）或所选主模型 ID".to_string(),
            _ => format!("上游返回状态码 HTTP {code}"),
        }
    } else {
        safe_snippet
    };
    (summary, detail)
}

pub(crate) fn is_html_content_type(content_type: Option<&str>) -> bool {
    content_type
        .and_then(|value| value.split(';').next())
        .is_some_and(|mime| {
            let mime = mime.trim();
            mime.eq_ignore_ascii_case("text/html")
                || mime.eq_ignore_ascii_case("application/xhtml+xml")
        })
}

fn extract_upstream_error_message(raw: &str, html: bool) -> std::borrow::Cow<'_, str> {
    let trimmed = raw.trim().trim_start_matches('\u{feff}').trim_start();
    let structured = serde_json::from_str::<Value>(trimmed).ok();
    let message = structured
        .as_ref()
        .and_then(|json| {
            json.get("error")
                .and_then(|error| error.get("message").or(Some(error)))
                .and_then(Value::as_str)
                .or_else(|| json.get("message").and_then(Value::as_str))
                .or_else(|| json.get("detail").and_then(Value::as_str))
                .or_else(|| json.as_str())
        })
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let candidate = message.unwrap_or(trimmed);
    if candidate.contains('<') {
        let lower = candidate.to_ascii_lowercase();
        let html_tags = lower.split('<').skip(1).any(|suffix| {
            let suffix = suffix.strip_prefix('/').unwrap_or(suffix);
            let end = suffix.find(|ch: char| ch.is_ascii_whitespace() || matches!(ch, '>' | '/'));
            matches!(
                &suffix[..end.unwrap_or(suffix.len())],
                "!doctype" | "html" | "head" | "body" | "title" | "meta" | "script"
                    | "style" | "h1" | "h2" | "p" | "div" | "pre" | "span" | "a" | "br"
            ) || suffix.starts_with("!--")
        });
        if html || html_tags {
            return html_error_heading(candidate, &lower, "<title", "</title>")
                .or_else(|| html_error_heading(candidate, &lower, "<h1", "</h1>"))
                .unwrap_or_default()
                .into();
        }
    }
    match message {
        Some(content) => content.to_owned().into(),
        None => trimmed.into(),
    }
}

fn html_error_heading(raw: &str, lower: &str, open: &str, close: &str) -> Option<String> {
    let after_tag_name = lower.match_indices(open).find_map(|(index, tag)| {
        let after = index + tag.len();
        let next = *lower.as_bytes().get(after)?;
        (next == b'>' || next.is_ascii_whitespace()).then_some(after)
    })?;
    let start = after_tag_name + lower[after_tag_name..].find('>')? + 1;
    let end = start + lower[start..].find(close)?;
    let heading = decode_xml_entities(&raw[start..end]);
    if heading.contains(['<', '>']) {
        return None;
    }
    let heading = heading.split_whitespace().collect::<Vec<_>>().join(" ");
    (!heading.is_empty()).then_some(heading)
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn redact_secret(input: &str, secret: &str) -> String {
    if secret.is_empty() || !input.contains(secret) {
        return input.to_string();
    }
    input.replace(secret, "[REDACTED]")
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn elapsed_ms(started: Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn sanitize_model_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.len() <= MAX_MODEL_ID_BYTES {
        return trimmed.to_string();
    }
    let mut end = MAX_MODEL_ID_BYTES;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    trimmed[..end].to_string()
}

fn normalize_catalog_entries(models: Vec<ModelCatalogEntry>) -> Vec<ModelCatalogEntry> {
    let mut seen = BTreeMap::new();
    let mut out = Vec::new();
    for entry in models {
        let id = sanitize_model_id(&entry.id);
        if id.is_empty() || seen.contains_key(&id) {
            continue;
        }
        seen.insert(id.clone(), ());
        let display_name = if entry.display_name.trim().is_empty() {
            id.clone()
        } else {
            truncate_chars(entry.display_name.trim(), 96)
        };
        let owned_by = truncate_chars(entry.owned_by.trim(), 48);
        out.push(ModelCatalogEntry {
            id,
            display_name,
            owned_by,
            is_manual: entry.is_manual,
        });
        if out.len() >= MAX_MODELS_CATALOG {
            break;
        }
    }
    out
}

fn migrate_appearance_swatches(appearance: &mut AppearanceConfigDto) {
    // Only legacy configurations used aliases for particular swatches. New
    // custom colors may exactly equal one of the retired ARGB values.
    if appearance.preset_id == APPEARANCE_COLOR_CONFIG_ID {
        return;
    }

    fn background(color: u32) -> u32 {
        match color {
            0xFF12141A | 0xFF0C1018 => 0xFFF4EBDD,
            0xFF0C182B => 0xFF070F1E,
            0xFF16102B => 0xFF110C20,
            0xFF1E0F18 => 0xFF170D18,
            0xFF0D1F1D => 0xFF071714,
            _ => color,
        }
    }

    // Individual swatch selections also use the `custom` preset id.
    appearance.chat_bg_color = background(appearance.chat_bg_color);
    appearance.settings_bg_color = background(appearance.settings_bg_color);
    appearance.user_bubble_color = match appearance.user_bubble_color {
        0xFF470125 => 0xFF652553,
        0xFF8E2058 => 0xFF793043,
        0xFF1D5696 => 0xFF22518D,
        0xFF553294 => 0xFF57388B,
        0xFF14665B => 0xFF185C54,
        0xFF2F333C => 0xFF3B506E,
        color => color,
    };
    appearance.ai_bubble_color = match appearance.ai_bubble_color {
        // Beta 1 used Cocoa both for OLED Sakura and for the first swatch.
        0xFF381D1A if appearance.preset_id == "oled_sakura" => 0xFF353F54,
        0xFF381D1A => 0xFF254452,
        0xFF23262E => 0xFF353F54,
        0xFF1A2B42 => 0xFF263B5A,
        0xFF28203B => 0xFF3A3058,
        0xFF1A2F2C => 0xFF264239,
        0xFF332724 => 0xFF49324D,
        color => color,
    };
    appearance.preset_id = default_preset_id();
}

fn sanitize_persisted_state(state: &mut PersistedState) {
    migrate_appearance_swatches(&mut state.appearance);
    for immersive in state.immersive_by_card.values_mut() {
        if matches!(
            immersive.custom_prompt.as_str(),
            LEGACY_IMMERSIVE_PROMPT
                | PREVIOUS_IMMERSIVE_PROMPT
                | BETA_4_IMMERSIVE_PROMPT
                | BETA_4_REFRESH_IMMERSIVE_PROMPT
        ) {
            immersive.custom_prompt = default_immersive_prompt();
        }
    }
    if state.base_url.trim().is_empty() {
        state.base_url = state.protocol.default_base_url().to_string();
    }
    state.primary_model = sanitize_model_id(&state.primary_model);
    state.models = normalize_catalog_entries(std::mem::take(&mut state.models));
    state.context_length = state
        .context_length
        .clamp(MIN_CONTEXT_LENGTH, MAX_CONTEXT_LENGTH);
    state.context_threshold = if state.context_threshold == 0 {
        default_threshold_for(state.context_length)
    } else {
        state.context_threshold.clamp(1_024, state.context_length)
    };
    ensure_character_cards_locked(state);
    sync_legacy_persona_locked(state);
    if state.image_provider.base_url.trim().is_empty() {
        state.image_provider.base_url = state
            .image_provider
            .protocol
            .default_base_url()
            .to_string();
    }
    state.image_provider.primary_model = sanitize_model_id(&state.image_provider.primary_model);
    state.image_provider.models =
        normalize_catalog_entries(std::mem::take(&mut state.image_provider.models));
}

fn update_state<T>(edit: impl FnOnce(&mut PersistedState) -> Result<T, String>) -> Result<T, String> {
    let _writer = STATE_WRITES.lock().unwrap_or_else(|error| error.into_inner());
    let mut draft = state_mutex().lock().unwrap_or_else(|error| error.into_inner()).clone();
    let result = edit(&mut draft)?;
    if let Some(dir) = storage_dir_clone() {
        let bytes = serde_json::to_vec_pretty(&draft)
            .map_err(|error| format!("无法编码配置：{error}"))?;
        atomic_file::replace(&dir.join(STATE_FILE_NAME), &bytes)
            .map_err(|error| format!("无法保存配置：{error}"))?;
    }
    *state_mutex().lock().unwrap_or_else(|error| error.into_inner()) = draft;
    Ok(result)
}

#[cfg(test)]
pub(crate) static STATE_TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_swatches_migrate_from_saved_colors() {
        let fresh: PersistedState = serde_json::from_str(r#"{"appearance":{}}"#).unwrap();
        assert_eq!(fresh.appearance, AppearanceConfigDto::default());
        assert_eq!(fresh.appearance.preset_id, APPEARANCE_COLOR_CONFIG_ID);
        assert_eq!(fresh.appearance.chat_bg_color, 0xFF0D0C0B);
        assert_eq!(fresh.appearance.settings_bg_color, 0xFF0D0C0B);
        assert_eq!(fresh.appearance.user_bubble_color, 0xFF57388B);
        assert_eq!(fresh.appearance.ai_bubble_color, 0xFF2C2C30);

        let cases: &[(&str, [u32; 4], [u32; 4])] = &[
            (
                "oled_sakura",
                [0xFF000000, 0xFF000000, 0xFF470125, 0xFF381D1A],
                [0xFF000000, 0xFF000000, 0xFF652553, 0xFF353F54],
            ),
            (
                "oled_sakura",
                [0xFF000000, 0xFF000000, 0xFF470125, 0xFF23262E],
                [0xFF000000, 0xFF000000, 0xFF652553, 0xFF353F54],
            ),
            (
                "graphite_silver",
                [0xFF000000, 0xFF000000, 0xFF2F333C, 0xFF23262E],
                [0xFF000000, 0xFF000000, 0xFF3B506E, 0xFF353F54],
            ),
            (
                "midnight_ocean",
                [0xFF0C182B, 0xFF0C182B, 0xFF1D5696, 0xFF1A2B42],
                [0xFF070F1E, 0xFF070F1E, 0xFF22518D, 0xFF263B5A],
            ),
            (
                "violet_dusk",
                [0xFF16102B, 0xFF16102B, 0xFF553294, 0xFF28203B],
                [0xFF110C20, 0xFF110C20, 0xFF57388B, 0xFF3A3058],
            ),
            (
                "warm_cocoa",
                [0xFF1E0F18, 0xFF1E0F18, 0xFF8E2058, 0xFF332724],
                [0xFF170D18, 0xFF170D18, 0xFF793043, 0xFF49324D],
            ),
            (
                "custom",
                [0xFF0C182B, 0xFF0D1F1D, 0xFF1D5696, 0xFF381D1A],
                [0xFF070F1E, 0xFF071714, 0xFF22518D, 0xFF254452],
            ),
            (
                "custom",
                [0xFF12141A, 0xFF12141A, 0xFF14665B, 0xFF1A2F2C],
                [0xFFF4EBDD, 0xFFF4EBDD, 0xFF185C54, 0xFF264239],
            ),
            (
                "custom",
                [0xFF0C1018, 0xFF070F1E, 0xFF652553, 0xFF353F54],
                [0xFFF4EBDD, 0xFF070F1E, 0xFF652553, 0xFF353F54],
            ),
            (
                "custom",
                [0x800C182B, 0xFF081523, 0xFF381D1A, 0xFF23262F],
                [0x800C182B, 0xFF081523, 0xFF381D1A, 0xFF23262F],
            ),
            (
                "midnight_ocean",
                [0xFF070F1E, 0xFF071714, 0xFF22518D, 0xFF263B5A],
                [0xFF070F1E, 0xFF071714, 0xFF22518D, 0xFF263B5A],
            ),
            (
                APPEARANCE_COLOR_CONFIG_ID,
                [0xFF12141A, 0xFF0D1F1D, 0xFF553294, 0xFF28203B],
                [0xFF12141A, 0xFF0D1F1D, 0xFF553294, 0xFF28203B],
            ),
        ];
        for &(preset_id, [chat, settings, user, ai], expected) in cases {
            let mut state: PersistedState = serde_json::from_value(serde_json::json!({
                "appearance": {
                    "preset_id": preset_id,
                    "accent_color": 0xFFC1B3DEu32,
                    "chat_bg_color": chat,
                    "chat_bg_image_path": "wallpapers/chat.png",
                    "settings_bg_color": settings,
                    "settings_bg_image_path": "wallpapers/settings.png",
                    "user_bubble_color": user,
                    "ai_bubble_color": ai,
                }
            }))
            .unwrap();
            let expected = AppearanceConfigDto {
                preset_id: default_preset_id(),
                chat_bg_color: expected[0],
                settings_bg_color: expected[1],
                user_bubble_color: expected[2],
                ai_bubble_color: expected[3],
                ..state.appearance.clone()
            };

            sanitize_persisted_state(&mut state);
            assert_eq!(state.appearance, expected, "{preset_id}: {ai:#010X}");

            let saved = serde_json::to_vec(&state).unwrap();
            let mut reloaded: PersistedState = serde_json::from_slice(&saved).unwrap();
            sanitize_persisted_state(&mut reloaded);
            assert_eq!(reloaded.appearance, expected, "{preset_id}: {ai:#010X}");
        }
    }

    #[test]
    fn immersive_defaults_fill_missing_config_and_preserve_saved_values() {
        let fresh = active_immersive_config_locked(&PersistedState::default());
        assert_eq!((fresh.enabled, fresh.char_delay_ms), (true, 500));

        for (json, expected) in [
            (r#"{}"#, (true, 500)),
            (r#"{"immersive_by_card":{"luna_default":{}}}"#, (true, 500)),
            (
                r#"{"immersive_by_card":{"luna_default":{"enabled":false}}}"#,
                (false, 500),
            ),
            (
                r#"{"immersive_by_card":{"luna_default":{"char_delay_ms":250}}}"#,
                (true, 250),
            ),
            (
                r#"{"immersive_by_card":{"luna_default":{"enabled":false,"char_delay_ms":250}}}"#,
                (false, 250),
            ),
        ] {
            let mut state = serde_json::from_str(json).unwrap();
            sanitize_persisted_state(&mut state);
            let config = active_immersive_config_locked(&state);
            assert_eq!((config.enabled, config.char_delay_ms), expected, "{json}");
        }
    }

    #[test]
    fn immersive_prompt_migrates_factory_defaults_and_preserves_role_edits() {
        let card = CharacterCardDto {
            chat_style: "擅长把一件事讲得细致".into(),
            ..CharacterCardDto::default()
        };
        for (stored, expected) in [
            (LEGACY_IMMERSIVE_PROMPT, DEFAULT_IMMERSIVE_PROMPT),
            (PREVIOUS_IMMERSIVE_PROMPT, DEFAULT_IMMERSIVE_PROMPT),
            (BETA_4_IMMERSIVE_PROMPT, DEFAULT_IMMERSIVE_PROMPT),
            (BETA_4_REFRESH_IMMERSIVE_PROMPT, DEFAULT_IMMERSIVE_PROMPT),
            (DEFAULT_IMMERSIVE_PROMPT, DEFAULT_IMMERSIVE_PROMPT),
            ("收尾时不写旁白", "收尾时不写旁白"),
            ("", ""),
        ] {
            let mut state = PersistedState::default();
            state.immersive_by_card.insert(
                card.id.clone(),
                ImmersiveModeConfigDto {
                    custom_prompt: stored.into(),
                    char_delay_ms: 500,
                    ..ImmersiveModeConfigDto::default()
                },
            );
            sanitize_persisted_state(&mut state);
            let migrated = immersive_for_card(&state, &card);
            assert_eq!(migrated.custom_prompt, expected);
            assert_eq!(migrated.char_delay_ms, 500);
            let compiled = compile_character_system_prompt(&card, Some(&migrated));
            assert!(compiled.contains(&card.chat_style));
            assert!(compiled.contains(expected));
            assert_eq!(compiled.contains(DEFAULT_IMMERSIVE_PROMPT), expected == DEFAULT_IMMERSIVE_PROMPT);
        }
    }

    #[test]
    fn provider_endpoint_blocks_internal_targets_and_keeps_loopback_dev_support() {
        let protocol = ApiProtocol::OpenAiCompatible;
        for url in ["https://metadata.google.internal", "https://169.254.169.254/v1", "https://192.168.0.4/v1", "https://[::ffff:a00:1]/v1"] {
            assert!(!normalize_and_validate_endpoint(protocol, url.into()).is_valid, "{url}");
        }
        for url in ["http://127.0.0.1:8080/v1", "http://[::1]:8080/v1", "http://localhost:8080/v1"] {
            assert!(normalize_and_validate_endpoint(protocol, url.into()).is_loopback, "{url}");
        }
    }

    #[test]
    fn failed_config_commit_leaves_the_previous_state_readable() {
        let _test = STATE_TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let root = std::env::temp_dir().join(format!("luna-failed-config-{}", std::process::id()));
        let folder = root.join(CONFIG_SUBDIR);
        fs::create_dir_all(&folder).unwrap();
        let previous_dir = storage_dir_clone();
        let before = state_mutex().lock().unwrap().clone();
        init_storage(root.to_string_lossy().into_owned()).unwrap();
        let target = folder.join(STATE_FILE_NAME);
        fs::create_dir(&target).unwrap();
        let visible = load_app_settings();
        let edited = AppSettingsDto { haptics_enabled: !visible.haptics_enabled, ..visible.clone() };
        assert!(save_app_settings(edited).is_err());
        assert_eq!(load_app_settings(), visible);
        *STORAGE_DIR.lock().unwrap() = previous_dir;
        *state_mutex().lock().unwrap() = before;
        fs::remove_dir(target).unwrap();
        fs::remove_dir(folder).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn endpoint_validation_enforces_https_and_rejects_embedded_credentials() {
        let insecure = normalize_and_validate_endpoint(
            ApiProtocol::OpenAiCompatible,
            "http://api.example.com/v1".to_string(),
        );
        assert!(!insecure.is_valid);

        let embedded = normalize_and_validate_endpoint(
            ApiProtocol::OpenAiCompatible,
            "https://user:secret@api.example.com/v1".to_string(),
        );
        assert!(!embedded.is_valid);

        let query = normalize_and_validate_endpoint(
            ApiProtocol::Gemini,
            "https://generativelanguage.googleapis.com/v1beta?key=abc".to_string(),
        );
        assert!(!query.is_valid);

        let loopback = normalize_and_validate_endpoint(
            ApiProtocol::OpenAiCompatible,
            "http://127.0.0.1:11434/v1/".to_string(),
        );
        assert!(loopback.is_valid);
        assert!(loopback.is_loopback);
        assert_eq!(loopback.normalized_base_url, "http://127.0.0.1:11434/v1");
        assert_eq!(loopback.models_endpoint, "http://127.0.0.1:11434/v1/models");
        assert_eq!(
            loopback.chat_endpoint,
            "http://127.0.0.1:11434/v1/chat/completions"
        );
    }

    #[test]
    fn endpoint_normalization_strips_leaf_paths_across_protocols() {
        let oai = normalize_and_validate_endpoint(
            ApiProtocol::OpenAiCompatible,
            "https://openrouter.ai/api/v1/chat/completions".to_string(),
        );
        assert!(oai.is_valid);
        assert_eq!(oai.normalized_base_url, "https://openrouter.ai/api/v1");
        assert_eq!(oai.models_endpoint, "https://openrouter.ai/api/v1/models");

        let ant = normalize_and_validate_endpoint(
            ApiProtocol::Anthropic,
            "https://api.anthropic.com".to_string(),
        );
        assert!(ant.is_valid);
        assert_eq!(ant.models_endpoint, "https://api.anthropic.com/v1/models");
        assert_eq!(ant.chat_endpoint, "https://api.anthropic.com/v1/messages");

        let gem = normalize_and_validate_endpoint(
            ApiProtocol::Gemini,
            "https://generativelanguage.googleapis.com/v1beta/models".to_string(),
        );
        assert!(gem.is_valid);
        assert_eq!(
            gem.models_endpoint,
            "https://generativelanguage.googleapis.com/v1beta/models"
        );
    }

    #[test]
    fn stored_credentials_are_limited_to_their_origin() {
        let _lock = STATE_TEST_LOCK.lock().unwrap();
        let mut state = PersistedState::default();
        state.base_url = "https://text.example/v1".into();
        state.image_provider.base_url = "https://image.example/v1".into();
        let previous_text = std::mem::take(&mut *api_key_mutex().lock().unwrap());
        let previous_image = std::mem::take(&mut *image_api_key_mutex().lock().unwrap());
        set_runtime_api_key("text-fixture-key".into());

        assert!(image_secret_for(&state, &state.image_provider.base_url, None).is_empty());
        assert!(image_secret_for(&state, "https://text.example:8443/v1", None).is_empty());
        assert_eq!(*image_secret_for(&state, "https://text.example:443/images", None), "text-fixture-key");
        let draft = normalize_and_validate_endpoint(ApiProtocol::OpenAiCompatible, "https://image.example/v1".into());
        assert!(text_probe_secret(&state, &draft, None).is_empty());
        assert_eq!(*text_probe_secret(&state, &draft, Some(Zeroizing::new(" draft-fixture-key ".into()))), "draft-fixture-key");

        set_runtime_image_api_key("image-fixture-key".into());
        assert!(image_secret_for(&state, "https://other.example/v1", None).is_empty());
        assert_eq!(*image_secret_for(&state, &state.image_provider.base_url, None), "image-fixture-key");
        *api_key_mutex().lock().unwrap() = previous_text;
        *image_api_key_mutex().lock().unwrap() = previous_image;
    }

    #[test]
    fn an_old_catalog_cannot_restore_an_old_endpoint() {
        let _lock = STATE_TEST_LOCK.lock().unwrap();
        let before = load_provider_config();
        let attempted = merge_and_persist_fetched_models(
            before.protocol, "https://stale.example/v1", Vec::new(),
        );
        assert!(attempted.is_err());
        assert_eq!(load_provider_config(), before);
    }

    #[test]
    fn image_model_lookup_keeps_text_provider_settings() {
        use std::io::{BufRead, Write};
        use std::net::TcpListener;

        let _lock = STATE_TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let before = load_provider_config();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut request = std::io::BufReader::new(&stream);
            let mut line = String::new();
            request.read_line(&mut line).unwrap();
            assert!(line.starts_with("GET /v1/models HTTP/"));
            let mut used_image_key = false;
            loop {
                line.clear();
                if request.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                used_image_key |= line.eq_ignore_ascii_case("Authorization: Bearer image-provider-test\r\n");
            }
            assert!(used_image_key);
            let body = r#"{"data":[{"id":"image-model"}]}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len(),
            )
            .unwrap();
        });

        let result = fetch_image_models(
            ImageApiProtocol::OpenAiImages,
            format!("http://{address}/v1/images/generations"),
            Some("image-provider-test".to_string()),
        );
        assert!(result.ok, "{}", result.message);
        server.join().unwrap();
        assert_eq!(result.models[0].id, "image-model");
        let after = load_provider_config();
        assert_eq!(after.base_url, before.base_url);
        assert_eq!(after.protocol, before.protocol);
        assert_eq!(after.models, before.models);
    }

    fn serve_once_raw(response_head_and_body: Vec<u8>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req = [0u8; 1024];
                let _ = stream.read(&mut req);
                let _ = stream.write_all(&response_head_and_body);
                let _ = stream.flush();
            }
        });
        format!("http://{addr}/")
    }

    #[test]
    fn bounded_json_rejects_a_valid_prefix_when_the_body_exceeds_the_limit() {
        let mut body = String::from("{}");
        body.push_str(&" ".repeat(MAX_RESPONSE_BYTES as usize - body.len()));
        let url_ok = serve_once_raw(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .into_bytes(),
        );
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let (_, json_ok) = block_on_http(send_json_request(
            client.get(&url_ok),
            MAX_RESPONSE_BYTES as usize,
            "",
            "响应体积超出 2 MiB 限制",
        ))
        .unwrap();
        assert_eq!(json_ok.unwrap(), serde_json::json!({}));

        body.push(' ');
        let url_too_big = serve_once_raw(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .into_bytes(),
        );
        let (_, json_err) = block_on_http(send_json_request(
            client.get(&url_too_big),
            MAX_RESPONSE_BYTES as usize,
            "",
            "响应体积超出 2 MiB 限制",
        ))
        .unwrap();
        assert!(json_err.unwrap_err().contains("2 MiB"));
    }

    #[test]
    fn secret_masking_and_redaction_never_leak_key() {
        assert_eq!(mask_secret_preview_internal("short"), "••••••••");
        assert_eq!(
            mask_secret_preview_internal("sk-proj-1234567890abcd"),
            "sk-p••••••abcd"
        );
        assert_eq!(
            mask_secret_preview_internal("sk-ant-api03-abcdef9999"),
            "sk-ant-••••••9999"
        );
        let redacted = redact_secret(
            "Upstream rejected token sk-secret-1234567890",
            "sk-secret-1234567890",
        );
        assert!(!redacted.contains("sk-secret-1234567890"));
        assert!(redacted.contains("[REDACTED]"));
        let key = "synthetic-token-with-long-suffix-12345";
        let raw = serde_json::json!({"error":{"message":format!("{}{key}", "界".repeat(164))}}).to_string();
        let (_, safe) = upstream_status_message(401, &raw, key, false);
        assert!(safe.ends_with("[REDACTED]"));
        let url_401 = serve_once_raw(
            format!(
                "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                raw.len(),
                raw
            )
            .into_bytes(),
        );
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let (_, _, native_detail) = block_on_http(send_status_only(client.get(&url_401), key)).unwrap_err();
        assert_eq!(native_detail, safe);
    }

    #[test]
    fn formats_html_errors_as_safe_headings_or_status_advice() {
        let (summary, detail) = upstream_status_message(
            404,
            "\u{feff}<!DOCTYPE HTML><HTML><HEAD><TITLE data-kind='error'>Missing &amp; \n  unavailable fake-key</TITLE><meta",
            "fake-key",
            false,
        );
        assert!(summary.contains("HTTP 404"));
        assert_eq!(detail, "Missing & unavailable [REDACTED]");

        let (_, detail) = upstream_status_message(404, "<body><title>unfinished", "", false);
        assert!(detail.contains("API 地址"));
        let (_, detail) = upstream_status_message(
            502,
            "<script>privateMarkup()</script><h1 class='error'>Bad gateway</h1>",
            "",
            true,
        );
        assert_eq!(detail, "Bad gateway");
        assert_eq!(
            upstream_status_message(502, "<frag", "", true).1,
            "上游返回状态码 HTTP 502"
        );
    }

    #[test]
    fn formats_structured_and_plain_provider_errors() {
        assert_eq!(
            upstream_status_message(
                400,
                r#"{"error":{"message":"unsupported reasoning_effort"}}"#,
                "",
                false,
            ).1,
            "unsupported reasoning_effort"
        );
        assert_eq!(
            upstream_status_message(422, r#"{"detail":"Model unavailable"}"#, "", false).1,
            "Model unavailable"
        );
        assert_eq!(
            upstream_status_message(429, "  Rate limited.  ", "", false).1,
            "Rate limited."
        );
    }

    #[test]
    fn parses_openai_anthropic_and_gemini_model_catalogs() {
        let oai_json = serde_json::json!({
            "data": [
                {"id": "gpt-4.1", "owned_by": "openai"},
                {"id": "gpt-4.1", "owned_by": "openai"},
                {"id": "o3-mini", "owned_by": "openai"}
            ]
        });
        let oai_models = parse_models_response(ApiProtocol::OpenAiCompatible, &oai_json);
        assert_eq!(oai_models.len(), 2);
        assert_eq!(oai_models[0].id, "gpt-4.1");
        assert_eq!(oai_models[1].id, "o3-mini");

        let gem_json = serde_json::json!({
            "models": [
                {"name": "models/gemini-2.5-pro", "displayName": "Gemini 2.5 Pro"},
                {"name": "models/gemini-2.5-flash", "displayName": "Gemini 2.5 Flash"}
            ]
        });
        let gem_models = parse_models_response(ApiProtocol::Gemini, &gem_json);
        assert_eq!(gem_models.len(), 2);
        assert_eq!(gem_models[0].id, "gemini-2.5-flash");
        assert_eq!(gem_models[1].id, "gemini-2.5-pro");
        assert_eq!(gem_models[1].display_name, "Gemini 2.5 Pro");
    }

    #[test]
    fn persisted_state_never_writes_api_key_to_disk() {
        let _lock = STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let temp_dir = std::env::temp_dir().join(format!(
            "luna_provider_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();

        init_storage(temp_dir.to_string_lossy().to_string()).unwrap();
        let secret = "sk-super-secret-value-9876".to_string();
        set_runtime_api_key(secret.clone());
        assert_eq!(load_provider_config().api_key_preview, "sk-s••••••9876");
        assert!(!clone_text_key().is_empty());

        let saved = save_provider_config(
            ApiProtocol::Anthropic,
            "https://api.anthropic.com/v1".to_string(),
            "claude-sonnet-4-20250514".to_string(),
            vec![ModelCatalogEntry {
                id: "claude-sonnet-4-20250514".to_string(),
                display_name: "Claude Sonnet 4".to_string(),
                owned_by: "Anthropic".to_string(),
                is_manual: false,
            }],
            524_288,
            0, // 0 triggers automatic 80% default threshold
            ReasoningEffort::High,
        )
        .unwrap();
        assert_eq!(saved.protocol, ApiProtocol::Anthropic);
        assert_eq!(saved.primary_model, "claude-sonnet-4-20250514");
        assert_eq!(saved.context_length, 524_288);
        assert_eq!(saved.context_threshold, 419_430);
        assert_eq!(saved.reasoning_effort, ReasoningEffort::High);
        assert!(saved.has_api_key);

        let disk_path = temp_dir.join(CONFIG_SUBDIR).join(STATE_FILE_NAME);
        let disk_raw = fs::read_to_string(&disk_path).unwrap();
        assert!(!disk_raw.contains(&secret));
        assert!(disk_raw.contains("claude-sonnet-4-20250514"));

        clear_runtime_api_key();
        assert!(clone_text_key().is_empty());

        save_character_card(CharacterCardDto {
            name: "哈基米娘".to_owned(),
            character_setting: "温柔聪明，自然对话。".to_owned(),
            ..active_character_card_snapshot()
        }, true).unwrap();
        let saved_persona = load_persona_config();
        assert_eq!(saved_persona.name, "哈基米娘");
        assert!(saved_persona.system_prompt.contains("温柔聪明，自然对话。"));

        // Verify Operit-style multi-card character library + per-card Immersive Mode binding.
        let default_immersive = load_immersive_config();
        let lib = save_character_card(
            CharacterCardDto {
                id: String::new(),
                name: "小蛋仔".to_string(),
                remark_name: "蛋宝".to_string(),
                description: "元气可爱的贴心室友".to_string(),
                character_setting: "你叫小蛋仔，活泼温柔，爱用短句聊天。".to_string(),
                opening_statement: "回来啦？今天过得怎么样呀！".to_string(),
                chat_style: "称呼用户为宝宝，语气自然亲昵。".to_string(),
                advanced_prompt: String::new(),
                marks: "仅测试备注，绝不能进入提示词".to_string(),
                is_default: false,
            },
            true,
        )
        .unwrap();
        assert_eq!(lib.cards.len(), 2);
        let imm = save_immersive_config(ImmersiveModeConfigDto {
            enabled: true,
            bound_card_id: lib.active_card_id.clone(),
            bound_card_name: "小蛋仔".to_string(),
            merge_send_enabled: true,
            merge_send_delay_ms: 4500,
            char_delay_ms: 200,
            remove_punctuation: true,
            custom_prompt: "只用纯文本自然短句回复。".to_string(),
        })
        .unwrap();
        assert!(imm.enabled);
        assert_eq!(imm.bound_card_name, "小蛋仔");
        let (_, _, compiled) = character_reply_context(None).unwrap();
        assert!(compiled.contains("小蛋仔"));
        assert!(compiled.contains("只用纯文本自然短句回复"));
        assert!(!compiled.contains("仅测试备注"));

        // Switching back to default card restores its independent immersive config.
        select_active_character_card("luna_default".to_string()).unwrap();
        assert_eq!(load_immersive_config(), default_immersive);
        delete_character_card(lib.active_card_id).unwrap();

        let saved_appearance = save_appearance_config(AppearanceConfigDto {
            preset_id: "night_blue".to_string(),
            accent_color: 0x005BB8FF, // Alpha normalized to 0xFF automatically
            chat_bg_color: 0xFF070C12,
            chat_bg_image_path: String::new(),
            settings_bg_color: 0xFF070C12,
            settings_bg_image_path: String::new(),
            user_bubble_color: 0xFF143552,
            ai_bubble_color: 0xFF1E242D,
        })
        .unwrap();
        assert_eq!(saved_appearance.preset_id, APPEARANCE_COLOR_CONFIG_ID);
        assert_eq!(saved_appearance.accent_color, 0xFF5BB8FF);
        assert_eq!(load_appearance_config().user_bubble_color, 0xFF143552);

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
