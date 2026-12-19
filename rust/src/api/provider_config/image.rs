use zeroize::Zeroizing;

use super::http::{provider_http_client, validate_base_url};
use super::models::{
    conn_err, fetch_models_err, model_catalog_success, normalize_catalog_entries,
    parse_models_response, probe_models_endpoint, request_model_catalog, sanitize_model_id,
};
use super::storage::{lock_state, update_state, CardModels, PersistedImageProvider};
use super::vault::{
    image_key_for, image_probe_secret, image_secret_for, mask_secret_preview_internal,
    set_model_key_binding,
};
use super::{
    ConnectionTestResultDto, EndpointValidationDto, FetchModelsResultDto, ImageApiProtocol,
    ImageProviderConfigDto, ImageQuality, ModelCatalogEntry,
};

pub(crate) struct ImageRequestConfig {
    pub protocol: ImageApiProtocol,
    pub base_url: String,
    pub primary_model: String,
    pub quality: ImageQuality,
}

pub(crate) fn image_request_config(
    card_id: Option<&str>,
    explicit: Option<Zeroizing<String>>,
) -> Option<(ImageRequestConfig, Zeroizing<String>)> {
    let state = lock_state();
    let models = state.models_for(card_id)?;
    let image = &models.image_provider;
    let secret = image_secret_for(models, &image.base_url, explicit);
    Some((
        ImageRequestConfig {
            protocol: image.protocol,
            base_url: image.base_url.clone(),
            primary_model: image.primary_model.clone(),
            quality: image.quality,
        },
        secret,
    ))
}

/// Reports whether autonomous image generation is configured.
#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn is_image_provider_ready_internal(card_id: &str) -> bool {
    let state = lock_state();
    let Some(models) = state.models_for(Some(card_id)) else {
        return false;
    };
    let image = &models.image_provider;
    if image.primary_model.is_empty() {
        return false;
    }
    let endpoint = normalize_and_validate_image_endpoint(image.protocol, image.base_url.clone());
    endpoint.is_valid
}

pub(super) fn load_image_provider_config(card_id: Option<String>) -> ImageProviderConfigDto {
    let state = lock_state();
    let empty = CardModels::default();
    let models = state.models_for(card_id.as_deref());
    let image = &models.unwrap_or(&empty).image_provider;
    let (preview, inherits_text) = models
        .and_then(|models| image_key_for(models, &image.base_url))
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

pub(super) fn save_image_provider_config(
    protocol: ImageApiProtocol,
    base_url: String,
    primary_model: String,
    models: Vec<ModelCatalogEntry>,
    quality: ImageQuality,
    card_id: Option<String>,
    key_slot: Option<String>,
) -> Result<ImageProviderConfigDto, String> {
    let base_url = if base_url.is_empty() {
        protocol.default_base_url().to_owned()
    } else {
        base_url
    };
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
        let models = guard.models_for_mut(card_id.as_deref())?;
        if key_slot.is_some() {
            set_model_key_binding(models, true, key_slot)?;
        }
        models.image_provider = PersistedImageProvider {
            protocol,
            base_url: check.normalized_base_url,
            primary_model: clean_primary,
            models: clean_models,
            quality,
        };
        Ok(())
    })?;

    Ok(load_image_provider_config(card_id))
}

pub(super) fn normalize_and_validate_image_endpoint(
    protocol: ImageApiProtocol,
    raw_base_url: String,
) -> EndpointValidationDto {
    let mut base = validate_base_url(protocol.as_base_api_protocol(), &raw_base_url, true);
    if base.is_valid {
        let trimmed = &base.normalized_base_url;
        base.chat_endpoint = match protocol {
            ImageApiProtocol::OpenAiImages => format!("{trimmed}/images/generations"),
            ImageApiProtocol::GeminiImage => format!("{trimmed}/models/{{model}}:generateContent"),
            ImageApiProtocol::OpenAiChatImage => format!("{trimmed}/chat/completions"),
        };
    }
    base
}

pub(super) fn fetch_image_models(
    protocol: ImageApiProtocol,
    raw_base_url: String,
    api_key_override: Option<String>,
    card_id: Option<String>,
) -> FetchModelsResultDto {
    let explicit = api_key_override.map(Zeroizing::new);
    let endpoint = normalize_and_validate_image_endpoint(protocol, raw_base_url);
    let secret = image_probe_secret(card_id.as_deref(), &endpoint, explicit);
    let (status_code, latency_ms, result) =
        request_model_catalog(protocol.as_base_api_protocol(), &endpoint, &secret);
    match result {
        // A model directory does not describe image output capabilities.
        Ok(models) => model_catalog_success(
            status_code,
            latency_ms,
            models.len() as u32,
            models,
            String::new(),
        ),
        Err(message) => {
            let current = load_image_provider_config(card_id);
            fetch_models_err(
                status_code,
                latency_ms,
                current.models,
                current.primary_model,
                message,
            )
        }
    }
}

pub(super) fn test_image_provider_connection(
    protocol: ImageApiProtocol,
    raw_base_url: String,
    model_id: String,
    api_key_override: Option<String>,
    card_id: Option<String>,
) -> ConnectionTestResultDto {
    let explicit = api_key_override.map(Zeroizing::new);
    let endpoint = normalize_and_validate_image_endpoint(protocol, raw_base_url);
    if !endpoint.is_valid {
        return conn_err(0, 0, endpoint.normalized_base_url, "API 地址无效", endpoint.error_message);
    }

    let secret = image_probe_secret(card_id.as_deref(), &endpoint, explicit);

    let clean_model = sanitize_model_id(&model_id);
    let client = match provider_http_client() {
        Ok(client) => client,
        Err(err) => {
            return conn_err(0, 0, endpoint.models_endpoint, "网络连接初始化失败", err);
        }
    };
    let name = protocol.display_name();
    probe_models_endpoint(
        client,
        protocol.as_base_api_protocol(),
        &endpoint,
        &secret,
        |status, json| {
            let parsed = json
                .map(|json| parse_models_response(protocol.as_base_api_protocol(), &json))
                .unwrap_or_default();
            if !clean_model.is_empty() && parsed.iter().any(|m| m.id == clean_model) {
                format!("{name} 已连接，目录中找到模型 {clean_model} (HTTP {status})")
            } else if !parsed.is_empty() {
                format!("{name} 网关连接成功，检测到 {} 个模型 (HTTP {status})", parsed.len())
            } else {
                format!("{name} 网关连接成功 (HTTP {status})")
            }
        },
    )
}
