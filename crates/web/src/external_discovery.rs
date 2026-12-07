//! External personal recommendations and their private wishlist.

mod wishlist;
pub(crate) use wishlist::WishlistPage;

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowLeft, ArrowRight, Bookmark, BookmarkCheck, ChartNoAxesColumn,
    CircleAlert, Compass, Copy, Download, EllipsisVertical, ExternalLink,
    Headphones, Heart, HeartOff, LoaderCircle, Pause, Play, RefreshCw,
};
use dioxus_primitives::{
    dropdown_menu::{
        DropdownMenu, DropdownMenuContent, DropdownMenuItem,
        DropdownMenuTrigger,
    },
    toast::{ToastOptions, use_toast},
    tooltip::{Tooltip, TooltipContent, TooltipTrigger},
};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    CandidateKind, DiscoveryFeed, DiscoveryJob, DiscoveryProgress,
    DiscoveryStatus, Error, PicksProvider, Reaction, Recommendation,
};
use wasm_bindgen_futures::JsFuture;

use crate::{
    Route,
    browser::write_clipboard,
    catalog::{Pagination, duration, query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
    },
    imports::review::ReviewFlow,
    player::Player,
    session::AppState,
};

const WEEKLY_TOP_DESCRIPTION: &str =
    "The most-played tracks in the latest ListenBrainz weekly chart.";

#[derive(Clone, Copy, PartialEq)]
enum ExternalCollection {
    Personal,
    WeeklyTop,
}

impl ExternalCollection {
    fn title(self) -> &'static str {
        match self {
            Self::Personal => "ListenBrainz picks",
            Self::WeeklyTop => "Weekly Top",
        }
    }
}

struct CollectionStatus {
    notice: Option<String>,
    feed: Option<DiscoveryFeed>,
    job: Option<DiscoveryJob>,
}

#[component]
pub(crate) fn BeyondLibrary() -> Element {
    let query = use_catalog(move |connection, _| async move {
        connection.personal_picks().await
    });
    rsx! {
        div { class: "external-discovery",
            Card { class: "for-you-wave personal-picks",
                div { class: "for-you-wave-copy",
                    h2 { "Personal Picks" }
                    p { "Find music beyond your library based on what you listen to and like." }
                    {query_view(query, |picks| rsx! {
                        if picks.providers.is_empty() {
                            p { "Ask your server administrator to enable a recommendation source." }
                        } else {
                            div { class: "picks-source-actions",
                                Link { to: Route::ListenBrainzPicks {}, class: "picks-source-link",
                                    "ListenBrainz"
                                    span { aria_hidden: "true", ArrowRight { size: "1rem" } }
                                }
                            }
                        }
                    })}
                }
                div { class: "for-you-wave-art", aria_hidden: "true",
                    Compass { size: "3.25rem" }
                }
            }
            if query.read().as_ref().is_some_and(|picks| {
                matches!(picks, Some(Ok(picks)) if
                    picks.providers.contains(&PicksProvider::ListenBrainz))
            }) {
                section { class: "mix-shelf", aria_labelledby: "beyond-mixes",
                    h2 { id: "beyond-mixes", "Mixes" }
                    div { class: "mix-grid",
                        Card { class: "mix-preview",
                            div { class: "mix-preview-art", aria_hidden: "true",
                                ChartNoAxesColumn { size: "2.25rem" }
                            }
                            div { class: "mix-preview-copy",
                                h3 { "Weekly Top" }
                                p { "{WEEKLY_TOP_DESCRIPTION}" }
                                Link { class: "for-you-link", to: Route::WeeklyTop {},
                                    "View mix"
                                    ArrowRight { size: "1rem" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(crate) fn ListenBrainzPicksPage() -> Element {
    rsx! { CollectionPage { collection: ExternalCollection::Personal } }
}

#[component]
pub(crate) fn WeeklyTopPage() -> Element {
    rsx! { CollectionPage { collection: ExternalCollection::WeeklyTop } }
}

#[component]
fn CollectionPage(collection: ExternalCollection) -> Element {
    let app: AppState = use_context();
    let signed_in = app
        .connection
        .read()
        .as_ref()
        .is_some_and(|connection| connection.account().is_some());
    let title = collection.title();
    rsx! {
        section { class: "for-you-page tracks-page",
            nav { aria_label: "External recommendations",
                Link { to: Route::BeyondLibrary {}, class: "for-you-link",
                    ArrowLeft { size: "1rem" }
                    "Beyond your library"
                }
            }
            if signed_in {
                CollectionContents { collection }
            } else {
                h1 { "{title}" }
                Link { to: Route::Account {}, "Sign in to see this mix" }
            }
        }
    }
}

#[component]
fn CollectionContents(collection: ExternalCollection) -> Element {
    let player: crate::player::Player = use_context();
    let favorites: crate::favorites::Favorites = use_context();
    let mut query = use_catalog(move |connection, _| {
        if matches!(collection, ExternalCollection::Personal) {
            player.history_revision();
            favorites.revision();
        }
        async move {
            let status = match collection {
                ExternalCollection::WeeklyTop => {
                    let chart = connection.weekly_top().await?;
                    CollectionStatus {
                        notice: (!chart.provider_enabled).then(||
                            "Ask your server administrator to enable ListenBrainz.".into()
                        ),
                        feed: chart.feed,
                        job: chart.job,
                    }
                }
                ExternalCollection::Personal => {
                    let picks = connection
                        .provider_picks(PicksProvider::ListenBrainz)
                        .await?;
                    let notice = if !picks.provider_enabled {
                        Some("Ask your server administrator to enable ListenBrainz.".into())
                    } else if !picks.has_taste {
                        Some("Add tracks with genres or linked artists to your library to get your first picks.".into())
                    } else if picks.needs_artist_link {
                        Some("Personal Picks needs track genres or a MusicBrainz link for an artist.".into())
                    } else {
                        None
                    };
                    CollectionStatus {
                        notice,
                        feed: picks.feed,
                        job: picks.job,
                    }
                }
            };
            Ok(status)
        }
    });
    rsx! {
        {query_view(query, |picks| {
            let feed = picks.feed.as_ref();
            let generated = feed.filter(|feed| feed.generated_at.is_some());
            rsx! {
                CollectionHeading {
                    collection, notice: picks.notice.clone(),
                    feed_id: feed.map(|feed| feed.id),
                    generated: generated.is_some(),
                    warnings: generated.map(|feed| feed.warnings.clone()).unwrap_or_default(),
                    job: picks.job.clone(),
                    on_finish: move |_| query.restart(),
                }
                if let Some(feed) = generated {
                    div { key: "{feed.id}-{feed.version}",
                        if collection == ExternalCollection::WeeklyTop {
                            for warning in &feed.warnings {
                                p { key: "{warning}", class: "muted", "{warning}" }
                            }
                        }
                        Recommendations { feed_id: feed.id, collection }
                    }
                }
            }
        })}
    }
}

#[component]
fn CollectionHeading(
    collection: ExternalCollection,
    notice: Option<String>,
    feed_id: Option<i64>,
    generated: bool,
    warnings: Vec<String>,
    job: Option<DiscoveryJob>,
    on_finish: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let audio_enabled =
        app.connection.read().as_ref().is_some_and(|connection| {
            connection.capabilities().youtube_imports_enabled
        });
    let playing = player.picks_playing(feed_id);
    let mut pending = use_signal(|| None::<DiscoveryJob>);
    let mut submitting = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let running = pending()
        .or_else(|| job.clone())
        .filter(|job| job.status == DiscoveryStatus::Running);
    let failed = job.filter(|job| {
        matches!(
            job.status,
            DiscoveryStatus::Failed | DiscoveryStatus::Interrupted
        )
    });
    let enabled = notice.is_none();
    let title = collection.title();
    let (button_label, progress) = match (collection, generated) {
        (ExternalCollection::WeeklyTop, true) => {
            ("Refresh chart", "Loading chart…")
        }
        (ExternalCollection::WeeklyTop, false) => {
            ("Load chart", "Loading chart…")
        }
        (ExternalCollection::Personal, true) => {
            ("Refresh picks", "Finding new picks…")
        }
        (ExternalCollection::Personal, false) => {
            ("Load picks", "Finding new picks…")
        }
    };

    let refresh_status = rsx! {
        if let Some(job) = running.as_ref() {
            RefreshStatus { key: "{job.id}", id: job.id, initial: job.progress, fallback: progress,
                panel: collection == ExternalCollection::Personal,
                on_finish: move |_| {
                    pending.set(None);
                    on_finish.call(());
                }
            }
        } else if submitting() {
            if collection == ExternalCollection::Personal {
                PicksProgressPanel { label: "Starting refresh…" }
            } else {
                PicksSpinner { label: "Starting refresh…" }
            }
        }
    };
    let refresh = rsx! {
        if collection == ExternalCollection::Personal
            && (running.is_some() || submitting()) {
            Button { disabled: true,
                RefreshCw { size: "1rem" }
                "{button_label}"
            }
        } else if enabled && running.is_none() && !submitting() {
            Button {
                onclick: move |_| async move {
                    if *submitting.peek() || pending.peek().is_some() {
                        return;
                    }
                    let Some((revision, connection)) = app.snapshot() else { return };
                    submitting.set(true);
                    error.set(None);
                    let refreshed = match collection {
                        ExternalCollection::WeeklyTop => connection.refresh_weekly_top(feed_id).await,
                        ExternalCollection::Personal => connection.refresh_provider_picks(PicksProvider::ListenBrainz, feed_id).await,
                    };
                    let result = app.check(revision, refreshed);
                    if revision != *app.revision.peek() {
                        return;
                    }
                    submitting.set(false);
                    match result {
                        Ok(job) if job.status == DiscoveryStatus::Running => pending.set(Some(job)),
                        Ok(_) => on_finish.call(()),
                        Err(err) if err.is_conflict() => {
                            error.set(Some("A refresh is running or recently finished. Try again shortly.".into()));
                        }
                        Err(err) => error.set(Some(message(&err))),
                    }
                },
                RefreshCw { size: "1rem" }
                "{button_label}"
            }
        }
    };
    let alert = rsx! {
        if let Some(error) = error() {
            p { role: "alert", class: "error", "{error}" }
        } else if enabled && pending().is_none()
            && let Some(job) = failed
        {
            p { role: "status", class: "error",
                {job.message.as_deref().unwrap_or("The previous refresh did not finish.")}
            }
        }
    };

    match collection {
        ExternalCollection::Personal => rsx! {
            Card { class: "for-you-wave mix-hero picks-hero",
                div { class: "for-you-wave-copy",
                    h1 { "{title}" }
                    if let Some(notice) = notice {
                        p { "{notice}" }
                    } else {
                        p { "Discover music beyond your library, based on the tracks and genres you enjoy." }
                    }
                    div { class: "picks-refresh-actions",
                        if audio_enabled && generated && let Some(feed) = feed_id {
                            Button { disabled: player.busy(),
                                onclick: move |_| player.play_picks(app, feed),
                                if playing { Pause { size: "1rem" } "Pause picks" }
                                else { Play { size: "1rem" } "Play picks" }
                            }
                        }
                        {refresh}
                        if !warnings.is_empty() {
                            Tooltip {
                                TooltipTrigger { class: "picks-warning-icon",
                                    aria_label: "Last refresh warning",
                                    CircleAlert { size: "1.1rem" }
                                }
                                TooltipContent { class: "picks-warning-tooltip",
                                    for warning in warnings {
                                        div { key: "{warning}", "{warning}" }
                                    }
                                }
                            }
                        }
                    }
                    {alert}
                }
                div { class: "for-you-wave-art", aria_hidden: "true",
                    Compass { size: "3.25rem" }
                }
            }
            {refresh_status}
        },
        ExternalCollection::WeeklyTop => rsx! {
            header { class: "mix-heading picks-heading",
                div {
                    h1 { "{title}" }
                    p { "{notice.as_deref().unwrap_or(WEEKLY_TOP_DESCRIPTION)}" }
                }
                {refresh}
                {refresh_status}
            }
            {alert}
        },
    }
}

#[component]
fn PicksSpinner(label: String) -> Element {
    rsx! {
        span { class: "picks-loading", role: "status",
            span { class: "picks-spinner", aria_hidden: "true",
                LoaderCircle { size: "1rem" }
            }
            "{label}"
        }
    }
}

/// Keep the running stage visible independently of the hero and saved list.
#[component]
fn PicksProgressPanel(
    label: String,
    #[props(default)] counts: Option<(usize, usize)>,
    #[props(default = "ListenBrainz sources checked")]
    progress_label: &'static str,
) -> Element {
    rsx! {
        div { class: "scan-live picks-progress-panel",
            div { class: "scan-live-heading",
                strong { "Refreshing picks" }
                span { class: "scan-state", "data-status": "running", "Running" }
            }
            PicksSpinner { label }
            if let Some((checked, total)) = counts {
                progress { class: "analysis-progress", aria_label: progress_label,
                    max: "{total}", value: "{checked}"
                }
            }
        }
    }
}

/// A mounted panel polls its job. Returning to the tab resumes from SQLite.
#[component]
fn RefreshStatus(
    id: i64,
    initial: Option<DiscoveryProgress>,
    fallback: &'static str,
    panel: bool,
    on_finish: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let mut error = use_signal(|| None::<String>);
    let mut progress = use_signal(|| initial);
    let mut poll = use_future(move || async move {
        loop {
            TimeoutFuture::new(1_000).await;
            let Some((revision, connection)) = app.snapshot() else {
                return;
            };
            let result =
                app.check(revision, connection.discovery_job(id).await);
            if revision != *app.revision.peek() {
                return;
            }
            match result {
                Ok(job) if job.status == DiscoveryStatus::Running => {
                    if *progress.peek() != job.progress {
                        progress.set(job.progress);
                    }
                }
                Ok(_) => {
                    on_finish.call(());
                    return;
                }
                Err(err) => {
                    error.set(Some(message(&err)));
                    return;
                }
            }
        }
    });

    let phase = progress();
    let label = match phase {
        Some(DiscoveryProgress::Profile) => {
            "Getting to know your music taste…".into()
        }
        Some(DiscoveryProgress::Sources { checked, total }) => format!(
            "Looking for tracks on ListenBrainz · {checked} of {total} sources checked"
        ),
        Some(DiscoveryProgress::Metadata {
            checked,
            total,
            retrying,
        }) if total > 0 => {
            let action = if retrying {
                "Retrying missing track details"
            } else {
                "Getting the track details"
            };
            format!("{action} · {checked} of {total} recordings checked")
        }
        Some(DiscoveryProgress::Metadata { .. }) => {
            "Getting the track details…".into()
        }
        Some(DiscoveryProgress::Ranking) => {
            "Putting your picks together…".into()
        }
        None => fallback.into(),
    };
    let progress_label =
        if matches!(phase, Some(DiscoveryProgress::Metadata { .. })) {
            "Recording details checked"
        } else {
            "ListenBrainz sources checked"
        };
    rsx! {
        if let Some(text) = error() {
            p { role: "alert", class: "error", "{text}" }
            Button { variant: ButtonVariant::Outline,
                onclick: move |_| { error.set(None); poll.restart(); },
                "Check refresh status"
            }
        } else {
            if panel {
                PicksProgressPanel {
                    label,
                    progress_label,
                    counts: match phase {
                        Some(DiscoveryProgress::Sources { checked, total }) => Some((checked, total)),
                        Some(DiscoveryProgress::Metadata { checked, total, .. }) if total > 0 => Some((checked, total)),
                        _ => None,
                    },
                }
            } else {
                PicksSpinner { label }
            }
        }
    }
}

#[component]
fn Recommendations(feed_id: i64, collection: ExternalCollection) -> Element {
    let app: AppState = use_context();
    let offset = use_signal(|| 0);
    let mut query = use_catalog(move |connection, limit| {
        (app.discovery_revision)();
        let start = offset();
        async move {
            match collection {
                ExternalCollection::WeeklyTop => {
                    connection.feed_items(feed_id, limit, start).await
                }
                ExternalCollection::Personal => {
                    connection.discovery_items(feed_id, limit, start).await
                }
            }
        }
    });
    rsx! {
        section { class: "external-results", aria_label: "Recommended music",
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    p { class: "muted",
                        if collection == ExternalCollection::WeeklyTop {
                            "No chart tracks are available."
                        } else {
                            "No recommendations outside your library were found."
                        }
                    }
                } else {
                    div { class: "table-frame recommendation-frame", tabindex: "0",
                        role: "region", aria_label: "Recommendations",
                        table { class: "catalog-table recommendation-table", role: "table",
                            thead { role: "rowgroup", tr { role: "row",
                                for label in ["Track", "Artist", "Release", "Duration"] {
                                    th { scope: "col", "{label}" }
                                }
                                if collection == ExternalCollection::Personal {
                                    th { scope: "col", "Why this track" }
                                }
                                th { scope: "col", "Actions" }
                            } }
                            tbody { role: "rowgroup",
                                for item in &page.items {
                                    CandidateRow { key: "{item.id}", item: item.clone(),
                                        show_reason: collection == ExternalCollection::Personal,
                                        on_changed: move |_| query.restart(),
                                    }
                                }
                            }
                        }
                    }
                }
                Pagination { offset, limit: page.limit, total: page.total }
            })}
        }
    }
}

#[component]
fn CandidateRow(
    item: Recommendation,
    #[props(default)] show_reason: bool,
    on_changed: EventHandler<()>,
) -> Element {
    let (saving, error, update) = use_candidate_feedback(&item, on_changed);
    let reaction = item.feedback.reaction;
    let wanted = item.feedback.wanted;
    let label = if wanted {
        "Remove from wishlist"
    } else {
        "Save to wishlist"
    };
    let in_library = library_route(&item);
    let candidate = item.candidate;
    let app: AppState = use_context();
    let can_preview = show_reason
        && candidate.kind == CandidateKind::Recording
        && in_library.is_none()
        && app.connection.read().as_ref().is_some_and(|connection| {
            connection.capabilities().youtube_imports_enabled
        });
    let candidate_id = item.id;
    let artists = candidate
        .artists
        .iter()
        .map(|artist| artist.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let copy = use_copy_track(&artists, &candidate.title);
    let provider = provider_label(&candidate.provider);
    let source = candidate.url.filter(|url| is_source_link(url));
    let actions = [
        show_reason.then_some(PickAction::Like),
        show_reason.then_some(PickAction::Dislike),
        (candidate.kind == CandidateKind::Recording)
            .then_some(PickAction::Copy),
    ];
    let select = use_callback(move |action: PickAction| {
        if action == PickAction::Copy {
            copy.call(());
        } else {
            let selected = action.reaction();
            update.call(CandidateAction::React(
                if action == PickAction::Like && selected == reaction {
                    None
                } else {
                    selected
                },
            ));
        }
    });
    let length = duration(candidate.duration_ms);
    let release = [
        candidate.release_title.as_deref(),
        candidate.release_date.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let details = [
        (!release.is_empty()).then_some(release.as_str()),
        length.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let reason = show_reason.then(|| item.reasons.first()).flatten();

    rsx! {
        tr { role: "row",
            th { scope: "row", role: "rowheader", class: "recommendation-track",
                strong { "{candidate.title}" }
                if let Some(reason) = reason {
                    RecommendationReason { reason: reason.clone() }
                }
                div { class: "recommendation-summary muted",
                    if !artists.is_empty() { span { "{artists}" } }
                    if !details.is_empty() { span { "{details}" } }
                }
                if let Some(route) = in_library {
                    Link { class: "for-you-link external-library-link",
                        to: route, "In your library"
                    }
                }
                if let Some(text) = error() {
                    p { role: "alert", class: "error", "{text}" }
                }
            }
            td { class: "recommendation-detail", "{artists}" }
            td { class: "recommendation-detail muted", "{release}" }
            td { class: "recommendation-detail muted", "{length.as_deref().unwrap_or_default()}" }
            if show_reason {
                td { class: "recommendation-detail recommendation-reason muted",
                    if let Some(reason) = reason { "{reason}" }
                }
            }
            td { role: "cell", class: "recommendation-actions",
                div { class: "external-row-actions",
                    if can_preview {
                        PickPreview { candidate_id, on_changed }
                    }
                    div { class: "external-row-secondary",
                        if let Some(url) = source.clone() {
                            Tooltip { class: "external-link-tooltip",
                                TooltipTrigger {
                                    r#as: move |attributes: Vec<Attribute>| rsx! {
                                        a { class: "external-provider-link", href: url.clone(),
                                            target: "_blank", rel: "noopener noreferrer",
                                            aria_label: "Open on {provider}", ..attributes,
                                            ExternalLink { size: "1rem" }
                                        }
                                    }
                                }
                                TooltipContent { class: "history-tooltip", "Open on {provider}" }
                            }
                        }
                        for action in actions.into_iter().flatten() {
                            Button {
                                key: "{action.label()}",
                                variant: ButtonVariant::Ghost, "data-size": "icon",
                                aria_label: action.label(), title: action.label(),
                                aria_pressed: action.pressed(reaction),
                                disabled: saving() && action != PickAction::Copy,
                                onclick: move |_| select.call(action),
                                {action.icon()}
                            }
                        }
                    }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon",
                        aria_label: label, title: label, aria_pressed: wanted,
                        disabled: saving(), onclick: move |_| update.call(CandidateAction::Wishlist),
                        if wanted { BookmarkCheck { size: "1rem" } }
                        else { Bookmark { size: "1rem" } }
                    }
                    if source.is_some() || actions.iter().any(Option::is_some) {
                        DropdownMenu { class: "track-menu external-row-menu",
                            DropdownMenuTrigger {
                                class: "icon-button track-menu-trigger",
                                aria_label: "More track actions",
                                EllipsisVertical { size: "1rem" }
                            }
                            DropdownMenuContent { class: "track-menu-popup",
                                for (index, action) in actions.into_iter().flatten().enumerate() {
                                    DropdownMenuItem::<()> {
                                        key: "{action.label()}", class: "track-menu-item", index, value: (),
                                        aria_pressed: action.pressed(reaction),
                                        disabled: saving() && action != PickAction::Copy,
                                        on_select: move |()| select.call(action),
                                        {action.icon()}
                                        {action.label()}
                                    }
                                }
                                if let Some(url) = source.clone() {
                                    DropdownMenuItem::<()> {
                                        index: actions.iter().flatten().count(), value: (),
                                        class: "track-menu-item",
                                        on_select: move |()| {
                                            if let Some(window) = web_sys::window() {
                                                let _ = window.open_with_url_and_target_and_features(
                                                    &url, "_blank", "noopener,noreferrer",
                                                );
                                            }
                                        },
                                        ExternalLink { size: "1rem" }
                                        "Open on {provider}"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Keep long reasons out of compact rows while retaining keyboard access.
#[component]
fn RecommendationReason(reason: String) -> Element {
    let mut visible = use_signal(|| Some(false));
    rsx! {
        Tooltip { class: "recommendation-reason-hint", open: visible,
            on_open_change: move |open| visible.set(Some(open)),
            TooltipTrigger {
                r#as: move |attributes: Vec<Attribute>| rsx! {
                    button { r#type: "button", class: "recommendation-reason-trigger",
                        aria_label: "Why this track",
                        onclick: move |_| visible.set(Some(true)),
                        ..attributes,
                        CircleAlert { size: ".875rem" }
                    }
                }
            }
            TooltipContent { class: "history-tooltip recommendation-reason-tooltip",
                "{reason}"
            }
        }
    }
}

/// Secondary actions appear inline on desktop and in the mobile menu.
#[derive(Clone, Copy, PartialEq)]
enum PickAction {
    Like,
    Dislike,
    Copy,
}

impl PickAction {
    fn label(self) -> &'static str {
        match self {
            Self::Like => "Like recommendation",
            Self::Dislike => "Dislike recommendation",
            Self::Copy => "Copy artist and title",
        }
    }

    fn icon(self) -> Element {
        match self {
            Self::Like => rsx! { Heart { size: "1rem" } },
            Self::Dislike => rsx! { HeartOff { size: "1rem" } },
            Self::Copy => rsx! { Copy { size: "1rem" } },
        }
    }

    fn reaction(self) -> Option<Reaction> {
        match self {
            Self::Like => Some(Reaction::Like),
            Self::Dislike => Some(Reaction::Dislike),
            Self::Copy => None,
        }
    }

    fn pressed(self, current: Option<Reaction>) -> Option<String> {
        self.reaction()
            .map(|value| (Some(value) == current).to_string())
    }
}

/// Present a single preview using the private import player and review flow.
#[component]
pub(crate) fn PickPreview(
    candidate_id: i64,
    on_changed: EventHandler<()>,
    #[props(default)] save: bool,
) -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let mut job_id = use_signal(|| None::<i64>);
    let mut open = use_signal(|| false);
    let toast = use_toast();
    let label = if save {
        "Save to library"
    } else {
        "Preview track"
    };
    let dialog_title = if save {
        "Save recommendation"
    } else {
        "Preview recommendation"
    };
    rsx! {
        Button {
            variant: ButtonVariant::Ghost, "data-size": "icon",
            class: "external-preview-action",
            aria_label: label, title: label,
            disabled: open(),
            onclick: move |_| async move {
                if *open.peek() { return; }
                let Some((revision, connection)) = app.snapshot() else { return };
                if save {
                    player.pause_radio_for_review();
                }
                open.set(true);
                let result = app.check(
                    revision, connection.preview_candidate(candidate_id).await,
                );
                if revision != *app.revision.peek() { return; }
                match result {
                    Ok(job) => job_id.set(Some(job.id)),
                    Err(error) => {
                        open.set(false);
                        toast.error("Could not prepare preview".into(),
                            ToastOptions::new().description(message(&error)));
                    }
                }
            },
            if save { Download { size: "1rem" } } else { Headphones { size: "1rem" } }
        }
        if open() {
            ReviewFlow {
                title: dialog_title, job_id, preserve_preview: save,
                pending_label: "Finding audio on YouTube…",
                on_changed: move |_| {
                    open.set(false);
                    job_id.set(None);
                    on_changed.call(());
                }
            }
        }
    }
}

/// Keep radio reactions on the same personal candidate as the feed.
#[component]
pub(crate) fn RadioFeedback(candidate_id: i64, dislike: bool) -> Element {
    let app: AppState = use_context();
    let query = use_catalog(move |connection, _| {
        (app.discovery_revision)();
        async move { connection.discovery_candidate(candidate_id).await }
    });
    let item = query
        .read()
        .as_ref()
        .and_then(|result| result.as_ref()?.as_ref().ok())
        .cloned();
    rsx! {
        if let Some(item) = item {
            RadioReaction { item, dislike, on_changed: move |_| {} }
        }
    }
}

#[component]
fn RadioReaction(
    item: Recommendation,
    dislike: bool,
    on_changed: EventHandler<()>,
) -> Element {
    let (saving, _, update) = use_candidate_feedback(&item, on_changed);
    let action = if dislike {
        PickAction::Dislike
    } else {
        PickAction::Like
    };
    let reaction = action.reaction();
    let pressed = item.feedback.reaction == reaction;
    let label = if item.feedback.wanted {
        "Remove from wishlist"
    } else {
        "Add to wishlist"
    };
    rsx! {
        button { class: "icon-button", aria_label: action.label(), title: action.label(),
            aria_pressed: pressed, disabled: saving() || (dislike && pressed),
            onclick: move |_| update.call(CandidateAction::React(if pressed { None } else { reaction })),
            {action.icon()}
        }
        if !dislike {
            button { class: "icon-button", aria_label: label, title: label, aria_pressed: item.feedback.wanted,
                disabled: saving(), onclick: move |_| update.call(CandidateAction::Wishlist),
                if item.feedback.wanted { BookmarkCheck { size: "1rem" } }
                else { Bookmark { size: "1rem" } }
            }
        }
    }
}

fn provider_label(provider: &str) -> &'static str {
    match provider {
        "listenbrainz" => "ListenBrainz",
        "musicbrainz" => "MusicBrainz",
        "manual" => "Open source",
        _ => "External source",
    }
}

fn is_source_link(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

fn library_route(item: &Recommendation) -> Option<Route> {
    item.local_id
        .filter(|_| item.has_registered_audio)
        .and_then(|id| match item.candidate.kind {
            CandidateKind::Recording => Some(Route::RecordingDetail { id }),
            CandidateKind::Release => Some(Route::ReleaseDetail { id }),
            CandidateKind::Playlist => None,
        })
}

fn use_copy_track(artists: &str, title: &str) -> Callback<()> {
    let toast = use_toast();
    let track_name = if artists.is_empty() {
        title.to_owned()
    } else {
        format!("{artists} — {title}")
    };
    use_callback(move |()| {
        let writing = write_clipboard(&track_name);
        spawn(async move {
            if let Some(writing) = writing
                && JsFuture::from(writing).await.is_ok()
            {
                toast.success("Track copied".into(), ToastOptions::new());
            } else {
                toast.error(
                    "Could not copy track".into(),
                    ToastOptions::new().description(
                        "Select the artist and title to copy them manually.",
                    ),
                );
            }
        });
    })
}

#[derive(Clone, Copy)]
enum CandidateAction {
    Wishlist,
    React(Option<Reaction>),
}

fn use_wanted(
    item: &Recommendation,
    on_changed: EventHandler<()>,
) -> (Signal<bool>, Signal<Option<String>>, Callback<()>) {
    let (saving, error, update) = use_candidate_feedback(item, on_changed);
    let toggle =
        use_callback(move |()| update.call(CandidateAction::Wishlist));
    (saving, error, toggle)
}

fn use_candidate_feedback(
    item: &Recommendation,
    on_changed: EventHandler<()>,
) -> (
    Signal<bool>,
    Signal<Option<String>>,
    Callback<CandidateAction>,
) {
    let mut app: AppState = use_context();
    let mut saving = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let id = item.id;
    let feedback = item.feedback.clone();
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
            let response = match action {
                CandidateAction::Wishlist => {
                    connection
                        .set_wanted(id, feedback.version, !feedback.wanted)
                        .await
                }
                CandidateAction::React(reaction) => {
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
            if result.is_ok() || result.as_ref().is_err_and(Error::is_conflict)
            {
                *app.discovery_revision.write() += 1;
                on_changed.call(());
            } else if let Err(err) = result {
                error.set(Some(message(&err)));
            }
        });
    });
    (saving, error, update)
}

fn message(error: &Error) -> String {
    if let Error::Http(response) = error
        && let Some(message) = response.message()
    {
        return message.to_owned();
    }
    error.to_string()
}
