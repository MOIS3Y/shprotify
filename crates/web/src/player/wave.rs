//! Automatic playback using short batches from the server's local catalog.

use std::collections::{HashMap, HashSet, VecDeque};

use dioxus::prelude::{ReadableExt, WritableExt};
use shprotify_core::{
    Connection, Error, Queue, Reaction, WaveRequest, WaveTrack,
};

use super::{Action, Player, audio, supported_formats};
use crate::session::AppState;

const LOOKAHEAD: usize = 4;
const KEEP_BEHIND: usize = 10;
const RECENT_LIMIT: usize = 100;

/// Per-tab playback mode and server-verified files for its rolling queue.
#[derive(Default)]
pub(super) struct Wave {
    files: HashMap<i64, i64>,
    recent: VecDeque<i64>,
}

impl Wave {
    /// Keep a distinct, most-recent-first view of selected recordings.
    pub(super) fn selected(&mut self, recording: i64) {
        self.recent.retain(|&id| id != recording);
        self.recent.push_front(recording);
        self.recent.truncate(RECENT_LIMIT);
    }

    /// The playable source returned by the server, if this is a wave item.
    pub(super) fn file(&self, recording: i64) -> Option<i64> {
        self.files.get(&recording).copied()
    }

    /// Associate the rolling queue with its server-selected audio files.
    fn remember(&mut self, ids: &[i64], tracks: Vec<WaveTrack>) {
        self.files.retain(|id, _| ids.contains(id));
        self.files.extend(
            tracks
                .into_iter()
                .map(|track| (track.recording_id, track.file_id)),
        );
    }
}

impl Player {
    /// Whether this tab is currently playing an automatically refilled queue.
    pub(crate) fn wave_active(self) -> bool {
        self.wave.read().is_some()
    }

    /// Start a fresh wave, or stop the active one and pause playback.
    pub(crate) async fn toggle_wave(self, app: AppState) {
        self.run(app, Action::ToggleWave).await;
    }

    /// Begin a rolling queue with the first playable wave selection.
    pub(super) async fn start_wave(
        mut self,
        connection: &Connection,
        queue: &Queue,
    ) -> Result<(), Error> {
        let formats = supported_formats();
        let tracks = connection
            .wave_tracks(&WaveRequest {
                limit: LOOKAHEAD
                    .min(connection.capabilities().collection_limit),
                formats: &formats,
                exclude_ids: &[],
                recent_ids: &[],
            })
            .await?;
        if tracks.is_empty() {
            self.notice.set(Some(
                "No playable library tracks are available for the wave."
                    .into(),
            ));
            return Ok(());
        }
        let ids: Vec<_> =
            tracks.iter().map(|track| track.recording_id).collect();
        let updated = connection
            .replace_queue(queue.version, &ids, Some(1), 0)
            .await?;
        self.source.set(None);
        self.stop();
        self.adopt(updated.clone());
        *self.order.write() = Default::default();
        let mut wave = Wave::default();
        wave.remember(&ids, tracks);
        self.wave.set(Some(wave));
        self.select(connection, &updated, 1, 0).await
    }

    /// Leave wave mode and close its active listen.
    pub(super) async fn stop_wave(
        mut self,
        connection: &Connection,
        queue: &Queue,
    ) -> Result<(), Error> {
        self.wave.set(None);
        if let Some(audio) = audio() {
            let _ = audio.pause();
        }
        self.finish();
        self.checkpoint(connection, queue).await
    }

    /// Keep the next queued tracks in order, and refill the tail as it shrinks.
    pub(super) async fn advance_wave(
        mut self,
        connection: &Connection,
        queue: &Queue,
        ended: bool,
    ) -> Result<(), Error> {
        let Some(current) = queue.current_position else {
            return Ok(());
        };
        if ended {
            self.finish();
        }
        let mut upcoming: Vec<_> = queue
            .items
            .iter()
            .filter(|item| item.position > current)
            .map(|item| item.recording_id)
            .collect();
        let allowed = allowed_recordings(connection, &upcoming).await?;
        upcoming.retain(|id| allowed.contains(id));
        let current_id = self.current_recording();
        let mut ids: Vec<_> = queue
            .items
            .iter()
            .filter(|item| {
                (current - KEEP_BEHIND as i64..=current)
                    .contains(&item.position)
            })
            .map(|item| item.recording_id)
            .collect();
        let position = ids.len() as i64;
        let capacity = connection.capabilities().collection_limit;
        let room = capacity.saturating_sub(ids.len() + upcoming.len());
        let target = LOOKAHEAD.saturating_sub(upcoming.len()).min(room);
        let tracks = if upcoming.len() <= 2 && target > 0 {
            self.refill_wave(connection, &upcoming, current_id, target)
                .await?
        } else {
            Vec::new()
        };
        if upcoming.is_empty() && tracks.is_empty() {
            self.stop();
            self.wave.set(None);
            self.position.set(0);
            self.notice
                .set(Some("No more playable tracks in the wave.".into()));
            return self.checkpoint(connection, queue).await;
        }
        ids.extend(upcoming);
        ids.extend(tracks.iter().map(|track| track.recording_id));
        let unchanged = ids
            .iter()
            .copied()
            .eq(queue.items.iter().map(|item| item.recording_id));
        let updated = if unchanged {
            queue.clone()
        } else {
            connection
                .replace_queue(
                    queue.version,
                    &ids,
                    Some(position),
                    self.current_offset(queue),
                )
                .await?
        };
        if let Some(wave) = self.wave.write().as_mut() {
            wave.remember(&ids, tracks);
        }
        self.queue.set(Some(updated.clone()));
        self.select(connection, &updated, position + 1, 0).await
    }

    /// Return to an eligible previous occurrence, or restart the current one.
    pub(super) async fn rewind_wave(
        self,
        connection: &Connection,
        queue: &Queue,
        current: i64,
    ) -> Result<(), Error> {
        let start = if self.current_offset(queue) > 3000 || current == 1 {
            current
        } else {
            current - 1
        };
        let earlier: Vec<_> = queue
            .items
            .iter()
            .rev()
            .filter(|item| item.position <= start)
            .collect();
        let ids: Vec<_> =
            earlier.iter().map(|item| item.recording_id).collect();
        let allowed = allowed_recordings(connection, &ids).await?;
        if let Some(item) = earlier
            .into_iter()
            .find(|item| allowed.contains(&item.recording_id))
        {
            self.select(connection, queue, item.position, 0).await?;
        }
        Ok(())
    }

    /// Request more tracks while retaining context from the current wave.
    async fn refill_wave(
        mut self,
        connection: &Connection,
        upcoming: &[i64],
        current: Option<i64>,
        target: usize,
    ) -> Result<Vec<WaveTrack>, Error> {
        // Let the just-finished playback contribute to the next batch.
        if let Err(error) = self.flush(connection).await
            && error.is_unauthorized()
        {
            return Err(error);
        }
        let mut exclude = upcoming.to_vec();
        exclude.extend(current);
        let recent: Vec<_> = self
            .wave
            .peek()
            .as_ref()
            .map(|wave| wave.recent.iter().copied().collect())
            .unwrap_or_default();
        let formats = supported_formats();
        let mut request = WaveRequest {
            limit: target,
            formats: &formats,
            exclude_ids: &exclude,
            recent_ids: &recent,
        };
        let tail = upcoming.last().copied().or(current);
        match connection.wave_tracks_after(&request, tail).await {
            Ok(tracks) if tracks.is_empty() && upcoming.is_empty() => {
                // A library with a single eligible track can keep playing.
                request.exclude_ids = &[];
                connection.wave_tracks_after(&request, tail).await
            }
            Err(error) if !upcoming.is_empty() && !error.is_unauthorized() => {
                self.notice.set(Some(
                    "The wave could not refill yet. Playing the queued tracks."
                        .into(),
                ));
                Ok(Vec::new())
            }
            result => result,
        }
    }
}

/// Another client can dislike or remove a recording after it was queued.
async fn allowed_recordings(
    connection: &Connection,
    ids: &[i64],
) -> Result<HashSet<i64>, Error> {
    let unique: Vec<_> = ids
        .iter()
        .copied()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    if unique.is_empty() {
        return Ok(HashSet::new());
    }
    let reactions = connection.recording_reactions(&unique).await?;
    Ok(reactions
        .items
        .into_iter()
        .filter(|state| state.reaction != Some(Reaction::Dislike))
        .map(|state| state.recording_id)
        .collect())
}
