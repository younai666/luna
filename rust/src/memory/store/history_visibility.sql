CREATE TRIGGER IF NOT EXISTS chat_update_terms AFTER UPDATE OF terms ON chat_messages BEGIN
    INSERT INTO chat_fts(chat_fts,rowid,terms) VALUES ('delete',old.row_id,old.terms);
    INSERT INTO chat_fts(rowid,terms) VALUES (new.row_id,new.terms);
END;
CREATE INDEX IF NOT EXISTS chat_retracted ON chat_messages(conversation_id) WHERE recalled=1;
CREATE TABLE IF NOT EXISTS forgotten_chat_sources (
    conversation_id TEXT NOT NULL REFERENCES conversations(conversation_id) ON DELETE CASCADE,
    message_id TEXT NOT NULL,
    PRIMARY KEY(conversation_id,message_id)
) WITHOUT ROWID;
DROP VIEW hidden_memory_sources;
CREATE VIEW hidden_memory_sources AS
    SELECT conversation_id,message_id FROM forgotten_chat_sources
    UNION ALL
    SELECT e.conversation_id,e.message_id FROM memory_evidence e JOIN memories m USING(card_id,note_id)
    WHERE m.archived=1 OR m.retired=1;

UPDATE chat_messages SET content='',searchable='',terms='',expires_on=NULL
WHERE recalled=1 AND (content<>'' OR searchable<>'' OR terms<>'' OR expires_on IS NOT NULL);
DELETE FROM recent_states WHERE EXISTS (SELECT 1 FROM chat_messages m
    WHERE m.conversation_id=recent_states.conversation_id AND m.message_id=recent_states.message_id AND m.recalled=1);
CREATE INDEX IF NOT EXISTS explicit_source_time ON memories(card_id,source_at_ms) WHERE origin=2;
