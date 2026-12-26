# Users and access

Everyone on the server shares one music library. Each user has their own
favorites, playlists, queue and listening history. Once you've created an
administrator in the [quick start](./quick-start.md), you can invite others.

## Add a user

From the account menu choose **Users → Add user**. Enter a name and a password.
This creates an account without a permanent API key. You can issue one later.

### From a terminal

Open a terminal in the folder containing `compose.yaml`. Replace `bob`
with the new username and run both commands:

```sh
docker compose exec shprotify shprotify user create --name bob
docker compose exec shprotify shprotify user password --name bob
```

The first command creates a member account. The second asks you to enter
a password twice. The terminal hides the characters as you type.

To sign in through a client, the user needs the server address, their
username and password. Accounts are created by an administrator.
There's no public sign-up page.

> [!NOTE]
> The command that creates an account shows its personal API key once.
> Keep it private like a password. Users sign in with their password.

## Choose a role

| Role | What it can do |
| --- | --- |
| Member (`member`) | Listen to music, make playlists and use recommendations. |
| Administrator (`admin`) | Do everything a member can, plus manage accounts, scan folders and update catalog data. |

To grant administrator access, run this command.

```sh
docker compose exec shprotify shprotify user role --name bob --role admin
```

Use this command to restore the member role.

```sh
docker compose exec shprotify shprotify user role --name bob --role member
```

The new role takes effect immediately. The user can keep using the same session.

## Set how long users stay signed in

Sign in once to use the Web player in multiple tabs of the same browser
profile. Select **Remember me** on a personal device to stay signed in
after restarting the browser. Otherwise the cookie lasts for the browser
session. Some browsers restore session cookies when reopening tabs.
On shared devices, sign out through the account menu to end the session
in all tabs.

Use [HTTPS](./proxy.md) for public or untrusted networks. HTTP works on
a trusted local network, but anyone able to intercept traffic can read
the password and session cookie. Use a dedicated hostname for Shprotify.
Cookies are shared across ports on the same host.

A password session lasts 30 days by default. Users sign in again once it
expires. To make new sessions last seven days, use one of these settings:

<!--@include: @/.vitepress/config-examples.md#session-->

The value is in seconds. Existing sessions keep their original expiry.
Using the client doesn't extend a session.
[How to apply settings](./configuration.md)

## Recover access

If a user forgets their password, set a new one with `user password`.
You can also use this to reset your administrator password from a terminal
on the server. Replace `bob` with the right username:

```sh
docker compose exec shprotify shprotify user password --name bob
```

This signs the user out of all password sessions. Their personal API keys
keep working.

If a personal API key is lost or exposed, revoke the account's keys:

```sh
docker compose exec shprotify shprotify user revoke --name bob
```

This revokes every personal API key for the account and keeps its password
sessions and data. To issue a replacement, use `user token --name bob`.
[How API authentication works](../clients/authentication.md)

## Who can see the library?

Browsing requires an account. Members can publish playlists for other accounts.
Guests need a [public link](./sharing.md) to a selection. The database contains
personal data including listening history. Limit access to the server and its
backups.

To revoke just one key, open **Users**, choose the account and review its keys.
Users can also manage [their own keys](../clients/profile.md).

## Optional avatars

To let users opt in to Gravatar, [enable](./configuration.md) the integration
on the server. Each user still needs to choose it in
[their profile](../clients/profile.md). Changing the email turns it off until
the next opt-in.

<!--@include: @/.vitepress/config-examples.md#gravatar-->
