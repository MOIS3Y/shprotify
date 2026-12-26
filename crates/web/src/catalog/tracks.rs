//! Track grids, tables, and actions shared across catalog and personal views.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{AudioLines, BadgeCheck, Heart, TriangleAlert};
use dioxus_primitives::tooltip::{Tooltip, TooltipContent, TooltipTrigger};
use shprotify_core::{CatalogSort, EntityKind, Recording};

use super::browse::{
    BrowsePagination, CatalogSourceTabs, CompactSort, SortHeader,
    TRACK_COLUMNS, TRACK_STATUS, track_sort_columns,
};
use super::{
    BrowseQuery, CatalogCard, Cover, LayoutPicker, LayoutSection,
    artwork_release, credits, duration, query_view, use_catalog,
};
use crate::audio_details::quality_badge;
use crate::controls::{
    button::{Button, ButtonVariant},
    card::CardDescription,
    empty_state::EmptyState,
};
use crate::favorites::{FavoriteButton, use_page_favorites};
use crate::metadata::can_edit;
use crate::player::{PlayActions, Player, PlaylistPosition, TrackMoreActions};
use crate::{
    Route,
    playlists::{AddToPlaylist, PickerTrack, PlaylistRows},
    session::AppState,
};

/// Browse the library's recordings with server-side sorting and paging.
#[component]
pub(crate) fn TracksPage(browse: BrowseQuery) -> Element {
    let app: AppState = use_context();
    let show_status = !browse.external && can_edit(app);
    let grid = LayoutSection::Tracks.is_grid();
    let browse = browse.validated(
        CatalogSort::Title,
        track_sort_columns(show_status).map(|(key, _, _)| key),
    );
    let mut read_browse = use_reactive!(|browse| browse);
    let query = use_catalog(move |connection, limit| {
        let browse = read_browse();
        async move {
            connection
                .sorted_recordings(
                    limit,
                    browse.offset(limit),
                    browse.source(),
                    browse.sort.unwrap_or(CatalogSort::Title),
                    browse.descending,
                )
                .await
        }
    });
    use_page_favorites(query, |recording| recording.id);

    rsx! {
        section { class: "tracks-page",
            header { class: "catalog-toolbar",
                h1 { {tr("nav-tracks")} }
                LayoutPicker { section: LayoutSection::Tracks }
            }
            CatalogSourceTabs { browse }
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    EmptyState {
                    title: if browse.page.is_some() { {tr("library-tracks-page-empty")} } else { {tr("library-no-tracks-yet")} },
                    icon: rsx! { AudioLines { size: "1.25rem" } },
                    if !browse.page.is_some() {
                        p { if browse.external {
                            {tr("library-scan-hint")}
                        } else {
                            {tr("library-import-hint")}
                        } }
                    }
                }
                } else if grid {
                    {recording_grid(&page.items, show_status)}
                } else {
                    {render_recordings(
                        page.items.iter().map(|r| (r.id, r)),
                        tr("nav-tracks"), None, Some(browse), true, None,
                    )}
                }
                BrowsePagination { browse, limit: page.limit, total: page.total }
            })}
        }
    }
}

/// Render track cards with shared playback and favorites actions.
pub(crate) fn recording_grid(
    tracks: &[Recording],
    show_status: bool,
) -> Element {
    recording_cards(
        tracks.iter().map(|track| (track.id, track)),
        show_status,
        None,
    )
}

/// Key cards by occurrence so repeated playlist entries remain independent.
fn recording_cards<'a>(
    tracks: impl Iterator<Item = (i64, &'a Recording)>,
    show_status: bool,
    playlist: Option<PlaylistRows>,
) -> Element {
    let current_id = consume_context::<Player>().current_recording();
    rsx! {
        div { class: "release-grid track-grid",
            for (position, track) in tracks {
                TrackCard {
                    key: "{position}", track: track.clone(),
                    current: playlist.is_none() && current_id == Some(track.id),
                    show_status,
                    playlist: playlist.map(|list| list.at(position)),
                    remove: playlist.and_then(|list| list.remove),
                }
            }
        }
    }
}

/// Show playback controls for one recording or a specific playlist entry.
#[component]
fn TrackCard(
    track: Recording,
    current: bool,
    show_status: bool,
    playlist: Option<PlaylistPosition>,
    remove: Option<EventHandler<PlaylistPosition>>,
) -> Element {
    let id = track.id;
    let release_id = track
        .release
        .as_ref()
        .filter(|_| playlist.is_none())
        .map(|release| release.id);
    let release_artwork_id =
        track.artwork_url.as_deref().and_then(artwork_release);
    rsx! {
        CatalogCard {
            title: track.title.clone(), route: Route::RecordingDetail { id }, current,
            artwork: rsx! {
                Cover {
                    kind: EntityKind::Recording, id, release_artwork_id,
                    available: track.artwork_url.is_some(),
                }
            },
            actions: rsx! {
                div { class: "catalog-card-actions",
                    PlayActions { recording_id: Some(id), release_id, available: track.has_audio, current, card: true, playlist }
                    if remove.is_none() {
                        AddToPlaylist { track: track.has_audio.then(|| PickerTrack::from(&track)) }
                    }
                }
            },
            CardDescription { {credits(&track.artists)} }
            if let Some(release) = track.release.as_ref() {
                p { class: "track-card-release muted",
                    Link { to: Route::ReleaseDetail { id: release.id }, title: "{release.title}", "{release.title}" }
                }
            }
            div { class: "track-card-details",
                div { class: "track-card-specs",
                    if let Some(length) = duration(track.duration_ms) {
                        span { class: "muted", "{length}" }
                    }
                    {quality_badge(&track.files)}
                    if show_status && track.confirmed { {confirmed_icon()} }
                    if !track.has_audio {
                        span { class: "track-availability-note muted", {tr("library-audio-unavailable")} }
                    }
                }
                FavoriteButton { id, load: false, disabled: !track.has_audio }
                if let (Some(remove), Some(entry)) = (remove, playlist) {
                    TrackMoreActions {
                        track: track.has_audio.then(|| PickerTrack::from(&track)),
                        on_remove: move |_| remove.call(entry),
                    }
                }
            }
        }
    }
}

/// Render recordings with the shared playback and favorites controls.
pub(crate) fn recording_table(
    recordings: &[Recording],
    label: &str,
    show_release: bool,
) -> Element {
    render_recordings(
        recordings.iter().map(|recording| (recording.id, recording)),
        label,
        None,
        None,
        show_release,
        None,
    )
}

/// Preserve playlist occurrence positions in either layout.
///
/// Each key is a position in the supplied playlist ID and version. Two
/// entries for the same recording must remain independently playable.
pub(crate) fn playlist_recordings<'a>(
    recordings: impl Iterator<Item = (i64, &'a Recording)>,
    playlist: PlaylistRows,
    grid: bool,
) -> Element {
    if grid {
        recording_cards(recordings, false, Some(playlist))
    } else {
        render_recordings(
            recordings,
            tr("library-playlist-tracks"),
            Some(playlist),
            None,
            true,
            None,
        )
    }
}

/// Render the favorites table using the common recording rows.
pub(crate) fn favorite_recording_table(
    recordings: &[Recording],
    browse: crate::favorites::FavoriteBrowse,
) -> Element {
    render_recordings(
        recordings.iter().map(|recording| (recording.id, recording)),
        tr("nav-favorites"),
        None,
        None,
        true,
        Some(browse),
    )
}

/// Share rows across the library, favorites, playlists, and embedded lists.
/// Only library and favorite routes supply sortable column headers.
fn render_recordings<'a>(
    recordings: impl Iterator<Item = (i64, &'a Recording)>,
    label: &str,
    playlist: Option<PlaylistRows>,
    browse: Option<BrowseQuery>,
    show_release: bool,
    favorites: Option<crate::favorites::FavoriteBrowse>,
) -> Element {
    let app: AppState = consume_context();
    let show_status =
        browse.is_some_and(|query| !query.external) && can_edit(app);
    let player: Player = consume_context();
    let current_id = player.current_recording();
    rsx! {
        div { class: "table-frame",
            if let Some(browse) = browse {
                CompactSort {
                    browse,
                    options: track_sort_columns(show_status)
                        .map(|(field, label, _)| (field, tr(label))).collect::<Vec<_>>(),
                }
            }
            table {
                class: if browse.is_some() { "catalog-table tracks-table library-tracks-table" }
                    else { "catalog-table tracks-table" },
                aria_label: label,
                thead { tr {
                    if browse.is_some() {
                        for &(field, label, class) in TRACK_COLUMNS {
                            SortHeader { label: tr(label), field, browse, class }
                        }
                    } else if let Some(browse) = favorites {
                        for (sort, label, class) in [
                            (shprotify_core::FavoriteSort::Title, tr("library-title"), ""),
                            (shprotify_core::FavoriteSort::Artist, tr("library-artist"), "track-artist-cell"),
                            (shprotify_core::FavoriteSort::Release, tr("library-release"), "track-release-cell"),
                        ] {
                            crate::favorites::FavoriteSortHeader { browse, sort, label, class }
                        }
                        th { scope: "col", class: "table-number track-duration-cell", {tr("library-duration")} }
                    } else {
                        th { scope: "col", {tr("library-title")} }
                        th { scope: "col", class: "track-artist-cell", {tr("library-artist")} }
                        if show_release {
                            th { scope: "col", class: "track-release-cell", {tr("library-release")} }
                        }
                        th { scope: "col", class: "table-number track-duration-cell", {tr("library-duration")} }
                    }
                    th { scope: "col", class: "track-quality-cell", {tr("library-quality")} }
                    if show_status {
                        SortHeader {
                            label: tr(TRACK_STATUS.1), field: TRACK_STATUS.0,
                            class: TRACK_STATUS.2, browse,
                        }
                    }
                    th { scope: "col", class: "track-controls-cell",
                        {tr("library-playback")}
                    }
                } }
                tbody {
                    for (key, recording) in recordings {
                        {recording_table_row(key, recording, current_id, playlist, show_release, browse.is_some(), show_status)}
                    }
                }
            }
        }
    }
}

/// Mark confirmed metadata in both full and compact track layouts.
pub(super) fn confirmed_icon() -> Element {
    rsx! {
        span { class: "track-confirmed", role: "img",
            aria_label: tr("library-confirmed"), title: tr("library-confirmed"),
            BadgeCheck { size: "1.1em" }
        }
    }
}

/// Use the row key as the position for playlist actions, even for duplicates.
fn recording_table_row(
    key: i64,
    recording: &Recording,
    current_id: Option<i64>,
    playlist: Option<PlaylistRows>,
    show_release: bool,
    show_year: bool,
    show_status: bool,
) -> Element {
    let id = recording.id;
    let current = playlist.is_none() && current_id == Some(id);
    let length = duration(recording.duration_ms);
    rsx! {
        tr { key: "{key}", aria_current: current.then_some("true"),
            td {
                {recording_title_with_metadata(recording, show_status && recording.confirmed, length.as_deref())}
                if (show_release && recording.release.is_some()) || (show_year && recording.year.is_some()) {
                    div { class: "track-release-inline muted",
                        if show_release && recording.release.is_some() {
                            {recording_release(recording)}
                        }
                        if show_year && let Some(year) = recording.year {
                            span { "{year}" }
                        }
                    }
                }
            }
            td { class: "track-artist-cell", {credits(&recording.artists)} }
            if show_release {
                td { class: "track-release-cell muted", {recording_release(recording)} }
            }
            if show_year {
                td { class: "track-year-cell table-number muted",
                    {recording.year.map_or_else(|| "–".to_owned(), |year| year.to_string())}
                }
            }
            td { class: "table-number muted track-duration-cell",
                {length.as_deref().unwrap_or("–")}
            }
            td { class: "track-quality-cell", {quality_badge(&recording.files)} }
            if show_status {
                td { class: "track-status-cell",
                    if recording.confirmed { {confirmed_icon()} }
                }
            }
            td { class: "track-controls-cell",
                {recording_actions(
                    Some(recording), None, current,
                    playlist.map(|list| list.at(key)),
                    playlist.and_then(|list| list.remove),
                )}
            }
        }
    }
}

/// Link the credited release when present and show a dash otherwise.
fn recording_release(recording: &Recording) -> Element {
    if let Some(release) = &recording.release {
        rsx! {
            Link { to: Route::ReleaseDetail { id: release.id },
                "{release.title}"
            }
        }
    } else {
        rsx! { "–" }
    }
}

/// Explain an unavailable or removed track without adding a table row line.
pub(crate) fn availability_warning(label: &'static str) -> Element {
    rsx! {
        Tooltip { class: "history-tooltip-anchor track-availability",
            TooltipTrigger {
                class: "track-availability-trigger", role: "img", aria_label: label,
                TriangleAlert { size: "1rem", "aria-hidden": "true" }
            }
            TooltipContent { class: "history-tooltip history-status-tooltip",
                "{label}"
            }
        }
    }
}

/// Render the track link and the narrow layout's artist and quality labels.
pub(crate) fn recording_title(recording: &Recording) -> Element {
    recording_title_with_metadata(recording, false, None)
}

/// Include compact metadata in the title cell when separate columns collapse.
fn recording_title_with_metadata(
    recording: &Recording,
    confirmed: bool,
    length: Option<&str>,
) -> Element {
    rsx! {
        div { class: "track-title-line",
            Link { to: Route::RecordingDetail { id: recording.id },
                class: "table-title", "{recording.title}"
            }
            if !recording.has_audio {
                {availability_warning(tr("library-audio-unavailable"))}
            }
            if confirmed {
                span { class: "track-status-inline", {confirmed_icon()} }
            }
        }
        div { class: "track-artist-inline muted",
            if !recording.artists.is_empty() {
                span { {credits(&recording.artists)} }
            }
            {quality_badge(&recording.files)}
            if let Some(length) = length {
                span { class: "track-duration-inline", "{length}" }
            }
        }
    }
}

/// Render the shared actions for a recording table row.
pub(crate) fn recording_actions(
    recording: Option<&Recording>,
    release_id: Option<i64>,
    current: bool,
    playlist: Option<PlaylistPosition>,
    remove: Option<EventHandler<PlaylistPosition>>,
) -> Element {
    let id = recording.map(|r| r.id);
    let track = recording.filter(|r| r.has_audio).map(PickerTrack::from);
    let available = track.is_some();
    let on_remove = remove
        .zip(playlist)
        .map(|(remove, entry)| EventHandler::new(move |_| remove.call(entry)));
    rsx! {
        div { class: "recording-actions recording-row-actions",
            if let Some(id) = id {
                FavoriteButton { id, load: false, disabled: !available }
            } else {
                Button {
                    class: "favorite-toggle", variant: ButtonVariant::Ghost,
                    "data-size": "icon-sm", aria_label: tr("library-favorite"), disabled: true,
                    Heart { size: "1rem" }
                }
            }
            PlayActions { recording_id: id, release_id, available, current, playlist }
            if on_remove.is_none() {
                AddToPlaylist { track: track.clone() }
            }
            TrackMoreActions { track, release_id, on_remove }
        }
    }
}
