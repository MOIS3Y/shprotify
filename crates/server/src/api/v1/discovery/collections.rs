//! Shared shelves use the caller's own decisions and radio history.
//! Only administrators can force a provider refresh.

use super::{ApiError, DiscoveryPage, DiscoveryState, Pagination};
use crate::{
    api::response::private,
    auth::CurrentUser,
    db::{
        self,
        discovery::collections::{self, CollectionStatus},
    },
    discovery::Recommendation,
};
use axum::{
    Json,
    extract::{Path, Query, State},
    response::Response,
};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

/// Inherit the body limit and discovery service from the parent router.
pub(super) fn router() -> OpenApiRouter<DiscoveryState> {
    OpenApiRouter::new()
        .routes(routes!(chart_countries))
        .routes(routes!(shared_collection))
        .routes(routes!(shared_collection_items))
        .routes(routes!(refresh_shared_collection))
        .routes(routes!(shared_collection_radio))
        .routes(routes!(genre_catalog))
        .routes(routes!(trending_shelf))
}

/// One Apple Music storefront.
#[derive(Serialize, ToSchema)]
struct ChartCountry {
    id: String,
    code: String,
    name: String,
}

#[utoipa::path(get, path = "/discovery/charts/countries", tag = "Discovery",
    security(("personal_key" = [])),
    responses((status = 200, body = [ChartCountry]), (status = 401)))]
async fn chart_countries(
    _: CurrentUser,
    State(state): State<DiscoveryState>,
) -> Response {
    let countries = state
        .service
        .chart_countries()
        .filter(|_| state.service.charts_enabled())
        .map(|(code, name)| ChartCountry {
            id: format!("chart-{code}"),
            code: code.into(),
            name: name.into(),
        })
        .collect::<Vec<_>>();
    private(Json(countries))
}

#[utoipa::path(get, path = "/discovery/collections/{id}", tag = "Discovery",
    params(("id" = String, Path)), security(("personal_key" = [])),
    responses((status = 200, body = CollectionStatus), (status = 401),
        (status = 404)))]
async fn shared_collection(
    _: CurrentUser,
    State(state): State<DiscoveryState>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    Ok(private(Json(
        state.service.shared_collection(&id, false).await?,
    )))
}

#[utoipa::path(post, path = "/discovery/collections/{id}/refresh",
    tag = "Discovery", params(("id" = String, Path)),
    security(("personal_key" = [])), responses((status = 200, body = CollectionStatus),
        (status = 401), (status = 403), (status = 404)))]
async fn refresh_shared_collection(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    if user.role != crate::auth::Role::Admin {
        return Err(ApiError::Forbidden);
    }
    Ok(private(Json(
        state.service.shared_collection(&id, true).await?,
    )))
}

#[utoipa::path(get, path = "/discovery/collections/{id}/items",
    tag = "Discovery", params(("id" = String, Path), Pagination),
    security(("personal_key" = [])), responses((status = 200, body = DiscoveryPage),
        (status = 401), (status = 404)))]
async fn shared_collection_items(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    Path(id): Path<String>,
    Query(query): Query<Pagination>,
) -> Result<Response, ApiError> {
    query.validate()?;
    let status = state.service.shared_collection(&id, false).await?;
    let (version, total, items) = collections::item_page(
        &state.pool,
        user.id,
        &status.id,
        query.limit,
        query.offset,
    )
    .await?;
    Ok(private(Json(DiscoveryPage {
        version,
        items,
        total,
        limit: query.limit,
        offset: query.offset,
    })))
}

#[utoipa::path(post, path = "/discovery/collections/{id}/radio",
    tag = "Discovery", params(("id" = String, Path)),
    security(("personal_key" = [])), responses((status = 200, body = Vec<Recommendation>),
        (status = 401), (status = 404)))]
async fn shared_collection_radio(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    if !state.service.radio_enabled() {
        return Err(ApiError::Validation(
            "Recommendation playback is disabled",
        ));
    }
    let status = state.service.shared_collection(&id, false).await?;
    let (_, items) =
        collections::items(&state.pool, user.id, &status.id).await?;
    Ok(private(Json(
        db::discovery::snapshot_radio(&state.pool, user.id, items).await?,
    )))
}

/// Shared editorial shelf and its current refresh status.
#[derive(Serialize, ToSchema)]
struct TrendingShelf {
    enabled: bool,
    status: Option<CollectionStatus>,
    playlists: Vec<crate::discovery::TrendingPlaylist>,
}

#[utoipa::path(get, path = "/discovery/trending", tag = "Discovery",
    security(("personal_key" = [])),
    responses((status = 200, body = TrendingShelf), (status = 401)))]
async fn trending_shelf(
    _: CurrentUser,
    State(state): State<DiscoveryState>,
) -> Result<Response, ApiError> {
    let enabled = state.service.trending_enabled();
    let (status, playlists) = if enabled {
        let status = state
            .service
            .shared_collection(crate::discovery::TRENDING_SHELF, false)
            .await?;
        (
            Some(status),
            collections::trending_cards(&state.pool).await?,
        )
    } else {
        (None, Vec::new())
    };
    Ok(private(Json(TrendingShelf {
        enabled,
        status,
        playlists,
    })))
}

/// A genre on the public Discovery shelf.
#[derive(Serialize, ToSchema)]
struct DiscoveryGenre {
    /// Stable collection ID.
    id: &'static str,
    /// Card title.
    name: &'static str,
}

#[utoipa::path(get, path = "/discovery/genres", tag = "Discovery",
    security(("personal_key" = [])),
    responses((status = 200, body = [DiscoveryGenre]), (status = 401)))]
async fn genre_catalog(
    _: CurrentUser,
    State(state): State<DiscoveryState>,
) -> Response {
    let genres = crate::discovery::GENRE_MIXES
        .iter()
        .filter(|_| state.service.external_picks_enabled())
        .map(|&(id, name, _)| DiscoveryGenre { id, name })
        .collect::<Vec<_>>();
    private(Json(genres))
}
