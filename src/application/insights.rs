//! Insights, pure half: what the miner keeps from a transcript line, redaction,
//! normalisation and clustering, the digest, the analyst's kickoff, its
//! suggestions and their outcomes. IO is `infrastructure::insights`; the
//! contract is `docs/insights.md`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::{Datelike, NaiveDateTime, Timelike};
use serde::{Deserialize, Serialize};

use crate::domain::entities::AgentKind;
use crate::domain::keeper::Keeper;

// ── Bounds ───────────────────────────────────────────────────────────

/// Longest example quoted in the digest, in characters.
pub const MAX_EXAMPLE: usize = 300;
const MAX_EXAMPLES: usize = 3;
/// Characters of a prompt the miner keeps (examples and normalisation read
/// only the start).
pub const STORED_PROMPT: usize = 4000;
/// Tokens of a prompt that take part in clustering: the start of a prompt is
/// what was typed, a long tail is usually pasted.
const MAX_TOKENS: usize = 30;
/// Word-set similarity at which two prompts are the same request; the
/// looser one needs [`SHARED_WORDS`] in common, so `fix ci <pr>` and
/// `fix review <pr>` stay apart.
const JACCARD: f64 = 0.6;
const JACCARD_LONG: f64 = 0.5;
const SHARED_WORDS: usize = 4;
/// The digest's size the caps aim at; [`fit_budget`] enforces it.
pub const MAX_DIGEST_BYTES: usize = 60 * 1024;
/// Most suggestions a run may make.
pub const MAX_SUGGESTIONS: usize = 12;
/// A run whose session is gone this long without `suggestions.json` failed.
pub const RUN_GRACE_MS: i64 = 20_000;
/// A run unfinished this long failed, its session alive or not: an analyst
/// stuck at a prompt or rewriting bad JSON would block every later run.
pub const RUN_MAX_MINUTES: i64 = 30;
/// What a run ended from the page or `clash insights end` records.
pub const ENDED_BY_YOU: &str = "ended by you";
/// Run records `state.json` keeps.
const MAX_RUNS: usize = 50;

const MAX_REPEATED: usize = 40;
const MAX_RESTATED: usize = 20;
const MAX_OPENERS: usize = 15;
const MAX_SHORT: usize = 20;
const MAX_COMMANDS: usize = 40;
const MAX_PAIRS: usize = 20;
const MAX_CHANGE_REQUESTS: usize = 15;
const MAX_PROJECTS: usize = 15;
const MAX_SKILLS: usize = 30;
const MAX_INTERRUPTS: usize = 15;
const MAX_AGENT_SENDERS: usize = 10;
const MIN_PAIR: usize = 5;

// ── Extraction ───────────────────────────────────────────────────────

/// What the miner keeps of one transcript: everything every filter needs
/// and nothing it does not. Rebuilt every run; nothing is cached.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extract {
    pub session: String,
    /// The first working directory the transcript names.
    pub cwd: String,
    /// Human prompts, oldest first.
    pub prompts: Vec<PromptRec>,
    /// Shell commands, normalised, oldest first.
    pub commands: Vec<CommandRec>,
    pub skills: Vec<SkillRec>,
    /// When a turn was interrupted, epoch millis.
    pub interrupts: Vec<i64>,
    /// Messages other agents relayed into the session ([`agent_sender`]):
    /// never prompts, counted apart.
    pub agent_messages: Vec<AgentRec>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentRec {
    pub at: i64,
    /// The teammate that sent it, raw (redacted when the digest is built);
    /// empty when the message names none.
    pub from: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PromptRec {
    /// Epoch millis.
    pub at: i64,
    /// At most [`STORED_PROMPT`] characters.
    pub text: String,
    /// Which clash generator wrote it ([`clash_origin`]); empty = you.
    pub clash: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandRec {
    pub at: i64,
    pub command: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkillRec {
    pub at: i64,
    pub name: String,
    /// Typed as a slash command; false = the agent ran it (Skill tool).
    pub typed: bool,
}

/// Whether a transcript line is worth parsing: a user line that is not a
/// tool result, or a line running Bash or a skill. Tool results and request
/// blobs are most of a transcript's bytes, so this runs before serde.
pub fn worth_parsing(line: &str) -> bool {
    let mut cut = line.len().min(2048);
    while !line.is_char_boundary(cut) {
        cut -= 1;
    }
    let head = &line[..cut];
    if head.starts_with(r#"{"type":""#)
        && !head.starts_with(r#"{"type":"user""#)
        && !head.starts_with(r#"{"type":"assistant""#)
    {
        return false;
    }
    if head.contains(r#""type":"user""#)
        && !head.contains(r#""tool_use_id""#)
        && !head.contains(r#""type":"tool_result""#)
    {
        return true;
    }
    line.contains(r#""name":"Bash""#) || line.contains(r#""name":"Skill""#)
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Line {
    #[serde(rename = "type")]
    kind: String,
    timestamp: String,
    cwd: String,
    is_sidechain: bool,
    is_meta: bool,
    is_compact_summary: bool,
    entrypoint: String,
    origin: serde_json::Value,
    message: Message,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Message {
    content: Content,
}

/// A message's content: a string, or blocks.
#[derive(Debug, Default)]
enum Content {
    #[default]
    None,
    Text(String),
    Blocks(Vec<Block>),
}

impl<'de> Deserialize<'de> for Content {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = Content;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a string or a list of blocks")
            }
            fn visit_str<E>(self, s: &str) -> Result<Content, E> {
                Ok(Content::Text(s.to_string()))
            }
            fn visit_string<E>(self, s: String) -> Result<Content, E> {
                Ok(Content::Text(s))
            }
            fn visit_unit<E>(self) -> Result<Content, E> {
                Ok(Content::None)
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut a: A,
            ) -> Result<Content, A::Error> {
                let mut out = Vec::new();
                while let Some(b) = a.next_element::<Block>()? {
                    out.push(b);
                }
                Ok(Content::Blocks(out))
            }
        }
        d.deserialize_any(V)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Block {
    #[serde(rename = "type")]
    kind: String,
    text: String,
    name: String,
    input: serde_json::Value,
}

fn epoch_ms(ts: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|t| t.timestamp_millis())
}

fn between<'a>(s: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = s.find(open)? + open.len();
    let end = s[start..].find(close)? + start;
    Some(&s[start..end])
}

fn cap_chars(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((i, _)) => s[..i].to_string(),
        None => s.to_string(),
    }
}

/// Fold one transcript line into `out`. Lines that are not a typed prompt,
/// an interrupt, a slash command, a Bash call, a skill run or a message
/// another agent relayed add nothing.
pub fn read_line(line: &str, out: &mut Extract) {
    if !worth_parsing(line) {
        return;
    }
    let Ok(l) = serde_json::from_str::<Line>(line) else {
        return;
    };
    // A sidechain is a subagent's own transcript: nothing in it was relayed.
    if l.is_sidechain || l.is_compact_summary {
        return;
    }
    let Some(at) = epoch_ms(&l.timestamp) else {
        return;
    };
    if out.cwd.is_empty() && !l.cwd.is_empty() {
        out.cwd = l.cwd.clone();
    }
    match l.kind.as_str() {
        "user" => {
            let Some(text) = user_text(&l) else {
                return;
            };
            // Counted before the `isMeta` filter, which newer Claude Code
            // versions set on most relayed messages. Claude Code never labels
            // a relayed message `human`: a typed prompt opening with a pasted
            // teammate message stays yours.
            let human = l.origin.get("kind").and_then(|k| k.as_str()) == Some("human");
            if let Some(from) = agent_sender(&text).filter(|_| !human) {
                out.agent_messages.push(AgentRec { at, from });
            } else if !l.is_meta {
                read_user(&l, &text, at, out);
            }
        }
        "assistant" if !l.is_meta => {
            let Content::Blocks(blocks) = &l.message.content else {
                return;
            };
            for b in blocks.iter().filter(|b| b.kind == "tool_use") {
                let field = |k: &str| b.input.get(k).and_then(|v| v.as_str()).unwrap_or("");
                match b.name.as_str() {
                    "Bash" => out.commands.extend(
                        normalize_command(field("command"))
                            .into_iter()
                            .map(|command| CommandRec { at, command }),
                    ),
                    "Skill" if !field("skill").is_empty() => out.skills.push(SkillRec {
                        at,
                        name: cap_chars(field("skill").trim_start_matches('/'), 80),
                        typed: false,
                    }),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// Claude Code's own slash commands: using them says nothing a skill could
/// take over.
const BUILTIN_COMMANDS: &[&str] = &[
    "add-dir",
    "agents",
    "bug",
    "clear",
    "compact",
    "config",
    "context",
    "cost",
    "doctor",
    "exit",
    "export",
    "help",
    "hooks",
    "ide",
    "init",
    "login",
    "logout",
    "mcp",
    "memory",
    "model",
    "output-style",
    "permissions",
    "plugin",
    "privacy-settings",
    "release-notes",
    "resume",
    "rewind",
    "status",
    "statusline",
    "terminal-setup",
    "theme",
    "todos",
    "upgrade",
    "usage",
    "vim",
    "fast",
    "effort",
    "keybindings",
];

/// A user line's text, trimmed; `None` for a tool result or no text.
fn user_text(l: &Line) -> Option<String> {
    let text = match &l.message.content {
        Content::Text(t) => t.trim().to_string(),
        Content::Blocks(blocks) => {
            if blocks.iter().any(|b| b.kind == "tool_result") {
                return None;
            }
            let parts: Vec<&str> = blocks
                .iter()
                .filter(|b| b.kind == "text")
                .map(|b| b.text.as_str())
                .collect();
            parts.join("\n").trim().to_string()
        }
        Content::None => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// How a message another agent relayed into a session starts: Claude Code's
/// relay prefix, or a bare team or subagent message.
const AGENT_MARKS: [&str; 4] = [
    "Another Claude session sent a message",
    "<teammate-message",
    "<agent-message",
    crate::application::team_run::MESSAGE_MARK,
];

/// Who relayed `text`, when another agent did: the `teammate_id` of the
/// `<teammate-message>` the message opens with (after Claude Code's relay
/// prefix), raw and capped at 80 characters, or `""` when it opens with
/// anything else (`<agent-message>`, `<cross-session-message>`) — a tag
/// quoted inside a hand-back names nobody. `None` for anything else: a
/// prompt that merely quotes a relayed message stays a prompt, so only the
/// start counts.
pub fn agent_sender(text: &str) -> Option<String> {
    let t = text.trim_start();
    if !AGENT_MARKS.iter().any(|m| t.starts_with(m)) {
        return None;
    }
    let body = match t.strip_prefix(AGENT_MARKS[0]) {
        // The prefix ends with a colon ("…sent a message:", "…while you
        // were working:") before the relayed block, which starts at the next
        // tag on its line or on the next line. A colon inside that tag
        // (`from="uds:…"`) is not the prefix's.
        Some(rest) => {
            let line_end = rest.find('\n').unwrap_or(rest.len());
            let head_end = rest[..line_end].find('<').unwrap_or(line_end);
            match rest[..head_end].find(':') {
                Some(c) => &rest[c + 1..],
                None => &rest[head_end..],
            }
        }
        None => t,
    }
    .trim_start();
    if !body.starts_with("<teammate-message") {
        return Some(String::new());
    }
    let from = crate::application::teams::heard_in(body)
        .into_iter()
        .next()
        .map(|h| h.from)
        .unwrap_or_default();
    Some(cap_chars(&from, 80))
}

fn read_user(l: &Line, text: &str, at: i64, out: &mut Extract) {
    // A newer Claude Code names who wrote a user entry; only `human` is you
    // (not task notifications, peers or auto-continuations).
    match l.origin.get("kind").and_then(|k| k.as_str()) {
        Some("human") => {}
        Some(_) => return,
        None if l.entrypoint.starts_with("sdk") => return,
        None => {}
    }
    if text.starts_with("[Request interrupted by user") {
        out.interrupts.push(at);
        return;
    }
    if let Some(name) = between(text, "<command-name>", "</command-name>") {
        let args = between(text, "<command-args>", "</command-args>").unwrap_or("");
        let name = name.trim().trim_start_matches('/');
        if let Some(origin) = clash_origin(args) {
            out.prompts.push(PromptRec {
                at,
                text: String::new(),
                clash: origin.to_string(),
            });
        } else if !name.is_empty() && !BUILTIN_COMMANDS.contains(&name) {
            out.skills.push(SkillRec {
                at,
                name: cap_chars(name, 80),
                typed: true,
            });
            // What it was asked to do is a request like any other.
            let args = args.trim();
            if !args.is_empty() {
                out.prompts.push(PromptRec {
                    at,
                    text: cap_chars(&format!("/{name} {args}"), STORED_PROMPT),
                    clash: String::new(),
                });
            }
        }
        return;
    }
    const NOT_TYPED: [&str; 6] = [
        "<local-command-",
        "<command-",
        "<bash-input>",
        "<bash-stdout>",
        "Caveat: ",
        "This session is being continued from a previous conversation",
    ];
    if NOT_TYPED.iter().any(|p| text.starts_with(p)) {
        return;
    }
    out.prompts.push(PromptRec {
        at,
        clash: clash_origin(text).unwrap_or_default().to_string(),
        text: cap_chars(text, STORED_PROMPT),
    });
}

// ── Clash's own prompts ──────────────────────────────────────────────

/// The line every analyst kickoff carries.
pub const KICKOFF_MARK: &str = "[clash insights run]";

/// Lines that start a prompt one of clash's generators wrote.
const LINE_MARKS: [(&str, &str); 7] = [
    ("[clash keeper call · ", "keeper"),
    ("[reply from keeper ", "keeper"),
    ("[from keeper ", "keeper"),
    ("[started by keeper ", "keeper"),
    (KICKOFF_MARK, "insights"),
    // `teams::lead_brief` and `teams::member_prompt`, in every team member's
    // first prompt.
    (crate::application::teams::LEAD_MARK, "team"),
    (crate::application::teams::MEMBER_MARK, "team"),
];

/// Which of clash's generators wrote `text`, if one did: workflow kickoffs,
/// discussions, shares, keeper calls/replies/tells/starts, team-lead
/// kickoffs and the analyst's kickoff. A test pins every generator's output
/// here.
pub fn clash_origin(text: &str) -> Option<&'static str> {
    let t = text.trim_start();
    if t.starts_with("Use the ") && t.contains(" skill. Workflow item directory: ") {
        return Some("workflow");
    }
    if t.starts_with("This is a conversation about the clash workflow item ") {
        return Some("discussion");
    }
    if t.starts_with("Post the document at ")
        && t.contains("It is the shared record of the clash workflow item")
    {
        return Some("share");
    }
    t.lines().find_map(|l| {
        LINE_MARKS
            .iter()
            .find(|(m, _)| l.starts_with(m))
            .map(|(_, o)| *o)
    })
}

/// How change-request notes clash composes open: an applied review round
/// (`applyReviewNote` in `gui/dist/wf-plan.js`, `combinedApplyNote` in
/// `gui/dist/wf-checks.js`; a test pins both).
const NOTE_OPENINGS: [&str; 2] = ["Apply agent review round ", "This change round applies "];
/// Sections clash appends to a note (`decisions::change_request_section`).
const NOTE_SECTIONS: [&str; 1] = ["### Decisions"];

/// The part of a change-request note you wrote: `None` for a note clash
/// composed or one with nothing of yours, else the note without the
/// sections clash appended.
pub fn own_note(note: &str) -> Option<String> {
    if NOTE_OPENINGS
        .iter()
        .any(|o| note.trim_start().starts_with(o))
    {
        return None;
    }
    let mut kept: Vec<&str> = Vec::new();
    let mut clash = false;
    for line in note.lines() {
        if line.starts_with("## ") || line.starts_with("### ") {
            clash = NOTE_SECTIONS.contains(&line.trim_end());
        }
        if !clash {
            kept.push(line);
        }
    }
    let text = kept.join("\n").trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// The analyst's first input: on Claude Code `/clash-insights` as its first
/// line (so the skill runs), then the run folder, relative to its working
/// directory (the insights root, trusted once for every run).
pub fn kickoff_prompt(agent: AgentKind, run_id: &str) -> String {
    let skill = match agent {
        AgentKind::Claude => "/clash-insights\n",
        _ => "",
    };
    format!(
        "{skill}{KICKOFF_MARK}\nRun directory: runs/{run_id}\nSkill: run the clash-insights skill \
         on digest.json and context.json in that folder; write suggestions.json there and \
         nothing else."
    )
}

/// The analyst's launch flags: read anywhere, write only under `runs/`, and
/// no tool that could ask — no shell, no questions, no approval prompt — so
/// a run never waits for anybody. Then `model`, when one is set.
pub fn analyst_flags(agent: AgentKind, model: &str) -> Vec<String> {
    let tools: &[&str] = match agent {
        // `dontAsk` refuses whatever is not allowed, without a prompt. File
        // tools match `Edit(…)` rules only: a `Write(…)` rule is ignored.
        AgentKind::Claude => &[
            "--permission-mode",
            "dontAsk",
            "--allowedTools",
            "Read Glob Grep Edit(./runs/**) Skill TodoWrite",
            "--disallowedTools",
            "AskUserQuestion Bash",
        ],
        AgentKind::Omp => &[
            "--tools=read,write,edit,grep,glob,todo",
            "--approval-mode=write",
        ],
        AgentKind::Hermes => &["-t", "file,skills,todo"],
    };
    let mut flags: Vec<String> = tools.iter().map(|f| f.to_string()).collect();
    flags.extend(crate::application::harness::model_args(agent, model));
    flags
}

/// The analyst session's name: `Insights · YYYY-MM-DD`, from the run id.
pub fn session_name(run_id: &str) -> String {
    match (run_id.get(..4), run_id.get(4..6), run_id.get(6..8)) {
        (Some(y), Some(m), Some(d)) if valid_run_id(run_id) => format!("Insights · {y}-{m}-{d}"),
        _ => "Insights".to_string(),
    }
}

// ── Redaction ────────────────────────────────────────────────────────

const SECRET: &str = "[secret]";
const SECRET_KEYS: [&str; 10] = [
    "password",
    "passwd",
    "pwd",
    "token",
    "secret",
    "api_key",
    "apikey",
    "api-key",
    "access_key",
    "private_key",
];
const TOKEN_PREFIXES: [&str; 14] = [
    "ghp_",
    "gho_",
    "ghs_",
    "ghu_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "sk-",
    "sk_live_",
    "xoxb-",
    "xoxa-",
    "xoxp-",
    "xoxs-",
    "AKIA",
];
/// MySQL clients, whose `-p<password>` is the password itself.
const MYSQL_CLIENTS: [&str; 5] = ["mysql", "mysqldump", "mysqladmin", "mysqlsh", "mariadb"];
/// What may stand between a bare key and its value (`password = x`); the
/// two-character ones first.
const KEY_SEPARATORS: [&str; 4] = [":=", "=>", "=", ":"];

/// What the words before this one say about it.
#[derive(Default)]
struct Redactor {
    /// This word is a secret (`Bearer <x>`, `password: <x>`, `--token <x>`).
    pending: bool,
    /// The last word was a bare secret key: a separator now makes the next
    /// word the value.
    key: bool,
    /// The last word was `Basic`.
    basic: bool,
    /// Inside a MySQL client's command, up to the end of the line or step.
    mysql: bool,
}

/// `text` with secrets, e-mail addresses and the home directory taken out
/// (`docs/insights.md` → *What the miner reads*). Idempotent: redacting a
/// redacted text changes nothing.
pub fn redact(text: &str, home: &str) -> String {
    let text = if home.len() > 1 {
        text.replace(home, "~")
    } else {
        text.to_string()
    };
    let mut out = String::with_capacity(text.len());
    let mut st = Redactor::default();
    let mut start: Option<usize> = None;
    for (i, c) in text.char_indices() {
        match (c.is_whitespace(), start) {
            (true, Some(s)) => {
                out.push_str(&redact_word(&text[s..i], &mut st));
                out.push(c);
                start = None;
            }
            (true, None) => out.push(c),
            (false, None) => start = Some(i),
            (false, Some(_)) => {}
        }
        if c == '\n' {
            st.mysql = false;
            st.key = false;
        }
    }
    if let Some(s) = start {
        out.push_str(&redact_word(&text[s..], &mut st));
    }
    out
}

fn is_secret_key(key: &str) -> bool {
    // `[secret]:x` is a redacted token beside a value, not a key.
    if key.contains(SECRET) {
        return false;
    }
    let k: String = key
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_ascii_lowercase();
    SECRET_KEYS.iter().any(|s| k.ends_with(s))
}

/// A word that is only a secret key (`password`, `{"api_key"`, `--token`).
fn is_bare_key(word: &str) -> bool {
    let k = word.trim_matches(|c: char| "\"'`,{(".contains(c));
    let k = k.trim_start_matches('-');
    !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
        && is_secret_key(k)
}

fn trim_value(v: &str) -> &str {
    v.trim_matches(|c: char| c == '"' || c == '\'' || c == ',')
}

fn redact_word(word: &str, st: &mut Redactor) -> String {
    let after_key = std::mem::take(&mut st.key);
    let after_basic = std::mem::take(&mut st.basic);
    if std::mem::take(&mut st.pending) {
        return SECRET.to_string();
    }
    // `password = x`, `"api_key" : "x"`, `password =x`.
    if after_key {
        if let Some(rest) = KEY_SEPARATORS.iter().find_map(|s| word.strip_prefix(s)) {
            if trim_value(rest).is_empty() {
                st.pending = true;
                return word.to_string();
            }
            return format!("{}{SECRET}", &word[..word.len() - rest.len()]);
        }
    }
    if word.eq_ignore_ascii_case("bearer") {
        st.pending = true;
        return word.to_string();
    }
    if word.eq_ignore_ascii_case("basic") {
        st.basic = true;
        return word.to_string();
    }
    if after_basic {
        let value = word.trim_matches(|c: char| "\"'`,;".contains(c));
        if is_basic_credentials(value) {
            return word.replacen(value, SECRET, 1);
        }
    }
    let program = word.trim_matches(|c: char| "\"'`(".contains(c));
    if MYSQL_CLIENTS.contains(&program.rsplit('/').next().unwrap_or(program)) {
        st.mysql = true;
        return word.to_string();
    }
    if st.mysql {
        if matches!(word, "|" | "||" | "&&") || word.ends_with(';') {
            st.mysql = false;
        } else if word == "-p" {
            st.pending = true;
            return word.to_string();
        } else if let Some(pw) = word.strip_prefix("-p").filter(|p| !p.is_empty()) {
            if pw != SECRET {
                return format!("-p{SECRET}");
            }
        }
    }
    // `key=value`, `key: value`, `"key":"value"`.
    if let Some(i) = word.find(['=', ':']) {
        let (key, rest) = (&word[..i], &word[i + 1..]);
        if is_secret_key(key) {
            if trim_value(rest).is_empty() {
                st.pending = true;
                return word.to_string();
            }
            return format!("{}{SECRET}", &word[..=i]);
        }
    }
    if is_bare_key(word) {
        // A flag takes its value as the next word; a key needs a separator.
        if word.starts_with('-') {
            st.pending = true;
        } else {
            st.key = true;
        }
        return word.to_string();
    }
    if let Some(w) = url_credentials(word) {
        return redact_runs(&w);
    }
    if let Some(e) = email_span(word) {
        return format!("{}[email]{}", &word[..e.0], &word[e.1..]);
    }
    redact_runs(word)
}

/// `scheme://user:pass@host…` with the password taken out, whatever the
/// host looks like.
fn url_credentials(word: &str) -> Option<String> {
    let start = word.find("://")? + 3;
    let rest = &word[start..];
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let at = authority.rfind('@')?;
    let colon = authority[..at].find(':')?;
    let (from, to) = (start + colon + 1, start + at);
    (from < to && &word[from..to] != SECRET)
        .then(|| format!("{}{SECRET}{}", &word[..from], &word[to..]))
}

/// The `<b64>` of `Authorization: Basic <b64>`: base64 of `user:password`.
fn is_basic_credentials(v: &str) -> bool {
    use base64::Engine as _;
    v.len() >= 4
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c))
        && base64::engine::general_purpose::STANDARD
            .decode(v)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .is_some_and(|s| s.contains(':') && !s.chars().any(char::is_control))
}

/// Byte span of an e-mail address inside `word`.
fn email_span(word: &str) -> Option<(usize, usize)> {
    let at = word.find('@')?;
    let local_ok = |c: char| c.is_ascii_alphanumeric() || "._%+-".contains(c);
    let start = word[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| local_ok(*c))
        .last()
        .map(|(i, _)| i)?;
    let domain_ok = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    let end = at
        + 1
        + word[at + 1..]
            .char_indices()
            .find(|(_, c)| !domain_ok(*c))
            .map_or(word.len() - at - 1, |(i, _)| i);
    let domain = word[at + 1..end].trim_end_matches('.');
    let end = at + 1 + domain.len();
    let tld = domain.rsplit('.').next().unwrap_or("");
    (domain.contains('.') && tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()))
        .then_some((start, end))
}

/// Replace every secret-looking run of token characters in `word`.
fn redact_runs(word: &str) -> String {
    let run_char = |c: char| c.is_ascii_alphanumeric() || "_-.+/=".contains(c);
    let mut out = String::with_capacity(word.len());
    let mut start: Option<usize> = None;
    let flush = |out: &mut String, run: &str| {
        if is_secret_run(run) {
            out.push_str(SECRET);
        } else {
            out.push_str(run);
        }
    };
    for (i, c) in word.char_indices() {
        match (run_char(c), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                flush(&mut out, &word[s..i]);
                out.push(c);
                start = None;
            }
            (false, None) => out.push(c),
            (true, Some(_)) => {}
        }
    }
    if let Some(s) = start {
        flush(&mut out, &word[s..]);
    }
    out
}

fn is_secret_run(run: &str) -> bool {
    let run = run.trim_matches(|c: char| c == '.' || c == '=');
    let len = run.len();
    if TOKEN_PREFIXES
        .iter()
        .any(|p| run.starts_with(p) && len >= p.len() + 12)
    {
        return true;
    }
    if run.starts_with("eyJ") && run.matches('.').count() == 2 && len >= 30 {
        return true;
    }
    if len < 32 {
        return false;
    }
    if run.chars().all(|c| c.is_ascii_hexdigit()) {
        return true;
    }
    let count = |f: fn(&char) -> bool| run.chars().filter(f).count();
    let digits = count(|c| c.is_ascii_digit());
    let upper = count(|c| c.is_ascii_uppercase());
    let lower = count(|c| c.is_ascii_lowercase());
    let seps = count(|c| *c == '-' || *c == '_');
    let slashes = count(|c| *c == '/');
    !run.starts_with('/')
        && !run.contains('.')
        && digits >= 2
        && upper >= 2
        && lower >= 2
        && seps * 10 <= len
        && slashes * 16 <= len
}

/// A redacted example: one line, at most [`MAX_EXAMPLE`] characters.
pub fn example(text: &str, home: &str) -> String {
    let flat = redact(&text.split_whitespace().collect::<Vec<_>>().join(" "), home);
    if flat.chars().count() <= MAX_EXAMPLE {
        return flat;
    }
    // A cut word can read as a key with `…` for its value, so the cut is
    // redacted again, with room for the one `[secret]` that may add.
    let cut = cap_chars(&flat, MAX_EXAMPLE - 1 - SECRET.len());
    redact(&format!("{cut}…"), home)
}

/// A path as the digest shows it: `~` for home, redacted (a synced folder's
/// name can carry an e-mail address).
fn shown_path(path: &str, home: &str) -> String {
    redact(&tilde(path, home), home)
}

// ── Normalisation ────────────────────────────────────────────────────

const URL: &str = "<url>";
const PR: &str = "<pr>";
const TICKET: &str = "<ticket>";
const PATH: &str = "<path>";
const HASH: &str = "<hash>";
const NUM: &str = "<n>";
const CODE: &str = "<code>";

const STOPWORDS: &[&str] = &[
    "a", "an", "the", "and", "or", "but", "if", "then", "so", "to", "of", "in", "on", "at", "for",
    "with", "from", "by", "as", "is", "are", "was", "were", "be", "been", "being", "it", "its",
    "this", "that", "these", "those", "there", "here", "me", "my", "we", "us", "our", "you",
    "your", "he", "she", "they", "them", "their", "im", "ive", "id", "ill", "youre", "do", "does",
    "did", "can", "could", "would", "should", "will", "shall", "may", "might", "must", "have",
    "has", "had", "please", "just", "also", "too", "very", "really", "what", "which", "who", "how",
    "why", "when", "where", "about", "into", "out", "up", "now", "let", "lets", "ok", "okay",
    "hey", "hi", "thanks", "thank", "like", "some", "any", "all", "one", "le", "la", "les", "un",
    "une", "des", "de", "du", "et", "ou", "en", "est", "ce", "que", "qui", "pour", "je", "tu",
    "il", "on", "nous", "vous", "sur", "dans", "avec", "au", "aux",
];

fn is_pr_url(w: &str) -> bool {
    ["/pull/", "/issues/", "/merge_requests/"].iter().any(|m| {
        w.split_once(m)
            .is_some_and(|(_, rest)| rest.starts_with(|c: char| c.is_ascii_digit()))
    })
}

fn is_ticket(w: &str) -> bool {
    let Some((key, num)) = w.split_once('-') else {
        return false;
    };
    (2..=10).contains(&key.len())
        && key.starts_with(|c: char| c.is_ascii_uppercase())
        && key
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && (1..=7).contains(&num.len())
        && num.chars().all(|c| c.is_ascii_digit())
}

fn is_path(w: &str) -> bool {
    // `/clash-pr-review` names a slash command.
    let slash_command = w.len() > 1
        && w.starts_with('/')
        && w[1..]
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_:".contains(c));
    if slash_command {
        return false;
    }
    if ["/", "~/", "./", "../", "@"]
        .iter()
        .any(|p| w.starts_with(p) && w.len() > p.len())
    {
        return true;
    }
    let slashes = w.matches('/').count();
    slashes >= 2
        || (slashes == 1
            && w.rsplit('/')
                .next()
                .is_some_and(|last| last.contains('.') && !last.ends_with('.')))
}

fn is_hash(w: &str) -> bool {
    let hex = w.len() >= 7
        && w.chars().all(|c| c.is_ascii_hexdigit())
        && w.chars().any(|c| c.is_ascii_digit())
        && w.chars().any(|c| c.is_ascii_alphabetic());
    let uuid = w.len() == 36
        && w.matches('-').count() == 4
        && w.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    hex || uuid
}

fn is_number(w: &str) -> bool {
    let w = w.strip_prefix('v').unwrap_or(w);
    w.chars().any(|c| c.is_ascii_digit())
        && w.chars().all(|c| c.is_ascii_digit() || ".,:%x".contains(c))
}

fn placeholder(w: &str) -> Option<&'static str> {
    if w.contains("://") || w.starts_with("www.") {
        return Some(if is_pr_url(w) {
            PR
        } else if w.contains("/browse/") || w.contains("linear.app/") {
            TICKET
        } else {
            URL
        });
    }
    if is_ticket(w) {
        return Some(TICKET);
    }
    if w.len() > 1 && w.starts_with('#') && w[1..].chars().all(|c| c.is_ascii_digit()) {
        return Some(PR);
    }
    if is_path(w) {
        return Some(PATH);
    }
    if is_hash(w) {
        return Some(HASH);
    }
    if is_number(w) {
        return Some(NUM);
    }
    None
}

/// The tokens a prompt is compared by: lower case, stopwords and fenced code
/// dropped, variable parts as placeholders, at most [`MAX_TOKENS`].
pub fn normalize(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut in_fence = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            if !in_fence {
                out.push(CODE.into());
            }
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        for word in line.split_whitespace() {
            if out.len() >= MAX_TOKENS {
                return out;
            }
            push_word(word, &mut out);
        }
    }
    out.truncate(MAX_TOKENS);
    out
}

fn push_word(word: &str, out: &mut Vec<String>) {
    let w = word
        .trim_matches(|c: char| "\"'`()[]{}<>,;!?*".contains(c))
        .trim_end_matches(['.', ':']);
    if w.is_empty() {
        return;
    }
    if let Some(p) = placeholder(w) {
        if out.last().map(String::as_str) != Some(p) {
            out.push(p.to_string());
        }
        return;
    }
    let lower = w.to_lowercase().replace(['\'', '’'], "");
    for piece in lower.split(|c: char| !c.is_alphanumeric()) {
        if piece.chars().count() < 2 || STOPWORDS.contains(&piece) {
            continue;
        }
        if piece.chars().all(|c| c.is_ascii_digit()) {
            out.push(NUM.into());
        } else {
            out.push(piece.to_string());
        }
    }
}

/// A short message's key (`push`, `yes do`, `<pr>`), or `None` when `text`
/// is not short: at most four words and 40 characters.
pub fn short_key(text: &str) -> Option<String> {
    let t = text.trim();
    let words: Vec<&str> = t.split_whitespace().collect();
    if words.is_empty() || words.len() > 4 || t.chars().count() > 40 {
        return None;
    }
    let key: Vec<String> = words
        .iter()
        .map(|w| {
            let w = w.trim_end_matches(['.', '!', '?', ',', ':', ';']);
            placeholder(w).map_or_else(|| w.to_lowercase(), str::to_string)
        })
        .filter(|w| !w.is_empty())
        .collect();
    (!key.is_empty()).then(|| key.join(" "))
}

const RULE_STARTS: &[&str] = &[
    "don't ",
    "dont ",
    "do not ",
    "never ",
    "always ",
    "please don't",
    "please do not",
    "please never",
    "please always",
    "make sure ",
    "remember to ",
    "stop ",
    "n'oublie",
    "ne fais pas",
    "arrête de",
];
const CORRECTIONS: &[&str] = &[
    "you forgot",
    "i told you",
    "i already told",
    "i already said",
    "as i said",
    "i said ",
    "i asked you",
    "you keep ",
    "you didn't",
    "you did not",
    "you should have",
    "not what i asked",
    "je t'ai dit",
    "encore une fois",
];

const FAULTS: &[&str] = &[
    "not", "dont", "don", "didnt", "didn", "never", "same", "still", "wrong", "forgot", "broke",
    "broken",
];

/// Whether a prompt restates a rule or corrects the agent. A question
/// ("you didn't push, right?") checks rather than corrects.
pub fn is_restated(text: &str) -> bool {
    if text.trim_end().ends_with('?') {
        return false;
    }
    let t = cap_chars(text.trim(), 400).to_lowercase().replace('’', "'");
    let sentence_starts = std::iter::once(t.as_str()).chain(
        t.match_indices(['.', '\n', '!', '?'])
            .map(|(i, _)| t[i + 1..].trim_start()),
    );
    let rule = sentence_starts
        .into_iter()
        .any(|s| RULE_STARTS.iter().any(|r| s.starts_with(r)));
    // "again" restates only beside a fault: "try again" is a retry.
    let words: Vec<&str> = t.split(|c: char| !c.is_alphanumeric()).collect();
    let again = words.contains(&"again") && words.iter().any(|w| FAULTS.contains(w));
    rule || again || CORRECTIONS.iter().any(|c| t.contains(c))
}

// ── Commands ─────────────────────────────────────────────────────────

/// Programs whose first words after the name are subcommands, and how many
/// to keep (`gh pr view`, `cargo clippy`).
const SUBCOMMANDS: &[(&str, usize)] = &[
    ("gh", 2),
    ("git", 1),
    ("cargo", 1),
    ("npm", 1),
    ("pnpm", 1),
    ("yarn", 1),
    ("bun", 1),
    ("npx", 1),
    ("bunx", 1),
    ("uvx", 1),
    ("uv", 1),
    ("pip", 1),
    ("pip3", 1),
    ("poetry", 1),
    ("go", 1),
    ("docker", 1),
    ("kubectl", 1),
    ("helm", 1),
    ("terraform", 1),
    ("brew", 1),
    ("bundle", 1),
    ("rails", 1),
    ("rake", 1),
    ("make", 1),
    ("just", 1),
    ("aws", 2),
    ("gcloud", 2),
    ("az", 2),
    ("systemctl", 1),
    ("launchctl", 1),
    ("clash", 1),
    ("mvn", 1),
    ("gradle", 1),
    ("dotnet", 1),
    ("swift", 1),
    ("tauri", 1),
];
/// Shell plumbing, and the tools agents look around and move files with:
/// they say nothing about the work.
const PLUMBING: &[&str] = &[
    "cd", "echo", "printf", "export", "set", "unset", "source", ".", "true", "false", "sleep", ":",
    "exit", "wait", "read", "test", "[", "local", "pwd", "then", "else", "fi", "do", "done", "for",
    "while", "if", "esac", "}", "{", "grep", "rg", "ag", "sed", "awk", "cat", "ls", "head", "tail",
    "find", "fd", "wc", "sort", "uniq", "cut", "tr", "xargs", "file", "stat", "tree", "less",
    "more", "diff", "which", "type", "du", "df", "ps", "date", "basename", "dirname", "realpath",
    "readlink", "rm", "mkdir", "cp", "mv", "touch", "chmod", "ln", "tee", "jq", "lsof", "pgrep",
    "pkill", "kill", "break", "continue", "case", "in", "return", "function", "elif", "until",
    "shift", "eval", "trap", "alias", "declare", "let",
];
/// Git subcommands that only read.
const GIT_READS: &[&str] = &[
    "status",
    "diff",
    "log",
    "show",
    "grep",
    "blame",
    "rev-parse",
    "ls-files",
    "branch",
    "remote",
    "config",
    "cat-file",
    "merge-base",
    "describe",
    "reflog",
    "shortlog",
    "rev-list",
    "ls-tree",
    "for-each-ref",
    "symbolic-ref",
    "name-rev",
    "check-ignore",
];
/// Interpreters whose inline script (`-c`, `-e`, `-`, a heredoc) is an edit
/// or a look around, not a command.
const INTERPRETERS: &[&str] = &[
    "python", "python3", "node", "ruby", "perl", "bash", "sh", "zsh",
];
/// Wrappers that run the command after them.
const WRAPPERS: &[&str] = &["sudo", "time", "nohup", "env", "nice", "exec", "command"];

/// The commands a Bash call ran, normalised to their first words: one per
/// `&&`/`||`/`;`/newline step, the first of each pipeline, plumbing dropped.
pub fn normalize_command(cmd: &str) -> Vec<String> {
    split_steps(cmd)
        .iter()
        .filter_map(|step| command_name(step))
        .collect()
}

/// Top-level steps of a shell line, quotes, `$(…)` and heredoc bodies
/// respected; each step cut at its first unquoted `|`.
fn split_steps(cmd: &str) -> Vec<String> {
    let mut steps = Vec::new();
    let mut cur = String::new();
    let mut piped = false;
    let (mut single, mut double, mut depth) = (false, false, 0usize);
    let mut heredoc: Option<String> = None;
    let mut chars = cmd.chars().peekable();
    let mut line = String::new();
    let end_step = |cur: &mut String, piped: &mut bool, steps: &mut Vec<String>| {
        if !cur.trim().is_empty() {
            steps.push(std::mem::take(cur));
        }
        cur.clear();
        *piped = false;
    };
    let mut prev = '\0';
    while let Some(c) = chars.next() {
        let before = std::mem::replace(&mut prev, c);
        if let Some(tag) = &heredoc {
            if c == '\n' {
                if line.trim() == tag.as_str() {
                    heredoc = None;
                }
                line.clear();
            } else {
                line.push(c);
            }
            continue;
        }
        if single {
            single = c != '\'';
            if !piped {
                cur.push(c);
            }
            continue;
        }
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    if !piped && n != '\n' {
                        cur.push(c);
                        cur.push(n);
                    }
                }
                continue;
            }
            '\'' if !double => single = true,
            '"' => double = !double,
            '(' if !double => depth += 1,
            ')' if !double => depth = depth.saturating_sub(1),
            _ => {}
        }
        let top = !double && depth == 0 && !single;
        if top && c == '<' && chars.peek() == Some(&'<') {
            chars.next();
            if chars.peek() == Some(&'<') {
                // `<<<` is a here-string, not a heredoc.
                chars.next();
                continue;
            }
            let mut tag = String::new();
            while let Some(&n) = chars.peek() {
                if n == '\n' || (n.is_whitespace() && !tag.is_empty()) {
                    break;
                }
                chars.next();
                if !n.is_whitespace() && !"-'\"".contains(n) {
                    tag.push(n);
                }
            }
            if !tag.is_empty() {
                heredoc = Some(tag);
                line.clear();
                // The rest of this line still belongs to the step.
                for n in chars.by_ref() {
                    if n == '\n' {
                        break;
                    }
                    if !piped {
                        cur.push(n);
                    }
                }
                end_step(&mut cur, &mut piped, &mut steps);
            }
            continue;
        }
        if top && (c == ';' || c == '\n') {
            end_step(&mut cur, &mut piped, &mut steps);
            continue;
        }
        if top && (c == '&' || c == '|') && chars.peek() == Some(&c) {
            chars.next();
            end_step(&mut cur, &mut piped, &mut steps);
            continue;
        }
        if top && c == '|' {
            piped = true;
            continue;
        }
        // A lone `&` backgrounds a step; `2>&1` and `&>` redirect.
        if top && c == '&' && !matches!(before, '>' | '<') && chars.peek() != Some(&'>') {
            end_step(&mut cur, &mut piped, &mut steps);
            continue;
        }
        if !piped {
            cur.push(c);
        }
    }
    end_step(&mut cur, &mut piped, &mut steps);
    steps
}

fn plain_word(w: &str) -> bool {
    w.starts_with(|c: char| c.is_ascii_lowercase())
        && w.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_:".contains(c))
}

/// One step's command: its program (path stripped) and subcommands.
fn command_name(step: &str) -> Option<String> {
    let mut words = step
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| "\"'()".contains(c)))
        .filter(|w| !w.is_empty())
        .peekable();
    // Leading `VAR=value` assignments and wrappers.
    loop {
        let w = *words.peek()?;
        if (w.contains('=') && !w.starts_with('-') && !w.starts_with('=')) || WRAPPERS.contains(&w)
        {
            words.next();
        } else if w == "timeout" {
            words.next();
            while words
                .peek()
                .is_some_and(|n| n.starts_with('-') || is_number(n))
            {
                words.next();
            }
        } else {
            break;
        }
    }
    let program = words.next()?;
    let program = program.rsplit('/').next().unwrap_or(program);
    if program.is_empty() || PLUMBING.contains(&program) || program.starts_with('$') {
        return None;
    }
    // A program is a lower-case name; anything else is text a quoted
    // argument spilled over a line.
    if !program.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        || !program
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._+-".contains(c))
    {
        return None;
    }
    let mut out = vec![program.to_string()];
    let depth = SUBCOMMANDS
        .iter()
        .find(|(p, _)| *p == program)
        .map_or(0, |(_, d)| *d);
    let mut rest: Vec<&str> = words.collect();
    if program == "rtk" {
        // rtk proxies the command after it (`rtk git status`, `rtk proxy …`).
        let inner = match rest.first() {
            Some(&"proxy") => &rest[1..],
            _ => &rest[..],
        };
        return match inner.first() {
            Some(w) if !matches!(*w, "gain" | "discover" | "init") => {
                command_name(&inner.join(" "))
            }
            _ => None,
        };
    }
    if INTERPRETERS.contains(&program) {
        let mut flags = rest.iter().take_while(|w| w.starts_with('-') && **w != "-");
        let inline = flags.any(|w| matches!(*w, "-c" | "-e" | "-p" | "--eval"));
        let script = rest.iter().find(|w| !w.starts_with('-') || **w == "-");
        if inline || script.is_none_or(|w| *w == "-" || w.starts_with("<<")) {
            return None;
        }
    }
    // Options that take a value before the subcommand (`git -C <dir> log`).
    let takes_value = |w: &str| {
        matches!(
            w,
            "-C" | "-c"
                | "-R"
                | "--repo"
                | "-p"
                | "--project"
                | "--context"
                | "-n"
                | "--namespace"
                | "--profile"
                | "--region"
                | "--kubeconfig"
        )
    };
    let mut i = 0;
    let mut want = depth;
    // `npm run build`, `python -m pytest`: one more word.
    if matches!(program, "npm" | "pnpm" | "yarn" | "bun") && rest.first() == Some(&"run") {
        want += 1;
    }
    if matches!(program, "python" | "python3") && rest.first() == Some(&"-m") {
        rest.remove(0);
        want = 1;
    }
    while want > 0 && i < rest.len() {
        let w = rest[i];
        if w.starts_with('+') && out.len() == 1 {
            i += 1;
        } else if w.starts_with('-') {
            if out.len() > 1 {
                break;
            }
            i += if takes_value(w) { 2 } else { 1 };
        } else if plain_word(w) {
            out.push(w.to_string());
            want -= 1;
            i += 1;
        } else {
            break;
        }
    }
    if out[0] == "git" && out.get(1).is_some_and(|w| GIT_READS.contains(&w.as_str())) {
        return None;
    }
    Some(cap_chars(&out.join(" "), 60))
}

// ── Digest ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Digest {
    pub version: u32,
    pub window: Window,
    pub totals: Totals,
    pub projects: Vec<ProjectCount>,
    pub repeated: Vec<Cluster>,
    pub restated: Vec<Cluster>,
    pub openers: Vec<Cluster>,
    pub short: Vec<ShortCount>,
    pub commands: Vec<CommandCount>,
    pub pairs: Vec<PairCount>,
    pub skills: Vec<SkillCount>,
    pub interrupts: Vec<InterruptCount>,
    pub change_requests: Vec<Cluster>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Window {
    /// Local dates, `YYYY-MM-DD`.
    pub from: String,
    pub to: String,
    pub days: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Totals {
    pub prompts: usize,
    pub sessions: usize,
    pub projects: usize,
    pub active_days: usize,
    /// Prompts per local hour (24) and weekday (7, Monday first).
    pub hours: Vec<usize>,
    pub weekdays: Vec<usize>,
    /// Prompts clash wrote, left out of everything above.
    pub clash_prompts: usize,
    /// Messages other agents relayed into your sessions, left out of
    /// everything above.
    pub agent_messages: usize,
    /// Who relayed them, by named teammate, most first.
    pub agent_senders: Vec<SenderCount>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SenderCount {
    pub from: String,
    pub count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectCount {
    pub path: String,
    pub prompts: usize,
    pub sessions: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cluster {
    /// `<list>:<rank>`, what a suggestion cites as its signal.
    pub id: String,
    /// Its most common wording, normalised.
    pub label: String,
    pub count: usize,
    pub days: usize,
    pub sessions: usize,
    /// Up to three, most prompts first.
    pub projects: Vec<String>,
    /// Local `YYYY-MM-DD HH:MM`.
    pub first: String,
    pub last: String,
    pub examples: Vec<String>,
    pub hours: Vec<usize>,
    pub weekdays: Vec<usize>,
    pub routine: Option<Routine>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Routine {
    pub from_hour: u32,
    pub to_hour: u32,
    /// `mon`…`sun`, as a keeper's daily wake takes them.
    pub weekdays: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortCount {
    pub id: String,
    pub text: String,
    pub count: usize,
    pub days: usize,
    pub sessions: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandCount {
    pub id: String,
    pub command: String,
    pub count: usize,
    pub days: usize,
    pub sessions: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PairCount {
    pub id: String,
    pub first: String,
    pub then: String,
    pub count: usize,
    pub sessions: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkillCount {
    pub id: String,
    pub name: String,
    /// Typed by you as a slash command.
    pub typed: usize,
    /// Run by an agent (its Skill tool).
    pub invoked: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InterruptCount {
    pub project: String,
    pub count: usize,
    pub sessions: usize,
}

/// A workflow change-request note (`review.md`'s `## Iteration N` section).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Note {
    pub at: i64,
    pub project: String,
    pub item: String,
    pub text: String,
}

/// Everything the digest is built from.
pub struct Sources<'a> {
    pub extracts: &'a [Extract],
    /// Conversation ids of workflow and keeper sessions: their first prompt
    /// is clash's, whatever it says.
    pub bot_sessions: &'a HashSet<String>,
    /// Working-directory prefixes never read (`insights.exclude` and the
    /// insights folder itself).
    pub exclude: &'a [String],
    pub notes: &'a [Note],
    pub from_ms: i64,
    pub to_ms: i64,
    pub days: u32,
    pub home: &'a str,
    /// Epoch millis → local time.
    pub local: &'a dyn Fn(i64) -> NaiveDateTime,
}

/// One occurrence fed to clustering.
struct Occ<'a> {
    at: NaiveDateTime,
    session: &'a str,
    project: &'a str,
    text: &'a str,
}

fn stamp(t: NaiveDateTime) -> String {
    t.format("%Y-%m-%d %H:%M").to_string()
}

fn weekday_name(i: usize) -> &'static str {
    ["mon", "tue", "wed", "thu", "fri", "sat", "sun"][i % 7]
}

fn tilde(path: &str, home: &str) -> String {
    match path.strip_prefix(home) {
        Some(rest) if home.len() > 1 && (rest.is_empty() || rest.starts_with('/')) => {
            format!("~{rest}")
        }
        _ => path.to_string(),
    }
}

/// Whether `cwd` is under one of `prefixes` (component-wise).
pub fn excluded(cwd: &str, prefixes: &[String]) -> bool {
    prefixes.iter().any(|p| {
        let p = p.trim_end_matches('/');
        !p.is_empty()
            && cwd
                .strip_prefix(p)
                .is_some_and(|r| r.is_empty() || r.starts_with('/'))
    })
}

/// `insights.exclude` as prefixes: comma-separated, `~` expanded.
pub fn exclude_list(setting: &str, home: &str) -> Vec<String> {
    setting
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| match s.strip_prefix('~') {
            Some(rest) => format!("{home}{rest}"),
            None => s.to_string(),
        })
        .collect()
}

/// When automatic runs are due: `every_days` after the last run, never
/// while one is running, never with `every_days = 0`.
pub fn auto_run_due(state: &InsightsState, every_days: u32, now_ms: i64) -> bool {
    every_days > 0
        && !state.runs.iter().any(|r| r.status == RunStatus::Running)
        && now_ms - state.last_run_at >= i64::from(every_days) * 86_400_000
}

/// When the next automatic run starts: `every_days` after the last one, or
/// now when that is past; `None` with `every_days = 0`.
pub fn next_auto_run(state: &InsightsState, every_days: u32, now_ms: i64) -> Option<i64> {
    (every_days > 0).then(|| (state.last_run_at + i64::from(every_days) * 86_400_000).max(now_ms))
}

/// Why the newest settled run failed; `None` when it finished.
pub fn last_failure(state: &InsightsState) -> Option<&str> {
    state
        .runs
        .iter()
        .find(|r| r.status != RunStatus::Running)
        .filter(|r| r.status == RunStatus::Failed)
        .map(|r| r.note.as_str())
}

/// The digest of `src`, bounded to about [`MAX_DIGEST_BYTES`].
pub fn build_digest(src: &Sources) -> Digest {
    let local = src.local;
    let mut d = Digest {
        version: 1,
        window: Window {
            from: local(src.from_ms).format("%Y-%m-%d").to_string(),
            to: local(src.to_ms).format("%Y-%m-%d").to_string(),
            days: src.days,
        },
        ..Digest::default()
    };
    let in_window = |at: i64| (src.from_ms..=src.to_ms).contains(&at);
    let kept: Vec<&Extract> = src
        .extracts
        .iter()
        .filter(|e| !excluded(&e.cwd, src.exclude))
        .collect();

    let mut hours = vec![0usize; 24];
    let mut weekdays = vec![0usize; 7];
    let mut sessions: HashSet<&str> = HashSet::new();
    let mut days: HashSet<chrono::NaiveDate> = HashSet::new();
    let mut by_project: BTreeMap<&str, (usize, HashSet<&str>)> = BTreeMap::new();
    let (mut short, mut restated, mut openers, mut repeated) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for e in &kept {
        let bot = src.bot_sessions.contains(&e.session);
        let mut first = true;
        for (i, p) in e.prompts.iter().enumerate() {
            if !in_window(p.at) {
                continue;
            }
            if !p.clash.is_empty() || (bot && i == 0) {
                d.totals.clash_prompts += 1;
                continue;
            }
            let at = local(p.at);
            hours[at.hour() as usize] += 1;
            weekdays[at.weekday().num_days_from_monday() as usize] += 1;
            sessions.insert(&e.session);
            days.insert(at.date());
            let proj = by_project.entry(e.cwd.as_str()).or_default();
            proj.0 += 1;
            proj.1.insert(&e.session);
            d.totals.prompts += 1;
            let occ = Occ {
                at,
                session: &e.session,
                project: &e.cwd,
                text: &p.text,
            };
            // Each prompt is evidence once: a rule restated, else a short
            // message, else a session's opener, else a request.
            let opener = std::mem::take(&mut first);
            if is_restated(&p.text) && p.text.split_whitespace().nth(1).is_some() {
                restated.push(occ);
            } else if let Some(key) = short_key(&redact(&p.text, src.home)) {
                // Keyed redacted, then redacted as keyed: lower case and a
                // trimmed `:` can change what a word reads as.
                short.push((redact(&key, src.home), occ));
            } else if opener {
                openers.push(occ);
            } else {
                repeated.push(occ);
            }
        }
    }
    (d.totals.agent_messages, d.totals.agent_senders) = agent_counts(&kept, &in_window, src.home);
    d.totals.sessions = sessions.len();
    d.totals.projects = by_project.len();
    d.totals.active_days = days.len();
    d.totals.hours = hours;
    d.totals.weekdays = weekdays;
    let mut projects: Vec<ProjectCount> = by_project
        .iter()
        .map(|(path, (prompts, s))| ProjectCount {
            path: shown_path(path, src.home),
            prompts: *prompts,
            sessions: s.len(),
        })
        .collect();
    projects.sort_by(|a, b| b.prompts.cmp(&a.prompts).then(a.path.cmp(&b.path)));
    projects.truncate(MAX_PROJECTS);
    d.projects = projects;

    d.repeated = clusters("repeated", &repeated, (3, 2), MAX_REPEATED, src.home);
    // A rule said once is still a rule your agents were not told.
    d.restated = clusters("restated", &restated, (1, 1), MAX_RESTATED, src.home);
    d.openers = clusters("openers", &openers, (3, 2), MAX_OPENERS, src.home);
    d.short = short_counts(&short);

    let notes: Vec<Occ> = src
        .notes
        .iter()
        .filter(|n| in_window(n.at) && !excluded(&n.project, src.exclude))
        .map(|n| Occ {
            at: local(n.at),
            session: &n.item,
            project: &n.project,
            text: &n.text,
        })
        .collect();
    d.change_requests = clusters(
        "change_requests",
        &notes,
        (2, 2),
        MAX_CHANGE_REQUESTS,
        src.home,
    );

    let (commands, pairs) = command_counts(&kept, &in_window, local, src.home);
    d.commands = commands;
    d.pairs = pairs;
    d.skills = skill_counts(&kept, &in_window, src.home);
    d.interrupts = interrupt_counts(&kept, &in_window, src.home);
    fit_budget(&mut d, MAX_DIGEST_BYTES);
    d
}

fn short_counts(short: &[(String, Occ)]) -> Vec<ShortCount> {
    let mut by: BTreeMap<&str, (usize, HashSet<chrono::NaiveDate>, HashSet<&str>)> =
        BTreeMap::new();
    for (key, o) in short {
        let e = by.entry(key.as_str()).or_default();
        e.0 += 1;
        e.1.insert(o.at.date());
        e.2.insert(o.session);
    }
    let mut out: Vec<ShortCount> = by
        .into_iter()
        .filter(|(_, (n, _, _))| *n >= 3)
        .map(|(text, (count, days, s))| ShortCount {
            id: String::new(),
            text: text.to_string(),
            count,
            days: days.len(),
            sessions: s.len(),
        })
        .collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then(a.text.cmp(&b.text)));
    out.truncate(MAX_SHORT);
    for (i, s) in out.iter_mut().enumerate() {
        s.id = format!("short:{}", i + 1);
    }
    out
}

type InWindow<'a> = &'a dyn Fn(i64) -> bool;

fn command_counts(
    kept: &[&Extract],
    in_window: InWindow,
    local: &dyn Fn(i64) -> NaiveDateTime,
    home: &str,
) -> (Vec<CommandCount>, Vec<PairCount>) {
    let mut by: HashMap<String, (usize, HashSet<chrono::NaiveDate>, HashSet<&str>)> =
        HashMap::new();
    let mut pairs: HashMap<(String, String), (usize, HashSet<&str>)> = HashMap::new();
    for e in kept {
        let mut prev: Option<String> = None;
        for c in e.commands.iter().filter(|c| in_window(c.at)) {
            let command = redact(&c.command, home);
            let entry = by.entry(command.clone()).or_default();
            entry.0 += 1;
            entry.1.insert(local(c.at).date());
            entry.2.insert(&e.session);
            if let Some(p) = prev.filter(|p| *p != command) {
                let pair = pairs.entry((p, command.clone())).or_default();
                pair.0 += 1;
                pair.1.insert(&e.session);
            }
            prev = Some(command);
        }
    }
    let mut commands: Vec<CommandCount> = by
        .into_iter()
        .filter(|(_, (n, _, _))| *n >= 3)
        .map(|(command, (count, days, s))| CommandCount {
            id: String::new(),
            command,
            count,
            days: days.len(),
            sessions: s.len(),
        })
        .collect();
    commands.sort_by(|a, b| b.count.cmp(&a.count).then(a.command.cmp(&b.command)));
    commands.truncate(MAX_COMMANDS);
    for (i, c) in commands.iter_mut().enumerate() {
        c.id = format!("commands:{}", i + 1);
    }
    let mut pairs: Vec<PairCount> = pairs
        .into_iter()
        .filter(|(_, (n, _))| *n >= MIN_PAIR)
        .map(|((first, then), (count, s))| PairCount {
            id: String::new(),
            first,
            then,
            count,
            sessions: s.len(),
        })
        .collect();
    pairs.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then(a.first.cmp(&b.first))
            .then(a.then.cmp(&b.then))
    });
    pairs.truncate(MAX_PAIRS);
    for (i, p) in pairs.iter_mut().enumerate() {
        p.id = format!("pairs:{}", i + 1);
    }
    (commands, pairs)
}

/// Relayed messages in the window, and their named senders.
fn agent_counts(kept: &[&Extract], in_window: InWindow, home: &str) -> (usize, Vec<SenderCount>) {
    let mut total = 0;
    let mut by: BTreeMap<String, usize> = BTreeMap::new();
    for m in kept
        .iter()
        .flat_map(|e| e.agent_messages.iter())
        .filter(|m| in_window(m.at))
    {
        total += 1;
        if !m.from.is_empty() {
            *by.entry(redact(&m.from, home)).or_default() += 1;
        }
    }
    let mut senders: Vec<SenderCount> = by
        .into_iter()
        .map(|(from, count)| SenderCount { from, count })
        .collect();
    senders.sort_by(|a, b| b.count.cmp(&a.count).then(a.from.cmp(&b.from)));
    senders.truncate(MAX_AGENT_SENDERS);
    (total, senders)
}

fn skill_counts(kept: &[&Extract], in_window: InWindow, home: &str) -> Vec<SkillCount> {
    let mut by: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for s in kept
        .iter()
        .flat_map(|e| e.skills.iter())
        .filter(|s| in_window(s.at))
    {
        let e = by.entry(redact(&s.name, home)).or_default();
        if s.typed {
            e.0 += 1;
        } else {
            e.1 += 1;
        }
    }
    let mut out: Vec<SkillCount> = by
        .into_iter()
        .map(|(name, (typed, invoked))| SkillCount {
            id: String::new(),
            name,
            typed,
            invoked,
        })
        .collect();
    out.sort_by(|a, b| {
        (b.typed + b.invoked)
            .cmp(&(a.typed + a.invoked))
            .then(a.name.cmp(&b.name))
    });
    out.truncate(MAX_SKILLS);
    for (i, s) in out.iter_mut().enumerate() {
        s.id = format!("skills:{}", i + 1);
    }
    out
}

fn interrupt_counts(kept: &[&Extract], in_window: InWindow, home: &str) -> Vec<InterruptCount> {
    let mut by: BTreeMap<&str, (usize, HashSet<&str>)> = BTreeMap::new();
    for e in kept {
        for _ in e.interrupts.iter().filter(|t| in_window(**t)) {
            let entry = by.entry(e.cwd.as_str()).or_default();
            entry.0 += 1;
            entry.1.insert(&e.session);
        }
    }
    let mut out: Vec<InterruptCount> = by
        .into_iter()
        .map(|(p, (count, s))| InterruptCount {
            project: shown_path(p, home),
            count,
            sessions: s.len(),
        })
        .collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then(a.project.cmp(&b.project)));
    out.truncate(MAX_INTERRUPTS);
    out
}

/// A word's comparison form: `findings`, `failed`, `fails` → `find`,
/// `fail`. Crude on purpose; labels keep the words as typed.
fn stem(w: &str) -> &str {
    if !w.is_ascii() || w.len() <= 4 {
        return w;
    }
    let w = match w.strip_suffix('s') {
        Some(r) if !r.ends_with('s') => r,
        _ => w,
    };
    for suffix in ["ing", "ed"] {
        if let Some(r) = w.strip_suffix(suffix).filter(|r| r.len() >= 3) {
            return r;
        }
    }
    w
}

/// Jaccard similarity of two sorted sets, and the size of their overlap.
fn jaccard(a: &[u32], b: &[u32]) -> (f64, usize) {
    let (mut i, mut j, mut both) = (0, 0, 0usize);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                both += 1;
                i += 1;
                j += 1;
            }
        }
    }
    let union = a.len() + b.len() - both;
    if union == 0 {
        (0.0, 0)
    } else {
        (both as f64 / union as f64, both)
    }
}

/// Greedy clustering: occurrences grouped by exact word set, the largest
/// groups seeding clusters, each later group joining the cluster whose seed
/// it is most similar to (Jaccard ≥ [`JACCARD`]). Kept: `count ≥ min_count`
/// on two days or more; ranked by count, then days.
fn clusters(list: &str, occs: &[Occ], min: (usize, usize), cap: usize, home: &str) -> Vec<Cluster> {
    let (min_count, min_days) = min;
    let mut vocab: HashMap<String, u32> = HashMap::new();
    let mut groups: BTreeMap<Vec<u32>, (Vec<usize>, Vec<String>)> = BTreeMap::new();
    for (i, o) in occs.iter().enumerate() {
        let tokens = normalize(&redact(o.text, home));
        let mut set: Vec<u32> = tokens
            .iter()
            .map(|t| {
                let n = vocab.len() as u32;
                *vocab.entry(stem(t).to_string()).or_insert(n)
            })
            .collect();
        set.sort_unstable();
        set.dedup();
        if set.len() < 2 {
            continue;
        }
        groups
            .entry(set)
            .or_insert_with(|| (Vec::new(), tokens))
            .0
            .push(i);
    }
    let mut groups: Vec<(Vec<u32>, Vec<usize>, Vec<String>)> = groups
        .into_iter()
        .map(|(set, (members, tokens))| (set, members, tokens))
        .collect();
    groups.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.1[0].cmp(&b.1[0])));

    // Seed set, members, label tokens.
    let mut out: Vec<(Vec<u32>, Vec<usize>, Vec<String>)> = Vec::new();
    let mut index: HashMap<u32, Vec<usize>> = HashMap::new();
    for (set, members, tokens) in groups {
        let mut best: Option<(f64, usize)> = None;
        let candidates: BTreeSet<usize> = set
            .iter()
            .filter_map(|t| index.get(t))
            .flatten()
            .copied()
            .collect();
        for c in candidates {
            let (s, both) = jaccard(&out[c].0, &set);
            let alike = s >= JACCARD || (s >= JACCARD_LONG && both >= SHARED_WORDS);
            if alike && best.is_none_or(|(b, _)| s > b) {
                best = Some((s, c));
            }
        }
        match best {
            Some((_, c)) => out[c].1.extend(members),
            None => {
                for t in &set {
                    index.entry(*t).or_default().push(out.len());
                }
                out.push((set, members, tokens));
            }
        }
    }
    let mut built: Vec<Cluster> = out
        .into_iter()
        .map(|(_, members, tokens)| cluster_of(&members, &tokens, occs, home))
        .filter(|c| c.count >= min_count && c.days >= min_days)
        .collect();
    built.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then(b.days.cmp(&a.days))
            .then(a.first.cmp(&b.first))
    });
    built.truncate(cap);
    for (i, c) in built.iter_mut().enumerate() {
        c.id = format!("{list}:{}", i + 1);
    }
    built
}

fn cluster_of(members: &[usize], tokens: &[String], occs: &[Occ], home: &str) -> Cluster {
    let mut ms: Vec<&Occ> = members.iter().map(|i| &occs[*i]).collect();
    ms.sort_by_key(|o| o.at);
    let mut hours = vec![0usize; 24];
    let mut weekdays = vec![0usize; 7];
    let mut days = BTreeSet::new();
    let mut sessions = HashSet::new();
    let mut projects: HashMap<&str, usize> = HashMap::new();
    for o in &ms {
        hours[o.at.hour() as usize] += 1;
        weekdays[o.at.weekday().num_days_from_monday() as usize] += 1;
        days.insert(o.at.date());
        sessions.insert(o.session);
        *projects.entry(o.project).or_default() += 1;
    }
    let mut projects: Vec<(&str, usize)> = projects.into_iter().collect();
    projects.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    // Oldest, newest and one between: the spread says more than three alike.
    let picks: Vec<&Occ> = match ms.len() {
        0..=3 => ms.clone(),
        n => vec![ms[0], ms[n / 2], ms[n - 1]],
    };
    let mut examples: Vec<String> = Vec::new();
    for o in picks {
        let e = example(o.text, home);
        if !examples.contains(&e) && examples.len() < MAX_EXAMPLES {
            examples.push(e);
        }
    }
    Cluster {
        id: String::new(),
        // Redacted again: `bearer secret` reads as a bearer token.
        label: redact(
            &tokens
                .iter()
                .take(12)
                .cloned()
                .collect::<Vec<_>>()
                .join(" "),
            home,
        ),
        count: ms.len(),
        days: days.len(),
        sessions: sessions.len(),
        projects: projects
            .iter()
            .take(3)
            .map(|(p, _)| shown_path(p, home))
            .collect(),
        first: ms.first().map(|o| stamp(o.at)).unwrap_or_default(),
        last: ms.last().map(|o| stamp(o.at)).unwrap_or_default(),
        examples,
        routine: routine(&ms.iter().map(|o| o.at).collect::<Vec<_>>()),
        hours,
        weekdays,
    }
}

/// A routine: at least 60 % of the occurrences in one two-hour band, on
/// three distinct days or more.
pub fn routine(times: &[NaiveDateTime]) -> Option<Routine> {
    if times.len() < 3 {
        return None;
    }
    // The fullest band; on a tie, the one whose first hour holds the most.
    let at = |h: u32| times.iter().filter(|t| t.hour() == h).count();
    let (from, in_band) = (0..23u32)
        .map(|h| {
            let band: Vec<&NaiveDateTime> = times
                .iter()
                .filter(|t| (h..h + 2).contains(&t.hour()))
                .collect();
            (h, band)
        })
        .max_by(|a, b| {
            (a.1.len(), at(a.0))
                .cmp(&(b.1.len(), at(b.0)))
                .then(b.0.cmp(&a.0))
        })?;
    let days: BTreeSet<_> = in_band.iter().map(|t| t.date()).collect();
    if in_band.len() * 10 < times.len() * 6 || days.len() < 3 {
        return None;
    }
    let weekdays: BTreeSet<usize> = in_band
        .iter()
        .map(|t| t.weekday().num_days_from_monday() as usize)
        .collect();
    Some(Routine {
        from_hour: from,
        to_hour: from + 2,
        weekdays: weekdays
            .into_iter()
            .map(|w| weekday_name(w).to_string())
            .collect(),
    })
}

/// Shrink `d` until its JSON is at most `max` bytes: third, then second
/// examples go from the lowest-ranked clusters first, then the lists' tails.
pub fn fit_budget(d: &mut Digest, max: usize) {
    let size = |d: &Digest| serde_json::to_vec(d).map_or(0, |v| v.len());
    for keep in [2usize, 1] {
        loop {
            if size(d) <= max {
                return;
            }
            let lists = [
                &mut d.change_requests,
                &mut d.openers,
                &mut d.restated,
                &mut d.repeated,
            ];
            let mut trimmed = false;
            for list in lists {
                if let Some(c) = list.iter_mut().rev().find(|c| c.examples.len() > keep) {
                    c.examples.truncate(keep);
                    trimmed = true;
                    break;
                }
            }
            if !trimmed {
                break;
            }
        }
    }
    while size(d) > max {
        let longest = [
            d.repeated.len(),
            d.restated.len(),
            d.openers.len(),
            d.change_requests.len(),
            d.commands.len(),
        ];
        match longest.iter().enumerate().max_by_key(|(_, n)| **n) {
            Some((_, 0)) | None => return,
            Some((0, _)) => drop(d.repeated.pop()),
            Some((1, _)) => drop(d.restated.pop()),
            Some((2, _)) => drop(d.openers.pop()),
            Some((3, _)) => drop(d.change_requests.pop()),
            Some(_) => drop(d.commands.pop()),
        }
    }
}

/// The digest in a few lines, for `clash insights digest`.
pub fn summary_text(d: &Digest) -> String {
    let mut out = format!(
        "{} → {} ({} days): {} prompts in {} sessions, {} projects, {} active days ({} written by clash, {} relayed from other agents, left out)\n",
        d.window.from,
        d.window.to,
        d.window.days,
        d.totals.prompts,
        d.totals.sessions,
        d.totals.projects,
        d.totals.active_days,
        d.totals.clash_prompts,
        d.totals.agent_messages
    );
    let section = |out: &mut String, title: &str, list: &[Cluster]| {
        if list.is_empty() {
            return;
        }
        out.push_str(&format!("\n{title}\n"));
        for c in list.iter().take(10) {
            let routine = c.routine.as_ref().map_or(String::new(), |r| {
                format!(
                    "  [{:02}–{:02}h {}]",
                    r.from_hour,
                    r.to_hour,
                    r.weekdays.join(",")
                )
            });
            out.push_str(&format!(
                "  {:>4}× {:>2}d  {}{routine}\n",
                c.count, c.days, c.label
            ));
        }
    };
    section(&mut out, "Repeated requests", &d.repeated);
    section(&mut out, "Rules restated", &d.restated);
    section(&mut out, "Session openers", &d.openers);
    section(&mut out, "Change requests", &d.change_requests);
    if !d.short.is_empty() {
        let s: Vec<String> = d
            .short
            .iter()
            .take(12)
            .map(|s| format!("{} ×{}", s.text, s.count))
            .collect();
        out.push_str(&format!("\nShort messages\n  {}\n", s.join(" · ")));
    }
    if !d.commands.is_empty() {
        let s: Vec<String> = d
            .commands
            .iter()
            .take(12)
            .map(|c| format!("{} ×{}", c.command, c.count))
            .collect();
        out.push_str(&format!("\nCommands agents ran\n  {}\n", s.join(" · ")));
    }
    if !d.skills.is_empty() {
        let s: Vec<String> = d
            .skills
            .iter()
            .take(10)
            .map(|k| format!("{} ×{}", k.name, k.typed + k.invoked))
            .collect();
        out.push_str(&format!("\nSkills\n  {}\n", s.join(" · ")));
    }
    out
}

// ── Context ──────────────────────────────────────────────────────────

/// `context.json`: what already exists, so nothing is suggested twice.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Context {
    pub keepers: Vec<KeeperBrief>,
    pub skills: Vec<SkillBrief>,
    pub workflow_items: Vec<ItemBrief>,
    pub outcomes: Vec<Outcome>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeeperBrief {
    pub name: String,
    pub about: String,
    /// One line per wake (`application::keeper::describe_wake`).
    pub wakes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkillBrief {
    pub name: String,
    pub description: String,
    pub source: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemBrief {
    pub title: String,
    pub project: String,
    pub status: String,
}

// ── Suggestions ──────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SuggestionKind {
    Keeper,
    Workflow,
    Skill,
    Instruction,
    ClashFeature,
}

impl SuggestionKind {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "keeper" => Self::Keeper,
            "workflow" => Self::Workflow,
            "skill" => Self::Skill,
            "instruction" => Self::Instruction,
            "clash-feature" => Self::ClashFeature,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Keeper => "keeper",
            Self::Workflow => "workflow",
            Self::Skill => "skill",
            Self::Instruction => "instruction",
            Self::ClashFeature => "clash-feature",
        }
    }

    /// The field its draft is in.
    fn draft_field(self) -> &'static str {
        match self {
            Self::ClashFeature => "feature",
            other => other.as_str(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Evidence {
    pub signal: String,
    pub count: u64,
    pub days: u64,
    pub examples: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct WorkflowDraft {
    pub title: String,
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub repo_path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SkillDraft {
    pub name: String,
    pub description: String,
    pub body: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct InstructionDraft {
    pub text: String,
    /// `user` | `project`.
    pub scope: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub project: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct FeatureDraft {
    pub title: String,
    pub problem: String,
    pub proposal: String,
}

/// A suggestion's draft, serialized under the field its kind names.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Draft {
    Keeper(Box<Keeper>),
    Workflow(WorkflowDraft),
    Skill(SkillDraft),
    Instruction(InstructionDraft),
    Feature(FeatureDraft),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Suggestion {
    pub key: String,
    pub kind: SuggestionKind,
    pub title: String,
    pub why: String,
    pub evidence: Evidence,
    pub saves: String,
    /// `high` | `medium` | `low`.
    pub confidence: String,
    #[serde(flatten)]
    pub draft: Draft,
}

impl Suggestion {
    /// `kind:key`, what outcomes are recorded against.
    pub fn identity(&self) -> String {
        format!("{}:{}", self.kind.as_str(), self.key)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Suggestions {
    pub summary: String,
    pub suggestions: Vec<Suggestion>,
    /// Entries left out: unknown kind, bad key or draft, a duplicate, past
    /// [`MAX_SUGGESTIONS`].
    pub dropped: usize,
}

/// A suggestion's key: `[a-z0-9-]{1,60}`.
pub fn valid_key(k: &str) -> bool {
    (1..=60).contains(&k.len())
        && k.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A skill folder name a suggestion may install: `[a-z0-9-]{1,64}`, not
/// starting with `-`.
pub fn valid_skill_name(n: &str) -> bool {
    (1..=64).contains(&n.len())
        && !n.starts_with('-')
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Longest `SKILL.md` a suggestion may carry.
pub const MAX_SKILL_BODY: usize = 32 * 1024;
/// Longest instruction a suggestion may add to a CLAUDE.md.
pub const MAX_INSTRUCTION: usize = 2000;

fn text(v: &serde_json::Value, field: &str, cap: usize) -> String {
    let s = v.get(field).and_then(|x| x.as_str()).unwrap_or("").trim();
    let s: String = s
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect();
    cap_chars(&s, cap)
}

fn draft_of(kind: SuggestionKind, v: &serde_json::Value) -> Option<Draft> {
    let d = v.get(kind.draft_field()).filter(|d| d.is_object())?;
    Some(match kind {
        SuggestionKind::Keeper => {
            let mut k: Keeper = serde_json::from_value(d.clone()).ok()?;
            k.id.clear();
            k.session_id.clear();
            k.created_at = 0;
            k.paused = false;
            // The draft only pre-fills the editor; it is checked as the
            // editor would save it, with a stand-in folder when it has none.
            let mut probe = k.clone();
            if probe.cwd.trim().is_empty() {
                probe.cwd = "~".into();
            }
            if probe.autonomy == "full" {
                return None;
            }
            let normal = crate::application::keeper::normalize(probe).ok()?;
            if normal.wakes.is_empty() {
                return None;
            }
            Draft::Keeper(Box::new(Keeper {
                cwd: k.cwd.trim().to_string(),
                ..normal
            }))
        }
        SuggestionKind::Workflow => {
            let w = WorkflowDraft {
                title: text(d, "title", 120),
                description: text(d, "description", 4000),
                repo_path: text(d, "repo_path", 400),
            };
            if w.title.is_empty() {
                return None;
            }
            Draft::Workflow(w)
        }
        SuggestionKind::Skill => {
            let body = d.get("body").and_then(|b| b.as_str()).unwrap_or("").trim();
            let s = SkillDraft {
                name: text(d, "name", 64),
                description: text(d, "description", 300),
                body: format!("{body}\n"),
            };
            if !valid_skill_name(&s.name) || body.is_empty() || body.len() > MAX_SKILL_BODY {
                return None;
            }
            Draft::Skill(s)
        }
        SuggestionKind::Instruction => {
            let i = InstructionDraft {
                text: text(d, "text", MAX_INSTRUCTION),
                scope: text(d, "scope", 10),
                project: text(d, "project", 400),
            };
            let scope_ok = match i.scope.as_str() {
                "user" => true,
                "project" => i.project.starts_with('/') || i.project.starts_with('~'),
                _ => false,
            };
            if i.text.is_empty() || !scope_ok {
                return None;
            }
            Draft::Instruction(i)
        }
        SuggestionKind::ClashFeature => {
            let f = FeatureDraft {
                title: text(d, "title", 120),
                problem: text(d, "problem", 2000),
                proposal: text(d, "proposal", 4000),
            };
            if f.title.is_empty() {
                return None;
            }
            Draft::Feature(f)
        }
    })
}

/// `suggestions.json`, read leniently: an entry with an unknown kind, an
/// invalid key or draft, a duplicate identity or past [`MAX_SUGGESTIONS`] is
/// dropped and counted. `Err` only when the file is not a JSON object with a
/// `suggestions` list — a run still writing it is not finished.
pub fn parse_suggestions(json: &str) -> Result<Suggestions, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
    let list = v
        .get("suggestions")
        .and_then(|s| s.as_array())
        .ok_or("no `suggestions` list")?;
    let mut out = Suggestions {
        summary: text(&v, "summary", 1000),
        ..Suggestions::default()
    };
    let mut seen = HashSet::new();
    for entry in list {
        let parsed = (|| {
            let kind = SuggestionKind::parse(entry.get("kind")?.as_str()?)?;
            let key = entry.get("key")?.as_str()?.trim().to_string();
            if !valid_key(&key) {
                return None;
            }
            let draft = draft_of(kind, entry)?;
            let ev = entry.get("evidence").cloned().unwrap_or_default();
            let num = |f: &str| ev.get(f).and_then(|x| x.as_u64()).unwrap_or(0);
            let confidence = match text(entry, "confidence", 10).as_str() {
                c @ ("high" | "medium" | "low") => c.to_string(),
                _ => "medium".to_string(),
            };
            Some(Suggestion {
                key,
                kind,
                title: text(entry, "title", 120),
                why: text(entry, "why", 600),
                evidence: Evidence {
                    signal: text(&ev, "signal", 40),
                    count: num("count"),
                    days: num("days"),
                    examples: ev
                        .get("examples")
                        .and_then(|x| x.as_array())
                        .into_iter()
                        .flatten()
                        .filter_map(|x| x.as_str())
                        .take(MAX_EXAMPLES)
                        .map(|x| cap_chars(x.trim(), MAX_EXAMPLE))
                        .collect(),
                },
                saves: text(entry, "saves", 120),
                confidence,
                draft,
            })
        })();
        match parsed {
            Some(s) if out.suggestions.len() < MAX_SUGGESTIONS && seen.insert(s.identity()) => {
                out.suggestions.push(s)
            }
            _ => out.dropped += 1,
        }
    }
    Ok(out)
}

// ── Outcomes and runs ────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutcomeKind {
    /// Not wanted (optionally with a reason the next run reads).
    #[default]
    Dismissed,
    /// Already done another way.
    Done,
    /// Acted on through its action (a keeper saved, a skill installed…).
    Acted,
    /// Written by a newer clash; still an outcome, so the suggestion stays
    /// hidden.
    #[serde(other)]
    Unknown,
}

impl OutcomeKind {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "dismissed" => Self::Dismissed,
            "done" => Self::Done,
            "acted" => Self::Acted,
            _ => return None,
        })
    }
}

/// What became of a suggestion; its identity never comes back.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Outcome {
    /// `kind:key`.
    pub id: String,
    pub kind: String,
    pub key: String,
    pub title: String,
    pub outcome: OutcomeKind,
    pub reason: String,
    /// Epoch millis.
    pub at: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunStatus {
    #[default]
    Running,
    Finished,
    Failed,
    /// Written by a newer clash: settled, left as it is.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunRecord {
    /// The folder name, `YYYYMMDD-HHMM`.
    pub id: String,
    pub started_at: i64,
    /// The analyst's clash session id.
    pub session_id: String,
    /// The process running the analyst (the CLI, or the GUI whose daemon
    /// holds it); only that process can see its session.
    pub pid: u32,
    pub agent: String,
    pub status: RunStatus,
    pub finished_at: i64,
    /// Why it failed, or how many entries `suggestions.json` lost.
    pub note: String,
}

/// `<insights root>/state.json` (clash-only; `docs/insights.md`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InsightsState {
    /// Newest first, at most 50.
    pub runs: Vec<RunRecord>,
    pub outcomes: Vec<Outcome>,
    pub last_run_at: i64,
}

impl InsightsState {
    /// Record a run that just started, newest first.
    pub fn push_run(&mut self, run: RunRecord) {
        self.last_run_at = run.started_at;
        self.runs.retain(|r| r.id != run.id);
        self.runs.insert(0, run);
        self.runs.truncate(MAX_RUNS);
    }

    /// Record an outcome, replacing an earlier one for the same identity.
    pub fn record(&mut self, mut o: Outcome) {
        o.reason = cap_chars(o.reason.trim(), 300);
        self.outcomes.retain(|x| x.id != o.id);
        self.outcomes.push(o);
    }
}

/// A run's status from what is on disk: finished once `suggestions.json`
/// parses; failed once its session is gone without one, past a grace for a
/// session that is not listed yet, or once it is [`run_overdue`].
pub fn run_status(parsed: bool, alive: bool, started_at: i64, now_ms: i64) -> RunStatus {
    if parsed {
        RunStatus::Finished
    } else if run_overdue(started_at, now_ms) {
        RunStatus::Failed
    } else if alive || now_ms - started_at < RUN_GRACE_MS {
        RunStatus::Running
    } else {
        RunStatus::Failed
    }
}

/// Whether a run has been going longer than [`RUN_MAX_MINUTES`].
pub fn run_overdue(started_at: i64, now_ms: i64) -> bool {
    now_ms - started_at >= RUN_MAX_MINUTES * 60_000
}

/// A settled run's note: how many entries `suggestions.json` lost, or why
/// the run failed. `file` is the run's `suggestions.json`, `None` when absent.
pub fn settle_note(
    status: RunStatus,
    file: Option<&Result<Suggestions, String>>,
    overdue: bool,
) -> String {
    let unreadable = match file {
        Some(Err(e)) => Some(format!("suggestions.json unreadable: {e}")),
        _ => None,
    };
    match (status, file) {
        (RunStatus::Finished, Some(Ok(s))) if s.dropped > 0 => {
            format!("{} entries dropped", s.dropped)
        }
        (RunStatus::Failed, _) if overdue => {
            let took = format!("took longer than {RUN_MAX_MINUTES} minutes");
            match unreadable {
                Some(u) => format!("{took}; {u}"),
                None => took,
            }
        }
        (RunStatus::Failed, _) => unreadable
            .unwrap_or_else(|| "the analyst ended without writing suggestions.json".to_string()),
        _ => String::new(),
    }
}

/// A run's folder name: its local start minute, suffixed when taken.
pub fn run_id(now: NaiveDateTime, taken: &[String]) -> String {
    let base = now.format("%Y%m%d-%H%M").to_string();
    let mut id = base.clone();
    let mut n = 2;
    while taken.contains(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// Whether `id` can name a run folder ([`run_id`]'s shape), so an id from
/// outside never escapes the runs folder.
pub fn valid_run_id(id: &str) -> bool {
    (13..=20).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_digit())
        && id.chars().all(|c| c.is_ascii_digit() || c == '-')
}

impl Suggestion {
    /// The draft's folders as real paths: the digest says `~`, editors and
    /// writes need the home folder.
    pub fn expand_home(&mut self, home: &str) {
        let path = match &mut self.draft {
            Draft::Keeper(k) => &mut k.cwd,
            Draft::Workflow(w) => &mut w.repo_path,
            Draft::Instruction(i) => &mut i.project,
            Draft::Skill(_) | Draft::Feature(_) => return,
        };
        *path = crate::application::text::expand_tilde(path, home);
    }
}

/// A suggestion still waiting for you, with the run that made it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenSuggestion {
    pub run_id: String,
    /// `kind:key`.
    pub identity: String,
    #[serde(flatten)]
    pub suggestion: Suggestion,
}

/// Every run's suggestions, newest run first: one per identity (the newest
/// wins), minus those with an outcome.
pub fn open_suggestions(
    runs_newest_first: &[(String, Suggestions)],
    outcomes: &[Outcome],
) -> Vec<OpenSuggestion> {
    let closed: HashSet<&str> = outcomes.iter().map(|o| o.id.as_str()).collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (run, file) in runs_newest_first {
        for s in &file.suggestions {
            let id = s.identity();
            if !closed.contains(id.as_str()) && seen.insert(id.clone()) {
                out.push(OpenSuggestion {
                    run_id: run.clone(),
                    identity: id,
                    suggestion: s.clone(),
                });
            }
        }
    }
    out
}

/// The main checkout a linked worktree belongs to, from its `.git` file
/// (`gitdir: <repo>/.git/worktrees/<name>`); None when it names no such path.
/// A clash-feature item is created in the main checkout, never a worktree.
pub fn worktree_main(dot_git: &str) -> Option<std::path::PathBuf> {
    let gitdir = dot_git.trim().strip_prefix("gitdir:")?.trim();
    let (repo, name) = gitdir.rsplit_once("/.git/worktrees/")?;
    (!repo.is_empty() && !name.is_empty()).then(|| std::path::PathBuf::from(repo))
}

/// Whether a checkout's origin (`owner/repo`) is clash's own repository.
pub fn is_clash_origin(origin: &str, clash_repo: &str) -> bool {
    origin.trim().eq_ignore_ascii_case(clash_repo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worktree_names_its_main_checkout() {
        assert_eq!(
            worktree_main("gitdir: /src/clash/.git/worktrees/feat-x\n"),
            Some(std::path::PathBuf::from("/src/clash"))
        );
        assert_eq!(worktree_main("gitdir: ../elsewhere"), None);
        assert_eq!(worktree_main("not a gitdir"), None);
    }

    #[test]
    fn clash_origin_ignores_case_and_spaces() {
        assert!(is_clash_origin(" Owner/Clash\n", "owner/clash"));
        assert!(!is_clash_origin("owner/clash-fork", "owner/clash"));
    }

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn ms(s: &str) -> i64 {
        t(s).and_utc().timestamp_millis()
    }

    fn utc(ms: i64) -> NaiveDateTime {
        chrono::DateTime::from_timestamp_millis(ms)
            .unwrap()
            .naive_utc()
    }

    fn user(text: &str, at: &str) -> String {
        serde_json::json!({
            "type": "user", "timestamp": at, "cwd": "/w/app", "isSidechain": false,
            "origin": { "kind": "human" },
            "message": { "role": "user", "content": text }
        })
        .to_string()
    }

    #[test]
    fn a_transcript_yields_prompts_commands_skills_and_interrupts() {
        let mut e = Extract::default();
        let bash = serde_json::json!({
            "parentUuid": "p", "isSidechain": false, "timestamp": "2026-11-02T09:00:01Z",
            "message": { "role": "assistant", "content": [
                { "type": "tool_use", "name": "Bash", "input": { "command": "cargo fmt && cargo clippy -- -D warnings 2>&1 | tail -5" } },
                { "type": "tool_use", "name": "Skill", "input": { "skill": "clash-pr-review" } }
            ] },
            "type": "assistant"
        });
        let lines = [
            user("fix the flaky login test", "2026-11-02T09:00:00Z"),
            bash.to_string(),
            serde_json::json!({ "type": "user", "timestamp": "2026-11-02T09:01:00Z",
                "message": { "content": [ { "tool_use_id": "x", "type": "tool_result", "content": "ok" } ] } })
            .to_string(),
            serde_json::json!({ "type": "user", "timestamp": "2026-11-02T09:02:00Z", "isMeta": true,
                "message": { "content": "Base directory for this skill" } })
            .to_string(),
            serde_json::json!({ "type": "user", "timestamp": "2026-11-02T09:03:00Z",
                "origin": { "kind": "task-notification" }, "message": { "content": "<task-notification>" } })
            .to_string(),
            user("[Request interrupted by user]", "2026-11-02T09:04:00Z"),
            user(
                "<command-message>clash-pr-review</command-message>\n<command-name>/clash-pr-review</command-name>\n<command-args>42</command-args>",
                "2026-11-02T09:05:00Z",
            ),
            user(
                "<command-name>/clear</command-name>\n<command-args></command-args>",
                "2026-11-02T09:05:30Z",
            ),
            user("Use the clash-workflow skill. Workflow item directory: /w. Phase: plan.", "2026-11-02T09:06:00Z"),
            serde_json::json!({ "type": "user", "timestamp": "2026-11-02T09:07:00Z", "entrypoint": "sdk-cli",
                "message": { "content": "Reply with exactly: PONG" } })
            .to_string(),
            r#"{"type":"api-request-blob","message":{"content":"Use the x skill"}}"#.to_string(),
        ];
        for l in &lines {
            read_line(l, &mut e);
        }
        assert_eq!(e.cwd, "/w/app");
        let texts: Vec<(&str, &str)> = e
            .prompts
            .iter()
            .map(|p| (p.text.as_str(), p.clash.as_str()))
            .collect();
        assert_eq!(texts[0], ("fix the flaky login test", ""));
        assert_eq!(texts[1], ("/clash-pr-review 42", ""));
        assert_eq!(texts[2].1, "workflow");
        assert_eq!(texts.len(), 3);
        let cmds: Vec<&str> = e.commands.iter().map(|c| c.command.as_str()).collect();
        assert_eq!(cmds, ["cargo fmt", "cargo clippy"]);
        assert_eq!(
            e.skills
                .iter()
                .map(|s| (s.name.as_str(), s.typed))
                .collect::<Vec<_>>(),
            [("clash-pr-review", false), ("clash-pr-review", true)]
        );
        assert_eq!(e.interrupts.len(), 1);
    }

    const IDLE: &str = "Another Claude session sent a message:\n<teammate-message teammate_id=\"tests\" color=\"green\">\n{\"type\":\"idle_notification\",\"from\":\"tests\",\"idleReason\":\"available\"}\n</teammate-message>";
    const HAND_BACK: &str =
        "Another Claude session sent a message:\n<agent-message from=\"a49f\">done</agent-message>";
    /// Typed by you, a teammate's report pasted first: `origin` says human.
    const PASTED: &str = "<teammate-message teammate_id=\"tests\">3 failures</teammate-message>\nwhy are these failing?";
    const KEEPER_REPLY: &str = "[reply from keeper ci · call 3]\nthe build is green again on main";

    /// A user line with no `origin`, the shape older Claude Code writes and
    /// the one relayed teammate messages leaked through.
    fn unlabelled(text: &str, at: &str) -> String {
        serde_json::json!({
            "type": "user", "timestamp": at, "cwd": "/w/app", "isSidechain": false,
            "message": { "role": "user", "content": text }
        })
        .to_string()
    }

    /// A relayed message as newer Claude Code labels it.
    fn peer(text: &str, at: &str) -> String {
        serde_json::json!({
            "type": "user", "timestamp": at, "cwd": "/w/app", "isMeta": true,
            "origin": { "kind": "peer" },
            "message": { "role": "user", "content": text }
        })
        .to_string()
    }

    fn extract_from_lines(session: &str, lines: &[String]) -> Extract {
        let mut e = Extract {
            session: session.into(),
            ..Extract::default()
        };
        for l in lines {
            read_line(l, &mut e);
        }
        e
    }

    #[test]
    fn a_relayed_message_is_known_by_how_it_starts() {
        let some = |s: &str| Some(s.to_string());
        for (text, want) in [
            (IDLE, some("tests")),
            (
                "Another Claude session sent a message while you were working:\n<teammate-message teammate_id=\"security\">x</teammate-message>",
                some("security"),
            ),
            (
                "<teammate-message teammate_id=\"team-lead\" color=\"blue\">go</teammate-message>",
                some("team-lead"),
            ),
            (HAND_BACK, some("")),
            (
                "Another Claude session sent a message:\n<agent-message from=\"a49f\">I changed heard_in to parse <teammate-message teammate_id=\"tests\"> blocks</agent-message>",
                some(""),
            ),
            ("<agent-message from=\"a49f\">done</agent-message>", some("")),
            (
                "Another Claude session sent a message: <teammate-message teammate_id=\"tests\" color=\"green\">x</teammate-message>",
                some("tests"),
            ),
            (
                "Another Claude session sent a message while you were working:\n<cross-session-message from=\"uds:/tmp/cc-socks/1.sock\">hi</cross-session-message>",
                some(""),
            ),
            ("  \n<teammate-message teammate_id=\"docs\">x</teammate-message>", some("docs")),
            (
                "Another Claude session sent a message (relayed)\n<teammate-message teammate_id=\"tests\">x</teammate-message>",
                some("tests"),
            ),
            (
                "Another Claude session sent a message <teammate-message teammate_id=\"a:b\">x</teammate-message>",
                some("a:b"),
            ),
            (
                "why does <teammate-message teammate_id=\"tests\"> show up in the inbox?",
                None,
            ),
            (KEEPER_REPLY, None),
            ("fix the flaky login test", None),
        ] {
            assert_eq!(agent_sender(text), want, "{text}");
        }
        let long = format!("<teammate-message teammate_id=\"{}\">x", "a".repeat(200));
        assert_eq!(agent_sender(&long).map(|f| f.chars().count()), Some(80));
    }

    #[test]
    fn relayed_messages_are_counted_apart_from_prompts() {
        let sidechain = serde_json::json!({
            "type": "user", "timestamp": "2026-11-02T09:02:00Z", "cwd": "/w/app", "isSidechain": true,
            "message": { "content": "<teammate-message teammate_id=\"team-lead\">fix it</teammate-message>" }
        })
        .to_string();
        let e = extract_from_lines(
            "s",
            &[
                unlabelled(IDLE, "2026-11-02T09:00:00Z"),
                peer(HAND_BACK, "2026-11-02T09:01:00Z"),
                sidechain,
                unlabelled(KEEPER_REPLY, "2026-11-02T09:03:00Z"),
                user("fix the flaky login test", "2026-11-02T09:04:00Z"),
                user(PASTED, "2026-11-02T09:05:00Z"),
            ],
        );
        assert_eq!(
            e.agent_messages,
            [
                AgentRec {
                    at: ms("2026-11-02 09:00"),
                    from: "tests".into()
                },
                AgentRec {
                    at: ms("2026-11-02 09:01"),
                    from: String::new()
                },
            ]
        );
        let prompts: Vec<(&str, &str)> = e
            .prompts
            .iter()
            .map(|p| (p.text.as_str(), p.clash.as_str()))
            .collect();
        assert_eq!(
            prompts,
            [
                (KEEPER_REPLY, "keeper"),
                ("fix the flaky login test", ""),
                (PASTED, "")
            ]
        );
    }

    #[test]
    fn relayed_messages_reach_no_cluster() {
        let extracts: Vec<Extract> = (2..5)
            .map(|day| {
                let at = |m: u32| format!("2026-11-0{day}T09:{m:02}:00Z");
                extract_from_lines(
                    &format!("s{day}"),
                    &[
                        unlabelled(IDLE, &at(0)),
                        user("open the app and check the login flow", &at(1)),
                        peer(HAND_BACK, &at(2)),
                        unlabelled(KEEPER_REPLY, &at(3)),
                        unlabelled(IDLE, &at(4)),
                        user("rebase the feature branch on main and push it", &at(5)),
                    ],
                )
            })
            .collect();
        let none = HashSet::new();
        let d = build_digest(&sources(&extracts, &none, &[]));
        assert_eq!(d.totals.prompts, 6);
        assert_eq!(d.totals.hours.iter().sum::<usize>(), 6);
        assert_eq!(d.totals.weekdays.iter().sum::<usize>(), 6);
        assert_eq!(d.totals.clash_prompts, 3);
        assert_eq!(d.totals.agent_messages, 9);
        assert_eq!(
            d.totals.agent_senders,
            [SenderCount {
                from: "tests".into(),
                count: 6
            }]
        );
        assert_eq!(d.openers.len(), 1);
        assert_eq!(d.openers[0].count, 3);
        assert!(
            d.openers[0].label.contains("login"),
            "{}",
            d.openers[0].label
        );
        assert_eq!(d.repeated.len(), 1);
        assert_eq!(d.repeated[0].count, 3);
        let shown = serde_json::to_string(&(&d.repeated, &d.restated, &d.openers, &d.short))
            .unwrap()
            .to_lowercase();
        for leak in ["teammate", "another claude", "idle", "keeper", "green"] {
            assert!(!shown.contains(leak), "{leak} in {shown}");
        }
        assert!(summary_text(&d).contains("3 written by clash, 9 relayed from other agents"));
    }

    #[test]
    fn every_clash_generator_is_recognised() {
        use crate::application::teams;
        use crate::application::{keeper, keeper_bus, workflow, workflow_share};
        use crate::domain::keeper::Call;
        use crate::domain::workflow::{WorkflowMeta, WorkflowMode, WorkflowReview};
        let solo = workflow::Delegation::from_settings("solo", "");
        let crew = teams::TeamPreset {
            id: "crew".into(),
            roles: vec![teams::Role {
                name: "backend".into(),
                ..teams::Role::default()
            }],
            ..teams::TeamPreset::default()
        };
        let k = Keeper {
            name: "CI".into(),
            skill: "clash-pr-review".into(),
            ..Keeper::default()
        };
        let call = Call {
            id: "c1".into(),
            source: "you".into(),
            text: "look at it".into(),
            ..Call::default()
        };
        let start = |skill: &str| keeper_bus::StartRequest {
            prompt: "fix it".into(),
            skill: skill.into(),
            ..keeper_bus::StartRequest::default()
        };
        let generated = [
            workflow::build_agent_prompt(
                "/w/p/s",
                &workflow::ExecutorKickoff {
                    phase: "implement",
                    ..workflow::ExecutorKickoff::default()
                },
            ),
            workflow::build_review_prompt(
                "/w/p/s",
                &WorkflowReview::default(),
                WorkflowMode::Full,
                &solo,
            ),
            workflow::build_dive_prompt(
                "/w/p/s",
                crate::domain::workflow::ReviewTarget::default(),
                "3",
                "",
                WorkflowMode::Full,
                &solo,
            ),
            workflow::discussion_prompt(&WorkflowMeta::default(), "s", "/w/p/s", &[], None, ""),
            workflow_share::share_prompt(None, "slack", "/tmp/x.md", "Auth", None),
            keeper::call_prompt(
                &k,
                "/k",
                "abcd",
                &call,
                &keeper::ReplyWay::Nowhere,
                "09:00",
                &keeper::CallContext::default(),
            ),
            keeper::call_prompt(
                &Keeper {
                    skill: String::new(),
                    ..k.clone()
                },
                "/k",
                "abcd",
                &call,
                &keeper::ReplyWay::Nowhere,
                "09:00",
                &keeper::CallContext::default(),
            ),
            keeper_bus::reply_text("CI", "done"),
            keeper_bus::tell_text("CI", "go"),
            keeper_bus::start_prompt(AgentKind::Claude, "CI", &start(""), false),
            keeper_bus::start_prompt(AgentKind::Claude, "CI", &start("clash-pr-review"), false),
            keeper_bus::start_prompt(AgentKind::Omp, "CI", &start("clash-pr-review"), false),
            keeper_bus::start_prompt(AgentKind::Claude, "CI", &start(""), true),
            keeper_bus::start_prompt(AgentKind::Claude, "CI", &start("clash-pr-review"), true),
            keeper_bus::start_prompt(AgentKind::Omp, "CI", &start("clash-pr-review"), true),
            kickoff_prompt(AgentKind::Claude, "20261204-0930"),
            kickoff_prompt(AgentKind::Hermes, "20261204-0930"),
            teams::lead_prompt(&crew, "build the login page"),
            teams::member_prompt(&crew, &crew.roles[0]),
            keeper_bus::team_start_prompt("CI", &teams::lead_prompt(&crew, "fix it"), false),
            keeper_bus::team_start_prompt("CI", &teams::lead_prompt(&crew, "fix it"), true),
        ];
        for g in &generated {
            // Claude Code records a `/skill` first line as a slash command
            // whose arguments are the rest.
            let as_recorded = match g.strip_prefix('/') {
                Some(rest) => rest
                    .split_once(['\n', ' '])
                    .map_or("", |(_, args)| args)
                    .to_string(),
                None => g.clone(),
            };
            assert!(clash_origin(&as_recorded).is_some(), "not recognised: {g}");
        }
        assert_eq!(clash_origin("fix the login test"), None);
        assert_eq!(clash_origin("Use the force"), None);
        // The change-request notes clash composes open as `own_note` expects.
        let plan = include_str!("../../gui/dist/wf-plan.js");
        let checks = include_str!("../../gui/dist/wf-checks.js");
        assert!(plan.contains(&format!("`{}${{n}}", NOTE_OPENINGS[0])));
        assert!(checks.contains(&format!("`{}${{parts.length}}", NOTE_OPENINGS[1])));
    }

    #[test]
    fn redaction_takes_out_secrets_mail_and_home() {
        let home = "/Users/ada";
        let cases = [
            ("token ghp_abcdefghijklmnopqrstuvwxyz0123", "token [secret]"),
            ("export GITHUB_TOKEN=abc123", "export GITHUB_TOKEN=[secret]"),
            ("password: hunter2 ok", "password: [secret] ok"),
            ("mail ada@example.com now", "mail [email] now"),
            ("Authorization: Bearer abc.def", "Authorization: Bearer [secret]"),
            (
                "key AKIAIOSFODNN7EXAMPLE1 and sk-proj-abcdefghijklmnop",
                "key [secret] and [secret]",
            ),
            (
                "jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
                "jwt [secret]",
            ),
            (
                "sha 3f786850e387550fdab836ed7e6dc881de23001b done",
                "sha [secret] done",
            ),
            ("in /Users/ada/code/app", "in ~/code/app"),
        ];
        for (input, want) in cases {
            assert_eq!(redact(input, home), want, "{input}");
        }
        // Ordinary text survives.
        for keep in [
            "see https://github.com/o/r/pull/12 and src/application/insights.rs",
            "claude-opus-5-5 on PS-11923",
            "/Users/someone-else/projects/a-very-long-folder-name/inside",
        ] {
            assert_eq!(redact(keep, home), keep);
        }
        assert!(example(&"word ".repeat(200), home).chars().count() <= MAX_EXAMPLE);
    }

    #[test]
    fn redaction_covers_spaced_keys_url_credentials_and_client_passwords() {
        let home = "/Users/ada";
        let cases = [
            ("password = hunter2 ok", "password = [secret] ok"),
            ("password =hunter2", "password =[secret]"),
            (
                r#"{"api_key" : "k3y", "n": 1}"#,
                r#"{"api_key" : [secret] "n": 1}"#,
            ),
            (
                "db postgres://admin:hunter2@db/app",
                "db postgres://admin:[secret]@db/app",
            ),
            (
                "redis://:hunter2@cache:6379",
                "redis://:[secret]@cache:6379",
            ),
            ("token glpat-abcdefghijklmnopqrst", "token [secret]"),
            (
                "Authorization: Basic dXNlcjpwYXNzd29yZA==",
                "Authorization: Basic [secret]",
            ),
            (
                "mysql -u root -phunter2 app",
                "mysql -u root -p[secret] app",
            ),
            (
                "mysql -u root -p hunter2 app",
                "mysql -u root -p [secret] app",
            ),
            (
                "/usr/bin/mysqldump -phunter2 app",
                "/usr/bin/mysqldump -p[secret] app",
            ),
        ];
        for (input, want) in cases {
            assert_eq!(redact(input, home), want, "{input}");
        }
        // Not secrets: a basic auth word, a `-p` outside a MySQL command or
        // past its end, a URL without credentials.
        for keep in [
            "the basic idea is simple",
            "mkdir -p src/app",
            "mysql -u root app | grep -p x",
            "see https://example.com:8080/a@b",
        ] {
            assert_eq!(redact(keep, home), keep);
        }
    }

    /// Whatever the input, a redacted text is a fixed point of `redact`:
    /// what the digest's no-secret property rests on.
    #[test]
    fn redaction_is_idempotent() {
        let home = "/Users/ada";
        for text in [
            "password = hunter2\nmysql -phunter2 then -p x",
            r#""api_key" : "x", token: "y""#,
            "postgres://a:b@h/x and ada@example.com, Basic dXNlcjpwYXNzd29yZA==",
            "Bearer abc export GITHUB_TOKEN= hunter2 --token xyz",
            "glpat-abcdefghijklmnopqrst ghp_abcdefghijklmnopqrstuvwxyz0123:abc",
        ] {
            let once = redact(text, home);
            assert_eq!(redact(&once, home), once, "{text}");
            let ex = example(text, home);
            assert_eq!(redact(&ex, home), ex, "{text}");
        }
    }

    /// Every string the digest carries is already redacted, wherever it came
    /// from: short messages, openers, rules, requests, notes, commands,
    /// skills and folder names.
    #[test]
    fn no_digest_string_changes_under_redaction() {
        const RAW: [&str; 8] = [
            "hunter2pw",
            "k3yvalue9",
            "s3cretpw",
            "dXNlcjpwYXNzd29yZA",
            "myp4ss",
            "ada@example.com",
            "glpat-abc",
            "abcdefghijklmnopqrstuvwxyz0123",
        ];
        let prompts = [
            "glpat-abcdefghijklmnopqrst is what the deploy job reads on every run",
            "connect to postgres://admin:s3cretpw@db/app and dump the users table",
            "password = hunter2pw",
            "don't paste the api_key : k3yvalue9 into the logs again",
            "use Authorization: Basic dXNlcjpwYXNzd29yZA== against the staging api please",
            "run mysql -u root -p myp4ss2 db then check the rows for ada@example.com",
        ];
        let cwd = "/Users/ada/ada@example.com/app";
        let extracts: Vec<Extract> = (2..5)
            .map(|day| {
                let at = |m: usize| format!("2026-11-0{day} 09:{m:02}");
                let stamps: Vec<String> = (0..prompts.len()).map(at).collect();
                let texts: Vec<(&str, &str)> = stamps
                    .iter()
                    .zip(prompts)
                    .map(|(a, p)| (a.as_str(), p))
                    .collect();
                let mut e = extract(&format!("s{day}"), cwd, &texts);
                for c in [
                    "mysql -u root -pmyp4ss db",
                    "deploy --token ghp_abcdefghijklmnopqrstuvwxyz0123",
                ] {
                    e.commands.push(CommandRec {
                        at: ms(&at(50)),
                        command: c.into(),
                    });
                }
                e.skills.push(SkillRec {
                    at: ms(&at(51)),
                    name: "ship-ada@example.com".into(),
                    typed: true,
                });
                e.interrupts.push(ms(&at(52)));
                e.agent_messages.push(AgentRec {
                    at: ms(&at(53)),
                    from: "ada@example.com".into(),
                });
                e
            })
            .collect();
        let notes: Vec<Note> = (2..5)
            .map(|day| Note {
                at: ms(&format!("2026-11-0{day} 10:00")),
                project: cwd.into(),
                item: format!("i{day}"),
                text: "set PGPASSWORD=hunter2pw before the migration step runs".into(),
            })
            .collect();
        let none = HashSet::new();
        let mut src = sources(&extracts, &none, &[]);
        src.notes = &notes;
        let d = build_digest(&src);
        for (list, n) in [
            ("short", d.short.len()),
            ("repeated", d.repeated.len()),
            ("restated", d.restated.len()),
            ("openers", d.openers.len()),
            ("change_requests", d.change_requests.len()),
            ("commands", d.commands.len()),
            ("skills", d.skills.len()),
            ("interrupts", d.interrupts.len()),
            ("agent_senders", d.totals.agent_senders.len()),
        ] {
            assert!(n > 0, "{list} is empty");
        }
        fn strings(v: &serde_json::Value, out: &mut Vec<String>) {
            match v {
                serde_json::Value::String(s) => out.push(s.clone()),
                serde_json::Value::Array(a) => a.iter().for_each(|v| strings(v, out)),
                serde_json::Value::Object(o) => o.iter().for_each(|(k, v)| {
                    out.push(k.clone());
                    strings(v, out);
                }),
                _ => {}
            }
        }
        let mut all = Vec::new();
        strings(&serde_json::to_value(&d).unwrap(), &mut all);
        for s in &all {
            assert_eq!(&redact(s, "/Users/ada"), s);
            for raw in RAW {
                assert!(!s.contains(raw), "{raw} in {s}");
            }
        }
    }

    #[test]
    fn a_run_settles_after_its_maximum_age() {
        let max = RUN_MAX_MINUTES * 60_000;
        assert!(!run_overdue(0, max - 1) && run_overdue(0, max));
        assert_eq!(run_status(false, true, 0, max - 1), RunStatus::Running);
        assert_eq!(run_status(false, true, 0, max), RunStatus::Failed);
        assert_eq!(run_status(true, true, 0, max), RunStatus::Finished);
        let dropped = Ok(Suggestions {
            dropped: 2,
            ..Suggestions::default()
        });
        let bad: Result<Suggestions, String> = Err("eof".into());
        assert_eq!(
            settle_note(RunStatus::Finished, Some(&dropped), false),
            "2 entries dropped"
        );
        assert_eq!(
            settle_note(RunStatus::Failed, None, true),
            "took longer than 30 minutes"
        );
        assert_eq!(
            settle_note(RunStatus::Failed, Some(&bad), true),
            "took longer than 30 minutes; suggestions.json unreadable: eof"
        );
        assert_eq!(
            settle_note(RunStatus::Failed, Some(&bad), false),
            "suggestions.json unreadable: eof"
        );
        assert_eq!(
            settle_note(RunStatus::Failed, None, false),
            "the analyst ended without writing suggestions.json"
        );
    }

    #[test]
    fn a_newer_clashs_statuses_and_outcomes_still_read() {
        let run: RunRecord = serde_json::from_str(r#"{"id":"a","status":"paused"}"#).unwrap();
        assert_eq!(run.status, RunStatus::Unknown);
        let o: Outcome =
            serde_json::from_str(r#"{"id":"skill:lint","outcome":"snoozed"}"#).unwrap();
        assert_eq!(o.outcome, OutcomeKind::Unknown);
        let file = parse_suggestions(GOOD).unwrap();
        let open = open_suggestions(&[("r".into(), file)], &[o]);
        assert!(open.iter().all(|s| s.identity != "skill:lint"));
        assert!(!open.is_empty());
    }

    #[test]
    fn a_change_request_keeps_only_what_you_wrote() {
        use crate::domain::workflow::{DecisionRecord, DecisionStatus, DecisionsFile};
        assert_eq!(
            own_note("Apply agent review round 2 to the code.\n\nfix it"),
            None
        );
        assert_eq!(
            own_note("This change round applies 2 review rounds from one check run."),
            None
        );
        let file = DecisionsFile {
            decisions: vec![DecisionRecord {
                id: "D5".into(),
                text: "Which cache?".into(),
                status: DecisionStatus::Answered,
                answer: "LRU".into(),
                ..DecisionRecord::default()
            }],
            ..DecisionsFile::default()
        };
        let (section, _) = crate::application::decisions::change_request_section(&file);
        assert!(section.starts_with("### Decisions"), "{section}");
        assert_eq!(own_note(&section), None);
        let mine = format!("Rename the flag.\n\n### Changes\n\n1. rename it\n\n{section}");
        assert_eq!(
            own_note(&mine).as_deref(),
            Some("Rename the flag.\n\n### Changes\n\n1. rename it")
        );
    }

    #[test]
    fn normalisation_turns_variable_parts_into_placeholders() {
        assert_eq!(
            normalize("Please review https://github.com/o/r/pull/12 for PS-123 at src/a.rs"),
            ["review", "<pr>", "<ticket>", "<path>"].map(String::from)
        );
        assert_eq!(
            normalize("Fix 3 tests in abc1234\n```\nerror: lots of noise\n```\nthanks"),
            ["fix", "<n>", "tests", "<hash>", "<code>"].map(String::from)
        );
        assert!(normalize(&"word ".repeat(100)).len() <= MAX_TOKENS);
        assert_eq!(
            normalize("/clash-pr-review then /tmp/x"),
            ["clash", "pr", "review", "<path>"].map(String::from)
        );
        assert_eq!(short_key("Push!"), Some("push".into()));
        assert_eq!(short_key("yes  do it"), Some("yes do it".into()));
        assert_eq!(
            short_key("https://github.com/o/r/pull/9"),
            Some("<pr>".into())
        );
        assert_eq!(short_key("can you rebase the branch on main now"), None);
    }

    #[test]
    fn restated_rules_and_corrections_are_recognised() {
        for yes in [
            "Don't add comments to the code",
            "ok. never push to main",
            "you forgot to run clippy",
            "the build is broken again",
            "I told you to use write_atomic",
        ] {
            assert!(is_restated(yes), "{yes}");
        }
        for no in [
            "add a test for the parser",
            "I don't know which is best?",
            "you didn't push it, right?",
            "run the tests again",
        ] {
            assert!(!is_restated(no), "{no}");
        }
    }

    #[test]
    fn commands_normalise_to_their_first_words() {
        let cases: [(&str, &[&str]); 15] = [
            ("cd /w && cargo test -p clash 2>&1 | tail", &["cargo test"]),
            ("gh pr view 12 --json state", &["gh pr view"]),
            ("git -C /w/app push origin main | head", &["git push"]),
            ("git -C /w/app log --oneline; git status", &[]),
            ("FOO=1 timeout 30 npm run build", &["npm run build"]),
            ("rtk git push; echo done", &["git push"]),
            ("rtk proxy cargo build --release", &["cargo build"]),
            ("rtk gain", &[]),
            ("kubectl --context prod -n web get pods", &["kubectl get"]),
            ("python3 -m pytest -q", &["python3 pytest"]),
            ("python3 -I - <<'EOF'\nprint(1)\nEOF\nnode -e 'x'", &[]),
            ("python3 scripts/gen.py --all", &["python3"]),
            ("/usr/bin/grep -rn foo src && ls", &[]),
            (
                "git commit -m \"$(cat <<'EOF'\nfix: a && b\nEOF\n)\" && git push",
                &["git commit", "git push"],
            ),
            (
                "cat > f.txt <<EOF\nls && rm -rf x\nEOF\ngit add f.txt",
                &["git add"],
            ),
        ];
        for (cmd, want) in cases {
            assert_eq!(normalize_command(cmd), want, "{cmd}");
        }
    }

    #[test]
    fn routines_need_one_band_on_three_days() {
        let times = [
            "2026-11-02 09:10",
            "2026-11-03 09:40",
            "2026-11-04 10:20",
            "2026-11-05 16:00",
        ]
        .map(t);
        let r = routine(&times).unwrap();
        assert_eq!((r.from_hour, r.to_hour), (9, 11));
        assert_eq!(r.weekdays, ["mon", "tue", "wed"]);
        assert_eq!(routine(&times[..2]), None);
        let scattered = ["2026-11-02 09:00", "2026-11-03 13:00", "2026-11-04 18:00"].map(t);
        assert_eq!(routine(&scattered), None);
    }

    fn extract(session: &str, cwd: &str, prompts: &[(&str, &str)]) -> Extract {
        Extract {
            session: session.into(),
            cwd: cwd.into(),
            prompts: prompts
                .iter()
                .map(|(at, text)| PromptRec {
                    at: ms(at),
                    clash: clash_origin(text).unwrap_or_default().into(),
                    text: text.to_string(),
                })
                .collect(),
            ..Extract::default()
        }
    }

    fn sources<'a>(
        extracts: &'a [Extract],
        bots: &'a HashSet<String>,
        exclude: &'a [String],
    ) -> Sources<'a> {
        Sources {
            extracts,
            bot_sessions: bots,
            exclude,
            notes: &[],
            from_ms: ms("2026-11-01 00:00"),
            to_ms: ms("2026-11-14 23:59"),
            days: 14,
            home: "/Users/ada",
            local: &utc,
        }
    }

    #[test]
    fn the_digest_clusters_what_repeats_and_leaves_clash_out() {
        let extracts = vec![
            extract(
                "s1",
                "/Users/ada/app",
                &[
                    ("2026-11-02 09:00", "open the app and check the login flow"),
                    (
                        "2026-11-02 09:05",
                        "rebase the feature branch on main and push it",
                    ),
                    ("2026-11-02 09:06", "push"),
                    ("2026-11-02 09:07", "don't add comments please"),
                ],
            ),
            extract(
                "s2",
                "/Users/ada/app",
                &[
                    ("2026-11-03 09:00", "open the app and check the login flow"),
                    (
                        "2026-11-03 09:10",
                        "rebase this feature branch on main then push it",
                    ),
                    ("2026-11-03 09:11", "push"),
                    ("2026-11-03 09:12", "Don't add comments"),
                ],
            ),
            extract(
                "s3",
                "/Users/ada/app",
                &[
                    ("2026-11-04 09:00", "open the app and check the login flow"),
                    (
                        "2026-11-04 09:30",
                        "rebase the feature branch on main and push",
                    ),
                    ("2026-11-04 09:31", "push"),
                    ("2026-10-01 09:31", "push"),
                ],
            ),
            extract(
                "bot",
                "/Users/ada/app",
                &[
                    (
                        "2026-11-04 10:00",
                        "a kickoff in words clash no longer uses",
                    ),
                    (
                        "2026-11-04 10:01",
                        "Use the clash-workflow skill. Workflow item directory: /w.",
                    ),
                ],
            ),
            extract(
                "secret",
                "/Users/ada/private/x",
                &[(
                    "2026-11-04 10:00",
                    "rebase the feature branch on main and push it",
                )],
            ),
        ];
        let bots: HashSet<String> = ["bot".to_string()].into();
        let exclude = vec!["/Users/ada/private".to_string()];
        let d = build_digest(&sources(&extracts, &bots, &exclude));
        assert_eq!(d.totals.prompts, 11);
        assert_eq!(d.totals.clash_prompts, 2);
        assert_eq!(d.totals.sessions, 3);
        assert_eq!(d.projects[0].path, "~/app");
        assert_eq!(d.repeated.len(), 1);
        let r = &d.repeated[0];
        assert_eq!(
            (r.id.as_str(), r.count, r.days, r.sessions),
            ("repeated:1", 3, 3, 3)
        );
        assert_eq!(r.routine.as_ref().map(|r| r.from_hour), Some(9));
        assert_eq!(d.openers[0].count, 3);
        assert_eq!(d.restated[0].count, 2);
        assert_eq!(d.short[0].text, "push");
        assert_eq!(
            d.short[0].count, 3,
            "the October push is outside the window"
        );
        assert!(serde_json::to_vec(&d).unwrap().len() <= MAX_DIGEST_BYTES);
    }

    #[test]
    fn commands_and_pairs_are_counted_per_session() {
        let mut e = Extract {
            session: "s".into(),
            cwd: "/w".into(),
            ..Extract::default()
        };
        for day in 2..8 {
            let at = ms(&format!("2026-11-0{day} 10:00"));
            for c in ["cargo fmt", "cargo clippy", "cargo test"] {
                e.commands.push(CommandRec {
                    at,
                    command: c.into(),
                });
            }
        }
        let extracts = [e];
        let none = HashSet::new();
        let d = build_digest(&sources(&extracts, &none, &[]));
        assert_eq!(d.commands.len(), 3);
        assert_eq!(d.commands[0].count, 6);
        assert_eq!(d.commands[0].days, 6);
        let fmt_clippy = d
            .pairs
            .iter()
            .find(|p| p.first == "cargo fmt" && p.then == "cargo clippy")
            .unwrap();
        assert_eq!(fmt_clippy.count, 6);
        assert!(d.pairs.iter().all(|p| p.count >= MIN_PAIR));
    }

    #[test]
    fn the_budget_trims_examples_before_lists() {
        let cluster = |i: usize| Cluster {
            id: format!("repeated:{i}"),
            examples: vec!["x".repeat(MAX_EXAMPLE); 3],
            ..Cluster::default()
        };
        let mut d = Digest {
            repeated: (1..=40).map(cluster).collect(),
            ..Digest::default()
        };
        fit_budget(&mut d, 20_000);
        assert!(serde_json::to_vec(&d).unwrap().len() <= 20_000);
        assert_eq!(d.repeated.len(), 40, "no cluster goes while examples can");
        assert_eq!(d.repeated[39].examples.len(), 1);
        assert_eq!(d.repeated[0].examples.len(), 2);
        fit_budget(&mut d, 5_000);
        assert!(serde_json::to_vec(&d).unwrap().len() <= 5_000);
        assert!(d.repeated.len() < 40);
    }

    const GOOD: &str = r#"{
      "version": 1,
      "summary": "You review a lot.",
      "suggestions": [
        { "key": "monday-deps", "kind": "keeper", "title": "Deps on Mondays", "why": "7 times",
          "evidence": { "signal": "repeated:3", "count": 7, "days": 2, "examples": ["update deps"] },
          "saves": "15 min", "confidence": "high",
          "keeper": { "name": "Deps", "autonomy": "edits",
                      "wakes": [ { "on": { "kind": "daily", "at": "9:00", "days": ["mon"] }, "prompt": "bump" } ] } },
        { "key": "Bad Key", "kind": "skill", "skill": { "name": "x", "body": "b" } },
        { "key": "lint", "kind": "skill", "skill": { "name": "lint-all", "description": "d", "body": "---\nname: lint-all\n---\nRun it." } },
        { "key": "lint", "kind": "skill", "skill": { "name": "lint-all", "body": "dup" } },
        { "key": "x", "kind": "telepathy" },
        { "key": "no-draft", "kind": "workflow" },
        { "key": "rule", "kind": "instruction", "confidence": "sure",
          "instruction": { "text": "Use write_atomic.", "scope": "project", "project": "/w/app" } },
        { "key": "palette", "kind": "clash-feature", "feature": { "title": "A command palette", "problem": "p", "proposal": "q" } }
      ]
    }"#;

    #[test]
    fn suggestions_parse_leniently() {
        let s = parse_suggestions(GOOD).unwrap();
        assert_eq!(s.summary, "You review a lot.");
        let ids: Vec<String> = s.suggestions.iter().map(Suggestion::identity).collect();
        assert_eq!(
            ids,
            [
                "keeper:monday-deps",
                "skill:lint",
                "instruction:rule",
                "clash-feature:palette"
            ]
        );
        assert_eq!(s.dropped, 4);
        let Draft::Keeper(k) = &s.suggestions[0].draft else {
            panic!("a keeper draft");
        };
        assert_eq!(k.wakes[0].id, "w1");
        assert!(k.cwd.is_empty() && k.id.is_empty());
        assert_eq!(s.suggestions[2].confidence, "medium");
        let json = serde_json::to_value(&s.suggestions[3]).unwrap();
        assert_eq!(json["kind"], "clash-feature");
        assert_eq!(json["feature"]["title"], "A command palette");
        assert!(parse_suggestions("{\"suggestions\": [").is_err());
        assert!(parse_suggestions("{}").is_err());
        let many = format!(
            "{{\"suggestions\": [{}]}}",
            (0..15)
                .map(|i| format!(
                    r#"{{"key":"k{i}","kind":"clash-feature","feature":{{"title":"t"}}}}"#
                ))
                .collect::<Vec<_>>()
                .join(",")
        );
        let s = parse_suggestions(&many).unwrap();
        assert_eq!((s.suggestions.len(), s.dropped), (MAX_SUGGESTIONS, 3));
    }

    #[test]
    fn open_suggestions_union_runs_newest_first_minus_outcomes() {
        let s = parse_suggestions(GOOD).unwrap();
        let mut older = s.clone();
        older.suggestions[0].title = "older title".into();
        let runs = vec![("r2".to_string(), s), ("r1".to_string(), older)];
        let mut state = InsightsState::default();
        state.record(Outcome {
            id: "skill:lint".into(),
            outcome: OutcomeKind::Dismissed,
            reason: "  I lint in CI  ".into(),
            ..Outcome::default()
        });
        assert_eq!(state.outcomes[0].reason, "I lint in CI");
        let open = open_suggestions(&runs, &state.outcomes);
        assert_eq!(open.len(), 3);
        assert_eq!(open[0].suggestion.title, "Deps on Mondays");
        assert_eq!(open[0].run_id, "r2");
        assert!(open.iter().all(|o| o.identity != "skill:lint"));
        let json = serde_json::to_value(&open[0]).unwrap();
        assert_eq!(
            (json["runId"].as_str(), json["identity"].as_str()),
            (Some("r2"), Some("keeper:monday-deps"))
        );
    }

    #[test]
    fn run_ids_statuses_and_auto_runs() {
        let now = t("2026-12-04 09:30");
        assert_eq!(run_id(now, &[]), "20261204-0930");
        assert_eq!(run_id(now, &["20261204-0930".into()]), "20261204-0930-2");
        assert!(valid_run_id("20261204-0930") && valid_run_id("20261204-0930-2"));
        assert!(!valid_run_id("../x") && !valid_run_id("") && !valid_run_id("-20261204-0930"));
        assert_eq!(run_status(true, false, 0, 100_000), RunStatus::Finished);
        assert_eq!(run_status(false, true, 0, 100_000), RunStatus::Running);
        assert_eq!(run_status(false, false, 0, 10_000), RunStatus::Running);
        assert_eq!(run_status(false, false, 0, 30_000), RunStatus::Failed);
        let mut state = InsightsState::default();
        let day = 86_400_000;
        assert!(auto_run_due(&state, 7, 7 * day));
        assert!(!auto_run_due(&state, 0, 70 * day));
        state.push_run(RunRecord {
            id: "a".into(),
            started_at: 7 * day,
            ..RunRecord::default()
        });
        assert!(!auto_run_due(&state, 1, 9 * day), "one is running");
        state.runs[0].status = RunStatus::Finished;
        assert!(auto_run_due(&state, 1, 9 * day));
        assert!(!auto_run_due(&state, 7, 9 * day));
        assert_eq!(next_auto_run(&state, 7, 9 * day), Some(14 * day));
        assert_eq!(
            next_auto_run(&state, 1, 9 * day),
            Some(9 * day),
            "past due is now"
        );
        assert_eq!(next_auto_run(&state, 0, 9 * day), None);
        assert_eq!(last_failure(&state), None);
        state.runs[0].status = RunStatus::Failed;
        state.runs[0].note = "gone".into();
        assert_eq!(last_failure(&state), Some("gone"));
        state.push_run(RunRecord {
            id: "b".into(),
            ..RunRecord::default()
        });
        assert_eq!(
            last_failure(&state),
            Some("gone"),
            "a running run settles nothing"
        );
        state.runs[0].status = RunStatus::Finished;
        assert_eq!(last_failure(&state), None);
    }

    #[test]
    fn the_kickoff_runs_the_skill_on_claude_code() {
        let p = kickoff_prompt(AgentKind::Claude, "20261204-0930");
        assert!(p.starts_with(
            "/clash-insights\n[clash insights run]\nRun directory: runs/20261204-0930\n"
        ));
        let p = kickoff_prompt(AgentKind::Omp, "20261204-0930");
        assert!(p.starts_with(KICKOFF_MARK) && p.contains("clash-insights skill"));
        assert_eq!(session_name("20261204-0930-2"), "Insights · 2026-12-04");
        assert_eq!(session_name("../x"), "Insights");
    }

    /// The analyst runs with nobody watching: on every agent CLI it gets no
    /// shell and no question tool, never a loose mode, and Claude Code's
    /// writes stay under `runs/`.
    #[test]
    fn the_analyst_has_no_tool_that_asks() {
        let claude = analyst_flags(AgentKind::Claude, "");
        assert_eq!(&claude[..2], ["--permission-mode", "dontAsk"]);
        let allowed = &claude[claude.iter().position(|f| f == "--allowedTools").unwrap() + 1];
        assert!(
            allowed.contains("Edit(./runs/**)") && !allowed.contains("Bash"),
            "{allowed}"
        );
        let denied = &claude[claude
            .iter()
            .position(|f| f == "--disallowedTools")
            .unwrap()
            + 1];
        assert!(
            denied.contains("AskUserQuestion") && denied.contains("Bash"),
            "{denied}"
        );

        let omp = analyst_flags(AgentKind::Omp, "");
        let tools = omp.iter().find_map(|f| f.strip_prefix("--tools=")).unwrap();
        for never in ["bash", "ask", "eval", "task"] {
            assert!(!tools.split(',').any(|t| t == never), "{tools}");
        }
        let hermes = analyst_flags(AgentKind::Hermes, "");
        assert_eq!(hermes, ["-t", "file,skills,todo"]);

        for agent in [AgentKind::Claude, AgentKind::Omp, AgentKind::Hermes] {
            let flags = analyst_flags(agent, "").join(" ");
            assert!(
                !flags.contains("yolo") && !flags.contains("bypassPermissions"),
                "{flags}"
            );
            assert!(!flags.contains("--model"), "no model set: {flags}");
        }
        assert!(analyst_flags(AgentKind::Claude, "claude-haiku-5-5")
            .ends_with(&["--model".to_string(), "claude-haiku-5-5".to_string()]));
        assert!(
            analyst_flags(AgentKind::Hermes, "openrouter:anthropic/x").ends_with(&[
                "--provider".into(),
                "openrouter".into(),
                "--model".into(),
                "anthropic/x".into()
            ])
        );
    }

    #[test]
    fn exclusion_is_by_path_component() {
        let list = exclude_list(" ~/private , /tmp/x,", "/Users/ada");
        assert_eq!(list, ["/Users/ada/private", "/tmp/x"]);
        assert!(excluded("/Users/ada/private/a", &list));
        assert!(excluded("/tmp/x", &list));
        assert!(!excluded("/tmp/xy", &list));
    }

    #[test]
    fn the_summary_names_the_top_clusters() {
        let d = Digest {
            repeated: vec![Cluster {
                label: "rebase branch main push".into(),
                count: 4,
                days: 3,
                ..Cluster::default()
            }],
            ..Digest::default()
        };
        assert!(summary_text(&d).contains("4×  3d  rebase branch main push"));
    }
}
