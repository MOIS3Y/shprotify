//! Per-tab recovery points and immutable, account-scoped playback reports.

use crate::i18n::tr;
use std::collections::VecDeque;

use dioxus::prelude::*;
use shprotify_core::{Connection, Error, PlaybackReport};
use wasm_bindgen::prelude::*;
use web_sys::Storage;

use super::Player;

/// Only finalized events are shared. Concurrent tabs may submit the same
/// event, but cannot overwrite each other's pending reports.
#[derive(Default)]
pub(super) struct Reports {
    pending: VecDeque<PlaybackReport>,
    storage: Option<Storage>,
    draft: Option<(Storage, String)>,
    key: String,
}

impl Drop for Reports {
    fn drop(&mut self) {
        if let Some((_, key)) = &self.draft {
            release_draft(key);
        }
    }
}

impl Reports {
    /// Scope local recovery keys to the signed-in account.
    pub(super) fn new(account: i64) -> Self {
        let Some(window) = web_sys::window() else {
            return Self::default();
        };
        let key = format!("shprotify.playback-reports.{account}");
        Self {
            storage: window.local_storage().ok().flatten(),
            draft: window
                .session_storage()
                .ok()
                .flatten()
                .map(|session| (session, key.clone())),
            key,
            pending: VecDeque::new(),
        }
    }

    /// Merge saved events and the previous draft without repeating event IDs.
    fn restore(&mut self, draft: Option<String>) {
        if let Some((session, key)) = &self.draft
            && let Some(report) = read(session, key)
        {
            self.push(report);
        }
        let Some(storage) = &self.storage else { return };
        if let Some(key) = draft {
            self.draft = Some((storage.clone(), key));
        }
        let prefix = format!("{}.", self.key);
        for i in 0..storage.length().unwrap_or_default() {
            if let Ok(Some(key)) = storage.key(i)
                && let Some(id) = key.strip_prefix(&prefix)
                && let Some(report) = read(storage, &key)
                && report.event_id == id
                && !self.pending.iter().any(|r| r.event_id == id)
            {
                self.pending.push_back(report);
            }
        }
        self.migrate();
        self.pending.make_contiguous().sort_by_key(|r| r.started_at);
    }

    /// Retire the old shared array only once each entry is durable.
    fn migrate(&mut self) {
        let Some(storage) = self.storage.clone() else {
            return;
        };
        let Ok(Some(json)) = storage.get_item(&self.key) else {
            return;
        };
        let Ok(old) = serde_json::from_str::<Vec<PlaybackReport>>(&json)
        else {
            return;
        };
        let mut stored = true;
        for report in old {
            stored &= self.store(report);
        }
        if stored {
            let _ = storage.remove_item(&self.key);
        }
    }

    /// Keep each finalized event in its own storage entry.
    fn key_for(&self, report: &PlaybackReport) -> String {
        format!("{}.{}", self.key, report.event_id)
    }

    /// Queue an event in memory even if persistent storage is unavailable.
    fn store(&mut self, report: PlaybackReport) -> bool {
        if self.pending.iter().any(|r| r.event_id == report.event_id) {
            return true;
        }
        let stored = self.storage.as_ref().is_some_and(|storage| {
            write(storage, &self.key_for(&report), &report)
        });
        self.pending.push_back(report);
        stored
    }

    /// Finalize the draft and clear its recovery slot.
    pub(super) fn push(&mut self, report: PlaybackReport) {
        if !self.store(report) {
            // Keep the in-memory queue usable when localStorage is full.
            warn!("Could not persist pending playback report");
        }
        if let Some((storage, key)) = &self.draft {
            let _ = storage.remove_item(key);
        }
    }

    /// Remove the processed head from memory and persistent storage.
    fn remove_first(&mut self) {
        if let Some(report) = self.pending.pop_front()
            && let Some(storage) = &self.storage
        {
            let _ = storage.remove_item(&self.key_for(&report));
        }
    }
}

/// Treat unavailable or malformed browser data as missing.
fn read(storage: &Storage, key: &str) -> Option<PlaybackReport> {
    serde_json::from_str(&storage.get_item(key).ok()??).ok()
}

/// Report whether both serialization and persistence succeeded.
fn write(storage: &Storage, key: &str, report: &PlaybackReport) -> bool {
    serde_json::to_string(report)
        .is_ok_and(|value| storage.set_item(key, &value).is_ok())
}

impl Player {
    /// Recover abandoned events before sending pending reports.
    pub(super) async fn recover_listening(mut self) {
        let key = self.reports.peek().key.clone();
        if key.is_empty() {
            return;
        }
        let draft = recover_drafts(&key).await.unwrap_or_default();
        self.reports.write().restore(draft);
    }

    /// Checkpoint the current event without ending playback.
    pub(super) fn save_listening(self) {
        let reports = self.reports.peek();
        if let Some((storage, key)) = &reports.draft
            && let Some(event) = self.listening.peek().as_ref()
            && let Some(point) = event.checkpoint(*self.duration.peek())
        {
            write(storage, key, &point);
        }
    }

    /// Only discard definitive refusals. Authentication or transport
    /// failures leave the original event intact for a subsequent attempt.
    pub(super) async fn flush(
        mut self,
        connection: &Connection,
    ) -> Result<(), Error> {
        loop {
            let next = self.reports.peek().pending.front().cloned();
            let Some(report) = next else { return Ok(()) };
            match connection.report_playback(&report).await {
                Ok(()) => *self.history_revision.write() += 1,
                Err(Error::Http(error))
                    if matches!(error.status().as_u16(), 400 | 409 | 422)
                        && error.code().is_some() =>
                {
                    warn!("Rejected playback report: {error}");
                    if self.notice.peek().is_none() {
                        self.notice.set(Some(
                            tr("player-one-play-could-not-be-saved").into(),
                        ));
                    }
                }
                Err(error) => return Err(error),
            }
            self.reports.write().remove_first();
        }
    }
}

// Keep the handler synchronous even as the browser tears down the page.
// Hiding a background tab only checkpoints it. Audio can still be playing.
#[wasm_bindgen(inline_js = r#"
// An open tab owns one draft. Browser teardown releases its lock even if
// a crashed or discarded page never receives pagehide. Without Web Locks
// the caller keeps the checkpoint in sessionStorage instead.
const draftLocks = new Map();
export function releaseDraft(key) {
    draftLocks.get(key)?.();
    draftLocks.delete(key);
}
export async function recoverDrafts(account) {
    if (!navigator.locks) return;
    const prefix = account + ":draft:";
    for (const key of Object.keys(localStorage)) {
        if (!key.startsWith(prefix)) continue;
        await navigator.locks.request(key, {ifAvailable:true}, lock => {
            if (!lock) return;
            const value = localStorage.getItem(key);
            if (!value) return;
            let id;
            try { id = JSON.parse(value)?.event_id; }
            catch { return; }
            if (typeof id !== "string" || !id) return;
            const target = account + "." + id;
            if (!localStorage.getItem(target))
                localStorage.setItem(target, value);
            localStorage.removeItem(key);
        });
    }
    const key = prefix + crypto.randomUUID();
    return new Promise((resolve, reject) => {
        navigator.locks.request(key, () => {
            resolve(key);
            return new Promise(done => draftLocks.set(key, done));
        }).catch(reject);
    });
}

export function watchPlayback(save) {
    const controller = new AbortController();
    const options = { signal: controller.signal, capture: true };
    document.addEventListener("visibilitychange", () => {
        if (document.hidden) save(false);
    }, options);
    window.addEventListener("pagehide", () => save(true), options);
    return () => controller.abort();
}
"#)]
extern "C" {
    /// Recover abandoned drafts and allocate this tab’s storage key.
    #[wasm_bindgen(catch, js_name = recoverDrafts)]
    async fn recover_drafts(key: &str) -> Result<Option<String>, JsValue>;

    /// Release ownership when the tab no longer needs its draft.
    #[wasm_bindgen(js_name = releaseDraft)]
    fn release_draft(key: &str);

    /// Register lifecycle listeners and return their cleanup callback.
    #[wasm_bindgen(js_name = watchPlayback)]
    fn watch_playback(save: &Closure<dyn Fn(bool)>) -> js_sys::Function;
}

/// Finalize before leaving. Delivery can wait until the next sign-in.
pub(super) fn use_recovery(player: Player) {
    let save = use_callback(move |leaving: bool| {
        player.save_queue(false);
        if leaving {
            player.finish();
        } else {
            player.save_listening();
        }
    });
    let (listener, stop) = use_hook(move || {
        let listener = Closure::<dyn Fn(bool)>::new(move |end| save.call(end));
        let stop = watch_playback(&listener);
        (std::rc::Rc::new(listener), stop)
    });
    use_drop(move || {
        let _ = stop.call0(&JsValue::UNDEFINED);
        drop(listener);
    });
}
