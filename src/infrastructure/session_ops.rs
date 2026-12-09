//! Killing a session, once for both frontends: which ids to guard, and the
//! clean-up after the daemon has been told (outside processes, tmux,
//! worktree, the status file). The guard itself is
//! `session_list::KillGuard`.

use crate::infrastructure::hooks::{registry, write_session_status};

/// Every id a session answers to. A PTY spawned before a `/clear` keeps the
/// pre-`/clear` id while the registry has moved on, so guarding only the
/// clicked id lets the session come back under a sibling id as a new row.
pub fn ids_to_guard(session_id: &str) -> Vec<String> {
    registry::session_aliases(&registry::load(), session_id)
}

/// After the daemon was told to kill `session_id`: stop the processes it
/// does not own, its tmux session and worktree, then write `idle` for every
/// alias, once the process is dead, so a dying agent's Stop hook cannot
/// strand the row in Waiting.
pub async fn finish_kill(
    base_dir: std::path::PathBuf,
    session_id: String,
    mut aliases: Vec<String>,
    worktree: Option<String>,
    wild_pid: Option<u32>,
    remove_worktree: bool,
) {
    // A wild or synthetic row is signalled by PID: the id-keyed pgrep below
    // misses `wild-pid-<pid>` rows entirely.
    if let Some(pid) = wild_pid {
        terminate_pid_if_safe(pid).await;
    }
    terminate_claude_process(&session_id).await;
    if let Some(wt) = worktree {
        kill_tmux_session(&wt).await;
        if remove_worktree {
            remove_git_worktree(&wt).await;
        }
    }
    if !aliases.contains(&session_id) {
        aliases.push(session_id);
    }
    for id in &aliases {
        write_session_status(&base_dir, id, "idle");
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

/// Gracefully stop external Claude Code processes for a session.
pub async fn terminate_claude_process(session_id: &str) {
    let output = tokio::process::Command::new("pgrep")
        .args(["-f", &format!("(claude|omp|hermes).*{}", session_id)])
        .output()
        .await;

    if let Ok(output) = output {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                if let Ok(pid) = line.trim().parse::<u32>() {
                    let our_pid = std::process::id();
                    if pid == our_pid {
                        continue;
                    }
                    tracing::info!(
                        "Sending SIGTERM to Claude process PID {} for session {}",
                        pid,
                        session_id
                    );
                    let _ = tokio::process::Command::new("kill")
                        .args(["-TERM", &pid.to_string()])
                        .output()
                        .await;
                }
            }

            // Escalate to SIGKILL after 5 seconds
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            for line in stdout.lines() {
                if let Ok(pid) = line.trim().parse::<u32>() {
                    let our_pid = std::process::id();
                    if pid == our_pid {
                        continue;
                    }
                    let _ = tokio::process::Command::new("kill")
                        .args(["-KILL", &pid.to_string()])
                        .output()
                        .await;
                }
            }
        }
    }

    let _ = tokio::process::Command::new("pkill")
        .args([
            "-TERM",
            "-f",
            &format!("(claude|omp|hermes).*{}", session_id),
        ])
        .output()
        .await;
}

/// Remove a git worktree if the path is one (`.git` is a file, not a directory).
pub async fn remove_git_worktree(worktree_path: &str) {
    let git_file = std::path::Path::new(worktree_path).join(".git");
    if !git_file.is_file() {
        return; // not a worktree
    }
    let result = tokio::process::Command::new("git")
        .args(["worktree", "remove", "--force", worktree_path])
        .output()
        .await;
    match result {
        Ok(output) if output.status.success() => {
            tracing::info!("Removed git worktree '{}'", worktree_path);
        }
        Ok(output) => {
            tracing::debug!(
                "git worktree remove failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Err(e) => {
            tracing::debug!("Failed to run git worktree remove: {}", e);
        }
    }
}

/// Kill a tmux session by worktree name.
pub async fn kill_tmux_session(worktree: &str) {
    // Claude creates tmux sessions named after the worktree
    let result = tokio::process::Command::new("tmux")
        .args(["kill-session", "-t", worktree])
        .output()
        .await;
    match result {
        Ok(output) if output.status.success() => {
            tracing::info!("Killed tmux session '{}'", worktree);
        }
        Ok(_) => {
            tracing::debug!("No tmux session '{}' found", worktree);
        }
        Err(e) => {
            tracing::debug!("tmux not available: {}", e);
        }
    }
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
