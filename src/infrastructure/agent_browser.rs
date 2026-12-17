//! Browser tools for every agent CLI, IO half: each installed CLI's choice
//! read through its `Runtime` (`mcp_state`) and carried out (`add_mcp` /
//! `remove_mcp`). Pure half `application::agent_browser`; `docs/gui.md` →
//! *Browser tools in every agent*.

use serde::Serialize;

use crate::application::agent_browser::{self as ab, Choice, McpState, Step};
use crate::infrastructure::config::Config;
use crate::infrastructure::harness::{self, Runtime, Settings};

/// One agent CLI's line in Settings.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentBrowser {
    pub agent: String,
    pub choice: Choice,
    pub clash: McpState,
    pub claude_in_chrome: McpState,
}

/// The binaries that serve the two tool sets, as full paths: other CLIs run
/// the entry, and their PATH may not hold it.
struct Servers {
    /// `clash`, for clash's tools.
    clash: Option<String>,
    /// The CLI with Claude in Chrome built in (Claude Code), which serves it.
    claude: Option<String>,
}

impl Servers {
    fn find(cfg: &Config) -> Self {
        let path = |p: std::path::PathBuf| p.to_string_lossy().into_owned();
        Servers {
            clash: crate::infrastructure::keepers::cli_bin().map(path),
            claude: harness::all()
                .find(|rt| rt.serves_chrome_mcp())
                .and_then(|rt| crate::infrastructure::agent::resolve_bin(&rt.settings(cfg).bin))
                .map(path),
        }
    }

    /// Both servers' states in `rt`: Claude in Chrome needs Claude Code
    /// installed unless the CLI has it built in.
    fn states(&self, rt: &dyn Runtime, s: &Settings) -> (McpState, McpState) {
        let clash = match self.clash {
            Some(_) => rt.mcp_state(s, crate::application::browser_mcp::SERVER),
            None => McpState::Unavailable {
                reason: "the clash command is not found".into(),
            },
        };
        let claude = match (rt.mcp_state(s, ab::CLAUDE_IN_CHROME), &self.claude) {
            (McpState::Builtin, _) => McpState::Builtin,
            (_, None) => McpState::Unavailable {
                reason: "Claude in Chrome needs Claude Code installed (it serves the tools)".into(),
            },
            (state, Some(_)) => state,
        };
        (clash, claude)
    }
}

/// The installed agent CLIs with their settings.
fn installed(cfg: &Config) -> impl Iterator<Item = (&'static dyn Runtime, Settings)> + '_ {
    harness::all()
        .map(move |rt| (rt, rt.settings(cfg)))
        .filter(|(_, s)| s.home.is_dir())
}

/// Every installed agent CLI and what its sessions have. Blocking: some
/// CLIs answer through their own commands.
pub fn list(cfg: &Config) -> Vec<AgentBrowser> {
    let servers = Servers::find(cfg);
    installed(cfg)
        .map(|(rt, s)| {
            let (clash, claude) = servers.states(rt, &s);
            AgentBrowser {
                agent: rt.kind().as_str().to_string(),
                choice: ab::current(&clash, &claude),
                clash,
                claude_in_chrome: claude,
            }
        })
        .collect()
}

/// Gives `agent`'s sessions `choice`. Blocking.
pub fn set(cfg: &Config, agent: &str, choice: &str) -> Result<(), String> {
    let choice = Choice::parse(choice).ok_or_else(|| format!("unknown choice {choice}"))?;
    let (rt, s) = installed(cfg)
        .find(|(rt, _)| rt.kind().as_str() == agent)
        .ok_or_else(|| format!("{agent} is not set up on this machine"))?;
    let servers = Servers::find(cfg);
    let (clash, claude) = servers.states(rt, &s);
    let steps = ab::plan(
        choice,
        (
            &clash,
            ab::clash_server(servers.clash.as_deref().unwrap_or_default()),
        ),
        (
            &claude,
            ab::claude_in_chrome_server(servers.claude.as_deref().unwrap_or_default()),
        ),
    )?;
    for step in steps {
        match step {
            Step::Add(server) => rt.add_mcp(&s, &server)?,
            Step::Remove(name) => rt.remove_mcp(&s, name)?,
        }
    }
    Ok(())
}
