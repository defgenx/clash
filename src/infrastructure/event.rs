//! Async event multiplexer — combines terminal, daemon, and tick events.
//!
//! Uses crossterm's `EventStream` instead of blocking `poll()`/`read()`,
//! allowing `tokio::select!` to process terminal input and daemon output
//! concurrently without blocking or starvation.
//!
//! Tick only fires after `tick_rate` of inactivity (no real events pending),
//! matching the original "tick = idle" semantics from the blocking poll() API.

use std::time::Duration;

use crossterm::event::{
    Event as CrosstermEvent, EventStream, KeyEvent, KeyEventKind, MouseEvent, MouseEventKind,
};
use futures::StreamExt;
use tokio::sync::mpsc;
use tokio::time::Sleep;

/// Application events from all sources.
#[derive(Debug)]
pub enum Event {
    /// Terminal key press or repeat.
    Key(KeyEvent),
    /// Periodic tick (fires after `tick_rate` of inactivity).
    Tick,
    /// Terminal window resized.
    Resize(u16, u16),
    /// Daemon sent output bytes (currently discarded in TUI mode;
    /// attach mode reads daemon output via its own loop).
    DaemonOutput,
    /// Daemon reports a session exited.
    DaemonExited { session_id: String },
    /// Mouse event (scroll, click, etc.).
    Mouse(MouseEvent),
    /// Self-update progress changed.
    UpdateProgress(crate::application::state::UpdatePhase),
}

/// Multiplexes crossterm terminal events, daemon events, and a tick timer.
pub struct EventLoop {
    crossterm: EventStream,
    tick_rate: Duration,
    daemon_rx: Option<mpsc::UnboundedReceiver<crate::infrastructure::daemon::protocol::Event>>,
    update_rx: Option<mpsc::UnboundedReceiver<crate::application::state::UpdatePhase>>,
    tick_sleep: std::pin::Pin<Box<Sleep>>,
    /// A daemon event found while draining output, returned by the next call.
    pending: Option<Event>,
}

type DaemonEvent = crate::infrastructure::daemon::protocol::Event;

/// The TUI event a daemon event becomes, if any.
fn from_daemon(event: DaemonEvent) -> Option<Event> {
    match event {
        DaemonEvent::Output { .. } => Some(Event::DaemonOutput),
        DaemonEvent::Exited { session_id, .. } => Some(Event::DaemonExited { session_id }),
        _ => None,
    }
}

/// Drains queued output after one `Output` and returns the first other event
/// that matters, which must not be dropped with the output around it.
fn drain_output(rx: &mut mpsc::UnboundedReceiver<DaemonEvent>) -> Option<Event> {
    while let Ok(extra) = rx.try_recv() {
        match from_daemon(extra) {
            Some(Event::DaemonOutput) | None => continue,
            other => return other,
        }
    }
    None
}

impl EventLoop {
    pub fn new(tick_rate: Duration) -> Self {
        Self {
            crossterm: EventStream::new(),
            tick_rate,
            daemon_rx: None,
            update_rx: None,
            tick_sleep: Box::pin(tokio::time::sleep(tick_rate)),
            pending: None,
        }
    }

    /// Attach the daemon event receiver. Call when daemon connects.
    pub fn set_daemon_rx(
        &mut self,
        rx: mpsc::UnboundedReceiver<crate::infrastructure::daemon::protocol::Event>,
    ) {
        self.daemon_rx = Some(rx);
    }

    /// Attach the self-update progress receiver.
    pub fn set_update_rx(
        &mut self,
        rx: mpsc::UnboundedReceiver<crate::application::state::UpdatePhase>,
    ) {
        self.update_rx = Some(rx);
    }

    /// Take the daemon event receiver back (used when suspending the event loop for attach).
    pub fn take_daemon_rx(
        &mut self,
    ) -> Option<mpsc::UnboundedReceiver<crate::infrastructure::daemon::protocol::Event>> {
        self.daemon_rx.take()
    }

    /// Mutable reference to the daemon event receiver, if attached. Used by
    /// the pre-attach drain that flushes stale events without disturbing the
    /// receiver's ownership in the event loop.
    pub fn daemon_rx_mut(
        &mut self,
    ) -> Option<&mut mpsc::UnboundedReceiver<crate::infrastructure::daemon::protocol::Event>> {
        self.daemon_rx.as_mut()
    }

    fn reset_tick(&mut self) {
        self.tick_sleep
            .as_mut()
            .reset(tokio::time::Instant::now() + self.tick_rate);
    }

    /// Wait for the next event from any source.
    pub async fn next(&mut self) -> Option<Event> {
        if let Some(event) = self.pending.take() {
            return Some(event);
        }
        loop {
            tokio::select! {
                biased;

                // Terminal events
                maybe_event = self.crossterm.next() => {
                    match maybe_event {
                        Some(Ok(CrosstermEvent::Key(key)))
                            if key.kind == KeyEventKind::Press
                                || key.kind == KeyEventKind::Repeat =>
                        {
                            self.reset_tick();
                            return Some(Event::Key(key));
                        }
                        Some(Ok(CrosstermEvent::Key(_))) => continue,
                        Some(Ok(CrosstermEvent::Mouse(mouse))) => {
                            match mouse.kind {
                                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                                    self.reset_tick();
                                    return Some(Event::Mouse(mouse));
                                }
                                _ => continue,
                            }
                        }
                        Some(Ok(CrosstermEvent::Resize(w, h))) => {
                            self.reset_tick();
                            return Some(Event::Resize(w, h));
                        }
                        Some(Ok(_)) => continue,
                        Some(Err(_)) => return None,
                        None => return None,
                    }
                }

                // Daemon events
                Some(daemon_event) = async {
                    match self.daemon_rx.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    self.reset_tick();
                    let Some(event) = from_daemon(daemon_event) else { continue };
                    if matches!(event, Event::DaemonOutput) {
                        // TUI mode doesn't render daemon output; drain the rest.
                        self.pending = self.daemon_rx.as_mut().and_then(drain_output);
                    }
                    return Some(event);
                }

                // Self-update progress
                Some(phase) = async {
                    match self.update_rx.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    self.reset_tick();
                    return Some(Event::UpdateProgress(phase));
                }

                // Tick
                _ = self.tick_sleep.as_mut() => {
                    self.reset_tick();
                    return Some(Event::Tick);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output() -> DaemonEvent {
        DaemonEvent::Output {
            session_id: "s".into(),
            data: String::new(),
        }
    }

    #[test]
    fn an_exit_queued_behind_output_is_kept() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        tx.send(output()).unwrap();
        tx.send(DaemonEvent::Exited {
            session_id: "s".into(),
            exit_code: Some(0),
        })
        .unwrap();
        tx.send(output()).unwrap();
        assert!(matches!(
            drain_output(&mut rx),
            Some(Event::DaemonExited { session_id }) if session_id == "s"
        ));
        assert!(rx.try_recv().is_ok(), "draining stops at the exit");
        assert!(drain_output(&mut rx).is_none());
    }
}
