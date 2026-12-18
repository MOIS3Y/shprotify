<!-- #region session -->
::: code-group
```toml [TOML]
[auth]
session_ttl_seconds = 604800
```

```yaml [Compose]
SHPROTIFY_AUTH__SESSION_TTL_SECONDS: '604800'
```

```sh [Shell]
export SHPROTIFY_AUTH__SESSION_TTL_SECONDS=604800
```
:::
<!-- #endregion session -->

<!-- #region gravatar -->
::: code-group
```toml [TOML]
[profile.gravatar]
enabled = true
```

```yaml [Compose]
SHPROTIFY_PROFILE__GRAVATAR__ENABLED: 'true'
```

```sh [Shell]
export SHPROTIFY_PROFILE__GRAVATAR__ENABLED=true
```
:::
<!-- #endregion gravatar -->

<!-- #region folders -->
::: code-group
```toml [TOML]
[[library.external.sources]]
id = "music"
directory = "/music"

[[library.external.sources]]
id = "archive"
directory = "/archive"
```

```yaml [Compose]
SHPROTIFY_LIBRARY__EXTERNAL__SOURCES: '[{id="music",directory="/music"},{id="archive",directory="/archive"}]'
```

```sh [Shell]
export SHPROTIFY_LIBRARY__EXTERNAL__SOURCES='[{id="music",directory="/music"},{id="archive",directory="/archive"}]'
```
:::
<!-- #endregion folders -->

<!-- #region storage -->
::: code-group
```toml [TOML]
[library.managed]
directory = "/srv/shprotify/music"
```

```yaml [Compose]
SHPROTIFY_LIBRARY__MANAGED__DIRECTORY: '/srv/shprotify/music'
```

```sh [Shell]
export SHPROTIFY_LIBRARY__MANAGED__DIRECTORY=/srv/shprotify/music
```
:::
<!-- #endregion storage -->

<!-- #region scan -->
::: code-group
```toml [TOML]
[automation]
scan_interval_seconds = 3600
```

```yaml [Compose]
SHPROTIFY_AUTOMATION__SCAN_INTERVAL_SECONDS: '3600'
```

```sh [Shell]
export SHPROTIFY_AUTOMATION__SCAN_INTERVAL_SECONDS=3600
```
:::
<!-- #endregion scan -->

<!-- #region bind -->
::: code-group
```toml [TOML]
[http]
bind = "127.0.0.1:8080"
```

```sh [Shell]
export SHPROTIFY_HTTP__BIND=127.0.0.1:8080
```
:::
<!-- #endregion bind -->

<!-- #region links -->
::: code-group
```toml [TOML]
[library.imports.links]
enabled = true
```

```yaml [Compose]
SHPROTIFY_LIBRARY__IMPORTS__LINKS__ENABLED: 'true'
```

```sh [Shell]
export SHPROTIFY_LIBRARY__IMPORTS__LINKS__ENABLED=true
```
:::
<!-- #endregion links -->

<!-- #region imports -->
::: code-group
```toml [TOML]
[library.imports]
format = "original"
max_parallel_jobs = 2
max_temporary_mib = 2048
max_file_mib = 128
draft_retention_hours = 12
```

```yaml [Compose]
SHPROTIFY_LIBRARY__IMPORTS__FORMAT: 'original'
SHPROTIFY_LIBRARY__IMPORTS__MAX_PARALLEL_JOBS: '2'
SHPROTIFY_LIBRARY__IMPORTS__MAX_TEMPORARY_MIB: '2048'
SHPROTIFY_LIBRARY__IMPORTS__MAX_FILE_MIB: '128'
SHPROTIFY_LIBRARY__IMPORTS__DRAFT_RETENTION_HOURS: '12'
```

```sh [Shell]
export SHPROTIFY_LIBRARY__IMPORTS__FORMAT=original
export SHPROTIFY_LIBRARY__IMPORTS__MAX_PARALLEL_JOBS=2
export SHPROTIFY_LIBRARY__IMPORTS__MAX_TEMPORARY_MIB=2048
export SHPROTIFY_LIBRARY__IMPORTS__MAX_FILE_MIB=128
export SHPROTIFY_LIBRARY__IMPORTS__DRAFT_RETENTION_HOURS=12
```
:::
<!-- #endregion imports -->

<!-- #region youtube -->
::: code-group
```toml [TOML]
[library.imports.youtube]
enabled = true
request_interval_seconds = 5
```

```yaml [Compose]
SHPROTIFY_LIBRARY__IMPORTS__YOUTUBE__ENABLED: 'true'
SHPROTIFY_LIBRARY__IMPORTS__YOUTUBE__REQUEST_INTERVAL_SECONDS: '5'
```

```sh [Shell]
export SHPROTIFY_LIBRARY__IMPORTS__YOUTUBE__ENABLED=true
export SHPROTIFY_LIBRARY__IMPORTS__YOUTUBE__REQUEST_INTERVAL_SECONDS=5
```
:::
<!-- #endregion youtube -->

<!-- #region cors -->
::: code-group
```toml [TOML]
[http]
cors_origins = ["https://player.example.org"]
```

```yaml [Compose]
SHPROTIFY_HTTP__CORS_ORIGINS: '["https://player.example.org"]'
```

```sh [Shell]
export SHPROTIFY_HTTP__CORS_ORIGINS='["https://player.example.org"]'
```
:::
<!-- #endregion cors -->

<!-- #region metadata -->
::: code-group
```toml [TOML]
[providers]
contact = "mailto:you@example.org"

[metadata]
enabled = true
```

```yaml [Compose]
SHPROTIFY_PROVIDERS__CONTACT: 'mailto:you@example.org'
SHPROTIFY_METADATA__ENABLED: 'true'
```

```sh [Shell]
export SHPROTIFY_PROVIDERS__CONTACT=mailto:you@example.org
export SHPROTIFY_METADATA__ENABLED=true
```
:::
<!-- #endregion metadata -->

<!-- #region acoustid -->
::: code-group
```toml [TOML]
[metadata.acoustid]
app_key = "YOUR_APPLICATION_KEY"
user_key = "YOUR_USER_KEY"
fpcalc_path = "fpcalc"
```

```yaml [Compose]
SHPROTIFY_METADATA__ACOUSTID__APP_KEY: 'YOUR_APPLICATION_KEY'
SHPROTIFY_METADATA__ACOUSTID__USER_KEY: 'YOUR_USER_KEY'
SHPROTIFY_METADATA__ACOUSTID__FPCALC_PATH: 'fpcalc'
```

```sh [Shell]
export SHPROTIFY_METADATA__ACOUSTID__APP_KEY=YOUR_APPLICATION_KEY
export SHPROTIFY_METADATA__ACOUSTID__USER_KEY=YOUR_USER_KEY
export SHPROTIFY_METADATA__ACOUSTID__FPCALC_PATH=fpcalc
```
:::
<!-- #endregion acoustid -->

<!-- #region nix -->
::: code-group
```toml [TOML]
[http]
bind = "127.0.0.1:3000"

[database]
path = "data/shprotify.db"

[[library.external.sources]]
id = "music"
directory = "music"
```

```sh [Shell]
export SHPROTIFY_HTTP__BIND=127.0.0.1:3000
export SHPROTIFY_DATABASE__PATH=data/shprotify.db
export SHPROTIFY_LIBRARY__EXTERNAL__SOURCES='[{id="music",directory="music"}]'
```
:::
<!-- #endregion nix -->

<!-- #region accent -->
::: code-group
```toml [TOML]
[web.palette.dark]
accent = "#89b4fa"
accent_text = "#11111b"
action = "#89b4fa"
action_text = "#11111b"
link = "#89b4fa"
focus = "#89b4fa"
```

```yaml [Compose]
SHPROTIFY_WEB__PALETTE__DARK__ACCENT: '#89b4fa'
SHPROTIFY_WEB__PALETTE__DARK__ACCENT_TEXT: '#11111b'
SHPROTIFY_WEB__PALETTE__DARK__ACTION: '#89b4fa'
SHPROTIFY_WEB__PALETTE__DARK__ACTION_TEXT: '#11111b'
SHPROTIFY_WEB__PALETTE__DARK__LINK: '#89b4fa'
SHPROTIFY_WEB__PALETTE__DARK__FOCUS: '#89b4fa'
```

```sh [Shell]
export SHPROTIFY_WEB__PALETTE__DARK__ACCENT='#89b4fa'
export SHPROTIFY_WEB__PALETTE__DARK__ACCENT_TEXT='#11111b'
export SHPROTIFY_WEB__PALETTE__DARK__ACTION='#89b4fa'
export SHPROTIFY_WEB__PALETTE__DARK__ACTION_TEXT='#11111b'
export SHPROTIFY_WEB__PALETTE__DARK__LINK='#89b4fa'
export SHPROTIFY_WEB__PALETTE__DARK__FOCUS='#89b4fa'
```
:::
<!-- #endregion accent -->

<!-- #region analysis -->
::: code-group
```toml [TOML]
[library.audio_analysis]
max_audio_seconds = 180
similar_tracks_limit = 8
```

```yaml [Compose]
SHPROTIFY_LIBRARY__AUDIO_ANALYSIS__MAX_AUDIO_SECONDS: '180'
SHPROTIFY_LIBRARY__AUDIO_ANALYSIS__SIMILAR_TRACKS_LIMIT: '8'
```

```sh [Shell]
export SHPROTIFY_LIBRARY__AUDIO_ANALYSIS__MAX_AUDIO_SECONDS=180
export SHPROTIFY_LIBRARY__AUDIO_ANALYSIS__SIMILAR_TRACKS_LIMIT=8
```
:::
<!-- #endregion analysis -->

<!-- #region models -->
::: code-group
```toml [TOML]
[library.audio_analysis.neural]
embedding_model_path = "/models/discogs-effnet-bsdynamic-1.onnx"
mood_model_path = "/models/mtg_jamendo_moodtheme-discogs-effnet-1.onnx"
threads = 1
```

```yaml [Compose]
SHPROTIFY_LIBRARY__AUDIO_ANALYSIS__NEURAL__EMBEDDING_MODEL_PATH: '/models/discogs-effnet-bsdynamic-1.onnx'
SHPROTIFY_LIBRARY__AUDIO_ANALYSIS__NEURAL__MOOD_MODEL_PATH: '/models/mtg_jamendo_moodtheme-discogs-effnet-1.onnx'
SHPROTIFY_LIBRARY__AUDIO_ANALYSIS__NEURAL__THREADS: '1'
```

```sh [Shell]
export SHPROTIFY_LIBRARY__AUDIO_ANALYSIS__NEURAL__EMBEDDING_MODEL_PATH=/models/discogs-effnet-bsdynamic-1.onnx
export SHPROTIFY_LIBRARY__AUDIO_ANALYSIS__NEURAL__MOOD_MODEL_PATH=/models/mtg_jamendo_moodtheme-discogs-effnet-1.onnx
export SHPROTIFY_LIBRARY__AUDIO_ANALYSIS__NEURAL__THREADS=1
```
:::
<!-- #endregion models -->

<!-- #region moods -->
::: code-group
```toml [TOML]
[recommendations.moods]
size = 40
max_tracks_per_artist = 3
rotation = "weekly"

[recommendations.moods.mixes.calm]
rotation = "daily"
threshold = 0.035

[recommendations.moods.mixes.party]
enabled = false
```

```yaml [Compose]
SHPROTIFY_RECOMMENDATIONS__MOODS__SIZE: '40'
SHPROTIFY_RECOMMENDATIONS__MOODS__MAX_TRACKS_PER_ARTIST: '3'
SHPROTIFY_RECOMMENDATIONS__MOODS__ROTATION: 'weekly'
SHPROTIFY_RECOMMENDATIONS__MOODS__MIXES__CALM__ROTATION: 'daily'
SHPROTIFY_RECOMMENDATIONS__MOODS__MIXES__CALM__THRESHOLD: '0.035'
SHPROTIFY_RECOMMENDATIONS__MOODS__MIXES__PARTY__ENABLED: 'false'
```

```sh [Shell]
export SHPROTIFY_RECOMMENDATIONS__MOODS__SIZE=40
export SHPROTIFY_RECOMMENDATIONS__MOODS__MAX_TRACKS_PER_ARTIST=3
export SHPROTIFY_RECOMMENDATIONS__MOODS__ROTATION=weekly
export SHPROTIFY_RECOMMENDATIONS__MOODS__MIXES__CALM__ROTATION=daily
export SHPROTIFY_RECOMMENDATIONS__MOODS__MIXES__CALM__THRESHOLD=0.035
export SHPROTIFY_RECOMMENDATIONS__MOODS__MIXES__PARTY__ENABLED=false
```
:::
<!-- #endregion moods -->

<!-- #region automation -->
::: code-group
```toml [TOML]
[automation]
scan_interval_seconds = 3600
audio_analysis_interval_seconds = 21600
storage_check_interval_seconds = 86400
```

```yaml [Compose]
SHPROTIFY_AUTOMATION__SCAN_INTERVAL_SECONDS: '3600'
SHPROTIFY_AUTOMATION__AUDIO_ANALYSIS_INTERVAL_SECONDS: '21600'
SHPROTIFY_AUTOMATION__STORAGE_CHECK_INTERVAL_SECONDS: '86400'
```

```sh [Shell]
export SHPROTIFY_AUTOMATION__SCAN_INTERVAL_SECONDS=3600
export SHPROTIFY_AUTOMATION__AUDIO_ANALYSIS_INTERVAL_SECONDS=21600
export SHPROTIFY_AUTOMATION__STORAGE_CHECK_INTERVAL_SECONDS=86400
```
:::
<!-- #endregion automation -->

<!-- #region sharing -->
::: code-group
```toml [TOML]
[sharing]
enabled = true
public_url = "https://music.example.org"
default_expiration_days = 7
max_links_per_user = 100
allow_downloads = false
allow_permanent = false
```

```yaml [Compose]
SHPROTIFY_SHARING__ENABLED: 'true'
SHPROTIFY_SHARING__PUBLIC_URL: 'https://music.example.org'
SHPROTIFY_SHARING__DEFAULT_EXPIRATION_DAYS: '7'
SHPROTIFY_SHARING__MAX_LINKS_PER_USER: '100'
SHPROTIFY_SHARING__ALLOW_DOWNLOADS: 'false'
SHPROTIFY_SHARING__ALLOW_PERMANENT: 'false'
```

```sh [Shell]
export SHPROTIFY_SHARING__ENABLED=true
export SHPROTIFY_SHARING__PUBLIC_URL=https://music.example.org
export SHPROTIFY_SHARING__DEFAULT_EXPIRATION_DAYS=7
export SHPROTIFY_SHARING__MAX_LINKS_PER_USER=100
export SHPROTIFY_SHARING__ALLOW_DOWNLOADS=false
export SHPROTIFY_SHARING__ALLOW_PERMANENT=false
```
:::
<!-- #endregion sharing -->

<!-- #region lyrics -->
::: code-group
```toml [TOML]
[lyrics]
providers = ["lrclib"]
```

```yaml [Compose]
SHPROTIFY_LYRICS__PROVIDERS: '["lrclib"]'
```

```sh [Shell]
export SHPROTIFY_LYRICS__PROVIDERS='["lrclib"]'
```
:::
<!-- #endregion lyrics -->

<!-- #region charts -->
::: code-group
```toml [TOML]
[providers]
contact = "mailto:operator@example.org"

[discovery.apple_music]
enabled = true
countries = { jp = "Japan", de = "Germany" }
```

```yaml [Compose]
SHPROTIFY_PROVIDERS__CONTACT: 'mailto:operator@example.org'
SHPROTIFY_DISCOVERY__APPLE_MUSIC__ENABLED: 'true'
SHPROTIFY_DISCOVERY__APPLE_MUSIC__COUNTRIES: '{jp="Japan",de="Germany"}'
```

```sh [Shell]
export SHPROTIFY_PROVIDERS__CONTACT=mailto:operator@example.org
export SHPROTIFY_DISCOVERY__APPLE_MUSIC__ENABLED=true
export SHPROTIFY_DISCOVERY__APPLE_MUSIC__COUNTRIES='{jp="Japan",de="Germany"}'
```
:::
<!-- #endregion charts -->

<!-- #region providers -->
::: code-group
```toml [TOML]
[discovery.deezer]
enabled = true

[discovery.listenbrainz]
enabled = true

[discovery.musicbrainz]
enabled = true
```

```yaml [Compose]
SHPROTIFY_DISCOVERY__DEEZER__ENABLED: 'true'
SHPROTIFY_DISCOVERY__LISTENBRAINZ__ENABLED: 'true'
SHPROTIFY_DISCOVERY__MUSICBRAINZ__ENABLED: 'true'
```

```sh [Shell]
export SHPROTIFY_DISCOVERY__DEEZER__ENABLED=true
export SHPROTIFY_DISCOVERY__LISTENBRAINZ__ENABLED=true
export SHPROTIFY_DISCOVERY__MUSICBRAINZ__ENABLED=true
```
:::
<!-- #endregion providers -->

<!-- #region source -->
::: code-group
```toml [TOML]
<!--@include: @/public/examples/shprotify.toml-->
```

```yaml [Compose]
SHPROTIFY_LIBRARY__EXTERNAL__SOURCES: '[{id="music",directory="/music"}]'
```

```sh [Shell]
export SHPROTIFY_LIBRARY__EXTERNAL__SOURCES='[{id="music",directory="/music"}]'
```
:::
<!-- #endregion source -->

<!-- #region youtube-cookies -->
::: code-group
```toml [TOML]
[library.imports.youtube]
cookies_file = "/run/secrets/shprotify/youtube.cookies"
```

```yaml [Compose]
SHPROTIFY_LIBRARY__IMPORTS__YOUTUBE__COOKIES_FILE: '/run/secrets/shprotify/youtube.cookies'
```

```sh [Shell]
export SHPROTIFY_LIBRARY__IMPORTS__YOUTUBE__COOKIES_FILE=/run/secrets/shprotify/youtube.cookies
```
:::
<!-- #endregion youtube-cookies -->

<!-- #region youtube-wrapper -->
::: code-group
```toml [TOML]
[library.imports.youtube]
yt_dlp_path = "/opt/shprotify/youtube.sh"
```

```yaml [Compose]
SHPROTIFY_LIBRARY__IMPORTS__YOUTUBE__YT_DLP_PATH: '/opt/shprotify/youtube.sh'
```

```sh [Shell]
export SHPROTIFY_LIBRARY__IMPORTS__YOUTUBE__YT_DLP_PATH=/opt/shprotify/youtube.sh
```
:::
<!-- #endregion youtube-wrapper -->
