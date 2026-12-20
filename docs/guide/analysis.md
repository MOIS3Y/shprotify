# Audio analysis and mood mixes

Start with local analysis to find tracks that sound alike, even when their tags
differ. As an administrator open **Server → Audio analysis**, start analysis
and check the result. Open a track to see similar music.

## Tune local analysis

Bliss processes the entire track by default. To limit work on long recordings,
analyze up to three minutes and show up to eight similar tracks. This limit
applies to Bliss.

<!--@include: @/.vitepress/config-examples.md#analysis-->

## Add mood mixes

The built-in Bliss analyzer can find similar tracks on its own. Mood mixes
require two Essentia models. **Shprotify does not ship the models.** Check
the [license terms](https://essentia.upf.edu/models.html) and download both
ONNX files.

1. [Discogs-EffNet](https://essentia.upf.edu/models/feature-extractors/discogs-effnet/discogs-effnet-bsdynamic-1.onnx)
   describes how excerpts of a track sound. If you only want My Wave to
   consider sound similarity, use just this model and `embedding_model_path`.
2. [MTG-Jamendo MoodTheme](https://essentia.upf.edu/models/classification-heads/mtg_jamendo_moodtheme/mtg_jamendo_moodtheme-discogs-effnet-1.onnx)
   uses that description to score the track for different moods.

Docker and Nix packages include ONNX Runtime. For a custom build, set
`ORT_DYLIB_PATH` to the runtime library path.

For Docker Compose, put the files in a `models/` folder next to `compose.yaml`.
Add `- ./models:/models:ro` to the `shprotify` service's `volumes` list.
Set the paths in TOML or add the variables from the **Compose** tab to
`environment`. Outside Docker, use the paths on the server and make sure
the service can read both files.

<!--@include: @/.vitepress/config-examples.md#models-->

[Apply the settings](./configuration.md) and open **Server → Audio analysis**.
If the description mentions Mood Mixes, select **Analyze library**. Once
analysis finishes, open [**For You**](../clients/explore.md). If Mood Mixes
are missing from the description, check the model paths and server startup log.

## Choose and customize mixes {#mixes}

All 12 mixes are enabled by default. To keep only the ones you want,
set `enabled = false` for each unwanted mix. Removing its settings turns
it back on. These choices apply to everyone on the server.

| Mix in the player | Configuration key | Default threshold |
| --- | --- | ---: |
| Calm | `calm` | `0.035` |
| Energetic | `energetic` | `0.20` |
| Melancholic | `melancholic` | `0.045` |
| Good Mood | `good_mood` | `0.085` |
| On the Road | `on_the_road` | `0.020` |
| Focus | `focus` | `0.055` |
| Night Mix | `night_mix` | `0.070` |
| Workout | `workout` | `0.048` |
| Dark | `dark` | `0.068` |
| Party | `party` | `0.039` |
| Cinematic | `cinematic` | `0.041` |
| Romantic | `romantic` | `0.044` |

Set shared rules in `[recommendations.moods]`. Each mix defaults to up to
40 tracks (`size`) with at most three per artist (`max_tracks_per_artist`).
Both limits accept values from 1 to 100. Mixes refresh at midnight UTC
every day by default (`rotation = "daily"`) or every Monday (`"weekly"`).

In `[recommendations.moods.mixes.<key>]`, override only the settings you
want to change for that mix. You can also set `threshold` from 0 to 1.
This is the minimum score a track needs to qualify. Lower it slightly
if the mix has too few tracks. Raise it if too many songs feel out of place.

### Example

Suppose you want weekly mixes but listen to **Calm** every day and
would like more variety. Keep its daily rotation and lower its threshold
from `0.035` to `0.030`. This example also disables **Party**.

<!--@include: @/.vitepress/config-examples.md#moods-->

[Apply the settings](./configuration.md). Mixes use existing track scores,
so you can leave the [analysis schedule](./automation.md) unchanged.
