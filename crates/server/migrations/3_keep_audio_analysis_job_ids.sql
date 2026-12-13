-- Keep public job IDs stable after administrative history cleanup.
ALTER TABLE audio_analysis_errors RENAME TO previous_audio_analysis_errors;
ALTER TABLE audio_analysis_jobs RENAME TO previous_audio_analysis_jobs;

DROP INDEX one_active_audio_analysis;
DROP INDEX audio_analysis_errors_job_id;

CREATE TABLE audio_analysis_jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    status TEXT NOT NULL CHECK (
        status IN ('running', 'completed', 'failed', 'interrupted')
    ),
    max_audio_seconds INTEGER NOT NULL CHECK (max_audio_seconds >= 0),
    total INTEGER NOT NULL CHECK (total >= 0),
    analyzed INTEGER NOT NULL DEFAULT 0 CHECK (analyzed >= 0),
    failed INTEGER NOT NULL DEFAULT 0 CHECK (failed >= 0),
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    finished_at TEXT,
    CHECK (analyzed + failed <= total)
) STRICT;

CREATE UNIQUE INDEX one_active_audio_analysis ON audio_analysis_jobs(status)
    WHERE status = 'running';

CREATE TABLE audio_analysis_errors (
    id INTEGER PRIMARY KEY,
    job_id INTEGER NOT NULL REFERENCES audio_analysis_jobs(id)
        ON DELETE CASCADE,
    path TEXT NOT NULL,
    message TEXT NOT NULL
) STRICT;

CREATE INDEX audio_analysis_errors_job_id
    ON audio_analysis_errors(job_id, id);

INSERT INTO audio_analysis_jobs
    (id,status,max_audio_seconds,total,analyzed,failed,created_at,finished_at)
SELECT id,status,max_audio_seconds,total,analyzed,failed,created_at,finished_at
FROM previous_audio_analysis_jobs;

INSERT INTO audio_analysis_errors (id,job_id,path,message)
SELECT id,job_id,path,message FROM previous_audio_analysis_errors;

DROP TABLE previous_audio_analysis_errors;
DROP TABLE previous_audio_analysis_jobs;
