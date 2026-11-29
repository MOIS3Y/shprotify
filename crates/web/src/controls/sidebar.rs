//! Dioxus Sidebar components for the static navigation layout.

use dioxus::prelude::*;
use dioxus_primitives::{dioxus_attributes::attributes, merge_attributes};

use crate::Route;

#[css_module("/src/controls/sidebar/style.css")]
struct Styles;

/// Provides the stock sidebar layout and its shared color tokens.
#[component]
pub(crate) fn SidebarLayout(children: Element) -> Element {
    let class = format!("{} app-shell", Styles::dx_sidebar_wrapper);
    rsx! { div { class, "data-slot": "sidebar-wrapper", {children} } }
}

/// Renders the registry's static sidebar variant.
#[component]
pub(crate) fn Sidebar(children: Element) -> Element {
    rsx! {
        aside {
            class: Styles::dx_sidebar_static,
            "data-slot": "sidebar",
            {children}
        }
    }
}

/// A router link using the Sidebar menu button's stock styling.
#[component]
pub(crate) fn SidebarLink(
    to: Route,
    #[props(default)] large: bool,
    children: Element,
) -> Element {
    let current = use_route::<Route>();
    let active = current == to
        || matches!(
            (&to, &current),
            (
                Route::Releases {},
                Route::Home {}
                    | Route::ReleaseDetail { .. }
                    | Route::RecordingDetail { .. }
            ) | (Route::Artists {}, Route::ArtistDetail { .. })
                | (Route::Search { .. }, Route::Search { .. })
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
                {children}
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
