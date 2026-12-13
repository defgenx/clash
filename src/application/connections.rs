//! Everything clash talks to, as one list with one status each — pure.
//!
//! [`status`] turns [`Facts`] (what the config says, what is on disk, what
//! the last checks answered) into the rows Settings → Connections, the
//! first-launch checklist and `clash connections` all show. The facts and
//! the checks are `infrastructure::connections`. Design: `docs/gui.md` →
//! *Connections*.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::application::harness::{self, PluginState};
use crate::domain::entities::AgentKind;

/// How an outside tool is reached (`via`): the one vocabulary for
/// `trackers.*.via` and `chat.*.via`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Reach {
    /// A session posts, with its own tools (an MCP server) or a named skill.
    Agent,
    /// clash posts itself, with an API key or a webhook.
    Clash,
}

impl Reach {
    /// Anything but `clash` is the agent: the default, and what an unknown
    /// value must never turn into a token-spending route.
    pub fn parse(via: &str) -> Self {
        if via.trim().eq_ignore_ascii_case("clash") {
            Self::Clash
        } else {
            Self::Agent
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Not set up.
    Off,
    /// Set up; nothing has checked it.
    Ready,
    /// Checked, or seen working.
    Working,
    /// Set up and not working: `summary` says why.
    Failing,
}

/// One row of the Connections page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub id: &'static str,
    /// `agents` | `code` | `tickets` | `chat` | `models` | `reach` | `hooks`.
    pub group: &'static str,
    pub name: &'static str,
    pub state: State,
    /// One sentence: what is the case.
    pub summary: String,
    /// One sentence: what to do about it, when there is something to do.
    pub fix: Option<String>,
    /// For a tool with a `via` setting.
    pub via: Option<Reach>,
    /// The first-launch checklist asks for it (`false`: offered as optional).
    pub required: bool,
    /// The Test button does something for it.
    pub testable: bool,
    /// Install writes it again (`install_status_hooks`).
    pub installable: bool,
    /// Setup steps while it is not working; empty: the frontend's own.
    pub guide: Vec<String>,
    /// The agent the row is about: its card is drawn from the row, not the page.
    pub agent: Option<&'static str>,
}

/// What a check answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestResult {
    pub ok: bool,
    pub message: String,
    /// The settings it was run against ([`ToolFacts::stamp`] and friends): a
    /// result for other settings says nothing.
    #[serde(skip)]
    pub stamp: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentFact {
    pub kind: AgentKind,
    /// The binary as configured (`general.claude_bin`).
    pub bin: String,
    pub found: bool,
    /// How its status reporting stands; `None`: no row for it.
    pub reporting: Option<Reporting>,
}

/// Where an agent's status reporting stands ([`harness::StatusReport`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reporting {
    /// The file clash hands to each session is there.
    Installed(bool),
    /// A plugin the agent loads itself.
    Plugin(PluginState),
}

/// A tool with a `via` setting: Jira, Linear, Slack, Discord.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolFacts {
    /// Its address is set (Jira's site, Linear's workspace). Always true for
    /// chat, which has none.
    pub configured: bool,
    pub via: String,
    pub skill: String,
    /// What `via = clash` needs is filled in (token, webhook).
    pub credentials: bool,
    /// Why the credentials cannot work as they are (a malformed webhook).
    pub credentials_error: Option<String>,
    /// A hash of the settings above, secrets included, for [`TestResult`].
    pub stamp: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JevFacts {
    pub enabled: bool,
    pub provider: String,
    /// Where the key comes from (`config.toml`, `OPENROUTER_API_KEY`,
    /// `Hermes`…); `None`: no key anywhere.
    pub key_source: Option<String>,
    pub custom_url: bool,
    pub stamp: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteFacts {
    pub enabled: bool,
    pub bind: String,
    /// `Some(addr)` while this process serves it; `None` from a process that
    /// does not run the server (the TUI, the CLI).
    pub listening: Option<String>,
    /// Why the server did not start.
    pub error: Option<String>,
    /// This process runs the server, so `listening`/`error` are the truth.
    pub served_here: bool,
    pub devices: usize,
    /// `off` | `ngrok` | `ssh` | `tailscale` | `cloudflare`.
    pub tunnel: String,
    /// The running tunnel: `off` | `missing` | `starting` | `online` |
    /// `reconnecting` | `error`, with its address and message.
    pub tunnel_state: String,
    pub tunnel_url: Option<String>,
    pub tunnel_error: Option<String>,
    pub ngrok_found: bool,
    pub ngrok_authtoken: bool,
    pub tailscale_found: bool,
    /// Funnel (public) rather than Serve (the tailnet only).
    pub tailscale_funnel: bool,
    pub cloudflared_found: bool,
    /// A named tunnel's token is set; without one it is a quick tunnel.
    pub cloudflare_named: bool,
    pub ssh_host: String,
    /// The domain of `remote.public_url`, when it is a plain `https://name`.
    pub ssh_domain: String,
    pub stamp: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HookFacts {
    /// Seconds since a hook last wrote a status; `None`: never.
    pub last_event_secs: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeeperFacts {
    pub enabled: bool,
    /// Keepers with a `webhook` wake.
    pub webhooks: usize,
}

/// An MCP server Claude Code knows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpServer {
    pub name: String,
    /// `connected` | `needs-auth` | `failed`; `None`: listed, not checked.
    pub state: Option<&'static str>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    pub agents: Vec<AgentFact>,
    pub gh_found: bool,
    /// `workflows.forge`.
    pub forge: String,
    pub jira: ToolFacts,
    pub linear: ToolFacts,
    pub slack: ToolFacts,
    pub discord: ToolFacts,
    pub jev: JevFacts,
    pub remote: RemoteFacts,
    pub hooks: HookFacts,
    pub keepers: KeeperFacts,
    pub mcp: Vec<McpServer>,
    /// `claude mcp list` was run, so `mcp` is complete and carries states.
    pub mcp_checked: bool,
    /// The last check of each connection, by id.
    pub tests: BTreeMap<String, TestResult>,
}

/// The words a server's name must carry to count as a tool's MCP server.
pub fn mcp_keywords(tool: &str) -> &'static [&'static str] {
    match tool {
        "jira" => &["jira", "atlassian"],
        "linear" => &["linear"],
        "slack" => &["slack"],
        "discord" => &["discord"],
        "github" => &["github"],
        _ => &[],
    }
}

/// The MCP servers that reach `tool`, connected ones first.
pub fn mcp_for<'a>(tool: &str, servers: &'a [McpServer]) -> Vec<&'a McpServer> {
    let words = mcp_keywords(tool);
    let mut hits: Vec<&McpServer> = servers
        .iter()
        .filter(|s| {
            let name = s.name.to_ascii_lowercase();
            words.iter().any(|w| name.contains(w))
        })
        .collect();
    hits.sort_by_key(|s| s.state != Some("connected"));
    hits
}

/// The user-scope server names in Claude Code's `~/.claude.json`: the keys
/// of its top-level `mcpServers`. Names only — the values hold commands and
/// tokens, and are never read into anything.
pub fn mcp_names_from_claude_json(json: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    v["mcpServers"]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default()
}

/// `claude mcp list`: one `name: <how it runs> - <state>` line per server.
/// Only the name and the state are kept; the middle can carry a command line.
pub fn parse_mcp_list(out: &str) -> Vec<McpServer> {
    out.lines()
        .filter_map(|line| {
            let (head, state) = line.trim().rsplit_once(" - ")?;
            let (name, _) = head.split_once(": ")?;
            let s = state.to_ascii_lowercase();
            let state = if s.contains("connected") && !s.contains("fail") {
                "connected"
            } else if s.contains("auth") {
                "needs-auth"
            } else {
                "failed"
            };
            Some(McpServer {
                name: name.trim().to_string(),
                state: Some(state),
            })
        })
        .collect()
}

/// `gh auth status`, read: who is signed in where.
pub fn gh_auth_verdict(success: bool, output: &str) -> Result<String, String> {
    let account = output.lines().find_map(|l| {
        let l = l.trim().trim_start_matches(['✓', '-', ' ']);
        let rest = l.strip_prefix("Logged in to ")?;
        let (host, who) = rest
            .split_once(" account ")
            .or_else(|| rest.split_once(" as "))?;
        let who = who.split_whitespace().next()?;
        Some(format!("Signed in to {host} as {who}"))
    });
    match (success, account) {
        (true, Some(line)) => Ok(line),
        (true, None) => Ok("gh is signed in".into()),
        (false, _) => Err("gh is not signed in: run `gh auth login` in a terminal".into()),
    }
}

/// Jira's `/rest/api/2/myself`, read.
pub fn jira_myself_verdict(body: &str) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| "Jira did not answer with an account".to_string())?;
    match v["displayName"].as_str().filter(|n| !n.is_empty()) {
        Some(name) => Ok(format!("Jira answers as {name}")),
        None => Err("Jira did not answer with an account".into()),
    }
}

/// Linear's `{ viewer { name } }`, read.
pub fn linear_viewer_verdict(body: &str) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| "Linear did not answer with an account".to_string())?;
    if let Some(e) = v["errors"][0]["message"].as_str() {
        return Err(format!("Linear refused the key: {e}"));
    }
    match v["data"]["viewer"]["name"]
        .as_str()
        .filter(|n| !n.is_empty())
    {
        Some(name) => Ok(format!("Linear answers as {name}")),
        None => Err("Linear did not answer with an account".into()),
    }
}

/// The request [`linear_viewer_verdict`] reads the answer of.
pub const LINEAR_VIEWER_QUERY: &str = r#"{"query":"{ viewer { name } }"}"#;

/// Is `url` shaped like `kind`'s webhook? Checked without sending: a webhook
/// has no read-only call, so a real test posts a message.
pub fn webhook_shape(kind: &str, url: &str) -> Result<(), String> {
    let url = url.trim();
    let path_after = |prefixes: &[&str]| {
        prefixes
            .iter()
            .find_map(|p| url.strip_prefix(p))
            .is_some_and(|rest| rest.split('/').filter(|s| !s.is_empty()).count() >= 2)
    };
    let ok = match kind {
        "slack" => path_after(&[
            "https://hooks.slack.com/services/",
            "https://hooks.slack.com/triggers/",
            "https://hooks.slack-gov.com/services/",
        ]),
        "discord" => path_after(&[
            "https://discord.com/api/webhooks/",
            "https://discordapp.com/api/webhooks/",
            "https://canary.discord.com/api/webhooks/",
            "https://ptb.discord.com/api/webhooks/",
        ]),
        _ => false,
    };
    if ok {
        Ok(())
    } else if kind == "slack" {
        Err("not a Slack incoming webhook (https://hooks.slack.com/services/…)".into())
    } else {
        Err("not a Discord webhook (https://discord.com/api/webhooks/…)".into())
    }
}

fn row(id: &'static str, group: &'static str, name: &'static str) -> Connection {
    Connection {
        id,
        group,
        name,
        state: State::Off,
        summary: String::new(),
        fix: None,
        via: None,
        required: false,
        testable: false,
        installable: false,
        guide: Vec::new(),
        agent: None,
    }
}

impl Connection {
    fn is(mut self, state: State, summary: impl Into<String>) -> Self {
        self.state = state;
        self.summary = summary.into();
        self
    }
    fn fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }
    fn testable(mut self) -> Self {
        self.testable = true;
        self
    }
    fn required(mut self) -> Self {
        self.required = true;
        self
    }
    /// The last check's answer wins while it is about these settings — on a
    /// row that is set up at all.
    fn tested(mut self, tests: &BTreeMap<String, TestResult>, stamp: u64) -> Self {
        if self.state == State::Off {
            return self;
        }
        if let Some(t) = tests.get(self.id).filter(|t| t.stamp == stamp) {
            self.state = if t.ok { State::Working } else { State::Failing };
            self.summary = t.message.clone();
        }
        self
    }
}

fn names(servers: &[&McpServer]) -> String {
    servers
        .iter()
        .map(|s| s.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// A tool reached through `via`. `label` is its name in a sentence; `needs`
/// what `via = clash` wants filled in; `unconfigured` the sentence for a
/// tracker with no address.
fn tool(
    base: Connection,
    label: &str,
    t: &ToolFacts,
    f: &Facts,
    needs: &str,
    unconfigured: Option<&str>,
) -> Connection {
    let via = Reach::parse(&t.via);
    let mut c = base.testable();
    c.via = Some(via);
    if let (false, Some(why)) = (t.configured, unconfigured) {
        return c.is(State::Off, why);
    }
    let c = match via {
        Reach::Clash => match (&t.credentials_error, t.credentials) {
            (Some(e), _) => c
                .is(State::Failing, format!("clash posts itself, but {e}."))
                .fix(format!("Paste {needs} again.")),
            (None, false) => c
                .is(
                    State::Failing,
                    format!("clash posts itself, but {needs} is missing."),
                )
                .fix(format!(
                    "Fill in {needs}, or reach {label} through the agent."
                )),
            (None, true) => c.is(State::Ready, format!("clash posts itself, with {needs}.")),
        },
        Reach::Agent => {
            let servers = mcp_for(c.id, &f.mcp);
            let skill = t.skill.trim();
            match servers.first() {
                Some(s) if s.state == Some("connected") => c.is(
                    State::Working,
                    format!(
                        "A session posts, through Claude Code's {} MCP server.",
                        s.name
                    ),
                ),
                Some(s) if s.state.is_some() => c
                    .is(
                        State::Failing,
                        format!(
                            "Claude Code's {} MCP server {}.",
                            s.name,
                            if s.state == Some("needs-auth") {
                                "needs you to sign in"
                            } else {
                                "does not connect"
                            }
                        ),
                    )
                    .fix("Type /mcp in a Claude Code session and sign in to it."),
                Some(_) => c.is(
                    State::Ready,
                    format!(
                        "A session posts, with its own tools: Claude Code lists {}.",
                        names(&servers)
                    ),
                ),
                None if !skill.is_empty() => c.is(
                    State::Ready,
                    format!("A session posts, with the {skill} skill."),
                ),
                None if unconfigured.is_some() => c
                    .is(
                        State::Ready,
                        format!(
                            "Keys are linked. To post, a session uses its own tools: {} MCP \
                             server.",
                            if f.mcp_checked {
                                format!("Claude Code has no {label}")
                            } else {
                                format!("clash has not seen a {label}")
                            }
                        ),
                    )
                    .fix(format!(
                        "Add a {label} MCP server to Claude Code, name a skill, or let clash \
                         post itself."
                    )),
                None => c
                    .is(
                        State::Off,
                        format!(
                            "Nothing reaches {label} yet: {} MCP server, no skill is named \
                             and no webhook is set.",
                            if f.mcp_checked {
                                format!("Claude Code has no {label}")
                            } else {
                                format!("clash has not seen a {label}")
                            }
                        ),
                    )
                    .fix(format!(
                        "Add a {label} MCP server to Claude Code, name a skill, or let clash \
                         post with a webhook."
                    )),
            }
        }
    };
    // An MCP server seen connected is already an answer; a check of the
    // clash route replaces the summary.
    if via == Reach::Clash {
        c.tested(&f.tests, t.stamp)
    } else {
        c
    }
}

/// The agent every first launch needs; the others are optional.
fn required(kind: AgentKind) -> bool {
    kind == AgentKind::default()
}

/// The row for how an agent's sessions report their status.
fn reporting_row(a: &AgentFact, h: &HookFacts) -> Option<Connection> {
    let how = harness::of(a.kind).status_report()?;
    let label = harness::of(a.kind).label();
    let mut r = row(how.row, "hooks", how.name);
    r.guide = how.guide.iter().map(|g| g.to_string()).collect();
    r.agent = Some(a.kind.as_str());
    r.required = required(a.kind);
    Some(match a.reporting? {
        Reporting::Installed(false) | Reporting::Plugin(PluginState::Absent) => {
            r.installable = true;
            r.is(
                State::Failing,
                format!("Not installed: {label} sessions will not report their status."),
            )
            .fix("Press Install.")
        }
        Reporting::Installed(true) => {
            r.installable = true;
            if !r.required {
                r.is(
                    State::Working,
                    format!("Installed. clash loads it into every {label} session."),
                )
            } else if let Some(s) = h.last_event_secs {
                r.is(
                    State::Working,
                    format!(
                        "Installed. A session last reported {}.",
                        crate::application::time_words::ago(i64::try_from(s).unwrap_or(i64::MAX))
                    ),
                )
            } else {
                r.is(
                    State::Ready,
                    "Installed. No session has reported yet: start one.",
                )
            }
        }
        Reporting::Plugin(PluginState::On) => r.is(State::Working, format!("Enabled in {label}.")),
        Reporting::Plugin(PluginState::Disabled) => {
            let r = r.is(
                State::Off,
                format!("You disabled it in {label}: its sessions report no status."),
            );
            match how.enable {
                Some(cmd) => r.fix(format!("Run `{cmd}` to turn it back on.")),
                None => r,
            }
        }
        Reporting::Plugin(PluginState::Unset) => {
            let r = r.is(State::Ready, "Installed. clash enables it at startup.");
            match how.enable {
                Some(cmd) => r.fix(format!("If it stays off, run `{cmd}`.")),
                None => r,
            }
        }
    })
}

/// Every connection, in the order the page shows them.
pub fn status(f: &Facts) -> Vec<Connection> {
    let mut out = Vec::new();

    // ── Agents ──
    for a in &f.agents {
        let h = harness::of(a.kind);
        let mut base = row(a.kind.as_str(), "agents", h.label());
        base.guide = h.setup_guide();
        base.agent = Some(a.kind.as_str());
        base.required = required(a.kind);
        out.push(if a.found {
            base.is(State::Working, format!("`{}` is installed.", a.bin))
        } else if base.required {
            let fix = match h.install_command() {
                Some(cmd) => format!("Install {} ({cmd}), or name its binary.", h.label()),
                None => format!("Install {}, or name its binary.", h.label()),
            };
            base.is(State::Off, format!("`{}` was not found.", a.bin))
                .fix(fix)
        } else {
            base.is(State::Off, format!("`{}` was not found. Optional.", a.bin))
        });
    }

    // ── Code hosting ──
    let gh = row("github", "code", "GitHub").testable().required();
    out.push(if f.forge == "none" {
        gh.is(
            State::Off,
            "Pull-request features are turned off (workflows.forge = none).",
        )
    } else if !f.gh_found {
        gh.is(State::Off, "The `gh` command was not found.")
            .fix("Install it (brew install gh), then run `gh auth login`.")
    } else {
        gh.is(
            State::Ready,
            "`gh` is installed. Test checks that you are signed in.",
        )
        .tested(&f.tests, 0)
    });

    // ── Tickets ──
    out.push(tool(
        row("jira", "tickets", "Jira"),
        "Jira",
        &f.jira,
        f,
        "the email and API token",
        Some("No site: Jira keys are not linked and nothing posts there."),
    ));
    out.push(tool(
        row("linear", "tickets", "Linear"),
        "Linear",
        &f.linear,
        f,
        "the API key",
        Some("No workspace: Linear keys are not linked and nothing posts there."),
    ));

    // ── Chat ──
    out.push(tool(
        row("slack", "chat", "Slack"),
        "Slack",
        &f.slack,
        f,
        "the webhook",
        None,
    ));
    out.push(tool(
        row("discord", "chat", "Discord"),
        "Discord",
        &f.discord,
        f,
        "the webhook",
        None,
    ));

    // ── Models ──
    let jev = row("jev", "models", "Jev (OpenRouter)").testable();
    out.push(if !f.jev.enabled {
        jev.is(
            State::Off,
            "Off. Jev advises workflows once you turn it on.",
        )
    } else if f.jev.provider == "custom" && !f.jev.custom_url {
        jev.is(
            State::Failing,
            "A custom endpoint is chosen, but no URL is set.",
        )
        .fix("Fill in the endpoint URL under Advanced.")
    } else {
        match &f.jev.key_source {
            None if f.jev.provider != "custom" => jev
                .is(State::Failing, "No OpenRouter API key was found.")
                .fix("Paste a key from openrouter.ai/keys, or set OPENROUTER_API_KEY."),
            None => jev.is(State::Ready, "A custom endpoint, sent without a key."),
            Some(src) => jev.is(State::Ready, format!("The API key comes from {src}.")),
        }
        .tested(&f.tests, f.jev.stamp)
    });

    // ── Reach this clash ──
    let r = &f.remote;
    let remote = row("remote", "reach", "Remote page");
    out.push(if !r.enabled {
        remote.is(
            State::Off,
            "Off. Your phone, or another clash, can follow this one once it is on.",
        )
    } else if let Some(e) = &r.error {
        remote
            .is(State::Failing, format!("Not serving: {e}"))
            .fix("Pick another address under Remote access.")
    } else if let Some(addr) = &r.listening {
        remote.is(
            State::Working,
            format!(
                "Serving on {addr} · {} paired.",
                match r.devices {
                    0 => "no device".into(),
                    1 => "1 device".into(),
                    n => format!("{n} devices"),
                }
            ),
        )
    } else if r.served_here {
        remote.is(State::Ready, format!("Starting on {}.", r.bind))
    } else {
        remote.is(
            State::Ready,
            format!("On: the desktop app serves it on {}.", r.bind),
        )
    });

    let tunnel = |c: Connection, what: &str| match r.tunnel_state.as_str() {
        _ if !r.enabled => c
            .is(State::Ready, "Starts with the remote page, which is off.")
            .fix("Turn on “Serve the remote page”."),
        "online" => c.is(
            State::Working,
            format!(
                "Connected: {}.",
                r.tunnel_url.as_deref().unwrap_or("the tunnel is up")
            ),
        ),
        "starting" => c.is(State::Ready, "Connecting…"),
        "reconnecting" => c.is(
            State::Failing,
            r.tunnel_error
                .clone()
                .unwrap_or_else(|| format!("{what} lost its connection and is retrying.")),
        ),
        "missing" => c
            .is(State::Failing, format!("{what} is not installed."))
            .fix(format!(
                "Install {what}, or name its binary under Advanced."
            )),
        "error" => c.is(
            State::Failing,
            r.tunnel_error
                .clone()
                .unwrap_or_else(|| format!("{what} stopped.")),
        ),
        _ if r.served_here => c.is(State::Ready, "Waiting for the remote page to serve."),
        _ => c.is(State::Ready, "On: the desktop app runs it."),
    };
    let ts = row("tailscale", "reach", "Tailscale");
    out.push(if r.tunnel == "tailscale" {
        let mut c = tunnel(ts, "Tailscale");
        if c.state == State::Working {
            c.summary.push_str(if r.tailscale_funnel {
                " Public, through Funnel."
            } else {
                " Your tailnet only."
            });
        }
        c
    } else {
        ts.is(
            State::Off,
            if r.tailscale_found {
                "Off. Tailscale is installed: your devices on the tailnet could reach this clash."
            } else {
                "Off. Tailscale is not installed."
            },
        )
    });
    let cf = row("cloudflare", "reach", "Cloudflare Tunnel");
    out.push(if r.tunnel == "cloudflare" {
        tunnel(cf, "cloudflared")
    } else {
        cf.is(
            State::Off,
            match (r.cloudflared_found, r.cloudflare_named) {
                (false, _) => "Off. cloudflared is not installed.",
                (true, false) => "Off. cloudflared is installed: a quick tunnel needs no account.",
                (true, true) => "Off. cloudflared is installed, with a named tunnel's token.",
            },
        )
    });
    let ngrok = row("ngrok", "reach", "ngrok tunnel");
    out.push(if r.tunnel == "ngrok" {
        tunnel(ngrok, "ngrok")
    } else {
        ngrok.is(
            State::Off,
            match (r.ngrok_found, r.ngrok_authtoken) {
                (false, _) => "Off. ngrok is not installed.",
                (true, false) => "Off. ngrok is installed, without an authtoken yet.",
                (true, true) => "Off. ngrok is installed and has an authtoken.",
            },
        )
    });
    let ssh = row("ssh", "reach", "Your own server").testable();
    out.push(if r.tunnel != "ssh" {
        ssh.is(
            State::Off,
            "Off. A server and a domain of yours can serve this clash, like ngrok does.",
        )
    } else if r.ssh_host.is_empty() || r.ssh_domain.is_empty() {
        ssh.is(State::Failing, "Needs your server and your domain.")
            .fix("Fill in both fields.")
    } else {
        tunnel(ssh, "ssh")
    });

    // ── Agent hooks & tools ──
    let h = &f.hooks;
    for a in &f.agents {
        if let Some(r) = reporting_row(a, h) {
            out.push(r);
        }
    }
    let k = &f.keepers;
    let hook = row("keeper-webhooks", "hooks", "Keeper webhooks");
    out.push(if !k.enabled {
        hook.is(State::Off, "Off. Keepers are turned off.")
    } else if k.webhooks == 0 {
        hook.is(
            State::Off,
            "No keeper has a webhook wake. Add one in a keeper's editor.",
        )
    } else if r.listening.is_some() || (r.enabled && !r.served_here) {
        hook.is(
            State::Working,
            format!(
                "{} can be called from outside, through the remote page's address.",
                match k.webhooks {
                    1 => "1 keeper".into(),
                    n => format!("{n} keepers"),
                }
            ),
        )
    } else {
        hook.is(
            State::Failing,
            "A keeper has a webhook wake, but the remote page that receives it is off.",
        )
        .fix("Turn on “Serve the remote page”.")
    });
    let mcp = row("mcp", "hooks", "Claude Code's MCP servers").testable();
    out.push(if f.mcp.is_empty() {
        mcp.is(
            if f.mcp_checked {
                State::Off
            } else {
                State::Ready
            },
            if f.mcp_checked {
                "Claude Code has no MCP server."
            } else {
                "Not listed yet. Test asks Claude Code for its servers."
            },
        )
    } else {
        let bad = f
            .mcp
            .iter()
            .filter(|s| s.state.is_some_and(|x| x != "connected"))
            .count();
        let n = f.mcp.len();
        let servers = if n == 1 {
            "1 server".to_string()
        } else {
            format!("{n} servers")
        };
        match (f.mcp_checked, bad) {
            (false, _) => mcp.is(
                State::Ready,
                format!("{servers} listed. Test checks that they connect."),
            ),
            (true, 0) => mcp.is(State::Working, format!("{servers}, all connected.")),
            (true, b) => mcp
                .is(State::Failing, format!("{b} of {servers} do not connect."))
                .fix("Type /mcp in a Claude Code session to sign in or see why."),
        }
    });
    out
}

/// One connection of [`status`], by id.
pub fn find<'a>(rows: &'a [Connection], id: &str) -> Option<&'a Connection> {
    rows.iter().find(|c| c.id == id)
}

/// `clash connections`: the list as text, one group per block.
pub fn render_text(rows: &[Connection]) -> String {
    let title = |g: &str| match g {
        "agents" => "Agents",
        "code" => "Code hosting",
        "tickets" => "Tickets",
        "chat" => "Chat",
        "models" => "Models",
        "reach" => "Reach this clash",
        _ => "Agent hooks & tools",
    };
    let mut out = String::new();
    let mut group = "";
    for c in rows {
        if c.group != group {
            group = c.group;
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(title(group));
            out.push('\n');
        }
        let mark = match c.state {
            State::Off => "–",
            State::Ready => "○",
            State::Working => "✓",
            State::Failing => "✕",
        };
        out.push_str(&format!("  {mark} {:<26} {}\n", c.name, c.summary));
        if let Some(fix) = &c.fix {
            out.push_str(&format!("    {:<26} → {fix}\n", ""));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts {
            agents: vec![
                AgentFact {
                    kind: AgentKind::Claude,
                    bin: "claude".into(),
                    found: true,
                    reporting: Some(Reporting::Installed(true)),
                },
                AgentFact {
                    kind: AgentKind::Omp,
                    bin: "omp".into(),
                    found: false,
                    reporting: None,
                },
            ],
            gh_found: true,
            forge: "auto".into(),
            slack: ToolFacts {
                configured: true,
                via: "agent".into(),
                ..ToolFacts::default()
            },
            discord: ToolFacts {
                configured: true,
                via: "agent".into(),
                ..ToolFacts::default()
            },
            remote: RemoteFacts {
                tunnel: "off".into(),
                tunnel_state: "off".into(),
                bind: "127.0.0.1:7878".into(),
                served_here: true,
                ..RemoteFacts::default()
            },
            ..Facts::default()
        }
    }

    fn get(f: &Facts, id: &str) -> Connection {
        find(&status(f), id)
            .unwrap_or_else(|| panic!("no {id}"))
            .clone()
    }

    fn server(name: &str, state: Option<&'static str>) -> McpServer {
        McpServer {
            name: name.into(),
            state,
        }
    }

    #[test]
    fn via_is_the_agent_unless_it_says_clash() {
        assert_eq!(Reach::parse("clash"), Reach::Clash);
        assert_eq!(Reach::parse(" Clash "), Reach::Clash);
        for other in ["agent", "", "webhook", "CLASHES"] {
            assert_eq!(Reach::parse(other), Reach::Agent, "{other}");
        }
    }

    #[test]
    fn a_fresh_install_says_what_is_there_and_what_is_not() {
        let f = facts();
        let rows = status(&f);
        let ids: Vec<&str> = rows.iter().map(|c| c.id).collect();
        assert_eq!(
            ids,
            [
                "claude",
                "omp",
                "github",
                "jira",
                "linear",
                "slack",
                "discord",
                "jev",
                "remote",
                "tailscale",
                "cloudflare",
                "ngrok",
                "ssh",
                "claude-hooks",
                "keeper-webhooks",
                "mcp"
            ]
        );
        assert_eq!(get(&f, "claude").state, State::Working);
        assert_eq!(get(&f, "omp").state, State::Off);
        assert!(get(&f, "omp").fix.is_none(), "optional agents ask nothing");
        assert_eq!(get(&f, "github").state, State::Ready);
        for off in [
            "jira",
            "linear",
            "slack",
            "discord",
            "jev",
            "remote",
            "tailscale",
            "cloudflare",
            "ngrok",
            "ssh",
        ] {
            assert_eq!(get(&f, off).state, State::Off, "{off}");
        }
        assert_eq!(get(&f, "claude-hooks").state, State::Ready);
        let required: Vec<&str> = rows.iter().filter(|c| c.required).map(|c| c.id).collect();
        assert_eq!(required, ["claude", "github", "claude-hooks"]);
        // Every row says something, and a failing one says what to do.
        for c in &rows {
            assert!(!c.summary.is_empty(), "{}", c.id);
            assert!(c.state != State::Failing || c.fix.is_some(), "{}", c.id);
        }
    }

    #[test]
    fn a_missing_claude_or_gh_names_the_install() {
        let mut f = facts();
        f.agents[0].found = false;
        f.gh_found = false;
        assert!(get(&f, "claude").fix.unwrap().contains("npm install"));
        let gh = get(&f, "github");
        assert_eq!(gh.state, State::Off);
        assert!(gh.fix.unwrap().contains("gh auth login"));
        f.forge = "none".into();
        assert!(get(&f, "github").summary.contains("turned off"));
    }

    #[test]
    fn a_check_answers_for_the_settings_it_ran_against() {
        let mut f = facts();
        f.tests.insert(
            "github".into(),
            TestResult {
                ok: true,
                message: "Signed in to github.com as octo".into(),
                stamp: 0,
            },
        );
        let gh = get(&f, "github");
        assert_eq!(
            (gh.state, gh.summary.as_str()),
            (State::Working, "Signed in to github.com as octo")
        );

        f.jira = ToolFacts {
            configured: true,
            via: "clash".into(),
            credentials: true,
            stamp: 7,
            ..ToolFacts::default()
        };
        f.tests.insert(
            "jira".into(),
            TestResult {
                ok: false,
                message: "Jira refused the token".into(),
                stamp: 7,
            },
        );
        assert_eq!(get(&f, "jira").state, State::Failing);
        f.jira.stamp = 8;
        let jira = get(&f, "jira");
        assert_eq!(
            jira.state,
            State::Ready,
            "the token changed: the old answer is void"
        );
        assert!(jira.summary.contains("clash posts itself"));
    }

    #[test]
    fn choosing_clash_without_credentials_fails_and_never_falls_back() {
        let mut f = facts();
        f.linear = ToolFacts {
            configured: true,
            via: "clash".into(),
            ..ToolFacts::default()
        };
        let l = get(&f, "linear");
        assert_eq!(l.state, State::Failing);
        assert_eq!(l.via, Some(Reach::Clash));
        assert!(
            l.summary.contains("the API key is missing"),
            "{}",
            l.summary
        );
        f.slack = ToolFacts {
            configured: true,
            via: "clash".into(),
            credentials: true,
            credentials_error: Some("the URL is not a Slack incoming webhook".into()),
            ..ToolFacts::default()
        };
        assert_eq!(get(&f, "slack").state, State::Failing);
    }

    #[test]
    fn the_agent_route_reads_claude_codes_mcp_servers() {
        let mut f = facts();
        f.jira = ToolFacts {
            configured: true,
            via: "agent".into(),
            ..ToolFacts::default()
        };
        let none = get(&f, "jira");
        assert_eq!(none.state, State::Ready, "keys link without any tool");
        assert!(
            none.summary
                .contains("clash has not seen a Jira MCP server"),
            "{}",
            none.summary
        );
        f.mcp_checked = true;
        assert!(get(&f, "jira")
            .summary
            .contains("Claude Code has no Jira MCP server"));

        f.mcp = vec![server("plugin:org:atlassian", None)];
        assert!(get(&f, "jira")
            .summary
            .contains("lists plugin:org:atlassian"));
        f.mcp = vec![
            server("atlassian", Some("needs-auth")),
            server("claude.ai Slack", Some("connected")),
        ];
        let auth = get(&f, "jira");
        assert_eq!(auth.state, State::Failing);
        assert!(auth.fix.unwrap().contains("/mcp"));
        let slack = get(&f, "slack");
        assert_eq!(slack.state, State::Working);
        assert!(slack.summary.contains("claude.ai Slack"));

        // Chat with nothing behind it is not "set up".
        let discord = get(&f, "discord");
        assert_eq!(discord.state, State::Off);
        f.discord.skill = "org:discord-post".into();
        let named = get(&f, "discord");
        assert_eq!(named.state, State::Ready);
        assert!(named.summary.contains("org:discord-post"));
    }

    #[test]
    fn mcp_servers_match_by_name_connected_first() {
        let servers = [
            server("jira-old", Some("failed")),
            server("Atlassian", Some("connected")),
            server("linear", None),
        ];
        let hits = mcp_for("jira", &servers);
        assert_eq!(names(&hits), "Atlassian, jira-old");
        assert_eq!(names(&mcp_for("linear", &servers)), "linear");
        assert!(mcp_for("slack", &servers).is_empty());
        assert!(mcp_for("unknown", &servers).is_empty());
    }

    #[test]
    fn claude_json_gives_names_and_nothing_else() {
        let json = r#"{"mcpServers":{"atlassian":{"command":"npx","env":{"TOKEN":"s3cret"}},"linear":{"url":"https://x"}},"projects":{"/p":{"mcpServers":{"local":{}}}}}"#;
        assert_eq!(mcp_names_from_claude_json(json), ["atlassian", "linear"]);
        assert!(mcp_names_from_claude_json("{}").is_empty());
        assert!(mcp_names_from_claude_json("not json").is_empty());
    }

    #[test]
    fn mcp_list_keeps_names_and_states_only() {
        let out = "Checking MCP server health...\n\n\
            plugin:org:atlassian: https://mcp.atlassian.com/v1/sse (SSE) - ! Needs authentication\n\
            claude.ai Slack: https://mcp.slack.com/mcp - ✓ Connected\n\
            ctx: npx -y @up/ctx --key s3cret - ✓ Connected\n\
            broken: /bin/nope - ✗ Failed to connect\n";
        let got = parse_mcp_list(out);
        assert_eq!(
            got,
            [
                server("plugin:org:atlassian", Some("needs-auth")),
                server("claude.ai Slack", Some("connected")),
                server("ctx", Some("connected")),
                server("broken", Some("failed")),
            ]
        );
        assert!(!format!("{got:?}").contains("s3cret"));
        assert!(parse_mcp_list("No MCP servers configured.").is_empty());
    }

    #[test]
    fn check_answers_read_as_sentences() {
        let gh = "github.com\n  ✓ Logged in to github.com account octo (keyring)\n  - Active account: true\n";
        assert_eq!(
            gh_auth_verdict(true, gh).unwrap(),
            "Signed in to github.com as octo"
        );
        assert_eq!(
            gh_auth_verdict(true, "✓ Logged in to ghe.acme.com as octo (oauth_token)").unwrap(),
            "Signed in to ghe.acme.com as octo"
        );
        assert!(
            gh_auth_verdict(false, "You are not logged into any GitHub hosts.")
                .unwrap_err()
                .contains("gh auth login")
        );
        assert_eq!(
            jira_myself_verdict(r#"{"displayName":"Ada L","emailAddress":"a@b.c"}"#).unwrap(),
            "Jira answers as Ada L"
        );
        assert!(jira_myself_verdict("<html>login</html>").is_err());
        assert_eq!(
            linear_viewer_verdict(r#"{"data":{"viewer":{"name":"Ada"}}}"#).unwrap(),
            "Linear answers as Ada"
        );
        assert!(
            linear_viewer_verdict(r#"{"errors":[{"message":"Authentication required"}]}"#)
                .unwrap_err()
                .contains("Authentication required")
        );
        assert!(serde_json::from_str::<serde_json::Value>(LINEAR_VIEWER_QUERY).is_ok());
    }

    #[test]
    fn a_webhook_is_judged_by_its_shape() {
        assert!(webhook_shape("slack", "https://hooks.slack.com/services/T0/B0/xyz").is_ok());
        assert!(webhook_shape("discord", " https://discord.com/api/webhooks/123/abc ").is_ok());
        for (kind, bad) in [
            ("slack", "https://hooks.slack.com/services/"),
            ("slack", "https://example.com/hook"),
            ("slack", "https://discord.com/api/webhooks/1/a"),
            ("discord", "https://discord.com/channels/1/2"),
            ("discord", "http://discord.com/api/webhooks/1/a"),
            ("teams", "https://hooks.slack.com/services/T/B/x"),
        ] {
            assert!(webhook_shape(kind, bad).is_err(), "{kind} {bad}");
        }
    }

    #[test]
    fn the_remote_page_and_its_tunnels_say_what_they_are_doing() {
        let mut f = facts();
        f.remote.enabled = true;
        assert_eq!(get(&f, "remote").state, State::Ready);
        f.remote.listening = Some("127.0.0.1:7878".into());
        f.remote.devices = 2;
        let r = get(&f, "remote");
        assert_eq!(r.state, State::Working);
        assert!(r.summary.contains("2 devices"));
        f.remote.error = Some("address in use".into());
        assert_eq!(get(&f, "remote").state, State::Failing);
        f.remote.error = None;

        f.remote.tunnel = "ssh".into();
        let needs = get(&f, "ssh");
        assert_eq!(needs.state, State::Failing);
        assert!(needs.summary.contains("your server and your domain"));
        f.remote.ssh_host = "vps".into();
        f.remote.ssh_domain = "clash.example.com".into();
        f.remote.tunnel_state = "online".into();
        f.remote.tunnel_url = Some("https://clash.example.com".into());
        let on = get(&f, "ssh");
        assert_eq!(on.state, State::Working);
        assert!(on.summary.contains("https://clash.example.com"));
        assert_eq!(get(&f, "ngrok").state, State::Off, "one tunnel at a time");
        f.remote.tunnel_state = "reconnecting".into();
        f.remote.tunnel_error = Some("Reconnecting in 8 s: Broken pipe".into());
        let re = get(&f, "ssh");
        assert_eq!(
            (re.state, re.summary.as_str()),
            (State::Failing, "Reconnecting in 8 s: Broken pipe")
        );

        f.remote.tunnel = "ngrok".into();
        f.remote.tunnel_state = "missing".into();
        let missing = get(&f, "ngrok");
        assert_eq!(missing.state, State::Failing);
        assert!(missing.fix.unwrap().contains("Install ngrok"));

        // From a process that does not run the server.
        f.remote.served_here = false;
        f.remote.listening = None;
        f.remote.tunnel_state = "off".into();
        assert!(get(&f, "remote").summary.contains("desktop app"));
        assert!(get(&f, "ngrok").summary.contains("desktop app"));
    }

    #[test]
    fn tailscale_and_cloudflare_say_what_they_are_doing() {
        let mut f = facts();
        f.remote.enabled = true;
        f.remote.tailscale_found = true;
        assert!(get(&f, "tailscale").summary.contains("installed"));
        f.remote.tunnel = "tailscale".into();
        f.remote.tunnel_state = "error".into();
        f.remote.tunnel_error = Some("HTTPS certificates are off in your tailnet".into());
        let ts = get(&f, "tailscale");
        assert_eq!(ts.state, State::Failing);
        assert!(ts.summary.contains("HTTPS certificates"));
        assert_eq!(
            get(&f, "cloudflare").state,
            State::Off,
            "one tunnel at a time"
        );
        f.remote.tunnel_state = "online".into();
        f.remote.tunnel_url = Some("https://mac.tail1.ts.net".into());
        assert!(get(&f, "tailscale").summary.ends_with("Your tailnet only."));
        f.remote.tailscale_funnel = true;
        assert!(get(&f, "tailscale")
            .summary
            .ends_with("Public, through Funnel."));

        f.remote.tunnel = "cloudflare".into();
        f.remote.tunnel_state = "online".into();
        f.remote.tunnel_error = None;
        f.remote.tunnel_url = Some("https://a-b-c.trycloudflare.com".into());
        let cf = get(&f, "cloudflare");
        assert_eq!(cf.state, State::Working);
        assert!(cf.summary.contains("trycloudflare.com"));
        f.remote.tunnel_state = "missing".into();
        assert!(get(&f, "cloudflare")
            .fix
            .unwrap()
            .contains("Install cloudflared"));
    }

    #[test]
    fn hooks_say_whether_a_session_ever_reported() {
        let mut f = facts();
        f.hooks.last_event_secs = Some(240);
        let h = get(&f, "claude-hooks");
        assert_eq!(h.state, State::Working);
        assert!(h.summary.contains("4 min ago"), "{}", h.summary);
        assert!(h.installable && h.required);
        f.agents[0].reporting = Some(Reporting::Installed(false));
        let h = get(&f, "claude-hooks");
        assert_eq!(h.state, State::Failing);
        assert!(h.installable, "a missing hook offers Install");

        f.agents.push(AgentFact {
            kind: AgentKind::Hermes,
            bin: "hermes".into(),
            found: true,
            reporting: Some(Reporting::Plugin(PluginState::Disabled)),
        });
        let p = get(&f, "hermes-plugin");
        assert_eq!(p.state, State::Off);
        assert!(!p.installable && !p.required);
        assert!(p
            .fix
            .unwrap()
            .contains("`hermes plugins enable clash-status`"));
        f.agents[1].reporting = Some(Reporting::Installed(false));
        let o = get(&f, "omp-hooks");
        assert_eq!(o.state, State::Failing);
        assert!(o.summary.contains("OMP sessions"), "{}", o.summary);
    }

    #[test]
    fn each_agent_brings_its_rows_and_their_guides() {
        let mut f = facts();
        f.agents = harness::ALL
            .iter()
            .map(|&kind| AgentFact {
                kind,
                bin: kind.as_str().into(),
                found: false,
                reporting: Some(Reporting::Installed(false)),
            })
            .collect();
        let rows = status(&f);
        for h in harness::all() {
            let a = find(&rows, h.kind().as_str()).expect("an agent row per harness");
            assert_eq!(a.group, "agents");
            assert_eq!(a.name, h.label());
            assert!(!a.guide.is_empty(), "{} has setup steps", h.label());
            assert_eq!(a.required, h.kind() == AgentKind::default());
            assert_eq!(a.agent, Some(h.kind().as_str()));
            if let Some(report) = h.status_report() {
                let r = find(&rows, report.row).expect("its status row");
                assert_eq!(r.group, "hooks");
                assert_eq!(r.guide.len(), report.guide.len());
                assert_eq!(r.agent, Some(h.kind().as_str()));
            }
        }
        assert!(get(&f, "claude").guide[0].contains("npm install"));
    }

    #[test]
    fn a_keeper_webhook_needs_the_remote_page() {
        let mut f = facts();
        f.keepers = KeeperFacts {
            enabled: true,
            webhooks: 1,
        };
        let off = get(&f, "keeper-webhooks");
        assert_eq!(off.state, State::Failing);
        assert!(off.fix.unwrap().contains("Serve the remote page"));
        f.remote.enabled = true;
        f.remote.listening = Some("127.0.0.1:7878".into());
        assert_eq!(get(&f, "keeper-webhooks").state, State::Working);
        f.keepers.webhooks = 0;
        assert_eq!(get(&f, "keeper-webhooks").state, State::Off);
    }

    #[test]
    fn jev_needs_a_key_or_a_custom_endpoint() {
        let mut f = facts();
        f.jev = JevFacts {
            enabled: true,
            provider: "openrouter".into(),
            ..JevFacts::default()
        };
        assert_eq!(get(&f, "jev").state, State::Failing);
        f.jev.key_source = Some("Hermes".into());
        assert!(get(&f, "jev").summary.contains("Hermes"));
        f.jev.provider = "custom".into();
        assert_eq!(get(&f, "jev").state, State::Failing, "no URL");
        f.jev.custom_url = true;
        assert_eq!(get(&f, "jev").state, State::Ready);
    }

    #[test]
    fn the_text_list_groups_and_marks() {
        let mut f = facts();
        f.gh_found = false;
        let text = render_text(&status(&f));
        assert!(text.starts_with("Agents\n  ✓ Claude Code"), "{text}");
        assert!(text.contains("\nCode hosting\n  – GitHub"), "{text}");
        assert!(text.contains("→ Install it (brew install gh)"), "{text}");
        assert!(text.contains("\nAgent hooks & tools\n"), "{text}");
    }
}
