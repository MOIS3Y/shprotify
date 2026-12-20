# API errors

Read the HTTP status first. For example, requesting `GET /api/v1/recordings`
without a token returns `401`.

```json
{
  "error": {
    "code": "unauthorized",
    "reason": null,
    "message": "Authentication required"
  }
}
```

Decode `code` and `message` as strings, `reason` as a nullable string.
Translate a known reason such as `account.username_taken` first, then fall back
to the category. Leave room for unknown codes. The English message may change.
`HEAD` has no body and proxies may return HTML.

## Error categories

| HTTP | `code` | What to do |
| --- | --- | --- |
| 400 | `bad_request` | Check parameters and syntax. |
| 401 | `unauthorized` | Renew the credential or ticket. |
| 403 | `forbidden` | Check role and session type. |
| 404 | `not_found` | Check the ID and availability. |
| 405 | `method_not_allowed` | Read `Allow`. |
| 409 | `conflict` | Reload state before merging changes. |
| 413 | `payload_too_large` | Reduce the request size. |
| 415 | `unsupported_media_type` | Check `Content-Type`. |
| 416 | `range_not_satisfiable` | Recheck file size and byte range. |
| 422 | `validation_error` | Correct the input. |
| 429 | `too_many_requests` | Respect `Retry-After`. |
| 500 | `internal_error` | Check server logs. |
| 503 | `service_unavailable` | Retry later. |

If a write times out, check what the server saved before retrying. An accepted
background job can still fail. Read its final status separately.

## Error reasons {#reasons}

For example, a `409 conflict` with `account.username_taken` calls for a new
username, while `playlist.version_conflict` calls for a playlist refresh.
New reasons may appear in future releases. Fall back to `code` when `reason`
is `null` or unknown.

### Sign-in and permissions

| HTTP | `reason` | What to do |
| --- | --- | --- |
| 401 | `auth.invalid_credentials` | Ask the user to check their username and password. |
| 403 | `auth.admin_required` | Only administrators can perform this action. |
| 403 | `auth.password_required` | Prompt for a password sign-in. An API key cannot authorize this action. |
| 429 | `auth.password_busy` | Password workers are busy. Retry later. |

### Account and API keys

| HTTP | `reason` | What to do |
| --- | --- | --- |
| 409 | `account.username_taken` | Ask the user to choose another username. |
| 409 | `account.username_mismatch` | Confirmation requires the exact current username. |
| 409 | `account.admin_protected` | Administrator accounts cannot be deleted. |
| 409 | `account.active_imports` | Wait for this user's imports to finish or cancel them. |
| 409 | `account.use_self_service` | For your own account, use `/api/v1/me/password` or `/api/v1/me/keys`. |
| 409 | `account.key_limit` | The account already has 10 API keys. Offer to revoke an unused key. |
| 422 | `account.invalid_username` | Use 1 to 64 ASCII letters, digits, `.`, `_` or `-`. |
| 422 | `account.invalid_email` | Ask the user to check the email address. |
| 422 | `account.invalid_profile_name` | Limit first and last names to 100 characters each. Remove control characters. |
| 422 | `account.invalid_key_name` | Use a key name of 1 to 64 characters without control characters. |
| 422 | `account.invalid_listenbrainz_token` | Check the token at ListenBrainz. |
| 409 | `account.listenbrainz_disabled` | The administrator disabled ListenBrainz. |
| 503 | `account.listenbrainz_unavailable` | Token validation is temporarily unavailable. |
| 422 | `account.incorrect_password` | Ask the user to re-enter the current password. |
| 422 | `account.password_too_short` | Use at least 12 characters for the new password. |
| 422 | `account.password_too_long` | The password exceeds 1024 bytes in UTF-8. Ask for a shorter password. |
| 422 | `account.password_control_characters` | Remove tabs, line breaks and other control characters. |

### Library and background jobs

| HTTP | `reason` | What to do |
| --- | --- | --- |
| 422 | `library.missing_recordings` | One or more recordings are missing. Check their IDs. |
| 409 | `scan.already_running` | A scan is running. Show its progress. |
| 409 | `scan.shutting_down` | The scanner is shutting down. Defer the next scan. |
| 409 | `metadata.worker_busy` | The metadata worker is busy. Retry later. |
| 409 | `metadata.artwork_busy` | The artwork decoder is busy. Retry later. |

### Playback and public links

| HTTP | `reason` | What to do |
| --- | --- | --- |
| 409 | `playlist.version_conflict` | Reload the playlist and reconcile changes before saving. |
| 409 | `queue.version_conflict` | Reload the queue and check the track order before saving. |
| 409 | `history.event_id_conflict` | This `event_id` already identifies a different report. Check the original event before retrying. |
| 409 | `share.limit_reached` | The user reached the public link limit. Offer to remove an old link. |
| 409 | `share.no_playable_tracks` | No playable tracks are available. Check the files and scan results. |
