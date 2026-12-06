-- Keep embeddings reusable and represent all classifier labels in one result.
CREATE TABLE neural_audio_results_new (
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    embedding_key TEXT NOT NULL,
    embedding BLOB NOT NULL CHECK (length(embedding) = 5120),
    mood_key TEXT,
    mood_scores TEXT,
    CHECK (
        (mood_key IS NULL AND mood_scores IS NULL)
        OR
        (mood_key IS NOT NULL AND mood_scores IS NOT NULL
            AND json_valid(mood_scores) AND json_type(mood_scores) = 'object')
    ),
    PRIMARY KEY (sha256, embedding_key)
) STRICT;

INSERT INTO neural_audio_results_new
SELECT sha256, embedding_key, embedding, mood_key,
       CASE WHEN mood_key IS NOT NULL THEN
           json_object('calm', calm, 'energetic', energetic,
                       'melancholic', melancholic)
       END
FROM neural_audio_results;

DROP TABLE neural_audio_results;
ALTER TABLE neural_audio_results_new RENAME TO neural_audio_results;
CREATE INDEX neural_audio_models
    ON neural_audio_results(embedding_key, mood_key);
