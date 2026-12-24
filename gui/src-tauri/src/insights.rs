//! Insights in the GUI: the page's commands, and automatic runs from the
//! session refresh. Rules and IO are the core's (`application::insights`,
//! `infrastructure::insights`); the contract is `docs/insights.md`.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use clash::application::insights::{
    self as ins, OpenSuggestion, OutcomeKind, RunRecord, RunStatus,
};
use clash::domain::entities::AgentKind;
use clash::infrastructure::clock::now_ms;
use clash::infrastructure::config::Config;
use clash::infrastructure::hooks;
use clash::infrastructure::insights as store;
use clash::infrastructure::keeper_driver::{COLS, ROWS};
use serde::Serialize;
use tauri::{Emitter, Manager, State};

use crate::{try_blocking, GuiState};

/// A few times a run at most: started, settled, an outcome recorded.
fn changed(app: &tauri::AppHandle) {
    let _ = app.emit("insights-changed", ());
}

// ── Runs ─────────────────────────────────────────────────────────────

/// Held while a run is being started, so a click and the tick never start
/// two.
static STARTING: AtomicBool = AtomicBool::new(false);

struct Starting;

impl Starting {
    fn claim() -> Option<Self> {
        (!STARTING.swap(true, Ordering::AcqRel)).then_some(Starting)
    }
}

impl Drop for Starting {
    fn drop(&mut self) {
        STARTING.store(false, Ordering::Release);
    }
}

/// The ids of this daemon's live sessions; `None` when it did not answer,
/// which is no evidence that a run died.
async fn daemon_alive(state: &GuiState) -> Option<HashSet<String>> {
    let mut control = state.control.lock().await;
    crate::ensure_connected(&mut control).await;
    let infos = control.list_sessions().await.ok()?;
    Some(
        infos
            .into_iter()
            .filter(|i| i.is_alive)
            .map(|i| i.session_id)
            .collect(),
    )
}

/// Settle the running runs against the daemon. Emits when one settled. A
/// daemon that did not answer is no evidence that a run died, so then only
/// finished and overdue runs settle.
async fn settle(app: &tauri::AppHandle, state: &GuiState) -> Result<(), String> {
    let root = store::root();
    let running = |st: &ins::InsightsState| -> Vec<String> {
        st.runs
            .iter()
            .filter(|r| r.status == RunStatus::Running)
            .map(|r| r.id.clone())
            .collect()
    };
    let before = {
        let root = root.clone();
        try_blocking(move || Ok(running(&store::load_state(&root)))).await?
    };
    if before.is_empty() {
        return Ok(());
    }
    let alive = daemon_alive(state).await;
    let after = try_blocking(move || {
        let alive = |sid: &str| alive.as_ref().is_none_or(|a| a.contains(sid));
        store::refresh_runs(&root, &alive, now_ms())
            .map(|st| running(&st))
            .map_err(|e| e.to_string())
    })
    .await?;
    if after != before {
        changed(app);
    }
    Ok(())
}

/// Build a run and start its analyst in the daemon, registered and named
/// like every other session clash starts.
async fn start(state: &GuiState, cols: u16, rows: u16) -> Result<RunRecord, String> {
    let _claim = Starting::claim().ok_or("An analysis is starting already")?;
    let cfg = state.config.get();
    let root = store::root();
    let run = {
        let (cfg, root) = (cfg.clone(), root.clone());
        try_blocking(move || {
            if store::load_state(&root)
                .runs
                .iter()
                .any(|r| r.status == RunStatus::Running)
            {
                return Err("An analysis is running already".into());
            }
            let agent = AgentKind::parse(&cfg.insights.agent);
            store::start_run(&cfg, agent, now_ms()).map_err(|e| e.to_string())
        })
        .await?
    };
    let launch = store::launch(&cfg, &root, &run);
    let cwd = root.to_string_lossy().into_owned();
    let name = ins::session_name(&run.id);
    store::register_session(&root, &run);
    hooks::save_session_name(&run.session_id, &name, Some(&cwd));
    hooks::write_session_status(&run.session_id, "starting");
    let spawned = {
        let mut control = state.control.lock().await;
        crate::ensure_connected(&mut control).await;
        control
            .create_session(
                &run.session_id,
                &launch.bin,
                &launch.args,
                Some(&cwd),
                Some(name),
                cols,
                rows,
                launch.env,
                launch.raw_startup,
            )
            .await
    };
    if let Err(e) = spawned {
        let why = format!("could not start {}: {e}", launch.bin);
        hooks::registry::unregister(&run.session_id);
        let id = run.id.clone();
        let note = why.clone();
        try_blocking(move || {
            store::fail_run(&root, &id, &note, now_ms()).map_err(|e| e.to_string())
        })
        .await?;
        return Err(why);
    }
    Ok(run)
}

/// What the tick last did, so it runs every [`TICK_EVERY`] and backs off
/// after a run that could not be built.
struct Tick {
    last: Option<Instant>,
    retry_after: Option<Instant>,
    /// When the day's usage was last added up ([`SPENDING_EVERY`]).
    spending: Option<Instant>,
}

static TICK: Mutex<Tick> = Mutex::new(Tick {
    last: None,
    retry_after: None,
    spending: None,
});

const TICK_EVERY: Duration = Duration::from_secs(10);
const RETRY_AFTER: Duration = Duration::from_secs(3600);

/// From every `list_sessions`: settle running runs, and start an automatic
/// one when due — only in the process that owns `insights/.owner`. Returns
/// at once; the work runs on its own task.
pub(crate) fn tick(app: &tauri::AppHandle) {
    {
        let mut t = TICK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if t.last.is_some_and(|l| now.duration_since(l) < TICK_EVERY) {
            return;
        }
        t.last = Some(now);
    }
    spending_tick(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<GuiState>();
        if let Err(e) = settle(&app, &state).await {
            tracing::warn!("insights: settling runs failed: {e}");
        }
        let cfg = state.config.get();
        let backing_off = TICK
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retry_after
            .is_some_and(|t| Instant::now() < t);
        if !cfg.insights.enabled || backing_off {
            return;
        }
        let every = cfg.insights.every_days;
        let due = try_blocking(move || {
            let root = store::root();
            let st = store::load_state(&root);
            Ok(ins::auto_run_due(&st, every, now_ms()) && store::claim_owner(&root))
        })
        .await
        .unwrap_or(false);
        if !due {
            return;
        }
        match start(&state, COLS, ROWS).await {
            Ok(run) => {
                tracing::info!("insights: automatic run {} started", run.id);
                changed(&app);
            }
            Err(e) => {
                tracing::warn!("insights: automatic run not started: {e}");
                TICK.lock().unwrap_or_else(|e| e.into_inner()).retry_after =
                    Some(Instant::now() + RETRY_AFTER);
                changed(&app);
            }
        }
    });
}

/// How often the day's usage is added up for the spending alert.
const SPENDING_EVERY: Duration = Duration::from_secs(300);

/// Say once a day, on the desktop and on paired devices, that the day's
/// usage passed `insights.daily_alert`. It only tells: nothing is stopped.
fn spending_tick(app: &tauri::AppHandle) {
    let cfg = app.state::<GuiState>().config.get();
    let amount = cfg.insights.daily_alert;
    if amount == 0 {
        return;
    }
    {
        let mut t = TICK.lock().unwrap_or_else(|e| e.into_inner());
        if t.spending.is_some_and(|l| l.elapsed() < SPENDING_EVERY) {
            return;
        }
        t.spending = Some(Instant::now());
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match try_blocking(move || spending_passed(&cfg, amount)).await {
            Ok(Some(spent)) => {
                let notice = clash::application::web_push::spending_notice(spent, amount);
                crate::tell(&app, &notice.title, &notice.body);
                crate::push::send_all(&app, vec![notice]);
            }
            Ok(None) => {}
            Err(e) => tracing::warn!("spending alert: {e}"),
        }
    });
}

/// What today's usage has cost, once it passes `amount` and nobody was told
/// yet; the alert is recorded as given. Reads transcripts: blocking.
fn spending_passed(cfg: &Config, amount: u32) -> Result<Option<f64>, String> {
    let root = store::root();
    let alert = ins::DailyAlert {
        day: clash::infrastructure::clock::today(),
        amount,
    };
    // One clash per machine tells, as for the automatic runs.
    if store::load_state(&root).alerted == alert || !store::claim_owner(&root) {
        return Ok(None);
    }
    let spent =
        clash::infrastructure::usage::report_day(cfg, &alert.day, now_ms(), &Default::default())?
            .totals
            .cost;
    if spent < f64::from(amount) {
        return Ok(None);
    }
    store::with_state(&root, |st| st.alerted = alert).map_err(|e| e.to_string())?;
    Ok(Some(spent))
}

// ── Commands ─────────────────────────────────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunningView {
    run_id: String,
    session_id: String,
    started_at: i64,
    /// This process runs it (its daemon holds the session), so the page may
    /// attach before the session is listed.
    here: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunView {
    run_id: String,
    status: RunStatus,
    started_at: i64,
    /// 0 while it runs.
    finished_at: i64,
    /// What its `suggestions.json` holds (0 until it parses).
    suggestions: usize,
    /// Why it failed, or what its suggestions file lost.
    note: String,
    session_id: String,
}

/// How many decided suggestions the page's history lists.
const DECIDED_SHOWN: usize = 30;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StatusView {
    enabled: bool,
    agent: String,
    running: Option<RunningView>,
    last_run_at: Option<i64>,
    next_run_at: Option<i64>,
    last_error: Option<String>,
    /// clash's `owner/repo`: an *Idea for clash* is built in its checkout.
    feature_repo: &'static str,
    /// The last 10, newest first.
    runs: Vec<RunView>,
    /// What became of the suggestions you decided on, newest first.
    decided: Vec<ins::Outcome>,
}

fn status_view(cfg: &Config, root: &Path, now: i64) -> StatusView {
    let st = store::load_state(root);
    let count = |r: &RunRecord| {
        store::read_suggestions(root, &r.id)
            .and_then(Result::ok)
            .map_or(0, |s| s.suggestions.len())
    };
    StatusView {
        enabled: cfg.insights.enabled,
        agent: cfg.insights.agent.clone(),
        running: st
            .runs
            .iter()
            .find(|r| r.status == RunStatus::Running)
            .map(|r| RunningView {
                run_id: r.id.clone(),
                session_id: r.session_id.clone(),
                started_at: r.started_at,
                here: r.pid == 0 || r.pid == std::process::id(),
            }),
        last_run_at: (st.last_run_at > 0).then_some(st.last_run_at),
        next_run_at: cfg
            .insights
            .enabled
            .then(|| ins::next_auto_run(&st, cfg.insights.every_days, now))
            .flatten(),
        last_error: ins::last_failure(&st).map(str::to_string),
        feature_repo: clash::infrastructure::update::REPO,
        runs: st
            .runs
            .iter()
            .take(10)
            .map(|r| RunView {
                run_id: r.id.clone(),
                status: r.status,
                started_at: r.started_at,
                finished_at: r.finished_at,
                suggestions: count(r),
                note: r.note.clone(),
                session_id: r.session_id.clone(),
            })
            .collect(),
        decided: st
            .outcomes
            .iter()
            .rev()
            .take(DECIDED_SHOWN)
            .cloned()
            .collect(),
    }
}

#[tauri::command]
pub(crate) async fn insights_status(state: State<'_, GuiState>) -> Result<StatusView, String> {
    let cfg = state.config.get();
    try_blocking(move || Ok(status_view(&cfg, &store::root(), now_ms()))).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ListView {
    /// The newest finished run; `None` before the first.
    run_id: Option<String>,
    finished_at: Option<i64>,
    summary: String,
    dropped: usize,
    /// Every run's open suggestions, newest run first.
    suggestions: Vec<OpenSuggestion>,
}

fn list_view(root: &Path) -> ListView {
    let st = store::load_state(root);
    let latest = st.runs.iter().find(|r| r.status == RunStatus::Finished);
    let file = latest
        .and_then(|r| store::read_suggestions(root, &r.id))
        .and_then(Result::ok)
        .unwrap_or_default();
    ListView {
        run_id: latest.map(|r| r.id.clone()),
        finished_at: latest.map(|r| r.finished_at),
        summary: file.summary,
        dropped: file.dropped,
        suggestions: store::open(root),
    }
}

#[tauri::command]
pub(crate) async fn insights_list() -> Result<ListView, String> {
    try_blocking(|| Ok(list_view(&store::root()))).await
}

/// The Usage tab's figures: the last `days` days (default `insights.days`),
/// or the one local `day` (`YYYY-MM-DD`), under `filter` (none:
/// everything). Reads transcripts only: no agent, nothing written, and it
/// answers whether or not Insights is on. The phone's `/api/usage` too.
pub(crate) fn usage_report(
    cfg: &clash::infrastructure::config::Config,
    days: Option<u32>,
    day: Option<&str>,
    filter: &clash::application::usage::Filter,
) -> Result<clash::application::usage::UsageReport, String> {
    match day {
        Some(day) => clash::infrastructure::usage::report_day(cfg, day, now_ms(), filter),
        None => Ok(clash::infrastructure::usage::report(
            cfg,
            days.unwrap_or(cfg.insights.days),
            now_ms(),
            filter,
        )),
    }
}

/// The live view: the last hour, minute by minute, under `filter`. The
/// phone's `/api/usage/live` too.
pub(crate) fn usage_live(
    cfg: &clash::infrastructure::config::Config,
    filter: &clash::application::usage::Filter,
) -> clash::application::usage::LiveUsage {
    clash::infrastructure::usage::live(cfg, now_ms(), filter)
}

#[tauri::command]
pub(crate) async fn insights_usage(
    state: State<'_, GuiState>,
    days: Option<u32>,
    day: Option<String>,
    filter: Option<clash::application::usage::Filter>,
) -> Result<clash::application::usage::UsageReport, String> {
    let cfg = state.config.get();
    try_blocking(move || usage_report(&cfg, days, day.as_deref(), &filter.unwrap_or_default()))
        .await
}

/// The page polls it while the live view is on screen.
#[tauri::command]
pub(crate) async fn insights_usage_live(
    state: State<'_, GuiState>,
    filter: Option<clash::application::usage::Filter>,
) -> Result<clash::application::usage::LiveUsage, String> {
    let cfg = state.config.get();
    try_blocking(move || Ok(usage_live(&cfg, &filter.unwrap_or_default()))).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunStarted {
    run_id: String,
    session_id: String,
}

/// **Analyze now**: works whether or not automatic runs are on.
#[tauri::command]
pub(crate) async fn insights_run(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    cols: u16,
    rows: u16,
) -> Result<RunStarted, String> {
    settle(&app, &state).await?;
    let run = start(&state, cols, rows).await;
    changed(&app);
    let run = run?;
    Ok(RunStarted {
        run_id: run.id,
        session_id: run.session_id,
    })
}

/// End a running run: settled first (failed, "ended by you"), so no tick
/// settles it otherwise meanwhile, then its analyst stopped — through this
/// daemon like a stash, or through the process that holds it.
#[tauri::command]
pub(crate) async fn insights_end_run(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    run_id: String,
) -> Result<(), String> {
    let run = try_blocking(move || store::end_run(&store::root(), &run_id, now_ms())).await?;
    if run.pid == 0 || run.pid == std::process::id() {
        crate::stash_session(state, run.session_id.clone(), None).await?;
    } else {
        tauri::async_runtime::spawn(async move { store::stop_elsewhere(&run).await });
    }
    changed(&app);
    Ok(())
}

#[tauri::command]
pub(crate) async fn insights_outcome(
    app: tauri::AppHandle,
    identity: String,
    outcome: String,
    reason: Option<String>,
) -> Result<(), String> {
    let kind =
        OutcomeKind::parse(&outcome).ok_or_else(|| format!("Unknown outcome '{outcome}'"))?;
    try_blocking(move || {
        let reason = reason.unwrap_or_default();
        store::record_outcome(&store::root(), &identity, kind, &reason, now_ms()).map(|_| ())
    })
    .await?;
    changed(&app);
    Ok(())
}

/// clash's own checkout on this machine, where an *Idea for clash* is built:
/// the first main checkout whose origin is clash's repository, among
/// `candidates` (the folders the GUI knows) and the workflow workspace's
/// repositories. None when there is none.
#[tauri::command]
pub(crate) async fn insights_clash_checkout(
    state: State<'_, GuiState>,
    candidates: Vec<String>,
) -> Result<Option<String>, String> {
    let ws = state
        .config
        .get()
        .workflows
        .workspace_dir
        .trim()
        .to_string();
    let roots = try_blocking(move || {
        let dirs: Vec<_> = candidates
            .iter()
            .map(|c| clash::infrastructure::home::expand(c.trim()))
            .filter(|p| p.is_dir())
            .collect();
        let ws = (!ws.is_empty()).then(|| clash::infrastructure::home::expand(&ws));
        Ok(store::checkout_roots(&dirs, ws.as_deref()))
    })
    .await?;
    Ok(store::clash_checkout(roots)
        .await
        .map(|p| p.to_string_lossy().into_owned()))
}

/// Install a suggested skill; the path it was written to.
#[tauri::command]
pub(crate) async fn insights_install_skill(
    state: State<'_, GuiState>,
    agent: String,
    name: String,
    body: String,
) -> Result<String, String> {
    let cfg = state.config.get();
    try_blocking(move || {
        store::install_skill(&cfg, AgentKind::parse(&agent), &name, &body)
            .map(|p| p.to_string_lossy().into_owned())
    })
    .await
}

/// Append a suggested instruction to a `CLAUDE.md`; the file's path.
#[tauri::command]
pub(crate) async fn insights_add_instruction(
    state: State<'_, GuiState>,
    scope: String,
    project: Option<String>,
    text: String,
) -> Result<String, String> {
    let cfg = state.config.get();
    try_blocking(move || {
        store::add_instruction(&cfg, &scope, project.as_deref().unwrap_or(""), &text)
            .map(|p| p.to_string_lossy().into_owned())
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InsightsSettingsView {
    enabled: bool,
    days: u32,
    every_days: u32,
    daily_alert: u32,
    exclude: String,
    agent: String,
    model: String,
}

fn settings_view(state: &GuiState) -> InsightsSettingsView {
    let i = state.config.get().insights;
    InsightsSettingsView {
        enabled: i.enabled,
        days: i.days,
        every_days: i.every_days,
        daily_alert: i.daily_alert,
        exclude: i.exclude,
        agent: i.agent,
        model: i.model,
    }
}

#[tauri::command]
pub(crate) fn get_insights_settings(state: State<'_, GuiState>) -> InsightsSettingsView {
    settings_view(&state)
}

/// The settings to change; an absent one stays as it is.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct InsightsPatch {
    enabled: Option<bool>,
    days: Option<u32>,
    every_days: Option<u32>,
    daily_alert: Option<u32>,
    exclude: Option<String>,
    agent: Option<String>,
    model: Option<String>,
}

impl InsightsPatch {
    /// What it sets, by configuration key.
    fn values(self) -> Vec<(&'static str, serde_json::Value)> {
        let trimmed = |v: Option<String>| v.map(|v| v.trim().into());
        [
            ("insights.enabled", self.enabled.map(Into::into)),
            ("insights.days", self.days.map(Into::into)),
            ("insights.every_days", self.every_days.map(Into::into)),
            ("insights.daily_alert", self.daily_alert.map(Into::into)),
            ("insights.exclude", trimmed(self.exclude)),
            ("insights.agent", self.agent.map(Into::into)),
            ("insights.model", trimmed(self.model)),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)))
        .collect()
    }
}

/// Write `[insights]`; answers the settings as saved.
#[tauri::command]
pub(crate) fn set_insights_settings(
    state: State<'_, GuiState>,
    patch: InsightsPatch,
) -> Result<InsightsSettingsView, String> {
    let sets = patch.values();
    if !sets.is_empty() {
        state.config.set_json(&sets).map_err(|e| e.to_string())?;
    }
    Ok(settings_view(&state))
}
