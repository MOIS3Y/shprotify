-- Shprotify initial schema. SQLx applies this migration atomically.
-- All timestamps are UTC Unix seconds unless suffixed with _ms.
-- AUTOINCREMENT prevents the reuse of IDs retained by clients, historical
-- records and snapshots after deletion.

-- Accounts and authentication ------------------------------------------------

CREATE TABLE users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 64),
    role TEXT NOT NULL DEFAULT 'member' CHECK (role IN ('member', 'admin')),
    first_name TEXT CHECK (length(first_name) BETWEEN 1 AND 100),
    last_name TEXT CHECK (length(last_name) BETWEEN 1 AND 100),
    email TEXT CHECK (length(email) BETWEEN 1 AND 254),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    last_login_at INTEGER,
    gravatar_enabled INTEGER NOT NULL DEFAULT 0
        CHECK (gravatar_enabled IN (0, 1))
) STRICT;

CREATE TABLE user_passwords (
    user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    hash TEXT NOT NULL
) STRICT;

-- Upstream credentials must be readable for outbound requests. Protect
-- the database and backups. Never include these values in account views.
CREATE TABLE user_integrations (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    provider TEXT NOT NULL CHECK (provider IN ('listenbrainz')),
    token TEXT NOT NULL CHECK (length(token) BETWEEN 1 AND 256),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (user_id, provider)
) STRICT;

CREATE TABLE user_keys (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    digest TEXT NOT NULL UNIQUE CHECK (length(digest) = 64),
    name TEXT NOT NULL DEFAULT 'CLI key' CHECK (length(name) BETWEEN 1 AND 64),
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;

CREATE INDEX user_keys_user_id ON user_keys(user_id);

CREATE TABLE user_sessions (
    digest TEXT PRIMARY KEY CHECK (length(digest) = 64),
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at INTEGER NOT NULL
) STRICT;

CREATE INDEX user_sessions_user_id ON user_sessions(user_id);

CREATE INDEX user_sessions_expiry ON user_sessions(expires_at);

CREATE TRIGGER users_reset_gravatar_on_email_change
AFTER UPDATE OF email ON users
WHEN OLD.email IS NOT NEW.email AND NEW.gravatar_enabled = 1
BEGIN
    UPDATE users SET gravatar_enabled = 0 WHERE id = NEW.id;
END;

-- Catalog and credits --------------------------------------------------------

CREATE TABLE artists (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 255),
    description TEXT
) STRICT;

CREATE TABLE releases (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 255),
    kind TEXT NOT NULL CHECK (
        kind IN ('album', 'single', 'ep', 'compilation', 'other')
    ),
    release_year INTEGER
        CHECK (release_year BETWEEN 1 AND 9999),
    release_year_edited INTEGER NOT NULL DEFAULT 0
        CHECK (release_year_edited IN (0, 1)),
    description TEXT
) STRICT;

CREATE TABLE recordings (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 255),
    first_release_year INTEGER
        CHECK (first_release_year BETWEEN 1 AND 9999),
    confirmed INTEGER NOT NULL DEFAULT 0
        CHECK (confirmed IN (0, 1)),
    genres_manual INTEGER NOT NULL DEFAULT 0
        CHECK (genres_manual IN (0, 1))
) STRICT;

CREATE TABLE release_artists (
    release_id INTEGER NOT NULL REFERENCES releases(id) ON DELETE CASCADE,
    artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE RESTRICT,
    position INTEGER NOT NULL CHECK (position >= 0),
    PRIMARY KEY (release_id, artist_id),
    UNIQUE (release_id, position)
) STRICT;

CREATE INDEX release_artists_artist_id ON release_artists(artist_id);

CREATE TABLE recording_artists (
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE RESTRICT,
    position INTEGER NOT NULL CHECK (position >= 0),
    PRIMARY KEY (recording_id, artist_id),
    UNIQUE (recording_id, position)
) STRICT;

CREATE INDEX recording_artists_artist_id ON recording_artists(artist_id);

CREATE TABLE release_tracks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    release_id INTEGER NOT NULL REFERENCES releases(id) ON DELETE CASCADE,
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE RESTRICT,
    disc_number INTEGER NOT NULL CHECK (disc_number > 0),
    position INTEGER NOT NULL CHECK (position > 0),
    UNIQUE (release_id, disc_number, position)
) STRICT;

CREATE INDEX release_tracks_recording_id ON release_tracks(recording_id);

-- Audio files and managed storage --------------------------------------------

-- One file per recording. A displaced external file keeps its ID with a
-- NULL path until a scan verifies its location again.
CREATE TABLE audio_files (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE RESTRICT,
    path TEXT UNIQUE CHECK (
        (substr(path, 1, 1) = '/' OR (
            substr(path, 1, 8) = 'objects/' AND
            instr(substr(path, 9), '/') = 0 AND
            length(substr(path, 9)) > 65
        )) AND
        length(CAST(path AS BLOB)) BETWEEN 1 AND 4096 AND
        instr(path, char(0)) = 0
    ),
    format TEXT NOT NULL CHECK (length(format) BETWEEN 1 AND 32),
    size_bytes INTEGER CHECK (size_bytes > 0),
    duration_ms INTEGER CHECK (duration_ms > 0),
    sample_rate_hz INTEGER CHECK (sample_rate_hz > 0),
    channels INTEGER CHECK (channels > 0),
    bit_depth INTEGER CHECK (bit_depth > 0),
    bitrate_bps INTEGER CHECK (bitrate_bps > 0)
) STRICT;

CREATE UNIQUE INDEX audio_files_recording_id ON audio_files(recording_id);

CREATE TABLE audio_file_states (
    file_id INTEGER PRIMARY KEY REFERENCES audio_files(id) ON DELETE CASCADE,
    state TEXT NOT NULL CHECK (json_valid(state))
) STRICT;

CREATE TABLE audio_file_hashes (
    file_id INTEGER PRIMARY KEY REFERENCES audio_files(id) ON DELETE CASCADE,
    sha256 TEXT NOT NULL CHECK (
        length(sha256) = 64 AND sha256 NOT GLOB '*[^0-9a-f]*'
    )
) STRICT;

CREATE INDEX audio_file_hashes_sha256 ON audio_file_hashes(sha256);

CREATE TABLE audio_file_tags (
    file_id INTEGER PRIMARY KEY REFERENCES audio_files(id) ON DELETE CASCADE,
    tags TEXT NOT NULL CHECK (json_valid(tags)),
    genres_indexed INTEGER NOT NULL
    DEFAULT 0 CHECK (genres_indexed IN (0, 1))
) STRICT;

CREATE INDEX audio_file_tags_pending_genres ON audio_file_tags(file_id)
    WHERE genres_indexed=0;

-- One row represents the whole store. A disconnected mount must not
-- mark every individual object as missing.
CREATE TABLE managed_storage (
    id INTEGER PRIMARY KEY CHECK (id=1),
    uuid TEXT,
    online INTEGER NOT NULL CHECK (online IN (0,1))
) STRICT;

INSERT INTO managed_storage (id, uuid, online) VALUES (1, NULL, 1);

CREATE TABLE missing_objects (
    file_id INTEGER PRIMARY KEY REFERENCES audio_files(id) ON DELETE CASCADE,
    since INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;

CREATE TABLE storage_checks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    status TEXT NOT NULL
        CHECK (status IN ('running','completed','failed','interrupted')),
    started_at INTEGER NOT NULL DEFAULT (unixepoch()),
    finished_at INTEGER,
    checked INTEGER NOT NULL DEFAULT 0,
    missing INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE UNIQUE INDEX one_storage_check ON storage_checks(status)
    WHERE status='running';

-- Keep the original identifiers for recovery after deleting catalog rows.
CREATE TABLE file_removals (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    recording_id INTEGER NOT NULL,
    file_id INTEGER NOT NULL,
    path TEXT NOT NULL,
    sha256 TEXT,
    remove_file INTEGER NOT NULL CHECK (remove_file IN (0,1)),
    requested_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
    status TEXT NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending','completed','failed')),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    finished_at INTEGER,
    message TEXT
) STRICT;

CREATE UNIQUE INDEX file_removal_one_pending ON file_removals(status)
    WHERE status='pending';

CREATE INDEX file_removals_file ON file_removals(file_id,status);

-- External libraries and scanning --------------------------------------------

-- Source IDs survive mount point changes. Only active roots are unique.
CREATE TABLE external_libraries (
    id INTEGER PRIMARY KEY,
    source_id TEXT NOT NULL UNIQUE CHECK (length(source_id) > 0),
    root TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 0 CHECK (active IN (0,1))
) STRICT;

CREATE UNIQUE INDEX one_active_library_per_root
    ON external_libraries(root) WHERE active=1;

-- Keep the last location and audio digest across disconnects and moves.
-- The scan number is a watermark that survives scan history cleanup.
CREATE TABLE external_audio_sources (
    file_id INTEGER PRIMARY KEY REFERENCES audio_files(id) ON DELETE CASCADE,
    library_id INTEGER NOT NULL REFERENCES external_libraries(id),
    relative_path TEXT NOT NULL CHECK (length(relative_path) > 0),
    seen_in_scan INTEGER NOT NULL,
    missing_since INTEGER,
    available INTEGER NOT NULL DEFAULT 1 CHECK (available IN (0,1)),
    audio_sha256 TEXT CHECK (
        length(audio_sha256) = 64 AND audio_sha256 NOT GLOB '*[^0-9a-f]*'
    )
) STRICT;

CREATE INDEX external_library_files ON external_audio_sources(library_id);

-- Copies cache a stat snapshot without creating another catalog entry.
CREATE TABLE external_copy_cache (
    path TEXT PRIMARY KEY,
    state TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    seen_in_scan INTEGER NOT NULL
) STRICT;

CREATE TABLE library_scans (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    status TEXT NOT NULL CHECK (
        status IN ('running', 'completed', 'failed', 'interrupted')
    ),
    roots TEXT NOT NULL CHECK (json_valid(roots)),
    moved INTEGER NOT NULL DEFAULT 0 CHECK (moved >= 0),
    duplicates INTEGER NOT NULL DEFAULT 0 CHECK (duplicates >= 0),
    missing INTEGER NOT NULL DEFAULT 0 CHECK (missing >= 0),
    imported INTEGER NOT NULL DEFAULT 0 CHECK (imported >= 0),
    refreshed INTEGER NOT NULL DEFAULT 0 CHECK (refreshed >= 0),
    skipped INTEGER NOT NULL DEFAULT 0 CHECK (skipped >= 0),
    errors INTEGER NOT NULL DEFAULT 0 CHECK (errors >= 0),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    finished_at INTEGER,
    message TEXT,
    unchanged INTEGER NOT NULL DEFAULT 0 CHECK (unchanged >= 0),
    force INTEGER NOT NULL DEFAULT 0 CHECK (force IN (0, 1))
) STRICT;

CREATE UNIQUE INDEX library_scans_active ON library_scans((1))
    WHERE status = 'running';

CREATE TABLE library_scan_errors (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    scan_id INTEGER NOT NULL REFERENCES library_scans(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    message TEXT NOT NULL
) STRICT;

CREATE INDEX library_scan_errors_scan_id
    ON library_scan_errors(scan_id, id);

CREATE TABLE scan_artist_matches (
    directory TEXT NOT NULL,
    source_name TEXT NOT NULL,
    artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    PRIMARY KEY (directory, source_name)
) STRICT;

CREATE INDEX scan_artist_matches_artist_id
    ON scan_artist_matches(artist_id);

CREATE TABLE scan_release_matches (
    directory TEXT NOT NULL,
    source_title TEXT NOT NULL,
    album_credit TEXT NOT NULL,
    release_id INTEGER NOT NULL REFERENCES releases(id) ON DELETE CASCADE,
    PRIMARY KEY (directory, source_title, album_credit)
) STRICT;

CREATE INDEX scan_release_matches_release_id
    ON scan_release_matches(release_id);

-- Genres ---------------------------------------------------------------------

CREATE TABLE genres (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 255),
    name_key TEXT NOT NULL UNIQUE CHECK (name_key <> '')
) STRICT;

CREATE TABLE artist_genres (
    artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    genre_id INTEGER NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    PRIMARY KEY (artist_id, genre_id)
) STRICT;

CREATE TABLE release_genres (
    release_id INTEGER NOT NULL REFERENCES releases(id) ON DELETE CASCADE,
    genre_id INTEGER NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    PRIMARY KEY (release_id, genre_id)
) STRICT;

CREATE TABLE recording_genres (
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    genre_id INTEGER NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    PRIMARY KEY (recording_id, genre_id)
) STRICT;

CREATE INDEX recording_genres_by_genre
    ON recording_genres(genre_id, recording_id);

CREATE TABLE audio_file_genres (
    file_id INTEGER NOT NULL REFERENCES audio_files(id) ON DELETE CASCADE,
    genre_id INTEGER NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    PRIMARY KEY (file_id, genre_id)
) STRICT;

CREATE INDEX audio_file_genres_by_genre
    ON audio_file_genres(genre_id, file_id);

-- Metadata and artwork -------------------------------------------------------

-- Triggers below maintain one metadata row per artist, release or recording.
-- The entity type scopes both the local ID and the MusicBrainz ID.
CREATE TABLE catalog_metadata (
    entity_type TEXT NOT NULL CHECK (
        entity_type IN ('artist', 'release', 'recording')
    ),
    entity_id INTEGER NOT NULL,
    version INTEGER NOT NULL DEFAULT 1 CHECK (version > 0),
    mbid TEXT CHECK (length(mbid) = 36),
    source TEXT NOT NULL DEFAULT 'existing',
    PRIMARY KEY (entity_type, entity_id),
    UNIQUE (entity_type, mbid)
) STRICT;

CREATE TABLE catalog_artwork (
    entity_type TEXT NOT NULL,
    entity_id INTEGER NOT NULL,
    mime TEXT NOT NULL CHECK (mime IN ('image/png','image/jpeg')),
    digest TEXT NOT NULL CHECK (length(digest) = 64),
    data BLOB NOT NULL CHECK (length(data) BETWEEN 1 AND 5242880),
    source TEXT NOT NULL,
    PRIMARY KEY (entity_type,entity_id),
    FOREIGN KEY (entity_type, entity_id)
        REFERENCES catalog_metadata(entity_type,entity_id) ON DELETE CASCADE
) STRICT;

CREATE TABLE metadata_jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    entity_type TEXT NOT NULL,
    entity_id INTEGER NOT NULL,
    action TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'running'
        CHECK (status IN ('running','completed','failed','interrupted')),
    message TEXT,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    finished_at INTEGER,
    FOREIGN KEY (entity_type, entity_id)
        REFERENCES catalog_metadata(entity_type,entity_id) ON DELETE CASCADE
) STRICT;

CREATE UNIQUE INDEX metadata_one_running ON metadata_jobs(status)
    WHERE status = 'running';

CREATE INDEX metadata_jobs_entity
    ON metadata_jobs(entity_type, entity_id);

-- Only pending proposals need preview bytes. The JSON retains provenance.
CREATE TABLE metadata_candidates (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id INTEGER NOT NULL REFERENCES metadata_jobs(id) ON DELETE CASCADE,
    state TEXT NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending','applied','rejected')),
    proposal TEXT NOT NULL CHECK (json_valid(proposal)),
    artwork BLOB CHECK (
        artwork IS NULL OR
        (state = 'pending' AND length(artwork) BETWEEN 1 AND 5242880)
    )
) STRICT;

CREATE INDEX metadata_candidates_job ON metadata_candidates(job_id,id);

CREATE TABLE metadata_revisions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    entity_type TEXT NOT NULL,
    entity_id INTEGER NOT NULL,
    version INTEGER NOT NULL,
    user_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
    source TEXT NOT NULL,
    snapshot TEXT NOT NULL CHECK (json_valid(snapshot)),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    FOREIGN KEY (entity_type, entity_id)
        REFERENCES catalog_metadata(entity_type,entity_id) ON DELETE CASCADE
) STRICT;

CREATE INDEX metadata_revisions_entity
    ON metadata_revisions(entity_type,entity_id,id);

-- The audit log retains both endpoints even after a recording is removed.
CREATE TABLE metadata_link_revisions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    link_type TEXT NOT NULL CHECK (link_type IN ('file','release_track')),
    link_id INTEGER NOT NULL,
    old_recording_id INTEGER NOT NULL,
    new_recording_id INTEGER NOT NULL,
    user_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;

CREATE TRIGGER metadata_artist_insert AFTER INSERT ON artists BEGIN
    INSERT INTO catalog_metadata (entity_type,entity_id)
        VALUES ('artist',new.id);
END;

CREATE TRIGGER metadata_release_insert AFTER INSERT ON releases BEGIN
    INSERT INTO catalog_metadata (entity_type,entity_id)
        VALUES ('release',new.id);
END;

CREATE TRIGGER metadata_recording_insert AFTER INSERT ON recordings BEGIN
    INSERT INTO catalog_metadata (entity_type,entity_id)
        VALUES ('recording',new.id);
END;

CREATE TRIGGER metadata_artist_delete AFTER DELETE ON artists BEGIN
    DELETE FROM catalog_metadata
        WHERE entity_type = 'artist' AND entity_id = old.id;
END;

CREATE TRIGGER metadata_release_delete AFTER DELETE ON releases BEGIN
    DELETE FROM catalog_metadata
        WHERE entity_type = 'release' AND entity_id = old.id;
END;

CREATE TRIGGER metadata_recording_delete AFTER DELETE ON recordings BEGIN
    DELETE FROM catalog_metadata
        WHERE entity_type = 'recording' AND entity_id = old.id;
END;

-- Audio analysis -------------------------------------------------------------

-- Content digests allow reuse across locations and library rescans.
CREATE TABLE audio_analysis_results (
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    version TEXT NOT NULL,
    max_audio_seconds INTEGER NOT NULL CHECK (max_audio_seconds >= 0),
    features BLOB NOT NULL CHECK (
        length(features) BETWEEN 4 AND 4096 AND length(features) % 4 = 0
    ),
    PRIMARY KEY (sha256, version, max_audio_seconds)
) STRICT;

CREATE TABLE neural_audio_results (
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    embedding_key TEXT NOT NULL,
    embedding BLOB NOT NULL CHECK (length(embedding) = 5120),
    mood_key TEXT,
    mood_scores TEXT,
    CHECK (
        (mood_key IS NULL AND mood_scores IS NULL)
        OR
        (mood_key IS NOT NULL AND mood_scores IS NOT NULL
            AND json_valid(mood_scores) AND json_type(mood_scores) = 'object')
    ),
    PRIMARY KEY (sha256, embedding_key)
) STRICT;

CREATE INDEX neural_audio_models
    ON neural_audio_results(embedding_key, mood_key);

CREATE TABLE audio_analysis_jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    status TEXT NOT NULL CHECK (
        status IN ('running', 'completed', 'failed', 'interrupted')
    ),
    max_audio_seconds INTEGER NOT NULL CHECK (max_audio_seconds >= 0),
    total INTEGER NOT NULL CHECK (total >= 0),
    analyzed INTEGER NOT NULL DEFAULT 0 CHECK (analyzed >= 0),
    failed INTEGER NOT NULL DEFAULT 0 CHECK (failed >= 0),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    finished_at INTEGER,
    CHECK (analyzed + failed <= total)
) STRICT;

CREATE UNIQUE INDEX one_active_audio_analysis ON audio_analysis_jobs(status)
    WHERE status = 'running';

CREATE TABLE audio_analysis_errors (
    id INTEGER PRIMARY KEY,
    job_id INTEGER NOT NULL REFERENCES audio_analysis_jobs(id)
        ON DELETE CASCADE,
    path TEXT NOT NULL,
    message TEXT NOT NULL
) STRICT;

CREATE INDEX audio_analysis_errors_job_id
    ON audio_analysis_errors(job_id, id);

-- Reactions ------------------------------------------------------------------

CREATE TABLE recording_reactions (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    reaction TEXT NOT NULL CHECK (reaction IN ('like', 'dislike')),
    changed_at_ms INTEGER NOT NULL
        DEFAULT (CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),
    PRIMARY KEY (user_id, recording_id)
) STRICT;

CREATE INDEX recording_reactions_favorites
    ON recording_reactions(
        user_id, reaction, changed_at_ms DESC, recording_id DESC
    );

CREATE INDEX recording_reactions_recording
    ON recording_reactions(recording_id);

-- Retain the time of a cleared reaction so older feedback cannot restore it.
CREATE TABLE recording_reaction_decisions (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    changed_at_ms INTEGER NOT NULL
        DEFAULT (CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),
    PRIMARY KEY (user_id, recording_id)
) STRICT;

CREATE INDEX recording_reaction_decisions_recording_id
    ON recording_reaction_decisions(recording_id);

CREATE TABLE artist_reactions (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    reaction TEXT NOT NULL CHECK (reaction IN ('like', 'dislike')),
    changed_at_ms INTEGER NOT NULL
        DEFAULT (CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),
    PRIMARY KEY (user_id, artist_id)
) STRICT;

CREATE INDEX artist_reactions_artist ON artist_reactions(artist_id);

CREATE INDEX artist_favorites ON artist_reactions(
    user_id, changed_at_ms DESC, artist_id DESC
) WHERE reaction='like';

CREATE TABLE release_reactions (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    release_id INTEGER NOT NULL REFERENCES releases(id) ON DELETE CASCADE,
    reaction TEXT NOT NULL CHECK (reaction IN ('like', 'dislike')),
    changed_at_ms INTEGER NOT NULL
        DEFAULT (CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),
    PRIMARY KEY (user_id, release_id)
) STRICT;

CREATE INDEX release_reactions_release ON release_reactions(release_id);

CREATE INDEX release_favorites ON release_reactions(
    user_id, changed_at_ms DESC, release_id DESC
) WHERE reaction='like';

CREATE TRIGGER reaction_decision_insert AFTER INSERT ON recording_reactions
BEGIN
    INSERT INTO recording_reaction_decisions VALUES (
        NEW.user_id, NEW.recording_id, NEW.changed_at_ms
    ) ON CONFLICT(user_id, recording_id) DO UPDATE
        SET changed_at_ms = excluded.changed_at_ms;
END;

CREATE TRIGGER reaction_decision_update AFTER UPDATE ON recording_reactions
BEGIN
    INSERT INTO recording_reaction_decisions VALUES (
        NEW.user_id, NEW.recording_id, NEW.changed_at_ms
    ) ON CONFLICT(user_id, recording_id) DO UPDATE
        SET changed_at_ms = excluded.changed_at_ms;
END;

CREATE TRIGGER reaction_decision_delete AFTER DELETE ON recording_reactions
WHEN EXISTS(SELECT 1 FROM users WHERE id = OLD.user_id)
    AND EXISTS(SELECT 1 FROM recordings WHERE id = OLD.recording_id)
BEGIN
    INSERT INTO recording_reaction_decisions VALUES (
        OLD.user_id, OLD.recording_id,
        CAST(round(unixepoch('subsec') * 1000) AS INTEGER)
    ) ON CONFLICT(user_id, recording_id) DO UPDATE
        SET changed_at_ms = excluded.changed_at_ms;
END;

CREATE TRIGGER file_removal_preserve_identity
    BEFORE UPDATE OF path,recording_id ON audio_files
    WHEN EXISTS(SELECT 1 FROM file_removals d
        WHERE d.file_id=OLD.id AND d.status='pending')
BEGIN
    SELECT RAISE(ABORT,'audio_file_removal_pending');
END;

-- Playlists and playback queues ----------------------------------------------

CREATE TABLE playlists (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 255),
    description TEXT NOT NULL DEFAULT '' CHECK (length(description) <= 2000),
    version INTEGER NOT NULL DEFAULT 1 CHECK (version > 0),
    created_at_ms INTEGER NOT NULL
        DEFAULT (CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),
    updated_at_ms INTEGER NOT NULL
        DEFAULT (CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),
    is_public INTEGER NOT NULL DEFAULT 0 CHECK (is_public IN (0, 1))
) STRICT;

CREATE INDEX playlists_user_id ON playlists(user_id, id);

CREATE INDEX playlists_published ON playlists(id) WHERE is_public = 1;

CREATE TABLE playlist_tracks (
    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position > 0),
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE RESTRICT,
    PRIMARY KEY (playlist_id, position)
) STRICT;

CREATE INDEX playlist_tracks_recording_id ON playlist_tracks(recording_id);

CREATE TABLE playback_queues (
    user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    version INTEGER NOT NULL CHECK (version > 0),
    current_position INTEGER CHECK (current_position > 0),
    position_ms INTEGER NOT NULL CHECK (position_ms >= 0),
    CHECK (current_position IS NOT NULL OR position_ms = 0)
) STRICT;

-- The same track may occur in multiple editions or repeat in the queue.
CREATE TABLE playback_queue_tracks (
    user_id INTEGER NOT NULL REFERENCES playback_queues(user_id)
        ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position > 0),
    recording_id INTEGER NOT NULL REFERENCES recordings(id)
        ON DELETE RESTRICT,
    release_id INTEGER
        REFERENCES releases(id) ON DELETE SET NULL,
    PRIMARY KEY (user_id, position)
) STRICT;

CREATE INDEX playback_queue_recording
    ON playback_queue_tracks(recording_id);

CREATE INDEX playback_queue_tracks_release_id
    ON playback_queue_tracks(release_id) WHERE release_id IS NOT NULL;

-- Listening history and yearly recaps ----------------------------------------

-- Keep original IDs for retry matching and titles for deleted tracks.
-- Live references become NULL when their catalog entries disappear.
CREATE TABLE playback_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    event_id TEXT NOT NULL CHECK (length(event_id) BETWEEN 1 AND 128),
    recording_id INTEGER REFERENCES recordings(id) ON DELETE SET NULL,
    reported_recording_id INTEGER NOT NULL CHECK (reported_recording_id > 0),
    title TEXT NOT NULL,
    artist TEXT,
    started_at INTEGER NOT NULL CHECK (started_at >= 0),
    listened_ms INTEGER NOT NULL CHECK (listened_ms > 0),
    duration_ms INTEGER CHECK (duration_ms > 0),
    kind TEXT NOT NULL CHECK (kind IN ('full', 'short')),
    received_at_ms INTEGER NOT NULL
        DEFAULT (CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),
    release_id INTEGER REFERENCES releases(id) ON DELETE SET NULL,
    reported_release_id INTEGER CHECK (reported_release_id > 0),
    UNIQUE (user_id, event_id),
    CHECK (recording_id IS NULL OR recording_id = reported_recording_id),
    CHECK (duration_ms IS NULL OR listened_ms <= duration_ms)
) STRICT;

CREATE INDEX playback_events_history
    ON playback_events(user_id, started_at DESC, id DESC);

CREATE INDEX playback_events_recording_full
    ON playback_events(recording_id, user_id) WHERE kind='full';

CREATE INDEX playback_events_release_full
    ON playback_events(release_id, user_id) WHERE kind='full';

CREATE INDEX playback_events_achievement_track
    ON playback_events(user_id, recording_id, started_at) WHERE kind='full';

CREATE INDEX playback_events_recording
    ON playback_events(recording_id);

CREATE INDEX playback_events_release_id
    ON playback_events(release_id) WHERE release_id IS NOT NULL;

-- Keep full plays attributable to surviving artists after track deletion.
CREATE TABLE removed_track_plays (
    artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    event_id INTEGER NOT NULL REFERENCES playback_events(id) ON DELETE CASCADE,
    PRIMARY KEY (artist_id, event_id)
) STRICT;

CREATE INDEX removed_track_plays_event ON removed_track_plays(event_id);

-- A provider snapshot outlives its feed. Both history writers check event
-- IDs across both tables inside an immediate transaction.
CREATE TABLE discovery_playback_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    event_id TEXT NOT NULL CHECK (length(event_id) BETWEEN 1 AND 128),
    candidate_id INTEGER NOT NULL,
    collection_id TEXT NOT NULL,
    collection_title TEXT NOT NULL,
    document TEXT NOT NULL CHECK (json_valid(document)),
    started_at INTEGER NOT NULL CHECK (started_at >= 0),
    listened_ms INTEGER NOT NULL CHECK (listened_ms > 0),
    duration_ms INTEGER CHECK (duration_ms >= listened_ms),
    kind TEXT NOT NULL CHECK (kind IN ('full', 'short')),
    received_at_ms INTEGER NOT NULL
        DEFAULT (CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),
    UNIQUE (user_id, event_id)
) STRICT;

CREATE INDEX discovery_playback_history
    ON discovery_playback_events(user_id, started_at DESC, id DESC);

CREATE INDEX discovery_playback_candidate
    ON discovery_playback_events(user_id, candidate_id);

-- Freeze the first completed edition with its original calendar and labels.
CREATE TABLE yearly_recaps (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    year INTEGER NOT NULL,
    document TEXT NOT NULL CHECK (json_valid(document)),
    PRIMARY KEY (user_id, year)
) STRICT;

-- Achievements ---------------------------------------------------------------

CREATE TABLE achievement_progress (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    series_id TEXT NOT NULL,
    value INTEGER NOT NULL CHECK (value >= 0),
    PRIMARY KEY (user_id, series_id)
) STRICT;

CREATE TABLE achievement_unlocks (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    achievement_id TEXT NOT NULL,
    unlocked_at INTEGER NOT NULL DEFAULT (unixepoch()),
    notified_at INTEGER,
    -- Immutable track snapshot. Resolve its optional ID against the live catalog.
    context TEXT CHECK (context IS NULL OR json_valid(context)),
    PRIMARY KEY (user_id, achievement_id)
) STRICT;

-- Discovery and recommendations ----------------------------------------------

CREATE TABLE discovery_candidates (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    identity_key TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK (kind IN ('recording','release','playlist')),
    mbid TEXT,
    document TEXT NOT NULL CHECK (json_valid(document)),
    owner_id INTEGER
    REFERENCES users(id) ON DELETE CASCADE
) STRICT;

CREATE UNIQUE INDEX discovery_candidate_mbid
    ON discovery_candidates(kind,mbid) WHERE mbid IS NOT NULL;

CREATE INDEX discovery_candidates_owner ON discovery_candidates(owner_id);

CREATE TABLE discovery_origins (
    provider TEXT NOT NULL,
    external_id TEXT NOT NULL,
    candidate_id INTEGER NOT NULL REFERENCES discovery_candidates(id)
        ON DELETE CASCADE,
    PRIMARY KEY (provider,external_id)
) STRICT;

CREATE INDEX discovery_origins_candidate ON discovery_origins(candidate_id);

CREATE TABLE discovery_preferences (
    user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    version INTEGER NOT NULL CHECK (version > 0),
    tags TEXT NOT NULL CHECK (json_valid(tags) AND json_type(tags) = 'array')
) STRICT;

-- The ordered selection follows artist deletion. Version invalidation
-- runs before the foreign key removes the affected memberships.
CREATE TABLE discovery_preference_artists (
    user_id INTEGER NOT NULL
        REFERENCES discovery_preferences(user_id) ON DELETE CASCADE,
    artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position >= 0),
    PRIMARY KEY (user_id, artist_id),
    UNIQUE (user_id, position)
) STRICT;

CREATE INDEX discovery_preference_artists_artist_id
    ON discovery_preference_artists(artist_id);

CREATE TABLE discovery_feeds (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    request_key TEXT NOT NULL,
    request TEXT NOT NULL CHECK (json_valid(request)),
    version INTEGER NOT NULL DEFAULT 0,
    title TEXT NOT NULL,
    source_url TEXT,
    generated_at INTEGER,
    warnings TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(warnings)),
    UNIQUE (user_id, request_key),
    UNIQUE (user_id, id)
) STRICT;

CREATE TABLE discovery_feed_items (
    feed_id INTEGER NOT NULL REFERENCES discovery_feeds(id) ON DELETE CASCADE,
    candidate_id INTEGER NOT NULL REFERENCES discovery_candidates(id),
    position INTEGER NOT NULL,
    weight REAL NOT NULL,
    reasons TEXT NOT NULL CHECK (json_valid(reasons)),
    source_document TEXT
        CHECK (source_document IS NULL OR json_valid(source_document)),
    PRIMARY KEY (feed_id,candidate_id),
    UNIQUE (feed_id,position)
) STRICT;

CREATE TABLE discovery_feedback (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    candidate_id INTEGER NOT NULL REFERENCES discovery_candidates(id),
    version INTEGER NOT NULL CHECK (version > 0),
    reaction TEXT CHECK (reaction IN ('like','dislike')),
    hidden INTEGER NOT NULL CHECK (hidden IN (0,1)),
    wanted INTEGER NOT NULL CHECK (wanted IN (0,1)),
    changed_at_ms INTEGER NOT NULL
        DEFAULT (CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),
    PRIMARY KEY (user_id,candidate_id)
) STRICT;

CREATE INDEX discovery_wishlist ON discovery_feedback(user_id,wanted);

-- Keep the owner index for per-account history and cooldown checks.
-- The composite key prevents a job from pointing to another user's feed.
CREATE TABLE discovery_jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL,
    feed_id INTEGER NOT NULL,
    status TEXT NOT NULL DEFAULT 'running' CHECK (
        status IN ('running','completed','failed','interrupted')
    ),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    finished_at INTEGER,
    message TEXT,
    progress TEXT
        CHECK (progress IS NULL OR json_valid(progress)),
    FOREIGN KEY (user_id, feed_id)
        REFERENCES discovery_feeds(user_id, id) ON DELETE CASCADE
) STRICT;

CREATE INDEX discovery_job_owner ON discovery_jobs(user_id,id DESC);

CREATE UNIQUE INDEX discovery_one_running_per_feed ON discovery_jobs(feed_id)
    WHERE status='running';

CREATE INDEX discovery_jobs_feed_id
    ON discovery_jobs(feed_id);

CREATE TABLE discovery_provider_cache (
    provider TEXT NOT NULL,
    request_key TEXT NOT NULL,
    document TEXT NOT NULL CHECK (json_valid(document)),
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY (provider,request_key)
) STRICT;

CREATE TABLE discovery_radio_sessions (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    candidate_ids TEXT NOT NULL CHECK (json_valid(candidate_ids)),
    expires_at INTEGER NOT NULL
) STRICT;

CREATE INDEX discovery_radio_sessions_owner
    ON discovery_radio_sessions(user_id, expires_at);

CREATE TABLE discovery_collections (
    id TEXT PRIMARY KEY NOT NULL,
    source TEXT NOT NULL DEFAULT 'apple-music',
    version INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER,
    refresh_started_at INTEGER,
    retry_at INTEGER,
    error_code TEXT,
    error_message TEXT,
    playlist_cards TEXT
        CHECK (playlist_cards IS NULL OR json_valid(playlist_cards))
) STRICT;

CREATE TABLE discovery_collection_items (
    collection_id TEXT NOT NULL REFERENCES discovery_collections(id)
        ON DELETE CASCADE,
    candidate_id INTEGER NOT NULL REFERENCES discovery_candidates(id),
    position INTEGER NOT NULL,
    document TEXT NOT NULL CHECK (json_valid(document)),
    PRIMARY KEY (collection_id, position)
) STRICT;

CREATE INDEX discovery_collection_candidate
    ON discovery_collection_items(candidate_id);

CREATE TABLE discovery_download_links (
    candidate_id INTEGER PRIMARY KEY
        REFERENCES discovery_candidates(id) ON DELETE CASCADE,
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE CASCADE
) STRICT;

CREATE INDEX discovery_download_links_recording_id
    ON discovery_download_links(recording_id);

CREATE TRIGGER invalidate_artist_preferences BEFORE DELETE ON artists
BEGIN
    UPDATE discovery_preferences SET version = version + 1
    WHERE user_id IN (
        SELECT user_id FROM discovery_preference_artists
        WHERE artist_id = OLD.id
    );
END;

-- Mixes and rotation ---------------------------------------------------------

-- These bounded snapshots are rebuildable. Resolve IDs against the live
-- catalog before playback.
CREATE TABLE daily_mix (
    user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    day TEXT NOT NULL,
    recording_ids TEXT NOT NULL CHECK (json_valid(recording_ids))
) STRICT;

CREATE TABLE mood_mix_snapshots (
    mood TEXT PRIMARY KEY NOT NULL,
    window INTEGER NOT NULL,
    profile TEXT NOT NULL,
    newest_file_id INTEGER NOT NULL,
    recording_ids TEXT NOT NULL CHECK (json_valid(recording_ids))
) STRICT;

CREATE TABLE mood_mix_rotation (
    mood TEXT NOT NULL,
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    last_selected INTEGER NOT NULL,
    PRIMARY KEY (mood, recording_id)
) STRICT;

CREATE INDEX mood_mix_rotation_recording_id
    ON mood_mix_rotation(recording_id);

CREATE TABLE personal_picks_recent (
    feed_id INTEGER NOT NULL REFERENCES discovery_feeds(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    sources TEXT NOT NULL CHECK (json_valid(sources)),
    recordings TEXT NOT NULL CHECK (json_valid(recordings)),
    PRIMARY KEY (feed_id, version)
) STRICT;

-- Imports and source identity ------------------------------------------------

CREATE TABLE download_jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    operation TEXT NOT NULL CHECK (operation IN ('search', 'download')),
    status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN (
        'queued', 'running', 'verifying', 'importing', 'completed',
        'failed', 'cancelled', 'interrupted'
    )),
    target TEXT NOT NULL CHECK (json_valid(target)),
    target_key TEXT,
    video_id TEXT,
    retry_of INTEGER REFERENCES download_jobs(id) ON DELETE SET NULL,
    cancel_requested INTEGER NOT NULL DEFAULT 0
        CHECK (cancel_requested IN (0, 1)),
    downloaded_bytes INTEGER NOT NULL DEFAULT 0 CHECK (downloaded_bytes >= 0),
    total_bytes INTEGER CHECK (total_bytes > 0),
    recording_id INTEGER REFERENCES recordings(id) ON DELETE SET NULL,
    file_id INTEGER REFERENCES audio_files(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    finished_at INTEGER,
    message TEXT,
    format TEXT NOT NULL DEFAULT 'original'
        CHECK (format IN ('original', 'mp3', 'flac')),
    source TEXT NOT NULL DEFAULT 'youtube'
        CHECK (length(source) BETWEEN 1 AND 32),
    draft_expired INTEGER NOT NULL DEFAULT 0
        CHECK (draft_expired IN (0, 1)),
    phase TEXT
        CHECK (phase IN ('finding_source', 'downloading', 'converting')),
    prewarmed INTEGER NOT NULL DEFAULT 0
        CHECK (prewarmed IN (0, 1)),
    outcome TEXT
        CHECK (outcome IN ('created', 'reused', 'restored', 'replaced'))
) STRICT;

CREATE INDEX download_jobs_owner ON download_jobs(user_id, id DESC);

CREATE UNIQUE INDEX download_jobs_active_target ON download_jobs(target_key)
    WHERE operation = 'download'
    AND status IN ('queued', 'running', 'verifying', 'importing');

CREATE UNIQUE INDEX download_jobs_active_source ON download_jobs(video_id)
    WHERE operation='download'
      AND status IN ('queued','running','verifying','importing')
      AND json_extract(target,'$.pick_preview') IS NOT 1
      AND json_extract(target,'$.stage_audio') IS NOT 1;

CREATE INDEX download_jobs_recording_id
    ON download_jobs(recording_id) WHERE recording_id IS NOT NULL;

CREATE INDEX download_jobs_file_id
    ON download_jobs(file_id) WHERE file_id IS NOT NULL;

CREATE INDEX download_jobs_retry_of
    ON download_jobs(retry_of) WHERE retry_of IS NOT NULL;

CREATE TABLE download_sources (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id INTEGER NOT NULL REFERENCES download_jobs(id) ON DELETE CASCADE,
    video_id TEXT NOT NULL CHECK (length(video_id) = 11),
    title TEXT NOT NULL,
    channel TEXT,
    duration_seconds INTEGER,
    UNIQUE(job_id, video_id)
) STRICT;

-- The publication journal must survive until file registration completes.
CREATE TABLE download_imports (
    job_id INTEGER PRIMARY KEY REFERENCES download_jobs(id) ON DELETE RESTRICT,
    sha256 TEXT NOT NULL,
    path TEXT NOT NULL
) STRICT;

-- An encoding identifies a source variant. Resolve the current recording
-- through the file so administrative relinks preserve source identity.
CREATE TABLE downloaded_sources (
    video_id TEXT NOT NULL,
    format TEXT NOT NULL CHECK (format IN ('original', 'mp3', 'flac')),
    file_id INTEGER NOT NULL REFERENCES audio_files(id) ON DELETE CASCADE,
    PRIMARY KEY (video_id, format)
) STRICT;

CREATE INDEX downloaded_sources_file_id
    ON downloaded_sources(file_id);

CREATE TABLE import_drafts (
    job_id INTEGER PRIMARY KEY REFERENCES download_jobs(id) ON DELETE CASCADE,
    sha256 TEXT NOT NULL,
    format TEXT NOT NULL,
    draft TEXT NOT NULL CHECK (json_valid(draft)),
    ready_at INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;

CREATE TABLE import_preview_tickets (
    digest TEXT PRIMARY KEY NOT NULL,
    job_id INTEGER NOT NULL REFERENCES import_drafts(job_id) ON DELETE CASCADE,
    parent_digest TEXT NOT NULL,
    expires_at INTEGER NOT NULL
) STRICT;

CREATE INDEX import_preview_tickets_job ON import_preview_tickets(job_id);

-- Lyrics ---------------------------------------------------------------------

CREATE TABLE lyrics_cache (
    file_id INTEGER NOT NULL REFERENCES audio_files(id) ON DELETE CASCADE,
    signature BLOB NOT NULL CHECK (length(signature) = 32),
    result TEXT NOT NULL CHECK (json_valid(result)),
    expires_at INTEGER NOT NULL,
    PRIMARY KEY (file_id, signature)
) STRICT;

CREATE INDEX lyrics_cache_expires_at ON lyrics_cache(expires_at);

CREATE TABLE preview_lyrics_cache (
    signature BLOB PRIMARY KEY NOT NULL CHECK (length(signature)=32),
    result TEXT NOT NULL CHECK (json_valid(result)),
    expires_at INTEGER NOT NULL
) STRICT;

-- Playback tickets and public links ------------------------------------------

-- Redemption checks the parent key or session and the exact file binding.
CREATE TABLE media_tickets (
    digest TEXT PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    parent_digest TEXT NOT NULL,
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    file_id INTEGER NOT NULL REFERENCES audio_files(id) ON DELETE CASCADE,
    expires_at INTEGER NOT NULL
) STRICT;

CREATE INDEX media_tickets_expiry ON media_tickets(expires_at);

CREATE INDEX media_tickets_owner ON media_tickets(user_id);

CREATE TABLE shared_links (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    secret TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL
        CHECK (kind IN ('recording','release','artist','playlist')),
    title TEXT NOT NULL,
    description TEXT NOT NULL CHECK (length(description)<=500),
    downloads INTEGER NOT NULL CHECK (downloads IN (0,1)),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    expires_at INTEGER,
    visits INTEGER NOT NULL DEFAULT 0 CHECK (visits >= 0),
    last_visited_at INTEGER
) STRICT;

CREATE INDEX shared_links_owner ON shared_links(user_id,id);

-- A grant pins both identifiers and the content digest. Replacing audio
-- or moving it to another recording cannot transfer access.
CREATE TABLE shared_tracks (
    share_id INTEGER NOT NULL REFERENCES shared_links(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    file_id INTEGER NOT NULL REFERENCES audio_files(id) ON DELETE CASCADE,
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    sha256 TEXT NOT NULL,
    PRIMARY KEY (share_id,position)
) STRICT;

CREATE INDEX shared_tracks_file ON shared_tracks(file_id);

CREATE INDEX shared_tracks_recording ON shared_tracks(recording_id);

CREATE TABLE share_tickets (
    digest TEXT PRIMARY KEY,
    share_id INTEGER NOT NULL REFERENCES shared_links(id) ON DELETE CASCADE,
    expires_at INTEGER NOT NULL
) STRICT;

CREATE INDEX share_ticket_expiry ON share_tickets(expires_at);

CREATE INDEX share_ticket_link ON share_tickets(share_id,expires_at);

-- Automation -----------------------------------------------------------------

-- Last job IDs are historical references. Run cleanup may remove a job.
CREATE TABLE automation_schedules (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL UNIQUE CHECK (kind IN ('library','audio_analysis')),
    interval_seconds INTEGER NOT NULL
        CHECK (interval_seconds = 0 OR
               interval_seconds BETWEEN 60 AND 2592000),
    next_run_at INTEGER,
    last_run_at INTEGER,
    last_status TEXT NOT NULL DEFAULT 'idle' CHECK (last_status IN (
        'idle','dispatching','running','completed','failed','deferred','paused'
    )),
    last_job_id INTEGER,
    failures INTEGER NOT NULL DEFAULT 0 CHECK (failures >= 0),
    message TEXT
) STRICT;

-- Full-text search -----------------------------------------------------------

CREATE VIRTUAL TABLE catalog_search USING fts5(
    kind UNINDEXED, entity_id UNINDEXED, text,
    tokenize = 'unicode61 remove_diacritics 0'
);

CREATE TRIGGER artists_search_insert AFTER INSERT ON artists BEGIN
    INSERT INTO catalog_search (kind, entity_id, text)
        VALUES ('artist', new.id, new.name);
END;

CREATE TRIGGER artists_search_delete AFTER DELETE ON artists BEGIN
    DELETE FROM catalog_search WHERE kind = 'artist' AND entity_id = old.id;
END;

CREATE TRIGGER artists_search_update AFTER UPDATE OF id, name
ON artists BEGIN
    DELETE FROM catalog_search WHERE kind = 'artist' AND entity_id = old.id;
    INSERT INTO catalog_search (kind, entity_id, text)
        VALUES ('artist', new.id, new.name);
END;

CREATE TRIGGER releases_search_insert AFTER INSERT ON releases BEGIN
    INSERT INTO catalog_search (kind, entity_id, text)
        VALUES ('release', new.id, new.title);
END;

CREATE TRIGGER releases_search_delete AFTER DELETE ON releases BEGIN
    DELETE FROM catalog_search WHERE kind = 'release' AND entity_id = old.id;
END;

CREATE TRIGGER releases_search_update AFTER UPDATE OF id, title
ON releases BEGIN
    DELETE FROM catalog_search WHERE kind = 'release' AND entity_id = old.id;
    INSERT INTO catalog_search (kind, entity_id, text)
        VALUES ('release', new.id, new.title);
END;

CREATE TRIGGER recordings_search_insert AFTER INSERT ON recordings BEGIN
    INSERT INTO catalog_search (kind, entity_id, text)
        VALUES ('recording', new.id, new.title);
END;

CREATE TRIGGER recordings_search_delete AFTER DELETE ON recordings BEGIN
    DELETE FROM catalog_search WHERE kind = 'recording' AND entity_id = old.id;
END;

CREATE TRIGGER recordings_search_update AFTER UPDATE OF id, title
ON recordings BEGIN
    DELETE FROM catalog_search WHERE kind = 'recording' AND entity_id = old.id;
    INSERT INTO catalog_search (kind, entity_id, text)
        VALUES ('recording', new.id, new.title);
END;

-- Catalog and playback views -------------------------------------------------

-- Hide unavailable external entries from browsing while retaining history.
CREATE VIEW visible_recordings AS
SELECT r.* FROM recordings r WHERE NOT EXISTS (
    SELECT 1 FROM audio_files f JOIN external_audio_sources e ON e.file_id=f.id
    WHERE f.recording_id=r.id AND e.available=0
);

CREATE VIEW visible_release_tracks AS
SELECT t.* FROM release_tracks t
JOIN visible_recordings r ON r.id=t.recording_id;

-- Only verified locations in online storage are eligible for playback.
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

CREATE VIEW playable_recording_genres AS
SELECT rg.genre_id, rg.recording_id
FROM recording_genres rg JOIN recordings r ON r.id=rg.recording_id
WHERE r.genres_manual=1 AND EXISTS (
    SELECT 1 FROM playable_audio_files f
            WHERE f.recording_id=r.id
)
UNION ALL
SELECT fg.genre_id, f.recording_id
FROM audio_file_genres fg JOIN playable_audio_files f ON f.id=fg.file_id
JOIN recordings r ON r.id=f.recording_id
WHERE r.genres_manual=0;

CREATE VIEW client_releases AS
WITH data AS (
    SELECT r.id,r.title,r.kind,
        EXISTS(SELECT 1 FROM scan_release_matches m
            WHERE m.release_id=r.id) external,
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
        (SELECT count(*) FROM visible_release_tracks t WHERE t.release_id=r.id)
            track_count,
        (SELECT count(*) FROM visible_release_tracks t
            JOIN client_recordings c ON c.id=t.recording_id
            WHERE t.release_id=r.id AND c.has_audio) available_track_count,
        (SELECT CASE WHEN count(*)>0 AND count(c.duration_ms)=count(*)
            THEN sum(c.duration_ms) ELSE NULL END
            FROM visible_release_tracks t
            JOIN client_recordings c ON c.id=t.recording_id
            WHERE t.release_id=r.id) duration_ms,
        CASE WHEN EXISTS(
            SELECT 1 FROM catalog_artwork a
            WHERE a.entity_type='release' AND a.entity_id=r.id
            UNION ALL
            SELECT 1 FROM visible_release_tracks t JOIN catalog_artwork a
                ON a.entity_type='recording' AND a.entity_id=t.recording_id
            WHERE t.release_id=r.id AND a.source='embedded'
        ) THEN '/api/v1/artwork/release/'||r.id END artwork_url
    FROM releases r
)
SELECT *,available_track_count>0 has_audio,
    track_count>0 AND available_track_count=track_count is_complete FROM data;

CREATE VIEW client_artists AS
SELECT a.id,a.name,
    EXISTS(SELECT 1 FROM scan_artist_matches m WHERE m.artist_id=a.id)
        external,
    EXISTS(SELECT 1 FROM recording_artists credit
        JOIN playable_audio_files f ON f.recording_id=credit.recording_id
        WHERE credit.artist_id=a.id
        UNION ALL
        SELECT 1 FROM release_artists credit
        JOIN release_tracks t ON t.release_id=credit.release_id
        JOIN playable_audio_files f ON f.recording_id=t.recording_id
        WHERE credit.artist_id=a.id) has_audio,
    (SELECT json_group_array(json_object('id',g.id,'name',g.name)
            ORDER BY g.name_key)
        FROM artist_genres ag JOIN genres g ON g.id=ag.genre_id
        WHERE ag.artist_id=a.id) genres,
    (SELECT count(*) FROM recording_artists r
        JOIN visible_recordings v ON v.id=r.recording_id
        WHERE r.artist_id=a.id)
        recording_count,
    (SELECT count(*) FROM release_artists r
        JOIN client_releases c ON c.id=r.release_id
        WHERE r.artist_id=a.id AND (NOT c.external OR c.has_audio))
        release_count,
    (SELECT '/api/v1/artwork/artist/'||a.id FROM catalog_artwork c
        WHERE c.entity_type='artist' AND c.entity_id=a.id) artwork_url
FROM artists a;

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
            'sha256',(SELECT sha256 FROM audio_file_hashes WHERE file_id=f.id),
            'stream_url','/api/v1/recordings/'||r.id||'/files/'
                ||f.id||'/stream'
        )) FROM (
            SELECT f.* FROM playable_audio_files f
            WHERE f.recording_id=r.id
            ORDER BY f.id
        ) f) files,
        (SELECT count(*) FROM playable_audio_files f
            WHERE f.recording_id=r.id) audio_file_count,
        (SELECT f.duration_ms FROM playable_audio_files f
            WHERE f.recording_id=r.id
            AND f.duration_ms IS NOT NULL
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

CREATE VIEW playable_shared_tracks AS
SELECT t.share_id,t.position,t.recording_id,t.file_id
FROM shared_tracks t
JOIN playable_audio_files f ON f.id=t.file_id AND f.recording_id=t.recording_id
JOIN audio_file_hashes h ON h.file_id=t.file_id AND h.sha256=t.sha256;
