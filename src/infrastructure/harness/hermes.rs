//! Hermes's files: its SQLite store, read-only (`infrastructure::hermes`).

pub mod store;

use std::path::{Path, PathBuf};

use super::{ran_ok, Reporting, Runtime, SessionStore, Settings};
use crate::application::conversation_search::{Query, SearchReport};
use crate::infrastructure::conversation_search::Limit;
use std::time::Duration;

use crate::application::agent_browser::{McpServer, McpState};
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
    /// Hermes keeps MCP servers in its config, which clash never edits: its
    /// own `hermes mcp list|add|remove` read and write it.
    fn mcp_state(&self, s: &Settings, name: &str) -> McpState {
        let mut cmd = std::process::Command::new(&s.bin);
        cmd.args(["mcp", "list"]);
        match run_bounded(cmd, Duration::from_secs(20)) {
            Ok(ran) if crate::application::harness::hermes::lists_mcp_server(&ran.stdout, name) => {
                McpState::Added
            }
            Ok(ran) if ran.success => McpState::Missing,
            Ok(ran) => McpState::Unavailable {
                reason: format!("`hermes mcp list` failed: {}", ran.stderr.trim()),
            },
            Err(e) => McpState::Unavailable { reason: e },
        }
    }
    fn add_mcp(&self, s: &Settings, server: &McpServer) -> Result<(), String> {
        // `hermes mcp add` asks whether to enable the server's tools: yes.
        let mut cmd = std::process::Command::new("sh");
        cmd.args([
            "-c",
            r#"bin="$1"; name="$2"; command="$3"; shift 3; printf 'Y\n' | "$bin" mcp add "$name" --command "$command" --args "$@""#,
            "sh",
            &s.bin,
            server.name,
            &server.command,
        ])
        .args(&server.args);
        let ran = run_bounded(cmd, Duration::from_secs(90))?;
        if ran.stdout.contains("Cancelled") {
            return Err("`hermes mcp add` was cancelled".into());
        }
        ran_ok(ran, "hermes mcp add")
    }
    fn remove_mcp(&self, s: &Settings, name: &str) -> Result<(), String> {
        let mut cmd = std::process::Command::new(&s.bin);
        cmd.args(["mcp", "remove", name]);
        ran_ok(
            run_bounded(cmd, Duration::from_secs(30))?,
            "hermes mcp remove",
        )
    }
    /// Its `clash` category, which is also where Hermes's own setup imports
    /// clash's skills from `~/.claude/skills`: Hermes treats two skills of
    /// one name as ambiguous, so clash manages that folder.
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
    /// One indexed database answers at once, so `limit` has nothing to stop.
    fn search(&self, home: &Path, query: &Query, _limit: &Limit) -> SearchReport {
        hermes::search(home, self.kind(), query)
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
