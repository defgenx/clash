//! Shared formatting utilities for the adapter layer.
//!
//! Reusable helpers for status rendering, string truncation, and display
//! formatting used across multiple view files.

use ratatui::style::Style;

use crate::adapters::tui::theme;
use crate::domain::entities::{Background, Session, SessionStatus};

// ── Status formatting ────────────────────────────────────────────

/// Ticks per animation frame. At ~10ms/tick this gives ~120ms per frame.
const TICKS_PER_STATUS_FRAME: usize = 12;

/// Returns an animated icon for a session status.
///
/// Active statuses (Thinking, Running, Starting, Prompting) cycle through
/// animation frames driven by the tick counter, giving visual feedback that
/// the session is alive. Static statuses (Waiting, Errored, Idle) use a
/// fixed icon.
pub fn status_icon(status: SessionStatus, tick: usize) -> &'static str {
    let frame = tick / TICKS_PER_STATUS_FRAME;
    match status {
        SessionStatus::Prompting => {
            // Blinking diamond — most urgent, demands user action
            const FRAMES: &[&str] = &["◆", "◇", "◆", "◇"];
            FRAMES[frame % FRAMES.len()]
        }
        SessionStatus::Thinking => {
            // Pulsing circle — Claude is reasoning
            const FRAMES: &[&str] = &["◌", "◎", "◉", "◎"];
            FRAMES[frame % FRAMES.len()]
        }
        SessionStatus::Running => {
            // Braille spinner — active tool execution
            const FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
            FRAMES[frame % FRAMES.len()]
        }
        SessionStatus::Starting => {
            // Filling circle — session booting up
            const FRAMES: &[&str] = &["○", "◔", "◑", "◕", "●", "◕", "◑", "◔"];
            FRAMES[frame % FRAMES.len()]
        }
        SessionStatus::Waiting => "◉",
        SessionStatus::Errored => "✗",
        SessionStatus::Stashed => "○",
        SessionStatus::Done => "✓",
    }
}

/// Returns a styled (text, style) pair for table cells.
pub fn status_cell(status: SessionStatus, tick: usize) -> (String, Style) {
    let icon = status_icon(status, tick);
    let label = status.to_string();
    let style = status_style(status);
    (format!("{} {}", icon, label), style)
}

/// A session's status cell: a session waiting at its prompt with work still
/// running behind it reads BACKGROUND, not WAITING.
pub fn session_status_cell(session: &Session, tick: usize) -> (String, Style) {
    if in_background(session) {
        return (
            "◐ BACKGROUND".to_string(),
            Style::default().fg(theme::STATUS_THINKING),
        );
    }
    status_cell(session.status, tick)
}

/// A session's status for the detail view, saying what still runs.
pub fn session_status_display(session: &Session, tick: usize) -> String {
    if in_background(session) {
        return format!(
            "◐ BACKGROUND (at its prompt; {} still running)",
            background_words(&session.background)
        );
    }
    status_display(session.status, tick)
}

fn in_background(session: &Session) -> bool {
    session.status == SessionStatus::Waiting && !session.background.is_empty()
}

/// `1 shell, 2 background tasks, 2 teammates`. `backgroundWords` in
/// gui/dist/status-info.js says the same.
pub fn background_words(bg: &Background) -> String {
    let part = |n: u32, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    [
        part(bg.shells, "shell", "shells"),
        part(bg.tasks, "background task", "background tasks"),
        part(bg.teammates, "teammate", "teammates"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

/// Returns the display string for detail views (animated icon + label + context).
pub fn status_display(status: SessionStatus, tick: usize) -> String {
    let icon = status_icon(status, tick);
    match status {
        SessionStatus::Waiting => format!("{} WAITING FOR INPUT", icon),
        SessionStatus::Thinking => format!("{} THINKING", icon),
        SessionStatus::Running => format!("{} RUNNING", icon),
        SessionStatus::Starting => format!("{} STARTING", icon),
        SessionStatus::Prompting => format!("{} PROMPTING (approval needed)", icon),
        SessionStatus::Errored => format!("{} ERRORED (process died)", icon),
        SessionStatus::Stashed => format!("{} STASHED", icon),
        SessionStatus::Done => format!("{} DONE", icon),
    }
}

/// Returns the color style for a status.
pub fn status_style(status: SessionStatus) -> Style {
    let color = match status {
        SessionStatus::Waiting => theme::STATUS_WAITING,
        SessionStatus::Thinking => theme::STATUS_THINKING,
        SessionStatus::Running => theme::STATUS_RUNNING,
        SessionStatus::Starting => theme::STATUS_STARTING,
        SessionStatus::Prompting => theme::STATUS_PROMPTING,
        SessionStatus::Errored => theme::ERROR_COLOR,
        SessionStatus::Stashed => theme::STATUS_IDLE,
        SessionStatus::Done => theme::STATUS_IDLE,
    };
    Style::default().fg(color)
}

// ── String utilities ─────────────────────────────────────────────

pub use crate::application::text::truncate;

pub use crate::domain::entities::short_id;

/// Return the value or "—" if empty.
pub fn or_dash(s: &str) -> &str {
    if s.is_empty() {
        "—"
    } else {
        s
    }
}

// ── Filesystem display helpers ──────────────────────────────────

/// Format a worktree name for display using stored fields.
///
/// Returns `"⊟ project/name"` when project is known, `"⊟ name"` otherwise.
pub fn worktree_display(name: &str, project: Option<&str>) -> String {
    match project {
        Some(proj) => format!("⊟ {}/{}", proj, name),
        None => format!("⊟ {}", name),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_waiting_session_with_work_behind_it_reads_background() {
        let mut s = Session {
            status: SessionStatus::Waiting,
            is_running: true,
            ..Default::default()
        };
        assert!(!session_status_cell(&s, 0).0.contains("BACKGROUND"));
        s.background = Background {
            shells: 1,
            tasks: 2,
            teammates: 0,
        };
        assert_eq!(session_status_cell(&s, 0).0, "◐ BACKGROUND");
        assert!(session_status_display(&s, 0).contains("1 shell, 2 background tasks still running"));
        s.status = SessionStatus::Thinking;
        assert!(!session_status_cell(&s, 0).0.contains("BACKGROUND"));
    }

    use super::*;

    // ── worktree_display tests ──────────────────────────────────

    #[test]
    fn worktree_display_with_project() {
        assert_eq!(worktree_display("wt-abc", Some("clash")), "⊟ clash/wt-abc");
    }

    #[test]
    fn worktree_display_without_project() {
        assert_eq!(worktree_display("wt-abc", None), "⊟ wt-abc");
    }
}
