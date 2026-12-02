-- Content-addressed descriptors are shared across files and recordings.
CREATE TABLE audio_analysis_results (
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    version TEXT NOT NULL,
    max_audio_seconds INTEGER NOT NULL CHECK (max_audio_seconds >= 0),
    features BLOB NOT NULL CHECK (
        length(features) BETWEEN 4 AND 4096 AND length(features) % 4 = 0
    ),
    PRIMARY KEY (sha256, version, max_audio_seconds)
) STRICT;

CREATE TABLE audio_analysis_jobs (
    id INTEGER PRIMARY KEY,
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
