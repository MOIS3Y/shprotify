INSERT INTO achievement_progress (user_id, series_id, value)
SELECT user_id, 'discovery', count(DISTINCT candidate_id)
FROM discovery_playback_events WHERE kind = 'full' GROUP BY user_id;
