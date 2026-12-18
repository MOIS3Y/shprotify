//! URL patterns and their adapters to feature components.
//!
//! Keep route parameters here. The page owns its queries and rendering.
//! Key editors by resource ID so a new URL cannot reuse a previous draft.

use crate::i18n::tr;
use dioxus::prelude::*;

use crate::{
    admin, catalog, controls, external_discovery, favorites, for_you, history,
    imports, insights, player, playlists, search, session::AccountPage,
    shares, shell::Shell, users,
};

/// Routes handled by the account shell, including unknown URLs.
#[derive(Clone, PartialEq, Routable)]
pub(crate) enum Route {
    #[layout(Shell)]
    #[route("/?:..browse")]
    Home { browse: catalog::BrowseQuery },
    #[route("/releases?:..browse")]
    Releases { browse: catalog::BrowseQuery },
    #[route("/releases/:id")]
    ReleaseDetail { id: i64 },
    #[route("/artists?:..browse")]
    Artists { browse: catalog::BrowseQuery },
    #[route("/artists/:id")]
    ArtistDetail { id: i64 },
    #[route("/tracks?:..browse")]
    Tracks { browse: catalog::BrowseQuery },
    #[route("/external-library/releases?:..browse")]
    ExternalReleases { browse: catalog::BrowseQuery },
    #[route("/external-library/artists?:..browse")]
    ExternalArtists { browse: catalog::BrowseQuery },
    #[route("/external-library/tracks?:..browse")]
    ExternalTracks { browse: catalog::BrowseQuery },
    #[route("/favorites")]
    Favorites {},
    #[route("/favorites/artists")]
    FavoriteArtists {},
    #[route("/favorites/releases")]
    FavoriteReleases {},
    #[redirect("/wave", || Route::ForYou {})]
    #[route("/for-you")]
    ForYou {},
    #[route("/for-you/beyond")]
    BeyondLibrary {},
    #[route("/for-you/beyond/listenbrainz")]
    ListenBrainzPicks {},
    #[route("/for-you/beyond/charts")]
    CountryCharts {},
    #[route("/for-you/beyond/genres")]
    GenreMixes {},
    #[route("/for-you/beyond/genres/:id")]
    GenreMixDetail { id: String },
    #[route("/for-you/beyond/trending")]
    TrendingPlaylists {},
    #[route("/for-you/beyond/trending/:id")]
    TrendingPlaylist { id: String },
    #[redirect("/for-you/wishlist", || Route::Wishlist {})]
    #[route("/wishlist")]
    Wishlist {},
    #[redirect("/downloads/youtube", || Route::YoutubeImports {})]
    #[route("/import/youtube")]
    YoutubeImports {},
    #[redirect("/downloads/youtube/history", || Route::ImportHistory {})]
    #[route("/import/history")]
    ImportHistory {},
    #[route("/import/uploads?:candidate")]
    UploadFiles { candidate: Option<i64> },
    #[route("/import/links")]
    DirectImports {},
    #[route("/for-you/rediscover")]
    Rediscover {},
    #[route("/for-you/unheard")]
    Unheard {},
    #[route("/for-you/daily")]
    DailyMix {},
    #[route("/for-you/personal-mixes/:mix")]
    PersonalMixPage { mix: String },
    #[route("/for-you/genres")]
    GenreCollections {},
    #[route("/for-you/genres/:id")]
    GenreDetail { id: i64 },
    #[route("/for-you/moods/:mood")]
    MoodMix { mood: String },
    #[route("/insights")]
    Insights {},
    #[route("/insights/achievements")]
    Achievements {},
    #[route("/insights/year")]
    YearInMusic {},
    #[route("/history")]
    History {},
    #[route("/shares")]
    SharedLinks {},
    #[route("/playlists")]
    Playlists {},
    #[route("/playlists/shared")]
    SharedPlaylists {},
    #[route("/playlists/new")]
    CreatePlaylist {},
    #[route("/playlists/:id")]
    PlaylistDetail { id: i64 },
    #[route("/playlists/:id/edit")]
    EditPlaylist { id: i64 },
    #[route("/recordings/:id")]
    RecordingDetail { id: i64 },
    #[route("/search?:q")]
    Search { q: String },
    #[route("/account")]
    Account {},
    #[route("/users")]
    Users {},
    #[route("/users/new")]
    CreateUser {},
    #[route("/users/:id/edit")]
    EditUser { id: i64 },
    #[route("/server")]
    Server {},
    #[route("/server/scans")]
    ServerScans {},
    #[route("/server/audio-analysis")]
    ServerAudioAnalysis {},
    #[route("/server/audio-analysis/history")]
    ServerAnalysisHistory {},
    #[route("/:..segments")]
    PageNotFound { segments: Vec<String> },
}

#[component]
fn Home(browse: catalog::BrowseQuery) -> Element {
    rsx! { catalog::ReleaseList { browse } }
}

/// Handle unrecognized paths independently of missing catalog resources.
#[component]
fn PageNotFound(segments: Vec<String>) -> Element {
    rsx! { controls::empty_state::NotFound { page: true } }
}

#[component]
fn Releases(browse: catalog::BrowseQuery) -> Element {
    rsx! { catalog::ReleaseList { browse } }
}

#[component]
fn ExternalReleases(browse: catalog::BrowseQuery) -> Element {
    rsx! { catalog::ReleaseList { browse: browse.external() } }
}

#[component]
fn ReleaseDetail(id: i64) -> Element {
    rsx! { catalog::Detail { key: "{id}", id } }
}

#[component]
fn Account() -> Element {
    rsx! { AccountPage {} }
}

#[component]
fn Users() -> Element {
    rsx! { users::UsersPage {} }
}

#[component]
fn CreateUser() -> Element {
    rsx! { users::CreateUserPage {} }
}

#[component]
fn EditUser(id: i64) -> Element {
    rsx! { users::EditUserPage { key: "{id}", id } }
}

#[component]
fn Server() -> Element {
    rsx! { admin::ServerPage {} }
}

#[component]
fn ServerScans() -> Element {
    rsx! { admin::ScanHistoryPage {} }
}

#[component]
fn ServerAudioAnalysis() -> Element {
    rsx! { admin::ServerPage { audio_analysis: true } }
}

#[component]
fn ServerAnalysisHistory() -> Element {
    rsx! { admin::AnalysisHistoryPage {} }
}

#[component]
fn Artists(browse: catalog::BrowseQuery) -> Element {
    rsx! { catalog::ArtistList { browse } }
}

#[component]
fn ExternalArtists(browse: catalog::BrowseQuery) -> Element {
    rsx! { catalog::ArtistList { browse: browse.external() } }
}

#[component]
fn ArtistDetail(id: i64) -> Element {
    rsx! { catalog::ArtistInfo { key: "{id}", id } }
}

#[component]
fn Tracks(browse: catalog::BrowseQuery) -> Element {
    rsx! { catalog::TracksPage { browse } }
}

#[component]
fn ExternalTracks(browse: catalog::BrowseQuery) -> Element {
    rsx! { catalog::TracksPage { browse: browse.external() } }
}

#[component]
fn Favorites() -> Element {
    rsx! { favorites::FavoritesPage { kind: shprotify_core::EntityKind::Recording } }
}

#[component]
fn FavoriteArtists() -> Element {
    rsx! { favorites::FavoritesPage { kind: shprotify_core::EntityKind::Artist } }
}

#[component]
fn FavoriteReleases() -> Element {
    rsx! { favorites::FavoritesPage { kind: shprotify_core::EntityKind::Release } }
}

#[component]
fn Insights() -> Element {
    rsx! { insights::InsightsPage {} }
}

#[component]
fn Achievements() -> Element {
    rsx! { insights::InsightsPage {} }
}

#[component]
fn YearInMusic() -> Element {
    rsx! { insights::InsightsPage {} }
}

#[component]
fn History() -> Element {
    rsx! { history::HistoryPage {} }
}

#[component]
fn Playlists() -> Element {
    rsx! { playlists::PlaylistsPage {} }
}

#[component]
fn SharedPlaylists() -> Element {
    rsx! { playlists::PlaylistsPage { shared: true } }
}

#[component]
fn CreatePlaylist() -> Element {
    rsx! { playlists::CreatePlaylistPage {} }
}

#[component]
fn PlaylistDetail(id: i64) -> Element {
    rsx! { playlists::PlaylistPage { key: "{id}", id } }
}

#[component]
fn EditPlaylist(id: i64) -> Element {
    rsx! { playlists::EditPlaylistPage { key: "{id}", id } }
}

#[component]
fn RecordingDetail(id: i64) -> Element {
    rsx! { catalog::RecordingInfo { key: "{id}", id } }
}

#[component]
fn Search(q: String) -> Element {
    let phrase = q.trim().to_owned();
    rsx! {
        h1 { {tr("imports-search")} }
        if phrase.is_empty() {
            p { class: "muted", {tr("feedback-search-for-an-artist-release-or")} }
        } else {
            search::SearchResults { key: "{phrase}", phrase }
        }
    }
}

#[component]
fn ForYou() -> Element {
    rsx! { for_you::ForYouPage {} }
}

#[component]
fn BeyondLibrary() -> Element {
    rsx! { for_you::ForYouPage { beyond: true } }
}

#[component]
fn ListenBrainzPicks() -> Element {
    rsx! { external_discovery::ListenBrainzPicksPage {} }
}

#[component]
fn CountryCharts() -> Element {
    external_discovery::country_charts()
}

#[component]
fn GenreMixes() -> Element {
    external_discovery::genre_mixes()
}

#[component]
fn GenreMixDetail(id: String) -> Element {
    rsx! { external_discovery::GenreMixView { id } }
}

#[component]
fn TrendingPlaylists() -> Element {
    rsx! { external_discovery::TrendingShelfView {} }
}

#[component]
fn TrendingPlaylist(id: String) -> Element {
    rsx! { external_discovery::TrendingPlaylistView { id } }
}

#[component]
fn Wishlist() -> Element {
    rsx! { external_discovery::WishlistPage {} }
}

#[component]
fn Rediscover() -> Element {
    rsx! { for_you::MixPage { mix: player::Mix::Rediscover } }
}

#[component]
fn Unheard() -> Element {
    rsx! { for_you::MixPage { mix: player::Mix::Unheard } }
}

#[component]
fn DailyMix() -> Element {
    rsx! { for_you::MixPage { mix: player::Mix::Daily } }
}

/// Resolve the public slug before loading a personal mix.
#[component]
fn PersonalMixPage(mix: String) -> Element {
    match shprotify_core::PersonalMix::from_slug(&mix) {
        Some(mix) => {
            rsx! { for_you::MixPage { mix: player::Mix::Personal(mix) } }
        }
        None => rsx! { p { {tr("feedback-mix-not-found")} } },
    }
}

#[component]
fn GenreCollections() -> Element {
    rsx! { for_you::genres::GenreIndex {} }
}

#[component]
fn GenreDetail(id: i64) -> Element {
    rsx! { for_you::genres::GenrePage { key: "{id}", id } }
}

#[component]
fn MoodMix(mood: String) -> Element {
    if let Some(mood) = for_you::mood_by_slug(&mood) {
        rsx! { for_you::MixPage { mix: player::Mix::Mood(mood) } }
    } else {
        rsx! { for_you::ForYouPage {} }
    }
}

#[component]
fn YoutubeImports() -> Element {
    rsx! { imports::YoutubePage { history_only: false } }
}

#[component]
fn ImportHistory() -> Element {
    rsx! { imports::YoutubePage { history_only: true } }
}

#[component]
fn UploadFiles(candidate: Option<i64>) -> Element {
    rsx! { imports::uploads::UploadPage { candidate } }
}

#[component]
fn DirectImports() -> Element {
    rsx! { imports::uploads::UploadPage { candidate: None, direct: true } }
}

#[component]
fn SharedLinks() -> Element {
    rsx! { shares::SharedLinksPage {} }
}
