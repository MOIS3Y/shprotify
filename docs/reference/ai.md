# AI-assisted development

> I built Shprotify as a solo developer and used GPT models and Codex
> extensively along the way. They helped me think through the architecture,
> write code, investigate bugs and prepare the documentation. Without that
> help, I doubt I could have built the server, player and developer tools
> on my own in a reasonable amount of time.
>
> If you work with AI too, use whichever tools suit you. What matters to me
> is that you understand your solution, have tested it and can explain why
> it works during review.

## Give the agent a specific task

Describe what happens now, what you expect and what must stay the same.
Give the agent a way to reproduce the problem. For a playback queue bug,
you might start with this request.

```text
Queue three tracks. Start the first and make the second file unavailable
in a test library. Check what happens when the player advances.
The player should report the problem and keep its controls responsive.
Preserve listening history and the order of the remaining tracks.
```

Agree on the scope. If the agent spots a separate issue in another module,
record it for later. Discuss architectural changes, new dependencies and
breaking changes to the API, configuration or database before proceeding.

## Instructions for your agent

Copy this block into your local instructions or include it with a task.
Paths are relative to the repository root.

```text
Read docs/reference/architecture.md and docs/reference/development.md.
Study similar code and tests. Follow the module's patterns and style.
Limit changes to the task. Preserve other people's edits. Avoid unrelated
formatting and refactoring.

Maintain compatibility with existing clients, settings and data.
Leave released migrations intact. If a breaking change is necessary,
explain the impact and wait for agreement.

For UI work, reuse existing components, theme colors and translations.
Document contracts and subtle constraints next to the code.
Update both documentation languages when behavior changes.

Add a test for new behavior or a regression test for the bug. Exercise
the affected workflow with test data. Do not weaken checks to make the build pass.
Review the final diff and new files. Keep local instructions, logs and
temporary files out of commits. Report the checks you ran, their results
and anything that still needs testing.
```

## Keep agent files local

Each contributor can use their own instructions. Keep `AGENTS.md`, agent
settings, chat transcripts, reports and temporary scripts out of commits.
The shared `.gitignore` does not exclude them automatically.

To ignore these files in your clone, add the entries you need to
`.git/info/exclude`.

```text
AGENTS.md
CLAUDE.md
.agents/
.claude/
.codex/
```

Exclusions have no effect on files already in the index. Before committing,
review `git status --short` and `git diff --cached`. Check for tokens,
personal settings and user data.

## What to include in a pull request {#pull-request}

If AI contributed substantially, **mention it in the PR description**
and briefly describe its role. Examples include implementing a feature,
writing tests or translating an article. Naming the model is optional.
You can keep your conversations private.

Read the entire diff yourself, run the [project checks](./development.md#checks)
and describe the results. For UI changes, try the affected view on narrow
and wide screens in both themes and languages. For documentation changes,
[build the site](./documentation.md) and try the commands in edited examples.

Here is how you might report a player fix with some testing still pending.

```md
- AI assistance. An agent suggested the fix and wrote a track transition test.
- Verified personally. I ran just check, just test and just check-web.
  In Firefox, player controls still work after skipping a missing file.
- Still to check. Playback on a phone.
```
