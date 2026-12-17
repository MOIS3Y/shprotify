//! Account startup and the workspace shared by authenticated routes.

use dioxus::prelude::*;
use shprotify_core::Capabilities;

use crate::{
    Route, about, browser, catalog, controls, favorites, insights, player,
    playlists, search,
    session::{self, AppState, Login, SessionActions},
    theme,
};

/// Restore the session before resolving a route, including direct links.
#[component]
pub(crate) fn AccountApp() -> Element {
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

/// Remount the library on session changes so player state and pending
/// requests cannot leak between accounts.
#[component]
pub(crate) fn Shell() -> Element {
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

/// Keep the player and collection providers alive across page changes.
#[component]
fn Library() -> Element {
    use controls::sidebar::*;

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
    let external = use_external_catalog();
    let navigation = state.connection.read().as_ref().map(|connection| {
        main_navigation(external, connection.capabilities())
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
                        {navigation}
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

/// Remember the last catalog source while visiting a detail or settings page.
fn use_external_catalog() -> bool {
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
    route_source.unwrap_or(*last_catalog_source.read())
}

/// Expose import and sharing links supported by this server.
fn main_navigation(external: bool, capabilities: &Capabilities) -> Element {
    use controls::sidebar::*;
    use dioxus_icons::lucide::{
        Bookmark, ChartColumn, CloudDownload, CloudUpload, Disc3, Heart,
        History as HistoryIcon, Link2, ListMusic, Music2, Radio, Users,
    };

    let sharing = capabilities.sharing.enabled;
    let youtube_imports_enabled = capabilities.youtube_imports_enabled;
    let uploads_enabled = capabilities.upload_limit_bytes.is_some();
    let links_enabled = capabilities.link_imports_enabled;
    rsx! {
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
}
