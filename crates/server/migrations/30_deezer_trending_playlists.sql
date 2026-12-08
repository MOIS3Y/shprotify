ALTER TABLE discovery_collections ADD COLUMN playlist_cards TEXT
    CHECK (playlist_cards IS NULL OR json_valid(playlist_cards));

-- Playlist positions can contain multiple occurrences of the same recording.
CREATE TABLE discovery_collection_positions (
    collection_id TEXT NOT NULL REFERENCES discovery_collections(id)
        ON DELETE CASCADE,
    candidate_id INTEGER NOT NULL REFERENCES discovery_candidates(id),
    position INTEGER NOT NULL,
    document TEXT NOT NULL CHECK (json_valid(document)),
    PRIMARY KEY (collection_id, position)
) STRICT;

INSERT INTO discovery_collection_positions
SELECT collection_id, candidate_id, position, document
FROM discovery_collection_items;

DROP TABLE discovery_collection_items;
ALTER TABLE discovery_collection_positions RENAME TO discovery_collection_items;

CREATE INDEX discovery_collection_candidate
    ON discovery_collection_items(candidate_id);
