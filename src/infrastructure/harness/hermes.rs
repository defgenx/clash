//! Hermes's files: its SQLite store, read-only (`infrastructure::hermes`).

use super::{Runtime, Settings};
use crate::application::harness::ModelOption;
use crate::domain::entities::AgentKind;
use crate::infrastructure::config::Config;
use crate::infrastructure::hermes;

pub struct Hermes;

impl Runtime for Hermes {
    fn kind(&self) -> AgentKind {
        AgentKind::Hermes
    }
    /// Its subagents follow its own `delegation.model`: no setting pins them.
    fn settings(&self, cfg: &Config) -> Settings {
        Settings {
            bin: cfg.general.hermes_bin.clone(),
            home: cfg.hermes_home(),
            lead: cfg.workflows.hermes_model.clone(),
            lead_setting: "workflows.hermes_model",
            subagent: String::new(),
        }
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
