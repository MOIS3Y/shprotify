//! Catalog views, paginated queries and authenticated artwork.

use std::future::Future;

use dioxus::{hooks::UseResourceState, prelude::*};
use dioxus_icons::lucide::{
    AudioLines, ChevronRight, Disc3, ExternalLink, LayoutGrid, Pencil, Table2,
    UserRound,
};
use shprotify_core::{
    ArtistSummary, Connection, EntityKind, Error, Recording, Release,
};

use crate::{
    Route,
    audio_details::{audio_details, quality_badge},
    browser::ImageUrl,
    controls::{
        button::{Button, ButtonVariant},
        card::{Card, CardDescription, CardHeader, CardTitle},
        pagination as styled_pagination,
        skeleton::Skeleton,
    },
    favorites::{FavoriteButton, use_favorite_ids, use_page_favorites},
    metadata::{EditMetadata, MetadataDialog, can_edit, musicbrainz_url},
    player::{
        PlayActions, PlayRelease, Player, PlaylistPosition, TrackMoreActions,
    },
    playlists::AddToPlaylist,
    session::AppState,
};

const PAGE_SIZE: i64 = 24;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum CatalogLayout {
    #[default]
    Grid,
    Table,
}

/// Layout preferences shared across routes for the current browser origin.
#[derive(Clone, Copy)]
pub(crate) struct CatalogLayouts {
    releases: Signal<CatalogLayout>,
    artists: Signal<CatalogLayout>,
}

impl CatalogLayouts {
    /// Restore saved layouts, defaulting to grids for a fresh browser.
    pub(crate) fn new() -> Self {
        Self {
            releases: Signal::new(LayoutSection::Releases.load()),
            artists: Signal::new(LayoutSection::Artists.load()),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum LayoutSection {
    Releases,
    Artists,
}

impl LayoutSection {
    fn storage_key(self) -> &'static str {
        match self {
            Self::Releases => "shprotify.layout.releases",
            Self::Artists => "shprotify.layout.artists",
        }
    }

    fn load(self) -> CatalogLayout {
        let saved = layout_storage()
            .and_then(|storage| storage.get_item(self.storage_key()).ok())
            .flatten();
        match saved.as_deref() {
            Some("table") => CatalogLayout::Table,
            _ => CatalogLayout::default(),
        }
    }

    fn save(self, layout: CatalogLayout) {
        if let Some(storage) = layout_storage() {
            let value = match layout {
                CatalogLayout::Grid => "grid",
                CatalogLayout::Table => "table",
            };
            let _ = storage.set_item(self.storage_key(), value);
        }
    }
}

fn layout_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

#[component]
fn LayoutPicker(section: LayoutSection) -> Element {
    let layouts: CatalogLayouts = use_context();
    let mut layout = match section {
        LayoutSection::Releases => layouts.releases,
        LayoutSection::Artists => layouts.artists,
    };
    let grid = layout() == CatalogLayout::Grid;
    let mut select = move |value| {
        layout.set(value);
        section.save(value);
    };
    rsx! {
        div { class: "catalog-layout", role: "group", aria_label: "Catalog layout",
            Button {
                variant: if grid { ButtonVariant::Primary } else { ButtonVariant::Outline },
                aria_pressed: grid,
                onclick: move |_| select(CatalogLayout::Grid),
                LayoutGrid { size: "1rem" }
                "Grid"
            }
            Button {
                variant: if grid { ButtonVariant::Outline } else { ButtonVariant::Primary },
                aria_pressed: !grid,
                onclick: move |_| select(CatalogLayout::Table),
                Table2 { size: "1rem" }
                "Table"
            }
        }
    }
}

/// Browse paginated releases in a grid or a table.
#[component]
pub(crate) fn ReleaseList() -> Element {
    rsx! { Releases { artist_id: None } }
}

#[component]
fn Releases(artist_id: Option<i64>) -> Element {
    let offset = use_signal(|| 0);
    let layout = use_context::<CatalogLayouts>().releases;
    let query = use_catalog(move |connection, limit| {
        let offset = offset();
        async move {
            match artist_id {
                Some(id) => {
                    connection.artist_releases(id, limit, offset).await
                }
                None => connection.releases(limit, offset).await,
            }
        }
    });

    rsx! {
        section {
            header { class: "catalog-toolbar",
                if artist_id.is_some() {
                    h2 { "Releases" }
                } else {
                    h1 { "Releases" }
                }
                LayoutPicker { section: LayoutSection::Releases }
            }
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    p { "No releases on this page." }
                } else if layout() == CatalogLayout::Table {
                    ReleaseTable { releases: page.items.clone() }
                } else {
                    div { class: "release-grid",
                        for release in &page.items {
                            ReleaseCard { key: "{release.id}", release: release.clone() }
                        }
                    }
                }
                Pagination { offset, limit: page.limit, total: page.total }
            })}
        }
    }
}

#[component]
fn ReleaseTable(releases: Vec<Release>) -> Element {
    rsx! {
        div { class: "table-frame", tabindex: "0", role: "region", aria_label: "Releases table",
            table { class: "catalog-table", aria_label: "Releases",
                thead {
                    tr {
                        th { scope: "col", "Title" }
                        th { scope: "col", "Artist" }
                        th { scope: "col", "Type" }
                        th { scope: "col", class: "table-number", "Tracks" }
                        th { scope: "col", class: "table-number", "Duration" }
                    }
                }
                tbody {
                    for release in &releases {
                        tr { key: "{release.id}",
                            td {
                                Link { class: "table-title", to: Route::ReleaseDetail { id: release.id },
                                    div { class: "table-artwork",
                                        Cover {
                                            kind: EntityKind::Release,
                                            id: release.id,
                                            available: release.artwork_url.is_some(),
                                        }
                                    }
                                    span { "{release.title}" }
                                }
                            }
                            td { {credits(&release.artists)} }
                            td { "{release_type(&release.kind)}" }
                            td { class: "table-number", "{release.track_count}" }
                            td { class: "table-number",
                                {duration(release.duration_ms).unwrap_or_else(|| "–".into())}
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ReleaseCard(release: Release) -> Element {
    let names = release
        .artists
        .iter()
        .map(|artist| artist.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    rsx! {
        Link {
            to: Route::ReleaseDetail { id: release.id },
            class: "release-card",
            Card {
                Cover {
                    kind: EntityKind::Release, id: release.id,
                    available: release.artwork_url.is_some(),
                }
                CardHeader {
                    CardTitle { "{release.title}" }
                    CardDescription {
                        if names.is_empty() { "Unknown artist" } else { "{names}" }
                    }
                    span { class: "release-format", "{release_type(&release.kind)} · {release.track_count} tracks" }
                }
            }
        }
    }
}

/// Browse paginated artists with release and recording counts.
#[component]
pub(crate) fn ArtistList() -> Element {
    let offset = use_signal(|| 0);
    let layout = use_context::<CatalogLayouts>().artists;
    let query = use_catalog(move |connection, limit| {
        let offset = offset();
        async move { connection.artists(limit, offset).await }
    });
    rsx! {
        section {
            header { class: "catalog-toolbar",
                h1 { "Artists" }
                LayoutPicker { section: LayoutSection::Artists }
            }
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    p { "No artists on this page." }
                } else if layout() == CatalogLayout::Table {
                    ArtistTable { artists: page.items.clone() }
                } else {
                    div { class: "artist-grid",
                        for artist in &page.items {
                            ArtistCard { key: "{artist.id}", artist: artist.clone() }
                        }
                    }
                }
                Pagination { offset, limit: page.limit, total: page.total }
            })}
        }
    }
}

#[component]
fn ArtistCard(artist: ArtistSummary) -> Element {
    rsx! {
        Link { class: "release-card artist-card", to: Route::ArtistDetail { id: artist.id },
            Card {
                div { class: "artist-portrait",
                    Cover {
                        kind: EntityKind::Artist, id: artist.id,
                        available: artist.artwork_url.is_some(),
                    }
                }
                CardHeader {
                    CardTitle { "{artist.name}" }
                    CardDescription {
                        span { "Releases:\u{00a0}{artist.release_count}" }
                        span { "Recordings:\u{00a0}{artist.recording_count}" }
                    }
                }
            }
        }
    }
}

#[component]
fn ArtistTable(artists: Vec<ArtistSummary>) -> Element {
    rsx! {
        div { class: "table-frame", tabindex: "0", role: "region", aria_label: "Artists table",
            table { class: "catalog-table artist-table", aria_label: "Artists",
                thead {
                    tr {
                        th { scope: "col", "Name" }
                        th { scope: "col", class: "table-number", "Releases" }
                        th { scope: "col", class: "table-number", "Recordings" }
                    }
                }
                tbody {
                    for artist in &artists {
                        tr { key: "{artist.id}",
                            td {
                                Link { class: "table-title", to: Route::ArtistDetail { id: artist.id },
                                    div { class: "table-artwork artist-portrait",
                                        Cover {
                                            kind: EntityKind::Artist, id: artist.id,
                                            available: artist.artwork_url.is_some(),
                                        }
                                    }
                                    span { "{artist.name}" }
                                }
                            }
                            td { class: "table-number", "{artist.release_count}" }
                            td { class: "table-number", "{artist.recording_count}" }
                        }
                    }
                }
            }
        }
    }
}

/// Show an artist and the releases and recordings that credit them.
#[component]
pub(crate) fn ArtistInfo(id: i64) -> Element {
    let mut query = use_catalog(move |connection, _| async move {
        connection.artist(id).await
    });
    rsx! {
        section {
            Link { to: Route::Artists {}, "Back to artists" }
            {query_view(query, |artist| rsx! {
                div { class: "release-detail",
                    Cover {
                        kind: EntityKind::Artist, id,
                        available: artist.artwork_url.is_some(),
                    }
                    div {
                        h1 { "{artist.name}" }
                        p { class: "muted",
                            "Releases: {artist.release_count} · Recordings: {artist.recording_count}"
                        }
                        EditMetadata { kind: EntityKind::Artist, id, on_changed: move |_| query.restart() }
                    }
                }
                if artist.release_count > 0 {
                    Releases { artist_id: Some(id) }
                }
                if artist.recording_count > 0 {
                    h2 { "Recordings" }
                    ArtistRecordings { id }
                }
            })}
        }
    }
}

#[component]
fn ArtistRecordings(id: i64) -> Element {
    let offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let offset = offset();
        async move { connection.artist_recordings(id, limit, offset).await }
    });
    use_page_favorites(query, |recording| recording.id);
    query_view(query, |page| {
        rsx! {
            if page.items.is_empty() {
                p { "No recordings on this page." }
            } else {
                ul { class: "catalog-list artist-recordings", aria_label: "Recordings",
                    for recording in &page.items {
                        TrackRow { key: "{recording.id}", recording: recording.clone() }
                    }
                }
            }
            Pagination { offset, limit: page.limit, total: page.total }
        }
    })
}

/// Browse the library's recordings by title.
#[component]
pub(crate) fn TracksPage() -> Element {
    let offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let start = offset();
        async move { connection.recordings(limit, start).await }
    });
    use_page_favorites(query, |recording| recording.id);

    rsx! {
        section { class: "tracks-page",
            header { class: "catalog-toolbar", h1 { "Tracks" } }
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    p { "No tracks found." }
                } else {
                    {recording_table(&page.items, "Tracks")}
                    Pagination { offset, limit: page.limit, total: page.total }
                }
            })}
        }
    }
}

/// Render recordings with the shared playback and favorites controls.
pub(crate) fn recording_table(
    recordings: &[Recording],
    label: &str,
) -> Element {
    recording_rows(
        recordings.iter().map(|recording| (recording.id, recording)),
        label,
        None,
    )
}

/// Render playlist occurrences by position so repeated recordings stay distinct.
pub(crate) fn recording_rows<'a>(
    recordings: impl Iterator<Item = (i64, &'a Recording)>,
    label: &str,
    playlist: Option<(i64, i64)>,
) -> Element {
    let player: Player = consume_context();
    let current_id = player.current_recording();
    rsx! {
        div { class: "table-frame",
            table { class: "catalog-table tracks-table", aria_label: label,
                thead { tr {
                    th { scope: "col", "Title" }
                    th { scope: "col", class: "track-artist-cell", "Artist" }
                    th { scope: "col", class: "table-number", "Duration" }
                    th { scope: "col", class: "track-quality-cell", "Quality" }
                    th { scope: "col", class: "track-controls-cell",
                        "Playback"
                    }
                } }
                tbody {
                    for (key, recording) in recordings {
                        {recording_table_row(key, recording, current_id, playlist)}
                    }
                }
            }
        }
    }
}

fn recording_table_row(
    key: i64,
    recording: &Recording,
    current_id: Option<i64>,
    playlist: Option<(i64, i64)>,
) -> Element {
    let id = recording.id;
    let current = playlist.is_none() && current_id == Some(id);
    let length = duration(recording.duration_ms);
    rsx! {
        tr { key: "{key}", aria_current: current.then_some("true"),
            td { {recording_title(recording)} }
            td { class: "track-artist-cell", {credits(&recording.artists)} }
            td { class: "table-number muted",
                {length.as_deref().unwrap_or("–")}
            }
            td { class: "track-quality-cell", {quality_badge(&recording.files)} }
            td { class: "track-controls-cell",
                {recording_actions(
                    id, None, recording.has_audio, current,
                    playlist.map(|(id, version)| PlaylistPosition {
                        id, version, position: key,
                    }),
                )}
            }
        }
    }
}

/// Render the track link and the narrow layout's artist and quality labels.
pub(crate) fn recording_title(recording: &Recording) -> Element {
    rsx! {
        Link { to: Route::RecordingDetail { id: recording.id },
            class: "table-title", "{recording.title}"
        }
        div { class: "track-artist-inline muted",
            span { {credits(&recording.artists)} }
            {quality_badge(&recording.files)}
        }
    }
}

/// Render the shared actions for a recording table row.
pub(crate) fn recording_actions(
    id: i64,
    release_id: Option<i64>,
    available: bool,
    current: bool,
    playlist: Option<PlaylistPosition>,
) -> Element {
    rsx! {
        div { class: "recording-actions recording-row-actions",
            FavoriteButton { id, load: false }
            PlayActions { recording_id: id, release_id, available, current, playlist }
            AddToPlaylist { id }
            TrackMoreActions { recording_id: id, release_id, available }
        }
    }
}

/// Show a release, its credited artists, and its ordered track occurrences.
#[component]
pub(crate) fn Detail(id: i64) -> Element {
    let mut query = use_catalog(move |connection, _| async move {
        connection.release(id).await
    });
    rsx! {
        section {
            Link { to: Route::Releases {}, "Back to releases" }
            {query_view(query, |release| rsx! {
                div { class: "release-detail",
                    Cover {
                        kind: EntityKind::Release, id,
                        available: release.artwork_url.is_some(),
                    }
                    div {
                        h1 { "{release.title}" }
                        p { class: "muted", {credits(&release.artists)} }
                        p { class: "release-format", "{release_type(&release.kind)}"
                            if let Some(year) = release.release_year { " · {year}" }
                            " · Tracks: {release.track_count}"
                            if let Some(length) = duration(release.duration_ms) { " · {length}" }
                        }
                        div { class: "recording-actions",
                            PlayRelease { id, available: release.track_count > 0 }
                            EditMetadata { kind: EntityKind::Release, id,
                                artists: release.artists.clone(),
                                on_changed: move |_| query.restart(),
                            }
                        }
                    }
                }
                TrackList { id }
            })}
        }
    }
}

#[component]
fn TrackList(id: i64) -> Element {
    let offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let offset = offset();
        async move { connection.release_tracks(id, limit, offset).await }
    });
    use_page_favorites(query, |track| track.recording.id);
    query_view(query, |page| {
        rsx! {
            if page.items.is_empty() {
                p { "No tracks on this page." }
            } else {
                ul { class: "catalog-list tracklist", aria_label: "Tracks",
                    for track in &page.items {
                        TrackRow {
                            key: "{track.id}",
                            recording: track.recording.clone(),
                            release_id: id,
                            number: format!("{}.{}", track.disc_number, track.position),
                        }
                    }
                }
            }
            Pagination { offset, limit: page.limit, total: page.total }
        }
    })
}

#[component]
fn TrackRow(
    recording: Recording,
    release_id: Option<i64>,
    number: Option<String>,
) -> Element {
    let player: Player = use_context();
    let recording_id = recording.id;
    let current = player.current_recording() == Some(recording_id);
    let length = duration(recording.duration_ms);
    rsx! {
        li { class: "track-entry",
            aria_current: current.then_some("true"),
            Link {
                to: Route::RecordingDetail { id: recording_id },
                class: "catalog-row",
                if let Some(number) = number {
                    span { class: "muted track-number", "{number}" }
                }
                span { class: "track-entry-title",
                    strong { "{recording.title}" }
                    {quality_badge(&recording.files)}
                }
                span { class: "muted row-meta track-entry-meta",
                    if let Some(length) = length { span { "{length}" } }
                    {quality_badge(&recording.files)}
                }
            }
            {recording_actions(recording_id, release_id, recording.has_audio, current, None)}
        }
    }
}

/// Show recording metadata, playback actions, and related releases.
#[component]
pub(crate) fn RecordingInfo(id: ReadSignal<i64>) -> Element {
    let player: Player = use_context();
    let app: AppState = use_context();
    let mut edit = use_signal(|| false);
    let open_metadata = use_callback(move |()| edit.set(true));
    let analysis_enabled =
        app.connection.read().as_ref().is_some_and(|connection| {
            connection.capabilities().audio_analysis_enabled
        });
    let editable = can_edit(app);
    let mut query = use_catalog(move |connection, _| {
        let id = id();
        async move { connection.recording(id).await }
    });
    let id = id();
    query_view(query, |recording| {
        let artwork = recording.artwork_url.as_deref();
        let release_artwork_id = artwork
            .and_then(|url| url.strip_prefix("/api/v1/artwork/release/"))
            .and_then(|id| id.parse::<i64>().ok())
            .filter(|&id| id > 0);
        rsx! {
            section { class: "recording-detail",
                header { class: "release-detail recording-header",
                    Cover {
                        key: "{id}-{artwork:?}",
                        kind: EntityKind::Recording, id,
                        available: artwork.is_some(),
                        release_artwork_id,
                    }
                    div { class: "recording-header-copy",
                        h1 { "{recording.title}" }
                        p { class: "muted recording-meta",
                            span { {credits(&recording.artists)} }
                            if let Some(length) = duration(recording.duration_ms) {
                                span { aria_hidden: "true", "·" }
                                span { "{length}" }
                            }
                        }
                        if let Some(year) = recording.first_release_year {
                            p { class: "release-format", "First released in {year}" }
                        }
                        if !recording.genres.is_empty() {
                            p { class: "release-format", {recording.genres.join(" · ")} }
                        }
                        if let Some(url) = recording.mbid.as_deref().and_then(|mbid| musicbrainz_url(EntityKind::Recording, mbid)) {
                            a { class: "recording-musicbrainz-link",
                                href: url,
                                target: "_blank", rel: "noopener noreferrer",
                                "View on MusicBrainz"
                                span { aria_hidden: "true", ExternalLink { size: ".875rem" } }
                            }
                        }
                        div { class: "recording-actions recording-row-actions",
                            PlayActions {
                                recording_id: id,
                                available: recording.has_audio,
                                current: player.current_recording() == Some(id),
                                show_labels: true,
                                after_play: rsx! { FavoriteButton { id } },
                            }
                            AddToPlaylist { id }
                            if editable {
                                Button {
                                    class: "track-edit-action",
                                    variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                                    aria_label: "Edit metadata", title: "Edit metadata",
                                    onclick: move |_| open_metadata.call(()),
                                    Pencil { size: "1rem" }
                                }
                            }
                            TrackMoreActions {
                                recording_id: id,
                                available: recording.has_audio,
                                on_edit_metadata: editable.then_some(open_metadata),
                            }
                        }
                    }
                }
                if editable {
                    MetadataDialog { kind: EntityKind::Recording, id,
                        artists: recording.artists.clone(), open: edit,
                        on_changed: move |_| query.restart(),
                    }
                }
                RecordingReleases { id }
                if analysis_enabled {
                    SimilarRecordings { key: "{id}", id }
                }
                {audio_details(id, &recording.files, editable)}
            }
        }
    })
}

#[component]
fn SimilarRecordings(id: i64) -> Element {
    use shprotify_core::SimilarStatus;

    const INITIAL_TRACKS: usize = 12;
    let mut expanded = use_signal(|| false);
    let query = use_catalog(move |connection, _| async move {
        connection.similar_tracks(id).await
    });
    use_favorite_ids(move || {
        query
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .map(|tracks| {
                let shown = if expanded() {
                    tracks.items.len()
                } else {
                    INITIAL_TRACKS
                };
                tracks
                    .items
                    .iter()
                    .take(shown)
                    .map(|recording| recording.id)
                    .collect()
            })
            .unwrap_or_default()
    });

    rsx! {
        section { class: "similar-tracks", aria_labelledby: "similar-tracks",
            h2 { id: "similar-tracks", "Similar tracks" }
            {query_view(query, |tracks| match tracks.status {
                SimilarStatus::Unanalyzed => rsx! {
                    p { class: "muted", "This track is waiting for audio analysis." }
                },
                SimilarStatus::Ready if !tracks.items.is_empty() => {
                    let shown = if expanded() {
                        tracks.items.len()
                    } else {
                        INITIAL_TRACKS.min(tracks.items.len())
                    };
                    rsx! {
                        div { id: "similar-track-results",
                            {recording_table(&tracks.items[..shown], "Similar tracks")}
                        }
                        if tracks.items.len() > INITIAL_TRACKS {
                            Button {
                                class: "similar-tracks-toggle", variant: ButtonVariant::Outline,
                                aria_expanded: expanded(), aria_controls: "similar-track-results",
                                onclick: move |_| expanded.toggle(),
                                if expanded() { "Show less" } else { "Show more" }
                            }
                        }
                    }
                },
                _ => rsx! { p { class: "muted", "No similar tracks available." } },
            })}
        }
    }
}

#[component]
fn RecordingReleases(id: i64) -> Element {
    let offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let offset = offset();
        async move { connection.recording_releases(id, limit, offset).await }
    });
    rsx! {
        section { aria_labelledby: "recording-releases",
            h2 { id: "recording-releases", "Appears on" }
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    p { class: "muted", "This recording is not part of a release." }
                } else {
                    ul { class: "catalog-list",
                        for release in &page.items {
                            li { key: "{release.id}",
                                Link {
                                    to: Route::ReleaseDetail { id: release.id },
                                    class: "catalog-row",
                                    div { class: "table-artwork",
                                        Cover {
                                            kind: EntityKind::Release,
                                            id: release.id,
                                            available: release.artwork_url.is_some(),
                                        }
                                    }
                                    div { class: "recording-release-title",
                                        strong { "{release.title}" }
                                        span { class: "release-format", "{release_type(&release.kind)}"
                                            if let Some(year) = release.release_year { " · {year}" }
                                        }
                                    }
                                    span { class: "muted row-meta", aria_hidden: "true",
                                        ChevronRight { size: "1rem" }
                                    }
                                }
                            }
                        }
                    }
                }
                Pagination { offset, limit: page.limit, total: page.total }
            })}
        }
    }
}

/// Render a catalog cover fetched with the current session.
#[component]
pub(crate) fn Cover(
    kind: EntityKind,
    id: i64,
    available: bool,
    release_artwork_id: Option<i64>,
) -> Element {
    let state: AppState = use_context();
    let image = use_resource(move || async move {
        if !available {
            return None;
        }
        let (revision, connection) = state.snapshot()?;
        let (source, artwork_id) = release_artwork_id
            .map_or((kind, id), |id| (EntityKind::Release, id));
        let result = connection.entity_artwork(source, artwork_id).await;
        state.check(revision, result).ok().and_then(ImageUrl::new)
    });
    rsx! {
        div { class: "cover", aria_hidden: "true",
            if let Some(Some(image)) = image.read().as_ref() {
                img { src: image.as_str(), alt: "", decoding: "async" }
            } else if kind == EntityKind::Artist {
                UserRound { size: "38%" }
            } else if kind == EntityKind::Recording {
                span { class: "recording-cover-placeholder",
                    AudioLines { size: "38%" }
                }
            } else {
                Disc3 { size: "38%" }
            }
        }
    }
}

/// Render ordered, linked artist credits.
pub(crate) fn credits(artists: &[shprotify_core::Artist]) -> Element {
    if artists.is_empty() {
        return rsx! { "Unknown artist" };
    }
    rsx! {
        for (index, artist) in artists.iter().enumerate() {
            span { key: "{index}",
                if index > 0 { ", " }
                Link { to: Route::ArtistDetail { id: artist.id }, "{artist.name}" }
            }
        }
    }
}

fn release_type(kind: &str) -> &str {
    match kind {
        "album" => "Album",
        "single" => "Single",
        "ep" => "EP",
        "compilation" => "Compilation",
        _ => "Release",
    }
}

/// Format an optional duration from milliseconds as minutes and seconds.
pub(crate) fn duration(milliseconds: Option<i64>) -> Option<String> {
    let seconds = milliseconds? / 1000;
    Some(format!("{}:{:02}", seconds / 60, seconds % 60))
}

/// Move the current query offset using its effective page size.
#[component]
pub(crate) fn Pagination(
    mut offset: Signal<i64>,
    limit: i64,
    total: Option<i64>,
    #[props(default)] has_more: bool,
) -> Element {
    let limit = limit.max(1);
    let page = (offset() / limit).saturating_add(1);
    let last = total.map_or_else(
        || page.saturating_add(i64::from(has_more)),
        |total| total.saturating_sub(1).max(0) / limit + 1,
    );
    if page == 1 && last == 1 {
        return rsx! {};
    }
    rsx! {
        styled_pagination::Pagination {
            page,
            last,
            on_page: move |number: i64| offset.set((number - 1).saturating_mul(limit)),
        }
    }
}

/// Run a catalog read and pass its outcome to the current session guard.
pub(crate) fn use_catalog<T, F>(
    mut load: impl FnMut(Connection, i64) -> F + 'static,
) -> Resource<Option<Result<T, Error>>>
where
    T: 'static,
    F: Future<Output = Result<T, Error>> + 'static,
{
    let state: AppState = use_context();
    use_resource(move || {
        let request = state.snapshot().map(|(revision, connection)| {
            let maximum = connection.capabilities().pagination.maximum.max(1);
            (revision, load(connection, PAGE_SIZE.min(maximum)))
        });
        async move {
            let (revision, request) = request?;
            Some(state.check(revision, request.await))
        }
    })
}

/// Render loading and retryable error states shared by the catalog screens.
pub(crate) fn query_view<T: 'static>(
    mut query: Resource<Option<Result<T, Error>>>,
    render: impl FnOnce(&T) -> Element,
) -> Element {
    if query.state()() != UseResourceState::Ready {
        return rsx! {
            div { role: "status", aria_label: "Loading catalog", class: "loading",
                Skeleton {}
                Skeleton {}
            }
        };
    }
    match query.read().as_ref().and_then(Option::as_ref) {
        Some(Ok(data)) => render(data),
        Some(Err(error)) => {
            let message = match error {
                Error::Http(response) => response.message().map(str::to_owned),
                _ => None,
            }
            .unwrap_or_else(|| error.to_string());
            rsx! {
                p { role: "alert", class: "error", "{message}" }
                Button { onclick: move |_| query.restart(), "Try again" }
            }
        }
        None => rsx! {},
    }
}
