//! Administrative catalog edits and confirmation of MusicBrainz matches.

mod artwork;
pub(crate) mod genres;
mod lookup;
mod picker;
pub(crate) mod placements;

use crate::i18n::tr;
use dioxus::prelude::*;
use dioxus_icons::lucide::{Check, ChevronDown, Pencil, Trash2, X};
use dioxus_primitives::{
    dialog::{DialogContent, DialogRoot, DialogTitle},
    select::{
        Select, SelectItemIndicator, SelectList, SelectOption, SelectTrigger,
    },
    tabs::{TabContent, TabList, TabTrigger, Tabs},
    toast::{ToastOptions, use_toast},
};
use lookup::LookupMetadata;
use picker::{ChoiceKind, ChoicePicker, RemoveChoice};
use shprotify_core::{
    Artist, AudioFile, CatalogMetadata, EntityKind, Error, Genre, GenreEdit,
    GenreMode, ImportCredit,
};

use crate::{
    Route,
    catalog::{query_view, use_catalog},
    controls::{
        button::{Button, ButtonVariant},
        input::Input,
        switch::Switch,
    },
    session::AppState,
};

#[css_module("/src/controls/select/style.css")]
struct SelectStyles;

/// Write the selected type to the draft while displaying its friendly label.
#[component]
fn ReleaseTypeSelect(
    mut draft: Signal<CatalogMetadata>,
    disabled: ReadSignal<bool>,
) -> Element {
    const OPTIONS: [(&str, &str); 5] = [
        ("album", "library-album"),
        ("single", "library-single"),
        ("ep", "library-ep"),
        ("compilation", "library-compilation"),
        ("other", "metadata-other"),
    ];
    let selected = use_memo(move || draft.read().release_kind.clone());
    let current = selected.read();
    let label = OPTIONS
        .iter()
        .find(|(value, _)| Some(*value) == current.as_deref())
        .map_or(tr("metadata-select-release-type"), |(_, label)| tr(label));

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
                aria_label: tr("metadata-release-type"),
                for (index, (value, label)) in OPTIONS.into_iter().enumerate() {
                    SelectOption::<String> {
                        key: "{value}", class: SelectStyles::dx_select_option,
                        index, value: value.to_owned(), text_value: tr(label),
                        {tr(label)}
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
            ul { class: "genre-badges", aria_label: tr("discovery-genres"),
                for genre in genres {
                    li { key: "{genre.id}", GenreBadge { name: genre.name.clone() } }
                }
            }
        }
    }
}

/// Display one catalog genre in the same style across detail pages.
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
            aria_label: tr("library-edit-metadata"), title: tr("library-edit-metadata"),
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
                    DialogTitle { {tr("library-edit-metadata")} }
                    Button {
                        variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                        aria_label: tr("metadata-close-metadata-editor"), disabled: saving(),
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

/// Share one version across tabs. Reloading a newer version remounts
/// the editors and discards stale drafts.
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
                    TabList { class: "for-you-tabs", aria_label: tr("metadata-metadata-editor"),
                        TabTrigger { value: "manual", index: 0usize, {tr("metadata-details")} }
                        TabTrigger { value: "lookup", index: 1usize, "MusicBrainz" }
                        TabTrigger { value: "artwork", index: 2usize, {tr("metadata-artwork")} }
                    }
                    TabContent { class: "metadata-panel", value: "manual", index: 0usize,
                        ManualMetadata {
                            key: "{metadata.version}", kind, id,
                            metadata: metadata.clone(), artists, saving,
                            on_saved: move |_| on_saved.call(tr("metadata-metadata-saved").into()),
                            on_reload: reload, on_delete,
                        }
                    }
                    TabContent { class: "metadata-panel", value: "lookup", index: 1usize,
                        LookupMetadata {
                            key: "{metadata.version}", kind, id,
                            metadata: metadata.clone(), saving, artist_name,
                            on_saved: move |_| on_saved.call(tr("metadata-metadata-saved").into()),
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

/// Keep destructive actions separate from the current tab’s save button.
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
                {tr("metadata-delete-from-library")}
            }
            {children}
        }
    }
}

/// Confirm deletion against the version loaded by the editor.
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
                        {crate::i18n::msg!("metadata-delete-confirm","name"=>metadata.name.as_str())}
                    }
                    p { {tr("metadata-audio-files-stay-on-disk")} }
                    if kind == EntityKind::Recording {
                        p { {tr("metadata-listening-history-is-kept-this-track")} }
                    }
                    if let Some((text, conflict)) = error() {
                        EditError { text, conflict, on_reload }
                    }
                }
            }
            footer { class: "metadata-footer metadata-delete-footer",
                Button { r#type: "button", variant: ButtonVariant::Ghost, disabled: saving(),
                    onclick: move |_| on_cancel.call(()),
                    {tr("account-cancel")}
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
                                toast.success(tr("metadata-deleted-from-library").into(), ToastOptions::new());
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
                    {tr("metadata-delete-from-library")}
                }
            }
        }
    }
}

/// Build the correction from draft fields, credits and release placements.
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
                        || format!("{} #{id}", tr("library-artist")),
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
            label { r#for: "catalog-description", {tr("metadata-description")} }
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
                        label { r#for: "metadata-name", if kind == EntityKind::Artist { {tr("library-name")} } else { {tr("library-title")} } }
                        Input { id: "metadata-name", value: draft.read().name.clone(),
                            disabled: saving(), required: true, maxlength: "255",
                            oninput: move |event: FormEvent| draft.write().name = event.value(),
                        }
                    }
                    if kind == EntityKind::Recording {
                        div { class: "metadata-fields metadata-title-year",
                            label { r#for: "metadata-first-release-year", {tr("imports-first-release-year")} }
                            Input { id: "metadata-first-release-year", r#type: "number", min: "1", max: "9999",
                                disabled: saving(),
                                value: draft.read().first_release_year.map(|year| year.to_string()).unwrap_or_default(),
                                oninput: move |event: FormEvent| draft.write().first_release_year = event.value().parse().ok(),
                            }
                        }
                    } else if kind == EntityKind::Release {
                        div { class: "metadata-fields metadata-title-year",
                            label { r#for: "metadata-release-year", {tr("player-release-year")} }
                            Input { id: "metadata-release-year", r#type: "number", min: "1", max: "9999",
                                disabled: saving(),
                                value: draft.read().release_year.map(|year| year.to_string()).unwrap_or_default(),
                                oninput: move |event: FormEvent| draft.write().release_year = event.value().parse().ok(),
                            }
                        }
                    }
                }
                if kind == EntityKind::Release {
                    label { r#for: "metadata-release-kind", {tr("metadata-release-type")} }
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
                {tr("account-save-changes")}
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
                strong { {tr("metadata-review-status")} }
                span { class: "muted",
                    if confirmed { {tr("library-confirmed")} } else { {tr("metadata-needs-review")} }
                }
            }
            Switch {
                aria_label: tr("metadata-mark-as-confirmed"), checked: Some(confirmed),
                disabled, on_checked_change: on_change,
            }
        }
    }
}

/// A linked catalog ID or a proposed name to resolve when saving.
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

/// Preserve credit order when replacing a suggested name with a match.
#[component]
pub(crate) fn ArtistCredits(
    mut credits: Signal<Vec<CatalogChoice>>,
    disabled: bool,
) -> Element {
    rsx! {
        fieldset { class: "metadata-fields placement-editor", disabled,
            legend { {tr("nav-artists")} }
            if !credits.read().is_empty() {
                ul { class: "metadata-credit-list",
                    for (index, artist) in credits.read().iter().enumerate() {
                        li {
                            span { "{artist.name}" }
                            if artist.id.is_none() { small { class: "metadata-new-label", {tr("metadata-new")} } }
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

/// Offer a reload when a newer edit invalidates this draft.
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
                {tr("metadata-reload-metadata")}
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

/// Check UUID syntax locally before treating search input as an ID.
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

/// Pair the display message with the option to reload a stale draft.
fn edit_error(error: &Error) -> (String, bool) {
    if error.is_conflict() {
        (
            tr("metadata-metadata-changed-reload-the-latest-version").into(),
            true,
        )
    } else {
        (message(error), false)
    }
}

/// Prefer details supplied by the catalog API when available.
fn message(error: &Error) -> String {
    if let Error::Http(response) = error
        && let Some(message) = response.message()
    {
        return message.to_owned();
    }
    error.to_string()
}
