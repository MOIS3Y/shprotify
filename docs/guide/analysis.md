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

Obtain the two compatible ONNX files below from the
[Essentia model catalog](https://essentia.upf.edu/models.html). Check the model
licenses. Make them readable by the service, for example by adding
`- ./models:/models:ro` to Compose volumes. Docker and Nix supply ONNX Runtime.
For a custom build set `ORT_DYLIB_PATH` to the runtime library.

<!--@include: @/.vitepress/config-examples.md#models-->

The first model represents the sound as numbers. The second uses them to score
moods. [Restart](./configuration.md), run analysis again and open **For You**.
A mix can stay empty if no available recording meets its threshold. Check
failed files and model paths first.

## Adjust one mix

<!--@include: @/.vitepress/config-examples.md#moods-->

Here Calm rotates daily and Party is hidden. Other mixes inherit the weekly
rotation (Monday UTC). Lower thresholds admit more tracks. The rotation sets
the selection period. [Analysis runs](./automation.md) have their own schedule.
