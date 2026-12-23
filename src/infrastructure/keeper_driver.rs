//! The keeper engine both frontends run: raising calls (schedules, clash's
//! signals, GitHub and tracker polls), delivering them into the keeper's
//! session, stashing an idle one, and posting its outbox. A frontend supplies
//! the few things only it owns — its daemon connection, prompt queue and
//! attached terminals — through [`KeeperHost`]. Pure rules:
//! `application::keeper{,_ingress}`; contract: `docs/keepers.md`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::application::keeper::{self as rules, ItemDigest, SignalEvent, Tick};
use crate::application::keeper_bus as bus;
use crate::application::keeper_ingress as ingress;
use crate::application::keeper_report as report;
use crate::domain::entities::{short_id, AgentKind, Session, SessionSource, SessionStatus};
use crate::domain::keeper::{
    Call, CallState, Keeper, KeeperPrivate, KeeperView, Route, Wake, WakeOn,
};
use crate::domain::workflow::WorkflowItem;
use crate::infrastructure::agent::{self, Agents, Launch};
use crate::infrastructure::clock::now_ms;
use crate::infrastructure::config::Config;
use crate::infrastructure::hooks;
use crate::infrastructure::hooks::registry::{self, ClashSession};
use crate::infrastructure::keepers::{self as store, day_start, local, moment};
use crate::infrastructure::{team_runs, teams};

/// Schedules are read at most this often (sessions refresh every few
/// seconds; a minute-resolution schedule needs nothing finer).
const SCHEDULE_EVERY_MS: i64 = 15_000;
/// A keeper being started is not started again while its row has not shown
/// up yet.
const WAKE_GRACE_MS: i64 = 30_000;
/// A keeper's terminal size before anyone attaches.
pub const COLS: u16 = 120;
pub const ROWS: u16 = 40;
/// A poll asks for what changed since its last run, with this much overlap.
const POLL_OVERLAP_MS: i64 = 10 * 60_000;

static POLLING: AtomicBool = AtomicBool::new(false);

/// Tells the frontend the keepers changed on disk (repaint its view).
pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// What a frontend lends the engine.
#[allow(async_fn_in_trait)]
pub trait KeeperHost {
    /// Type `bytes` into session `sid`, unless a follow-up is queued for it
    /// (`Ok(false)`: nothing written). The queue check and the write are one
    /// step, so a call never overtakes an older follow-up and a message the
    /// frontend sends meanwhile never lands in the middle of it.
    async fn deliver_call(&mut self, sid: &str, bytes: &[u8]) -> Result<bool, String>;
    /// When clash last wrote input into each session, by whoever wrote it
    /// (`prompt_queue::InputLog`): the clock `settled_since` restarts on.
    fn inputs(&self) -> HashMap<String, i64>;
    /// Record that clash wrote input into `sid` at `at`.
    fn note_input(&mut self, sid: &str, at: i64);
    /// Start session `sid` in the daemon.
    async fn start(
        &mut self,
        sid: &str,
        launch: Launch,
        cwd: &str,
        name: &str,
    ) -> Result<(), String>;
    /// Stop session `sid`, keeping it resumable.
    async fn kill(&mut self, sid: &str);
    /// Whether a terminal of this frontend shows `sid`.
    async fn attached(&self, sid: &str) -> bool;
    /// Follow-ups this frontend has queued for `sid`.
    fn queued(&self, sid: &str) -> usize;
    /// Queue `text` as a follow-up for `sid`, delivered by the frontend's
    /// prompt queue at its next idle prompt.
    fn queue_prompt(&mut self, sid: &str, text: &str) -> Result<(), String>;
    fn agents(&self) -> Agents;
    /// The launch that resumes `sid` in `cwd`, or starts it over.
    fn relaunch(&self, reg: &HashMap<String, ClashSession>, sid: &str, cwd: &str) -> Launch;
    /// Claude's data dir (hook status files, session names).
    fn base_dir(&self) -> PathBuf;
    /// File a proposed workflow item as a draft: its `<project>/<slug>`, or
    /// why not. `None` when this frontend has no workflows — the proposal
    /// then waits in the outbox for one that does.
    fn propose(&self, k: &Keeper, p: &rules::Proposal) -> Option<Result<String, String>>;
}

// ── Calls ────────────────────────────────────────────────────────────

/// Record a call for `k`: pending when it may be delivered (held ones too),
/// skipped (with the reason) when it is out of calls for the day. A paused
/// keeper records nothing but your own calls. A call nothing outside asked
/// for replies where the keeper reports to.
pub fn raise(root: &Path, k: &Keeper, mut call: Call, limit: u32) -> Call {
    if call.id.is_empty() {
        call.id = uuid::Uuid::now_v7().to_string();
    }
    call.at = now_ms();
    if call.reply_to.is_empty() {
        call.reply_to = rules::report_label(&k.report);
    }
    let saved = store::update_calls(root, &k.id, |calls| {
        if let Err(why) = rules::admit(k, &call, calls, limit, day_start(call.at)) {
            call.state = CallState::Skipped;
            call.note = why;
            if k.paused {
                return;
            }
        }
        rules::push_call(calls, call.clone());
    });
    if let Err(e) = saved {
        tracing::warn!("keeper {}: calls not saved: {}", k.id, e);
    }
    call
}

/// Record a request that was refused before it became a call (a sender not
/// on the list): never dropped silently.
pub fn refuse(root: &Path, k: &Keeper, mut call: Call, why: &str) {
    call.id = uuid::Uuid::now_v7().to_string();
    call.at = now_ms();
    call.state = CallState::Skipped;
    call.note = why.to_string();
    let _ = store::update_calls(root, &k.id, |calls| rules::push_call(calls, call));
}

fn settle(root: &Path, id: &str, call_id: &str, state: CallState, note: &str) {
    let saved = store::update_calls(root, id, |calls| {
        if let Some(c) = calls.iter_mut().find(|c| c.id == call_id) {
            c.state = state;
            c.note = note.to_string();
            if state == CallState::Sent {
                c.sent_at = now_ms();
            }
        }
    });
    if let Err(e) = saved {
        tracing::warn!("keeper {}: calls not saved: {}", id, e);
    }
}

/// Call a keeper yourself: delivered like any other call, at its next idle
/// prompt, waking it first when it sleeps. Never held back by the day's
/// limit or a pause.
/// Your own call to keeper `id`. An empty `text` runs it as its charter says.
pub fn call(root: &Path, id: &str, text: &str, enabled: bool) -> Result<(), String> {
    store::checked_id(id)?;
    let text = text.trim();
    if text.chars().count() > rules::MAX_PROMPT {
        return Err(format!(
            "A call is at most {} characters",
            rules::MAX_PROMPT
        ));
    }
    if !enabled {
        return Err("Keepers are off — turn them on in the Keepers view".into());
    }
    store::load(root, id).ok_or("That keeper no longer exists")?;
    let call = Call {
        id: uuid::Uuid::now_v7().to_string(),
        at: now_ms(),
        source: "you".into(),
        reason: if text.is_empty() {
            rules::RUN_NOW.to_string()
        } else {
            String::new()
        },
        text: text.to_string(),
        ..Default::default()
    };
    store::update_calls(root, id, |calls| rules::push_call(calls, call)).map_err(|e| e.to_string())
}

/// Raise `call_id` again as your call: same wake, reason and request, so a
/// scheduled call keeps its prompt and skill. Its reply comes to you.
pub fn recall(root: &Path, id: &str, call_id: &str, enabled: bool) -> Result<(), String> {
    store::checked_id(id)?;
    if !enabled {
        return Err("Keepers are off — turn them on in the Keepers view".into());
    }
    store::load(root, id).ok_or("That keeper no longer exists")?;
    store::update_calls(root, id, |calls| {
        let old = calls.iter().find(|c| c.id == call_id)?;
        let again = Call {
            id: uuid::Uuid::now_v7().to_string(),
            at: now_ms(),
            wake: old.wake.clone(),
            source: "you".into(),
            reason: old.reason.clone(),
            text: old.text.clone(),
            ..Default::default()
        };
        rules::push_call(calls, again);
        Some(())
    })
    .map_err(|e| e.to_string())?
    .ok_or_else(|| "That call is no longer listed".to_string())
}

/// Move `id` to `agent` (on that agent's default model) after its run
/// stopped on its provider's usage limit, and put the call it was working on
/// back in line — the same call, so its reply still goes where it came from.
/// Its charter and notebook carry over; its session does not, so the next
/// delivery starts a new one. Returns the session it left, for the caller to
/// stop.
pub fn switch_agent(root: &Path, id: &str, agent: &str) -> Result<Option<String>, String> {
    store::checked_id(id)?;
    let agent = AgentKind::parse(agent).as_str().to_string();
    let left = store::update(root, id, |k| {
        if k.agent == agent {
            return Err(format!("{} already runs on {agent}", k.name));
        }
        k.agent = agent.clone();
        k.model = String::new();
        Ok(std::mem::take(&mut k.session_id))
    })
    .map_err(|e| e.to_string())?
    .ok_or("That keeper no longer exists")??;
    store::update_calls(root, id, |calls| {
        let working = rules::working_call(calls).map(|c| c.id.clone());
        if let Some(c) = calls.iter_mut().find(|c| Some(&c.id) == working.as_ref()) {
            c.state = CallState::Pending;
            c.sent_at = 0;
        }
    })
    .map_err(|e| e.to_string())?;
    Ok(Some(left).filter(|s| !s.is_empty()))
}

/// Pause `id` fully, hold its calls, or resume it. Out of a full pause its
/// polls forget when they last ran, so the first one is a baseline and
/// nothing raised meanwhile fires.
pub fn set_pause(root: &Path, id: &str, pause: rules::Pause) -> Result<(), String> {
    store::checked_id(id)?;
    let was = store::update(root, id, |k| {
        let was = rules::Pause::of(k);
        pause.apply(k);
        was
    })
    .map_err(|e| e.to_string())?
    .ok_or_else(|| "That keeper no longer exists".to_string())?;
    if was == rules::Pause::Full && pause != rules::Pause::Full {
        store::update_private(root, id, |pv| pv.polled.clear()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Drop a call still waiting for delivery.
pub fn cancel_call(root: &Path, id: &str, call: &str) -> Result<(), String> {
    store::checked_id(id)?;
    let found = store::update_calls(root, id, |calls| {
        let c = calls
            .iter_mut()
            .find(|c| c.id == call && c.state == CallState::Pending)?;
        c.state = CallState::Skipped;
        c.note = "cancelled".into();
        Some(())
    })
    .map_err(|e| e.to_string())?;
    found.ok_or_else(|| "That call is no longer waiting".to_string())
}

/// Remove every call still waiting for delivery, held or not, and every
/// skipped call (`rules::clear_pending`). How many went.
pub fn clear_calls(root: &Path, id: &str) -> Result<Cleared, String> {
    store::checked_id(id)?;
    if store::load(root, id).is_none() {
        return Err("That keeper no longer exists".to_string());
    }
    let (calls, skipped) =
        store::update_calls(root, id, rules::clear_pending).map_err(|e| e.to_string())?;
    let starts = store::outbox_starts(root, id, i64::MAX);
    for entry in &starts {
        store::archive(root, id, entry, "cancelled");
    }
    Ok(Cleared {
        calls,
        starts: starts.len(),
        skipped,
    })
}

/// What a clear dropped: waiting calls, the start requests that were
/// waiting in the outbox for a free slot (kept in `outbox/cancelled/`), and
/// the skipped calls it removed from the feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cleared {
    pub calls: usize,
    pub starts: usize,
    pub skipped: usize,
}

/// Mark every result of `view` that needs the user as handled
/// (`rules::results_waiting`). How many went.
pub fn settle_waiting(root: &Path, view: &KeeperView) -> Result<usize, String> {
    let keys: Vec<String> = view
        .outcomes
        .iter()
        .flat_map(|o| {
            o.results
                .iter()
                .filter(|r| matches!(r.outcome.as_str(), "attention" | "failed"))
                .map(|r| {
                    let thing = if r.reference.is_empty() {
                        &r.title
                    } else {
                        &r.reference
                    };
                    report::settle_key(&o.call_id, &r.kind, thing)
                })
        })
        .collect();
    if keys.is_empty() {
        return Ok(0);
    }
    let n = keys.len();
    store::update_private(root, &view.keeper.id, |pv| {
        pv.settled.retain(|k| !keys.contains(k));
        pv.settled.extend(keys);
        let extra = pv.settled.len().saturating_sub(report::MAX_SETTLED);
        pv.settled.drain(..extra);
    })
    .map_err(|e| e.to_string())?;
    Ok(n)
}

/// Mark a result that needs the user as handled. `thing` is its reference,
/// else its title.
pub fn settle_result(
    root: &Path,
    id: &str,
    call: &str,
    kind: &str,
    thing: &str,
) -> Result<(), String> {
    store::checked_id(id)?;
    store::load(root, id).ok_or("That keeper no longer exists")?;
    let key = report::settle_key(call, kind, thing);
    store::update_private(root, id, |pv| {
        pv.settled.retain(|k| k != &key);
        pv.settled.push(key);
        let extra = pv.settled.len().saturating_sub(report::MAX_SETTLED);
        pv.settled.drain(..extra);
    })
    .map_err(|e| e.to_string())
}

/// Keeper `id` proposes a standing rule (`clash keeper rule`).
pub fn propose_rule(root: &Path, id: &str, text: &str, why: &str) -> Result<(), String> {
    store::checked_id(id)?;
    let k = store::load(root, id).ok_or_else(|| format!("No keeper '{id}'"))?;
    store::update_private(root, id, |pv| {
        rules::propose_rule(pv, &k, text, why, now_ms())
    })
    .map_err(|e| e.to_string())?
}

/// Your answer to a proposed rule: accepted, it joins the keeper's standing
/// rules and its charter is written again; either way the proposal goes.
pub fn answer_rule(root: &Path, id: &str, proposal: &str, accept: bool) -> Result<(), String> {
    store::checked_id(id)?;
    let pv = store::load_private(root, id);
    let Some(p) = pv.rule_proposals.iter().find(|p| p.id == proposal) else {
        return Err("That proposal is gone".into());
    };
    if accept {
        store::update(root, id, |k| rules::add_rule(k, &p.text))
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("No keeper '{id}'"))??;
    }
    store::update_private(root, id, |pv| {
        pv.rule_proposals.retain(|x| x.id != proposal)
    })
    .map_err(|e| e.to_string())
}

fn raise_for_signals(root: &Path, keepers: &[Keeper], events: &[SignalEvent], limit: u32) -> bool {
    let mut any = false;
    for ev in events {
        for k in keepers {
            for w in rules::matching_wakes(k, ev) {
                raise(
                    root,
                    k,
                    Call {
                        wake: w.id.clone(),
                        source: "signal".into(),
                        reason: ev.reason(),
                        text: rules::signal_text(&w.prompt, ev),
                        ..Default::default()
                    },
                    limit,
                );
                any = true;
            }
        }
    }
    any
}

/// Workflow signals: hand-backs the attention ledger reported (agent-driven
/// only), and rises in failing checks, open threads and open decisions since
/// the last list. Kept up to date while keepers are off, so turning them on
/// reports nothing stale.
/// Workflows are the GUI's; the TUI never lists them.
#[derive(Default)]
pub struct WorkflowWatch {
    items: Option<BTreeMap<String, ItemDigest>>,
}

impl WorkflowWatch {
    /// Whether any call was raised.
    pub fn observe(
        &mut self,
        cfg: &Config,
        items: &[WorkflowItem],
        handbacks: &[(String, String, String)],
    ) -> bool {
        let cur = rules::item_digests(items);
        let prev = self.items.replace(cur.clone());
        if !cfg.keepers.enabled {
            return false;
        }
        let mut events = prev
            .map(|p| rules::item_signals(&p, &cur))
            .unwrap_or_default();
        events.extend(
            handbacks
                .iter()
                .map(|(key, title, stage)| rules::handback_signal(cur.get(key), key, title, stage)),
        );
        if events.is_empty() {
            return false;
        }
        let root = store::root();
        let keepers = store::list(&root);
        raise_for_signals(&root, &keepers, &events, cfg.keepers.daily_calls)
    }
}

// ── The tick ─────────────────────────────────────────────────────────

/// The running row of keeper `id`, if any.
fn keeper_row<'a>(sessions: &'a [Session], id: &str) -> Option<&'a Session> {
    sessions
        .iter()
        .filter(|s| s.keeper.as_deref() == Some(id))
        .find(|s| s.is_running && matches!(s.source, SessionSource::Daemon))
}

/// A session a keeper started, running in this clash's daemon.
fn keeper_started(s: &Session) -> bool {
    s.is_running
        && matches!(s.source, SessionSource::Daemon)
        && s.keeper.is_none()
        && s.started_by
            .as_deref()
            .is_some_and(|b| b.starts_with("keeper:"))
}

/// Whether keeper `id`'s session runs outside this clash's daemon: starting
/// another would put two agents on one conversation.
fn running_elsewhere(sessions: &[Session], id: &str) -> bool {
    sessions.iter().any(|s| {
        s.is_running
            && s.keeper.as_deref() == Some(id)
            && !matches!(s.source, SessionSource::Daemon)
    })
}

/// Per-process bookkeeping, like the prompt queue.
pub struct KeeperDriver {
    sessions: Option<BTreeMap<String, SessionStatus>>,
    /// Session → since when its screen reads it at its prompt (the sleep
    /// rule's word for an agent without a readable transcript).
    screen_idle: HashMap<String, i64>,
    /// Session → when clash last sent it input (the host's record, read at
    /// the start of each tick).
    last_input: HashMap<String, i64>,
    /// Sessions kept up by a background job, already logged.
    held: HashSet<String>,
    /// Keeper id → when its session was last started.
    woken_at: HashMap<String, i64>,
    last_schedule: i64,
    /// `<keeper>/<wake>` → when that wake was last polled.
    last_poll: HashMap<String, i64>,
    owner_logged: bool,
    notify: Notify,
}

impl KeeperDriver {
    pub fn new(notify: Notify) -> Self {
        Self {
            sessions: None,
            screen_idle: HashMap::new(),
            last_input: HashMap::new(),
            held: HashSet::new(),
            woken_at: HashMap::new(),
            last_schedule: 0,
            last_poll: HashMap::new(),
            owner_logged: false,
            notify,
        }
    }

    /// Run after each session refresh, once the follow-up queue has made its
    /// own deliveries (`delivered_now`): session signals, schedules, polls,
    /// delivery of the oldest pending call per keeper, the outbox, and sleep.
    /// Whether anything changed.
    pub async fn tick<H: KeeperHost>(
        &mut self,
        host: &mut H,
        cfg: &Config,
        sessions: &[Session],
        prev_status: &HashMap<String, SessionStatus>,
        delivered_now: &HashSet<String>,
    ) -> bool {
        let cur: BTreeMap<String, SessionStatus> =
            sessions.iter().map(|s| (s.id.clone(), s.status)).collect();
        let prev = self.sessions.replace(cur);
        let root = store::root();
        let keepers = if cfg.keepers.enabled {
            store::list(&root)
        } else {
            Vec::new()
        };
        if keepers.is_empty() {
            // Nobody listens: the hook script stops recording.
            store::set_events_on(&store::events_dir(), false);
            return false;
        }
        if !store::claim_owner(&root) {
            if !self.owner_logged {
                self.owner_logged = true;
                tracing::info!("keepers: another clash runs them; this one leaves them be");
            }
            return false;
        }
        let now = now_ms();
        let limit = cfg.keepers.daily_calls;
        let mut dirty = false;
        self.maybe_poll(cfg, &keepers, now);
        for sid in delivered_now {
            host.note_input(sid, now);
        }
        self.last_input = host.inputs();

        if let Some(prev) = prev {
            let events = rules::session_signals(&prev, sessions);
            dirty |= raise_for_signals(&root, &keepers, &events, limit);
        }
        let mut reg = None;
        dirty |= drain_inboxes(&root, &keepers, &mut reg, sessions, limit, now);
        dirty |= tail_hooks(
            &root,
            &store::events_dir(),
            &keepers,
            &mut reg,
            sessions,
            limit,
            now,
        );

        if now - self.last_schedule >= SCHEDULE_EVERY_MS {
            self.last_schedule = now;
            for k in &keepers {
                dirty |= run_schedule(&root, k, now, limit);
            }
        }

        let mut sleep = SleepCheck {
            dirs: crate::infrastructure::activity::TranscriptDirs::from_config(cfg),
            reg: &mut reg,
            now,
            delay: sleep_delay(cfg),
        };
        for k in &keepers {
            let keep = rules::keep_calls(k, cfg.keepers.keep_calls);
            let mut calls = store::load_calls(&root, &k.id);
            if calls.len() > keep {
                let _ = store::update_calls(&root, &k.id, |c| rules::trim_calls(c, keep));
                rules::trim_calls(&mut calls, keep);
            }
            let row = keeper_row(sessions, &k.id);
            if let Some(call) = rules::next_deliverable(k, &calls).cloned() {
                match row {
                    Some(row) => {
                        let busy = delivered_now.contains(&row.id) || host.queued(&row.id) > 0;
                        let ready = crate::application::prompt_queue::is_ready(
                            prev_status.get(&row.id).copied(),
                            row,
                        );
                        if ready && !busy {
                            let text = prompt_for(&root, cfg, k, &call, sessions, now);
                            let bytes = crate::application::prompt_queue::pty_paste(&text);
                            // A follow-up ahead of it (`Ok(false)`): the call waits.
                            match host.deliver_call(&row.id, &bytes).await {
                                Ok(true) => {
                                    host.note_input(&row.id, now);
                                    self.last_input.insert(row.id.clone(), now);
                                    settle(&root, &k.id, &call.id, CallState::Sent, "");
                                    dirty = true;
                                }
                                Ok(false) => {}
                                Err(e) => {
                                    settle(
                                        &root,
                                        &k.id,
                                        &call.id,
                                        CallState::Skipped,
                                        &format!("not delivered: {e}"),
                                    );
                                    dirty = true;
                                }
                            }
                        }
                    }
                    // Its session runs in another clash: the call waits for it.
                    None if running_elsewhere(sessions, &k.id) => {}
                    None => {
                        let recently = self
                            .woken_at
                            .get(&k.id)
                            .is_some_and(|t| now - t < WAKE_GRACE_MS);
                        if !recently {
                            self.woken_at.insert(k.id.clone(), now);
                            let text = prompt_for(&root, cfg, k, &call, sessions, now);
                            match wake(host, &root, k, &text).await {
                                Ok(()) => settle(&root, &k.id, &call.id, CallState::Sent, ""),
                                Err(e) => {
                                    tracing::warn!("keeper {}: not woken: {}", k.id, e);
                                    settle(&root, &k.id, &call.id, CallState::Skipped, &e)
                                }
                            }
                            dirty = true;
                        }
                    }
                }
            }
            dirty |= drain_outbox(host, cfg, k, &root, sessions, now).await;
            dirty |= self.maybe_sleep(host, k, row, &calls, &mut sleep).await;
        }
        dirty |= self.stash_finished_starts(host, sessions, &mut sleep).await;
        let live: HashSet<&str> = sessions
            .iter()
            .filter(|s| s.is_running)
            .map(|s| s.id.as_str())
            .collect();
        self.screen_idle
            .retain(|sid, _| live.contains(sid.as_str()));
        self.last_input.retain(|sid, _| live.contains(sid.as_str()));
        self.held.retain(|sid| live.contains(sid.as_str()));
        dirty
    }

    /// Stash each session a keeper started once it is settled
    /// (`rules::settled_since`) for the delay, nothing queued and no terminal
    /// open on it. Its record and result stay; Open resumes it.
    async fn stash_finished_starts<H: KeeperHost>(
        &mut self,
        host: &mut H,
        sessions: &[Session],
        sleep: &mut SleepCheck<'_>,
    ) -> bool {
        let mut dirty = false;
        for s in sessions.iter().filter(|s| keeper_started(s)) {
            let settled = self.settled(s, sleep);
            let pending = host.queued(&s.id) > 0;
            let attached = host.attached(&s.id).await;
            if !rules::should_sleep(settled, sleep.now, sleep.delay, pending, attached) {
                continue;
            }
            host.kill(&s.id).await;
            hooks::write_session_status(&s.id, "idle");
            self.screen_idle.remove(&s.id);
            tracing::info!(
                "{}: started session {} done, stashed",
                s.started_by.as_deref().unwrap_or_default(),
                s.name.as_deref().unwrap_or(&s.id)
            );
            dirty = true;
        }
        dirty
    }

    /// Stash `k`'s session once its run is over — settled for the delay —
    /// with nothing to deliver and no terminal open on it.
    async fn maybe_sleep<H: KeeperHost>(
        &mut self,
        host: &mut H,
        k: &Keeper,
        row: Option<&Session>,
        calls: &[Call],
        sleep: &mut SleepCheck<'_>,
    ) -> bool {
        let Some(row) = row else {
            return false;
        };
        let settled = self.settled(row, sleep);
        let pending = rules::next_deliverable(k, calls).is_some() || host.queued(&row.id) > 0;
        let attached = host.attached(&row.id).await;
        if !rules::should_sleep(settled, sleep.now, sleep.delay, pending, attached) {
            return false;
        }
        host.kill(&row.id).await;
        hooks::write_session_status(&row.id, "idle");
        self.screen_idle.remove(&row.id);
        tracing::info!("keeper {}: idle, stashed", k.id);
        true
    }

    /// Since when `s` has had nothing in flight (`rules::settled_since`),
    /// read from its transcript where it says (`Harness::work_in_transcript`),
    /// else its screen.
    fn settled(&mut self, s: &Session, sleep: &mut SleepCheck<'_>) -> Option<i64> {
        let screen = if s.status == SessionStatus::Waiting {
            Some(*self.screen_idle.entry(s.id.clone()).or_insert(sleep.now))
        } else {
            self.screen_idle.remove(&s.id);
            None
        };
        let transcript = if crate::application::harness::of(s.agent).work_in_transcript() {
            let ids = crate::application::registry::session_aliases(loaded(sleep.reg), &s.id);
            let cwd = s.cwd.as_deref().unwrap_or(&s.project_path);
            crate::infrastructure::activity::latest_transcript(&sleep.dirs, s.agent, cwd, &ids)
                .and_then(|p| crate::infrastructure::session_work::read(&p))
        } else {
            None
        };
        let last_input = self.last_input.get(&s.id).copied().unwrap_or(0);
        let settled = rules::settled_since(
            s.status,
            s.teammates,
            transcript.as_ref().map(|(w, at)| (w, *at)),
            s.spawned_at,
            last_input,
            screen,
        );
        let jobs = transcript
            .as_ref()
            .filter(|(w, _)| !w.turn_open)
            .map(|(w, _)| w.running(s.spawned_at))
            .unwrap_or_default();
        if jobs.is_empty() {
            self.held.remove(&s.id);
        } else if self.held.insert(s.id.clone()) {
            let what: Vec<&str> = jobs.iter().map(|j| j.tool.as_str()).collect();
            tracing::info!(
                "keepers: {} is done but still runs {} in the background; it stays up until that ends",
                s.name.as_deref().unwrap_or(&s.id),
                what.join(", ")
            );
        }
        settled
    }

    /// Start the GitHub, notifications and tracker polls when they are due and none is
    /// running. They run on the blocking pool and report through `notify`.
    /// Poll every outside wake whose own interval has passed.
    fn maybe_poll(&mut self, cfg: &Config, keepers: &[Keeper], now: i64) {
        let key = |k: &Keeper, w: &Wake| format!("{}/{}", k.id, w.id);
        let mut due: Vec<(Keeper, Vec<String>)> = Vec::new();
        let mut live = Vec::new();
        for k in keepers.iter().filter(|k| !k.paused) {
            let mut ids = Vec::new();
            for w in k.wakes.iter().filter(|w| w.enabled) {
                let Some(every) = rules::poll_every(&w.on) else {
                    continue;
                };
                let key = key(k, w);
                let last = self.last_poll.get(&key).copied().unwrap_or(0);
                if now - last >= i64::from(every) * 60_000 {
                    ids.push(w.id.clone());
                }
                live.push(key);
            }
            if !ids.is_empty() {
                due.push((k.clone(), ids));
            }
        }
        self.last_poll.retain(|k, _| live.contains(k));
        if due.is_empty() || POLLING.swap(true, Ordering::SeqCst) {
            return;
        }
        for (k, ids) in &due {
            for id in ids {
                self.last_poll.insert(format!("{}/{id}", k.id), now);
            }
        }
        let cfg = cfg.clone();
        let notify = self.notify.clone();
        tokio::task::spawn_blocking(move || {
            let root = store::root();
            let mut any = false;
            for (k, ids) in &due {
                any |= poll_keeper(&root, k, ids, &cfg, now_ms());
            }
            POLLING.store(false, Ordering::SeqCst);
            if any {
                notify();
            }
        });
    }
}

/// Fire, miss or seed `k`'s scheduled wakes. Paused keepers advance their
/// clocks without recording anything, so resuming one fires nothing stale;
/// a wake whose last call is still undelivered advances without adding one.
fn run_schedule(root: &Path, k: &Keeper, now: i64, limit: u32) -> bool {
    let mut st = store::load_state(root, &k.id);
    let before = st.clone();
    rules::align_clocks(&k.wakes, &mut st);
    let calls = store::load_calls(root, &k.id);
    let mut raised = false;
    for w in k.wakes.iter().filter(|w| w.enabled) {
        let last = st.last_fired.get(&w.id).map(|t| moment(*t));
        match rules::wake_tick(&w.on, last, moment(now)) {
            Tick::Wait => {}
            Tick::Seed => {
                st.last_fired.insert(w.id.clone(), now);
            }
            Tick::Fire => {
                st.last_fired.insert(w.id.clone(), now);
                if !k.paused && !rules::wake_waiting(&calls, &w.id) {
                    let (source, text) = match &w.on {
                        WakeOn::Slack {
                            channels,
                            from,
                            apps,
                            ..
                        } => {
                            let since = last.map_or_else(
                                || "the last check".to_string(),
                                |t| rules::when_label(t.local, local(now)),
                            );
                            let text = rules::slack_check_text(
                                &k.name, &k.id, channels, from, apps, &since, &w.prompt,
                            );
                            ("slack", text)
                        }
                        _ => ("schedule", w.prompt.clone()),
                    };
                    raise(
                        root,
                        k,
                        Call {
                            wake: w.id.clone(),
                            source: source.into(),
                            reason: rules::describe_wake(&w.on),
                            text,
                            ..Default::default()
                        },
                        limit,
                    );
                    raised = true;
                }
            }
            Tick::Missed { due } => {
                st.last_fired.insert(w.id.clone(), now);
                if !k.paused {
                    let missed = Call {
                        id: uuid::Uuid::now_v7().to_string(),
                        at: now,
                        wake: w.id.clone(),
                        source: "schedule".into(),
                        reason: rules::describe_wake(&w.on),
                        state: CallState::Missed,
                        note: format!("due {} while clash was not running", due.format("%a %H:%M")),
                        ..Default::default()
                    };
                    let _ =
                        store::update_calls(root, &k.id, |calls| rules::push_call(calls, missed));
                    raised = true;
                }
            }
        }
    }
    if st != before {
        if let Err(e) = store::save_state(root, &k.id, &st) {
            tracing::warn!("keeper {}: state not saved: {}", k.id, e);
        }
    }
    raised
}

fn slack_by(cfg: &Config) -> rules::SlackBy {
    rules::SlackBy::from_config(&cfg.chat.slack.via, &cfg.chat.slack.skill)
}

/// Where `call`'s answer goes, from its route and the Slack setting.
fn reply_way(root: &Path, cfg: &Config, k: &Keeper, call: &Call) -> rules::ReplyWay {
    let pv = store::load_private(root, &k.id);
    rules::reply_way(call, pv.routes.get(&call.id), &k.report, &slack_by(cfg))
}

fn prompt_for(
    root: &Path,
    cfg: &Config,
    k: &Keeper,
    call: &Call,
    sessions: &[Session],
    now: i64,
) -> String {
    let home = store::home(root, &k.id);
    let teams = team_choices(cfg, k);
    let ctx = rules::CallContext {
        teams: teams.as_deref(),
        in_progress: in_progress(root, k, sessions, now),
        notebook_bytes: store::notebook_bytes(root, &k.id),
    };
    rules::call_prompt(
        k,
        &home.to_string_lossy(),
        &store::charter_stamp(root, &k.id),
        call,
        &reply_way(root, cfg, k, call),
        &local(now).format("%a %H:%M").to_string(),
        &ctx,
    )
}

/// The work `k` already handed off, for its next call: its started sessions
/// still working and its start requests still waiting for a slot.
fn in_progress(root: &Path, k: &Keeper, sessions: &[Session], now: i64) -> Option<String> {
    let started = store::load_private(root, &k.id).started;
    let working = bus::working_starts(&started, &liveness(sessions), now);
    let waiting: Vec<String> = store::outbox_starts(root, &k.id, i64::MAX)
        .into_iter()
        .filter_map(|e| {
            let req = bus::parse_start(&e.text).ok()?;
            Some(bus::started_name(k, &req, &e.name))
        })
        .collect();
    bus::in_progress_text(&working, &waiting, now)
}

/// The team presets `k` may start: every preset while teams are on
/// and it may start sessions, `None` otherwise.
fn team_choices(cfg: &Config, k: &Keeper) -> Option<Vec<bus::TeamChoice>> {
    (cfg.teams.enabled && k.may_start).then(|| {
        teams::list(&teams::root())
            .into_iter()
            .map(|p| bus::TeamChoice {
                id: p.id,
                about: p.about,
                roles: p.roles.into_iter().map(|r| r.name).collect(),
            })
            .collect()
    })
}

/// Start `k`'s session with `prompt` as its first input: resume its
/// conversation when the registry still knows it, otherwise a new one under
/// a fresh id (a keeper whose session was killed starts over).
async fn wake<H: KeeperHost>(
    host: &mut H,
    root: &Path,
    k: &Keeper,
    prompt: &str,
) -> Result<(), String> {
    let kind = AgentKind::parse(&k.agent);
    let agents = host.agents();
    let bin = agents.bin(kind);
    if !agent::bin_available(&bin) {
        return Err(format!("{} not found ({bin})", kind.as_str()));
    }
    if !Path::new(&k.cwd).is_dir() {
        return Err(format!("{} is not a folder", k.cwd));
    }
    let reg = registry::load();
    let known = !k.session_id.is_empty()
        && registry::entry_for(&reg, &k.session_id)
            .is_some_and(|(_, e)| rules::resumes(k, e.keeper.as_deref(), e.agent, &e.cwd));
    let (sid, launch) = if known {
        let sid = k.session_id.clone();
        let launch = host.relaunch(&reg, &sid, &k.cwd);
        (sid, launch)
    } else {
        let sid = uuid::Uuid::now_v7().to_string();
        // Onto the keeper as it is now: a pause or an edit made during this
        // tick is not undone by the copy the tick started with.
        store::update(root, &k.id, |cur| cur.session_id = sid.clone())
            .map_err(|e| e.to_string())?
            .ok_or("That keeper no longer exists")?;
        registry::register_keeper(&sid, &k.name, &k.cwd, kind, &k.id);
        hooks::save_session_name(&sid, &k.name, Some(&k.cwd));
        let launch = agents.with_keeper(kind, agents.fresh(kind, &sid, &k.cwd), k, root);
        (sid, launch)
    };
    hooks::write_session_status(&sid, "starting");
    let mut launch = launch;
    launch.args = crate::application::harness::of(kind).with_prompt(launch.args, prompt);
    host.start(&sid, launch, &k.cwd, &k.name)
        .await
        .map_err(|e| format!("Failed to spawn session: {e}"))
}

// ── Outbox ───────────────────────────────────────────────────────────

/// Post the keeper's settled replies and file its proposed items.
async fn drain_outbox<H: KeeperHost>(
    host: &mut H,
    cfg: &Config,
    k: &Keeper,
    root: &Path,
    sessions: &[Session],
    now: i64,
) -> bool {
    let replies = store::outbox_replies(root, &k.id, now);
    let items = store::outbox_items(root, &k.id, now);
    let tells = store::outbox_tells(root, &k.id, now);
    let mut starts = store::outbox_starts(root, &k.id, now);
    // A request waiting for a free slot goes before a newer one.
    starts.sort_by_key(|e| e.modified);
    let mut any = false;
    for entry in replies {
        post_one(host, cfg, k, root, entry).await;
        any = true;
    }
    for entry in items {
        any |= file_proposal(host, k, root, entry, now);
    }
    for entry in tells {
        tell_one(host, k, root, sessions, entry, now);
        any = true;
    }
    if !starts.is_empty() {
        let started = store::load_private(root, &k.id).started;
        let mut busy = bus::busy_starts(&started, &liveness(sessions), now);
        for entry in starts {
            any |= start_one(host, k, root, entry, &mut busy, now).await;
        }
    }
    store::prune_reports(root, &k.id, rules::keep_calls(k, cfg.keepers.keep_calls));
    let out = store::outbox(root, &k.id);
    for dir in ["items", "tell", "start"] {
        store::expire_refusals(&out.join(dir), now, bus::REFUSED_TTL_MS);
    }
    any
}

async fn post_one<H: KeeperHost>(
    host: &mut H,
    cfg: &Config,
    k: &Keeper,
    root: &Path,
    entry: store::OutboxEntry,
) {
    let Some(call) = store::load_calls(root, &k.id)
        .into_iter()
        .find(|c| c.id == entry.name)
    else {
        tracing::warn!("keeper {}: outbox/{}.md names no call", k.id, entry.name);
        store::archive(root, &k.id, &entry, "failed");
        return;
    };
    if call.replied.starts_with("posted") {
        store::archive(root, &k.id, &entry, "sent");
        return;
    }
    // What happened goes onto the call as it is then, by id: never a copy
    // held across the post, which would erase calls raised meanwhile.
    let record = |replied: String, folder: &str| {
        let _ = store::update_calls(root, &k.id, |calls| {
            if let Some(c) = calls.iter_mut().find(|c| c.id == entry.name) {
                c.replied_at = now_ms();
                c.replied = replied;
            }
        });
        store::archive(root, &k.id, &entry, folder);
    };
    if let rules::ReplyWay::Yourself { .. } = reply_way(root, cfg, k, &call) {
        return record("posted by the keeper".into(), "sent");
    }
    let route = store::load_private(root, &k.id)
        .routes
        .get(&entry.name)
        .cloned();
    if let Some(Route::Session { sid, name }) = &route {
        let result = if entry.text.trim().is_empty() {
            Err("the reply is empty".to_string())
        } else {
            host.queue_prompt(sid, &bus::reply_text(&k.name, &entry.text))
        };
        let to = if name.is_empty() { sid } else { name };
        return match result {
            Ok(()) => record(format!("posted: queued into {to}"), "sent"),
            Err(e) => record(format!("not posted: {e}"), "failed"),
        };
    }
    let (cfg2, k2, text) = (cfg.clone(), k.clone(), entry.text.clone());
    let result = tokio::task::spawn_blocking(move || post_reply(&cfg2, &k2, route, &text))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    match result {
        Ok(()) => record("posted".into(), "sent"),
        Err(e) => {
            tracing::warn!("keeper {}: reply not posted: {}", k.id, e);
            record(format!("not posted: {e}"), "failed")
        }
    }
}

/// The repositories `k`'s GitHub wakes watch — the only ones a reply may
/// reach.
fn github_repos(k: &Keeper) -> Vec<String> {
    k.wakes
        .iter()
        .filter_map(|w| match &w.on {
            WakeOn::Github { repos, .. } => Some(repos.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn plain_reply(text: &str, name: &str) -> String {
    format!("{}\n\n— 🤖 {name}, a clash keeper", text.trim())
}

/// Blocking: post `text` where the call's route (or, for calls nothing
/// outside asked, the keeper's `report`) says. Slack goes through the
/// webhook: replies the keeper posts itself never reach here.
fn post_reply(cfg: &Config, k: &Keeper, route: Option<Route>, text: &str) -> Result<(), String> {
    use crate::infrastructure::webhook::{self, WebhookKind};
    use crate::infrastructure::{gh, jira, linear};
    let slack = || {
        let url = cfg.chat.slack.webhook.trim();
        if url.is_empty() {
            return Err("no Slack webhook is configured (chat.slack.webhook)".to_string());
        }
        webhook::send(WebhookKind::Slack, url, &plain_reply(text, &k.name)).map(|_| ())
    };
    if text.trim().is_empty() {
        return Err("the reply is empty".into());
    }
    match route {
        Some(Route::Github { api }) => {
            if !ingress::valid_github_api(&api, &github_repos(k)) {
                return Err(format!("{api} is not a repository this keeper watches"));
            }
            gh::api_post_comment(&api, &ingress::reply_markdown(text, &k.name, &k.id))
                .map_err(|e| e.to_string())
        }
        Some(Route::Linear { key }) => linear::post_comment(
            &cfg.trackers.linear.api_key,
            &key,
            &plain_reply(text, &k.name),
        )
        .map(|_| ()),
        Some(Route::Jira { key }) => {
            let (base, email, token) = jira_auth(cfg).ok_or("Jira is not configured")?;
            jira::post_comment(&base, &email, &token, &key, &plain_reply(text, &k.name)).map(|_| ())
        }
        Some(Route::Slack { .. }) => slack(),
        Some(Route::Session { .. }) => Err("a session reply is queued, not posted".into()),
        None => match k.report.split_once(':') {
            Some(("slack", _)) => slack(),
            _ if k.report == "chat" => {
                let c = &cfg.chat;
                let (kind, url) = if !c.slack.webhook.trim().is_empty() {
                    (WebhookKind::Slack, c.slack.webhook.clone())
                } else if !c.discord.webhook.trim().is_empty() {
                    (WebhookKind::Discord, c.discord.webhook.clone())
                } else {
                    return Err("no chat webhook is configured".into());
                };
                webhook::send(kind, &url, &plain_reply(text, &k.name)).map(|_| ())
            }
            _ => Err("this call has nowhere to reply to".into()),
        },
    }
}

fn jira_auth(cfg: &Config) -> Option<(String, String, String)> {
    let t = &cfg.trackers.jira;
    let base = crate::application::trackers::jira_template(&t.site)
        .map(|tpl| tpl.trim_end_matches("/browse/{key}").to_string())?;
    (!base.is_empty() && !t.email.trim().is_empty() && !t.api_token.trim().is_empty())
        .then(|| (base, t.email.clone(), t.api_token.clone()))
}

/// A proposed workflow item becomes a draft — nothing starts until the
/// human does. Whether it was handled (filed or refused).
fn file_proposal<H: KeeperHost>(
    host: &H,
    k: &Keeper,
    root: &Path,
    entry: store::OutboxEntry,
    now: i64,
) -> bool {
    let pv = store::load_private(root, &k.id);
    let checked = (|| {
        if !k.propose {
            return Err("this keeper may not propose workflow items".to_string());
        }
        if !rules::may_propose(&pv.proposed, day_start(now)) {
            return Err(format!(
                "{} proposals a day at most",
                rules::MAX_PROPOSALS_A_DAY
            ));
        }
        let p = rules::parse_proposal(&entry.text)?;
        if !p.repo.is_empty() && !Path::new(&p.repo).is_dir() {
            return Err(format!("{} is not a folder", p.repo));
        }
        Ok(p)
    })();
    let outcome = match checked {
        Ok(p) => match host.propose(k, &p) {
            None => return false,
            Some(r) => r,
        },
        Err(e) => Err(e),
    };
    match outcome {
        Ok(key) => {
            tracing::info!("keeper {}: proposed workflow item {}", k.id, key);
            let _ = store::update_private(root, &k.id, |pv| {
                pv.proposed.push(now);
                pv.proposed.retain(|t| now - t < 7 * 86_400_000);
            });
            store::archive(root, &k.id, &entry, "sent");
        }
        Err(e) => {
            tracing::warn!("keeper {}: proposal {} refused: {}", k.id, entry.name, e);
            let _ = std::fs::write(
                store::outbox(root, &k.id).join(format!("items/{}.refused.txt", entry.name)),
                &e,
            );
            store::archive(root, &k.id, &entry, "failed");
        }
    }
    true
}

// ── Polls ────────────────────────────────────────────────────────────

/// Blocking: one keeper's outside polls, `due` being wake ids. A paused
/// keeper polls nothing (`maybe_poll`); `set_pause` makes its first poll
/// after a resume a baseline.
fn poll_keeper(root: &Path, k: &Keeper, due: &[String], cfg: &Config, now: i64) -> bool {
    let mut raised = false;
    let limit = cfg.keepers.daily_calls;
    for w in k.wakes.iter().filter(|w| w.enabled && due.contains(&w.id)) {
        match &w.on {
            WakeOn::Github { repos, from, .. } => {
                for repo in repos {
                    for review in [false, true] {
                        raised |= poll_github(root, k, w, repo, from, review, limit, now);
                    }
                }
            }
            WakeOn::GithubNotifications { reasons, repos, .. } => {
                raised |= poll_notifications(root, k, w, reasons, repos, limit, now);
            }
            WakeOn::Tracker { tracker, label, .. } => {
                raised |= poll_tracker(root, k, w, tracker, label, cfg, limit, now);
            }
            _ => {}
        }
    }
    raised
}

/// Mark `key` polled at `now` and `ids` seen: the ones never seen before.
/// Under the keeper's lock, so no other writer's change is lost and no
/// request is raised twice.
fn mark_seen(root: &Path, k: &Keeper, key: &str, ids: &[String], now: i64) -> Vec<String> {
    let marked = store::update_private(root, &k.id, |pv| {
        let first = !pv.polled.contains_key(key);
        pv.polled.insert(key.to_string(), now);
        ingress::fresh(pv.seen.entry(key.to_string()).or_default(), ids, first)
    });
    marked.unwrap_or_else(|e| {
        tracing::warn!("keeper {}: private state not saved: {}", k.id, e);
        Vec::new()
    })
}

/// Raise `call` with the route its reply takes. The route is saved first: a
/// call is delivered as soon as it is pending, and its prompt says where to
/// reply.
fn raise_routed(root: &Path, k: &Keeper, mut call: Call, route: Route, limit: u32) {
    call.id = uuid::Uuid::now_v7().to_string();
    let saved = store::update_private(root, &k.id, |pv| {
        pv.routes.insert(call.id.clone(), route);
        trim_routes(pv);
    });
    if let Err(e) = saved {
        tracing::warn!("keeper {}: reply route not saved: {}", k.id, e);
    }
    raise(root, k, call, limit);
}

#[allow(clippy::too_many_arguments)]
fn poll_github(
    root: &Path,
    k: &Keeper,
    w: &Wake,
    repo: &str,
    from: &[String],
    review: bool,
    limit: u32,
    now: i64,
) -> bool {
    let key = format!(
        "{}:{repo}:{}",
        w.id,
        if review { "review" } else { "issue" }
    );
    let last = store::load_private(root, &k.id).polled.get(&key).copied();
    let since = last.unwrap_or(now) - POLL_OVERLAP_MS;
    let path = format!(
        "repos/{repo}/{}/comments?since={}&sort=updated&direction=desc&per_page=100",
        if review { "pulls" } else { "issues" },
        ingress::iso_utc(since)
    );
    let json = match crate::infrastructure::gh::api_get(&path) {
        Ok(j) => j,
        Err(e) => {
            tracing::warn!("keeper {}: polling {repo} failed: {}", k.id, e);
            return false;
        }
    };
    let asks = ingress::github_asks(&json, repo, &k.id, review);
    let ids: Vec<String> = asks.iter().map(|a| a.id.clone()).collect();
    let new = mark_seen(root, k, &key, &ids, now);
    let home = dirs::home_dir().unwrap_or_default();
    let viewer = crate::infrastructure::gh::viewer_login(&home);
    let mut raised = false;
    for a in asks.into_iter().filter(|a| new.contains(&a.id)) {
        let call = Call {
            wake: w.id.clone(),
            source: "github".into(),
            from: a.login.clone(),
            reason: format!("/keeper on {}", a.place),
            text: ingress::request_text(
                &w.prompt,
                &format!("from @{} on GitHub, {}", a.login, a.url),
                &a.text,
            ),
            reply_to: a.place.clone(),
            ..Default::default()
        };
        raised = true;
        if !ingress::github_allowed(from, viewer.as_deref(), &a.login) {
            refuse(root, k, call, &format!("@{} may not call it", a.login));
            continue;
        }
        raise_routed(root, k, call, Route::Github { api: a.api }, limit);
    }
    raised
}

/// Who opened the pull request or issue at `api`. Kept for the life of the
/// process (an author never changes), so a thread costs one lookup; a failed
/// lookup is not kept.
fn subject_author(api: &str) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static AUTHORS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
    if let Some(a) = AUTHORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|m| m.get(api))
    {
        return Some(a.clone());
    }
    let author = crate::infrastructure::gh::api_get(api)
        .ok()
        .and_then(|j| ingress::subject_author(&j))?;
    let mut held = AUTHORS.lock().unwrap_or_else(|e| e.into_inner());
    let map = held.get_or_insert_with(HashMap::new);
    if map.len() >= 4096 {
        map.clear();
    }
    map.insert(api.to_string(), author.clone());
    Some(author)
}

/// Read-only: `all=true` keeps a thread you already read on GitHub, and
/// nothing is marked read. A call has no route; it answers by the keeper's report.
fn poll_notifications(
    root: &Path,
    k: &Keeper,
    w: &Wake,
    reasons: &[String],
    repos: &[String],
    limit: u32,
    now: i64,
) -> bool {
    let key = format!("{}:notifications", w.id);
    let last = store::load_private(root, &k.id).polled.get(&key).copied();
    let since = last.unwrap_or(now) - POLL_OVERLAP_MS;
    let path = format!(
        "notifications?all=true&since={}&per_page=50",
        ingress::iso_utc(since)
    );
    let json = match crate::infrastructure::gh::api_get(&path) {
        Ok(j) => j,
        Err(e) => {
            tracing::warn!("keeper {}: polling notifications failed: {}", k.id, e);
            return false;
        }
    };
    let viewer = if reasons.iter().any(|r| r == "author") {
        crate::infrastructure::gh::viewer_login(&dirs::home_dir().unwrap_or_default())
    } else {
        None
    };
    let notices: Vec<_> = ingress::github_notices(&json, repos)
        .into_iter()
        .filter_map(|n| {
            let yours = ingress::needs_author(&n, reasons)
                && viewer
                    .as_deref()
                    .zip(subject_author(&n.api))
                    .is_some_and(|(v, a)| v.eq_ignore_ascii_case(&a));
            ingress::notice_wanted(n, reasons, yours)
        })
        .collect();
    let ids: Vec<String> = notices.iter().map(|n| n.id.clone()).collect();
    let new = mark_seen(root, k, &key, &ids, now);
    let mut raised = false;
    for n in notices.into_iter().filter(|n| new.contains(&n.id)) {
        let call = Call {
            wake: w.id.clone(),
            source: "github".into(),
            reason: format!("{} in {}", n.reason.replace('_', " "), n.repo),
            text: ingress::notice_text(&w.prompt, &n),
            ..Default::default()
        };
        raise(root, k, call, limit);
        raised = true;
    }
    raised
}

#[allow(clippy::too_many_arguments)]
fn poll_tracker(
    root: &Path,
    k: &Keeper,
    w: &Wake,
    tracker: &str,
    label: &str,
    cfg: &Config,
    limit: u32,
    now: i64,
) -> bool {
    let key = format!("{}:{tracker}:{label}", w.id);
    let issues = match tracker {
        "linear" => {
            crate::infrastructure::linear::search_label(&cfg.trackers.linear.api_key, label)
                .and_then(|r| ingress::parse_linear_issues(&r))
        }
        "jira" => match jira_auth(cfg) {
            Some((base, email, token)) => {
                crate::infrastructure::jira::search_label(&base, &email, &token, label)
                    .and_then(|r| ingress::parse_jira_issues(&r, &base))
            }
            None => Err("Jira is not configured".into()),
        },
        _ => return false,
    };
    let issues = match issues {
        Ok(i) => i,
        Err(e) => {
            tracing::warn!("keeper {}: {tracker} poll failed: {}", k.id, e);
            return false;
        }
    };
    let ids: Vec<String> = issues.iter().map(|i| i.key.clone()).collect();
    let new = mark_seen(root, k, &key, &ids, now);
    let name = if tracker == "jira" { "Jira" } else { "Linear" };
    let mut raised = false;
    for issue in issues.into_iter().filter(|i| new.contains(&i.key)) {
        let call = Call {
            wake: w.id.clone(),
            source: tracker.to_string(),
            reason: format!("{} labelled {label}", issue.key),
            text: ingress::tracker_text(&w.prompt, tracker, label, &issue),
            reply_to: format!("{name} {}", issue.key),
            ..Default::default()
        };
        let route = if tracker == "jira" {
            Route::Jira { key: issue.key }
        } else {
            Route::Linear { key: issue.key }
        };
        raise_routed(root, k, call, route, limit);
        raised = true;
    }
    raised
}

/// Routes outlive their calls only so long: calls keep 200, so do routes.
pub fn trim_routes(pv: &mut KeeperPrivate) {
    while pv.routes.len() > rules::MAX_CALLS {
        // Call ids are uuid v7: the smallest is the oldest.
        let Some(oldest) = pv.routes.keys().next().cloned() else {
            break;
        };
        pv.routes.remove(&oldest);
    }
}

// ── Sessions and keepers ─────────────────────────────────────────────

/// One keeper as `clash keeper list` prints it.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Listing {
    pub id: String,
    pub name: String,
    pub about: String,
    pub accepts: Vec<String>,
    pub paused: bool,
    pub holding: bool,
}

/// Every keeper, for `clash keeper list`.
pub fn cli_list(root: &Path) -> Vec<Listing> {
    store::list(root)
        .into_iter()
        .map(|k| Listing {
            about: store::about(root, &k),
            id: k.id,
            name: k.name,
            accepts: k.accepts,
            paused: k.paused,
            holding: k.holding,
        })
        .collect()
}

/// `clash keeper call`: write one request to keeper `id`'s inbox, from the
/// session named by `CLASH_SESSION_ID` / `CLASH_KEEPER_ID`. Refused here
/// already when the keeper would refuse it, so the caller hears why; the
/// engine checks again when it reads the inbox. Returns the keeper's name.
pub fn cli_call(
    root: &Path,
    id: &str,
    text: &str,
    from: &str,
    session: &str,
    keeper: &str,
    limit: u32,
) -> Result<String, String> {
    store::checked_id(id)?;
    let k = store::load(root, id)
        .ok_or_else(|| format!("no keeper '{id}' (see `clash keeper list`)"))?;
    let hops = if store::valid_id(keeper) {
        bus::next_hops(&store::load_calls(root, keeper))
    } else {
        0
    };
    let req = bus::InboxRequest {
        text: text.to_string(),
        from: from.to_string(),
        session: session.to_string(),
        keeper: if store::valid_id(keeper) {
            keeper.to_string()
        } else {
            String::new()
        },
        hops,
        at: now_ms(),
    };
    let body = serde_json::to_string(&req).map_err(|e| e.to_string())?;
    let req = bus::parse_inbox(&body)?;
    let caller = classify_caller(&req, root, &registry::load(), &[]);
    bus::check_caller(&k, &caller, req.hops).map_err(|why| format!("{} refuses: {why}", k.name))?;
    // Said now: a call the tick would skip leaves its caller waiting for a
    // reply that never comes. Yours always go through.
    let probe = Call {
        source: caller.source().into(),
        ..Default::default()
    };
    rules::admit(
        &k,
        &probe,
        &store::load_calls(root, id),
        limit,
        day_start(now_ms()),
    )
    .map_err(|why| format!("{} takes no call now: {why}", k.name))?;
    store::post_inbox(root, id, &req).map_err(|e| e.to_string())?;
    Ok(k.name)
}

/// Who proposes a keeper or a team, by the registry (as for a call): the
/// session's id and a label, `you` from a terminal of yours.
pub fn proposer(root: &Path, session: &str, keeper: &str) -> (String, String) {
    let req = bus::InboxRequest {
        session: session.to_string(),
        keeper: if store::valid_id(keeper) {
            keeper.to_string()
        } else {
            String::new()
        },
        ..Default::default()
    };
    let caller = classify_caller(&req, root, &registry::load(), &[]);
    (session.to_string(), caller.label())
}

/// The registry, read on first use: most ticks find no call and no event.
type LazyRegistry = Option<HashMap<String, ClashSession>>;

fn loaded(reg: &mut LazyRegistry) -> &HashMap<String, ClashSession> {
    reg.get_or_insert_with(registry::load)
}

/// What one tick's sleep checks share.
struct SleepCheck<'a> {
    dirs: crate::infrastructure::activity::TranscriptDirs,
    reg: &'a mut LazyRegistry,
    now: i64,
    delay: Option<i64>,
}

/// Who an inbox request comes from: the registry decides, since the
/// environment a request names is the caller's own word.
fn classify_caller(
    req: &bus::InboxRequest,
    root: &Path,
    reg: &HashMap<String, ClashSession>,
    sessions: &[Session],
) -> bus::Caller {
    if req.session.is_empty() && req.keeper.is_empty() {
        return bus::Caller::You;
    }
    let shown = sessions
        .iter()
        .find(|s| s.id == req.session)
        .and_then(|s| s.name.clone());
    let entry = registry::entry_for(reg, &req.session).map(|(_, e)| e);
    let name = shown
        .or_else(|| entry.map(|e| e.name.clone()))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| short_id(&req.session, 8).to_string());
    let keeper = entry
        .and_then(|e| e.keeper.clone())
        .or_else(|| (!req.keeper.is_empty()).then(|| req.keeper.clone()));
    match keeper {
        Some(id) => bus::Caller::Keeper {
            name: store::load(root, &id).map_or(name, |k| k.name),
            id,
            sid: req.session.clone(),
        },
        None => bus::Caller::Session {
            sid: req.session.clone(),
            name,
            workflow: entry.is_some_and(|e| e.workflow),
        },
    }
}

/// Turn every keeper's inbox into calls: admitted ones become pending calls
/// that reply to the calling session; refused ones leave `<uuid>.refused.txt`.
fn drain_inboxes(
    root: &Path,
    keepers: &[Keeper],
    reg: &mut LazyRegistry,
    sessions: &[Session],
    limit: u32,
    now: i64,
) -> bool {
    let mut any = false;
    for k in keepers {
        let dir = store::inbox(root, &k.id);
        store::expire_refusals(&dir, now, bus::REFUSED_TTL_MS);
        for entry in store::inbox_requests(root, &k.id) {
            any = true;
            let outcome = bus::parse_inbox(&entry.text).and_then(|req| {
                let caller = classify_caller(&req, root, loaded(reg), sessions);
                bus::check_caller(k, &caller, req.hops)?;
                Ok((req, caller))
            });
            match outcome {
                Ok((req, caller)) => {
                    let call = bus::inbox_call(&req, &caller);
                    match caller.route() {
                        Some(route) => raise_routed(root, k, call, route, limit),
                        None => {
                            raise(root, k, call, limit);
                        }
                    }
                }
                Err(why) => {
                    tracing::info!("keeper {}: call {} refused: {}", k.id, entry.name, why);
                    let _ = crate::infrastructure::fs::atomic::write_atomic(
                        &dir.join(format!("{}.refused.txt", entry.name)),
                        why.as_bytes(),
                    );
                }
            }
            let _ = std::fs::remove_file(&entry.path);
        }
    }
    any
}

/// The session behind hook event session id `sid`: (row id, name, keeper).
fn hook_session(
    sid: &str,
    reg: &HashMap<String, ClashSession>,
    sessions: &[Session],
) -> (String, String, Option<String>) {
    let entry = registry::entry_for(reg, sid);
    let id = entry.map_or_else(|| sid.to_string(), |(key, _)| key.clone());
    let row = sessions.iter().find(|s| s.id == id || s.id == sid);
    let name = row
        .and_then(|s| s.name.clone())
        .or_else(|| entry.map(|(_, e)| e.name.clone()))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| short_id(sid, 8).to_string());
    let keeper = entry
        .and_then(|(_, e)| e.keeper.clone())
        .or_else(|| row.and_then(|s| s.keeper.clone()));
    (id, name, keeper)
}

/// Read the hook events appended since the last tick and raise a call for
/// every hook wake they match. The first read starts at the end of every
/// file, so nothing that happened before a keeper listened fires.
#[allow(clippy::too_many_arguments)]
fn tail_hooks(
    root: &Path,
    dir: &Path,
    keepers: &[Keeper],
    reg: &mut LazyRegistry,
    sessions: &[Session],
    limit: u32,
    now: i64,
) -> bool {
    let wanted = bus::wants_events(keepers);
    store::set_events_on(dir, wanted);
    let mut cursor = store::load_cursor(root);
    let before = cursor.clone();
    let today = local(now).date();
    let files = store::event_files(dir);
    for (name, path) in &files {
        if bus::event_file_expired(name, today) {
            let _ = std::fs::remove_file(path);
        }
    }
    let files: Vec<_> = files
        .into_iter()
        .filter(|(name, _)| !bus::event_file_expired(name, today))
        .collect();
    cursor
        .offsets
        .retain(|n, _| files.iter().any(|(f, _)| f == n));
    let mut raised = false;
    if !wanted {
        cursor.seeded = false;
    } else if !cursor.seeded {
        for (name, path) in &files {
            cursor.offsets.insert(name.clone(), store::file_len(path));
        }
        cursor.seeded = true;
    } else {
        for (name, path) in &files {
            let offset = cursor.offsets.get(name).copied().unwrap_or(0);
            let (lines, next) = store::read_lines_from(path, offset);
            cursor.offsets.insert(name.clone(), next);
            for ev in lines.iter().filter_map(|l| bus::parse_event_line(l)) {
                if !bus::event_is_fresh(&ev, now) {
                    continue;
                }
                let (sid, session_name, keeper) = hook_session(&ev.sid, loaded(reg), sessions);
                if keeper.is_some() {
                    continue;
                }
                for k in keepers.iter().filter(|k| !k.paused) {
                    if k.session_id == sid || k.session_id == ev.sid {
                        continue;
                    }
                    for w in k.wakes.iter().filter(|w| w.enabled) {
                        if !bus::hook_matches(&w.on, &ev) {
                            continue;
                        }
                        let key = bus::debounce_key(&k.id, &w.id, &sid);
                        if !bus::debounce(&mut cursor.fired, &key, now) {
                            continue;
                        }
                        raise(
                            root,
                            k,
                            Call {
                                wake: w.id.clone(),
                                source: "hook".into(),
                                reason: bus::hook_reason(&ev, &session_name),
                                text: bus::hook_text(&w.prompt, &ev, &session_name),
                                ..Default::default()
                            },
                            limit,
                        );
                        raised = true;
                    }
                }
            }
        }
    }
    bus::prune_debounce(&mut cursor.fired, now);
    if cursor != before {
        if let Err(e) = store::save_cursor(root, &cursor) {
            tracing::warn!("keepers: event cursor not saved: {}", e);
        }
    }
    raised
}

/// Sessions a keeper may name: every listed row that runs.
fn targets(sessions: &[Session]) -> Vec<bus::Target> {
    sessions
        .iter()
        // Only this clash's own sessions: the prompt queue delivers to no
        // other, so a tell elsewhere would read as sent and never arrive.
        .filter(|s| s.is_running && matches!(s.source, SessionSource::Daemon))
        .map(|s| bus::Target {
            sid: s.id.clone(),
            name: s.name.clone().unwrap_or_default(),
            keeper: s.keeper.clone(),
        })
        .collect()
}

/// Queue a keeper's `outbox/tell/*.json` into the session it names, or
/// refuse it.
fn tell_one<H: KeeperHost>(
    host: &mut H,
    k: &Keeper,
    root: &Path,
    sessions: &[Session],
    entry: store::OutboxEntry,
    now: i64,
) {
    let pv = store::load_private(root, &k.id);
    let calls = store::load_calls(root, &k.id);
    let all = targets(sessions);
    let outcome = bus::parse_tell(&entry.text).and_then(|t| {
        let target = bus::resolve_target(&all, &t.session)?;
        if k.session_id == target.sid {
            return Err("a keeper does not type into itself".into());
        }
        let callers = bus::recent_callers(&calls, &pv.routes, now);
        bus::tell_allowed(k, target, &callers)?;
        host.queue_prompt(&target.sid, &bus::tell_text(&k.name, &t.text))?;
        Ok(target.name.clone())
    });
    match outcome {
        Ok(name) => {
            tracing::info!("keeper {}: told {}", k.id, name);
            let _ = store::update_private(root, &k.id, |pv| {
                pv.tells.push(now);
                pv.tells.retain(|t| now - t < 7 * 86_400_000);
            });
            store::archive(root, &k.id, &entry, "sent");
        }
        Err(e) => {
            tracing::warn!("keeper {}: tell {} refused: {}", k.id, entry.name, e);
            store::refuse_entry(root, &k.id, &entry, &e);
        }
    }
}

/// Start the session a keeper's `outbox/start/*.json` asks for, or refuse
/// it; with `busy` sessions of its own working and no slot free, the request
/// waits where it is. Its agent and model are the keeper's, its autonomy at
/// most `auto`. Whether the request was handled.
async fn start_one<H: KeeperHost>(
    host: &mut H,
    k: &Keeper,
    root: &Path,
    entry: store::OutboxEntry,
    busy: &mut usize,
    now: i64,
) -> bool {
    let checked = bus::may_start(k)
        .and_then(|()| bus::parse_start(&entry.text))
        .and_then(|req| bus::as_setting_allows(k, req))
        .and_then(|req| {
            if Path::new(&req.cwd).is_dir() {
                Ok(req)
            } else {
                Err(format!("{} is not a folder", req.cwd))
            }
        });
    if checked.is_ok() && !bus::has_slot(k, *busy) {
        return false;
    }
    let outcome = match checked {
        Ok(req) => {
            let sid = uuid::Uuid::now_v7().to_string();
            let name = bus::started_name(k, &req, &entry.name);
            start_session(host, k, &sid, &name, &req)
                .await
                .map(|()| (sid, name))
        }
        Err(e) => Err(e),
    };
    match outcome {
        Ok((sid, name)) => {
            tracing::info!("keeper {}: started session {} ({})", k.id, name, sid);
            // Onto the state as it is after the start, not the copy read
            // before it: a poll may have written meanwhile.
            let calls = store::load_calls(root, &k.id);
            let call = rules::working_call(&calls).map_or("", |c| c.id.as_str());
            *busy += 1;
            let _ = store::update_private(root, &k.id, |pv| {
                pv.started.push(domain_started(&sid, &name, now, call));
                if pv.started.len() > bus::MAX_STARTED {
                    let extra = pv.started.len() - bus::MAX_STARTED;
                    pv.started.drain(..extra);
                }
            });
            store::archive(root, &k.id, &entry, "sent");
        }
        Err(e) => {
            tracing::warn!("keeper {}: start {} refused: {}", k.id, entry.name, e);
            store::refuse_entry(root, &k.id, &entry, &e);
        }
    }
    true
}

fn sleep_delay(cfg: &Config) -> Option<i64> {
    rules::sleep_delay_ms(cfg.keepers.sleep_after, cfg.keepers.stash_when_done)
}

fn domain_started(
    sid: &str,
    name: &str,
    at: i64,
    call: &str,
) -> crate::domain::keeper::StartedSession {
    crate::domain::keeper::StartedSession {
        sid: sid.to_string(),
        name: name.to_string(),
        at,
        call: call.to_string(),
    }
}

async fn start_session<H: KeeperHost>(
    host: &mut H,
    k: &Keeper,
    sid: &str,
    name: &str,
    req: &bus::StartRequest,
) -> Result<(), String> {
    if !req.team.is_empty() {
        return start_team(host, k, sid, name, req).await;
    }
    let kind = AgentKind::parse(&k.agent);
    let agents = host.agents();
    let bin = agents.bin(kind);
    if !agent::bin_available(&bin) {
        return Err(format!("{} not found ({bin})", kind.as_str()));
    }
    registry::register_started(sid, name, &req.cwd, kind, &format!("keeper:{}", k.id));
    hooks::save_session_name(sid, name, Some(&req.cwd));
    hooks::write_session_status(sid, "starting");
    let mut launch = agents.fresh(kind, sid, &req.cwd);
    launch
        .args
        .extend(bus::start_flags(kind, k, agents.default_model(kind)));
    launch.args = crate::application::harness::of(kind).with_prompt(
        launch.args,
        &bus::start_prompt(kind, &k.name, req, bus::works_unattended(k)),
    );
    start_or_withdraw(host, sid, launch, &req.cwd, name).await
}

/// Start session `sid`, registered just before. A start that errors may
/// still have run (the daemon's reply timed out), so it is withdrawn: killed
/// and unregistered, never left running with nothing recording it.
pub(crate) async fn start_or_withdraw<H: KeeperHost>(
    host: &mut H,
    sid: &str,
    launch: Launch,
    cwd: &str,
    name: &str,
) -> Result<(), String> {
    match host.start(sid, launch, cwd, name).await {
        Ok(()) => Ok(()),
        Err(e) => {
            host.kill(sid).await;
            registry::unregister(sid);
            Err(format!("Failed to spawn session: {e}"))
        }
    }
}

/// Start a team for a keeper (`docs/teams.md` → With the rest of clash): its
/// lead on the preset's agent, whatever the keeper's own.
async fn start_team<H: KeeperHost>(
    host: &mut H,
    k: &Keeper,
    sid: &str,
    name: &str,
    req: &bus::StartRequest,
) -> Result<(), String> {
    let agents = host.agents();
    let prepared = {
        let (agents, team, cwd) = (agents.clone(), req.team.clone(), req.cwd.clone());
        tokio::task::spawn_blocking(move || teams::prepare(&agents, &team, Some(&cwd)))
            .await
            .map_err(|e| e.to_string())??
    };
    let text = (!req.prompt.is_empty()).then_some(req.prompt.as_str());
    let lead_prompt = prepared.prompt(None, text)?;
    let how = team_runs::Begin {
        keeper: Some(k),
        ..team_runs::Begin::default()
    };
    let run = team_runs::begin(&prepared.preset, sid, &req.cwd, how)?;
    registry::register_lead(
        sid,
        name,
        &req.cwd,
        run.members[0].kind(),
        &req.team,
        Some(&format!("keeper:{}", k.id)),
    );
    hooks::save_session_name(sid, name, Some(&req.cwd));
    hooks::write_session_status(sid, "starting");
    let first = bus::team_start_prompt(&k.name, &lead_prompt, bus::works_unattended(k));
    let launch = team_runs::lead_launch(&agents, sid, &run, &first);
    let started = start_or_withdraw(host, sid, launch, &req.cwd, name).await;
    if started.is_err() {
        team_runs::discard(sid);
    }
    started
}

// ── Listing ──────────────────────────────────────────────────────────

/// When each wake fires next: as a label and in epoch ms.
fn next_fires(
    k: &Keeper,
    last_fired: &BTreeMap<String, i64>,
    now: i64,
) -> (BTreeMap<String, String>, BTreeMap<String, i64>) {
    let now = moment(now);
    let (mut labels, mut at) = (BTreeMap::new(), BTreeMap::new());
    for w in k.wakes.iter().filter(|w| w.enabled) {
        let last = last_fired.get(&w.id).map(|t| moment(*t));
        if let Some(t) = rules::next_fire(&w.on, last, now) {
            labels.insert(w.id.clone(), rules::when_label(t.local, now.local));
            at.insert(w.id.clone(), t.ms);
        }
    }
    (labels, at)
}

/// How each listed session stands, for the results that name one.
fn liveness(sessions: &[Session]) -> BTreeMap<String, report::Live> {
    sessions
        .iter()
        .filter_map(|s| {
            let live = match s.status {
                SessionStatus::Errored => report::Live::Errored,
                _ if !s.is_running => return None,
                SessionStatus::Prompting => report::Live::Blocked,
                SessionStatus::Waiting => report::Live::Idle,
                _ => report::Live::Working,
            };
            Some((s.id.clone(), live))
        })
        .collect()
}

/// Which of a keeper's calls a view carries, newest first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CallWindow<'a> {
    /// The latest [`LATEST_CALLS`]: what every refresh sends.
    Latest,
    /// Up to `limit` calls older than the one with id `before`.
    Before { before: &'a str, limit: usize },
}

/// Calls every refresh carries per keeper; older ones are paged in.
pub const LATEST_CALLS: usize = 40;
/// The most calls one page request returns.
pub const MAX_PAGE: usize = 100;

impl CallWindow<'_> {
    /// `calls` newest first, cut to this window.
    fn of(self, calls: Vec<Call>) -> Vec<Call> {
        match self {
            CallWindow::Latest => calls.into_iter().take(LATEST_CALLS).collect(),
            CallWindow::Before { before, limit } => calls
                .into_iter()
                .skip_while(|c| c.id != before)
                .skip(1)
                .take(limit.min(MAX_PAGE))
                .collect(),
        }
    }
}

/// Every keeper as a frontend lists it; `sessions` is the current session
/// list, which says how the keepers and the sessions they started stand.
pub fn list_views(
    root: &Path,
    dirs: &crate::infrastructure::activity::TranscriptDirs,
    sessions: &[Session],
) -> Vec<KeeperView> {
    let now = now_ms();
    let live = liveness(sessions);
    store::list(root)
        .into_iter()
        .map(|k| view_of(root, dirs, sessions, &live, k, now, CallWindow::Latest))
        .collect()
}

/// One keeper's view, as [`list_views`] lists it; `None` when it is gone.
pub fn view(
    root: &Path,
    dirs: &crate::infrastructure::activity::TranscriptDirs,
    sessions: &[Session],
    id: &str,
) -> Option<KeeperView> {
    let k = store::load(root, id)?;
    let live = liveness(sessions);
    Some(view_of(
        root,
        dirs,
        sessions,
        &live,
        k,
        now_ms(),
        CallWindow::Latest,
    ))
}

/// One keeper's view with an older page of its calls, their runs and what
/// they did; `None` when the keeper is gone.
pub fn calls_page(
    root: &Path,
    dirs: &crate::infrastructure::activity::TranscriptDirs,
    sessions: &[Session],
    id: &str,
    before: &str,
    limit: usize,
) -> Option<KeeperView> {
    let k = store::load(root, id)?;
    let live = liveness(sessions);
    let window = CallWindow::Before { before, limit };
    Some(view_of(root, dirs, sessions, &live, k, now_ms(), window))
}

fn view_of(
    root: &Path,
    dirs: &crate::infrastructure::activity::TranscriptDirs,
    sessions: &[Session],
    live: &BTreeMap<String, report::Live>,
    k: Keeper,
    now: i64,
    window: CallWindow<'_>,
) -> KeeperView {
    let mut calls = store::load_calls(root, &k.id);
    let calls_today = rules::calls_today(&calls, day_start(now));
    let calls_total = calls.len();
    let calls_waiting = calls
        .iter()
        .filter(|c| c.state == CallState::Pending)
        .count();
    let calls_skipped = calls
        .iter()
        .filter(|c| c.state == CallState::Skipped)
        .count();
    calls.reverse();
    let calls = window.of(calls);
    let last_fired = store::load_state(root, &k.id).last_fired;
    let (next, next_at) = next_fires(&k, &last_fired, now);
    let pv = store::load_private(root, &k.id);
    let today = day_start(now);
    let mut started = pv.started;
    started.reverse();
    let home = store::home(root, &k.id).to_string_lossy().into_owned();
    let runs = crate::infrastructure::activity::keeper_runs(dirs, &k, &home, &calls);
    let reports = store::reports(root, &k.id)
        .into_iter()
        .filter_map(|(id, (at, text))| Some((id, report::parse_report(&text, at)?)))
        .collect();
    let outcomes = report::outcomes(&report::Inputs {
        keeper_name: &k.name,
        runs: &runs,
        calls: &calls,
        running: sessions
            .iter()
            .any(|s| s.is_running && s.keeper.as_deref() == Some(k.id.as_str())),
        reports: &reports,
        started: &started,
        refused: &store::start_refusals(root, &k.id),
        followed: &crate::infrastructure::activity::started_runs(dirs, &k, &started),
        live,
        followable: crate::application::harness::of(AgentKind::parse(&k.agent)).keeps_transcript(),
        settled: &pv.settled,
        now,
    });
    let starts_running = bus::busy_starts(&started, live, now);
    KeeperView {
        rule_proposals: pv.rule_proposals,
        notebook_bytes: store::notebook_bytes(root, &k.id),
        marks: store::load_ledger(root, &k.id).marks.len(),
        about: store::about(root, &k),
        runs,
        outcomes,
        started,
        starts_running,
        starts_waiting: store::outbox_starts(root, &k.id, i64::MAX).len(),
        tells_today: bus::count_since(&pv.tells, today),
        home,
        next,
        next_at,
        last_fired,
        wakes: k
            .wakes
            .iter()
            .map(|w| rules::describe_wake(&w.on))
            .collect(),
        calls,
        calls_total,
        calls_waiting,
        calls_skipped,
        calls_today,
        keeper: k,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proposed_rule_joins_the_charter_only_when_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("keepers");
        let k = Keeper {
            id: "rr".into(),
            name: "Review requests".into(),
            cwd: "/w".into(),
            ..Default::default()
        };
        store::save(&root, &k).unwrap();
        let charter =
            || std::fs::read_to_string(store::home(&root, "rr").join("charter.md")).unwrap();
        propose_rule(&root, "rr", "Never review a draft.", "asked twice").unwrap();
        propose_rule(&root, "rr", "Skip bots.", "").unwrap();
        assert!(propose_rule(&root, "rr", "Skip bots.", "").is_err());
        assert!(propose_rule(&root, "nope", "x", "").is_err());
        assert!(
            !charter().contains("Standing rules"),
            "proposed is not a rule"
        );
        let waiting = store::load_private(&root, "rr").rule_proposals;
        assert_eq!(waiting.len(), 2);
        answer_rule(&root, "rr", &waiting[1].id, false).unwrap();
        assert!(store::load(&root, "rr").unwrap().rules.is_empty());
        answer_rule(&root, "rr", &waiting[0].id, true).unwrap();
        assert_eq!(
            store::load(&root, "rr").unwrap().rules,
            ["Never review a draft."]
        );
        assert!(charter().contains("## Standing rules\n- Never review a draft.\n"));
        assert!(store::load_private(&root, "rr").rule_proposals.is_empty());
        assert!(
            answer_rule(&root, "rr", &waiting[0].id, true).is_err(),
            "it is gone"
        );
    }

    #[test]
    fn a_call_window_is_the_latest_calls_or_the_page_after_one() {
        let calls: Vec<Call> = (0..50)
            .rev()
            .map(|i| Call {
                id: format!("c{i}"),
                ..Default::default()
            })
            .collect();
        let ids = |v: Vec<Call>| v.into_iter().map(|c| c.id).collect::<Vec<_>>();
        let latest = ids(CallWindow::Latest.of(calls.clone()));
        assert_eq!(latest.len(), LATEST_CALLS);
        assert_eq!(latest[0], "c49");
        let page = CallWindow::Before {
            before: "c10",
            limit: 3,
        };
        assert_eq!(ids(page.of(calls.clone())), ["c9", "c8", "c7"]);
        // An unknown id pages nothing rather than starting over.
        let lost = CallWindow::Before {
            before: "gone",
            limit: 3,
        };
        assert!(lost.of(calls.clone()).is_empty());
        let all = CallWindow::Before {
            before: "c49",
            limit: 10_000,
        };
        assert_eq!(all.of(calls).len(), 49);
    }

    #[test]
    fn replies_only_reach_watched_repositories() {
        let k = Keeper {
            name: "CI".into(),
            wakes: vec![Wake {
                on: WakeOn::Github {
                    repos: vec!["o/r".into()],
                    from: vec![],
                    every: 0,
                },
                ..Default::default()
            }],
            ..Default::default()
        };
        let cfg = Config::default();
        let err = post_reply(
            &cfg,
            &k,
            Some(Route::Github {
                api: "repos/x/y/issues/1/comments".into(),
            }),
            "hi",
        )
        .unwrap_err();
        assert!(err.contains("not a repository this keeper watches"));
        assert!(post_reply(&cfg, &k, None, "hi")
            .unwrap_err()
            .contains("nowhere"));
        assert!(post_reply(&cfg, &k, None, "  ")
            .unwrap_err()
            .contains("empty"));
    }

    #[test]
    fn routes_are_kept_as_long_as_calls() {
        let mut pv = KeeperPrivate::default();
        for i in 0..(rules::MAX_CALLS + 3) {
            pv.routes.insert(
                format!("{i:05}"),
                Route::Linear {
                    key: "ENG-1".into(),
                },
            );
        }
        trim_routes(&mut pv);
        assert_eq!(pv.routes.len(), rules::MAX_CALLS);
        assert!(!pv.routes.contains_key("00000"));
    }

    fn keeper(root: &Path, wakes: Vec<Wake>) -> Keeper {
        let k = rules::normalize(Keeper {
            id: "ci".into(),
            name: "CI".into(),
            cwd: "/w".into(),
            wakes,
            ..Default::default()
        })
        .unwrap();
        store::save(root, &k).unwrap();
        k
    }

    #[test]
    fn a_schedule_seeds_then_fires_and_a_pause_stays_silent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut k = keeper(
            root,
            vec![Wake {
                on: WakeOn::Every { minutes: 60 },
                prompt: "look".into(),
                ..Default::default()
            }],
        );
        let t0 = now_ms();
        assert!(
            !run_schedule(root, &k, t0, 24),
            "the first sight only seeds"
        );
        assert!(!run_schedule(root, &k, t0 + 59 * 60_000, 24));
        assert!(run_schedule(root, &k, t0 + 61 * 60_000, 24));
        let calls = store::load_calls(root, "ci");
        assert_eq!(calls.len(), 1);
        assert_eq!(
            (calls[0].state, calls[0].text.as_str()),
            (CallState::Pending, "look")
        );
        assert_eq!(calls[0].reason, "every hour");
        k.paused = true;
        assert!(!run_schedule(root, &k, t0 + 130 * 60_000, 24));
        assert_eq!(store::load_calls(root, "ci").len(), 1);
    }

    #[test]
    fn a_schedule_adds_no_call_while_its_last_one_waits() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let k = keeper(
            root,
            vec![Wake {
                on: WakeOn::Every { minutes: 60 },
                prompt: "look".into(),
                ..Default::default()
            }],
        );
        let t0 = now_ms();
        run_schedule(root, &k, t0, 24);
        assert!(run_schedule(root, &k, t0 + 61 * 60_000, 24));
        run_schedule(root, &k, t0 + 122 * 60_000, 24);
        assert_eq!(
            store::load_calls(root, "ci").len(),
            1,
            "one waits, none added"
        );
        let id = store::load_calls(root, "ci")[0].id.clone();
        settle(root, "ci", &id, CallState::Sent, "");
        assert!(run_schedule(root, &k, t0 + 183 * 60_000, 24));
        assert_eq!(store::load_calls(root, "ci").len(), 2);
    }

    #[test]
    fn signals_raise_calls_until_the_day_is_used_up() {
        use crate::domain::keeper::SignalKind;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let k = keeper(
            root,
            vec![Wake {
                on: WakeOn::Signal {
                    signal: SignalKind::Handback,
                    project: String::new(),
                    item: String::new(),
                },
                ..Default::default()
            }],
        );
        let ev = rules::handback_signal(None, "p/auth", "Auth", "diff-review");
        for _ in 0..3 {
            assert!(raise_for_signals(
                root,
                std::slice::from_ref(&k),
                std::slice::from_ref(&ev),
                2
            ));
        }
        let states: Vec<CallState> = store::load_calls(root, "ci")
            .iter()
            .map(|c| c.state)
            .collect();
        assert_eq!(
            states,
            [CallState::Pending, CallState::Pending, CallState::Skipped]
        );
        let other = rules::SignalEvent {
            kind: SignalKind::CiFailing,
            ..ev
        };
        assert!(!raise_for_signals(root, &[k], &[other], 2));
    }

    #[test]
    fn your_own_call_is_checked_but_never_limited() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("keepers");
        let k = Keeper {
            id: "ci".into(),
            name: "CI".into(),
            paused: true,
            ..Default::default()
        };
        store::save(&root, &k).unwrap();
        assert!(call(&root, "ci", "x", false).unwrap_err().contains("off"));
        assert!(call(&root, "../x", "x", true).is_err());
        call(&root, "ci", "look at the build", true).unwrap();
        let calls = store::load_calls(&root, "ci");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].state, CallState::Pending);
        assert!(calls[0].reason.is_empty());
        cancel_call(&root, "ci", &calls[0].id).unwrap();
        assert_eq!(store::load_calls(&root, "ci")[0].note, "cancelled");
        assert!(cancel_call(&root, "ci", &calls[0].id).is_err());
        // An empty call runs the keeper as its charter says.
        call(&root, "ci", "  ", true).unwrap();
        let blank = store::load_calls(&root, "ci").pop().unwrap();
        assert_eq!(
            (blank.text.as_str(), blank.reason.as_str()),
            ("", rules::RUN_NOW)
        );
        set_pause(&root, "ci", rules::Pause::Off).unwrap();
        assert!(!store::load(&root, "ci").unwrap().paused);
    }

    #[test]
    fn a_paused_keeper_records_nothing_and_resumes_on_a_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("keepers");
        let k = Keeper {
            id: "ci".into(),
            name: "CI".into(),
            ..Default::default()
        };
        store::save(&root, &k).unwrap();
        store::update_private(&root, "ci", |pv| {
            pv.polled.insert("ci/w1".into(), 5);
        })
        .unwrap();
        let wake = |source: &str| Call {
            source: source.into(),
            text: "x".into(),
            ..Default::default()
        };
        set_pause(&root, "ci", rules::Pause::Full).unwrap();
        let paused = store::load(&root, "ci").unwrap();
        assert_eq!(raise(&root, &paused, wake("github"), 0).note, "paused");
        assert!(
            store::load_calls(&root, "ci").is_empty(),
            "nothing recorded"
        );
        raise(&root, &paused, wake("you"), 0);
        assert_eq!(
            store::load_calls(&root, "ci").len(),
            1,
            "your own call goes in"
        );
        set_pause(&root, "ci", rules::Pause::Hold).unwrap();
        let held = store::load(&root, "ci").unwrap();
        assert!(held.holding && !held.paused);
        assert!(
            store::load_private(&root, "ci").polled.is_empty(),
            "the first poll after a full pause is a baseline"
        );
        raise(&root, &held, wake("github"), 0);
        let calls = store::load_calls(&root, "ci");
        assert_eq!(calls[1].state, CallState::Pending, "a held call waits");
        assert_eq!(
            rules::next_deliverable(&held, &calls).map(|c| c.source.as_str()),
            Some("you")
        );
    }

    #[test]
    fn clearing_a_paused_keeper_drops_what_waits() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("keepers");
        let k = Keeper {
            id: "ci".into(),
            name: "CI".into(),
            paused: true,
            ..Default::default()
        };
        store::save(&root, &k).unwrap();
        call(&root, "ci", "one", true).unwrap();
        call(&root, "ci", "two", true).unwrap();
        let start = store::outbox(&root, "ci").join("start");
        std::fs::create_dir_all(&start).unwrap();
        std::fs::write(start.join("a.json"), "{}").unwrap();
        assert_eq!(store::outbox_starts(&root, "ci", i64::MAX).len(), 1);
        cancel_call(&root, "ci", &store::load_calls(&root, "ci")[0].id).unwrap();
        call(&root, "ci", "three", true).unwrap();
        let none = Cleared {
            calls: 0,
            starts: 0,
            skipped: 0,
        };
        assert_eq!(
            clear_calls(&root, "ci").unwrap(),
            Cleared {
                calls: 2,
                starts: 1,
                skipped: 1,
            }
        );
        assert!(store::outbox_starts(&root, "ci", i64::MAX).is_empty());
        assert!(store::outbox(&root, "ci").join("cancelled/a.json").exists());
        assert!(store::load_calls(&root, "ci").is_empty());
        assert_eq!(clear_calls(&root, "ci").unwrap(), none);
        assert!(clear_calls(&root, "nope").is_err());
        assert!(clear_calls(&root, "../x").is_err());
    }

    #[test]
    fn a_clear_marks_every_result_that_needs_the_user_as_handled() {
        use crate::domain::activity::{Outcome, RunResult};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("keepers");
        let k = keeper(&root, vec![]);
        store::save(&root, &k).unwrap();
        let result = |reference: &str, title: &str, outcome: &str| RunResult {
            kind: "pr".into(),
            reference: reference.into(),
            title: title.into(),
            outcome: outcome.into(),
            ..Default::default()
        };
        let view = KeeperView {
            keeper: k,
            outcomes: vec![
                Outcome {
                    call_id: "c1".into(),
                    results: vec![result("o/r#1", "", "attention"), result("o/r#2", "", "ok")],
                    ..Default::default()
                },
                Outcome {
                    call_id: "c2".into(),
                    results: vec![result("", "No checkout", "failed")],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(settle_waiting(&root, &view).unwrap(), 2);
        assert_eq!(
            store::load_private(&root, "ci").settled,
            [
                report::settle_key("c1", "pr", "o/r#1"),
                report::settle_key("c2", "pr", "No checkout")
            ]
        );
        // Again: nothing is listed twice.
        settle_waiting(&root, &view).unwrap();
        assert_eq!(store::load_private(&root, "ci").settled.len(), 2);
        assert_eq!(settle_waiting(&root, &KeeperView::default()).unwrap(), 0);
    }

    #[test]
    fn a_call_run_again_keeps_its_wake_and_request() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("keepers");
        store::save(
            &root,
            &Keeper {
                id: "ci".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let first = Call {
            id: "c1".into(),
            wake: "w-daily".into(),
            source: "schedule".into(),
            reason: "daily 09:00".into(),
            state: CallState::Sent,
            ..Default::default()
        };
        store::update_calls(&root, "ci", |calls| calls.push(first)).unwrap();
        assert!(recall(&root, "ci", "c1", false).is_err());
        assert!(recall(&root, "ci", "gone", true).is_err());
        recall(&root, "ci", "c1", true).unwrap();
        let again = store::load_calls(&root, "ci").pop().unwrap();
        assert_ne!(again.id, "c1");
        assert_eq!(
            (
                again.wake.as_str(),
                again.source.as_str(),
                again.reason.as_str(),
                again.state
            ),
            ("w-daily", "you", "daily 09:00", CallState::Pending)
        );
    }

    #[test]
    fn a_keeper_moved_to_another_agent_gets_its_call_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("keepers");
        store::save(
            &root,
            &Keeper {
                id: "ci".into(),
                name: "CI".into(),
                agent: "claude".into(),
                model: "claude-opus-5-5".into(),
                session_id: "s-old".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let sent = |id: &str, at: i64| Call {
            id: id.into(),
            source: "github".into(),
            state: CallState::Sent,
            sent_at: at,
            ..Default::default()
        };
        store::update_calls(&root, "ci", |calls| {
            calls.push(sent("c1", 1));
            calls.push(sent("c2", 2));
        })
        .unwrap();
        assert_eq!(
            switch_agent(&root, "ci", "omp").unwrap().as_deref(),
            Some("s-old")
        );
        let k = store::load(&root, "ci").unwrap();
        assert_eq!(
            (k.agent.as_str(), k.model.as_str(), k.session_id.as_str()),
            ("omp", "", "")
        );
        // The call it was on waits again, the same call; the older one stays.
        let calls = store::load_calls(&root, "ci");
        let state = |id: &str| calls.iter().find(|c| c.id == id).unwrap().state;
        assert_eq!(
            (state("c1"), state("c2")),
            (CallState::Sent, CallState::Pending)
        );
        assert_eq!(calls.len(), 2);
        // Already there: nothing to move.
        assert!(switch_agent(&root, "ci", "omp").is_err());
        assert!(switch_agent(&root, "gone", "omp").is_err());
    }

    /// A host that records what the engine asks of it.
    #[derive(Default)]
    struct FakeHost {
        queued: Vec<(String, String)>,
        started: Vec<String>,
    }

    impl KeeperHost for FakeHost {
        async fn deliver_call(&mut self, _sid: &str, _bytes: &[u8]) -> Result<bool, String> {
            Ok(true)
        }
        fn inputs(&self) -> HashMap<String, i64> {
            HashMap::new()
        }
        fn note_input(&mut self, _sid: &str, _at: i64) {}
        async fn start(
            &mut self,
            sid: &str,
            _launch: Launch,
            _cwd: &str,
            _name: &str,
        ) -> Result<(), String> {
            self.started.push(sid.to_string());
            Ok(())
        }
        async fn kill(&mut self, _sid: &str) {}
        async fn attached(&self, _sid: &str) -> bool {
            false
        }
        fn queued(&self, _sid: &str) -> usize {
            0
        }
        fn queue_prompt(&mut self, sid: &str, text: &str) -> Result<(), String> {
            self.queued.push((sid.to_string(), text.to_string()));
            Ok(())
        }
        fn agents(&self) -> Agents {
            Agents::from_config(&Config::default())
        }
        fn relaunch(&self, _reg: &HashMap<String, ClashSession>, _sid: &str, _cwd: &str) -> Launch {
            unreachable!()
        }
        fn base_dir(&self) -> PathBuf {
            PathBuf::new()
        }
        fn propose(&self, _k: &Keeper, _p: &rules::Proposal) -> Option<Result<String, String>> {
            None
        }
    }

    fn entry(key: &str, name: &str, workflow: bool, keeper: Option<&str>) -> ClashSession {
        ClashSession {
            session_id: key.into(),
            name: name.into(),
            cwd: "/w".into(),
            claude_session_id: key.into(),
            created_at: String::new(),
            source_branch: None,
            previous_ids: vec![],
            agent: AgentKind::Claude,
            workflow,
            workflow_item: None,
            lead_model: None,
            subagent_model: None,
            keeper: keeper.map(str::to_string),
            started_by: None,
            team: None,
            preset: None,
        }
    }

    fn running(id: &str, name: &str, keeper: Option<&str>) -> Session {
        Session {
            id: id.into(),
            name: Some(name.into()),
            is_running: true,
            source: SessionSource::Daemon,
            keeper: keeper.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn only_the_sessions_a_keeper_started_are_stashed_for_it() {
        let mut review = running("r1", "Review api#1", None);
        review.started_by = Some("keeper:ci".into());
        review.status = SessionStatus::Waiting;
        assert!(keeper_started(&review));

        let mut mine = review.clone();
        mine.started_by = None;
        assert!(
            !keeper_started(&mine),
            "your own sessions are yours to stash"
        );
        let keeper = running("k1", "CI", Some("ci"));
        assert!(
            !keeper_started(&keeper),
            "the keeper sleeps by its own rule"
        );
        let mut elsewhere = review.clone();
        elsewhere.source = SessionSource::External;
        assert!(!keeper_started(&elsewhere));
    }

    #[test]
    fn a_finished_session_is_stashed_a_minute_after_its_transcript_settles_and_never_while_a_job_runs(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path().join("projects");
        let cwd = "/w/api";
        let dir = projects.join(crate::infrastructure::fs::backend::encode_project_dir(cwd));
        std::fs::create_dir_all(&dir).unwrap();
        let line = |v: serde_json::Value| format!("{v}\n");
        let done = line(
            serde_json::json!({"type":"assistant","timestamp":"2026-12-04T10:00:02Z",
            "message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Posted."}]}}),
        );
        let job = [
            line(serde_json::json!({"type":"assistant","timestamp":"2026-12-04T10:00:00Z","message":{"role":"assistant","stop_reason":"tool_use",
                "content":[{"type":"tool_use","id":"s1","name":"Bash","input":{"run_in_background":true}}]}})),
            line(serde_json::json!({"type":"user","timestamp":"2026-12-04T10:00:01Z","toolUseResult":{"backgroundTaskId":"b1"},
                "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"s1","content":"started"}]}})),
        ]
        .concat();
        let mut reg = None;
        let mut sleep = SleepCheck {
            dirs: crate::infrastructure::activity::TranscriptDirs {
                homes: [(AgentKind::Claude, tmp.path().to_path_buf())].into(),
                user: tmp.path().join("user"),
            },
            reg: &mut reg,
            now: 0,
            delay: Some(rules::DONE_SETTLE_MS),
        };
        *sleep.reg = Some(HashMap::new());
        let mut engine = KeeperDriver::new(std::sync::Arc::new(|| {}));
        let mut s = running("r1", "Review api#1", None);
        s.started_by = Some("keeper:ci".into());
        s.cwd = Some(cwd.into());
        s.spawned_at = 1_796_378_400_000; // 10:00:00, before the job started

        std::fs::write(dir.join("r1.jsonl"), format!("{job}{done}")).unwrap();
        let written = crate::infrastructure::session_work::read(&dir.join("r1.jsonl"))
            .unwrap()
            .1;
        sleep.now = written + rules::DONE_SETTLE_MS;
        // A status-line redraw reads as running: the transcript decides.
        s.status = SessionStatus::Running;
        assert_eq!(
            engine.settled(&s, &mut sleep),
            None,
            "its background shell still runs"
        );
        assert!(engine.held.contains("r1"));

        // The shell reported over: settled since the file's last write.
        let over = line(
            serde_json::json!({"type":"queue-operation","operation":"enqueue","timestamp":"2026-12-04T10:05:00Z",
            "content":"<task-notification>\n<task-id>b1</task-id>\n<tool-use-id>s1</tool-use-id>\n<status>completed</status>\n</task-notification>"}),
        );
        std::fs::write(dir.join("r1.jsonl"), format!("{job}{done}{over}")).unwrap();
        let written = crate::infrastructure::session_work::read(&dir.join("r1.jsonl"))
            .unwrap()
            .1;
        sleep.now = written + rules::DONE_SETTLE_MS;
        let since = engine.settled(&s, &mut sleep);
        assert_eq!(since, Some(written));
        assert!(rules::should_sleep(
            since,
            sleep.now,
            sleep.delay,
            false,
            false
        ));
        assert!(!rules::should_sleep(
            since,
            sleep.now - 1,
            sleep.delay,
            false,
            false
        ));
        assert!(!engine.held.contains("r1"));

        // Input clash just sent restarts the minute; a held approval holds it.
        engine.last_input.insert("r1".into(), sleep.now);
        assert_eq!(engine.settled(&s, &mut sleep), Some(sleep.now));
        engine.last_input.clear();
        s.status = SessionStatus::Prompting;
        assert_eq!(engine.settled(&s, &mut sleep), None);
    }

    #[test]
    fn only_this_clashs_own_sessions_can_be_told() {
        let mut wild = running("w1", "terminal claude", None);
        wild.source = SessionSource::Wild;
        let told = targets(&[running("s1", "api", None), wild]);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].sid, "s1");
    }

    #[test]
    fn a_keeper_running_in_another_clash_is_not_started_twice() {
        let ours = running("s1", "ci", Some("ci"));
        let mut theirs = running("s2", "ci", Some("ci"));
        theirs.source = SessionSource::Wild;
        assert!(!running_elsewhere(std::slice::from_ref(&ours), "ci"));
        assert!(running_elsewhere(&[theirs.clone()], "ci"));
        assert!(!running_elsewhere(&[theirs], "other"));
    }

    fn post(root: &Path, id: &str, session: &str, keeper: &str, hops: u32) {
        store::post_inbox(
            root,
            id,
            &bus::InboxRequest {
                text: "watch the build".into(),
                session: session.into(),
                keeper: keeper.into(),
                hops,
                ..Default::default()
            },
        )
        .unwrap();
    }

    #[test]
    fn an_inbox_call_is_admitted_by_the_registry_and_replies_to_its_session() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("keepers");
        let mut k = keeper(&root, vec![]);
        let reg = HashMap::from([
            ("s1".to_string(), entry("s1", "api", false, None)),
            (
                "w1".to_string(),
                entry("w1", "Auth · implement", true, None),
            ),
            (
                "t1".to_string(),
                entry("t1", "Triage", false, Some("triage")),
            ),
        ]);
        // Nobody but you by default: the session is refused, you are not.
        post(&root, "ci", "s1", "", 0);
        post(&root, "ci", "", "", 0);
        assert!(drain_inboxes(
            &root,
            std::slice::from_ref(&k),
            &mut Some(reg.clone()),
            &[],
            24,
            now_ms()
        ));
        let calls = store::load_calls(&root, "ci");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].source, "you");
        let inbox = store::inbox(&root, "ci");
        let notes: Vec<_> = std::fs::read_dir(&inbox).unwrap().flatten().collect();
        assert_eq!(notes.len(), 1, "one refusal note, no request left");
        let why = std::fs::read_to_string(notes[0].path()).unwrap();
        assert!(why.contains("no calls from sessions"), "{why}");

        k.accepts = vec!["workflow".into()];
        // A workflow session is admitted; one claiming to be a plain session
        // that the registry says is a keeper is a keeper, and refused.
        post(&root, "ci", "w1", "", 0);
        post(&root, "ci", "t1", "", 0);
        post(&root, "ci", "w1", "", bus::MAX_HOPS);
        drain_inboxes(
            &root,
            std::slice::from_ref(&k),
            &mut Some(reg.clone()),
            &[],
            24,
            now_ms(),
        );
        let calls = store::load_calls(&root, "ci");
        assert_eq!(calls.len(), 2);
        let c = &calls[1];
        assert_eq!(
            (c.source.as_str(), c.from.as_str(), c.state),
            ("session", "Auth · implement", CallState::Pending)
        );
        let pv = store::load_private(&root, "ci");
        assert_eq!(
            pv.routes.get(&c.id),
            Some(&Route::Session {
                sid: "w1".into(),
                name: "Auth · implement".into()
            })
        );
        assert!(matches!(
            rules::reply_way(c, pv.routes.get(&c.id), "", &rules::SlackBy::Webhook),
            rules::ReplyWay::Session { ref to } if to == "Auth · implement"
        ));
        // A garbled file is refused, never a panic.
        std::fs::write(inbox.join("bad.json"), "{nope").unwrap();
        drain_inboxes(&root, &[k], &mut Some(reg.clone()), &[], 24, now_ms());
        assert!(inbox.join("bad.refused.txt").is_file());
        assert!(!inbox.join("bad.json").exists());
    }

    #[test]
    fn a_session_reply_is_queued_into_the_caller() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("keepers");
        let k = keeper(&root, vec![]);
        let call = raise(
            &root,
            &k,
            Call {
                source: "session".into(),
                ..Default::default()
            },
            24,
        );
        let mut pv = KeeperPrivate::default();
        pv.routes.insert(
            call.id.clone(),
            Route::Session {
                sid: "s1".into(),
                name: "api".into(),
            },
        );
        store::save_private(&root, "ci", &pv).unwrap();
        let out = store::outbox(&root, "ci");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join(format!("{}.md", call.id)), "CI is green").unwrap();
        let mut host = FakeHost::default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(drain_outbox(
            &mut host,
            &Config::default(),
            &k,
            &root,
            &[],
            now_ms() + 5_000,
        ));
        assert_eq!(
            host.queued,
            [(
                "s1".to_string(),
                "[reply from keeper CI]\nCI is green".to_string()
            )]
        );
        assert_eq!(
            store::load_calls(&root, "ci")[0].replied,
            "posted: queued into api"
        );
    }

    #[test]
    fn a_tell_reaches_only_what_the_policy_allows() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("keepers");
        let mut k = keeper(&root, vec![]);
        let sessions = [
            running("s1", "api", None),
            running("k2", "Triage", Some("triage")),
        ];
        let tell = |name: &str, body: &str| {
            let d = store::outbox(&root, "ci").join("tell");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(format!("{name}.json")), body).unwrap();
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut host = FakeHost::default();
        let drain = |k: &Keeper, host: &mut FakeHost| {
            rt.block_on(drain_outbox(
                host,
                &Config::default(),
                k,
                &root,
                &sessions,
                now_ms() + 5_000,
            ))
        };
        tell("a", r#"{"session":"api","text":"rebase"}"#);
        drain(&k, &mut host);
        assert!(host.queued.is_empty(), "off by default");
        let tdir = store::outbox(&root, "ci").join("tell");
        assert!(tdir.join("a.refused.txt").is_file());

        k.tell = "any".into();
        tell("b", r#"{"session":"api","text":"rebase"}"#);
        tell("c", r#"{"session":"Triage","text":"hi"}"#);
        tell("d", r#"{"session":"nobody","text":"hi"}"#);
        drain(&k, &mut host);
        assert_eq!(
            host.queued,
            [("s1".to_string(), "[from keeper CI]\nrebase".to_string())]
        );
        assert!(tdir.join("c.refused.txt").is_file());
        assert!(tdir.join("d.refused.txt").is_file());
        assert_eq!(store::load_private(&root, "ci").tells.len(), 1);
    }

    #[test]
    fn a_start_is_refused_without_leave_or_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("keepers");
        let mut k = keeper(&root, vec![]);
        let start = |name: &str, body: &str| {
            let d = store::outbox(&root, "ci").join("start");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(format!("{name}.json")), body).unwrap();
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut host = FakeHost::default();
        start("a", r#"{"cwd":"/","prompt":"x"}"#);
        rt.block_on(drain_outbox(
            &mut host,
            &Config::default(),
            &k,
            &root,
            &[],
            now_ms() + 5_000,
        ));
        k.may_start = true;
        start("b", r#"{"cwd":"/no/such/folder","prompt":"x"}"#);
        rt.block_on(drain_outbox(
            &mut host,
            &Config::default(),
            &k,
            &root,
            &[],
            now_ms() + 5_000,
        ));
        assert!(host.started.is_empty());
        let d = store::outbox(&root, "ci").join("start");
        assert!(std::fs::read_to_string(d.join("a.refused.txt"))
            .unwrap()
            .contains("may not start"));
        assert!(std::fs::read_to_string(d.join("b.refused.txt"))
            .unwrap()
            .contains("not a folder"));
    }

    #[test]
    fn a_start_waits_while_its_keepers_sessions_fill_every_slot() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("keepers");
        let mut k = keeper(&root, vec![]);
        k.may_start = true;
        k.parallel_starts = 1;
        let now = now_ms() + 5_000;
        store::update_private(&root, "ci", |pv| {
            pv.started
                .push(domain_started("busy", "CI · a", now - 600_000, ""));
        })
        .unwrap();
        let d = store::outbox(&root, "ci").join("start");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("b.json"), r#"{"cwd":"/","prompt":"x"}"#).unwrap();
        let working = Session {
            status: SessionStatus::Thinking,
            ..running("busy", "CI · a", None)
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut host = FakeHost::default();
        let handled = rt.block_on(drain_outbox(
            &mut host,
            &Config::default(),
            &k,
            &root,
            std::slice::from_ref(&working),
            now,
        ));
        assert!(
            !handled && host.started.is_empty(),
            "no slot: nothing started"
        );
        assert!(d.join("b.json").is_file(), "the request waits, not refused");
        assert!(!d.join("b.refused.txt").exists());
        let dirs = crate::infrastructure::activity::TranscriptDirs::default();
        let v = &list_views(&root, &dirs, std::slice::from_ref(&working))[0];
        assert_eq!((v.starts_running, v.starts_waiting), (1, 1));
    }

    #[test]
    fn hook_events_wake_after_a_baseline_and_once_per_window() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("keepers");
        let events = dir.path().join("events");
        let k = keeper(
            &root,
            vec![Wake {
                on: WakeOn::Hook {
                    event: "stop".into(),
                    cwd: "/w".into(),
                    tool: String::new(),
                },
                prompt: "check it".into(),
                ..Default::default()
            }],
        );
        let now = now_ms();
        let reg = HashMap::from([
            ("s1".to_string(), entry("s1", "api", false, None)),
            (
                "t1".to_string(),
                entry("t1", "Triage", false, Some("triage")),
            ),
        ]);
        let file = events.join(format!("{}.jsonl", local(now).format("%Y%m%d")));
        let line = |sid: &str, cwd: &str| {
            format!(
                "{{\"at\":{},\"event\":\"Stop\",\"sid\":\"{sid}\",\"cwd\":\"{cwd}\",\"tool\":\"\"}}\n",
                now / 1000
            )
        };
        let append = |text: &str| {
            use std::io::Write;
            std::fs::create_dir_all(&events).unwrap();
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&file)
                .unwrap();
            f.write_all(text.as_bytes()).unwrap();
        };
        let tail = |now| {
            tail_hooks(
                &root,
                &events,
                std::slice::from_ref(&k),
                &mut Some(reg.clone()),
                &[],
                24,
                now,
            )
        };
        append(&line("s1", "/w/api"));
        assert!(!tail(now), "what was there before is the baseline");
        assert!(events.join(".on").exists());
        append(&line("s1", "/w/api"));
        append(&line("t1", "/w/api"));
        append(&line("s1", "/elsewhere"));
        append("{broken\n");
        append(&line("s1", "/w/api"));
        assert!(tail(now));
        let calls = store::load_calls(&root, "ci");
        assert_eq!(
            calls.len(),
            1,
            "debounced, keepers and other folders ignored"
        );
        assert_eq!(calls[0].source, "hook");
        assert_eq!(calls[0].reason, "session api stopped in /w/api");
        assert!(calls[0].text.starts_with("check it"));
        // A line still being written waits for its newline.
        append(line("s1", "/w/api").trim_end());
        assert!(!tail(now + bus::HOOK_DEBOUNCE_MS));
        append("\n");
        assert!(tail(now + bus::HOOK_DEBOUNCE_MS));
        assert_eq!(store::load_calls(&root, "ci").len(), 2);
        // Nobody listening: the flag goes.
        tail_hooks(&root, &events, &[], &mut Some(reg.clone()), &[], 24, now);
        assert!(!events.join(".on").exists());
    }

    #[test]
    fn the_cli_refuses_what_the_keeper_would() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("keepers");
        keeper(&root, vec![]);
        assert!(cli_call(&root, "nope", "x", "", "", "", 20).is_err());
        assert!(cli_call(&root, "ci", "  ", "", "", "", 20).is_err());
        assert_eq!(cli_call(&root, "ci", "look", "", "", "", 20).unwrap(), "CI");
        // An id the registry does not know is still a session, and refused.
        let err = cli_call(&root, "ci", "look", "", "unknown-session-id", "", 20).unwrap_err();
        assert!(err.contains("refuses"), "{err}");
        assert_eq!(store::inbox_requests(&root, "ci").len(), 1);
        // Paused: your own call still goes in.
        set_pause(&root, "ci", rules::Pause::Full).unwrap();
        assert_eq!(cli_call(&root, "ci", "look", "", "", "", 0).unwrap(), "CI");
        let listed = cli_list(&root);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "ci");
    }
}
