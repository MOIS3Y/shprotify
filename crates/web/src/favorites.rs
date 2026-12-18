//! Session-scoped recording reactions shared by the library and player.

mod collection;
pub(crate) use collection::{
    FavoriteBrowse, FavoriteSortHeader, FavoritesPage,
};

use crate::i18n::tr;
use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use dioxus_icons::lucide::{Heart, HeartOff};
use dioxus_primitives::toast::{ToastOptions, use_toast};
use shprotify_core::{Error, Page, Reaction};

use crate::{
    controls::button::{Button, ButtonVariant},
    player::Player,
    session::AppState,
};

/// Share pending writes and known reactions across mounted views.
/// An absent key means unknown, while a stored None means no reaction.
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
                        tr("library-could-not-update-reaction").into(),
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
    #[props(default)] disabled: bool,
) -> Element {
    let app: AppState = use_context();
    let favorites: Favorites = use_context();
    use_future(move || async move {
        if load {
            favorites.load(app, &[id]).await;
        }
    });

    let reaction = favorites.reactions.read().get(&id).copied();
    let liked = reaction.map(|reaction| reaction == Some(Reaction::Like));
    let disliked = show_dislike && reaction == Some(Some(Reaction::Dislike));
    let title = match reaction {
        Some(Some(Reaction::Like)) => tr("library-remove-from-favorites"),
        Some(Some(Reaction::Dislike)) if disliked => {
            tr("library-disliked-add-to-favorites")
        }
        Some(_) => tr("library-add-to-favorites"),
        None => tr("library-check-favorite-status"),
    };
    let label = if liked.is_some() {
        tr("library-favorite")
    } else {
        title
    };
    rsx! {
        Button {
            class: "favorite-toggle",
            variant: ButtonVariant::Ghost,
            "data-size": "icon-sm",
            "data-disliked": disliked.then_some("true"),
            aria_label: label,
            "aria-description": disliked.then_some(tr("library-disliked")),
            aria_pressed: liked.map(|liked| liked.to_string()),
            title,
            disabled: disabled || favorites.pending.read().contains(&id),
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
            aria_label: tr("library-dislike"),
            aria_pressed: disliked,
            title: if disliked { tr("library-undo-dislike") } else { tr("library-dislike-this-track") },
            disabled: reaction.is_none() || favorites.is_pending(id),
            onclick: move |_| favorites.toggle.call((id, Reaction::Dislike)),
            HeartOff { size: "1rem" }
        }
    }
}
