//! Prompting a session from the Conversation view (`docs/gui.md` →
//! *Conversation and subagents* → *Prompting*): send a message, read the
//! question on screen, press a key, list the slash commands. Every path
//! writes through the daemon's control connection, so none needs a terminal
//! attached. What a message does is `application::conversation_input`.

use clash::application::agent_console::{console, Capabilities};
use clash::application::conversation_input::{self as input, Plan, Refusal};
use clash::application::prompt_queue::{self, EnqueueError};
use clash::application::remote::{key_bytes, screen_prompt, ScreenPrompt};
use clash::application::slash_commands::SlashCommand;
use clash::domain::entities::Session;
use tauri::{AppHandle, Manager, State};

use crate::GuiState;

/// What `conversation_send` did, and how many follow-ups now wait for the
/// session.
#[derive(serde::Serialize)]
pub(crate) struct Sent {
    outcome: &'static str,
    queued: usize,
}

/// The session's row as the sidebar lists it, the status it had one refresh
/// before that, and what is queued for it.
fn listed(
    state: &GuiState,
    session_id: &str,
) -> Result<
    (
        Session,
        Option<clash::domain::entities::SessionStatus>,
        usize,
    ),
    String,
> {
    let session = state
        .previous
        .lock()
        .unwrap()
        .iter()
        .find(|s| s.id == session_id)
        .cloned()
        .ok_or_else(|| "unknown session".to_string())?;
    let earlier = state
        .earlier_statuses
        .lock()
        .unwrap()
        .get(session_id)
        .copied();
    let queued = state.prompt_queue.lock().unwrap().count(session_id);
    Ok((session, earlier, queued))
}

/// The question on a session's screen right now, read on a connection of its
/// own (fresher than the list, which is a poll old).
async fn live_prompt(session_id: &str) -> Result<Option<ScreenPrompt>, String> {
    let (lines, _, _) = crate::watch_screen(session_id.to_string(), None, 0).await?;
    Ok(screen_prompt(&lines))
}

/// Send `text` to a session: pasted now (`sent`), queued for when it is idle
/// (`queued`), or queued after starting a stashed session (`started`).
/// `when` is `auto` or `now`. A refusal's text leads with a machine prefix:
/// `empty:`, `too-long:`, `prompting:`, `busy:`, `foreign:`, `queue-full:`.
///
/// The control connection is held from the read of the queue to the write, so
/// the refresh's own delivery (`list_sessions`) cannot slip a queued message
/// past one sent meanwhile.
#[tauri::command]
pub(crate) async fn conversation_send(
    state: State<'_, GuiState>,
    session_id: String,
    text: String,
    when: String,
) -> Result<Sent, String> {
    let when = input::When::parse(&when).ok_or_else(|| format!("unknown when: {when}"))?;
    let text = input::prepare(&text).map_err(|r| r.message())?;
    let mut control = state.control.lock().await;
    let (session, earlier, queued) = listed(&state, &session_id)?;
    let plan = input::decide(&session, earlier, queued, when).map_err(|r| r.message())?;
    if plan.enqueues() {
        input::check_room(queued).map_err(|r| r.message())?;
    }
    let queued = match plan {
        Plan::Paste | Plan::Interject => {
            let shown = live_prompt(&session_id).await?;
            input::confirm_screen(plan, shown.is_some()).map_err(|r| r.message())?;
            let body = if plan == Plan::Interject {
                console(session.agent).interjection().apply(&text)
            } else {
                Some(text)
            }
            .ok_or_else(|| Refusal::Busy.message())?;
            crate::write_input(&mut control, &session_id, &prompt_queue::pty_paste(&body)).await?;
            queued
        }
        Plan::Queue | Plan::Start => {
            if plan == Plan::Start {
                drop(control);
                crate::start_in_daemon(&state, &session_id, 120, 40).await?;
            }
            let mut q = state.prompt_queue.lock().unwrap();
            q.enqueue(&session_id, &text).map_err(|e| match e {
                EnqueueError::Full => Refusal::QueueFull.message(),
                EnqueueError::Empty => Refusal::Empty.message(),
            })?;
            q.count(&session_id)
        }
    };
    Ok(Sent {
        outcome: plan.outcome(),
        queued,
    })
}

/// The question on a session's screen, with the screen's fingerprint.
#[derive(serde::Serialize)]
pub(crate) struct ConversationScreen {
    prompt: Option<ScreenPrompt>,
    hash: String,
}

/// The numbered question a session shows right now, if any. One read, no
/// hold: the frontend polls while a session is prompting. Refused (`foreign:`,
/// `stopped:`) for a session whose PTY is not this clash's.
#[tauri::command]
pub(crate) async fn conversation_screen(
    state: State<'_, GuiState>,
    session_id: String,
) -> Result<ConversationScreen, String> {
    let (session, _, _) = listed(&state, &session_id)?;
    input::on_pty(&session).map_err(|r| r.message())?;
    let (lines, _, hash) = crate::watch_screen(session_id, None, 0).await?;
    Ok(ConversationScreen {
        prompt: screen_prompt(&lines),
        hash,
    })
}

/// Press one named key (`application::remote::key_bytes`): a digit answers a
/// prompt, `esc` interrupts, `shift-tab` cycles Claude Code's mode. `shown` is
/// the question the card displayed; a digit is pressed only while that same
/// question is on screen (`question-changed:`), and any key but the stop key
/// waits for no question (`prompting:`). Also `foreign:`, `stopped:`.
#[tauri::command]
pub(crate) async fn conversation_key(
    state: State<'_, GuiState>,
    session_id: String,
    key: String,
    shown: Option<ScreenPrompt>,
) -> Result<(), String> {
    let bytes = key_bytes(&key).ok_or_else(|| format!("unknown key: {key}"))?;
    let mut control = state.control.lock().await;
    let (session, _, _) = listed(&state, &session_id)?;
    input::on_pty(&session).map_err(|r| r.message())?;
    let live = if input::reads_screen(&session, &key) {
        live_prompt(&session_id).await?
    } else {
        None
    };
    input::key_plan(&session, &key, live.as_ref(), shown.as_ref()).map_err(|r| r.message())?;
    crate::write_input(&mut control, &session_id, bytes).await
}

/// What the session's agent can do (`application::agent_console`): whether
/// typed input is taken mid-turn, the key that stops a turn, the key that
/// cycles its mode and the sources its `/` menu holds. The frontend drives its
/// controls from this.
#[tauri::command]
pub(crate) fn conversation_caps(
    state: State<'_, GuiState>,
    session_id: String,
) -> Result<Capabilities, String> {
    let (session, _, _) = listed(&state, &session_id)?;
    Ok(console(session.agent).capabilities())
}

/// The slash commands a session's agent understands: its built-ins, its
/// skills and, for Claude Code, custom commands. Reads files, so it runs on
/// the blocking pool.
#[tauri::command]
pub(crate) async fn conversation_commands(
    app: AppHandle,
    session_id: String,
) -> Result<Vec<SlashCommand>, String> {
    crate::try_blocking(move || {
        let state = app.state::<GuiState>();
        let (session, _, _) = listed(&state, &session_id)?;
        let kind = session.agent;
        let cwd = session
            .cwd
            .filter(|c| !c.is_empty())
            .unwrap_or(session.project_path);
        let skills = crate::workflows::skill_folders(&state)
            .into_iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, folder)| folder);
        Ok(clash::infrastructure::slash_commands::for_session(
            kind,
            state.backend.base_dir(),
            skills.as_deref(),
            &cwd,
        ))
    })
    .await
}

#[cfg(test)]
mod tests {
    /// The phone and the composer type through one function: a second copy of
    /// the control-connection write is how the two drift apart.
    #[test]
    fn typing_goes_through_the_shared_write() {
        let remote = include_str!("remote.rs");
        let call = ["send", "_input("].concat();
        assert!(
            !remote.contains(&call),
            "remote.rs writes to a session itself; use write_session_input"
        );
    }
    /// A message sent while the refresh delivers the queue could land ahead of
    /// an older queued one: both take the control connection before they read
    /// the queue.
    #[test]
    fn the_send_and_the_drain_read_the_queue_under_the_control_lock() {
        let me = include_str!("conversation.rs");
        let send = &me[me.find("async fn conversation_send").unwrap()..];
        assert!(
            send.find("control.lock()").unwrap() < send.find("listed(&state").unwrap(),
            "conversation_send reads the queue before it holds the control connection"
        );
        let main = include_str!("main.rs");
        let drain =
            &main[main.find("q.take_due(").unwrap() - 600..main.find("q.take_due(").unwrap()];
        assert!(
            drain.contains("state.control.lock().await"),
            "the delivery drain takes the queue before the control connection"
        );
    }

    /// The list is a poll old: what is pasted or pressed follows a screen read
    /// just before the write.
    #[test]
    fn a_write_follows_a_fresh_screen_read() {
        let me = include_str!("conversation.rs");
        for command in ["async fn conversation_send", "async fn conversation_key"] {
            let body = &me[me.find(command).unwrap()..];
            let body = &body[..body.find("write_input(").unwrap()];
            assert!(body.contains("live_prompt("), "{command}");
        }
    }
}
