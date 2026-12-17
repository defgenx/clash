//! Claude in Chrome for every agent CLI, IO half: which `claude` serves the
//! tools, and each installed CLI's state, read and changed through its
//! `Runtime` (`chrome_mcp` / `add_chrome_mcp`). Pure half:
//! `application::claude_in_chrome`. Contract: `docs/gui.md` → *Claude in
//! Chrome in every agent*.

use std::path::Path;

use serde::Serialize;

use crate::application::claude_in_chrome::ChromeMcp;
use crate::domain::entities::AgentKind;
use crate::infrastructure::config::Config;
use crate::infrastructure::harness;

/// One agent CLI's line in Settings.
#[derive(Debug, Clone, Serialize)]
pub struct AgentChrome {
    pub agent: String,
    #[serde(flatten)]
    pub state: ChromeMcp,
}

/// The binary that serves the tools — the CLI with Claude in Chrome built
/// in (Claude Code) — as a full path: other CLIs run the MCP server entry,
/// and their PATH may not hold it.
pub fn claude_bin(cfg: &Config) -> Option<String> {
    let bin = harness::all()
        .find(|rt| rt.serves_chrome_mcp())
        .map(|rt| rt.settings(cfg).bin)?;
    if bin.contains('/') {
        return Path::new(&bin).is_file().then_some(bin);
    }
    std::env::var_os("PATH")?
        .to_string_lossy()
        .split(':')
        .map(|d| Path::new(d).join(&bin))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// Every installed agent CLI and how it stands. Blocking: Hermes's state
/// comes from its own CLI.
pub fn states(cfg: &Config) -> Vec<AgentChrome> {
    let claude = claude_bin(cfg);
    harness::all()
        .filter_map(|rt| {
            let s = rt.settings(cfg);
            if !s.home.is_dir() {
                return None;
            }
            let state = match (&claude, rt.chrome_mcp(&s, claude.as_deref().unwrap_or(""))) {
                (_, ChromeMcp::Builtin) => ChromeMcp::Builtin,
                (None, _) => ChromeMcp::Unavailable {
                    reason: "Claude Code serves the Claude in Chrome tools: install it first"
                        .into(),
                },
                (Some(_), state) => state,
            };
            Some(AgentChrome {
                agent: rt.kind().as_str().to_string(),
                state,
            })
        })
        .collect()
}

/// Lists the server in `agent`'s MCP servers. Blocking.
pub fn add(cfg: &Config, agent: &str) -> Result<(), String> {
    // `parse` is lenient (unknown reads as Claude Code): match it back.
    let kind = AgentKind::parse(agent);
    if kind.as_str() != agent {
        return Err(format!("unknown agent {agent}"));
    }
    let claude =
        claude_bin(cfg).ok_or("Claude Code serves the Claude in Chrome tools: install it first")?;
    let rt = harness::of(kind);
    rt.add_chrome_mcp(&rt.settings(cfg), &claude)
}
