//! Paginated genre dictionary for catalog readers and metadata editors.

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
};
use serde::Deserialize;
use sqlx::SqlitePool;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    error::{ApiError, ErrorResponse},
    pagination::Pagination,
};
use crate::{db, library::genres::Genre};

pub(super) fn router(pool: SqlitePool) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(list_genres))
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
