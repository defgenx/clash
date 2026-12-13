//! Teams in the GUI: presets, exporting their roles as Claude Code subagent
//! files, starting a team, and the live view of a running one. Contract:
//! `docs/teams.md`; the core is `clash::infrastructure::{teams, team_runs}`.

use std::path::{Path, PathBuf};

use clash::application::teams::{self as t, Adopted, TeamLive, TeamPreset};
use clash::infrastructure::hooks::registry;
use clash::infrastructure::team_runs as runs;
use clash::infrastructure::teams::{self as store, InstallReport, Listed};
use serde::Serialize;
use tauri::State;

use crate::{try_blocking, GuiState};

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
}

/// `teams.enabled`.
#[tauri::command]
pub(crate) fn teams_settings(state: State<'_, GuiState>) -> TeamsSettings {
    TeamsSettings {
        enabled: state.config.get().teams.enabled,
    }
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
    try_blocking(move || Ok(store::listing(&store::root(), &dir))).await
}

#[tauri::command]
pub(crate) fn team_templates() -> Vec<TeamPreset> {
    t::templates()
}

#[tauri::command]
pub(crate) async fn team_preset_save(preset: TeamPreset) -> Result<TeamPreset, String> {
    try_blocking(move || store::save(&store::root(), &preset)).await
}

/// Uninstall (edited role files stay) and remove the preset.
#[tauri::command]
pub(crate) async fn team_preset_delete(
    state: State<'_, GuiState>,
    id: String,
) -> Result<InstallReport, String> {
    let dir = claude_dir(&state);
    try_blocking(move || store::delete(&store::root(), &dir, &id)).await
}

/// A draft preset from `<project>/.claude/agents/*.md`; not saved.
#[tauri::command]
pub(crate) async fn team_adopt(project: String) -> Result<Adopted, String> {
    try_blocking(move || store::adopt(Path::new(&project))).await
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
    try_blocking(move || {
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
    try_blocking(move || store::uninstall(&store::root(), &dir, &preset(&id)?)).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Started {
    session_id: String,
}

/// Start a preset's team: its lead in the daemon, on the preset's agent,
/// and a run whose members clash starts as the lead hands them work. `text`
/// replaces the prompt's text (the start dialog's edit); `cwd` defaults to
/// the preset's project.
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
    let ready = agents.clone();
    let prepared = try_blocking(move || store::prepare(&ready, &id, cwd.as_deref())).await?;
    let first = prepared.prompt(prompt_id.as_deref(), text.as_deref())?;
    let session_id = uuid::Uuid::now_v7().to_string();
    let name = store::lead_name(&prepared.preset);
    let run = runs::begin(
        &prepared.preset,
        &session_id,
        &prepared.cwd,
        runs::Begin::default(),
    )?;
    registry::register_lead(
        &session_id,
        &name,
        &prepared.cwd,
        run.members[0].kind(),
        &prepared.preset.id,
        None,
    );
    clash::infrastructure::hooks::save_session_name(&session_id, &name, Some(&prepared.cwd));
    clash::infrastructure::hooks::write_session_status(&session_id, "starting");
    let launch = runs::lead_launch(&agents, &session_id, &run, &first);
    let mut control = state.control.lock().await;
    crate::ensure_connected(&mut control).await;
    let spawned = control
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
        .await;
    if let Err(e) = spawned {
        crate::withdraw_start(&mut control, &session_id).await;
        return Err(format!("Failed to spawn session: {e}"));
    }
    Ok(Started { session_id })
}

fn sessions(state: &GuiState) -> Vec<clash::domain::entities::Session> {
    state.previous.lock().unwrap().clone()
}

/// The team `sessionId` leads or belongs to — members, tasks, messages,
/// what it waits on you for — or `null` when it is in none. A team Claude
/// Code runs itself is read from its own files.
#[tauri::command]
pub(crate) async fn team_live(
    state: State<'_, GuiState>,
    session_id: String,
) -> Result<Option<TeamLive>, String> {
    let rows = sessions(&state);
    let dir = claude_dir(&state);
    try_blocking(move || {
        if let Some((run, _)) = runs::find_by_session(&runs::root(), &session_id) {
            return Ok(Some(clash::application::team_run::live_view(&run, &rows)));
        }
        let running = rows.iter().any(|s| s.id == session_id && s.is_running);
        Ok(store::live(&dir, &registry::load(), &session_id, running))
    })
    .await
}

/// You message a member of `sessionId`'s team, or `all` of them.
#[tauri::command]
pub(crate) async fn team_send(session_id: String, to: String, text: String) -> Result<(), String> {
    try_blocking(move || {
        let root = runs::root();
        let (run, _) =
            runs::find_by_session(&root, &session_id).ok_or("this session is in no clash team")?;
        let now = clash::infrastructure::clock::now_ms();
        runs::update(&root, &run.id, |r| {
            clash::application::team_run::send(
                r,
                clash::application::team_run::YOU,
                &to,
                &text,
                now,
            )
        })
        .map_err(|e| e.to_string())?
        .ok_or("that team's run is gone")?
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Guard {
    active_teammates: u32,
    /// A clash team: a stash or reload only pauses its members.
    resumes: bool,
}

/// Teammates a reload, stash, kill or take-over of `sessionId` would end;
/// the frontend asks first when it is not 0.
#[tauri::command]
pub(crate) async fn team_guard(
    state: State<'_, GuiState>,
    session_id: String,
) -> Result<Guard, String> {
    let rows = sessions(&state);
    let dir = claude_dir(&state);
    try_blocking(move || {
        if let Some(run) = runs::load(&runs::root(), &session_id) {
            return Ok(Guard {
                active_teammates: clash::application::team_run::running_members(&run, &rows),
                resumes: true,
            });
        }
        let running = rows.iter().any(|s| s.id == session_id && s.is_running);
        let configs = store::load_configs(&dir);
        let cfg = clash::application::teams::config_for(&configs, &registry::load(), &session_id);
        Ok(Guard {
            active_teammates: t::live_teammates(cfg, running),
            resumes: false,
        })
    })
    .await
}
