CREATE TABLE discovery_playback_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    event_id TEXT NOT NULL,
    candidate_id INTEGER NOT NULL,
    collection_id TEXT NOT NULL,
    collection_title TEXT NOT NULL,
    document TEXT NOT NULL CHECK (json_valid(document)),
    started_at INTEGER NOT NULL CHECK (started_at >= 0),
    listened_ms INTEGER NOT NULL CHECK (listened_ms > 0),
    duration_ms INTEGER CHECK (duration_ms >= listened_ms),
    kind TEXT NOT NULL CHECK (kind IN ('full', 'short')),
    received_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    UNIQUE (user_id, event_id)
) STRICT;

CREATE INDEX discovery_playback_history
    ON discovery_playback_events(user_id, started_at DESC, id DESC);

CREATE INDEX discovery_playback_candidate
    ON discovery_playback_events(user_id, candidate_id);
