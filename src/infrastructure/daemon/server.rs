//! Daemon server — manages PTY sessions, handles client connections.
//!
//! Listens on `~/.clash/daemon.sock`. Each client gets a tokio task.
//! Sessions persist across client disconnects.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, Mutex, Notify};

use super::protocol::{self, Event, Request, SessionInfo};
use super::session::PtySession;

/// The daemon server.
pub struct DaemonServer {
    socket_path: PathBuf,
    sessions: Arc<Mutex<HashMap<String, PtySession>>>,
    shutdown: Arc<Notify>,
}

impl DaemonServer {
    pub fn new(socket_path: PathBuf) -> Self {
        Self {
            socket_path,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            shutdown: Arc::new(Notify::new()),
        }
    }

    /// Get a handle to signal shutdown from outside.
    pub fn shutdown_handle(&self) -> Arc<Notify> {
        self.shutdown.clone()
    }

    /// Remove sockets left behind by clash instances that no longer run.
    ///
    /// Multiple instances are allowed (per-pid `daemon-<pid>.sock` files);
    /// this only sweeps files whose pid — parsed from the filename — is
    /// dead. It never signals other processes.
    fn cleanup_dead_instance_sockets(&self) {
        let Some(dir) = self.socket_path.parent() else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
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
            if pid == std::process::id() as i32 {
                continue;
            }
            if unsafe { libc::kill(pid, 0) } != 0 {
                tracing::info!("Removing stale socket of dead instance pid={}", pid);
                let _ = std::fs::remove_file(entry.path());
            }
        }
        // Legacy artifacts from the old shared-socket/pid-file scheme
        let _ = std::fs::remove_file(dir.join("daemon.pid"));
    }

    /// Run the daemon server. Blocks until shutdown is requested.
    pub async fn run(&self) -> std::io::Result<()> {
        // Ensure parent directory exists
        if let Some(parent) = self.socket_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        self.cleanup_dead_instance_sockets();

        // Remove stale socket (pid reuse after a crash)
        let _ = std::fs::remove_file(&self.socket_path);

        let listener = UnixListener::bind(&self.socket_path)?;
        tracing::info!("Daemon listening on {:?}", self.socket_path);

        // Reaper task: clean up dead sessions periodically
        let sessions = self.sessions.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                let mut map = sessions.lock().await;
                let dead: Vec<String> = map
                    .iter()
                    .filter(|(_, s)| !s.is_alive())
                    .map(|(k, _)| k.clone())
                    .collect();
                for id in dead {
                    tracing::info!("Reaping dead session {}", id);
                    map.remove(&id);
                }
            }
        });

        loop {
            tokio::select! {
                result = listener.accept() => {
                    match result {
                        Ok((stream, _addr)) => {
                            let sessions = self.sessions.clone();
                            let shutdown = self.shutdown.clone();
                            tokio::spawn(async move {
                                if let Err(e) = handle_client(stream, sessions, shutdown).await {
                                    tracing::warn!("Client error: {}", e);
                                }
                            });
                        }
                        Err(e) => {
                            tracing::error!("Daemon accept error on {:?}: {}", self.socket_path, e);
                        }
                    }
                }
                _ = self.shutdown.notified() => {
                    tracing::info!("Daemon shutting down");
                    break;
                }
            }
        }

        // Cleanup
        let _ = std::fs::remove_file(&self.socket_path);
        Ok(())
    }
}

/// Handle a single client connection.
async fn handle_client(
    stream: UnixStream,
    sessions: Arc<Mutex<HashMap<String, PtySession>>>,
    shutdown: Arc<Notify>,
) -> std::io::Result<()> {
    let (reader, writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    let writer = Arc::new(Mutex::new(writer));

    // Track output subscriptions for this client
    let mut output_tasks: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();

    loop {
        let line = match lines.next_line().await? {
            Some(l) => l,
            None => break, // Client disconnected
        };

        let request: Request = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                send_event(
                    &writer,
                    &Event::Error {
                        message: format!("Parse error: {}", e),
                    },
                )
                .await;
                continue;
            }
        };

        match request {
            Request::Ping => {
                send_event(&writer, &Event::Pong).await;
            }

            Request::Shutdown => {
                send_event(
                    &writer,
                    &Event::Ok {
                        message: Some("Shutting down".into()),
                    },
                )
                .await;
                shutdown.notify_one();
                break;
            }

            Request::ListSessions => {
                let map = sessions.lock().await;
                let infos: Vec<SessionInfo> = map
                    .values()
                    .map(|s| {
                        let (status, background, at_prompt) = s.status();
                        SessionInfo {
                            session_id: s.session_id.clone(),
                            pid: s.pid,
                            is_alive: s.is_alive(),
                            attached_clients: s.subscriber_count(),
                            created_at: s.created_at,
                            status: status.to_string(),
                            cwd: s.cwd.clone(),
                            name: s.name.clone(),
                            background,
                            at_prompt,
                        }
                    })
                    .collect();
                send_event(&writer, &Event::Sessions { sessions: infos }).await;
            }

            Request::CreateSession {
                session_id,
                bin,
                args,
                cwd,
                name,
                cols,
                rows,
                env_vars,
                raw_startup,
            } => {
                let mut map = sessions.lock().await;
                if !free_for_spawn(&mut map, &session_id, PtySession::is_alive) {
                    send_event(
                        &writer,
                        &Event::Error {
                            message: format!("Session {} already exists", session_id),
                        },
                    )
                    .await;
                    continue;
                }

                let cwd_opt = if cwd.is_empty() {
                    None
                } else {
                    Some(cwd.as_str())
                };
                let pty_cols = if cols > 0 { cols } else { 120 };
                let pty_rows = if rows > 0 { rows } else { 40 };
                match PtySession::spawn(
                    session_id.clone(),
                    name,
                    &bin,
                    &args,
                    cwd_opt,
                    pty_cols,
                    pty_rows,
                    &env_vars,
                    raw_startup,
                ) {
                    Ok(session) => {
                        map.insert(session_id.clone(), session);
                        send_event(
                            &writer,
                            &Event::Ok {
                                message: Some(format!("Session {} created", session_id)),
                            },
                        )
                        .await;
                    }
                    Err(e) => {
                        send_event(
                            &writer,
                            &Event::Error {
                                message: format!("Spawn failed for '{}': {}", bin, e),
                            },
                        )
                        .await;
                    }
                }
            }

            Request::Attach { session_id } => {
                let map = sessions.lock().await;
                match map.get(&session_id) {
                    Some(session) => {
                        // Idempotent attach: if the same connection is
                        // already attached (e.g. a prior detach RPC failed
                        // silently), abort the old forwarding task and
                        // start a new one instead of rejecting the client.
                        if let Some(old) = output_tasks.remove(&session_id) {
                            tracing::debug!(
                                "Re-attach for {}: aborting previous output task",
                                session_id
                            );
                            old.abort();
                        }

                        // Subscribe to live output BEFORE sending the replay so
                        // any output produced while the replay is in flight is
                        // buffered on `rx` (broadcast, in order) rather than
                        // racing ahead of the history. The forwarder is then
                        // started only after the replay is fully sent, so the
                        // client always sees history first, then live output —
                        // previously the forwarder was spawned first and could
                        // interleave live frames ahead of (or amid) the replay,
                        // scrambling the restored screen.
                        let replay = session.output_history();
                        let mut rx = session.subscribe();
                        let exit_code = session.exit_code();
                        let w = writer.clone();
                        let sid = session_id.clone();

                        // Send Ok first (client waits for this in recv_response)
                        send_event(
                            &writer,
                            &Event::Ok {
                                message: Some(format!("Attached to {}", session_id)),
                            },
                        )
                        .await;

                        // Send replay buffer (full session history) in chunks
                        // to avoid one giant NDJSON line on the socket.
                        const REPLAY_CHUNK: usize = 64 * 1024;
                        for chunk in replay.chunks(REPLAY_CHUNK) {
                            let encoded = protocol::encode_data(chunk);
                            send_event(
                                &writer,
                                &Event::Output {
                                    session_id: session_id.clone(),
                                    data: encoded,
                                },
                            )
                            .await;
                        }

                        // Now forward live output (anything broadcast since the
                        // subscribe above is delivered in order, after replay).
                        let handle = tokio::spawn(async move {
                            loop {
                                match rx.recv().await {
                                    Ok(data) => {
                                        let encoded = protocol::encode_data(&data);
                                        let event = Event::Output {
                                            session_id: sid.clone(),
                                            data: encoded,
                                        };
                                        send_event(&w, &event).await;
                                    }
                                    Err(broadcast::error::RecvError::Lagged(n)) => {
                                        tracing::warn!(
                                            "Client lagged {} frames for session {}",
                                            n,
                                            sid
                                        );
                                    }
                                    // The session was reaped: its child exited.
                                    Err(broadcast::error::RecvError::Closed) => {
                                        let event = Event::Exited {
                                            session_id: sid.clone(),
                                            exit_code: exit_code.get().copied().flatten(),
                                        };
                                        send_event(&w, &event).await;
                                        break;
                                    }
                                }
                            }
                        });
                        output_tasks.insert(session_id.clone(), handle);
                    }
                    None => {
                        send_event(
                            &writer,
                            &Event::Error {
                                message: format!("Session {} not found", session_id),
                            },
                        )
                        .await;
                    }
                }
            }

            Request::Detach { session_id } => {
                if let Some(handle) = output_tasks.remove(&session_id) {
                    handle.abort();
                    send_event(
                        &writer,
                        &Event::Ok {
                            message: Some(format!("Detached from {}", session_id)),
                        },
                    )
                    .await;
                } else {
                    send_event(
                        &writer,
                        &Event::Error {
                            message: "Not attached".into(),
                        },
                    )
                    .await;
                }
            }

            // Input is fire-and-forget and never replies, not even on failure:
            // the client pairs replies with requests by order, so an
            // unsolicited Error would be read as the answer to its next call.
            Request::Input { session_id, data } => {
                let decoded = match protocol::decode_data(&data) {
                    Ok(d) => d,
                    Err(e) => {
                        tracing::warn!("input for {}: base64 decode error: {}", session_id, e);
                        continue;
                    }
                };

                let map = sessions.lock().await;
                match map.get(&session_id) {
                    Some(session) => {
                        if let Err(e) = session.write_input(&decoded) {
                            tracing::warn!("input for {}: write error: {}", session_id, e);
                        }
                    }
                    None => tracing::debug!("input for unknown session {}", session_id),
                }
            }

            Request::Resize {
                session_id,
                cols,
                rows,
            } => {
                let map = sessions.lock().await;
                if let Some(session) = map.get(&session_id) {
                    session.resize(cols, rows);
                }
            }

            Request::Kill { session_id } => {
                let map = sessions.lock().await;
                match map.get(&session_id) {
                    Some(session) => {
                        session.kill();
                        send_event(
                            &writer,
                            &Event::Ok {
                                message: Some(format!("Killed session {}", session_id)),
                            },
                        )
                        .await;
                    }
                    None => {
                        send_event(
                            &writer,
                            &Event::Error {
                                message: format!("Session {} not found", session_id),
                            },
                        )
                        .await;
                    }
                }
            }

            Request::Screen { session_id } => {
                let screen = sessions
                    .lock()
                    .await
                    .get(&session_id)
                    .map(|s| (s.screen_lines(), s.screen_view()));
                let event = match screen {
                    Some((lines, view)) => Event::Screen {
                        session_id,
                        lines,
                        view,
                    },
                    None => Event::Error {
                        message: format!("Session {} not found", session_id),
                    },
                };
                send_event(&writer, &event).await;
            }

            Request::History { session_id, rows } => {
                let source = sessions
                    .lock()
                    .await
                    .get(&session_id)
                    .map(|s| (s.output_history(), s.screen_size()));
                let event = match source {
                    Some((bytes, (height, cols))) => {
                        // A replay of up to the whole history: off the async
                        // workers, which the daemon shares with the frontend.
                        let sb = tokio::task::spawn_blocking(move || {
                            super::history::scrollback(&bytes, height, cols, rows)
                        })
                        .await
                        .unwrap_or_default();
                        Event::History {
                            session_id,
                            view: protocol::HistoryView {
                                ansi: protocol::encode_data(&sb.ansi),
                                rows: sb.rows,
                                total: sb.total,
                                cols,
                            },
                        }
                    }
                    None => Event::Error {
                        message: format!("Session {} not found", session_id),
                    },
                };
                send_event(&writer, &event).await;
            }
        }
    }

    // Cleanup: abort all output tasks for this client
    for (_, handle) in output_tasks {
        handle.abort();
    }

    Ok(())
}

/// Send an event to a client (NDJSON line).
async fn send_event(writer: &Arc<Mutex<tokio::net::unix::OwnedWriteHalf>>, event: &Event) {
    let mut line = serde_json::to_string(event).unwrap_or_default();
    line.push('\n');
    let mut w = writer.lock().await;
    let _ = w.write_all(line.as_bytes()).await;
    let _ = w.flush().await;
}

/// Is `id` free for a new session? A dead entry the reaper has not reached
/// yet is dropped here: a reload or a stash-then-resume respawns under the
/// same id right after the old process exits, and refusing it as
/// "already exists" failed the first attempt of every one of them.
fn free_for_spawn<V>(
    map: &mut HashMap<String, V>,
    id: &str,
    is_alive: impl Fn(&V) -> bool,
) -> bool {
    match map.get(id) {
        None => true,
        Some(v) if is_alive(v) => false,
        Some(_) => {
            tracing::info!("Reaping dead session {} to respawn it", id);
            map.remove(id);
            true
        }
    }
}

#[cfg(test)]
mod spawn_slot_tests {
    use super::*;

    #[test]
    fn a_dead_entry_frees_its_id_and_a_live_one_does_not() {
        let mut map: HashMap<String, bool> = HashMap::new();
        assert!(free_for_spawn(&mut map, "a", |v| *v));
        map.insert("a".into(), true);
        assert!(!free_for_spawn(&mut map, "a", |v| *v));
        assert!(map.contains_key("a"));
        map.insert("a".into(), false);
        assert!(free_for_spawn(&mut map, "a", |v| *v));
        assert!(!map.contains_key("a"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::daemon::client::DaemonClient;

    /// An attached client hears that its session ended, with the exit code.
    #[tokio::test]
    async fn an_attached_client_is_told_its_session_exited() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("daemon-exit.sock");
        let server = Arc::new(DaemonServer::new(socket.clone()));
        let stop = server.shutdown_handle();
        let running = server.clone();
        let task = tokio::spawn(async move { running.run().await });

        let mut client = DaemonClient::new(socket);
        client.connect().await.unwrap();
        let mut events = client.take_stream_rx().unwrap();
        client
            .create_session(
                "x1",
                "/bin/sh",
                &["-c".to_string(), "sleep 0.3; exit 3".to_string()],
                None,
                None,
                30,
                8,
                HashMap::new(),
                false,
            )
            .await
            .unwrap();
        client.attach("x1").await.unwrap();
        // The reaper runs every 5 s; the event follows it.
        let exited = tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                match events.recv().await {
                    Some(Event::Exited {
                        session_id,
                        exit_code,
                    }) => break (session_id, exit_code),
                    Some(_) => continue,
                    None => panic!("stream closed"),
                }
            }
        })
        .await
        .expect("no Exited event");
        assert_eq!(exited, ("x1".to_string(), Some(3)));

        stop.notify_one();
        let _ = task.await;
    }

    /// Text left in the input box is put aside before a message, and an empty
    /// box is left alone: the key would bring an older text back.
    #[tokio::test]
    async fn a_draft_is_put_aside_before_a_message() {
        use crate::domain::entities::AgentKind;
        use crate::infrastructure::session_ops::set_draft_aside;
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("daemon-aside.sock");
        let server = Arc::new(DaemonServer::new(socket.clone()));
        let stop = server.shutdown_handle();
        let running = server.clone();
        let task = tokio::spawn(async move { running.run().await });

        let mut client = DaemonClient::new(socket);
        client.connect().await.unwrap();
        // An input box that holds a draft until it reads one key, and says
        // so when it reads a second.
        let script = r#"stty raw -echo; r=------------------------------; r=$(echo $r | sed 's/-/─/g')
            box() { printf '\033[H\033[2J%s\r\n❯ %s\r\n%s\033[2;%sH' "$r" "$1" "$r" "$2"; }
            box 'half a thought' 17; dd bs=1 count=1 2>/dev/null >/dev/null
            box 'Try something' 3; dd bs=1 count=1 2>/dev/null >/dev/null
            box 'pressed twice' 10; sleep 30"#;
        client
            .create_session(
                "d1",
                "/bin/sh",
                &["-c".to_string(), script.to_string()],
                None,
                None,
                30,
                8,
                HashMap::new(),
                false,
            )
            .await
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while client.screen("d1").await.unwrap().1.draft.as_deref() != Some("half a thought") {
            assert!(std::time::Instant::now() < deadline, "no draft read");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        for _ in 0..2 {
            let aside = set_draft_aside(&mut client, "d1", AgentKind::Claude)
                .await
                .unwrap();
            // Claude Code brings it back by itself: no further key.
            aside.bring_back(&mut client, "d1").await;
            let (lines, view) = client.screen("d1").await.unwrap();
            assert_eq!(view.draft, None);
            assert!(lines.iter().any(|l| l == "❯ Try something"), "{lines:?}");
        }

        stop.notify_one();
        let _ = task.await;
    }

    /// The screen request answers with the visible rows only; what scrolled
    /// off them comes back through the history request.
    #[tokio::test]
    async fn the_rows_above_the_screen_come_back_as_history() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("daemon-test.sock");
        let server = Arc::new(DaemonServer::new(socket.clone()));
        let stop = server.shutdown_handle();
        let running = server.clone();
        let task = tokio::spawn(async move { running.run().await });

        let mut client = DaemonClient::new(socket);
        client.connect().await.unwrap();
        let script = "i=1; while [ $i -le 60 ]; do echo row $i; i=$((i+1)); done; sleep 30";
        client
            .create_session(
                "h1",
                "/bin/sh",
                &["-c".to_string(), script.to_string()],
                None,
                None,
                30,
                8,
                HashMap::new(),
                false,
            )
            .await
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let (lines, _) = client.screen("h1").await.unwrap();
            if lines.iter().any(|l| l == "row 60") {
                assert!(
                    !lines.iter().any(|l| l == "row 1"),
                    "the screen is the visible rows"
                );
                break;
            }
            assert!(std::time::Instant::now() < deadline, "no output");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }

        let all = client.history("h1", usize::MAX).await.unwrap();
        assert_eq!((all.rows, all.total, all.cols), (53, 53, 30));
        let bytes = protocol::decode_data(&all.ansi).unwrap();
        let mut p = vt100::Parser::new(all.rows as u16, all.cols, 0);
        p.process(&bytes);
        let text = p.screen().contents();
        assert_eq!(text.lines().next(), Some("row 1"));
        assert_eq!(text.lines().last(), Some("row 53"));

        let newest = client.history("h1", 3).await.unwrap();
        assert_eq!((newest.rows, newest.total), (3, 53));

        let _ = client.kill_session("h1").await;
        stop.notify_one();
        let _ = task.await;
    }
}
