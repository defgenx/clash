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
   come back. Until the page has shown an analysis, each of its suggestions
   is also a card in the Inbox, on the desktop and the phone, with the same
   actions ([gui.md → Insights](gui.md#insights)).

A run starts from the page (**Analyze now**), from `clash insights run`, or
on its own every `insights.every_days` days (0 = only when asked) while the
GUI runs.

## What the miner reads

Claude Code transcripts (`<claude dir>/projects/*/*.jsonl`) modified inside
the window, line by line. Each agent CLI says which of its files are read and
how to read a line (`Runtime::insight_transcripts`, `Harness::insight_reader`,
[harnesses.md](harnesses.md)). Only Claude Code has both so far, so the other
agent CLIs are not read yet.

Left out, so the digest is about *you*:

- projects whose working directory starts with an `insights.exclude` entry;
- sidechain entries (subagents), tool results, `isMeta` entries, and user
  entries that are not yours (an `origin.kind` other than `human`, headless
  `sdk-*` runs);
- Claude Code's own slash commands (`/clear`, `/model`…). A skill typed with
  arguments (`/clash-pr-review 42 fix the findings`) also counts as a prompt;
- prompts clash wrote — workflow kickoffs, keeper calls and replies, share
  and discussion prompts, team-lead kickoffs (their *Spawn these teammates*
  line), the analyst's own sessions (anything under the insights folder) —
  recognised by their markers and, for sessions whose registry entry is a
  workflow or keeper session, the first prompt;
- messages other agents relayed into a session — agent-team teammates, a
  subagent's hand-back, another local Claude session — recognised by how the
  turn *starts* (`Another Claude session sent a message`, `<teammate-message`,
  `<agent-message`), whether or not Claude Code labelled it `peer`/`isMeta`.
  A prompt that only quotes one stays yours, and so does one Claude Code
  labelled `human` (it never labels a relayed message so): a prompt you
  typed that opens with a pasted teammate message. They are counted in
  `totals.agent_messages`, by named teammate in `totals.agent_senders` (the
  `teammate_id` of the `<teammate-message>` the relayed block opens with — a
  tag quoted inside a subagent's hand-back names nobody), and a session
  that opens with one takes its opener from your first prompt.

Every string in the digest has passed `redact` — labels, examples, short
messages (redacted before they are keyed), commands, skill names and folder
paths: tokens and keys (`ghp_`, `gho_`, `glpat-`, `sk-`, `xox[abp]-`,
`AKIA…`, JWTs, any 32+ character hex/base64 run), e-mail addresses, the
values of secret keys however they are written (`password=x`, `password = x`,
`"api_key" : "x"`, `--token x`), the value after `Bearer` and the
`user:password` after `Basic`, the password in `scheme://user:pass@host`, and
a MySQL client's `-p<password>` / `-p <password>`; the home directory becomes
`~`. `redact` is idempotent, so a digest string never changes when redacted
again (a test pins it over a whole digest). Examples are flattened to one
line, then cut to 300 characters.

The miner keeps no cache: it reads the window afresh (two weeks of heavy use,
about 150 transcripts and 1 GB, take well under a second).

## The digest (`digest.json`)

Pure, in `application::insights`; IO in `infrastructure::insights`.

| Field | What it holds |
|---|---|
| `window` | `{ from, to, days }` (local dates) |
| `totals` | prompts typed, sessions, projects, active days, prompts per hour of day (24) and per weekday (7), `clash_prompts` (prompts clash wrote, left out), `agent_messages` (messages other agents relayed, left out) and `agent_senders` (`{from, count}` per named teammate, top 10) |
| `projects` | top projects by prompts: `{ path, prompts, sessions }` |
| `repeated` | clusters of similar prompts (see below), top 40 |
| `restated` | clusters of prompts that restate a rule or correct the agent ("don't…", "always…", "you forgot…", "I told you…", "again" beside a fault — not "try again"; a question never counts), top 20 |
| `openers` | clusters of prompts that open a session (context pasted at every start), top 15 |
| `short` | frequent short messages (`push`, `commit`, `continue`…) with counts, top 20 |
| `commands` | shell commands agents ran for you, normalised to their first words (`cargo clippy`, `gh pr view`), with counts, days and sessions, top 40. Left out: shell plumbing, the tools agents look around and move files with (`grep`, `sed`, `cat`, `ls`, `rm`…), read-only git (`status`, `diff`, `log`…) and inline scripts (`python3 -c`, a heredoc) |
| `pairs` | `{ first, then, count, sessions }`: one command followed by another ≥ 5 times, top 20 |
| `skills` | `{ name, typed, invoked }`: skills and slash commands typed, and skills agents ran |
| `interrupts` | interrupted turns per project |
| `change_requests` | clusters of workflow change-request notes (`review.md` sections in the window), top 15 — only what you wrote: a note clash composed (an applied review round, a check run's combined apply) and the `### Decisions` section clash appends are left out |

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

The digest is bounded (≈ 60 KB, measured compact, the form `digest.json` is
written in): every list is capped as above.

## A run (`<insights root>/runs/<id>/`)

The **insights root** is `insights/` in clash's platform data directory
(`~/Library/Application Support/clash/insights/` on macOS,
`~/.local/share/clash/insights/` on Linux) — never under a `.claude`
folder, because Claude Code treats every path there as sensitive and
refuses an agent's write even with edits allowed.

`<id>` is a sortable stamp (`20261204-0930`). clash writes:

- `digest.json` — the digest, compact JSON;
- `context.json` — what already exists, so nothing is suggested twice: the
  keepers (name, about, wakes), the installed skills of the analyst's agent
  (`skill_catalog`), the open workflow items (title, project), and every
  earlier suggestion you dismissed or acted on (`key`, `kind`, `title`,
  outcome, reason).

The analyst is a fresh session of `insights.agent` on `insights.model`
(empty = the agent CLI's own default), and it **never asks you anything**:
an automatic run has nobody watching, so it is started without any tool that
could stop for an answer (`application::insights::analyst_flags`, re-applied
on every resume by `Agents::with_insights`):

| Agent CLI | Flags | What it leaves out |
|---|---|---|
| Claude Code | `--permission-mode dontAsk`, `--allowedTools "Read Glob Grep Edit(./runs/**) Skill TodoWrite"`, `--disallowedTools "AskUserQuestion Bash"` | everything not allowed is refused without a prompt — writes outside `runs/`, the shell, questions, subagents, the web. A `Write(…)` rule would match nothing: Claude Code checks file writes against `Edit(…)` rules |
| OMP | `--tools=read,write,edit,grep,glob,todo`, `--approval-mode=write` | `bash`, `eval`, `ask`, `task` and the web tools are not loaded |
| Hermes | `-t file,skills,todo` | the `terminal` and `clarify` toolsets are not loaded |

The skill says the same: decide every judgement call itself, and treat a
refused tool as a reason to work with what it can read, never to ask. Its
working directory is the insights root, not the run folder: Claude Code asks
once whether to trust a new folder — in an interactive session that one
question cannot be skipped — so one stable folder asks once per machine
rather than every run, and `runs/<id>/suggestions.json` is inside it. Its
kickoff is `/clash-insights` as the first line on Claude Code, then the
`[clash insights run]` marker, `Run directory: runs/<id>` (relative to the
working directory) and a `Skill:` line naming the skill for every agent. It
writes one file, `suggestions.json`, and nothing else, with its file tools
only.

The session is registered with `started_by: insights` and named
`Insights · <date>`, so it is never a wild row and its conversation never
feeds a digest. The GUI lists every analyst in the **main workspace** (the
one named `main`, else the first): a session clash started for itself is
part of clash, so the refresh claims any analyst no workspace owns —
automatic runs and `clash insights run` included — and **Analyze now** claims
its own at once (`clashSessionClaims` in `gui/dist/ws-ownership.js`, every
unowned `started_by: insights` row on each refresh). One you move to another
workspace stays there. The analyst must never be hidden from the sidebar: an
automatic run would then be reachable from nowhere but the phone.

A run is **finished** when that file parses, **failed** when its session is
gone without it (after a 20 s grace), when it is still going after
`RUN_MAX_MINUTES` (30) — note *took longer than 30 minutes* — when you end
it (*ended by you*), or when the analyst could not start. A run
belongs to the process that started it (`pid`: the CLI, or the GUI whose
daemon holds the session), because only that process can see its session:
another process leaves it alone while that process lives, and settles it as
failed once it is gone. `clash insights run` waits for its analyst and
settles the run as soon as it exits. Runs are recorded in clash-only
`<insights root>/state.json` (`runs`, `outcomes`, `last_run_at`, `alerted`),
read-modify-written under a lock (`.state.lock`); an unreadable one is set
aside as `state.json.bad`, never overwritten.

**Automatic runs.** While the GUI runs, its session refresh checks every
10 s (off the refresh's own path): it settles running runs against its
daemon — when the daemon did not answer, only the finished and overdue ones —
and, with `insights.enabled`,
starts a run once `insights.every_days` have passed since the last one. Only
one process starts automatic runs (`flock` on `insights/.owner`); a run that
could not be built waits an hour before the next try. **Analyze now** works
whether or not `insights.enabled` is on, and never beside a running run.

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
| workflow | **Start planning** | one click: the item is created in the folder it was drafted for (else the workflow workspace; with none set, you are asked where) and its planning agent starts at once, autonomously — the item opens, and the plan comes back to you at *plan review* |
| skill | **Install skill…** | the `SKILL.md` is shown; installing writes `<agent skills folder>/<name>/SKILL.md` (Hermes: beside clash's `skills/clash/`) — refused when a skill of that name exists anywhere the agent reads, is turned off, or is one of clash's; the same write as the Skills page's *New skill…* (`infrastructure::skill_admin::create`, [gui.md → Skills](gui.md#skills)) |
| instruction | **Add to CLAUDE.md…** | the text is shown with its target (`~/.claude/CLAUDE.md`, or the project's `CLAUDE.md`, the project an existing folder); confirming appends it after a blank line — the file is never rewritten, and text already in it is not added twice |
| clash-feature | **Build it** | one click: a workflow item is created in your checkout of clash's repository and its planning agent starts at once, autonomously; its description is the problem, the proposal, why and what Insights saw. The plan comes back to you at *plan review*, then the item is implemented like any other. The checkout is found by its `origin` among the folders of your sessions and workflow items and the repositories in the workflow workspace (a worktree counts as its main checkout); when none is found you pick the folder, and one whose origin is not clash's is refused |

Every card also has **Dismiss** (optionally with a reason, which the next
run reads) and **Done already**. Both are outcomes; the suggestion is gone
for good. An outcome or run status written by a newer clash still reads
(`unknown`): the suggestion stays hidden, the run settled.

The page's **History** (folded, under the suggestions) is those `runs` and
`decided`: each past analysis with what it found or why it failed, and what
became of each suggestion you decided on (pure `insightsHistory`). The empty
state reads from it (*You have decided on every suggestion so far: 2 acted
on, 1 dismissed*). A failed analysis is a note with **Try again** and **See
what the agent did**, and a red bulb in the header; an analyst held at a
permission prompt reads *waits for your answer*.

**Open session** never starts an analyst: it switches to the workspace that
holds it and attaches to a running run's live session (before it is listed
too, when this process runs it — `running.here`), reopens a finished run's
conversation to discuss it, and is disabled while a terminal elsewhere holds
the run. **End run** (on a running run, after
a confirm) marks it failed *ended by you* — finished instead, if its
`suggestions.json` already parses — and then stops its session: through this
GUI's daemon, the daemon of the process that holds it, or, for a
`clash insights run` in a terminal, by signalling its analyst.

## Usage

The page's second tab — and `clash insights usage` — is figures, not
suggestions: how many sessions, how much time, how many tokens, what they
cost, and where all of it went. clash computes it from the agents' own
records each time it is asked; no agent runs, nothing is written, and it
works whether or not `insights.enabled` is on. It honours `insights.exclude`.
The window is the last N days (1–90, default `insights.days`), or one local
day: midnight to midnight, or to now for today, back to 90 days ago
(`application::usage::day_window`; a future day or an older one is refused).
A day is a report of its own, so every figure follows it.

**What is read.** One method per agent CLI, `Runtime::usage(home, from)`
(`docs/harnesses.md`), returns a `SessionUsage` per session:

| Agent CLI | Source | Cost |
|---|---|---|
| Claude Code | each transcript written in the window, with its `subagents/` transcripts: `message.usage` of every assistant line (one per `message.id`), `api-request-route` / `session-owner` lines for provider and credential, `ai-title` | computed from list prices |
| OMP | each session file and its subagent folder: `message` and `model_usage` lines (`provider`, `model`, `credentialId`, `usage`) ; credential kinds from `agent.db` | the `usage.cost.total` OMP recorded |
| Hermes | the `sessions` table of `state.db` (model, billing provider, token counts) | `actual_cost_usd`, else `estimated_cost_usd` |

**Rules** (pure, `application::usage`):

- **Requests are counted once.** A transcript repeats an answer on several
  lines, and a forked or resumed session copies its parent's: the oldest
  transcript keeps it.
- **Cost is at list prices.** For Claude models: the public API price of the
  model (`application::harness::claude_usage::PRICES`, matched by id prefix),
  cache reads at their own rate, cache writes at 1.25× input (2× for the
  one-hour cache), fast mode at 2×. On a subscription this is what the tokens
  are worth, not what was billed. A model with no known price is counted in
  tokens and listed under `unpriced`.
- **Billing** is `subscription` (the agent was signed in to a plan), `api` (an
  API key) or `unknown` (the record does not say).
- **Working time** is the sum of the gaps of at most five minutes between two
  consecutive lines of a transcript, capped at one hour per clock hour and per
  session. Hermes records none.
- **Project** is the session's folder with `~` for the home; a worktree under
  `<repo>-worktrees/` counts with its repository.
- **Kind of work** comes from clash's registry (`started_by`, `keeper`,
  `workflow`, `team`), then, for a session the registry no longer lists, from
  the name clash saved for it: a name ending in a workflow job is a workflow
  round, and such a session's keeper or team is not known, so it counts as
  yours. A session clash has no record of is *Outside clash*.
- **Workflow item** adds up every round of one item (plan, reviews,
  implementation, explanations), which is what a feature cost. The item is the
  title a workflow session's name starts with, so rounds the registry no
  longer lists still count; an item renamed halfway shows as two rows, and a
  round with a bare job name counts under the item's slug.
- **Workspace** is the GUI workspace that owns the session today, read from the
  GUI's saved state through clash's registry. A session removed from its
  workspace, or one clash did not start, is *No workspace*; the table is left
  out when no counted session is in a workspace.
- Lists are capped (15 projects, models, tools, items and workspaces, 12 jobs, 10 costliest,
  5 longest, 3 cheapest sessions); a table's remainder is one *N more* row.

**Filters** (`Filter`, camelCase, every field a list of keys): `agent`,
`billing`, `provider`, `model`, `project`, `kind`, `workspace`. The keys are
the breakdown rows' `key` (`subscription`/`api`/`unknown`, `claude`, a
`~`-relative project, `you`/`workflow`/`keeper`/`keeper-started`/`team`/
`insights`/`outside`, and `""` for *No workspace*). An empty list keeps every value; values of one dimension add
up (either matches), dimensions narrow each other (all must match).

- `agent`, `project`, `kind` and `workspace` keep or drop **whole sessions**.
- `billing`, `provider` and `model` keep **calls**: a session counts only
  with the calls that match, and only if one does. Its working time and
  prompts then count whole — they are not split by model.
- Copied answers are removed before the filter, so filtering never lets a
  fork's copy of its parent's answers back in.
- **Facets** — every value of every dimension with its tokens and cost — are
  read before the filter, so a dimension filtered to one value still lists
  the others to switch to (at most 30 per dimension, costliest first).

**Over time.** `days` holds every day of the window; `hourly` holds the
window's hours that had a model call or working time, each `{at, time,
sessions, requests, tokens, cost, activeMs}` with `at` its start (epoch
millis) and `time` its local `YYYY-MM-DD HH:00`. The GUI's **Day** range
draws a one-day report's; the CLI prints the last 24 hours with work, or with
`--day` that day's.

**Live** (`application::usage::build_live`, the same pipeline and filter):
the last hour in 60 one-minute columns from the start of the minute 59
minutes ago, the last one the minute in progress. A call counts at its own
time, so a session that started yesterday and works now shows only its
calls of the last hour. `recent` is the last 5 minutes and the *pace* is
`recent` at that rate for an hour (× 12). `sessions` are those with a call in
the hour, latest first (at most 12), each with its latest call's model and
billing. It is read again in full on each poll: the transcripts written in
the last hour are few, and the Claude Code reader skips the others on their
modification time, so a read takes a fraction of a second.

**The view** (`gui/dist/usage-view.js`, one for the desktop's Usage tab and
the phone's Insights tab, model `insights-usage.js`). One toolbar: the time
control **Live · Day · 7 d · 14 d · 30 d · 60 d · 90 d** (`usageRanges`, the
settings' period among them), on **Day** the day's ‹ › arrows (`usageDayStep`:
back to 90 days ago, never past today), and **Refresh**; then the filter panel: per
dimension with two values or more, its label and either its values as pills
(Billing and Agent CLI, at most 4 values) or a menu (`usageFilterBar`; a
chosen value the range lacks stays, to be taken off), and under it one chip
per kept value (`usageFilterChips`) with **Clear filters**. Below it: the tiles, then
*Day by day* (a column opens that day) or *Hour by hour* on a day, per
session, the breakdowns (a row keeps only its value, or lets it go), *When
you work* (not on a day) and the session lists; **Live** has its tiles, the
hour by minute and *Spending now*, read every 5 seconds while it is shown,
one read at a time, none while the page is hidden. A page gives the view a
host (`UsageView.create(host)`); `UsageView.HOST` names what it must give,
and `gui/tests/usage_view.test.js` pins both pages' hosts to it. A host may
also give `sheet` — its bottom sheet: the filters then sit behind one
**Filters** button and its chips, every dimension listed in the sheet — and
`pullToRefresh`, which drops **Refresh**; the phone gives both. Narrower
than 560 px (the `usage` container query in `style.css`), the per-session
spread is a line per figure and the two rhythms stack. The
desktop's is `insightsUsageHost` (the Tauri commands below), the phone's
`usageHost` (`/api/usage`, `docs/remote.md`).

**The report** (`UsageReport`, camelCase): `window {from, to, days}`,
`totals {sessions, prompts, requests, activeDays, activeMs, tokens {input,
output, cacheRead, cacheWrite}, cost, subagentCost, cacheHit}`, `perSession`
(`cost`, `tokens`, `activeMs`, `prompts`, each `{min, median, avg, p90, max}`
over the sessions that called a model), the breakdowns `byAgent`,
`byProvider`, `byBilling`, `byModel`, `byProject`, `byKind`, `byJob`, `byItem`,
`byWorkspace` (rows
`{key, label, sessions, requests, tokens, cost, activeMs, share}`, largest
cost first), `tools [{name, count}]` (an MCP server's tools are one entry),
`days` (every day of the window, `{date, sessions, requests, tokens, cost,
activeMs}`), `hourly` (above), `hours` (24) and `weekdays` (7, Monday first)
in local time, `costliest`, `cheapest`, `longest` (session rows),
`unpriced [{model, tokens}]`, `filter` (the filter it was built with) and
`facets` (`{agent, billing, provider, model, project, kind, workspace}`, each
`[{key, label, tokens, cost}]`).

**The live view** (`LiveUsage`, camelCase): `at`, `minutes [{at, requests,
tokens, cost}]`, `lastHour` and `recent` (`{sessions, requests, tokens,
cost}`), `sessions [{id, agent, name, project, kind, model, billing,
requests, tokens, cost, recentTokens, recentCost, lastAt}]` and `facets`.

### Spending alert

With an amount in Settings → Insights → *Tell me when a day passes*
(`insights.daily_alert`), clash says so once when the day's usage passes it: a
notice in the window, a desktop notification when the window is in the
background and notifications are on, and a notification on every paired phone
that takes them, which opens the usage. It only tells: no session is stopped or
slowed. The amount is counted as in the Usage tab — every agent, at list prices,
a subscription's use included — so on a subscription it is a measure of use, not
a bill. It works with Insights itself off.

`spending_tick` (`gui/src-tauri/src/insights.rs`) adds the day up every five
minutes while the desktop app runs, in the one process that owns
`insights/.owner`. The day and the amount told are kept in `state.json`
(`alerted`), so a restart does not repeat it and a raised amount is told anew.

## CLI

| Command | Does |
|---|---|
| `clash insights digest [--days N] [--json]` | builds the digest and prints it — no agent, nothing written |
| `clash insights run` | builds a run and starts the analyst in this terminal (registered, so the GUI can reopen it) |
| `clash insights list [--json]` | the open suggestions |
| `clash insights usage [--days N \| --day YYYY-MM-DD \| --live] [--json] [--agent …] [--billing …] [--provider …] [--model …] [--project …] [--kind …] [--workspace …]` | the [usage](#usage) figures of the last N days, day by day and hour by hour; `--day` one local day; `--live` the last hour minute by minute instead. Each filter takes keys, comma-separated (`--billing subscription --agent claude,omp`) |
| `clash insights dismiss <kind:key> [--reason …] [--done]` | records an outcome (`dismissed`, or `done` with `--done`) |
| `clash insights end <run-id>` | ends a running run as above |

`clash insights run` spawns the analyst with the environment the daemon gives
every agent: clash's session variables of the parent removed
(`CLASH_KEEPER_ID`, the agent-teams flag), its own `CLASH_SESSION_ID`, and the
status hooks' `--settings` when that file exists (`docs/hooks.md`).

## GUI commands

Every object is camelCase; times are epoch millis or `null`. The backend
emits `insights-changed` when a run starts or settles and after an outcome.

| Command | Returns |
|---|---|
| `insights_status` | `{enabled, agent, running: null\|{runId, sessionId, startedAt, here}, lastRunAt, nextRunAt, lastError, featureRepo, runs, decided}` — `runs` the last 10, each `{runId, status, startedAt, finishedAt, suggestions, note, sessionId}`; `decided` the newest 30 outcomes, each `{id, kind, key, title, outcome, reason, at}`; `lastError` the newest settled run's note when it failed; `featureRepo` clash's `owner/repo` |
| `insights_clash_checkout` | `candidates` (folders) → the first main checkout whose origin is `featureRepo`, among them and the workflow workspace's repositories; `null` when none |
| `insights_list` | `{runId, finishedAt, summary, dropped, suggestions}` — the newest finished run, and every run's open suggestions, each with its `identity` (`kind:key`) and `runId` |
| `insights_usage({days?, day?, filter?})` | the [usage report](#usage) of the last `days` days (default `insights.days`), or of local day `day` (`YYYY-MM-DD`; errors for a future day or one more than 90 days ago), under `filter` (`Filter`, absent fields empty) |
| `insights_usage_live({filter?})` | the [live view](#usage): the last hour, minute by minute |
| `insights_run({cols, rows})` | `{runId, sessionId}` |
| `insights_outcome({identity, outcome, reason?})` | records `dismissed`, `done` or `acted` |
| `insights_install_skill({agent, name, body})` | the `SKILL.md` path |
| `insights_add_instruction({scope, project?, text})` | the `CLAUDE.md` path |
| `insights_end_run({runId})` | `null`; ends a running run (errors when it is not running) |
| `get_insights_settings` | `{enabled, days, everyDays, dailyAlert, exclude, agent, model}` |
| `set_insights_settings({patch: {enabled?, days?, everyDays?, dailyAlert?, exclude?, agent?, model?}})` | the settings as saved; each field optional, an absent one unchanged |

## Settings

| Key | Default | Meaning |
|---|---|---|
| `insights.enabled` | `false` | the feature is on |
| `insights.days` | `14` | days of history the miner reads (3–60) |
| `insights.every_days` | `7` | automatic runs every N days (0–90); `0` = only when asked |
| `insights.daily_alert` | `0` | tell me when a day's usage passes this many US dollars at list prices; `0` = never ([Spending alert](#spending-alert)) |
| `insights.exclude` | `""` | comma-separated path prefixes never read |
| `insights.agent` | `claude` | the agent CLI that runs the analyst |
| `insights.model` | `""` | the model it runs on (`--model`; Hermes `provider:model` → `--provider` + `--model`); empty = the agent CLI's default. Settings offers the agent's own list, and changing the agent clears a model the new one does not offer |

## Code map

| Part | Where |
|---|---|
| miner, clustering, redaction, suggestion parsing, outcomes (pure) | `src/application/insights.rs` |
| clash-written prompts and relayed messages | `clash_origin` (markers) and `agent_sender` in `src/application/insights.rs`; `every_clash_generator_is_recognised` runs every prompt generator through `clash_origin`, so a new generator belongs in it or its prompts count as yours |
| a run's owner | `RunRecord.pid`; `insights_status`'s `running.here` tells the page |
| transcript reading, run folders, state, skill/CLAUDE.md writes | `src/infrastructure/insights.rs` |
| usage: report, cost and time rules (pure, `build_report`) / per-CLI readers / IO | `src/application/usage.rs` / `src/application/harness/{claude_usage,omp_usage,hermes}.rs` / `src/infrastructure/usage.rs`, `Runtime::usage` |
| the analyst skill | `skills/clash-insights/SKILL.md` |
| CLI | `src/main.rs` (`clash insights`) |
| GUI commands | `gui/src-tauri/src/insights.rs` |
| GUI model / page | `gui/dist/insights.js` (tests `gui/tests/insights.test.js`), `gui/dist/insights-usage.js` (tests `gui/tests/insights_usage.test.js`) / `gui/dist/app/insights.js` |
| shared with the phone: the Usage view / a suggestion card | `gui/dist/usage-view.js` / `gui/dist/insight-card.js` (both tested in `gui/tests/usage_view.test.js`) |
