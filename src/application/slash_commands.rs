//! The slash commands an agent CLI understands, for the Conversation
//! composer's `/` menu (`docs/gui.md` → *Conversation and subagents*).
//!
//! Built-ins come from the agent's console (`application::agent_console`).
//! Skills and custom commands are read from disk by
//! `infrastructure::slash_commands`; this module parses and orders.

use std::path::Path;

use serde::Serialize;

use crate::application::agent_console::AgentConsole;

/// One command the menu offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SlashCommand {
    /// Without the slash: `compact`, `plugin:skill`, `frontend:test`.
    pub name: String,
    pub description: String,
    /// `builtin`, `skill`, `plugin`, `command` or `saved`.
    pub source: &'static str,
    /// A saved prompt's own words: what picking it types.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

fn builtin(name: &str, description: &str) -> SlashCommand {
    SlashCommand {
        name: name.into(),
        description: description.into(),
        source: "builtin",
        text: None,
    }
}

/// The built-in commands of one agent.
pub fn builtins(console: &dyn AgentConsole) -> Vec<SlashCommand> {
    console
        .builtins()
        .iter()
        .map(|(n, d)| builtin(n, d))
        .collect()
}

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
        text: None,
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
    use crate::application::agent_console::console;

    #[test]
    fn every_cli_has_builtins_with_unique_names() {
        for kind in crate::application::harness::ALL {
            let list = builtins(console(kind));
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
            text: None,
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
