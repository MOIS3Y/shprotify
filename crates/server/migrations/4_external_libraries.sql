-- Existing roots are adopted by their original canonical path once.
-- A disconnected source retains its last location for track details.
CREATE TABLE external_libraries (
    id INTEGER PRIMARY KEY,
    source_id TEXT UNIQUE,
    root TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 0 CHECK(active IN (0,1))
) STRICT;

CREATE UNIQUE INDEX one_active_library_per_root
    ON external_libraries(root) WHERE active=1;

INSERT INTO external_libraries(root)
    SELECT DISTINCT root FROM external_audio_sources;

-- Namespace scanner credit and album keys by the permanent numeric key.
-- Absolute names cannot collide with the new relative keys.
UPDATE scan_artist_matches AS a SET directory=CAST(l.id AS TEXT)
FROM external_libraries AS l WHERE l.root=a.directory;

UPDATE scan_release_matches AS m SET directory=
    CAST(l.id AS TEXT) || substr(m.directory,length(rtrim(l.root,'/'))+1)
FROM external_libraries AS l
WHERE EXISTS (
    SELECT 1 FROM release_tracks t
    JOIN audio_files f ON f.recording_id=t.recording_id
    JOIN external_audio_sources e ON e.file_id=f.id
    WHERE t.release_id=m.release_id AND e.root=l.root
) AND (m.directory=l.root OR
       instr(m.directory,rtrim(l.root,'/')||'/')=1);

CREATE TEMP TABLE saved_sources AS SELECT * FROM external_audio_sources;
DROP TABLE external_audio_sources;
CREATE TABLE external_audio_sources (
    file_id INTEGER PRIMARY KEY REFERENCES audio_files(id) ON DELETE CASCADE,
    library_id INTEGER NOT NULL REFERENCES external_libraries(id),
    relative_path TEXT NOT NULL,
    seen_in_scan INTEGER NOT NULL,
    missing_since INTEGER,
    available INTEGER NOT NULL DEFAULT 1 CHECK (available IN (0,1)),
    audio_sha256 TEXT
) STRICT;
INSERT INTO external_audio_sources
SELECT e.file_id,l.id,e.relative_path,e.seen_in_scan,e.missing_since,
       e.available,e.audio_sha256
FROM saved_sources e JOIN external_libraries l ON l.root=e.root;
DROP TABLE saved_sources;
CREATE INDEX external_library_files ON external_audio_sources(library_id);
DELETE FROM external_copy_cache;
ALTER TABLE library_scans DROP COLUMN purged;
