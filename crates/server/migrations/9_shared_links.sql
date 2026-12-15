-- An owner can copy an existing link again. Its random secret is never a
-- login credential. Only the short-lived media tickets appear in media URLs.
CREATE TABLE shared_links (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    secret TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK(kind IN ('recording','release','artist','playlist')),
    title TEXT NOT NULL,
    description TEXT NOT NULL CHECK(length(description)<=500),
    downloads INTEGER NOT NULL CHECK(downloads IN (0,1)),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    expires_at INTEGER,
    visits INTEGER NOT NULL DEFAULT 0,
    last_visited_at INTEGER
) STRICT;
CREATE INDEX shared_links_owner ON shared_links(user_id,id);

-- Keep occurrences, including repeats. A new file cannot inherit a grant.
CREATE TABLE shared_tracks (
    share_id INTEGER NOT NULL REFERENCES shared_links(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    file_id INTEGER NOT NULL REFERENCES audio_files(id) ON DELETE CASCADE,
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    sha256 TEXT NOT NULL,
    PRIMARY KEY (share_id,position)
) STRICT;
CREATE INDEX shared_tracks_file ON shared_tracks(file_id);
CREATE INDEX shared_tracks_recording ON shared_tracks(recording_id);

CREATE TABLE share_tickets (
    digest TEXT PRIMARY KEY,
    share_id INTEGER NOT NULL REFERENCES shared_links(id) ON DELETE CASCADE,
    expires_at INTEGER NOT NULL
) STRICT;
CREATE INDEX share_ticket_expiry ON share_tickets(expires_at);
CREATE INDEX share_ticket_link ON share_tickets(share_id,expires_at);

CREATE VIEW playable_shared_tracks AS
SELECT t.share_id,t.position,t.recording_id,t.file_id
FROM shared_tracks t
JOIN playable_audio_files f ON f.id=t.file_id AND f.recording_id=t.recording_id
JOIN audio_file_hashes h ON h.file_id=t.file_id AND h.sha256=t.sha256;
