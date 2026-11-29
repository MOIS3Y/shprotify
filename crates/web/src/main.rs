//! Launch the embedded browser client.

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
mod catalog;
#[cfg(target_arch = "wasm32")]
mod controls;
#[cfg(any(test, target_arch = "wasm32"))]
mod pagination;
#[cfg(target_arch = "wasm32")]
mod player;
#[cfg(target_arch = "wasm32")]
mod search;
#[cfg(target_arch = "wasm32")]
mod session;

#[cfg(target_arch = "wasm32")]
use dioxus::prelude::*;
#[cfg(target_arch = "wasm32")]
use session::{AccountPage, AppState, Login};

#[cfg(target_arch = "wasm32")]
fn main() {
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
    #[route("/")]
    Home {},
    #[route("/releases")]
    Releases {},
    #[route("/releases/:id")]
    ReleaseDetail { id: i64 },
    #[route("/artists")]
    Artists {},
    #[route("/artists/:id")]
    ArtistDetail { id: i64 },
    #[route("/recordings/:id")]
    RecordingDetail { id: i64 },
    #[route("/search?:q")]
    Search { q: String },
    #[route("/account")]
    Account {},
}

#[cfg(target_arch = "wasm32")]
#[component]
fn App() -> Element {
    let state = use_context_provider(AppState::new);
    use_context_provider(catalog::CatalogLayouts::new);
    use_future(move || state.watch_expiry());
    let mut startup = use_resource(move || async move {
        let (connection, expired) = browser::connect().await?;
        state.update(connection, expired);
        Ok::<_, String>(())
    });
    rsx! {
        document::Stylesheet { href: asset!("/assets/dx-components-theme.css") }
        document::Stylesheet { href: asset!("/assets/main.css") }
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
            .is_some_and(|c| c.can_browse())
    {
        return rsx! { main { class: "center", Login {} } };
    }

    rsx! { Library { key: "{revision}" } }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Library() -> Element {
    use controls::sidebar::*;
    use dioxus_icons::lucide::{Disc3, Search as SearchIcon, Users};
    let state: AppState = use_context();
    let account = state
        .connection
        .read()
        .as_ref()
        .and_then(|connection| connection.account().cloned());
    use_context_provider(|| {
        player::Player::new(account.as_ref().map(|account| account.id))
    });
    let name = account.map(|account| account.name);

    let initial = name
        .as_deref()
        .and_then(|name| name.chars().next())
        .unwrap_or('?')
        .to_ascii_uppercase();

    rsx! {
        div { class: "app-frame",
        SidebarLayout {
            a { class: "skip-link", href: "#content", "Skip to main content" }
            Sidebar {
                SidebarHeader {
                    Link { class: "sidebar-brand", to: Route::Home {},
                        img { src: asset!("/assets/logo.svg"), alt: "", width: "32", height: "32" }
                        span { "Shprotify" }
                    }
                }
                SidebarContent {
                    nav { aria_label: "Library",
                        SidebarGroup {
                            SidebarGroupLabel { "Library" }
                            SidebarMenu {
                                SidebarLink { to: Route::Releases {},
                                    Disc3 { size: "1rem" }
                                    span { "Releases" }
                                }
                                SidebarLink { to: Route::Artists {},
                                    Users { size: "1rem" }
                                    span { "Artists" }
                                }
                                SidebarLink { to: Route::Search { q: String::new() },
                                    SearchIcon { size: "1rem" }
                                    span { "Search" }
                                }
                            }
                        }
                    }
                }
                SidebarFooter {
                    nav { aria_label: "Account",
                        SidebarMenu {
                            SidebarLink { to: Route::Account {}, large: true,
                                if let Some(name) = &name {
                                    span { class: "sidebar-avatar", aria_hidden: "true",
                                        "{initial}"
                                    }
                                    span { class: "sidebar-account",
                                        strong { "{name}" }
                                        small { "Account" }
                                    }
                                } else {
                                    span { class: "sidebar-account", strong { "Sign in" } }
                                }
                            }
                        }
                    }
                }
            }
            SidebarInset { id: "content", class: "workspace", tabindex: "-1",
                div { class: "workspace-content", Outlet::<Route> {} }
            }
        }
        if name.is_some() { player::PlayerBar {} }
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Home() -> Element {
    rsx! { catalog::ReleaseList {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn Releases() -> Element {
    rsx! { catalog::ReleaseList {} }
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
fn Artists() -> Element {
    rsx! { catalog::ArtistList {} }
}

#[cfg(target_arch = "wasm32")]
#[component]
fn ArtistDetail(id: i64) -> Element {
    rsx! { catalog::ArtistInfo { key: "{id}", id } }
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
        search::SearchForm { key: "{q}", query: q }
        if !phrase.is_empty() {
            search::SearchResults { key: "{phrase}", phrase }
        }
    }
}
