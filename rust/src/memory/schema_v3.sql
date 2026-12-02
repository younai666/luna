ALTER TABLE chat_messages ADD COLUMN local_minute INTEGER
    CHECK (local_minute BETWEEN 0 AND 1439);

ALTER TABLE observations ADD COLUMN explicit INTEGER NOT NULL DEFAULT 0;
ALTER TABLE conversations ADD COLUMN timed_count INTEGER NOT NULL DEFAULT 0;

CREATE INDEX chat_history_day ON chat_messages(conversation_id, local_date, local_minute, sent_at_ms)
    WHERE recalled=0;
CREATE INDEX chat_history_latest ON chat_messages(conversation_id, sent_at_ms DESC)
    WHERE recalled=0;
CREATE INDEX observations_recent_explicit ON observations(card_id, updated_at_ms DESC)
    WHERE explicit=1 AND state='active' AND manually_archived=0;
