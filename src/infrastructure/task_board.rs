//! An agent CLI's own task board (`application::harness::TaskBoard`), the IO
//! half: an item's cards, and the dispatcher passes that start them.
//! Blocking — call from the blocking pool. docs/workflows.md → *An agent's
//! own board*.

use std::collections::HashMap;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::application::harness::{self, TaskBoard};
use crate::domain::entities::AgentKind;
use crate::domain::workflow::BoardCard;
use crate::infrastructure::connections::run_bounded;

/// How long one board command may take.
const TIMEOUT: Duration = Duration::from_secs(20);
/// How long a listing is reused.
const LIST_TTL: Duration = Duration::from_secs(15);
/// The least time between two dispatcher passes.
const DISPATCH_GAP: Duration = Duration::from_secs(20);

type Listings = HashMap<(AgentKind, String), (Instant, Vec<BoardCard>)>;

fn listings() -> &'static Mutex<Listings> {
    static CACHE: OnceLock<Mutex<Listings>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn run(bin: &str, args: Vec<String>) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args).stdin(std::process::Stdio::null());
    match run_bounded(cmd, TIMEOUT) {
        Ok(ran) if ran.success => Some(ran.stdout),
        Ok(ran) => {
            tracing::debug!("task board: {bin} failed: {}", ran.stderr.trim());
            None
        }
        Err(e) => {
            tracing::debug!("task board: {bin}: {e}");
            None
        }
    }
}

/// Create the board once per process; a failure is retried on the next call.
fn ensure(board: &dyn TaskBoard, agent: AgentKind, bin: &str) {
    static DONE: OnceLock<Mutex<Vec<AgentKind>>> = OnceLock::new();
    let done = DONE.get_or_init(Default::default);
    if done.lock().unwrap().contains(&agent) {
        return;
    }
    // "Already exists" is a failure of the command and the outcome wanted.
    let _ = run(bin, board.ensure_args());
    done.lock().unwrap().push(agent);
}

/// Would a refresh of `tenant`'s cards run the agent's CLI now?
pub fn stale(agent: AgentKind, tenant: &str) -> bool {
    listings()
        .lock()
        .unwrap()
        .get(&(agent, tenant.to_string()))
        .is_none_or(|(at, _)| at.elapsed() >= LIST_TTL)
}

/// The cards `agent`'s board holds for `tenant`: asked again when `refresh`
/// and the last answer is older than [`LIST_TTL`], else the last answer.
/// A listing that fails keeps the cards it had.
pub fn cards(agent: AgentKind, bin: &str, tenant: &str, refresh: bool) -> Vec<BoardCard> {
    let Some(board) = harness::of(agent).task_board() else {
        return Vec::new();
    };
    let key = (agent, tenant.to_string());
    let cached = listings().lock().unwrap().get(&key).cloned();
    match &cached {
        Some((at, cards)) if !refresh || at.elapsed() < LIST_TTL => return cards.clone(),
        None if !refresh => return Vec::new(),
        _ => {}
    }
    ensure(board, agent, bin);
    let cards = match run(bin, board.list_args(tenant)) {
        Some(json) => board.cards(&json),
        None => cached.map(|(_, cards)| cards).unwrap_or_default(),
    };
    listings()
        .lock()
        .unwrap()
        .insert(key, (Instant::now(), cards.clone()));
    cards
}

/// One dispatcher pass on `agent`'s board, at most every [`DISPATCH_GAP`].
pub fn dispatch(agent: AgentKind, bin: &str) {
    static LAST: OnceLock<Mutex<HashMap<AgentKind, Instant>>> = OnceLock::new();
    let Some(board) = harness::of(agent).task_board() else {
        return;
    };
    {
        let mut last = LAST.get_or_init(Default::default).lock().unwrap();
        if last
            .get(&agent)
            .is_some_and(|at| at.elapsed() < DISPATCH_GAP)
        {
            return;
        }
        last.insert(agent, Instant::now());
    }
    ensure(board, agent, bin);
    let _ = run(bin, board.dispatch_args());
}
