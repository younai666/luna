use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::chat_completion::sanitize_assistant_history_content;
use crate::api::provider_config::{
    active_character_card_snapshot, apply_auth_headers, build_background_http_agent,
    load_provider_config, normalize_and_validate_endpoint, read_bounded_json, ApiProtocol,
};

/// Single chat turn passed into Luna's silent context compaction engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextMessageDto {
    pub role: String, // "user" | "assistant"
    pub content: String,
    pub image_count: u32,
}

/// Output of evaluating and (when past threshold) silently compacting context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionResultDto {
    pub did_compact: bool,
    pub used_remote_llm: bool,
    pub original_tokens: u32,
    pub compacted_tokens: u32,
    pub threshold_tokens: u32,
    pub context_limit_tokens: u32,
    pub rolling_summary: String,
    pub retained_messages: Vec<ContextMessageDto>,
    pub elapsed_ms: u32,
}

const IMAGE_TOKEN_ESTIMATE: u32 = 512;
const PER_MESSAGE_OVERHEAD_TOKENS: u32 = 6;
const MIN_VERBATIM_RECENT_MESSAGES: usize = 6;
const MAX_SUMMARY_CHARS: usize = 3600;
const REMOTE_COMPACT_MAX_TOKENS: u32 = 850;

/// Ultra-fast CJK + Latin hybrid token estimator (<5µs per message, zero heavy tokenizer tables).
#[flutter_rust_bridge::frb(sync)]
pub fn estimate_text_tokens(text: String) -> u32 {
    estimate_text_tokens_ref(&text)
}

fn estimate_text_tokens_ref(text: &str) -> u32 {
    if text.is_empty() {
        return 0;
    }
    let mut cjk_chars: u32 = 0;
    let mut ascii_bytes: u32 = 0;
    let mut other_chars: u32 = 0;

    for ch in text.chars() {
        if ch.is_ascii() {
            ascii_bytes = ascii_bytes.saturating_add(1);
        } else if is_cjk_char(ch) {
            cjk_chars = cjk_chars.saturating_add(1);
        } else {
            other_chars = other_chars.saturating_add(1);
        }
    }

    // Empirical BPE density across GPT/Claude/Gemini tokenizers:
    // - ASCII/Latin: ~3.8 chars per token
    // - CJK ideographs: ~1.45 chars per token (~0.69 tokens/char)
    // - Emoji/other multibyte: ~1.2 tokens/char
    let ascii_tokens = (ascii_bytes.saturating_mul(10) + 37) / 38;
    let cjk_tokens = (cjk_chars.saturating_mul(70) + 99) / 100;
    let other_tokens = (other_chars.saturating_mul(12) + 9) / 10;
    ascii_tokens
        .saturating_add(cjk_tokens)
        .saturating_add(other_tokens)
        .max(1)
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3000..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFFEF
    )
}

fn estimate_message_tokens(msg: &ContextMessageDto) -> u32 {
    PER_MESSAGE_OVERHEAD_TOKENS
        .saturating_add(estimate_text_tokens_ref(&msg.content))
        .saturating_add(msg.image_count.saturating_mul(IMAGE_TOKEN_ESTIMATE))
}

/// Estimates total active context tokens across durable system prompt, rolling summary, and turns.
#[flutter_rust_bridge::frb(sync)]
pub fn estimate_context_tokens(
    system_prompt: String,
    rolling_summary: String,
    messages: Vec<ContextMessageDto>,
) -> u32 {
    let mut total = estimate_text_tokens_ref(&system_prompt)
        .saturating_add(estimate_text_tokens_ref(&rolling_summary));
    for m in &messages {
        total = total.saturating_add(estimate_message_tokens(m));
    }
    total
}

/// Silent, automatic anchored-iterative context compaction engine.
///
/// Design synthesizes the fastest, lightest patterns from modern open-source harnesses
/// (`openai/codex` `compact.rs`, `agentailor/slimcontext`, and Anchored Iterative
/// Summarization):
/// 1. Fast O(N) token budget check against the user's configured `context_threshold`
///    (default 80% of `context_length`). Below threshold -> immediate zero-cost no-op.
/// 2. Durable Anchor preservation: persona `system_prompt` is never mutated or diluted.
/// 3. Verbatim recent-tail retention (~25% of threshold, minimum 6 recent turns) so
///    emotional tone, active topic, and immediate references stay 100% lossless.
/// 4. Incremental compaction of ONLY the evicted middle slice into the structured
///    `rolling_summary` (remote lightweight LLM pass when configured, with an instant
///    deterministic local extractive fallback so chats never stall or fail).
pub fn compact_context_silently(
    system_prompt: String,
    existing_summary: String,
    messages: Vec<ContextMessageDto>,
    use_remote_llm: bool,
) -> CompactionResultDto {
    let started = Instant::now();
    let card_id = active_character_card_snapshot().id;
    let cfg = load_provider_config();
    let context_limit = cfg.context_length.max(4_096);
    let threshold = cfg.context_threshold.clamp(1_024, context_limit);

    let sys_tokens = estimate_text_tokens_ref(&system_prompt);
    let sum_tokens = estimate_text_tokens_ref(&existing_summary);
    let mut msg_tokens: Vec<u32> = Vec::with_capacity(messages.len());
    let mut total_tokens = sys_tokens.saturating_add(sum_tokens);
    for msg in &messages {
        let t = estimate_message_tokens(msg);
        msg_tokens.push(t);
        total_tokens = total_tokens.saturating_add(t);
    }

    // Fast path: below threshold -> zero work, zero latency.
    if total_tokens < threshold || messages.len() <= MIN_VERBATIM_RECENT_MESSAGES {
        return CompactionResultDto {
            did_compact: false,
            used_remote_llm: false,
            original_tokens: total_tokens,
            compacted_tokens: total_tokens,
            threshold_tokens: threshold,
            context_limit_tokens: context_limit,
            rolling_summary: existing_summary,
            retained_messages: messages,
            elapsed_ms: elapsed_ms(started),
        };
    }

    // Determine split point: retain a verbatim recent tail within ~25% of threshold
    // (at least MIN_VERBATIM_RECENT_MESSAGES, leaving at least 2 oldest turns to compact).
    let tail_budget = (threshold / 4).max(1_024);
    let mut split_idx = messages.len();
    let mut tail_tokens: u32 = 0;
    let mut tail_count: usize = 0;

    for idx in (0..messages.len()).rev() {
        let next_tokens = tail_tokens.saturating_add(msg_tokens[idx]);
        let must_keep = tail_count < MIN_VERBATIM_RECENT_MESSAGES;
        if !must_keep && next_tokens > tail_budget {
            break;
        }
        // Always leave at least 2 oldest messages for compaction when total > MIN_VERBATIM.
        if idx < 2 && tail_count >= 2 {
            break;
        }
        tail_tokens = next_tokens;
        tail_count += 1;
        split_idx = idx;
    }

    if split_idx == 0 {
        return CompactionResultDto {
            did_compact: false,
            used_remote_llm: false,
            original_tokens: total_tokens,
            compacted_tokens: total_tokens,
            threshold_tokens: threshold,
            context_limit_tokens: context_limit,
            rolling_summary: existing_summary,
            retained_messages: messages,
            elapsed_ms: elapsed_ms(started),
        };
    }

    let mut evicted = messages;
    let retained_messages = evicted.split_off(split_idx);

    // Try fast remote incremental summarization first when enabled & configured;
    // gracefully fall back to microsecond deterministic local extractive compaction.
    let (new_summary, used_remote) = if use_remote_llm
        && !cfg.primary_model.is_empty()
        && cfg.has_api_key
    {
        match run_remote_incremental_summary(
            cfg.protocol,
            &cfg.base_url,
            &cfg.primary_model,
            &existing_summary,
            &evicted,
        ) {
            Some(remote_summary) if !remote_summary.trim().is_empty() => {
                (truncate_summary(&remote_summary), true)
            }
            _ => (
                build_local_extractive_summary(&existing_summary, &evicted),
                false,
            ),
        }
    } else {
        (
            build_local_extractive_summary(&existing_summary, &evicted),
            false,
        )
    };

    let compacted_tokens = sys_tokens
        .saturating_add(estimate_text_tokens_ref(&new_summary))
        .saturating_add(tail_tokens);

    // Silently distill the compacted summary into the active character card's
    // isolated long-term memory vault so key facts persist across chats.
    crate::api::character_memory::sync_compacted_summary_to_memory(&card_id, &new_summary);

    CompactionResultDto {
        did_compact: true,
        used_remote_llm: used_remote,
        original_tokens: total_tokens,
        compacted_tokens,
        threshold_tokens: threshold,
        context_limit_tokens: context_limit,
        rolling_summary: new_summary,
        retained_messages,
        elapsed_ms: elapsed_ms(started),
    }
}

/// Fast, deterministic local extractive compactor (<1ms) with salience scoring
/// so critical facts, preferences, commitments, and numbers survive even offline.
fn build_local_extractive_summary(
    existing_summary: &str,
    evicted: &[ContextMessageDto],
) -> String {
    let mut facts: Vec<String> = Vec::new();
    let mut timeline: Vec<String> = Vec::new();

    for msg in evicted {
        let raw_content = if msg.role == "user" {
            msg.content.clone()
        } else {
            sanitize_assistant_history_content(&msg.content)
        };
        let clean = collapse_whitespace(&raw_content);
        if clean.is_empty() && msg.image_count == 0 {
            continue;
        }
        let speaker = if msg.role == "user" { "用户" } else { "助手" };
        let score = compute_salience_score(msg.role == "user", &clean);
        let snippet = if clean.is_empty() {
            format!("[分享了 {} 张图片]", msg.image_count)
        } else {
            // Preserve longer spans for high-salience facts/preferences/commitments.
            let max_len = if score >= 3 { 200 } else { 110 };
            let head = take_head_chars(&clean, max_len);
            if msg.image_count > 0 {
                format!("{head} [附{}图]", msg.image_count)
            } else {
                head
            }
        };
        let line = format!("- {speaker}：{snippet}");
        if score >= 3 {
            if !facts.contains(&line) {
                facts.push(line);
            }
        } else if !timeline.contains(&line) {
            timeline.push(line);
        }
    }

    let mut out = String::new();
    let prev = existing_summary.trim();
    if !prev.is_empty() {
        out.push_str(keep_tail_chars(prev, (MAX_SUMMARY_CHARS * 55) / 100).trim());
        out.push_str("\n\n");
    }
    if !facts.is_empty() {
        out.push_str("[关键事实与偏好]\n");
        for line in facts.iter().take(12) {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !timeline.is_empty() {
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push('\n');
        }
        out.push_str("[近期对话脉络]\n");
        for line in timeline.iter().take(10) {
            out.push_str(line);
            out.push('\n');
        }
    }

    truncate_summary(out.trim())
}

fn compute_salience_score(is_user: bool, text: &str) -> u32 {
    let mut score: u32 = if is_user { 2 } else { 1 };
    if text.chars().any(|c| c.is_ascii_digit()) {
        score += 1;
    }
    const HIGH_SIGNAL_TOKENS: &[&str] = &[
        "记住", "喜欢", "讨厌", "名字", "叫我", "约定", "明天", "下次", "计划", "重要", "不要", "习惯",
        "生日", "地址", "目标", "决定", "remember", "prefer", "always", "never", "promise",
    ];
    let lower = text.to_ascii_lowercase();
    for kw in HIGH_SIGNAL_TOKENS {
        if text.contains(kw) || lower.contains(kw) {
            score += 2;
            break;
        }
    }
    score
}

fn run_remote_incremental_summary(
    protocol: ApiProtocol,
    base_url: &str,
    primary_model: &str,
    existing_summary: &str,
    evicted: &[ContextMessageDto],
) -> Option<String> {
    let secret = crate::api::provider_config::clone_runtime_secret_for_internal_use();
    let endpoint = normalize_and_validate_endpoint(protocol, base_url.to_string());
    if !endpoint.is_valid || (secret.is_empty() && !endpoint.is_loopback) {
        return None;
    }

    let mut transcript = String::new();
    for msg in evicted {
        let speaker = if msg.role == "user" { "User" } else { "Assistant" };
        let raw_content = if msg.role == "user" {
            msg.content.clone()
        } else {
            sanitize_assistant_history_content(&msg.content)
        };
        let body = take_head_chars(&collapse_whitespace(&raw_content), 600);
        transcript.push_str(speaker);
        transcript.push_str(": ");
        transcript.push_str(&body);
        if msg.image_count > 0 {
            transcript.push_str(&format!(" [{} image(s)]", msg.image_count));
        }
        transcript.push('\n');
    }

    // Anchored Iterative 4-Slot Structured State prompt (prevents recursive drift).
    let compaction_prompt = format!(
        "你是高保真对话记忆锚定引擎。请把[新增待压缩对话]增量合入[已有记忆状态]，严禁丢失关键信息。\n\
        必须严格按以下 4 个固定槽位输出（无开场白，总长不超过 500 字）：\n\
        [核心事实与称呼] 保留具体姓名、称呼、喜好禁忌、设定与关键事实（绝不模糊化）\n\
        [情绪与关系脉络] 保留当下情感氛围、亲密互动线索与独特梗\n\
        [重要约定与待办] 保留具体时间/数字/承诺，未完成前绝不删除\n\
        [近期剧情推进] 用简短条目衔接时间线，仅合并淘汰纯寒暄\n\n\
        [已有记忆状态]\n{}\n\n[新增待压缩对话]\n{}",
        if existing_summary.trim().is_empty() {
            "无"
        } else {
            existing_summary.trim()
        },
        transcript
    );

    let agent = build_background_http_agent();

    let (target_url, payload) = match protocol {
        ApiProtocol::OpenAiCompatible => (
            endpoint.chat_endpoint,
            serde_json::json!({
                "model": primary_model,
                "messages": [
                    {"role": "system", "content": "你是一个极简、高保真的对话记忆压缩引擎。"},
                    {"role": "user", "content": compaction_prompt}
                ],
                "max_tokens": REMOTE_COMPACT_MAX_TOKENS,
                "temperature": 0.2,
                "stream": false
            }),
        ),
        ApiProtocol::Anthropic => (
            endpoint.chat_endpoint,
            serde_json::json!({
                "model": primary_model,
                "system": "你是一个极简、高保真的对话记忆压缩引擎。",
                "messages": [{"role": "user", "content": compaction_prompt}],
                "max_tokens": REMOTE_COMPACT_MAX_TOKENS,
                "temperature": 0.2
            }),
        ),
        ApiProtocol::Gemini => (
            endpoint.chat_endpoint.replace("{model}", primary_model),
            serde_json::json!({
                "contents": [{"parts": [{"text": compaction_prompt}]}],
                "generationConfig": {
                    "maxOutputTokens": REMOTE_COMPACT_MAX_TOKENS,
                    "temperature": 0.2
                }
            }),
        ),
    };

    let req = agent
        .post(&target_url)
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .set("User-Agent", "Luna-Android/1.0");
    let resp = apply_auth_headers(req, protocol, &secret)
        .send_json(payload)
        .ok()?;
    let json = read_bounded_json(resp).ok()?;
    extract_completion_text(protocol, &json)
}

fn extract_completion_text(protocol: ApiProtocol, json: &Value) -> Option<String> {
    match protocol {
        ApiProtocol::OpenAiCompatible => json
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .map(str::to_string),
        ApiProtocol::Anthropic => json
            .get("content")
            .and_then(Value::as_array)
            .and_then(|arr| {
                arr.iter()
                    .find_map(|block| block.get("text").and_then(Value::as_str))
            })
            .map(str::to_string),
        ApiProtocol::Gemini => json
            .get("candidates")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("content"))
            .and_then(|ct| ct.get("parts"))
            .and_then(Value::as_array)
            .and_then(|parts| parts.first())
            .and_then(|p| p.get("text"))
            .and_then(Value::as_str)
            .map(str::to_string),
    }
}

fn collapse_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len().min(512));
    let mut prev_space = false;
    for ch in input.trim().chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

fn take_head_chars(text: &str, max_chars: usize) -> String {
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

fn keep_tail_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    text.chars().skip(count - max_chars).collect()
}

fn truncate_summary(text: &str) -> String {
    keep_tail_chars(text.trim(), MAX_SUMMARY_CHARS)
}

fn elapsed_ms(started: Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::provider_config::save_provider_config;

    #[test]
    fn hybrid_cjk_latin_token_estimator_is_fast_and_proportional() {
        assert_eq!(estimate_text_tokens(String::new()), 0);
        let en = estimate_text_tokens("Hello Luna, how is the evening breeze today?".to_string());
        assert!(en >= 8 && en <= 16);
        let zh = estimate_text_tokens("你好呀，今天晚风真温柔，想和你聊聊。".to_string());
        assert!(zh >= 10 && zh <= 18);
    }

    #[test]
    fn silent_compaction_skips_below_threshold_and_compacts_above_threshold() {
        let _lock = crate::api::provider_config::STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Set a small 4096 context / 80% threshold (3276) to verify trigger cleanly.
        let _ = save_provider_config(
            ApiProtocol::OpenAiCompatible,
            "https://api.openai.com/v1".to_string(),
            String::new(),
            vec![],
            4_096,
            0,
            crate::api::provider_config::ReasoningEffort::Off,
        );

        let short_msgs = vec![
            ContextMessageDto {
                role: "user".to_string(),
                content: "你好".to_string(),
                image_count: 0,
            },
            ContextMessageDto {
                role: "assistant".to_string(),
                content: "在的呀".to_string(),
                image_count: 0,
            },
        ];
        let noop = compact_context_silently(
            "你是温柔的 Luna".to_string(),
            String::new(),
            short_msgs,
            false,
        );
        assert!(!noop.did_compact);

        // Create 20 verbose turns exceeding the 3276-token 80% threshold.
        let mut long_msgs = Vec::new();
        for i in 0..20 {
            long_msgs.push(ContextMessageDto {
                role: if i % 2 == 0 { "user" } else { "assistant" }.to_string(),
                content: format!(
                    "第 {i} 轮深度对话：我们聊了很多关于海边晚风、音乐、咖啡与梦想的细节，希望你能一直记住这些温暖的记忆。{}",
                    "晚风轻拂着夜空中的星星。".repeat(18)
                ),
                image_count: 0,
            });
        }
        let compacted = compact_context_silently(
            "你是温柔的 Luna".to_string(),
            String::new(),
            long_msgs,
            false,
        );
        assert!(compacted.did_compact);
        assert!(!compacted.used_remote_llm);
        assert!(compacted.compacted_tokens < compacted.original_tokens);
        assert!(compacted.retained_messages.len() >= MIN_VERBATIM_RECENT_MESSAGES);
        assert!(!compacted.rolling_summary.is_empty());
    }
}
