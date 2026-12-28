//! Browser stream renewal, audio events and listening boundaries.

use crate::i18n::tr;
use dioxus::{core::Runtime, prelude::*};
use shprotify_core::{
    Connection, Error, Listening, MediaTicket, PlaybackTarget,
};
use wasm_bindgen_futures::JsFuture;
use web_sys::HtmlAudioElement;

use super::{
    Loaded, MediaSource, Player, audio, compatible, milliseconds, unix_seconds,
};

impl Player {
    /// Restart the same queue occurrence without discarding buffered audio.
    /// Keep the normal selection path for expired or unfinished sources.
    /// A replay starts a new listen on `playing`, unlike an ordinary seek.
    pub(super) fn restart_loaded(mut self, queue: &super::Queue) -> bool {
        let Some(item) = queue.current() else {
            return false;
        };
        let ready = self.loaded.peek().as_ref().is_some_and(|loaded| {
            matches!(loaded.source, MediaSource::Library { recording, .. }
                if recording == item.recording_id)
                && loaded.seek_on_load.is_none()
                && loaded.expires_at > unix_seconds()
        });
        if !ready || *self.media_error.peek() {
            return false;
        }
        let Some(audio) = audio() else { return false };
        self.finish();
        audio.set_current_time(0.0);
        self.position.set(0);
        self.checkpoint(queue);
        self.play_audio(audio);
        true
    }

    /// Retry at the last observed offset after a stream failure.
    pub(super) async fn retry_loaded(
        self,
        connection: &Connection,
    ) -> Result<(), Error> {
        // Release the signal read before the new source writes its offset.
        let offset = *self.position.peek();
        self.renew(connection, offset, true).await
    }

    /// Refresh the ticket and look for another compatible file if the
    /// original file disappeared from the library.
    pub(super) async fn renew(
        mut self,
        connection: &Connection,
        offset: i64,
        play: bool,
    ) -> Result<(), Error> {
        let source = self.loaded.peek().as_ref().map(|loaded| loaded.source);
        let (recording, file) = match source {
            Some(MediaSource::Library { recording, file }) => {
                (recording, file)
            }
            Some(MediaSource::Preview { job }) => {
                match connection.import_review(job).await {
                    Ok(review) => {
                        self.install_preview(job, review, offset, play)
                    }
                    Err(Error::Http(error))
                        if error.status().as_u16() == 404 =>
                    {
                        // This draft may have been replaced, expired, or saved.
                        let index = self
                            .radio
                            .peek()
                            .as_ref()
                            .map(|radio| radio.index);
                        if let Some(index) = index {
                            if play {
                                return self
                                    .play_radio_at(connection, index, 1)
                                    .await;
                            }
                            self.stop();
                        }
                    }
                    Err(error) => return Err(error),
                }
                return Ok(());
            }
            None => return Ok(()),
        };
        let (file, ticket) = match connection
            .media_ticket(recording, file)
            .await
        {
            Ok(ticket) => (file, ticket),
            Err(Error::Http(error)) if error.status().as_u16() == 404 => {
                // A managed replacement publishes a fresh file ID.
                let current = connection.recording(recording).await?;
                let Some(replacement) =
                    compatible(&current).filter(|id| *id != file)
                else {
                    self.media_error.set(true);
                    self.notice.set(Some(tr("player-restore-audio").into()));
                    return Ok(());
                };
                let ticket =
                    connection.media_ticket(recording, replacement).await?;
                self.duration.set(current.duration_ms);
                (replacement, ticket)
            }
            Err(error) => return Err(error),
        };
        self.interrupt();
        self.install(
            MediaSource::Library { recording, file },
            ticket,
            offset,
            play,
        );
        Ok(())
    }

    /// Defer seeking and optional playback until metadata is ready.
    pub(super) fn install(
        mut self,
        source: MediaSource,
        ticket: MediaTicket,
        offset: i64,
        play: bool,
    ) {
        let Some(audio) = audio() else { return };
        self.position.set(offset);
        self.media_error.set(false);
        self.loaded.set(Some(Loaded {
            source,
            expires_at: ticket.expires_at,
            seek_on_load: Some(offset),
            play_on_load: play,
        }));
        self.buffered.write().clear();
        audio.set_src(&ticket.url);
        audio.load();
    }

    /// Replace the snapshot on media events. Seeking can leave gaps and
    /// the browser can evict previously buffered audio at any time.
    pub(super) fn refresh_buffer(self) {
        if let Some(audio) = audio() {
            self.update_buffer(&audio);
        }
    }

    /// Preserve gaps after seeks and suppress unchanged progress updates
    /// so the compact and expanded timelines share one browser snapshot.
    fn update_buffer(mut self, audio: &HtmlAudioElement) {
        let ranges = audio.buffered();
        let buffered: Vec<_> = (0..ranges.length())
            .filter_map(|index| {
                let start = milliseconds(ranges.start(index).ok()?);
                let end = milliseconds(ranges.end(index).ok()?);
                (end > start).then_some((start, end))
            })
            .collect();
        if *self.buffered.peek() != buffered {
            self.buffered.set(buffered);
        }
    }

    /// Restore the pending seek after the browser has parsed the new source.
    pub(super) async fn metadata(mut self) {
        let Some(audio) = audio() else { return };
        let pending = self.loaded.write().as_mut().and_then(|loaded| {
            loaded
                .seek_on_load
                .take()
                .map(|offset| (offset, loaded.play_on_load))
        });
        if let Some((offset, play)) = pending {
            if audio.duration().is_finite() && audio.duration() > 0.0 {
                self.duration.set(Some(milliseconds(audio.duration())));
            }
            audio.set_current_time(offset as f64 / 1000.0);
            if play {
                self.play_audio(audio);
            }
        }
    }

    /// Browser playback can remain pending indefinitely after a failed
    /// range request. Never hold the queue action lock on that promise.
    pub(super) fn play_audio(mut self, audio: HtmlAudioElement) {
        let src = audio.src();
        let result = audio.play();
        Runtime::current().spawn(self.owner, async move {
            let failed = match result {
                Ok(promise) => JsFuture::from(promise).await.is_err(),
                Err(_) => true,
            };
            if failed
                && audio.paused()
                && audio.src() == src
                && !*self.media_error.peek()
            {
                self.notice.set(Some(tr("player-start-failed").into()));
            }
        });
    }

    /// Start counting on actual playback. Resuming keeps the event ID.
    pub(super) fn playing(mut self) {
        self.playing.set(self.loaded.peek().is_some());
        if self.listening.peek().is_none() {
            let Some(source) =
                self.loaded.peek().as_ref().map(|loaded| loaded.source)
            else {
                return;
            };
            let target = if self.radio.peek().is_some() {
                let Some(target) = self.radio_playback_target() else {
                    return;
                };
                target
            } else if let MediaSource::Library { recording, .. } = source {
                let release_id = self
                    .queue
                    .peek()
                    .current()
                    .and_then(|item| item.release_id);
                PlaybackTarget::Library {
                    recording_id: recording,
                    release_id,
                }
            } else {
                return;
            };
            let id = format!(
                "web-{}-{}",
                js_sys::Date::now() as u64,
                (js_sys::Math::random() * (1_u64 << 52) as f64) as u64
            );
            self.listening.set(Some(Listening::for_target(
                id,
                target,
                unix_seconds(),
            )));
        }
        self.sample();
    }

    /// Save a draft so a later resume can continue the same listen.
    pub(super) fn paused(mut self) {
        self.playing.set(false);
        self.interrupt();
        self.save_listening();
    }

    /// Compare browser playback time with the elapsed wall time.
    pub(super) fn sample(mut self) {
        let Some(audio) = audio() else { return };
        let value = milliseconds(audio.current_time());
        if self
            .loaded
            .peek()
            .as_ref()
            .is_some_and(|loaded| loaded.seek_on_load.is_some())
        {
            return;
        }
        // Firefox can publish new ranges after the last progress event.
        self.update_buffer(&audio);
        self.position.set(value);
        if !audio.paused()
            && !audio.seeking()
            && let Some(listening) = self.listening.write().as_mut()
        {
            let clock = web_sys::window()
                .and_then(|window| window.performance())
                .map_or_else(js_sys::Date::now, |clock| clock.now());
            listening.observe(value, clock as i64);
        }
    }

    /// Exclude seeks and pauses from elapsed listening time.
    pub(super) fn interrupt(mut self) {
        if let Some(listening) = self.listening.write().as_mut() {
            listening.interrupt();
        }
    }

    /// Take the active listen once and queue its final report if eligible.
    pub(super) fn finish(mut self) {
        let listening = self.listening.write().take();
        if let Some(report) =
            listening.and_then(|event| event.finish(*self.duration.peek()))
        {
            self.reports.write().push(report);
        }
    }

    /// Finalize the listen before detaching the browser source.
    pub(super) fn stop(mut self) {
        self.finish();
        self.media_error.set(false);
        self.loaded.set(None);
        self.playing.set(false);
        self.duration.set(None);
        self.buffered.write().clear();
        if let Some(audio) = audio() {
            let _ = audio.pause();
            let _ = audio.remove_attribute("src");
            audio.load();
        }
    }
}
