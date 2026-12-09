//! The slash commands a session's agent offers: built-ins, its skills and,
//! for Claude Code, custom command files (`application::slash_commands`).

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::application::slash_commands::{builtins, merge, parse_command_file, SlashCommand};
use crate::domain::entities::AgentKind;
use crate::infrastructure::skill_catalog;

/// Folders deeper than this, and more files than `MAX_FILES`, are not
/// commands: a symlink loop or a vendored tree must not stall the menu.
const MAX_DEPTH: usize = 4;
const MAX_FILES: usize = 500;
/// A command's description is in its first lines.
const READ_BYTES: u64 = 4096;

/// Everything the `/` menu offers for a session of `kind` running in `cwd`.
/// `skills` is the agent's skills folder (`None` when it has none).
pub fn for_session(
    kind: AgentKind,
    claude_dir: &Path,
    skills: Option<&Path>,
    cwd: &str,
) -> Vec<SlashCommand> {
    let skill_entries = skills
        .map(|folder| skill_catalog::agent_skills(kind, folder, claude_dir))
        .unwrap_or_default()
        .into_iter()
        .map(|s| SlashCommand {
            name: s.name,
            description: s.description,
            source: if s.source == "plugin" {
                "plugin"
            } else {
                "skill"
            },
        })
        .collect();
    let mut commands = Vec::new();
    if kind == AgentKind::Claude {
        commands.extend(commands_in(&claude_dir.join("commands"), None, "command"));
        if !cwd.is_empty() {
            commands.extend(commands_in(
                &Path::new(cwd).join(".claude").join("commands"),
                None,
                "command",
            ));
        }
        let file = |n: &str| std::fs::read_to_string(claude_dir.join(n)).unwrap_or_default();
        for (plugin, root) in skill_catalog::enabled_plugin_roots(
            &file("plugins/installed_plugins.json"),
            &file("settings.json"),
        ) {
            commands.extend(commands_in(&root.join("commands"), Some(&plugin), "plugin"));
        }
    }
    merge(builtins(kind), commands, skill_entries)
}

/// The commands under one folder; with `plugin`, named `plugin:<name>`.
fn commands_in(root: &Path, plugin: Option<&str>, source: &'static str) -> Vec<SlashCommand> {
    let mut files = Vec::new();
    walk(root, root, 0, &mut files);
    files
        .into_iter()
        .filter_map(|(rel, content)| {
            let mut c = parse_command_file(&rel, &content, source)?;
            if let Some(p) = plugin {
                c.name = format!("{p}:{}", c.name);
            }
            Some(c)
        })
        .collect()
}

/// `(path under root, first bytes)` of every `.md` file below `dir`.
fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(PathBuf, String)>) {
    if depth > MAX_DEPTH {
        return;
    }
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if out.len() >= MAX_FILES {
            return;
        }
        let path = entry.path();
        if path.is_dir() {
            walk(root, &path, depth + 1, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("md") {
            let mut buf = Vec::new();
            let read = std::fs::File::open(&path)
                .and_then(|f| f.take(READ_BYTES).read_to_end(&mut buf))
                .is_ok();
            if let (true, Ok(rel)) = (read, path.strip_prefix(root)) {
                out.push((
                    rel.to_path_buf(),
                    String::from_utf8_lossy(&buf).into_owned(),
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, content: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn a_claude_menu_holds_builtins_commands_skills_and_plugin_commands() {
        let tmp = tempfile::tempdir().unwrap();
        let claude = tmp.path().join("claude");
        let project = tmp.path().join("project");
        write(&claude.join("commands/ship.md"), "# Ship it\n");
        write(
            &claude.join("commands/team/review.md"),
            "---\ndescription: Team review\n---\n",
        );
        write(&project.join(".claude/commands/local.md"), "Local one\n");
        write(&claude.join("commands/notes.txt"), "not a command");
        write(
            &claude.join("skills/mine/SKILL.md"),
            "---\ndescription: My skill\n---\n",
        );
        let plugin = claude.join("plugins/cache/acme");
        write(&plugin.join("commands/deploy.md"), "Deploy it\n");
        write(
            &plugin.join("skills/triage/SKILL.md"),
            "---\ndescription: T\n---\n",
        );
        write(
            &claude.join("plugins/installed_plugins.json"),
            &format!(
                r#"{{"plugins":{{"acme@m":[{{"scope":"user","installPath":"{}"}}]}}}}"#,
                plugin.display()
            ),
        );
        write(
            &claude.join("settings.json"),
            r#"{"enabledPlugins":{"acme@m":true}}"#,
        );
        let got = for_session(
            AgentKind::Claude,
            &claude,
            Some(&claude.join("skills")),
            project.to_str().unwrap(),
        );
        let find = |n: &str| {
            got.iter()
                .find(|c| c.name == n)
                .map(|c| (c.source, c.description.as_str()))
        };
        assert_eq!(find("compact").map(|c| c.0), Some("builtin"));
        assert_eq!(find("ship"), Some(("command", "Ship it")));
        assert_eq!(find("team:review"), Some(("command", "Team review")));
        assert_eq!(find("local"), Some(("command", "Local one")));
        assert_eq!(find("acme:deploy"), Some(("plugin", "Deploy it")));
        assert_eq!(find("mine"), Some(("skill", "My skill")));
        assert_eq!(find("acme:triage"), Some(("plugin", "T")));
        assert_eq!(find("notes"), None);
    }

    #[test]
    fn other_agents_get_builtins_and_skills_but_no_command_files() {
        let tmp = tempfile::tempdir().unwrap();
        write(&tmp.path().join("commands/ship.md"), "Ship\n");
        let got = for_session(AgentKind::Omp, tmp.path(), None, "");
        assert!(got.iter().all(|c| c.source == "builtin"));
        assert!(got.iter().any(|c| c.name == "compact"));
    }

    #[test]
    fn a_missing_folder_or_cwd_is_an_empty_list_of_commands() {
        let tmp = tempfile::tempdir().unwrap();
        let got = for_session(AgentKind::Claude, tmp.path(), None, "/no/such/dir");
        assert!(got.iter().all(|c| c.source == "builtin"));
    }

    #[test]
    fn the_walk_is_bounded() {
        let tmp = tempfile::tempdir().unwrap();
        let mut deep = tmp.path().to_path_buf();
        for i in 0..=MAX_DEPTH + 2 {
            deep = deep.join(format!("d{i}"));
        }
        write(&deep.join("too-deep.md"), "x");
        write(&tmp.path().join("d0/ok.md"), "x");
        let got = commands_in(tmp.path(), None, "command");
        assert!(got.iter().any(|c| c.name == "d0:ok"));
        assert!(!got.iter().any(|c| c.name.ends_with("too-deep")));
    }
}
