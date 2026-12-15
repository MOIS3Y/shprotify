-- A repeated recording may belong to a different edition at each position.
ALTER TABLE playback_queue_tracks ADD COLUMN release_id INTEGER
    REFERENCES releases(id) ON DELETE SET NULL;

-- Older jobs lack a trustworthy result. Never infer one from display text.
ALTER TABLE download_jobs ADD COLUMN outcome TEXT
    CHECK(outcome IN ('created','reused','restored','replaced'));

-- Count all measured listening time, retaining earned milestones.
INSERT INTO achievement_progress(user_id,series_id,value)
SELECT user_id,'listening',CAST(total(listened_ms) AS INTEGER)
FROM (
    SELECT user_id,listened_ms FROM playback_events
    UNION ALL
    SELECT user_id,listened_ms FROM discovery_playback_events
)
GROUP BY user_id
ON CONFLICT(user_id,series_id) DO UPDATE SET value=excluded.value;
