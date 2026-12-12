//! Session refresh — gathers the input of the pure session list
//! (`application::session_list`) from disk, hooks, the registry and the
//! daemon.
//!
//! # Architecture
//!
//! ```text
//! gather_sync_input()          IO: disk, hooks, registry, mtimes
//! gather_daemon_input()        IO: daemon IPC
//!         │
//!         ▼
//! session_list::build_session_list()   Pure: filter, merge, overlay, sort
//!         │
//!         ▼
//! session_list::merge_sessions()       In-place merge into store.sessions
//! ```

use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use crate::application::session_list::{wants_team_configs, RefreshInput};
use crate::domain::entities::{Session, SessionInfo};
use crate::domain::registry::ClashSession;

// ── Gathering (IO-touching) ──────────────────────────────────────

/// Gather all synchronous input data (disk + hooks + registry + mtimes).
///
/// Called from `app.rs` before the pure `build_session_list`.
/// The `registry` parameter is pre-loaded (typically from `RegistryCache`) to
/// avoid re-reading `sessions.json` from disk on every refresh cycle.
pub fn gather_sync_input<'a>(
    backend: &crate::infrastructure::fs::backend::FsBackend,
    previous: &'a [Session],
    registry: HashMap<String, ClashSession>,
    teams_enabled: bool,
) -> RefreshInput<'a> {
    use crate::domain::ports::DataRepository;

    // A failed scan must not read as "no sessions" without a trace: the
    // symptom is every disk-backed row vanishing for a cycle.
    let disk_sessions = backend.load_sessions().unwrap_or_else(|e| {
        tracing::warn!("session scan failed: {}", e);
        Vec::new()
    });
    let hook_statuses = crate::infrastructure::hooks::read_all_statuses(backend.base_dir());
    let saved_names = crate::infrastructure::hooks::read_all_session_names(backend.base_dir());

    // Pre-fetch JSONL mtimes for all disk sessions so hook freshness checks
    // can be done without IO inside the pure builder.
    let jsonl_mtimes = disk_sessions
        .iter()
        .filter_map(|s| {
            backend
                .session_jsonl_mtime(&s.project, &s.id)
                .map(|mtime| ((s.project.clone(), s.id.clone()), mtime))
        })
        .collect();

    RefreshInput {
        disk_sessions,
        hook_statuses,
        daemon_infos: None,
        saved_names,
        previous_sessions: previous,
        jsonl_mtimes,
        wild_processes: Vec::new(),
        externally_opened: HashSet::new(),
        team_configs: if wants_team_configs(teams_enabled, &registry) {
            crate::infrastructure::teams::load_configs(backend.base_dir())
        } else {
            Vec::new()
        },
        team_runs: if teams_enabled {
            crate::infrastructure::team_runs::list(&crate::infrastructure::team_runs::root())
        } else {
            Vec::new()
        },
        registry,
        now: SystemTime::now(),
    }
}

/// Gather daemon input (async IPC). Returns `None` if daemon is unreachable.
pub async fn gather_daemon_input(
    daemon: &mut crate::infrastructure::daemon::client::DaemonClient,
) -> Option<Vec<SessionInfo>> {
    if !daemon.is_connected() {
        return None;
    }
    daemon.list_sessions().await.ok()
}
