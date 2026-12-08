CREATE TABLE private_chat_conversations (
    id TEXT PRIMARY KEY NOT NULL,
    card_id TEXT,
    title TEXT NOT NULL,
    pinned INTEGER NOT NULL CHECK (pinned IN (0, 1)),
    archived INTEGER NOT NULL CHECK (archived IN (0, 1)),
    unread_count INTEGER NOT NULL CHECK (unread_count >= 0),
    list_order INTEGER NOT NULL
);

CREATE TABLE private_chat_messages (
    conversation_id TEXT NOT NULL REFERENCES private_chat_conversations(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    position INTEGER NOT NULL,
    payload TEXT NOT NULL,
    deferred INTEGER GENERATED ALWAYS AS (json_extract(payload, '$.replyDeferred')) VIRTUAL,
    sent_at_ms INTEGER GENERATED ALWAYS AS (json_extract(payload, '$.sentAtMs')) VIRTUAL,
    PRIMARY KEY (conversation_id, id)
) WITHOUT ROWID;

CREATE INDEX private_chat_order ON private_chat_messages(conversation_id, position);
CREATE INDEX private_chat_visible ON private_chat_messages(conversation_id, position)
    WHERE deferred = 0;
CREATE INDEX private_chat_timed ON private_chat_messages(conversation_id, position)
    WHERE deferred = 0 AND sent_at_ms > 0;
CREATE INDEX private_chat_deferred ON private_chat_messages(conversation_id)
    WHERE deferred = 1;

-- Existence of this row marks legacy import committed. An outstanding archive
-- rename is recorded here so a restart can finish it without rereading JSON.
CREATE TABLE private_chat_state (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    active_conversation_id TEXT REFERENCES private_chat_conversations(id) ON DELETE SET NULL,
    conversation_seq INTEGER NOT NULL,
    message_seq INTEGER NOT NULL,
    unique_message_ids INTEGER NOT NULL CHECK (unique_message_ids = 1),
    legacy_to_archive TEXT
);

CREATE TABLE private_chat_sent_drafts (
    scope TEXT PRIMARY KEY NOT NULL,
    revision INTEGER NOT NULL CHECK (revision > 0)
) WITHOUT ROWID;

CREATE TABLE private_chat_composer_drafts (
    scope TEXT PRIMARY KEY NOT NULL,
    revision INTEGER NOT NULL CHECK (revision > 0),
    text TEXT NOT NULL,
    quote_id TEXT,
    photos TEXT NOT NULL
) WITHOUT ROWID;

PRAGMA user_version = 1;
