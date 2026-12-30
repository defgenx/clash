//! Prompting a session from the Conversation view: what happens to the text.
//!
//! The decision is pure — the session's status, whether its PTY lives, who
//! owns that PTY, the agent and what is already queued — and the caller only
//! carries it out (`docs/gui.md` → *Conversation and subagents*). The delivery
//! rules themselves are `prompt_queue`'s: a prompt never answers a question on
//! screen, and a queued one waits for an idle session.

use crate::application::agent_console::{console, Interjection, PanelShape};
use crate::application::prompt_queue;
use crate::application::remote::{actable, box_title, key_bytes, titled_box, ScreenPrompt};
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

/// Whether `text` is one of the console's own commands (`/usage`, `/model
/// opus`): answered by the CLI, never by the agent.
pub fn console_command(text: &str, agent: crate::domain::entities::AgentKind) -> bool {
    let Some(rest) = text.trim_start().strip_prefix('/') else {
        return false;
    };
    let name = rest.split_whitespace().next().unwrap_or("");
    !name.is_empty() && console(agent).builtins().iter().any(|(n, _)| *n == name)
}

/// A console command meant to wait for a working agent goes in now instead,
/// where the console runs its commands mid-turn (`commands_mid_turn`): the
/// CLI answers it at once, as it does in its terminal, and it never reaches
/// the agent. Its model and effort switches count, listed or not.
pub fn hurry(plan: Plan, session: &Session, text: &str) -> Plan {
    let working = matches!(
        session.status,
        SessionStatus::Running | SessionStatus::Thinking
    );
    let c = console(session.agent);
    if plan != Plan::Queue || !working || !c.commands_mid_turn() {
        return plan;
    }
    let name = text
        .trim_start()
        .strip_prefix('/')
        .and_then(|r| r.split_whitespace().next())
        .unwrap_or("");
    let switch = c.model_switch().is_some_and(|m| m.command == name)
        || c.effort_switch().is_some_and(|e| e.command == name);
    if !(switch || console_command(text, session.agent)) {
        return plan;
    }
    match c.interjection() {
        Interjection::Typed => Plan::Interject,
        _ => Plan::Paste,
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

/// The bytes a key `press` writes: the key's own, after the one that leaves
/// a typed option when the cursor is in one (a digit is text there).
pub fn key_writes(key: &str, live: Option<&ScreenPrompt>) -> Vec<Vec<u8>> {
    let digit = key.len() == 1 && key.bytes().all(|b| b.is_ascii_digit());
    if let Some(p) = live.filter(|p| digit && p.walk) {
        let at = p.choices.iter().position(|c| c.key == key);
        let mut writes = at.map(|at| walk_to(p, at)).unwrap_or_default();
        // Enter answers with the whole list; Space ticks one option.
        let ticks = at.is_some_and(|at| p.choices[at].checked.is_some());
        writes.push(if ticks { b" " } else { b"\r" }.to_vec());
        return writes;
    }
    let leave = digit && live.is_some_and(|p| p.editing);
    leave
        .then_some("up")
        .into_iter()
        .chain([key])
        .filter_map(key_bytes)
        .map(<[u8]>::to_vec)
        .collect()
}

/// The keys that move the cursor of a dialog to its option `at`.
fn walk_to(live: &ScreenPrompt, at: usize) -> Vec<Vec<u8>> {
    let from = live.cursor.unwrap_or(0);
    let (key, n) = if from > at {
        ("up", from - at)
    } else {
        ("down", at - from)
    };
    let key = key_bytes(key).unwrap_or_default();
    vec![key.to_vec(); n]
}

/// What the question card asks of a dialog beyond picking a numbered option.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum DialogOp {
    /// Fill the option that takes typed text, and confirm it.
    Type { key: String, text: String },
    /// Confirm a checkbox list: its `Submit` / `Next` row.
    Submit,
    /// The dialog's previous question.
    Back,
    /// The dialog's next question, or its review step.
    Next,
}

/// The longest typed answer: one line.
pub const MAX_ANSWER_CHARS: usize = 2000;

/// A typed answer as it is written: one line, no control bytes.
fn answer_line(text: &str) -> String {
    let line: String = prompt_queue::sanitize(text)
        .chars()
        .map(|c| if c == '\n' || c == '\t' { ' ' } else { c })
        .take(MAX_ANSWER_CHARS)
        .collect();
    line.trim().to_string()
}

/// The writes that carry out `op` on the dialog on screen, in order (the
/// caller leaves a moment between them: the dialog reads one key at a time).
/// Like a digit, an op acts only on the dialog the card showed.
pub fn dialog_plan(
    session: &Session,
    op: &DialogOp,
    live: Option<&ScreenPrompt>,
    shown: Option<&ScreenPrompt>,
) -> Result<Vec<Vec<u8>>, Refusal> {
    on_pty(session)?;
    let live = match (live, shown) {
        (Some(live), Some(shown)) if live == shown => live,
        _ => return Err(Refusal::ScreenChanged),
    };
    let key = |name: &str| key_bytes(name).map(<[u8]>::to_vec);
    let repeat = |name: &str, n: usize| std::iter::repeat_n(key(name), n).flatten();
    // A checkbox list Enter confirms from any row (`DialogShape::enter_confirms`).
    let enter_confirms = console(session.agent).dialog().enter_confirms.is_some()
        && live.choices.iter().any(|c| c.checked.is_some());
    // Keys are text while the cursor is in a typed option: step out first.
    let leave = repeat("up", usize::from(live.editing));
    let writes: Vec<Vec<u8>> = match op {
        DialogOp::Type { key: picked, text } => {
            let at = live
                .choices
                .iter()
                .position(|c| c.key == *picked && c.typed)
                .ok_or(Refusal::ScreenChanged)?;
            let line = answer_line(text);
            if line.is_empty() {
                return Err(Refusal::Empty);
            }
            if live.walk {
                // Typing ticks a checkbox; Enter would answer the whole list.
                let choice = &live.choices[at];
                let clear = (!choice.detail.is_empty()).then(|| b"\x15".to_vec());
                let done = choice.checked.is_none().then(|| key("enter")).flatten();
                return Ok(walk_to(live, at)
                    .into_iter()
                    .chain(clear)
                    .chain([line.into_bytes()])
                    .chain(done)
                    .collect());
            }
            // A ticked checkbox's digit would untick it. Where Enter
            // confirms the list, the option is ticked and Enter asks for its
            // text; elsewhere the cursor walks to it.
            let reach: Vec<Vec<u8>> = if enter_confirms {
                let tick = live.choices[at].checked != Some(true);
                tick.then(|| key(picked))
                    .flatten()
                    .into_iter()
                    .chain(key("enter"))
                    .collect()
            } else if live.choices[at].checked == Some(true) {
                let from = live.cursor.ok_or(Refusal::ScreenChanged)?;
                repeat("up", from.saturating_sub(at))
                    .chain(repeat("down", at.saturating_sub(from)))
                    .collect()
            } else {
                leave.chain(key(picked)).collect()
            };
            reach
                .into_iter()
                .chain([line.into_bytes()])
                .chain(key("enter"))
                .collect()
        }
        DialogOp::Submit if enter_confirms => leave.chain(key("enter")).collect(),
        DialogOp::Submit => {
            let from = live.cursor.filter(|_| live.action.is_some());
            let from = from.ok_or(Refusal::ScreenChanged)?;
            repeat("down", live.choices.len().saturating_sub(from))
                .chain(key("enter"))
                .collect()
        }
        DialogOp::Back | DialogOp::Next if !live.steps => return Err(Refusal::ScreenChanged),
        DialogOp::Back => leave.chain(key("left")).collect(),
        DialogOp::Next => leave.chain(key("right")).collect(),
    };
    Ok(writes)
}

/// A screen's lines as the Conversation view takes them: trailing spaces
/// gone, at most [`SCREEN_TEXT_LINES`] lines of [`SCREEN_TEXT_COLS`] characters.
pub fn screen_text(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .take(SCREEN_TEXT_LINES)
        .map(|l| l.trim_end().chars().take(SCREEN_TEXT_COLS).collect())
        .collect()
}

/// The panel a screen holds in place of the input box, or over it, told by
/// its console's `shape`, without the frame and the blank lines around it.
/// Empty when there is none. `lines` may lead with scrollback, for a panel
/// taller than the screen ([`panel_starts_above`]).
pub fn screen_panel(lines: &[String], shape: PanelShape) -> Vec<String> {
    let body = match shape {
        PanelShape::Ruled(rules) => {
            panel_rule_at(lines, rules).map(|at| screen_text(&lines[at + 1..]))
        }
        PanelShape::Boxed(sign) => boxed_panel(lines, sign).map(|rows| screen_text(&rows)),
    };
    let body = body.unwrap_or_default();
    let first = body.iter().position(|l| !l.trim().is_empty());
    let last = body.iter().rposition(|l| !l.trim().is_empty());
    match (first, last) {
        (Some(a), Some(b)) => body[a..=b].to_vec(),
        _ => Vec::new(),
    }
}

/// The last titled box when it is a panel: its title, then its rows.
fn boxed_panel(lines: &[String], sign: fn(&str) -> bool) -> Option<Vec<String>> {
    let (start, end) = titled_box(lines)?;
    let rows = lines[start + 1..end].iter().map(|l| {
        let row = l.trim_end();
        let row = row.strip_suffix('│').unwrap_or(row);
        row.trim_start().trim_start_matches(['│', '├']).trim_end()
    });
    let rows: Vec<&str> = rows.collect();
    let below: Vec<&String> = lines[end + 1..]
        .iter()
        .filter(|l| !l.trim().is_empty())
        .collect();
    let on_top = below
        .first()
        .is_some_and(|l| l.trim_start().starts_with(INPUT_RULES))
        && rows.iter().any(|r| sign(r.trim()));
    (below.is_empty() || on_top).then(|| {
        std::iter::once(box_title(&lines[start]))
            .chain(rows)
            .map(str::to_string)
            .collect()
    })
}

/// Whether the screen shows only the end of a panel: it says how to leave
/// one, and no rule is in sight. A box scrolls inside itself.
pub fn panel_starts_above(lines: &[String], shape: PanelShape) -> bool {
    let PanelShape::Ruled(rules) = shape else {
        return false;
    };
    !rules.is_empty()
        && !lines
            .iter()
            .any(|l| is_rule_of(l, rules) || is_rule_of(l, INPUT_RULES))
        && says_esc_leaves(lines)
}

/// Where the last panel's rule is. A rule the input box is drawn with too
/// starts a panel only when it does not close that box, and when the text
/// under it says Esc leaves.
fn panel_rule_at(lines: &[String], rules: &[char]) -> Option<usize> {
    let at = lines
        .iter()
        .rposition(|l| is_rule_of(l, rules) || is_rule_of(l, INPUT_RULES))?;
    if !is_rule_of(&lines[at], INPUT_RULES) {
        return Some(at);
    }
    let shared = is_rule_of(&lines[at], rules);
    (shared && !closes_input_box(lines, at) && says_esc_leaves(&lines[at + 1..])).then_some(at)
}

/// A line that is nothing but a full-width rule of one of `chars`.
fn is_rule_of(line: &str, chars: &[char]) -> bool {
    let t = line.trim();
    t.chars().count() >= PANEL_RULE_MIN && t.chars().all(|c| chars.contains(&c))
}

/// Whether the rule at `at` is an input box's lower one: the nearest rule
/// above it, which may carry a label, has the prompt right under it.
fn closes_input_box(lines: &[String], at: usize) -> bool {
    let edge = |l: &String| {
        let t = l.trim();
        t.chars()
            .take(2)
            .filter(|c| INPUT_RULES.contains(c))
            .count()
            == 2
            && t.ends_with(INPUT_RULES)
    };
    let top = lines[..at].iter().rposition(edge);
    top.is_some_and(|top| text_col(&lines[top + 1]).is_some())
}

/// The column an input box's text starts at, on its first line: past the
/// prompt and a space. Another mark may stand before the prompt (`☤ ❯ `).
fn text_col(line: &str) -> Option<usize> {
    let at = line
        .chars()
        .take(PROMPT_COLS)
        .position(|c| INPUT_PROMPTS.contains(&c))?;
    (at == 0 || line.chars().nth(at - 1) == Some(' ')).then_some(at + 2)
}

/// The text in the input box of a screen (`rows`, one per row), typed and not
/// sent. The grey example an empty box shows reads the same without its
/// colour, but leaves the cursor (row, column) at the box's start.
pub fn input_draft(rows: &[String], cursor: (u16, u16)) -> Option<String> {
    let at = (usize::from(cursor.0), usize::from(cursor.1));
    let bottom = (1..rows.len())
        .rev()
        .find(|&i| is_rule_of(&rows[i], INPUT_RULES) && closes_input_box(rows, i))?;
    let (top, col) = rows[..bottom]
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, l)| Some((i, text_col(l)?)))?;
    if !(top..bottom).contains(&at.0) || at == (top, col) {
        return None;
    }
    // Further lines are indented to the text, or not at all.
    let further = rows[top + 1..bottom].iter().map(|l| {
        let margin = l.chars().take_while(|c| *c == ' ').count().min(col);
        l.chars().skip(margin).collect::<String>()
    });
    let lines: Vec<String> = std::iter::once(rows[top].chars().skip(col).collect())
        .chain(further)
        .map(|l: String| l.trim_end().to_string())
        .collect();
    // A last line left empty counts: a key that removes it did something.
    lines
        .iter()
        .any(|l| !l.trim().is_empty())
        .then(|| lines.join("\n"))
}

/// Whether the last lines say Esc leaves what is shown (`esc to close`), the
/// words possibly wrapped. `esc to interrupt` is a turn at work.
fn says_esc_leaves(lines: &[String]) -> bool {
    let shown: Vec<&str> = lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    let foot = shown[shown.len().saturating_sub(PANEL_FOOT_LINES)..]
        .join(" ")
        .to_lowercase();
    foot.split("esc to ")
        .skip(1)
        .any(|what| !what.starts_with("interrupt"))
}

/// How far above the screen a panel is looked for, in rows.
pub const PANEL_ROWS_ABOVE: usize = SCREEN_TEXT_LINES;
/// The rules an input box is drawn between, and what its first line starts
/// with (`!`: a shell command).
const INPUT_RULES: &[char] = &['─', '━'];
const INPUT_PROMPTS: &[char] = &['❯', '!'];
/// The columns a prompt is looked for in.
const PROMPT_COLS: usize = 3;
/// Lines at a panel's end that may say how to leave it.
const PANEL_FOOT_LINES: usize = 4;
const PANEL_RULE_MIN: usize = 20;
const SCREEN_TEXT_LINES: usize = 200;
const SCREEN_TEXT_COLS: usize = 400;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_is_told_from_an_empty_boxs_example_by_the_cursor() {
        let rule = "─".repeat(60);
        let screen = |body: &[&str]| -> Vec<String> {
            let mut rows = vec!["● Done.".to_string(), rule.clone()];
            rows.extend(body.iter().map(|l| l.to_string()));
            rows.extend([rule.clone(), "  ⏵⏵ auto mode on".to_string()]);
            rows
        };
        let example = screen(&["❯ Try \"fix the types\""]);
        assert_eq!(input_draft(&example, (2, 2)), None);
        assert_eq!(input_draft(&screen(&["❯ "]), (2, 2)), None);
        assert_eq!(
            input_draft(&screen(&["❯ my draft"]), (2, 10)).as_deref(),
            Some("my draft")
        );
        assert_eq!(
            input_draft(&screen(&["❯ one", "  two"]), (3, 5)).as_deref(),
            Some("one\ntwo")
        );
        // Its last line emptied: the line break is still there to remove.
        assert_eq!(
            input_draft(&screen(&["❯ one", "  "]), (3, 2)).as_deref(),
            Some("one\n")
        );
        // Hermes draws a mark before the prompt while it works, and no margin
        // on further lines.
        let hint = screen(&["☤ ❯ type to redirect this turn"]);
        assert_eq!(input_draft(&hint, (2, 4)), None);
        assert_eq!(
            input_draft(&screen(&["☤ ❯ one", "two"]), (3, 3)).as_deref(),
            Some("one\ntwo")
        );
        // The cursor is elsewhere, or no box is on screen (a panel, a dialog).
        assert_eq!(input_draft(&screen(&["❯ my draft"]), (5, 0)), None);
        assert_eq!(input_draft(&["❯ 1. Yes".to_string()], (0, 4)), None);
    }

    /// Claude Code's question dialog, as `screen_prompt` reads it.
    fn dialog(multi: bool) -> ScreenPrompt {
        let choice = |key: &str, label: &str, typed: bool| PromptChoice {
            key: key.into(),
            label: label.into(),
            checked: multi.then_some(false),
            typed,
            ..PromptChoice::default()
        };
        ScreenPrompt {
            question: Some("Which fruits do you like?".into()),
            choices: vec![
                choice("1", "Apple", false),
                choice("2", "Pear", false),
                choice("3", "Type something else", true),
            ],
            cursor: Some(0),
            action: multi.then(|| "Submit".to_string()),
            ..ScreenPrompt::default()
        }
    }

    fn typed(text: &str) -> DialogOp {
        DialogOp::Type {
            key: "3".into(),
            text: text.into(),
        }
    }

    fn written(op: &DialogOp, live: &ScreenPrompt) -> Result<Vec<String>, Refusal> {
        let s = session(SessionStatus::Prompting, AgentKind::Claude);
        dialog_plan(&s, op, Some(live), Some(live)).map(|keys| {
            keys.iter()
                .map(|k| String::from_utf8_lossy(k).replace('\x1b', "^"))
                .collect()
        })
    }

    #[test]
    fn a_typed_answer_picks_its_option_types_one_line_and_confirms() {
        let got = written(&typed("Kiwi\nand \x1b[201~plum"), &dialog(false)).unwrap();
        assert_eq!(got, ["3", "Kiwi and [201~plum", "\r"]);
        assert_eq!(written(&typed("  "), &dialog(false)), Err(Refusal::Empty));
        let not_typed = DialogOp::Type {
            key: "1".into(),
            text: "x".into(),
        };
        assert_eq!(
            written(&not_typed, &dialog(false)),
            Err(Refusal::ScreenChanged)
        );
    }

    /// Its digit would untick a ticked option, and is text inside one.
    #[test]
    fn a_typed_answer_never_unticks_its_option() {
        let mut live = dialog(true);
        live.choices[2].checked = Some(true);
        assert_eq!(
            written(&typed("Kiwi"), &live).unwrap(),
            ["^[B", "^[B", "Kiwi", "\r"]
        );
        live.cursor = Some(2);
        live.editing = true;
        assert_eq!(written(&typed("Kiwi"), &live).unwrap(), ["Kiwi", "\r"]);
        let mut single = dialog(false);
        single.cursor = Some(2);
        single.editing = true;
        assert_eq!(
            written(&typed("Kiwi"), &single).unwrap(),
            ["^[A", "3", "Kiwi", "\r"]
        );
    }

    #[test]
    fn a_checkbox_list_is_confirmed_on_its_own_row() {
        let mut live = dialog(true);
        assert_eq!(
            written(&DialogOp::Submit, &live).unwrap(),
            ["^[B", "^[B", "^[B", "\r"]
        );
        live.cursor = Some(3);
        assert_eq!(written(&DialogOp::Submit, &live).unwrap(), ["\r"]);
        assert_eq!(
            written(&DialogOp::Submit, &dialog(false)),
            Err(Refusal::ScreenChanged)
        );
    }

    /// Hermes confirms a checkbox list with Enter from any row, and asks for
    /// its "Other" text once that row is ticked and Enter pressed.
    #[test]
    fn a_hermes_checkbox_list_is_confirmed_by_enter() {
        let s = session(SessionStatus::Prompting, AgentKind::Hermes);
        let keys = |op: &DialogOp, live: &ScreenPrompt| {
            dialog_plan(&s, op, Some(live), Some(live)).map(|keys| {
                keys.iter()
                    .map(|k| String::from_utf8_lossy(k).replace('\x1b', "^"))
                    .collect::<Vec<_>>()
            })
        };
        let mut live = dialog(true);
        assert_eq!(keys(&DialogOp::Submit, &live).unwrap(), ["\r"]);
        assert_eq!(
            keys(&typed("Kiwi"), &live).unwrap(),
            ["3", "\r", "Kiwi", "\r"]
        );
        live.choices[2].checked = Some(true);
        assert_eq!(keys(&typed("Kiwi"), &live).unwrap(), ["\r", "Kiwi", "\r"]);
        // A single choice's "Other" takes its text after its digit.
        assert_eq!(
            keys(&typed("Kiwi"), &dialog(false)).unwrap(),
            ["3", "Kiwi", "\r"]
        );
    }

    #[test]
    fn a_dialog_steps_only_between_its_own_questions_and_only_as_shown() {
        let mut live = dialog(false);
        assert_eq!(written(&DialogOp::Next, &live), Err(Refusal::ScreenChanged));
        live.steps = true;
        assert_eq!(written(&DialogOp::Next, &live).unwrap(), ["^[C"]);
        live.editing = true;
        assert_eq!(written(&DialogOp::Back, &live).unwrap(), ["^[A", "^[D"]);
        let s = session(SessionStatus::Prompting, AgentKind::Claude);
        let other = dialog(true);
        assert_eq!(
            dialog_plan(&s, &DialogOp::Next, Some(&live), Some(&other)),
            Err(Refusal::ScreenChanged)
        );
        assert_eq!(
            dialog_plan(&s, &DialogOp::Next, None, Some(&live)),
            Err(Refusal::ScreenChanged)
        );
    }

    /// OMP's options carry no number: the cursor goes to them.
    #[test]
    fn a_list_without_numbers_is_walked() {
        let s = session(SessionStatus::Prompting, AgentKind::Omp);
        let shown = |keys: Vec<Vec<u8>>| -> Vec<String> {
            keys.iter()
                .map(|k| String::from_utf8_lossy(k).replace('\x1b', "^"))
                .collect()
        };
        let op = |op: &DialogOp, live: &ScreenPrompt| {
            shown(dialog_plan(&s, op, Some(live), Some(live)).unwrap())
        };
        let mut live = dialog(false);
        live.walk = true;
        live.cursor = Some(1);
        assert_eq!(shown(key_writes("1", Some(&live))), ["^[A", "\r"]);
        assert_eq!(shown(key_writes("2", Some(&live))), ["\r"]);
        assert_eq!(op(&typed("Kiwi"), &live), ["^[B", "Kiwi", "\r"]);
        live.choices[2].detail = "Fig".into();
        assert_eq!(op(&typed("Kiwi"), &live), ["^[B", "\u{15}", "Kiwi", "\r"]);
        let mut many = dialog(true);
        many.walk = true;
        assert_eq!(shown(key_writes("2", Some(&many))), ["^[B", " "]);
        assert_eq!(op(&typed("Kiwi"), &many), ["^[B", "^[B", "Kiwi"]);
        assert_eq!(op(&DialogOp::Submit, &many), ["^[B", "^[B", "^[B", "\r"]);
        // Only the confirming row is left.
        many.choices.clear();
        assert_eq!(op(&DialogOp::Submit, &many), ["\r"]);
    }

    #[test]
    fn a_digit_leaves_a_typed_option_before_it_answers() {
        let mut live = dialog(false);
        assert_eq!(key_writes("2", Some(&live)), [b"2".to_vec()]);
        live.editing = true;
        assert_eq!(
            key_writes("2", Some(&live)),
            [b"\x1b[A".to_vec(), b"2".to_vec()]
        );
        assert_eq!(key_writes("esc", Some(&live)), [b"\x1b".to_vec()]);
    }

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
    use crate::application::harness::ALL;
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
                    ..PromptChoice::default()
                })
                .collect(),
            about: "Bash command\ncargo test".into(),
            ..ScreenPrompt::default()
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
            assert!(console(agent).interjection().is_taken(), "{agent:?}");
            for status in [SessionStatus::Running, SessionStatus::Thinking] {
                assert_eq!(
                    decide(&session(status, agent), None, 0, When::Now),
                    Ok(Plan::Interject),
                    "{agent:?} {status:?}"
                );
            }
        }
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

    #[test]
    fn a_screen_s_text_is_trimmed_and_bounded() {
        let mut lines = vec!["  usage  ".to_string(), "x".repeat(900)];
        lines.extend((0..400).map(|i| i.to_string()));
        let text = screen_text(&lines);
        assert_eq!(text.len(), SCREEN_TEXT_LINES);
        assert_eq!(text[0], "  usage");
        assert_eq!(text[1].chars().count(), SCREEN_TEXT_COLS);
    }

    #[test]
    fn a_panel_is_what_stands_under_the_last_rule() {
        let rule = "▔".repeat(60);
        let screen: Vec<String> = [
            "❯ /model",
            "  ⎿  Kept model as Fable 5.2",
            "",
            rule.as_str(),
            "  Settings  Status   Config   Usage   Stats   ",
            "",
            "  Current session",
            "  ████    8% used",
            "",
        ]
        .iter()
        .map(|l| l.to_string())
        .collect();
        assert_eq!(
            screen_panel(&screen, PanelShape::Ruled(&['▔'])),
            [
                "  Settings  Status   Config   Usage   Stats",
                "",
                "  Current session",
                "  ████    8% used"
            ]
        );
        // The input box's rule is another character; a short run is no rule.
        let idle: Vec<String> =
            ["─".repeat(60), "❯ ".into(), "─".repeat(60), "▔▔▔ x".into()].to_vec();
        assert!(screen_panel(&idle, PanelShape::Ruled(&['▔'])).is_empty());
        assert!(screen_panel(&screen, PanelShape::Ruled(&[])).is_empty());
        assert!(screen_panel(&[rule], PanelShape::Ruled(&['▔'])).is_empty());
    }

    #[test]
    fn a_panel_under_the_input_boxs_own_rule_is_told_from_the_box() {
        let own = |lines: &[&str]| lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        let rules = PanelShape::Ruled(&['▔', '─']);
        let rule = "─".repeat(60);
        let label = format!("{} my-name ──", "─".repeat(48));
        let open = own(&[
            "❯ /config",
            &rule,
            "  Settings",
            "  ❯ Theme",
            "  esc to go back",
        ]);
        assert_eq!(
            screen_panel(&open, rules),
            ["  Settings", "  ❯ Theme", "  esc to go back"]
        );
        // The input box, whatever is in it, over it or under it.
        for (top, typed) in [(&rule, "❯ "), (&label, "❯ a"), (&rule, "! ls")] {
            let idle = own(&[
                "● Done",
                top,
                typed,
                "  more",
                &rule,
                "  press esc to close it",
            ]);
            assert!(screen_panel(&idle, rules).is_empty(), "{typed}");
        }
        // Another full-screen view, and a turn at work, say nothing of leaving.
        for foot in [
            "  Showing detailed transcript",
            "  auto mode · esc to interrupt",
        ] {
            assert!(screen_panel(&own(&["text", &rule, foot]), rules).is_empty());
        }
    }

    #[test]
    fn a_boxed_panel_is_told_from_a_box_of_output() {
        let own = |lines: &[&str]| lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        let rule = "─".repeat(60);
        let of = |kind, screen: &[&str]| {
            let shape = crate::application::agent_console::console(kind)
                .panel()
                .unwrap();
            screen_panel(&own(screen), shape)
        };
        // In place of the input box, whatever it says.
        let session = ["text", "╭─ Session Info ─╮", "│ Model  GLM  │", "╰───╯", ""];
        assert_eq!(
            of(AgentKind::Omp, &session),
            ["Session Info", " Model  GLM"]
        );
        // Over it: only one that says Esc closes it.
        let jobs = |foot| ["╭─ Jobs ─╮", foot, "╰───╯", "", &rule, "❯ ", &rule];
        assert_eq!(
            of(AgentKind::Omp, &jobs("│ ⎋ to close │")),
            ["Jobs", " ⎋ to close"]
        );
        assert!(of(AgentKind::Omp, &jobs("│ done │")).is_empty());
        let picker = [
            "╭─ ⚙ Model Picker ─╮",
            "│ ❯ OpenRouter │",
            "╰───╯",
            &rule,
            "❯ ",
            &rule,
        ];
        assert_eq!(
            of(AgentKind::Hermes, &picker),
            ["⚙ Model Picker", " ❯ OpenRouter"]
        );
        assert!(of(AgentKind::Hermes, &jobs("│ done │")).is_empty());
    }

    #[test]
    fn a_panel_taller_than_the_screen_is_read_from_its_rule_above() {
        let own = |lines: &[&str]| lines.iter().map(|l| l.to_string()).collect::<Vec<_>>();
        let rules = PanelShape::Ruled(&['▔', '─']);
        let rule = "─".repeat(60);
        let above = own(&["❯ /usage", &rule, "  Usage", "  Current session"]);
        let screen = own(&["  8% used", "", "  f to fix · esc to", "  close", ""]);
        assert!(panel_starts_above(&screen, rules));
        assert_eq!(
            screen_panel(&[above.clone(), screen.clone()].concat(), rules),
            [
                "  Usage",
                "  Current session",
                "  8% used",
                "",
                "  f to fix · esc to",
                "  close"
            ]
        );
        // Closed: its first lines stay above, the input box is back.
        let idle = own(&["❯ /usage", &rule, "❯ ", &rule, "  auto mode on"]);
        assert!(!panel_starts_above(&idle, rules));
        assert!(screen_panel(&[above, idle].concat(), rules).is_empty());
        // Nothing to look for above.
        assert!(!panel_starts_above(&own(&["  some text", ""]), rules));
        assert!(!panel_starts_above(&screen, PanelShape::Ruled(&[])));
    }

    #[test]
    fn a_console_command_does_not_wait_for_a_working_agent() {
        use crate::domain::entities::AgentKind;
        assert!(console_command("/usage", AgentKind::Claude));
        assert!(console_command("  /model opus", AgentKind::Claude));
        assert!(!console_command("/clash-pr-review 12", AgentKind::Claude));
        assert!(!console_command("what does /usage say", AgentKind::Claude));
        assert!(!console_command("/", AgentKind::Claude));
        let on = |agent, status| Session {
            agent,
            status,
            is_running: true,
            ..Default::default()
        };
        let busy = on(AgentKind::Claude, SessionStatus::Thinking);
        assert_eq!(hurry(Plan::Queue, &busy, "/usage"), Plan::Interject);
        assert_eq!(hurry(Plan::Queue, &busy, "fix the test"), Plan::Queue);
        assert_eq!(hurry(Plan::Queue, &busy, "/clash-workflow x"), Plan::Queue);
        // Queued behind a question or at an idle prompt: the queue's to deliver.
        let idle = on(AgentKind::Claude, SessionStatus::Waiting);
        assert_eq!(hurry(Plan::Queue, &idle, "/usage"), Plan::Queue);
        let omp = on(AgentKind::Omp, SessionStatus::Thinking);
        for command in ["/effort high", "/model opus", "/usage"] {
            assert_eq!(hurry(Plan::Queue, &omp, command), Plan::Interject);
        }
        assert_eq!(hurry(Plan::Queue, &omp, "fix the test"), Plan::Queue);
        // A command goes in as it is, not through Hermes's `/steer`.
        let hermes = on(AgentKind::Hermes, SessionStatus::Thinking);
        assert_eq!(hurry(Plan::Queue, &hermes, "/reasoning high"), Plan::Paste);
        assert_eq!(hurry(Plan::Queue, &hermes, "fix the test"), Plan::Queue);
        for plan in [Plan::Paste, Plan::Start] {
            assert_eq!(hurry(plan, &busy, "/usage"), plan);
        }
    }
}
