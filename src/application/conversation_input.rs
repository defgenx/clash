//! Prompting a session from the Conversation view: what happens to the text.
//!
//! The decision is pure — the session's status, whether its PTY lives, who
//! owns that PTY, the agent and what is already queued — and the caller only
//! carries it out (`docs/gui.md` → *Conversation and subagents*). The delivery
//! rules themselves are `prompt_queue`'s: a prompt never answers a question on
//! screen, and a queued one waits for an idle session.

use crate::application::agent_console::console;
use crate::application::prompt_queue;
use crate::application::remote::{actable, ScreenPrompt};
use crate::domain::entities::{Session, SessionSource, SessionStatus};

/// The longest message the composer sends: a paste, not a file.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;

/// When the sender wants the text to land.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// Now if the session is at its prompt, else after it is idle.
    Auto,
    /// Now, even while the agent works (Claude Code takes typed input
    /// mid-turn).
    Now,
}

impl When {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "now" => Some(Self::Now),
            _ => None,
        }
    }

    /// Whether the message may land while the agent works, which a paired
    /// device may do only with `remote.control` on: that is typing into a
    /// turn in progress, where `Auto` only ever waits for an idle session.
    pub fn needs_control(self) -> bool {
        self == Self::Now
    }
}

/// What to do with a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// Write it to the PTY now (a bracketed paste, then Enter).
    Paste,
    /// Write it now while the agent works, in the form its console takes
    /// (`Interjection`).
    Interject,
    /// Queue it; the prompt queue delivers it once the session is idle.
    Queue,
    /// Start the stashed session, then queue it.
    Start,
}

impl Plan {
    /// The wire word for what the caller did, given it carried the plan out.
    pub fn outcome(self) -> &'static str {
        match self {
            Self::Paste | Self::Interject => "sent",
            Self::Queue => "queued",
            Self::Start => "started",
        }
    }

    /// Whether the plan writes into the PTY now.
    pub fn writes(self) -> bool {
        matches!(self, Self::Paste | Self::Interject)
    }

    /// Whether the plan puts the message on the queue.
    pub fn enqueues(self) -> bool {
        matches!(self, Self::Queue | Self::Start)
    }
}

/// Why a message or a key was refused. Each reason leads with a machine
/// prefix the frontend matches on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Empty,
    TooLong,
    /// A question is on screen: Enter would answer it.
    Prompting,
    /// The agent is working and takes no input mid-turn.
    Busy,
    /// The PTY belongs to a process clash did not start.
    Foreign,
    /// The session has no live PTY to press a key on.
    Stopped,
    /// `MAX_QUEUED` follow-ups already wait for the session.
    QueueFull,
    /// The question the key answers is not the one on screen any more.
    ScreenChanged,
    /// The stop key was pressed a moment ago and a second press does more
    /// than stop (`AgentConsole::stop_guard_ms`).
    StopAgain,
    /// The GUI does not list the session.
    Unknown,
}

impl Refusal {
    const ALL: [Self; 10] = [
        Self::Empty,
        Self::TooLong,
        Self::Prompting,
        Self::Busy,
        Self::Foreign,
        Self::Stopped,
        Self::QueueFull,
        Self::ScreenChanged,
        Self::StopAgain,
        Self::Unknown,
    ];

    pub fn message(self) -> String {
        match self {
            Self::Empty => "empty: nothing to send".into(),
            Self::TooLong => format!(
                "too-long: a message is at most {} KB",
                MAX_TEXT_BYTES / 1024
            ),
            Self::Prompting => {
                "prompting: the session is asking a question, answer it first".into()
            }
            Self::Busy => "busy: the session cannot take this message now".into(),
            Self::Foreign => "foreign: this session runs outside clash, take it over first".into(),
            Self::Stopped => "stopped: the session is not running".into(),
            Self::QueueFull => format!(
                "queue-full: {} follow-ups already wait for this session",
                prompt_queue::MAX_QUEUED
            ),
            Self::ScreenChanged => {
                "screen-changed: the session is no longer asking what the card shows".into()
            }
            Self::StopAgain => {
                "stop-again: a second press now would do more than stop, wait a moment".into()
            }
            Self::Unknown => "unknown: no such session".into(),
        }
    }
}

/// Whether `message` is one of [`Refusal::message`]'s: the caller's request
/// was understood and declined, rather than failing on the way.
pub fn is_refusal(message: &str) -> bool {
    Refusal::ALL.iter().any(|r| {
        let word = r.message();
        let prefix = word.split_once(':').map_or(word.as_str(), |(p, _)| p);
        message
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with(':'))
    })
}

/// The text as it will be sent: control bytes stripped, trimmed. The one
/// place a composer message is cleaned, shared with the queue (`sanitize`).
pub fn prepare(text: &str) -> Result<String, Refusal> {
    let clean = prompt_queue::sanitize(text);
    if clean.is_empty() {
        Err(Refusal::Empty)
    } else if clean.len() > MAX_TEXT_BYTES {
        Err(Refusal::TooLong)
    } else {
        Ok(clean)
    }
}

/// How `session` takes a message, with `queued` follow-ups already waiting
/// for it and `prev` its status at the previous refresh. A message is only
/// pasted at an idle session the queue itself would deliver to
/// (`prompt_queue::is_ready`) with nothing ahead of it; otherwise it waits.
pub fn decide(
    session: &Session,
    prev: Option<SessionStatus>,
    queued: usize,
    when: When,
) -> Result<Plan, Refusal> {
    if !actable(session) {
        return Err(Refusal::Foreign);
    }
    if !session.is_running {
        return Ok(Plan::Start);
    }
    if let Some(refusal) = off_pty(session) {
        return Err(refusal);
    }
    match (session.status, when) {
        (SessionStatus::Prompting, _) => Err(Refusal::Prompting),
        // Behind what is already queued, so messages keep the order typed.
        (SessionStatus::Waiting, When::Now) if queued > 0 => Ok(Plan::Queue),
        (SessionStatus::Waiting, When::Now) => Ok(Plan::Paste),
        (SessionStatus::Waiting, When::Auto) => {
            if queued == 0 && prompt_queue::is_ready(prev, session) {
                Ok(Plan::Paste)
            } else {
                Ok(Plan::Queue)
            }
        }
        (SessionStatus::Running | SessionStatus::Thinking, When::Now) => {
            if console(session.agent).interjection().is_taken() {
                Ok(Plan::Interject)
            } else {
                Err(Refusal::Busy)
            }
        }
        (_, When::Now) => Err(Refusal::Busy),
        (_, When::Auto) => Ok(Plan::Queue),
    }
}

/// The last check before a plan writes: the screen read just now, which is
/// fresher than the session list, must show no question (a dialog's shape,
/// `remote::screen_prompt`). A message sent as `auto` that meets one waits in
/// the queue, which delivers by status; one sent `now` is refused.
pub fn confirm_screen(plan: Plan, when: When, question_on_screen: bool) -> Result<Plan, Refusal> {
    match (plan.writes() && question_on_screen, when) {
        (false, _) => Ok(plan),
        (true, When::Auto) => Ok(Plan::Queue),
        (true, When::Now) => Err(Refusal::Prompting),
    }
}

/// Whether the queue has room for one more message for a session.
pub fn check_room(queued: usize) -> Result<(), Refusal> {
    if queued >= prompt_queue::MAX_QUEUED {
        Err(Refusal::QueueFull)
    } else {
        Ok(())
    }
}

/// Whether `session` has a PTY of this clash's to read and write.
pub fn on_pty(session: &Session) -> Result<(), Refusal> {
    if !actable(session) {
        Err(Refusal::Foreign)
    } else if !session.is_running {
        Err(Refusal::Stopped)
    } else {
        off_pty(session).map_or(Ok(()), Err)
    }
}

/// Why a running session has no PTY of this clash's to write to. A row whose
/// source is unknown is running only because the daemon did not answer this
/// refresh (a row nothing vouches for is not running): that passes, where a
/// process started outside clash stays foreign.
fn off_pty(session: &Session) -> Option<Refusal> {
    match session.source {
        SessionSource::Daemon => None,
        SessionSource::Unknown => Some(Refusal::Busy),
        _ => Some(Refusal::Foreign),
    }
}

/// Whether pressing `key` depends on the screen: every key but the one that
/// stops the agent, which is right whatever is shown.
pub fn reads_screen(session: &Session, key: &str) -> bool {
    key != console(session.agent).stop_key()
}

/// Whether to press `key` on `session`, given the question on its screen
/// read just now (`live`) and the one the card showed when the key was
/// chosen (`shown`). A digit answers a question and only that question; the
/// agent's stop key is allowed (but not twice within the console's guard
/// window, `since_stop_ms` after the last one); any other key (a mode cycle,
/// Enter) would answer or reconfigure an open question, so it waits for none.
pub fn key_plan(
    session: &Session,
    key: &str,
    live: Option<&ScreenPrompt>,
    shown: Option<&ScreenPrompt>,
    since_stop_ms: Option<u64>,
) -> Result<(), Refusal> {
    on_pty(session)?;
    if !reads_screen(session, key) {
        let guard = console(session.agent).stop_guard_ms();
        return match (guard, since_stop_ms) {
            (Some(window), Some(since)) if since < window => Err(Refusal::StopAgain),
            _ => Ok(()),
        };
    }
    if key.len() == 1 && key.bytes().all(|b| b.is_ascii_digit()) {
        return match (live, shown) {
            (Some(live), Some(shown))
                if live == shown && live.choices.iter().any(|c| c.key == key) =>
            {
                Ok(())
            }
            _ => Err(Refusal::ScreenChanged),
        };
    }
    if live.is_none() {
        Ok(())
    } else {
        Err(Refusal::Prompting)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refusal_is_recognised_and_nothing_else_is() {
        for r in Refusal::ALL {
            assert!(is_refusal(&r.message()), "{r:?}");
        }
        assert!(!is_refusal("daemon: connection reset"));
        assert!(!is_refusal("emptyish: x"));
        assert!(!is_refusal("unknown when: soon"));
    }

    #[test]
    fn only_interjecting_needs_control() {
        assert!(When::Now.needs_control());
        assert!(!When::Auto.needs_control());
    }
    use crate::application::agent_console::ALL;
    use crate::application::remote::PromptChoice;
    use crate::domain::entities::AgentKind;

    fn session(status: SessionStatus, agent: AgentKind) -> Session {
        Session {
            id: "s".into(),
            is_running: true,
            status,
            agent,
            source: SessionSource::Daemon,
            ..Default::default()
        }
    }

    const ALL_STATUSES: [SessionStatus; 8] = [
        SessionStatus::Stashed,
        SessionStatus::Starting,
        SessionStatus::Running,
        SessionStatus::Thinking,
        SessionStatus::Waiting,
        SessionStatus::Prompting,
        SessionStatus::Errored,
        SessionStatus::Done,
    ];
    const WAS_WAITING: Option<SessionStatus> = Some(SessionStatus::Waiting);

    fn question(labels: &[&str]) -> ScreenPrompt {
        ScreenPrompt {
            question: Some("Do you want to proceed?".into()),
            choices: labels
                .iter()
                .enumerate()
                .map(|(i, l)| PromptChoice {
                    key: (i + 1).to_string(),
                    label: (*l).into(),
                })
                .collect(),
            about: "Bash command\ncargo test".into(),
        }
    }

    #[test]
    fn an_idle_session_takes_the_message_now() {
        for agent in ALL {
            let s = session(SessionStatus::Waiting, agent);
            assert_eq!(decide(&s, WAS_WAITING, 0, When::Auto), Ok(Plan::Paste));
            assert_eq!(decide(&s, WAS_WAITING, 0, When::Now), Ok(Plan::Paste));
        }
    }

    #[test]
    fn a_session_idle_for_one_sample_only_queues_an_auto_message() {
        // One `Waiting` sample can land mid-turn: the queue's two-sample rule
        // applies to a message too, `now` being the explicit way past it.
        for prev in [
            None,
            Some(SessionStatus::Running),
            Some(SessionStatus::Thinking),
        ] {
            let s = session(SessionStatus::Waiting, AgentKind::Claude);
            assert_eq!(decide(&s, prev, 0, When::Auto), Ok(Plan::Queue), "{prev:?}");
            assert_eq!(decide(&s, prev, 0, When::Now), Ok(Plan::Paste), "{prev:?}");
        }
    }

    #[test]
    fn a_working_session_queues_the_message() {
        for agent in ALL {
            for status in [
                SessionStatus::Starting,
                SessionStatus::Running,
                SessionStatus::Thinking,
            ] {
                assert_eq!(
                    decide(&session(status, agent), WAS_WAITING, 0, When::Auto),
                    Ok(Plan::Queue),
                    "{agent:?} {status:?}"
                );
            }
        }
    }

    #[test]
    fn mid_turn_input_follows_the_consoles_interjection() {
        for agent in ALL {
            let takes = console(agent).interjection().is_taken();
            for status in [SessionStatus::Running, SessionStatus::Thinking] {
                assert_eq!(
                    decide(&session(status, agent), None, 0, When::Now),
                    if takes {
                        Ok(Plan::Interject)
                    } else {
                        Err(Refusal::Busy)
                    },
                    "{agent:?} {status:?}"
                );
            }
        }
        assert!(console(AgentKind::Claude).interjection().is_taken());
        assert!(console(AgentKind::Hermes).interjection().is_taken());
        assert!(!console(AgentKind::Omp).interjection().is_taken());
        // A session still starting has no prompt to type into.
        for agent in ALL {
            assert_eq!(
                decide(&session(SessionStatus::Starting, agent), None, 0, When::Now),
                Err(Refusal::Busy)
            );
        }
    }

    #[test]
    fn a_question_on_screen_is_never_answered_by_a_message() {
        for agent in ALL {
            for when in [When::Auto, When::Now] {
                assert_eq!(
                    decide(
                        &session(SessionStatus::Prompting, agent),
                        WAS_WAITING,
                        0,
                        when
                    ),
                    Err(Refusal::Prompting)
                );
            }
        }
        // The screen read just now overrules a list that is a poll old: an
        // `auto` message waits for the queue, a `now` one is refused.
        for plan in [Plan::Paste, Plan::Interject] {
            assert_eq!(
                confirm_screen(plan, When::Now, true),
                Err(Refusal::Prompting)
            );
            assert_eq!(confirm_screen(plan, When::Auto, true), Ok(Plan::Queue));
            assert_eq!(confirm_screen(plan, When::Now, false), Ok(plan));
            assert_eq!(confirm_screen(plan, When::Auto, false), Ok(plan));
        }
        for plan in [Plan::Queue, Plan::Start] {
            assert_eq!(confirm_screen(plan, When::Now, true), Ok(plan));
        }
    }

    #[test]
    fn a_message_never_jumps_the_queue() {
        let s = session(SessionStatus::Waiting, AgentKind::Claude);
        assert_eq!(decide(&s, WAS_WAITING, 2, When::Auto), Ok(Plan::Queue));
        // `now` is what Enter sends while the page still shows a turn that
        // has just ended: it keeps its place too.
        assert_eq!(decide(&s, WAS_WAITING, 2, When::Now), Ok(Plan::Queue));
        assert_eq!(decide(&s, WAS_WAITING, 0, When::Now), Ok(Plan::Paste));
    }

    #[test]
    fn a_stashed_session_is_started_then_queued() {
        for agent in ALL {
            for status in ALL_STATUSES {
                let mut s = session(status, agent);
                s.is_running = false;
                for when in [When::Auto, When::Now] {
                    assert_eq!(decide(&s, None, 0, when), Ok(Plan::Start), "{status:?}");
                }
            }
        }
    }

    #[test]
    fn a_process_clash_did_not_start_has_no_pty_to_write_to() {
        for source in [SessionSource::Wild, SessionSource::External] {
            let mut s = session(SessionStatus::Waiting, AgentKind::Claude);
            s.source = source;
            assert_eq!(
                decide(&s, WAS_WAITING, 0, When::Auto),
                Err(Refusal::Foreign)
            );
            assert_eq!(key_plan(&s, "esc", None, None, None), Err(Refusal::Foreign));
        }
    }

    /// A refresh the daemon did not answer leaves its sessions running with
    /// no source: nothing is written, and nobody is told to take them over.
    #[test]
    fn a_session_the_daemon_did_not_vouch_for_this_refresh_is_busy_not_foreign() {
        let mut s = session(SessionStatus::Waiting, AgentKind::Claude);
        s.source = SessionSource::Unknown;
        assert_eq!(decide(&s, WAS_WAITING, 0, When::Auto), Err(Refusal::Busy));
        assert_eq!(on_pty(&s), Err(Refusal::Busy));
    }

    #[test]
    fn a_full_queue_refuses_the_next_message() {
        assert_eq!(check_room(prompt_queue::MAX_QUEUED - 1), Ok(()));
        assert_eq!(
            check_room(prompt_queue::MAX_QUEUED),
            Err(Refusal::QueueFull)
        );
    }

    #[test]
    fn a_digit_answers_only_the_question_the_card_showed() {
        let s = session(SessionStatus::Prompting, AgentKind::Claude);
        let q = question(&["Yes", "Yes, and don't ask again", "No"]);
        assert_eq!(key_plan(&s, "2", Some(&q), Some(&q), None), Ok(()));
        // The same question and options about another command.
        let mut again = q.clone();
        again.about = "Bash command\nrm -rf target".into();
        assert_eq!(
            key_plan(&s, "1", Some(&again), Some(&q), None),
            Err(Refusal::ScreenChanged)
        );
        // The screen moved on to another question.
        let other = question(&["Allow", "Deny"]);
        assert_eq!(
            key_plan(&s, "2", Some(&other), Some(&q), None),
            Err(Refusal::ScreenChanged)
        );
        // No question any more, or none was shown: a digit would be typed
        // into the input box.
        assert_eq!(
            key_plan(&s, "1", None, Some(&q), None),
            Err(Refusal::ScreenChanged)
        );
        assert_eq!(
            key_plan(&s, "1", Some(&q), None, None),
            Err(Refusal::ScreenChanged)
        );
        // The shown question has no such option.
        assert_eq!(
            key_plan(&s, "5", Some(&q), Some(&q), None),
            Err(Refusal::ScreenChanged)
        );
    }

    #[test]
    fn no_other_key_is_pressed_on_an_open_question() {
        for agent in ALL {
            let s = session(SessionStatus::Prompting, agent);
            let q = question(&["Yes", "No"]);
            let stop = console(agent).stop_key();
            // Stopping is always allowed.
            assert_eq!(
                key_plan(&s, stop, Some(&q), None, None),
                Ok(()),
                "{agent:?}"
            );
            // Shift+Tab on Claude Code's edit dialog means "allow all edits".
            for key in ["shift-tab", "enter", "tab", "up"] {
                assert_eq!(
                    key_plan(&s, key, Some(&q), None, None),
                    Err(Refusal::Prompting),
                    "{agent:?} {key}"
                );
                assert_eq!(
                    key_plan(&s, key, None, None, None),
                    Ok(()),
                    "{agent:?} {key}"
                );
            }
        }
    }

    #[test]
    fn only_the_stop_key_ignores_the_screen() {
        let s = session(SessionStatus::Waiting, AgentKind::Hermes);
        assert!(!reads_screen(&s, "ctrl-c"));
        assert!(reads_screen(&s, "esc"));
        assert!(reads_screen(&s, "1"));
    }

    #[test]
    fn a_second_stop_inside_the_consoles_guard_window_is_refused() {
        for agent in ALL {
            let s = session(SessionStatus::Running, agent);
            let stop = console(agent).stop_key();
            let window = console(agent).stop_guard_ms();
            assert_eq!(key_plan(&s, stop, None, None, None), Ok(()), "{agent:?}");
            match window {
                // Hermes exits on a second Ctrl+C within two seconds.
                Some(ms) => {
                    assert_eq!(
                        key_plan(&s, stop, None, None, Some(ms - 1)),
                        Err(Refusal::StopAgain)
                    );
                    assert_eq!(key_plan(&s, stop, None, None, Some(ms)), Ok(()));
                }
                None => assert_eq!(key_plan(&s, stop, None, None, Some(1)), Ok(()), "{agent:?}"),
            }
        }
        assert_eq!(
            console(AgentKind::Hermes).stop_key(),
            "ctrl-c",
            "the guard is Hermes' double Ctrl+C"
        );
    }

    #[test]
    fn a_wild_row_is_never_acted_on() {
        let mut s = session(SessionStatus::Waiting, AgentKind::Claude);
        s.source = SessionSource::Wild;
        assert_eq!(on_pty(&s), Err(Refusal::Foreign));
        assert!(!actable(&s));
    }

    #[test]
    fn a_stopped_session_has_no_keys_to_press() {
        let mut s = session(SessionStatus::Waiting, AgentKind::Claude);
        s.is_running = false;
        assert_eq!(key_plan(&s, "esc", None, None, None), Err(Refusal::Stopped));
    }

    #[test]
    fn the_text_is_cleaned_once_and_bounded() {
        assert_eq!(prepare("  hello \x1b[201~ "), Ok("hello [201~".to_string()));
        assert_eq!(prepare("a\r\nb"), Ok("a\nb".to_string()));
        assert_eq!(prepare("  \u{1b} \n"), Err(Refusal::Empty));
        assert_eq!(
            prepare(&"x".repeat(MAX_TEXT_BYTES)).map(|t| t.len()),
            Ok(MAX_TEXT_BYTES)
        );
        assert_eq!(
            prepare(&"x".repeat(MAX_TEXT_BYTES + 1)),
            Err(Refusal::TooLong)
        );
    }

    #[test]
    fn c1_controls_cannot_end_the_paste_or_start_a_sequence() {
        // 8-bit CSI (U+009B) and ST (U+009C) are control characters too.
        let t = prepare("a\u{9b}201~b\u{9c}c\u{85}d").unwrap();
        assert_eq!(t, "a201~bcd");
        assert!(!t.chars().any(char::is_control));
    }

    #[test]
    fn every_refusal_leads_with_its_machine_prefix() {
        for (r, prefix) in [
            (Refusal::Empty, "empty:"),
            (Refusal::TooLong, "too-long:"),
            (Refusal::Prompting, "prompting:"),
            (Refusal::Busy, "busy:"),
            (Refusal::Foreign, "foreign:"),
            (Refusal::Stopped, "stopped:"),
            (Refusal::QueueFull, "queue-full:"),
            (Refusal::ScreenChanged, "screen-changed:"),
            (Refusal::StopAgain, "stop-again:"),
            (Refusal::Unknown, "unknown:"),
        ] {
            assert!(r.message().starts_with(prefix), "{r:?}");
        }
    }

    #[test]
    fn when_and_outcome_words() {
        assert_eq!(When::parse("auto"), Some(When::Auto));
        assert_eq!(When::parse("now"), Some(When::Now));
        assert_eq!(When::parse("later"), None);
        assert_eq!(Plan::Paste.outcome(), "sent");
        assert_eq!(Plan::Interject.outcome(), "sent");
        assert_eq!(Plan::Queue.outcome(), "queued");
        assert_eq!(Plan::Start.outcome(), "started");
        for plan in [Plan::Paste, Plan::Interject, Plan::Queue, Plan::Start] {
            assert_ne!(plan.writes(), plan.enqueues(), "{plan:?}");
        }
    }
}
