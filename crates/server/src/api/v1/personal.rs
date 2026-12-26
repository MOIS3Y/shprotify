//! Authenticated personal reactions and the dynamic favorites playlist.

use super::{
    error::{ApiError, ErrorResponse},
    pagination::Pagination,
};
use crate::{
    auth::CurrentUser,
    db::{self, users::ManagedUser},
    library::reactions::{
        Favorite, FavoriteArtist, FavoriteRelease, Reaction, ReactionState,
    },
};
use axum::{
    Json,
    extract::{
        Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::header,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

/// Register routes whose account is derived only from bearer authentication.
pub(super) fn router(pool: SqlitePool) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(me))
        .routes(routes!(get_reaction, set_reaction, clear_reaction))
        .routes(routes!(favorites))
        .routes(routes!(favorite_artists))
        .routes(routes!(favorite_releases))
        .merge(
            OpenApiRouter::new()
                .routes(routes!(batch_reactions))
                .layer(axum::extract::DefaultBodyLimit::max(16 * 1024)),
        )
        .with_state(pool)
}

/// Explicit assessment; DELETE represents neutral preferences.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct SetReaction {
    /// Replace the user's assessment with like or dislike.
    #[schema(required = true, nullable = false)]
    reaction: Option<Reaction>,
}

/// Dynamic favorites, available even when empty without a copied playlist.
#[derive(Serialize, ToSchema)]
struct FavoritePage<T = Favorite> {
    /// Current likes in the requested order, newest first by default.
    items: Vec<T>,
    /// Maximum entries in the page.
    limit: i64,
    /// Number of entries skipped.
    offset: i64,
    /// Total current likes for the authenticated account.
    total: i64,
}

/// Read the authenticated account's own profile without credentials.
#[utoipa::path(get, path = "/me", tag = "Account",
    security(("personal_key" = [])), responses(
        (status = 200, body = ManagedUser, description = "Current account"),
        (status = 401, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn me(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
) -> Result<Response, ApiError> {
    let profile = db::users::profile(&pool, user.id)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(profile)).into_response())
}

/// Read an assessment; neutral returns null for existing recordings.
#[utoipa::path(get, path = "/me/recordings/{id}/reaction", tag = "Favorites",
    security(("personal_key" = [])),
    params(("id" = i64, Path, minimum = 1, description = "Recording ID")),
    responses(
        (status = 200, body = ReactionState, description = "Assessment"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_reaction(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
) -> Result<Json<ReactionState>, ApiError> {
    let Path(id) =
        id.map_err(|_| ApiError::BadRequest("Invalid recording ID"))?;
    Ok(Json(
        db::reactions::find(&pool, user.id, id)
            .await?
            .ok_or(ApiError::NotFound)?,
    ))
}

/// Replace an assessment; repeated likes preserve their favorites position.
#[utoipa::path(put, path = "/me/recordings/{id}/reaction", tag = "Favorites",
    security(("personal_key" = [])), request_body = SetReaction,
    params(("id" = i64, Path, minimum = 1, description = "Recording ID")),
    responses(
        (status = 200, body = ReactionState, description = "Stored"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn set_reaction(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
    payload: Result<Json<SetReaction>, JsonRejection>,
) -> Result<Json<ReactionState>, ApiError> {
    let Path(id) =
        id.map_err(|_| ApiError::BadRequest("Invalid recording ID"))?;
    let Json(input) = payload.map_err(ApiError::from)?;
    let reaction = input
        .reaction
        .ok_or(ApiError::Validation("reaction must be like or dislike"))?;
    Ok(Json(
        db::reactions::set(&pool, user.id, id, Some(reaction))
            .await?
            .ok_or(ApiError::NotFound)?,
    ))
}

/// Clear the assessment and remove the recording from favorites atomically.
#[utoipa::path(delete, path = "/me/recordings/{id}/reaction",
    tag = "Favorites",
    security(("personal_key" = [])),
    params(("id" = i64, Path, minimum = 1, description = "Recording ID")),
    responses(
        (status = 200, body = ReactionState, description = "Cleared"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn clear_reaction(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
) -> Result<Json<ReactionState>, ApiError> {
    let Path(id) =
        id.map_err(|_| ApiError::BadRequest("Invalid recording ID"))?;
    Ok(Json(
        db::reactions::set(&pool, user.id, id, None)
            .await?
            .ok_or(ApiError::NotFound)?,
    ))
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct FavoriteFilter {
    #[param(minimum = 1, maximum = 100, default = 50)]
    limit: Option<i64>,
    #[param(minimum = 0, default = 0)]
    offset: Option<i64>,
    /// Case-insensitive literal search over titles, artists, and releases.
    #[param(max_length = 255)]
    q: Option<String>,
    sort: Option<db::reactions::FavoriteSort>,
    direction: Option<db::reactions::FavoriteDirection>,
}

fn parse_filter(
    query: Result<Query<FavoriteFilter>, QueryRejection>,
) -> Result<(Pagination, db::reactions::FavoriteBrowse), ApiError> {
    let Query(filter) =
        query.map_err(|_| ApiError::BadRequest("Invalid query"))?;
    let defaults = Pagination::default();
    let page = Pagination {
        limit: filter.limit.unwrap_or(defaults.limit),
        offset: filter.offset.unwrap_or(defaults.offset),
    };
    page.validate()?;
    let search = filter
        .q
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty());
    if search
        .as_ref()
        .is_some_and(|text| text.chars().count() > 255)
    {
        return Err(ApiError::BadRequest("Favorites search is too long"));
    }
    let browse = db::reactions::FavoriteBrowse {
        search,
        sort: filter.sort.unwrap_or_default(),
        direction: filter.direction,
    };
    Ok((page, browse))
}

/// Read this user's current likes, with catalog titles and bounded pagination.
#[utoipa::path(get, path = "/me/favorites", tag = "Favorites",
    security(("personal_key" = [])), params(FavoriteFilter), responses(
        (status = 200, body = FavoritePage<Favorite>, description = "Favorites"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn favorites(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
    query: Result<Query<FavoriteFilter>, QueryRejection>,
) -> Result<Json<FavoritePage>, ApiError> {
    let (page, browse) = parse_filter(query)?;
    let (items, total) = db::reactions::favorites_page(
        &pool,
        user.id,
        page.limit,
        page.offset,
        &browse,
    )
    .await?;
    Ok(Json(FavoritePage {
        items,
        limit: page.limit,
        offset: page.offset,
        total,
    }))
}

/// Search liked artists by name. Sort by added_at (default) or artist.
/// Undated likes follow dated ones in either time order.
#[utoipa::path(get, path = "/me/favorites/artists", tag = "Favorites",
    security(("personal_key" = [])), params(FavoriteFilter), responses(
        (status = 200, body = FavoritePage<FavoriteArtist>, description = "Liked artists"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn favorite_artists(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
    query: Result<Query<FavoriteFilter>, QueryRejection>,
) -> Result<Json<FavoritePage<FavoriteArtist>>, ApiError> {
    use db::reactions::FavoriteSort::{AddedAt, Artist};
    let (page, browse) = parse_filter(query)?;
    if !matches!(browse.sort, AddedAt | Artist) {
        return Err(ApiError::BadRequest("Use added_at or artist sort"));
    }
    let (items, total) = db::reactions::catalog::artists(
        &pool,
        user.id,
        page.limit,
        page.offset,
        &browse,
    )
    .await?;
    Ok(Json(FavoritePage {
        items,
        total,
        limit: page.limit,
        offset: page.offset,
    }))
}

/// Search liked releases by title or artist. Sort by added_at (default),
/// release or artist. Undated likes follow dated ones in either time order.
#[utoipa::path(get, path = "/me/favorites/releases", tag = "Favorites",
    security(("personal_key" = [])), params(FavoriteFilter), responses(
        (status = 200, body = FavoritePage<FavoriteRelease>, description = "Liked releases"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn favorite_releases(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
    query: Result<Query<FavoriteFilter>, QueryRejection>,
) -> Result<Json<FavoritePage<FavoriteRelease>>, ApiError> {
    use db::reactions::FavoriteSort::{AddedAt, Artist, Release};
    let (page, browse) = parse_filter(query)?;
    if !matches!(browse.sort, AddedAt | Artist | Release) {
        return Err(ApiError::BadRequest(
            "Use added_at, release or artist sort",
        ));
    }
    let (items, total) = db::reactions::catalog::releases(
        &pool,
        user.id,
        page.limit,
        page.offset,
        &browse,
    )
    .await?;
    Ok(Json(FavoritePage {
        items,
        total,
        limit: page.limit,
        offset: page.offset,
    }))
}

/// Bounded reaction lookup for a visible client page, preserving input order.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ReactionBatchRequest {
    /// Up to 100 distinct positive recording IDs; an empty list is allowed.
    recording_ids: Vec<i64>,
}

/// Current personal reactions plus explicitly missing shared catalog IDs.
#[derive(Serialize, ToSchema)]
struct ReactionBatch {
    /// Existing recording states, including neutral states.
    items: Vec<ReactionState>,
    /// Requested IDs that no longer exist; no phantom neutral state is
    /// created.
    missing_ids: Vec<i64>,
}

/// Read page reactions in one request; no recording or preference is changed.
#[utoipa::path(post,path="/me/recordings/reactions",tag="Favorites",
    operation_id="batch_recording_reactions",request_body=ReactionBatchRequest,
    security(("personal_key"=[])),responses(
        (status=200,description="Personal reaction batch",body=ReactionBatch),
        (status=401,response=ErrorResponse),
        (status=400,response=ErrorResponse),
        (status=413,response=ErrorResponse),
        (status=415,response=ErrorResponse),
        (status=422,response=ErrorResponse),
        (status=500,response=ErrorResponse)))]
async fn batch_reactions(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
    body: Result<Json<ReactionBatchRequest>, JsonRejection>,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;
    let Json(body) = body?;
    let ids = &body.recording_ids;
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    if ids.len() > 100
        || unique.len() != ids.len()
        || ids.iter().any(|id| *id <= 0)
    {
        return Err(ApiError::Validation(
            "Use at most 100 distinct positive recording IDs",
        ));
    }
    let (items, missing_ids) =
        db::reactions::batch(&pool, user.id, ids).await?;
    Ok((
        [(axum::http::header::CACHE_CONTROL, "private, no-store")],
        Json(ReactionBatch { items, missing_ids }),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    //! Authentication, isolation, reaction transitions, and dynamic favorites.

    use super::*;
    use axum::{
        Router,
        body::{Body, to_bytes},
        http::{Request, header},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    /// Send JSON with an optional bearer key through the complete router.
    async fn request(
        app: &Router,
        method: &str,
        path: &str,
        token: Option<&str>,
        value: Option<Value>,
    ) -> (u16, Value) {
        let mut builder = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            builder = builder
                .header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = if let Some(value) = value {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(value.to_string())
        } else {
            Body::empty()
        };
        let response = app
            .clone()
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status().as_u16();
        if status == 401 {
            assert_eq!(response.headers()[header::WWW_AUTHENTICATE], "Bearer");
        }
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn filters_and_sorts_favorites_before_pagination() {
        let directory = tempfile::tempdir().unwrap();
        let pool = db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        let token = crate::auth::token().unwrap();
        db::users::create(&pool, "alice", &crate::auth::digest(&token))
            .await
            .unwrap();
        let bob = crate::auth::token().unwrap();
        db::users::create(&pool, "bob", &crate::auth::digest(&bob))
            .await
            .unwrap();
        sqlx::raw_sql(
            "INSERT INTO recordings (id,title) VALUES
                (1,'Январь'),(2,'Апрель'),(3,'Аардварк');
             INSERT INTO artists (id,name) VALUES (1,'Сова');
             INSERT INTO recording_artists (recording_id,artist_id,position)
                VALUES (1,1,0),(3,1,0);
             INSERT INTO releases (id,title,kind) VALUES (1,'СОВА','album');
             INSERT INTO release_tracks
                 (release_id,recording_id,disc_number,position)
                 VALUES (1,2,1,1);
             INSERT INTO recording_reactions
                (user_id,recording_id,reaction,changed_at_ms) VALUES
                (1,1,'like',unixepoch('2026-01-01T00:00:00Z')*1000),
                (1,2,'like',unixepoch('2026-01-02T00:00:00Z')*1000),
                (2,3,'like',unixepoch('2026-01-03T00:00:00Z')*1000);",
        )
        .execute(&pool)
        .await
        .unwrap();
        let app = crate::api::router(
            &crate::config::AuthConfig::default(),
            &crate::config::DocsConfig { enabled: true },
            &pool,
            crate::jobs::ScanService::new(pool.clone(), vec![]),
        );
        let q = "%D1%81%D0%BE%D0%B2%D0%B0";
        let path = format!("/api/v1/me/favorites?q={q}&sort=title&limit=1");
        let (status, page) =
            request(&app, "GET", &path, Some(&token), None).await;
        assert_eq!(status, 200, "{page}");
        assert_eq!(page["total"], 2);
        assert_eq!(page["items"][0]["recording_id"], 2);
        let (_, next) = request(
            &app,
            "GET",
            &format!("{path}&offset=1"),
            Some(&token),
            None,
        )
        .await;
        assert_eq!(next["items"][0]["recording_id"], 1);
        let (_, reversed) = request(
            &app,
            "GET",
            &format!("{path}&direction=desc"),
            Some(&token),
            None,
        )
        .await;
        assert_eq!(reversed["items"][0]["recording_id"], 1);
    }

    #[tokio::test]
    async fn catalog_favorites_are_personal_and_independent_of_track_likes() {
        let dir = tempfile::tempdir().unwrap();
        let pool =
            db::connect(&dir.path().join("favorites.db")).await.unwrap();
        let alice = crate::auth::token().unwrap();
        let bob = crate::auth::token().unwrap();
        for (name, token) in [("alice", &alice), ("bob", &bob)] {
            db::users::create(&pool, name, &crate::auth::digest(token))
                .await
                .unwrap();
        }
        sqlx::raw_sql(
            "INSERT INTO artists (id,name) VALUES (1,'Сова'),(2,'Guest');
             INSERT INTO releases (id,title,kind)
                 VALUES (1,'Home','album'),(2,'Away','single');
             INSERT INTO release_artists VALUES (1,1,0),(1,2,1),(2,1,0);
             INSERT INTO recordings (id,title) VALUES (1,'Song');
             INSERT INTO recording_artists VALUES (1,1,0);
             INSERT INTO release_tracks (release_id,recording_id,disc_number,position)
                 VALUES (1,1,1,1);
             INSERT INTO artist_reactions(user_id,artist_id,reaction,changed_at_ms)
                 VALUES (1,2,'like',1000);
             INSERT INTO release_reactions(user_id,release_id,reaction,changed_at_ms)
                 VALUES (1,2,'like',1000);",
        )
        .execute(&pool)
        .await
        .unwrap();
        let app = crate::api::router(
            &crate::config::AuthConfig::default(),
            &crate::config::DocsConfig::default(),
            &pool,
            crate::jobs::ScanService::new(pool.clone(), vec![]),
        );
        let get = async |url: &str| {
            let (status, page) =
                request(&app, "GET", url, Some(&alice), None).await;
            assert_eq!(status, 200, "{url} {page}");
            page
        };
        for kind in ["artist", "release"] {
            let url = format!("/api/v1/me/favorites/{kind}s");
            let path = format!("/api/v1/me/engagement/{kind}/1");
            let react = async |value: Value| {
                let body = json!({"reaction": value});
                assert_eq!(
                    request(&app, "PUT", &path, Some(&alice), Some(body))
                        .await
                        .0,
                    200
                );
            };
            assert_eq!(request(&app, "GET", &url, None, None).await.0, 401);
            for query in ["user_id=2", "limit=0", "sort=title"] {
                let invalid = format!("{url}?{query}");
                assert_eq!(
                    request(&app, "GET", &invalid, Some(&alice), None).await.0,
                    400
                );
            }
            react(json!("like")).await;
            let page = get(&url).await;
            assert_eq!(page["total"], 2);
            assert_eq!(page["items"][0][kind]["id"], 1);
            assert!(page["items"][0][kind]["created_at"].is_i64());
            let added = &page["items"][0]["added_at"];
            assert!(added.as_str().unwrap().ends_with('Z'));
            assert_eq!(
                page["items"][1]["added_at"],
                "1970-01-01T00:00:01.000Z"
            );
            react(json!("like")).await;
            assert_eq!(&get(&url).await["items"][0]["added_at"], added);
            let other = request(&app, "GET", &url, Some(&bob), None).await;
            assert_eq!(other.1["total"], 0);
            let filtered = get(&format!("{url}?q=gUeSt&limit=1")).await;
            assert_eq!(filtered["total"], 1);
            assert_eq!(
                filtered["items"][0][kind]["id"],
                if kind == "artist" { 2 } else { 1 }
            );
            assert_eq!(get(&format!("{url}?q=.%2A")).await["total"], 0);
            let first = get(&format!("{url}?sort={kind}&limit=1")).await;
            assert_eq!(first["total"], 2);
            assert_eq!(first["items"][0][kind]["id"], 2);
            let last = get(&format!("{url}?sort={kind}&offset=1")).await;
            assert_eq!(last["items"][0][kind]["id"], 1);
            assert_eq!(get("/api/v1/me/favorites").await["total"], 0);
            react(json!("dislike")).await;
            assert_eq!(get(&url).await["total"], 1);
            react(json!("like")).await;
            react(Value::Null).await;
            assert_eq!(get(&url).await["total"], 1);
        }
    }

    /// Accounts have isolated preferences and cannot duplicate favorites.
    #[tokio::test]
    async fn isolates_accounts_and_implements_the_favorites_lifecycle() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("catalog.db");
        let pool = db::connect(&database).await.unwrap();
        let alice_key = crate::auth::token().unwrap();
        let bob_key = crate::auth::token().unwrap();
        let alice = db::users::create(
            &pool,
            "alice",
            &crate::auth::digest(&alice_key),
        )
        .await
        .unwrap();
        db::users::create(&pool, "bob", &crate::auth::digest(&bob_key))
            .await
            .unwrap();
        sqlx::query("INSERT INTO recordings (id, title) VALUES (1, 'Track')")
            .execute(&pool)
            .await
            .unwrap();
        let app = crate::api::router(
            &crate::config::AuthConfig::default(),
            &crate::config::DocsConfig { enabled: true },
            &pool,
            crate::jobs::ScanService::new(pool.clone(), vec![]),
        );
        let path = "/api/v1/me/recordings/1/reaction";
        for token in [None, Some("bad-key")] {
            assert_eq!(
                request(&app, "GET", "/api/v1/me/favorites", token, None)
                    .await
                    .0,
                401
            );
        }
        let (status, me) =
            request(&app, "GET", "/api/v1/me", Some(&alice_key), None).await;
        assert_eq!(status, 200);
        assert_eq!(me["id"], alice.id);
        assert_eq!(me["name"], "alice");
        assert_eq!(me["role"], "member");
        assert!(me["created_at"].is_i64());
        assert!(me["last_login_at"].is_null());
        let (_, empty) = request(
            &app,
            "GET",
            "/api/v1/me/favorites",
            Some(&alice_key),
            None,
        )
        .await;
        assert_eq!(empty["items"], json!([]));
        assert_eq!(empty["total"], 0);
        let (_, neutral) =
            request(&app, "GET", path, Some(&alice_key), None).await;
        assert!(neutral["reaction"].is_null());
        let (status, liked) = request(
            &app,
            "PUT",
            path,
            Some(&alice_key),
            Some(json!({"reaction":"like"})),
        )
        .await;
        assert_eq!(status, 200);
        let (_, repeated) = request(
            &app,
            "PUT",
            path,
            Some(&alice_key),
            Some(json!({"reaction":"like"})),
        )
        .await;
        assert_eq!(liked, repeated);
        let (_, favorites) = request(
            &app,
            "GET",
            "/api/v1/me/favorites",
            Some(&alice_key),
            None,
        )
        .await;
        assert_eq!(favorites["items"].as_array().unwrap().len(), 1);
        assert_eq!(favorites["total"], 1);
        let (_, next_page) = request(
            &app,
            "GET",
            "/api/v1/me/favorites?limit=1&offset=1",
            Some(&alice_key),
            None,
        )
        .await;
        assert_eq!(next_page["items"], json!([]));
        assert_eq!(next_page["total"], 1);
        let (_, bob) =
            request(&app, "GET", "/api/v1/me/favorites", Some(&bob_key), None)
                .await;
        assert_eq!(bob["items"], json!([]));
        assert_eq!(bob["total"], 0);
        assert_eq!(
            request(
                &app,
                "PUT",
                path,
                Some(&alice_key),
                Some(json!({"reaction":"dislike"}))
            )
            .await
            .0,
            200
        );
        let (_, favorites) = request(
            &app,
            "GET",
            "/api/v1/me/favorites",
            Some(&alice_key),
            None,
        )
        .await;
        assert_eq!(favorites["items"], json!([]));
        let (_, cleared) =
            request(&app, "DELETE", path, Some(&alice_key), None).await;
        assert!(cleared["reaction"].is_null());
        assert!(cleared["changed_at"].is_null());
        request(
            &app,
            "PUT",
            path,
            Some(&alice_key),
            Some(json!({"reaction":"like"})),
        )
        .await;
        db::users::revoke(&pool, "alice").await.unwrap();
        assert_eq!(
            request(&app, "GET", "/api/v1/me", Some(&alice_key), None)
                .await
                .0,
            401
        );
        let new_key = crate::auth::token().unwrap();
        let same =
            db::users::issue(&pool, "alice", &crate::auth::digest(&new_key))
                .await
                .unwrap();
        assert_eq!(same.id, alice.id);
        let (_, favorites) =
            request(&app, "GET", "/api/v1/me/favorites", Some(&new_key), None)
                .await;
        assert_eq!(favorites["items"].as_array().unwrap().len(), 1);
        let (_, schema) =
            request(&app, "GET", "/openapi.json", None, None).await;
        assert_eq!(
            schema["components"]["securitySchemes"]["personal_key"]["scheme"],
            "bearer"
        );
        assert!(
            schema["paths"]["/api/v1/me/favorites"]["get"]["security"]
                .is_array()
        );
        pool.close().await;
        let pool = db::connect(&database).await.unwrap();
        assert_eq!(
            db::users::authenticate(&pool, &crate::auth::digest(&new_key))
                .await
                .unwrap()
                .unwrap()
                .id,
            alice.id
        );
        assert_eq!(
            db::reactions::favorites(&pool, alice.id, 50, 0)
                .await
                .unwrap()
                .len(),
            1
        );
        pool.close().await;
    }

    /// Invalid data and attempted user-ID injection never create preferences.
    #[tokio::test]
    async fn validates_requests_and_rejects_credential_ambiguity() {
        let directory = tempfile::tempdir().unwrap();
        let pool = db::connect(&directory.path().join("catalog.db"))
            .await
            .unwrap();
        let token = crate::auth::token().unwrap();
        db::users::create(&pool, "alice", &crate::auth::digest(&token))
            .await
            .unwrap();
        sqlx::query("INSERT INTO recordings (id, title) VALUES (1, 'Track')")
            .execute(&pool)
            .await
            .unwrap();
        let app = crate::api::router(
            &crate::config::AuthConfig::default(),
            &crate::config::DocsConfig::default(),
            &pool,
            crate::jobs::ScanService::new(pool.clone(), vec![]),
        );
        let path = "/api/v1/me/recordings/1/reaction";
        for value in [
            json!({}),
            json!({"reaction":null}),
            json!({"reaction":"neutral"}),
            json!({"reaction":"like","user_id":2}),
        ] {
            assert_eq!(
                request(&app, "PUT", path, Some(&token), Some(value))
                    .await
                    .0,
                422
            );
        }
        for method in ["GET", "PUT", "DELETE"] {
            assert_eq!(
                request(
                    &app,
                    method,
                    "/api/v1/me/recordings/999/reaction",
                    Some(&token),
                    Some(json!({"reaction":"like"}))
                )
                .await
                .0,
                404
            );
        }
        assert_eq!(
            request(
                &app,
                "GET",
                "/api/v1/me/favorites?user_id=2",
                Some(&token),
                None
            )
            .await
            .0,
            400
        );
        assert_eq!(
            request(
                &app,
                "GET",
                "/api/v1/me/favorites?limit=0",
                Some(&token),
                None
            )
            .await
            .0,
            400
        );
        let response = app
            .clone()
            .oneshot(
                Request::get("/api/v1/me")
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 401);
        pool.close().await;
        let (status, error) =
            request(&app, "GET", "/api/v1/me", Some(&token), None).await;
        assert_eq!(status, 500);
        assert_eq!(error["error"]["message"], "Internal server error");
    }
}
