//! Browser audio lifecycle and the versioned playback queue.

use crate::i18n::error_message as message;
use crate::i18n::tr;
use dioxus::{
    core::{Runtime, ScopeId, current_scope_id},
    prelude::*,
};
use shprotify_core::{
    Connection, Error, Listening, PlaybackOrder, Queue, Recording, Repeat,
};
use wasm_bindgen::JsCast;
use web_sys::HtmlAudioElement;

use crate::{catalog::CatalogGroup, session::AppState};

mod artwork_motion;
mod expanded;
pub(crate) mod guest;
mod media;
mod media_session;
mod panel;
mod queue;
mod radio;
mod reports;
mod volume;
mod wave;
pub(crate) use panel::{
    CatalogActions, PlayActions, PlayCollection, PlayerBar, TrackMoreActions,
};
use wave::Wave;

const AUDIO_ID: &str = "shprotify-audio";

/// Clamp artwork and timeline positions to the known playback duration.
fn playback_progress(position: i64, duration: Option<i64>) -> f64 {
    match duration {
        Some(ms) if ms > 0 => position.clamp(0, ms) as f64 / ms as f64,
        _ => 0.0,
    }
}

/// Account-scoped playback state shared by library actions and the audio bar.
///
/// Persistent queue state comes from the server. Media tickets are
/// transient and pending listening reports are stored per account.
#[derive(Clone, Copy)]
pub(crate) struct Player {
    owner: ScopeId,
    queue: Signal<Option<Queue>>,
    wave: Signal<Option<Wave>>,
    radio: Signal<Option<radio::Radio>>,
    source: Signal<Option<QueueSource>>,
    order: Signal<PlaybackOrder>,
    loaded: Signal<Option<Loaded>>,
    listening: Signal<Option<Listening>>,
    reports: Signal<reports::Reports>,
    history_revision: Signal<u64>,
    media_error: Signal<bool>,
    position: Signal<i64>,
    duration: Signal<Option<i64>>,
    /// Disjoint ranges available in the browser, in milliseconds.
    buffered: Signal<Vec<(i64, i64)>>,
    playing: Signal<bool>,
    /// A new play intent, including a restart from system controls.
    play_revision: Signal<u64>,
    busy: Signal<bool>,
    notice: Signal<Option<String>>,
}

/// A pause belongs to one source and position in one playback session.
pub(crate) struct StoryPause {
    source: String,
    position: f64,
    revision: u64,
}

/// Source of a dynamic mix's queue in the current tab.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mix {
    /// Favorites without a counted play in the last 30 days.
    Rediscover,
    /// Library tracks without a counted play.
    Unheard,
    /// The account's selection for the current UTC day.
    Daily,
    /// A selection based on account history or reactions.
    Personal(shprotify_core::PersonalMix),
    /// A shared selection from the library for the specified mood.
    Mood(shprotify_core::Mood),
}

/// Remember which collection controls the queue in this tab.
#[derive(Clone, Copy, PartialEq, Eq)]
enum QueueSource {
    Mix(Mix),
    Favorites,
    Playlist(i64),
    Catalog(CatalogGroup),
}

/// Identifiers needed to request another ticket for the loaded audio.
#[derive(Clone, Copy)]
enum MediaSource {
    Library { recording: i64, file: i64 },
    Preview { job: i64 },
}

/// Carry seek and play intent across asynchronous media loading.
struct Loaded {
    source: MediaSource,
    expires_at: i64,
    seek_on_load: Option<i64>,
    play_on_load: bool,
}

/// A selected occurrence from the playlist version shown to the user.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct PlaylistPosition {
    /// Playlist to play.
    pub(crate) id: i64,
    /// Version in which the user selected the occurrence.
    pub(crate) version: i64,
    /// One-based position in that version.
    pub(crate) position: i64,
}

/// Keep direct playback, shuffling and appending distinct.
#[derive(Clone, Copy)]
enum PlaylistAction {
    Play(Option<PlaylistPosition>),
    Shuffle,
    Enqueue,
}

/// Commands serialized by the account-scoped player.
#[derive(Clone, Copy)]
enum Action<'a> {
    Load,
    ToggleWave,
    TogglePicks(i64),
    ToggleShared(&'a str),
    PlaySoundtrack(&'a [i64]),
    ToggleMix(Mix, &'a [i64]),
    ToggleFavorites,
    Play {
        recording: i64,
        release: Option<i64>,
    },
    Enqueue {
        recording: i64,
        release: Option<i64>,
    },
    PlayCatalog(CatalogGroup),
    EnqueueCatalog(CatalogGroup),
    Playlist {
        id: i64,
        action: PlaylistAction,
    },
    Select(i64),
    Remove(i64),
    Clear,
    Toggle,
    Move {
        previous: bool,
        ended: bool,
    },
    Seek(i64),
    Retry,
    Checkpoint,
    SignOut,
}

/// Release the action lock if a view awaiting playback is unmounted.
struct ActionLock(Signal<bool>);

impl Drop for ActionLock {
    fn drop(&mut self) {
        if let Ok(mut busy) = self.0.try_write_unchecked() {
            *busy = false;
        }
    }
}

impl Player {
    /// Initialize audio and queue state and load unsent history for the user.
    pub(crate) fn new(account: i64) -> Self {
        Self {
            owner: current_scope_id(),
            queue: Signal::new(None),
            wave: Signal::new(None),
            radio: Signal::new(None),
            source: Signal::new(None),
            order: Signal::new(PlaybackOrder::default()),
            loaded: Signal::new(None),
            listening: Signal::new(None),
            reports: Signal::new(reports::Reports::new(account)),
            history_revision: Signal::new(0),
            media_error: Signal::new(false),
            position: Signal::new(0),
            duration: Signal::new(None),
            buffered: Signal::new(Vec::new()),
            playing: Signal::new(false),
            play_revision: Signal::new(0),
            busy: Signal::new(false),
            notice: Signal::new(None),
        }
    }

    /// Whether an action currently holds the queue and audio controls.
    pub(crate) fn busy(self) -> bool {
        (self.busy)()
    }

    /// Expose the temporary queue lock without dimming every play button
    /// or moving keyboard focus. Only use this for commands guarded by
    /// `run`. Permanently unavailable actions still use native disabled.
    pub(crate) fn action_disabled(self) -> Option<&'static str> {
        self.busy().then_some("true")
    }

    /// Unlike `playing`, the browser's `play` event does not fire again
    /// when a stalled stream has buffered enough data to continue.
    pub(crate) fn play_revision(self) -> u64 {
        (self.play_revision)()
    }

    /// Interrupt actual playback only once the story can take over.
    pub(crate) fn pause_for_story(self) -> Option<StoryPause> {
        let media = audio()?;
        if media.paused() || media.ended() || self.loaded.peek().is_none() {
            return None;
        }
        media.pause().ok()?;
        Some(StoryPause {
            source: media.src(),
            position: media.current_time(),
            revision: *self.play_revision.peek(),
        })
    }

    /// Never undo a seek, a source change, or a manual play/pause cycle.
    pub(crate) fn resume_after_story(self, pause: StoryPause) {
        if let Some(media) = audio()
            && media.paused()
            && !media.ended()
            && !*self.media_error.peek()
            && *self.play_revision.peek() == pause.revision
            && media.src() == pause.source
            && media.current_time() == pause.position
        {
            self.play_audio(media);
        }
    }

    /// The selected recording, including when playback is paused.
    pub(crate) fn current_recording(self) -> Option<i64> {
        if self.radio_active() {
            return None;
        }
        let queue = self.queue.read();
        let queue = queue.as_ref()?;
        let position = queue.current_position?;
        queue
            .items
            .iter()
            .find(|item| item.position == position)
            .map(|item| item.recording_id)
    }

    /// Observe changes after the server acknowledges a listening report.
    pub(crate) fn history_revision(self) -> u64 {
        (self.history_revision)()
    }

    /// Pause audio and attempt to save the offset and history before logout.
    pub(crate) async fn before_logout(self, app: AppState) {
        self.run(app, Action::SignOut).await;
    }

    /// Return the active playlist's play state, if this queue came from it.
    pub(crate) fn playlist_playing(self, id: i64) -> Option<bool> {
        (*self.source.read() == Some(QueueSource::Playlist(id)))
            .then(|| (self.playing)())
    }

    /// Pause or resume this playlist, or replace the queue to start it.
    pub(crate) async fn toggle_playlist(self, app: AppState, id: i64) {
        self.run(
            app,
            Action::Playlist {
                id,
                action: PlaylistAction::Play(None),
            },
        )
        .await;
    }

    /// Start playing a playlist in shuffled order.
    pub(crate) fn shuffle_playlist(self, app: AppState, id: i64) {
        self.dispatch(
            app,
            Action::Playlist {
                id,
                action: PlaylistAction::Shuffle,
            },
        );
    }

    /// Append playable occurrences of a playlist to the queue.
    pub(crate) fn enqueue_playlist(self, app: AppState, id: i64) {
        self.dispatch(
            app,
            Action::Playlist {
                id,
                action: PlaylistAction::Enqueue,
            },
        );
    }

    /// Pick the displayed mix's recordings that this browser can play.
    pub(crate) fn mix_ids(recordings: &[Recording]) -> Vec<i64> {
        recordings
            .iter()
            .filter(|track| compatible(track).is_some())
            .map(|track| track.id)
            .collect()
    }

    /// Start a new queue in archived order, skipping unavailable entries.
    pub(crate) async fn play_soundtrack(self, app: AppState, ids: &[i64]) {
        if !ids.is_empty() {
            self.run(app, Action::PlaySoundtrack(ids)).await;
        }
    }

    /// Whether this tab's current queue came from the requested mix.
    pub(crate) fn mix_active(self, mix: Mix) -> bool {
        *self.source.read() == Some(QueueSource::Mix(mix))
    }

    /// Whether the current mix is actually playing.
    pub(crate) fn mix_playing(self, mix: Mix) -> bool {
        self.mix_active(mix) && (self.playing)()
    }

    /// Pause or resume this mix, or start a new queue in the displayed order.
    pub(crate) async fn toggle_mix(
        self,
        app: AppState,
        mix: Mix,
        ids: &[i64],
    ) {
        self.run(app, Action::ToggleMix(mix, ids)).await;
    }

    /// Whether this tab's current queue was started from Favorites.
    pub(crate) fn favorites_active(self) -> bool {
        *self.source.read() == Some(QueueSource::Favorites)
    }

    /// Whether the Favorites queue is currently playing.
    pub(crate) fn favorites_playing(self) -> bool {
        self.favorites_active() && (self.playing)()
    }

    /// Pause or resume Favorites, or replace the queue from the collection.
    pub(crate) async fn toggle_favorites(self, app: AppState) {
        self.run(app, Action::ToggleFavorites).await;
    }

    /// Keep a transport action alive across changes to the view or track.
    fn dispatch(self, app: AppState, action: Action<'static>) {
        Runtime::current().spawn(self.owner, async move {
            self.run(app, action).await;
        });
    }

    /// Serialize queue actions and apply credential checks to their results.
    async fn run(mut self, app: AppState, action: Action<'_>) {
        if *self.busy.peek() {
            return;
        }
        let Some((revision, connection)) = app.snapshot() else {
            return;
        };
        if connection.account().is_none() {
            return;
        }

        self.busy.set(true);
        let lock = ActionLock(self.busy);
        if !matches!(action, Action::Checkpoint | Action::Load) {
            self.notice.set(None);
        }
        let result = self.execute(&connection, action).await;
        if let Err(error) = &result {
            if error.is_conflict() {
                self.notice
                    .set(Some(tr("player-server-state-changed").into()));
                if let Ok(queue) = connection.queue().await {
                    self.wave.set(None);
                    self.radio.set(None);
                    self.source.set(None);
                    self.stop();
                    self.adopt(queue);
                    self.order.write().reset();
                }
            } else if error.is_not_found()
                && matches!(
                    action,
                    Action::Select(_)
                        | Action::Retry
                        | Action::Toggle
                        | Action::Move { .. }
                )
                && !self.radio_active()
            {
                if let Ok(queue) = connection.queue().await {
                    self.sync_queue(queue);
                }
                self.notice.set(Some(tr("player-track-gone").into()));
            } else {
                self.notice.set(Some(message(error)));
            }
        }
        let history = self.flush(&connection).await;
        if let Err(error) = &history
            && !error.is_unauthorized()
            && self.notice.peek().is_none()
        {
            self.notice.set(Some(tr("player-history-retry").into()));
        }
        drop(lock);
        if result.as_ref().is_err_and(Error::is_unauthorized) {
            let _ = app.check(revision, result);
        } else {
            let _ = app.check(revision, history);
        }
    }

    /// Route commands to the active playback mode under the action lock.
    async fn execute(
        mut self,
        connection: &Connection,
        action: Action<'_>,
    ) -> Result<(), Error> {
        match action {
            Action::TogglePicks(feed) => {
                return self
                    .toggle_discovery(
                        connection,
                        radio::RadioFeed::Personal(feed),
                    )
                    .await;
            }
            Action::ToggleShared(id) => {
                return self
                    .toggle_discovery(
                        connection,
                        radio::RadioFeed::Shared(id.into()),
                    )
                    .await;
            }
            _ => {}
        }
        if self.radio.peek().is_some() {
            match action {
                Action::Toggle => {
                    return self.toggle_radio_audio(connection).await;
                }
                Action::Select(position) => {
                    if let Ok(index) = usize::try_from(position - 1) {
                        return self.play_radio_at(connection, index, 1).await;
                    }
                    return Ok(());
                }
                Action::Move { previous, .. } => {
                    return self.move_radio(connection, previous).await;
                }
                Action::Seek(offset) => {
                    return self.seek_radio(connection, offset).await;
                }
                Action::Retry => {
                    return self.retry_loaded(connection).await;
                }
                Action::Checkpoint | Action::Load => return Ok(()),
                Action::Clear | Action::SignOut => {
                    self.leave_radio();
                    return Ok(());
                }
                Action::Enqueue { .. } | Action::EnqueueCatalog(_) => {}
                _ => self.leave_radio(),
            }
        }
        if self.queue.peek().is_none() || matches!(action, Action::Load) {
            self.sync_queue(connection.queue().await?);
        }
        let queue = self.queue.peek().clone().unwrap_or_default();
        match action {
            Action::Load
            | Action::TogglePicks(_)
            | Action::ToggleShared(_) => Ok(()),
            Action::PlaySoundtrack(ids) => {
                self.start_collection(connection, &queue, ids, None, 1)
                    .await
            }
            Action::ToggleMix(mix, _)
                if *self.source.peek() == Some(QueueSource::Mix(mix)) =>
            {
                self.toggle(connection, &queue).await
            }
            Action::ToggleMix(_, []) => {
                self.notice.set(Some(tr("player-unsupported-mix").into()));
                Ok(())
            }
            Action::ToggleMix(mix, ids) => {
                self.start_collection(connection, &queue, ids, None, 1)
                    .await?;
                self.source.set(Some(QueueSource::Mix(mix)));
                Ok(())
            }
            Action::ToggleFavorites
                if *self.source.peek() == Some(QueueSource::Favorites) =>
            {
                self.toggle(connection, &queue).await
            }
            Action::ToggleFavorites => {
                self.play_favorites(connection, &queue).await
            }
            Action::ToggleWave => {
                if self.wave.peek().is_some() {
                    self.stop_wave(connection, &queue).await
                } else {
                    self.start_wave(connection, &queue).await
                }
            }
            Action::Play { recording, release }
            | Action::Enqueue { recording, release } => {
                self.wave.set(None);
                self.add_or_play(
                    connection,
                    &queue,
                    recording,
                    release,
                    matches!(action, Action::Play { .. }),
                )
                .await
            }
            Action::PlayCatalog(group) => {
                if *self.source.peek() == Some(QueueSource::Catalog(group)) {
                    self.toggle(connection, &queue).await
                } else {
                    self.catalog_collection(connection, &queue, group, true)
                        .await
                }
            }
            Action::EnqueueCatalog(group) => {
                self.catalog_collection(connection, &queue, group, false)
                    .await
            }
            Action::Playlist {
                id,
                action: PlaylistAction::Play(None),
            } if *self.source.peek() == Some(QueueSource::Playlist(id)) => {
                self.toggle(connection, &queue).await
            }
            Action::Playlist { id, action } => {
                self.playlist_collection(connection, &queue, id, action)
                    .await
            }
            Action::Select(position) => {
                self.select(connection, &queue, position, 0).await
            }
            Action::Remove(position) => {
                self.remove(connection, &queue, Some(position)).await
            }
            Action::Clear => self.remove(connection, &queue, None).await,
            Action::Toggle => self.toggle(connection, &queue).await,
            Action::Move { previous, ended } => {
                self.advance(connection, &queue, previous, ended).await
            }
            Action::Seek(position) => {
                self.seek(connection, &queue, position).await
            }
            Action::Retry => {
                if self.loaded.peek().is_some() {
                    self.retry_loaded(connection).await
                } else {
                    self.toggle(connection, &queue).await
                }
            }
            Action::Checkpoint => {
                if self.loaded.peek().is_some() {
                    self.checkpoint(connection, &queue).await?;
                }
                Ok(())
            }
            Action::SignOut => {
                let loaded = self.loaded.peek().is_some();
                self.finish();
                if let Some(audio) = audio() {
                    let _ = audio.pause();
                }
                if loaded {
                    self.checkpoint(connection, &queue).await?;
                }
                Ok(())
            }
        }
    }

    /// Resolve a playable file before stopping the previous track.
    async fn select(
        mut self,
        connection: &Connection,
        queue: &Queue,
        position: i64,
        offset: i64,
    ) -> Result<(), Error> {
        let Some(item) =
            queue.items.iter().find(|item| item.position == position)
        else {
            return Ok(());
        };
        let recording = connection.recording(item.recording_id).await?;
        let wave_file = self
            .wave
            .peek()
            .as_ref()
            .and_then(|wave| wave.file(recording.id))
            .filter(|id| recording.files.iter().any(|file| file.id == *id));
        let Some(file) = wave_file.or_else(|| compatible(&recording)) else {
            self.notice.set(Some(tr("player-unsupported-audio").into()));
            return Ok(());
        };
        let ticket = connection.media_ticket(recording.id, file).await?;
        self.stop();
        let updated = if queue.current_position == Some(position)
            && queue.position_ms == offset
        {
            queue.clone()
        } else {
            connection
                .save_position(queue.version, position, offset)
                .await?
        };
        self.adopt(updated);
        self.order.write().selected(position);
        if let Some(wave) = self.wave.write().as_mut() {
            wave.selected(recording.id);
        }
        self.duration.set(recording.duration_ms);
        self.install(
            MediaSource::Library {
                recording: recording.id,
                file,
            },
            ticket,
            offset,
            true,
        );
        Ok(())
    }

    /// Resume the current source or acquire a fresh ticket when required.
    async fn toggle(
        self,
        connection: &Connection,
        queue: &Queue,
    ) -> Result<(), Error> {
        let Some(audio) = audio() else { return Ok(()) };
        if *self.media_error.peek() {
            return self.retry_loaded(connection).await;
        }
        if !audio.paused() {
            let _ = audio.pause();
            return self.checkpoint(connection, queue).await;
        }
        let expired = self
            .loaded
            .peek()
            .as_ref()
            .map(|loaded| loaded.expires_at <= unix_seconds());
        match expired {
            Some(true) => {
                self.renew(connection, self.current_offset(queue), true)
                    .await
            }
            Some(false) => {
                self.play_audio(audio);
                Ok(())
            }
            None => {
                if let Some(position) = queue
                    .current_position
                    .or_else(|| queue.items.first().map(|item| item.position))
                {
                    self.select(
                        connection,
                        queue,
                        position,
                        queue.position_ms,
                    )
                    .await?;
                }
                Ok(())
            }
        }
    }

    /// Distinguish manual skips from the end of a track for repeat mode.
    async fn advance(
        mut self,
        connection: &Connection,
        queue: &Queue,
        previous: bool,
        ended: bool,
    ) -> Result<(), Error> {
        let Some(current) = queue.current_position else {
            return Ok(());
        };
        if self.wave.peek().is_some() {
            return if previous {
                self.rewind_wave(connection, queue, current).await
            } else {
                self.advance_wave(connection, queue, ended).await
            };
        }
        let restart = previous
            && !*self.media_error.peek()
            && self.current_offset(queue) > 3000;
        if ended {
            self.finish();
        }
        let fresh = connection.queue().await?;
        let changed = fresh.version != queue.version;
        self.sync_queue(fresh.clone());
        let Some(position) = fresh.current_position else {
            return Ok(());
        };
        let selected = |snapshot: &Queue, p: i64| {
            snapshot
                .items
                .iter()
                .find(|item| item.position == p)
                .map(|item| item.recording_id)
        };
        if changed && selected(&fresh, position) != selected(queue, current) {
            self.notice.set(Some(tr("player-queue-reloaded").into()));
            return Ok(());
        }
        let queue = &fresh;
        let size = queue.items.len() as i64;
        let playable = |p: i64| {
            queue
                .items
                .get(p as usize - 1)
                .is_some_and(|item| item.has_audio)
        };
        let next = if previous && restart && playable(position) {
            Some(position)
        } else if previous {
            let order = self.order.peek();
            let mut cursor = position;
            (0..size).find_map(|_| {
                cursor = order.previous(cursor, size);
                playable(cursor).then_some(cursor)
            })
        } else {
            let entropy = (js_sys::Math::random() * u32::MAX as f64) as usize;
            self.order
                .write()
                .next_available(position, size, ended, entropy, playable)
        };
        if let Some(next) = next {
            return self.select(connection, queue, next, 0).await;
        }
        if !ended {
            self.notice.set(Some(tr("player-queue-end").into()));
        }
        if ended {
            self.stop();
            self.source.set(None);
            let mut position = self.position;
            position.set(0);
            self.checkpoint(connection, queue).await?;
        }
        Ok(())
    }

    /// Preserve pause state and persist the bounded playback offset.
    async fn seek(
        mut self,
        connection: &Connection,
        queue: &Queue,
        position: i64,
    ) -> Result<(), Error> {
        let Some(expires_at) =
            self.loaded.peek().as_ref().map(|loaded| loaded.expires_at)
        else {
            return Ok(());
        };
        let position =
            position.clamp(0, self.duration.peek().unwrap_or(i64::MAX).max(0));
        let was_playing = *self.playing.peek();
        self.interrupt();
        if *self.media_error.peek() || expires_at <= unix_seconds() {
            self.renew(connection, position, was_playing).await?;
        } else if let Some(audio) = audio() {
            audio.set_current_time(position as f64 / 1000.0);
        }
        self.position.set(position);
        self.checkpoint(connection, queue).await
    }

    /// Scans can change availability without changing the queue version.
    /// Keep the browser offset when refreshing the same selection.
    fn sync_queue(mut self, queue: Queue) {
        let previous = self.queue.peek();
        let same_version = previous
            .as_ref()
            .is_some_and(|q| q.version == queue.version);
        drop(previous);
        if same_version {
            self.queue.set(Some(queue));
        } else {
            self.stop();
            self.wave.set(None);
            self.source.set(None);
            self.order.write().reset();
            self.adopt(queue);
        }
    }

    /// Replace both the queue snapshot and its local clock.
    fn adopt(mut self, queue: Queue) {
        self.position.set(queue.position_ms);
        self.queue.set(Some(queue));
    }

    /// Keep the library offset independent of the radio clock.
    fn current_offset(self, queue: &Queue) -> i64 {
        if self.radio.peek().is_some() {
            return queue.position_ms;
        }
        if queue.current_position.is_some() {
            *self.position.peek()
        } else {
            0
        }
    }

    /// Write the current position only when the offset has changed.
    async fn checkpoint(
        mut self,
        connection: &Connection,
        queue: &Queue,
    ) -> Result<(), Error> {
        let offset = self.current_offset(queue);
        if let Some(position) = queue.current_position
            && offset != queue.position_ms
        {
            let updated = connection
                .save_position(queue.version, position, offset)
                .await?;
            self.queue.set(Some(updated));
        }
        Ok(())
    }
}

/// Locate the account audio element while the player bar is mounted.
fn audio() -> Option<HtmlAudioElement> {
    web_sys::window()?
        .document()?
        .get_element_by_id(AUDIO_ID)?
        .dyn_into()
        .ok()
}

/// Initial volume and sound preference for independent audio previews.
pub(crate) fn audio_settings() -> (f64, bool) {
    audio().map_or((1.0, false), |media| (media.volume(), !media.muted()))
}

/// Bind catalog format labels to the browser's native support probe.
const AUDIO_FORMATS: &[(&str, &str)] = &[
    ("mp3", "audio/mpeg"),
    ("flac", "audio/flac"),
    ("mp4", "audio/mp4"),
    ("aac", "audio/aac"),
    ("wav", "audio/wav"),
    ("opus", "audio/ogg; codecs=opus"),
    ("vorbis", "audio/ogg; codecs=vorbis"),
];

/// Accept formats for which the browser reports possible playback.
fn supported_formats() -> Vec<&'static str> {
    let Some(audio) = audio() else {
        return Vec::new();
    };
    AUDIO_FORMATS
        .iter()
        .filter_map(|&(format, mime)| {
            (!audio.can_play_type(mime).is_empty()).then_some(format)
        })
        .collect()
}

/// Pick the first file supported by the current browser.
pub(crate) fn compatible(recording: &Recording) -> Option<i64> {
    let formats = supported_formats();
    recording
        .files
        .iter()
        .find(|file| formats.contains(&file.format.as_str()))
        .map(|file| file.id)
}

/// Compare ticket expiry against browser wall time.
fn unix_seconds() -> i64 {
    (js_sys::Date::now() / 1000.0) as i64
}

/// Convert browser seconds to nonnegative queue offsets.
fn milliseconds(value: f64) -> i64 {
    (value.max(0.0) * 1000.0) as i64
}

/// Format millisecond positions as minutes and zero-padded seconds.
fn stamp(value: i64) -> String {
    let seconds = value / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
