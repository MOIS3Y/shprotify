//! Session-scoped heart controls and the favorites collection.

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use dioxus_icons::lucide::Heart;
use dioxus_primitives::toast::{ToastOptions, use_toast};
use shprotify_core::{Error, Page, Reaction};

use crate::{
    Route,
    catalog::{Pagination, query_view, recording_table, use_catalog},
    controls::button::{Button, ButtonVariant},
    session::AppState,
};

#[derive(Clone, Copy)]
pub(crate) struct Favorites {
    likes: Signal<HashMap<i64, bool>>,
    pending: Signal<HashSet<i64>>,
    revision: Signal<u64>,
    toggle: Callback<i64>,
}

/// Keep reads and writes shared across the catalog and player for one session.
pub(crate) fn provide_favorites() {
    let mut likes = use_signal(HashMap::<i64, bool>::new);
    let mut pending = use_signal(HashSet::<i64>::new);
    let mut revision = use_signal(|| 0u64);
    let app: AppState = use_context();
    let toast = use_toast();

    // Spawn in the library scope so navigating away cannot strand a write.
    let toggle = use_callback(move |id: i64| {
        if !pending.write().insert(id) {
            return;
        }
        let liked = likes.peek().get(&id).copied();
        spawn(async move {
            let result = if let Some((session, connection)) = app.snapshot() {
                let response = match liked {
                    Some(liked) => {
                        let reaction = (!liked).then_some(Reaction::Like);
                        app.check(
                            session,
                            connection
                                .set_recording_reaction(id, reaction)
                                .await,
                        )
                        .map(|state| state.reaction == Some(Reaction::Like))
                    }
                    None => app
                        .check(
                            session,
                            connection.recording_reactions(&[id]).await,
                        )
                        .map(|batch| {
                            batch.items.iter().any(|state| {
                                state.reaction == Some(Reaction::Like)
                            })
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
                Ok(liked_now) => {
                    likes.write().insert(id, liked_now);
                    if liked.is_some() {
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
                        "Could not update favorites".into(),
                        ToastOptions::new().description(message),
                    );
                }
            }
        });
    });

    use_context_provider(|| Favorites {
        likes,
        pending,
        revision,
        toggle,
    });
}

impl Favorites {
    /// Fill unknown hearts from the server in bounded batches.
    pub(crate) async fn load(mut self, app: AppState, ids: &[i64]) {
        let Some((session, connection)) = app.snapshot() else {
            return;
        };
        if connection.account().is_none() {
            return;
        }
        let unknown: Vec<_> = {
            let likes = self.likes.peek();
            let mut seen = HashSet::new();
            ids.iter()
                .copied()
                .filter(|id| !likes.contains_key(id) && seen.insert(*id))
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
                let mut likes = self.likes.write();
                for state in batch.items {
                    // A concurrent write may already have confirmed this ID.
                    likes
                        .entry(state.recording_id)
                        .or_insert(state.reaction == Some(Reaction::Like));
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

    let liked = favorites.likes.read().get(&id).copied();
    let title = match liked {
        Some(true) => "Remove from favorites",
        Some(false) => "Add to favorites",
        None => "Check favorite status",
    };
    let label = if liked.is_some() { "Favorite" } else { title };
    rsx! {
        Button {
            class: "favorite-toggle",
            variant: ButtonVariant::Ghost,
            "data-size": "icon-sm",
            aria_label: label,
            aria_pressed: liked.map(|liked| liked.to_string()),
            title,
            disabled: favorites.pending.read().contains(&id),
            onclick: move |_| favorites.toggle.call(id),
            Heart { size: "1rem" }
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
    let app: AppState = use_context();
    rsx! {
        section { class: "tracks-page",
            header { class: "catalog-toolbar", h1 { "Favorites" } }
            if signed_in(app) {
                FavoriteTracks {}
            } else {
                Link { to: Route::Account {}, "Sign in to view favorites" }
            }
        }
    }
}

#[component]
fn FavoriteTracks() -> Element {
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
                favorites
                    .likes
                    .write()
                    .extend(ids.into_iter().map(|id| (id, true)));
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

    query_view(query, |(page, recordings)| {
        rsx! {
            if recordings.is_empty() {
                p { "No favorite tracks yet." }
            } else {
                {recording_table(recordings, "Favorites")}
            }
            Pagination {
                offset,
                limit: page.limit,
                total: page.total,
                has_more: page.items.len() as i64 == page.limit,
            }
        }
    })
}
