//! Claude Code's files: transcripts under `<home>/projects`.

use super::{Runtime, Settings};
use crate::domain::entities::AgentKind;
use crate::infrastructure::config::Config;

pub struct Claude;

impl Runtime for Claude {
    fn kind(&self) -> AgentKind {
        AgentKind::Claude
    }
    fn settings(&self, cfg: &Config) -> Settings {
        Settings {
            bin: cfg.general.claude_bin.clone(),
            home: cfg.claude_dir(),
            lead: cfg.workflows.lead_model.clone(),
            lead_setting: "workflows.lead_model",
            subagent: cfg.workflows.subagent_model.clone(),
        }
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
        (known(conversation)
            || crate::infrastructure::agent::claude_transcript_exists(&projects, cwd, conversation))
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
