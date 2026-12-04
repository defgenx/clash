# Insights — clash notices what you keep doing

Insights reads how you have worked over the last days, finds what you
repeat, and suggests the thing that would do it for you: a **keeper**, a
**workflow item**, a **skill**, an **instruction** your agents should be
told once, or a **feature clash does not have yet**. It suggests; it never
creates anything without your click.

Off by default (`insights.enabled`). Everything it reads stays on this
machine; the only thing an agent sees is the digest below, in a session
you can open like any other.

## How it works

1. **The miner** (no agent, no tokens) reads your conversations of the last
   `insights.days` days and writes a **digest**: counts, time patterns and a
   few short, redacted examples — never a whole transcript.
2. **The analyst** — an ordinary session running the embedded
   `clash-insights` skill — reads the digest and what you already have
   (your keepers, skills, open workflow items, what clash can do) and writes
   **suggestions**, each with its evidence and a ready-to-use draft.
3. **The Insights page** shows the suggestions. Each one has an action that
   opens the matching editor already filled in; nothing is saved until you
   save it there. Dismissed and done suggestions are remembered and never
   come back.

A run starts from the page (**Analyze now**), from `clash insights run`, or
on its own every `insights.every_days` days (0 = only when asked) while the
GUI runs.

## What the miner reads

Claude Code transcripts (`<claude dir>/projects/*/*.jsonl`) modified inside
the window, line by line. Other agent CLIs are not read yet.

Left out, so the digest is about *you*:

- projects whose working directory starts with an `insights.exclude` entry;
- sidechain entries (subagents), tool results, `isMeta` entries, and user
  entries that are not yours (an `origin.kind` other than `human`, headless
  `sdk-*` runs);
- Claude Code's own slash commands (`/clear`, `/model`…). A skill typed with
  arguments (`/clash-pr-review 42 fix the findings`) also counts as a prompt;
- prompts clash wrote — workflow kickoffs, keeper calls and replies, share
  and discussion prompts, the analyst's own sessions (anything under the
  insights folder) — recognised by their markers and, for sessions whose
  registry entry is a workflow or keeper session, the first prompt.

Everything that reaches the digest passes `redact`: tokens and keys
(`ghp_`, `gho_`, `sk-`, `xox[abp]-`, `AKIA…`, JWTs, any 32+ character
hex/base64 run), e-mail addresses, `password=`/`token=` values; the home
directory becomes `~`. Examples are cut to 300 characters.

The miner keeps no cache: it reads the window afresh (two weeks of heavy use,
about 150 transcripts and 1 GB, take well under a second).

## The digest (`digest.json`)

Pure, in `application::insights`; IO in `infrastructure::insights`.

| Field | What it holds |
|---|---|
| `window` | `{ from, to, days }` (local dates) |
| `totals` | prompts typed, sessions, projects, active days, prompts per hour of day (24) and per weekday (7), and `clash_prompts` (prompts clash wrote, left out) |
| `projects` | top projects by prompts: `{ path, prompts, sessions }` |
| `repeated` | clusters of similar prompts (see below), top 40 |
| `restated` | clusters of prompts that restate a rule or correct the agent ("don't…", "always…", "you forgot…", "I told you…", "again" beside a fault — not "try again"; a question never counts), top 20 |
| `openers` | clusters of prompts that open a session (context pasted at every start), top 15 |
| `short` | frequent short messages (`push`, `commit`, `continue`…) with counts, top 20 |
| `commands` | shell commands agents ran for you, normalised to their first words (`cargo clippy`, `gh pr view`), with counts, days and sessions, top 40. Left out: shell plumbing, the tools agents look around and move files with (`grep`, `sed`, `cat`, `ls`, `rm`…), read-only git (`status`, `diff`, `log`…) and inline scripts (`python3 -c`, a heredoc) |
| `pairs` | `{ first, then, count, sessions }`: one command followed by another ≥ 5 times, top 20 |
| `skills` | `{ name, typed, invoked }`: skills and slash commands typed, and skills agents ran |
| `interrupts` | interrupted turns per project |
| `change_requests` | clusters of workflow change-request notes (`review.md` sections in the window), top 15 |

Every entry has an `id`, `<list>:<rank>` (`repeated:3`, `pairs:1`): the
analyst cites it as evidence.

Each prompt is evidence once, classified in this order: a restated rule, else
a short message (≤ 4 words), else a session's first prompt (an opener), else a
request (`repeated`).

A **cluster** is `{ id, label, count, days, sessions, projects[≤3], first,
last, examples[≤3], hours[24], weekdays[7], routine }`; `label` is its
normalised words, `projects` its top folders (`~` paths). Prompts are
normalised (lower case, stopwords out; URLs, paths, numbers, hashes and
PR/ticket refs become placeholders; the first 30 words) and grouped greedily
by word-set similarity, words compared in a crude stemmed form: Jaccard ≥ 0.6,
or ≥ 0.5 with at least 4 words in common — so `fix ci <pr>` and
`fix review <pr>` stay apart. Kept: `repeated` and `openers` at `count ≥ 3`
on `days ≥ 2`; `change_requests` at `count ≥ 2` on `days ≥ 2`; `restated` at
any count — a rule said once is still one your agents were not told.
`routine` is set when at least 60 % of a cluster's occurrences fall in the
same two-hour band on 3+ distinct days: `{ from_hour, to_hour, weekdays }`.

The digest is bounded (≈ 60 KB): every list is capped as above.

## A run (`<clash data>/insights/runs/<id>/`)

`<id>` is a sortable stamp (`20261204-0930`). clash writes:

- `digest.json` — the digest;
- `context.json` — what already exists, so nothing is suggested twice: the
  keepers (name, about, wakes), the installed skills of the analyst's agent
  (`skill_catalog`), the open workflow items (title, project), and every
  earlier suggestion you dismissed or acted on (`key`, `kind`, `title`,
  outcome, reason);
- the session's working directory is the run folder.

The analyst is a fresh session of `insights.agent` with autonomy `edits`
(it writes a file); its kickoff is `/clash-insights` as the first line on
Claude Code, then the `[clash insights run]` marker, `Run directory: <path>`
and a `Skill:` line naming the skill for every agent. It writes one file, `suggestions.json`, and nothing
else. A run is **finished** when that file parses, **failed** when its
session is gone without it (after a 20 s grace; `clash insights run` waits
for its analyst, so it settles the run as soon as it exits). Runs are recorded
in clash-only `<clash data>/insights/state.json` (`runs`, `outcomes`,
`last_run_at`), read-modify-written under a lock (`.state.lock`); an
unreadable one is set aside as `state.json.bad`, never overwritten. Only one
process starts automatic runs (`flock` on `insights/.owner`).

## Suggestions (`suggestions.json`)

```json
{
  "version": 1,
  "summary": "Two or three sentences on how you work.",
  "suggestions": [
    {
      "key": "nightly-dep-bump",
      "kind": "keeper",
      "title": "A keeper that bumps dependencies on Mondays",
      "why": "You asked for dependency updates 7 times in 2 weeks, always on Monday morning.",
      "evidence": { "signal": "repeated:12", "count": 7, "days": 2, "examples": ["update the deps…"] },
      "saves": "about 15 minutes a week",
      "confidence": "high",
      "keeper": { "name": "", "about": "", "autonomy": "look", "skill": "", "wakes": [ { "on": { "kind": "daily", "at": "09:00", "days": ["mon"] }, "prompt": "", "skill": "" } ] }
    }
  ]
}
```

- `key` — `[a-z0-9-]{1,60}`, stable across runs for the same idea; the
  suggestion's identity is `kind:key`. A suggestion whose identity is in
  `outcomes` is never shown again.
- `kind` and its draft (exactly one, named after the kind):
  - `keeper` → `keeper`: a keeper draft in `keeper.json`'s shape (no `id`),
    checked as the keeper editor would save it; at least one wake, never
    `full` autonomy;
  - `workflow` → `workflow`: `{ title, description, repo_path? }`;
  - `skill` → `skill`: `{ name, description, body }` — `body` is the whole
    `SKILL.md`;
  - `instruction` → `instruction`: `{ text, scope: "user" | "project", project? }`
    — a line your agents should read every time (CLAUDE.md);
  - `clash-feature` → `feature`: `{ title, problem, proposal }`.
- `confidence` — `high` | `medium` | `low`; at most 12 suggestions a run.

clash parses the file leniently (`application::insights::parse_suggestions`):
an entry with an unknown kind, a missing or invalid draft, or an invalid key
is dropped and counted, never fatal; text fields are capped. `~` in a
draft's folder (keeper `cwd`, item `repo_path`, instruction `project`) is
expanded when clash lists the suggestions.

## Acting on a suggestion

| Kind | Action | What happens |
|---|---|---|
| keeper | **Create keeper…** | the keeper editor opens filled in; saving it marks the suggestion done (keepers must be on) |
| workflow | **Create item…** | the new-item dialog opens filled in |
| skill | **Install skill…** | the `SKILL.md` is shown; installing writes `<agent skills folder>/<name>/SKILL.md` (Hermes: beside clash's `skills/clash/`) — refused when a skill of that name exists anywhere the agent reads, or is one of clash's |
| instruction | **Add to CLAUDE.md…** | the text is shown with its target (`~/.claude/CLAUDE.md`, or the project's `CLAUDE.md`, the project an existing folder); confirming appends it after a blank line — the file is never rewritten, and text already in it is not added twice |
| clash-feature | **Propose to clash…** | opens a GitHub issue form on clash's repository, filled in — you submit it; also *Copy* |

Every card also has **Dismiss** (optionally with a reason, which the next
run reads) and **Done already**. Both are outcomes; the suggestion is gone
for good. **Open session** reopens the analyst to discuss a run.

## CLI

| Command | Does |
|---|---|
| `clash insights digest [--days N] [--json]` | builds the digest and prints it — no agent, nothing written |
| `clash insights run` | builds a run and starts the analyst in this terminal (registered, so the GUI can reopen it) |
| `clash insights list [--json]` | the open suggestions |
| `clash insights dismiss <kind:key> [--reason …] [--done]` | records an outcome (`dismissed`, or `done` with `--done`) |

## Settings

| Key | Default | Meaning |
|---|---|---|
| `insights.enabled` | `false` | the feature is on |
| `insights.days` | `14` | days of history the miner reads (3–60) |
| `insights.every_days` | `7` | automatic runs every N days (0–90); `0` = only when asked |
| `insights.exclude` | `""` | comma-separated path prefixes never read |
| `insights.agent` | `claude` | the agent CLI that runs the analyst |

## Code map

| Part | Where |
|---|---|
| miner, clustering, redaction, suggestion parsing, outcomes (pure) | `src/application/insights.rs` |
| transcript reading, run folders, state, skill/CLAUDE.md writes | `src/infrastructure/insights.rs` |
| the analyst skill | `skills/clash-insights/SKILL.md` |
| CLI | `src/main.rs` (`clash insights`) |
| GUI commands | `gui/src-tauri/src/insights.rs` |
| GUI model / page | `gui/dist/insights.js` (tests `gui/tests/insights.test.js`) / *Insights* section of `gui/dist/app.js` |
