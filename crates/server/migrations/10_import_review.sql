-- Verified staged audio awaiting explicit publication by its owner.
CREATE TABLE import_drafts (
    job_id INTEGER PRIMARY KEY REFERENCES download_jobs(id) ON DELETE CASCADE,
    sha256 TEXT NOT NULL,
    format TEXT NOT NULL,
    draft TEXT NOT NULL CHECK (json_valid(draft)),
    ticket_digest TEXT UNIQUE,
    parent_digest TEXT,
    expires_at INTEGER
) STRICT;

ALTER TABLE recordings ADD COLUMN confirmed INTEGER NOT NULL DEFAULT 0
    CHECK (confirmed IN (0, 1));
