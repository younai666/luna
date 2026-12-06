use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Mutex;
use url::Url;
use zeroize::Zeroizing;

use super::storage::{state_mutex, update_state, CardModels};
use super::EndpointValidationDto;

const MAX_API_KEY_BYTES: usize = 4096;

static RUNTIME_TEXT_KEYS: Mutex<RuntimeKeyPool> = Mutex::new(RuntimeKeyPool::new());

static RUNTIME_IMAGE_KEYS: Mutex<RuntimeKeyPool> = Mutex::new(RuntimeKeyPool::new());

#[derive(Default)]
#[flutter_rust_bridge::frb(ignore)]
pub(super) struct RuntimeKeyPool {
    pub(super) legacy_slot: Option<String>,
    keys: BTreeMap<String, Zeroizing<String>>,
}

#[flutter_rust_bridge::frb(ignore)]
impl RuntimeKeyPool {
    const fn new() -> Self {
        Self {
            legacy_slot: None,
            keys: BTreeMap::new(),
        }
    }

    fn bound_slot<'a>(&'a self, binding: &'a Option<String>) -> Option<&'a str> {
        binding
            .as_deref()
            .or(self.legacy_slot.as_deref())
            .filter(|id| !id.is_empty())
    }

    pub(super) fn key(&self, binding: &Option<String>) -> Option<&Zeroizing<String>> {
        self.keys.get(self.bound_slot(binding)?)
    }
}

pub(super) fn key_pool(image: bool) -> &'static Mutex<RuntimeKeyPool> {
    if image {
        &RUNTIME_IMAGE_KEYS
    } else {
        &RUNTIME_TEXT_KEYS
    }
}

#[flutter_rust_bridge::frb(ignore)]
fn decode_and_set_runtime_vault(image: bool, vault_json: &[u8]) -> Result<(), String> {
    if vault_json.is_empty() {
        set_runtime_model_keys(image, Vec::new(), Vec::new(), None);
        return Ok(());
    }
    #[derive(Deserialize)]
    struct VaultEnvelope {
        version: i32,
        value: String,
    }
    #[derive(Deserialize)]
    struct KeySetV2V3 {
        keys: Vec<String>,
        #[serde(default)]
        active: Option<usize>,
        #[serde(default)]
        ids: Option<Vec<String>>,
        #[serde(default)]
        legacy: Option<String>,
    }
    let raw_str = Zeroizing::new(
        std::str::from_utf8(vault_json)
            .map_err(|_| "密钥编码无效".to_string())?
            .to_owned(),
    );
    let trimmed = raw_str.trim();
    if trimmed.is_empty() {
        set_runtime_model_keys_internal(image, Vec::new(), Vec::new(), None);
        return Ok(());
    }
    let env: VaultEnvelope =
        serde_json::from_str(trimmed).map_err(|_| "无法解析密钥容器".to_string())?;
    match env.version {
        1 => {
            set_runtime_model_keys_internal(
                image,
                vec!["legacy-0".to_string()],
                vec![env.value],
                Some("legacy-0".to_string()),
            );
        }
        2 | 3 => {
            let ks: KeySetV2V3 =
                serde_json::from_str(&env.value).map_err(|_| "无法解析密钥集合".to_string())?;
            let ids = match ks.ids {
                Some(ids) if ids.len() == ks.keys.len() => ids,
                _ => (0..ks.keys.len()).map(|i| format!("legacy-{i}")).collect(),
            };
            let legacy = ks
                .legacy
                .or_else(|| ks.active.and_then(|i| ids.get(i).cloned()));
            set_runtime_model_keys_internal(image, ids, ks.keys, legacy);
        }
        _ => return Err("不支持的密钥版本".to_string()),
    }
    Ok(())
}

static FOREGROUND_KEYS_INITIALIZED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

static HEADLESS_VAULT_USERS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[flutter_rust_bridge::frb(ignore)]
pub(crate) struct HeadlessVaultGuard;

#[flutter_rust_bridge::frb(ignore)]
impl HeadlessVaultGuard {
    pub(crate) fn enter(text_vault: &[u8], image_vault: &[u8]) -> Result<Self, String> {
        HEADLESS_VAULT_USERS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let guard = Self;
        if !text_vault.is_empty() {
            decode_and_set_runtime_vault(false, text_vault)?;
        }
        if !image_vault.is_empty() {
            decode_and_set_runtime_vault(true, image_vault)?;
        }
        Ok(guard)
    }
}

impl Drop for HeadlessVaultGuard {
    fn drop(&mut self) {
        if HEADLESS_VAULT_USERS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 1
            && !FOREGROUND_KEYS_INITIALIZED.load(std::sync::atomic::Ordering::SeqCst)
        {
            clear_runtime_vaults();
        }
    }
}

#[cfg(test)]
pub(crate) fn reset_foreground_keys_flag_for_test() {
    FOREGROUND_KEYS_INITIALIZED.store(false, std::sync::atomic::Ordering::SeqCst);
}

#[flutter_rust_bridge::frb(ignore)]
fn clear_runtime_vaults() {
    set_runtime_model_keys_internal(false, Vec::new(), Vec::new(), None);
    set_runtime_model_keys_internal(true, Vec::new(), Vec::new(), None);
}

fn set_runtime_model_keys_internal(
    image: bool,
    slot_ids: Vec<String>,
    secrets: Vec<String>,
    legacy_slot: Option<String>,
) {
    let keys = slot_ids
        .into_iter()
        .zip(secrets.into_iter().map(Zeroizing::new))
        .map(|(id, secret)| (id, normalize_secret(secret)))
        .filter(|(_, secret)| !secret.is_empty())
        .collect();
    *key_pool(image).lock().unwrap_or_else(|e| e.into_inner()) =
        RuntimeKeyPool { legacy_slot, keys };
}

pub(super) fn set_runtime_model_keys(
    image: bool,
    slot_ids: Vec<String>,
    secrets: Vec<String>,
    legacy_slot: Option<String>,
) {
    FOREGROUND_KEYS_INITIALIZED.store(true, std::sync::atomic::Ordering::SeqCst);
    set_runtime_model_keys_internal(image, slot_ids, secrets, legacy_slot);
}

pub(super) fn load_model_key_slot(card_id: String, image: bool) -> Option<String> {
    let state = state_mutex().lock().unwrap_or_else(|e| e.into_inner());
    let models = state.models_for(Some(&card_id))?;
    let pool = key_pool(image).lock().unwrap_or_else(|e| e.into_inner());
    pool.bound_slot(models.binding(image)).map(str::to_owned)
}

pub(super) fn bind_model_key_slot(
    card_id: String,
    image: bool,
    slot_id: Option<String>,
) -> Result<(), String> {
    update_state(|state| {
        let models = state.models_for_mut(Some(&card_id))?;
        set_model_key_binding(models, image, slot_id)
    })
}

pub(super) fn set_model_key_binding(
    models: &mut CardModels,
    image: bool,
    slot: Option<String>,
) -> Result<(), String> {
    if let Some(id) = &slot {
        let pool = key_pool(image).lock().unwrap_or_else(|e| e.into_inner());
        if !pool.keys.contains_key(id) {
            return Err("未找到对应的密钥槽位".into());
        }
    }
    let binding = if image {
        &mut models.image_key_slot
    } else {
        &mut models.text_key_slot
    };
    *binding = Some(slot.unwrap_or_default());
    Ok(())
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

pub(super) fn image_key_for(models: &CardModels, url: &str) -> Option<(Zeroizing<String>, bool)> {
    let image = key_pool(true).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(slot) = image.bound_slot(&models.image_key_slot) {
        return image
            .keys
            .get(slot)
            .filter(|_| same_origin(url, &models.image_provider.base_url))
            .map(|key| (key.clone(), false));
    }
    drop(image);
    if !same_origin(url, &models.base_url) {
        return None;
    }
    let text = key_pool(false).lock().unwrap_or_else(|e| e.into_inner());
    text.key(&models.text_key_slot)
        .map(|key| (key.clone(), true))
}

pub(super) fn request_secret(
    explicit: Option<Zeroizing<String>>,
    saved: impl FnOnce() -> Zeroizing<String>,
) -> Zeroizing<String> {
    explicit
        .map(normalize_secret)
        .filter(|key| !key.is_empty())
        .unwrap_or_else(saved)
}

pub(super) fn image_secret_for(
    models: &CardModels,
    url: &str,
    explicit: Option<Zeroizing<String>>,
) -> Zeroizing<String> {
    request_secret(explicit, || {
        image_key_for(models, url).map_or_else(Default::default, |(key, _)| key)
    })
}

pub(super) fn image_probe_secret(
    card_id: Option<&str>,
    endpoint: &EndpointValidationDto,
    explicit: Option<Zeroizing<String>>,
) -> Zeroizing<String> {
    let state = state_mutex()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    state
        .models_for(card_id)
        .map_or_else(Default::default, |models| {
            image_secret_for(models, &endpoint.normalized_base_url, explicit)
        })
}

pub(super) fn clone_text_key(models: &CardModels) -> Zeroizing<String> {
    let pool = key_pool(false).lock().unwrap_or_else(|e| e.into_inner());
    pool.key(&models.text_key_slot).cloned().unwrap_or_default()
}

pub(super) fn text_probe_secret(
    models: &CardModels,
    endpoint: &EndpointValidationDto,
    explicit: Option<Zeroizing<String>>,
) -> Zeroizing<String> {
    request_secret(explicit, || {
        if same_origin(&endpoint.normalized_base_url, &models.base_url) {
            clone_text_key(models)
        } else {
            Zeroizing::default()
        }
    })
}

pub(super) fn mask_secret_preview_internal(trimmed: &str) -> String {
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
    let prefix_end = trimmed
        .char_indices()
        .nth(prefix_len.min(char_count - 5))
        .unwrap()
        .0;
    let suffix_start = trimmed.char_indices().rev().nth(3).unwrap().0;
    format!(
        "{}••••••{}",
        &trimmed[..prefix_end],
        &trimmed[suffix_start..]
    )
}
