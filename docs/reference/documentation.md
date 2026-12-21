# Documentation and references

The site is built from Markdown with VitePress. Run a local preview
for prose changes. Regenerate OpenAPI and DBML from the server and
migrations when their contracts change.

## Share the docs with an AI assistant

Select the robot icon next to search, then **Copy link for AI** to copy
the link to the [documentation index](/llms.txt).
Send it with your question, Shprotify version, installation method and
preferred language. Leave out passwords, API keys and cookies.

If your assistant can't open links, select **Copy page** on an article
and paste the text into the chat. You can also download
[all articles in one file](/llms-full.txt) for offline use.

Both languages use the same English export. At build time, VitePress
follows the sidebar, expands examples and writes the articles to
`markdown/`. There's no separate set of articles to maintain.

## Open the site locally

You'll need Node.js 22 or newer, Python 3 and Graphviz (`dot`).
The `nix develop` shell includes them.

Run `just docs` from the repository root. This installs dependencies on first
use. To run the same steps manually use the following commands.

```sh
cd docs
npm ci --ignore-scripts
npm run dev
```

Open the address VitePress prints. After dependencies are installed,
the site checks and builds use local files.

## Find the source file

| What you're editing | Where to look under `docs/` |
| --- | --- |
| Installing and running the server | `guide/` and `ru/guide/` |
| Using and developing clients | `clients/` and `ru/clients/` |
| References and contributing | `reference/` and `ru/reference/` |
| Navigation and theme | `.vitepress/config.ts` and `.vitepress/theme/` |
| Compose and TOML examples for Docker | `public/examples/`. The guides include these files. |
| TOML, Compose and Shell tabs | `.vitepress/config-examples.md` |
| Screenshots | `public/screens/`. Add `-dark` before `.webp` for dark mode. |

English and Russian articles share the same path under their language
prefixes. Both articles include the same example by region name. For public
links, find `#region sharing` and update all formats in that region.

## Check the site

```sh
npm run build
npm run preview
```

The build runs `npm run check` for types, matching translations, OpenAPI
and DBML. VitePress checks internal links. Use `preview` to view the
built site under the same base path. For GitHub Pages, build with
`DOCS_BASE=/shprotify/ npm run build`. The default base is `/`.

::: details VitePress dependencies
For VitePress 1.6.4, `package.json` overrides Vite to 6.4.6 for the security
fixes. When upgrading VitePress, check whether the override and local search
fix in `.vitepress/config.ts` can be removed. Run `npm audit` after
dependency changes.
:::

## Update OpenAPI {#openapi}

After editing routes or schemas, build the server from the repository root:

```sh
cargo build --locked
cd docs
npm run api:export
```

The exporter starts a temporary server on loopback with its own database,
reads its schema and writes `docs/public/openapi.json`. Review the diff
and include it with the code change. To check without rewriting the file,
run `npm run api:export -- --check`. For a binary in a different location,
pass `--binary PATH`.

## Update DBML {#update-dbml}

After adding a SQL migration, run these from `docs/`:

```sh
npm run schema:export
npm run check
```

The script applies the migrations to a fresh SQLite database and
updates `docs/database.dbml`. Include the DBML file with the migration.
The site generates the SVG diagrams at build time.
[How to read the database schema](./database.md)

## Add a guide

1. Start with a task the reader wants to complete. Give the shortest working path first, explain how to check the result, then cover alternatives.
2. Keep the same path under `ru/` and add both titles to the corresponding group in `sections()`. Link the article from a related task.
3. Put common behavior in the user guide and label client-specific steps. Place the TOML fragment next to the instructions it affects. Use example domains and fictional data.

The setting index and color examples use `examples/shprotify.toml` through
`.vitepress/settings.data.ts`. Keep the `# Env:` lines and palette headers when
adding settings. For application translations see
[the translation guide](./translations.md).
