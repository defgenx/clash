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
use crate::application::keeper_ingress as ingress;
use crate::domain::entities::{AgentKind, Session, SessionSource, SessionStatus};
use crate::domain::keeper::{
    Call, CallState, Keeper, KeeperPrivate, KeeperView, Route, Wake, WakeOn,
};
use crate::domain::workflow::WorkflowItem;
use crate::infrastructure::agent::{self, Agents, Launch};
use crate::infrastructure::config::Config;
use crate::infrastructure::hooks;
use crate::infrastructure::hooks::registry::{self, ClashSession};
use crate::infrastructure::keepers::{self as store, day_start, local, now_ms};

/// Schedules are read at most this often (sessions refresh every few
/// seconds; a minute-resolution schedule needs nothing finer).
const SCHEDULE_EVERY_MS: i64 = 15_000;
/// A keeper being started is not started again while its row has not shown
/// up yet.
const WAKE_GRACE_MS: i64 = 30_000;
/// A keeper's terminal size before anyone attaches.
pub const COLS: u16 = 120;
pub const ROWS: u16 = 40;
/// Outside polls run at most this often (GitHub's and the trackers' rate
/// limits are per hour; a keeper is not a chat).
const POLL_EVERY_MS: i64 = 60_000;
/// A poll asks for what changed since its last run, with this much overlap.
const POLL_OVERLAP_MS: i64 = 10 * 60_000;

static POLLING: AtomicBool = AtomicBool::new(false);

/// Tells the frontend the keepers changed on disk (repaint its view).
pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// What a frontend lends the engine.
#[allow(async_fn_in_trait)]
pub trait KeeperHost {
    /// Type `bytes` into session `sid`.
    async fn send_input(&mut self, sid: &str, bytes: &[u8]) -> Result<(), String>;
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

/// Record a call for `k`: pending when it may be delivered, skipped (with
/// the reason) when the keeper is paused or out of calls for the day. A
/// call nothing outside asked for replies where the keeper reports to.
pub fn raise(root: &Path, k: &Keeper, mut call: Call, limit: u32) -> Call {
    let mut calls = store::load_calls(root, &k.id);
    call.id = uuid::Uuid::now_v7().to_string();
    call.at = now_ms();
    if call.reply_to.is_empty() {
        call.reply_to = rules::report_label(&k.report);
    }
    if let Err(why) = rules::admit(k, &calls, limit, day_start(call.at)) {
        call.state = CallState::Skipped;
        call.note = why;
    }
    rules::push_call(&mut calls, call.clone());
    if let Err(e) = store::save_calls(root, &k.id, &calls) {
        tracing::warn!("keeper {}: calls not saved: {}", k.id, e);
    }
    call
}

/// Record a request that was refused before it became a call (a sender not
/// on the list): never dropped silently.
pub fn refuse(root: &Path, k: &Keeper, mut call: Call, why: &str) {
    let mut calls = store::load_calls(root, &k.id);
    call.id = uuid::Uuid::now_v7().to_string();
    call.at = now_ms();
    call.state = CallState::Skipped;
    call.note = why.to_string();
    rules::push_call(&mut calls, call);
    let _ = store::save_calls(root, &k.id, &calls);
}

fn settle(root: &Path, id: &str, call_id: &str, state: CallState, note: &str) {
    let mut calls = store::load_calls(root, id);
    if let Some(c) = calls.iter_mut().find(|c| c.id == call_id) {
        c.state = state;
        c.note = note.to_string();
        if state == CallState::Sent {
            c.sent_at = now_ms();
        }
    }
    if let Err(e) = store::save_calls(root, id, &calls) {
        tracing::warn!("keeper {}: calls not saved: {}", id, e);
    }
}

fn checked_id(id: &str) -> Result<(), String> {
    if store::valid_id(id) {
        Ok(())
    } else {
        Err(format!("invalid keeper id '{id}'"))
    }
}

/// Call a keeper yourself: delivered like any other call, at its next idle
/// prompt, waking it first when it sleeps. Never held back by the day's
/// limit or a pause.
pub fn call(root: &Path, id: &str, text: &str, enabled: bool) -> Result<(), String> {
    checked_id(id)?;
    let text = text.trim();
    if text.is_empty() {
        return Err("Say what you want the keeper to do".into());
    }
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
    let mut calls = store::load_calls(root, id);
    rules::push_call(
        &mut calls,
        Call {
            id: uuid::Uuid::now_v7().to_string(),
            at: now_ms(),
            source: "you".into(),
            text: text.to_string(),
            ..Default::default()
        },
    );
    store::save_calls(root, id, &calls).map_err(|e| e.to_string())
}

pub fn set_paused(root: &Path, id: &str, paused: bool) -> Result<(), String> {
    checked_id(id)?;
    let mut k = store::load(root, id).ok_or("That keeper no longer exists")?;
    k.paused = paused;
    store::save(root, &k).map_err(|e| e.to_string())
}

/// Drop a call still waiting for delivery.
pub fn cancel_call(root: &Path, id: &str, call: &str) -> Result<(), String> {
    checked_id(id)?;
    let mut calls = store::load_calls(root, id);
    let Some(c) = calls
        .iter_mut()
        .find(|c| c.id == call && c.state == CallState::Pending)
    else {
        return Err("That call is no longer waiting".into());
    };
    c.state = CallState::Skipped;
    c.note = "cancelled".into();
    store::save_calls(root, id, &calls).map_err(|e| e.to_string())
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
#[allow(dead_code)]
#[derive(Default)]
pub struct WorkflowWatch {
    items: Option<BTreeMap<String, ItemDigest>>,
}

#[allow(dead_code)]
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

/// Per-process bookkeeping, like the prompt queue.
pub struct KeeperDriver {
    sessions: Option<BTreeMap<String, SessionStatus>>,
    /// Keeper id → since when its session sits idle.
    idle_since: HashMap<String, i64>,
    /// Keeper id → when its session was last started.
    woken_at: HashMap<String, i64>,
    last_schedule: i64,
    last_poll: i64,
    owner_logged: bool,
    notify: Notify,
}

impl KeeperDriver {
    pub fn new(notify: Notify) -> Self {
        Self {
            sessions: None,
            idle_since: HashMap::new(),
            woken_at: HashMap::new(),
            last_schedule: 0,
            last_poll: 0,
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
        if !cfg.keepers.enabled {
            return false;
        }
        let root = store::root();
        let keepers = store::list(&root);
        if keepers.is_empty() {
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

        if let Some(prev) = prev {
            let events = rules::session_signals(&prev, sessions);
            dirty |= raise_for_signals(&root, &keepers, &events, limit);
        }

        if now - self.last_schedule >= SCHEDULE_EVERY_MS {
            self.last_schedule = now;
            for k in &keepers {
                dirty |= run_schedule(&root, k, now, limit);
            }
        }

        for k in &keepers {
            let calls = store::load_calls(&root, &k.id);
            let row = keeper_row(sessions, &k.id);
            if let Some(call) = rules::next_pending(&calls).cloned() {
                match row {
                    Some(row) => {
                        let busy = delivered_now.contains(&row.id) || host.queued(&row.id) > 0;
                        let ready = crate::application::prompt_queue::is_ready(
                            prev_status.get(&row.id).copied(),
                            row,
                        );
                        if ready && !busy {
                            let text = prompt_for(&root, k, &call);
                            let bytes = crate::application::prompt_queue::pty_paste(&text);
                            match host.send_input(&row.id, &bytes).await {
                                Ok(()) => settle(&root, &k.id, &call.id, CallState::Sent, ""),
                                Err(e) => settle(
                                    &root,
                                    &k.id,
                                    &call.id,
                                    CallState::Skipped,
                                    &format!("not delivered: {e}"),
                                ),
                            }
                            dirty = true;
                        }
                    }
                    None => {
                        let recently = self
                            .woken_at
                            .get(&k.id)
                            .is_some_and(|t| now - t < WAKE_GRACE_MS);
                        if !recently {
                            self.woken_at.insert(k.id.clone(), now);
                            let text = prompt_for(&root, k, &call);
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
            dirty |= drain_outbox(host, cfg, k, &root, now).await;
            dirty |= self
                .maybe_sleep(host, k, row, &calls, now, cfg.keepers.sleep_after)
                .await;
        }
        dirty
    }

    /// Stash `k`'s session once it has sat idle long enough with nothing to
    /// deliver and no terminal open on it (`rules::should_sleep`).
    async fn maybe_sleep<H: KeeperHost>(
        &mut self,
        host: &mut H,
        k: &Keeper,
        row: Option<&Session>,
        calls: &[Call],
        now: i64,
        minutes: u32,
    ) -> bool {
        let Some(row) = row else {
            self.idle_since.remove(&k.id);
            return false;
        };
        let idle_since = if row.status == SessionStatus::Waiting {
            Some(*self.idle_since.entry(k.id.clone()).or_insert(now))
        } else {
            self.idle_since.remove(&k.id);
            None
        };
        let pending = rules::next_pending(calls).is_some() || host.queued(&row.id) > 0;
        let attached = host.attached(&row.id).await;
        if !rules::should_sleep(row.status, idle_since, now, minutes, pending, attached) {
            return false;
        }
        host.kill(&row.id).await;
        hooks::write_session_status(&host.base_dir(), &row.id, "idle");
        self.idle_since.remove(&k.id);
        tracing::info!("keeper {}: idle, stashed", k.id);
        true
    }

    /// Start the GitHub and tracker polls when they are due and none is
    /// running. They run on the blocking pool and report through `notify`.
    fn maybe_poll(&mut self, cfg: &Config, keepers: &[Keeper], now: i64) {
        let wanted: Vec<Keeper> = keepers
            .iter()
            .filter(|k| {
                k.wakes.iter().any(|w| {
                    w.enabled && matches!(w.on, WakeOn::Github { .. } | WakeOn::Tracker { .. })
                })
            })
            .cloned()
            .collect();
        if wanted.is_empty() || now - self.last_poll < POLL_EVERY_MS {
            return;
        }
        self.last_poll = now;
        if POLLING.swap(true, Ordering::SeqCst) {
            return;
        }
        let cfg = cfg.clone();
        let notify = self.notify.clone();
        tokio::task::spawn_blocking(move || {
            let root = store::root();
            let mut any = false;
            for k in &wanted {
                any |= poll_keeper(&root, k, &cfg, now_ms());
            }
            POLLING.store(false, Ordering::SeqCst);
            if any {
                notify();
            }
        });
    }
}

/// Fire, miss or seed `k`'s scheduled wakes. Paused keepers advance their
/// clocks without recording anything, so resuming one fires nothing stale.
fn run_schedule(root: &Path, k: &Keeper, now: i64, limit: u32) -> bool {
    let mut st = store::load_state(root, &k.id);
    let before = st.clone();
    let mut raised = false;
    for w in k.wakes.iter().filter(|w| w.enabled) {
        let last = st.last_fired.get(&w.id).map(|t| local(*t));
        match rules::wake_tick(&w.on, last, local(now)) {
            Tick::Wait => {}
            Tick::Seed => {
                st.last_fired.insert(w.id.clone(), now);
            }
            Tick::Fire => {
                st.last_fired.insert(w.id.clone(), now);
                if !k.paused {
                    raise(
                        root,
                        k,
                        Call {
                            wake: w.id.clone(),
                            source: "schedule".into(),
                            reason: rules::describe_wake(&w.on),
                            text: w.prompt.clone(),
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
                    let mut calls = store::load_calls(root, &k.id);
                    rules::push_call(
                        &mut calls,
                        Call {
                            id: uuid::Uuid::now_v7().to_string(),
                            at: now,
                            wake: w.id.clone(),
                            source: "schedule".into(),
                            reason: rules::describe_wake(&w.on),
                            state: CallState::Missed,
                            note: format!(
                                "due {} while clash was not running",
                                due.format("%a %H:%M")
                            ),
                            ..Default::default()
                        },
                    );
                    let _ = store::save_calls(root, &k.id, &calls);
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

fn prompt_for(root: &Path, k: &Keeper, call: &Call) -> String {
    let home = store::home(root, &k.id);
    rules::call_prompt(
        k,
        &home.to_string_lossy(),
        &store::charter_stamp(root, &k.id),
        call,
        &local(now_ms()).format("%a %H:%M").to_string(),
    )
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
    let base = host.base_dir();
    let reg = registry::load();
    let known = !k.session_id.is_empty()
        && registry::registered_keeper(&reg, &k.session_id).as_deref() == Some(k.id.as_str());
    let (sid, launch) = if known {
        let sid = k.session_id.clone();
        let launch = host.relaunch(&reg, &sid, &k.cwd);
        (sid, launch)
    } else {
        let sid = uuid::Uuid::now_v7().to_string();
        let mut saved = k.clone();
        saved.session_id = sid.clone();
        store::save(root, &saved).map_err(|e| e.to_string())?;
        registry::register_keeper(&sid, &k.name, &k.cwd, kind, &k.id);
        hooks::save_session_name(&base, &sid, &k.name, Some(&k.cwd));
        let launch = agent::with_keeper(kind, agents.fresh(kind, &sid, &k.cwd), k, root);
        (sid, launch)
    };
    hooks::write_session_status(&base, &sid, "starting");
    let mut launch = launch;
    launch.args = agent::with_prompt(kind, launch.args, prompt);
    host.start(&sid, launch, &k.cwd, &k.name)
        .await
        .map_err(|e| format!("Failed to spawn session: {e}"))
}

// ── Outbox ───────────────────────────────────────────────────────────

/// Post the keeper's settled replies and file its proposed items.
async fn drain_outbox<H: KeeperHost>(
    host: &H,
    cfg: &Config,
    k: &Keeper,
    root: &Path,
    now: i64,
) -> bool {
    let replies = store::outbox_replies(root, &k.id, now);
    let items = store::outbox_items(root, &k.id, now);
    let mut any = false;
    for entry in replies {
        post_one(cfg, k, root, entry).await;
        any = true;
    }
    for entry in items {
        any |= file_proposal(host, k, root, entry, now);
    }
    any
}

async fn post_one(cfg: &Config, k: &Keeper, root: &Path, entry: store::OutboxEntry) {
    let mut calls = store::load_calls(root, &k.id);
    let Some(i) = calls.iter().position(|c| c.id == entry.name) else {
        tracing::warn!("keeper {}: outbox/{}.md names no call", k.id, entry.name);
        store::archive(root, &k.id, &entry, "failed");
        return;
    };
    if calls[i].replied == "posted" {
        store::archive(root, &k.id, &entry, "sent");
        return;
    }
    let route = store::load_private(root, &k.id)
        .routes
        .get(&entry.name)
        .cloned();
    let (cfg2, k2, text) = (cfg.clone(), k.clone(), entry.text.clone());
    let result = tokio::task::spawn_blocking(move || post_reply(&cfg2, &k2, route, &text))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    let c = &mut calls[i];
    c.replied_at = now_ms();
    let folder = match result {
        Ok(()) => {
            c.replied = "posted".into();
            "sent"
        }
        Err(e) => {
            tracing::warn!("keeper {}: reply not posted: {}", k.id, e);
            c.replied = format!("not posted: {e}");
            "failed"
        }
    };
    let _ = store::save_calls(root, &k.id, &calls);
    store::archive(root, &k.id, &entry, folder);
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
/// outside asked, the keeper's `report`) says.
fn post_reply(cfg: &Config, k: &Keeper, route: Option<Route>, text: &str) -> Result<(), String> {
    use crate::infrastructure::{gh, jira, linear, slack};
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
        Some(Route::Slack { channel, thread }) => slack::post_message(
            &cfg.keepers.slack_bot_token,
            &channel,
            &thread,
            &ingress::reply_slack(text, &k.name),
        ),
        None => match k.report.split_once(':') {
            Some(("slack", channel)) => slack::post_message(
                &cfg.keepers.slack_bot_token,
                channel,
                "",
                &ingress::reply_slack(text, &k.name),
            ),
            _ if k.report == "chat" => {
                use crate::infrastructure::webhook::{self, WebhookKind};
                let w = &cfg.workflows;
                let (kind, url) = if !w.slack_webhook.trim().is_empty() {
                    (WebhookKind::Slack, w.slack_webhook.clone())
                } else if !w.discord_webhook.trim().is_empty() {
                    (WebhookKind::Discord, w.discord_webhook.clone())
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
    let mut pv = store::load_private(root, &k.id);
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
            pv.proposed.push(now);
            pv.proposed.retain(|t| now - t < 7 * 86_400_000);
            let _ = store::save_private(root, &k.id, &pv);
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

/// Blocking: one keeper's outside polls. Paused keepers poll too — their
/// requests are recorded as skipped, and nothing old fires on resume.
fn poll_keeper(root: &Path, k: &Keeper, cfg: &Config, now: i64) -> bool {
    let mut pv = store::load_private(root, &k.id);
    let before = pv.clone();
    let mut raised = false;
    let limit = cfg.keepers.daily_calls;
    for w in k.wakes.iter().filter(|w| w.enabled) {
        match &w.on {
            WakeOn::Github { repos, from } => {
                for repo in repos {
                    for review in [false, true] {
                        raised |= poll_github(root, k, w, repo, from, review, &mut pv, limit, now);
                    }
                }
            }
            WakeOn::Tracker { tracker, label } => {
                raised |= poll_tracker(root, k, w, tracker, label, cfg, &mut pv, limit, now);
            }
            _ => {}
        }
    }
    if pv != before {
        if let Err(e) = store::save_private(root, &k.id, &pv) {
            tracing::warn!("keeper {}: private state not saved: {}", k.id, e);
        }
    }
    raised
}

#[allow(clippy::too_many_arguments)]
fn poll_github(
    root: &Path,
    k: &Keeper,
    w: &Wake,
    repo: &str,
    from: &[String],
    review: bool,
    pv: &mut KeeperPrivate,
    limit: u32,
    now: i64,
) -> bool {
    let key = format!(
        "{}:{repo}:{}",
        w.id,
        if review { "review" } else { "issue" }
    );
    let first = !pv.polled.contains_key(&key);
    let since = pv.polled.get(&key).copied().unwrap_or(now) - POLL_OVERLAP_MS;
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
    pv.polled.insert(key.clone(), now);
    let asks = ingress::github_asks(&json, repo, &k.id, review);
    let ids: Vec<String> = asks.iter().map(|a| a.id.clone()).collect();
    let new = ingress::fresh(pv.seen.entry(key).or_default(), &ids, first);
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
        let call = raise(root, k, call, limit);
        if call.state == CallState::Pending {
            pv.routes.insert(call.id, Route::Github { api: a.api });
        }
    }
    trim_routes(pv);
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
    pv: &mut KeeperPrivate,
    limit: u32,
    now: i64,
) -> bool {
    let key = format!("{}:{tracker}:{label}", w.id);
    let first = !pv.polled.contains_key(&key);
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
    pv.polled.insert(key.clone(), now);
    let ids: Vec<String> = issues.iter().map(|i| i.key.clone()).collect();
    let new = ingress::fresh(pv.seen.entry(key).or_default(), &ids, first);
    let name = if tracker == "jira" { "Jira" } else { "Linear" };
    let mut raised = false;
    for issue in issues.into_iter().filter(|i| new.contains(&i.key)) {
        let call = raise(
            root,
            k,
            Call {
                wake: w.id.clone(),
                source: tracker.to_string(),
                reason: format!("{} labelled {label}", issue.key),
                text: ingress::tracker_text(&w.prompt, tracker, label, &issue),
                reply_to: format!("{name} {}", issue.key),
                ..Default::default()
            },
            limit,
        );
        if call.state == CallState::Pending {
            let route = if tracker == "jira" {
                Route::Jira { key: issue.key }
            } else {
                Route::Linear { key: issue.key }
            };
            pv.routes.insert(call.id, route);
        }
        raised = true;
    }
    trim_routes(pv);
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

// ── Listing ──────────────────────────────────────────────────────────

fn next_label(k: &Keeper, root: &Path, now: i64) -> BTreeMap<String, String> {
    let st = store::load_state(root, &k.id);
    let now = local(now);
    k.wakes
        .iter()
        .filter_map(|w| {
            let last = st.last_fired.get(&w.id).map(|t| local(*t));
            rules::next_fire(&w.on, last, now).map(|t| (w.id.clone(), rules::when_label(t, now)))
        })
        .collect()
}

pub fn list_views(root: &Path) -> Vec<KeeperView> {
    let now = now_ms();
    store::list(root)
        .into_iter()
        .map(|k| {
            let mut calls = store::load_calls(root, &k.id);
            let calls_today = rules::calls_today(&calls, day_start(now));
            calls.reverse();
            calls.truncate(40);
            KeeperView {
                home: store::home(root, &k.id).to_string_lossy().into_owned(),
                next: next_label(&k, root, now),
                wakes: k
                    .wakes
                    .iter()
                    .map(|w| rules::describe_wake(&w.on))
                    .collect(),
                calls,
                calls_today,
                keeper: k,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_only_reach_watched_repositories() {
        let k = Keeper {
            name: "CI".into(),
            wakes: vec![Wake {
                on: WakeOn::Github {
                    repos: vec!["o/r".into()],
                    from: vec![],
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
        assert!(call(&root, "ci", "  ", true).unwrap_err().contains("Say"));
        assert!(call(&root, "ci", "x", false).unwrap_err().contains("off"));
        assert!(call(&root, "../x", "x", true).is_err());
        call(&root, "ci", "look at the build", true).unwrap();
        let calls = store::load_calls(&root, "ci");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].state, CallState::Pending);
        cancel_call(&root, "ci", &calls[0].id).unwrap();
        assert_eq!(store::load_calls(&root, "ci")[0].note, "cancelled");
        assert!(cancel_call(&root, "ci", &calls[0].id).is_err());
        set_paused(&root, "ci", false).unwrap();
        assert!(!store::load(&root, "ci").unwrap().paused);
    }
}
