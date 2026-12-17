//! Claude in Chrome for every agent CLI, pure half. Claude Code's own
//! `claude --claude-in-chrome-mcp` serves the Claude in Chrome tools as a
//! standalone MCP server; an agent CLI that takes MCP servers gets them by
//! listing it. Which CLI takes it how is each `Runtime`'s
//! (`chrome_mcp`); this holds the shared facts and the file edits.
//! Contract: `docs/gui.md` → *Claude in Chrome in every agent*.

use serde::Serialize;
use serde_json::{json, Map, Value};

/// The MCP server's name in every CLI's config.
pub const SERVER: &str = "claude-in-chrome";
/// The flag that makes `claude` serve the Claude in Chrome tools over stdio.
pub const FLAG: &str = "--claude-in-chrome-mcp";

/// How an agent CLI's sessions stand with Claude in Chrome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum ChromeMcp {
    /// The CLI has it itself (Claude Code).
    Builtin,
    /// Listed in the CLI's MCP servers.
    Added,
    /// The CLI takes MCP servers; this one is not listed yet.
    Missing,
    /// It cannot have it here, and why.
    Unavailable { reason: String },
}

/// Whether an `mcp.json` (`{"mcpServers": {…}}`) lists the server.
pub fn listed_in_mcp_json(text: &str) -> bool {
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|v| v.get("mcpServers").and_then(|s| s.get(SERVER)).cloned())
        .is_some()
}

/// `text` (an `mcp.json`, or `None` when there is none yet) with the server
/// added for the `claude` binary `claude`; every other entry and field kept.
/// A file that is not a JSON object is refused rather than overwritten.
pub fn with_server(text: Option<&str>, claude: &str) -> Result<String, String> {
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
    servers.insert(SERVER.into(), json!({ "command": claude, "args": [FLAG] }));
    let mut out = serde_json::to_string_pretty(&Value::Object(root)).map_err(|e| e.to_string())?;
    out.push('\n');
    Ok(out)
}

/// Whether `hermes mcp list` shows the server (its name opens a row).
pub fn listed_by_hermes(list: &str) -> bool {
    list.lines()
        .any(|l| l.split_whitespace().next() == Some(SERVER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_is_added_beside_what_is_there() {
        let fresh = with_server(None, "/usr/local/bin/claude").unwrap();
        assert!(listed_in_mcp_json(&fresh));
        let v: Value = serde_json::from_str(&fresh).unwrap();
        assert_eq!(v["mcpServers"][SERVER]["args"][0], FLAG);
        assert_eq!(v["mcpServers"][SERVER]["command"], "/usr/local/bin/claude");

        let theirs = r#"{"$schema":"x","mcpServers":{"time":{"command":"uvx"}},"other":1}"#;
        let merged = with_server(Some(theirs), "claude").unwrap();
        let v: Value = serde_json::from_str(&merged).unwrap();
        assert_eq!(v["mcpServers"]["time"]["command"], "uvx");
        assert_eq!(v["other"], 1);
        assert_eq!(v["$schema"], "x");
        assert!(listed_in_mcp_json(&merged));
        // Adding twice keeps one entry.
        let again = with_server(Some(&merged), "claude").unwrap();
        assert_eq!(again, merged);
        assert!(with_server(Some(""), "claude").is_ok());
    }

    #[test]
    fn a_broken_file_is_never_overwritten() {
        assert!(with_server(Some("{ nope"), "claude").is_err());
        assert!(with_server(Some("[1]"), "claude").is_err());
        assert!(with_server(Some(r#"{"mcpServers":[]}"#), "claude").is_err());
        assert!(!listed_in_mcp_json("{ nope"));
        assert!(!listed_in_mcp_json(r#"{"mcpServers":{"time":{}}}"#));
    }

    #[test]
    fn hermes_list_rows_are_read_by_name() {
        let list = "  Name             Transport   Tools  Status\n  ──── ──\n  claude-in-chrome  /usr/bin/claude  all  ✓ enabled\n  linear  https://mcp.linear.app/mcp  all  ✓ enabled\n";
        assert!(listed_by_hermes(list));
        assert!(!listed_by_hermes(
            "  linear  https://x  all  ✓ enabled\n  not-claude-in-chrome x\n"
        ));
    }

    #[test]
    fn states_read_plainly_on_the_wire() {
        assert_eq!(
            serde_json::to_value(ChromeMcp::Added).unwrap(),
            json!({"state":"added"})
        );
        assert_eq!(
            serde_json::to_value(ChromeMcp::Unavailable { reason: "x".into() }).unwrap(),
            json!({"state":"unavailable","reason":"x"})
        );
    }
}
