//! A private Personal Picks queue using the shared playback element.

use crate::i18n::tr;
use dioxus::prelude::*;
use gloo_timers::future::TimeoutFuture;
use shprotify_core::{
    Connection, Error, ImportJob, ImportReview, MediaTicket, Recommendation,
};

use super::{Action, MediaSource, Player, Runtime, audio, unix_seconds};
use crate::session::AppState;

/// Identity of a private feed or a server-wide collection.
#[derive(PartialEq, Eq)]
pub(super) enum RadioFeed {
    Personal(i64),
    Shared(String),
}

/// A fixed edition of the recommendations, local to this playback session.
pub(super) struct Radio {
    feed: RadioFeed,
    pub(super) items: Vec<Recommendation>,
    pub(super) index: usize,
    finished: bool,
}

impl Player {
    /// Whether this tab is playing a Personal Picks snapshot.
    pub(crate) fn radio_active(self) -> bool {
        self.radio.read().is_some()
    }

    /// Whether the current radio queue came from a server-wide collection.
    pub(crate) fn shared_radio_active(self) -> bool {
        self.radio
            .read()
            .as_ref()
            .is_some_and(|radio| matches!(&radio.feed, RadioFeed::Shared(_)))
    }

    /// Show pause only for the currently playing feed.
    pub(crate) fn picks_playing(self, feed: Option<i64>) -> bool {
        self.radio
            .read()
            .as_ref()
            .is_some_and(|radio| matches!(radio.feed, RadioFeed::Personal(id) if Some(id) == feed))
            && (self.playing)()
    }

    /// Start or toggle the current Personal Picks radio.
    pub(crate) fn play_picks(self, app: AppState, feed: i64) {
        self.dispatch(app, Action::TogglePicks(feed));
    }

    /// Whether this shared collection is currently playing.
    pub(crate) fn shared_playing(self, id: &str) -> bool {
        self.radio.read().as_ref().is_some_and(|radio| {
            matches!(&radio.feed, RadioFeed::Shared(current) if current == id)
        }) && (self.playing)()
    }

    /// Start or toggle radio for a shared collection.
    pub(crate) fn play_shared(self, app: AppState, id: String) {
        Runtime::current().spawn(self.owner, async move {
            self.run(app, Action::ToggleShared(&id)).await;
        });
    }

    /// Pause radio while its audio is reviewed for library import.
    pub(crate) fn pause_radio_for_review(self) {
        if self.radio_active()
            && let Some(audio) = audio()
        {
            let _ = audio.pause();
        }
    }

    /// Resolve the selected recommendation in this tab’s edition.
    pub(super) fn radio_item(self) -> Option<Recommendation> {
        let radio = self.radio.read();
        let radio = radio.as_ref()?;
        radio.items.get(radio.index).cloned()
    }

    /// Attribute a listen to its recommendation and discovery source.
    pub(super) fn radio_playback_target(
        self,
    ) -> Option<shprotify_core::PlaybackTarget> {
        let radio = self.radio.peek();
        let radio = radio.as_ref()?;
        let collection_id = match &radio.feed {
            RadioFeed::Personal(id) => format!("personal:{id}"),
            RadioFeed::Shared(id) => id.clone(),
        };
        Some(shprotify_core::PlaybackTarget::Discovery {
            candidate_id: radio.items.get(radio.index)?.id,
            collection_id,
        })
    }

    /// Toggle the current feed or resolve a new edition before switching.
    pub(super) async fn toggle_discovery(
        mut self,
        connection: &Connection,
        feed: RadioFeed,
    ) -> Result<(), Error> {
        if self
            .radio
            .peek()
            .as_ref()
            .is_some_and(|radio| radio.feed == feed)
        {
            return self.toggle_radio_audio(connection).await;
        }
        let items = match &feed {
            RadioFeed::Personal(id) => {
                connection.start_picks_radio(*id).await?
            }
            RadioFeed::Shared(id) => {
                connection.shared_collection_radio(id).await?
            }
        };
        if items.is_empty() {
            self.notice
                .set(Some(tr("player-recommendations-empty").into()));
            return Ok(());
        }
        // Preserve the library clock before the preview takes the element.
        if self.radio.peek().is_none() {
            let queue = self.queue.peek().clone();
            self.checkpoint(&queue);
            self.save_queue(false);
        }
        self.stop();
        self.wave.set(None);
        self.source.set(None);
        self.radio.set(Some(Radio {
            feed,
            items,
            index: 0,
            finished: false,
        }));
        self.play_radio_at(connection, 0, 1).await
    }

    /// Release preview state before returning to library playback.
    pub(super) fn leave_radio(mut self) {
        self.stop();
        self.radio.set(None);
        let position = self.queue.peek().position_ms;
        self.position.set(position);
    }

    /// Resume the preview with a fresh ticket when required.
    pub(super) async fn toggle_radio_audio(
        self,
        connection: &Connection,
    ) -> Result<(), Error> {
        let Some(audio) = audio() else { return Ok(()) };
        let Some(expiry) =
            self.loaded.peek().as_ref().map(|loaded| loaded.expires_at)
        else {
            let index =
                self.radio.peek().as_ref().map_or(0, |radio| radio.index);
            return self.play_radio_at(connection, index, 1).await;
        };
        if !audio.paused() {
            let _ = audio.pause();
        } else if *self.media_error.peek() || expiry <= unix_seconds() {
            self.retry_loaded(connection).await?;
        } else {
            self.play_audio(audio);
        }
        Ok(())
    }

    /// Seek within the preview without checkpointing the library queue.
    pub(super) async fn seek_radio(
        mut self,
        connection: &Connection,
        offset: i64,
    ) -> Result<(), Error> {
        let offset = offset.clamp(0, self.duration.peek().unwrap_or(i64::MAX));
        let expired = self
            .loaded
            .peek()
            .as_ref()
            .is_some_and(|loaded| loaded.expires_at <= unix_seconds());
        if let Some(audio) = audio() {
            if expired {
                self.renew(connection, offset, !audio.paused()).await?;
            } else {
                audio.set_current_time(offset as f64 / 1000.0);
            }
            self.position.set(offset);
        }
        Ok(())
    }

    /// Navigate the fixed recommendation list independently of the queue.
    pub(super) async fn move_radio(
        mut self,
        connection: &Connection,
        previous: bool,
    ) -> Result<(), Error> {
        let index = self.radio.peek().as_ref().map_or(0, |radio| radio.index);
        if previous && (index == 0 || *self.position.peek() >= 3_000) {
            return self.seek_radio(connection, 0).await;
        }
        let next = if previous { index - 1 } else { index + 1 };
        if self
            .radio
            .peek()
            .as_ref()
            .is_some_and(|radio| next >= radio.items.len())
        {
            self.stop();
            if let Some(radio) = self.radio.write().as_mut() {
                radio.finished = true;
            }
            self.position.set(0);
            self.notice
                .set(Some(tr("player-you-ve-reached-the-end-of").into()));
            return Ok(());
        }
        self.play_radio_at(connection, next, if previous { -1 } else { 1 })
            .await
    }

    /// Prepare a selected item and skip a bounded number of unavailable ones.
    pub(super) async fn play_radio_at(
        mut self,
        connection: &Connection,
        mut index: usize,
        step: isize,
    ) -> Result<(), Error> {
        self.stop();
        let mut skipped = false;
        let mut last_failure = None;
        for _ in 0..3 {
            let id = self
                .radio
                .peek()
                .as_ref()
                .and_then(|radio| radio.items.get(index))
                .map(|item| item.id);
            let Some(id) = id else { break };
            if let Some(radio) = self.radio.write().as_mut() {
                radio.index = index;
                radio.finished = false;
            }
            self.notice
                .set(Some(tr("player-preparing-recommendation-audio").into()));
            let outcome = prepare(connection, id, |job| {
                if job.status.is_active() {
                    let label = crate::imports::review::preparation_label(job);
                    self.notice.set(Some(label.into()));
                } else {
                    last_failure.clone_from(&job.message);
                }
            })
            .await;
            match outcome {
                Ok((job, review)) => {
                    self.install_preview(job, review, 0, true);
                    self.notice.set(
                        skipped.then(|| {
                            tr("player-recommendations-skipped").into()
                        }),
                    );
                    let next = self
                        .radio
                        .peek()
                        .as_ref()
                        .and_then(|radio| radio.items.get(index + 1))
                        .map(|item| item.id);
                    if let Some(next) = next {
                        let connection = connection.clone();
                        spawn(async move {
                            let _ = connection.prefetch_candidate(next).await;
                        });
                    }
                    return Ok(());
                }
                Err(error) if error.is_unauthorized() => return Err(error),
                Err(_) => skipped = true,
            }
            let Some(next) = index.checked_add_signed(step) else {
                break;
            };
            index = next;
        }
        self.notice
            .set(Some(last_failure.unwrap_or_else(|| {
                tr("player-recommendations-failed").into()
            })));
        Ok(())
    }

    /// Bind the preview to the import job used for ticket renewal.
    pub(super) fn install_preview(
        mut self,
        job: i64,
        review: ImportReview,
        offset: i64,
        play: bool,
    ) {
        self.duration
            .set(review.audio_properties.and_then(|audio| audio.duration_ms));
        self.install(
            MediaSource::Preview { job },
            MediaTicket {
                url: review.stream_url,
                // Draft tickets expire after 15 minutes. Renew just before then.
                expires_at: unix_seconds() + 14 * 60,
            },
            offset,
            play,
        );
    }
}

/// Wait for the candidate import to finish before fetching its review.
async fn prepare(
    connection: &Connection,
    id: i64,
    mut progress: impl FnMut(&ImportJob),
) -> Result<(i64, ImportReview), Error> {
    let mut job = connection.radio_candidate(id).await?;
    while job.status.is_active() {
        progress(&job);
        TimeoutFuture::new(1_000).await;
        job = connection.import_job(job.id).await?;
    }
    progress(&job);
    Ok((job.id, connection.import_review(job.id).await?))
}
