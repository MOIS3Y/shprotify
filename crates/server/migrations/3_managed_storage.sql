-- Storage outages affect all managed objects without rewriting every file.
CREATE TABLE managed_storage (
    id INTEGER PRIMARY KEY CHECK(id=1),
    uuid TEXT,
    online INTEGER NOT NULL CHECK(online IN (0,1))
) STRICT;
INSERT INTO managed_storage VALUES(1,NULL,1);

CREATE TABLE missing_objects (
    file_id INTEGER PRIMARY KEY REFERENCES audio_files(id) ON DELETE CASCADE,
    since INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;

CREATE TABLE storage_checks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    status TEXT NOT NULL CHECK(status IN ('running','completed','failed','interrupted')),
    started_at INTEGER NOT NULL DEFAULT (unixepoch()),
    finished_at INTEGER,
    checked INTEGER NOT NULL DEFAULT 0,
    missing INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE UNIQUE INDEX one_storage_check ON storage_checks(status)
    WHERE status='running';

DROP VIEW playable_audio_files;
CREATE VIEW playable_audio_files AS
SELECT f.* FROM audio_files f
WHERE NOT EXISTS (SELECT 1 FROM external_audio_sources e
    WHERE e.file_id=f.id AND e.available=0)
  AND NOT EXISTS (SELECT 1 FROM file_removals d
    WHERE d.file_id=f.id AND d.status='pending')
  AND (substr(f.path,1,8) <> 'objects/' OR (
    (SELECT online FROM managed_storage WHERE id=1)=1
    AND NOT EXISTS (SELECT 1 FROM missing_objects WHERE file_id=f.id)
  ));
