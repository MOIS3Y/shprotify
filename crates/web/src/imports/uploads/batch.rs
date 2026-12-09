//! Browser upload queue backed by individually owned import jobs.

use dioxus::{html::FileData, prelude::*};
use dioxus_icons::lucide::{ClipboardCheck, RotateCw, Trash2, Upload};
use dioxus_primitives::checkbox::CheckboxState;
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    Connection, ImportCredit, ImportFormat, ImportJob, ImportSource,
    ImportStatus, SaveImport,
};
use wasm_bindgen::JsCast;

use crate::{
    audio_details::file_size,
    controls::{
        button::{Button, ButtonVariant},
        checkbox::Checkbox,
    },
    history::displayed_date,
    session::AppState,
};

use super::{
    super::{
        DownloadSpinner, ImportSourceIcon, ImportState, POLL_MS,
        error_message, review::ReviewFlow,
    },
    UploadCard,
};

const PARALLEL_UPLOADS: usize = 2;

enum State {
    Queued,
    Uploading,
    Checking,
    Ready(i64, Option<SaveImport>),
    Saving,
    Discarding,
    Finished(ImportJob),
    Failed,
}

struct Row {
    name: String,
    file: Option<FileData>,
    selected: bool,
    received: bool,
    started_at: Option<i64>,
    state: State,
    error: Option<String>,
}

impl Row {
    fn is_active(&self) -> bool {
        matches!(
            self.state,
            State::Queued
                | State::Uploading
                | State::Checking
                | State::Saving
                | State::Discarding
        )
    }

    fn can_select(&self) -> bool {
        matches!(self.state, State::Ready(..))
    }

    fn is_duplicate(&self) -> bool {
        matches!(&self.state, State::Finished(job)
            if job.status == ImportStatus::Completed
                && job.message.as_deref() == Some("Already in library"))
    }
}

#[component]
pub(super) fn BatchUpload(
    limit: u64,
    on_changed: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let mut rows = use_signal(Vec::<Row>::new);
    let mut review_id = use_signal(|| None::<i64>);
    let mut reviewing = use_signal(|| None::<usize>);
    let items = rows.read();
    let busy = items.iter().any(Row::is_active) || reviewing().is_some();
    let ready = items
        .iter()
        .filter(|row| matches!(row.state, State::Ready(..)))
        .count();
    let selectable = items.iter().filter(|row| row.can_select()).count();
    let selected = items
        .iter()
        .filter(|row| row.selected && row.can_select())
        .count();
    let can_save = items.iter().any(|row| {
        row.selected && matches!(row.state, State::Ready(_, Some(_)))
    });
    let added = items.iter().filter(|row| matches!(
        &row.state, State::Finished(job) if job.status == ImportStatus::Completed
    ) && !row.is_duplicate()).count();
    let duplicates = items.iter().filter(|row| row.is_duplicate()).count();
    let failed = items
        .iter()
        .filter(|row| {
            row.error.is_some()
                || matches!(&row.state, State::Finished(job)
            if matches!(job.status, ImportStatus::Failed | ImportStatus::Interrupted))
        })
        .count();
    let discarded = items
        .iter()
        .filter(|row| {
            matches!(&row.state, State::Finished(job)
        if job.status == ImportStatus::Cancelled)
        })
        .count();
    let received = items.iter().filter(|row| row.received).count();
    let processed = items
        .iter()
        .filter(|row| {
            !matches!(
                row.state,
                State::Queued | State::Uploading | State::Checking
            )
        })
        .count();
    let total = items.len();
    let limit_label = file_size(i64::try_from(limit).unwrap_or(i64::MAX));
    let can_toggle_all = !busy && selectable > 0;
    rsx! {
        UploadCard {
            div { class: "batch-upload-controls",
                label { class: "batch-upload-picker",
                    span { class: "batch-upload-label",
                        span { aria_hidden: "true", Upload { size: "1rem" } }
                        "Choose audio files"
                    }
                    input {
                        id: "batch-upload-files", r#type: "file", multiple: true,
                        accept: "audio/*,.flac,.mp3,.m4a,.aac,.wav,.ogg,.opus",
                        aria_label: "Choose audio files",
                        aria_describedby: "batch-upload-limit",
                        disabled: busy,
                        onchange: move |event| {
                            if rows.peek().iter().any(Row::is_active) { return; }
                            let Some((revision, connection)) = app.snapshot() else { return; };
                            let picked = event.files();
                            if picked.is_empty() { return; }
                            if let Some(input) = web_sys::window()
                                .and_then(|window| window.document())
                                .and_then(|document| document.get_element_by_id("batch-upload-files"))
                                .and_then(|element| element.dyn_into::<web_sys::HtmlInputElement>().ok())
                            {
                                input.set_value("");
                            }
                            let mut queues: [Vec<usize>; PARALLEL_UPLOADS] =
                                std::array::from_fn(|_| Vec::new());
                            let mut next = Vec::new();
                            for file in picked {
                                let name = file.name();
                                let error = if file.size() == 0 {
                                    Some("The file is empty.".into())
                                } else if file.size() > limit {
                                    Some(format!("Maximum file size is {}.",
                                        file_size(i64::try_from(limit).unwrap_or(i64::MAX))))
                                } else {
                                    None
                                };
                                let state = if error.is_some() {
                                    State::Failed
                                } else {
                                    let index = next.len();
                                    queues[index % PARALLEL_UPLOADS].push(index);
                                    State::Queued
                                };
                                next.push(Row { name, file: error.is_none().then_some(file),
                                    selected: false, received: false, started_at: None, state, error,
                                });
                            }
                            rows.set(next);
                            for queue in queues {
                                let connection = connection.clone();
                                spawn(async move {
                                    for index in queue {
                                        if revision != *app.revision.peek() { return; }
                                        upload(index, rows, app, revision, &connection).await;
                                    }
                                    on_changed.call(());
                                });
                            }
                        },
                    }
                }
                small { id: "batch-upload-limit", class: "muted",
                    "Up to {limit_label} per file"
                }
            }
        }
        if total > 0 {
            section { class: "scan-history batch-upload-results", aria_label: "Current uploads",
                header { class: "scan-history-header",
                    div {
                        h2 { "Current uploads" }
                        p { class: "muted", role: "status",
                            "{received}/{total} sent · {processed}/{total} processed"
                            " · {ready} ready to review · {added} added"
                            " · {duplicates} already in library · {discarded} discarded · {failed} failed"
                        }
                    }
                    div { class: "batch-upload-actions",
                        div { class: "batch-upload-select-all",
                            Checkbox {
                                id: "batch-upload-select-all",
                                disabled: !can_toggle_all,
                                checked: Some(if selectable > 0 && selected == selectable {
                                    CheckboxState::Checked
                                } else {
                                    CheckboxState::Unchecked
                                }),
                                on_checked_change: move |state: CheckboxState| {
                                    let checked = bool::from(state);
                                    for row in rows.write().iter_mut() {
                                        row.selected = checked && row.can_select();
                                    }
                                },
                            }
                            label { r#for: "batch-upload-select-all", "Select all ready files" }
                        }
                        Button {
                            variant: ButtonVariant::Outline,
                            disabled: busy || selected == 0,
                            onclick: move |_| async move {
                                discard_ready(rows, app, None).await;
                                on_changed.call(());
                            },
                            "Discard selected"
                        }
                        Button {
                            variant: ButtonVariant::Primary,
                            disabled: busy || !can_save,
                            onclick: move |_| async move {
                                save_selected(rows, app).await;
                                on_changed.call(());
                            },
                            "Save selected to library"
                        }
                    }
                }
                if processed < total {
                    progress { class: "analysis-progress", aria_label: "Files processed",
                        max: "{total}", value: "{processed}",
                    }
                }
                div { class: "table-frame download-history-frame", tabindex: "0", role: "region",
                    aria_label: "Upload results",
                    table { class: "catalog-table download-history-table batch-upload-table", role: "table",
                        thead { role: "rowgroup",
                            tr { role: "row",
                                th { scope: "col", aria_label: "Selection" }
                                th { scope: "col", "Track" }
                                th { scope: "col", "Started" }
                                th { scope: "col", "Status" }
                                th { scope: "col", "Source" }
                                th { scope: "col", "Actions" }
                            }
                        }
                        tbody { role: "rowgroup",
                            for (index, row) in items.iter().enumerate() {
                                tr { key: "{index}", role: "row",
                                    td { class: "batch-upload-selection", role: "cell",
                                        if row.can_select() {
                                            Checkbox {
                                                aria_label: "Select {row.name}",
                                                disabled: busy,
                                                checked: Some(if row.selected {
                                                    CheckboxState::Checked
                                                } else {
                                                    CheckboxState::Unchecked
                                                }),
                                                on_checked_change: move |state: CheckboxState| {
                                                    rows.write()[index].selected = bool::from(state);
                                                },
                                            }
                                        }
                                    }
                                    th { scope: "row", role: "rowheader", class: "download-title-cell",
                                        {row_title(row)}
                                    }
                                    td { role: "cell", class: "download-date-cell muted",
                                        if let Some(started) = row.started_at {
                                            {started_time(started, false)}
                                        } else { "–" }
                                    }
                                    td { role: "cell", class: "download-status-cell",
                                        div { class: "download-history-status",
                                            if let Some(started) = row.started_at {
                                                {started_time(started, true)}
                                            }
                                            {row_status(row)}
                                        }
                                        if let Some(error) = &row.error {
                                            small { class: "error", "{error}" }
                                        }
                                    }
                                    td { role: "cell", class: "download-source-cell",
                                        ImportSourceIcon { source: ImportSource::Upload }
                                    }
                                    td { role: "cell", class: "download-actions-cell",
                                        if let State::Ready(id, _) = row.state {
                                            Button { variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                                                title: "Continue review", aria_label: "Review {row.name}",
                                                disabled: busy, onclick: move |_| {
                                                    reviewing.set(Some(index));
                                                    review_id.set(Some(id));
                                                },
                                                ClipboardCheck { size: "1rem" }
                                            }
                                            Button { variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                                                title: "Discard import", aria_label: "Discard {row.name}",
                                                disabled: busy, onclick: move |_| async move {
                                                    discard_ready(rows, app, Some(index)).await;
                                                    on_changed.call(());
                                                },
                                                Trash2 { size: "1rem" }
                                            }
                                        } else if matches!(row.state, State::Failed) && row.file.is_some() {
                                            Button { variant: ButtonVariant::Ghost, "data-size": "icon-sm",
                                                title: "Retry upload", aria_label: "Retry {row.name}",
                                                disabled: busy, onclick: move |_| async move {
                                                    if rows.peek().iter().any(Row::is_active) { return; }
                                                    let Some((revision, connection)) = app.snapshot() else { return; };
                                                    upload(index, rows, app, revision, &connection).await;
                                                    on_changed.call(());
                                                },
                                                RotateCw { size: "1rem" }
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
        if review_id().is_some() {
            ReviewFlow { job_id: review_id,
                on_changed: move |_| {
                    let Some(id) = *review_id.peek() else { return; };
                    let Some(index) = *reviewing.peek() else { return; };
                    review_id.set(None);
                    spawn(async move {
                        if let Some((revision, connection)) = app.snapshot() {
                            refresh_row(index, id, rows, app, revision, &connection).await;
                        }
                        reviewing.set(None);
                        on_changed.call(());
                    });
                },
            }
        }
    }
}

async fn save_selected(mut rows: Signal<Vec<Row>>, app: AppState) {
    let Some((revision, connection)) = app.snapshot() else {
        return;
    };
    if rows.peek().iter().any(Row::is_active) {
        return;
    }
    let updates: Vec<_> = rows
        .peek()
        .iter()
        .enumerate()
        .filter_map(|(index, row)| match &row.state {
            State::Ready(id, Some(metadata)) if row.selected => {
                Some((index, *id, metadata.clone()))
            }
            _ => None,
        })
        .collect();
    {
        let mut items = rows.write();
        for (index, _, _) in &updates {
            items[*index].state = State::Saving;
            items[*index].error = None;
        }
    }
    for (index, id, metadata) in updates {
        if revision != *app.revision.peek() {
            return;
        }
        let result =
            app.check(revision, connection.save_import(id, &metadata).await);
        if revision != *app.revision.peek() {
            return;
        }
        match result {
            Ok(job) => finish_row(&mut rows.write()[index], job),
            Err(error) => {
                refresh_row(index, id, rows, app, revision, &connection).await;
                if revision != *app.revision.peek() {
                    return;
                }
                let row = &mut rows.write()[index];
                if !matches!(&row.state, State::Finished(job)
                    if job.status == ImportStatus::Completed)
                {
                    row.error = Some(error_message(&error));
                }
            }
        }
    }
}

async fn discard_ready(
    mut rows: Signal<Vec<Row>>,
    app: AppState,
    target: Option<usize>,
) {
    let Some((revision, connection)) = app.snapshot() else {
        return;
    };
    if rows.peek().iter().any(Row::is_active) {
        return;
    }
    let pending: Vec<_> = rows
        .peek()
        .iter()
        .enumerate()
        .filter_map(|(index, row)| match row.state {
            State::Ready(id, _)
                if target.map_or(row.selected, |target| target == index) =>
            {
                Some((index, id))
            }
            _ => None,
        })
        .collect();
    {
        let mut items = rows.write();
        for (index, _) in &pending {
            items[*index].state = State::Discarding;
            items[*index].error = None;
        }
    }
    for (index, id) in pending {
        if revision != *app.revision.peek() {
            return;
        }
        let result = app.check(revision, connection.cancel_import(id).await);
        if revision != *app.revision.peek() {
            return;
        }
        match result {
            Ok(job) => finish_row(&mut rows.write()[index], job),
            Err(error) => {
                refresh_row(index, id, rows, app, revision, &connection).await;
                if revision != *app.revision.peek() {
                    return;
                }
                rows.write()[index].error = Some(error_message(&error));
            }
        }
    }
}

fn finish_row(row: &mut Row, job: ImportJob) {
    row.state = State::Finished(job);
    row.selected = false;
    row.error = None;
}

async fn upload(
    index: usize,
    mut rows: Signal<Vec<Row>>,
    app: AppState,
    revision: u64,
    connection: &Connection,
) {
    let Some(file) = rows.peek()[index].file.clone() else {
        return;
    };
    let Some(blob) = file.inner().downcast_ref::<web_sys::File>().cloned()
    else {
        fail(index, rows, "Choose an audio file from your device.".into());
        return;
    };
    {
        let mut items = rows.write();
        items[index].state = State::Uploading;
        items[index].started_at = Some((js_sys::Date::now() / 1000.0) as i64);
        items[index].error = None;
    }
    let result = app.check(
        revision,
        connection
            .upload_audio_with_format(
                &file.name(),
                blob.into(),
                None,
                Some(ImportFormat::Original),
            )
            .await,
    );
    if revision != *app.revision.peek() {
        return;
    }
    match result {
        Ok(job) => {
            {
                let mut items = rows.write();
                items[index].file = None;
                items[index].received = true;
                items[index].started_at = Some(job.created_at);
                items[index].state = State::Checking;
            }
            refresh_row(index, job.id, rows, app, revision, connection).await;
        }
        Err(error) => fail(index, rows, error_message(&error)),
    }
}

async fn refresh_row(
    index: usize,
    id: i64,
    mut rows: Signal<Vec<Row>>,
    app: AppState,
    revision: u64,
    connection: &Connection,
) {
    loop {
        let result = app.check(revision, connection.import_job(id).await);
        if revision != *app.revision.peek() {
            return;
        }
        let job = match result {
            Ok(job) => job,
            Err(error) => {
                fail(index, rows, error_message(&error));
                return;
            }
        };
        if job.status.is_active() {
            rows.write()[index].state = State::Checking;
            TimeoutFuture::new(POLL_MS).await;
            continue;
        }
        if job.status == ImportStatus::Ready {
            let review =
                app.check(revision, connection.import_review(job.id).await);
            if revision != *app.revision.peek() {
                return;
            }
            let mut items = rows.write();
            let row = &mut items[index];
            match review {
                Ok(review) => {
                    row.state = State::Ready(job.id, Some(review.metadata));
                    row.error = None;
                }
                Err(error) => {
                    row.state = State::Ready(job.id, None);
                    row.error = Some(error_message(&error));
                }
            }
        } else {
            finish_row(&mut rows.write()[index], job);
        }
        return;
    }
}

fn fail(index: usize, mut rows: Signal<Vec<Row>>, error: String) {
    let mut items = rows.write();
    items[index].state = State::Failed;
    items[index].selected = false;
    items[index].error = Some(error);
}

fn row_title(row: &Row) -> Element {
    let title = match &row.state {
        State::Ready(_, Some(metadata)) => metadata.title.as_str(),
        State::Finished(job) => job.title.as_deref().unwrap_or(&row.name),
        _ => &row.name,
    };
    let credits = match &row.state {
        State::Ready(_, Some(metadata)) => metadata
            .artists
            .iter()
            .chain(
                metadata.releases.iter().map(|placement| &placement.release),
            )
            .filter_map(|credit| match credit {
                ImportCredit::Named { name } => Some(name.as_str()),
                ImportCredit::Existing { .. } => None,
            })
            .collect::<Vec<_>>()
            .join(" · "),
        _ => String::new(),
    };
    rsx! {
        "{title}"
        if !credits.is_empty() {
            span { class: "download-history-credits muted", "{credits}" }
        }
    }
}

fn started_time(started_at: i64, compact: bool) -> Element {
    let (local, utc) = displayed_date(started_at);
    let class = if compact {
        "download-mobile-date muted"
    } else {
        ""
    };
    rsx! { time { class, datetime: "{utc}", "{local}" } }
}

fn row_status(row: &Row) -> Element {
    let status = match &row.state {
        State::Queued => ImportStatus::Queued,
        State::Uploading => {
            return rsx! { DownloadSpinner { label: "Sending file…" } };
        }
        State::Checking => {
            return rsx! { DownloadSpinner { label: "Checking audio…" } };
        }
        State::Ready(..) => ImportStatus::Ready,
        State::Saving => ImportStatus::Importing,
        State::Discarding => {
            return rsx! { span { class: "scan-state", "data-status": "running", "Discarding…" } };
        }
        State::Finished(job) if job.status == ImportStatus::Cancelled => {
            return rsx! { span { class: "scan-state", "data-status": "interrupted", "Discarded" } };
        }
        State::Finished(_) if row.is_duplicate() => {
            return rsx! { span { class: "scan-state", "Already in library" } };
        }
        State::Finished(job) if job.status == ImportStatus::Completed => {
            return rsx! { span { class: "scan-state", "data-status": "completed", "Added" } };
        }
        State::Finished(job) => job.status,
        State::Failed => ImportStatus::Failed,
    };
    rsx! {
        ImportState { status, source: ImportSource::Upload }
        if let State::Finished(job) = &row.state
            && let Some(message) = &job.message
        {
            small { class: "muted", "{message}" }
        }
    }
}
