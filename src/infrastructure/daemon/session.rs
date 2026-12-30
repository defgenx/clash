//! Per-session PTY management — each session is an isolated PTY subprocess.
//!
//! The daemon owns PtySessions. Each one:
//! - Spawns claude in a PTY (via openpty + fork)
//! - Runs output-reader thread that feeds a broadcast channel
//! - Maintains a vt100 screen mirror for status detection
//! - Accumulates raw output history (capped at 4 MB) for full replay on attach
//!   and for the scrollback a remote terminal shows (`history.rs`)
//! - Accepts input writes from any attached client

use std::collections::HashMap;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use nix::pty::openpty;
use nix::sys::termios::{cfmakeraw, tcgetattr, tcsetattr, SetArg};
use tokio::sync::broadcast;

use crate::domain::entities::Background;

/// Backpressure: max buffered output frames per client before dropping.
const OUTPUT_CHANNEL_CAPACITY: usize = 4096;

/// Max raw output history kept per session (4 MB). Oldest bytes are discarded
/// when this limit is reached so the session never grows unbounded.
const MAX_HISTORY_BYTES: usize = 4 * 1024 * 1024;

/// Input writes waiting for a session that is not reading; past it a write is
/// refused rather than queued without bound.
const INPUT_QUEUE: usize = 256;

/// Default screen size for status detection parser.
const STATUS_SCREEN_ROWS: u16 = 50;
const STATUS_SCREEN_COLS: u16 = 120;

/// A managed PTY session.
pub struct PtySession {
    pub session_id: String,
    /// Optional human-readable label for the session.
    pub name: Option<String>,
    pub pid: u32,
    pub created_at: u64,
    pub cwd: String,
    master_fd: i32,
    /// Shared with the input writer: the master closes once both are gone.
    _master_owned: Arc<OwnedFd>,
    alive: Arc<AtomicBool>,
    /// Input for the writer thread, in order (`write_input`).
    input: SyncSender<Vec<u8>>,
    /// The child's exit code once it exited (`None` inside: killed by a signal).
    exit_code: Arc<OnceLock<Option<i32>>>,
    /// Broadcast channel for output — subscribers get output frames.
    output_tx: broadcast::Sender<Vec<u8>>,
    /// Timestamp of last output received (epoch secs).
    last_output_at: Arc<std::sync::Mutex<u64>>,
    /// vt100 screen mirror — used to detect status by reading screen content.
    screen: Arc<std::sync::Mutex<vt100::Parser>>,
    /// Raw output history — replayed on attach for full session restore.
    history: Arc<std::sync::Mutex<Vec<u8>>>,
    _reader_handle: std::thread::JoinHandle<()>,
    _waiter_handle: std::thread::JoinHandle<()>,
    _writer_handle: std::thread::JoinHandle<()>,
}

impl PtySession {
    /// Spawn a new PTY session.
    ///
    /// `raw_startup` selects the slave PTY's line discipline at exec time:
    /// - `true` for agents that immediately set their own termios — see the
    ///   raw-mode comment below and `Harness::raw_startup`, which decides it
    ///   per agent (Hermes's REPL does not, so it starts cooked).
    /// - `false` for interactive shells, which adopt the startup termios as
    ///   the baseline they restore when running foreground commands. A shell
    ///   started on a raw PTY runs every command with ISIG/OPOST off, so
    ///   Ctrl+C/Ctrl+Z send no signal and output staircases. Leaving the
    ///   default cooked termios is what a real terminal window provides.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        session_id: String,
        name: Option<String>,
        bin: &str,
        args: &[String],
        cwd: Option<&str>,
        cols: u16,
        rows: u16,
        env_vars: &HashMap<String, String>,
        raw_startup: bool,
    ) -> std::io::Result<Self> {
        let pty = openpty(None, None).map_err(std::io::Error::other)?;

        let master_fd = pty.master.as_raw_fd();
        let slave_fd = pty.slave.as_raw_fd();

        // openpty's fds are inheritable. A master left open in a child keeps
        // that PTY alive after clash dies, so the agent never gets its SIGHUP
        // and outlives the app — every later child inherited every earlier
        // session's master. The slave is dup'd onto 0/1/2 in pre_exec, which
        // clears the flag on the copies.
        unsafe { libc::fcntl(master_fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        // Non-blocking, so a child that stops reading cannot wedge a write
        // (`write_nonblocking`); the reader polls before it reads.
        unsafe {
            let flags = libc::fcntl(master_fd, libc::F_GETFL);
            libc::fcntl(master_fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
        if slave_fd > 2 {
            unsafe { libc::fcntl(slave_fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        }

        // Put the PTY slave into raw mode before the child exec's. Default
        // openpty termios has ICANON/ECHO/ISIG/OPOST on — that line-buffers
        // input, echoes typed bytes back into the output stream (corrupting
        // our history buffer), and queues multi-byte escape sequences until
        // Enter (breaking arrow-key/word-nav in Claude's input widget).
        // Claude resets termios to its own liking later; this only closes
        // the racy cooked-mode window at startup.
        //
        // Shells (raw_startup = false) must NOT get this: they keep the
        // default cooked termios as their baseline, so foreground commands
        // run with ISIG (Ctrl+C/Ctrl+Z) and OPOST (\n → \r\n) intact.
        if raw_startup {
            let mut tio = tcgetattr(&pty.slave).map_err(std::io::Error::other)?;
            cfmakeraw(&mut tio);
            tcsetattr(&pty.slave, SetArg::TCSANOW, &tio).map_err(std::io::Error::other)?;
        }

        // Set terminal size
        if cols > 0 && rows > 0 {
            let ws = libc::winsize {
                ws_row: rows,
                ws_col: cols,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            unsafe { libc::ioctl(master_fd, libc::TIOCSWINSZ as libc::c_ulong, &ws) };
        }

        let mut cmd = Command::new(bin);

        // Locale: launched from Finder/Dock the app inherits launchd's minimal
        // env with no LANG/LC_* set, so the PTY child falls back to the
        // C/POSIX locale and misdecodes multibyte UTF-8 on input — a pasted or
        // typed em dash / accent / box-drawing char turns into mojibake
        // ("—" → "‚Äî"). Output looks fine because the frontends always decode
        // UTF-8; only the child's own input handling breaks. Fill in a UTF-8
        // ctype only when the user has set no locale at all (a real shell's
        // locale is never overridden). Set before the env_vars loop so an
        // explicit repo-config locale still wins.
        if let Some(ctype) = default_lc_ctype(
            std::env::var_os("LC_ALL").as_deref(),
            std::env::var_os("LC_CTYPE").as_deref(),
            std::env::var_os("LANG").as_deref(),
        ) {
            cmd.env("LC_CTYPE", ctype);
        }

        let args = agent_command(&mut cmd, &session_id, bin, args, env_vars);

        // Keep Claude Code's native colors. Launched from Finder/Dock the
        // app inherits launchd's environment, which has no TERM/COLORTERM —
        // claude then degrades to a reduced palette and its prompt colors
        // look wrong in the GUI terminal (xterm.js supports truecolor).
        // Only fill in the blanks: a real terminal's values are never
        // overridden, so TUI-spawned sessions match the host terminal.
        if std::env::var_os("TERM").is_none_or(|t| t.is_empty() || t == "dumb") {
            cmd.env("TERM", "xterm-256color");
            if std::env::var_os("COLORTERM").is_none() {
                cmd.env("COLORTERM", "truecolor");
            }
        }

        if let Some(dir) = cwd {
            let p = PathBuf::from(dir);
            if p.is_dir() {
                cmd.current_dir(p);
            }
        }

        unsafe {
            cmd.pre_exec(move || {
                libc::setsid();
                libc::ioctl(slave_fd, libc::TIOCSCTTY as libc::c_ulong, 0);
                libc::dup2(slave_fd, 0);
                libc::dup2(slave_fd, 1);
                libc::dup2(slave_fd, 2);
                if slave_fd > 2 {
                    libc::close(slave_fd);
                }
                Ok(())
            });
        }

        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::process::Stdio::null());
        cmd.stderr(std::process::Stdio::null());

        tracing::info!("Daemon spawning: {} {:?} cwd={:?}", bin, args, cwd);
        let mut child = cmd.spawn()?;
        let pid = child.id();
        tracing::info!("Daemon PTY session {} spawned pid={}", session_id, pid);

        // Drop slave end in parent
        drop(pty.slave);

        let alive = Arc::new(AtomicBool::new(true));
        let (output_tx, _) = broadcast::channel(OUTPUT_CHANNEL_CAPACITY);
        let last_output_at: Arc<std::sync::Mutex<u64>> = Arc::new(std::sync::Mutex::new(0));

        // vt100 parser for screen content analysis
        let screen_rows = if rows > 0 { rows } else { STATUS_SCREEN_ROWS };
        let screen_cols = if cols > 0 { cols } else { STATUS_SCREEN_COLS };
        let screen: Arc<std::sync::Mutex<vt100::Parser>> = Arc::new(std::sync::Mutex::new(
            vt100::Parser::new(screen_rows, screen_cols, 0),
        ));

        let history: Arc<std::sync::Mutex<Vec<u8>>> = Arc::new(std::sync::Mutex::new(Vec::new()));

        // Output reader thread: master_fd → broadcast channel + screen mirror + history
        let tx = output_tx.clone();
        let alive2 = alive.clone();
        let sid = session_id.clone();
        let last_out2 = last_output_at.clone();
        let screen2 = screen.clone();
        let history2 = history.clone();
        let reader_handle = std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while alive2.load(Ordering::SeqCst) {
                let mut pfd = libc::pollfd {
                    fd: master_fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                let ret = unsafe { libc::poll(&mut pfd, 1, 200) };
                if ret <= 0 {
                    continue;
                }

                let n = unsafe { libc::read(master_fd, buf.as_mut_ptr() as *mut _, buf.len()) };
                if n < 0 {
                    let e = std::io::Error::last_os_error();
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                    ) {
                        continue;
                    }
                }
                if n <= 0 {
                    tracing::info!("PTY output EOF for session {}", sid);
                    break;
                }

                let data = buf[..n as usize].to_vec();

                // Track output timestamp
                if let Ok(mut ts) = last_out2.lock() {
                    *ts = SystemTime::now()
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs();
                }

                // Feed into vt100 screen mirror
                if let Ok(mut parser) = screen2.lock() {
                    parser.process(&data);
                }

                // Append to history buffer (capped).
                // Detect scrollback-clear (\x1b[3J) — if present, truncate
                // so reattach only replays post-clear content (handles /clear).
                // Normal display clears (\x1b[2J) are ignored to preserve history.
                if let Ok(mut h) = history2.lock() {
                    if let Some(clear_pos) = find_last_screen_clear(&data) {
                        h.clear();
                        h.extend_from_slice(&data[clear_pos..]);
                    } else {
                        h.extend_from_slice(&data);
                    }
                    if h.len() > MAX_HISTORY_BYTES {
                        let excess = h.len() - MAX_HISTORY_BYTES;
                        h.drain(..excess);
                    }
                }

                // Broadcast to live subscribers
                let _ = tx.send(data);
            }
        });

        // Waiter thread: monitors child exit
        let alive3 = alive.clone();
        let sid2 = session_id.clone();
        let exit_code: Arc<OnceLock<Option<i32>>> = Arc::new(OnceLock::new());
        let exit_code2 = exit_code.clone();
        let waiter_handle = std::thread::spawn(move || {
            match child.wait() {
                Ok(status) => {
                    tracing::info!("Session {} exited: {}", sid2, status);
                    let _ = exit_code2.set(status.code());
                }
                Err(e) => {
                    tracing::error!("Session {} wait error: {}", sid2, e);
                }
            }
            alive3.store(false, Ordering::SeqCst);
        });

        // Writer thread: input is written in order, off the daemon's tasks.
        let master_owned = Arc::new(pty.master);
        let (input, input_rx) = mpsc::sync_channel::<Vec<u8>>(INPUT_QUEUE);
        let writer_fd = master_owned.clone();
        let alive4 = alive.clone();
        let sid3 = session_id.clone();
        let writer_handle = std::thread::spawn(move || {
            // Ends when the session, which holds the sender, is dropped.
            while let Ok(data) = input_rx.recv() {
                if let Err(e) = write_nonblocking(writer_fd.as_raw_fd(), &data, &alive4) {
                    tracing::warn!("input for {}: write error: {}", sid3, e);
                }
            }
        });

        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        Ok(Self {
            session_id,
            name,
            pid,
            created_at: now,
            cwd: cwd.unwrap_or("").to_string(),
            master_fd,
            _master_owned: master_owned,
            alive,
            input,
            exit_code,
            output_tx,
            last_output_at,
            screen,
            history,
            _reader_handle: reader_handle,
            _waiter_handle: waiter_handle,
            _writer_handle: writer_handle,
        })
    }

    /// Queue input bytes for the PTY. Never blocks: a session whose queue is
    /// full (its child stopped reading) refuses the write.
    pub fn write_input(&self, data: &[u8]) -> std::io::Result<()> {
        if !self.is_alive() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "session dead",
            ));
        }
        self.input.try_send(data.to_vec()).map_err(|e| match e {
            TrySendError::Full(_) => std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "input queue full: the session is not reading",
            ),
            TrySendError::Disconnected(_) => std::io::ErrorKind::BrokenPipe.into(),
        })
    }

    /// The child's exit code, readable after the session is gone: `None`
    /// while it runs, `Some(None)` when a signal ended it.
    pub fn exit_code(&self) -> Arc<OnceLock<Option<i32>>> {
        self.exit_code.clone()
    }

    /// Resize the PTY.
    ///
    /// Resets the screen mirror so that subsequent snapshots reflect
    /// the new size. The child process receives SIGWINCH and re-renders.
    pub fn resize(&self, cols: u16, rows: u16) {
        let ws = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        unsafe { libc::ioctl(self.master_fd, libc::TIOCSWINSZ as libc::c_ulong, &ws) };
        // Send SIGWINCH to the child process group
        unsafe { libc::kill(-(self.pid as i32), libc::SIGWINCH) };
        // Reset screen mirror — old content was rendered at a different size.
        if let Ok(mut parser) = self.screen.lock() {
            parser.set_size(rows, cols);
        }
    }

    /// Return the full raw output history for replay on attach.
    ///
    /// This is more faithful than `screen_snapshot()` because it replays the
    /// actual PTY byte stream, letting the terminal reconstruct the exact state
    /// including any internal alternate-screen content.
    pub fn output_history(&self) -> Vec<u8> {
        self.history
            .lock()
            .ok()
            .map(|h| h.clone())
            .unwrap_or_default()
    }

    /// The screen mirror's size, `(rows, cols)`: the PTY's.
    pub fn screen_size(&self) -> (u16, u16) {
        self.screen
            .lock()
            .map(|p| p.screen().size())
            .unwrap_or((STATUS_SCREEN_ROWS, STATUS_SCREEN_COLS))
    }

    /// Detect session status by analyzing the vt100 screen content.
    ///
    /// Reads the bottom lines of the terminal screen and pattern-matches
    /// against known Claude Code UI elements to determine the real state.
    ///
    /// With `waiting`, also what the screen says still runs in the background,
    /// and whether the input box itself is on screen (`SessionInfo::at_prompt`).
    pub fn status(&self) -> (&'static str, Background, bool) {
        if !self.is_alive() {
            return ("idle", Background::default(), false);
        }

        // Check if we've ever received output
        let last = self.last_output_at.lock().map(|ts| *ts).unwrap_or(0);
        if last == 0 {
            return ("starting", Background::default(), false);
        }

        // Enough rows to hold the spinner above the input box, a tall status
        // line and a team's panel under it.
        let bottom_text = self.read_bottom_lines(SCREEN_ROWS_READ);

        // Pattern-match against Claude Code UI states
        let status = detect_claude_status(&bottom_text, last);
        let background = if status == "waiting" {
            background_on_screen(&bottom_text)
        } else {
            Background::default()
        };
        let at_prompt = status == "waiting" && at_input_box(&screen_rows(&bottom_text));
        (status, background, at_prompt)
    }

    /// The visible screen as text, one entry per row, each with its trailing
    /// blanks trimmed (the remote page shows it as-is).
    pub fn screen_lines(&self) -> Vec<String> {
        match self.screen.lock() {
            Ok(p) => p
                .screen()
                .contents()
                .split('\n')
                .map(|l| l.trim_end().to_string())
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    /// The visible screen with its colours, for a remote terminal to redraw.
    pub fn screen_view(&self) -> super::protocol::ScreenView {
        use base64::Engine as _;
        match self.screen.lock() {
            Ok(p) => {
                let screen = p.screen();
                let (rows, cols) = screen.size();
                let text: Vec<String> = screen.rows(0, cols).collect();
                super::protocol::ScreenView {
                    draft: crate::application::conversation_input::input_draft(
                        &text,
                        screen.cursor_position(),
                    ),
                    ansi: base64::engine::general_purpose::STANDARD
                        .encode(screen.contents_formatted()),
                    cols,
                    rows,
                    cursor: screen.cursor_position(),
                    cursor_hidden: screen.hide_cursor(),
                    mouse: mouse_encoding(screen).into(),
                }
            }
            Err(_) => Default::default(),
        }
    }

    /// Read the bottom N lines of the vt100 screen as plain text.
    fn read_bottom_lines(&self, n: u16) -> String {
        let parser = match self.screen.lock() {
            Ok(p) => p,
            Err(_) => return String::new(),
        };
        let screen = parser.screen();
        let (rows, cols) = screen.size();
        let mut all = Vec::with_capacity(rows as usize);
        for row in 0..rows {
            let mut text = String::new();
            for col in 0..cols {
                if let Some(cell) = screen.cell(row, col) {
                    let contents = cell.contents();
                    if contents.is_empty() {
                        text.push(' ');
                    } else {
                        text.push_str(&contents);
                    }
                }
            }
            all.push(text);
        }
        bottom_rows(&all, n as usize)
    }

    /// Subscribe to output (each subscriber gets its own bounded receiver).
    pub fn subscribe(&self) -> broadcast::Receiver<Vec<u8>> {
        self.output_tx.subscribe()
    }

    /// Number of active subscribers (attached clients).
    pub fn subscriber_count(&self) -> usize {
        self.output_tx.receiver_count()
    }

    /// Is the child process still alive?
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Gracefully stop the child process.
    ///
    /// Strategy: /exit → SIGTERM → SIGKILL
    /// 1. Send "/exit" + CR (Enter) to the PTY — the built-in quit command of
    ///    both claude and omp. CR, not LF: omp reads LF as Ctrl+J, "insert
    ///    newline", and would never submit it.
    /// 2. After 3s, SIGTERM to process group if still alive
    /// 3. After 3 more seconds, SIGKILL if still alive
    pub fn kill(&self) {
        if self.is_alive() {
            // Step 1: Send /exit command to the PTY, after any queued input
            let _ = self.input.try_send(b"/exit\r".to_vec());

            let pid = self.pid;
            let alive = self.alive.clone();
            std::thread::spawn(move || {
                // Step 2: After 3s, SIGTERM to process group
                std::thread::sleep(std::time::Duration::from_secs(3));
                if alive.load(Ordering::SeqCst) {
                    unsafe { libc::kill(-(pid as i32), libc::SIGTERM) };
                }

                // Step 3: After 3 more seconds, SIGKILL
                std::thread::sleep(std::time::Duration::from_secs(3));
                if alive.load(Ordering::SeqCst) {
                    unsafe { libc::kill(-(pid as i32), libc::SIGKILL) };
                }
            });
        }
    }
}

/// Write all of `data` to a non-blocking fd, waiting for room while `alive`.
/// A short write would drop the tail: a paste's end marker and its CR.
fn write_nonblocking(fd: i32, data: &[u8], alive: &AtomicBool) -> std::io::Result<()> {
    let mut rest = data;
    while !rest.is_empty() {
        if !alive.load(Ordering::SeqCst) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "session dead",
            ));
        }
        let n = unsafe { libc::write(fd, rest.as_ptr() as *const _, rest.len()) };
        if n < 0 {
            let e = std::io::Error::last_os_error();
            match e.kind() {
                std::io::ErrorKind::Interrupted => continue,
                std::io::ErrorKind::WouldBlock => {
                    let mut pfd = libc::pollfd {
                        fd,
                        events: libc::POLLOUT,
                        revents: 0,
                    };
                    unsafe { libc::poll(&mut pfd, 1, 200) };
                    continue;
                }
                _ => return Err(e),
            }
        }
        if n == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        rest = &rest[n as usize..];
    }
    Ok(())
}

impl Drop for PtySession {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        // The master closes once the writer thread, which sees `alive`, lets go.
    }
}

/// Find the last scrollback-clear escape sequence in a byte slice.
///
/// Only detects `\x1b[3J` (ED 3 — erase scrollback buffer), which is the
/// explicit "wipe all history" signal used by commands like `/clear`.
///
/// `\x1b[2J` (ED 2 — erase visible display) is intentionally ignored because
/// TUI apps like Claude Code emit it routinely during normal rendering. Treating
/// it as a history-clear caused the entire replay buffer to be wiped on every
/// redraw, making re-attach show only the last screenful of output.
fn find_last_screen_clear(data: &[u8]) -> Option<usize> {
    if data.len() < 4 {
        return None;
    }
    (0..=data.len() - 4).rev().find(|&i| {
        data[i] == 0x1b && data[i + 1] == b'[' && data[i + 2] == b'3' && data[i + 3] == b'J'
    })
}

/// The last `n` rows down to the last one with text: a dialog drawn above a
/// blank bottom (Claude Code's folder-trust question) is still the bottom.
fn bottom_rows(rows: &[String], n: usize) -> String {
    let end = rows
        .iter()
        .rposition(|r| !r.trim().is_empty())
        .map_or(0, |i| i + 1);
    let mut text = String::new();
    for row in &rows[end.saturating_sub(n)..end] {
        text.push_str(row);
        text.push('\n');
    }
    text
}

/// Rows of the screen's bottom the status detector reads.
const SCREEN_ROWS_READ: u16 = 48;

/// What Claude Code says still runs while it waits at its prompt, from the
/// rows under its input box: the footer's `2 shells` / `1 background task`,
/// and each teammate row of the team panel showing a timer (`58s · ↓ 1.2k`)
/// rather than `idle`.
fn background_on_screen(screen_text: &str) -> Background {
    let lines: Vec<&str> = screen_text.lines().map(str::trim).collect();
    let is_rule = |l: &str| l.chars().count() >= 10 && l.chars().all(|c| c == '─' || c == '━');
    let Some(prompt) = lines.iter().rposition(|l| l.starts_with('❯')) else {
        return Background::default();
    };
    let Some(below) = lines[prompt + 1..].iter().position(|l| is_rule(l)) else {
        return Background::default();
    };
    let mut bg = Background::default();
    for line in &lines[prompt + 2 + below..] {
        for part in line.split(['·', '│']) {
            let mut words = part.split_whitespace();
            let (Some(n), Some(noun)) = (words.next(), words.next()) else {
                continue;
            };
            let Ok(n) = n.parse::<u32>() else { continue };
            let rest: Vec<&str> = words.collect();
            match (noun, rest.as_slice()) {
                ("shell" | "shells", []) => bg.shells += n,
                ("background", ["task" | "tasks"])
                | ("local", ["agent" | "agents"])
                | ("monitor" | "monitors", []) => bg.tasks += n,
                _ => {}
            }
        }
        if is_working_teammate(line) {
            bg.teammates += 1;
        }
    }
    bg
}

/// A row of Claude Code's team panel (`◯ name  task  58s · ↓ 1.2k`) whose
/// teammate is at work: it shows a timer, where an idle one says `idle`.
/// The lead's own row is `⏺ main`.
fn is_working_teammate(line: &str) -> bool {
    let mut chars = line.chars();
    if !matches!(chars.next(), Some('◯' | '◉' | '○' | '●' | '◎')) || chars.next() != Some(' ')
    {
        return false;
    }
    let words: Vec<&str> = line.split_whitespace().collect();
    let timer = |w: &&str| {
        let digits = w.trim_end_matches(['s', 'm', 'h']);
        digits.len() < w.len() && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
    };
    words.len() >= 3
        && words.last() != Some(&"idle")
        && (line.contains('↓') || words.iter().any(timer))
}

/// Analyze screen text to detect Claude Code's current state.
///
/// Claude Code renders specific UI elements at different states:
/// - Input prompt: `>`, `❯`, cursor at empty line after prompt
/// - Tool approval: `Yes`, `No`, `Allow`, permission-related text, `(Y/n)`, `(y/N)`
/// - Thinking: `Thinking…`, spinner characters, `...`
/// - Working: active tool output, file operations, code generation
fn detect_claude_status(screen_text: &str, last_output_at: u64) -> &'static str {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let elapsed = now.saturating_sub(last_output_at);

    let lines = screen_rows(screen_text);

    // A dialog first: Hermes keeps its input box on screen under one.
    if asks_a_question(screen_text, &lines) {
        return "prompting";
    }
    if at_input_box(&lines) {
        return "waiting";
    }

    // Check the last few non-empty lines for patterns
    let last_lines: Vec<&str> = lines.iter().rev().take(5).copied().collect();
    let bottom = last_lines.join(" ").to_lowercase();

    // ── Tool approval / permission prompts ──────────────────────
    // Claude Code shows approval prompts with Yes/No options
    if has_approval_prompt(&bottom, &last_lines) {
        return "prompting";
    }

    // ── User input prompt ───────────────────────────────────────
    // Claude Code shows a prompt when waiting for user input
    if has_input_prompt(&bottom, &last_lines) {
        return "waiting";
    }

    // ── Thinking indicator ──────────────────────────────────────
    if has_thinking_indicator(&bottom, &last_lines) {
        return "thinking";
    }

    // ── Timing-based fallback ───────────────────────────────────
    // If screen parsing doesn't match a clear pattern, use timing
    if elapsed <= 2 {
        "running"
    } else if elapsed <= 8 {
        "thinking"
    } else {
        // Long silence + no prompt detected → assume waiting for user input.
        // Only hooks (SessionEnd) or manual drop should set idle.
        "waiting"
    }
}

/// Every agent's marker for the highlighted option of a dialog.
const CHOICE_MARKERS: [char; 3] = ['❯', '→', '›'];

/// A dialog is on screen (`remote::screen_prompt`, the shape the
/// Conversation view's question card reads) and no turn is running above it.
/// No hook reports an agent's own question, and a silent screen would
/// otherwise read as "waiting" — which the prompt queue delivers into.
fn asks_a_question(screen_text: &str, lines: &[&str]) -> bool {
    if lines.iter().any(|l| is_working_line(l)) {
        return false;
    }
    let rows: Vec<String> = screen_text.lines().map(str::to_string).collect();
    let shape = crate::application::remote::DialogShape {
        listed: true,
        ..crate::application::remote::DialogShape::of(&CHOICE_MARKERS)
    };
    crate::application::remote::screen_prompt(&rows, &shape).is_some()
}

/// The screen's rows as the detectors read them: trimmed, blank ones dropped.
fn screen_rows(screen_text: &str) -> Vec<&str> {
    screen_text
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect()
}

/// An agent's input box — a rule, then the `❯` line — with no turn running:
/// at its prompt, whatever its status line redraws (a redraw is output, which
/// would otherwise read as work; OMP's clock ticks every second). The rule may
/// carry a label: OMP's counters, Hermes's session title.
fn at_input_box(lines: &[&str]) -> bool {
    let is_rule = |l: &str| {
        let rule = |c: char| c == '─' || c == '━';
        l.chars().count() >= 10 && l.chars().take(2).all(rule) && l.ends_with(rule)
    };
    let Some(i) = (1..lines.len())
        .rev()
        .find(|&i| lines[i].starts_with('❯') && is_rule(lines[i - 1]))
    else {
        return false;
    };
    !lines[..i].iter().any(|l| is_working_line(l)) && !lines[i - 1..].iter().any(|l| spins(l))
}

/// A braille spinner frame standing as a word: OMP's footer (`⠙ 0s · …`) and
/// Hermes's box rule (`── ⠏ Working… ──`) while a turn runs. Hermes's box
/// during a turn is `☤ ❯ …`, so the box found above it is an echoed prompt.
fn spins(line: &str) -> bool {
    line.split_whitespace().any(|w| {
        let mut c = w.chars();
        matches!((c.next(), c.next()), (Some(g), None) if ('\u{2801}'..='\u{28FF}').contains(&g))
    })
}

/// Claude Code's spinner line while a turn runs: `✳ Processing… (57s · ↓ 2.8k
/// tokens)` — a glyph, one word ending in `…`, then nothing or a parenthesis.
/// Older versions end it with "esc to interrupt"; a finished turn reads
/// `✻ Sautéed for 54s`, and the agent's own text starts with `●`.
fn is_working_line(line: &str) -> bool {
    if line.to_lowercase().contains("esc to interrupt") {
        return true;
    }
    let mut words = line.split_whitespace();
    let (Some(glyph), Some(verb)) = (words.next(), words.next()) else {
        return false;
    };
    let mut g = glyph.chars();
    let is_spinner = matches!((g.next(), g.next()), (Some(c), None)
        if !c.is_alphanumeric() && !"●⎿❯>│─━".contains(c));
    is_spinner && verb.ends_with('…') && words.next().is_none_or(|next| next.starts_with('('))
}

/// Check if the screen shows a tool/action approval prompt.
fn has_approval_prompt(bottom: &str, last_lines: &[&str]) -> bool {
    // Common approval patterns in Claude Code
    let approval_patterns = [
        "(y/n)",
        "(y)",
        "(n)",
        "yes/no",
        "allow",
        "approve",
        "permit",
        "deny",
        "reject",
        "do you want",
        "would you like",
        "press y",
        "press enter to",
        "enter to confirm",
        "do you trust",
        "trust this folder",
        // Claude Code specific tool approval UI
        "run this",
        "execute",
        "write to",
        "create file",
        "delete file",
        "modify",
        "allow once",
        "allow always",
    ];

    for pattern in &approval_patterns {
        if bottom.contains(pattern) {
            return true;
        }
    }

    // Check for highlighted Yes/No buttons (common in Claude Code TUI)
    for line in last_lines {
        let lower = line.to_lowercase();
        // Pattern: "Yes" and "No" on the same line or adjacent lines
        if (lower.contains("yes") && lower.contains("no"))
            || lower.contains("[yes]")
            || lower.contains("[no]")
        {
            return true;
        }
    }

    false
}

/// Check if the screen shows a user input prompt.
fn has_input_prompt(bottom: &str, last_lines: &[&str]) -> bool {
    // Check the very last non-empty line for standalone prompt characters.
    // Only match when the line IS the prompt (short, just the marker),
    // not when ">" appears at the end of arbitrary output.
    if let Some(last) = last_lines.first() {
        let trimmed = last.trim();
        if trimmed == ">" || trimmed == "❯" || trimmed == "$" || trimmed == "%" || trimmed == ">>>"
        {
            return true;
        }
    }

    // "what would you like" / "how can i help" patterns (Claude greeting)
    let prompt_phrases = [
        "what would you like",
        "how can i help",
        "enter a prompt",
        "type a message",
        "your message",
    ];
    for phrase in &prompt_phrases {
        if bottom.contains(phrase) {
            return true;
        }
    }

    false
}

/// Check if the screen shows a thinking/processing indicator.
fn has_thinking_indicator(bottom: &str, _last_lines: &[&str]) -> bool {
    let thinking_patterns = [
        "thinking",
        "generating",
        "processing",
        "loading",
        "analyzing",
        "searching",
        "reading",
        "writing",
        "⠋",
        "⠙",
        "⠹",
        "⠸",
        "⠼",
        "⠴",
        "⠦",
        "⠧",
        "⠇",
        "⠏", // braille spinner
        "◐",
        "◓",
        "◑",
        "◒", // circle spinner
        "⣾",
        "⣽",
        "⣻",
        "⢿",
        "⡿",
        "⣟",
        "⣯",
        "⣷", // dots spinner
    ];

    for pattern in &thinking_patterns {
        if bottom.contains(pattern) {
            return true;
        }
    }

    false
}

/// What every agent process clash starts gets, in the daemon's PTY or in a
/// CLI's own terminal (`clash insights run`, `clash team start`): the
/// inherited environment scrubbed of what belongs to one launch, the
/// launch's env on top, and the status hooks. Returns the argv given to `cmd`.
pub fn agent_command(
    cmd: &mut Command,
    session_id: &str,
    bin: &str,
    args: &[String],
    env_vars: &HashMap<String, String>,
) -> Vec<String> {
    // How a session reaches `clash keeper …` (docs/keepers.md → Sessions
    // and keepers). A keeper id is only ever the launch's own (`with_keeper`
    // puts it in env_vars): one inherited from clash's own environment
    // would mark every session as that keeper.
    cmd.env_remove("CLASH_KEEPER_ID");
    if crate::application::keeper_bus::session_env_applies(session_id) {
        cmd.env("CLASH_SESSION_ID", session_id);
    } else {
        cmd.env_remove("CLASH_SESSION_ID");
    }
    if let Some(bin) = crate::infrastructure::keepers::cli_bin() {
        cmd.env("CLASH_BIN", bin);
    }
    // Inherit parent environment (includes Vertex, Bedrock, and other cloud provider vars).
    // Additional env vars from repo config override on top.
    for (key, val) in env_vars {
        cmd.env(key, val);
    }
    // Register clash's status hooks for this child. Claude Code does not
    // read `~/.claude/settings.local.json`, where clash used to merge the
    // registration, so the path is passed explicitly instead — see
    // `infrastructure::hooks`. Done here because every agent spawn passes
    // through, so no future call site can forget it.
    let args = with_hook_settings(bin, args).into_owned();
    cmd.args(&args);
    args
}

/// Pure. The agent CLI `bin` is, by its basename: hooks are for the agent
/// binaries themselves — a shell session (`shellterm-*`) has no use for them
/// and would reject the flags.
fn hooked_agent(bin: &str) -> Option<crate::domain::entities::AgentKind> {
    let name = std::path::Path::new(bin).file_name()?.to_str()?;
    crate::application::harness::ALL
        .into_iter()
        .find(|k| crate::application::harness::of(*k).runs_command(name))
}

/// `args` plus the agent's hook registration when that applies
/// (`Harness::with_status_hook`).
///
/// The existence check is the fail-safe half: claude refuses to start at all
/// on a `--settings` path it cannot read ("Settings file not found"), so a
/// missing hooks file must cost the status hooks, never the session.
fn with_hook_settings<'a>(bin: &str, args: &'a [String]) -> std::borrow::Cow<'a, [String]> {
    let Some(kind) = hooked_agent(bin) else {
        return std::borrow::Cow::Borrowed(args);
    };
    let Some(path) = crate::infrastructure::harness::of(kind)
        .status_hook()
        .filter(|p| p.is_file())
    else {
        return std::borrow::Cow::Borrowed(args);
    };
    match crate::application::harness::of(kind).with_status_hook(args, &path.to_string_lossy()) {
        Some(out) => std::borrow::Cow::Owned(out),
        None => std::borrow::Cow::Borrowed(args),
    }
}

/// The UTF-8 ctype to set for a PTY child, or `None` when a locale is already
/// configured (never override the user's). Kept pure — no `std::env` reads — so
/// it's unit-tested directly; the caller passes the live env values.
fn default_lc_ctype(
    lc_all: Option<&std::ffi::OsStr>,
    lc_ctype: Option<&std::ffi::OsStr>,
    lang: Option<&std::ffi::OsStr>,
) -> Option<&'static str> {
    if lc_all.is_none() && lc_ctype.is_none() && lang.is_none() {
        // macOS accepts the short "UTF-8"; Linux needs a named UTF-8 locale.
        Some(if cfg!(target_os = "macos") {
            "UTF-8"
        } else {
            "C.UTF-8"
        })
    } else {
        None
    }
}

/// `ScreenView::mouse`: the encoding the app on `screen` wants mouse
/// reports in, empty when it reads no mouse.
fn mouse_encoding(screen: &vt100::Screen) -> &'static str {
    if screen.mouse_protocol_mode() == vt100::MouseProtocolMode::None {
        return "";
    }
    match screen.mouse_protocol_encoding() {
        vt100::MouseProtocolEncoding::Sgr => "sgr",
        vt100::MouseProtocolEncoding::Utf8 => "utf8",
        vt100::MouseProtocolEncoding::Default => "x10",
    }
}

#[cfg(test)]
mod tests {
    /// A screen says how its app reads the mouse, so a device scrolls it
    /// with the wheel: Claude Code's full-screen renderer asks for SGR.
    #[test]
    fn a_screen_names_the_mouse_encoding_its_app_asked_for() {
        let mut p = vt100::Parser::new(10, 40, 0);
        assert_eq!(super::mouse_encoding(p.screen()), "");
        p.process(b"\x1b[?1049h\x1b[?1000h\x1b[?1002h\x1b[?1006h");
        assert_eq!(super::mouse_encoding(p.screen()), "sgr");
        p.process(b"\x1b[?1006l");
        assert_eq!(super::mouse_encoding(p.screen()), "x10");
        p.process(b"\x1b[?1000l\x1b[?1002l");
        assert_eq!(super::mouse_encoding(p.screen()), "");
    }

    /// A CLI spawn gets the daemon's scrub: one launch's ids never leak into
    /// the next.
    #[test]
    fn an_agent_command_scrubs_what_belongs_to_one_launch() {
        use std::ffi::OsStr;
        let env = |cmd: &Command, key: &str| {
            cmd.get_envs()
                .find(|(k, _)| *k == OsStr::new(key))
                .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
        };
        let mut cmd = Command::new("claude");
        let args = agent_command(&mut cmd, "sid-1", "claude", &[], &HashMap::new());
        assert_eq!(env(&cmd, "CLASH_KEEPER_ID"), Some(None));
        assert_eq!(env(&cmd, "CLASH_SESSION_ID"), Some(Some("sid-1".into())));
        assert_eq!(
            args.iter().any(|a| a == "--settings"),
            crate::infrastructure::hooks::hook_settings_path().is_file()
        );
    }

    /// The flag is the agent binaries' alone: a shell session would reject it.
    #[test]
    fn hook_flags_are_for_the_agent_binaries_only() {
        use crate::domain::entities::AgentKind;
        assert_eq!(hooked_agent("claude"), Some(AgentKind::Claude));
        assert_eq!(
            hooked_agent("/Users/me/.local/bin/claude"),
            Some(AgentKind::Claude)
        );
        assert_eq!(hooked_agent("/Users/me/.bun/bin/omp"), Some(AgentKind::Omp));
        assert_eq!(hooked_agent("/bin/zsh"), None);
        assert_eq!(hooked_agent("/opt/homebrew/bin/fish"), None);
        // A wrapper that merely mentions claude is not the binary.
        assert_eq!(hooked_agent("/usr/local/bin/claude-wrapper"), None);
    }

    /// omp's extension flag goes first, so a positional prompt stays last.
    #[test]
    fn omp_extension_is_prepended_when_installed() {
        let args = vec![
            "--resume".to_string(),
            "/s/x.jsonl".to_string(),
            "hi".to_string(),
        ];
        let out = with_hook_settings("omp", &args);
        let installed = crate::infrastructure::hooks::omp_extension_path().is_file();
        assert_eq!(out.first().map(String::as_str) == Some("-e"), installed);
        assert_eq!(out.last().map(String::as_str), Some("hi"));
    }

    /// claude refuses to start on a `--settings` path it cannot read, so a
    /// missing hooks file must cost the hooks and not the session.
    #[test]
    fn a_missing_hooks_file_is_not_passed() {
        let args = vec!["--session-id".to_string(), "abc".to_string()];
        let out = with_hook_settings("/bin/zsh", &args);
        assert_eq!(out.as_ref(), args.as_slice());

        // Whatever the real data dir holds, the flag is present only when
        // the file it names is on disk.
        let out = with_hook_settings("claude", &args);
        let injected = out.iter().any(|a| a == "--settings");
        assert_eq!(
            injected,
            crate::infrastructure::hooks::hook_settings_path().is_file()
        );
        if injected {
            let path = out.last().unwrap();
            assert!(std::path::Path::new(path).is_file());
        }
    }

    use super::*;

    /// Closing a session's master must hang up its child, even while other
    /// sessions are running: a master inherited by a later child kept the
    /// PTY open, so agents survived clash quitting or crashing.
    #[test]
    fn a_session_child_dies_when_its_master_closes_despite_later_sessions() {
        let spawn = |id: &str| {
            PtySession::spawn(
                id.to_string(),
                None,
                "/bin/sleep",
                &["30".to_string()],
                None,
                80,
                24,
                &HashMap::new(),
                false,
            )
            .expect("spawn sleep")
        };
        let first = spawn("cloexec-a");
        let second = spawn("cloexec-b");
        let pid = first.pid as i32;
        drop(first);
        let alive = || unsafe { libc::kill(pid, 0) } == 0;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while alive() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(!alive(), "the first child outlived its master");
        drop(second);
    }

    /// Input to a child that stops reading is queued, never written on the
    /// caller's thread: a blocking write there held the daemon's session lock.
    #[test]
    fn input_to_a_session_that_does_not_read_never_blocks() {
        let s = PtySession::spawn(
            "no-reader".to_string(),
            None,
            "/bin/sleep",
            &["30".to_string()],
            None,
            80,
            24,
            &HashMap::new(),
            false,
        )
        .expect("spawn sleep");
        let chunk = vec![b'x'; 4096];
        let started = std::time::Instant::now();
        let refused = (0..INPUT_QUEUE * 2)
            .map(|_| s.write_input(&chunk))
            .find_map(Result::err);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(
            refused.map(|e| e.kind()),
            Some(std::io::ErrorKind::WouldBlock)
        );
    }

    #[test]
    fn a_session_keeps_its_child_exit_code() {
        let s = PtySession::spawn(
            "exit-code".to_string(),
            None,
            "/bin/sh",
            &["-c".to_string(), "exit 3".to_string()],
            None,
            80,
            24,
            &HashMap::new(),
            false,
        )
        .expect("spawn sh");
        let code = s.exit_code();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while s.is_alive() {
            assert!(std::time::Instant::now() < deadline, "sh never exited");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        drop(s);
        assert_eq!(code.get(), Some(&Some(3)));
    }

    /// The screen a remote terminal is sent holds the visible rows only; what
    /// scrolled off it is still in the output history, and comes back as the
    /// scrollback the phone shows above the screen.
    #[test]
    fn output_scrolled_off_the_screen_comes_back_as_scrollback() {
        let s = PtySession::spawn(
            "scrollback".to_string(),
            None,
            "/bin/sh",
            &[
                "-c".to_string(),
                "i=1; while [ $i -le 100 ]; do echo line $i; i=$((i+1)); done; sleep 30"
                    .to_string(),
            ],
            None,
            40,
            10,
            &HashMap::new(),
            false,
        )
        .expect("spawn sh");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !s.screen_lines().iter().any(|l| l == "line 100") {
            assert!(std::time::Instant::now() < deadline, "no output");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!s.screen_lines().iter().any(|l| l == "line 1"));
        let (rows, cols) = s.screen_size();
        assert_eq!((rows, cols), (10, 40));
        let sb = super::super::history::scrollback(&s.output_history(), rows, cols, usize::MAX);
        let mut p = vt100::Parser::new(sb.rows as u16, cols, 0);
        p.process(&sb.ansi);
        let text = p.screen().contents();
        let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
        assert_eq!(lines.first(), Some(&"line 1"));
        assert!(lines.contains(&"line 90"));
    }

    #[test]
    fn locale_default_only_when_no_locale_set() {
        use std::ffi::OsStr;
        // Nothing set → fill in a UTF-8 ctype.
        assert!(default_lc_ctype(None, None, None).is_some());
        // Any locale already set → leave it alone.
        assert!(default_lc_ctype(None, None, Some(OsStr::new("en_US.UTF-8"))).is_none());
        assert!(default_lc_ctype(None, Some(OsStr::new("UTF-8")), None).is_none());
        assert!(default_lc_ctype(Some(OsStr::new("C")), None, None).is_none());
    }

    #[test]
    fn claude_at_its_prompt_reads_waiting_while_its_status_line_redraws() {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let rule = "─".repeat(60);
        let idle = format!(
            "  Left for a person: execute the plan and modify the comment.\n\n✻ Sautéed for 54s · done 5:42 PM\n                136995 tokens\n{rule}\n❯ Check the plan result on PR 9807\n{rule}\n  ◆ Sonnet 5.5 │ $0.57 session · $288.59 today │ 8m left\n  ~/w/k8s │ ⎇ master\n  8 requests │ ↑ in 106.7k\n  ⏵⏵ auto mode on (shift+tab to cycle)\n"
        );
        // Output a second ago (the status line) and words like "execute".
        assert_eq!(detect_claude_status(&idle, now), "waiting");
        let working = idle.replace(
            "✻ Sautéed for 54s · done 5:42 PM",
            "✻ Sautéing… (12s · ↓ 1.2k tokens · esc to interrupt)",
        );
        assert_eq!(detect_claude_status(&working, now), "running");
        // Newer Claude Code names no key on its spinner line.
        for line in ["✳ Processing… (57s · ↓ 2.8k tokens)", "✳ Processing…"] {
            let working = idle.replace("✻ Sautéed for 54s · done 5:42 PM", line);
            assert_ne!(detect_claude_status(&working, now), "waiting", "{line}");
        }
        // Neither the agent's own words nor a tip are a spinner.
        for line in ["● Let me check… (again)", "⎿ Running…"] {
            let idle = idle.replace("✻ Sautéed for 54s · done 5:42 PM", line);
            assert_eq!(detect_claude_status(&idle, now), "waiting", "{line}");
        }
        let dialog = format!(
            "{rule}\n Bash command\n   rm -rf build\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n"
        );
        assert_eq!(detect_claude_status(&dialog, now), "prompting");
    }

    /// OMP and Hermes, from screens they drew at 120 columns.
    #[test]
    fn omp_and_hermes_at_their_prompt_read_waiting_and_working_does_not() {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let full = "─".repeat(120);
        let omp_rule = format!("{} ◫ 3.1%/1M ⟲ · ◫ 1M · ⏱ 14:18:31 ─", "─".repeat(86));
        let omp_idle =
            format!("  ok\n{omp_rule}\n❯\n{full}\n π · 🖥 host · ◉ GLM 5.3 · 🗑 work/k8s\n");
        // The clock redrew a second ago.
        assert_eq!(detect_claude_status(&omp_idle, now), "waiting");
        assert!(at_input_box(&screen_rows(&omp_idle)));
        let omp_working = format!(
            " Reply with just the word ok.\n  ⎋ Working…\n{omp_rule}\n❯\n{full}\n ⠙ 0s · 🖥 host · ◉ GLM 5.3\n"
        );
        assert_ne!(detect_claude_status(&omp_working, now), "waiting");
        let footer_only = omp_idle.replace(" π · 🖥", " ⠙ 0s · 🖥");
        assert!(!at_input_box(&screen_rows(&footer_only)));

        let title = format!("{} clash:01a26fff ─", "─".repeat(75));
        let short = "─".repeat(40);
        let hermes_idle = format!(
            "{short}\n❯ Reply with just the word ok.\n{short}\n☤ Hermes\nok\n{short}\n{title}\n❯ Find and fix a failing test\n{full}\n ☤ opus · 18.2K/1M · ⏲ 1s\n"
        );
        assert_eq!(detect_claude_status(&hermes_idle, now), "waiting");
        // Mid-turn the box above is the echoed prompt, under the working rule.
        let hermes_working = format!(
            "{short}\n❯ Reply with just the word ok.\n{short}\n── ⠸ ಠ_ಠ reflecting... · 1s {} clash:01a26fff ─\n☤ ❯ type to redirect this turn · Tab queues it for after\n{full}\n ☤ opus · ⏱ 0s  enter interrupt · tab queue\n",
            "─".repeat(40)
        );
        assert!(!at_input_box(&screen_rows(&hermes_working)));
        assert_ne!(detect_claude_status(&hermes_working, now), "waiting");
    }

    /// An agent's own question fires no hook: its dialog must read as
    /// prompting from the screen alone, however long it has been silent.
    #[test]
    fn a_question_the_agent_asks_reads_prompting_not_waiting() {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let rule = "─".repeat(60);
        let asked = format!(
            "● I need one thing first.\n{rule}\n ☐ Round mode\n\nHow should this round run?\n\n❯ 1. Interactive\n     Section by section.\n  2. Autonomous\n     No further questions.\n  3. Type something.\n{rule}\n  4. Chat about this\n\nEnter to select · ↑/↓ to navigate · Esc to cancel\n"
        );
        assert_eq!(detect_claude_status(&asked, now - 60), "prompting");
        // Its last step reviews the answers under no question line.
        let review = format!(
            "{rule}\n  Ask  Colour ✔   Fruits ✔   Submit\n\n  Colour:  Blue\n\n  ❯ 1. Submit answers\n    2. Cancel\n\n  ↑/↓ to navigate · Esc to cancel\n"
        );
        assert_eq!(detect_claude_status(&review, now - 60), "prompting");
        // Hermes' clarify panel, its options wrapped short of their labels.
        let hermes = format!(
            "☤ Hermes\n╭─ Hermes Agent needs your input ─────────────╮\n│ 1 question                                  │\n│ ▸ Interactive or autonomous?                │\n│   ❯ 1. Interactive — we triage the findings │\n│       together (Recommended)                │\n│     2. Autonomous — I decide alone          │\n│     3. Other (type your answer)             │\n╰─────────────────────────────────────────────╯\n{rule} clash:01 ─\n❯ \n{rule}\n"
        );
        assert_eq!(detect_claude_status(&hermes, now - 60), "prompting");
        // A numbered list in a reply still being written is no dialog.
        let writing = "● Which do you prefer?\n  1. One\n  2. Two\n✳ Thinking… (3s)\n";
        assert_ne!(detect_claude_status(writing, now), "prompting");
    }

    /// Claude Code at its prompt, with `footer` under the input box and
    /// `panel` (a team's rows) under that.
    fn claude_screen(above: &str, footer: &str, panel: &str) -> String {
        let rule = "─".repeat(60);
        format!(
            "{above}\n{rule}\n❯\n{rule}\n  ◆ Opus 5.5 │ $1.36 session │ ctx ━━━───\n  ~/w/app │ ⎇ main\n  21 requests │ ↑ in 96.8k\n  {footer}\n{panel}"
        )
    }

    #[test]
    fn a_prompt_with_shells_or_tasks_still_running_says_so() {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let done = "✻ Sautéed for 31s · done 3:58 PM · 1 shell still running";
        let screen = claude_screen(
            done,
            "⏵⏵ auto mode on · PR #63 · 2 background tasks · ↓ to manage",
            "",
        );
        assert_eq!(detect_claude_status(&screen, now), "waiting");
        assert_eq!(
            background_on_screen(&screen),
            Background {
                shells: 0,
                tasks: 2,
                teammates: 0
            }
        );
        let screen = claude_screen(done, "⏵⏵ auto mode on · 2 shells · ↓ to manage", "");
        assert_eq!(background_on_screen(&screen).shells, 2);
        let screen = claude_screen(done, "⏵⏵ auto mode on · 1 shell · 1 monitor", "");
        assert_eq!(
            background_on_screen(&screen),
            Background {
                shells: 1,
                tasks: 1,
                teammates: 0
            }
        );
        // Nothing running, and numbers that count something else.
        let idle = claude_screen(
            "✻ Worked for 8s",
            "⏵⏵ auto mode on (shift+tab to cycle)",
            "",
        );
        assert!(background_on_screen(&idle).is_empty());
        // Words above the box are the conversation, not the footer.
        let said = claude_screen("● I left 2 shells running", "⏵⏵ auto mode on", "");
        assert!(background_on_screen(&said).is_empty());
    }

    #[test]
    fn a_lead_waiting_on_its_teammates_counts_the_ones_at_work() {
        let panel = "  ⏺ main\n  ◯ correctness  Correctness review PR 7     58s · ↓ 149.7k tokens\n  ◯ tests        Tests review PR 7                        idle\n  ◯ security     Security review PR 7        1m 3s · ↓ 82.6k tokens\n";
        let screen = claude_screen(
            "⏺ Waiting on correctness and security.",
            "⏵⏵ auto mode on · ↓ to manage",
            panel,
        );
        assert_eq!(
            background_on_screen(&screen),
            Background {
                shells: 0,
                tasks: 0,
                teammates: 2
            }
        );
    }

    /// A team's panel under the box must not push a working lead's spinner
    /// out of the rows read.
    #[test]
    fn a_working_lead_with_a_big_team_still_reads_as_working() {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut panel = String::from("  ⏺ main\n");
        for i in 0..8 {
            panel.push_str(&format!(
                "  ◯ mate{i}  Review pass 1                    idle\n"
            ));
        }
        let screen = claude_screen(
            "✽ Schlepping… (33s · ↓ 1.9k tokens)\n  ⎿  Tip: shift+tab to cycle\n            246309 tokens",
            "⏵⏵ auto mode on · ↓ to manage",
            &panel,
        );
        let rows: Vec<String> = screen.lines().map(str::to_string).collect();
        let read = bottom_rows(&rows, SCREEN_ROWS_READ as usize);
        assert_ne!(detect_claude_status(&read, now), "waiting");
    }

    #[test]
    fn test_detect_idle_prompt() {
        let screen = "Some output\n\n>\n";
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(detect_claude_status(screen, now - 10), "waiting");
    }

    #[test]
    fn test_detect_approval_prompt() {
        let screen = "Claude wants to write to file.rs\n  Yes    No\n";
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(detect_claude_status(screen, now - 10), "prompting");
    }

    #[test]
    fn test_detect_thinking() {
        let screen = "Thinking...\n⠋ Processing request\n";
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(detect_claude_status(screen, now), "thinking");
    }

    #[test]
    fn test_detect_running_recent_output() {
        let screen = "Building project...\nCompiling src/main.rs\n";
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(detect_claude_status(screen, now), "running");
    }

    /// Claude Code's folder-trust question sits above a blank bottom and fires
    /// no hook: it must still read as a question.
    #[test]
    fn a_trust_question_above_a_blank_bottom_is_prompting() {
        let mut rows: Vec<String> = [
            " Accessing workspace:",
            " Quick safety check: Is this a project you created or one you trust?",
            " Claude Code'll be able to read, edit, and run code here.",
            " ❯ No, exit",
            "   Yes, I trust this folder",
            " Enter to confirm · Esc to cancel",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        rows.extend(std::iter::repeat_n(" ".repeat(40), 20));
        let bottom = bottom_rows(&rows, 10);
        assert!(bottom.contains("Enter to confirm"), "{bottom}");
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(detect_claude_status(&bottom, now - 60), "prompting");
        assert_eq!(
            bottom_rows(&rows[6..], 10),
            "",
            "an empty screen has no bottom"
        );
    }

    #[test]
    fn test_detect_yn_prompt() {
        let screen = "Allow tool use? (y/n)\n";
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(detect_claude_status(screen, now - 10), "prompting");
    }

    #[test]
    fn test_find_last_screen_clear_ed2_ignored() {
        // \x1b[2J = Erase entire display — should NOT trigger history truncation
        // because TUI apps emit this routinely during normal rendering.
        let data = b"hello\x1b[2Jworld";
        assert_eq!(find_last_screen_clear(data), None);
    }

    #[test]
    fn test_find_last_screen_clear_ed3() {
        // \x1b[3J = Erase scrollback — the explicit "clear history" signal
        let data = b"old stuff\x1b[3Jnew stuff";
        assert_eq!(find_last_screen_clear(data), Some(9));
    }

    #[test]
    fn test_find_last_screen_clear_multiple_ed3() {
        // Multiple scrollback clears — returns the last one
        let data = b"a\x1b[3Jb\x1b[3Jc";
        assert_eq!(find_last_screen_clear(data), Some(6));
    }

    #[test]
    fn test_find_last_screen_clear_ed2_with_ed3() {
        // Mixed: ED2 (ignored) + ED3 (detected) — only ED3 triggers truncation
        let data = b"a\x1b[2Jb\x1b[3Jc";
        assert_eq!(find_last_screen_clear(data), Some(6));
    }

    #[test]
    fn test_find_last_screen_clear_none() {
        let data = b"no clear sequences here";
        assert_eq!(find_last_screen_clear(data), None);
    }

    #[test]
    fn test_find_last_screen_clear_too_short() {
        let data = b"\x1b[2";
        assert_eq!(find_last_screen_clear(data), None);
    }

    #[test]
    fn test_find_last_screen_clear_ed2_with_cursor_home_ignored() {
        // Common TUI pattern: cursor home + clear display — should NOT truncate
        let data = b"old\x1b[H\x1b[2Jnew";
        assert_eq!(find_last_screen_clear(data), None);
    }
}
