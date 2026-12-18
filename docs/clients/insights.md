# Insights and localization

Report [listening events](./collections.md) in UTC. Ask for the listener's
calendar using an IANA timezone. In this example Bash variables come from
[first requests](./overview.md).

```sh
curl -fsSG -H "Authorization: Bearer $ACCESS_TOKEN" \
  --data-urlencode 'timezone=Asia/Chita' \
  --data-urlencode 'period=year' "$API/me/insights"
```

`week` and `month` cover the last 7 and 30 calendar days including today. Use `year` with an optional year number or `all` for all history. Read `days` for the calendar and `archived_years` for saved editions.

## Open a year

```sh
curl -fsS -X POST -H "Authorization: Bearer $ACCESS_TOKEN" \
  "$API/me/insights/years/2025?timezone=Asia%2FChita"
```

Use a year with listening history. Opening a completed year can save an
immutable edition, so request it on user action. A response with
`preview: true` is provisional. Honor the returned `timezone` and dates when
displaying a saved year.

## Render cards

Select a message by `kind` and insert values from `facts`. For
`most_played_track`, format the play count with the language's plural rules.
Keep artist and track names intact. Preserve the order of `cards` and use
`tracks` for the final playlist. Skip audio when a referenced recording is
unavailable.

For unknown cards show the supplied text or skip the card. Keep application
labels in the client. Shprotify uses
[Fluent catalogs](../reference/translations.md)
and English fallback. Apply the same approach to
[errors](../reference/errors.md).
