-- Keep one public selection per mood and one last inclusion per candidate.
CREATE TABLE mood_mix_snapshots (
    mood TEXT PRIMARY KEY NOT NULL,
    window INTEGER NOT NULL,
    profile TEXT NOT NULL,
    newest_file_id INTEGER NOT NULL,
    recording_ids TEXT NOT NULL CHECK (json_valid(recording_ids))
) STRICT;

CREATE TABLE mood_mix_rotation (
    mood TEXT NOT NULL,
    recording_id INTEGER NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    last_selected INTEGER NOT NULL,
    PRIMARY KEY (mood, recording_id)
) STRICT;
