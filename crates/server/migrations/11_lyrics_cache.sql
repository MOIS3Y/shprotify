-- Online results are shared by all clients and removed with the audio file.
CREATE TABLE lyrics_cache (
    file_id INTEGER NOT NULL REFERENCES audio_files(id) ON DELETE CASCADE,
    signature BLOB NOT NULL CHECK (length(signature) = 32),
    result TEXT NOT NULL CHECK (json_valid(result)),
    expires_at INTEGER NOT NULL,
    PRIMARY KEY (file_id, signature)
) STRICT;

CREATE INDEX lyrics_cache_expires_at ON lyrics_cache(expires_at);
