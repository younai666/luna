mod engine;
mod evidence;
mod model;
mod store;

#[cfg(test)]
mod regression;

pub(crate) use engine::{observe, reflect};
pub(crate) use store::{asks_about_chat, dialogue_context, DialogueContext, Store};

const RETAIN_TURNS: usize = 8;
const BLOCK_TURNS: usize = 6;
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
