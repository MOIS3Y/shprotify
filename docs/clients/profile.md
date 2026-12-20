# Account and language

In the browser, choose English, Russian or the system default on the sign-in
page or under **Account**. The choice stays in this browser. You can switch
languages during playback. Use the theme button for a light, dark or system
appearance.

## Update your profile

Use the pencil beside your profile to edit account details. Remember your new
username for the next sign-in. If the server allows Gravatar, add your email
and opt in to show your avatar. The server sends a SHA-256 hash of the address
to Gravatar.

Change your password under **Security** and sign in again. If you forgot it,
ask the [administrator](../guide/accounts.md) for a reset. Existing API keys
remain valid.

## Connect ListenBrainz {#listenbrainz}

If tracks lack MusicBrainz IDs, [Personal Picks](../guide/discovery.md)
can identify several artists in one ListenBrainz request. Connecting is
optional. Shprotify does not submit listens to your ListenBrainz profile.

::: warning Only connect to a server you trust
Shprotify stores your token unencrypted. Anyone who can read the database
or a backup can use the token on your behalf.
:::

1. Sign in to Shprotify with your password. Use HTTPS over the network.
2. Copy your User Token from [ListenBrainz settings](https://listenbrainz.org/settings/).
3. Under **Account → Integrations**, select **Connect** next to ListenBrainz.
   Paste the token and select **Verify and save**.
4. Refresh Personal Picks to use the connection.

**Replace token** keeps the old token until the new one passes validation.
**Disconnect** removes it from Shprotify even if an administrator has disabled
the integration. To invalidate copies in old backups, reset your token at ListenBrainz.

## Connect a trusted app

1. Open **API keys → Create key**. Give each app a recognizable name.
2. Confirm with your current password. Copy the key immediately. You can only see it once.
3. Enter the server address and key in the app. Revoke the key when you stop using it or lose the device.

A key grants access to your account until revoked. Never send it in a music
link or include it in a screenshot.
