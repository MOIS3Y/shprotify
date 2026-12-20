<script setup>
import SettingsIndex from '../.vitepress/theme/SettingsIndex.vue'
</script>

# Configuration lookup

Search by TOML path or environment variable. Values below are **examples** from
[shprotify.toml](https://github.com/MOIS3Y/shprotify/blob/main/examples/shprotify.toml).
For active values and their sources see **Server → Configuration**.

[File locations and priority](../guide/configuration.md) · [All color tokens](../guide/appearance.md) · [Schedule intervals](../guide/automation.md) · [Mood rules](../guide/analysis.md)

<SettingsIndex />

## Contact for external services {#contact}

By default, the `User-Agent` for metadata and recommendation requests
includes the [Shprotify repository URL](https://github.com/MOIS3Y/shprotify).
To receive questions about your server directly, enter a contact page URL
or email address. Use ASCII characters without spaces or parentheses.

<!--@include: @/.vitepress/config-examples.md#contact-->

An empty value restores the project URL. Changing the contact does not
guarantee a separate [MusicBrainz quota](../guide/troubleshooting.md#musicbrainz).

## Diagnostics

`logging.level` accepts `trace`, `debug`, `info` (default), `warn` and `error`. Logs go to stderr. Linux defaults to `pretty`, Docker to `json`. Use `SHPROTIFY_LOGGING__LEVEL` to troubleshoot startup. Remove verbose logging after the test.

## Mix names

See the [mix table](../guide/analysis.md#mixes) for `recommendations.moods.mixes.<name>` keys and default thresholds.

## Working limits

| Setting | Range |
| --- | --- |
| `auth.session_ttl_seconds` | 1…4294967295 |
| `playback.ticket_ttl_seconds` | 1…3600 |
| `library.imports.max_parallel_jobs` | 1…8 |
| `library.imports.max_file_mib` | 1…1024 |
| `library.imports.timeout_seconds` | 30…1800 |
| `library.imports.max_duration_seconds` | 1…14400 |
| `library.imports.youtube.request_interval_seconds` | 1…300 |
| `library.audio_analysis.neural.threads` | 1…16 |
| `library.audio_analysis.similar_tracks_limit` | 1…50 |
| `discovery.cache_ttl_seconds` | 60…86400 |
| `discovery.refresh_interval_seconds` | 1…3600 |

A playback ticket lasts five minutes by default. Allow time for seeking,
especially on long recordings. A client can
[renew the ticket](../clients/playback.md#browser-playback) while its parent
credential is valid.
