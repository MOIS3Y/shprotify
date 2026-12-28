//! Browser transport for the shared rolling My Wave policy.

use super::{Action, Player, audio, supported_formats};
use crate::{i18n::tr, session::AppState};
use dioxus::prelude::{ReadableExt, WritableExt};
use shprotify_core::{Connection, Error, LocalQueue as Queue, Wave};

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
        let Some(wave) = Wave::start(connection, &supported_formats()).await?
        else {
            self.notice.set(Some(tr("player-wave-empty").into()));
            return Ok(());
        };
        self.play_wave(connection, queue, wave).await
    }

    /// Keep a normal queue after leaving automatic playback.
    pub(super) fn stop_wave(mut self, queue: &Queue) -> Result<(), Error> {
        self.wave.set(None);
        if let Some(audio) = audio() {
            let _ = audio.pause();
        }
        self.finish();
        self.checkpoint(queue);
        Ok(())
    }

    /// Retain the current snapshot until the next batch has resolved.
    pub(super) async fn move_wave(
        mut self,
        connection: &Connection,
        queue: &Queue,
        previous: bool,
        ended: bool,
    ) -> Result<(), Error> {
        let Some(wave) = self.wave.peek().clone() else {
            return Ok(());
        };
        if ended {
            self.finish();
            // A transient history outage must not interrupt playback.
            if let Err(error) = self.flush(connection).await
                && error.is_unauthorized()
            {
                return Err(error);
            }
        }
        let next = if previous {
            wave.previous(connection, self.current_offset(queue) as u64)
                .await?
        } else {
            wave.next(connection, &supported_formats()).await?
        };
        if let Some(next) = next {
            if previous
                && next.index() == wave.index()
                && self.restart_loaded(queue)
            {
                return Ok(());
            }
            return self.play_wave(connection, queue, next).await;
        }
        if !previous {
            self.stop();
            self.wave.set(None);
            self.position.set(0);
            self.checkpoint(queue);
        }
        self.notice
            .set(Some(tr("player-no-more-playable-tracks-in-the").into()));
        Ok(())
    }

    async fn play_wave(
        mut self,
        connection: &Connection,
        queue: &Queue,
        wave: Wave,
    ) -> Result<(), Error> {
        let position = wave.index() as i64 + 1;
        let entries: Vec<_> = wave
            .tracks()
            .iter()
            .map(|t| (t.recording_id, None))
            .collect();
        let updated = queue
            .rebuild(connection, &entries, Some(position), 0)
            .await?;
        let old = self.wave.replace(Some(wave));
        let result = self.try_select(connection, &updated, position, 0).await;
        if !matches!(result, Ok(true)) {
            self.wave.set(old);
        } else {
            self.source.set(None);
            *self.order.write() = Default::default();
        }
        if !result? {
            self.notice.set(Some(tr("player-unsupported-audio").into()));
        }
        Ok(())
    }
}
