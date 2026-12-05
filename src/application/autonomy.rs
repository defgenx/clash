//! How freely an agent session may use its tools, in clash's own words, and
//! what each agent CLI makes of it. A level an agent CLI has no equivalent
//! for maps to its nearest *safer* mode, and says so (`Mapping::exact`).
//! Contract: `docs/keepers.md` → *Autonomy*.

use crate::domain::entities::AgentKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Autonomy {
    /// Reads and reports; changes nothing without asking.
    Look,
    /// Asks before each tool that changes something.
    Ask,
    /// Edits files on its own; asks before commands.
    Edits,
    /// Decides on its own, with the agent's own safety checks.
    Auto,
    /// No checks at all — for sandboxes.
    Full,
}

pub const ALL: [Autonomy; 5] = [
    Autonomy::Look,
    Autonomy::Ask,
    Autonomy::Edits,
    Autonomy::Auto,
    Autonomy::Full,
];

impl Autonomy {
    /// The stored spelling, plus the keeper's former `permission` values
    /// (`plan`, `edits`, `ask`). Empty reads as `Ask`, which is what a
    /// keeper written before the field ran with.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim() {
            "" | "ask" => Self::Ask,
            "look" | "plan" => Self::Look,
            "edits" => Self::Edits,
            "auto" => Self::Auto,
            "full" => Self::Full,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Look => "look",
            Self::Ask => "ask",
            Self::Edits => "edits",
            Self::Auto => "auto",
            Self::Full => "full",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Look => "Look only",
            Self::Ask => "Ask first",
            Self::Edits => "Edit files",
            Self::Auto => "Auto",
            Self::Full => "No checks",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Look => "Reads and reports; changes nothing without asking.",
            Self::Ask => "Stops before every change and waits for you — it shows in the Inbox.",
            Self::Edits => "Edits files on its own, asks before running commands.",
            Self::Auto => "Works on its own and never asks you, nor do the sessions it starts; the agent's safety checks block risky actions.",
            Self::Full => "No checks at all. Only in a sandbox.",
        }
    }
}

/// One level on one agent CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapping {
    /// Added to the agent's command line.
    pub flags: Vec<String>,
    /// The CLI's own mode, in its words (`--permission-mode auto`).
    pub native: String,
    /// False when the CLI has no equivalent and `flags` is its nearest safer
    /// mode.
    pub exact: bool,
}

fn exact(flags: &[&str]) -> Mapping {
    Mapping {
        flags: flags.iter().map(|s| s.to_string()).collect(),
        native: if flags.is_empty() {
            "its default".into()
        } else {
            flags.join(" ")
        },
        exact: true,
    }
}

fn nearest(flags: &[&str]) -> Mapping {
    Mapping {
        exact: false,
        ..exact(flags)
    }
}

/// What `level` is on `agent`.
pub fn mapping(agent: AgentKind, level: Autonomy) -> Mapping {
    use Autonomy::*;
    match agent {
        AgentKind::Claude => match level {
            // Plan mode writes nothing at all — not even a keeper's own
            // notebook — so Look asks before every change instead.
            Look => Mapping {
                native: "its default: asks before every change".into(),
                ..nearest(&[])
            },
            Ask => exact(&[]),
            Edits => exact(&["--permission-mode", "acceptEdits"]),
            Auto => exact(&["--permission-mode", "auto"]),
            Full => exact(&["--permission-mode", "bypassPermissions"]),
        },
        // OMP has no read-only start; asking before every tool is the
        // closest thing that changes nothing unseen.
        AgentKind::Omp => match level {
            Look => nearest(&["--approval-mode=always-ask"]),
            Ask => exact(&["--approval-mode=always-ask"]),
            Edits => exact(&["--approval-mode=write"]),
            Auto => nearest(&["--approval-mode=write"]),
            Full => exact(&["--approval-mode=yolo"]),
        },
        // Hermes only knows asking (its default) and `--yolo`.
        AgentKind::Hermes => match level {
            Full => exact(&["--yolo"]),
            Ask => exact(&[]),
            Look | Edits | Auto => nearest(&[]),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_level_maps_on_every_agent_and_never_to_something_looser() {
        for agent in [AgentKind::Claude, AgentKind::Omp, AgentKind::Hermes] {
            for level in ALL {
                let m = mapping(agent, level);
                let loose = m
                    .flags
                    .iter()
                    .any(|f| f.contains("yolo") || f == "bypassPermissions");
                assert_eq!(loose, level == Autonomy::Full, "{agent:?} {level:?}");
            }
        }
        assert!(mapping(AgentKind::Claude, Autonomy::Auto).exact);
        assert_eq!(
            mapping(AgentKind::Claude, Autonomy::Auto).native,
            "--permission-mode auto"
        );
        assert!(!mapping(AgentKind::Hermes, Autonomy::Auto).exact);
        assert!(!mapping(AgentKind::Omp, Autonomy::Look).exact);
    }

    #[test]
    fn the_old_permission_values_still_read() {
        assert_eq!(Autonomy::parse(""), Some(Autonomy::Ask));
        assert_eq!(Autonomy::parse("plan"), Some(Autonomy::Look));
        assert_eq!(Autonomy::parse("edits"), Some(Autonomy::Edits));
        assert_eq!(Autonomy::parse("yolo"), None);
        for l in ALL {
            assert_eq!(Autonomy::parse(l.as_str()), Some(l));
        }
    }
}
