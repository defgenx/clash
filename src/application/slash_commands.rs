//! The slash commands an agent CLI understands, for the Conversation
//! composer's `/` menu (`docs/gui.md` → *Conversation and subagents*).
//!
//! Built-ins are a fixed list per CLI, kept to the commands each CLI's own
//! registry or documentation names. Skills and custom commands are read from
//! disk by `infrastructure::slash_commands`; this module parses and orders.

use std::path::Path;

use serde::Serialize;

use crate::domain::entities::AgentKind;

/// One command the menu offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SlashCommand {
    /// Without the slash: `compact`, `plugin:skill`, `frontend:test`.
    pub name: String,
    pub description: String,
    /// `builtin`, `skill`, `plugin` or `command`.
    pub source: &'static str,
}

fn builtin(name: &str, description: &str) -> SlashCommand {
    SlashCommand {
        name: name.into(),
        description: description.into(),
        source: "builtin",
    }
}

/// The built-in commands of `kind`.
pub fn builtins(kind: AgentKind) -> Vec<SlashCommand> {
    let list: &[(&str, &str)] = match kind {
        AgentKind::Claude => CLAUDE,
        AgentKind::Omp => OMP,
        AgentKind::Hermes => HERMES,
    };
    list.iter().map(|(n, d)| builtin(n, d)).collect()
}

/// Claude Code's built-ins and bundled skills, from its commands reference.
const CLAUDE: &[(&str, &str)] = &[
    ("add-dir", "Add a working directory for file access"),
    ("advisor", "Enable or disable the advisor tool"),
    ("agents", "Manage subagents"),
    (
        "batch",
        "Orchestrate a large change across the codebase in parallel",
    ),
    ("branch", "Branch the conversation at this point"),
    (
        "btw",
        "Ask a side question without adding to the conversation",
    ),
    ("cd", "Move the session to another working directory"),
    ("clear", "Start a new conversation with empty context"),
    ("code-review", "Review the current diff or a pull request"),
    ("compact", "Summarize the conversation to free context"),
    ("config", "Open the settings"),
    ("context", "Show how the context window is used"),
    ("copy", "Copy the last response to the clipboard"),
    ("cost", "Show session cost and usage"),
    ("debug", "Enable debug logging and troubleshoot issues"),
    ("diff", "Review the changes in the working tree"),
    ("doctor", "Run a setup checkup"),
    ("effort", "Set the effort level"),
    ("exit", "Exit the CLI"),
    ("export", "Export the conversation as plain text"),
    ("fast", "Toggle fast mode"),
    ("focus", "Toggle the focus view"),
    ("goal", "Keep working across turns until a condition is met"),
    ("help", "Show help and the available commands"),
    ("hooks", "View hook configurations"),
    ("ide", "Manage IDE integrations"),
    ("init", "Initialize the project with a CLAUDE.md"),
    ("login", "Sign in to your Anthropic account"),
    ("logout", "Sign out of your Anthropic account"),
    (
        "loop",
        "Run a prompt repeatedly while the session stays open",
    ),
    ("mcp", "Manage MCP server connections"),
    ("memory", "Edit CLAUDE.md files and auto memory"),
    ("model", "Switch the model"),
    ("output-style", "List or switch output styles"),
    ("permissions", "Manage tool permission rules"),
    ("plan", "Enter plan mode"),
    ("plugin", "Manage plugins"),
    ("recap", "Summarize the current session in one line"),
    ("reload-plugins", "Reload all active plugins"),
    ("rename", "Rename the current session"),
    ("resume", "Resume a conversation"),
    ("review", "Review the current diff or a pull request"),
    (
        "rewind",
        "Rewind the conversation or the code to a previous point",
    ),
    (
        "schedule",
        "Create, update, list or run cloud scheduled tasks",
    ),
    (
        "security-review",
        "Analyze the branch's changes for security vulnerabilities",
    ),
    (
        "simplify",
        "Review the changed code for cleanup and apply the fixes",
    ),
    ("skills", "List the available skills"),
    ("status", "Show version, model, account and connectivity"),
    ("statusline", "Configure the status line"),
    ("tasks", "View and manage background work"),
    ("theme", "Change the color theme"),
    ("usage", "Show session cost, plan limits and activity"),
];

/// OMP's commands, as named by its own usage and help strings.
const OMP: &[(&str, &str)] = &[
    ("add-dir", "Add a workspace directory to this session"),
    (
        "btw",
        "Ask a side question, or browse this session's history of them",
    ),
    ("changelog", "Show changelog entries"),
    ("compact", "Manually compact the session context"),
    ("copy", "Copy the last code block, command or link"),
    ("fast", "Toggle fast mode"),
    ("fork", "Fork this session"),
    (
        "goal",
        "Toggle goal mode, a persistent objective for this session",
    ),
    ("jobs", "Show background jobs"),
    ("login", "Log in with an OAuth provider"),
    (
        "loop",
        "Re-run a prompt on an interval or until a condition holds",
    ),
    ("marketplace", "Manage plugin marketplaces"),
    ("mcp", "Manage MCP servers"),
    ("memory", "Manage memory"),
    ("model", "Switch model for this session"),
    (
        "plan",
        "Toggle plan mode, where the agent plans before executing",
    ),
    ("plugins", "View and manage installed plugins"),
    ("reload-plugins", "Reload all plugins"),
    (
        "remove-dir",
        "Remove a workspace directory from this session",
    ),
    ("rename", "Rename the current session"),
    ("resume", "Resume a different session"),
    ("session", "Show or configure the current session"),
    ("settings", "Open the settings menu"),
    ("slow", "Toggle slow mode"),
    ("stats", "Launch the local stats dashboard"),
    ("todo", "View or modify the agent's todo list"),
    ("usage", "Show provider usage and limits"),
];

/// Hermes' slash-command registry (`hermes_cli/commands.py`), without the
/// commands that only exist in its messaging gateway.
const HERMES: &[(&str, &str)] = &[
    ("agents", "Show active agents and running tasks"),
    (
        "approvals",
        "Show or set the dangerous-command approval mode",
    ),
    ("bg", "Run a prompt in a separate background session"),
    ("branch", "Branch the current session"),
    ("btw", "Ask a side question without interrupting"),
    ("clear", "Clear the screen and start a new session"),
    ("compress", "Compress the conversation context"),
    ("config", "Show the current configuration"),
    ("context", "Show the context window in detail"),
    ("diff", "Show git changes in the working directory"),
    ("goal", "Set a standing goal Hermes works on across turns"),
    ("help", "Show the available commands"),
    ("history", "Show the conversation history"),
    ("init", "Generate or update AGENTS.md from a repo scan"),
    ("model", "Switch model for this session"),
    ("new", "Start a new session"),
    ("personality", "Set a predefined personality"),
    (
        "plan",
        "Write a markdown implementation plan without executing",
    ),
    ("queue", "Queue a prompt for the next turn"),
    ("reasoning", "Manage reasoning effort and display"),
    ("resume", "Resume a previously named session"),
    ("retry", "Retry the last message"),
    (
        "review",
        "Spawn a subagent to review the work just discussed",
    ),
    ("rollback", "List or restore filesystem checkpoints"),
    ("sessions", "Browse and resume previous sessions"),
    ("skills", "Search, install, inspect or manage skills"),
    ("status", "Show session, model, token and context info"),
    ("steer", "Inject a message after the next tool call"),
    ("stop", "Kill all running background processes"),
    ("title", "Set a title for the current session"),
    ("tools", "Manage tools"),
    ("undo", "Back up user turns and re-prompt"),
    ("usage", "Show token usage and rate limits"),
    ("yolo", "Toggle skipping dangerous-command approvals"),
];

/// A custom command from its file: `rel` is the path under the commands
/// folder (`frontend/test.md` → `frontend:test`), `content` the markdown. The
/// description is the frontmatter's `description:`, else the first line of
/// the prompt. `None` for a file that is not a command (`.md` only).
pub fn parse_command_file(rel: &Path, content: &str, source: &'static str) -> Option<SlashCommand> {
    if rel.extension().and_then(|e| e.to_str()) != Some("md") {
        return None;
    }
    let parts: Vec<String> = rel
        .with_extension("")
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts.iter().any(|p| p.is_empty() || p.starts_with('.')) {
        return None;
    }
    Some(SlashCommand {
        description: command_description(content),
        name: parts.join(":"),
        source,
    })
}

/// `description:` of the frontmatter, else the first line of the body with
/// its markdown heading marks removed.
fn command_description(content: &str) -> String {
    let (front, body) = split_frontmatter(content);
    front
        .lines()
        .find_map(|l| l.trim().strip_prefix("description:"))
        .map(|d| d.trim().trim_matches(['"', '\'']).trim())
        .filter(|d| !d.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            body.lines()
                .map(|l| l.trim().trim_start_matches('#').trim())
                .find(|l| !l.is_empty())
                .unwrap_or("")
                .to_string()
        })
}

/// `(frontmatter, body)`; no frontmatter is `("", content)`.
fn split_frontmatter(content: &str) -> (&str, &str) {
    let Some(rest) = content.trim_start().strip_prefix("---") else {
        return ("", content);
    };
    let rest = rest.trim_start_matches([' ', '\t']);
    let Some(rest) = rest
        .strip_prefix('\n')
        .or_else(|| rest.strip_prefix("\r\n"))
    else {
        return ("", content);
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim() == "---" {
            return (&rest[..offset], &rest[offset + line.len()..]);
        }
        offset += line.len();
    }
    ("", content)
}

/// One list for the menu: built-ins first, then custom commands, then
/// skills, each group by name, a name once (the first wins).
pub fn merge(
    builtins: Vec<SlashCommand>,
    mut commands: Vec<SlashCommand>,
    mut skills: Vec<SlashCommand>,
) -> Vec<SlashCommand> {
    commands.sort_by(|a, b| a.name.cmp(&b.name));
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    let mut out: Vec<SlashCommand> = Vec::new();
    for c in builtins.into_iter().chain(commands).chain(skills) {
        if !out.iter().any(|o| o.name == c.name) {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cli_has_builtins_with_unique_names() {
        for kind in [AgentKind::Claude, AgentKind::Omp, AgentKind::Hermes] {
            let list = builtins(kind);
            assert!(list.len() > 10, "{kind:?}");
            let mut names: Vec<&str> = list.iter().map(|c| c.name.as_str()).collect();
            names.sort_unstable();
            let before = names.len();
            names.dedup();
            assert_eq!(names.len(), before, "{kind:?} lists a name twice");
            assert!(list.iter().all(|c| c.source == "builtin"
                && !c.description.is_empty()
                && !c.name.starts_with('/')
                && !c.name.contains(' ')));
        }
    }

    #[test]
    fn a_subfolder_is_a_namespace() {
        let c = parse_command_file(
            Path::new("frontend/test.md"),
            "---\ndescription: Run the UI tests\n---\n\nRun them.",
            "command",
        )
        .unwrap();
        assert_eq!(c.name, "frontend:test");
        assert_eq!(c.description, "Run the UI tests");
        assert_eq!(c.source, "command");
        let top = parse_command_file(Path::new("ship.md"), "# Ship it\nDo it.", "command").unwrap();
        assert_eq!(top.name, "ship");
        assert_eq!(top.description, "Ship it");
    }

    #[test]
    fn the_description_falls_back_to_the_first_line_of_the_prompt() {
        for (content, want) in [
            ("Explain this code\nmore", "Explain this code"),
            ("\n\n## Refactor\nbody", "Refactor"),
            (
                "---\nargument-hint: [x]\n---\n\nFix $ARGUMENTS",
                "Fix $ARGUMENTS",
            ),
            ("---\ndescription: \"Quoted\"\n---\nbody", "Quoted"),
            ("---\ndescription:\n---\nbody", "body"),
            ("", ""),
        ] {
            assert_eq!(command_description(content), want, "{content:?}");
        }
        // A description-looking line in the body is not frontmatter.
        assert_eq!(
            command_description("Real first line\ndescription: no"),
            "Real first line"
        );
    }

    #[test]
    fn only_markdown_files_visible_in_the_tree_are_commands() {
        assert!(parse_command_file(Path::new("notes.txt"), "x", "command").is_none());
        assert!(parse_command_file(Path::new(".hidden.md"), "x", "command").is_none());
        assert!(parse_command_file(Path::new(".git/x.md"), "x", "command").is_none());
    }

    #[test]
    fn the_menu_lists_builtins_then_commands_then_skills_once_each() {
        let cmd = |n: &str, s: &'static str| SlashCommand {
            name: n.into(),
            description: String::new(),
            source: s,
        };
        let got = merge(
            vec![cmd("compact", "builtin"), cmd("help", "builtin")],
            vec![
                cmd("zeta", "command"),
                cmd("alpha", "command"),
                cmd("help", "command"),
            ],
            vec![cmd("b", "skill"), cmd("a", "skill"), cmd("alpha", "skill")],
        );
        let names: Vec<(&str, &str)> = got.iter().map(|c| (c.name.as_str(), c.source)).collect();
        assert_eq!(
            names,
            [
                ("compact", "builtin"),
                ("help", "builtin"),
                ("alpha", "command"),
                ("zeta", "command"),
                ("a", "skill"),
                ("b", "skill"),
            ]
        );
    }
}
