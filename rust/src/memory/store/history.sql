CREATE TABLE role_memory (
    card_id TEXT PRIMARY KEY,
    impression TEXT NOT NULL DEFAULT '',
    manual_impression INTEGER NOT NULL DEFAULT 0,
    revision INTEGER NOT NULL DEFAULT 0,
    epoch INTEGER NOT NULL DEFAULT 0,
    cleared_at_ms INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    migrated INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE conversations (
    conversation_id TEXT PRIMARY KEY,
    card_id TEXT NOT NULL REFERENCES role_memory(card_id),
    indexed_count INTEGER NOT NULL DEFAULT 0,
    last_message_id TEXT NOT NULL DEFAULT '',
    ready_count INTEGER NOT NULL DEFAULT 0,
    retained_start INTEGER NOT NULL DEFAULT 0,
    rolling_summary TEXT NOT NULL DEFAULT '[]',
    history_version INTEGER NOT NULL DEFAULT 0,
    changed_at_ms INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0,
    timed_count INTEGER NOT NULL DEFAULT 0,
    observed_count INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX conversations_role ON conversations(card_id);
CREATE TABLE chat_messages (
    row_id INTEGER PRIMARY KEY,
    conversation_id TEXT NOT NULL REFERENCES conversations(conversation_id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    message_id TEXT NOT NULL,
    is_user INTEGER NOT NULL,
    starts_turn INTEGER NOT NULL,
    content TEXT NOT NULL,
    image_count INTEGER NOT NULL,
    recalled INTEGER NOT NULL,
    sent_at_ms INTEGER NOT NULL,
    local_date TEXT NOT NULL,
    searchable TEXT NOT NULL,
    terms TEXT NOT NULL,
    expires_on TEXT,
    local_minute INTEGER CHECK (local_minute BETWEEN 0 AND 1439),
    UNIQUE(conversation_id, position),
    UNIQUE(conversation_id, message_id)
);
CREATE INDEX chat_turn_starts ON chat_messages(conversation_id, position) WHERE starts_turn=1;
CREATE INDEX chat_history_day ON chat_messages(conversation_id, local_date, local_minute, sent_at_ms) WHERE recalled=0;
CREATE INDEX chat_history_latest ON chat_messages(conversation_id, sent_at_ms DESC) WHERE recalled=0;
CREATE VIRTUAL TABLE chat_fts USING fts5(terms, content='chat_messages', content_rowid='row_id');
CREATE TRIGGER chat_insert AFTER INSERT ON chat_messages BEGIN
    INSERT INTO chat_fts(rowid, terms) VALUES (new.row_id, new.terms);
END;
CREATE TRIGGER chat_delete AFTER DELETE ON chat_messages BEGIN
    INSERT INTO chat_fts(chat_fts, rowid, terms) VALUES ('delete', old.row_id, old.terms);
END;
CREATE TABLE memory_activity_days (
    card_id TEXT NOT NULL REFERENCES role_memory(card_id) ON DELETE CASCADE,
    local_date TEXT NOT NULL,
    PRIMARY KEY(card_id, local_date)
) WITHOUT ROWID;
