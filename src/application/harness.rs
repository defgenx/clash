//! What a keeper may be set to on each agent CLI: the models clash offers
//! and the autonomy levels with what each becomes there. The GUI's keeper
//! form shows exactly these, and `save_keeper` accepts nothing else.
//! Contract: `docs/keepers.md` → *Agent and model*.

use serde::Serialize;

use crate::application::autonomy::{self, Autonomy};
use crate::domain::entities::AgentKind;

/// The models already configured for workflows, offered beside the presets.
#[derive(Debug, Clone, Default)]
pub struct ConfiguredModels {
    /// `workflows.omp_model`.
    pub omp: String,
    /// `workflows.hermes_model`.
    pub hermes: String,
    /// `workflows.lead_model` (Claude Code).
    pub lead: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    /// What is stored on the keeper; empty = the agent's own default.
    pub value: String,
    pub label: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutonomyOption {
    pub level: &'static str,
    pub label: &'static str,
    pub detail: &'static str,
    /// The agent's own mode, in its words.
    pub native: String,
    /// False when the agent has no equivalent and `native` is its nearest
    /// safer mode.
    pub exact: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessOptions {
    pub agent: &'static str,
    pub label: &'static str,
    pub installed: bool,
    pub models: Vec<ModelOption>,
    pub autonomy: Vec<AutonomyOption>,
    pub default_autonomy: &'static str,
}

pub const AGENTS: [AgentKind; 3] = [AgentKind::Claude, AgentKind::Omp, AgentKind::Hermes];

const CLAUDE_MODELS: [(&str, &str); 4] = [
    ("claude-opus-5-5", "Opus 5.5"),
    ("claude-sonnet-5-5", "Sonnet 5.5"),
    ("claude-haiku-5-5", "Haiku 5.5"),
    ("claude-fable-5-2", "Fable 5.2"),
];

pub fn agent_label(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => "Claude Code",
        AgentKind::Omp => "OMP",
        AgentKind::Hermes => "Hermes",
    }
}

fn model(value: &str, label: &str, detail: &str) -> ModelOption {
    ModelOption {
        value: value.into(),
        label: label.into(),
        detail: detail.into(),
    }
}

/// Appends a configured model unless it is empty or already offered.
fn push_configured(models: &mut Vec<ModelOption>, value: &str, setting: &str) {
    let value = value.trim();
    if !value.is_empty() && !models.iter().any(|m| m.value == value) {
        models.push(model(value, value, &format!("from {setting}")));
    }
}

fn models_for(agent: AgentKind, cfg: &ConfiguredModels) -> Vec<ModelOption> {
    let mut out = vec![model("", "Default", "the agent's own default model")];
    match agent {
        AgentKind::Claude => {
            for (value, label) in CLAUDE_MODELS {
                out.push(model(value, label, value));
            }
            push_configured(&mut out, &cfg.lead, "workflows.lead_model");
        }
        AgentKind::Omp => {
            push_configured(&mut out, &cfg.omp, "workflows.omp_model");
            for value in ["opus", "sonnet"] {
                if !out.iter().any(|m| m.value == value) {
                    out.push(model(value, value, "OMP model alias"));
                }
            }
        }
        AgentKind::Hermes => push_configured(&mut out, &cfg.hermes, "workflows.hermes_model"),
    }
    out
}

fn default_autonomy(agent: AgentKind) -> Autonomy {
    match agent {
        AgentKind::Claude => Autonomy::Auto,
        AgentKind::Omp | AgentKind::Hermes => Autonomy::Ask,
    }
}

pub fn keeper_options(
    installed: impl Fn(AgentKind) -> bool,
    cfg_models: &ConfiguredModels,
) -> Vec<HarnessOptions> {
    AGENTS
        .into_iter()
        .map(|agent| HarnessOptions {
            agent: agent.as_str(),
            label: agent_label(agent),
            installed: installed(agent),
            models: models_for(agent, cfg_models),
            autonomy: autonomy::ALL
                .into_iter()
                .map(|level| {
                    let m = autonomy::mapping(agent, level);
                    AutonomyOption {
                        level: level.as_str(),
                        label: level.label(),
                        detail: level.detail(),
                        native: m.native,
                        exact: m.exact,
                    }
                })
                .collect(),
            default_autonomy: default_autonomy(agent).as_str(),
        })
        .collect()
}

/// Whether `model` may be saved for `agent`: one clash offers, or the one
/// the keeper already had (so a setting that was changed since does not
/// lock the keeper's form).
pub fn model_allowed(options: &[HarnessOptions], agent: &str, model: &str, previous: &str) -> bool {
    let model = model.trim();
    options
        .iter()
        .find(|o| o.agent == agent.trim())
        .is_some_and(|o| o.models.iter().any(|m| m.value == model) || model == previous.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(cfg: &ConfiguredModels) -> Vec<HarnessOptions> {
        keeper_options(|a| a == AgentKind::Claude, cfg)
    }

    fn values(o: &HarnessOptions) -> Vec<&str> {
        o.models.iter().map(|m| m.value.as_str()).collect()
    }

    #[test]
    fn each_agent_offers_its_own_models_and_levels() {
        let cfg = ConfiguredModels {
            omp: "gpt-5".into(),
            hermes: String::new(),
            lead: "claude-opus-5-5".into(),
        };
        let o = opts(&cfg);
        assert_eq!(
            o.iter()
                .map(|o| (o.agent, o.label, o.installed))
                .collect::<Vec<_>>(),
            [
                ("claude", "Claude Code", true),
                ("omp", "OMP", false),
                ("hermes", "Hermes", false)
            ]
        );
        assert_eq!(
            values(&o[0]),
            [
                "",
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-haiku-5-5",
                "claude-fable-5-2"
            ]
        );
        assert_eq!(o[0].models[1].label, "Opus 5.5");
        assert_eq!(values(&o[1]), ["", "gpt-5", "opus", "sonnet"]);
        assert_eq!(values(&o[2]), [""]);
        assert_eq!(o[0].default_autonomy, "auto");
        assert_eq!(o[1].default_autonomy, "ask");
        assert_eq!(o[2].default_autonomy, "ask");
        for h in &o {
            assert_eq!(h.autonomy.len(), autonomy::ALL.len());
        }
        let auto = |h: &HarnessOptions| {
            h.autonomy
                .iter()
                .find(|a| a.level == "auto")
                .cloned()
                .unwrap()
        };
        assert!(auto(&o[0]).exact);
        assert!(!auto(&o[2]).exact);
        let json = serde_json::to_value(&o[0]).unwrap();
        assert_eq!(json["defaultAutonomy"], "auto");
        assert_eq!(json["models"][0]["value"], "");
    }

    #[test]
    fn a_configured_model_is_offered_once() {
        let o = opts(&ConfiguredModels {
            omp: "opus".into(),
            hermes: "nous-4".into(),
            lead: String::new(),
        });
        assert_eq!(values(&o[1]), ["", "opus", "sonnet"]);
        assert_eq!(values(&o[2]), ["", "nous-4"]);
        assert_eq!(o[2].models[1].detail, "from workflows.hermes_model");
    }

    #[test]
    fn only_offered_models_or_the_previous_one_are_saved() {
        let o = opts(&ConfiguredModels::default());
        assert!(model_allowed(&o, "claude", "claude-haiku-5-5", ""));
        assert!(model_allowed(&o, "claude", "", ""));
        assert!(!model_allowed(&o, "claude", "opus", ""));
        assert!(model_allowed(&o, "omp", "opus", ""));
        assert!(!model_allowed(&o, "hermes", "claude-opus-5-5", ""));
        assert!(model_allowed(&o, "hermes", "old-model", "old-model"));
        assert!(!model_allowed(&o, "codex", "", ""));
    }
}
