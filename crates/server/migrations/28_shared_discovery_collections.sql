CREATE TABLE discovery_collections (
    id TEXT PRIMARY KEY NOT NULL,
    source TEXT NOT NULL DEFAULT 'apple-music',
    version INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER,
    refresh_started_at INTEGER,
    retry_at INTEGER,
    error_code TEXT,
    error_message TEXT
) STRICT;

CREATE TABLE discovery_collection_items (
    collection_id TEXT NOT NULL REFERENCES discovery_collections(id)
        ON DELETE CASCADE,
    candidate_id INTEGER NOT NULL REFERENCES discovery_candidates(id),
    position INTEGER NOT NULL,
    document TEXT NOT NULL CHECK (json_valid(document)),
    PRIMARY KEY (collection_id, candidate_id),
    UNIQUE (collection_id, position)
) STRICT;

CREATE INDEX discovery_collection_candidate
    ON discovery_collection_items(candidate_id);

-- Keep the newest successful chart for each country across all accounts.
INSERT INTO discovery_collections (id, version, updated_at)
SELECT 'chart-' || json_extract(f.request, '$.country'), f.id, f.generated_at
FROM discovery_feeds f
WHERE json_extract(f.request, '$.kind') = 'country_chart'
  AND f.generated_at IS NOT NULL
  AND f.id = (
      SELECT latest.id FROM discovery_feeds latest
      WHERE json_extract(latest.request, '$.kind') = 'country_chart'
        AND json_extract(latest.request, '$.country') =
            json_extract(f.request, '$.country')
        AND latest.generated_at IS NOT NULL
      ORDER BY latest.generated_at DESC, latest.id DESC LIMIT 1
  );

INSERT INTO discovery_collection_items
    (collection_id, candidate_id, position, document)
SELECT c.id, i.candidate_id, i.position, coalesce(i.source_document, d.document)
FROM discovery_collections c
JOIN discovery_feed_items i ON i.feed_id = c.version
JOIN discovery_candidates d ON d.id = i.candidate_id;

UPDATE discovery_collections SET version = 1;

-- Candidate IDs, feedback and radio snapshots remain available.
DELETE FROM discovery_feeds WHERE json_extract(request, '$.kind') = 'country_chart';
DELETE FROM discovery_provider_cache WHERE provider = 'apple-music-chart';
