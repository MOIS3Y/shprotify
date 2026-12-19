# Versioning & releases

Shprotify follows [Semantic Versioning (SemVer 2.0.0)](https://semver.org/).

The version number tells users what to expect from an upgrade and whether
they may need to adapt a client or server configuration. Consider every
change since the previous release, including changes to bundled software.

## Choosing a version

Use the format `X.Y.Z`. If a release includes several changes, choose
the highest bump any of them requires. Reset all components to the right
of the one you increase to zero.

| What changes for users | Component to increase |
| --- | --- |
| A backward-compatible fix | Patch `Z` |
| A backward-compatible feature | Minor `Y` |
| A change that breaks compatibility | Major `X` |

**In the `0.x` series**, minor releases may include breaking changes.
Patches preserve compatibility. The major version rule in the table
applies from `1.0.0` onward.

To assess compatibility, check whether existing clients, configurations
and integrations that rely on documented behavior will keep working.
Describe any steps administrators or client developers need to take
in the release notes.

## When to publish a separate release

A dependency update can restore a feature or fix a vulnerability even
if the Shprotify source code stays the same. Ship a patch for such
compatible fixes. Routine dependency updates can wait for the next
planned release. Changes to documentation or development tools that
leave the shipped product unchanged need no separate release.

Each published version identifies a single release. If the contents
of an image change, publish a new version so users can always retrieve
the same build by its exact tag. The `latest` tag tracks the highest
stable version and moves when a newer one ships.

## Product, API and client versions

Components released with the server share a version. Nix packages and
the Docker image inherit that version. Clients with independent release
cycles can use their own version numbers and tags.

The HTTP API has its own version. OpenAPI `info.version` identifies the
server release. Compatible additions keep existing API paths. Breaking
changes to the HTTP contract require a new API version.

When connecting, clients check `api_version` and the features advertised
in the [capabilities response](../clients/overview.md). If the server
doesn't advertise an optional feature, keep the rest of the client usable.

## Release notes

Release notes use [commit messages](./development.md#git) in the
Conventional Commits format. **Squash and merge** turns the entire PR
into one commit. Before merging, check that its subject describes the
overall change. For breaking changes, include migration instructions
in the `BREAKING CHANGE:` footer.

To add an introduction, write the tag annotation in English. Briefly
explain why the update matters and what users should do before installing it.

## Publishing a release

For local previews, install `git-cliff` or enter `nix develop`.

1. Change `workspace.package.version` in the root `Cargo.toml`.
2. Run `cargo update --workspace` and review the changes in `Cargo.lock`.
3. [Refresh the OpenAPI snapshot](./documentation.md#openapi) even if the
   routes stayed the same. Review the diff and run
   `nix flake check --no-update-lock-file`.
4. Commit the verified changes. Set `tag` to the manifest version in
   `vX.Y.Z` format and preview the notes before creating the tag.

```sh
tag="v$(nix eval --raw .#server.version --no-update-lock-file)"
git cliff --unreleased --tag "$tag" --use-branch-tags --offline --strip header
```

The preview leaves Git tags untouched. Offline mode uses Git author names
and commit links in place of GitHub metadata. To preview your own
introduction, append `--with-tag-message "$(cat notes.md)"`.

To release without a custom introduction, create a signed tag on the
verified commit using the tag name as its annotation.

```sh
git tag -s "$tag" -m "$tag"
```

If you wrote an introduction in `notes.md`, use
`git tag -s "$tag" --cleanup=whitespace -F notes.md` instead. This preserves
Markdown headings that start with `#`. Keep the file out of the commit.

Push the tag with `git push origin "$tag"`. GitHub Actions checks it
against the manifest version, tests and publishes the image to GHCR,
and creates a GitHub release.

### First-time GitHub setup

- In **Settings → Pages**, select **GitHub Actions** as the source.
- After the first successful image push, open **Packages → shprotify →
  Package settings** and set the package visibility to **Public** so
  clients can pull it anonymously. If GitHub denies a push to an existing
  package, grant the repository write access under **Manage Actions access**.
  [GitHub Container registry](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry)
