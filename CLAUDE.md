# CLAUDE.md — clash Project Guide

## What is clash?

Terminal UI (and Tauri desktop app) for managing agent sessions (Claude Code, OMP, Hermes), workflows, keepers and teams. Built in Rust with ratatui.

## Quick Commands

```bash
cargo build --release      # Build
cargo test                 # Run all tests (unit + integration)
cargo run -- --data-dir /path/to/test/data  # Run with test data
cargo run -- --debug       # Run with debug-level logging
```

## Before Pushing

**Always run format and linter before every push:**

```bash
cargo fmt                  # Auto-format code
cargo clippy               # Run linter
```

CI runs `cargo fmt --check` and `cargo clippy` — pushes will fail if either has issues.

clash ships for macOS **and Linux**, and CI runs on Linux, where everything behind
`cfg(target_os = "macos")` compiles out — a constant or import used only there is
dead code to Linux clippy, invisible on a Mac. Before pushing a change that touches
platform code, run `scripts/linux-check.sh` (CI's checks in a Linux container via
Docker). A feature that cannot work on Linux must say so there, not fail silently.

## Documentation Rules

Every change **must** keep documentation in sync:

1. **README.md and `docs/`** — The README is the short entry point (GUI first, TUI second); the reference lives in `docs/` (index: `docs/README.md`). Update keybindings and features in `docs/gui.md` / `docs/tui.md`, workflow behaviour in `docs/workflows-guide.md` (user side) and `docs/workflows.md` (agent contract), settings in `docs/config-file.md`, and the README only when a headline feature changes.
2. **Guided tour** (`src/adapters/tui/widgets/tour.rs`) — Every new user-facing command or keybinding must be added to the appropriate tour step.
3. **Help overlay** (`src/adapters/tui/widgets/help_overlay.rs`) — Every new keybinding or command must appear in the `?` help screen (global, context, or commands section).

If a PR adds a keybinding but doesn't update all three, it is incomplete.

## Architecture: Clean Architecture (strict layers)

```
Infrastructure → Adapters → Application → Domain
(outer)                                   (inner)
```

**Dependencies point inward only.** Inner layers never import from outer layers.

### Layer Map

| Layer | Path | Purpose | May depend on |
|-------|------|---------|---------------|
| **Domain** | `src/domain/` | Entities (`Session`, `Subagent`, `ConversationMessage`, `ScratchNote`, `Preset`) and the `DataRepository` port trait | Nothing |
| **Application** | `src/application/` | `AppState`, `Action` enums, `Effect` enum, pure `reducer`, `NavigationStack` | Domain |
| **Adapters** | `src/adapters/` | `input.rs` (KeyEvent→Action), `renderer.rs` (State→Frame), `views/` (TableView/DetailView impls), `tui/` (widgets, theme, layout) | Application, Domain |
| **Infrastructure** | `src/infrastructure/` | `app.rs` (event loop), `fs/` (FsBackend, atomic writes, watcher), `tui/terminal_reset.rs`, `windowing/` (pane/tab/window spawning, standalone attach client), `config/` (schema, layers, migrations, write path), `error.rs`, `event.rs` | All layers |

### Key Files

- **Core** — `domain/entities.rs` (lenient serde), `domain/ports.rs` (`DataRepository`, implemented by `fs/backend.rs`'s `FsBackend` over one `SessionStore` per agent CLI), `application/reducer.rs` (pure), `effects.rs` (no paths), `actions/mod.rs` (nested enums), `infrastructure/app.rs` (TUI loop). (docs/development.md → *Architecture*)
- `fs/atomic.rs` — every file mutation goes through `write_atomic()` (`_private` for secrets); symlinks are written through. (docs/development.md → *Architecture*)
- **Session refresh** — `infrastructure::session_refresh` gathers, the pure `session_list::build_session_list()` builds, `merge_sessions` merges. (docs/sessions.md → *Building the list*)
- `application/prompt_queue.rs` — follow-ups, pure; both frontends drain through `session_ops::deliver_follow_ups`. Never while `Prompting`, control bytes stripped at enqueue, a failed write dropped: each pinned by a test. (docs/gui.md → *Queued follow-ups*)
- **Files panel** — `application::explorer` / `infrastructure::explorer`, `gui/dist/files.js`, `file-edit.js`, `file-search.js`. A save with a stale `stamp` is refused `changed-on-disk:`; polled, never watched; `files_smoke.test.js` fails an unlisted function. (docs/gui.md → *Files*)
- **Diff viewer** — `gui/dist/diff-view.js` + `app/diff-viewer.js`; every argv from `git::DiffTarget`/`diff_args`, revisions through `valid_rev`. (docs/gui.md → *Diff viewer*)
- **Conversation** — `activity::parse_transcript`, `get_session_turns`; the view `gui/dist/conv-view.js` is shared with the phone and reaches its page only via `ConvView.HOST`. A command needs a `CONV_ROUTES` entry, and the view may call no desktop-only global (both tested). (docs/gui.md → *Conversation and subagents*)
- **Search and saved prompts** — `Runtime::search` per harness over pure `application::conversation_search`; `application::saved_prompts` in `prompts.json`; the phone and the desktop share `gui/dist/conv-search.js` and `DiffView.fileBodyHtml`. (docs/gui.md → *Search all conversations*, *Saved prompts*)
- **Prompting** — per-CLI behaviour only in `AgentConsole` (`console(kind)`); decisions pure in `conversation_input`; writes via `gui/src-tauri/src/conversation.rs` → `write_session_input`, stamping `InputLog`. (docs/gui.md → *Prompting*)
- **Design mode** — `design_pick.js` + `design_mode.rs`, pure `application::design_pick`; `sendPickedElement` pastes, never Enter (source test). (docs/gui.md → *Design mode*)
- **Agents in the browser** — `clash browser`/`clash browser mcp` → `browser-<pid>.sock`; pure `application::browser_agent`, app `browser_agent.rs` (`Page` enum: WebKit or `chrome.rs`), tools in the isolated world, all scripts via `page_js`. (docs/gui.md → *Agents in the browser*)
- **Harnesses** — `harness::of` / `infrastructure::harness::of` are the only `AgentKind` matches; `no_code_outside_the_harnesses_names_an_agent` and `agents.test.js` fail per-agent code elsewhere. (docs/harnesses.md)
- `src/infrastructure/agent.rs` — `Agents` builds every session's command line (`fresh`, `relaunch(_with)`); never spawn an agent around it, and pass `launch.raw_startup` (Hermes needs a cooked PTY; `agent_spawns_take_raw_startup_from_the_launch` pins it). OMP's and Hermes's identity, status extension/plugin and skills: (docs/hooks.md → *OMP sessions*, *Hermes sessions*; docs/harnesses.md).
- **Remote instances** — server `gui/src-tauri/src/remote.rs`, pure `application::remote`, model `gui/dist/remote-model.js`, page `gui/dist/remote/` (every script it loads must compile, pinned by a test). Every action route goes through `refuse` (token, setting, target) then the desktop's own command; `/api/state` only reads the GUI caches, never rebuilds them (source test); the page carries no colour of its own (test). (docs/remote.md → *Security model*, *API*, *Where the code is*)
- **Keepers** — one engine for both frontends, `infrastructure::keeper_driver` (`KeeperDriver::tick` over `KeeperHost`), pure rules `application::keeper`. Where clash posts lives in `keepers-private/`, outside the agent-writable folder; never let a keeper post or delete itself (`REVIEW_POSTS`, `CLEAN_COMMANDS` are checked by tests). (docs/keepers.md → *What clash enforces*, *Code map*)
- **Connections** — pure `application::connections`, checks `infrastructure::connections` (every subprocess through `run_bounded`), model `gui/dist/connections.js`. Cards are static `data-conn` rows in `index.html` (search and `settings_modal.test.js` read them), except agent cards, which each harness brings. (docs/gui.md → *Connections*)
- **Skills page** — pure `application::skill_admin`, disk `infrastructure::skill_admin`, commands `gui/src-tauri/src/skills.rs`, page `gui/dist/app/skills.js`. Nothing deletes a skill: off moves it to `skills-off/`; clash's own are only restored, plugins' only copied (`allowed`, mirrored by `skillActions`). (docs/gui.md → *Skills*)
- **Insights** — pure `application::insights`, IO `infrastructure::insights`, GUI `gui/src-tauri/src/insights.rs`. A new clash prompt generator must be recognised by `clash_origin` (`every_clash_generator_is_recognised`); the analyst must never be hidden from the sidebar (`clashSessionClaims`). (docs/insights.md)
- **Resources** — `gui/src-tauri/src/resources.rs`, pure `application::{resources, disk_space}`, frontend `gui/dist/resources.js` + `app/resources.js`. One sampler (`resLive`) feeds pill, dialog and Inspector — no view polls on its own; scan state is module-level `diskScan` (test); each `BUILD_DIRS` entry needs a `CLEAN_COMMANDS` rule (test). (docs/gui.md → *Resources and disk space*)
- **Teams** — clash's own engine (`teams.enabled`): presets `application::teams` / `infrastructure::teams`, runs `application::team_run` / `infrastructure::team_runs` (`TeamDriver`, ticked after the follow-up queue and keepers). Per-agent differences go in `Harness`, never in teams; no launcher may turn on Claude Code's agent teams (source test in `agent.rs`). (docs/teams.md)
- `src/infrastructure/windowing/` — `terminal_spawn.rs` (detection, layout, spawning) and `attach.rs` (`attach_loop`, `clash attach`: `/dev/tty` + `nix` termios, so crossterm's reader never starts). (docs/tui.md → *Opening sessions externally*)

## Core Pattern: TEA (The Elm Architecture)

```
User Input → Event → handle_key() → Action
                                      ↓
                            reducer::reduce()  ← pure, no IO
                                      ↓
                            (State', Vec<Effect>)
                                      ↓
                            execute_effects()  ← infrastructure IO
                                      ↓
                            renderer::draw()   ← reads state, draws frame
```

The reducer **never** touches the filesystem, network, or terminal. It returns `Effect` values that the infrastructure layer executes.

## Data model and workflows

- **Files.** clash reads Claude Code's `~/.claude/projects/` and, read-only, `teams/` + `tasks/`; its own files live only in `~/.clash/` (`Config::clash_data_dir`, "`<clash data>`" below), never under `~/.claude`, and the old `~/.claude/clash/` is never read (docs/data.md).
- **Config** is the layered `config.toml` (defaults ← user ← restricted repo `.clash/config.toml` ← `CLASH_*`); unknown sections such as `[keymap]` survive a save (docs/config-file.md, docs/configuration.md).
- **Scratches**: the file is the note; `ScratchNote` is a listing view keyed by its root-relative `id`, every path goes through `sanitize_component`/`sanitize_rel_path`, and `visible_scratch_indices` is shared by the reducer and both renderers. The TUI goes through `ScratchAction`/effects, the GUI calls the Tauri commands directly (docs/data.md → *Scratches*).
- **Workflows** (`<workflows_root>/<project>/<slug>/`, the path is the identity): domain `src/domain/workflow.rs` behind `WorkflowRepository`, pure logic `application::workflow`, GUI commands `gui/src-tauri/src/workflows.rs`. URLs are parsed only by `application::forge_url` (the frontend reads `prNames`); only the primary PR moves the status (`status_after_pr_refresh`); `refresh_workflow_pr` writes meta only on change; every mutating command seeds the `AttentionLedger`, so only agent writes notify (docs/workflows.md → *Layout*, *PR integration*).
- **Embedded skills** are templates in `SKILLS`, and a test pins each one's name in workflows.md and the README. `sync_unattended` asks nothing and stamps the fingerprint only when nothing is left to ask; only a hand edit asks; every installer takes the `AgentKind` it writes for (docs/workflows.md → *Embedded skills*).
- **Applying a review** has one mechanism: `applyReview` calls `workflow_request_changes`, never a direct plan edit. A round is pending while `meta.appliedReviewKey` ≠ its `<target>:<round>` (docs/workflows.md → *Agent review rounds*).
- **Rounds are numbered per target** (`next_review_round`, read from `agent-review.md`): the heading's first word is contractual, and rounds are looked up by position (`roundFindingsAt`), never by number (same section).
- **Draft PRs**: never gate a round on the PR's state; GitHub refuses a review on a draft, so the reviewer posts a comment there (same section).
- **Several PRs**: every PR action asks for a set through `pickPrScope` (`gui/dist/wf-pr-scope.js`); the mutating commands take URLs checked by `select_prs`; only the primary advances the status; `wfPrMenu` calls the buttons' own functions (docs/workflows.md → *Per-PR action scope*).
- **PR stacks** are derived on each refresh by `order_stack`, never stored; everything reads `WorkflowItem.prStack` (docs/workflows.md → *PR stacks*).
- **An open PR thread** is one whose last word is not the viewer's reply: `count_unanswered_review_comments` and the reviewer skill must agree, and replies go through the `/replies` endpoint (docs/workflows.md → *Agent review rounds*).
- **Moving by hand** is `rewind_workflow_item`, checked against `move_targets`/`rewind_targets`. Only `wfMoveTo` may call it, after stashing the agent, and `pr-draft` always keeps a way forward; source tests pin both (docs/workflows.md → *Status ownership*).
- **Explainers** judge nothing, park nothing and never write `meta.json`: recorded in `explainers.json`, finished when their round lands in `agent-review.md`, so every "latest round" reader skips explanation rounds and skills append with one shell append. Trees are derived by `application::explain_tree`; dives append nothing. Ask `ReviewTarget::explains()`/`isExplainTarget`, never one variant; old `blueprint`/`structure` spellings are read, never written; the drawing iframe is `sandbox="allow-same-origin"` with no scripts. (docs/workflows.md → *Explain rounds*, *Drill-down explanations*, *Parallel rounds*)
- **Drift** (`⇄ Compare plan vs changes`) is a reviewer, deliberately not `explains()`; plan amendments are never pasted into a fix round (`roundFindingsAt`, `pendingReviewRound`). Document tabs share `WF_DOC_PAIRS`. (docs/workflows.md → *Drift rounds*)
- **A verdict** is how `clash-pr-review` ends (`self-review` target, `publishes()` forces `pr-comments`, `no-pr:` refused before spawn). (docs/workflows.md → *Verdict rounds*)
- **Waves**: one item, a branch per wave (`waves::wave_branch`), schedule in `application::waves`; `plan_wave_scope` must run before the worktree exists, and every kickoff on a waved item carries a wave clause. Sign-off seals (`approve_workflow_waves`). (docs/workflows.md → *Waves*)
- **Removal** (`wfRemoveItems`, `remove_workflow_item`) asks before each cleanup (pure `cleanup_targets`: never the checkout, a review-only branch, the base or a trunk), removes the worktree first and keeps the item if that fails; **worktree cleanup** is one verdict (`application::worktree_cleanup::verdict`) for three callers, and branches are never touched. (docs/workflows.md → *Removing an item*, *Worktree cleanup*)
- **Workspace items** find their repositories (`workspace::discover`), never store them. (docs/workflows.md → *Workspace items*)
- **💬 Discuss…** parks nothing and writes no meta (`discussion_prompt`, `discussion_moves`). (docs/workflows.md → *Discussions*)
- **Decisions** sync from `handoff.md` into clash-only `decisions.json` under one process lock; ids are never reused. (docs/workflows.md → *Decisions*)
- **Jev** can hold a step back, never start one; answers are read from `jev.json` only. (docs/workflows.md → *Jev*)
- **Queue/swarms**: `meta.drive`/`after`/`swarm`, `wfDispatch`; a source test pins that nothing there approves code, flips a PR or posts. (docs/workflows.md → *Queue, dependencies and swarms*)
- **Next step**: `wfNextStep` (`gui/dist/wf-next.js`) can recommend only a rendered `data-act` button or a check; agents' `Next:` only where clash's checks are silent; `REVIEW_LOOP_LIMIT` and `WF_AUTOPILOT_BUDGET` stop loops. (docs/workflows.md → *Next-step assist*)
- **Check runs**: every judging/explaining pass goes through `run.json` and `application::workflow_run::reconcile`; mark a pass `launching` before its spawn and claim the apply (`workflow_run_begin_apply`) before `workflow_request_changes`. Acting on a round needs its `Apply: yes` and the run's auto-apply, through `wfRecordAndRevise`. (docs/workflows.md → *Check runs*, *Agent review rounds*)
- **Plan history** (`record_plan_version`, `plan-history/`) keeps one version per iteration, upserted; Plan and ◫ Revisions are two tabs, and a test pins that every `renderWf*View` is dispatched. (docs/workflows.md → *The change-request note is a prompt*)
- **Change requests** (`wfComposeChangeRequest`, pure `wf-compose.js`) all go through `workflow_request_changes` (snapshot → `review.md` → one meta write); `update_workflow_status` takes no note. A `vm` test checks `wf-compose.js` publishes every global the app calls. (same section)
- **Change-round phase** is `change_round_phase` / `changeRoundPhase`, recorded as `meta.phase`; a source test forbids launching on a hardcoded `"revise"`. (docs/workflows.md → *Which phase a change round runs in*)
- **Review rounds** are a side-trip returning to `meta.review.returnStatus`; gate on `status == reviewing`, never on `meta.review` (never cleared). Reviewers spawn via `spawn_item_session`; PR-identity errors (`no-pr:`, `pr-number-unknown:`) go through `wfPrRecovery`, pinned by a test. (docs/workflows.md → *Agent review rounds*, *PR integration*)
- **Launching**: write meta, then spawn, then roll back on failure; `GuiState.launching` + `LaunchClaim` refuse a second launch; `agent_alive` graces `AGENT_LAUNCH_GRACE_MS`. Every `launch-stage` the Rust emits needs a `case` in `launchStageLine`, which a source test checks. (docs/workflows.md → *Launching an agent*)

## Conventions

- **No IO in the reducer.** Effects are the only way the reducer communicates with the outside world.
- **Atomic writes everywhere.** Use `write_atomic()` for any file mutation to prevent corruption during concurrent access.
- **Lenient serde on all domain types.** Never fail on unknown/missing fields — use defaults and capture extras.
- **Each view is a trait impl.** `TableView` for list screens, `DetailView` for detail screens. Generic widgets in `adapters/tui/widgets/` render them.
- **Nested action enums.** `Action::Scratch(ScratchAction::Move { .. })`, not flat variants. Each domain has its own sub-reducer.
- **Tests alongside code.** Unit tests in `#[cfg(test)]` modules within each file. Integration tests in `tests/`.

## Clean Architecture Principles

These rules must be followed on every change:

- **One core, two frontends.** Any feature must be implementable by both the TUI and the GUI (modulo genuine platform limits): business logic and persistence go through the shared core (`DataRepository`, effects, `session_list`), never duplicated in `gui/src-tauri/src/main.rs` or the TUI adapters. If a frontend needs a capability, add it to the port/effect layer first.
- **Infrastructure does not own business logic.** `backend.rs` loads and returns data — it does not sort, filter, or transform for presentation. Sorting, filtering, and display formatting belong in the Application or Adapter layers.
- **Computed display fields use `#[serde(skip)]`.** Fields derived at runtime (e.g., `worktree_project`) that are never in the on-disk JSON must use `#[serde(skip)]`, not `#[serde(default)]`. Follow the `repo_config` precedent.
- **Pure functions for testability.** When logic parses strings, formats output, or makes decisions, extract it into a pure function (no IO) and test it directly. Filesystem-touching wrappers should be thin. Example: `application::worktree::parse_gitdir_content()` (pure) is wrapped by `FsBackend::detect_worktree()` (reads the file).
- **Domain port traits stay minimal.** Never leak infrastructure concerns (filesystem paths, watcher events, cache hints) into `DataRepository`. If the infrastructure layer needs an optimization API (e.g., cache invalidation), put it on the concrete struct (`FsBackend`), not the trait.
- **No dead code.** Do not leave unused functions, imports, or fields. If trait obligations force methods that are never called through the generic path (e.g., `SessionsTable::row()` — needed by `TableView` but bypassed by `render_sessions_table()`), document why with a comment.
- **DRY display helpers.** When the same formatting logic is needed in multiple views, create a single helper function (e.g., `worktree_display()`) rather than repeating the pattern at each call site.
- **Stable session ordering.** Sessions are sorted by section (Active/Pending/Done/Fail) then alphabetically by name inside `session_list::build_session_list()`. The backend returns unsorted data; sorting happens in the pure pipeline before atomic swap. Selection is stabilized by ID across refreshes.
- **Shadow-swap session refresh.** The session refresh pipeline builds a complete new session list in a staging `Vec<Session>` without touching `store.sessions`, then swaps atomically. If daemon IPC fails, running daemon-only sessions are preserved from the previous cycle. This prevents flickering.
- **Delta subagent reloading.** `refresh_changed_subagents()` only reloads subagents for sessions whose status or subagent_count changed since the last refresh, avoiding N disk reads per refresh cycle.
- **Cache transparency.** A store's session cache and its invalidation (`FsBackend::invalidate_session_cache`, driven by the FS watcher, per-session granularity via `classify_project_change`) stay off the `DataRepository` trait (docs/sessions.md → *Session cache*).

## Testing

- **Unit tests** (inline): reducer actions, serde parsing, navigation, input handling, atomic writes, CLI commands
- **Integration tests** (`tests/`): `data_layer_test.rs` (fixtures → DataRepository), `full_cycle_test.rs` (action→state→effect cycles), `keeper_engine_test.rs` (`KeeperDriver::tick` end to end over a fake host; its own binary because it moves `HOME` to a temp dir)
- **Test fixtures** (`tests/fixtures/`): workflow items (a sample item with a history round, a malformed one)
- **TestDataDir helper** (`tests/helpers/test_data_dir.rs`): copies fixtures to a temp dir for isolated tests

## Common Tasks

### Adding a new view
1. Create `src/adapters/views/my_view.rs` — impl `TableView` or `DetailView`
2. Add variant to `ViewKind` enum in `src/adapters/views/mod.rs`
3. Add navigation action in `src/application/actions/navigation.rs`
4. Handle in `renderer.rs` draw dispatch
5. Add keybinding in `input.rs`

### Adding a new action
1. Add variant to the appropriate action enum in `src/application/actions/`
2. Handle in `src/application/reducer.rs` — return appropriate `Effect`s
3. Map keyboard input in `src/adapters/input.rs`

### Adding a new effect
1. Add variant to `Effect` enum in `src/application/effects.rs`
2. Handle execution in `src/infrastructure/app.rs` `execute_effects()`

## Dependencies

Key crates: `ratatui` (TUI), `crossterm` (terminal events, TUI raw mode), `nix` (termios for attach raw mode, PTY), `tokio` (async), `serde`/`serde_json` (data), `notify-debouncer-full` (FS watching), `clap` (CLI args), `color-eyre`/`thiserror` (errors), `tui-input` (text input widget), `chrono` (timestamps), `fuzzy-matcher` (filter mode).

## Gotchas

- **Status hooks ride `claude --settings`**, appended in `PtySession::spawn` (`with_hook_settings`) only when the hooks file exists; never register them in a settings file clash does not own — a missed registration pins rows at `starting` silently (docs/hooks.md → *How registration works*).
- **Workflow models are re-applied on every relaunch** (`Agents::with_workflow_models` via `relaunch_with`, keyed on the entry's `workflow: true`); `--resume` keeps no flags or env, so a pin set only at first spawn is lost (docs/workflows.md → *Lead and subagents*).
- **Never write a `meta.json` copy held across an `.await`**: re-read with `reload_meta`/`fresh_meta` after the last await, or a slow `gh` call undoes an agent's or launch's write; a source test enforces it (docs/workflows.md → *Writing `meta.json` from clash*).
- **Config is read through `ConfigHandle`, never an owned `Config`**; writes go through `set_json`/`reset_values` (GUI only, under `config.toml.lock`, blocked while the file does not parse). A setting is one `PROPS` row in `config/schema.rs`; the 7 shared keys never go in the GUI blob (docs/configuration.md).
- **`via` (`agent` | `clash`) is one setting per outside tool and the routes never substitute**: `clash` without credentials disables the destination (`shareDestination`); secrets are write-only over IPC (docs/workflows.md → *Sharing*).
- **Watchers:** the GUI has one `RoutedWatcher`, routed on its own thread (no Tokio runtime in `setup`); compare watched paths through symlinks, or a root silently stops refreshing; both frontends check theirs with `FsWatcher::check` and rebuild it when it goes silent (docs/development.md → *Traps*).
- **Never block an async worker**: the daemon shares the frontend's runtime, so subprocesses go to the blocking pool (a slow `ps`/`lsof` otherwise times out attaches). Replies pair with requests by order — reply once or never, and classify every answering event in `is_reply` (docs/development.md → *Traps*).
- **Every spawned process is waited for or goes through `detached::spawn_reaped`** (zombies end in `fork failed`); PTY fds are close-on-exec, or sessions outlive clash (docs/development.md → *Traps*).
- **Attach** reads `/dev/tty` with `select()` + a stop flag (not fd 0, not `poll()`, never crossterm in `clash attach`); Ctrl+B has three encodings (docs/development.md → *Traps*, docs/tui.md).
- `lib.rs` declares the layers, `main.rs` uses `clash::…`; the watcher error is `notify_debouncer_full::notify::Error`; a raw string holding `"#` needs `r##"…"##`; `--debug` shows `DEBUG` in the header.
- **Tauri/WKWebView:** `core:default` in `capabilities/default.json` or every `listen()` fails silently; no native `alert`/`confirm` (use `uiConfirm`…); `dragDropEnabled: false` or in-page drops never land; durable state goes to `gui-state.json`, not `localStorage` (docs/development.md → *Traps*).
- A dropped file has no path: `wireTerminalDrop` types `text/uri-list` paths or a `save_dropped_file` copy (docs/gui.md → *Terminals*). A mermaid error must never reach `<body>` (`renderMermaidIn`).
- **Never stream data through tauri events** — WebKit keeps every event's script; terminal output is pulled (`PtyOutbox` → `pty_drain`) (docs/gui.md → *Terminal output*).
- **To see the GUI, run `node scripts/gui-shot.mjs shot|check`, never clash**; a boot command needs an answer in `gui/harness/fake-tauri.js` (docs/gui-harness.md).
- **Inbox** is the pure fold in `attention.js`; compare stamps through `parseStamp`, count `inboxActiveRows()`, keep snoozes top-level in gui-state.json (docs/gui.md → *Attention inbox*).
- **Item tab:** both views come from one `subViews` list, and More ▾ clicks the bar's real buttons — never re-implement an action (docs/workflows-guide.md). The WORKFLOWS header has no refresh; built-in actions live in Settings → Tools (docs/gui.md → *The WORKFLOWS header*).
- **Sidebar layouts go through the adapter** (`sidebarShow`/`sidebarToggle`/`sidebarCollapse`/`syncSidebarRail`, pure `layout.js`); `state.wfOpen` etc. stay the one "expanded" answer; a source test fails a bypass; `syncBrowserWebviews` stands down while `overlayOut()` (docs/gui.md → *Layouts*).
- **Tours** share `runTour`; seen flags are top-level `tour.*` in gui-state.json, never in the settings blob (docs/gui.md, intro).
- **Native browser webviews paint over all DOM**: every dialog/menu calls `hideBrowserWebviews()` on open and `fitAll()` on close (z-index cannot help) and bounds add `browser_coord_offset()`; never `Webview::url()` (panics before first navigation), build every tab with `browser_builder`, no `data:` URLs (`docs/gui.md` → *Browser and links*).
- **No Edit menu**: clipboard keys, forward delete, Home/End and the right-click menu are capture-phase handlers (`handleInputClipboard` & co); copy only via `copyText()` (`docs/development.md` → *The desktop frontend*).
- **Focus traps**: never select-all on `focus`; `renderPanes()` blurs focus, so never repaint on a click that changed nothing; scrims dismiss only via `wireBackdropDismiss()` (mousedown + mouseup) (same section).
- Every `<button>` is styled, every async action goes through `busyButton()` (a double click opens two PRs) (same section).
- PTY children get `TERM`/`COLORTERM`/`LC_CTYPE` only where unset, both binaries adopt the login shell's `PATH`, and `HOME=<dir>` isolates disk but not localStorage (keep `<dir>` short for sockets) (`docs/development.md` → *Process environment*).
- `claude --resume` forks into a new transcript: resume through `resolve_latest_conversation` + `record_resumed_conversation`, never bare `resolve_resume_id` (`docs/sessions.md` → *Resume forks*).
- **Persisted conversation ids must be resolved forward**, panes and ownership together (`gui/dist/ws-ownership.js`); a launch belongs to the workspace it was clicked in (`openSession(…, { home })`); every tab has one owner (`enforceTabOwnership`) (`docs/gui.md` → *Workspaces*).
- **One registry entry is one row, keeping the daemon's PTY id** (`collapse_registry_aliases`); anything suppressing a session covers its whole lineage (`registry::session_aliases`), or a deleted session comes back (`docs/sessions.md` → *One registry entry, one row*).
- **Session-list pipeline rules** in `session_list.rs`: transcript-less registry rows need a voucher, liveness is decided last (`demote_unbacked_sessions`), preservation never covers wild or hook-idle rows, `load_sessions` must return freshly scanned projects, and both frontends `merge_sessions` (`docs/sessions.md` → *Building the list*).
- **Quit/restart**: every exit route stashes (`Exit` too: AppKit's quit skips `ExitRequested`); the stash runs once, claimed before the first await; deadlines use `mpsc::recv_timeout`, never Tokio; `restart_app` relaunches itself, never `AppHandle::restart()`; the Restart button awaits `flushWorkspaces()`; self-update canonicalizes symlinks. An update's restart is run by the *old* binary (`docs/gui.md` → *Quitting and restarting*).
- Wild processes map to a conversation by argv/fd, else `latest_session_for_cwd` (`docs/sessions.md` → *Wild sessions*); clash.log rotation: `docs/data.md`.
- **xterm**: ⌥-composed characters are sent by the key handler via `send_input`; `macOptionClickForcesSelection` makes ⌥-drag select; `.pane { overflow: hidden }` stops the last row spilling out; WebGL is reacquired then falls back to the DOM renderer (`docs/gui.md` → *Terminals*).
- Reload is `reload_session` (kill, wait for the PTY to die) then `openSession`; the TUI's `R` never uses `TerminateProcess`, whose `idle` lands on the restarted process (`docs/gui.md` → *Sessions*).
- **Panes**: `w.panes` (flat) and `w.layout` (split tree, `gui/dist/pane-layout.js`) change together; the drag is pointer-driven, not HTML5 DnD (`docs/gui.md` → *Split panes*).
- **Every link goes through `openLink`/`openLinks`**; a direct `openBrowserTab(<url>)` bypasses the link setting and fails `gui/tests/open_link.test.js` (`docs/gui.md` → *Browser and links*).
- **Themes, settings, fonts**: `THEMES` drives CSS and `TERM_THEME` together, and no rule hardcodes a colour; a setting is index.html row + `applyWorkspacesData` + `syncSettingsUi` + one bind call, terminal options also in `new Terminal({…})` (xterm ignores typos) (`docs/gui.md` → *Settings*).
- **`gui/dist/app/*.js` share one scope in `index.html` order**: top-level code may only call earlier files, or the window is blank (`gui/tests/app_parts.test.js`); `frontend booted:` in clash.log is the boot signal (`docs/development.md` → *The desktop frontend*).

A change to what the GUI or TUI looks like (layout, theme, a new or restyled view) is not pushed when its checks pass: first show it to me (a screenshot of the running app, or the mock-up you proposed) and wait for my go. Changes with no visible effect still follow the global rule and are pushed without asking.
