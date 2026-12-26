-- Leave existing rows undated. SQLite cannot add a column with a
-- nonconstant default to a populated table. Stamp only new identities,
-- including those created during imports and external scans.

ALTER TABLE artists ADD COLUMN created_at INTEGER;

CREATE TRIGGER artists_created_at AFTER INSERT ON artists
WHEN NEW.created_at IS NULL BEGIN
    UPDATE artists SET created_at = unixepoch() WHERE id = NEW.id;
END;

ALTER TABLE releases ADD COLUMN created_at INTEGER;

CREATE TRIGGER releases_created_at AFTER INSERT ON releases
WHEN NEW.created_at IS NULL BEGIN
    UPDATE releases SET created_at = unixepoch() WHERE id = NEW.id;
END;

ALTER TABLE recordings ADD COLUMN created_at INTEGER;

CREATE TRIGGER recordings_created_at AFTER INSERT ON recordings
WHEN NEW.created_at IS NULL BEGIN
    UPDATE recordings SET created_at = unixepoch() WHERE id = NEW.id;
END;
