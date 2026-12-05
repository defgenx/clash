//! Input adapter — translates keyboard events into application actions.

use crossterm::event::{KeyCode, KeyEvent};

use crate::adapters::format;
use crate::adapters::views::ViewKind;
use crate::application::actions::{
    Action, AgentAction, KeeperAction, KeeperFile, NavAction, ScratchAction, TableAction, UiAction,
};
use crate::application::state::{visible_scratch_indices, AppState, InputMode};
use crate::application::teams;
use crate::domain::entities::ScratchNote;

/// Map a key event to an action based on current state.
pub fn handle_key(key: KeyEvent, state: &AppState) -> Action {
    // Ctrl+C is handled in app.rs handle_key_event() before reaching here.
    // In attached mode, input goes through the attach loop (not this handler).

    // Attached and text-input modes are handled directly in the event loop
    // (app.rs) before reaching this function.
    match &state.input_mode {
        InputMode::Normal => handle_normal_mode(key, state),
        mode if mode.takes_text() => handle_input_mode(key),
        InputMode::Confirm => handle_confirm_mode(key, state),
        InputMode::Picker => handle_picker_mode(key),
        InputMode::Attached => Action::Noop,
        // Unreachable while `takes_text` covers every remaining mode; a new
        // mode lands here (inert) until it is classified.
        _ => Action::Noop,
    }
}

fn handle_normal_mode(key: KeyEvent, state: &AppState) -> Action {
    // Tour overlay intercepts all keys
    if state.tour_step.is_some() {
        return match key.code {
            KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Char('l') | KeyCode::Right => {
                Action::Ui(UiAction::TourNext)
            }
            KeyCode::Esc | KeyCode::Char('q') => Action::Ui(UiAction::TourSkip),
            _ => Action::Noop,
        };
    }

    if state.show_help {
        return match key.code {
            KeyCode::Char('?') | KeyCode::Esc | KeyCode::Char('q') => {
                Action::Ui(UiAction::HideHelp)
            }
            KeyCode::Char('j') | KeyCode::Down => Action::Ui(UiAction::ScrollDown),
            KeyCode::Char('k') | KeyCode::Up => Action::Ui(UiAction::ScrollUp),
            _ => Action::Noop,
        };
    }

    if let Some(action) = handle_keeper_key(key, state) {
        return action;
    }

    // Check if we're in a detail view (scrollable, not a table)
    let is_detail_view = matches!(
        state.current_view(),
        ViewKind::KeeperDetail
            | ViewKind::TeamDetail
            | ViewKind::SessionDetail
            | ViewKind::SubagentDetail
            | ViewKind::Diff
    );

    match key.code {
        // Navigation — scroll in detail views, select in tables
        KeyCode::Char('j') | KeyCode::Down => {
            if is_detail_view {
                Action::Ui(UiAction::ScrollDown)
            } else {
                Action::Table(TableAction::Next)
            }
        }
        KeyCode::Char('k') | KeyCode::Up => {
            if is_detail_view {
                Action::Ui(UiAction::ScrollUp)
            } else {
                Action::Table(TableAction::Prev)
            }
        }
        KeyCode::Char('g') => Action::Table(TableAction::First),
        KeyCode::Char('G') => Action::Table(TableAction::Last),
        KeyCode::Enter => handle_enter(state),
        KeyCode::Esc => Action::Nav(NavAction::GoBack),

        // Modes
        KeyCode::Char(':') => Action::Ui(UiAction::EnterCommandMode),
        KeyCode::Char('/') => Action::Ui(UiAction::EnterFilterMode),
        KeyCode::Char('?') => Action::Ui(UiAction::ToggleHelp),

        // Context-dependent actions
        KeyCode::Char('c') => handle_create(state),
        KeyCode::Char('d') => handle_delete(state),
        KeyCode::Char('A') => {
            if state.current_view() == ViewKind::Sessions {
                Action::Ui(UiAction::CycleSectionFilter)
            } else if state.current_view() == ViewKind::Scratch {
                Action::Ui(UiAction::EnterNewScratchDirMode)
            } else {
                Action::Noop
            }
        }
        KeyCode::Char('S') => {
            if state.current_view() == ViewKind::Sessions {
                Action::Ui(UiAction::ShowConfirm {
                    message: "Stash/unstash ALL sessions?".to_string(),
                    on_confirm: Box::new(Action::Agent(AgentAction::StashAllSessions)),
                })
            } else {
                Action::Noop
            }
        }
        KeyCode::Char('D') => handle_delete_all(state),
        KeyCode::Char('a') => handle_attach(state),
        KeyCode::Char('i') => handle_inspect(state),
        KeyCode::Char('s') => handle_s_key(state),
        KeyCode::Char('m') => {
            // On the Scratch view, `m` moves the selected entry into another folder.
            if state.current_view() == ViewKind::Scratch {
                Action::Ui(UiAction::EnterMoveScratchMode)
            } else {
                Action::Noop
            }
        }
        KeyCode::Char('n') => {
            if state.current_view() == ViewKind::Diff {
                Action::Ui(UiAction::DiffNextFile)
            } else {
                handle_new_session(state)
            }
        }
        KeyCode::Char('f') => handle_queue_prompt(state),
        KeyCode::Char('F') => handle_cancel_queued_prompts(state),
        KeyCode::Char('e') => handle_open_in_ide(state),
        KeyCode::Char('o') => handle_attach_new_window(state),
        KeyCode::Char('O') => handle_attach_all_new_windows(state),
        KeyCode::Char('w') => handle_worktree(state),
        KeyCode::Char('p') => {
            if state.current_view() == ViewKind::Diff {
                Action::Ui(UiAction::DiffPrevFile)
            } else {
                handle_diff_view(state)
            }
        }
        KeyCode::Char('r') => match state.current_view() {
            // On the Scratch view, `r` renames the selected entry.
            ViewKind::Scratch => Action::Ui(UiAction::EnterRenameScratchMode),
            ViewKind::Diff => Action::Ui(UiAction::RefreshDiff),
            _ => Action::Noop,
        },
        KeyCode::Char('y') => {
            // On the Scratch view, `y` copies the selected entry's path.
            if state.current_view() == ViewKind::Scratch {
                Action::Ui(UiAction::EnterCopyScratchPathMode)
            } else {
                Action::Noop
            }
        }
        KeyCode::Char('R') => {
            // On a session, `R` reloads it on the newest agent binary.
            if matches!(
                state.current_view(),
                ViewKind::Sessions | ViewKind::SessionDetail
            ) {
                return match resolve_session_id(state) {
                    Some(session_id) => Action::Agent(AgentAction::ReloadSession {
                        session_id,
                        confirmed: false,
                    }),
                    None => Action::Ui(UiAction::Toast("No session selected".to_string())),
                };
            }
            Action::Noop
        }
        KeyCode::Char('t') => {
            // On a session, `t` shows the agent team it leads.
            if matches!(
                state.current_view(),
                ViewKind::Sessions | ViewKind::SessionDetail
            ) {
                return match resolve_session_id(state) {
                    Some(context) => Action::Nav(NavAction::DrillIn {
                        view: ViewKind::TeamDetail,
                        context,
                    }),
                    None => Action::Ui(UiAction::Toast("No session selected".to_string())),
                };
            }
            Action::Noop
        }
        KeyCode::Tab => Action::Ui(UiAction::ToggleExpand),

        // Quit
        KeyCode::Char('q') => Action::Ui(UiAction::Quit),

        _ => Action::Noop,
    }
}

/// The Keepers views' own keys; `None` falls through to the shared ones
/// (navigation, `:`, `/`, `?`, `q`).
fn handle_keeper_key(key: KeyEvent, state: &AppState) -> Option<Action> {
    let view = state.current_view();
    if !matches!(view, ViewKind::Keepers | ViewKind::KeeperDetail) {
        return None;
    }
    let keeper = state.current_keeper();
    let id = || keeper.map(|k| k.keeper.id.clone());
    // A proposal's row (after the keepers): it only opens, read-only.
    let proposal = (view == ViewKind::Keepers)
        .then(|| state.store.keeper_rows.get(state.table_state.selected))
        .flatten()
        .filter(|r| r.id.starts_with(crate::application::proposals::ROW_PREFIX))
        .map(|r| r.id.clone());
    let none = || {
        Action::Ui(UiAction::Toast(if proposal.is_some() {
            "A proposal — create it in the clash desktop app".to_string()
        } else {
            "No keeper selected".to_string()
        }))
    };
    if proposal.is_some() && key.code == KeyCode::Char('c') {
        return Some(none());
    }
    let action = match key.code {
        KeyCode::Enter if view == ViewKind::Keepers => match id().or_else(|| proposal.clone()) {
            Some(context) => Action::Nav(NavAction::DrillIn {
                view: ViewKind::KeeperDetail,
                context,
            }),
            None => Action::Noop,
        },
        KeyCode::Char('c') => Action::Ui(UiAction::EnterKeeperCallMode),
        KeyCode::Char('a') => {
            id().map_or_else(none, |id| Action::Keeper(KeeperAction::Attach { id }))
        }
        KeyCode::Char('p') => match keeper {
            Some(k) => Action::Keeper(KeeperAction::SetPaused {
                id: k.keeper.id.clone(),
                paused: !k.keeper.paused,
            }),
            None => none(),
        },
        KeyCode::Char('x') => {
            id().map_or_else(none, |id| Action::Keeper(KeeperAction::CancelNext { id }))
        }
        KeyCode::Char('r') => {
            id().map_or_else(none, |id| Action::Keeper(KeeperAction::RunAgain { id }))
        }
        KeyCode::Char('e') => id().map_or_else(none, |id| {
            Action::Keeper(KeeperAction::OpenFile {
                id,
                file: KeeperFile::Charter,
            })
        }),
        KeyCode::Char('E') => id().map_or_else(none, |id| {
            Action::Keeper(KeeperAction::OpenFile {
                id,
                file: KeeperFile::Notebook,
            })
        }),
        _ => return None,
    };
    Some(action)
}

fn handle_input_mode(key: KeyEvent) -> Action {
    match key.code {
        KeyCode::Enter => Action::Ui(UiAction::SubmitInput(String::new())),
        KeyCode::Esc => Action::Ui(UiAction::ExitInputMode),
        _ => Action::Noop,
    }
}

/// Translate a crossterm `KeyEvent` into a `tui_input::InputRequest`.
///
/// Mirrors the table built into `tui-input`'s own crossterm bridge — duplicated
/// here because we depend on `tui-input` with `default-features = false` to
/// avoid pulling its (newer) crossterm version into the dep graph alongside
/// our own.
///
/// Covers the standard line-editing repertoire: char insert, Backspace/Delete,
/// Left/Right (char), Alt+Left/Right and Ctrl+Left/Right (word), Home/End,
/// Ctrl+A/E (start/end), Ctrl+W and Alt+Backspace (kill-word back), Ctrl+Delete
/// and Alt+D (kill-word forward), Ctrl+U (kill-line), Ctrl+K (kill to end).
/// Returns `None` for keys that are not editing actions (callers should treat
/// those as "do nothing" within input mode — `Enter` and `Esc` are handled
/// separately at the call site).
pub fn key_to_input_request(key: KeyEvent) -> Option<tui_input::InputRequest> {
    use crossterm::event::{KeyEventKind, KeyModifiers};
    use tui_input::InputRequest::*;
    use KeyCode::*;

    // Ignore `Release` events; treat `Press` and `Repeat` identically.
    if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
        return None;
    }

    match (key.code, key.modifiers) {
        (Backspace, KeyModifiers::NONE) | (Char('h'), KeyModifiers::CONTROL) => {
            Some(DeletePrevChar)
        }
        (Delete, KeyModifiers::NONE) => Some(DeleteNextChar),

        (Left, KeyModifiers::NONE) | (Char('b'), KeyModifiers::CONTROL) => Some(GoToPrevChar),
        (Left, KeyModifiers::CONTROL)
        | (Left, KeyModifiers::ALT)
        | (Char('b'), KeyModifiers::ALT)
        | (Char('b'), KeyModifiers::META) => Some(GoToPrevWord),

        (Right, KeyModifiers::NONE) | (Char('f'), KeyModifiers::CONTROL) => Some(GoToNextChar),
        (Right, KeyModifiers::CONTROL)
        | (Right, KeyModifiers::ALT)
        | (Char('f'), KeyModifiers::ALT)
        | (Char('f'), KeyModifiers::META) => Some(GoToNextWord),

        (Char('u'), KeyModifiers::CONTROL) => Some(DeleteLine),
        (Char('w'), KeyModifiers::CONTROL)
        | (Char('d'), KeyModifiers::ALT)
        | (Char('d'), KeyModifiers::META)
        | (Backspace, KeyModifiers::ALT)
        | (Backspace, KeyModifiers::META) => Some(DeletePrevWord),

        (Delete, KeyModifiers::CONTROL) => Some(DeleteNextWord),
        (Char('k'), KeyModifiers::CONTROL) => Some(DeleteTillEnd),

        (Char('a'), KeyModifiers::CONTROL) | (Home, KeyModifiers::NONE) => Some(GoToStart),
        (Char('e'), KeyModifiers::CONTROL) | (End, KeyModifiers::NONE) => Some(GoToEnd),

        (Char(c), KeyModifiers::NONE) | (Char(c), KeyModifiers::SHIFT) => Some(InsertChar(c)),

        _ => None,
    }
}

fn handle_confirm_mode(key: KeyEvent, _state: &AppState) -> Action {
    match key.code {
        KeyCode::Char('y') | KeyCode::Char('Y') => Action::Ui(UiAction::ConfirmYes),
        KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => Action::Ui(UiAction::ConfirmNo),
        _ => Action::Noop,
    }
}

fn handle_picker_mode(key: KeyEvent) -> Action {
    match key.code {
        KeyCode::Char('j') | KeyCode::Down => Action::Ui(UiAction::PickerDown),
        KeyCode::Char('k') | KeyCode::Up => Action::Ui(UiAction::PickerUp),
        KeyCode::Enter => Action::Ui(UiAction::PickerSelect),
        KeyCode::Esc => Action::Ui(UiAction::PickerCancel),
        _ => Action::Noop,
    }
}

/// Get the subagent list matching what the Subagents view displays.
/// When there's a session context, returns only that session's subagents;
/// otherwise returns all subagents.
fn subagent_items(state: &AppState) -> Vec<&crate::domain::entities::Subagent> {
    if let Some(session_id) = state.current_session() {
        state
            .store
            .subagents
            .iter()
            .filter(|s| s.parent_session_id == session_id)
            .collect()
    } else {
        state.store.all_subagents.iter().collect()
    }
}

fn handle_enter(state: &AppState) -> Action {
    match state.current_view() {
        // Enter on Sessions = drill into SessionDetail
        ViewKind::Sessions => {
            let items = state.filtered_sessions();
            if let Some(session) = items.get(state.table_state.selected) {
                Action::Nav(NavAction::DrillIn {
                    view: ViewKind::SessionDetail,
                    context: session.id.clone(),
                })
            } else {
                Action::Noop
            }
        }
        // Enter on Subagents = drill into SubagentDetail
        ViewKind::Subagents => {
            let idx = state.table_state.selected;
            let items = subagent_items(state);
            if let Some(sa) = items.get(idx) {
                Action::Nav(NavAction::DrillIn {
                    view: ViewKind::SubagentDetail,
                    context: sa.id.clone(),
                })
            } else {
                Action::Noop
            }
        }
        // Enter on Scratch = open the selected note in an editor
        ViewKind::Scratch => open_selected_scratch(state),
        // SessionDetail → drill into its Subagents table
        ViewKind::SessionDetail => Action::Nav(NavAction::DrillIn {
            view: ViewKind::Subagents,
            context: String::new(),
        }),
        _ => Action::Noop,
    }
}

/// The scratch entry under the current selection, mapped through the visible
/// (collapsed-folder-aware) tree rows — selection indexes that visible list.
fn selected_scratch_note(state: &AppState) -> Option<&ScratchNote> {
    let visible = visible_scratch_indices(&state.store.scratch_notes, &state.expanded_scratch_dirs);
    visible
        .get(state.table_state.selected)
        .and_then(|&i| state.store.scratch_notes.get(i))
}

/// Open the selected scratch entry: a file goes to the editor picker, a folder
/// toggles expand/collapse (both via `ScratchAction::OpenInEditor`).
fn open_selected_scratch(state: &AppState) -> Action {
    if let Some(note) = selected_scratch_note(state) {
        Action::Scratch(ScratchAction::OpenInEditor {
            id: note.id.clone(),
        })
    } else {
        Action::Noop
    }
}

fn handle_create(state: &AppState) -> Action {
    // `c` creates what the view lists: a note on Scratch, a session elsewhere.
    match state.current_view() {
        ViewKind::Scratch => Action::Ui(UiAction::EnterNewScratchMode),
        _ => Action::Ui(UiAction::EnterNewSessionMode),
    }
}

fn handle_delete(state: &AppState) -> Action {
    match state.current_view() {
        ViewKind::Sessions => {
            let items = state.filtered_sessions();
            if let Some(session) = items.get(state.table_state.selected) {
                Action::Ui(UiAction::ShowConfirm {
                    message: drop_question(session),
                    on_confirm: Box::new(Action::Agent(AgentAction::DropSession {
                        session_id: session.id.clone(),
                    })),
                })
            } else {
                Action::Noop
            }
        }
        ViewKind::SessionDetail => {
            if let Some(session_id) = state.current_session() {
                if let Some(session) = state.store.find_session(session_id) {
                    Action::Ui(UiAction::ShowConfirm {
                        message: drop_question(session),
                        on_confirm: Box::new(Action::Agent(AgentAction::DropSession {
                            session_id: session.id.clone(),
                        })),
                    })
                } else {
                    Action::Noop
                }
            } else {
                Action::Noop
            }
        }
        ViewKind::Scratch => {
            if let Some(note) = selected_scratch_note(state) {
                let message = if note.is_dir {
                    format!("Delete folder '{}' and its contents?", note.title)
                } else {
                    format!("Delete note '{}'?", note.title)
                };
                Action::Ui(UiAction::ShowConfirm {
                    message,
                    on_confirm: Box::new(Action::Scratch(ScratchAction::Delete {
                        id: note.id.clone(),
                    })),
                })
            } else {
                Action::Noop
            }
        }
        _ => Action::Noop,
    }
}

/// Removing a lead ends its teammates; the question says so.
fn drop_question(session: &crate::domain::entities::Session) -> String {
    let display = format::session_display_name(session);
    teams::guard_question(teams::GuardAction::Kill, display, session.teammates)
        .unwrap_or_else(|| format!("Remove session '{}'?", display))
}

fn handle_delete_all(state: &AppState) -> Action {
    match state.current_view() {
        ViewKind::Sessions => Action::Ui(UiAction::ShowConfirm {
            message: "Remove ALL sessions?".to_string(),
            on_confirm: Box::new(Action::Agent(AgentAction::DropAllSessions)),
        }),
        _ => Action::Noop,
    }
}

/// Resolve the session ID from the current view context.
///
/// Returns `Some(session_id)` for views that have an actionable session
/// (Sessions, SessionDetail, Subagents, SubagentDetail), or `None`.
fn resolve_session_id(state: &AppState) -> Option<String> {
    match state.current_view() {
        ViewKind::Sessions => state
            .filtered_sessions()
            .get(state.table_state.selected)
            .map(|s| s.id.clone()),
        ViewKind::SessionDetail => state.current_session().map(|s| s.to_string()),
        ViewKind::TeamDetail => state.nav.current().context.clone(),
        ViewKind::Subagents => {
            let items = subagent_items(state);
            items
                .get(state.table_state.selected)
                .map(|sa| sa.parent_session_id.clone())
        }
        ViewKind::SubagentDetail => state
            .nav
            .current()
            .context
            .as_deref()
            .and_then(|aid| state.store.find_subagent(aid))
            .map(|sa| sa.parent_session_id.clone()),
        _ => None,
    }
}

fn handle_attach(state: &AppState) -> Action {
    // On the Scratch view, `a` creates a new note (there are no sessions here).
    if state.current_view() == ViewKind::Scratch {
        return Action::Ui(UiAction::EnterNewScratchMode);
    }
    if let Some(session_id) = resolve_session_id(state) {
        // Route based on Session.source: wild/external rows take over
        // the outside claude after a single confirm — kill its process
        // and resume the (dynamically associated, always latest)
        // conversation under the daemon, attached. Daemon/Unknown rows
        // fall through to the existing inline-attach via the daemon.
        if let Some(session) = state.store.find_session(&session_id) {
            use crate::domain::entities::SessionSource;
            if matches!(
                session.source,
                SessionSource::Wild | SessionSource::External
            ) {
                return match session.takeover_pid() {
                    Ok(pid) => {
                        let name = session
                            .name
                            .clone()
                            .filter(|n| !n.trim().is_empty())
                            .unwrap_or_else(|| format::short_id(&session.id, 8).to_string());
                        let mut message = format!(
                            "Take over '{}' (PID {})? The outside claude is killed and its conversation resumes here.",
                            name, pid
                        );
                        if let Some(lost) = teams::teammates_lost(session.teammates) {
                            message = format!("{message} {lost}");
                        }
                        Action::Ui(UiAction::ShowConfirm {
                            message,
                            on_confirm: Box::new(Action::Agent(AgentAction::TakeoverWild {
                                session_id,
                            })),
                        })
                    }
                    Err(reason) => Action::Ui(UiAction::Toast(reason.to_string())),
                };
            }
        }
        return Action::Agent(AgentAction::Attach { session_id });
    }
    Action::Noop
}

fn handle_open_in_ide(state: &AppState) -> Action {
    // On the Scratch view, `e` opens the selected note in an editor.
    if state.current_view() == ViewKind::Scratch {
        return open_selected_scratch(state);
    }
    if let Some(session_id) = resolve_session_id(state) {
        return Action::Agent(AgentAction::OpenInIde { session_id });
    }
    Action::Ui(UiAction::Toast("No session selected".to_string()))
}

/// `f` — compose a follow-up prompt for the selected session, delivered when
/// that session is next idle at its input prompt.
fn handle_queue_prompt(state: &AppState) -> Action {
    if resolve_session_id(state).is_none() {
        return Action::Ui(UiAction::Toast("No session selected".to_string()));
    }
    Action::Ui(UiAction::EnterQueuePromptMode)
}

/// `F` — drop every follow-up queued for the selected session. Its own key
/// rather than a mode of `f`: "queue" and "unqueue" are opposite intents, and
/// an empty submit meaning "cancel everything" is the kind of overload that
/// gets triggered by accident.
fn handle_cancel_queued_prompts(state: &AppState) -> Action {
    if resolve_session_id(state).is_none() {
        return Action::Ui(UiAction::Toast("No session selected".to_string()));
    }
    Action::Ui(UiAction::EnterCancelFollowUpMode)
}

fn handle_attach_new_window(state: &AppState) -> Action {
    if let Some(session_id) = resolve_session_id(state) {
        return Action::Agent(AgentAction::AttachNewWindow { session_id });
    }
    Action::Ui(UiAction::Toast("No session selected".to_string()))
}

fn handle_attach_all_new_windows(state: &AppState) -> Action {
    if state.current_view() != ViewKind::Sessions {
        return Action::Noop;
    }
    let count = state
        .filtered_sessions()
        .iter()
        .filter(|s| s.is_running && !state.externally_opened.contains(&s.id))
        .count();
    if count == 0 {
        return Action::Ui(UiAction::Toast(
            "No running sessions (or all already open)".to_string(),
        ));
    }
    Action::Ui(UiAction::ShowConfirm {
        message: format!("Open {} session(s) in new tabs?", count),
        on_confirm: Box::new(Action::Agent(AgentAction::AttachAllNewWindows)),
    })
}

fn handle_s_key(state: &AppState) -> Action {
    match state.current_view() {
        // On Sessions list, `s` stashes/unstashes the selected session
        ViewKind::Sessions => {
            let items = state.filtered_sessions();
            if let Some(session) = items.get(state.table_state.selected) {
                let stash = Action::Agent(AgentAction::StashSession {
                    session_id: session.id.clone(),
                });
                let display = format::session_display_name(session);
                match teams::guard_question(teams::GuardAction::Stash, display, session.teammates) {
                    Some(message) if session.is_running => Action::Ui(UiAction::ShowConfirm {
                        message,
                        on_confirm: Box::new(stash),
                    }),
                    _ => stash,
                }
            } else {
                Action::Noop
            }
        }
        // On SessionDetail, `s` drills into Subagents
        ViewKind::SessionDetail => Action::Nav(NavAction::DrillIn {
            view: ViewKind::Subagents,
            context: String::new(),
        }),
        _ => Action::Noop,
    }
}

fn handle_inspect(state: &AppState) -> Action {
    match state.current_view() {
        ViewKind::Sessions => {
            let items = state.filtered_sessions();
            if let Some(session) = items.get(state.table_state.selected) {
                Action::Nav(NavAction::DrillIn {
                    view: ViewKind::SessionDetail,
                    context: session.id.clone(),
                })
            } else {
                Action::Noop
            }
        }
        ViewKind::Subagents => Action::Nav(NavAction::DrillIn {
            view: ViewKind::SubagentDetail,
            context: String::new(),
        }),
        _ => Action::Noop,
    }
}

fn handle_diff_view(state: &AppState) -> Action {
    if let Some(session_id) = resolve_session_id(state) {
        return Action::Nav(NavAction::DrillIn {
            view: ViewKind::Diff,
            context: session_id,
        });
    }
    Action::Noop
}

fn handle_new_session(state: &AppState) -> Action {
    match state.current_view() {
        ViewKind::Sessions | ViewKind::SessionDetail => Action::Ui(UiAction::EnterNewSessionMode),
        ViewKind::Scratch => Action::Ui(UiAction::EnterNewScratchMode),
        _ => Action::Noop,
    }
}

fn handle_worktree(state: &AppState) -> Action {
    match state.current_view() {
        ViewKind::Sessions => {
            let items = state.filtered_sessions();
            if let Some(session) = items.get(state.table_state.selected) {
                Action::Agent(AgentAction::SpawnInWorktree {
                    session_id: session.id.clone(),
                })
            } else {
                Action::Noop
            }
        }
        ViewKind::SessionDetail => {
            if let Some(id) = state.current_session() {
                Action::Agent(AgentAction::SpawnInWorktree {
                    session_id: id.to_string(),
                })
            } else {
                Action::Noop
            }
        }
        _ => Action::Noop,
    }
}

/// Parse a command string (from `:` mode).
pub fn parse_command(cmd: &str) -> Action {
    let cmd = cmd.trim();

    // Handle "rename <name>" — rename the current session (resolved by reducer)
    if cmd == "rename" || cmd.starts_with("rename ") {
        let name = cmd.strip_prefix("rename").unwrap().trim();
        if !name.is_empty() {
            return Action::Agent(crate::application::actions::AgentAction::RenameSession {
                session_id: String::new(), // Placeholder — reducer resolves from nav context
                name: name.to_string(),
            });
        }
        return Action::Ui(UiAction::Toast("Usage: rename <new name>".to_string()));
    }

    // Handle "new [--preset <name>] [path]" to spawn a session
    if cmd == "new" || cmd.starts_with("new ") {
        let rest = cmd.strip_prefix("new").unwrap().trim();
        // Check for --preset flag
        if let Some(after_flag) = rest.strip_prefix("--preset") {
            let preset_name = after_flag.trim();
            if preset_name.is_empty() {
                return Action::Ui(UiAction::Toast("Usage: new --preset <name>".to_string()));
            }
            return Action::Agent(AgentAction::SpawnSessionFromPreset {
                preset_name: preset_name.to_string(),
            });
        }
        // `new --agent <claude|omp|hermes> <path>` picks the agent; bare `new <path>`
        // takes the configured default.
        let (agent, rest) = match rest.strip_prefix("--agent") {
            Some(after) => {
                let after = after.trim_start();
                let (kind, path) = after.split_once(' ').unwrap_or((after, ""));
                (
                    Some(crate::domain::entities::AgentKind::parse(kind)),
                    path.trim(),
                )
            }
            None => (None, rest),
        };
        if rest.is_empty() {
            // No path — prompt for it (or show preset picker)
            return Action::Ui(UiAction::EnterNewSessionMode);
        }
        return Action::Agent(AgentAction::SpawnSession {
            cwd: rest.to_string(),
            name: None,
            agent,
        });
    }

    // Handle "presets" — list available presets
    if cmd == "presets" {
        return Action::Ui(UiAction::Toast("Use :new to see preset picker".to_string()));
    }

    // Handle "diff" — navigate to diff view (session resolved by reducer)
    if cmd == "diff" {
        return Action::Nav(NavAction::DrillIn {
            view: ViewKind::Diff,
            context: String::new(), // resolved from nav context
        });
    }

    match cmd {
        "scratch" | "notes" | "note" => Action::Nav(NavAction::NavigateTo(ViewKind::Scratch)),
        "keepers" | "keeper" => Action::Nav(NavAction::NavigateTo(ViewKind::Keepers)),
        "sessions" | "session" => Action::Nav(NavAction::NavigateTo(ViewKind::Sessions)),
        "active" => Action::Ui(UiAction::SetSessionFilter(
            crate::application::state::SessionFilter::Active,
        )),
        "all" => Action::Ui(UiAction::SetSessionFilter(
            crate::application::state::SessionFilter::All,
        )),
        "external" | "wild" => Action::Ui(UiAction::SetSessionFilter(
            crate::application::state::SessionFilter::External,
        )),
        "subagents" | "subagent" => Action::Nav(NavAction::NavigateTo(ViewKind::Subagents)),
        "tour" | "guide" => Action::Ui(UiAction::StartTour),
        "update" | "upgrade" => Action::Ui(UiAction::RequestUpdate),
        "reload" | "reload-config" => Action::Ui(UiAction::ReloadConfig),
        "config" => Action::Ui(UiAction::Toast(format!(
            "Config: {} — edit it, then :reload",
            crate::infrastructure::config::Config::config_path().display()
        ))),
        "quit" | "q" => Action::Ui(UiAction::Quit),
        _ => Action::Ui(UiAction::Toast(format!("Unknown command: {}", cmd))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `config.toml` is watched, so `:reload` is only ever a nudge — but it is
    /// the documented escape hatch when a watcher is unavailable.
    #[test]
    fn test_parse_command_reload_config() {
        for spelling in [":reload", ":reload-config"] {
            let cmd = spelling.trim_start_matches(':');
            match parse_command(cmd) {
                Action::Ui(UiAction::ReloadConfig) => {}
                other => panic!("{} should reload config, got {:?}", spelling, other),
            }
        }
    }

    #[test]
    fn test_parse_command_config_shows_the_path() {
        match parse_command("config") {
            Action::Ui(UiAction::Toast(message)) => {
                assert!(message.contains("config.toml"), "{}", message);
                assert!(message.contains(":reload"), "{}", message);
            }
            other => panic!("Expected a toast with the path, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_command_quit() {
        match parse_command("q") {
            Action::Ui(UiAction::Quit) => {}
            _ => panic!("Expected Quit"),
        }
    }

    #[test]
    fn test_parse_command_unknown() {
        match parse_command("foobar") {
            Action::Ui(UiAction::Toast(_)) => {}
            _ => panic!("Expected Toast for unknown command"),
        }
    }

    #[test]
    fn test_parse_command_rename() {
        match parse_command("rename my-session") {
            Action::Agent(AgentAction::RenameSession { session_id, name }) => {
                assert!(session_id.is_empty()); // placeholder, resolved by reducer
                assert_eq!(name, "my-session");
            }
            other => panic!("Expected RenameSession, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_command_rename_no_arg() {
        match parse_command("rename") {
            Action::Ui(UiAction::Toast(msg)) => {
                assert!(msg.contains("Usage"));
            }
            other => panic!("Expected Toast with usage hint, got {:?}", other),
        }
    }

    #[test]
    fn test_w_key_on_sessions_view() {
        let mut state = AppState::new();
        state.store.sessions = vec![crate::domain::entities::Session {
            id: "s1".to_string(),
            is_running: true,
            ..Default::default()
        }];
        state.table_state.selected = 0;
        // Default view is Sessions
        let key = KeyEvent::new(KeyCode::Char('w'), crossterm::event::KeyModifiers::NONE);
        match handle_key(key, &state) {
            Action::Agent(AgentAction::SpawnInWorktree { session_id }) => {
                assert_eq!(session_id, "s1");
            }
            other => panic!("Expected SpawnInWorktree, got {:?}", other),
        }
    }

    #[test]
    fn test_w_key_on_scratch_view_is_noop() {
        let mut state = AppState::new();
        state.nav.push(ViewKind::Scratch, None);
        let key = KeyEvent::new(KeyCode::Char('w'), crossterm::event::KeyModifiers::NONE);
        match handle_key(key, &state) {
            Action::Noop => {}
            other => panic!("Expected Noop on Scratch view, got {:?}", other),
        }
    }

    #[test]
    fn test_a_key_on_wild_row_shows_takeover_confirm() {
        let mut state = AppState::new();
        let mut s = crate::domain::entities::Session {
            id: "wild-sid".to_string(),
            is_running: true,
            status: crate::domain::entities::SessionStatus::Running,
            ..Default::default()
        };
        s.source = crate::domain::entities::SessionSource::Wild;
        s.wild_pid = Some(4242);
        state.store.sessions = vec![s];
        state.table_state.selected = 0;
        let key = KeyEvent::new(KeyCode::Char('a'), crossterm::event::KeyModifiers::NONE);
        match handle_key(key, &state) {
            Action::Ui(UiAction::ShowConfirm {
                message,
                on_confirm,
            }) => {
                assert!(message.contains("4242"), "confirm names the PID");
                match *on_confirm {
                    Action::Agent(AgentAction::TakeoverWild { ref session_id }) => {
                        assert_eq!(session_id, "wild-sid");
                    }
                    other => panic!("Expected TakeoverWild on confirm, got {:?}", other),
                }
            }
            other => panic!("Expected ShowConfirm, got {:?}", other),
        }
    }

    #[test]
    fn test_a_key_on_synthetic_wild_row_toasts_reason() {
        let mut state = AppState::new();
        let mut s = crate::domain::entities::Session {
            id: "wild-pid-777".to_string(),
            is_running: true,
            status: crate::domain::entities::SessionStatus::Running,
            ..Default::default()
        };
        s.source = crate::domain::entities::SessionSource::Wild;
        s.wild_pid = Some(777);
        state.store.sessions = vec![s];
        state.table_state.selected = 0;
        let key = KeyEvent::new(KeyCode::Char('a'), crossterm::event::KeyModifiers::NONE);
        match handle_key(key, &state) {
            Action::Ui(UiAction::Toast(_)) => {}
            other => panic!("Expected Toast on synthetic wild row, got {:?}", other),
        }
    }

    #[test]
    fn test_f_key_opens_the_follow_up_composer() {
        let mut state = AppState::new();
        state.store.sessions = vec![crate::domain::entities::Session {
            id: "s1".to_string(),
            is_running: true,
            ..Default::default()
        }];
        state.table_state.selected = 0;
        let f = KeyEvent::new(KeyCode::Char('f'), crossterm::event::KeyModifiers::NONE);
        assert!(matches!(
            handle_key(f, &state),
            Action::Ui(UiAction::EnterQueuePromptMode)
        ));
        // Shift+F is the opposite intent, not a mode of the same key.
        let big_f = KeyEvent::new(KeyCode::Char('F'), crossterm::event::KeyModifiers::SHIFT);
        assert!(matches!(
            handle_key(big_f, &state),
            Action::Ui(UiAction::EnterCancelFollowUpMode)
        ));
    }

    #[test]
    fn test_f_key_without_a_session_toasts() {
        let state = AppState::new();
        let f = KeyEvent::new(KeyCode::Char('f'), crossterm::event::KeyModifiers::NONE);
        assert!(matches!(
            handle_key(f, &state),
            Action::Ui(UiAction::Toast(_))
        ));
    }

    #[test]
    fn test_o_key_on_sessions_view_attaches_new_window() {
        let mut state = AppState::new();
        state.store.sessions = vec![crate::domain::entities::Session {
            id: "s1".to_string(),
            is_running: true,
            ..Default::default()
        }];
        state.table_state.selected = 0;
        let key = KeyEvent::new(KeyCode::Char('o'), crossterm::event::KeyModifiers::NONE);
        match handle_key(key, &state) {
            Action::Agent(AgentAction::AttachNewWindow { session_id }) => {
                assert_eq!(session_id, "s1");
            }
            other => panic!("Expected AttachNewWindow, got {:?}", other),
        }
    }

    #[test]
    fn test_o_key_on_session_detail_attaches_new_window() {
        let mut state = AppState::new();
        state.store.sessions = vec![crate::domain::entities::Session {
            id: "s1".to_string(),
            is_running: true,
            ..Default::default()
        }];
        state.session_filter = crate::application::state::SessionFilter::All;
        state
            .nav
            .push(ViewKind::SessionDetail, Some("s1".to_string()));
        let key = KeyEvent::new(KeyCode::Char('o'), crossterm::event::KeyModifiers::NONE);
        match handle_key(key, &state) {
            Action::Agent(AgentAction::AttachNewWindow { session_id }) => {
                assert_eq!(session_id, "s1");
            }
            other => panic!("Expected AttachNewWindow, got {:?}", other),
        }
    }

    #[test]
    fn test_shift_o_on_sessions_shows_confirm() {
        let mut state = AppState::new();
        state.store.sessions = vec![crate::domain::entities::Session {
            id: "s1".to_string(),
            is_running: true,
            ..Default::default()
        }];
        let key = KeyEvent::new(KeyCode::Char('O'), crossterm::event::KeyModifiers::SHIFT);
        match handle_key(key, &state) {
            Action::Ui(UiAction::ShowConfirm {
                message,
                on_confirm,
            }) => {
                assert!(message.contains("1 session"));
                assert!(matches!(
                    *on_confirm,
                    Action::Agent(AgentAction::AttachAllNewWindows)
                ));
            }
            other => panic!("Expected ShowConfirm, got {:?}", other),
        }
    }

    #[test]
    fn test_shift_o_no_running_sessions_toasts() {
        let mut state = AppState::new();
        state.session_filter = crate::application::state::SessionFilter::All;
        state.store.sessions = vec![crate::domain::entities::Session {
            id: "idle1".to_string(),
            is_running: false,
            status: crate::domain::entities::SessionStatus::Stashed,
            ..Default::default()
        }];
        let key = KeyEvent::new(KeyCode::Char('O'), crossterm::event::KeyModifiers::SHIFT);
        match handle_key(key, &state) {
            Action::Ui(UiAction::Toast(msg)) => {
                assert!(msg.contains("No running"));
            }
            other => panic!("Expected Toast, got {:?}", other),
        }
    }

    #[test]
    fn test_shift_o_on_session_detail_is_noop() {
        let mut state = AppState::new();
        state.store.sessions = vec![crate::domain::entities::Session {
            id: "s1".to_string(),
            is_running: true,
            ..Default::default()
        }];
        state.session_filter = crate::application::state::SessionFilter::All;
        state
            .nav
            .push(ViewKind::SessionDetail, Some("s1".to_string()));
        let key = KeyEvent::new(KeyCode::Char('O'), crossterm::event::KeyModifiers::SHIFT);
        match handle_key(key, &state) {
            Action::Noop => {}
            other => panic!("Expected Noop on SessionDetail, got {:?}", other),
        }
    }

    #[test]
    fn test_e_key_sessions_view() {
        let mut state = AppState::new();
        state.store.sessions = vec![crate::domain::entities::Session {
            id: "s1".to_string(),
            is_running: true,
            ..Default::default()
        }];
        state.table_state.selected = 0;
        let key = KeyEvent::new(KeyCode::Char('e'), crossterm::event::KeyModifiers::NONE);
        match handle_key(key, &state) {
            Action::Agent(AgentAction::OpenInIde { session_id }) => {
                assert_eq!(session_id, "s1");
            }
            other => panic!("Expected OpenInIde, got {:?}", other),
        }
    }

    #[test]
    fn test_e_key_without_a_session_toasts() {
        let mut state = AppState::new();
        state
            .nav
            .push(crate::adapters::views::ViewKind::Subagents, None);
        let key = KeyEvent::new(KeyCode::Char('e'), crossterm::event::KeyModifiers::NONE);
        match handle_key(key, &state) {
            Action::Ui(UiAction::Toast(msg)) => {
                assert!(msg.contains("No session selected"));
            }
            other => panic!("Expected Toast, got {:?}", other),
        }
    }

    #[test]
    fn test_picker_mode_keys() {
        let key_j = KeyEvent::new(KeyCode::Char('j'), crossterm::event::KeyModifiers::NONE);
        match handle_picker_mode(key_j) {
            Action::Ui(UiAction::PickerDown) => {}
            other => panic!("Expected PickerDown, got {:?}", other),
        }

        let key_k = KeyEvent::new(KeyCode::Char('k'), crossterm::event::KeyModifiers::NONE);
        match handle_picker_mode(key_k) {
            Action::Ui(UiAction::PickerUp) => {}
            other => panic!("Expected PickerUp, got {:?}", other),
        }

        let key_enter = KeyEvent::new(KeyCode::Enter, crossterm::event::KeyModifiers::NONE);
        match handle_picker_mode(key_enter) {
            Action::Ui(UiAction::PickerSelect) => {}
            other => panic!("Expected PickerSelect, got {:?}", other),
        }

        let key_esc = KeyEvent::new(KeyCode::Esc, crossterm::event::KeyModifiers::NONE);
        match handle_picker_mode(key_esc) {
            Action::Ui(UiAction::PickerCancel) => {}
            other => panic!("Expected PickerCancel, got {:?}", other),
        }
    }

    #[test]
    fn test_o_key_on_scratch_view_toasts() {
        let mut state = AppState::new();
        state
            .nav
            .push(crate::adapters::views::ViewKind::Scratch, None);
        let key = KeyEvent::new(KeyCode::Char('o'), crossterm::event::KeyModifiers::NONE);
        match handle_key(key, &state) {
            Action::Ui(UiAction::Toast(msg)) => {
                assert!(msg.contains("No session selected"));
            }
            other => panic!("Expected Toast, got {:?}", other),
        }
    }

    #[test]
    fn test_delete_session_shows_name() {
        let mut state = AppState::new();
        state.store.sessions = vec![crate::domain::entities::Session {
            id: "abcdef1234567890".to_string(),
            name: Some("my-session".to_string()),
            is_running: true,
            ..Default::default()
        }];
        state.table_state.selected = 0;
        let key = KeyEvent::new(KeyCode::Char('d'), crossterm::event::KeyModifiers::NONE);
        match handle_key(key, &state) {
            Action::Ui(UiAction::ShowConfirm { message, .. }) => {
                assert!(
                    message.contains("my-session"),
                    "Expected name in confirm: {}",
                    message
                );
            }
            other => panic!("Expected ShowConfirm, got {:?}", other),
        }
    }

    #[test]
    fn dropping_or_stashing_a_lead_says_its_teammates_stop() {
        let mut state = AppState::new();
        state.store.sessions = vec![crate::domain::entities::Session {
            id: "abcdef1234567890".to_string(),
            name: Some("crew".to_string()),
            is_running: true,
            teammates: 2,
            ..Default::default()
        }];
        state.table_state.selected = 0;
        for c in ['d', 's'] {
            let key = KeyEvent::new(KeyCode::Char(c), crossterm::event::KeyModifiers::NONE);
            match handle_key(key, &state) {
                Action::Ui(UiAction::ShowConfirm { message, .. }) => {
                    assert!(message.contains("Its 2 teammates stop"), "{c}: {message}")
                }
                other => panic!("{c}: expected ShowConfirm, got {other:?}"),
            }
        }
        let key = KeyEvent::new(KeyCode::Char('t'), crossterm::event::KeyModifiers::NONE);
        assert!(matches!(
            handle_key(key, &state),
            Action::Nav(NavAction::DrillIn { view: ViewKind::TeamDetail, ref context })
                if context == "abcdef1234567890"
        ));
    }

    #[test]
    fn test_delete_session_detail_shows_name() {
        let mut state = AppState::new();
        state.store.sessions = vec![crate::domain::entities::Session {
            id: "abcdef1234567890".to_string(),
            name: Some("detail-session".to_string()),
            is_running: true,
            ..Default::default()
        }];
        state.session_filter = crate::application::state::SessionFilter::All;
        state.nav.push(
            ViewKind::SessionDetail,
            Some("abcdef1234567890".to_string()),
        );
        let key = KeyEvent::new(KeyCode::Char('d'), crossterm::event::KeyModifiers::NONE);
        match handle_key(key, &state) {
            Action::Ui(UiAction::ShowConfirm { message, .. }) => {
                assert!(
                    message.contains("detail-session"),
                    "Expected name in confirm: {}",
                    message
                );
            }
            other => panic!("Expected ShowConfirm, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_command_scratch() {
        for cmd in ["scratch", "notes", "note"] {
            match parse_command(cmd) {
                Action::Nav(NavAction::NavigateTo(ViewKind::Scratch)) => {}
                other => panic!("Expected NavigateTo Scratch for '{}', got {:?}", cmd, other),
            }
        }
    }

    #[test]
    fn test_c_key_on_scratch_view_creates_note() {
        let mut state = AppState::new();
        state.nav.push(ViewKind::Scratch, None);
        let key = KeyEvent::new(KeyCode::Char('c'), crossterm::event::KeyModifiers::NONE);
        assert!(matches!(
            handle_key(key, &state),
            Action::Ui(UiAction::EnterNewScratchMode)
        ));
    }

    #[test]
    fn test_m_key_on_scratch_view_moves_entry() {
        let mut state = AppState::new();
        state.nav.push(ViewKind::Scratch, None);
        let key = KeyEvent::new(KeyCode::Char('m'), crossterm::event::KeyModifiers::NONE);
        assert!(matches!(
            handle_key(key, &state),
            Action::Ui(UiAction::EnterMoveScratchMode)
        ));
    }

    #[test]
    fn test_y_key_on_scratch_view_copies_path() {
        let mut state = AppState::new();
        state.nav.push(ViewKind::Scratch, None);
        let key = KeyEvent::new(KeyCode::Char('y'), crossterm::event::KeyModifiers::NONE);
        assert!(matches!(
            handle_key(key, &state),
            Action::Ui(UiAction::EnterCopyScratchPathMode)
        ));
    }

    #[test]
    fn test_enter_on_scratch_opens_editor() {
        let mut state = AppState::new();
        state.nav.push(ViewKind::Scratch, None);
        state.store.scratch_notes = vec![crate::domain::entities::ScratchNote {
            id: "a.md".to_string(),
            title: "a".to_string(),
            ..Default::default()
        }];
        state.table_state.selected = 0;
        let key = KeyEvent::new(KeyCode::Enter, crossterm::event::KeyModifiers::NONE);
        match handle_key(key, &state) {
            Action::Scratch(ScratchAction::OpenInEditor { id }) => assert_eq!(id, "a.md"),
            other => panic!("Expected OpenInEditor, got {:?}", other),
        }
    }

    // ── key_to_input_request ──────────────────────────────────────

    mod input_request {
        use super::super::key_to_input_request;
        use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
        use tui_input::InputRequest;

        fn ev(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
            KeyEvent {
                code,
                modifiers,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            }
        }

        #[test]
        fn plain_char_inserts() {
            assert_eq!(
                key_to_input_request(ev(KeyCode::Char('a'), KeyModifiers::NONE)),
                Some(InputRequest::InsertChar('a'))
            );
        }

        #[test]
        fn shifted_char_inserts() {
            assert_eq!(
                key_to_input_request(ev(KeyCode::Char('A'), KeyModifiers::SHIFT)),
                Some(InputRequest::InsertChar('A'))
            );
        }

        #[test]
        fn alt_left_jumps_word_back() {
            assert_eq!(
                key_to_input_request(ev(KeyCode::Left, KeyModifiers::ALT)),
                Some(InputRequest::GoToPrevWord)
            );
        }

        #[test]
        fn alt_right_jumps_word_forward() {
            assert_eq!(
                key_to_input_request(ev(KeyCode::Right, KeyModifiers::ALT)),
                Some(InputRequest::GoToNextWord)
            );
        }

        #[test]
        fn ctrl_left_jumps_word_back() {
            assert_eq!(
                key_to_input_request(ev(KeyCode::Left, KeyModifiers::CONTROL)),
                Some(InputRequest::GoToPrevWord)
            );
        }

        #[test]
        fn ctrl_w_kills_word() {
            assert_eq!(
                key_to_input_request(ev(KeyCode::Char('w'), KeyModifiers::CONTROL)),
                Some(InputRequest::DeletePrevWord)
            );
        }

        #[test]
        fn alt_backspace_kills_word() {
            assert_eq!(
                key_to_input_request(ev(KeyCode::Backspace, KeyModifiers::ALT)),
                Some(InputRequest::DeletePrevWord)
            );
        }

        #[test]
        fn ctrl_u_kills_line() {
            assert_eq!(
                key_to_input_request(ev(KeyCode::Char('u'), KeyModifiers::CONTROL)),
                Some(InputRequest::DeleteLine)
            );
        }

        #[test]
        fn ctrl_k_kills_to_end() {
            assert_eq!(
                key_to_input_request(ev(KeyCode::Char('k'), KeyModifiers::CONTROL)),
                Some(InputRequest::DeleteTillEnd)
            );
        }

        #[test]
        fn ctrl_a_goes_to_start() {
            assert_eq!(
                key_to_input_request(ev(KeyCode::Char('a'), KeyModifiers::CONTROL)),
                Some(InputRequest::GoToStart)
            );
            assert_eq!(
                key_to_input_request(ev(KeyCode::Home, KeyModifiers::NONE)),
                Some(InputRequest::GoToStart)
            );
        }

        #[test]
        fn ctrl_e_goes_to_end() {
            assert_eq!(
                key_to_input_request(ev(KeyCode::Char('e'), KeyModifiers::CONTROL)),
                Some(InputRequest::GoToEnd)
            );
            assert_eq!(
                key_to_input_request(ev(KeyCode::End, KeyModifiers::NONE)),
                Some(InputRequest::GoToEnd)
            );
        }

        #[test]
        fn backspace_deletes_prev_char() {
            assert_eq!(
                key_to_input_request(ev(KeyCode::Backspace, KeyModifiers::NONE)),
                Some(InputRequest::DeletePrevChar)
            );
        }

        #[test]
        fn delete_deletes_next_char() {
            assert_eq!(
                key_to_input_request(ev(KeyCode::Delete, KeyModifiers::NONE)),
                Some(InputRequest::DeleteNextChar)
            );
        }

        #[test]
        fn release_events_are_ignored() {
            let mut e = ev(KeyCode::Char('a'), KeyModifiers::NONE);
            e.kind = KeyEventKind::Release;
            assert_eq!(key_to_input_request(e), None);
        }

        #[test]
        fn unknown_combos_return_none() {
            // Ctrl+Z isn't an editing action — leave it for the parent to handle.
            assert_eq!(
                key_to_input_request(ev(KeyCode::Char('z'), KeyModifiers::CONTROL)),
                None
            );
        }
    }

    #[test]
    fn the_keepers_views_have_their_own_keys() {
        use crate::domain::keeper::{Keeper, KeeperView};
        let mut state = AppState::new();
        state.store.keepers = vec![KeeperView {
            keeper: Keeper {
                id: "ci".into(),
                ..Default::default()
            },
            home: String::new(),
            calls: vec![],
            calls_today: 0,
            next: Default::default(),
            next_at: Default::default(),
            last_fired: Default::default(),
            wakes: vec![],
            started: vec![],
            starts_today: 0,
            tells_today: 0,
            runs: vec![],
            outcomes: vec![],
        }];
        state.nav.push(ViewKind::Keepers, None);
        let press = |c| KeyEvent::new(c, crossterm::event::KeyModifiers::NONE);
        assert!(matches!(
            handle_key(press(KeyCode::Enter), &state),
            Action::Nav(NavAction::DrillIn { view: ViewKind::KeeperDetail, ref context }) if context == "ci"
        ));
        assert!(matches!(
            handle_key(press(KeyCode::Char('p')), &state),
            Action::Keeper(KeeperAction::SetPaused { paused: true, .. })
        ));
        assert!(matches!(
            handle_key(press(KeyCode::Char('c')), &state),
            Action::Ui(UiAction::EnterKeeperCallMode)
        ));
        assert!(matches!(
            handle_key(press(KeyCode::Char('E')), &state),
            Action::Keeper(KeeperAction::OpenFile {
                file: KeeperFile::Notebook,
                ..
            })
        ));
        // Shared keys still work here.
        assert!(matches!(
            handle_key(press(KeyCode::Char('j')), &state),
            Action::Table(TableAction::Next)
        ));
        assert!(matches!(
            parse_command("keepers"),
            Action::Nav(NavAction::NavigateTo(ViewKind::Keepers))
        ));
        // A proposal's row, after the keepers: Enter opens it, nothing acts on it.
        state.store.proposals = vec![crate::application::proposals::Proposal {
            id: "p1".into(),
            kind: "keeper".into(),
            ..Default::default()
        }];
        state.store.rebuild_keeper_rows();
        state.table_state.selected = 1;
        assert!(matches!(
            handle_key(press(KeyCode::Enter), &state),
            Action::Nav(NavAction::DrillIn { view: ViewKind::KeeperDetail, ref context }) if context == "proposal:p1"
        ));
        for key in ['c', 'p', 'a'] {
            assert!(matches!(
                handle_key(press(KeyCode::Char(key)), &state),
                Action::Ui(UiAction::Toast(ref m)) if m.contains("desktop app")
            ));
        }
    }
}
