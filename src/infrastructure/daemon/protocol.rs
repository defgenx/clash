//! Wire protocol for daemon ↔ client communication.
//!
//! Uses NDJSON (newline-delimited JSON) over Unix domain sockets.
//! Terminal data is base64-encoded to avoid escape-sequence issues in JSON.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Serde default for `CreateSession::raw_startup` — preserves the original
/// raw-mode-at-startup behavior when a field-less request is deserialized.
fn default_true() -> bool {
    true
}

// ── Client → Daemon requests ─────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// List all managed PTY sessions.
    ListSessions,

    /// Create a new PTY session (spawns claude).
    CreateSession {
        /// Unique session ID (caller-generated or UUID).
        session_id: String,
        /// Claude binary path.
        bin: String,
        /// CLI arguments (e.g. ["--resume", "abc123"]).
        args: Vec<String>,
        /// Working directory (empty = inherit).
        cwd: String,
        /// Optional human-readable label for the session.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Initial terminal width (0 = default 120).
        #[serde(default)]
        cols: u16,
        /// Initial terminal height (0 = default 40).
        #[serde(default)]
        rows: u16,
        /// Additional environment variables to set in the spawned process.
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        env_vars: HashMap<String, String>,
        /// Put the PTY into raw mode at startup. True for TUI apps (Claude)
        /// that set their own termios; false for interactive shells, which
        /// need the default cooked termios so Ctrl+C/ISIG and OPOST work.
        /// Defaults to true for backward compatibility with older clients.
        #[serde(default = "default_true")]
        raw_startup: bool,
    },

    /// Attach to an existing session (start receiving output).
    /// The server replays the session's output history in chunks after
    /// Ok so the client can paint Claude's last screen state — including
    /// background colors, cursor position, and SGR attributes — before
    /// live output begins.
    Attach { session_id: String },

    /// Detach from a session (stop receiving output).
    Detach { session_id: String },

    /// Send input bytes to a session's PTY.
    Input {
        session_id: String,
        /// Base64-encoded bytes.
        data: String,
    },

    /// Resize a session's PTY.
    Resize {
        session_id: String,
        cols: u16,
        rows: u16,
    },

    /// Kill a session.
    Kill { session_id: String },

    /// The session's visible screen as text, one entry per row.
    Screen { session_id: String },

    /// The newest `rows` rows of scrollback above the session's screen
    /// (`daemon::history`).
    History { session_id: String, rows: usize },

    /// Ping (keepalive).
    Ping,

    /// Request daemon shutdown.
    Shutdown,
}

// ── Daemon → Client events ───────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// Response to ListSessions.
    Sessions { sessions: Vec<SessionInfo> },

    /// Terminal output from a session.
    Output {
        session_id: String,
        /// Base64-encoded bytes.
        data: String,
    },

    /// Session exited.
    Exited {
        session_id: String,
        exit_code: Option<i32>,
    },

    /// Acknowledgement (success).
    Ok {
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },

    /// Error response.
    Error { message: String },

    /// Pong (keepalive response).
    Pong,

    /// Response to Screen: the visible rows, trailing blanks trimmed, and the
    /// same screen with its colours (see `ScreenView`).
    Screen {
        session_id: String,
        lines: Vec<String>,
        #[serde(default)]
        view: ScreenView,
    },

    /// Response to History.
    History {
        session_id: String,
        view: HistoryView,
    },
}

/// The visible screen as a terminal draws it: `ansi` is base64 of bytes that
/// repaint it, colours included, on a blank terminal of `cols` × `rows`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ScreenView {
    #[serde(default)]
    pub ansi: String,
    #[serde(default)]
    pub cols: u16,
    #[serde(default)]
    pub rows: u16,
    /// (row, col) of the cursor, 0-based.
    #[serde(default)]
    pub cursor: (u16, u16),
    #[serde(default)]
    pub cursor_hidden: bool,
    /// Text typed in the agent's input box and not sent
    /// (`conversation_input::input_draft`).
    #[serde(default)]
    pub draft: Option<String>,
    /// How the app on screen wants mouse reports (`sgr`, `utf8`, `x10`),
    /// empty when it reads no mouse. Such an app scrolls itself: a device
    /// sends it the wheel (`application::remote::wheel_bytes`).
    #[serde(default)]
    pub mouse: String,
}

/// Scrollback above the screen: `ansi` is base64 of bytes that draw its
/// `rows` rows on a blank terminal `cols` wide; `total` rows exist in all.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HistoryView {
    #[serde(default)]
    pub ansi: String,
    #[serde(default)]
    pub rows: usize,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub cols: u16,
}

impl HistoryView {
    /// The rows as plain text.
    pub fn lines(&self) -> Vec<String> {
        let ansi = decode_data(&self.ansi).unwrap_or_default();
        super::history::text(&ansi, self.rows, self.cols)
    }
}

pub use crate::domain::entities::SessionInfo;

// ── Helpers ──────────────────────────────────────────────────────

/// Encode bytes as base64 for JSON transport.
pub fn encode_data(data: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(data)
}

/// Decode base64 data from JSON transport.
pub fn decode_data(encoded: &str) -> Result<Vec<u8>, base64::DecodeError> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(encoded)
}
