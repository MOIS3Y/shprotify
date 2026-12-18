//! Discovery routes and presentation shared by personal and public feeds.

mod feedback;
mod picks;
mod recommendations;
mod shared;
mod wishlist;

pub(super) use feedback::{CandidateAction, use_feedback};
pub(crate) use recommendations::{PickPreview, RadioFeedback};
pub(crate) use shared::{
    GenreMixView, TrendingPlaylistView, TrendingShelfView, genre_mixes,
};
pub(crate) use wishlist::WishlistPage;

use crate::i18n::tr;
use picks::CollectionContents;
use shared::CountryPicker;

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowLeft, ArrowRight, ChartNoAxesColumn, Compass, ListMusic,
    LoaderCircle, Music2,
};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use shprotify_core::{CandidateKind, Error, Recommendation};
use wasm_bindgen_futures::JsFuture;

use crate::catalog::{query_view, use_catalog};
use crate::controls::card::Card;
use crate::{Route, browser::write_clipboard};

/// Choose the title, artwork and actions for a discovery surface.
#[derive(Clone, Copy, PartialEq)]
enum ExternalCollection {
    Personal,
    CountryChart,
    GenreMix,
    Trending,
}

impl ExternalCollection {
    /// Share the category motif across discovery cards and headings.
    fn icon(self, size: &'static str) -> Element {
        match self {
            Self::Personal => rsx! { Compass { size } },
            Self::CountryChart => rsx! { ChartNoAxesColumn { size } },
            Self::GenreMix => rsx! { Music2 { size } },
            Self::Trending => rsx! { ListMusic { size } },
        }
    }

    /// Label the source independently of the current selection.
    fn title(self) -> &'static str {
        match self {
            Self::Personal => tr("discovery-listenbrainz-picks"),
            Self::CountryChart => tr("discovery-country-charts"),
            Self::GenreMix => tr("discovery-genre-mixes"),
            Self::Trending => tr("discovery-trending-playlists"),
        }
    }

    /// Explain where each external feed gets its recommendations.
    fn description(self) -> &'static str {
        match self {
            Self::Personal => {
                tr("discovery-discover-music-beyond-your-library-based")
            }
            Self::CountryChart => {
                tr("discovery-the-most-played-songs-by-country")
            }
            Self::GenreMix => {
                tr("discovery-explore-tracks-by-genre-with-listenbrainz")
            }
            Self::Trending => tr("discovery-editorial-playlists-from-deezer"),
        }
    }
}

/// Link to personal picks and the shared collections offered by the server.
#[component]
pub(crate) fn BeyondLibrary() -> Element {
    let query = use_catalog(move |connection, _| async move {
        connection.personal_picks().await
    });
    rsx! {
        div { class: "external-discovery",
            Card { class: "for-you-wave personal-picks",
                div { class: "for-you-wave-copy",
                    h2 { {tr("discovery-personal-picks")} }
                    p { {tr("discovery-find-music-beyond-your-library-based")} }
                    {query_view(query, |picks| rsx! {
                        if picks.providers.is_empty() {
                            p { {tr("discovery-ask-your-server-administrator-to-enable")} }
                        } else {
                            div { class: "picks-source-actions",
                                Link { to: Route::ListenBrainzPicks {}, class: "picks-source-link",
                                    "ListenBrainz"
                                    span { aria_hidden: "true", ArrowRight { size: "1rem" } }
                                }
                            }
                        }
                    })}
                }
                div { class: "for-you-wave-art", aria_hidden: "true",
                    Compass { size: "3.25rem" }
                }
            }
            section { class: "mix-shelf", aria_labelledby: "beyond-mixes",
                h2 { id: "beyond-mixes", {tr("discovery-mixes")} }
                div { class: "mix-grid",
                    for (collection, route) in [
                        (ExternalCollection::CountryChart, Route::CountryCharts {}),
                        (ExternalCollection::Trending, Route::TrendingPlaylists {}),
                        (ExternalCollection::GenreMix, Route::GenreMixes {}),
                    ] {
                        Card { class: "mix-preview",
                            div { class: "mix-preview-art", aria_hidden: "true",
                                {collection.icon("2.25rem")}
                            }
                            div { class: "mix-preview-copy",
                                h3 { {collection.title()} }
                                p { {collection.description()} }
                                Link { class: "for-you-link", to: route,
                                    {tr("discovery-view-mix")}
                                    ArrowRight { size: "1rem" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Open the signed-in listener's personalized feed.
#[component]
pub(crate) fn ListenBrainzPicksPage() -> Element {
    rsx! { CollectionPage { collection: ExternalCollection::Personal } }
}

/// Open country charts with a selectable storefront.
pub(crate) fn country_charts() -> Element {
    rsx! { CollectionPage { collection: ExternalCollection::CountryChart } }
}

/// Keep source selection outside the results so it survives refreshes.
#[component]
fn CollectionPage(collection: ExternalCollection) -> Element {
    rsx! {
        section { class: "for-you-page tracks-page",
            nav { aria_label: tr("discovery-external-recommendations"),
                Link { to: Route::BeyondLibrary {}, class: "for-you-link",
                    ArrowLeft { size: "1rem" }
                    {tr("library-beyond-your-library")}
                }
            }
            if collection == ExternalCollection::CountryChart {
                CountryPicker {}
            } else {
                CollectionContents {}
            }
        }
    }
}

/// Pair the loading indicator with a description of the current stage.
#[component]
fn PicksSpinner(label: String) -> Element {
    rsx! {
        span { class: "picks-loading", role: "status",
            span { class: "picks-spinner", aria_hidden: "true",
                LoaderCircle { size: "1rem" }
            }
            "{label}"
        }
    }
}

/// Use a generic link label for providers unknown to this client.
fn provider_label(provider: &str) -> &'static str {
    match provider {
        "listenbrainz" => "ListenBrainz",
        "apple-music" => "Apple Music",
        "deezer" => "Deezer",
        "musicbrainz" => "MusicBrainz",
        "manual" => tr("discovery-open-source"),
        _ => tr("discovery-external-source"),
    }
}

/// Restrict external candidate links to HTTP and HTTPS.
fn is_source_link(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// Link a match only when the server has registered its audio.
fn library_route(item: &Recommendation) -> Option<Route> {
    item.local_id
        .filter(|_| item.has_registered_audio)
        .and_then(|id| match item.candidate.kind {
            CandidateKind::Recording => Some(Route::RecordingDetail { id }),
            CandidateKind::Release => Some(Route::ReleaseDetail { id }),
            CandidateKind::Playlist => None,
        })
}

/// Copy a searchable artist and title string, omitting an empty credit.
fn use_copy_track(artists: &str, title: &str) -> Callback<()> {
    let toast = use_toast();
    let track_name = if artists.is_empty() {
        title.to_owned()
    } else {
        format!("{artists} — {title}")
    };
    use_callback(move |()| {
        let writing = write_clipboard(&track_name);
        spawn(async move {
            if let Some(writing) = writing
                && JsFuture::from(writing).await.is_ok()
            {
                toast.success(
                    tr("discovery-track-copied").into(),
                    ToastOptions::new(),
                );
            } else {
                toast.error(
                    tr("discovery-could-not-copy-track").into(),
                    ToastOptions::new().description(tr(
                        "discovery-select-the-artist-and-title-to",
                    )),
                );
            }
        });
    })
}

/// Prefer the server's explanation when an HTTP error includes one.
fn message(error: &Error) -> String {
    if let Error::Http(response) = error
        && let Some(message) = response.message()
    {
        return message.to_owned();
    }
    error.to_string()
}
