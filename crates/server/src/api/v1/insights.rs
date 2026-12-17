//! Private account calendar, listening totals and annual editions.

use super::error::{ApiError, ErrorResponse};
use crate::api::response::private;
use crate::{
    auth::CurrentUser,
    db::insights::{
        self, Insights, Period,
        recap::{self, YearInMusic},
    },
};
use axum::{
    Json,
    extract::{
        Path, Query, State,
        rejection::{PathRejection, QueryRejection},
    },
    response::Response,
};
use serde::Deserialize;
use sqlx::SqlitePool;
use utoipa::IntoParams;
use utoipa_axum::{router::OpenApiRouter, routes};

/// Scope calendar summaries and annual editions to the signed-in user.
pub(super) fn router(pool: SqlitePool) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(listening_insights))
        .routes(routes!(open_year_in_music))
        .with_state(pool)
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct Options {
    /// Seven days, thirty days, a calendar year (default), or all history.
    period: Option<Period>,
    /// Year for annual totals or the all-time calendar. Defaults to this year.
    year: Option<i32>,
    /// Device IANA time zone, such as Asia/Chita. Defaults to UTC.
    timezone: Option<String>,
}

/// Read listening time, counted plays and activity in the requested zone.
#[utoipa::path(get,path="/me/insights",tag="History",
    operation_id="listening_insights", params(Options),
    security(("personal_key"=[])),responses(
        (status=200,body=Insights),
        (status=400,response=ErrorResponse),
        (status=401,response=ErrorResponse),
        (status=422,response=ErrorResponse),
        (status=500,response=ErrorResponse)
    ))]
async fn listening_insights(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
    query: Result<Query<Options>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(q) =
        query.map_err(|_| ApiError::BadRequest("Invalid period"))?;
    let period = q.period.unwrap_or_default();
    if q.year.is_some() && matches!(period, Period::Week | Period::Month) {
        return Err(ApiError::Validation("Unexpected calendar year"));
    }
    let zone = parse_zone(q.timezone.as_deref())?;
    let data = insights::overview(&pool, user.id, period, q.year, zone)
        .await?
        .ok_or(ApiError::Validation("Invalid calendar year"))?;
    Ok(private(Json(data)))
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct EditionOptions {
    /// IANA zone for new editions. Defaults to UTC. Saved editions keep theirs.
    timezone: Option<String>,
}

fn parse_zone(name: Option<&str>) -> Result<chrono_tz::Tz, ApiError> {
    name.unwrap_or("UTC")
        .parse()
        .map_err(|_| ApiError::Validation("Unknown IANA time zone"))
}

/// Open or freeze a personal edition. From December 15 the current year is
/// preview-only. An empty card list means insufficient listening history.
#[utoipa::path(post,path="/me/insights/years/{year}",tag="History",
    operation_id="open_year_in_music",
    params(("year"=i32,Path,description="Calendar year"), EditionOptions),
    security(("personal_key"=[])),responses(
        (status=200,body=YearInMusic),
        (status=400,response=ErrorResponse),
        (status=401,response=ErrorResponse),
        (status=422,response=ErrorResponse),
        (status=500,response=ErrorResponse)
    ))]
async fn open_year_in_music(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
    year: Result<Path<i32>, PathRejection>,
    query: Result<Query<EditionOptions>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Path(year) = year.map_err(|_| ApiError::BadRequest("Invalid year"))?;
    let Query(q) = query.map_err(|_| ApiError::BadRequest("Invalid query"))?;
    let zone = parse_zone(q.timezone.as_deref())?;
    let edition = recap::open(&pool, user.id, year, zone)
        .await?
        .ok_or(ApiError::Validation("This edition is not available yet"))?;
    Ok(private(Json(edition)))
}
