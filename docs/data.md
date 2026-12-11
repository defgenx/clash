# Files clash reads and writes

## Claude Code's data

clash reads directly from Claude Code's filesystem:

```
~/.claude/
├── projects/{name}/
│   ├── sessions-index.json            # Session index with summaries
│   ├── {session-id}.jsonl             # Conversation log
│   └── {session-id}/subagents/        # Subagent transcripts
├── teams/{team}/config.json           # A running agent team, read-only (teams.md)
│   └── inboxes/{agent}.json           #   its messages
└── tasks/{team}/{id}.json             #   its shared task list
```

OMP sessions are read from `~/.omp/agent/sessions/` (see
[sessions.md → OMP sessions](sessions.md#omp-sessions)).

Outside its own `~/.clash/` directory, clash writes its embedded
workflow skills under `~/.claude/skills/<name>/` (with a `.clash-skills.json`
manifest; also under `~/.omp/agent/skills/` and `~/.hermes/skills/clash/` when
those agent CLIs are installed, each folder holding the copy written for that
CLI — [workflows.md](workflows.md#skills-per-agent-cli)), and an installed
team preset's role files as `.claude/agents/<preset>-<role>.md` in its project
(or `~/.claude/agents/`), plus a marked block in the repository's
`.git/info/exclude` for a `localOnly` preset ([teams.md](teams.md)). It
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
├── names/{session-id}                 # Session display names
├── project-names/{encoded-cwd}        # Project-to-name mapping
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
├── remote-token                       # The remote page's pairing token (0600; see remote.md)
├── remote-peers.json                  # Paired clash instances and their tokens (0600)
└── share/                             # Payloads handed to share sessions
```

Workflow item layout: [workflows-guide.md → Storage](workflows-guide.md#storage);
the full file contract: [workflows.md](workflows.md).

### Where clash keeps its files

Versions before `~/.clash` kept all of this in `~/.claude/clash/`. At startup,
before anything reads the folder, both binaries move it
(`infrastructure::data_move`, decisions in `application::data_move`):

- **Only the old folder exists:** it is renamed to `~/.clash` (one rename,
  nothing copied), and `~/.claude/clash` becomes a link to it. The link is
  for sessions already running: their status hook, a resumed agent's
  workflow item and a keeper's folder still name the old path. Each is
  given the new one at its next start.
- **Both exist:** what `~/.clash` lacks is moved into it, entry by entry and
  into folders both hold. Anything both hold is never overwritten: it stays
  in `~/.claude/clash.left-<seconds>` beside the link.
- **`~/.claude/clash` is your own link to somewhere else** (a synced folder):
  nothing moves, and `~/.clash` links to the same place.
- **`~/.claude` is on another volume:** the data stays there and `~/.clash`
  links to it.
- **`~/.clash` is a file:** nothing moves; clash.log says so.

With `paths.claude_dir` set elsewhere, the scratch and workflow folders that
followed it (`<claude_dir>/clash/scratch`, `…/workflows`) move to
`~/.clash/scratch` and `~/.clash/workflows` the same way, unless
`paths.scratch_dir` / `paths.workflows_dir` name folders of their own.

## Config and data directories

Outside `~/.claude`, in the platform's config and data directories
(`~/.config/clash` and `~/.local/share/clash` on Linux, `~/Library/Application
Support/clash` on macOS):

```
config.toml                # the shared configuration (see config-file.md)
presets.json               # global session presets
gui-state.json             # GUI workspaces, layout and GUI-only settings
clash.log                  # log, rotated after 24h (CLASH_LOG_RETENTION_HOURS)
daemon-<pid>.sock          # one per running instance; `clash attach` finds the owner
insights/                  # Insights: state.json (runs, outcomes), runs/<id>/ (digest,
                           #   context, suggestions) — here, not under ~/.claude, because
                           #   Claude Code refuses agent writes there (insights.md)
```
