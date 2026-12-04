//! clash GUI — cmux-style desktop client (experimental).
//!
//! Self-contained: the PTY session manager (`DaemonServer`) runs in-process,
//! exactly like the TUI. The webview is just another frontend over the same
//! core: session listing reuses `session_refresh`, terminal IO reuses the
//! daemon protocol (`DaemonClient` over the in-process Unix socket).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use clash::domain::entities::Session;
use clash::domain::ports::WorkflowRepository;
use clash::infrastructure::config::{Config, ConfigHandle};
use clash::infrastructure::daemon::client::DaemonClient;
use clash::infrastructure::daemon::protocol::Event;
use clash::infrastructure::daemon::server::DaemonServer;
use clash::infrastructure::detached::spawn_reaped;
use clash::infrastructure::fs::backend::{encode_project_dir, FsBackend};
use clash::infrastructure::session_refresh;
use tauri::{Emitter, Manager, State};

mod jev;
mod keepers;
mod keepers_outside;
mod pty_outbox;
mod remote;
mod tunnel;
mod workflows;

/// Shared backend state for all Tauri commands.
struct GuiState {
    backend: FsBackend,
    /// The shared config view. A handle, not an owned `Config`, so a live
    /// reload (an external edit, another instance, the Settings panel) is seen
    /// by every reader at once — and so `claude_bin` and the custom IDE list
    /// have exactly one source of truth instead of a cached copy each.
    config: ConfigHandle,
    /// The displayed session list — merged in place on every refresh, and the
    /// merge's own input. Cloned out as the command's answer.
    previous: Mutex<Vec<Session>>,
    /// Consecutive refreshes each session has been missing from the freshly
    /// built list, so a row that misses a cycle (a failed scan, a daemon
    /// hiccup) waits instead of blinking out of the sidebar. The TUI's
    /// counter, kept here for the same `merge_sessions` call.
    missing_streaks: Mutex<HashMap<String, u8>>,
    /// Last seen status per session — attention-transition detection.
    prev_statuses: Mutex<HashMap<String, clash::domain::entities::SessionStatus>>,
    /// Control-plane client (list/kill). Separate from attach clients so a
    /// streaming attach never blocks a list request.
    control: tokio::sync::Mutex<DaemonClient>,
    /// Set by whoever quit-stashes first, so the stash runs **once** per
    /// process. Three routes reach it — the window's `CloseRequested`, the
    /// app's `ExitRequested` (⌘Q, the Dock, a logout, and the exit
    /// `restart_app` requests) and `restart_app` itself — and on a window
    /// close the first two both fire.
    ///
    /// It earned its keep when `restart_app` still called
    /// `AppHandle::restart()`: off the main thread that parks its caller in
    /// `sleep(Duration::MAX)` forever, and the park held a Tokio worker with
    /// the runtime's IO/time driver, so a second stash on the `ExitRequested`
    /// it triggered blocked the event loop on its first await — the app froze
    /// with no way out but `kill`. clash no longer calls `restart()` (see
    /// `restart_app`), but the flag stays: a second stash is still a second
    /// kill-and-poll over sessions that are already gone.
    stashed: std::sync::atomic::AtomicBool,
    /// One streaming client per attached session.
    attached: tokio::sync::Mutex<HashMap<String, DaemonClient>>,
    /// Latest wild-process scan snapshot (background task, same scan the
    /// TUI runs). Read into `RefreshInput.wild_processes` on each refresh.
    wild_processes_rx:
        tokio::sync::watch::Receiver<Vec<clash::infrastructure::process_scan::WildProcess>>,
    /// Sessions killed via the GUI, with a per-refresh age counter — the
    /// GUI equivalent of the TUI's `recently_removed`. A dying claude
    /// keeps being reported by the daemon (until /exit→SIGTERM→SIGKILL
    /// lands and the 5s reaper sweeps) and by the wild scan (until its
    /// next tick), so `build_session_list` would re-admit the row; worse,
    /// once re-admitted into `previous` as running, the empty-daemon
    /// "hiccup" preservation keeps it alive forever. Entries are filtered
    /// out of `list_sessions` results and expire after
    /// `RECENTLY_REMOVED_TTL` refresh cycles.
    recently_removed: Mutex<HashMap<String, u8>>,
    /// Native desktop notifications on session attention (GUI setting,
    /// pushed by the frontend at boot and on toggle).
    notify_enabled: std::sync::atomic::AtomicBool,
    /// One watcher over every directory the GUI cares about — sessions,
    /// scratch, workflows and the config dir — routed back per root.
    ///
    /// Was three separate `FsWatcher`s with three independent debounce windows;
    /// adding config would have made it four. Rebuilt (not supplemented) when a
    /// watched directory is repointed in Settings.
    watcher: Mutex<Option<clash::infrastructure::fs::watcher::RoutedWatcher>>,
    /// Workflow attention-transition ledger: `observe` on every list, and
    /// every mutating workflow command pre-seeds it via `record_local_write`
    /// so the user is never notified about their own click.
    attention: Mutex<clash::application::workflow::AttentionLedger>,
    /// In-memory PR-refresh throttle per item (epoch ms of the last gh call)
    /// — keeps concurrent viewports from stacking gh subprocesses, without
    /// persisting a timestamp on every poll (which would churn the watcher).
    pr_checked: Mutex<HashMap<(String, String), i64>>,
    /// Per item, why each PR failed its last refresh (URL → error).
    pr_errors: Mutex<HashMap<(String, String), std::collections::BTreeMap<String, String>>>,
    /// Detected forge per repo directory. Detection is one local `git
    /// remote get-url` subprocess; the PR poll resolves a forge every 30s per
    /// visible item, so the answer is cached (a repo's origin host does not
    /// change mid-session; repointing `workflows.forge` bypasses the cache
    /// entirely since overrides never consult it).
    forge_cache: Mutex<HashMap<String, clash::domain::forge::ForgeKind>>,
    /// Follow-up prompts waiting for their session to go idle. In-memory and
    /// per instance, like the TUI's: the queue belongs to the same process as
    /// the daemon holding the PTY it will be written to.
    prompt_queue: Mutex<clash::application::prompt_queue::PromptQueue>,
    /// Terminal output and exits waiting for the frontend's `pty_drain`.
    pty_outbox: std::sync::Arc<pty_outbox::PtyOutbox>,
    /// Workflow items (`<project>/<slug>`) with an agent launch in flight.
    ///
    /// A first launch creates the item's worktree, which is a full checkout —
    /// three quarters of a minute on a large repository — and the frontend's
    /// per-button click-lock does not survive the action bar being rebuilt
    /// under it. So the refusal has to live here: two agents on one item means
    /// two sessions editing the same files, which is precisely what the
    /// phase-ownership split forbids, and the second one silently overwrites
    /// the first's `sessionId` in meta — orphaning a running agent nothing can
    /// reach.
    launching: Mutex<std::collections::HashSet<String>>,
    /// Items (`<project>/<slug>`) whose worktrees this process already
    /// cleaned up on reaching `done` (`sweep_done_worktrees`), with when to
    /// check again a worktree kept for a running session; an item leaves the
    /// map when it leaves `done`, so a reopened item is cleaned again.
    done_cleaned: Mutex<std::collections::HashMap<String, Option<std::time::Instant>>>,
    /// The workflow list the frontend was last given — what the phone
    /// remote's API serves, so a phone poll never rebuilds it (`remote.rs`).
    last_workflows: Mutex<Vec<clash::domain::workflow::WorkflowItem>>,
    /// The keeper engine (`clash::infrastructure::keeper_driver`), made on
    /// the first tick; a tick still running is skipped, not queued.
    keepers: tokio::sync::Mutex<Option<clash::infrastructure::keeper_driver::KeeperDriver>>,
    /// Workflow-signal digests the keepers compare against.
    keeper_watch: Mutex<clash::infrastructure::keeper_driver::WorkflowWatch>,
}

impl GuiState {
    /// The configured `claude` binary, cloned — callers spawn across an await,
    /// so the lock must never be held past this call.
    /// The `claude` binary to spawn with. Read live, so repointing it in
    /// Settings affects the next spawn; already-running sessions keep the
    /// process they started with.
    fn claude_bin(&self) -> String {
        self.config.get().general.claude_bin
    }

    /// Every agent CLI's binary and data dirs, read live like `claude_bin`.
    fn agents(&self) -> clash::infrastructure::agent::Agents {
        let mut agents = clash::infrastructure::agent::Agents::from_config(&self.config.get());
        agents.claude_projects_dir = self.backend.projects_dir();
        agents
    }

    /// Custom IDE entries from config.toml, merged into editor detection.
    fn config_ides(&self) -> Vec<clash::infrastructure::config::IdeEntry> {
        self.config.get().ides
    }

    /// The forge for a repo directory: the `workflows.forge` override when
    /// set, else detected from the origin remote (cached per directory). The
    /// cache-miss path runs one local `git remote get-url` synchronously —
    /// milliseconds, no network — off the cache lock and with the async
    /// worker handed back (`block_in_place`), so this stays a plain method.
    pub(crate) fn forge_for_dir(
        &self,
        dir: &str,
    ) -> std::sync::Arc<dyn clash::domain::forge::Forge> {
        use clash::domain::forge::ForgeKind;
        let kind = match self.config.get().workflows.forge.as_str() {
            "github" => ForgeKind::GitHub,
            "none" => ForgeKind::None,
            _ => {
                let cached = self.forge_cache.lock().unwrap().get(dir).copied();
                cached.unwrap_or_else(|| {
                    // One local `git` per directory: off the lock, and with
                    // the async worker handed back while it runs.
                    let detect = || clash::infrastructure::forge::detect(std::path::Path::new(dir));
                    let multi = tokio::runtime::Handle::try_current().is_ok_and(|h| {
                        h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread
                    });
                    let kind = if multi {
                        tokio::task::block_in_place(detect)
                    } else {
                        detect()
                    };
                    self.forge_cache
                        .lock()
                        .unwrap()
                        .insert(dir.to_string(), kind);
                    kind
                })
            }
        };
        clash::infrastructure::forge::forge_of(kind)
    }
}

/// Refresh cycles a killed session stays filtered from `list_sessions`.
/// Must outlive the worst-case dying window: 3s /exit grace + 3s SIGTERM
/// grace + 5s daemon reaper + a wild-scan tick ≈ 12s. At the frontend's
/// 2s poll cadence, 10 cycles ≈ 20s.
const RECENTLY_REMOVED_TTL: u8 = 10;

/// Fire a native desktop notification. Uses platform tools that work from a
/// bare (unbundled) binary: `osascript` on macOS, `notify-send` on Linux.
fn native_notify(title: &str, body: &str) {
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            body.replace('\\', "").replace('"', "'"),
            title.replace('\\', "").replace('"', "'")
        );
        let _ = spawn_reaped(
            std::process::Command::new("osascript")
                .args(["-e", &script])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
        );
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = spawn_reaped(
            std::process::Command::new("notify-send")
                .args([title, body])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
        );
    }
}

/// Payload for `prompt-delivered` events: a queued follow-up just went to a
/// session's PTY (or failed to). The frontend toasts it and repaints the
/// per-row queue counts.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PromptDelivered {
    session_id: String,
    name: String,
    text: String,
    remaining: usize,
    error: Option<String>,
}

/// Payload for `session-attention` events (sidebar unread badges).
#[derive(Clone, serde::Serialize)]
struct SessionAttention {
    session_id: String,
    name: String,
}

/// Full session list via the same pipeline the TUI uses
/// (disk + registry + hooks + daemon, merged and sorted by section).
///
/// Also detects attention transitions (→ Prompting/Waiting/Errored): fires a
/// desktop notification when the window is unfocused — cmux-style suppression
/// when you're already looking at the app — and always emits
/// `session-attention` so the sidebar can badge the row.
#[tauri::command]
async fn list_sessions(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
) -> Result<Vec<Session>, String> {
    // The disk half reads hundreds of transcripts, status and name files; on
    // an async worker it would stall the in-process daemon's PTY traffic.
    let gather = app.clone();
    let disk = tauri::async_runtime::spawn_blocking(move || {
        let state = gather.state::<GuiState>();
        let registry = clash::infrastructure::hooks::registry::load();
        session_refresh::gather_sync_input(&state.backend, &[], registry)
    })
    .await
    .map_err(|e| format!("session scan failed: {e}"))?;
    let previous = state.previous.lock().unwrap().clone();
    let mut input = session_refresh::RefreshInput {
        previous_sessions: &previous,
        ..disk
    };
    {
        let mut control = state.control.lock().await;
        ensure_connected(&mut control).await;
        input.daemon_infos = session_refresh::gather_daemon_input(&mut control).await;
    }
    input.wild_processes = state.wild_processes_rx.borrow().clone();
    let mut sessions = session_refresh::build_session_list(&input);

    // Drop freshly killed sessions the pipeline re-admitted (dying daemon
    // process, stale wild-scan snapshot), and age out the guard entries.
    let killed: std::collections::HashSet<String> = {
        let mut removed = state.recently_removed.lock().unwrap();
        if removed.is_empty() {
            std::collections::HashSet::new()
        } else {
            sessions.retain(|s| !removed.contains_key(&s.id));
            removed.values_mut().for_each(|v| *v = v.saturating_add(1));
            removed.retain(|_, age| *age <= RECENTLY_REMOVED_TTL);
            removed.keys().cloned().collect()
        }
    };

    // Merge into the displayed list rather than replacing it — the same
    // stage the TUI runs. A session absent from one cycle keeps its row
    // until it has been missing `MISSING_STREAK_THRESHOLD` times, and a
    // cycle that produced incomplete data (a project re-scanned mid-write
    // loses its summary and branch) doesn't blank those fields.
    let sessions = {
        let mut displayed = state.previous.lock().unwrap();
        let mut streaks = state.missing_streaks.lock().unwrap();
        session_refresh::merge_sessions(&mut displayed, sessions, &mut streaks, &killed);
        displayed.clone()
    };

    // Deliver follow-up prompts that came due. Reads `prev_statuses` while it
    // still holds the *previous* cycle (the attention block below overwrites
    // it), and drops each entry whether or not the write succeeded — a delivery
    // that failed once fails again next tick, and a queue that retries forever
    // is one nobody can see the end of.
    let mut delivered_now = std::collections::HashSet::new();
    {
        use clash::application::prompt_queue;
        let due = {
            let prev = state.prev_statuses.lock().unwrap();
            let q = state.prompt_queue.lock().unwrap();
            q.due(|id| prev.get(id).copied(), &sessions)
        };
        if !due.is_empty() {
            let mut control = state.control.lock().await;
            ensure_connected(&mut control).await;
            for id in due {
                delivered_now.insert(id.clone());
                let next = state
                    .prompt_queue
                    .lock()
                    .unwrap()
                    .pending(&id)
                    .first()
                    .cloned();
                let Some(text) = next else { continue };
                let outcome = control
                    .send_input(&id, &prompt_queue::pty_paste(&text))
                    .await;
                let remaining = {
                    let mut q = state.prompt_queue.lock().unwrap();
                    q.take_next(&id);
                    q.count(&id)
                };
                if let Err(ref e) = outcome {
                    tracing::warn!("follow-up delivery failed for {}: {}", id, e);
                }
                let _ = app.emit(
                    "prompt-delivered",
                    PromptDelivered {
                        session_id: id.clone(),
                        name: sessions
                            .iter()
                            .find(|s| s.id == id)
                            .and_then(|s| s.name.clone())
                            .unwrap_or_else(|| id.chars().take(8).collect()),
                        text,
                        remaining,
                        error: outcome.err().map(|e| e.to_string()),
                    },
                );
            }
        }
    }

    // Keepers: signals, schedules and their calls' delivery, against the
    // statuses of the previous cycle (overwritten just below).
    {
        let prev = state.prev_statuses.lock().unwrap().clone();
        keepers::tick(&app, &state, &sessions, &prev, &delivered_now).await;
    }

    let focused = app
        .get_webview_window("main")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false);
    {
        use clash::domain::entities::SessionStatus;
        let needs_attention = |s: &SessionStatus| {
            matches!(
                s,
                SessionStatus::Prompting | SessionStatus::Waiting | SessionStatus::Errored
            )
        };
        let mut prev_statuses = state.prev_statuses.lock().unwrap();
        for s in &sessions {
            let was = prev_statuses.get(s.id.as_str());
            if needs_attention(&s.status) && was.is_some_and(|w| !needs_attention(w)) {
                let name = s
                    .name
                    .clone()
                    .unwrap_or_else(|| s.id.chars().take(8).collect());
                let _ = app.emit(
                    "session-attention",
                    SessionAttention {
                        session_id: s.id.clone(),
                        name: name.clone(),
                    },
                );
                if !focused
                    && state
                        .notify_enabled
                        .load(std::sync::atomic::Ordering::Relaxed)
                {
                    let what = match s.status {
                        SessionStatus::Errored => "errored",
                        _ => "needs your input",
                    };
                    native_notify(&format!("clash · {}", name), what);
                }
            }
        }
        *prev_statuses = sessions.iter().map(|s| (s.id.clone(), s.status)).collect();
    }

    Ok(sessions)
}

/// Working dir + display name for resuming a Claude session with `--resume`.
/// `claude --resume <id>` only finds the conversation when launched from the
/// session's original project directory; a wrong or empty cwd surfaces to the
/// user as "No conversation found with session ID". Resolve defensively, in
/// order of freshness: the last-known session list, then the hooks registry
/// (clash-spawned sessions record their cwd there), then a fresh disk scan.
fn resume_context(state: &GuiState, session_id: &str) -> (String, Option<String>) {
    let pick = |cwd: Option<String>, project: String| -> Option<String> {
        cwd.filter(|c| !c.is_empty())
            .or(Some(project).filter(|p| !p.is_empty()))
    };
    {
        let prev = state.previous.lock().unwrap();
        if let Some(s) = prev.iter().find(|s| s.id == session_id) {
            if let Some(cwd) = pick(s.cwd.clone(), s.project_path.clone()) {
                return (cwd, s.name.clone());
            }
        }
    }
    let registry = clash::infrastructure::hooks::registry::load();
    if let Some(entry) = registry.get(session_id) {
        if !entry.cwd.is_empty() {
            return (entry.cwd.clone(), Some(entry.name.clone()));
        }
    }
    // Last resort: rebuild the session list straight from disk (no daemon /
    // wild input — just the on-disk record for this session's project dir).
    let input = session_refresh::gather_sync_input(&state.backend, &[], registry);
    if let Some(s) = session_refresh::build_session_list(&input)
        .iter()
        .find(|s| s.id == session_id)
    {
        if let Some(cwd) = pick(s.cwd.clone(), s.project_path.clone()) {
            return (cwd, s.name.clone());
        }
    }
    // Unregistered (killed) but still on disk — e.g. a workflow item reopening
    // the agent it recorded. Re-register it, or the resumed PTY is never listed.
    if let Some(cwd) =
        clash::infrastructure::agent::find_transcript_cwd(&state.backend.projects_dir(), session_id)
    {
        let name = clash::infrastructure::hooks::read_all_session_names(state.backend.base_dir())
            .remove(session_id)
            .unwrap_or_else(|| format!("clash-{}", &session_id[..session_id.len().min(8)]));
        clash::infrastructure::hooks::registry::register(
            session_id,
            &name,
            &cwd,
            None,
            clash::domain::entities::AgentKind::Claude,
            None,
            &Default::default(),
        );
        return (cwd, Some(name));
    }
    (String::new(), None)
}

/// True if a resumable Claude conversation transcript exists on disk for this
/// session. `claude --resume <id>` succeeds only when the `<id>.jsonl` is
/// present and non-empty; without it Claude exits 1. Checks every plausible
/// encoded project dir (resolved cwd plus the last-known session's cwd /
/// project path) to tolerate worktrees and daemon-only sessions.
pub(crate) fn has_resumable_conversation(state: &GuiState, session_id: &str, cwd: &str) -> bool {
    // Canonical-path-aware check shared with the TUI (handles symlinked cwds
    // like /tmp → /private/tmp, which Claude encodes from the resolved path).
    // Covers both the raw and canonicalized encodings of `cwd`.
    let projects = state.backend.projects_dir();
    if clash::infrastructure::agent::claude_transcript_exists(&projects, cwd, session_id) {
        return true;
    }
    // Fall back to dirs derived from the last-known session list (a daemon-only
    // session may record a different cwd / project_path than the one passed in).
    let dirs = project_dir_candidates(state, "", session_id);
    dirs.iter().any(|d| {
        let f = projects.join(d).join(format!("{session_id}.jsonl"));
        std::fs::metadata(&f).map(|m| m.len() > 0).unwrap_or(false)
    })
}

/// Resolve persisted session ids forward to their current conversation id.
/// Used by the frontend at restore time so a workspace pane saved before a
/// `/clear` points at the latest conversation (and matches `list_sessions`)
/// instead of being dropped or resuming a stale snapshot. Unknown ids pass
/// through unchanged.
#[tauri::command]
fn resolve_session_ids(_state: State<'_, GuiState>, ids: Vec<String>) -> Vec<String> {
    let registry = clash::infrastructure::hooks::registry::load();
    ids.into_iter()
        .map(|id| {
            clash::infrastructure::hooks::registry::resolve_resume_id(&registry, &id).unwrap_or(id)
        })
        .collect()
}

/// Attach to a session, spawning it first if it isn't alive in the daemon.
/// Output is streamed to the webview as `pty-output` events.
/// Start session `session_id` in the daemon when it is not running there:
/// resume its latest conversation in its folder, or start it fresh when it
/// has none to resume. `Ok(true)` when it was started, `Ok(false)` when it
/// was already running. The desktop's open and the remote page's *Start*
/// both go through here, so a session is started one way.
pub(crate) async fn start_in_daemon(
    state: &GuiState,
    session_id: &str,
    cols: u16,
    rows: u16,
) -> Result<bool, String> {
    let session_id = session_id.to_string();
    // Is the session already alive in the daemon?
    let alive = {
        let mut control = state.control.lock().await;
        ensure_connected(&mut control).await;
        match control.list_sessions().await {
            Ok(infos) => infos
                .iter()
                .any(|i| i.session_id == session_id && i.is_alive),
            Err(_) => false,
        }
    };

    if alive {
        return Ok(false);
    }
    let mut client = DaemonClient::new(DaemonClient::instance_socket_path());
    client.connect().await.map_err(|e| e.to_string())?;
    {
        // Resume the recorded Claude session in its working directory.
        let (cwd, name) = resume_context(state, &session_id);
        // A persisted id may be stale in two ways: `/clear` re-keyed the
        // registry (lineage recorded by the hook), and `claude --resume`
        // itself forks the conversation into a NEW transcript while hooks
        // keep reporting the old id (no SessionStart carries the new one).
        // Resolve through both — registry lineage, then the on-disk fork
        // chain — so we resume the conversation the user actually left off
        // in, and record the result so the registry stays current.
        //
        // `claude --resume <id>` only works when the conversation transcript
        // exists on disk. A session created with `--session-id` but never
        // messaged (e.g. a fresh tab stashed on quit, then restored) — or a
        // stale id with no surviving transcript — has none, so `--resume`
        // makes Claude exit 1 ("No conversation found") and leaves a dead
        // terminal where Enter does nothing. In that case start the session
        // FRESH under the GUI's id so it behaves like a brand-new session.
        // `Agents::relaunch_with` does all of that, for either agent.
        let launch = {
            let registry = clash::infrastructure::hooks::registry::load();
            state
                .agents()
                .relaunch_with(&registry, &session_id, Some(&cwd), |conv| {
                    has_resumable_conversation(state, conv, &cwd)
                })
        };
        // Clear the stale "idle" hook status so the daemon's Starting/Running
        // status can take effect in reconciliation (same as the TUI's resume).
        clash::infrastructure::hooks::write_session_status(
            state.backend.base_dir(),
            &session_id,
            "starting",
        );
        client
            .create_session(
                &session_id,
                &launch.bin,
                &launch.args,
                if cwd.is_empty() { None } else { Some(&cwd) },
                name,
                cols,
                rows,
                launch.env.clone(),
                launch.raw_startup,
            )
            .await
            .map_err(|e| format!("Failed to spawn session: {}", e))?;
    }
    Ok(true)
}

#[tauri::command]
async fn open_session(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let mut attached = state.attached.lock().await;
    if attached.contains_key(&session_id) {
        return Ok(());
    }

    start_in_daemon(&state, &session_id, cols, rows).await?;
    let mut client = DaemonClient::new(DaemonClient::instance_socket_path());
    client.connect().await.map_err(|e| e.to_string())?;

    client
        .attach(&session_id)
        .await
        .map_err(|e| format!("Failed to attach: {}", e))?;
    let _ = client.resize(&session_id, cols, rows).await;

    // Forward daemon stream events (history replay + live output) to the webview.
    let mut stream_rx = client
        .take_stream_rx()
        .ok_or_else(|| "No stream channel from daemon".to_string())?;
    let sid = session_id.clone();
    // Not an event per chunk: see `pty_outbox` for what that cost.
    let outbox = state.pty_outbox.clone();
    tokio::spawn(async move {
        while let Some(event) = stream_rx.recv().await {
            match event {
                Event::Output { session_id, data } => {
                    if let Ok(bytes) =
                        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &data)
                    {
                        // cmux-style in-band notifications: OSC 9 / OSC 777
                        // escape sequences in the output trigger desktop alerts.
                        if let Some((title, body)) = parse_osc_notification(&bytes) {
                            native_notify(&title, &body);
                            let _ = app.emit(
                                "session-attention",
                                SessionAttention {
                                    session_id: session_id.clone(),
                                    name: title,
                                },
                            );
                        }
                        outbox.push_output(&session_id, &bytes);
                    }
                }
                Event::Exited {
                    session_id,
                    exit_code,
                } => {
                    outbox.push_exited(&session_id, exit_code);
                    break;
                }
                _ => {}
            }
        }
        tracing::debug!("output forwarder for {} ended", sid);
    });

    attached.insert(session_id, client);
    Ok(())
}

/// Terminal output and exits since the last call, in order; waits up to 20s
/// for the first item. The frontend calls it in a loop (`pumpPtyOutput`).
#[tauri::command]
async fn pty_drain(state: State<'_, GuiState>) -> Result<Vec<pty_outbox::PtyItem>, String> {
    Ok(state
        .pty_outbox
        .drain(std::time::Duration::from_secs(20))
        .await)
}

/// Send keyboard input (raw bytes as typed in xterm.js) to a session.
#[tauri::command]
async fn send_input(
    state: State<'_, GuiState>,
    session_id: String,
    text: String,
) -> Result<(), String> {
    let mut attached = state.attached.lock().await;
    let client = attached
        .get_mut(&session_id)
        .ok_or_else(|| "Not attached".to_string())?;
    client
        .send_input(&session_id, text.as_bytes())
        .await
        .map_err(|e| e.to_string())
}

/// Queue a follow-up prompt for a session, delivered when it is next idle at
/// its input prompt (`clash::application::prompt_queue`). Returns how many are
/// now pending for that session.
#[tauri::command]
fn queue_prompt(
    state: State<'_, GuiState>,
    session_id: String,
    text: String,
) -> Result<usize, String> {
    use clash::application::prompt_queue::EnqueueError;
    let mut q = state.prompt_queue.lock().unwrap();
    match q.enqueue(&session_id, &text) {
        Ok(()) => Ok(q.count(&session_id)),
        Err(EnqueueError::Empty) => Err("nothing to queue".to_string()),
        Err(EnqueueError::Full) => Err(format!(
            "queue full ({} follow-ups) — deliver or cancel some first",
            clash::application::prompt_queue::MAX_QUEUED
        )),
    }
}

/// Every pending follow-up, keyed by session id — one call per refresh tick
/// instead of one per row.
#[tauri::command]
fn list_queued_prompts(
    state: State<'_, GuiState>,
) -> std::collections::BTreeMap<String, Vec<String>> {
    state.prompt_queue.lock().unwrap().snapshot()
}

/// Drop one queued follow-up by position. The index comes from a list the
/// caller rendered earlier, so a stale one is an ordinary outcome, not an
/// error: a delivery may have landed in between.
#[tauri::command]
fn cancel_queued_prompt(
    state: State<'_, GuiState>,
    session_id: String,
    index: usize,
) -> Result<usize, String> {
    let mut q = state.prompt_queue.lock().unwrap();
    if !q.remove_at(&session_id, index) {
        return Err("that follow-up is no longer queued".to_string());
    }
    Ok(q.count(&session_id))
}

#[tauri::command]
async fn resize_session(
    state: State<'_, GuiState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let mut attached = state.attached.lock().await;
    let client = attached
        .get_mut(&session_id)
        .ok_or_else(|| "Not attached".to_string())?;
    client
        .resize(&session_id, cols, rows)
        .await
        .map_err(|e| e.to_string())
}

/// Detach from a session (keeps it running in the daemon).
#[tauri::command]
async fn close_session(state: State<'_, GuiState>, session_id: String) -> Result<(), String> {
    let mut attached = state.attached.lock().await;
    if let Some(mut client) = attached.remove(&session_id) {
        let _ = client.detach(&session_id).await;
    }
    Ok(())
}

/// Stash a session: stop its process but keep it resumable (same semantics
/// as the TUI's `s` — daemon kill + hook status "idle"). `wait` returns only
/// once the process is gone, so a caller that repaints from liveness (a
/// workflow item's agent state) doesn't read the dying process as running.
#[tauri::command]
async fn stash_session(
    state: State<'_, GuiState>,
    session_id: String,
    wait: Option<bool>,
) -> Result<(), String> {
    {
        let mut attached = state.attached.lock().await;
        attached.remove(&session_id);
    }
    {
        let mut control = state.control.lock().await;
        ensure_connected(&mut control).await;
        let _ = control.kill_session(&session_id).await;
    }
    if wait == Some(true) {
        wait_until_dead(&state, &session_id).await;
    }
    clash::infrastructure::hooks::write_session_status(
        state.backend.base_dir(),
        &session_id,
        "idle",
    );
    Ok(())
}

/// Kill a session and remove it from the registry (same as the TUI's `x`):
/// unregister, idle status, daemon kill, then process-tree teardown — the
/// wild scan would otherwise re-admit a surviving claude process and the
/// session would pop back into the list.
#[tauri::command]
async fn kill_session(state: State<'_, GuiState>, session_id: String) -> Result<(), String> {
    // Every id this session answers to. The row the user clicked carries one
    // of them, but the refresh pipeline can name the session by another (a
    // PTY spawned before a `/clear` keeps the pre-`/clear` id while the
    // registry has moved on), so a guard on the clicked id alone lets the
    // session reappear under a sibling id — as a brand-new row.
    let aliases = {
        let registry = clash::infrastructure::hooks::registry::load();
        clash::infrastructure::hooks::registry::session_aliases(&registry, &session_id)
    };
    let (worktree, wild_pid) = {
        let mut prev = state.previous.lock().unwrap();
        let s = prev.iter().find(|s| s.id == session_id);
        let extracted = (
            s.and_then(|s| s.worktree.clone()),
            s.and_then(|s| s.wild_pid),
        );
        // Purge from the merge input immediately — a killed session left in
        // `previous` as running gets resurrected by the empty-daemon
        // preservation branch of the refresh pipeline.
        prev.retain(|s| !aliases.contains(&s.id));
        extracted
    };
    {
        let mut removed = state.recently_removed.lock().unwrap();
        for id in &aliases {
            removed.insert(id.clone(), 0);
        }
    }
    {
        let mut attached = state.attached.lock().await;
        attached.remove(&session_id);
    }
    {
        let mut control = state.control.lock().await;
        ensure_connected(&mut control).await;
        let _ = control.kill_session(&session_id).await;
    }
    clash::infrastructure::hooks::registry::unregister(&session_id);
    // Idle now, so the daemon overlay won't re-admit the dying process
    // (`hook_says_idle` guard); re-written after death below in case the
    // dying Claude's Stop hook overwrites it meanwhile. Written for every
    // alias, because the guard is keyed by the id the *daemon* reports.
    for id in &aliases {
        clash::infrastructure::hooks::write_session_status(state.backend.base_dir(), id, "idle");
    }

    let base_dir = state.backend.base_dir().to_path_buf();
    tauri::async_runtime::spawn(async move {
        use clash::infrastructure::app::{
            kill_tmux_session, remove_git_worktree, terminate_claude_process, terminate_pid_if_safe,
        };
        if let Some(pid) = wild_pid {
            terminate_pid_if_safe(pid).await;
        }
        terminate_claude_process(&session_id).await;
        if let Some(wt) = worktree {
            kill_tmux_session(&wt).await;
            remove_git_worktree(&wt).await;
        }
        // After the process is dead, force idle so a dying Claude's Stop
        // hook can't strand the row in Waiting.
        for id in &aliases {
            clash::infrastructure::hooks::write_session_status(&base_dir, id, "idle");
        }
    });
    Ok(())
}

/// Poll until the daemon reports the session's process dead — re-locking each
/// round so refresh isn't blocked. ~8s hard cap covers the kill's SIGKILL
/// escalation (6s); Claude normally exits on `/exit` well under 1s.
async fn wait_until_dead(state: &GuiState, session_id: &str) {
    for _ in 0..40 {
        let alive = {
            let mut control = state.control.lock().await;
            ensure_connected(&mut control).await;
            match control.list_sessions().await {
                Ok(infos) => infos
                    .iter()
                    .any(|i| i.session_id == session_id && i.is_alive),
                Err(_) => false,
            }
        };
        if !alive {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

/// Reload a session: stop its current process (graceful, kept resumable) and
/// wait until the daemon reports it gone, so the follow-up `open_session`
/// resumes a FRESH `claude` — picking up a newer binary — instead of
/// re-attaching the one that's still exiting. The frontend calls
/// `open_session` next, which resolves the latest conversation id
/// (`resolve_resume_id`). Callers skip actively-working sessions: a turn in
/// flight has no persisted id yet, so restarting would lose it.
///
/// The wait matters because `PtySession::kill()` is graceful — it sends
/// `/exit` and only escalates to SIGTERM/SIGKILL after 3s/6s — so `is_alive`
/// stays true for a beat. Without the wait, `open_session`'s liveness check
/// would see the dying session and just re-attach it (a silent no-op reload).
#[tauri::command]
async fn reload_session(state: State<'_, GuiState>, session_id: String) -> Result<(), String> {
    // Detach our stream and stop the process (same graceful kill as stash).
    {
        let mut attached = state.attached.lock().await;
        attached.remove(&session_id);
    }
    {
        let mut control = state.control.lock().await;
        ensure_connected(&mut control).await;
        let _ = control.kill_session(&session_id).await;
    }
    wait_until_dead(&state, &session_id).await;
    // Keep it resumable and clear stale status so the resume's Starting/Running
    // takes effect in reconciliation (mirrors `stash_session`).
    clash::infrastructure::hooks::write_session_status(
        state.backend.base_dir(),
        &session_id,
        "idle",
    );
    Ok(())
}

/// Rename a session — same writes the TUI's rename effect does. The registry
/// rename alone is a no-op for sessions clash didn't spawn (not in the
/// registry), so the saved-names write is what makes rename stick for them.
#[tauri::command]
fn rename_session(
    state: State<'_, GuiState>,
    session_id: String,
    name: String,
) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Name cannot be empty".to_string());
    }
    clash::infrastructure::hooks::registry::rename(&session_id, name);
    let cwd = {
        let prev = state.previous.lock().unwrap();
        prev.iter().find(|s| s.id == session_id).and_then(|s| {
            s.cwd
                .clone()
                .or_else(|| (!s.project_path.is_empty()).then(|| s.project_path.clone()))
        })
    };
    clash::infrastructure::hooks::save_session_name(
        state.backend.base_dir(),
        &session_id,
        name,
        cwd.as_deref(),
    );
    Ok(())
}

/// Is a clash TUI process running anywhere? Exact binary-name match so
/// `clash-gui` (this process) never counts.
#[tauri::command]
fn tui_running() -> bool {
    std::process::Command::new("pgrep")
        .args(["-x", "clash"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Terminal emulators detected on this machine — the choices offered by
/// the TUI launcher's picker.
#[tauri::command]
fn list_terminals() -> Vec<clash::infrastructure::windowing::terminal_choice::DetectedTerminal> {
    clash::infrastructure::windowing::terminal_choice::detect_terminals()
}

/// Launch the clash TUI alongside the GUI. With a `terminal` id (from
/// `list_terminals`), a new window of that emulator; without one, auto —
/// a split pane when the GUI was started from a pane-capable terminal,
/// otherwise the platform's default terminal. Prefers the sibling `clash`
/// binary next to this executable, falling back to PATH.
#[tauri::command]
fn launch_tui(terminal: Option<String>) -> Result<(), String> {
    let exe = resolve_tui_binary()?;
    if let Some(id) = terminal.as_deref().filter(|id| !id.is_empty()) {
        return clash::infrastructure::windowing::terminal_choice::open_window_in(id, &exe, &[])
            .map_err(|e| e.to_string());
    }
    let term_program = std::env::var("TERM_PROGRAM").ok();
    let in_tmux = std::env::var("TMUX").is_ok();
    clash::infrastructure::windowing::terminal_spawn::open_command(
        &exe,
        &[],
        term_program.as_deref(),
        in_tmux,
        200,
        50,
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Find the `clash` TUI binary: sibling of this executable first (dev
/// builds, plain installs), then PATH (`which` — the GUI adopted the
/// login-shell PATH at startup, so this works from Finder launches too).
/// The app-bundle GUI has no sibling, and handing a bare `"clash"` to the
/// spawn layer used to fail silently when the caller's cwd was `/`.
fn resolve_tui_binary() -> Result<String, String> {
    if let Ok(exe) = std::env::current_exe() {
        let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
        if let Some(sibling) = exe.parent().map(|d| d.join("clash")) {
            if sibling.exists() {
                return Ok(sibling.to_string_lossy().into_owned());
            }
        }
    }
    if let Ok(out) = std::process::Command::new("which").arg("clash").output() {
        if out.status.success() {
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !path.is_empty() {
                return Ok(path);
            }
        }
    }
    Err(
        "clash TUI binary not found — run `clash update` from a terminal or put clash on PATH"
            .to_string(),
    )
}

/// Login shells available on this machine — choices for `create_terminal`.
#[tauri::command]
fn list_shells() -> Vec<String> {
    clash::infrastructure::windowing::terminal_choice::detect_shells()
}

/// Spawn a plain shell terminal in the in-process daemon. Shell PTYs use
/// the `shellterm-` id namespace, which the refresh pipeline excludes —
/// they live as GUI tabs/panes, never as Claude sessions. Dies with the
/// app (the daemon is in-process), so nothing is registered or persisted.
#[tauri::command]
async fn create_terminal(
    state: State<'_, GuiState>,
    shell: Option<String>,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<String, String> {
    let shell = shell
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("SHELL").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "/bin/sh".to_string());
    let cwd = cwd
        .filter(|c| !c.is_empty() && std::path::Path::new(c).is_dir())
        .or_else(|| std::env::var("HOME").ok());
    let session_id = format!(
        "{}{}",
        session_refresh::SHELL_TERMINAL_ID_PREFIX,
        uuid::Uuid::now_v7()
    );
    let name = std::path::Path::new(&shell)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| shell.clone());

    let mut control = state.control.lock().await;
    ensure_connected(&mut control).await;
    control
        .create_session(
            &session_id,
            &shell,
            // Login shell: loads the user's profile/rc, like a fresh
            // terminal window would.
            &["-l".to_string()],
            cwd.as_deref(),
            Some(name),
            cols,
            rows,
            HashMap::new(),
            // Interactive shell: keep the default cooked termios so Ctrl+C
            // and friends work — unlike Claude, a shell does not reset it.
            false,
        )
        .await
        .map_err(|e| format!("Failed to spawn terminal: {}", e))?;
    Ok(session_id)
}

/// Kill a shell terminal's PTY. Unlike `kill_session`, shell terminals
/// have no registry entry, hook status, worktree, or wild process — the
/// daemon kill is the whole job.
#[tauri::command]
async fn close_terminal(state: State<'_, GuiState>, session_id: String) -> Result<(), String> {
    if !session_id.starts_with(session_refresh::SHELL_TERMINAL_ID_PREFIX) {
        return Err("Not a shell terminal".to_string());
    }
    state.attached.lock().await.remove(&session_id);
    let mut control = state.control.lock().await;
    ensure_connected(&mut control).await;
    control
        .kill_session(&session_id)
        .await
        .map_err(|e| e.to_string())
}

/// Enable/disable native desktop notifications. Pushed by the frontend at
/// boot (from persisted settings) and whenever the user flips the toggle.
#[tauri::command]
fn set_notifications_enabled(state: State<'_, GuiState>, enabled: bool) {
    state
        .notify_enabled
        .store(enabled, std::sync::atomic::Ordering::Relaxed);
}

/// Create a brand-new agent session in `cwd` (same pipeline as the TUI's `n`:
/// register → save name → status starting → daemon spawn). `agent` is
/// `claude` | `omp`; absent means the configured default.
#[tauri::command]
async fn create_new_session(
    state: State<'_, GuiState>,
    name: String,
    cwd: String,
    cols: u16,
    rows: u16,
    agent: Option<String>,
) -> Result<String, String> {
    let agent = agent
        .as_deref()
        .map(clash::domain::entities::AgentKind::parse)
        .unwrap_or_else(|| state.config.get().default_agent());
    let cwd = cwd.trim();
    if cwd.is_empty() {
        return Err("Working directory is required".to_string());
    }
    if !std::path::Path::new(cwd).is_dir() {
        return Err(format!("Not a directory: {}", cwd));
    }
    let name = name.trim();
    let session_id = uuid::Uuid::now_v7().to_string();

    // A nameless tab used to register the useless literal "session" (and never
    // persisted it), so every unnamed session looked identical and appeared to
    // "lose its name" once stashed. Derive a meaningful default through the
    // shared core helper (same as the TUI's new-session flow) and persist it so
    // it survives stash/restart.
    let derived_name = if name.is_empty() {
        clash::application::reducer::default_session_name(cwd, &session_id)
    } else {
        name.to_string()
    };

    clash::infrastructure::hooks::registry::register(
        &session_id,
        &derived_name,
        cwd,
        None,
        agent,
        None,
        &Default::default(),
    );
    clash::infrastructure::hooks::save_session_name(
        state.backend.base_dir(),
        &session_id,
        &derived_name,
        Some(cwd),
    );
    clash::infrastructure::hooks::write_session_status(
        state.backend.base_dir(),
        &session_id,
        "starting",
    );

    let launch = state.agents().fresh(agent, &session_id, cwd);
    let mut control = state.control.lock().await;
    ensure_connected(&mut control).await;
    control
        .create_session(
            &session_id,
            &launch.bin,
            &launch.args,
            Some(cwd),
            if name.is_empty() {
                None
            } else {
                Some(name.to_string())
            },
            cols,
            rows,
            HashMap::new(),
            launch.raw_startup,
        )
        .await
        .map_err(|e| format!("Failed to spawn session: {}", e))?;

    Ok(session_id)
}

/// Working directory of a session — cwd, falling back to project path.
fn session_dir(state: &GuiState, session_id: &str) -> Result<String, String> {
    let prev = state.previous.lock().unwrap();
    prev.iter()
        .find(|s| s.id == session_id)
        .and_then(|s| {
            s.cwd
                .clone()
                .filter(|c| !c.is_empty())
                .or_else(|| Some(s.project_path.clone()).filter(|p| !p.is_empty()))
        })
        .ok_or_else(|| "No working directory for session".to_string())
}

/// What the diff viewer asks for. `target`: `head` (uncommitted changes),
/// `staged`, `unstaged`, `merge-base` (since the branch left `rev`), `ref`
/// (the working tree against `rev`) or `commit` (`rev`'s own changes).
/// `paths` (relative to the directory) narrow it to some files.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct DiffRequest {
    target: String,
    rev: Option<String>,
    ignore_whitespace: bool,
    untracked: bool,
    context: Option<u32>,
    paths: Vec<String>,
}

/// A directory's diff, with the repository root its paths are relative to
/// (`None` outside a repository) and what it was taken against.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DirDiff {
    text: String,
    top: Option<String>,
    against: String,
}

/// The diff viewer's one source: the session diff tab, the Files panel's
/// "Show changes" and a file history's commits all diff a directory.
#[tauri::command]
async fn diff_dir(dir: String, opts: DiffRequest) -> Result<DirDiff, String> {
    use clash::infrastructure::git::{self, DiffOptions, DiffTarget};
    let path = std::path::Path::new(&dir);
    let rev = || {
        opts.rev
            .clone()
            .filter(|r| !r.is_empty())
            .ok_or_else(|| format!("`{}` needs a revision", opts.target))
    };
    let (target, against) = match opts.target.as_str() {
        "staged" => (DiffTarget::Staged, "index ↔ HEAD".to_string()),
        "unstaged" => (DiffTarget::Unstaged, "working tree ↔ index".to_string()),
        "merge-base" => {
            let r = rev()?;
            let base = git::merge_base_with(path, &r)
                .await
                .ok_or_else(|| format!("no common ancestor with {r}"))?;
            (DiffTarget::WorkTree(base), format!("since {r}"))
        }
        "ref" => {
            let r = rev()?;
            (DiffTarget::WorkTree(r.clone()), r)
        }
        "commit" => {
            let r = rev()?;
            (DiffTarget::Commit(r.clone()), r)
        }
        _ => (DiffTarget::WorkTree("HEAD".into()), "HEAD".to_string()),
    };
    let text = git::git_diff_target(
        path,
        &target,
        &DiffOptions {
            ignore_whitespace: opts.ignore_whitespace,
            untracked: opts.untracked,
            context: opts.context,
        },
        &opts.paths,
    )
    .await?;
    Ok(DirDiff {
        text,
        top: git::toplevel(path).await,
        against,
    })
}

/// Branches and tags a diff can be compared with, plus the default branch.
#[tauri::command]
async fn git_refs(dir: String) -> Result<serde_json::Value, String> {
    let refs = clash::infrastructure::git_log::refs(std::path::Path::new(&dir)).await?;
    let default_branch = origin_default_branch(&dir).await;
    Ok(serde_json::json!({ "refs": refs, "defaultBranch": default_branch }))
}

/// Recent commits of HEAD, or of one file (`path` relative to `dir`).
#[tauri::command]
async fn git_log(
    dir: String,
    path: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<clash::infrastructure::git_log::CommitInfo>, String> {
    clash::infrastructure::git_log::log(
        std::path::Path::new(&dir),
        None,
        path.as_deref(),
        limit.unwrap_or(50),
    )
    .await
}

/// Per-line blame of `path` (relative to `dir`).
#[tauri::command]
async fn git_blame(
    dir: String,
    path: String,
) -> Result<clash::infrastructure::git_log::Blame, String> {
    clash::infrastructure::git_log::blame(std::path::Path::new(&dir), &path).await
}

/// User's home directory — last-resort prefill for the new-session cwd.
#[tauri::command]
fn get_home_dir() -> String {
    std::env::var("HOME").unwrap_or_default()
}

/// Web URL of the session repo's `origin` remote, normalized to https
/// (ssh `git@host:owner/repo.git` forms included) — lets the embedded
/// browser open the code on the forge.
#[tauri::command]
async fn get_repo_url(state: State<'_, GuiState>, session_id: String) -> Result<String, String> {
    let dir = session_dir(&state, &session_id)?;
    let output = tokio::process::Command::new("git")
        .args(["remote", "get-url", "origin"])
        .current_dir(&dir)
        .output()
        .await
        .map_err(|e| format!("git remote failed: {}", e))?;
    if !output.status.success() {
        return Err("No origin remote".to_string());
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    remote_to_web_url(&raw).ok_or_else(|| format!("Unsupported remote url: {}", raw))
}

/// Default branch of the session repo (from `origin/HEAD`) — the base of
/// GitHub compare links. Falls back to `main` when origin/HEAD isn't set
/// locally (clones made before git started recording it).
#[tauri::command]
async fn get_default_branch(
    state: State<'_, GuiState>,
    session_id: String,
) -> Result<String, String> {
    let dir = session_dir(&state, &session_id)?;
    Ok(origin_default_branch(&dir).await)
}

/// Default branch of the repo at `dir` (from `origin/HEAD`), falling back to
/// `main` when origin/HEAD isn't recorded locally. Shared by the session
/// compare links and the workflow diff base.
pub(crate) async fn origin_default_branch(dir: &str) -> String {
    let output = tokio::process::Command::new("git")
        .args(["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .current_dir(dir)
        .output()
        .await;
    match output {
        Ok(out) if out.status.success() => {
            let full = String::from_utf8_lossy(&out.stdout).trim().to_string();
            full.strip_prefix("origin/").unwrap_or(&full).to_string()
        }
        _ => "main".to_string(),
    }
}

/// `git@host:owner/repo.git` / `ssh://git@host/owner/repo.git` /
/// `https://host/owner/repo.git` → `https://host/owner/repo`.
fn remote_to_web_url(raw: &str) -> Option<String> {
    let raw = raw.strip_suffix(".git").unwrap_or(raw);
    if let Some(rest) = raw.strip_prefix("https://").or(raw.strip_prefix("http://")) {
        return Some(format!("https://{}", rest));
    }
    if let Some(rest) = raw.strip_prefix("ssh://") {
        let rest = rest.split_once('@').map(|(_, r)| r).unwrap_or(rest);
        return Some(format!("https://{}", rest));
    }
    if let Some((host, path)) = raw.split_once('@').and_then(|(_, r)| r.split_once(':')) {
        return Some(format!("https://{}/{}", host, path));
    }
    None
}

/// All teams (with members), via the same DataRepository the TUI uses.
/// Claude Code's auto per-session teams (`session-*`, team-lead only) are
/// filtered out — they're internal scaffolding, not user teams (matches the
/// TUI's `refresh_teams`).
#[tauri::command]
fn list_teams(state: State<'_, GuiState>) -> Result<Vec<clash::domain::entities::Team>, String> {
    use clash::domain::ports::DataRepository;
    Ok(state
        .backend
        .load_teams()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|t| !t.is_session_team())
        .collect())
}

/// Tasks for a team.
#[tauri::command]
fn list_tasks(
    state: State<'_, GuiState>,
    team: String,
) -> Result<Vec<clash::domain::entities::Task>, String> {
    use clash::domain::ports::DataRepository;
    state.backend.load_tasks(&team).map_err(|e| e.to_string())
}

/// All scratch notes (free-form text files), via the shared DataRepository.
#[tauri::command]
fn list_scratch_notes(
    state: State<'_, GuiState>,
) -> Result<Vec<clash::domain::entities::ScratchNote>, String> {
    use clash::domain::ports::DataRepository;
    state
        .backend
        .load_scratch_notes()
        .map_err(|e| e.to_string())
}

/// Create a new empty scratch note titled `title` inside the folder at
/// `parent` (relative path; `""` = root); returns the created note.
#[tauri::command]
fn create_scratch_note(
    state: State<'_, GuiState>,
    parent: String,
    title: String,
) -> Result<clash::domain::entities::ScratchNote, String> {
    use clash::domain::ports::DataRepository;
    state
        .backend
        .create_scratch_note(&parent, &title)
        .map_err(|e| e.to_string())
}

/// Create a new folder named `name` inside the folder at `parent`
/// (relative path; `""` = root); returns the created folder entry.
#[tauri::command]
fn create_scratch_dir(
    state: State<'_, GuiState>,
    parent: String,
    name: String,
) -> Result<clash::domain::entities::ScratchNote, String> {
    use clash::domain::ports::DataRepository;
    state
        .backend
        .create_scratch_dir(&parent, &name)
        .map_err(|e| e.to_string())
}

/// Rename the scratch entry at `id` (file or folder) to `new_name`.
#[tauri::command]
fn rename_scratch(
    state: State<'_, GuiState>,
    id: String,
    new_name: String,
) -> Result<clash::domain::entities::ScratchNote, String> {
    use clash::domain::ports::DataRepository;
    state
        .backend
        .rename_scratch(&id, &new_name)
        .map_err(|e| e.to_string())
}

/// Move the scratch entry at `id` into the folder at `new_parent` (`""` = root).
#[tauri::command]
fn move_scratch(
    state: State<'_, GuiState>,
    id: String,
    new_parent: String,
) -> Result<clash::domain::entities::ScratchNote, String> {
    use clash::domain::ports::DataRepository;
    state
        .backend
        .move_scratch(&id, &new_parent)
        .map_err(|e| e.to_string())
}

/// Detect available editors for a single file (the IDE list plus terminal
/// editors like vim/nano/emacs). Used by the scratch editor picker — the GUI
/// equivalent of the TUI's `Effect::DetectEditors`.
#[tauri::command]
fn detect_editors(state: State<'_, GuiState>) -> Vec<IdeDto> {
    clash::infrastructure::ide::detect_editors(&state.config_ides())
        .into_iter()
        .map(|i| IdeDto {
            label: i.label,
            description: i.description,
            value: i.value,
        })
        .collect()
}

/// Open a scratch note in a terminal editor inside an in-app terminal tab.
/// Spawns `<editor> <path>` as a shell-namespaced PTY (a GUI tab, never a
/// Claude session) and returns its id for the frontend to attach. `editor` is
/// the bare command with the `terminal:` picker prefix already stripped.
/// GUI editors take the external `open_in_ide` path instead.
#[tauri::command]
async fn open_scratch_terminal_editor(
    state: State<'_, GuiState>,
    editor: String,
    path: String,
    cols: u16,
    rows: u16,
) -> Result<String, String> {
    let session_id = format!(
        "{}{}",
        session_refresh::SHELL_TERMINAL_ID_PREFIX,
        uuid::Uuid::now_v7()
    );
    // Run from the note's directory so relative writes/swap files land there.
    let cwd = std::path::Path::new(&path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned());
    let mut control = state.control.lock().await;
    ensure_connected(&mut control).await;
    control
        .create_session(
            &session_id,
            &editor,
            &[path],
            cwd.as_deref(),
            Some(editor.clone()),
            cols,
            rows,
            HashMap::new(),
            // Terminal editors set their own raw termios at startup, like Claude.
            true,
        )
        .await
        .map_err(|e| format!("Failed to open editor: {}", e))?;
    Ok(session_id)
}

// ── Files panel ─────────────────────────────────────────────────
// Thin wrappers over `infrastructure::explorer`, each on the blocking pool
// (git and directory reads must not hold an async worker the daemon needs).

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())
}

/// Children of each folder in `dirs` (paths relative to `root`), keyed by
/// folder — one call refreshes every expanded folder of the tree. A folder
/// that fails to list (deleted since) is simply absent from the result.
#[tauri::command]
async fn explorer_list(
    root: String,
    dirs: Vec<String>,
    show_ignored: bool,
) -> Result<HashMap<String, Vec<clash::application::explorer::ExplorerEntry>>, String> {
    blocking(move || {
        let root = std::path::PathBuf::from(root);
        dirs.into_iter()
            .filter_map(|d| {
                clash::infrastructure::explorer::list_dir(&root, &d, show_ignored)
                    .ok()
                    .map(|v| (d, v))
            })
            .collect()
    })
    .await
}

/// Branch and per-path git status under `root`; `null` outside a repository.
#[tauri::command]
async fn explorer_git_status(
    root: String,
) -> Result<Option<clash::application::explorer::GitSummary>, String> {
    blocking(move || clash::infrastructure::explorer::git_status(std::path::Path::new(&root))).await
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct FindResult {
    matches: Vec<clash::application::explorer::FileMatch>,
    capped: bool,
}

/// The file index of the last root searched, reused for a few seconds so a
/// query typed one key at a time lists the tree once, not once per key.
type FileIndex = (
    std::path::PathBuf,
    std::time::Instant,
    std::sync::Arc<Vec<String>>,
    bool,
);
static FILE_INDEX: std::sync::Mutex<Option<FileIndex>> = std::sync::Mutex::new(None);
const FILE_INDEX_TTL: std::time::Duration = std::time::Duration::from_secs(5);

/// Fuzzy-find files under `root` (the panel's filter box).
#[tauri::command]
async fn explorer_find(root: String, query: String, limit: usize) -> Result<FindResult, String> {
    blocking(move || {
        let root = std::path::PathBuf::from(root);
        let cached = FILE_INDEX.lock().ok().and_then(|g| {
            g.as_ref()
                .filter(|(r, at, _, _)| *r == root && at.elapsed() < FILE_INDEX_TTL)
                .map(|(_, _, files, capped)| (files.clone(), *capped))
        });
        let (files, capped) = cached.unwrap_or_else(|| {
            let (files, capped) = clash::infrastructure::explorer::list_files(&root);
            let files = std::sync::Arc::new(files);
            if let Ok(mut g) = FILE_INDEX.lock() {
                *g = Some((
                    root.clone(),
                    std::time::Instant::now(),
                    files.clone(),
                    capped,
                ));
            }
            (files, capped)
        });
        FindResult {
            matches: clash::application::explorer::rank_files(
                &query,
                files.iter().map(String::as_str),
                limit,
            ),
            capped,
        }
    })
    .await
}

/// A file's preview content (text, markdown, or an image as base64).
#[tauri::command]
async fn explorer_read(
    root: String,
    rel: String,
) -> Result<clash::infrastructure::explorer::FilePreview, String> {
    blocking(move || {
        clash::infrastructure::explorer::read_preview(std::path::Path::new(&root), &rel)
    })
    .await?
}

/// Save the in-app editor's text over a file. Refused (`changed-on-disk:`)
/// when the file is no longer the one `expected` names; `None` overwrites.
#[tauri::command]
async fn explorer_write(
    root: String,
    rel: String,
    text: String,
    expected: Option<String>,
) -> Result<clash::infrastructure::explorer::WriteOutcome, String> {
    blocking(move || {
        clash::infrastructure::explorer::write_text(
            std::path::Path::new(&root),
            &rel,
            &text,
            expected.as_deref(),
        )
    })
    .await?
}

/// Show a path in the OS file manager (Finder selects it; elsewhere the
/// containing folder opens).
#[tauri::command]
fn explorer_reveal(path: String) -> Result<(), String> {
    let p = std::path::Path::new(&path);
    if !p.exists() {
        return Err(format!("{path} no longer exists"));
    }
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg("-R").arg(p);
        c
    };
    #[cfg(not(target_os = "macos"))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(if p.is_dir() {
            p
        } else {
            p.parent().unwrap_or(p)
        });
        c
    };
    spawn_reaped(&mut cmd)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The directories the GUI watches, and what a change in each means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WatchRoot {
    /// `~/.claude/projects` — session transcripts. Invalidates the session cache.
    Projects,
    /// The scratch tree. Emits `scratch-changed` so the notes tree re-lists.
    Scratch,
    /// The workflows root. Emits `workflows-changed`.
    Workflows,
    /// The config directory. Reloads `config.toml` and emits `config-changed`.
    Config,
    /// `~/.omp/agent/sessions` — OMP transcripts. Invalidates their buckets.
    OmpSessions,
}

/// Build (or rebuild) the single watcher covering every root.
///
/// One watcher with a routing step rather than one per directory: three
/// separate `FsWatcher`s meant three independent debounce windows, and the
/// config root would have made four. Repointing a directory in Settings
/// rebuilds this wholesale, which is why it takes the paths from the live
/// backend rather than from arguments.
fn rebuild_watcher(app: &tauri::AppHandle) {
    let state = app.state::<GuiState>();
    let settings = state.config.get();
    let scratch = state.backend.scratch_dir();
    let workflows = state.backend.workflows_dir();
    let config_dir = state.config.watch_dir();
    // Created if missing — the underlying watcher skips paths that don't exist,
    // so a fresh install would otherwise go unwatched until the next launch.
    for dir in [&scratch, &workflows, &config_dir] {
        let _ = std::fs::create_dir_all(dir);
    }

    let mut roots = vec![
        (WatchRoot::Projects, state.backend.projects_dir()),
        (WatchRoot::Scratch, scratch),
        (WatchRoot::Workflows, workflows),
        (WatchRoot::Config, config_dir),
    ];
    // Only when omp is installed: watching it must not create `~/.omp`.
    if let Some(omp) = state.backend.omp_sessions_dir().filter(|d| d.is_dir()) {
        roots.push((WatchRoot::OmpSessions, omp));
    }

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(WatchRoot, Vec<PathBuf>)>();
    let watcher =
        clash::infrastructure::fs::watcher::RoutedWatcher::new(roots, tx, settings.debounce())
            .map_err(|e| tracing::warn!("FS watcher unavailable: {}", e))
            .ok();

    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        while let Some((root, paths)) = rx.recv().await {
            let state = handle.state::<GuiState>();
            match root {
                WatchRoot::Projects => {
                    // Each path dirties at most its session or project; tool
                    // results, subagent metadata and memory files dirty nothing.
                    state.backend.invalidate_session_cache(&paths);
                }
                WatchRoot::OmpSessions => {
                    // Transcripts only: omp writes lock/temp siblings on every
                    // append, and a full rescan per write would be pointless.
                    let jsonl: Vec<PathBuf> = paths
                        .iter()
                        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("jsonl"))
                        .cloned()
                        .collect();
                    if !jsonl.is_empty() {
                        state.backend.invalidate_session_cache(&jsonl);
                    }
                }
                WatchRoot::Scratch => {
                    let _ = handle.emit("scratch-changed", ());
                }
                WatchRoot::Workflows => {
                    // Version the plan on every write, whoever made it. The
                    // read path records too, but only what is current *when
                    // you look*: an agent that revises the plan twice, or a
                    // revision you never opened the tab for, would otherwise
                    // collapse into one version. `record_plan_version` is
                    // idempotent by content hash, so a duplicate event here
                    // costs a read and nothing else.
                    for (project, slug) in clash::infrastructure::fs::workflows::changed_plan_items(
                        &state.backend.workflows_dir(),
                        &paths,
                    ) {
                        let _ = state.backend.record_workflow_plan_version(&project, &slug);
                    }
                    // Scoped, so one agent's write rebuilds only its item's
                    // tab; `all` when a path names no single item.
                    let (items, all) = clash::infrastructure::fs::workflows::changed_items(
                        &state.backend.workflows_dir(),
                        &paths,
                    );
                    let _ = handle.emit(
                        "workflows-changed",
                        serde_json::json!({ "items": items, "all": all }),
                    );
                }
                WatchRoot::Config => {
                    // Only config.toml itself is a reload: the advisory lock and
                    // write_atomic's temp file are siblings in the same dir, and
                    // reacting to those would make every save reload itself.
                    if paths.iter().any(|p| state.config.is_config_path(p)) {
                        emit_config_reload(&handle);
                    }
                }
            }
        }
    });

    *state.watcher.lock().unwrap() = watcher;
}

/// Reload `config.toml` and tell the frontend exactly what changed.
///
/// The payload is the changed dotted paths plus the subset that needs a
/// terminal refit, so the frontend applies xterm options only for keys that
/// moved and enters the (expensive) refit path only when cell metrics changed —
/// coalesced to one tick on its side. A burst of editor saves at a 200 ms
/// debounce would otherwise become a burst of refits across every pane.
fn emit_config_reload(app: &tauri::AppHandle) {
    use clash::infrastructure::config::schema;

    let state = app.state::<GuiState>();
    let changed = state.config.reload();
    if let Some(error) = state.config.error() {
        let _ = app.emit("config-error", error.summary());
        return;
    }
    if changed.is_empty() {
        return;
    }

    // Paths apply live so the notes tree and workflow board follow the new
    // directory; the watcher is rebuilt so the new dir is actually watched.
    let settings = state.config.get();
    let repointed = changed
        .iter()
        .any(|p| p == "paths.scratch_dir" || p == "paths.workflows_dir");
    if repointed {
        state.backend.set_scratch_dir(settings.scratch_dir());
        state.backend.set_workflows_dir(settings.workflows_dir());
    }

    if changed.iter().any(|p| p.starts_with("remote.")) {
        remote::apply(app);
    }

    let needs_refit: Vec<&String> = changed
        .iter()
        .filter(|path| schema::prop(path).map(|p| p.refit).unwrap_or(false))
        .collect();
    let _ = app.emit(
        "config-changed",
        serde_json::json!({
            "changed": changed,
            "refit": needs_refit,
            "settings": shared_settings_json(&state.config),
        }),
    );

    if repointed {
        // Rebuilt after the event so the frontend has already been told.
        rebuild_watcher(app);
        let _ = app.emit("scratch-changed", ());
        let _ = app.emit("workflows-changed", ());
    }
}

/// Current scratch-notes directory (absolute path) for the Settings field.
#[tauri::command]
fn get_scratch_dir(state: State<'_, GuiState>) -> String {
    state.backend.scratch_dir().to_string_lossy().into_owned()
}

/// Set (or reset) the scratch-notes directory. An empty path resets to the
/// default. Persists to the shared `config.toml` and applies live to the
/// running backend so both the GUI and a future TUI launch agree. Returns the
/// effective absolute path.
#[tauri::command]
fn set_scratch_dir(
    state: State<'_, GuiState>,
    app: tauri::AppHandle,
    path: String,
) -> Result<String, String> {
    let effective = set_path_setting(&state, "paths.scratch_dir", &path, |c| c.scratch_dir())?;
    state.backend.set_scratch_dir(effective.clone());
    // Rebuild the watcher so the new directory is the one being watched.
    rebuild_watcher(&app);
    Ok(effective.to_string_lossy().into_owned())
}

/// Shared implementation for the three path settings.
///
/// Empty resets to the computed default; anything else is tilde-expanded and
/// created, because a path that doesn't exist would leave the watcher attached
/// to nothing and the failure would only show up later as "my notes vanished".
fn set_path_setting(
    state: &GuiState,
    key: &str,
    raw: &str,
    effective: impl Fn(&Config) -> PathBuf,
) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        state
            .config
            .reset_values(&[key])
            .map_err(|e| e.to_string())?;
    } else {
        let expanded = expand_tilde(trimmed);
        std::fs::create_dir_all(&expanded)
            .map_err(|e| format!("Cannot use {}: {}", expanded.display(), e))?;
        state
            .config
            .set_json(&[(
                key,
                serde_json::Value::String(expanded.to_string_lossy().into_owned()),
            )])
            .map_err(|e| e.to_string())?;
    }
    Ok(effective(&state.config.get()))
}

/// The OMP agent dir skills are mirrored into, when omp is installed.
pub(crate) fn omp_skills_root(settings: &clash::infrastructure::config::Config) -> Option<PathBuf> {
    let dir = settings.omp_dir();
    dir.is_dir().then_some(dir)
}

/// Agent-CLI settings for the new-session dialog and Settings panel.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentSettings {
    default_agent: String,
    omp_bin: String,
    hermes_bin: String,
    /// Whether each binary resolves — the pickers grey the choice out
    /// otherwise, rather than letting a spawn die with ENOENT.
    omp_available: bool,
    claude_available: bool,
    hermes_available: bool,
    /// The clash status plugin in Hermes: `absent` (no Hermes home), `off`
    /// (installed, never enabled — clash enables it at startup), `disabled`
    /// (the user turned it off) or `on`.
    hermes_plugin: String,
    workflow_agent: String,
    omp_model: String,
    hermes_model: String,
    lead_model: String,
    delegation: String,
    subagent_model: String,
    omp_subagent_model: String,
    /// `auto` | `off`, and the two tier models of a sized review round.
    review_sizing: String,
    small_review_model: String,
    large_review_subagent_model: String,
    assist: String,
    /// `overview` | `critical` | `full`: what an explain round writes up front.
    explain_detail: String,
}

pub(crate) fn bin_available(bin: &str) -> bool {
    clash::infrastructure::agent::bin_available(bin)
}

#[tauri::command]
fn get_agent_settings(state: State<'_, GuiState>) -> AgentSettings {
    let cfg = state.config.get();
    let team = cfg
        .workflow_delegation(clash::domain::entities::AgentKind::Claude)
        .team;
    let sizing = cfg.review_sizing().enabled();
    AgentSettings {
        default_agent: cfg.default_agent().as_str().to_string(),
        omp_available: bin_available(&cfg.general.omp_bin),
        claude_available: bin_available(&cfg.general.claude_bin),
        hermes_available: bin_available(&cfg.general.hermes_bin),
        hermes_plugin: {
            let home = cfg.hermes_home();
            if !home
                .join("plugins")
                .join(clash::infrastructure::hermes::PLUGIN_NAME)
                .is_dir()
            {
                "absent"
            } else {
                clash::infrastructure::hermes::plugin_state(&home).as_str()
            }
            .to_string()
        },
        hermes_bin: cfg.general.hermes_bin.clone(),
        omp_bin: cfg.general.omp_bin,
        workflow_agent: if clash::application::workflow::agent_asks("", &cfg.workflows.agent) {
            "ask".to_string()
        } else {
            clash::domain::entities::AgentKind::parse(&cfg.workflows.agent)
                .as_str()
                .to_string()
        },
        omp_model: cfg.workflows.omp_model,
        hermes_model: cfg.workflows.hermes_model,
        lead_model: cfg.workflows.lead_model,
        delegation: if team { "team" } else { "solo" }.to_string(),
        subagent_model: cfg.workflows.subagent_model,
        omp_subagent_model: cfg.workflows.omp_subagent_model,
        review_sizing: if sizing { "auto" } else { "off" }.to_string(),
        small_review_model: cfg.workflows.small_review_model,
        large_review_subagent_model: cfg.workflows.large_review_subagent_model,
        assist: match cfg.workflows.assist.as_str() {
            "autopilot" | "off" => cfg.workflows.assist.clone(),
            _ => "suggest".to_string(),
        },
        explain_detail: clash::domain::workflow::ExplainDetail::parse(
            &cfg.workflows.explain_detail,
        )
        .as_str()
        .to_string(),
    }
}

/// Write one agent-CLI setting to the shared `config.toml`. `key` is one of
/// `general.default_agent`, `general.omp_bin`, `general.hermes_bin`, `workflows.agent`,
/// `workflows.omp_model`, `workflows.hermes_model`, `workflows.lead_model`, `workflows.delegation`,
/// `workflows.subagent_model`, `workflows.omp_subagent_model`, `workflows.assist`,
/// `workflows.explain_detail`, `workflows.review_sizing`,
/// `workflows.small_review_model`, `workflows.large_review_subagent_model`; an empty
/// value resets it to the default. An
/// absolute `omp_bin` must exist, like `claude_bin`.
#[tauri::command]
fn set_agent_setting(
    state: State<'_, GuiState>,
    key: String,
    value: String,
) -> Result<AgentSettings, String> {
    let value = value.trim();
    let value = match key.as_str() {
        "workflows.agent" if value.eq_ignore_ascii_case("ask") => "ask".to_string(),
        "general.default_agent" | "workflows.agent" if !value.is_empty() => {
            clash::domain::entities::AgentKind::parse(value)
                .as_str()
                .to_string()
        }
        "general.omp_bin" | "general.hermes_bin" if value.contains('/') => {
            let expanded = expand_tilde(value);
            if !expanded.is_file() {
                return Err(format!("Not a file: {}", expanded.display()));
            }
            value.to_string()
        }
        "workflows.delegation" if !value.is_empty() && value != "team" && value != "solo" => {
            return Err(format!("Not a delegation mode: {value}"));
        }
        "workflows.assist"
            if !value.is_empty() && !["suggest", "autopilot", "off"].contains(&value) =>
        {
            return Err(format!("Not an assist mode: {value}"));
        }
        "workflows.explain_detail"
            if !value.is_empty() && !["overview", "critical", "full"].contains(&value) =>
        {
            return Err(format!("Not an explanation detail: {value}"));
        }
        "workflows.review_sizing" if !value.is_empty() && value != "auto" && value != "off" => {
            return Err(format!("Not a review sizing mode: {value}"));
        }
        "general.default_agent"
        | "workflows.agent"
        | "general.omp_bin"
        | "general.hermes_bin"
        | "workflows.omp_model"
        | "workflows.hermes_model"
        | "workflows.lead_model"
        | "workflows.delegation"
        | "workflows.subagent_model"
        | "workflows.omp_subagent_model"
        | "workflows.assist"
        | "workflows.explain_detail"
        | "workflows.review_sizing"
        | "workflows.small_review_model"
        | "workflows.large_review_subagent_model" => value.to_string(),
        other => return Err(format!("Not an agent setting: {other}")),
    };
    let result = if value.is_empty() {
        state.config.reset_values(&[key.as_str()])
    } else {
        state
            .config
            .set_json(&[(key.as_str(), serde_json::Value::String(value))])
    };
    result.map_err(|e| e.to_string())?;
    Ok(get_agent_settings(state))
}

/// The `claude` binary sessions are spawned with, for the Settings field.
#[tauri::command]
fn get_claude_bin(state: State<'_, GuiState>) -> String {
    state.claude_bin()
}

/// Set (or reset) the `claude` binary — a name resolved on PATH, or an absolute
/// path to a specific install. Empty resets to `claude`. Persisted to the shared
/// `config.toml` (so the TUI agrees) and applied live: the next session spawn
/// uses it, running sessions keep the process they were started with. Returns
/// the effective value.
#[tauri::command]
fn set_claude_bin(state: State<'_, GuiState>, path: String) -> Result<String, String> {
    let trimmed = path.trim();
    // An absolute path must exist — a typo here breaks every future spawn with
    // an opaque ENOENT deep in the daemon, so fail while the user is looking.
    if trimmed.contains('/') {
        let expanded = expand_tilde(trimmed);
        if !expanded.is_file() {
            return Err(format!("Not a file: {}", expanded.display()));
        }
    }
    if trimmed.is_empty() {
        state
            .config
            .reset_values(&["general.claude_bin"])
            .map_err(|e| e.to_string())?;
    } else {
        state
            .config
            .set_json(&[(
                "general.claude_bin",
                serde_json::Value::String(trimmed.to_string()),
            )])
            .map_err(|e| e.to_string())?;
    }
    Ok(state.claude_bin())
}

// ── Configuration ───────────────────────────────────────────────────────

/// Every shared setting, keyed by its legacy camelCase name.
///
/// The frontend keeps talking camelCase (`refreshSecs`) while the file is
/// namespaced snake_case (`sessions.refresh_secs`) — the mapping lives in the
/// schema's `gui_key`, so neither side hardcodes the other's spelling.
fn shared_settings_json(config: &ConfigHandle) -> serde_json::Value {
    use clash::infrastructure::config::schema;

    // Serialized from the typed `Config`, not re-read from the file, so what the
    // frontend shows is exactly what the rest of clash is acting on.
    let effective = serde_json::to_value(config.get()).unwrap_or_default();
    let mut out = serde_json::Map::new();
    for prop in schema::shared_props() {
        let Some(key) = prop.gui_key else { continue };
        let value = effective
            .get(prop.section())
            .and_then(|section| section.get(prop.leaf()));
        // `Option<PathBuf>` fields are skipped when unset; the frontend wants
        // the empty string it has always used for "not configured".
        out.insert(
            key.to_string(),
            value.cloned().unwrap_or_else(|| match prop.kind {
                schema::Kind::Path | schema::Kind::Str | schema::Kind::Enum(_) => {
                    serde_json::Value::String(String::new())
                }
                _ => prop.default.to_json(),
            }),
        );
    }
    serde_json::Value::Object(out)
}

/// The config the frontend needs at boot: the shared settings, the file path,
/// and anything wrong with the file.
///
/// The frontend derives *which* keys are shared from `settings`' own key set, so
/// the split lives only in the schema.
#[tauri::command]
fn config_get(state: State<'_, GuiState>) -> serde_json::Value {
    serde_json::json!({
        "path": state.config.config_path().to_string_lossy(),
        "settings": shared_settings_json(&state.config),
        "error": state.config.error().map(|e| e.summary()),
        "issues": state.config.issues().iter().map(|i| i.to_string()).collect::<Vec<_>>(),
    })
}

/// Write one shared setting, by its camelCase GUI key.
///
/// Validation lives in the schema, so a value the file would reject is refused
/// here rather than written and then failing to load next launch.
#[tauri::command]
fn config_set(
    state: State<'_, GuiState>,
    key: String,
    value: serde_json::Value,
) -> Result<serde_json::Value, String> {
    use clash::infrastructure::config::schema;

    let prop = schema::prop_by_gui_key(&key).ok_or_else(|| format!("no such setting: {}", key))?;
    if prop.scope != schema::Scope::Shared {
        return Err(format!("{} is a GUI-local setting", key));
    }
    state
        .config
        .set_json(&[(prop.path, value)])
        .map_err(|e| e.to_string())?;
    Ok(shared_settings_json(&state.config))
}

/// Reset one shared setting to its default by removing it from the user layer.
/// One-shot migration of the legacy `gui-state.json` settings blob.
///
/// The single Rust entry point for settings validation: the 7 cross-frontend
/// keys are written into `config.toml`, the 21 GUI-local ones come back
/// validated and normalised (including the legacy `embedLinks` → `linkOpen`
/// fixup), and every clamp is applied from the schema rather than being
/// re-implemented in JS where the TUI could never reuse it.
///
/// Idempotent: keys already at their stored value are not rewritten, and the
/// frontend stops persisting shared keys in the blob afterwards — which is also
/// what stops a stale localStorage blob from resurrecting them, since
/// WKWebView's localStorage is not `HOME`-isolated.
#[tauri::command]
fn config_migrate_gui_blob(
    state: State<'_, GuiState>,
    blob: serde_json::Value,
) -> Result<serde_json::Value, String> {
    use clash::infrastructure::config::migrate;

    let migrated = migrate::migrate_gui_blob(&blob);

    // A blocked config (an unparseable file) must not fail the boot — the
    // frontend still needs its GUI-local settings and the error banner.
    let mut warnings: Vec<String> = migrated.warnings.iter().map(|w| w.to_string()).collect();
    let applied = match state.config.apply_gui_migration(&migrated) {
        Ok(changed) => changed,
        Err(e) => {
            warnings.push(e.to_string());
            Vec::new()
        }
    };

    Ok(serde_json::json!({
        "applied": applied,
        "guiLocal": migrated.gui_local,
        "settings": shared_settings_json(&state.config),
        "warnings": warnings,
    }))
}

/// Font families installed on this machine, for the Settings font picker.
///
/// macOS answers from `NSFontManager` (the real list, including whatever the
/// user has installed); every other platform returns an empty list and the
/// frontend falls back to probing a curated set with `document.fonts.check`.
/// AppKit is main-thread-only, so the query hops there and back over a channel.
#[tauri::command]
async fn list_font_families(app: tauri::AppHandle) -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = std::sync::mpsc::channel::<Vec<String>>();
        let posted = app.run_on_main_thread(move || {
            let families = macos_font_families();
            let _ = tx.send(families);
        });
        if posted.is_err() {
            return Vec::new();
        }
        // Bounded wait: a wedged main thread must not hang the Settings panel.
        rx.recv_timeout(std::time::Duration::from_secs(3))
            .unwrap_or_default()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Vec::new()
    }
}

/// Main-thread half of [`list_font_families`]: every family AppKit knows about,
/// alphabetical, minus the dot-prefixed system-internal ones (`.SF NS Mono`)
/// that no user should be picking.
#[cfg(target_os = "macos")]
fn macos_font_families() -> Vec<String> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSFontManager;
    let Some(mtm) = MainThreadMarker::new() else {
        return Vec::new();
    };
    let manager = NSFontManager::sharedFontManager(mtm);
    let mut out: Vec<String> = manager
        .availableFontFamilies()
        .iter()
        .map(|f| f.to_string())
        .filter(|f| !f.starts_with('.') && !f.is_empty())
        .collect();
    out.sort_by_key(|f| f.to_lowercase());
    out.dedup();
    out
}

/// Expand a leading `~` to the user's home directory.
fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    } else if path == "~" {
        if let Some(home) = dirs::home_dir() {
            return home;
        }
    }
    PathBuf::from(path)
}

/// Delete a scratch note by id (file name).
#[tauri::command]
fn delete_scratch_note(state: State<'_, GuiState>, id: String) -> Result<(), String> {
    use clash::domain::ports::DataRepository;
    state
        .backend
        .delete_scratch_note(&id)
        .map_err(|e| e.to_string())
}

/// Conversation message DTO (ConversationMessage has no Serialize derive).
#[derive(Clone, serde::Serialize)]
struct MessageDto {
    role: String,
    text: String,
}

fn to_message_dtos(msgs: Vec<clash::domain::entities::ConversationMessage>) -> Vec<MessageDto> {
    msgs.into_iter()
        .map(|m| MessageDto {
            role: m.role,
            text: m.text,
        })
        .collect()
}

/// Project-dir candidates for a session's transcripts. Daemon-only sessions
/// (spawned this launch, not yet merged with a disk scan) carry the cwd's
/// last component in `project` instead of the real encoded directory — fall
/// back to encoding the session's cwd / project path.
fn project_dir_candidates(state: &GuiState, project: &str, session_id: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    if !project.is_empty() {
        candidates.push(project.to_string());
    }
    let prev = state.previous.lock().unwrap();
    if let Some(s) = prev.iter().find(|s| s.id == session_id) {
        for path in [s.cwd.as_deref(), Some(s.project_path.as_str())]
            .into_iter()
            .flatten()
            .filter(|p| !p.is_empty())
        {
            let encoded = encode_project_dir(path);
            if !candidates.contains(&encoded) {
                candidates.push(encoded);
            }
        }
    }
    candidates
}

/// Conversation transcript of a session (same parser as the TUI detail view).
#[tauri::command]
fn get_conversation(
    state: State<'_, GuiState>,
    project: String,
    session_id: String,
) -> Result<Vec<MessageDto>, String> {
    use clash::domain::ports::DataRepository;
    let mut messages = Vec::new();
    for proj in project_dir_candidates(&state, &project, &session_id) {
        messages = state
            .backend
            .load_conversation(&proj, &session_id)
            .map_err(|e| e.to_string())?;
        if !messages.is_empty() {
            break;
        }
    }
    Ok(to_message_dtos(messages))
}

/// Subagents of a session.
#[tauri::command]
fn get_subagents(
    state: State<'_, GuiState>,
    project: String,
    session_id: String,
) -> Result<Vec<clash::domain::entities::Subagent>, String> {
    use clash::domain::ports::DataRepository;
    let mut subagents = Vec::new();
    for proj in project_dir_candidates(&state, &project, &session_id) {
        subagents = state
            .backend
            .load_subagents(&proj, &session_id)
            .map_err(|e| e.to_string())?;
        if !subagents.is_empty() {
            break;
        }
    }
    Ok(subagents)
}

/// Conversation transcript of a subagent.
#[tauri::command]
fn get_subagent_conversation(
    state: State<'_, GuiState>,
    project: String,
    session_id: String,
    agent_id: String,
) -> Result<Vec<MessageDto>, String> {
    use clash::domain::ports::DataRepository;
    let mut messages = Vec::new();
    for proj in project_dir_candidates(&state, &project, &session_id) {
        messages = state
            .backend
            .load_subagent_conversation(&proj, &session_id, &agent_id)
            .map_err(|e| e.to_string())?;
        if !messages.is_empty() {
            break;
        }
    }
    Ok(to_message_dtos(messages))
}

/// Inbox messages for a team agent (`teams/{team}/inboxes/{agent}.json`).
#[tauri::command]
fn get_inbox(
    state: State<'_, GuiState>,
    team: String,
    agent: String,
) -> Result<Vec<clash::domain::entities::InboxMessage>, String> {
    use clash::domain::ports::DataRepository;
    state
        .backend
        .load_inbox(&team, &agent)
        .map_err(|e| e.to_string())
}

/// Session presets for a project directory (global + project + superset,
/// same precedence as the TUI's `n` picker).
#[tauri::command]
fn list_presets(project_dir: String) -> Vec<clash::domain::entities::Preset> {
    let global_config_dir = dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("clash");
    clash::infrastructure::fs::presets::load_presets(
        std::path::Path::new(&project_dir),
        &global_config_dir,
    )
}

/// True when `refs/heads/<name>` already exists in the repo at `dir` —
/// lets the workflow agent launch fail with a structured error the GUI can
/// turn into a "pick another branch name" prompt instead of a raw
/// `git worktree add` failure.
pub(crate) async fn branch_exists(dir: &str, name: &str) -> bool {
    let refname = format!("refs/heads/{}", name);
    tokio::process::Command::new("git")
        .args(["rev-parse", "--verify", "--quiet", &refname])
        .current_dir(dir)
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// One step of a launch, for the webview's status line.
///
/// A launch is a sequence of set-up steps ending in a spawn, and the slowest
/// of them — the worktree checkout — is 28k files and three quarters of a
/// minute on a large monorepo. A disabled button and no other sign of life is
/// indistinguishable from a wedged app, which is how it was read, so every
/// step announces itself and the long one carries git's own counters.
///
/// Structured rather than a ready-made sentence, on the `update-phase`
/// precedent: the wording belongs with the rest of the UI text, and the
/// backend has no business owning copy it cannot see rendered.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct LaunchStage {
    /// What the frontend is watching: the workflow item key
    /// (`<project>/<slug>`) for an agent launch, the session name for a
    /// worktree session. A launch repaints only its own line, so a second one
    /// running elsewhere can't take it over.
    key: String,
    /// One of the step names the frontend knows how to word.
    stage: &'static str,
    /// The branch being created or checked out, on the steps about one.
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    /// git's checkout counters — only on `checkout`.
    #[serde(skip_serializing_if = "Option::is_none")]
    percent: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    files: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total: Option<u32>,
}

/// Announce a launch step that carries no numbers — every step but `checkout`.
pub(crate) fn launch_stage(
    app: &tauri::AppHandle,
    key: &str,
    stage: &'static str,
    branch: Option<&str>,
) {
    let _ = app.emit(
        "launch-stage",
        LaunchStage {
            key: key.to_string(),
            stage,
            branch: branch.map(str::to_string),
            percent: None,
            files: None,
            total: None,
        },
    );
}

/// Create a git worktree for `project_path` named `name`:
/// `<parent>/<project>-worktrees/<name>`, new branch `name` forked from the
/// project's current branch. Returns `(worktree_path, source_branch)`.
/// Extracted from `create_worktree_session` (behavior-preserving); also used
/// by the workflow agent launch.
///
/// Announces itself to the webview as `launch-stage` events under `key`: one
/// `worktree` step, then a `checkout` per progress report from git.
pub(crate) async fn create_worktree(
    app: &tauri::AppHandle,
    key: &str,
    project_path: &str,
    name: &str,
) -> Result<(String, String), String> {
    let project_dir = std::path::Path::new(project_path);
    if !project_dir.is_dir() {
        return Err(format!("Not a directory: {}", project_path));
    }

    // Source branch = current branch of the project
    let git_branch = {
        let out = tokio::process::Command::new("git")
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .current_dir(project_path)
            .output()
            .await
            .map_err(|e| format!("git failed: {}", e))?;
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };

    let project_name = project_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("project");
    let worktree_base = project_dir
        .parent()
        .unwrap_or(project_dir)
        .join(format!("{}-worktrees", project_name));
    let worktree_path = worktree_base.join(name);
    std::fs::create_dir_all(&worktree_base).map_err(|e| e.to_string())?;

    let wt_str = worktree_path.to_string_lossy().to_string();
    let mut git_args = vec![wt_str.as_str(), "-b", name];
    if !git_branch.is_empty() {
        git_args.push(&git_branch);
    }
    launch_stage(app, key, "worktree", Some(name));
    clash::infrastructure::git::worktree_add(project_dir, &git_args, |p| {
        checkout_stage(app, key, name, p)
    })
    .await?;
    Ok((wt_str, git_branch))
}

/// One `checkout` launch step: git's own progress through a worktree checkout.
pub(crate) fn checkout_stage(
    app: &tauri::AppHandle,
    key: &str,
    branch: &str,
    p: clash::infrastructure::git::CheckoutProgress,
) {
    let _ = app.emit(
        "launch-stage",
        LaunchStage {
            key: key.to_string(),
            stage: "checkout",
            branch: Some(branch.to_string()),
            percent: Some(p.percent),
            files: Some(p.files),
            total: Some(p.total),
        },
    );
}

/// Create a git worktree and spawn a new session in it — the TUI's
/// worktree-spawn pipeline (worktree add -b <name> + register + daemon spawn).
#[tauri::command]
async fn create_worktree_session(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    name: String,
    project_path: String,
    cols: u16,
    rows: u16,
    agent: Option<String>,
) -> Result<String, String> {
    let agent = agent
        .as_deref()
        .map(clash::domain::entities::AgentKind::parse)
        .unwrap_or_else(|| state.config.get().default_agent());
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Name is required".to_string());
    }
    let (wt_str, git_branch) = create_worktree(&app, &name, &project_path, &name).await?;
    launch_stage(&app, &name, "spawn", None);

    let session_id = uuid::Uuid::now_v7().to_string();
    clash::infrastructure::hooks::registry::register(
        &session_id,
        &name,
        &wt_str,
        Some(git_branch.as_str()),
        agent,
        None,
        &Default::default(),
    );
    clash::infrastructure::hooks::save_session_name(
        state.backend.base_dir(),
        &session_id,
        &name,
        Some(&wt_str),
    );
    clash::infrastructure::hooks::write_session_status(
        state.backend.base_dir(),
        &session_id,
        "starting",
    );

    let launch = state.agents().fresh(agent, &session_id, &wt_str);
    let mut control = state.control.lock().await;
    ensure_connected(&mut control).await;
    control
        .create_session(
            &session_id,
            &launch.bin,
            &launch.args,
            Some(&wt_str),
            Some(name),
            cols,
            rows,
            launch.env.clone(),
            launch.raw_startup,
        )
        .await
        .map_err(|e| format!("Failed to spawn session: {}", e))?;

    Ok(session_id)
}

/// IDE picker item DTO (PickerItem has no Serialize derive).
#[derive(Clone, serde::Serialize)]
struct IdeDto {
    label: String,
    description: String,
    value: String,
}

/// Detected IDEs (same detection as the TUI's `e`).
#[tauri::command]
fn detect_ides(state: State<'_, GuiState>) -> Vec<IdeDto> {
    clash::infrastructure::ide::detect_ides(&state.config_ides())
        .into_iter()
        .map(|i| IdeDto {
            label: i.label,
            description: i.description,
            value: i.value,
        })
        .collect()
}

/// Open a project directory in an IDE. `value` is the picker value
/// ("code", "cursor", or "terminal:nvim" for terminal editors).
#[tauri::command]
fn open_in_ide(value: String, project_dir: String) -> Result<(), String> {
    if let Some(cmd) = value.strip_prefix("terminal:") {
        // No host terminal in GUI context: Fallback strategy opens the
        // platform terminal app (Terminal.app / x-terminal-emulator).
        clash::infrastructure::windowing::terminal_spawn::open_command(
            cmd,
            &[&project_dir],
            None,
            false,
            0,
            0,
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    } else {
        clash::infrastructure::ide::open_ide(&value, &project_dir)
    }
}

/// Stash all running sessions (the TUI's `S`): quit-stash marker first,
/// then statuses idle, then daemon kill — same order as the reducer.
#[tauri::command]
async fn stash_all(state: State<'_, GuiState>) -> Result<usize, String> {
    let mut control = state.control.lock().await;
    ensure_connected(&mut control).await;
    let infos = control.list_sessions().await.unwrap_or_default();
    let ids: Vec<String> = infos.iter().map(|i| i.session_id.clone()).collect();
    if ids.is_empty() {
        return Ok(0);
    }
    clash::infrastructure::hooks::write_quit_stashed(&ids);
    for id in &ids {
        clash::infrastructure::hooks::write_session_status(state.backend.base_dir(), id, "idle");
    }
    for id in &ids {
        let _ = control.kill_session(id).await;
    }
    state.attached.lock().await.clear();
    Ok(ids.len())
}

/// Adopt a wild claude process into the daemon (the TUI's takeover):
/// best-effort kill of the outside process, then respawn with --resume
/// under our daemon. The frontend opens the terminal right after, so
/// takeover-and-attach is a single click.
#[tauri::command]
async fn takeover_wild(
    state: State<'_, GuiState>,
    session_id: String,
    pid: u32,
    cwd: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    clash::infrastructure::process_scan::kill_wild_process(pid).await;

    // A wild row is an unregistered transcript: `relaunch` finds its agent
    // from where the transcript lives.
    let launch = {
        let registry = clash::infrastructure::hooks::registry::load();
        state.agents().relaunch(
            &registry,
            &session_id,
            if cwd.is_empty() { None } else { Some(&cwd) },
        )
    };
    let mut control = state.control.lock().await;
    ensure_connected(&mut control).await;
    control
        .create_session(
            &session_id,
            &launch.bin,
            &launch.args,
            if cwd.is_empty() { None } else { Some(&cwd) },
            None,
            cols,
            rows,
            launch.env.clone(),
            launch.raw_startup,
        )
        .await
        .map_err(|e| format!("Failed to adopt session: {}", e))
}

/// Create a team directly on the filesystem (config.json under the teams
/// dir — same write the TUI's team create performs). `claude team create`
/// is NOT a real CLI subcommand; shelling out silently fed it as a prompt.
#[tauri::command]
fn create_team(
    state: State<'_, GuiState>,
    name: String,
    description: String,
) -> Result<(), String> {
    use clash::domain::ports::DataRepository;
    state
        .backend
        .create_team(name.trim(), description.trim())
        .map_err(|e| e.to_string())
}

/// Delete a team and its tasks (same backend call as the TUI).
#[tauri::command]
fn delete_team(state: State<'_, GuiState>, name: String) -> Result<(), String> {
    use clash::domain::ports::DataRepository;
    state.backend.delete_team(&name).map_err(|e| e.to_string())
}

/// Load a team fresh from disk, apply a pure mutation (the shared
/// `Team` helpers — same logic the TUI reducer uses), persist atomically.
fn mutate_team(
    state: &State<'_, GuiState>,
    name: &str,
    change: impl FnOnce(&mut clash::domain::entities::Team) -> Result<(), String>,
) -> Result<(), String> {
    use clash::domain::ports::DataRepository;
    let mut team = state
        .backend
        .load_teams()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|t| t.name == name)
        .ok_or_else(|| format!("Team '{}' not found", name))?;
    change(&mut team)?;
    state.backend.update_team(&team).map_err(|e| e.to_string())
}

/// Replace a team's description.
#[tauri::command]
fn update_team_description(
    state: State<'_, GuiState>,
    name: String,
    description: String,
) -> Result<(), String> {
    mutate_team(&state, &name, |t| {
        t.set_description(&description);
        Ok(())
    })
}

/// Add a member to a team (empty agent_type = general-purpose, empty
/// model = inherit).
#[tauri::command]
fn add_team_member(
    state: State<'_, GuiState>,
    team: String,
    name: String,
    agent_type: String,
    model: String,
) -> Result<(), String> {
    mutate_team(&state, &team, |t| t.add_member(&name, &agent_type, &model))
}

/// Remove a member from a team by name.
#[tauri::command]
fn remove_team_member(
    state: State<'_, GuiState>,
    team: String,
    member: String,
) -> Result<(), String> {
    mutate_team(&state, &team, |t| t.remove_member(&member))
}

/// Change a member's model (empty = inherit).
#[tauri::command]
fn set_team_member_model(
    state: State<'_, GuiState>,
    team: String,
    member: String,
    model: String,
) -> Result<(), String> {
    mutate_team(&state, &team, |t| t.set_member_model(&member, &model))
}

/// Change a member's agent type (empty = general-purpose).
#[tauri::command]
fn set_team_member_type(
    state: State<'_, GuiState>,
    team: String,
    member: String,
    agent_type: String,
) -> Result<(), String> {
    mutate_team(&state, &team, |t| t.set_member_type(&member, &agent_type))
}

/// Replace a member's system prompt.
#[tauri::command]
fn set_team_member_prompt(
    state: State<'_, GuiState>,
    team: String,
    member: String,
    prompt: String,
) -> Result<(), String> {
    mutate_team(&state, &team, |t| t.set_member_prompt(&member, &prompt))
}

/// Rename a member within a team.
#[tauri::command]
fn rename_team_member(
    state: State<'_, GuiState>,
    team: String,
    old: String,
    new: String,
) -> Result<(), String> {
    mutate_team(&state, &team, |t| t.rename_member(&old, &new))
}

/// Rename a team (moves its config and tasks dirs).
#[tauri::command]
fn rename_team(state: State<'_, GuiState>, old: String, new: String) -> Result<(), String> {
    use clash::domain::ports::DataRepository;
    state
        .backend
        .rename_team(old.trim(), new.trim())
        .map_err(|e| e.to_string())
}

/// Load a task fresh, apply a pure mutation, persist it.
fn mutate_task(
    state: &State<'_, GuiState>,
    team: &str,
    task_id: &str,
    change: impl FnOnce(&mut clash::domain::entities::Task),
) -> Result<(), String> {
    use clash::domain::ports::DataRepository;
    let mut task = state
        .backend
        .load_tasks(team)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|t| t.id == task_id)
        .ok_or_else(|| format!("Task '{}' not found", task_id))?;
    change(&mut task);
    state
        .backend
        .write_task(team, &task)
        .map_err(|e| e.to_string())
}

/// Create a task in a team (millisecond-timestamp id, like the TUI reducer).
#[tauri::command]
fn create_task(
    state: State<'_, GuiState>,
    team: String,
    subject: String,
    description: String,
) -> Result<(), String> {
    use clash::domain::ports::DataRepository;
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
        .to_string();
    let task = clash::domain::entities::Task {
        id,
        subject: subject.trim().to_string(),
        description: description.trim().to_string(),
        ..Default::default()
    };
    state
        .backend
        .write_task(&team, &task)
        .map_err(|e| e.to_string())
}

/// Advance a task's status one step (pending → in_progress → completed → …).
#[tauri::command]
fn cycle_task_status(
    state: State<'_, GuiState>,
    team: String,
    task_id: String,
) -> Result<(), String> {
    mutate_task(&state, &team, &task_id, |t| t.status = t.status.next())
}

/// Set a task's status to an explicit value (`pending`, `in_progress`,
/// `completed`, `blocked`).
#[tauri::command]
fn set_task_status(
    state: State<'_, GuiState>,
    team: String,
    task_id: String,
    status: String,
) -> Result<(), String> {
    use clash::domain::entities::TaskStatus;
    let status = match status.as_str() {
        "in_progress" => TaskStatus::InProgress,
        "completed" => TaskStatus::Completed,
        "blocked" => TaskStatus::Blocked,
        "pending" => TaskStatus::Pending,
        other => return Err(format!("Unknown status: {}", other)),
    };
    mutate_task(&state, &team, &task_id, |t| t.status = status)
}

/// Assign (or clear, with an empty string) a task's owner.
#[tauri::command]
fn set_task_owner(
    state: State<'_, GuiState>,
    team: String,
    task_id: String,
    owner: String,
) -> Result<(), String> {
    let owner = owner.trim().to_string();
    mutate_task(&state, &team, &task_id, |t| {
        t.owner = if owner.is_empty() { None } else { Some(owner) };
    })
}

/// Delete a task from a team.
#[tauri::command]
fn delete_task(state: State<'_, GuiState>, team: String, task_id: String) -> Result<(), String> {
    use clash::domain::ports::DataRepository;
    state
        .backend
        .delete_task(&team, &task_id)
        .map_err(|e| e.to_string())
}

/// Update phase DTO (UpdatePhase has no Serialize derive).
#[derive(Clone, serde::Serialize)]
struct UpdatePhaseDto {
    phase: String,
    version: Option<String>,
    message: Option<String>,
}

/// Background release check for the GUI's startup / periodic announcement.
/// `Some(version)` only when a newer release exists; an up-to-date build, a
/// disabled check and a failed network call are all `None` — a background
/// check has nothing to say about any of them.
#[tauri::command]
async fn check_update(state: tauri::State<'_, GuiState>) -> Result<Option<String>, String> {
    if !state.config.get().general.update_check {
        return Ok(None);
    }
    Ok(
        match clash::infrastructure::update::check_for_update().await {
            Some(clash::infrastructure::update::UpdateCheck::Available { version, .. }) => {
                Some(version)
            }
            _ => None,
        },
    )
}

/// Whether the background release check runs (`general.update_check`).
#[tauri::command]
fn get_update_check(state: tauri::State<'_, GuiState>) -> bool {
    state.config.get().general.update_check
}

#[tauri::command]
fn set_update_check(state: tauri::State<'_, GuiState>, enabled: bool) -> Result<bool, String> {
    state
        .config
        .set_json(&[("general.update_check", serde_json::Value::Bool(enabled))])
        .map_err(|e| e.to_string())?;
    Ok(state.config.get().general.update_check)
}

/// Self-update: runs the shared updater (installs both clash and clash-gui),
/// streaming phases to the webview as `update-phase` events.
#[tauri::command]
fn start_update(app: tauri::AppHandle) {
    use clash::application::state::UpdatePhase;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    tauri::async_runtime::spawn(async move {
        clash::infrastructure::update::perform_update(tx).await;
    });
    tauri::async_runtime::spawn(async move {
        while let Some(phase) = rx.recv().await {
            let dto = match phase {
                UpdatePhase::Checking => UpdatePhaseDto {
                    phase: "checking".into(),
                    version: None,
                    message: None,
                },
                UpdatePhase::Downloading { version } => UpdatePhaseDto {
                    phase: "downloading".into(),
                    version: Some(version),
                    message: None,
                },
                UpdatePhase::Extracting => UpdatePhaseDto {
                    phase: "extracting".into(),
                    version: None,
                    message: None,
                },
                UpdatePhase::Installing => UpdatePhaseDto {
                    phase: "installing".into(),
                    version: None,
                    message: None,
                },
                UpdatePhase::Done { version } => UpdatePhaseDto {
                    phase: "done".into(),
                    version: Some(version),
                    message: None,
                },
                UpdatePhase::Failed { message } => UpdatePhaseDto {
                    phase: "failed".into(),
                    version: None,
                    message: Some(message),
                },
            };
            let done = matches!(dto.phase.as_str(), "done" | "failed");
            let _ = app.emit("update-phase", dto);
            if done {
                break;
            }
        }
    });
}

#[tauri::command]
fn get_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Relaunch the app binary — offered after a self-update so the new
/// version takes over.
///
/// clash performs the relaunch itself rather than calling
/// `AppHandle::restart()`, for two reasons that each cost a real incident.
/// Off the main thread — where every async command runs — `restart()` parks
/// its caller in `sleep(Duration::MAX)` forever and hands the re-exec to the
/// event loop; that park held a Tokio worker and the runtime's IO/time driver
/// with it, so the second quit-stash on the `ExitRequested` it triggered hung
/// the exit (see `GuiState::stashed`). And its relaunch fails *silently*: it
/// reports through the `log` facade, which clash does not bridge into
/// clash.log, and it refuses any executable path containing a symlink — so a
/// launch through `/usr/local/bin/clash-gui` would exit and never come back,
/// with nothing in the log to say why.
///
/// Order: stash-and-wait first, so sessions are left resumable rather than
/// SIGHUP'd by the exit and so the new instance never meets a live PTY it
/// would resume a second copy of; then spawn the new binary, logged either
/// way; then `app.exit(0)`, which walks the ordinary `ExitRequested` → `Exit`
/// route — the exit-stash handler finds the flag set and does nothing, and
/// tao ends the process. Nothing parks. A failed spawn returns the error
/// instead of exiting: an app that is still running beats one that vanished.
#[tauri::command]
async fn restart_app(state: State<'_, GuiState>, app: tauri::AppHandle) -> Result<(), String> {
    stash_and_wait(state.inner()).await;
    let (exe, pid) = relaunch_self().inspect_err(|e| tracing::error!("restart: {}", e))?;
    tracing::info!("restart: relaunched {} as pid {}", exe.display(), pid);
    app.exit(0);
    Ok(())
}

/// Spawn a fresh instance of this binary with our own arguments. The path is
/// resolved through symlinks so a PATH link relaunches the real file — the
/// updater replaced that file, not the link.
fn relaunch_self() -> Result<(std::path::PathBuf, u32), String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot locate own binary: {}", e))?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let pid = spawn_reaped(std::process::Command::new(&exe).args(std::env::args_os().skip(1)))
        .map_err(|e| format!("cannot relaunch {}: {}", exe.display(), e))?;
    Ok((exe, pid))
}

/// Parse a terminal notification escape sequence from raw PTY output.
///
/// Supports the two formats cmux popularized for agent workflows:
/// - OSC 777: `ESC]777;notify;<title>;<body>(BEL|ESC\)`
/// - OSC 9:   `ESC]9;<message>(BEL|ESC\)`
fn parse_osc_notification(bytes: &[u8]) -> Option<(String, String)> {
    fn payload_until_st(rest: &[u8]) -> Option<&[u8]> {
        for (i, w) in rest.iter().enumerate() {
            match w {
                0x07 => return Some(&rest[..i]),
                0x1b if rest.get(i + 1) == Some(&b'\\') => return Some(&rest[..i]),
                _ => {}
            }
        }
        None
    }
    // OSC 777
    if let Some(pos) = bytes.windows(13).position(|w| w == b"\x1b]777;notify;") {
        let payload = payload_until_st(&bytes[pos + 13..])?;
        let text = String::from_utf8_lossy(payload);
        let (title, body) = text.split_once(';').unwrap_or((&text, ""));
        return Some((title.to_string(), body.to_string()));
    }
    // OSC 9
    if let Some(pos) = bytes.windows(3).position(|w| w == b"\x1b]9") {
        let rest = &bytes[pos + 3..];
        // Must be `ESC]9;` exactly — exclude OSC 99, OSC 9;4 progress etc.
        if rest.first() == Some(&b';') {
            let payload = payload_until_st(&rest[1..])?;
            let text = String::from_utf8_lossy(payload).to_string();
            if !text.is_empty() && !text.starts_with("4;") {
                return Some(("clash session".to_string(), text));
            }
        }
    }
    None
}

/// Listening TCP ports of a session's process tree (cmux shows ports per
/// workspace; we expose them per session, on demand from the details panel).
#[tauri::command]
async fn get_session_ports(
    state: State<'_, GuiState>,
    session_id: String,
) -> Result<Vec<String>, String> {
    // Root pid: daemon-owned session, or wild pid from the session list
    let pid = {
        let mut control = state.control.lock().await;
        ensure_connected(&mut control).await;
        let daemon_pid = control
            .list_sessions()
            .await
            .ok()
            .and_then(|infos| infos.into_iter().find(|i| i.session_id == session_id))
            .map(|i| i.pid);
        daemon_pid.or_else(|| {
            let prev = state.previous.lock().unwrap();
            prev.iter()
                .find(|s| s.id == session_id)
                .and_then(|s| s.wild_pid)
        })
    };
    let Some(root) = pid else {
        return Ok(Vec::new());
    };

    // Collect the process tree (root + descendants), then lsof their ports.
    let mut pids = vec![root.to_string()];
    if let Ok(out) = tokio::process::Command::new("pgrep")
        .args(["-P", &root.to_string()])
        .output()
        .await
    {
        pids.extend(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty()),
        );
    }
    let out = tokio::process::Command::new("lsof")
        .args([
            "-a",
            "-iTCP",
            "-sTCP:LISTEN",
            "-P",
            "-n",
            "-p",
            &pids.join(","),
        ])
        .output()
        .await
        .map_err(|e| format!("lsof failed: {}", e))?;
    let mut ports: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .skip(1)
        .filter_map(|line| {
            line.split_whitespace()
                .nth(8)
                .and_then(|addr| addr.rsplit(':').next())
                .map(String::from)
        })
        .collect();
    ports.sort();
    ports.dedup();
    Ok(ports)
}

// ── GUI state persistence (workspaces: layout + session ownership) ──
// Disk-backed because the bare-binary WKWebView's localStorage is not
// reliably persisted across restarts.

fn gui_state_path() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("clash").join("gui-state.json"))
}

#[tauri::command]
fn save_gui_state(state_json: String) -> Result<(), String> {
    let path = gui_state_path().ok_or("no data dir")?;
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    clash::infrastructure::fs::atomic::write_atomic(&path, state_json.as_bytes())
        .map_err(|e| e.to_string())?;
    remote::note_gui_state(&state_json);
    Ok(())
}

#[tauri::command]
fn load_gui_state() -> Result<String, String> {
    let path = gui_state_path().ok_or("no data dir")?;
    match std::fs::read_to_string(&path) {
        Ok(s) => {
            remote::note_gui_state(&s);
            Ok(s)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.to_string()),
    }
}

// ── Embedded browser panel (cmux-style child webviews, one per tab) ─

const BROWSER_LABEL_PREFIX: &str = "embedded-browser";

fn browser_tab_label(tab: &str) -> String {
    format!("{}-{}", BROWSER_LABEL_PREFIX, tab)
}

fn browser_tab(app: &tauri::AppHandle, tab: &str) -> Option<tauri::Webview> {
    app.webviews().get(&browser_tab_label(tab)).cloned()
}

fn set_browser_bounds(wv: &tauri::Webview, x: f64, y: f64, w: f64, h: f64) {
    let _ = wv.set_position(tauri::LogicalPosition::new(x, y));
    let _ = wv.set_size(tauri::LogicalSize::new(w, h));
}

/// Offset between the frontend's coordinate space (the main webview's
/// DOM viewport, where pane slot rects are measured) and the space wry
/// positions child webviews in (the window's content view). Two parts:
/// the main webview's frame inset inside the content view, plus its
/// safe-area inset — the window uses a full-size content view, so in
/// windowed mode WKWebView pushes the page content down by the title-bar
/// height (~32px) while the view itself still spans the full window.
/// A child webview placed with raw DOM coordinates therefore lands a
/// title-bar height too high, covering the browser pane's chrome strip
/// (address bar + nav buttons). Fullscreen has no title bar and no
/// inset. Measured live so windowed⇄fullscreen transitions re-sync
/// correctly (the frontend re-reports bounds on every resize).
async fn browser_coord_offset(app: &tauri::AppHandle) -> (f64, f64) {
    #[cfg(target_os = "macos")]
    {
        let Some(main) = app.get_webview("main") else {
            tracing::warn!("browser_coord_offset: no main webview");
            return (0.0, 0.0);
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        let sent = main.with_webview(move |pw| {
            use objc2::runtime::AnyObject;
            let offset = unsafe {
                let wk: *mut AnyObject = pw.inner().cast();
                let superview: *mut AnyObject = objc2::msg_send![wk, superview];
                if superview.is_null() {
                    tracing::warn!("browser_coord_offset: main webview has no superview");
                    (0.0, 0.0)
                } else {
                    let mf: objc2_foundation::NSRect = objc2::msg_send![wk, frame];
                    let flipped: bool = objc2::msg_send![superview, isFlipped];
                    let top = if flipped {
                        mf.origin.y
                    } else {
                        let sf: objc2_foundation::NSRect = objc2::msg_send![superview, frame];
                        sf.size.height - (mf.origin.y + mf.size.height)
                    };
                    let insets: objc2_foundation::NSEdgeInsets =
                        objc2::msg_send![wk, safeAreaInsets];
                    (mf.origin.x + insets.left, top + insets.top)
                }
            };
            let _ = tx.send(offset);
        });
        if sent.is_err() {
            return (0.0, 0.0);
        }
        rx.await.unwrap_or((0.0, 0.0))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        (0.0, 0.0)
    }
}

/// Open (or navigate) the browser tab's child webview, positioned over
/// the tab's pane slot rect reported by the frontend. Visibility of other
/// tabs is the frontend's responsibility (tabs can live in different panes).
#[tauri::command]
async fn browser_open(
    app: tauri::AppHandle,
    tab: String,
    url: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Result<(), String> {
    let parsed: tauri::Url = url.parse().map_err(|e| format!("bad url: {}", e))?;
    let (dx, dy) = browser_coord_offset(&app).await;
    let (x, y) = (x + dx, y + dy);
    if let Some(wv) = browser_tab(&app, &tab) {
        tracing::info!(%tab, %url, "browser_open: navigating existing webview");
        wv.navigate(parsed).map_err(|e| e.to_string())?;
        set_browser_bounds(&wv, x, y, w, h);
        let _ = wv.show();
        return Ok(());
    }
    tracing::info!(%tab, %url, x, y, w, h, "browser_open: creating child webview");
    let win = app.get_window("main").ok_or("no main window")?;
    // add_child must run on the main thread on macOS.
    let win2 = win.clone();
    let label = browser_tab_label(&tab);
    let app2 = app.clone();
    let app3 = app.clone();
    let tab2 = tab.clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    win.run_on_main_thread(move || {
        // Navigation lifecycle → frontend (spinner, stop button, URL bar,
        // tab label) without polling lag.
        let builder =
            tauri::webview::WebviewBuilder::new(label, tauri::WebviewUrl::External(parsed))
                .on_page_load(move |_wv, payload| {
                    let event = match payload.event() {
                        tauri::webview::PageLoadEvent::Started => "started",
                        tauri::webview::PageLoadEvent::Finished => "finished",
                    };
                    tracing::info!(tab = %tab2, event, url = %payload.url(), "browser page load");
                    let _ = app2.emit(
                        "browser-nav",
                        serde_json::json!({
                            "tab": tab2,
                            "event": event,
                            "url": payload.url().to_string(),
                        }),
                    );
                })
                // A link that wants a new window/tab (target="_blank",
                // window.open) opens a new clash browser tab instead of being
                // swallowed by WKWebView or replacing the current tab.
                .on_new_window(move |url, _features| {
                    tracing::info!(%url, "browser: new-window request → new tab");
                    let _ = app3.emit("browser-open-tab", url.to_string());
                    tauri::webview::NewWindowResponse::Deny
                });
        let res = win2
            .add_child(
                builder,
                tauri::LogicalPosition::new(x, y),
                tauri::LogicalSize::new(w, h),
            )
            .map(|_| ())
            .map_err(|e| e.to_string());
        if let Err(e) = &res {
            tracing::warn!(error = %e, "browser_open: add_child failed");
        }
        let _ = tx.send(res);
    })
    .map_err(|e| e.to_string())?;
    rx.await.map_err(|e| e.to_string())??;
    if let Some(wv) = browser_tab(&app, &tab) {
        let _ = wv.show();
    }
    Ok(())
}

/// Per-tab bounds — each browser tab can live in a different pane.
#[tauri::command]
async fn browser_set_bounds(
    app: tauri::AppHandle,
    tab: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Result<(), String> {
    let (dx, dy) = browser_coord_offset(&app).await;
    let wv = browser_tab(&app, &tab).ok_or("no such tab")?;
    set_browser_bounds(&wv, x + dx, y + dy, w, h);
    Ok(())
}

/// Show/hide one tab's webview (pane/workspace visibility, zoom, dialogs).
#[tauri::command]
fn browser_set_visible(app: tauri::AppHandle, tab: String, visible: bool) -> Result<(), String> {
    let wv = browser_tab(&app, &tab).ok_or("no such tab")?;
    if visible {
        wv.show().map_err(|e| e.to_string())
    } else {
        wv.hide().map_err(|e| e.to_string())
    }
}

/// Page zoom (1.0 = 100%).
#[tauri::command]
fn browser_set_zoom(app: tauri::AppHandle, tab: String, factor: f64) -> Result<(), String> {
    let wv = browser_tab(&app, &tab).ok_or("no such tab")?;
    wv.set_zoom(factor.clamp(0.25, 5.0))
        .map_err(|e| e.to_string())
}

/// Stop loading the current page.
#[tauri::command]
fn browser_stop(app: tauri::AppHandle, tab: String) -> Result<(), String> {
    browser_tab(&app, &tab)
        .ok_or("no such tab")?
        .eval("window.stop()")
        .map_err(|e| e.to_string())
}

/// Open the native DevTools window for the tab's page.
#[tauri::command]
fn browser_devtools(app: tauri::AppHandle, tab: String) -> Result<(), String> {
    let wv = browser_tab(&app, &tab).ok_or("no such tab")?;
    wv.open_devtools();
    Ok(())
}

#[tauri::command]
fn browser_navigate(app: tauri::AppHandle, tab: String, url: String) -> Result<(), String> {
    let parsed: tauri::Url = url.parse().map_err(|e| format!("bad url: {}", e))?;
    browser_tab(&app, &tab)
        .ok_or("no such tab")?
        .navigate(parsed)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn browser_history(app: tauri::AppHandle, tab: String, delta: i32) -> Result<(), String> {
    browser_tab(&app, &tab)
        .ok_or("no such tab")?
        .eval(format!("history.go({})", delta))
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn browser_reload(app: tauri::AppHandle, tab: String) -> Result<(), String> {
    browser_tab(&app, &tab)
        .ok_or("no such tab")?
        .eval("location.reload()")
        .map_err(|e| e.to_string())
}

/// Current page URL. Do NOT go through `Webview::url()` here: wry's macOS
/// impl unwraps WKWebView's `URL` property, which is nil until the first
/// navigation commits, and that panic happens on the tao event loop thread
/// and aborts the whole app (with the tab persisted in gui-state.json, the
/// abort then replays on every launch). Read the property directly with a
/// nil check instead; empty string = no committed navigation yet.
#[tauri::command]
async fn browser_get_url(app: tauri::AppHandle, tab: String) -> Result<String, String> {
    let wv = browser_tab(&app, &tab).ok_or("no such tab")?;
    #[cfg(target_os = "macos")]
    {
        use objc2::rc::Retained;
        use objc2::runtime::AnyObject;
        use objc2_foundation::NSURL;

        let (tx, rx) = tokio::sync::oneshot::channel();
        wv.with_webview(move |pw| {
            let wk: *mut AnyObject = pw.inner().cast();
            let url = unsafe {
                let url: Option<Retained<NSURL>> = objc2::msg_send![wk, URL];
                url.and_then(|u| u.absoluteString()).map(|s| s.to_string())
            };
            let _ = tx.send(url.unwrap_or_default());
        })
        .map_err(|e| e.to_string())?;
        rx.await.map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        wv.url().map(|u| u.to_string()).map_err(|e| e.to_string())
    }
}

/// Close one tab's webview.
#[tauri::command]
fn browser_close_tab(app: tauri::AppHandle, tab: String) -> Result<(), String> {
    if let Some(wv) = browser_tab(&app, &tab) {
        let _ = wv.close();
    }
    Ok(())
}

/// Frontend log bridge — the main webview's console is invisible in
/// release builds; frontend errors and browser-tab lifecycle events are
/// forwarded here so they land in clash.log.
#[tauri::command]
fn gui_log(msg: String) {
    tracing::info!(%msg, "frontend");
}

/// Open a URL in the system default browser.
#[tauri::command]
fn open_external(url: String) -> Result<(), String> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("only http(s) urls".to_string());
    }
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(not(target_os = "macos"))]
    let cmd = "xdg-open";
    spawn_reaped(std::process::Command::new(cmd).arg(&url))
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Write text to the system clipboard. Used by the embedded terminals'
/// ⌘C/Ctrl+Shift+C copy: xterm's canvas selection isn't a DOM selection, so
/// the webview's native copy can't reach it. Goes through the clipboard
/// plugin's Rust API, which is reliable where `navigator.clipboard` is not.
#[tauri::command]
fn clipboard_write_text(app: tauri::AppHandle, text: String) -> Result<(), String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    app.clipboard().write_text(text).map_err(|e| e.to_string())
}

/// Read text from the system clipboard. Used by the embedded terminals'
/// ⌘V/Ctrl+Shift+V paste; the frontend feeds the result through
/// `term.paste()` so bracketed-paste mode is honored.
#[tauri::command]
fn clipboard_read_text(app: tauri::AppHandle) -> Result<String, String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    // An empty/non-text clipboard surfaces as an error in the plugin; treat
    // that as "nothing to paste" rather than propagating a failure.
    Ok(app.clipboard().read_text().unwrap_or_default())
}

/// Store a file dropped onto a terminal and return its path. The window has
/// native file drops off, so the page sees the bytes but never the path; the
/// frontend types the returned path into the session instead.
#[tauri::command]
async fn save_dropped_file(name: String, data: String) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &data)
            .map_err(|e| format!("bad file data: {e}"))?;
        let dir = clash::infrastructure::config::Config::clash_data_dir().join("drops");
        clash::infrastructure::drops::save_dropped_file(&dir, &name, &bytes)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// (Re)connect the control client if the connection was lost.
async fn ensure_connected(client: &mut DaemonClient) {
    if !client.is_connected() {
        // The error is swallowed on purpose — every caller degrades to "no
        // daemon data this cycle" rather than failing — but on the shutdown
        // path that degradation means *nothing was stashed*, and a session
        // coming back errored with no explanation is the kind of thing that
        // costs an afternoon. One line, at debug, where the cycle is noisy.
        if let Err(e) = client.connect().await {
            tracing::debug!("daemon connect failed: {}", e);
        }
    }
}

/// Quit-stash all running sessions and **wait until each is actually dead**.
///
/// Same sequence as the TUI's quit — marker first, then statuses idle, then
/// daemon kill — but with the wait the TUI's `check_shutdown` also performs.
/// `PtySession::kill()` is graceful: it writes `/exit` to the PTY and only
/// escalates to SIGTERM/SIGKILL after 3s/6s, so a session stays alive for a
/// beat after the kill request. If the process exits (window close) or
/// re-execs (`app.restart()` on update) before Claude has acted on `/exit`,
/// the daemon and its PTY children die by SIGHUP (master fd close) mid-write
/// and the conversation isn't left cleanly resumable — the session shows as
/// errored, not stashed, on the next launch. Polling `is_alive` until it
/// clears (mirrors `reload_session`) closes that race. ~8s cap covers the
/// SIGKILL escalation (6s); Claude normally exits on `/exit` well under 1s.
async fn stash_and_wait(state: &GuiState) {
    // Claim the stash. Returns false to every later caller, whichever exit
    // route they came from — see `GuiState::stashed` for why a second run is
    // not merely wasteful but unrecoverable.
    if state
        .stashed
        .swap(true, std::sync::atomic::Ordering::SeqCst)
    {
        tracing::info!("shutdown: sessions already stashed, skipping");
        return;
    }
    SHUTDOWN_BEGAN.store(true, std::sync::atomic::Ordering::SeqCst);
    let ids: Vec<String> = {
        let mut control = state.control.lock().await;
        ensure_connected(&mut control).await;
        let infos = control.list_sessions().await.unwrap_or_default();
        let ids: Vec<String> = infos.iter().map(|i| i.session_id.clone()).collect();
        if ids.is_empty() {
            return;
        }
        clash::infrastructure::hooks::write_quit_stashed(&ids);
        for id in &ids {
            clash::infrastructure::hooks::write_session_status(
                state.backend.base_dir(),
                id,
                "idle",
            );
        }
        for id in &ids {
            let _ = control.kill_session(id).await;
        }
        ids
    };
    // Poll until every stashed session is gone — re-locking each round so the
    // control mutex isn't held across the sleeps.
    for _ in 0..40 {
        let any_alive = {
            let mut control = state.control.lock().await;
            ensure_connected(&mut control).await;
            match control.list_sessions().await {
                Ok(infos) => infos
                    .iter()
                    .any(|i| i.is_alive && ids.contains(&i.session_id)),
                Err(_) => false,
            }
        };
        if !any_alive {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

/// How long the exit handler will wait for the quit-stash before exiting
/// anyway. Generous: `stash_and_wait` polls for up to ~8s by design.
const QUIT_STASH_DEADLINE: std::time::Duration = std::time::Duration::from_secs(12);

/// Quit-stash on app exit. Runs synchronously in the window-close / exit
/// handler so it completes (children fully stopped) before the process exits.
///
/// **Bounded with std primitives, not `tokio::time::timeout`.** This runs on
/// the main thread, and the reason it can hang is that the Tokio drivers have
/// stopped (see `GuiState::stashed`) — a Tokio timer would be waiting on the
/// very clock that is not being driven. A `std::sync::mpsc` deadline is
/// immune to that: whatever wedges the stash, the app exits instead of
/// freezing. Leaving sessions un-stashed costs a conversation coming back
/// errored; freezing costs the user a `kill -9` and every session anyway.
fn quit_stash(app: tauri::AppHandle) {
    use tauri::Manager;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("clash-quit-stash".into())
        // An owned `AppHandle` rather than a borrowed `&GuiState`: the handle
        // is `Send + 'static`, so the state can be resolved inside the thread
        // instead of borrowed across it.
        .spawn(move || {
            if let Some(state) = app.try_state::<GuiState>() {
                tauri::async_runtime::block_on(stash_and_wait(&state));
            }
            let _ = tx.send(());
        })
        .map(|_| ())
        .unwrap_or_else(|e| tracing::error!("shutdown: could not spawn the stash thread: {}", e));
    match rx.recv_timeout(QUIT_STASH_DEADLINE) {
        Ok(()) => {}
        Err(_) => tracing::error!(
            "shutdown: quit-stash did not finish in {}s — exiting anyway; \
             sessions may come back errored instead of stashed",
            QUIT_STASH_DEADLINE.as_secs()
        ),
    }
}

/// Consume the quit-stash marker written on the previous exit and force the
/// listed sessions back to "idle". A Claude `Stop` hook firing while the app
/// tears down can overwrite the quit "idle" status with "waiting"; without
/// this repair the GUI shows a dead session as active on the next launch and
/// resuming it fails. Mirrors the TUI's restore_sessions repair
/// (src/infrastructure/app.rs). The marker is taken (read + deleted) so it
/// only applies once.
fn repair_quit_stashed(base_dir: &std::path::Path) {
    let stashed = clash::infrastructure::hooks::take_quit_stashed();
    if stashed.is_empty() {
        return;
    }
    let statuses = clash::infrastructure::hooks::read_all_statuses(base_dir);
    for id in &stashed {
        let needs_repair = statuses
            .get(id.as_str())
            .map(|(s, _)| *s != clash::domain::entities::SessionStatus::Stashed)
            .unwrap_or(true);
        if needs_repair {
            tracing::info!("Repairing quit-stash status for session {}", id);
            clash::infrastructure::hooks::write_session_status(base_dir, id, "idle");
        }
    }
}

fn main() {
    // Same clash.log as the TUI — Finder/Dock launches have no usable
    // stderr, so file logging is the only trail for GUI sessions.
    match clash::infrastructure::logging::open_log_file() {
        Some(log_file) => tracing_subscriber::fmt()
            .with_writer(log_file)
            .with_ansi(false)
            .with_target(false)
            .with_max_level(tracing::Level::INFO)
            .init(),
        None => tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .init(),
    }
    install_exit_diagnostics();

    // Launched from Finder/Dock the app gets launchd's minimal PATH —
    // without this, `claude` can't be found and session spawns fail.
    clash::infrastructure::env_path::adopt_login_shell_path();

    // One shared handle, not an owned copy per call site: a live reload has to
    // be observable by every reader at once.
    let config = ConfigHandle::load();
    let settings = config.get();
    let data_dir: PathBuf = settings.claude_dir();
    if let Some(error) = config.error() {
        // The frontend surfaces this as a banner via `config_get`; log it too so
        // a broken config is diagnosable from clash.log alone.
        tracing::error!("config not loaded: {}", error);
    }

    let (wild_processes_tx, wild_processes_rx) = tokio::sync::watch::channel(Vec::new());

    let state = GuiState {
        backend: FsBackend::new(data_dir)
            .with_scratch_dir(settings.paths.scratch_dir.clone())
            .with_workflows_dir(settings.paths.workflows_dir.clone())
            .with_omp_dir(Some(settings.omp_dir()))
            .with_hermes_home(Some(settings.hermes_home())),
        config,
        previous: Mutex::new(Vec::new()),
        missing_streaks: Mutex::new(HashMap::new()),
        prev_statuses: Mutex::new(HashMap::new()),
        control: tokio::sync::Mutex::new(DaemonClient::new(DaemonClient::instance_socket_path())),
        stashed: std::sync::atomic::AtomicBool::new(false),
        attached: tokio::sync::Mutex::new(HashMap::new()),
        wild_processes_rx,
        recently_removed: Mutex::new(HashMap::new()),
        notify_enabled: std::sync::atomic::AtomicBool::new(true),
        watcher: Mutex::new(None),
        attention: Mutex::new(clash::application::workflow::AttentionLedger::default()),
        pr_checked: Mutex::new(HashMap::new()),
        pr_errors: Mutex::new(HashMap::new()),
        forge_cache: Mutex::new(HashMap::new()),
        prompt_queue: Mutex::new(clash::application::prompt_queue::PromptQueue::default()),
        pty_outbox: std::sync::Arc::new(pty_outbox::PtyOutbox::default()),
        launching: Mutex::new(std::collections::HashSet::new()),
        done_cleaned: Mutex::new(std::collections::HashMap::new()),
        last_workflows: Mutex::new(Vec::new()),
        keepers: tokio::sync::Mutex::new(None),
        keeper_watch: Mutex::new(Default::default()),
    };

    // Status hooks: write the hook script and the settings file the daemon
    // hands to `claude --settings`. The GUI used to rely on the TUI having
    // done this once, which left a GUI-only machine with no hook at all —
    // and the spawn only passes `--settings` when the file is on disk, so a
    // missing install now costs every session its status signals.
    if let Err(e) = clash::infrastructure::hooks::install_hooks(state.backend.base_dir()) {
        tracing::warn!("Failed to install hooks: {}", e);
    }
    // Hermes loads its plugin itself, once `plugins.enabled` lists it.
    {
        let cfg = state.config.get();
        if let Err(e) = clash::infrastructure::hooks::ensure_hermes_plugin(
            &cfg.hermes_home(),
            &cfg.general.hermes_bin,
        ) {
            tracing::warn!("Hermes status plugin not installed: {}", e);
        }
    }

    // Skills: everything clash itself wrote is synced at startup (missing
    // installs, refreshes, retired dirs) — nothing there can lose work, so
    // nothing there is worth a popup. Only a file hand-edited since clash
    // wrote it is a decision, and the frontend drives that at boot
    // (get_skills_plan → popup/setting → apply_skills_decision).
    let synced = clash::infrastructure::skills::sync_unattended(
        state.backend.base_dir(),
        clash::domain::entities::AgentKind::Claude,
    );
    // OMP reads its rendering from `<omp_dir>/skills/`; only where omp is.
    if let Some(omp) = omp_skills_root(&settings) {
        clash::infrastructure::skills::sync_unattended(
            &omp,
            clash::domain::entities::AgentKind::Omp,
        );
    }
    // Hermes reads them from its `clash` skills category; only where Hermes is.
    clash::infrastructure::hermes::sync_skills(&settings.hermes_home());
    if !synced.updated.is_empty() || !synced.removed.is_empty() {
        tracing::info!(
            "skills synced (updated: {:?}, removed: {:?})",
            synced.updated,
            synced.removed
        );
    }
    // Re-key registry entries whose conversation moved through resume forks
    // (claude --resume writes a NEW transcript while hooks keep reporting
    // the old id) so the session list, persisted pane ids, and the first
    // resume all land on the conversation the user actually left off in.
    // Restore the registry from its backup if the live file is unusable, and log
    // its size — a session list that comes back empty is otherwise
    // indistinguishable from "nothing was ever registered". Before any mutation.
    clash::infrastructure::hooks::registry::heal_registry_file();
    clash::infrastructure::hooks::registry::heal_registry_forks(&state.backend.projects_dir());

    tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .setup(move |app| {
            // Repair any sessions whose quit "idle" status was clobbered by a
            // dying Claude hook on the previous exit, before the first refresh.
            repair_quit_stashed(app.state::<GuiState>().backend.base_dir());
            // One watcher over every root the GUI cares about:
            //   ~/.claude/projects  → session-cache invalidation. Without it the
            //     FsBackend cache goes stale after the first scan: sessions
            //     created during this launch never gain their disk metadata
            //     (encoded project dir, summary), so conversation and subagent
            //     lookups resolve to a non-existent path.
            //   scratch, workflows  → `scratch-changed` / `workflows-changed`, so
            //     the notes tree and workflow board follow external edits.
            //   the config dir      → live config reload.
            // Rebuilt when a directory is repointed in Settings.
            rebuild_watcher(app.handle());
            // The phone remote (docs/remote.md): off unless `remote.enabled`.
            remote::mark_started();
            remote::apply(app.handle());
            // Keepers' Slack listener (docs/keepers.md → Slack): idle unless
            // keepers are on, a token is set and some keeper listens there.
            // `setup` runs outside the runtime, so the listener is started
            // from inside it (`tokio::spawn` needs a reactor).
            {
                let handle = app.handle().clone();
                let config = handle.state::<GuiState>().config.clone();
                tauri::async_runtime::spawn(async move {
                    let notify_app = handle.clone();
                    clash::infrastructure::keeper_slack::start(
                        config,
                        std::sync::Arc::new(move || keepers::changed(&notify_app)),
                    );
                });
            }
            // In-process PTY session manager — the GUI's backbone, identical
            // to the TUI's in-process daemon. Dies with the app. Per-instance
            // socket (daemon-<pid>.sock): TUI and GUI can run side by side,
            // each owning its own sessions.
            let server = DaemonServer::new(DaemonClient::instance_socket_path());
            let shutdown = server.shutdown_handle();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = server.run().await {
                    tracing::error!("Daemon server error: {}", e);
                }
            });
            // Keep the shutdown handle alive for the app's lifetime.
            app.manage(shutdown);

            // Wild-process background scan — same scan and same start-time
            // filter the TUI runs. Only claudes that started AFTER this clash
            // launched are surfaced; pre-existing claudes (IDE agents, other
            // terminals, background runs) are intentionally hidden so the
            // list doesn't churn with processes the user never started here.
            let clash_started_at = std::time::SystemTime::now();
            tauri::async_runtime::spawn(async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    interval.tick().await;
                    let wild = clash::infrastructure::process_scan::scan_wild_processes_since(
                        clash_started_at,
                    )
                    .await;
                    if wild_processes_tx.send(wild).is_err() {
                        break;
                    }
                }
            });

            // Dock icon. macOS only reads icons from an .app bundle's
            // Info.plist; the bare dev binary must set one at runtime.
            #[cfg(target_os = "macos")]
            {
                use objc2::{AnyThread, MainThreadMarker};
                use objc2_app_kit::{NSApplication, NSImage};
                use objc2_foundation::NSData;
                if let Some(mtm) = MainThreadMarker::new() {
                    let data = NSData::with_bytes(include_bytes!("../icons/icon.png"));
                    if let Some(img) = NSImage::initWithData(NSImage::alloc(), &data) {
                        // SAFETY: main thread (MainThreadMarker), valid NSImage.
                        unsafe {
                            NSApplication::sharedApplication(mtm)
                                .setApplicationIconImage(Some(&img));
                        }
                    }
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { .. } = event {
                // Quit-stash before shutdown so sessions show as resumable
                // (stashed) instead of errored on the next launch.
                shutdown_app(window.app_handle());
            }
        })
        .invoke_handler(tauri::generate_handler![
            remote::get_remote_info,
            tunnel::retry_remote_tunnel,
            remote::set_remote_appearance,
            remote::set_remote_settings,
            remote::open_remote_pairing,
            remote::close_remote_pairing,
            remote::unlink_remote_device,
            remote::unlock_remote_caller,
            remote::ban_remote_caller,
            remote::unlink_all_remote_devices,
            remote::rename_remote_device,
            remote::local_instance_status,
            remote::list_remote_peers,
            remote::pair_remote_peer,
            remote::remove_remote_peer,
            remote::poll_remote_peer,
            remote::peer_call,
            jev::workflow_jev_advise,
            jev::get_jev_settings,
            jev::set_jev_settings,
            jev::test_jev,
            list_sessions,
            resolve_session_ids,
            open_session,
            send_input,
            queue_prompt,
            list_queued_prompts,
            cancel_queued_prompt,
            resize_session,
            close_session,
            stash_session,
            kill_session,
            reload_session,
            rename_session,
            set_notifications_enabled,
            tui_running,
            launch_tui,
            list_terminals,
            list_shells,
            create_terminal,
            close_terminal,
            create_new_session,
            create_worktree_session,
            diff_dir,
            git_refs,
            git_log,
            git_blame,
            get_repo_url,
            get_default_branch,
            get_home_dir,
            get_conversation,
            get_subagents,
            get_subagent_conversation,
            get_inbox,
            list_teams,
            list_tasks,
            list_scratch_notes,
            create_scratch_note,
            create_scratch_dir,
            rename_scratch,
            move_scratch,
            delete_scratch_note,
            detect_editors,
            open_scratch_terminal_editor,
            explorer_list,
            explorer_git_status,
            explorer_find,
            explorer_read,
            explorer_write,
            explorer_reveal,
            get_scratch_dir,
            set_scratch_dir,
            get_claude_bin,
            set_claude_bin,
            get_agent_settings,
            set_agent_setting,
            config_get,
            config_set,
            config_migrate_gui_blob,
            list_font_families,
            list_presets,
            detect_ides,
            open_in_ide,
            stash_all,
            takeover_wild,
            create_team,
            delete_team,
            rename_team,
            update_team_description,
            add_team_member,
            remove_team_member,
            set_team_member_model,
            set_team_member_type,
            set_team_member_prompt,
            rename_team_member,
            create_task,
            cycle_task_status,
            set_task_status,
            set_task_owner,
            delete_task,
            start_update,
            get_version,
            restart_app,
            get_session_ports,
            browser_open,
            browser_set_bounds,
            browser_set_visible,
            browser_set_zoom,
            browser_stop,
            browser_devtools,
            browser_navigate,
            browser_history,
            browser_reload,
            browser_get_url,
            browser_close_tab,
            gui_log,
            open_external,
            clipboard_write_text,
            clipboard_read_text,
            save_dropped_file,
            save_gui_state,
            load_gui_state,
            keepers::list_keepers,
            keepers::save_keeper,
            keepers::remove_keeper,
            keepers::set_keeper_paused,
            keepers::call_keeper,
            keepers::cancel_keeper_call,
            keepers::read_keeper_file,
            keepers::write_keeper_file,
            keepers::get_keeper_settings,
            keepers::set_keeper_settings,
            keepers_outside::keeper_hook_info,
            keepers_outside::copy_keeper_hook_secret,
            keepers_outside::keepers_for_item,
            keepers_outside::watch_item_with_keeper,
            keepers_outside::ask_keeper_about_item,
            workflows::list_workflow_items,
            workflows::get_workflow_doc,
            workflows::get_workflow_annotations,
            workflows::get_workflow_diff,
            workflows::get_linked_pr_diff,
            workflows::get_anchored_annotations,
            workflows::get_workflows_dir,
            workflows::set_workflows_dir,
            workflows::create_workflow_item,
            workflows::create_workflow_review,
            workflows::list_repo_branches,
            workflows::update_workflow_status,
            workflows::rewind_workflow_item,
            workflows::save_workflow_annotation,
            workflows::set_workflow_annotation_status,
            workflows::delete_workflow_annotation,
            workflows::workflow_request_changes,
            workflows::answer_workflow_decision,
            workflows::drop_workflow_decision,
            workflows::workflow_cleanup_preview,
            workflows::workflow_worktree_restore_choices,
            workflows::restore_workflow_worktree,
            workflows::workflow_wave_seal_preview,
            workflows::remove_workflow_item,
            workflows::worktree_cleanup_preview,
            workflows::worktree_cleanup_run,
            workflows::start_workflow_agent,
            workflows::approve_workflow_waves,
            workflows::start_workflow_review_agent,
            workflows::workflow_run_start,
            workflows::workflow_run_step,
            workflows::workflow_run_control,
            workflows::workflow_run_begin_apply,
            workflows::workflow_run_abort_apply,
            workflows::workflow_run_reset_autopilot,
            workflows::cancel_workflow_review,
            workflows::end_workflow_explainer,
            workflows::get_workflow_explain_tree,
            workflows::get_workflow_explain_node,
            workflows::start_workflow_dive,
            workflows::repo_origin_slugs,
            workflows::workflow_create_pr,
            workflows::refresh_workflow_pr,
            workflows::mark_workflow_pr_ready,
            workflows::publish_workflow_review,
            workflows::get_workflow_plan_diff,
            workflows::list_workflow_plan_versions,
            workflows::get_workflow_timeline,
            workflows::get_workflow_plan_version,
            workflows::attach_workflow_pr,
            workflows::attach_workflow_linked_pr,
            workflows::remove_workflow_linked_pr,
            workflows::get_workflow_share_settings,
            workflows::set_workflow_share_settings,
            workflows::build_workflow_share,
            workflows::share_workflow_webhook,
            workflows::share_workflow_ticket,
            workflows::share_workflow_via_agent,
            workflows::start_workflow_discussion,
            workflows::export_workflow_share,
            workflows::default_share_export_path,
            workflows::get_workflow_workspace,
            workflows::set_workflow_workspace,
            workflows::get_workflow_pr_skill,
            workflows::set_workflow_pr_skill,
            check_update,
            pty_drain,
            get_update_check,
            set_update_check,
            workflows::get_workflow_forge,
            workflows::set_workflow_forge,
            workflows::get_workflow_pr_stacking,
            workflows::set_workflow_pr_stacking,
            workflows::set_workflow_item_settings,
            workflows::get_skills_plan,
            workflows::apply_skills_decision,
            workflows::get_skills_update_mode,
            workflows::set_skills_update_mode,
            workflows::list_skills,
            workflows::get_skill
        ])
        .build(tauri::generate_context!())
        .expect("error while building clash GUI")
        .run(|app, event| {
            // Closing the window is only one way out: ⌘Q, the Dock's Quit and
            // a logout all terminate the app without a `CloseRequested`, and
            // the PTYs then die by SIGHUP when the daemon goes with the
            // process — mid-write, so the conversation comes back errored
            // instead of resumable. Two events cover every route: tauri's own
            // exits raise `ExitRequested`, while AppKit's `terminate:` (Dock
            // Quit, logout, an AppleScript or MDM quit) reaches tauri as `Exit`
            // alone. The stash flag makes the second of the two a no-op.
            match event {
                tauri::RunEvent::ExitRequested { .. } => shutdown_app(app),
                tauri::RunEvent::Exit
                    if !SHUTDOWN_BEGAN.load(std::sync::atomic::Ordering::SeqCst) =>
                {
                    tracing::warn!("shutdown: system terminate without ExitRequested");
                    shutdown_app(app);
                }
                _ => {}
            }
        });
}

/// Set when clash's own shutdown starts (`stash_and_wait` claiming its flag),
/// so the exit diagnostics can tell a clean exit from one that bypassed it.
static SHUTDOWN_BEGAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// clash.log's path, resolved once at startup for the atexit hook.
static EXIT_LOG: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The calling thread's name via pthreads. Unlike `std::thread::current()`
/// it works inside an atexit hook, after the thread's TLS is destroyed
/// (`current()` panics there, and a panic in an `extern "C"` fn aborts).
fn os_thread_name() -> String {
    let mut buf = [0 as libc::c_char; 64];
    // SAFETY: the buffer outlives the call and its length is passed.
    let rc = unsafe { libc::pthread_getname_np(libc::pthread_self(), buf.as_mut_ptr(), buf.len()) };
    // SAFETY: on success pthread_getname_np wrote a NUL-terminated string.
    let name = (rc == 0).then(|| unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) });
    match name.map(|n| n.to_string_lossy().into_owned()) {
        Some(n) if !n.is_empty() => n,
        _ => "<unnamed>".into(),
    }
}

/// A Finder/Dock launch has no stderr, so a panic or an `exit()` from
/// anywhere but clash's shutdown otherwise leaves clash.log silent — which is
/// exactly how an instance vanished with nothing to go on. Both now log the
/// thread and a backtrace.
fn install_exit_diagnostics() {
    let default_panic = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!(
            "panic on thread {}: {}\n{}",
            os_thread_name(),
            info,
            std::backtrace::Backtrace::force_capture()
        );
        default_panic(info);
    }));
    let _ = EXIT_LOG.set(clash::infrastructure::logging::log_path());
    // Writes the file directly: tracing's dispatch is thread-local state,
    // which may already be gone this late in the exit.
    extern "C" fn log_exit() {
        use std::io::Write;
        let msg = if SHUTDOWN_BEGAN.load(std::sync::atomic::Ordering::SeqCst) {
            "INFO exit: process exiting\n".to_string()
        } else {
            format!(
                "ERROR exit: exit() called on thread {} before clash's shutdown ran; \
                 sessions were not stashed. Caller:\n{}\n",
                os_thread_name(),
                std::backtrace::Backtrace::force_capture()
            )
        };
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();
        if let Some(path) = EXIT_LOG.get() {
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(path) {
                let _ = write!(f, "[unix {secs}] {msg}");
            }
        }
    }
    // SAFETY: registers a plain `extern "C"` fn with no captured state.
    if unsafe { libc::atexit(log_exit) } != 0 {
        tracing::warn!("exit diagnostics: atexit registration failed");
    }
}

/// Stash every running session, then release the daemon. Idempotent: the
/// second caller finds no live sessions and returns immediately, so the
/// window-close and app-exit routes can both run it.
fn shutdown_app(app: &tauri::AppHandle) {
    use tauri::Manager;
    // Which exit route ran is the first thing to know when a session comes
    // back errored instead of stashed.
    tracing::info!("shutdown: quit-stashing sessions");
    quit_stash(app.clone());
    // ngrok outlives clash otherwise, holding the account's one free session.
    tunnel::stop();
    if let Some(shutdown) = app.try_state::<std::sync::Arc<tokio::sync::Notify>>() {
        shutdown.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::remote_to_web_url;

    /// The shutdown path's two load-bearing properties, pinned against the
    /// source because neither is reachable from a unit test (both need a live
    /// Tauri app) and both are silent until the app hangs.
    ///
    /// The bug they encode: `AppHandle::restart()` off the main thread parks
    /// its caller in `sleep(Duration::MAX)` and hands the restart to the
    /// event loop. That park holds a Tokio worker — and the runtime's IO/time
    /// driver with it — so nothing `await`s to completion afterwards. The
    /// `ExitRequested` that `restart()` triggers then ran a *second*
    /// quit-stash, on the main thread, which blocked on its first await: the
    /// event loop that was going to perform the restart never came back, and
    /// AppKit's `terminate:` (Dock Quit, logout, AppleScript/MDM quit) raises
    /// `RunEvent::Exit` without `ExitRequested`; handling only the latter let
    /// the app vanish with its sessions unstashed and clash.log silent.
    #[test]
    fn a_system_terminate_stashes_and_every_exit_is_logged() {
        const SRC: &str = include_str!("main.rs");
        let run = SRC
            .split_once(".run(|app, event| {")
            .expect("the run closure must exist")
            .1;
        let run = &run[..run.find("\n        });").unwrap_or(run.len())];
        assert!(
            run.contains("RunEvent::ExitRequested") && run.contains("RunEvent::Exit\n"),
            "both exit events must reach shutdown_app"
        );
        let hook = SRC
            .split_once("extern \"C\" fn log_exit() {")
            .expect("the atexit hook must exist")
            .1;
        let hook = &hook[..hook.find("\n    }\n").unwrap_or(hook.len())];
        assert!(
            !hook.contains("thread::current") && !hook.contains("tracing::"),
            "the atexit hook runs after TLS teardown: no thread::current(), no tracing"
        );
        assert!(
            SRC.contains("libc::atexit(log_exit)"),
            "the hook must be registered"
        );
    }

    #[test]
    fn the_quit_stash_runs_once_and_cannot_freeze_the_exit() {
        const SRC: &str = include_str!("main.rs");

        // 1. The stash claims a flag before it awaits anything, so the three
        //    exit routes (CloseRequested, ExitRequested, restart_app) run it
        //    at most once between them.
        let stash = SRC
            .split_once("async fn stash_and_wait(state: &GuiState) {")
            .expect("stash_and_wait must exist")
            .1;
        let claim = stash
            .find(".swap(true")
            .expect("the stash must claim `stashed`");
        let first_await = stash
            .find(".await")
            .expect("the stash must await something");
        assert!(
            claim < first_await,
            "the stash must claim the flag BEFORE its first await — after it, \
             a second caller has already started the work that cannot finish"
        );

        // 2. The exit handler's deadline is a std one. A `tokio::time`
        //    timeout would be waiting on the very clock that is not being
        //    driven, which is the whole reason the stash can hang here.
        let quit = SRC
            .split_once("fn quit_stash(app: tauri::AppHandle) {")
            .expect("quit_stash must exist")
            .1;
        let body = &quit[..quit.find("\n}\n").unwrap_or(quit.len())];
        assert!(
            body.contains("recv_timeout"),
            "quit_stash must bound itself with a std deadline"
        );
        assert!(
            !body.contains("tokio::time"),
            "quit_stash must not depend on the Tokio clock to bound itself"
        );

        // 3. The restart relaunches explicitly and leaves through the normal
        //    exit route. `AppHandle::restart()` off the main thread is the
        //    park described above, and its own relaunch fails silently (the
        //    `log` facade, unbridged; any symlink in the path) — it must not
        //    come back.
        let restart = SRC
            .split_once("async fn restart_app(")
            .expect("restart_app must exist")
            .1;
        let body = &restart[..restart.find("\n}\n").unwrap_or(restart.len())];
        assert!(
            !body.contains(".restart()"),
            "the restart must not call AppHandle::restart()"
        );
        assert!(
            body.contains("relaunch_self()") && body.contains("app.exit(0)"),
            "the restart must relaunch explicitly, then exit through ExitRequested"
        );
        let stash_at = body
            .find("stash_and_wait(")
            .expect("the restart must stash first");
        assert!(
            stash_at < body.find("relaunch_self()").unwrap(),
            "sessions must be stashed BEFORE the new instance is spawned — it \
             resumes them, and a live PTY would be resumed twice"
        );
    }

    #[test]
    fn remote_to_web_url_forms() {
        assert_eq!(
            remote_to_web_url("git@github.com:owner/repo.git").as_deref(),
            Some("https://github.com/owner/repo")
        );
        assert_eq!(
            remote_to_web_url("https://github.com/owner/repo.git").as_deref(),
            Some("https://github.com/owner/repo")
        );
        assert_eq!(
            remote_to_web_url("ssh://git@gitlab.com/owner/repo.git").as_deref(),
            Some("https://gitlab.com/owner/repo")
        );
        assert_eq!(remote_to_web_url("/local/bare/repo.git"), None);
    }
}
