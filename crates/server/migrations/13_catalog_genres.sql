-- Catalog genres have independent stable identities.
CREATE TABLE genres (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 255),
    name_key TEXT NOT NULL UNIQUE CHECK (name_key <> '')
) STRICT;

CREATE TABLE recording_genres (
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    genre_id INTEGER NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    PRIMARY KEY (recording_id, genre_id)
) STRICT;

CREATE TABLE release_genres (
    release_id INTEGER NOT NULL REFERENCES releases(id) ON DELETE CASCADE,
    genre_id INTEGER NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    PRIMARY KEY (release_id, genre_id)
) STRICT;

CREATE TABLE artist_genres (
    artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    genre_id INTEGER NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    PRIMARY KEY (artist_id, genre_id)
) STRICT;

CREATE TABLE audio_file_genres (
    file_id INTEGER NOT NULL REFERENCES audio_files(id) ON DELETE CASCADE,
    genre_id INTEGER NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    PRIMARY KEY (file_id, genre_id)
) STRICT;

ALTER TABLE recordings DROP COLUMN genres;
ALTER TABLE recordings ADD COLUMN genres_manual INTEGER NOT NULL DEFAULT 0
    CHECK (genres_manual IN (0, 1));
-- Stored file observations can be indexed by Rust without rereading audio.
ALTER TABLE audio_file_tags ADD COLUMN genres_indexed INTEGER NOT NULL
    DEFAULT 0 CHECK (genres_indexed IN (0, 1));
CREATE INDEX audio_file_tags_pending_genres ON audio_file_tags(file_id)
    WHERE genres_indexed=0;

DROP VIEW client_releases;
DROP VIEW client_recordings;
DROP VIEW client_artists;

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
            ORDER BY f.id
        ) f) files,
        (SELECT count(*) FROM audio_files f WHERE f.recording_id=r.id
            AND NOT EXISTS(SELECT 1 FROM file_removals d
                WHERE d.file_id=f.id AND d.status='pending')) audio_file_count,
        (SELECT f.duration_ms FROM audio_files f WHERE f.recording_id=r.id
            AND f.duration_ms IS NOT NULL
            AND NOT EXISTS(SELECT 1 FROM file_removals d
                WHERE d.file_id=f.id AND d.status='pending')
            ORDER BY f.id LIMIT 1) duration_ms,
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

CREATE VIEW client_releases AS
WITH data AS (
    SELECT r.id,r.title,r.kind,
        (SELECT json_group_array(json_object('id',g.id,'name',g.name)
                ORDER BY g.name_key)
            FROM release_genres rg JOIN genres g ON g.id=rg.genre_id
            WHERE rg.release_id=r.id) genres,
        (SELECT json_group_array(artist_id) FROM (
            SELECT artist_id FROM release_artists
            WHERE release_id=r.id ORDER BY position
        )) artist_ids,
        (SELECT json_group_array(json_object('id',id,'name',name)) FROM (
            SELECT a.id,a.name FROM release_artists ra
            JOIN artists a ON a.id=ra.artist_id
            WHERE ra.release_id=r.id ORDER BY ra.position
        )) artists,
        (SELECT count(*) FROM release_tracks t WHERE t.release_id=r.id)
            track_count,
        (SELECT count(*) FROM release_tracks t
            JOIN client_recordings c ON c.id=t.recording_id
            WHERE t.release_id=r.id AND c.has_audio) available_track_count,
        (SELECT CASE WHEN count(*)>0 AND count(c.duration_ms)=count(*)
            THEN sum(c.duration_ms) ELSE NULL END
            FROM release_tracks t
            JOIN client_recordings c ON c.id=t.recording_id
            WHERE t.release_id=r.id) duration_ms,
        (SELECT '/api/v1/artwork/release/'||r.id FROM catalog_artwork a
            WHERE a.entity_type='release' AND a.entity_id=r.id) artwork_url
    FROM releases r
)
SELECT *,available_track_count>0 has_audio,
    track_count>0 AND available_track_count=track_count is_complete FROM data;

CREATE VIEW client_artists AS
SELECT a.id,a.name,
    (SELECT json_group_array(json_object('id',g.id,'name',g.name)
            ORDER BY g.name_key)
        FROM artist_genres ag JOIN genres g ON g.id=ag.genre_id
        WHERE ag.artist_id=a.id) genres,
    (SELECT count(*) FROM recording_artists r WHERE r.artist_id=a.id)
        recording_count,
    (SELECT count(*) FROM release_artists r WHERE r.artist_id=a.id)
        release_count,
    (SELECT '/api/v1/artwork/artist/'||a.id FROM catalog_artwork c
        WHERE c.entity_type='artist' AND c.entity_id=a.id) artwork_url
FROM artists a;

