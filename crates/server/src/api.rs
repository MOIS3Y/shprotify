//! Mount versioned APIs, documentation and the optional browser client.

mod docs;
pub(crate) mod error;
mod pagination;
#[cfg(test)]
mod permissions;
mod response;
mod v1;

use axum::{
    Router,
    http::{Method, header},
};
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;

use crate::{config::DocsConfig, jobs::ScanService};

use self::error::ApiError;

/// Response marker for playback that may be interrupted during shutdown.
#[derive(Clone, Copy)]
pub(crate) struct PlaybackStream;

/// Build the full router with local services for request-level tests.
#[cfg(test)]
pub(crate) fn router(
    auth: &crate::config::AuthConfig,
    config: &DocsConfig,
    pool: &sqlx::SqlitePool,
    scans: ScanService,
) -> Router {
    let metadata = crate::jobs::metadata::MetadataService::new(
        pool.clone(),
        scans.roots(),
        crate::config::MetadataConfig::offline(),
    )
    .expect("Disabled metadata adapters require no configuration");
    let discovery = crate::jobs::discovery::DiscoveryService::new(
        pool.clone(),
        crate::config::DiscoveryConfig::offline(),
    )
    .expect("Disabled discovery adapters need no configuration");
    let imports = crate::jobs::imports::ImportService::new(
        pool.clone(),
        crate::config::ImportsConfig::default(),
        None,
    );
    router_with_services(
        auth,
        config,
        pool,
        Services {
            web: None,
            configuration: Default::default(),
            storage: None,
            lyrics: Default::default(),
            scans,
            audio_analysis:
                crate::jobs::audio_analysis::AnalysisService::disabled(pool),
            metadata,
            discovery,
            imports,
            automation: crate::config::AutomationConfig::default(),
            clients: crate::config::ClientSettings::default(),
            removals: crate::jobs::removals::RemovalService::new(
                pool.clone(),
                None,
            ),
        },
    )
}

/// Application-owned services and immutable scheduling policy for HTTP routes.
pub(crate) struct Services {
    /// Optional browser application for paths outside the API.
    pub(crate) web: Option<Router>,
    pub(crate) configuration: crate::config::Configuration,
    pub(crate) storage: Option<crate::jobs::storage::StorageService>,
    /// Playback lyrics source policy.
    pub(crate) lyrics: crate::config::LyricsConfig,
    /// Supervised collection scanner and configured external roots.
    pub(crate) scans: ScanService,
    /// Local audio analysis executor and similarity profile.
    pub(crate) audio_analysis: crate::jobs::audio_analysis::AnalysisService,
    /// Existing proposal executor; routes never spawn another lifecycle.
    pub(crate) metadata: crate::jobs::metadata::MetadataService,
    /// Existing private recommendation executor.
    pub(crate) discovery: crate::jobs::discovery::DiscoveryService,
    /// Acquisition executor and read-only import policy.
    pub(crate) imports: crate::jobs::imports::ImportService,
    /// Supervised file unregistering and managed-object removal.
    pub(crate) removals: crate::jobs::removals::RemovalService,
    /// Catalog privacy, browser origins and media credential policy.
    pub(crate) clients: crate::config::ClientSettings,
    /// Interval admission defaults and administrator limits.
    pub(crate) automation: crate::config::AutomationConfig,
}

/// Mount every operation before applying the common JSON 405 fallback.
/// The Web fallback must leave unknown API paths as JSON 404 responses.
pub(crate) fn router_with_services(
    auth: &crate::config::AuthConfig,
    config: &DocsConfig,
    pool: &sqlx::SqlitePool,
    mut services: Services,
) -> Router {
    let web = services.web.take();
    let origins = std::mem::take(&mut services.clients.cors_origins);
    let (router, mut schema) =
        OpenApiRouter::with_openapi(docs::ApiDoc::openapi())
            .nest(v1::PREFIX, v1::router(auth, pool, services))
            .split_for_parts();

    docs::catalog_policy(&mut schema);
    let router = docs::attach(router, schema, config)
        .method_not_allowed_fallback(method_not_allowed);
    let router = match web {
        Some(web) => router.fallback_service(web),
        None => router.fallback(not_found),
    };
    cors(
        router.layer(axum::middleware::from_fn(browser_cache)),
        &origins,
    )
}

/// Shared caches cannot infer authentication from our custom header.
/// Never reuse a personalized response for a different session.
async fn browser_cache(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let browser = request.headers().contains_key(crate::auth::browser::HEADER);
    let mut response = next.run(request).await;
    if browser {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-store"),
        );
    }
    response
}

/// Return a JSON 404 for paths that do not match any API route.
async fn not_found() -> ApiError {
    ApiError::NotFound
}

/// Return a JSON 405; Axum supplies the route's allowed methods header.
async fn method_not_allowed() -> ApiError {
    ApiError::MethodNotAllowed
}

/// Enable browser access only for configured exact origins, without cookies.
fn cors(router: Router, origins: &[String]) -> Router {
    if origins.is_empty() {
        return router;
    }
    // Configuration validation guarantees valid header values. Invalid
    // internal fixtures fail closed instead of adding a wildcard.
    let origins: Vec<_> = origins
        .iter()
        .filter_map(|origin| origin.parse().ok())
        .collect();
    router.layer(
        tower_http::cors::CorsLayer::new()
            .allow_origin(origins)
            .allow_methods([
                Method::GET,
                Method::HEAD,
                Method::POST,
                Method::PUT,
                Method::DELETE,
                Method::OPTIONS,
            ])
            .allow_headers([
                header::AUTHORIZATION,
                header::CONTENT_TYPE,
                header::RANGE,
                header::IF_RANGE,
                header::IF_NONE_MATCH,
            ])
            .expose_headers([
                header::CONTENT_LENGTH,
                header::CONTENT_RANGE,
                header::ACCEPT_RANGES,
                header::ETAG,
                header::LOCATION,
                header::RETRY_AFTER,
                header::WWW_AUTHENTICATE,
                header::ALLOW,
            ])
            .max_age(std::time::Duration::from_secs(600)),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    //! Router-level checks without opening network sockets.

    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode, header},
        routing::get,
    };
    use tower::ServiceExt;

    use super::*;

    /// Compare creation fields while allowing richer client read projections.
    pub(crate) fn assert_base(
        actual: &serde_json::Value,
        expected: &serde_json::Value,
    ) {
        for (key, value) in expected.as_object().unwrap() {
            assert_eq!(&actual[key], value, "{key}");
        }
    }

    /// Authenticate catalog contract fixtures with a real administrator key.
    /// Authorization-specific tests use the unmodified production router.
    pub(crate) async fn with_admin(
        app: Router,
        pool: &sqlx::SqlitePool,
    ) -> Router {
        let token = crate::auth::token().unwrap();
        let name = format!("test-{}", &token[4..20]);
        crate::db::users::create(pool, &name, &crate::auth::digest(&token))
            .await
            .unwrap();
        crate::db::users::set_role(pool, &name, crate::auth::Role::Admin)
            .await
            .unwrap();
        app.layer(axum::middleware::from_fn(
            move |mut request: Request<Body>, next: axum::middleware::Next| {
                let token = token.clone();
                async move {
                    request.headers_mut().insert(
                        header::AUTHORIZATION,
                        format!("Bearer {token}").parse().unwrap(),
                    );
                    next.run(request).await
                }
            },
        ))
    }

    /// Build the default router with all documentation routes disabled.
    fn router() -> Router {
        super::router(
            &crate::config::AuthConfig::default(),
            &DocsConfig::default(),
            &test_pool(),
            ScanService::new(test_pool(), vec![]),
        )
    }

    /// Supply unused state for routes that do not access the database.
    fn test_pool() -> sqlx::SqlitePool {
        sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap()
    }

    /// Health returns HTTP 200 with the documented JSON response.
    #[tokio::test]
    async fn health_returns_ok_json() {
        let response = router()
            .oneshot(
                Request::get("/api/v1/health").body(Body::empty()).unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/json"
        );
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(body.as_ref(), br#"{"status":"ok"}"#);
    }

    /// Unknown paths return JSON 404 regardless of the requested method.
    #[tokio::test]
    async fn unknown_route_returns_not_found() {
        for method in ["GET", "POST", "OPTIONS"] {
            let response = router()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri("/missing")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();

            assert_eq!(response.status(), StatusCode::NOT_FOUND);
            assert_eq!(
                response.headers()[header::CONTENT_TYPE],
                "application/json"
            );
            let body = to_bytes(response.into_body(), 1024).await.unwrap();
            assert_eq!(
                body.as_ref(),
                concat!(
                    r#"{"error":{"code":"not_found","reason":null,"#,
                    r#""message":"Resource not found"}}"#
                )
                .as_bytes()
            );
        }
    }

    /// Unsupported methods receive JSON 405 with an accurate Allow header.
    #[tokio::test]
    async fn unsupported_method_returns_json_and_allowed_methods() {
        for method in ["POST", "PUT", "DELETE", "OPTIONS"] {
            let response = router()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri("/api/v1/health")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();

            assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
            assert_eq!(response.headers()[header::ALLOW], "GET,HEAD");
            assert_eq!(
                response.headers()[header::CONTENT_TYPE],
                "application/json"
            );
            let body = to_bytes(response.into_body(), 1024).await.unwrap();
            assert_eq!(
                body.as_ref(),
                concat!(
                    r#"{"error":{"code":"method_not_allowed","reason":null,"#,
                    r#""message":"Method not allowed"}}"#
                )
                .as_bytes()
            );
        }
    }

    /// HEAD remains supported for health and returns no response body.
    #[tokio::test]
    async fn head_health_remains_supported() {
        let response = router()
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri("/api/v1/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert!(body.is_empty());
    }

    /// A fallible handler uses the shared error response through Result.
    #[tokio::test]
    async fn internal_handler_error_returns_safe_json() {
        let app = router().route("/failure", get(failing_handler));
        let response = app
            .oneshot(Request::get("/failure").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/json"
        );
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(
            body.as_ref(),
            concat!(
                r#"{"error":{"code":"internal_error","reason":null,"#,
                r#""message":"Internal server error"}}"#
            )
            .as_bytes()
        );
    }

    /// Simulate a failing dependency without exposing a production endpoint.
    async fn failing_handler() -> Result<(), ApiError> {
        Err(anyhow::anyhow!("database password=secret").into())
    }

    /// Only v1 API paths exist, independently of documentation visibility.
    #[tokio::test]
    async fn unversioned_and_unknown_api_paths_return_json_not_found() {
        for enabled in [false, true] {
            let app = super::router(
                &crate::config::AuthConfig::default(),
                &DocsConfig { enabled },
                &test_pool(),
                ScanService::new(test_pool(), vec![]),
            );
            for path in [
                "/health",
                "/api/v1",
                "/api/v1/",
                "/api/v1/missing",
                "/api/v2/health",
                "/api/v1/docs",
                "/api/v1/openapi.json",
            ] {
                let response = app
                    .clone()
                    .oneshot(Request::get(path).body(Body::empty()).unwrap())
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::NOT_FOUND);
                let body = to_bytes(response.into_body(), 1024).await.unwrap();
                let error: serde_json::Value =
                    serde_json::from_slice(&body).unwrap();
                assert_eq!(error["error"]["code"], "not_found", "{path}");
            }
        }
    }
}
