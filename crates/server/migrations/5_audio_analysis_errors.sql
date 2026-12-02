-- Keep diagnostic details with the run even after a source is removed.
CREATE TABLE audio_analysis_errors (
    id INTEGER PRIMARY KEY,
    job_id INTEGER NOT NULL REFERENCES audio_analysis_jobs(id)
        ON DELETE CASCADE,
    path TEXT NOT NULL,
    message TEXT NOT NULL
) STRICT;

CREATE INDEX audio_analysis_errors_job_id
    ON audio_analysis_errors(job_id, id);
