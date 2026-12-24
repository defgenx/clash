# Development

## Building

```bash
cargo build --release           # builds BOTH binaries: clash and clash-gui
./target/release/clash-gui
cargo run -- --debug            # run the TUI with debug-level logging
cargo run -- --data-dir /path/to/test/data   # run against test data
```

A recent stable Rust (1.82+) is required. On Linux the GUI build needs the Tauri
system packages: `libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libxdo-dev`.
The GUI is self-contained: there is no external daemon and no node build step,
since the frontend in `gui/dist/` is vendored and embedded in the binary.

`make install` (or `make install-tui` / `make install-gui`) installs from a
clone; see [Installation](../README.md#installation).

## Tests and lint

```bash
cargo test --all-targets            # Rust tests
node --test "gui/tests/*.test.js"    # GUI frontend tests
cargo clippy -- -D warnings         # Lint (as CI runs it)
cargo fmt --check                   # Formatting
node scripts/gui-shot.mjs check     # GUI rendered in WebKit, no clash (needs Playwright)
```

The last one renders the frontend against a fake backend and fails on page
errors and unstyled buttons; it also takes screenshots
([gui-harness.md](gui-harness.md)).

Some tests read the documentation: `tests/docs_consistency_test.rs` and the
skills tests require README.md and [workflows.md](workflows.md) to keep naming
certain features and every embedded skill.

### Releases

Releases are automatic — push with conventional commits (`feat:`, `fix:`) and
CI handles the rest (`.github/workflows/release.yml`). **A tag exists only with
its release**, so the self-updater never sees a version it cannot download:

1. **Version.** The commits since the newest tag decide the bump (`feat` →
   minor, `fix` → patch, others none).
2. **Build.** Every target is built from the pushed commit with that version
   set in `Cargo.toml` locally (`.github/actions/build`), nothing committed:
   Linux x86_64 and arm64, and both macOS targets in one job — run twice at
   once, on the arm64 pool and the Intel pool (`macos-15-intel`). GitHub's
   macOS arm64 pool is often short and cancels a job no runner takes after
   about 15 minutes; with the Intel build already under way, that costs the
   release nothing. The release takes the arm64 runner's archives when it ran,
   else the Intel runner's, and needs only one of the two.
3. **Tag & Release**, only when all four archives exist: commit
   `chore(release): vX`, push the tag, create the release with the archives
   and `SHA256SUMS.txt`. A failed release withdraws the tag it pushed. Then
   `main` is moved to the release commit; if someone pushed in the meantime it
   stays as is, and the next run starts from the tag.

The last job, **Release verdict**, says whether the version shipped: it passes
(with a notice when the macOS archives are the Intel runner's) or fails naming what
was missing — every release needs Linux x86_64 and arm64 and macOS arm64 and
x86_64.

Runs are serialized (`concurrency: release`), so two never race for a version
or for `main`; a waiting run that a newer push replaces shows as *cancelled*,
and its commits ship with the newer one. A run that failed tags nothing: *Re-run failed jobs*, or let
the next push release its commits too. A tag left without a release (from
before this order) is published with **Actions → Release → Run workflow**
and its name: that builds the tag and releases it, as *Latest* only when it is
newer than the current one.

## Architecture

clash follows **The Elm Architecture** (TEA) with clean architecture layers:

```
User Input → Action → reducer() → (State', Effects) → execute_effects() → draw()
                        (pure)                          (infrastructure IO)
```

| Layer | Purpose |
|-------|---------|
| **Domain** | Entities, port traits — no dependencies |
| **Application** | State, actions, effects, pure reducer, pure workflow/session logic |
| **Adapters** | Input mapping, view rendering |
| **Infrastructure** | Event loop, filesystem, in-process PTY daemon, session refresh, config, hooks, windowing, git/`gh`/forge, skills, self-update, TUI widgets |

The core's files:

- `src/domain/entities.rs` — every domain type, with lenient serde
  (`#[serde(default)]` for missing fields, `#[serde(flatten)]` to keep
  unknown ones). `src/domain/ports.rs` — the `DataRepository` trait, which
  `FsBackend` (`src/infrastructure/fs/backend.rs`) implements over one
  `SessionStore` per agent CLI (`Runtime::store`, [harnesses.md](harnesses.md)).
- `src/application/reducer.rs` — the pure `fn(state, action) → (state,
  effects)`, with no IO; the TUI's business logic lives there.
  `src/application/effects.rs` — abstract effects (`CreateScratchNote`,
  `DaemonKill`, `LoadDiff`…) that carry no file paths: infrastructure turns
  them into real IO. `src/application/actions/mod.rs` — the nested action
  enums (`Nav`, `Table`, `Agent`, `Scratch`, `Keeper`, `Ui`), one sub-reducer
  each.
- `src/infrastructure/app.rs` — the TUI's event loop: it executes effects
  against the `DataRepository` and refreshes sessions through
  `session_refresh` ([sessions.md → Building the list](sessions.md#building-the-list)).
- `src/infrastructure/fs/atomic.rs` — `write_atomic()` writes a temp file
  and renames it over the target, so no reader sees half a file; every file
  mutation goes through it. A symlinked file is written through to its
  target and stays a link (dotfile-managed files keep working).
  `write_atomic_private` is the same for files holding secrets (0600).

Two frontends share that core: the TUI (`src/main.rs`) and the GUI — a Tauri 2
app (`gui/src-tauri`) whose frontend is plain JS in `gui/dist` with its pure
modules tested under `gui/tests`. [CLAUDE.md](../CLAUDE.md) maps every
subsystem.

## Traps

Implementation traps that belong to no user-facing document, grouped by area.
Each one fails silently or far from its cause.

### File watching

- **The GUI has one `RoutedWatcher`** (`src/infrastructure/fs/watcher.rs`) over
  every session store's root, the status files, scratch, workflows and the
  config dir, routing
  each batch to its root by longest-prefix match, so a scratch dir nested
  under the Claude data dir is not also read as a session change. One watcher
  means one debounce window, the one place config-reload bursts coalesce.
  Repointing a directory in Settings calls `rebuild_watcher`, which rebuilds
  it wholesale. Routing runs on the watcher's own thread, never in a spawned
  task: `rebuild_watcher` is called from Tauri's `setup`, on the main thread
  with no Tokio runtime entered, where a `tokio::spawn` aborts the app at
  launch ("there is no reactor running").
- **A watcher can go silent without an error**: a watched directory is
  replaced, the OS drops events, a tree could not be watched at start. So
  `FsWatcher::check` compares each root with the directory it attached to and
  writes `~/.clash/watch/probe`, which the watcher must have reported by the
  next check. The GUI (`watch_the_watcher`) and the TUI (`check_watcher`) check
  every 30 s, and less and less often while it fails (`check_interval`); on a
  failure they rebuild the watcher and read again everything it feeds. A
  restart is logged as `FS watcher restarted: <why>`.
- **Path comparisons must tolerate symlinks.** `notify` reports the path the
  OS resolved, so a root reached through a symlink never prefix-matches its
  configured spelling and every event under it is dropped — the directory
  quietly stops auto-refreshing, with nothing in the log (a `/tmp` HOME on
  macOS, where `/tmp` is `/private/tmp`, turns live config reload off this
  way; so would a dotfile-managed or cloud-synced `Application Support`).
  `RoutedWatcher` watches the configured and the canonical spelling of each
  root (`with_canonical_roots`), and `ConfigHandle::is_config_path` compares
  the resolved parent ([configuration.md → Live reload](configuration.md#live-reload)).

### The in-process daemon

- **Nothing blocking runs on an async worker.** The daemon runs in-process, on
  the frontend's Tokio runtime, so a `std::process::Command` inside
  `tokio::spawn` holds a worker for as long as the command takes and the
  daemon's client handlers starve behind it. The wild scan's `ps`/`lsof` can
  take ~17 s on a loaded Mac (`lsof` without `-n -P` is ~8 s per PID), which
  pushes a `create_session` past the client's 10 s reply timeout and breaks
  every attach after it; the scan runs on the blocking pool through
  `process_scan::scan_wild_processes_since`, shared by both frontends.
- **Replies are paired with requests purely by order** (`DaemonClient`,
  `daemon/client.rs`). So a request always replies exactly once or never
  (`Input`/`Resize` log their failures instead of sending an unsolicited
  `Error`), `DaemonClient` skips the late reply of every request it gave up on
  (`stale_replies`), and every event that answers a request must be classified
  as a reply by `is_reply` — an exhaustive match, so a new event variant
  cannot compile unclassified. An unclassified reply goes to the output stream
  and its request times out at 10 s while the unit tests, which stub the
  daemon, pass — a `Screen` missing from it leaves the phone's session screen
  never loading.
- **Input only queues.** `PtySession::write_input` hands bytes to a
  per-session thread writing to the non-blocking master, so a child that stops
  reading fills its own queue instead of holding the sessions lock. An
  attached client is sent `Exited` (with the exit code) once its session is
  reaped.
- **PTY fds are close-on-exec.** `openpty` returns inheritable fds; a master
  inherited by any later child keeps its PTY alive, so the agent never gets
  the SIGHUP the quit and crash paths rely on and sessions outlive clash.
  Pinned by `a_session_child_dies_when_its_master_closes_despite_later_sessions`.
  The graceful kill sends `/exit` + **CR**: omp reads LF as Ctrl+J (a newline
  in its input) and never submits it.
- **Every process clash starts is waited for, or started through
  `detached::spawn_reaped`.** Dropping a `std::process::Child` does not reap
  it, so a fire-and-forget spawn (a notification's `osascript`, `open` for a
  link, an IDE or terminal launcher) leaves a zombie for the life of the GUI —
  over days enough to fill the per-user process limit, until the Mac cannot
  fork at all (`fork failed: resource temporarily unavailable`).
  `every_spawn_is_waited_or_reaped` fails any new `.spawn()` outside the files
  whose callers wait themselves.

### Attach

- The TUI attaches by suspending itself — dropping its event loop (and with it
  crossterm's `EventStream`) and leaving the alternate screen — then running
  `attach_loop` (`windowing/attach.rs`) against the daemon's PTY, and takes
  the terminal back on detach.
- The attach loop reads `/dev/tty`, not fd 0, so it never races crossterm's
  reader thread; the standalone `clash attach` sets raw mode with
  `nix::sys::termios`, never crossterm, so that reader is never started.
- The `/dev/tty` reader waits with `select()` and a stop flag, and
  `attach_loop` awaits it before returning. A blocking `read` in
  `spawn_blocking` cannot be aborted: it outlives the detach and swallows the
  first keystroke meant for the TUI. `poll()` is no substitute on macOS, which
  does not support it on tty devices (it reports them ready and the read then
  blocks).
- Ctrl+B detaches in three encodings: raw `0x02`, Kitty CSI u
  (`ESC[98;5u`) and xterm modifyOtherKeys (`ESC[27;5;98~`, iTerm2's).
- Sessions opened in an external pane (`o`/`O`, `windowing::terminal_spawn`)
  are tracked in memory only (`externally_opened`, the `⊞` prefix);
  `clash attach <id>` probes the live `daemon-<pid>.sock` files and connects
  to the instance that owns the session ([tui.md](tui.md#opening-sessions-externally)).

### Rust

- `lib.rs` declares the four layers (`pub mod`) and `main.rs` uses them from
  the lib crate (`use clash::{…}`), so they compile once and code only the GUI
  calls needs no `allow(dead_code)`.
- The `notify-debouncer-full` error type is
  `notify_debouncer_full::notify::Error`, not `notify::Error`.
- A raw string containing `"#` (a hex colour in JSON) needs `r##"…"##`.

### Tauri and WKWebView

- Tauri 2's frontend APIs are permission-gated:
  `gui/src-tauri/capabilities/default.json` must grant `core:default` (which
  includes `core:event:allow-listen`), or every `listen()` fails as a silent
  unhandled rejection — session attention, workflow changes and launch stages
  all arrive that way.
- wry's WKWebView implements no native `alert`/`confirm`/`prompt` (they are
  silent no-ops): use `uiConfirm`/`uiPrompt`/`uiAlert` from
  `gui/dist/app/core.js`.
- In-page HTML5 drag-and-drop (the scratch tree's move-by-drag:
  `buildNoteRow`/`wireNoteDropTarget`/`moveNote` in `gui/dist/app/notes.js`,
  `#notes-list` as the root target, calling `move_scratch` directly) fires only
  with `"dragDropEnabled": false` in `tauri.conf.json`. Tauri 2 defaults it to
  `true`, which registers the native file-drop handler that swallows
  `dragstart`/`dragover`/`drop` — the drag code runs and nothing ever lands.
  Turning it off is safe because clash consumes no native file-drop events (a
  file dropped on a terminal arrives as DOM `File`s; [gui.md → Terminals](gui.md#terminals)).
- The bare-binary WKWebView's `localStorage` is not reliably persisted, so
  durable GUI state goes through `save_gui_state`/`load_gui_state` to
  `gui-state.json` (atomic write) in clash's app-support dir.
- A mermaid syntax error must never reach `<body>`: by default mermaid draws a
  "Syntax error in text" bomb into the document body, below the whole app, and
  leaves its staging nodes there when `render` throws. `renderMermaidIn`
  (`gui/dist/app/details.js`) sets `suppressErrorRendering`, checks
  `mermaid.parse(…, { suppressErrors: true })` first (a bad fence stays
  visible as marked code) and removes `<body>`-level strays in a `finally`;
  pinned in `gui/tests/app_source.test.js`.

### The desktop frontend

- **clash ships no macOS menu bar, so no Edit menu dispatches ⌘C/⌘X/⌘V/⌘A to
  a text field**: ⌘A does not select and ⌘C copies nothing. The capture-phase
  document listener `handleInputClipboard` (`gui/dist/app/font-picker.js`;
  capture, because every dialog's keydown handler calls `stopPropagation()`)
  implements the four against the backend clipboard, skipping xterm's
  `.xterm-helper-textarea`. A field marked `data-paste-files` (the
  Conversation composer) first asks `clipboard_files` for the pasteboard's
  files or image, which arrive as a `clash-paste-files` event, since text alone
  loses a pasted screenshot. A real Edit menu is not the fix: a menu-level Copy
  claims ⌘C app-wide and preempts xterm's `attachCustomKeyEventHandler`,
  whose canvas selection a native Copy cannot read. All copying goes through
  `copyText()`: `navigator.clipboard` is often absent in the bare WKWebView,
  where `navigator.clipboard?.writeText(…)` fails silently.
- **WebKit's own right-click menu is suppressed** by a capture-phase
  `contextmenu` → `preventDefault` beside `handleInputClipboard` (its Reload,
  AutoFill and Inspect are not clash's). Capture, because a dozen handlers call
  `stopPropagation`; `preventDefault` stops no handler, so `showContextMenu`
  and xterm's right-click still work.
- **Forward delete would type a glyph.** fn+⌫ / Suppr reaches a field as
  U+F728 (`NSDeleteFunctionKey`), which the field inserts with nothing mapping
  it to `deleteForward:`. `handleFieldForwardDelete` (capture-phase) deletes
  by the pure `forwardDeleteRange` (`gui/dist/field-keys.js`; ⌥ a word, ⌘ to
  the end of the line), and a capture-phase `beforeinput` guard drops any text
  made only of the U+F700–U+F8FF function-key block (Home, End, F-keys).
  Home/End move nothing by themselves either: `handleFieldLineEdge` moves the
  caret by the pure `lineEdgeSelection` (line edge; ⌘/Ctrl the field edge; ⇧
  selects).
- **Never select-all in an `<input>` on `focus`.** mousedown focuses before
  the pointer settles, so the mouseup collapses the selection to a caret and a
  drag has nothing to extend: the field cannot be selected by hand. Set a flag
  on mousedown and select in `mouseup` (a click selects all, a drag keeps the
  drag, Tab still selects all).
- **`renderPanes()` blurs the focused element** — it detaches every open
  tab's element to re-append it into fresh pane divs — so a repaint must never
  answer a click that changed nothing, or a text field in a view tab is
  focused and blurred by the same click (xterm hides this by re-focusing
  itself). `pane.onclick` returns early when the pane is already focused, and
  `renderPanes` hands focus back to the element of the pane that still holds
  it, so a real pane switch does not drag focus back. A watcher-driven rebuild
  has the same trap: `rebuildViewTab` (from `rebuildOpenWorkflowTabs`) leaves
  a tab alone while one of its text fields has focus or a comment composer
  holds a draft, and shows a *changed on disk — refresh* banner instead —
  without the banner within 3 s of clash's own meta write (`wfSelfWriteAt`).
  The per-item settings save rebuilds nothing: nothing there derives from the
  values being edited, and a rebuild would land after `change` moved focus to
  the next field.
- **A scrim dismisses on mousedown + mouseup, never `click`.** `click` fires
  on the nearest common ancestor, so a drag-select in a dialog field released
  past the box edge targets the scrim and cancels the dialog mid-edit. Every
  scrim (the `.dialog-backdrop` builders, the new-session modal, the tour)
  goes through `wireBackdropDismiss()`; a dialog wiring its own `onclick`
  fails `gui/tests/app_source.test.js`, and the guard is pinned in
  `gui/tests/backdrop_dismiss.test.js`.
- **Every `<button>` is styled.** One with no class, or only `primary`, takes
  the zero-specificity `:where(button:not([class]), button[class="primary"])`
  baseline at the top of `style.css`; a class on a button must be styled
  (`gui/tests/wf_decisions.test.js` pins the baseline).
- **Every async action button goes through `busyButton()`** (`spinButton()`
  for icon buttons), wired centrally in `renderWfActions`'s `add()`. The
  click-lock matters: a second click on an in-flight *Create draft PR* opens a
  second PR.
- **The wiring is `gui/dist/app/*.js`**, one file per area: classic scripts
  sharing one global scope, loaded in `index.html`'s order (`core.js` first,
  `boot.js` last). A function is hoisted only within its own file, so a
  file's top-level code may call only what it or an earlier file declares —
  otherwise the webview throws at load and the window stays blank.
  `gui/tests/app_parts.test.js` loads every part in order against a stub
  window and fails on that, and on a part `index.html` does not list; tests
  read the parts joined in load order through `gui/tests/app-src.js`. A new
  area is a new file plus its `<script>` line.
- **`frontend booted: …`** is logged to clash.log at the end of the boot IIFE
  (`dlog` → `gui_log`). A release WKWebView has no visible console, so without
  that line a boot-time JS error looks like a healthy log and a blank window;
  it is the line to grep for when smoke-testing.

### Process environment

- **PTY children get blanks filled, never values overridden.**
  `TERM=xterm-256color` and `COLORTERM=truecolor` only when `TERM` is missing
  or `dumb` (a Finder or Dock launch inherits launchd's bare environment), so
  agents keep a real terminal's colours. `LC_CTYPE` (`UTF-8` on macOS, else
  `C.UTF-8`, the pure `default_lc_ctype` in `daemon/session.rs`) only when
  `LC_ALL`, `LC_CTYPE` and `LANG` are all unset: under the `C` locale the
  child misdecodes multibyte UTF-8 *on input* (a pasted `—` becomes `‚Äî`)
  while output looks fine. It is set before the `env_vars` loop, so a repo
  config's locale still wins.
- **`PATH`**: a Finder or Dock launch has no `~/.local/bin`, so spawning
  `claude` fails with ENOENT. Both binaries call
  `env_path::adopt_login_shell_path()` at startup: it asks the user's
  interactive login shell (rc-file exports included) with a 3 s timeout, falls
  back to well-known bin dirs, and does nothing when `PATH` already holds
  home-relative entries (a launch from a shell).
- **`HOME=<dir> clash-gui`** isolates everything clash writes
  (`Config::clash_data_dir`, `dirs::data_dir`), but not WKWebView's
  `localStorage`, which resolves the real home: `loadWorkspaces` falls back to
  it when gui-state.json is absent, so an isolated instance can read the real
  settings blob. Keep `<dir>` short: the Unix sockets live under
  `<dir>/Library/Application Support/clash/`, and a socket path past 104 bytes
  fails to bind (the daemon's too); a symlink to a deep folder works.
