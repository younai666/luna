use reqwest::header::ACCEPT;
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Instant;
use zeroize::Zeroizing;

use super::http::{
    apply_reqwest_auth_headers, block_on_http, elapsed_ms, normalize_and_validate_endpoint,
    provider_http_client, redact_secret, send_json_request, send_status_only, truncate_chars,
    MAX_RESPONSE_BYTES,
};
use super::storage::{
    default_threshold_for, state_mutex, update_state, CardModels, MAX_CONTEXT_LENGTH,
    MIN_CONTEXT_LENGTH,
};
use super::vault::{
    clone_text_key, key_pool, mask_secret_preview_internal, request_secret, set_model_key_binding,
    text_probe_secret,
};
use super::{
    ApiProtocol, ConnectionTestResultDto, EndpointValidationDto, FetchModelsResultDto,
    ModelCatalogEntry, ProviderConfigDto, ReasoningEffort,
};

const MAX_MODEL_ID_BYTES: usize = 160;

const MAX_MODELS_CATALOG: usize = 256;

pub(crate) fn memory_context_threshold(card_id: &str) -> Result<u32, String> {
    let state = state_mutex().lock().unwrap_or_else(|e| e.into_inner());
    state
        .models_for(Some(card_id))
        .map(|models| models.context_threshold)
        .ok_or_else(|| "未找到对应的角色卡".into())
}

pub(crate) struct TextRequestConfig {
    pub context_length: u32,
    pub protocol: ApiProtocol,
    pub base_url: String,
    pub primary_model: String,
    pub reasoning_effort: ReasoningEffort,
}

pub(crate) fn text_request_config(
    card_id: Option<&str>,
    explicit: Option<Zeroizing<String>>,
) -> Option<(TextRequestConfig, Zeroizing<String>)> {
    let state = state_mutex()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let models = state.models_for(card_id)?;
    let secret = request_secret(explicit, || clone_text_key(models));
    Some((
        TextRequestConfig {
            context_length: models.context_length,
            protocol: models.protocol,
            base_url: models.base_url.clone(),
            primary_model: models.primary_model.clone(),
            reasoning_effort: models.reasoning_effort,
        },
        secret,
    ))
}

pub(super) fn default_base_url_for_protocol(protocol: ApiProtocol) -> String {
    protocol.default_base_url().to_string()
}

pub(super) fn load_provider_config(card_id: Option<String>) -> ProviderConfigDto {
    let state = state_mutex().lock().unwrap_or_else(|e| e.into_inner());
    let empty = CardModels::default();
    let models = state.models_for(card_id.as_deref());
    let selected = models.unwrap_or(&empty);
    let pool = key_pool(false).lock().unwrap_or_else(|e| e.into_inner());
    let key = models.and_then(|models| pool.key(&models.text_key_slot));
    ProviderConfigDto {
        protocol: selected.protocol,
        base_url: selected.base_url.clone(),
        primary_model: selected.primary_model.clone(),
        models: selected.models.clone(),
        has_api_key: key.is_some(),
        api_key_preview: key.map_or_else(String::new, |key| mask_secret_preview_internal(key)),
        context_length: selected.context_length,
        context_threshold: selected.context_threshold,
        reasoning_effort: selected.reasoning_effort,
    }
}

#[allow(clippy::too_many_arguments, reason = "matches the existing Flutter configuration contract")]
pub(super) fn save_provider_config(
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
    let effective_url = if base_url.is_empty() {
        protocol.default_base_url().to_string()
    } else {
        let check = normalize_and_validate_endpoint(protocol, base_url);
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

    update_state(|state| {
        let guard = state.models_for_mut(card_id.as_deref())?;
        if key_slot.is_some() {
            set_model_key_binding(guard, false, key_slot)?;
        }
        guard.protocol = protocol;
        guard.base_url = effective_url;
        guard.primary_model = clean_primary;
        guard.models = clean_models;
        guard.context_length = clean_ctx_len;
        guard.context_threshold = clean_threshold;
        guard.reasoning_effort = reasoning_effort;
        Ok(())
    })?;

    Ok(load_provider_config(card_id))
}

pub(super) fn add_manual_model(
    model_id: String,
    set_as_primary: bool,
    card_id: Option<String>,
) -> Result<ProviderConfigDto, String> {
    let clean_id = sanitize_model_id(&model_id);
    if clean_id.is_empty() {
        return Err("模型 ID 不能为空".to_string());
    }
    if clean_id
        .chars()
        .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("模型 ID 不能包含空格或控制字符".to_string());
    }

    update_state(|state| {
        let guard = state.models_for_mut(card_id.as_deref())?;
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

    Ok(load_provider_config(card_id))
}

pub(super) fn remove_catalog_model(
    model_id: String,
    card_id: Option<String>,
) -> Result<ProviderConfigDto, String> {
    let clean_id = sanitize_model_id(&model_id);
    update_state(|state| {
        let guard = state.models_for_mut(card_id.as_deref())?;
        guard.models.retain(|m| m.id != clean_id);
        if guard.primary_model == clean_id {
            guard.primary_model.clear();
        }
        Ok(())
    })?;
    Ok(load_provider_config(card_id))
}

pub(super) fn fetch_remote_models(
    protocol: ApiProtocol,
    base_url: String,
    api_key_override: Option<String>,
    card_id: Option<String>,
) -> FetchModelsResultDto {
    let explicit = api_key_override.map(Zeroizing::new);
    let endpoint = normalize_and_validate_endpoint(protocol, base_url);
    let (secret, should_persist) = {
        let state = state_mutex()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state
            .models_for(card_id.as_deref())
            .map_or_else(Default::default, |models| {
                (
                    text_probe_secret(models, &endpoint, explicit),
                    models.protocol == protocol && models.base_url == endpoint.normalized_base_url,
                )
            })
    };
    let (status_code, latency_ms, result) = request_model_catalog(protocol, &endpoint, &secret);
    let result = result.and_then(|remote_models| {
        let fetched_count = remote_models.len() as u32;
        let (models, primary_model) = if should_persist {
            merge_and_persist_fetched_models(
                card_id.as_deref(),
                protocol,
                &endpoint.normalized_base_url,
                remote_models,
            )?
        } else {
            let primary = remote_models[0].id.clone();
            (remote_models, primary)
        };
        Ok(model_catalog_success(
            status_code,
            latency_ms,
            fetched_count,
            models,
            primary_model,
        ))
    });
    match result {
        Ok(success) => success,
        Err(message) => {
            let current = load_provider_config(card_id);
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

pub(super) fn request_model_catalog(
    protocol: ApiProtocol,
    endpoint: &EndpointValidationDto,
    secret: &str,
) -> (u16, u32, Result<Vec<ModelCatalogEntry>, String>) {
    if !endpoint.is_valid {
        return (0, 0, Err(endpoint.error_message.clone()));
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

pub(super) fn model_catalog_success(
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

pub(super) fn test_provider_connection(
    protocol: ApiProtocol,
    base_url: String,
    primary_model: String,
    api_key_override: Option<String>,
    card_id: Option<String>,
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
        let state = state_mutex()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state
            .models_for(card_id.as_deref())
            .map_or_else(Default::default, |models| {
                text_probe_secret(models, &endpoint, explicit)
            })
    };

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
                        "网关连接成功".to_string()
                    } else {
                        format!("网关连接成功，检测到 {} 个可用模型", parsed.len())
                    }
                }
                Err(_) => "网关连接成功".to_string(),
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

pub(super) fn parse_models_response(protocol: ApiProtocol, root: &Value) -> Vec<ModelCatalogEntry> {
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

pub(super) fn merge_and_persist_fetched_models(
    card_id: Option<&str>,
    protocol: ApiProtocol,
    normalized_base_url: &str,
    remote_models: Vec<ModelCatalogEntry>,
) -> Result<(Vec<ModelCatalogEntry>, String), String> {
    update_state(|state| {
        let guard = state.models_for_mut(card_id)?;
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

pub(super) fn normalize_catalog_entries(models: Vec<ModelCatalogEntry>) -> Vec<ModelCatalogEntry> {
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
