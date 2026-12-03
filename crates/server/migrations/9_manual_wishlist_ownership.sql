-- Provider results are shared. Manually entered tracks belong to one user.
ALTER TABLE discovery_candidates ADD COLUMN owner_id INTEGER
    REFERENCES users(id) ON DELETE CASCADE;

-- Manual identities use "manual:<user id>:<digest>".
UPDATE discovery_candidates
SET owner_id = (
    SELECT id FROM users WHERE id = CAST(substr(identity_key, 8) AS INTEGER)
)
WHERE identity_key GLOB 'manual:*';

CREATE INDEX discovery_candidates_owner ON discovery_candidates(owner_id);
