# Scheduled jobs

If you copy an album to a network folder most evenings, an hourly scan is often
enough. Analysis can run less often. Checking the storage disk is a separate
task. All three schedules start disabled.

<!--@include: @/.vitepress/config-examples.md#automation-->

- **Hourly** scans index changes in [external folders](./library.md).
- **Every six hours** [audio analysis](./analysis.md) processes available tracks that need it. Keep `library.audio_analysis.enabled` on.
- **Daily** checks look for missing managed files. Startup checks and manual runs remain available with this timer off.

## Check the next run

[Restart](./configuration.md) and open the corresponding tab in **Server**. Check the next run and the last result. Intervals are in seconds, from 60 to 2592000 (30 days). Set a single interval to `0` to stop that timer. You can still start a job manually.

External feeds refresh on request. The [refresh interval](./discovery.md)
limits how often an account can request an update.
