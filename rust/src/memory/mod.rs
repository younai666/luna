mod calendar;
mod commands;
mod continuity;
mod expressions;
mod group_observer;
mod input;
mod jobs;
mod lifecycle;
mod observer;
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

#[cfg(test)]
mod tests;

pub(crate) use commands::{asks_to_remember, ForgetTarget, RememberNote};
pub(crate) use expressions::{ExpressionHabit, ExpressionScope};
pub(crate) use input::question;
pub(crate) use group_observer::archive::group_recent_threads;
pub(crate) use jobs::{observe, observe_group, reflect, refresh};
pub(crate) use recall::{dialogue_context, group_dialogue_context, DialogueContext, GroupDialogueContext, RecallQuery};
pub(crate) use search::MemorySearch;
pub(crate) use store::{DbResult, ProactiveMemorySummary, RoleProactiveContext, Store, SCHEMA_VERSION};
pub(crate) use timeline::asks_about_chat;

pub(crate) const CHECKIN_GUIDANCE: &str = "post_event_checkins 是对方近期刚结束的事。话题合适、结果还没聊过时，顺口关心一句。";

pub(crate) const IMPRESSION_LIMIT: usize = 560;
pub(crate) const RECENT_QUERY_MESSAGES: usize = 4;

use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
