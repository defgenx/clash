#[derive(Debug, Clone)]
pub enum UiAction {
    HideHelp,
    ToggleHelp,
    ShowConfirm {
        message: String,
        on_confirm: Box<crate::application::actions::Action>,
    },
    ConfirmYes,
    ConfirmNo,
    Toast(String),
    EnterCommandMode,
    /// Enter command mode with the input pre-seeded (cursor at end) — used by
    /// keybindings that scaffold a command for the user to complete, e.g.
    /// `create team `, `create task <team> `, `rename team <name> `.
    EnterCommandModeWith(String),
    EnterFilterMode,
    /// Open a picker to assign the selected task's owner (Tasks view) — lists
    /// the team's members plus an "unassigned" option.
    AssignTaskOwner,
    /// Prompt for directory and spawn a new session.
    EnterNewSessionMode,
    /// Prompt for a title and create a new scratch note (Scratch view).
    /// The new note lands in the selected folder, the selected file's folder,
    /// or the root — resolved by the reducer from the current selection.
    EnterNewScratchMode,
    /// Prompt for a name and create a new scratch folder (Scratch view),
    /// using the same parent-resolution rule as `EnterNewScratchMode`.
    EnterNewScratchDirMode,
    /// Prompt for a new name to rename the selected scratch entry (Scratch view).
    EnterRenameScratchMode,
    /// Open the follow-up composer for the selected session.
    EnterQueuePromptMode,
    /// Open the call composer for the selected keeper (Keepers views).
    EnterKeeperCallMode,
    /// Cancel a follow-up queued for the selected session: straight through
    /// when only one is pending, otherwise a picker over the queue.
    EnterCancelFollowUpMode,
    /// Open a folder picker to move the selected scratch entry into another
    /// folder (Scratch view). The selected entry, its descendants, and its
    /// current parent are excluded from the destination list.
    EnterMoveScratchMode,
    /// Open a picker to copy the selected scratch entry's path to the clipboard
    /// (Scratch view) — absolute path, path relative to the scratch root, or
    /// file name (IntelliJ-style "Copy Path/Reference…").
    EnterCopyScratchPathMode,
    /// Edit the current team's description (Teams/TeamDetail views).
    EditTeamDescription,
    /// Start the add-member input chain for the current team.
    AddTeamMember,
    /// Open a picker to remove a member from the current team.
    RemoveTeamMember,
    ExitInputMode,
    SubmitInput(String),
    CycleSectionFilter,
    SetSessionFilter(crate::application::state::SessionFilter),
    ScrollDown,
    ScrollUp,
    /// Toggle expand/collapse for the selected session's subagents.
    ToggleExpand,
    /// Start or restart the guided tour.
    StartTour,
    /// Advance to the next tour step (or finish).
    TourNext,
    /// Skip / close the tour.
    TourSkip,
    /// Trigger a self-update check + install.
    RequestUpdate,
    /// Re-read `config.toml` now (`:reload`), instead of waiting for the
    /// watcher to notice.
    ReloadConfig,
    /// The attached session exited.
    SessionExited {
        session_id: String,
    },
    Quit,
    /// Actually quit (after confirmation).
    QuitConfirmed,
    /// Immediate quit, bypassing graceful shutdown (Ctrl+C escape hatch).
    ForceQuit,
    /// Show a picker dialog.
    ShowPicker {
        title: String,
        items: Vec<crate::application::state::PickerItem>,
        on_select: crate::application::state::PickerAction,
    },
    PickerUp,
    PickerDown,
    PickerSelect,
    PickerCancel,
    /// Manual diff refresh (from `r` key on Diff view).
    RefreshDiff,
    /// Select the next file in the diff file list.
    DiffNextFile,
    /// Select the previous file in the diff file list.
    DiffPrevFile,
    /// Tick event — advances animation frame counter, clears stale toasts.
    Tick,
}
