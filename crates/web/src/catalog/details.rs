//! Artist, release, and recording pages with their related collections.

use crate::i18n::tr;
use dioxus::{hooks::UseResourceState, prelude::*};
use dioxus_icons::lucide::{
    ChevronRight, ExternalLink, FolderSymlink, Pencil, TriangleAlert,
};
use shprotify_core::{
    EntityKind, Error, Recording, SimilarStatus, SimilarTracks,
};

use super::{
    CatalogGroup, CatalogLayout, CatalogLayouts, Cover, DetailNavigation,
    LayoutSection, Pagination, artwork_release, credits, duration, engagement,
    lists::Releases, query_view, recording_actions, recording_grid,
    recording_table, release_type, tracks::confirmed_icon, use_catalog,
};
use crate::audio_details::{
    ArtistDownload, RecordingDownload, ReleaseDownload, audio_details,
    quality_badge,
};
use crate::controls::button::{Button, ButtonVariant};
use crate::favorites::{use_favorite_ids, use_page_favorites};
use crate::metadata::{
    EditMetadata, MetadataDialog, can_edit, genre_badges, musicbrainz_url,
};
use crate::player::{PlayActions, PlayCollection, Player, TrackMoreActions};
use crate::{Route, playlists::AddToPlaylist, session::AppState};

/// Shared detail card with separate identity, playback and metadata rows.
#[component]
fn CatalogDetailCard(
    kind: EntityKind,
    id: i64,
    artwork: Element,
    identity: Element,
    actions: Element,
    metadata: Element,
    #[props(default)] description: Option<String>,
) -> Element {
    rsx! {
        header { class: "release-detail",
            div { class: "catalog-detail-main",
                {artwork}
                div { class: "catalog-detail-body",
                    div { class: "catalog-detail-copy", {identity} }
                    {actions}
                    engagement::CatalogEngagement { kind, id }
                    {metadata}
                }
            }
            if let Some(text) = description {
                CatalogDescription { text }
            }
        }
    }
}

/// Keep long descriptions below the main controls and expand on demand.
#[component]
fn CatalogDescription(text: String) -> Element {
    let mut expanded = use_signal(|| false);
    let mut overflow = use_signal(|| false);
    let mut viewport = use_signal(|| None::<web_sys::Element>);
    let measure = use_callback(move |()| {
        if !expanded()
            && let Some(element) = viewport.peek().as_ref()
        {
            overflow.set(element.scroll_height() > element.client_height());
        }
    });
    rsx! {
        div { class: "catalog-description",
            div { class: "catalog-description-viewport",
                "data-expanded": expanded().to_string(),
                onmounted: move |event| {
                    viewport.set(event.data().downcast::<web_sys::Element>().cloned());
                    measure.call(());
                },
                onresize: move |_| measure.call(()),
                p { onresize: move |_| measure.call(()), "{text}" }
            }
            if overflow() || expanded() {
                Button { variant: ButtonVariant::Link,
                    aria_expanded: expanded().to_string(),
                    onclick: move |_| expanded.toggle(),
                    if expanded() { {tr("library-read-less")} } else { {tr("library-read-more")} }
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
    let has_catalog = query
        .read()
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok())
        .is_some_and(|artist| {
            artist.release_count > 0 || artist.recording_count > 0
        });
    rsx! {
        section {
            DetailNavigation { layout: has_catalog.then_some(LayoutSection::ArtistDetail),
                Link { to: if query.read().as_ref().and_then(Option::as_ref)
                    .and_then(|result| result.as_ref().ok())
                    .is_some_and(|artist| artist.external) {
                    Route::ExternalArtists { browse: Default::default() }
                } else {
                    Route::Artists { browse: Default::default() }
                }, {tr("library-back-to-artists")} }
            }
            {query_view(query, |artist| rsx! {
                CatalogDetailCard {
                    kind: EntityKind::Artist, id, description: artist.description.clone(),
                    artwork: rsx! {
                        Cover { kind: EntityKind::Artist, id, available: artist.artwork_url.is_some() }
                    },
                    identity: rsx! {
                        h1 { "{artist.name}" }
                        p { class: "muted", {tr("nav-releases")} ": {artist.release_count} · " {tr("library-recordings")} ": {artist.recording_count}" }
                    },
                    actions: rsx! {
                        div { class: "recording-actions",
                            PlayCollection { group: CatalogGroup::Artist(id), available: artist.recording_count > 0 }
                            if artist.recording_count > 0 { ArtistDownload { id }
                                crate::shares::ShareButton {
                                    kind: shprotify_core::ShareKind::Artist,
                                    target: id, title: artist.name.clone(),
                                }
                            }
                            if !artist.external {
                                EditMetadata { kind: EntityKind::Artist, id, on_changed: move |_| query.restart() }
                            }
                        }
                    },
                    metadata: rsx! {
                        DetailMetadata { kind: EntityKind::Artist,
                            genres: artist.genres.clone(), mbid: artist.mbid.clone() }
                    },
                }
                if artist.recording_count > 0 {
                    ArtistTracks { id, recording_count: artist.recording_count }
                }
                if artist.release_count > 0 {
                    Releases { artist_id: Some(id) }
                }
            })}
        }
    }
}

/// Preview popular tracks first. Fall back to the full catalog query when
/// the preview fails or returns no recordings.
#[component]
fn ArtistTracks(id: i64, recording_count: i64) -> Element {
    let mut expanded = use_signal(|| false);
    let mut offset = use_signal(|| 0);
    let layout = use_context::<CatalogLayouts>().artist_detail;
    let query = use_catalog(move |connection, limit| {
        let expanded = expanded();
        let offset = offset();
        async move {
            if expanded {
                return connection
                    .popular_artist_recordings(id, limit, offset, false)
                    .await
                    .map(|page| (page, false));
            }
            if let Ok(page) = connection
                .popular_artist_recordings(id, limit.min(5), 0, true)
                .await
                && !page.items.is_empty()
            {
                return Ok((page, true));
            }
            connection
                .artist_recordings(id, limit, offset)
                .await
                .map(|page| (page, false))
        }
    });
    use_favorite_ids(move || {
        query
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .map(|(page, _)| page.items.iter().map(|track| track.id).collect())
            .unwrap_or_default()
    });

    query_view(query, |(page, preview)| {
        let title = if *preview {
            tr("library-popular-tracks")
        } else {
            tr("nav-tracks")
        };
        rsx! {
            section { aria_labelledby: "artist-tracks",
                h2 { id: "artist-tracks", "{title}" }
                if page.items.is_empty() {
                    p { {tr("library-no-recordings-on-this-page")} }
                } else if layout() == CatalogLayout::Grid {
                    {recording_grid(&page.items, false)}
                } else {
                    {recording_table(&page.items, title, true)}
                }
                if !*preview {
                    Pagination { offset, limit: page.limit, total: page.total }
                }
                if expanded() || (*preview && recording_count > page.items.len() as i64) {
                    div { class: "artist-tracks-toggle",
                        Button { variant: ButtonVariant::Link,
                            aria_expanded: expanded().to_string(),
                            onclick: move |_| {
                                offset.set(0);
                                expanded.toggle();
                            },
                            if expanded() { {tr("library-show-popular-tracks")} }
                            else { {tr("library-view-all-tracks")} }
                        }
                    }
                }
            }
        }
    })
}

/// Omit the metadata row when neither genres nor a MusicBrainz link exist.
#[component]
fn DetailMetadata(
    kind: EntityKind,
    genres: Vec<shprotify_core::Genre>,
    mbid: Option<String>,
) -> Element {
    let url = mbid.as_deref().and_then(|mbid| musicbrainz_url(kind, mbid));
    rsx! {
        if !genres.is_empty() || url.is_some() {
            div { class: "catalog-detail-metadata",
                {genre_badges(&genres)}
                if let Some(url) = url {
                    a { class: "recording-musicbrainz-link",
                        href: url, target: "_blank", rel: "noopener noreferrer",
                        "MusicBrainz"
                        span { aria_hidden: "true", ExternalLink { size: ".875rem" } }
                    }
                }
            }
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
            Link { to: if query.read().as_ref().and_then(Option::as_ref)
                    .and_then(|result| result.as_ref().ok())
                    .is_some_and(|release| release.external) {
                    Route::ExternalReleases { browse: Default::default() }
                } else {
                    Route::Releases { browse: Default::default() }
                }, {tr("library-back-to-releases")} }
            {query_view(query, |release| rsx! {
                CatalogDetailCard {
                    kind: EntityKind::Release, id, description: release.description.clone(),
                    artwork: rsx! {
                        Cover { kind: EntityKind::Release, id, available: release.artwork_url.is_some() }
                    },
                    identity: rsx! {
                        h1 { "{release.title}" }
                        p { class: "muted", {credits(&release.artists)} }
                        p { class: "release-format", "{release_type(&release.kind)}"
                            if let Some(year) = release.release_year { " · {year}" }
                            " · " {tr("nav-tracks")} ": {release.track_count}"
                            if let Some(length) = duration(release.duration_ms) { " · {length}" }
                        }
                    },
                    actions: rsx! {
                        div { class: "recording-actions",
                            PlayCollection { group: CatalogGroup::Release(id), available: release.track_count > 0 }
                            if release.track_count > 0 { ReleaseDownload { id }
                                crate::shares::ShareButton {
                                    kind: shprotify_core::ShareKind::Release,
                                    target: id, title: release.title.clone(),
                                }
                            }
                            if !release.external {
                                EditMetadata { kind: EntityKind::Release, id,
                                    artists: release.artists.clone(),
                                    on_changed: move |_| query.restart(),
                                }
                            }
                        }
                    },
                    metadata: rsx! {
                        DetailMetadata { kind: EntityKind::Release,
                            genres: release.genres.clone(), mbid: release.mbid.clone() }
                    },
                }
                TrackList { id }
            })}
        }
    }
}

/// Page through release occurrences in disc order, including repeated tracks.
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
                p { {tr("library-no-tracks-on-this-page")} }
            } else {
                ul { class: "catalog-list tracklist", aria_label: tr("nav-tracks"),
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

/// Keep playback tied to this release when a recording appears on several.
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
                    if !recording.has_audio {
                        span { class: "track-availability-note muted", {tr("library-audio-unavailable")} }
                    }
                }
                span { class: "muted row-meta track-entry-meta",
                    if let Some(length) = length { span { "{length}" } }
                    {quality_badge(&recording.files)}
                }
            }
            {recording_actions(Some(&recording), release_id, current, None, None)}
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
            connection.capabilities().features.audio_analysis.enabled
        });
    let editable = can_edit(app);
    let mut query = use_catalog(move |connection, _| {
        let id = id();
        async move { connection.recording(id).await }
    });
    let mut similar = use_catalog(move |connection, _| {
        let id = id();
        async move {
            if connection.capabilities().features.audio_analysis.enabled {
                connection.similar_tracks(id).await
            } else {
                Ok(SimilarTracks {
                    status: SimilarStatus::Disabled,
                    items: vec![],
                })
            }
        }
    });
    let has_similar = similar.state()() == UseResourceState::Ready
        && similar
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .is_some_and(|tracks| {
                tracks.status == SimilarStatus::Ready
                    && !tracks.items.is_empty()
            });
    let id = id();
    rsx! {
        section { class: "recording-detail",
            DetailNavigation { layout: has_similar.then_some(LayoutSection::SimilarTracks),
                Link { to: if query.read().as_ref().and_then(Option::as_ref)
                    .and_then(|result| result.as_ref().ok())
                    .is_some_and(|recording| recording.external_source.is_some()) {
                    Route::ExternalTracks { browse: Default::default() }
                } else {
                    Route::Tracks { browse: Default::default() }
                }, {tr("library-back-to-tracks")} }
            }
            {query_view(query, |recording| {
                let external = recording.external_source.is_some();
                let editable = editable && !external;
                let artwork = recording.artwork_url.as_deref();
                let release_artwork_id = artwork.and_then(artwork_release);

                rsx! {
                    CatalogDetailCard {
                        kind: EntityKind::Recording, id,
                        artwork: rsx! {
                            Cover {
                                key: "{id}-{artwork:?}",
                                kind: EntityKind::Recording, id,
                                available: artwork.is_some(),
                                release_artwork_id,
                            }
                        },
                        identity: rsx! {
                            h1 { class: "recording-heading",
                                "{recording.title}"
                                if recording.confirmed { {confirmed_icon()} }
                                if external {
                                    span { class: "recording-external-icon", role: "img",
                                        aria_label: tr("library-external-badge"), title: tr("library-external-badge"),
                                        FolderSymlink { size: "1.1em" }
                                    }
                                }
                            }
                            p { class: "muted recording-meta",
                                span { {credits(&recording.artists)} }
                                if let Some(length) = duration(recording.duration_ms) {
                                    span { aria_hidden: "true", "·" }
                                    span { "{length}" }
                                }
                            }
                            if !recording.has_audio {
                                p { class: "recording-availability",
                                    TriangleAlert { size: "1rem", "aria-hidden": "true" }
                                    {tr("library-audio-unavailable")}
                                }
                            }
                            if let Some(year) = recording.first_release_year {
                                p { class: "release-format", {crate::i18n::msg!("library-first-release", "year" => year.to_string())} }
                            }
                        },
                        actions: rsx! {
                            div { class: "recording-actions recording-row-actions",
                                PlayActions {
                                    recording_id: Some(id),
                                    available: recording.has_audio,
                                    current: player.current_recording() == Some(id),
                                    show_labels: true,
                                }
                                if recording.has_audio {
                                    AddToPlaylist { track: Some(crate::playlists::PickerTrack::from(recording)) }
                                }
                                if recording.has_audio {
                                    crate::shares::ShareButton {
                                        kind: shprotify_core::ShareKind::Recording,
                                        target: id, title: recording.title.clone(),
                                    }
                                }
                                RecordingDownload {
                                    recording: id, files: recording.files.clone(),
                                    available: recording.has_audio,
                                }
                                if editable {
                                    Button {
                                        class: "track-edit-action",
                                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                                        aria_label: tr("library-edit-metadata"), title: tr("library-edit-metadata"),
                                        onclick: move |_| open_metadata.call(()),
                                        Pencil { size: "1rem" }
                                    }
                                }
                                TrackMoreActions {
                                    track: recording.has_audio.then(|| crate::playlists::PickerTrack::from(recording)),
                                    on_edit_metadata: editable.then_some(open_metadata),
                                }
                            }
                        },
                        metadata: rsx! {
                            DetailMetadata { kind: EntityKind::Recording,
                                genres: recording.genres.clone(), mbid: recording.mbid.clone() }
                        },
                    }
                    if editable {
                        MetadataDialog { kind: EntityKind::Recording, id,
                            artists: recording.artists.clone(), open: edit,
                            files: recording.files.clone(),
                            on_changed: move |_| query.restart(),
                        }
                    }
                    RecordingReleases { id }
                    if analysis_enabled {
                        SimilarRecordings { key: "{id}", query: similar }
                    }
                    {audio_details(
                        recording, editable,
                        EventHandler::new(move |_| { query.restart(); similar.restart(); }),
                    )}
                }
            })}
        }
    }
}

/// Load favorite states only for the visible part of the similarity results.
#[component]
fn SimilarRecordings(
    query: Resource<Option<Result<SimilarTracks, Error>>>,
) -> Element {
    const INITIAL_TRACKS: usize = 12;
    let mut expanded = use_signal(|| false);
    let grid = LayoutSection::SimilarTracks.is_grid();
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
            h2 { id: "similar-tracks", {tr("library-similar-tracks")} }
            {query_view(query, |tracks| match tracks.status {
                SimilarStatus::Unanalyzed => rsx! {
                    p { class: "muted", {tr("library-pending-analysis")} }
                },
                SimilarStatus::Ready if !tracks.items.is_empty() => {
                    let shown = if expanded() {
                        tracks.items.len()
                    } else {
                        INITIAL_TRACKS.min(tracks.items.len())
                    };
                    rsx! {
                        div { id: "similar-track-results",
                            if grid {
                                {recording_grid(&tracks.items[..shown], false)}
                            } else {
                                {recording_table(&tracks.items[..shown], tr("library-similar-tracks"), true)}
                            }
                        }
                        if tracks.items.len() > INITIAL_TRACKS {
                            Button {
                                class: "similar-tracks-toggle", variant: ButtonVariant::Outline,
                                aria_expanded: expanded(), aria_controls: "similar-track-results",
                                onclick: move |_| expanded.toggle(),
                                if expanded() { {tr("library-show-less")} } else { {tr("library-show-more")} }
                            }
                        }
                    }
                },
                _ => rsx! { p { class: "muted", {tr("library-no-similar-tracks-available")} } },
            })}
        }
    }
}

/// Page independently through the releases that contain this recording.
#[component]
fn RecordingReleases(id: i64) -> Element {
    let offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let offset = offset();
        async move { connection.recording_releases(id, limit, offset).await }
    });
    rsx! {
        section { aria_labelledby: "recording-releases",
            h2 { id: "recording-releases", {tr("library-appears-on")} }
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    p { class: "muted", {tr("library-this-recording-is-not-part-of")} }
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
