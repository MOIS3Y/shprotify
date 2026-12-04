-- Removed requests cannot be refreshed. Cascades retire their jobs and
-- schedules while retaining independently saved candidates and feedback.
DELETE FROM discovery_feeds
WHERE json_extract(request, '$.kind') IN (
    'chart', 'country', 'tag', 'similar_track', 'similar_artist', 'search'
) OR (
    json_extract(request, '$.kind') = 'personal_picks'
    AND json_extract(request, '$.provider') = 'lastfm'
);

DELETE FROM discovery_provider_cache
WHERE provider IN ('lastfm', 'lastfm-artists');
