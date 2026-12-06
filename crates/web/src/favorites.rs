//! Session-scoped heart controls and the favorites collection.

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use dioxus_icons::lucide::{Heart, HeartOff, Pause, Play};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use shprotify_core::{Error, Page, Reaction};

use crate::{
    Route,
    catalog::{
        LayoutPicker, LayoutSection, Pagination, query_view, recording_grid,
        recording_table, use_catalog,
    },
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
    },
    player::Player,
    session::AppState,
};

#[derive(Clone, Copy)]
pub(crate) struct Favorites {
    reactions: Signal<HashMap<i64, Option<Reaction>>>,
    pending: Signal<HashSet<i64>>,
    revision: Signal<u64>,
    toggle: Callback<(i64, Reaction)>,
    toggle_playback: Callback<()>,
}

/// Keep reads and writes shared across the catalog and player for one session.
pub(crate) fn provide_favorites(player: Player) {
    let mut reactions = use_signal(HashMap::<i64, Option<Reaction>>::new);
    let mut pending = use_signal(HashSet::<i64>::new);
    let mut revision = use_signal(|| 0u64);
    let app: AppState = use_context();
    let toast = use_toast();

    // Spawn in the library scope so navigating away cannot strand a write.
    let toggle = use_callback(move |(id, target): (i64, Reaction)| {
        if !pending.write().insert(id) {
            return;
        }
        let known = reactions.peek().get(&id).copied();
        spawn(async move {
            let result = if let Some((session, connection)) = app.snapshot() {
                let response = match known {
                    Some(current) => {
                        let reaction =
                            (current != Some(target)).then_some(target);
                        app.check(
                            session,
                            connection
                                .set_recording_reaction(id, reaction)
                                .await,
                        )
                        .map(|state| state.reaction)
                    }
                    None => app
                        .check(
                            session,
                            connection.recording_reactions(&[id]).await,
                        )
                        .map(|batch| {
                            batch
                                .items
                                .first()
                                .and_then(|state| state.reaction)
                        }),
                };
                if session != *app.revision.peek() {
                    return;
                }
                response
            } else {
                Err(Error::SignInRequired)
            };

            pending.write().remove(&id);
            match result {
                Ok(reaction) => {
                    reactions.write().insert(id, reaction);
                    if known.is_some() {
                        *revision.write() += 1;
                    }
                }
                Err(error) => {
                    let message = match &error {
                        Error::Http(response) => response.message(),
                        _ => None,
                    }
                    .map_or_else(|| error.to_string(), str::to_owned);
                    toast.error(
                        "Could not update reaction".into(),
                        ToastOptions::new().description(message),
                    );
                }
            }
        });
    });

    // Queue loading can span several requests and outlive the page.
    let toggle_playback = use_callback(move |()| {
        spawn(async move { player.toggle_favorites(app).await });
    });

    use_context_provider(|| Favorites {
        reactions,
        pending,
        revision,
        toggle,
        toggle_playback,
    });
}

impl Favorites {
    /// Recompute dynamic favorites-based collections after a saved reaction.
    pub(crate) fn revision(self) -> u64 {
        (self.revision)()
    }

    /// Notify mounted catalog and mix views about a saved reaction.
    pub(crate) fn catalog_reaction_changed(mut self) {
        *self.revision.write() += 1;
    }

    /// Toggle a track using the detail page's assessment on a cache miss.
    pub(crate) fn toggle_from_detail(
        mut self,
        id: i64,
        current: Option<Reaction>,
        target: Reaction,
    ) {
        self.reactions.write().entry(id).or_insert(current);
        self.toggle.call((id, target));
    }

    /// Whether a reaction to the recording is still being written.
    pub(crate) fn is_pending(self, id: i64) -> bool {
        self.pending.read().contains(&id)
    }

    /// Fill unknown reactions from the server in bounded batches.
    pub(crate) async fn load(mut self, app: AppState, ids: &[i64]) {
        let Some((session, connection)) = app.snapshot() else {
            return;
        };
        if connection.account().is_none() {
            return;
        }
        let unknown: Vec<_> = {
            let reactions = self.reactions.peek();
            let mut seen = HashSet::new();
            ids.iter()
                .copied()
                .filter(|id| !reactions.contains_key(id) && seen.insert(*id))
                .collect()
        };
        for chunk in
            unknown.chunks(connection.capabilities().batch_limit.clamp(1, 100))
        {
            let response = app
                .check(session, connection.recording_reactions(chunk).await);
            if session != *app.revision.peek() {
                return;
            }
            if let Ok(batch) = response {
                let mut reactions = self.reactions.write();
                for state in batch.items {
                    // A concurrent write may already have confirmed this ID.
                    reactions
                        .entry(state.recording_id)
                        .or_insert(state.reaction);
                }
            }
        }
    }
}

/// Load reactions for the visible catalog page, keyed by recording identity.
pub(crate) fn use_page_favorites<T: 'static>(
    query: Resource<Option<Result<Page<T>, Error>>>,
    recording_id: impl Fn(&T) -> i64 + 'static,
) {
    use_favorite_ids(move || {
        query
            .read()
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .map(|page| page.items.iter().map(&recording_id).collect())
            .unwrap_or_default()
    });
}

/// Load reactions when a visible collection changes.
pub(crate) fn use_favorite_ids(mut ids: impl FnMut() -> Vec<i64> + 'static) {
    let app: AppState = use_context();
    let favorites: Favorites = use_context();
    use_effect(move || {
        let ids = ids();
        if !ids.is_empty() {
            spawn(async move { favorites.load(app, &ids).await });
        }
    });
}

/// Toggle a recording's membership in the signed-in account's favorites.
#[component]
pub(crate) fn FavoriteButton(
    id: i64,
    #[props(default = true)] load: bool,
    #[props(default = true)] show_dislike: bool,
) -> Element {
    let app: AppState = use_context();
    let favorites: Favorites = use_context();
    use_future(move || async move {
        if load {
            favorites.load(app, &[id]).await;
        }
    });
    if !signed_in(app) {
        return rsx! {};
    }

    let reaction = favorites.reactions.read().get(&id).copied();
    let liked = reaction.map(|reaction| reaction == Some(Reaction::Like));
    let disliked = show_dislike && reaction == Some(Some(Reaction::Dislike));
    let title = match reaction {
        Some(Some(Reaction::Like)) => "Remove from favorites",
        Some(Some(Reaction::Dislike)) if disliked => {
            "Disliked. Add to favorites"
        }
        Some(_) => "Add to favorites",
        None => "Check favorite status",
    };
    let label = if liked.is_some() { "Favorite" } else { title };
    rsx! {
        Button {
            class: "favorite-toggle",
            variant: ButtonVariant::Ghost,
            "data-size": "icon-sm",
            "data-disliked": disliked.then_some("true"),
            aria_label: label,
            "aria-description": disliked.then_some("Disliked"),
            aria_pressed: liked.map(|liked| liked.to_string()),
            title,
            disabled: favorites.pending.read().contains(&id),
            onclick: move |_| favorites.toggle.call((id, Reaction::Like)),
            if disliked { HeartOff { size: "1rem" } }
            else { Heart { size: "1rem" } }
        }
    }
}

/// Toggle a negative reaction to the recording selected in the player.
#[component]
pub(crate) fn DislikeButton(id: i64) -> Element {
    let favorites: Favorites = use_context();
    let reaction = favorites.reactions.read().get(&id).copied();
    let disliked = reaction == Some(Some(Reaction::Dislike));
    rsx! {
        Button {
            class: "dislike-toggle",
            variant: ButtonVariant::Ghost,
            "data-size": "icon-sm",
            aria_label: "Dislike",
            aria_pressed: disliked,
            title: if disliked { "Undo dislike" } else { "Dislike this track" },
            disabled: reaction.is_none() || favorites.is_pending(id),
            onclick: move |_| favorites.toggle.call((id, Reaction::Dislike)),
            HeartOff { size: "1rem" }
        }
    }
}

fn signed_in(app: AppState) -> bool {
    app.connection
        .read()
        .as_ref()
        .is_some_and(|connection| connection.account().is_some())
}

/// Show favorites in the order they were added by the current account.
#[component]
pub(crate) fn FavoritesPage() -> Element {
    let signed_in = signed_in(use_context());
    rsx! {
        section { class: "tracks-page",
            header { class: "catalog-toolbar",
                h1 { "Favorites" }
                if signed_in {
                    LayoutPicker { section: LayoutSection::Favorites }
                }
            }
            if signed_in {
                FavoriteTracks {}
            } else {
                Link { to: Route::Account {}, "Sign in to view favorites" }
            }
        }
    }
}

#[component]
fn FavoriteTracks() -> Element {
    let grid = LayoutSection::Favorites.is_grid();
    let mut favorites: Favorites = use_context();
    let mut offset = use_signal(|| 0);
    let query = use_catalog(move |connection, limit| {
        let start = offset();
        let revision = (favorites.revision)();
        let batch_limit = connection.capabilities().batch_limit.clamp(1, 100);
        let limit = limit.min(batch_limit as i64);
        async move {
            let page = connection.favorites(limit, start).await?;
            let ids: Vec<_> =
                page.items.iter().map(|item| item.recording_id).collect();
            let recordings = if ids.is_empty() {
                Vec::new()
            } else {
                connection.recording_batch(&ids).await?.items
            };
            if !ids.is_empty() && *favorites.revision.peek() == revision {
                favorites.reactions.write().extend(
                    ids.into_iter().map(|id| (id, Some(Reaction::Like))),
                );
            }
            Ok((page, recordings))
        }
    });

    use_effect(move || {
        let response = query.read();
        if let Some(Some(Ok((page, _)))) = response.as_ref() {
            let start = *offset.peek();
            if page.offset == start && start > 0 && page.items.is_empty() {
                let limit = page.limit.max(1);
                let last = page.total.map_or(start - limit, |total| {
                    total.saturating_sub(1).max(0) / limit * limit
                });
                offset.set(last.max(0));
            }
        }
    });

    let has_favorites = query
        .read()
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| {
            let (page, _) = result.as_ref().ok()?;
            Some(page.total.map_or(!page.items.is_empty(), |n| n > 0))
        });

    rsx! {
        FavoritesCard { has_favorites }
        {query_view(query, |(page, recordings)| rsx! {
            if !recordings.is_empty() {
                if grid {
                    {recording_grid(recordings, false)}
                } else {
                    {recording_table(recordings, "Favorites", true)}
                }
            }
            Pagination {
                offset,
                limit: page.limit,
                total: page.total,
                has_more: page.items.len() as i64 == page.limit,
            }
        })}
    }
}

#[component]
fn FavoritesCard(has_favorites: Option<bool>) -> Element {
    let player: Player = use_context();
    let favorites: Favorites = use_context();
    let active = player.favorites_active();
    let playing = player.favorites_playing();
    let label = if playing {
        "Pause favorites"
    } else if active {
        "Resume favorites"
    } else {
        "Play favorites"
    };
    let description = if has_favorites == Some(false) {
        "Tap the heart next to a track to add it here."
    } else {
        "Listen to all the tracks you’ve liked in one queue."
    };

    rsx! {
        Card { class: "for-you-wave favorites-card",
            div { class: "for-you-wave-copy",
                h2 { "Your favorite tracks" }
                p { "{description}" }
                Button {
                    variant: ButtonVariant::Primary,
                    disabled: player.busy()
                        || (!active && has_favorites != Some(true)),
                    onclick: move |_| favorites.toggle_playback.call(()),
                    if playing { Pause { size: "1rem" } }
                    else { Play { size: "1rem" } }
                    "{label}"
                }
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                Heart { size: "3.25rem" }
            }
        }
    }
}
