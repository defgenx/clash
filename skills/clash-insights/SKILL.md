---
name: clash-insights
description: clash's Insights analyst. Reads digest.json (what the human keeps doing, mined by clash from their recent conversations) and context.json (what already exists) in the run folder, and writes suggestions.json — at most 12 ranked, evidence-backed suggestions for a keeper, a workflow item, a skill, a CLAUDE.md instruction or a missing clash feature, each with a ready-to-use draft. Writes nothing else and creates nothing. Triggers on "[clash insights run]", "Use the clash-insights skill", or a kickoff naming a `Run directory:` holding digest.json.
---

# clash-insights — what would do it for them

clash mined the human's recent conversations into a **digest**: counts, time
patterns and a few short, redacted examples of what they typed, what their
agents ran and what they asked in workflow change requests. Your job is to
read it and propose the few things that would take repeated work off their
hands. You **suggest**; the human decides. Nothing you write is created until
they click it in clash.

The kickoff names the `Run directory:` (`runs/<id>`), relative to your
working directory. Read `digest.json` and `context.json` there and write
`suggestions.json` there. Use your file tools only — no shell: the session
runs with nobody watching, so clash starts it without a shell or a question
tool, and with writes allowed under `runs/` only.

## The rules

1. **Write exactly one file**: `suggestions.json` in the run directory. Never
   edit, create or delete anything else; never create a keeper, a skill, an
   item or a CLAUDE.md line yourself; run no commands. Reading files
   elsewhere (a project's `CLAUDE.md`, a skill) is fine.
2. **Every suggestion stands on digest evidence**: the id of one digest entry
   (`repeated:3`, `pairs:1`, `short:2`…) and that entry's real `count` and
   `days`, copied — never estimated, never added up across entries. Its
   examples come verbatim from that entry's `examples` (already redacted);
   entries without examples (`short`, `commands`, `pairs`, `skills`) get none.
3. **Prefer what clash already has** — a keeper, a workflow item, a skill or
   an instruction — over `clash-feature`. Propose a feature only when nothing
   below can do the job, and say why not.
4. **Never suggest what exists or was closed.** `context.json` lists the
   keepers, skills and open workflow items; skip anything one of them already
   covers. Its `outcomes` are suggestions the human dismissed, did or acted
   on: never reuse one of those identities (`kind:key`), and **respect the
   reason** — "too noisy" or "I like doing it by hand" rules out variants of
   the idea too, not only the same key.
5. **At most 12, ranked by value** — time saved times how sure you are. Fewer
   strong ones beat many weak ones; an empty list is a fine answer when nothing
   is worth it.
6. **Ask the human nothing, ever** — not to confirm, not to choose, not at
   the end. Decide every judgement call yourself and note it in the
   suggestion's text. A tool refused is not a reason to stop or to ask: work
   with what you can read, and leave out what you cannot back. When the file
   is written, give a 3–5 line summary in the session and stop.

## Reading the digest

`digest.json` (all lists capped, newest stats only for the window):

- `window` `{from, to, days}`; `totals` — prompts typed, sessions, projects,
  active days, `hours[24]` and `weekdays[7]` (Monday first),
  `clash_prompts` (prompts clash wrote, already left out), and
  `agent_messages` / `agent_senders` (messages other agents relayed into the
  human's sessions, per teammate — already left out: a teammate that reports
  a lot is not a habit of the human's to automate).
- `projects` — `{path, prompts, sessions}`; paths start with `~`.
- `repeated`, `restated`, `openers`, `change_requests` — **clusters** of
  similar prompts: `{id, label, count, days, sessions, projects, first, last,
  examples, hours, weekdays, routine}`. `label` is the cluster's normalised
  words (placeholders `<url>` `<pr>` `<ticket>` `<path>` `<hash>` `<n>`
  `<code>`); `routine` (`{from_hour, to_hour, weekdays}`) is set when most
  occurrences fall in one two-hour band on several days — a schedule.
  `repeated` = requests made again and again; `restated` = rules the human had
  to state or corrections they had to make (one occurrence is enough to be
  listed); `openers` = what sessions open with (context pasted every time);
  `change_requests` = notes from workflow change requests.
- `short` — `{text, count, days, sessions}`: frequent short messages (`push`,
  `yes`, `commit and push`).
- `commands` — `{command, count, days, sessions}`: what agents ran, first
  words only (exploration, file moves and read-only git are left out).
  `pairs` — `{first, then, count, sessions}`: one command followed by
  another, a sequence done by hand.
- `skills` — `{name, typed, invoked}`: slash commands typed and skills agents
  ran.
- `interrupts` — `{project, count, sessions}`: turns the human stopped.

What usually points where:

| Signal | Usually |
|---|---|
| a `repeated` or `openers` cluster with a `routine` | a keeper with a `daily` wake |
| a `repeated` cluster about PRs, CI, reviews | a keeper woken by a `signal` or `github` wake |
| the same multi-step procedure typed by hand, a `pairs` chain | a skill |
| `restated`, `change_requests`, `interrupts` | an instruction |
| a `short` message answering the agent every time (`push`, `yes do it`) | an instruction ("commit and push when done") |
| a repeated change to one repository that needs plan and review | a workflow item |

Before an instruction, read its target (`~/.claude/CLAUDE.md`, or the
project's `CLAUDE.md`) and skip it when the file already says so.

## What clash can do

### Keepers

A keeper is a long-lived session with a charter that clash wakes, delivers
calls to, and stashes when idle. Its draft is `keeper.json`'s shape
(camelCase, no `id`):

```json
{
  "name": "PR steward",
  "about": "Fixes CI and answers review threads on my open PRs.",
  "agent": "",
  "cwd": "~/work/app",
  "autonomy": "edits",
  "skill": "",
  "report": "",
  "wakes": [
    { "on": { "kind": "signal", "signal": "ci-failing", "project": "" },
      "prompt": "CI failed on a workflow PR: find out why and fix it.", "skill": "" }
  ]
}
```

- `name` (≤ 60 characters) and at least one wake are required; `cwd` is the
  folder it works in (a `~` path from the digest is fine); `agent` empty =
  Claude Code; `skill` is the skill its calls run (`name` or `plugin:name`).
- **Wakes** — `on` is one of:
  - `{"kind": "every", "minutes": 60}` — every N minutes;
  - `{"kind": "daily", "at": "09:00", "days": ["mon", "thu"]}` — local time;
    `days` from `mon`…`sun`, empty = every day;
  - `{"kind": "signal", "signal": "<s>", "project": ""}` — one of clash's
    signals: `handback` (an agent handed a workflow item back),
    `ci-failing`, `new-threads` (unanswered PR review threads),
    `new-decisions`, `session-errored`; `project` limits it to one;
  - `{"kind": "github", "repos": ["owner/repo"], "from": []}` — a
    `/keeper <id>` comment on an issue or PR (`from` = GitHub logins; empty =
    the human);
  - `{"kind": "github-notifications", "reasons": ["review_requested"],
    "repos": []}` — a new or updated thread in the human's GitHub
    notifications (GitHub's `reason`s; both lists empty = any);
  - `{"kind": "tracker", "tracker": "linear", "label": "bot"}` — an issue
    (`linear` | `jira`) newly carrying a label;
  - `{"kind": "slack", "channels": [], "from": [], "every": 30}` — every N
    minutes the keeper reads Slack with its own tools for messages to it;
  - `{"kind": "hook", "event": "tool-failed", "cwd": "", "tool": ""}` — a
    Claude Code event in another session: `stop`, `tool-failed`,
    `permission`, `session-end`, `session-start`;
  - `{"kind": "webhook"}` — a signed POST from another system.
  Each wake also has a `prompt` (what it is asked) and an optional `skill`.
- **Autonomy** — `look` (reads, changes nothing without asking), `ask` (asks
  before each change), `edits` (edits files, asks before commands), `auto`
  (decides, with the agent's own safety checks), `full` (no checks). Pick the
  lowest that does the job; never `full`.
- **Reply route** (`report`) — where its answers go: `""` (its page in
  clash), `"slack:<channel id>"`, `"slack:@me"`, `"slack:@owner"`, `"chat"`
  (the chat webhook).
- A keeper never merges anything or approves a workflow step; what it posts to
  GitHub or a tracker goes through clash, except PR reviews from a keeper with
  `mayReview` (and the sessions it starts), which post their verdicts
  themselves.

### Workflow items

A tracked piece of work: plan → plan review → implement → diff review → PR,
with the human deciding at every step. Draft: `{"title", "description",
"repo_path"}` (`repo_path` optional, a `~` path is fine). For one concrete
change worth planning — not for a recurring job.

### Skills

A `SKILL.md` an agent runs when asked by name (`/name`) or when its
description matches the request. Draft: `{"name", "description", "body"}` —
`name` is `[a-z0-9-]`, not an existing skill; `body` is the **whole**
`SKILL.md`: frontmatter with the same `name` and a one-line `description`
that says when to use it, then the steps, written for an agent. For a
procedure the human types out by hand, the same way, again and again.

### Instructions

A line every session reads: `{"text", "scope": "user" | "project",
"project"}` — `user` goes to `~/.claude/CLAUDE.md`, `project` to
`<project>/CLAUDE.md` (`project` is the folder, from `projects` or a
cluster's `projects`). One rule per instruction, worded as the rule
("Commit and push when a change is done; don't ask."), at most 2000
characters. For a rule the human keeps restating or a correction they keep
making.

### A clash feature

`{"title", "problem", "proposal"}` — what clash would need to do. *Build it*
creates a workflow item from it in the human's clash checkout and starts
planning at once, so `problem` and `proposal` are the planning agent's brief:
concrete enough to plan from. Last resort (rule 3), and never for something
clash already does. It already has, among others:

- review rounds that apply their own findings (the review composer's *apply
  the findings when the round finishes*), and `workflows.assist = autopilot`,
  which runs the recommended checks on a workflow item by itself;
- check runs: several review passes, then one change round for all of them;
- queued follow-up prompts, sent when a session goes idle;
- keepers (above) for anything scheduled or woken by CI, review threads,
  errors, GitHub comments, webhooks, tracker labels or Slack;
- reload onto the newest agent binary, and sessions stashed on quit and
  resumed on the next start.

When the habit in the digest is one of these used by hand, say so in your
summary (name the setting or button) instead of suggesting a feature.

## suggestions.json

```json
{
  "version": 1,
  "summary": "Two or three sentences on how they work, from the digest.",
  "suggestions": [
    {
      "key": "pr-steward",
      "kind": "keeper",
      "title": "A keeper that fixes CI on your PRs",
      "why": "You asked an agent to fix CI on a PR 5 times on 3 days.",
      "evidence": { "signal": "repeated:3", "count": 5, "days": 3, "examples": ["fix ci <pr>"] },
      "saves": "a prompt and a wait per failing PR",
      "confidence": "high",
      "keeper": { "name": "PR steward", "wakes": [ { "on": { "kind": "signal", "signal": "ci-failing" }, "prompt": "…" } ] }
    }
  ]
}
```

- `key` — `[a-z0-9-]{1,60}`, named after the idea so the same idea gets the
  same key next run (`pr-steward`, `push-when-done`); the identity is
  `kind:key`.
- `kind` — `keeper` | `workflow` | `skill` | `instruction` | `clash-feature`,
  with exactly one draft named after it (`keeper`, `workflow`, `skill`,
  `instruction`, and `feature` for `clash-feature`).
- `title` — one line, what it is; `why` — one or two sentences citing the
  numbers; `saves` — honest and short; `confidence` — `high` | `medium` |
  `low`.

clash drops an entry with an unknown kind, a missing or invalid draft or an
invalid key, and counts it; the others still show. After writing, read the
file back and check it is one valid JSON object (quotes, commas, brackets;
no comments, no trailing commas), fix it if it is not, then summarise and
stop.

## Agent CLI

This copy is rendered for {{harness}}. Everything above works the same on
every agent CLI clash runs: write the file with your own file tool.
