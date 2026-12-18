# The terminal UI (TUI)

The TUI (`clash`) is the terminal-native mode: keyboard-driven, runnable over
SSH, and backed by the same core and in-process PTY daemon as the
[desktop app](gui.md). It can run side by side with the GUI and with other
clash instances, each owning its own sessions. Workflows, workspaces, the
browser, the Files panel and the attention inbox are GUI-only.

```bash
clash                              # start the TUI (reads from ~/.claude)
clash --data-dir ~/.claude         # custom data directory
clash --claude-bin /path/to/claude # custom CLI path
clash --debug                      # debug logging (the header shows DEBUG)
```

The first launch shows a guided tour; replay it anytime with `:tour`. `?` opens
context help.

- [Navigation](#navigation) · [Modes](#modes) · [Sessions](#sessions) ·
  [Attached mode](#attached-mode) · [Session detail](#session-detail) ·
  [Subagents](#subagents) · [Diff view](#diff-view) · [Team](#team)
- [Scratches](#scratches) · [Keepers](#keepers) · [Commands](#commands)
- [Opening sessions externally](#opening-sessions-externally) ·
  [Updates](#updates)

## Navigation

| Key | Action |
|-----|--------|
| `j` / `k` | Select next / previous |
| `g` / `G` | Jump to first / last |
| `Enter` | Drill in |
| `Esc` | Go back |
| `q` / `Ctrl+C` | Quit (with confirmation; `Ctrl+C` again while shutting down force-quits) |

In dialogs: `y` / `n` (or `Esc`) answer a confirmation; pickers take `j`/`k`,
`Enter`, `Esc`; text fields support the usual readline keys (`Ctrl+A/E/U/K/W`,
`Alt+B/F/D`). The tour advances with `Enter`/`Space`/`→` and is skipped with
`Esc`/`q`; the help overlay scrolls with `j`/`k` and closes with `?`/`Esc`/`q`.

## Modes

| Key | Description |
|-----|-------------|
| `:` | Command mode — `:sessions`, `:scratch`, `:tour`, `:update`, `:quit` (see [Commands](#commands)) |
| `/` | Fuzzy filter |
| `?` | Context help |

## Sessions

Status icons and the `⊞` / 🌿 source prefixes are explained in
[sessions.md](sessions.md).

| Key | Action |
|-----|--------|
| `Enter` / `i` | Open the session detail |
| `a` | Attach (inline terminal); on a 🌿 wild row: take over and attach (one confirm) |
| `p` | View git diff |
| `e` | Open project in IDE (auto-detect + picker) |
| `f` | Queue a follow-up prompt — delivered when the session is next idle |
| `F` | Cancel a queued follow-up (picker when several are pending) |
| `o` | Open in new pane / tab / window |
| `O` | Open ALL running sessions (smart layout) |
| `c` / `n` | New session (directory, name, worktree?, then agent: `claude`/`omp`/`hermes`); with [presets](sessions.md#session-presets), a picker first |
| `s` | Stash / unstash session (stop process, keep in registry) |
| `w` | Spawn session in a git worktree |
| `Tab` | Expand / collapse subagents |
| `A` | Cycle section filter (All/Active/Done/Fail/External) |
| `S` | Stash / unstash ALL sessions (with confirmation) |
| `R` | Reload session: restart it on the newest agent binary, resuming its latest conversation (asks first when a turn may be in flight; also on the session detail view) |
| `t` | The [team](teams.md) the session is in (also on the session detail view) |
| `d` | Remove session (it stops and leaves clash; `s` stashes instead) |

`R`, `s` and `d` on a lead with running members ask first: a reload or stash
pauses them until the team has work again, a removal ends them.
| `D` | Remove ALL sessions |

Queued follow-ups behave as described in
[gui.md → Queued follow-ups](gui.md#queued-follow-ups).

## Attached mode

A status bar at the bottom shows session name, project and git branch. The PTY
is resized to fit above the bar.

| Key | Action |
|-----|--------|
| `Ctrl+B` | Detach (works across all terminal encodings) |
| Everything else | Forwarded to the session's agent (`claude`, `omp` or `hermes`), mouse scroll included |

## Session detail

| Key | Action |
|-----|--------|
| `j` / `k` | Scroll |
| `s` / `Enter` | Subagents |
| `p` | View git diff |
| `a` | Attach |
| `o` | Open in new pane / tab / window |
| `w` | Spawn a session in a git worktree |
| `e` | Open in IDE |
| `t` | Its team |
| `d` | Remove |

## Team

`t` on a session opens the [team](teams.md) it leads or is a member of: the
team and what it waits on you for, its members (agent, model, what each is
doing), the task board and the latest 30 messages, refreshed with the session
list while open. A Claude Code agent team clash did not start is read from
Claude Code's files. A session in no team says so.

| Key | Action |
|-----|--------|
| `j` / `k` | Scroll |
| `a` | Attach to the lead |
| `Esc` | Back |

Presets are listed with `clash team list` and started with
`clash team start <id>`; they are made and edited in the desktop app.

## Subagents

| Key | Action |
|-----|--------|
| `Enter` | Subagent detail |
| `a` | Attach to the parent session |
| `o` | Open the parent session in a new pane / tab / window |
| `e` | Open in IDE |
| `p` | View git diff |
| `f` / `F` | Queue / cancel a follow-up for the parent session |

## Diff view

| Key | Action |
|-----|--------|
| `j` / `k` | Scroll diff content |
| `n` / `p` | Next / previous file |
| `r` | Refresh diff |
| `Esc` | Go back |

## Scratches

Reach the Scratches view with `:scratch` (also `:notes`). Scratches are an
IntelliJ-style **"Scratches and Consoles"** tree: notes and folders you can
nest, rename and reorganize. Folders sort first; the tree is shown indented with
an expand/collapse caret. The GUI renders the same tree
([gui.md → Scratches](gui.md#scratches)).

| Key | Action |
|-----|--------|
| `a` / `c` / `n` | New scratch — created inside the selected folder (or alongside the selected note, else at the root) |
| `A` | New folder (same placement rule) |
| `Enter` | Open a file in an editor (picker), or expand/collapse a folder |
| `e` | Open the selected note in an editor (picker) |
| `r` | Rename the selected file or folder |
| `m` | Move the selected file or folder into another folder (picker; choose **/ (root)** to move it back to the top level) |
| `y` | Copy the entry's path to the clipboard (picker: absolute path, path relative to the scratch root, or file name) — IntelliJ-style "Copy Path/Reference…" |
| `d` | Delete the selected entry (folders are removed recursively, with confirmation) |

- Scratches are plain files and folders under `~/.clash/scratch/` by
  default; override the location with `scratch_dir` in `config.toml` or the GUI
  **Scratch directory** setting (which writes the same key).
- The tree **auto-refreshes** when the scratch directory changes on disk (a note
  saved from an editor, the GUI, a `git pull`…) via a filesystem watcher that
  follows the configured directory.
- The editor picker lists installed IDEs (Cursor, VS Code, Zed, JetBrains, …)
  and terminal editors (vim, nvim, emacs, nano, helix, micro); terminal editors
  open in a tab/pane, GUI editors launch alongside.
- `y` uses the platform clipboard tool (`pbcopy`/`wl-copy`/`xclip`/`xsel`/`clip`)
  for local copies and also emits an OSC 52 escape, so it works over SSH and in
  clipboard-capable terminals (iTerm2, kitty, WezTerm, Ghostty, tmux with
  `set-clipboard on`).

## Keepers

Reach the Keepers view with `:keepers` (also `:keeper`). Each row is a
[keeper](keepers.md): its state, wakes, calls today, next scheduled wake and
what it is doing now or what its last run did (`reviewed 3 PRs · 1 needs
you`). `Enter` opens its details: what it is for (its *What it is for*
line, else its charter's first line),
its autonomy and what it becomes on its agent, who may call it, whether it
may tell or start sessions, **what it did** (one line per PR, issue or
session of its newest runs: `✓` done, `!` needs you, `✗` failed, `◐` in
progress), its latest run (steps, plan, answer), its wakes
and recent calls. Keepers and teams a session proposed are listed after
the keepers (state *proposed*); `Enter` shows one read-only — create it in
the desktop app.

| Key | Action |
|-----|--------|
| `Enter` | Open the keeper's details |
| `c` | Call it (the text is delivered at its next idle prompt; empty runs it as its charter says) |
| `a` | Attach to its session |
| `p` | Pause / resume: nothing wakes it, polls or records anything; your own calls still go through |
| `h` | Hold its calls / resume: its wakes still listen, and their calls wait until you resume it (or clear them) |
| `x` | Drop the call it would get next |
| `X` | Clear everything waiting: every call (held or not) and start request, every result that needs you (marked done), and the skipped calls in its feed |
| `S` | Stop its run in progress and clear what is waiting, as `X` does (asks first) |
| `r` | Run its latest call again when that run failed or stopped |
| `e` / `E` | Open its charter / notebook in an editor |

The TUI wakes keepers and delivers their calls when it is the clash that owns
them. Creating and editing keepers stays in the desktop app
([keepers.md → In the TUI](keepers.md#in-the-tui)).

## Commands

| Command | Action |
|---------|--------|
| `:sessions` | Navigate to Sessions view (each view name also works singular: `:session`, `:keeper`, …) |
| `:subagents` | Navigate to Subagents view |
| `:scratch` / `:notes` | Navigate to Scratches view |
| `:keepers` | Navigate to Keepers view |
| `:new [path]` | Spawn a new session (default agent) |
| `:new <path> --name <name>` | Spawn a new session under that name (`--name` ends the path, so either may hold spaces; combines with `--agent`) |
| `:new --agent <claude\|omp\|hermes> <path>` | Spawn a new Claude Code, OMP or Hermes session (the path is required for the agent to stick) |
| `:new --preset <name>` | Spawn session from a preset |
| `:diff` | View git diff for current session |
| `:rename <name>` | Rename session (from detail view) |
| `:active` / `:all` / `:external` (`:wild`) | Filter sessions (active only / all / wild + external only) |
| `:tour` (`:guide`) | Replay guided tour |
| `:config` | Show the `config.toml` path |
| `:reload` (`:reload-config`) | Re-read `config.toml` now (it is watched, so this is only ever a nudge) |
| `:update` (`:upgrade`) | Update clash |
| `:quit` (`:q`) | Exit |

## Opening sessions externally

`o` sends the selected session to a pane (when the terminal supports it) or a
tab/window of your terminal; `O` opens every running session with a planned
layout, after a confirm. Pane-capable terminals (tmux, iTerm2, WezTerm, kitty)
get split panes: panes fill first, horizontally or vertically depending on the
screen size, and overflow goes to tabs. Other terminals get tabs or windows.

Each external pane runs `clash attach <session-id>`, which connects to the
running clash that owns the session (each instance has its own
`daemon-<pid>.sock`). Sessions opened this way show the `⊞` prefix and cannot be
reopened until closed; the indicator clears on the next refresh after the
external attach exits.

The code is `src/infrastructure/windowing/`: `terminal_spawn.rs` detects the
terminal, plans the layout and spawns the panes, tabs or windows;
`attach.rs` holds the attach loop both the TUI and `clash attach` use
(`attach_loop`). The standalone client reads `/dev/tty`, not fd 0, and sets
raw mode with `nix` termios instead of crossterm, so crossterm's reader thread
is never started to compete for the input.

## Updates

The TUI checks once at startup for a newer clash release and announces it with
a toast; it honours the same `general.update_check` setting as the GUI.
`:update` (or `clash update`) installs it, updating both binaries. Which
release it installs: [gui.md → Updates](gui.md#updates).
