CREATE TABLE stickers (
    sticker_id TEXT NOT NULL PRIMARY KEY,
    file_path TEXT NOT NULL,
    thumb_path TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    is_animated INTEGER NOT NULL CHECK(is_animated IN (0, 1)),
    width INTEGER NOT NULL CHECK(width > 0),
    height INTEGER NOT NULL CHECK(height > 0),
    sha256 TEXT NOT NULL,
    sort_order INTEGER NOT NULL,
    created_at_ms INTEGER NOT NULL,
    library_scope TEXT NOT NULL DEFAULT 'user' CHECK(library_scope IN ('user', 'ai')),
    emotion TEXT,
    vibe TEXT,
    description TEXT,
    tags TEXT,
    tagged_at_ms INTEGER,
    use_count INTEGER NOT NULL DEFAULT 0,
    last_used_at_ms INTEGER,
    UNIQUE(library_scope, sha256)
);
CREATE INDEX stickers_order ON stickers(library_scope, sort_order, sticker_id);
CREATE VIRTUAL TABLE ai_stickers_fts USING fts5(sticker_id UNINDEXED, terms);
CREATE TRIGGER ai_stickers_delete AFTER DELETE ON stickers WHEN old.library_scope='ai' BEGIN
    DELETE FROM ai_stickers_fts WHERE rowid=old.rowid;
END;

CREATE TABLE role_sticker_taste (
    card_id TEXT NOT NULL PRIMARY KEY,
    preferred_vibes TEXT NOT NULL,
    avoid_vibes TEXT NOT NULL,
    usage_tendency REAL NOT NULL,
    updated_at_ms INTEGER NOT NULL
);
CREATE TABLE role_sticker_pocket (
    card_id TEXT NOT NULL,
    sticker_id TEXT NOT NULL REFERENCES stickers(sticker_id) ON DELETE CASCADE,
    affinity REAL NOT NULL,
    stolen_from TEXT,
    stolen_at_ms INTEGER,
    last_sent_at_ms INTEGER,
    last_feedback_message_id TEXT,
    PRIMARY KEY(card_id, sticker_id)
);
CREATE INDEX role_sticker_pocket_sticker ON role_sticker_pocket(sticker_id);
