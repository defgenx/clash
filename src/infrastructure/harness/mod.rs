//! The IO half of each harness (`application::harness` is the pure half): a
//! [`Runtime`] per agent CLI, in its own file — where its settings, sessions,
//! transcripts and model catalog live on this machine. A new agent CLI is
//! one more implementation and one arm of [`of`].
//! Adding a harness: `docs/harnesses.md`.

pub mod claude;
pub mod hermes;
pub mod omp;

use std::path::PathBuf;

use crate::application::harness::ModelOption;
use crate::domain::entities::AgentKind;
use crate::infrastructure::config::Config;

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

/// One harness's settings, read from config.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    /// The binary to spawn.
    pub bin: String,
    /// Where the CLI keeps its sessions, skills and config.
    pub home: PathBuf,
    /// The model a workflow session leads on; empty = its own default.
    pub lead: String,
    /// The config key `lead` comes from.
    pub lead_setting: &'static str,
    /// The model its subagents are pinned to; empty = unpinned.
    pub subagent: String,
}

/// One agent CLI's files and processes. A method with a default is one the
/// CLI has nothing for.
pub trait Runtime: Sync {
    fn kind(&self) -> AgentKind;
    /// Its settings, from `cfg`.
    fn settings(&self, cfg: &Config) -> Settings;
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
