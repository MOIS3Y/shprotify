ALTER TABLE achievement_unlocks ADD COLUMN notified_at INTEGER;

CREATE INDEX playback_events_achievement_track
    ON playback_events(user_id, recording_id, started_at)
    WHERE kind = 'full';
