-- Recording metadata is independent of the edition a file came from.
ALTER TABLE recordings ADD COLUMN genres TEXT
    CHECK (genres IS NULL OR
        (json_valid(genres) AND json_type(genres) = 'array'));
ALTER TABLE recordings ADD COLUMN first_release_year INTEGER
    CHECK (first_release_year BETWEEN 1 AND 9999);

ALTER TABLE releases ADD COLUMN release_year INTEGER
    CHECK (release_year BETWEEN 1 AND 9999);
ALTER TABLE releases ADD COLUMN release_year_edited INTEGER NOT NULL DEFAULT 0
    CHECK (release_year_edited IN (0, 1));
