//! Serve the optional Web bundle alongside the public API.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use axum::{Router, response::Redirect, routing::get};
use tower_http::services::{ServeDir, ServeFile};

/// Register only supported client routes for direct browser navigation.
///
/// The index is served for the listed Web routes. The asset directories
/// handle their own file lookup and 404 responses. Merge this router
/// with the API router so unknown API paths retain the API error format.
///
/// # Errors
///
/// Returns an error if the index cannot be opened or is not a file.
pub(crate) async fn router(directory: &Path) -> Result<Router> {
    let index = directory.join("index.html");
    let file = tokio::fs::File::open(&index)
        .await
        .with_context(|| format!("Failed to open {}", index.display()))?;
    ensure!(
        file.metadata().await?.is_file(),
        "{} is not a file",
        index.display()
    );

    let mut routes = Router::new();
    for path in [
        "/",
        "/releases",
        "/releases/{id}",
        "/artists",
        "/artists/{id}",
        "/tracks",
        "/favorites",
        "/history",
        "/wave",
        "/for-you",
        "/for-you/beyond",
        "/for-you/beyond/listenbrainz",
        "/for-you/beyond/lastfm",
        "/for-you/beyond/weekly-top",
        "/for-you/rediscover",
        "/for-you/unheard",
        "/wishlist",
        "/downloads/youtube",
        "/downloads/youtube/history",
        "/import/uploads",
        "/import/links",
        "/import/history",
        "/playlists",
        "/playlists/new",
        "/playlists/{id}",
        "/playlists/{id}/edit",
        "/recordings/{id}",
        "/search",
        "/account",
        "/users",
        "/users/new",
        "/users/{id}/edit",
        "/server",
        "/server/scans",
        "/server/audio-analysis",
        "/server/audio-analysis/history",
    ] {
        routes = routes.route_service(path, ServeFile::new(&index));
    }
    Ok(routes
        .route(
            "/for-you/wishlist",
            get(|| async { Redirect::permanent("/wishlist") }),
        )
        .nest_service("/assets", ServeDir::new(directory.join("assets")))
        .nest_service("/wasm", ServeDir::new(directory.join("wasm"))))
}

#[cfg(test)]
mod tests {
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode, header},
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn web_routes_preserve_api_errors_and_asset_404() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        assert!(super::router(path).await.is_err());

        std::fs::write(path.join("index.html"), "web shell").unwrap();
        std::fs::create_dir(path.join("assets")).unwrap();
        std::fs::write(path.join("assets/site.css"), "body {}").unwrap();

        let pool = sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap();
        let app = crate::api::router(
            &crate::config::AuthConfig::default(),
            &crate::config::DocsConfig::default(),
            &pool,
            crate::jobs::ScanService::new(pool.clone(), vec![]),
        )
        .merge(super::router(path).await.unwrap());

        for (uri, status, content_type) in [
            ("/", StatusCode::OK, "text/html"),
            ("/releases/27", StatusCode::OK, "text/html"),
            ("/artists", StatusCode::OK, "text/html"),
            ("/artists/27", StatusCode::OK, "text/html"),
            ("/tracks", StatusCode::OK, "text/html"),
            ("/favorites", StatusCode::OK, "text/html"),
            ("/history", StatusCode::OK, "text/html"),
            ("/wave", StatusCode::OK, "text/html"),
            ("/for-you", StatusCode::OK, "text/html"),
            ("/for-you/beyond", StatusCode::OK, "text/html"),
            ("/for-you/beyond/listenbrainz", StatusCode::OK, "text/html"),
            ("/for-you/beyond/lastfm", StatusCode::OK, "text/html"),
            ("/for-you/beyond/weekly-top", StatusCode::OK, "text/html"),
            ("/for-you/rediscover", StatusCode::OK, "text/html"),
            ("/for-you/unheard", StatusCode::OK, "text/html"),
            ("/wishlist", StatusCode::OK, "text/html"),
            ("/downloads/youtube", StatusCode::OK, "text/html"),
            ("/downloads/youtube/history", StatusCode::OK, "text/html"),
            ("/import/uploads?candidate=1", StatusCode::OK, "text/html"),
            ("/import/history", StatusCode::OK, "text/html"),
            ("/downloads/missing", StatusCode::NOT_FOUND, ""),
            ("/playlists", StatusCode::OK, "text/html"),
            ("/playlists/new", StatusCode::OK, "text/html"),
            ("/playlists/2", StatusCode::OK, "text/html"),
            ("/playlists/2/edit", StatusCode::OK, "text/html"),
            ("/recordings/27", StatusCode::OK, "text/html"),
            ("/search?q=Kino", StatusCode::OK, "text/html"),
            ("/users", StatusCode::OK, "text/html"),
            ("/users/new", StatusCode::OK, "text/html"),
            ("/users/2/edit", StatusCode::OK, "text/html"),
            ("/server", StatusCode::OK, "text/html"),
            ("/server/scans", StatusCode::OK, "text/html"),
            ("/server/audio-analysis", StatusCode::OK, "text/html"),
            (
                "/server/audio-analysis/history",
                StatusCode::OK,
                "text/html",
            ),
            ("/assets/site.css", StatusCode::OK, "text/css"),
            ("/assets/missing.css", StatusCode::NOT_FOUND, ""),
            ("/wasm/missing.wasm", StatusCode::NOT_FOUND, ""),
            ("/api/v1/missing", StatusCode::NOT_FOUND, "application/json"),
            ("/openapi.json", StatusCode::NOT_FOUND, "application/json"),
        ] {
            let response = app
                .clone()
                .oneshot(Request::get(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), status, "{uri}");
            if !content_type.is_empty() {
                assert_eq!(
                    response.headers()[header::CONTENT_TYPE],
                    content_type
                );
            }
            let body = to_bytes(response.into_body(), 4096).await.unwrap();
            if content_type == "text/html" {
                assert_eq!(&body[..], b"web shell");
            }
        }

        let response = app
            .oneshot(
                Request::get("/for-you/wishlist")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PERMANENT_REDIRECT);
        assert_eq!(response.headers()[header::LOCATION], "/wishlist");
    }
}
