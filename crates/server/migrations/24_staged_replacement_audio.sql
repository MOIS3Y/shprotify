-- An explicit audition must be able to stage the same source independently
-- of an existing draft. Publication still checks the exact content hash.
DROP INDEX download_jobs_active_source;
CREATE UNIQUE INDEX download_jobs_active_source ON download_jobs(video_id)
    WHERE operation='download'
      AND status IN ('queued','running','verifying','importing')
      AND json_extract(target,'$.pick_preview') IS NOT 1
      AND json_extract(target,'$.stage_audio') IS NOT 1;

-- Replacement gets a fresh media identity and takes the old playback slot.
ALTER TABLE audio_files ADD COLUMN playback_order INTEGER;

DROP VIEW client_recordings;
CREATE VIEW client_recordings AS
WITH data AS (
    SELECT r.id,r.title,
        (SELECT json_group_array(json_object('id',g.id,'name',g.name)
                ORDER BY g.name_key)
            FROM genres g WHERE g.id IN (
                SELECT rg.genre_id FROM recording_genres rg
                WHERE rg.recording_id=r.id AND r.genres_manual=1
                UNION ALL
                SELECT fg.genre_id FROM audio_files f
                JOIN audio_file_genres fg ON fg.file_id=f.id
                WHERE f.recording_id=r.id AND r.genres_manual=0
            )) genres,
        (SELECT json_group_array(artist_id) FROM (
            SELECT artist_id FROM recording_artists
            WHERE recording_id=r.id ORDER BY position
        )) artist_ids,
        (SELECT json_group_array(json_object('id',id,'name',name)) FROM (
            SELECT a.id,a.name FROM recording_artists ra
            JOIN artists a ON a.id=ra.artist_id
            WHERE ra.recording_id=r.id ORDER BY ra.position
        )) artists,
        (SELECT json_group_array(json_object(
            'id',f.id,'format',f.format,'size_bytes',f.size_bytes,
            'duration_ms',f.duration_ms,'sample_rate_hz',f.sample_rate_hz,
            'channels',f.channels,'bit_depth',f.bit_depth,
            'bitrate_bps',f.bitrate_bps,
            'stream_url','/api/v1/recordings/'||r.id||'/files/'
                ||f.id||'/stream'
        )) FROM (
            SELECT f.* FROM audio_files f WHERE f.recording_id=r.id
                AND NOT EXISTS(SELECT 1 FROM file_removals d
                    WHERE d.file_id=f.id AND d.status='pending')
            ORDER BY COALESCE(f.playback_order,f.id),f.id
        ) f) files,
        (SELECT count(*) FROM audio_files f WHERE f.recording_id=r.id
            AND NOT EXISTS(SELECT 1 FROM file_removals d
                WHERE d.file_id=f.id AND d.status='pending')) audio_file_count,
        (SELECT f.duration_ms FROM audio_files f WHERE f.recording_id=r.id
            AND f.duration_ms IS NOT NULL
            AND NOT EXISTS(SELECT 1 FROM file_removals d
                WHERE d.file_id=f.id AND d.status='pending')
            ORDER BY COALESCE(f.playback_order,f.id),f.id LIMIT 1) duration_ms,
        COALESCE(
            (SELECT '/api/v1/artwork/recording/'||r.id
                FROM catalog_artwork a
                WHERE a.entity_type='recording' AND a.entity_id=r.id),
            (SELECT '/api/v1/artwork/release/'||t.release_id
                FROM release_tracks t JOIN catalog_artwork a
                ON a.entity_type='release' AND a.entity_id=t.release_id
                WHERE t.recording_id=r.id ORDER BY t.release_id LIMIT 1)
        ) artwork_url
    FROM recordings r
)
SELECT *,audio_file_count>0 has_audio FROM data;
