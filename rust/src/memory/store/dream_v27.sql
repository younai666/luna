-- Schema v27: lossless DM raw FTS5 projection, materialized is_current index
-- (maintained by narrow O(1) triggers scoped to (card_id, topic, subject)),
-- and Dream Wiki / CoW staging tables. ALTER TABLE statements run idempotently
-- in migration.rs so both fresh and upgraded DBs converge to the exact same DDL.

CREATE VIRTUAL TABLE IF NOT EXISTS chat_raw_fts USING fts5(
    raw_terms,
    content='chat_messages',
    content_rowid='row_id',
    tokenize='unicode61'
);

CREATE TRIGGER IF NOT EXISTS chat_raw_fts_ai AFTER INSERT ON chat_messages
WHEN new.recalled = 0 AND new.raw_terms != ''
BEGIN
    INSERT INTO chat_raw_fts(rowid, raw_terms) VALUES (new.row_id, new.raw_terms);
END;

CREATE TRIGGER IF NOT EXISTS chat_raw_fts_ad AFTER DELETE ON chat_messages
WHEN old.recalled = 0 AND old.raw_terms != ''
BEGIN
    INSERT INTO chat_raw_fts(chat_raw_fts, rowid, raw_terms) VALUES ('delete', old.row_id, old.raw_terms);
END;

CREATE TRIGGER IF NOT EXISTS chat_raw_fts_au AFTER UPDATE OF recalled, raw_terms ON chat_messages
BEGIN
    INSERT INTO chat_raw_fts(chat_raw_fts, rowid, raw_terms)
    SELECT 'delete', old.row_id, old.raw_terms WHERE old.recalled = 0 AND old.raw_terms != '';
    INSERT INTO chat_raw_fts(rowid, raw_terms)
    SELECT new.row_id, new.raw_terms WHERE new.recalled = 0 AND new.raw_terms != '';
END;

CREATE INDEX IF NOT EXISTS memories_card_current_idx
    ON memories(card_id, source_scope, retired, archived, is_current, updated_at_ms DESC);

CREATE TRIGGER IF NOT EXISTS memories_is_current_ai AFTER INSERT ON memories
BEGIN
    UPDATE memories SET is_current = CASE
        WHEN retired<>0 OR archived<>0 THEN 0
        WHEN source_scope<>'dm' THEN 1
        WHEN (kind<>2 AND event_on IS NULL AND expires_on IS NULL AND NOT EXISTS (
            SELECT 1 FROM note_context x WHERE x.card_id=memories.card_id AND x.note_id=memories.note_id
            AND x.phase IN ('open','closed','boundary','bond'))) THEN 1
        WHEN NOT EXISTS (
            SELECT 1 FROM memories n LEFT JOIN note_context v USING(card_id,note_id)
            WHERE n.card_id=memories.card_id AND n.topic=memories.topic AND n.subject=memories.subject
            AND n.retired=0 AND n.archived=0 AND n.source_scope='dm'
            AND (n.source_at_ms,n.row_id)>(memories.source_at_ms,memories.row_id)
            AND ((n.kind=memories.kind AND (memories.kind=2 OR v.phase IN ('open','closed','boundary','bond')))
                 OR (memories.kind=1 AND v.phase='boundary'))) THEN 1
        ELSE 0
    END
    WHERE card_id=new.card_id AND topic=new.topic AND subject=new.subject;
END;

CREATE TRIGGER IF NOT EXISTS memories_is_current_au
AFTER UPDATE OF topic, subject, kind, retired, archived, event_on, expires_on, source_at_ms, source_scope ON memories
BEGIN
    UPDATE memories SET is_current = CASE
        WHEN retired<>0 OR archived<>0 THEN 0
        WHEN source_scope<>'dm' THEN 1
        WHEN (kind<>2 AND event_on IS NULL AND expires_on IS NULL AND NOT EXISTS (
            SELECT 1 FROM note_context x WHERE x.card_id=memories.card_id AND x.note_id=memories.note_id
            AND x.phase IN ('open','closed','boundary','bond'))) THEN 1
        WHEN NOT EXISTS (
            SELECT 1 FROM memories n LEFT JOIN note_context v USING(card_id,note_id)
            WHERE n.card_id=memories.card_id AND n.topic=memories.topic AND n.subject=memories.subject
            AND n.retired=0 AND n.archived=0 AND n.source_scope='dm'
            AND (n.source_at_ms,n.row_id)>(memories.source_at_ms,memories.row_id)
            AND ((n.kind=memories.kind AND (memories.kind=2 OR v.phase IN ('open','closed','boundary','bond')))
                 OR (memories.kind=1 AND v.phase='boundary'))) THEN 1
        ELSE 0
    END
    WHERE card_id=new.card_id AND topic=new.topic AND subject=new.subject;
    UPDATE memories SET is_current = CASE
        WHEN retired<>0 OR archived<>0 THEN 0
        WHEN source_scope<>'dm' THEN 1
        WHEN (kind<>2 AND event_on IS NULL AND expires_on IS NULL AND NOT EXISTS (
            SELECT 1 FROM note_context x WHERE x.card_id=memories.card_id AND x.note_id=memories.note_id
            AND x.phase IN ('open','closed','boundary','bond'))) THEN 1
        WHEN NOT EXISTS (
            SELECT 1 FROM memories n LEFT JOIN note_context v USING(card_id,note_id)
            WHERE n.card_id=memories.card_id AND n.topic=memories.topic AND n.subject=memories.subject
            AND n.retired=0 AND n.archived=0 AND n.source_scope='dm'
            AND (n.source_at_ms,n.row_id)>(memories.source_at_ms,memories.row_id)
            AND ((n.kind=memories.kind AND (memories.kind=2 OR v.phase IN ('open','closed','boundary','bond')))
                 OR (memories.kind=1 AND v.phase='boundary'))) THEN 1
        ELSE 0
    END
    WHERE (old.card_id<>new.card_id OR old.topic<>new.topic OR old.subject<>new.subject)
      AND card_id=old.card_id AND topic=old.topic AND subject=old.subject;
END;

CREATE TRIGGER IF NOT EXISTS memories_is_current_ad AFTER DELETE ON memories
BEGIN
    UPDATE memories SET is_current = CASE
        WHEN retired<>0 OR archived<>0 THEN 0
        WHEN source_scope<>'dm' THEN 1
        WHEN (kind<>2 AND event_on IS NULL AND expires_on IS NULL AND NOT EXISTS (
            SELECT 1 FROM note_context x WHERE x.card_id=memories.card_id AND x.note_id=memories.note_id
            AND x.phase IN ('open','closed','boundary','bond'))) THEN 1
        WHEN NOT EXISTS (
            SELECT 1 FROM memories n LEFT JOIN note_context v USING(card_id,note_id)
            WHERE n.card_id=memories.card_id AND n.topic=memories.topic AND n.subject=memories.subject
            AND n.retired=0 AND n.archived=0 AND n.source_scope='dm'
            AND (n.source_at_ms,n.row_id)>(memories.source_at_ms,memories.row_id)
            AND ((n.kind=memories.kind AND (memories.kind=2 OR v.phase IN ('open','closed','boundary','bond')))
                 OR (memories.kind=1 AND v.phase='boundary'))) THEN 1
        ELSE 0
    END
    WHERE card_id=old.card_id AND topic=old.topic AND subject=old.subject;
END;

CREATE TRIGGER IF NOT EXISTS note_context_is_current_ai AFTER INSERT ON note_context
BEGIN
    UPDATE memories SET is_current = CASE
        WHEN retired<>0 OR archived<>0 THEN 0
        WHEN source_scope<>'dm' THEN 1
        WHEN (kind<>2 AND event_on IS NULL AND expires_on IS NULL AND NOT EXISTS (
            SELECT 1 FROM note_context x WHERE x.card_id=memories.card_id AND x.note_id=memories.note_id
            AND x.phase IN ('open','closed','boundary','bond'))) THEN 1
        WHEN NOT EXISTS (
            SELECT 1 FROM memories n LEFT JOIN note_context v USING(card_id,note_id)
            WHERE n.card_id=memories.card_id AND n.topic=memories.topic AND n.subject=memories.subject
            AND n.retired=0 AND n.archived=0 AND n.source_scope='dm'
            AND (n.source_at_ms,n.row_id)>(memories.source_at_ms,memories.row_id)
            AND ((n.kind=memories.kind AND (memories.kind=2 OR v.phase IN ('open','closed','boundary','bond')))
                 OR (memories.kind=1 AND v.phase='boundary'))) THEN 1
        ELSE 0
    END
    WHERE card_id=new.card_id AND (topic, subject) IN (
        SELECT topic, subject FROM memories WHERE card_id=new.card_id AND note_id=new.note_id
    );
END;

CREATE TRIGGER IF NOT EXISTS note_context_is_current_au AFTER UPDATE OF phase ON note_context
BEGIN
    UPDATE memories SET is_current = CASE
        WHEN retired<>0 OR archived<>0 THEN 0
        WHEN source_scope<>'dm' THEN 1
        WHEN (kind<>2 AND event_on IS NULL AND expires_on IS NULL AND NOT EXISTS (
            SELECT 1 FROM note_context x WHERE x.card_id=memories.card_id AND x.note_id=memories.note_id
            AND x.phase IN ('open','closed','boundary','bond'))) THEN 1
        WHEN NOT EXISTS (
            SELECT 1 FROM memories n LEFT JOIN note_context v USING(card_id,note_id)
            WHERE n.card_id=memories.card_id AND n.topic=memories.topic AND n.subject=memories.subject
            AND n.retired=0 AND n.archived=0 AND n.source_scope='dm'
            AND (n.source_at_ms,n.row_id)>(memories.source_at_ms,memories.row_id)
            AND ((n.kind=memories.kind AND (memories.kind=2 OR v.phase IN ('open','closed','boundary','bond')))
                 OR (memories.kind=1 AND v.phase='boundary'))) THEN 1
        ELSE 0
    END
    WHERE card_id=new.card_id AND (topic, subject) IN (
        SELECT topic, subject FROM memories WHERE card_id=new.card_id AND note_id=new.note_id
    );
END;

CREATE TRIGGER IF NOT EXISTS note_context_is_current_ad AFTER DELETE ON note_context
BEGIN
    UPDATE memories SET is_current = CASE
        WHEN retired<>0 OR archived<>0 THEN 0
        WHEN source_scope<>'dm' THEN 1
        WHEN (kind<>2 AND event_on IS NULL AND expires_on IS NULL AND NOT EXISTS (
            SELECT 1 FROM note_context x WHERE x.card_id=memories.card_id AND x.note_id=memories.note_id
            AND x.phase IN ('open','closed','boundary','bond'))) THEN 1
        WHEN NOT EXISTS (
            SELECT 1 FROM memories n LEFT JOIN note_context v USING(card_id,note_id)
            WHERE n.card_id=memories.card_id AND n.topic=memories.topic AND n.subject=memories.subject
            AND n.retired=0 AND n.archived=0 AND n.source_scope='dm'
            AND (n.source_at_ms,n.row_id)>(memories.source_at_ms,memories.row_id)
            AND ((n.kind=memories.kind AND (memories.kind=2 OR v.phase IN ('open','closed','boundary','bond')))
                 OR (memories.kind=1 AND v.phase='boundary'))) THEN 1
        ELSE 0
    END
    WHERE card_id=old.card_id AND (topic, subject) IN (
        SELECT topic, subject FROM memories WHERE card_id=old.card_id AND note_id=old.note_id
    );
END;

CREATE TABLE IF NOT EXISTS dream_topics (
    card_id TEXT NOT NULL,
    slug TEXT NOT NULL,
    title TEXT NOT NULL,
    summary TEXT NOT NULL,
    body TEXT NOT NULL,
    display_order INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (card_id, slug)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS dream_topic_sources (
    card_id TEXT NOT NULL,
    slug TEXT NOT NULL,
    source_type TEXT NOT NULL CHECK(source_type IN ('note', 'message')),
    source_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (card_id, slug, source_type, source_id, conversation_id),
    FOREIGN KEY (card_id, slug) REFERENCES dream_topics(card_id, slug) ON DELETE CASCADE
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS dream_runs (
    run_id TEXT PRIMARY KEY,
    card_id TEXT NOT NULL,
    mode TEXT NOT NULL CHECK(mode IN ('local', 'sleep', 'manual', 'idle')),
    status TEXT NOT NULL CHECK(status IN ('staged', 'committed', 'aborted', 'failed')),
    started_at_ms INTEGER NOT NULL,
    finished_at_ms INTEGER NOT NULL DEFAULT 0,
    merged_count INTEGER NOT NULL DEFAULT 0,
    superseded_count INTEGER NOT NULL DEFAULT 0,
    review_count INTEGER NOT NULL DEFAULT 0,
    topics_updated INTEGER NOT NULL DEFAULT 0,
    impression_updated INTEGER NOT NULL DEFAULT 0,
    error_code TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS dream_runs_card_time ON dream_runs(card_id, started_at_ms DESC);

CREATE TABLE IF NOT EXISTS dream_staging (
    run_id TEXT NOT NULL,
    card_id TEXT NOT NULL,
    base_revision INTEGER NOT NULL,
    base_epoch INTEGER NOT NULL,
    payload_json TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY (run_id)
);
