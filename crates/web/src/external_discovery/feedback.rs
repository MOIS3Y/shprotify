//! Versioned listener feedback shared by discovery, history and radio.

use dioxus::prelude::*;
use shprotify_core::{Reaction, Recommendation, WishlistDecision};

use crate::session::AppState;

use super::message;

/// Toggle wishlist membership or explicitly set or clear a reaction.
#[derive(Clone, Copy)]
pub(crate) enum CandidateAction {
    Wishlist,
    React(Option<Reaction>),
}

/// Expose only the wishlist toggle and its pending and error states.
pub(super) fn use_wanted(
    item: &Recommendation,
    on_changed: EventHandler<()>,
) -> (Signal<bool>, Signal<Option<String>>, Callback<()>) {
    let CandidateFeedback {
        saving,
        error,
        update,
        ..
    } = use_candidate_feedback(item, on_changed);
    let toggle =
        use_callback(move |()| update.call(CandidateAction::Wishlist));
    (saving, error, toggle)
}

/// Local state for one candidate. A conflict clears the local decision
/// so the next server response determines the visible state.
pub(crate) struct CandidateFeedback {
    pub(crate) saving: Signal<bool>,
    pub(crate) error: Signal<Option<String>>,
    pub(crate) update: Callback<CandidateAction>,
    pub(crate) local: Signal<Option<WishlistDecision>>,
}

/// Notify the parent to reload after a save or version conflict.
pub(super) fn use_candidate_feedback(
    item: &Recommendation,
    on_changed: EventHandler<()>,
) -> CandidateFeedback {
    use_feedback(item.id, item.feedback.clone(), move |_| on_changed.call(()))
}

/// Update a candidate's versioned feedback and expose optimistic changes.
pub(crate) fn use_feedback(
    id: i64,
    feedback: WishlistDecision,
    on_changed: impl Fn(Option<WishlistDecision>) + 'static,
) -> CandidateFeedback {
    let on_changed = use_callback(on_changed);
    let mut app: AppState = use_context();
    let mut saving = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut local = use_signal(|| None::<WishlistDecision>);
    let update = use_callback(move |action| {
        let feedback = feedback.clone();
        spawn(async move {
            if *saving.peek() {
                return;
            }
            let Some((revision, connection)) = app.snapshot() else {
                return;
            };
            saving.set(true);
            error.set(None);
            let previous = local.peek().clone();
            let feedback = previous
                .as_ref()
                .filter(|local| local.version >= feedback.version)
                .cloned()
                .unwrap_or(feedback);
            let response = match action {
                CandidateAction::Wishlist => {
                    connection
                        .set_wanted(id, feedback.version, !feedback.wanted)
                        .await
                }
                CandidateAction::React(reaction) => {
                    local.set(Some(WishlistDecision {
                        reaction,
                        ..feedback.clone()
                    }));
                    connection
                        .set_discovery_reaction(id, &feedback, reaction)
                        .await
                }
            };
            let result = app.check(revision, response);
            if revision != *app.revision.peek() {
                return;
            }
            saving.set(false);
            match result {
                Ok(saved) => local.set(Some(saved)),
                Err(err) if err.is_conflict() => local.set(None),
                Err(err) => {
                    local.set(previous);
                    error.set(Some(message(&err)));
                    return;
                }
            }
            *app.discovery_revision.write() += 1;
            on_changed.call(local.peek().clone());
        });
    });
    CandidateFeedback {
        saving,
        error,
        update,
        local,
    }
}
