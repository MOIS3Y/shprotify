-- Each request supplies its own zone. Archived editions keep their original one.
ALTER TABLE users DROP COLUMN listening_timezone;
