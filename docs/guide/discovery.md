# External recommendations

Open **For You** to find music beyond your collection. All four sources
are available by default. You can still explore [your own library](../clients/explore.md)
without them. [What each service receives](./privacy.md#external)

| Source | Features | Setting to disable |
| --- | --- | --- |
| Apple Music | Country charts | `discovery.apple_music.enabled` |
| Deezer | Editorial playlists | `discovery.deezer.enabled` |
| ListenBrainz | Personal Picks, genre mixes and public playlist search | `discovery.listenbrainz.enabled` |
| MusicBrainz | Artist lookup for Personal Picks and recent releases by artist ID | `discovery.musicbrainz.enabled` |

## Disable individual sources

Set only the sources you want to disable to `false`. For example, use
this setting to turn off Deezer editorial playlists.

<!--@include: @/.vitepress/config-examples.md#providers-->

To turn off all external recommendations and keep your individual source
settings, use the main switch.

<!--@include: @/.vitepress/config-examples.md#discovery-->

[Apply the changes](./configuration.md). Set `discovery.enabled = true` to
restore your previous selection. [Metadata lookup](./metadata.md) has its own switch.

## Country charts

Japan, Russia and the US are available by default. To replace the entire list,
use lowercase two-letter country codes and display names for the player.

<!--@include: @/.vitepress/config-examples.md#charts-->

Select a country and refresh its chart. If a track is missing from your
library, save it to your wishlist or [import](./downloads.md) a copy
you have permission to use.

## How Personal Picks works {#personal-picks}

ListenBrainz suggests music by genre and artist. MusicBrainz helps identify
artists without a MusicBrainz ID (MBID) in your library. No user token is
required.

1. **Choose starting points.** Shprotify uses genres and artists from the
   library along with your ratings and listening history. Recent and
   frequent plays give an artist more weight.
2. **Identify artists.** Shprotify uses existing MBIDs and cached results.
   If you [connect ListenBrainz](../clients/profile.md#listenbrainz),
   it sends artist names and track titles in a single request. Without a token,
   if that request fails or if some artists remain unidentified, Shprotify
   checks the remaining names with MusicBrainz when enabled. Ambiguous
   matches are skipped.
3. **Select tracks.** ListenBrainz suggests recordings based on artist
   MBIDs and, separately, on genres. Shprotify removes duplicates and
   tracks you've hidden or disliked. Recent suggestions get lower priority
   to make room for new discoveries.

Each refresh checks up to ten unlinked artists. The search has a six-second
budget and adds up to three new artists. Shprotify caches both matches and misses without
changing tags or artist links in your library.

If MusicBrainz is disabled or unavailable, genres and existing MBIDs
still work. [My Wave and mood mixes](../clients/explore.md) work with
both services off.

## Why the list looks the same

If a refresh finds no recommendations, your previous Personal Picks stay
in place. If the first list is empty, check artist names and track titles
or add [genre tags](./metadata.md).

The server caches public results for an hour by default
(`discovery.cache_ttl_seconds`). Account refreshes have a 60-second cooldown
(`discovery.refresh_interval_seconds`). Administrators can bypass the cooldown
on manual refresh. [MusicBrainz limits](./troubleshooting.md#musicbrainz)
still apply to everyone. If a provider fails, check the job details and
outbound connectivity from the server.
