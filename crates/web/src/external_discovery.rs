//! External personal recommendations and their private wishlist.

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowLeft, ArrowRight, Bookmark, BookmarkCheck, ChartNoAxesColumn,
    Compass, Copy, Download, ExternalLink, Library, LoaderCircle, Plus,
    RefreshCw, Upload,
};
use dioxus_primitives::{
    dialog::{DialogContent, DialogRoot, DialogTitle},
    toast::{ToastOptions, use_toast},
    tooltip::{Tooltip, TooltipContent, TooltipTrigger},
};
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    CandidateKind, DiscoveryFeed, DiscoveryJob, DiscoveryStatus,
    DownloadStatus, Error, ImportSource, PicksProvider, Recommendation,
    WishlistSave,
};
use wasm_bindgen_futures::JsFuture;

use crate::{
    Route,
    browser::write_clipboard,
    catalog::{Pagination, duration, query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        card::Card,
        input::Input,
    },
    downloads::{
        RetryDownload, WishlistDownloadDialog, WishlistTarget,
        uploads::WishlistUploadDialog,
    },
    session::AppState,
};

const WEEKLY_TOP_DESCRIPTION: &str =
    "The most-played tracks in the latest ListenBrainz weekly chart.";

#[derive(Clone, Copy, PartialEq)]
enum ExternalCollection {
    Personal(PicksProvider),
    WeeklyTop,
}

impl ExternalCollection {
    fn title(self) -> &'static str {
        match self {
            Self::Personal(PicksProvider::ListenBrainz) => {
                "ListenBrainz picks"
            }
            Self::Personal(PicksProvider::LastFm) => "Last.fm picks",
            Self::WeeklyTop => "Weekly Top",
        }
    }
}

struct CollectionStatus {
    notice: Option<String>,
    feed: Option<DiscoveryFeed>,
    job: Option<DiscoveryJob>,
}

struct PicksProviderPage {
    label: &'static str,
    route: Route,
}

impl PicksProviderPage {
    fn new(provider: PicksProvider) -> Self {
        match provider {
            PicksProvider::ListenBrainz => Self {
                label: "ListenBrainz",
                route: Route::ListenBrainzPicks {},
            },
            PicksProvider::LastFm => Self {
                label: "Last.fm",
                route: Route::LastFmPicks {},
            },
        }
    }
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
                                for &provider in &picks.providers {
                                    {
                                        let page = PicksProviderPage::new(provider);
                                        rsx! {
                                            Link { key: "{page.label}", to: page.route, class: "picks-source-link",
                                                "{page.label}"
                                                span { aria_hidden: "true", ArrowRight { size: "1rem" } }
                                            }
                                        }
                                    }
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
pub(crate) fn ProviderPicks(provider: PicksProvider) -> Element {
    rsx! { CollectionPage { collection: ExternalCollection::Personal(provider) } }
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
        if matches!(collection, ExternalCollection::Personal(_)) {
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
                ExternalCollection::Personal(provider) => {
                    let picks = connection.provider_picks(provider).await?;
                    let notice = if !picks.provider_enabled {
                        let label = PicksProviderPage::new(provider).label;
                        Some(format!(
                            "Ask your server administrator to enable {label}."
                        ))
                    } else if !picks.has_taste {
                        Some("Like or listen to tracks from your library to get your first picks.".into())
                    } else if picks.needs_artist_link {
                        Some("Ask your server administrator to link one of your favorite artists to MusicBrainz so ListenBrainz can find similar tracks.".into())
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
                    job: picks.job.clone(),
                    on_finish: move |_| query.restart(),
                }
                if let Some(feed) = generated {
                    for warning in &feed.warnings {
                        p { key: "{warning}", class: "muted", "{warning}" }
                    }
                    Recommendations { feed_id: feed.id, collection }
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
    job: Option<DiscoveryJob>,
    on_finish: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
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
        (ExternalCollection::Personal(_), true) => {
            ("Refresh picks", "Finding new picks…")
        }
        (ExternalCollection::Personal(_), false) => {
            ("Load picks", "Finding new picks…")
        }
    };

    rsx! {
        header { class: "mix-heading picks-heading",
            div {
                h1 { "{title}" }
                if let Some(notice) = notice {
                    p { "{notice}" }
                } else if collection == ExternalCollection::WeeklyTop {
                    p { "{WEEKLY_TOP_DESCRIPTION}" }
                }
            }
            if let Some(job) = running {
                RefreshStatus { key: "{job.id}", id: job.id, progress,
                    on_finish: move |_| {
                        pending.set(None);
                        on_finish.call(());
                    }
                }
            } else if submitting() {
                PicksSpinner { label: "Starting refresh…" }
            } else if enabled {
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
                            ExternalCollection::Personal(provider) => connection.refresh_provider_picks(provider, feed_id).await,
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
        }
        if let Some(error) = error() {
            p { role: "alert", class: "error", "{error}" }
        } else if enabled && pending().is_none()
            && let Some(job) = failed
        {
            p { role: "status", class: "error",
                {job.message.as_deref().unwrap_or("The previous refresh did not finish.")}
            }
        }
    }
}

#[component]
fn PicksSpinner(label: &'static str) -> Element {
    rsx! {
        span { class: "picks-loading", role: "status",
            span { class: "picks-spinner", aria_hidden: "true",
                LoaderCircle { size: "1rem" }
            }
            "{label}"
        }
    }
}

/// A mounted panel polls its job. Returning to the tab resumes from SQLite.
#[component]
fn RefreshStatus(
    id: i64,
    progress: &'static str,
    on_finish: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let mut error = use_signal(|| None::<String>);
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
                Ok(job) if job.status == DiscoveryStatus::Running => {}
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

    rsx! {
        if let Some(text) = error() {
            p { role: "alert", class: "error", "{text}" }
            Button { variant: ButtonVariant::Outline,
                onclick: move |_| { error.set(None); poll.restart(); },
                "Check refresh status"
            }
        } else {
            PicksSpinner { label: progress }
        }
    }
}

#[component]
fn Recommendations(feed_id: i64, collection: ExternalCollection) -> Element {
    let offset = use_signal(|| 0);
    let mut query = use_catalog(move |connection, limit| {
        let start = offset();
        async move {
            match collection {
                ExternalCollection::WeeklyTop => {
                    connection.feed_items(feed_id, limit, start).await
                }
                ExternalCollection::Personal(_) => {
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
                    ul { class: "external-list",
                        for item in &page.items {
                            CandidateRow { key: "{item.id}", item: item.clone(),
                                on_changed: move |_| query.restart(),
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
pub(crate) fn WishlistPage() -> Element {
    let app: AppState = use_context();
    let signed_in = app
        .connection
        .read()
        .as_ref()
        .is_some_and(|connection| connection.account().is_some());
    rsx! {
        section { class: "for-you-page tracks-page",
            h1 { "Wishlist" }
            if signed_in {
                WishlistItems {}
            } else {
                WishlistSummary { progress: None }
                Link { to: Route::Account {}, "Sign in to see your wishlist" }
            }
        }
    }
}

#[component]
fn WishlistSummary(
    progress: Option<(i64, i64)>,
    on_add: Option<EventHandler<()>>,
) -> Element {
    rsx! {
        Card { class: "for-you-wave wishlist-summary",
            div { class: "for-you-wave-copy",
                h2 { "Saved for later" }
                p { "Keep the music you want to explore and see what’s already in your library." }
                if let Some((in_library, total)) = progress {
                    div { class: "wishlist-progress",
                        strong { "{in_library} / {total}" }
                        span { "in your library" }
                    }
                }
                if let Some(on_add) = on_add {
                    div { class: "wishlist-add-action",
                        Button {
                            variant: ButtonVariant::Primary,
                            onclick: move |_| on_add.call(()),
                            Plus { size: "1rem" }
                            "Add to wishlist"
                        }
                    }
                }
            }
            div { class: "for-you-wave-art", aria_hidden: "true",
                Bookmark { size: "3.25rem" }
            }
        }
    }
}

#[component]
fn ManualWishDialog(
    on_close: EventHandler<()>,
    on_saved: EventHandler<WishlistSave>,
) -> Element {
    let app: AppState = use_context();
    let toast = use_toast();
    let mut title = use_signal(String::new);
    let mut artist = use_signal(String::new);
    let mut url = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut existing = use_signal(|| None::<WishlistSave>);
    let duplicate = existing();

    rsx! {
        DialogRoot {
            class: "metadata-overlay", open: true,
            on_open_change: move |visible: bool| {
                if !visible && !busy() { on_close.call(()); }
            },
            DialogContent { class: "metadata-dialog", tabindex: "-1",
                header { DialogTitle { "Add to wishlist" } }
                form { class: "metadata-fields wishlist-entry-form",
                    onsubmit: move |event| async move {
                        event.prevent_default();
                        if *busy.peek() || existing.peek().is_some() { return; }
                        let Some((revision, connection)) = app.snapshot() else { return };
                        let (title, artist, url) = (title(), artist(), url());
                        busy.set(true);
                        error.set(None);
                        let result = app.check(
                            revision,
                            connection.add_wishlist_track(&title, &artist, Some(&url)).await,
                        );
                        if revision != *app.revision.peek() { return; }
                        busy.set(false);
                        match result {
                            Ok(saved) if saved.already_saved => existing.set(Some(saved)),
                            Ok(saved) => {
                                toast.success("Added to wishlist".into(), ToastOptions::new());
                                on_saved.call(saved);
                            }
                            Err(failure) => error.set(Some(message(&failure))),
                        }
                    },
                    label { r#for: "wishlist-track-title", "Track title" }
                    Input { id: "wishlist-track-title", value: title(), required: true,
                        disabled: busy(), maxlength: "255",
                        oninput: move |event: FormEvent| {
                            title.set(event.value());
                            existing.set(None);
                        },
                    }
                    label { r#for: "wishlist-track-artist", "Artist" }
                    Input { id: "wishlist-track-artist", value: artist(), required: true,
                        disabled: busy(), maxlength: "255",
                        oninput: move |event: FormEvent| {
                            artist.set(event.value());
                            existing.set(None);
                        },
                    }
                    label { r#for: "wishlist-source-url", "Source link (optional)" }
                    Input { id: "wishlist-source-url", r#type: "url", value: url(),
                        disabled: busy(), maxlength: "4096", placeholder: "https://",
                        oninput: move |event: FormEvent| url.set(event.value()),
                    }
                    if let Some(error) = error() {
                        p { class: "error", role: "alert", "{error}" }
                    }
                    if duplicate.is_some() {
                        p { class: "muted", role: "status", "This track is already in your wishlist." }
                    }
                    div { class: "metadata-footer wishlist-dialog-actions",
                        Button { r#type: "button", variant: ButtonVariant::Outline,
                            disabled: busy(), onclick: move |_| on_close.call(()),
                            "Cancel"
                        }
                        if let Some(saved) = duplicate {
                            Button { r#type: "button", variant: ButtonVariant::Primary,
                                onclick: move |_| on_saved.call(saved),
                                "Show saved track"
                            }
                        } else {
                            Button { r#type: "submit", variant: ButtonVariant::Primary,
                                disabled: busy() || title.read().trim().is_empty() || artist.read().trim().is_empty(),
                                "Add track"
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn WishlistItems() -> Element {
    let mut offset = use_signal(|| 0);
    let mut adding = use_signal(|| false);
    let mut selected = use_signal(|| None::<i64>);
    let mut query = use_catalog(move |connection, limit| {
        let start = offset();
        async move { connection.wishlist(limit, start).await }
    });
    let response = query.read();
    let page = response
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok());
    let limit = page.map_or(1, |page| page.limit.max(1));
    let progress = page.and_then(|page| page.in_library.zip(page.total));
    rsx! {
        WishlistSummary { progress, on_add: move |_| adding.set(true) }
        if adding() {
            ManualWishDialog {
                on_close: move |_| adding.set(false),
                on_saved: move |saved: WishlistSave| {
                    adding.set(false);
                    selected.set(Some(saved.id));
                    let start = saved.position / limit * limit;
                    if *offset.peek() == start { query.restart(); }
                    else { offset.set(start); }
                },
            }
        }
        section { class: "external-results", aria_label: "Saved music",
            {query_view(query, |page| rsx! {
                if page.items.is_empty() {
                    if offset() == 0 {
                        Card { class: "wishlist-empty",
                            div { class: "wishlist-empty-icon", aria_hidden: "true",
                                Compass { size: "1.5rem" }
                            }
                            h2 { "Your wishlist is empty" }
                            p { "Save the music you discover to keep it handy for later." }
                            Link { to: Route::BeyondLibrary {}, class: "picks-source-link",
                                "Beyond your library"
                                ArrowRight { size: "1rem" }
                            }
                        }
                    } else {
                        p { class: "muted", "No entries on this page." }
                    }
                } else {
                    ul { class: "external-list",
                        for item in &page.items {
                            CandidateRow {
                                key: "{item.id}", item: item.clone(), wishlist: true,
                                focus_on_mount: selected() == Some(item.id),
                                on_changed: move |_| query.restart(),
                            }
                        }
                    }
                }
                Pagination {
                    offset, limit: page.limit, total: page.total,
                    has_more: page.items.len() as i64 == page.limit,
                }
            })}
        }
    }
}

#[component]
fn CandidateRow(
    item: Recommendation,
    #[props(default)] wishlist: bool,
    #[props(default)] focus_on_mount: bool,
    on_changed: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let toast = use_toast();
    let mut saving = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let wanted = item.feedback.wanted;
    let version = item.feedback.version;
    let id = item.id;
    let label = if wanted {
        "Remove from wishlist"
    } else {
        "Save to wishlist"
    };
    let can_download = wishlist
        && !item.has_registered_audio
        && app.connection.read().as_ref().is_some_and(|connection| {
            connection.capabilities().downloads_enabled
        });
    let upload_limit = wishlist
        .then(|| {
            app.connection.read().as_ref().and_then(|connection| {
                connection.capabilities().upload_limit_bytes
            })
        })
        .flatten();
    let candidate = item.candidate;
    let artists = candidate
        .artists
        .iter()
        .map(|artist| artist.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let provider = match candidate.provider.as_str() {
        "lastfm" => "Last.fm",
        "listenbrainz" => "ListenBrainz",
        "musicbrainz" => "MusicBrainz",
        "manual" => "Open source",
        provider => provider,
    };
    let track_name = if artists.is_empty() {
        candidate.title.clone()
    } else {
        format!("{artists} — {}", candidate.title)
    };
    let local = item.local_id.and_then(|id| match candidate.kind {
        CandidateKind::Recording => Some(Route::RecordingDetail { id }),
        CandidateKind::Release => Some(Route::ReleaseDetail { id }),
        CandidateKind::Playlist => None,
    });
    let in_library = local.filter(|_| item.has_registered_audio);
    let source = candidate.url.filter(|url| {
        url.starts_with("https://") || url.starts_with("http://")
    });
    let length = duration(candidate.duration_ms);
    let details = [
        candidate.release_title.as_deref(),
        candidate.release_date.as_deref(),
        length.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");

    rsx! {
        li { class: "external-row",
            "data-wishlist": wishlist,
            tabindex: focus_on_mount.then_some("-1"),
            onmounted: move |event| async move {
                if focus_on_mount {
                    let _ = event.set_focus(true).await;
                }
            },
            div { class: "external-row-title",
                strong { "{candidate.title}" }
                if !artists.is_empty() { span { class: "muted", "{artists}" } }
                if !details.is_empty() {
                    span { class: "external-row-details muted", "{details}" }
                }
                if let Some(text) = error() {
                    p { role: "alert", class: "error", "{text}" }
                }
            }
            div { class: "external-row-links",
                if wishlist {
                    div { class: "wishlist-availability",
                        if let Some(route) = in_library {
                            Link { class: "for-you-link wishlist-library", to: route,
                                Library { size: ".9rem" }
                                "In your library"
                            }
                        } else {
                            Tooltip { class: "wishlist-library-tooltip",
                                TooltipTrigger { class: "wishlist-library muted",
                                    Library { size: ".9rem" }
                                    "In your library"
                                }
                                TooltipContent { class: "wishlist-tooltip-content",
                                    "This item isn’t in your library yet."
                                }
                            }
                        }
                    }
                } else if let Some(route) = in_library {
                    Link { class: "for-you-link", to: route, "In your library" }
                }
                div { class: if wishlist { "wishlist-source" } else { "" },
                    if let Some(url) = source {
                        a { class: "for-you-link", href: url, target: "_blank",
                            rel: "noopener noreferrer",
                            "{provider}"
                            ExternalLink { size: ".85rem" }
                        }
                    } else if candidate.provider != "manual" {
                        span { class: "muted", "{provider}" }
                    }
                }
            }
            div { class: "external-row-actions",
                if wishlist {
                    if !item.has_registered_audio && candidate.kind == CandidateKind::Recording
                        && (can_download || upload_limit.is_some()) {
                        WishlistAcquisition {
                            item: WishlistTarget {
                                id, title: candidate.title.clone(),
                                artists: candidate.artists.iter().map(|artist| artist.name.clone()).collect(),
                            },
                            youtube: can_download, upload_limit,
                            on_imported: on_changed,
                        }
                    } else {
                        span { class: "wishlist-action-space", aria_hidden: "true" }
                        if upload_limit.is_some() {
                            span { class: "wishlist-action-space", aria_hidden: "true" }
                        }
                    }
                }
                if candidate.kind == CandidateKind::Recording {
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon",
                        aria_label: "Copy artist and title", title: "Copy artist and title",
                        onclick: move |_| {
                            let writing = write_clipboard(&track_name);
                            spawn(async move {
                                if let Some(writing) = writing
                                    && JsFuture::from(writing).await.is_ok()
                                {
                                    toast.success("Track copied".into(), ToastOptions::new());
                                } else {
                                    toast.error(
                                        "Could not copy track".into(),
                                        ToastOptions::new().description("Select the artist and title to copy them manually."),
                                    );
                                }
                            });
                        },
                        Copy { size: "1rem" }
                    }
                }
                if wishlist && candidate.kind != CandidateKind::Recording {
                    span { class: "wishlist-action-space", aria_hidden: "true" }
                }
                Button {
                    variant: ButtonVariant::Ghost, "data-size": "icon",
                    aria_label: label, title: label, aria_pressed: wanted,
                    disabled: saving(),
                    onclick: move |_| async move {
                        if *saving.peek() { return; }
                        let Some((revision, connection)) = app.snapshot() else { return };
                        saving.set(true);
                        error.set(None);
                        let result = app.check(revision, connection.set_wanted(id, version, !wanted).await);
                        if revision != *app.revision.peek() { return; }
                        saving.set(false);
                        match result {
                            Ok(_) => on_changed.call(()),
                            Err(err) if err.is_conflict() => on_changed.call(()),
                            Err(err) => error.set(Some(message(&err))),
                        }
                    },
                    if wanted { BookmarkCheck { size: "1rem" } }
                    else { Bookmark { size: "1rem" } }
                }
            }
        }
    }
}

/// Keep the latest attempt visible while the saved item remains on screen.
#[component]
fn WishlistAcquisition(
    item: WishlistTarget,
    youtube: bool,
    upload_limit: Option<u64>,
    on_imported: EventHandler<()>,
) -> Element {
    let mut open = use_signal(|| false);
    let mut upload = use_signal(|| false);
    let toast = use_toast();
    let id = item.id;
    let mut was_active = use_signal(|| false);
    let mut query = use_catalog(move |connection, _| async move {
        connection.downloads(1, 0, Some(id)).await
    });
    let data = query.read();
    let latest = data
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(|result| result.as_ref().ok())
        .and_then(|page| page.items.first());
    let active = latest.is_some_and(|job| job.status.is_active());
    use_effect(move || {
        if query.state()() != dioxus::hooks::UseResourceState::Ready {
            return;
        }
        let data = query.read();
        let latest = data
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|result| result.as_ref().ok())
            .and_then(|page| page.items.first());
        if let Some(job) = latest {
            if job.status.is_active() {
                was_active.set(true);
            } else if *was_active.peek() {
                was_active.set(false);
                if job.status == DownloadStatus::Completed {
                    on_imported.call(());
                } else if job.source == ImportSource::Upload
                    && job.status != DownloadStatus::Ready
                {
                    toast.error(
                        "Could not import audio".into(),
                        ToastOptions::new().description(
                            job.message.clone().unwrap_or_else(|| {
                                "Select the file again.".into()
                            }),
                        ),
                    );
                }
            }
        }
    });
    use_future(move || async move {
        loop {
            TimeoutFuture::new(1_500).await;
            if *was_active.peek() && query.finished() {
                query.restart();
            }
        }
    });

    rsx! {
        div { class: "wishlist-acquisition",
            if active {
                span { class: "wishlist-action-space", role: "status",
                    aria_label: "Import in progress", title: "Import in progress",
                    span { class: "picks-spinner", aria_hidden: "true",
                        LoaderCircle { size: "1rem" }
                    }
                }
                if upload_limit.is_some() {
                    span { class: "wishlist-action-space", aria_hidden: "true" }
                }
            } else if latest.is_some_and(|job| job.status == DownloadStatus::Ready) {
                Link { to: Route::ImportHistory {}, class: "for-you-link", "Review import" }
            } else {
                if youtube {
                    if let Some(job) = latest
                        && job.status != DownloadStatus::Completed
                        && job.source == ImportSource::Youtube
                    {
                        RetryDownload {
                            id: job.id, completed: false, compact: true,
                            detail: job.message.clone(),
                            on_changed: move |_| {
                                was_active.set(true);
                                query.restart();
                            },
                        }
                    } else {
                        Button {
                            variant: ButtonVariant::Ghost, "data-size": "icon",
                            title: "Download from YouTube", aria_label: "Download from YouTube",
                            onclick: move |_| open.set(true),
                            Download { size: "1rem" }
                        }
                    }
                } else {
                    span { class: "wishlist-action-space", aria_hidden: "true" }
                }
                if upload_limit.is_some() {
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon",
                        title: "Upload audio file", aria_label: "Upload audio file",
                        onclick: move |_| upload.set(true),
                        Upload { size: "1rem" }
                    }
                }
            }
            if upload() && let Some(limit) = upload_limit {
                WishlistUploadDialog {
                    item: item.clone(), limit, open: upload,
                    on_queued: move |_| {
                        was_active.set(true);
                        query.restart();
                    },
                }
            }
            if open() {
                WishlistDownloadDialog {
                    item, open, on_queued: move |_| {
                        was_active.set(true);
                        query.restart();
                    },
                }
            }
        }
    }
}

fn message(error: &Error) -> String {
    if let Error::Http(response) = error
        && let Some(message) = response.message()
    {
        return message.to_owned();
    }
    error.to_string()
}
