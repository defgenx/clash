//! A clash-registered session: one entry of `sessions.json`.

use serde::{Deserialize, Serialize};

use crate::domain::entities::AgentKind;

/// A clash-managed session entry in the registry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClashSession {
    pub session_id: String,
    pub name: String,
    pub cwd: String,
    /// The Claude Code session ID currently linked to this entry.
    /// Updated on `/clear` when Claude creates a new session.
    pub claude_session_id: String,
    #[serde(default)]
    pub created_at: String,
    /// The original branch a worktree session was created from.
    #[serde(default)]
    pub source_branch: Option<String>,
    /// Prior Claude session IDs this entry was keyed by before a `/clear`
    /// re-keyed it (oldest first). The hook appends the old key here so a
    /// stale id persisted elsewhere (e.g. a GUI workspace pane) can be
    /// resolved forward to the current `claude_session_id` — see
    /// `application::registry::resolve_resume_id`. Kept out of display lookups (`application::registry::find_entry`) so
    /// the pre-`/clear` transcript stays hidden.
    #[serde(default)]
    pub previous_ids: Vec<String>,
    /// Which agent CLI the session runs; absent in entries older clash wrote,
    /// which were all Claude Code.
    #[serde(default)]
    pub agent: AgentKind,
    /// Launched by a workflow (an executor, reviewer or explainer round), so
    /// every relaunch re-applies the workflow models — `claude --resume` /
    /// `omp --resume` keep none of the original command line.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub workflow: bool,
    /// `<project>/<slug>` of the workflow item that launched it, so the GUI
    /// can keep every round's session with the item's tab across workspaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_item: Option<String>,
    /// A sized review round's lead / subagent models where they differ from
    /// the workflow pins, so every relaunch keeps the launch's choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_model: Option<String>,
    /// Id of the keeper this session is, so every relaunch re-applies the
    /// keeper's launch flags (`docs/keepers.md`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keeper: Option<String>,
    /// `keeper:<id>` when a keeper started it (`outbox/start/*.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<String>,
    /// Id of the team preset this session leads, so every relaunch re-applies
    /// the lead's env and flags (`docs/teams.md`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// Name of the session preset it was started from, so dropping it runs
    /// that preset's teardown scripts (`docs/sessions.md`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
}
