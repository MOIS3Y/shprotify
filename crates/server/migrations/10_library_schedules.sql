-- Only server-managed scan and analysis timers survive. Personal feeds,
-- metadata proposals and their job histories have independent lifetimes.
CREATE TABLE library_schedules (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL UNIQUE CHECK (kind IN ('library','audio_analysis')),
    interval_seconds INTEGER NOT NULL
        CHECK (interval_seconds = 0 OR interval_seconds BETWEEN 60 AND 2592000),
    next_run_at INTEGER,
    last_run_at INTEGER,
    last_status TEXT NOT NULL DEFAULT 'idle' CHECK (last_status IN (
        'idle','dispatching','running','completed','failed','deferred','paused'
    )),
    last_job_id INTEGER,
    failures INTEGER NOT NULL DEFAULT 0 CHECK (failures >= 0),
    message TEXT
) STRICT;

INSERT INTO library_schedules
SELECT id,kind,CASE WHEN enabled THEN interval_seconds ELSE 0 END,
       next_run_at,last_run_at,last_status,last_job_id,failures,message
FROM automation_schedules WHERE kind IN ('library','audio_analysis');

DROP TABLE automation_schedules;
ALTER TABLE library_schedules RENAME TO automation_schedules;
