ALTER TABLE download_jobs ADD COLUMN format TEXT NOT NULL DEFAULT 'original'
    CHECK (format IN ('original', 'mp3', 'flac'));

-- Keep existing links as Original. One video can have multiple encodings.
ALTER TABLE downloaded_sources RENAME TO downloaded_sources_original;
CREATE TABLE downloaded_sources (
    video_id TEXT NOT NULL,
    format TEXT NOT NULL CHECK (format IN ('original', 'mp3', 'flac')),
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    file_id INTEGER NOT NULL REFERENCES audio_files(id) ON DELETE CASCADE,
    PRIMARY KEY (video_id, format)
) STRICT;

INSERT INTO downloaded_sources (video_id, format, recording_id, file_id)
SELECT video_id, 'original', recording_id, file_id
FROM downloaded_sources_original;
DROP TABLE downloaded_sources_original;
