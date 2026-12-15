-- Existing reactions have no reliable timestamp. Keep them undated.
ALTER TABLE artist_reactions ADD COLUMN changed_at TEXT;
ALTER TABLE release_reactions ADD COLUMN changed_at TEXT;

CREATE INDEX artist_favorites ON artist_reactions(
    user_id, changed_at DESC, artist_id DESC
) WHERE reaction='like';

CREATE INDEX release_favorites ON release_reactions(
    user_id, changed_at DESC, release_id DESC
) WHERE reaction='like';
