#[derive(Debug, Clone)]
pub enum AgentAction {
    Attach {
        session_id: String,
    },
    /// Spawn a new interactive agent session in the given directory.
    SpawnSession {
        cwd: String,
        /// Optional human-readable label for the session.
        name: Option<String>,
        /// `None` = the configured default agent.
        agent: Option<crate::domain::entities::AgentKind>,
        /// Name of the session preset it starts from, whose setup scripts run.
        preset: Option<String>,
    },
    /// Drop a session: kill daemon PTY, terminate Claude process,
    /// unregister from clash registry. Session disappears from UI.
    DropSession {
        session_id: String,
    },
    /// Drop all sessions: kill all daemon PTYs, terminate all processes,
    /// clear the clash session registry.
    DropAllSessions,
    /// Spawn a new session inside a git worktree created from the selected session's project.
    SpawnInWorktree {
        session_id: String,
    },
    /// Spawn a new session in a worktree created from the given directory.
    SpawnSessionInWorktree {
        cwd: String,
        name: Option<String>,
        agent: crate::domain::entities::AgentKind,
        /// Name of the session preset it starts from, whose setup scripts run.
        preset: Option<String>,
    },
    /// Stash a session: terminate the Claude process and mark idle, but keep
    /// it in the registry. If already idle, unstash by re-attaching.
    StashSession {
        session_id: String,
    },
    /// Stash all running sessions, or unstash all idle sessions.
    StashAllSessions,
    /// Restart a running session on the newest agent binary: stop it (kept
    /// resumable), wait until its PTY is gone, resume its latest
    /// conversation. `confirmed` once the human accepted losing a turn in
    /// flight.
    ReloadSession {
        session_id: String,
        confirmed: bool,
    },
    /// Attach to a session in a new terminal window (TUI stays active).
    AttachNewWindow {
        session_id: String,
    },
    /// Open ALL running sessions in new terminal windows.
    AttachAllNewWindows,
    /// Open a session's project directory in an IDE.
    OpenInIde {
        session_id: String,
    },
    /// Rename a session (update its label in the registry).
    RenameSession {
        session_id: String,
        name: String,
    },
    /// Spawn a session from a named preset (resolved by reducer against store.presets).
    SpawnSessionFromPreset {
        preset_name: String,
    },
    /// Drop a session after teardown scripts have completed.
    DropSessionAfterTeardown {
        session_id: String,
    },
    /// Take over a wild/external session and attach in one step —
    /// re-validate via `Session::takeover_pid` (fresh PID from the
    /// latest scan), emit `Effect::KillWildProcess` for the SIGTERM →
    /// wait → SIGKILL sequence, then chain the regular Attach flow
    /// (which `--resume`s the session under the daemon).
    TakeoverWild {
        session_id: String,
    },
    /// Queue a follow-up prompt, delivered to the session's PTY the next time
    /// it is idle at its input prompt. Pure state — the refresh loop delivers.
    QueuePrompt {
        session_id: String,
        text: String,
    },
    /// Drop every follow-up queued for a session.
    CancelQueuedPrompts {
        session_id: String,
    },
    /// Drop one queued follow-up by position. A stale index is an ordinary
    /// outcome — a delivery can land between listing the queue and picking.
    CancelQueuedPromptAt {
        session_id: String,
        index: usize,
    },
}
