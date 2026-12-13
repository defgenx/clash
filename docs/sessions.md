# Sessions

How clash finds agent sessions, tells you what each one is doing, and starts
new ones. Everything here applies to both frontends; the GUI's session UI is in
[gui.md](gui.md#sessions) and the TUI's keys in [tui.md](tui.md#sessions).

- [Status detection](#status-detection)
- [Session sources](#session-sources)
- [Wild sessions](#wild-sessions)
- [OMP sessions](#omp-sessions)
- [Hermes sessions](#hermes-sessions)
- [Session presets](#session-presets)

## Status detection

At every launch, clash (re)writes its lifecycle hooks to `~/.clash/hooks/`
(plus the OMP status extension) for instant status detection. clash passes that
hook file to every session it spawns (`claude --settings …`), so it registers
nothing in your own settings files — see [hooks.md](hooks.md).

clash detects session status through three layers (in priority order):

1. **Hooks** — Claude Code lifecycle events (`PermissionRequest`, `Stop`,
   `SessionStart`, etc.) write instant status updates.
2. **Daemon PTY** — screen content analysis pattern-matches the terminal for
   prompts, approval dialogs and thinking indicators.
3. **JSONL baseline** — conversation log heuristics (last entry type, stop
   reasons, timing).

The daemon's reading (`detect_claude_status` in
`src/infrastructure/daemon/session.rs`) takes a numbered dialog first, then
the agent's **input box**: a rule, then the `❯` line, with no turn running.
At the box a session is waiting, whatever its status line redraws. OMP's
clock ticks every second, and output alone would otherwise read as work. The
rule may carry a label: OMP's counters and clock, or Hermes's session title.
A turn is running when one of these is on screen:

- a spinner line above the box (`✳ Processing…`, OMP's `⎋ Working…`);
- a braille spinner frame on or under the box (OMP's footer `⠙ 0s`,
  Hermes's `── ⠏ Working… ──` rule).

While Hermes works, its box line reads `☤ ❯ type to redirect this turn`. The
box clash would find above it is the echoed prompt, which that spinner rules
out. Past the box, silence decides: output in the last 2 s reads as running.

| Icon | Status | Meaning |
|------|--------|---------|
| `◆◇` | Prompting | Claude needs tool approval — blinking diamond |
| `◉` | Waiting | Awaiting your next prompt |
| `◐` | Background | At its prompt, with shells, background tasks or teammates still running ([below](#background)) |
| `◌◎◉` | Thinking | Reasoning / generating — pulsing circle |
| `⠋⠙⠹…` | Running | Executing tools — braille spinner |
| `○◔◑◕●` | Starting | Session just spawned — filling circle |
| `✗` | Errored | Session crashed shortly after starting |
| `○` | Stashed | Exited or inactive |
| `✓` | Done | A subagent that finished |

Sessions are grouped by status into Active / Done / Fail / External sections.

### Background

Claude Code goes back to its prompt while work it started keeps running: a
shell sent to the background, a background subagent or monitor, teammates
still working for a team lead. clash reads that work from the bottom of the
session's screen, where Claude Code itself lists it: the footer's `2 shells`
or `1 background task`, and each team-panel row showing a timer rather than
`idle`. Such a session reads **BACKGROUND**, not WAITING, and hovering the
status says what still runs (`At its prompt; 1 shell, 2 teammates still
running`). The agent picks up the results by itself when they arrive.

Underneath it is still `Waiting`: a queued follow-up is delivered, and keepers
judge it by its transcript as before. The parsing is
`background_on_screen` in `src/infrastructure/daemon/session.rs`, carried as
`Session.background`; the wording is `background_words` (TUI) and
`backgroundWords` (`gui/dist/status-info.js`). OMP and Hermes show no such
footer, so their sessions never read BACKGROUND.

### Usage limits

An agent whose provider refuses its turn for a usage limit stops at its
prompt, and nothing moves until the limit resets. clash reads that from the
session's transcript (`application::usage_limit::latest`, carried as
`Session.limit`: the message and, when the provider says, the reset time):

- **Claude Code**: the answer it writes instead of a reply, flagged
  `apiError: "usage_limit_reached"` (or `error: "rate_limit"`), whose text is
  the line the terminal shows (*You've hit your 5-hour limit · resets 9pm*),
  with `resetsAt`; and the *Usage limit reached · set to continue
  automatically* notice it writes while it waits.
- **OMP**: an assistant message that ended in an error the provider gave for
  a limit — HTTP 429 or 402, or an error saying *rate limit*, *usage limit*,
  *quota*, *insufficient credits* or *too many requests*.
- **Hermes** keeps its sessions in a database with no such record, so its
  limits are not detected.

The limit holds until something answers after it, or its reset time passes
(`usageLimit` in `gui/dist/status-info.js`). Meanwhile the inbox lists the
session under *Needs you now* (*stopped on its usage limit — …*), keepers'
included, and a workflow round or a keeper stopped by one offers to go on with
another agent CLI: `docs/workflows.md` → *Usage limits*, `docs/keepers.md` →
*Agent and model*.

## Session sources

Each row in the sessions list may carry a single-character prefix indicating
where its underlying Claude process lives:

| Prefix | Source | Meaning |
|--------|--------|---------|
| (none) | Daemon | clash spawned and manages the PTY — attach inline with `a` (TUI) or a click (GUI) |
| `⊞ ` | External | clash spawned the process in another pane/tab/window via `o`/`O` (TUI) |
| `🌿 ` | Wild | A `claude` process started outside clash; see below |

## Wild sessions

A **Wild** session is a `claude` process started outside clash. Press `a` (TUI)
or click the row or its ⚡ button (GUI) to take it over: one confirm, then clash
kills the outside process (SIGTERM, SIGKILL after 2s) and attaches to its
conversation under the daemon (`--resume <id>`).

- Detection runs in the background every ~2s. clash surfaces every wild claude
  PID **that started after this clash launched** under the EXTERNAL section —
  pre-existing claudes from before clash booted are intentionally hidden, since
  the section is for things spawned during this session.
- Each wild process is **dynamically associated with a conversation**: exact
  evidence first (`--resume <id>` / `--session-id <id>` in argv, or — rarely —
  the `.jsonl` held open as an fd), otherwise the **most recently modified
  conversation in the process's working directory**. The association is
  re-evaluated on every scan, so it always tracks the latest conversation.
- An agent process another agent process started — a subagent or worker
  that OMP or Hermes runs as a process of its own — is never a wild session:
  it is part of its parent's row (`process_scan::drop_own_children` walks
  each process's ancestors). Neither is a session clash's own daemon started;
  an agent you start by hand in one of clash's shell terminals is.
- Only a bare `claude` in a directory with no conversation on disk at all
  (typically the few seconds before a brand-new conversation's JSONL appears)
  shows as a PID-keyed row with takeover disabled.
- Press `d` (TUI) to drop a wild row: clash signals the PID directly (SIGTERM,
  SIGKILL after 5s if still alive and still claude). The row also disappears on
  the next scan tick once the process exits, so closed/stopped claudes never
  linger.
- Only that `d` stops one. Quitting, stashing all (`S`) and dropping all
  leave wild sessions running and their status alone: they belong to the
  terminal they run in, not to clash.
- List the section in isolation with `:external` (TUI).

## OMP sessions

clash runs [OMP](https://omp.sh) (oh-my-pi, `omp`) sessions next to Claude Code
ones; the choice is made per session (the GUI's new-session dialog, the TUI's
last new-session prompt, or `:new --agent omp <path>`).

Every workflow step — plan, implement, change rounds, reviews, answering PR
comments, explanations, drift, shares — follows one setting: the item's ⚙
Settings tab, else `workflows.agent` (`ask` by default, or `claude` / `omp`). A
fixed agent runs every step unasked; `ask` asks at every start — a picker for
one-click starts, a *Which agent runs it?* group in the review composer (code
review, drift) and a *Run on* row in the change-request composer —
pre-selecting the agent the item last ran on, which is also what a relaunch or
an auto-applied round uses without asking. An agent whose binary does not
resolve is greyed out with the reason, in these pickers and in the new-session
dialog, and the backend refuses it before any set-up.

An OMP session is the same row as any other — the GUI badges every row with its
agent (`CC` for Claude Code, `OMP`) — and everything built around sessions
applies:

- **Identity and resume.** clash **seeds** the transcript itself — omp's own
  new-session shape, title slot plus session header — at
  `~/.omp/agent/sessions/<bucket>/<timestamp>_<id>.jsonl` and resumes it with
  `omp --resume <that path>` (omp 18 refuses a `--resume` path that does not
  exist), so the file's uuid is the session id exactly like
  `claude --session-id`. A resume reopens that file (omp appends in place — no
  fork to chase).
- **Status.** A clash-owned extension (`~/.clash/hooks/omp-status.js`,
  loaded with `omp -e`) writes the same status files as the Claude hook, from
  omp's own events — a tool-approval prompt or an `ask` question reads as
  *prompting*. `/new` and `/resume` inside omp re-key the row like `/clear`.
- **Skills.** The embedded `clash-*` skills are also installed, rendered for
  OMP's tools ([Skills per agent CLI](workflows.md#skills-per-agent-cli)), into
  `~/.omp/agent/skills/` at startup (when that directory exists) and again
  before every OMP workflow launch, so an omp installed since startup still has
  the skills its kickoff names.
- **Workflows.** OMP workflow sessions launch with `workflows.omp_model` (empty
  = omp's own default model) instead of `workflows.lead_model`, and their
  subagents run on `workflows.omp_subagent_model` (empty = omp's own `task`
  model) instead of `workflows.subagent_model`.

Settings: `general.omp_bin`, `general.default_agent`, `paths.omp_dir`,
`workflows.agent`, `workflows.omp_model`, `workflows.omp_subagent_model`.
Details: [hooks.md](hooks.md#omp-sessions).

## Hermes sessions

clash also runs [Hermes Agent](https://github.com/NousResearch/hermes-agent)
(`hermes`) sessions, picked the same way (the new-session dialog,
`:new --agent hermes <path>`, or `general.default_agent = "hermes"`). The GUI
badges them `HM`. Workflow items run on Hermes too — every agent picker
(`workflows.agent`, an item's ⚙ Settings, the launch picker, the review and
change-request composers) offers it.

- **Identity and resume.** Hermes mints its own session ids, so clash names
  each session it starts by title: `hermes chat -c clash:<id>
  --create-if-missing` creates it the first time and resumes it every time
  after (Hermes follows a compression to the live end of the conversation).
  Hermes keeps sessions in SQLite (`~/.hermes/state.db`), which clash only
  reads; a compression continues a conversation on a new row, and the list
  shows the whole chain as one session. Only sessions started in a terminal
  are listed. Hermes stores those as `cli`, or as `local` once its gateway has
  refreshed them ([hooks.md](hooks.md#hermes-sessions)). Renaming a clash-started session in
  Hermes (`/title`) breaks that link — the next resume starts a fresh session.
- **Status.** At startup clash writes a status plugin into
  `~/.hermes/plugins/clash-status/` and, the first time, enables it by running
  `hermes plugins enable clash-status` in the background — Hermes's own
  command, so Hermes writes its config and reloads its gateway; there is
  nothing to do by hand. If you disable it (`hermes plugins disable
  clash-status`), clash leaves that choice alone and Hermes sessions fall back
  to status read from the screen, which can miss an approval prompt.
  Settings → Hermes says so, with the command to turn it back on; it also shows
  when the automatic enable failed (the reason is in `clash.log`).

  | To… | Run |
  |---|---|
  | turn it back on | `hermes plugins enable clash-status` |
  | turn it off for good | `hermes plugins disable clash-status` |
  | check it | `hermes plugins list` |

  If a running gateway does not pick a change up, `hermes gateway restart`
  does.
- **Skills.** The embedded `clash-*` skills are installed, rendered for
  Hermes's tools ([Skills per agent CLI](workflows.md#skills-per-agent-cli)),
  into `~/.hermes/skills/clash/` at startup (when Hermes is installed) and again
  before every Hermes workflow launch. That is the folder Hermes's own setup
  imports `~/.claude/skills` into; Hermes treats two skills of one name as
  ambiguous, so clash manages that folder instead of adding a second copy. An
  imported copy found there before clash ever wrote to it is kept beside as
  `SKILL.md.pre-clash` and replaced; after that, a hand edit is kept and asked
  about like any other.
- **Workflows.** A Hermes workflow session launches with
  `workflows.hermes_model` (`-m`; empty = Hermes's own default) and its kickoff
  as `-q`, which seeds the interactive chat as its first turn. Its subagents run
  on `delegation.model` from Hermes's `config.yaml`: Hermes has no per-session
  override, its delegation runs in the shared gateway, and clash leaves that
  file alone.
- **Stopping.** A Hermes chat is a viewer of a session its background gateway
  runs. Stashing or killing the terminal ends the chat; a turn already in
  flight finishes in the gateway.

Settings: `general.hermes_bin`, `general.default_agent`, `paths.hermes_dir`,
`workflows.agent`, `workflows.hermes_model`.
Details: [hooks.md](hooks.md#hermes-sessions).

## Session presets

Presets are reusable templates for session creation. When presets are
available, pressing `n` (TUI) shows a picker; otherwise the manual flow is used
(directory → name → worktree → agent). The GUI's new-session dialog offers them
too.

### Project presets (`.clash/presets.json`)

```json
{
  "presets": {
    "backend-fix": {
      "description": "Backend bugfix workflow",
      "directory": "./",
      "worktree": true,
      "setup": ["./.clash/setup-backend.sh"],
      "teardown": ["./.clash/teardown.sh"]
    },
    "frontend-feature": {
      "description": "New frontend feature",
      "directory": "./frontend",
      "worktree": false
    }
  }
}
```

### Global presets (`presets.json` in the config directory)

Same format as project presets. Project presets override global presets with
the same name.

### Superset compatibility

If `.superset/config.json` exists, it appears as a synthetic "superset" preset
with the `setup` and `teardown` fields mapped directly.

### Preset fields

| Field | Type | Description |
|-------|------|-------------|
| `description` | string | Shown in the preset picker |
| `directory` | string | Working directory (relative or absolute) |
| `prompt` | string | Initial prompt sent to the session (GUI) |
| `worktree` | bool? | `true`/`false` = auto, omit = ask |
| `setup` | string[] | Scripts to run after session creation |
| `teardown` | string[] | Scripts to run before session drop |

Setup scripts run before the agent starts, in the session's directory (its new
worktree when it gets one), and receive `CLASH_ROOT_PATH` and `CLASH_SESSION_ID`
env vars. The registry records the preset a session started from
(`ClashSession.preset`), which is how dropping it finds the teardown. Each
script has a 30s timeout, after which it is killed with everything it
started. `setup`/`teardown` run from the TUI; the GUI applies a preset's
directory, worktree and prompt.
