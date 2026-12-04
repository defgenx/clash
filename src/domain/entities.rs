//! Domain entities — the core data model.
//!
//! These types represent the business domain of Claude Code Agent Teams.
//! They use `#[serde(default)]` and `#[serde(flatten)]` for resilience
//! against schema changes in Claude Code's JSON files.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// A team member / agent.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    #[serde(default)]
    pub agent_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub agent_type: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub joined_at: Option<serde_json::Value>,
    #[serde(default)]
    pub tmux_pane_id: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub backend_type: Option<String>,
    #[serde(default)]
    pub is_active: bool,
    #[serde(default)]
    pub mode: Option<String>,
    /// Capture unknown fields for forward compatibility.
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
    /// Team name — populated by DataStore::rebuild_all_members(), not from JSON.
    #[serde(skip)]
    pub team_name: String,
}

/// A team configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Team {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub created_at: Option<serde_json::Value>,
    #[serde(default)]
    pub lead_agent_id: Option<String>,
    #[serde(default)]
    pub lead_session_id: Option<String>,
    #[serde(default)]
    pub members: Vec<Member>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Member color palette — cycled by join order so each agent gets a
/// distinct, stable color (same vocabulary Claude Code uses for agents).
const MEMBER_COLORS: [&str; 6] = ["blue", "green", "yellow", "magenta", "cyan", "red"];

impl Team {
    /// True for Claude Code's auto-generated per-session teams: named
    /// `session-<id>` and containing only `team-lead` member(s) (the internal
    /// lead/subagent orchestration scaffolding Claude writes for every session,
    /// never cleaned up). clash hides these from the Teams view — they're
    /// redundant with the Subagents view and are not user-managed teams. A real
    /// team that merely starts with "session-" is kept as long as it has any
    /// non-`team-lead` member. Pure — unit-tested directly.
    pub fn is_session_team(&self) -> bool {
        self.name.starts_with("session-")
            && self.members.iter().all(|m| m.agent_type == "team-lead")
    }

    /// Replace the team description (trimmed).
    pub fn set_description(&mut self, description: &str) {
        self.description = description.trim().to_string();
    }

    /// Add a member. `agent_type` defaults to `general-purpose` when empty;
    /// an empty `model` means "inherit the session default". Rejects empty
    /// and duplicate names.
    pub fn add_member(
        &mut self,
        name: &str,
        agent_type: &str,
        model: &str,
    ) -> std::result::Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Member name cannot be empty".to_string());
        }
        if self.members.iter().any(|m| m.name == name) {
            return Err(format!("Member '{}' already exists", name));
        }
        let agent_type = agent_type.trim();
        let member = Member {
            agent_id: format!("{}@{}", name, self.name),
            name: name.to_string(),
            agent_type: if agent_type.is_empty() {
                "general-purpose".to_string()
            } else {
                agent_type.to_string()
            },
            model: model.trim().to_string(),
            color: MEMBER_COLORS[self.members.len() % MEMBER_COLORS.len()].to_string(),
            ..Default::default()
        };
        self.members.push(member);
        Ok(())
    }

    /// Remove a member by name.
    pub fn remove_member(&mut self, name: &str) -> std::result::Result<(), String> {
        let before = self.members.len();
        self.members.retain(|m| m.name != name);
        if self.members.len() == before {
            Err(format!("No member named '{}'", name))
        } else {
            Ok(())
        }
    }

    /// Change a member's model (empty = inherit the session default).
    pub fn set_member_model(&mut self, name: &str, model: &str) -> std::result::Result<(), String> {
        match self.members.iter_mut().find(|m| m.name == name) {
            Some(m) => {
                m.model = model.trim().to_string();
                Ok(())
            }
            None => Err(format!("No member named '{}'", name)),
        }
    }

    /// Change a member's agent type (empty = `general-purpose`).
    pub fn set_member_type(
        &mut self,
        name: &str,
        agent_type: &str,
    ) -> std::result::Result<(), String> {
        match self.members.iter_mut().find(|m| m.name == name) {
            Some(m) => {
                let t = agent_type.trim();
                m.agent_type = if t.is_empty() {
                    "general-purpose".to_string()
                } else {
                    t.to_string()
                };
                Ok(())
            }
            None => Err(format!("No member named '{}'", name)),
        }
    }

    /// Replace a member's system prompt.
    pub fn set_member_prompt(
        &mut self,
        name: &str,
        prompt: &str,
    ) -> std::result::Result<(), String> {
        match self.members.iter_mut().find(|m| m.name == name) {
            Some(m) => {
                m.prompt = prompt.to_string();
                Ok(())
            }
            None => Err(format!("No member named '{}'", name)),
        }
    }

    /// Rename a member. Rejects empty and duplicate names; keeps the derived
    /// `agent_id` (`name@team`) in sync so it stays stable with the new name.
    pub fn rename_member(&mut self, old: &str, new: &str) -> std::result::Result<(), String> {
        let new = new.trim();
        if new.is_empty() {
            return Err("Member name cannot be empty".to_string());
        }
        if new != old && self.members.iter().any(|m| m.name == new) {
            return Err(format!("Member '{}' already exists", new));
        }
        let team_name = self.name.clone();
        match self.members.iter_mut().find(|m| m.name == old) {
            Some(m) => {
                m.name = new.to_string();
                m.agent_id = format!("{}@{}", new, team_name);
                Ok(())
            }
            None => Err(format!("No member named '{}'", old)),
        }
    }
}

/// Task status.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    #[default]
    Pending,
    InProgress,
    Completed,
    Blocked,
    #[serde(other)]
    Unknown,
}

impl TaskStatus {
    /// Cycle to the next status.
    pub fn next(&self) -> Self {
        match self {
            Self::Pending => Self::InProgress,
            Self::InProgress => Self::Completed,
            Self::Completed => Self::Pending,
            Self::Blocked => Self::Pending,
            Self::Unknown => Self::Pending,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Blocked => "blocked",
            Self::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for TaskStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A task.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub active_form: Option<String>,
    #[serde(default)]
    pub status: TaskStatus,
    #[serde(default)]
    pub blocks: Vec<String>,
    #[serde(default)]
    pub blocked_by: Vec<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// A scratch entry — a free-form text file *or* a folder the user keeps
/// inside clash, IntelliJ "Scratches and Consoles" style.
///
/// Unlike teams/tasks, a scratch file is not stored as a structured JSON
/// document: the file on disk (under `~/.claude/clash/scratch/`) *is* the
/// note, so it can be opened in any editor and edited externally too. This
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
}

impl Session {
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

/// An inbox message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InboxMessage {
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub timestamp: Option<serde_json::Value>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub read: bool,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_session_team() {
        // Claude's auto per-session team: session-* with only a team-lead.
        let mut auto = Team {
            name: "session-01935a18".to_string(),
            ..Default::default()
        };
        auto.members.push(Member {
            name: "team-lead".to_string(),
            agent_type: "team-lead".to_string(),
            ..Default::default()
        });
        assert!(auto.is_session_team());

        // A bare session-* team (no members) is also treated as auto.
        let bare = Team {
            name: "session-deadbeef".to_string(),
            ..Default::default()
        };
        assert!(bare.is_session_team());

        // A real user team is never hidden…
        let mut real = Team {
            name: "backend".to_string(),
            ..Default::default()
        };
        real.add_member("alice", "reviewer", "").unwrap();
        assert!(!real.is_session_team());

        // …and neither is a session-named team that has a real member.
        let mut named = Team {
            name: "session-x".to_string(),
            ..Default::default()
        };
        named.add_member("bob", "planner", "").unwrap();
        assert!(!named.is_session_team());
    }

    #[test]
    fn test_parse_team_minimal() {
        let json = r#"{"name": "test-team"}"#;
        let team: Team = serde_json::from_str(json).unwrap();
        assert_eq!(team.name, "test-team");
        assert!(team.members.is_empty());
    }

    #[test]
    fn test_team_member_mutations() {
        let mut team = Team {
            name: "squad".to_string(),
            ..Default::default()
        };

        // Empty agent_type/model fall back to general-purpose/inherit.
        team.add_member("alice", "", "").unwrap();
        assert_eq!(team.members[0].agent_type, "general-purpose");
        assert_eq!(team.members[0].model, "");
        assert_eq!(team.members[0].agent_id, "alice@squad");
        assert_eq!(team.members[0].color, "blue");

        // Colors cycle by join order.
        team.add_member("bob", "reviewer", "opus").unwrap();
        assert_eq!(team.members[1].color, "green");
        assert_eq!(team.members[1].agent_type, "reviewer");

        // Duplicates and empty names are rejected.
        assert!(team.add_member("alice", "", "").is_err());
        assert!(team.add_member("  ", "", "").is_err());

        team.set_member_model("bob", "sonnet").unwrap();
        assert_eq!(team.members[1].model, "sonnet");
        assert!(team.set_member_model("ghost", "x").is_err());

        team.remove_member("alice").unwrap();
        assert_eq!(team.members.len(), 1);
        assert!(team.remove_member("alice").is_err());

        team.set_description("  new desc  ");
        assert_eq!(team.description, "new desc");
    }

    #[test]
    fn test_parse_team_with_extra_fields() {
        let json = r#"{"name": "test", "unknownField": 42, "anotherNew": "hi"}"#;
        let team: Team = serde_json::from_str(json).unwrap();
        assert_eq!(team.name, "test");
        assert_eq!(
            team.extra.get("unknownField").unwrap(),
            &serde_json::json!(42)
        );
    }

    #[test]
    fn test_parse_team_empty_json() {
        let json = "{}";
        let team: Team = serde_json::from_str(json).unwrap();
        assert_eq!(team.name, "");
        assert!(team.members.is_empty());
    }

    #[test]
    fn test_parse_member_defaults() {
        let json = "{}";
        let member: Member = serde_json::from_str(json).unwrap();
        assert_eq!(member.name, "");
        assert!(!member.is_active);
    }

    #[test]
    fn test_task_status_cycle() {
        assert_eq!(TaskStatus::Pending.next(), TaskStatus::InProgress);
        assert_eq!(TaskStatus::InProgress.next(), TaskStatus::Completed);
        assert_eq!(TaskStatus::Completed.next(), TaskStatus::Pending);
        assert_eq!(TaskStatus::Blocked.next(), TaskStatus::Pending);
    }

    #[test]
    fn test_parse_task_with_status() {
        let json = r#"{"id": "1", "subject": "Test", "status": "in_progress"}"#;
        let task: Task = serde_json::from_str(json).unwrap();
        assert_eq!(task.status, TaskStatus::InProgress);
    }

    #[test]
    fn test_parse_task_unknown_status() {
        let json = r#"{"id": "1", "status": "something_new"}"#;
        let task: Task = serde_json::from_str(json).unwrap();
        assert_eq!(task.status, TaskStatus::Unknown);
    }

    #[test]
    fn test_parse_inbox_message() {
        let json = r#"{"from": "agent-1", "text": "hello", "read": false}"#;
        let msg: InboxMessage = serde_json::from_str(json).unwrap();
        assert_eq!(msg.from, "agent-1");
        assert!(!msg.read);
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
    fn test_malformed_json_fails() {
        let json = "not json at all";
        assert!(serde_json::from_str::<Team>(json).is_err());
    }

    #[test]
    fn test_parse_full_team() {
        let json = r##"{
            "name": "my-team",
            "description": "A test team",
            "createdAt": "2025-01-15T10:30:00Z",
            "leadAgentId": "agent-lead",
            "leadSessionId": "session-123",
            "members": [
                {
                    "agentId": "agent-1",
                    "name": "researcher",
                    "agentType": "claude",
                    "model": "sonnet",
                    "isActive": true,
                    "color": "#ff0000"
                },
                {
                    "agentId": "agent-2",
                    "name": "coder",
                    "isActive": false
                }
            ]
        }"##;
        let team: Team = serde_json::from_str(json).unwrap();
        assert_eq!(team.name, "my-team");
        assert_eq!(team.members.len(), 2);
        assert!(team.members[0].is_active);
        assert!(!team.members[1].is_active);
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
