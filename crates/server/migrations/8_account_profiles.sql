-- Historical account dates were never recorded.
ALTER TABLE users ADD COLUMN first_name TEXT
    CHECK (length(first_name) BETWEEN 1 AND 100);
ALTER TABLE users ADD COLUMN last_name TEXT
    CHECK (length(last_name) BETWEEN 1 AND 100);
ALTER TABLE users ADD COLUMN email TEXT
    CHECK (length(email) BETWEEN 1 AND 254);
ALTER TABLE users ADD COLUMN created_at INTEGER;
ALTER TABLE users ADD COLUMN updated_at INTEGER;
ALTER TABLE users ADD COLUMN last_login_at INTEGER;
