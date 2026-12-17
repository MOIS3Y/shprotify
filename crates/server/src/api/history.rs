//! Personal, client-reported listening history with retry-safe submissions.

use super::{
    error::{ApiError, ErrorResponse},
    pagination::Pagination,
};
use crate::{
    audio::history::{NewPlayback, PlaybackEvent, PlaybackKind},
    auth::CurrentUser,
    db::{
        self,
        history::discovery::{
            self, DiscoveryPlayback, DiscoveryPlaybackEvent,
        },
    },
};
use axum::{
    Json,
    extract::{
        DefaultBodyLimit, OriginalUri, Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

/// Bind account-scoped history routes to the catalog database.
pub(super) fn router(pool: SqlitePool) -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(report_playback, list_history))
        .routes(routes!(get_history_item))
        .layer(DefaultBodyLimit::max(4096))
        .with_state(pool)
}

/// Select the account history associated with the playback mode.
#[derive(Clone, Copy, Default, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum HistoryScope {
    #[default]
    Library,
    Discovery,
}

/// Final facts for one playback; generate a new event ID for each replay.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ReportPlayback {
    /// Case-sensitive idempotency key; reuse only for identical retries.
    #[schema(min_length = 1, max_length = 128, pattern = "^[A-Za-z0-9._-]+$")]
    event_id: String,
    #[serde(default)]
    scope: HistoryScope,
    candidate_id: Option<i64>,
    collection_id: Option<String>,
    /// Shared catalog recording identity, independent of file encoding.
    #[schema(minimum = 1)]
    recording_id: Option<i64>,
    /// Optional release context used for release-level counts.
    #[schema(minimum = 1)]
    release_id: Option<i64>,
    /// Playback start in Unix seconds; maximum five minutes ahead of server.
    #[schema(minimum = 0)]
    started_at: i64,
    /// Played milliseconds without pauses/seeks; cap at known duration.
    #[schema(minimum = 1)]
    listened_ms: i64,
    /// Known duration in milliseconds; omitted/null if unavailable.
    #[schema(minimum = 1)]
    duration_ms: Option<i64>,
}

/// A bounded page of the authenticated account's listening history.
#[derive(Serialize, ToSchema)]
struct HistoryPage<T = PlaybackEvent> {
    /// Events matching the requested filters and ordering.
    items: Vec<T>,
    /// Maximum events returned.
    limit: i64,
    /// Number of events skipped.
    offset: i64,
    /// Total matching events before pagination.
    total: i64,
}

#[derive(ToSchema)]
#[serde(untagged)]
#[expect(dead_code, reason = "OpenAPI response alternatives")]
enum HistoryItem {
    Library(PlaybackEvent),
    Discovery(Box<DiscoveryPlaybackEvent>),
}

#[derive(ToSchema)]
#[serde(untagged)]
#[expect(dead_code, reason = "OpenAPI response alternatives")]
enum HistoryResult {
    Library(HistoryPage<PlaybackEvent>),
    Discovery(HistoryPage<DiscoveryPlaybackEvent>),
}

/// Report one stopped/finished playback, never an HTTP download or seek.
/// Identical account/event retries return 200 with the original item.
/// Full means half the known duration (rounded up) or four minutes, whichever
/// is shorter; unknown duration uses four minutes. Other events are short.
#[utoipa::path(post, path = "/me/history", tag = "History",
    operation_id = "report_playback", request_body = ReportPlayback,
    security(("personal_key" = [])), responses(
        (status = 201, body = inline(HistoryItem), description = "Playback recorded",
            headers(("Location" = String, description = "History URL"))),
        (status = 200, body = inline(HistoryItem), description = "Identical retry"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 409, response = ErrorResponse),
        (status = 413, response = ErrorResponse),
        (status = 415, response = ErrorResponse),
        (status = 422, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn report_playback(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
    OriginalUri(uri): OriginalUri,
    input: Result<Json<ReportPlayback>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(input) = input?;
    if matches!(input.scope, HistoryScope::Discovery) {
        return report_discovery(&pool, user.id, uri.path(), input).await;
    }
    if input.candidate_id.is_some() || input.collection_id.is_some() {
        return Err(ApiError::Validation("Unexpected Discovery context"));
    }
    let recording = input
        .recording_id
        .ok_or(ApiError::Validation("recording_id is required"))?;
    let mut report = NewPlayback::new(
        input.event_id,
        recording,
        input.started_at,
        input.listened_ms,
        input.duration_ms,
    )
    .map_err(ApiError::Validation)?;
    if input.release_id.is_some_and(|id| id <= 0) {
        return Err(ApiError::Validation("release_id must be positive"));
    }
    report.release_id = input.release_id;
    let saved = db::history::record(&pool, user.id, report)
        .await
        .map_err(history_error)?;
    let status = if saved.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok(private_response((
        status,
        [(
            header::LOCATION,
            format!("{}/{}", uri.path(), saved.event.id),
        )],
        Json(saved.event),
    )))
}

async fn report_discovery(
    pool: &SqlitePool,
    user: i64,
    path: &str,
    input: ReportPlayback,
) -> Result<Response, ApiError> {
    if input.recording_id.is_some() || input.release_id.is_some() {
        return Err(ApiError::Validation("Unexpected library context"));
    }
    let candidate_id = input
        .candidate_id
        .filter(|id| *id > 0)
        .ok_or(ApiError::Validation("candidate_id must be positive"))?;
    let collection_id = input
        .collection_id
        .filter(|id| !id.is_empty() && id.len() <= 128)
        .ok_or(ApiError::Validation("Invalid Discovery collection ID"))?;
    let kind = crate::audio::history::classify(
        &input.event_id,
        input.started_at,
        input.listened_ms,
        input.duration_ms,
    )
    .map_err(ApiError::Validation)?;
    let (event, created) = discovery::record(
        pool,
        user,
        DiscoveryPlayback {
            event_id: input.event_id,
            candidate_id,
            collection_id,
            started_at: input.started_at,
            listened_ms: input.listened_ms,
            duration_ms: input.duration_ms,
            kind,
        },
    )
    .await
    .map_err(history_error)?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok(private_response((
        status,
        [(
            header::LOCATION,
            format!("{path}/{}?scope=discovery", event.id),
        )],
        Json(event),
    )))
}

fn history_error(error: db::history::HistoryError) -> ApiError {
    use db::history::HistoryError;
    match error {
        HistoryError::MissingRecording => {
            ApiError::Validation("Recording does not exist")
        }
        HistoryError::MissingCollection => {
            ApiError::Validation("Discovery collection does not exist")
        }
        HistoryError::FutureTimestamp => ApiError::Validation(
            "started_at must not be more than five minutes in the future",
        ),
        HistoryError::Conflict => ApiError::Conflict(
            "event_id already identifies a different playback report",
        ),
        HistoryError::Storage(error) => error.into(),
    }
}

/// Query options for the personal playback history.
#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct HistoryQuery {
    #[param(minimum = 1, maximum = 100, default = 50)]
    limit: Option<i64>,
    scope: Option<HistoryScope>,
    #[param(minimum = 0, default = 0)]
    offset: Option<i64>,
    /// Literal substring of the track, artist or release name.
    q: Option<String>,
    /// Inclusive start in Unix seconds.
    from: Option<i64>,
    /// Exclusive end in Unix seconds.
    until: Option<i64>,
    kind: Option<PlaybackKind>,
    order: Option<db::history::HistoryOrder>,
}

/// Read only this account's history, ordered by reported playback start.
#[utoipa::path(get, path = "/me/history", tag = "History",
    operation_id = "list_history", params(HistoryQuery),
    security(("personal_key" = [])), responses(
        (status = 200, body = inline(HistoryResult), description = "History page"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn list_history(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
    query: Result<Query<HistoryQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(query) = query
        .map_err(|_| ApiError::BadRequest("Invalid history parameters"))?;
    let defaults = Pagination::default();
    let page = Pagination {
        limit: query.limit.unwrap_or(defaults.limit),
        offset: query.offset.unwrap_or(defaults.offset),
    };
    page.validate()?;
    if query.from.is_some_and(|from| from < 0)
        || query
            .until
            .is_some_and(|until| until <= query.from.unwrap_or(0))
    {
        return Err(ApiError::BadRequest("Invalid history time range"));
    }
    let search = query.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
    if search.is_some_and(|q| q.chars().count() > 255) {
        return Err(ApiError::BadRequest("History search is too long"));
    }
    let filter = db::history::HistoryFilter {
        search,
        from: query.from,
        until: query.until,
        kind: query.kind,
        order: query.order.unwrap_or_default(),
    };
    if matches!(query.scope, Some(HistoryScope::Discovery)) {
        let (items, total) =
            discovery::list(&pool, user.id, page.limit, page.offset, filter)
                .await?;
        return Ok(private_response(Json(HistoryPage {
            items,
            limit: page.limit,
            offset: page.offset,
            total,
        })));
    }
    let (items, total) =
        db::history::list(&pool, user.id, page.limit, page.offset, filter)
            .await?;
    Ok(private_response(Json(HistoryPage {
        items,
        limit: page.limit,
        offset: page.offset,
        total,
    })))
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
struct EventQuery {
    #[serde(default)]
    scope: HistoryScope,
}

/// Read an owned event; another account's identifier receives the same 404.
#[utoipa::path(get, path = "/me/history/{id}", tag = "History",
    operation_id = "get_history_item",
    params(("id" = i64, Path, minimum = 1, description = "History event ID"), EventQuery),
    security(("personal_key" = [])), responses(
        (status = 200, body = inline(HistoryItem), description = "Private event"),
        (status = 400, response = ErrorResponse),
        (status = 401, response = ErrorResponse),
        (status = 404, response = ErrorResponse),
        (status = 500, response = ErrorResponse)
    ))]
async fn get_history_item(
    CurrentUser(user): CurrentUser,
    State(pool): State<SqlitePool>,
    id: Result<Path<i64>, PathRejection>,
    query: Result<Query<EventQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Path(id) =
        id.map_err(|_| ApiError::BadRequest("Invalid history ID"))?;
    if id <= 0 {
        return Err(ApiError::BadRequest("History ID must be positive"));
    }
    let Query(query) =
        query.map_err(|_| ApiError::BadRequest("Invalid history scope"))?;
    if matches!(query.scope, HistoryScope::Discovery) {
        let event = discovery::find(&pool, user.id, id)
            .await?
            .ok_or(ApiError::NotFound)?;
        return Ok(private_response(Json(event)));
    }
    let event = db::history::find(&pool, user.id, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(private_response(Json(event)))
}

/// Prevent history representations from entering browser or shared caches.
pub(super) fn private_response(value: impl IntoResponse) -> Response {
    let mut response = value.into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("private, no-store"),
    );
    response
}

#[cfg(test)]
mod tests {
    //! Full HTTP contracts with real account credentials and isolated SQLite.

    use super::*;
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

    /// A stopped playback reporting a full half of a three-minute recording.
    fn report(key: &str) -> Value {
        json!({"event_id":key,"recording_id":1,"started_at":1000,
            "listened_ms":90_000,"duration_ms":180_000})
    }

    #[tokio::test]
    async fn insights_bucket_both_sources_and_keep_accounts_separate() {
        let f = Fixture::new().await;
        sqlx::raw_sql(
            "INSERT INTO artists (id,name) VALUES (1,'A'),(2,'A');
             INSERT INTO recording_artists VALUES (1,1,0),(1,2,1);
             INSERT INTO playback_events(user_id,event_id,recording_id,
                 reported_recording_id,title,started_at,listened_ms,kind)
             VALUES (1,'a',1,1,'Song',unixepoch('2024-02-28 15:00'),50000,'full'),
                (1,'b',1,1,'Song',unixepoch('2024-02-29 15:00'),2000,'short'),
                (1,'c',1,1,'Song',unixepoch('2024-12-31 15:00'),60000,'full');
             INSERT INTO discovery_playback_events(user_id,event_id,
                candidate_id,collection_id,collection_title,document,
                started_at,listened_ms,kind)
             VALUES (1,'r',1,'x','Radio','{}',
                unixepoch('2024-02-29 12:00'),40000,'full');",
        ).execute(&f.pool).await.unwrap();
        let path = "/api/v1/me/insights?period=year&year=2024";
        assert_eq!(request(&f.app, "GET", path, None, None).await.0, 401);
        let local = format!("{path}&timezone=Asia%2FChita");
        let (status, headers, data) =
            request(&f.app, "GET", &local, Some(&f.alice), None).await;
        assert_eq!(data["timezone"], "Asia/Chita");
        assert_eq!(status, 200, "{data}");
        assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(data["days"].as_array().unwrap().len(), 366);
        assert_eq!(data["days"][59]["plays"], 2);
        assert_eq!(data["days"][60]["listened_ms"], 2000);
        assert_eq!(data["active_days"], 1);
        assert_eq!(data["listened_ms"], 92000);
        assert_eq!(data["discoveries"], 1);
        assert_eq!(data["artists"].as_array().unwrap().len(), 2);
        assert_eq!(data["artists"][1]["listened_ms"], 50000);
        assert_eq!(data["tracks"][0]["plays"], 1);
        // The same instant belongs to next year in Chita but not in UTC.
        let utc = request(&f.app, "GET", path, Some(&f.alice), None).await.2;
        assert_eq!(utc["timezone"], "UTC");
        assert_eq!(utc["listened_ms"], 152000);
        assert_eq!(utc["days"][365]["plays"], 1);
        let other = request(&f.app, "GET", path, Some(&f.bob), None).await.2;
        assert_eq!(other["listened_ms"], 0);
    }

    #[tokio::test]
    async fn insights_validate_device_zones_on_both_routes() {
        let f = Fixture::new().await;
        for (method, path) in [
            ("GET", "/api/v1/me/insights"),
            ("POST", "/api/v1/me/insights/years/2024"),
        ] {
            for (zone, status) in [("Wrong/Zone", 422), ("Asia/Chita", 200)] {
                let url = format!("{path}?timezone={zone}");
                let (code, _, data) =
                    request(&f.app, method, &url, Some(&f.alice), None).await;
                assert_eq!(code, status, "{data}");
                if status == 200 {
                    assert_eq!(data["timezone"], zone);
                }
            }
        }
    }

    #[tokio::test]
    async fn filters_and_sorts_history_before_pagination() {
        let fixture = Fixture::new().await;
        sqlx::raw_sql(
            "INSERT INTO artists (id, name) VALUES (1, 'Сова (Live)');
             INSERT INTO recording_artists VALUES (1, 1, 0);",
        )
        .execute(&fixture.pool)
        .await
        .unwrap();
        for (key, started, listened) in [
            ("older", 1000, 100_000),
            ("newer", 1100, 90_000),
            ("short", 1200, 100),
            ("outside", 1300, 120_000),
        ] {
            let mut body = report(key);
            body["started_at"] = json!(started);
            body["listened_ms"] = json!(listened);
            let (status, _, _) = request(
                &fixture.app,
                "POST",
                "/api/v1/me/history",
                Some(&fixture.alice),
                Some(body),
            )
            .await;
            assert_eq!(status, 201);
        }
        let path = "/api/v1/me/history?q=%D1%81%D0%BE%D0%B2%D0%B0%20%28live%29\
                    &from=1000&until=1300\
                    &kind=full&order=most_listened&limit=1&offset=1";
        let (status, _, body) =
            request(&fixture.app, "GET", path, Some(&fixture.alice), None)
                .await;
        assert_eq!(status, 200);
        assert_eq!(body["total"], 2);
        assert_eq!(body["items"].as_array().unwrap().len(), 1);
        assert_eq!(body["items"][0]["event_id"], "newer");

        let (status, _, body) = request(
            &fixture.app,
            "GET",
            "/api/v1/me/history?q=%25",
            Some(&fixture.alice),
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body["total"], 0);
    }

    #[tokio::test]
    async fn discovery_history_survives_refresh_and_keeps_counters_separate() {
        let f = Fixture::new().await;
        sqlx::raw_sql(
            r#"INSERT INTO discovery_collections(id, updated_at)
               VALUES ('genre-pop', 1);
               INSERT INTO discovery_candidates(id, identity_key, kind, document)
               VALUES (1, 'candidate', 'recording',
                 '{"kind":"recording","title":"Внешний трек","artists":[],
                   "provider":"listenbrainz","external_id":"one"}');
               INSERT INTO discovery_collection_items
                   (collection_id, candidate_id, position, document)
               SELECT 'genre-pop', id, 1, document FROM discovery_candidates;"#,
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let body = json!({
            "scope":"discovery", "event_id":"radio", "candidate_id":1,
            "collection_id":"genre-pop", "started_at":1000,
            "listened_ms":90_000, "duration_ms":180_000
        });
        let path = "/api/v1/me/history";
        let (status, headers, event) =
            request(&f.app, "POST", path, Some(&f.alice), Some(body.clone()))
                .await;
        assert_eq!(status, 201);
        assert_eq!(event["kind"], "full");
        assert_eq!(event["collection_title"], "Pop");
        let location = headers[header::LOCATION].to_str().unwrap();
        assert_eq!(
            request(&f.app, "GET", location, Some(&f.bob), None).await.0,
            404
        );

        sqlx::query("DELETE FROM discovery_collection_items")
            .execute(&f.pool)
            .await
            .unwrap();
        assert_eq!(
            request(&f.app, "POST", path, Some(&f.alice), Some(body))
                .await
                .0,
            200
        );
        let wanted = "/api/v1/me/discovery/candidates/1/wanted";
        let (status, _, saved) = request(
            &f.app,
            "PUT",
            wanted,
            Some(&f.alice),
            Some(json!({"version": 0, "wanted": true})),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(saved["wanted"], true);
        let (_, _, secrets) = request(
            &f.app,
            "GET",
            "/api/v1/me/achievements/secrets",
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(secrets[4]["unlocked"]["title"], "Let me write that down");
        let context = &secrets[4]["unlocked"]["context"];
        assert_eq!(context["title"], "Внешний трек");
        assert!(context["recording_id"].is_null());
        assert!(secrets[3]["unlocked"].is_null());
        let path_with_scope = "/api/v1/me/history?scope=discovery&q=Pop";
        let (_, _, page) =
            request(&f.app, "GET", path_with_scope, Some(&f.alice), None)
                .await;
        assert_eq!(page["total"], 1);
        assert_eq!(page["items"][0]["candidate"]["title"], "Внешний трек");
        assert_eq!(page["items"][0]["wanted"], true);
        assert_eq!(page["items"][0]["feedback_version"], saved["version"]);
        let feedback = "/api/v1/me/discovery/candidates/1/feedback";
        let mut version = saved["version"].clone();
        for reaction in [json!("dislike"), json!(null), json!("like")] {
            let (status, _, changed) = request(
                &f.app,
                "PUT",
                feedback,
                Some(&f.alice),
                Some(json!({
                    "version": version, "reaction": reaction,
                    "hidden": true, "wanted": true,
                })),
            )
            .await;
            assert_eq!(status, 200);
            version = changed["version"].clone();
            let (status, _, event) =
                request(&f.app, "GET", location, Some(&f.alice), None).await;
            assert_eq!(status, 200);
            assert_eq!(event["reaction"], reaction);
            assert_eq!(event["wanted"], true);
            assert_eq!(event["hidden"], true);
            assert_eq!(event["feedback_version"], version);
        }
        let (_, _, search) = request(
            &f.app, "GET",
            "/api/v1/me/history?scope=discovery&q=%D0%92%D0%9D%D0%95%D0%A8%D0%9D%D0%98%D0%99",
            Some(&f.alice), None,
        ).await;
        assert_eq!(search["total"], 1);
        let (_, _, library) =
            request(&f.app, "GET", path, Some(&f.alice), None).await;
        assert_eq!(library["total"], 0);
        assert_eq!(
            request(
                &f.app,
                "POST",
                path,
                Some(&f.alice),
                Some(report("radio"))
            )
            .await
            .0,
            409
        );
    }

    #[tokio::test]
    async fn discovery_achievement_counts_candidate_once_across_collections() {
        let f = Fixture::new().await;
        sqlx::raw_sql(
            r#"INSERT INTO discovery_collections(id, updated_at)
               VALUES ('genre-pop', 1), ('genre-rock', 1);
               INSERT INTO discovery_candidates(id, identity_key, kind, document)
               VALUES (1, 'candidate', 'recording',
                 '{"kind":"recording","title":"Track","artists":[],
                   "provider":"listenbrainz","external_id":"one"}');
               INSERT INTO discovery_collection_items
                   (collection_id, candidate_id, position, document)
               SELECT collections.id, candidates.id, 1, candidates.document
               FROM discovery_collections collections
               CROSS JOIN discovery_candidates candidates;"#,
        )
        .execute(&f.pool)
        .await
        .unwrap();
        for (key, collection, listened) in [
            ("short", "genre-pop", 1_000),
            ("first", "genre-pop", 90_000),
            ("replay", "genre-rock", 90_000),
        ] {
            let (status, _, body) = request(
                &f.app,
                "POST",
                "/api/v1/me/history",
                Some(&f.alice),
                Some(json!({
                    "scope":"discovery", "event_id":key, "candidate_id":1,
                    "collection_id":collection, "started_at":1000,
                    "listened_ms":listened, "duration_ms":180_000
                })),
            )
            .await;
            assert_eq!(status, 201, "{body}");
        }
        let (_, _, cards) = request(
            &f.app,
            "GET",
            "/api/v1/me/achievements",
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(cards[0]["progress"], 181_000);
        assert_eq!(cards[3]["id"], "discovery");
        assert_eq!(cards[3]["progress"], 1);
        assert_eq!(cards[3]["available"], false);
        assert!(cards[3]["levels"][0]["unlocked_at"].is_i64());
        assert_eq!(cards[3]["levels"][2]["threshold"], 500);
    }

    #[tokio::test]
    async fn favorite_unlocked_before_unlike_survives_without_profile_visit() {
        let f = Fixture::new().await;
        sqlx::query(
            "INSERT INTO recordings (id, title) VALUES
             (2,'Two'), (3,'Three'), (4,'Four'), (5,'Five')",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        for id in 1..=5 {
            let (status, _, body) = request(
                &f.app,
                "PUT",
                &format!("/api/v1/me/recordings/{id}/reaction"),
                Some(&f.alice),
                Some(json!({"reaction":"like"})),
            )
            .await;
            assert_eq!(status, 200, "{body}");
        }
        assert_eq!(
            request(
                &f.app,
                "DELETE",
                "/api/v1/me/recordings/1/reaction",
                Some(&f.alice),
                None,
            )
            .await
            .0,
            200,
        );
        let (_, _, cards) = request(
            &f.app,
            "GET",
            "/api/v1/me/achievements",
            Some(&f.alice),
            None,
        )
        .await;
        assert_eq!(cards[2]["id"], "favorites");
        assert_eq!(cards[2]["progress"], 4);
        assert!(cards[2]["levels"][0]["unlocked_at"].is_i64());
    }

    #[tokio::test]
    async fn secret_details_and_notifications_are_private_and_claimed_once() {
        let f = Fixture::new().await;
        let cards = "/api/v1/me/achievements/secrets";
        let claim = "/api/v1/me/achievements/notifications/claim";
        let history = "/api/v1/me/history";

        for (method, path) in [("GET", cards), ("POST", claim)] {
            assert_eq!(request(&f.app, method, path, None, None).await.0, 401);
        }
        let (_, headers, locked) =
            request(&f.app, "GET", cards, Some(&f.alice), None).await;
        assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(
            locked,
            json!([
                {"slot":0,"available":true,"unlocked":null},
                {"slot":1,"available":true,"unlocked":null},
                {"slot":2,"available":true,"unlocked":null},
                {"slot":3,"available":false,"unlocked":null},
                {"slot":4,"available":false,"unlocked":null},
                {"slot":5,"available":true,"unlocked":null},
            ])
        );

        for (key, duration, listened) in [
            ("short", 900_001, 1000),
            ("exactly-fifteen", 900_000, 240_000),
            ("long", 900_001, 240_000),
        ] {
            let mut playback = report(key);
            playback["duration_ms"] = json!(duration);
            playback["listened_ms"] = json!(listened);
            assert_eq!(
                request(
                    &f.app,
                    "POST",
                    history,
                    Some(&f.alice),
                    Some(playback)
                )
                .await
                .0,
                201,
            );
            let (_, _, revealed) =
                request(&f.app, "GET", cards, Some(&f.alice), None).await;
            assert_eq!(revealed[0]["unlocked"].is_object(), key == "long");
        }
        assert_eq!(
            request(&f.app, "GET", cards, Some(&f.bob), None).await.2,
            locked,
        );

        let (first, second) = tokio::join!(
            request(&f.app, "POST", claim, Some(&f.alice), None),
            request(&f.app, "POST", claim, Some(&f.alice), None),
        );
        assert_eq!(first.0, 200);
        assert_eq!(second.0, 200);
        let notices = first
            .2
            .as_array()
            .unwrap()
            .iter()
            .chain(second.2.as_array().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0]["title"], "Made it through");
        assert_eq!(notices[0]["id"], "secret.long-track");
        assert_eq!(notices[0]["context"]["duration_ms"], 900_001);
        assert_eq!(
            notices[0]["requirement"],
            "Log a counted play of a library track over 15 minutes long.",
        );
        assert_eq!(
            request(&f.app, "POST", claim, Some(&f.alice), None).await.2,
            json!([]),
        );
        assert_eq!(
            request(&f.app, "GET", cards, Some(&f.alice), None).await.2[0]["unlocked"],
            *notices[0],
        );
    }

    #[tokio::test]
    async fn secrets_respect_current_like_and_chronological_playback() {
        let f = Fixture::new().await;
        let history = "/api/v1/me/history";
        let cards = "/api/v1/me/achievements/secrets";
        let reaction = "/api/v1/me/recordings/1/reaction";
        let alice = Some(f.alice.as_str());
        assert_eq!(
            request(
                &f.app,
                "PUT",
                reaction,
                alice,
                Some(json!({"reaction":"like"}))
            )
            .await
            .0,
            200,
        );
        for play in 0..10 {
            let mut playback = report(&format!("listen-{play}"));
            playback["started_at"] = json!(20_000_000 + play);
            assert_eq!(
                request(&f.app, "POST", history, alice, Some(playback))
                    .await
                    .0,
                201,
            );
        }
        let (_, _, locked) = request(&f.app, "GET", cards, alice, None).await;
        assert!(locked[1]["unlocked"].is_null());
        assert!(locked[2]["unlocked"].is_null());
        assert_eq!(
            request(&f.app, "DELETE", reaction, alice, None).await.0,
            200
        );

        let mut earlier = report("offline-listen");
        earlier["started_at"] = json!(20_000_000 - 90 * 24 * 60 * 60);
        let older =
            || request(&f.app, "POST", history, alice, Some(earlier.clone()));
        assert_eq!(older().await.0, 201);
        assert_eq!(older().await.0, 200);
        let (_, _, earned) = request(&f.app, "GET", cards, alice, None).await;
        assert_eq!(earned[1]["unlocked"]["title"], "Still no heart");
        assert_eq!(earned[2]["unlocked"]["title"], "Where were we?");
        assert_eq!(earned[2]["unlocked"]["context"]["gap_days"], 90);
        let context = &earned[1]["unlocked"]["context"];
        assert_eq!(context["recording_id"], 1);
        assert_eq!(context["title"], "Track");

        sqlx::query("UPDATE recordings SET title='Renamed' WHERE id=1")
            .execute(&f.pool)
            .await
            .unwrap();
        let later = report("later");
        request(&f.app, "POST", history, alice, Some(later)).await;
        let (_, _, renamed) = request(&f.app, "GET", cards, alice, None).await;
        assert_eq!(&renamed[1]["unlocked"]["context"], context);
        sqlx::query("DELETE FROM recordings WHERE id=1")
            .execute(&f.pool)
            .await
            .unwrap();
        let (_, _, removed) = request(&f.app, "GET", cards, alice, None).await;
        let saved = &removed[1]["unlocked"]["context"];
        assert_eq!(saved["title"], "Track");
        assert!(saved["recording_id"].is_null());
    }

    #[tokio::test]
    async fn patience_requires_a_first_counted_play_and_an_old_like() {
        let f = Fixture::new().await;
        let history = "/api/v1/me/history";
        let cards = "/api/v1/me/achievements/secrets";
        let alice = Some(f.alice.as_str());
        sqlx::raw_sql(
            "INSERT INTO recordings (id, title) VALUES (2,'Another track');
             INSERT INTO recording_reactions VALUES
                 (1,1,'like',unixepoch('1970-01-02T00:00:00Z')*1000),
                 (1,2,'like',unixepoch('1970-01-02T00:00:00Z')*1000);",
        )
        .execute(&f.pool)
        .await
        .unwrap();
        let boundary = 31 * 24 * 60 * 60;
        for (key, recording, started, listened) in [
            ("too-soon", 1, boundary - 1, 90_000),
            ("replay", 1, boundary + 1, 90_000),
            ("skip", 2, boundary - 1, 1000),
            ("first-counted-play", 2, boundary, 90_000),
        ] {
            let mut playback = report(key);
            playback["recording_id"] = json!(recording);
            playback["started_at"] = json!(started);
            playback["listened_ms"] = json!(listened);
            assert_eq!(
                request(&f.app, "POST", history, alice, Some(playback))
                    .await
                    .0,
                201,
            );
            let (_, _, secrets) =
                request(&f.app, "GET", cards, alice, None).await;
            if key == "first-counted-play" {
                assert_eq!(secrets[5]["unlocked"]["context"]["gap_days"], 30);
            }
            assert_eq!(
                secrets[5]["unlocked"].is_object(),
                key == "first-counted-play",
            );
        }
    }

    /// Test account identities, without any production authentication bypass.
    struct Fixture {
        /// Retain the file-backed SQLite directory until the test finishes.
        _directory: tempfile::TempDir,
        /// Shared catalog and personal activity database.
        pool: SqlitePool,
        /// Complete API with generated documentation enabled.
        app: Router,
        /// Ordinary member who reports the first playback.
        alice: String,
        /// Another account with independent history and idempotency keys.
        bob: String,
    }

    impl Fixture {
        /// Seed two accounts and one recording with no physical audio files.
        async fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let pool = db::connect(&directory.path().join("catalog.db"))
                .await
                .unwrap();
            let alice = crate::auth::token().unwrap();
            let bob = crate::auth::token().unwrap();
            for (name, key) in [("alice", &alice), ("bob", &bob)] {
                db::users::create(&pool, name, &crate::auth::digest(key))
                    .await
                    .unwrap();
            }
            sqlx::query(
                "INSERT INTO recordings (id, title) VALUES (1,'Track')",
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
            Self {
                _directory: directory,
                pool,
                app,
                alice,
                bob,
            }
        }
    }

    #[tokio::test]
    async fn listening_counts_all_library_time_once_including_short_plays() {
        let f = Fixture::new().await;
        let achievements = "/api/v1/me/achievements";
        let history = "/api/v1/me/history";
        assert_eq!(
            request(&f.app, "GET", achievements, None, None).await.0,
            401
        );

        let mut full = report("first-hour");
        full["duration_ms"] = json!(3_600_000);
        full["listened_ms"] = json!(3_600_000);
        for expected in [201, 200] {
            assert_eq!(
                request(
                    &f.app,
                    "POST",
                    history,
                    Some(&f.alice),
                    Some(full.clone())
                )
                .await
                .0,
                expected
            );
        }
        let mut short = report("skip");
        short["listened_ms"] = json!(5000);
        assert_eq!(
            request(&f.app, "POST", history, Some(&f.alice), Some(short))
                .await
                .0,
            201
        );
        let (_, headers, alice) =
            request(&f.app, "GET", achievements, Some(&f.alice), None).await;
        assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(alice[0]["progress"], 3_605_000);
        assert_eq!(alice[0]["levels"][2]["threshold"], 1_800_000_000);
        assert!(alice[0]["levels"][0]["unlocked_at"].is_i64());
        assert!(alice[0]["levels"][1]["unlocked_at"].is_null());
        assert_eq!(alice[1]["available"], false);
        assert_eq!(alice[1]["levels"][2]["threshold"], 250);

        sqlx::query("DELETE FROM playback_events")
            .execute(&f.pool)
            .await
            .unwrap();
        assert_eq!(
            request(&f.app, "GET", achievements, Some(&f.alice), None)
                .await
                .2,
            alice
        );
        let (_, _, bob) =
            request(&f.app, "GET", achievements, Some(&f.bob), None).await;
        assert_eq!(bob[0]["progress"], 0);
        assert!(bob[0]["levels"][0]["unlocked_at"].is_null());
    }

    /// Replays, retries and private IDs behave consistently for every account.
    #[tokio::test]
    async fn reports_retry_safe_events_and_keeps_history_private() {
        let fixture = Fixture::new().await;
        let url = "/api/v1/me/history";
        let (_, headers, empty) =
            request(&fixture.app, "GET", url, Some(&fixture.alice), None)
                .await;
        assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(empty["items"], json!([]));
        let (status, headers, event) = request(
            &fixture.app,
            "POST",
            url,
            Some(&fixture.alice),
            Some(report("phone-play-1")),
        )
        .await;
        assert_eq!(status, 201);
        assert_eq!(event["kind"], "full");
        assert_eq!(event["title"], "Track");
        assert_eq!(event["recording_id"], 1);
        assert!(event.get("user_id").is_none());
        assert!(event["received_at"].as_str().unwrap().ends_with('Z'));
        let location = headers[header::LOCATION].to_str().unwrap();
        assert_eq!(location, "/api/v1/me/history/1");
        let retry = request(
            &fixture.app,
            "POST",
            url,
            Some(&fixture.alice),
            Some(report("phone-play-1")),
        )
        .await;
        assert_eq!(retry.0, 200);
        assert_eq!(retry.2, event);
        let mut changed = report("phone-play-1");
        changed["listened_ms"] = json!(1);
        let conflict = request(
            &fixture.app,
            "POST",
            url,
            Some(&fixture.alice),
            Some(changed),
        )
        .await;
        assert_eq!(conflict.0, 409);
        assert_eq!(conflict.2["error"]["code"], "conflict");
        assert_eq!(
            request(&fixture.app, "GET", location, Some(&fixture.alice), None)
                .await
                .2,
            event
        );
        db::users::set_role(&fixture.pool, "bob", crate::auth::Role::Admin)
            .await
            .unwrap();
        for path in [location, "/api/v1/me/history/999"] {
            assert_eq!(
                request(&fixture.app, "GET", path, Some(&fixture.bob), None)
                    .await
                    .0,
                404
            );
        }
        assert_eq!(
            request(
                &fixture.app,
                "POST",
                url,
                Some(&fixture.bob),
                Some(report("phone-play-1"))
            )
            .await
            .0,
            201
        );
        let mut short = report("phone-play-2");
        short["listened_ms"] = json!(5000);
        short["started_at"] = json!(500);
        assert_eq!(
            request(
                &fixture.app,
                "POST",
                url,
                Some(&fixture.alice),
                Some(short)
            )
            .await
            .2["kind"],
            "short"
        );
        let page = request(
            &fixture.app,
            "GET",
            "/api/v1/me/history?limit=1",
            Some(&fixture.alice),
            None,
        )
        .await
        .2;
        assert_eq!(page["items"], json!([event]));
        assert_eq!(page["total"], 2);
        let page = request(
            &fixture.app,
            "GET",
            "/api/v1/me/history?limit=1&offset=1",
            Some(&fixture.alice),
            None,
        )
        .await
        .2;
        assert_eq!(page["items"][0]["event_id"], "phone-play-2");
        assert_eq!(page["items"][0]["kind"], "short");
        let mut unknown = report("phone-play-3");
        unknown.as_object_mut().unwrap().remove("duration_ms");
        unknown["listened_ms"] = json!(240_000);
        let unknown = request(
            &fixture.app,
            "POST",
            url,
            Some(&fixture.alice),
            Some(unknown),
        )
        .await;
        assert_eq!(unknown.0, 201);
        assert_eq!(unknown.2["kind"], "full");
        assert!(unknown.2["duration_ms"].is_null());
        let favorites = request(
            &fixture.app,
            "GET",
            "/api/v1/me/favorites",
            Some(&fixture.alice),
            None,
        )
        .await
        .2;
        assert_eq!(favorites["items"], json!([]));
        db::users::revoke(&fixture.pool, "alice").await.unwrap();
        assert_eq!(
            request(&fixture.app, "GET", url, Some(&fixture.alice), None)
                .await
                .0,
            401
        );
        assert_eq!(
            db::history::list(&fixture.pool, 1, 50, 0, Default::default())
                .await
                .unwrap()
                .0
                .len(),
            3
        );
        fixture.pool.close().await;
    }

    /// Reject malformed or spoofed facts before inserting any history row.
    #[tokio::test]
    async fn authenticates_and_validates_reports_without_side_effects() {
        let fixture = Fixture::new().await;
        let url = "/api/v1/me/history";
        for (method, path) in [
            ("POST", url),
            ("GET", url),
            ("HEAD", "/api/v1/me/history/x"),
            ("GET", "/api/v1/me/history/x"),
        ] {
            let (status, headers, _) =
                request(&fixture.app, method, path, None, Some(json!({})))
                    .await;
            assert_eq!(status, 401);
            assert_eq!(headers[header::WWW_AUTHENTICATE], "Bearer");
        }
        for (field, value) in [
            ("event_id", json!("")),
            ("event_id", json!("../private")),
            ("event_id", json!("a".repeat(129))),
            ("recording_id", json!(0)),
            ("recording_id", json!(999)),
            ("started_at", json!(-1)),
            ("started_at", json!(i64::MAX)),
            ("listened_ms", json!(0)),
            ("listened_ms", json!(180_001)),
            ("duration_ms", json!(0)),
            ("duration_ms", json!(10)),
            ("user_id", json!(2)),
            ("kind", json!("full")),
        ] {
            let mut invalid = report("bad");
            invalid[field] = value;
            assert_eq!(
                request(
                    &fixture.app,
                    "POST",
                    url,
                    Some(&fixture.alice),
                    Some(invalid)
                )
                .await
                .0,
                422,
                "{field}"
            );
        }
        for field in ["event_id", "recording_id", "started_at", "listened_ms"]
        {
            let mut invalid = report("missing");
            invalid.as_object_mut().unwrap().remove(field);
            assert_eq!(
                request(
                    &fixture.app,
                    "POST",
                    url,
                    Some(&fixture.alice),
                    Some(invalid)
                )
                .await
                .0,
                422
            );
        }
        assert_eq!(
            request(&fixture.app, "POST", url, Some(&fixture.alice), None)
                .await
                .0,
            415
        );
        let mut large = report("large");
        large["event_id"] = json!("a".repeat(5000));
        assert_eq!(
            request(
                &fixture.app,
                "POST",
                url,
                Some(&fixture.alice),
                Some(large)
            )
            .await
            .0,
            413
        );
        for query in ["limit=0", "limit=101", "offset=-1", "user_id=2"] {
            assert_eq!(
                request(
                    &fixture.app,
                    "GET",
                    &format!("{url}?{query}"),
                    Some(&fixture.alice),
                    None
                )
                .await
                .0,
                400
            );
        }
        for id in ["0", "-1", "invalid"] {
            assert_eq!(
                request(
                    &fixture.app,
                    "GET",
                    &format!("{url}/{id}"),
                    Some(&fixture.alice),
                    None
                )
                .await
                .0,
                400
            );
        }
        assert!(
            db::history::list(&fixture.pool, 1, 50, 0, Default::default())
                .await
                .unwrap()
                .0
                .is_empty()
        );
        fixture.pool.close().await;
    }

    /// Generated OpenAPI describes immutable facts and private report routes.
    #[tokio::test]
    async fn documents_history_security_schema_and_retry_statuses() {
        let fixture = Fixture::new().await;
        let schema = request(&fixture.app, "GET", "/openapi.json", None, None)
            .await
            .2;
        for (path, method) in [
            ("/api/v1/me/history", "post"),
            ("/api/v1/me/history", "get"),
            ("/api/v1/me/history/{id}", "get"),
        ] {
            let operation = &schema["paths"][path][method];
            assert!(operation["security"][0]["personal_key"].is_array());
            assert!(operation["responses"]["401"].is_object());
        }
        let report = &schema["paths"]["/api/v1/me/history"]["post"];
        assert!(report["responses"]["201"]["headers"]["Location"].is_object());
        assert!(report["responses"]["200"].is_object());
        assert!(report["responses"]["409"].is_object());
        let input = &schema["components"]["schemas"]["ReportPlayback"];
        assert_eq!(input["properties"]["event_id"]["maxLength"], 128);
        assert!(input["properties"].get("kind").is_none());
        assert_eq!(
            schema["components"]["schemas"]["PlaybackKind"]["enum"],
            json!(["full", "short"])
        );
        fixture.pool.close().await;
    }
}
