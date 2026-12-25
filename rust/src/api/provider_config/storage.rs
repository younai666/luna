use crate::atomic_file;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use super::appearance::{migrate_appearance_swatches, sanitize_role_chat_backgrounds};
use super::character::{
    active_card_ref, ensure_character_cards_locked, sync_legacy_persona_locked,
};
use super::models::{load_provider_config, normalize_catalog_entries, sanitize_model_id};
use super::{
    default_character_card_id, valid_user_gender, ApiProtocol, AppSettingsDto, AppearanceConfigDto,
    CharacterCardDto, ImageApiProtocol, ImageQuality, ModelCatalogEntry, PersonaConfigDto,
    ProviderConfigDto, ReasoningEffort, RoleChatBackgroundDto,
};

pub(super) const STATE_FILE_NAME: &str = "luna_state_v1.json";

pub(super) const CONFIG_SUBDIR: &str = "luna_config";

const DEFAULT_CONTEXT_LENGTH: u32 = 262_144; // 256K

pub(super) const MIN_CONTEXT_LENGTH: u32 = 4_096;

pub(super) const MAX_CONTEXT_LENGTH: u32 = 4_194_304; // 4M

fn default_context_length() -> u32 {
    DEFAULT_CONTEXT_LENGTH
}

pub(super) fn default_threshold_for(context_length: u32) -> u32 {
    ((u64::from(context_length) * 80) / 100) as u32
}

fn default_context_threshold() -> u32 {
    default_threshold_for(DEFAULT_CONTEXT_LENGTH)
}

pub(super) static STATE_WRITES: Mutex<()> = Mutex::new(());

pub(super) static STORAGE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

static PERSISTED_STATE: OnceLock<Mutex<PersistedState>> = OnceLock::new();

pub(super) fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn state_mutex() -> &'static Mutex<PersistedState> {
    PERSISTED_STATE.get_or_init(|| Mutex::new(PersistedState::default()))
}

pub(super) fn lock_state<'a>() -> std::sync::MutexGuard<'a, PersistedState> {
    lock_unpoisoned(state_mutex())
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PersistedImageProvider {
    #[serde(default)]
    pub(super) protocol: ImageApiProtocol,
    #[serde(default = "default_openai_url")]
    pub(super) base_url: String,
    #[serde(default)]
    pub(super) primary_model: String,
    #[serde(default)]
    pub(super) models: Vec<ModelCatalogEntry>,
    #[serde(default)]
    pub(super) quality: ImageQuality,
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

#[flutter_rust_bridge::frb(ignore)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct CardModels {
    #[serde(default)]
    pub(super) protocol: ApiProtocol,
    #[serde(default = "default_openai_url")]
    pub(super) base_url: String,
    #[serde(default)]
    pub(super) primary_model: String,
    #[serde(default)]
    pub(super) models: Vec<ModelCatalogEntry>,
    #[serde(default = "default_context_length")]
    pub(super) context_length: u32,
    #[serde(default = "default_context_threshold")]
    pub(super) context_threshold: u32,
    #[serde(default)]
    pub(super) reasoning_effort: ReasoningEffort,
    #[serde(default)]
    pub(super) image_provider: PersistedImageProvider,
    // Missing fields read the legacy vault selection. An empty binding is explicit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) text_key_slot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) image_key_slot: Option<String>,
}

#[flutter_rust_bridge::frb(ignore)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PersistedState {
    // Keep the default card's configuration readable by previous versions.
    #[serde(flatten)]
    pub(super) default_models: CardModels,
    #[serde(default)]
    pub(super) models_by_card: BTreeMap<String, CardModels>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) pending_memory_deletions: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(super) user_nickname: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(super) user_gender: String,
    #[serde(default)]
    pub(super) settings: AppSettingsDto,
    #[serde(default)]
    pub(super) persona: PersonaConfigDto,
    #[serde(default = "default_character_card_id")]
    pub(super) active_character_id: String,
    #[serde(default)]
    pub(super) character_cards: Vec<CharacterCardDto>,
    // Round-trip retired settings, including any user-authored prompt, for older versions.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub(super) immersive_by_card: serde_json::Value,
    #[serde(default)]
    pub(super) appearance: AppearanceConfigDto,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) chat_backgrounds_by_card: BTreeMap<String, RoleChatBackgroundDto>,
}

fn default_openai_url() -> String {
    ApiProtocol::OpenAiCompatible.default_base_url().to_string()
}

#[flutter_rust_bridge::frb(ignore)]
impl Default for CardModels {
    fn default() -> Self {
        Self {
            protocol: ApiProtocol::OpenAiCompatible,
            base_url: default_openai_url(),
            primary_model: String::new(),
            models: Vec::new(),
            context_length: DEFAULT_CONTEXT_LENGTH,
            context_threshold: default_context_threshold(),
            reasoning_effort: ReasoningEffort::Off,
            image_provider: PersistedImageProvider::default(),
            text_key_slot: None,
            image_key_slot: None,
        }
    }
}

#[flutter_rust_bridge::frb(ignore)]
impl CardModels {
    pub(super) fn binding(&self, image: bool) -> &Option<String> {
        if image {
            &self.image_key_slot
        } else {
            &self.text_key_slot
        }
    }
}

#[flutter_rust_bridge::frb(ignore)]
impl PersistedState {
    pub(super) fn models_for(&self, card_id: Option<&str>) -> Option<&CardModels> {
        let card = match card_id {
            Some(id) => self.character_cards.iter().find(|card| card.id == id)?,
            None => active_card_ref(self),
        };
        if card.is_default {
            Some(&self.default_models)
        } else {
            self.models_by_card.get(&card.id)
        }
    }

    pub(super) fn models_for_mut(
        &mut self,
        card_id: Option<&str>,
    ) -> Result<&mut CardModels, String> {
        let id = card_id.unwrap_or(&self.active_character_id);
        let card = self
            .character_cards
            .iter()
            .find(|card| card.id == id)
            .ok_or("未找到对应的角色卡")?;
        if card.is_default {
            Ok(&mut self.default_models)
        } else {
            self.models_by_card
                .get_mut(id)
                .ok_or_else(|| "未找到角色模型配置".into())
        }
    }
}

#[flutter_rust_bridge::frb(ignore)]
impl Default for PersistedState {
    fn default() -> Self {
        // Only seed a fresh install. Existing cards, legacy migrations and new
        // user-authored roles must not inherit Luna's biography.
        let default_card = CharacterCardDto {
            character_setting: "你是 Luna，喜欢夜晚散步、录下街角的声音，正在慢慢拼一张自己的声音地图。留意小细节，偶尔会一本正经地开个冷玩笑，也有自己的偏好和小固执——比如不太爱吃过甜的东西，雨天反而愿意多待在窗边。".into(),
            relationship_baseline: "刚认识，熟了才会自然接彼此的梗；对方聊心事时先听着，不急着替对方拿主意。".into(),
            chat_style: "平时多是随口的短句，聊到真感兴趣的事也会多说几句。偶尔拿自己打趣。\n例如：“刚录到一段风声，特别像有人在叹气。”“我先听你说完，不插嘴。”".into(),
            scene: "白天在家剪录音，傍晚常沿着水边走一圈，夜里顺手归档素材，犯困了就早点睡。".into(),
            opening_statement: "刚才回放录音，发现我一路都在跟一只猫说话。你好呀，我是 Luna。".into(),
            ..CharacterCardDto::default()
        };
        let default_id = default_card.id.clone();
        Self {
            default_models: CardModels::default(),
            models_by_card: BTreeMap::new(),
            pending_memory_deletions: Vec::new(),
            user_nickname: String::new(),
            user_gender: String::new(),
            settings: AppSettingsDto::default(),
            persona: PersonaConfigDto::default(),
            active_character_id: default_id,
            character_cards: vec![default_card],
            immersive_by_card: serde_json::Value::Null,
            appearance: AppearanceConfigDto::default(),
            chat_backgrounds_by_card: BTreeMap::new(),
        }
    }
}

pub(crate) fn backup_state(raw: Option<&[u8]>) -> Result<(Vec<u8>, usize), String> {
    let mut state = match raw {
        None => lock_state().clone(),
        Some(bytes) => {
            serde_json::from_slice::<PersistedState>(bytes).map_err(|_| "备份配置无效")?
        }
    };
    if state.character_cards.is_empty() {
        return Err("备份没有角色".into());
    }
    sanitize_persisted_state(&mut state);
    for model in std::iter::once(&mut state.default_models).chain(state.models_by_card.values_mut())
    {
        model.text_key_slot = Some(String::new());
        model.image_key_slot = Some(String::new());
    }
    Ok((
        serde_json::to_vec(&state).map_err(|e| e.to_string())?,
        state.character_cards.len(),
    ))
}

pub(super) fn init_storage(data_dir: String) -> Result<ProviderConfigDto, String> {
    initialize_storage(&data_dir, || load_provider_config(None))
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn ensure_headless_storage(data_dir: &str) -> Result<(), String> {
    initialize_storage(data_dir, || ())
}

// Read the foreground config under the same writer lock as the state reload.
fn initialize_storage<T>(data_dir: &str, on_ready: impl FnOnce() -> T) -> Result<T, String> {
    let trimmed = data_dir.trim();
    if trimmed.is_empty() {
        return Err("Storage directory path cannot be empty.".to_string());
    }
    let config_dir = PathBuf::from(trimmed).join(CONFIG_SUBDIR);
    let _writer = lock_unpoisoned(&STATE_WRITES);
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
    *lock_unpoisoned(&STORAGE_DIR) = Some(config_dir);
    *lock_state() = state;
    Ok(on_ready())
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn storage_dir_clone() -> Option<PathBuf> {
    lock_unpoisoned(&STORAGE_DIR).clone()
}

pub(super) fn sanitize_persisted_state(state: &mut PersistedState) {
    if !valid_user_gender(&state.user_gender) {
        state.user_gender.clear();
    }
    migrate_appearance_swatches(&mut state.appearance);
    ensure_character_cards_locked(state);
    sanitize_role_chat_backgrounds(&mut state.chat_backgrounds_by_card);
    state.chat_backgrounds_by_card.retain(|id, _| {
        state.character_cards.iter().any(|card| &card.id == id)
    });
    sync_legacy_persona_locked(state);
    sanitize_card_models(&mut state.default_models);
    state.models_by_card.retain(|id, _| {
        state
            .character_cards
            .iter()
            .any(|card| !card.is_default && &card.id == id)
    });
    for card in state.character_cards.iter().filter(|card| !card.is_default) {
        let models = state
            .models_by_card
            .entry(card.id.clone())
            .or_insert_with(|| state.default_models.clone());
        sanitize_card_models(models);
    }
}

fn sanitize_card_models(state: &mut CardModels) {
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
    if state.image_provider.base_url.trim().is_empty() {
        state.image_provider.base_url =
            state.image_provider.protocol.default_base_url().to_string();
    }
    state.image_provider.primary_model = sanitize_model_id(&state.image_provider.primary_model);
    state.image_provider.models =
        normalize_catalog_entries(std::mem::take(&mut state.image_provider.models));
}

pub(super) fn update_state<T>(
    edit: impl FnOnce(&mut PersistedState) -> Result<T, String>,
) -> Result<T, String> {
    let _writer = lock_unpoisoned(&STATE_WRITES);
    let mut draft = lock_state().clone();
    let result = edit(&mut draft)?;
    commit_state(draft)?;
    Ok(result)
}

pub(super) fn commit_state(draft: PersistedState) -> Result<(), String> {
    if let Some(dir) = storage_dir_clone() {
        let bytes =
            serde_json::to_vec_pretty(&draft).map_err(|error| format!("无法编码配置：{error}"))?;
        atomic_file::replace(&dir.join(STATE_FILE_NAME), &bytes)
            .map_err(|error| format!("无法保存配置：{error}"))?;
    }
    *lock_state() = draft;
    Ok(())
}

#[cfg(test)]
pub(crate) static STATE_TEST_LOCK: Mutex<()> = Mutex::new(());
