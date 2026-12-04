mod calendar;
mod commands;
mod input;
mod jobs;
mod lifecycle;
mod observer;
mod portrait;
mod recall;
mod store;
mod terms;
mod timeline;

#[cfg(test)]
mod tests;

pub(crate) use commands::{asks_to_remember, ForgetTarget, RememberNote};
pub(crate) use jobs::{observe, reflect, refresh};
pub(crate) use recall::{dialogue_context, DialogueContext, RecallQuery};
pub(crate) use store::{ProactiveMemorySummary, RoleProactiveContext, Store};
pub(crate) use timeline::asks_about_chat;

pub(crate) const IMPRESSION_LIMIT: usize = 560;
pub(crate) const RECENT_QUERY_MESSAGES: usize = 4;

use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
