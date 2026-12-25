//! Character memory subsystem index:
//! - `store`: SQLite pool, migrations (`SCHEMA_VERSION`), `records`, `history`, `maintenance`, `proactive`, `transfer`.
//! - `consolidation`: sleep-time maintenance (`local.rs`) and CoW staging + CAS commit (`stage.rs`).
//! - `pipeline` / `recall` / `search` / `continuity`: 6-stage retrieval, DM/group scope guards, and FTS5 search.
//! - `observer` / `group_observer` / `jobs`: incremental turn extraction, deduped group fan-out, and async scheduler.
//! - `portrait` / `dream` / `expressions` / `lifecycle` / `timeline`: impression validation, decay, and habits.
//! - `commands` / `input` / `terms` / `calendar` / `transfer`: command parsing, tokenization, and import/export.
//! - `tests`: regression suites (`consolidation`, `group_recall`, `v27`, `benchmark_suite`, `ecosystem`, etc.).

pub(crate) mod calendar;
mod commands;
mod consolidation;
mod continuity;
mod dream;
pub(crate) mod expressions;
mod group_observer;
mod input;
mod jobs;
mod lifecycle;
mod observer;
mod pipeline;
mod portrait;
mod recall;
mod search;
mod store;
#[cfg(test)]
pub(crate) use store::{
    remove_group_memory_schema_for_test, remove_group_social_schema_for_test,
    remove_memory_context_schema_for_test,
};
pub(crate) mod terms;
mod timeline;
pub(crate) mod transfer;

#[cfg(test)]
mod tests;

pub(crate) use commands::{asks_to_remember, ForgetTarget, RememberNote};
pub(crate) use expressions::{ExpressionHabit, ExpressionScope};
pub(crate) use input::has_scene_direction;
#[cfg(test)]
pub(crate) use input::question;
pub(crate) use group_observer::archive::group_recent_threads;
pub(crate) use consolidation::DreamMode;
pub(crate) use jobs::{consolidate, observe, observe_group, reflect, refresh};
pub(crate) use recall::{dialogue_context, group_dialogue_context, DialogueContext, GroupDialogueContext, RecallQuery};
pub(crate) use search::MemorySearch;
pub(crate) use store::{
    DbResult, ProactiveMemorySummary, RoleProactiveContext, Store, SCHEMA_VERSION,
};
#[cfg(test)]
pub(crate) use store::StoredChatTurn;
pub(crate) use timeline::asks_about_chat;

pub(crate) const CHECKIN_GUIDANCE: &str = "post_event_checkins 是之前提过、日期已过的安排，不代表已经发生。话题合适且还没聊过结果时，可以顺口关心。";

pub(crate) const IMPRESSION_LIMIT: usize = 560;
pub(crate) const AUTO_IMPRESSION_LIMIT: usize = 360;
pub(crate) const RECENT_QUERY_MESSAGES: usize = 4;

use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
