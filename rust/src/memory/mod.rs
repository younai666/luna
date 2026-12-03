mod engine;
mod evidence;
mod model;
mod store;

#[cfg(test)]
mod regression;

pub(crate) use engine::{observe, reflect, refresh};
pub(crate) use evidence::{asks_to_remember, ForgetTarget, RememberNote};
pub(crate) use store::{asks_about_chat, dialogue_context, DialogueContext, RecallQuery, Store};

pub(crate) const IMPRESSION_LIMIT: usize = 560;
pub(crate) const RECENT_QUERY_MESSAGES: usize = 4;

const RETAIN_TURNS: usize = 8;
const BLOCK_TURNS: usize = 16;
const OBSERVER_DEBOUNCE_MS: i64 = 1_400;
const REFLECTOR_THRESHOLD: u32 = 6;
const MAX_RECALL: usize = 5;

use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
