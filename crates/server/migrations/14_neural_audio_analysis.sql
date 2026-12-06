-- Keep model-derived scores separate from user-curated metadata.
CREATE TABLE neural_audio_results (
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    embedding_key TEXT NOT NULL,
    embedding BLOB NOT NULL CHECK (length(embedding) = 5120),
    mood_key TEXT,
    calm REAL CHECK (calm BETWEEN 0 AND 1),
    energetic REAL CHECK (energetic BETWEEN 0 AND 1),
    melancholic REAL CHECK (melancholic BETWEEN 0 AND 1),
    CHECK (
        (mood_key IS NULL AND calm IS NULL AND energetic IS NULL
            AND melancholic IS NULL)
        OR
        (mood_key IS NOT NULL AND calm IS NOT NULL AND energetic IS NOT NULL
            AND melancholic IS NOT NULL)
    ),
    PRIMARY KEY (sha256, embedding_key)
) STRICT;

CREATE INDEX neural_audio_models
    ON neural_audio_results(embedding_key, mood_key);

-- Generate once per account and UTC day, keeping one bounded snapshot.
CREATE TABLE daily_mix (
    user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    day TEXT NOT NULL,
    recording_ids TEXT NOT NULL CHECK (json_valid(recording_ids))
) STRICT;
