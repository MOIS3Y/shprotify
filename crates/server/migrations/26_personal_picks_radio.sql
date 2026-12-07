-- Keep an owned playback snapshot usable across feed refreshes.
CREATE TABLE discovery_radio_sessions (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    candidate_ids TEXT NOT NULL CHECK(json_valid(candidate_ids)),
    expires_at INTEGER NOT NULL
) STRICT;

CREATE INDEX discovery_radio_sessions_owner
    ON discovery_radio_sessions(user_id, expires_at);

-- Radio and import review can stream the same owned draft independently.
CREATE TABLE import_preview_tickets (
    digest TEXT PRIMARY KEY NOT NULL,
    job_id INTEGER NOT NULL REFERENCES import_drafts(job_id) ON DELETE CASCADE,
    parent_digest TEXT NOT NULL,
    expires_at INTEGER NOT NULL
) STRICT;
CREATE INDEX import_preview_tickets_job ON import_preview_tickets(job_id);

INSERT INTO import_preview_tickets
SELECT ticket_digest,job_id,parent_digest,expires_at FROM import_drafts
WHERE ticket_digest IS NOT NULL AND parent_digest IS NOT NULL
  AND expires_at>unixepoch();

CREATE TABLE preview_lyrics_cache (
    signature BLOB PRIMARY KEY NOT NULL CHECK(length(signature)=32),
    result TEXT NOT NULL CHECK(json_valid(result)),
    expires_at INTEGER NOT NULL
) STRICT;
