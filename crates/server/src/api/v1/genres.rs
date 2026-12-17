//! Paginated genre dictionary for catalog readers and metadata editors.

use axum::{
    Json,
    extract::{
        Path, Query, State,
        rejection::{PathRejection, QueryRejection},
    },
};
use serde::Deserialize;
use sqlx::SqlitePool;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    error::{ApiError, ErrorResponse},
    pagination::Pagination,
};
use crate::{db, library::genres::Genre};

/// Expose the shared genre dictionary for catalog browsing and editing.
pub(super) fn router(pool: SqlitePool) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(list_genres))
        .routes(routes!(list_genre_collections))
        .routes(routes!(get_genre_collection))
        .routes(routes!(genre_queue_ids))
        .with_state(pool)
}

#[derive(Deserialize, utoipa::IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct GenreQuery {
    /// Optional case-insensitive substring.
    #[param(max_length = 255)]
    q: Option<String>,
    /// Maximum results from 1 to 100.
    #[param(minimum = 1, maximum = 100)]
    limit: Option<i64>,
    /// Number of matches to skip.
    #[param(minimum = 0)]
    offset: Option<i64>,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
struct GenrePage {
    items: Vec<Genre>,
    limit: i64,
    offset: i64,
    total: i64,
    has_more: bool,
}

#[utoipa::path(get, path = "/genres", tag = "Genres",
    params(GenreQuery),
    responses(
        (status = 200, description = "Matching genres", body = GenrePage),
        (status = 400, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn list_genres(
    State(pool): State<SqlitePool>,
    query: Result<Query<GenreQuery>, QueryRejection>,
) -> Result<Json<GenrePage>, ApiError> {
    let Query(query) =
        query.map_err(|_| ApiError::BadRequest("Invalid query"))?;
    let defaults = Pagination::default();
    let page = Pagination {
        limit: query.limit.unwrap_or(defaults.limit),
        offset: query.offset.unwrap_or(defaults.offset),
    };
    page.validate()?;
    let phrase = query.q.as_deref().unwrap_or_default();
    if phrase.chars().count() > 255 || phrase.chars().any(char::is_control) {
        return Err(ApiError::BadRequest("Invalid genre query"));
    }
    let (items, total) =
        db::genres::search(&pool, phrase, page.limit, page.offset).await?;
    Ok(Json(GenrePage {
        has_more: page.offset.saturating_add(items.len() as i64) < total,
        items,
        limit: page.limit,
        offset: page.offset,
        total,
    }))
}

/// A slice of genres which currently contain playable recordings.
#[derive(serde::Serialize, utoipa::ToSchema)]
struct GenreCollectionsPage {
    items: Vec<db::genres::GenreCollection>,
    limit: i64,
    offset: i64,
    has_more: bool,
}

#[utoipa::path(get, path = "/genre-collections", tag = "Genres",
    params(Pagination), responses(
        (status = 200, body = GenreCollectionsPage, description = "Genre collections"),
        (status = 400, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn list_genre_collections(
    State(pool): State<SqlitePool>,
    query: Result<Query<Pagination>, QueryRejection>,
) -> Result<Json<GenreCollectionsPage>, ApiError> {
    let Query(page) =
        query.map_err(|_| ApiError::BadRequest("Invalid pagination"))?;
    page.validate()?;
    let (items, has_more) =
        db::genres::collections(&pool, page.limit, page.offset).await?;
    Ok(Json(GenreCollectionsPage {
        items,
        limit: page.limit,
        offset: page.offset,
        has_more,
    }))
}

/// One genre and a page of its playable recordings.
#[derive(serde::Serialize, utoipa::ToSchema)]
struct GenreRecordingsPage {
    genre: db::genres::GenreCollection,
    items: Vec<crate::library::browse::RecordingWithRelease>,
    total: i64,
    limit: i64,
    offset: i64,
    has_more: bool,
}

#[utoipa::path(get, path = "/genre-collections/{id}", tag = "Genres",
    params(("id" = i64, Path, minimum = 1), Pagination), responses(
        (status = 200, body = GenreRecordingsPage, description = "Genre recordings"),
        (status = 400, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_genre_collection(
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
    query: Result<Query<Pagination>, QueryRejection>,
) -> Result<Json<GenreRecordingsPage>, ApiError> {
    let Path(id) = id.map_err(|_| ApiError::BadRequest("Invalid genre ID"))?;
    if id <= 0 {
        return Err(ApiError::BadRequest("Invalid genre ID"));
    }
    let Query(page) =
        query.map_err(|_| ApiError::BadRequest("Invalid pagination"))?;
    page.validate()?;
    let db::genres::GenreCollectionPage { genre, items } =
        db::genres::collection(&pool, id, page.limit, page.offset)
            .await?
            .ok_or(ApiError::NotFound)?;
    let total = genre.recording_count;
    Ok(Json(GenreRecordingsPage {
        genre,
        has_more: page.offset.saturating_add(items.len() as i64) < total,
        items,
        total,
        limit: page.limit,
        offset: page.offset,
    }))
}

/// A queue-sized selection of recordings playable by the requesting client.
#[derive(Deserialize, utoipa::IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct GenreQueueQuery {
    /// Comma-separated audio formats supported by the client.
    formats: String,
    /// Maximum number of queue entries.
    #[param(minimum = 1, maximum = 10000)]
    limit: i64,
}

#[utoipa::path(get, path = "/genre-collections/{id}/queue", tag = "Genres",
    params(("id" = i64, Path, minimum = 1), GenreQueueQuery), responses(
        (status = 200, body = Vec<i64>, description = "Playable recording IDs"),
        (status = 400, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn genre_queue_ids(
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
    query: Result<Query<GenreQueueQuery>, QueryRejection>,
) -> Result<Json<Vec<i64>>, ApiError> {
    let Path(id) = id.map_err(|_| ApiError::BadRequest("Invalid genre ID"))?;
    let Query(query) = query
        .map_err(|_| ApiError::BadRequest("Invalid genre queue query"))?;
    if id <= 0
        || !(1..=crate::playlists::MAX_TRACKS as i64).contains(&query.limit)
        || query.formats.len() > 255
    {
        return Err(ApiError::BadRequest("Invalid genre queue query"));
    }
    let formats: Vec<_> =
        query.formats.split(',').filter(|s| !s.is_empty()).collect();
    if formats.len() > 16 {
        return Err(ApiError::BadRequest("Too many formats"));
    }
    if formats.is_empty() {
        return Ok(Json(vec![]));
    }
    Ok(Json(
        db::genres::queue_ids(&pool, id, &formats, query.limit).await?,
    ))
}
