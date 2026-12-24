# Sessions

How clash finds agent sessions, tells you what each one is doing, and starts
new ones. Everything here applies to both frontends; the GUI's session UI is in
[gui.md](gui.md#sessions) and the TUI's keys in [tui.md](tui.md#sessions).

- [Status detection](#status-detection)
- [Session cache](#session-cache)
- [Building the list](#building-the-list)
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
prompt, and nothing moves until the limit resets. clash reads that from what
the agent keeps of the refusal (`application::usage_limit`, carried as
`Session.limit`: the message and, when it is known, the reset time):

- **Claude Code**: the answer it writes instead of a reply, flagged
  `apiError: "usage_limit_reached"` (or `error: "rate_limit"`), whose text is
  the line the terminal shows (*You've hit your 5-hour limit · resets 9pm*),
  with `resetsAt`; and the *Usage limit reached · set to continue
  automatically* notice it writes while it waits.
- **OMP**: an assistant message that ended in an error the provider gave for
  a limit — HTTP 429 or 402, or an error saying *rate limit*, *usage limit*,
  *budget limit*, *key limit*, *quota*, *insufficient credits* or *too many
  requests*.
- **Hermes**: the same reading of the refused request that clash's plugin
  notes in `~/.clash/limits/<session-id>` ([hooks.md](hooks.md#hermes-sessions)),
  since its database keeps no such record. The next answer removes the note.

**When OMP's and Hermes's limits reset.** Their limit is usually the API
key's. The error's own text comes first (`reset_in`): an ISO time (OpenRouter's
budgets: *resets 2026-10-12T00:00:00.000Z*), an `x-ratelimit-reset` header, or a
clock time (*resets 9pm (Europe/Paris)*, in the zone it names, else this
machine's). When it gives none
and the provider is OpenRouter, `infrastructure::limit_resets` asks
`GET /api/v1/key` with the key that agent CLI holds, on `openrouter.ai` and then
on `eu.openrouter.ai`: the key works again when the last of its spent budgets
resets (`openrouter_reset`). It asks once per limit, in the background, and
again after five minutes if the call failed. Exhausted credits and a lifetime
budget have no reset: the session shows its limit, with no offer to continue.

The limit holds until something answers after it, or its reset time passes
(`usageLimit` in `gui/dist/status-info.js`). Meanwhile the inbox lists the
session under *Needs you now* (*stopped on its usage limit — …*), keepers'
included, and a workflow round or a keeper stopped by one offers to go on with
another agent CLI: `docs/workflows.md` → *Usage limits*, `docs/keepers.md` →
*Agent and model*.

**Continue when it resets.** When the reset time is known and the session still
runs, its inbox row and card, its `⋯` menu and its conversation offer to go on
by themselves (the phone too). It queues one follow-up (`RESUME_TEXT`, *continue
where you left off*), which goes in a minute after the reset
(`RESET_MARGIN_MS`; `limitHold` in `status-info.js` mirrors it). Any other
follow-up queued for the session waits for the same moment
(`prompt_queue::held_until`): sent sooner, it would be refused and lost. Only
the queue is held, so a message you send yourself still goes at once. The queue
lives in memory: a clash that restarts before the reset forgets it.

## Session cache

Each agent CLI's `SessionStore` may cache what it loads (Claude Code's holds a
`SessionCache`); neither the cache nor its invalidation is on the
`DataRepository` trait. The FS watcher (the TUI's in `app.rs`, the GUI's `RoutedWatcher` loop) calls
`FsBackend::invalidate_session_cache()`, which hands each changed path to the store whose
root holds it (`SessionStore::changes` / `invalidate`). Claude Code's store
classifies the path with the pure `classify_project_change`
(`infrastructure/harness/claude/store.rs`):

| Path written | Dirties |
|---|---|
| a transcript, or a subagent's transcript | that session only |
| `sessions-index.json` | its project |
| tool results, a subagent's `.meta.json`, `memory/` | nothing |

The first load scans everything; afterwards a dirty session is rebuilt and its
siblings are reused from the cache. The granularity is what keeps a refresh
cheap: a busy project holds a hundred transcripts, and agents write tool
results constantly, so answering any non-transcript write with a rescan of
every project costs a full scan per tool call.

The GUI refreshes the list when a status file changes (`statuses-changed`),
besides its regular poll. An agent rewrites the same status after every tool
call, so only another status counts (`SeenStatuses`), and such a refresh keeps
1.1 s from the previous one (`refreshSessionsLive`): a queued follow-up needs
two refreshes at least 1 s apart. In the TUI a write under `~/.clash` drops the
cached registry, never the cached rows.

The status and name files (`~/.clash/status`, `~/.clash/names`) pile up, one
per session ever run, so they go through `DirCache` (`infrastructure/fs/dir_cache.rs`):
an unchanged directory is not listed, and in a changed one only the files whose
mtime or size moved are read. This holds because every writer replaces the file
by rename, which moves the directory's mtime: never write one in place. A file
written in the last 2 s is read again, since a second write that soon can leave
the mtime as it was. A transcript's mtime is asked only for a session with a
hook status, and only of its own agent's store (`FsBackend::transcript_mtime`).

The GUI's `list_sessions` runs the disk half on the blocking pool, because the
in-process daemon shares the async runtime; the frontend never overlaps two
polls and skips the sidebar rebuild when `sidebarKey()` is unchanged.

## Building the list

Both frontends build the list with the pure `build_session_list()`
(`src/application/session_list.rs`) from what `session_refresh` gathers
(transcripts, hook statuses, the registry, the daemon's PTYs, the process
scan), then merge it into the displayed list (`merge_sessions`). The TUI's
`app.rs` and the GUI's `list_sessions` only call into
`infrastructure::session_refresh` for the gathering. A registry entry is
`domain::registry::ClashSession`, its lookups are in `application::registry`,
and matching processes started outside clash to their conversations is
`application::wild` ([Wild sessions](#wild-sessions)). Every phase matches rows by id,
and a session's ids move under it, so the rules below are what keep one
session one row.

### Resume forks

`claude --resume <id>` **forks** the conversation: it writes a new transcript
under a fresh id while its hook payloads keep reporting the *resumed* id. A
`/clear` re-keys the registry through `SessionStart` ([hooks.md](hooks.md#the-events-and-what-they-mean));
a resume does not, so the registry would keep pointing at the pre-fork
conversation and the next restart would reopen it. The link lives inside the
forked transcript, whose hook entries embed `"session_id":"<resumed-id>"`:
`registry::chase_resume_forks` walks that chain (the newest match wins,
sidechains are skipped), `heal_registry_forks` re-keys the whole registry at
startup of both binaries, and every resume site goes through
`resolve_latest_conversation` + `record_resumed_conversation` — never the
bare `resolve_resume_id`. OMP and Hermes do not fork
([hooks.md](hooks.md#omp-sessions)).

### One registry entry, one row

A registry entry's key, its `claude_session_id` and its `previous_ids` are one
session ([hooks.md](hooks.md#the-events-and-what-they-mean) → *The lineage is
the session*). `filter_by_registry` admits a transcript per `find_entry`
match, and the daemon phase (4) pushes a row for the PTY, which still answers
to the id it was spawned with (its cwd fallback claims only *unnamed* rows,
and a registry entry always names one). Without more, a `/clear` on an open
session lists it twice, and the extra row, owned by no workspace, sits under
UNASSIGNED for as long as the PTY lives.

Phase 5.75 (`collapse_registry_aliases`, after the wild admissions, so
unregistered rows are never grouped) collapses the group to one row:

- **Identity from the live PTY, content from the current conversation.** The
  row id is the handle for attach, input, resize, stash and kill and for the
  GUI's persisted panes and ownership. Re-keying a live row to the new
  conversation would make `open_session` find no PTY and resume a *second*
  agent on the same conversation; only a resume needs the current
  conversation, and `resolve_latest_conversation` derives it then.
- **A row running last cycle keeps its id when the daemon did not answer.**
  Otherwise one blind cycle flips the row to the new conversation and back,
  the GUI's ownership transfer follows the first flip, and the real row comes
  back owned by nobody. The GUI side is symmetric: `ownershipTransfers` also
  matches unowned rows that resolve to the same session.
- **Keys and `claude_session_id`s are claimed before `previous_ids`**, so the
  grouping is deterministic and a stale lineage entry never swallows a row
  that is another entry's current conversation.

Suppression covers the whole lineage, because a caller holds whichever id it
was handed: `unregister`, the kill guard (`session_list::KillGuard`,
`KILL_GUARD_FOR` = 20 s, both frontends) and the idle status write all go
through `registry::session_aliases` (`session_ops::ids_to_guard`; the
post-kill clean-up is `session_ops::finish_kill`, shared by both frontends).
Matching only the current ids leaves the entry in place, and the next refresh
lists the session the user just deleted again under its current id.
`registry::rename` resolves through `entry_key_for` for the same reason: the
GUI renames a live row by its PTY id.

### Registry-only rows

A registry entry outlives its conversation: Claude Code prunes transcripts
after ~30 days (`cleanupPeriodDays`), and nothing unregisters a session that
ends on its own, since that is what keeps it resumable. A conversation gets
its transcript with its first message, so an entry with no transcript and no
PTY (Phase 5) has never been messaged — it is brand new or died empty.
`registry_only_is_vouched_for` keeps that row while a live agent vouches for
it (an id in its argv, else its cwd: a bare `claude` carries no id) or while
the entry is younger than `REGISTRY_ONLY_GRACE_SECS` (300 s), and drops it
otherwise; listing it would show a STASHED, UNASSIGNED row that resumes into a
blank session under the old name. The entry itself is **not** pruned: a
transient `load_sessions` failure looks exactly like "every transcript is
gone", and hiding a row is reversible where unregistering is not.

### Liveness is decided last

A transcript cannot say whether its process lives: `detect_session_status`'s
most idle answer is `Waiting`, never `Stashed`, and the hook statuses
`starting` and `prompting` have no expiry. `demote_unbacked_sessions`
(Phase 7.6) therefore clears `is_running` for every row Phase 7 left at
`SessionSource::Unknown` (a transcript on disk, no daemon entry, no matching
PID) and stashes it, unless its status is terminal (`Errored` keeps its label
and stops running, so it sorts into Fail). Without it every registered
session reads ACTIVE after a restart, with nothing to attach to.

- It is skipped when the daemon did not answer: there is no evidence, and
  `preserve_daemon_only_sessions` is holding the previous cycle's rows.
- A `starting` hook younger than `SPAWN_GRACE_SECS` (20 s) is exempt: a spawn
  is recorded before its PTY exists, and the row must not blink through
  STASHED on its way up.
- A `claude` started outside clash *before* clash launched is demoted too: the
  wild scan hides pre-launch processes, so nothing vouches for the row, and
  clash can neither attach to it nor kill it.

The TUI's startup pass that writes `idle` for every registry entry is not a
display fix: it repairs the status *file*, which `hook_says_idle` reads.

### Preserving rows across a daemon hiccup

`preserve_daemon_only_sessions` re-adds a previously running row the current
cycle lost. The re-added row lands back in the previous list as running and
meets the same condition next cycle, so preservation is permanent and must
never cover a row whose liveness is decided elsewhere:

- **Wild rows**: the process scan re-admits them every cycle while the process
  lives (Phases 5.5 / 7.5). Preserving one keeps an agent the user quit as an
  ACTIVE clash session, without its Wild badge and unkillable.
- **Hook-idle rows**: `SessionEnd` fired, so the session is over, and a row
  pushed in Phase 4 has missed Phase 3's hook overlay, so its stale status
  would never correct.

### Loading and merging

- `load_sessions` (`infrastructure/harness/claude/store.rs`) must return every
  freshly scanned project's sessions, not only cache them. Both discovery
  loops fill `global_seen_ids` as they go, so a later pass that skips ids
  already in that set drops every scanned session as a duplicate: a first load
  returns nothing, and each cycle loses the projects the watcher marked dirty
  — the busiest sessions blink in and out. The cache stays right, so it heals
  on the next tick and no test of the cache sees it.
- Both frontends merge the built list into the displayed one with
  `merge_sessions`: a missing row waits `MISSING_STREAK_THRESHOLD` (3) cycles
  before it goes, and a cycle with incomplete data does not blank a row's
  summary or branch. The kill guard (`KillGuard::apply`) filters killed rows
  out first, and its ids are handed to the merge so nothing re-adds them. A
  failed scan is logged.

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
  conversation in the process's working directory** (`wild::latest_session_for_cwd`). The association is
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
