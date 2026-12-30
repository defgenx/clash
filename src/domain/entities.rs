//! Domain entities — the core data model.
//!
//! These types represent the business domain: sessions, subagents,
//! scratches, presets and the agent CLIs that run them. Persisted ones use
//! `#[serde(default)]` and `#[serde(flatten)]` for resilience against
//! schema changes in Claude Code's JSON files.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// A scratch entry — a free-form text file *or* a folder the user keeps
/// inside clash, IntelliJ "Scratches and Consoles" style.
///
/// A scratch file is not stored as a structured JSON document: the file on
/// disk (under `~/.clash/scratch/`) *is* the note, so it can be opened
/// in any editor and edited externally too. This
/// struct is a runtime view DTO built from the filesystem listing — none of
/// its fields live in an on-disk JSON document, so it carries no serde
/// defaults/flatten the way persisted entities do.
///
/// The scratch directory is a real folder tree: `load_scratch_notes` walks it
/// recursively and returns a depth-first **pre-order** flattening (each
/// directory immediately followed by its subtree), so `depth` drives tree
/// indentation in both frontends and `parent` lets the GUI rebuild the nesting.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScratchNote {
    /// Path relative to the scratch root, POSIX (`/`) separators, e.g.
    /// `sql/query.sql`. Stable identifier used to open/rename/move/delete.
    /// Top-level entries keep their bare name, so this stays backward
    /// compatible with the old flat layout.
    pub id: String,
    /// Display title — the file stem for files, the folder name for folders.
    pub title: String,
    /// Absolute path to the entry on disk (used to open it in an editor).
    pub path: String,
    /// Last-modified time, epoch milliseconds (0 when unavailable).
    pub updated_at: i64,
    /// File size in bytes (0 for folders).
    pub size: u64,
    /// True when this entry is a directory rather than a file.
    pub is_dir: bool,
    /// Relative path of the containing directory (`""` = scratch root).
    pub parent: String,
    /// Nesting depth (0 = top level) — drives tree indentation.
    pub depth: usize,
}

/// High-level session lifecycle section — groups statuses for display and filtering.
///
/// `External` is distinct from the lifecycle sections: it groups every row
/// whose `Session.source` is `Wild` or `External` regardless of status,
/// keeping non-clash-managed claude processes visually separate from the
/// daemon-managed ones in the global UI. See [`Session::display_section`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SessionSection {
    Active = 0,   // Thinking, Running, Starting, Prompting, Waiting
    Done = 1,     // Stashed
    Fail = 2,     // Errored
    External = 3, // Wild / External source — sorts last so it doesn't intrude
}

impl SessionSection {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Done => "DONE",
            Self::Fail => "FAIL",
            Self::External => "EXTERNAL",
        }
    }
}

/// Where the running Claude process for a session lives, from clash's POV.
///
/// Computed at runtime from cross-referencing the daemon's session list, the
/// in-memory `externally_opened` set, and a periodic ps/lsof scan. Never
/// persisted to disk — `#[serde(skip)]` on the Session field.
///
/// Precedence (highest first): `Daemon > External > Wild > Unknown`. `External`
/// requires both a membership in `externally_opened` AND a wild PID match — that
/// way it self-heals across clash restarts (an empty `externally_opened` after
/// restart simply demotes the row to `Wild`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SessionSource {
    /// PTY managed by clash's own daemon. Default — what every session in the
    /// daemon's session list maps to.
    Daemon,
    /// Spawned by clash via `o`/`O` into another pane/tab/window AND its
    /// process is still detectable by the wild scan.
    External,
    /// Running `claude` process detected outside clash's daemon — bare
    /// invocation in some terminal, or a leftover from a crashed clash whose
    /// `externally_opened` set was lost.
    Wild,
    /// No correlation could be made (e.g. session file exists on disk but no
    /// matching daemon entry and no live PID found).
    #[default]
    Unknown,
}

/// Which coding-agent CLI a session runs. Persisted in the session registry
/// (a missing field reads as `Claude`, the only agent older clash spawned) and
/// carried on every [`Session`] so a resume relaunches the same agent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    #[default]
    Claude,
    /// oh-my-pi (`omp`).
    Omp,
    /// Nous Research's Hermes Agent (`hermes`).
    Hermes,
}

impl AgentKind {
    /// Wire / config spelling (`claude`, `omp`, `hermes`).
    pub fn as_str(&self) -> &'static str {
        match self {
            AgentKind::Claude => "claude",
            AgentKind::Omp => "omp",
            AgentKind::Hermes => "hermes",
        }
    }

    /// Lenient parse: anything unrecognised is `Claude`, matching serde's
    /// missing-field default.
    pub fn parse(s: &str) -> AgentKind {
        match s.trim().to_ascii_lowercase().as_str() {
            "omp" | "oh-my-pi" => AgentKind::Omp,
            "hermes" => AgentKind::Hermes,
            _ => AgentKind::Claude,
        }
    }
}

/// Granular session status — detected by parsing the terminal screen content.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum SessionStatus {
    /// Session process is dead or exited.
    #[default]
    #[serde(rename = "idle", alias = "Idle")]
    Stashed,
    /// Just spawned, not yet producing output.
    Starting,
    /// Actively producing output — Claude is executing tools, writing code.
    Running,
    /// Claude is reasoning / generating (thinking indicator visible or brief output pause).
    Thinking,
    /// Claude is waiting for free-form user text input (prompt visible).
    Waiting,
    /// Claude is asking for tool/action approval — needs Yes/No response.
    Prompting,
    /// Session process died shortly after starting (crash, bad resume, etc.).
    Errored,
    /// Subagent completed its work (not a session-level status).
    #[serde(rename = "done")]
    Done,
}

impl SessionStatus {
    /// A turn may be in flight: restarting now loses it (it has no persisted
    /// conversation yet). `Waiting` counts, as in the GUI's reload guard:
    /// the screen detector calls eight silent seconds "waiting", mid-turn.
    pub fn is_mid_turn(&self) -> bool {
        matches!(
            self,
            Self::Starting | Self::Running | Self::Thinking | Self::Waiting | Self::Prompting
        )
    }

    /// The session cannot go on without you: blocked on a prompt, waiting at
    /// its input, or errored. Entering one notifies; the GUI's inbox uses the
    /// same set (`SESSION_ATTENTION` in gui/dist/attention.js).
    pub fn needs_attention(&self) -> bool {
        matches!(self, Self::Prompting | Self::Waiting | Self::Errored)
    }

    /// Map this status to its high-level session section.
    pub fn section(&self) -> SessionSection {
        match self {
            Self::Thinking | Self::Running | Self::Starting | Self::Prompting | Self::Waiting => {
                SessionSection::Active
            }
            Self::Stashed | Self::Done => SessionSection::Done,
            Self::Errored => SessionSection::Fail,
        }
    }
}

impl std::str::FromStr for SessionStatus {
    type Err = ();

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s {
            "idle" => Ok(SessionStatus::Stashed),
            "starting" => Ok(SessionStatus::Starting),
            "running" => Ok(SessionStatus::Running),
            "thinking" => Ok(SessionStatus::Thinking),
            "waiting" => Ok(SessionStatus::Waiting),
            "prompting" => Ok(SessionStatus::Prompting),
            "errored" => Ok(SessionStatus::Errored),
            "done" => Ok(SessionStatus::Done),
            _ => Err(()),
        }
    }
}

impl std::fmt::Display for SessionStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionStatus::Stashed => write!(f, "Stashed"),
            SessionStatus::Starting => write!(f, "Starting"),
            SessionStatus::Running => write!(f, "Running"),
            SessionStatus::Thinking => write!(f, "Thinking"),
            SessionStatus::Waiting => write!(f, "Waiting"),
            SessionStatus::Prompting => write!(f, "Prompting"),
            SessionStatus::Errored => write!(f, "Errored"),
            SessionStatus::Done => write!(f, "Done"),
        }
    }
}

/// A coding-agent session: a Claude Code transcript under
/// `~/.claude/projects/` or an OMP one under `~/.omp/agent/sessions/`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    #[serde(default)]
    pub id: String,
    /// Which agent CLI owns this conversation.
    #[serde(default)]
    pub agent: AgentKind,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub project_path: String,
    #[serde(default)]
    pub last_modified: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub first_prompt: String,
    #[serde(default)]
    pub has_subagents: bool,
    #[serde(default)]
    pub subagent_count: usize,
    #[serde(default)]
    pub git_branch: String,
    /// Whether this session is currently active (file modified recently).
    #[serde(default)]
    pub is_running: bool,
    /// Granular session status.
    #[serde(default)]
    pub status: SessionStatus,
    /// Git worktree name, if the session is running inside a worktree.
    #[serde(default)]
    pub worktree: Option<String>,
    /// Parent project name for the worktree (display only, computed at runtime).
    #[serde(skip)]
    pub worktree_project: Option<String>,
    /// Optional human-readable label for the session.
    #[serde(default)]
    pub name: Option<String>,
    /// Working directory where the session was started (from clash registry).
    #[serde(default)]
    pub cwd: Option<String>,
    /// The original branch a worktree session was created from.
    #[serde(default)]
    pub source_branch: Option<String>,
    /// Which preset was used to create this session (for teardown lookup).
    #[serde(default)]
    pub preset_name: Option<String>,
    /// `<project>/<slug>` of the workflow item that launched it (from clash
    /// registry).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_item: Option<String>,
    /// Id of the keeper this session is (from clash registry).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keeper: Option<String>,
    /// Who started it, when not you: `keeper:<id>` (from clash registry).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<String>,
    /// In clash's registry: clash started it (or took it over), so the
    /// desktop files it in a workspace, never under UNASSIGNED.
    #[serde(default)]
    pub registered: bool,
    /// Team preset this session leads (from clash registry).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// Live teammates of a running lead, from its clash team or Claude
    /// Code's team files; 0 for every other session.
    #[serde(default)]
    pub teammates: u32,
    /// It leads a clash team, whose members a stash or reload only pauses.
    #[serde(default)]
    pub team_resumes: bool,
    /// Work still going while it waits at its prompt (shells, background
    /// tasks, teammates), as its agent shows it; empty unless `Waiting`.
    #[serde(default, skip_serializing_if = "Background::is_empty")]
    pub background: Background,
    /// Repo-level configuration discovered from the session's cwd (lazy-loaded, not serialized).
    #[serde(skip)]
    pub repo_config: Option<RepoConfig>,
    /// Where the running process for this session lives (Daemon/External/Wild/Unknown).
    /// Computed at runtime by the refresh pipeline; never on disk.
    #[serde(skip)]
    pub source: SessionSource,
    /// PID of the wild claude process backing this session, if `source`
    /// is `Wild` or `External`. Populated by the precedence overlay
    /// alongside `source` so the adopt dialog can hand it to the
    /// takeover effect without a second correlation pass. Never on disk.
    #[serde(skip)]
    pub wild_pid: Option<u32>,
    /// When clash's daemon started the process behind it, epoch ms; 0 when
    /// no daemon PTY backs it. Never on disk.
    #[serde(skip)]
    pub spawned_at: i64,
    /// Its agent is surely at its prompt: the daemon sees its input box, or
    /// its status hook reported the turn over after the transcript's last
    /// write (`session_list::mark_at_prompt`). One such sample is enough to
    /// type into it (`prompt_queue::is_ready`), and the Conversation view
    /// stops calling its last turn working (`turnLive`). Sent to the
    /// frontends, never read from disk.
    #[serde(
        default,
        skip_deserializing,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub at_prompt: bool,
    /// The provider usage limit its last turn stopped on, while nothing has
    /// answered since (`application::usage_limit::latest`). Computed from
    /// its transcript, never on disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<UsageLimit>,
}

/// A provider usage limit an agent stopped on: what it said, and when the
/// limit resets (epoch ms; 0 when it did not say).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageLimit {
    pub message: String,
    #[serde(default)]
    pub resets_at: i64,
    /// When the turn was refused (epoch ms; 0 when unknown).
    #[serde(default)]
    pub at: i64,
    /// The provider that refused it, where its agent has several.
    #[serde(default)]
    pub provider: String,
}

/// The first `max` characters of an id (ids are UUIDs and hashes).
pub fn short_id(id: &str, max: usize) -> &str {
    id.char_indices().nth(max).map_or(id, |(i, _)| &id[..i])
}

impl Session {
    /// Is this session clash's to stop or stash? Not a process running in
    /// a terminal of its own (or another clash's), which only shows here.
    pub fn clash_owned(&self) -> bool {
        self.source != SessionSource::Wild
    }

    /// What a session is called wherever it is named: its name, else the
    /// first 8 characters of its id.
    pub fn display_name(&self) -> &str {
        match self.name.as_deref() {
            Some(n) if !n.trim().is_empty() => n,
            _ => short_id(&self.id, 8),
        }
    }

    /// Case-insensitive text filter match on key fields.
    pub fn matches_filter(&self, filter: &str) -> bool {
        let f = filter.to_lowercase();
        self.id.to_lowercase().contains(&f)
            || self.summary.to_lowercase().contains(&f)
            || self.project_path.to_lowercase().contains(&f)
            || self.git_branch.to_lowercase().contains(&f)
            || self.first_prompt.to_lowercase().contains(&f)
            || self
                .name
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .contains(&f)
            || self
                .source_branch
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .contains(&f)
    }

    /// Section this session renders under in the sessions table.
    ///
    /// Wild and External sources collapse to [`SessionSection::External`]
    /// so they group at the bottom of the list regardless of status —
    /// the global UI keeps clash-managed sessions free of non-clash claude
    /// processes interleaved by name. All other sources fall through to
    /// the lifecycle section derived from `status`.
    pub fn display_section(&self) -> SessionSection {
        match self.source {
            SessionSource::Wild | SessionSource::External => SessionSection::External,
            _ => self.status.section(),
        }
    }

    /// True when this row was synthesized by Phase 7.5 from a live wild
    /// PID with no correlating disk session. Such rows have no real
    /// Claude session id (the id is `wild-pid-<pid>`), so takeover —
    /// which needs a session id to `--resume` — cannot run.
    pub fn is_synthetic_wild(&self) -> bool {
        self.id.starts_with("wild-pid-")
    }

    /// PID to signal when taking over this row's outside claude process.
    ///
    /// Single source of truth for takeover eligibility — consumed by the
    /// input handler (confirm message vs. toast) and the reducer
    /// (re-validates with a fresh PID right before emitting effects).
    /// `Err` carries a human-readable reason rendered verbatim in a toast.
    pub fn takeover_pid(&self) -> Result<u32, &'static str> {
        if self.is_synthetic_wild() {
            return Err("bare claude — no conversation on disk yet to resume");
        }
        match self.source {
            SessionSource::Daemon => Err("daemon-managed — already attachable with a/Enter"),
            SessionSource::Unknown => Err("no live process detected"),
            SessionSource::Wild | SessionSource::External => match self.status {
                SessionStatus::Running
                | SessionStatus::Thinking
                | SessionStatus::Starting
                | SessionStatus::Prompting
                | SessionStatus::Waiting => self
                    .wild_pid
                    .ok_or("no live PID for this session — retry after next scan"),
                // Process is gone — nothing to take over.
                SessionStatus::Stashed | SessionStatus::Done | SessionStatus::Errored => {
                    Err("process is no longer running")
                }
            },
        }
    }
}

/// A subagent spawned by a session or another agent.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Subagent {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub agent_type: String,
    /// The step of its parent that started it (`activity::subagent_call_id`),
    /// where only the parent's transcript says; empty when unknown.
    #[serde(default)]
    pub tool_use_id: String,
    /// The model it runs on, where the store says.
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub parent_session_id: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub last_modified: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub file_path: String,
    /// Whether this subagent is currently active.
    #[serde(default)]
    pub is_running: bool,
    /// Granular status (same as sessions).
    #[serde(default)]
    pub status: SessionStatus,
    /// Git worktree name, if the subagent is running inside a worktree.
    #[serde(default)]
    pub worktree: Option<String>,
    /// Parent project name for the worktree (display only, computed at runtime).
    #[serde(skip)]
    pub worktree_project: Option<String>,
}

/// A conversation message from a session or subagent .jsonl file.
#[derive(Debug, Clone)]
pub struct ConversationMessage {
    pub role: String, // "user" or "assistant"
    pub text: String,
}

/// Repo-level configuration discovered from a session's working directory.
/// Built programmatically by infrastructure — not deserialized from a single JSON file.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RepoConfig {
    pub setup_scripts: Vec<String>,
    pub teardown_scripts: Vec<String>,
    pub mcp_servers: Vec<String>,
    /// Path to .mcp.json if it exists (for display; Claude auto-discovers from cwd).
    pub mcp_config_path: Option<String>,
    pub custom_commands: Vec<String>,
    pub agent_definitions: Vec<String>,
    pub has_claude_settings: bool,
}

/// A session preset — reusable template for session creation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Preset {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Working directory (relative or absolute).
    #[serde(default)]
    pub directory: String,
    /// Initial prompt for Claude.
    #[serde(default)]
    pub prompt: String,
    /// None = ask, Some = auto-decide.
    #[serde(default)]
    pub worktree: Option<bool>,
    #[serde(default)]
    pub setup: Vec<String>,
    #[serde(default)]
    pub teardown: Vec<String>,
    #[serde(skip)]
    pub source: PresetSource,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Where a preset was loaded from.
#[derive(Debug, Clone, Default)]
pub enum PresetSource {
    #[default]
    Project,
    Global,
    Superset,
}

/// Container for .clash/presets.json.
#[derive(Debug, Default, Deserialize)]
pub struct PresetFile {
    #[serde(default)]
    pub presets: HashMap<String, Preset>,
}

/// Superset-compatible config (.superset/config.json).
#[derive(Debug, Default, Deserialize)]
pub struct SupersetConfig {
    #[serde(default)]
    pub setup: Vec<String>,
    #[serde(default)]
    pub teardown: Vec<String>,
}

/// What a session keeps running while it sits at its prompt: the agent will
/// pick the results up on its own (docs/sessions.md → *Background*).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Background {
    /// Background shells.
    pub shells: u32,
    /// Other background tasks: subagents, monitors.
    pub tasks: u32,
    /// Teammates still working.
    pub teammates: u32,
}

impl Background {
    pub fn is_empty(&self) -> bool {
        self.shells == 0 && self.tasks == 0 && self.teammates == 0
    }
}

/// A PTY session the daemon runs, as its `List` reply reports it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionInfo {
    pub session_id: String,
    pub pid: u32,
    pub is_alive: bool,
    pub attached_clients: usize,
    pub created_at: u64,
    /// Session status: "running", "waiting", "idle".
    #[serde(default)]
    pub status: String,
    /// Working directory the session was spawned in.
    #[serde(default)]
    pub cwd: String,
    /// Optional human-readable label for the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Work still going while it waits at its prompt; empty otherwise.
    #[serde(default, skip_serializing_if = "Background::is_empty")]
    pub background: Background,
    /// The agent's own input box is on screen with no turn running: seen,
    /// where `status` "waiting" may only be a long silence.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub at_prompt: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_named_by_its_name_else_its_short_id() {
        let mut s = Session {
            id: "abcdef1234567890".into(),
            name: Some("my-session".into()),
            ..Default::default()
        };
        assert_eq!(s.display_name(), "my-session");
        s.name = Some("  ".into());
        assert_eq!(s.display_name(), "abcdef12");
        s.name = None;
        assert_eq!(s.display_name(), "abcdef12");
        assert_eq!(short_id("abc", 8), "abc");
        assert_eq!(short_id("ééééééééé", 8), "éééééééé");
    }

    #[test]
    fn test_session_matches_filter() {
        let session = Session {
            id: "abc12345".to_string(),
            summary: "Fix login bug".to_string(),
            project_path: "/home/user/myproject".to_string(),
            git_branch: "feature/auth".to_string(),
            first_prompt: "Please fix the auth flow".to_string(),
            ..Default::default()
        };
        assert!(session.matches_filter("abc"));
        assert!(session.matches_filter("login"));
        assert!(session.matches_filter("myproject"));
        assert!(session.matches_filter("auth"));
        assert!(session.matches_filter("fix the auth"));
        assert!(!session.matches_filter("nonexistent"));
        // Case insensitive
        assert!(session.matches_filter("FIX LOGIN"));
    }

    #[test]
    fn test_matches_filter_source_branch() {
        let session = Session {
            id: "abc12345".to_string(),
            source_branch: Some("feature/auth".to_string()),
            ..Default::default()
        };
        assert!(session.matches_filter("auth"));
        assert!(session.matches_filter("feature"));
        assert!(!session.matches_filter("nonexistent"));
    }

    #[test]
    fn test_session_section_mapping() {
        assert_eq!(SessionStatus::Thinking.section(), SessionSection::Active);
        assert_eq!(SessionStatus::Running.section(), SessionSection::Active);
        assert_eq!(SessionStatus::Starting.section(), SessionSection::Active);
        assert_eq!(SessionStatus::Prompting.section(), SessionSection::Active);
        assert_eq!(SessionStatus::Waiting.section(), SessionSection::Active);
        assert_eq!(SessionStatus::Stashed.section(), SessionSection::Done);
        assert_eq!(SessionStatus::Errored.section(), SessionSection::Fail);
        assert_eq!(SessionStatus::Stashed.to_string(), "Stashed");
    }

    #[test]
    fn test_session_section_ordering() {
        assert!(SessionSection::Active < SessionSection::Done);
        assert!(SessionSection::Done < SessionSection::Fail);
        // External sorts last so wild claude rows sink to the bottom of the
        // table, even when their status would otherwise put them in Active.
        assert!(SessionSection::Fail < SessionSection::External);
    }

    #[test]
    fn test_display_section_wild_collapses_to_external() {
        // A wild Running session should NOT render under Active; the whole
        // point of the External section is to keep non-clash claude
        // separated from clash-managed rows.
        let s = Session {
            status: SessionStatus::Running,
            source: SessionSource::Wild,
            ..Default::default()
        };
        assert_eq!(s.display_section(), SessionSection::External);

        // Externally-opened (clash spawned via `o`/`O`) follows the same rule.
        let s = Session {
            status: SessionStatus::Waiting,
            source: SessionSource::External,
            ..Default::default()
        };
        assert_eq!(s.display_section(), SessionSection::External);

        // Daemon-managed: lifecycle section governs as before.
        let s = Session {
            status: SessionStatus::Running,
            source: SessionSource::Daemon,
            ..Default::default()
        };
        assert_eq!(s.display_section(), SessionSection::Active);

        // Unknown source falls through to the lifecycle mapping.
        let s = Session {
            status: SessionStatus::Errored,
            source: SessionSource::Unknown,
            ..Default::default()
        };
        assert_eq!(s.display_section(), SessionSection::Fail);
    }

    /// Truth-table coverage for `Session::takeover_pid` — the central
    /// business rule of the wild-session-takeover feature. Representative
    /// cases across (status × source); the rule collapses many combinations.
    #[test]
    fn test_takeover_pid_truth_table() {
        // (label, source, status, want_takeover)
        let cases: &[(&str, SessionSource, SessionStatus, bool)] = &[
            // Daemon: never takeover-able, regardless of status.
            (
                "daemon+running",
                SessionSource::Daemon,
                SessionStatus::Running,
                false,
            ),
            (
                "daemon+stashed",
                SessionSource::Daemon,
                SessionStatus::Stashed,
                false,
            ),
            // Unknown: nothing to do.
            (
                "unknown+running",
                SessionSource::Unknown,
                SessionStatus::Running,
                false,
            ),
            // Wild + active statuses → takeover offered.
            (
                "wild+running",
                SessionSource::Wild,
                SessionStatus::Running,
                true,
            ),
            (
                "wild+thinking",
                SessionSource::Wild,
                SessionStatus::Thinking,
                true,
            ),
            (
                "wild+starting",
                SessionSource::Wild,
                SessionStatus::Starting,
                true,
            ),
            (
                "wild+waiting",
                SessionSource::Wild,
                SessionStatus::Waiting,
                true,
            ),
            (
                "wild+prompting",
                SessionSource::Wild,
                SessionStatus::Prompting,
                true,
            ),
            // Wild + dead statuses → refuse.
            (
                "wild+stashed",
                SessionSource::Wild,
                SessionStatus::Stashed,
                false,
            ),
            (
                "wild+errored",
                SessionSource::Wild,
                SessionStatus::Errored,
                false,
            ),
            ("wild+done", SessionSource::Wild, SessionStatus::Done, false),
            // External behaves like Wild for takeover purposes.
            (
                "external+running",
                SessionSource::External,
                SessionStatus::Running,
                true,
            ),
            (
                "external+stashed",
                SessionSource::External,
                SessionStatus::Stashed,
                false,
            ),
        ];

        for (label, source, status, want_takeover) in cases {
            let s = Session {
                source: *source,
                status: *status,
                wild_pid: Some(42),
                ..Default::default()
            };
            let got = s.takeover_pid();
            assert_eq!(
                got.is_ok(),
                *want_takeover,
                "{label}: takeover eligibility mismatch"
            );
            if *want_takeover {
                assert_eq!(got, Ok(42), "{label}: must return the wild PID");
            }
        }
    }

    #[test]
    fn test_takeover_pid_requires_live_pid() {
        // Wild + active but no PID resolved yet → refuse with a reason
        // instead of panicking or silently doing nothing.
        let s = Session {
            source: SessionSource::Wild,
            status: SessionStatus::Running,
            wild_pid: None,
            ..Default::default()
        };
        assert!(s.takeover_pid().is_err());
    }

    #[test]
    fn test_takeover_pid_default_session_unknown_source() {
        // Default Session has source = Unknown; ensures the default doesn't
        // silently look takeover-able.
        let s = Session::default();
        assert_eq!(s.source, SessionSource::Unknown);
        assert!(s.takeover_pid().is_err());
    }

    #[test]
    fn test_session_source_default_is_unknown() {
        // The Default impl must not return Daemon — that would silently mark
        // every session daemon-managed in tests / fixtures.
        assert_eq!(SessionSource::default(), SessionSource::Unknown);
    }
}
