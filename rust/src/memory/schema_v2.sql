ALTER TABLE observations ADD COLUMN engaged_on TEXT NOT NULL DEFAULT '';
ALTER TABLE observations ADD COLUMN last_recalled_on TEXT NOT NULL DEFAULT '';
ALTER TABLE observations ADD COLUMN recall_days INTEGER NOT NULL DEFAULT 0;
ALTER TABLE observations ADD COLUMN manually_archived INTEGER NOT NULL DEFAULT 0;

CREATE TABLE memory_activity_days (
    card_id TEXT NOT NULL REFERENCES role_memory(card_id) ON DELETE CASCADE,
    local_date TEXT NOT NULL,
    PRIMARY KEY(card_id, local_date)
) WITHOUT ROWID;

INSERT OR IGNORE INTO memory_activity_days (card_id, local_date)
SELECT c.card_id, coalesce(nullif(m.local_date, ''), strftime('%Y-%m-%d', m.sent_at_ms / 1000, 'unixepoch'))
FROM chat_messages m JOIN conversations c USING(conversation_id) JOIN role_memory r USING(card_id)
WHERE m.is_user=1 AND m.recalled=0 AND c.deleted=0 AND r.deleted=0
  AND (m.local_date<>'' OR m.sent_at_ms>0)
  AND (r.cleared_at_ms=0 OR m.sent_at_ms>r.cleared_at_ms);
