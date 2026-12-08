-- Preserve the latest successful snapshot for each genre still on the shelf.
WITH supported(id, tag) AS (
    VALUES ('genre-pop', 'pop'),
        ('genre-rock', 'rock'),
        ('genre-hip-hop', 'hip hop'),
        ('genre-indie-rock', 'indie rock'),
        ('genre-alternative-rock', 'alternative rock'),
        ('genre-metal', 'metal'),
        ('genre-electronic', 'electronic'),
        ('genre-house', 'house'),
        ('genre-techno', 'techno'),
        ('genre-ambient', 'ambient'),
        ('genre-post-rock', 'post-rock'),
        ('genre-classical', 'classical'),
        ('genre-jazz', 'jazz'),
        ('genre-blues', 'blues'),
        ('genre-soul', 'soul'),
        ('genre-rnb', 'rhythm and blues'),
        ('genre-folk', 'folk'),
        ('genre-reggaeton', 'reggaeton')
)
INSERT INTO discovery_collections (id, source, version, updated_at)
SELECT s.id, 'listenbrainz', f.id, f.generated_at
FROM supported s
JOIN discovery_feeds f ON f.id = (
    SELECT latest.id FROM discovery_feeds latest
    WHERE json_extract(latest.request, '$.kind') = 'genre_mix'
      AND json_extract(latest.request, '$.genre') = s.tag
      AND latest.generated_at IS NOT NULL
    ORDER BY latest.generated_at DESC, latest.id DESC LIMIT 1
);

INSERT INTO discovery_collection_items
    (collection_id, candidate_id, position, document)
SELECT c.id, i.candidate_id, i.position, coalesce(i.source_document, d.document)
FROM discovery_collections c
JOIN discovery_feed_items i ON i.feed_id = c.version
JOIN discovery_candidates d ON d.id = i.candidate_id
WHERE c.source = 'listenbrainz';

UPDATE discovery_collections SET version = 1 WHERE source = 'listenbrainz';
DELETE FROM discovery_feeds WHERE json_extract(request, '$.kind') = 'genre_mix';
DELETE FROM discovery_provider_cache
WHERE provider IN ('listenbrainz-genre', 'musicbrainz-genres');
