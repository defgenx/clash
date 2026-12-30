//! Hermes's session store: its SQLite `state.db`, read-only, one row per
//! conversation (`hermes::conversations` folds a compression chain). Read
//! afresh every refresh: one indexed query, and the store is written by
//! Hermes's gateway, which the watcher does not follow.

use std::path::{Path, PathBuf};

use crate::application::activity::{said_in, Handed};
use crate::application::harness::hermes::{delegated, transcript_lines};
use crate::domain::entities::{AgentKind, ConversationMessage, Session, SessionStatus, Subagent};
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
        let kids = hermes::subagent_counts(&self.home);
        let mut rows: Vec<Session> = hermes::load_conversations(&self.home)
            .iter()
            .map(|c| {
                let subagent_count = c.chain.iter().filter_map(|id| kids.get(id)).sum();
                Session {
                    limit: limits.remove(&c.row_id),
                    has_subagents: subagent_count > 0,
                    subagent_count,
                    ..build_session(&self.home, c)
                }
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
        messages(&self.lines(id, None).unwrap_or_default())
    }

    fn lines(&self, id: &str, agent_id: Option<&str>) -> Option<Vec<serde_json::Value>> {
        let chain = self.conversation_of(id)?.chain;
        let chain = match agent_id {
            None => chain,
            Some(agent) => {
                let kids = hermes::subagent_rows(&self.home, &chain);
                vec![kids.into_iter().find(|k| k.id == agent)?.id]
            }
        };
        Some(transcript_lines(&hermes::message_rows(&self.home, &chain)))
    }

    fn subagents(&self, project: &str, id: &str) -> Vec<Subagent> {
        let Some(c) = self.conversation_of(id) else {
            return Vec::new();
        };
        let kids = hermes::subagent_rows(&self.home, &c.chain);
        if kids.is_empty() {
            return Vec::new();
        }
        let asked = hermes::message_rows(&self.home, &c.chain);
        kids.iter()
            .rev()
            .map(|kid| subagent(kid, delegated(&asked, kid), project, id, &c.cwd))
            .collect()
    }

    fn subagent_conversation(
        &self,
        _project: &str,
        id: &str,
        agent_id: &str,
    ) -> Vec<ConversationMessage> {
        messages(&self.lines(id, Some(agent_id)).unwrap_or_default())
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

/// What was said in a conversation, without its tool calls.
fn messages(lines: &[serde_json::Value]) -> Vec<ConversationMessage> {
    lines
        .iter()
        .filter_map(said_in)
        .map(|said| ConversationMessage {
            role: if said.you { "user" } else { "assistant" }.into(),
            text: said.text,
        })
        .collect()
}

/// A subagent's row, with what `delegate_task` asked of it when its parent's
/// messages say (`asked`).
fn subagent(
    kid: &hermes::SubagentRow,
    asked: Option<(String, Handed)>,
    project: &str,
    session_id: &str,
    cwd: &str,
) -> Subagent {
    let titled = kid.title.trim_start_matches("Subagent: ").to_string();
    let (tool_use_id, summary) = asked.map_or((String::new(), titled), |(step, handed)| {
        (step, handed.what)
    });
    Subagent {
        id: kid.id.clone(),
        parent_session_id: session_id.to_string(),
        project: project.to_string(),
        last_modified: minute_of(kid.started_at),
        summary,
        file_path: cwd.to_string(),
        is_running: !kid.ended,
        status: if kid.ended {
            SessionStatus::Done
        } else {
            SessionStatus::Running
        },
        tool_use_id,
        model: kid.model.clone(),
        ..Subagent::default()
    }
}

/// Unix seconds as the lists show a time.
fn minute_of(at: f64) -> String {
    chrono::DateTime::from_timestamp(at as i64, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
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
    let last_modified = minute_of(c.last_activity);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A conversation, its tool calls and its subagent, from one database.
    #[test]
    fn a_conversation_and_its_subagents_are_read_from_the_database() {
        let dir = tempfile::TempDir::new().unwrap();
        let conn = rusqlite::Connection::open(hermes::state_db(dir.path())).unwrap();
        conn.execute_batch(
            r#"CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT NOT NULL,
             parent_session_id TEXT, end_reason TEXT, title TEXT, cwd TEXT, model TEXT,
             model_config TEXT, started_at REAL NOT NULL, last_activity_at REAL,
             ended_at REAL, message_count INTEGER DEFAULT 0,
             archived INTEGER NOT NULL DEFAULT 0, hidden INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE messages (id INTEGER PRIMARY KEY, session_id TEXT, role TEXT,
             content TEXT, tool_call_id TEXT, tool_name TEXT, tool_calls TEXT,
             finish_reason TEXT, timestamp REAL, active INTEGER DEFAULT 1);
             INSERT INTO sessions (id, source, title, cwd, started_at) VALUES
               ('p', 'cli', 'clash:K', '/p', 1.0);
             INSERT INTO sessions (id, source, parent_session_id, title, model, model_config, started_at, ended_at) VALUES
               ('s', 'subagent', 'p', 'Subagent: Look', 'glm', '{"_subagent_id":"sa-0-x"}', 2.0, 3.0);
             INSERT INTO messages (session_id, role, content, tool_call_id, tool_calls, timestamp) VALUES
               ('p', 'user', 'go', '', '', 1.0),
               ('p', 'assistant', '', '', '[{"id":"c1","function":{"name":"delegate_task","arguments":"{\"goal\":\"Look around\"}"}}]', 2.0),
               ('p', 'tool', '{"subagent_ids":["sa-0-x"]}', 'c1', '', 3.0),
               ('s', 'user', 'Look around', '', '', 2.0),
               ('s', 'assistant', 'Seen', '', '', 3.0);"#,
        )
        .unwrap();
        drop(conn);
        let store = Store::new(dir.path());
        assert_eq!(store.lines("K", None).unwrap().len(), 3);
        assert!(store.lines("nobody", None).is_none());
        let subs = store.subagents("-p", "K");
        assert_eq!(subs.len(), 1);
        assert_eq!(
            (
                subs[0].id.as_str(),
                subs[0].tool_use_id.as_str(),
                subs[0].summary.as_str(),
                subs[0].model.as_str(),
                subs[0].is_running
            ),
            ("s", "c1", "Look around", "glm", false)
        );
        assert_eq!(store.subagent_conversation("-p", "K", "s").len(), 2);
        assert!(store.lines("K", Some("other")).is_none());
        // Its own messages only, without the calls.
        assert_eq!(store.conversation("-p", "K").len(), 1);
    }
}
