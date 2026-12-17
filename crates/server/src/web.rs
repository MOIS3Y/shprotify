//! Serve the optional Web bundle alongside the public API.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    body::Bytes,
    http::{HeaderMap, Method, Uri, header},
    response::{Html, IntoResponse, Response},
};
use tower_http::services::ServeDir;

use crate::{api::error::ApiError, config::WebPalette};

/// Load the browser shell once. Only the client knows its page routes.
///
/// # Errors
///
/// Returns an error if the index cannot be read or themed.
pub(crate) async fn router(
    directory: &Path,
    palette: &WebPalette,
) -> Result<Router> {
    let index = directory.join("index.html");
    let metadata = tokio::fs::metadata(&index)
        .await
        .with_context(|| format!("Failed to inspect {}", index.display()))?;
    ensure!(metadata.is_file(), "{} is not a file", index.display());
    let mut html = tokio::fs::read_to_string(&index)
        .await
        .with_context(|| format!("Failed to read {}", index.display()))?;
    if let Some(css) = palette.stylesheet() {
        let head = html.to_ascii_lowercase().rfind("</head>").context(
            "Web index needs a closing head tag for palette overrides",
        )?;
        html.insert_str(
            head,
            &format!("<style id=\"shprotify-palette\">\n{css}</style>\n"),
        );
    }

    let shell = Bytes::from(html);
    Ok(Router::new()
        .nest_service("/assets", ServeDir::new(directory.join("assets")))
        .nest_service("/wasm", ServeDir::new(directory.join("wasm")))
        .fallback(
            move |method: Method, uri: Uri, headers: HeaderMap| async move {
                serve_page(shell, method, uri, headers)
            },
        ))
}

/// Missing API endpoints, disabled docs and non-page requests stay JSON 404s.
/// The root also serves clients that do not send an explicit HTML preference.
fn serve_page(
    shell: Bytes,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let path = uri.path();
    let namespace = path.trim_start_matches('/').split('/').next();
    if !matches!(method, Method::GET | Method::HEAD)
        || matches!(namespace, Some("api" | "docs" | "openapi.json"))
    {
        return ApiError::NotFound.into_response();
    }
    let response = if accepts_page(&headers, path == "/") {
        ([(header::CACHE_CONTROL, "no-cache")], Html(shell)).into_response()
    } else {
        ApiError::NotFound.into_response()
    };
    ([(header::VARY, "Accept")], response).into_response()
}

fn accepts_page(headers: &HeaderMap, root: bool) -> bool {
    let mut wildcard = !headers.contains_key(header::ACCEPT);
    for range in headers
        .get_all(header::ACCEPT)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
    {
        let mut parts = range.split(';');
        let mime = parts.next().unwrap_or_default().trim();
        let allowed = !parts.any(|param| {
            param.split_once('=').is_some_and(|(key, value)| {
                key.trim().eq_ignore_ascii_case("q")
                    && value.trim().parse::<f32>() == Ok(0.0)
            })
        });
        if mime.eq_ignore_ascii_case("text/html") {
            return allowed;
        }
        if mime == "*/*" {
            wildcard = allowed;
        }
    }
    root && wildcard
}

#[cfg(test)]
mod tests {
    use axum::{
        Router,
        body::{Body, to_bytes},
        http::{Method, Request, StatusCode, header},
        response::Response,
    };
    use tower::ServiceExt;

    use super::WebPalette;

    async fn request(
        app: &Router,
        method: Method,
        uri: &str,
        accept: &str,
    ) -> Response {
        app.clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header(header::ACCEPT, accept)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }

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
        let response =
            request(&router, Method::GET, "/radio", "text/html").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        let html = std::str::from_utf8(&body).unwrap();
        let (head, _) = html.split_once("</HEAD>").unwrap();
        assert!(head.contains("<style id=\"shprotify-palette\">"));
        assert!(head.contains("--palette-dark-background: #211a31;"));
        assert!(head.contains("--palette-dark-accent-text: #ffffff;"));
        assert_eq!(std::fs::read_to_string(index_path).unwrap(), index);
    }

    #[tokio::test]
    async fn browser_navigation_does_not_mask_api_or_asset_errors() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        assert!(super::router(path, &WebPalette::default()).await.is_err());
        std::fs::write(path.join("index.html"), "web shell").unwrap();
        std::fs::create_dir(path.join("assets")).unwrap();
        std::fs::write(path.join("assets/site.css"), "body {}").unwrap();

        let pool = sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap();
        let app = crate::api::router(
            &crate::config::AuthConfig::default(),
            &crate::config::DocsConfig { enabled: false },
            &pool,
            crate::jobs::ScanService::new(pool.clone(), vec![]),
        )
        .fallback_service(
            super::router(path, &WebPalette::default()).await.unwrap(),
        );

        for uri in [
            "/",
            "/radio/live?station=4",
            "/playlists/shared",
            "/share",
            "/apiary",
        ] {
            let response =
                request(&app, Method::GET, uri, "text/html, */*;q=0.8").await;
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            assert_eq!(response.headers()[header::VARY], "Accept");
            assert_eq!(
                to_bytes(response.into_body(), 128).await.unwrap(),
                "web shell"
            );
        }
        let root = request(&app, Method::GET, "/", "*/*").await;
        assert_eq!(root.status(), StatusCode::OK);
        let excluded =
            request(&app, Method::GET, "/", "*/*, text/html;q=0").await;
        assert_eq!(excluded.status(), StatusCode::NOT_FOUND);
        let head = request(&app, Method::HEAD, "/radio", "text/html").await;
        assert_eq!(head.status(), StatusCode::OK);
        assert!(to_bytes(head.into_body(), 128).await.unwrap().is_empty());

        for uri in [
            "/api",
            "/api/v1/missing",
            "/api/v2",
            "/docs",
            "/docs/index.html",
            "/openapi.json",
        ] {
            let response = request(&app, Method::GET, uri, "text/html").await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
            assert_eq!(
                response.headers()[header::CONTENT_TYPE],
                "application/json"
            );
        }
        for uri in ["/assets/missing.css", "/wasm/missing.wasm"] {
            let response = request(&app, Method::GET, uri, "text/html").await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        }
        for accept in ["application/json", "*/*", "text/html;q=0, */*"] {
            let response = request(&app, Method::GET, "/radio", accept).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
        }
        let post = request(&app, Method::POST, "/radio", "text/html").await;
        assert_eq!(post.status(), StatusCode::NOT_FOUND);
        let css = request(&app, Method::GET, "/assets/site.css", "*/*").await;
        assert_eq!(css.status(), StatusCode::OK);
        assert_eq!(css.headers()[header::CONTENT_TYPE], "text/css");
    }
}
