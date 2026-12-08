ALTER TABLE chat_groups ADD COLUMN user_group_nickname TEXT NOT NULL DEFAULT '';
ALTER TABLE group_messages ADD COLUMN message_kind TEXT NOT NULL DEFAULT 'chat'
    CHECK (message_kind IN ('chat','system_event'));
ALTER TABLE group_messages ADD COLUMN system_event_type TEXT NOT NULL DEFAULT '';
ALTER TABLE chat_group_members ADD COLUMN persona_hash TEXT NOT NULL DEFAULT '';
ALTER TABLE chat_group_members ADD COLUMN participation_ema REAL NOT NULL DEFAULT 0.5;
ALTER TABLE chat_group_members ADD COLUMN participation_at_ms INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chat_group_members ADD COLUMN turns_seen INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chat_group_members ADD COLUMN style_ema_json TEXT NOT NULL DEFAULT '{}';
ALTER TABLE group_active_turns ADD COLUMN mention_hops INTEGER NOT NULL DEFAULT 0;

CREATE TABLE character_persona_versions (
    card_id TEXT PRIMARY KEY,
    persona_hash TEXT NOT NULL
) WITHOUT ROWID;

DROP TRIGGER group_messages_insert;
DROP TRIGGER group_messages_delete;
DROP TRIGGER group_messages_search_update;
DROP VIEW group_messages_search_content;
CREATE VIEW group_messages_search_content AS
    SELECT row_id, search_terms FROM group_messages WHERE recalled=0 AND message_kind='chat';
CREATE TRIGGER group_messages_insert AFTER INSERT ON group_messages
WHEN new.recalled=0 AND new.message_kind='chat' BEGIN
    INSERT INTO group_messages_fts(rowid, search_terms) VALUES (new.row_id, new.search_terms);
END;
CREATE TRIGGER group_messages_delete AFTER DELETE ON group_messages
WHEN old.recalled=0 AND old.message_kind='chat' BEGIN
    INSERT INTO group_messages_fts(group_messages_fts, rowid, search_terms)
    VALUES ('delete', old.row_id, old.search_terms);
END;
CREATE TRIGGER group_messages_search_update AFTER UPDATE OF recalled, search_terms ON group_messages BEGIN
    INSERT INTO group_messages_fts(group_messages_fts, rowid, search_terms)
    SELECT 'delete', old.row_id, old.search_terms WHERE old.recalled=0 AND old.message_kind='chat';
    INSERT INTO group_messages_fts(rowid, search_terms)
    SELECT new.row_id, new.search_terms WHERE new.recalled=0 AND new.message_kind='chat';
END;
