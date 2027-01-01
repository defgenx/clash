//! clash GUI — the desktop app for Claude Code sessions, workflows and keepers.
//!
//! Self-contained: the PTY session manager (`DaemonServer`) runs in-process,
//! exactly like the TUI. The webview is just another frontend over the same
//! core: session listing reuses `session_refresh` + `session_list`, terminal IO reuses the
//! daemon protocol (`DaemonClient` over the in-process Unix socket).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use clash::application::session_list;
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

mod browser_agent;
mod browser_signins;
mod chrome;
mod connections;
mod conversation;
mod design_mode;
mod insights;
mod jev;
mod keepers;
mod keepers_outside;
mod page_js;
mod pasteboard;
mod proposals;
mod pty_outbox;
mod push;
mod remote;
mod remote_helper;
mod resources;
mod skills;
mod teams;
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
    /// When clash last wrote input into each session, whoever wrote it
    /// (composer, drain, keeper, phone). Readiness treats a status sampled
    /// before a write as stale (`prompt_queue::fresh_statuses`).
    input_log: Mutex<clash::application::prompt_queue::InputLog>,
    /// When `prev_statuses` was last sampled (ms).
    sampled_at: std::sync::atomic::AtomicI64,
    /// The statuses `previous` held before its last replacement: what
    /// `is_ready` compares a displayed row against outside a refresh. Written
    /// under the `previous` lock, in the same step that replaces it.
    earlier_statuses: Mutex<HashMap<String, clash::domain::entities::SessionStatus>>,
    /// When the Conversation view last pressed each session's stop key
    /// (ms), for the console's guard against a second press.
    last_stops: Mutex<HashMap<String, u64>>,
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
    /// Sessions just killed, kept out of the list while they die.
    kill_guard: Mutex<session_list::KillGuard>,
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
    /// The size the desktop last gave each attached session's terminal.
    desktop_size: Mutex<HashMap<String, (u16, u16)>>,
    /// Sessions a phone sized for itself (`/fit`), with the desktop size to
    /// give back — on the phone's release, or the desktop's next keystroke
    /// or resize, whichever comes first (docs/remote.md → *Fit to the phone*).
    phone_fit: Mutex<HashMap<String, Option<(u16, u16)>>>,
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
    /// When `list_workflow_items` last rebuilt `last_workflows` (epoch ms).
    workflows_at: std::sync::atomic::AtomicI64,
    /// One session refresh at a time: the frontend's poll and the remote
    /// heartbeat (`remote::spawn_heartbeat`) both run `list_sessions`, and
    /// two interleaved runs could deliver one queued follow-up twice.
    sessions_gate: tokio::sync::Mutex<()>,
    /// When `list_sessions` last rebuilt `previous` (epoch ms).
    sessions_at: std::sync::atomic::AtomicI64,
    /// The keeper engine (`clash::infrastructure::keeper_driver`), made on
    /// the first tick; a tick still running is skipped, not queued.
    keepers: tokio::sync::Mutex<Option<clash::infrastructure::keeper_driver::KeeperDriver>>,
    /// Running clash teams: member starts and deliveries (`docs/teams.md`).
    teams: tokio::sync::Mutex<clash::infrastructure::team_runs::TeamDriver>,
    /// Workflow-signal digests the keepers compare against.
    keeper_watch: Mutex<clash::infrastructure::keeper_driver::WorkflowWatch>,
}

impl GuiState {
    /// Every agent CLI's binary and data dirs. Read live, so repointing one
    /// in Settings affects the next spawn; running sessions keep the process
    /// they started with.
    fn agents(&self) -> clash::infrastructure::agent::Agents {
        let mut agents = clash::infrastructure::agent::Agents::from_config(&self.config.get());
        // The backend reads Claude Code's data from its own base dir.
        agents
            .settings_mut(clash::domain::entities::AgentKind::Claude)
            .home = self.backend.base_dir().to_path_buf();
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
                    let kind = off_worker(|| {
                        clash::infrastructure::forge::detect(std::path::Path::new(dir))
                    });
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

/// Whether the person is looking at clash.
pub(crate) fn window_focused(app: &tauri::AppHandle) -> bool {
    app.get_webview_window("main")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false)
}

/// Tell the person something no session said: a toast in the window, and a
/// desktop notification when it is in the background and they are on.
fn tell(app: &tauri::AppHandle, title: &str, body: &str) {
    let _ = app.emit("clash-notice", format!("{title}: {body}"));
    let on = app
        .state::<GuiState>()
        .notify_enabled
        .load(std::sync::atomic::Ordering::Relaxed);
    if on && !window_focused(app) {
        native_notify(title, body);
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
/// desktop notification when the window is unfocused — none while you're
/// already looking at the app — and always emits
/// `session-attention` so the sidebar can badge the row.
#[tauri::command]
async fn list_sessions(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
) -> Result<Vec<Session>, String> {
    let _one_at_a_time = state.sessions_gate.lock().await;
    // When this cycle's statuses are gathered: a write after it is not in
    // them (`fresh_statuses`), so it is what the history is stamped with.
    let sampled_at = clash::infrastructure::clock::now_ms();
    // The disk half reads hundreds of transcripts, status and name files; on
    // an async worker it would stall the in-process daemon's PTY traffic.
    let gather = app.clone();
    let disk = tauri::async_runtime::spawn_blocking(move || {
        let state = gather.state::<GuiState>();
        let registry = clash::infrastructure::hooks::registry::load();
        session_refresh::gather_sync_input(
            &state.backend,
            &[],
            registry,
            state.config.get().teams.enabled,
        )
    })
    .await
    .map_err(|e| format!("session scan failed: {e}"))?;
    let previous = state.previous.lock().unwrap().clone();
    let mut input = session_list::RefreshInput {
        previous_sessions: &previous,
        ..disk
    };
    {
        let mut control = state.control.lock().await;
        ensure_connected(&mut control).await;
        input.daemon_infos = session_refresh::gather_daemon_input(&mut control).await;
    }
    input.wild_processes = state.wild_processes_rx.borrow().clone();
    let mut sessions = session_list::build_session_list(&input);

    let killed = state
        .kill_guard
        .lock()
        .unwrap()
        .apply(&mut sessions, std::time::Instant::now());

    // Merge into the displayed list rather than replacing it — the same
    // stage the TUI runs. A session absent from one cycle keeps its row
    // until it has been missing `MISSING_STREAK_THRESHOLD` times, and a
    // cycle that produced incomplete data (a project re-scanned mid-write
    // loses its summary and branch) doesn't blank those fields.
    let sessions = {
        let mut displayed = state.previous.lock().unwrap();
        let mut streaks = state.missing_streaks.lock().unwrap();
        *state.earlier_statuses.lock().unwrap() =
            displayed.iter().map(|s| (s.id.clone(), s.status)).collect();
        session_list::merge_sessions(&mut displayed, sessions, &mut streaks, &killed);
        displayed.clone()
    };

    // Deliver follow-up prompts that came due (`prompt_queue::take_due`).
    // Reads `prev_statuses` while it still holds the *previous* cycle (the
    // attention block below overwrites it). The control connection is taken
    // first and held through the delivery, so a message the composer sends
    // meanwhile reads a queue this drain has finished with.
    let mut delivered_now = std::collections::HashSet::new();
    {
        let mut control = state.control.lock().await;
        // Two refreshes run back to back (one asked for during another) are
        // one look at the sessions, not the two a delivery needs.
        let spaced = sampled_at - state.sampled_at.load(std::sync::atomic::Ordering::Relaxed)
            >= MIN_SAMPLE_GAP_MS;
        let due = if spaced {
            let prev = fresh_prev_statuses(&state);
            let mut q = state.prompt_queue.lock().unwrap();
            q.take_due(
                |id| prev.get(id).copied(),
                &sessions,
                clash::infrastructure::clock::now_ms(),
            )
        } else {
            Vec::new()
        };
        if !due.is_empty() {
            delivered_now.extend(due.iter().map(|d| d.session_id.clone()));
            {
                let at = clash::infrastructure::clock::now_ms();
                let mut log = state.input_log.lock().unwrap();
                for d in &due {
                    log.stamp(&d.session_id, at);
                }
            }
            ensure_connected(&mut control).await;
            let sent =
                clash::infrastructure::session_ops::deliver_follow_ups(&mut control, due).await;
            drop(control);
            for (d, error) in sent {
                let _ = app.emit(
                    "prompt-delivered",
                    PromptDelivered {
                        name: sessions.iter().find(|s| s.id == d.session_id).map_or_else(
                            || clash::domain::entities::short_id(&d.session_id, 8).to_string(),
                            |s| s.display_name().to_string(),
                        ),
                        session_id: d.session_id,
                        text: d.text,
                        remaining: d.remaining,
                        error,
                    },
                );
            }
        }
    }

    // Keepers: signals, schedules and their calls' delivery, against the
    // statuses of the previous cycle (overwritten just below).
    {
        let prev = fresh_prev_statuses(&state);
        keepers::tick(&app, &state, &sessions, &prev, &delivered_now).await;
        keepers::team_tick(&app, &state, &sessions, &prev, &delivered_now).await;
    }
    insights::tick(&app);

    let focused = window_focused(&app);
    let mut phone = Vec::new();
    let mut keeper_runs = Vec::new();
    // Sessions whose item is waiting for you: the item's own notice says so.
    let handed_back: std::collections::HashSet<String> = state
        .last_workflows
        .lock()
        .unwrap()
        .iter()
        .filter(|it| it.meta.status.needs_attention())
        .filter_map(|it| {
            let sid = it.meta.session_id.as_ref()?;
            Some(it.session_rows.get(sid).unwrap_or(sid).clone())
        })
        .collect();
    {
        let mut prev_statuses = state.prev_statuses.lock().unwrap();
        for s in &sessions {
            let was = prev_statuses.get(s.id.as_str());
            if s.status.needs_attention() && was.is_some_and(|w| !w.needs_attention()) {
                let name = s.display_name().to_string();
                let quiet = s.keeper.is_some()
                    || handed_back.contains(&s.id)
                    || s.started_by
                        .as_deref()
                        .is_some_and(|b| b.starts_with("keeper:"));
                if !focused {
                    phone.extend(clash::application::web_push::session_notice(
                        &s.id, &name, &s.status, quiet,
                    ));
                    if s.status == clash::domain::entities::SessionStatus::Waiting {
                        keeper_runs.extend(s.keeper.clone());
                    }
                }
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
                        clash::domain::entities::SessionStatus::Errored => "errored",
                        _ => "needs your input",
                    };
                    native_notify(&format!("clash · {}", name), what);
                }
            }
        }
        *prev_statuses = sessions.iter().map(|s| (s.id.clone(), s.status)).collect();
        push::send_all(&app, std::mem::take(&mut phone));
        keepers::notify_runs(&app, keeper_runs, &sessions);
        state
            .sampled_at
            .store(sampled_at, std::sync::atomic::Ordering::Relaxed);
        state
            .input_log
            .lock()
            .unwrap()
            .retain(|id| sessions.iter().any(|s| s.id == id));
    }
    state.sessions_at.store(
        clash::infrastructure::clock::now_ms(),
        std::sync::atomic::Ordering::Relaxed,
    );

    Ok(sessions)
}

/// `cmd`'s output, or a `TimedOut` error once it has run `limit` (it is
/// killed then): for the quick local tools the commands run.
pub(crate) async fn output_within(
    cmd: &mut tokio::process::Command,
    limit: std::time::Duration,
) -> std::io::Result<std::process::Output> {
    cmd.kill_on_drop(true).stdin(std::process::Stdio::null());
    tokio::time::timeout(limit, cmd.output())
        .await
        .unwrap_or_else(|_| {
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("no answer in {} s", limit.as_secs()),
            ))
        })
}

/// How long a quick local tool (git, pgrep, lsof) may take in a command.
pub(crate) const TOOL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Undo a session start that errored, which may still have run (the daemon's
/// reply timed out): kill it, unregister it, and drop the team run it led.
pub(crate) async fn withdraw_start(control: &mut DaemonClient, session_id: &str) {
    let _ = control.kill_session(session_id).await;
    clash::infrastructure::hooks::registry::unregister(session_id);
    clash::infrastructure::team_runs::discard(session_id);
}

/// Run blocking work from async code with the worker handed back to the
/// runtime meanwhile (`block_in_place`), so the in-process daemon keeps
/// running; directly where that is not possible (a current-thread runtime).
pub(crate) fn off_worker<T>(f: impl FnOnce() -> T) -> T {
    let multi = tokio::runtime::Handle::try_current()
        .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread);
    if multi {
        tokio::task::block_in_place(f)
    } else {
        f()
    }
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
    let input = session_refresh::gather_sync_input(
        &state.backend,
        &[],
        registry,
        state.config.get().teams.enabled,
    );
    if let Some(s) = session_list::build_session_list(&input)
        .iter()
        .find(|s| s.id == session_id)
    {
        if let Some(cwd) = pick(s.cwd.clone(), s.project_path.clone()) {
            return (cwd, s.name.clone());
        }
    }
    // Unregistered (killed) but still on disk — e.g. a workflow item reopening
    // the agent it recorded. Re-register it, or the resumed PTY is never listed.
    if let Some((agent, cwd)) = state.backend.find_session(session_id) {
        let name = clash::infrastructure::hooks::read_all_session_names()
            .remove(session_id)
            .unwrap_or_else(|| format!("clash-{}", session_id.chars().take(8).collect::<String>()));
        clash::infrastructure::hooks::registry::register(
            session_id,
            &name,
            &cwd,
            None,
            agent,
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
    if clash::infrastructure::harness::claude::transcript_exists(&projects, cwd, session_id) {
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
        // Resume the recorded Claude session in its working directory. The
        // lookups below read the registry and transcripts from disk.
        let (cwd, name, launch) = off_worker(|| {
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
            (cwd, name, launch)
        });
        // Clear the stale "idle" hook status so the daemon's Starting/Running
        // status can take effect in reconciliation (same as the TUI's resume).
        clash::infrastructure::hooks::write_session_status(&session_id, "starting");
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

/// The least time between two refreshes for the earlier to count as a
/// separate sample of the sessions' statuses.
const MIN_SAMPLE_GAP_MS: i64 = 1000;

/// The previous refresh's statuses, without the sessions clash wrote input
/// into since (`prompt_queue::fresh_statuses`): what the queue's drain and a
/// keeper's call read their readiness from, so neither delivers into a
/// session a composer message just started a turn in.
fn fresh_prev_statuses(
    state: &GuiState,
) -> HashMap<String, clash::domain::entities::SessionStatus> {
    let prev = state.prev_statuses.lock().unwrap();
    let log = state.input_log.lock().unwrap();
    clash::application::prompt_queue::fresh_statuses(
        &prev,
        &log,
        state.sampled_at.load(std::sync::atomic::Ordering::Relaxed),
    )
}

/// The row the GUI lists under `id`, with the status it had before the last
/// refresh. Both come from one hold of the list's lock.
pub(crate) fn displayed_session(
    state: &GuiState,
    id: &str,
) -> Option<(Session, Option<clash::domain::entities::SessionStatus>)> {
    let displayed = state.previous.lock().unwrap();
    let session = displayed.iter().find(|s| s.id == id)?.clone();
    let earlier = state.earlier_statuses.lock().unwrap().get(id).copied();
    Some((session, earlier))
}

/// `displayed_session` for a caller that acts on the session: a session the
/// list does not hold is `unknown:`, a wild row `foreign:`. The phone's routes
/// and the Conversation commands both ask here.
pub(crate) fn actable_session(
    state: &GuiState,
    id: &str,
) -> Result<
    (Session, Option<clash::domain::entities::SessionStatus>),
    clash::application::conversation_input::Refusal,
> {
    use clash::application::conversation_input::Refusal;
    let (session, earlier) = displayed_session(state, id).ok_or(Refusal::Unknown)?;
    if clash::application::remote::actable(&session) {
        Ok((session, earlier))
    } else {
        Err(Refusal::Foreign)
    }
}

/// Type `bytes` into a session through the control connection, so it works
/// with no terminal attached. The phone's typing and keys and the
/// Conversation composer write through here.
pub(crate) async fn write_session_input(
    state: &GuiState,
    session_id: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let mut control = state.control.lock().await;
    write_input(state, &mut control, session_id, bytes).await
}

/// `write_session_input` on a control connection the caller already holds,
/// for a write that must follow a read made under the same hold.
pub(crate) async fn write_input(
    state: &GuiState,
    control: &mut DaemonClient,
    session_id: &str,
    bytes: &[u8],
) -> Result<(), String> {
    ensure_connected(control).await;
    control
        .send_input(session_id, bytes)
        .await
        .map_err(|e| e.to_string())?;
    state
        .input_log
        .lock()
        .unwrap()
        .stamp(session_id, clash::infrastructure::clock::now_ms());
    Ok(())
}

/// How often a held screen watch re-reads the session's screen: what a
/// device types comes back this fast, on top of the network's round trip.
const SCREEN_WATCH_TICK_MS: u64 = 60;

/// A session's screen — text rows, coloured view, fingerprint — as soon as
/// its fingerprint differs from `after`, or after `wait_secs` (0: at once).
/// Reads on a daemon connection of its own, so a watcher never queues behind
/// the desktop's use of the control connection.
pub(crate) async fn watch_screen(
    session_id: String,
    after: Option<String>,
    wait_secs: u64,
) -> Result<
    (
        Vec<String>,
        clash::infrastructure::daemon::protocol::ScreenView,
        String,
    ),
    String,
> {
    let mut client = DaemonClient::new(DaemonClient::instance_socket_path());
    client.connect().await.map_err(|e| e.to_string())?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(wait_secs);
    loop {
        let (lines, view) = client
            .screen(&session_id)
            .await
            .map_err(|e| e.to_string())?;
        let hash =
            clash::application::remote::screen_hash(&view.ansi, view.cursor, view.cursor_hidden);
        if after.as_deref() != Some(hash.as_str()) || std::time::Instant::now() >= deadline {
            return Ok((lines, view, hash));
        }
        tokio::time::sleep(std::time::Duration::from_millis(SCREEN_WATCH_TICK_MS)).await;
    }
}

/// The newest `rows` rows of scrollback above a session's screen, on a
/// connection of its own like `watch_screen`.
pub(crate) async fn session_history(
    session_id: String,
    rows: usize,
) -> Result<clash::infrastructure::daemon::protocol::HistoryView, String> {
    let mut client = DaemonClient::new(DaemonClient::instance_socket_path());
    client.connect().await.map_err(|e| e.to_string())?;
    client
        .history(&session_id, rows)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_session(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    // One open per session at a time, claimed apart from `attached` so the
    // other terminals' input and resizes never wait behind a slow start.
    let Ok(_opening) = workflows::claim_launch_key(&state, format!("open:{session_id}")) else {
        return Ok(());
    };
    if state.attached.lock().await.contains_key(&session_id) {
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
        let mut noticed_at: Option<std::time::Instant> = None;
        while let Some(event) = stream_rx.recv().await {
            match event {
                Event::Output { session_id, data } => {
                    if let Ok(bytes) =
                        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &data)
                    {
                        // In-band notifications: OSC 9 / OSC 777 escape
                        // sequences in the output trigger desktop alerts.
                        // What a session prints is its own: at most one alert
                        // per OSC_NOTICE_GAP, however often it asks.
                        let notice = parse_osc_notification(&bytes)
                            .filter(|_| noticed_at.is_none_or(|at| at.elapsed() >= OSC_NOTICE_GAP));
                        if let Some((title, body)) = notice {
                            noticed_at = Some(std::time::Instant::now());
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

    state.attached.lock().await.insert(session_id, client);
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
    let take_back = state
        .phone_fit
        .lock()
        .unwrap()
        .remove(&session_id)
        .flatten();
    let mut attached = state.attached.lock().await;
    let client = attached
        .get_mut(&session_id)
        .ok_or_else(|| "Not attached".to_string())?;
    // Typing here takes the session back from a phone that sized it.
    if let Some((cols, rows)) = take_back {
        let _ = client.resize(&session_id, cols, rows).await;
    }
    client
        .send_input(&session_id, text.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    // A draft typed in the terminal is clash's input too: nothing else may
    // write over it until the session has been idle since.
    state
        .input_log
        .lock()
        .unwrap()
        .stamp(&session_id, clash::infrastructure::clock::now_ms());
    Ok(())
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
    let mut q = state.prompt_queue.lock().unwrap();
    match q.enqueue(&session_id, &text) {
        Ok(()) => Ok(q.count(&session_id)),
        Err(e) => Err(e.reason()),
    }
}

/// Every past conversation holding a message with all of `query`'s words
/// (`clash::infrastructure::conversation_search`).
#[tauri::command]
async fn search_conversations(
    state: State<'_, GuiState>,
    query: String,
) -> Result<clash::application::conversation_search::SearchReport, String> {
    let cfg = state.config.get();
    try_blocking(move || {
        Ok(clash::infrastructure::conversation_search::search(
            &cfg, &query,
        ))
    })
    .await
}

/// *Continue when it resets*: have a session stopped on its usage limit go on
/// by itself after the reset. Answers when (epoch ms).
#[tauri::command]
fn resume_after_limit(state: State<'_, GuiState>, session_id: String) -> Result<i64, String> {
    resume_later(&state, &session_id)
}

/// What `resume_after_limit` does, for the phone's route as well.
fn resume_later(state: &GuiState, session_id: &str) -> Result<i64, String> {
    let (session, _) =
        displayed_session(state, session_id).ok_or("that session is no longer listed")?;
    state
        .prompt_queue
        .lock()
        .unwrap()
        .enqueue_resume(&session, clash::infrastructure::clock::now_ms())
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
    cancel_queued(&state, &session_id, index)
}

/// What `cancel_queued_prompt` does, for the phone's route as well.
fn cancel_queued(state: &GuiState, session_id: &str, index: usize) -> Result<usize, String> {
    let mut q = state.prompt_queue.lock().unwrap();
    if !q.remove_at(session_id, index) {
        return Err("that follow-up is no longer queued".to_string());
    }
    Ok(q.count(session_id))
}

#[tauri::command]
async fn resize_session(
    state: State<'_, GuiState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    state
        .desktop_size
        .lock()
        .unwrap()
        .insert(session_id.clone(), (cols, rows));
    state.phone_fit.lock().unwrap().remove(&session_id);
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
    clash::infrastructure::hooks::write_session_status(&session_id, "idle");
    Ok(())
}

/// Kill a session and remove it from the registry (same as the TUI's `x`):
/// unregister, idle status, daemon kill, then process-tree teardown — the
/// wild scan would otherwise re-admit a surviving claude process and the
/// session would pop back into the list.
#[tauri::command]
async fn kill_session(state: State<'_, GuiState>, session_id: String) -> Result<(), String> {
    let aliases = clash::infrastructure::session_ops::ids_to_guard(&session_id);
    let wild_pid = {
        let mut prev = state.previous.lock().unwrap();
        let extracted = prev
            .iter()
            .find(|s| s.id == session_id)
            .and_then(|s| s.wild_pid);
        // Purge from the merge input immediately — a killed session left in
        // `previous` as running gets resurrected by the empty-daemon
        // preservation branch of the refresh pipeline.
        prev.retain(|s| !aliases.contains(&s.id));
        extracted
    };
    state
        .kill_guard
        .lock()
        .unwrap()
        .guard(aliases.clone(), std::time::Instant::now());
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
    // What waited for it has nobody left to go to.
    for id in &aliases {
        state.prompt_queue.lock().unwrap().clear(id);
        state.last_stops.lock().unwrap().remove(id);
    }
    // Idle now, so the daemon overlay won't re-admit the dying process
    // (`hook_says_idle` guard); re-written after death below in case the
    // dying Claude's Stop hook overwrites it meanwhile. Written for every
    // alias, because the guard is keyed by the id the *daemon* reports.
    for id in &aliases {
        clash::infrastructure::hooks::write_session_status(id, "idle");
    }

    tauri::async_runtime::spawn(clash::infrastructure::session_ops::finish_kill(
        session_id, aliases, wild_pid,
    ));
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
    clash::infrastructure::hooks::write_session_status(&session_id, "idle");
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
    clash::infrastructure::hooks::save_session_name(&session_id, name, cwd.as_deref());
    Ok(())
}

/// Is a clash TUI running anywhere? Other `clash <cmd>` processes don't count.
#[tauri::command]
fn tui_running() -> bool {
    clash::infrastructure::process_scan::tui_running()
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
        session_list::SHELL_TERMINAL_ID_PREFIX,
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
    if !session_id.starts_with(session_list::SHELL_TERMINAL_ID_PREFIX) {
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
/// `claude` | `omp`; absent means the configured default. `model`: one of
/// `agent_models`, absent or empty for the agent's own default. `first`: the
/// messages it is sent once it is ready, queued here, because the list its
/// caller could send them through does not hold the session yet.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn create_new_session(
    state: State<'_, GuiState>,
    name: String,
    cwd: String,
    cols: u16,
    rows: u16,
    agent: Option<String>,
    model: Option<String>,
    mode: Option<String>,
    first: Option<Vec<String>>,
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
    let agents = state.agents();
    let picked = model.as_deref().unwrap_or_default();
    // Refused before the session is registered.
    let mode = mode.as_deref().unwrap_or_default();
    agents.with_mode(
        agent,
        agents.with_model(agent, Default::default(), picked)?,
        mode,
    )?;
    let first = conversation::first_messages(first)?;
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
    clash::infrastructure::hooks::save_session_name(&session_id, &derived_name, Some(cwd));
    clash::infrastructure::hooks::write_session_status(&session_id, "starting");

    let launch = agents.with_model(agent, agents.fresh(agent, &session_id, cwd), picked)?;
    let launch = agents.with_mode(agent, launch, mode)?;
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
            launch.env.clone(),
            launch.raw_startup,
        )
        .await
        .map_err(|e| format!("Failed to spawn session: {}", e))?;
    conversation::queue_first(&state, &session_id, &first)?;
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
    // A folder with nothing to compare is an answer, not a git error: the
    // viewer shows these prefixes as its empty state (`DiffView.diffProblem`).
    if !path.is_dir() {
        return Err(format!("missing-dir: {dir}"));
    }
    if !git::is_repository(path).await {
        return Err(format!("not-a-repo: {dir}"));
    }
    if opts.target != "commit" && git::head_sha(path).await.is_none() {
        return Err(format!("no-commits: {dir}"));
    }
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
    let output = output_within(
        tokio::process::Command::new("git")
            .args(["remote", "get-url", "origin"])
            .current_dir(&dir),
        TOOL_TIMEOUT,
    )
    .await
    .map_err(|e| format!("git remote failed: {}", e))?;
    if !output.status.success() {
        return Err("No origin remote".to_string());
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    clash::application::forge_url::web_url(&raw)
        .ok_or_else(|| format!("Unsupported remote url: {}", raw))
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
    let output = output_within(
        tokio::process::Command::new("git")
            .args(["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
            .current_dir(dir),
        TOOL_TIMEOUT,
    )
    .await;
    match output {
        Ok(out) if out.status.success() => {
            let full = String::from_utf8_lossy(&out.stdout).trim().to_string();
            full.strip_prefix("origin/").unwrap_or(&full).to_string()
        }
        _ => "main".to_string(),
    }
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
        session_list::SHELL_TERMINAL_ID_PREFIX,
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
/// `f` on the blocking pool: git, directory reads and subprocesses must not
/// hold an async worker the in-process daemon needs.
pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())
}

/// [`blocking`] for work that can fail on its own.
pub(crate) async fn try_blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    blocking(f).await?
}

// Thin wrappers over `infrastructure::explorer`, each on the blocking pool.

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

/// The files under `root` the finder and the search cover, listed at most
/// once per `FILE_INDEX_TTL`.
fn file_index(root: &std::path::Path) -> (std::sync::Arc<Vec<String>>, bool) {
    let cached = FILE_INDEX.lock().ok().and_then(|g| {
        g.as_ref()
            .filter(|(r, at, _, _)| r == root && at.elapsed() < FILE_INDEX_TTL)
            .map(|(_, _, files, capped)| (files.clone(), *capped))
    });
    cached.unwrap_or_else(|| {
        let (files, capped) = clash::infrastructure::explorer::list_files(root);
        let files = std::sync::Arc::new(files);
        if let Ok(mut g) = FILE_INDEX.lock() {
            *g = Some((
                root.to_path_buf(),
                std::time::Instant::now(),
                files.clone(),
                capped,
            ));
        }
        (files, capped)
    })
}

/// Fuzzy-find files under `root` (the panel's filter box).
#[tauri::command]
async fn explorer_find(root: String, query: String, limit: usize) -> Result<FindResult, String> {
    blocking(move || {
        let (files, capped) = file_index(std::path::Path::new(&root));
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

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SearchResult {
    #[serde(flatten)]
    outcome: clash::infrastructure::explorer::SearchOutcome,
    /// The folder is past the index cap: only part of it was searched.
    partial: bool,
}

// The newest search of each kind; an older one still running stops.
static SEARCH_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static DEFINITION_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Search the text of the files under `root` (the panel's search mode), or
/// with `definition` look for where `query` is declared.
#[tauri::command]
async fn explorer_search(
    root: String,
    query: String,
    case_sensitive: Option<bool>,
    whole_word: bool,
    definition: bool,
    from: Option<String>,
    limit: usize,
) -> Result<SearchResult, String> {
    use std::sync::atomic::Ordering;
    let counter = if definition {
        &DEFINITION_GEN
    } else {
        &SEARCH_GEN
    };
    let mine = counter.fetch_add(1, Ordering::SeqCst) + 1;
    blocking(move || {
        let root = std::path::PathBuf::from(root);
        let (files, partial) = file_index(&root);
        let req = clash::infrastructure::explorer::SearchRequest {
            query,
            case_sensitive,
            whole_word,
            definition,
            from,
            limit,
        };
        let outcome = clash::infrastructure::explorer::search_files(&root, &files, &req, &|| {
            counter.load(Ordering::SeqCst) != mine
        });
        SearchResult { outcome, partial }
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
    /// A session store's directory (`SessionStore::root`). Invalidates the
    /// rows its writes change.
    Sessions,
    /// The status files. Emits `statuses-changed` so the list refreshes now
    /// rather than at its next poll.
    Statuses,
    /// The scratch tree. Emits `scratch-changed` so the notes tree re-lists.
    Scratch,
    /// The workflows root. Emits `workflows-changed`.
    Workflows,
    /// The config directory. Reloads `config.toml` and emits `config-changed`.
    Config,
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
    let statuses = clash::infrastructure::hooks::status_dir();
    // Created if missing: a path that doesn't exist is not watched.
    for dir in [&statuses, &scratch, &workflows, &config_dir] {
        let _ = std::fs::create_dir_all(dir);
    }

    let mut roots = vec![
        (WatchRoot::Statuses, statuses),
        (WatchRoot::Scratch, scratch),
        (WatchRoot::Workflows, workflows),
        (WatchRoot::Config, config_dir),
    ];
    // Never created: `~/.omp` is omp's to make. `watch_the_watcher` picks up
    // one that appears later.
    for root in state.backend.session_roots() {
        roots.push((WatchRoot::Sessions, root));
    }

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(WatchRoot, Vec<PathBuf>)>();
    let watcher =
        clash::infrastructure::fs::watcher::RoutedWatcher::new(roots, tx, settings.debounce())
            .map_err(|e| tracing::warn!("FS watcher unavailable: {}", e))
            .ok();

    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut seen = clash::infrastructure::hooks::SeenStatuses::default();
        while let Some((root, paths)) = rx.recv().await {
            let state = handle.state::<GuiState>();
            match root {
                WatchRoot::Sessions => {
                    // Each store reads only the writes that change a row: tool
                    // results, memory files and omp's lock files dirty nothing.
                    state.backend.invalidate_session_cache(&paths);
                }
                WatchRoot::Statuses => {
                    if seen.changed(&paths) {
                        let _ = handle.emit("statuses-changed", ());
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

/// Keep the watcher running for as long as the app does: check it, and when it
/// no longer reports, rebuild it and read again what it may have missed.
fn watch_the_watcher(app: tauri::AppHandle) {
    use clash::infrastructure::fs::watcher::check_interval;
    std::thread::spawn(move || {
        let mut failures = 0;
        loop {
            std::thread::sleep(check_interval(failures));
            let state = app.state::<GuiState>();
            let checked = match state.watcher.lock().unwrap().as_mut() {
                Some(watcher) => watcher.check(),
                None => Err("it did not start".to_string()),
            };
            let Err(why) = checked else {
                failures = 0;
                continue;
            };
            failures += 1;
            tracing::warn!("FS watcher restarted: {why}");
            rebuild_watcher(&app);
            state.backend.invalidate_session_cache_all();
            emit_config_reload(&app);
            let _ = app.emit("statuses-changed", ());
            let _ = app.emit("scratch-changed", ());
            let _ = app.emit("workflows-changed", serde_json::json!({ "all": true }));
        }
    });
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
        let expanded = clash::infrastructure::home::expand(trimmed);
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

/// One agent CLI as the frontend sees it: what it is, and how it stands here.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentInfo {
    #[serde(flatten)]
    about: clash::application::harness::Descriptor,
    /// Its binary resolves: the pickers grey it out otherwise, rather than
    /// letting a spawn die with ENOENT.
    installed: bool,
    bin: String,
    bin_key: &'static str,
    lead: String,
    lead_key: &'static str,
    subagent: String,
    /// Empty where nothing pins its subagents.
    subagent_key: &'static str,
    /// Its status plugin (`PluginState::as_str`); `None` where it has none.
    plugin: Option<&'static str>,
}

fn agent_infos(cfg: &clash::infrastructure::config::Config) -> Vec<AgentInfo> {
    use clash::application::connections::Reporting;
    clash::application::harness::descriptors()
        .into_iter()
        .zip(clash::infrastructure::harness::all())
        .map(|(about, r)| {
            let s = r.settings(cfg);
            let installed = bin_available(&s.bin);
            AgentInfo {
                plugin: match r.reporting(&s, installed) {
                    Some(Reporting::Plugin(p)) => Some(p.as_str()),
                    _ => None,
                },
                about,
                installed,
                bin: s.bin,
                bin_key: s.bin_setting,
                lead: s.lead,
                lead_key: s.lead_setting,
                subagent: s.subagent,
                subagent_key: s.subagent_setting,
            }
        })
        .collect()
}

/// The setting keys of every agent CLI's own rows: its binary and models.
fn agent_keys(cfg: &clash::infrastructure::config::Config) -> Vec<&'static str> {
    clash::infrastructure::harness::all()
        .flat_map(|r| {
            let s = r.settings(cfg);
            [s.bin_setting, s.lead_setting, s.subagent_setting]
        })
        .filter(|k| !k.is_empty())
        .collect()
}

fn bin_keys(cfg: &clash::infrastructure::config::Config) -> Vec<&'static str> {
    clash::infrastructure::harness::all()
        .map(|r| r.settings(cfg).bin_setting)
        .collect()
}

/// Agent-CLI settings for the new-session dialog and Settings panel.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentSettings {
    /// Every agent CLI, in clash's order (`gui/dist/agents.js`).
    agents: Vec<AgentInfo>,
    default_agent: String,
    workflow_agent: String,
    delegation: String,
    /// `auto` | `off`, and the two tier models of a sized review round.
    review_sizing: String,
    small_review_model: String,
    large_review_subagent_model: String,
    assist: String,
    /// `workflows.auto_limit`.
    auto_limit: u32,
    /// `overview` | `critical` | `full`: what an explain round writes up front.
    explain_detail: String,
}

pub(crate) fn bin_available(bin: &str) -> bool {
    clash::infrastructure::agent::bin_available(bin)
}

#[tauri::command]
fn get_agent_settings(state: State<'_, GuiState>) -> AgentSettings {
    let cfg = state.config.get();
    let subagents = cfg.workflow_delegation(cfg.default_agent()).subagents;
    let sizing = cfg.review_sizing().enabled();
    AgentSettings {
        agents: agent_infos(&cfg),
        default_agent: cfg.default_agent().as_str().to_string(),
        workflow_agent: if clash::application::workflow::agent_asks("", &cfg.workflows.agent) {
            "ask".to_string()
        } else {
            clash::domain::entities::AgentKind::parse(&cfg.workflows.agent)
                .as_str()
                .to_string()
        },
        delegation: if subagents { "subagents" } else { "solo" }.to_string(),
        review_sizing: if sizing { "auto" } else { "off" }.to_string(),
        small_review_model: cfg.workflows.small_review_model,
        large_review_subagent_model: cfg.workflows.large_review_subagent_model,
        assist: match cfg.workflows.assist.as_str() {
            "autopilot" | "off" => cfg.workflows.assist.clone(),
            _ => "suggest".to_string(),
        },
        auto_limit: cfg.workflows.auto_limit,
        explain_detail: clash::domain::workflow::ExplainDetail::parse(
            &cfg.workflows.explain_detail,
        )
        .as_str()
        .to_string(),
    }
}

/// Write one agent-CLI setting to the shared `config.toml`: an agent's own
/// binary or model key (`agent_keys`), or one of `general.default_agent`,
/// `workflows.agent`, `workflows.delegation`, `workflows.assist`,
/// `workflows.auto_limit`,
/// `workflows.explain_detail`, `workflows.review_sizing`,
/// `workflows.small_review_model`, `workflows.large_review_subagent_model`. An
/// empty value resets it to the default; an absolute binary path must exist,
/// since a typo there would break every later spawn with an opaque ENOENT.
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
        k if value.contains('/') && bin_keys(&state.config.get()).contains(&k) => {
            let expanded = clash::infrastructure::home::expand(value);
            if !expanded.is_file() {
                return Err(format!("Not a file: {}", expanded.display()));
            }
            value.to_string()
        }
        "workflows.delegation"
            if !value.is_empty() && !["subagents", "solo", "team"].contains(&value) =>
        {
            return Err(format!("Not a delegation mode: {value}"));
        }
        "workflows.assist"
            if !value.is_empty() && !["suggest", "autopilot", "off"].contains(&value) =>
        {
            return Err(format!("Not an assist mode: {value}"));
        }
        "workflows.auto_limit"
            if !value.is_empty() && !value.parse::<u32>().is_ok_and(|n| (1..=8).contains(&n)) =>
        {
            return Err(format!("Not a number from 1 to 8: {value}"));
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
        | "workflows.delegation"
        | "workflows.assist"
        | "workflows.auto_limit"
        | "workflows.explain_detail"
        | "workflows.review_sizing"
        | "workflows.small_review_model"
        | "workflows.large_review_subagent_model" => value.to_string(),
        k if agent_keys(&state.config.get()).contains(&k) => value.to_string(),
        other => return Err(format!("Not an agent setting: {other}")),
    };
    let result = if value.is_empty() {
        state.config.reset_values(&[key.as_str()])
    } else {
        let json = match value.parse::<u32>() {
            Ok(n) if key == "workflows.auto_limit" => serde_json::Value::from(n),
            _ => serde_json::Value::String(value),
        };
        state.config.set_json(&[(key.as_str(), json)])
    };
    result.map_err(|e| e.to_string())?;
    Ok(get_agent_settings(state))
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

/// Delete a scratch note by id (file name).
#[tauri::command]
fn delete_scratch_note(state: State<'_, GuiState>, id: String) -> Result<(), String> {
    use clash::domain::ports::DataRepository;
    state
        .backend
        .delete_scratch_note(&id)
        .map_err(|e| e.to_string())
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

/// The conversation a session is on now: of every id its registry entry
/// answers to, the one whose transcript was written last, with its project
/// folder and file. A `/clear` or a resume moves a live session to a new
/// transcript while its row keeps the id its PTY was started under.
fn current_conversation(
    state: &GuiState,
    candidates: &[String],
    session_id: &str,
) -> Option<(String, String, std::path::PathBuf)> {
    let registry = clash::infrastructure::hooks::registry::load();
    let ids = clash::application::registry::session_aliases(&registry, session_id);
    candidates
        .iter()
        .flat_map(|proj| ids.iter().map(move |id| (proj, id)))
        .filter_map(|(proj, id)| {
            let file = state.backend.transcript_file(proj, id)?;
            let at = std::fs::metadata(&file).and_then(|m| m.modified()).ok()?;
            Some((at, proj.clone(), id.clone(), file))
        })
        .max_by_key(|(at, ..)| *at)
        .map(|(_, proj, id, file)| (proj, id, file))
}

/// Where a session's transcript paths are shortened from: its folder and
/// your home.
fn session_roots(state: &GuiState, session_id: &str) -> (String, String) {
    let prev = state.previous.lock().unwrap();
    let cwd = prev
        .iter()
        .find(|s| s.id == session_id)
        .map(|s| s.cwd.clone().unwrap_or_else(|| s.project_path.clone()))
        .unwrap_or_default();
    let user = dirs::home_dir()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_default();
    (cwd, user)
}

/// A session's transcript with what the Conversation view decides its
/// controls with (`conversation::caps_of`), so the first paint has both.
/// `caps` is `null` for a session the list does not hold; a read whose stamp is
/// current carries `caps` alone (`blocked` moves with no transcript write).
#[derive(serde::Serialize)]
struct SessionTurns {
    #[serde(flatten)]
    transcript: Option<clash::domain::activity::Transcript>,
    caps: Option<conversation::SessionCaps>,
}

/// The newest `count` turns of a session's conversation, or of one of its
/// subagents (`agent_id`); only `caps` when its `stamp` is still `stamp`,
/// after holding the read up to `wait_ms` for it to change. A session with
/// no transcript file (Hermes) is read from its store.
#[tauri::command]
async fn get_session_turns(
    app: tauri::AppHandle,
    project: String,
    session_id: String,
    agent_id: Option<String>,
    count: usize,
    stamp: Option<String>,
    wait_ms: Option<u64>,
) -> Result<SessionTurns, String> {
    session_turns(
        app,
        project,
        session_id,
        agent_id,
        count,
        stamp,
        wait_ms.unwrap_or(0),
    )
    .await
}

/// How often a held turns read looks at the transcript's stamp.
const TURNS_WATCH_TICK_MS: u64 = 50;
/// Every this many looks it asks again which file is the conversation's:
/// a `/clear` moves a live session to a new one.
const TURNS_RESOLVE_EVERY: u32 = 10;

/// Hold a turns read until the files of the conversation are no longer the
/// ones `stamp` was read from (its last part), or `wait_ms` (capped) went by.
/// One written nowhere yet is held a second at most.
async fn wait_for_turns(
    app: &tauri::AppHandle,
    project: &str,
    session_id: &str,
    agent_id: Option<&str>,
    stamp: &str,
    wait_ms: u64,
) {
    use std::time::{Duration, Instant};
    let wait = Duration::from_millis(wait_ms.min(clash::application::remote::MAX_TURNS_WAIT_MS));
    let deadline = Instant::now() + wait;
    let mut files = Vec::new();
    for look in 0u32.. {
        if look % TURNS_RESOLVE_EVERY == 0 {
            let (app, project, id) = (app.clone(), project.to_string(), session_id.to_string());
            let agent = agent_id.map(str::to_string);
            files = blocking(move || {
                let state = app.state::<GuiState>();
                let candidates = project_dir_candidates(&state, &project, &id);
                match transcript_file(&state, &candidates, &id, agent.as_deref()) {
                    Some(file) => vec![file],
                    None => state.backend.database_files(&id),
                }
            })
            .await
            .unwrap_or_default();
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        if files.is_empty() {
            return tokio::time::sleep(left.min(Duration::from_secs(1))).await;
        }
        let now = clash::infrastructure::activity::files_stamp(&files);
        if stamp.rsplit('.').next() != Some(now.as_str()) {
            return;
        }
        tokio::time::sleep(left.min(Duration::from_millis(TURNS_WATCH_TICK_MS))).await;
    }
}

/// What `get_session_turns` does, for the phone's route as well.
async fn session_turns(
    app: tauri::AppHandle,
    project: String,
    session_id: String,
    agent_id: Option<String>,
    count: usize,
    stamp: Option<String>,
    wait_ms: u64,
) -> Result<SessionTurns, String> {
    use clash::application::activity::Roots;
    use clash::infrastructure::activity as io;
    if let (Some(held), true) = (stamp.as_deref(), wait_ms > 0) {
        wait_for_turns(
            &app,
            &project,
            &session_id,
            agent_id.as_deref(),
            held,
            wait_ms,
        )
        .await;
    }
    let handle = app.clone();
    let id = session_id.clone();
    let agent_id_is_none = agent_id.is_none();
    let turns = try_blocking(move || {
        let state = app.state::<GuiState>();
        let candidates = project_dir_candidates(&state, &project, &session_id);
        let (cwd, user) = session_roots(&state, &session_id);
        let roots = Roots {
            home: "",
            cwd: &cwd,
            user: &user,
        };
        let file = transcript_file(&state, &candidates, &session_id, agent_id.as_deref());
        if let Some(file) = file {
            if stamp.as_deref() == Some(io::file_stamp(&file).as_str()) {
                return Ok(None);
            }
            return Ok(Some(io::transcript(
                &file,
                &roots,
                agent_id.is_some(),
                count,
            )));
        }
        // Before the messages are read: a write meanwhile then shows as a
        // change to the next held read.
        let written = io::files_stamp(&state.backend.database_files(&session_id));
        let lines = candidates.iter().find_map(|proj| {
            let source =
                state
                    .backend
                    .conversation_source(proj, &session_id, agent_id.as_deref())?;
            match source {
                io::Source::Lines(lines) => Some(lines),
                io::Source::File(_) => None,
            }
        });
        if lines.is_none() && agent_id.is_some() {
            return Err("this subagent's transcript is gone".into());
        }
        let lines = lines.unwrap_or_default();
        // A model switch the store alone records is part of the stamp.
        let seen = state.backend.live_model(&session_id);
        let now = format!(
            "m{}:{}:{}.{written}",
            lines.len(),
            stamp_of(&lines.last().map(ToString::to_string).unwrap_or_default()),
            stamp_of(seen.as_ref().map_or("", |(value, _)| value))
        );
        if stamp.as_deref() == Some(now.as_str()) {
            return Ok(None);
        }
        let read = io::transcript_of(&lines, &roots, agent_id.is_some(), count, now);
        let (model, model_name) = seen.unzip();
        Ok(Some(clash::domain::activity::Transcript {
            model: model.or(read.model),
            model_name: model_name.or(read.model_name),
            ..read
        }))
    })
    .await?;
    let turns = match turns {
        Some(t) if t.model.is_none() && agent_id_is_none => {
            Some(with_launch_model(&handle, &id, t).await)
        }
        Some(t) => Some(with_catalog_name(&handle, &id, t)),
        t => t,
    };
    // In the word the session's screen uses, which the mode menu lists.
    let turns = turns.map(|mut t| {
        t.mode = t.mode.and_then(|recorded| {
            let (session, _) = displayed_session(&handle.state::<GuiState>(), &id)?;
            clash::application::agent_console::console(session.agent)
                .mode_named(&recorded)
                .map(str::to_string)
        });
        t
    });
    Ok(SessionTurns {
        transcript: turns,
        caps: conversation::caps_of(&handle.state::<GuiState>(), &id),
    })
}

/// The transcript file of a session's current conversation, or of one of
/// its subagents (`agent`); `None` for a session that keeps none (Hermes).
fn transcript_file(
    state: &GuiState,
    candidates: &[String],
    session_id: &str,
    agent: Option<&str>,
) -> Option<std::path::PathBuf> {
    let current = current_conversation(state, candidates, session_id);
    match agent {
        // A subagent belongs to the conversation that started it: the
        // current one first, then any the session has been on.
        Some(agent) => current
            .iter()
            .map(|(proj, id, _)| (proj.as_str(), id.as_str()))
            .chain(candidates.iter().map(|p| (p.as_str(), session_id)))
            .filter_map(|(proj, id)| state.backend.subagent_file(proj, id, agent))
            .find(|f| f.is_file()),
        None => current.map(|(_, _, file)| file),
    }
}

/// A picture of a session's conversation, as `get_session_turns` named it.
#[derive(serde::Serialize)]
struct SessionPicture {
    mime: String,
    /// Base64.
    data: String,
}

/// The picture `image` (a turn's or a step's `images[].id`) of a session's
/// conversation, or of one of its subagents (`agent_id`).
#[tauri::command]
async fn get_session_image(
    app: tauri::AppHandle,
    project: String,
    session_id: String,
    agent_id: Option<String>,
    image: String,
) -> Result<SessionPicture, String> {
    session_image(app, project, session_id, agent_id, image).await
}

/// What `get_session_image` does, for the phone's route as well.
async fn session_image(
    app: tauri::AppHandle,
    project: String,
    session_id: String,
    agent_id: Option<String>,
    image: String,
) -> Result<SessionPicture, String> {
    use clash::infrastructure::activity as io;
    try_blocking(move || {
        let state = app.state::<GuiState>();
        let candidates = project_dir_candidates(&state, &project, &session_id);
        let file = transcript_file(&state, &candidates, &session_id, agent_id.as_deref())
            .ok_or("this conversation has no transcript")?;
        let (cwd, user) = session_roots(&state, &session_id);
        let roots = clash::application::activity::Roots {
            home: "",
            cwd: &cwd,
            user: &user,
        };
        let (mime, data) =
            io::picture(&file, &roots, agent_id.is_some(), &image).ok_or("this picture is gone")?;
        Ok(SessionPicture { mime, data })
    })
    .await
}

/// A short, stable tag of `text`, for a stamp: letters and digits only.
fn stamp_of(text: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    format!("{:x}", h.finish())
}

/// `t` with its agent's catalog name for its model (`Runtime::model_label`:
/// OMP's *GLM 5.3*, not its selector): the name the model menu shows.
fn with_catalog_name(
    app: &tauri::AppHandle,
    session_id: &str,
    mut t: clash::domain::activity::Transcript,
) -> clash::domain::activity::Transcript {
    let state = app.state::<GuiState>();
    let Some((session, _)) = displayed_session(&state, session_id) else {
        return t;
    };
    if let Some(id) = t.model.clone() {
        if t.model_name.as_deref().is_none_or(|n| n == id) {
            let agents = state.agents();
            let runtime = clash::infrastructure::harness::of(session.agent);
            if let Some(label) = runtime.model_label(agents.settings(session.agent), &id) {
                t.model_name = Some(label);
            }
        }
    }
    t
}

/// `t` with the model a session started on, while its transcript names none
/// yet (`Runtime::launch_model`): the chip shows what the terminal does from
/// the start.
async fn with_launch_model(
    app: &tauri::AppHandle,
    session_id: &str,
    mut t: clash::domain::activity::Transcript,
) -> clash::domain::activity::Transcript {
    let state = app.state::<GuiState>();
    let Some((session, _)) = displayed_session(&state, session_id) else {
        return t;
    };
    let pid = if session.is_running {
        let mut control = state.control.lock().await;
        ensure_connected(&mut control).await;
        control
            .list_sessions()
            .await
            .unwrap_or_default()
            .into_iter()
            .find(|i| i.session_id == session_id)
            .map(|i| i.pid)
    } else {
        None
    };
    let cwd = session.cwd.clone().unwrap_or(session.project_path.clone());
    let runtime = clash::infrastructure::harness::of(session.agent);
    let seen = tauri::async_runtime::spawn_blocking(move || runtime.launch_model(pid, &cwd))
        .await
        .ok()
        .flatten();
    if let Some(m) = seen {
        t.model = Some(m.id);
        t.model_name = Some(m.name);
    }
    t
}

/// A session's subagents, each as a card: what it was asked, how it stands,
/// what it did. Newest first.
#[tauri::command]
async fn get_subagent_cards(
    app: tauri::AppHandle,
    project: String,
    session_id: String,
) -> Result<Vec<clash::domain::activity::AgentSummary>, String> {
    subagent_cards(app, project, session_id).await
}

/// What `get_subagent_cards` does, for the phone's route as well.
async fn subagent_cards(
    app: tauri::AppHandle,
    project: String,
    session_id: String,
) -> Result<Vec<clash::domain::activity::AgentSummary>, String> {
    use clash::application::activity::Roots;
    use clash::domain::ports::DataRepository;
    try_blocking(move || {
        let state = app.state::<GuiState>();
        let candidates = project_dir_candidates(&state, &project, &session_id);
        // The conversation the session is on now, then the id it is listed by.
        let current = current_conversation(&state, &candidates, &session_id);
        let places = current
            .into_iter()
            .map(|(proj, id, _)| (proj, id))
            .chain(candidates.iter().map(|p| (p.clone(), session_id.clone())));
        for (proj, conversation) in places {
            let subs = state
                .backend
                .load_subagents(&proj, &conversation)
                .map_err(|e| e.to_string())?;
            if subs.is_empty() {
                continue;
            }
            let (cwd, user) = session_roots(&state, &session_id);
            let roots = Roots {
                home: "",
                cwd: &cwd,
                user: &user,
            };
            let read: Vec<_> = subs
                .into_iter()
                .filter_map(|sub| {
                    let source =
                        state
                            .backend
                            .conversation_source(&proj, &conversation, Some(&sub.id))?;
                    Some((sub, source))
                })
                .collect();
            let mut cards = clash::infrastructure::activity::agent_summaries(&read, &roots);
            cards.sort_by(|a, b| b.started_at.cmp(&a.started_at).then(a.id.cmp(&b.id)));
            return Ok(cards);
        }
        Ok(Vec::new())
    })
    .await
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
    output_within(
        tokio::process::Command::new("git")
            .args(["rev-parse", "--verify", "--quiet", &refname])
            .current_dir(dir),
        TOOL_TIMEOUT,
    )
    .await
    .is_ok_and(|o| o.status.success())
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
        let out = output_within(
            tokio::process::Command::new("git")
                .args(["rev-parse", "--abbrev-ref", "HEAD"])
                .current_dir(project_path),
            TOOL_TIMEOUT,
        )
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
#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn create_worktree_session(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    name: String,
    project_path: String,
    cols: u16,
    rows: u16,
    agent: Option<String>,
    model: Option<String>,
    mode: Option<String>,
    first: Option<Vec<String>>,
) -> Result<String, String> {
    let agent = agent
        .as_deref()
        .map(clash::domain::entities::AgentKind::parse)
        .unwrap_or_else(|| state.config.get().default_agent());
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Name is required".to_string());
    }
    let agents = state.agents();
    let picked = model.as_deref().unwrap_or_default();
    // Refused before the worktree exists.
    let mode = mode.as_deref().unwrap_or_default();
    agents.with_mode(
        agent,
        agents.with_model(agent, Default::default(), picked)?,
        mode,
    )?;
    let first = conversation::first_messages(first)?;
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
    clash::infrastructure::hooks::save_session_name(&session_id, &name, Some(&wt_str));
    clash::infrastructure::hooks::write_session_status(&session_id, "starting");

    let launch = agents.with_model(agent, agents.fresh(agent, &session_id, &wt_str), picked)?;
    let launch = agents.with_mode(agent, launch, mode)?;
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
    conversation::queue_first(&state, &session_id, &first)?;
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
        clash::infrastructure::hooks::write_session_status(id, "idle");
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

/// The least time between two OSC 9 / 777 alerts from one session.
const OSC_NOTICE_GAP: std::time::Duration = std::time::Duration::from_secs(5);

/// Parse a terminal notification escape sequence from raw PTY output.
///
/// Supports the two formats agent tools emit:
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

/// Listening TCP ports of a session's process tree, on demand from the
/// details panel.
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
    if let Ok(out) = output_within(
        tokio::process::Command::new("pgrep").args(["-P", &root.to_string()]),
        TOOL_TIMEOUT,
    )
    .await
    {
        pids.extend(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty()),
        );
    }
    let out = output_within(
        tokio::process::Command::new("lsof").args([
            "-a",
            "-iTCP",
            "-sTCP:LISTEN",
            "-P",
            "-n",
            "-p",
            &pids.join(","),
        ]),
        TOOL_TIMEOUT,
    )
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

// ── Embedded browser panel (child webviews, one per tab) ─────────────

const BROWSER_LABEL_PREFIX: &str = "embedded-browser";

fn browser_tab_label(tab: &str) -> String {
    format!("{}-{}", BROWSER_LABEL_PREFIX, tab)
}

fn browser_tab(app: &tauri::AppHandle, tab: &str) -> Option<tauri::Webview> {
    app.webviews().get(&browser_tab_label(tab)).cloned()
}

/// Any open browser tab: they all share one data store.
pub(crate) fn any_browser_tab(app: &tauri::AppHandle) -> Option<tauri::Webview> {
    app.webviews()
        .into_iter()
        .find(|(label, _)| label.starts_with(BROWSER_LABEL_PREFIX))
        .map(|(_, wv)| wv)
}

/// A browser webview nobody sees, on the shared store, for *Import now*
/// with no tab open; the caller closes it.
pub(crate) async fn hidden_browser_webview(
    app: &tauri::AppHandle,
) -> Result<tauri::Webview, String> {
    let win = app.get_window("main").ok_or("no main window")?;
    let label = format!("{BROWSER_LABEL_PREFIX}-signins");
    let (tx, rx) = tokio::sync::oneshot::channel();
    let win2 = win.clone();
    win.run_on_main_thread(move || {
        let builder = browser_builder(
            &label,
            tauri::WebviewUrl::External("about:blank".parse().expect("about:blank")),
        );
        let res = win2
            .add_child(
                builder,
                tauri::LogicalPosition::new(0.0, 0.0),
                tauri::LogicalSize::new(1.0, 1.0),
            )
            .map_err(|e| e.to_string());
        let _ = tx.send(res);
    })
    .map_err(|e| e.to_string())?;
    let wv = rx.await.map_err(|e| e.to_string())??;
    let _ = wv.hide();
    Ok(wv)
}

/// Every browser webview starts from this: the shared persistent store.
fn browser_builder(
    label: &str,
    url: tauri::WebviewUrl,
) -> tauri::webview::WebviewBuilder<tauri::Wry> {
    // The console ring `clash browser console` reads, in every page.
    let b = tauri::webview::WebviewBuilder::new(label, url)
        .initialization_script(browser_agent::CONSOLE);
    #[cfg(target_os = "macos")]
    let b = b.data_store_identifier(browser_signins::STORE);
    b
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
#[allow(clippy::too_many_arguments)]
async fn browser_open(
    app: tauri::AppHandle,
    tab: String,
    url: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    signins: Option<bool>,
    hidden: Option<bool>,
) -> Result<(), String> {
    // An agent's tab is made out of sight; the frontend shows it when the
    // human looks at it.
    let show = !hidden.unwrap_or(false);
    let parsed: tauri::Url = url.parse().map_err(|e| format!("bad url: {}", e))?;
    // The first tab of a launch with `browser.signins = auto` opens blank,
    // takes the sign-ins, then goes to its page — so it loads signed in.
    let bring_signins = browser_signins::due(signins.unwrap_or(false));
    let first: tauri::Url = if bring_signins {
        "about:blank".parse().expect("about:blank")
    } else {
        parsed.clone()
    };
    let (dx, dy) = browser_coord_offset(&app).await;
    let (x, y) = (x + dx, y + dy);
    if let Some(wv) = browser_tab(&app, &tab) {
        tracing::info!(%tab, %url, "browser_open: navigating existing webview");
        wv.navigate(parsed).map_err(|e| e.to_string())?;
        set_browser_bounds(&wv, x, y, w, h);
        if show {
            let _ = wv.show();
        }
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
        let builder = browser_builder(&label, tauri::WebviewUrl::External(first))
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
        page_js::prepare(&wv);
        if show {
            let _ = wv.show();
        } else {
            let _ = wv.hide();
        }
        if bring_signins {
            let _ = app.emit("browser-signins", "importing");
            match browser_signins::import_into(&wv, false).await {
                Ok(r) => {
                    let _ = app.emit(
                        "browser-signins",
                        serde_json::to_value(&r).unwrap_or_default(),
                    );
                }
                Err(e) => {
                    tracing::warn!(error = %e, "browser sign-ins not imported");
                    let _ = app.emit("browser-signins", serde_json::json!({ "error": e }));
                }
            }
            wv.navigate(parsed).map_err(|e| e.to_string())?;
        }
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

/// Open the native DevTools window for the tab's page — in a window of its
/// own: WebKit docks it into the window holding the page by default, which
/// here is clash's, and that pushes the whole interface around.
#[tauri::command]
fn browser_devtools(app: tauri::AppHandle, tab: String) -> Result<(), String> {
    let wv = browser_tab(&app, &tab).ok_or("no such tab")?;
    wv.with_webview(|pw| {
        #[cfg(target_os = "macos")]
        // SAFETY: `_inspector` is WKWebView's inspector object (what wry's
        // own `open_devtools` calls); `show` and `detach` take no arguments.
        unsafe {
            use objc2::runtime::AnyObject;
            let wk: *mut AnyObject = pw.inner().cast();
            let inspector: *mut AnyObject = objc2::msg_send![wk, _inspector];
            if !inspector.is_null() {
                let () = objc2::msg_send![inspector, show];
                let () = objc2::msg_send![inspector, detach];
            }
        }
        #[cfg(target_os = "linux")]
        {
            use webkit2gtk::{WebInspectorExt, WebViewExt};
            if let Some(inspector) = pw.inner().inspector() {
                inspector.show();
                inspector.detach();
            }
        }
    })
    .map_err(|e| e.to_string())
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
    system_open(&url)
}

/// Open a URL or a file with what the system opens it with. The caller has
/// checked `what`: an executable file would run.
fn system_open(what: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(not(target_os = "macos"))]
    let cmd = "xdg-open";
    spawn_reaped(std::process::Command::new(cmd).arg(what))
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

/// Open a conversation's picture (base64 `data`) in the system's image app.
/// The page names only a picture type, never a path or a file name.
#[tauri::command]
async fn open_picture(mime: String, data: String) -> Result<(), String> {
    let ext = clash::infrastructure::drops::picture_extension(&mime)
        .ok_or_else(|| format!("not a picture that can be opened: {mime}"))?;
    let path = save_dropped_file(format!("picture.{ext}"), data).await?;
    system_open(&path)
}

/// (Re)connect the control client if the connection was lost.
pub(crate) async fn ensure_connected(client: &mut DaemonClient) {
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
            clash::infrastructure::hooks::write_session_status(id, "idle");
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
fn repair_quit_stashed() {
    let stashed = clash::infrastructure::hooks::take_quit_stashed();
    if stashed.is_empty() {
        return;
    }
    let statuses = clash::infrastructure::hooks::read_all_statuses();
    for id in &stashed {
        let needs_repair = statuses
            .get(id.as_str())
            .map(|(s, _)| *s != clash::domain::entities::SessionStatus::Stashed)
            .unwrap_or(true);
        if needs_repair {
            tracing::info!("Repairing quit-stash status for session {}", id);
            clash::infrastructure::hooks::write_session_status(id, "idle");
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
    // A launch agent's helper process: no window, no daemon, nothing else.
    if std::env::args().nth(1).as_deref() == Some(clash::application::remote_helper::FLAG) {
        remote_helper::run();
        return;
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
            .with_scratch_dir(Some(settings.scratch_dir()))
            .with_workflows_dir(Some(settings.workflows_dir()))
            .with_homes(clash::infrastructure::agent::Agents::from_config(&settings).homes()),
        config,
        previous: Mutex::new(Vec::new()),
        missing_streaks: Mutex::new(HashMap::new()),
        prev_statuses: Mutex::new(HashMap::new()),
        earlier_statuses: Mutex::new(HashMap::new()),
        input_log: Mutex::new(Default::default()),
        sampled_at: std::sync::atomic::AtomicI64::new(0),
        last_stops: Mutex::new(HashMap::new()),
        control: tokio::sync::Mutex::new(DaemonClient::new(DaemonClient::instance_socket_path())),
        stashed: std::sync::atomic::AtomicBool::new(false),
        attached: tokio::sync::Mutex::new(HashMap::new()),
        wild_processes_rx,
        kill_guard: Default::default(),
        notify_enabled: std::sync::atomic::AtomicBool::new(true),
        watcher: Mutex::new(None),
        attention: Mutex::new(clash::application::workflow::AttentionLedger::default()),
        pr_checked: Mutex::new(HashMap::new()),
        pr_errors: Mutex::new(HashMap::new()),
        forge_cache: Mutex::new(HashMap::new()),
        prompt_queue: Mutex::new(clash::application::prompt_queue::PromptQueue::default()),
        desktop_size: Mutex::new(HashMap::new()),
        phone_fit: Mutex::new(HashMap::new()),
        pty_outbox: std::sync::Arc::new(pty_outbox::PtyOutbox::default()),
        launching: Mutex::new(std::collections::HashSet::new()),
        done_cleaned: Mutex::new(std::collections::HashMap::new()),
        last_workflows: Mutex::new(Vec::new()),
        workflows_at: std::sync::atomic::AtomicI64::new(0),
        sessions_gate: tokio::sync::Mutex::new(()),
        sessions_at: std::sync::atomic::AtomicI64::new(0),
        keepers: tokio::sync::Mutex::new(None),
        teams: tokio::sync::Mutex::new(Default::default()),
        keeper_watch: Mutex::new(Default::default()),
    };

    // Status hooks, every agent's (`Runtime::install_status_hook`). The GUI
    // used to rely on the TUI having done this once, which left a GUI-only
    // machine with no hook at all — and a spawn registers a hook only when
    // its file is on disk, so a missing install costs every session its
    // status signals.
    if let Err(e) = clash::infrastructure::hooks::install_status_hooks(&state.agents()) {
        tracing::warn!("Failed to install hooks: {}", e);
    }

    // Skills: everything clash itself wrote is synced at startup (missing
    // installs, refreshes, retired dirs) — nothing there can lose work, so
    // nothing there is worth a popup. Only a file hand-edited since clash
    // wrote it is a decision, and the frontend drives that at boot
    // (get_skills_plan → popup/setting → apply_skills_decision).
    clash::infrastructure::skills::sync_installed(&state.agents().homes());
    // Re-key registry entries whose conversation moved through resume forks
    // (claude --resume writes a NEW transcript while hooks keep reporting
    // the old id) so the session list, persisted pane ids, and the first
    // resume all land on the conversation the user actually left off in.
    // Restore the registry from its backup if the live file is unusable, and log
    // its size — a session list that comes back empty is otherwise
    // indistinguishable from "nothing was ever registered". Before any mutation.
    clash::infrastructure::hooks::registry::heal_registry_file();
    let agents = state.agents();
    clash::infrastructure::hooks::registry::heal_registry_forks(|kind, cwd, id| {
        agents.latest_conversation(kind, cwd, id)
    });

    tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .setup(move |app| {
            // Repair any sessions whose quit "idle" status was clobbered by a
            // dying Claude hook on the previous exit, before the first refresh.
            repair_quit_stashed();
            workflows::run_board_clock(app.handle().clone());
            // One watcher over every root the GUI cares about:
            //   ~/.claude/projects  → session-cache invalidation. Without it the
            //     FsBackend cache goes stale after the first scan: sessions
            //     created during this launch never gain their disk metadata
            //     (encoded project dir, summary), so conversation and subagent
            //     lookups resolve to a non-existent path.
            //   ~/.clash/status     → `statuses-changed`, so a session's new
            //     status shows without waiting for the next poll.
            //   scratch, workflows  → `scratch-changed` / `workflows-changed`, so
            //     the notes tree and workflow board follow external edits.
            //   the config dir      → live config reload.
            // Rebuilt when a directory is repointed in Settings.
            rebuild_watcher(app.handle());
            watch_the_watcher(app.handle().clone());
            // The phone remote (docs/remote.md): off unless `remote.enabled`.
            remote::mark_started();
            remote::apply(app.handle());
            remote::spawn_heartbeat(app.handle().clone());
            // `clash browser` (docs/gui.md → Agents in the browser).
            chrome::manage(app.handle());
            browser_agent::start(app.handle().clone());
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
            remote::set_remote_inbox_read,
            remote::set_remote_insights,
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
            connections::connections_status,
            connections::connection_test,
            connections::connections_install_hooks,
            tunnel::ssh::ssh_tunnel_info,
            tunnel::ssh::set_ssh_tunnel,
            tunnel::ssh::check_ssh_tunnel,
            tunnel::ssh::ssh_tunnel_setup,
            list_sessions,
            resolve_session_ids,
            open_session,
            send_input,
            queue_prompt,
            resume_after_limit,
            search_conversations,
            conversation::conversation_send,
            conversation::conversation_screen,
            conversation::conversation_key,
            conversation::conversation_mode,
            conversation::conversation_dialog,
            conversation::conversation_commands,
            conversation::edit_saved_prompt,
            conversation::conversation_models,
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
            conversation::agent_models,
            create_worktree_session,
            diff_dir,
            git_refs,
            git_log,
            git_blame,
            get_repo_url,
            get_default_branch,
            get_home_dir,
            get_session_turns,
            get_session_image,
            get_subagent_cards,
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
            explorer_search,
            explorer_read,
            explorer_write,
            explorer_reveal,
            get_scratch_dir,
            set_scratch_dir,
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
            browser_agent::browser_agent_settings,
            browser_agent::browser_agent_reply,
            chrome::browser_chrome_setup,
            browser_agent::agent_browser_list,
            browser_agent::agent_browser_set,
            design_mode::browser_pick_start,
            design_mode::browser_pick_poll,
            design_mode::browser_pick_cancel,
            design_mode::design_pick_message,
            browser_close_tab,
            gui_log,
            open_external,
            clipboard_write_text,
            clipboard_read_text,
            pasteboard::clipboard_files,
            save_dropped_file,
            open_picture,
            save_gui_state,
            load_gui_state,
            keepers::list_keepers,
            browser_signins::browser_signins_info,
            browser_signins::browser_import_signins,
            proposals::list_proposals,
            proposals::remove_proposal,
            keepers::save_keeper,
            keepers::keeper_harness_options,
            keepers::keeper_skills,
            keepers::keeper_cli_hint,
            keepers::keeper_calls_page,
            keepers::remove_keeper,
            keepers::set_keeper_pause,
            keepers::call_keeper,
            keepers::cancel_keeper_call,
            keepers::clear_keeper_calls,
            keepers::settle_keeper_result,
            keepers::answer_keeper_rule,
            keepers::recall_keeper_call,
            keepers::continue_keeper_elsewhere,
            keepers::read_keeper_file,
            keepers::write_keeper_file,
            keepers::keeper_charter_follows,
            keepers::reset_keeper_charter,
            keepers::get_keeper_settings,
            keepers::set_keeper_settings,
            insights::insights_status,
            insights::insights_list,
            insights::insights_run,
            insights::insights_end_run,
            insights::insights_usage,
            insights::insights_usage_live,
            insights::insights_outcome,
            insights::insights_install_skill,
            insights::insights_add_instruction,
            insights::insights_clash_checkout,
            insights::get_insights_settings,
            insights::set_insights_settings,
            teams::teams_settings,
            teams::set_teams_enabled,
            teams::team_presets,
            teams::team_templates,
            teams::team_preset_save,
            teams::team_preset_delete,
            teams::team_adopt,
            teams::team_install,
            teams::team_uninstall,
            teams::team_start,
            teams::team_live,
            teams::team_guard,
            teams::team_send,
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
            workflows::create_workflow_swarm,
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
            resources::resources_snapshot,
            resources::resources_stop_process,
            resources::disk_space_scan,
            resources::disk_space_scan_control,
            resources::disk_space_run,
            workflows::start_workflow_agent,
            workflows::approve_workflow_waves,
            workflows::start_workflow_review_agent,
            workflows::continue_workflow_review,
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
            skills::get_skills_plan,
            skills::apply_skills_decision,
            skills::get_skills_update_mode,
            skills::set_skills_update_mode,
            skills::list_skills,
            skills::get_skill,
            skills::skill_create,
            skills::skill_copy,
            skills::skill_set_on,
            skills::skill_restore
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
    tunnel::shutdown();
    browser_agent::stop();
    if let Some(shutdown) = app.try_state::<std::sync::Arc<tokio::sync::Notify>>() {
        shutdown.notify_one();
    }
}

#[cfg(test)]
mod tests {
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
}
