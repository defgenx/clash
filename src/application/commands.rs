//! The `:` commands of the TUI, as actions.

use crate::application::actions::{Action, AgentAction, NavAction, UiAction};
use crate::application::nav::ViewKind;

/// Parse a command string (from `:` mode).
pub fn parse_command(cmd: &str) -> Action {
    let cmd = cmd.trim();

    // Handle "rename <name>" — rename the current session (resolved by reducer)
    if cmd == "rename" || cmd.starts_with("rename ") {
        let name = cmd.strip_prefix("rename").unwrap().trim();
        if !name.is_empty() {
            return Action::Agent(crate::application::actions::AgentAction::RenameSession {
                session_id: String::new(), // Placeholder — reducer resolves from nav context
                name: name.to_string(),
            });
        }
        return Action::Ui(UiAction::Toast("Usage: rename <new name>".to_string()));
    }

    // Handle "new [--preset <name>] [--agent <kind>] [path] [--name <name>]"
    if cmd == "new" || cmd.starts_with("new ") {
        let rest = cmd.strip_prefix("new").unwrap().trim();
        // Check for --preset flag
        if let Some(after_flag) = rest.strip_prefix("--preset") {
            let preset_name = after_flag.trim();
            if preset_name.is_empty() {
                return Action::Ui(UiAction::Toast("Usage: new --preset <name>".to_string()));
            }
            return Action::Agent(AgentAction::SpawnSessionFromPreset {
                preset_name: preset_name.to_string(),
            });
        }
        // `new --agent <id> <path>` picks the agent; bare `new <path>` takes
        // the configured default.
        let (agent, rest) = match rest.strip_prefix("--agent") {
            Some(after) => {
                let after = after.trim_start();
                let (kind, path) = after.split_once(' ').unwrap_or((after, ""));
                let Some(agent) = crate::application::harness::named(kind) else {
                    return Action::Ui(UiAction::Toast(format!(
                        "Unknown agent '{kind}' — use {}",
                        crate::application::harness::ids_phrase()
                    )));
                };
                (Some(agent), path.trim())
            }
            None => (None, rest),
        };
        // `--name` ends the path, so a path may hold spaces and a name too.
        let (rest, name) = match rest.split_once("--name") {
            Some((path, name)) if path.is_empty() || path.ends_with(' ') => {
                let name = name.trim();
                if name.is_empty() {
                    return Action::Ui(UiAction::Toast(
                        "Usage: new <path> --name <name>".to_string(),
                    ));
                }
                (path.trim(), Some(name.to_string()))
            }
            _ => (rest, None),
        };
        if rest.is_empty() {
            // No path — prompt for it (or show preset picker), keeping what
            // was already said.
            return match (agent, name) {
                (None, None) => Action::Ui(UiAction::EnterNewSessionMode),
                (agent, name) => Action::Ui(UiAction::EnterNewSessionWith { agent, name }),
            };
        }
        return Action::Agent(AgentAction::SpawnSession {
            cwd: rest.to_string(),
            name,
            agent,
            preset: None,
        });
    }

    // Handle "presets" — list available presets
    if cmd == "presets" {
        return Action::Ui(UiAction::Toast("Use :new to see preset picker".to_string()));
    }

    // Handle "diff" — navigate to diff view (session resolved by reducer)
    if cmd == "diff" {
        return Action::Nav(NavAction::DrillIn {
            view: ViewKind::Diff,
            context: String::new(), // resolved from nav context
        });
    }

    match cmd {
        "scratch" | "notes" | "note" => Action::Nav(NavAction::NavigateTo(ViewKind::Scratch)),
        "keepers" | "keeper" => Action::Nav(NavAction::NavigateTo(ViewKind::Keepers)),
        "sessions" | "session" => Action::Nav(NavAction::NavigateTo(ViewKind::Sessions)),
        "active" => Action::Ui(UiAction::SetSessionFilter(
            crate::application::state::SessionFilter::Active,
        )),
        "all" => Action::Ui(UiAction::SetSessionFilter(
            crate::application::state::SessionFilter::All,
        )),
        "external" | "wild" => Action::Ui(UiAction::SetSessionFilter(
            crate::application::state::SessionFilter::External,
        )),
        "subagents" | "subagent" => Action::Nav(NavAction::NavigateTo(ViewKind::Subagents)),
        "tour" | "guide" => Action::Ui(UiAction::StartTour),
        "update" | "upgrade" => Action::Ui(UiAction::RequestUpdate),
        "reload" | "reload-config" => Action::Ui(UiAction::ReloadConfig),
        "config" => Action::Ui(UiAction::ShowConfigPath),
        "quit" | "q" => Action::Ui(UiAction::Quit),
        _ => Action::Ui(UiAction::Toast(format!("Unknown command: {}", cmd))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `config.toml` is watched, so `:reload` is only ever a nudge — but it is
    /// the documented escape hatch when a watcher is unavailable.
    #[test]
    fn test_parse_command_reload_config() {
        for spelling in [":reload", ":reload-config"] {
            let cmd = spelling.trim_start_matches(':');
            match parse_command(cmd) {
                Action::Ui(UiAction::ReloadConfig) => {}
                other => panic!("{} should reload config, got {:?}", spelling, other),
            }
        }
    }

    #[test]
    fn test_parse_command_config_shows_the_path() {
        assert!(matches!(
            parse_command("config"),
            Action::Ui(UiAction::ShowConfigPath)
        ));
    }

    #[test]
    fn test_parse_command_quit() {
        match parse_command("q") {
            Action::Ui(UiAction::Quit) => {}
            _ => panic!("Expected Quit"),
        }
    }

    #[test]
    fn test_parse_command_unknown() {
        match parse_command("foobar") {
            Action::Ui(UiAction::Toast(_)) => {}
            _ => panic!("Expected Toast for unknown command"),
        }
    }

    #[test]
    fn test_parse_command_rename() {
        match parse_command("rename my-session") {
            Action::Agent(AgentAction::RenameSession { session_id, name }) => {
                assert!(session_id.is_empty()); // placeholder, resolved by reducer
                assert_eq!(name, "my-session");
            }
            other => panic!("Expected RenameSession, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_command_new_takes_a_name() {
        let spawn = |cmd: &str| match parse_command(cmd) {
            Action::Agent(AgentAction::SpawnSession { cwd, name, .. }) => (cwd, name),
            other => panic!("{cmd}: {other:?}"),
        };
        assert_eq!(spawn("new /tmp/x"), ("/tmp/x".into(), None));
        assert_eq!(
            spawn("new /tmp/my dir --name API fix"),
            ("/tmp/my dir".into(), Some("API fix".into()))
        );
        assert_eq!(
            spawn("new --agent omp /tmp/x --name Bot"),
            ("/tmp/x".into(), Some("Bot".into()))
        );
        // `--name` inside a path segment is part of the path.
        assert_eq!(spawn("new /tmp/a--name"), ("/tmp/a--name".into(), None));
        assert!(matches!(
            parse_command("new /tmp/x --name "),
            Action::Ui(UiAction::Toast(_))
        ));
        assert!(matches!(
            parse_command("new"),
            Action::Ui(UiAction::EnterNewSessionMode)
        ));
        // With no path the flow still asks for it, and keeps what was said.
        match parse_command("new --name Bot") {
            Action::Ui(UiAction::EnterNewSessionWith { agent: None, name }) => {
                assert_eq!(name.as_deref(), Some("Bot"))
            }
            other => panic!("{other:?}"),
        }
        match parse_command("new --agent omp") {
            Action::Ui(UiAction::EnterNewSessionWith { agent, name: None }) => {
                assert_eq!(agent, Some(crate::domain::entities::AgentKind::Omp))
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            parse_command("new --agent omp --name Bot"),
            Action::Ui(UiAction::EnterNewSessionWith {
                agent: Some(crate::domain::entities::AgentKind::Omp),
                name: Some(_)
            })
        ));
    }

    #[test]
    fn test_parse_command_new_refuses_an_unknown_agent() {
        match parse_command("new --agent hermse /tmp/x") {
            Action::Ui(UiAction::Toast(msg)) => assert!(msg.contains("hermse"), "{msg}"),
            other => panic!("a typo must not start a session: {other:?}"),
        }
        assert!(matches!(
            parse_command("new --agent h /tmp/x"),
            Action::Agent(AgentAction::SpawnSession {
                agent: Some(crate::domain::entities::AgentKind::Hermes),
                ..
            })
        ));
    }

    #[test]
    fn test_parse_command_rename_no_arg() {
        match parse_command("rename") {
            Action::Ui(UiAction::Toast(msg)) => {
                assert!(msg.contains("Usage"));
            }
            other => panic!("Expected Toast with usage hint, got {:?}", other),
        }
    }

    #[test]
    fn test_parse_command_scratch() {
        for cmd in ["scratch", "notes", "note"] {
            match parse_command(cmd) {
                Action::Nav(NavAction::NavigateTo(ViewKind::Scratch)) => {}
                other => panic!("Expected NavigateTo Scratch for '{}', got {:?}", cmd, other),
            }
        }
    }
}
