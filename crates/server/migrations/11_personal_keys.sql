-- Old keys keep their digest and owner. Their creation time was not recorded.
ALTER TABLE user_keys RENAME TO legacy_user_keys;

CREATE TABLE user_keys (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    digest TEXT NOT NULL UNIQUE CHECK (length(digest) = 64),
    name TEXT NOT NULL DEFAULT 'CLI key' CHECK (length(name) BETWEEN 1 AND 64),
    created_at INTEGER DEFAULT (unixepoch())
) STRICT;

INSERT INTO user_keys (user_id, digest, name, created_at)
SELECT user_id, digest, 'Legacy key', NULL FROM legacy_user_keys;

DROP TABLE legacy_user_keys;
CREATE INDEX user_keys_user_id ON user_keys(user_id);
