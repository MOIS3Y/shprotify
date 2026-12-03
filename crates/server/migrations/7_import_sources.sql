-- Keep earlier acquisition history and distinguish new local uploads.
ALTER TABLE download_jobs ADD COLUMN source TEXT NOT NULL DEFAULT 'youtube'
    CHECK (length(source) BETWEEN 1 AND 32);
