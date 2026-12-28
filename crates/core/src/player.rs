//! Playback decisions and listening measurement independent of the renderer.

use shprotify_sdk::{PlaybackReport, PlaybackTarget};

/// Choose a Year in Music excerpt as a half-open range in milliseconds.
///
/// Play from 35% to the end. Move earlier on short tracks to leave at
/// least twenty seconds when possible. Nonpositive durations are empty.
///
/// # Examples
///
/// ```
/// use shprotify_core::story_excerpt;
///
/// assert_eq!(story_excerpt(180_000), 63_000..180_000);
/// assert_eq!(story_excerpt(12_000), 0..12_000);
/// ```
#[must_use]
pub fn story_excerpt(duration_ms: i64) -> std::ops::Range<i64> {
    let duration = duration_ms.max(0);
    let latest = (duration - 20_000).max(0);
    let start = (duration.saturating_mul(35) / 100).min(latest);
    start..duration
}

/// How automatic advancement handles the end of a track.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Repeat {
    /// Stop when the queue has finished.
    #[default]
    Off,
    /// Start a new traversal when the queue has finished.
    All,
    /// Play the current occurrence again when it ends.
    One,
}

/// Traversal state for a queue with one-based occurrence numbers.
///
/// Pass positions in `1..=size`, even when multiple positions refer to
/// the same recording. Call [`Self::reset`] after changing the order.
#[derive(Default)]
pub struct PlaybackOrder {
    /// Repeat mode.
    pub repeat: Repeat,
    shuffle: bool,
    visited: Vec<i64>,
}

impl PlaybackOrder {
    /// Whether shuffle is active.
    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    /// Switch traversal modes and start a fresh shuffle cycle.
    pub fn set_shuffle(&mut self, shuffle: bool) {
        self.shuffle = shuffle;
        self.reset();
    }

    /// Clear shuffle history after the queue order changes.
    pub fn reset(&mut self) {
        self.visited.clear();
    }

    /// Record a played or manually selected occurrence.
    pub fn selected(&mut self, position: i64) {
        if self.shuffle && !self.visited.contains(&position) {
            self.visited.push(position);
        }
    }

    /// Previous occurrence in playback order, or the current item to restart.
    pub fn previous(&self, current: i64, size: i64) -> i64 {
        if self.shuffle {
            return self
                .visited
                .iter()
                .position(|position| *position == current)
                .and_then(|index| index.checked_sub(1))
                .map_or(current, |index| self.visited[index]);
        }
        match (current, self.repeat) {
            (1, Repeat::All) => size,
            (1, _) => 1,
            _ => current - 1,
        }
    }

    /// Choose the next one-based occurrence, if another should play.
    ///
    /// Use `natural_end` for an automatic transition after the media ends.
    /// [`Repeat::One`] applies to that transition only. The caller supplies
    /// entropy for shuffle, then records the chosen occurrence with
    /// [`Self::selected`] once playback starts.
    ///
    /// # Examples
    ///
    /// ```
    /// use shprotify_core::{PlaybackOrder, Repeat};
    ///
    /// let mut order = PlaybackOrder::default();
    /// assert_eq!(order.next(1, 2, true, 0), Some(2));
    /// assert_eq!(order.next(2, 2, true, 0), None);
    /// order.repeat = Repeat::All;
    /// assert_eq!(order.next(2, 2, true, 0), Some(1));
    /// ```
    pub fn next(
        &mut self,
        current: i64,
        size: i64,
        natural_end: bool,
        entropy: usize,
    ) -> Option<i64> {
        if !self.shuffle
            || size <= 0
            || (natural_end && self.repeat == Repeat::One)
        {
            return self.next_available(
                current,
                size,
                natural_end,
                entropy,
                |_| true,
            );
        }
        self.selected(current);
        if let Some(next) = self.after(current, |_| true) {
            return Some(next);
        }

        // A paged catalog can contain millions of positions. Choose the
        // same rank as next_available without enumerating the catalog.
        let mut excluded = self.visited.clone();
        excluded.retain(|p| (1..=size).contains(p));
        if excluded.len() as i64 == size {
            if self.repeat != Repeat::All {
                return None;
            }
            self.reset();
            if size == 1 {
                return Some(1);
            }
            excluded.clear();
            excluded.push(current);
        }
        excluded.sort_unstable();
        let count = size - excluded.len() as i64;
        let mut position = 1 + (entropy as u64 % count as u64) as i64;
        for played in excluded {
            if played > position {
                break;
            }
            position += 1;
        }
        Some(position)
    }

    /// Moving forward after Previous follows the existing shuffle history.
    fn after(
        &self,
        current: i64,
        playable: impl Fn(i64) -> bool,
    ) -> Option<i64> {
        let index = self.visited.iter().position(|p| *p == current)?;
        self.visited[index + 1..]
            .iter()
            .copied()
            .find(|&p| playable(p))
    }

    /// Skip unavailable occurrences without adding them to shuffle history.
    ///
    /// Uses the same inputs as [`Self::next`]. The predicate receives
    /// one-based positions and may be called repeatedly for a position.
    /// Returns `None` if no playable occurrence remains in this traversal.
    pub fn next_available(
        &mut self,
        current: i64,
        size: i64,
        natural_end: bool,
        entropy: usize,
        playable: impl Fn(i64) -> bool,
    ) -> Option<i64> {
        if size <= 0 {
            return None;
        }
        if natural_end && self.repeat == Repeat::One && playable(current) {
            return Some(current);
        }
        if !self.shuffle {
            return (current + 1..=size).find(|&p| playable(p)).or_else(
                || {
                    if self.repeat == Repeat::All {
                        (1..=current).find(|&p| playable(p))
                    } else {
                        None
                    }
                },
            );
        }
        if playable(current) {
            self.selected(current);
        }
        if let Some(next) = self.after(current, &playable) {
            return Some(next);
        }
        let mut available: Vec<_> = (1..=size)
            .filter(|position| {
                playable(*position) && !self.visited.contains(position)
            })
            .collect();
        if available.is_empty() && self.repeat == Repeat::All {
            self.reset();
            available
                .extend((1..=size).filter(|&p| p != current && playable(p)));
            if available.is_empty() && playable(current) {
                return Some(current);
            }
        }
        if available.is_empty() {
            return None;
        }
        Some(available[entropy % available.len()])
    }
}

/// Measure playback for one [`PlaybackReport`].
///
/// Record the start in Unix seconds. During playback, supply media
/// positions and a monotonic clock in milliseconds. Use [`Self::interrupt`]
/// at a pause or seek so the next sample starts a fresh interval.
///
/// # Examples
///
/// ```
/// use shprotify_core::Listening;
///
/// let mut play = Listening::new("play-42".into(), 17, 1_700_000_000);
/// play.observe(0, 0);
/// play.observe(1_000, 1_000);
/// play.interrupt(); // Seek to the one-minute mark.
/// play.observe(60_000, 1_500);
/// play.observe(62_000, 3_500);
///
/// let report = play.finish(Some(180_000)).unwrap();
/// assert_eq!(report.listened_ms, 3_000);
/// ```
#[derive(Clone)]
pub struct Listening {
    report: PlaybackReport,
    sample: Option<(i64, i64)>,
}

impl Listening {
    /// Begin a library play with a unique event ID and Unix start time
    /// in seconds. Reuse the ID only for retries of this play.
    pub fn new(id: String, recording: i64, started_at: i64) -> Self {
        Self::for_target(
            id,
            PlaybackTarget::Library {
                recording_id: recording,
                release_id: None,
            },
            started_at,
        )
    }

    /// Begin a library or discovery play with a unique event ID and
    /// `started_at` in Unix seconds.
    pub fn for_target(
        id: String,
        target: PlaybackTarget,
        started_at: i64,
    ) -> Self {
        Self {
            report: PlaybackReport {
                event_id: id,
                target,
                started_at,
                listened_ms: 0,
                duration_ms: None,
            },
            sample: None,
        }
    }

    /// Set the release context for a library play. Discovery plays
    /// are unchanged.
    pub fn with_release(mut self, release: Option<i64>) -> Self {
        if let PlaybackTarget::Library { release_id, .. } =
            &mut self.report.target
        {
            *release_id = release;
        }
        self
    }

    /// Forget the baseline at a discontinuity such as pause or seek.
    pub fn interrupt(&mut self) {
        self.sample = None;
    }

    /// Sample media position and monotonic clock time in milliseconds.
    ///
    /// Call while media is actively playing. Interrupt the baseline on pauses,
    /// seeks, and other discontinuities. Samples with implausible media jumps
    /// are ignored, and accounted time is bounded by elapsed clock time.
    pub fn observe(&mut self, position: i64, clock: i64) {
        if let Some((previous, then)) = self.sample.replace((position, clock))
        {
            let progress = position.saturating_sub(previous);
            let elapsed = clock.saturating_sub(then);
            if elapsed > 0
                && progress > 0
                && progress <= elapsed.saturating_add(250)
            {
                self.report.listened_ms = self
                    .report
                    .listened_ms
                    .saturating_add(progress.min(elapsed));
            }
        }
    }

    /// Build a recovery report without interrupting playback.
    ///
    /// The caller persists the report. Duration and the `None` result
    /// follow [`Self::finish`].
    ///
    /// Submit only the final report or, if interrupted, the last recovery
    /// point. Different snapshots of one event must never be submitted.
    pub fn checkpoint(&self, duration: Option<i64>) -> Option<PlaybackReport> {
        self.clone().finish(duration)
    }

    /// Return the final report, or `None` if no play time was observed.
    ///
    /// If `duration` is a positive media length in milliseconds, include it
    /// and cap listening time at that duration. Retain the returned report
    /// unchanged while retrying its submission.
    pub fn finish(mut self, duration: Option<i64>) -> Option<PlaybackReport> {
        if let Some(duration) = duration.filter(|duration| *duration > 0) {
            self.report.duration_ms = Some(duration);
            self.report.listened_ms = self.report.listened_ms.min(duration);
        }
        (self.report.listened_ms > 0).then_some(self.report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn story_excerpts_reach_the_end_even_on_short_recordings() {
        assert_eq!(story_excerpt(180_000), 63_000..180_000);
        assert_eq!(story_excerpt(25_000), 5_000..25_000);
        assert_eq!(story_excerpt(9_000), 0..9_000);
        assert!(story_excerpt(0).is_empty());
    }

    #[test]
    fn checkpoints_preserve_playback_identity_and_measurement() {
        let mut play = Listening::new("one".into(), 5, 123);
        assert!(play.checkpoint(None).is_none());
        play.observe(0, 0);
        play.observe(900, 900);
        let point = play.checkpoint(Some(2000)).unwrap();
        play.observe(1500, 1500);
        let report = play.finish(Some(2000)).unwrap();
        assert_eq!(point.event_id, report.event_id);
        assert_eq!(point.started_at, 123);
        assert_eq!(point.listened_ms, 900);
        assert_eq!(report.listened_ms, 1500);
    }

    #[test]
    fn unavailable_items_do_not_block_or_loop_advancement() {
        for shuffle in [false, true] {
            let mut order = PlaybackOrder::default();
            order.set_shuffle(shuffle);
            assert_eq!(
                order.next_available(1, 3, true, 0, |p| p != 2),
                Some(3)
            );
            order.repeat = Repeat::All;
            assert_eq!(order.next_available(3, 3, true, 0, |_| false), None);
            assert_eq!(
                order.next_available(3, 3, true, 0, |p| p == 1),
                Some(1)
            );
            order.repeat = Repeat::One;
            assert_eq!(
                order.next_available(1, 3, true, 0, |p| p == 3),
                Some(3)
            );
        }
    }

    #[test]
    fn paged_shuffle_matches_enumeration_across_cycles_and_backtracking() {
        for size in 1..=12 {
            for repeat in [Repeat::Off, Repeat::All, Repeat::One] {
                let mut paged = PlaybackOrder::default();
                let mut filtered = PlaybackOrder::default();
                for order in [&mut paged, &mut filtered] {
                    order.set_shuffle(true);
                    order.repeat = repeat;
                }
                let mut current = size;
                for i in 0..100 {
                    if i % 7 == 6 {
                        current = paged.previous(current, size);
                    }
                    let ended = i % 3 == 0;
                    let entropy = usize::MAX - i * 19;
                    let next = paged.next(current, size, ended, entropy);
                    assert_eq!(
                        next,
                        filtered.next_available(
                            current,
                            size,
                            ended,
                            entropy,
                            |_| true
                        )
                    );
                    assert_eq!(paged.visited, filtered.visited);
                    let Some(position) = next else { break };
                    current = position;
                    paged.selected(current);
                    filtered.selected(current);
                }
            }
        }
    }

    #[test]
    fn shuffle_cost_is_independent_of_unvisited_catalog_size() {
        let mut order = PlaybackOrder::default();
        order.set_shuffle(true);
        order.selected(1);
        assert_eq!(order.next(2, i64::MAX, false, 0), Some(3));
    }

    #[test]
    fn shuffle_visits_each_occurrence_and_repeat_one_only_handles_end() {
        let mut order = PlaybackOrder::default();
        order.set_shuffle(true);
        assert_eq!(order.next(1, 3, true, 0), Some(2));
        assert_eq!(order.next(2, 3, true, 0), Some(3));
        assert_eq!(order.next(3, 3, true, 0), None);
        order.repeat = Repeat::One;
        assert_eq!(order.next(3, 3, true, 0), Some(3));
        assert_eq!(order.next(3, 3, false, 0), None);
    }

    #[test]
    fn shuffle_previous_and_next_follow_already_played_order() {
        let mut order = PlaybackOrder::default();
        order.set_shuffle(true);
        for position in [1, 3, 2] {
            order.selected(position);
        }
        assert_eq!(order.previous(2, 3), 3);
        order.selected(3);
        assert_eq!(order.previous(3, 3), 1);
        assert_eq!(order.next(3, 3, false, 1), Some(2));
    }

    #[test]
    fn listening_uses_playing_time_after_seeks_and_pauses() {
        let mut playback = Listening::new("event".into(), 7, 1);
        playback.observe(0, 100);
        playback.observe(1000, 1100);
        playback.interrupt();
        playback.observe(45000, 1600);
        playback.observe(45500, 2100);
        assert_eq!(playback.finish(Some(46000)).unwrap().listened_ms, 1500);
    }
}
