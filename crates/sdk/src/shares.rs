//! Public links are independent of account sessions and playback tickets.

use http::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{Client, Credential, Error, Lyrics, ServerAddress};

/// Server policy for explicit public links.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SharingConfig {
    /// Whether public playback is enabled.
    pub enabled: bool,
    /// Optional external origin used when copying a link.
    pub public_url: Option<String>,
    /// Default lifetime in days.
    pub default_expiration_days: u16,
    /// Whether owners may offer attachments.
    pub allow_downloads: bool,
    /// Whether owners may issue permanent links.
    pub allow_permanent: bool,
    /// Saved link limit per account.
    pub max_links_per_user: u16,
}

/// A target whose current audio is shared.
#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareKind {
    /// One track.
    Recording,
    /// Ordered release tracks.
    Release,
    /// Recordings credited to an artist.
    Artist,
    /// Owned playlist, preserving repeat occurrences.
    Playlist,
}

/// Link settings for creation and editing.
#[derive(Clone, Default, Serialize)]
pub struct ShareSettings {
    /// Public plain text.
    pub description: String,
    /// Offer original files as attachments.
    pub downloads: bool,
    /// Zero means permanent. `None` uses the default or preserves expiry.
    pub expires_in_hours: Option<u32>,
}

/// Link management record. Keep the owner secret out of diagnostics.
#[derive(Clone, PartialEq, Deserialize)]
pub struct SharedLink {
    /// Link identifier, insufficient for guest playback.
    pub id: i64,
    /// Account name of the owner.
    pub owner: String,
    /// Original source type.
    pub kind: ShareKind,
    /// Original source title.
    pub title: String,
    /// Owner's public message.
    pub description: String,
    /// Owner permits attachments, subject to current server policy.
    pub downloads: bool,
    /// Unix creation timestamp in seconds.
    pub created_at: i64,
    /// Optional Unix expiry timestamp in seconds.
    pub expires_at: Option<i64>,
    /// Server-side expiry state.
    pub expired: bool,
    /// Successful opens, excluding media requests.
    pub visits: i64,
    /// Most recent open in Unix seconds.
    pub last_visited_at: Option<i64>,
    /// Remaining snapshot occurrences.
    pub track_count: i64,
    /// Reusable secret for building an owner's link. Other viewers can receive
    /// link metadata without this value.
    secret: Option<String>,
}

impl SharedLink {
    /// Build the link from the owner secret included in this response.
    ///
    /// Returns `None` if the server omitted the secret. This local
    /// operation does not recheck expiration or revocation.
    #[must_use]
    pub fn url(
        &self,
        policy: &SharingConfig,
        server: &ServerAddress,
    ) -> Option<String> {
        let origin = policy
            .public_url
            .as_deref()
            .unwrap_or(server.as_str())
            .trim_end_matches('/');
        self.secret
            .as_ref()
            .map(|secret| format!("{origin}/share#{secret}"))
    }
}

/// Newest links first.
#[derive(Deserialize)]
pub struct SharePage {
    /// Current page.
    pub items: Vec<SharedLink>,
    /// Whether a following page exists.
    pub has_more: bool,
}

/// Public metadata for one occurrence.
#[derive(Clone, PartialEq, Deserialize)]
pub struct SharedTrack {
    /// Position in the snapshot. May contain gaps.
    pub position: i64,
    /// Current title.
    pub title: String,
    /// Display credits.
    pub artist: Option<String>,
    /// Shared release title, or the only release credited to this track.
    pub album: Option<String>,
    /// Duration in milliseconds, if known.
    pub duration_ms: Option<i64>,
    /// Whether a cover is available.
    pub artwork: bool,
}

/// A guest's playback session. Does not expose catalog IDs.
#[derive(Deserialize)]
pub struct SharedMusic {
    /// Original title.
    pub title: String,
    /// Owner's public message.
    pub description: String,
    /// Whether attachments are available.
    pub downloads: bool,
    /// Time to reopen the link in Unix seconds.
    pub ticket_expires_at: i64,
    /// Available tracks in snapshot order.
    pub tracks: Vec<SharedTrack>,
    /// Short-lived guest ticket used in media paths after opening the link.
    ticket: String,
}

/// Build the link-management page URL. The authenticated account determines
/// whether the page includes other owners' links.
fn page_url(server: &ServerAddress, limit: i64, offset: i64) -> url::Url {
    let mut url = server.endpoint("shares");
    url.query_pairs_mut()
        .append_pair("limit", &limit.to_string())
        .append_pair("offset", &offset.to_string());
    url
}

impl Client {
    /// Page through owned links, or all links for administrators.
    ///
    /// # Errors
    ///
    /// Returns authentication, paging and transport errors.
    pub async fn shares(
        &self,
        session: &Credential,
        limit: i64,
        offset: i64,
    ) -> Result<SharePage, Error> {
        let url = page_url(&self.address, limit, offset);
        self.transport
            .send(Method::GET, url, Some(&session.access_token), None)
            .await?
            .json()
    }

    /// Create a public link for a snapshot of playable tracks.
    ///
    /// Subsequent additions to the source stay outside the snapshot.
    /// Retrieve the guest URL with [`SharedLink::url`].
    ///
    /// # Errors
    ///
    /// Fails for an unknown, empty or oversized selection or invalid settings.
    pub async fn create_share(
        &self,
        session: &Credential,
        kind: ShareKind,
        target_id: i64,
        settings: ShareSettings,
    ) -> Result<SharedLink, Error> {
        let body =
            json!({"kind":kind,"target_id":target_id,"settings":settings});
        self.transport
            .send(
                Method::POST,
                self.address.endpoint("shares"),
                Some(&session.access_token),
                Some(body.to_string()),
            )
            .await?
            .json_status(StatusCode::CREATED)
    }

    /// Change settings without changing the selected tracks.
    ///
    /// # Errors
    ///
    /// Fails on denied access, invalid settings or transport errors.
    pub async fn update_share(
        &self,
        session: &Credential,
        id: i64,
        settings: ShareSettings,
    ) -> Result<SharedLink, Error> {
        self.transport
            .send(
                Method::PUT,
                self.address.endpoint(&format!("shares/{id}")),
                Some(&session.access_token),
                Some(json!(settings).to_string()),
            )
            .await?
            .json()
    }

    /// Revoke the link and its active guest tickets.
    ///
    /// # Errors
    ///
    /// Fails on denied access, missing links or transport errors.
    pub async fn revoke_share(
        &self,
        session: &Credential,
        id: i64,
    ) -> Result<(), Error> {
        self.transport
            .send(
                Method::DELETE,
                self.address.endpoint(&format!("shares/{id}")),
                Some(&session.access_token),
                None,
            )
            .await?
            .no_content()
    }

    /// Exchange the URL fragment for a scoped guest session.
    ///
    /// Pass the secret without the leading `#`. Keep both the secret
    /// and derived media URLs out of logs. Open the link again after
    /// [`SharedMusic::ticket_expires_at`] to obtain a new ticket.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use shprotify_sdk::{Client, Error, SharedMedia};
    ///
    /// async fn streams(client: &Client, secret: &str)
    ///     -> Result<Vec<String>, Error>
    /// {
    ///     let music = client.open_share(secret).await?;
    ///     Ok(music.tracks.iter().map(|track| {
    ///         let position = track.position;
    ///         client.shared_media(&music, position, SharedMedia::Stream)
    ///     }).collect())
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails for disabled, expired, revoked or unavailable links.
    pub async fn open_share(
        &self,
        secret: &str,
    ) -> Result<SharedMusic, Error> {
        let music: SharedMusic = self
            .transport
            .send(
                Method::POST,
                self.address.endpoint("public/shares/open"),
                None,
                Some(json!({"secret":secret}).to_string()),
            )
            .await?
            .json()?;
        if music.tracks.is_empty()
            || !music.ticket.starts_with("shg_")
            || music.ticket.len() != 68
            || !music.ticket[4..].bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(Error::InvalidResponse {
                status: StatusCode::OK,
            });
        }
        Ok(music)
    }

    /// Build a guest-only media URL without sending a request.
    ///
    /// Pass [`SharedTrack::position`] from the snapshot. Positions can
    /// have gaps when tracks disappear. The URL contains a guest ticket.
    pub fn shared_media(
        &self,
        music: &SharedMusic,
        position: i64,
        media: SharedMedia,
    ) -> String {
        let path = format!(
            "public/shares/{}/{position}/{}",
            music.ticket,
            media.path()
        );
        self.address.endpoint(&path).into()
    }

    /// Look up lyrics for a shared occurrence without an account session.
    ///
    /// # Errors
    ///
    /// Fails for unavailable tracks, expired tickets or transport errors.
    pub async fn shared_lyrics(
        &self,
        music: &SharedMusic,
        position: i64,
    ) -> Result<Lyrics, Error> {
        self.get(
            &format!("public/shares/{}/{position}/lyrics", music.ticket),
            None,
        )
        .await?
        .json()
    }
}

/// Browser-friendly endpoints for a shared occurrence.
pub enum SharedMedia {
    /// Playback with byte ranges.
    Stream,
    /// Original attachment.
    Download,
    /// Cover image.
    Artwork,
}
impl SharedMedia {
    /// Select a guest endpoint relative to a track's snapshot position.
    fn path(&self) -> &'static str {
        match self {
            Self::Stream => "stream",
            Self::Download => "download",
            Self::Artwork => "artwork",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn management_query_and_guest_fragment_are_separate_from_the_path() {
        let server = "https://local.test".parse().unwrap();
        assert_eq!(
            page_url(&server, 20, 40).as_str(),
            "https://local.test/api/v1/shares?limit=20&offset=40"
        );
        let mut policy = SharingConfig {
            enabled: true,
            public_url: None,
            default_expiration_days: 7,
            allow_downloads: false,
            allow_permanent: false,
            max_links_per_user: 100,
        };
        let mut link: SharedLink = serde_json::from_value(json!({
            "id": 1, "owner": "listener", "kind": "release", "title": "Night",
            "description": "", "downloads": false, "created_at": 1,
            "expired": false, "visits": 0, "track_count": 1, "secret": "shl_x"
        }))
        .unwrap();
        assert_eq!(
            link.url(&policy, &server).as_deref(),
            Some("https://local.test/share#shl_x")
        );
        policy.public_url = Some("https://public.test/".into());
        assert_eq!(
            link.url(&policy, &server).as_deref(),
            Some("https://public.test/share#shl_x")
        );
        link.secret = None;
        assert!(link.url(&policy, &server).is_none());
    }
}
