//! Team presets on disk, installing their role files, a lead's launch, the
//! task gate, and reading Claude Code's team files (`docs/teams.md`). Thin IO
//! over `application::teams`; Claude Code's files are only ever read.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde::Serialize;

use crate::application::teams::{self as t, FileStep, InstallState, Manifest, TeamPreset};
use crate::domain::entities::AgentKind;
use crate::infrastructure::agent::{self, Agents, Launch};
use crate::infrastructure::config::Config;
use crate::infrastructure::fs::atomic::write_atomic;
use crate::infrastructure::hooks::registry::{self, ClashSession};

const PRESET: &str = "team.json";
const MANIFEST: &str = "installed.json";
const SETTINGS: &str = "settings.json";

/// `<clash data>/teams`.
pub fn root() -> PathBuf {
    Config::clash_data_dir().join("teams")
}

fn dir(root: &Path, id: &str) -> PathBuf {
    root.join(id)
}

// ── Presets ──────────────────────────────────────────────────────────

pub fn load(root: &Path, id: &str) -> Option<TeamPreset> {
    if !t::valid_id(id) {
        return None;
    }
    let text = std::fs::read_to_string(dir(root, id).join(PRESET)).ok()?;
    let mut p: TeamPreset = serde_json::from_str(&text).ok()?;
    p.id = id.to_string();
    Some(p)
}

/// Every preset, by name.
pub fn list(root: &Path) -> Vec<TeamPreset> {
    let mut out: Vec<TeamPreset> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| load(root, &e.file_name().to_string_lossy()))
        .collect();
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    out
}

/// A preset with its install state, as listings show it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listed {
    #[serde(flatten)]
    pub preset: TeamPreset,
    pub install: InstallState,
}

pub fn listing(root: &Path, claude_dir: &Path) -> Vec<Listed> {
    list(root)
        .into_iter()
        .map(|p| Listed {
            install: state(root, claude_dir, &p),
            preset: p,
        })
        .collect()
}

/// Validate and write a preset; returns it as saved.
pub fn save(root: &Path, preset: &TeamPreset) -> Result<TeamPreset, String> {
    let p = t::validated(preset)?;
    let path = dir(root, &p.id).join(PRESET);
    let body = serde_json::to_vec_pretty(&p).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir(root, &p.id)).map_err(|e| e.to_string())?;
    write_atomic(&path, &body).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(p)
}

/// Uninstall a preset's role files (edited ones stay) and remove it.
pub fn delete(root: &Path, claude_dir: &Path, id: &str) -> Result<InstallReport, String> {
    let p = load(root, id).ok_or_else(|| format!("no team preset {id}"))?;
    let report = uninstall(root, claude_dir, &p)?;
    std::fs::remove_dir_all(dir(root, id)).map_err(|e| e.to_string())?;
    Ok(report)
}

// ── Install ──────────────────────────────────────────────────────────

/// Where a preset's role files go: `~/.claude/agents` or
/// `<project>/.claude/agents`.
pub fn agents_dir(p: &TeamPreset, claude_dir: &Path) -> PathBuf {
    match p.scope {
        t::Scope::User => claude_dir.join("agents"),
        t::Scope::Project => project_agents_dir(Path::new(&p.project)),
    }
}

fn project_agents_dir(project: &Path) -> PathBuf {
    project.join(".claude").join("agents")
}

/// The project folder an agents dir belongs to (`<x>/.claude/agents` → `x`).
fn project_of(agents: &Path) -> Option<&Path> {
    agents.parent()?.parent()
}

fn read_manifest(root: &Path, id: &str) -> Manifest {
    std::fs::read_to_string(dir(root, id).join(MANIFEST))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write_manifest(root: &Path, id: &str, m: &Manifest) -> Result<(), String> {
    let path = dir(root, id).join(MANIFEST);
    if m.files.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(dir(root, id)).map_err(|e| e.to_string())?;
    let body = serde_json::to_vec_pretty(m).map_err(|e| e.to_string())?;
    write_atomic(&path, &body).map_err(|e| e.to_string())
}

/// What an install or uninstall did, or what it waits on.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallReport {
    /// Edited role files: nothing was written; ask keep / overwrite.
    pub needs_decision: bool,
    pub edited: Vec<String>,
    pub written: Vec<String>,
    pub removed: Vec<String>,
    /// Edited files left alone.
    pub kept: Vec<String>,
}

/// The agents dirs an install covers: the preset's own, the extra projects'
/// (a start in a worktree needs the roles there too) and every dir clash
/// wrote into before whose project still exists.
fn install_dirs(
    p: &TeamPreset,
    claude_dir: &Path,
    manifest: &Manifest,
    extra: &[&Path],
) -> Vec<PathBuf> {
    let mut dirs = vec![agents_dir(p, claude_dir)];
    if p.scope == t::Scope::Project {
        dirs.extend(extra.iter().map(|x| project_agents_dir(x)));
        for path in manifest.files.keys() {
            if let Some(agents) = Path::new(path).parent() {
                if project_of(agents).is_some_and(Path::is_dir) {
                    dirs.push(agents.to_path_buf());
                }
            }
        }
    }
    let mut seen = BTreeSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    dirs
}

fn read_disk(paths: impl IntoIterator<Item = String>) -> BTreeMap<String, String> {
    paths
        .into_iter()
        .filter_map(|p| std::fs::read_to_string(&p).ok().map(|c| (p, c)))
        .collect()
}

fn desired(p: &TeamPreset, dirs: &[PathBuf]) -> BTreeMap<String, String> {
    dirs.iter()
        .flat_map(|d| t::desired_files(p, &d.to_string_lossy()))
        .collect()
}

/// A preset's install state, for listings.
pub fn state(root: &Path, claude_dir: &Path, p: &TeamPreset) -> InstallState {
    let manifest = read_manifest(root, &p.id);
    let want = desired(p, &install_dirs(p, claude_dir, &manifest, &[]));
    let disk = read_disk(want.keys().chain(manifest.files.keys()).cloned());
    t::install_state(&t::plan_files(&want, &disk, &manifest), &manifest)
}

/// Where an install's extra directories' role files may go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extra {
    /// Like the preset's own: committed unless it is `localOnly`.
    AsPreset,
    /// Always kept out of commits: a workflow round's worktree.
    LocalOnly,
}

/// Render a preset's role files. `overwrite_edited`: `None` writes nothing
/// when a file was edited and reports it; `Some(false)` keeps edits;
/// `Some(true)` overwrites them.
pub fn install(
    root: &Path,
    claude_dir: &Path,
    p: &TeamPreset,
    extra: &[&Path],
    extra_files: Extra,
    overwrite_edited: Option<bool>,
) -> Result<InstallReport, String> {
    let p = t::validated(p)?;
    if p.scope == t::Scope::Project && !Path::new(&p.project).is_dir() {
        return Err(format!("{} is not a folder", p.project));
    }
    let manifest = read_manifest(root, &p.id);
    let dirs = install_dirs(&p, claude_dir, &manifest, extra);
    let want = desired(&p, &dirs);
    let disk = read_disk(want.keys().chain(manifest.files.keys()).cloned());
    let plan = t::plan_files(&want, &disk, &manifest);
    let mut report = InstallReport {
        edited: plan
            .iter()
            .filter(|f| f.step == FileStep::Edited)
            .map(|f| f.path.clone())
            .collect(),
        ..InstallReport::default()
    };
    let Some(overwrite) = overwrite_edited.or((!t::needs_decision(&plan)).then_some(false)) else {
        report.needs_decision = true;
        return Ok(report);
    };
    // The preset's own folder follows `localOnly`, even when a round runs there.
    let mut local = manifest.local.clone();
    if extra_files == Extra::LocalOnly {
        let own = agents_dir(&p, claude_dir);
        local.extend(
            extra
                .iter()
                .map(|x| project_agents_dir(x))
                .filter(|d| *d != own)
                .map(|d| d.to_string_lossy().into_owned()),
        );
    }
    let mut next = Manifest::default();
    for f in &plan {
        let content = want.get(&f.path).map(String::as_str).unwrap_or("");
        if t::writes(f.step, overwrite) {
            let path = Path::new(&f.path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            write_atomic(path, content.as_bytes()).map_err(|e| format!("{}: {e}", f.path))?;
            report.written.push(f.path.clone());
        } else if f.step == FileStep::Remove {
            std::fs::remove_file(&f.path).map_err(|e| format!("{}: {e}", f.path))?;
            report.removed.push(f.path.clone());
        } else if matches!(f.step, FileStep::Edited | FileStep::KeepEdited) {
            report.kept.push(f.path.clone());
        }
        if let Some(hash) = t::record_after(f.step, overwrite, content, manifest.files.get(&f.path))
        {
            next.files.insert(f.path.clone(), hash);
        }
    }
    // Only dirs that still hold one of clash's files stay local.
    next.local = local
        .into_iter()
        .filter(|d| {
            next.files
                .keys()
                .any(|f| Path::new(f).parent() == Some(Path::new(d)))
        })
        .collect();
    write_manifest(root, &p.id, &next)?;
    if p.scope == t::Scope::Project {
        set_excludes(&p, &dirs, |agents| {
            p.local_only || next.local.contains(&*agents.to_string_lossy())
        });
    }
    Ok(report)
}

/// Remove a preset's role files; edited ones stay.
pub fn uninstall(root: &Path, claude_dir: &Path, p: &TeamPreset) -> Result<InstallReport, String> {
    let manifest = read_manifest(root, &p.id);
    let disk = read_disk(manifest.files.keys().cloned());
    let mut report = InstallReport::default();
    for f in t::plan_uninstall(&disk, &manifest) {
        match f.step {
            FileStep::Remove => {
                std::fs::remove_file(&f.path).map_err(|e| format!("{}: {e}", f.path))?;
                report.removed.push(f.path);
            }
            FileStep::KeepEdited => report.kept.push(f.path),
            _ => {}
        }
    }
    write_manifest(root, &p.id, &Manifest::default())?;
    if p.scope == t::Scope::Project {
        set_excludes(p, &install_dirs(p, claude_dir, &manifest, &[]), |_| false);
    }
    Ok(report)
}

/// A project's repository `info/exclude` and the project's place inside the
/// repository (`""`, `sub/`); `None` outside a repository.
fn exclude_target(project: &Path) -> Option<(PathBuf, String)> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(project)
        .args(["rev-parse", "--show-prefix", "--git-path", "info/exclude"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    let prefix = lines.next()?.to_string();
    let rel = lines.next()?;
    let path = if Path::new(rel).is_absolute() {
        PathBuf::from(rel)
    } else {
        project.join(rel)
    };
    // One spelling per file: a repository's worktrees share it.
    let path = match (path.parent().map(std::fs::canonicalize), path.file_name()) {
        (Some(Ok(dir)), Some(name)) => dir.join(name),
        _ => path,
    };
    Some((path, prefix))
}

/// Write this team's block once per repository: the patterns of every
/// agents dir in it whose role files `local` keeps out of commits. Worktrees
/// share their repository's `info/exclude`, so a block per directory would
/// overwrite the others'.
fn set_excludes(p: &TeamPreset, dirs: &[PathBuf], local: impl Fn(&Path) -> bool) {
    let mut files: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    for agents in dirs {
        let Some((file, prefix)) = project_of(agents).and_then(exclude_target) else {
            continue;
        };
        let lines = files.entry(file).or_default();
        if local(agents) {
            for l in t::exclude_patterns(p, &prefix) {
                if !lines.contains(&l) {
                    lines.push(l);
                }
            }
        }
    }
    for (path, lines) in files {
        set_exclude(&path, &p.id, &lines);
    }
}

/// Set this team's block in one `info/exclude`.
fn set_exclude(path: &Path, id: &str, lines: &[String]) {
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let next = t::exclude_update(&existing, id, lines);
    if next == existing {
        return;
    }
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| write_atomic(path, next.as_bytes()));
    if let Err(e) = written {
        tracing::warn!("team {id}: {} not written: {e}", path.display());
    }
}

// ── Adopt ────────────────────────────────────────────────────────────

/// A draft preset from `<project>/.claude/agents/*.md`.
pub fn adopt(project: &Path) -> Result<t::Adopted, String> {
    let agents = project_agents_dir(project);
    let mut files: Vec<(String, String)> = std::fs::read_dir(&agents)
        .map_err(|e| format!("{}: {e}", agents.display()))?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
        .filter_map(|e| {
            let text = std::fs::read_to_string(e.path()).ok()?;
            Some((e.file_name().to_string_lossy().into_owned(), text))
        })
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(format!("no agent files in {}", agents.display()));
    }
    Ok(t::adopt(&project.to_string_lossy(), &files))
}

// ── Starting a lead ──────────────────────────────────────────────────

/// A gated lead's `--settings`, rebuilt from clash's hooks registration and
/// the gate; `None` for a preset without a gate.
pub fn lead_settings(root: &Path, p: &TeamPreset) -> Result<Option<PathBuf>, String> {
    if p.gate.is_empty() {
        return Ok(None);
    }
    let cli = crate::infrastructure::keepers::cli_bin()
        .ok_or("a task gate runs `clash team gate`, and no clash CLI was found")?;
    let hooks = std::fs::read_to_string(crate::infrastructure::hooks::hook_settings_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    let doc = t::lead_settings(hooks, &t::gate_hook_command(&cli.to_string_lossy(), &p.id));
    let path = dir(root, &p.id).join(SETTINGS);
    let body = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir(root, &p.id)).map_err(|e| e.to_string())?;
    write_atomic(&path, &body).map_err(|e| e.to_string())?;
    Ok(Some(path))
}

/// [`lead_settings`] for a relaunch: a preset since removed, or a gate that
/// cannot be built, costs the gate and never the session.
pub fn relaunch_settings(id: &str) -> Option<PathBuf> {
    let root = root();
    let p = load(&root, id)?;
    lead_settings(&root, &p).unwrap_or_else(|e| {
        tracing::warn!("team {id}: lead relaunched without its gate: {e}");
        None
    })
}

/// A lead ready to launch: its preset, where it runs, its gate.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub preset: TeamPreset,
    pub cwd: String,
    pub settings: Option<PathBuf>,
}

impl Prepared {
    /// The lead's first input: the prompt (`text` replaces the named one's)
    /// and the spawn line.
    pub fn prompt(&self, prompt_id: Option<&str>, text: Option<&str>) -> Result<String, String> {
        Ok(t::lead_prompt(
            &self.preset,
            &t::prompt_text(&self.preset, prompt_id, text)?,
        ))
    }
}

/// Check a start, install the roles where the lead runs (edits kept) and
/// build the gate. `cwd` defaults to the preset's project.
pub fn prepare(
    agents: &Agents,
    claude_dir: &Path,
    id: &str,
    cwd: Option<&str>,
) -> Result<Prepared, String> {
    prepare_in(agents, claude_dir, id, cwd, Extra::AsPreset)
}

/// [`prepare`] for a workflow round in `worktree`, whose role files never
/// go into the round's commits.
pub fn prepare_round(
    agents: &Agents,
    claude_dir: &Path,
    id: &str,
    worktree: &str,
) -> Result<Prepared, String> {
    prepare_in(agents, claude_dir, id, Some(worktree), Extra::LocalOnly)
}

fn prepare_in(
    agents: &Agents,
    claude_dir: &Path,
    id: &str,
    cwd: Option<&str>,
    extra_files: Extra,
) -> Result<Prepared, String> {
    if !agents.teams_enabled {
        return Err("agent teams are off (Settings → Claude Code, or `[teams] enabled`)".into());
    }
    let root = root();
    let p = load(&root, id).ok_or_else(|| format!("no team preset {id}"))?;
    let p = t::validated(&p)?;
    let cwd = cwd
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_string)
        .or_else(|| (!p.project.is_empty()).then(|| p.project.clone()))
        .ok_or("a team start needs a working directory")?;
    if !Path::new(&cwd).is_dir() {
        return Err(format!("{cwd} is not a folder"));
    }
    install(
        &root,
        claude_dir,
        &p,
        &[Path::new(&cwd)],
        extra_files,
        Some(false),
    )?;
    let settings = lead_settings(&root, &p)?;
    Ok(Prepared {
        preset: p,
        cwd,
        settings,
    })
}

/// The lead's command line: a fresh Claude Code session with the lead's env
/// and flags, and `first` (the prompt, perhaps framed) as its first input.
pub fn lead_launch(agents: &Agents, session_id: &str, prepared: &Prepared, first: &str) -> Launch {
    let kind = AgentKind::Claude;
    let mut launch = agents.team_lead(
        kind,
        agents.fresh(kind, session_id, &prepared.cwd),
        prepared.settings.as_deref(),
    );
    launch.args = agent::with_prompt(kind, launch.args, first);
    launch
}

/// The lead's session name.
pub fn lead_name(p: &TeamPreset) -> String {
    if p.name.is_empty() {
        format!("{} team", p.id)
    } else {
        format!("{} team", p.name)
    }
}

// ── The gate (`clash team gate <id>`) ────────────────────────────────

/// Run the closing teammate's gate: `(exit code, stderr)`. Exit 2 keeps the
/// task open; a missing preset, role or command lets it close.
pub fn run_gate(root: &Path, id: &str, input_json: &str) -> (i32, String) {
    let Some(p) = load(root, id) else {
        return (0, String::new());
    };
    let input = t::parse_gate_input(input_json);
    let Some(cmd) = t::gate_command(&p, &input.teammate_name) else {
        return (0, String::new());
    };
    let cwd = [
        input.cwd.clone(),
        std::env::var("CLAUDE_PROJECT_DIR").unwrap_or_default(),
    ]
    .into_iter()
    .find(|d| !d.is_empty() && Path::new(d).is_dir())
    .unwrap_or_else(|| ".".into());
    match std::process::Command::new("sh")
        .args(["-c", cmd])
        .current_dir(&cwd)
        .stdin(std::process::Stdio::null())
        .output()
    {
        Ok(out) if out.status.success() => (0, String::new()),
        Ok(out) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            (
                2,
                t::gate_failure(&input.task_subject, cmd, out.status.code(), &text),
            )
        }
        Err(e) => (
            2,
            t::gate_failure(&input.task_subject, cmd, None, &e.to_string()),
        ),
    }
}

// ── Claude Code's team files (read-only) ─────────────────────────────

/// Every team folder's `config.json`; one being written is skipped.
pub fn load_configs(claude_dir: &Path) -> Vec<t::TeamConfig> {
    std::fs::read_dir(claude_dir.join("teams"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("config.json")).ok())
        .filter_map(|s| t::parse_config(&s))
        .collect()
}

fn safe_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\']) && name != ".." && name != "."
}

fn load_inboxes(claude_dir: &Path, team: &str) -> Vec<(String, Vec<t::InboxMessage>)> {
    if !safe_name(team) {
        return Vec::new();
    }
    let mut out: Vec<(String, Vec<t::InboxMessage>)> =
        std::fs::read_dir(claude_dir.join("teams").join(team).join("inboxes"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let agent = name.strip_suffix(".json")?.to_string();
                let text = std::fs::read_to_string(e.path()).ok()?;
                Some((agent, t::parse_inbox(&text)))
            })
            .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn load_tasks(claude_dir: &Path, team: &str) -> Vec<t::Task> {
    if !safe_name(team) {
        return Vec::new();
    }
    std::fs::read_dir(claude_dir.join("tasks").join(team))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            !n.starts_with('.') && n.ends_with(".json")
        })
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|s| t::parse_task(&s))
        .collect()
}

/// The live view of the team `session_id` leads; `None` when it leads none.
pub fn live(
    claude_dir: &Path,
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
    lead_running: bool,
) -> Option<t::TeamLive> {
    let configs = load_configs(claude_dir);
    let cfg = t::config_for(&configs, registry, session_id)?;
    let (acts, heard) = mate_activities(claude_dir, cfg, lead_running);
    Some(t::live(
        cfg,
        &load_inboxes(claude_dir, &cfg.name),
        load_tasks(claude_dir, &cfg.name),
        registry::registered_team(registry, session_id),
        lead_running,
        &acts,
        &heard,
    ))
}

/// What each teammate of `cfg` is doing, by name, and the messages the
/// team's transcripts show. Claude Code keeps a teammate's own transcript
/// under its lead's conversation
/// (`projects/<project>/<lead session>/subagents/agent-*.jsonl`), its
/// `.meta.json` naming the team, the teammate and its task.
fn mate_activities(
    claude_dir: &Path,
    cfg: &t::TeamConfig,
    lead_running: bool,
) -> (BTreeMap<String, t::MateActivity>, Vec<t::MessageView>) {
    let mut out = BTreeMap::new();
    let mut heard = Vec::new();
    if cfg.lead_session_id.is_empty() {
        return (out, heard);
    }
    let Some(dir) = std::fs::read_dir(claude_dir.join("projects"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|p| p.path().join(&cfg.lead_session_id).join("subagents"))
        .find(|d| d.is_dir())
    else {
        return (out, heard);
    };
    if let Some(project) = dir.parent().and_then(Path::parent) {
        let lead = project.join(format!("{}.jsonl", cfg.lead_session_id));
        heard.extend(heard_messages(&lead, t::LEAD_NAME));
    }
    let user = dirs::home_dir().unwrap_or_default();
    let user = user.to_string_lossy();
    for meta in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let path = meta.path();
        let Some(stem) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".meta.json"))
        else {
            continue;
        };
        let Some(v) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        else {
            continue;
        };
        let field = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("");
        let name = field("name");
        if field("teamName") != cfg.name || name.is_empty() {
            continue;
        }
        let cwd = cfg
            .members
            .iter()
            .find(|m| m.name == name)
            .map_or("", |m| m.cwd.as_str());
        let roots = crate::application::activity::Roots {
            home: "",
            cwd,
            user: &user,
        };
        let transcript = dir.join(format!("{stem}.jsonl"));
        heard.extend(heard_messages(&transcript, name));
        let runs = crate::infrastructure::activity::agent_runs(&transcript, &roots);
        let Some(act) = t::mate_activity(&runs, lead_running, field("description")) else {
            continue;
        };
        // A name respawned keeps its newest transcript.
        if out
            .get(name)
            .is_none_or(|a: &t::MateActivity| a.at <= act.at)
        {
            out.insert(name.to_string(), act);
        }
    }
    (out, heard)
}

/// How much of a transcript's end is read for its messages.
const HEARD_TAIL_BYTES: u64 = 2 * 1024 * 1024;

type HeardCache = HashMap<PathBuf, (u64, Option<SystemTime>, Vec<t::MessageView>)>;
static HEARD: Mutex<Option<HeardCache>> = Mutex::new(None);

/// The messages `to` received, from its transcript at `path`; read again
/// only when the file's size or time moved.
fn heard_messages(path: &Path, to: &str) -> Vec<t::MessageView> {
    let meta = std::fs::metadata(path).ok();
    let key = (
        meta.as_ref().map_or(0, |m| m.len()),
        meta.and_then(|m| m.modified().ok()),
    );
    if key.0 == 0 {
        return Vec::new();
    }
    let mut cache = HEARD.lock().unwrap_or_else(|e| e.into_inner());
    let map = cache.get_or_insert_with(HashMap::new);
    if let Some((len, at, msgs)) = map.get(path) {
        if (*len, *at) == key {
            return msgs.clone();
        }
    }
    let lines = crate::infrastructure::omp::read_tail(path, HEARD_TAIL_BYTES);
    let msgs = t::heard_messages(lines.iter().map(String::as_str), to);
    map.insert(path.to_path_buf(), (key.0, key.1, msgs.clone()));
    msgs
}

// ── Claude Code's own settings (read-only) ───────────────────────────

/// A settings file that sets the teams variable.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Detected {
    #[serde(rename = "where")]
    pub location: String,
    pub value: String,
    pub meaning: String,
}

/// The teams variable in `~/.claude/settings.json` and in each project's
/// `.claude/settings.json` / `.claude/settings.local.json`.
pub fn detect_flags(claude_dir: &Path, projects: &[String]) -> Vec<Detected> {
    let mut files = vec![claude_dir.join("settings.json")];
    let mut seen = BTreeSet::new();
    for project in projects.iter().filter(|p| p.starts_with('/')).take(200) {
        if seen.insert(project.as_str()) {
            let dot = Path::new(project).join(".claude");
            files.push(dot.join("settings.json"));
            files.push(dot.join("settings.local.json"));
        }
    }
    files
        .into_iter()
        .filter_map(|f| {
            let value = t::settings_flag(&std::fs::read_to_string(&f).ok()?)?;
            Some(Detected {
                location: f.to_string_lossy().into_owned(),
                meaning: t::flag_meaning(&value).to_string(),
                value,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_teammates_activity_is_read_from_its_transcript_under_the_lead() {
        let tmp = tempfile::tempdir().unwrap();
        let sub = tmp.path().join("projects/-w/lead-1/subagents");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(
            sub.join("agent-aps-1-x.meta.json"),
            r#"{"name":"ps-1","teamName":"t","taskKind":"in_process_teammate","description":"Check the API"}"#,
        )
        .unwrap();
        std::fs::write(
            sub.join("agent-aps-1-x.jsonl"),
            [
                r#"{"type":"user","isSidechain":true,"timestamp":"2026-12-07T11:00:00Z","message":{"role":"user","content":"<teammate-message teammate_id=\"team-lead\" summary=\"Check it\">go</teammate-message>"}}"#,
                r#"{"type":"assistant","isSidechain":true,"timestamp":"2026-12-07T11:00:05Z","message":{"role":"assistant","stop_reason":"tool_use","content":[{"type":"tool_use","id":"x","name":"Bash","input":{"command":"ls","description":"List files"}}]}}"#,
            ]
            .join("\n"),
        )
        .unwrap();
        // The lead's own transcript, beside its folder, holds what it heard.
        std::fs::write(
            tmp.path().join("projects/-w/lead-1.jsonl"),
            r#"{"type":"user","timestamp":"2026-12-07T11:01:00Z","message":{"role":"user","content":"<teammate-message teammate_id=\"ps-1\">done</teammate-message>"}}"#,
        )
        .unwrap();
        // Another team's teammate in the same folder is not this team's.
        std::fs::write(
            sub.join("agent-b.meta.json"),
            r#"{"name":"b","teamName":"other"}"#,
        )
        .unwrap();
        let cfg = t::parse_config(
            r#"{"name":"t","leadSessionId":"lead-1","members":[{"name":"team-lead"},{"name":"ps-1","cwd":"/w"}]}"#,
        )
        .unwrap();
        let (acts, heard) = mate_activities(tmp.path(), &cfg, true);
        assert_eq!(acts.len(), 1);
        assert!(acts["ps-1"].working);
        assert_eq!(acts["ps-1"].doing, "List files");
        assert_eq!(acts["ps-1"].task, "Check the API");
        let pairs: Vec<(&str, &str, &str)> = heard
            .iter()
            .map(|m| (m.from.as_str(), m.to.as_str(), m.text.as_str()))
            .collect();
        assert_eq!(
            pairs,
            [("ps-1", "team-lead", "done"), ("team-lead", "ps-1", "go")]
        );
        assert!(!mate_activities(tmp.path(), &cfg, false).0["ps-1"].working);
    }

    fn preset(project: &Path) -> TeamPreset {
        let mut p = t::templates().remove(0);
        p.scope = t::Scope::Project;
        p.project = project.to_string_lossy().into_owned();
        p
    }

    #[test]
    fn presets_round_trip_and_bad_ones_are_refused() {
        let root = tempfile::TempDir::new().unwrap();
        let project = tempfile::TempDir::new().unwrap();
        let saved = save(root.path(), &preset(project.path())).unwrap();
        assert_eq!(load(root.path(), "feature-crew"), Some(saved));
        assert_eq!(list(root.path()).len(), 1);
        let mut bad = preset(project.path());
        bad.id = "../x".into();
        assert!(save(root.path(), &bad).is_err());
        assert!(load(root.path(), "../x").is_none());
    }

    #[test]
    fn install_keeps_edits_until_asked_and_uninstall_leaves_them() {
        let root = tempfile::TempDir::new().unwrap();
        let project = tempfile::TempDir::new().unwrap();
        let claude = tempfile::TempDir::new().unwrap();
        let mut p = preset(project.path());
        p.local_only = false;
        let r = install(root.path(), claude.path(), &p, &[], Extra::AsPreset, None).unwrap();
        assert_eq!(r.written.len(), 3);
        assert_eq!(
            state(root.path(), claude.path(), &p),
            InstallState::Installed
        );
        let backend = project
            .path()
            .join(".claude/agents/feature-crew-backend.md");
        let text = std::fs::read_to_string(&backend).unwrap();
        assert!(text.starts_with("---\nname: feature-crew-backend\n"));

        std::fs::write(&backend, "mine").unwrap();
        assert_eq!(state(root.path(), claude.path(), &p), InstallState::Edited);
        let asked = install(root.path(), claude.path(), &p, &[], Extra::AsPreset, None).unwrap();
        assert!(asked.needs_decision && asked.written.is_empty());
        assert_eq!(std::fs::read_to_string(&backend).unwrap(), "mine");
        let kept = install(
            root.path(),
            claude.path(),
            &p,
            &[],
            Extra::AsPreset,
            Some(false),
        )
        .unwrap();
        assert_eq!(kept.kept.len(), 1);
        assert_eq!(std::fs::read_to_string(&backend).unwrap(), "mine");

        // A removed role's unedited file goes; the edited one stays.
        p.roles.retain(|r| r.name != "frontend");
        let r = install(
            root.path(),
            claude.path(),
            &p,
            &[],
            Extra::AsPreset,
            Some(false),
        )
        .unwrap();
        assert_eq!(r.removed.len(), 1);
        let gone = uninstall(root.path(), claude.path(), &p).unwrap();
        assert_eq!(gone.removed.len(), 1);
        assert_eq!(gone.kept.len(), 1);
        assert!(backend.is_file());
        assert!(!root.path().join("feature-crew").join(MANIFEST).exists());
    }

    #[test]
    fn a_start_elsewhere_installs_there_too_and_later_installs_follow() {
        let root = tempfile::TempDir::new().unwrap();
        let project = tempfile::TempDir::new().unwrap();
        let worktree = tempfile::TempDir::new().unwrap();
        let claude = tempfile::TempDir::new().unwrap();
        let mut p = preset(project.path());
        install(
            root.path(),
            claude.path(),
            &p,
            &[worktree.path()],
            Extra::AsPreset,
            None,
        )
        .unwrap();
        let there = worktree
            .path()
            .join(".claude/agents/feature-crew-reviewer.md");
        assert!(there.is_file());
        p.roles[2].description = "Reviews harder.".into();
        install(root.path(), claude.path(), &p, &[], Extra::AsPreset, None).unwrap();
        assert!(std::fs::read_to_string(&there)
            .unwrap()
            .contains("Reviews harder."));
    }

    #[test]
    fn local_only_roles_are_excluded_in_the_repository() {
        let root = tempfile::TempDir::new().unwrap();
        let project = tempfile::TempDir::new().unwrap();
        let claude = tempfile::TempDir::new().unwrap();
        let git = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(project.path())
            .status();
        if !git.is_ok_and(|s| s.success()) {
            return;
        }
        let mut p = preset(project.path());
        p.local_only = true;
        install(root.path(), claude.path(), &p, &[], Extra::AsPreset, None).unwrap();
        let exclude = project.path().join(".git/info/exclude");
        let text = std::fs::read_to_string(&exclude).unwrap();
        assert!(text.contains("/.claude/agents/feature-crew-backend.md"));
        uninstall(root.path(), claude.path(), &p).unwrap();
        assert!(!std::fs::read_to_string(&exclude)
            .unwrap()
            .contains("clash team"));
    }

    fn git(dir: &Path, args: &[&str]) -> Option<String> {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(dir)
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    #[test]
    fn role_files_stay_out_of_commits_in_a_subfolder_and_a_rounds_worktree() {
        let root = tempfile::TempDir::new().unwrap();
        let repo = tempfile::TempDir::new().unwrap();
        let elsewhere = tempfile::TempDir::new().unwrap();
        let claude = tempfile::TempDir::new().unwrap();
        let wt = elsewhere.path().join("wt");
        if git(repo.path(), &["init", "-q"]).is_none()
            || git(repo.path(), &["commit", "-q", "--allow-empty", "-m", "i"]).is_none()
            || git(
                repo.path(),
                &["worktree", "add", "-q", &wt.to_string_lossy()],
            )
            .is_none()
        {
            return;
        }
        let sub = repo.path().join("apps").join("web");
        std::fs::create_dir_all(&sub).unwrap();
        let exclude = repo.path().join(".git/info/exclude");
        let read = || std::fs::read_to_string(&exclude).unwrap_or_default();

        let mut p = preset(&sub);
        p.local_only = true;
        install(root.path(), claude.path(), &p, &[], Extra::AsPreset, None).unwrap();
        assert!(read().contains("/apps/web/.claude/agents/feature-crew-backend.md"));
        let untracked = git(&sub, &["status", "--porcelain", "--untracked-files=all"]);
        assert!(!untracked.unwrap().contains("feature-crew"));

        // A round's worktree is kept out whatever the preset says, and a
        // later plain install leaves it so.
        p.local_only = false;
        install(
            root.path(),
            claude.path(),
            &p,
            &[&wt],
            Extra::LocalOnly,
            Some(false),
        )
        .unwrap();
        install(
            root.path(),
            claude.path(),
            &p,
            &[],
            Extra::AsPreset,
            Some(false),
        )
        .unwrap();
        let text = read();
        assert!(text.contains("\n/.claude/agents/feature-crew-backend.md\n"));
        assert!(!text.contains("/apps/web/"), "{text}");
        assert_eq!(text.matches("# clash team feature-crew").count(), 1);
        let untracked = git(&wt, &["status", "--porcelain", "--untracked-files=all"]);
        assert!(!untracked.unwrap().contains("feature-crew"));

        uninstall(root.path(), claude.path(), &p).unwrap();
        assert!(!read().contains("clash team"));
    }

    #[test]
    fn the_gate_keeps_a_failing_task_open() {
        let root = tempfile::TempDir::new().unwrap();
        let project = tempfile::TempDir::new().unwrap();
        let mut p = preset(project.path());
        p.gate.insert("backend".into(), "echo nope; exit 3".into());
        save(root.path(), &p).unwrap();
        let input = |who: &str| {
            format!(
                r#"{{"teammate_name":"{who}","task_subject":"S","cwd":"{}"}}"#,
                project.path().display()
            )
        };
        let (code, msg) = run_gate(root.path(), "feature-crew", &input("backend"));
        assert_eq!(code, 2);
        assert!(msg.contains("exited 3") && msg.contains("nope"));
        assert_eq!(
            run_gate(root.path(), "feature-crew", &input("reviewer")).0,
            0
        );
        assert_eq!(run_gate(root.path(), "missing", &input("backend")).0, 0);
    }

    #[test]
    fn runtime_files_are_read_tolerantly() {
        let claude = tempfile::TempDir::new().unwrap();
        let team = claude.path().join("teams/session-abc");
        std::fs::create_dir_all(team.join("inboxes")).unwrap();
        std::fs::write(
            team.join("config.json"),
            r#"{"name":"session-abc","leadSessionId":"L","members":[{"name":"team-lead"},{"name":"core","isActive":true}]}"#,
        )
        .unwrap();
        std::fs::write(
            team.join("inboxes/team-lead.json"),
            r#"[{"from":"core","text":"hi","timestamp":"1"}]"#,
        )
        .unwrap();
        std::fs::write(team.join("inboxes/core.json"), "{ half written").unwrap();
        std::fs::create_dir_all(claude.path().join("teams/broken")).unwrap();
        std::fs::write(claude.path().join("teams/broken/config.json"), "{").unwrap();
        let tasks = claude.path().join("tasks/session-abc");
        std::fs::create_dir_all(&tasks).unwrap();
        std::fs::write(
            tasks.join("1.json"),
            r#"{"id":"1","subject":"S","status":"pending"}"#,
        )
        .unwrap();
        std::fs::write(tasks.join(".lock"), "").unwrap();
        std::fs::write(tasks.join(".highwatermark"), "1").unwrap();

        assert_eq!(load_configs(claude.path()).len(), 1);
        let registry = HashMap::new();
        let view = live(claude.path(), &registry, "L", true).unwrap();
        assert_eq!(view.members.len(), 2);
        assert_eq!(view.tasks.len(), 1);
        assert_eq!(view.messages.len(), 1);
        assert!(live(claude.path(), &registry, "other", true).is_none());
    }

    #[test]
    fn settings_files_that_set_the_variable_are_found() {
        let claude = tempfile::TempDir::new().unwrap();
        let project = tempfile::TempDir::new().unwrap();
        std::fs::write(
            claude.path().join("settings.json"),
            r#"{"env":{"CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS":"1"}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(project.path().join(".claude")).unwrap();
        std::fs::write(
            project.path().join(".claude/settings.local.json"),
            r#"{"env":{"CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS":"0"}}"#,
        )
        .unwrap();
        let p = project.path().to_string_lossy().into_owned();
        let found = detect_flags(claude.path(), &[p.clone(), p]);
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].value, "0");
        assert!(found[1].location.ends_with("settings.local.json"));
    }
}
