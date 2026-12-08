//! Resources and disk space: the commands behind the desktop's dialog. The
//! model is `application::resources` / `application::disk_space`, the IO
//! `infrastructure::resources` / `infrastructure::disk_space`; every scan
//! and cleaner runs on the blocking pool. `docs/gui.md` → *Resources and
//! disk space*.

use clash::application::{disk_space::Spot, resources as pure};
use clash::infrastructure::connections::RunControl;
use clash::infrastructure::{disk_space, resources};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{Emitter, State};

use crate::workflows::{cleanup_root, running_session_cwds};
use crate::{try_blocking, GuiState};

/// The daemon's terminals, named from the displayed session list.
async fn terminals(state: &GuiState) -> Vec<pure::Terminal> {
    let infos = {
        let mut control = state.control.lock().await;
        crate::ensure_connected(&mut control).await;
        control.list_sessions().await.unwrap_or_default()
    };
    let rows = state.previous.lock().unwrap().clone();
    let by_id: HashMap<&str, _> = rows.iter().map(|s| (s.id.as_str(), s)).collect();
    infos
        .iter()
        .map(|i| pure::terminal_from(i, by_id.get(i.session_id.as_str()).copied()))
        .collect()
}

/// Memory and CPU now: clash, each terminal and what it runs.
#[tauri::command]
pub(crate) async fn resources_snapshot(
    state: State<'_, GuiState>,
) -> Result<pure::Snapshot, String> {
    let terms = terminals(&state).await;
    try_blocking(move || {
        let procs = resources::processes()?;
        Ok(pure::Snapshot {
            cpus: resources::cpus(),
            ..pure::snapshot(
                &procs,
                &terms,
                std::process::id(),
                resources::memory_total(),
            )
        })
    })
    .await
}

/// Stop one process a terminal runs (never the session's own child).
#[tauri::command]
pub(crate) async fn resources_stop_process(
    state: State<'_, GuiState>,
    pid: u32,
) -> Result<(), String> {
    let terms = terminals(&state).await;
    try_blocking(move || resources::stop(pid, &terms)).await
}

#[derive(Serialize)]
pub(crate) struct SpaceScan {
    root: String,
    spots: Vec<Spot>,
    /// The disk the workspace is on, measured after the scan.
    volume: Option<disk_space::Volume>,
}

#[derive(Clone, Serialize)]
struct ScanEvent {
    token: u64,
    #[serde(flatten)]
    step: disk_space::ScanStep,
}

/// The scan running now, by its token: one at a time, as the dialog runs them.
static SCAN: Mutex<Option<(u64, Arc<RunControl>)>> = Mutex::new(None);

/// What clash can free: build output in the workspace, caches, Docker. Each
/// step is announced as a `disk-scan` event under `token`, a stage's first
/// and last always, the ones between at most every 100 ms. Paused, resumed
/// and stopped by `disk_space_scan_control`; a stopped scan answers `stopped`.
#[tauri::command]
pub(crate) async fn disk_space_scan(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    root: Option<String>,
    token: u64,
) -> Result<SpaceScan, String> {
    let root = cleanup_root(&state, root)?;
    let sessions = running_session_cwds(&state);
    let ctl = Arc::new(RunControl::default());
    if let Some((_, old)) = SCAN.lock().unwrap().replace((token, ctl.clone())) {
        old.stop();
    }
    let out = try_blocking(move || {
        let last = Mutex::new(None::<(&'static str, Instant)>);
        let progress = |step: disk_space::ScanStep| {
            let mut last = last.lock().unwrap();
            let edge = step.done == 0 || step.done >= step.total;
            let due = last.is_none_or(|(stage, at)| {
                stage != step.stage || at.elapsed() >= Duration::from_millis(100)
            });
            if edge || due {
                *last = Some((step.stage, Instant::now()));
                let _ = app.emit("disk-scan", ScanEvent { token, step });
            }
        };
        Ok(SpaceScan {
            spots: disk_space::scan(&root, sessions, &progress, &ctl)?,
            volume: disk_space::volume(&root),
            root: root.to_string_lossy().into_owned(),
        })
    })
    .await;
    let mut held = SCAN.lock().unwrap();
    if held.as_ref().is_some_and(|(t, _)| *t == token) {
        *held = None;
    }
    out
}

/// Pause, resume or stop the scan `token` names (`pause` | `resume` | `stop`).
/// A scan already over is no error: there is nothing left to control.
#[tauri::command]
pub(crate) fn disk_space_scan_control(token: u64, action: String) -> Result<(), String> {
    let held = SCAN.lock().unwrap();
    let Some((_, ctl)) = held.as_ref().filter(|(t, _)| *t == token) else {
        return Ok(());
    };
    match action.as_str() {
        "pause" => ctl.pause(true),
        "resume" => ctl.pause(false),
        "stop" => ctl.stop(),
        other => return Err(format!("unknown scan action: {other}")),
    }
    Ok(())
}

/// Free the picked spots, each re-checked first.
#[tauri::command]
pub(crate) async fn disk_space_run(
    state: State<'_, GuiState>,
    root: Option<String>,
    ids: Vec<String>,
) -> Result<disk_space::Outcome, String> {
    let root = cleanup_root(&state, root)?;
    let sessions = running_session_cwds(&state);
    try_blocking(move || Ok(disk_space::run_clean(&ids, &root, sessions))).await
}
