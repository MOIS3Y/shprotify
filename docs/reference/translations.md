# Translating the UI

You can fix a label without editing Rust. For example, to change the Russian
text on the Cancel button, find `common-cancel` in
`crates/web/locales/ru/common.ftl` and edit only the text after `=`.
To [add a language](#new-language), you will also need to register it in the client.

## Find the message

Start with the English file for the screen you want to translate. Edit the
matching file under `ru` to improve Russian. All messages use
[Fluent](https://projectfluent.org/fluent/guide/).

| What you see | Where to look |
| --- | --- |
| Sign-in, profile, password, API keys | `crates/web/locales/en/account.ftl` |
| Navigation, theme, About | `crates/web/locales/en/nav.ftl` |
| Common buttons, status labels and units | `crates/web/locales/en/common.ftl` |
| A specific screen | `crates/web/locales/en/<feature>.ftl` |
| API failures, achievements and annual stories | `errors.ftl`, `achievements.ftl` and `year.ftl` in `crates/i18n/locales/en/` |

The web player also serves public links. The link management screen uses
`shares.ftl`. The yearly archive and its controls use `insights.ftl`. The
individual story captions live in the shared `year.ftl` catalog.

## Editing messages

Keep each identifier on the left of `=` unchanged. The English text can
evolve without renaming the identifier. Keep plain labels on one line.
Translate complete sentences and move variables wherever the language
requires. Preserve variable names, including the dollar sign.

```text
common-days = { $count ->
    [one] { $count } день
    [few] { $count } дня
   *[other] { $count } дней
    }
```

Choose the plural forms your language needs. Mark one default with `*`.
Use standalone messages with variables and selectors. Avoid HTML, references
to other messages, and custom functions. Keep file extensions, product names,
configuration keys and API identifiers intact.

## Check your work

From the repository root, run the catalog tests in the
[development environment](./development.md).

```sh
just check-translations
```

- `Duplicate message` means a key appears twice. Check the shared files too.
- `Missing, extra or mismatched messages` lists keys to compare with English.
  Check the variable names in every branch of the message.
- `Unsupported expression` usually means a reference or function slipped in.

The tests cannot tell whether a sentence sounds natural or a label fits.
Run `just dev` to rebuild the embedded web interface. Switch languages on
the sign-in page or under Account. Check a narrow window, tooltips and
error states as well as the happy path. For Russian, try counts such as
1, 2, 5, 11 and 21.

## Adding a language {#new-language}

1. Copy the English directories under both `crates/i18n/locales` and
   `crates/web/locales` to a new language tag directory, such as `de`.
2. Extend `Language` in `crates/i18n/src/lib.rs` with its tag, matching
   rules and shared resources. Test regional tags and validate the shared
   catalog. If adding German, replace `de-DE` in the unknown-language test
   with a tag that remains unsupported.
3. Register the web resources, lazy catalog and validation in
   `crates/web/src/i18n.rs`. Add the language's own name to the picker
   in `crates/web/src/i18n/browser.rs`.
4. Run `just check-translations` and `just check-web`. Test the browser's
   default language and an explicit choice after a reload.

## Adding a message in code

Use `tr("common-cancel")` for plain labels. For a sentence with values,
use `crate::i18n::msg!("common-days", "count" => days)`. Pass numbers as
numbers for plural selection. Register new files in the resource list.
Keep display strings out of identifiers, routing, request parameters,
component keys and comparisons. A new client can have its own screen
catalogs and reuse the shared domain text.

Server diagnostics can appear in English. Use stable codes and reasons
for translation. Preserve the server's original wording for unknown
achievements and archived stories without sufficient facts. Never translate
a person's name, track title or other user content.
