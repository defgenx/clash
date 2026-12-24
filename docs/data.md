# Files clash reads and writes

## Claude Code's data

clash reads directly from Claude Code's filesystem:

```
~/.claude/
├── projects/{name}/
│   ├── sessions-index.json            # Session index with summaries
│   ├── {session-id}.jsonl             # Conversation log
│   └── {session-id}/subagents/        # Subagent transcripts
├── teams/{team}/config.json           # A Claude Code agent team clash did not start, read-only (teams.md)
│   └── inboxes/{agent}.json           #   its messages
└── tasks/{team}/{id}.json             #   its shared task list
```

OMP sessions are read from `~/.omp/agent/sessions/` (see
[sessions.md → OMP sessions](sessions.md#omp-sessions)).

Outside its own `~/.clash/` directory, clash writes its embedded
workflow skills under `~/.claude/skills/<name>/` (with a `.clash-skills.json`
manifest; also under `~/.omp/agent/skills/` and `~/.hermes/skills/clash/` when
those agent CLIs are installed, each folder holding the copy written for that
CLI — [workflows.md](workflows.md#skills-per-agent-cli)), and, only when you
export a team preset's roles to Claude Code, their files as
`.claude/agents/<preset>-<role>.md` in its project (or `~/.claude/agents/`),
plus a marked block in the repository's `.git/info/exclude` for a `localOnly`
preset ([teams.md](teams.md)). It
registers nothing in your Claude settings files; older versions' entry in
`~/.claude/settings.local.json` is withdrawn at startup. See
[hooks.md](hooks.md) for how status hooks are registered instead.

## clash's own state

clash maintains its own state in `~/.clash/`, and nothing of its own under
`~/.claude` (Claude Code's folder).

```
~/.clash/
├── hooks/status-hook.sh               # Lifecycle hook script
├── hooks/settings.json                # Hook registration, passed to `claude --settings`
├── hooks/omp-status.js                # OMP status extension, loaded with `omp -e`
├── status/{session-id}                # Instant status from hooks
├── watch/probe                        # Written to check that the file watcher still reports
├── names/{session-id}                 # Session display names
├── limits/{session-id}                # The refused request a Hermes session stopped on
├── project-names/{encoded-cwd}        # Project-to-name mapping
├── prompts.json                       # Saved prompts of the `/` menu (gui.md → Saved prompts)
├── sessions.json                      # Session registry (+ sessions.json.bak)
├── ui_state.json                      # Persisted TUI state (nav, selection, filters) — saved
│                                       #   continuously so any exit resumes where you were
├── scratch/                           # Scratch notes — a nested tree of
│   ├── {name}.md                       #   free-form text files and
│   └── {folder}/{name}.md              #   user-created folders
├── workflows/<project>/<item>/        # Workflow items (see the Workflows guide → Storage)
├── drops/                             # Copies of files dropped on a GUI terminal (kept 7 days)
├── keepers/<id>/                      # Keepers: keeper.json, charter.md, notebook.md,
│                                       #   calls.json, state.json (see keepers.md → Files)
├── teams/<id>/                        # Team presets: team.json, installed.json (what clash
│                                       #   wrote where), settings.json (a gated lead's --settings)
├── skills-off/<agent>/<name>/         # Skills turned off on the Skills page, beside a
│                                       #   <name>.from naming the folder they came from
├── remote-devices.json                # Paired devices and their tokens (0600; see remote.md)
├── remote-peers.json                  # Paired clash instances and their tokens (0600)
└── share/                             # Payloads handed to share sessions
```

Workflow item layout: [workflows-guide.md → Storage](workflows-guide.md#storage);
the full file contract: [workflows.md](workflows.md).

### Where clash keeps its files

Everything above lives in `~/.clash`, and clash reads its own files from
nowhere else. Versions before it used `~/.claude/clash/`; clash no longer
looks there or moves anything out of it, so data still in that folder must
be moved to `~/.clash` by hand (with clash closed).

### Scratches

The file on disk *is* the note: clash keeps no metadata for a scratch, and
`ScratchNote` is a view built from the directory listing. `load_scratch_notes`
walks the scratch directory and returns the tree as a depth-first pre-order
list (folders first, then alphabetical); each entry carries `id` (its POSIX
path relative to the scratch root, the stable identifier), `parent`, `depth`
and `is_dir`. The `DataRepository` port has the tree operations —
`create_scratch_note(parent, title)`, `create_scratch_dir(parent, name)`,
`rename_scratch(id, new_name)`, `move_scratch(id, new_parent)` (refuses to move
a folder into itself or one of its descendants) and `delete_scratch_note(id)`
(recursive for folders) — and every name and relative path goes through
`sanitize_component` / `sanitize_rel_path`, which reject separators and `..`,
so nothing escapes the root. Which rows show, given the expanded folders, is the
pure `visible_scratch_indices` (`application::state`), shared by the reducer
(selection clamping) and both renderers.

The two frontends reach those operations differently:

- **TUI** — through the reducer and effects like every other operation. The
  tree is drawn by `render_scratch_table`, not the generic table. `m` builds
  its folder picker with `scratch_move_targets` (the root and every folder,
  minus the entry, its descendants and its current parent) and the pick
  dispatches `ScratchAction::Move` → `Effect::MoveScratch`. `y` opens a picker
  (`UiAction::EnterCopyScratchPathMode`: absolute path, `id`, file name) whose
  pick emits `Effect::CopyToClipboard`, run by `infrastructure::clipboard::copy`
  (the platform command plus an OSC 52 escape).
- **GUI** — calls the Tauri scratch commands directly (`move_scratch` on a drop,
  `clipboard_write_text` for *Copy path*), with no reducer or effects; the
  three copy formats are the TUI's.

The scratch operations never read or write a note's content: a note opens
through the editor picker (`ide::detect_editors`), and the GUI's *Edit here, in
clash* is the Files panel's editor, which saves through `explorer_write`
([gui.md → Files](gui.md#files)). The directory is `Config::scratch_dir`
(default `~/.clash/scratch`, key `paths.scratch_dir`), held on `FsBackend`
with interior mutability so the GUI's Settings can repoint it live
(`set_scratch_dir`, persisted through `ConfigHandle::set_json`); changing it
never moves the workflows directory.

## Config and data directories

Outside `~/.claude`, in the platform's config and data directories
(`~/.config/clash` and `~/.local/share/clash` on Linux, `~/Library/Application
Support/clash` on macOS):

```
config.toml                # the shared configuration (see config-file.md)
presets.json               # global session presets
gui-state.json             # GUI workspaces, layout and GUI-only settings
clash.log                  # log, deleted at start-up 24h after it was created (CLASH_LOG_RETENTION_HOURS) or past 64 MB
daemon-<pid>.sock          # one per running instance; `clash attach` finds the owner
insights/                  # Insights: state.json (runs, outcomes), runs/<id>/ (digest,
                           #   context, suggestions) — here, not under ~/.claude, because
                           #   Claude Code refuses agent writes there (insights.md)
```
