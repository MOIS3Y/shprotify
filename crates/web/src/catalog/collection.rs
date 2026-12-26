//! Resolve whole catalog collections in the server's display order.

use shprotify_core::{Connection, Error, Recording};

/// A group of recordings resolved from the catalog.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CatalogGroup {
    Artist(i64),
    Genre(i64),
    Release(i64),
}

impl CatalogGroup {
    /// The release to preserve on queue entries created from its track list.
    pub(crate) fn release_id(self) -> Option<i64> {
        match self {
            Self::Release(id) => Some(id),
            Self::Artist(_) | Self::Genre(_) => None,
        }
    }

    /// Keep matching IDs in server order, including repeated occurrences.
    ///
    /// Return `Ok(None)` if the selection exceeds `maximum` so callers
    /// never enqueue a truncated collection.
    ///
    /// # Errors
    ///
    /// Propagates a failed page request without returning partial results.
    pub(crate) async fn recording_ids(
        self,
        connection: &Connection,
        maximum: usize,
        accepts: impl Fn(&Recording) -> bool,
    ) -> Result<Option<Vec<i64>>, Error> {
        let limit = connection
            .capabilities()
            .limits
            .pagination
            .maximum
            .clamp(1, 100);
        let mut offset = 0;
        let mut ids = Vec::new();
        loop {
            let (recordings, next, has_more) = match self {
                Self::Artist(id) => {
                    let page = connection
                        .artist_recordings(id, limit, offset)
                        .await?;
                    (page.items, page.offset + page.limit, page.has_more)
                }
                Self::Genre(id) => {
                    let page = connection
                        .genre_collection(id, limit, offset)
                        .await?
                        .recordings;
                    (page.items, page.offset + page.limit, page.has_more)
                }
                Self::Release(id) => {
                    let page =
                        connection.release_tracks(id, limit, offset).await?;
                    let next = page.offset + page.limit;
                    let recordings = page
                        .items
                        .into_iter()
                        .map(|track| track.recording)
                        .collect();
                    (recordings, next, page.has_more)
                }
            };
            for recording in
                recordings.iter().filter(|recording| accepts(recording))
            {
                if ids.len() == maximum {
                    return Ok(None);
                }
                ids.push(recording.id);
            }
            if !has_more {
                return Ok(Some(ids));
            }
            offset = next;
        }
    }
}
