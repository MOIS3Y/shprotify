//! Shared navigation policy. Only advertise sources understood by this
//! client. A provider outage or an empty feed never changes server policy.

use std::collections::BTreeMap;

use shprotify_sdk::capabilities::DiscoveryFeatures;

use crate::{Connection, Mood, PicksProvider};

/// External collections understood by this version of the client.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiscoverySections {
    /// ListenBrainz recommendations for the signed-in account.
    pub personal_picks: bool,
    /// Apple Music country charts.
    pub charts: bool,
    /// Deezer trending playlists.
    pub trending: bool,
    /// ListenBrainz genre mixes.
    pub genre_mixes: bool,
}

impl DiscoverySections {
    /// Show Beyond Library only when a supported collection can be opened.
    #[must_use]
    pub fn any(self) -> bool {
        self.personal_picks || self.charts || self.trending || self.genre_mixes
    }

    /// Intersect advertised providers with the sources this client supports.
    fn from_policy(policy: &DiscoveryFeatures) -> Self {
        if policy.enabled == Some(false) {
            return Self::default();
        }
        // Probe an existing endpoint only if both its source map and
        // the overall switch are unknown. Never infer support from a new ID.
        let offered = |sources: &BTreeMap<String, bool>, id: &str| {
            (policy.enabled.is_none() && sources.is_empty())
                || sources.get(id) == Some(&true)
        };
        Self {
            personal_picks: offered(
                &policy.personal_picks,
                PicksProvider::ListenBrainz.id(),
            ),
            charts: offered(&policy.charts, "apple_music"),
            trending: offered(&policy.trending, "deezer"),
            genre_mixes: offered(&policy.genre_mixes, "listenbrainz"),
        }
    }
}

impl Connection {
    /// Select visible external collections without requesting any feeds.
    pub fn discovery_sections(&self) -> DiscoverySections {
        DiscoverySections::from_policy(&self.capabilities().features.discovery)
    }

    /// Preparing saved recommendations can remain available even if
    /// fetching new collections is disabled. Require explicit permission.
    pub fn discovery_playback(&self) -> bool {
        self.capabilities().features.discovery.playback == Some(true)
    }

    /// Avoid the shelf request if every supported mix is disabled. When
    /// policy is unknown, the shelf itself still reports analysis status.
    pub fn mood_mixes(&self) -> bool {
        let features = &self.capabilities().features;
        let mixes = &features.recommendations.mood_mixes;
        features.audio_analysis.mood != Some(false)
            && (mixes.is_empty()
                || Mood::ALL
                    .iter()
                    .any(|mood| mixes.get(mood.slug()) == Some(&true)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_and_unknown_providers_do_not_create_sections() {
        let mut policy = DiscoveryFeatures {
            enabled: Some(true),
            personal_picks: BTreeMap::from([("future".into(), true)]),
            charts: BTreeMap::from([("apple_music".into(), false)]),
            trending: BTreeMap::from([("deezer".into(), true)]),
            genre_mixes: BTreeMap::from([("listenbrainz".into(), false)]),
            playback: Some(true),
        };
        assert_eq!(
            DiscoverySections::from_policy(&policy),
            DiscoverySections {
                trending: true,
                ..Default::default()
            }
        );
        policy.trending.clear();
        assert!(!DiscoverySections::from_policy(&policy).any());
        policy.trending.insert("deezer".into(), true);
        policy.enabled = Some(false);
        assert!(!DiscoverySections::from_policy(&policy).any());
        assert!(
            DiscoverySections::from_policy(&DiscoveryFeatures::default())
                .any()
        );
    }
}
