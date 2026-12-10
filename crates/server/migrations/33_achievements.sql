CREATE TABLE achievement_progress (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    series_id TEXT NOT NULL,
    value INTEGER NOT NULL CHECK (value >= 0),
    PRIMARY KEY (user_id, series_id)
) STRICT;

CREATE TABLE achievement_unlocks (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    achievement_id TEXT NOT NULL,
    unlocked_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (user_id, achievement_id)
) STRICT;

INSERT INTO achievement_progress (user_id, series_id, value)
SELECT user_id, 'listening', CAST(total(listened_ms) AS INTEGER)
FROM playback_events WHERE kind = 'full' GROUP BY user_id;
