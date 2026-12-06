ALTER TABLE artists ADD COLUMN description TEXT;
ALTER TABLE releases ADD COLUMN description TEXT;

CREATE TABLE artist_reactions (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    reaction TEXT NOT NULL CHECK (reaction IN ('like', 'dislike')),
    PRIMARY KEY (user_id, artist_id)
) STRICT;

CREATE TABLE release_reactions (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    release_id INTEGER NOT NULL REFERENCES releases(id) ON DELETE CASCADE,
    reaction TEXT NOT NULL CHECK (reaction IN ('like', 'dislike')),
    PRIMARY KEY (user_id, release_id)
) STRICT;

ALTER TABLE playback_events ADD COLUMN release_id INTEGER
    REFERENCES releases(id) ON DELETE SET NULL;
-- Retain the original client input even after a release is deleted.
ALTER TABLE playback_events ADD COLUMN reported_release_id INTEGER;

-- Older events only have a reliable attribution for a single edition.
UPDATE playback_events SET release_id = (
    SELECT min(release_id) FROM release_tracks
    WHERE recording_id = playback_events.recording_id
    HAVING count(DISTINCT release_id) = 1
);

CREATE INDEX artist_reactions_artist ON artist_reactions(artist_id);
CREATE INDEX release_reactions_release ON release_reactions(release_id);
CREATE INDEX recording_reactions_recording ON recording_reactions(recording_id);
CREATE INDEX playback_events_recording_full
    ON playback_events(recording_id, user_id) WHERE kind = 'full';
CREATE INDEX playback_events_release_full
    ON playback_events(release_id, user_id) WHERE kind = 'full';
