//! Shared mood snapshots and rotation, independent of user history.

use std::collections::{HashMap, HashSet};

use sqlx::{SqlitePool, types::Json};

use crate::{
    config::recommendations::MoodMixPolicy,
    db::browse::representative_release_sql,
    library::{
        browse::RecordingWithRelease,
        neural::{ModelKeys, Mood},
    },
};

#[derive(sqlx::FromRow)]
struct Snapshot {
    window: i64,
    profile: String,
    newest_file_id: i64,
    recording_ids: Json<Vec<i64>>,
}

#[derive(sqlx::FromRow)]
struct Candidate {
    id: i64,
    artist: Option<i64>,
    last_selected: Option<i64>,
    newest_file_id: i64,
}

/// Resolve the shared UTC selection. Empty and unfinished analysis runs do
/// not freeze a partial selection for the rest of the rotation window.
pub(crate) async fn tracks(
    pool: &SqlitePool,
    models: &ModelKeys,
    mood: Mood,
    policy: MoodMixPolicy,
    now: i64,
    analyzing: bool,
) -> Result<Vec<RecordingWithRelease>, sqlx::Error> {
    let label = mood.slug();
    let window = policy.rotation.window(now);
    let profile = format!("{models:?}:{policy:?}");
    let query = "SELECT window,profile,newest_file_id,recording_ids
                 FROM mood_mix_snapshots WHERE mood=?";
    let current = |snapshot: &Snapshot| {
        snapshot.window == window && snapshot.profile == profile
    };
    let previous: Option<Snapshot> = sqlx::query_as(query)
        .bind(label)
        .fetch_optional(pool)
        .await?;
    if let Some(snapshot) = previous.as_ref().filter(|s| current(s)) {
        return resolve(pool, models, mood, policy, &snapshot.recording_ids)
            .await;
    }

    // Preview results without holding the writer lock during an analysis
    // run. Completed selections are generated once, even on concurrent reads.
    let mut tx = if analyzing {
        pool.begin().await?
    } else {
        pool.begin_with("BEGIN IMMEDIATE").await?
    };
    let previous: Option<Snapshot> = sqlx::query_as(query)
        .bind(label)
        .fetch_optional(&mut *tx)
        .await?;
    if let Some(snapshot) = previous.as_ref().filter(|s| current(s)) {
        tx.commit().await?;
        return resolve(pool, models, mood, policy, &snapshot.recording_ids)
            .await;
    }

    let candidates: Vec<Candidate> = sqlx::query_as(
        "WITH scores AS (
           SELECT f.recording_id AS id, MAX(f.id) AS newest_file_id,
              MAX((SELECT SUM(
                COALESCE(json_extract(n.mood_scores,
                  '$.' || json_extract(t.value,'$[0]')),0)
                  * json_extract(t.value,'$[1]'))
                FROM json_each(?5) t)) AS score
           FROM neural_audio_results n
           JOIN audio_file_hashes h ON h.sha256=n.sha256
           JOIN audio_files f ON f.id=h.file_id
           WHERE n.embedding_key=?1 AND n.mood_key=?2
             AND NOT EXISTS (SELECT 1 FROM file_removals d
               WHERE d.file_id=f.id AND d.status='pending')
           GROUP BY f.recording_id HAVING score>=?4
         )
         SELECT s.id,s.newest_file_id,a.artist_id AS artist,r.last_selected
         FROM scores s LEFT JOIN recording_artists a
           ON a.recording_id=s.id AND a.position=0
         LEFT JOIN mood_mix_rotation r ON r.recording_id=s.id AND r.mood=?3
         ORDER BY s.score DESC,s.id",
    )
    .bind(&models.embedding)
    .bind(&models.mood)
    .bind(label)
    .bind(policy.threshold)
    .bind(Json(mood.terms()))
    .fetch_all(&mut *tx)
    .await?;
    let newest = candidates.iter().map(|track| track.newest_file_id).max();
    let earlier_file = previous.as_ref().map(|s| s.newest_file_id);
    let ids = select(&candidates, policy, earlier_file);
    if !analyzing && let Some(newest) = newest {
        sqlx::query(
            "INSERT INTO mood_mix_snapshots VALUES (?,?,?,?,?)
             ON CONFLICT(mood) DO UPDATE SET window=excluded.window,
               profile=excluded.profile,newest_file_id=excluded.newest_file_id,
               recording_ids=excluded.recording_ids",
        )
        .bind(label)
        .bind(window)
        .bind(&profile)
        .bind(newest)
        .bind(Json(&ids))
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO mood_mix_rotation
             SELECT ?1,value,?2 FROM json_each(?3) WHERE true
             ON CONFLICT(mood,recording_id) DO UPDATE SET
               last_selected=excluded.last_selected",
        )
        .bind(label)
        .bind(now)
        .bind(Json(&ids))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    resolve(pool, models, mood, policy, &ids).await
}

/// Reserve places for additions and rotate the rest by how long ago each
/// track appeared. Use score order for the core and to break rotation ties.
fn select(
    candidates: &[Candidate],
    policy: MoodMixPolicy,
    earlier_file: Option<i64>,
) -> Vec<i64> {
    let size = policy.size as usize;
    let cap = policy.max_tracks_per_artist;
    let mut ids = Vec::with_capacity(size);
    let mut seen = HashSet::with_capacity(size);
    let mut artists = HashMap::<_, u32>::new();
    let ranked: Vec<_> = candidates.iter().collect();
    let new: Vec<_> = candidates
        .iter()
        .filter(|track| {
            earlier_file.is_some_and(|id| track.newest_file_id > id)
                && track.last_selected.is_none()
        })
        .collect();
    let mut rotation = ranked.clone();
    rotation.sort_by_key(|track| track.last_selected);
    // Keep room for rotating tracks even in a one-artist library.
    for (budget, artist_cap, tracks) in [
        (size / 2, cap / 2, ranked),
        (size / 5, cap, new),
        (size, cap, rotation),
    ] {
        let target = (ids.len() + budget).min(size);
        for track in tracks {
            if ids.len() == target {
                break;
            }
            if seen.contains(&track.id) {
                continue;
            }
            if let Some(artist) = track.artist {
                let count = artists.entry(artist).or_default();
                if *count >= artist_cap {
                    continue;
                }
                *count += 1;
            }
            seen.insert(track.id);
            ids.push(track.id);
        }
    }
    ids
}

/// Read the saved order and omit recordings whose current source no longer
/// qualifies. Keep other tracks stable until the next generation.
async fn resolve(
    pool: &SqlitePool,
    models: &ModelKeys,
    mood: Mood,
    policy: MoodMixPolicy,
    ids: &[i64],
) -> Result<Vec<RecordingWithRelease>, sqlx::Error> {
    sqlx::query_as(concat!(
        "SELECT r.*, ",
        representative_release_sql!(),
        " FROM json_each(?1) j JOIN client_recordings r ON r.id=j.value
         WHERE EXISTS (
           SELECT 1 FROM audio_files f
           JOIN audio_file_hashes h ON h.file_id=f.id
           JOIN neural_audio_results n ON n.sha256=h.sha256
           WHERE f.recording_id=r.id AND n.embedding_key=?2 AND n.mood_key=?3
             AND (SELECT SUM(
               COALESCE(json_extract(n.mood_scores,
                 '$.' || json_extract(t.value,'$[0]')),0)
                 * json_extract(t.value,'$[1]'))
               FROM json_each(?4) t)>=?5
             AND NOT EXISTS (SELECT 1 FROM file_removals d
               WHERE d.file_id=f.id AND d.status='pending')
         ) ORDER BY CAST(j.key AS INTEGER)",
    ))
    .bind(Json(ids))
    .bind(&models.embedding)
    .bind(&models.mood)
    .bind(Json(mood.terms()))
    .bind(policy.threshold)
    .fetch_all(pool)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::recommendations::MoodMixesConfig;

    #[test]
    fn rotates_tracks_when_the_library_has_one_artist() {
        let policy = MoodMixesConfig::default().policy(Mood::Calm);
        let candidates: Vec<_> = (1..=6)
            .map(|id| Candidate {
                id,
                artist: Some(1),
                last_selected: (id <= 3).then_some(0),
                newest_file_id: id,
            })
            .collect();
        assert_eq!(select(&candidates, policy, Some(6)), [1, 4, 5]);
    }
}
