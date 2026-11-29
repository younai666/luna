CREATE TABLE IF NOT EXISTS role_memory (
    card_id TEXT PRIMARY KEY,
    impression TEXT NOT NULL DEFAULT '',
    manual_impression INTEGER NOT NULL DEFAULT 0,
    revision INTEGER NOT NULL DEFAULT 0,
    dirty INTEGER NOT NULL DEFAULT 0,
    epoch INTEGER NOT NULL DEFAULT 0,
    cleared_at_ms INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    migrated INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS conversations (
    conversation_id TEXT PRIMARY KEY,
    card_id TEXT NOT NULL REFERENCES role_memory(card_id),
    indexed_count INTEGER NOT NULL DEFAULT 0,
    last_message_id TEXT NOT NULL DEFAULT '',
    ready_count INTEGER NOT NULL DEFAULT 0,
    retained_start INTEGER NOT NULL DEFAULT 0,
    rolling_summary TEXT NOT NULL DEFAULT '[]',
    history_version INTEGER NOT NULL DEFAULT 0,
    changed_at_ms INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS conversations_role ON conversations(card_id);
CREATE TABLE IF NOT EXISTS chat_messages (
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
    UNIQUE(conversation_id, position),
    UNIQUE(conversation_id, message_id)
);
CREATE INDEX IF NOT EXISTS chat_turn_starts ON chat_messages(conversation_id, position) WHERE starts_turn = 1;
CREATE VIRTUAL TABLE IF NOT EXISTS chat_fts USING fts5(terms, content='chat_messages', content_rowid='row_id');
CREATE TRIGGER IF NOT EXISTS chat_insert AFTER INSERT ON chat_messages BEGIN
    INSERT INTO chat_fts(rowid, terms) VALUES (new.row_id, new.terms);
END;
CREATE TRIGGER IF NOT EXISTS chat_delete AFTER DELETE ON chat_messages BEGIN
    INSERT INTO chat_fts(chat_fts, rowid, terms) VALUES ('delete', old.row_id, old.terms);
END;
CREATE TABLE IF NOT EXISTS observations (
    row_id INTEGER PRIMARY KEY,
    card_id TEXT NOT NULL REFERENCES role_memory(card_id),
    note_id TEXT NOT NULL,
    topic TEXT NOT NULL,
    content TEXT NOT NULL,
    normalized TEXT NOT NULL,
    terms TEXT NOT NULL,
    importance INTEGER NOT NULL CHECK (importance BETWEEN 1 AND 5),
    pinned INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT 'active' CHECK (state IN ('active', 'superseded')),
    superseded_by TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    source_conversation TEXT,
    source_message TEXT,
    source_at_ms INTEGER NOT NULL DEFAULT 0,
    expires_on TEXT,
    UNIQUE(card_id, note_id)
);
CREATE UNIQUE INDEX IF NOT EXISTS observations_active_topic ON observations(card_id, topic) WHERE state = 'active';
CREATE INDEX IF NOT EXISTS observations_active_normalized ON observations(card_id, normalized) WHERE state = 'active';
CREATE INDEX IF NOT EXISTS observations_source ON observations(card_id, source_conversation, source_message);
CREATE INDEX IF NOT EXISTS observations_active ON observations(card_id, pinned DESC, updated_at_ms DESC) WHERE state = 'active';
CREATE INDEX IF NOT EXISTS observations_recent_date ON observations(card_id, expires_on) WHERE state = 'active' AND expires_on IS NOT NULL;
CREATE VIRTUAL TABLE IF NOT EXISTS observation_fts USING fts5(terms, content='observations', content_rowid='row_id');
CREATE TRIGGER IF NOT EXISTS observation_insert AFTER INSERT ON observations BEGIN
    INSERT INTO observation_fts(rowid, terms) VALUES (new.row_id, new.terms);
END;
CREATE TRIGGER IF NOT EXISTS observation_delete AFTER DELETE ON observations BEGIN
    INSERT INTO observation_fts(observation_fts, rowid, terms) VALUES ('delete', old.row_id, old.terms);
END;

CREATE TABLE IF NOT EXISTS repeated_evidence (
    card_id TEXT NOT NULL,
    note_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    PRIMARY KEY(card_id, conversation_id, message_id, note_id),
    FOREIGN KEY(card_id, note_id) REFERENCES observations(card_id, note_id) ON DELETE CASCADE
);
