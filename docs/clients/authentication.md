# Authentication and errors

Keep a separate connection for each server and account. After sign-in,
use the token with `GET /api/v1/me` to check the account and its role.
[Try sign-in with curl](./overview.md)

## Sign in, keep a token and sign out

Send the username and password to `POST /api/v1/auth/login`. The response
contains `access_token`, `token_type: "Bearer"` and `expires_at` in Unix
seconds. Send the token on later requests in this header:

```http
Authorization: Bearer TOKEN
```

| Credential | When it expires | How it is revoked |
| --- | --- | --- |
| Password session | At `expires_at`, after 30 days by default. | `POST /api/v1/auth/logout` ends the current session. A password reset ends all the account's password sessions. |
| Personal API key | When explicitly revoked. | The owner or an administrator can revoke a key. A password reset leaves them valid. |

A session token is opaque. Read `expires_at` from the response and
prompt the user to sign in again when the session expires. Shprotify
issues a new session on password sign-in.

> [!IMPORTANT]
> Store the token in the operating system's credential store when available.
> Keep it out of logs and send it only to the server that issued it.

## Choose the credential

Call `GET /api/v1/capabilities` before sign-in. Catalog reads, search, artwork
and personal collections require a bearer credential. A
[public link](../guide/sharing.md) has its own guest flow.

Use one key per trusted application. A key inherits the account's role. Require
a password session for `/me/password`, `/me/profile`, `/me/keys`,
`/me/integrations/listenbrainz`, writes under
`/users` and all `/users/{id}/keys` operations. An administrator role alone
cannot replace that session.

## Personal ListenBrainz token

At `/api/v1/me/integrations/listenbrainz`, `GET` returns `enabled` (allowed
by the server) and `connected` (token stored). `PUT` accepts a JSON object
with a `token` field. `DELETE` removes the local connection. Both writes
return `204` on success. Never send the token in a URL or log the request
body. [Token storage](./profile.md#listenbrainz)

## Recover from failure

On `401` check whether a temporary ticket expired before clearing the user's
session. On `403` check role and credential type. Treat network failures
separately from [API errors](../reference/errors.md).
