//! Daemon client — used by the TUI to communicate with the daemon.
//!
//! Connects to `~/.clash/daemon.sock`. Provides async methods for
//! session management. Splits incoming events into two channels:
//! - **responses** (Ok, Error, Sessions, Pong) — consumed by request methods
//! - **stream** (Output, Exited) — consumed by the event loop for real-time updates

use std::collections::HashMap;
use std::path::PathBuf;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc;

use super::protocol::{Event, Request, SessionInfo};

/// Client for communicating with the clash daemon.
pub struct DaemonClient {
    socket_path: PathBuf,
    stream: Option<ClientStream>,
    /// Stream events (Output, Exited) for the event loop to consume.
    stream_event_rx: Option<mpsc::UnboundedReceiver<Event>>,
    /// How long a request waits for its reply.
    response_timeout: std::time::Duration,
}

struct ClientStream {
    writer: tokio::net::unix::OwnedWriteHalf,
    /// Response events (Ok, Error, Sessions, Pong) for request/response methods.
    response_rx: mpsc::UnboundedReceiver<Event>,
    /// Replies still owed to requests that timed out. The server answers
    /// every reply-bearing request exactly once, in order, so each of those
    /// late replies is skipped rather than handed to the next caller.
    stale_replies: usize,
    _reader_task: tokio::task::JoinHandle<()>,
}

/// Whether a daemon event answers a request (paired with it by order)
/// rather than being stream output. Every reply event belongs here: one
/// missing is a request that always times out — `Screen` was, which left
/// the phone's session screen unable to load.
fn is_reply(event: &Event) -> bool {
    match event {
        Event::Ok { .. }
        | Event::Error { .. }
        | Event::Sessions { .. }
        | Event::Pong
        | Event::Screen { .. }
        | Event::History { .. } => true,
        Event::Output { .. } | Event::Exited { .. } => false,
    }
}

impl DaemonClient {
    pub fn new(socket_path: PathBuf) -> Self {
        Self {
            socket_path,
            stream: None,
            stream_event_rx: None,
            response_timeout: std::time::Duration::from_secs(10),
        }
    }

    /// Get the legacy shared socket path (`daemon.sock`). Only used by the
    /// standalone `clash daemon` subcommand and as a discovery fallback.
    pub fn default_socket_path() -> PathBuf {
        Self::socket_dir().join("daemon.sock")
    }

    /// Socket path for this process's in-process daemon (`daemon-<pid>.sock`).
    ///
    /// Per-instance sockets let multiple clash apps (TUI and/or GUI) run
    /// simultaneously without fighting over a shared socket.
    pub fn instance_socket_path() -> PathBuf {
        Self::socket_path_of(std::process::id())
    }

    /// The in-process daemon socket of clash process `pid`.
    pub fn socket_path_of(pid: u32) -> PathBuf {
        Self::socket_dir().join(format!("daemon-{pid}.sock"))
    }

    fn socket_dir() -> PathBuf {
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("clash")
    }

    /// Discover sockets of running clash instances, newest first.
    ///
    /// Scans for `daemon-<pid>.sock` files, skipping those whose pid is no
    /// longer alive. The legacy shared `daemon.sock` is appended last as a
    /// fallback. Used by `clash attach` to find the instance that owns a
    /// session.
    pub fn discover_socket_paths() -> Vec<PathBuf> {
        let dir = Self::socket_dir();
        let mut found: Vec<(PathBuf, std::time::SystemTime)> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                let Some(pid) = name
                    .strip_prefix("daemon-")
                    .and_then(|s| s.strip_suffix(".sock"))
                    .and_then(|s| s.parse::<i32>().ok())
                else {
                    continue;
                };
                // Skip sockets left behind by dead instances
                if unsafe { libc::kill(pid, 0) } != 0 {
                    continue;
                }
                let mtime = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                found.push((entry.path(), mtime));
            }
        }
        found.sort_by_key(|(_, mtime)| std::cmp::Reverse(*mtime));
        let mut paths: Vec<PathBuf> = found.into_iter().map(|(p, _)| p).collect();
        let legacy = Self::default_socket_path();
        if legacy.exists() {
            paths.push(legacy);
        }
        paths
    }

    /// Connect to the daemon (running in-process as a background task).
    pub async fn connect(&mut self) -> std::io::Result<()> {
        // Try a few times — the in-process daemon may still be starting up
        for _ in 0..20 {
            if let Ok(stream) = UnixStream::connect(&self.socket_path).await {
                self.setup_stream(stream);
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            "Failed to connect to daemon",
        ))
    }

    /// Check if connected.
    pub fn is_connected(&self) -> bool {
        self.stream.is_some()
    }

    /// Take the stream event receiver (Output, Exited) for the event loop.
    ///
    /// Call after `connect()`. The event loop owns this receiver and
    /// processes daemon output concurrently with terminal input.
    pub fn take_stream_rx(&mut self) -> Option<mpsc::UnboundedReceiver<Event>> {
        self.stream_event_rx.take()
    }

    fn setup_stream(&mut self, stream: UnixStream) {
        let (reader, writer) = stream.into_split();
        let (response_tx, response_rx) = mpsc::unbounded_channel();
        let (stream_tx, stream_rx) = mpsc::unbounded_channel();

        let reader_task = tokio::spawn(async move {
            let mut lines = BufReader::new(reader).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                match serde_json::from_str::<Event>(&line) {
                    Ok(event) => {
                        let tx = if is_reply(&event) {
                            &response_tx
                        } else {
                            &stream_tx
                        };
                        if tx.send(event).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        tracing::warn!("Failed to parse daemon event: {}", e);
                    }
                }
            }
        });

        self.stream = Some(ClientStream {
            writer,
            response_rx,
            stale_replies: 0,
            _reader_task: reader_task,
        });
        self.stream_event_rx = Some(stream_rx);
    }

    async fn send(&mut self, request: &Request) -> std::io::Result<()> {
        let stream = self.stream.as_mut().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotConnected, "Not connected to daemon")
        })?;
        let mut line = serde_json::to_string(request).unwrap_or_default();
        line.push('\n');
        stream.writer.write_all(line.as_bytes()).await?;
        stream.writer.flush().await?;
        Ok(())
    }

    async fn recv_response(&mut self) -> std::io::Result<Event> {
        let deadline = tokio::time::Instant::now() + self.response_timeout;
        let stream = self.stream.as_mut().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotConnected, "Not connected to daemon")
        })?;
        loop {
            match tokio::time::timeout_at(deadline, stream.response_rx.recv()).await {
                Ok(Some(_)) if stream.stale_replies > 0 => stream.stale_replies -= 1,
                Ok(Some(event)) => return Ok(event),
                Ok(None) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::ConnectionReset,
                        "Connection closed",
                    ))
                }
                Err(_) => {
                    stream.stale_replies += 1;
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "Daemon response timeout",
                    ));
                }
            }
        }
    }

    // ── High-level API ──────────────────────────────────────────

    /// List all daemon-managed sessions.
    pub async fn list_sessions(&mut self) -> std::io::Result<Vec<SessionInfo>> {
        self.send(&Request::ListSessions).await?;
        match self.recv_response().await? {
            Event::Sessions { sessions } => Ok(sessions),
            Event::Error { message } => Err(std::io::Error::other(message)),
            _ => Ok(Vec::new()),
        }
    }

    /// Kill a session.
    pub async fn kill_session(&mut self, session_id: &str) -> std::io::Result<()> {
        self.send(&Request::Kill {
            session_id: session_id.to_string(),
        })
        .await?;
        match self.recv_response().await? {
            Event::Ok { .. } => Ok(()),
            Event::Error { message } => Err(std::io::Error::other(message)),
            _ => Ok(()),
        }
    }

    /// The session's visible screen: text rows, and the coloured view.
    pub async fn screen(
        &mut self,
        session_id: &str,
    ) -> std::io::Result<(Vec<String>, super::protocol::ScreenView)> {
        self.send(&Request::Screen {
            session_id: session_id.to_string(),
        })
        .await?;
        match self.recv_response().await? {
            Event::Screen { lines, view, .. } => Ok((lines, view)),
            Event::Error { message } => Err(std::io::Error::other(message)),
            _ => Ok(Default::default()),
        }
    }

    /// The newest `rows` rows of scrollback above the session's screen.
    pub async fn history(
        &mut self,
        session_id: &str,
        rows: usize,
    ) -> std::io::Result<super::protocol::HistoryView> {
        self.send(&Request::History {
            session_id: session_id.to_string(),
            rows,
        })
        .await?;
        match self.recv_response().await? {
            Event::History { view, .. } => Ok(view),
            Event::Error { message } => Err(std::io::Error::other(message)),
            _ => Ok(Default::default()),
        }
    }

    /// Create a new PTY session on the daemon.
    ///
    /// `raw_startup` selects the PTY's startup line discipline (see
    /// [`crate::infrastructure::daemon::session::PtySession::spawn`]): pass
    /// `true` for TUI apps like Claude that set their own termios, `false`
    /// for interactive shells, which need the default cooked termios so
    /// Ctrl+C/ISIG and OPOST newline translation work in foreground commands.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_session(
        &mut self,
        session_id: &str,
        bin: &str,
        args: &[String],
        cwd: Option<&str>,
        name: Option<String>,
        cols: u16,
        rows: u16,
        env_vars: HashMap<String, String>,
        raw_startup: bool,
    ) -> std::io::Result<()> {
        self.send(&Request::CreateSession {
            session_id: session_id.to_string(),
            bin: bin.to_string(),
            args: args.to_vec(),
            cwd: cwd.unwrap_or("").to_string(),
            name,
            cols,
            rows,
            env_vars,
            raw_startup,
        })
        .await?;
        match self.recv_response().await? {
            Event::Ok { .. } => Ok(()),
            Event::Error { message } => Err(std::io::Error::other(message)),
            _ => Ok(()),
        }
    }

    /// Attach to a session (start receiving output events).
    ///
    /// The server replays the session's output history in chunks after
    /// the Ok response so the caller can paint Claude's last screen
    /// state — including background colors and SGR — before live output
    /// begins.
    pub async fn attach(&mut self, session_id: &str) -> std::io::Result<()> {
        self.send(&Request::Attach {
            session_id: session_id.to_string(),
        })
        .await?;
        match self.recv_response().await? {
            Event::Ok { .. } => Ok(()),
            Event::Error { message } => Err(std::io::Error::other(message)),
            _ => Ok(()),
        }
    }

    /// Detach from a session (stop receiving output events).
    pub async fn detach(&mut self, session_id: &str) -> std::io::Result<()> {
        self.send(&Request::Detach {
            session_id: session_id.to_string(),
        })
        .await?;
        match self.recv_response().await? {
            Event::Ok { .. } => Ok(()),
            Event::Error { message } => Err(std::io::Error::other(message)),
            _ => Ok(()),
        }
    }

    /// Send raw input bytes to a session's PTY.
    pub async fn send_input(&mut self, session_id: &str, data: &[u8]) -> std::io::Result<()> {
        self.send(&Request::Input {
            session_id: session_id.to_string(),
            data: super::protocol::encode_data(data),
        })
        .await
    }

    /// Resize a session's PTY.
    pub async fn resize(&mut self, session_id: &str, cols: u16, rows: u16) -> std::io::Result<()> {
        self.send(&Request::Resize {
            session_id: session_id.to_string(),
            cols,
            rows,
        })
        .await
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn every_answer_to_a_request_is_routed_as_a_reply() {
        use super::super::protocol::{Event, ScreenView};
        let screen = Event::Screen {
            session_id: "s".into(),
            lines: vec![],
            view: ScreenView::default(),
        };
        assert!(
            super::is_reply(&screen),
            "a Screen answer went to the output stream"
        );
        let history = Event::History {
            session_id: "s".into(),
            view: Default::default(),
        };
        assert!(
            super::is_reply(&history),
            "a History answer went to the output stream"
        );
        assert!(super::is_reply(&Event::Pong));
        assert!(super::is_reply(&Event::Error {
            message: String::new()
        }));
        let out = Event::Output {
            session_id: "s".into(),
            data: String::new(),
        };
        assert!(!super::is_reply(&out));
    }

    use super::*;

    /// A reply that arrives after its request timed out belongs to that
    /// request, not to the next one: without the skip, every later call was
    /// answered with its predecessor's reply, for the life of the connection.
    #[tokio::test]
    async fn a_late_reply_is_not_handed_to_the_next_request() {
        let (client_end, server_end) = UnixStream::pair().unwrap();
        let server = tokio::spawn(async move {
            let (r, mut w) = server_end.into_split();
            let mut lines = BufReader::new(r).lines();
            // 1st request (list_sessions): answered too late.
            lines.next_line().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            w.write_all(b"{\"type\":\"sessions\",\"sessions\":[]}\n")
                .await
                .unwrap();
            // 2nd request (kill): answered at once.
            lines.next_line().await.unwrap();
            w.write_all(b"{\"type\":\"error\",\"message\":\"no such session\"}\n")
                .await
                .unwrap();
        });

        let mut client = DaemonClient::new(PathBuf::new());
        client.response_timeout = std::time::Duration::from_millis(100);
        client.setup_stream(client_end);

        let first = client.list_sessions().await;
        assert_eq!(first.unwrap_err().kind(), std::io::ErrorKind::TimedOut);

        client.response_timeout = std::time::Duration::from_secs(2);
        let second = client.kill_session("x").await;
        assert_eq!(
            second.unwrap_err().to_string(),
            "no such session",
            "the kill must get its own reply, not the stale session list"
        );
        server.await.unwrap();
    }
}
