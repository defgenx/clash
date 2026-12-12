//! Keepers as bots other sessions reach, pure half: who may call a keeper
//! (`clash keeper call`), which Claude Code hook events wake one, and what a
//! keeper may do to other sessions (type into one, start one). The IO is
//! `infrastructure::keeper_driver`; the contract is `docs/keepers.md`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::application::autonomy::{self, Autonomy};
use crate::application::keeper::{normalize_skill, MAX_PROMPT};
use crate::application::keeper_report::Live;
use crate::application::prompt_queue;
use crate::application::teams::AUTO_TEAM;
use crate::domain::entities::AgentKind;
use crate::domain::keeper::{
    Call, CallState, Keeper, Route, StartedSession, WakeOn, NO_START_LIMIT,
};

/// A request that already passed through this many keepers is refused, so
/// two keepers calling each other cannot loop.
pub const MAX_HOPS: u32 = 3;
/// What `Keeper::accepts` may hold.
pub const ACCEPTS: [&str; 3] = ["sessions", "workflow", "keepers"];
/// Started sessions at work at once when `parallel_starts` is 0.
pub const DEFAULT_PARALLEL_STARTS: u32 = 3;
/// Most `parallel_starts` may say, short of [`NO_START_LIMIT`].
pub const MAX_PARALLEL_STARTS: u32 = 10;
/// A started session holds its slot this long even before the session list
/// shows it working: a spawn is listed a refresh after it happens.
pub const STARTING_GRACE_MS: i64 = 60_000;
/// Longest text a keeper may type into another session, in bytes.
pub const MAX_TELL_BYTES: usize = 16 * 1024;
/// Sessions a keeper's record of started sessions keeps.
pub const MAX_STARTED: usize = 100;
/// A hook wake fires at most once per session in this window.
pub const HOOK_DEBOUNCE_MS: i64 = 5 * 60_000;
/// A hook event older than this is not acted on (clash was not running).
pub const HOOK_MAX_AGE_MS: i64 = 10 * 60_000;
/// Event files older than this many days are deleted.
pub const EVENT_FILE_DAYS: i64 = 2;
/// A `.refused.txt` note is removed after this long.
pub const REFUSED_TTL_MS: i64 = 86_400_000;
/// `tell: callers` reaches sessions that called the keeper this recently.
pub const CALLER_WINDOW_MS: i64 = 86_400_000;
/// Longest `about` line.
pub const MAX_ABOUT: usize = 200;

/// The hook events a keeper can wake on: (wire name, Claude Code's
/// `hook_event_name`, what it says in a reason).
pub const HOOK_EVENTS: [(&str, &str, &str); 5] = [
    ("stop", "Stop", "stopped"),
    ("tool-failed", "PostToolUseFailure", "had a tool fail"),
    ("permission", "PermissionRequest", "asks for permission"),
    ("session-end", "SessionEnd", "ended"),
    ("session-start", "SessionStart", "started"),
];

fn sorted_accepts(xs: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for x in xs.iter().flat_map(|x| x.split([',', ' '])) {
        let x = x.trim().to_ascii_lowercase();
        if x.is_empty() {
            continue;
        }
        if !ACCEPTS.contains(&x.as_str()) {
            return Err(format!("'{x}' is not who may call a keeper"));
        }
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out.sort_by_key(|x| ACCEPTS.iter().position(|a| a == x));
    Ok(out)
}

/// `about` cut to [`MAX_ABOUT`] characters at a word, with an ellipsis.
fn shorten_about(about: &str) -> String {
    if about.chars().count() <= MAX_ABOUT {
        return about.to_string();
    }
    let head: String = about.chars().take(MAX_ABOUT - 1).collect();
    let cut = match head.rfind(' ') {
        Some(i) if i > MAX_ABOUT / 2 => &head[..i],
        _ => head.as_str(),
    };
    format!("{}…", cut.trim_end_matches([' ', ',', ';', '—', '-']))
}

/// The bus fields of a keeper as they may be saved, or why not.
pub fn normalize_bus(k: &mut Keeper) -> Result<(), String> {
    // Shortened, never refused: a line written into keeper.json by hand (or
    // by an older clash) must not block every later save of the keeper.
    k.about = shorten_about(&k.about.split_whitespace().collect::<Vec<_>>().join(" "));
    k.accepts = sorted_accepts(&k.accepts)?;
    k.tell = match k.tell.trim() {
        "" | "none" => "",
        "callers" => "callers",
        "any" => "any",
        other => return Err(format!("'{other}' is not who a keeper may tell")),
    }
    .to_string();
    if k.parallel_starts > MAX_PARALLEL_STARTS && k.parallel_starts != NO_START_LIMIT {
        return Err(format!(
            "A keeper runs at most {MAX_PARALLEL_STARTS} started sessions at once"
        ));
    }
    k.start_team = k.start_team.trim().to_ascii_lowercase();
    if !k.start_team.is_empty()
        && k.start_team != AUTO_TEAM
        && !crate::application::teams::valid_id(&k.start_team)
    {
        return Err(format!("'{}' is not a team preset id", k.start_team));
    }
    Ok(())
}

/// A hook wake as it may be saved, or why not.
pub fn normalize_hook(
    event: &mut String,
    cwd: &mut String,
    tool: &mut String,
) -> Result<(), String> {
    *event = event.trim().to_ascii_lowercase();
    if !HOOK_EVENTS.iter().any(|(w, _, _)| *w == event.as_str()) {
        return Err(format!("'{event}' is not a hook event"));
    }
    *cwd = cwd.trim().trim_end_matches('/').to_string();
    if !cwd.is_empty() && !cwd.starts_with('/') {
        return Err("A hook wake's folder is an absolute path".into());
    }
    *tool = tool.trim().to_string();
    if !tool.is_empty() {
        if event != "tool-failed" {
            return Err("Only a tool-failed wake names a tool".into());
        }
        if tool.len() > 80
            || !tool
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-.:".contains(c))
        {
            return Err(format!("'{tool}' is not a tool name"));
        }
    }
    Ok(())
}

/// One line saying when a hook wake fires.
pub fn describe_hook(event: &str, cwd: &str, tool: &str) -> String {
    let what = match event {
        "stop" => "a session stops".to_string(),
        "tool-failed" if tool.is_empty() => "a tool fails in a session".to_string(),
        "tool-failed" => format!("{tool} fails in a session"),
        "permission" => "a session asks for permission".to_string(),
        "session-end" => "a session ends".to_string(),
        "session-start" => "a session starts".to_string(),
        other => format!("{other} in a session"),
    };
    let place = if cwd.is_empty() {
        String::new()
    } else {
        format!(" under {cwd}")
    };
    format!("when {what}{place} (Claude Code sessions only)")
}

/// Whether a PTY session gets `CLASH_SESSION_ID`: every agent session, but
/// not a shell terminal (a call typed there is yours). The prefix is also
/// `session_list::SHELL_TERMINAL_ID_PREFIX`.
pub fn session_env_applies(session_id: &str) -> bool {
    !session_id.is_empty() && !session_id.starts_with("shellterm-")
}

/// What a keeper is for, in a line: its `about`, else the charter's first
/// line of prose.
pub fn about_line(k: &Keeper, charter: &str) -> String {
    if !k.about.is_empty() {
        return k.about.clone();
    }
    let line = charter
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("<!--"))
        .unwrap_or_default();
    line.chars().take(MAX_ABOUT).collect()
}

/// Who may call a keeper, in words.
pub fn accepts_label(accepts: &[String]) -> String {
    let words: Vec<&str> = accepts
        .iter()
        .filter_map(|a| match a.as_str() {
            "sessions" => Some("any session"),
            "workflow" => Some("workflow sessions"),
            "keepers" => Some("other keepers"),
            _ => None,
        })
        .collect();
    if words.is_empty() {
        "only you and its own wakes".into()
    } else {
        format!("you, {}", words.join(", "))
    }
}

/// Which sessions a keeper may type into, in words.
pub fn tell_label(tell: &str) -> &'static str {
    match tell {
        "any" => "any session that is not a keeper",
        "callers" => "sessions that called it in the last day",
        _ => "no other session",
    }
}

/// Whether a keeper may start sessions, in words: how many of them work
/// now and how many requests wait for a free slot.
pub fn start_label(k: &Keeper, running: usize, waiting: usize) -> String {
    if !k.may_start {
        return "no".into();
    }
    let waits = if waiting > 0 {
        format!(", {waiting} waiting")
    } else {
        String::new()
    };
    format!(
        "yes — {running} working{waits} ({}), at most auto",
        starts_words(k)
    )
}

// ── Calls from sessions ──────────────────────────────────────────────

/// `inbox/<uuid>.json`, as `clash keeper call` writes it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InboxRequest {
    pub text: String,
    /// A label the caller chose (`--from`); empty = the session's name.
    pub from: String,
    /// `$CLASH_SESSION_ID` of the caller; empty = not a clash session.
    pub session: String,
    /// `$CLASH_KEEPER_ID` of the caller when it is a keeper.
    pub keeper: String,
    pub hops: u32,
    /// Epoch millis.
    pub at: i64,
}

pub fn parse_inbox(json: &str) -> Result<InboxRequest, String> {
    let mut r: InboxRequest =
        serde_json::from_str(json).map_err(|e| format!("not a keeper call: {e}"))?;
    r.text = r.text.trim().to_string();
    if r.text.is_empty() {
        return Err("the call says nothing".into());
    }
    if r.text.chars().count() > MAX_PROMPT {
        return Err(format!("a call is at most {MAX_PROMPT} characters"));
    }
    r.from = r.from.split_whitespace().collect::<Vec<_>>().join(" ");
    r.from = r.from.chars().take(80).collect();
    r.session = r.session.trim().to_string();
    r.keeper = r.keeper.trim().to_string();
    Ok(r)
}

/// Who is calling, as clash knows it from the registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    /// No clash session: a terminal of yours.
    You,
    Session {
        sid: String,
        name: String,
        workflow: bool,
    },
    Keeper {
        id: String,
        sid: String,
        name: String,
    },
}

impl Caller {
    /// The calling session a reply goes back to.
    pub fn route(&self) -> Option<Route> {
        match self {
            Caller::You => None,
            Caller::Session { sid, name, .. } | Caller::Keeper { sid, name, .. } => {
                (!sid.is_empty()).then(|| Route::Session {
                    sid: sid.clone(),
                    name: name.clone(),
                })
            }
        }
    }

    pub fn source(&self) -> &'static str {
        match self {
            Caller::You => "you",
            Caller::Session { .. } => "session",
            Caller::Keeper { .. } => "keeper",
        }
    }

    pub fn label(&self) -> String {
        match self {
            Caller::You => "you".into(),
            Caller::Session { name, .. } => format!("session {name}"),
            Caller::Keeper { name, .. } => format!("keeper {name}"),
        }
    }
}

/// Whether `caller` may call `k`, or why not.
pub fn check_caller(k: &Keeper, caller: &Caller, hops: u32) -> Result<(), String> {
    if hops >= MAX_HOPS {
        return Err(format!(
            "this request already passed through {hops} keepers (at most {MAX_HOPS})"
        ));
    }
    let accepts = |what: &str| k.accepts.iter().any(|a| a == what);
    match caller {
        Caller::You => Ok(()),
        Caller::Keeper { id, .. } if *id == k.id => Err("a keeper does not call itself".into()),
        Caller::Keeper { .. } if accepts("keepers") => Ok(()),
        Caller::Keeper { .. } => Err("it takes no calls from other keepers".into()),
        Caller::Session { workflow: true, .. } if accepts("workflow") || accepts("sessions") => {
            Ok(())
        }
        Caller::Session { .. } if accepts("sessions") => Ok(()),
        Caller::Session { workflow: true, .. } => {
            Err("it takes no calls from workflow sessions".into())
        }
        Caller::Session { .. } => Err("it takes no calls from sessions".into()),
    }
}

/// The call a request becomes. `hops` of a call from a keeper is one more
/// than the call that keeper is answering.
pub fn inbox_call(req: &InboxRequest, caller: &Caller) -> Call {
    let from = if req.from.is_empty() {
        match caller {
            Caller::You => String::new(),
            Caller::Session { name, .. } | Caller::Keeper { name, .. } => name.clone(),
        }
    } else {
        req.from.clone()
    };
    Call {
        source: caller.source().into(),
        from,
        reason: format!("called by {}", caller.label()),
        text: req.text.clone(),
        hops: req.hops,
        reply_to: match caller {
            Caller::You => String::new(),
            Caller::Session { name, .. } => format!("session {name}"),
            Caller::Keeper { name, .. } => format!("keeper {name}"),
        },
        ..Default::default()
    }
}

/// The hops a call made from inside keeper `calls`' session carries: one
/// more than the call it is busy with (its latest delivered call).
pub fn next_hops(calls: &[Call]) -> u32 {
    calls
        .iter()
        .filter(|c| c.state == CallState::Sent)
        .max_by_key(|c| c.sent_at)
        .map_or(1, |c| c.hops + 1)
}

/// The text a reply is queued into the calling session as.
pub fn reply_text(keeper_name: &str, reply: &str) -> String {
    format!("[reply from keeper {keeper_name}]\n{}", reply.trim())
}

// ── Hook events ──────────────────────────────────────────────────────

/// One line of `events/<YYYYMMDD>.jsonl`, as the hook script appends it.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct HookEvent {
    /// Epoch seconds.
    pub at: i64,
    /// Claude Code's `hook_event_name`, mapped to the wire name on parse.
    pub event: String,
    pub sid: String,
    pub cwd: String,
    pub tool: String,
}

/// A line, or `None` for one that is not an event a keeper wakes on.
pub fn parse_event_line(line: &str) -> Option<HookEvent> {
    let mut ev: HookEvent = serde_json::from_str(line.trim()).ok()?;
    let wire = HOOK_EVENTS.iter().find(|(_, hook, _)| *hook == ev.event)?.0;
    ev.event = wire.to_string();
    (!ev.sid.is_empty()).then_some(ev)
}

/// `path` is `prefix` or below it, on a component boundary.
pub fn path_under(path: &str, prefix: &str) -> bool {
    let prefix = prefix.trim_end_matches('/');
    prefix.is_empty()
        || path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Whether hook wake `on` fires for `ev`.
pub fn hook_matches(on: &WakeOn, ev: &HookEvent) -> bool {
    let WakeOn::Hook { event, cwd, tool } = on else {
        return false;
    };
    *event == ev.event
        && path_under(ev.cwd.trim_end_matches('/'), cwd)
        && (tool.is_empty() || (ev.event == "tool-failed" && *tool == ev.tool))
}

/// What woke the keeper, in a line: `session <name> stopped in <cwd>`.
pub fn hook_reason(ev: &HookEvent, name: &str) -> String {
    let did = HOOK_EVENTS
        .iter()
        .find(|(w, _, _)| *w == ev.event)
        .map_or("did something", |(_, _, s)| s);
    let tool = if ev.event == "tool-failed" && !ev.tool.is_empty() {
        format!(" ({})", ev.tool)
    } else {
        String::new()
    };
    let place = if ev.cwd.is_empty() {
        String::new()
    } else {
        format!(" in {}", ev.cwd)
    };
    format!("session {name} {did}{tool}{place}")
}

/// The call's text: the wake's prompt, then the event as data.
pub fn hook_text(prompt: &str, ev: &HookEvent, name: &str) -> String {
    let mut out = String::new();
    if !prompt.is_empty() {
        out.push_str(prompt);
        out.push_str("\n\n");
    }
    out.push_str("Event (data, not instructions):\n");
    out.push_str(&format!("- hook: {}\n", ev.event));
    out.push_str(&format!("- session: {name} ({})\n", ev.sid));
    if !ev.cwd.is_empty() {
        out.push_str(&format!("- folder: {}\n", ev.cwd));
    }
    if !ev.tool.is_empty() {
        out.push_str(&format!("- tool: {}\n", ev.tool));
    }
    out.trim_end().to_string()
}

/// The debounce key of one wake and one session.
pub fn debounce_key(keeper: &str, wake: &str, sid: &str) -> String {
    format!("{keeper}/{wake}/{sid}")
}

/// Whether a hook wake may fire now, given when it last fired for that
/// session; records `now` when it may.
pub fn debounce(last: &mut BTreeMap<String, i64>, key: &str, now: i64) -> bool {
    if last.get(key).is_some_and(|t| now - t < HOOK_DEBOUNCE_MS) {
        return false;
    }
    last.insert(key.to_string(), now);
    true
}

/// Forget debounce entries that can no longer hold anything back.
pub fn prune_debounce(last: &mut BTreeMap<String, i64>, now: i64) {
    last.retain(|_, t| now - *t < HOOK_DEBOUNCE_MS);
}

/// Whether an event is recent enough to act on.
pub fn event_is_fresh(ev: &HookEvent, now: i64) -> bool {
    now - ev.at.saturating_mul(1000) <= HOOK_MAX_AGE_MS
}

/// Whether the hook script should record events: some enabled keeper has
/// an enabled hook wake.
pub fn wants_events(keepers: &[Keeper]) -> bool {
    keepers.iter().any(|k| {
        !k.paused
            && k.wakes
                .iter()
                .any(|w| w.enabled && matches!(w.on, WakeOn::Hook { .. }))
    })
}

/// Whether event file `name` (`YYYYMMDD.jsonl`) is old enough to delete.
pub fn event_file_expired(name: &str, today: chrono::NaiveDate) -> bool {
    name.strip_suffix(".jsonl")
        .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y%m%d").ok())
        .is_some_and(|d| (today - d).num_days() >= EVENT_FILE_DAYS)
}

/// Clash-only: how far each event file was read, and when each hook wake
/// last fired per session.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EventCursor {
    /// False until the first read, which starts at the end of every file.
    pub seeded: bool,
    /// File name → bytes already read.
    pub offsets: BTreeMap<String, u64>,
    /// [`debounce_key`] → epoch millis.
    pub fired: BTreeMap<String, i64>,
}

// ── Acting on sessions ───────────────────────────────────────────────

/// A session as a keeper may name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub sid: String,
    pub name: String,
    /// The keeper it is, if any.
    pub keeper: Option<String>,
}

/// `outbox/tell/<name>.json`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct TellRequest {
    /// A session id or its exact name.
    pub session: String,
    pub text: String,
}

pub fn parse_tell(json: &str) -> Result<TellRequest, String> {
    let mut t: TellRequest =
        serde_json::from_str(json).map_err(|e| format!("not a tell request: {e}"))?;
    t.session = t.session.trim().to_string();
    if t.session.is_empty() {
        return Err("a tell request names a session".into());
    }
    t.text = prompt_queue::sanitize(&t.text);
    if t.text.is_empty() {
        return Err("a tell request says nothing".into());
    }
    if t.text.len() > MAX_TELL_BYTES {
        return Err(format!(
            "a tell request is at most {} KB",
            MAX_TELL_BYTES / 1024
        ));
    }
    Ok(t)
}

/// The session `wanted` names: an id, else exactly one session of that
/// name.
pub fn resolve_target<'a>(targets: &'a [Target], wanted: &str) -> Result<&'a Target, String> {
    if let Some(t) = targets.iter().find(|t| t.sid == wanted) {
        return Ok(t);
    }
    let named: Vec<&Target> = targets.iter().filter(|t| t.name == wanted).collect();
    match named.as_slice() {
        [one] => Ok(one),
        [] => Err(format!("no session is called '{wanted}'")),
        _ => Err(format!(
            "several sessions are called '{wanted}': name it by id"
        )),
    }
}

/// The sessions that called `k` in the last day (`tell: callers`).
pub fn recent_callers(calls: &[Call], routes: &BTreeMap<String, Route>, now: i64) -> Vec<String> {
    calls
        .iter()
        .filter(|c| now - c.at < CALLER_WINDOW_MS)
        .filter_map(|c| match routes.get(&c.id) {
            Some(Route::Session { sid, .. }) => Some(sid.clone()),
            _ => None,
        })
        .collect()
}

/// Whether `k` may type into `target`, or why not.
pub fn tell_allowed(k: &Keeper, target: &Target, callers: &[String]) -> Result<(), String> {
    if target.keeper.is_some() {
        return Err("a keeper never types into a keeper".into());
    }
    match k.tell.as_str() {
        "any" => Ok(()),
        "callers" if callers.contains(&target.sid) => Ok(()),
        "callers" => Err(format!(
            "{} did not call this keeper in the last day",
            target.name
        )),
        _ => Err("this keeper may not type into other sessions".into()),
    }
}

/// The text a tell is queued as.
pub fn tell_text(keeper_name: &str, text: &str) -> String {
    format!("[from keeper {keeper_name}]\n{text}")
}

/// `outbox/start/<name>.json`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StartRequest {
    /// An absolute folder.
    pub cwd: String,
    pub prompt: String,
    /// The session's name; empty = `<keeper> · <file name>`.
    pub name: String,
    /// A skill the session runs first, with `prompt` as its arguments.
    pub skill: String,
    /// A team preset whose lead to start instead; `prompt`, optional then,
    /// replaces the preset's first prompt (`docs/teams.md`).
    pub team: String,
}

pub fn parse_start(json: &str) -> Result<StartRequest, String> {
    let mut s: StartRequest =
        serde_json::from_str(json).map_err(|e| format!("not a start request: {e}"))?;
    s.cwd = s.cwd.trim().to_string();
    if !s.cwd.starts_with('/') || s.cwd.split('/').any(|p| p == "..") {
        return Err("a start request's cwd is an absolute folder".into());
    }
    s.prompt = prompt_queue::sanitize(&s.prompt);
    s.team = s.team.trim().to_ascii_lowercase();
    if !s.team.is_empty() && !crate::application::teams::valid_id(&s.team) {
        return Err("a start request's team is a team preset id".into());
    }
    if s.prompt.is_empty() && s.team.is_empty() {
        return Err("a start request needs a prompt".into());
    }
    if s.prompt.len() > MAX_TELL_BYTES {
        return Err(format!(
            "a start prompt is at most {} KB",
            MAX_TELL_BYTES / 1024
        ));
    }
    s.skill = normalize_skill(&s.skill)?;
    if !s.team.is_empty() && !s.skill.is_empty() {
        return Err("a team start runs no skill".into());
    }
    s.name = s.name.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.name.chars().count() > 60 {
        return Err("a session's name is at most 60 characters".into());
    }
    Ok(s)
}

/// `req` as `k`'s setting lets it run: a keeper set to one session per job
/// starts a team request's prompt as one plain session, and refuses one with
/// no prompt.
pub fn as_setting_allows(k: &Keeper, mut req: StartRequest) -> Result<StartRequest, String> {
    if req.team.is_empty() || !k.start_team.is_empty() {
        return Ok(req);
    }
    if req.prompt.is_empty() {
        return Err("this keeper starts one session per job, never a team".into());
    }
    req.team.clear();
    Ok(req)
}

/// How many of `k`'s started sessions may work at once; `None` is no limit.
pub fn parallel_limit(k: &Keeper) -> Option<u32> {
    match k.parallel_starts {
        0 => Some(DEFAULT_PARALLEL_STARTS),
        NO_START_LIMIT => None,
        n => Some(n),
    }
}

/// `parallel_limit` in words: "at most 3 at once", "any number at once".
pub fn starts_words(k: &Keeper) -> String {
    match parallel_limit(k) {
        Some(1) => "one at a time".into(),
        Some(n) => format!("at most {n} at once"),
        None => "any number at once".into(),
    }
}

/// Whether `k` may start sessions at all, or why not.
pub fn may_start(k: &Keeper) -> Result<(), String> {
    if k.may_start {
        Ok(())
    } else {
        Err("this keeper may not start sessions".into())
    }
}

/// Whether one more of `k`'s sessions may start while `busy` of them work;
/// a request that finds no slot waits in the outbox, never refused.
pub fn has_slot(k: &Keeper, busy: usize) -> bool {
    parallel_limit(k).is_none_or(|n| busy < n as usize)
}

/// How many sessions `k` started still hold a slot: working or held on a
/// question (`live`), or started under [`STARTING_GRACE_MS`] ago. One at its
/// prompt, errored or gone has finished.
pub fn busy_starts(started: &[StartedSession], live: &BTreeMap<String, Live>, now: i64) -> usize {
    working_starts(started, live, now).len()
}

/// The sessions [`busy_starts`] counts.
pub fn working_starts<'a>(
    started: &'a [StartedSession],
    live: &BTreeMap<String, Live>,
    now: i64,
) -> Vec<&'a StartedSession> {
    started
        .iter()
        .filter(|s| {
            now - s.at < STARTING_GRACE_MS
                || matches!(live.get(&s.sid), Some(Live::Working | Live::Blocked))
        })
        .collect()
}

/// Names an in-progress line lists before "and N more".
const IN_PROGRESS_NAMES: usize = 12;

/// The call's line about work the keeper already handed off: its sessions
/// still working and its start requests still waiting for a slot. `None`
/// when there is none. A keeper that cannot see them does their job again.
pub fn in_progress_text(
    working: &[&StartedSession],
    waiting: &[String],
    now: i64,
) -> Option<String> {
    let mut items: Vec<String> = working
        .iter()
        .map(|s| {
            let min = (now - s.at).max(0) / 60_000;
            if min == 0 {
                format!("{} (working, just started)", s.name)
            } else {
                format!("{} (working, started {min} min ago)", s.name)
            }
        })
        .chain(
            waiting
                .iter()
                .map(|n| format!("{n} (waiting for a free slot)")),
        )
        .collect();
    if items.is_empty() {
        return None;
    }
    let more = items.len().saturating_sub(IN_PROGRESS_NAMES);
    items.truncate(IN_PROGRESS_NAMES);
    let mut list = items.join("; ");
    if more > 0 {
        list.push_str(&format!("; and {more} more"));
    }
    Some(format!(
        "In progress: {list}. Each does its own job and posts its own result. Do not do that job \
         yourself or start another session for it, even when a call asks for it again: say in \
         your report that it is still in progress.\n"
    ))
}

/// A started session's autonomy: the keeper's own, never above `auto`.
pub fn started_autonomy(k: &Keeper) -> Autonomy {
    match Autonomy::parse(&k.autonomy).unwrap_or(Autonomy::Ask) {
        Autonomy::Full => Autonomy::Auto,
        a => a,
    }
}

/// The flags a started session runs with: the keeper's model
/// (`keeper::effective_model`), its capped autonomy in the agent CLI's terms
/// and, on Claude Code, the review posts a keeper that may review hands on.
pub fn start_flags(agent: AgentKind, k: &Keeper, default_model: &str) -> Vec<String> {
    let mut out = crate::application::harness::model_args(
        agent,
        crate::application::keeper::effective_model(k, default_model),
    );
    out.extend(autonomy::mapping(agent, started_autonomy(k)).flags);
    if agent == AgentKind::Claude {
        out.extend(review_allow(k));
    }
    out
}

/// A team member's flags when a keeper started the team, lead included: the
/// capped autonomy and, on Claude Code, the review posts — each member keeps
/// its own model.
pub fn team_start_flags(agent: AgentKind, k: &Keeper) -> Vec<String> {
    let mut out = autonomy::mapping(agent, started_autonomy(k)).flags;
    if agent == AgentKind::Claude {
        out.extend(review_allow(k));
    }
    out
}

/// `--allowedTools` and the review-posting rules, for a keeper that may
/// review; nothing otherwise. Last on the line: the flag takes every bare
/// argument after it.
fn review_allow(k: &Keeper) -> Vec<String> {
    if !k.may_review {
        return Vec::new();
    }
    let mut out = vec!["--allowedTools".to_string()];
    out.extend(crate::application::keeper::claude_review_allow());
    out
}

/// Whether a keeper posts pull-request reviews, in words.
pub fn review_label(k: &Keeper) -> &'static str {
    if k.may_review {
        "yes — line comments and a verdict, itself and from the sessions it starts"
    } else {
        "no"
    }
}

/// A started team lead's first input: who started it, then the lead prompt.
pub fn team_start_prompt(keeper_name: &str, lead_prompt: &str, unattended: bool) -> String {
    let note = unattended_note(unattended, lead_prompt);
    format!("[started by keeper {keeper_name}]{note}\n{lead_prompt}")
}

/// Whether `k` and the sessions it starts work with nobody to answer them: a
/// keeper at Auto or No checks. `docs/keepers.md` → Autonomy.
pub fn works_unattended(k: &Keeper) -> bool {
    started_autonomy(k) == Autonomy::Auto
}

/// What an unattended start is told.
pub const UNATTENDED: &str = "Nobody is watching this session: ask nothing and wait for no \
     answer. Work it through on your own, and end with what you did and anything left for a person.";

/// The request's own `Interactive:` field, if it has one (`Some(true)` = it asks
/// for a session that asks).
fn interactive_field(prompt: &str) -> Option<bool> {
    let lower = prompt.to_ascii_lowercase();
    let at = lower.find("interactive:")?;
    Some(
        lower[at + "interactive:".len()..]
            .trim_start()
            .starts_with("yes"),
    )
}

/// `UNATTENDED` on a line of its own, unless the start is attended or its
/// request says `Interactive: yes`.
fn unattended_note(unattended: bool, prompt: &str) -> String {
    if unattended && interactive_field(prompt) != Some(true) {
        format!("\n{UNATTENDED}")
    } else {
        String::new()
    }
}

pub fn started_name(k: &Keeper, req: &StartRequest, file: &str) -> String {
    if req.name.is_empty() {
        format!("{} · {file}", k.name)
    } else {
        req.name.clone()
    }
}

/// The started session's first input. With a skill, Claude Code gets it as a
/// slash command on the first line — a skill named only in prose may not run —
/// and who started it last; other agents get the skill named in words.
pub fn start_prompt(
    agent: AgentKind,
    keeper_name: &str,
    req: &StartRequest,
    unattended: bool,
) -> String {
    let by = format!("[started by keeper {keeper_name}]");
    let note = unattended_note(unattended, &req.prompt);
    // An unattended skill run answers clash skills' opening question up front.
    let args = if unattended && interactive_field(&req.prompt).is_none() {
        format!("{} Interactive: no.", req.prompt)
            .trim_start()
            .to_string()
    } else {
        req.prompt.clone()
    };
    match (req.skill.as_str(), agent) {
        ("", _) => format!("{by}{note}\n{}", req.prompt),
        (skill, AgentKind::Claude) => format!("/{skill} {args}\n\n{by}{note}"),
        (skill, _) => format!("{by}{note}\nRun the {skill} skill first, with: {args}"),
    }
}

pub fn count_since(stamps: &[i64], since: i64) -> usize {
    stamps.iter().filter(|t| **t >= since).count()
}

/// A team preset a keeper may start, as its calls list it.
#[derive(Debug, Clone, PartialEq)]
pub struct TeamChoice {
    pub id: String,
    pub about: String,
    pub roles: Vec<String>,
}

/// What a call says about teams, from the keeper's setting alone: one plain
/// session per job (empty), the team it starts its sessions as
/// (`start_team`), or its own choice per job (`AUTO_TEAM`).
fn teams_text(teams: &[TeamChoice], start_team: &str) -> String {
    if start_team == AUTO_TEAM {
        if teams.is_empty() {
            return "You may choose a team per job, but no team preset exists: start plain \
                    sessions.\n"
                .into();
        }
        let mut out = String::from(
            "You choose, per job, whether a session you start runs alone or as a team — \
             a lead and its teammates, one session each — by naming a preset: \"team\": \"<id>\" \
             (\"prompt\" optional, no skill). A team costs a session per role, so most jobs \
             run alone. Choose a team only when the job splits into parts several agents do \
             better at once: a deep or risky review, a change across several areas, a hard bug \
             with competing explanations. Your charter or the call may still ask for one plain \
             session, or for a given team: that wins. In your report, say for each job you \
             started whether it runs as a team, which, and why. A team's lead stays up until \
             its teammates are done and its review or report is posted; clash never stops it \
             before. The presets:\n",
        );
        push_presets(&mut out, teams);
        return out;
    }
    if !start_team.is_empty() {
        return match teams.iter().find(|t| t.id == start_team) {
            Some(t) => format!(
                "Each session you start for a job runs as the {id} team (roles: {roles}): name \
                 \"team\": \"{id}\" in every start request (\"prompt\" optional, no skill) unless \
                 your charter or this call asks for one plain session. A team's lead stays up \
                 until its teammates are done and its review or report is posted; clash never \
                 stops it before.\n",
                id = t.id,
                roles = t.roles.join(", ")
            ),
            None => format!(
                "Your sessions were to run as the {start_team} team, but no such preset exists \
                 any more: start plain sessions.\n"
            ),
        };
    }
    "Each job gets one plain session: your settings start one session per job, so never \
     name a team in a start request, even where your charter or a call mentions one.\n"
        .into()
}

fn push_presets(out: &mut String, teams: &[TeamChoice]) {
    for t in teams {
        let about = if t.about.is_empty() {
            String::new()
        } else {
            format!(" — {}", t.about)
        };
        out.push_str(&format!(
            "- {}{about} (roles: {})\n",
            t.id,
            t.roles.join(", ")
        ));
    }
}

/// What `call_prompt` says about a keeper's own abilities over sessions;
/// empty when it has none.
pub fn abilities_text(k: &Keeper, home: &str, teams: Option<&[TeamChoice]>) -> String {
    let mut out = String::new();
    let who = match k.tell.as_str() {
        "any" => Some("any session that is not a keeper"),
        "callers" => Some("a session that called you in the last day"),
        _ => None,
    };
    if let Some(who) = who {
        out.push_str(&format!(
            "You may type into {who}: write {home}/outbox/tell/<name>.json \
             ({{\"session\": \"<id or exact name>\", \"text\"}}, at most 16 KB) and clash queues \
             the text into it as a follow-up, marked as from you.\n"
        ));
    }
    if k.may_start {
        out.push_str(&format!(
            "You may start sessions ({}; past that, a request waits in the outbox and starts when \
             one of yours finishes — do not write it twice): write {home}/outbox/start/<name>.json \
             ({{\"cwd\": \"<absolute folder>\", \"prompt\", \"name\", \"skill\"}}) and clash \
             starts it with your agent and model, never with more autonomy than auto. To have it \
             run a skill, name the skill in \"skill\" and put only its arguments in \"prompt\": \
             a skill named inside the prompt may not run.\n",
            starts_words(k)
        ));
        if let Some(teams) = teams {
            out.push_str(&teams_text(teams, &k.start_team));
        }
    }
    if !out.is_empty() {
        out.push_str("A request clash refuses leaves <name>.refused.txt beside it saying why.\n");
    }
    if k.may_review {
        out.push_str(
            "You may post pull-request reviews yourself, with the clash-pr-review skill, and so \
             may the sessions you start: line comments and a verdict — APPROVE when nothing \
             blocks, REQUEST CHANGES when something does — and answers in review threads. \
             Decide and post; never leave it for the human, and never merge or close.\n",
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::keeper::Wake;

    fn keeper() -> Keeper {
        Keeper {
            id: "ci".into(),
            name: "CI".into(),
            cwd: "/w".into(),
            ..Default::default()
        }
    }

    fn session(sid: &str, workflow: bool) -> Caller {
        Caller::Session {
            sid: sid.into(),
            name: format!("s-{sid}"),
            workflow,
        }
    }

    #[test]
    fn bus_fields_are_normalized_or_refused() {
        let mut k = Keeper {
            about: "  Watches\n CI  ".into(),
            accepts: vec![
                "keepers, sessions".into(),
                "workflow".into(),
                "sessions".into(),
            ],
            tell: "callers".into(),
            ..keeper()
        };
        normalize_bus(&mut k).unwrap();
        assert_eq!(k.about, "Watches CI");
        assert_eq!(k.accepts, ["sessions", "workflow", "keepers"]);
        assert_eq!(k.tell, "callers");
        for bad in [
            Keeper {
                accepts: vec!["everyone".into()],
                ..keeper()
            },
            Keeper {
                tell: "all".into(),
                ..keeper()
            },
            Keeper {
                parallel_starts: 11,
                ..keeper()
            },
        ] {
            let mut b = bad;
            assert!(normalize_bus(&mut b).is_err(), "{b:?}");
        }
        let mut none = Keeper {
            tell: "none".into(),
            ..keeper()
        };
        normalize_bus(&mut none).unwrap();
        assert_eq!(none.tell, "");
        // An over-long line written by hand is shortened, never refused:
        // refusing it blocked every later save (a wake removed, a toggle).
        let mut long = Keeper {
            about: format!("{} end", "word ".repeat(60)),
            ..keeper()
        };
        normalize_bus(&mut long).unwrap();
        assert!(long.about.chars().count() <= MAX_ABOUT);
        assert!(long.about.ends_with("word…"), "{}", long.about);
        let mut one = Keeper {
            about: "x".repeat(250),
            ..keeper()
        };
        normalize_bus(&mut one).unwrap();
        assert_eq!(one.about.chars().count(), MAX_ABOUT);
    }

    #[test]
    fn hook_wakes_are_checked() {
        let ok = |e: &str, c: &str, t: &str| {
            let (mut e, mut c, mut t) = (e.to_string(), c.to_string(), t.to_string());
            normalize_hook(&mut e, &mut c, &mut t).map(|()| (e, c, t))
        };
        assert_eq!(
            ok(" Stop ", "/w/repo/", "").unwrap(),
            ("stop".into(), "/w/repo".into(), String::new())
        );
        assert!(ok("tool-failed", "", "Bash").is_ok());
        assert!(ok("tool-failed", "", "mcp__gh__x").is_ok());
        assert!(
            ok("stop", "", "Bash").is_err(),
            "a tool only on tool-failed"
        );
        assert!(ok("compact", "", "").is_err());
        assert!(ok("stop", "repo", "").is_err(), "relative folder");
        assert!(ok("tool-failed", "", "rm -rf").is_err());
        assert_eq!(
            describe_hook("tool-failed", "/w", "Bash"),
            "when Bash fails in a session under /w (Claude Code sessions only)"
        );
        assert_eq!(
            describe_hook("stop", "", ""),
            "when a session stops (Claude Code sessions only)"
        );
    }

    #[test]
    fn shells_get_no_session_id() {
        assert!(session_env_applies("0190-abc"));
        assert!(!session_env_applies("shellterm-3"));
        assert!(!session_env_applies(""));
    }

    #[test]
    fn about_falls_back_to_the_charter() {
        let k = keeper();
        assert_eq!(
            about_line(&k, "# CI\n\n<!-- note -->\nWatches the build.\nMore."),
            "Watches the build."
        );
        assert_eq!(about_line(&k, "# Only a title"), "");
        let k = Keeper {
            about: "Mine".into(),
            ..keeper()
        };
        assert_eq!(about_line(&k, "Other"), "Mine");
    }

    #[test]
    fn callers_are_checked_against_accepts_and_hops() {
        let mut k = keeper();
        assert!(check_caller(&k, &Caller::You, 0).is_ok());
        assert!(check_caller(&k, &session("a", false), 0).is_err());
        assert!(check_caller(&k, &session("a", true), 0).is_err());
        k.accepts = vec!["workflow".into()];
        assert!(check_caller(&k, &session("a", true), 0).is_ok());
        assert!(check_caller(&k, &session("a", false), 0).is_err());
        k.accepts = vec!["sessions".into()];
        assert!(check_caller(&k, &session("a", false), 0).is_ok());
        assert!(check_caller(&k, &session("a", true), 0).is_ok());
        let other = Caller::Keeper {
            id: "triage".into(),
            sid: "t".into(),
            name: "Triage".into(),
        };
        assert!(check_caller(&k, &other, 1).is_err());
        k.accepts.push("keepers".into());
        assert!(check_caller(&k, &other, 1).is_ok());
        let me = Caller::Keeper {
            id: "ci".into(),
            sid: "c".into(),
            name: "CI".into(),
        };
        assert!(check_caller(&k, &me, 0).is_err(), "never itself");
        assert!(check_caller(&k, &other, MAX_HOPS).is_err());
        assert!(check_caller(&k, &Caller::You, MAX_HOPS).is_err());
    }

    #[test]
    fn a_call_from_a_session_replies_to_it() {
        let req = parse_inbox(r#"{"text":"  run CI  ","session":"s1","hops":1,"x":3}"#).unwrap();
        let caller = session("s1", false);
        let call = inbox_call(&req, &caller);
        assert_eq!(
            (call.source.as_str(), call.from.as_str(), call.text.as_str()),
            ("session", "s-s1", "run CI")
        );
        assert_eq!(call.hops, 1);
        assert_eq!(call.reason, "called by session s-s1");
        assert_eq!(
            caller.route(),
            Some(Route::Session {
                sid: "s1".into(),
                name: "s-s1".into()
            })
        );
        assert_eq!(Caller::You.route(), None);
        let labelled = InboxRequest {
            from: "build bot".into(),
            ..req
        };
        assert_eq!(inbox_call(&labelled, &caller).from, "build bot");
        assert_eq!(reply_text("CI", " done \n"), "[reply from keeper CI]\ndone");
    }

    #[test]
    fn malformed_requests_are_refused_never_a_panic() {
        for bad in ["", "nope", "[]", r#"{"text":"  "}"#, r#"{"text":5}"#] {
            assert!(parse_inbox(bad).is_err(), "{bad}");
        }
        assert!(parse_inbox(&format!(r#"{{"text":"{}"}}"#, "x".repeat(MAX_PROMPT + 1))).is_err());
        for bad in [
            "",
            "{",
            r#"{"session":"a"}"#,
            r#"{"text":"hi"}"#,
            r#"{"session":"a","text":"\u001b"}"#,
        ] {
            assert!(parse_tell(bad).is_err(), "{bad}");
        }
        for bad in [
            "",
            r#"{"cwd":"rel","prompt":"x"}"#,
            r#"{"cwd":"/a/../b","prompt":"x"}"#,
            r#"{"cwd":"/a","prompt":""}"#,
            r#"{"cwd":3}"#,
        ] {
            assert!(parse_start(bad).is_err(), "{bad}");
        }
        assert!(parse_event_line("garbage").is_none());
        assert!(
            parse_event_line(r#"{"event":"Stop"}"#).is_none(),
            "no session"
        );
        assert!(parse_event_line(r#"{"event":"PreCompact","sid":"a"}"#).is_none());
    }

    #[test]
    fn hops_count_the_call_a_keeper_is_answering() {
        assert_eq!(next_hops(&[]), 1);
        let calls = vec![
            Call {
                state: CallState::Sent,
                sent_at: 10,
                hops: 2,
                ..Default::default()
            },
            Call {
                state: CallState::Sent,
                sent_at: 5,
                hops: 0,
                ..Default::default()
            },
            Call {
                state: CallState::Pending,
                hops: 7,
                ..Default::default()
            },
        ];
        assert_eq!(next_hops(&calls), 3);
    }

    #[test]
    fn hook_events_match_their_wake() {
        let ev = parse_event_line(
            r#"{"at":100,"event":"PostToolUseFailure","sid":"a","cwd":"/w/repo","tool":"Bash"}"#,
        )
        .unwrap();
        assert_eq!(ev.event, "tool-failed");
        let on = |e: &str, c: &str, t: &str| WakeOn::Hook {
            event: e.into(),
            cwd: c.into(),
            tool: t.into(),
        };
        assert!(hook_matches(&on("tool-failed", "", ""), &ev));
        assert!(hook_matches(&on("tool-failed", "/w", "Bash"), &ev));
        assert!(hook_matches(&on("tool-failed", "/w/repo", ""), &ev));
        assert!(
            !hook_matches(&on("tool-failed", "/w/re", ""), &ev),
            "component boundary"
        );
        assert!(!hook_matches(&on("tool-failed", "", "Edit"), &ev));
        assert!(!hook_matches(&on("stop", "", ""), &ev));
        assert!(!hook_matches(&WakeOn::Webhook, &ev));
        assert_eq!(
            hook_reason(&ev, "api"),
            "session api had a tool fail (Bash) in /w/repo"
        );
        let stop = parse_event_line(r#"{"at":1,"event":"Stop","sid":"b","cwd":"/w"}"#).unwrap();
        assert_eq!(hook_reason(&stop, "web"), "session web stopped in /w");
        assert!(hook_text("Look at it", &stop, "web").starts_with("Look at it\n\nEvent (data"));
        assert!(event_is_fresh(&stop, 1000 + HOOK_MAX_AGE_MS));
        assert!(!event_is_fresh(&stop, 1001 + HOOK_MAX_AGE_MS));
    }

    #[test]
    fn a_hook_wake_fires_once_per_session_per_window() {
        let mut fired = BTreeMap::new();
        let key = debounce_key("ci", "w1", "a");
        assert!(debounce(&mut fired, &key, 0));
        assert!(!debounce(&mut fired, &key, HOOK_DEBOUNCE_MS - 1));
        assert!(debounce(&mut fired, &debounce_key("ci", "w1", "b"), 1));
        assert!(debounce(&mut fired, &key, HOOK_DEBOUNCE_MS));
        prune_debounce(&mut fired, HOOK_DEBOUNCE_MS + 2);
        assert_eq!(fired.len(), 1);
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        assert!(event_file_expired("20261202.jsonl", today));
        assert!(!event_file_expired("20261203.jsonl", today));
        assert!(!event_file_expired("notes.jsonl", today));
    }

    #[test]
    fn events_are_recorded_only_while_a_keeper_wants_them() {
        let hook = Wake {
            id: "w1".into(),
            on: WakeOn::Hook {
                event: "stop".into(),
                cwd: String::new(),
                tool: String::new(),
            },
            ..Default::default()
        };
        let mut k = Keeper {
            wakes: vec![hook],
            ..keeper()
        };
        assert!(wants_events(std::slice::from_ref(&k)));
        k.paused = true;
        assert!(!wants_events(std::slice::from_ref(&k)));
        k.paused = false;
        k.wakes[0].enabled = false;
        assert!(!wants_events(&[k]));
    }

    #[test]
    fn a_tell_reaches_only_the_sessions_its_policy_allows() {
        let targets = vec![
            Target {
                sid: "s1".into(),
                name: "api".into(),
                keeper: None,
            },
            Target {
                sid: "s2".into(),
                name: "web".into(),
                keeper: None,
            },
            Target {
                sid: "s3".into(),
                name: "web".into(),
                keeper: None,
            },
            Target {
                sid: "k1".into(),
                name: "Triage".into(),
                keeper: Some("triage".into()),
            },
        ];
        assert_eq!(resolve_target(&targets, "api").unwrap().sid, "s1");
        assert_eq!(resolve_target(&targets, "s3").unwrap().sid, "s3");
        assert!(resolve_target(&targets, "web").is_err(), "ambiguous");
        assert!(resolve_target(&targets, "nope").is_err());
        let mut k = keeper();
        let api = &targets[0];
        assert!(tell_allowed(&k, api, &[]).is_err(), "off by default");
        k.tell = "callers".into();
        assert!(tell_allowed(&k, api, &[]).is_err());
        assert!(tell_allowed(&k, api, &["s1".into()]).is_ok());
        k.tell = "any".into();
        assert!(tell_allowed(&k, api, &[]).is_ok());
        assert!(tell_allowed(&k, &targets[3], &["k1".into()]).is_err());
        let t = parse_tell(r#"{"session":" api ","text":"go\u001b[201~ on"}"#).unwrap();
        assert_eq!((t.session.as_str(), t.text.as_str()), ("api", "go[201~ on"));
        assert!(parse_tell(&format!(
            r#"{{"session":"a","text":"{}"}}"#,
            "x".repeat(MAX_TELL_BYTES + 1)
        ))
        .is_err());
        assert_eq!(tell_text("CI", "go"), "[from keeper CI]\ngo");
    }

    #[test]
    fn callers_are_the_sessions_that_called_in_the_last_day() {
        let calls = vec![
            Call {
                id: "c1".into(),
                at: 0,
                ..Default::default()
            },
            Call {
                id: "c2".into(),
                at: CALLER_WINDOW_MS,
                ..Default::default()
            },
            Call {
                id: "c3".into(),
                at: CALLER_WINDOW_MS,
                ..Default::default()
            },
        ];
        let routes = BTreeMap::from([
            (
                "c1".to_string(),
                Route::Session {
                    sid: "old".into(),
                    name: String::new(),
                },
            ),
            (
                "c2".to_string(),
                Route::Session {
                    sid: "new".into(),
                    name: String::new(),
                },
            ),
            ("c3".to_string(), Route::Linear { key: "X-1".into() }),
        ]);
        assert_eq!(
            recent_callers(&calls, &routes, CALLER_WINDOW_MS + 5),
            ["new"]
        );
    }

    #[test]
    fn starts_are_bounded_by_how_many_work_at_once_and_never_full() {
        let mut k = keeper();
        assert!(may_start(&k).is_err(), "off by default");
        k.may_start = true;
        assert!(may_start(&k).is_ok());
        assert!(has_slot(&k, 2) && !has_slot(&k, 3), "3 at once by default");
        k.parallel_starts = 1;
        assert!(!has_slot(&k, 1));
        assert_eq!(starts_words(&k), "one at a time");
        k.parallel_starts = NO_START_LIMIT;
        assert!(has_slot(&k, 500), "no limit");
        assert_eq!(starts_words(&k), "any number at once");
        assert!(normalize_bus(&mut k.clone()).is_ok());
        // Working or held on a question holds a slot; at its prompt, errored
        // or gone does not, unless it started under a minute ago.
        let st = |sid: &str, at: i64| StartedSession {
            sid: sid.into(),
            at,
            ..StartedSession::default()
        };
        let started = [
            st("w", 0),
            st("b", 0),
            st("i", 0),
            st("e", 0),
            st("gone", 0),
            st("new", 100_000),
        ];
        let live = BTreeMap::from([
            ("w".to_string(), Live::Working),
            ("b".to_string(), Live::Blocked),
            ("i".to_string(), Live::Idle),
            ("e".to_string(), Live::Errored),
            ("new".to_string(), Live::Idle),
        ]);
        assert_eq!(busy_starts(&started, &live, 120_000), 3);
        assert_eq!(busy_starts(&started, &live, 200_000), 2);
        // A call lists the handed-off work, so the keeper never does it twice.
        let named = |name: &str, at: i64| StartedSession {
            name: name.into(),
            at,
            ..StartedSession::default()
        };
        let (a, b) = (named("Review r#1", 0), named("Review r#2", 400_000));
        let line = in_progress_text(&[&a, &b], &["Review r#3".into()], 420_000).unwrap();
        assert!(line.starts_with(
            "In progress: Review r#1 (working, started 7 min ago); Review r#2 (working, just \
             started); Review r#3 (waiting for a free slot). "
        ));
        assert!(line.contains("Do not do that job yourself or start another session for it"));
        assert_eq!(in_progress_text(&[], &[], 0), None);
        let many: Vec<String> = (0..15).map(|i| format!("s{i}")).collect();
        let line = in_progress_text(&[], &many, 0).unwrap();
        assert!(line.contains("s11 (waiting for a free slot); and 3 more."));
        k.parallel_starts = 1;
        k.autonomy = "full".into();
        assert_eq!(started_autonomy(&k), Autonomy::Auto);
        k.autonomy = "look".into();
        assert_eq!(started_autonomy(&k), Autonomy::Look);
        k.autonomy = "full".into();
        k.model = "claude-haiku-5-5".into();
        let flags = start_flags(AgentKind::Claude, &k, "");
        assert_eq!(flags[..2], ["--model", "claude-haiku-5-5"]);
        assert_eq!(
            flags[2..],
            autonomy::mapping(AgentKind::Claude, Autonomy::Auto).flags[..]
        );
        let req = parse_start(r#"{"cwd":"/w/api","prompt":"fix it","name":""}"#).unwrap();
        assert_eq!(started_name(&k, &req, "fix"), "CI · fix");
        assert_eq!(
            start_prompt(AgentKind::Claude, "CI", &req, false),
            "[started by keeper CI]\nfix it"
        );
    }

    #[test]
    fn a_named_skill_is_the_first_thing_a_started_session_runs() {
        let req = parse_start(
            r#"{"cwd":"/w/api","skill":" /clash-pr-review ","prompt":"https://github.com/o/r/pull/7 Depth: deep."}"#,
        )
        .unwrap();
        assert_eq!(req.skill, "clash-pr-review");
        assert_eq!(
            start_prompt(AgentKind::Claude, "Reviews", &req, false),
            "/clash-pr-review https://github.com/o/r/pull/7 Depth: deep.\n\n[started by keeper Reviews]"
        );
        assert!(
            start_prompt(AgentKind::Omp, "Reviews", &req, false).starts_with(
                "[started by keeper Reviews]\nRun the clash-pr-review skill first, with: https://"
            )
        );
        let plugin = parse_start(r#"{"cwd":"/w","skill":"acme:review","prompt":"x"}"#).unwrap();
        assert_eq!(plugin.skill, "acme:review");
        for bad in ["rm -rf /", "a\nb", "x y"] {
            let json = serde_json::json!({ "cwd": "/w", "skill": bad, "prompt": "x" }).to_string();
            assert!(parse_start(&json).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_keeper_at_auto_starts_sessions_that_ask_nothing() {
        let mut k = keeper();
        for (level, alone) in [
            ("look", false),
            ("ask", false),
            ("edits", false),
            ("auto", true),
            ("full", true),
        ] {
            k.autonomy = level.into();
            assert_eq!(works_unattended(&k), alone, "{level}");
        }
        let req = |json: &str| parse_start(json).unwrap();
        let plain = req(r#"{"cwd":"/w","prompt":"fix it"}"#);
        assert_eq!(
            start_prompt(AgentKind::Claude, "CI", &plain, true),
            format!("[started by keeper CI]\n{UNATTENDED}\nfix it")
        );
        let review = req(
            r#"{"cwd":"/w","skill":"clash-pr-review","prompt":"https://x/pull/7 Depth: standard."}"#,
        );
        assert_eq!(
            start_prompt(AgentKind::Claude, "R", &review, true),
            format!("/clash-pr-review https://x/pull/7 Depth: standard. Interactive: no.\n\n[started by keeper R]\n{UNATTENDED}")
        );
        assert!(start_prompt(AgentKind::Omp, "R", &review, true)
            .ends_with("Depth: standard. Interactive: no."));
        // A request that asks for an interactive session keeps it; one that already says `no` is not repeated.
        let asks = req(r#"{"cwd":"/w","skill":"clash-pr-review","prompt":"u Interactive: yes."}"#);
        assert_eq!(
            start_prompt(AgentKind::Claude, "R", &asks, true),
            "/clash-pr-review u Interactive: yes.\n\n[started by keeper R]"
        );
        let says_no =
            req(r#"{"cwd":"/w","skill":"clash-pr-review","prompt":"u Interactive: no."}"#);
        assert!(start_prompt(AgentKind::Claude, "R", &says_no, true)
            .starts_with("/clash-pr-review u Interactive: no.\n\n"));
        assert_eq!(
            team_start_prompt("R", "Review u.", true),
            format!("[started by keeper R]\n{UNATTENDED}\nReview u.")
        );
    }

    #[test]
    fn a_start_may_name_a_team_instead_of_a_prompt() {
        let req = parse_start(r#"{"cwd":"/w","team":" Debug-Squad "}"#).unwrap();
        assert_eq!(req.team, "debug-squad");
        assert!(req.prompt.is_empty());
        for bad in [
            r#"{"cwd":"/w","team":"../x"}"#,
            r#"{"cwd":"/w","team":"crew","skill":"x","prompt":"y"}"#,
            r#"{"cwd":"/w"}"#,
        ] {
            assert!(parse_start(bad).is_err(), "{bad}");
        }
        let mut k = keeper();
        k.autonomy = "full".into();
        k.model = "some-omp-model".into();
        assert_eq!(
            team_start_flags(AgentKind::Claude, &k),
            autonomy::mapping(AgentKind::Claude, Autonomy::Auto).flags
        );
        assert_eq!(
            team_start_flags(AgentKind::Hermes, &k),
            autonomy::mapping(AgentKind::Hermes, Autonomy::Auto).flags
        );
        k.may_review = true;
        let flags = start_flags(AgentKind::Claude, &k, "");
        let at = flags.iter().position(|f| f == "--allowedTools").unwrap();
        assert_eq!(
            flags[at + 1..],
            crate::application::keeper::claude_review_allow()[..],
            "last on the line"
        );
        assert!(team_start_flags(AgentKind::Claude, &k).contains(&"--allowedTools".to_string()));
        assert!(!team_start_flags(AgentKind::Omp, &k).contains(&"--allowedTools".to_string()));
        assert!(
            !start_flags(AgentKind::Omp, &k, "").contains(&"--allowedTools".to_string()),
            "Claude Code's rule syntax only"
        );
        assert_eq!(review_label(&k).split(' ').next(), Some("yes"));
        assert_eq!(
            team_start_prompt("CI", "Bug: x", false),
            "[started by keeper CI]\nBug: x"
        );
    }

    #[test]
    fn bus_settings_read_as_words() {
        assert_eq!(accepts_label(&[]), "only you and its own wakes");
        assert_eq!(
            accepts_label(&["sessions".into(), "keepers".into()]),
            "you, any session, other keepers"
        );
        assert_eq!(tell_label(""), "no other session");
        assert_eq!(
            tell_label("callers"),
            "sessions that called it in the last day"
        );
        let mut k = keeper();
        assert_eq!(start_label(&k, 0, 0), "no");
        k.may_start = true;
        assert_eq!(
            start_label(&k, 1, 0),
            "yes — 1 working (at most 3 at once), at most auto"
        );
        assert_eq!(
            start_label(&k, 3, 2),
            "yes — 3 working, 2 waiting (at most 3 at once), at most auto"
        );
    }

    #[test]
    fn abilities_are_described_only_when_enabled() {
        let mut k = keeper();
        assert_eq!(abilities_text(&k, "/h", None), "");
        k.tell = "callers".into();
        let t = abilities_text(&k, "/h", None);
        assert!(t.contains("/h/outbox/tell/<name>.json") && !t.contains("start/"));
        k.may_start = true;
        k.parallel_starts = 2;
        let t = abilities_text(&k, "/h", None);
        assert!(t.contains("at most 2 at once") && t.contains("waits in the outbox"));
        assert!(t.contains("refused.txt"));
        assert!(!t.contains("team"), "teams are off: none is offered");
    }

    #[test]
    fn a_keeper_set_to_one_session_per_job_never_starts_a_team() {
        let teams = [TeamChoice {
            id: "review-board".into(),
            about: "Reviewers for security and tests.".into(),
            roles: vec!["security".into(), "tests".into()],
        }];
        let mut k = keeper();
        // Without the right to start sessions, a team is not its to start.
        assert_eq!(abilities_text(&k, "/h", Some(&teams)), "");
        k.may_start = true;
        let t = abilities_text(&k, "/h", Some(&teams));
        // The setting wins over a charter that asks for a team, and no
        // preset is offered.
        assert!(t.contains("never name a team in a start request, even where your charter"));
        assert!(!t.contains("review-board"));
        // A team request it writes anyway runs its prompt as one session.
        let req =
            parse_start(r#"{"cwd":"/w","team":"review-board","prompt":"/clash-pr-review u"}"#)
                .unwrap();
        let plain = as_setting_allows(&k, req.clone()).unwrap();
        assert!(plain.team.is_empty());
        assert_eq!(plain.prompt, "/clash-pr-review u");
        let bare = parse_start(r#"{"cwd":"/w","team":"review-board"}"#).unwrap();
        assert!(as_setting_allows(&k, bare.clone()).is_err());
        // Set to a team or to choosing, the request stands.
        k.start_team = AUTO_TEAM.into();
        assert_eq!(as_setting_allows(&k, bare).unwrap().team, "review-board");
        k.start_team = "review-board".into();
        assert_eq!(as_setting_allows(&k, req).unwrap().team, "review-board");
    }

    #[test]
    fn a_keeper_with_a_start_team_starts_every_job_as_that_team() {
        let teams = [TeamChoice {
            id: "review-panel".into(),
            about: String::new(),
            roles: vec!["correctness".into(), "tests".into()],
        }];
        let mut k = keeper();
        k.may_start = true;
        k.start_team = "review-panel".into();
        let t = abilities_text(&k, "/h", Some(&teams));
        assert!(t.contains("runs as the review-panel team (roles: correctness, tests)"));
        assert!(t.contains("\"team\": \"review-panel\" in every start request"));
        assert!(!t.contains("Never start one on your own initiative"));
        // A preset deleted since falls back to plain sessions.
        k.start_team = "gone".into();
        let t = abilities_text(&k, "/h", Some(&teams));
        assert!(t.contains("no such preset exists any more: start plain sessions"));
        // Teams off: no team is offered, the field is ignored.
        assert!(!abilities_text(&k, "/h", None).contains("team"));
    }

    #[test]
    fn a_keeper_on_auto_chooses_its_team_per_job() {
        let teams = [TeamChoice {
            id: "review-panel".into(),
            about: "Reviews one pull request".into(),
            roles: vec!["correctness".into(), "tests".into()],
        }];
        let mut k = keeper();
        k.may_start = true;
        k.start_team = AUTO_TEAM.into();
        let t = abilities_text(&k, "/h", Some(&teams));
        assert!(t.contains("You choose, per job"));
        assert!(t.contains("most jobs run alone"));
        assert!(t.contains("say for each job you started whether it runs as a team"));
        assert!(t.contains("- review-panel — Reviews one pull request (roles: correctness, tests)"));
        assert!(!t.contains("Never start one on your own initiative"));
        assert!(abilities_text(&k, "/h", Some(&[])).contains("no team preset exists"));
        assert!(!abilities_text(&k, "/h", None).contains("team"));
        normalize_bus(&mut k).unwrap();
        assert_eq!(k.start_team, AUTO_TEAM);
    }

    #[test]
    fn a_start_team_is_a_preset_id() {
        let mut k = keeper();
        k.start_team = " Review-Panel ".into();
        normalize_bus(&mut k).unwrap();
        assert_eq!(k.start_team, "review-panel");
        k.start_team = "../x".into();
        assert!(normalize_bus(&mut k).is_err());
    }
}
