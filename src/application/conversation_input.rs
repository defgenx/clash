//! Prompting a session from the Conversation view: what happens to the text.
//!
//! The decision is pure — the session's status, whether its PTY lives, who
//! owns that PTY, the agent and what is already queued — and the caller only
//! carries it out (`docs/gui.md` → *Conversation and subagents*). The delivery
//! rules themselves are `prompt_queue`'s: a prompt never answers a question on
//! screen, and a queued one waits for an idle session.

use crate::application::agent_console::console;
use crate::application::prompt_queue;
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
}

/// What to do with a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// Write it to the PTY now (a bracketed paste, then Enter).
    Paste,
    /// Queue it; the prompt queue delivers it once the session is idle.
    Queue,
    /// Start the stashed session, then queue it.
    Start,
}

impl Plan {
    /// The wire word for what the caller did, given it carried the plan out.
    pub fn outcome(self) -> &'static str {
        match self {
            Self::Paste => "sent",
            Self::Queue => "queued",
            Self::Start => "started",
        }
    }
}

/// Why a message was refused. Each reason leads with a machine prefix the
/// frontend matches on.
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
}

impl Refusal {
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
            Self::Busy => {
                "busy: this agent takes no input while it works, queue the message instead".into()
            }
            Self::Foreign => "foreign: this session runs outside clash, take it over first".into(),
        }
    }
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
/// for it.
pub fn decide(session: &Session, queued: usize, when: When) -> Result<Plan, Refusal> {
    if !session.is_running {
        return Ok(Plan::Start);
    }
    if session.source != SessionSource::Daemon {
        return Err(Refusal::Foreign);
    }
    match session.status {
        SessionStatus::Prompting => Err(Refusal::Prompting),
        // Behind what is already queued, so messages keep the order typed.
        SessionStatus::Waiting if queued > 0 && when == When::Auto => Ok(Plan::Queue),
        SessionStatus::Waiting => Ok(Plan::Paste),
        SessionStatus::Running | SessionStatus::Thinking if when == When::Now => {
            if console(session.agent).interjects() {
                Ok(Plan::Paste)
            } else {
                Err(Refusal::Busy)
            }
        }
        _ if when == When::Now => Err(Refusal::Busy),
        _ => Ok(Plan::Queue),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    const ALL_AGENTS: [AgentKind; 3] = [AgentKind::Claude, AgentKind::Omp, AgentKind::Hermes];

    #[test]
    fn an_idle_session_takes_the_message_now() {
        for agent in ALL_AGENTS {
            let s = session(SessionStatus::Waiting, agent);
            assert_eq!(decide(&s, 0, When::Auto), Ok(Plan::Paste));
            assert_eq!(decide(&s, 0, When::Now), Ok(Plan::Paste));
        }
    }

    #[test]
    fn a_working_session_queues_the_message() {
        for agent in ALL_AGENTS {
            for status in [
                SessionStatus::Starting,
                SessionStatus::Running,
                SessionStatus::Thinking,
            ] {
                assert_eq!(
                    decide(&session(status, agent), 0, When::Auto),
                    Ok(Plan::Queue),
                    "{agent:?} {status:?}"
                );
            }
        }
    }

    #[test]
    fn typing_mid_turn_is_claude_codes_alone() {
        for status in [SessionStatus::Running, SessionStatus::Thinking] {
            assert_eq!(
                decide(&session(status, AgentKind::Claude), 0, When::Now),
                Ok(Plan::Paste)
            );
            for agent in [AgentKind::Omp, AgentKind::Hermes] {
                assert_eq!(
                    decide(&session(status, agent), 0, When::Now),
                    Err(Refusal::Busy)
                );
            }
        }
        // A session still starting has no prompt to type into.
        assert_eq!(
            decide(
                &session(SessionStatus::Starting, AgentKind::Claude),
                0,
                When::Now
            ),
            Err(Refusal::Busy)
        );
    }

    #[test]
    fn a_question_on_screen_is_never_answered_by_a_message() {
        for agent in ALL_AGENTS {
            for when in [When::Auto, When::Now] {
                assert_eq!(
                    decide(&session(SessionStatus::Prompting, agent), 0, when),
                    Err(Refusal::Prompting)
                );
            }
        }
    }

    #[test]
    fn a_message_never_jumps_the_queue() {
        let s = session(SessionStatus::Waiting, AgentKind::Claude);
        assert_eq!(decide(&s, 2, When::Auto), Ok(Plan::Queue));
        // `now` is the explicit way past it.
        assert_eq!(decide(&s, 2, When::Now), Ok(Plan::Paste));
    }

    #[test]
    fn a_stashed_session_is_started_then_queued() {
        for agent in ALL_AGENTS {
            for status in ALL_STATUSES {
                let mut s = session(status, agent);
                s.is_running = false;
                for when in [When::Auto, When::Now] {
                    assert_eq!(decide(&s, 0, when), Ok(Plan::Start), "{status:?}");
                }
            }
        }
    }

    #[test]
    fn a_process_clash_did_not_start_has_no_pty_to_write_to() {
        for source in [
            SessionSource::Wild,
            SessionSource::External,
            SessionSource::Unknown,
        ] {
            let mut s = session(SessionStatus::Waiting, AgentKind::Claude);
            s.source = source;
            assert_eq!(decide(&s, 0, When::Auto), Err(Refusal::Foreign));
        }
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
    fn every_refusal_leads_with_its_machine_prefix() {
        for (r, prefix) in [
            (Refusal::Empty, "empty:"),
            (Refusal::TooLong, "too-long:"),
            (Refusal::Prompting, "prompting:"),
            (Refusal::Busy, "busy:"),
            (Refusal::Foreign, "foreign:"),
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
        assert_eq!(Plan::Queue.outcome(), "queued");
        assert_eq!(Plan::Start.outcome(), "started");
    }
}
