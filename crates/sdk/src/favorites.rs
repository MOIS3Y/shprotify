//! Account-scoped reactions and the favorites collection.

use http::Method;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{ArtistSummary, Client, Credential, Error, Release};

/// An explicit assessment of a recording.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reaction {
    /// Include the recording in favorites.
    Like,
    /// Mark a negative preference.
    Dislike,
}

/// The current account's assessment of a recording.
#[derive(Deserialize)]
pub struct ReactionState {
    /// Stable recording identifier.
    pub recording_id: i64,
    /// Current assessment, if any.
    pub reaction: Option<Reaction>,
    /// UTC timestamp of the assessment, if any.
    pub changed_at: Option<String>,
}

/// Results of a bounded reaction lookup in request order.
#[derive(Deserialize)]
pub struct ReactionBatch {
    /// Assessments of existing recordings, including neutral states.
    pub items: Vec<ReactionState>,
    /// Requested IDs missing from the catalog.
    pub missing_ids: Vec<i64>,
}

/// A liked recording listed in a favorites page.
#[derive(Deserialize)]
pub struct Favorite {
    /// Stable recording identifier.
    pub recording_id: i64,
    /// Current title in the catalog.
    pub title: String,
    /// UTC time when this recording was last added to favorites.
    pub added_at: String,
}

/// An artist the current account has liked.
#[derive(Deserialize)]
pub struct FavoriteArtist {
    /// Current catalog card.
    pub artist: ArtistSummary,
    /// UTC time of the like.
    pub added_at: String,
}

/// A release the current account has liked.
#[derive(Deserialize)]
pub struct FavoriteRelease {
    /// Current catalog card.
    pub release: Release,
    /// UTC time of the like.
    pub added_at: String,
}

/// A page of favorites, newest first unless explicitly sorted.
#[derive(Deserialize)]
pub struct FavoritePage<T = Favorite> {
    /// Matching likes.
    pub items: Vec<T>,
    /// Effective page size.
    pub limit: i64,
    /// Number of favorites skipped.
    pub offset: i64,
    /// Total favorites when supplied by the server.
    pub total: Option<i64>,
}

/// Server-side search and ordering for a page of favorites.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FavoriteFilter {
    /// Literal search term for titles, artists, and releases.
    pub query: String,
    /// Field used for sorting.
    pub sort: FavoriteSort,
    /// Explicit sort direction, when supplied.
    pub direction: Option<FavoriteDirection>,
}

/// Sortable fields in favorites.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum FavoriteSort {
    /// Time the track was added.
    #[default]
    AddedAt,
    /// Track title.
    Title,
    /// First credited artist.
    Artist,
    /// Displayed release.
    Release,
}

/// Sort direction for favorites.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FavoriteDirection {
    /// Ascending.
    Asc,
    /// Descending.
    Desc,
}

impl Client {
    /// Read one page of favorites for an authenticated account.
    ///
    /// # Errors
    ///
    /// Returns an error for rejected paging, credentials, or request failures.
    pub async fn favorites(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
    ) -> Result<FavoritePage, Error> {
        self.favorites_filtered(
            session,
            limit,
            offset,
            &FavoriteFilter::default(),
        )
        .await
    }

    /// Read one page of favorites with search and ordering.
    ///
    /// # Errors
    ///
    /// Returns authentication, invalid query or request errors.
    pub async fn favorites_filtered(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
        filter: &FavoriteFilter,
    ) -> Result<FavoritePage, Error> {
        self.favorite_page("me/favorites", session, limit, offset, filter)
            .await
    }

    /// List liked artists. Sort by added time or artist name.
    ///
    /// # Errors
    ///
    /// Returns authentication, invalid query or request errors.
    pub async fn favorite_artists(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
        filter: &FavoriteFilter,
    ) -> Result<FavoritePage<FavoriteArtist>, Error> {
        self.favorite_page(
            "me/favorites/artists",
            session,
            limit,
            offset,
            filter,
        )
        .await
    }

    /// List liked releases. Sort by added time, release or artist.
    ///
    /// # Errors
    ///
    /// Returns authentication, invalid query or request errors.
    pub async fn favorite_releases(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
        filter: &FavoriteFilter,
    ) -> Result<FavoritePage<FavoriteRelease>, Error> {
        self.favorite_page(
            "me/favorites/releases",
            session,
            limit,
            offset,
            filter,
        )
        .await
    }

    /// Share search and sorting across favorite entity types. An explicit
    /// direction also requires sending the sort key, even for the default
    /// order by date added.
    async fn favorite_page<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        session: &Credential,
        limit: i64,
        offset: i64,
        filter: &FavoriteFilter,
    ) -> Result<FavoritePage<T>, Error> {
        let mut url = self.address.endpoint(path);
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string())
            .append_pair("offset", &offset.to_string());
        {
            let mut query = url.query_pairs_mut();
            if !filter.query.is_empty() {
                query.append_pair("q", &filter.query);
            }
            if filter.sort != FavoriteSort::AddedAt
                || filter.direction.is_some()
            {
                query.append_pair(
                    "sort",
                    match filter.sort {
                        FavoriteSort::AddedAt => "added_at",
                        FavoriteSort::Title => "title",
                        FavoriteSort::Artist => "artist",
                        FavoriteSort::Release => "release",
                    },
                );
            }
            if let Some(direction) = filter.direction {
                query.append_pair(
                    "direction",
                    match direction {
                        FavoriteDirection::Asc => "asc",
                        FavoriteDirection::Desc => "desc",
                    },
                );
            }
        }
        self.transport
            .send(Method::GET, url, Some(&session.access_token), None)
            .await?
            .json()
    }

    /// Read reactions for up to 100 distinct positive recording IDs.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid IDs, credentials, or request failures.
    pub async fn recording_reactions(
        &self,
        session: &Credential,
        ids: &[i64],
    ) -> Result<ReactionBatch, Error> {
        self.transport
            .send(
                Method::POST,
                self.address.endpoint("me/recordings/reactions"),
                Some(&session.access_token),
                Some(json!({"recording_ids": ids}).to_string()),
            )
            .await?
            .json()
    }

    /// Replace a recording's reaction, or clear it by passing `None`.
    ///
    /// # Errors
    ///
    /// Returns an error for denied access, a missing recording, or request
    /// failures.
    pub async fn set_recording_reaction(
        &self,
        session: &Credential,
        id: i64,
        reaction: Option<Reaction>,
    ) -> Result<ReactionState, Error> {
        let (method, body) = match reaction {
            Some(reaction) => {
                (Method::PUT, Some(json!({"reaction": reaction}).to_string()))
            }
            None => (Method::DELETE, None),
        };
        self.transport
            .send(
                method,
                self.address
                    .endpoint(&format!("me/recordings/{id}/reaction")),
                Some(&session.access_token),
                body,
            )
            .await?
            .json()
    }
}
