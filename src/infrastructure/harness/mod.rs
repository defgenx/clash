//! The IO half of each harness (`application::harness` is the pure half): a
//! [`Runtime`] per agent CLI, in its own file — where its settings, sessions,
//! transcripts and model catalog live on this machine — and the
//! [`SessionStore`] it lists its sessions from. A new agent CLI is one more
//! implementation of each and one arm of [`of`].
//! Adding a harness: `docs/harnesses.md`.

pub mod claude;
pub mod hermes;
pub mod omp;

use crate::application::conversation_search::{Query, SearchReport};
use crate::infrastructure::conversation_search::Limit;
use std::path::{Path, PathBuf};

use crate::application::activity::SeenModel;
use crate::application::agent_browser::{McpServer, McpState};
use crate::application::connections::Reporting;
use crate::application::harness::ModelOption;
use crate::application::usage::SessionUsage;
use crate::domain::entities::{AgentKind, ConversationMessage, Session, Subagent};
use crate::infrastructure::config::Config;
use crate::infrastructure::skills::SkillsReport;

/// The runtime of `kind`: the one place IO matches an agent kind.
pub fn of(kind: AgentKind) -> &'static dyn Runtime {
    match kind {
        AgentKind::Claude => &claude::Claude,
        AgentKind::Omp => &omp::Omp,
        AgentKind::Hermes => &hermes::Hermes,
    }
}

/// Every runtime, in `harness::ALL` order.
pub fn all() -> impl Iterator<Item = &'static dyn Runtime> {
    crate::application::harness::ALL.into_iter().map(of)
}

/// Every harness's home as `cfg` sets it, in `harness::ALL` order.
pub fn homes(cfg: &Config) -> Vec<(AgentKind, PathBuf)> {
    all().map(|r| (r.kind(), r.settings(cfg).home)).collect()
}

/// One harness's settings, read from config.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    /// The binary to spawn.
    pub bin: String,
    /// The config key `bin` comes from.
    pub bin_setting: &'static str,
    /// Where the CLI keeps its sessions, skills and config.
    pub home: PathBuf,
    /// The model a workflow session leads on; empty = its own default.
    pub lead: String,
    /// The config key `lead` comes from.
    pub lead_setting: &'static str,
    /// The model its subagents are pinned to; empty = unpinned.
    pub subagent: String,
    /// The config key `subagent` comes from; empty where none pins them.
    pub subagent_setting: &'static str,
}

/// One agent CLI's files and processes. A method with a default is one the
/// CLI has nothing for.
pub trait Runtime: Sync {
    fn kind(&self) -> AgentKind;
    /// Its settings, from `cfg`.
    fn settings(&self, cfg: &Config) -> Settings;
    /// The setting its subagents are pinned to (`Settings::subagent`); empty
    /// where none pins them.
    fn subagent_model<'c>(&self, _cfg: &'c Config) -> &'c str {
        ""
    }
    /// The file a spawn registers clash's status hook from
    /// (`Harness::with_status_hook`); `None` where it is registered otherwise.
    fn status_hook(&self) -> Option<PathBuf> {
        None
    }
    /// How its status reporting stands (Connections), `found` being whether
    /// its binary is; `None`: no row for it.
    fn reporting(&self, _s: &Settings, _found: bool) -> Option<Reporting> {
        None
    }
    /// The transcripts in `home` written since `from_ms`, for Insights
    /// (read by `Harness::insight_reader`).
    fn insight_transcripts(&self, _home: &Path, _from_ms: i64) -> Vec<PathBuf> {
        Vec::new()
    }
    /// What its sessions in `home` spent since `from_ms`, one entry per
    /// session (`docs/insights.md` → *Usage*); empty where it records none.
    fn usage(&self, _home: &Path, _from_ms: i64) -> Vec<SessionUsage> {
        Vec::new()
    }
    /// Its conversations in `home` that answer `query`
    /// (`infrastructure::conversation_search`).
    fn search(&self, home: &Path, query: &Query, limit: &Limit) -> SearchReport;
    /// An API key for `provider` (`openrouter`) the CLI keeps in `home`.
    fn provider_key(&self, _home: &Path, _provider: &str) -> Option<String> {
        None
    }
    /// Whether its binary serves the Claude in Chrome tools over MCP
    /// (`agent_browser::CLAUDE_IN_CHROME_FLAG`): the one every other CLI's
    /// entry runs.
    fn serves_chrome_mcp(&self) -> bool {
        false
    }
    /// How the MCP server `name` stands in its config
    /// (`docs/gui.md` → *Browser tools in every agent*). The default: it
    /// takes no MCP server clash knows how to give it.
    fn mcp_state(&self, _s: &Settings, _name: &str) -> McpState {
        McpState::Unavailable {
            reason: "clash cannot list an MCP server in this agent CLI".into(),
        }
    }
    /// Lists `server` in its MCP servers.
    fn add_mcp(&self, _s: &Settings, _server: &McpServer) -> Result<(), String> {
        Err("clash cannot list an MCP server in this agent CLI".into())
    }
    /// Takes the server `name` out of its MCP servers.
    fn remove_mcp(&self, _s: &Settings, _name: &str) -> Result<(), String> {
        Err("clash cannot change this agent CLI's MCP servers".into())
    }
    /// Write what registers clash's status hook for it (startup, and
    /// Connections' *Install*); a no-op where the CLI is not installed.
    fn install_status_hook(&self, _s: &Settings) -> std::io::Result<()> {
        Ok(())
    }
    /// The store its sessions are listed from, under `home`.
    fn store(&self, home: &Path) -> Box<dyn SessionStore>;
    /// The transcript file of session `id` started in `cwd`, under `home`;
    /// `None` where the CLI keeps none.
    fn transcript(&self, _home: &Path, _cwd: &str, _id: &str) -> Option<PathBuf> {
        None
    }
    /// The display name its catalog gives model `id`, where its transcript
    /// records only the id. Blocking: it may run the CLI.
    fn model_label(&self, _s: &Settings, _id: &str) -> Option<String> {
        None
    }
    /// The folder clash installs its skills into under `home`; `None` while
    /// the CLI is not installed, since clash never creates its home.
    fn skills_folder(&self, home: &Path) -> Option<PathBuf> {
        home.is_dir().then(|| home.join("skills"))
    }
    /// Where a skill the user creates goes (`skills_folder` unless that
    /// folder is clash's own).
    fn user_skills_folder(&self, home: &Path) -> Option<PathBuf> {
        self.skills_folder(home)
    }
    /// The folders whose subfolders are skills it runs, given its
    /// `skills_folder`.
    fn skill_roots(&self, folder: &Path) -> Vec<PathBuf> {
        vec![folder.to_path_buf()]
    }
    /// Install and refresh clash's skills in `skills_folder`
    /// (`skills::sync_unattended_in`); `None` where the CLI is not installed.
    fn sync_skills(&self, home: &Path) -> Option<SkillsReport> {
        let dir = self.skills_folder(home)?;
        Some(crate::infrastructure::skills::sync_unattended_in(
            &dir,
            self.kind(),
        ))
    }
    /// The model the process `pid` started on, for a session whose
    /// transcript names none yet.
    fn launch_model(&self, _pid: Option<u32>, _cwd: &str) -> Option<SeenModel> {
        None
    }
    /// The models its own catalog lists. Blocking: it may run the CLI.
    fn catalog(&self, _s: &Settings) -> Vec<ModelOption> {
        Vec::new()
    }
    /// Prepare what a new session of clash id `id` in `cwd` needs on disk;
    /// the handle given to `Harness::fresh_args` (empty when nothing is).
    fn seed(&self, _s: &Settings, _id: &str, _cwd: &str) -> String {
        String::new()
    }
    /// What a relaunch of `conversation` resumes (`Harness::resume_args`'
    /// target), or `None` to start it fresh. `known` is the caller's own
    /// "has this conversation a transcript" check.
    fn resume_target(
        &self,
        s: &Settings,
        cwd: &str,
        conversation: &str,
        known: &dyn Fn(&str) -> bool,
    ) -> Option<String>;
    /// Where a resume forks the conversation, the newest fork of `id`;
    /// `None` where the conversation keeps its id.
    fn latest_conversation(&self, _s: &Settings, _cwd: &str, _id: &str) -> Option<String> {
        None
    }
    /// Whether it holds the session `id`, which no registry entry names.
    fn holds(&self, _s: &Settings, _id: &str) -> bool {
        false
    }
}

/// One agent CLI's sessions on this machine, as `FsBackend` lists them.
/// `project` is the key its own rows carry (`Session.project`); a lookup is
/// only made of the store that [`holds`](SessionStore::holds) the session.
pub trait SessionStore: Send + Sync {
    fn kind(&self) -> AgentKind;
    /// Every session row, its status read from its files only. Called on
    /// every refresh: cache what has not changed.
    fn sessions(&self) -> Vec<Session>;
    /// The directory its sessions are written under, which both frontends
    /// watch; `None` when no watcher can follow them (a database).
    fn root(&self) -> Option<PathBuf> {
        None
    }
    /// Whether a write at `path`, under `root`, can change a row; a file the
    /// CLI rewrites on every append beside its transcripts cannot.
    fn changes(&self, _path: &Path) -> bool {
        true
    }
    /// Mark what the changed paths under `root` mean for the next `sessions`.
    fn invalidate(&self, _paths: &[PathBuf]) {}
    /// Forget every cached row.
    fn invalidate_all(&self) {}
    /// Whether session `id` (listed under `project`) is this store's.
    fn holds(&self, project: &str, id: &str) -> bool;
    /// Its transcript file; `None` where it keeps none.
    fn transcript(&self, _project: &str, _id: &str) -> Option<PathBuf> {
        None
    }
    /// The files it writes every conversation in, where it keeps no
    /// transcripts (a database): one changing may be a new message.
    fn database_files(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    /// The conversation of `id`, or of its subagent, where it keeps no
    /// transcript: one JSON line per message, as `activity::Conversation`
    /// reads them.
    fn lines(&self, _id: &str, _agent_id: Option<&str>) -> Option<Vec<serde_json::Value>> {
        None
    }
    /// The transcript of its subagent `agent_id`, with a `.meta.json`
    /// beside it where the CLI writes one.
    fn subagent_file(&self, _project: &str, _id: &str, _agent_id: &str) -> Option<PathBuf> {
        None
    }
    fn subagents(&self, _project: &str, _id: &str) -> Vec<Subagent> {
        Vec::new()
    }
    fn conversation(&self, project: &str, id: &str) -> Vec<ConversationMessage>;
    fn subagent_conversation(
        &self,
        _project: &str,
        _id: &str,
        _agent_id: &str,
    ) -> Vec<ConversationMessage> {
        Vec::new()
    }
    /// The working directory of session `id`, which no registry entry names.
    fn cwd_of(&self, _id: &str) -> Option<String> {
        None
    }
    /// The model it runs on now, where only the store says (its transcript
    /// records no switch): the value the composer's model chip sends, and
    /// the model's name.
    fn live_model(&self, _id: &str) -> Option<(String, String)> {
        None
    }
}

/// A CLI's own config command, run: `Ok` when it succeeded, else what it said.
fn ran_ok(ran: crate::infrastructure::connections::Ran, what: &str) -> Result<(), String> {
    if ran.success {
        return Ok(());
    }
    let said = if ran.stderr.trim().is_empty() {
        ran.stdout
    } else {
        ran.stderr
    };
    Err(format!("`{what}` failed: {}", said.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A harness's setting keys are config rows (docs/harnesses.md).
    #[test]
    fn every_setting_a_harness_names_is_a_config_row() {
        let cfg = Config::default();
        for r in all() {
            let s = r.settings(&cfg);
            assert!(
                !s.bin_setting.is_empty(),
                "{:?} names no binary setting",
                r.kind()
            );
            for key in [s.bin_setting, s.lead_setting, s.subagent_setting] {
                if !key.is_empty() {
                    assert!(
                        crate::infrastructure::config::schema::prop(key).is_some(),
                        "{key} is not in PROPS"
                    );
                }
            }
        }
    }

    /// Code that differs per agent lives behind the harness interfaces, so a
    /// new harness needs nothing elsewhere. Each line allowed here says why.
    #[test]
    fn no_code_outside_the_harnesses_names_an_agent() {
        let allowed: &[(&str, usize, &str)] = &[
            (
                "src/infrastructure/config/schema.rs",
                usize::MAX,
                "each harness's config rows",
            ),
            (
                "src/infrastructure/app.rs",
                1,
                "--data-dir and --claude-bin are Claude Code's",
            ),
            (
                "gui/src-tauri/src/main.rs",
                1,
                "the backend's data dir is Claude Code's home",
            ),
            (
                "src/application/teams.rs",
                1,
                "a native team is Claude Code's own feature",
            ),
        ];
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let needles: Vec<String> = crate::application::harness::ALL
            .iter()
            .flat_map(|k| [format!("AgentKind::{k:?}"), format!("\"{}\"", k.as_str())])
            .collect();
        let mut files = Vec::new();
        let mut stack = vec![root.join("src"), root.join("gui/src-tauri/src")];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    files.push(p);
                }
            }
        }
        let mut found = Vec::new();
        for p in files {
            let rel = p
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if rel.contains("/harness/") || rel.starts_with("src/domain/") {
                continue;
            }
            let src = std::fs::read_to_string(&p).unwrap();
            let lines: Vec<&str> = src.lines().collect();
            // Test modules sit at the end of a file.
            let end = (0..lines.len())
                .find(|&i| {
                    lines[i].trim() == "#[cfg(test)]"
                        && lines.get(i + 1).is_some_and(|l| l.contains("mod "))
                })
                .unwrap_or(lines.len());
            let hits: Vec<String> = lines[..end]
                .iter()
                .enumerate()
                .filter(|(_, l)| {
                    !l.trim_start().starts_with("//")
                        && needles.iter().any(|n| l.contains(n.as_str()))
                })
                .map(|(i, l)| format!("{rel}:{}: {}", i + 1, l.trim()))
                .collect();
            let cap = allowed.iter().find(|(f, ..)| *f == rel).map_or(0, |a| a.1);
            if hits.len() > cap {
                found.extend(hits);
            }
        }
        assert!(
            found.is_empty(),
            "put this behind a harness interface (docs/harnesses.md):\n{}",
            found.join("\n")
        );
    }
}
