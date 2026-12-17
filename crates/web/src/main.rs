//! Launch the embedded browser client.

#[cfg(target_arch = "wasm32")]
mod about;
#[cfg(target_arch = "wasm32")]
mod admin;
#[cfg(target_arch = "wasm32")]
mod audio_details;
#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
mod catalog;
#[cfg(target_arch = "wasm32")]
mod controls;
#[cfg(target_arch = "wasm32")]
mod external_discovery;
#[cfg(target_arch = "wasm32")]
mod favorites;
#[cfg(target_arch = "wasm32")]
mod for_you;
#[cfg(target_arch = "wasm32")]
mod history;
#[cfg(target_arch = "wasm32")]
mod imports;
#[cfg(target_arch = "wasm32")]
mod insights;
#[cfg(target_arch = "wasm32")]
mod metadata;
#[cfg(any(test, target_arch = "wasm32"))]
mod pagination;
#[cfg(target_arch = "wasm32")]
mod player;
#[cfg(target_arch = "wasm32")]
mod playlists;
#[cfg(target_arch = "wasm32")]
mod search;
#[cfg(target_arch = "wasm32")]
mod session;
#[cfg(target_arch = "wasm32")]
mod shares;
#[cfg(target_arch = "wasm32")]
mod theme;
#[cfg(target_arch = "wasm32")]
mod users;

#[cfg(target_arch = "wasm32")]
use dioxus::prelude::*;
#[cfg(target_arch = "wasm32")]
use session::{AccountPage, AppState, Login, SessionActions};

#[cfg(target_arch = "wasm32")]
fn main() {
    theme::restore();
    dioxus::launch(App);
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    eprintln!("Build shprotify-web with dx bundle --web.");
}

#[cfg(target_arch = "wasm32")]
#[derive(Clone, PartialEq, Routable)]
enum Route {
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

#[cfg(target_arch = "wasm32")]
#[component]
fn App() -> Element {
    let guest = web_sys::window()
        .and_then(|window| window.location().pathname().ok())
        .is_some_and(|path| path == "/share");
    rsx! {
        document::Stylesheet {
            id: "app-palette", href: asset!("/assets/palette.css")
        }
        theme::Favicon {}
        document::Stylesheet { href: asset!("/assets/dx-components-theme.css") }
        // Source order breaks ties between global rules. Keep shared
        // table overrides last, after all feature-specific columns.
        for href in [
            asset!("/assets/main.css"),
            asset!("/assets/styles/catalog.css"),
            asset!("/assets/styles/insights.css"),
            asset!("/assets/styles/tracks.css"),
            asset!("/assets/styles/player.css"),
            asset!("/assets/styles/account.css"),
            asset!("/assets/styles/server.css"),
            asset!("/assets/styles/metadata.css"),
            asset!("/assets/styles/playlists.css"),
            asset!("/assets/styles/discovery.css"),
            asset!("/assets/styles/imports.css"),
            asset!("/assets/styles/states.css"),
            asset!("/assets/styles/review.css"),
            asset!("/assets/styles/compact-tables.css"),
        ] {
            document::Stylesheet { href }
        }
        if guest { player::guest::GuestPage {} }
        else { AccountApp {} }
    }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn AccountApp() -> Element {
    let state = use_context_provider(AppState::new);
    use_context_provider(catalog::CatalogLayouts::new);
    use_future(move || state.watch_expiry());
    let mut startup = use_resource(move || async move {
        let (connection, expired) = browser::connect().await?;
        state.update(connection, expired);
        Ok::<_, String>(())
    });
    rsx! {
        controls::toast::ToastProvider {
            if let Some(Err(error)) = startup.read().as_ref() {
                main { class: "center", role: "alert",
                    h1 { "Shprotify" }
                    p { "{error}" }
                    controls::button::Button { onclick: move |_| startup.restart(), "Try again" }
                }
            } else if state.connection.read().is_none() {
                main { class: "center", role: "status", "Connecting to Shprotify…" }
            } else {
                Router::<Route> {}
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Shell() -> Element {
    let state: AppState = use_context();
    let revision = (state.revision)();
    if (state.expired)()
        || !state
            .connection
            .read()
            .as_ref()
            .is_some_and(|c| c.account().is_some())
    {
        return rsx! { main { class: "login-page", Login {} } };
    }

    rsx! { Library { key: "{revision}" } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Library() -> Element {
    use controls::sidebar::*;
    use dioxus_icons::lucide::{
        Bookmark, ChartColumn, CloudDownload, CloudUpload, Disc3, Heart,
        History as HistoryIcon, Link2, ListMusic, Music2, Radio, Users,
    };
    let state: AppState = use_context();
    session::use_account_avatar(state);
    let Some(account) = state
        .connection
        .read()
        .as_ref()
        .and_then(|connection| connection.account().cloned())
    else {
        return rsx! {};
    };
    let route = dioxus::router::use_route::<Route>();
    let route_source = match route {
        Route::ExternalReleases { .. }
        | Route::ExternalArtists { .. }
        | Route::ExternalTracks { .. } => Some(true),
        Route::Home { .. }
        | Route::Releases { .. }
        | Route::Artists { .. }
        | Route::Tracks { .. } => Some(false),
        _ => None,
    };
    let mut last_catalog_source = use_signal(|| false);
    use_effect(use_reactive!(|route_source| {
        if let Some(external) = route_source {
            last_catalog_source.set(external);
        }
    }));
    let external = route_source.unwrap_or(*last_catalog_source.read());
    let sharing = state
        .connection
        .read()
        .as_ref()
        .is_some_and(|c| c.capabilities().sharing.enabled);
    let youtube_imports_enabled =
        state.connection.read().as_ref().is_some_and(|connection| {
            connection.capabilities().youtube_imports_enabled
        });
    let links_enabled =
        state.connection.read().as_ref().is_some_and(|connection| {
            connection.capabilities().link_imports_enabled
        });
    let uploads_enabled =
        state.connection.read().as_ref().is_some_and(|connection| {
            connection.capabilities().upload_limit_bytes.is_some()
        });
    let player = use_context_provider(|| player::Player::new(account.id));
    insights::use_achievement_notifications(player);
    favorites::provide_favorites(player);
    playlists::provide_playlist_ui(player);
    let is_admin = account.role == "admin";
    let name = account.name;
    let mut about_open = use_signal(|| false);
    let mut signing_out = use_signal(|| false);
    let mut sign_out_error = use_signal(|| None::<String>);
    let sign_out = use_callback(move |()| {
        if *signing_out.peek() || player.busy() {
            return;
        }
        signing_out.set(true);
        sign_out_error.set(None);
        spawn(async move {
            if let Err(error) = state.sign_out(player).await {
                sign_out_error.set(Some(error.to_string()));
            }
            signing_out.set(false);
        });
    });
    use_context_provider(|| SessionActions {
        sign_out,
        signing_out,
    });

    rsx! {
        div { class: "app-frame",
        SidebarProvider {
            a { class: "skip-link", href: "#content", "Skip to main content" }
            Sidebar {
                SidebarHeader {
                    SidebarBrand {
                        theme::Logo { size: 32 }
                        span { "Shprotify" }
                    }
                }
                SidebarContent {
                    nav { aria_label: "Main",
                        SidebarGroup {
                            SidebarGroupLabel { "Library" }
                            SidebarMenu {
                                SidebarLink { to: if external {
                                    Route::ExternalReleases { browse: Default::default() }
                                } else {
                                    Route::Releases { browse: Default::default() }
                                }, label: "Releases",
                                    Disc3 { size: "1rem" }
                                    span { "Releases" }
                                }
                                SidebarLink { to: if external {
                                    Route::ExternalArtists { browse: Default::default() }
                                } else {
                                    Route::Artists { browse: Default::default() }
                                }, label: "Artists",
                                    Users { size: "1rem" }
                                    span { "Artists" }
                                }
                                SidebarLink { to: if external {
                                    Route::ExternalTracks { browse: Default::default() }
                                } else {
                                    Route::Tracks { browse: Default::default() }
                                }, label: "Tracks",
                                    Music2 { size: "1rem" }
                                    span { "Tracks" }
                                }
                            }
                        }
                        SidebarGroup {
                            SidebarGroupLabel { "Collections" }
                            SidebarMenu {
                                SidebarLink { to: Route::ForYou {}, label: "For You",
                                    Radio { size: "1rem" }
                                    span { "For You" }
                                }
                                SidebarLink { to: Route::Wishlist {}, label: "Wishlist",
                                    Bookmark { size: "1rem" }
                                    span { "Wishlist" }
                                }
                                SidebarLink { to: Route::Favorites {}, label: "Favorites",
                                    Heart { size: "1rem" }
                                    span { "Favorites" }
                                }
                                SidebarLink { to: Route::Playlists {}, label: "Playlists",
                                    ListMusic { size: "1rem" }
                                    span { "Playlists" }
                                }
                                if sharing {
                                    SidebarLink { to: Route::SharedLinks {}, label: "Shared links",
                                        dioxus_icons::lucide::Share2 { size: "1rem" }
                                        span { "Shared links" }
                                    }
                                }
                            }
                        }
                        if youtube_imports_enabled || uploads_enabled || links_enabled {
                            SidebarGroup {
                                SidebarGroupLabel { "Import" }
                                SidebarMenu {
                                    if youtube_imports_enabled {
                                        SidebarLink { to: Route::YoutubeImports {}, label: "YouTube",
                                            CloudDownload { size: "1rem" }
                                            span { "YouTube" }
                                        }
                                    }
                                    if uploads_enabled {
                                        SidebarLink { to: Route::UploadFiles { candidate: None }, label: "Upload files",
                                            CloudUpload { size: "1rem" }
                                            span { "Upload files" }
                                        }
                                    }
                                    if links_enabled {
                                        SidebarLink { to: Route::DirectImports {}, label: "Direct link",
                                            Link2 { size: "1rem" }
                                            span { "Direct link" }
                                        }
                                    }
                                }
                            }
                        }
                        SidebarGroup {
                            SidebarGroupLabel { "Statistics" }
                            SidebarMenu {
                                SidebarLink { to: Route::Insights {}, label: "Insights",
                                    ChartColumn { size: "1rem" }
                                    span { "Insights" }
                                }
                                SidebarLink { to: Route::History {}, label: "History",
                                    HistoryIcon { size: "1rem" }
                                    span { "History" }
                                }
                            }
                        }
                    }
                }
                SidebarFooter {
                    nav { aria_label: "Account",
                        SidebarMenu {
                            SidebarAccount {
                                name: name.clone(),
                                is_admin,
                                disable_sign_out: signing_out() || player.busy(),
                                on_sign_out: sign_out,
                                on_about: move |_| about_open.set(true),
                            }
                        }
                    }
                }
            }
            SidebarInset { id: "content", class: "workspace", tabindex: "-1",
                header { class: "workspace-header",
                    SidebarTrigger {}
                    search::HeaderSearch {}
                    theme::ThemeToggle {}
                }
                div { class: "workspace-content",
                    if let Some(message) = sign_out_error.read().as_ref() {
                        p { class: "error", role: "alert", "Could not sign out. {message}" }
                    }
                    Outlet::<Route> {}
                }
            }
        }
        player::PlayerBar {}
        playlists::PlaylistPicker {}
        if about_open() {
            about::About { on_close: move |_| about_open.set(false) }
        }
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Home(browse: catalog::BrowseQuery) -> Element {
    rsx! { catalog::ReleaseList { browse } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn PageNotFound(segments: Vec<String>) -> Element {
    rsx! { controls::empty_state::NotFound { page: true } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Releases(browse: catalog::BrowseQuery) -> Element {
    rsx! { catalog::ReleaseList { browse } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn ExternalReleases(browse: catalog::BrowseQuery) -> Element {
    rsx! { catalog::ReleaseList { browse: browse.external() } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn ReleaseDetail(id: i64) -> Element {
    rsx! { catalog::Detail { key: "{id}", id } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Account() -> Element {
    rsx! { AccountPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Users() -> Element {
    rsx! { users::UsersPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn CreateUser() -> Element {
    rsx! { users::CreateUserPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn EditUser(id: i64) -> Element {
    rsx! { users::EditUserPage { key: "{id}", id } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Server() -> Element {
    rsx! { admin::ServerPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn ServerScans() -> Element {
    rsx! { admin::ScanHistoryPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn ServerAudioAnalysis() -> Element {
    rsx! { admin::ServerPage { audio_analysis: true } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn ServerAnalysisHistory() -> Element {
    rsx! { admin::AnalysisHistoryPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Artists(browse: catalog::BrowseQuery) -> Element {
    rsx! { catalog::ArtistList { browse } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn ExternalArtists(browse: catalog::BrowseQuery) -> Element {
    rsx! { catalog::ArtistList { browse: browse.external() } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn ArtistDetail(id: i64) -> Element {
    rsx! { catalog::ArtistInfo { key: "{id}", id } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Tracks(browse: catalog::BrowseQuery) -> Element {
    rsx! { catalog::TracksPage { browse } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn ExternalTracks(browse: catalog::BrowseQuery) -> Element {
    rsx! { catalog::TracksPage { browse: browse.external() } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Favorites() -> Element {
    rsx! { favorites::FavoritesPage { kind: shprotify_core::EntityKind::Recording } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn FavoriteArtists() -> Element {
    rsx! { favorites::FavoritesPage { kind: shprotify_core::EntityKind::Artist } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn FavoriteReleases() -> Element {
    rsx! { favorites::FavoritesPage { kind: shprotify_core::EntityKind::Release } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Insights() -> Element {
    rsx! { insights::InsightsPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Achievements() -> Element {
    rsx! { insights::InsightsPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn YearInMusic() -> Element {
    rsx! { insights::InsightsPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn History() -> Element {
    rsx! { history::HistoryPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Playlists() -> Element {
    rsx! { playlists::PlaylistsPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn SharedPlaylists() -> Element {
    rsx! { playlists::PlaylistsPage { shared: true } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn CreatePlaylist() -> Element {
    rsx! { playlists::CreatePlaylistPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn PlaylistDetail(id: i64) -> Element {
    rsx! { playlists::PlaylistPage { key: "{id}", id } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn EditPlaylist(id: i64) -> Element {
    rsx! { playlists::EditPlaylistPage { key: "{id}", id } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn RecordingDetail(id: i64) -> Element {
    rsx! { catalog::RecordingInfo { key: "{id}", id } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Search(q: String) -> Element {
    let phrase = q.trim().to_owned();
    rsx! {
        h1 { "Search" }
        if phrase.is_empty() {
            p { class: "muted", "Search for an artist, release, or track using the search bar." }
        } else {
            search::SearchResults { key: "{phrase}", phrase }
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn ForYou() -> Element {
    rsx! { for_you::ForYouPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn BeyondLibrary() -> Element {
    rsx! { for_you::ForYouPage { beyond: true } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn ListenBrainzPicks() -> Element {
    rsx! { external_discovery::ListenBrainzPicksPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn CountryCharts() -> Element {
    external_discovery::country_charts()
}

#[component]
#[cfg(target_arch = "wasm32")]
fn GenreMixes() -> Element {
    external_discovery::genre_mixes()
}

#[cfg(target_arch = "wasm32")]
#[component]
fn GenreMixDetail(id: String) -> Element {
    rsx! { external_discovery::GenreMixView { id } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn TrendingPlaylists() -> Element {
    rsx! { external_discovery::TrendingShelfView {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn TrendingPlaylist(id: String) -> Element {
    rsx! { external_discovery::TrendingPlaylistView { id } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Wishlist() -> Element {
    rsx! { external_discovery::WishlistPage {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Rediscover() -> Element {
    rsx! { for_you::MixPage { mix: player::Mix::Rediscover } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Unheard() -> Element {
    rsx! { for_you::MixPage { mix: player::Mix::Unheard } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn DailyMix() -> Element {
    rsx! { for_you::MixPage { mix: player::Mix::Daily } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn PersonalMixPage(mix: String) -> Element {
    match shprotify_core::PersonalMix::from_slug(&mix) {
        Some(mix) => {
            rsx! { for_you::MixPage { mix: player::Mix::Personal(mix) } }
        }
        None => rsx! { p { "Mix not found." } },
    }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn GenreCollections() -> Element {
    rsx! { for_you::genres::GenreIndex {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn GenreDetail(id: i64) -> Element {
    rsx! { for_you::genres::GenrePage { key: "{id}", id } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn MoodMix(mood: String) -> Element {
    if let Some(mood) = for_you::mood_by_slug(&mood) {
        rsx! { for_you::MixPage { mix: player::Mix::Mood(mood) } }
    } else {
        rsx! { for_you::ForYouPage {} }
    }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn YoutubeImports() -> Element {
    rsx! { imports::YoutubePage { history_only: false } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn ImportHistory() -> Element {
    rsx! { imports::YoutubePage { history_only: true } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn UploadFiles(candidate: Option<i64>) -> Element {
    rsx! { imports::uploads::UploadPage { candidate } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn DirectImports() -> Element {
    rsx! { imports::uploads::UploadPage { candidate: None, direct: true } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn SharedLinks() -> Element {
    rsx! {shares::SharedLinksPage {}}
}
