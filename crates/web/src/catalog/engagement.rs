//! Shared engagement counters and reactions on catalog detail pages.

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{Heart, HeartOff};
use shprotify_core::{EntityKind, Reaction};

use crate::{
    catalog::use_catalog,
    controls::button::{Button, ButtonVariant},
    favorites::Favorites,
    player::Player,
    session::AppState,
};

/// Refresh counters after playback or reactions. Recording reactions pass
/// through the shared favorites state so list and detail controls agree.
#[component]
pub(super) fn CatalogEngagement(kind: EntityKind, id: i64) -> Element {
    let app: AppState = use_context();
    let favorites: Favorites = use_context();
    let player: Player = use_context();
    let mut query = use_catalog(move |connection, _| {
        player.history_revision();
        favorites.revision();
        async move {
            if connection.account().is_none() {
                return Ok(None);
            }
            connection.engagement(kind, id).await.map(Some)
        }
    });
    let mut pending = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let result = query.read();
    let Some(Ok(Some(counts))) = result.as_ref().and_then(Option::as_ref)
    else {
        return rsx! {};
    };
    let reaction = counts.reaction;
    let disabled = pending()
        || (kind == EntityKind::Recording && favorites.is_pending(id));
    let mut set = move |desired: Reaction| {
        if kind == EntityKind::Recording {
            favorites.toggle_from_detail(id, reaction, desired);
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        if *pending.peek() {
            return;
        }
        pending.set(true);
        error.set(None);
        spawn(async move {
            let response = connection
                .set_catalog_reaction(
                    kind,
                    id,
                    (reaction != Some(desired)).then_some(desired),
                )
                .await;
            match app.check(revision, response) {
                Ok(_) => favorites.catalog_reaction_changed(),
                Err(err) => error.set(Some(crate::i18n::error_message(&err))),
            }
            pending.set(false);
            query.restart();
        });
    };
    rsx! {
        div { class: "catalog-engagement",
            div { class: "catalog-count-group",
                span { class: "catalog-count",
                    CountLabel { count: counts.personal_plays, label: tr("library-personal") }
                }
                span { class: "catalog-count",
                    CountLabel { count: counts.server_plays, label: tr("library-server") }
                }
            }
            div { class: "catalog-count-group",
                Button { class: "catalog-count", variant: ButtonVariant::Ghost,
                    "data-size": "sm", disabled,
                    aria_label: crate::i18n::msg!("library-like-count", "count" => counts.likes),
                    title: tr("library-toggle-like"),
                    aria_pressed: (reaction == Some(Reaction::Like)).to_string(),
                    onclick: move |_| set(Reaction::Like),
                    ReactionCount { count: counts.likes, disliked: false }
                }
                Button { class: "catalog-count catalog-count-dislike", variant: ButtonVariant::Ghost,
                    "data-size": "sm", disabled,
                    aria_label: crate::i18n::msg!("library-dislike-count", "count" => counts.dislikes),
                    title: tr("library-toggle-dislike"),
                    aria_pressed: (reaction == Some(Reaction::Dislike)).to_string(),
                    onclick: move |_| set(Reaction::Dislike),
                    ReactionCount { count: counts.dislikes, disliked: true }
                }
            }
        }
        if let Some(message) = error() {
            p { role: "alert", class: "error", "{message}" }
        }
    }
}

/// Emphasize the play count while keeping its scope in the same label.
#[component]
fn CountLabel(count: i64, label: &'static str) -> Element {
    rsx! { strong { "{count}" } " {label}" }
}

/// The parent button supplies the accessible name for this icon and count.
#[component]
fn ReactionCount(count: i64, disliked: bool) -> Element {
    rsx! {
        strong { "{count}" }
        span { aria_hidden: "true",
            if disliked { HeartOff { size: "1rem" } }
            else { Heart { size: "1rem" } }
        }
    }
}
