# Teams — Claude Code agent teams, defined, started and watched from clash

A Claude Code **agent team** is one session (the *lead*) that spawns other
full Claude Code instances (*teammates*), hands them tasks from a shared task
list and exchanges messages with them. Claude Code forms the team at runtime;
what you can write ahead of time is the **roles** — subagent definitions in
`.claude/agents/*.md` — and the prompt that starts the team. clash manages
exactly that, starts the lead with teams switched on for that session only,
and shows the running team. It never writes Claude Code's team, task or inbox
files.

Claude Code only. Agent teams are experimental in Claude Code
(`CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS`); every teammate is a full session, so
a team costs several times a single session — keep teams small (3–5) and give
each teammate its own files.

## Team presets

A preset is clash's: `<clash data>/teams/<id>/team.json`.

| Field | Meaning |
|---|---|
| `id` | `[a-z0-9-]{1,40}`; role files are named `<id>-<role>` |
| `name`, `about` | shown in clash |
| `scope` | `project` (`<project>/.claude/agents/`) or `user` (`~/.claude/agents/`, every project) |
| `project` | the repository, for `project` scope; the default working directory of a start |
| `roles[]` | `{ name, description, model, effort, tools, disallowedTools, color, owns, instructions }` — `owns` is the files the role may edit (prose or globs), `instructions` the markdown body |
| `prompts[]` | `{ id, label, text }` — what the lead is asked; clash appends the spawn line naming every role |
| `gate` | optional: `{ role → command }` run (`sh -c`, in the teammate's working directory) when that teammate completes a task; a failing command keeps the task open and sends the tail of its output back |
| `localOnly` | project scope: list the role files in the repository's `info/exclude` so they never land in a commit (*Installing roles*) |

A preset is validated on save (ids, a model alias or id, `effort` one of
`low|medium|high|xhigh|max`, `color` one of Claude Code's eight, at most 10
roles and 20 prompts); a failed save names every field at fault.

Templates: **Feature crew** (implementers by area + a reviewer), **Debug
squad** (investigators testing competing hypotheses), **Review panel**
(correctness, security and performance, tests: its lead runs the
`clash-pr-review` skill with them as its reviewers, picks the depth —
deep at 300 changed lines or 10 files, a `!` title, a risky area, or when it
cannot tell — passes until one finds nothing new, and posts the review itself
with its verdict, APPROVE or REQUEST CHANGES). Templates are `user` scope,
so one preset serves every repository — a workflow round in any of them — and
their `owns` are words, not paths: in a round, the lead turns them into paths
from the plan, and assigns the files itself for an editing role that names
none (the kickoff says `owns: none named — assign its files from the plan`).
**Adopt** turns role files that already exist
in a project's `.claude/agents/` into a draft preset — the id from the files'
common name prefix, `owns` from a `## Your files` list in the body — and
notes what it changed: a file without a `name` and `description` skipped,
fields a teammate ignores dropped, a file that installing will rename. The
original files are not clash's writes, so the first install of an adopted
preset reads them as edited and asks before replacing them.

## Installing roles

Each role renders to `<scope dir>/.claude/agents/<id>-<role>.md`:
frontmatter `name: <id>-<role>`, `description` (always ending "Use only when
the <team> team's spawn prompt names this agent type", so no session picks it
for ad-hoc delegation), `model`, `effort`, `tools`, `disallowedTools`,
`color`; the body is the role's instructions plus its `owns` list under
`## Your files`.

Only these fields are written because only they reach a teammate: a teammate
ignores `skills` and has no per-role permission mode.

A manifest (`teams/<id>/installed.json`: path → hash of what clash wrote)
decides updates: a file still equal to clash's last write is replaced; a file
edited since asks (keep / overwrite); a removed role's file is deleted only if
unedited. Uninstall follows the same rule. A project-scope preset is also
installed into every working directory it starts in (a worktree has its own
`.claude/agents/`), keeping edits; the manifest records each directory, and
later installs and uninstalls follow the ones whose project still exists.
The install state shown is `not-installed`, `installed`, `outdated` (clash
would write something else) or `edited`.

**Keeping role files out of commits.** A directory's role files are excluded
when the preset is `localOnly`, or when the directory is a workflow round's
(`prepare_round`, recorded as `local` in the manifest so later installs keep
it excluded while clash's files are there; the preset's own project still
follows `localOnly`). clash asks git where the exclude file is
(`git rev-parse --show-prefix --git-path info/exclude`) and writes one block
per preset — `# clash team <id>` … `# end clash team <id>` — of patterns
anchored at the repository's top level (`/apps/web/.claude/agents/<id>-<role>.md`
for a project in a subfolder). A repository's worktrees share that file, so
the block is the union of every excluded directory's patterns, and it also
hides an untracked role file at the same path in the repository's other
checkouts. Rewriting a block removes only lines clash writes (anchored
`.claude/agents/<id>-*.md` patterns); anything else found inside it is
kept.

## Starting a team

**Start team** (preset, prompt, working directory — the preset's project by
default; offered only while `teams.enabled` is on) installs the roles into
that directory, then launches a fresh Claude Code session named
"<preset name> team" through `Agents`
with, like every Claude Code session clash starts while teams are on,
`CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1` in its environment and
`--teammate-mode in-process` — teammates live inside the lead's terminal
(↑/↓ pick a teammate, Enter opens it, Esc interrupts, `x` stops it, Ctrl+T
shows the tasks). On top of that, for the lead only:

- `CLAUDE_CODE_ENABLE_TODO_TOOLS=1` in its environment — the shared task list
  needs the Task tools;
- when the preset has a gate, one `--settings` file clash composes
  (`teams/<id>/settings.json`, rebuilt at every launch) from its own hooks
  registration plus the `TaskCompleted` gate — one file, because a second
  `--settings` would make the daemon skip clash's hooks and the session would
  lose its status;
- the prompt, followed by `Spawn these teammates, with exactly these names:`
  and one line per role (`- "core" using the <id>-core agent type`).

The gate runs as `clash team gate <id>`, a `TaskCompleted` hook reading the
hook's JSON on stdin: it finds the teammate's command, runs it, and exits 2
with the failure so Claude Code keeps the task open.

The registry entry carries `team: <id>`, and every relaunch re-applies the
env, the flag, the Task tools and a rebuilt gate (the `workflow: true`
precedent); a preset since removed relaunches without its gate. A lead never
gets `CLAUDE_CODE_SUBAGENT_MODEL_FORCE` — it would override every role's
model — so teams are never started through the workflow model pinning.
Teams are never switched on for workflow, keeper or Insights sessions, nor
for a session a keeper starts without naming a team (with teams on, every
named subagent becomes a teammate).

`clash team start` and `clash insights run` spawn their agent the way the
daemon does (`daemon::session::agent_command`): the parent's
`CLASH_KEEPER_ID` and `CLASH_SESSION_ID` are replaced by the new session's
own, the agent-teams variable is dropped unless the launch sets it (a lead
does; the analyst never), and the status hooks' `--settings` is added when
that file exists.

## Watching a team

Read-only, from Claude Code's own files:

- `~/.claude/teams/<team>/config.json` (read by the session refresh only
  while `teams.enabled` is on or a registered session is a lead) — the team
  whose `leadSessionId` is
  the lead's conversation id (or one of its lineage ids: a resume re-keys the
  team); `members[]` (`name`, `agentType`, `model`, `color`, `isActive`,
  `joinedAt`, …). The folder is deleted when the lead exits cleanly; a folder
  left behind means the lead died.
- `inboxes/<agent>.json` — messages `{ from, text, timestamp, read, summary }`;
  protocol messages (JSON in `text`: idle, task assigned/completed, shutdown,
  plan approval) are shown as events, not text.
- `~/.claude/tasks/<team>/<id>.json` — `{ id, subject, owner, status,
  blocks, blockedBy }`.
- Each teammate's own transcript,
  `~/.claude/projects/<project>/<leadSessionId>/subagents/agent-*.jsonl`,
  found by its `.meta.json` (`teamName`, `name`). Claude Code no longer
  writes `isActive`, so when a member has none, its state comes from there:
  the transcript's last run (`application::activity::parse_agent_runs` →
  `teams::mate_activity`) is *working* while its turn is open and the lead
  runs, else idle, and `doing` says its current step (a command by the
  description the agent gave it) or its last answer. The same transcript
  gives the member its `task` (the `.meta.json` `description` the lead
  spawned it with), `steps` (its tool calls over every run read) and `run`
  (its latest run, the last 12 steps, the prompt without its
  `<teammate-message>` wrapper).
- The messages an **in-process** team sends each other: such a team writes
  no inbox files, and Claude Code hands every message to its receiver as a
  `<teammate-message teammate_id=… color=… summary=…>` block in the
  receiver's transcript — the teammates' own and the lead's
  (`projects/<project>/<leadSessionId>.jsonl`). `teams::heard_messages`
  reads them from each transcript's last 2 MB (cached until the file
  changes); protocol bodies become events like an inbox's (an idle with no
  summary says its `result`). A message both an inbox and a transcript hold
  is listed once.

A team is matched to a session through `leadSessionId` against the
session's whole lineage. Members a resume ended are marked `terminated` by
Claude Code: they are left out of the teammates and counted as *gone*
("2 teammates from an earlier run are gone; ask the lead to spawn new
ones" — the lead may otherwise message them). Every session row carries
`team` (its preset) and `teammates` (the live ones of a running lead, else
0).

The GUI lists running teams and presets in the sidebar's **TEAMS** section
(a sidebar view, present only while teams are on — `docs/gui.md` → *Teams*),
shows a **Team** card in the lead's Inspector and a team tab — one sentence
saying where the team stands (`teamHeadline`), each teammate with what it is
on (`teammateNow`: its task in progress, its next one and what blocks it,
what it finished, or that it waits for you — `needsYou[].from` names who
asks) and, a click away, its card (`teammateCard`: what it was last asked,
its latest steps with the current one marked, its answer), the
tasks (left out for a team that keeps no task list and whose teammates
carry their assignments) and the message timeline, and **Stop team…** (a stash, through the
guard) — polled every 2 s while visible (every 15 s for
the other running leads, which feeds the section and the inbox); a lead's
session row carries a teammate count. In the TUI, `t` on a session
(Sessions or its detail) opens the **Team** view — teammates, tasks and the
latest 30 messages, refreshed with the session list while open; `a` there
attaches to the lead.

## Guards

Teammates do not survive their lead: kill, stash, reload, quit, update and
resume all end them, and a resumed lead does not get them back. Before a
reload, stash, kill or take-over of a lead with live teammates, clash asks
("Its 3 teammates stop and do not come back.") — the TUI on `R`, `s` and
`d`, the GUI through `team_guard`; after a resume the team view says the
earlier teammates are gone. The GUI asks the same before the bulk and
workflow stops — *Stash all*, a workflow item's *Stop agent* and *Stop and
move to…* — naming each lead's teammates; nothing stops until you confirm.

## With the rest of clash

- **Inbox** — a lead waiting on you (a teammate's plan to approve, a
  shutdown to confirm, the whole team idle with tasks open — `needsYou` of
  the live view) is an attention row, like any session that needs you.
- **Keepers** — a keeper allowed to start sessions may start a *team* while
  `teams.enabled` is on: a `start/*.json` request names a preset
  (`"team": "<id>"`); its optional `prompt` replaces the preset's first
  prompt, and a team start runs no `skill`. It takes one of the keeper's
  `parallelStarts` slots like any start, is registered `started_by: keeper:<id>`, and the lead's
  prompt opens with `[started by keeper <name>]`. The keeper's autonomy maps
  to the lead's permission flag; its model does not apply. Each call lists
  the presets that exist (id, what it is for, roles) and tells the keeper to
  start one only when its charter or the call asks for a team, never on its
  own initiative. A charter line asking for a team for a kind of job holds
  for every such job, not only the first. Asked without a name, it picks the
  preset whose roles fit. A keeper's `startTeam` (the editor's *start them
  as* pick) makes one preset its default for every job it starts; `auto`
  lets the keeper choose per job, alone or as a team, and say why in its
  report (`auto` is reserved, never a preset id).
  So *hand this failing build to the debug squad*, in a call or as a charter
  line, is how a CI keeper gets one (`docs/keepers.md` → *Sessions and
  keepers*).
- **Workflows** — an implement round may run *as a team* on an item that
  opts in (`meta.team: <preset id>`, ⚙ Settings), while `teams.enabled` is
  on and the item runs on Claude Code; otherwise the round runs solo. The
  executor is the lead: its kickoff carries a `Team:` field naming each
  teammate, its agent type and what it owns, and the `clash-workflow` skill
  splits the work by `owns`, keeps the item files, git and the hand-off
  itself, and shuts the team down before handing back. The roles share the
  item's worktree, and their role files never go into the round's commits.
  The lead keeps the workflow lead model (`--model`) and never the subagent
  pin. A preset deleted since runs the round solo — the kickoff says so, the
  item carries `teamMissing`, and its ⚙ Settings offer *Run solo* or another
  preset ([workflows.md](workflows.md) → *Implement rounds as a team*). Two
  honest limits: a relaunched round continues without its teammates, and the
  round costs several times a solo one. clash *offers* a team when a plan is
  approved or waves are started and one pays — two or more waves in the round,
  or an item spanning two or more repositories (*clash offers a team where one
  pays* there). A **code review or verdict** may run
  as a review team too, picked per round in its composer (*Who reviews?*):
  only presets whose roles are all read-only are offered, and a deep round
  defaults to the review panel ([workflows.md](workflows.md) → *Code reviews
  as a team*). Plan, drift and explain rounds never run as teams.

## Settings

| Key | Default | Meaning |
|---|---|---|
| `teams.enabled` | `false` | Settings → Claude Code → *Agent teams (experimental)*. On: every Claude Code session clash starts runs with `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1` in its environment and `--teammate-mode in-process`, and the team presets, *Start team* and the integrations above appear. Off: none of it. |

clash only sets the variable on the sessions it starts; it never edits
Claude Code's settings files, so `claude` run outside clash is unaffected.
Workflow, keeper and Insights sessions never get it — with teams on, every
named subagent of a fan-out becomes a full teammate. `--teammate-mode
in-process` keeps teammates inside clash's terminal instead of tmux or
iTerm2 panes.

Claude Code reads the variable from its settings files too, and a
`settings.json` `env` entry wins over the environment. The row therefore
says when the variable is already set there (`~/.claude/settings.json`, a
project's `.claude/settings*.json`) and what that means: set to `0`, clash's
`1` has no effect; set to `1`, teams are on in every session, workflow ones
included.

## CLI

| Command | Does |
|---|---|
| `clash team list [--json]` | presets, their scope and install state |
| `clash team install <id> [--keep \| --overwrite]` / `uninstall <id>` | renders / removes the role files (manifest rules above); an install that meets an edited file writes nothing and lists it unless told which |
| `clash team adopt <dir>` | saves a preset adopted from `<dir>/.claude/agents/*.md` (refuses an id that exists) |
| `clash team propose <draft.json \| ->` | proposes a preset (`team.json`'s fields + `why`) for you to review and create in the desktop app — the `clash-automate` skill's way in ([keepers.md → Proposed by a session](keepers.md#proposed-by-a-session)) |
| `clash team request <id> <text…> [--cwd <dir>] [--why <line>]` | from a session: asks you to start the preset's team, its lead asked `<text>` — a proposal you start from the desktop app ([keepers.md → Proposed by a session](keepers.md#proposed-by-a-session)) |
| `clash team start <id> [--prompt <prompt-id>] [--cwd <dir>]` | starts the lead in this terminal with teams on |

`clash team gate <id>` is the hidden `TaskCompleted` hook command above.

## GUI commands

Tauri commands (`gui/src-tauri/src/teams.rs`); arguments and fields are
camelCase.

| Command | Answers |
|---|---|
| `teams_settings()` | `{ enabled, detected: [{ where, value, meaning }] }` — settings files that set the variable |
| `set_teams_enabled({ enabled })` | — |
| `team_presets()` | every preset (fields above) plus `install` |
| `team_templates()` | the three template presets |
| `team_preset_save({ preset })` | the saved preset, or the validation errors |
| `team_preset_delete({ id })` / `team_uninstall({ id })` | `{ needsDecision, edited, written, removed, kept }` |
| `team_adopt({ project })` | `{ preset, notes }` — a draft, not saved |
| `team_install({ id, overwriteEdited? })` | the same report; absent `overwriteEdited` writes nothing when a file was edited and answers `needsDecision` |
| `team_start({ id, promptId?, text?, cwd?, cols, rows })` | `{ sessionId }`; `text` replaces the prompt's text |
| `team_live({ sessionId })` | `null`, or `{ team: { name, leadSessionId, createdAt, preset }, members: [{ name, agentType, model, color, lead, isActive, joinedAt, backendType, doing, activeAt, task, steps, run }], tasks: [{ id, subject, description, activeForm, owner, status, blocks, blockedBy }], messages: [{ from, to, at, text, summary, read, event, color }], needsYou: [{ kind, text }], orphaned, gone }` |
| `team_guard({ sessionId })` | `{ activeTeammates }` |

`set_workflow_item_settings` takes `team` (a preset id, `""` to clear).

## Code map

| Part | Where |
|---|---|
| preset model, role rendering, spawn line, settings composition, runtime-file parsing, guard decisions (pure) | `src/application/teams.rs` |
| preset store, install/manifest, runtime-file reads, gate, launch flags | `src/infrastructure/teams.rs`, `src/infrastructure/agent.rs` (`session`, `team_lead`) |
| session `team` / `teammates` | `src/application/session_list.rs` |
| keeper team starts | `src/application/keeper_bus.rs`, `src/infrastructure/keeper_driver.rs` |
| CLI | `src/main.rs` (`clash team`) |
| TUI view and guards | `src/adapters/views/team_detail.rs`, `src/adapters/input.rs`, `src/application/reducer.rs` |
| GUI commands | `gui/src-tauri/src/teams.rs`; workflow rounds in `gui/src-tauri/src/workflows.rs` |
| GUI model / pages | `gui/dist/teams.js` (tests `gui/tests/teams.test.js`) / *Teams* section of `gui/dist/app.js` |
