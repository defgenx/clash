//! Keeper actions (the TUI's Keepers view). Contract: `docs/keepers.md`.

/// Which of a keeper's own files to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeeperFile {
    Charter,
    Notebook,
}

impl KeeperFile {
    pub fn file_name(self) -> &'static str {
        match self {
            KeeperFile::Charter => "charter.md",
            KeeperFile::Notebook => "notebook.md",
        }
    }
}

#[derive(Debug, Clone)]
pub enum KeeperAction {
    /// Call it yourself: delivered at its next idle prompt, waking it first.
    Call { id: String, text: String },
    /// Pause it fully, hold its calls, or resume it; your own calls still
    /// go through.
    SetPause {
        id: String,
        pause: crate::application::keeper::Pause,
    },
    /// Drop the call it would get next.
    CancelNext { id: String },
    /// Drop every call still waiting, paused or not; with `stop`, also stop
    /// the run in progress.
    ClearWaiting { id: String, stop: bool },
    /// Raise the call of its latest run again, when that run failed or stopped.
    RunAgain { id: String },
    /// Open its charter or notebook in the editor picker.
    OpenFile { id: String, file: KeeperFile },
    /// Attach to its session (resumed when it sleeps).
    Attach { id: String },
}
