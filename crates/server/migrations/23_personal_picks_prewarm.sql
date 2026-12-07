-- Background previews reuse private staging independently of manual imports.
ALTER TABLE download_jobs ADD COLUMN prewarmed INTEGER NOT NULL DEFAULT 0
    CHECK (prewarmed IN (0,1));

-- Preview preparation is private to the account, so previews cannot prevent
-- other accounts from initiating the same source or an explicit import.
UPDATE download_jobs
SET target_key='preview:'||user_id||':'||json_extract(target,'$.candidate_id')
WHERE json_extract(target,'$.pick_preview')=1 AND target_key IS NOT NULL;

DROP INDEX download_jobs_active_source;
CREATE UNIQUE INDEX download_jobs_active_source ON download_jobs(video_id)
    WHERE operation='download'
      AND status IN ('queued','running','verifying','importing')
      AND json_extract(target,'$.pick_preview') IS NOT 1;
