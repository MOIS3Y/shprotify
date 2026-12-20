# Find new music

Open **For You** to rediscover your collection and find music beyond it.

## How tracks make it into your mixes

The server builds these mixes from your library using your account's listening
history and likes. They work without external services or models.

| Mix | How tracks are selected |
| --- | --- |
| Unheard | Tracks without a counted play. The server gives different artists a turn before repeating one. |
| Rediscover | Favorites without a counted play in the last 30 days. |
| Most Played | Tracks with the most plays over the last 90 days. |
| On Repeat | Tracks you played on at least two different days in the last two weeks. |
| Favorite Artists | Tracks by artists you liked, starting with songs you haven't played yet. |

## My Wave

**My Wave** mixes familiar songs with tracks you haven't played yet.
Every track comes from the server's library. Your ratings and listening
history shape the selection, with more weight on recent plays. Tracks
you've disliked stay out of the mix.

My Wave works without external services or models. With
[neural analysis](../guide/analysis.md), it can also find tracks that
sound like your favorites or the previous song.

## Pick a mix

Start with a favorite genre or pick a mood. Mood mixes are shared across
listeners. The server analyzes audio excerpts locally and scores each track
for several qualities. **Calm** uses a single score, while **On the Road**
combines several, including how upbeat and adventurous the music sounds.

A track can qualify for several mixes. If no track meets the threshold,
the mix stays empty. An administrator can
[set up analysis and adjust thresholds](../guide/analysis.md).

## Beyond the library

**Personal Picks** helps you discover music outside your collection.
Shprotify asks ListenBrainz for suggestions based on artists and genres in
the library. That gives it a starting point even before your first play.
Learn [how Personal Picks works](../guide/discovery.md#personal-picks).

Depending on the [sources](../guide/discovery.md), you can also browse
country charts and editorial playlists. A play button starts available
music. A source link opens the original service.

Save a suggestion to **Wishlist**. You'll find it there even before the audio
is available. When Shprotify matches it to a recording in the library, click
the title to open the track.
