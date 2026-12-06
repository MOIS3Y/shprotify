CREATE INDEX recording_genres_by_genre
    ON recording_genres(genre_id, recording_id);
CREATE INDEX audio_file_genres_by_genre
    ON audio_file_genres(genre_id, file_id);

-- Match the effective genre rules of client_recordings without constructing
-- recording cards. Manual links replace the union of a recording's file tags.
CREATE VIEW playable_recording_genres AS
SELECT rg.genre_id, rg.recording_id
FROM recording_genres rg JOIN recordings r ON r.id=rg.recording_id
WHERE r.genres_manual=1 AND EXISTS (
    SELECT 1 FROM audio_files f WHERE f.recording_id=r.id AND NOT EXISTS (
        SELECT 1 FROM file_removals d WHERE d.file_id=f.id AND d.status='pending'
    )
)
UNION ALL
SELECT DISTINCT fg.genre_id, f.recording_id
FROM audio_file_genres fg JOIN audio_files f ON f.id=fg.file_id
JOIN recordings r ON r.id=f.recording_id
WHERE r.genres_manual=0 AND (
    NOT EXISTS (SELECT 1 FROM file_removals d
                WHERE d.file_id=f.id AND d.status='pending')
    OR EXISTS (
        SELECT 1 FROM audio_files source
        WHERE source.recording_id=r.id AND NOT EXISTS (
            SELECT 1 FROM file_removals d
            WHERE d.file_id=source.id AND d.status='pending'
        )
    )
);
