//! Claude Code's files: transcripts under `<home>/projects`.

pub mod store;

use std::path::{Path, PathBuf};

use std::time::Duration;

use super::{ran_ok, Reporting, Runtime, SessionStore, Settings};
use crate::application::activity::SeenModel;
use crate::application::agent_browser::{self, McpServer, McpState};
use crate::application::conversation_search::{Query, SearchReport};
use crate::application::harness::ModelOption;
use crate::application::usage::SessionUsage;
use crate::domain::entities::AgentKind;
use crate::infrastructure::config::Config;
use crate::infrastructure::connections::run_bounded;
use crate::infrastructure::conversation_search::{self, Limit};
use crate::infrastructure::fs::backend::encode_project_dir;

pub struct Claude;

impl Runtime for Claude {
    fn kind(&self) -> AgentKind {
        AgentKind::Claude
    }
    fn serves_chrome_mcp(&self) -> bool {
        true
    }
    /// Claude in Chrome is its own; other servers are read from `claude mcp`.
    fn mcp_state(&self, s: &Settings, name: &str) -> McpState {
        if name == agent_browser::CLAUDE_IN_CHROME {
            return McpState::Builtin;
        }
        let mut cmd = std::process::Command::new(&s.bin);
        cmd.args(["mcp", "get", name]);
        match run_bounded(cmd, Duration::from_secs(20)) {
            Ok(ran) if ran.success => McpState::Added,
            Ok(_) => McpState::Missing,
            Err(e) => McpState::Unavailable { reason: e },
        }
    }
    /// In its user scope, through `claude mcp add`.
    fn add_mcp(&self, s: &Settings, server: &McpServer) -> Result<(), String> {
        let mut cmd = std::process::Command::new(&s.bin);
        cmd.args([
            "mcp",
            "add",
            "-s",
            "user",
            server.name,
            "--",
            &server.command,
        ])
        .args(&server.args);
        ran_ok(run_bounded(cmd, Duration::from_secs(30))?, "claude mcp add")
    }
    fn remove_mcp(&self, s: &Settings, name: &str) -> Result<(), String> {
        let mut cmd = std::process::Command::new(&s.bin);
        cmd.args(["mcp", "remove", "-s", "user", name]);
        ran_ok(
            run_bounded(cmd, Duration::from_secs(30))?,
            "claude mcp remove",
        )
    }
    fn catalog(&self, s: &Settings) -> Vec<ModelOption> {
        crate::infrastructure::model_catalog::claude_models(&s.bin)
    }
    fn settings(&self, cfg: &Config) -> Settings {
        Settings {
            bin: cfg.general.claude_bin.clone(),
            bin_setting: "general.claude_bin",
            home: cfg.claude_dir(),
            lead: cfg.workflows.lead_model.clone(),
            lead_setting: "workflows.lead_model",
            subagent: self.subagent_model(cfg).to_string(),
            subagent_setting: "workflows.subagent_model",
        }
    }
    fn subagent_model<'c>(&self, cfg: &'c Config) -> &'c str {
        &cfg.workflows.subagent_model
    }
    /// Its data dir is always there: clash's own hooks live beside it.
    fn skills_folder(&self, home: &Path) -> Option<PathBuf> {
        Some(home.join("skills"))
    }
    /// The hook script and the settings file that registers it; `home` only
    /// for withdrawing what older versions merged into its settings.
    fn install_status_hook(&self, s: &Settings) -> std::io::Result<()> {
        crate::infrastructure::hooks::install_hooks(&s.home)
    }
    /// `hooks/settings.json`, passed as `--settings`.
    fn status_hook(&self) -> Option<PathBuf> {
        Some(crate::infrastructure::hooks::hook_settings_path())
    }
    fn insight_transcripts(&self, home: &Path, from_ms: i64) -> Vec<PathBuf> {
        crate::infrastructure::insights::transcript_files(&home.join("projects"), from_ms)
    }
    fn search(&self, home: &Path, query: &Query, limit: &Limit) -> SearchReport {
        let files = std::fs::read_dir(home.join("projects"))
            .into_iter()
            .flatten()
            .flatten()
            .flat_map(|p| conversation_search::jsonl_in(&p.path()))
            .collect();
        conversation_search::in_files(self.kind(), files, query, limit)
    }
    /// Each session's transcript, then its subagents' beside it
    /// (`<id>/subagents/`), read where written since `from_ms`.
    fn usage(&self, home: &Path, from_ms: i64) -> Vec<SessionUsage> {
        use crate::infrastructure::usage::{each, jsonl_under, read_file, written_since};
        // id → (its folder's project dir, transcript, subagent transcripts).
        let mut found: std::collections::BTreeMap<String, (Option<PathBuf>, Vec<PathBuf>)> =
            Default::default();
        for project in std::fs::read_dir(home.join("projects"))
            .into_iter()
            .flatten()
            .flatten()
        {
            for e in std::fs::read_dir(project.path())
                .into_iter()
                .flatten()
                .flatten()
            {
                let path = e.path();
                let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) else {
                    continue;
                };
                if path.extension().is_some_and(|x| x == "jsonl") {
                    if written_since(&path, from_ms) {
                        found.entry(stem).or_default().0 = Some(path);
                    }
                } else if path.is_dir() {
                    let subs: Vec<PathBuf> = jsonl_under(&path.join("subagents"), 3)
                        .into_iter()
                        .filter(|p| written_since(p, from_ms))
                        .collect();
                    if !subs.is_empty() {
                        found.entry(stem).or_default().1.extend(subs);
                    }
                }
            }
        }
        let found: Vec<_> = found.into_iter().collect();
        let read = crate::application::harness::claude_usage::read_line;
        each(found.len(), |i| {
            let (id, (main, subs)) = &found[i];
            let mut out = SessionUsage {
                agent: self.kind(),
                id: id.clone(),
                since: from_ms,
                provider: "anthropic".into(),
                ..SessionUsage::default()
            };
            if let Some(main) = main {
                read_file(main, read, &mut out);
            }
            for sub in subs {
                out.next_file(true);
                read_file(sub, read, &mut out);
            }
            out
        })
    }
    fn reporting(&self, _s: &Settings, _found: bool) -> Option<Reporting> {
        Some(Reporting::Installed(
            crate::infrastructure::hooks::hook_settings_path().is_file(),
        ))
    }
    fn store(&self, home: &Path) -> Box<dyn SessionStore> {
        Box::new(store::Store::new(home))
    }
    /// Under the cwd's project folder, else any project folder.
    fn transcript(&self, home: &Path, cwd: &str, id: &str) -> Option<PathBuf> {
        let projects = home.join("projects");
        let name = format!("{id}.jsonl");
        let direct = projects.join(encode_project_dir(cwd)).join(&name);
        if direct.is_file() {
            return Some(direct);
        }
        std::fs::read_dir(&projects)
            .ok()?
            .flatten()
            .map(|d| d.path().join(&name))
            .find(|p| p.is_file())
    }
    /// From its argv, `ANTHROPIC_MODEL` and the settings files it reads
    /// (`activity::claude_launch_model`).
    fn launch_model(&self, pid: Option<u32>, cwd: &str) -> Option<SeenModel> {
        let argv = pid
            .and_then(|pid| {
                let mut cmd = std::process::Command::new("ps");
                cmd.args(["-o", "args=", "-p", &pid.to_string()]);
                crate::infrastructure::connections::run_bounded(
                    cmd,
                    std::time::Duration::from_secs(2),
                )
                .ok()
            })
            .map(|ran| ran.stdout)
            .unwrap_or_default();
        let env = std::env::var("ANTHROPIC_MODEL").ok();
        let home = dirs::home_dir().unwrap_or_default();
        let cwd = Path::new(cwd);
        let files = [
            cwd.join(".claude/settings.local.json"),
            cwd.join(".claude/settings.json"),
            home.join(".claude/settings.json"),
        ];
        let texts: Vec<String> = files
            .iter()
            .filter_map(|f| std::fs::read_to_string(f).ok())
            .collect();
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        crate::application::activity::claude_launch_model(&argv, env.as_deref(), &texts)
    }
    /// A conversation resumes where a transcript holds it: `claude --resume`
    /// on a missing one exits into a dead terminal.
    fn resume_target(
        &self,
        s: &Settings,
        cwd: &str,
        conversation: &str,
        known: &dyn Fn(&str) -> bool,
    ) -> Option<String> {
        let projects = s.home.join("projects");
        (known(conversation) || transcript_exists(&projects, cwd, conversation))
            .then(|| conversation.to_string())
    }
    /// `claude --resume` forks: the conversation moves to a new id.
    fn latest_conversation(&self, s: &Settings, cwd: &str, id: &str) -> Option<String> {
        Some(crate::infrastructure::hooks::registry::chase_resume_forks(
            &s.home.join("projects"),
            cwd,
            id,
        ))
    }
}

/// Whether a non-empty transcript of `session_id` is under the cwd's project
/// folder, as given or resolved: `claude --resume` fails on an empty one.
pub fn transcript_exists(projects: &Path, cwd: &str, session_id: &str) -> bool {
    let mut dirs = Vec::new();
    if !cwd.is_empty() {
        dirs.push(encode_project_dir(cwd));
        if let Ok(canon) = std::fs::canonicalize(cwd) {
            let enc = encode_project_dir(&canon.to_string_lossy());
            if !dirs.contains(&enc) {
                dirs.push(enc);
            }
        }
    }
    dirs.iter().any(|d| {
        let f = projects.join(d).join(format!("{session_id}.jsonl"));
        std::fs::metadata(&f).map(|m| m.len() > 0).unwrap_or(false)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claude_transcript_is_resumable_only_when_non_empty() {
        let dir = tempfile::TempDir::new().unwrap();
        let cwd = "/Users/me/proj";
        let sid = "019ed532-ade6-73a1-acfb-6a58581065c7";
        let proj_dir = dir.path().join(encode_project_dir(cwd));
        std::fs::create_dir_all(&proj_dir).unwrap();
        assert!(!transcript_exists(dir.path(), cwd, sid));
        let jsonl = proj_dir.join(format!("{sid}.jsonl"));
        std::fs::write(&jsonl, b"").unwrap();
        assert!(!transcript_exists(dir.path(), cwd, sid));
        std::fs::write(&jsonl, b"{\"type\":\"user\"}\n").unwrap();
        assert!(transcript_exists(dir.path(), cwd, sid));
        assert!(!transcript_exists(dir.path(), "/other/dir", sid));
    }
}
