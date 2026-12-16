//! Usage statistics, pure: what your sessions spent — tokens, an estimated
//! cost, working time — by agent CLI, provider, billing, model, project and
//! kind of work, with per-session figures. Each agent CLI fills a
//! [`SessionUsage`] its own way (`Harness::usage_reader`, `Runtime::usage`);
//! [`build_report`] turns them into the [`UsageReport`] the Insights page
//! and `clash insights usage` show. IO: `infrastructure::usage`.
//! Contract: `docs/insights.md` → *Usage*.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Datelike, NaiveDateTime, Timelike};
use serde::Serialize;

use crate::domain::entities::AgentKind;
use crate::domain::registry::ClashSession;

/// Two transcript lines further apart than this are a pause, not work.
pub const IDLE_GAP_MS: i64 = 5 * 60_000;
const HOUR_MS: i64 = 3_600_000;
/// The longest window a report covers.
pub const MAX_DAYS: u32 = 90;

const MAX_PROJECTS: usize = 15;
const MAX_MODELS: usize = 15;
const MAX_TOOLS: usize = 15;
const MAX_JOBS: usize = 12;
const MAX_ITEMS: usize = 15;
const MAX_WORKSPACES: usize = 15;
const MAX_TOP: usize = 10;
const MAX_CHEAPEST: usize = 3;
const MAX_LONGEST: usize = 5;

/// Who pays for a call.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Billing {
    /// A plan with usage included (a login).
    Subscription,
    /// Metered: an API key, a cloud account.
    Api,
    /// The agent CLI did not record it.
    #[default]
    Unknown,
}

impl Billing {
    pub fn label(self) -> &'static str {
        match self {
            Billing::Subscription => "Subscription",
            Billing::Api => "API (metered)",
            Billing::Unknown => "Not recorded",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Tokens {
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
    fn add(&mut self, o: &Tokens) {
        self.input += o.input;
        self.output += o.output;
        self.cache_read += o.cache_read;
        self.cache_write += o.cache_write;
    }
}

/// A model's list price, in dollars per million tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
}

impl Price {
    /// What `t` costs; `write_1h` of its cache writes were kept an hour
    /// (2× input), the rest five minutes (1.25×).
    pub fn cost(&self, t: &Tokens, write_1h: u64) -> f64 {
        let long = write_1h.min(t.cache_write);
        let short = t.cache_write - long;
        (t.input as f64 * self.input
            + t.output as f64 * self.output
            + t.cache_read as f64 * self.cache_read
            + short as f64 * self.input * 1.25
            + long as f64 * self.input * 2.0)
            / 1e6
    }
}

/// What a session's calls have in common.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub model: String,
    pub provider: String,
    pub billing: Billing,
}

/// One answer from a model.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    /// The same answer copied into another transcript has the same key
    /// (a resumed or forked conversation); 0: never copied.
    pub key: u64,
    pub at: i64,
    /// Index into the session's `routes`.
    pub route: usize,
    /// A subagent's.
    pub sub: bool,
    pub tokens: Tokens,
    /// Dollars; `None` where nothing prices the model.
    pub cost: Option<f64>,
}

/// One session's usage, as its agent CLI recorded it.
#[derive(Debug, Default, Clone)]
pub struct SessionUsage {
    pub agent: AgentKind,
    pub id: String,
    pub cwd: String,
    /// The agent CLI's own title for it, when it has one.
    pub title: String,
    /// Lines older than this are not read.
    pub since: i64,
    /// A subagent's transcript is being read into it.
    pub sub: bool,
    pub prompts: u32,
    pub tools: HashMap<String, u32>,
    pub routes: Vec<Route>,
    pub calls: Vec<Call>,
    /// Working time per epoch hour, in milliseconds.
    pub active: BTreeMap<i64, i64>,
    pub first: i64,
    pub last: i64,
    /// The provider and billing the lines read so far route calls to.
    pub provider: String,
    pub billing: Billing,
    /// Reading state: the previous line's time, the answers counted.
    pub(crate) prev_at: i64,
    pub(crate) seen: HashSet<u64>,
}

impl SessionUsage {
    /// A line written at `at`: `false` when it is older than the window.
    /// Counts the time since the previous line as work, unless it paused.
    pub fn tick(&mut self, at: i64) -> bool {
        if at < self.since {
            return false;
        }
        if self.first == 0 || at < self.first {
            self.first = at;
        }
        self.last = self.last.max(at);
        let gap = at - self.prev_at;
        if self.prev_at > 0 && gap > 0 && gap <= IDLE_GAP_MS {
            *self.active.entry(at / HOUR_MS).or_default() += gap;
        }
        self.prev_at = self.prev_at.max(at);
        true
    }

    /// One answer of `model`, on the current provider and billing. A key
    /// already counted in this session is the same answer written again.
    pub fn call(&mut self, key: u64, at: i64, model: &str, tokens: Tokens, cost: Option<f64>) {
        if tokens.total() == 0 || (key != 0 && !self.seen.insert(key)) {
            return;
        }
        let route = self.route(model);
        self.calls.push(Call {
            key,
            at,
            route,
            sub: self.sub,
            tokens,
            cost,
        });
    }

    fn route(&mut self, model: &str) -> usize {
        let found = self.routes.iter().position(|r| {
            r.model == model && r.provider == self.provider && r.billing == self.billing
        });
        found.unwrap_or_else(|| {
            self.routes.push(Route {
                model: model.to_string(),
                provider: self.provider.clone(),
                billing: self.billing,
            });
            self.routes.len() - 1
        })
    }

    pub fn tool(&mut self, name: &str) {
        if !name.is_empty() {
            *self.tools.entry(tool_label(name)).or_default() += 1;
        }
    }

    /// Start reading another file into this session: `sub` for a subagent's.
    pub fn next_file(&mut self, sub: bool) {
        self.sub = sub;
        self.prev_at = 0;
    }

    /// Rewrite every route's provider as `of` names it, with the billing
    /// `of` gives where the transcript recorded none.
    pub fn reroute(&mut self, of: &dyn Fn(&str) -> (String, Billing)) {
        for r in &mut self.routes {
            let (provider, billing) = of(&r.provider);
            r.provider = provider;
            if r.billing == Billing::Unknown {
                r.billing = billing;
            }
        }
    }

    fn active_ms(&self) -> i64 {
        self.active.values().map(|ms| (*ms).min(HOUR_MS)).sum()
    }
}

/// A tool as the report names it: an MCP server's tools are one entry.
fn tool_label(name: &str) -> String {
    match name.strip_prefix("mcp__") {
        Some(rest) => format!("MCP · {}", rest.split("__").next().unwrap_or(rest)),
        // OMP names its tools in lower case: `bash` is the same tool as `Bash`.
        None => match name.chars().next() {
            Some(c) if c.is_ascii_lowercase() => {
                format!("{}{}", c.to_ascii_uppercase(), &name[1..])
            }
            _ => name.to_string(),
        },
    }
}

/// A dedupe key for a message id: FNV-1a, never 0.
pub fn call_key(id: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in id.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    h.max(1)
}

// ── Whose work a session is ──────────────────────────────────────────

/// Who started a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Origin {
    You,
    Workflow,
    Keeper,
    KeeperStarted,
    Team,
    Insights,
    Outside,
}

impl Origin {
    fn key(self) -> &'static str {
        match self {
            Origin::You => "you",
            Origin::Workflow => "workflow",
            Origin::Keeper => "keeper",
            Origin::KeeperStarted => "keeper-started",
            Origin::Team => "team",
            Origin::Insights => "insights",
            Origin::Outside => "outside",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Origin::You => "Sessions you started",
            Origin::Workflow => "Workflow rounds",
            Origin::Keeper => "Keepers",
            Origin::KeeperStarted => "Started by keepers",
            Origin::Team => "Teams",
            Origin::Insights => "Insights analyses",
            Origin::Outside => "Outside clash",
        }
    }
}

/// What clash's registry says of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub name: String,
    pub origin: Origin,
    /// A workflow round's job (`implement`, `plan review`); empty otherwise.
    pub job: String,
    /// A workflow round's item, by title (`item_of`); empty otherwise.
    pub item: String,
    /// The GUI workspace that owns the session; empty when none does.
    pub workspace: String,
}

/// The item a workflow session works for: the title its name starts with
/// (`Auth refactor · plan review r2` → `Auth refactor`), which a session the
/// registry forgot still carries; a bare job name falls back to the item's slug.
pub fn item_of(name: &str, item: Option<&str>) -> String {
    match name.rsplit_once(" · ") {
        Some((title, _)) if !title.trim().is_empty() => title.trim().to_string(),
        _ => item
            .map(|key| key.rsplit('/').next().unwrap_or(key).to_string())
            .unwrap_or_default(),
    }
}

/// Session id → workspace name, from the GUI's saved state (`workspaces:
/// [{ name, sessions }]`). An unnamed workspace is numbered.
pub fn workspaces(gui_state: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(v) = serde_json::from_str::<serde_json::Value>(gui_state) else {
        return out;
    };
    let list = v.get("workspaces").and_then(|w| w.as_array());
    for (i, w) in list.into_iter().flatten().enumerate() {
        let name = w.get("name").and_then(|n| n.as_str()).unwrap_or("").trim();
        let name = if name.is_empty() {
            format!("Workspace {}", i + 1)
        } else {
            name.to_string()
        };
        let ids = w.get("sessions").and_then(|s| s.as_array());
        for id in ids.into_iter().flatten().filter_map(|id| id.as_str()) {
            out.entry(id.to_string()).or_insert_with(|| name.clone());
        }
    }
    out
}

pub fn known(entry: &ClashSession) -> Known {
    let by = entry.started_by.as_deref().unwrap_or_default();
    let origin = if entry.keeper.is_some() {
        Origin::Keeper
    } else if by == crate::application::insights::STARTED_BY {
        Origin::Insights
    } else if by.starts_with("keeper:") {
        Origin::KeeperStarted
    } else if by.starts_with("team:") || entry.team.is_some() {
        Origin::Team
    } else if entry.workflow {
        Origin::Workflow
    } else {
        Origin::You
    };
    Known {
        name: entry.name.clone(),
        origin,
        job: if origin == Origin::Workflow {
            workflow_job(&entry.name)
        } else {
            String::new()
        },
        item: if origin == Origin::Workflow {
            item_of(&entry.name, entry.workflow_item.as_deref())
        } else {
            String::new()
        },
        workspace: String::new(),
    }
}

/// Jobs a workflow session's name can end with (`workflow_session_name`).
const WORKFLOW_JOBS: [&str; 17] = [
    "plan",
    "revise",
    "implement",
    "pr",
    "discuss",
    "plan review",
    "code review",
    "plan vs changes",
    "PR verdict",
    "self-review",
    "explain",
    "explain plan",
    "explain changes",
    "explain part",
    "blueprint",
    "structure",
    "answer PR comments",
];

/// A past session clash no longer registers, read from the name it saved.
/// The name says less than the registry: keepers and teams read as yours.
pub fn known_by_name(name: &str) -> Known {
    let name = name.trim();
    let (head, tail) = name.rsplit_once(" · ").unwrap_or(("", name));
    let job = workflow_job(tail);
    let job = job
        .trim_end_matches(|c: char| c.is_ascii_digit() || c == '-')
        .trim_end();
    let job = WORKFLOW_JOBS
        .iter()
        .find(|j| **j == job)
        .or_else(|| {
            WORKFLOW_JOBS
                .iter()
                .find(|j| job.starts_with(&format!("{j} ")) && !head.is_empty())
        })
        .copied()
        .or_else(|| (job.starts_with("share to ") && !head.is_empty()).then_some("share"));
    let origin = match job {
        Some(_) => Origin::Workflow,
        _ if head == "Insights" || name == "Insights" => Origin::Insights,
        _ => Origin::You,
    };
    Known {
        name: name.to_string(),
        origin,
        job: match origin {
            Origin::Workflow => job.unwrap_or_default().to_string(),
            _ => String::new(),
        },
        item: match origin {
            Origin::Workflow => head.trim().to_string(),
            _ => String::new(),
        },
        workspace: String::new(),
    }
}

/// The job in a workflow session's name (`Auth refactor · plan review r2` →
/// `plan review`); a bare name is the job.
pub fn workflow_job(name: &str) -> String {
    let job = name.rsplit(" · ").next().unwrap_or(name).trim();
    let mut words: Vec<&str> = job.split_whitespace().collect();
    if words.last().is_some_and(|w| {
        w.strip_prefix('r')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    }) {
        words.pop();
    }
    words.join(" ")
}

// ── The report ───────────────────────────────────────────────────────

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageReport {
    pub window: Window,
    pub totals: Totals,
    /// Over the sessions with at least one call.
    pub per_session: PerSession,
    pub by_agent: Vec<Row>,
    pub by_provider: Vec<Row>,
    pub by_billing: Vec<Row>,
    pub by_model: Vec<Row>,
    pub by_project: Vec<Row>,
    pub by_kind: Vec<Row>,
    /// Workflow rounds by job.
    pub by_job: Vec<Row>,
    /// Workflow rounds by the item they worked for: what a feature cost.
    pub by_item: Vec<Row>,
    /// By GUI workspace; empty when no counted session is in one.
    pub by_workspace: Vec<Row>,
    pub tools: Vec<ToolCount>,
    /// One entry per local day of the window, oldest first.
    pub days: Vec<Day>,
    /// By local hour of day (24) and weekday (7, Monday first).
    pub hours: Vec<Slot>,
    pub weekdays: Vec<Slot>,
    pub costliest: Vec<SessionRow>,
    pub cheapest: Vec<SessionRow>,
    pub longest: Vec<SessionRow>,
    /// Models nothing prices: their tokens are counted, their cost is not.
    pub unpriced: Vec<Unpriced>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Window {
    pub from: String,
    pub to: String,
    pub days: u32,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub sessions: usize,
    pub prompts: u64,
    pub requests: u64,
    pub active_days: usize,
    pub active_ms: i64,
    pub tokens: Tokens,
    /// Dollars at list prices, whoever pays.
    pub cost: f64,
    /// Of `cost`, what subagents spent.
    pub subagent_cost: f64,
    /// Of what was sent, the share read from cache (0–1).
    pub cache_hit: f64,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerSession {
    pub cost: Dist,
    pub tokens: Dist,
    pub active_ms: Dist,
    pub prompts: Dist,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize)]
pub struct Dist {
    pub min: f64,
    pub median: f64,
    pub avg: f64,
    pub p90: f64,
    pub max: f64,
}

/// The spread of `values`; zeros for none.
pub fn dist(values: &[f64]) -> Dist {
    if values.is_empty() {
        return Dist::default();
    }
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let at = |q: f64| {
        let pos = q * (v.len() - 1) as f64;
        let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
        v[lo] + (v[hi] - v[lo]) * (pos - lo as f64)
    };
    Dist {
        min: v[0],
        median: at(0.5),
        avg: v.iter().sum::<f64>() / v.len() as f64,
        p90: at(0.9),
        max: v[v.len() - 1],
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub key: String,
    pub label: String,
    pub sessions: usize,
    pub requests: u64,
    pub tokens: u64,
    pub cost: f64,
    /// 0 where time is not the row's to count (a model, a provider).
    pub active_ms: i64,
    /// Its part of the total cost (0–1); of the tokens when nothing is priced.
    pub share: f64,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct ToolCount {
    pub name: String,
    pub count: u64,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Day {
    pub date: String,
    pub sessions: usize,
    pub tokens: u64,
    pub cost: f64,
    pub active_ms: i64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Slot {
    pub cost: f64,
    pub active_ms: i64,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRow {
    pub id: String,
    pub agent: String,
    pub name: String,
    pub project: String,
    pub kind: String,
    /// The model most of its cost went to.
    pub model: String,
    pub prompts: u32,
    pub requests: u64,
    pub tokens: u64,
    pub cost: f64,
    pub active_ms: i64,
    pub first: i64,
    pub last: i64,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Unpriced {
    pub model: String,
    pub tokens: u64,
}

/// What a report is built from.
pub struct Sources<'a> {
    pub sessions: Vec<SessionUsage>,
    /// Registry facts by session id (every id a session went by).
    pub known: &'a HashMap<String, Known>,
    /// Working-directory prefixes never counted (`insights.exclude`).
    pub exclude: &'a [String],
    pub from_ms: i64,
    pub to_ms: i64,
    pub days: u32,
    pub home: &'a str,
    /// Epoch millis → local time.
    pub local: &'a dyn Fn(i64) -> NaiveDateTime,
    /// An agent CLI's display name.
    pub agent_label: &'a dyn Fn(AgentKind) -> &'static str,
}

#[derive(Default)]
struct Agg {
    label: String,
    sessions: HashSet<usize>,
    requests: u64,
    tokens: u64,
    cost: f64,
    active_ms: i64,
}

#[derive(Default)]
struct Table(HashMap<String, Agg>);

impl Table {
    fn entry(&mut self, key: &str, label: &str) -> &mut Agg {
        let a = self.0.entry(key.to_string()).or_default();
        if a.label.is_empty() {
            a.label = label.to_string();
        }
        a
    }
    fn call(&mut self, key: &str, label: &str, session: usize, c: &Call) {
        let a = self.entry(key, label);
        a.sessions.insert(session);
        a.requests += 1;
        a.tokens += c.tokens.total();
        a.cost += c.cost.unwrap_or(0.0);
    }
    /// Costliest first; `cap` rows, the rest folded into one.
    fn rows(self, totals: &Totals, cap: usize) -> Vec<Row> {
        let all_tokens = totals.tokens.total();
        let mut rows: Vec<Row> = self
            .0
            .into_iter()
            .map(|(key, a)| Row {
                key,
                label: a.label,
                sessions: a.sessions.len(),
                requests: a.requests,
                tokens: a.tokens,
                cost: a.cost,
                active_ms: a.active_ms,
                share: if totals.cost > 0.0 {
                    a.cost / totals.cost
                } else if all_tokens > 0 {
                    a.tokens as f64 / all_tokens as f64
                } else {
                    0.0
                },
            })
            .collect();
        rows.sort_by(|a, b| {
            b.cost
                .total_cmp(&a.cost)
                .then(b.tokens.cmp(&a.tokens))
                .then(a.label.cmp(&b.label))
        });
        if rows.len() > cap {
            let rest = rows.split_off(cap);
            rows.push(Row {
                key: "other".into(),
                label: format!("{} more", rest.len()),
                sessions: rest.iter().map(|r| r.sessions).sum(),
                requests: rest.iter().map(|r| r.requests).sum(),
                tokens: rest.iter().map(|r| r.tokens).sum(),
                cost: rest.iter().map(|r| r.cost).sum(),
                active_ms: rest.iter().map(|r| r.active_ms).sum(),
                share: rest.iter().map(|r| r.share).sum(),
            });
        }
        rows
    }
}

fn tilde(path: &str, home: &str) -> String {
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            format!("~{rest}")
        }
        _ => path.to_string(),
    }
}

/// A worktree's sessions belong to its repository's project.
fn project_of(cwd: &str) -> &str {
    match cwd.find("-worktrees/") {
        Some(i) => &cwd[..i],
        None => cwd,
    }
}

/// What a session is called: the name clash gave it unless that is the
/// default `clash-<id>`, then the agent's own title, then its id.
fn session_name(given: &str, title: &str, id: &str) -> String {
    let default = |n: &str| n.starts_with("clash-") || n.starts_with("clash:");
    [given, title]
        .into_iter()
        .map(str::trim)
        .find(|n| !n.is_empty() && !default(n))
        .map(str::to_string)
        .or_else(|| Some(given.trim().to_string()).filter(|n| !n.is_empty()))
        .unwrap_or_else(|| format!("Session {}", id.chars().take(8).collect::<String>()))
}

pub fn build_report(mut src: Sources) -> UsageReport {
    let local = src.local;
    let day_of = |ms: i64| local(ms).format("%Y-%m-%d").to_string();
    // The oldest transcript owns an answer copied into a later one.
    src.sessions
        .sort_by(|a, b| a.first.cmp(&b.first).then(a.id.cmp(&b.id)));
    let mut copied: HashSet<u64> = HashSet::new();

    let mut totals = Totals::default();
    let (mut agents, mut providers, mut billings, mut models) = (
        Table::default(),
        Table::default(),
        Table::default(),
        Table::default(),
    );
    let (mut projects, mut kinds, mut jobs) =
        (Table::default(), Table::default(), Table::default());
    let (mut items, mut workspaces) = (Table::default(), Table::default());
    let mut tools: HashMap<String, u64> = HashMap::new();
    let mut days: BTreeMap<String, (HashSet<usize>, Day)> = BTreeMap::new();
    let mut hours = vec![Slot::default(); 24];
    let mut weekdays = vec![Slot::default(); 7];
    let mut unpriced: HashMap<String, u64> = HashMap::new();
    let mut rows: Vec<SessionRow> = Vec::new();

    // Every day of the window is listed, worked or not.
    let mut d = local(src.from_ms).date();
    let last = local(src.to_ms).date();
    while d <= last {
        let date = d.format("%Y-%m-%d").to_string();
        days.entry(date.clone())
            .or_default()
            .1
            .date
            .clone_from(&date);
        match d.succ_opt() {
            Some(next) => d = next,
            None => break,
        }
    }

    for (i, s) in src.sessions.iter().enumerate() {
        if crate::application::insights::excluded(&s.cwd, src.exclude) {
            continue;
        }
        let calls: Vec<&Call> = s
            .calls
            .iter()
            .filter(|c| (src.from_ms..=src.to_ms).contains(&c.at))
            .filter(|c| c.key == 0 || copied.insert(c.key))
            .collect();
        if calls.is_empty() && (s.prompts == 0 || s.last < src.from_ms) {
            continue;
        }
        let fact = src.known.get(&s.id);
        let origin = fact.map_or(Origin::Outside, |k| k.origin);
        let agent_label = (src.agent_label)(s.agent);
        let project = tilde(project_of(&s.cwd), src.home);
        let project = if project.is_empty() {
            "(no folder)".to_string()
        } else {
            project
        };
        let active = s.active_ms();

        totals.sessions += 1;
        totals.prompts += u64::from(s.prompts);
        totals.active_ms += active;
        for (name, n) in &s.tools {
            *tools.entry(name.clone()).or_default() += u64::from(*n);
        }
        for (hour, ms) in &s.active {
            let ms = (*ms).min(HOUR_MS);
            let t = local(hour * HOUR_MS);
            hours[t.hour() as usize].active_ms += ms;
            weekdays[t.weekday().num_days_from_monday() as usize].active_ms += ms;
            if let Some((seen, day)) = days.get_mut(&day_of(hour * HOUR_MS)) {
                seen.insert(i);
                day.active_ms += ms;
            }
        }
        for (table, key, label) in [
            (&mut agents, s.agent.as_str(), agent_label),
            (&mut projects, project.as_str(), project.as_str()),
            (&mut kinds, origin.key(), origin.label()),
        ] {
            let a = table.entry(key, label);
            a.sessions.insert(i);
            a.active_ms += active;
        }
        let job = fact.map(|k| k.job.as_str()).filter(|j| !j.is_empty());
        let item = fact.map(|k| k.item.as_str()).filter(|x| !x.is_empty());
        let workspace = fact.map_or("", |k| k.workspace.as_str());
        let workspace_label = if workspace.is_empty() {
            "No workspace"
        } else {
            workspace
        };
        for (table, key, label) in [
            (&mut jobs, job, job),
            (&mut items, item, item),
            (&mut workspaces, Some(workspace), Some(workspace_label)),
        ] {
            if let (Some(key), Some(label)) = (key, label) {
                let a = table.entry(key, label);
                a.sessions.insert(i);
                a.active_ms += active;
            }
        }

        let mut row = SessionRow {
            id: s.id.clone(),
            agent: s.agent.as_str().to_string(),
            name: session_name(fact.map_or("", |k| k.name.as_str()), &s.title, &s.id),
            project: project.clone(),
            kind: origin.label().to_string(),
            prompts: s.prompts,
            active_ms: active,
            first: s.first,
            last: s.last,
            ..SessionRow::default()
        };
        let mut by_model: HashMap<&str, (f64, u64)> = HashMap::new();
        for c in calls {
            let r = &s.routes[c.route];
            let cost = c.cost.unwrap_or(0.0);
            totals.requests += 1;
            totals.tokens.add(&c.tokens);
            totals.cost += cost;
            if c.sub {
                totals.subagent_cost += cost;
            }
            if c.cost.is_none() {
                *unpriced.entry(r.model.clone()).or_default() += c.tokens.total();
            }
            agents.call(s.agent.as_str(), agent_label, i, c);
            providers.call(&r.provider, &r.provider, i, c);
            billings.call(
                &format!("{:?}", r.billing).to_lowercase(),
                r.billing.label(),
                i,
                c,
            );
            models.call(&r.model, &r.model, i, c);
            projects.call(&project, &project, i, c);
            kinds.call(origin.key(), origin.label(), i, c);
            if let Some(job) = job {
                jobs.call(job, job, i, c);
            }
            if let Some(item) = item {
                items.call(item, item, i, c);
            }
            workspaces.call(workspace, workspace_label, i, c);
            let t = local(c.at);
            hours[t.hour() as usize].cost += cost;
            weekdays[t.weekday().num_days_from_monday() as usize].cost += cost;
            if let Some((seen, day)) = days.get_mut(&day_of(c.at)) {
                seen.insert(i);
                day.tokens += c.tokens.total();
                day.cost += cost;
            }
            let m = by_model.entry(r.model.as_str()).or_default();
            m.0 += cost;
            m.1 += c.tokens.total();
            row.requests += 1;
            row.tokens += c.tokens.total();
            row.cost += cost;
        }
        row.model = by_model
            .into_iter()
            .max_by(|a, b| a.1 .0.total_cmp(&b.1 .0).then(a.1 .1.cmp(&b.1 .1)))
            .map(|(m, _)| m.to_string())
            .unwrap_or_default();
        rows.push(row);
    }

    let sent = totals.tokens.input + totals.tokens.cache_read + totals.tokens.cache_write;
    if sent > 0 {
        totals.cache_hit = totals.tokens.cache_read as f64 / sent as f64;
    }
    let days: Vec<Day> = days
        .into_values()
        .map(|(seen, mut day)| {
            day.sessions = seen.len();
            day
        })
        .collect();
    totals.active_days = days.iter().filter(|d| d.sessions > 0).count();

    let called: Vec<&SessionRow> = rows.iter().filter(|r| r.requests > 0).collect();
    let spread =
        |f: &dyn Fn(&SessionRow) -> f64| dist(&called.iter().map(|r| f(r)).collect::<Vec<_>>());
    let per_session = PerSession {
        cost: spread(&|r| r.cost),
        tokens: spread(&|r| r.tokens as f64),
        active_ms: spread(&|r| r.active_ms as f64),
        prompts: spread(&|r| f64::from(r.prompts)),
    };
    let ranked = |mut list: Vec<SessionRow>,
                  cmp: &dyn Fn(&SessionRow, &SessionRow) -> std::cmp::Ordering,
                  cap: usize| {
        list.sort_by(|a, b| cmp(a, b).then(a.id.cmp(&b.id)));
        list.truncate(cap);
        list
    };
    let priced: Vec<SessionRow> = rows.iter().filter(|r| r.cost > 0.0).cloned().collect();
    let costliest = ranked(priced.clone(), &|a, b| b.cost.total_cmp(&a.cost), MAX_TOP);
    let cheapest = ranked(priced, &|a, b| a.cost.total_cmp(&b.cost), MAX_CHEAPEST);
    let longest = ranked(
        rows.iter().filter(|r| r.active_ms > 0).cloned().collect(),
        &|a, b| b.active_ms.cmp(&a.active_ms),
        MAX_LONGEST,
    );

    let mut tools: Vec<ToolCount> = tools
        .into_iter()
        .map(|(name, count)| ToolCount { name, count })
        .collect();
    tools.sort_by(|a, b| b.count.cmp(&a.count).then(a.name.cmp(&b.name)));
    tools.truncate(MAX_TOOLS);
    let mut unpriced: Vec<Unpriced> = unpriced
        .into_iter()
        .map(|(model, tokens)| Unpriced { model, tokens })
        .collect();
    unpriced.sort_by(|a, b| b.tokens.cmp(&a.tokens).then(a.model.cmp(&b.model)));

    UsageReport {
        window: Window {
            from: day_of(src.from_ms),
            to: day_of(src.to_ms),
            days: src.days,
        },
        by_agent: agents.rows(&totals, usize::MAX),
        by_provider: providers.rows(&totals, MAX_MODELS),
        by_billing: billings.rows(&totals, usize::MAX),
        by_model: models.rows(&totals, MAX_MODELS),
        by_project: projects.rows(&totals, MAX_PROJECTS),
        by_kind: kinds.rows(&totals, usize::MAX),
        by_job: jobs.rows(&totals, MAX_JOBS),
        by_item: items.rows(&totals, MAX_ITEMS),
        // One "No workspace" row says nothing.
        by_workspace: if workspaces.0.keys().any(|k| !k.is_empty()) {
            workspaces.rows(&totals, MAX_WORKSPACES)
        } else {
            Vec::new()
        },
        totals,
        per_session,
        tools,
        days,
        hours,
        weekdays,
        costliest,
        cheapest,
        longest,
        unpriced,
    }
}

// ── Words ────────────────────────────────────────────────────────────

pub fn money(v: f64) -> String {
    if v >= 100.0 {
        format!("${v:.0}")
    } else {
        format!("${v:.2}")
    }
}

pub fn count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}K", n as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.2}B", n as f64 / 1e9),
    }
}

pub fn duration(ms: i64) -> String {
    let min = ms / 60_000;
    match min {
        0 => "under a minute".into(),
        1..=59 => format!("{min} min"),
        _ => format!("{} h {:02} min", min / 60, min % 60),
    }
}

/// The report as `clash insights usage` prints it.
pub fn summary_text(r: &UsageReport) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    let t = &r.totals;
    let _ = writeln!(
        o,
        "Usage, {} to {} ({} days)\n",
        r.window.from, r.window.to, r.window.days
    );
    let _ = writeln!(
        o,
        "  {} sessions on {} days · {} prompts · {} of work",
        t.sessions,
        t.active_days,
        t.prompts,
        duration(t.active_ms)
    );
    let _ = writeln!(
        o,
        "  {} tokens in {} requests · {} at list prices ({} by subagents) · {:.0}% read from cache",
        count(t.tokens.total()),
        t.requests,
        money(t.cost),
        money(t.subagent_cost),
        t.cache_hit * 100.0
    );
    let s = &r.per_session;
    let _ = writeln!(
        o,
        "  per session: median {}, average {}, 90% under {}, highest {}",
        money(s.cost.median),
        money(s.cost.avg),
        money(s.cost.p90),
        money(s.cost.max)
    );
    let mut table = |title: &str, rows: &[Row]| {
        if rows.is_empty() {
            return;
        }
        let _ = writeln!(o, "\n{title}");
        for row in rows {
            let _ = writeln!(
                o,
                "  {:<44} {:>9} {:>5.0}%  {:>8} tokens  {:>4} {:<8}{}",
                row.label.chars().take(44).collect::<String>(),
                money(row.cost),
                row.share * 100.0,
                count(row.tokens),
                row.sessions,
                if row.sessions == 1 {
                    "session"
                } else {
                    "sessions"
                },
                if row.active_ms > 0 {
                    format!("  {}", duration(row.active_ms))
                } else {
                    String::new()
                }
            );
        }
    };
    table("By agent CLI", &r.by_agent);
    table("By provider", &r.by_provider);
    table("By billing", &r.by_billing);
    table("By model", &r.by_model);
    table("By project", &r.by_project);
    table("By kind of work", &r.by_kind);
    table("Workflow rounds by job", &r.by_job);
    table("By workflow item", &r.by_item);
    table("By workspace", &r.by_workspace);
    if !r.tools.is_empty() {
        let _ = writeln!(o, "\nTools agents used most");
        for tool in &r.tools {
            let _ = writeln!(o, "  {:<44} {:>9}", tool.name, tool.count);
        }
    }
    let mut sessions = |title: &str, rows: &[SessionRow]| {
        if rows.is_empty() {
            return;
        }
        let _ = writeln!(o, "\n{title}");
        for row in rows {
            let _ = writeln!(
                o,
                "  {:<44} {:>9}  {:>8} tokens  {:<14} {}",
                row.name.chars().take(44).collect::<String>(),
                money(row.cost),
                count(row.tokens),
                duration(row.active_ms),
                row.project
            );
        }
    };
    sessions("Costliest sessions", &r.costliest);
    sessions("Cheapest sessions", &r.cheapest);
    sessions("Longest sessions", &r.longest);
    if !r.unpriced.is_empty() {
        let _ = writeln!(o, "\nNot priced (tokens counted, cost not):");
        for u in &r.unpriced {
            let _ = writeln!(o, "  {:<44} {:>9} tokens", u.model, count(u.tokens));
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;
    /// 2026-12-01 10:00 UTC, a Tuesday.
    const T0: i64 = 1_796_119_200_000;

    fn utc(ms: i64) -> NaiveDateTime {
        chrono::DateTime::from_timestamp_millis(ms)
            .unwrap()
            .naive_utc()
    }

    fn label(_: AgentKind) -> &'static str {
        "Agent"
    }

    fn tokens(input: u64, output: u64) -> Tokens {
        Tokens {
            input,
            output,
            ..Tokens::default()
        }
    }

    fn session(id: &str, cwd: &str, at: i64, cost: f64) -> SessionUsage {
        let mut s = SessionUsage {
            id: id.into(),
            cwd: cwd.into(),
            provider: "anthropic".into(),
            billing: Billing::Subscription,
            ..SessionUsage::default()
        };
        s.tick(at);
        s.prompts = 1;
        s.call(0, at, "opus", tokens(1000, 100), Some(cost));
        s.tick(at + 60_000);
        s
    }

    fn report(sessions: Vec<SessionUsage>, known: &HashMap<String, Known>) -> UsageReport {
        build_report(Sources {
            sessions,
            known,
            exclude: &["/secret".to_string()],
            from_ms: T0 - DAY,
            to_ms: T0 + DAY,
            days: 2,
            home: "/Users/me",
            local: &utc,
            agent_label: &label,
        })
    }

    #[test]
    fn a_pause_is_not_work_and_old_lines_are_not_read() {
        let mut s = SessionUsage {
            since: T0,
            ..SessionUsage::default()
        };
        assert!(!s.tick(T0 - 1));
        assert!(s.tick(T0));
        s.tick(T0 + 60_000);
        s.tick(T0 + 60_000 + IDLE_GAP_MS + 1);
        s.tick(T0 + 60_000 + IDLE_GAP_MS + 30_001);
        assert_eq!(s.active_ms(), 90_000);
        assert_eq!((s.first, s.last), (T0, T0 + 60_000 + IDLE_GAP_MS + 30_001));
    }

    #[test]
    fn an_answer_written_twice_is_counted_once() {
        let mut s = SessionUsage::default();
        let k = call_key("msg_1");
        s.call(k, T0, "opus", tokens(10, 1), Some(1.0));
        s.call(k, T0, "opus", tokens(10, 1), Some(1.0));
        s.call(call_key("msg_2"), T0, "opus", tokens(0, 0), None);
        assert_eq!(s.calls.len(), 1);
        assert_eq!(s.routes.len(), 1);
    }

    #[test]
    fn an_answer_copied_into_a_later_transcript_stays_with_the_first() {
        let k = call_key("msg_1");
        let mut a = session("a", "/Users/me/app", T0, 0.0);
        a.calls[0].key = k;
        a.calls[0].cost = Some(2.0);
        let mut b = session("b", "/Users/me/app", T0 + 1000, 0.0);
        b.calls[0].key = k;
        b.calls[0].cost = Some(2.0);
        let r = report(vec![b, a], &HashMap::new());
        assert_eq!(r.totals.requests, 1);
        assert_eq!(r.totals.cost, 2.0);
        assert_eq!(r.costliest[0].id, "a");
    }

    #[test]
    fn the_report_adds_up_by_every_dimension() {
        let mut known = HashMap::new();
        known.insert(
            "wf".to_string(),
            Known {
                name: "Auth · implement".into(),
                origin: Origin::Workflow,
                job: "implement".into(),
                item: "Auth".into(),
                workspace: "main".into(),
            },
        );
        let mut wf = session("wf", "/Users/me/app-worktrees/auth", T0, 6.0);
        wf.sub = true;
        wf.provider = "openrouter".into();
        wf.billing = Billing::Api;
        wf.call(0, T0 + 1000, "glm", tokens(500, 50), None);
        wf.tool("Bash");
        wf.tool("mcp__slack__send");
        wf.tool("mcp__slack__read");
        let r = report(
            vec![
                wf,
                session("mine", "/Users/me/app", T0 + 3_600_000, 3.0),
                session("old", "/Users/me/app", T0 - 3 * DAY, 9.0),
                session("hidden", "/secret/x", T0, 9.0),
            ],
            &known,
        );
        let t = &r.totals;
        assert_eq!((t.sessions, t.requests, t.prompts), (2, 3, 2));
        assert_eq!(t.cost, 9.0);
        assert_eq!(t.tokens.total(), 1100 + 550 + 1100);
        assert_eq!(t.active_days, 1);
        assert_eq!(t.active_ms, 120_000);
        let labels = |rows: &[Row]| {
            rows.iter()
                .map(|r| format!("{}={}", r.label, r.cost))
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(&r.by_project), ["~/app=9"]);
        assert_eq!(labels(&r.by_kind), ["Workflow rounds=6", "Outside clash=3"]);
        assert_eq!(labels(&r.by_job), ["implement=6"]);
        assert_eq!(labels(&r.by_item), ["Auth=6"]);
        assert_eq!(labels(&r.by_workspace), ["main=6", "No workspace=3"]);
        assert_eq!(r.by_item[0].active_ms, r.by_job[0].active_ms);
        assert_eq!(labels(&r.by_billing), ["Subscription=9", "API (metered)=0"]);
        assert_eq!(labels(&r.by_provider), ["anthropic=9", "openrouter=0"]);
        assert_eq!(r.by_project[0].sessions, 2);
        assert_eq!(r.by_project[0].active_ms, 120_000);
        assert!((r.by_kind[0].share - 6.0 / 9.0).abs() < 1e-9);
        assert_eq!(
            r.unpriced,
            [Unpriced {
                model: "glm".into(),
                tokens: 550
            }]
        );
        assert_eq!(r.tools[0].name, "MCP · slack");
        assert_eq!(r.tools[0].count, 2);
        assert_eq!(r.costliest[0].name, "Auth · implement");
        assert_eq!(r.costliest[1].name, "Session mine");
        assert_eq!(r.cheapest[0].id, "mine");
        assert_eq!(r.days.len(), 3);
        assert_eq!(r.days[1].cost, 9.0);
        assert_eq!(r.hours[10].cost, 6.0);
        assert_eq!(r.hours[11].cost, 3.0);
        assert_eq!(r.weekdays[1].cost, 9.0);
        assert_eq!(r.per_session.cost.median, 4.5);
        assert_eq!(r.per_session.cost.max, 6.0);
    }

    #[test]
    fn the_spread_of_a_few_values() {
        let d = dist(&[4.0, 1.0, 3.0, 2.0]);
        assert_eq!((d.min, d.median, d.avg, d.max), (1.0, 2.5, 2.5, 4.0));
        assert!((d.p90 - 3.7).abs() < 1e-9);
        assert_eq!(dist(&[]), Dist::default());
    }

    #[test]
    fn a_price_charges_cache_writes_by_how_long_they_are_kept() {
        let p = Price {
            input: 4.0,
            output: 20.0,
            cache_read: 0.2,
        };
        let t = Tokens {
            input: 1_000_000,
            output: 1_000_000,
            cache_read: 1_000_000,
            cache_write: 2_000_000,
        };
        assert!((p.cost(&t, 1_000_000) - (4.0 + 20.0 + 0.2 + 5.0 + 8.0)).abs() < 1e-9);
    }

    #[test]
    fn a_session_is_known_by_who_started_it() {
        let entry = |f: &dyn Fn(&mut ClashSession)| {
            let mut e: ClashSession = serde_json::from_str(
                r#"{"session_id":"s","name":"Auth · plan review r2","cwd":"/x","claude_session_id":"s"}"#,
            )
            .unwrap();
            f(&mut e);
            known(&e)
        };
        assert_eq!(entry(&|_| ()).origin, Origin::You);
        let wf = entry(&|e| e.workflow = true);
        assert_eq!(
            (wf.origin, wf.job.as_str()),
            (Origin::Workflow, "plan review")
        );
        assert_eq!(
            entry(&|e| e.keeper = Some("k".into())).origin,
            Origin::Keeper
        );
        assert_eq!(
            entry(&|e| e.started_by = Some("keeper:k".into())).origin,
            Origin::KeeperStarted
        );
        assert_eq!(
            entry(&|e| e.started_by = Some("team:x".into())).origin,
            Origin::Team
        );
        assert_eq!(
            entry(&|e| e.started_by = Some("insights".into())).origin,
            Origin::Insights
        );
        assert_eq!(workflow_job("implement"), "implement");
        assert_eq!(
            workflow_job("Fix · answer PR comments"),
            "answer PR comments"
        );
    }

    #[test]
    fn the_summary_names_every_part() {
        let r = report(
            vec![session("mine", "/Users/me/app", T0, 3.0)],
            &HashMap::new(),
        );
        let text = summary_text(&r);
        for part in [
            "1 sessions",
            "$3.00",
            "By model",
            "Costliest sessions",
            "~/app",
        ] {
            assert!(text.contains(part), "{part} missing in:\n{text}");
        }
        assert_eq!(count(1_500), "1.5K");
        assert_eq!(duration(3_900_000), "1 h 05 min");
        assert_eq!(money(123.4), "$123");
    }

    #[test]
    fn a_saved_name_says_what_a_past_session_was() {
        for (name, origin, job) in [
            (
                "Auth refactor · plan review r2",
                Origin::Workflow,
                "plan review",
            ),
            (
                "Auth refactor · code review r2-2",
                Origin::Workflow,
                "code review",
            ),
            ("Auth · explain part 1", Origin::Workflow, "explain part"),
            ("Auth · share to jira", Origin::Workflow, "share"),
            ("implement", Origin::Workflow, "implement"),
            ("Insights · 2026-12-15", Origin::Insights, ""),
            ("Feature crew · reviewer", Origin::You, ""),
            ("clash-019e01ca", Origin::You, ""),
        ] {
            let k = known_by_name(name);
            assert_eq!((k.origin, k.job.as_str()), (origin, job), "{name}");
        }
    }

    #[test]
    fn a_workflow_round_is_counted_with_its_item() {
        assert_eq!(
            item_of("Auth refactor · plan review r2", None),
            "Auth refactor"
        );
        assert_eq!(item_of("A · B · implement", Some("clash/a-b")), "A · B");
        assert_eq!(
            item_of("implement", Some("clash/auth-refactor")),
            "auth-refactor"
        );
        assert_eq!(item_of("implement", None), "");
        assert_eq!(
            known_by_name("Auth refactor · implement").item,
            "Auth refactor"
        );
        assert_eq!(known_by_name("Fix login").item, "");
        let entry: ClashSession = serde_json::from_value(serde_json::json!({
            "session_id": "s", "claude_session_id": "s", "created_at": "", "name": "Auth refactor · explain", "cwd": "/x",
            "workflow": true, "workflow_item": "clash/auth",
        }))
        .unwrap();
        assert_eq!(known(&entry).item, "Auth refactor");
    }

    #[test]
    fn workspaces_are_read_from_the_gui_state() {
        let blob = r#"{"workspaces":[{"name":"main","sessions":["a","b"]},{"name":" ","sessions":["c","a"]},{"panes":[]}],"settings":{}}"#;
        let ws = workspaces(blob);
        assert_eq!(ws.len(), 3);
        assert_eq!((ws["a"].as_str(), ws["b"].as_str()), ("main", "main"));
        assert_eq!(ws["c"], "Workspace 2");
        assert!(workspaces("not json").is_empty());
        assert!(workspaces("{}").is_empty());
    }

    #[test]
    fn a_session_is_called_by_its_best_name() {
        assert_eq!(session_name("Fix login", "A title", "abc"), "Fix login");
        assert_eq!(session_name("clash-019e01ca", "A title", "abc"), "A title");
        assert_eq!(session_name("clash-019e01ca", "", "abc"), "clash-019e01ca");
        assert_eq!(
            session_name("", "clash:xyz", "abcdefghij"),
            "Session abcdefgh"
        );
        assert_eq!(tool_label("bash"), "Bash");
        assert_eq!(tool_label("mcp__slack__send"), "MCP · slack");
    }
}
