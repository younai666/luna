-- History retains captions independently of catalogue membership.
CREATE TABLE IF NOT EXISTS sticker_history_labels (
    sha256 TEXT NOT NULL PRIMARY KEY,
    emotion TEXT NOT NULL,
    vibe TEXT NOT NULL,
    description TEXT NOT NULL,
    tags TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sticker_history_media (
    conversation_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    PRIMARY KEY(conversation_id, message_id),
    FOREIGN KEY(conversation_id, message_id)
        REFERENCES chat_messages(conversation_id, message_id) ON DELETE CASCADE
) WITHOUT ROWID;
