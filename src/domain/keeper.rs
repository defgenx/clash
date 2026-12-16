//! Keepers: sessions with a standing charter, woken by a schedule, by one of
//! clash's own signals or by you. The contract is `docs/keepers.md`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// `Keeper::daily_calls` for a keeper whose wakes have no daily limit.
pub const NO_CALL_LIMIT: u32 = u32::MAX;

/// `Keeper::parallel_starts` for a keeper whose started sessions may all
/// work at once.
pub const NO_START_LIMIT: u32 = u32::MAX;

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
    /// How freely it uses its tools (`application::autonomy`): `look` |
    /// `ask` | `edits` | `auto` | `full`; empty = `ask`. Read under its old
    /// name `permission` too.
    #[serde(alias = "permission")]
    pub autonomy: String,
    /// Its clash session id, minted on the first wake.
    pub session_id: String,
    /// Paused fully: no wake fires, polls or records anything; your own
    /// calls still go through. Never set with `holding`
    /// (`application::keeper::Pause`).
    pub paused: bool,
    /// Holding its calls: its wakes still listen, and what they raise waits
    /// until it is resumed or cleared; your own calls still go through.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub holding: bool,
    /// Calls a day; 0 = the `keepers.daily_calls` setting, [`NO_CALL_LIMIT`]
    /// = no limit.
    pub daily_calls: u32,
    /// Calls kept in `calls.json`; 0 = the `keepers.keep_calls` setting.
    #[serde(skip_serializing_if = "is_zero")]
    pub keep_calls: u32,
    pub wakes: Vec<Wake>,
    /// Where replies to calls nothing outside asked go: empty = nowhere,
    /// `slack:<channel id>` = that Slack channel, `slack:@me` = a direct
    /// message to you, `slack:@owner` = one to the person the call is about,
    /// `chat` = the chat webhook.
    pub report: String,
    /// The skill a call from you or a session runs (`name` or
    /// `plugin:name`); a wake names its own. Empty = none.
    pub skill: String,
    /// May propose workflow items (`outbox/items/*.json`): clash files them
    /// as drafts, which start nothing until you do.
    pub propose: bool,
    /// One line saying what it is for, shown to sessions that may call it;
    /// empty = the charter's first line of prose.
    pub about: String,
    /// How it does its job: steps in markdown, written into its charter
    /// (`docs/keepers.md` → *The charter*). Empty = its wakes' prompts say it all.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub job: String,
    /// Standing rules, one line each, written into its charter
    /// (`docs/keepers.md` → *Standing rules*): yours, or ones it proposed
    /// and you accepted.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
    /// Who may call it with `clash keeper call`, besides you and its own
    /// wakes: `sessions` (any clash session), `workflow` (workflow sessions),
    /// `keepers` (other keepers). Empty = nobody.
    pub accepts: Vec<String>,
    /// Which sessions it may type into (`outbox/tell/*.json`): empty =
    /// none, `callers` = sessions that called it in the last day, `any` =
    /// any session that is not a keeper.
    pub tell: String,
    /// May start sessions (`outbox/start/*.json`), at most `parallel_starts`
    /// of them working at once.
    pub may_start: bool,
    /// 0 = 3, [`NO_START_LIMIT`] = no limit.
    pub parallel_starts: u32,
    /// The team preset its started sessions run as; empty = one session each.
    /// Read only while teams are on (`docs/keepers.md` → *Teams*).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub start_team: String,
    /// May post pull-request reviews — line comments and a verdict, approve
    /// or request changes — itself and from the sessions it starts.
    /// `docs/keepers.md` → *Reviews*.
    pub may_review: bool,
    /// May delete what its steps name to free disk space: build output,
    /// caches, unused worktrees and Docker leftovers. `docs/keepers.md` →
    /// *Freeing disk space*.
    #[serde(skip_serializing_if = "is_false")]
    pub may_clean: bool,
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
    /// The skill its calls run, with `prompt` as the request; empty = none.
    pub skill: String,
    pub enabled: bool,
}

impl Default for Wake {
    fn default() -> Self {
        Self {
            id: String::new(),
            on: WakeOn::Unknown,
            prompt: String::new(),
            skill: String::new(),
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
    /// When clash sees `signal`, on any project or only `project`, or only
    /// on workflow item `item` (`<project>/<slug>`).
    Signal {
        signal: SignalKind,
        #[serde(default)]
        project: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        item: String,
    },
    /// A signed `POST` to `/api/keepers/<id>/hook` on the remote server.
    Webhook,
    /// A comment saying `/keeper <id>` on an issue or PR of `repos`
    /// (`owner/repo`), by one of `from` (GitHub logins; empty = you).
    /// Polled every `every` minutes (0 reads as 5), like the two below.
    Github {
        #[serde(default)]
        repos: Vec<String>,
        #[serde(default)]
        from: Vec<String>,
        #[serde(default)]
        every: u32,
    },
    /// A new or updated thread in the gh user's GitHub notifications, for
    /// one of `reasons` (`review_requested`, `mention`…; empty = any) in one
    /// of `repos` (`owner/repo`; empty = any). Read only: nothing is marked read.
    GithubNotifications {
        #[serde(default)]
        reasons: Vec<String>,
        #[serde(default)]
        repos: Vec<String>,
        #[serde(default)]
        every: u32,
    },
    /// A `tracker` (`linear` | `jira`) issue newly carrying `label`.
    Tracker {
        #[serde(default)]
        tracker: String,
        #[serde(default)]
        label: String,
        #[serde(default)]
        every: u32,
    },
    /// Every `every` minutes the keeper checks Slack itself, with its own
    /// Slack tools, for messages addressed to it in `channels` (empty =
    /// mentions anywhere), answering only `from` (empty = anyone). clash
    /// reads no Slack: `from` lives in the prompt and is not enforced.
    /// `apps` (`github` | `linear` | `jira`): it also reads what those Slack
    /// apps sent the signed-in account, as notifications it never answers.
    Slack {
        #[serde(default)]
        channels: Vec<String>,
        #[serde(default)]
        from: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        apps: Vec<String>,
        /// Minutes; 0 reads as 30.
        #[serde(default)]
        every: u32,
    },
    /// A Claude Code hook event in any session but a keeper's: `event` is
    /// `stop` | `tool-failed` | `permission` | `session-end` |
    /// `session-start`, `cwd` a path prefix (empty = anywhere), `tool` the
    /// failed tool's name (`tool-failed` only; empty = any).
    Hook {
        #[serde(default)]
        event: String,
        #[serde(default)]
        cwd: String,
        #[serde(default)]
        tool: String,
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
    /// `schedule` | `signal` | `you` | `webhook` | `github` | `linear` |
    /// `jira` | `slack`.
    pub source: String,
    /// Who asked, for a call from outside (a login, a Slack user id).
    pub from: String,
    /// Where its reply goes, in words (`owner/repo#12`, `Slack #ops`); empty
    /// = nowhere. The route itself is clash-only (`KeeperPrivate::routes`).
    pub reply_to: String,
    /// The reply's fate: empty, `posted`, or why it was not.
    pub replied: String,
    pub replied_at: i64,
    /// What woke it, in a line (`daily 09:30`, `CI failing on Auth refactor`).
    pub reason: String,
    /// What it is asked.
    pub text: String,
    pub state: CallState,
    /// Why it was skipped or missed, or why delivery failed.
    pub note: String,
    /// When it reached the keeper's terminal, epoch millis.
    pub sent_at: i64,
    /// How many keepers this request already passed through (a call from a
    /// keeper answering a call is one more); refused at `MAX_HOPS`.
    pub hops: u32,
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

/// Where clash posts a call's reply. Kept out of the keeper's own folder
/// (which its agent can write), so a keeper cannot redirect it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Route {
    /// `api` = `repos/<o>/<r>/issues/<n>/comments` or
    /// `repos/<o>/<r>/pulls/<n>/comments/<id>/replies`.
    Github {
        api: String,
    },
    Linear {
        key: String,
    },
    Jira {
        key: String,
    },
    Slack {
        channel: String,
        #[serde(default)]
        thread: String,
    },
    /// The clash session that called it (`clash keeper call`): the reply is
    /// queued into that session as a follow-up.
    Session {
        sid: String,
        #[serde(default)]
        name: String,
    },
}

/// `<clash data>/keepers-private/<id>.json` (0600): what the keeper's agent
/// must neither read nor write.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct KeeperPrivate {
    /// HMAC key of its webhook; empty until one is made.
    pub hook_secret: String,
    /// Call id → where its reply goes.
    pub routes: BTreeMap<String, Route>,
    /// Per poll (`<wake>:<repo>` …): what was already seen, so a restart
    /// raises nothing twice and a first poll raises nothing old.
    pub seen: BTreeMap<String, Vec<String>>,
    /// Per poll: when it last ran, epoch millis (absent = never: the first
    /// poll only records what is there).
    pub polled: BTreeMap<String, i64>,
    /// When each workflow item it proposed was filed, epoch millis.
    pub proposed: Vec<i64>,
    /// Webhook deliveries already accepted (replays are refused).
    pub deliveries: Vec<String>,
    /// Sessions it started, newest last, at most `keeper_bus::MAX_STARTED`.
    pub started: Vec<StartedSession>,
    /// When it typed into another session, epoch millis.
    pub tells: Vec<i64>,
    /// Results you marked handled (`keeper_report::settle_key`), newest
    /// last, at most `keeper_report::MAX_SETTLED`.
    pub settled: Vec<String>,
    /// Standing rules it proposed (`clash keeper rule`), waiting for your
    /// answer, oldest first, at most `keeper::MAX_RULE_PROPOSALS`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rule_proposals: Vec<RuleProposal>,
}

/// A standing rule a keeper proposed for its own charter.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RuleProposal {
    pub id: String,
    pub text: String,
    /// Why it proposes it, in its words; may be empty.
    pub why: String,
    /// Epoch millis.
    pub at: i64,
}

/// A session a keeper started (`outbox/start/*.json`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StartedSession {
    pub sid: String,
    pub name: String,
    pub at: i64,
    /// The call whose run asked for it; empty when unknown (the frontend
    /// then matches the run's `started` names).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub call: String,
}

/// `state.json` — clash-only bookkeeping per keeper.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct KeeperState {
    /// Per wake id: when it last fired (or was first seen), epoch millis.
    pub last_fired: BTreeMap<String, i64>,
    /// Per wake id: the schedule `last_fired` counts for; a changed one
    /// starts counting again.
    pub schedule: BTreeMap<String, String>,
}

/// One keeper as a frontend lists it: the keeper, its folder, its latest
/// calls and when its wakes fire next. A runtime view, never written.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeeperView {
    pub keeper: Keeper,
    /// What it is for: its `about`, else its charter's first line.
    pub about: String,
    pub home: String,
    /// Newest first: the latest 40, or the page asked for.
    pub calls: Vec<Call>,
    /// Every call it keeps, for paging past `calls`.
    pub calls_total: usize,
    /// Every call still waiting for delivery, whether `calls` holds it or not.
    pub calls_waiting: usize,
    /// Every call it skipped (paused before, cancelled, over the day's
    /// limit, refused): what a clear removes from its feed.
    pub calls_skipped: usize,
    pub calls_today: usize,
    /// `HH:MM` per scheduled wake id, local time.
    pub next: BTreeMap<String, String>,
    /// Epoch ms per scheduled wake id: when it fires next.
    pub next_at: BTreeMap<String, i64>,
    /// Epoch ms per wake id: when it last fired (or was first seen).
    pub last_fired: BTreeMap<String, i64>,
    pub wakes: Vec<String>,
    /// Sessions it started, newest first.
    pub started: Vec<StartedSession>,
    /// Started sessions holding a slot now (`keeper_bus::busy_starts`).
    pub starts_running: usize,
    /// Start requests waiting in its outbox for a free slot.
    pub starts_waiting: usize,
    pub tells_today: usize,
    /// What its latest prompts led to, oldest first, each with the call that
    /// started it (`application::activity`).
    pub runs: Vec<crate::domain::activity::Run>,
    /// What those runs achieved, newest first
    /// (`application::keeper_report`).
    pub outcomes: Vec<crate::domain::activity::Outcome>,
    /// Standing rules it proposed, waiting for your answer, oldest first.
    pub rule_proposals: Vec<RuleProposal>,
    /// Its notebook's size, against `keeper::NOTEBOOK_BUDGET`.
    pub notebook_bytes: u64,
    /// How many marks its ledger holds.
    pub marks: usize,
}
