//! Killing a session, once for both frontends: which ids to guard, and the
//! clean-up after the daemon has been told (outside processes, the status
//! file). A kill never touches the session's folder or worktree. The guard itself is
//! `session_list::KillGuard`.

use crate::application::agent_console::DraftBack;
use crate::infrastructure::daemon::client::DaemonClient;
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

/// How long the agent gets to clear its input box once asked to.
const ASIDE_SETTLE: std::time::Duration = std::time::Duration::from_millis(700);
const ASIDE_POLL: std::time::Duration = std::time::Duration::from_millis(30);

/// Presses of one key that clears a line at a time: a longer draft stays.
const ASIDE_PRESSES: usize = 60;
/// The message is drawn in the input box, then leaves it: looked at sooner,
/// an empty box may be the one from before.
const BACK_AFTER: std::time::Duration = std::time::Duration::from_millis(250);
/// How long the message gets to leave the box before the draft stays aside.
const BACK_SETTLE: std::time::Duration = std::time::Duration::from_secs(3);

/// A draft put aside, to bring back once the message is written.
#[must_use = "the draft stays aside until `bring_back`"]
#[derive(Default)]
pub struct Aside(Option<DraftBack>);

/// Put what is typed and not sent in the session's input box aside, before a
/// message is pasted there: the two would be sent as one
/// (`AgentConsole::draft_aside`).
pub async fn set_draft_aside(
    daemon: &mut DaemonClient,
    session_id: &str,
    agent: crate::domain::entities::AgentKind,
) -> std::io::Result<Aside> {
    let nothing = Ok(Aside(None));
    let Some(how) = crate::application::agent_console::console(agent).draft_aside() else {
        return nothing;
    };
    let Some(mut left) = daemon.screen(session_id).await?.1.draft else {
        return nothing;
    };
    for key in how.put {
        for _ in 0..ASIDE_PRESSES {
            daemon.send_input(session_id, key).await?;
            match draft_after(daemon, session_id, &left).await? {
                None => return Ok(Aside(how.back)),
                // The key takes no more of it: the next one may.
                Some(same) if same == left => break,
                Some(less) => left = less,
            }
        }
    }
    tracing::warn!("the text in {session_id}'s input box could not be put aside");
    nothing
}

/// The draft once it is no longer `was`, or `was` when nothing changed it.
async fn draft_after(
    daemon: &mut DaemonClient,
    session_id: &str,
    was: &str,
) -> std::io::Result<Option<String>> {
    let until = std::time::Instant::now() + ASIDE_SETTLE;
    loop {
        tokio::time::sleep(ASIDE_POLL).await;
        let now = daemon.screen(session_id).await?.1.draft;
        if now.as_deref() != Some(was) || std::time::Instant::now() >= until {
            return Ok(now);
        }
    }
}

impl Aside {
    /// Bring the draft back into the box the message has left. The message is
    /// written by then, so a failure is only logged.
    pub async fn bring_back(self, daemon: &mut DaemonClient, session_id: &str) {
        let Some(back) = self.0 else {
            return;
        };
        tokio::time::sleep(BACK_AFTER).await;
        let until = std::time::Instant::now() + BACK_SETTLE;
        while std::time::Instant::now() < until {
            tokio::time::sleep(ASIDE_POLL).await;
            let Ok((lines, view)) = daemon.screen(session_id).await else {
                break;
            };
            if view.draft.is_none() && (back.ready)(&lines) {
                if daemon.send_input(session_id, back.key).await.is_ok() {
                    return;
                }
                break;
            }
        }
        tracing::warn!("the text put aside in {session_id} was not brought back");
    }
}

/// Write each taken follow-up into its session's PTY, as a bracketed paste
/// and one CR (`prompt_queue::pty_paste`). Returns each with its error, if
/// the write failed; the entry is already off the queue either way. A session
/// whose process is gone is an error: the daemon takes input for it silently.
pub async fn deliver_follow_ups(
    daemon: &mut DaemonClient,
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
                let aside = set_draft_aside(daemon, &d.session_id, d.agent)
                    .await
                    .unwrap_or_else(|e| {
                        tracing::warn!("{}'s input box was not read: {e}", d.session_id);
                        Aside::default()
                    });
                let sent = daemon
                    .send_input(
                        &d.session_id,
                        &crate::application::prompt_queue::pty_paste(&d.text),
                    )
                    .await;
                aside.bring_back(daemon, &d.session_id).await;
                sent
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
