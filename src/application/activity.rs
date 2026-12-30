//! A session's runs from its transcript lines — what each prompt led to, in
//! words — and which keeper call each run answers. Pure: the IO is
//! `infrastructure::activity`. Contract: `docs/keepers.md` → *Following a
//! keeper*.

use crate::application::keeper_report::{self, Seen, MAX_OUTPUT};
use crate::application::time_words::epoch_ms;
use crate::domain::activity::{AgentSummary, Picture, Run, RunEnd, Step, Todo, Waiting};
use crate::domain::keeper::{Call, CallState};
use serde_json::Value;
use std::collections::HashSet;

/// Steps kept per run (the newest); older ones are counted in `skipped`.
pub const MAX_STEPS: usize = 80;
/// Runs kept per session (the newest).
pub const MAX_RUNS: usize = 12;
const MAX_ANSWER: usize = 4000;
const MAX_PROMPT: usize = 1200;
const MAX_WHAT: usize = 160;
const MAX_FILES: usize = 30;
/// Pictures kept per prompt and per tool call.
const MAX_PICTURES: usize = 12;
/// The picture types a page shows; any other is left out.
const SHOWN_PICTURES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// How much of a transcript a parse keeps.
#[derive(Debug, Clone, Copy)]
struct Caps {
    steps: usize,
    prompt: usize,
    answer: usize,
    /// Each text the agent wrote, whole, in its step's `detail`; 0 keeps the
    /// first line only.
    said: usize,
    /// Tool call ids on steps.
    ids: bool,
    /// A slash command that printed something is a turn of its own.
    local: bool,
    /// The pictures of prompts and tool results, by reference.
    pictures: bool,
}

/// A keeper's or a teammate's runs: enough to follow it.
const RUN_CAPS: Caps = Caps {
    steps: MAX_STEPS,
    prompt: MAX_PROMPT,
    answer: MAX_ANSWER,
    said: 0,
    ids: false,
    local: false,
    pictures: false,
};

/// A conversation read in full: past what anyone writes or a turn does, so
/// only a runaway line is ever cut.
const TRANSCRIPT_CAPS: Caps = Caps {
    steps: 10_000,
    prompt: 400_000,
    answer: 400_000,
    said: 400_000,
    ids: true,
    local: true,
    pictures: true,
};

/// Where paths are shortened from: the keeper's folder, the folder it works
/// in, and the user's home (`~`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Roots<'a> {
    pub home: &'a str,
    pub cwd: &'a str,
    pub user: &'a str,
}

/// The prompt of a run whose start is before the lines read.
const EARLIER_PROMPT: &str = "(an earlier prompt)";

/// Every run in `lines`, oldest first. Claude Code (`type: user|assistant`)
/// and OMP (`type: message`) transcripts both read; anything else is skipped.
pub fn parse_runs<'a>(lines: impl IntoIterator<Item = &'a str>, roots: &Roots) -> Vec<Run> {
    parse(lines, roots, false, RUN_CAPS)
}

/// [`parse_runs`] for a subagent's or a teammate's own transcript, whose
/// every line is a sidechain of its parent's conversation.
pub fn parse_agent_runs<'a>(lines: impl IntoIterator<Item = &'a str>, roots: &Roots) -> Vec<Run> {
    parse(lines, roots, true, RUN_CAPS)
}

/// Whose a transcript line of type `kind` is: Claude Code names it by the
/// line's type, OMP in the message. `None` for a line that is no message.
fn role_of<'a>(kind: &'a str, msg: &'a Value) -> Option<&'a str> {
    match kind {
        "user" | "assistant" => Some(kind),
        "message" => Some(msg.get("role").and_then(Value::as_str).unwrap_or("")),
        _ => None,
    }
}

/// One thing you or the agent wrote in a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub you: bool,
    /// Epoch ms; 0 when the line has no time.
    pub at: i64,
    pub text: String,
    /// The folder it was said in, where the line names it.
    pub cwd: String,
}

/// What a transcript line says: a prompt or an answer's text. `None` for tool
/// calls and their results, a subagent's lines and clash's or the CLI's own
/// notices.
pub fn said(line: &str) -> Option<Said> {
    said_in(&serde_json::from_str::<Value>(line).ok()?)
}

/// [`said`] for a line already read as JSON.
pub fn said_in(v: &Value) -> Option<Said> {
    let flag = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
    if flag("isSidechain") || flag("isMeta") || flag("isCompactSummary") {
        return None;
    }
    let msg = v.get("message")?;
    let you = match role_of(v.get("type").and_then(Value::as_str)?, msg)? {
        "user" => true,
        "assistant" => false,
        _ => return None,
    };
    let content = msg.get("content")?;
    let results = content.as_array().is_some_and(|items| {
        items
            .iter()
            .any(|i| i.get("type").and_then(Value::as_str) == Some("tool_result"))
    });
    if results || v.pointer("/origin/kind").and_then(Value::as_str) == Some("task-notification") {
        return None;
    }
    let mut text = text_of(content);
    if you {
        text = clean_prompt(&text);
        if is_noise(&text) || interruption(&text).is_some() || local_output(&text).is_some() {
            return None;
        }
    }
    (!text.trim().is_empty()).then(|| Said {
        you,
        at: stamp(v).or_else(|| stamp(msg)).unwrap_or(0),
        text,
        cwd: v
            .get("cwd")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    })
}

/// A tool call by its id: its run, its step counted from the run's first,
/// and its place in what the run's calls show.
type CallAt = (String, usize, usize, Option<usize>);

/// The runs of a transcript, built one line at a time: what is appended later
/// is fed to the same parser.
#[derive(Debug, Clone)]
struct Parser {
    /// A subagent's own transcript: its sidechain lines count.
    own: bool,
    caps: Caps,
    runs: Vec<Run>,
    /// The newest run's calls, to mark a failed result and keep a command's
    /// output.
    calls: Vec<CallAt>,
    /// Per run: what its tool calls show (`keeper_report::extract`).
    seen: Vec<Vec<Seen>>,
    /// A slash command (a skill run, or a built-in such as /clear): a run
    /// only once the agent answers it, since a built-in never is.
    command: Option<(String, i64)>,
    /// What you typed that sits in the agent's own queue.
    waiting: Vec<Waiting>,
}

impl Parser {
    fn new(own: bool, caps: Caps) -> Self {
        Self {
            own,
            caps,
            runs: Vec::new(),
            calls: Vec::new(),
            seen: Vec::new(),
            command: None,
            waiting: Vec::new(),
        }
    }

    /// The newest `count` runs, oldest first, with what they produced.
    fn newest(&self, count: usize) -> Vec<Run> {
        let from = self.runs.len().saturating_sub(count);
        self.runs[from..]
            .iter()
            .zip(&self.seen[from..])
            .map(|(run, seen)| Run {
                found: keeper_report::extract(seen),
                ..run.clone()
            })
            .collect()
    }

    /// The run under way, or one whose prompt is before the lines read.
    fn current(&mut self, at: i64) -> &mut Run {
        if self.runs.is_empty() {
            self.start(EARLIER_PROMPT, at);
        }
        self.runs.last_mut().expect("started above")
    }

    fn start(&mut self, prompt: &str, at: i64) {
        self.seen.push(Vec::new());
        self.runs.push(Run {
            started_at: at,
            ended_at: at,
            prompt: clip(prompt, self.caps.prompt),
            ..Default::default()
        });
    }

    /// A message of yours the agent took while it worked: a step of its turn.
    fn you_said(&mut self, v: &Value, text: &str, content: &Value) {
        arrived(&mut self.waiting, text);
        let (at, caps) = (stamp(v).unwrap_or(0), self.caps);
        let images = if caps.pictures {
            refs(v, &pictures_of(content), 0)
        } else {
            Vec::new()
        };
        let run = self.current(at);
        run.ended_at = at.max(run.ended_at);
        push_step(
            run,
            Step {
                at,
                kind: "you".into(),
                doing: "You said".into(),
                done: "You said".into(),
                what: clip(&first_line(text), MAX_WHAT),
                detail: clip(text, caps.prompt),
                images,
                ..Default::default()
            },
            caps.steps,
        );
    }

    /// Background work reported back: a step of the turn under way, or the
    /// prompt of the turn the agent starts on it.
    fn heard(&mut self, what: &str, at: i64) {
        let caps = self.caps;
        if self.runs.last().is_none_or(|r| r.end != RunEnd::Working) {
            return self.start(&format!("{BACKGROUND_DONE}: {what}"), at);
        }
        let run = self.current(at);
        run.ended_at = at.max(run.ended_at);
        push_step(
            run,
            Step {
                at,
                kind: "tool".into(),
                doing: "Heard from".into(),
                done: "Heard from".into(),
                what: clip(what, MAX_WHAT),
                ..Default::default()
            },
            caps.steps,
        );
    }

    fn feed(&mut self, v: &Value, roots: &Roots) {
        let (own, caps) = (self.own, self.caps);
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        let sidechain = v.get("isSidechain").and_then(Value::as_bool) == Some(true);
        if kind == "queue-operation" {
            return queue_moved(&mut self.waiting, v);
        }
        if kind == "attachment" && (own || !sidechain) {
            if let Some((text, content)) = typed_mid_turn(v) {
                self.you_said(v, &text, content);
            }
            return;
        }
        if kind == "custom_message" {
            if let Some(what) = background_result(v) {
                self.heard(&what, stamp(v).unwrap_or(0));
            }
            return;
        }
        if kind == "system" && (own || !sidechain) {
            if let (Some(end), Some(r)) = (system_end(v), self.runs.last_mut()) {
                if r.end == RunEnd::Working {
                    r.end = end(r);
                }
            }
            return;
        }
        let Some(msg) = v.get("message") else {
            return;
        };
        let Some(role) = role_of(kind, msg) else {
            return;
        };
        if !own && sidechain {
            return;
        }
        let at = stamp(v).or_else(|| stamp(msg)).unwrap_or(0);
        let content = msg.get("content").unwrap_or(&Value::Null);
        if role == "user" && msg.get("steering").and_then(Value::as_bool) == Some(true) {
            let mut text = clean_prompt(&text_of(content));
            if text.is_empty() && has_attachment(content) {
                text = "[image]".into();
            }
            return self.you_said(v, &text, content);
        }
        let Self {
            runs,
            calls,
            seen,
            command,
            waiting,
            ..
        } = self;
        match role {
            "user" => {
                // A compaction's summary is a user line nobody typed.
                let flag = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
                if flag("isMeta") || flag("isCompactSummary") {
                    return;
                }
                let mut results = false;
                // The line's pictures are numbered across its items, as
                // `pictures_of` lists them.
                let mut shown = 0;
                if let Some(items) = content.as_array() {
                    for it in items {
                        match it.get("type").and_then(Value::as_str) {
                            Some("tool_result") => {
                                results = true;
                                let id =
                                    it.get("tool_use_id").and_then(Value::as_str).unwrap_or("");
                                let failed =
                                    it.get("is_error").and_then(Value::as_bool) == Some(true);
                                let inner = it.get("content").unwrap_or(&Value::Null);
                                settle(runs, seen, calls, id, failed, &text_of(inner));
                                let found = pictures_of(inner);
                                if caps.pictures {
                                    let pics = refs(v, &found, shown);
                                    show_pictures(runs, calls, id, pics);
                                }
                                shown += found.len();
                            }
                            Some("image") => shown += usize::from(picture(it).is_some()),
                            _ => {}
                        }
                    }
                }
                if results {
                    touch(runs, at);
                    return;
                }
                let text = text_of(content);
                if let Some(end) = interruption(&text) {
                    if let Some(r) = runs.last_mut() {
                        r.end = end;
                        r.ended_at = at.max(r.ended_at);
                    }
                    return;
                }
                let mut prompt = match v.pointer("/origin/kind").and_then(Value::as_str) {
                    Some("task-notification") => notification_prompt(&text),
                    Some("peer") => "A message from another agent".to_string(),
                    _ => clean_prompt(&text),
                };
                // A picture sent alone is still a prompt: its answer is not
                // the previous turn's.
                if prompt.is_empty() && has_attachment(content) {
                    prompt = "[image]".into();
                }
                // Typed at its prompt: nothing was queued any more.
                if v.get("promptSource").and_then(Value::as_str) == Some("typed") {
                    waiting.clear();
                }
                if let Some(cmd) = slash_command(&prompt) {
                    arrived(waiting, &cmd);
                    *command = Some((cmd, at));
                    return;
                }
                // What a command printed, with the command as its prompt.
                if let Some(out) = local_output(&prompt) {
                    if let (true, false, Some((cmd, started_at))) =
                        (caps.local, out.is_empty(), command.take())
                    {
                        seen.push(Vec::new());
                        runs.push(Run {
                            started_at,
                            ended_at: at,
                            prompt: clip(&cmd, caps.prompt),
                            answer: clip(&out, caps.answer),
                            end: RunEnd::Finished,
                            ..Default::default()
                        });
                    }
                    return;
                }
                if prompt.is_empty() || is_noise(&prompt) {
                    return;
                }
                *command = None;
                arrived(waiting, &prompt);
                let images = if caps.pictures {
                    refs(v, &pictures_of(content), 0)
                } else {
                    Vec::new()
                };
                seen.push(Vec::new());
                runs.push(Run {
                    started_at: at,
                    ended_at: at,
                    prompt: clip(&prompt, caps.prompt),
                    images,
                    ..Default::default()
                });
            }
            "toolResult" => {
                let id = msg.get("toolCallId").and_then(Value::as_str).unwrap_or("");
                let failed = msg.get("isError").and_then(Value::as_bool) == Some(true);
                settle(runs, seen, calls, id, failed, &text_of(content));
                if caps.pictures {
                    let pics = refs(v, &pictures_of(content), 0);
                    show_pictures(runs, calls, id, pics);
                }
                if let (Some(plan), Some(run)) = (plan_in(msg), runs.last_mut()) {
                    run.todos = plan;
                }
                touch(runs, at);
            }
            "assistant" => {
                if let Some((prompt, started_at)) = command.take() {
                    seen.push(Vec::new());
                    runs.push(Run {
                        started_at,
                        ended_at: started_at,
                        prompt: clip(&prompt, caps.prompt),
                        ..Default::default()
                    });
                }
                if runs.is_empty() {
                    // A tail read from inside a long run: its prompt is cut off.
                    seen.push(Vec::new());
                    runs.push(Run {
                        started_at: at,
                        ended_at: at,
                        prompt: EARLIER_PROMPT.into(),
                        ..Default::default()
                    });
                }
                let ri = runs.len() - 1;
                let run = &mut runs[ri];
                run.ended_at = at.max(run.ended_at);
                if v.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true) {
                    run.end = RunEnd::Failed;
                    run.error = v
                        .pointer("/apiErrorParams/plan_limit_line")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| first_line(&text_of(content)));
                    return;
                }
                for it in content.as_array().into_iter().flatten() {
                    match it.get("type").and_then(Value::as_str).unwrap_or("") {
                        "text" => {
                            let t = it.get("text").and_then(Value::as_str).unwrap_or("").trim();
                            if t.is_empty() {
                                continue;
                            }
                            run.answer = clip(t, caps.answer);
                            let detail = if caps.said > 0 {
                                clip(t, caps.said)
                            } else {
                                String::new()
                            };
                            push_step(
                                run,
                                Step {
                                    at,
                                    kind: "say".into(),
                                    doing: "Writing".into(),
                                    done: "Said".into(),
                                    what: clip(&first_line(t), MAX_WHAT),
                                    detail,
                                    ..Default::default()
                                },
                                caps.steps,
                            );
                        }
                        "tool_use" | "toolCall" => {
                            let name = it.get("name").and_then(Value::as_str).unwrap_or("");
                            let input = it
                                .get("input")
                                .or_else(|| it.get("arguments"))
                                .unwrap_or(&Value::Null);
                            let id = it
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            run.tools += 1;
                            track(run, name, input, roots);
                            let shown = shows(name, input, roots);
                            let at_seen = shown.filter(|_| seen[ri].len() < MAX_SEEN).map(|s| {
                                seen[ri].push(s);
                                seen[ri].len() - 1
                            });
                            calls.retain(|(_, r, _, _)| *r == ri);
                            for (n, mut step) in
                                steps_of(name, input, roots, at).into_iter().enumerate()
                            {
                                if caps.ids {
                                    step.id = subagent_call_id(&id, n);
                                }
                                if caps.said > 0 && step.kind == "ask" {
                                    step.detail = clip(&questions(input).join("\n\n"), caps.said);
                                }
                                push_step(run, step, caps.steps);
                                // Counted from the run's first step: kept steps
                                // shift as older ones are dropped.
                                let si = run.skipped + run.steps.len() - 1;
                                calls.push((id.clone(), ri, si, at_seen));
                            }
                        }
                        _ => {}
                    }
                }
                // Each stop reason says whether the turn is over.
                let stop = msg
                    .get("stop_reason")
                    .or_else(|| msg.get("stopReason"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                run.end = match stop {
                    "end_turn" | "stop_sequence" | "stop" | "max_tokens" | "length" => {
                        RunEnd::Finished
                    }
                    "error" => {
                        run.error = msg
                            .get("errorMessage")
                            .and_then(Value::as_str)
                            .map(first_line)
                            .unwrap_or_else(|| "the agent reported an error".into());
                        RunEnd::Failed
                    }
                    "aborted" => RunEnd::Stopped,
                    "refusal" => RunEnd::Finished,
                    "model_context_window_exceeded" => {
                        run.error = "the conversation no longer fits the model's context".into();
                        RunEnd::Failed
                    }
                    _ => RunEnd::Working,
                };
            }
            _ => {}
        }
    }
}

/// [`parse_agent_runs`] for lines already read as JSON.
pub fn agent_runs_of(lines: &[Value], roots: &Roots) -> Vec<Run> {
    let mut parser = Parser::new(true, RUN_CAPS);
    lines.iter().for_each(|v| parser.feed(v, roots));
    parser.newest(usize::MAX)
}

fn parse<'a>(
    lines: impl IntoIterator<Item = &'a str>,
    roots: &Roots,
    own: bool,
    caps: Caps,
) -> Vec<Run> {
    let mut parser = Parser::new(own, caps);
    for v in lines
        .into_iter()
        .filter_map(|l| serde_json::from_str(l).ok())
    {
        parser.feed(&v, roots);
    }
    parser.newest(usize::MAX)
}

/// A conversation read in full, one line at a time: every word the agent
/// wrote kept in each `say` step's `detail`, tool call ids kept, and the
/// model, effort and permission mode it last records.
#[derive(Debug, Clone)]
pub struct Conversation {
    parser: Parser,
    /// Each model named, once, the latest last.
    models: Vec<SeenModel>,
    pub effort: Option<String>,
    pub mode: Option<String>,
}

impl Conversation {
    /// `own`: a subagent's own file ([`parse_agent_runs`]).
    pub fn new(own: bool) -> Self {
        Self {
            parser: Parser::new(own, TRANSCRIPT_CAPS),
            models: Vec::new(),
            effort: None,
            mode: None,
        }
    }

    /// Read the next line. Answers the line's id when it carries pictures, to
    /// find them by again; `None` too for a line that is no JSON.
    pub fn feed(&mut self, line: &str, roots: &Roots) -> Option<String> {
        self.feed_value(&serde_json::from_str(line).ok()?, roots)
    }

    /// [`Self::feed`] for a line already read as JSON.
    pub fn feed_value(&mut self, v: &Value, roots: &Roots) -> Option<String> {
        self.parser.feed(v, roots);
        if let Some(model) = model_signal(v) {
            self.models.retain(|m| *m != model);
            self.models.push(model);
        }
        self.effort = effort_in(v).or(self.effort.take());
        self.mode = mode_in(v).or(self.mode.take());
        let pictured = !pictures_of(pictured_content(v)?).is_empty();
        line_key(v).filter(|_| pictured).map(str::to_string)
    }

    pub fn total(&self) -> usize {
        self.parser.runs.len()
    }

    /// What you sent that the agent has not read yet, oldest first.
    pub fn waiting(&self) -> &[Waiting] {
        &self.parser.waiting
    }

    /// The newest `count` turns, oldest first.
    pub fn newest(&self, count: usize) -> Vec<Run> {
        self.parser.newest(count.max(1))
    }

    /// The model the session is on, as the terminal shows it.
    pub fn model(&self) -> Option<SeenModel> {
        latest_model(self.models.iter().rev().cloned())
    }
}

/// The pictures a message's content carries, in order: its image blocks,
/// and those inside each tool result. Claude Code's `{source: {media_type,
/// data}}` and OMP's `{mimeType, data}` both read; `(mime, base64 data)`.
pub fn pictures_of(content: &Value) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    for it in content.as_array().into_iter().flatten() {
        match it.get("type").and_then(Value::as_str) {
            Some("image") => out.extend(picture(it)),
            Some("tool_result") => {
                out.extend(it.get("content").map(pictures_of).unwrap_or_default())
            }
            _ => {}
        }
    }
    out
}

/// Where a transcript line carries pictures: its message, or what you sent
/// mid-turn.
fn pictured_content(v: &Value) -> Option<&Value> {
    v.pointer("/message/content")
        .or_else(|| v.pointer("/attachment/prompt"))
}

/// One image block's picture, when a page can show it.
fn picture(it: &Value) -> Option<(&str, &str)> {
    let src = match it.get("source") {
        Some(src) if src.get("type").and_then(Value::as_str) != Some("base64") => return None,
        Some(src) => src,
        None => it,
    };
    let mime = src
        .get("media_type")
        .or_else(|| src.get("mimeType"))
        .and_then(Value::as_str)?;
    let data = src.get("data").and_then(Value::as_str)?;
    (SHOWN_PICTURES.contains(&mime) && !data.is_empty()).then_some((mime, data))
}

/// A transcript line's own id: Claude Code's `uuid`, OMP's `id`.
fn line_key(v: &Value) -> Option<&str> {
    v.get("uuid")
        .or_else(|| v.get("id"))
        .and_then(Value::as_str)
        .filter(|k| is_line_key(k))
}

fn is_line_key(k: &str) -> bool {
    (1..=80).contains(&k.len())
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// References to `found`, numbered from `from` within line `v`; none when the
/// line has no id to find it by again.
fn refs(v: &Value, found: &[(&str, &str)], from: usize) -> Vec<Picture> {
    let Some(key) = line_key(v) else {
        return Vec::new();
    };
    found
        .iter()
        .take(MAX_PICTURES)
        .enumerate()
        .map(|(i, (mime, _))| Picture {
            id: format!("{key}:{}", from + i),
            mime: mime.to_string(),
        })
        .collect()
}

/// The pictures a tool call answered with, on its step.
fn show_pictures(
    runs: &mut [Run],
    calls: &[(String, usize, usize, Option<usize>)],
    id: &str,
    pictures: Vec<Picture>,
) {
    if pictures.is_empty() || id.is_empty() {
        return;
    }
    let Some((_, r, s, _)) = calls.iter().find(|(c, _, _, _)| c == id) else {
        return;
    };
    let step = runs.get_mut(*r).and_then(|run| {
        let kept = s.checked_sub(run.skipped)?;
        run.steps.get_mut(kept)
    });
    if let Some(step) = step {
        step.images.extend(pictures);
        step.images.truncate(MAX_PICTURES);
    }
}

/// Whether `id` has a picture reference's shape (`<line id>:<n>`).
pub fn is_picture_id(id: &str) -> bool {
    id.rsplit_once(':').is_some_and(|(key, n)| {
        is_line_key(key) && (1..=4).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit())
    })
}

/// The picture `id` names, when `line` holds it: `(mime, base64 data)`.
pub fn picture_in(line: &str, id: &str) -> Option<(String, String)> {
    let (key, n) = id.rsplit_once(':')?;
    let n: usize = n.parse().ok()?;
    if !line.contains(key) {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    if line_key(&v)? != key {
        return None;
    }
    let content = pictured_content(&v)?;
    let (mime, data) = *pictures_of(content).get(n)?;
    Some((mime.to_string(), data.to_string()))
}

/// Tool calls kept per run for [`keeper_report::extract`].
const MAX_SEEN: usize = 300;

/// What a tool call shows about the run's results: a shell command, or a
/// start request written to the outbox.
fn shows(name: &str, input: &Value, roots: &Roots) -> Option<Seen> {
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("");
    match name.to_ascii_lowercase().as_str() {
        "bash" | "shell" | "exec" | "terminal" => Some(Seen::Command {
            text: clip(s("command"), 4000),
            failed: false,
            output: String::new(),
        }),
        "write" | "create" | "write_file" => {
            let rel = short(&path_of(input), roots);
            let file = rel.strip_prefix("outbox/start/")?.strip_suffix(".json")?;
            Some(Seen::Start {
                file: file.to_string(),
                json: clip(s("content"), 20_000),
            })
        }
        _ => None,
    }
}

/// The newest runs only, oldest first.
pub fn newest(mut runs: Vec<Run>) -> Vec<Run> {
    runs.sort_by_key(|r| r.started_at);
    let drop = runs.len().saturating_sub(MAX_RUNS);
    runs.drain(..drop);
    runs
}

/// How far a run may start before its call is marked sent: a sleeping
/// keeper's prompt is its launch, a moment before the call is recorded.
const CALL_SLACK_MS: i64 = 30_000;

/// The call id a keeper prompt names in its report path, if any.
fn prompt_call_id(prompt: &str) -> Option<&str> {
    let rest = &prompt[prompt.find("/outbox/report/")? + "/outbox/report/".len()..];
    let id = &rest[..rest.find(".json")?];
    (!id.is_empty() && !id.contains(char::is_whitespace)).then_some(id)
}

/// Pair each delivered call with the run it started. A prompt naming its
/// call (the report path every call asks for) pairs by that id. Otherwise
/// the first unpaired run (oldest first) carrying clash's call header that
/// began no earlier than [`CALL_SLACK_MS`] before the call was sent and
/// before the next call was, so a call whose agent never started claims nothing.
pub fn match_calls(runs: &mut [Run], calls: &[Call]) {
    let mut claimed: HashSet<String> = HashSet::new();
    for run in runs.iter_mut() {
        if let Some(id) = prompt_call_id(&run.prompt) {
            if calls.iter().any(|c| c.id == id) {
                run.call_id = id.to_string();
                claimed.insert(run.call_id.clone());
            }
        }
    }
    let mut sent: Vec<&Call> = calls
        .iter()
        .filter(|c| c.state == CallState::Sent && c.sent_at > 0)
        .filter(|c| !claimed.contains(&c.id))
        .collect();
    sent.sort_by_key(|c| c.sent_at);
    let mut order: Vec<usize> = (0..runs.len())
        .filter(|&i| runs[i].call_id.is_empty() && runs[i].prompt.contains("[clash keeper call"))
        .collect();
    order.sort_by_key(|&i| runs[i].started_at);
    let mut next = 0;
    for (n, c) in sent.iter().enumerate() {
        let until = sent.get(n + 1).map(|d| d.sent_at - CALL_SLACK_MS);
        while next < order.len() {
            let at = runs[order[next]].started_at;
            if at + CALL_SLACK_MS < c.sent_at {
                next += 1; // older than this call: nobody's
                continue;
            }
            if until.is_some_and(|u| at >= u) {
                break; // the next call's
            }
            runs[order[next]].call_id = c.id.clone();
            next += 1;
            break;
        }
    }
}

/// A run's standing in one word, its session's liveness included: a
/// working run whose session is gone stopped. The same rule as
/// `keeperRunStatus` in `gui/dist/keepers.js`.
pub fn run_status(run: &Run, session_running: bool) -> &'static str {
    match run.end {
        RunEnd::Working if !session_running => "stopped",
        RunEnd::Working => "working",
        RunEnd::Finished => "finished",
        RunEnd::Failed => "failed",
        RunEnd::Stopped => "stopped",
    }
}

/// A run in one line: what it is doing or how it ended.
pub fn run_line(run: &Run, session_running: bool) -> String {
    match run_status(run, session_running) {
        "working" => run
            .steps
            .last()
            .map(|s| step_line(s, true))
            .unwrap_or_else(|| "Starting".into()),
        "finished" => plain_line(&run.answer),
        "failed" => run.error.clone(),
        _ => "stopped before it finished".into(),
    }
}

// ── Conversations ───────────────────────────────────────────────

/// The model a conversation is on: its id and the name the agent shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeenModel {
    pub id: String,
    pub name: String,
}

/// The model the session is on, from the `signals` of its transcript, newest
/// first: a model switch (`Set model to \`X\`` / `Kept model as \`X\``),
/// Claude Code's `model` attachment, or the newest assistant message's
/// `message.model` (Claude Code and OMP). Placeholder names such as
/// `<synthetic>`, which Claude Code gives its own error messages, are skipped.
fn latest_model(signals: impl Iterator<Item = SeenModel>) -> Option<SeenModel> {
    let mut seen: Option<SeenModel> = None;
    for found in signals {
        match seen.as_mut() {
            None => seen = Some(found),
            // An older attachment names the model the newest signal left out.
            Some(s) => {
                if s.id.is_empty() && found.name.eq_ignore_ascii_case(&s.name) {
                    s.id = found.id;
                } else if s.name.is_empty() && found.id == s.id {
                    s.name = found.name;
                }
            }
        }
        let s = seen.as_mut()?;
        if s.id.is_empty() {
            s.id = super::harness::claude::claude_model_id(&s.name).unwrap_or_default();
        }
        if s.name.is_empty() {
            s.name = super::harness::claude::claude_model_name(&s.id).unwrap_or_default();
        }
        if !s.id.is_empty() && !s.name.is_empty() {
            break;
        }
    }
    seen.map(|mut s| {
        if s.name.is_empty() {
            s.name = s.id.clone();
        }
        if s.id.is_empty() {
            s.id = s.name.clone();
        }
        s
    })
}

/// The model Claude Code starts on before its transcript records one:
/// `--model` on its command line `argv`, else `ANTHROPIC_MODEL`, else the
/// first of its settings files (most local first) that sets `model`.
pub fn claude_launch_model(
    argv: &str,
    env_model: Option<&str>,
    settings: &[&str],
) -> Option<SeenModel> {
    let mut words = argv.split_whitespace();
    let mut flag = None;
    while let Some(w) = words.next() {
        if w == "--model" {
            flag = words.next();
        } else if let Some(v) = w.strip_prefix("--model=") {
            flag = Some(v);
        }
    }
    let from_settings = || {
        settings.iter().find_map(|t| {
            let v = serde_json::from_str::<Value>(t).ok()?;
            v.get("model").and_then(Value::as_str).map(str::to_string)
        })
    };
    let id = flag
        .map(str::to_string)
        .or_else(|| env_model.map(str::to_string))
        .or_else(from_settings)
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())?;
    let name = super::harness::claude::claude_model_name(&id).unwrap_or_else(|| id.clone());
    Some(SeenModel { id, name })
}

/// What one transcript line says about the model, if anything.
fn model_signal(v: &Value) -> Option<SeenModel> {
    let real = |m: &str| {
        let m = m.trim();
        (!m.is_empty() && !m.starts_with('<')).then(|| m.to_string())
    };
    if v.pointer("/attachment/type").and_then(Value::as_str) == Some("model") {
        let at = |k: &str| {
            v.pointer(&format!("/attachment/identity/{k}"))
                .and_then(Value::as_str)
        };
        let id = at("modelId").and_then(real).unwrap_or_default();
        let name = at("marketingName").and_then(real).unwrap_or_default();
        return (!id.is_empty() || !name.is_empty()).then_some(SeenModel { id, name });
    }
    let said = v
        .pointer("/message/content")
        .or_else(|| v.get("content"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if let Some(name) = switched_to(said) {
        return Some(SeenModel {
            id: String::new(),
            name,
        });
    }
    // OMP records every switch, and the model a session starts on, as its own line.
    if v.get("type").and_then(Value::as_str) == Some("model_change") {
        let id = v.get("model").and_then(Value::as_str).and_then(real)?;
        return Some(SeenModel {
            id,
            name: String::new(),
        });
    }
    let m = v
        .pointer("/message/model")
        .and_then(Value::as_str)
        .and_then(real)?;
    let assistant = v.pointer("/message/role").and_then(Value::as_str) == Some("assistant")
        || v.get("type").and_then(Value::as_str) == Some("assistant");
    // OMP names the model and its provider apart; its selector, as `/model`
    // and its model list write it, is `provider/model`.
    let id = match v
        .pointer("/message/provider")
        .and_then(Value::as_str)
        .and_then(real)
    {
        Some(p) if !m.starts_with(&format!("{p}/")) => format!("{p}/{m}"),
        _ => m,
    };
    assistant.then_some(SeenModel {
        id,
        name: String::new(),
    })
}

/// The model a `/model` command's output names, without its terminal styling.
fn switched_to(text: &str) -> Option<String> {
    let out = text.trim().strip_prefix("<local-command-stdout>")?;
    let plain: String = strip_ansi(out);
    let rest = plain
        .strip_prefix("Set model to ")
        .or_else(|| plain.strip_prefix("Kept model as "))?;
    let rest = rest.trim_start_matches('`');
    let name = rest.split(['`', '\n', '<']).next()?.trim();
    // `Opus 5.6 (default)` and `Default (Opus 5.5)`: both name the model.
    let name = name.strip_suffix(" (default)").unwrap_or(name);
    let name = name
        .strip_suffix(')')
        .and_then(|n| n.rsplit_once(" ("))
        .map(|(_, inner)| inner)
        .filter(|inner| super::harness::claude::claude_model_id(inner).is_some())
        .unwrap_or(name);
    (!name.is_empty()).then(|| name.to_string())
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for n in chars.by_ref() {
                if n.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The reasoning effort a transcript line records: Claude Code's request
/// parameters (`output_config.effort` of an `api-request` for the main
/// conversation) or OMP's `thinking_level_change`.
fn effort_in(v: &Value) -> Option<String> {
    let level = match v.get("type").and_then(Value::as_str)? {
        "api-request" => {
            let main = v
                .get("querySource")
                .and_then(Value::as_str)
                .is_none_or(|s| s == "repl_main_thread");
            main.then(|| v.pointer("/params/output_config/effort"))??
        }
        "thinking_level_change" => v.get("thinkingLevel")?,
        _ => return None,
    };
    level
        .as_str()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
}

/// The permission mode a transcript line records (Claude Code's
/// `permissionMode`), in the agent's own word.
fn mode_in(v: &Value) -> Option<String> {
    v.get("permissionMode")?.as_str().map(str::to_string)
}

/// A subagent in one card: its `.meta.json` (`agentType`, `description`,
/// `toolUseId`, `model`, `finished`) and the runs of its own transcript.
/// `running`: its transcript says it is still at work.
pub fn agent_summary(id: &str, meta: &Value, runs: &[Run], running: bool) -> AgentSummary {
    let m = |k: &str| {
        meta.get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let first = runs.first();
    let last = runs.last();
    let finished = meta.get("finished").and_then(Value::as_bool) == Some(true);
    let state = match last {
        Some(r) if finished && r.end == RunEnd::Working => "finished",
        Some(r) => run_status(r, running),
        None if running => "working",
        None => "finished",
    };
    let mut files: Vec<&str> = runs
        .iter()
        .flat_map(|r| r.files.iter().map(String::as_str))
        .collect();
    files.sort_unstable();
    files.dedup();
    let line = match (state, last) {
        (_, None) => String::new(),
        ("finished", Some(r)) if r.answer.is_empty() => String::new(),
        (_, Some(r)) => run_line(r, state == "working"),
    };
    AgentSummary {
        id: id.to_string(),
        agent_type: m("agentType"),
        description: m("description"),
        tool_use_id: m("toolUseId"),
        model: m("model"),
        started_at: first.map_or(0, |r| r.started_at),
        ended_at: last.map_or(0, |r| r.ended_at),
        state: state.to_string(),
        task: first.map(|r| r.prompt.clone()).unwrap_or_default(),
        line,
        tools: runs.iter().map(|r| r.tools).sum(),
        files: files.len(),
        turns: runs.len(),
    }
}

// ── Steps in words ──────────────────────────────────────────────

/// A step in one line: a command by what the agent said it is for, when it
/// said so, else its verb and object. `stepLine` in `gui/dist/keepers.js`.
pub fn step_line(step: &Step, current: bool) -> String {
    if step.kind != "say" && step.what.starts_with('`') && !step.detail.is_empty() {
        return step.detail.clone();
    }
    let verb = if current { &step.doing } else { &step.done };
    format!("{verb} {}", step.what).trim().to_string()
}

/// Every question a call asks you.
fn questions(input: &Value) -> Vec<String> {
    let text = |v: &Value| {
        let q = v.get("question")?.as_str()?.trim();
        (!q.is_empty()).then(|| q.to_string())
    };
    if let Some(all) = input.get("questions").and_then(Value::as_array) {
        return all.iter().filter_map(text).collect();
    }
    let form = legends(&named(input, &["html"]));
    if !form.is_empty() {
        return form;
    }
    let said = named(input, &["question", "i"]);
    (!said.is_empty()).then_some(said).into_iter().collect()
}

/// The questions of the HTML form OMP's `ask` takes: its legends.
fn legends(form: &str) -> Vec<String> {
    form.split("<legend>")
        .skip(1)
        .filter_map(|rest| rest.split_once("</legend>"))
        .map(|(text, _)| text.trim().to_string())
        .filter(|text| !text.is_empty())
        .collect()
}

/// The first of `keys` a call's input names as text.
fn named(input: &Value, keys: &[&str]) -> String {
    keys.iter()
        .filter_map(|k| input.get(k)?.as_str())
        .map(str::trim)
        .find(|t| !t.is_empty())
        .unwrap_or("")
        .to_string()
}

/// The file a call acts on. An OMP edit may carry only its patch, each file's
/// part headed `[path#hash]`.
fn path_of(input: &Value) -> String {
    let path = named(input, &["file_path", "path", "notebook_path"]);
    if !path.is_empty() {
        return path;
    }
    let patch = named(input, &["input"]);
    let head = first_line(&patch);
    head.strip_prefix('[')
        .and_then(|h| h.split_once(']'))
        .map(|(inside, _)| inside.rsplit_once('#').map_or(inside, |(path, _)| path))
        .unwrap_or("")
        .to_string()
}

/// One subagent a call starts: what it is called, and all it is told.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Handed {
    pub name: String,
    pub agent_type: String,
    pub what: String,
    pub task: String,
}

/// The subagents a call named `name` starts, in its own order; empty for any
/// other tool. OMP's `task` and Hermes's `delegate_task` may start several.
pub fn handed_over(name: &str, input: &Value) -> Vec<Handed> {
    if !matches!(
        name.to_ascii_lowercase().as_str(),
        "task" | "agent" | "delegate_task"
    ) {
        return Vec::new();
    }
    let one = |t: &Value| {
        let task = named(t, &["prompt", "task", "goal", "assignment"]);
        let said = named(t, &["description", "i"]);
        let what = if said.is_empty() {
            first_line(&task)
        } else {
            first_line(&said)
        };
        Handed {
            name: named(t, &["name", "id"]),
            agent_type: named(t, &["subagent_type", "agent"]),
            what: clip(&what, MAX_WHAT),
            task,
        }
    };
    match input.get("tasks").and_then(Value::as_array) {
        Some(tasks) if !tasks.is_empty() => {
            let said = named(input, &["i"]);
            let kind = named(input, &["agent"]);
            tasks
                .iter()
                .map(|t| {
                    let mut h = one(t);
                    if tasks.len() == 1 && !said.is_empty() {
                        h.what = clip(&said, MAX_WHAT);
                    }
                    if h.agent_type.is_empty() {
                        h.agent_type = kind.clone();
                    }
                    h
                })
                .collect()
        }
        _ => vec![one(input)],
    }
}

/// The id the `n`th subagent of the call `id` goes by: its step's, and its
/// card's `tool_use_id`.
pub fn subagent_call_id(id: &str, n: usize) -> String {
    if n == 0 {
        id.to_string()
    } else {
        format!("{id}#{n}")
    }
}

/// The steps a call reads as: one, or one per subagent it starts.
fn steps_of(name: &str, input: &Value, roots: &Roots, at: i64) -> Vec<Step> {
    let handed = handed_over(name, input);
    if handed.is_empty() {
        return vec![describe(name, input, roots, at)];
    }
    handed
        .into_iter()
        .map(|h| Step {
            at,
            kind: "tool".into(),
            doing: "Asking a subagent to".into(),
            done: "Asked a subagent to".into(),
            what: h.what,
            detail: clip(&h.task, 400),
            ..Default::default()
        })
        .collect()
}

/// A tool call as a sentence: each agent's tools by name, MCP tools by server
/// and tool; anything else by its name.
fn describe(name: &str, input: &Value, roots: &Roots, at: i64) -> Step {
    let s = |k: &str| named(input, &[k]);
    let path = || path_of(input);
    let step = |kind: &str, doing: &str, done: &str, what: String, detail: String| Step {
        at,
        kind: kind.into(),
        doing: doing.into(),
        done: done.into(),
        what: clip(&what, MAX_WHAT),
        detail: clip(&detail, 400),
        failed: false,
        ..Default::default()
    };
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "bash" | "shell" | "exec" | "terminal" => {
            let cmd = first_line(&s("command"));
            let about = named(input, &["description", "i"]);
            step("tool", "Running", "Ran", format!("`{cmd}`"), about)
        }
        "eval" | "execute_code" => {
            let code = first_line(&s("code"));
            let mut about = named(input, &["title", "description", "i"]);
            if about.is_empty() {
                about = code.strip_prefix('#').unwrap_or("").trim().to_string();
            }
            step("tool", "Running", "Ran", format!("`{code}`"), about)
        }
        "wait" => step(
            "tool",
            "Waiting for",
            "Waited for",
            "its background work".into(),
            s("i"),
        ),
        "read" | "view" | "read_file" | "vision_analyze" => step(
            "tool",
            "Reading",
            "Read",
            short(&path(), roots),
            String::new(),
        ),
        "write" | "create" | "write_file" => write_step(&path(), input, roots, at),
        "edit" | "multiedit" | "notebookedit" | "apply_patch" | "patch" => step(
            "tool",
            "Editing",
            "Edited",
            short(&path(), roots),
            String::new(),
        ),
        "grep" | "search" | "rg" | "search_files" => {
            let p = s("pattern");
            step(
                "tool",
                "Searching for",
                "Searched for",
                format!("\"{p}\""),
                short(&path(), roots),
            )
        }
        "glob" | "find" | "ls" | "list" => {
            let g = s("pattern");
            let p = if g.is_empty() { path() } else { g };
            step("tool", "Listing", "Listed", short(&p, roots), String::new())
        }
        "webfetch" | "fetch" | "web_extract" => {
            let first = input.pointer("/urls/0").and_then(Value::as_str);
            let url = first.map_or_else(|| s("url"), str::to_string);
            step("tool", "Fetching", "Fetched", url, String::new())
        }
        "websearch" | "web_search" => step(
            "tool",
            "Searching the web for",
            "Searched the web for",
            format!("\"{}\"", s("query")),
            String::new(),
        ),
        "todowrite" | "todo" | "taskcreate" | "taskupdate" => step(
            "tool",
            "Updating",
            "Updated",
            "its plan".into(),
            String::new(),
        ),
        "skill" | "skill_view" => step(
            "tool",
            "Using",
            "Used",
            format!("the {} skill", named(input, &["skill", "name"])),
            String::new(),
        ),
        "browser_exec" | "computer_use" => step(
            "tool",
            "Using",
            "Used",
            if lower == "browser_exec" {
                "the browser"
            } else {
                "the computer"
            }
            .into(),
            {
                let code = first_line(&s("code"));
                let comment = code.strip_prefix('#').unwrap_or("").trim();
                let said = named(input, &["description", "i", "action"]);
                if said.is_empty() {
                    comment.to_string()
                } else {
                    said
                }
            },
        ),
        "session_search" => step(
            "tool",
            "Searching its sessions for",
            "Searched its sessions for",
            format!("\"{}\"", s("query")),
            String::new(),
        ),
        "askuserquestion" | "ask" | "clarify" => {
            let q = questions(input).into_iter().next().unwrap_or_default();
            step("ask", "Asking you", "Asked you", q, String::new())
        }
        _ => {
            if let Some(rest) = name.strip_prefix("mcp__") {
                let (server, tool) = rest.split_once("__").unwrap_or((rest, ""));
                let server = server.rsplit('_').next().unwrap_or(server);
                step(
                    "tool",
                    "Calling",
                    "Called",
                    format!("{server} · {}", tool.replace(['_', '-'], " ")),
                    String::new(),
                )
            } else {
                step("tool", "Using", "Used", name.replace('_', " "), s("i"))
            }
        }
    }
}

/// A write is described by where it lands: clash's outbox is how a keeper
/// asks clash for something, and the notebook is its memory.
fn write_step(path: &str, input: &Value, roots: &Roots, at: i64) -> Step {
    let rel = short(path, roots);
    let content = input.get("content").and_then(Value::as_str).unwrap_or("");
    let field = |k: &str| {
        serde_json::from_str::<Value>(content)
            .ok()
            .and_then(|v| v.get(k).and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default()
    };
    let (kind, doing, done, what) = if rel.starts_with("outbox/start/") {
        ("start", "Asking clash to start", "Asked clash to start", {
            let n = field("name");
            if n.is_empty() {
                "a session".to_string()
            } else {
                n
            }
        })
    } else if rel.starts_with("outbox/items/") {
        (
            "tool",
            "Proposing",
            "Proposed",
            format!("a workflow item: {}", field("title")),
        )
    } else if rel.starts_with("outbox/tell/") {
        (
            "tool",
            "Asking clash to message",
            "Asked clash to message",
            "a session".to_string(),
        )
    } else if rel.starts_with("outbox/") {
        ("tool", "Writing", "Wrote", "its reply".to_string())
    } else if rel == "notebook.md" {
        ("tool", "Updating", "Updated", "its notebook".to_string())
    } else {
        ("tool", "Writing", "Wrote", rel.clone())
    };
    Step {
        at,
        kind: kind.into(),
        doing: doing.into(),
        done: done.into(),
        what: clip(&what, MAX_WHAT),
        detail: String::new(),
        failed: false,
        ..Default::default()
    }
}

/// Files written, sessions asked for, and the plan, as a tool call changes
/// them.
fn track(run: &mut Run, name: &str, input: &Value, roots: &Roots) {
    let s = |k: &str| {
        input
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    match name.to_ascii_lowercase().as_str() {
        "write" | "create" | "write_file" | "edit" | "multiedit" | "notebookedit" | "patch"
        | "apply_patch" => {
            let rel = short(&path_of(input), roots);
            if rel.starts_with("outbox/start/") {
                let name = serde_json::from_str::<Value>(&s("content"))
                    .ok()
                    .and_then(|v| v.get("name").and_then(Value::as_str).map(str::to_string))
                    .unwrap_or_else(|| "a session".into());
                run.started.push(name);
            }
            if !rel.is_empty() && !run.files.contains(&rel) && run.files.len() < MAX_FILES {
                run.files.push(rel);
            }
        }
        // Hermes's `todo` takes the list the same way; OMP's says its plan in
        // the result (`plan_in`).
        "todowrite" | "todo" => {
            if let Some(todos) = input.get("todos").and_then(Value::as_array) {
                run.todos = todos.iter().map(todo).collect();
            }
        }
        "taskcreate" => run.todos.push(Todo {
            text: s("subject"),
            state: "pending".into(),
        }),
        "taskupdate" => {
            let idx = s("taskId")
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1));
            if let Some(t) = idx.and_then(|i| run.todos.get_mut(i)) {
                let st = s("status");
                if !st.is_empty() {
                    t.state = todo_state(&st);
                }
            }
        }
        _ => {}
    }
}

fn todo(t: &Value) -> Todo {
    Todo {
        text: named(t, &["content", "text"]),
        state: todo_state(&named(t, &["status"])),
    }
}

/// The plan an OMP `todo` call answers with: every phase's tasks, in order.
fn plan_in(msg: &Value) -> Option<Vec<Todo>> {
    let phases = msg.pointer("/details/phases")?.as_array()?;
    let tasks = phases.iter().filter_map(|p| p.get("tasks")?.as_array());
    Some(tasks.flatten().map(todo).collect())
}

fn todo_state(s: &str) -> String {
    match s {
        "completed" | "done" => "done",
        "in_progress" | "in-progress" => "in-progress",
        _ => "pending",
    }
    .into()
}

// ── Helpers ─────────────────────────────────────────────────────

fn push_step(run: &mut Run, step: Step, max: usize) {
    run.steps.push(step);
    if run.steps.len() > max {
        run.steps.remove(0);
        run.skipped += 1;
    }
}

fn touch(runs: &mut [Run], at: i64) {
    if let Some(r) = runs.last_mut() {
        r.ended_at = at.max(r.ended_at);
    }
}

/// A tool call's result: a failure marks its step, and a command keeps its
/// output — all of it for `gh` (titles are read from it), an error's start
/// otherwise.
fn settle(
    runs: &mut [Run],
    seen: &mut [Vec<Seen>],
    calls: &[(String, usize, usize, Option<usize>)],
    id: &str,
    failed: bool,
    result: &str,
) {
    if id.is_empty() {
        return;
    }
    let of_call = || calls.iter().filter(|(c, _, _, _)| c == id);
    for (_, r, s, _) in of_call().filter(|_| failed) {
        let step = runs.get_mut(*r).and_then(|run| {
            let kept = s.checked_sub(run.skipped)?;
            run.steps.get_mut(kept)
        });
        if let Some(step) = step {
            step.failed = true;
        }
    }
    let Some((_, r, _, at_seen)) = of_call().next() else {
        return;
    };
    let entry = at_seen.and_then(|i| seen.get_mut(*r).and_then(|v| v.get_mut(i)));
    if let Some(Seen::Command {
        text,
        failed: f,
        output,
    }) = entry
    {
        *f = failed;
        let keep = if text.contains("gh ") {
            MAX_OUTPUT
        } else if failed {
            300
        } else {
            0
        };
        *output = result.chars().take(keep).collect();
    }
}

/// Epoch millis from `timestamp`: an RFC 3339 string or a number.
fn stamp(v: &Value) -> Option<i64> {
    match v.get("timestamp")? {
        Value::String(s) => epoch_ms(s),
        Value::Number(n) => n.as_i64(),
        _ => None,
    }
}

/// The text of a message's content: a string, or its `text` items joined.
fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter(|i| i.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|i| i.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// What you typed while the agent worked, which Claude Code records as a
/// `queued_command` attachment and never as a user line: its text, and the
/// content it came in.
fn typed_mid_turn(v: &Value) -> Option<(String, &Value)> {
    let a = v.get("attachment")?;
    let is = |k: &str, want: &str| a.pointer(k).and_then(Value::as_str) == Some(want);
    if !is("/type", "queued_command") || !is("/commandMode", "prompt") {
        return None;
    }
    if a.pointer("/origin/kind").is_some() && !is("/origin/kind", "human") {
        return None;
    }
    let content = a.get("prompt")?;
    let mut text = clean_prompt(&text_of(content));
    if text.is_empty() && has_attachment(content) {
        text = "[image]".into();
    }
    (!text.is_empty()).then_some((text, content))
}

/// Follow Claude Code's own queue (`queue-operation` lines). A `dequeue`
/// does not say what it took: [`arrived`] settles it from the line it became.
fn queue_moved(waiting: &mut Vec<Waiting>, v: &Value) {
    let raw = v.get("content").and_then(Value::as_str).unwrap_or("");
    let text = clean_prompt(raw);
    match v.get("operation").and_then(Value::as_str) {
        Some("enqueue") if !text.is_empty() && !is_notice(&text) => waiting.push(Waiting {
            at: stamp(v).unwrap_or(0),
            text: clip(&text, TRANSCRIPT_CAPS.prompt),
        }),
        Some("remove") => arrived(waiting, &text),
        // Taken back into the input field.
        Some("popAll") => waiting.clear(),
        _ => {}
    }
}

/// `text` reached the agent: what waited and is in it waits no more. Several
/// queued messages can go in as one, each on lines of its own.
fn arrived(waiting: &mut Vec<Waiting>, text: &str) {
    if let Some(i) = waiting.iter().position(|w| w.text == text) {
        waiting.remove(i);
        return;
    }
    let lines = format!("\n{text}\n");
    waiting.retain(|w| !lines.contains(&format!("\n{}\n", w.text)));
}

/// What the agent queues for itself, not a message of yours.
fn is_notice(text: &str) -> bool {
    ["<task-notification", "<agent-message", "<teammate-message"]
        .iter()
        .any(|p| text.starts_with(p))
        || is_noise(text)
}

/// Whether a message's content carries a picture or a document.
fn has_attachment(content: &Value) -> bool {
    content.as_array().is_some_and(|items| {
        items.iter().any(|i| {
            matches!(
                i.get("type").and_then(Value::as_str),
                Some("image" | "document")
            )
        })
    })
}

/// A background task's wake-up as a prompt: its summary, never its markup.
fn notification_prompt(text: &str) -> String {
    let summary = text
        .split_once("<summary>")
        .and_then(|(_, rest)| rest.split_once("</summary>"))
        .map(|(s, _)| s.trim())
        .unwrap_or("");
    if summary.is_empty() {
        BACKGROUND_DONE.into()
    } else {
        format!("{BACKGROUND_DONE}: {summary}")
    }
}

/// Opens the prompt of a turn the agent starts on background work.
const BACKGROUND_DONE: &str = "A background task finished";

/// What an OMP `custom_message` it shows reports: the jobs that ended, by
/// their label. The ones it hides are notes to the model.
fn background_result(v: &Value) -> Option<String> {
    v.get("display")?.as_bool().filter(|shown| *shown)?;
    let list = |k: &str| v.pointer(k).and_then(Value::as_array);
    let jobs = list("/details/jobs").or_else(|| list("/details/daemons"))?;
    let names: Vec<String> = jobs
        .iter()
        .map(|j| clip(&first_line(&named(j, &["label", "name", "jobId"])), 80))
        .filter(|n| !n.is_empty())
        .collect();
    (!names.is_empty()).then(|| names.join(", "))
}

/// A system line Claude Code writes only once its turn is over, and how it
/// ends a run the transcript still shows at work: `turn_duration` closes
/// every turn; an `away_summary` recap is written only at its prompt; and an
/// automatic continue that gave up leaves the turn where it stood. A turn
/// that ends with no stop reason (a prompt nothing answered, a notification
/// the agent let pass) would otherwise read as working for ever.
fn system_end(v: &Value) -> Option<fn(&Run) -> RunEnd> {
    let content = v.get("content").and_then(Value::as_str).unwrap_or("");
    match v.get("subtype").and_then(Value::as_str)? {
        "turn_duration" | "away_summary" => Some(|r: &Run| {
            if r.answer.is_empty() && !r.steps.iter().any(|s| s.kind == "say") {
                RunEnd::Stopped
            } else {
                RunEnd::Finished
            }
        }),
        "informational" if content.starts_with("Automatic continue stopped") => {
            Some(|_: &Run| RunEnd::Stopped)
        }
        _ => None,
    }
}

/// An interruption marker ends the run it interrupts.
fn interruption(text: &str) -> Option<RunEnd> {
    text.trim_start()
        .starts_with("[Request interrupted")
        .then_some(RunEnd::Stopped)
}

/// What Claude Code writes as a user line that nobody typed: slash-command
/// echoes and their output.
/// `/<name> <args>` for a recorded slash command, the way it was typed.
fn slash_command(text: &str) -> Option<String> {
    let tag = |t: &str| {
        let open = format!("<{t}>");
        let start = text.find(&open)? + open.len();
        let end = text[start..].find(&format!("</{t}>"))? + start;
        Some(text[start..end].trim().to_string())
    };
    if !text.starts_with("<command-") {
        return None;
    }
    let name = tag("command-name")?;
    let args = tag("command-args").unwrap_or_default();
    Some(format!("{name} {args}").trim().to_string())
}

/// What a slash command printed (`<local-command-stdout>`, `-stderr`), as
/// plain text: colour codes dropped, Claude Code's `(no content)` empty.
fn local_output(text: &str) -> Option<String> {
    let inner = ["stdout", "stderr"].iter().find_map(|kind| {
        let rest = text.strip_prefix(&format!("<local-command-{kind}>"))?;
        Some(
            rest.split(&format!("</local-command-{kind}>"))
                .next()
                .unwrap_or(rest),
        )
    })?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        // CSI: ESC [ … up to its final byte.
        if chars.peek() == Some(&'[') {
            chars.next();
            for f in chars.by_ref() {
                if ('\u{40}'..='\u{7e}').contains(&f) {
                    break;
                }
            }
        }
    }
    let out = out.trim();
    Some(if out == "(no content)" {
        String::new()
    } else {
        out.to_string()
    })
}

fn is_noise(text: &str) -> bool {
    [
        "<command-name>",
        "<local-command",
        "<command-message>",
        "Caveat: The messages below",
        "<system-reminder>",
    ]
    .iter()
    .any(|p| text.starts_with(p))
}

/// A prompt without the wrapper a bracketed paste is recorded in.
fn clean_prompt(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("<pasted_content") {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        rest = rest.find('>').map_or("", |j| &rest[j + 1..]);
    }
    out.push_str(rest);
    out.replace("</pasted_content>", "").trim().to_string()
}

/// A path for reading: inside the keeper's folder relative to it, inside its
/// working folder relative to that, else with `~` for the user's home.
fn short(path: &str, roots: &Roots) -> String {
    for root in [roots.home, roots.cwd] {
        if root.is_empty() {
            continue;
        }
        if let Some(rest) = path.strip_prefix(root).and_then(|r| r.strip_prefix('/')) {
            return rest.to_string();
        }
    }
    if !roots.user.is_empty() {
        if let Some(rest) = path.strip_prefix(roots.user) {
            return format!("~{rest}");
        }
    }
    path.to_string()
}

/// An answer's first line as plain words: no emphasis, heading or list
/// marks; a line ending in `:` carries the first three lines it introduces —
/// `plainLine` in `gui/dist/keepers.js`.
pub fn plain_line(s: &str) -> String {
    let mut lines = s.trim().lines().map(plain_words).filter(|l| !l.is_empty());
    let head = lines.next().unwrap_or_default();
    if head.ends_with(':') {
        let items: Vec<String> = lines.take(3).collect();
        if !items.is_empty() {
            return format!("{head} {}", items.join("; "));
        }
    }
    head
}

fn plain_words(line: &str) -> String {
    let mut rest = line.trim();
    for mark in ["#", "-", "*", "+"] {
        if let Some(r) = rest.strip_prefix(mark) {
            let r = r.trim_start_matches('#');
            if r.starts_with(' ') {
                rest = r.trim_start();
                break;
            }
        }
    }
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && rest[digits..].starts_with(". ") {
        rest = rest[digits + 2..].trim_start();
    }
    rest.replace("**", "").replace("__", "").trim().to_string()
}

fn first_line(s: &str) -> String {
    s.trim().lines().next().unwrap_or("").trim().to_string()
}

fn clip(s: &str, max: usize) -> String {
    crate::application::text::truncate(s, max, "…")
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/u/.clash/keepers/rr";
    fn roots() -> Roots<'static> {
        Roots {
            home: HOME,
            cwd: "/u/work",
            user: "/u",
        }
    }
    fn read<'a>(lines: impl IntoIterator<Item = &'a str>, own: bool) -> Conversation {
        let mut c = Conversation::new(own);
        for line in lines {
            c.feed(line, &roots());
        }
        c
    }

    fn last_model<'a>(lines: impl Iterator<Item = &'a str>) -> Option<SeenModel> {
        read(lines, false).model()
    }

    fn last_effort<'a>(lines: impl Iterator<Item = &'a str>) -> Option<String> {
        read(lines, false).effort
    }

    fn last_mode<'a>(lines: impl Iterator<Item = &'a str>) -> Option<String> {
        read(lines, false).mode
    }

    fn transcript<'a>(
        lines: impl IntoIterator<Item = &'a str>,
        roots: &Roots,
        own: bool,
    ) -> Vec<Run> {
        let mut c = Conversation::new(own);
        for line in lines {
            c.feed(line, roots);
        }
        c.newest(usize::MAX)
    }

    fn parse(lines: &[String]) -> Vec<Run> {
        parse_runs(lines.iter().map(String::as_str), &roots())
    }
    fn user(at: &str, text: &str) -> String {
        serde_json::json!({"type":"user","timestamp":at,"message":{"role":"user","content":text}})
            .to_string()
    }
    fn tool(at: &str, id: &str, name: &str, input: Value) -> String {
        serde_json::json!({"type":"assistant","timestamp":at,"message":{"role":"assistant","stop_reason":"tool_use",
            "content":[{"type":"tool_use","id":id,"name":name,"input":input}]}})
        .to_string()
    }
    fn result(at: &str, id: &str, error: bool) -> String {
        serde_json::json!({"type":"user","timestamp":at,"message":{"role":"user",
            "content":[{"type":"tool_result","tool_use_id":id,"is_error":error,"content":"x"}]}})
        .to_string()
    }
    fn say(at: &str, text: &str, stop: &str) -> String {
        serde_json::json!({"type":"assistant","timestamp":at,"message":{"role":"assistant","stop_reason":stop,
            "content":[{"type":"text","text":text}]}})
        .to_string()
    }

    /// A conversation keeps every word the agent wrote and each tool call's
    /// id; a keeper's runs keep neither.
    #[test]
    fn a_transcript_keeps_whole_texts_and_call_ids() {
        let long = format!("`cargo test` passes.\n{}", "more ".repeat(300));
        let lines = vec![
            user("2026-12-04T10:00:00Z", "fix it"),
            tool(
                "2026-12-04T10:00:01Z",
                "toolu_1",
                "Task",
                serde_json::json!({"description":"Find the bug","prompt":"look"}),
            ),
            result("2026-12-04T10:00:09Z", "toolu_1", false),
            say("2026-12-04T10:00:10Z", &long, "end_turn"),
        ];
        let runs = transcript(lines.iter().map(String::as_str), &roots(), false);
        let say_step = runs[0].steps.last().unwrap();
        assert_eq!(say_step.detail, long.trim());
        assert_eq!(runs[0].steps[0].id, "toolu_1");
        assert_eq!(
            step_line(say_step, false),
            "Said `cargo test` passes.",
            "a text that opens with code is not swapped for its whole body"
        );
        let kept = parse(&lines);
        assert!(kept[0].steps.iter().all(|s| s.id.is_empty()));
        assert!(kept[0].steps.last().unwrap().detail.is_empty());
    }

    #[test]
    fn the_model_is_the_newest_assistant_messages() {
        let lines = [
            r#"{"type":"user","message":{"role":"user","content":"hi"}}"#,
            r#"{"type":"assistant","message":{"role":"assistant","model":"claude-opus-4","content":[]}}"#,
            r#"{"type":"assistant","message":{"role":"assistant","model":"claude-sonnet-4","content":[]}}"#,
            // Claude Code's own error messages carry a placeholder.
            r#"{"type":"assistant","message":{"role":"assistant","model":"<synthetic>","content":[]}}"#,
            "not json",
        ];
        let seen = |id: &str, name: &str| {
            Some(SeenModel {
                id: id.into(),
                name: name.into(),
            })
        };
        assert_eq!(
            last_model(lines.into_iter()),
            seen("claude-sonnet-4", "Sonnet 4")
        );
        // OMP: `type: message`, the role inside.
        let omp =
            [r#"{"type":"message","message":{"role":"assistant","model":"z-ai/glm-5.3-flash"}}"#];
        assert_eq!(
            last_model(omp.into_iter()),
            seen("z-ai/glm-5.3-flash", "z-ai/glm-5.3-flash")
        );
        // An answer that names its provider apart reads as OMP's selector.
        let routed = [
            r#"{"type":"message","message":{"role":"assistant","model":"z-ai/glm-5.3","provider":"openrouter"}}"#,
        ];
        assert_eq!(
            last_model(routed.into_iter()),
            seen("openrouter/z-ai/glm-5.3", "openrouter/z-ai/glm-5.3")
        );
        // A `/model` switch is a line of its own, newer than the last answer.
        let switched = [
            r#"{"type":"model_change","model":"openrouter/z-ai/glm-5.3"}"#,
            routed[0],
            r#"{"type":"model_change","model":"openrouter/google/gemini-4-neon","role":"temporary"}"#,
        ];
        assert_eq!(
            last_model(switched.into_iter()),
            seen(
                "openrouter/google/gemini-4-neon",
                "openrouter/google/gemini-4-neon"
            )
        );
        assert_eq!(last_model(["{}"].into_iter()), None);
        assert_eq!(last_model(std::iter::empty::<&str>()), None);
    }

    #[test]
    fn a_fresh_session_shows_the_model_claude_code_starts_on() {
        let seen = |id: &str, name: &str| {
            Some(SeenModel {
                id: id.into(),
                name: name.into(),
            })
        };
        let user = r#"{"model":"claude-fable-5-2"}"#;
        let project = r#"{"permissions":{}}"#;
        // The command line wins, then the environment, then the settings.
        assert_eq!(
            claude_launch_model(
                "claude --session-id x --model claude-opus-5-5",
                Some("sonnet"),
                &[project, user]
            ),
            seen("claude-opus-5-5", "Opus 5.5")
        );
        assert_eq!(
            claude_launch_model("claude --model=haiku", None, &[]),
            seen("haiku", "haiku")
        );
        assert_eq!(
            claude_launch_model("claude", Some("sonnet"), &[user]),
            seen("sonnet", "sonnet")
        );
        assert_eq!(
            claude_launch_model("claude", None, &[project, user]),
            seen("claude-fable-5-2", "Fable 5.2")
        );
        assert_eq!(
            claude_launch_model("claude", None, &[project, "not json"]),
            None
        );
    }

    /// The chip follows a `/model` switch at once, as the terminal does, not
    /// at the agent's next answer, and shows the name the terminal shows.
    #[test]
    fn a_model_switch_shows_before_the_next_answer() {
        let reply = r#"{"type":"assistant","message":{"role":"assistant","model":"claude-opus-5-5","content":[]}}"#;
        let seen = |id: &str, name: &str| {
            Some(SeenModel {
                id: id.into(),
                name: name.into(),
            })
        };
        assert_eq!(
            last_model([reply].into_iter()),
            seen("claude-opus-5-5", "Opus 5.5")
        );
        // Claude Code's two spellings of a command's output.
        let user = r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>Set model to `Fable 5.2` and saved as your default for new sessions</local-command-stdout>"}}"#;
        let system = r#"{"type":"system","subtype":"local_command","content":"<local-command-stdout>Set model to \u001b[1mSonnet 5.5\u001b[22m</local-command-stdout>"}"#;
        let kept = r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>Kept model as `Opus 5.5`</local-command-stdout>"}}"#;
        assert_eq!(
            last_model([reply, user].into_iter()),
            seen("claude-fable-5-2", "Fable 5.2")
        );
        assert_eq!(
            last_model([reply, system].into_iter()),
            seen("claude-sonnet-5-5", "Sonnet 5.5")
        );
        assert_eq!(
            last_model([user, kept].into_iter()),
            seen("claude-opus-5-5", "Opus 5.5")
        );
        let default = r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>Set model to `Default (Opus 5.5)`</local-command-stdout>"}}"#;
        assert_eq!(
            last_model([default].into_iter()),
            seen("claude-opus-5-5", "Opus 5.5")
        );
        let marked = r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>Set model to `Opus 5.6 (default)` and saved as your default for new sessions</local-command-stdout>"}}"#;
        assert_eq!(
            last_model([marked].into_iter()),
            seen("claude-opus-5-6", "Opus 5.6")
        );
        // A cancelled picker says nothing.
        let cancel = r#"{"type":"system","subtype":"local_command","content":"<local-command-stdout>Cancelled</local-command-stdout>","commandRun":{"command":"model"}}"#;
        assert_eq!(
            last_model([reply, cancel].into_iter()),
            seen("claude-opus-5-5", "Opus 5.5")
        );
        // The attachment Claude Code writes with the switch names both, even
        // for a model clash does not list; an older one names a switch's id.
        let attach = r#"{"type":"attachment","attachment":{"type":"model","identity":{"modelId":"claude-mythos-1","marketingName":"Mythos 1"}}}"#;
        assert_eq!(
            last_model([reply, attach].into_iter()),
            seen("claude-mythos-1", "Mythos 1")
        );
        let to_mythos = r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>Set model to `Mythos 1`</local-command-stdout>"}}"#;
        assert_eq!(
            last_model([attach, reply, to_mythos].into_iter()),
            seen("claude-mythos-1", "Mythos 1")
        );
    }

    #[test]
    fn the_mode_is_the_newest_the_transcript_records() {
        let lines = [
            r#"{"type":"user","permissionMode":"auto","message":{}}"#,
            r#"{"type":"permission-mode","permissionMode":"plan"}"#,
            r#"{"type":"user","message":{"content":"say \"permissionMode\""}}"#,
        ];
        assert_eq!(last_mode(lines.into_iter()), Some("plan".to_string()));
        assert_eq!(last_mode(["{}", "nope"].into_iter()), None);
    }

    #[test]
    fn the_effort_is_the_newest_the_transcript_records() {
        let claude = [
            r#"{"type":"api-request","querySource":"repl_main_thread","params":{"output_config":{"effort":"medium"}}}"#,
            r#"{"type":"api-request","querySource":"repl_main_thread","params":{"output_config":{"effort":"high"}}}"#,
            // A side request (a compaction, a title) is not the session's effort.
            r#"{"type":"api-request","querySource":"compact","params":{"output_config":{"effort":"low"}}}"#,
            r#"{"type":"assistant","message":{"role":"assistant","content":[]}}"#,
        ];
        assert_eq!(last_effort(claude.into_iter()), Some("high".to_string()));
        let omp = [
            r#"{"type":"thinking_level_change","thinkingLevel":"high","configured":null}"#,
            r#"{"type":"thinking_level_change","thinkingLevel":"off","configured":"off"}"#,
            r#"{"type":"message","message":{"role":"assistant","content":[]}}"#,
        ];
        assert_eq!(last_effort(omp.into_iter()), Some("off".to_string()));
        assert_eq!(last_effort(["{}", "nope"].into_iter()), None);
        assert_eq!(
            last_effort([r#"{"type":"api-request","params":{}}"#].into_iter()),
            None
        );
    }

    #[test]
    fn long_texts_long_turns_and_every_question_are_kept_whole() {
        let long = "word ".repeat(20_000);
        let mut lines = vec![
            serde_json::json!({"type":"user","message":{"role":"user","content":long}}).to_string(),
        ];
        for i in 0..600 {
            lines.push(serde_json::json!({"type":"assistant","message":{"role":"assistant","content":[
                {"type":"tool_use","id":format!("t{i}"),"name":"Read","input":{"file_path":"/a"}}]}}).to_string());
        }
        let question = "why ".repeat(100);
        lines.push(
            serde_json::json!({"type":"assistant","message":{"role":"assistant","content":[
            {"type":"text","text":long},
            {"type":"tool_use","id":"q","name":"AskUserQuestion","input":{"questions":[
                {"question":question},{"question":"And then?"}]}}]}})
            .to_string(),
        );
        let turns = transcript(lines.iter().map(String::as_str), &roots(), false);
        let turn = &turns[0];
        assert_eq!((turn.steps.len(), turn.skipped), (602, 0));
        assert_eq!(turn.prompt, long.trim());
        assert_eq!(turn.answer, long.trim());
        assert_eq!(turn.steps[600].detail, long.trim());
        assert_eq!(
            turn.steps[601].detail,
            format!("{}\n\nAnd then?", question.trim())
        );
    }

    #[test]
    fn a_subagent_card_reads_its_meta_and_runs() {
        let lines = [
            user("2026-12-04T10:00:00Z", "Find the bug in auth"),
            tool(
                "2026-12-04T10:00:01Z",
                "a",
                "Edit",
                serde_json::json!({"file_path":"/u/work/src/a.rs"}),
            ),
            result("2026-12-04T10:00:02Z", "a", false),
            say("2026-12-04T10:00:05Z", "Found it: a typo.", "end_turn"),
        ];
        let runs = transcript(lines.iter().map(String::as_str), &roots(), true);
        let meta = serde_json::json!({"agentType":"Explore","description":"Find the bug","toolUseId":"toolu_1","model":"haiku","finished":true});
        let a = agent_summary("agent-1", &meta, &runs, false);
        assert_eq!(
            (
                a.agent_type.as_str(),
                a.description.as_str(),
                a.tool_use_id.as_str()
            ),
            ("Explore", "Find the bug", "toolu_1")
        );
        assert_eq!(
            (a.state.as_str(), a.task.as_str(), a.line.as_str()),
            ("finished", "Find the bug in auth", "Found it: a typo.")
        );
        assert_eq!((a.tools, a.files, a.turns), (1, 1, 1));
        assert!(a.ended_at > a.started_at);

        let working = transcript(lines[..2].iter().map(String::as_str), &roots(), true);
        let w = agent_summary("agent-1", &serde_json::json!({}), &working, true);
        assert_eq!(
            (w.state.as_str(), w.line.as_str()),
            ("working", "Editing src/a.rs")
        );
        assert_eq!(
            agent_summary("agent-1", &serde_json::json!({}), &working, false).state,
            "stopped"
        );
        let finished = agent_summary("x", &serde_json::json!({"finished": true}), &working, false);
        assert_eq!(finished.state, "finished", "its meta says it finished");
        assert_eq!(
            agent_summary("x", &serde_json::json!({}), &[], true).state,
            "working"
        );
    }

    #[test]
    fn a_command_reads_as_what_it_is_for() {
        let cmd = Step {
            doing: "Running".into(),
            done: "Ran".into(),
            what: "`gh pr list`".into(),
            detail: "Find PRs".into(),
            ..Default::default()
        };
        assert_eq!(step_line(&cmd, true), "Find PRs");
        let bare = Step {
            detail: String::new(),
            ..cmd.clone()
        };
        assert_eq!(step_line(&bare, true), "Running `gh pr list`");
        assert_eq!(step_line(&bare, false), "Ran `gh pr list`");
        let grep = Step {
            doing: "Searching for".into(),
            done: "Searched for".into(),
            what: "\"x\"".into(),
            detail: "src".into(),
            ..Default::default()
        };
        assert_eq!(
            step_line(&grep, false),
            "Searched for \"x\"",
            "another tool's detail is no line"
        );
    }

    #[test]
    fn a_keeper_run_reads_as_steps_in_words_and_ends_finished() {
        let lines = vec![
            user("2026-12-04T19:55:31Z", "<pasted_content id=\"9\">[clash keeper call · schedule · Fri 20:55] Run the sweep.</pasted_content>"),
            tool("2026-12-04T19:55:34Z", "a", "Read", serde_json::json!({"file_path": format!("{HOME}/charter.md")})),
            result("2026-12-04T19:55:34Z", "a", false),
            tool("2026-12-04T19:55:36Z", "b", "Bash", serde_json::json!({"command":"gh search prs \"x\" --json url\nmore","description":"Find PRs"})),
            result("2026-12-04T19:55:40Z", "b", true),
            tool("2026-12-04T19:55:41Z", "c", "Write", serde_json::json!({"file_path": format!("{HOME}/outbox/start/o-r-1.json"),
                "content": "{\"name\":\"Review r#1\",\"cwd\":\"/u/work/r\"}"})),
            result("2026-12-04T19:55:42Z", "c", false),
            tool("2026-12-04T19:55:43Z", "d", "Write", serde_json::json!({"file_path": format!("{HOME}/notebook.md"),"content":"# N"})),
            result("2026-12-04T19:55:44Z", "d", false),
            say("2026-12-04T19:55:52Z", "Started one review.\nDetails…", "end_turn"),
        ];
        let runs = parse(&lines);
        assert_eq!(runs.len(), 1);
        let r = &runs[0];
        assert_eq!(
            r.prompt, "[clash keeper call · schedule · Fri 20:55] Run the sweep.",
            "the paste wrapper is gone"
        );
        assert_eq!(r.end, RunEnd::Finished);
        assert_eq!(r.answer, "Started one review.\nDetails…");
        let words: Vec<String> = r
            .steps
            .iter()
            .map(|s| format!("{} {}", s.done, s.what))
            .collect();
        assert_eq!(
            words,
            [
                "Read charter.md",
                "Ran `gh search prs \"x\" --json url`",
                "Asked clash to start Review r#1",
                "Updated its notebook",
                "Said Started one review.",
            ]
        );
        assert!(r.steps[1].failed, "an error result marks its step");
        assert_eq!(r.steps[1].detail, "Find PRs");
        assert_eq!(r.steps[2].kind, "start");
        assert_eq!(r.started, ["Review r#1"]);
        assert_eq!(r.files, ["outbox/start/o-r-1.json", "notebook.md"]);
        assert_eq!(r.tools, 4);
        assert_eq!(r.started_at, 1796414131000);
        assert_eq!(r.ended_at, 1796414152000);
    }

    #[test]
    fn a_run_keeps_what_its_gh_commands_and_starts_show() {
        // Claude Code's shapes: a tool result is a string or a list of text
        // items, and an error carries `is_error`.
        let out = |at: &str, id: &str, error: bool, content: Value| {
            serde_json::json!({"type":"user","timestamp":at,"message":{"role":"user",
                "content":[{"type":"tool_result","tool_use_id":id,"is_error":error,"content":content}]}})
            .to_string()
        };
        let lines = vec![
            user(
                "2026-12-04T10:00:00Z",
                "[clash keeper call · schedule · Fri 10:00]\nGo.",
            ),
            tool(
                "2026-12-04T10:00:01Z",
                "t1",
                "Bash",
                serde_json::json!({
                "command":"gh search prs --review-requested=@me --json number,title,repository,url"}),
            ),
            out(
                "2026-12-04T10:00:02Z",
                "t1",
                false,
                serde_json::json!([{"type":"text","text":
                "[{\"number\":412,\"title\":\"Rate-limit the export endpoint\",\"repository\":{\"nameWithOwner\":\"acme/api\"},\"url\":\"https://github.com/acme/api/pull/412\"}]"}]),
            ),
            tool(
                "2026-12-04T10:00:03Z",
                "t2",
                "Write",
                serde_json::json!({
                "file_path": format!("{HOME}/outbox/start/api-412.json"),
                "content":"{\"cwd\":\"/u/work\",\"name\":\"Review api#412\",\"skill\":\"clash-pr-review\",\"prompt\":\"https://github.com/acme/api/pull/412\"}"}),
            ),
            out("2026-12-04T10:00:04Z", "t2", false, serde_json::json!("ok")),
            tool(
                "2026-12-04T10:00:05Z",
                "t3",
                "Bash",
                serde_json::json!({
                "command":"gh pr comment 9 --repo acme/web --body hello"}),
            ),
            out(
                "2026-12-04T10:00:06Z",
                "t3",
                true,
                serde_json::json!("GraphQL: Resource not accessible\nmore"),
            ),
            say("2026-12-04T10:00:07Z", "Started one review.", "end_turn"),
        ];
        let runs = parse(&lines);
        let found: Vec<String> = runs[0]
            .found
            .iter()
            .map(|r| {
                format!(
                    "{} {} [{}] {}{}",
                    r.did, r.reference, r.outcome, r.title, r.summary
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                "started a review of acme/api#412 [ok] Rate-limit the export endpoint",
                "tried acme/web#9 [failed] comment failed: GraphQL: Resource not accessible",
            ]
        );
        assert_eq!(
            (
                runs[0].found[0].session.as_str(),
                runs[0].found[0].start.as_str()
            ),
            ("Review api#412", "api-412")
        );
    }

    #[test]
    fn an_answer_reads_as_plain_words_in_one_line() {
        for (md, want) in [
            ("Triaged **3** new issues:\n- a", "Triaged 3 new issues: a"),
            ("Found:\n\n- a\n- **b**\n1. c\n- d", "Found: a; b; c"),
            ("Nothing new:", "Nothing new:"),
            ("## Done\nmore", "Done"),
            ("- one item", "one item"),
            ("2. second", "second"),
            ("plain `code`", "plain `code`"),
        ] {
            assert_eq!(plain_line(md), want, "{md}");
        }
    }

    #[test]
    fn a_usage_limit_fails_the_run_with_its_line() {
        let err = serde_json::json!({"type":"assistant","timestamp":"2026-12-04T19:25:10Z","isApiErrorMessage":true,
            "apiErrorParams":{"plan_limit_line":"You've hit your 5-hour limit · resets 9pm"},
            "message":{"role":"assistant","stop_reason":"stop_sequence","content":[{"type":"text","text":"You've hit your 5-hour limit · resets 9pm"}]}})
        .to_string();
        let runs = parse(&[
            user("2026-12-04T19:25:10Z", "[clash keeper call · schedule] go"),
            err,
        ]);
        assert_eq!(runs[0].end, RunEnd::Failed);
        assert_eq!(runs[0].error, "You've hit your 5-hour limit · resets 9pm");
        assert_eq!(runs[0].answer, "", "an error is not an answer");
        assert_eq!(
            run_line(&runs[0], true),
            "You've hit your 5-hour limit · resets 9pm"
        );
    }

    #[test]
    fn a_run_mid_tool_is_working_and_says_what_it_is_doing() {
        let lines = vec![
            user("2026-12-04T10:00:00Z", "fix it"),
            say("2026-12-04T10:00:01Z", "Let me look.", "tool_use"),
            tool(
                "2026-12-04T10:00:02Z",
                "a",
                "Grep",
                serde_json::json!({"pattern":"fn main","path":"/u/work/src"}),
            ),
        ];
        let r = &parse(&lines)[0];
        assert_eq!(r.end, RunEnd::Working);
        assert_eq!(run_status(r, true), "working");
        assert_eq!(run_line(r, true), "Searching for \"fn main\"");
        assert_eq!(r.steps[1].detail, "src");
        assert_eq!(
            run_status(r, false),
            "stopped",
            "a working run whose session is gone stopped"
        );
    }

    #[test]
    fn a_turn_with_no_stop_reason_ends_on_claude_codes_idle_markers() {
        let system = |at: &str, subtype: &str, content: &str| {
            serde_json::json!({"type":"system","subtype":subtype,"timestamp":at,"content":content})
                .to_string()
        };
        let sidechain = serde_json::json!({"type":"system","subtype":"turn_duration","isSidechain":true,"timestamp":"2026-12-04T10:00:01Z"}).to_string();
        let ends = |lines: Vec<String>| {
            transcript(lines.iter().map(String::as_str), &roots(), false)
                .iter()
                .map(|r| r.end)
                .collect::<Vec<_>>()
        };
        // A prompt nothing answered, then the recap of an idle session.
        assert_eq!(
            ends(vec![
                user("2026-12-04T10:00:00Z", "cd"),
                system(
                    "2026-12-04T10:03:00Z",
                    "away_summary",
                    "I put together your daily."
                ),
            ]),
            [RunEnd::Stopped]
        );
        // A turn whose last reply carried no stop reason, closed by its duration.
        let open_say = serde_json::json!({"type":"assistant","timestamp":"2026-12-04T10:00:02Z","message":{"role":"assistant","content":[{"type":"text","text":"Done."}]}}).to_string();
        assert_eq!(
            ends(vec![
                user("2026-12-04T10:00:00Z", "go"),
                open_say,
                system("2026-12-04T10:00:03Z", "turn_duration", ""),
            ]),
            [RunEnd::Finished]
        );
        // An automatic continue that gave up leaves its turn where it stood.
        assert_eq!(
            ends(vec![
                user("2026-12-04T10:00:00Z", "go"),
                tool(
                    "2026-12-04T10:00:01Z",
                    "a",
                    "Bash",
                    serde_json::json!({"command":"ls"})
                ),
                system(
                    "2026-12-04T10:00:02Z",
                    "informational",
                    "Usage limit reached · set to continue automatically at 4:10pm"
                ),
            ]),
            [RunEnd::Working],
            "a continue still scheduled is no end"
        );
        assert_eq!(
            ends(vec![
                user("2026-12-04T10:00:00Z", "go"),
                tool("2026-12-04T10:00:01Z", "a", "Bash", serde_json::json!({"command":"ls"})),
                system("2026-12-04T10:20:00Z", "informational", "Automatic continue stopped · your login changed or ended · send a prompt to continue"),
            ]),
            [RunEnd::Stopped]
        );
        // A finished or interrupted turn keeps how it ended; a subagent's line is not its parent's.
        assert_eq!(
            ends(vec![
                user("2026-12-04T10:00:00Z", "first"),
                say("2026-12-04T10:00:01Z", "one", "end_turn"),
                system("2026-12-04T10:00:02Z", "turn_duration", ""),
                user("2026-12-04T10:00:03Z", "second"),
                user("2026-12-04T10:00:04Z", "[Request interrupted by user]"),
                system("2026-12-04T10:00:05Z", "away_summary", ""),
                user("2026-12-04T10:00:06Z", "third"),
                sidechain,
            ]),
            [RunEnd::Finished, RunEnd::Stopped, RunEnd::Working]
        );
    }

    #[test]
    fn prompts_split_runs_and_noise_or_interruptions_do_not() {
        let lines = vec![
            user("2026-12-04T10:00:00Z", "first"),
            say("2026-12-04T10:00:01Z", "one", "end_turn"),
            user("2026-12-04T10:00:02Z", "<command-name>/clear</command-name>"),
            user("2026-12-04T10:00:03Z", "second"),
            tool("2026-12-04T10:00:04Z", "a", "Bash", serde_json::json!({"command":"sleep 9"})),
            user("2026-12-04T10:00:05Z", "[Request interrupted by user for tool use]"),
            serde_json::json!({"type":"user","isMeta":true,"timestamp":"2026-12-04T10:00:06Z","message":{"role":"user","content":"skill text"}}).to_string(),
            serde_json::json!({"type":"user","isSidechain":true,"timestamp":"2026-12-04T10:00:06Z","message":{"role":"user","content":"sub"}}).to_string(),
            "not json".into(),
        ];
        let runs = parse(&lines);
        assert_eq!(
            runs.iter().map(|r| r.prompt.as_str()).collect::<Vec<_>>(),
            ["first", "second"]
        );
        assert_eq!(runs[0].end, RunEnd::Finished);
        assert_eq!(runs[1].end, RunEnd::Stopped);
    }

    /// A built-in that printed something is a turn in a conversation read
    /// whole, and still nothing in a keeper's runs.
    #[test]
    fn a_command_that_printed_is_a_turn_of_the_conversation_only() {
        let lines = vec![
            user(
                "2026-12-04T10:00:00Z",
                "<command-name>/model</command-name>\n<command-args>opus</command-args>",
            ),
            user(
                "2026-12-04T10:00:01Z",
                "<local-command-stdout>\u{1b}[1mSet model\u{1b}[0m to Opus</local-command-stdout>",
            ),
            user(
                "2026-12-04T10:00:02Z",
                "<command-name>/usage</command-name>",
            ),
            user(
                "2026-12-04T10:00:03Z",
                "<local-command-stdout>(no content)</local-command-stdout>",
            ),
            user("2026-12-04T10:00:04Z", "hello"),
        ];
        let turns = transcript(lines.iter().map(String::as_str), &Roots::default(), false);
        assert_eq!(
            turns
                .iter()
                .map(|r| (r.prompt.as_str(), r.answer.as_str(), r.end))
                .collect::<Vec<_>>(),
            [
                ("/model opus", "Set model to Opus", RunEnd::Finished),
                ("hello", "", RunEnd::Working)
            ]
        );
        assert_eq!(
            parse(&lines)
                .iter()
                .map(|r| r.prompt.as_str())
                .collect::<Vec<_>>(),
            ["hello"]
        );
    }

    /// A skill started as a slash command is a run once the agent answers it,
    /// prompt as typed; a built-in nobody answers is not.
    #[test]
    fn a_slash_command_the_agent_answers_is_a_run() {
        let cmd = "<command-message>clash-pr-review</command-message>\n<command-name>/clash-pr-review</command-name>\n<command-args>https://x/pull/7 Depth: standard.\n\n[started by keeper R]</command-args>";
        let lines = vec![
            user("2026-12-04T10:00:00Z", cmd),
            serde_json::json!({"type":"user","isMeta":true,"timestamp":"2026-12-04T10:00:00Z","message":{"role":"user","content":"Base directory for this skill"}}).to_string(),
            say("2026-12-04T10:00:05Z", "Posted the review.", "end_turn"),
            user("2026-12-04T10:00:06Z", "<command-name>/clear</command-name>"),
            user("2026-12-04T10:00:07Z", "next"),
            say("2026-12-04T10:00:08Z", "ok", "end_turn"),
        ];
        let runs = parse(&lines);
        assert_eq!(runs.len(), 2);
        assert_eq!(
            runs[0].prompt,
            "/clash-pr-review https://x/pull/7 Depth: standard.\n\n[started by keeper R]"
        );
        assert_eq!(
            (runs[0].end, runs[0].answer.as_str()),
            (RunEnd::Finished, "Posted the review.")
        );
        assert_eq!(runs[1].prompt, "next");
    }

    #[test]
    fn omp_transcripts_read_the_same_way() {
        let lines = [
            r#"{"type":"message","timestamp":"2026-12-04T10:00:00Z","message":{"role":"user","content":[{"type":"text","text":"update"}]}}"#,
            r#"{"type":"message","timestamp":"2026-12-04T10:00:01Z","message":{"role":"assistant","stopReason":"toolUse","content":[{"type":"toolCall","id":"c","name":"bash","arguments":{"command":"omp update","i":"Updating omp"}}]}}"#,
            r#"{"type":"message","timestamp":"2026-12-04T10:00:02Z","message":{"role":"toolResult","toolCallId":"c","isError":true,"content":[]}}"#,
            r#"{"type":"message","timestamp":"2026-12-04T10:00:03Z","message":{"role":"assistant","stopReason":"stop","content":[{"type":"text","text":"Updated."}]}}"#,
        ];
        let runs = parse_runs(lines, &roots());
        let r = &runs[0];
        assert_eq!(r.end, RunEnd::Finished);
        assert_eq!(r.steps[0].what, "`omp update`");
        assert_eq!(r.steps[0].detail, "Updating omp");
        assert!(r.steps[0].failed);
        assert_eq!(r.answer, "Updated.");
        let err = r#"{"type":"message","message":{"role":"assistant","stopReason":"error","errorMessage":"quota\nmore","content":[]}}"#;
        let failed = parse_runs([lines[0], err], &roots());
        assert_eq!(
            (failed[0].end, failed[0].error.as_str()),
            (RunEnd::Failed, "quota")
        );
    }

    #[test]
    fn the_plan_follows_todowrite_and_the_task_tools() {
        let lines = vec![
            user("2026-12-04T10:00:00Z", "go"),
            tool(
                "2026-12-04T10:00:01Z",
                "a",
                "TodoWrite",
                serde_json::json!({"todos":[
                {"content":"Read","status":"completed"},{"content":"Fix","status":"in_progress"},{"content":"Test","status":"pending"}]}),
            ),
        ];
        let todos: Vec<(String, String)> = parse(&lines)[0]
            .todos
            .iter()
            .map(|t| (t.text.clone(), t.state.clone()))
            .collect();
        assert_eq!(
            todos,
            [
                ("Read".into(), "done".into()),
                ("Fix".into(), "in-progress".into()),
                ("Test".into(), "pending".into())
            ]
        );
        let lines = vec![
            user("2026-12-04T10:00:00Z", "go"),
            tool(
                "2026-12-04T10:00:01Z",
                "a",
                "TaskCreate",
                serde_json::json!({"subject":"One"}),
            ),
            tool(
                "2026-12-04T10:00:02Z",
                "b",
                "TaskCreate",
                serde_json::json!({"subject":"Two"}),
            ),
            tool(
                "2026-12-04T10:00:03Z",
                "c",
                "TaskUpdate",
                serde_json::json!({"taskId":"2","status":"in_progress"}),
            ),
        ];
        let r = &parse(&lines)[0];
        assert_eq!(r.todos[1].state, "in-progress");
        assert_eq!(r.todos[0].state, "pending");
    }

    fn omp(id: &str, message: Value) -> String {
        serde_json::json!({"type":"message","id":id,"timestamp":"2026-12-04T10:00:05Z","message":message})
            .to_string()
    }

    /// OMP marks a message typed mid-turn, and shows a finished background
    /// job as a line of its own.
    #[test]
    fn what_reaches_a_working_agent_is_a_step_of_its_turn() {
        let job = serde_json::json!({"type":"custom_message","display":true,
            "timestamp":"2026-12-04T10:00:07Z","details":{"jobs":[{"jobId":"bg_1","label":"cargo test"}]}})
        .to_string();
        let mut lines = vec![
            omp("a", serde_json::json!({"role":"user","content":"go"})),
            omp(
                "b",
                serde_json::json!({"role":"assistant","stopReason":"toolUse","content":[{"type":"text","text":"on it"}]}),
            ),
            omp(
                "c",
                serde_json::json!({"role":"user","steering":true,"content":"use the other file"}),
            ),
            job.clone(),
        ];
        let read = |lines: &[String]| {
            let mut c = Conversation::new(false);
            for l in lines {
                c.feed(l, &roots());
            }
            c.newest(9)
        };
        let turns = read(&lines);
        assert_eq!(turns.len(), 1);
        let steps: Vec<_> = turns[0]
            .steps
            .iter()
            .map(|s| (s.kind.as_str(), s.done.as_str(), s.what.as_str()))
            .collect();
        assert_eq!(
            steps,
            [
                ("say", "Said", "on it"),
                ("you", "You said", "use the other file"),
                ("tool", "Heard from", "cargo test"),
            ]
        );
        // Once the turn is over, the job starts one of its own.
        lines.insert(
            3,
            omp(
                "d",
                serde_json::json!({"role":"assistant","stopReason":"stop","content":[{"type":"text","text":"done"}]}),
            ),
        );
        let turns = read(&lines);
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[1].prompt, format!("{BACKGROUND_DONE}: cargo test"));
    }

    #[test]
    fn a_call_that_starts_several_subagents_has_a_step_for_each() {
        let mut c = Conversation::new(false);
        for l in [
            omp("a", serde_json::json!({"role":"user","content":"go"})),
            omp(
                "b",
                serde_json::json!({"role":"assistant","content":[{"type":"toolCall","id":"c1","name":"task",
                    "arguments":{"tasks":[{"task":"Review A"},{"task":"Review B"}]}}]}),
            ),
        ] {
            c.feed(&l, &roots());
        }
        let turn = &c.newest(1)[0];
        let steps: Vec<_> = turn
            .steps
            .iter()
            .map(|s| (s.id.as_str(), s.what.as_str()))
            .collect();
        assert_eq!(steps, [("c1", "Review A"), ("c1#1", "Review B")]);
        assert_eq!(turn.tools, 1, "one call");
    }

    #[test]
    fn omps_question_form_reads_as_its_questions() {
        let form = "<form><fieldset><legend>Which color?</legend><label>Red</label></fieldset>\
                    <fieldset><legend>Which size?</legend></fieldset></form>";
        assert_eq!(
            questions(&serde_json::json!({"html":form,"i":"Asking two"})),
            ["Which color?", "Which size?"]
        );
        let bare = serde_json::json!({"html":"<form><label>Apple</label></form>","i":"Asking which fruits"});
        assert_eq!(questions(&bare), ["Asking which fruits"]);
        assert!(questions(&Value::Null).is_empty());
    }

    #[test]
    fn omps_patches_and_plans_are_read() {
        assert_eq!(
            path_of(&serde_json::json!({"input":"[src/a.rs#1f2e]\n@@ -1 +1 @@"})),
            "src/a.rs"
        );
        assert_eq!(path_of(&serde_json::json!({"input":"no header"})), "");
        let msg = serde_json::json!({"details":{"phases":[
            {"name":"One","tasks":[{"content":"Read","status":"completed"}]},
            {"name":"Two","tasks":[{"content":"Write","status":"in_progress"}]}]}});
        let plan: Vec<_> = plan_in(&msg)
            .unwrap()
            .into_iter()
            .map(|t| (t.text, t.state))
            .collect();
        assert_eq!(
            plan,
            [
                ("Read".to_string(), "done".to_string()),
                ("Write".to_string(), "in-progress".to_string())
            ]
        );
        assert!(plan_in(&serde_json::json!({"details":{}})).is_none());
    }

    #[test]
    fn tools_are_named_in_words() {
        let d = |name: &str, input: Value| {
            let s = steps_of(name, &input, &roots(), 0).remove(0);
            format!("{} {}", s.doing, s.what)
        };
        assert_eq!(
            d("Edit", serde_json::json!({"file_path":"/u/work/src/a.rs"})),
            "Editing src/a.rs"
        );
        assert_eq!(
            d("Read", serde_json::json!({"file_path":"/u/notes.md"})),
            "Reading ~/notes.md"
        );
        assert_eq!(
            d("WebFetch", serde_json::json!({"url":"https://x.dev"})),
            "Fetching https://x.dev"
        );
        assert_eq!(
            d("Task", serde_json::json!({"description":"review the API"})),
            "Asking a subagent to review the API"
        );
        assert_eq!(
            d("mcp__claude_ai_Slack__slack_send_message", Value::Null),
            "Calling Slack · slack send message"
        );
        assert_eq!(
            d("Skill", serde_json::json!({"skill":"clash-pr-review"})),
            "Using the clash-pr-review skill"
        );
        assert_eq!(
            d(
                "AskUserQuestion",
                serde_json::json!({"questions":[{"question":"Which repo?"}]})
            ),
            "Asking you Which repo?"
        );
        assert_eq!(d("Frobnicate", Value::Null), "Using Frobnicate");
        let w = |rel: &str, content: &str| {
            let s = write_step(
                &format!("{HOME}/{rel}"),
                &serde_json::json!({"content":content}),
                &roots(),
                0,
            );
            format!("{} {}", s.done, s.what)
        };
        assert_eq!(w("outbox/c1.md", "hi"), "Wrote its reply");
        assert_eq!(
            w("outbox/items/a.json", r#"{"title":"Fix CI"}"#),
            "Proposed a workflow item: Fix CI"
        );
        assert_eq!(
            w("outbox/start/x.json", "not json"),
            "Asked clash to start a session"
        );
    }

    #[test]
    fn calls_pair_with_the_runs_they_started() {
        let call = |id: &str, sent_at: i64, state: CallState| Call {
            id: id.into(),
            sent_at,
            state,
            ..Default::default()
        };
        let run = |at: i64, prompt: &str| Run {
            started_at: at,
            prompt: prompt.into(),
            ..Default::default()
        };
        let mut runs = vec![
            run(100_000, "[clash keeper call · schedule] a"),
            run(150_000, "typed by you"),
            run(200_000, "[clash keeper call · you] b"),
            run(500_000, "[clash keeper call · signal] c"),
        ];
        let calls = [
            call("c1", 101_000, CallState::Sent),
            call("c2", 199_000, CallState::Sent),
            call("c3", 900_000, CallState::Pending),
            // Its agent never started: it must not take c5's run.
            call("c4", 300_000, CallState::Sent),
            call("c5", 520_000, CallState::Sent),
        ];
        match_calls(&mut runs, &calls);
        let ids: Vec<&str> = runs.iter().map(|r| r.call_id.as_str()).collect();
        assert_eq!(ids, ["c1", "", "c2", "c5"]);
    }

    #[test]
    fn a_tail_starting_inside_a_run_still_shows_that_run() {
        let lines = [
            r#"{"type":"assistant","timestamp":"2026-12-04T10:00:05Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"gh pr list"}}]}}"#,
        ];
        let roots = Roots {
            home: "/k",
            cwd: "/w",
            user: "/u",
        };
        let runs = parse_runs(lines, &roots);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].prompt, EARLIER_PROMPT);
        assert_eq!(runs[0].end, RunEnd::Working);
        assert_eq!(runs[0].steps.len(), 1);
    }

    #[test]
    fn a_prompt_naming_its_call_pairs_by_id_however_close_the_calls() {
        let call = |id: &str, sent_at: i64| Call {
            id: id.into(),
            sent_at,
            state: CallState::Sent,
            ..Default::default()
        };
        let run = |at: i64, id: &str| Run {
            started_at: at,
            prompt: format!(
                "[clash keeper call · you] x\nReport: write /k/outbox/report/{id}.json — y"
            ),
            ..Default::default()
        };
        // Two calls ten seconds apart; the second's run started first.
        let mut runs = vec![run(100_000, "b"), run(105_000, "a")];
        match_calls(&mut runs, &[call("a", 100_000), call("b", 110_000)]);
        let ids: Vec<&str> = runs.iter().map(|r| r.call_id.as_str()).collect();
        assert_eq!(ids, ["b", "a"]);
    }

    #[test]
    fn a_message_typed_mid_turn_is_a_step_of_that_turn() {
        let queued = |mode: &str, origin: &str, text: &str| {
            serde_json::json!({"type":"attachment","timestamp":"2026-12-04T10:00:02Z",
                "attachment":{"type":"queued_command","commandMode":mode,
                    "origin":{"kind":origin},"prompt":text}})
            .to_string()
        };
        let lines = vec![
            user("2026-12-04T10:00:00Z", "go"),
            tool("2026-12-04T10:00:01Z", "t1", "Read", serde_json::json!({})),
            queued("prompt", "human", "also check the tests"),
            queued("prompt", "peer", "a subagent's report"),
            queued(
                "task-notification",
                "task-notification",
                "<task-notification>",
            ),
            say("2026-12-04T10:00:03Z", "done", "end_turn"),
        ];
        let runs = parse(&lines);
        assert_eq!(runs.len(), 1);
        let kinds: Vec<&str> = runs[0].steps.iter().map(|s| s.kind.as_str()).collect();
        assert_eq!(kinds.iter().filter(|k| **k == "you").count(), 1);
        let you = runs[0].steps.iter().find(|s| s.kind == "you").unwrap();
        assert_eq!(you.detail, "also check the tests");
    }

    #[test]
    fn lines_nobody_typed_start_no_turn_of_yours() {
        let flagged = |flag: &str| {
            serde_json::json!({"type":"user","timestamp":"2026-12-04T10:00:02Z", flag: true,
                "message":{"role":"user","content":"This session is being continued"}})
            .to_string()
        };
        let lines = vec![
            user("2026-12-04T10:00:00Z", "go"),
            tool("2026-12-04T10:00:01Z", "t1", "Read", serde_json::json!({})),
            flagged("isCompactSummary"),
            say("2026-12-04T10:00:03Z", "done", "end_turn"),
        ];
        let runs = parse(&lines);
        assert_eq!(
            runs.len(),
            1,
            "the summary neither cuts the turn nor starts one"
        );
        assert_eq!(runs[0].end, RunEnd::Finished);

        let woke = serde_json::json!({"type":"user","timestamp":"2026-12-04T10:01:00Z",
            "origin":{"kind":"task-notification"},
            "message":{"role":"user","content":"<task-notification>\n<task-id>x</task-id>\n<summary>Build passed</summary>\n</task-notification>"}})
        .to_string();
        let runs = parse(&[woke]);
        assert_eq!(runs[0].prompt, "A background task finished: Build passed");
    }

    #[test]
    fn a_picture_sent_alone_starts_its_own_turn() {
        let picture = serde_json::json!({"type":"user","timestamp":"2026-12-04T10:01:00Z",
            "message":{"role":"user","content":[{"type":"image","source":{}}]}})
        .to_string();
        let lines = vec![
            user("2026-12-04T10:00:00Z", "go"),
            say("2026-12-04T10:00:01Z", "first", "end_turn"),
            picture,
            say("2026-12-04T10:01:01Z", "second", "end_turn"),
        ];
        let runs = parse(&lines);
        assert_eq!(runs.len(), 2);
        assert_eq!(
            (runs[0].answer.as_str(), runs[1].prompt.as_str()),
            ("first", "[image]")
        );
    }

    #[test]
    fn a_failed_result_marks_its_own_step_past_the_cap() {
        let mut lines = vec![user("2026-12-04T10:00:00Z", "go")];
        for i in 0..MAX_STEPS {
            lines.push(tool(
                "2026-12-04T10:00:01Z",
                &format!("t{i}"),
                "Read",
                serde_json::json!({}),
            ));
        }
        // Two calls in parallel: the second is pushed before the first's result.
        lines.push(tool(
            "2026-12-04T10:00:02Z",
            "a",
            "Read",
            serde_json::json!({}),
        ));
        lines.push(tool(
            "2026-12-04T10:00:02Z",
            "b",
            "Read",
            serde_json::json!({}),
        ));
        lines.push(result("2026-12-04T10:00:03Z", "a", true));
        let r = &parse(&lines)[0];
        let failed: Vec<usize> = (0..r.steps.len()).filter(|i| r.steps[*i].failed).collect();
        assert_eq!(failed, vec![r.steps.len() - 2]);
    }

    #[test]
    fn a_refusal_ends_the_turn() {
        let lines = vec![
            user("2026-12-04T10:00:00Z", "go"),
            say("2026-12-04T10:00:01Z", "no", "refusal"),
        ];
        assert_eq!(parse(&lines)[0].end, RunEnd::Finished);
    }

    #[test]
    fn newest_keeps_the_latest_runs_and_steps_are_capped() {
        let runs: Vec<Run> = (0..20)
            .map(|i| Run {
                started_at: i,
                ..Default::default()
            })
            .collect();
        let kept = newest(runs);
        assert_eq!(kept.len(), MAX_RUNS);
        assert_eq!(kept[0].started_at, 8);
        let mut lines = vec![user("2026-12-04T10:00:00Z", "go")];
        for i in 0..(MAX_STEPS + 5) {
            lines.push(tool(
                "2026-12-04T10:00:01Z",
                &format!("t{i}"),
                "Read",
                serde_json::json!({"file_path":"/u/work/a"}),
            ));
        }
        let r = &parse(&lines)[0];
        assert_eq!((r.steps.len(), r.skipped), (MAX_STEPS, 5));
    }

    #[test]
    fn a_conversation_names_its_pictures_and_never_carries_them() {
        let png = serde_json::json!({"type":"base64","media_type":"image/png","data":"iVBORw0K"});
        let prompt =
            serde_json::json!({"type":"user","uuid":"u-1","timestamp":"2026-12-04T10:00:00Z",
            "message":{"role":"user","content":[
                {"type":"image","source":png},
                {"type":"image","source":{"type":"base64","media_type":"image/tiff","data":"AAAA"}},
                {"type":"text","text":"[Image #1] like this"}]}})
            .to_string();
        let call = serde_json::json!({"type":"assistant","timestamp":"2026-12-04T10:00:01Z",
            "message":{"role":"assistant","content":[{"type":"tool_use","id":"c1","name":"Read","input":{"file_path":"/w/a.png"}}]}})
        .to_string();
        let result = serde_json::json!({"type":"user","uuid":"u-2","timestamp":"2026-12-04T10:00:02Z",
            "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"c1","content":[
                {"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"/9j/4AAQ"}}]}]}})
        .to_string();
        let lines = [prompt.clone(), call, result.clone()];
        let runs = transcript(lines.iter().map(String::as_str), &Roots::default(), false);
        assert_eq!(
            runs[0].images,
            vec![Picture {
                id: "u-1:0".into(),
                mime: "image/png".into()
            }]
        );
        assert_eq!(runs[0].steps[0].images[0].id, "u-2:0");
        let json = serde_json::to_string(&runs).unwrap();
        assert!(
            !json.contains("iVBORw0K") && !json.contains("/9j/4AAQ"),
            "{json}"
        );
        // Fetched back by reference, from the line that holds it.
        assert_eq!(
            picture_in(&result, "u-2:0"),
            Some(("image/jpeg".into(), "/9j/4AAQ".into()))
        );
        assert_eq!(picture_in(&prompt, "u-1:0").unwrap().0, "image/png");
        assert_eq!(picture_in(&prompt, "u-1:1"), None, "a tiff is never listed");
        assert_eq!(picture_in(&result, "u-1:0"), None, "another line's id");
        // A keeper's runs keep no pictures.
        let runs = parse_runs(lines.iter().map(String::as_str), &Roots::default());
        assert!(runs[0].images.is_empty() && runs[0].steps[0].images.is_empty());
    }

    #[test]
    fn omp_pictures_read_too() {
        let lines = [
            r#"{"type":"message","id":"m1","message":{"role":"user","content":[{"type":"image","data":"R0lG","mimeType":"image/gif"},{"type":"text","text":"see"}]}}"#,
            r#"{"type":"message","id":"m2","message":{"role":"assistant","content":[{"type":"toolCall","id":"c","name":"read","arguments":{"path":"x.webp"}}],"stopReason":"toolUse"}}"#,
            r#"{"type":"message","id":"m3","message":{"role":"toolResult","toolCallId":"c","content":[{"type":"image","data":"UklG","mimeType":"image/webp"}]}}"#,
        ];
        let runs = transcript(lines, &Roots::default(), false);
        assert_eq!(runs[0].images[0].id, "m1:0");
        assert_eq!(runs[0].steps[0].images[0].id, "m3:0");
        assert_eq!(
            picture_in(lines[2], "m3:0"),
            Some(("image/webp".into(), "UklG".into()))
        );
    }

    #[test]
    fn a_picture_id_is_a_line_id_and_a_number() {
        assert!(is_picture_id("d0ccb669-44d6-432a-bf41-3f60f1d64f18:0"));
        assert!(is_picture_id("m3:12"));
        for bad in [
            "",
            "u-1",
            ":0",
            "u-1:",
            "u 1:0",
            "../x:0",
            "u-1:x",
            "u-1:12345",
        ] {
            assert!(!is_picture_id(bad), "{bad}");
        }
    }

    #[test]
    fn what_waits_in_the_agents_queue_is_known_until_it_reads_it() {
        let roots = Roots::default();
        let op = |op: &str, content: Option<&str>| {
            let mut v = serde_json::json!({"type":"queue-operation","operation":op,"timestamp":"2026-12-04T10:00:05Z"});
            if let Some(c) = content {
                v["content"] = c.into();
            }
            v.to_string()
        };
        let mut c = Conversation::new(false);
        let waits = |c: &Conversation| -> Vec<String> {
            c.waiting().iter().map(|w| w.text.clone()).collect()
        };
        c.feed(&user("2026-12-04T10:00:00Z", "go"), &roots);
        c.feed(&op("enqueue", Some("also the tests")), &roots);
        c.feed(&op("enqueue", Some("<task-notification>x")), &roots);
        c.feed(&op("enqueue", Some("ok")), &roots);
        assert_eq!(waits(&c), ["also the tests", "ok"]);
        assert!(c.waiting()[0].at > 0);
        // Read mid-turn: gone from the queue, a step of the turn.
        c.feed(&op("remove", Some("also the tests")), &roots);
        assert_eq!(waits(&c), ["ok"]);
        // A turn that ends takes the rest; the dequeue does not say what.
        c.feed(&op("enqueue", Some("look here")), &roots);
        c.feed(&op("dequeue", None), &roots);
        assert_eq!(waits(&c), ["ok", "look here"]);
        c.feed(&user("2026-12-04T10:00:09Z", "look here"), &roots);
        assert_eq!(waits(&c), ["ok"], "a word inside another message stays");
        c.feed(&op("enqueue", Some("and this")), &roots);
        c.feed(&user("2026-12-04T10:00:10Z", "ok\nand this"), &roots);
        assert!(waits(&c).is_empty(), "sent as one");
        // Taken back, or left by a process that died.
        c.feed(&op("enqueue", Some("never mind")), &roots);
        c.feed(&op("popAll", Some("never mind")), &roots);
        assert!(waits(&c).is_empty());
        c.feed(&op("enqueue", Some("lost")), &roots);
        let typed = serde_json::json!({"type":"user","promptSource":"typed","timestamp":"2026-12-04T11:00:00Z",
            "message":{"role":"user","content":"hello"}});
        c.feed(&typed.to_string(), &roots);
        assert!(waits(&c).is_empty());
    }

    #[test]
    fn a_picture_sent_mid_turn_shows_even_alone() {
        let line = serde_json::json!({"type":"attachment","uuid":"a-1","timestamp":"2026-12-04T10:00:02Z",
            "attachment":{"type":"queued_command","commandMode":"prompt","origin":{"kind":"human"},
                "prompt":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0K"}}]}})
        .to_string();
        let mut c = Conversation::new(false);
        c.feed(&user("2026-12-04T10:00:00Z", "go"), &Roots::default());
        assert_eq!(
            c.feed(&line, &Roots::default()).as_deref(),
            Some("a-1"),
            "found by again"
        );
        let step = &c.newest(1)[0].steps[0];
        assert_eq!(
            (step.kind.as_str(), step.detail.as_str()),
            ("you", "[image]")
        );
        assert_eq!(step.images[0].id, "a-1:0");
        assert_eq!(picture_in(&line, "a-1:0").unwrap().0, "image/png");
    }
}
