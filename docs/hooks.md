# Status hooks

clash shows a session's live state — THINKING, WAITING, PROMPTING, STASHED —
from three layers, in increasing order of latency:

1. **Hooks** (this document) — Claude Code calls a script on its own lifecycle
   events, so the state changes the instant it happens.
2. **Daemon screen analysis** — the PTY's vt100 mirror, read by the daemon.
3. **JSONL parsing** — `detect_session_status` over the transcript tail.

Only the hook layer can report two things the other two cannot infer: a
session **blocked on a permission prompt** (`PermissionRequest`), and a session
that **ended** (`SessionEnd`). Everything downstream of that — the prompt
queue refusing to type into a tool-approval dialog, the attention inbox's
"blocked tool call" band, a row going STASHED when its agent exits — depends
on this layer working.

The status icons and session sources as users see them are in
[sessions.md](sessions.md).

## How registration works

Everything lives in clash's own data directory:

```
~/.clash/hooks/
├── status-hook.sh     # the script: reads the event JSON on stdin, writes ../status/<id>
└── settings.json      # registers the script for 7 events
```

The daemon appends `--settings ~/.clash/hooks/settings.json` to every
`claude` it spawns (`PtySession::spawn`). `--settings` **merges** with the
settings Claude Code loads on its own rather than replacing them, so the
user's own hooks, permissions and env are unaffected, and clash's file names
only clash's handlers.

Three properties of that injection are load-bearing:

- **It happens at the spawn, not at the call sites.** `PtySession::spawn` is
  the one place every claude spawn passes through — a new launcher cannot
  forget it. (There are already five: new session, resume, workflow executor,
  workflow reviewer, attach.)
- **It is agent-only.** The daemon also spawns shells (`shellterm-*`), which
  would reject the flag. Decided by `with_hook_settings`
  (`daemon/session.rs`), on the binary's basename, through each agent CLI's
  `Harness::with_status_hook`: `claude` gets `--settings`, `omp` gets `-e` (see
  [OMP sessions](#omp-sessions)); `hermes` gets nothing, since Hermes loads
  its plugin itself (see [Hermes sessions](#hermes-sessions)).
- **It is existence-guarded.** claude refuses to start at all on a
  `--settings` path it cannot read (`Error: Settings file not found`), so a
  missing hooks file must cost the status hooks and never the session.
  `install_status_hooks` (every agent CLI's `Runtime::install_status_hook`;
  Claude Code's is `install_hooks`) runs at startup in **both** binaries for
  the same reason: a machine that only ever runs the GUI must still get its
  hooks.

## Why not the user's settings files

Registration used to be merged into `~/.claude/settings.local.json`, on the
reasoning that it was the one file inside `~/.claude/` that clash could
politely write. **Claude Code does not read that file.** The settings it
loads are:

```
~/.claude/settings.json
<project>/.claude/settings.json
<project>/.claude/settings.local.json
```

`settings.local.json` is a *project*-scoped concept; there is no user-scoped
equivalent. So the hook was registered somewhere nothing looked, and the
failure was silent in the worst way: `Phase 3`'s hook overlay applies
`starting` with **no expiry** and forces `is_running = true`, so every row
stayed pinned at the `starting` clash itself writes at spawn — a session that
had long since gone idle still read as live, `prompting` never appeared at
all, `SessionEnd`'s `idle` never arrived, `/clear` stopped re-keying the
registry, and the only status that ever moved was whatever clash wrote by hand.
Reloading a session appeared to fix it, because a reload rewrites the status
file.

`~/.claude/settings.json` would work, and is where the user's own global hooks
live, but Claude Code writes that file too — approving a permission appends to
it — so a clash startup write can clobber a concurrent one. clash's config
subsystem takes an advisory lock for exactly this hazard
(`docs/configuration.md`); a settings file clash does not own has no such
protocol available. Passing the path explicitly avoids the question: nothing
clash writes is a file anyone else writes, and *which* files Claude Code
chooses to search can never break it again.

`install_hooks` withdraws the old registration from
`~/.claude/settings.local.json` on first launch (`strip_clash_hooks`), pruning
emptied groups and events and the `hooks` key itself, and leaving every other
key byte-identical. A file it cannot parse is left alone: rewriting settings
clash does not understand would be worse than a stale entry that does nothing.

## The events, and what they mean

| Event | Status written | Why clash needs it |
|---|---|---|
| `SessionStart` | `starting` | A session exists before its transcript does. Also re-keys the registry after `/clear` (see below). |
| `UserPromptSubmit` | `thinking` | The turn began. |
| `PostToolUse` / `PostToolUseFailure` | `thinking` | Still working — keeps a long turn from reading as idle. |
| `Stop` | `waiting` | Turn finished; the prompt queue may now deliver. |
| `PermissionRequest` | `prompting` | **Blocked on a human.** Not inferable from the transcript. No event follows a question that is refused or dismissed, so `prompting` gives way once the daemon sees the input box back on screen (`SessionInfo::at_prompt`, `holds_against_daemon`). |
| `SessionEnd` | `idle` | The session is over — the row goes STASHED. |

`PermissionRequest` covers permission dialogs only. A question the agent asks
(`AskUserQuestion`) fires no event while it waits, so the daemon's screen
detector reports `prompting` itself when a dialog (numbered, or OMP's boxed list) is on screen and no
turn runs above it (`asks_a_question`, the shape `remote::screen_prompt`
reads). Without it a silent dialog read as `waiting`, which the prompt queue
delivers into.

`SessionStart` additionally carries clash's `/clear` handling: the hook
inherits the previous session's name and re-keys `sessions.json` to the new
conversation id, pushing the old key into the entry's `previous_ids`. Without
it a `/clear` leaves clash pointing at the pre-clear conversation. A
`claude --resume` needs the same repair by another route:
[sessions.md → *Resume forks*](sessions.md#resume-forks).

Three properties of that re-key are load-bearing.

**One writer at a time.** clash and the hooks all edit `sessions.json`, and
an atomic rename makes a write whole, not serialized: two writers that read
the same version lose one's change. Every writer — clash's registry
(`hooks/registry.rs`), this hook's re-key and the OMP extension's — holds
`sessions.json.lock` while it reads, edits and writes (`fs/lock.rs`: created
`O_EXCL`, retried every 20 ms, stale after 30 s, broken after 2 s). The
hook's values reach its Python as arguments, never as program text: a
quote in a path would otherwise be code.

**Which entry.** The payload names the *new* conversation and nothing else, so
the entry is found by `cwd` — and several sessions can share one. The hook
picks the cwd match whose status file (written by this same hook on every
event) was touched most recently, because the session that just ran `/clear`
is the one the user was interacting with; the registry key breaks ties into a
stable answer. Taking the first cwd match instead always re-keyed the same
entry whatever was cleared, handing one session's conversation to another
entry — which then reads as one session vanishing and another gaining a
conversation it never had.

**The lineage is the session.** An entry's key, its `claude_session_id` and
its `previous_ids` are one session at different points in its life, and which
of them a caller holds is an accident of when it was handed the id: a GUI
pane, a workspace ownership list, and a PTY spawned before the `/clear` all
keep older ones. So anything that *finds* a session resolves through the
lineage (`resolve_resume_id`), anything that *suppresses* one covers all of it
(`session_aliases` → the kill guard, the idle status write, `unregister`), and
the refresh pipeline collapses the ids to one row per entry (Phase 5.75 in
`application/session_list.rs`). Each of those was a real bug: matching only the current
ids let a deleted session come back under a sibling id, and listing them
separately put a live session's second row under UNASSIGNED, owned by no
workspace.

## Consequence: sessions clash did not spawn

A `claude` the user started in their own terminal gets no `--settings`, so it
writes no status file. Those rows are the EXTERNAL/wild section: they are
correlated by process scan and their status comes from the transcript tail,
which is what has always driven them. The loss is `prompting` on a session
clash cannot interact with anyway.

## Verifying it works

The positive signal is a status file that moves:

```sh
id=$(uuidgen | tr 'A-Z' 'a-z')
claude -p "say ok" --session-id "$id" \
  --settings ~/.clash/hooks/settings.json
cat ~/.clash/status/"$id"     # → {"status":"idle",...}
```

In the GUI, Settings → Connections → *Agent hooks & tools* says the same
without a terminal: *Claude Code status hooks* is *Working* once a session
reported, *Needs attention* when the script or its settings file is missing
(**Install** writes them again), and the OMP and Hermes rows say whether
their extension and plugin are in place. `clash connections` prints it.

No file means the hooks are not firing. To see which settings files Claude
Code is actually loading — the check that found this bug — run any claude
command with `--debug` and look for the `Watching for changes in setting
files` line.

## OMP sessions

OMP (oh-my-pi, `omp`) has no settings-file hooks; it has an **extension**
event bus. clash's counterpart of the script + settings pair is one
extension it owns outright:

```
~/.clash/hooks/omp-status.js   # written by install_omp_extension, only when its bytes change
```

The daemon **prepends** `-e <that file>` to every `omp` spawn (same
basename rule, same existence guard). Prepended, not appended: a workflow
launch passes its kickoff prompt as the last positional argument, and
anything placed after it could read as message text.

The extension maps omp's events onto the same status vocabulary and writes
the same `status/<id>` files:

| omp event | status |
|---|---|
| `session_start` | `waiting` (omp is at its prompt the moment it starts) |
| `agent_start`, `tool_approval_resolved` | `thinking` |
| `agent_end` (unless `willContinue`) | `waiting` |
| `tool_approval_requested`, `tool_call` of `ask` | `prompting` |
| `tool_result` of `ask` | `thinking` |
| `session_shutdown` | `idle` |

The `ask` rows exist because omp's `ask` tool (the `AskUserQuestion`
equivalent) blocks on the human exactly like a tool approval does — the
prompt queue must not type into it.

**Identity.** omp has no `--session-id`. What it has is `--resume <path>` —
which, since omp 18, refuses a path that does not exist (`Session "<path>"
not found`) instead of materializing one there. clash therefore **seeds**
every OMP session itself: `Agents::fresh` writes omp's own new-session shape
— the fixed-width title slot plus the session header — at
`<omp_dir>/sessions/<bucket>/<timestamp>_<clash-uuid>.jsonl` (bucket = omp's
own cwd encoding, `omp::encode_session_dir_name`), and the spawn resumes it.
The header carries the clash uuid too, so omp's session picker and
`--resume <id-prefix>` agree with the row clash lists. The uuid **suffix of
the file name** is still the session id everywhere: registry key, status
file, wild-scan evidence. The extension derives it from
`sessionManager.getSessionFile()` the same way. Sessions omp creates on its
own (`/new`) follow the same naming with omp's uuid, so the rule holds for
them too.

**Conversation switches.** `/new` and `/resume` inside omp fire
`session_switch` with the previous file. The extension re-keys the registry
entry that answered to the previous id — exactly the shape the Claude
hook's `/clear` branch produces (new key, `claude_session_id` = new id, old
key appended to `previous_ids`) — and bumps the saved name's numeric suffix.
Unlike the Claude hook it does not guess the entry by cwd: the previous file
names it. It takes the same registry lock.

**No resume forks.** `omp --resume <file>` appends to that file, so
`chase_resume_forks` / `heal_registry_forks` skip OMP entries (the registry
records `agent: "omp"`; a missing field reads as Claude, which is what every
older entry is).

## Hermes sessions

Hermes Agent (`hermes`) has a plugin system rather than settings-file hooks,
and its hooks run in its **gateway** — the background process that owns every
session — not in the chat process clash spawns. Two consequences shape the
design: nothing clash puts in the spawn's environment reaches a hook, and a
plugin is global to the Hermes install, so clash cannot add it per spawn.

```
~/.hermes/plugins/clash-status/plugin.yaml    # written by install_hermes_plugin,
~/.hermes/plugins/clash-status/__init__.py    # only when Hermes is installed and the bytes change
```

Hermes loads a user plugin only when `plugins.enabled` in its `config.yaml`
lists it. The file is Hermes's, so clash never edits it; instead
`hooks::ensure_hermes_plugin` (startup, both frontends) runs Hermes's own
`hermes plugins enable clash-status` on a background thread when the plugin is
in **neither** `plugins.enabled` nor `plugins.disabled` (the pure
`hermes::plugin_state_in`). Hermes writes the config, reloads its gateway, and
asks nothing: consent is prompted only for declared capabilities, and the
manifest declares hooks only. The outcome is read back from the config rather
than trusted from the exit status, and the child is killed after 3 minutes
(Hermes may install its Python dependencies first). `plugins.disabled` is what
`hermes plugins disable` writes, so a plugin the user turned off is never
re-enabled. The GUI shows the command under Settings → Hermes → Hermes binary
when the plugin is disabled or the enable failed; the TUI logs it at startup
when disabled.

| Hermes hook | status |
|---|---|
| `on_session_open` | `waiting` |
| `pre_llm_call`, `post_approval_response`, `on_human_input_resolved` | `thinking` |
| `on_session_end` | `waiting` — Hermes fires it at the end of **every turn** |
| `pre_approval_request`, `on_human_input_request` | `prompting` |
| `on_session_finalize` | `idle` |

Two more hooks write no status. `api_request_error` notes the refused request a
turn stopped on in `~/.clash/limits/<session-id>` (status code, provider,
message, time), leaving out one Hermes is about to send again;
`post_api_request` removes the note once the provider answers. clash decides
whether it was a usage limit (`docs/sessions.md` → *Usage limits*).

When an update of clash changes the plugin, clash has the running gateway load
it (`hermes::reload_plugins`: `reload-plugins` on the gateway's control socket,
what `hermes plugins enable` sends). Nothing restarts and open sessions go on.
With no gateway running, the next one loads it as it starts; a refusal (a Hermes
without that request) is logged with the command to run,
`hermes gateway restart`.

`on_human_input_request` covers Hermes's clarify/sudo/secret prompts, which
block on the human exactly like an approval does. The status does not depend
on the plugin alone: a clarify panel or an approval on screen reads as
`prompting` from the daemon's screen detector too (`screen_prompt`), so the
prompt queue never delivers into one.

**Identity.** Hermes mints its own ids (`local-<hex>`) and stores sessions in
SQLite (`~/.hermes/state.db`, which clash opens read-only — `immutable` when
no `-wal` file exists, because the gateway deletes its WAL files when it exits
and a read-only connection cannot recreate them). clash therefore
names every session it spawns by **title**: `hermes chat -c clash:<clash-id>
--create-if-missing` creates the session on first launch and, on every later
one, resolves the title to the live end of the conversation — so fresh start
and resume are the same argv (`Harness::fresh_args` / `resume_args` in `application::harness::hermes`). The registry key stays
the clash id. A session clash did not name (taken over from a terminal) is
listed under its Hermes id and resumed with `hermes chat --resume <id>`.
clash lists terminal sessions only. Hermes rewrites a `cli` row's `source` to
`local` and keeps where it was created in `created_source`, so a terminal row
is `source = 'cli'`, or `local` with `created_source = 'cli'`
(`hermes::rows_sql`; a store without that column has only the first kind).
The plugin applies the same rule.

**Compression.** A compression ends a session row with `end_reason =
'compression'` and continues the conversation on a child row
(`parent_session_id`). The pure `hermes::conversations` folds each chain into
one listed row — under the clash id when the root's title is `clash:<id>`,
else the root's id — taking the tip by Hermes's own rule (a continuation that
compressed again, then an open one, then the most recent). The plugin walks
the same parent links back to the root to name its status file. Any other
child (a `/branch`) is a conversation of its own.

**No resume forks, no cwd.** Hermes follows its own chain, so
`resolve_latest_conversation` skips Hermes entries like OMP ones. A session
created by title records no cwd in Hermes's store; the registry's cwd fills
the row's project path.

**Wild processes.** `hermes` is a shell launcher that execs `python3 -I -c
'<inline script>' <args>`, so no basename names it in `ps`.
`harness::hermes::hermes_chat_args` recognises the launcher by the line its
inline script ends with and accepts only a chat (bare `hermes` or `chat`):
the gateway and one-off subcommands are not sessions. `-c clash:<id>` names
the clash id, `--resume <id>` a Hermes id.


**A cooked PTY, not a raw one.** The daemon starts Claude Code and OMP on a
raw PTY (`cfmakeraw` before exec), which closes the moment before they set
raw mode themselves. Hermes does not: Rich prints the banner, the tools and
skills box and the welcome lines with bare `\n` before prompt_toolkit takes
the terminal, relying on the terminal's output post-processing (`OPOST`) to
add the `\r`. A raw PTY has `OPOST` off, so every line began where the last
one ended and a new session opened as a staircase. (Once prompt_toolkit runs
it writes `\r\n` itself.) Hermes therefore starts on the default cooked
termios a terminal window gives it; the choice is `Harness::raw_startup`,
carried on every `Launch`.

Workflow sessions on Hermes also get `HERMES_KANBAN_BOARD=clash`: rounds that
split their work run it on Hermes Kanban, on a board clash creates and
dispatches. See `docs/workflows.md` → *An agent's own board*.
