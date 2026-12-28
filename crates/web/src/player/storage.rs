//! Each tab resumes its own queue. A new tab can start from the last
//! active player's snapshot, but never follows another tab's writes.
//! Storage is optional and contains no media tickets.

use super::{Player, Queue};
use dioxus::prelude::*;
use web_sys::Storage;

/// Retain the last published list by shared reference. Clock ticks only
/// update the browser cursor while this tab owns the last active list.
pub(super) struct Snapshots {
    key: String,
    saved: Queue,
    generation: String,
}

impl Snapshots {
    pub(super) fn new(account: i64) -> Self {
        Self {
            key: format!("shprotify.queue.v1.{account}"),
            saved: Queue::default(),
            generation: String::new(),
        }
    }

    fn read(&self, storage: Option<Storage>) -> Option<Queue> {
        let storage = storage?;
        let cursor = storage.get_item(&self.key).ok()??;
        let (id, position, offset): (String, Option<i64>, i64) =
            serde_json::from_str(&cursor).ok()?;
        let list = storage.get_item(&format!("{}.list", self.key)).ok()??;
        let (stamp, items): (String, _) = serde_json::from_str(&list).ok()?;
        if id != stamp {
            return None;
        }
        Queue::restore(items, position, offset)
    }

    /// Copy the browser snapshot into the tab even before the first
    /// action, so an idle tab also survives reload independently.
    pub(super) fn restore(&mut self) -> Queue {
        let Some(window) = web_sys::window() else {
            return Queue::default();
        };
        let tab = window.session_storage().ok().flatten();
        let queue = self
            .read(tab.clone())
            .or_else(|| self.read(window.local_storage().ok().flatten()))
            .unwrap_or_default();
        self.generation = stamp();
        self.write(tab, &queue, true);
        self.saved = queue.clone();
        queue
    }

    fn save(&mut self, queue: &Queue, publish: bool) {
        let changed = !std::sync::Arc::ptr_eq(&queue.items, &self.saved.items);
        if !publish
            && !changed
            && queue.current_position == self.saved.current_position
            && queue.position_ms == self.saved.position_ms
        {
            return;
        }
        let Some(window) = web_sys::window() else {
            return;
        };
        if changed {
            self.generation = stamp();
        }
        self.write(window.session_storage().ok().flatten(), queue, changed);
        let browser = window.local_storage().ok().flatten();
        let same = browser
            .as_ref()
            .and_then(|s| s.get_item(&self.key).ok().flatten())
            .and_then(|s| {
                serde_json::from_str::<(String, Option<i64>, i64)>(&s).ok()
            })
            .is_some_and(|(id, _, _)| id == self.generation);
        if same || publish {
            self.write(browser, queue, !same);
        }
        self.saved = queue.clone();
    }

    /// The generation prevents a torn write from restoring a different
    /// track at the saved offset after quota errors or concurrent edits.
    fn write(&self, storage: Option<Storage>, queue: &Queue, list: bool) {
        let Some(storage) = storage else { return };
        if list {
            let Ok(data) = serde_json::to_string(&(
                &self.generation,
                queue.items.as_ref(),
            )) else {
                return;
            };
            if storage
                .set_item(&format!("{}.list", self.key), &data)
                .is_err()
            {
                return;
            }
        }
        if let Ok(cursor) = serde_json::to_string(&(
            &self.generation,
            queue.current_position,
            queue.position_ms,
        )) {
            let _ = storage.set_item(&self.key, &cursor);
        }
    }
}

fn stamp() -> String {
    format!("{}-{}", js_sys::Date::now(), js_sys::Math::random())
}

impl Player {
    /// Capture the last seconds before reload without waiting for HTTP.
    pub(super) fn save_queue(mut self, publish: bool) {
        let mut queue = self.queue.peek().clone();
        queue.position_ms = self.current_offset(&queue);
        self.snapshots.write().save(&queue, publish);
    }
}
