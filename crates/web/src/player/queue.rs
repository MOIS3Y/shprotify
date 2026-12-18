//! Build queue edits against the version fetched by the command handler.
//! Queue positions count occurrences, including repeated recordings.

use crate::i18n::tr;
use std::collections::HashSet;

use dioxus::prelude::*;
use shprotify_core::{Connection, Error, Queue};

use super::{
    Player, PlaylistAction, QueueSource, compatible, supported_formats,
};
use crate::catalog::CatalogGroup;

impl Player {
    /// Prefer the current occurrence for direct playback. Enqueue always
    /// appends, even when the recording is already present.
    pub(super) async fn add_or_play(
        mut self,
        connection: &Connection,
        queue: &Queue,
        id: i64,
        release: Option<i64>,
        play: bool,
    ) -> Result<(), Error> {
        if play
            && let Some(position) = queue
                .current_position
                .filter(|position| {
                    queue.items.iter().any(|item| {
                        item.position == *position && item.recording_id == id
                    })
                })
                .or_else(|| {
                    queue
                        .items
                        .iter()
                        .find(|item| item.recording_id == id)
                        .map(|item| item.position)
                })
        {
            let item = &queue.items[position as usize - 1];
            if release.is_some() && item.release_id != release {
                let mut entries: Vec<_> = queue
                    .items
                    .iter()
                    .map(|i| (i.recording_id, i.release_id))
                    .collect();
                entries[position as usize - 1].1 = release;
                let updated = connection
                    .replace_queue_entries(
                        queue.version,
                        &entries,
                        Some(position),
                        0,
                    )
                    .await?;
                self.queue.set(Some(updated.clone()));
                self.select(connection, &updated, position, 0).await?;
            } else {
                self.select(connection, queue, position, 0).await?;
            }
            self.source.set(None);
            return Ok(());
        }
        if queue.items.len() >= connection.capabilities().collection_limit {
            self.notice
                .set(Some(tr("player-the-playback-queue-is-full").into()));
            return Ok(());
        }
        let mut ids: Vec<_> = queue
            .items
            .iter()
            .map(|i| (i.recording_id, i.release_id))
            .collect();
        ids.push((id, release));
        let offset = self.current_offset(queue);
        let updated = connection
            .replace_queue_entries(
                queue.version,
                &ids,
                queue.current_position,
                offset,
            )
            .await?;
        self.source.set(None);
        self.queue.set(Some(updated.clone()));
        if play {
            self.select(connection, &updated, ids.len() as i64, 0).await
        } else {
            self.notice.set(Some(tr("player-added-to-queue").into()));
            Ok(())
        }
    }

    /// Adjust the selected position when earlier entries disappear.
    /// A missing removal position clears the queue.
    pub(super) async fn remove(
        mut self,
        connection: &Connection,
        queue: &Queue,
        remove: Option<i64>,
    ) -> Result<(), Error> {
        let ids: Vec<_> = queue
            .items
            .iter()
            .filter(|item| {
                remove.is_some_and(|position| item.position != position)
            })
            .map(|item| (item.recording_id, item.release_id))
            .collect();
        let selected = queue.current_position.zip(remove).and_then(
            |(selected, removed)| {
                if selected == removed {
                    None
                } else {
                    Some(selected - i64::from(removed < selected))
                }
            },
        );
        let offset = if selected.is_some() {
            self.current_offset(queue)
        } else {
            0
        };
        let updated = connection
            .replace_queue_entries(queue.version, &ids, selected, offset)
            .await?;
        self.source.set(None);
        if selected.is_none() {
            self.wave.set(None);
            self.stop();
        }
        self.order.write().reset();
        self.queue.set(Some(updated));
        if selected.is_none() {
            self.position.set(0);
        }
        Ok(())
    }

    /// Resolve the group within the available queue capacity.
    pub(super) async fn catalog_collection(
        mut self,
        connection: &Connection,
        queue: &Queue,
        group: CatalogGroup,
        play: bool,
    ) -> Result<(), Error> {
        let maximum = connection.capabilities().collection_limit;
        let existing = if play { 0 } else { queue.items.len() };
        let available = maximum.saturating_sub(existing);
        let ids = match group {
            CatalogGroup::Genre(id) if play && available > 0 => Some(
                connection
                    .genre_queue_ids(id, &supported_formats(), available)
                    .await?,
            ),
            _ => {
                group
                    .recording_ids(connection, available, |recording| {
                        compatible(recording).is_some()
                    })
                    .await?
            }
        };
        let Some(ids) = ids else {
            self.notice.set(Some(
                tr("player-this-collection-exceeds-the-available-queue")
                    .into(),
            ));
            return Ok(());
        };
        if ids.is_empty() {
            self.notice.set(Some(
                tr("player-no-tracks-in-this-collection-can").into(),
            ));
            return Ok(());
        }
        let release = group.release_id();
        if play {
            self.start_collection(connection, queue, &ids, release, 1)
                .await?;
            self.source.set(Some(QueueSource::Catalog(group)));
        } else {
            self.append_collection(connection, queue, &ids, release)
                .await?;
        }
        Ok(())
    }

    /// Append without losing the current position or elapsed time.
    async fn append_collection(
        mut self,
        connection: &Connection,
        queue: &Queue,
        ids: &[i64],
        release: Option<i64>,
    ) -> Result<(), Error> {
        let existing = queue.items.len();
        if existing + ids.len() > connection.capabilities().collection_limit {
            self.notice.set(Some(
                tr("player-this-collection-exceeds-the-available-queue")
                    .into(),
            ));
            return Ok(());
        }
        let recordings: Vec<_> = queue
            .items
            .iter()
            .map(|item| (item.recording_id, item.release_id))
            .chain(ids.iter().map(|&id| (id, release)))
            .collect();
        let updated = connection
            .replace_queue_entries(
                queue.version,
                &recordings,
                queue.current_position,
                self.current_offset(queue),
            )
            .await?;
        self.source.set(None);
        self.queue.set(Some(updated));
        self.notice
            .set(Some(crate::i18n::msg!("player-queued", "count"=>ids.len())));
        Ok(())
    }

    /// Resolve playable favorites in batches within the server limit.
    pub(super) async fn play_favorites(
        mut self,
        connection: &Connection,
        queue: &Queue,
    ) -> Result<(), Error> {
        let capabilities = connection.capabilities();
        let limit = capabilities
            .pagination
            .maximum
            .min(capabilities.batch_limit.clamp(1, 100) as i64)
            .max(1);
        let mut offset = 0;
        let mut ids = Vec::new();
        let mut seen = HashSet::new();
        loop {
            let page = connection.favorites(limit, offset).await?;
            let count = page.items.len() as i64;
            let batch: Vec<_> = page
                .items
                .into_iter()
                .map(|item| item.recording_id)
                .filter(|id| seen.insert(*id))
                .collect();
            if !batch.is_empty() {
                let recordings = connection.recording_batch(&batch).await?;
                ids.extend(Self::mix_ids(&recordings.items));
            }
            if ids.len() > capabilities.collection_limit {
                self.notice.set(Some(
                    tr("player-favorites-exceed-the-playback-queue-limit")
                        .into(),
                ));
                return Ok(());
            }
            offset = page.offset + count;
            if count < page.limit.max(1)
                || page.total.is_some_and(|total| offset >= total)
            {
                break;
            }
        }
        if ids.is_empty() {
            self.notice
                .set(Some(tr("player-no-favorites-can-play-in-this").into()));
            return Ok(());
        }
        self.start_collection(connection, queue, &ids, None, 1)
            .await?;
        self.source.set(Some(QueueSource::Favorites));
        Ok(())
    }

    /// Deduplicate lookups only. Rebuild the order from the same playlist
    /// version and map the requested occurrence past unavailable entries.
    pub(super) async fn playlist_collection(
        mut self,
        connection: &Connection,
        queue: &Queue,
        id: i64,
        action: PlaylistAction,
    ) -> Result<(), Error> {
        let selected = match action {
            PlaylistAction::Play(selected) => selected,
            PlaylistAction::Shuffle | PlaylistAction::Enqueue => None,
        };
        let playlist = connection.playable_playlist_snapshot(id).await?;
        if selected.is_some_and(|start| start.version != playlist.version) {
            return Err(Error::PlaylistChanged);
        }
        let position = selected.map(|start| start.position);
        let mut seen = HashSet::new();
        let unique: Vec<_> = playlist
            .tracks
            .iter()
            .map(|track| track.recording_id)
            .filter(|id| seen.insert(*id))
            .collect();
        let mut playable = HashSet::new();
        let batch_size = connection.capabilities().batch_limit.clamp(1, 100);
        for batch in unique.chunks(batch_size) {
            let recordings = connection.recording_batch(batch).await?;
            playable.extend(
                recordings
                    .items
                    .iter()
                    .filter(|recording| compatible(recording).is_some())
                    .map(|recording| recording.id),
            );
        }
        let mut start = position.is_none().then_some(1);
        let mut ids = Vec::new();
        for track in playlist.tracks {
            if playable.contains(&track.recording_id) {
                ids.push(track.recording_id);
                if position == Some(track.position) {
                    start = Some(ids.len() as i64);
                }
            }
        }
        let Some(start) = start.filter(|_| !ids.is_empty()) else {
            self.notice.set(Some(
                if position.is_some() {
                    tr("player-the-selected-playlist-track-cannot-play")
                } else {
                    tr("player-no-tracks-in-this-playlist-can")
                }
                .into(),
            ));
            return Ok(());
        };
        match action {
            PlaylistAction::Enqueue => {
                return self
                    .append_collection(connection, queue, &ids, None)
                    .await;
            }
            PlaylistAction::Shuffle => {
                for index in (1..ids.len()).rev() {
                    let other =
                        (js_sys::Math::random() * (index + 1) as f64) as usize;
                    ids.swap(index, other);
                }
            }
            PlaylistAction::Play(_) => {}
        }
        self.start_collection(connection, queue, &ids, None, start)
            .await?;
        self.source.set(Some(QueueSource::Playlist(id)));
        Ok(())
    }

    /// Replace the server queue before discarding the local playback mode.
    pub(super) async fn start_collection(
        mut self,
        connection: &Connection,
        queue: &Queue,
        ids: &[i64],
        release: Option<i64>,
        position: i64,
    ) -> Result<(), Error> {
        let entries: Vec<_> = ids.iter().map(|&id| (id, release)).collect();
        let updated = connection
            .replace_queue_entries(queue.version, &entries, Some(position), 0)
            .await?;
        self.stop();
        self.wave.set(None);
        self.source.set(None);
        self.adopt(updated.clone());
        self.order.write().reset();
        self.select(connection, &updated, position, 0).await
    }
}
