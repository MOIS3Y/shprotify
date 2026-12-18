//! Administrator confirmation and retention presets for native job reports.

use crate::i18n::tr;
use std::collections::HashSet;

use dioxus::prelude::*;
use dioxus_icons::lucide::Trash2;
use dioxus_primitives::{
    toast::{ToastOptions, use_toast},
    toggle_group::{ToggleGroup, ToggleItem},
};

use crate::{
    controls::{
        alert_dialog::ConfirmDialog,
        button::{Button, ButtonVariant},
    },
    session::AppState,
};

use super::error_message;

const RETENTION_DAYS: [u32; 3] = [7, 30, 90];

/// Render the database's UTC timestamp in the browser's local time zone.
pub(super) fn started_at(timestamp: &str) -> Element {
    let milliseconds =
        js_sys::Date::parse(&format!("{}Z", timestamp.replacen(' ', "T", 1)));
    if !milliseconds.is_finite() {
        return rsx! { "{timestamp}" };
    }
    let (local, utc) =
        crate::history::displayed_date((milliseconds / 1_000.0) as i64);

    rsx! { time { datetime: "{utc}", title: "{utc}", "{local}" } }
}

/// Confirm the retention window before removing completed job records.
#[component]
pub(super) fn ClearOldRuns(
    audio_analysis: bool,
    on_cleared: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let toast = use_toast();
    let mut open = use_signal(|| false);
    let mut busy = use_signal(|| false);
    let mut selection = use_signal(|| 1usize);
    let pressed = use_memo(move || Some(HashSet::from([selection()])));
    let days = RETENTION_DAYS[selection()];
    let kind = if audio_analysis {
        tr("admin-audio-analysis")
    } else {
        tr("admin-scan")
    };

    rsx! {
        div { class: "job-history-actions",
            Button {
                variant: ButtonVariant::Outline,
                disabled: busy(),
                onclick: move |_| open.set(true),
                Trash2 { size: "1rem" }
                {tr("admin-clear-old-runs")}
            }
        }
        ConfirmDialog {
            open: open(),
            on_open_change: move |visible| open.set(visible),
            title: tr("admin-clear-old-runs").to_owned(),
            description: crate::i18n::msg!("admin-cleanup","kind"=>kind,"days"=>days),
            action_label: tr("admin-clear-old-runs").to_owned(),
            content: rsx! {
                ToggleGroup {
                    class: "catalog-layout job-history-retention",
                    role: "group", aria_label: tr("admin-report-age"),
                    horizontal: true, pressed,
                    on_pressed_change: move |items: HashSet<usize>| {
                        if let Some(index) = (0..RETENTION_DAYS.len())
                            .find(|&index| index != selection() && items.contains(&index))
                        {
                            selection.set(index);
                        }
                    },
                    for (index, days) in RETENTION_DAYS.into_iter().enumerate() {
                        ToggleItem { index, {crate::i18n::msg!("player-days","count"=>days)} }
                    }
                }
            },
            on_confirm: move |_| async move {
                if *busy.peek() {
                    return;
                }
                let Some((revision, connection)) = app.snapshot() else {
                    return;
                };
                busy.set(true);
                let result = if audio_analysis {
                    connection.clear_audio_analysis_history(days).await
                } else {
                    connection.clear_library_scan_history(days).await
                };
                let result = app.check(revision, result);
                if revision != *app.revision.peek() {
                    return;
                }
                busy.set(false);
                match result {
                    Ok(report) => {
                        let message = match report.deleted {
                            0 => tr("admin-no-old-reports-to-clear").to_owned(),
                            1 => tr("admin-cleared-1-old-report").to_owned(),
                            count => crate::i18n::msg!("admin-deleted","count"=>count),
                        };
                        toast.success(message, ToastOptions::new());
                        on_cleared.call(());
                    }
                    Err(error) => {
                        toast.error(
                            tr("admin-could-not-clear-old-runs").into(),
                            ToastOptions::new().description(error_message(&error)),
                        );
                    }
                }
            },
        }
    }
}
