# Commands

Run as the service user with the same configuration, working directory and
environment as the server. In Compose prefix each command below with
`docker compose exec shprotify`.

## Inspect the installation

```sh
shprotify --version
shprotify config check
shprotify scan
```

`config check` validates settings, external roots and enabled local dependencies without opening the database. `scan` prints file information as JSON Lines. To update the catalog [start a library scan](../guide/library.md#import-a-folder).

## Accounts

Replace `alice` with the desired name. Run only the command you need.

| `shprotify user …` | Effect |
| --- | --- |
| `create --name alice` | Create a member and print the first API key once. |
| `password --name alice` | Set a password and revoke password sessions. |
| `role --name alice --role admin` | Grant admin access. Use `member` to remove it. |
| `token --name alice` | Issue an additional key. |
| `revoke --name alice` | Revoke every key for this account. |

Use `--config PATH` to select a [specific file](../guide/configuration.md). For
password input from a secret manager see `shprotify user password --help`.
