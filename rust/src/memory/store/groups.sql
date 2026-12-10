CREATE TABLE chat_groups (
    group_id TEXT NOT NULL PRIMARY KEY,
    name TEXT NOT NULL,
    announcement TEXT NOT NULL DEFAULT '',
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    history_cut_position INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE chat_group_members (
    group_id TEXT NOT NULL REFERENCES chat_groups(group_id) ON DELETE CASCADE,
    card_id TEXT NOT NULL,
    nickname TEXT NOT NULL,
    role_summary TEXT NOT NULL,
    last_spoke_at_ms INTEGER,
    joined_at_ms INTEGER NOT NULL,
    PRIMARY KEY(group_id, card_id)
) WITHOUT ROWID;
CREATE INDEX chat_group_members_card ON chat_group_members(card_id, group_id);

CREATE TABLE group_messages (
    row_id INTEGER PRIMARY KEY,
    group_id TEXT NOT NULL,
    position INTEGER NOT NULL,
    message_id TEXT NOT NULL,
    sender_card_id TEXT,
    sender_name TEXT NOT NULL,
    content TEXT NOT NULL,
    mentions_json TEXT NOT NULL,
    reactions_json TEXT NOT NULL DEFAULT '{}',
    sticker_id TEXT,
    sticker_desc TEXT,
    sticker_media_json TEXT,
    photo_count INTEGER NOT NULL DEFAULT 0,
    photo_desc TEXT,
    reply_to_message_id TEXT,
    sent_at_ms INTEGER NOT NULL,
    local_date TEXT NOT NULL,
    local_offset_minutes INTEGER NOT NULL,
    recalled INTEGER NOT NULL DEFAULT 0,
    turn_id TEXT NOT NULL,
    search_terms TEXT NOT NULL,
    UNIQUE(group_id, position),
    UNIQUE(group_id, message_id)
);
CREATE INDEX group_messages_recent ON group_messages(group_id, sent_at_ms DESC);
CREATE INDEX group_messages_turn ON group_messages(group_id, turn_id, sender_card_id, position);
CREATE VIEW group_messages_search_content AS
    SELECT row_id, search_terms FROM group_messages WHERE recalled=0;
CREATE VIRTUAL TABLE group_messages_fts USING fts5(
    search_terms, content='group_messages_search_content', content_rowid='row_id'
);
CREATE TRIGGER group_messages_insert AFTER INSERT ON group_messages WHEN new.recalled=0 BEGIN
    INSERT INTO group_messages_fts(rowid, search_terms) VALUES (new.row_id, new.search_terms);
END;
CREATE TRIGGER group_messages_delete AFTER DELETE ON group_messages WHEN old.recalled=0 BEGIN
    INSERT INTO group_messages_fts(group_messages_fts, rowid, search_terms)
    VALUES ('delete', old.row_id, old.search_terms);
END;
CREATE TRIGGER group_messages_search_update AFTER UPDATE OF recalled, search_terms ON group_messages BEGIN
    INSERT INTO group_messages_fts(group_messages_fts, rowid, search_terms)
    SELECT 'delete', old.row_id, old.search_terms WHERE old.recalled=0;
    INSERT INTO group_messages_fts(rowid, search_terms)
    SELECT new.row_id, new.search_terms WHERE new.recalled=0;
END;

-- One resumable plan per group. A new user message replaces it atomically.
CREATE TABLE group_active_turns (
    group_id TEXT NOT NULL PRIMARY KEY REFERENCES chat_groups(group_id) ON DELETE CASCADE,
    turn_id TEXT NOT NULL,
    user_message_id TEXT NOT NULL,
    plan_json TEXT,
    completed_json TEXT NOT NULL DEFAULT '[]'
) WITHOUT ROWID;
