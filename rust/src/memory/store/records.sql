CREATE TABLE memories (
    row_id INTEGER PRIMARY KEY,
    card_id TEXT NOT NULL REFERENCES role_memory(card_id) ON DELETE CASCADE,
    note_id TEXT NOT NULL,
    kind INTEGER NOT NULL CHECK(kind IN (0,1,2)),
    origin INTEGER NOT NULL CHECK(origin IN (0,1,2,3)),
    topic TEXT NOT NULL,
    subject TEXT NOT NULL DEFAULT '',
    content TEXT NOT NULL,
    normalized TEXT NOT NULL,
    terms TEXT NOT NULL,
    tags TEXT NOT NULL DEFAULT '',
    importance INTEGER NOT NULL CHECK(importance BETWEEN 1 AND 5),
    emotion INTEGER NOT NULL DEFAULT 0 CHECK(emotion BETWEEN 0 AND 5),
    pinned INTEGER NOT NULL DEFAULT 0,
    archived INTEGER NOT NULL DEFAULT 0,
    retired INTEGER NOT NULL DEFAULT 0,
    expires_on TEXT,
    followed_up_at_ms INTEGER,
    checkin_lease_ms INTEGER,
    checkin_delivery TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    source_at_ms INTEGER NOT NULL,
    strength REAL NOT NULL DEFAULT 1,
    strength_on TEXT NOT NULL,
    evidence_count INTEGER NOT NULL DEFAULT 1,
    evidence_on TEXT NOT NULL,
    accessed_at INTEGER NOT NULL DEFAULT 0,
    pending INTEGER NOT NULL DEFAULT 0,
    -- The role's actual line for a mutually confirmed exchange.
    role_quote TEXT,
    role_first INTEGER NOT NULL DEFAULT 0,
    UNIQUE(card_id, note_id)
);
CREATE INDEX memories_live_key ON memories(card_id, kind, normalized) WHERE retired=0;
CREATE INDEX memories_by_topic ON memories(card_id, topic, subject) WHERE retired=0;
CREATE INDEX memories_by_card ON memories(card_id, retired, pinned DESC, updated_at_ms DESC);
CREATE INDEX memories_explicit ON memories(card_id, updated_at_ms DESC) WHERE origin=2 AND retired=0 AND archived=0;
CREATE VIRTUAL TABLE memory_fts USING fts5(terms, content='memories', content_rowid='row_id');
CREATE TRIGGER memory_insert AFTER INSERT ON memories BEGIN
    INSERT INTO memory_fts(rowid, terms) VALUES (new.row_id, new.terms);
END;
CREATE TRIGGER memory_delete AFTER DELETE ON memories BEGIN
    INSERT INTO memory_fts(memory_fts, rowid, terms) VALUES ('delete', old.row_id, old.terms);
END;
CREATE TRIGGER memory_update_terms AFTER UPDATE OF terms ON memories BEGIN
    INSERT INTO memory_fts(memory_fts, rowid, terms) VALUES ('delete', old.row_id, old.terms);
    INSERT INTO memory_fts(rowid, terms) VALUES (new.row_id, new.terms);
END;

CREATE TABLE memory_evidence (
    card_id TEXT NOT NULL,
    note_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    PRIMARY KEY(card_id, note_id, conversation_id, message_id),
    FOREIGN KEY(card_id, note_id) REFERENCES memories(card_id, note_id) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX evidence_message ON memory_evidence(conversation_id, message_id);
CREATE VIEW hidden_memory_sources AS
    SELECT e.conversation_id,e.message_id FROM memory_evidence e JOIN memories m USING(card_id,note_id)
    WHERE m.archived=1 OR m.retired=1;
CREATE TABLE memory_entities (
    card_id TEXT NOT NULL,
    entity TEXT NOT NULL,
    note_id TEXT NOT NULL,
    PRIMARY KEY(card_id, entity, note_id),
    FOREIGN KEY(card_id, note_id) REFERENCES memories(card_id, note_id) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX entities_by_note ON memory_entities(card_id, note_id, entity);

CREATE TABLE recent_states (
    card_id TEXT NOT NULL REFERENCES role_memory(card_id) ON DELETE CASCADE,
    conversation_id TEXT NOT NULL REFERENCES conversations(conversation_id) ON DELETE CASCADE,
    message_id TEXT NOT NULL,
    content TEXT NOT NULL,
    expires_at_ms INTEGER NOT NULL,
    PRIMARY KEY(conversation_id, message_id)
) WITHOUT ROWID;
CREATE INDEX recent_states_by_role ON recent_states(card_id, expires_at_ms DESC);
CREATE TABLE portrait_sources (
    card_id TEXT NOT NULL,
    note_id TEXT NOT NULL,
    PRIMARY KEY(card_id,note_id),
    FOREIGN KEY(card_id,note_id) REFERENCES memories(card_id,note_id) ON DELETE CASCADE
) WITHOUT ROWID;
