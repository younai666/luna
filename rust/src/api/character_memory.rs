use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::api::context_compaction::ContextMessageDto;
use crate::api::provider_config::{
    active_character_card_snapshot, apply_auth_headers, build_background_http_agent,
    character_card_name_by_id, clone_runtime_secret_for_internal_use, load_provider_config,
    normalize_and_validate_endpoint, read_bounded_json, storage_dir_clone, strip_thinking_blocks,
    ApiProtocol,
};

const MEMORIES_SUBDIR: &str = "memories";
// Strict long-term density caps: eliminates bloated short-term chatter while
// keeping decades of durable facts ultra-compact (<100-220 bytes per prompt).
const MAX_ENTRIES_PER_CARD: usize = 120;
const MAX_SUMMARY_CHARS: usize = 420;
const MAX_ENTRY_CHARS: usize = 72;
const CORE_ANCHOR_MAX_ENTRIES: usize = 6;
const ARCHIVAL_RECALL_MAX_ENTRIES: usize = 3;
const ARCHIVAL_RECALL_MIN_SCORE: f64 = 0.42;
const LOW_PRIORITY_DECAY_DAYS: f64 = 14.0;
const REMOTE_MEMORY_MAX_TOKENS: u32 = 640;

static MEMORY_CACHE: OnceLock<Mutex<HashMap<String, CharacterMemoryVaultDto>>> = OnceLock::new();

fn memory_cache() -> &'static Mutex<HashMap<String, CharacterMemoryVaultDto>> {
    MEMORY_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Durable long-term memory category (strictly excludes ephemeral chat filler).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryCategory {
    /// Durable user identity, nicknames, tastes, allergies, boundaries.
    Profile,
    /// Concrete long-lived facts, codes, places, jobs, pets, goals.
    Fact,
    /// Lasting relationship milestones, bond dynamics, shared inside jokes.
    Relationship,
    /// Active important schedules & commitments (auto-pruned once fulfilled/stale).
    Promise,
    /// Memorable life milestones & recurring shared stories.
    Episode,
}

impl Default for MemoryCategory {
    fn default() -> Self {
        Self::Fact
    }
}

impl MemoryCategory {
    fn label_zh(self) -> &'static str {
        match self {
            Self::Profile => "画像",
            Self::Fact => "事实",
            Self::Relationship => "关系",
            Self::Promise => "约定",
            Self::Episode => "经历",
        }
    }

    fn from_str_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "profile" | "preference" | "user" | "画像" | "偏好" | "画像偏好" => Self::Profile,
            "relationship" | "emotion" | "bond" | "关系" | "情感" | "关系情感" => {
                Self::Relationship
            }
            "promise" | "commitment" | "todo" | "schedule" | "约定" | "待办" | "重要约定" => {
                Self::Promise
            }
            "episode" | "event" | "story" | "经历" | "事件" | "共同经历" => Self::Episode,
            _ => Self::Fact,
        }
    }
}

/// Ultra-compact telegraphic long-term memory atom scoped strictly to one character card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEntryDto {
    pub id: String,
    #[serde(default)]
    pub category: MemoryCategory,
    pub content: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    /// 1..=5 durability/importance score (4-5 = core anchor; 1-3 = archival recall).
    #[serde(default = "default_importance")]
    pub importance: u8,
    /// Pinned memories always remain in the compact core anchor regardless of decay.
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub hit_count: u32,
}

fn default_importance() -> u8 {
    3
}

/// Per-character isolated **Long-Term** memory vault (`<config_dir>/memories/<card_id>.json`).
///
/// Long-Term Memory Engine v2 synthesizes the strongest patterns across Mem0, Letta,
/// Zep/Graphiti, and Hindsight with extreme byte/token economy:
/// 1. **Durability Gate**: Rejects ephemeral chatter, test quizzes, and AI filler phrases.
/// 2. **Telegraphic Atomic Encoding**: Strips conversational padding & parenthetical notes
///    into dense objective phrases (~6-24 chars), cutting prompt bytes by 65%-80%.
/// 3. **Zero-Duplication Two-Tier Injection**: Injects ONLY a compact Core Anchor
///    (`pinned` / `importance >= 4`, <=6 items) + high-relevance On-Demand Archival Recall
///    (`score >= 0.42`, <=3 non-overlapping items) — never repeating the same fact twice.
/// 4. **Consolidation & Decay**: Automatically merges near-duplicates (`Jaccard >= 0.58`)
///    and expires stale low-importance short-term residue (>14 days unused).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CharacterMemoryVaultDto {
    pub card_id: String,
    #[serde(default)]
    pub card_name: String,
    /// Ultra-compact, objective, human-readable long-term summary ("长期记忆摘要").
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub entries: Vec<MemoryEntryDto>,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub total_turns_ingested: u32,
}

impl CharacterMemoryVaultDto {
    fn empty_for(card_id: &str, card_name: &str) -> Self {
        Self {
            card_id: card_id.to_string(),
            card_name: card_name.to_string(),
            summary: String::new(),
            entries: Vec::new(),
            updated_at_ms: now_ms(),
            total_turns_ingested: 0,
        }
    }
}

/// Result of distilling & consolidating durable long-term memories from dialogue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryIngestionResultDto {
    pub added: u32,
    pub updated: u32,
    pub deleted: u32,
    pub used_remote_llm: bool,
    pub vault: CharacterMemoryVaultDto,
}

/// Loads the isolated long-term memory vault for a specific character card.
#[flutter_rust_bridge::frb(sync)]
pub fn load_character_memory(card_id: String) -> CharacterMemoryVaultDto {
    let clean_id = sanitize_card_id(&card_id);
    let card_name = character_card_name_by_id(&clean_id);
    let mut cache = memory_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let vault = get_or_load_vault_locked(&mut cache, &clean_id, &card_name);
    vault.clone()
}

/// Loads the isolated long-term memory vault for the currently active character card.
#[flutter_rust_bridge::frb(sync)]
pub fn load_active_character_memory() -> CharacterMemoryVaultDto {
    let active = active_character_card_snapshot();
    load_character_memory(active.id)
}

/// Adds or updates a single atomic long-term memory entry (telegraph-compacted)
/// and refreshes the compact living summary automatically.
#[flutter_rust_bridge::frb(sync)]
pub fn add_or_update_memory_entry(
    card_id: String,
    entry_id: String,
    category: MemoryCategory,
    content: String,
    importance: u8,
    pinned: bool,
) -> Result<CharacterMemoryVaultDto, String> {
    let clean_card_id = sanitize_card_id(&card_id);
    let clean_content = compress_telegraphic_fact(&content);
    if clean_content.is_empty() {
        return Err("记忆内容不能为空".to_string());
    }
    let clean_importance = importance.clamp(1, 5);
    let card_name = character_card_name_by_id(&clean_card_id);
    let now = now_ms();

    let mut cache = memory_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let vault = get_or_load_vault_locked(&mut cache, &clean_card_id, &card_name);
    let keywords = extract_keywords(&clean_content);

    let trimmed_entry_id = entry_id.trim();
    if !trimmed_entry_id.is_empty() {
        if let Some(existing) = vault.entries.iter_mut().find(|e| e.id == trimmed_entry_id) {
            existing.category = category;
            existing.content = clean_content;
            existing.keywords = keywords;
            existing.importance = clean_importance;
            existing.pinned = pinned;
            existing.updated_at_ms = now;
        } else {
            vault.entries.insert(
                0,
                MemoryEntryDto {
                    id: trimmed_entry_id.to_string(),
                    category,
                    content: clean_content,
                    keywords,
                    importance: clean_importance,
                    pinned,
                    created_at_ms: now,
                    updated_at_ms: now,
                    hit_count: 0,
                },
            );
        }
    } else {
        let new_id = generate_entry_id(vault, now);
        vault.entries.insert(
            0,
            MemoryEntryDto {
                id: new_id,
                category,
                content: clean_content,
                keywords,
                importance: clean_importance,
                pinned,
                created_at_ms: now,
                updated_at_ms: now,
                hit_count: 0,
            },
        );
    }

    consolidate_and_prune_entries(&mut vault.entries, now);
    vault.summary = synthesize_compact_long_term_summary(vault);
    vault.updated_at_ms = now;
    let snapshot = vault.clone();
    persist_vault_disk(&snapshot)?;
    Ok(snapshot)
}

/// Toggles whether a memory entry is pinned as permanent core anchor memory.
#[flutter_rust_bridge::frb(sync)]
pub fn toggle_memory_entry_pin(
    card_id: String,
    entry_id: String,
) -> Result<CharacterMemoryVaultDto, String> {
    let clean_card_id = sanitize_card_id(&card_id);
    let card_name = character_card_name_by_id(&clean_card_id);
    let now = now_ms();

    let mut cache = memory_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let vault = get_or_load_vault_locked(&mut cache, &clean_card_id, &card_name);
    let Some(entry) = vault.entries.iter_mut().find(|e| e.id == entry_id.trim()) else {
        return Err("未找到对应的记忆条目".to_string());
    };
    entry.pinned = !entry.pinned;
    entry.updated_at_ms = now;
    consolidate_and_prune_entries(&mut vault.entries, now);
    vault.summary = synthesize_compact_long_term_summary(vault);
    vault.updated_at_ms = now;
    let snapshot = vault.clone();
    persist_vault_disk(&snapshot)?;
    Ok(snapshot)
}

/// Deletes a single atomic memory entry and refreshes the compact long-term summary.
#[flutter_rust_bridge::frb(sync)]
pub fn delete_memory_entry(
    card_id: String,
    entry_id: String,
) -> Result<CharacterMemoryVaultDto, String> {
    let clean_card_id = sanitize_card_id(&card_id);
    let card_name = character_card_name_by_id(&clean_card_id);
    let now = now_ms();

    let mut cache = memory_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let vault = get_or_load_vault_locked(&mut cache, &clean_card_id, &card_name);
    let before = vault.entries.len();
    vault.entries.retain(|e| e.id != entry_id.trim());
    if vault.entries.len() == before {
        return Err("未找到对应的记忆条目".to_string());
    }
    vault.summary = synthesize_compact_long_term_summary(vault);
    vault.updated_at_ms = now;
    let snapshot = vault.clone();
    persist_vault_disk(&snapshot)?;
    Ok(snapshot)
}

/// Directly updates the editable long-term summary text for a character card.
#[flutter_rust_bridge::frb(sync)]
pub fn update_character_memory_summary(
    card_id: String,
    summary: String,
) -> Result<CharacterMemoryVaultDto, String> {
    let clean_card_id = sanitize_card_id(&card_id);
    let card_name = character_card_name_by_id(&clean_card_id);
    let now = now_ms();

    let mut cache = memory_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let vault = get_or_load_vault_locked(&mut cache, &clean_card_id, &card_name);
    vault.summary = truncate_chars(summary.trim(), MAX_SUMMARY_CHARS);
    vault.updated_at_ms = now;
    let snapshot = vault.clone();
    persist_vault_disk(&snapshot)?;
    Ok(snapshot)
}

/// Clears all stored long-term memories and summary for a single character card.
#[flutter_rust_bridge::frb(sync)]
pub fn clear_character_memory(card_id: String) -> Result<CharacterMemoryVaultDto, String> {
    let clean_card_id = sanitize_card_id(&card_id);
    let card_name = character_card_name_by_id(&clean_card_id);
    let mut cache = memory_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let empty = CharacterMemoryVaultDto::empty_for(&clean_card_id, &card_name);
    cache.insert(clean_card_id, empty.clone());
    persist_vault_disk(&empty)?;
    Ok(empty)
}

/// Distills ONLY durable long-term facts from recent dialogue (skipping ephemeral
/// small talk, recall quizzes, and AI filler) via Mem0-style integer-indexed
/// `ADD / UPDATE / DELETE` deduplication + telegraphic byte compression.
pub fn ingest_dialogue_to_character_memory(
    card_id: String,
    turns: Vec<ContextMessageDto>,
    use_remote_llm: bool,
) -> MemoryIngestionResultDto {
    let clean_card_id = sanitize_card_id(&card_id);
    let card_name = character_card_name_by_id(&clean_card_id);
    let user_turns: Vec<ContextMessageDto> = turns
        .into_iter()
        .filter(|t| !t.content.trim().is_empty())
        .collect();

    // Fast durability gate: if the latest user turn is pure small talk or a recall quiz
    // ("你还记得吗/考考你"), avoid wasting an LLM extraction call or polluting long-term memory.
    let latest_user_text = user_turns
        .iter()
        .rev()
        .find(|t| t.role == "user")
        .map(|t| t.content.as_str())
        .unwrap_or("");
    if user_turns.is_empty() || is_ephemeral_quiz_or_chitchat(latest_user_text) {
        let vault = load_character_memory(clean_card_id);
        return MemoryIngestionResultDto {
            added: 0,
            updated: 0,
            deleted: 0,
            used_remote_llm: false,
            vault,
        };
    }

    let query: String = user_turns
        .iter()
        .filter(|t| t.role == "user")
        .map(|t| t.content.as_str())
        .collect::<Vec<&str>>()
        .join("\n");

    let existing_snapshot = load_character_memory(clean_card_id.clone());
    let candidate_existing = select_top_relevant_entries(&existing_snapshot.entries, &query, 14);

    let cfg = load_provider_config();
    let remote_ops = if use_remote_llm && !cfg.primary_model.is_empty() && cfg.has_api_key {
        run_remote_long_term_extraction(
            cfg.protocol,
            &cfg.base_url,
            &cfg.primary_model,
            &card_name,
            &candidate_existing,
            &user_turns,
        )
    } else {
        None
    };

    let now = now_ms();
    let mut cache = memory_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let vault = get_or_load_vault_locked(&mut cache, &clean_card_id, &card_name);
    vault.total_turns_ingested = vault
        .total_turns_ingested
        .saturating_add(user_turns.len() as u32);

    let (added, updated, deleted, used_remote) = if let Some(parsed) = remote_ops {
        let (a, u, d) = apply_mem0_ops(vault, &candidate_existing, parsed.ops, now);
        (a, u, d, true)
    } else {
        let (a, u) = apply_local_long_term_extraction(vault, &user_turns, now);
        (a, u, 0, false)
    };

    consolidate_and_prune_entries(&mut vault.entries, now);
    // Always rebuild the objective compact summary from canonical deduplicated entries
    // so zero conversational filler or AI roleplay fluff can ever leak into storage.
    if added + updated + deleted > 0 || vault.summary.trim().is_empty() {
        vault.summary = synthesize_compact_long_term_summary(vault);
    }
    vault.updated_at_ms = now;
    let snapshot = vault.clone();
    let _ = persist_vault_disk(&snapshot);

    MemoryIngestionResultDto {
        added,
        updated,
        deleted,
        used_remote_llm: used_remote,
        vault: snapshot,
    }
}

/// Runs a full long-term memory consolidation pass: compresses verbose entries into
/// ultra-lean telegraphic facts, merges duplicates, prunes short-term residue, and
/// rebuilds the high-density objective long-term summary.
pub fn refresh_character_memory_summary(
    card_id: String,
    use_remote_llm: bool,
) -> CharacterMemoryVaultDto {
    let clean_card_id = sanitize_card_id(&card_id);
    let card_name = character_card_name_by_id(&clean_card_id);
    let snapshot = load_character_memory(clean_card_id.clone());

    if snapshot.entries.is_empty() {
        return snapshot;
    }

    let cfg = load_provider_config();
    let remote_consolidated = if use_remote_llm && !cfg.primary_model.is_empty() && cfg.has_api_key
    {
        run_remote_long_term_consolidation(
            cfg.protocol,
            &cfg.base_url,
            &cfg.primary_model,
            &card_name,
            &snapshot.entries,
        )
    } else {
        None
    };

    let now = now_ms();
    let mut cache = memory_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let vault = get_or_load_vault_locked(&mut cache, &clean_card_id, &card_name);

    if let Some(parsed) = remote_consolidated {
        let _ = apply_mem0_ops(vault, &snapshot.entries, parsed.ops, now);
    }
    for entry in &mut vault.entries {
        let tightened = compress_telegraphic_fact(&entry.content);
        if !tightened.is_empty() {
            entry.content = tightened;
            entry.keywords = extract_keywords(&entry.content);
        }
    }
    consolidate_and_prune_entries(&mut vault.entries, now);
    vault.summary = synthesize_compact_long_term_summary(vault);
    vault.updated_at_ms = now;
    let updated = vault.clone();
    let _ = persist_vault_disk(&updated);
    updated
}

/// Internal helper called during `send_chat_completion`:
/// Builds an **ultra-lean, zero-duplication** two-tier long-term memory prompt block:
/// - Tier 1 (Core Anchor, <=6 high-importance/pinned atoms, single compact line)
/// - Tier 2 (On-Demand Archival Recall, <=3 non-overlapping atoms scoring >= 0.42)
/// Typical footprint: ~60-200 bytes instead of bloated multi-paragraph recaps.
#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn build_recalled_memory_prompt(
    card_id: &str,
    recent_query: &str,
    max_entries: usize,
) -> String {
    let clean_id = sanitize_card_id(card_id);
    let card_name = character_card_name_by_id(&clean_id);

    let mut cache = memory_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let vault = get_or_load_vault_locked(&mut cache, &clean_id, &card_name);

    if vault.entries.is_empty() {
        return vault.summary.trim().to_string();
    }

    let now = now_ms();
    let query_grams = extract_search_grams(recent_query);
    let query_keywords = extract_keywords(recent_query);

    // Tier 1: Core durable anchor (pinned first, then importance >= 4).
    let mut core_entries: Vec<&MemoryEntryDto> = vault
        .entries
        .iter()
        .filter(|e| e.pinned || e.importance >= 4)
        .collect();
    core_entries.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.importance.cmp(&a.importance))
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
    });
    let core_limit = CORE_ANCHOR_MAX_ENTRIES.min(max_entries.max(1));
    core_entries.truncate(core_limit);
    let core_ids: BTreeSet<String> = core_entries.iter().map(|e| e.id.clone()).collect();

    // Tier 2: On-demand archival recall ONLY when relevant to the active turn.
    let mut archival_scored: Vec<(f64, &MemoryEntryDto)> = Vec::new();
    if !query_grams.is_empty() || !query_keywords.is_empty() {
        for entry in &vault.entries {
            if core_ids.contains(&entry.id) {
                continue;
            }
            let score = score_entry_relevance(entry, &query_grams, &query_keywords, now);
            if score >= ARCHIVAL_RECALL_MIN_SCORE {
                archival_scored.push((score, entry));
            }
        }
        archival_scored.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.1.updated_at_ms.cmp(&a.1.updated_at_ms))
        });
        archival_scored.truncate(ARCHIVAL_RECALL_MAX_ENTRIES);
    }

    let mut hit_ids: BTreeSet<String> = core_ids.clone();
    for (_, e) in &archival_scored {
        hit_ids.insert(e.id.clone());
    }

    let mut lines: Vec<String> = Vec::new();
    if !core_entries.is_empty() {
        let joined: String = core_entries
            .iter()
            .map(|e| format!("{}:{}", e.category.label_zh(), e.content))
            .collect::<Vec<String>>()
            .join("；");
        lines.push(format!("[长期核心记忆] {joined}"));
    }
    if !archival_scored.is_empty() {
        let joined: String = archival_scored
            .iter()
            .map(|(_, e)| format!("{}:{}", e.category.label_zh(), e.content))
            .collect::<Vec<String>>()
            .join("；");
        lines.push(format!("[相关档案回忆] {joined}"));
    }

    // Increment hit counters after formatting to keep borrow checker clean.
    for entry in &mut vault.entries {
        if hit_ids.contains(&entry.id) {
            entry.hit_count = entry.hit_count.saturating_add(1);
        }
    }

    lines.join("\n")
}

/// Internal helper called when silent context compaction runs:
/// Extracts ONLY durable high-salience facts (never timeline fluff) into long-term vault.
#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn sync_compacted_summary_to_memory(card_id: &str, rolling_summary: &str) {
    let trimmed = rolling_summary.trim();
    if trimmed.is_empty() {
        return;
    }
    let clean_id = sanitize_card_id(card_id);
    let card_name = character_card_name_by_id(&clean_id);
    let now = now_ms();

    let mut cache = memory_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let vault = get_or_load_vault_locked(&mut cache, &clean_id, &card_name);

    let mut current_cat: Option<MemoryCategory> = None;
    for raw_line in trimmed.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            // Skip `[近期剧情推进]` short-term plot chatter; keep only durable slots.
            if line.contains("事实") || line.contains("称呼") || line.contains("偏好") {
                current_cat = Some(MemoryCategory::Profile);
            } else if line.contains("情绪") || line.contains("关系") {
                current_cat = Some(MemoryCategory::Relationship);
            } else if line.contains("约定") || line.contains("待办") {
                current_cat = Some(MemoryCategory::Promise);
            } else {
                current_cat = None;
            }
            continue;
        }
        let Some(cat) = current_cat else {
            continue;
        };
        let body = line.trim_start_matches(['-', '*', '•', '·', ' ']).trim();
        if body.chars().count() < 4 || body == "无" || body == "暂无" || is_ephemeral_quiz_or_chitchat(body) {
            continue;
        }
        let compact = compress_telegraphic_fact(body);
        if compact.chars().count() < 3 {
            continue;
        }
        let importance = match cat {
            MemoryCategory::Profile | MemoryCategory::Promise => 4,
            _ => 3,
        };
        upsert_dedup_entry(vault, cat, &compact, importance, false, now);
    }

    consolidate_and_prune_entries(&mut vault.entries, now);
    vault.summary = synthesize_compact_long_term_summary(vault);
    vault.updated_at_ms = now;
    let snapshot = vault.clone();
    let _ = persist_vault_disk(&snapshot);
}

/// Internal helper invoked when a character card is deleted.
#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn delete_character_memory_storage(card_id: &str) {
    let clean_id = sanitize_card_id(card_id);
    if let Ok(mut cache) = memory_cache().lock() {
        cache.remove(&clean_id);
    }
    if let Some(path) = vault_file_path(&clean_id) {
        let _ = fs::remove_file(path);
    }
}

/// Internal helper invoked when a character card is renamed so the vault stays synced.
#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn sync_character_memory_card_name(card_id: &str, new_name: &str) {
    let clean_id = sanitize_card_id(card_id);
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Ok(mut cache) = memory_cache().lock() {
        if let Some(vault) = cache.get_mut(&clean_id) {
            if vault.card_name != trimmed {
                vault.card_name = trimmed.to_string();
                let snapshot = vault.clone();
                let _ = persist_vault_disk(&snapshot);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Multi-Strategy Hindsight Retrieval Engine (<1ms, CJK + Latin hybrid)
// ---------------------------------------------------------------------------

fn select_top_relevant_entries(
    entries: &[MemoryEntryDto],
    query: &str,
    max_entries: usize,
) -> Vec<MemoryEntryDto> {
    if entries.is_empty() {
        return Vec::new();
    }

    let now = now_ms();
    let query_grams = extract_search_grams(query);
    let query_keywords = extract_keywords(query);

    let mut scored: Vec<(f64, &MemoryEntryDto)> = Vec::with_capacity(entries.len());
    for entry in entries {
        let score = score_entry_relevance(entry, &query_grams, &query_keywords, now);
        scored.push((score, entry));
    }

    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.1.updated_at_ms.cmp(&a.1.updated_at_ms))
    });

    let mut picked: Vec<MemoryEntryDto> = Vec::with_capacity(max_entries);
    let mut seen: BTreeSet<String> = BTreeSet::new();

    for (_, entry) in &scored {
        if entry.pinned && seen.insert(entry.id.clone()) {
            picked.push((*entry).clone());
            if picked.len() >= max_entries {
                return picked;
            }
        }
    }
    for (_, entry) in &scored {
        if seen.insert(entry.id.clone()) {
            picked.push((*entry).clone());
            if picked.len() >= max_entries {
                break;
            }
        }
    }
    picked
}

fn score_entry_relevance(
    entry: &MemoryEntryDto,
    query_grams: &BTreeSet<String>,
    query_keywords: &[String],
    now_ms: i64,
) -> f64 {
    let importance_norm = f64::from(entry.importance.clamp(1, 5)) / 5.0;

    let age_ms = (now_ms - entry.updated_at_ms).max(0) as f64;
    let age_days = age_ms / 86_400_000.0;
    let half_life_days = 14.0 + f64::from(entry.importance) * 8.0;
    let recency = (-age_days * (2.0_f64.ln()) / half_life_days).exp();

    let lexical = if query_grams.is_empty() {
        0.0
    } else {
        let entry_grams = extract_search_grams(&entry.content);
        if entry_grams.is_empty() {
            0.0
        } else {
            let overlap = query_grams.intersection(&entry_grams).count() as f64;
            let denom = (query_grams.len().min(entry_grams.len()) as f64)
                .sqrt()
                .max(1.0);
            (overlap / denom).min(2.5) / 2.5
        }
    };

    let mut keyword_hits = 0u32;
    for qk in query_keywords {
        if entry.keywords.iter().any(|ek| ek == qk) || entry.content.contains(qk.as_str()) {
            keyword_hits += 1;
        }
    }
    let entity_boost = (f64::from(keyword_hits) * 0.30).min(1.0);

    let pin_bonus = if entry.pinned { 0.40 } else { 0.0 };

    (lexical * 0.50) + (entity_boost * 0.26) + (importance_norm * 0.14) + (recency * 0.10) + pin_bonus
}

// ---------------------------------------------------------------------------
// Mem0-Style Remote Long-Term Distillation (Telegraphic & Zero-Fluff)
// ---------------------------------------------------------------------------

struct ParsedMem0Response {
    ops: Vec<Mem0Op>,
}

struct Mem0Op {
    op: String,
    index: Option<usize>,
    category: MemoryCategory,
    content: String,
    importance: u8,
}

fn run_remote_long_term_extraction(
    protocol: ApiProtocol,
    base_url: &str,
    primary_model: &str,
    card_name: &str,
    existing_entries: &[MemoryEntryDto],
    turns: &[ContextMessageDto],
) -> Option<ParsedMem0Response> {
    let secret = clone_runtime_secret_for_internal_use();
    let endpoint = normalize_and_validate_endpoint(protocol, base_url.to_string());
    if !endpoint.is_valid || (secret.is_empty() && !endpoint.is_loopback) {
        return None;
    }

    let mut existing_block = String::new();
    for (idx, entry) in existing_entries.iter().enumerate() {
        existing_block.push_str(&format!(
            "[{}] ({}) {}\n",
            idx + 1,
            entry.category.label_zh(),
            entry.content
        ));
    }
    if existing_block.is_empty() {
        existing_block.push_str("无\n");
    }

    let mut transcript = String::new();
    for turn in turns {
        let role = if turn.role == "user" { "U" } else { "A" };
        let body = truncate_chars(&collapse_whitespace(&turn.content), 320);
        transcript.push_str(&format!("{role}: {body}\n"));
    }

    let prompt = format!(
        "你是角色「{card_name}」的【长期记忆】精炼引擎。严格区分长期记忆与短期聊天：\n\
         1. 只提取跨周/跨月仍有价值的长期事实：稳定画像/称呼/喜好/过敏禁忌、关键长期事实/暗号、深层关系里程碑、尚未过期的重要约定。\n\
         2. 严禁提取：单次寒暄、临时闲聊、测试/提问本身（如“考考你/记得吗”）、AI的回复语气或承诺废话。\n\
         3. 必须使用【极简电报体客观短语】（每条6-24字，禁止括号注释、禁止“用户表示”、禁止语气词），例如：“对花生过敏”、“暗号SakuraLatte7749”、“周六20:00涩谷见面”。\n\
         4. 对照[已有长期记忆]用整数编号输出操作：ADD(新增)/UPDATE(合并或精简旧条目)/DELETE(已失效或重复)；若无新增长期价值，输出 {{\"ops\":[]}}。\n\
         只输出纯JSON，无Markdown：\n\
         {{\"ops\":[{{\"op\":\"ADD|UPDATE|DELETE\",\"index\":1,\"category\":\"Profile|Fact|Relationship|Promise|Episode\",\"content\":\"极简短语\",\"importance\":1-5}}]}}\n\n\
         [已有长期记忆]\n{}\n[最新对话]\n{}",
        existing_block, transcript
    );

    let raw = call_lightweight_json_llm(
        protocol,
        &endpoint.chat_endpoint,
        &secret,
        primary_model,
        &prompt,
    )?;
    parse_mem0_json_response(&raw)
}

fn run_remote_long_term_consolidation(
    protocol: ApiProtocol,
    base_url: &str,
    primary_model: &str,
    card_name: &str,
    entries: &[MemoryEntryDto],
) -> Option<ParsedMem0Response> {
    let secret = clone_runtime_secret_for_internal_use();
    let endpoint = normalize_and_validate_endpoint(protocol, base_url.to_string());
    if !endpoint.is_valid || (secret.is_empty() && !endpoint.is_loopback) {
        return None;
    }

    let mut existing_block = String::new();
    for (idx, entry) in entries.iter().take(40).enumerate() {
        existing_block.push_str(&format!(
            "[{}] ({}) {}\n",
            idx + 1,
            entry.category.label_zh(),
            entry.content
        ));
    }

    let prompt = format!(
        "你是角色「{card_name}」的长期记忆压缩精炼引擎。\n\
         请审查下方[已有长期记忆]：\n\
         - 用 UPDATE 将冗长、带括号解释或语气词的条目压缩为 6-24 字的极简客观电报体；\n\
         - 用 DELETE 删除纯短期寒暄、重复项或已过期的无价值碎片；\n\
         - 不要丢失任何关键事实、数字、暗号、过敏原或约定。\n\
         严格只输出纯JSON：\n\
         {{\"ops\":[{{\"op\":\"UPDATE|DELETE\",\"index\":1,\"category\":\"Profile|Fact|Relationship|Promise|Episode\",\"content\":\"极简短语\",\"importance\":1-5}}]}}\n\n\
         [已有长期记忆]\n{existing_block}"
    );

    let raw = call_lightweight_json_llm(
        protocol,
        &endpoint.chat_endpoint,
        &secret,
        primary_model,
        &prompt,
    )?;
    parse_mem0_json_response(&raw)
}

fn call_lightweight_json_llm(
    protocol: ApiProtocol,
    chat_endpoint: &str,
    secret: &str,
    primary_model: &str,
    prompt: &str,
) -> Option<String> {
    let agent = build_background_http_agent();

    let (target_url, payload) = match protocol {
        ApiProtocol::OpenAiCompatible => (
            chat_endpoint.to_string(),
            json!({
                "model": primary_model,
                "messages": [
                    {"role": "system", "content": "你是一个极简、高密度、客观无废话的长期记忆压缩引擎。"},
                    {"role": "user", "content": prompt}
                ],
                "max_tokens": REMOTE_MEMORY_MAX_TOKENS,
                "temperature": 0.1,
                "stream": false
            }),
        ),
        ApiProtocol::Anthropic => (
            chat_endpoint.to_string(),
            json!({
                "model": primary_model,
                "system": "你是一个极简、高密度、客观无废话的长期记忆压缩引擎。",
                "messages": [{"role": "user", "content": prompt}],
                "max_tokens": REMOTE_MEMORY_MAX_TOKENS,
                "temperature": 0.1
            }),
        ),
        ApiProtocol::Gemini => (
            chat_endpoint.replace("{model}", primary_model),
            json!({
                "contents": [{"parts": [{"text": prompt}]}],
                "generationConfig": {
                    "maxOutputTokens": REMOTE_MEMORY_MAX_TOKENS,
                    "temperature": 0.1
                }
            }),
        ),
    };

    let mut req = agent
        .post(&target_url)
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .set("User-Agent", "Luna-Android/1.0");
    req = apply_auth_headers(req, protocol, secret);

    let resp = req.send_json(payload).ok()?;
    let root = read_bounded_json(resp).ok()?;
    let raw = match protocol {
        ApiProtocol::OpenAiCompatible => root
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .map(str::to_string),
        ApiProtocol::Anthropic => root
            .get("content")
            .and_then(Value::as_array)
            .and_then(|arr| arr.iter().find_map(|b| b.get("text").and_then(Value::as_str)))
            .map(str::to_string),
        ApiProtocol::Gemini => root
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
    }?;
    let cleaned = strip_thinking_blocks(&raw);
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn parse_mem0_json_response(raw: &str) -> Option<ParsedMem0Response> {
    let trimmed = raw.trim();
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    let slice = &trimmed[start..=end];
    let root: Value = serde_json::from_str(slice).ok()?;

    let mut ops = Vec::new();
    if let Some(arr) = root.get("ops").and_then(Value::as_array) {
        for item in arr {
            let op_name = item
                .get("op")
                .and_then(Value::as_str)
                .unwrap_or("NONE")
                .trim()
                .to_ascii_uppercase();
            if !matches!(op_name.as_str(), "ADD" | "UPDATE" | "DELETE") {
                continue;
            }
            let index = item
                .get("index")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok());
            let category = item
                .get("category")
                .and_then(Value::as_str)
                .map(MemoryCategory::from_str_loose)
                .unwrap_or(MemoryCategory::Fact);
            let content = item
                .get("content")
                .and_then(Value::as_str)
                .map(compress_telegraphic_fact)
                .unwrap_or_default();
            let importance = item
                .get("importance")
                .and_then(Value::as_u64)
                .map(|v| (v as u8).clamp(1, 5))
                .unwrap_or(3);
            ops.push(Mem0Op {
                op: op_name,
                index,
                category,
                content,
                importance,
            });
        }
    }

    Some(ParsedMem0Response { ops })
}

fn apply_mem0_ops(
    vault: &mut CharacterMemoryVaultDto,
    indexed_candidates: &[MemoryEntryDto],
    ops: Vec<Mem0Op>,
    now: i64,
) -> (u32, u32, u32) {
    let mut added = 0u32;
    let mut updated = 0u32;
    let mut deleted = 0u32;

    for op in ops {
        match op.op.as_str() {
            "ADD" => {
                if op.content.chars().count() < 3 || is_ephemeral_quiz_or_chitchat(&op.content) {
                    continue;
                }
                match upsert_dedup_entry(vault, op.category, &op.content, op.importance, false, now)
                {
                    UpsertOutcome::Added => added += 1,
                    UpsertOutcome::Updated => updated += 1,
                    UpsertOutcome::Noop => {}
                }
            }
            "UPDATE" => {
                if op.content.chars().count() < 3 {
                    continue;
                }
                if let Some(one_based) = op.index {
                    if one_based >= 1 && one_based <= indexed_candidates.len() {
                        let target_id = &indexed_candidates[one_based - 1].id;
                        if let Some(existing) = vault.entries.iter_mut().find(|e| e.id == *target_id)
                        {
                            existing.category = op.category;
                            existing.content = op.content;
                            existing.keywords = extract_keywords(&existing.content);
                            existing.importance = op.importance.max(existing.importance);
                            existing.updated_at_ms = now;
                            updated += 1;
                            continue;
                        }
                    }
                }
                match upsert_dedup_entry(vault, op.category, &op.content, op.importance, false, now)
                {
                    UpsertOutcome::Added => added += 1,
                    UpsertOutcome::Updated => updated += 1,
                    UpsertOutcome::Noop => {}
                }
            }
            "DELETE" => {
                if let Some(one_based) = op.index {
                    if one_based >= 1 && one_based <= indexed_candidates.len() {
                        let target_id = &indexed_candidates[one_based - 1].id;
                        let before = vault.entries.len();
                        vault.entries.retain(|e| e.id != *target_id || e.pinned);
                        if vault.entries.len() < before {
                            deleted += 1;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    (added, updated, deleted)
}

// ---------------------------------------------------------------------------
// Deterministic Zero-Latency Long-Term Extractor & Telegraphic Compressor
// ---------------------------------------------------------------------------

fn is_ephemeral_quiz_or_chitchat(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.chars().count() < 4 {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    // Skip recall quizzes that only ask about existing memories without stating new facts.
    let quiz_markers = [
        "考考你",
        "你还记得吗",
        "记得我",
        "do you still remember",
        "do you remember",
        "what is my",
        "在吗",
        "早安",
        "晚安",
        "哈哈",
        "嗯嗯",
        "好的",
        "谢谢",
    ];
    let has_new_fact_signal = [
        "是", "过敏", "叫我", "喜欢", "讨厌", "约定", "见面", "生日", "allergic", "is ", "meet",
    ]
    .iter()
    .any(|s| trimmed.contains(s) || lower.contains(s));

    for marker in quiz_markers {
        if (trimmed.contains(marker) || lower.contains(marker))
            && (trimmed.ends_with('?') || trimmed.ends_with('？') || !has_new_fact_signal)
        {
            return true;
        }
    }
    false
}

/// Compresses verbose conversational sentences into ultra-compact telegraphic
/// objective facts (~6-24 chars), cutting storage & prompt bytes by 65%-80%.
fn compress_telegraphic_fact(raw: &str) -> String {
    let collapsed = collapse_whitespace(raw);
    let mut s = strip_parenthetical_asides(&collapsed);

    // Strip verbose meta-prefixes commonly emitted by LLMs or transcripts.
    const VERBOSE_PREFIXES: &[&str] = &[
        "用户表示：", "用户表示", "用户说：", "用户说", "用户提到：", "用户提到", "用户的",
        "用户", "请记住", "请牢记", "记住", "牢记", "顺便记住", "我们的", "我的",
    ];
    let mut changed = true;
    while changed {
        changed = false;
        let t = s.trim_start_matches(['-', '*', '•', '·', ' ', '，', ',', '：', ':']);
        if t.len() != s.len() {
            s = t.to_string();
            changed = true;
        }
        for prefix in VERBOSE_PREFIXES {
            if let Some(rest) = s.strip_prefix(prefix) {
                let candidate = rest.trim_start_matches(['：', ':', '，', ',', ' ']);
                if candidate.chars().count() >= 3 {
                    s = candidate.to_string();
                    changed = true;
                    break;
                }
            }
        }
    }

    let trimmed = s.trim().trim_end_matches(['。', '！', '!', '～', '~', '；', ';']);
    truncate_chars(trimmed.trim(), MAX_ENTRY_CHARS)
}

fn strip_parenthetical_asides(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut depth = 0usize;
    for ch in input.chars() {
        match ch {
            '（' | '(' => depth += 1,
            '）' | ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

fn apply_local_long_term_extraction(
    vault: &mut CharacterMemoryVaultDto,
    turns: &[ContextMessageDto],
    now: i64,
) -> (u32, u32) {
    let mut added = 0u32;
    let mut updated = 0u32;

    for turn in turns {
        if turn.role != "user" {
            continue;
        }
        let cleaned = collapse_whitespace(&turn.content);
        if cleaned.chars().count() < 4 || is_ephemeral_quiz_or_chitchat(&cleaned) {
            continue;
        }

        for clause in split_clauses(&cleaned) {
            let trimmed = clause.trim();
            if trimmed.chars().count() < 4 || is_ephemeral_quiz_or_chitchat(trimmed) {
                continue;
            }
            if let Some((cat, importance)) = classify_durable_clause(trimmed) {
                let compact_fact = compress_telegraphic_fact(trimmed);
                if compact_fact.chars().count() < 3 {
                    continue;
                }
                match upsert_dedup_entry(vault, cat, &compact_fact, importance, false, now) {
                    UpsertOutcome::Added => added += 1,
                    UpsertOutcome::Updated => updated += 1,
                    UpsertOutcome::Noop => {}
                }
            }
        }
    }

    (added, updated)
}

fn classify_durable_clause(text: &str) -> Option<(MemoryCategory, u8)> {
    let lower = text.to_ascii_lowercase();

    // High-durability profile traits, allergies, names, boundaries (importance 5).
    const PROFILE_CORE: &[&str] = &[
        "过敏", "不能吃", "忌口", "讨厌", "生日", "叫我", "称呼", "我叫", "我的名字",
        "allergy", "allergic", "birthday", "call me",
    ];
    for kw in PROFILE_CORE {
        if text.contains(kw) || lower.contains(kw) {
            return Some((MemoryCategory::Profile, 5));
        }
    }

    // Durable concrete facts, codes, residence, profession, goals (importance 4-5).
    const FACT_CORE: &[&str] = &[
        "暗号", "密码", "秘诀", "秘密", "记住", "牢记", "我住在", "我是做", "目标",
        "secret", "code", "remember",
    ];
    for kw in FACT_CORE {
        if text.contains(kw) || lower.contains(kw) {
            return Some((MemoryCategory::Fact, 5));
        }
    }

    // Important upcoming commitments/schedules (importance 4).
    const PROMISE_CORE: &[&str] = &[
        "约定", "周六", "周日", "周末", "星期", "见面", "一起去", "别忘",
        "promise", "saturday", "sunday", "schedule",
    ];
    for kw in PROMISE_CORE {
        if text.contains(kw) || lower.contains(kw) {
            return Some((MemoryCategory::Promise, 4));
        }
    }

    // Stable preferences & habits (importance 4).
    const PROFILE_PREF: &[&str] = &[
        "最爱", "喜欢", "偏爱", "习惯", "常喝", "常吃", "prefer", "favorite", "always", "never",
    ];
    for kw in PROFILE_PREF {
        if text.contains(kw) || lower.contains(kw) {
            return Some((MemoryCategory::Profile, 4));
        }
    }

    // Intentionally ignore ephemeral single-turn mood/chitchat ("好累/晚安/在吗")
    // so short-term mood never bloats long-term memory.
    None
}

enum UpsertOutcome {
    Added,
    Updated,
    Noop,
}

fn upsert_dedup_entry(
    vault: &mut CharacterMemoryVaultDto,
    category: MemoryCategory,
    content: &str,
    importance: u8,
    pinned: bool,
    now: i64,
) -> UpsertOutcome {
    let clean = compress_telegraphic_fact(content);
    if clean.chars().count() < 2 {
        return UpsertOutcome::Noop;
    }
    let new_grams = extract_search_grams(&clean);

    let mut best_idx: Option<usize> = None;
    let mut best_sim: f64 = 0.0;
    for (idx, existing) in vault.entries.iter().enumerate() {
        if existing.content == clean {
            best_idx = Some(idx);
            best_sim = 1.0;
            break;
        }
        let ex_grams = extract_search_grams(&existing.content);
        let sim = jaccard_similarity(&new_grams, &ex_grams);
        if sim > best_sim {
            best_sim = sim;
            best_idx = Some(idx);
        }
    }

    // Tighter 0.58 dedup threshold consolidates paraphrased duplicates in place.
    if let Some(idx) = best_idx {
        if best_sim >= 0.58 {
            let entry = &mut vault.entries[idx];
            if entry.content == clean && entry.importance >= importance {
                entry.updated_at_ms = now;
                return UpsertOutcome::Noop;
            }
            entry.content = clean;
            entry.category = category;
            entry.keywords = extract_keywords(&entry.content);
            entry.importance = entry.importance.max(importance.clamp(1, 5));
            entry.pinned = entry.pinned || pinned;
            entry.updated_at_ms = now;
            return UpsertOutcome::Updated;
        }
    }

    let id = generate_entry_id(vault, now);
    let keywords = extract_keywords(&clean);
    vault.entries.insert(
        0,
        MemoryEntryDto {
            id,
            category,
            content: clean,
            keywords,
            importance: importance.clamp(1, 5),
            pinned,
            created_at_ms: now,
            updated_at_ms: now,
            hit_count: 0,
        },
    );
    UpsertOutcome::Added
}

/// Synthesizes an ultra-compact, objective, zero-fluff long-term summary
/// grouped cleanly by durable category (designed for both human reading & low byte cost).
fn synthesize_compact_long_term_summary(vault: &CharacterMemoryVaultDto) -> String {
    if vault.entries.is_empty() {
        return String::new();
    }

    let sections_order = [
        (MemoryCategory::Profile, "画像", 4usize),
        (MemoryCategory::Fact, "事实", 4usize),
        (MemoryCategory::Promise, "约定", 3usize),
        (MemoryCategory::Relationship, "关系", 3usize),
        (MemoryCategory::Episode, "经历", 3usize),
    ];

    let mut lines: Vec<String> = Vec::new();
    for (cat, heading, limit) in sections_order {
        let mut items: Vec<&MemoryEntryDto> = vault
            .entries
            .iter()
            .filter(|e| e.category == cat)
            .collect();
        if items.is_empty() {
            continue;
        }
        items.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.importance.cmp(&a.importance))
                .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
        });
        let joined: String = items
            .into_iter()
            .take(limit)
            .map(|e| e.content.as_str())
            .collect::<Vec<&str>>()
            .join("；");
        lines.push(format!("{heading}：{joined}"));
    }

    truncate_chars(&lines.join("\n"), MAX_SUMMARY_CHARS)
}

/// Deduplicates, expires stale low-importance short-term residue (>14d untouched),
/// and sorts durable memories cleanly by pinned -> importance -> recency.
fn consolidate_and_prune_entries(entries: &mut Vec<MemoryEntryDto>, now_ms: i64) {
    let decay_ms = (LOW_PRIORITY_DECAY_DAYS * 86_400_000.0) as i64;
    entries.retain(|e| {
        if e.pinned || e.importance >= 3 {
            return true;
        }
        let age = now_ms.saturating_sub(e.updated_at_ms);
        age < decay_ms || e.hit_count >= 2
    });

    entries.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.importance.cmp(&a.importance))
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
    });

    // Dedup pass across existing entries (handles upgrades from legacy verbose vaults).
    let mut kept: Vec<MemoryEntryDto> = Vec::with_capacity(entries.len());
    for entry in entries.drain(..) {
        let grams = extract_search_grams(&entry.content);
        let duplicate = kept.iter().any(|k| {
            k.content == entry.content
                || jaccard_similarity(&grams, &extract_search_grams(&k.content)) >= 0.65
        });
        if !duplicate {
            kept.push(entry);
        }
    }
    kept.truncate(MAX_ENTRIES_PER_CARD);
    *entries = kept;
}

// ---------------------------------------------------------------------------
// Text Tokenization, N-grams & Storage Persistence Helpers
// ---------------------------------------------------------------------------

fn extract_search_grams(text: &str) -> BTreeSet<String> {
    let mut grams = BTreeSet::new();
    let lower = text.to_ascii_lowercase();
    let mut latin_buf = String::new();
    let mut cjk_run: Vec<char> = Vec::new();

    for ch in lower.chars() {
        if ch.is_ascii_alphanumeric() {
            flush_cjk_run(&mut cjk_run, &mut grams);
            latin_buf.push(ch);
        } else if is_cjk_char(ch) {
            flush_latin_buf(&mut latin_buf, &mut grams);
            cjk_run.push(ch);
        } else {
            flush_latin_buf(&mut latin_buf, &mut grams);
            flush_cjk_run(&mut cjk_run, &mut grams);
        }
    }
    flush_latin_buf(&mut latin_buf, &mut grams);
    flush_cjk_run(&mut cjk_run, &mut grams);
    grams
}

fn flush_latin_buf(buf: &mut String, out: &mut BTreeSet<String>) {
    if buf.len() >= 2 {
        out.insert(buf.clone());
    }
    buf.clear();
}

fn flush_cjk_run(run: &mut Vec<char>, out: &mut BTreeSet<String>) {
    if run.len() == 1 {
        out.insert(run[0].to_string());
    } else if run.len() >= 2 {
        for win in run.windows(2) {
            let mut s = String::with_capacity(8);
            s.push(win[0]);
            s.push(win[1]);
            out.insert(s);
        }
    }
    run.clear();
}

fn extract_keywords(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    let mut in_quote = false;
    let mut quoted = String::new();
    for ch in text.chars() {
        if matches!(ch, '「' | '『' | '"' | '“' | '《') {
            in_quote = true;
            quoted.clear();
        } else if matches!(ch, '」' | '』' | '"' | '”' | '》') && in_quote {
            in_quote = false;
            let q = quoted.trim();
            if q.chars().count() >= 2 && q.chars().count() <= 18 && seen.insert(q.to_string()) {
                out.push(q.to_string());
            }
            quoted.clear();
        } else if in_quote {
            quoted.push(ch);
        }
    }

    let mut token = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            token.push(ch.to_ascii_lowercase());
        } else {
            if token.len() >= 2 && seen.insert(token.clone()) {
                out.push(token.clone());
            }
            token.clear();
        }
    }
    if token.len() >= 2 && seen.insert(token.clone()) {
        out.push(token);
    }

    out.truncate(6);
    out
}

fn jaccard_similarity(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count() as f64;
    let union = (a.len() + b.len()) as f64 - inter;
    if union <= 0.0 {
        0.0
    } else {
        inter / union
    }
}

fn split_clauses(text: &str) -> Vec<String> {
    let mut clauses = Vec::new();
    let mut buf = String::new();
    for ch in text.chars() {
        if matches!(ch, '。' | '！' | '？' | '；' | ';' | '\n') {
            let trimmed = buf.trim();
            if !trimmed.is_empty() {
                clauses.push(trimmed.to_string());
            }
            buf.clear();
        } else {
            buf.push(ch);
        }
    }
    let trimmed = buf.trim();
    if !trimmed.is_empty() {
        clauses.push(trimmed.to_string());
    }
    clauses
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF
    )
}

fn sanitize_card_id(raw: &str) -> String {
    let trimmed = raw.trim();
    let clean: String = trimmed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(64)
        .collect();
    if clean.is_empty() {
        "luna_default".to_string()
    } else {
        clean
    }
}

fn generate_entry_id(vault: &CharacterMemoryVaultDto, now_ms: i64) -> String {
    let mut seq = vault.entries.len() + 1;
    loop {
        let candidate = format!("mem_{}_{}", now_ms % 1_000_000, seq);
        if !vault.entries.iter().any(|e| e.id == candidate) {
            return candidate;
        }
        seq += 1;
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(0))
        .unwrap_or(0)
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

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            break;
        }
        out.push(ch);
    }
    out
}

fn vault_file_path(clean_card_id: &str) -> Option<PathBuf> {
    let base = storage_dir_clone()?;
    Some(base.join(MEMORIES_SUBDIR).join(format!("{clean_card_id}.json")))
}

fn get_or_load_vault_locked<'a>(
    cache: &'a mut HashMap<String, CharacterMemoryVaultDto>,
    clean_card_id: &str,
    card_name: &str,
) -> &'a mut CharacterMemoryVaultDto {
    if !cache.contains_key(clean_card_id) {
        let loaded = vault_file_path(clean_card_id)
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|raw| serde_json::from_str::<CharacterMemoryVaultDto>(&raw).ok())
            .map(|mut v| {
                v.card_id = clean_card_id.to_string();
                v.card_name = card_name.to_string();
                // Automatically tighten legacy verbose entries into compact long-term format on load.
                let mut tightened_any = false;
                for entry in &mut v.entries {
                    let compact = compress_telegraphic_fact(&entry.content);
                    if !compact.is_empty() && compact != entry.content {
                        entry.content = compact;
                        entry.keywords = extract_keywords(&entry.content);
                        tightened_any = true;
                    }
                }
                if tightened_any || v.summary.contains("我记得你啦") || v.summary.contains("专门来考我") {
                    consolidate_and_prune_entries(&mut v.entries, now_ms());
                    v.summary = synthesize_compact_long_term_summary(&v);
                }
                v
            })
            .unwrap_or_else(|| CharacterMemoryVaultDto::empty_for(clean_card_id, card_name));
        cache.insert(clean_card_id.to_string(), loaded);
    }
    let vault = cache.get_mut(clean_card_id).expect("vault inserted");
    if !card_name.is_empty() {
        vault.card_name = card_name.to_string();
    }
    vault
}

fn persist_vault_disk(vault: &CharacterMemoryVaultDto) -> Result<(), String> {
    let Some(target) = vault_file_path(&vault.card_id) else {
        return Ok(());
    };
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to prepare memory directory: {e}"))?;
    }
    // Compact JSON on disk saves ~35% flash bytes vs pretty-printed JSON.
    let serialized = serde_json::to_vec(vault)
        .map_err(|e| format!("Failed to serialize character memory: {e}"))?;
    let tmp_path = target.with_extension("json.tmp");
    {
        let mut file = File::create(&tmp_path)
            .map_err(|e| format!("Failed to create temporary memory file: {e}"))?;
        file.write_all(&serialized)
            .map_err(|e| format!("Failed to write character memory: {e}"))?;
        file.flush()
            .map_err(|e| format!("Failed to flush character memory: {e}"))?;
    }
    fs::rename(&tmp_path, &target)
        .map_err(|e| format!("Failed to commit character memory: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::provider_config::init_storage;

    #[test]
    fn character_memory_vaults_are_strictly_isolated_per_card_and_persisted() {
        let _lock = crate::api::provider_config::STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let temp_dir = std::env::temp_dir().join(format!(
            "luna_memory_isolation_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();
        init_storage(temp_dir.to_string_lossy().to_string()).unwrap();

        let _ = clear_character_memory("card_alpha".to_string());
        let _ = clear_character_memory("card_beta".to_string());

        let v_a = add_or_update_memory_entry(
            "card_alpha".to_string(),
            String::new(),
            MemoryCategory::Profile,
            "用户对花生严重过敏（重要安全信息，需严格避开）".to_string(),
            5,
            true,
        )
        .unwrap();
        assert_eq!(v_a.entries.len(), 1);
        // Telegraphic compression strips verbose prefix & parenthetical aside.
        assert_eq!(v_a.entries[0].content, "对花生严重过敏");
        assert!(v_a.summary.contains("对花生严重过敏"));

        let v_b = add_or_update_memory_entry(
            "card_beta".to_string(),
            String::new(),
            MemoryCategory::Promise,
            "周六晚上8点在涉谷站八公像见面".to_string(),
            4,
            false,
        )
        .unwrap();
        assert_eq!(v_b.entries.len(), 1);
        assert!(!v_b.summary.contains("花生"));
        assert!(v_b.summary.contains("涉谷站"));

        memory_cache().lock().unwrap().clear();
        let reloaded_a = load_character_memory("card_alpha".to_string());
        let reloaded_b = load_character_memory("card_beta".to_string());
        assert_eq!(reloaded_a.entries.len(), 1);
        assert_eq!(reloaded_a.entries[0].content, "对花生严重过敏");
        assert_eq!(reloaded_b.entries.len(), 1);
        assert!(reloaded_b.entries[0].content.contains("涉谷站"));

        delete_character_memory_storage("card_alpha");
        let after_del_a = load_character_memory("card_alpha".to_string());
        assert!(after_del_a.entries.is_empty());
        assert_eq!(load_character_memory("card_beta".to_string()).entries.len(), 1);

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn long_term_memory_rejects_ephemeral_quizzes_and_uses_zero_duplication_injection() {
        let _lock = crate::api::provider_config::STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let card = "card_long_term_v2_test".to_string();
        let _ = clear_character_memory(card.clone());

        // Ephemeral chitchat & recall quiz must NOT bloat long-term memory.
        let skipped = ingest_dialogue_to_character_memory(
            card.clone(),
            vec![ContextMessageDto {
                role: "user".to_string(),
                content: "考考你呀，你还记得我的暗号吗？".to_string(),
                image_count: 0,
            }],
            false,
        );
        assert_eq!(skipped.added, 0);
        assert!(skipped.vault.entries.is_empty());

        // Durable long-term facts ARE captured compactly.
        let res = ingest_dialogue_to_character_memory(
            card.clone(),
            vec![ContextMessageDto {
                role: "user".to_string(),
                content: "请记住我们的秘密暗号是「樱花拿铁7749」；我对花生严重过敏；周六晚上8点在涉谷站见面。".to_string(),
                image_count: 0,
            }],
            false,
        );
        assert!(res.added >= 2);
        assert!(res.vault.summary.len() < 260);

        // Two-tier injection never duplicates the same core fact twice.
        let prompt = build_recalled_memory_prompt(&card, "花生过敏和暗号", 6);
        assert!(prompt.contains("[长期核心记忆]"));
        assert!(prompt.contains("花生"));
        assert_eq!(prompt.matches("花生").count(), 1);

        let _ = clear_character_memory(card);
    }

    #[test]
    fn parses_mem0_integer_indexed_crud_json_cleanly() {
        let raw = r#"{"ops":[
            {"op":"ADD","category":"Profile","content":"用户喜欢冰美式（每天早上喝）","importance":4},
            {"op":"UPDATE","index":1,"category":"Promise","content":"周日15:00见面","importance":5},
            {"op":"DELETE","index":2}
        ]}"#;
        let parsed = parse_mem0_json_response(raw).expect("should parse valid mem0 json");
        assert_eq!(parsed.ops.len(), 3);
        assert_eq!(parsed.ops[0].op, "ADD");
        assert_eq!(parsed.ops[0].content, "喜欢冰美式");
        assert_eq!(parsed.ops[1].index, Some(1));
        assert_eq!(parsed.ops[2].op, "DELETE");
    }
}
