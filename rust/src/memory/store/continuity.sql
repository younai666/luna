-- Additional semantics only for grounded notes. No copies of source text.
CREATE TABLE IF NOT EXISTS note_context (
    card_id TEXT NOT NULL, note_id TEXT NOT NULL,
    phase TEXT NOT NULL CHECK(phase IN ('open','closed','boundary','bond','update','review','edited')),
    previous_id TEXT,
    PRIMARY KEY(card_id,note_id),
    FOREIGN KEY(card_id,note_id) REFERENCES memories(card_id,note_id) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS note_sharing (
    card_id TEXT NOT NULL, note_id TEXT NOT NULL, group_id TEXT NOT NULL,
    PRIMARY KEY(card_id,note_id,group_id),
    FOREIGN KEY(card_id,note_id) REFERENCES memories(card_id,note_id) ON DELETE CASCADE,
    FOREIGN KEY(group_id,card_id) REFERENCES chat_group_members(group_id,card_id) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS revoke_note_sharing AFTER UPDATE OF content,group_summary,archived,retired,is_private ON memories
WHEN new.content<>old.content OR new.group_summary IS NOT old.group_summary OR new.archived OR new.retired OR new.is_private
BEGIN
    DELETE FROM note_sharing WHERE card_id=new.card_id AND note_id=new.note_id;
END;
-- A pending proposal is tied to the value the user saw, not just its ID.
CREATE TRIGGER IF NOT EXISTS invalidate_note_review AFTER UPDATE OF content,archived,retired ON memories
WHEN new.content<>old.content OR new.archived OR new.retired
BEGIN
    UPDATE memories SET retired=1,pending=0 WHERE card_id=new.card_id AND retired=0 AND note_id IN
        (SELECT note_id FROM note_context WHERE card_id=new.card_id AND phase='review' AND previous_id=new.note_id);
END;
CREATE TABLE IF NOT EXISTS moments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    author TEXT NOT NULL, body TEXT NOT NULL, photo BLOB,
    created_ms INTEGER NOT NULL, liked INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS moment_comments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    post INTEGER NOT NULL REFERENCES moments(id) ON DELETE CASCADE,
    author TEXT NOT NULL, body TEXT NOT NULL, created_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS moment_replies ON moment_comments(post,id);
CREATE TABLE IF NOT EXISTS muted_authors (card_id TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS role_quiet (
    card_id TEXT PRIMARY KEY REFERENCES proactive_role_state(card_id) ON DELETE CASCADE,
    until_ms INTEGER NOT NULL DEFAULT 0,
    nights INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS moments_recent ON moments(created_ms DESC,id DESC);
CREATE TABLE IF NOT EXISTS moment_comment_links (
    comment INTEGER PRIMARY KEY REFERENCES moment_comments(id) ON DELETE CASCADE,
    target INTEGER NOT NULL REFERENCES moment_comments(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS moment_targets ON moment_comment_links(target);
CREATE TABLE IF NOT EXISTS moment_drafts (
    slot TEXT PRIMARY KEY,
    post INTEGER REFERENCES moments(id) ON DELETE CASCADE,
    target INTEGER REFERENCES moment_comments(id) ON DELETE CASCADE,
    body TEXT NOT NULL
) WITHOUT ROWID;
-- Editing a caption must not rewrite megabytes of image data into the WAL.
CREATE TABLE IF NOT EXISTS moment_draft_photo (
    slot TEXT PRIMARY KEY REFERENCES moment_drafts(slot) ON DELETE CASCADE CHECK(slot='photo'),
    photo BLOB NOT NULL
) WITHOUT ROWID;
