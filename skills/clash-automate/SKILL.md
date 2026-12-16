---
name: clash-automate
description: Turn something the human keeps doing into a clash keeper (a long-lived bot session with a charter, woken on a schedule, by a clash signal, a GitHub/tracker/Slack request or a call) or a clash team preset (a lead and one session per role, on Claude Code, OMP or Hermes) — designed with the human, then proposed with `clash keeper propose` / `clash team propose`. A proposal is only a draft: it shows in the clash desktop app, pre-filled in its editor, and nothing exists or runs until the human creates it there. Triggers on "make a keeper", "create a keeper for…", "automate this", "have something watch…", "every morning, do…", "set up a team for…", "a team that reviews…", or when the human asks for a standing job or a recurring routine.
---

# clash-automate — proposing a keeper or a team

clash can keep a job going without anyone at the keyboard. You do not create
that job: you **design it with the human and propose it**. The proposal lands
in their clash desktop app — the inbox, and the KEEPERS or TEAMS section —
opened in the very editor they would have filled in themselves, with your
charter, your reasons and anything clash changed. Nothing exists, nothing is
woken, nothing is spent until they press **Create**.

Never write into clash's folders (`keepers/`, `teams/`, `proposals/`) and
never say a keeper or team exists because you proposed it.

## First: is it a keeper, a team, or neither?

| The human wants… | Propose |
|---|---|
| a job that **comes back** — on a schedule, when CI fails, when an agent hands an item back, when someone asks on GitHub, a tracker or Slack | a **keeper** |
| **several agents at once on one piece of work**, each owning different files, talking to each other (a feature across backend and frontend, a review from three angles, competing debugging hypotheses) | a **team** preset |
| an **existing** team preset to take on this piece of work now | a **team start** (`clash team request`, below) |
| one piece of work with a plan and a review | neither: a clash workflow item |
| the same instructions every time, run by whoever does the work | neither: a skill, or a line in CLAUDE.md |
| something to do once, now | neither: do it |

A keeper costs a session's turns each time it wakes; a team costs about one
session per role plus the lead. Say which you would propose and why before
writing anything, and propose neither when a skill or doing it now is enough.

## Designing a keeper with the human

Ask what you do not know — in one round, with your recommendation for each:

- **What it is for**, in one line of at most 200 characters (`about`).
- **Where it works** (`cwd`): an absolute folder; the repository it acts on, or
  the workspace that holds several.
- **What wakes it** — the fewest wakes that do the job (see the formats below).
- **How freely it works** (`autonomy`): the lowest that does the job. `look`
  reads and reports; `ask` asks before each change; `edits` edits files alone
  and asks before commands; `auto` decides alone with the agent's own checks.
  clash never proposes `full` (no checks at all): it is lowered to `auto`, and
  the human raises it themselves if they mean it.
- **Where its answers go** (`report`): nowhere, `slack:<channel id>`,
  `slack:@me`, or `chat`.
- **What it may do to other sessions**: be called by them (`accepts`), type
  into them (`tell`), start sessions for one job each (`mayStart`,
  `parallelStarts`: how many of them work at once; `startTeam`: a team preset
  every such session runs as, only when each job needs several roles, or `auto`
  for the keeper to choose per job), post pull-request reviews — line comments and a verdict,
  itself and from the sessions it starts (`mayReview`), delete files to free
  disk space — build output, caches, unused worktrees, Docker leftovers named
  in its steps (`mayClean`). Each is off unless the
  job needs it. A job the keeper is meant to finish on its own (review PRs,
  answer threads) needs Auto and the abilities to finish it; one where the
  human acts (release monitoring, triage) runs at Auto too, so it is ready on
  time, and its charter says it drafts and never acts.

### The charter is the keeper

Every call names it, so write it as the keeper's standing orders, in markdown:

1. **Who it is and what it is for** — two lines.
2. **How it does its job** (`job`, the charter's *How I do it*) — four
   headings, in this order:
   - `### When` — what it acts on, concretely (owners, repositories, labels,
     people).
   - `### Skip when` — what it leaves alone and when it stays quiet; leave the
     heading out when nothing is skipped.
   - `### Steps` — numbered, with the exact commands (`gh search prs … --json
     …`) and the shape of its answer: what it did, what is waiting, what it
     skipped and why; times in the human's zone.
   - `### Report` — what counts as a result for this job and when one needs
     the human (`attention`). Every call asks it for a report
     (`outbox/report/<call id>.json`: one result per PR, issue, branch, file,
     message or session it acted on, each `ok`, `attention` or `failed` with a
     one-line summary), which clash shows on the keeper's page, its sidebar
     row and the inbox, so the page reads "reviewed 3 PRs · 1 needs you".
3. **What it already handled is a mark, never a list** — a job that must not
   act twice on one thing (a PR at a commit, a ticket, a CI run) marks it:
   `"$CLASH_BIN" keeper mark <key> <note>` in a step, and a *Skip when* line
   reading the mark (`"$CLASH_BIN" keeper seen <key>`). A key is one word
   (`owner/repo#12`, `run:<id>`); marks last 90 days.
4. **The notebook is for what stays true** — how to do the job better, facts
   about this machine and its people (a `notebook.md` beside the charter that
   it writes itself). Never a log of past calls or a list of handled things;
   a list it must keep there (known flaky tests) gets a bound in the step
   (*the 30 most recent*).
5. **I decide and act** — what it does on its own, without waiting for the
   human: the decisions that are its job (a review keeper approves or requests
   changes, a thread answerer replies and fixes). A keeper whose charter only
   forbids does nothing useful.
6. **I never** — only what it must not do *for this job* (a release monitor
   never deploys or posts; a reviewer never merges), stated plainly. Never a
   blanket "post nothing" on a keeper whose job is to post.

Keep it short enough to read in a minute; a long charter is skimmed.

## Designing a team with the human

- **Two to five roles**, each with a one-line `description`, `instructions`,
  and what it `owns` (globs or prose): two teammates editing one file
  overwrite each other.
- **Where it is used**: `"user"` (every project — the default worth
  proposing, since one preset then serves every repository and a workflow
  round in any of them), or `scope: "project"` with an absolute `project`
  folder for a team that only makes sense in one.
- **Prompts** the lead is started with (`prompts`: `id`, `label`, `text`) —
  one per kind of job the team does.
- **Agents**: the lead runs on the preset's `agent` (`claude`, `omp` or
  `hermes`; empty is Claude Code) with its `model`, and each role on its own
  `agent`, else the lead's — a team may mix them. Name an agent only when the
  human asks for it or has a reason (a cheaper model for a mechanical role).
- Optional per role: `model` (`inherit` = the lead's, on the lead's agent),
  `effort`, `color` (one of red, blue, green, yellow, purple, orange, pink,
  cyan), `tools`; and `gate`: role → a command run when that teammate marks a
  task done (`cargo test`). Claude Code enforces `tools` and
  `disallowedTools`, OMP only `tools`; elsewhere they are asked of the member.

Teams run only while the human has teams on (Settings › Teams).

## Proposing

Write the draft to a file (a temp file, or stdin with `-`) and run the
command. `CLASH_BIN` is the clash that started this session; fall back to
`clash`:

```sh
"${CLASH_BIN:-clash}" keeper propose /tmp/keeper-draft.json
"${CLASH_BIN:-clash}" team propose /tmp/team-draft.json
```

clash checks the draft with the same rules as its editors and answers with
what it changed (`note: …`) or why it refused (`Not proposed: …`, exit 1):
fix the draft and run it again. Proposing again from this session with the
same name **replaces** your earlier proposal, so revise freely. At most 12
proposals wait at once.

Then tell the human, in a line or two: what you proposed, that it waits in
the clash desktop app (inbox, and the KEEPERS or TEAMS section) for them to
review and create, and anything clash noted. Do not repeat the whole draft.

### Asking for a team start

When a preset already exists for the work (`"${CLASH_BIN:-clash}" team list`)
and the human wants that team on it, ask clash to start it — never run
`clash team start` from this session, which would start the lead inside your
own shell:

```sh
"${CLASH_BIN:-clash}" team request review-panel --why "a 2,000-line PR" \
  Review https://github.com/o/r/pull/12 with the clash-pr-review skill.
```

The rest of the line is what the lead is asked; `--cwd` names the folder the
lead works in (default: this one). The request waits in the desktop app —
the inbox and the TEAMS section — where the human opens the start dialog
filled in from it, checks it and starts the team; nothing starts before.
Asking again for the same preset from this session replaces the request.

### Keeper draft

`keeper.json`'s fields plus `charter` and `why`. Put the steps in the
charter and keep each wake's `prompt` to one line saying what happened:

```json
{
  "name": "Review requests",
  "about": "Starts a review session for each PR that asks for my review",
  "cwd": "/Users/me/work",
  "agent": "claude",
  "model": "",
  "autonomy": "auto",
  "wakes": [
    { "on": { "kind": "every", "minutes": 30 }, "prompt": "Run the sweep in your charter." }
  ],
  "report": "",
  "accepts": ["sessions"],
  "tell": "",
  "mayStart": true,
  "parallelStarts": 2,
  "mayReview": true,
  "mayClean": false,
  "propose": false,
  "skill": "",
  "dailyCalls": 0,
  "keepCalls": 0,
  "charter": "# Review requests\n\nI start reviews of pull requests that ask for my own review…",
  "why": "You asked to stop missing review requests; this sweeps them every 30 minutes."
}
```

`agent` is `claude`, `omp` or `hermes`. Each wake is `{ "on": …, "prompt": "…",
"skill": "" }`; `on` is one of:

| `kind` | Fields | Wakes it |
|---|---|---|
| `every` | `minutes` | every N minutes, counted from its last call |
| `daily` | `at` (`HH:MM`), `days` (`mon`…`sun`; empty = every day) | at that time |
| `signal` | `signal`: `handback` · `ci-failing` · `new-threads` · `new-decisions` · `session-errored`; optional `project`, `item` | when clash sees it |
| `github` | `repos` (`owner/repo`), `from` (logins; empty = the human), `every` (minutes between polls, 1–60; 5 when left out) | a `/keeper <id>` comment there |
| `github-notifications` | `reasons` (`review_requested`, `mention`, `assign`…; empty = any), `repos` (empty = any), `every` as for `github` | a new or updated thread in the human's GitHub notifications (read only) |
| `tracker` | `tracker` (`linear` or `jira`), `label`, `every` as for `github` | an issue newly carrying the label |
| `slack` | `channels`, `from`, `every` (minutes), `apps` (`github`, `linear`, `jira`) | it checks Slack with its own tools: what those apps sent the human (read only, never answered), and messages for it in `channels` |
| `hook` | `event` (`stop` · `tool-failed` · `permission` · `session-end` · `session-start`), `cwd`, `tool` | a Claude Code event in another session |
| `webhook` | — | a signed request to clash's remote server; only while the human has turned on `keepers.webhooks`, and the sender must be set up to call it. Prefer a polled kind above: `github-notifications` and a `slack` wake with `apps` hear review requests, mentions and assignments with nothing installed |

A wake's `skill` (or the keeper's `skill`, for calls) runs that skill with the
prompt as its request.

### Team draft

`team.json`'s fields plus `why` (the `id` comes from the name):

```json
{
  "name": "PR review",
  "about": "Three reviewers read a large PR from three angles",
  "scope": "project",
  "project": "/Users/me/work/app",
  "agent": "",
  "model": "",
  "roles": [
    { "name": "security", "description": "Looks for security holes", "instructions": "Read the diff for…", "owns": [], "color": "red" },
    { "name": "tests", "description": "Checks the tests prove the change", "instructions": "…", "owns": [], "color": "green", "agent": "omp" }
  ],
  "prompts": [{ "id": "review", "label": "Review a PR", "text": "Review <PR URL>: each teammate takes one angle…" }],
  "gate": {},
  "localOnly": true,
  "why": "Your large PRs get one-angle reviews; this splits them."
}
```

## Agent CLI

This copy is rendered for {{harness}}. The commands are ordinary shell
commands and work the same on every agent CLI clash runs.
