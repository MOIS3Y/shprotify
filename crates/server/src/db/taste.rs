//! Personal taste aggregation and bounded local recommendation generation.

use crate::{
    db::{browse::representative_release_sql, discovery::DiscoveryError},
    discovery::{
        ArtistAffinity, CandidateData, CandidateKind, Credit, Preferences,
        Profile, Suggestion, TrackSeed,
    },
    library::browse::RecordingWithRelease,
};
use sqlx::{SqlitePool, types::Json};
use std::collections::HashMap;

/// Reconstruct the ordered selection in one snapshot, including empty lists.
const PREFERENCES: &str =
    "SELECT version, (SELECT json_group_array(artist_id ORDER BY position)
        FROM discovery_preference_artists WHERE user_id=?1), tags
     FROM discovery_preferences WHERE user_id=?1";

type PreferenceRow = (i64, Json<Vec<i64>>, Json<Vec<String>>);

/// Read explicit settings without writing an initial row.
pub(crate) async fn preferences(
    pool: &SqlitePool,
    user: i64,
) -> Result<Preferences, sqlx::Error> {
    let row: Option<PreferenceRow> = sqlx::query_as(PREFERENCES)
        .bind(user)
        .fetch_optional(pool)
        .await?;
    Ok(row.map_or(
        Preferences {
            version: 0,
            artist_ids: vec![],
            tags: vec![],
        },
        |(version, Json(artist_ids), Json(tags))| Preferences {
            version,
            artist_ids,
            tags,
        },
    ))
}

/// Replace onboarding settings with an optimistic version and existing IDs.
pub(crate) async fn set_preferences(
    pool: &SqlitePool,
    user: i64,
    mut input: Preferences,
) -> Result<Preferences, DiscoveryError> {
    if input.version < 0
        || input.artist_ids.len() > 20
        || input.tags.len() > 20
    {
        return Err(DiscoveryError::Invalid("Invalid preference bounds"));
    }
    let mut ids = input.artist_ids.clone();
    ids.sort_unstable();
    ids.dedup();
    if ids.len() != input.artist_ids.len() || ids.iter().any(|id| *id <= 0) {
        return Err(DiscoveryError::Invalid(
            "Invalid or duplicate artist IDs",
        ));
    }
    let mut keys = std::collections::HashSet::new();
    for tag in &mut input.tags {
        *tag = crate::discovery::text(tag, 100)
            .map_err(DiscoveryError::Invalid)?;
        if !keys.insert(tag.to_lowercase()) {
            return Err(DiscoveryError::Invalid("Duplicate preference tags"));
        }
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let old: Option<PreferenceRow> = sqlx::query_as(PREFERENCES)
        .bind(user)
        .fetch_optional(&mut *tx)
        .await?;
    let version = old.as_ref().map_or(0, |v| v.0);
    if version != input.version {
        return Err(DiscoveryError::Conflict);
    }
    let missing: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 \
        FROM json_each(?) j LEFT JOIN artists a ON a.id=j.value \
        WHERE a.id IS NULL)",
    )
    .bind(Json(&input.artist_ids))
    .fetch_one(&mut *tx)
    .await?;
    if missing {
        return Err(DiscoveryError::Invalid("Unknown artist ID"));
    }
    if old.is_none_or(|(_, ids, tags)| {
        ids.0 != input.artist_ids || tags.0 != input.tags
    }) {
        sqlx::query(
            "INSERT INTO discovery_preferences (user_id,version,tags)
             VALUES (?,1,?) ON CONFLICT(user_id) DO UPDATE
             SET version=version+1,tags=excluded.tags",
        )
        .bind(user)
        .bind(Json(&input.tags))
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM discovery_preference_artists WHERE user_id=?",
        )
        .bind(user)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO discovery_preference_artists
                 (user_id,artist_id,position)
             SELECT ?,value,key FROM json_each(?)",
        )
        .bind(user)
        .bind(Json(&input.artist_ids))
        .execute(&mut *tx)
        .await?;
        input.version += 1;
    }
    tx.commit().await?;
    Ok(input)
}

/// One recording with source identities and a bounded personal weight.
#[derive(sqlx::FromRow)]
struct SeedRow {
    /// Current shared recording title.
    title: String,
    /// Ordered local credits as typed JSON.
    #[sqlx(json)]
    artists: Vec<Credit>,
    /// Sum of explicit like and decayed full-listen weights.
    weight: f64,
}

/// Aggregate only this account's signals; short plays never become dislikes.
pub(crate) async fn profile(
    pool: &SqlitePool,
    user: i64,
) -> Result<Profile, sqlx::Error> {
    let preferences = preferences(pool, user).await?;
    let rows: Vec<SeedRow> = sqlx::query_as(
        "WITH plays AS (SELECT recording_id, \
          MIN(8.0,SUM(CASE WHEN started_at>=unixepoch()-2592000 THEN 1.0 \
            WHEN started_at>=unixepoch()-7776000 THEN 0.5 ELSE 0.1 END)) w \
          FROM playback_events WHERE user_id=? AND kind='full' \
            AND started_at>=unixepoch()-31536000 GROUP BY recording_id), \
        seeds AS (SELECT r.id,r.title, \
          (CASE WHEN v.reaction='like' THEN 8.0 ELSE 0.0 END \
            +COALESCE(p.w,0.0)) weight FROM recordings r \
          LEFT JOIN plays p ON p.recording_id=r.id \
          LEFT JOIN recording_reactions v ON v.recording_id=r.id \
            AND v.user_id=? WHERE COALESCE(v.reaction,'')<>'dislike') \
        SELECT s.title,s.weight,COALESCE((SELECT json_group_array( \
            json_object('name',c.name,'mbid',c.mbid)) FROM ( \
          SELECT a.name,m.mbid FROM recording_artists ra \
          JOIN artists a ON a.id=ra.artist_id LEFT JOIN catalog_metadata m \
            ON m.entity_type='artist' AND m.entity_id=a.id \
          WHERE ra.recording_id=s.id ORDER BY ra.position) c),'[]') artists \
        FROM seeds s WHERE weight>0 ORDER BY weight DESC,id LIMIT 100",
    )
    .bind(user)
    .bind(user)
    .fetch_all(pool)
    .await?;
    let mut artists: HashMap<String, ArtistAffinity> = HashMap::new();
    let mut tracks = Vec::new();
    for row in rows {
        add_seed(
            &mut artists,
            &mut tracks,
            &row.title,
            &row.artists,
            row.weight,
        );
    }
    let external = crate::db::discovery::external_likes(pool, user).await?;
    for data in external {
        add_seed(&mut artists, &mut tracks, &data.title, &data.artists, 8.0);
    }
    let followed: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT a.name,m.mbid FROM artists a JOIN json_each(?) j \
        ON j.value=a.id LEFT JOIN catalog_metadata m \
        ON m.entity_type='artist' AND m.entity_id=a.id",
    )
    .bind(Json(&preferences.artist_ids))
    .fetch_all(pool)
    .await?;
    for (name, mbid) in followed {
        let key = mbid.clone().unwrap_or_else(|| name.to_lowercase());
        artists
            .entry(key)
            .and_modify(|a| a.weight = (a.weight + 12.0).min(64.0))
            .or_insert(ArtistAffinity {
                name,
                mbid,
                weight: 12.0,
            });
    }
    let mut artists: Vec<_> = artists.into_values().collect();
    artists.sort_by(|a, b| {
        b.weight
            .total_cmp(&a.weight)
            .then_with(|| a.name.cmp(&b.name))
    });
    artists.truncate(20);
    tracks.sort_by(|a, b| {
        b.weight
            .total_cmp(&a.weight)
            .then_with(|| a.artist.cmp(&b.artist))
            .then_with(|| a.title.cmp(&b.title))
    });
    let mut seen = std::collections::HashSet::new();
    tracks.retain(|track| {
        seen.insert((track.artist.to_lowercase(), track.title.to_lowercase()))
    });
    tracks.truncate(10);
    Ok(Profile {
        preferences,
        artists,
        tracks,
    })
}

/// Repeated observations have diminishing influence; seeds retain Unicode.
fn add_seed(
    artists: &mut HashMap<String, ArtistAffinity>,
    tracks: &mut Vec<TrackSeed>,
    title: &str,
    credits: &[Credit],
    weight: f64,
) {
    for credit in credits {
        let key = credit
            .mbid
            .clone()
            .unwrap_or_else(|| credit.name.to_lowercase());
        let contribution = weight.min(16.0) / (credits.len().max(1) as f64);
        artists
            .entry(key)
            .and_modify(|a| {
                a.weight = (a.weight + contribution).min(64.0);
                if a.mbid.is_none() {
                    a.mbid = credit.mbid.clone();
                }
            })
            .or_insert(ArtistAffinity {
                name: credit.name.clone(),
                mbid: credit.mbid.clone(),
                weight: contribution,
            });
    }
    if let Some(artist) = credits.first() {
        tracks.push(TrackSeed {
            title: title.into(),
            artist: artist.name.clone(),
            weight: weight.min(16.0),
        });
    }
}

// Keep the dynamic mix and the persisted Rediscover feed in sync.
macro_rules! rediscover_filter {
    () => {
        "v.reaction='like' AND NOT EXISTS (
            SELECT 1 FROM playback_events h WHERE h.user_id=v.user_id
            AND h.recording_id=r.id AND h.kind='full'
            AND h.started_at>=unixepoch()-2592000)"
    };
}

/// Resolve the current account's Rediscover mix in a single snapshot.
pub(crate) async fn rediscover(
    pool: &SqlitePool,
    user: i64,
) -> Result<Vec<RecordingWithRelease>, sqlx::Error> {
    let query = concat!(
        "SELECT r.*, ",
        representative_release_sql!(),
        " FROM recording_reactions v
        JOIN client_recordings r ON r.id=v.recording_id
        WHERE v.user_id=? AND ",
        rediscover_filter!(),
        " AND r.has_audio
        ORDER BY v.changed_at_ms DESC, v.recording_id DESC LIMIT 40"
    );
    sqlx::query_as(query).bind(user).fetch_all(pool).await
}

/// Return up to 40 unheard recordings with audio for the current account.
///
/// Give each main artist one slot before repeating artists. After that,
/// artists with a positive signal get two slots per round.
pub(crate) async fn unheard(
    pool: &SqlitePool,
    user: i64,
) -> Result<Vec<RecordingWithRelease>, sqlx::Error> {
    sqlx::query_as(concat!(
        "WITH played AS (
            SELECT DISTINCT recording_id FROM playback_events
            WHERE user_id = ?1 AND kind = 'full'
        ), signals AS (
            SELECT p.recording_id, 1 AS weight FROM played p
            WHERE NOT EXISTS (
                SELECT 1 FROM recording_reactions v
                WHERE v.user_id = ?1 AND v.recording_id = p.recording_id
                    AND v.reaction = 'dislike'
            )
            UNION ALL
            SELECT recording_id, 8 FROM recording_reactions
            WHERE user_id = ?1 AND reaction = 'like'
        ), affinity AS (
            SELECT a.artist_id, SUM(s.weight) AS weight
            FROM signals s JOIN recording_artists a
                ON a.recording_id = s.recording_id AND a.position = 0
            GROUP BY a.artist_id
        ), eligible AS (
            SELECT r.id, COALESCE(f.weight, 0) AS weight,
                ROW_NUMBER() OVER (
                    PARTITION BY a.artist_id
                    ORDER BY v.reaction IS 'like' DESC, r.id
                ) AS artist_position
            FROM recordings r
            LEFT JOIN recording_artists a
                ON a.recording_id = r.id AND a.position = 0
            LEFT JOIN affinity f ON f.artist_id = a.artist_id
            LEFT JOIN recording_reactions v
                ON v.user_id = ?1 AND v.recording_id = r.id
            LEFT JOIN played p ON p.recording_id = r.id
            WHERE p.recording_id IS NULL AND v.reaction IS NOT 'dislike'
                AND EXISTS (
                    SELECT 1 FROM playable_audio_files af WHERE af.recording_id = r.id
                )
        ), picked AS MATERIALIZED (
            SELECT id, weight, artist_position,
                CASE WHEN artist_position = 1 THEN 0
                     WHEN weight > 0 THEN artist_position / 2
                     ELSE artist_position - 1 END AS round
            FROM eligible
            ORDER BY round, artist_position, weight DESC, id
            LIMIT 40
        )
        SELECT r.*, ",
        representative_release_sql!(),
        " FROM picked p JOIN client_recordings r ON r.id = p.id
        ORDER BY p.round, p.artist_position, p.weight DESC, p.id",
    ))
    .bind(user)
    .fetch_all(pool)
    .await
}

/// A live, account-scoped mix backed by listening or artist reactions.
#[derive(serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum PersonalMix {
    MostPlayed,
    OnRepeat,
    FavoriteArtists,
}

/// Select up to 40 playable recordings without including disliked tracks.
pub(crate) async fn personal_mix(
    pool: &SqlitePool,
    user: i64,
    mix: PersonalMix,
) -> Result<Vec<RecordingWithRelease>, sqlx::Error> {
    let (days, filter, order) = match mix {
        PersonalMix::MostPlayed => {
            (90, "p.plays > 0", "p.plays DESC, p.latest DESC, r.id")
        }
        PersonalMix::OnRepeat => (
            14,
            "p.days >= 2",
            "p.days DESC, p.latest DESC, p.plays DESC, r.id",
        ),
        PersonalMix::FavoriteArtists => (
            0,
            "EXISTS (SELECT 1 FROM recording_artists a
             JOIN artist_reactions v ON v.artist_id = a.artist_id
             WHERE a.recording_id = r.id AND v.user_id = ?1
                 AND v.reaction = 'like')",
            "p.latest IS NOT NULL, p.latest, r.id",
        ),
    };
    let query = format!(
        concat!(
        "WITH plays AS (
           SELECT recording_id, count(*) AS plays,
               count(DISTINCT date(started_at, 'unixepoch')) AS days,
               max(started_at) AS latest
           FROM playback_events WHERE user_id = ?1 AND kind = 'full'
               AND (?2 = 0 OR started_at >= unixepoch() - ?2 * 86400)
           GROUP BY recording_id
         )
         SELECT r.*, ",
        representative_release_sql!(),
        " FROM client_recordings r LEFT JOIN plays p ON p.recording_id = r.id
         WHERE r.has_audio AND {} AND NOT EXISTS (
             SELECT 1 FROM recording_reactions v WHERE v.user_id = ?1
               AND v.recording_id = r.id AND v.reaction = 'dislike')
         ORDER BY {} LIMIT 40",
    ),
        filter, order
    );
    sqlx::query_as(sqlx::AssertSqlSafe(query))
        .bind(user)
        .bind(days)
        .fetch_all(pool)
        .await
}

/// Bounded candidate pool; SQL first favors related artists before rotation.
pub(crate) async fn local(
    pool: &SqlitePool,
    user: i64,
    profile: &Profile,
    rediscover: bool,
) -> Result<Vec<Suggestion>, sqlx::Error> {
    let query = concat!(
        "SELECT r.id,r.title,m.mbid, \
        COALESCE((SELECT json_group_array(json_object( \
          'name',c.name,'mbid',c.mbid)) FROM (SELECT a.name,am.mbid \
          FROM recording_artists ra JOIN artists a ON a.id=ra.artist_id \
          LEFT JOIN catalog_metadata am ON am.entity_type='artist' \
            AND am.entity_id=a.id WHERE ra.recording_id=r.id \
          ORDER BY ra.position) c),'[]') artists \
        FROM recordings r LEFT JOIN catalog_metadata m \
          ON m.entity_type='recording' AND m.entity_id=r.id \
        LEFT JOIN recording_reactions v ON v.recording_id=r.id \
          AND v.user_id=? WHERE COALESCE(v.reaction,'')<>'dislike' \
          AND (?=0 OR (",
        rediscover_filter!(),
        ")) \
          AND (?=1 OR (COALESCE(v.reaction,'')<>'like' AND NOT EXISTS( \
            SELECT 1 FROM playback_events h WHERE h.user_id=? \
            AND h.recording_id=r.id AND h.kind='full' \
            AND h.started_at>=unixepoch()-604800))) \
        ORDER BY COALESCE((SELECT SUM(CAST(json_extract(j.value, \
          '$.weight') AS REAL)) FROM recording_artists ra \
          JOIN artists a ON a.id=ra.artist_id JOIN json_each(?) j \
          ON a.name=json_extract(j.value,'$.name') \
          WHERE ra.recording_id=r.id),0) DESC, \
          ((r.id*1103515245+?+unixepoch()/86400)%2147483647) LIMIT 1000"
    );
    let rows: Vec<LocalRow> = sqlx::query_as(query)
        .bind(user)
        .bind(rediscover)
        .bind(rediscover)
        .bind(user)
        .bind(Json(&profile.artists))
        .bind(user)
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|r| Suggestion {
            candidate: CandidateData {
                kind: CandidateKind::Recording,
                title: r.title,
                artists: r.artists,
                mbid: r.mbid,
                provider: "local".into(),
                external_id: format!("recording:{}", r.id),
                url: None,
                release_date: None,
                release_title: None,
                duration_ms: None,
            },
            weight: 1.0,
            reasons: vec![
                if rediscover {
                    "A favorite not played fully in 30 days"
                } else {
                    "From the shared library"
                }
                .into(),
            ],
        })
        .collect())
}

/// One bounded local catalog row with ordered display credits.
#[derive(sqlx::FromRow)]
struct LocalRow {
    /// Recording ID used only for a stable provider identity.
    id: i64,
    /// Current title.
    title: String,
    /// Confirmed external UUID if one exists.
    mbid: Option<String>,
    /// Ordered artist identities.
    #[sqlx(json)]
    artists: Vec<Credit>,
}

/// Rank effective track genres by personal signals, with library fallback.
pub(crate) async fn picks_genres(
    pool: &SqlitePool,
    user: i64,
) -> Result<Vec<(String, f64)>, sqlx::Error> {
    sqlx::query_as(
        "WITH plays AS (
           SELECT recording_id, min(6.0, sum(CASE
               WHEN started_at >= unixepoch()-2592000 THEN 1.0 ELSE 0.3 END)) w
           FROM playback_events WHERE user_id=?1 AND kind='full'
             AND started_at >= unixepoch()-7776000 GROUP BY recording_id
         ), signals AS (
           SELECT recording_id, w FROM plays
           UNION ALL SELECT recording_id, 7.0 FROM recording_reactions
             WHERE user_id=?1 AND reaction='like'
           UNION ALL SELECT a.recording_id, 1.5 FROM recording_artists a
             JOIN artist_reactions v ON v.artist_id=a.artist_id
             WHERE v.user_id=?1 AND v.reaction='like'
           UNION ALL SELECT DISTINCT t.recording_id, 0.75 FROM release_tracks t
             JOIN release_reactions v ON v.release_id=t.release_id
             WHERE v.user_id=?1 AND v.reaction='like'
         ), weighted AS (
           SELECT s.recording_id AS id, min(9.0, sum(s.w)) AS weight
           FROM signals s
           WHERE NOT EXISTS (SELECT 1 FROM recording_reactions v
             WHERE v.user_id=?1 AND v.reaction='dislike'
               AND v.recording_id=s.recording_id)
           GROUP BY s.recording_id
         )
         SELECT g.name_key, min(64.0, sum(coalesce(s.weight,0.0))) AS weight
         FROM playable_recording_genres pg JOIN genres g ON g.id=pg.genre_id
         LEFT JOIN weighted s ON s.id=pg.recording_id
         WHERE length(g.name_key) <= 64
         GROUP BY g.id ORDER BY weight DESC, count(*) DESC, g.name_key LIMIT 24",
    )
    .bind(user).fetch_all(pool).await
}

/// A playable track can identify an unlinked artist for radio. Skip dislikes
/// and unavailable files even when they still contribute to listening history.
macro_rules! unlinked_tracks {
    () => { "
    SELECT a.id, a.name, r.title, av.reaction AS reaction
    FROM artists a
    LEFT JOIN catalog_metadata m ON m.entity_type='artist' AND m.entity_id=a.id
    LEFT JOIN artist_reactions av ON av.artist_id=a.id AND av.user_id=?1
    JOIN recording_artists ra ON ra.artist_id=a.id
    JOIN recordings r ON r.id=ra.recording_id
    LEFT JOIN recording_reactions rv ON rv.recording_id=r.id AND rv.user_id=?1
    WHERE m.mbid IS NULL AND av.reaction IS NOT 'dislike'
      AND rv.reaction IS NOT 'dislike'
      AND EXISTS (SELECT 1 FROM playable_audio_files f WHERE f.recording_id=r.id)" };
}

/// Status checks need only the first eligible credit, without ranking or HTTP.
pub(crate) async fn has_lookup_track(
    pool: &SqlitePool,
    user: i64,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(concat!("SELECT EXISTS(", unlinked_tracks!(), ")"))
        .bind(user)
        .fetch_one(pool)
        .await
}

/// Prefer familiar artists and their highest-ranked tracks. Sample ties so
/// a cold library isn't permanently stuck on the first unrecognized names.
pub(crate) async fn lookup_tracks(
    pool: &SqlitePool,
    user: i64,
    profile: &Profile,
) -> Result<Vec<TrackSeed>, sqlx::Error> {
    let artists: Vec<_> = profile
        .artists
        .iter()
        .filter(|a| a.mbid.is_none())
        .collect();
    // SQLite takes the title from the row with the single max() per artist.
    let rows: Vec<(String, String, f64)> = sqlx::query_as(concat!(
        "WITH candidates AS (",
        unlinked_tracks!(),
        "),
         affinities AS MATERIALIZED (
           SELECT value->>'name' AS name, value->>'weight' AS weight
           FROM json_each(?2)
         ), tracks AS MATERIALIZED (
           SELECT value->>'artist' AS artist, value->>'title' AS title,
                  value->>'weight' AS weight FROM json_each(?3)
         )
         SELECT c.name, c.title,
                coalesce(a.weight,0.0) +
                CASE WHEN c.reaction='like' THEN 14.0 ELSE 0.0 END AS score
         FROM candidates c
         LEFT JOIN affinities a ON a.name=c.name
         LEFT JOIN tracks t ON t.artist=c.name AND t.title=c.title
         GROUP BY c.id
         ORDER BY score DESC, max(coalesce(t.weight,0.0)) DESC, random() LIMIT 10"
    ))
    .bind(user)
    .bind(Json(artists))
    .bind(Json(&profile.tracks))
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(artist, title, weight)| TrackSeed {
            artist,
            title,
            weight,
        })
        .collect())
}

/// Linked library artists and the account's explicit artist/release signals.
pub(crate) async fn picks_artists(
    pool: &SqlitePool,
    user: i64,
) -> Result<Vec<ArtistAffinity>, sqlx::Error> {
    let rows: Vec<(String, Option<String>, f64)> = sqlx::query_as(
        "WITH albums AS (
           SELECT a.artist_id, min(9.0, sum(CASE v.reaction
               WHEN 'like' THEN 3.0 ELSE -2.0 END)) AS w
           FROM release_artists a
           JOIN release_reactions v ON v.release_id=a.release_id AND v.user_id=?1
           GROUP BY a.artist_id
         )
         SELECT a.name,m.mbid,
           CASE v.reaction WHEN 'like' THEN 14.0 WHEN 'dislike' THEN -40.0
                ELSE 0.0 END + coalesce(albums.w,0.0) AS weight
         FROM artists a
         JOIN catalog_metadata m ON m.entity_type='artist' AND m.entity_id=a.id
         LEFT JOIN artist_reactions v ON v.artist_id=a.id AND v.user_id=?1
         LEFT JOIN albums ON albums.artist_id=a.id
         WHERE m.mbid IS NOT NULL AND (
           v.reaction IS NOT NULL OR albums.w IS NOT NULL OR EXISTS (
             SELECT 1 FROM recording_artists credit JOIN playable_audio_files f
               ON f.recording_id=credit.recording_id
             WHERE credit.artist_id=a.id
           )
         )
         ORDER BY (v.reaction IS NOT NULL OR albums.w IS NOT NULL) DESC,
                  weight DESC, a.id LIMIT 100",
    )
    .bind(user).fetch_all(pool).await?;
    Ok(rows
        .into_iter()
        .map(|(name, mbid, weight)| ArtistAffinity { name, mbid, weight })
        .collect())
}

#[cfg(test)]
mod tests {
    //! Personal signals, onboarding, bounded repeats and offline generation.
    use super::*;
    use crate::db::discovery::tests::{generated, setup, suggestion};

    #[tokio::test]
    async fn lookup_prefers_favorite_tracks_and_skips_unusable_credits() {
        let (_dir, pool) = setup().await;
        assert!(!has_lookup_track(&pool, 1).await.unwrap());
        sqlx::raw_sql(
            "INSERT INTO audio_files(recording_id,path,format)
             VALUES (1,'/a','flac'),(2,'/b','flac'),(3,'/c','flac');
             INSERT INTO recording_reactions(user_id,recording_id,reaction)
             VALUES (1,2,'like');
             INSERT INTO artist_reactions(user_id,artist_id,reaction)
             VALUES (1,2,'dislike');",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert!(has_lookup_track(&pool, 1).await.unwrap());
        let profile = profile(&pool, 1).await.unwrap();
        let tracks = lookup_tracks(&pool, 1, &profile).await.unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].title, "Группа крови");
        assert!(tracks[0].weight > 0.0);
        sqlx::query("UPDATE catalog_metadata SET mbid=? WHERE entity_type='artist' AND entity_id=1")
            .bind(crate::db::discovery::tests::MBID)
            .execute(&pool).await.unwrap();
        assert!(!has_lookup_track(&pool, 1).await.unwrap());
        assert!(lookup_tracks(&pool, 1, &profile).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn preference_order_survives_artist_deletion_and_stale_edits() {
        let (_dir, pool) = setup().await;
        sqlx::query("INSERT INTO artists (id,name) VALUES (3,'Third')")
            .execute(&pool)
            .await
            .unwrap();
        let initial = Preferences {
            version: 0,
            artist_ids: vec![2, 3, 1],
            tags: vec!["rock".into()],
        };
        let saved = set_preferences(&pool, 1, initial).await.unwrap();
        assert_eq!(preferences(&pool, 1).await.unwrap().artist_ids, [2, 3, 1]);
        sqlx::query("DELETE FROM artists WHERE id=3")
            .execute(&pool)
            .await
            .unwrap();
        let current = preferences(&pool, 1).await.unwrap();
        assert_eq!(current.version, saved.version + 1);
        assert_eq!(current.artist_ids, [2, 1]);
        assert_eq!(current.tags, ["rock"]);
        assert!(matches!(
            set_preferences(&pool, 1, saved).await,
            Err(DiscoveryError::Conflict)
        ));
        let unchanged = set_preferences(&pool, 1, current).await.unwrap();
        assert_eq!(unchanged.version, 2);
        let cleared = set_preferences(
            &pool,
            1,
            Preferences {
                artist_ids: vec![],
                ..unchanged
            },
        )
        .await
        .unwrap();
        assert_eq!(cleared.version, 3);
        assert!(preferences(&pool, 1).await.unwrap().artist_ids.is_empty());
        pool.close().await;
    }

    /// History belongs to its account and short plays never create negatives.
    #[tokio::test]
    async fn builds_profile_from_likes_follows_full_plays_and_external_likes()
    {
        let (_dir, pool) = setup().await;
        sqlx::query(
            "INSERT INTO recording_reactions \
            (user_id,recording_id,reaction) \
            VALUES (1,1,'like')",
        )
        .execute(&pool)
        .await
        .unwrap();
        for index in 0..20 {
            sqlx::query(
                "INSERT INTO playback_events \
                (user_id,event_id,recording_id,reported_recording_id,title,started_at,listened_ms,kind) \
                VALUES (1,?,2,2,'Track',unixepoch(),1000,'full')",
            )
            .bind(format!("repeat-{index}"))
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO playback_events \
            (user_id,event_id,recording_id,reported_recording_id,title,started_at,listened_ms,kind) \
            VALUES (1,'preview',3,3,'Track',unixepoch(),100,'short')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let first = profile(&pool, 1).await.unwrap();
        assert_eq!(first.artists.len(), 1);
        assert_eq!(first.artists[0].name, "Кино");
        assert!(first.artists[0].weight <= 24.0);
        assert!(profile(&pool, 2).await.unwrap().artists.is_empty());
        let prefs = set_preferences(
            &pool,
            1,
            Preferences {
                version: 0,
                artist_ids: vec![2],
                tags: vec![" Русский рок ".into()],
            },
        )
        .await
        .unwrap();
        assert_eq!(prefs.tags, vec!["Русский рок"]);
        assert_eq!(prefs.version, 1);
        assert_eq!(
            set_preferences(&pool, 1, prefs.clone())
                .await
                .unwrap()
                .version,
            1
        );
        assert!(matches!(
            set_preferences(
                &pool,
                1,
                Preferences {
                    version: 0,
                    artist_ids: vec![],
                    tags: vec![]
                }
            )
            .await,
            Err(DiscoveryError::Conflict)
        ));
        let job = crate::db::discovery::admit(
            &pool,
            1,
            &crate::discovery::FeedRequest::PlaylistSearch {
                query: "Test music".into(),
            },
            0,
        )
        .await
        .unwrap()
        .job;
        let mut item =
            suggestion("listenbrainz", "external", "New track", None);
        item.candidate.artists[0].name = "New artist".into();
        crate::db::discovery::complete(&pool, &job, generated(vec![item]))
            .await
            .unwrap();
        let id = crate::db::discovery::contents(&pool, 1, job.feed_id)
            .await
            .unwrap()
            .1[0]
            .id;
        crate::db::discovery::feedback(
            &pool,
            1,
            id,
            crate::discovery::Feedback {
                version: 0,
                reaction: Some(crate::library::reactions::Reaction::Like),
                hidden: false,
                wanted: true,
            },
        )
        .await
        .unwrap();
        let after = profile(&pool, 1).await.unwrap();
        assert!(after.artists.iter().any(|a| a.name == "Other"));
        assert!(after.tracks.iter().any(|a| a.artist == "New artist"));
        let candidates = local(&pool, 1, &after, false).await.unwrap();
        assert_eq!(candidates.len(), 1);
        pool.close().await;
    }

    /// Rediscovery excludes recently played favorites without reading files.
    #[tokio::test]
    async fn rediscovery_uses_full_listens_and_rejects_invalid_onboarding() {
        let (_dir, pool) = setup().await;
        sqlx::query(
            "INSERT INTO recording_reactions \
            (user_id,recording_id,reaction,changed_at_ms) VALUES \
            (1,1,'like',unixepoch()*1000),(1,2,'like',unixepoch()*1000)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO playback_events \
            (user_id,event_id,recording_id,reported_recording_id,title,started_at,listened_ms,kind) \
            VALUES (1,'recent',2,2,'Track',unixepoch(),1000,'full')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let profile = profile(&pool, 1).await.unwrap();
        let items = local(&pool, 1, &profile, true).await.unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].candidate.external_id, "recording:1");
        for input in [
            Preferences {
                version: 0,
                artist_ids: vec![999],
                tags: vec![],
            },
            Preferences {
                version: 0,
                artist_ids: vec![1, 1],
                tags: vec![],
            },
            Preferences {
                version: 0,
                artist_ids: vec![],
                tags: vec!["РОК".into(), "рок".into()],
            },
        ] {
            assert!(matches!(
                set_preferences(&pool, 1, input).await,
                Err(DiscoveryError::Invalid(_))
            ));
        }
        assert_eq!(preferences(&pool, 1).await.unwrap().version, 0);
        pool.close().await;
    }
}
