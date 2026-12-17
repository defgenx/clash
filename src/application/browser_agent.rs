//! Agents in the browser, pure half: what `clash browser` sends to the
//! desktop app, how a request is checked, which tab it acts on, who may
//! drive the browser, and how a page's answer is turned into text for an
//! agent. The page wrote that answer, so everything in it is untrusted and
//! bounded here. Contract: `docs/gui.md` → *Agents in the browser*.

use serde::{Deserialize, Serialize};

/// Bumped when a request or answer changes shape.
pub const PROTOCOL: u32 = 1;
/// Largest request line the app reads, in bytes.
pub const MAX_REQUEST: usize = 256 * 1024;
/// Longest text an agent may type or fill, and longest script it may run.
pub const MAX_INPUT: usize = 64 * 1024;
/// Longest search, selector or key name.
pub const MAX_SHORT: usize = 1024;
/// Longest `wait`, in seconds.
pub const MAX_WAIT_SECS: u64 = 60;
/// Elements an outline lists at most (`browser_agent.js` caps at the same).
pub const MAX_ITEMS: usize = 400;
/// Characters of page text `text` returns at most (as `browser_agent.js`).
pub const MAX_TEXT: usize = 50_000;
/// Console entries kept per page (the page-side ring holds as many).
pub const MAX_CONSOLE: usize = 200;

const MAX_NAME: usize = 120;
const MAX_VALUE: usize = 200;
const MAX_HREF: usize = 300;
const MAX_LINE: usize = 1000;

/// One `clash browser` call. `session` is the caller's `CLASH_SESSION_ID`
/// (empty outside a clash session); `tab` the tab it named, if any.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Request {
    #[serde(default)]
    pub v: u32,
    #[serde(default)]
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<String>,
    #[serde(flatten)]
    pub op: Op,
}

/// What a page element is named by: a ref from `read`/`find`, a CSS
/// selector, or a point in the page's viewport (CSS pixels).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Ref(u32),
    Css(String),
    At { x: f64, y: f64 },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum History {
    Back,
    Forward,
    Reload,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum Op {
    Tabs,
    Open {
        url: String,
    },
    Goto {
        url: String,
    },
    History {
        go: History,
    },
    Close,
    Read {
        #[serde(default)]
        viewport: bool,
    },
    Text {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<Target>,
    },
    Find {
        query: String,
    },
    Click {
        target: Target,
        #[serde(default)]
        double: bool,
    },
    Fill {
        target: Target,
        value: String,
    },
    Type {
        text: String,
    },
    Key {
        key: String,
    },
    Scroll {
        /// `down`, `up`, `top`, `bottom`, or an element to bring into view.
        to: ScrollTo,
    },
    Wait {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gone: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        secs: u64,
    },
    Eval {
        code: String,
    },
    Console {
        #[serde(default)]
        errors: bool,
        #[serde(default)]
        clear: bool,
    },
    Screenshot,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ScrollTo {
    Down,
    Up,
    Top,
    Bottom,
    Element(Target),
}

impl Op {
    /// The op's name, for the activity line and the log.
    pub fn name(&self) -> &'static str {
        match self {
            Op::Tabs => "tabs",
            Op::Open { .. } => "open",
            Op::Goto { .. } => "goto",
            Op::History { go: History::Back } => "back",
            Op::History {
                go: History::Forward,
            } => "forward",
            Op::History {
                go: History::Reload,
            } => "reload",
            Op::Close => "close",
            Op::Read { .. } => "read",
            Op::Text { .. } => "text",
            Op::Find { .. } => "find",
            Op::Click { .. } => "click",
            Op::Fill { .. } => "fill",
            Op::Type { .. } => "type",
            Op::Key { .. } => "key",
            Op::Scroll { .. } => "scroll",
            Op::Wait { .. } => "wait",
            Op::Eval { .. } => "eval",
            Op::Console { .. } => "console",
            Op::Screenshot => "screenshot",
        }
    }
}

/// A target typed on the command line: `12` or `@12` is a ref, anything
/// else a CSS selector.
pub fn parse_target(s: &str) -> Result<Target, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("name an element: a ref from `read` (12) or a CSS selector".into());
    }
    let digits = s.strip_prefix('@').unwrap_or(s);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        return digits
            .parse()
            .map(Target::Ref)
            .map_err(|_| format!("ref too large: {s}"));
    }
    Ok(Target::Css(s.to_string()))
}

/// `X,Y` in the page's viewport, CSS pixels.
pub fn parse_point(s: &str) -> Result<Target, String> {
    let bad = || format!("a point is X,Y in page pixels, not `{s}`");
    let (x, y) = s.split_once(',').ok_or_else(bad)?;
    let x: f64 = x.trim().parse().map_err(|_| bad())?;
    let y: f64 = y.trim().parse().map_err(|_| bad())?;
    if !(x.is_finite() && y.is_finite()) || x < 0.0 || y < 0.0 {
        return Err(bad());
    }
    Ok(Target::At { x, y })
}

/// Where `scroll` goes: a direction word, else an element.
pub fn parse_scroll(s: &str) -> Result<ScrollTo, String> {
    Ok(match s.trim() {
        "" | "down" => ScrollTo::Down,
        "up" => ScrollTo::Up,
        "top" => ScrollTo::Top,
        "bottom" => ScrollTo::Bottom,
        other => ScrollTo::Element(parse_target(other)?),
    })
}

/// An address an agent gave → the URL a tab loads. Like the address bar,
/// minus the web search: `localhost:3000` and IPs get `http://`, a host
/// gets `https://`. Only http(s) and `about:blank` load.
pub fn normalize_url(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("give a URL".into());
    }
    if s == "about:blank" {
        return Ok(s.into());
    }
    let lower = s.to_ascii_lowercase();
    let with_scheme = if lower.starts_with("http://") || lower.starts_with("https://") {
        s.to_string()
    } else if s.contains("://") || (s.contains(':') && !looks_like_host_port(s)) {
        return Err(format!(
            "only http(s) pages open in clash's browser, not `{s}`"
        ));
    } else if lower == "localhost"
        || lower.starts_with("localhost:")
        || lower.starts_with("localhost/")
        || is_ipv4_start(s)
    {
        format!("http://{s}")
    } else if !s.contains(char::is_whitespace) && s.contains('.') {
        format!("https://{s}")
    } else {
        return Err(format!("`{s}` is not a URL"));
    };
    if with_scheme
        .chars()
        .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("a URL has no spaces or control characters".into());
    }
    Ok(with_scheme)
}

fn looks_like_host_port(s: &str) -> bool {
    let host_port = s.split('/').next().unwrap_or("");
    match host_port.rsplit_once(':') {
        Some((host, port)) => {
            !host.is_empty() && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
        }
        None => false,
    }
}

fn is_ipv4_start(s: &str) -> bool {
    let host = s.split(['/', ':']).next().unwrap_or("");
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()))
}

impl Request {
    /// Refuses what the app will not run: a newer protocol, oversized input,
    /// a URL that is not a page, a wait past [`MAX_WAIT_SECS`].
    pub fn validate(&mut self) -> Result<(), String> {
        if self.v > PROTOCOL {
            return Err("this clash desktop app is older than the clash command: update it".into());
        }
        if self.session.len() > 128 || self.tab.as_deref().is_some_and(|t| t.len() > 32) {
            return Err("bad session or tab id".into());
        }
        let short = |s: &str, what: &str| {
            if s.len() > MAX_SHORT {
                Err(format!("{what} is too long"))
            } else {
                Ok(())
            }
        };
        let target = |t: &Target| match t {
            Target::Css(s) => short(s, "the selector"),
            _ => Ok(()),
        };
        match &mut self.op {
            Op::Open { url } | Op::Goto { url } => *url = normalize_url(url)?,
            Op::Text { target: Some(t) } => target(t)?,
            Op::Find { query } => {
                if query.trim().is_empty() {
                    return Err("find what?".into());
                }
                short(query, "the search")?
            }
            Op::Click { target: t, .. } => target(t)?,
            Op::Fill { target: t, value } => {
                target(t)?;
                if value.len() > MAX_INPUT {
                    return Err("the value is too long".into());
                }
            }
            Op::Type { text } => {
                if text.len() > MAX_INPUT {
                    return Err("the text is too long".into());
                }
            }
            Op::Key { key } => short(key, "the key")?,
            Op::Scroll {
                to: ScrollTo::Element(t),
            } => target(t)?,
            Op::Wait {
                text,
                gone,
                selector,
                url,
                secs,
            } => {
                for s in [text, gone, selector, url].into_iter().flatten() {
                    short(s, "what to wait for")?;
                }
                if *secs == 0 || *secs > MAX_WAIT_SECS {
                    return Err(format!("wait 1 to {MAX_WAIT_SECS} seconds"));
                }
            }
            Op::Eval { code } => {
                if code.trim().is_empty() {
                    return Err("give the script to run".into());
                }
                if code.len() > MAX_INPUT {
                    return Err("the script is too long".into());
                }
            }
            _ => {}
        }
        Ok(())
    }
}

// ── Who may drive the browser ───────────────────────────────────────

/// `browser.agents`: never, ask once per session, or always.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    Off,
    #[default]
    Ask,
    On,
}

impl Mode {
    /// Unknown values ask: the safe reading of a setting nobody understood.
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "off" => Mode::Off,
            "on" => Mode::On,
            _ => Mode::Ask,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny,
    Ask,
}

/// `granted`: the human allowed this caller during this launch.
pub fn decide(mode: Mode, granted: bool) -> Decision {
    match mode {
        Mode::Off => Decision::Deny,
        Mode::On => Decision::Allow,
        Mode::Ask if granted => Decision::Allow,
        Mode::Ask => Decision::Ask,
    }
}

/// The human's answer to the ask dialog. Anything else, a timeout
/// included, is a no.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Allow this session until clash quits.
    Session,
    /// Allow every session from now on (the setting becomes `on`).
    Always,
    Deny,
}

impl Answer {
    pub fn parse(s: &str) -> Self {
        match s {
            "session" => Answer::Session,
            "always" => Answer::Always,
            _ => Answer::Deny,
        }
    }
}

pub const DENIED_OFF: &str = "clash's browser is closed to agents: the human can open it in \
     Settings → General → Agents in the browser. Do not try another way in.";
pub const DENIED_NO: &str =
    "the human said no to this session using clash's browser. Do not ask again this turn.";

// ── Which tab ───────────────────────────────────────────────────────

/// A browser tab as the desktop app lists it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct TabInfo {
    pub tab: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    /// Where it is: its clash workspace, or the browser's name in Chrome.
    #[serde(default)]
    pub workspace: String,
    /// On screen: in a visible pane of the active workspace.
    #[serde(default)]
    pub visible: bool,
    /// In the focused pane — the tab the human is looking at.
    #[serde(default)]
    pub focused: bool,
    /// The session that opened it, when an agent did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_by: Option<String>,
}

fn tab_number(t: &TabInfo) -> u64 {
    t.tab.parse().unwrap_or(0)
}

/// The tab a request acts on: the one it named; else the one this session
/// used last; else the newest it opened; else the one the human is looking
/// at; else the only tab there is.
pub fn pick_tab(
    tabs: &[TabInfo],
    named: Option<&str>,
    last: Option<&str>,
    session: &str,
) -> Result<String, String> {
    let has = |id: &str| tabs.iter().any(|t| t.tab == id);
    if let Some(id) = named {
        let id = id.trim().trim_start_matches('#');
        return if has(id) {
            Ok(id.to_string())
        } else {
            Err(format!(
                "no browser tab {id}: `clash browser tabs` lists them"
            ))
        };
    }
    if let Some(id) = last.filter(|id| has(id)) {
        return Ok(id.to_string());
    }
    if !session.is_empty() {
        if let Some(t) = tabs
            .iter()
            .filter(|t| t.opened_by.as_deref() == Some(session))
            .max_by_key(|t| tab_number(t))
        {
            return Ok(t.tab.clone());
        }
    }
    if let Some(t) = tabs.iter().find(|t| t.focused) {
        return Ok(t.tab.clone());
    }
    match tabs {
        [only] => Ok(only.tab.clone()),
        [] => Err("no browser tab is open: `clash browser open <url>` opens one".into()),
        _ => Err(
            "several browser tabs are open: name one with --tab (`clash browser tabs` lists them)"
                .into(),
        ),
    }
}

/// An agent closes only the tabs it opened; the human's stay.
pub fn may_close(tab: &TabInfo, session: &str) -> bool {
    !session.is_empty() && tab.opened_by.as_deref() == Some(session)
}

pub fn render_tabs(tabs: &[TabInfo], session: &str) -> String {
    if tabs.is_empty() {
        return "No browser tab is open. `clash browser open <url>` opens one.".into();
    }
    let mut out = String::new();
    for t in tabs {
        let mut marks = Vec::new();
        if t.focused {
            marks.push("the human is looking at it");
        } else if t.visible {
            marks.push("on screen");
        }
        if !session.is_empty() && t.opened_by.as_deref() == Some(session) {
            marks.push("you opened it");
        }
        let title = clean_line(&t.title, MAX_NAME);
        out.push_str(&format!("tab {}  {}", t.tab, clean_line(&t.url, MAX_HREF)));
        if !title.is_empty() {
            out.push_str(&format!("  \"{title}\""));
        }
        if !t.workspace.is_empty() {
            out.push_str(&format!("  [{}]", clean_line(&t.workspace, 60)));
        }
        if !marks.is_empty() {
            out.push_str(&format!("  ({})", marks.join(", ")));
        }
        out.push('\n');
    }
    out
}

// ── What a page answers ─────────────────────────────────────────────

/// Control bytes out, whitespace runs folded to one space, at most `max`
/// characters (an ellipsis marks a cut).
pub fn clean_line(s: &str, max: usize) -> String {
    let folded = s
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    cut(&folded, max)
}

/// Control bytes out (newlines and tabs kept), at most `max` characters.
pub fn clean_text(s: &str, max: usize) -> String {
    let kept: String = s
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect();
    cut(&kept, max)
}

fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

/// One element of a page outline, as the page-side tools report it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Item {
    #[serde(rename = "ref")]
    pub reference: u32,
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    pub href: Option<String>,
    pub level: Option<u8>,
    pub states: Vec<String>,
    /// Outside the viewport.
    pub off: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Outline {
    pub url: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub scroll_y: u32,
    pub scroll_height: u32,
    pub items: Vec<Item>,
    /// More elements matched than were listed.
    pub more: u32,
}

/// A page's one-line header: its title and URL, cleaned and bounded.
pub fn page_head(url: &str, title: &str) -> String {
    let title = clean_line(title, MAX_NAME);
    let url = clean_line(url, MAX_HREF);
    if title.is_empty() {
        url
    } else {
        format!("{title} — {url}")
    }
}

fn item_line(it: &Item) -> String {
    let role = clean_line(&it.role, 24);
    let mut line = format!(
        "[{}] {}",
        it.reference,
        if role.is_empty() { "element" } else { &role }
    );
    if let Some(level) = it.level.filter(|l| (1..=6).contains(l)) {
        line.push_str(&level.to_string());
    }
    let name = clean_line(&it.name, MAX_NAME);
    if !name.is_empty() {
        line.push_str(&format!(" \"{name}\""));
    }
    if let Some(v) = &it.value {
        line.push_str(&format!(" = \"{}\"", clean_line(v, MAX_VALUE)));
    }
    if let Some(h) = it.href.as_deref().filter(|h| !h.is_empty()) {
        line.push_str(&format!(" → {}", clean_line(h, MAX_HREF)));
    }
    let states: Vec<String> = it
        .states
        .iter()
        .take(8)
        .map(|s| clean_line(s, 24))
        .filter(|s| !s.is_empty())
        .collect();
    if !states.is_empty() {
        line.push_str(&format!(" ({})", states.join(", ")));
    }
    if it.off {
        line.push_str(" ·off-screen");
    }
    line
}

/// The outline `read` prints: the page, where the viewport is, then one
/// line per element, its ref first.
pub fn render_outline(o: &Outline) -> String {
    let mut out = page_head(&o.url, &o.title);
    out.push('\n');
    out.push_str(&format!(
        "viewport {}×{}, scrolled to {} of {}\n",
        o.width, o.height, o.scroll_y, o.scroll_height
    ));
    if o.items.is_empty() {
        out.push_str("(no headings, links, buttons or fields)\n");
    }
    for it in o.items.iter().take(MAX_ITEMS) {
        out.push_str(&item_line(it));
        out.push('\n');
    }
    let more = o.more as usize + o.items.len().saturating_sub(MAX_ITEMS);
    if more > 0 {
        out.push_str(&format!(
            "… {more} more — `read --viewport` lists what is on screen, `find` searches\n"
        ));
    }
    out
}

/// `find`'s answer: the matches, or a sentence saying there were none.
pub fn render_found(query: &str, items: &[Item], more: u32) -> String {
    let q = clean_line(query, 80);
    if items.is_empty() {
        return format!("Nothing on the page matches \"{q}\".\n");
    }
    let mut out = String::new();
    for it in items.iter().take(MAX_ITEMS) {
        out.push_str(&item_line(it));
        out.push('\n');
    }
    if more > 0 {
        out.push_str(&format!("… {more} more matches\n"));
    }
    out
}

/// A console entry the page-side ring recorded.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct ConsoleEntry {
    pub level: String,
    pub text: String,
}

pub fn render_console(entries: &[ConsoleEntry], dropped: u32, errors_only: bool) -> String {
    let shown: Vec<&ConsoleEntry> = entries
        .iter()
        .filter(|e| !errors_only || e.level == "error")
        .collect();
    let mut out = String::new();
    if dropped > 0 {
        out.push_str(&format!("({dropped} older entries dropped)\n"));
    }
    if shown.is_empty() {
        out.push_str(if errors_only {
            "No errors in the console since the page loaded.\n"
        } else {
            "The console is empty since the page loaded.\n"
        });
    }
    for e in shown.iter().rev().take(MAX_CONSOLE).rev() {
        let level = clean_line(&e.level, 8);
        out.push_str(&format!(
            "[{level}] {}\n",
            clean_text(&e.text, MAX_LINE).replace('\n', "\n    ")
        ));
    }
    out
}

/// After an action: what it did, and where the tab is now when that moved.
pub fn render_action(did: &str, note: Option<&str>, moved_to: Option<(&str, &str)>) -> String {
    let mut out = clean_line(did, 400);
    if let Some(n) = note.map(|n| clean_line(n, 400)).filter(|n| !n.is_empty()) {
        out.push_str(&format!("\nNote: {n}"));
    }
    if let Some((url, title)) = moved_to {
        out.push_str(&format!("\nNow at {}", page_head(url, title)));
    }
    out.push('\n');
    out
}

/// Words that start a statement, never an expression.
const STATEMENTS: &[&str] = &[
    "const", "let", "var", "if", "for", "while", "do", "switch", "throw", "try", "function",
    "class",
];

/// `eval`'s script as a function body: code with a `return`, or that starts
/// with a statement, stays as it is; anything else is an expression whose
/// value is returned.
pub fn eval_body(code: &str) -> String {
    let words: Vec<&str> = code
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|w| !w.is_empty())
        .collect();
    let first = words.first().copied().unwrap_or("");
    if STATEMENTS.contains(&first) || words.contains(&"return") {
        code.to_string()
    } else {
        format!("return (\n{code}\n);")
    }
}

/// `browser-<pid>.sock`: the socket a desktop app answers on.
pub fn socket_name(pid: u32) -> String {
    format!("browser-{pid}.sock")
}

pub fn socket_pid(name: &str) -> Option<u32> {
    name.strip_prefix("browser-")?
        .strip_suffix(".sock")?
        .parse()
        .ok()
}

/// Where a screenshot goes when `--out` is not given.
pub fn shot_name(tab: &str, unix_ms: i64) -> String {
    let tab: String = tab.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    format!("tab{tab}-{unix_ms}.png")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(op: Op) -> Request {
        Request {
            v: PROTOCOL,
            session: "s1".into(),
            tab: None,
            op,
        }
    }

    #[test]
    fn a_request_reads_as_the_cli_writes_it() {
        let r = Request {
            tab: Some("3".into()),
            ..req(Op::Click {
                target: Target::Ref(12),
                double: false,
            })
        };
        let json = serde_json::to_string(&r).unwrap();
        assert!(json.contains("\"op\":\"click\""), "{json}");
        assert!(json.contains("\"target\":{\"ref\":12}"), "{json}");
        assert_eq!(serde_json::from_str::<Request>(&json).unwrap(), r);
        let scroll: Request =
            serde_json::from_str(r##"{"op":"scroll","to":{"element":{"css":"#a"}}}"##).unwrap();
        assert_eq!(
            scroll.op,
            Op::Scroll {
                to: ScrollTo::Element(Target::Css("#a".into()))
            }
        );
        let down: Request = serde_json::from_str(r#"{"op":"scroll","to":"down"}"#).unwrap();
        assert_eq!(down.op, Op::Scroll { to: ScrollTo::Down });
        assert!(serde_json::from_str::<Request>(r#"{"op":"rm"}"#).is_err());
    }

    #[test]
    fn targets_are_refs_or_selectors() {
        assert_eq!(parse_target("12").unwrap(), Target::Ref(12));
        assert_eq!(parse_target(" @7 ").unwrap(), Target::Ref(7));
        assert_eq!(
            parse_target("button.primary").unwrap(),
            Target::Css("button.primary".into())
        );
        assert_eq!(parse_target("#12").unwrap(), Target::Css("#12".into()));
        assert!(parse_target("  ").is_err());
        assert!(parse_target("99999999999").is_err());
        assert_eq!(
            parse_point("10, 20.5").unwrap(),
            Target::At { x: 10.0, y: 20.5 }
        );
        assert!(parse_point("10").is_err());
        assert!(parse_point("-1,2").is_err());
        assert!(parse_point("NaN,2").is_err());
        assert_eq!(parse_scroll("").unwrap(), ScrollTo::Down);
        assert_eq!(parse_scroll("bottom").unwrap(), ScrollTo::Bottom);
        assert_eq!(
            parse_scroll("4").unwrap(),
            ScrollTo::Element(Target::Ref(4))
        );
    }

    #[test]
    fn urls_are_pages_only() {
        assert_eq!(
            normalize_url("localhost:3000").unwrap(),
            "http://localhost:3000"
        );
        assert_eq!(
            normalize_url("127.0.0.1:8080/x").unwrap(),
            "http://127.0.0.1:8080/x"
        );
        assert_eq!(
            normalize_url("example.com/a").unwrap(),
            "https://example.com/a"
        );
        assert_eq!(
            normalize_url("dev.local:5173").unwrap(),
            "https://dev.local:5173"
        );
        assert_eq!(normalize_url("HTTPS://x.io").unwrap(), "HTTPS://x.io");
        assert_eq!(normalize_url("about:blank").unwrap(), "about:blank");
        for bad in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,hi",
            "two words",
            "https://a b",
            "plainword",
        ] {
            assert!(normalize_url(bad).is_err(), "{bad} was accepted");
        }
    }

    #[test]
    fn validation_bounds_what_reaches_a_page() {
        let mut ok = req(Op::Goto {
            url: "localhost:3000".into(),
        });
        ok.validate().unwrap();
        assert_eq!(
            ok.op,
            Op::Goto {
                url: "http://localhost:3000".into()
            }
        );
        let too_long = "x".repeat(MAX_INPUT + 1);
        for op in [
            Op::Type {
                text: too_long.clone(),
            },
            Op::Eval {
                code: too_long.clone(),
            },
            Op::Eval { code: "  ".into() },
            Op::Find { query: "".into() },
            Op::Key {
                key: "k".repeat(MAX_SHORT + 1),
            },
            Op::Click {
                target: Target::Css("a".repeat(MAX_SHORT + 1)),
                double: false,
            },
            Op::Wait {
                text: Some("x".into()),
                gone: None,
                selector: None,
                url: None,
                secs: MAX_WAIT_SECS + 1,
            },
            Op::Wait {
                text: None,
                gone: None,
                selector: None,
                url: None,
                secs: 0,
            },
        ] {
            assert!(req(op.clone()).validate().is_err(), "{op:?} passed");
        }
        let newer = Request {
            v: PROTOCOL + 1,
            ..req(Op::Tabs)
        };
        assert!(newer.clone().validate().is_err());
    }

    #[test]
    fn who_may_drive_the_browser() {
        assert_eq!(decide(Mode::Off, true), Decision::Deny);
        assert_eq!(decide(Mode::On, false), Decision::Allow);
        assert_eq!(decide(Mode::Ask, false), Decision::Ask);
        assert_eq!(decide(Mode::Ask, true), Decision::Allow);
        assert_eq!(Mode::parse("on"), Mode::On);
        assert_eq!(Mode::parse("off"), Mode::Off);
        assert_eq!(Mode::parse("yes please"), Mode::Ask);
        assert_eq!(Answer::parse("session"), Answer::Session);
        assert_eq!(Answer::parse("always"), Answer::Always);
        assert_eq!(Answer::parse(""), Answer::Deny);
        assert_eq!(Answer::parse("timeout"), Answer::Deny);
    }

    fn tab(id: &str, by: Option<&str>, focused: bool) -> TabInfo {
        TabInfo {
            tab: id.into(),
            url: format!("https://t{id}.dev"),
            focused,
            opened_by: by.map(Into::into),
            ..Default::default()
        }
    }

    #[test]
    fn the_tab_a_request_acts_on() {
        let tabs = [
            tab("1", None, true),
            tab("4", Some("s1"), false),
            tab("6", Some("s1"), false),
            tab("9", Some("s2"), false),
        ];
        assert_eq!(pick_tab(&tabs, Some("9"), Some("4"), "s1").unwrap(), "9");
        assert_eq!(pick_tab(&tabs, Some("#4"), None, "s1").unwrap(), "4");
        assert!(pick_tab(&tabs, Some("5"), None, "s1").is_err());
        assert_eq!(pick_tab(&tabs, None, Some("4"), "s1").unwrap(), "4");
        // a last tab since closed is skipped
        assert_eq!(pick_tab(&tabs, None, Some("2"), "s1").unwrap(), "6");
        assert_eq!(pick_tab(&tabs, None, None, "s3").unwrap(), "1");
        assert_eq!(pick_tab(&tabs, None, None, "").unwrap(), "1");
        let unfocused = [tab("2", None, false), tab("3", None, false)];
        assert!(pick_tab(&unfocused, None, None, "s1").is_err());
        assert_eq!(pick_tab(&unfocused[..1], None, None, "s1").unwrap(), "2");
        assert!(pick_tab(&[], None, None, "s1").is_err());
    }

    #[test]
    fn an_agent_closes_only_its_own_tabs() {
        assert!(may_close(&tab("4", Some("s1"), false), "s1"));
        assert!(!may_close(&tab("4", Some("s1"), false), "s2"));
        assert!(!may_close(&tab("1", None, true), "s1"));
        assert!(!may_close(&tab("1", None, true), ""));
    }

    #[test]
    fn the_tab_list_says_whose_tab_is_whose() {
        let mut t = tab("1", None, true);
        t.title = "Home\u{1b}[31m  page".into();
        t.workspace = "main".into();
        let text = render_tabs(&[t, tab("4", Some("s1"), false)], "s1");
        assert!(
            text.contains(
                "tab 1  https://t1.dev  \"Home [31m page\"  [main]  (the human is looking at it)"
            ),
            "{text}"
        );
        assert!(
            text.contains("tab 4  https://t4.dev  (you opened it)"),
            "{text}"
        );
        assert!(!text.contains('\u{1b}'));
        assert!(render_tabs(&[], "s1").contains("clash browser open"));
    }

    #[test]
    fn an_outline_is_bounded_and_plain() {
        let item = Item {
            reference: 3,
            role: "textbox".into(),
            name: "Email\n\u{7}address".into(),
            value: Some("me@x.io".into()),
            states: vec!["required".into(), "focused".into()],
            ..Default::default()
        };
        let link = Item {
            reference: 4,
            role: "link".into(),
            name: "Docs".into(),
            href: Some("/docs".into()),
            off: true,
            ..Default::default()
        };
        let heading = Item {
            reference: 5,
            role: "heading".into(),
            name: "Welcome".into(),
            level: Some(2),
            ..Default::default()
        };
        let o = Outline {
            url: "http://localhost:3000/".into(),
            title: "App".into(),
            width: 1280,
            height: 800,
            scroll_y: 0,
            scroll_height: 2400,
            items: vec![item, link, heading],
            more: 7,
        };
        let text = render_outline(&o);
        assert!(
            text.starts_with(
                "App — http://localhost:3000/\nviewport 1280×800, scrolled to 0 of 2400\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("[3] textbox \"Email address\" = \"me@x.io\" (required, focused)\n"),
            "{text}"
        );
        assert!(
            text.contains("[4] link \"Docs\" → /docs ·off-screen\n"),
            "{text}"
        );
        assert!(text.contains("[5] heading2 \"Welcome\"\n"), "{text}");
        assert!(text.contains("… 7 more"), "{text}");
        let long = Item {
            reference: 1,
            role: "button".into(),
            name: "n".repeat(500),
            ..Default::default()
        };
        assert!(item_line(&long).chars().count() < 160);
        let flood = Outline {
            items: vec![Item::default(); MAX_ITEMS + 5],
            ..Default::default()
        };
        let text = render_outline(&flood);
        assert_eq!(
            text.lines().filter(|l| l.starts_with('[')).count(),
            MAX_ITEMS
        );
        assert!(text.contains("… 5 more"));
    }

    #[test]
    fn find_console_and_actions_read_as_sentences() {
        assert!(render_found("sign in", &[], 0).contains("Nothing on the page matches \"sign in\""));
        let hit = Item {
            reference: 2,
            role: "button".into(),
            name: "Sign in".into(),
            ..Default::default()
        };
        assert_eq!(
            render_found("sign", &[hit], 3),
            "[2] button \"Sign in\"\n… 3 more matches\n"
        );
        let entries = [
            ConsoleEntry {
                level: "log".into(),
                text: "ready".into(),
            },
            ConsoleEntry {
                level: "error".into(),
                text: "boom\n  at x".into(),
            },
        ];
        assert_eq!(
            render_console(&entries, 0, true),
            "[error] boom\n      at x\n"
        );
        assert!(render_console(&entries, 4, false)
            .starts_with("(4 older entries dropped)\n[log] ready\n"));
        assert!(render_console(&[], 0, true).contains("No errors"));
        assert_eq!(
            render_action(
                "Clicked button \"Go\"",
                Some(""),
                Some(("https://x.io/b", "B"))
            ),
            "Clicked button \"Go\"\nNow at B — https://x.io/b\n"
        );
        assert_eq!(
            render_action("Typed 3 characters", Some("the field is read-only"), None),
            "Typed 3 characters\nNote: the field is read-only\n"
        );
    }

    #[test]
    fn eval_returns_an_expression_or_runs_a_body() {
        assert_eq!(eval_body("document.title"), "return (\ndocument.title\n);");
        let body = "const a = 1;\nreturn a + 1;";
        assert_eq!(eval_body(body), body);
        // a word containing "return" is not a return
        assert_eq!(eval_body("returnValue"), "return (\nreturnValue\n);");
        // a statement stays a statement
        assert_eq!(eval_body("throw new Error('x')"), "throw new Error('x')");
        assert_eq!(eval_body("  const a = 2; a"), "  const a = 2; a");
        assert_eq!(eval_body("constant + 1"), "return (\nconstant + 1\n);");
    }

    #[test]
    fn sockets_and_shots_are_named_plainly() {
        assert_eq!(socket_name(42), "browser-42.sock");
        assert_eq!(socket_pid("browser-42.sock"), Some(42));
        assert_eq!(socket_pid("daemon-42.sock"), None);
        assert_eq!(socket_pid("browser-x.sock"), None);
        assert_eq!(shot_name("3", 1700), "tab3-1700.png");
        assert_eq!(shot_name("../3", 1), "tab3-1.png");
    }

    #[test]
    fn text_is_cleaned_but_keeps_its_lines() {
        assert_eq!(clean_text("a\u{0}b\nc\td", 10), "ab\nc\td");
        assert_eq!(clean_text("héllo", 2), "hé…");
        assert_eq!(clean_line("  a \n b  ", 10), "a b");
    }
}
