CREATE TABLE proactive_group_state (
    group_id TEXT NOT NULL PRIMARY KEY REFERENCES chat_groups(group_id) ON DELETE CASCADE,
    enabled INTEGER NOT NULL DEFAULT 0,
    daily_target_waves INTEGER NOT NULL DEFAULT 3 CHECK(daily_target_waves IN (3,4)),
    unread_backoff_limit INTEGER NOT NULL DEFAULT 3,
    consecutive_unread INTEGER NOT NULL DEFAULT 0,
    sent_today_date TEXT NOT NULL DEFAULT '',
    sent_today_count INTEGER NOT NULL DEFAULT 0,
    last_proactive_at_ms INTEGER,
    last_starter_card_id TEXT,
    last_user_activity_at_ms INTEGER NOT NULL DEFAULT 0,
    next_wake_at_ms INTEGER,
    local_offset_minutes INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;

-- One short, resumable wave per group. Group messages remain the history of record.
CREATE TABLE proactive_group_waves (
    group_id TEXT NOT NULL PRIMARY KEY REFERENCES proactive_group_state(group_id) ON DELETE CASCADE,
    wave_id TEXT NOT NULL UNIQUE,
    started_at_ms INTEGER NOT NULL,
    next_step_at_ms INTEGER NOT NULL,
    typing_name TEXT,
    payload_json TEXT NOT NULL
) WITHOUT ROWID;
