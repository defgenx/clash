//! The skills an agent CLI can run, for pickers: the skills in its own
//! folder and, for Claude Code, those of its enabled plugins
//! (`docs/keepers.md` → *Skills*).

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::domain::entities::AgentKind;

/// One skill an agent can run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillEntry {
    /// As a slash command takes it: `name`, or `plugin:name` for a plugin's.
    pub name: String,
    pub description: String,
    /// `clash` (shipped by clash), `yours` (in the agent's skills folder) or
    /// `plugin`.
    pub source: &'static str,
}

/// The `description:` of SKILL.md frontmatter (a single line).
pub fn skill_description(content: &str) -> String {
    let mut in_frontmatter = false;
    for line in content.lines() {
        if line.trim() == "---" {
            if in_frontmatter {
                break;
            }
            in_frontmatter = true;
            continue;
        }
        if in_frontmatter {
            if let Some(d) = line.strip_prefix("description:") {
                return d.trim().trim_matches('"').to_string();
            }
        }
    }
    String::new()
}

/// The install folders of the Claude Code plugins that are enabled, as
/// `(plugin name, folder)`: `installed_plugins.json` says where each one is,
/// `settings.json`'s `enabledPlugins` which are on. Only user-scoped
/// installs — a project-scoped one runs only in its project.
pub fn enabled_plugin_roots(installed_json: &str, settings_json: &str) -> Vec<(String, PathBuf)> {
    let installed: serde_json::Value = serde_json::from_str(installed_json).unwrap_or_default();
    let settings: serde_json::Value = serde_json::from_str(settings_json).unwrap_or_default();
    let enabled = settings.get("enabledPlugins");
    let mut out = Vec::new();
    let Some(plugins) = installed.get("plugins").and_then(|p| p.as_object()) else {
        return out;
    };
    for (key, installs) in plugins {
        if enabled.and_then(|e| e.get(key)).and_then(|v| v.as_bool()) != Some(true) {
            continue;
        }
        let name = key.split('@').next().unwrap_or(key).to_string();
        let user = installs
            .as_array()
            .into_iter()
            .flatten()
            .find(|i| i.get("scope").and_then(|s| s.as_str()).unwrap_or("user") == "user");
        if let Some(path) = user
            .and_then(|i| i.get("installPath"))
            .and_then(|p| p.as_str())
        {
            out.push((name, PathBuf::from(path)));
        }
    }
    out
}

/// Every `name → SKILL.md` an agent's skills folder holds. Hermes nests
/// its skills one category deep (`skills/<category>/<name>/`), so it is
/// walked from its skills root rather than from clash's category folder.
pub fn skill_files(kind: AgentKind, folder: &Path) -> Vec<(String, PathBuf)> {
    let roots: Vec<PathBuf> = match kind {
        AgentKind::Hermes => {
            let root = folder.parent().map(Path::to_path_buf).unwrap_or_default();
            std::iter::once(root.clone())
                .chain(
                    std::fs::read_dir(&root)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.is_dir()),
                )
                .collect()
        }
        _ => vec![folder.to_path_buf()],
    };
    let mut out = Vec::new();
    for root in roots {
        for entry in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            let path = entry.path().join("SKILL.md");
            if path.is_file() {
                out.push((entry.file_name().to_string_lossy().into_owned(), path));
            }
        }
    }
    out
}

/// The skills `kind` can run: its folder's (clash's own marked), then for
/// Claude Code its enabled plugins' as `plugin:name`; sorted, one per name.
pub fn agent_skills(kind: AgentKind, folder: &Path, claude_dir: &Path) -> Vec<SkillEntry> {
    let clash: Vec<&str> = crate::infrastructure::skills::SKILLS
        .iter()
        .map(|s| s.name)
        .collect();
    let read = |p: &Path| skill_description(&std::fs::read_to_string(p).unwrap_or_default());
    let mut out: Vec<SkillEntry> = skill_files(kind, folder)
        .into_iter()
        .map(|(name, path)| SkillEntry {
            source: if clash.contains(&name.as_str()) {
                "clash"
            } else {
                "yours"
            },
            description: read(&path),
            name,
        })
        .collect();
    if kind == AgentKind::Claude {
        let file = |n: &str| std::fs::read_to_string(claude_dir.join(n)).unwrap_or_default();
        let roots = enabled_plugin_roots(
            &file("plugins/installed_plugins.json"),
            &file("settings.json"),
        );
        for (plugin, root) in roots {
            for (name, path) in skill_files(kind, &root.join("skills")) {
                out.push(SkillEntry {
                    name: format!("{plugin}:{name}"),
                    description: read(&path),
                    source: "plugin",
                });
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_come_from_the_frontmatter_only() {
        let md = "---\nname: x\ndescription: \"Does x.\"\n---\n\ndescription: not this\n";
        assert_eq!(skill_description(md), "Does x.");
        assert_eq!(skill_description("# no frontmatter\ndescription: no"), "");
    }

    #[test]
    fn only_enabled_user_installed_plugins_count() {
        let installed = r#"{"version":2,"plugins":{
            "acme@market":[{"scope":"user","installPath":"/p/acme/1.0"}],
            "off@market":[{"scope":"user","installPath":"/p/off/1.0"}],
            "proj@market":[{"scope":"project","projectPath":"/w","installPath":"/p/proj/1.0"}]}}"#;
        let settings =
            r#"{"enabledPlugins":{"acme@market":true,"off@market":false,"proj@market":true}}"#;
        assert_eq!(
            enabled_plugin_roots(installed, settings),
            vec![("acme".to_string(), PathBuf::from("/p/acme/1.0"))]
        );
        assert!(enabled_plugin_roots("not json", settings).is_empty());
    }

    #[test]
    fn a_claude_catalog_holds_its_folder_and_its_plugins() {
        let tmp = tempfile::tempdir().unwrap();
        let claude = tmp.path();
        let skill = |dir: &Path, name: &str, desc: &str| {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            std::fs::write(
                dir.join(name).join("SKILL.md"),
                format!("---\nname: {name}\ndescription: {desc}\n---\n"),
            )
            .unwrap();
        };
        skill(&claude.join("skills"), "clash-pr-review", "Reviews.");
        skill(&claude.join("skills"), "mine", "Mine.");
        let plugin = claude.join("plugins/cache/m/acme/1.0");
        skill(&plugin.join("skills"), "triage", "Triage.");
        std::fs::write(
            claude.join("plugins/installed_plugins.json"),
            format!(
                r#"{{"plugins":{{"acme@m":[{{"scope":"user","installPath":"{}"}}]}}}}"#,
                plugin.display()
            ),
        )
        .unwrap();
        std::fs::write(
            claude.join("settings.json"),
            r#"{"enabledPlugins":{"acme@m":true}}"#,
        )
        .unwrap();
        let got: Vec<(String, &str)> =
            agent_skills(AgentKind::Claude, &claude.join("skills"), claude)
                .into_iter()
                .map(|s| (s.name, s.source))
                .collect();
        assert_eq!(
            got,
            vec![
                ("acme:triage".into(), "plugin"),
                ("clash-pr-review".into(), "clash"),
                ("mine".into(), "yours")
            ]
        );
        // Plugins are Claude Code's: no other agent reads them.
        assert_eq!(
            agent_skills(AgentKind::Omp, &claude.join("skills"), claude).len(),
            2
        );
    }
}
