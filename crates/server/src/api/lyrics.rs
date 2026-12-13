//! Authenticated playback lyrics shared by web and native clients.

use std::{path::PathBuf, sync::Arc};

use axum::{
    Json,
    extract::{FromRef, Path, Query, State, rejection::PathRejection},
    http::header,
    response::IntoResponse,
};
use serde::Deserialize;
use sqlx::SqlitePool;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, ErrorResponse};
use crate::{
    auth::CurrentCredential,
    config::LyricsConfig,
    db,
    lyrics::{Lyrics, LyricsService},
};

#[derive(Clone)]
struct LyricsState {
    pool: SqlitePool,
    service: LyricsService,
}

impl FromRef<LyricsState> for SqlitePool {
    fn from_ref(state: &LyricsState) -> Self {
        state.pool.clone()
    }
}

pub(super) fn router(
    pool: SqlitePool,
    roots: Arc<Vec<PathBuf>>,
    config: LyricsConfig,
) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(get_lyrics))
        .routes(routes!(get_preview_lyrics))
        .with_state(LyricsState {
            service: LyricsService::new(pool.clone(), roots, config),
            pool,
        })
}

#[derive(Deserialize)]
struct Context {
    release_id: Option<i64>,
}

/// Return line timings in milliseconds relative to this audio version.
#[utoipa::path(get,
    path = "/recordings/{id}/files/{file_id}/lyrics", tag = "Playback",
    security(("personal_key" = [])),
    params(
        ("id" = i64, Path, minimum = 1),
        ("file_id" = i64, Path, minimum = 1),
        ("release_id" = Option<i64>, Query, minimum = 1,
            description = "Selected release, if it contains this recording"),
    ),
    responses(
        (status = 200, body = Lyrics, description = "Lyrics lookup result"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_lyrics(
    _: CurrentCredential,
    State(state): State<LyricsState>,
    ids: Result<Path<(i64, i64)>, PathRejection>,
    context: Result<Query<Context>, axum::extract::rejection::QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Path((recording, file)) =
        ids.map_err(|_| ApiError::BadRequest("Invalid recording or file ID"))?;
    let Query(context) =
        context.map_err(|_| ApiError::BadRequest("Invalid release ID"))?;
    if recording <= 0
        || file <= 0
        || context.release_id.is_some_and(|id| id <= 0)
    {
        return Err(ApiError::BadRequest("Identifiers must be positive"));
    }
    let file = db::audio_files::find(&state.pool, recording, file)
        .await?
        .ok_or(ApiError::NotFound)?;
    let lyrics = state.service.lookup(file, context.release_id).await?;
    Ok(([(header::CACHE_CONTROL, "private, no-store")], Json(lyrics)))
}

/// Return lyrics for a ready, account-owned recommendation audio version.
#[utoipa::path(get,path="/me/imports/{id}/preview/lyrics",tag="Playback",
    params(("id"=i64,Path)),security(("personal_key"=[])),
    responses((status=200,body=Lyrics),(status=401,response=ErrorResponse),
        (status=404,response=ErrorResponse)))]
async fn get_preview_lyrics(
    credential: CurrentCredential,
    State(state): State<LyricsState>,
    id: Result<Path<i64>, PathRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Path(id) =
        id.map_err(|_| ApiError::BadRequest("Invalid preview ID"))?;
    let (sqlx::types::Json(candidate), hash, duration) =
        db::lyrics::preview_match(&state.pool, credential.user.id, id)
            .await?
            .ok_or(ApiError::NotFound)?;
    let result = state
        .service
        .lookup_preview(candidate, &hash, duration)
        .await?;
    Ok(([(header::CACHE_CONTROL, "private, no-store")], Json(result)))
}

#[cfg(test)]
mod tests {
    use axum::{
        Router,
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::*;

    async fn read(app: &Router, path: &str) -> (StatusCode, Value) {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    #[tokio::test]
    async fn lyrics_require_auth_and_are_specific_to_the_selected_file() {
        let directory = tempfile::tempdir().unwrap();
        let pool = db::connect(&directory.path().join("test.db"))
            .await
            .unwrap();
        let root = directory.path().canonicalize().unwrap();
        let track = root.join("track.flac");
        let alternate = root.join("live.flac");
        std::fs::write(&track, b"audio").unwrap();
        std::fs::write(track.with_extension("lrc"), "[00:05.25]Example")
            .unwrap();
        std::fs::write(&alternate, b"audio").unwrap();
        std::os::unix::fs::symlink(
            track.with_extension("lrc"),
            alternate.with_extension("lrc"),
        )
        .unwrap();
        sqlx::query("INSERT INTO recordings (id, title) VALUES (1, 'Track'), (2, 'Other')")
            .execute(&pool)
            .await
            .unwrap();
        for (recording, path) in [(1_i64, track), (2, alternate)] {
            sqlx::query(
                "INSERT INTO audio_files (recording_id, path, format)
                         VALUES (?, ?, 'flac')",
            )
            .bind(recording)
            .bind(path.to_str().unwrap())
            .execute(&pool)
            .await
            .unwrap();
        }
        let app = crate::api::router(
            &Default::default(),
            &Default::default(),
            &pool,
            crate::jobs::ScanService::new(pool.clone(), vec![root]),
        );
        let url = "/api/v1/recordings/1/files/1/lyrics";
        assert_eq!(read(&app, url).await.0, StatusCode::UNAUTHORIZED);
        let app = crate::api::tests::with_admin(app, &pool).await;
        assert_eq!(
            read(&app, url).await,
            (
                StatusCode::OK,
                json!({
                    "status": "synced", "source": "local",
                    "lines": [{"start_ms": 5250, "text": "Example"}],
                })
            )
        );
        assert_eq!(
            read(&app, "/api/v1/recordings/2/files/2/lyrics").await.1,
            json!({"status": "not_found"})
        );
        assert_eq!(
            read(&app, "/api/v1/recordings/9/files/1/lyrics").await.0,
            StatusCode::NOT_FOUND
        );
    }
}
