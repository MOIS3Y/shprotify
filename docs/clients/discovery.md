# Discovery and imports

Start with `GET /api/v1/me/discovery/rediscover` or
`GET /api/v1/me/discovery/unheard`. These use the existing library. For
external suggestions check the [enabled providers](../guide/discovery.md).

## Request a feed

Use the variables from [first requests](./overview.md).

```sh
curl -i -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"kind":"personal"}' "$API/me/discovery/feeds"
```

After `202 Accepted` poll `GET /api/v1/me/discovery/jobs/{id}` with the job ID.
Use `feed_id` for `GET /api/v1/me/discovery/feeds/{id}/items`. A later
`POST /api/v1/me/discovery/feeds/{id}/refresh` creates another job. Keep
existing results visible while it runs.

## Save a suggestion {#display-recommendations}

Read `GET /api/v1/me/discovery/candidates/{id}`. Use the candidate ID for
feedback and the matching local recording ID for library playback. Send the
latest `feedback.version` and preserve other choices when changing `wanted` via
`PUT /api/v1/me/discovery/candidates/{id}/feedback`.

```json
{"version":0,"reaction":null,"hidden":false,"wanted":true}
```

Read the list with `GET /api/v1/me/discovery/wishlist`. Keep feedback on
suggestions separate from reactions to catalog recordings.

## Import audio

Check `GET /api/v1/imports/providers` before showing source actions. For direct
links send `POST /api/v1/me/imports/links` with a public audio URL you control.
Replace the example address.

```json
{"url":"https://media.example.org/song.flac","stage_audio":true}
```

- Uploads go to `POST /api/v1/me/imports/uploads`. Check `features.imports.upload_limit_bytes` before reading a large file.
- For YouTube, post to `/api/v1/me/imports/youtube/searches`, list `/api/v1/me/imports/{id}/sources` and let the user choose a source for `POST /api/v1/me/imports/youtube`.
- Follow `GET /api/v1/me/imports/{id}`. When review is required, read and submit `/api/v1/me/imports/{id}/review`. Keep the job ID so a user can return after closing the client. [Request schemas](../reference/api.md)

## Upload a file for review

Place `song.mp3` in the working directory. Send the bytes directly. Use a URL-encoded filename for other names.

```sh
curl -fsS -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H 'Content-Type: application/octet-stream' --data-binary @song.mp3 \
  "$API/me/imports/uploads?filename=song.mp3&stage_audio=true"
```

Replace `1` with the job ID. Wait for `status` to become `ready` before requesting the draft.

```sh
job="$API/me/imports/1"
curl -fsS -H "Authorization: Bearer $ACCESS_TOKEN" "$job"
curl -fsS -H "Authorization: Bearer $ACCESS_TOKEN" "$job/review"
```

After the user checks the details, submit the chosen title and credits. This publishes the recording to the shared catalog. A completed job returns `recording_id` and `file_id`.

```sh
curl -fsS -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"title":"Midnight Echo","artists":[{"name":"Moon Lantern"}]}' \
  "$job/review"
```
