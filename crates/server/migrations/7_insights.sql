-- Use one calendar across devices. Playback events stay in UTC.
ALTER TABLE users ADD COLUMN listening_timezone TEXT;

-- Freeze the first completed edition, independent of catalog lifetimes.
CREATE TABLE yearly_recaps (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    year INTEGER NOT NULL,
    document TEXT NOT NULL CHECK (json_valid(document)),
    PRIMARY KEY (user_id, year)
) STRICT;
