//! Serve the optional Web bundle alongside the public API.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    body::Bytes,
    http::header,
    response::{Html, Redirect},
    routing::get,
};
use tower_http::services::{ServeDir, ServeFile};

use crate::config::WebPalette;

/// Register only supported client routes for direct browser navigation.
///
/// The index is served for the listed Web routes. The asset directories
/// handle their own file lookup and 404 responses. Merge this router
/// with the API router so unknown API paths retain the API error format.
///
/// # Errors
///
/// Returns an error if the index cannot be opened, is not a file, or
/// cannot be themed with the configured palette.
pub(crate) async fn router(
    directory: &Path,
    palette: &WebPalette,
) -> Result<Router> {
    let index = directory.join("index.html");
    let file = tokio::fs::File::open(&index)
        .await
        .with_context(|| format!("Failed to open {}", index.display()))?;
    ensure!(
        file.metadata().await?.is_file(),
        "{} is not a file",
        index.display()
    );

    let themed = if let Some(css) = palette.stylesheet() {
        let mut html = tokio::fs::read_to_string(&index)
            .await
            .with_context(|| format!("Failed to read {}", index.display()))?;
        let head = html.to_ascii_lowercase().rfind("</head>").context(
            "Web index needs a closing head tag for palette overrides",
        )?;
        html.insert_str(
            head,
            &format!("<style id=\"shprotify-palette\">\n{css}</style>\n"),
        );
        Some(Bytes::from(html))
    } else {
        None
    };

    let mut routes = Router::new();
    for path in [
        // Library and search.
        "/",
        "/releases",
        "/releases/{id}",
        "/artists",
        "/artists/{id}",
        "/tracks",
        "/external-library/releases",
        "/external-library/artists",
        "/external-library/tracks",
        "/recordings/{id}",
        "/search",
        // Personal collections and listening history.
        "/favorites",
        "/favorites/artists",
        "/favorites/releases",
        "/history",
        "/insights",
        "/insights/achievements",
        "/insights/year",
        "/share",
        "/shares",
        "/playlists",
        "/playlists/new",
        "/playlists/{id}",
        "/playlists/{id}/edit",
        "/wishlist",
        // Recommendations and discovery.
        "/wave",
        "/for-you",
        "/for-you/beyond",
        "/for-you/beyond/listenbrainz",
        "/for-you/beyond/charts",
        "/for-you/beyond/genres",
        "/for-you/beyond/genres/{id}",
        "/for-you/beyond/trending",
        "/for-you/beyond/trending/{id}",
        "/for-you/rediscover",
        "/for-you/unheard",
        "/for-you/daily",
        "/for-you/personal-mixes/{mix}",
        "/for-you/moods/{mood}",
        "/for-you/genres",
        "/for-you/genres/{id}",
        // Downloads and imports.
        "/import/youtube",
        "/downloads/youtube",
        "/downloads/youtube/history",
        "/import/uploads",
        "/import/links",
        "/import/history",
        // Account and administration.
        "/account",
        "/users",
        "/users/new",
        "/users/{id}/edit",
        "/server",
        "/server/scans",
        "/server/audio-analysis",
        "/server/audio-analysis/history",
    ] {
        routes = if let Some(html) = themed.clone() {
            routes.route(
                path,
                get(move || async {
                    ([(header::CACHE_CONTROL, "no-cache")], Html(html))
                }),
            )
        } else {
            routes.route_service(path, ServeFile::new(&index))
        };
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

    use super::WebPalette;

    #[tokio::test]
    async fn web_palette_is_applied_to_the_shell_without_mutating_the_bundle()
    {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        let index =
            "<html><HEAD><title>Test</title></HEAD><body></body></html>";
        let index_path = path.join("index.html");
        std::fs::write(&index_path, index).unwrap();
        let palette: WebPalette = serde_json::from_value(serde_json::json!({
            "dark": {"background": "#211a31", "accent": "#100740"}
        }))
        .unwrap();
        let router = super::router(path, &palette).await.unwrap();

        for route in ["/", "/recordings/1", "/search?q=test"] {
            let response = router
                .clone()
                .oneshot(Request::get(route).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
            let body = to_bytes(response.into_body(), 4096).await.unwrap();
            let html = std::str::from_utf8(&body).unwrap();
            let (head, _) = html.split_once("</HEAD>").unwrap();
            assert!(head.contains("<style id=\"shprotify-palette\">"));
            assert!(head.contains("--palette-dark-background: #211a31;"));
            assert!(head.contains("--palette-dark-accent-text: #ffffff;"));
        }
        let head = router
            .oneshot(Request::head("/tracks").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(head.status(), StatusCode::OK);
        assert!(to_bytes(head.into_body(), 4096).await.unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(index_path).unwrap(), index);
    }

    #[tokio::test]
    async fn web_routes_preserve_api_errors_and_asset_404() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        assert!(super::router(path, &WebPalette::default()).await.is_err());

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
        .merge(super::router(path, &WebPalette::default()).await.unwrap());

        for (uri, status, content_type) in [
            // Library and search.
            ("/", StatusCode::OK, "text/html"),
            ("/releases", StatusCode::OK, "text/html"),
            ("/releases/27", StatusCode::OK, "text/html"),
            ("/artists", StatusCode::OK, "text/html"),
            ("/artists/27", StatusCode::OK, "text/html"),
            ("/tracks", StatusCode::OK, "text/html"),
            ("/external-library/releases", StatusCode::OK, "text/html"),
            ("/external-library/artists", StatusCode::OK, "text/html"),
            ("/external-library/tracks", StatusCode::OK, "text/html"),
            ("/recordings/27", StatusCode::OK, "text/html"),
            ("/search?q=Kino", StatusCode::OK, "text/html"),
            // Personal collections and listening history.
            ("/favorites", StatusCode::OK, "text/html"),
            ("/favorites/artists", StatusCode::OK, "text/html"),
            ("/favorites/releases", StatusCode::OK, "text/html"),
            ("/history", StatusCode::OK, "text/html"),
            ("/insights", StatusCode::OK, "text/html"),
            ("/insights/achievements", StatusCode::OK, "text/html"),
            ("/insights/year", StatusCode::OK, "text/html"),
            ("/playlists", StatusCode::OK, "text/html"),
            ("/playlists/new", StatusCode::OK, "text/html"),
            ("/playlists/2", StatusCode::OK, "text/html"),
            ("/playlists/2/edit", StatusCode::OK, "text/html"),
            ("/wishlist", StatusCode::OK, "text/html"),
            // Recommendations and discovery.
            ("/wave", StatusCode::OK, "text/html"),
            ("/for-you", StatusCode::OK, "text/html"),
            ("/for-you/beyond", StatusCode::OK, "text/html"),
            ("/for-you/beyond/listenbrainz", StatusCode::OK, "text/html"),
            ("/for-you/beyond/charts", StatusCode::OK, "text/html"),
            ("/for-you/beyond/genres", StatusCode::OK, "text/html"),
            (
                "/for-you/beyond/genres/genre-pop",
                StatusCode::OK,
                "text/html",
            ),
            ("/for-you/rediscover", StatusCode::OK, "text/html"),
            ("/for-you/unheard", StatusCode::OK, "text/html"),
            ("/for-you/daily", StatusCode::OK, "text/html"),
            ("/for-you/moods/calm", StatusCode::OK, "text/html"),
            ("/for-you/genres", StatusCode::OK, "text/html"),
            ("/for-you/genres/17", StatusCode::OK, "text/html"),
            // Downloads and imports.
            ("/import/youtube", StatusCode::OK, "text/html"),
            ("/downloads/youtube", StatusCode::OK, "text/html"),
            ("/downloads/youtube/history", StatusCode::OK, "text/html"),
            ("/import/uploads?candidate=1", StatusCode::OK, "text/html"),
            ("/import/history", StatusCode::OK, "text/html"),
            // Account and administration.
            ("/account", StatusCode::OK, "text/html"),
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
            // Unregistered pages, assets, and API responses.
            ("/downloads/missing", StatusCode::NOT_FOUND, ""),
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
