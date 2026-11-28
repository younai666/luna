use std::sync::Mutex;

/// Maximum UTF-8 byte length retained for an in-memory typing draft (256 KiB).
const MAX_DRAFT_BYTES: usize = 256 * 1024;
const SHRINK_CAPACITY_THRESHOLD: usize = 4096;

static CURRENT_DRAFT: Mutex<String> = Mutex::new(String::new());

/// Normalized draft state synchronized with Luna's Rust core.
#[derive(Debug, Clone)]
pub struct DraftState {
    pub text: String,
    pub line_count: u32,
    pub char_count: u32,
    pub is_ready_to_send: bool,
}

#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}

/// Returns the active Luna Rust core runtime banner.
#[flutter_rust_bridge::frb(sync)]
pub fn engine_status() -> String {
    "luna-rust-core 0.1.0 (ready)".to_string()
}

fn clamp_utf8_bytes(text: String, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut truncated = text;
    truncated.truncate(end);
    truncated.shrink_to_fit();
    truncated
}

fn compute_metrics(text: &str) -> (u32, u32, bool) {
    let mut char_count: usize = 0;
    let mut newline_count: usize = 0;
    let mut has_non_whitespace = false;

    for ch in text.chars() {
        char_count += 1;
        if ch == '\n' {
            newline_count += 1;
        }
        if !has_non_whitespace && !ch.is_whitespace() {
            has_non_whitespace = true;
        }
    }

    let line_count = u32::try_from(newline_count.saturating_add(1)).unwrap_or(u32::MAX);
    let char_count_u32 = u32::try_from(char_count).unwrap_or(u32::MAX);
    (line_count, char_count_u32, has_non_whitespace)
}

/// Updates the active typing draft in Rust core and computes live metrics.
#[flutter_rust_bridge::frb(sync)]
pub fn update_draft(text: String) -> DraftState {
    let normalized = clamp_utf8_bytes(text, MAX_DRAFT_BYTES);
    let (line_count, char_count, is_ready_to_send) = compute_metrics(&normalized);

    let mut guard = CURRENT_DRAFT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if normalized.is_empty() {
        // Release retained heap capacity when draft is cleared.
        *guard = String::new();
    } else if guard.capacity() > SHRINK_CAPACITY_THRESHOLD
        && normalized.len().saturating_mul(4) < guard.capacity()
    {
        *guard = normalized.clone();
    } else {
        guard.clone_from(&normalized);
    }

    DraftState {
        text: normalized,
        line_count,
        char_count,
        is_ready_to_send,
    }
}

/// Returns the latest draft stored inside Rust core memory.
#[flutter_rust_bridge::frb(sync)]
pub fn current_draft() -> String {
    CURRENT_DRAFT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    // Serialize tests that touch the global CURRENT_DRAFT state.
    static TEST_LOCK: StdMutex<()> = StdMutex::new(());

    #[test]
    fn engine_status_is_non_empty() {
        assert_eq!(engine_status(), "luna-rust-core 0.1.0 (ready)");
    }

    #[test]
    fn empty_and_whitespace_draft_metrics() {
        let _lock = TEST_LOCK.lock().unwrap();
        let empty = update_draft(String::new());
        assert_eq!(empty.line_count, 1);
        assert_eq!(empty.char_count, 0);
        assert!(!empty.is_ready_to_send);
        assert_eq!(current_draft(), "");

        let spaces = update_draft("   \n\t ".to_string());
        assert_eq!(spaces.line_count, 2);
        assert_eq!(spaces.char_count, 6);
        assert!(!spaces.is_ready_to_send);
    }

    #[test]
    fn utf8_emoji_and_multiline_metrics() {
        let _lock = TEST_LOCK.lock().unwrap();
        let state = update_draft("你好\n🌙 Luna".to_string());
        assert_eq!(state.line_count, 2);
        assert_eq!(state.char_count, 9);
        assert!(state.is_ready_to_send);
        assert_eq!(current_draft(), "你好\n🌙 Luna");
    }

    #[test]
    fn oversized_draft_truncates_on_utf8_boundary_and_shrinks_on_clear() {
        let _lock = TEST_LOCK.lock().unwrap();
        // 4-byte emoji repeated past MAX_DRAFT_BYTES (256 KiB + 1 byte offset).
        let mut huge = String::with_capacity(MAX_DRAFT_BYTES + 128);
        huge.push('a');
        while huge.len() <= MAX_DRAFT_BYTES + 16 {
            huge.push('🌙');
        }
        let state = update_draft(huge);
        assert!(state.text.len() <= MAX_DRAFT_BYTES);
        assert!(state.text.is_char_boundary(state.text.len()));

        let cleared = update_draft(String::new());
        assert!(cleared.text.is_empty());
        let guard = CURRENT_DRAFT.lock().unwrap_or_else(|p| p.into_inner());
        assert_eq!(guard.capacity(), 0);
    }

    #[test]
    fn poisoned_mutex_recovers_without_panicking() {
        let _lock = TEST_LOCK.lock().unwrap();
        let _ = std::panic::catch_unwind(|| {
            let _guard = CURRENT_DRAFT.lock().unwrap();
            panic!("simulated mutex poison");
        });
        let state = update_draft("recovered".to_string());
        assert_eq!(state.text, "recovered");
        assert_eq!(current_draft(), "recovered");
    }
}
