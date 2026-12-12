//! What a keeper may be set to on each agent CLI: the models clash offers
//! and the autonomy levels with what each becomes there. The GUI's keeper
//! form shows exactly these, and `save_keeper` accepts nothing else. OMP and
//! Hermes offer the models their own catalogs list (OpenRouter's included),
//! and a model becomes its flags in one place, [`model_args`].
//! Contract: `docs/keepers.md` → *Agent and model*.

use serde::Serialize;

use crate::application::autonomy::{self, Autonomy};
use crate::domain::entities::AgentKind;

/// The models already configured for workflows, offered beside the presets,
/// and what each agent CLI's own catalog lists.
#[derive(Debug, Clone, Default)]
pub struct ConfiguredModels {
    /// `workflows.omp_model`.
    pub omp: String,
    /// `workflows.hermes_model`.
    pub hermes: String,
    /// `workflows.lead_model` (Claude Code).
    pub lead: String,
    /// `omp models --json`, parsed by [`parse_omp_models`].
    pub omp_catalog: Vec<ModelOption>,
    /// Hermes's provider model cache, parsed by [`parse_hermes_models`].
    pub hermes_catalog: Vec<ModelOption>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    /// What is stored on the keeper; empty = the agent's own default.
    pub value: String,
    pub label: String,
    pub detail: String,
    /// The provider it runs on (`openrouter`, `anthropic`…); empty for
    /// clash's own presets.
    pub group: String,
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
    /// What a keeper left on *Default* runs on: clash's setting for this
    /// agent, empty when none is set (the agent CLI's own default).
    pub default_model: String,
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

/// The name Claude Code shows for one of its model ids, and the id of a
/// name; `None` for a model clash does not list.
pub fn claude_model_name(id: &str) -> Option<&'static str> {
    CLAUDE_MODELS
        .iter()
        .find(|(v, _)| *v == id)
        .map(|(_, l)| *l)
}

pub fn claude_model_id(name: &str) -> Option<&'static str> {
    CLAUDE_MODELS
        .iter()
        .find(|(_, l)| l.eq_ignore_ascii_case(name))
        .map(|(v, _)| *v)
}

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
        group: String::new(),
    }
}

/// A token that can ride argv as one value: no whitespace, not a flag.
fn plain_token(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && !s.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// A provider name as Hermes spells them: `openrouter`, `claude-subscription-…`.
fn provider_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The chat models `omp models --json` lists, each by its exact selector
/// (`openrouter/anthropic/claude-…`), grouped by provider. Unreadable JSON
/// lists nothing.
pub fn parse_omp_models(json: &str) -> Vec<ModelOption> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mut out: Vec<ModelOption> = Vec::new();
    for m in v["models"].as_array().into_iter().flatten() {
        let kind = m["kind"].as_str().unwrap_or("chat");
        let selector = m["selector"].as_str().unwrap_or("").trim();
        if kind != "chat" || !plain_token(selector) || out.iter().any(|o| o.value == selector) {
            continue;
        }
        let provider = m["provider"].as_str().unwrap_or("").trim();
        let name = m["name"].as_str().map(str::trim).filter(|n| !n.is_empty());
        out.push(ModelOption {
            value: selector.into(),
            label: name.unwrap_or(selector).into(),
            detail: selector.into(),
            group: provider.into(),
        });
    }
    out
}

/// The models Hermes's provider cache (`provider_models_cache.json`: one
/// `{ models: [...] }` per provider) lists, each as `provider:model` so the
/// launch can name both.
pub fn parse_hermes_models(json: &str) -> Vec<ModelOption> {
    let Ok(serde_json::Value::Object(providers)) = serde_json::from_str(json) else {
        return Vec::new();
    };
    let mut out: Vec<ModelOption> = Vec::new();
    for (provider, entry) in &providers {
        if !provider_name(provider) {
            continue;
        }
        for m in entry["models"].as_array().into_iter().flatten() {
            let Some(id) = m.as_str().map(str::trim).filter(|id| plain_token(id)) else {
                continue;
            };
            let value = format!("{provider}:{id}");
            if out.iter().any(|o| o.value == value) {
                continue;
            }
            out.push(ModelOption {
                detail: format!("--provider {provider} --model {id}"),
                value,
                label: id.into(),
                group: provider.clone(),
            });
        }
    }
    out
}

/// Hermes's `model` on `provider` as its model list names it
/// (`provider:model`, [`parse_hermes_models`]), or the model alone when the
/// provider is not one a list could name.
pub fn hermes_model_value(provider: &str, model: &str) -> String {
    let (provider, model) = (provider.trim(), model.trim());
    if provider_name(provider) && plain_token(model) {
        format!("{provider}:{model}")
    } else {
        model.to_string()
    }
}

/// The flags that run `model` on `agent`. A Hermes model may name its
/// provider (`openrouter:anthropic/claude-…`, split at the first `:`), which
/// becomes `--provider`; everything else is `--model <model>` as written.
pub fn model_args(agent: AgentKind, model: &str) -> Vec<String> {
    let model = model.trim();
    if model.is_empty() {
        return Vec::new();
    }
    if agent == AgentKind::Hermes {
        if let Some((provider, id)) = model.split_once(':') {
            if provider_name(provider) && plain_token(id) {
                return vec![
                    "--provider".into(),
                    provider.into(),
                    "--model".into(),
                    id.into(),
                ];
            }
        }
    }
    vec!["--model".into(), model.into()]
}

/// Appends a configured model unless it is empty or already offered.
fn push_configured(models: &mut Vec<ModelOption>, value: &str, setting: &str) {
    let value = value.trim();
    if !value.is_empty() && !models.iter().any(|m| m.value == value) {
        models.push(model(value, value, &format!("from {setting}")));
    }
}

fn push_catalog(models: &mut Vec<ModelOption>, catalog: &[ModelOption]) {
    for m in catalog {
        if !models.iter().any(|o| o.value == m.value) {
            models.push(m.clone());
        }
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
            push_catalog(&mut out, &cfg.omp_catalog);
        }
        AgentKind::Hermes => {
            push_configured(&mut out, &cfg.hermes, "workflows.hermes_model");
            push_catalog(&mut out, &cfg.hermes_catalog);
        }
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
            default_model: match agent {
                AgentKind::Claude => &cfg_models.lead,
                AgentKind::Omp => &cfg_models.omp,
                AgentKind::Hermes => &cfg_models.hermes,
            }
            .trim()
            .to_string(),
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

    #[test]
    fn each_agent_names_its_configured_default_model() {
        let cfg = ConfiguredModels {
            lead: " claude-opus-5-5 ".into(),
            omp: "opus".into(),
            ..Default::default()
        };
        let defaults: Vec<String> = opts(&cfg).into_iter().map(|o| o.default_model).collect();
        assert_eq!(defaults, ["claude-opus-5-5", "opus", ""]);
    }

    fn values(o: &HarnessOptions) -> Vec<&str> {
        o.models.iter().map(|m| m.value.as_str()).collect()
    }

    #[test]
    fn each_agent_offers_its_own_models_and_levels() {
        let cfg = ConfiguredModels {
            omp: "gpt-5".into(),
            lead: "claude-opus-5-5".into(),
            ..Default::default()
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
            ..Default::default()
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

    #[test]
    fn omp_offers_every_chat_model_its_catalog_lists() {
        let json = r#"{"models":[
            {"provider":"openrouter","kind":"chat","selector":"openrouter/anthropic/claude-fable-5.2","name":"Claude Fable 5.2"},
            {"provider":"openrouter","kind":"image","selector":"openrouter/x/img"},
            {"provider":"amazon-bedrock","kind":"chat","selector":"amazon-bedrock/anthropic.claude-haiku"},
            {"provider":"openrouter","kind":"chat","selector":"openrouter/anthropic/claude-fable-5.2"},
            {"provider":"evil","kind":"chat","selector":"--yolo"}
        ]}"#;
        let cat = parse_omp_models(json);
        assert_eq!(
            cat.iter()
                .map(|m| (m.value.as_str(), m.label.as_str(), m.group.as_str()))
                .collect::<Vec<_>>(),
            [
                (
                    "openrouter/anthropic/claude-fable-5.2",
                    "Claude Fable 5.2",
                    "openrouter"
                ),
                (
                    "amazon-bedrock/anthropic.claude-haiku",
                    "amazon-bedrock/anthropic.claude-haiku",
                    "amazon-bedrock"
                ),
            ]
        );
        assert!(parse_omp_models("not json").is_empty());
        let o = opts(&ConfiguredModels {
            omp_catalog: cat,
            ..Default::default()
        });
        assert_eq!(
            values(&o[1]),
            [
                "",
                "opus",
                "sonnet",
                "openrouter/anthropic/claude-fable-5.2",
                "amazon-bedrock/anthropic.claude-haiku"
            ]
        );
        assert!(model_allowed(
            &o,
            "omp",
            "openrouter/anthropic/claude-fable-5.2",
            ""
        ));
        assert!(!model_allowed(&o, "omp", "openrouter/made/up", ""));
    }

    #[test]
    fn a_hermes_model_is_named_as_its_list_names_it() {
        assert_eq!(
            hermes_model_value("openrouter", "z-ai/glm-5.3"),
            "openrouter:z-ai/glm-5.3"
        );
        assert_eq!(hermes_model_value("", "opus"), "opus");
        assert_eq!(hermes_model_value("../evil", "opus"), "opus");
        assert_eq!(hermes_model_value("anthropic", "bad id"), "bad id");
    }

    #[test]
    fn hermes_offers_each_providers_models_with_the_provider() {
        let json = r#"{
            "openrouter": {"fp": "x", "models": ["anthropic/claude-fable-5.2", "meta/llama:free", "bad id"]},
            "anthropic": {"models": ["claude-fable-5-2"]},
            "../evil": {"models": ["x"]}
        }"#;
        let cat = parse_hermes_models(json);
        let vals: Vec<&str> = cat.iter().map(|m| m.value.as_str()).collect();
        assert!(vals.contains(&"openrouter:anthropic/claude-fable-5.2"));
        assert!(vals.contains(&"openrouter:meta/llama:free"));
        assert!(vals.contains(&"anthropic:claude-fable-5-2"));
        assert_eq!(vals.len(), 3);
        let or = cat
            .iter()
            .find(|m| m.value == "openrouter:anthropic/claude-fable-5.2")
            .unwrap();
        assert_eq!(
            (or.label.as_str(), or.group.as_str()),
            ("anthropic/claude-fable-5.2", "openrouter")
        );
        assert!(parse_hermes_models("[]").is_empty());
        let o = opts(&ConfiguredModels {
            hermes_catalog: cat,
            ..Default::default()
        });
        assert!(model_allowed(
            &o,
            "hermes",
            "openrouter:anthropic/claude-fable-5.2",
            ""
        ));
    }

    #[test]
    fn a_model_becomes_its_flags_per_agent() {
        assert!(model_args(AgentKind::Hermes, " ").is_empty());
        assert_eq!(
            model_args(AgentKind::Hermes, "openrouter:anthropic/claude-fable-5.2"),
            [
                "--provider",
                "openrouter",
                "--model",
                "anthropic/claude-fable-5.2"
            ]
        );
        assert_eq!(
            model_args(AgentKind::Hermes, "openrouter:meta/llama:free"),
            ["--provider", "openrouter", "--model", "meta/llama:free"]
        );
        assert_eq!(
            model_args(AgentKind::Hermes, "anthropic/claude-opus-4.6"),
            ["--model", "anthropic/claude-opus-4.6"]
        );
        assert_eq!(
            model_args(AgentKind::Omp, "openrouter/anthropic/claude-fable-5.2"),
            ["--model", "openrouter/anthropic/claude-fable-5.2"]
        );
        assert_eq!(
            model_args(AgentKind::Claude, "claude-opus-5-5"),
            ["--model", "claude-opus-5-5"]
        );
    }
}
