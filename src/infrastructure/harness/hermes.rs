//! Hermes's files: its SQLite store, read-only (`infrastructure::hermes`).

pub mod store;

use std::path::{Path, PathBuf};

use super::{Reporting, Runtime, SessionStore, Settings};
use std::time::Duration;

use crate::application::claude_in_chrome::{self, ChromeMcp};
use crate::application::harness::ModelOption;
use crate::application::usage::SessionUsage;
use crate::domain::entities::AgentKind;
use crate::infrastructure::config::Config;
use crate::infrastructure::connections::run_bounded;
use crate::infrastructure::hermes;

pub struct Hermes;

impl Runtime for Hermes {
    fn kind(&self) -> AgentKind {
        AgentKind::Hermes
    }
    /// Its subagents follow its own `delegation.model`: no setting pins them
    /// (`subagent_model` keeps its default).
    fn settings(&self, cfg: &Config) -> Settings {
        Settings {
            bin: cfg.general.hermes_bin.clone(),
            bin_setting: "general.hermes_bin",
            home: cfg.hermes_home(),
            lead: cfg.workflows.hermes_model.clone(),
            lead_setting: "workflows.hermes_model",
            subagent: self.subagent_model(cfg).to_string(),
            subagent_setting: "",
        }
    }
    /// Its `clash` category, which is also where Hermes's own setup imports
    /// clash's skills from `~/.claude/skills`: Hermes treats two skills of
    /// one name as ambiguous, so clash manages that folder.
    /// Hermes keeps MCP servers in its config, which clash never edits: its
    /// own `hermes mcp list` / `hermes mcp add` read and write it.
    fn chrome_mcp(&self, s: &Settings, _claude: &str) -> ChromeMcp {
        if !s.home.is_dir() {
            return ChromeMcp::Unavailable {
                reason: "Hermes is not set up on this machine".into(),
            };
        }
        let mut cmd = std::process::Command::new(&s.bin);
        cmd.args(["mcp", "list"]);
        match run_bounded(cmd, Duration::from_secs(20)) {
            Ok(ran) if claude_in_chrome::listed_by_hermes(&ran.stdout) => ChromeMcp::Added,
            Ok(ran) if ran.success => ChromeMcp::Missing,
            Ok(ran) => ChromeMcp::Unavailable {
                reason: format!("`hermes mcp list` failed: {}", ran.stderr.trim()),
            },
            Err(e) => ChromeMcp::Unavailable { reason: e },
        }
    }
    fn add_chrome_mcp(&self, s: &Settings, claude: &str) -> Result<(), String> {
        // `hermes mcp add` asks whether to enable the server's tools: yes.
        let mut cmd = std::process::Command::new("sh");
        cmd.args([
            "-c",
            r#"printf 'Y\n' | "$0" mcp add "$1" --command "$2" --args "$3""#,
            &s.bin,
            claude_in_chrome::SERVER,
            claude,
            claude_in_chrome::FLAG,
        ]);
        let ran = run_bounded(cmd, Duration::from_secs(90))?;
        if ran.success && !ran.stdout.contains("Cancelled") {
            Ok(())
        } else {
            Err(format!(
                "`hermes mcp add` did not add it: {}",
                if ran.stderr.trim().is_empty() {
                    ran.stdout.trim()
                } else {
                    ran.stderr.trim()
                }
            ))
        }
    }
    fn skills_folder(&self, home: &Path) -> Option<PathBuf> {
        home.is_dir().then(|| hermes::skills_dir(home))
    }
    /// Beside clash's category, which is clash's to rewrite.
    fn user_skills_folder(&self, home: &Path) -> Option<PathBuf> {
        home.is_dir().then(|| home.join("skills"))
    }
    /// Hermes nests its skills one category deep (`skills/<category>/<name>/`),
    /// so they are walked from its skills root, not clash's category.
    fn skill_roots(&self, folder: &Path) -> Vec<PathBuf> {
        let root = folder.parent().map(Path::to_path_buf).unwrap_or_default();
        std::iter::once(root.clone())
            .chain(
                std::fs::read_dir(&root)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir()),
            )
            .collect()
    }
    /// Adopting what Hermes's setup imported (`skills::sync_adopting`).
    fn sync_skills(&self, home: &Path) -> Option<crate::infrastructure::skills::SkillsReport> {
        let dir = self.skills_folder(home)?;
        Some(crate::infrastructure::skills::sync_adopting(
            &dir,
            self.kind(),
        ))
    }
    /// From its `sessions` table, which keeps totals per session.
    fn usage(&self, home: &Path, from_ms: i64) -> Vec<SessionUsage> {
        crate::application::harness::hermes::usage_sessions(
            &hermes::usage_rows(home, from_ms),
            from_ms,
        )
    }
    /// Its hooks run in Hermes's shared gateway, so the status comes from a
    /// plugin Hermes loads once `plugins.enabled` lists it
    /// (`hooks::ensure_hermes_plugin`).
    fn install_status_hook(&self, s: &Settings) -> std::io::Result<()> {
        if let Some(hermes::PluginState::Disabled) =
            crate::infrastructure::hooks::ensure_hermes_plugin(&s.home, &s.bin)?
        {
            tracing::info!(
                "Hermes: clash's status plugin is disabled, so Hermes sessions show no live \
                 status — `hermes plugins enable clash-status` turns it back on"
            );
        }
        Ok(())
    }
    /// `<PROVIDER>_API_KEY` in its `.env`, where `hermes setup` keeps keys.
    fn provider_key(&self, home: &Path, provider: &str) -> Option<String> {
        let name = format!("{}_API_KEY", provider.to_ascii_uppercase());
        crate::infrastructure::provider_keys::dotenv_key(home, &name)
    }
    fn reporting(&self, s: &Settings, _found: bool) -> Option<Reporting> {
        if !s.home.is_dir() {
            return None;
        }
        let installed = s.home.join("plugins").join(hermes::PLUGIN_NAME).is_dir();
        Some(Reporting::Plugin(if installed {
            hermes::plugin_state(&s.home)
        } else {
            hermes::PluginState::Absent
        }))
    }
    fn store(&self, home: &Path) -> Box<dyn SessionStore> {
        Box::new(store::Store::new(home))
    }
    fn catalog(&self, s: &Settings) -> Vec<ModelOption> {
        crate::infrastructure::model_catalog::hermes_models(&s.home)
    }
    /// A session clash named resumes by its title (the fresh argv), which
    /// Hermes resolves to the live tip; one started elsewhere by its tip's id.
    fn resume_target(
        &self,
        s: &Settings,
        _cwd: &str,
        conversation: &str,
        _known: &dyn Fn(&str) -> bool,
    ) -> Option<String> {
        let convs = hermes::load_conversations(&s.home);
        hermes::find(&convs, conversation)
            .filter(|c| !c.spawned_by_clash())
            .map(|c| c.tip.clone())
    }
    fn holds(&self, s: &Settings, id: &str) -> bool {
        hermes::find(&hermes::load_conversations(&s.home), id).is_some()
    }
}
