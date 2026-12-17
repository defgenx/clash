//! `clash browser mcp`, IO half: the stdio loop an agent CLI runs as an MCP
//! server. One JSON-RPC message per line in, one answer per line out; each
//! tool call is one round trip to the desktop app (`browser_agent::send`).
//! Pure half: `application::browser_mcp`.

use std::io::{BufRead, Write};

use serde_json::Value;

use crate::application::browser_mcp;
use crate::infrastructure::browser_agent;

/// Serves until the agent closes stdin. The caller's identity is the
/// session the agent CLI runs in (`CLASH_SESSION_ID`, inherited).
pub fn serve() -> std::io::Result<()> {
    let session = std::env::var("CLASH_SESSION_ID").unwrap_or_default();
    let version = env!("CARGO_PKG_VERSION");
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    let mut call = |req: &crate::application::browser_agent::Request| {
        let reply = browser_agent::send(req)?;
        if reply.ok {
            Ok((reply.text, reply.data))
        } else {
            Err(reply.error)
        }
    };
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => browser_mcp::handle(&msg, &session, version, &mut call),
            Err(e) => Some(serde_json::json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32700, "message": format!("unreadable message ({e})") },
            })),
        };
        if let Some(answer) = answer {
            writeln!(out, "{answer}")?;
            out.flush()?;
        }
    }
    Ok(())
}
