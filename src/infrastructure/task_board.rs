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

/// How long a board that could not be created is left alone.
const ENSURE_RETRY: Duration = Duration::from_secs(60);
/// How many listings one [`tick`] asks for.
const ASKS_PER_TICK: usize = 2;

/// Create the board once per process. Done only when the command succeeds
/// or says the board exists; a failure is tried again a minute later.
fn ensure(board: &dyn TaskBoard, agent: AgentKind, bin: &str) {
    static STATE: OnceLock<Mutex<HashMap<AgentKind, Option<Instant>>>> = OnceLock::new();
    let state = STATE.get_or_init(Default::default);
    match state.lock().unwrap().get(&agent) {
        Some(None) => return,
        Some(Some(failed)) if failed.elapsed() < ENSURE_RETRY => return,
        _ => {}
    }
    let mut cmd = Command::new(bin);
    cmd.args(board.ensure_args())
        .stdin(std::process::Stdio::null());
    let made = match run_bounded(cmd, TIMEOUT) {
        Ok(ran) => ran.success || says_exists(&ran.stdout) || says_exists(&ran.stderr),
        Err(e) => {
            tracing::debug!("task board: {bin}: {e}");
            false
        }
    };
    let mark = if made { None } else { Some(Instant::now()) };
    state.lock().unwrap().insert(agent, mark);
}

fn says_exists(output: &str) -> bool {
    output.to_ascii_lowercase().contains("exists")
}

/// One item whose cards are kept fresh by [`tick`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    pub agent: AgentKind,
    pub bin: String,
    pub tenant: String,
}

fn watched() -> &'static Mutex<Vec<Watch>> {
    static LIST: OnceLock<Mutex<Vec<Watch>>> = OnceLock::new();
    LIST.get_or_init(Default::default)
}

/// Replace the items [`tick`] works for, and forget the cards of every
/// tenant not in `keep` (an item that is finished or gone).
pub fn watch(live: Vec<Watch>, keep: &[(AgentKind, String)]) {
    listings()
        .lock()
        .unwrap()
        .retain(|key, _| keep.contains(key));
    *watched().lock().unwrap() = live;
}

/// Which of `len` entries to ask this time: up to `max` of the ones `due`,
/// starting at `start` and wrapping, so no entry is always served first.
fn turn(len: usize, start: usize, max: usize, due: impl Fn(usize) -> bool) -> Vec<usize> {
    (0..len)
        .map(|i| (start + i) % len)
        .filter(|i| due(*i))
        .take(max)
        .collect()
}

/// One pass of the board clock: refresh a few watched listings, then run
/// the dispatcher of every agent with a card still to be worked. Answers
/// whether a listing changed. Blocking; free when nothing is watched.
pub fn tick() -> bool {
    static NEXT: OnceLock<Mutex<usize>> = OnceLock::new();
    let list = watched().lock().unwrap().clone();
    if list.is_empty() {
        return false;
    }
    let start = *NEXT.get_or_init(Default::default).lock().unwrap() % list.len();
    let asks = turn(list.len(), start, ASKS_PER_TICK, |i| {
        stale(list[i].agent, &list[i].tenant)
    });
    let mut changed = false;
    for i in &asks {
        let w = &list[*i];
        let before = cards(w.agent, &w.bin, &w.tenant, false);
        changed |= cards(w.agent, &w.bin, &w.tenant, true) != before;
    }
    if let Some(last) = asks.last() {
        *NEXT.get_or_init(Default::default).lock().unwrap() = last + 1;
    }
    let mut ran: Vec<AgentKind> = Vec::new();
    for w in &list {
        let Some(board) = harness::of(w.agent).task_board() else {
            continue;
        };
        let open = cards(w.agent, &w.bin, &w.tenant, false)
            .iter()
            .any(|c| board.is_open(&c.status));
        if open && !ran.contains(&w.agent) {
            ran.push(w.agent);
            dispatch(w.agent, &w.bin);
        }
    }
    changed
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listings_are_asked_in_turn() {
        // Five watched, all due, two a pass: the start moves on each time.
        assert_eq!(turn(5, 0, 2, |_| true), [0, 1]);
        assert_eq!(turn(5, 2, 2, |_| true), [2, 3]);
        assert_eq!(turn(5, 4, 2, |_| true), [4, 0]);
        // Fresh ones are passed over, and nothing due asks nothing.
        assert_eq!(turn(4, 0, 2, |i| i % 2 == 1), [1, 3]);
        assert!(turn(3, 1, 2, |_| false).is_empty());
        assert!(turn(0, 0, 2, |_| true).is_empty());
    }

    #[test]
    fn a_board_that_exists_counts_as_made() {
        assert!(says_exists("error: board 'clash' already exists"));
        assert!(!says_exists("error: unknown command"));
    }
}
