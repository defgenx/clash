//! Queued follow-up prompts: type the next instruction while the agent is
//! still working, and clash delivers it the moment that session is idle.
//!
//! Nothing else can offer this, because nothing else watches session status —
//! which is also why the whole decision of *when* a prompt is due lives here,
//! pure and tested, instead of at the two refresh sites that act on it.
//!
//! Two properties are load-bearing:
//!
//! **A queued prompt must never answer a question.** `Prompting` means Claude
//! is holding a tool-approval dialog where Enter accepts the highlighted
//! option, so a prompt delivered there would approve something nobody read.
//! Only `Waiting` — the free-form input prompt — is a delivery point, and only
//! when the *previous* refresh also said `Waiting`: the daemon's screen
//! detector falls back to `waiting` after eight silent seconds, so a single
//! sample of it can land mid-turn. Requiring two consecutive samples costs one
//! refresh tick (~2s) and separates delivery from every `Prompting` flip.
//!
//! **The text is data, not keystrokes.** It goes to the PTY wrapped in a
//! bracketed paste so its newlines stay newlines instead of submitting each
//! line as its own message, followed by exactly one carriage return. Control
//! bytes are stripped: an `ESC[201~` inside the text would end the paste early
//! and turn the remainder into keypresses.

use std::collections::{HashMap, VecDeque};

use crate::domain::entities::{AgentKind, Session, SessionSource, SessionStatus};

/// Per-session cap. A queue this deep is a script, not a follow-up, and an
/// unbounded one would let a stuck session accumulate forever.
pub const MAX_QUEUED: usize = 20;

/// Why an enqueue was refused, so the caller can say so rather than failing
/// silently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnqueueError {
    /// Nothing left after stripping control bytes and trimming.
    Empty,
    /// `MAX_QUEUED` already pending for this session.
    Full,
}

impl EnqueueError {
    pub fn reason(self) -> String {
        match self {
            Self::Empty => "nothing to queue".into(),
            Self::Full => {
                format!("queue full ({MAX_QUEUED} follow-ups) — deliver or cancel some first")
            }
        }
    }
}

/// Pending follow-ups per session, oldest first. In-memory and per instance:
/// each clash owns the sessions its own daemon holds the PTYs for, so a queue
/// belongs to the same process as the PTY it will be written to.
#[derive(Debug, Default, Clone)]
pub struct PromptQueue {
    by_session: HashMap<String, VecDeque<String>>,
}

impl PromptQueue {
    /// Append a follow-up. The text is sanitized here rather than at send
    /// time, so what the UI lists is exactly what will be delivered.
    pub fn enqueue(&mut self, session_id: &str, text: &str) -> Result<(), EnqueueError> {
        let clean = sanitize(text);
        if clean.is_empty() {
            return Err(EnqueueError::Empty);
        }
        let slot = self.by_session.entry(session_id.to_string()).or_default();
        if slot.len() >= MAX_QUEUED {
            return Err(EnqueueError::Full);
        }
        slot.push_back(clean);
        // `pending` hands out one slice: a ring that wrapped has two.
        slot.make_contiguous();
        Ok(())
    }

    /// Have `session` go on by itself once its usage limit resets: queues
    /// [`RESUME_TEXT`] once, and answers when it goes in (epoch ms).
    pub fn enqueue_resume(&mut self, session: &Session, now: i64) -> Result<i64, String> {
        let until = held_until(session, now)
            .ok_or("this session is not waiting for a usage limit to reset")?;
        if !self.pending(&session.id).iter().any(|t| t == RESUME_TEXT) {
            self.enqueue(&session.id, RESUME_TEXT)
                .map_err(EnqueueError::reason)?;
        }
        Ok(until)
    }

    /// What is pending for one session, oldest first.
    pub fn pending(&self, session_id: &str) -> &[String] {
        self.by_session
            .get(session_id)
            .map_or(&[], |q| q.as_slices().0)
    }

    /// How many follow-ups one session has waiting (the row indicator).
    pub fn count(&self, session_id: &str) -> usize {
        self.by_session.get(session_id).map_or(0, VecDeque::len)
    }

    /// Drop one entry by position. `false` when the index is stale — the UI
    /// lists a snapshot, and a delivery can land between listing and clicking.
    pub fn remove_at(&mut self, session_id: &str, index: usize) -> bool {
        let Some(q) = self.by_session.get_mut(session_id) else {
            return false;
        };
        let removed = q.remove(index).is_some();
        if q.is_empty() {
            self.by_session.remove(session_id);
        }
        removed
    }

    /// Drop everything queued for one session; returns how many were dropped.
    pub fn clear(&mut self, session_id: &str) -> usize {
        self.by_session.remove(session_id).map_or(0, |q| q.len())
    }

    /// Pop the next follow-up for delivery.
    fn take_next(&mut self, session_id: &str) -> Option<String> {
        let q = self.by_session.get_mut(session_id)?;
        let next = q.pop_front();
        if q.is_empty() {
            self.by_session.remove(session_id);
        }
        next
    }

    /// Every pending follow-up, keyed by session id. One call for the whole
    /// picture: the GUI paints a per-row count on every refresh tick and would
    /// otherwise ask once per session.
    /// The TUI reads counts straight off `AppState.prompt_queue`.
    pub fn snapshot(&self) -> std::collections::BTreeMap<String, Vec<String>> {
        self.by_session
            .iter()
            .map(|(id, q)| (id.clone(), q.iter().cloned().collect()))
            .collect()
    }

    /// Pop the next follow-up of every session it is due for, sorted by id.
    /// `prev_status` answers "what did the previous refresh say about this
    /// id?" — the TUI holds the old session list, the GUI a status map, and
    /// neither shape needs to leak in here. A popped entry is gone whether or
    /// not its write succeeds: a delivery that failed once fails again next
    /// tick, and a queue that retries forever is one nobody can see the end of.
    /// A session stopped on its usage limit keeps its queue until the reset
    /// ([`held_until`]).
    pub fn take_due<F>(&mut self, prev_status: F, current: &[Session], now: i64) -> Vec<Due>
    where
        F: Fn(&str) -> Option<SessionStatus>,
    {
        let mut ids: Vec<String> = current
            .iter()
            .filter(|s| {
                self.count(&s.id) > 0
                    && held_until(s, now).is_none()
                    && is_ready(prev_status(&s.id), s)
            })
            .map(|s| s.id.clone())
            .collect();
        ids.sort();
        ids.dedup();
        ids.into_iter()
            .filter_map(|id| {
                let text = self.take_next(&id)?;
                let remaining = self.count(&id);
                let agent = current.iter().find(|s| s.id == id)?.agent;
                Some(Due {
                    session_id: id,
                    agent,
                    text,
                    remaining,
                })
            })
            .collect()
    }
}

/// A follow-up taken off the queue for delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    pub session_id: String,
    pub agent: AgentKind,
    pub text: String,
    /// What is still queued for that session after it.
    pub remaining: usize,
}

/// Whether this session can take a queued prompt right now.
///
/// Deliberately narrow: a live PTY this clash owns, sitting at the free-form
/// input prompt, and already sitting there at the previous refresh — unless
/// it is surely at its prompt now (`Session::at_prompt`), when one sample is
/// enough: a second is only there because a long silence reads as waiting.
pub fn is_ready(prev: Option<SessionStatus>, session: &Session) -> bool {
    session.is_running
        && matches!(session.source, SessionSource::Daemon)
        && session.status == SessionStatus::Waiting
        && (prev == Some(SessionStatus::Waiting) || session.at_prompt)
}

/// What *Continue when it resets* sends.
pub const RESUME_TEXT: &str = "The usage limit has reset. Continue where you left off.";

/// Kept clear of the reset itself: the provider's clock is not this one.
/// `RESET_MARGIN_MS` in gui/dist/status-info.js.
pub const RESET_MARGIN_MS: i64 = 60_000;

/// When a running session's follow-ups may go in again, while the usage limit
/// it stopped on has a known reset still ahead of `now` (epoch ms).
pub fn held_until(session: &Session, now: i64) -> Option<i64> {
    let limit = session.limit.as_ref().filter(|l| l.resets_at > 0)?;
    let until = limit.resets_at + RESET_MARGIN_MS;
    (session.is_running && until > now).then_some(until)
}

/// How long after a write a status sample still says nothing about it.
pub const WRITE_SETTLE_MS: i64 = 1500;

/// When clash last wrote input into each session, whoever wrote it: the
/// composer, the queue's drain, a keeper's call or the phone. One record, so
/// every reader of "did clash just type there" agrees (`settled_since`'s
/// clock, `fresh_statuses`).
#[derive(Debug, Default, Clone)]
pub struct InputLog {
    at: std::collections::HashMap<String, i64>,
}

impl InputLog {
    /// Keeps the newest stamp: a writer that stamps with an earlier clock
    /// never moves the record back.
    pub fn stamp(&mut self, session_id: &str, at: i64) {
        let slot = self.at.entry(session_id.to_string()).or_insert(at);
        *slot = (*slot).max(at);
    }

    /// Whether a sample taken at `sampled_at` may predate the effect of a
    /// write into `session_id`: the write came after it, or so shortly before
    /// that the agent's status had no time to show the turn it started.
    pub fn wrote_since(&self, session_id: &str, sampled_at: i64) -> bool {
        self.at
            .get(session_id)
            .is_some_and(|at| at + WRITE_SETTLE_MS >= sampled_at)
    }

    /// Every stamp, by session id.
    pub fn all(&self) -> std::collections::HashMap<String, i64> {
        self.at.clone()
    }

    /// Forget sessions `keep` rejects.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.at.retain(|id, _| keep(id));
    }
}

/// `prev` without the sessions clash wrote input into after that sample was
/// taken (`sampled_at`): a status read before the write says nothing about
/// whether the session is still idle, so readiness (`is_ready`) must see two
/// samples that postdate it.
pub fn fresh_statuses(
    prev: &std::collections::HashMap<String, SessionStatus>,
    log: &InputLog,
    sampled_at: i64,
) -> std::collections::HashMap<String, SessionStatus> {
    prev.iter()
        .filter(|(id, _)| !log.wrote_since(id, sampled_at))
        .map(|(id, status)| (id.clone(), *status))
        .collect()
}

/// Strip what must never reach a PTY as-is and normalize line endings.
/// Newlines and tabs survive (a follow-up is prose, sometimes with a list);
/// every other control byte — `ESC` above all — does not.
pub fn sanitize(text: &str) -> String {
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    let stripped: String = unified
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect();
    stripped.trim().to_string()
}

/// The bytes that deliver one follow-up: a bracketed paste, then Enter.
///
/// Without the paste wrapper every newline in a multi-line prompt would submit
/// the line before it, turning one instruction into several half-instructions.
pub fn pty_paste(text: &str) -> Vec<u8> {
    let body = sanitize(text);
    let mut out = Vec::with_capacity(body.len() + 14);
    out.extend_from_slice(b"\x1b[200~");
    out.extend_from_slice(body.as_bytes());
    out.extend_from_slice(b"\x1b[201~");
    out.push(b'\r');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, status: SessionStatus) -> Session {
        Session {
            id: id.to_string(),
            is_running: true,
            status,
            source: SessionSource::Daemon,
            ..Default::default()
        }
    }

    #[test]
    fn the_pending_list_survives_a_wrapped_ring() {
        let mut q = PromptQueue::default();
        for i in 0..MAX_QUEUED {
            q.enqueue("s", &format!("m{i}")).unwrap();
        }
        // Deliveries move the head, so later entries wrap around the buffer.
        for round in 0..MAX_QUEUED * 3 {
            assert!(q.remove_at("s", 0));
            q.enqueue("s", &format!("n{round}")).unwrap();
            assert_eq!(q.pending("s").len(), MAX_QUEUED);
        }
        assert_eq!(
            q.pending("s").last().unwrap(),
            &format!("n{}", MAX_QUEUED * 3 - 1)
        );
    }

    #[test]
    fn a_sample_taken_right_after_a_write_is_not_fresh() {
        let prev: std::collections::HashMap<String, SessionStatus> =
            [("s".to_string(), SessionStatus::Waiting)].into();
        let mut log = InputLog::default();
        log.stamp("s", 10_000);
        assert!(fresh_statuses(&prev, &log, 10_000 + WRITE_SETTLE_MS).is_empty());
        assert_eq!(
            fresh_statuses(&prev, &log, 10_001 + WRITE_SETTLE_MS).len(),
            1
        );
    }

    #[test]
    fn enqueue_sanitizes_and_caps() {
        let mut q = PromptQueue::default();
        assert_eq!(q.enqueue("s", "  keep going  "), Ok(()));
        assert_eq!(q.pending("s"), ["keep going"]);
        assert_eq!(q.enqueue("s", "   "), Err(EnqueueError::Empty));
        assert_eq!(q.enqueue("s", "\u{1b}"), Err(EnqueueError::Empty));
        // The escape byte is gone before the text is ever stored, so what the
        // UI lists is already safe to write to a PTY.
        q.enqueue("s", "\x1b[201~ done").unwrap();
        assert_eq!(q.pending("s")[1], "[201~ done");
        for i in 0..MAX_QUEUED - 2 {
            assert_eq!(q.enqueue("s", &format!("p{i}")), Ok(()));
        }
        assert_eq!(q.count("s"), MAX_QUEUED);
        assert_eq!(q.enqueue("s", "one too many"), Err(EnqueueError::Full));
    }

    #[test]
    fn fifo_order_and_removal() {
        let mut q = PromptQueue::default();
        q.enqueue("s", "first").unwrap();
        q.enqueue("s", "second").unwrap();
        q.enqueue("s", "third").unwrap();
        assert_eq!(q.pending("s"), ["first", "second", "third"]);
        assert!(q.remove_at("s", 1));
        assert_eq!(q.pending("s"), ["first", "third"]);
        assert!(!q.remove_at("s", 9), "a stale index must not panic");
        assert_eq!(q.take_next("s").as_deref(), Some("first"));
        assert_eq!(q.clear("s"), 1);
        assert_eq!(q.count("s"), 0);
        assert_eq!(q.take_next("s"), None);
        assert!(!q.remove_at("nobody", 0));
        assert_eq!(q.clear("nobody"), 0);
    }

    #[test]
    fn snapshot_holds_every_queue_in_order() {
        let mut q = PromptQueue::default();
        q.enqueue("s2", "b").unwrap();
        q.enqueue("s1", "a1").unwrap();
        q.enqueue("s1", "a2").unwrap();
        let snap = q.snapshot();
        assert_eq!(snap.len(), 2);
        assert_eq!(snap["s1"], ["a1", "a2"]);
        assert_eq!(snap["s2"], ["b"]);
        // Emptying a session drops its key rather than leaving an empty list
        // the UI would have to special-case.
        q.clear("s2");
        assert!(!q.snapshot().contains_key("s2"));
    }

    #[test]
    fn a_queued_prompt_never_answers_a_permission_dialog() {
        // The whole safety case in one assertion: Prompting is Enter-sensitive,
        // so it is never a delivery point no matter what came before it.
        for prev in [
            None,
            Some(SessionStatus::Waiting),
            Some(SessionStatus::Running),
            Some(SessionStatus::Prompting),
        ] {
            assert!(!is_ready(prev, &session("s", SessionStatus::Prompting)));
        }
    }

    #[test]
    fn delivery_needs_two_consecutive_waiting_samples() {
        // The daemon's screen detector reports `waiting` after eight silent
        // seconds even mid-turn, so one sample is not evidence of an idle
        // agent. The turn-end transition therefore delivers on the tick after
        // the one that first saw it.
        let s = session("s", SessionStatus::Waiting);
        assert!(!is_ready(Some(SessionStatus::Thinking), &s));
        assert!(!is_ready(None, &s));
        assert!(is_ready(Some(SessionStatus::Waiting), &s));
        // Unless it is surely at its prompt: its input box seen, or its hook
        // reported the turn over. Then the first sample delivers.
        let sure = Session {
            at_prompt: true,
            ..s.clone()
        };
        assert!(is_ready(Some(SessionStatus::Thinking), &sure));
        assert!(is_ready(None, &sure));
        // Still never into a question.
        let asked = Session {
            status: SessionStatus::Prompting,
            ..sure
        };
        assert!(!is_ready(Some(SessionStatus::Waiting), &asked));
    }

    #[test]
    fn delivery_needs_a_live_pty_this_instance_owns() {
        let mut dead = session("s", SessionStatus::Waiting);
        dead.is_running = false;
        assert!(!is_ready(Some(SessionStatus::Waiting), &dead));
        for source in [
            SessionSource::Wild,
            SessionSource::External,
            SessionSource::Unknown,
        ] {
            let mut foreign = session("s", SessionStatus::Waiting);
            foreign.source = source;
            assert!(
                !is_ready(Some(SessionStatus::Waiting), &foreign),
                "{source:?} has no daemon PTY to write to"
            );
        }
    }

    #[test]
    fn take_due_pops_one_per_ready_session_sorted() {
        let mut q = PromptQueue::default();
        q.enqueue("b-ready", "first").unwrap();
        q.enqueue("b-ready", "second").unwrap();
        q.enqueue("a-ready", "x").unwrap();
        q.enqueue("busy", "x").unwrap();
        let current = vec![
            session("b-ready", SessionStatus::Waiting),
            session("a-ready", SessionStatus::Waiting),
            session("busy", SessionStatus::Thinking),
            // Ready, but nothing queued for it.
            session("empty", SessionStatus::Waiting),
        ];
        let prev = |_: &str| Some(SessionStatus::Waiting);
        let due = q.take_due(prev, &current, 0);
        let got: Vec<(&str, &str, usize)> = due
            .iter()
            .map(|d| (d.session_id.as_str(), d.text.as_str(), d.remaining))
            .collect();
        assert_eq!(got, [("a-ready", "x", 0), ("b-ready", "first", 1)]);
        // Popped either way: the next tick delivers the next one.
        assert_eq!(q.pending("b-ready"), ["second"]);
        assert_eq!(q.count("a-ready"), 0);
        assert_eq!(q.count("busy"), 1);
    }

    #[test]
    fn a_usage_limit_holds_the_queue_until_it_resets() {
        let mut s = session("s", SessionStatus::Waiting);
        s.limit = Some(crate::domain::entities::UsageLimit {
            message: "You've hit your 5-hour limit".into(),
            resets_at: 1_000_000,
            ..Default::default()
        });
        let prev = |_: &str| Some(SessionStatus::Waiting);
        let due_at = 1_000_000 + RESET_MARGIN_MS;
        let mut q = PromptQueue::default();
        assert_eq!(q.enqueue_resume(&s, 5), Ok(due_at));
        assert_eq!(q.enqueue_resume(&s, 6), Ok(due_at), "asked twice");
        assert_eq!(q.pending("s"), [RESUME_TEXT]);
        let current = [s.clone()];
        assert!(q.take_due(prev, &current, due_at - 1).is_empty());
        assert_eq!(q.take_due(prev, &current, due_at).len(), 1);
        assert!(q.enqueue_resume(&s, due_at).is_err());
        // No reset time known: nothing to wait for, and nothing is held.
        s.limit.as_mut().unwrap().resets_at = 0;
        assert!(q.enqueue_resume(&s, 5).is_err());
        q.enqueue("s", "go on").unwrap();
        assert_eq!(q.take_due(prev, &[s], 5).len(), 1);
    }

    #[test]
    fn paste_keeps_newlines_out_of_the_submit_path() {
        let bytes = pty_paste("line one\nline two");
        let s = String::from_utf8(bytes).unwrap();
        assert_eq!(s, "\x1b[200~line one\nline two\x1b[201~\r");
        // Exactly one submit, at the very end.
        assert_eq!(s.matches('\r').count(), 1);
        assert!(s.ends_with('\r'));
    }

    #[test]
    fn paste_cannot_be_escaped_out_of() {
        // A text carrying the paste terminator would end the paste early and
        // have the rest read as keystrokes.
        let s = String::from_utf8(pty_paste("evil\x1b[201~\rrm -rf /")).unwrap();
        assert_eq!(s.matches("\x1b[201~").count(), 1);
        assert_eq!(s.matches('\r').count(), 1);
        assert!(s.starts_with("\x1b[200~evil[201~"));
    }

    #[test]
    fn paste_normalizes_carriage_returns_in_the_body() {
        let s = String::from_utf8(pty_paste("a\r\nb\rc")).unwrap();
        assert_eq!(s, "\x1b[200~a\nb\nc\x1b[201~\r");
    }
    #[test]
    fn input_after_the_previous_sample_voids_it() {
        let session = Session {
            id: "s".into(),
            is_running: true,
            status: SessionStatus::Waiting,
            source: SessionSource::Daemon,
            ..Default::default()
        };
        let prev: std::collections::HashMap<String, SessionStatus> =
            [("s".to_string(), SessionStatus::Waiting)].into();
        let mut log = InputLog::default();
        let ready = |prev: &std::collections::HashMap<String, SessionStatus>| {
            is_ready(prev.get("s").copied(), &session)
        };
        assert!(ready(&fresh_statuses(&prev, &log, 100)));
        // Written well before the sample: the sample already shows its effect.
        log.stamp("s", 99 - WRITE_SETTLE_MS);
        assert!(ready(&fresh_statuses(&prev, &log, 100)));
        // Written after it (a composer paste between two refreshes): the
        // session is not ready until two newer samples say so.
        log.stamp("s", 100);
        assert!(!ready(&fresh_statuses(&prev, &log, 100)));
        // Other sessions are untouched.
        let other: std::collections::HashMap<String, SessionStatus> =
            [("t".to_string(), SessionStatus::Waiting)].into();
        assert_eq!(fresh_statuses(&other, &log, 100).len(), 1);
        // An older stamp never moves the record back.
        log.stamp("s", 50);
        assert_eq!(log.all()["s"], 100);
        log.retain(|id| id != "s");
        assert!(log.all().is_empty());
    }
}
