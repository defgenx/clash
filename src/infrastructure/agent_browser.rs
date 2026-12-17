//! Browser tools for every agent CLI, IO half: the binaries that serve
//! them, each installed CLI's choice read through its `Runtime`
//! (`mcp_state`), and a choice carried out (`add_mcp` / `remove_mcp`). Pure
//! half: `application::agent_browser`. Contract: `docs/gui.md` → *Browser
//! tools in every agent*.

use std::path::Path;

use serde::Serialize;

use crate::application::agent_browser::{self as ab, Choice, McpState, Step};
use crate::infrastructure::config::Config;
use crate::infrastructure::harness::{self, Runtime};

/// One agent CLI's line in Settings.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentBrowser {
    pub agent: String,
    pub choice: Choice,
    pub clash: McpState,
    pub claude_in_chrome: McpState,
}

fn on_path(bin: &str) -> Option<String> {
    if bin.contains('/') {
        return Path::new(bin).is_file().then(|| bin.to_string());
    }
    std::env::var_os("PATH")?
        .to_string_lossy()
        .split(':')
        .map(|d| Path::new(d).join(bin))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// The binary that serves Claude in Chrome — the CLI with it built in
/// (Claude Code) — as a full path: other CLIs run the entry, and their PATH
/// may not hold it.
fn claude_bin(cfg: &Config) -> Option<String> {
    let rt = harness::all().find(|rt| rt.serves_chrome_mcp())?;
    on_path(&rt.settings(cfg).bin)
}

/// The `clash` CLI that serves clash's browser tools.
fn clash_bin() -> Option<String> {
    crate::infrastructure::keepers::cli_bin().map(|p| p.to_string_lossy().into_owned())
}

/// Both servers' states in `rt`, Claude in Chrome unavailable where Claude
/// Code is not installed (it serves it) unless the CLI has it built in.
fn states(rt: &dyn Runtime, cfg: &Config, claude: Option<&str>) -> (McpState, McpState) {
    let s = rt.settings(cfg);
    let clash = match clash_bin() {
        Some(_) => rt.mcp_state(&s, crate::application::browser_mcp::SERVER),
        None => McpState::Unavailable {
            reason: "the clash command is not found".into(),
        },
    };
    let cic = match (rt.mcp_state(&s, ab::CLAUDE_IN_CHROME), claude) {
        (McpState::Builtin, _) => McpState::Builtin,
        (_, None) => McpState::Unavailable {
            reason: "Claude in Chrome needs Claude Code installed (it serves the tools)".into(),
        },
        (state, Some(_)) => state,
    };
    (clash, cic)
}

/// Every installed agent CLI and what its sessions have. Blocking: some
/// CLIs answer through their own commands.
pub fn list(cfg: &Config) -> Vec<AgentBrowser> {
    let claude = claude_bin(cfg);
    harness::all()
        .filter(|rt| rt.settings(cfg).home.is_dir())
        .map(|rt| {
            let (clash, cic) = states(rt, cfg, claude.as_deref());
            AgentBrowser {
                agent: rt.kind().as_str().to_string(),
                choice: ab::current(&clash, &cic),
                clash,
                claude_in_chrome: cic,
            }
        })
        .collect()
}

/// Gives `agent`'s sessions `choice`. Blocking.
pub fn set(cfg: &Config, agent: &str, choice: &str) -> Result<(), String> {
    let choice = Choice::parse(choice).ok_or_else(|| format!("unknown choice {choice}"))?;
    let rt = harness::all()
        .find(|rt| rt.kind().as_str() == agent)
        .ok_or_else(|| format!("unknown agent {agent}"))?;
    let claude = claude_bin(cfg);
    let (clash, cic) = states(rt, cfg, claude.as_deref());
    let steps = ab::plan(
        choice,
        (&clash, ab::clash_server(&clash_bin().unwrap_or_default())),
        (
            &cic,
            ab::claude_in_chrome_server(claude.as_deref().unwrap_or_default()),
        ),
    )?;
    let s = rt.settings(cfg);
    for step in steps {
        match step {
            Step::Add(server) => rt.add_mcp(&s, &server)?,
            Step::Remove(name) => rt.remove_mcp(&s, name)?,
        }
    }
    Ok(())
}
