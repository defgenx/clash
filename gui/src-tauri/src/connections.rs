//! Settings → Connections and the first-launch checklist: the list
//! (`application::connections`), each connection's check, and the hook
//! reinstall. Checks block, so they run on the blocking pool. Design:
//! `docs/gui.md` → *Connections*.

use clash::application::connections::{Connection, McpServer, TestResult};
use clash::infrastructure::connections::{self as io, Live};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::GuiState;

/// What this process knows that config and disk do not: the remote server
/// and its tunnel. Read from `get_remote_info`'s answer, the server's own
/// account of itself.
fn live(app: &AppHandle) -> Live {
    let info = serde_json::to_value(crate::remote::get_remote_info(app.clone()))
        .unwrap_or(serde_json::Value::Null);
    let text = |v: &serde_json::Value| v.as_str().map(str::to_string);
    let tunnel = crate::tunnel::status();
    let ssh = app.state::<GuiState>().config.get().remote.tunnel == "ssh";
    Live {
        served_here: true,
        listening: text(&info["listening"]),
        error: text(&info["error"]),
        devices: info["devices"].as_array().map_or(0, Vec::len),
        tunnel_state: tunnel.state.to_string(),
        tunnel_url: tunnel.url.clone(),
        tunnel_error: if ssh {
            Some(crate::tunnel::ssh_message(&tunnel)).filter(|m| !m.is_empty())
        } else {
            tunnel.error.clone()
        },
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConnectionsView {
    rows: Vec<Connection>,
    /// Claude Code's MCP servers, names and states only.
    mcp: Vec<McpServer>,
    /// `claude mcp list` was asked, so `mcp` carries states.
    mcp_checked: bool,
}

fn view(app: &AppHandle) -> ConnectionsView {
    let cfg = app.state::<GuiState>().config.get();
    let facts = io::facts(&cfg, &live(app));
    ConnectionsView {
        rows: clash::application::connections::status(&facts),
        mcp: facts.mcp,
        mcp_checked: facts.mcp_checked,
    }
}

/// The list as it stands. Files and `PATH` lookups only, but off the async
/// workers all the same: it is asked on every Settings open.
#[tauri::command]
pub(crate) async fn connections_status(app: AppHandle) -> Result<ConnectionsView, String> {
    tauri::async_runtime::spawn_blocking(move || view(&app))
        .await
        .map_err(|e| e.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TestAnswer {
    result: Option<TestResult>,
    view: ConnectionsView,
}

/// Run one connection's check. `send` lets a Slack or Discord webhook test
/// post its message; without it nothing leaves but read-only calls.
#[tauri::command]
pub(crate) async fn connection_test(
    app: AppHandle,
    id: String,
    send: bool,
) -> Result<TestAnswer, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let cfg = app.state::<GuiState>().config.get();
        let result = io::test(&cfg, &id, send);
        TestAnswer {
            result,
            view: view(&app),
        }
    })
    .await
    .map_err(|e| e.to_string())
}

/// Write clash's status hooks again (Claude Code's, OMP's, Hermes's plugin):
/// the fix for a hooks row that says "not installed".
#[tauri::command]
pub(crate) async fn connections_install_hooks(
    app: AppHandle,
    state: State<'_, GuiState>,
) -> Result<ConnectionsView, String> {
    let base = state.backend.base_dir().to_path_buf();
    let cfg = state.config.get();
    tauri::async_runtime::spawn_blocking(move || {
        clash::infrastructure::hooks::install_hooks(&base).map_err(|e| e.to_string())?;
        if cfg.hermes_home().is_dir() {
            clash::infrastructure::hooks::ensure_hermes_plugin(
                &cfg.hermes_home(),
                &cfg.general.hermes_bin,
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(view(&app))
    })
    .await
    .map_err(|e| e.to_string())?
}
