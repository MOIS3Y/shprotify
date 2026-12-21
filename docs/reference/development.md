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

## Project language {#language}

Please use English for issues, pull request titles and descriptions,
code reviews and public discussions. Even if you and the person replying
share another language, someone else may be searching for the same
solution later. Simple English is fine. Feel free to use translation tools.

Use English for identifiers, code comments, technical documentation in
the source tree and commit messages. Write translations and localized
guides in their target language. When reporting a translation issue,
quote the original text so others can find it.

## Before you start

For small fixes, feel free to open a pull request directly. If you have a
new feature, API change or major refactor in mind, discuss it in a GitHub
issue first. Describe who would benefit, when they'd use it and how you
propose to solve the problem. Wait for feedback before investing time in
a large change.

Two principles guide design decisions and code review.

- **KISS (Keep It Simple)**. When several solutions meet the requirements,
  choose the one that's easiest to understand, test and maintain.
- **YAGNI (You Aren’t Gonna Need It)**. Build only what the current task
  needs. For example, adding a recommendation source doesn't require
  building a plugin system for sources you might support later.

If a feature would be difficult to maintain, we may suggest a simpler
approach or decline the proposal. It's worth agreeing early on what belongs
in the first pull request and how to verify it.

## Start a development environment

```sh
git clone https://github.com/MOIS3Y/shprotify.git
cd shprotify
```

With Nix, run `nix develop` in each terminal. The shell includes the
server, Web and documentation build tools. [Nix guide](../guide/nix.md#docker-image)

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

### Code documentation {#rustdoc}

Write Rust comments in English and update them alongside the code.
Check the descriptions in callers and the SDK as well.

- Start a module with `//!` to explain its purpose and responsibilities.
- Use `///` for public APIs and important internal functions. Start with
  what callers can expect. Include constraints, side effects and failure
  behavior that affect how callers use the result.
- For public functions returning `Result`, describe when errors occur in
  `# Errors`. If a function can panic, explain when in `# Panics`. Include
  an example when the order of calls matters.
- Use `//` inside a function to explain a decision, such as why the session
  needs another check after an external service responds.

Run this from the repository root to check rustdoc links and markup,
including private items.

```sh
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps --document-private-items
```

When user-visible behavior changes, update the matching pages in both
languages. For an API or migration change, check whether you need to
[regenerate a reference](./documentation.md).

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
stable release. For local changes, run `just server` or
[build the image locally](../guide/nix.md#docker-image).

## Versioning {#versioning}

See [Versioning & releases](./releases.md) for guidance on choosing a
version, updating dependencies and publishing an image to GHCR.
