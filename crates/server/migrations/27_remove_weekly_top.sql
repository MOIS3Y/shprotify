-- Keep shared candidates and account feedback when removing old feeds.
DELETE FROM discovery_feeds WHERE json_extract(request, '$.kind') = 'weekly_top';
DELETE FROM discovery_provider_cache WHERE provider = 'listenbrainz-chart';
