//! Keepers in the GUI: the host the shared engine
//! (`clash::infrastructure::keeper_driver`) runs through — this window's
//! daemon connection, prompt queue and attached terminals — plus the Tauri
//! commands behind the ◉ Keepers view. Contract: `docs/keepers.md`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use clash::application::keeper as rules;
use clash::domain::entities::{Session, SessionStatus};
use clash::domain::keeper::{Keeper, KeeperView};
use clash::domain::ports::WorkflowRepository;
use clash::infrastructure::agent::{Agents, Launch};
use clash::infrastructure::hooks::registry::ClashSession;
use clash::infrastructure::keeper_driver::{self as driver, KeeperDriver, KeeperHost};
use clash::infrastructure::keepers::{self as store, now_ms};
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
    async fn send_input(&mut self, sid: &str, bytes: &[u8]) -> Result<(), String> {
        let mut control = self.state.control.lock().await;
        crate::ensure_connected(&mut control).await;
        control
            .send_input(sid, bytes)
            .await
            .map_err(|e| e.to_string())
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
    /// Whether each Slack token is set — the tokens never leave the backend.
    slack_app_set: bool,
    slack_bot_set: bool,
    /// The Socket Mode connection, in words.
    slack_status: String,
    /// Whether the remote server is on (a webhook needs it).
    remote_on: bool,
}

fn settings_view(state: &GuiState) -> KeeperSettingsView {
    let cfg = state.config.get();
    let k = cfg.keepers.clone();
    KeeperSettingsView {
        enabled: k.enabled,
        daily_calls: k.daily_calls,
        sleep_after: k.sleep_after,
        slack_app_set: !k.slack_app_token.trim().is_empty(),
        slack_bot_set: !k.slack_bot_token.trim().is_empty(),
        slack_status: clash::infrastructure::keeper_slack::status(),
        remote_on: cfg.remote.enabled,
    }
}

fn checked_id(id: &str) -> Result<(), String> {
    if store::valid_id(id) {
        Ok(())
    } else {
        Err(format!("invalid keeper id '{id}'"))
    }
}

#[tauri::command]
pub(crate) fn list_keepers() -> Vec<KeeperView> {
    driver::list_views(&store::root())
}

/// The keepers as a paired phone lists them: what the desktop's cards show,
/// minus anything only the desktop edits.
pub(crate) fn phone_keepers(app: &tauri::AppHandle) -> serde_json::Value {
    let settings = settings_view(&app.state::<GuiState>());
    let views: Vec<serde_json::Value> = list_keepers()
        .into_iter()
        .map(|mut v| {
            v.calls.truncate(10);
            let mut j = serde_json::to_value(&v).unwrap_or_default();
            j["keeper"]["cwd"] = serde_json::Value::Null;
            j["home"] = serde_json::Value::Null;
            j
        })
        .collect();
    serde_json::json!({ "settings": settings, "keepers": views })
}

/// Create (empty id) or update a keeper. Its session id and creation time
/// are clash's, never the caller's.
#[tauri::command]
pub(crate) fn save_keeper(app: tauri::AppHandle, keeper: Keeper) -> Result<Keeper, String> {
    let root = store::root();
    let mut k = rules::normalize(keeper)?;
    if k.id.is_empty() {
        k.id = store::new_id(&root, &k.name);
        k.session_id = String::new();
        k.created_at = now_ms();
    } else {
        checked_id(&k.id)?;
        let old = store::load(&root, &k.id).ok_or("That keeper no longer exists")?;
        k.session_id = old.session_id;
        k.created_at = old.created_at;
    }
    store::save(&root, &k).map_err(|e| e.to_string())?;
    changed(&app);
    Ok(k)
}

/// Delete a keeper's folder. Its session, if any, is the caller's to kill
/// first (the ordinary kill path, so it is unregistered like any other).
#[tauri::command]
pub(crate) fn remove_keeper(app: tauri::AppHandle, id: String) -> Result<(), String> {
    checked_id(&id)?;
    store::remove(&store::root(), &id).map_err(|e| e.to_string())?;
    changed(&app);
    Ok(())
}

#[tauri::command]
pub(crate) fn set_keeper_paused(
    app: tauri::AppHandle,
    id: String,
    paused: bool,
) -> Result<(), String> {
    driver::set_paused(&store::root(), &id, paused)?;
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

const FILES: [&str; 2] = ["charter.md", "notebook.md"];

#[tauri::command]
pub(crate) fn read_keeper_file(id: String, file: String) -> Result<String, String> {
    checked_id(&id)?;
    if !FILES.contains(&file.as_str()) {
        return Err(format!("'{file}' is not a keeper file"));
    }
    Ok(std::fs::read_to_string(store::home(&store::root(), &id).join(&file)).unwrap_or_default())
}

#[tauri::command]
pub(crate) fn write_keeper_file(id: String, file: String, text: String) -> Result<(), String> {
    checked_id(&id)?;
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

/// Patch `[keepers]`; `None` leaves a value as it is.
#[tauri::command]
pub(crate) fn set_keeper_settings(
    state: State<'_, GuiState>,
    enabled: Option<bool>,
    daily_calls: Option<u32>,
    sleep_after: Option<u32>,
    slack_app_token: Option<String>,
    slack_bot_token: Option<String>,
) -> Result<KeeperSettingsView, String> {
    let mut sets: Vec<(&str, serde_json::Value)> = Vec::new();
    if let Some(v) = slack_app_token {
        sets.push((
            "keepers.slack_app_token",
            serde_json::Value::String(v.trim().into()),
        ));
    }
    if let Some(v) = slack_bot_token {
        sets.push((
            "keepers.slack_bot_token",
            serde_json::Value::String(v.trim().into()),
        ));
    }
    if let Some(v) = enabled {
        sets.push(("keepers.enabled", serde_json::Value::Bool(v)));
    }
    if let Some(v) = daily_calls {
        sets.push(("keepers.daily_calls", serde_json::Value::from(v)));
    }
    if let Some(v) = sleep_after {
        sets.push(("keepers.sleep_after", serde_json::Value::from(v)));
    }
    if !sets.is_empty() {
        state.config.set_json(&sets).map_err(|e| e.to_string())?;
    }
    Ok(settings_view(&state))
}
