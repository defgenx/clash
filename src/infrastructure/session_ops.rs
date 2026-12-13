//! Killing a session, once for both frontends: which ids to guard, and the
//! clean-up after the daemon has been told (outside processes, the status
//! file). A kill never touches the session's folder or worktree. The guard itself is
//! `session_list::KillGuard`.

use crate::infrastructure::hooks::{registry, write_session_status};

/// Every id a session answers to. A PTY spawned before a `/clear` keeps the
/// pre-`/clear` id while the registry has moved on, so guarding only the
/// clicked id lets the session come back under a sibling id as a new row.
pub fn ids_to_guard(session_id: &str) -> Vec<String> {
    registry::session_aliases(&registry::load(), session_id)
}

/// After the daemon was told to kill `session_id`: stop the processes it
/// does not own, then write `idle` for every alias, once the process is
/// dead, so a dying agent's Stop hook cannot strand the row in Waiting.
pub async fn finish_kill(session_id: String, mut aliases: Vec<String>, wild_pid: Option<u32>) {
    // A wild or synthetic row is signalled by PID: the id-keyed pgrep below
    // misses `wild-pid-<pid>` rows entirely.
    if let Some(pid) = wild_pid {
        terminate_pid_if_safe(pid).await;
    }
    terminate_claude_process(&session_id).await;
    if !aliases.contains(&session_id) {
        aliases.push(session_id);
    }
    for id in &aliases {
        write_session_status(id, "idle");
    }
}

/// SIGTERM a wild claude PID, then SIGKILL after a 5s grace period if
/// the process is still alive and its cmdline still names `claude` (PID
/// reuse defense via [`process_scan::should_signal`]).
///
/// Used for wild/synthetic rows where the session-id-keyed pgrep can't
/// find the process — a synthetic `wild-pid-<pid>` row carries only the
/// PID, and bare `claude` invocations have no session id in argv to
/// match against.
pub async fn terminate_pid_if_safe(pid: u32) {
    use crate::infrastructure::process_scan::{should_signal, LiveProcessProbe, SignalDecision};
    let probe = LiveProcessProbe;
    if !matches!(should_signal(pid, &probe), SignalDecision::Allow) {
        tracing::info!(
            "Refusing to signal PID {} — no longer claude or already exited",
            pid
        );
        return;
    }
    tracing::info!("Sending SIGTERM to wild claude PID {}", pid);
    let _ = tokio::process::Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .output()
        .await;
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    if matches!(should_signal(pid, &probe), SignalDecision::Allow) {
        tracing::info!("SIGKILL escalation for wild claude PID {}", pid);
        let _ = tokio::process::Command::new("kill")
            .args(["-KILL", &pid.to_string()])
            .output()
            .await;
    }
}

/// Gracefully stop the agent processes outside the daemon that run
/// `session_id` (one opened in a terminal pane): SIGTERM, then SIGKILL after
/// 5 s for those still running it (`process_scan::pids_of_session`).
pub async fn terminate_claude_process(session_id: &str) {
    use crate::infrastructure::process_scan::{pids_of_session, still_runs_session};
    let Ok(output) = tokio::process::Command::new("ps")
        .args(["-A", "-o", "pid=,state=,command="])
        .output()
        .await
    else {
        return;
    };
    let pids = pids_of_session(
        &String::from_utf8_lossy(&output.stdout),
        session_id,
        std::process::id(),
    );
    if pids.is_empty() {
        return;
    }
    for pid in &pids {
        tracing::info!("SIGTERM to PID {} of session {}", pid, session_id);
        signal(*pid, "-TERM").await;
    }
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    let probe = crate::infrastructure::process_scan::LiveProcessProbe;
    for pid in pids {
        if still_runs_session(pid, session_id, &probe) {
            tracing::info!(
                "SIGKILL escalation for PID {} of session {}",
                pid,
                session_id
            );
            signal(pid, "-KILL").await;
        }
    }
}

async fn signal(pid: u32, sig: &str) {
    let _ = tokio::process::Command::new("kill")
        .args([sig, &pid.to_string()])
        .output()
        .await;
}

/// Whether the daemon holds a live process for `session_id`.
pub fn is_alive(infos: &[crate::domain::entities::SessionInfo], session_id: &str) -> bool {
    infos
        .iter()
        .any(|i| i.session_id == session_id && i.is_alive)
}

/// Write each taken follow-up into its session's PTY, as a bracketed paste
/// and one CR (`prompt_queue::pty_paste`). Returns each with its error, if
/// the write failed; the entry is already off the queue either way. A session
/// whose process is gone is an error: the daemon takes input for it silently.
pub async fn deliver_follow_ups(
    daemon: &mut crate::infrastructure::daemon::client::DaemonClient,
    due: Vec<crate::application::prompt_queue::Due>,
) -> Vec<(crate::application::prompt_queue::Due, Option<String>)> {
    let mut out = Vec::with_capacity(due.len());
    if due.is_empty() {
        return out;
    }
    let alive = daemon.list_sessions().await;
    for d in due {
        let sent = match &alive {
            Ok(infos) if !is_alive(infos, &d.session_id) => {
                Err(std::io::Error::other("the session has stopped"))
            }
            _ => {
                daemon
                    .send_input(
                        &d.session_id,
                        &crate::application::prompt_queue::pty_paste(&d.text),
                    )
                    .await
            }
        };
        let error = sent.err().map(|e| {
            tracing::warn!("follow-up delivery failed for {}: {}", d.session_id, e);
            e.to_string()
        });
        out.push((d, error));
    }
    out
}
