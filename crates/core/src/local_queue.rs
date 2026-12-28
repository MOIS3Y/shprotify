//! An independent player queue. Only catalog lookups cross the network.
//! Repeated recordings keep their own positions and release context.

use crate::{Connection, Error, PlaybackOrder};
use shprotify_sdk::QueueItem;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// Cheap snapshots share the list while the playback clock advances.
/// Positions count from one, as in the optional server queue API.
#[derive(Clone, Default, PartialEq)]
pub struct LocalQueue {
    /// Ordered occurrences without tickets or account credentials.
    pub items: Arc<[QueueItem]>,
    /// Selected occurrence, or none after clearing the selection.
    pub current_position: Option<i64>,
    /// Offset in the selected recording.
    pub position_ms: i64,
}

impl LocalQueue {
    /// Current occurrence, preserving its edition even for duplicates.
    pub fn current(&self) -> Option<&QueueItem> {
        let index = usize::try_from(self.current_position?)
            .ok()?
            .checked_sub(1)?;
        self.items.get(index)
    }

    /// Reject malformed stored positions before using them as indices.
    pub fn restore(
        items: Vec<QueueItem>,
        current: Option<i64>,
        offset: i64,
    ) -> Option<Self> {
        if offset < 0
            || current.is_none() && offset != 0
            || current.is_some_and(|p| !(1..=items.len() as i64).contains(&p))
            || items.iter().enumerate().any(|(i, item)| {
                item.position != i as i64 + 1
                    || item.recording_id <= 0
                    || item.release_id.is_some_and(|id| id <= 0)
            })
        {
            return None;
        }
        Some(Self {
            items: items.into(),
            current_position: current,
            position_ms: offset,
        })
    }

    /// Build a new order without looking up unchanged items again.
    /// Missing recordings keep their slots so selection never drifts.
    ///
    /// # Errors
    ///
    /// Failed batch requests leave the original queue untouched.
    pub async fn rebuild(
        &self,
        client: &Connection,
        entries: &[(i64, Option<i64>)],
        current: Option<i64>,
        offset: i64,
    ) -> Result<Self, Error> {
        let mut known: HashMap<_, _> = self
            .items
            .iter()
            .filter(|t| t.has_audio)
            .map(|t| (t.recording_id, (t.title.clone(), t.has_audio)))
            .collect();
        let mut seen = HashSet::new();
        let missing: Vec<_> = entries
            .iter()
            .map(|e| e.0)
            .filter(|id| !known.contains_key(id) && seen.insert(*id))
            .collect();
        for ids in
            missing.chunks(client.capabilities().limits.batch.clamp(1, 100))
        {
            for song in client.recording_batch(ids).await?.items {
                known.insert(song.id, (song.title, song.has_audio));
            }
        }
        let items = entries
            .iter()
            .enumerate()
            .map(|(index, &(recording_id, release_id))| {
                let (title, has_audio) = known
                    .get(&recording_id)
                    .cloned()
                    .unwrap_or_else(|| (format!("#{recording_id}"), false));
                QueueItem {
                    position: index as i64 + 1,
                    recording_id,
                    release_id,
                    title,
                    has_audio,
                }
            })
            .collect();
        Ok(Self {
            items,
            current_position: current,
            position_ms: offset,
        })
    }

    /// Exclude every copy of a vanished recording from this traversal.
    pub fn mark_unavailable(&mut self, position: i64) {
        let Some(id) = self
            .items
            .iter()
            .find(|item| item.position == position)
            .map(|t| t.recording_id)
        else {
            return;
        };
        for item in Arc::make_mut(&mut self.items) {
            if item.recording_id == id {
                item.has_audio = false;
            }
        }
    }

    /// Choose a playable neighbor without moving the cursor before the
    /// media opens. Back can restart the current track after a long listen.
    pub fn neighbor(
        &self,
        order: &mut PlaybackOrder,
        previous: bool,
        restart: bool,
        ended: bool,
        entropy: usize,
    ) -> Option<i64> {
        let current = self.current()?.position;
        let size = self.items.len() as i64;
        let playable = |p: i64| {
            self.items
                .get(p as usize - 1)
                .is_some_and(|item| item.has_audio)
        };
        if !previous {
            return order
                .next_available(current, size, ended, entropy, playable);
        }
        if restart && playable(current) {
            return Some(current);
        }
        let mut cursor = current;
        (0..size).find_map(|_| {
            cursor = order.previous(cursor, size);
            playable(cursor).then_some(cursor)
        })
    }

    /// Remove one occurrence, preserving the clock of any surviving selection.
    pub fn remove(&self, position: i64) -> Self {
        if !(1..=self.items.len() as i64).contains(&position) {
            return self.clone();
        }
        let mut items = self.items.to_vec();
        items.remove(position as usize - 1);
        for item in &mut items[position as usize - 1..] {
            item.position -= 1;
        }
        let current_position = self
            .current_position
            .filter(|&p| p != position)
            .map(|p| p - i64::from(p > position));
        Self {
            items: items.into(),
            current_position,
            position_ms: if current_position.is_some() {
                self.position_ms
            } else {
                0
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(position: i64) -> QueueItem {
        QueueItem {
            position,
            recording_id: 7,
            release_id: Some(position),
            title: "Test".into(),
            has_audio: true,
        }
    }

    #[test]
    fn removal_preserves_the_selected_duplicate_and_its_clock() {
        let queue =
            LocalQueue::restore(vec![item(1), item(2)], Some(2), 500).unwrap();
        let q = queue.remove(1);
        assert_eq!(q.current_position, Some(1));
        assert_eq!(q.items[0].release_id, Some(2));
        assert_eq!(q.position_ms, 500);
        let empty = q.remove(1);
        assert_eq!(empty.current_position, None);
        assert_eq!(empty.position_ms, 0);
    }

    #[test]
    fn missing_duplicates_cannot_loop_in_repeat_mode() {
        let mut q =
            LocalQueue::restore(vec![item(1), item(2)], Some(1), 0).unwrap();
        let mut order = PlaybackOrder::default();
        order.repeat = crate::Repeat::All;
        q.mark_unavailable(2);
        assert!(q.neighbor(&mut order, false, false, true, 0).is_none());
        assert!(q.neighbor(&mut order, true, true, false, 0).is_none());
    }

    #[test]
    fn corrupt_snapshots_are_not_playable() {
        assert!(LocalQueue::restore(vec![item(2)], Some(1), 0).is_none());
        assert!(LocalQueue::restore(vec![item(1)], Some(0), 0).is_none());
        assert!(LocalQueue::restore(vec![], None, 42).is_none());
    }
}
