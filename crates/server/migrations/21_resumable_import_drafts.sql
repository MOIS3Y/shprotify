-- Draft age is independent of the lifetime of a preview access ticket.
ALTER TABLE import_drafts ADD COLUMN ready_at INTEGER NOT NULL DEFAULT 0;
UPDATE import_drafts SET ready_at=unixepoch();

ALTER TABLE download_jobs ADD COLUMN draft_expired INTEGER NOT NULL DEFAULT 0
    CHECK (draft_expired IN (0, 1));
ALTER TABLE download_jobs ADD COLUMN phase TEXT
    CHECK (phase IN ('finding_source', 'downloading', 'converting'));
