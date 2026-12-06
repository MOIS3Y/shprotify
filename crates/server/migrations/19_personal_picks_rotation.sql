-- Keep only a few successful refreshes per feed for source and track rotation.
CREATE TABLE personal_picks_recent (
    feed_id INTEGER NOT NULL REFERENCES discovery_feeds(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    sources TEXT NOT NULL CHECK (json_valid(sources)),
    recordings TEXT NOT NULL CHECK (json_valid(recordings)),
    PRIMARY KEY (feed_id, version)
) STRICT;
