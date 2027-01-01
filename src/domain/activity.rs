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

/// A picture in a conversation, by reference: its bytes stay in the
/// transcript and are read on demand (`infrastructure::activity::picture`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Picture {
    /// `<line id>:<n>`: the transcript line holding it, and its place among
    /// that line's pictures (`application::activity::pictures_of`).
    pub id: String,
    pub mime: String,
}

/// One thing it did, in words: `doing` while it is the current step,
/// `done` afterwards, about `what`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub at: i64,
    /// `tool` | `say` | `ask` | `start` | `you`
    pub kind: String,
    pub doing: String,
    pub done: String,
    pub what: String,
    pub detail: String,
    pub failed: bool,
    /// The tool call's id, kept for a conversation only (a subagent's
    /// `.meta.json` names the call that started it).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// What the tool call answered with in pictures (a screenshot, an image
    /// it read), or those sent with a `you` message; a conversation only.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Picture>,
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
    /// The pictures sent with the prompt; a conversation only.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Picture>,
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
    /// What its tool calls show it acted on (`application::keeper_report`);
    /// frontends read the merged [`Outcome`] instead.
    #[serde(skip)]
    pub found: Vec<RunResult>,
}

/// A link a result carries besides its own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub label: String,
    pub url: String,
}

/// One thing a run acted on, and how that went. Every string is plain text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunResult {
    /// `pr` | `issue` | `branch` | `file` | `message` | `session` | `note`
    pub kind: String,
    /// `owner/repo#12`, a branch, a path, a session's name.
    #[serde(rename = "ref")]
    pub reference: String,
    /// `http(s)` only; empty when unknown.
    pub url: String,
    pub title: String,
    /// What was done to it, as a verb taking it as object: `reviewed`,
    /// `commented on`, `started a review of`.
    pub did: String,
    /// `ok` | `attention` | `failed` | `working`
    pub outcome: String,
    pub summary: String,
    /// The session started for it: its name, and its id once clash started
    /// it (only clash's own record of the keeper's starts names an id).
    pub session: String,
    pub session_id: String,
    /// How that session stands, in a line; empty without one.
    pub session_line: String,
    pub links: Vec<Link>,
    /// You marked it handled: it needed you, and no longer does.
    pub settled: bool,
    /// The `outbox/start/<stem>.json` that asked for the session.
    #[serde(skip)]
    pub start: String,
}

/// What one run achieved, as every frontend lists it. Built by
/// `application::keeper_report::outcomes`, never written to disk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub call_id: String,
    /// The run's start; 0 when only its report is left.
    pub started_at: i64,
    /// When it ended, or its last sign of life.
    pub at: i64,
    /// `working` | `finished` | `failed` | `stopped`
    pub status: String,
    /// What woke it, in words.
    pub woke: String,
    /// The report's summary, else its answer's first line or its error.
    pub summary: String,
    pub results: Vec<RunResult>,
    /// The keeper wrote a report for it; otherwise the results are what its
    /// tool calls show.
    pub reported: bool,
    /// The whole run in a line: `reviewed 3 PRs · 1 needs you`.
    pub line: String,
    pub attention: usize,
    pub failed: usize,
    pub working: usize,
}

/// A message you sent that the agent has not read yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Waiting {
    pub at: i64,
    pub text: String,
}

/// A session's conversation, turn by turn, as the Conversation view reads it
/// (`application::activity::Conversation`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transcript {
    /// The newest turns asked for, oldest first.
    pub turns: Vec<Run>,
    /// Every turn of the conversation.
    pub total: usize,
    /// What you sent that waits in the agent's own queue, oldest first.
    pub waiting: Vec<Waiting>,
    /// Its plan as it stands, whichever turn wrote it.
    pub plan: Vec<Todo>,
    /// Changes whenever the transcript does.
    pub stamp: String,
    /// The model the session is on, when known
    /// (`application::activity::Conversation::model`), and its name as the agent shows it.
    pub model: Option<String>,
    pub model_name: Option<String>,
    /// The reasoning effort the transcript last records, when it records one.
    pub effort: Option<String>,
    /// The permission mode it last records, when it records one.
    pub mode: Option<String>,
}

/// One subagent as the Subagents view lists it: what it was asked, how it
/// stands, what it did (`application::activity::agent_summary`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSummary {
    pub id: String,
    pub agent_type: String,
    pub description: String,
    /// The parent's tool call that started it; empty when unknown.
    pub tool_use_id: String,
    pub model: String,
    pub started_at: i64,
    pub ended_at: i64,
    /// `working` | `finished` | `failed` | `stopped`
    pub state: String,
    /// Its first prompt: the task it was given.
    pub task: String,
    /// What it is doing, or how it ended, in a line.
    pub line: String,
    pub tools: usize,
    pub files: usize,
    pub turns: usize,
}
