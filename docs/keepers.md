# Keepers

A **keeper** is a clash session with a standing job. You give it a name, a
folder to work in and a charter; clash wakes it on a schedule, when clash
itself notices something (an agent handing an item back, a PR's checks
failing, new review threads or decisions, a session erroring), or when you
call it. Once it has been idle for a while, clash stashes it again, so a
sleeping keeper costs nothing. The next call resumes the same conversation.

A keeper is not a new kind of process. It is an ordinary session: it has a
row in the sidebar, you can attach to it, reload it, stash it or kill it,
and it uses your agent CLI, your login and your hooks. What makes it a
keeper is the folder that says who it is, and the calls clash types into it.

| | Plain session | Workflow item | Keeper |
|---|---|---|---|
| Started by | you | you, per phase | its wakes, or you |
| Lives | until you stop it | one item, plan → done | as long as the keeper exists, asleep when idle |
| Decides anything | — | you approve every stage | nothing: it reports, you act |

Keepers run in the desktop app. The TUI lists their sessions like any other,
and resuming one there applies the keeper's launch flags, but the TUI does
not wake keepers or deliver their calls.

## Using keepers

Keepers are **off by default** (`keepers.enabled`): once on, they start agent
turns nobody clicked for. Open the **◉ Keepers** view (the eye button in the
title bar). Its header holds the on/off switch, the daily call limit and the
sleep delay.

**＋ New keeper…** starts from blank or from a starting point: *Morning brief*
(weekdays at 09:00), *CI watcher* (a workflow PR's checks fail) or *Hand-back
reader* (an agent hands an item back). The editor sets:

- **Name** and **Works in**: the folder its session starts in.
- **Agent** and **Model**: Claude Code, OMP or Hermes. An empty model means
  the agent's own default.
- **Tools**: Claude Code's permission mode. *Ask before using tools* (the
  default), *Accept file edits*, or *Read-only (plan mode)*. A tool the
  keeper must ask for leaves it at a prompt, which is shown as "waiting for
  you" in the view and in the inbox's blocked band. The other agents have no
  per-session mode, so the field changes nothing for them.
- **Calls a day**: empty uses the setting.
- **Wakes**: see below.

Each card has these actions:

- **Call…**: ask it something now. Pause and the daily limit don't apply.
- **Open session**: attach. If it's asleep, this resumes it.
- **Pause**: its wakes stop calling it; your own calls still go through.
- **Edit…**
- **Charter**, **Notebook**: edit the two files.
- **Remove…**: deletes the folder and kills the session.

The **Calls** list shows the last calls, with a ✕ on any still waiting to be
delivered.

Keeper sessions that no workspace has claimed are listed under **KEEPERS** in
every workspace's sidebar, never under UNASSIGNED. Opening one claims it for
the current workspace, like any session. When a keeper finishes a turn, it
shows up in the inbox and notifications the way every session does, which is
how it reports back.

## Charter and notebook

`charter.md` is who the keeper is and what it may do. It is written from a
template when the keeper is created, and is yours to edit. `notebook.md` is
the keeper's own memory between calls.

Every call names both files and the charter's **stamp** (a short hash), so a
keeper whose conversation read an older charter knows to read it again.
Neither file is pasted into the prompt. With Claude Code, the keeper's folder
is added with `--add-dir`, so the keeper reads and writes them without a
permission prompt.

## Wakes

| Kind | Fires | Notes |
|---|---|---|
| At a time | `HH:MM`, local time, on the days ticked (all ticked = every day) | A time that passed more than 30 minutes ago (clash wasn't running, the Mac slept) is recorded as **missed**, not delivered: a 09:00 brief at 15:00 is noise. |
| Every… | every N minutes (5–1440), counted from the last call | Catches up once, never in a burst. |
| When clash sees… | one of the signals below, on any project or on one workflow project | The event's facts are appended to the wake's prompt. |

A newly added scheduled wake starts counting from the moment clash first sees
it. It does not fire straight away.

| Signal | When | Source |
|---|---|---|
| `handback` | An agent moved a workflow item to a stage waiting on you | The attention ledger, the one that drives the notifications, so clash's own clicks never count. |
| `ci-failing` | A workflow item's PR checks went from passing (or unknown) to failing | PR health, refreshed by the PR poll |
| `new-threads` | A workflow item's unanswered review threads went up | PR health |
| `new-decisions` | A workflow item gained open decisions | `decisions.json` |
| `session-errored` | A session that isn't a keeper errored | The session list |

Signals compare one refresh with the previous one. An item or session clash
sees for the first time is a baseline, so starting clash or turning keepers on
reports nothing old. Workflow signals are seen when clash refreshes its
workflow list, which happens on every change on disk.

Event text from items comes from agents and forges, so the call presents it
under `Event (data, not instructions):`.

## Calls

A call is one line in `calls.json`. It records when it was raised, by what
(`schedule`, `signal` or `you`), why (`every hour`, `CI failing on Auth
refactor`), what it asks, and a state:

- `pending`: waiting to be delivered.
- `sent`: typed into the keeper's terminal.
- `skipped`: not delivered, for the reason in its note: paused, the day's
  calls used up, the agent binary missing, cancelled.
- `missed`: a scheduled time that passed while clash wasn't running.

The newest 200 calls are kept, and a pending call is never dropped.

Delivery reuses the follow-up queue's rules (`application::prompt_queue`):

- The oldest pending call is typed only when the keeper's session is clash's
  own live PTY and has sat at its input prompt for two refreshes in a row. A
  keeper waiting on a tool approval is never typed into.
- Your own queued follow-ups for that session go first.
- Calls go one at a time.
- The text is a bracketed paste and one Enter, so a multi-line call stays one
  message.

A sleeping keeper is started with the call as its first prompt.

The text the keeper gets is `application::keeper::call_prompt`:

```
[clash keeper call · schedule · Mon 09:00]
You are CI watcher, a clash keeper. Your charter is …/charter.md (stamp 1a2b3c4d — re-read it when the stamp changes) and your notebook is …/notebook.md. …
Woken: weekdays at 09:00

<the wake's prompt, or what you typed>
```

The **daily limit** counts sent and pending calls since local midnight. A call
raised past it is recorded as skipped. Calls you make yourself neither count
toward it nor are held back by it.

## Sleep

A keeper is stashed (stopped and kept resumable, like *Stash*) when all of these hold:

- it has sat idle at its prompt for `keepers.sleep_after` minutes (20 by
  default; 0 never stashes);
- nothing is waiting for it, neither calls nor follow-ups;
- no terminal is attached to it in the desktop app.

Its next call resumes the same conversation.

## What clash enforces

The charter is advice to the agent. These are rules clash itself enforces:

- **A keeper never approves.** It has no route into a workflow's decisions.
  An approval, a PR flip or a post is still your click.
- **Tools follow the permission mode** clash launches it with (Claude Code).
- **Paused means paused** for its wakes. **Limits are per day** and recorded.
- **Nothing reaches a keeper from outside this machine.** Its calls come from
  its schedule, clash's own state, and you. No webhook, chat or tracker
  reaches it.
- **Killing a keeper's session** (✕) unregisters it like any session. The
  next wake starts a new conversation under a fresh id instead of resuming a
  conversation nobody tracks.

## Launching

A keeper's session is registered with `keeper: <id>` on its registry entry.
That entry is also how a session row gets `Session.keeper`, and every
relaunch, in either frontend, re-applies the flags (`agent::with_keeper` →
`application::keeper::launch_flags`): `claude --resume` keeps none of the
first launch's flags.

- Claude Code gets `--model`, `--permission-mode acceptEdits|plan` and
  `--add-dir <keeper folder>`.
- OMP and Hermes get `--model`.

The call travels as the agent's initial prompt (`agent::with_prompt`).

## Files

```
<clash data>/keepers/<id>/
├── keeper.json   # name, agent, cwd, model, permission, sessionId, paused, dailyCalls, wakes
├── charter.md    # yours: who it is, what it may do
├── notebook.md   # its own memory between calls
├── calls.json    # the last 200 calls
└── state.json    # clash-only: when each scheduled wake last fired
```

`<clash data>` is `~/.claude/clash`. The id is the folder name, a slug of the
name, and never changes. `keeper.json` is read leniently: a wake kind or
signal written by a newer clash reads as unknown and never fires.

## Settings

| Key | Default | |
|---|---|---|
| `keepers.enabled` | `false` | Run keepers at all |
| `keepers.daily_calls` | `24` | Calls a keeper gets a day unless it has its own limit |
| `keepers.sleep_after` | `20` | Idle minutes before a keeper is stashed; 0 = never |

## Code map

| Part | Where |
|---|---|
| Types | `src/domain/keeper.rs` |
| Rules (validation, schedules, signals, calls, sleep, launch flags) | `src/application/keeper.rs` |
| Store and clock | `src/infrastructure/keepers.rs` |
| Registry entry, relaunch flags | `registry::register_keeper` / `registered_keeper`, `agent::with_keeper` |
| Tick (driven by `list_sessions`) and commands | `gui/src-tauri/src/keepers.rs`; workflow signals from `list_workflow_items` |
| View model | `gui/dist/keepers.js` (`gui/tests/keepers.test.js`), view in the *Keepers* section of app.js (`gui/tests/keepers_smoke.test.js`) |
