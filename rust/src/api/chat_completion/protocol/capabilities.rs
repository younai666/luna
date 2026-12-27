use std::{
    collections::{hash_map::RandomState, VecDeque},
    hash::BuildHasher,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::api::provider_config::ApiProtocol;

const MAX_REJECTIONS: usize = 512;
const TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Feature {
    ReasoningEffort,
    EnableThinking,
    Stream,
    StreamOptions,
    PromptCacheKey,
    CacheControl,
    Thinking,
    ThinkingConfig,
    Temperature,
    Vision,
    Tools,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rejection {
    Field(Feature),
    StreamingField(Feature),
    EffortValue(&'static str, bool),
    Streaming,
}

impl Rejection {
    pub(super) fn disables(list: &[Self], field: Feature, streaming: bool) -> bool {
        list.contains(&Self::Field(field))
            || (streaming && list.contains(&Self::StreamingField(field)))
    }
}

#[derive(Default)]
#[flutter_rust_bridge::frb(ignore)]
struct CapabilityCache(VecDeque<(u64, Rejection, Instant)>);

impl CapabilityCache {
    fn lookup(&mut self, key: u64, now: Instant) -> Vec<Rejection> {
        self.0.retain(|&(_, _, expiry)| expiry > now);
        self.0
            .iter()
            .filter(|&&(entry_key, _, _)| entry_key == key)
            .map(|&(_, rejection, _)| rejection)
            .collect()
    }

    fn record(&mut self, key: u64, rejection: Rejection, now: Instant) {
        self.0.retain(|&(entry_key, entry_rejection, expiry)| {
            expiry > now && (entry_key, entry_rejection) != (key, rejection)
        });
        if self.0.len() == MAX_REJECTIONS {
            self.0.pop_front();
        }
        self.0.push_back((key, rejection, now + TTL));
    }
}

static CACHE: LazyLock<Mutex<CapabilityCache>> = LazyLock::new(Mutex::default);

const MAX_CONTEXT_CAPS: usize = 128;

#[derive(Default)]
#[flutter_rust_bridge::frb(ignore)]
struct ContextCapCache(VecDeque<(u64, usize, Instant)>);

impl ContextCapCache {
    fn lookup(&mut self, key: u64, now: Instant) -> Option<usize> {
        self.0.retain(|&(_, _, expiry)| expiry > now);
        self.0
            .iter()
            .find(|&&(entry_key, _, _)| entry_key == key)
            .map(|&(_, cap, _)| cap)
    }

    fn record(&mut self, key: u64, cap: usize, now: Instant) {
        self.0.retain(|&(entry_key, _, expiry)| expiry > now && entry_key != key);
        if self.0.len() == MAX_CONTEXT_CAPS {
            self.0.pop_front();
        }
        self.0.push_back((key, cap, now + TTL));
    }
}

static CONTEXT_CAPS: LazyLock<Mutex<ContextCapCache>> = LazyLock::new(Mutex::default);

pub(super) fn key(protocol: ApiProtocol, endpoint: &str, model: &str) -> u64 {
    static HASHER: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    // Retain no raw endpoint paths, model identifiers, or request credentials.
    HASHER.hash_one((protocol as u8, endpoint, model))
}

pub(super) fn known(key: u64) -> Vec<Rejection> {
    CACHE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .lookup(key, Instant::now())
}

pub(super) fn record(key: u64, rejection: Rejection) {
    CACHE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .record(key, rejection, Instant::now());
}

pub(super) fn context_cap(key: u64) -> Option<usize> {
    CONTEXT_CAPS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .lookup(key, Instant::now())
}

pub(super) fn record_context_cap(key: u64, cap: usize) {
    CONTEXT_CAPS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .record(key, cap, Instant::now());
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .filter(|word| !word.is_empty())
}

fn has_word(text: &str, names: &[&str]) -> bool {
    words(text).any(|word| names.contains(&word))
}

fn mentions(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| text.contains(phrase))
}

fn context_overflow_match(text: &str) -> bool {
    has_word(
        text,
        &[
            "context_length_exceeded",
            "context_window_exceeded",
            "max_tokens_exceeded",
        ],
    ) || mentions(
        text,
        &[
            "maximum context",
            "context length",
            "context window exceeded",
            "prompt is too long",
            "input is too long",
            "too many tokens",
            "input token count",
            "exceeds the maximum number of tokens",
            "上下文过长",
        ],
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ContextOverflowInfo {
    pub limit_tokens: Option<usize>,
    pub prompt_tokens: Option<usize>,
}

fn leading_uint(s: &str) -> Option<usize> {
    let trimmed = s.trim_start_matches([' ', ':', '=', '(', '[', '"', '\'']);
    let digits: String = trimmed
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == ',')
        .filter(|ch| ch.is_ascii_digit())
        .collect();
    (!digits.is_empty()).then(|| digits.parse().ok()).flatten()
}

fn trailing_uint(s: &str) -> Option<usize> {
    let trimmed = s.trim_end_matches([' ', ')', ']', '"', '\'', '.']);
    let rev: String = trimmed
        .chars()
        .rev()
        .take_while(|ch| ch.is_ascii_digit() || *ch == ',')
        .filter(|ch| ch.is_ascii_digit())
        .collect();
    if rev.is_empty() {
        return None;
    }
    rev.chars().rev().collect::<String>().parse().ok()
}

fn find_after(text: &str, markers: &[&str], min: usize, max: usize) -> Option<usize> {
    for marker in markers {
        if let Some(pos) = text.find(marker) {
            if let Some(value) = leading_uint(&text[pos + marker.len()..]) {
                if (min..=max).contains(&value) {
                    return Some(value);
                }
            }
        }
    }
    None
}

fn find_before(text: &str, markers: &[&str], min: usize, max: usize) -> Option<usize> {
    for marker in markers {
        if let Some(pos) = text.find(marker) {
            if let Some(value) = trailing_uint(&text[..pos]) {
                if (min..=max).contains(&value) {
                    return Some(value);
                }
            }
        }
    }
    None
}

pub(super) fn parse_context_overflow(raw: &str) -> Option<ContextOverflowInfo> {
    let raw = raw.trim().trim_start_matches('\u{feff}').trim_start();
    let (message, code) = if let Ok(root) = serde_json::from_str::<Value>(raw) {
        let error = root.get("error").unwrap_or(&root);
        let msg = error["message"]
            .as_str()
            .or_else(|| error["detail"].as_str())
            .or_else(|| error.as_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let code = error["code"]
            .as_str()
            .or_else(|| error["type"].as_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        (msg, code)
    } else {
        (raw.to_ascii_lowercase(), String::new())
    };
    if !context_overflow_match(&message) && !context_overflow_match(&code) {
        return None;
    }
    const MIN_LIMIT: usize = 1_024;
    const MAX_LIMIT: usize = 4_194_304;
    const MIN_PROMPT: usize = 1;
    const MAX_PROMPT: usize = 8_388_608;
    let limit_tokens = find_after(
        &message,
        &[
            "maximum context length is",
            "maximum context length of",
            "max context length",
            "context length is",
            "context window is",
            "context window of",
            "maximum of",
            "exceeds the limit of",
            "maximum number of tokens allowed",
            "tokens >",
        ],
        MIN_LIMIT,
        MAX_LIMIT,
    )
    .or_else(|| find_before(&message, &["maximum", "limit"], MIN_LIMIT, MAX_LIMIT));
    let prompt_tokens = find_after(
        &message,
        &[
            "resulted in",
            "prompt is too long:",
            "input token count",
            "prompt tokens",
            "input has",
            "request has",
        ],
        MIN_PROMPT,
        MAX_PROMPT,
    )
    .or_else(|| find_before(&message, &["tokens >"], MIN_PROMPT, MAX_PROMPT));
    Some(ContextOverflowInfo {
        limit_tokens,
        prompt_tokens,
    })
}

fn business_error(text: &str) -> bool {
    context_overflow_match(text)
        || has_word(
            text,
            &[
                "insufficient_quota",
                "quota_exceeded",
                "resource_exhausted",
                "billing_hard_limit_reached",
                "model_not_found",
                "invalid_api_key",
                "authentication_error",
                "permission_denied",
            ],
        )
        || mentions(
            text,
            &[
                "quota exceeded",
                "insufficient quota",
                "insufficient balance",
                "model does not exist",
                "model not found",
                "unknown model",
                "额度不足",
                "模型不存在",
            ],
        )
}

fn names_rejected_field(text: &str, field: &str) -> bool {
    const BEFORE: &[&str] = &[
        " unsupported",
        " unsupported parameter",
        " unsupported field",
        " unsupported value",
        " unsupported value for",
        " invalid value for",
        " unknown",
        " unknown parameter",
        " unknown field",
        " unknown name",
        " unrecognized parameter",
        " unrecognized field",
        " unexpected",
        " unexpected parameter",
        " unexpected field",
        " does not support",
        " does not support the",
        " not support",
    ];
    const AFTER: &[&str] = &[
        "does not support ",
        "is unsupported ",
        "is not supported ",
        "not supported ",
        "field not supported ",
        "field is not supported ",
        "is unavailable ",
        "is not available ",
        "is not permitted ",
        "is not allowed ",
        "was unexpected ",
        "extra inputs ",
        "must be one of ",
    ];
    let field = format!(" {field} ");
    text.match_indices(&field).any(|(start, _)| {
        let (before, after) = (&text[..start], &text[start + field.len()..]);
        BEFORE.iter().any(|phrase| before.ends_with(phrase))
            || AFTER.iter().any(|phrase| after.starts_with(phrase))
    })
}

/// Classify bounded upstream HTTP 400 bodies locally, before display truncation.
/// Require a supported diagnostic and a named field present in this request.
pub(super) fn classify(protocol: ApiProtocol, payload: &Value, raw: &str) -> Option<Rejection> {
    let raw = raw.trim().trim_start_matches('\u{feff}').trim_start();
    let Ok(root) = serde_json::from_str::<Value>(raw) else {
        // A truncated JSON body can include echoed input without its diagnostic.
        if raw.starts_with(['{', '[', '<']) {
            return None;
        }
        return classify_diagnostic(protocol, payload, raw, "", "");
    };
    let error = root.get("error").unwrap_or(&root);
    let message = error["message"]
        .as_str()
        .or_else(|| error["detail"].as_str())
        .or_else(|| error.as_str())
        .unwrap_or_default();
    let code = error["code"]
        .as_str()
        .or_else(|| error["type"].as_str())
        .unwrap_or_default();
    let param = error["param"]
        .as_str()
        .or_else(|| error["field"].as_str())
        .unwrap_or_default();
    if business_error(&message.to_ascii_lowercase()) || business_error(&code.to_ascii_lowercase()) {
        return None;
    }
    if let Some(rejection) = classify_diagnostic(protocol, payload, message, code, param) {
        return Some(rejection);
    }
    // FastAPI/Pydantic and Gemini may name the field only in validation details.
    for detail in error["detail"].as_array().into_iter().flatten() {
        let field = detail["loc"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(".");
        if let Some(rejection) = classify_diagnostic(
            protocol,
            payload,
            detail["msg"].as_str().unwrap_or_default(),
            detail["type"].as_str().unwrap_or_default(),
            &field,
        ) {
            return Some(rejection);
        }
    }
    for detail in error["details"].as_array().into_iter().flatten() {
        for violation in detail["fieldViolations"].as_array().into_iter().flatten() {
            if let Some(rejection) = classify_diagnostic(
                protocol,
                payload,
                violation["description"].as_str().unwrap_or_default(),
                "",
                violation["field"].as_str().unwrap_or_default(),
            ) {
                return Some(rejection);
            }
        }
    }
    None
}

fn classify_diagnostic(
    protocol: ApiProtocol,
    payload: &Value,
    message: &str,
    code: &str,
    param: &str,
) -> Option<Rejection> {
    let message = message.to_ascii_lowercase();
    let code = code.to_ascii_lowercase();
    let explicit_param = param.to_ascii_lowercase();
    let param = if explicit_param.is_empty() {
        [
            "unknown parameter:",
            "unrecognized parameter:",
            "unsupported parameter:",
            "unknown field:",
            "unrecognized request argument supplied:",
        ]
        .iter()
        .find_map(|&prefix| message.strip_prefix(prefix)?.split_whitespace().next())
        .unwrap_or_default()
    } else {
        &explicit_param
    };
    if business_error(&message) || business_error(&code) {
        return None;
    }
    let normalized = format!(" {} ", words(&message).collect::<Vec<_>>().join(" "));
    let unknown = has_word(
        &code,
        &[
            "unknown_parameter",
            "unrecognized_parameter",
            "extra_forbidden",
        ],
    ) || has_word(
        &message,
        &["unknown", "unrecognized", "unexpected", "extra_forbidden"],
    ) || mentions(
        &message,
        &["extra inputs", "extra fields", "cannot find field"],
    );
    let unknown_field = unknown
        || code == "unsupported_parameter"
        || mentions(&message, &["unsupported parameter", "unsupported field"]);
    let unsupported = unknown_field
        || code == "unsupported_value"
        || has_word(&message, &["unsupported", "unavailable"])
        || mentions(
            &message,
            &[
                "not supported",
                "not support",
                "not available",
                "not permitted",
                "not allowed",
                "不支持",
                "不允许",
            ],
        );
    let invalid_value = has_word(&code, &["invalid_value", "unsupported_value"])
        || mentions(
            &message,
            &[
                "invalid value",
                "unsupported value",
                "must be one of",
                "supported values",
            ],
        );
    let streaming = payload["stream"].as_bool() == Some(true);
    let scopes_to_streaming = mentions(
        &message,
        &[
            "while streaming",
            "when streaming",
            "for streaming",
            "with streaming",
            "in streaming mode",
            "when stream=true",
            "with stream=true",
        ],
    );
    let temperature_set = if protocol == ApiProtocol::Gemini {
        payload["generationConfig"].get("temperature").is_some()
    } else {
        payload.get("temperature").is_some()
    };
    let fields: &[(Feature, &[&str], bool)] = match protocol {
        ApiProtocol::OpenAiCompatible => &[
            (
                Feature::ReasoningEffort,
                &["reasoning_effort"],
                payload.get("reasoning_effort").is_some(),
            ),
            (
                Feature::EnableThinking,
                &["enable_thinking"],
                payload.get("enable_thinking").is_some(),
            ),
            (
                Feature::Stream,
                &["stream"],
                payload.get("stream").is_some(),
            ),
            (
                Feature::StreamOptions,
                &["stream_options", "include_usage"],
                payload.get("stream_options").is_some(),
            ),
            (
                Feature::PromptCacheKey,
                &["prompt_cache_key"],
                payload.get("prompt_cache_key").is_some(),
            ),
            (
                Feature::Tools,
                &[
                    "tools",
                    "tool_choice",
                    "tool_calls",
                    "function_calling",
                    "functions",
                ],
                payload.get("tools").is_some(),
            ),
        ],
        ApiProtocol::Anthropic => &[
            (
                Feature::CacheControl,
                &["cache_control"],
                payload["system"].is_array()
                    || payload["messages"].as_array().is_some_and(|messages| {
                        messages.iter().any(|message| {
                            message["content"].as_array().is_some_and(|blocks| {
                                blocks
                                    .last()
                                    .is_some_and(|block| block.get("cache_control").is_some())
                            })
                        })
                    }),
            ),
            (
                Feature::Thinking,
                &["thinking"],
                payload.get("thinking").is_some(),
            ),
            (
                Feature::Tools,
                &["tools", "tool_choice", "tool_use"],
                payload.get("tools").is_some(),
            ),
        ],
        ApiProtocol::Gemini => &[
            (
                Feature::ThinkingConfig,
                &[
                    "thinkingconfig",
                    "thinking_config",
                    "thinkingbudget",
                    "thinking_budget",
                ],
                payload["generationConfig"].get("thinkingConfig").is_some(),
            ),
            (
                Feature::Tools,
                &[
                    "tools",
                    "functiondeclarations",
                    "function_declarations",
                    "toolconfig",
                    "tool_config",
                    "functioncallingconfig",
                    "function_calling_config",
                ],
                payload.get("tools").is_some() || payload.get("toolConfig").is_some(),
            ),
        ],
    };
    for (field, names, present) in fields.iter().copied().chain(std::iter::once(
        (Feature::Temperature, &["temperature"][..], temperature_set),
    )) {
        if !present || !has_word(if param.is_empty() { &message } else { param }, names) {
            continue;
        }
        let invalid_effort = field == Feature::ReasoningEffort
            && mentions(
                &message,
                &["invalid reasoning_effort", "reasoning_effort is invalid"],
            );
        let stream_value =
            field == Feature::Stream && streaming && normalized.contains(" stream must be false ");
        if !unsupported && !invalid_value && !invalid_effort && !stream_value {
            continue;
        }
        if param.is_empty()
            && !invalid_effort
            && !stream_value
            && !names
                .iter()
                .any(|name| names_rejected_field(&normalized, name))
        {
            continue;
        }
        if field == Feature::ReasoningEffort && !unknown_field && (invalid_value || invalid_effort)
        {
            let value = payload["reasoning_effort"].as_str()?;
            let value = ["none", "low", "medium", "high", "xhigh", "max"]
                .into_iter()
                .find(|&candidate| candidate == value)?;
            return Some(Rejection::EffortValue(
                value,
                scopes_to_streaming && streaming,
            ));
        }
        if field == Feature::Stream && streaming && !unknown_field {
            return Some(Rejection::Streaming);
        }
        return Some(
            if scopes_to_streaming && streaming && field != Feature::Stream {
                Rejection::StreamingField(field)
            } else {
                Rejection::Field(field)
            },
        );
    }
    if (payload.get("tools").is_some() || payload.get("toolConfig").is_some())
        && unsupported
        && mentions(
            &message,
            &[
                "tool use",
                "tool calling",
                "tool_use",
                "function calling",
                "function call",
                "函数调用",
                "工具调用",
                "不支持工具",
                "不支持 tools",
            ],
        )
    {
        return Some(if scopes_to_streaming && streaming {
            Rejection::StreamingField(Feature::Tools)
        } else {
            Rejection::Field(Feature::Tools)
        });
    }
    if protocol == ApiProtocol::OpenAiCompatible
        && streaming
        && unsupported
        && param.is_empty()
        && ["streaming", "sse"]
            .iter()
            .any(|name| names_rejected_field(&normalized, name))
        && !scopes_to_streaming
    {
        return Some(Rejection::Streaming);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cache_key_varies_by_protocol_endpoint_and_model() {
        let endpoint = "https://gateway.example/v1";
        let original = key(ApiProtocol::OpenAiCompatible, endpoint, "model-a");
        assert_ne!(original, key(ApiProtocol::Anthropic, endpoint, "model-a"));
        assert_ne!(
            original,
            key(
                ApiProtocol::OpenAiCompatible,
                "https://gateway.example/v2",
                "model-a"
            )
        );
        assert_ne!(
            original,
            key(ApiProtocol::OpenAiCompatible, endpoint, "model-b")
        );
    }

    #[test]
    fn temperature_only_downgrades_a_memory_request_that_sent_it() {
        let diagnostic = r#"{"error":{"param":"temperature","code":"unsupported_value","message":"Only the default temperature is supported"}}"#;
        assert_eq!(classify(ApiProtocol::OpenAiCompatible, &json!({"temperature":0.1}), diagnostic),
            Some(Rejection::Field(Feature::Temperature)));
        assert_eq!(classify(ApiProtocol::OpenAiCompatible, &json!({"stream":true}), diagnostic), None);
        assert_eq!(classify(ApiProtocol::Gemini, &json!({"generationConfig":{"temperature":0.1}}), diagnostic),
            Some(Rejection::Field(Feature::Temperature)));
    }

    #[test]
    fn classifies_validation_fields_and_ignores_echoed_payloads_or_other_parameters() {
        let payload = json!({"reasoning_effort":"max", "stream":true});
        let classify_openai = |raw| classify(ApiProtocol::OpenAiCompatible, &payload, raw);
        assert_eq!(
            classify_openai(
                r#"{"detail":[{"type":"extra_forbidden","loc":["body","stream"],"msg":"Extra inputs are not permitted","input":true}]}"#
            ),
            Some(Rejection::Field(Feature::Stream))
        );
        for raw in [
            r#"{"detail":[{"type":"value_error","loc":["body","temperature"],"msg":"Unsupported temperature","input":{"content":"Unsupported reasoning_effort"}}]}"#,
            "Unsupported temperature when reasoning_effort is enabled",
            "Invalid context length: max; reasoning_effort is unsupported for context overflow",
            r#"{"error":{"message":"Invalid request","input":{"content":"Unsupported stream"}}"#,
        ] {
            assert_eq!(classify_openai(raw), None, "{raw}");
        }
        let payload = json!({"generationConfig":{"thinkingConfig":{"thinkingBudget":0}}});
        assert_eq!(
            classify(
                ApiProtocol::Gemini,
                &payload,
                r#"{"error":{"code":400,"message":"Invalid request","details":[{"fieldViolations":[{"field":"generation_config.thinking_config","description":"Extra field is not supported"}]}]}}"#
            ),
            Some(Rejection::Field(Feature::ThinkingConfig))
        );
        let payload = json!({"system":[{"type":"text","text":"persona","cache_control":{"type":"ephemeral"}}]});
        assert_eq!(
            classify(
                ApiProtocol::Anthropic,
                &payload,
                "Unknown parameter: 'system[0].cache_control'."
            ),
            Some(Rejection::Field(Feature::CacheControl))
        );
    }

    #[test]
    fn expires_each_rejection_and_evicts_oldest_at_capacity() {
        let mut cache = CapabilityCache::default();
        let first = Instant::now();
        let addon = Rejection::Field(Feature::EnableThinking);
        let later = Rejection::Field(Feature::ReasoningEffort);
        cache.record(0, addon, first);
        cache.record(0, later, first + Duration::from_secs(1));
        assert_eq!(cache.lookup(0, first + TTL), [later]);
        for key in 1..=MAX_REJECTIONS as u64 {
            cache.record(key, later, first + TTL);
        }
        assert!(cache.lookup(0, first + TTL).is_empty());
        assert_eq!(cache.0.len(), MAX_REJECTIONS);
    }

    #[test]
    fn gemini_classifies_tool_config_rejections_with_or_without_tools_field() {
        let tool_config_only = json!({
            "toolConfig": {
                "functionCallingConfig": {
                    "mode": "NONE"
                }
            }
        });
        for raw in [
            r#"{"error":{"code":400,"message":"Unknown name \"toolConfig\": Cannot find field."}}"#,
            r#"{"error":{"code":400,"message":"Invalid request","details":[{"fieldViolations":[{"field":"tool_config.function_calling_config","description":"Unknown field"}]}]}}"#,
            r#"{"error":{"code":400,"message":"functionCallingConfig is not supported"}}"#,
            r#"{"error":{"code":400,"message":"function_calling_config is unsupported"}}"#,
            r#"{"error":{"code":400,"message":"Function calling is not supported for this model"}}"#,
        ] {
            assert_eq!(
                classify(ApiProtocol::Gemini, &tool_config_only, raw),
                Some(Rejection::Field(Feature::Tools)),
                "{raw}"
            );
        }
        assert_eq!(
            classify(
                ApiProtocol::Gemini,
                &json!({"contents": []}),
                r#"{"error":{"code":400,"message":"Unknown name \"toolConfig\": Cannot find field."}}"#
            ),
            None
        );
    }
}
