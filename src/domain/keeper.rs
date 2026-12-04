//! Keepers: sessions with a standing charter, woken by a schedule, by one of
//! clash's own signals or by you. The contract is `docs/keepers.md`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// `keeper.json` — who a keeper is and what wakes it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Keeper {
    /// The folder name under `keepers/`; never changes.
    pub id: String,
    pub name: String,
    /// `claude` | `omp` | `hermes`; empty = `claude`.
    pub agent: String,
    /// Where it works.
    pub cwd: String,
    /// Empty = the agent's own default.
    pub model: String,
    /// `ask` | `edits` | `plan`; empty = `ask`.
    pub permission: String,
    /// Its clash session id, minted on the first wake.
    pub session_id: String,
    pub paused: bool,
    /// Calls a day; 0 = the `keepers.daily_calls` setting.
    pub daily_calls: u32,
    pub wakes: Vec<Wake>,
    /// Epoch millis.
    pub created_at: i64,
}

/// One thing that wakes a keeper, and what it is asked when it does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Wake {
    pub id: String,
    pub on: WakeOn,
    pub prompt: String,
    pub enabled: bool,
}

impl Default for Wake {
    fn default() -> Self {
        Self {
            id: String::new(),
            on: WakeOn::Unknown,
            prompt: String::new(),
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum WakeOn {
    /// Every `minutes`, counted from the last call.
    Every { minutes: u32 },
    /// At `at` (`HH:MM`, local time) on `days` (`mon`…`sun`; empty = every day).
    Daily {
        at: String,
        #[serde(default)]
        days: Vec<String>,
    },
    /// When clash sees `signal`, on any project or only `project`.
    Signal {
        signal: SignalKind,
        #[serde(default)]
        project: String,
    },
    /// A kind a newer clash wrote; never fires.
    #[serde(other)]
    Unknown,
}

/// The clash events a keeper can wake on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignalKind {
    /// An agent handed a workflow item back for a decision.
    Handback,
    /// A workflow PR's checks started failing.
    CiFailing,
    /// A workflow PR gained unanswered review threads.
    NewThreads,
    /// A workflow item gained open decisions.
    NewDecisions,
    /// A session (not a keeper) errored.
    SessionErrored,
    #[serde(other)]
    Unknown,
}

impl SignalKind {
    pub const ALL: [SignalKind; 5] = [
        SignalKind::Handback,
        SignalKind::CiFailing,
        SignalKind::NewThreads,
        SignalKind::NewDecisions,
        SignalKind::SessionErrored,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SignalKind::Handback => "handback",
            SignalKind::CiFailing => "ci-failing",
            SignalKind::NewThreads => "new-threads",
            SignalKind::NewDecisions => "new-decisions",
            SignalKind::SessionErrored => "session-errored",
            SignalKind::Unknown => "unknown",
        }
    }
}

/// One entry of `calls.json`: something that woke the keeper.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Call {
    pub id: String,
    /// When it was raised, epoch millis.
    pub at: i64,
    /// The wake that raised it; empty for a call you made.
    pub wake: String,
    /// `schedule` | `signal` | `you`.
    pub source: String,
    /// What woke it, in a line (`daily 09:30`, `CI failing on Auth refactor`).
    pub reason: String,
    /// What it is asked.
    pub text: String,
    pub state: CallState,
    /// Why it was skipped or missed, or why delivery failed.
    pub note: String,
    /// When it reached the keeper's terminal, epoch millis.
    pub sent_at: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CallState {
    /// Waiting for the keeper to be at its prompt.
    #[default]
    Pending,
    /// Typed into its terminal.
    Sent,
    /// Not delivered: paused, or the day's calls were used up.
    Skipped,
    /// A scheduled time that passed while clash was not running.
    Missed,
}

/// `state.json` — clash-only bookkeeping per keeper.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct KeeperState {
    /// Per wake id: when it last fired (or was first seen), epoch millis.
    pub last_fired: BTreeMap<String, i64>,
}
