//! Effects — side effects returned by the reducer for the infrastructure to execute.
//!
//! **Clean Architecture principle**: Effects are domain-level descriptions of
//! what should happen, not how. They contain no file paths, no serialization,
//! no framework types. The infrastructure layer translates them into real IO.

use crate::application::actions::Action;

/// Side effects returned by the reducer.
///
/// The reducer is a pure function: it takes state + action and returns
/// new state + a list of effects. The `App` coordinator then executes
/// these effects asynchronously.
#[derive(Debug, Clone)]
pub enum Effect {
    // ── Scratch-note effects ────────────────────────────────────
    /// Create a new empty scratch note titled `title` inside the folder at
    /// `parent` (relative path; `""` = root).
    CreateScratchNote {
        parent: String,
        title: String,
    },
    /// Create a new folder named `name` inside the folder at `parent`.
    CreateScratchDir {
        parent: String,
        name: String,
    },
    /// Rename the entry at `id` (file or folder) to `new_name`.
    RenameScratch {
        id: String,
        new_name: String,
    },
    /// Move the entry at `id` into the folder at `new_parent` (`""` = root),
    /// keeping its name. Folders move with their whole subtree.
    MoveScratch {
        id: String,
        new_parent: String,
    },
    /// Delete a scratch entry by id (folders are removed recursively).
    DeleteScratchNote {
        id: String,
    },
    /// Copy arbitrary text to the system clipboard (e.g. a scratch entry's
    /// absolute/relative path). Best-effort: platform command + OSC 52.
    CopyToClipboard {
        text: String,
    },

    // ── Session effects ────────────────────────────────────────
    DaemonAttach {
        session_id: String,
        /// `Some(agent)` starts a brand-new session of that agent under
        /// `session_id`; `None` resumes (or relaunches) the existing one with
        /// whichever agent the registry records for it.
        fresh: Option<crate::domain::entities::AgentKind>,
        /// Working directory for the subprocess.
        cwd: Option<String>,
        /// Optional session name to persist (for new sessions).
        name: Option<String>,
    },
    /// Start a session in the daemon without entering passthrough (background).
    DaemonStart {
        session_id: String,
        /// Working directory for the subprocess.
        cwd: Option<String>,
        /// Optional session name to persist.
        name: Option<String>,
    },
    DaemonKill {
        session_id: String,
    },
    /// Wait (bounded) until the daemon no longer reports the session alive.
    /// A kill is graceful (`/exit` first), so a start right after it would
    /// find the dying PTY and re-attach it instead of starting fresh.
    AwaitSessionExit {
        session_id: String,
    },
    DaemonKillAll,
    /// Find and terminate the external Claude process for this session,
    /// and kill any associated tmux session.
    ///
    /// `wild_pid` is the PID of a wild claude correlated to (or
    /// synthesized for) this row by the wild scan. When `Some`, the
    /// handler signals it directly — the only way to terminate
    /// synthetic `wild-pid-<pid>` rows, since they have no real session
    /// id for the existing pgrep-by-id path to find.
    TerminateProcess {
        session_id: String,
        wild_pid: Option<u32>,
    },
    /// Terminate the processes of these sessions (id, wild pid), as
    /// [`Effect::TerminateProcess`] does for one.
    TerminateProcesses {
        sessions: Vec<(String, Option<u32>)>,
    },

    // ── Data refresh effects ────────────────────────────────────
    /// Reload the scratch-note list from disk into the store.
    RefreshScratchNotes,
    RefreshSessions,
    RefreshSubagents {
        project: String,
        session_id: String,
    },
    LoadConversation {
        project: String,
        session_id: String,
    },
    /// Lazy-load repo config for a session (for display in SessionDetail).
    LoadRepoConfig {
        session_id: String,
    },
    /// Run `git diff HEAD` in a session's project directory.
    LoadDiff {
        session_id: String,
    },
    LoadSubagentConversation {
        project: String,
        session_id: String,
        agent_id: String,
    },
    /// Register a session in the clash session registry.
    RegisterSession {
        session_id: String,
        name: String,
        cwd: String,
        source_branch: Option<String>,
        agent: crate::domain::entities::AgentKind,
        /// The session preset it was started from, recorded for teardown.
        preset: Option<String>,
    },
    /// Remove a session from the clash session registry.
    UnregisterSession {
        session_id: String,
    },
    /// Clear all sessions from the clash session registry.
    ClearSessionRegistry,
    /// Rename a session in the clash session registry.
    RenameSession {
        session_id: String,
        name: String,
    },
    /// Mark a session as idle in the clash status file (persists across refreshes).
    MarkSessionIdle {
        session_id: String,
    },
    /// Mark a session as starting in the clash status file.
    /// Clears the "idle" hook so the refresh pipeline allows daemon status
    /// to override (otherwise `hook_says_idle` blocks the update).
    MarkSessionStarting {
        session_id: String,
    },
    /// Mark these sessions idle in their clash status files.
    MarkSessionsIdle {
        session_ids: Vec<String>,
    },
    /// Write the quit-stash marker with pre-captured session IDs.
    /// Must execute before DaemonKillAll to avoid the race where daemon
    /// kill → SessionExited → refresh removes sessions from store before
    /// their IDs are captured. See QuitConfirmed in reducer.rs.
    WriteQuitStash {
        session_ids: Vec<String>,
    },
    /// Create a git worktree, then spawn a new daemon session inside it.
    CreateWorktreeAndAttach {
        /// For existing-session flow: the session whose project_path/git_branch to use.
        source_session_id: Option<String>,
        /// Direct cwd for new-session flow.
        cwd: Option<String>,
        new_session_id: String,
        name: String,
        agent: crate::domain::entities::AgentKind,
        /// The session preset it starts from, recorded for teardown.
        preset: Option<String>,
        /// The preset's setup scripts, run in the new worktree.
        setup: Vec<String>,
    },

    /// Open a single session in a new pane/tab/window.
    /// Unlike DaemonAttach, this does NOT suspend the TUI.
    AttachInNewWindow {
        session_id: String,
    },
    /// Open multiple sessions with smart pane/tab layout.
    AttachBatchInNewWindows {
        session_ids: Vec<String>,
    },

    /// Reload the agent team `session_id` leads (`docs/teams.md`).
    RefreshTeam {
        session_id: String,
    },

    // ── Keeper effects (docs/keepers.md) ───────────────────────
    /// Reload the keeper list and whether keepers are on.
    RefreshKeepers,
    /// Record a call you make to a keeper.
    CallKeeper {
        id: String,
        text: String,
    },
    /// Raise one of a keeper's calls again as yours.
    RecallKeeperCall {
        id: String,
        call: String,
    },
    /// Drop a call still waiting for delivery.
    CancelKeeperCall {
        id: String,
        call: String,
    },
    /// Drop every call still waiting for a keeper.
    ClearKeeperCalls {
        id: String,
    },
    /// Stop the turn a session is in, with its agent's own stop key.
    StopTurn {
        session_id: String,
        agent: crate::domain::entities::AgentKind,
    },
    /// Pause a keeper fully, hold its calls, or resume it.
    SetKeeperPause {
        id: String,
        pause: crate::application::keeper::Pause,
    },

    // ── IDE effects ────────────────────────────────────────────
    /// Detect available IDEs for the given project directory.
    DetectIdes {
        project_dir: String,
    },
    /// Detect available editors (IDEs + terminal editors) for a single file,
    /// then show the picker to open it. Used by the scratch-notes view.
    DetectEditors {
        path: String,
    },
    /// Open a project directory in an IDE.
    OpenIde {
        command: String,
        project_dir: String,
        terminal: bool,
    },

    // ── Preset effects ──────────────────────────────────────────
    /// Load presets from .clash/presets.json, global config, .superset/config.json.
    LoadPresets {
        project_dir: String,
    },
    /// Run setup scripts after session creation.
    RunSetupScripts {
        session_id: String,
        scripts: Vec<String>,
        cwd: String,
    },
    /// Run teardown scripts before session drop, then dispatch on_complete.
    RunTeardownScripts {
        scripts: Vec<String>,
        cwd: String,
        on_complete: Action,
    },

    // ── Config effects ──────────────────────────────────────────
    /// Re-read `config.toml` and apply the keys that changed.
    ///
    /// Also fired by the config watch root, so `:reload` and an external edit
    /// take exactly the same path.
    ReloadConfig,

    // ── UI state effects ────────────────────────────────────────
    PerformUpdate,
    Quit,

    // ── Wild-session-takeover infrastructure ────────────────────
    /// Free a wild Claude session's PTY before the chained
    /// `DaemonAttach` resumes it under the daemon: re-verify the PID
    /// is still our claude process, SIGTERM it, wait up to 2s for
    /// exit (escalating to SIGKILL if still alive). Best-effort — if
    /// the process already exited or the PID was reused, the kill is
    /// skipped and the resume proceeds anyway.
    KillWildProcess {
        pid: u32,
    },
}
