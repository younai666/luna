ALTER TABLE memories ADD COLUMN source_scope TEXT NOT NULL DEFAULT 'dm'
    CHECK (source_scope = 'dm' OR source_scope GLOB 'group:?*');
ALTER TABLE memories ADD COLUMN is_private INTEGER NOT NULL DEFAULT 0 CHECK (is_private IN (0,1));
-- A NULL summary means the fact was never cleared for sharing with a group.
ALTER TABLE memories ADD COLUMN group_summary TEXT;

ALTER TABLE chat_groups ADD COLUMN observed_position INTEGER NOT NULL DEFAULT 0;
-- Positions restart on clear. A pending observer must also match this epoch.
ALTER TABLE chat_groups ADD COLUMN observation_epoch INTEGER NOT NULL DEFAULT 0;

CREATE TABLE group_lore (
    group_id TEXT NOT NULL REFERENCES chat_groups(group_id) ON DELETE CASCADE,
    lore_id TEXT NOT NULL,
    content TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY(group_id,lore_id)
) WITHOUT ROWID;

CREATE TABLE group_member_relations (
    group_id TEXT NOT NULL REFERENCES chat_groups(group_id) ON DELETE CASCADE,
    from_card_id TEXT NOT NULL,
    to_card_id TEXT NOT NULL,
    impression TEXT NOT NULL CHECK(length(impression) BETWEEN 1 AND 30),
    updated_at_ms INTEGER NOT NULL,
    CHECK(from_card_id<>to_card_id),
    PRIMARY KEY(group_id,from_card_id,to_card_id)
) WITHOUT ROWID;

CREATE INDEX group_messages_own_recent ON group_messages(sender_card_id,sent_at_ms DESC)
    WHERE recalled=0 AND sender_card_id IS NOT NULL;
CREATE INDEX memories_group_daily ON memories(card_id,source_at_ms DESC)
    WHERE source_scope='dm' AND group_summary IS NOT NULL AND is_private=0
    AND kind=0 AND emotion<4 AND retired=0 AND archived=0;

DROP VIEW hidden_memory_sources;
CREATE VIEW hidden_memory_sources AS
    SELECT conversation_id,message_id FROM forgotten_chat_sources
    UNION ALL
    SELECT e.conversation_id,e.message_id FROM memory_evidence e JOIN memories m USING(card_id,note_id)
    WHERE m.source_scope='dm' AND (m.archived=1 OR m.retired=1);

CREATE VIEW hidden_group_memory_sources AS
    SELECT e.card_id,e.conversation_id AS group_id,e.message_id
    FROM memory_evidence e JOIN memories m USING(card_id,note_id)
    WHERE m.source_scope='group:'||e.conversation_id AND (m.archived=1 OR m.retired=1);
