# Teams — a lead and one session per role, on any agent, run by clash

A clash **team** is one session (the *lead*) plus one session per **role**
(the *members*). Each member is an ordinary clash session on its own agent
CLI: Claude Code, OMP or Hermes, mixed freely within one team. The task
board and the messages between members belong to clash. Members read and
write them with `clash team …` from their shell, and clash delivers what is
due to each member at its prompt. No agent's own team feature is used, so
every agent supported by clash can take part. The differences between
agents are behind one interface, `Harness`, covered in
*Agents, models and tools* and [harnesses.md](harnesses.md).

Every member is a full session, so a team costs several times a single
session. Keep teams small (3–5 roles) and give each role its own files.
Teams are off by default (`teams.enabled`, *Settings*).

## Team presets

A preset is clash's: `<clash data>/teams/<id>/team.json`.

| Field | Meaning |
|---|---|
| `id` | `[a-z0-9-]{1,40}` |
| `name`, `about` | shown in clash |
| `agent`, `model` | the lead's agent (`claude` \| `omp` \| `hermes`; empty = Claude Code) and model (empty = that agent's default) |
| `scope` | where exported role files go (*Exporting roles to Claude Code*): `project` or `user` |
| `project` | the repository; the default working directory of a start |
| `roles[]` | `{ name, description, agent, model, effort, tools, disallowedTools, color, owns, instructions }`. `agent` empty = the lead's. `owns` lists the files the role may edit (prose or globs). `instructions` is the markdown body of its brief. |
| `prompts[]` | `{ id, label, text }`: what the lead is asked. clash adds the team brief after it. |
| `gate` | optional: `{ role → command }`, run when that role marks a task done (*The gate*) |
| `localOnly` | project scope: exported role files are kept out of commits |

A preset is validated when it is saved:

- ids are checked;
- a role's `agent` must be one of the three;
- the model must suit the agent that runs it (Claude Code: an alias or an id; `inherit` on any role);
- `effort` is one of `low|medium|high|xhigh|max`;
- `color` is one of eight;
- a role may not be named `team-lead`;
- a preset has at most 10 roles and 20 prompts.

A failed save names every field at fault.

Templates:

- **Feature crew**: implementers by area plus a reviewer.
- **Debug squad**: investigators who test competing hypotheses.
- **Review panel**: correctness, security and performance, and tests. Its lead runs the `clash-pr-review` skill with them as its reviewers and picks the depth: deep at 300 changed lines or 10 files, a `!` title, a risky area, or when it cannot tell. It runs passes until one finds nothing new, then posts the review itself with its verdict, APPROVE or REQUEST CHANGES.

Templates are `user` scope and their `owns` are words, not paths. In a
workflow round, the lead turns them into paths from the plan. For an
editing role that names no files, the lead assigns them (its brief says
`owns: none named — assign its files from the plan`).

**Adopt** turns Claude Code subagent files that already exist in a
project's `.claude/agents/` into a draft preset:

- the id comes from the files' common name prefix;
- `owns` comes from a `## Your files` list in the body;
- the draft notes what it changed: a file without a `name` and `description` is skipped, fields a role ignores are dropped, and a file that exporting will rename is named.

## How a team runs

A run is `<clash data>/team-runs/<lead session id>/run.json` (pure model
`application::team_run`, store and driver `infrastructure::team_runs`). It
holds:

- the members, as they were when the run started: a later edit of the preset changes the next run, never this one;
- the task board: `{ id, subject, detail, owner, status, blockedBy, result }`, at most 200 tasks;
- the messages: the last 400 delivered ones are kept, and undelivered ones are kept until delivered.

Every edit is made under the run's lock.

**Starting.** A start creates the run, then launches only the lead: a fresh
session on the preset's agent with its model, named "<preset name> team" and
registered `team: <id>`. The lead's first input is the prompt followed by
the **team brief** (`teams::lead_brief`). The brief lists each teammate
with its agent, model, description and files, then gives the commands:

```
"${CLASH_BIN:-clash}" team task add "<subject>" --to <name> --detail "<what, where and why>" [--after <id>,…]
"${CLASH_BIN:-clash}" team send <name|all|you> "<text>"
"${CLASH_BIN:-clash}" team board
"${CLASH_BIN:-clash}" team task done <id> --result "<text>"
```

The brief also says that reports arrive as prompts starting with
`[clash team <id> ·`, and asks the lead to hand the work out, keep members'
files apart and wait for their reports.

**Members start lazily.** A role has no session until its first message is
due: a task given to it with nothing blocking it, or a message to it or to
`all`. clash then starts it, named "<preset name> team · <role>" and
registered `started_by: team:<lead id>`. Its first prompt is its brief
(`teams::member_prompt`: who it is, what it owns, its instructions, the
commands, and "never commit, push or change git history unless your task
says so"), followed by the messages that started it. A start that fails is
withdrawn — the session killed, in case it ran anyway, and unregistered — and
tried again 30 s later. A lead that fails to start is withdrawn the same way,
and its run with it, so no team is left without a lead. A role that is never
given work never costs anything.

**Delivery.** After each session refresh, and after the follow-up queue and
the keepers have made their deliveries, the driver hands each member its
undelivered messages as one prompt. Each message is headed
`[clash team <id> · a task|a message|a finished task|a note from <sender>]`.
Delivery follows the prompt queue's rules: only while the member is surely
idle at its prompt (`prompt_queue::is_ready`), never while it is
`Prompting`, never ahead of a follow-up you queued, and always as a
bracketed paste plus one CR. A run is driven by the clash whose daemon holds
the lead. Members start there, and no other clash can type into them, so no
lock between instances is needed.

**What clash says on its own.**

- When a task's owner and blockers allow it, the owner gets "Task #N is yours" with how to start and finish it.
- When a member finishes a task, the lead gets "<role> finished task #N" with its result, and every task that was waiting on it goes to its owner.
- When a member ends a turn with a task still in progress, the lead gets a note ("… stopped with #N still in progress — ask it where it stands").

**Who may do what.** Any member may add a task, assign one or message
anyone. A task with an owner may be started or finished only by its owner
or the lead, and a task with no owner becomes the property of whoever
starts or finishes it. `send you` reaches you. You read those messages in
the team tab, and the latest unanswered ones are the team's *needs you*.
You message members from the team tab (*Message…*, *Answer…*).

**Identity.** `clash team` finds the run and the member name from
`CLASH_SESSION_ID`, which clash gives every agent session it starts. A
shell outside a team is refused ("This session is in no clash team").

**Relaunching.** A member's launch flags (model, effort, tool limits and a
keeper's autonomy) are re-applied on every relaunch (`team_runs::relaunch_args`
from `Agents::relaunch_with`), because a resume keeps none of them. A member
whose session is gone is resumed when its next message is due, at most once
every 30 s. A relaunched lead keeps its team: the run is keyed by the lead's
session id.

**Stopping.** When the lead stops (a stash, a reload, a quit), clash stops
the members it runs and marks the run `stopped`. A stopped run comes back
with its lead: the next time the lead runs, the run is driven again and a
member resumes when it has work. A run whose lead stopped and that has seen
no activity for 30 days is removed (checked at most once an hour).

## Agents, models and tools

Each agent's `application::harness::Harness` implementation gives its
label, which models it accepts, and how a role's effort and tool limits
become its flags (`harness::member_args`). A new agent needs nothing here:
see [harnesses.md](harnesses.md).

| | Claude Code | OMP | Hermes |
|---|---|---|---|
| model | `--model` | `--model` | `--model` (`provider:model` adds `--provider`) |
| effort | `--effort` | `--thinking=` | `--reasoning` |
| `tools` | `--tools`, enforced | `--tools=`, enforced | stated in the brief |
| `disallowedTools` | `--disallowedTools`, enforced | stated in the brief | stated in the brief |

A limit the agent cannot enforce is written into the member's brief ("Use
only these tools: …", "Never use: …"). The editor says which of the role's
limits are only asked for.

### Read-only roles

The built-in presets' read-only roles (the Review panel's reviewers, the
other presets' explorers and reviewers) get `tools: Read, Grep, Glob, Bash`.
They need the shell to read a diff, a PR or a test run, and a shell can also
write. So they also get `disallowedTools` for the commands that commit, move
a branch or post (`teams::READ_ONLY_DENIES`: `git commit`/`push`/`add`/
`reset`/`checkout`…, `gh pr review`/`comment`/`merge`/`edit`…, `gh issue`
writes, `gh api` with a writing method or a GraphQL mutation). Claude Code
enforces the list; OMP and Hermes are told it in the brief.

This stops the obvious, not everything: a shell can still write a file
(`sed -i`, a redirect), and the brief is what forbids that. A preset made
from a template before this list existed keeps its own roles — add the
entries in the editor, or recreate it from the template.

A role's model `inherit` means *same as the lead*. It resolves to the lead's
model when the role runs on the lead's agent, and to the role's agent's own
default otherwise (`team_run::set_lead_model`), so no member is launched
with `--model inherit`.

Before a start, every agent the preset names must be installed; otherwise
the start is refused with the missing binary ("the reviewer role runs on
OMP, which was not found").

## The gate

A preset's `gate` maps a role to a command. `clash team task done <id>` runs
the command of the task owner's role before it accepts the task:

- it runs `sh -c`, in the run's working directory, with no stdin;
- it is bounded by `GATE_TIMEOUT_SECS` (15 minutes);
- it runs outside the run's lock.

On failure the task stays open, and the command exits 2 with
`Task "<subject>" stays open: \`<command>\` exited N.` and the last 60 lines
of output. The member's brief says a failure is its to fix before it tries
again.

## Starting a team

A team is started in four ways:

- **Start team…** in the GUI: a preset, a prompt that can be edited before it is sent, and a folder (the preset's project by default). Offered only while teams are on.
- `clash team start <id>` from a terminal: it starts the lead in the running clash's daemon and attaches to it. Without a running clash it refuses and points to `clash team request`.
- A keeper start request, or a workflow round (*With the rest of clash*).
- From the phone, with `remote.actions` (`/api/teams/{id}/start`).

A session may ask for one with `clash team request <id> <text…>`. That files
a start proposal, which the desktop's start dialog answers.

Members share the run's working directory. A workflow round's members
therefore work in the item's worktree.

## Watching a team

The GUI lists running teams and presets in the sidebar's **TEAMS** section
(a sidebar view, present only while teams are on; `docs/gui.md` → *Teams*).
The lead's Inspector has a **Team** card, and each running team has a tab:

- a headline (`teamHeadline`);
- each member with its agent and model and what it is on (`teammateNow`): *not started* until its first message, *working*, *at its prompt*, *waiting for your approval* (a warning), its task in progress, or "wrote to you: …";
- an *Open <role>'s session* button per started member;
- the task board and the message timeline;
- **Message…** (to one member or all) and **Answer…** on a question;
- **Stop team…** (a stash, through the guard).

The tab is polled every 2 s while visible, and every 15 s for the other
running leads, which feeds the section and the inbox. It is also refreshed
when the driver changes a run (the `teams-changed` event). A lead's session
row carries the count of its running members. A member's session is listed
in its lead's workspace.

In the TUI, `t` on a session (Sessions or its detail), whether lead or
member, opens the **Team** view: members, tasks and the latest 30 messages,
refreshed with the session list while open. `a` there attaches to the lead.

## Guards

A team's members are tied to its lead:

- A **stash or reload** of the lead pauses them. clash asks first: "Its 3 teammates stop with it and resume when the team has work again."
- A **kill or take-over** of the lead ends them, and a removed lead's members never resume. clash asks: "… stop and do not come back."

The TUI asks on `R`, `s` and `d`, and the GUI through `team_guard`. The GUI
also asks before the bulk and workflow stops (*Stash all*, closing a
workspace, killing several sessions, a workflow item's *Stop agent* and
*Stop and move to…*), naming each lead's members. Nothing stops until you
confirm.

## With the rest of clash

- **Inbox.** A team waiting on you is an attention row, like any session that needs you. This covers a member's question to you (`needsYou`, kind `question`) and a member waiting for an approval.
- **Keepers.** A keeper allowed to start sessions may start a team while teams are on:
  - A `start/*.json` request names a preset (`"team": "<id>"`). Its optional `prompt` replaces the preset's first prompt, and a team start runs no `skill`.
  - The team takes one of the keeper's `parallelStarts` slots, is registered `started_by: keeper:<id>`, and the lead's prompt opens with `[started by keeper <name>]`.
  - The lead runs on the preset's agent, whatever the keeper's own.
  - Every member gets the keeper's capped autonomy as its agent's flags (`keeper_bus::team_start_flags`), and its review allow rules on Claude Code when the keeper has `mayReview`.
  - Whether a keeper may name a team at all is decided only by its `startTeam` (`docs/keepers.md` → *Sessions and keepers*).
- **Workflows.**
  - An implement round runs as a team on an item that opts in (`meta.team: <preset id>`, ⚙ Settings) while teams are on, on any agent.
  - The round's agent is the lead. It keeps the workflow's lead model and its subagent pin (the run records an empty lead model, so `inherit` roles take their agent's default).
  - Its kickoff carries a `Team:` field holding the team brief. The `clash-workflow` skill hands the work out with `clash team task add`, waits for the `[clash team` reports, and keeps the item files, git and the hand-off itself.
  - A preset deleted since runs the round solo: the kickoff says `Team: none — …`, and the item carries `teamMissing` ([workflows.md](workflows.md) → *Implement rounds as a team*).
  - A **code review or verdict** may run as a review team, picked per round in its composer (*Who reviews?*). Only presets whose roles are all read-only are offered ([workflows.md](workflows.md) → *Code reviews as a team*).
  - Plan, drift and explain rounds never run as teams.

## Exporting roles to Claude Code

A team never needs role files. A preset's roles may still be exported as
Claude Code subagent definitions, so that they can also be used outside a
team (*Export roles to Claude Code*, `clash team install`).

Each role renders to `<scope dir>/.claude/agents/<id>-<role>.md`:

- the frontmatter has `name: <id>-<role>`, `description`, `model`, `effort`, `tools`, `disallowedTools` and `color`;
- the `description` always ends "Use only when the <team> team's spawn prompt names this agent type", so no session picks the file for ad-hoc delegation;
- the body is the role's instructions plus its `owns` list under `## Your files`.

A manifest (`teams/<id>/installed.json`: path → hash of what clash wrote)
decides updates:

- a file still equal to clash's last write is replaced;
- a file edited since asks (keep / overwrite);
- a removed role's file is deleted only if unedited.

Removing the export follows the same rule. The state shown is the export's:
nothing (never exported), *Exported to Claude Code*, *Export out of date*
or *Export edited outside clash*.

A `localOnly` preset's exported files are listed in the repository's
`info/exclude`, so they never land in a commit. clash writes one block per
preset (`# clash team <id>` … `# end clash team <id>`) of patterns anchored
at the repository's top level. Rewriting a block removes only the lines
clash writes.

## Claude Code's own agent teams

clash never starts a Claude Code agent team: it sets neither
`CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS` nor `--teammate-mode` (a source test
in `agent.rs` pins it). A session that leads such a team anyway (the
variable set in your environment or Claude Code's settings, or a session
started outside clash) is shown read-only from Claude Code's own files:

- `~/.claude/teams/<team>/config.json`, matched by `leadSessionId` against the session's lineage;
- the inboxes;
- `~/.claude/tasks/<team>/`;
- each teammate's transcript under the lead's `subagents/`;
- the `<teammate-message>` blocks in transcripts.

Its members are counted on the lead's row and its guards say they do not
come back. This read-only view is used only when the session is in no clash
run.

## Settings

| Key | Default | Meaning |
|---|---|---|
| `teams.enabled` | `false` | *Settings → Teams → Use teams*. On: presets, *Start team*, and the keeper and workflow integrations above. Off: no team starts, and running ones get no deliveries. |

## CLI

| Command | Does |
|---|---|
| `clash team list [--json]` | presets, their scope and export state |
| `clash team install <id> [--keep \| --overwrite]` / `uninstall <id>` | exports / removes the preset's roles as Claude Code subagent files (manifest rules above); an export that meets an edited file writes nothing and lists it unless told which to do |
| `clash team adopt <dir>` | saves a preset adopted from `<dir>/.claude/agents/*.md` (refuses an id that exists) |
| `clash team propose <draft.json \| ->` | proposes a preset (`team.json`'s fields + `why`) for you to review and create in the desktop app ([keepers.md → Proposed by a session](keepers.md#proposed-by-a-session)) |
| `clash team request <id> <text…> [--cwd <dir>] [--why <line>]` | from a session: asks you to start the preset's team with its lead asked `<text>`; a proposal you start from the desktop app |
| `clash team start <id> [--prompt <prompt-id>] [--cwd <dir>]` | starts the team in the running clash and attaches to its lead |
| `clash team board` | members only: the members, tasks and results |
| `clash team send <name\|all\|you> <text…>` | members only: a message |
| `clash team task add <subject> [--to <name>] [--detail <text>] [--after <id>,…]` | members only: a task, handed out once the tasks it waits on are done |
| `clash team task assign <id> <name>` / `task start <id>` | members only: give a task / begin one |
| `clash team task done <id> [--result <text>]` | members only: runs the gate, then closes the task (exit 2 when the gate fails) |

## GUI commands

Tauri commands (`gui/src-tauri/src/teams.rs`); arguments and fields are
camelCase.

| Command | Answers |
|---|---|
| `teams_settings()` | `{ enabled }` |
| `set_teams_enabled({ enabled })` | — |
| `team_presets()` | every preset (fields above) plus `install` (the export state: `not-installed` \| `installed` \| `outdated` \| `edited`) |
| `team_templates()` | the three template presets |
| `team_preset_save({ preset })` | the saved preset, or the validation errors |
| `team_preset_delete({ id })` / `team_uninstall({ id })` | `{ needsDecision, edited, written, removed, kept }` |
| `team_adopt({ project })` | `{ preset, notes }`: a draft, not saved |
| `team_install({ id, overwriteEdited? })` | the same report; without `overwriteEdited`, nothing is written when a file was edited and the answer is `needsDecision` |
| `team_start({ id, promptId?, text?, cwd?, cols, rows })` | `{ sessionId }` (the lead); `text` replaces the prompt's text |
| `team_live({ sessionId })` | `null`, or `{ team: { name, leadSessionId, createdAt, preset }, members: [{ name, sessionId, agent, agentType, model, color, lead, isActive, joinedAt, backendType, doing, task, … }], tasks, messages: [{ from, to, at, text, summary, read, event, color }], needsYou: [{ kind, text, from }], orphaned, gone }`; `backendType` is `"clash"` for a clash run |
| `team_send({ sessionId, to, text })` | a message from you to a member or `all` |
| `team_guard({ sessionId })` | `{ activeTeammates, resumes }`: `resumes` is true for a clash run, whose members a stash or reload only pauses |

The `teams-changed` event fires when the driver started a member, delivered
a message or changed a run. `set_workflow_item_settings` takes `team` (a
preset id, `""` to clear).

## Code map

| Part | Where |
|---|---|
| preset model, briefs, export rendering, guard wording, native-team parsing (pure) | `src/application/teams.rs` |
| per-agent flags and limits (`Harness`) | `src/application/harness/` |
| a run: members, board, messages, delivery, team view (pure) | `src/application/team_run.rs` |
| run store, driver (`TeamDriver::tick` over `KeeperHost`), gate, prune | `src/infrastructure/team_runs.rs` |
| preset store, export/manifest, start checks, native-team reads | `src/infrastructure/teams.rs` |
| session `team` / `teammates` / `team_resumes` | `src/application/session_list.rs` |
| keeper team starts | `src/application/keeper_bus.rs` (`teams_text`, `team_start_flags`), `src/infrastructure/keeper_driver.rs` |
| `clash team request` | `proposals::start_draft` (a `start` proposal) |
| review teams: only all-read-only presets | `teams::review_team_problem` |
| Claude Code's own teams, read-only | `teams::live` (`src/infrastructure/teams.rs`), the fallback of `team_live` and the TUI `t` view; `no_launcher_turns_on_claude_codes_agent_teams` in `src/infrastructure/agent.rs` |
| CLI | `src/main.rs` (`clash team`) |
| TUI driver, view and guards | `src/infrastructure/app.rs`, `src/adapters/views/team_detail.rs`, `src/adapters/input.rs`, `src/application/reducer.rs` |
| GUI driver and commands | `gui/src-tauri/src/keepers.rs` (tick), `gui/src-tauri/src/teams.rs`; workflow rounds in `gui/src-tauri/src/workflows.rs` |
| GUI model / pages | `gui/dist/teams.js` (tests `gui/tests/teams.test.js`; the sidebar's rows `teamSidebarModel`, a `SIDEBAR_VIEWS` entry `hidden` while teams are off) / `gui/dist/app/teams.js` |
