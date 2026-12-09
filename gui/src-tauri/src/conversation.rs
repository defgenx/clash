//! Prompting a session from the Conversation view (`docs/gui.md` →
//! *Conversation and subagents* → *Prompting*): send a message, read the
//! question on screen, press a key, list the slash commands. Every path
//! writes through the daemon's control connection, so none needs a terminal
//! attached. What a message does is `application::conversation_input`.

use clash::application::agent_console::{console, Capabilities};
use clash::application::conversation_input::{self as input, Plan};
use clash::application::prompt_queue;
use clash::application::remote::{key_bytes, screen_prompt, ScreenPrompt};
use clash::application::slash_commands::SlashCommand;
use tauri::{AppHandle, Manager, State};

use crate::GuiState;

/// What `conversation_send` did, and how many follow-ups now wait for the
/// session.
#[derive(serde::Serialize)]
pub(crate) struct Sent {
    outcome: &'static str,
    queued: usize,
}

/// The session's row as the sidebar lists it, with what is queued for it.
fn listed(
    state: &GuiState,
    session_id: &str,
) -> Result<(clash::domain::entities::Session, usize), String> {
    let session = state
        .previous
        .lock()
        .unwrap()
        .iter()
        .find(|s| s.id == session_id)
        .cloned()
        .ok_or_else(|| "unknown session".to_string())?;
    let queued = state.prompt_queue.lock().unwrap().count(session_id);
    Ok((session, queued))
}

/// Send `text` to a session: pasted now (`sent`), queued for when it is idle
/// (`queued`), or queued after starting a stashed session (`started`).
/// `when` is `auto` or `now`. A refusal's text leads with a machine prefix:
/// `empty:`, `too-long:`, `prompting:`, `busy:`, `foreign:`.
#[tauri::command]
pub(crate) async fn conversation_send(
    state: State<'_, GuiState>,
    session_id: String,
    text: String,
    when: String,
) -> Result<Sent, String> {
    let when = input::When::parse(&when).ok_or_else(|| format!("unknown when: {when}"))?;
    let text = input::prepare(&text).map_err(|r| r.message())?;
    let (session, queued) = listed(&state, &session_id)?;
    let plan = input::decide(&session, queued, when).map_err(|r| r.message())?;
    let queued = match plan {
        Plan::Paste => {
            crate::write_session_input(&state, &session_id, &prompt_queue::pty_paste(&text))
                .await?;
            queued
        }
        Plan::Queue | Plan::Start => {
            if plan == Plan::Start {
                crate::start_in_daemon(&state, &session_id, 120, 40).await?;
            }
            let mut q = state.prompt_queue.lock().unwrap();
            q.enqueue(&session_id, &text).map_err(|e| e.reason())?;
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
/// hold: the frontend polls while a session is prompting.
#[tauri::command]
pub(crate) async fn conversation_screen(session_id: String) -> Result<ConversationScreen, String> {
    let (lines, _, hash) = crate::watch_screen(session_id, None, 0).await?;
    Ok(ConversationScreen {
        prompt: screen_prompt(&lines),
        hash,
    })
}

/// Press one named key (`application::remote::key_bytes`): a digit answers a
/// prompt, `esc` interrupts, `shift-tab` cycles Claude Code's mode.
#[tauri::command]
pub(crate) async fn conversation_key(
    state: State<'_, GuiState>,
    session_id: String,
    key: String,
) -> Result<(), String> {
    let bytes = key_bytes(&key).ok_or_else(|| format!("unknown key: {key}"))?;
    crate::write_session_input(&state, &session_id, bytes).await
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
    let (session, _) = listed(&state, &session_id)?;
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
    tokio::task::spawn_blocking(move || {
        let state = app.state::<GuiState>();
        let (session, _) = listed(&state, &session_id)?;
        let kind = session.agent;
        let (cwd, _) = crate::resume_context(&state, &session_id);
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
    .map_err(|e| e.to_string())?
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
}
