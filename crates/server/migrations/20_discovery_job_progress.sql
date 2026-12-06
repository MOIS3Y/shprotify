ALTER TABLE discovery_jobs ADD COLUMN progress TEXT
    CHECK (progress IS NULL OR json_valid(progress));
