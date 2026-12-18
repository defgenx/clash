//! The Skills page's commands (docs/gui.md → *Skills*): thin wrappers over
//! `clash::infrastructure::skill_admin`, each on the blocking pool, plus the
//! startup update decision over `clash::infrastructure::skills`.

use clash::domain::entities::AgentKind;
use clash::infrastructure::skill_admin::{self as admin, SkillInfo, SkillText};
use tauri::{Manager, State};

use crate::{try_blocking, GuiState};

/// Each installed agent CLI with the folder clash installs its skills into.
pub(crate) fn skill_folders(state: &GuiState) -> Vec<(AgentKind, std::path::PathBuf)> {
    clash::infrastructure::skills::installed_folders(&state.agents().homes())
}

/// What a skills upgrade would touch across every installed agent CLI's
/// folder, computed fresh from disk. The frontend asks at boot: `needsDecision`
/// (an edit in any harness's copy) drives the popup, or the automatic
/// application when `general.skills_update` is not `ask`.
#[tauri::command]
pub(crate) fn get_skills_plan(
    state: State<'_, GuiState>,
) -> clash::infrastructure::skills::SkillsPlan {
    clash::infrastructure::skills::plan_folders(&skill_folders(&state))
}

/// Apply a skills-update decision (`all` | `untouched` | `keep`) to the
/// folders waiting for one, and stamp them, so the question only returns on
/// the next actual upgrade.
#[tauri::command]
pub(crate) fn apply_skills_decision(
    state: State<'_, GuiState>,
    mode: String,
) -> Result<clash::infrastructure::skills::SkillsReport, String> {
    let mode = clash::infrastructure::skills::ApplyMode::parse(&mode)
        .ok_or_else(|| format!("Unknown skills-update mode '{}'", mode))?;
    Ok(clash::infrastructure::skills::apply_decision_folders(
        &skill_folders(&state),
        mode,
    ))
}

/// The startup policy for changed skills, for the Settings field.
#[tauri::command]
pub(crate) fn get_skills_update_mode(state: State<'_, GuiState>) -> String {
    state.config.get().general.skills_update
}

/// Set the startup policy: `ask` shows the popup, the other three apply
/// silently. `ask` resets to the default.
#[tauri::command]
pub(crate) fn set_skills_update_mode(
    state: State<'_, GuiState>,
    mode: String,
) -> Result<String, String> {
    let value = mode.trim().to_ascii_lowercase();
    if !["ask", "all", "untouched", "keep"].contains(&value.as_str()) {
        return Err(format!("Unknown skills-update mode '{}'", mode));
    }
    if value == "ask" {
        state
            .config
            .reset_values(&["general.skills_update"])
            .map_err(|e| e.to_string())?;
    } else {
        state
            .config
            .set_json(&[("general.skills_update", serde_json::Value::String(value))])
            .map_err(|e| e.to_string())?;
    }
    Ok(state.config.get().general.skills_update)
}

/// Every skill of every installed agent CLI: clash's, yours, the enabled
/// plugins' and those turned off.
#[tauri::command]
pub(crate) async fn list_skills(app: tauri::AppHandle) -> Result<Vec<SkillInfo>, String> {
    try_blocking(move || {
        let homes = app.state::<GuiState>().agents().homes();
        Ok(admin::list(&homes, &admin::off_root()))
    })
    .await
}

/// One agent CLI's copy of a skill (`agent` defaults to Claude Code).
#[tauri::command]
pub(crate) async fn get_skill(
    app: tauri::AppHandle,
    name: String,
    agent: Option<String>,
) -> Result<SkillText, String> {
    try_blocking(move || {
        let homes = app.state::<GuiState>().agents().homes();
        let kind = AgentKind::parse(agent.as_deref().unwrap_or_default());
        admin::read(&homes, &admin::off_root(), kind, &name)
    })
    .await
}

/// Make a new skill for `agent` from its name, description and
/// instructions; the `SKILL.md` written.
#[tauri::command]
pub(crate) async fn skill_create(
    app: tauri::AppHandle,
    agent: String,
    name: String,
    description: String,
    instructions: String,
) -> Result<String, String> {
    try_blocking(move || {
        let homes = app.state::<GuiState>().agents().homes();
        let text =
            clash::application::skill_admin::new_skill_text(&name, &description, &instructions)?;
        admin::create(
            &homes,
            &admin::off_root(),
            AgentKind::parse(&agent),
            &name,
            &text,
        )
        .map(|p| p.to_string_lossy().into_owned())
    })
    .await
}

/// Copy `from`'s skill `name` into `to`'s skills folder.
#[tauri::command]
pub(crate) async fn skill_copy(
    app: tauri::AppHandle,
    name: String,
    from: String,
    to: String,
) -> Result<String, String> {
    try_blocking(move || {
        let homes = app.state::<GuiState>().agents().homes();
        admin::copy_to(
            &homes,
            &admin::off_root(),
            &name,
            AgentKind::parse(&from),
            AgentKind::parse(&to),
        )
        .map(|p| p.to_string_lossy().into_owned())
    })
    .await
}

/// Turn one of `agent`'s skills off (`on: false`) or back on.
#[tauri::command]
pub(crate) async fn skill_set_on(
    app: tauri::AppHandle,
    agent: String,
    name: String,
    on: bool,
) -> Result<String, String> {
    try_blocking(move || {
        let homes = app.state::<GuiState>().agents().homes();
        let kind = AgentKind::parse(&agent);
        let off = admin::off_root();
        let path = if on {
            admin::turn_on(&homes, &off, kind, &name)
        } else {
            admin::turn_off(&homes, &off, kind, &name)
        };
        path.map(|p| p.to_string_lossy().into_owned())
    })
    .await
}

/// Write clash's text over `agent`'s copy of its skill `name`.
#[tauri::command]
pub(crate) async fn skill_restore(
    app: tauri::AppHandle,
    agent: String,
    name: String,
) -> Result<String, String> {
    try_blocking(move || {
        let homes = app.state::<GuiState>().agents().homes();
        admin::restore(&homes, AgentKind::parse(&agent), &name)
            .map(|p| p.to_string_lossy().into_owned())
    })
    .await
}
