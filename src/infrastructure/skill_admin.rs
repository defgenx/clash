//! The Skills page's disk side: every skill of every installed agent CLI —
//! clash's, the user's, the enabled plugins' and those turned off — and the
//! changes the page makes. Nothing here deletes: turning a skill off moves
//! its folder under [`off_root`], turning it on moves it back. Rules:
//! `application::skill_admin`; docs/gui.md → *Skills*.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::application::skill_admin::{allowed, Action, Source};
use crate::domain::entities::AgentKind;
use crate::infrastructure::fs::atomic::write_atomic;
use crate::infrastructure::skill_catalog::{plugin_skill_files, skill_description, skill_files};
use crate::infrastructure::skills::{plan_install_in, SKILLS};

/// One installed agent CLI's skill folders.
struct Folders {
    kind: AgentKind,
    home: PathBuf,
    /// Where clash installs its own (`Runtime::skills_folder`).
    managed: PathBuf,
    /// Where a skill the user makes goes (`Runtime::user_skills_folder`).
    user: PathBuf,
}

fn folders(homes: &[(AgentKind, PathBuf)]) -> Vec<Folders> {
    homes
        .iter()
        .filter_map(|(kind, home)| {
            let rt = crate::infrastructure::harness::of(*kind);
            let managed = rt.skills_folder(home)?;
            let user = rt
                .user_skills_folder(home)
                .unwrap_or_else(|| managed.clone());
            Some(Folders {
                kind: *kind,
                home: home.clone(),
                managed,
                user,
            })
        })
        .collect()
}

fn folder(homes: &[(AgentKind, PathBuf)], kind: AgentKind) -> Result<Folders, String> {
    folders(homes)
        .into_iter()
        .find(|f| f.kind == kind)
        .ok_or_else(|| format!("{} is not installed", kind.as_str()))
}

/// Where skills turned off wait, out of every agent CLI's reach:
/// `<clash data>/skills-off/<agent>/<name>/`, beside a `<name>.from` holding
/// the folder it came from.
pub fn off_root() -> PathBuf {
    crate::infrastructure::config::Config::clash_data_dir().join("skills-off")
}

/// One copy of a skill on disk.
#[derive(Debug, Clone)]
struct Copy {
    kind: AgentKind,
    /// `name`, or `plugin:name` for a plugin's.
    key: String,
    name: String,
    plugin: String,
    source: Source,
    /// The `SKILL.md`.
    path: PathBuf,
    off: bool,
}

fn is_clash(name: &str) -> bool {
    SKILLS.iter().any(|s| s.name == name)
}

/// Every copy on disk of every installed agent CLI: its folder's, its
/// plugins', then those turned off.
fn catalog(homes: &[(AgentKind, PathBuf)], off: &Path) -> Vec<Copy> {
    let mut out = Vec::new();
    for f in folders(homes) {
        for (name, path) in skill_files(f.kind, &f.managed) {
            let source = if is_clash(&name) {
                Source::Clash
            } else {
                Source::Yours
            };
            out.push(Copy {
                kind: f.kind,
                key: name.clone(),
                name,
                plugin: String::new(),
                source,
                path,
                off: false,
            });
        }
        for (plugin, name, path) in plugin_skill_files(f.kind, &f.home) {
            out.push(Copy {
                kind: f.kind,
                key: format!("{plugin}:{name}"),
                name,
                plugin,
                source: Source::Plugin,
                path,
                off: false,
            });
        }
        for entry in std::fs::read_dir(off.join(f.kind.as_str()))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path().join("SKILL.md");
            if !path.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            out.push(Copy {
                kind: f.kind,
                key: name.clone(),
                name,
                plugin: String::new(),
                source: Source::Yours,
                path,
                off: true,
            });
        }
    }
    out
}

fn locate(
    homes: &[(AgentKind, PathBuf)],
    off: &Path,
    kind: AgentKind,
    key: &str,
) -> Result<Copy, String> {
    if key.is_empty() || key.contains(['/', '\\', '\0']) || key == "." || key == ".." {
        return Err(format!("not a skill: {key:?}"));
    }
    let all = catalog(homes, off);
    // A skill on wins over a leftover copy of it turned off.
    all.iter()
        .find(|c| c.kind == kind && c.key == key && !c.off)
        .or_else(|| all.iter().find(|c| c.kind == kind && c.key == key))
        .cloned()
        .ok_or_else(|| format!("{} has no skill {key}", kind.as_str()))
}

/// One copy of a skill, as the page lists it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillCopy {
    /// `claude` | `omp` | `hermes`.
    pub agent: &'static str,
    /// clash's: `current` | `edited` | `outdated` | `missing`; yours:
    /// `present` | `off`; a plugin's: `plugin`.
    pub state: &'static str,
    /// The `SKILL.md` (empty when `missing`).
    pub path: String,
}

/// One skill across the agent CLIs.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillInfo {
    /// What every command takes: `name`, or `plugin:name`.
    pub key: String,
    pub name: String,
    pub description: String,
    /// `clash` | `yours` | `plugin`.
    pub source: &'static str,
    /// The plugin's name, for a plugin's skill.
    pub plugin: String,
    /// Shipped by clash (`source == "clash"`).
    pub managed: bool,
    pub copies: Vec<SkillCopy>,
}

/// Every skill of every installed agent CLI, one per key: clash's first,
/// then the user's, then the plugins', each sorted.
pub fn list(homes: &[(AgentKind, PathBuf)], off: &Path) -> Vec<SkillInfo> {
    let mut by_key: std::collections::BTreeMap<String, SkillInfo> = Default::default();
    for f in folders(homes) {
        let plan = plan_install_in(&f.managed, f.kind);
        for skill in SKILLS {
            let name = skill.name.to_string();
            let state = if plan.missing.contains(&name) {
                "missing"
            } else if plan.locally_edited.contains(&name) {
                "edited"
            } else if plan.outdated.contains(&name) {
                "outdated"
            } else {
                "current"
            };
            let path = match state {
                "missing" => String::new(),
                _ => f
                    .managed
                    .join(skill.name)
                    .join("SKILL.md")
                    .to_string_lossy()
                    .into_owned(),
            };
            by_key
                .entry(name.clone())
                .or_insert_with(|| SkillInfo {
                    key: name.clone(),
                    name,
                    description: skill_description(skill.content),
                    source: Source::Clash.as_str(),
                    plugin: String::new(),
                    managed: true,
                    copies: Vec::new(),
                })
                .copies
                .push(SkillCopy {
                    agent: f.kind.as_str(),
                    state,
                    path,
                });
        }
    }
    for c in catalog(homes, off) {
        if c.source == Source::Clash {
            continue;
        }
        let info = by_key.entry(c.key.clone()).or_insert_with(|| SkillInfo {
            key: c.key.clone(),
            name: c.name.clone(),
            description: String::new(),
            source: c.source.as_str(),
            plugin: c.plugin.clone(),
            managed: false,
            copies: Vec::new(),
        });
        if info.copies.iter().any(|x| x.agent == c.kind.as_str()) {
            continue;
        }
        if info.description.is_empty() {
            info.description =
                skill_description(&std::fs::read_to_string(&c.path).unwrap_or_default());
        }
        let state = match (c.source, c.off) {
            (Source::Plugin, _) => "plugin",
            (_, true) => "off",
            _ => "present",
        };
        info.copies.push(SkillCopy {
            agent: c.kind.as_str(),
            state,
            path: c.path.to_string_lossy().into_owned(),
        });
    }
    let rank = |s: &str| match s {
        "clash" => 0,
        "yours" => 1,
        _ => 2,
    };
    let mut out: Vec<SkillInfo> = by_key.into_values().collect();
    out.sort_by(|a, b| {
        (rank(a.source), &a.plugin, &a.name).cmp(&(rank(b.source), &b.plugin, &b.name))
    });
    out
}

/// One copy's text, with what the viewer marks.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillText {
    pub text: String,
    pub path: String,
    /// clash's skills: the passages written for this agent CLI only.
    pub passages: Vec<String>,
    /// This agent CLI's tool names, highlighted where they appear.
    pub tokens: Vec<String>,
    /// clash's skills, when this copy is not clash's text: a unified diff
    /// from clash's text to this copy.
    pub changes: String,
}

/// `kind`'s copy of the skill `key`.
pub fn read(
    homes: &[(AgentKind, PathBuf)],
    off: &Path,
    kind: AgentKind,
    key: &str,
) -> Result<SkillText, String> {
    use crate::application::skill_template::{render_lines, TOKENS};
    let copy = locate(homes, off, kind, key)?;
    let text = std::fs::read_to_string(&copy.path)
        .map_err(|e| format!("cannot read {}: {e}", copy.path.display()))?;
    let mut out = SkillText {
        path: copy.path.to_string_lossy().into_owned(),
        ..SkillText::default()
    };
    if let Some(skill) = SKILLS
        .iter()
        .find(|s| copy.source == Source::Clash && s.name == copy.name)
    {
        let mut run: Vec<String> = Vec::new();
        for line in render_lines(skill.content, kind).unwrap_or_default() {
            if line.varies {
                run.push(line.text);
            } else if !run.is_empty() {
                out.passages.push(std::mem::take(&mut run).join("\n"));
            }
        }
        if !run.is_empty() {
            out.passages.push(run.join("\n"));
        }
        let h = crate::application::harness::of(kind);
        out.tokens = TOKENS
            .iter()
            .filter_map(|t| h.skill_token(t))
            .map(str::to_string)
            .collect();
        let shipped = skill.render(kind);
        if shipped != text {
            out.changes = crate::application::diff::unified_diff(
                &shipped,
                &text,
                "clash's version",
                "this copy",
            );
        }
    }
    out.text = text;
    Ok(out)
}

/// Write a new skill for `kind` in its user folder; the `SKILL.md`.
pub fn create(
    homes: &[(AgentKind, PathBuf)],
    off: &Path,
    kind: AgentKind,
    name: &str,
    text: &str,
) -> Result<PathBuf, String> {
    use crate::application::skill_admin::{valid_skill_name, MAX_SKILL_BODY};
    if !valid_skill_name(name) {
        return Err(format!("not a skill name: {name}"));
    }
    if is_clash(name) {
        return Err(format!("{name} is one of clash's own skills"));
    }
    let text = text.trim();
    if text.is_empty() || text.len() > MAX_SKILL_BODY {
        return Err("the skill is empty or too long".to_string());
    }
    let f = folder(homes, kind)?;
    if let Some(c) = catalog(homes, off)
        .into_iter()
        .find(|c| c.kind == kind && c.key == name)
    {
        return Err(if c.off {
            format!("a skill named {name} is turned off — turn it on instead")
        } else {
            format!("a skill named {name} already exists")
        });
    }
    std::fs::create_dir_all(&f.user).map_err(|e| e.to_string())?;
    let dir = f.user.join(name);
    std::fs::create_dir(&dir).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => format!("{} already exists", dir.display()),
        _ => e.to_string(),
    })?;
    let path = dir.join("SKILL.md");
    write_atomic(&path, format!("{text}\n").as_bytes()).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Copy `from`'s skill `key` (its whole folder) into `to`'s user folder;
/// the new `SKILL.md`. A plugin's skill keeps its bare name.
pub fn copy_to(
    homes: &[(AgentKind, PathBuf)],
    off: &Path,
    key: &str,
    from: AgentKind,
    to: AgentKind,
) -> Result<PathBuf, String> {
    let src = locate(homes, off, from, key)?;
    allowed(Action::Copy, src.source)?;
    if from == to {
        return Err("a skill is copied to another agent CLI".into());
    }
    let dest = folder(homes, to)?;
    if catalog(homes, off)
        .iter()
        .any(|c| c.kind == to && c.plugin.is_empty() && c.name == src.name)
    {
        return Err(format!(
            "{} already has a skill named {}",
            to.as_str(),
            src.name
        ));
    }
    let dir = src.path.parent().ok_or("a skill is a folder")?;
    let target = dest.user.join(&src.name);
    crate::infrastructure::fs::copy_dir(dir, &target)
        .map_err(|e| format!("copy to {}: {e}", target.display()))?;
    Ok(target.join("SKILL.md"))
}

/// Move a folder, across file systems too.
fn move_dir(from: &Path, to: &Path) -> Result<(), String> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    crate::infrastructure::fs::copy_dir(from, to)
        .map_err(|e| format!("move to {}: {e}", to.display()))?;
    std::fs::remove_dir_all(from)
        .map_err(|e| format!("{} copied but not removed: {e}", from.display()))
}

/// Set `kind`'s skill `name` aside under [`off_root`]; where it went.
pub fn turn_off(
    homes: &[(AgentKind, PathBuf)],
    off: &Path,
    kind: AgentKind,
    name: &str,
) -> Result<PathBuf, String> {
    let c = locate(homes, off, kind, name)?;
    allowed(Action::TurnOff, c.source)?;
    if c.off {
        return Err(format!("{name} is already off"));
    }
    let dir = c.path.parent().ok_or("a skill is a folder")?.to_path_buf();
    let parked = off.join(kind.as_str());
    let dest = parked.join(name);
    if dest.exists() {
        return Err(format!(
            "{} already holds a skill named {name}",
            parked.display()
        ));
    }
    std::fs::create_dir_all(&parked).map_err(|e| e.to_string())?;
    let from = dir
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    write_atomic(&parked.join(format!("{name}.from")), from.as_bytes())
        .map_err(|e| e.to_string())?;
    move_dir(&dir, &dest)?;
    Ok(dest)
}

/// Put a skill turned off back where it came from — when that is still one
/// of `kind`'s skill folders, else its user folder; the `SKILL.md`.
pub fn turn_on(
    homes: &[(AgentKind, PathBuf)],
    off: &Path,
    kind: AgentKind,
    name: &str,
) -> Result<PathBuf, String> {
    let c = locate(homes, off, kind, name)?;
    allowed(Action::TurnOn, c.source)?;
    if !c.off {
        return Err(format!("{name} is already on"));
    }
    let f = folder(homes, kind)?;
    let record = off.join(kind.as_str()).join(format!("{name}.from"));
    let roots = crate::infrastructure::harness::of(kind).skill_roots(&f.managed);
    let back = std::fs::read_to_string(&record)
        .ok()
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| roots.contains(p) || *p == f.user)
        .unwrap_or_else(|| f.user.clone());
    let dest = back.join(name);
    if dest.exists() {
        return Err(format!(
            "{} already exists — rename one of them first",
            dest.display()
        ));
    }
    std::fs::create_dir_all(&back).map_err(|e| e.to_string())?;
    let dir = c.path.parent().ok_or("a skill is a folder")?;
    move_dir(dir, &dest)?;
    let _ = std::fs::remove_file(&record);
    Ok(dest.join("SKILL.md"))
}

/// Write clash's text over `kind`'s copy of its skill `name`.
pub fn restore(
    homes: &[(AgentKind, PathBuf)],
    kind: AgentKind,
    name: &str,
) -> Result<PathBuf, String> {
    allowed(
        Action::Restore,
        if is_clash(name) {
            Source::Clash
        } else {
            Source::Yours
        },
    )?;
    let f = folder(homes, kind)?;
    crate::infrastructure::skills::restore_one(&f.managed, kind, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Env {
        _tmp: tempfile::TempDir,
        homes: Vec<(AgentKind, PathBuf)>,
        off: PathBuf,
    }

    /// A Claude Code and an OMP home, each with its skills folder.
    fn env() -> Env {
        let tmp = tempfile::tempdir().unwrap();
        let claude = tmp.path().join("claude");
        let omp = tmp.path().join("omp");
        for h in [&claude, &omp] {
            std::fs::create_dir_all(h.join("skills")).unwrap();
        }
        let off = tmp.path().join("clash/skills-off");
        Env {
            homes: vec![(AgentKind::Claude, claude), (AgentKind::Omp, omp)],
            off,
            _tmp: tmp,
        }
    }

    fn skill(dir: &Path, name: &str) {
        std::fs::create_dir_all(dir.join(name)).unwrap();
        std::fs::write(
            dir.join(name).join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Does {name}.\n---\n"),
        )
        .unwrap();
        std::fs::write(dir.join(name).join("notes.txt"), "extra").unwrap();
    }

    fn info<'a>(list: &'a [SkillInfo], key: &str) -> &'a SkillInfo {
        list.iter()
            .find(|s| s.key == key)
            .unwrap_or_else(|| panic!("{key} listed"))
    }

    #[test]
    fn the_list_holds_clash_s_yours_and_states_per_agent() {
        let e = env();
        skill(&e.homes[0].1.join("skills"), "mine");
        crate::infrastructure::skills::sync_unattended_in(
            &e.homes[0].1.join("skills"),
            AgentKind::Claude,
        );
        let list = list(&e.homes, &e.off);
        assert_eq!(list[0].source, "clash", "clash's first");
        let wf = info(&list, "clash-workflow");
        let states: Vec<_> = wf.copies.iter().map(|c| (c.agent, c.state)).collect();
        assert_eq!(states, vec![("claude", "current"), ("omp", "missing")]);
        let mine = info(&list, "mine");
        assert_eq!(
            (mine.source, mine.description.as_str()),
            ("yours", "Does mine.")
        );
        assert_eq!(
            mine.copies
                .iter()
                .map(|c| (c.agent, c.state))
                .collect::<Vec<_>>(),
            vec![("claude", "present")]
        );
    }

    #[test]
    fn a_new_skill_lands_in_the_user_folder_once() {
        let e = env();
        let path = create(
            &e.homes,
            &e.off,
            AgentKind::Omp,
            "deploy-check",
            "---\nname: deploy-check\n---\n",
        )
        .unwrap();
        assert_eq!(path, e.homes[1].1.join("skills/deploy-check/SKILL.md"));
        assert!(
            create(&e.homes, &e.off, AgentKind::Omp, "deploy-check", "x")
                .unwrap_err()
                .contains("already exists")
        );
        assert!(
            create(&e.homes, &e.off, AgentKind::Omp, "clash-workflow", "x")
                .unwrap_err()
                .contains("clash's own")
        );
        assert!(create(&e.homes, &e.off, AgentKind::Omp, "../x", "x").is_err());
    }

    #[test]
    fn a_copy_takes_the_whole_folder_and_never_overwrites() {
        let e = env();
        skill(&e.homes[0].1.join("skills"), "mine");
        let path = copy_to(&e.homes, &e.off, "mine", AgentKind::Claude, AgentKind::Omp).unwrap();
        assert_eq!(path, e.homes[1].1.join("skills/mine/SKILL.md"));
        assert!(e.homes[1].1.join("skills/mine/notes.txt").is_file());
        assert!(
            copy_to(&e.homes, &e.off, "mine", AgentKind::Claude, AgentKind::Omp)
                .unwrap_err()
                .contains("already has")
        );
        assert!(copy_to(
            &e.homes,
            &e.off,
            "clash-workflow",
            AgentKind::Claude,
            AgentKind::Omp
        )
        .is_err());
    }

    #[test]
    fn off_and_on_move_the_folder_and_lose_nothing() {
        let e = env();
        let skills = e.homes[0].1.join("skills");
        skill(&skills, "mine");
        let parked = turn_off(&e.homes, &e.off, AgentKind::Claude, "mine").unwrap();
        assert!(!skills.join("mine").exists(), "no agent reads it");
        assert!(parked.join("notes.txt").is_file());
        let mine = list(&e.homes, &e.off)
            .into_iter()
            .find(|s| s.key == "mine")
            .unwrap();
        assert_eq!(mine.copies[0].state, "off");
        assert!(read(&e.homes, &e.off, AgentKind::Claude, "mine")
            .unwrap()
            .text
            .contains("Does mine."));
        assert!(create(&e.homes, &e.off, AgentKind::Claude, "mine", "x")
            .unwrap_err()
            .contains("turned off"));
        assert!(turn_off(&e.homes, &e.off, AgentKind::Claude, "mine")
            .unwrap_err()
            .contains("already off"));
        let back = turn_on(&e.homes, &e.off, AgentKind::Claude, "mine").unwrap();
        assert_eq!(back, skills.join("mine/SKILL.md"));
        assert!(skills.join("mine/notes.txt").is_file());
        assert!(!e.off.join("claude/mine.from").exists());
        assert!(turn_off(&e.homes, &e.off, AgentKind::Claude, "clash-workflow").is_err());
    }

    #[test]
    fn turning_on_never_goes_outside_the_agent_s_folders() {
        let e = env();
        skill(&e.homes[0].1.join("skills"), "mine");
        turn_off(&e.homes, &e.off, AgentKind::Claude, "mine").unwrap();
        std::fs::write(e.off.join("claude/mine.from"), "/etc").unwrap();
        let back = turn_on(&e.homes, &e.off, AgentKind::Claude, "mine").unwrap();
        assert_eq!(back, e.homes[0].1.join("skills/mine/SKILL.md"));
    }

    #[test]
    fn an_edited_clash_skill_shows_its_changes_and_restores() {
        let e = env();
        let skills = e.homes[0].1.join("skills");
        crate::infrastructure::skills::sync_unattended_in(&skills, AgentKind::Claude);
        let file = skills.join("clash-workflow/SKILL.md");
        let edited = format!(
            "{}\nMy own rule.\n",
            std::fs::read_to_string(&file).unwrap()
        );
        std::fs::write(&file, &edited).unwrap();
        let t = read(&e.homes, &e.off, AgentKind::Claude, "clash-workflow").unwrap();
        assert!(t.changes.contains("+My own rule."), "{}", t.changes);
        assert_eq!(
            info(&list(&e.homes, &e.off), "clash-workflow").copies[0].state,
            "edited"
        );
        restore(&e.homes, AgentKind::Claude, "clash-workflow").unwrap();
        assert_eq!(
            info(&list(&e.homes, &e.off), "clash-workflow").copies[0].state,
            "current"
        );
        assert!(read(&e.homes, &e.off, AgentKind::Claude, "clash-workflow")
            .unwrap()
            .changes
            .is_empty());
        assert!(restore(&e.homes, AgentKind::Claude, "mine").is_err());
    }
}
