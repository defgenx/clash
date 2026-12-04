//! What a session did, prompt by prompt, read back from its transcript: a
//! keeper's runs. Built by `application::activity`, never written to disk.
//! Contract: `docs/keepers.md` → *Following a keeper*.

use serde::Serialize;

/// How a run stands, as its transcript tells it. A `Working` run whose
/// session is gone has stopped; only the caller knows that
/// (`application::activity::run_status`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunEnd {
    #[default]
    Working,
    /// It answered and handed back.
    Finished,
    /// The agent could not go on (a usage limit, an API error).
    Failed,
    /// You interrupted it.
    Stopped,
}

/// One thing it did, in words: `doing` while it is the current step,
/// `done` afterwards, about `what`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub at: i64,
    /// `tool` | `say` | `ask` | `start`
    pub kind: String,
    pub doing: String,
    pub done: String,
    pub what: String,
    pub detail: String,
    pub failed: bool,
}

/// An entry of the plan it keeps (TodoWrite, or the Task tools).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Todo {
    pub text: String,
    /// `pending` | `in-progress` | `done`
    pub state: String,
}

/// Everything that followed one prompt, until the next.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    /// The call that started it; empty for a prompt typed in its terminal.
    pub call_id: String,
    pub started_at: i64,
    /// Its last line's time.
    pub ended_at: i64,
    pub prompt: String,
    /// The latest steps, oldest first; `skipped` older ones were dropped.
    pub steps: Vec<Step>,
    pub skipped: usize,
    pub end: RunEnd,
    pub error: String,
    /// Its last words, the answer when it finished.
    pub answer: String,
    pub todos: Vec<Todo>,
    /// Files it wrote or edited, relative to its folder when inside it.
    pub files: Vec<String>,
    /// Sessions it asked clash to start (their names).
    pub started: Vec<String>,
    pub tools: usize,
}
