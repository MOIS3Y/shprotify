//! External collection indexing, catalog navigation and media delivery.

use anyhow::{Result, ensure};
use reqwest::{Method, StatusCode, header};
use serde_json::json;

use crate::support::{Fixture, cover, id, string, wave};

/// Scan external files, browse the catalog, protect external tags and seek audio.
#[tokio::test]
async fn collection_scan_browsing_artwork_and_streaming() -> Result<()> {
    let mut server = Fixture::new(false).await?;
    let member = server.member("listener").await?;
    server.start().await?;
    server
        .json(
            Method::GET,
            "/api/v1/recordings",
            "",
            None,
            StatusCode::UNAUTHORIZED,
        )
        .await?;
    server
        .json(
            Method::POST,
            "/api/v1/library/scans",
            &member,
            None,
            StatusCode::FORBIDDEN,
        )
        .await?;
    let scan = server.scan().await?;
    assert_eq!(scan["status"], "completed");
    assert_eq!(scan["imported"], 1);
    assert_eq!(scan["errors"], 0);
    let recordings = server
        .json(
            Method::GET,
            "/api/v1/recordings?has_audio=true&limit=1",
            &member,
            None,
            StatusCode::OK,
        )
        .await?;
    assert_eq!(recordings["total"], 1);
    assert_eq!(recordings["has_more"], false);
    let recording = &recordings["items"][0];
    let recording_id = id(recording, "id")?;
    assert_eq!(recording["title"], "Offline song");
    assert_eq!(recording["artists"][0]["name"], "Offline artist");
    assert_eq!(recording["duration_ms"], 1000);
    let stream = string(&recording["files"][0], "stream_url")?;
    let releases = server
        .json(
            Method::GET,
            "/api/v1/releases",
            &member,
            None,
            StatusCode::OK,
        )
        .await?;
    assert_eq!(releases["items"][0]["title"], "Offline album");
    let release_id = id(&releases["items"][0], "id")?;
    let tracks = server
        .json(
            Method::GET,
            &format!("/api/v1/releases/{release_id}/tracks"),
            &member,
            None,
            StatusCode::OK,
        )
        .await?;
    assert_eq!(tracks["items"][0]["recording_id"], recording_id);
    let search = server
        .json(
            Method::GET,
            "/api/v1/search?q=Offline",
            &member,
            None,
            StatusCode::OK,
        )
        .await?;
    assert_eq!(search["items"].as_array().unwrap().len(), 3);

    let metadata_path = format!("/api/v1/metadata/recording/{recording_id}");
    let metadata = server
        .json(
            Method::GET,
            &metadata_path,
            &server.admin,
            None,
            StatusCode::OK,
        )
        .await?;
    let png = cover()?;
    let upload = format!(
        "{metadata_path}/artwork?version={}",
        id(&metadata, "version")?
    );
    server
        .response(
            server
                .request(Method::PUT, &upload, &server.admin)
                .header(header::CONTENT_TYPE, "image/png")
                .body(png.clone()),
            StatusCode::UNPROCESSABLE_ENTITY,
        )
        .await?;

    server
        .response(
            server.request(Method::GET, stream, ""),
            StatusCode::UNAUTHORIZED,
        )
        .await?;
    let head = server
        .response(
            server.request(Method::HEAD, stream, &member),
            StatusCode::OK,
        )
        .await?;
    assert_eq!(
        head.headers()[header::CONTENT_LENGTH],
        wave()?.len().to_string()
    );
    ensure!(head.bytes().await?.is_empty());
    let audio = server
        .response(server.request(Method::GET, stream, &member), StatusCode::OK)
        .await?;
    assert_eq!(audio.bytes().await?.as_ref(), wave()?);
    let range = server
        .response(
            server
                .request(Method::GET, stream, &member)
                .header(header::RANGE, "bytes=0-3"),
            StatusCode::PARTIAL_CONTENT,
        )
        .await?;
    assert_eq!(
        range.headers()[header::CONTENT_RANGE],
        format!("bytes 0-3/{}", wave()?.len())
    );
    assert_eq!(range.bytes().await?.as_ref(), b"RIFF");
    let history = server
        .json(
            Method::GET,
            "/api/v1/me/history",
            &member,
            None,
            StatusCode::OK,
        )
        .await?;
    assert_eq!(history["items"], json!([]));

    let scan = server.scan().await?;
    assert_eq!(scan["imported"], 0);
    assert_eq!(scan["unchanged"], 1);
    assert_eq!(std::fs::read(server.path("music/song.wav"))?, wave()?);
    let path = server.path("music/song.wav");
    std::fs::remove_file(&path)?;
    server.scan().await?;
    let detail_path = format!("/api/v1/recordings/{recording_id}");
    let missing = server.get(&detail_path, &member).await?;
    assert_eq!(missing["has_audio"], false);
    assert_eq!(missing["external_source"]["source_id"], "music");
    assert!(missing["external_source"]["path"].is_null());
    assert!(missing["external_source"]["library"].is_null());
    let admin = server.get(&detail_path, &server.admin).await?;
    assert_eq!(admin["external_source"]["path"], "song.wav");
    assert_eq!(missing["external_source"]["available"], false);
    assert!(missing["external_source"]["sha256"].is_string());
    let visible = server.get("/api/v1/recordings", &member).await?;
    assert_eq!(visible["total"], 0);
    for list in [
        "/api/v1/artists",
        "/api/v1/releases",
        "/api/v1/search?q=Offline",
    ] {
        let visible = server.get(list, &member).await?;
        assert_eq!(visible["items"], json!([]));
    }
    std::fs::write(path, wave()?)?;
    server.scan().await?;
    let restored = server.get(&detail_path, &member).await?;
    assert_eq!(restored["id"], recording_id);
    assert_eq!(restored["external_source"]["available"], true);
    assert_eq!(restored["files"][0]["stream_url"], stream);

    let schema = server
        .json(Method::GET, "/openapi.json", "", None, StatusCode::OK)
        .await?;
    ensure!(schema["paths"]["/api/v1/recordings"].is_object());
    server.stop().await
}

/// Shared endpoints filter ownership before paging and keep IDs independent.
#[tokio::test]
async fn separates_managed_and_external_catalog_pages() -> Result<()> {
    let mut server = Fixture::new(false).await?;
    server.start().await?;
    server.scan().await?;
    let token = &server.admin;
    assert_eq!(
        server.get("/api/v1/capabilities", "").await?["features"]["library"]["external"],
        true
    );

    let artist = server
        .json(
            Method::POST,
            "/api/v1/artists",
            token,
            Some(json!({"name":"Offline artist"})),
            StatusCode::CREATED,
        )
        .await?;
    let artist = id(&artist, "id")?;
    let release = server
        .json(
            Method::POST,
            "/api/v1/releases",
            token,
            Some(json!({
                "title":"Offline album","kind":"album","artist_ids":[artist]
            })),
            StatusCode::CREATED,
        )
        .await?;
    let recording = server
        .json(
            Method::POST,
            "/api/v1/recordings",
            token,
            Some(json!({"title":"Offline song","artist_ids":[artist]})),
            StatusCode::CREATED,
        )
        .await?;
    for (resource, managed_id) in [
        ("artists", artist),
        ("releases", id(&release, "id")?),
        ("recordings", id(&recording, "id")?),
    ] {
        let path = format!("/api/v1/{resource}");
        let managed = server
            .get(&format!("{path}?source=managed&limit=1"), token)
            .await?;
        let external = server
            .get(&format!("{path}?source=external&limit=1"), token)
            .await?;
        assert_eq!(managed["total"], 1, "{resource}");
        assert_eq!(external["total"], 1, "{resource}");
        assert_eq!(id(&managed["items"][0], "id")?, managed_id);
        assert_ne!(id(&external["items"][0], "id")?, managed_id);
        assert_eq!(external["items"][0]["external"], true);
    }

    let response = server
        .get(
            "/api/v1/search?q=Offline&kind=artist&source=managed&limit=1",
            token,
        )
        .await?;
    assert_eq!(response["items"][0]["id"], artist, "{response}");
    let response = server
        .get(
            "/api/v1/search?q=Offline&kind=artist&source=external&limit=1",
            token,
        )
        .await?;
    assert_eq!(response["items"][0]["external"], true);
    server.stop().await
}
