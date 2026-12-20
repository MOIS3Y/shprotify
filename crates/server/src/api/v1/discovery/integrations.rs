//! Password-session-only management of personal ListenBrainz credentials.

use super::{ApiError, DiscoveryState, ErrorResponse, private};
use crate::{auth::CurrentSession, db::integrations};
use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::StatusCode,
    response::Response,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};
use zeroize::Zeroizing;

/// Require a password session even for reads of connection status.
pub(super) fn router() -> OpenApiRouter<DiscoveryState> {
    OpenApiRouter::new().routes(routes!(
        listenbrainz_status,
        connect_listenbrainz,
        disconnect_listenbrainz
    ))
}

#[derive(Serialize, ToSchema)]
struct ListenBrainzStatus {
    /// Whether this server allows ListenBrainz requests.
    enabled: bool,
    /// A token is stored. Status reads never contact ListenBrainz.
    connected: bool,
}

/// Write-only secret. Never derive Debug or serialize this request.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ListenBrainzToken {
    /// Personal user token. Stored in plaintext in the server database.
    #[schema(format = Password, write_only = true, min_length = 1, max_length = 256)]
    token: String,
}

/// Read your integration status using a password session.
#[utoipa::path(get, path="/me/integrations/listenbrainz", tag="Account",
 security(("personal_key"=[])), responses(
 (status=200, body=ListenBrainzStatus),
 (status=401,response=ErrorResponse),(status=403,response=ErrorResponse),
 (status=500,response=ErrorResponse)))]
async fn listenbrainz_status(
    CurrentSession(caller): CurrentSession,
    State(state): State<DiscoveryState>,
) -> Result<Response, ApiError> {
    Ok(private(Json(ListenBrainzStatus {
        enabled: state.service.external_picks_enabled(),
        connected: integrations::connected(&state.pool, caller.user.id)
            .await?,
    })))
}

/// Verify and replace your token for Personal Picks.
///
/// Requires a password session. Failed validation keeps the previous token.
#[utoipa::path(put, path="/me/integrations/listenbrainz", tag="Account",
 request_body=ListenBrainzToken, security(("personal_key"=[])), responses(
 (status=204,description="Token verified and saved"),
 (status=400,response=ErrorResponse),(status=401,response=ErrorResponse),
 (status=403,response=ErrorResponse),(status=409,response=ErrorResponse),
 (status=413,response=ErrorResponse),(status=415,response=ErrorResponse),
 (status=422,response=ErrorResponse),(status=500,response=ErrorResponse),
 (status=503,response=ErrorResponse)))]
async fn connect_listenbrainz(
    CurrentSession(caller): CurrentSession,
    State(state): State<DiscoveryState>,
    input: Result<Json<ListenBrainzToken>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    if !state.service.external_picks_enabled() {
        return Err(ApiError::ListenBrainzDisabled);
    }
    let raw = Zeroizing::new(input?.0.token);
    let token = raw.trim();
    if !(1..=256).contains(&token.len())
        || !token.bytes().all(|b| b.is_ascii_graphic())
        || !state
            .service
            .validate_listenbrainz(token)
            .await
            .map_err(|_| ApiError::ListenBrainzUnavailable)?
    {
        return Err(ApiError::InvalidListenBrainzToken);
    }
    if !integrations::save(&state.pool, &caller.digest, token).await? {
        return Err(ApiError::Unauthorized);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Remove the stored token without contacting ListenBrainz.
///
/// Requires a password session. The token stays valid at ListenBrainz.
#[utoipa::path(delete, path="/me/integrations/listenbrainz", tag="Account",
 security(("personal_key"=[])), responses(
 (status=204,description="Token removed"),
 (status=401,response=ErrorResponse),(status=403,response=ErrorResponse),
 (status=500,response=ErrorResponse)))]
async fn disconnect_listenbrainz(
    CurrentSession(caller): CurrentSession,
    State(state): State<DiscoveryState>,
) -> Result<StatusCode, ApiError> {
    integrations::disconnect(&state.pool, caller.user.id).await?;
    Ok(StatusCode::NO_CONTENT)
}
