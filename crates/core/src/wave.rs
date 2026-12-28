//! Rolling playback for any Shprotify client. The caller owns audio,
//! listening reports and queue persistence. These requests never write
//! the account's server queue.

use std::collections::{HashSet, VecDeque};

use crate::{Connection, Error, Reaction, WaveRequest, WaveTrack};

const LOOKAHEAD: usize = 4;
const KEEP_BEHIND: usize = 10;
const RECENT_LIMIT: usize = 100;

/// A nonempty My Wave queue with a current occurrence and recent plays.
///
/// Transitions return a new snapshot. Commit it only after the client
/// accepts the selection. Dropping a pending request leaves the previous
/// snapshot intact. Discard the wave when switching accounts or sources.
/// Repeating and shuffling are not part of this playback mode.
#[derive(Clone)]
pub struct Wave {
    tracks: Vec<WaveTrack>,
    index: usize,
    recent: VecDeque<i64>,
}

impl Wave {
    /// Request the initial batch in the player's supported audio formats.
    /// An empty library or no compatible suggestions returns `Ok(None)`.
    ///
    /// # Errors
    ///
    /// Returns authentication, validation or transport errors from the API.
    pub async fn start(
        client: &Connection,
        formats: &[&str],
    ) -> Result<Option<Self>, Error> {
        let limit = LOOKAHEAD.min(client.capabilities().limits.collection);
        if limit == 0 {
            return Ok(None);
        }
        let tracks = client
            .wave_tracks(&WaveRequest {
                limit,
                formats,
                exclude_ids: &[],
                recent_ids: &[],
            })
            .await?;
        Ok(Self::initial(tracks))
    }

    fn initial(tracks: Vec<WaveTrack>) -> Option<Self> {
        let first = tracks.first()?.recording_id;
        Some(Self {
            tracks,
            index: 0,
            recent: VecDeque::from([first]),
        })
    }

    /// Retained history, current track and upcoming tracks in play order.
    pub fn tracks(&self) -> &[WaveTrack] {
        &self.tracks
    }

    /// Zero-based index of the current occurrence in [Self::tracks].
    pub fn index(&self) -> usize {
        self.index
    }

    /// Use the returned file ID to play the server's compatible source.
    pub fn current(&self) -> WaveTrack {
        self.tracks[self.index]
    }

    /// Advance at EOF or on a manual skip. Submit any completed listening
    /// report first so the server can use it when selecting more tracks.
    /// Returns `Ok(None)` if there is no eligible next recording.
    ///
    /// # Errors
    ///
    /// Returns reaction lookup and session errors. A failed refill can
    /// be deferred while the queue still has eligible tracks.
    pub async fn next(
        &self,
        client: &Connection,
        formats: &[&str],
    ) -> Result<Option<Self>, Error> {
        let tail = &self.tracks[self.index + 1..];
        let allowed = eligible(client, tail).await?;
        let mut next =
            self.roll(&allowed, client.capabilities().limits.collection);
        let upcoming = &next.tracks[next.index + 1..];
        let target = refill_size(
            upcoming.len(),
            next.tracks.len(),
            client.capabilities().limits.collection,
        );
        if target > 0 {
            let extra = self.refill(client, formats, upcoming, target).await?;
            next.tracks.extend(extra);
        }
        let index = next.index + 1;
        Ok(next.select(index))
    }

    /// Restart after three seconds, otherwise move back to the nearest
    /// eligible occurrence. Returns `Ok(None)` if none remain.
    ///
    /// # Errors
    ///
    /// Returns session and reaction lookup errors from the API.
    pub async fn previous(
        &self,
        client: &Connection,
        elapsed_ms: u64,
    ) -> Result<Option<Self>, Error> {
        let start = if elapsed_ms > 3000 {
            self.index
        } else {
            self.index.saturating_sub(1)
        };
        let history = &self.tracks[..=start];
        let allowed = eligible(client, history).await?;
        Ok(history
            .iter()
            .rposition(|t| allowed.contains(&t.recording_id))
            .and_then(|index| self.clone().select(index)))
    }

    /// Keep a bounded history before the old current occurrence. Reserve
    /// capacity for the next track even with a small server queue.
    fn roll(&self, allowed: &HashSet<i64>, capacity: usize) -> Self {
        let keep = KEEP_BEHIND.min(capacity.saturating_sub(2));
        let start = self.index.saturating_sub(keep);
        let mut tracks = self.tracks[start..=self.index].to_vec();
        let index = tracks.len() - 1;
        tracks.extend(
            self.tracks[self.index + 1..]
                .iter()
                .filter(|t| allowed.contains(&t.recording_id))
                .copied(),
        );
        Self {
            tracks,
            index,
            recent: self.recent.clone(),
        }
    }

    /// A duplicate moves to the front of the recent list without
    /// collapsing separate occurrences of the same recording in the queue.
    /// Jump to a zero-based occurrence selected from the visible list.
    pub fn select(mut self, index: usize) -> Option<Self> {
        let id = self.tracks.get(index)?.recording_id;
        self.index = index;
        self.recent.retain(|&old| old != id);
        self.recent.push_front(id);
        self.recent.truncate(RECENT_LIMIT);
        Some(self)
    }

    /// Continue after the queued tail. Relax exclusions only when the
    /// last track would otherwise end a tiny library's wave.
    async fn refill(
        &self,
        client: &Connection,
        formats: &[&str],
        upcoming: &[WaveTrack],
        limit: usize,
    ) -> Result<Vec<WaveTrack>, Error> {
        let mut exclude: Vec<_> =
            upcoming.iter().map(|t| t.recording_id).collect();
        let tail = exclude
            .last()
            .copied()
            .unwrap_or(self.current().recording_id);
        exclude.push(self.current().recording_id);
        let recent: Vec<_> = self.recent.iter().copied().collect();
        let mut request = WaveRequest {
            limit,
            formats,
            exclude_ids: &exclude,
            recent_ids: &recent,
        };
        match client.wave_tracks_after(&request, Some(tail)).await {
            Ok(tracks) if tracks.is_empty() && upcoming.is_empty() => {
                request.exclude_ids = &[];
                client.wave_tracks_after(&request, Some(tail)).await
            }
            Err(error) if !upcoming.is_empty() && !error.is_unauthorized() => {
                Ok(vec![])
            }
            result => result,
        }
    }
}

fn refill_size(upcoming: usize, used: usize, capacity: usize) -> usize {
    if upcoming > 2 {
        return 0;
    }
    (LOOKAHEAD - upcoming).min(capacity.saturating_sub(used))
}

/// A recording removed or disliked by another client may still be queued.
async fn eligible(
    client: &Connection,
    tracks: &[WaveTrack],
) -> Result<HashSet<i64>, Error> {
    let mut ids: Vec<_> = tracks.iter().map(|t| t.recording_id).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashSet::new());
    }
    let reactions = client.recording_reactions(&ids).await?;
    Ok(reactions
        .items
        .into_iter()
        .filter(|item| item.reaction != Some(Reaction::Dislike))
        .map(|item| item.recording_id)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: i64) -> WaveTrack {
        WaveTrack {
            recording_id: id,
            file_id: id + 50,
        }
    }

    #[test]
    fn empty_batches_and_missing_positions_are_not_playable() {
        assert!(Wave::initial(vec![]).is_none());
        let wave = Wave::initial(vec![track(1)]).unwrap();
        assert!(wave.select(1).is_none());
    }

    #[test]
    fn rolling_preserves_source_and_history_but_filters_the_tail() {
        let wave = Wave::initial((1..=16).map(track).collect())
            .unwrap()
            .select(12)
            .unwrap();
        let next = wave.roll(&HashSet::from([15, 16]), 100);
        assert_eq!(next.index(), KEEP_BEHIND);
        assert_eq!(next.tracks()[0].recording_id, 3);
        assert_eq!(next.current().file_id, 63);
        assert_eq!(next.select(11).unwrap().current().recording_id, 15);
        assert_eq!(wave.index(), 12);
        assert_eq!(wave.tracks()[13].recording_id, 14);
    }

    #[test]
    fn repeated_occurrences_do_not_crowd_out_recent_recordings() {
        let mut wave = Wave::initial((1..=110).map(track).collect()).unwrap();
        for index in 1..110 {
            wave = wave.select(index).unwrap();
        }
        let wave = wave.select(108).unwrap();
        assert_eq!(wave.recent.len(), RECENT_LIMIT);
        assert_eq!(wave.recent.front(), Some(&109));
        assert_eq!(wave.recent.back(), Some(&11));
        assert_eq!(wave.tracks().len(), 110);
    }

    #[test]
    fn refill_waits_for_a_short_tail_and_respects_capacity() {
        assert_eq!(refill_size(3, 5, 100), 0);
        assert_eq!(refill_size(2, 5, 100), 2);
        assert_eq!(refill_size(0, 5, 6), 1);
        assert_eq!(refill_size(0, 5, 5), 0);
    }
}
