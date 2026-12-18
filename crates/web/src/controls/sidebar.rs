//! Responsive navigation built from the Dioxus Sidebar and Dialog slots.

use crate::i18n::tr;
use dioxus::{core::use_drop, prelude::*};
use dioxus_icons::lucide::{
    ChevronUp, Info, LogOut, PanelLeft, Server, UserRound, Users, X,
};
use dioxus_primitives::{
    dialog::{DialogContent, DialogRoot, DialogTitle},
    dioxus_attributes::attributes,
    dropdown_menu::{
        DropdownMenu, DropdownMenuContent, DropdownMenuItem,
        DropdownMenuTrigger,
    },
    merge_attributes,
};

use crate::{Route, session::AccountAvatar};

#[css_module("/src/controls/sidebar/style.css")]
struct Styles;

const MOBILE_WIDTH: f64 = 768.0;
const DESKTOP_SIDEBAR: &str = "desktop-sidebar";
const MOBILE_SIDEBAR: &str = "mobile-sidebar";

/// Keep desktop collapse independent of the temporary mobile drawer.
#[derive(Clone, Copy)]
struct SidebarState {
    mobile: Signal<bool>,
    expanded: Signal<bool>,
    drawer: Signal<bool>,
}

impl SidebarState {
    /// Dismiss mobile navigation without changing the desktop preference.
    fn close_drawer(mut self) {
        self.drawer.set(false);
    }
}

/// Own the desktop and mobile navigation states for this application shell.
#[component]
pub(crate) fn SidebarProvider(children: Element) -> Element {
    let mut mobile = use_signal(|| {
        web_sys::window()
            .and_then(|window| window.inner_width().ok())
            .and_then(|width| width.as_f64())
            .is_some_and(|width| width < MOBILE_WIDTH)
    });
    let expanded = use_signal(|| true);
    let mut drawer = use_signal(|| false);
    use_context_provider(|| SidebarState {
        mobile,
        expanded,
        drawer,
    });

    let mut viewport = use_hook(|| {
        let viewport = document::eval(
            "const width = await dioxus.recv();
             const query = matchMedia(`(width < ${width}px)`);
             const notify = () => dioxus.send(query.matches);
             query.addEventListener('change', notify);
             notify();
             await dioxus.recv();
             query.removeEventListener('change', notify);",
        );
        let _ = viewport.send(MOBILE_WIDTH);
        viewport
    });
    use_future(move || async move {
        while let Ok(narrow) = viewport.recv::<bool>().await {
            mobile.set(narrow);
            if !narrow && *drawer.peek() {
                drawer.set(false);
            }
        }
    });
    use_drop(move || {
        let _ = viewport.send(());
    });

    let class = format!("{} app-shell", Styles::dx_sidebar_wrapper);
    rsx! { div { class, "data-slot": "sidebar-wrapper", {children} } }
}

/// Render the icon-collapse sidebar or, on mobile, a modal drawer.
#[component]
pub(crate) fn Sidebar(children: Element) -> Element {
    let mut state: SidebarState = use_context();
    rsx! {
        if !(state.mobile)() {
            aside {
                id: DESKTOP_SIDEBAR,
                class: format!("{} {} sidebar-desktop", Styles::dx_sidebar_static, Styles::dx_sidebar_desktop),
                "data-slot": "sidebar",
                "data-collapsible": (!(state.expanded)()).then_some("icon"),
                {children.clone()}
            }
        }
        DialogRoot {
            class: "sidebar-overlay",
            open: (state.drawer)(),
            on_open_change: move |open| state.drawer.set(open),
            DialogContent { id: MOBILE_SIDEBAR.to_owned(), class: "sidebar-drawer".to_owned(), tabindex: "-1",
                DialogTitle { class: "sidebar-sr-only", {tr("nav-navigation")} }
                button {
                    r#type: "button", class: "icon-button sidebar-drawer-close",
                    aria_label: tr("nav-close-navigation"),
                    onclick: move |_| state.close_drawer(),
                    X { size: "1.125rem" }
                }
                {children}
            }
        }
    }
}

/// Toggle the current navigation layout from outside the sidebar.
#[component]
pub(crate) fn SidebarTrigger() -> Element {
    let mut state: SidebarState = use_context();
    let mobile = (state.mobile)();
    let expanded = if mobile {
        (state.drawer)()
    } else {
        (state.expanded)()
    };
    let label = match (mobile, expanded) {
        (true, false) => tr("nav-open-navigation"),
        (true, true) => tr("nav-close-navigation"),
        (false, false) => tr("nav-expand-navigation"),
        (false, true) => tr("nav-collapse-navigation"),
    };
    rsx! {
        button {
            r#type: "button", class: "icon-button",
            "data-slot": "sidebar-trigger",
            aria_label: label, title: label,
            aria_controls: if mobile { MOBILE_SIDEBAR } else { DESKTOP_SIDEBAR },
            aria_expanded: expanded,
            aria_haspopup: mobile.then_some("dialog"),
            onclick: move |_| {
                if mobile { state.drawer.set(!expanded); }
                else { state.expanded.set(!expanded); }
            },
            PanelLeft { size: "1.125rem" }
        }
    }
}

/// Link to the library home and close the mobile drawer on selection.
#[component]
pub(crate) fn SidebarBrand(children: Element) -> Element {
    let state: SidebarState = use_context();
    rsx! {
        Link { class: "sidebar-brand", to: Route::Home { browse: Default::default() },
            aria_label: "Shprotify", title: "Shprotify",
            onclick: move |_| state.close_drawer(),
            {children}
        }
    }
}

/// A router link using the Sidebar menu button's stock styling.
#[component]
pub(crate) fn SidebarLink(
    to: Route,
    label: String,
    #[props(default)] large: bool,
    children: Element,
) -> Element {
    let state: SidebarState = use_context();
    let current = use_route::<Route>();
    let active = current == to
        || matches!(
            (&to, &current),
            (
                Route::Releases { .. },
                Route::Home { .. }
                    | Route::Releases { .. }
                    | Route::ReleaseDetail { .. }
            ) | (
                Route::Artists { .. },
                Route::Artists { .. } | Route::ArtistDetail { .. }
            ) | (
                Route::Tracks { .. },
                Route::Tracks { .. } | Route::RecordingDetail { .. }
            ) | (
                Route::ExternalReleases { .. },
                Route::ExternalReleases { .. }
            ) | (Route::ExternalArtists { .. }, Route::ExternalArtists { .. })
                | (Route::ExternalTracks { .. }, Route::ExternalTracks { .. })
                | (
                    Route::Insights {},
                    Route::YearInMusic {} | Route::Achievements {}
                )
                | (
                    Route::Favorites {},
                    Route::FavoriteArtists {} | Route::FavoriteReleases {}
                )
                | (
                    Route::Playlists {},
                    Route::CreatePlaylist {}
                        | Route::SharedPlaylists {}
                        | Route::PlaylistDetail { .. }
                        | Route::EditPlaylist { .. }
                )
                | (
                    Route::ForYou {},
                    Route::Rediscover {}
                        | Route::Unheard {}
                        | Route::DailyMix {}
                        | Route::PersonalMixPage { .. }
                        | Route::MoodMix { .. }
                        | Route::GenreCollections {}
                        | Route::GenreDetail { .. }
                        | Route::BeyondLibrary {}
                        | Route::ListenBrainzPicks {}
                        | Route::CountryCharts {}
                        | Route::GenreMixes {}
                        | Route::GenreMixDetail { .. }
                        | Route::TrendingPlaylists {}
                        | Route::TrendingPlaylist { .. }
                )
        );
    rsx! {
        li {
            class: Styles::dx_sidebar_menu_item,
            "data-sidebar": "menu-item",
            Link {
                to,
                class: Styles::dx_sidebar_menu_button.to_string(),
                "data-sidebar": "menu-button",
                "data-size": if large { "lg" } else { "default" },
                "data-variant": "default",
                "data-active": active.to_string(),
                aria_current: if active { "location" } else { "false" },
                aria_label: "{label}", title: "{label}",
                onclick: move |_| state.close_drawer(),
                {children}
            }
        }
    }
}

/// Show the signed-in user and the available account actions.
#[component]
pub(crate) fn SidebarAccount(
    name: String,
    is_admin: bool,
    disable_sign_out: bool,
    on_sign_out: EventHandler<()>,
    on_about: EventHandler<()>,
) -> Element {
    let state: SidebarState = use_context();
    let navigator = use_navigator();
    let mut open = use_signal(|| false);
    let active = matches!(
        use_route::<Route>(),
        Route::Account {}
            | Route::Users {}
            | Route::CreateUser {}
            | Route::EditUser { .. }
            | Route::Server {}
            | Route::ServerScans {}
            | Route::ServerAudioAnalysis {}
            | Route::ServerAnalysisHistory {}
    );
    // The drawer handles Escape on the document. Close the nested menu first.
    let mut escape = use_hook(|| {
        document::eval(
            "const closeMenu = event => {
                if (event.key !== 'Escape') return;
                const menu = document.querySelector('.sidebar-account-menu[data-state=open]');
                if (!menu) return;
                event.preventDefault();
                event.stopImmediatePropagation();
                menu.querySelector('button').focus();
                dioxus.send(true);
             };
             document.addEventListener('keydown', closeMenu, true);
             await dioxus.recv();
             document.removeEventListener('keydown', closeMenu, true);",
        )
    });
    use_future(move || async move {
        while let Ok(true) = escape.recv::<bool>().await {
            open.set(false);
        }
    });
    use_drop(move || {
        let _ = escape.send(());
    });

    rsx! {
        li {
            class: Styles::dx_sidebar_menu_item,
            "data-sidebar": "menu-item",
            DropdownMenu {
                class: "sidebar-account-menu",
                open: open(),
                on_open_change: move |visible| open.set(visible),
                DropdownMenuTrigger {
                    class: Styles::dx_sidebar_menu_button,
                    "data-sidebar": "menu-button",
                    "data-size": "lg",
                    "data-variant": "default",
                    "data-active": active.to_string(),
                    aria_label: crate::i18n::msg!("nav-account-menu", "name" => name.as_str()),
                    title: "{name}",
                    AccountAvatar { name: Some(name.clone()), class: "sidebar-avatar" }
                    span { class: "sidebar-account", strong { "{name}" } }
                    ChevronUp { class: "sidebar-account-chevron", size: "1rem" }
                }
                DropdownMenuContent {
                    class: "sidebar-account-popup",
                    DropdownMenuItem::<()> {
                        class: "sidebar-account-item",
                        index: 0usize, value: (),
                        on_select: move |()| {
                            state.close_drawer();
                            navigator.push(Route::Account {});
                        },
                        UserRound { size: "1rem" }
                        {tr("account-account")}
                    }
                    if is_admin {
                        DropdownMenuItem::<()> {
                            class: "sidebar-account-item",
                            index: 1usize, value: (),
                            on_select: move |()| {
                                state.close_drawer();
                                navigator.push(Route::Users {});
                            },
                            Users { size: "1rem" }
                            {tr("nav-users")}
                        }
                        DropdownMenuItem::<()> {
                            class: "sidebar-account-item",
                            index: 2usize, value: (),
                            on_select: move |()| {
                                state.close_drawer();
                                navigator.push(Route::Server {});
                            },
                            Server { size: "1rem" }
                            {tr("nav-server")}
                        }
                    }
                    div { class: "sidebar-account-divider", aria_hidden: "true" }
                    DropdownMenuItem::<()> {
                        class: "sidebar-account-item",
                        index: if is_admin { 3usize } else { 1usize },
                        value: (),
                        on_select: move |()| {
                            state.close_drawer();
                            on_about.call(());
                        },
                        Info { size: "1rem" }
                        {tr("nav-about")}
                    }
                    div { class: "sidebar-account-divider", aria_hidden: "true" }
                    DropdownMenuItem::<()> {
                        class: "sidebar-account-item",
                        index: if is_admin { 4usize } else { 2usize },
                        value: (), disabled: disable_sign_out,
                        on_select: move |()| {
                            state.close_drawer();
                            on_sign_out.call(());
                        },
                        LogOut { size: "1rem" }
                        {tr("account-sign-out")}
                    }
                }
            }
        }
    }
}

/// Stock Dioxus SidebarInset component.
#[component]
pub(crate) fn SidebarInset(
    #[props(extends = GlobalAttributes)] attributes: Vec<Attribute>,
    id: String,
    class: String,
    tabindex: String,
    children: Element,
) -> Element {
    let base = attributes!(main {
        class: format!("{} {class}", Styles::dx_sidebar_inset),
        id,
        tabindex,
        "data-slot": "sidebar-inset",
    });
    let merged = merge_attributes(vec![base, attributes]);

    rsx! {
        main { ..merged, {children} }
    }
}

/// Stock Dioxus SidebarHeader component.
#[component]
pub(crate) fn SidebarHeader(
    #[props(extends = GlobalAttributes)] attributes: Vec<Attribute>,
    children: Element,
) -> Element {
    let base = attributes!(div {
        class: Styles::dx_sidebar_header,
        "data-slot": "sidebar-header",
        "data-sidebar": "header",
    });
    let merged = merge_attributes(vec![base, attributes]);

    rsx! {
        div { ..merged, {children} }
    }
}

/// Stock Dioxus SidebarContent component.
#[component]
pub(crate) fn SidebarContent(
    #[props(extends = GlobalAttributes)] attributes: Vec<Attribute>,
    children: Element,
) -> Element {
    let base = attributes!(div {
        class: Styles::dx_sidebar_content,
        "data-slot": "sidebar-content",
        "data-sidebar": "content",
    });
    let merged = merge_attributes(vec![base, attributes]);

    rsx! {
        div { ..merged, {children} }
    }
}

/// Stock Dioxus SidebarFooter component.
#[component]
pub(crate) fn SidebarFooter(children: Element) -> Element {
    rsx! {
        div {
            class: Styles::dx_sidebar_footer,
            "data-slot": "sidebar-footer",
            "data-sidebar": "footer",
            {children}
        }
    }
}

/// Stock Dioxus SidebarGroup component.
#[component]
pub(crate) fn SidebarGroup(children: Element) -> Element {
    rsx! {
        div {
            class: Styles::dx_sidebar_group,
            "data-slot": "sidebar-group",
            "data-sidebar": "group",
            {children}
        }
    }
}

/// Stock Dioxus SidebarGroupLabel component.
#[component]
pub(crate) fn SidebarGroupLabel(children: Element) -> Element {
    rsx! {
        div {
            class: Styles::dx_sidebar_group_label,
            "data-slot": "sidebar-group-label",
            "data-sidebar": "group-label",
            {children}
        }
    }
}

/// Stock Dioxus SidebarMenu component.
#[component]
pub(crate) fn SidebarMenu(
    #[props(extends = GlobalAttributes)] attributes: Vec<Attribute>,
    children: Element,
) -> Element {
    let base = attributes!(ul {
        class: Styles::dx_sidebar_menu,
        "data-slot": "sidebar-menu",
        "data-sidebar": "menu",
    });
    let merged = merge_attributes(vec![base, attributes]);

    rsx! {
        ul { ..merged, {children} }
    }
}
