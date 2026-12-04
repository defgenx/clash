//! Agent teams in the GUI: presets, installing their roles, starting a lead,
//! and the live view of a running team. Contract: `docs/teams.md`; the core
//! is `clash::infrastructure::teams`.

use std::path::{Path, PathBuf};

use clash::application::teams::{self as t, Adopted, TeamLive, TeamPreset};
use clash::infrastructure::hooks::registry;
use clash::infrastructure::teams::{self as store, Detected, InstallReport, Listed};
use serde::Serialize;
use tauri::State;

use crate::GuiState;

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

fn claude_dir(state: &GuiState) -> PathBuf {
    state.config.get().claude_dir()
}

fn preset(id: &str) -> Result<TeamPreset, String> {
    store::load(&store::root(), id).ok_or_else(|| format!("no team preset {id}"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeamsSettings {
    enabled: bool,
    /// Claude Code settings files that set the teams variable themselves.
    detected: Vec<Detected>,
}

/// `teams.enabled`, and where Claude Code's own settings already set the
/// variable: `~/.claude/settings.json`, and the projects of every preset and
/// registered session.
#[tauri::command]
pub(crate) async fn teams_settings(state: State<'_, GuiState>) -> Result<TeamsSettings, String> {
    let enabled = state.config.get().teams.enabled;
    let dir = claude_dir(&state);
    let detected = blocking(move || {
        let mut projects: Vec<String> = store::list(&store::root())
            .into_iter()
            .map(|p| p.project)
            .collect();
        projects.extend(registry::load().into_values().map(|e| e.cwd));
        projects.sort();
        projects.dedup();
        Ok(store::detect_flags(&dir, &projects))
    })
    .await?;
    Ok(TeamsSettings { enabled, detected })
}

#[tauri::command]
pub(crate) fn set_teams_enabled(state: State<'_, GuiState>, enabled: bool) -> Result<(), String> {
    state
        .config
        .set_json(&[("teams.enabled", serde_json::Value::Bool(enabled))])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Every preset with its install state (`install`: `not-installed` |
/// `installed` | `outdated` | `edited`).
#[tauri::command]
pub(crate) async fn team_presets(state: State<'_, GuiState>) -> Result<Vec<Listed>, String> {
    let dir = claude_dir(&state);
    blocking(move || Ok(store::listing(&store::root(), &dir))).await
}

#[tauri::command]
pub(crate) fn team_templates() -> Vec<TeamPreset> {
    t::templates()
}

#[tauri::command]
pub(crate) async fn team_preset_save(preset: TeamPreset) -> Result<TeamPreset, String> {
    blocking(move || store::save(&store::root(), &preset)).await
}

/// Uninstall (edited role files stay) and remove the preset.
#[tauri::command]
pub(crate) async fn team_preset_delete(
    state: State<'_, GuiState>,
    id: String,
) -> Result<InstallReport, String> {
    let dir = claude_dir(&state);
    blocking(move || store::delete(&store::root(), &dir, &id)).await
}

/// A draft preset from `<project>/.claude/agents/*.md`; not saved.
#[tauri::command]
pub(crate) async fn team_adopt(project: String) -> Result<Adopted, String> {
    blocking(move || store::adopt(Path::new(&project))).await
}

/// `overwriteEdited`: absent writes nothing when a role file was edited and
/// answers `needsDecision`; `false` keeps edits; `true` overwrites them.
#[tauri::command]
pub(crate) async fn team_install(
    state: State<'_, GuiState>,
    id: String,
    overwrite_edited: Option<bool>,
) -> Result<InstallReport, String> {
    let dir = claude_dir(&state);
    blocking(move || {
        store::install(
            &store::root(),
            &dir,
            &preset(&id)?,
            &[],
            store::Extra::AsPreset,
            overwrite_edited,
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn team_uninstall(
    state: State<'_, GuiState>,
    id: String,
) -> Result<InstallReport, String> {
    let dir = claude_dir(&state);
    blocking(move || store::uninstall(&store::root(), &dir, &preset(&id)?)).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Started {
    session_id: String,
}

/// Start a preset's lead in the daemon. `text` replaces the prompt's text
/// (the start dialog's edit); `cwd` defaults to the preset's project.
#[tauri::command]
pub(crate) async fn team_start(
    state: State<'_, GuiState>,
    id: String,
    prompt_id: Option<String>,
    text: Option<String>,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<Started, String> {
    let agents = state.agents();
    let bin = agents.bin(clash::domain::entities::AgentKind::Claude);
    if !crate::bin_available(&bin) {
        return Err(format!(
            "claude not found ({bin}) — set its binary in Settings"
        ));
    }
    let dir = claude_dir(&state);
    let ready = agents.clone();
    let prepared = blocking(move || store::prepare(&ready, &dir, &id, cwd.as_deref())).await?;
    let first = prepared.prompt(prompt_id.as_deref(), text.as_deref())?;
    let session_id = uuid::Uuid::now_v7().to_string();
    let name = store::lead_name(&prepared.preset);
    let base = state.backend.base_dir();
    registry::register_lead(&session_id, &name, &prepared.cwd, &prepared.preset.id, None);
    clash::infrastructure::hooks::save_session_name(base, &session_id, &name, Some(&prepared.cwd));
    clash::infrastructure::hooks::write_session_status(base, &session_id, "starting");
    let launch = store::lead_launch(&agents, &session_id, &prepared, &first);
    let mut control = state.control.lock().await;
    crate::ensure_connected(&mut control).await;
    control
        .create_session(
            &session_id,
            &launch.bin,
            &launch.args,
            Some(&prepared.cwd),
            Some(name),
            cols,
            rows,
            launch.env.clone(),
            launch.raw_startup,
        )
        .await
        .map_err(|e| format!("Failed to spawn session: {e}"))?;
    Ok(Started { session_id })
}

fn lead_running(state: &GuiState, session_id: &str) -> bool {
    state
        .previous
        .lock()
        .unwrap()
        .iter()
        .any(|s| s.id == session_id && s.is_running)
}

/// The team `sessionId` leads — teammates, tasks, messages, what it waits on
/// you for — or `null` when it leads none.
#[tauri::command]
pub(crate) async fn team_live(
    state: State<'_, GuiState>,
    session_id: String,
) -> Result<Option<TeamLive>, String> {
    let running = lead_running(&state, &session_id);
    let dir = claude_dir(&state);
    blocking(move || Ok(store::live(&dir, &registry::load(), &session_id, running))).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Guard {
    active_teammates: u32,
}

/// Teammates a reload, stash, kill or take-over of `sessionId` would end;
/// the frontend asks first when it is not 0.
#[tauri::command]
pub(crate) async fn team_guard(
    state: State<'_, GuiState>,
    session_id: String,
) -> Result<Guard, String> {
    let running = lead_running(&state, &session_id);
    let dir = claude_dir(&state);
    blocking(move || {
        let configs = store::load_configs(&dir);
        let cfg = store::config_for(&configs, &registry::load(), &session_id);
        Ok(Guard {
            active_teammates: t::live_teammates(cfg, running),
        })
    })
    .await
}
