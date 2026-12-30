//! Keepers in the GUI: the host the shared engine
//! (`clash::infrastructure::keeper_driver`) runs through — this window's
//! daemon connection, prompt queue and attached terminals — plus the Tauri
//! commands behind the ◉ Keepers view. Contract: `docs/keepers.md`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use clash::application::harness;
use clash::application::keeper as rules;
use clash::domain::entities::{Session, SessionStatus};
use clash::domain::keeper::{Keeper, KeeperView};
use clash::domain::ports::WorkflowRepository;
use clash::infrastructure::activity::TranscriptDirs;
use clash::infrastructure::agent::{self, Agents, Launch};
use clash::infrastructure::clock::now_ms;
use clash::infrastructure::hooks::registry::ClashSession;
use clash::infrastructure::keeper_driver::{self as driver, KeeperDriver, KeeperHost};
use clash::infrastructure::keepers::{self as store};
use tauri::{Emitter, Manager, State};

use crate::GuiState;

pub(crate) fn changed(app: &tauri::AppHandle) {
    let _ = app.emit("keepers-changed", ());
}

/// The engine's view of this window.
struct GuiHost<'a> {
    app: &'a tauri::AppHandle,
    state: &'a GuiState,
}

impl KeeperHost for GuiHost<'_> {
    async fn deliver_call(&mut self, sid: &str, bytes: &[u8]) -> Result<bool, String> {
        // The control connection is the ordering point of every write of
        // input: the composer's send reads the queue and writes under it too.
        let mut control = self.state.control.lock().await;
        if self.state.prompt_queue.lock().unwrap().count(sid) > 0 {
            return Ok(false);
        }
        let agent = {
            let listed = self.state.previous.lock().unwrap();
            listed.iter().find(|s| s.id == sid).map(|s| s.agent)
        };
        let aside = match agent {
            Some(agent) => {
                crate::ensure_connected(&mut control).await;
                clash::infrastructure::session_ops::set_draft_aside(&mut control, sid, agent)
                    .await
                    .map_err(|e| e.to_string())?
            }
            None => Default::default(),
        };
        let sent = crate::write_input(self.state, &mut control, sid, bytes).await;
        aside.bring_back(&mut control, sid).await;
        sent.map(|()| true)
    }

    fn inputs(&self) -> HashMap<String, i64> {
        self.state.input_log.lock().unwrap().all()
    }

    fn note_input(&mut self, sid: &str, at: i64) {
        self.state.input_log.lock().unwrap().stamp(sid, at);
    }

    async fn start(
        &mut self,
        sid: &str,
        launch: Launch,
        cwd: &str,
        name: &str,
    ) -> Result<(), String> {
        let mut control = self.state.control.lock().await;
        crate::ensure_connected(&mut control).await;
        control
            .create_session(
                sid,
                &launch.bin,
                &launch.args,
                Some(cwd),
                Some(name.to_string()),
                driver::COLS,
                driver::ROWS,
                launch.env,
                launch.raw_startup,
            )
            .await
            .map_err(|e| e.to_string())
    }

    async fn kill(&mut self, sid: &str) {
        let mut control = self.state.control.lock().await;
        crate::ensure_connected(&mut control).await;
        let _ = control.kill_session(sid).await;
    }

    async fn attached(&self, sid: &str) -> bool {
        self.state.attached.lock().await.contains_key(sid)
    }

    fn queued(&self, sid: &str) -> usize {
        self.state.prompt_queue.lock().unwrap().count(sid)
    }

    fn queue_prompt(&mut self, sid: &str, text: &str) -> Result<(), String> {
        self.state
            .prompt_queue
            .lock()
            .unwrap()
            .enqueue(sid, text)
            .map_err(|e| e.reason())
    }

    fn agents(&self) -> Agents {
        self.state.agents()
    }

    fn relaunch(&self, reg: &HashMap<String, ClashSession>, sid: &str, cwd: &str) -> Launch {
        self.state
            .agents()
            .relaunch_with(reg, sid, Some(cwd), |conv| {
                crate::has_resumable_conversation(self.state, conv, cwd)
            })
    }

    fn base_dir(&self) -> PathBuf {
        self.state.backend.base_dir().to_path_buf()
    }

    fn propose(&self, k: &Keeper, p: &rules::Proposal) -> Option<Result<String, String>> {
        Some(file_item(self.app, k, p))
    }
}

/// A proposal as a draft workflow item, marked with who proposed it.
fn file_item(app: &tauri::AppHandle, k: &Keeper, p: &rules::Proposal) -> Result<String, String> {
    let state = app.state::<GuiState>();
    let item = crate::workflows::create_workflow_item(
        app.state::<GuiState>(),
        p.project.clone(),
        p.title.clone(),
        p.repo.clone(),
        None,
        None,
        None,
        Some(rules::proposal_description(&k.name, p)),
    )?;
    let mut meta = state
        .backend
        .load_workflow_meta(&item.project, &item.slug)
        .map_err(|e| e.to_string())?;
    meta.proposed_by = format!("keeper:{}", k.id);
    if !p.ticket.is_empty() {
        meta.ticket = p.ticket.clone();
    }
    state
        .backend
        .write_workflow_meta(&item.project, &item.slug, &meta)
        .map_err(|e| e.to_string())?;
    Ok(format!("{}/{}", item.project, item.slug))
}

/// Run from every `list_sessions`, after the follow-up queue's own
/// deliveries (`delivered_now`). A tick still running is not queued behind.
pub(crate) async fn tick(
    app: &tauri::AppHandle,
    state: &GuiState,
    sessions: &[Session],
    prev_status: &HashMap<String, SessionStatus>,
    delivered_now: &HashSet<String>,
) {
    let Ok(mut slot) = state.keepers.try_lock() else {
        return;
    };
    let engine = slot.get_or_insert_with(|| {
        let app = app.clone();
        KeeperDriver::new(std::sync::Arc::new(move || changed(&app)))
    });
    let cfg = state.config.get();
    let mut host = GuiHost { app, state };
    if engine
        .tick(&mut host, &cfg, sessions, prev_status, delivered_now)
        .await
    {
        changed(app);
    }
}

/// A run this old when its keeper goes idle is not the turn that just ended.
const RUN_FRESH_MS: i64 = 10 * 60 * 1000;

/// Tell the phone what the turn that just ended for each keeper of `ids` left
/// for the user (`web_push::keeper_notice`), once per run.
pub(crate) fn notify_runs(app: &tauri::AppHandle, ids: Vec<String>, sessions: &[Session]) {
    static TOLD: std::sync::Mutex<BTreeMap<String, (String, i64)>> =
        std::sync::Mutex::new(BTreeMap::new());
    if ids.is_empty() || !crate::push::wanted(app) {
        return;
    }
    let (app, sessions) = (app.clone(), sessions.to_vec());
    let dirs = TranscriptDirs::from_config(&app.state::<GuiState>().config.get());
    tauri::async_runtime::spawn_blocking(move || {
        let mut notices = Vec::new();
        for id in ids {
            let Some(view) = driver::view(&store::root(), &dirs, &sessions, &id) else {
                continue;
            };
            let Some(run) = view
                .outcomes
                .first()
                .filter(|run| now_ms() - run.at < RUN_FRESH_MS)
            else {
                continue;
            };
            let Some(notice) =
                clash::application::web_push::keeper_notice(&id, &view.keeper.name, run)
            else {
                continue;
            };
            let key = (run.call_id.clone(), run.started_at);
            if TOLD.lock().unwrap().insert(id, key.clone()) != Some(key) {
                notices.push(notice);
            }
        }
        crate::push::send_all(&app, notices);
    });
}

/// Running clash teams, after the keepers: members started and messages
/// delivered through this window's daemon. A tick still running is not
/// queued behind.
pub(crate) async fn team_tick(
    app: &tauri::AppHandle,
    state: &GuiState,
    sessions: &[Session],
    prev_status: &HashMap<String, SessionStatus>,
    delivered_now: &HashSet<String>,
) {
    let Ok(mut engine) = state.teams.try_lock() else {
        return;
    };
    let cfg = state.config.get();
    let mut host = GuiHost { app, state };
    if engine
        .tick(&mut host, &cfg, sessions, prev_status, delivered_now)
        .await
    {
        let _ = app.emit("teams-changed", ());
    }
}

/// Workflow signals, from `list_workflow_items`.
pub(crate) fn observe_workflows(
    app: &tauri::AppHandle,
    state: &GuiState,
    items: &[clash::domain::workflow::WorkflowItem],
    handbacks: &[(String, String, String)],
) {
    let cfg = state.config.get();
    if state
        .keeper_watch
        .lock()
        .unwrap()
        .observe(&cfg, items, handbacks)
    {
        changed(app);
    }
}

// ── Commands ─────────────────────────────────────────────────────────

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KeeperSettingsView {
    enabled: bool,
    daily_calls: u32,
    sleep_after: u32,
    /// `keepers.stash_when_done`: stashed when its run is over.
    stash_when_done: bool,
    /// `keepers.workspace`: keeper sessions live in the Keepers workspace.
    workspace: bool,
    /// Who posts Slack replies: `keeper` (its own Slack tools) or `webhook`
    /// (clash, through `chat.slack.webhook`) — `chat.slack.via`.
    slack_by: &'static str,
    /// `chat.slack.skill`: the skill a keeper posts through.
    slack_skill: String,
    /// Whether each webhook is set — the URLs never leave the backend.
    slack_webhook_set: bool,
    chat_webhook_set: bool,
    /// The trackers clash can comment on (`linear`, `jira`).
    trackers: Vec<String>,
    /// Whether the remote server is on (a webhook needs it).
    remote_on: bool,
    /// `keepers.webhooks`: the webhook route answers at all.
    webhooks: bool,
    /// `keepers.keep_calls`: calls kept per keeper that names no number.
    keep_calls: u32,
    /// `keepers.page_size`: rows per page on a keeper's page.
    page_size: u32,
}

fn settings_view(state: &GuiState) -> KeeperSettingsView {
    let cfg = state.config.get();
    let k = cfg.keepers.clone();
    let c = &cfg.chat;
    let set = |s: &str| !s.trim().is_empty();
    let (slack_by, slack_skill) = match rules::SlackBy::from_config(&c.slack.via, &c.slack.skill) {
        rules::SlackBy::Keeper { skill } => ("keeper", skill),
        rules::SlackBy::Webhook => ("webhook", String::new()),
    };
    let (linear, jira) = (&cfg.trackers.linear, &cfg.trackers.jira);
    let trackers = [
        ("linear", set(&linear.api_key)),
        (
            "jira",
            set(&jira.site) && set(&jira.email) && set(&jira.api_token),
        ),
    ]
    .into_iter()
    .filter(|(_, on)| *on)
    .map(|(t, _)| t.to_string())
    .collect();
    KeeperSettingsView {
        enabled: k.enabled,
        daily_calls: k.daily_calls,
        sleep_after: k.sleep_after,
        stash_when_done: k.stash_when_done,
        workspace: k.workspace,
        slack_by,
        slack_skill,
        slack_webhook_set: set(&c.slack.webhook),
        chat_webhook_set: set(&c.slack.webhook) || set(&c.discord.webhook),
        trackers,
        remote_on: cfg.remote.enabled,
        webhooks: k.webhooks,
        keep_calls: k.keep_calls,
        page_size: k.page_size,
    }
}

/// Steps a run keeps on the phone (the newest).
const PHONE_STEPS: usize = 6;
/// Outcomes a keeper keeps on the phone (the newest).
const PHONE_OUTCOMES: usize = 8;

/// Reads every keeper's transcripts (cached per file), so it runs on the
/// blocking pool.
#[tauri::command]
pub(crate) async fn list_keepers(state: State<'_, GuiState>) -> Result<Vec<KeeperView>, String> {
    let dirs = TranscriptDirs::from_config(&state.config.get());
    let sessions = state.previous.lock().unwrap().clone();
    tauri::async_runtime::spawn_blocking(move || views(&dirs, &sessions))
        .await
        .map_err(|e| e.to_string())
}

/// One keeper's view carrying the `limit` calls older than call `before`,
/// with their runs and outcomes: the next page of its feed.
#[tauri::command]
pub(crate) async fn keeper_calls_page(
    state: State<'_, GuiState>,
    id: String,
    before: String,
    limit: usize,
) -> Result<Option<KeeperView>, String> {
    if !store::valid_id(&id) {
        return Err("no such keeper".into());
    }
    let dirs = TranscriptDirs::from_config(&state.config.get());
    let sessions = state.previous.lock().unwrap().clone();
    tauri::async_runtime::spawn_blocking(move || {
        driver::calls_page(&store::root(), &dirs, &sessions, &id, &before, limit)
    })
    .await
    .map_err(|e| e.to_string())
}

/// `sessions` is the list the sidebar shows: it says how each keeper, and
/// each session a keeper started, stands.
fn views(dirs: &TranscriptDirs, sessions: &[Session]) -> Vec<KeeperView> {
    driver::list_views(&store::root(), dirs, sessions)
}

/// The keepers as a paired phone lists them: what the desktop's cards show,
/// minus anything only the desktop edits; a run keeps its last few steps.
pub(crate) fn phone_keepers(app: &tauri::AppHandle) -> serde_json::Value {
    let state = app.state::<GuiState>();
    let settings = settings_view(&state);
    let dirs = TranscriptDirs::from_config(&state.config.get());
    let sessions = state.previous.lock().unwrap().clone();
    let views: Vec<serde_json::Value> = views(&dirs, &sessions)
        .into_iter()
        .map(|mut v| {
            v.calls.truncate(10);
            v.outcomes.truncate(PHONE_OUTCOMES);
            let keep = v.runs.len().saturating_sub(3);
            v.runs.drain(..keep);
            for r in &mut v.runs {
                let drop = r.steps.len().saturating_sub(PHONE_STEPS);
                r.steps.drain(..drop);
                r.skipped += drop;
            }
            let mut j = serde_json::to_value(&v).unwrap_or_default();
            j["keeper"]["cwd"] = serde_json::Value::Null;
            j["home"] = serde_json::Value::Null;
            j
        })
        .collect();
    let agents = state.agents();
    let installed: Vec<&str> = clash::application::harness::ALL
        .iter()
        .filter(|kind| agent::bin_available(&agents.bin(**kind)))
        .map(|kind| kind.as_str())
        .collect();
    serde_json::json!({ "settings": settings, "keepers": views, "installed": installed })
}

pub(crate) fn harness_options(state: &GuiState) -> Vec<harness::HarnessOptions> {
    let agents = state.agents();
    harness::keeper_options(
        |kind| agent::bin_available(&agents.bin(kind)),
        &agents.models(),
    )
}

/// Per agent CLI: whether it is installed, the models clash offers (OMP's
/// and Hermes's own catalogs included) and what each autonomy level becomes
/// there — all the keeper form may choose from. Asks OMP, so it runs on the
/// blocking pool.
#[tauri::command]
pub(crate) async fn keeper_harness_options(
    app: tauri::AppHandle,
) -> Result<Vec<harness::HarnessOptions>, String> {
    tokio::task::spawn_blocking(move || harness_options(&app.state::<GuiState>()))
        .await
        .map_err(|e| e.to_string())
}

/// The skills `agent` can run, for the editor's skill pickers: its own
/// folder's and, for Claude Code, its enabled plugins'. Reads files, so it
/// runs on the blocking pool.
#[tauri::command]
pub(crate) async fn keeper_skills(
    app: tauri::AppHandle,
    agent: String,
) -> Result<Vec<clash::infrastructure::skill_catalog::SkillEntry>, String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<GuiState>();
        let kind = clash::domain::entities::AgentKind::parse(&agent);
        let home = state.agents().settings(kind).home.clone();
        crate::skills::skill_folders(&state)
            .into_iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, folder)| {
                clash::infrastructure::skill_catalog::agent_skills(kind, &folder, &home)
            })
            .unwrap_or_default()
    })
    .await
    .map_err(|e| e.to_string())
}

/// How a session or a terminal reaches keepers: the `clash` CLI this app
/// ships (`bin`; `clash` when none is found) and a call to paste.
#[tauri::command]
pub(crate) fn keeper_cli_hint(id: Option<String>) -> serde_json::Value {
    let bin = store::cli_bin()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "clash".to_string());
    let id = id
        .filter(|i| store::valid_id(i))
        .unwrap_or_else(|| "<id>".to_string());
    let quoted = if bin.contains([' ', '\'', '"']) {
        format!("'{}'", bin.replace('\'', "'\\''"))
    } else {
        bin.clone()
    };
    serde_json::json!({
        "bin": bin,
        "example": format!("{quoted} keeper call {id} \"what you want it to do\""),
    })
}

/// Create (empty id) or update a keeper. Its session id and creation time
/// are clash's, never the caller's; its model is one clash offers for its
/// agent (or the one it already had there).
#[tauri::command]
pub(crate) async fn save_keeper(app: tauri::AppHandle, keeper: Keeper) -> Result<Keeper, String> {
    let for_save = app.clone();
    let (k, left) = tokio::task::spawn_blocking(move || save_keeper_blocking(&for_save, keeper))
        .await
        .map_err(|e| e.to_string())??;
    // A new agent or folder starts a new session; the old one stops, so no
    // call is pasted into it meanwhile.
    if let Some(sid) = left {
        if let Err(e) = crate::stash_session(app.state::<GuiState>(), sid, Some(true)).await {
            tracing::warn!("keeper {}: could not stop its old session: {e}", k.id);
        }
    }
    Ok(k)
}

/// The saved keeper, and the session it left when its agent or folder
/// changed.
fn save_keeper_blocking(
    app: &tauri::AppHandle,
    keeper: Keeper,
) -> Result<(Keeper, Option<String>), String> {
    let state = app.state::<GuiState>();
    let root = store::root();
    let mut k = rules::normalize(keeper)?;
    let old = if k.id.is_empty() {
        None
    } else {
        store::checked_id(&k.id)?;
        Some(store::load(&root, &k.id).ok_or("That keeper no longer exists")?)
    };
    let previous = old
        .as_ref()
        .filter(|o| o.agent == k.agent)
        .map_or("", |o| o.model.as_str());
    let options = harness_options(&state);
    let Some(h) = options.iter().find(|o| o.agent == k.agent) else {
        return Err(format!("Unknown agent '{}'", k.agent));
    };
    if !harness::model_allowed(&options, &k.agent, &k.model, previous) {
        return Err(format!(
            "{} is not a model clash offers for {}",
            k.model, h.label
        ));
    }
    let mut left = None;
    if old.is_none() {
        k.id = store::new_id(&root, &k.name);
        k.session_id = String::new();
        k.created_at = now_ms();
        store::save(&root, &k).map_err(|e| e.to_string())?;
    } else {
        // Onto the keeper as it is now: a call may have recorded a new
        // session since the editor opened.
        store::update(&root, &k.id.clone(), |cur| {
            k.created_at = cur.created_at;
            if rules::same_session_home(&cur.agent, &cur.cwd, &k.agent, &k.cwd) {
                k.session_id = cur.session_id.clone();
            } else {
                k.session_id = String::new();
                left = Some(cur.session_id.clone()).filter(|s| !s.is_empty());
            }
            *cur = k.clone();
        })
        .map_err(|e| e.to_string())?
        .ok_or("That keeper no longer exists")?;
    }
    changed(app);
    Ok((k, left))
}

/// Delete a keeper's folder. Its session, if any, is the caller's to kill
/// first (the ordinary kill path, so it is unregistered like any other).
#[tauri::command]
pub(crate) fn remove_keeper(app: tauri::AppHandle, id: String) -> Result<(), String> {
    store::checked_id(&id)?;
    store::remove(&store::root(), &id).map_err(|e| e.to_string())?;
    changed(&app);
    Ok(())
}

/// Pause `id` fully, hold its calls, or resume it: `mode` is `full` |
/// `hold` | `off` (`rules::Pause`).
#[tauri::command]
pub(crate) fn set_keeper_pause(
    app: tauri::AppHandle,
    id: String,
    mode: String,
) -> Result<(), String> {
    let pause = rules::Pause::parse(&mode).ok_or_else(|| format!("Unknown pause: {mode}"))?;
    driver::set_pause(&store::root(), &id, pause)?;
    changed(&app);
    Ok(())
}

/// Call a keeper yourself (`keeper_driver::call`).
#[tauri::command]
pub(crate) fn call_keeper(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    id: String,
    text: String,
) -> Result<(), String> {
    driver::call(
        &store::root(),
        &id,
        &text,
        state.config.get().keepers.enabled,
    )?;
    changed(&app);
    Ok(())
}

/// Move a keeper whose run stopped on its provider's usage limit to another
/// installed agent, its interrupted call put back in line
/// (`driver::switch_agent`); its old session stops.
#[tauri::command]
pub(crate) async fn continue_keeper_elsewhere(
    app: tauri::AppHandle,
    id: String,
    agent: String,
) -> Result<(), String> {
    let installed = {
        let check = app.clone();
        let agent = agent.clone();
        tokio::task::spawn_blocking(move || {
            harness_options(&check.state::<GuiState>())
                .iter()
                .any(|o| o.agent == agent && o.installed)
        })
        .await
        .map_err(|e| e.to_string())?
    };
    if !installed {
        return Err(format!("{agent} is not installed"));
    }
    let left = driver::switch_agent(&store::root(), &id, &agent)?;
    if let Some(sid) = left {
        if let Err(e) = crate::stash_session(app.state::<GuiState>(), sid, Some(true)).await {
            tracing::warn!("keeper {id}: could not stop its old session: {e}");
        }
    }
    changed(&app);
    Ok(())
}

/// Raise one of the keeper's calls again (`driver::recall`).
#[tauri::command]
pub(crate) fn recall_keeper_call(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    id: String,
    call: String,
) -> Result<(), String> {
    driver::recall(
        &store::root(),
        &id,
        &call,
        state.config.get().keepers.enabled,
    )?;
    changed(&app);
    Ok(())
}

/// Drop a call still waiting for delivery.
#[tauri::command]
pub(crate) fn cancel_keeper_call(
    app: tauri::AppHandle,
    id: String,
    call: String,
) -> Result<(), String> {
    driver::cancel_call(&store::root(), &id, &call)?;
    changed(&app);
    Ok(())
}

/// What *Clear waiting* did.
#[derive(serde::Serialize)]
pub(crate) struct Cleared {
    cleared: usize,
    /// Start requests that were waiting for a free slot.
    starts: usize,
    /// Results that needed the user, now marked handled.
    results: usize,
    /// Skipped calls removed from its feed.
    skipped: usize,
    stopped: bool,
}

/// Drop everything waiting for `id`: its calls, held or not, its start
/// requests, its skipped calls, and the results that need the user (marked
/// handled); with
/// `stop`, also stop the run in progress (`rules::run_in_progress`) with its
/// agent's stop key, through the Conversation view's own `press` so its
/// guard applies. The calls go first: a stopped keeper is back at its
/// prompt, where the next waiting call would be delivered.
#[tauri::command]
pub(crate) async fn clear_keeper_calls(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    id: String,
    stop: bool,
) -> Result<Cleared, String> {
    let driver::Cleared {
        calls: cleared,
        starts,
        skipped,
    } = driver::clear_calls(&store::root(), &id)?;
    let dirs = TranscriptDirs::from_config(&state.config.get());
    let sessions = state.previous.lock().unwrap().clone();
    let row = sessions
        .iter()
        .find(|s| s.is_running && s.keeper.as_deref() == Some(id.as_str()))
        .cloned();
    let (view, results) = tauri::async_runtime::spawn_blocking(move || {
        let root = store::root();
        let view = driver::view(&root, &dirs, &sessions, &id);
        let results = view
            .as_ref()
            .map_or(Ok(0), |v| driver::settle_waiting(&root, v));
        (view, results)
    })
    .await
    .map_err(|e| e.to_string())?;
    let results = results?;
    changed(&app);
    let done = |stopped| Cleared {
        cleared,
        starts,
        results,
        skipped,
        stopped,
    };
    let Some(row) =
        row.filter(|r| stop && view.is_some_and(|v| rules::run_in_progress(&v.runs, Some(r))))
    else {
        return Ok(done(false));
    };
    let key = clash::application::agent_console::console(row.agent).stop_key();
    crate::conversation::press(&state, &row.id, key, None)
        .await
        .map_err(|e| format!("Could not stop its run: {e}"))?;
    Ok(done(true))
}

/// Mark a result that needs you as handled.
#[tauri::command]
pub(crate) fn settle_keeper_result(
    app: tauri::AppHandle,
    id: String,
    call: String,
    kind: String,
    thing: String,
) -> Result<(), String> {
    driver::settle_result(&store::root(), &id, &call, &kind, &thing)?;
    changed(&app);
    Ok(())
}

/// Your answer to a standing rule the keeper proposed.
#[tauri::command]
pub(crate) fn answer_keeper_rule(
    app: tauri::AppHandle,
    id: String,
    proposal: String,
    accept: bool,
) -> Result<(), String> {
    driver::answer_rule(&store::root(), &id, &proposal, accept)?;
    changed(&app);
    Ok(())
}

const FILES: [&str; 2] = ["charter.md", "notebook.md"];

#[tauri::command]
pub(crate) fn read_keeper_file(id: String, file: String) -> Result<String, String> {
    store::checked_id(&id)?;
    if !FILES.contains(&file.as_str()) {
        return Err(format!("'{file}' is not a keeper file"));
    }
    Ok(std::fs::read_to_string(store::home(&store::root(), &id).join(&file)).unwrap_or_default())
}

/// Whether the charter is still the one clash writes from the keeper's
/// settings (the next save rewrites it) or the user's own.
#[tauri::command]
pub(crate) fn keeper_charter_follows(id: String) -> Result<bool, String> {
    store::checked_id(&id)?;
    let root = store::root();
    let k = store::load(&root, &id).ok_or("That keeper no longer exists")?;
    Ok(store::charter_follows(&root, &k))
}

/// Replace the charter with the one clash writes from the keeper's settings.
#[tauri::command]
pub(crate) fn reset_keeper_charter(id: String) -> Result<(), String> {
    store::checked_id(&id)?;
    let root = store::root();
    let k = store::load(&root, &id).ok_or("That keeper no longer exists")?;
    store::reset_charter(&root, &k).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn write_keeper_file(id: String, file: String, text: String) -> Result<(), String> {
    store::checked_id(&id)?;
    if !FILES.contains(&file.as_str()) {
        return Err(format!("'{file}' is not a keeper file"));
    }
    let dir = store::home(&store::root(), &id);
    if !dir.is_dir() {
        return Err("That keeper no longer exists".into());
    }
    clash::infrastructure::fs::atomic::write_atomic(&dir.join(&file), text.as_bytes())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn get_keeper_settings(state: State<'_, GuiState>) -> KeeperSettingsView {
    settings_view(&state)
}

/// A change to `[keepers]`: a field left out stays as it is.
#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct KeeperSettingsPatch {
    enabled: Option<bool>,
    daily_calls: Option<u32>,
    sleep_after: Option<u32>,
    stash_when_done: Option<bool>,
    workspace: Option<bool>,
    webhooks: Option<bool>,
    keep_calls: Option<u32>,
    page_size: Option<u32>,
}

#[tauri::command]
pub(crate) fn set_keeper_settings(
    state: State<'_, GuiState>,
    patch: KeeperSettingsPatch,
) -> Result<KeeperSettingsView, String> {
    let flag = |v: Option<bool>| v.map(serde_json::Value::Bool);
    let num = |v: Option<u32>| v.map(serde_json::Value::from);
    let sets: Vec<(&str, serde_json::Value)> = [
        ("keepers.enabled", flag(patch.enabled)),
        ("keepers.daily_calls", num(patch.daily_calls)),
        ("keepers.sleep_after", num(patch.sleep_after)),
        ("keepers.stash_when_done", flag(patch.stash_when_done)),
        ("keepers.workspace", flag(patch.workspace)),
        ("keepers.webhooks", flag(patch.webhooks)),
        ("keepers.keep_calls", num(patch.keep_calls)),
        ("keepers.page_size", num(patch.page_size)),
    ]
    .into_iter()
    .filter_map(|(key, v)| Some((key, v?)))
    .collect();
    if !sets.is_empty() {
        state.config.set_json(&sets).map_err(|e| e.to_string())?;
    }
    Ok(settings_view(&state))
}
