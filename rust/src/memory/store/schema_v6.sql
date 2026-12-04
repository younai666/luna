CREATE TABLE IF NOT EXISTS character_daily_plans (
    card_id TEXT NOT NULL,
    local_date TEXT NOT NULL,
    weekday_label TEXT NOT NULL DEFAULT '',
    weather_summary TEXT NOT NULL DEFAULT '',
    slots_json TEXT NOT NULL,
    generated_at_ms INTEGER NOT NULL,
    PRIMARY KEY(card_id, local_date)
);

CREATE TABLE IF NOT EXISTS character_live_states (
    card_id TEXT PRIMARY KEY,
    local_date TEXT NOT NULL DEFAULT '',
    location TEXT NOT NULL DEFAULT '',
    activity TEXT NOT NULL DEFAULT '',
    mood TEXT NOT NULL DEFAULT '',
    slot_index INTEGER NOT NULL DEFAULT 0,
    source TEXT NOT NULL DEFAULT 'daily_plan',
    updated_at_ms INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS proactive_role_state (
    card_id TEXT PRIMARY KEY,
    enabled INTEGER NOT NULL DEFAULT 0,
    daily_cap INTEGER NOT NULL DEFAULT 2,
    unread_backoff_limit INTEGER NOT NULL DEFAULT 2,
    consecutive_unread INTEGER NOT NULL DEFAULT 0,
    sent_today_date TEXT NOT NULL DEFAULT '',
    sent_today_count INTEGER NOT NULL DEFAULT 0,
    last_proactive_at_ms INTEGER NOT NULL DEFAULT 0,
    last_user_msg_at_ms INTEGER NOT NULL DEFAULT 0,
    last_assistant_msg_at_ms INTEGER NOT NULL DEFAULT 0,
    next_wake_at_ms INTEGER,
    pending_followup INTEGER NOT NULL DEFAULT 0,
    last_slot_triggered TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS detached_jobs (
    job_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    card_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    reply_turn_id TEXT,
    status TEXT NOT NULL,
    error_message TEXT NOT NULL DEFAULT '',
    result_json TEXT NOT NULL DEFAULT '',
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS detached_jobs_status ON detached_jobs(status, updated_at_ms DESC);

CREATE TABLE IF NOT EXISTS background_inbox (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL,
    card_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    consumed INTEGER NOT NULL DEFAULT 0,
    created_at_ms INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS background_inbox_pending ON background_inbox(consumed, seq);
