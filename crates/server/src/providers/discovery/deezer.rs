//! Normalize public Deezer editorial cards and complete playlist snapshots.

use std::{collections::HashSet, time::Duration};

use anyhow::{Result, ensure};
use serde::Deserialize;

use super::DiscoveryProviders;
use crate::discovery::{
    CandidateData, CandidateKind, Credit, GeneratedFeed, Suggestion,
    TrendingPlaylist,
};

const BASE: &str = "https://api.deezer.com";
const MAX_PLAYLIST_TRACKS: usize = 10_000;

#[derive(Deserialize)]
struct Editorial {
    playlists: EditorialList,
}

#[derive(Deserialize)]
struct EditorialList {
    data: Vec<Playlist>,
}

#[derive(Deserialize)]
struct Playlist {
    id: u64,
    title: String,
    picture_medium: Option<String>,
    nb_tracks: Option<u32>,
}

#[derive(Deserialize)]
struct TrackPage {
    data: Vec<Track>,
    total: usize,
    next: Option<String>,
}

#[derive(Deserialize)]
struct Track {
    id: u64,
    title: String,
    artist: NamedArtist,
    album: NamedAlbum,
    duration: u32,
}

#[derive(Deserialize)]
struct NamedArtist {
    name: String,
}

#[derive(Deserialize)]
struct NamedAlbum {
    title: String,
}

impl DiscoveryProviders {
    /// Fetch editorial cards without loading the tracks of each playlist.
    pub(crate) async fn trending_playlists(
        &self,
    ) -> Result<Vec<TrendingPlaylist>> {
        let value = self
            .get_json(
                super::Provider::Deezer,
                &format!("{BASE}/editorial/0/charts"),
                &[("limit", "18")],
                None,
            )
            .await?;
        let shelf: Editorial = serde_json::from_value(value)?;
        let mut seen = HashSet::new();
        Ok(shelf
            .playlists
            .data
            .into_iter()
            .take(18)
            .filter(|item| item.id != 0 && seen.insert(item.id))
            .filter_map(|item| {
                Some(TrendingPlaylist {
                    id: format!("deezer-playlist-{}", item.id),
                    title: crate::discovery::text(&item.title, 255).ok()?,
                    artwork_url: item
                        .picture_medium
                        .filter(|url| artwork_url(url)),
                    source_url: format!(
                        "https://www.deezer.com/playlist/{}",
                        item.id
                    ),
                    track_count: item.nb_tracks,
                })
            })
            .collect())
    }

    /// Follow playlist pagination using a fixed endpoint and bounded offsets.
    pub(crate) async fn deezer_playlist(
        &self,
        id: u64,
        title: &str,
    ) -> Result<GeneratedFeed> {
        self.deezer_playlist_from(BASE, id, title).await
    }

    async fn deezer_playlist_from(
        &self,
        base: &str,
        id: u64,
        title: &str,
    ) -> Result<GeneratedFeed> {
        let path = format!("{base}/playlist/{id}/tracks");
        let mut total = None;
        let mut items = Vec::new();
        loop {
            let index = items.len().to_string();
            let value = self
                .get_json(
                    super::Provider::Deezer,
                    &path,
                    &[("index", &index), ("limit", "500")],
                    Some(Duration::from_secs(20)),
                )
                .await?;
            let page: TrackPage = serde_json::from_value(value)?;
            let count = page.data.len();
            ensure!(
                page.total <= MAX_PLAYLIST_TRACKS,
                "Deezer playlist is too large"
            );
            ensure!(
                *total.get_or_insert(page.total) == page.total,
                "Deezer playlist changed during refresh"
            );
            ensure!(
                items.len() + count <= page.total,
                "Invalid Deezer playlist page"
            );
            items.extend(
                page.data
                    .into_iter()
                    .map(track)
                    .collect::<Result<Vec<_>>>()?,
            );
            if items.len() == page.total {
                break;
            }
            ensure!(
                page.next.is_some() && count > 0,
                "Incomplete Deezer playlist"
            );
        }
        Ok(GeneratedFeed {
            title: title.into(),
            source_url: Some(format!("https://www.deezer.com/playlist/{id}")),
            items,
            warnings: vec![],
        })
    }

    /// Whether this operator has enabled the public Deezer adapter.
    pub(crate) fn deezer_enabled(&self) -> bool {
        self.config.deezer.enabled
    }
}

fn artwork_url(value: &str) -> bool {
    reqwest::Url::parse(value).is_ok_and(|url| {
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && url
                .host_str()
                .is_some_and(|host| host.ends_with(".dzcdn.net"))
    })
}

fn track(value: Track) -> Result<Suggestion> {
    ensure!(value.id > 0, "Invalid Deezer track identity");
    let mut candidate = CandidateData {
        kind: CandidateKind::Recording,
        title: value.title,
        artists: vec![Credit {
            name: value.artist.name,
            mbid: None,
        }],
        mbid: None,
        provider: "deezer".into(),
        external_id: value.id.to_string(),
        url: Some(format!("https://www.deezer.com/track/{}", value.id)),
        release_date: None,
        release_title: crate::discovery::text(&value.album.title, 255).ok(),
        duration_ms: Some(i64::from(value.duration) * 1000),
    };
    candidate.validate().map_err(anyhow::Error::msg)?;
    Ok(Suggestion {
        candidate,
        weight: 0.0,
        reasons: vec![],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, extract::Query, routing::get};
    use serde_json::json;
    use std::collections::HashMap;

    #[tokio::test]
    async fn loads_all_playlist_pages_in_provider_order() {
        let (_dir, pool) = crate::db::discovery::tests::setup().await;
        let config = crate::config::DiscoveryConfig {
            enabled: true,
            user_agent: "Shprotify tests (test@example.org)".into(),
            ..Default::default()
        };
        let provider = DiscoveryProviders::new(pool.clone(), config).unwrap();
        let app = Router::new().route("/playlist/42/tracks", get(
            |Query(query): Query<HashMap<String, String>>| async move {
                assert_eq!(query["limit"], "500");
                let (ids, next) = match query["index"].as_str() {
                    "0" => (vec![7, 9], Some("https://api.deezer.com/playlist/42/tracks?index=2")),
                    "2" => (vec![7], None),
                    _ => panic!("Unexpected offset"),
                };
                Json(json!({
                    "data": ids.iter().map(|id| json!({
                        "id": id, "title": format!("Track {id}"),
                        "artist": {"name": "Artist"},
                        "album": {"title": "Release"}, "duration": 120,
                    })).collect::<Vec<_>>(),
                    "total": 3, "next": next,
                }))
            }
        ));
        let listener =
            tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let task =
            tokio::spawn(
                async move { axum::serve(listener, app).await.unwrap() },
            );
        let result = provider
            .deezer_playlist_from(&base, 42, "Test")
            .await
            .unwrap();
        let ids = result
            .items
            .iter()
            .map(|item| item.candidate.external_id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["7", "9", "7"]);
        task.abort();
        pool.close().await;
    }
}
