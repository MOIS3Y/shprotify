# Public links

To share a playlist with other accounts, publish it on the server. To send
music to someone without an account, enable public links. They are off by
default.

## Set a reachable address

Set up [HTTPS](./proxy.md) first. Use the public origin of the player without a
trailing slash. Without `public_url` a link copied from localhost may refer to
the recipient's own computer.

<!--@include: @/.vitepress/config-examples.md#sharing-->

[Apply the change](./configuration.md), create a link on a track and open it in a private window. The full Web package provides the guest player. An API-only installation needs a client that can open the link.

## Who can manage links

Under **Shared links**, you can view visit statistics for your links and
revoke any of them. While a link is active, only its owner can copy its URL,
edit the description, change the expiration date or allow downloads.

Administrators can also see other users' links and visit statistics.
They can revoke those links but cannot copy their URLs or change their
settings.

## Limits

The default lifetime is 1 to 365 days. Expired links count toward the account
limit (1 to 1000). You cannot extend an expired link. Revoke it to free up
a slot and create a new link if needed. Permanent links and the download
button each require separate permission.

::: warning Original audio
Anyone with the link can save the stream even if you hide the download button.
Revoking the link leaves copies already saved on other devices. Share only
music you have permission to distribute.
:::
