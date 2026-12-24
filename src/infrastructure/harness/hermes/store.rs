//! Hermes's session store: its SQLite `state.db`, read-only, one row per
//! conversation (`hermes::conversations` folds a compression chain). Read
//! afresh every refresh: one indexed query, and the store is written by
//! Hermes's gateway, which the watcher does not follow.

use std::path::{Path, PathBuf};

use crate::domain::entities::{AgentKind, ConversationMessage, Session, SessionStatus};
use crate::infrastructure::fs::backend::{encode_project_dir, FsBackend};
use crate::infrastructure::harness::SessionStore;
use crate::infrastructure::{hermes, limit_resets};

pub struct Store {
    home: PathBuf,
}

impl Store {
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
        }
    }

    /// The conversation of `id` (a clash id or any Hermes id).
    fn conversation_of(&self, id: &str) -> Option<hermes::Conversation> {
        hermes::find(&hermes::load_conversations(&self.home), id).cloned()
    }
}

impl SessionStore for Store {
    fn kind(&self) -> AgentKind {
        AgentKind::Hermes
    }

    fn sessions(&self) -> Vec<Session> {
        let mut limits = crate::infrastructure::hooks::read_hermes_limits();
        let mut rows: Vec<Session> = hermes::load_conversations(&self.home)
            .iter()
            .map(|c| Session {
                limit: limits.remove(&c.row_id),
                ..build_session(&self.home, c)
            })
            .collect();
        limit_resets::fill(self.kind(), &self.home, &mut rows);
        rows
    }

    fn holds(&self, _project: &str, id: &str) -> bool {
        self.conversation_of(id).is_some()
    }

    fn database_files(&self) -> Vec<PathBuf> {
        hermes::database_files(&self.home).to_vec()
    }

    fn conversation(&self, _project: &str, id: &str) -> Vec<ConversationMessage> {
        let Some(c) = self.conversation_of(id) else {
            return Vec::new();
        };
        hermes::load_messages(&self.home, &c.chain)
            .into_iter()
            .map(|(role, text, _)| ConversationMessage { role, text })
            .collect()
    }

    fn cwd_of(&self, id: &str) -> Option<String> {
        Some(self.conversation_of(id)?.cwd).filter(|c| !c.is_empty())
    }

    /// Hermes's `/model` writes no message: the live row says what it runs on.
    fn live_model(&self, id: &str) -> Option<(String, String)> {
        let (model, provider) = hermes::session_model(&self.home, &self.conversation_of(id)?.tip)?;
        let value = crate::application::harness::hermes::hermes_model_value(&provider, &model);
        Some((value, model))
    }
}

/// One Hermes conversation as a session row. Status is the most idle
/// thing a store can say (`Waiting`); liveness is the pipeline's call.
fn build_session(home: &Path, c: &hermes::Conversation) -> Session {
    let first_prompt = hermes::first_prompt(home, &c.root);
    let summary = match c.title.as_deref() {
        Some(t) => t.to_string(),
        None => first_prompt
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .chars()
            .take(80)
            .collect(),
    };
    let last_modified = chrono::DateTime::from_timestamp(c.last_activity as i64, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    let (worktree, worktree_project) = match FsBackend::detect_worktree(&c.cwd) {
        Some(info) => (Some(info.name), info.parent_project),
        None => (None, None),
    };
    Session {
        id: c.row_id.clone(),
        agent: AgentKind::Hermes,
        project: encode_project_dir(&c.cwd),
        project_path: c.cwd.clone(),
        last_modified,
        summary,
        first_prompt,
        git_branch: FsBackend::detect_git_branch(&c.cwd),
        is_running: true,
        status: SessionStatus::Waiting,
        worktree,
        worktree_project,
        ..Session::default()
    }
}
