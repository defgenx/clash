//! Browser tools for every agent CLI, pure half. An agent gets them as an
//! MCP server, and Settings picks which, per agent CLI: clash's own
//! (`clash browser mcp` — no Claude Code, account or extension) or Claude in
//! Chrome (Claude Code's `claude --claude-in-chrome-mcp`, which needs Claude
//! Code and the extension). How a CLI lists a server is its `Runtime`'s;
//! this holds the choice, the plan to reach it, and the `mcp.json` edits.
//! Contract: `docs/gui.md` → *Browser tools in every agent*.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::application::browser_mcp;

/// Claude in Chrome's server name in every CLI's config.
pub const CLAUDE_IN_CHROME: &str = "claude-in-chrome";
/// The flag that makes `claude` serve the Claude in Chrome tools over stdio.
pub const CLAUDE_IN_CHROME_FLAG: &str = "--claude-in-chrome-mcp";

/// One MCP server entry: a name and the command an agent CLI runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServer {
    pub name: &'static str,
    pub command: String,
    pub args: Vec<String>,
}

/// clash's own browser tools, served by the `clash` CLI at `clash`.
pub fn clash_server(clash: &str) -> McpServer {
    McpServer {
        name: browser_mcp::SERVER,
        command: clash.to_string(),
        args: browser_mcp::ARGS.iter().map(|a| a.to_string()).collect(),
    }
}

/// Claude in Chrome, served by Claude Code's binary at `claude`.
pub fn claude_in_chrome_server(claude: &str) -> McpServer {
    McpServer {
        name: CLAUDE_IN_CHROME,
        command: claude.to_string(),
        args: vec![CLAUDE_IN_CHROME_FLAG.to_string()],
    }
}

/// How one server stands in one agent CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum McpState {
    /// The CLI has it itself (Claude in Chrome in Claude Code).
    Builtin,
    /// Listed in the CLI's MCP servers.
    Added,
    /// The CLI takes MCP servers; this one is not listed.
    Missing,
    /// It cannot have it here, and why.
    Unavailable { reason: String },
}

impl McpState {
    fn on(&self) -> bool {
        matches!(self, McpState::Builtin | McpState::Added)
    }
}

/// Which browser tools an agent CLI's sessions have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Choice {
    Off,
    Clash,
    ClaudeInChrome,
    /// Both listed (only what a human did by hand; Settings picks one).
    Both,
}

impl Choice {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "off" => Some(Choice::Off),
            "clash" => Some(Choice::Clash),
            "claude-in-chrome" => Some(Choice::ClaudeInChrome),
            _ => None,
        }
    }
}

/// What a CLI's sessions have now, from its two servers' states.
pub fn current(clash: &McpState, claude: &McpState) -> Choice {
    match (clash.on(), claude.on()) {
        (true, true) => Choice::Both,
        (true, false) => Choice::Clash,
        (false, true) => Choice::ClaudeInChrome,
        (false, false) => Choice::Off,
    }
}

/// One change to a CLI's MCP servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Add(McpServer),
    Remove(&'static str),
}

/// The changes that take a CLI from its servers' states to `choice`: the
/// chosen server added, the other one removed. A built-in one is never
/// removed (it is the CLI's own), and an unavailable one cannot be chosen.
pub fn plan(
    choice: Choice,
    clash: (&McpState, McpServer),
    claude: (&McpState, McpServer),
) -> Result<Vec<Step>, String> {
    let (want_clash, want_claude) = match choice {
        Choice::Off => (false, false),
        Choice::Clash => (true, false),
        Choice::ClaudeInChrome => (false, true),
        Choice::Both => return Err("pick one: clash's browser tools or Claude in Chrome".into()),
    };
    let mut steps = Vec::new();
    for (want, (state, server)) in [(want_clash, clash), (want_claude, claude)] {
        match (want, state) {
            (true, McpState::Unavailable { reason }) => return Err(reason.clone()),
            (true, McpState::Missing) => steps.push(Step::Add(server)),
            (false, McpState::Added) => steps.push(Step::Remove(server.name)),
            _ => {}
        }
    }
    Ok(steps)
}

/// Whether an `mcp.json` (`{"mcpServers": {…}}`) lists the server `name`.
pub fn listed_in_mcp_json(text: &str, name: &str) -> bool {
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|v| v.get("mcpServers").and_then(|s| s.get(name)).cloned())
        .is_some()
}

fn edit_servers(
    text: Option<&str>,
    edit: impl FnOnce(&mut Map<String, Value>),
) -> Result<String, String> {
    let mut root = match text.map(str::trim).filter(|t| !t.is_empty()) {
        None => Map::new(),
        Some(t) => match serde_json::from_str::<Value>(t) {
            Ok(Value::Object(m)) => m,
            _ => return Err("its mcp.json is not a JSON object: fix or remove it first".into()),
        },
    };
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(servers) = servers else {
        return Err("its mcp.json has an mcpServers that is not an object".into());
    };
    edit(servers);
    let mut out = serde_json::to_string_pretty(&Value::Object(root)).map_err(|e| e.to_string())?;
    out.push('\n');
    Ok(out)
}

/// `text` (an `mcp.json`, `None` when there is none yet) with `server`
/// listed; every other entry and field kept. A file that is not a JSON
/// object is refused rather than overwritten.
pub fn with_server(text: Option<&str>, server: &McpServer) -> Result<String, String> {
    edit_servers(text, |servers| {
        servers.insert(
            server.name.into(),
            json!({ "command": server.command, "args": server.args }),
        );
    })
}

/// `text` with the server `name` taken out; everything else kept.
pub fn without_server(text: &str, name: &str) -> Result<String, String> {
    edit_servers(Some(text), |servers| {
        servers.remove(name);
    })
}

/// Whether `hermes mcp list` shows the server `name` (its name opens a row).
pub fn listed_by_hermes(list: &str, name: &str) -> bool {
    list.lines()
        .any(|l| l.split_whitespace().next() == Some(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clash() -> McpServer {
        clash_server("/usr/local/bin/clash")
    }
    fn cic() -> McpServer {
        claude_in_chrome_server("/usr/local/bin/claude")
    }

    #[test]
    fn the_servers_run_what_they_say() {
        assert_eq!(clash().args, ["browser", "mcp"]);
        assert_eq!(clash().name, "clash-browser");
        assert_eq!(cic().args, [CLAUDE_IN_CHROME_FLAG]);
        assert_eq!(
            Choice::parse("claude-in-chrome"),
            Some(Choice::ClaudeInChrome)
        );
        assert_eq!(Choice::parse("both"), None);
        assert_eq!(
            serde_json::to_value(Choice::ClaudeInChrome).unwrap(),
            "claude-in-chrome"
        );
    }

    #[test]
    fn the_current_choice_reads_both_servers() {
        use McpState::*;
        assert_eq!(current(&Missing, &Missing), Choice::Off);
        assert_eq!(current(&Added, &Missing), Choice::Clash);
        assert_eq!(current(&Missing, &Builtin), Choice::ClaudeInChrome);
        assert_eq!(current(&Added, &Added), Choice::Both);
        let none = Unavailable { reason: "x".into() };
        assert_eq!(current(&Missing, &none), Choice::Off);
    }

    #[test]
    fn a_choice_adds_one_server_and_removes_the_other() {
        use McpState::*;
        assert_eq!(
            plan(Choice::Clash, (&Missing, clash()), (&Added, cic())).unwrap(),
            [Step::Add(clash()), Step::Remove(CLAUDE_IN_CHROME)]
        );
        assert_eq!(
            plan(Choice::ClaudeInChrome, (&Added, clash()), (&Missing, cic())).unwrap(),
            [Step::Remove("clash-browser"), Step::Add(cic())]
        );
        assert_eq!(
            plan(Choice::Off, (&Added, clash()), (&Added, cic())).unwrap(),
            [
                Step::Remove("clash-browser"),
                Step::Remove(CLAUDE_IN_CHROME)
            ]
        );
        // Nothing to do when it is already so; a built-in server is never removed.
        assert!(plan(Choice::Clash, (&Added, clash()), (&Missing, cic()))
            .unwrap()
            .is_empty());
        assert_eq!(
            plan(Choice::Clash, (&Missing, clash()), (&Builtin, cic())).unwrap(),
            [Step::Add(clash())]
        );
        let none = Unavailable {
            reason: "install Claude Code first".into(),
        };
        assert_eq!(
            plan(Choice::ClaudeInChrome, (&Missing, clash()), (&none, cic())).unwrap_err(),
            "install Claude Code first"
        );
        // Turning one off works even while the other cannot be had.
        assert!(plan(Choice::Off, (&Missing, clash()), (&none, cic()))
            .unwrap()
            .is_empty());
        assert!(plan(Choice::Both, (&Missing, clash()), (&Missing, cic())).is_err());
    }

    #[test]
    fn mcp_json_edits_keep_everything_else() {
        let fresh = with_server(None, &cic()).unwrap();
        assert!(listed_in_mcp_json(&fresh, CLAUDE_IN_CHROME));
        let theirs = r#"{"$schema":"x","mcpServers":{"time":{"command":"uvx"}},"other":1}"#;
        let added = with_server(Some(theirs), &clash()).unwrap();
        let v: Value = serde_json::from_str(&added).unwrap();
        assert_eq!(v["mcpServers"]["time"]["command"], "uvx");
        assert_eq!(v["mcpServers"]["clash-browser"]["args"][1], "mcp");
        assert_eq!(v["other"], 1);
        assert_eq!(with_server(Some(&added), &clash()).unwrap(), added);
        let removed = without_server(&added, "clash-browser").unwrap();
        assert!(!listed_in_mcp_json(&removed, "clash-browser"));
        assert!(listed_in_mcp_json(&removed, "time"));
        assert!(with_server(Some("{ nope"), &cic()).is_err());
        assert!(without_server("[1]", "x").is_err());
        assert!(with_server(Some(r#"{"mcpServers":[]}"#), &cic()).is_err());
    }

    #[test]
    fn hermes_list_rows_are_read_by_name() {
        let list = "  Name  Transport  Tools  Status\n  claude-in-chrome  /usr/bin/claude  all  ✓ enabled\n  clash-browser  clash  all  ✓ enabled\n";
        assert!(listed_by_hermes(list, CLAUDE_IN_CHROME));
        assert!(listed_by_hermes(list, "clash-browser"));
        assert!(!listed_by_hermes(
            "  linear  https://x  all\n",
            CLAUDE_IN_CHROME
        ));
    }
}
