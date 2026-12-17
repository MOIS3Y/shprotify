//! Bounded, account-scoped batches of playable recordings for personal radio.

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

use axum::{
    Json,
    extract::{DefaultBodyLimit, FromRef, State, rejection::JsonRejection},
    http::header,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, ErrorResponse};
use crate::{
    audio, auth::CurrentUser, db, jobs::audio_analysis::AnalysisService,
};

/// Share the same filesystem roots as authenticated audio streaming.
#[derive(Clone)]
struct WaveState {
    pool: SqlitePool,
    roots: Arc<Vec<PathBuf>>,
    analysis: AnalysisService,
    storage: Option<crate::imports::storage::Storage>,
}

impl FromRef<WaveState> for SqlitePool {
    fn from_ref(state: &WaveState) -> Self {
        state.pool.clone()
    }
}

/// Mount the authenticated recommendation endpoint.
pub(super) fn router(
    pool: SqlitePool,
    roots: Arc<Vec<PathBuf>>,
    analysis: AnalysisService,
    storage: Option<crate::imports::storage::Storage>,
) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(next_wave_tracks))
        .layer(DefaultBodyLimit::max(8192))
        .with_state(WaveState {
            pool,
            roots,
            analysis,
            storage,
        })
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct WaveRequest {
    /// Maximum number of distinct recordings to return.
    #[schema(minimum = 1, maximum = 20)]
    limit: usize,
    /// Catalog format labels understood by the requesting player.
    #[schema(max_items = 32)]
    formats: Vec<String>,
    /// Positive IDs to omit, for example recordings already queued.
    #[schema(max_items = 100)]
    exclude_ids: Vec<i64>,
    /// Distinct recent selections, newest first. Eligible as a fallback.
    #[schema(max_items = 100)]
    recent_ids: Vec<i64>,
    /// Last queued recording. Its primary artist guides the first transition.
    #[schema(minimum = 1)]
    after_recording_id: Option<i64>,
}

#[derive(Serialize, ToSchema)]
struct WaveBatch {
    /// Ordered candidates, possibly empty if no eligible audio is available.
    items: Vec<WaveTrack>,
}

#[derive(Serialize, ToSchema)]
struct WaveTrack {
    /// Catalog recording chosen for this batch.
    recording_id: i64,
    /// Compatible source available at selection time.
    file_id: i64,
}

/// Choose tracks from the local catalog using this account's listening
/// history and reactions. Prefer a different primary artist among fresh
/// candidates, including at the boundary with an existing queue. The request
/// does not modify playback or history.
#[utoipa::path(post, path = "/me/wave/next", tag = "Recommendations",
    operation_id = "next_wave_tracks", request_body = WaveRequest,
    security(("personal_key" = [])), responses(
        (status = 200, body = WaveBatch, description = "Playable suggestions"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn next_wave_tracks(
    CurrentUser(user): CurrentUser,
    State(state): State<WaveState>,
    input: Result<Json<WaveRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(input) = input?;
    if !(1..=20).contains(&input.limit)
        || input.after_recording_id.is_some_and(|id| id <= 0)
        || input.formats.len() > 32
        || input.formats.iter().any(|format| {
            format.is_empty()
                || format.len() > 32
                || !format.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'-' | b'_')
                })
        })
        || [&input.exclude_ids, &input.recent_ids]
            .iter()
            .any(|ids| ids.len() > 100 || ids.iter().any(|&id| id <= 0))
    {
        return Err(ApiError::Validation(
            "Invalid wave limit, audio formats or recording IDs",
        ));
    }
    let mut items = Vec::new();
    if !input.formats.is_empty() && !state.roots.is_empty() {
        if let Some(disk) = &state.storage {
            disk.refresh(&state.pool).await?;
        }
        let recent =
            input
                .recent_ids
                .into_iter()
                .fold(Vec::new(), |mut unique, id| {
                    if !unique.contains(&id) {
                        unique.push(id);
                    }
                    unique
                });
        let mut candidates = db::wave::candidates(
            &state.pool,
            user.id,
            &input.formats,
            &input.exclude_ids,
            &recent,
        )
        .await?;
        if let Some(models) = state.analysis.models()
            && let Err(error) = db::wave::rerank(
                &state.pool,
                user.id,
                &models.embedding,
                input.after_recording_id,
                recent.len() + input.exclude_ids.len(),
                &mut candidates,
            )
            .await
        {
            tracing::warn!(%error, "Cannot apply neural My Wave ranking");
        }
        let previous_artist = match input.after_recording_id {
            Some(id) => db::wave::primary_artist(&state.pool, id).await?,
            None => None,
        };
        items = arrange(
            &state,
            &input.formats,
            &candidates,
            input.limit,
            previous_artist,
        )
        .await?;
    }
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(WaveBatch { items }),
    )
        .into_response())
}

/// Keep the score order as the tie-breaker within each recency tier.
/// Buffer verified tracks when a different artist might still be available.
async fn arrange(
    state: &WaveState,
    formats: &[String],
    candidates: &[db::wave::Candidate],
    limit: usize,
    mut previous_artist: Option<i64>,
) -> Result<Vec<WaveTrack>, ApiError> {
    let (fresh, cooldown) =
        candidates.split_at(candidates.partition_point(|track| track.fresh));
    let mut items = Vec::with_capacity(limit);
    for (prefer_variety, mut unverified) in [(true, fresh), (false, cooldown)]
    {
        let mut ready = VecDeque::new();
        while items.len() < limit {
            let alternative = |artist| {
                !prefer_variety
                    || previous_artist.is_none()
                    || previous_artist != artist
            };
            let next = ready
                .iter()
                .position(|&(artist, _)| alternative(artist))
                .or_else(|| {
                    (!unverified
                        .iter()
                        .any(|track| alternative(track.artist_id)))
                    .then_some(0)
                });
            if let Some((artist, track)) =
                next.and_then(|index| ready.remove(index))
            {
                previous_artist = artist;
                items.push(track);
            } else if !unverified.is_empty() {
                let needed = limit - items.len();
                let batch = if ready.is_empty() { needed } else { 24 };
                // Deferred tracks all share the previous artist.
                ready.truncate(needed);
                let (chunk, rest) =
                    unverified.split_at(unverified.len().min(batch));
                unverified = rest;
                let ids: Vec<_> = chunk.iter().map(|track| track.id).collect();
                let files =
                    db::wave::files(&state.pool, &ids, formats).await?;
                let ordered = chunk.to_vec();
                let roots = state.roots.clone();
                ready.extend(
                    tokio::task::spawn_blocking(move || {
                        available(&roots, &ordered, files)
                    })
                    .await
                    .map_err(anyhow::Error::from)?,
                );
            } else {
                break;
            }
        }
    }
    Ok(items)
}

/// A recording has a single source. Skip a stale or substituted file
/// even if it disappeared between the last check and this request.
fn available(
    roots: &[PathBuf],
    ordered: &[db::wave::Candidate],
    files: Vec<db::wave::WaveFile>,
) -> Vec<(Option<i64>, WaveTrack)> {
    let paths: HashMap<_, _> = files
        .into_iter()
        .map(|file| (file.recording_id, file))
        .collect();
    ordered
        .iter()
        .filter_map(|candidate| {
            let source = paths.get(&candidate.id)?;
            let opened = audio::open_indexed(
                roots,
                Path::new(&source.path),
                source.state.as_deref(),
                source.sha256.as_deref(),
            )
            .ok()?;
            let file_id = (opened.size > 0).then_some(source.id)?;
            Some((
                candidate.artist_id,
                WaveTrack {
                    recording_id: candidate.id,
                    file_id,
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router,
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    struct Fixture {
        _dir: tempfile::TempDir,
        router: Router,
        pool: SqlitePool,
        alice: String,
        bob: String,
    }

    impl Fixture {
        async fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let pool = db::connect(&root.join("catalog.db")).await.unwrap();
            let alice = crate::auth::token().unwrap();
            let bob = crate::auth::token().unwrap();
            for (name, token) in [("alice", &alice), ("bob", &bob)] {
                db::users::create(&pool, name, &crate::auth::digest(token))
                    .await
                    .unwrap();
            }
            sqlx::raw_sql(
                "INSERT INTO artists (id, name) VALUES (1,'A'),(2,'B'),(3,'C');
                 INSERT INTO recordings (id,title) VALUES
                    (1,'One'),(2,'Two'),(3,'Three'),(4,'Four'),(5,'Five'),
                    (6,'Six'),(7,'Seven');
                 INSERT INTO recording_artists VALUES
                    (1,1,0),(2,1,0),(3,2,0),(4,2,0),(5,3,0),(6,3,0);",
            ).execute(&pool).await.unwrap();
            for (file, id, format, exists) in [
                (1, 1, "flac", true),
                (2, 2, "flac", true),
                (3, 3, "flac", true),
                (5, 4, "flac", true),
                (6, 5, "mp3", true),
                (7, 6, "flac", true),
                (8, 7, "flac", false),
            ] {
                let path = root.join(format!("audio-{file}"));
                if exists {
                    std::fs::write(&path, b"fixture").unwrap();
                }
                sqlx::query(
                    "INSERT INTO audio_files
                    (id,recording_id,path,format) VALUES (?,?,?,?)",
                )
                .bind(file)
                .bind(id)
                .bind(path.to_str().unwrap())
                .bind(format)
                .execute(&pool)
                .await
                .unwrap();
            }
            let router = router(
                pool.clone(),
                Arc::new(vec![root]),
                AnalysisService::disabled(&pool),
                None,
            )
            .split_for_parts()
            .0;
            Self {
                _dir: dir,
                router,
                pool,
                alice,
                bob,
            }
        }

        async fn batch(
            &self,
            token: Option<&str>,
            limit: usize,
            excluded: &[i64],
            recent: &[i64],
        ) -> (StatusCode, Value) {
            self.batch_after(token, limit, excluded, recent, None).await
        }

        async fn batch_after(
            &self,
            token: Option<&str>,
            limit: usize,
            excluded: &[i64],
            recent: &[i64],
            after: Option<i64>,
        ) -> (StatusCode, Value) {
            let mut body = json!({
                "limit": limit, "formats": ["flac"],
                "exclude_ids": excluded, "recent_ids": recent
            });
            if let Some(after) = after {
                body["after_recording_id"] = json!(after);
            }
            let mut request = Request::post("/me/wave/next")
                .header(header::CONTENT_TYPE, "application/json");
            if let Some(token) = token {
                request = request
                    .header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
            let response = self
                .router
                .clone()
                .oneshot(request.body(Body::from(body.to_string())).unwrap())
                .await
                .unwrap();
            let status = response.status();
            if status.is_success() {
                assert_eq!(
                    response.headers()[header::CACHE_CONTROL],
                    "private, no-store"
                );
            }
            let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
            (status, serde_json::from_slice(&bytes).unwrap())
        }
    }

    #[tokio::test]
    async fn skips_substituted_audio_before_the_next_check() {
        let f = Fixture::new().await;
        sqlx::query("INSERT INTO audio_file_hashes VALUES(1,?)")
            .bind(crate::auth::digest("original"))
            .execute(&f.pool)
            .await
            .unwrap();
        let (status, batch) = f.batch(Some(&f.alice), 20, &[], &[]).await;
        assert_eq!(status, StatusCode::OK);
        let tracks = batch["items"].as_array().unwrap();
        assert!(!tracks.is_empty());
        assert!(tracks.iter().all(|t| t["recording_id"] != 1));
    }

    #[tokio::test]
    async fn cold_start_diversifies_and_checks_the_actual_source() {
        let f = Fixture::new().await;
        assert_eq!(
            f.batch(None, 3, &[], &[]).await.0,
            StatusCode::UNAUTHORIZED
        );
        let (status, batch) = f.batch(Some(&f.alice), 5, &[], &[]).await;
        assert_eq!(status, StatusCode::OK);
        let items = batch["items"].as_array().unwrap();
        let ids: Vec<_> = items
            .iter()
            .map(|track| track["recording_id"].as_i64().unwrap())
            .collect();
        let artist = |id| if id == 6 { 3 } else { (id + 1) / 2 };
        assert_eq!(
            ids[..3]
                .iter()
                .map(|&id| artist(id))
                .collect::<std::collections::HashSet<_>>()
                .len(),
            3
        );
        assert!(
            ids.contains(&1)
                && ids.contains(&2)
                && ids.contains(&3)
                && ids.contains(&4)
                && ids.contains(&6)
        );
        assert_eq!(
            items.iter().find(|item| item["recording_id"] == 4).unwrap()["file_id"],
            5
        );
        assert_eq!(
            f.batch(Some(&f.alice), 21, &[], &[]).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }

    #[tokio::test]
    async fn wave_switches_artists_after_the_queue_tail() {
        let f = Fixture::new().await;
        sqlx::query(
            "INSERT INTO recording_reactions VALUES
            (1,2,'like',CAST(round(unixepoch('subsec') * 1000) AS INTEGER))",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        // Track 2 otherwise ranks first. Track 4 has playable audio.
        let (status, batch) = f
            .batch_after(Some(&f.alice), 2, &[1, 3, 5, 6], &[], Some(1))
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            batch["items"],
            json!([
                {"recording_id": 4, "file_id": 5},
                {"recording_id": 2, "file_id": 2}
            ])
        );
    }

    #[tokio::test]
    async fn wave_prefers_fresh_tracks_even_from_the_same_artist() {
        let f = Fixture::new().await;
        let (_, batch) = f
            .batch_after(Some(&f.alice), 2, &[1, 3, 5, 6], &[4], Some(1))
            .await;
        assert_eq!(batch["items"][0]["recording_id"], 2);
        assert_eq!(batch["items"][1]["recording_id"], 4);
    }

    #[tokio::test]
    async fn wave_uses_the_same_artist_when_other_tracks_cannot_play() {
        let f = Fixture::new().await;
        let (status, batch) = f
            .batch_after(Some(&f.alice), 2, &[3, 4, 5, 6], &[], Some(1))
            .await;
        assert_eq!(status, StatusCode::OK);
        let items = batch["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|track| {
            [json!(1), json!(2)].contains(&track["recording_id"])
        }));
        assert_eq!(
            f.batch_after(Some(&f.alice), 2, &[], &[], Some(0)).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }

    #[tokio::test]
    async fn a_counted_play_lifts_other_recordings_by_the_same_artist() {
        let f = Fixture::new().await;
        sqlx::query(
            "INSERT INTO playback_events
                (user_id,event_id,recording_id,reported_recording_id,title,started_at,listened_ms,kind)
                VALUES (1,'played',1,1,'Track',unixepoch(),120000,'full')",
        )
        .execute(&f.pool)
        .await
        .unwrap();

        let (_, batch) = f.batch(Some(&f.alice), 5, &[], &[]).await;
        let items = batch["items"].as_array().unwrap();
        assert_eq!(items.first().unwrap()["recording_id"], 2);
        assert_eq!(items.last().unwrap()["recording_id"], 1);
    }

    #[tokio::test]
    async fn signals_are_private_and_repeats_relax_without_allowing_dislikes()
    {
        let f = Fixture::new().await;
        sqlx::raw_sql(
            "INSERT INTO recording_reactions VALUES
                (1,1,'like',CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),
                (1,4,'dislike',CAST(round(unixepoch('subsec') * 1000) AS INTEGER));
             INSERT INTO playback_events
                (user_id,event_id,recording_id,reported_recording_id,title,started_at,listened_ms,kind)
                VALUES (1,'played',3,3,'Track',unixepoch(),1000,'short');",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let (_, alice) = f.batch(Some(&f.alice), 5, &[6], &[2, 2]).await;
        let ids: Vec<_> = alice["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|track| track["recording_id"].as_i64().unwrap())
            .collect();
        assert_eq!(ids, [1, 3, 2]);
        let (_, bob) = f.batch(Some(&f.bob), 1, &[1, 2, 3, 6], &[]).await;
        assert_eq!(bob["items"][0]["recording_id"], 4);
        let (_, exhausted) =
            f.batch(Some(&f.alice), 2, &[1, 2, 3, 6], &[]).await;
        assert_eq!(exhausted["items"], json!([]));
    }
}
