# Contributing

Start with a corrected example, a test for a bug or a small server change.
If you report a problem, include your Shprotify version, what you did,
what you expected and what happened.
[Project issues on GitHub](https://github.com/MOIS3Y/shprotify/issues)

| What you want to change | Where to start |
| --- | --- |
| Server behavior | Run the server locally and find the module. [Architecture](./architecture.md) |
| How data is stored | Review the table relationships and migration workflow. [Database](./database.md) |
| A guide, example or the API reference | Run the website locally. [Documentation and references](./documentation.md) |
| Player text or a new language | [Find a message and check your translation](./translations.md). |

## Start a development environment

```sh
git clone https://github.com/MOIS3Y/shprotify.git
cd shprotify
```

With Nix, run `nix develop` in each terminal. The shell includes the
server, Web and documentation build tools. [Nix guide](../guide/nix.md)

Without Nix, install Git, a C/C++ toolchain, Rust 1.99 or newer with Cargo,
and FFmpeg. The project commands use a POSIX shell and `just`.

```sh
rustup component add rustfmt clippy
cargo install --locked just
```

For the Web client, add the WebAssembly target and
install the CLIs below. The versions match the workspace lockfile.

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked dioxus-cli --version 0.7.10
cargo install --locked wasm-bindgen-cli --version 0.2.130
```

Check that `dx --version` reports Dioxus. Deno also provides a command called
`dx`. Put the directory containing the Dioxus CLI first in `PATH`.
You can skip the Web tools for server-only development.

### First run

```sh
just setup
just admin
just dev
```

Open [Shprotify](http://127.0.0.1:3000) and sign in as `admin`. Run
`just admin alice` to choose another name when creating an account.
The password prompt requires a terminal and at least 12 bytes.
Use `just cli user password --name admin` to reset an existing password.
If you interrupted the first password prompt, set the password this way
and finish with `just cli user role --name admin --role admin`.

`just setup` creates `dev/music/` and copies `examples/development.toml` to
`dev/shprotify.toml` only if the file is missing. The launch and account
commands also run setup, so returning contributors can start with `just dev`.
Git ignores `dev/`. The development config keeps the database in
`dev/shprotify.db` and managed audio in `dev/imports/`. To scan existing
music, copy tracks into `dev/music/` and start a scan under **Server**.

For the full list of commands, run `just`. Use `just cli config check` to
validate local settings. The CLI uses the same config as the server.
As usual, `SHPROTIFY_*` environment variables override the file. Check for
overrides such as `SHPROTIFY_DATABASE__PATH` before creating a dev account.

### Choose a workflow

| Command | Result |
| --- | --- |
| `just dev` | Build Web and serve it alongside the API with Axum on port 3000 |
| `just server` | Run the API alone on port 3000 |
| `just web` | Build static files in `target/dev-web/public/` |
| `just dev-web` | Run Dioxus with hot reload on port 8080 |

`just dev` and `just server` select the Web mode for that process only.
Restart `just dev` after editing Web files. The development config also
enables [Swagger UI](http://127.0.0.1:3000/docs/).

For live UI changes, run `just server` in one terminal and `just dev-web`
in another. Open [the Dioxus dev server](http://127.0.0.1:8080).
Dioxus forwards `/api/` to Axum. If you change the API address, update
the proxy in `crates/web/Dioxus.toml` too. CSS and many RSX edits appear
immediately. Other Rust changes trigger a client rebuild. Restart the
API separately for server changes. Use `just dev` to check the palette
injected by Axum and the final routing behavior.

You can also run the server directly after creating the dev config.

```sh
cargo run --locked -p shprotify -- --config dev/shprotify.toml
```

From another terminal, check the API with
`curl -fsS http://127.0.0.1:3000/api/v1/health`.

## Make and check the change {#checks}

Keep module tests next to the code they cover. For workflows that cross
several parts of the server, use the HTTP tests in `crates/server/tests/e2e/`.
These start the real executable with a temporary SQLite database and test audio.
Where needed, local fixtures stand in for external providers. The
scenarios only need loopback sockets.

```sh
cargo test --locked -p shprotify --test e2e
```

Before submitting a change, check formatting, run Clippy and run the tests.

```sh
just check
just test
```

For Web changes, also run `just check-web` to lint the WebAssembly target.
Use `just fmt` to format Rust code.

Keep contracts and important constraints next to the Rust code in
`///` and `//!` comments. When user-visible behavior changes, update
the matching pages in both languages. For an API or migration change,
check whether you need to [regenerate a reference](./documentation.md).

### Rust formatting and lints

The project uses Rust 2024 formatting, LF line endings and a target width
of 79 characters. The settings in `rustfmt.toml` shorten `User { name: name }`
to `User { name }`. Check long comments for line breaks yourself.

When adding a crate, put `workspace = true` under `[lints]` in its
`Cargo.toml`. The root `[workspace.lints]` rules deny unsafe code,
`dbg!`, `todo!` and `unimplemented!`. Clippy warns about `unwrap()`,
`expect()` and `panic!`. Project checks treat warnings as errors.

The settings in `clippy.toml` allow those last three in tests. Clippy can
treat integration test helpers as regular code. Return `Result` and use
`?` to propagate failures when preparing fixtures or starting processes.

In CI, `nix flake check` runs Clippy across the native workspace and checks
the web client separately for `wasm32-unknown-unknown`.

## Working with Git {#git}

Start from the latest `main` and create a branch for one task. For example,
use `fix/player-queue` for a playback queue fix.

```sh
git fetch origin
git switch --no-track -c fix/player-queue origin/main
```

Keep a change, its tests and the relevant documentation in the same commit.
Save unrelated cleanup for another change. Review `git status --short` and
`git diff --cached` before committing. Run `git diff --cached --check` to
catch whitespace errors and leftover conflict markers.

### Commit messages

Write in English using [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/).
The subject appears in release notes. Make it understandable to someone
who hasn't read the issue.

```text
fix(player): skip unavailable tracks in the queue

A file can disappear after playback starts. Keep the remaining
tracks in order and let the listener continue using the player.
```

- Start with a type. Optionally add a short scope in parentheses, such as
  `player`, `api`, `web` or `nix`. Look at recent commits for familiar names.
- Follow the colon with a space. Start the description with a lowercase
  imperative verb and omit the final period.
- Aim for at most 79 characters per line, including the subject prefix.
  Keep URLs and long identifiers intact.
- A subject alone is fine for a small change. When context matters, leave
  a blank line and explain the motivation, constraints or impact.

The type determines the release notes section. See `cliff.toml` for the groups.

| Type | When to use it |
| --- | --- |
| `feat` | A new capability |
| `fix`, `revert` | A bug fix or a reversal of an earlier change |
| `perf` | Faster execution or lower resource use |
| `docs` | Documentation and examples |
| `build`, `ci` | Builds and dependencies, or automated checks and publishing |
| `refactor`, `style` | Restructuring or formatting without changing behavior |
| `test`, `chore` | Tests or project maintenance |

Discuss breaking changes first. Put `!` before the colon and add a
`BREAKING CHANGE:` footer after a blank line with migration instructions.
For example, a hypothetical option rename might look like this.

```text
refactor(config)!: rename the web asset directory option

BREAKING CHANGE: Replace web.path with web.directory in shprotify.toml.
```

## Describe the contribution

In the pull request, explain the problem, what happens after the change
and how you checked it. For a bug fix, include a short way to reproduce
the original behavior when possible.

If AI contributed substantially, describe its role in the PR.
See [AI-assisted development](./ai.md) for a sample description and
instructions you can copy into your agent.

## CI and images for client development

GitHub Actions runs `nix flake check` on pull requests and pushes to
`main`. The checks build the site, compare the stored OpenAPI with the
server's actual response, and compare the database reference with the
migrations. Every successful push to `main` can deploy the site, including
pushes that change only server code or build inputs.

On `main`, CI builds one Docker image and tests it twice, first with
the built-in Web client and then with `SHPROTIFY_WEB__ENABLED=false`.
Only releases publish images to GHCR.

For reproducible client tests, set `SHPROTIFY_IMAGE` to an exact release
such as `ghcr.io/mois3y/shprotify:0.1.0`. Use `latest` to check the newest
stable release. For unreleased changes, run `just server` or
[build the image locally](../guide/nix.md).

Dependabot checks Nix flake inputs and GitHub Actions versions once
a month and proposes updates in pull requests.

## Versioning {#versioning}

Set the Shprotify version once in `[workspace.package]` in the root
`Cargo.toml`. The server, Web, SDK, Core and i18n inherit it with
`version.workspace = true`. Internal dependencies use paths declared in
`[workspace.dependencies]`. Nix packages, including both site builds,
and the Docker image tag use the same release number.

Use `X.Y.Z` to plan a release. During `0.x` development, use a patch release
(`0.1.1`) for compatible fixes and a minor release (`0.2.0`) for new features.
Include any steps administrators need to take in the release notes.
After `1.0.0`, breaking changes to the public contract require a major
version bump.

### Server and HTTP API versions

Upgrading from `0.1.0` to `0.2.0` changes the server version and OpenAPI
`info.version`. Compatible routes stay under `/api/v1`. Clients check
`api_version` and the features they need in the
[capabilities response](../clients/overview.md). Keep the client usable
when an older server doesn't advertise a new feature.

### Future clients

Standalone applications can ship on independent schedules. Set the client's
own `package.version` and continue inheriting shared metadata and dependencies.
Reserve tags such as `desktop-v0.1.0`, `tui-v0.1.0` or `android-v0.1.0`
for their releases. The current publishing workflow handles only the main
product's `vX.Y.Z` tags. Each client will need its own release process.

## Publishing a release

1. Change `workspace.package.version` in the root `Cargo.toml`.
2. Run `cargo update --workspace` and review the changes in `Cargo.lock`.
3. [Refresh the OpenAPI snapshot](./documentation.md#openapi) even if the
   routes stayed the same. Review the diff and run
   `nix flake check --no-update-lock-file`.
4. Commit the verified changes. With git-cliff installed, run
   `git cliff --unreleased` at the repository root to preview the release notes.

Tag the checked commit with the matching `vX.Y.Z` and push the tag.
For example, for version `0.1.0` use these commands.

```sh
git tag -a v0.1.0 -m "Shprotify 0.1.0"
git push origin v0.1.0
```

Actions checks the tag against `Cargo.toml`, tests the Linux
amd64 image,
pushes the versioned image to GHCR and creates a GitHub release with notes
from git-cliff. The highest stable tag also updates the `latest` image.

### First-time GitHub setup

- In **Settings → Pages**, select **GitHub Actions** as the source.
- After the first successful image push, open **Packages → shprotify →
  Package settings** and set the package visibility to **Public** so
  clients can pull it anonymously. The workflow uses the built-in
  `GITHUB_TOKEN`. If the package already exists and the push is denied,
  grant the repository write access under **Manage Actions access**.
  [GitHub Container registry](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry)
