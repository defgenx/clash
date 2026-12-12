//! What a clash team asks of each agent CLI (`docs/teams.md` → *Agents*):
//! which models a role may name, and the flags its model, effort and tool
//! limits become. A team's members are ordinary clash sessions, so a team
//! may mix agents; adding an agent is one more impl and one arm of
//! [`harness`]. Pure.

use crate::domain::entities::AgentKind;

/// The efforts a role may name; every agent takes all of them.
pub const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

/// One agent CLI, as a team member runs on it.
pub trait TeamHarness: Sync {
    fn kind(&self) -> AgentKind;
    fn label(&self) -> &'static str;
    /// Whether a role may name `model` (empty = the agent's default).
    fn valid_model(&self, model: &str) -> bool;
    /// What [`Self::valid_model`] accepts, for an error message.
    fn model_hint(&self) -> &'static str;
    /// The effort flag for one of [`EFFORTS`].
    fn effort_args(&self, effort: &str) -> Vec<String>;
    /// The flags that keep a member to `tools` and away from `disallowed`,
    /// as far as this agent can enforce them.
    fn tool_args(&self, tools: &[String], disallowed: &[String]) -> Vec<String>;
    /// Whether [`Self::tool_args`] enforces each list; one it does not is
    /// asked of the member in its brief instead.
    fn enforces(&self) -> Enforces;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Enforces {
    pub tools: bool,
    pub disallowed: bool,
}

/// The harness of `kind`: the one place a team matches an agent kind.
pub fn harness(kind: AgentKind) -> &'static dyn TeamHarness {
    match kind {
        AgentKind::Claude => &Claude,
        AgentKind::Omp => &Omp,
        AgentKind::Hermes => &Hermes,
    }
}

/// A member's flags: model, effort and tool limits, in that order.
pub fn member_args(
    kind: AgentKind,
    model: &str,
    effort: &str,
    tools: &[String],
    disallowed: &[String],
) -> Vec<String> {
    let h = harness(kind);
    let mut out = crate::application::harness::model_args(kind, model);
    if EFFORTS.contains(&effort) {
        out.extend(h.effort_args(effort));
    }
    out.extend(h.tool_args(tools, disallowed));
    out
}

/// A model id of one token, nothing a shell or YAML could read as more.
fn model_token(m: &str) -> bool {
    m.is_empty()
        || (m.len() <= 120
            && m.chars().any(|c| c.is_ascii_alphabetic())
            && m.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-:/@[]+".contains(&b)))
}

/// A tool entry's name: `Bash(git diff *)` → `Bash`.
fn tool_name(t: &str) -> &str {
    t.split('(').next().unwrap_or(t).trim()
}

/// Built-in tool names, deduplicated: MCP tools (`mcp__…`) are not built in.
fn builtin_names(tools: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tools {
        let n = tool_name(t);
        if !n.is_empty() && !n.starts_with("mcp__") && !out.iter().any(|o| o == n) {
            out.push(n.to_string());
        }
    }
    out
}

struct Claude;
struct Omp;
struct Hermes;

impl TeamHarness for Claude {
    fn kind(&self) -> AgentKind {
        AgentKind::Claude
    }
    fn label(&self) -> &'static str {
        "Claude Code"
    }
    fn valid_model(&self, model: &str) -> bool {
        crate::application::teams::valid_model(model)
    }
    fn model_hint(&self) -> &'static str {
        "sonnet, opus, haiku, fable, inherit or a model id"
    }
    fn effort_args(&self, effort: &str) -> Vec<String> {
        vec!["--effort".into(), effort.into()]
    }
    /// `--tools` limits the built-in tools; `--disallowedTools` takes rules.
    fn tool_args(&self, tools: &[String], disallowed: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        let names = builtin_names(tools);
        if !names.is_empty() {
            out.push("--tools".into());
            out.push(names.join(","));
        }
        if !disallowed.is_empty() {
            out.push("--disallowedTools".into());
            out.extend(disallowed.iter().cloned());
        }
        out
    }
    fn enforces(&self) -> Enforces {
        Enforces {
            tools: true,
            disallowed: true,
        }
    }
}

impl TeamHarness for Omp {
    fn kind(&self) -> AgentKind {
        AgentKind::Omp
    }
    fn label(&self) -> &'static str {
        "OMP"
    }
    fn valid_model(&self, model: &str) -> bool {
        model_token(model)
    }
    fn model_hint(&self) -> &'static str {
        "a model omp knows (opus, openai/gpt-5.2…), one word"
    }
    fn effort_args(&self, effort: &str) -> Vec<String> {
        vec![format!("--thinking={effort}")]
    }
    fn tool_args(&self, tools: &[String], _disallowed: &[String]) -> Vec<String> {
        let names = builtin_names(tools);
        if names.is_empty() {
            Vec::new()
        } else {
            vec![format!("--tools={}", names.join(","))]
        }
    }
    fn enforces(&self) -> Enforces {
        Enforces {
            tools: true,
            disallowed: false,
        }
    }
}

impl TeamHarness for Hermes {
    fn kind(&self) -> AgentKind {
        AgentKind::Hermes
    }
    fn label(&self) -> &'static str {
        "Hermes"
    }
    fn valid_model(&self, model: &str) -> bool {
        model_token(model)
    }
    fn model_hint(&self) -> &'static str {
        "a model Hermes knows, optionally provider:model, one word"
    }
    fn effort_args(&self, effort: &str) -> Vec<String> {
        vec!["--reasoning".into(), effort.into()]
    }
    /// Hermes groups tools in toolsets, which a role's tool names are not.
    fn tool_args(&self, _tools: &[String], _disallowed: &[String]) -> Vec<String> {
        Vec::new()
    }
    fn enforces(&self) -> Enforces {
        Enforces {
            tools: false,
            disallowed: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn each_agent_turns_a_role_into_its_own_flags() {
        let tools = v(&["Read", "Bash(git diff *)", "mcp__gh__pr", "Read"]);
        let no = v(&["Bash(rm *)"]);
        assert_eq!(
            member_args(AgentKind::Claude, "opus", "high", &tools, &no),
            v(&[
                "--model",
                "opus",
                "--effort",
                "high",
                "--tools",
                "Read,Bash",
                "--disallowedTools",
                "Bash(rm *)"
            ])
        );
        assert_eq!(
            member_args(AgentKind::Omp, "openai/gpt-5.2", "max", &tools, &no),
            v(&[
                "--model",
                "openai/gpt-5.2",
                "--thinking=max",
                "--tools=Read,Bash"
            ])
        );
        assert_eq!(
            member_args(AgentKind::Hermes, "openrouter:x/y", "low", &tools, &no),
            v(&[
                "--provider",
                "openrouter",
                "--model",
                "x/y",
                "--reasoning",
                "low"
            ])
        );
    }

    #[test]
    fn nothing_named_adds_no_flag_and_an_unknown_effort_is_dropped() {
        for k in [AgentKind::Claude, AgentKind::Omp, AgentKind::Hermes] {
            assert!(member_args(k, "", "", &[], &[]).is_empty());
            assert!(member_args(k, "", "ultra", &[], &[]).is_empty());
        }
    }

    #[test]
    fn models_are_checked_by_the_agent_that_runs_them() {
        let claude = harness(AgentKind::Claude);
        let omp = harness(AgentKind::Omp);
        assert!(claude.valid_model("") && claude.valid_model("sonnet"));
        assert!(omp.valid_model("openai/gpt-5.2+fast"));
        assert!(!omp.valid_model("two words"));
        assert!(!harness(AgentKind::Hermes).valid_model("a;b"));
        assert_eq!(harness(AgentKind::Omp).kind(), AgentKind::Omp);
    }
}
