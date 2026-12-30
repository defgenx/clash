//! Prompting a session from the Conversation view (`docs/gui.md` →
//! *Conversation and subagents* → *Prompting*): send a message, read the
//! question on screen, press a key, list the slash commands. Every path
//! writes through the daemon's control connection, so none needs a terminal
//! attached. What a message does is `application::conversation_input`.

use clash::application::agent_console::{console, Capabilities};
use clash::application::conversation_input::{self as input, Plan, Refusal};
use clash::application::prompt_queue::{self, EnqueueError};
use clash::application::remote::{key_bytes, screen_prompt, ScreenPrompt};
use clash::application::saved_prompts::{with_saved, SavedPrompt};
use clash::application::slash_commands::SlashCommand;
use clash::domain::entities::Session;
use clash::infrastructure::config::Config;
use clash::infrastructure::saved_prompts;
use tauri::{AppHandle, Manager, State};

use crate::GuiState;

/// What `conversation_send` did, and how many follow-ups now wait for the
/// session.
#[derive(serde::Serialize)]
pub(crate) struct Sent {
    outcome: &'static str,
    queued: usize,
}

/// The session's row as the sidebar lists it and may be acted on
/// (`actable_session`), the status it had one refresh before, and what is
/// queued for it.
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
    let (session, earlier) = crate::actable_session(state, session_id).map_err(|r| r.message())?;
    let queued = state.prompt_queue.lock().unwrap().count(session_id);
    // A status read before clash's last write says nothing about now: a
    // second message sent right behind one must not be pasted into its turn.
    let sampled_at = state.sampled_at.load(std::sync::atomic::Ordering::Relaxed);
    let stale = state
        .input_log
        .lock()
        .unwrap()
        .wrote_since(session_id, sampled_at);
    Ok((session, earlier.filter(|_| !stale), queued))
}

/// The question on a session's screen right now, read on a connection of its
/// own (fresher than the list, which is a poll old), by the agent's own
/// dialog shape.
async fn live_prompt(
    session_id: &str,
    agent: clash::domain::entities::AgentKind,
) -> Result<Option<ScreenPrompt>, String> {
    let (lines, _, _) = crate::watch_screen(session_id.to_string(), None, 0).await?;
    Ok(screen_prompt(&lines, &console(agent).dialog()))
}

/// The panel a session's terminal holds in place of its input box, `lines`
/// being its screen; empty when none, or when a question is on screen. One
/// taller than the screen is read from the scrollback too.
async fn panel_on(session: &Session, lines: &[String]) -> Result<Vec<String>, String> {
    let console = console(session.agent);
    let Some(shape) = console.panel() else {
        return Ok(Vec::new());
    };
    if screen_prompt(lines, &console.dialog()).is_some() {
        return Ok(Vec::new());
    }
    if !input::panel_starts_above(lines, shape) {
        return Ok(input::screen_panel(lines, shape));
    }
    let above = crate::session_history(session.id.clone(), input::PANEL_ROWS_ABOVE).await?;
    Ok(input::screen_panel(
        &[above.lines(), lines.to_vec()].concat(),
        shape,
    ))
}

/// How often Esc is pressed to leave a panel: a nested one takes several.
const PANEL_PRESSES: usize = 3;
/// How long each press gets to take the panel off the screen.
const PANEL_SETTLE: std::time::Duration = std::time::Duration::from_millis(700);

/// Close the panel the terminal holds in place of its input box, if any
/// (`/usage`, `/config`): text sent under it would go to the panel. `busy:`
/// when it stays. A question on screen is never a panel, and is left alone.
async fn leave_panel(
    state: &GuiState,
    control: &mut clash::infrastructure::daemon::client::DaemonClient,
    session: &Session,
) -> Result<(), String> {
    if console(session.agent).panel().is_none() {
        return Ok(());
    }
    let (lines, _, mut hash) = crate::watch_screen(session.id.clone(), None, 0).await?;
    if panel_on(session, &lines).await?.is_empty() {
        return Ok(());
    }
    for _ in 0..PANEL_PRESSES {
        crate::write_input(state, control, &session.id, b"\x1b").await?;
        let until = std::time::Instant::now() + PANEL_SETTLE;
        while std::time::Instant::now() < until {
            let (lines, _, next) =
                crate::watch_screen(session.id.clone(), Some(hash.clone()), 1).await?;
            if panel_on(session, &lines).await?.is_empty() {
                return Ok(());
            }
            hash = next;
        }
    }
    Err(Refusal::Busy.message())
}

/// Send `text` to a session: pasted now (`sent`), queued for when it is idle
/// (`queued`), or queued after starting a stashed session (`started`).
/// `when` is `auto` or `now`. A refusal's text leads with a machine prefix:
/// `empty:`, `too-long:`, `prompting:`, `busy:`, `foreign:`, `queue-full:`.
#[tauri::command]
pub(crate) async fn conversation_send(
    state: State<'_, GuiState>,
    session_id: String,
    text: String,
    when: String,
) -> Result<Sent, String> {
    let when = input::When::parse(&when).ok_or_else(|| format!("unknown when: {when}"))?;
    send(&state, &session_id, &text, when).await
}

/// The first messages of a session about to start, cleaned; blank ones are
/// left out. Refused before anything is created.
pub(crate) fn first_messages(first: Option<Vec<String>>) -> Result<Vec<String>, String> {
    first
        .unwrap_or_default()
        .iter()
        .map(|text| input::prepare(text))
        .filter(|text| *text != Err(Refusal::Empty))
        .collect::<Result<_, _>>()
        .map_err(|r| r.message())
}

/// Queue a just started session's `first_messages`, in order: the queue holds
/// each until the agent is at its prompt, past any question it opens on.
pub(crate) fn queue_first(
    state: &GuiState,
    session_id: &str,
    first: &[String],
) -> Result<(), String> {
    let mut q = state.prompt_queue.lock().unwrap();
    for text in first {
        q.enqueue(session_id, text).map_err(EnqueueError::reason)?;
    }
    Ok(())
}

/// What `conversation_send` does, for the phone's route as well.
///
/// The control connection is held from the read of the queue to the write, so
/// the refresh's own delivery (`list_sessions`) cannot slip a queued message
/// past one sent meanwhile.
pub(crate) async fn send(
    state: &GuiState,
    session_id: &str,
    text: &str,
    when: input::When,
) -> Result<Sent, String> {
    let text = input::prepare(text).map_err(|r| r.message())?;
    let mut control = state.control.lock().await;
    let (session, earlier, queued) = listed(state, session_id)?;
    let plan = input::decide(&session, earlier, queued, when).map_err(|r| r.message())?;
    let mut plan = input::hurry(plan, &session, &text);
    if plan != Plan::Start {
        leave_panel(state, &mut control, &session).await?;
    }
    if plan.writes() {
        let shown = live_prompt(session_id, session.agent).await?;
        plan = input::confirm_screen(plan, when, shown.is_some()).map_err(|r| r.message())?;
    }
    if plan.enqueues() {
        input::check_room(queued).map_err(|r| r.message())?;
    }
    let queued = match plan {
        Plan::Paste | Plan::Interject => {
            let body = if plan == Plan::Interject {
                console(session.agent).interjection().apply(&text)
            } else {
                Some(text)
            }
            .ok_or_else(|| Refusal::Busy.message())?;
            // The daemon takes input for a dead process without a word.
            crate::ensure_connected(&mut control).await;
            if let Ok(infos) = control.list_sessions().await {
                if !clash::infrastructure::session_ops::is_alive(&infos, session_id) {
                    return Err(Refusal::Stopped.message());
                }
            }
            let aside = clash::infrastructure::session_ops::set_draft_aside(
                &mut control,
                session_id,
                session.agent,
            )
            .await
            .map_err(|e| e.to_string())?;
            let sent = crate::write_input(
                state,
                &mut control,
                session_id,
                &prompt_queue::pty_paste(&body),
            )
            .await;
            aside.bring_back(&mut control, session_id).await;
            sent?;
            queued
        }
        Plan::Queue | Plan::Start => {
            if plan == Plan::Start {
                drop(control);
                // Not started: its old process is still going down (a stash
                // under way), and a message queued now would wait for nobody.
                if !crate::start_in_daemon(state, session_id, 120, 40).await? {
                    return Err(Refusal::Busy.message());
                }
            }
            let mut q = state.prompt_queue.lock().unwrap();
            q.enqueue(session_id, &text).map_err(|e| match e {
                EnqueueError::Full => Refusal::QueueFull.message(),
                EnqueueError::Empty => Refusal::Empty.message(),
            })?;
            q.count(session_id)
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
    /// The agent's mode as its screen names it, when it does.
    mode: Option<String>,
    /// The screen's text, for what a command draws there and no transcript
    /// records (`panelLines` in composer.js).
    lines: Vec<String>,
    /// The panel the screen holds in place of the input box, if any
    /// (`panel_on`).
    panel: Vec<String>,
    /// What is typed in the terminal's input box and not sent, for an agent
    /// that puts it aside while a message goes (`set_draft_aside`).
    draft: Option<String>,
}

/// The numbered question and the panel a session shows. Read at once, or with
/// `after` (a `hash` it answered) once the screen differs from that one,
/// `wait_secs` at most. `above` leads `lines` with the scrollback, for an
/// answer longer than the screen. Refused (`foreign:`, `stopped:`) for a session whose
/// PTY is not this clash's.
#[tauri::command]
pub(crate) async fn conversation_screen(
    state: State<'_, GuiState>,
    session_id: String,
    after: Option<String>,
    wait_secs: Option<u64>,
    above: Option<bool>,
) -> Result<ConversationScreen, String> {
    let above = above.unwrap_or(false);
    screen(&state, session_id, after, wait_secs.unwrap_or(0), above).await
}

/// What `conversation_screen` does, for the phone's route as well.
pub(crate) async fn screen(
    state: &GuiState,
    session_id: String,
    after: Option<String>,
    wait_secs: u64,
    above: bool,
) -> Result<ConversationScreen, String> {
    let (session, _, _) = listed(state, &session_id)?;
    input::on_pty(&session).map_err(|r| r.message())?;
    let wait = wait_secs.min(clash::application::remote::MAX_WATCH_SECS);
    let (lines, view, hash) = crate::watch_screen(session_id.clone(), after, wait).await?;
    let panel = panel_on(&session, &lines).await?;
    let mut text = if above {
        let room = input::PANEL_ROWS_ABOVE.saturating_sub(lines.len());
        crate::session_history(session_id, room).await?.lines()
    } else {
        Vec::new()
    };
    text.extend_from_slice(&lines);
    let console = console(session.agent);
    Ok(ConversationScreen {
        prompt: screen_prompt(&lines, &console.dialog()),
        mode: console.mode_on_screen(&lines),
        hash,
        lines: input::screen_text(&text),
        panel,
        draft: view.draft.filter(|_| console.draft_aside().is_some()),
    })
}

/// Press one named key (`application::remote::key_bytes`): a digit answers a
/// prompt, `esc` interrupts, `shift-tab` cycles Claude Code's mode. `shown` is
/// the question the card displayed; a digit is pressed only while that same
/// question is on screen (`screen-changed:`), and any key but the stop key
/// waits for no question (`prompting:`); the stop key is refused
/// `stop-again:` inside its console's guard window. Also `foreign:`,
/// `stopped:`, `unknown:`.
#[tauri::command]
pub(crate) async fn conversation_key(
    state: State<'_, GuiState>,
    session_id: String,
    key: String,
    shown: Option<ScreenPrompt>,
) -> Result<(), String> {
    press(&state, &session_id, &key, shown.as_ref()).await
}

/// What `conversation_key` does, for the phone's route as well.
pub(crate) async fn press(
    state: &GuiState,
    session_id: &str,
    key: &str,
    shown: Option<&ScreenPrompt>,
) -> Result<(), String> {
    key_bytes(key).ok_or_else(|| format!("unknown key: {key}"))?;
    let mut control = state.control.lock().await;
    let (session, _, _) = listed(state, session_id)?;
    input::on_pty(&session).map_err(|r| r.message())?;
    let live = if input::reads_screen(&session, key) {
        live_prompt(session_id, session.agent).await?
    } else {
        None
    };
    let now = clash::infrastructure::clock::now_ms().max(0) as u64;
    let since_stop = state
        .last_stops
        .lock()
        .unwrap()
        .get(session_id)
        .map(|at| now.saturating_sub(*at));
    input::key_plan(&session, key, live.as_ref(), shown, since_stop).map_err(|r| r.message())?;
    let keys = input::key_writes(key, live.as_ref());
    write_keys(state, &mut control, session_id, &keys).await?;
    if !input::reads_screen(&session, key) {
        state
            .last_stops
            .lock()
            .unwrap()
            .insert(session_id.to_string(), now);
    }
    Ok(())
}

/// How long the agent gets to redraw its footer after its mode key.
const MODE_SETTLE: std::time::Duration = std::time::Duration::from_millis(1500);
const MODE_POLL: std::time::Duration = std::time::Duration::from_millis(100);

/// One switch at a time: the desktop's and the phone's presses on one session,
/// interleaved, would each overshoot the other's mode.
static MODE_SWITCH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Switch the session to `mode` (a name of its console's `modes`) by pressing
/// its mode key until the screen names it. Answers the mode it ends in, which
/// is another one when this session does not offer `mode`. Each press is
/// `press`'s, so none is made on a question.
#[tauri::command]
pub(crate) async fn conversation_mode(
    state: State<'_, GuiState>,
    session_id: String,
    mode: String,
) -> Result<String, String> {
    switch_mode(&state, &session_id, &mode).await
}

/// What `conversation_mode` does, for the phone's route as well.
pub(crate) async fn switch_mode(
    state: &GuiState,
    session_id: &str,
    want: &str,
) -> Result<String, String> {
    let (session, _, _) = listed(state, session_id)?;
    input::on_pty(&session).map_err(|r| r.message())?;
    let switch = console(session.agent).mode();
    let key = match switch {
        Some(m) if m.modes.iter().any(|c| c.name == want) => m.via.key(),
        _ => None,
    }
    .ok_or_else(|| format!("no key switches this agent to {want}"))?;
    let now = || async {
        let (lines, _, _) = crate::watch_screen(session_id.to_string(), None, 0).await?;
        Ok::<_, String>(console(session.agent).mode_on_screen(&lines))
    };
    let _one = MODE_SWITCH.lock().await;
    let mut seen: Vec<String> = now().await?.into_iter().collect();
    if seen.is_empty() {
        return Err("The session's screen does not show its mode".into());
    }
    while clash::application::agent_console::press_mode_again(&seen, want) {
        press(state, session_id, key, None).await?;
        let before = seen[seen.len() - 1].clone();
        let deadline = std::time::Instant::now() + MODE_SETTLE;
        let mut landed = before.clone();
        while landed == before && std::time::Instant::now() < deadline {
            tokio::time::sleep(MODE_POLL).await;
            landed = now().await?.unwrap_or(landed);
        }
        seen.push(landed);
    }
    Ok(seen.pop().unwrap_or_default())
}

/// How long a dialog gets to take one key before the next is written: it
/// reads a chunk as one input, so keys written together are not keys.
const KEY_GAP: std::time::Duration = std::time::Duration::from_millis(120);

/// Write `keys` to the session one at a time.
async fn write_keys(
    state: &GuiState,
    control: &mut clash::infrastructure::daemon::client::DaemonClient,
    session_id: &str,
    keys: &[Vec<u8>],
) -> Result<(), String> {
    for (i, key) in keys.iter().enumerate() {
        if i > 0 {
            tokio::time::sleep(KEY_GAP).await;
        }
        crate::write_input(state, control, session_id, key).await?;
    }
    Ok(())
}

/// Act on the dialog on screen beyond picking an option: a typed answer, a
/// checkbox list's confirmation, the previous or next question.
#[tauri::command]
pub(crate) async fn conversation_dialog(
    state: State<'_, GuiState>,
    session_id: String,
    op: input::DialogOp,
    shown: Option<ScreenPrompt>,
) -> Result<(), String> {
    dialog(&state, &session_id, &op, shown.as_ref()).await
}

/// What `conversation_dialog` does, for the phone's route as well.
pub(crate) async fn dialog(
    state: &GuiState,
    session_id: &str,
    op: &input::DialogOp,
    shown: Option<&ScreenPrompt>,
) -> Result<(), String> {
    let mut control = state.control.lock().await;
    let (session, _, _) = listed(state, session_id)?;
    let live = live_prompt(session_id, session.agent).await?;
    let keys = input::dialog_plan(&session, op, live.as_ref(), shown).map_err(|r| r.message())?;
    write_keys(state, &mut control, session_id, &keys).await
}

/// What the Conversation view decides its controls with: the agent's
/// capabilities, and whether this session can be written to at all.
#[derive(serde::Serialize)]
pub(crate) struct SessionCaps {
    #[serde(flatten)]
    caps: Capabilities,
    /// The refusal word (`foreign`, `stopped`) when no message or key can be
    /// sent to the session now, else `null`.
    blocked: Option<&'static str>,
}

/// The caps of a listed session, `None` when the GUI does not list it.
pub(crate) fn caps_of(state: &GuiState, session_id: &str) -> Option<SessionCaps> {
    let (session, _) = crate::displayed_session(state, session_id)?;
    Some(SessionCaps {
        caps: console(session.agent).capabilities(),
        blocked: match input::on_pty(&session) {
            Ok(()) => None,
            Err(Refusal::Stopped) => Some("stopped"),
            // One refresh without the daemon's answer: nothing to say.
            Err(Refusal::Busy) => None,
            Err(_) => Some("foreign"),
        },
    })
}

/// The slash commands a session's agent understands: its built-ins, its
/// skills and, for Claude Code, custom commands. Reads files, so it runs on
/// the blocking pool.
#[tauri::command]
pub(crate) async fn conversation_commands(
    app: AppHandle,
    session_id: String,
) -> Result<Vec<SlashCommand>, String> {
    commands(app, session_id).await
}

/// What `conversation_commands` does, for the phone's route as well.
pub(crate) async fn commands(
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
        let skills = crate::skills::skill_folders(&state)
            .into_iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, folder)| folder);
        let home = state.agents().settings(kind).home.clone();
        let commands = clash::infrastructure::slash_commands::for_session(
            kind,
            &home,
            skills.as_deref(),
            &cwd,
        );
        let saved = saved_prompts::load(&Config::clash_data_dir()).unwrap_or_else(|e| {
            tracing::warn!("saved prompts: {e}");
            Vec::new()
        });
        Ok(with_saved(saved, commands))
    })
    .await
}

/// Save `prompt` in place of the one named `was` (empty: a new one), or
/// delete that one without a `prompt`.
#[tauri::command]
pub(crate) async fn edit_saved_prompt(
    was: String,
    prompt: Option<SavedPrompt>,
) -> Result<(), String> {
    crate::try_blocking(move || saved_prompts::edit(&Config::clash_data_dir(), &was, prompt)).await
}

/// The models a session's agent can be switched to from its prompt: the
/// ones clash offers for that agent (`Agents::models_of`), without the
/// "agent's default" entry. Empty for an agent with no model command.
/// Asks the agent's CLI for its catalog, so it runs on the blocking pool.
#[tauri::command]
pub(crate) async fn conversation_models(
    app: AppHandle,
    session_id: String,
) -> Result<Vec<clash::application::harness::ModelOption>, String> {
    models(app, session_id).await
}

/// What `conversation_models` does, for the phone's route as well.
pub(crate) async fn models(
    app: AppHandle,
    session_id: String,
) -> Result<Vec<clash::application::harness::ModelOption>, String> {
    crate::try_blocking(move || {
        let state = app.state::<GuiState>();
        let (session, _, _) = listed(&state, &session_id)?;
        let kind = session.agent;
        if clash::application::agent_console::console(kind)
            .model_switch()
            .is_none()
        {
            return Ok(Vec::new());
        }
        Ok(state
            .agents()
            .models_of(kind)
            .into_iter()
            .filter(|m| !m.value.is_empty())
            .collect())
    })
    .await
}

/// The models a new session of `agent` can start on, *Default* (an empty
/// value) first.
#[tauri::command]
pub(crate) async fn agent_models(
    app: AppHandle,
    agent: String,
) -> Result<Vec<clash::application::harness::ModelOption>, String> {
    crate::try_blocking(move || {
        let kind = clash::domain::entities::AgentKind::parse(&agent);
        Ok(app.state::<GuiState>().agents().models_of(kind))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_messages_are_cleaned_in_order_and_refused_when_too_long() {
        let list = |t: &[&str]| Some(t.iter().map(|x| x.to_string()).collect());
        assert_eq!(first_messages(None).unwrap(), Vec::<String>::new());
        assert_eq!(
            first_messages(list(&[" preset ", "  ", "mine\u{1b}"])).unwrap(),
            ["preset", "mine"]
        );
        let long = "x".repeat(input::MAX_TEXT_BYTES + 1);
        assert!(first_messages(list(&["ok", &long]))
            .unwrap_err()
            .starts_with("too-long:"));
    }

    /// Text sent under a panel goes to the panel: it is left before anything
    /// is written or queued.
    #[test]
    fn a_send_leaves_an_open_panel_first() {
        let source = include_str!("conversation.rs");
        let send = &source[source.find("pub(crate) async fn send(").unwrap()..];
        let leave = send.find("leave_panel(").unwrap();
        assert!(leave < send.find("crate::write_input(").unwrap());
        assert!(leave < send.find("q.enqueue(").unwrap());
    }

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
        let send = &me[me.find("pub(crate) async fn send(").unwrap()..];
        assert!(
            send.find("control.lock()").unwrap() < send.find("listed(state").unwrap(),
            "send reads the queue before it holds the control connection"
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
        for command in [
            "pub(crate) async fn send(",
            "pub(crate) async fn press(",
            "pub(crate) async fn dialog(",
        ] {
            let body = &me[me.find(command).unwrap()..];
            let body = &body[..body.find("write_input(").unwrap()];
            assert!(body.contains("live_prompt("), "{command}");
        }
    }
    /// The phone and the composer ask one function whether a session may be
    /// acted on (a wild row never, an unlisted id never).
    #[test]
    fn the_phone_and_the_composer_share_the_session_check() {
        assert!(include_str!("remote.rs").contains("crate::actable_session("));
        let me = include_str!("conversation.rs");
        let listed = &me[me.find("fn listed(").unwrap()..];
        assert!(listed[..listed.find("\n}\n").unwrap()].contains("crate::actable_session("));
        assert!(
            include_str!("../../../src/application/conversation_input.rs")
                .contains("actable(session)")
        );
    }

    /// A keeper's call reads the queue under the control connection, the way
    /// the composer's send does, so neither overtakes or interleaves.
    #[test]
    fn a_keeper_call_is_delivered_under_the_control_lock() {
        let keepers = include_str!("keepers.rs");
        let call = &keepers[keepers.find("async fn deliver_call").unwrap()..];
        let call = &call[..call.find("\n    }\n").unwrap()];
        assert!(call.find("control.lock()").unwrap() < call.find("prompt_queue").unwrap());
        assert!(call.contains("write_input("));
    }

    /// The status history rotates in the same step that replaces the list: a
    /// send between the two would pair a row with the wrong earlier sample.
    #[test]
    fn the_status_history_rotates_with_the_list() {
        let main = include_str!("main.rs");
        let merge = &main[main
            .find("let mut displayed = state.previous.lock()")
            .unwrap()..];
        let merge = &merge[..merge.find("displayed.clone()").unwrap()];
        assert!(merge.contains("earlier_statuses.lock()"));
        assert!(merge.find("earlier_statuses").unwrap() < merge.find("merge_sessions(").unwrap());
        assert!(
            !merge.contains(".await"),
            "no await between the swap and the history"
        );
    }

    #[test]
    fn the_caps_carry_what_the_view_decides_with() {
        let caps = SessionCaps {
            caps: console(clash::domain::entities::AgentKind::Hermes).capabilities(),
            blocked: None,
        };
        let v = serde_json::to_value(caps).unwrap();
        for field in [
            "label",
            "interject",
            "interjectVia",
            "mode",
            "stopKey",
            "stopGuardMs",
            "commandSources",
            "screenPanels",
            "printsAnswers",
            "blocked",
        ] {
            assert!(v.get(field).is_some(), "{field}");
        }
        assert_eq!(v["interjectVia"], "command");
    }
    /// One record of clash's own input: every write stamps it, and the drain
    /// and the keepers read their readiness from statuses that predate no
    /// write (a composer paste followed by a keeper tick delivers nothing
    /// until the session has been idle for two newer samples).
    #[test]
    fn every_write_is_stamped_and_readiness_reads_the_stamp() {
        let main = include_str!("main.rs");
        let write = &main[main.find("pub(crate) async fn write_input(").unwrap()..];
        let write = &write[..write.find("\n}\n").unwrap()];
        assert!(write.contains("input_log") && write.contains(".stamp("));
        let list = &main[main.find("async fn list_sessions(").unwrap()..];
        let list = &list[..list.find("Ok(sessions)").unwrap()];
        let drain = &list[list.find("take_due(").unwrap()..];
        assert!(drain[..80].contains("|id| prev.get(id).copied()"));
        assert_eq!(
            list.matches("fresh_prev_statuses(&state)").count(),
            2,
            "the drain and the keepers' tick both read the fresh statuses"
        );
        assert!(!list.contains("prev_statuses.lock().unwrap().clone()"));
        // The sample time is taken before anything is gathered or written.
        let at = list.find("let sampled_at = ").unwrap();
        assert!(at < list.find("spawn_blocking").unwrap());
        assert!(at < list.find("take_due(").unwrap());
        assert!(list.contains(".store(sampled_at"));
    }
    /// A read whose stamp is current still answers, with the caps alone.
    #[test]
    fn a_current_stamp_answers_with_the_caps_alone() {
        let v = serde_json::to_value(crate::SessionTurns {
            transcript: None,
            caps: None,
        })
        .unwrap();
        assert_eq!(v, serde_json::json!({ "caps": null }));
        let v = serde_json::to_value(crate::SessionTurns {
            transcript: Some(Default::default()),
            caps: None,
        })
        .unwrap();
        assert!(v.get("turns").is_some() && v.get("stamp").is_some());
    }
    /// Every path that writes into a session stamps the one input record: a
    /// writer that skipped it would let a keeper deliver over its input.
    #[test]
    fn every_writer_into_a_session_stamps_the_record() {
        let main = include_str!("main.rs");
        let code = &main[..main.find("#[cfg(test)]\nmod tests").unwrap_or(main.len())];
        let mut sites = 0;
        for (at, _) in code.match_indices(".send_input(") {
            sites += 1;
            // The function around the call: from its header (any
            // visibility) to its closing brace, and nothing else.
            let start = ["\nasync fn ", "\npub(crate) async fn ", "\nfn "]
                .iter()
                .filter_map(|h| code[..at].rfind(h))
                .max()
                .unwrap();
            let end = code[at..].find("\n}\n").unwrap() + at;
            let span = &code[start + 1..end];
            assert!(
                !span.contains("\nasync fn ") && !span.contains("\npub(crate) async fn "),
                "the span of the send_input at byte {at} crosses into another function"
            );
            assert!(
                span.contains(".stamp("),
                "a send_input at byte {at} does not stamp the input record"
            );
        }
        assert!(sites >= 2, "the writers moved; update this test");
        // The queue's drain writes through the core and stamps what it sent.
        let drain = &code[code.find("deliver_follow_ups(").unwrap() - 900
            ..code.find("deliver_follow_ups(").unwrap()];
        assert!(drain.contains("log.stamp("));
    }
}
