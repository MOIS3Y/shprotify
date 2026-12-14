-- Only the current occupant can claim a path. A displaced file keeps its
-- last known location and hash until it returns or retention expires.
ALTER TABLE audio_files ALTER COLUMN path DROP NOT NULL;

CREATE TEMP TABLE saved_sources AS SELECT * FROM external_audio_sources;
DROP TABLE external_audio_sources;

CREATE TABLE external_audio_sources (
    file_id INTEGER PRIMARY KEY REFERENCES audio_files(id) ON DELETE CASCADE,
    root TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    seen_in_scan INTEGER NOT NULL,
    missing_since INTEGER,
    available INTEGER NOT NULL DEFAULT 1 CHECK (available IN (0, 1)),
    audio_sha256 TEXT
) STRICT;

INSERT INTO external_audio_sources (
    file_id, root, relative_path, seen_in_scan, missing_since, available
)
SELECT file_id, root, relative_path, seen_in_scan, missing_since, available
FROM saved_sources;
DROP TABLE saved_sources;

-- Populate packet digests on the first scan after upgrading.
DELETE FROM audio_file_states WHERE file_id IN (
    SELECT file_id FROM external_audio_sources
);
