//! Private achievement cards and milestones for the signed-in account.

use axum::{
    Json,
    extract::{FromRef, State},
    http::header,
    response::IntoResponse,
};
use serde::Serialize;
use sqlx::SqlitePool;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, ErrorResponse};
use crate::{
    auth::CurrentUser,
    db::achievements::{
        COLLECTING, DISCOVERY, FAVORITES, LISTENING, progress,
        secrets::{self, SECRETS, Secret},
    },
};

#[derive(Clone)]
struct AchievementsState {
    pool: SqlitePool,
    imports_enabled: bool,
    radio_enabled: bool,
}

impl FromRef<AchievementsState> for SqlitePool {
    fn from_ref(state: &AchievementsState) -> Self {
        state.pool.clone()
    }
}

/// Load achievements for the authenticated account.
pub(super) fn router(
    pool: SqlitePool,
    imports_enabled: bool,
    radio_enabled: bool,
) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(list))
        .routes(routes!(secret_cards))
        .routes(routes!(claim_notifications))
        .with_state(AchievementsState {
            pool,
            imports_enabled,
            radio_enabled,
        })
}

#[derive(Serialize, ToSchema)]
struct AchievementSeries {
    /// Stable identifier for this series.
    id: &'static str,
    title: &'static str,
    /// Unit shared by progress and all thresholds in the series.
    unit: &'static str,
    /// Whether this account can currently advance this series.
    available: bool,
    unavailable_reason: Option<&'static str>,
    progress: i64,
    levels: Vec<AchievementLevel>,
}

#[derive(Serialize, ToSchema)]
struct AchievementLevel {
    /// Stable milestone identifier, independent of its threshold.
    id: &'static str,
    title: &'static str,
    description: &'static str,
    threshold: i64,
    /// Unix time in seconds, or null until this achievement is unlocked.
    unlocked_at: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/me/achievements",
    tag = "Account",
    security(("personal_key" = [])),
    responses(
        (status = 200, body = Vec<AchievementSeries>),
        (status = 401, response = ErrorResponse)
    )
)]
async fn list(
    CurrentUser(user): CurrentUser,
    State(state): State<AchievementsState>,
) -> Result<impl IntoResponse, ApiError> {
    let mut cards = Vec::new();
    for (series, unavailable_reason) in [
        (&LISTENING, None),
        (
            &COLLECTING,
            (!state.imports_enabled)
                .then_some("Audio imports are disabled on this server."),
        ),
        (&FAVORITES, None),
        (
            &DISCOVERY,
            (!state.radio_enabled)
                .then_some("Discovery Radio is disabled on this server."),
        ),
    ] {
        let (value, dates) = progress(&state.pool, user.id, series).await?;
        let levels = series
            .levels
            .iter()
            .zip(dates)
            .map(|(level, unlocked_at)| AchievementLevel {
                id: level.id,
                title: level.title,
                description: level.description,
                threshold: level.threshold,
                unlocked_at,
            })
            .collect();
        cards.push(AchievementSeries {
            id: series.id,
            title: series.title,
            unit: series.unit,
            available: unavailable_reason.is_none(),
            unavailable_reason,
            progress: value,
            levels,
        });
    }
    Ok(([(header::CACHE_CONTROL, "private, no-store")], Json(cards)))
}

#[derive(Serialize, ToSchema)]
struct SecretCard {
    /// Position in the secret awards shelf, stable as new slots are added.
    slot: usize,
    /// Whether this account can currently earn the secret.
    available: bool,
    /// Details are private until the secret is earned.
    unlocked: Option<SecretUnlock>,
}

#[derive(Serialize, ToSchema)]
struct SecretUnlock {
    /// Stable identifier revealed only after earning the achievement.
    id: &'static str,
    context: Option<secrets::SecretContext>,
    title: &'static str,
    description: &'static str,
    /// User-facing criterion, revealed only after the award is earned.
    requirement: &'static str,
    icon: &'static str,
    /// Unix time in seconds.
    unlocked_at: i64,
}

fn reveal(secret: &Secret, award: &secrets::Earned) -> SecretUnlock {
    SecretUnlock {
        title: secret.title,
        description: secret.description,
        requirement: secret.requirement,
        icon: secret.icon,
        id: secret.id,
        context: award.context.as_ref().map(|value| value.0.clone()),
        unlocked_at: award.unlocked_at,
    }
}

#[utoipa::path(
    get,
    path = "/me/achievements/secrets",
    tag = "Account",
    security(("personal_key" = [])),
    responses(
        (status = 200, body = Vec<SecretCard>),
        (status = 401, response = ErrorResponse)
    )
)]
async fn secret_cards(
    CurrentUser(user): CurrentUser,
    State(state): State<AchievementsState>,
) -> Result<impl IntoResponse, ApiError> {
    let earned = secrets::unlocks(&state.pool, user.id).await?;
    let cards = SECRETS
        .iter()
        .enumerate()
        .map(|(slot, secret)| SecretCard {
            slot,
            available: state.radio_enabled || !secret.requires_radio,
            unlocked: earned.iter().find_map(|award| {
                (award.achievement_id == secret.id)
                    .then(|| reveal(secret, award))
            }),
        })
        .collect::<Vec<_>>();
    Ok(([(header::CACHE_CONTROL, "private, no-store")], Json(cards)))
}

/// Pending secrets are claimed once across all of the account's clients.
#[utoipa::path(
    post,
    path = "/me/achievements/notifications/claim",
    tag = "Account",
    security(("personal_key" = [])),
    responses(
        (status = 200, body = Vec<SecretUnlock>),
        (status = 401, response = ErrorResponse)
    )
)]
async fn claim_notifications(
    CurrentUser(user): CurrentUser,
    State(state): State<AchievementsState>,
) -> Result<impl IntoResponse, ApiError> {
    let claimed = secrets::claim(&state.pool, user.id).await?;
    let notifications = SECRETS
        .iter()
        .filter_map(|secret| {
            claimed.iter().find_map(|award| {
                (award.achievement_id == secret.id)
                    .then(|| reveal(secret, award))
            })
        })
        .collect::<Vec<_>>();
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(notifications),
    ))
}
