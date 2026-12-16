//! Administrative catalog edits and confirmation of MusicBrainz matches.

mod artwork;
pub(crate) mod genres;
mod picker;
pub(crate) mod placements;

use dioxus::prelude::*;
use dioxus_icons::lucide::{
    AudioLines, Check, ChevronDown, ExternalLink, LoaderCircle, Pencil,
    Search, Trash2, X,
};
use dioxus_primitives::{
    checkbox::CheckboxState,
    dialog::{DialogContent, DialogRoot, DialogTitle},
    select::{
        Select, SelectItemIndicator, SelectList, SelectOption, SelectTrigger,
    },
    tabs::{TabContent, TabList, TabTrigger, Tabs},
    toast::{ToastOptions, use_toast},
};
use gloo_timers::future::TimeoutFuture;
use picker::{ChoiceKind, ChoicePicker, RemoveChoice};
use shprotify_core::{
    ApplyMetadata, Artist, AudioFile, CatalogMetadata, EntityKind, Error,
    Genre, GenreEdit, GenreMode, ImportCredit, MetadataCandidate,
    MetadataJobStatus, MetadataLookup, RecordingContext,
};

use crate::{
    Route,
    catalog::{duration, query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        checkbox::Checkbox,
        input::Input,
        switch::Switch,
    },
    session::AppState,
};

#[css_module("/src/controls/select/style.css")]
struct SelectStyles;

#[component]
fn ReleaseTypeSelect(
    mut draft: Signal<CatalogMetadata>,
    disabled: ReadSignal<bool>,
) -> Element {
    const OPTIONS: [(&str, &str); 5] = [
        ("album", "Album"),
        ("single", "Single"),
        ("ep", "EP"),
        ("compilation", "Compilation"),
        ("other", "Other"),
    ];
    let selected = use_memo(move || draft.read().release_kind.clone());
    let current = selected.read();
    let label = OPTIONS
        .iter()
        .find(|(value, _)| Some(*value) == current.as_deref())
        .map_or("Select release type", |(_, label)| *label);

    rsx! {
        Select::<String> {
            class: SelectStyles::dx_select,
            value: Some(selected.into()),
            disabled,
            on_value_change: move |value| draft.write().release_kind = value,
            SelectTrigger {
                id: "metadata-release-kind",
                class: format!(
                    "{} metadata-release-type-trigger",
                    SelectStyles::dx_select_trigger,
                ),
                span { "{label}" }
                span { aria_hidden: "true", ChevronDown { size: "1rem" } }
            }
            SelectList {
                class: format!(
                    "{} metadata-release-type-options",
                    SelectStyles::dx_select_list,
                ),
                aria_label: "Release type",
                for (index, (value, label)) in OPTIONS.into_iter().enumerate() {
                    SelectOption::<String> {
                        key: "{value}", class: SelectStyles::dx_select_option,
                        index, value: value.to_owned(), text_value: label,
                        "{label}"
                        SelectItemIndicator {
                            span { aria_hidden: "true", Check { size: "1rem" } }
                        }
                    }
                }
            }
        }
    }
}

/// Render consistent catalog genre badges without empty space.
pub(crate) fn genre_badges(genres: &[Genre]) -> Element {
    rsx! {
        if !genres.is_empty() {
            ul { class: "genre-badges", aria_label: "Genres",
                for genre in genres {
                    li { key: "{genre.id}", GenreBadge { name: genre.name.clone() } }
                }
            }
        }
    }
}

#[component]
fn GenreBadge(name: String) -> Element {
    rsx! { span { class: "genre-badge", "{name}" } }
}

/// Open metadata management from a catalog entity's detail screen.
#[component]
pub(crate) fn EditMetadata(
    kind: EntityKind,
    id: i64,
    #[props(default)] artists: Vec<Artist>,
    on_changed: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let mut open = use_signal(|| false);
    if !can_edit(app) {
        return rsx! {};
    }

    rsx! {
        Button {
            variant: ButtonVariant::Ghost, "data-size": "icon-sm",
            aria_label: "Edit metadata", title: "Edit metadata",
            onclick: move |_| open.set(true),
            Pencil { size: "1rem" }
        }
        MetadataDialog { kind, id, artists, open, on_changed }
    }
}

/// Whether the current account may edit the shared catalog.
pub(crate) fn can_edit(app: AppState) -> bool {
    app.connection
        .read()
        .as_ref()
        .and_then(|connection| connection.account())
        .is_some_and(|account| account.role == "admin")
}

/// Show the editor from the detail toolbar or its overflow menu.
#[component]
pub(crate) fn MetadataDialog(
    kind: EntityKind,
    id: i64,
    artists: Vec<Artist>,
    #[props(default)] files: Vec<AudioFile>,
    mut open: Signal<bool>,
    on_changed: EventHandler<()>,
) -> Element {
    let toast = use_toast();
    let mut saving = use_signal(|| false);
    rsx! {
        DialogRoot {
            class: "metadata-overlay",
            open: open(),
            on_open_change: move |visible: bool| {
                if !*saving.peek() { open.set(visible); }
            },
            DialogContent { class: "metadata-dialog catalog-metadata-dialog", tabindex: "-1",
                header {
                    DialogTitle { "Edit metadata" }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        aria_label: "Close metadata editor", disabled: saving(),
                        onclick: move |_| open.set(false),
                        X { size: "1rem" }
                    }
                }
                if open() {
                    MetadataBody {
                        kind, id, artists, files, saving,
                        on_saved: move |notice: String| {
                            saving.set(false);
                            open.set(false);
                            toast.success(notice, ToastOptions::new());
                            on_changed.call(());
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn MetadataBody(
    kind: EntityKind,
    id: i64,
    artists: Vec<Artist>,
    files: Vec<AudioFile>,
    saving: Signal<bool>,

    on_saved: EventHandler<String>,
) -> Element {
    let mut query = use_catalog(move |connection, _| async move {
        connection.catalog_metadata(kind, id).await
    });
    let mut deleting = use_signal(|| false);
    let reload = move |_| {
        deleting.set(false);
        query.restart();
    };
    let on_delete = move |_| deleting.set(true);
    let artist_name = artists
        .first()
        .map(|artist| artist.name.clone())
        .unwrap_or_default();

    rsx! {
        div { class: "metadata-dialog-body",
            {query_view(query, |metadata| rsx! {
                Tabs { class: "metadata-tabs", default_value: "manual", disabled: saving,
                    hidden: deleting(),
                    TabList { class: "for-you-tabs", aria_label: "Metadata editor",
                        TabTrigger { value: "manual", index: 0usize, "Details" }
                        TabTrigger { value: "lookup", index: 1usize, "MusicBrainz" }
                        TabTrigger { value: "artwork", index: 2usize, "Artwork" }
                    }
                    TabContent { class: "metadata-panel", value: "manual", index: 0usize,
                        ManualMetadata {
                            key: "{metadata.version}", kind, id,
                            metadata: metadata.clone(), artists, saving,
                            on_saved: move |_| on_saved.call("Metadata saved".into()),
                            on_reload: reload, on_delete,
                        }
                    }
                    TabContent { class: "metadata-panel", value: "lookup", index: 1usize,
                        LookupMetadata {
                            key: "{metadata.version}", kind, id,
                            metadata: metadata.clone(), saving, artist_name,
                            on_saved: move |_| on_saved.call("Metadata saved".into()),
                            on_reload: reload, on_delete,
                        }
                    }
                    TabContent { class: "metadata-panel", value: "artwork", index: 2usize,
                        artwork::ArtworkEditor {
                            key: "{metadata.version}", kind, id, files, saving,
                            metadata: metadata.clone(), on_saved, on_reload: reload, on_delete,
                        }
                    }
                }
                if deleting() {
                    DeleteCatalogEntity {
                        kind, id, metadata: metadata.clone(), saving,
                        on_cancel: move |_| deleting.set(false),
                        on_reload: reload,
                    }
                }
            })}
        }
    }
}

#[component]
fn MetadataFooter(
    saving: bool,
    on_delete: EventHandler<()>,
    children: Element,
) -> Element {
    rsx! {
        footer { class: "metadata-footer",
            Button {
                class: "metadata-delete-trigger",
                r#type: "button", variant: ButtonVariant::Outline,
                disabled: saving, onclick: move |_| on_delete.call(()),
                Trash2 { size: "1rem" }
                "Delete from library"
            }
            {children}
        }
    }
}

#[component]
fn DeleteCatalogEntity(
    kind: EntityKind,
    id: i64,
    metadata: CatalogMetadata,
    mut saving: Signal<bool>,
    on_cancel: EventHandler<()>,
    on_reload: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let navigator = use_navigator();
    let toast = use_toast();
    let mut error = use_signal(|| None::<(String, bool)>);
    let conflict =
        error.read().as_ref().is_some_and(|(_, conflict)| *conflict);
    rsx! {
        div { class: "metadata-panel",
            div { class: "metadata-panel-body",
                section { class: "metadata-danger-zone", aria_labelledby: "metadata-delete-title",
                    h3 { id: "metadata-delete-title", tabindex: "-1",
                        onmounted: move |event: MountedEvent| async move {
                            let _ = event.set_focus(true).await;
                        },
                        "Delete “{metadata.name}” from the library?"
                    }
                    p { "Audio files stay on disk." }
                    if kind == EntityKind::Recording {
                        p { "Listening history is kept. This track is removed from favorites, playlists, and playback queues for everyone." }
                    }
                    if let Some((text, conflict)) = error() {
                        EditError { text, conflict, on_reload }
                    }
                }
            }
            footer { class: "metadata-footer metadata-delete-footer",
                Button { r#type: "button", variant: ButtonVariant::Ghost, disabled: saving(),
                    onclick: move |_| on_cancel.call(()),
                    "Cancel"
                }
                Button { r#type: "button", variant: ButtonVariant::Destructive,
                    disabled: saving() || conflict,
                    onclick: move |_| async move {
                        if *saving.peek() || conflict { return; }
                        let Some((revision, connection)) = app.snapshot() else { return; };
                        saving.set(true);
                        error.set(None);
                        let result = app.check(revision,
                            connection.delete_catalog_entity(kind, id, metadata.version).await);
                        if revision != *app.revision.peek() { return; }
                        saving.set(false);
                        match result {
                            Ok(()) => {
                                toast.success("Deleted from library".into(), ToastOptions::new());
                                let browse = crate::catalog::BrowseQuery::default();
                                navigator.push(match kind {
                                    EntityKind::Artist => Route::Artists { browse },
                                    EntityKind::Release => Route::Releases { browse },
                                    EntityKind::Recording => Route::Tracks { browse },
                                });
                            }
                            Err(failure) => error.set(Some(edit_error(&failure))),
                        }
                    },
                    "Delete from library"
                }
            }
        }
    }
}

#[component]
fn ManualMetadata(
    kind: EntityKind,
    id: i64,
    metadata: CatalogMetadata,
    artists: Vec<Artist>,
    mut saving: Signal<bool>,
    on_saved: EventHandler<()>,
    on_reload: EventHandler<()>,
    on_delete: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let mut draft = use_signal(|| metadata.clone());
    let original_genres: Vec<_> = metadata
        .genres
        .iter()
        .cloned()
        .map(genres::Choice::Existing)
        .collect();
    let selected_genres = use_signal(|| original_genres.clone());
    let restore_genres = use_signal(|| false);
    let credits = use_signal(|| {
        metadata
            .artist_ids
            .iter()
            .map(|&id| CatalogChoice {
                id: Some(id),
                name: artists
                    .iter()
                    .find(|artist| artist.id == id)
                    .map_or_else(
                        || format!("Artist #{id}"),
                        |artist| artist.name.clone(),
                    ),
            })
            .collect::<Vec<_>>()
    });
    let original_placements: Vec<_> = metadata
        .placements
        .iter()
        .flatten()
        .map(placements::PlacementDraft::from)
        .collect();
    let release_draft = use_signal(|| original_placements.clone());
    let mut error = use_signal(|| None::<(String, bool)>);
    let mut change = draft();
    change.name = change.name.trim().to_owned();
    if credits.read().iter().any(|artist| artist.id.is_none()) {
        change.artist_ids.clear();
        change.artist_credits =
            Some(credits.read().iter().map(CatalogChoice::credit).collect());
    } else {
        change.artist_ids = credits
            .read()
            .iter()
            .filter_map(|artist| artist.id)
            .collect();
    }
    change.placements = None;
    if *release_draft.read() != original_placements {
        change.release_edits = Some(
            release_draft
                .read()
                .iter()
                .map(placements::PlacementDraft::edit)
                .collect(),
        );
    }
    let genres_changed = *selected_genres.read() != original_genres;
    change.genre_edit = if restore_genres() {
        (metadata.genre_mode == GenreMode::Manual)
            .then_some(GenreEdit::FileTags)
    } else if genres_changed {
        Some(GenreEdit::Manual {
            genres: selected_genres
                .read()
                .iter()
                .map(genres::Choice::selection)
                .collect(),
        })
    } else {
        None
    };
    let mut baseline = metadata.clone();
    baseline.placements = None;
    let conflict =
        error.read().as_ref().is_some_and(|(_, conflict)| *conflict);
    let can_save = change != baseline && !change.name.is_empty() && !conflict;

    let description = || {
        rsx! {
            label { r#for: "catalog-description", "Description" }
            textarea {
                id: "catalog-description", rows: "4", maxlength: "4000",
                disabled: saving(),
                value: draft.read().description.clone().unwrap_or_default(),
                oninput: move |event: FormEvent| {
                    draft.write().description = Some(event.value());
                },
            }
        }
    };
    rsx! {
        div { class: "metadata-panel-body",
            form { id: "metadata-details-form", class: "metadata-fields",
                onsubmit: move |event: FormEvent| {
                    event.prevent_default();
                    if !can_save || *saving.peek() { return; }
                    let Some((revision, connection)) = app.snapshot() else { return };
                    let input = change.clone();
                    saving.set(true);
                    error.set(None);
                    spawn(async move {
                        let result = app.check(revision, connection.correct_metadata(kind, id, &input).await);
                        if revision != *app.revision.peek() { return; }
                        saving.set(false);
                        match result {
                            Ok(_) => on_saved.call(()),
                            Err(error_value) => error.set(Some(edit_error(&error_value))),
                        }
                    });
                },
                div { class: "metadata-title-row",
                    div { class: "metadata-fields",
                        label { r#for: "metadata-name", if kind == EntityKind::Artist { "Name" } else { "Title" } }
                        Input { id: "metadata-name", value: draft.read().name.clone(),
                            disabled: saving(), required: true, maxlength: "255",
                            oninput: move |event: FormEvent| draft.write().name = event.value(),
                        }
                    }
                    if kind == EntityKind::Recording {
                        div { class: "metadata-fields metadata-title-year",
                            label { r#for: "metadata-first-release-year", "First release year" }
                            Input { id: "metadata-first-release-year", r#type: "number", min: "1", max: "9999",
                                disabled: saving(),
                                value: draft.read().first_release_year.map(|year| year.to_string()).unwrap_or_default(),
                                oninput: move |event: FormEvent| draft.write().first_release_year = event.value().parse().ok(),
                            }
                        }
                    } else if kind == EntityKind::Release {
                        div { class: "metadata-fields metadata-title-year",
                            label { r#for: "metadata-release-year", "Release year" }
                            Input { id: "metadata-release-year", r#type: "number", min: "1", max: "9999",
                                disabled: saving(),
                                value: draft.read().release_year.map(|year| year.to_string()).unwrap_or_default(),
                                oninput: move |event: FormEvent| draft.write().release_year = event.value().parse().ok(),
                            }
                        }
                    }
                }
                if kind == EntityKind::Release {
                    label { r#for: "metadata-release-kind", "Release type" }
                    ReleaseTypeSelect { draft, disabled: saving }
                }
                if kind == EntityKind::Artist {
                    {description()}
                }
                if kind != EntityKind::Artist {
                    ArtistCredits { credits, disabled: saving() }
                }
                if kind == EntityKind::Recording {
                    placements::PlacementEditor { placements: release_draft, disabled: saving() }
                }
                genres::GenreEditor {
                    selected: selected_genres, restore: restore_genres,
                    automatic: metadata.genre_mode == GenreMode::FileTags && !genres_changed,
                    can_restore: kind == EntityKind::Recording
                        && (metadata.genre_mode == GenreMode::Manual || genres_changed),
                    disabled: saving(),
                }
                if kind == EntityKind::Release {
                    {description()}
                }
                if kind == EntityKind::Recording {
                    ReviewStatus {
                        confirmed: draft.read().confirmed.unwrap_or(false), disabled: saving(),
                        on_change: move |checked| draft.write().confirmed = Some(checked),
                    }
                }
                if let Some((text, conflict)) = error() {
                    EditError { text, conflict, on_reload }
                }
            }
        }
        MetadataFooter { saving: saving(), on_delete,
            Button { r#type: "submit", form: "metadata-details-form",
                disabled: !can_save || saving(),
                "Save changes"
            }
        }
    }
}

/// Show the catalog verification state and its administrator control.
#[component]
pub(crate) fn ReviewStatus(
    confirmed: bool,
    disabled: bool,
    on_change: EventHandler<bool>,
) -> Element {
    rsx! {
        div { class: "metadata-review-status",
            div {
                strong { "Review status" }
                span { class: "muted",
                    if confirmed { "Confirmed" } else { "Needs review" }
                }
            }
            Switch {
                aria_label: "Mark as confirmed", checked: Some(confirmed),
                disabled, on_checked_change: on_change,
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct CatalogChoice {
    id: Option<i64>,
    name: String,
}

impl CatalogChoice {
    /// Convert a suggested import credit into a picker selection.
    pub(crate) fn from_import(credit: &ImportCredit, entity: &str) -> Self {
        match credit {
            ImportCredit::Existing { id, name } => Self {
                id: Some(*id),
                name: name
                    .clone()
                    .unwrap_or_else(|| format!("{entity} #{id}")),
            },
            ImportCredit::Named { name } => Self {
                id: None,
                name: name.clone(),
            },
        }
    }

    /// Display name selected or suggested for this credit.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// Build the selected ID or deferred creation request.
    pub(crate) fn credit(&self) -> ImportCredit {
        match self.id {
            Some(id) => ImportCredit::Existing { id, name: None },
            None => ImportCredit::Named {
                name: self.name.clone(),
            },
        }
    }
}

#[component]
pub(crate) fn ArtistCredits(
    mut credits: Signal<Vec<CatalogChoice>>,
    disabled: bool,
) -> Element {
    rsx! {
        fieldset { class: "metadata-fields placement-editor", disabled,
            legend { "Artists" }
            if !credits.read().is_empty() {
                ul { class: "metadata-credit-list",
                    for (index, artist) in credits.read().iter().enumerate() {
                        li {
                            span { "{artist.name}" }
                            if artist.id.is_none() { small { class: "metadata-new-label", "New" } }
                            RemoveChoice {
                                name: artist.name.clone(),
                                on_remove: move |_| { credits.write().remove(index); },
                            }
                        }
                    }
                }
            }
            ChoicePicker {
                kind: ChoiceKind::Artist, disabled: disabled || credits.read().len() >= 100,
                selected: credits(),
                on_pick: move |artist: CatalogChoice| {
                    let mut credits = credits.write();
                    if let Some(suggested) = credits.iter_mut().find(|entry| {
                        entry.id.is_none() && picker::same_choice(entry, &artist)
                    }) {
                        *suggested = artist;
                    } else {
                        credits.push(artist);
                    }
                },
            }
        }
    }
}

#[component]
fn LookupMetadata(
    kind: EntityKind,
    id: i64,
    metadata: CatalogMetadata,
    artist_name: String,
    mut saving: Signal<bool>,
    on_saved: EventHandler<()>,
    on_reload: EventHandler<()>,
    on_delete: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let can_lookup = app.snapshot().is_some_and(|(_, connection)| {
        connection.capabilities().metadata_enabled
    });
    let saved_id = metadata.mbid.clone();
    let mut input = use_signal(|| {
        saved_id.clone().unwrap_or_else(|| {
            if can_lookup {
                metadata.name.clone()
            } else {
                String::new()
            }
        })
    });
    let mut artist = use_signal(move || artist_name);
    let mut searching = use_signal(|| false);
    let mut found = use_signal(|| None::<Vec<MetadataCandidate>>);
    let mut selected = use_signal(|| None::<i64>);
    let mut import_name = use_signal(|| false);
    let mut import_credits = use_signal(|| false);
    let mut import_year = use_signal(|| false);
    let mut error = use_signal(|| None::<(String, bool)>);
    let mut identifying = use_signal(|| false);
    let can_identify = kind == EntityKind::Recording
        && app.snapshot().is_some_and(|(_, connection)| {
            connection.capabilities().acoustid_enabled
        });
    let lookup = use_callback(move |by_audio: bool| {
        if *searching.peek() || *saving.peek() {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        let input = input().trim().to_owned();
        let artist = artist().trim().to_owned();
        identifying.set(by_audio);
        searching.set(true);
        error.set(None);
        found.set(None);
        selected.set(None);
        import_name.set(false);
        import_credits.set(false);
        import_year.set(false);
        spawn(async move {
            let lookup = if by_audio {
                MetadataLookup::Fingerprint
            } else if looks_like_mbid(&input) {
                MetadataLookup::MusicBrainzId(&input)
            } else {
                let title = (!input.is_empty()).then_some(input.as_str());
                if kind == EntityKind::Recording && !artist.is_empty() {
                    MetadataLookup::RecordingByArtist {
                        title,
                        artist: &artist,
                    }
                } else {
                    MetadataLookup::Name(title)
                }
            };
            let result = app.check(
                revision,
                connection.start_metadata_lookup(kind, id, lookup).await,
            );
            let result = match result {
                Ok(job) => loop {
                    let result = app.check(
                        revision,
                        connection.metadata_job(job.id).await,
                    );
                    if matches!(&result, Ok(details) if details.job.status == MetadataJobStatus::Running)
                    {
                        TimeoutFuture::new(1_000).await;
                    } else {
                        break result;
                    }
                },
                Err(error_value) => Err(error_value),
            };
            if revision != *app.revision.peek() {
                return;
            }
            searching.set(false);
            match result {
                Ok(details)
                    if details.job.status == MetadataJobStatus::Completed =>
                {
                    found.set(Some(
                        details
                            .candidates
                            .into_iter()
                            .filter(|item| {
                                item.state == "pending"
                                    && item.proposal.mbid.is_some()
                            })
                            .collect(),
                    ));
                }
                Ok(details) => error.set(Some((
                    details.job.message.unwrap_or_else(|| {
                        "Metadata lookup did not finish.".to_owned()
                    }),
                    false,
                ))),
                Err(error_value) => {
                    error.set(Some((message(&error_value), false)))
                }
            }
        });
    });
    let candidate_id = input.read().trim().to_owned();
    let can_unlink = saved_id.is_some() && candidate_id.is_empty();
    let can_link = looks_like_mbid(&candidate_id)
        && saved_id.as_deref() != Some(candidate_id.as_str());
    let saved_link =
        saved_id.as_deref().and_then(|id| musicbrainz_url(kind, id));
    let mut correction = metadata.clone();
    correction.placements = None;
    let save_id = use_callback(move |mbid: Option<String>| {
        if *saving.peek()
            || *searching.peek()
            || error.peek().as_ref().is_some_and(|(_, conflict)| *conflict)
        {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        let mut correction = correction.clone();
        correction.mbid = mbid;
        saving.set(true);
        error.set(None);
        spawn(async move {
            let result = app.check(
                revision,
                connection.correct_metadata(kind, id, &correction).await,
            );
            if revision != *app.revision.peek() {
                return;
            }
            saving.set(false);
            match result {
                Ok(_) => on_saved.call(()),
                Err(error_value) => error.set(Some(edit_error(&error_value))),
            }
        });
    });
    let selection = selected();
    let can_import_credits = kind != EntityKind::Artist
        && found.read().as_ref().is_some_and(|items| {
            items.iter().any(|item| {
                Some(item.id) == selection && !item.proposal.artists.is_empty()
            })
        });

    let candidate_year = found.read().as_ref().and_then(|items| {
        let item = items.iter().find(|item| Some(item.id) == selection)?;
        item.proposal.recording_context.as_ref()?.first_release_year
    });
    rsx! {
        div { class: "metadata-panel-body metadata-fields",
            if can_unlink {
                p { class: "muted", role: "status",
                    "The MusicBrainz link will be removed when you save."
                }
            } else if let Some(url) = saved_link {
                div { class: "metadata-musicbrainz-link",
                    a { class: "recording-musicbrainz-link", href: url,
                        target: "_blank", rel: "noopener noreferrer",
                        "Open on MusicBrainz"
                        ExternalLink { size: ".875rem" }
                    }
                    Button { r#type: "button", variant: ButtonVariant::Ghost,
                        disabled: searching() || saving(),
                        onclick: move |_| {
                            input.set(String::new());
                            selected.set(None);
                            found.set(None);
                        },
                        "Clear link"
                    }
                }
            }
            form { class: "metadata-fields",
                onsubmit: move |event: FormEvent| {
                    event.prevent_default();
                    if can_lookup {lookup.call(false);}
                },
                label { r#for: "metadata-lookup-query",
                    if can_lookup {"Name or MusicBrainz ID"} else {"MusicBrainz ID"}
                }
                Input { id: "metadata-lookup-query", r#type: "search", maxlength: "255",
                    value: input(), disabled: searching() || saving(),
                    oninput: move |event: FormEvent| {
                        input.set(event.value());
                        selected.set(None);
                        found.set(None);
                    },
                }
                if can_lookup && kind == EntityKind::Recording {
                    label { r#for: "metadata-lookup-artist", "Artist (optional)" }
                    Input { id: "metadata-lookup-artist", r#type: "search", maxlength: "255",
                        value: artist(), disabled: searching() || saving() || looks_like_mbid(input().trim()),
                        oninput: move |event: FormEvent| artist.set(event.value()),
                    }
                }
                if can_lookup {
                    div { class: "metadata-lookup-actions",
                        if can_identify {
                            Button { r#type: "button", variant: ButtonVariant::Outline,
                                disabled: searching() || saving(),
                                onclick: move |_| lookup.call(true),
                                AudioLines { size: "1rem" }
                                "Identify by audio"
                            }
                        }
                        Button { r#type: "submit",
                            disabled: searching() || saving(),
                            Search { size: "1rem" }
                            if looks_like_mbid(input.read().trim()) { "Look up ID" }
                            else { "Search" }
                        }
                    }
                } else {
                    small { class: "muted", "Online search is disabled. You can still link an ID manually." }
                }
            }
            if searching() {
                span { role: "status", class: "picks-loading",
                    span { class: "picks-spinner", aria_hidden: "true",
                        LoaderCircle { size: "1rem" }
                    }
                    if identifying() { "Identifying audio…" }
                    else { "Searching MusicBrainz…" }
                }
            }
            if let Some(items) = found.read().as_ref() {
                if items.is_empty() {
                    p { class: "muted",
                        if identifying() { "No audio matches found. Try searching by name." }
                        else { "No matches found. Try a different name or a MusicBrainz ID." }
                    }
                } else {
                    ul { class: "metadata-candidates", aria_label: "MusicBrainz matches",
                        for item in items {
                            li { key: "{item.id}", class: "metadata-candidate-row",
                                CandidateChoice { item: item.id, name: item.proposal.name.clone(),
                                    description: item.proposal.description.clone(),
                                    recording_context: item.proposal.recording_context.clone(),
                                    mbid: item.proposal.mbid.clone(),
                                    credits: item.proposal.artists.iter().map(|artist| artist.name.as_str())
                                        .collect::<Vec<_>>().join(", "),
                                    selected: selection == Some(item.id), disabled: saving(),
                                    on_select: move |id| {
                                        selected.set(Some(id));
                                        import_name.set(false);
                                        import_credits.set(false);
                                        import_year.set(false);
                                    },
                                }
                                if let Some(url) = item.proposal.mbid.as_deref().and_then(|mbid| musicbrainz_url(kind, mbid)) {
                                    a { class: "metadata-candidate-link",
                                        href: url, target: "_blank", rel: "noopener noreferrer",
                                        aria_label: "Open on MusicBrainz (new tab)",
                                        title: "Open on MusicBrainz (new tab)",
                                        span { aria_hidden: "true", ExternalLink { size: "1rem" } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if selection.is_some() {
                div { class: "metadata-apply",
                    label {
                        Checkbox { checked: if import_name() { CheckboxState::Checked } else { CheckboxState::Unchecked },
                            disabled: saving(),
                            on_checked_change: move |state: CheckboxState| import_name.set(state == CheckboxState::Checked),
                        }
                        "Use the MusicBrainz name"
                    }
                    if can_import_credits {
                        label {
                            Checkbox { checked: if import_credits() { CheckboxState::Checked } else { CheckboxState::Unchecked },
                            disabled: saving(),
                                on_checked_change: move |state: CheckboxState| import_credits.set(state == CheckboxState::Checked),
                            }
                            "Use the MusicBrainz artist credits"
                        }
                    }
                    if let Some(year) = candidate_year {
                        label {
                            Checkbox { checked: if import_year() { CheckboxState::Checked } else { CheckboxState::Unchecked },
                                disabled: saving(),
                                on_checked_change: move |state: CheckboxState| import_year.set(state == CheckboxState::Checked),
                            }
                            "Use first release year ({year})"
                        }
                    }
                }
            }
            if let Some((text, conflict)) = error() {
                EditError { text, conflict, on_reload }
            }
        }
        MetadataFooter { saving: saving(), on_delete,
            if (can_link || can_unlink) && selection.is_none() {
                Button { r#type: "button",
                    disabled: searching() || saving()
                        || error.read().as_ref().is_some_and(|(_, conflict)| *conflict),
                    onclick: move |_| save_id.call(can_link.then(|| candidate_id.clone())),
                    if can_unlink { "Save changes" } else { "Save ID" }
                }
            } else {
            Button { r#type: "button",
                disabled: selection.is_none() || searching() || saving()
                    || error.read().as_ref().is_some_and(|(_, conflict)| *conflict),
                onclick: move |_| async move {
                    if *saving.peek() { return; }
                    let Some(candidate) = selection else { return; };
                    let Some((revision, connection)) = app.snapshot() else { return; };
                    saving.set(true);
                    error.set(None);
                    let options = ApplyMetadata {
                        version: metadata.version,
                        first_release_year: candidate_year.is_some() && import_year(),
                        name: import_name(),
                        credits: can_import_credits && import_credits(),
                    };
                    let result = app.check(revision, connection.apply_metadata(candidate, &options).await);
                    if revision != *app.revision.peek() { return; }
                    saving.set(false);
                    match result {
                        Ok(_) => on_saved.call(()),
                        Err(error_value) => error.set(Some(edit_error(&error_value))),
                    }
                },
                "Save changes"
            }
            }
        }
    }
}

#[component]
fn CandidateChoice(
    item: i64,
    name: Option<String>,
    description: Option<String>,
    recording_context: Option<RecordingContext>,
    mbid: Option<String>,
    credits: String,
    selected: bool,
    disabled: bool,
    on_select: EventHandler<i64>,
) -> Element {
    let length = duration(
        recording_context
            .as_ref()
            .and_then(|context| context.duration_ms),
    );
    rsx! {
        Button {
            class: "metadata-candidate",
            variant: ButtonVariant::Ghost,
            "data-size": "content",
            aria_pressed: selected, disabled,
            onclick: move |_| on_select.call(item),
            strong { {name.as_deref().unwrap_or("MusicBrainz match")} }
            if !credits.is_empty() || length.is_some() {
                span {
                    "{credits}"
                    if let Some(length) = length {
                        if !credits.is_empty() { " · " }
                        span { class: "muted", "{length}" }
                    }
                }
            }
            if let Some(description) = description {
                span { class: "muted", "{description}" }
            }
            if let Some(context) = recording_context
                && !context.releases.is_empty()
            {
                span { class: "metadata-candidate-releases",
                    for release in context.releases {
                        span { class: "metadata-candidate-release",
                            "{release.title}"
                            if let Some(year) = release.year { " · {year}" }
                            if let Some(country) = release.country {
                                if country == "XW" { " · Worldwide" }
                                else { " · {country}" }
                            }
                        }
                    }
                }
            }
            if let Some(mbid) = mbid { small { "{mbid}" } }
        }
    }
}

#[component]
fn EditError(
    text: String,
    conflict: bool,
    on_reload: EventHandler<()>,
) -> Element {
    rsx! {
        p { role: "alert", class: "error", "{text}" }
        if conflict {
            Button { r#type: "button", variant: ButtonVariant::Outline,
                onclick: move |_| on_reload.call(()),
                "Reload metadata"
            }
        }
    }
}

/// Build a canonical MusicBrainz page URL for a valid entity UUID.
pub(crate) fn musicbrainz_url(kind: EntityKind, mbid: &str) -> Option<String> {
    let entity = match kind {
        EntityKind::Artist => "artist",
        EntityKind::Release => "release",
        EntityKind::Recording => "recording",
    };
    looks_like_mbid(mbid)
        .then(|| format!("https://musicbrainz.org/{entity}/{mbid}"))
}

fn looks_like_mbid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, byte)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn edit_error(error: &Error) -> (String, bool) {
    if error.is_conflict() {
        (
            "Metadata changed. Reload the latest version before saving."
                .into(),
            true,
        )
    } else {
        (message(error), false)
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
