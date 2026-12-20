//! Private discovery profiles, persisted suggestions and acquisition intent.

mod collections;
mod integrations;

use super::{
    error::{ApiError, ErrorResponse},
    pagination::Pagination,
};
use crate::api::response::private;
use crate::{
    auth::CurrentUser,
    db::{
        self,
        discovery::{DiscoveryError, DiscoveryJob, Feed, WishlistSave},
    },
    discovery::{
        FeedRequest, Feedback, PicksProvider, Preferences, Profile,
        Recommendation,
    },
    jobs::discovery::DiscoveryService,
    library::browse::RecordingWithRelease,
};
use axum::{
    Json,
    extract::{
        DefaultBodyLimit, Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::{StatusCode, header},
    response::Response,
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

/// Storage and service are cloned without spawning any background tasks.
#[derive(Clone)]
struct DiscoveryState {
    /// Same catalog pool used by authentication and personal data access.
    pool: SqlitePool,
    /// Application-owned worker lifecycle.
    service: DiscoveryService,
}
impl axum::extract::FromRef<DiscoveryState> for SqlitePool {
    /// Authenticate through the same database as discovery ownership checks.
    fn from_ref(state: &DiscoveryState) -> Self {
        state.pool.clone()
    }
}

/// Mount personal routes with authentication before validation and mutations.
pub(super) fn router(
    pool: SqlitePool,
    service: DiscoveryService,
) -> OpenApiRouter {
    OpenApiRouter::new()
        .merge(integrations::router())
        .routes(routes!(get_profile))
        .routes(routes!(get_rediscover))
        .routes(routes!(get_unheard))
        .routes(routes!(get_personal_mix))
        .routes(routes!(get_personal_picks))
        .merge(collections::router())
        .routes(routes!(set_preferences))
        .routes(routes!(create_feed, list_feeds))
        .routes(routes!(get_feed))
        .routes(routes!(get_items))
        .routes(routes!(start_radio))
        .routes(routes!(refresh_feed))
        .routes(routes!(get_candidate))
        .routes(routes!(set_feedback))
        .routes(routes!(set_wanted))
        .routes(routes!(get_wishlist, add_wishlist_track))
        .routes(routes!(get_decisions))
        .routes(routes!(list_jobs))
        .routes(routes!(get_job))
        .routes(routes!(export_playlist))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .with_state(DiscoveryState { pool, service })
}

/// Snapshot the account's current Personal Picks in playback order.
#[utoipa::path(post,path="/me/discovery/feeds/{id}/radio",tag="Discovery",
    params(("id"=i64,Path)),security(("personal_key"=[])),
    responses((status=200,body=Vec<Recommendation>),
        (status=401,response=ErrorResponse),(status=404,response=ErrorResponse),
        (status=422,response=ErrorResponse)))]
async fn start_radio(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    id: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let Path(id) = id.map_err(|_| ApiError::BadRequest("Invalid feed ID"))?;
    if !state.service.radio_enabled() {
        return Err(ApiError::Validation(
            "Recommendation playback is disabled",
        ));
    }
    Ok(private(Json(
        db::discovery::radio(&state.pool, user.id, id).await?,
    )))
}

/// Live Rediscover mix from the signed-in account's catalog.
#[derive(Serialize, ToSchema)]
struct RediscoverMix {
    /// Up to 40 favorites with audio and no full play in the last 30 days.
    items: Vec<RecordingWithRelease>,
}

/// Read the local Rediscover mix without creating a feed or a fetch job.
#[utoipa::path(get, path = "/me/discovery/rediscover", tag = "Discovery",
    operation_id = "get_rediscover",
    security(("personal_key" = [])), responses(
        (status = 200, body = RediscoverMix, description = "Rediscover mix"),
        (status = 401, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_rediscover(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
) -> Result<Response, ApiError> {
    let items = db::taste::rediscover(&state.pool, user.id).await?;
    Ok(private(Json(RediscoverMix { items })))
}

/// Live Unheard mix from the signed-in account's catalog.
#[derive(Serialize, ToSchema)]
struct UnheardMix {
    /// Up to 40 recordings with audio, no full play, and no dislike.
    items: Vec<RecordingWithRelease>,
}

/// Read a rotating selection of unheard recordings across main artists.
#[utoipa::path(get, path = "/me/discovery/unheard", tag = "Discovery",
    operation_id = "get_unheard",
    security(("personal_key" = [])), responses(
        (status = 200, body = UnheardMix, description = "Unheard mix"),
        (status = 401, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_unheard(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
) -> Result<Response, ApiError> {
    let items = db::taste::unheard(&state.pool, user.id).await?;
    Ok(private(Json(UnheardMix { items })))
}

/// A live selection of up to 40 library recordings.
#[derive(Serialize, ToSchema)]
struct PersonalMixItems {
    items: Vec<RecordingWithRelease>,
}

/// Read a personal mix from current history and reactions.
#[utoipa::path(get, path = "/me/discovery/personal-mixes/{mix}",
    tag = "Discovery",
    params(("mix" = db::taste::PersonalMix, Path)),
    security(("personal_key" = [])), responses(
        (status = 200, body = PersonalMixItems, description = "Personal mix"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_personal_mix(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    path: Result<Path<db::taste::PersonalMix>, PathRejection>,
) -> Result<Response, ApiError> {
    let Path(mix) = path.map_err(|_| ApiError::BadRequest("Invalid mix"))?;
    let items = db::taste::personal_mix(&state.pool, user.id, mix).await?;
    Ok(private(Json(PersonalMixItems { items })))
}

/// Current state of the account's external personal recommendations.
#[derive(Serialize, ToSchema)]
struct PersonalPicks {
    /// An external provider for personal recommendations is configured.
    provider_enabled: bool,
    /// External sources available for their own recommendations page.
    providers: Vec<PicksProvider>,
    /// Local library or personal signals can seed the first picks.
    has_taste: bool,
    /// The provider is enabled but no genre, artist ID or eligible track
    /// for artist lookup is available.
    needs_artist_link: bool,
    /// Saved personal feed, if previously requested.
    feed: Option<Feed>,
    /// Latest refresh of that feed, if one has been requested.
    job: Option<DiscoveryJob>,
}

/// Omit the provider to read the original combined feed.
#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct PicksQuery {
    /// Scope the saved feed and refresh status to one provider.
    provider: Option<PicksProvider>,
}

/// Read saved personal picks and refresh state without contacting providers.
#[utoipa::path(get, path = "/me/discovery/personal-picks", tag = "Discovery",
    operation_id = "get_personal_picks",
    params(PicksQuery),
    security(("personal_key" = [])), responses(
        (status = 200, body = PersonalPicks, description = "Personal picks"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_personal_picks(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    query: Result<Query<PicksQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(query) = query
        .map_err(|_| ApiError::BadRequest("Invalid Personal Picks source"))?;
    let profile = db::taste::profile(&state.pool, user.id).await?;
    let request = FeedRequest::PersonalPicks {
        provider: query.provider,
    };
    let (feed, job) =
        db::discovery::feed_status(&state.pool, user.id, &request).await?;
    let provider_enabled = state.service.external_picks_enabled();
    let has_sources =
        state.service.picks_have_sources(user.id, &profile).await?;
    let has_taste = has_sources
        || !profile.artists.is_empty()
        || !profile.tracks.is_empty()
        || !profile.preferences.tags.is_empty();
    Ok(private(Json(PersonalPicks {
        provider_enabled,
        providers: if provider_enabled {
            vec![PicksProvider::ListenBrainz]
        } else {
            Vec::new()
        },
        has_taste,
        needs_artist_link: provider_enabled && !has_sources,
        feed,
        job,
    })))
}

/// Query filters apply to the complete collection before pagination.
#[derive(Deserialize, IntoParams)]
#[serde(default, deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct ItemQuery {
    /// Maximum number of results, default 50, range 1–100.
    #[param(minimum = 1, maximum = 100, default = 50)]
    limit: i64,
    /// Number of visible candidates to skip.
    #[param(minimum = 0, default = 0)]
    offset: i64,
    /// Exclude candidates matched to any registered audio file.
    missing_only: bool,
    /// Exclude candidates whose origin is the local catalog.
    external_only: bool,
    /// Include hidden/disliked items for reviewing or undoing decisions.
    include_hidden: bool,
}
impl Default for ItemQuery {
    /// First 50 visible suggestions, including local and external candidates.
    fn default() -> Self {
        Self {
            limit: 50,
            offset: 0,
            missing_only: false,
            external_only: false,
            include_hidden: false,
        }
    }
}

/// Source-content version and live personal projection of a bounded page.
#[derive(Serialize, ToSchema)]
struct DiscoveryPage {
    /// Feed generation version; decisions/local catalog can change separately.
    version: i64,
    /// Visible suggestions after ranking and filters.
    items: Vec<Recommendation>,
    /// Number satisfying the current live filters.
    total: usize,
    /// Page size.
    limit: i64,
    /// Number skipped.
    offset: i64,
}

/// Complete request for copying matched recordings into an ordinary playlist.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ExportPlaylist {
    /// Last observed positive feed generation version.
    version: i64,
    /// Display name of the new private playlist.
    name: String,
}

/// New playlist plus counts of local and unexportable external candidates.
#[derive(Serialize, ToSchema)]
struct PlaylistExport {
    /// Fresh private ordinary playlist; future feed refreshes never change it.
    playlist: crate::playlists::Playlist,
    /// Number of matched recording occurrences copied in source order.
    included: usize,
    /// Unmatched, release, hidden or disliked candidates not copied.
    skipped: usize,
}

/// Personal job or feed collection page.
#[derive(Serialize, ToSchema)]
struct FeedPage {
    /// Owned feed definitions, newest first.
    items: Vec<Feed>,
    /// Page size.
    limit: i64,
    /// Number skipped.
    offset: i64,
}

/// Bounded refresh history scoped to this account.
#[derive(Serialize, ToSchema)]
struct JobPage {
    /// Newest job first, including failed and interrupted refreshes.
    items: Vec<DiscoveryJob>,
    /// Page size.
    limit: i64,
    /// Number skipped.
    offset: i64,
}

/// Page of saved discovery decisions.
#[derive(Serialize, ToSchema)]
struct DecisionPage {
    /// Current candidate metadata and local matches.
    items: Vec<Recommendation>,
    /// Page size.
    limit: i64,
    /// Number skipped.
    offset: i64,
}

/// Wanted candidates plus library availability across all saved items.
#[derive(Serialize, ToSchema)]
struct WishlistPage {
    #[serde(flatten)]
    page: DecisionPage,
    /// Number of saved candidates across all pages.
    total: i64,
    /// Number of saved candidates matched to registered audio.
    in_library: i64,
}

/// Keep expected domain failures stable and storage diagnostics private.
impl From<DiscoveryError> for ApiError {
    /// Ownership checks conceal another account's feed, job or candidate.
    fn from(error: DiscoveryError) -> Self {
        match error {
            DiscoveryError::NotFound => Self::NotFound,
            DiscoveryError::Conflict => Self::Conflict(
                "Discovery changed, is busy, or is cooling down; reload later",
            ),
            DiscoveryError::Invalid(message) => Self::Validation(message),
            DiscoveryError::Storage(error) => error.into(),
            DiscoveryError::Json(error) => Self::Internal(error.into()),
        }
    }
}

/// Parse IDs only after the handler has authenticated the request.
fn identifier(
    path: Result<Path<i64>, PathRejection>,
) -> Result<i64, ApiError> {
    let Path(id) =
        path.map_err(|_| ApiError::BadRequest("Invalid discovery ID"))?;
    if id <= 0 {
        return Err(ApiError::BadRequest("ID must be positive"));
    }
    Ok(id)
}

/// Validate bounded collection query parameters with the existing contract.
fn page(
    query: Result<Query<Pagination>, QueryRejection>,
) -> Result<Pagination, ApiError> {
    let Query(page) = query
        .map_err(|_| ApiError::BadRequest("Invalid pagination parameters"))?;
    page.validate()?;
    Ok(page)
}

/// Accepted refreshes are queried through the returned account-scoped URL.
fn accepted(job: DiscoveryJob) -> Response {
    private((
        StatusCode::ACCEPTED,
        [(
            header::LOCATION,
            crate::api::v1::path(format_args!(
                "/me/discovery/jobs/{}",
                job.id
            )),
        )],
        Json(job),
    ))
}

/// Read explicit and inferred preferences without contacting providers.
#[utoipa::path(get, path = "/me/discovery/profile", tag = "Discovery",
    operation_id = "get_profile",
    security(("personal_key" = [])), responses(
        (status = 200, description = "Personal discovery result",
            body = Profile),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_profile(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
) -> Result<Response, ApiError> {
    Ok(private(Json(
        db::taste::profile(&state.pool, user.id).await?,
    )))
}

/// Replace onboarding artist follows/tags using a version precondition.
#[utoipa::path(put, path = "/me/discovery/preferences", tag = "Discovery",
    operation_id = "set_preferences",
    request_body = Preferences,
    security(("personal_key" = [])), responses(
        (status = 200, description = "Personal discovery result",
            body = Preferences),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn set_preferences(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    input: Result<Json<Preferences>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(input) = input?;
    Ok(private(Json(
        db::taste::set_preferences(&state.pool, user.id, input).await?,
    )))
}

/// Generate or refresh an owned collection; external results stay outside
/// catalog.
#[utoipa::path(post, path = "/me/discovery/feeds", tag = "Discovery",
    operation_id = "create_feed",
    request_body = FeedRequest,
    security(("personal_key" = [])), responses(
        (status = 202, description = "New or already running refresh for this feed",
            body = DiscoveryJob),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn create_feed(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    input: Result<Json<FeedRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(input) = input?;
    Ok(accepted(
        state.service.start(user.id, input, user.role).await?,
    ))
}

/// Display metadata and optional information link for a manually saved track.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ManualWish {
    /// Track title.
    title: String,
    /// Display name of the credited artist.
    artist: String,
    /// Optional album title for display.
    release_title: Option<String>,
    /// Optional HTTP(S) page; the server does not fetch it.
    url: Option<String>,
}

/// Save a manual wishlist track or return the existing entry's position.
#[utoipa::path(post, path = "/me/discovery/wishlist", tag = "Discovery",
    operation_id = "add_wishlist_track", request_body = ManualWish,
    security(("personal_key" = [])), responses(
        (status = 200, body = WishlistSave, description = "Saved wishlist entry"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn add_wishlist_track(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    input: Result<Json<ManualWish>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(input) = input?;
    let saved = db::discovery::save_manual_wish(
        &state.pool,
        user.id,
        &input.title,
        &input.artist,
        input.release_title.as_deref(),
        input.url.as_deref(),
    )
    .await?;
    Ok(private(Json(saved)))
}

/// List only this account's saved discovery collections.
#[utoipa::path(get, path = "/me/discovery/feeds", tag = "Discovery",
    operation_id = "list_feeds",
    params(Pagination),
    security(("personal_key" = [])), responses(
        (status = 200, description = "Personal discovery result",
            body = FeedPage),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn list_feeds(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    query: Result<Query<Pagination>, QueryRejection>,
) -> Result<Response, ApiError> {
    let page = page(query)?;

    let items =
        db::discovery::feeds(&state.pool, user.id, page.limit, page.offset)
            .await?;
    Ok(private(Json(FeedPage {
        items,
        limit: page.limit,
        offset: page.offset,
    })))
}

/// Read collection metadata, provenance, generation time and safe warnings.
#[utoipa::path(get, path = "/me/discovery/feeds/{id}", tag = "Discovery",
    operation_id = "get_feed",
    params(("id" = i64, Path, minimum = 1)),
    security(("personal_key" = [])), responses(
        (status = 200, description = "Personal discovery result",
            body = Feed),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_feed(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    Ok(private(Json(
        db::discovery::feed(&state.pool, user.id, id).await?,
    )))
}

/// Read live-ranked suggestions or original source order with private filters.
#[utoipa::path(get, path = "/me/discovery/feeds/{id}/items", tag = "Discovery",
    operation_id = "get_items",
    params(("id" = i64, Path, minimum = 1),ItemQuery),
    security(("personal_key" = [])), responses(
        (status = 200, description = "Personal discovery result",
            body = DiscoveryPage),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_items(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    path: Result<Path<i64>, PathRejection>,
    query: Result<Query<ItemQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;

    let Query(query) = query
        .map_err(|_| ApiError::BadRequest("Invalid discovery filters"))?;
    let paging = Pagination {
        limit: query.limit,
        offset: query.offset,
    };
    paging.validate()?;
    let (feed, items) =
        db::discovery::contents(&state.pool, user.id, id).await?;
    let picks = matches!(feed.request, FeedRequest::PersonalPicks { .. });
    let mut items = if picks {
        items
            .into_iter()
            .filter(|item| {
                query.include_hidden
                    || (!item.feedback.hidden
                        && item.reaction
                            != Some(
                                crate::library::reactions::Reaction::Dislike,
                            ))
            })
            .collect()
    } else if matches!(feed.request, FeedRequest::CountryChart { .. }) {
        items
            .into_iter()
            .filter(|item| !query.missing_only || !item.has_registered_audio)
            .collect()
    } else {
        let profile = db::taste::profile(&state.pool, user.id).await?;
        crate::discovery::ranking::rank(
            items,
            &profile,
            feed.request.personalized(),
            query.include_hidden,
            query.missing_only,
        )
    };
    if matches!(feed.request, FeedRequest::Personal {})
        && !query.include_hidden
    {
        items.retain(|i| {
            i.reaction != Some(crate::library::reactions::Reaction::Like)
        });
    }
    if query.external_only {
        items.retain(|item| item.candidate.provider != "local");
    }
    let total = items.len();
    let items = items
        .into_iter()
        .skip(query.offset as usize)
        .take(query.limit as usize)
        .collect();
    Ok(private(Json(DiscoveryPage {
        version: feed.version,
        items,
        total,
        limit: query.limit,
        offset: query.offset,
    })))
}

/// Refresh a saved definition; old contents survive failed external requests.
#[utoipa::path(post, path = "/me/discovery/feeds/{id}/refresh",
    tag = "Discovery",
    operation_id = "refresh_feed",
    params(("id" = i64, Path, minimum = 1)),
    security(("personal_key" = [])), responses(
        (status = 202, description = "New or already running refresh for this feed",
            body = DiscoveryJob),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn refresh_feed(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    Ok(accepted(
        state.service.refresh(user.id, id, user.role).await?,
    ))
}

/// Read a previously seen candidate, including a hidden retained decision.
#[utoipa::path(get, path = "/me/discovery/candidates/{id}", tag = "Discovery",
    operation_id = "get_candidate",
    params(("id" = i64, Path, minimum = 1)),
    security(("personal_key" = [])), responses(
        (status = 200, description = "Personal discovery result",
            body = Recommendation),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_candidate(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    Ok(private(Json(
        db::discovery::candidate(&state.pool, user.id, id).await?,
    )))
}

/// Like/dislike, hide or retain acquisition intent before downloading exists.
#[utoipa::path(put, path = "/me/discovery/candidates/{id}/feedback",
    tag = "Discovery",
    operation_id = "set_feedback",
    params(("id" = i64, Path, minimum = 1)),
    request_body = Feedback,
    security(("personal_key" = [])), responses(
        (status = 200, description = "Personal discovery result",
            body = Feedback),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn set_feedback(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    path: Result<Path<i64>, PathRejection>,
    input: Result<Json<Feedback>, JsonRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    let Json(input) = input?;
    Ok(private(Json(
        db::discovery::feedback(&state.pool, user.id, id, input).await?,
    )))
}

/// Wishlist changes carry the last observed feedback version.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct Wanted {
    /// Last observed candidate feedback version.
    #[schema(minimum = 0)]
    version: i64,
    /// Store or remove the candidate in the personal wishlist.
    wanted: bool,
}

/// Save or remove a wishlist entry while preserving other feedback.
#[utoipa::path(put, path = "/me/discovery/candidates/{id}/wanted",
    tag = "Discovery", operation_id = "set_discovery_wanted",
    params(("id" = i64, Path, minimum = 1)),
    request_body = Wanted,
    security(("personal_key" = [])), responses(
        (status = 200, body = Feedback, description = "Wishlist decision"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn set_wanted(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    path: Result<Path<i64>, PathRejection>,
    input: Result<Json<Wanted>, JsonRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    let Json(input) = input?;
    if input.version < 0 {
        return Err(ApiError::Validation("Invalid version"));
    }
    let feedback = db::discovery::set_wanted(
        &state.pool,
        user.id,
        id,
        input.version,
        input.wanted,
    )
    .await?;
    Ok(private(Json(feedback)))
}

/// Read acquisition intent, including external recordings and whole releases.
#[utoipa::path(get, path = "/me/discovery/wishlist", tag = "Discovery",
    operation_id = "get_wishlist",
    params(Pagination),
    security(("personal_key" = [])), responses(
        (status = 200, description = "Personal discovery result",
            body = WishlistPage),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_wishlist(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    query: Result<Query<Pagination>, QueryRejection>,
) -> Result<Response, ApiError> {
    let page = page(query)?;

    let wishlist =
        db::discovery::wishlist(&state.pool, user.id, page.limit, page.offset)
            .await?;
    Ok(private(Json(WishlistPage {
        page: DecisionPage {
            items: wishlist.items,
            limit: page.limit,
            offset: page.offset,
        },
        total: wishlist.total,
        in_library: wishlist.in_library,
    })))
}

/// List only this account's refresh history.
#[utoipa::path(get, path = "/me/discovery/jobs", tag = "Discovery",
    operation_id = "list_jobs",
    params(Pagination),
    security(("personal_key" = [])), responses(
        (status = 200, description = "Personal discovery result",
            body = JobPage),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn list_jobs(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    query: Result<Query<Pagination>, QueryRejection>,
) -> Result<Response, ApiError> {
    let page = page(query)?;

    let items =
        db::discovery::jobs(&state.pool, user.id, page.limit, page.offset)
            .await?;
    Ok(private(Json(JobPage {
        items,
        limit: page.limit,
        offset: page.offset,
    })))
}

/// Read one owned refresh status, including crash interruption.
#[utoipa::path(get, path = "/me/discovery/jobs/{id}", tag = "Discovery",
    operation_id = "get_discovery_job",
    params(("id" = i64, Path, minimum = 1)),
    security(("personal_key" = [])), responses(
        (status = 200, description = "Personal discovery result",
            body = DiscoveryJob),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_job(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    path: Result<Path<i64>, PathRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;
    Ok(private(Json(
        db::discovery::job(&state.pool, user.id, id).await?,
    )))
}

/// Copy eligible matched recordings into a private ordinary playlist.
#[utoipa::path(post, path = "/me/discovery/feeds/{id}/playlist",
    tag = "Discovery",
    operation_id = "export_playlist",
    params(("id" = i64, Path, minimum = 1)),
    request_body = ExportPlaylist,
    security(("personal_key" = [])), responses(
        (status = 201, description = "Personal discovery result",
            body = PlaylistExport),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn export_playlist(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    path: Result<Path<i64>, PathRejection>,
    input: Result<Json<ExportPlaylist>, JsonRejection>,
) -> Result<Response, ApiError> {
    let id = identifier(path)?;

    let Json(input) = input?;
    if input.version <= 0 {
        return Err(ApiError::Validation("version must be positive"));
    }
    let details = crate::playlists::PlaylistDetails::new(&input.name, "")
        .map_err(ApiError::Validation)?;
    let (playlist, included, skipped) = db::discovery::export_playlist(
        &state.pool,
        user.id,
        id,
        input.version,
        details,
    )
    .await?;
    let location =
        crate::api::v1::path(format_args!("/me/playlists/{}", playlist.id));
    Ok(private((
        StatusCode::CREATED,
        [(header::LOCATION, location)],
        Json(PlaylistExport {
            playlist,
            included,
            skipped,
        }),
    )))
}

/// Review discovery decisions independently of current feed contents.
#[derive(Deserialize, IntoParams)]
#[serde(default, deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct DecisionQuery {
    /// Maximum items, default 50, range 1–100.
    limit: i64,
    /// Number skipped, nonnegative.
    offset: i64,
    /// Filter last discovery assessment, not later native Recording edits.
    reaction: Option<crate::library::reactions::Reaction>,
    /// Review hidden=true decisions or visible=false; omission includes both.
    hidden: Option<bool>,
}
impl Default for DecisionQuery {
    /// Review the first 50 decisions, including hidden candidates.
    fn default() -> Self {
        Self {
            limit: 50,
            offset: 0,
            reaction: None,
            hidden: None,
        }
    }
}

/// Review prior likes, dislikes and hidden items after a source feed refresh.
#[utoipa::path(get, path = "/me/discovery/feedback", tag = "Discovery",
    operation_id = "list_discovery_feedback", params(DecisionQuery),
    security(("personal_key" = [])),responses(
        (status = 200, description = "Retained discovery decisions",
            body = DecisionPage),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_decisions(
    CurrentUser(user): CurrentUser,
    State(state): State<DiscoveryState>,
    query: Result<Query<DecisionQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(query) = query.map_err(|_| {
        ApiError::BadRequest("Invalid discovery feedback filters")
    })?;
    Pagination {
        limit: query.limit,
        offset: query.offset,
    }
    .validate()?;
    let items = db::discovery::decisions(
        &state.pool,
        user.id,
        db::discovery::DecisionFilter {
            reaction: query.reaction,
            hidden: query.hidden,
            wanted: None,
        },
        query.limit,
        query.offset,
    )
    .await?;
    Ok(private(Json(DecisionPage {
        items,
        limit: query.limit,
        offset: query.offset,
    })))
}

#[cfg(test)]
mod tests {
    //! Real credentials, private IDs, strict validation and offline workflows.
    use super::*;
    use crate::db::discovery::collections;
    use axum::{
        Router,
        body::{Body, to_bytes},
        http::{HeaderMap, Request},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    /// Send a JSON request with optional credentials through the real router.
    async fn request(
        app: &Router,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (u16, HeaderMap, Value) {
        let mut builder = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            builder = builder
                .header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = match body {
            Some(body) => {
                builder =
                    builder.header(header::CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let response = app
            .clone()
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, headers, body)
    }

    /// File-backed API fixture retaining the worker until explicit shutdown.
    struct Fixture {
        /// Database lifetime guard.
        _dir: tempfile::TempDir,
        /// Catalog and personal discovery storage.
        pool: SqlitePool,
        /// Real complete versioned HTTP router.
        app: Router,
        /// Owned service to drain before closing SQLite.
        service: DiscoveryService,
        /// Ordinary member discovering music.
        alice: String,
        /// Administrator with no access to Alice's discovery.
        bob: String,
    }
    impl Fixture {
        /// Seed recordings and issue real keys; no authentication bypass.
        async fn new() -> Self {
            Self::with_discovery(crate::config::DiscoveryConfig::offline())
                .await
        }

        async fn with_discovery(
            config: crate::config::DiscoveryConfig,
        ) -> Self {
            Self::with_endpoint(config, None).await
        }

        async fn with_endpoint(
            config: crate::config::DiscoveryConfig,
            endpoint: Option<String>,
        ) -> Self {
            let (dir, pool) = db::discovery::tests::setup().await;
            let alice = crate::auth::token().unwrap();
            let bob = crate::auth::token().unwrap();
            for (user, key) in [(1, &alice), (2, &bob)] {
                sqlx::query(
                    "INSERT INTO user_keys (user_id,digest) VALUES (?,?)",
                )
                .bind(user)
                .bind(crate::auth::digest(key))
                .execute(&pool)
                .await
                .unwrap();
            }
            db::users::set_role(&pool, "bob", crate::auth::Role::Admin)
                .await
                .unwrap();
            let mut service =
                DiscoveryService::new(pool.clone(), config).unwrap();
            if let Some(endpoint) = endpoint {
                service.set_test_listenbrainz_base(endpoint);
            }
            let scans = crate::jobs::ScanService::new(pool.clone(), vec![]);
            let metadata = crate::jobs::metadata::MetadataService::new(
                pool.clone(),
                scans.roots(),
                crate::config::MetadataConfig::offline(),
            )
            .unwrap();
            let app = crate::api::router_with_services(
                &crate::config::AuthConfig::default(),
                &crate::config::DocsConfig { enabled: true },
                &pool,
                crate::api::Services {
                    web: None,
                    configuration: Default::default(),
                    storage: None,
                    lyrics: Default::default(),
                    scans,
                    audio_analysis:
                        crate::jobs::audio_analysis::AnalysisService::disabled(
                            &pool,
                        ),
                    metadata,
                    discovery: service.clone(),
                    imports: crate::jobs::imports::ImportService::new(
                        pool.clone(),
                        crate::config::ImportsConfig::default(),
                        None,
                    ),
                    automation: crate::config::AutomationConfig::default(),
                    clients: crate::config::ClientSettings::default(),
                    removals: crate::jobs::removals::RemovalService::new(
                        pool.clone(),
                        None,
                    ),
                },
            );
            Self {
                _dir: dir,
                pool,
                app,
                service,
                alice,
                bob,
            }
        }
    }

    async fn password_session(pool: &SqlitePool, user: i64) -> String {
        let session = crate::auth::session_token().unwrap();
        sqlx::query("INSERT INTO user_sessions VALUES(?,?,unixepoch()+600)")
            .bind(crate::auth::digest(&session))
            .bind(user)
            .execute(pool)
            .await
            .unwrap();
        session
    }

    /// The account owns its secret. Even an admin's API key cannot read
    /// status or replace a token. Failures must leave the previous link intact.
    #[tokio::test]
    async fn listenbrainz_link_is_private_and_verified_before_replacement() {
        use axum::{response::IntoResponse, routing::get};
        let mock = Router::new()
            .route(
                "/validate-token",
                get(|headers: HeaderMap| async move {
                    match headers["authorization"].to_str().unwrap() {
                        "Token first" | "Token second" => {
                            Json(json!({"valid":true})).into_response()
                        }
                        "Token invalid" => {
                            Json(json!({"valid":false})).into_response()
                        }
                        _ => axum::response::Redirect::temporary("/elsewhere")
                            .into_response(),
                    }
                }),
            )
            .route(
                "/elsewhere",
                get(|| async { Json(json!({"valid":true})) }),
            );
        let listener =
            tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let task =
            tokio::spawn(
                async move { axum::serve(listener, mock).await.unwrap() },
            );
        let f = Fixture::with_endpoint(
            crate::config::DiscoveryConfig::default(),
            Some(base),
        )
        .await;
        let path = "/api/v1/me/integrations/listenbrainz";
        for method in ["GET", "PUT", "DELETE"] {
            assert_eq!(request(&f.app, method, path, None, None).await.0, 401);
            assert_eq!(
                request(&f.app, method, path, Some(&f.bob), None).await.0,
                403
            );
        }
        let alice = password_session(&f.pool, 1).await;
        let bob = password_session(&f.pool, 2).await;
        for (token, status, expected) in [
            ("first", 204, "first"),
            ("invalid", 422, "first"),
            ("redirect", 503, "first"),
            ("second", 204, "second"),
        ] {
            let (code, _, body) = request(
                &f.app,
                "PUT",
                path,
                Some(&alice),
                Some(json!({"token":token})),
            )
            .await;
            assert_eq!(code, status, "{body}");
            assert!(body.get("token").is_none());
            let saved =
                db::integrations::token(&f.pool, 1).await.unwrap().unwrap();
            assert_eq!(saved.as_str(), expected);
        }
        task.abort();
        for (user, connected) in [(&alice, true), (&bob, false)] {
            let (code, headers, body) =
                request(&f.app, "GET", path, Some(user), None).await;
            assert_eq!(code, 200);
            assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
            assert_eq!(body, json!({"enabled":true,"connected":connected}));
        }
        for session in [&bob, &alice] {
            assert!(db::integrations::connected(&f.pool, 1).await.unwrap());
            assert_eq!(
                request(&f.app, "DELETE", path, Some(session), None).await.0,
                204
            );
        }
        assert!(!db::integrations::connected(&f.pool, 1).await.unwrap());
    }

    #[tokio::test]
    async fn disabled_provider_allows_removal_but_not_connection() {
        let f = Fixture::new().await;
        let session = password_session(&f.pool, 1).await;
        let digest = crate::auth::digest(&session);
        assert!(
            db::integrations::save(&f.pool, &digest, "test")
                .await
                .unwrap()
        );
        let path = "/api/v1/me/integrations/listenbrainz";
        assert_eq!(
            request(&f.app, "GET", path, Some(&session), None).await.2,
            json!({"enabled":false,"connected":true})
        );
        assert_eq!(
            request(
                &f.app,
                "PUT",
                path,
                Some(&session),
                Some(json!({"token":"new"}))
            )
            .await
            .0,
            409
        );
        assert_eq!(
            request(&f.app, "DELETE", path, Some(&session), None)
                .await
                .0,
            204
        );
        sqlx::query("DELETE FROM user_sessions")
            .execute(&f.pool)
            .await
            .unwrap();
        assert!(
            !db::integrations::save(&f.pool, &digest, "test")
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn rediscover_returns_only_the_accounts_eligible_favorites() {
        let f = Fixture::new().await;
        sqlx::raw_sql(
            "INSERT INTO recordings (id,title) VALUES (4,'Disliked');
             INSERT INTO releases(id,title,kind) VALUES (1,'Album','album');
             INSERT INTO release_tracks
                 (release_id,recording_id,disc_number,position) VALUES (1,1,1,1);
             INSERT INTO audio_files (recording_id,path,format) VALUES
                 (1,'/music/one.flac','flac'), (2,'/music/two.flac','flac'),
                 (4,'/music/four.flac','flac');
             INSERT INTO recording_reactions VALUES
                 (1,1,'like',CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),(1,2,'like',CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),
                 (1,3,'like',CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),
                 (1,4,'dislike',CAST(round(unixepoch('subsec') * 1000) AS INTEGER));
             INSERT INTO playback_events
                 (user_id,event_id,recording_id,reported_recording_id,title,started_at,listened_ms,kind)
                 VALUES (1,'short',1,1,'Track',unixepoch(),1000,'short'),
                        (1,'full',2,2,'Track',unixepoch(),1000,'full'),
                        (2,'other',1,1,'Track',unixepoch(),1000,'full');",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let path = "/api/v1/me/discovery/rediscover";
        assert_eq!(request(&f.app, "GET", path, None, None).await.0, 401);

        let (status, headers, body) =
            request(&f.app, "GET", path, Some(&f.alice), None).await;
        assert_eq!(status, 200);
        assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], 1);
        assert_eq!(items[0]["files"][0]["format"], "flac");
        assert_eq!(items[0]["release"], json!({"id": 1, "title": "Album"}));

        let (_, _, other) =
            request(&f.app, "GET", path, Some(&f.bob), None).await;
        assert_eq!(other["items"], json!([]));
        f.service.close().await;
    }

    #[tokio::test]
    async fn unheard_rotates_artists_and_filters_by_account() {
        let f = Fixture::new().await;
        sqlx::raw_sql(
            "INSERT INTO recordings (id,title) VALUES
                 (4,'Disliked'),(5,'Missing audio'),(6,'Familiar'),
                 (7,'Also familiar'),(8,'Unfamiliar'),(9,'Pending removal');
             INSERT INTO releases(id,title,kind) VALUES (1,'Album','album');
             INSERT INTO release_tracks
                 (release_id,recording_id,disc_number,position) VALUES (1,1,1,1);
             INSERT INTO recording_artists VALUES
                 (4,1,0),(6,1,0),(7,1,0),(8,2,0),(9,2,0);
             INSERT INTO audio_files (recording_id,path,format) VALUES
                 (1,'/music/one.flac','flac'), (2,'/music/two.flac','flac'),
                 (3,'/music/three.flac','flac'), (4,'/music/four.flac','flac'),
                 (6,'/music/six.flac','flac'), (7,'/music/seven.flac','flac'),
                 (8,'/music/eight.flac','flac'), (9,'/music/nine.flac','flac');
             INSERT INTO file_removals (recording_id,file_id,path,remove_file)
                 SELECT recording_id,id,path,0 FROM audio_files
                 WHERE recording_id=9;
             INSERT INTO recording_reactions VALUES
                 (1,1,'like',CAST(round(unixepoch('subsec') * 1000) AS INTEGER)),
                 (1,4,'dislike',CAST(round(unixepoch('subsec') * 1000) AS INTEGER));
             INSERT INTO playback_events
                 (user_id,event_id,recording_id,reported_recording_id,title,started_at,listened_ms,kind)
                 VALUES (1,'short',3,3,'Track',unixepoch(),1000,'short'),
                        (1,'old-full',2,2,'Track',1,1000,'full'),
                        (2,'other-full',1,1,'Track',unixepoch(),1000,'full');",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let path = "/api/v1/me/discovery/unheard";
        let ids = |body: Value| {
            body["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["id"].as_i64().unwrap())
                .collect::<Vec<_>>()
        };
        let (status, headers, body) =
            request(&f.app, "GET", path, Some(&f.alice), None).await;
        assert_eq!(status, 200);
        assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(
            body["items"][0]["release"],
            json!({"id": 1, "title": "Album"})
        );
        assert!(body["items"][1]["release"].is_null());
        assert_eq!(ids(body), [1, 3, 6, 8, 7]);

        let (_, _, other) =
            request(&f.app, "GET", path, Some(&f.bob), None).await;
        assert_eq!(ids(other), [2, 3, 4, 8, 6, 7]);
        let (status, _, _) = request(
            &f.app,
            "POST",
            "/api/v1/me/history",
            Some(&f.alice),
            Some(json!({
                "event_id": "new-full",
                "recording_id": 1,
                "started_at": 1,
                "listened_ms": 15000,
                "duration_ms": 22000
            })),
        )
        .await;
        assert!(matches!(status, 200 | 201));
        let (_, _, updated) =
            request(&f.app, "GET", path, Some(&f.alice), None).await;
        assert_eq!(ids(updated), [6, 3, 7, 8]);
        f.service.close().await;
    }

    /// Verify eligibility and publication with only the expected radio cached.
    async fn first_picks(f: &Fixture, radio: &str) -> i64 {
        let recording = "12345678-1234-1234-1234-123456789acf";
        let item = db::discovery::tests::suggestion(
            "listenbrainz",
            recording,
            "Discovery",
            Some(recording),
        );
        for (cache, key, value) in [
            ("picks-radio-v1", radio, json!([recording])),
            ("picks-metadata-v1", recording, json!([item.candidate])),
        ] {
            db::discovery::cache(
                &f.pool,
                cache,
                &crate::discovery::digest(key),
                &value,
                60,
            )
            .await
            .unwrap();
        }
        let root = "/api/v1/me/discovery";
        let status = request(
            &f.app,
            "GET",
            &format!("{root}/personal-picks"),
            Some(&f.alice),
            None,
        )
        .await
        .2;
        assert_eq!(status["has_taste"], true);
        assert_eq!(status["needs_artist_link"], false);
        let (code, _, job) = request(
            &f.app,
            "POST",
            &format!("{root}/feeds"),
            Some(&f.alice),
            Some(json!({"kind":"personal_picks"})),
        )
        .await;
        assert_eq!(code, 202);
        f.service.close().await;
        let id = job["feed_id"].as_i64().unwrap();
        let recent = db::discovery::picks_recent(&f.pool, id).await.unwrap();
        assert_eq!(recent[0].0.0, [radio]);
        assert_eq!(recent[0].1.0, [format!("recording:{recording}")]);
        id
    }

    /// A tagged library starts Personal Picks without history or artist IDs.
    #[tokio::test]
    async fn personal_picks_can_start_cold_with_only_genres() {
        let mut config = crate::config::DiscoveryConfig {
            enabled: true,
            user_agent: "Shprotify tests (test@example.org)".into(),
            ..Default::default()
        };
        config.musicbrainz.enabled = false;
        let f = Fixture::with_discovery(config).await;
        sqlx::raw_sql(
            "INSERT INTO genres(id,name,name_key) VALUES (19,'Dream Pop','dream pop');
             UPDATE recordings SET genres_manual=1 WHERE id=2;
             INSERT INTO recording_genres VALUES (2,19);
             INSERT INTO audio_files (recording_id,path,format)
                VALUES (2,'/music/fixture.flac','flac');"
        ).execute(&f.pool).await.unwrap();
        let id = first_picks(&f, "tag:dream pop").await;
        let root = "/api/v1/me/discovery";
        let page = request(
            &f.app,
            "GET",
            &format!("{root}/feeds/{id}/items"),
            Some(&f.alice),
            None,
        )
        .await
        .2;
        assert_eq!(page["items"][0]["candidate"]["title"], "Discovery");
        assert_eq!(
            page["items"][0]["reasons"][0],
            "From your library genres: dream pop"
        );
    }

    /// A cold library can use a cached match without editing catalog metadata.
    #[tokio::test]
    async fn picks_use_artist_and_title_without_genres_or_confirmed_ids() {
        let config = crate::config::DiscoveryConfig {
            enabled: true,
            user_agent: "Shprotify tests (test@example.org)".into(),
            ..Default::default()
        };
        let f = Fixture::with_discovery(config).await;
        sqlx::query(
            "INSERT INTO audio_files(recording_id,path,format)
                     VALUES (2,'/music/kino.flac','flac')",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let artist = "12345678-1234-1234-1234-123456789ac0";
        let lookup = json!(["Кино", "Группа крови"]).to_string();
        db::discovery::cache(
            &f.pool,
            "picks-artist-v1",
            &crate::discovery::digest(&lookup),
            &json!(artist),
            60,
        )
        .await
        .unwrap();
        first_picks(&f, &format!("artist:{artist}")).await;
        let linked: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM catalog_metadata
             WHERE entity_type='artist' AND mbid IS NOT NULL)",
        )
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert!(!linked);
    }

    /// External picks use a dedicated feed and exclude playable local matches.
    #[tokio::test]
    async fn generates_track_picks_and_retains_a_saved_candidate() {
        let mut config = crate::config::DiscoveryConfig {
            enabled: true,
            user_agent: "Shprotify tests (test@example.org)".into(),
            ..Default::default()
        };
        config.musicbrainz.enabled = false;
        let f = Fixture::with_discovery(config).await;
        let root = "/api/v1/me/discovery";
        let overview = format!("{root}/personal-picks?provider=listenbrainz");
        let artist_id = "12345678-1234-1234-1234-123456789abc";
        let other_id = "12345678-1234-1234-1234-123456789abd";
        let pref = request(
            &f.app,
            "PUT",
            &format!("{root}/preferences"),
            Some(&f.alice),
            Some(json!({"version":0,"artist_ids":[1],"tags":[]})),
        )
        .await;
        assert_eq!(pref.0, 200);
        let missing = request(&f.app, "GET", &overview, Some(&f.alice), None)
            .await
            .2;
        assert_eq!(missing["needs_artist_link"], true);
        assert_eq!(missing["providers"], json!(["listenbrainz"]));
        sqlx::query("UPDATE catalog_metadata SET mbid=? WHERE entity_type='artist' AND entity_id=1")
            .bind(artist_id).execute(&f.pool).await.unwrap();
        sqlx::query("INSERT INTO audio_files (recording_id,path,format) VALUES (2,'/music/kino.flac','flac')")
            .execute(&f.pool).await.unwrap();
        let new_id = "12345678-1234-1234-1234-123456789abe";
        let suggestions = [
            db::discovery::tests::suggestion(
                "listenbrainz",
                other_id,
                "Группа крови",
                Some(other_id),
            ),
            db::discovery::tests::suggestion(
                "listenbrainz",
                new_id,
                "New recording",
                Some(new_id),
            ),
        ];
        let mut items: Vec<_> =
            suggestions.into_iter().map(|s| s.candidate).collect();
        items[1].release_title = Some("New album".into());
        items[1].release_date = Some("2025-03-26".into());
        items[1].duration_ms = Some(245_000);
        db::discovery::cache(
            &f.pool,
            "picks-radio-v1",
            &crate::discovery::digest(&format!("artist:{artist_id}")),
            &json!([other_id, new_id]),
            60,
        )
        .await
        .unwrap();
        db::discovery::cache(
            &f.pool,
            "picks-metadata-v1",
            &crate::discovery::digest(&format!("{other_id},{new_id}")),
            &json!(items),
            60,
        )
        .await
        .unwrap();
        let (status, _, job) = request(
            &f.app,
            "POST",
            &format!("{root}/feeds"),
            Some(&f.alice),
            Some(json!({"kind":"personal_picks","provider":"listenbrainz"})),
        )
        .await;
        assert_eq!(status, 202);
        f.service.close().await;
        let saved = request(&f.app, "GET", &overview, Some(&f.alice), None)
            .await
            .2;
        assert_eq!(saved["needs_artist_link"], false);
        assert_eq!(saved["job"]["status"], "completed");
        assert_eq!(saved["feed"]["id"], job["feed_id"]);
        let page = request(
            &f.app,
            "GET",
            &format!("{root}/feeds/{}/items", job["feed_id"]),
            Some(&f.alice),
            None,
        )
        .await
        .2;
        assert_eq!(page["total"], 1);
        let candidate = &page["items"][0]["candidate"];
        assert_eq!(candidate["title"], "New recording");
        assert_eq!(candidate["release_title"], "New album");
        assert_eq!(candidate["release_date"], "2025-03-26");
        assert_eq!(candidate["duration_ms"], 245_000);
        let id = &page["items"][0]["id"];
        assert_eq!(
            request(
                &f.app,
                "PUT",
                &format!("{root}/candidates/{id}/wanted"),
                Some(&f.alice),
                Some(json!({"version":0,"wanted":true})),
            )
            .await
            .0,
            200
        );
        let list = request(
            &f.app,
            "GET",
            &format!("{root}/wishlist"),
            Some(&f.alice),
            None,
        )
        .await
        .2;
        assert_eq!(list["total"], 1);
        assert_eq!(list["in_library"], 0);
        assert_eq!(&list["items"][0]["id"], id);
        assert_eq!(&list["items"][0]["candidate"], candidate);
    }

    /// The full local workflow needs no external credentials or audio files.
    #[tokio::test]
    async fn generates_offline_personal_feed_and_keeps_feedback_private() {
        let f = Fixture::new().await;
        let root = "/api/v1/me/discovery";
        let overview = format!("{root}/personal-picks");
        let (_, _, cold) =
            request(&f.app, "GET", &overview, Some(&f.alice), None).await;
        assert_eq!(
            cold,
            json!({"provider_enabled":false,"providers":[],"has_taste":false,"needs_artist_link":false,
                "feed":null,"job":null})
        );
        let pref = request(
            &f.app,
            "PUT",
            &format!("{root}/preferences"),
            Some(&f.alice),
            Some(json!({"version":0,"artist_ids":[1],
                "tags":["русский рок"]})),
        )
        .await;
        assert_eq!(pref.0, 200);
        let (status, headers, job) = request(
            &f.app,
            "POST",
            &format!("{root}/feeds"),
            Some(&f.alice),
            Some(json!({"kind":"personal"})),
        )
        .await;
        assert_eq!(status, 202);
        assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
        let job_url = headers[header::LOCATION].to_str().unwrap();
        f.service.close().await;
        let completed =
            request(&f.app, "GET", job_url, Some(&f.alice), None).await;
        assert_eq!(completed.2["status"], "completed");
        let (_, _, saved) =
            request(&f.app, "GET", &overview, Some(&f.alice), None).await;
        assert_eq!(saved["has_taste"], true);
        assert!(saved["feed"].is_null());
        assert!(saved["job"].is_null());
        assert_eq!(
            request(&f.app, "GET", job_url, Some(&f.bob), None).await.0,
            404
        );
        let feed = format!("{root}/feeds/{}", job["feed_id"]);
        let page = request(
            &f.app,
            "GET",
            &format!("{feed}/items?limit=2"),
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(page.0, 200);
        assert_eq!(page.2["total"], 3);
        assert_eq!(page.2["items"].as_array().unwrap().len(), 2);
        let (_, _, external) = request(
            &f.app,
            "GET",
            &format!("{feed}/items?external_only=true"),
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(external["total"], 0);
        let item = &page.2["items"][0];
        assert_eq!(item["candidate"]["artists"][0]["name"], "Кино");
        assert!(item["reasons"].as_array().unwrap().len() >= 2);
        let candidate = format!("{root}/candidates/{}", item["id"]);
        let feedback = format!("{candidate}/feedback");
        assert_eq!(
            request(&f.app, "GET", &candidate, Some(&f.bob), None)
                .await
                .0,
            404
        );
        let liked = request(
            &f.app,
            "PUT",
            &feedback,
            Some(&f.alice),
            Some(json!({"version":0,"reaction":"like","hidden":false,
                "wanted":true})),
        )
        .await;
        assert_eq!(liked.0, 200);
        assert_eq!(liked.2["version"], 1);
        assert_eq!(
            request(
                &f.app,
                "GET",
                "/api/v1/me/favorites",
                Some(&f.alice),
                None
            )
            .await
            .2["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            request(
                &f.app,
                "GET",
                &format!("{root}/wishlist"),
                Some(&f.alice),
                None
            )
            .await
            .2["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            request(
                &f.app,
                "GET",
                &format!("{root}/wishlist"),
                Some(&f.bob),
                None
            )
            .await
            .2["items"],
            json!([])
        );
        let hidden = request(
            &f.app,
            "PUT",
            &feedback,
            Some(&f.alice),
            Some(json!({"version":1,"reaction":"like","hidden":true,
                "wanted":true})),
        )
        .await;
        assert_eq!(hidden.0, 200);
        let visible = request(
            &f.app,
            "GET",
            &format!("{feed}/items"),
            Some(&f.alice),
            None,
        )
        .await
        .2;
        assert_eq!(visible["total"], 2);
        let reviewed = request(
            &f.app,
            "GET",
            &format!("{feed}/items?include_hidden=true"),
            Some(&f.alice),
            None,
        )
        .await
        .2;
        assert_eq!(reviewed["total"], 3);
        let decisions = request(
            &f.app,
            "GET",
            &format!("{root}/feedback?hidden=true&reaction=like"),
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(decisions.2["items"].as_array().unwrap().len(), 1);
        let exported = request(
            &f.app,
            "POST",
            &format!("{feed}/playlist"),
            Some(&f.alice),
            Some(json!({"version":1,"name":"Discovered"})),
        )
        .await;
        assert_eq!(exported.0, 201);
        assert_eq!(exported.2["included"], 2);
        assert_eq!(exported.2["skipped"], 1);
        assert_eq!(exported.2["playlist"]["is_public"], false);
        assert_eq!(exported.2["playlist"]["track_count"], 2);
        let recording = item["local_id"].as_i64().unwrap();
        let reaction_path =
            format!("/api/v1/me/recordings/{recording}/reaction");
        assert_eq!(
            request(
                &f.app,
                "PUT",
                &reaction_path,
                Some(&f.alice),
                Some(json!({"reaction":"dislike"}))
            )
            .await
            .0,
            200,
        );
        let wanted = format!("{candidate}/wanted");
        let decision = json!({"version":2,"wanted":false});
        assert_eq!(
            request(
                &f.app,
                "PUT",
                &wanted,
                Some(&f.bob),
                Some(decision.clone())
            )
            .await
            .0,
            404,
        );
        let (status, _, saved) = request(
            &f.app,
            "PUT",
            &wanted,
            Some(&f.alice),
            Some(decision.clone()),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(
            saved,
            json!({"version":3,"reaction":"like","hidden":true,"wanted":false}),
        );
        assert_eq!(
            request(&f.app, "PUT", &wanted, Some(&f.alice), Some(decision))
                .await
                .0,
            409,
        );
        assert_eq!(
            request(&f.app, "GET", &reaction_path, Some(&f.alice), None)
                .await
                .2["reaction"],
            "dislike",
        );
        assert_eq!(
            request(&f.app, "GET", &feed, Some(&f.bob), None).await.0,
            404
        );
        assert_eq!(
            request(
                &f.app,
                "GET",
                &format!("{root}/jobs"),
                Some(&f.bob),
                None
            )
            .await
            .2["items"],
            json!([])
        );
        assert_eq!(
            request(
                &f.app,
                "GET",
                &format!("{root}/feeds"),
                Some(&f.bob),
                None
            )
            .await
            .2["items"],
            json!([])
        );
        f.pool.close().await;
    }

    /// Authentication wins over malformed IDs/bodies; filters are bounded.
    #[tokio::test]
    async fn saves_manual_wishes_privately_and_returns_duplicate_position() {
        let f = Fixture::new().await;
        let path = "/api/v1/me/discovery/wishlist";
        let wish = json!({
            "title": "North Wind", "artist": "Сова",
            "release_title": "  Winter songs  ",
            "url": "https://artist.example/track"
        });
        let (status, _, saved) =
            request(&f.app, "POST", path, Some(&f.alice), Some(wish.clone()))
                .await;
        assert_eq!(status, 200);
        let id = saved["id"].as_i64().unwrap();
        assert_eq!(saved["already_saved"], false);
        assert_eq!(saved["position"], 0);

        let other_entry = json!({"title":"Other track", "artist":"Сова"});
        assert_eq!(
            request(&f.app, "POST", path, Some(&f.alice), Some(other_entry))
                .await
                .0,
            200
        );
        let (_, _, duplicate) = request(
            &f.app,
            "POST",
            path,
            Some(&f.alice),
            Some(json!({"title":" north   WIND ", "artist":"сова"})),
        )
        .await;
        assert_eq!(
            duplicate,
            json!({"id": id, "already_saved":true, "position":1})
        );
        let (_, _, list) =
            request(&f.app, "GET", path, Some(&f.alice), None).await;
        assert_eq!(list["total"], 2);
        assert_eq!(list["items"][1]["candidate"]["url"], wish["url"]);
        assert_eq!(
            list["items"][1]["candidate"]["release_title"],
            "Winter songs"
        );
        assert!(list["items"][0]["candidate"]["release_title"].is_null());
        assert_eq!(
            request(
                &f.app,
                "POST",
                path,
                Some(&f.alice),
                Some(json!({
                    "title":"Invalid album", "artist":"Сова",
                    "release_title":"Winter\nsongs"
                })),
            )
            .await
            .0,
            422
        );

        let item = format!("/api/v1/me/discovery/candidates/{id}");
        assert_eq!(
            request(&f.app, "GET", &item, Some(&f.bob), None).await.0,
            404
        );
        let (_, _, other) =
            request(&f.app, "POST", path, Some(&f.bob), Some(wish)).await;
        assert_ne!(other["id"], id);
        for url in ["javascript:alert(1)", "https://user:pass@example.com/"] {
            let input =
                json!({"title":"Invalid link", "artist":"Сова", "url":url});
            assert_eq!(
                request(&f.app, "POST", path, Some(&f.alice), Some(input))
                    .await
                    .0,
                422
            );
        }
        f.service.close().await;
        f.pool.close().await;
    }

    #[tokio::test]
    async fn public_mixes_use_shared_metadata_and_private_feeds() {
        let mut config = crate::config::DiscoveryConfig {
            enabled: true,
            user_agent: "Shprotify tests (test@example.org)".into(),
            ..Default::default()
        };
        config.apple_music = serde_json::from_value(json!({
            "enabled": true,
            "countries": {"us": "США"},
        }))
        .unwrap();
        let f = Fixture::with_discovery(config).await;
        let root = "/api/v1/me/discovery";
        let track = db::discovery::tests::suggestion(
            "apple-music",
            "apple-track",
            "Chart track",
            None,
        );
        collections::admit(&f.pool, "chart-us", "apple-music", 60, false)
            .await
            .unwrap();
        collections::publish(
            &f.pool,
            "chart-us",
            db::discovery::tests::generated(vec![track]),
        )
        .await
        .unwrap();
        collections::admit(&f.pool, "genre-pop", "listenbrainz", 60, false)
            .await
            .unwrap();
        collections::publish(
            &f.pool,
            "genre-pop",
            db::discovery::tests::generated(vec![]),
        )
        .await
        .unwrap();
        let (code, _, countries) = request(
            &f.app,
            "GET",
            "/api/v1/discovery/charts/countries",
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(code, 200);
        assert_eq!(
            countries,
            json!([{"id":"chart-us","code":"us","name":"США"}])
        );
        let (code, _, _) = request(
            &f.app,
            "GET",
            "/api/v1/discovery/collections/chart-jp",
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(code, 404);
        let (code, _, _) = request(
            &f.app,
            "POST",
            &format!("{root}/feeds"),
            Some(&f.alice),
            Some(json!({"kind":"country_chart","country":"jp"})),
        )
        .await;
        assert_eq!(code, 422);
        let (code, _, genres) = request(
            &f.app,
            "GET",
            "/api/v1/discovery/genres",
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(code, 200);
        assert_eq!(genres.as_array().unwrap().len(), 18);
        let collection = "/api/v1/discovery/collections/chart-us";
        let (code, _, _) = request(
            &f.app,
            "POST",
            &format!("{collection}/refresh"),
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(code, 403);
        f.service.close().await;
        let mut shared_candidate = None;
        for token in [&f.alice, &f.bob] {
            let (_, _, status) =
                request(&f.app, "GET", collection, Some(token), None).await;
            assert_eq!(status["version"], 1);
            let (_, _, chart) = request(
                &f.app,
                "GET",
                &format!("{collection}/items"),
                Some(token),
                None,
            )
            .await;
            let item = &chart["items"][0];
            assert_eq!(item["candidate"]["title"], "Chart track");
            let candidate_id = item["id"].as_i64().unwrap();
            assert_eq!(
                *shared_candidate.get_or_insert(candidate_id),
                candidate_id
            );
        }
        let (_, _, mix) = request(
            &f.app,
            "GET",
            "/api/v1/discovery/collections/genre-pop/items",
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(mix["items"], json!([]));
        f.pool.close().await;
    }

    #[tokio::test]
    async fn validates_requests_and_documents_personal_operations() {
        let f = Fixture::new().await;
        let root = "/api/v1/me/discovery";
        for (method, suffix) in [
            ("GET", "/profile"),
            ("GET", "/rediscover"),
            ("GET", "/unheard"),
            ("GET", "/personal-mixes/on-repeat"),
            ("GET", "/daily"),
            ("GET", "/moods"),
            ("GET", "/moods/calm"),
            ("GET", "/personal-picks"),
            ("PUT", "/preferences"),
            ("POST", "/feeds"),
            ("GET", "/feeds"),
            ("GET", "/feeds/bad"),
            ("GET", "/feeds/1/items"),
            ("POST", "/feeds/1/refresh"),
            ("GET", "/candidates/1"),
            ("PUT", "/candidates/1/feedback"),
            ("PUT", "/candidates/1/wanted"),
            ("GET", "/wishlist"),
            ("POST", "/wishlist"),
            ("GET", "/feedback"),
            ("GET", "/jobs"),
            ("GET", "/jobs/1"),
            ("POST", "/feeds/1/playlist"),
        ] {
            let result = request(
                &f.app,
                method,
                &format!("{root}{suffix}"),
                None,
                Some(json!({"bad":true})),
            )
            .await;
            assert_eq!(result.0, 401, "{method} {suffix}");
            assert_eq!(result.1[header::WWW_AUTHENTICATE], "Bearer");
        }
        for body in [
            json!({"kind":"chart"}),
            json!({"kind":"weekly_top"}),
            json!({"kind":"weekly_top","extra":true}),
            json!({"kind":"playlist","playlist_id":"../secret"}),
        ] {
            assert_eq!(
                request(
                    &f.app,
                    "POST",
                    &format!("{root}/feeds"),
                    Some(&f.alice),
                    Some(body)
                )
                .await
                .0,
                422
            );
        }
        for suffix in [
            "/feeds?limit=0",
            "/jobs?offset=-1",
            "/wishlist?user_id=2",
            "/feeds/bad",
        ] {
            assert_eq!(
                request(
                    &f.app,
                    "GET",
                    &format!("{root}{suffix}"),
                    Some(&f.alice),
                    None
                )
                .await
                .0,
                400
            );
        }
        let schema =
            request(&f.app, "GET", "/openapi.json", None, None).await.2;
        let mut count = 0;
        for (path, methods) in schema["paths"].as_object().unwrap() {
            if path.starts_with(root) {
                for method in ["get", "post", "put"] {
                    if !methods[method].is_null() {
                        count += 1;
                        assert_eq!(
                            methods[method]["security"],
                            json!([{"personal_key":[]}])
                        );
                    }
                }
            }
        }
        assert_eq!(count, 24);
        for (path, method) in [
            ("/discovery/charts/countries", "get"),
            ("/discovery/genres", "get"),
            ("/discovery/collections/{id}", "get"),
            ("/discovery/collections/{id}/items", "get"),
            ("/discovery/collections/{id}/refresh", "post"),
            ("/discovery/collections/{id}/radio", "post"),
        ] {
            assert_eq!(
                schema["paths"][format!("/api/v1{path}")][method]["security"],
                json!([{"personal_key":[]}]),
            );
        }
        assert_eq!(
            request(
                &f.app,
                "POST",
                &format!("{root}/feeds/1/radio"),
                Some(&f.alice),
                None
            )
            .await
            .0,
            422
        );
        assert_eq!(
            request(
                &f.app,
                "GET",
                &format!("{root}/moods/calm"),
                Some(&f.alice),
                None
            )
            .await
            .2,
            json!({"status":"disabled","items":[]})
        );
        assert_eq!(
            request(
                &f.app,
                "GET",
                &format!("{root}/moods/invalid"),
                Some(&f.alice),
                None
            )
            .await
            .0,
            422
        );
        f.service.close().await;
        f.pool.close().await;
    }
}
