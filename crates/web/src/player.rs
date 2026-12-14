//! Browser audio lifecycle and the versioned playback queue.

use std::collections::{HashSet, VecDeque};

use dioxus::{
    core::{Runtime, ScopeId, current_scope_id},
    prelude::*,
};
use shprotify_core::{
    Connection, Error, Listening, MediaTicket, PlaybackOrder, PlaybackReport,
    PlaybackTarget, Queue, Recording, Repeat,
};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::HtmlAudioElement;

use crate::{catalog::CatalogGroup, session::AppState};

mod artwork_motion;
mod expanded;
mod media_session;
mod panel;
mod radio;
mod volume;
mod wave;
pub(crate) use panel::{
    CatalogActions, PlayActions, PlayCollection, PlayerBar, TrackMoreActions,
};
use wave::Wave;

const AUDIO_ID: &str = "shprotify-audio";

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
    /// Release chosen in this tab for each one-based queue occurrence.
    release_sources: Signal<Vec<Option<i64>>>,
    order: Signal<PlaybackOrder>,
    loaded: Signal<Option<Loaded>>,
    listening: Signal<Option<Listening>>,
    reports: Signal<VecDeque<PlaybackReport>>,
    history_revision: Signal<u64>,
    account: Option<i64>,
    media_error: Signal<bool>,
    position: Signal<i64>,
    duration: Signal<Option<i64>>,
    playing: Signal<bool>,
    busy: Signal<bool>,
    notice: Signal<Option<String>>,
    show_queue: Signal<bool>,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum QueueSource {
    Mix(Mix),
    Favorites,
    Playlist(i64),
    Catalog(CatalogGroup),
}

#[derive(Clone, Copy)]
enum MediaSource {
    Library { recording: i64, file: i64 },
    Preview { job: i64 },
}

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

#[derive(Clone, Copy)]
enum PlaylistAction {
    Play(Option<PlaylistPosition>),
    Shuffle,
    Enqueue,
}

#[derive(Clone, Copy)]
enum Action<'a> {
    Load,
    ToggleWave,
    TogglePicks(i64),
    ToggleShared(&'a str),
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
    pub(crate) fn new(account: Option<i64>) -> Self {
        Self {
            owner: current_scope_id(),
            queue: Signal::new(None),
            wave: Signal::new(None),
            radio: Signal::new(None),
            source: Signal::new(None),
            release_sources: Signal::new(Vec::new()),
            order: Signal::new(PlaybackOrder::default()),
            loaded: Signal::new(None),
            listening: Signal::new(None),
            reports: Signal::new(load_reports(account)),
            history_revision: Signal::new(0),
            account,
            media_error: Signal::new(false),
            position: Signal::new(0),
            duration: Signal::new(None),
            playing: Signal::new(false),
            busy: Signal::new(false),
            notice: Signal::new(None),
            show_queue: Signal::new(false),
        }
    }

    /// Whether an action currently holds the queue and audio controls.
    pub(crate) fn busy(self) -> bool {
        (self.busy)()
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
                self.notice.set(Some(
                    "The server changed playback state. Queue reloaded."
                        .into(),
                ));
                if let Ok(queue) = connection.queue().await {
                    self.wave.set(None);
                    self.radio.set(None);
                    self.source.set(None);
                    self.stop();
                    self.release_sources.write().clear();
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
                self.notice
                    .set(Some("This track is no longer available.".into()));
            } else {
                self.notice.set(Some(message(error)));
            }
        }
        let history = self.flush(&connection).await;
        if let Err(error) = &history
            && !error.is_unauthorized()
            && self.notice.peek().is_none()
        {
            self.notice.set(Some(
                "Listening history will retry automatically for this account."
                    .into(),
            ));
        }
        drop(lock);
        if result.as_ref().is_err_and(Error::is_unauthorized) {
            let _ = app.check(revision, result);
        } else {
            let _ = app.check(revision, history);
        }
    }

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
            Action::ToggleMix(mix, _)
                if *self.source.peek() == Some(QueueSource::Mix(mix)) =>
            {
                self.toggle(connection, &queue).await
            }
            Action::ToggleMix(_, []) => {
                self.notice.set(Some(
                    "No tracks in this mix can play in this browser.".into(),
                ));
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

    async fn add_or_play(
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
            self.select(connection, queue, position, 0).await?;
            self.source.set(None);
            if release.is_some() {
                let mut sources = self.release_sources.write();
                sources.resize(queue.items.len(), None);
                if let Some(source) = sources.get_mut(position as usize - 1) {
                    *source = release;
                }
            }
            return Ok(());
        }
        if queue.items.len() >= connection.capabilities().collection_limit {
            self.notice.set(Some("The playback queue is full.".into()));
            return Ok(());
        }
        let mut ids: Vec<_> =
            queue.items.iter().map(|item| item.recording_id).collect();
        ids.push(id);
        let offset = self.current_offset(queue);
        let updated = connection
            .replace_queue(queue.version, &ids, queue.current_position, offset)
            .await?;
        self.source.set(None);
        {
            let mut sources = self.release_sources.write();
            sources.resize(queue.items.len(), None);
            sources.push(release);
        }
        self.queue.set(Some(updated.clone()));
        if play {
            self.select(connection, &updated, ids.len() as i64, 0).await
        } else {
            self.notice.set(Some("Added to queue.".into()));
            Ok(())
        }
    }

    async fn remove(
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
            .map(|item| item.recording_id)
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
            .replace_queue(queue.version, &ids, selected, offset)
            .await?;
        self.source.set(None);
        {
            let mut sources = self.release_sources.write();
            sources.resize(queue.items.len(), None);
            if let Some(position) = remove {
                if let Some(index) = queue
                    .items
                    .iter()
                    .position(|item| item.position == position)
                {
                    sources.remove(index);
                }
            } else {
                sources.clear();
            }
        }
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

    async fn catalog_collection(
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
                "This collection exceeds the available queue space.".into(),
            ));
            return Ok(());
        };
        if ids.is_empty() {
            self.notice.set(Some(
                "No tracks in this collection can play in this browser."
                    .into(),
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
                "This collection exceeds the available queue space.".into(),
            ));
            return Ok(());
        }
        let recordings: Vec<_> = queue
            .items
            .iter()
            .map(|item| item.recording_id)
            .chain(ids.iter().copied())
            .collect();
        let updated = connection
            .replace_queue(
                queue.version,
                &recordings,
                queue.current_position,
                self.current_offset(queue),
            )
            .await?;
        {
            let mut sources = self.release_sources.write();
            sources.resize(existing, None);
            sources.resize(recordings.len(), release);
        }
        self.source.set(None);
        self.queue.set(Some(updated));
        self.notice
            .set(Some(format!("Added {} tracks to queue.", ids.len())));
        Ok(())
    }

    async fn play_favorites(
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
                    "Favorites exceed the playback queue limit.".into(),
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
                .set(Some("No favorites can play in this browser.".into()));
            return Ok(());
        }
        self.start_collection(connection, queue, &ids, None, 1)
            .await?;
        self.source.set(Some(QueueSource::Favorites));
        Ok(())
    }

    async fn playlist_collection(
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
                    "The selected playlist track cannot play in this browser."
                } else {
                    "No tracks in this playlist can play in this browser."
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

    async fn start_collection(
        mut self,
        connection: &Connection,
        queue: &Queue,
        ids: &[i64],
        release: Option<i64>,
        position: i64,
    ) -> Result<(), Error> {
        let updated = connection
            .replace_queue(queue.version, ids, Some(position), 0)
            .await?;
        self.stop();
        self.wave.set(None);
        self.source.set(None);
        self.release_sources.set(vec![release; ids.len()]);
        self.adopt(updated.clone());
        self.order.write().reset();
        self.select(connection, &updated, position, 0).await
    }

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
            self.notice.set(Some(
                "This recording has no audio this browser can play.".into(),
            ));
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
            self.notice
                .set(Some("The queue changed and was reloaded.".into()));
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
            self.notice.set(Some(
                "No more playable tracks in this direction.".into(),
            ));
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

    async fn retry_loaded(self, connection: &Connection) -> Result<(), Error> {
        // Release the signal read before the new source writes its offset.
        let offset = *self.position.peek();
        self.renew(connection, offset, true).await
    }

    async fn renew(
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
        let (file, ticket) =
            match connection.media_ticket(recording, file).await {
                Ok(ticket) => (file, ticket),
                Err(Error::Http(error)) if error.status().as_u16() == 404 => {
                    // A managed replacement publishes a fresh file ID.
                    let current = connection.recording(recording).await?;
                    let Some(replacement) =
                        compatible(&current).filter(|id| *id != file)
                    else {
                        self.media_error.set(true);
                        self.notice.set(Some(
                        "Audio unavailable. Restore the file and scan again."
                            .into(),
                    ));
                        return Ok(());
                    };
                    let ticket = connection
                        .media_ticket(recording, replacement)
                        .await?;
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

    fn install(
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
        audio.set_src(&ticket.url);
        audio.load();
    }

    /// Restore the pending seek after the browser has parsed the new source.
    async fn metadata(mut self) {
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
    fn play_audio(mut self, audio: HtmlAudioElement) {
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
                self.notice.set(Some(
                    "Playback could not start. Press Play to retry.".into(),
                ));
            }
        });
    }

    fn playing(mut self) {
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
                    .as_ref()
                    .and_then(|queue| queue.current_position)
                    .and_then(|position| usize::try_from(position - 1).ok())
                    .and_then(|index| {
                        self.release_sources
                            .peek()
                            .get(index)
                            .copied()
                            .flatten()
                    });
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

    fn paused(mut self) {
        self.playing.set(false);
        self.interrupt();
    }

    fn sample(mut self) {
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

    fn interrupt(mut self) {
        if let Some(listening) = self.listening.write().as_mut() {
            listening.interrupt();
        }
    }

    fn finish(mut self) {
        let listening = self.listening.write().take();
        if let Some(report) =
            listening.and_then(|event| event.finish(*self.duration.peek()))
        {
            self.reports.write().push_back(report);
            self.persist_reports();
        }
    }

    fn stop(mut self) {
        self.finish();
        self.media_error.set(false);
        self.loaded.set(None);
        self.playing.set(false);
        self.duration.set(None);
        if let Some(audio) = audio() {
            let _ = audio.pause();
            let _ = audio.remove_attribute("src");
            audio.load();
        }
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
            self.release_sources.write().clear();
            self.order.write().reset();
            self.adopt(queue);
        }
    }

    fn adopt(mut self, queue: Queue) {
        self.position.set(queue.position_ms);
        self.queue.set(Some(queue));
    }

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

    /// Keep the report queued until the server acknowledges its event ID.
    async fn flush(mut self, connection: &Connection) -> Result<(), Error> {
        let mut saved = false;
        let result = loop {
            let next = self.reports.peek().front().cloned();
            let Some(report) = next else { break Ok(()) };
            if let Err(error) = connection.report_playback(&report).await {
                break Err(error);
            }
            self.reports.write().pop_front();
            self.persist_reports();
            saved = true;
        };
        if saved {
            *self.history_revision.write() += 1;
        }
        result
    }

    fn persist_reports(self) {
        if let Some((storage, key)) = report_storage(self.account) {
            let reports = self.reports.peek();
            if reports.is_empty() {
                let _ = storage.remove_item(&key);
            } else if let Ok(value) = serde_json::to_string(&*reports) {
                let _ = storage.set_item(&key, &value);
            }
        }
    }
}

fn report_storage(account: Option<i64>) -> Option<(web_sys::Storage, String)> {
    let storage = web_sys::window()?.local_storage().ok()??;
    Some((storage, format!("shprotify.playback-reports.{}", account?)))
}

fn load_reports(account: Option<i64>) -> VecDeque<PlaybackReport> {
    report_storage(account)
        .and_then(|(storage, key)| storage.get_item(&key).ok().flatten())
        .and_then(|value| serde_json::from_str(&value).ok())
        .unwrap_or_default()
}

fn audio() -> Option<HtmlAudioElement> {
    web_sys::window()?
        .document()?
        .get_element_by_id(AUDIO_ID)?
        .dyn_into()
        .ok()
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

fn compatible(recording: &Recording) -> Option<i64> {
    let formats = supported_formats();
    recording
        .files
        .iter()
        .find(|file| formats.contains(&file.format.as_str()))
        .map(|file| file.id)
}

fn unix_seconds() -> i64 {
    (js_sys::Date::now() / 1000.0) as i64
}

fn milliseconds(value: f64) -> i64 {
    (value.max(0.0) * 1000.0) as i64
}

fn stamp(value: i64) -> String {
    let seconds = value / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn message(error: &Error) -> String {
    match error {
        Error::Http(response) => response.message().map(str::to_owned),
        _ => None,
    }
    .unwrap_or_else(|| error.to_string())
}
