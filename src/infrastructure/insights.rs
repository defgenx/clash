//! Insights, IO half: reads Claude Code transcripts, workflow change
//! requests and what already exists; writes run folders, `state.json`, a
//! suggested skill and an appended instruction. The rules are
//! `application::insights`; the contract is `docs/insights.md`.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use crate::application::harness::InsightReader;
use crate::application::insights::{
    self as ins, Context, Digest, Extract, InsightsState, ItemBrief, KeeperBrief, Note,
    OpenSuggestion, Outcome, OutcomeKind, RunRecord, RunStatus, SkillBrief, SuggestionKind,
    Suggestions,
};
use crate::domain::entities::AgentKind;
use crate::infrastructure::agent::{Agents, Launch};
use crate::infrastructure::config::Config;
use crate::infrastructure::fs::atomic::write_atomic;
use crate::infrastructure::hooks::registry::{self, ClashSession};
use crate::infrastructure::keepers::local;

const STATE: &str = "state.json";
const DIGEST: &str = "digest.json";
const CONTEXT: &str = "context.json";
const SUGGESTIONS: &str = "suggestions.json";

/// `<platform data dir>/clash/insights`, outside `~/.claude`: Claude Code
/// refuses an agent's writes anywhere under a `.claude` folder, edits
/// allowed or not, and the analyst writes its file here.
pub fn root() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("clash")
        .join("insights")
}

/// A run's folder; `id` is checked by every caller taking it from outside
/// ([`ins::valid_run_id`]).
pub fn run_dir(root: &Path, id: &str) -> PathBuf {
    root.join("runs").join(id)
}

/// Whether this process starts automatic runs: the first to take the
/// `flock` on `insights/.owner` keeps it for its lifetime.
pub fn claim_owner(root: &Path) -> bool {
    use std::sync::Mutex;
    static HELD: Mutex<Option<nix::fcntl::Flock<std::fs::File>>> = Mutex::new(None);
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if held.is_some() {
        return true;
    }
    if std::fs::create_dir_all(root).is_err() {
        return false;
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(".owner"))
    else {
        return false;
    };
    match nix::fcntl::Flock::lock(file, nix::fcntl::FlockArg::LockExclusiveNonblock) {
        Ok(lock) => {
            *held = Some(lock);
            true
        }
        Err(_) => false,
    }
}

// ── State ────────────────────────────────────────────────────────────

/// `state.json`; missing fields default. An unreadable file is set aside
/// as `state.json.bad` rather than overwritten, so outcomes are never lost
/// silently.
pub fn load_state(root: &Path) -> InsightsState {
    let path = root.join(STATE);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return InsightsState::default();
    };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        tracing::warn!("insights: {} unreadable ({e}); set aside", path.display());
        let _ = std::fs::rename(&path, root.join("state.json.bad"));
        InsightsState::default()
    })
}

/// Read-modify-write `state.json` under an exclusive lock (the GUI and the
/// CLI both write it); written only on change.
pub fn with_state<T>(root: &Path, f: impl FnOnce(&mut InsightsState) -> T) -> std::io::Result<T> {
    std::fs::create_dir_all(root)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(".state.lock"))?;
    let _held = nix::fcntl::Flock::lock(lock, nix::fcntl::FlockArg::LockExclusive)
        .map_err(|(_, e)| std::io::Error::from(e))?;
    let before = load_state(root);
    let mut state = before.clone();
    let out = f(&mut state);
    if state != before {
        write_atomic(&root.join(STATE), &pretty(&state)?)?;
    }
    Ok(out)
}

// ── Transcripts ──────────────────────────────────────────────────────

/// `projects/*/*.jsonl` modified at or after `from_ms`.
pub fn transcript_files(projects: &Path, from_ms: i64) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for project in std::fs::read_dir(projects).into_iter().flatten().flatten() {
        for file in std::fs::read_dir(project.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = file.path();
            if path.extension().is_some_and(|x| x == "jsonl")
                && modified_ms(&path).is_some_and(|m| m >= from_ms)
            {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

fn modified_ms(path: &Path) -> Option<i64> {
    let m = std::fs::metadata(path).ok()?.modified().ok()?;
    let d = m.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(d.as_millis()).ok()
}

/// One transcript, streamed line by line through its harness's reader.
pub fn extract_file(path: &Path, read: InsightReader) -> Extract {
    let mut out = Extract {
        session: path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        ..Extract::default()
    };
    let Ok(file) = std::fs::File::open(path) else {
        return out;
    };
    let mut reader = BufReader::with_capacity(1 << 20, file);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        read(&String::from_utf8_lossy(&buf), &mut out);
    }
    out
}

/// Conversation ids whose first prompt is clash's: workflow and keeper
/// sessions, current and earlier conversations alike.
pub fn bot_sessions(registry: &HashMap<String, ClashSession>) -> HashSet<String> {
    registry
        .iter()
        .filter(|(_, s)| s.workflow || s.keeper.is_some() || s.started_by.is_some())
        .flat_map(|(key, s)| {
            [key.clone(), s.claude_session_id.clone()]
                .into_iter()
                .chain(s.previous_ids.iter().cloned())
        })
        .filter(|id| !id.is_empty())
        .collect()
}

/// Change-request notes (`review.md`'s `## Iteration N — <local stamp>`)
/// written inside the window.
pub fn change_requests(workflows_root: &Path, from_ms: i64, to_ms: i64) -> Vec<Note> {
    use chrono::TimeZone;
    let items =
        crate::infrastructure::fs::workflows::load_items(workflows_root).unwrap_or_default();
    let mut out = Vec::new();
    for item in items {
        let md =
            std::fs::read_to_string(Path::new(&item.path).join("review.md")).unwrap_or_default();
        for it in crate::application::workflow::parse_review_iterations(&md) {
            let stamp = it.heading.get(..16).unwrap_or_default();
            let Some(at) = chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d %H:%M")
                .ok()
                .and_then(|t| chrono::Local.from_local_datetime(&t).earliest())
                .map(|t| t.timestamp_millis())
            else {
                continue;
            };
            if !(from_ms..=to_ms).contains(&at) {
                continue;
            }
            // Only your words: notes clash composed, and the sections it
            // appends, are left out.
            if let Some(text) = ins::own_note(&it.note) {
                out.push(Note {
                    at,
                    project: item.meta.repo_path.clone(),
                    item: if item.meta.title.is_empty() {
                        item.slug.clone()
                    } else {
                        item.meta.title.clone()
                    },
                    text,
                });
            }
        }
    }
    out
}

fn home_dir() -> String {
    dirs::home_dir()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The last `days` days of work, as the digest. Reads only; writes nothing.
pub fn digest(cfg: &Config, days: u32, now: i64) -> Digest {
    let days = days.clamp(1, 60);
    let from = now - i64::from(days) * 86_400_000;
    let files: Vec<(PathBuf, InsightReader)> = crate::infrastructure::harness::all()
        .filter_map(|r| {
            let read = crate::application::harness::of(r.kind()).insight_reader()?;
            let home = r.settings(cfg).home;
            Some(
                r.insight_transcripts(&home, from)
                    .into_iter()
                    .map(move |p| (p, read)),
            )
        })
        .flatten()
        .collect();
    let extracts = extract_all(&files);
    let bots = bot_sessions(&registry::load());
    let home = home_dir();
    let mut exclude = ins::exclude_list(&cfg.insights.exclude, &home);
    // The analyst's own sessions run in the run folders.
    let own = root();
    exclude.extend(
        std::fs::canonicalize(&own)
            .ok()
            .map(|p| p.to_string_lossy().into_owned()),
    );
    exclude.push(own.to_string_lossy().into_owned());
    let notes = change_requests(&cfg.workflows_dir(), from, now);
    ins::build_digest(&ins::Sources {
        extracts: &extracts,
        bot_sessions: &bots,
        exclude: &exclude,
        notes: &notes,
        from_ms: from,
        to_ms: now,
        days,
        home: &home,
        local: &local,
    })
}

/// Every file's extract, read on a few threads (the work is parsing).
fn extract_all(files: &[(PathBuf, InsightReader)]) -> Vec<Extract> {
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut out: Vec<(usize, Extract)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((path, read)) = files.get(i) else {
                            break;
                        };
                        mine.push((i, extract_file(path, *read)));
                    }
                    mine
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_default())
            .collect()
    });
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, e)| e).collect()
}

// ── Runs ─────────────────────────────────────────────────────────────

/// The skills folder clash would install a skill for `agent` into, when
/// that agent is installed.
fn skills_folder(cfg: &Config, agent: AgentKind) -> Option<PathBuf> {
    crate::infrastructure::skills::installed_folders(&crate::infrastructure::harness::homes(cfg))
        .into_iter()
        .find(|(k, _)| *k == agent)
        .map(|(_, folder)| folder)
}

/// `context.json`: the keepers, `agent`'s skills, the open workflow items
/// and every earlier outcome.
pub fn context(cfg: &Config, agent: AgentKind, state: &InsightsState) -> Context {
    use crate::infrastructure::keepers as store;
    let keepers_root = store::root();
    let keepers = store::list(&keepers_root)
        .into_iter()
        .map(|k| KeeperBrief {
            name: k.name.clone(),
            about: store::about(&keepers_root, &k),
            wakes: k
                .wakes
                .iter()
                .map(|w| crate::application::keeper::describe_wake(&w.on))
                .collect(),
        })
        .collect();
    let skills = skills_folder(cfg, agent)
        .map(|folder| {
            let home = crate::infrastructure::harness::of(agent).settings(cfg).home;
            crate::infrastructure::skill_catalog::agent_skills(agent, &folder, &home)
        })
        .unwrap_or_default()
        .into_iter()
        .map(|s| SkillBrief {
            name: s.name,
            description: s.description,
            source: s.source.to_string(),
        })
        .collect();
    let workflow_items = crate::infrastructure::fs::workflows::load_items(&cfg.workflows_dir())
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.meta.status.is_terminal())
        .map(|i| ItemBrief {
            title: i.meta.title,
            project: i.project,
            status: i.meta.status.as_str().to_string(),
        })
        .collect();
    Context {
        keepers,
        skills,
        workflow_items,
        outcomes: state.outcomes.clone(),
    }
}

/// Build a run: its folder with `digest.json` and `context.json`, recorded
/// as running in `state.json` under a fresh session id. Starts nothing.
pub fn start_run(cfg: &Config, agent: AgentKind, now: i64) -> std::io::Result<RunRecord> {
    let root = root();
    let digest = digest(cfg, cfg.insights.days, now);
    with_state(&root, |state| {
        let mut taken: Vec<String> = std::fs::read_dir(root.join("runs"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        taken.extend(state.runs.iter().map(|r| r.id.clone()));
        let id = ins::run_id(local(now), &taken);
        let dir = run_dir(&root, &id);
        std::fs::create_dir_all(&dir)?;
        // Compact: the digest's bound (`MAX_DIGEST_BYTES`) is measured so.
        let compact = serde_json::to_vec(&digest).map_err(std::io::Error::other)?;
        write_atomic(&dir.join(DIGEST), &compact)?;
        write_atomic(&dir.join(CONTEXT), &pretty(&context(cfg, agent, state))?)?;
        let run = RunRecord {
            id,
            started_at: now,
            session_id: uuid::Uuid::now_v7().to_string(),
            pid: std::process::id(),
            agent: agent.as_str().to_string(),
            status: RunStatus::Running,
            ..RunRecord::default()
        };
        state.push_run(run.clone());
        Ok(run)
    })?
}

fn pretty<T: serde::Serialize>(value: &T) -> std::io::Result<Vec<u8>> {
    serde_json::to_vec_pretty(value).map_err(std::io::Error::other)
}

/// The analyst's command line: a fresh session under the run's id, tools
/// that never ask and `insights.model` ([`Agents::with_insights`]), the kickoff as
/// its prompt. The caller starts it in `root`, not the run folder: one
/// folder to trust, and every run's files are inside it.
pub fn launch(cfg: &Config, root: &Path, run: &RunRecord) -> Launch {
    let agent = AgentKind::parse(&run.agent);
    let cwd = root.to_string_lossy();
    let agents = Agents::from_config(cfg);
    let mut launch = agents.with_insights(agent, agents.fresh(agent, &run.session_id, &cwd));
    launch.args = crate::application::harness::of(agent)
        .with_prompt(launch.args, &ins::kickoff_prompt(agent, &run.id));
    launch
}

/// Register the analyst's session (named for its run, started by
/// `insights`), so it is never a wild row and its conversation never feeds
/// a digest. The GUI's sidebar reads `started_by: insights` too.
pub fn register_session(root: &Path, run: &RunRecord) {
    registry::register_started(
        &run.session_id,
        &ins::session_name(&run.id),
        &root.to_string_lossy(),
        AgentKind::parse(&run.agent),
        ins::STARTED_BY,
    );
}

/// A run's `suggestions.json`: `None` while it does not exist.
pub fn read_suggestions(root: &Path, id: &str) -> Option<Result<Suggestions, String>> {
    let text = std::fs::read_to_string(run_dir(root, id).join(SUGGESTIONS)).ok()?;
    Some(ins::parse_suggestions(&text))
}

/// Settle the running runs: finished once `suggestions.json` parses, failed
/// once their session is gone (past the grace). `alive` answers for this
/// process's sessions; a run another process holds lives while it does.
/// Returns the state as written.
pub fn refresh_runs(
    root: &Path,
    alive: &dyn Fn(&str) -> bool,
    now: i64,
) -> std::io::Result<InsightsState> {
    let me = std::process::id();
    with_state(root, |state| {
        for run in state
            .runs
            .iter_mut()
            .filter(|r| r.status == RunStatus::Running)
        {
            let file = read_suggestions(root, &run.id);
            let parsed = matches!(file, Some(Ok(_)));
            let alive = if run.pid == 0 || run.pid == me {
                alive(&run.session_id)
            } else {
                process_alive(run.pid)
            };
            let status = ins::run_status(parsed, alive, run.started_at, now);
            // Overdue says why only for a session still going; a gone one
            // ended without the file.
            let overdue = alive && ins::run_overdue(run.started_at, now);
            settle(run, status, file.as_ref(), overdue, now);
        }
        state.clone()
    })
}

fn process_alive(pid: u32) -> bool {
    i32::try_from(pid)
        .is_ok_and(|p| nix::sys::signal::kill(nix::unistd::Pid::from_raw(p), None).is_ok())
}

/// Settle one run whose analyst has exited (the CLI waits for it).
pub fn finish_run(root: &Path, id: &str, now: i64) -> std::io::Result<Option<RunRecord>> {
    with_state(root, |state| {
        let run = state.runs.iter_mut().find(|r| r.id == id)?;
        let file = read_suggestions(root, id);
        let status = if matches!(file, Some(Ok(_))) {
            RunStatus::Finished
        } else {
            RunStatus::Failed
        };
        settle(run, status, file.as_ref(), false, now);
        Some(run.clone())
    })
}

/// Settle a running run you ended: failed, [`ins::ENDED_BY_YOU`] — or
/// finished, when its `suggestions.json` parses already. Returns the run as
/// settled (its session and holder, to stop it); `Err` when it is not
/// running.
pub fn end_run(root: &Path, id: &str, now: i64) -> Result<RunRecord, String> {
    if !ins::valid_run_id(id) {
        return Err(format!("not a run id: {id}"));
    }
    with_state(root, |state| {
        let run = state
            .runs
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or_else(|| format!("no run {id}"))?;
        if run.status != RunStatus::Running {
            return Err(format!("run {id} is not running"));
        }
        let file = read_suggestions(root, id);
        if matches!(file, Some(Ok(_))) {
            settle(run, RunStatus::Finished, file.as_ref(), false, now);
        } else {
            run.status = RunStatus::Failed;
            run.finished_at = now;
            run.note = ins::ENDED_BY_YOU.to_string();
        }
        Ok(run.clone())
    })
    .map_err(|e| e.to_string())?
}

/// Stop the session of a run another process holds: through that process's
/// daemon when it has one (the GUI, the TUI), else — a `clash insights run`
/// in some terminal — by signalling the analyst found by its session id.
pub async fn stop_elsewhere(run: &RunRecord) {
    use crate::infrastructure::daemon::client::DaemonClient;
    if run.pid != 0 && process_alive(run.pid) {
        let mut daemon = DaemonClient::new(DaemonClient::socket_path_of(run.pid));
        if daemon.connect().await.is_ok() {
            if let Err(e) = daemon.kill_session(&run.session_id).await {
                tracing::warn!("insights: run {} not stopped: {e}", run.id);
            }
            return;
        }
    }
    crate::infrastructure::session_ops::terminate_claude_process(&run.session_id).await;
}

/// Settle a run whose analyst never started, with why.
pub fn fail_run(root: &Path, id: &str, why: &str, now: i64) -> std::io::Result<()> {
    with_state(root, |state| {
        if let Some(run) = state.runs.iter_mut().find(|r| r.id == id) {
            run.status = RunStatus::Failed;
            run.finished_at = now;
            run.note = why.to_string();
        }
    })
}

fn settle(
    run: &mut RunRecord,
    status: RunStatus,
    file: Option<&Result<Suggestions, String>>,
    overdue: bool,
    now: i64,
) {
    if status == run.status {
        return;
    }
    run.status = status;
    run.finished_at = now;
    run.note = ins::settle_note(status, file, overdue);
}

/// The suggestions still waiting for you, newest run first.
pub fn open(root: &Path) -> Vec<OpenSuggestion> {
    let state = load_state(root);
    let runs: Vec<(String, Suggestions)> = state
        .runs
        .iter()
        .filter_map(|r| Some((r.id.clone(), read_suggestions(root, &r.id)?.ok()?)))
        .collect();
    let home = home_dir();
    let mut open = ins::open_suggestions(&runs, &state.outcomes);
    for o in &mut open {
        o.suggestion.expand_home(&home);
    }
    open
}

/// Record what became of suggestion `id` (`kind:key`); its title is taken
/// from the newest run that made it.
pub fn record_outcome(
    root: &Path,
    id: &str,
    outcome: OutcomeKind,
    reason: &str,
    now: i64,
) -> Result<Outcome, String> {
    let (kind, key) = id
        .split_once(':')
        .filter(|(k, key)| SuggestionKind::parse(k).is_some() && ins::valid_key(key))
        .ok_or_else(|| format!("not a suggestion id: {id} (expected kind:key)"))?;
    let title = open(root)
        .into_iter()
        .find(|o| o.identity == id)
        .map(|o| o.suggestion.title)
        .unwrap_or_default();
    let o = Outcome {
        id: id.to_string(),
        kind: kind.to_string(),
        key: key.to_string(),
        title,
        outcome,
        reason: reason.to_string(),
        at: now,
    };
    with_state(root, |state| state.record(o.clone())).map_err(|e| e.to_string())?;
    Ok(o)
}

// ── Acting on a suggestion ───────────────────────────────────────────

/// Install a suggested skill as `<agent's skills folder>/<name>/SKILL.md`.
/// Refused when a skill of that name exists anywhere the agent reads, or is
/// one of clash's.
pub fn install_skill(
    cfg: &Config,
    agent: AgentKind,
    name: &str,
    body: &str,
) -> Result<PathBuf, String> {
    if !ins::valid_skill_name(name) {
        return Err(format!("not a skill name: {name}"));
    }
    if crate::infrastructure::skills::SKILLS
        .iter()
        .any(|s| s.name == name)
    {
        return Err(format!("{name} is one of clash's own skills"));
    }
    let body = body.trim();
    if body.is_empty() || body.len() > ins::MAX_SKILL_BODY {
        return Err("the skill is empty or too long".to_string());
    }
    let managed =
        skills_folder(cfg, agent).ok_or_else(|| format!("{} is not installed", agent.as_str()))?;
    if crate::infrastructure::skill_catalog::skill_files(agent, &managed)
        .iter()
        .any(|(n, _)| n == name)
    {
        return Err(format!("a skill named {name} already exists"));
    }
    let runtime = crate::infrastructure::harness::of(agent);
    let folder = runtime
        .user_skills_folder(&runtime.settings(cfg).home)
        .unwrap_or(managed);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let dir = folder.join(name);
    std::fs::create_dir(&dir).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => format!("{} already exists", dir.display()),
        _ => e.to_string(),
    })?;
    let path = dir.join("SKILL.md");
    write_atomic(&path, format!("{body}\n").as_bytes()).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Where an instruction goes: `~/.claude/CLAUDE.md` (`user`) or
/// `<project>/CLAUDE.md`, the project an existing directory.
pub fn instruction_target(cfg: &Config, scope: &str, project: &str) -> Result<PathBuf, String> {
    match scope {
        "user" => Ok(cfg.claude_dir().join("CLAUDE.md")),
        "project" => {
            let project = crate::application::text::expand_tilde(project, &home_dir());
            let dir = Path::new(&project);
            if dir.is_absolute() && dir.is_dir() {
                Ok(dir.join("CLAUDE.md"))
            } else {
                Err(format!("not a project folder: {project}"))
            }
        }
        _ => Err(format!("unknown scope: {scope}")),
    }
}

/// Append an instruction to its CLAUDE.md, after a blank line. Append-only:
/// the file is never rewritten, and text already in it is not added twice.
pub fn add_instruction(
    cfg: &Config,
    scope: &str,
    project: &str,
    text: &str,
) -> Result<PathBuf, String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > ins::MAX_INSTRUCTION {
        return Err("the instruction is empty or too long".to_string());
    }
    let path = instruction_target(cfg, scope, project)?;
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    if existing.contains(text) {
        return Ok(path);
    }
    let sep = match existing.len() {
        0 => "",
        _ if existing.ends_with("\n\n") => "",
        _ if existing.ends_with('\n') => "\n",
        _ => "\n\n",
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    file.write_all(format!("{sep}{text}\n").as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(path)
}

/// The checkouts among `dirs` and the repositories directly inside
/// `workspace`: each folder's nearest ancestor holding a `.git`, a linked
/// worktree resolved to its main checkout, each once, `dirs` first.
pub fn checkout_roots(dirs: &[PathBuf], workspace: Option<&Path>) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = dirs.to_vec();
    if let Some(ws) = workspace {
        if let Ok(rd) = std::fs::read_dir(ws) {
            let mut kids: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            kids.sort();
            all.extend(kids);
        }
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in &all {
        let Some(top) = dir.ancestors().take(12).find(|d| d.join(".git").exists()) else {
            continue;
        };
        let git = top.join(".git");
        let root = if git.is_dir() {
            top.to_path_buf()
        } else {
            std::fs::read_to_string(&git)
                .ok()
                .and_then(|t| ins::worktree_main(&t))
                .unwrap_or_else(|| top.to_path_buf())
        };
        if !out.contains(&root) {
            out.push(root);
        }
    }
    out
}

/// The first of `roots` whose origin is clash's own repository.
pub async fn clash_checkout(roots: Vec<PathBuf>) -> Option<PathBuf> {
    for root in roots.into_iter().take(64) {
        if let Some(origin) = crate::infrastructure::git::review::origin_repo_slug(&root).await {
            if ins::is_clash_origin(&origin, crate::infrastructure::update::REPO) {
                return Some(root);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkout_roots_resolve_worktrees_and_subfolders_once() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("ws").join("clash");
        std::fs::create_dir_all(main.join(".git")).unwrap();
        std::fs::create_dir_all(main.join("gui")).unwrap();
        let wt = tmp.path().join("clash-worktrees").join("feat");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(
            wt.join(".git"),
            format!("gitdir: {}/.git/worktrees/feat\n", main.display()),
        )
        .unwrap();
        let other = tmp.path().join("ws").join("notes");
        std::fs::create_dir_all(&other).unwrap();
        let roots = checkout_roots(&[wt, main.join("gui")], Some(&tmp.path().join("ws")));
        assert_eq!(roots, vec![main]);
    }

    fn session(workflow: bool, keeper: Option<&str>) -> ClashSession {
        serde_json::from_value(serde_json::json!({
            "session_id": "k", "name": "n", "cwd": "/w", "claude_session_id": "c2",
            "previous_ids": ["c1"], "workflow": workflow, "keeper": keeper,
        }))
        .unwrap()
    }

    #[test]
    fn bot_sessions_are_workflow_and_keeper_conversations() {
        let mut reg = HashMap::new();
        reg.insert("wf".to_string(), session(true, None));
        reg.insert("plain".to_string(), {
            let mut s = session(false, None);
            s.claude_session_id = "p".into();
            s.previous_ids.clear();
            s
        });
        reg.insert("kp".to_string(), {
            let mut s = session(false, Some("ci"));
            s.claude_session_id = "k2".into();
            s.previous_ids.clear();
            s
        });
        let bots = bot_sessions(&reg);
        for id in ["wf", "c1", "c2", "kp", "k2"] {
            assert!(bots.contains(id), "{id}");
        }
        assert!(!bots.contains("plain") && !bots.contains("p"));
    }

    #[test]
    fn a_transcript_file_is_streamed_through_the_prefilter() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("p").join("abc")).unwrap();
        let path = dir.path().join("p").join("abc.jsonl");
        let user = serde_json::json!({
            "type": "user", "timestamp": "2026-12-01T10:00:00Z", "cwd": "/w/app",
            "origin": { "kind": "human" },
            "message": { "role": "user", "content": "run the tests" }
        });
        let noise = serde_json::json!({ "type": "progress", "data": "x".repeat(5000) });
        std::fs::write(&path, format!("{user}\n{noise}\nnot json\n{user}")).unwrap();
        let e = extract_file(&path, crate::application::insights::read_line);
        assert_eq!(e.session, "abc");
        assert_eq!(e.cwd, "/w/app");
        assert_eq!(e.prompts.len(), 2);
        assert_eq!(transcript_files(dir.path(), 0), vec![path.clone()]);
        assert!(transcript_files(dir.path(), i64::MAX).is_empty());
    }

    #[test]
    fn state_writes_only_on_change_and_survives_a_bad_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        with_state(root, |_| ()).unwrap();
        assert!(!root.join(STATE).exists());
        with_state(root, |s| s.last_run_at = 5).unwrap();
        assert_eq!(load_state(root).last_run_at, 5);
        std::fs::write(root.join(STATE), "{not json").unwrap();
        assert_eq!(load_state(root), InsightsState::default());
        assert!(root.join("state.json.bad").exists());
    }

    #[test]
    fn runs_settle_and_outcomes_close_suggestions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let run = |id: &str| RunRecord {
            id: id.into(),
            started_at: 0,
            session_id: format!("s-{id}"),
            status: RunStatus::Running,
            ..RunRecord::default()
        };
        with_state(root, |s| {
            s.push_run(run("20261201-0900"));
            s.push_run(run("20261202-0900"));
        })
        .unwrap();
        let file = serde_json::json!({ "version": 1, "summary": "s", "suggestions": [
            { "key": "lint", "kind": "instruction", "title": "Lint first",
              "instruction": { "text": "Run the linter before pushing.", "scope": "user" } }
        ]});
        std::fs::create_dir_all(run_dir(root, "20261202-0900")).unwrap();
        std::fs::write(
            run_dir(root, "20261202-0900").join(SUGGESTIONS),
            file.to_string(),
        )
        .unwrap();
        let st = refresh_runs(root, &|sid| sid == "s-20261201-0900", 60_000).unwrap();
        assert_eq!(st.runs[0].status, RunStatus::Finished);
        assert_eq!(st.runs[1].status, RunStatus::Running);
        let st = refresh_runs(root, &|_| false, 60_000).unwrap();
        assert_eq!(st.runs[1].status, RunStatus::Failed);
        assert!(st.runs[1].note.contains("without"));

        assert_eq!(open(root).len(), 1);
        assert!(record_outcome(root, "nope", OutcomeKind::Done, "", 1).is_err());
        let o = record_outcome(
            root,
            "instruction:lint",
            OutcomeKind::Dismissed,
            " later ",
            1,
        )
        .unwrap();
        assert_eq!(o.title, "Lint first");
        assert_eq!(load_state(root).outcomes[0].reason, "later");
        assert!(open(root).is_empty());

        // A run another, still-running process holds is left to it.
        let held = RunRecord {
            pid: std::os::unix::process::parent_id(),
            ..run("20261204-0900")
        };
        with_state(root, |s| s.push_run(held)).unwrap();
        let st = refresh_runs(root, &|_| false, 60_000).unwrap();
        assert_eq!(st.runs[0].status, RunStatus::Running);

        with_state(root, |s| s.push_run(run("20261203-0900"))).unwrap();
        fail_run(root, "20261203-0900", "could not start claude", 2).unwrap();
        let st = load_state(root);
        assert_eq!(
            (st.runs[0].status, st.runs[0].note.as_str()),
            (RunStatus::Failed, "could not start claude")
        );
    }

    #[test]
    fn a_run_past_its_age_or_ended_by_you_is_failed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let run = |id: &str| RunRecord {
            id: id.into(),
            session_id: format!("s-{id}"),
            ..RunRecord::default()
        };
        with_state(root, |s| {
            s.push_run(run("20261201-0900"));
            s.push_run(run("20261202-0900"));
            s.push_run(run("20261203-0900"));
        })
        .unwrap();
        let late = ins::RUN_MAX_MINUTES * 60_000;
        let st = refresh_runs(root, &|_| true, late).unwrap();
        assert!(st.runs.iter().all(|r| r.status == RunStatus::Failed));
        assert_eq!(st.runs[0].note, "took longer than 30 minutes");

        with_state(root, |s| {
            s.runs.clear();
            s.push_run(run("20261201-0900"));
            s.push_run(run("20261202-0900"));
        })
        .unwrap();
        std::fs::create_dir_all(run_dir(root, "20261202-0900")).unwrap();
        std::fs::write(
            run_dir(root, "20261202-0900").join(SUGGESTIONS),
            r#"{"version":1,"suggestions":[]}"#,
        )
        .unwrap();
        let ended = end_run(root, "20261201-0900", 5).unwrap();
        assert_eq!(
            (ended.status, ended.note.as_str(), ended.session_id.as_str()),
            (RunStatus::Failed, ins::ENDED_BY_YOU, "s-20261201-0900")
        );
        assert!(end_run(root, "20261201-0900", 6).is_err(), "not running");
        assert!(end_run(root, "20261209-0900", 6).is_err(), "no such run");
        assert!(end_run(root, "../x", 6).is_err());
        let wrote = end_run(root, "20261202-0900", 7).unwrap();
        assert_eq!(wrote.status, RunStatus::Finished, "its file was written");
        assert_eq!(load_state(root).runs[1].finished_at, 5);
    }

    fn cfg_in(dir: &Path) -> Config {
        let mut cfg = Config::default();
        cfg.paths.claude_dir = Some(dir.join("claude"));
        cfg.paths.omp_dir = Some(dir.join("no-omp"));
        cfg.paths.hermes_dir = Some(dir.join("no-hermes"));
        cfg
    }

    #[test]
    fn a_skill_installs_once_and_never_over_an_existing_one() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = cfg_in(dir.path());
        let body = "---\nname: lint-all\ndescription: d\n---\nRun it.";
        let path = install_skill(&cfg, AgentKind::Claude, "lint-all", body).unwrap();
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .ends_with("Run it.\n"));
        assert!(install_skill(&cfg, AgentKind::Claude, "lint-all", body).is_err());
        assert!(install_skill(&cfg, AgentKind::Claude, "../x", body).is_err());
        assert!(install_skill(&cfg, AgentKind::Claude, "clash-workflow", body).is_err());
        assert!(install_skill(&cfg, AgentKind::Omp, "other", body).is_err());
    }

    #[test]
    fn an_instruction_is_appended_once_and_nothing_is_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = cfg_in(dir.path());
        std::fs::create_dir_all(dir.path().join("claude")).unwrap();
        let md = dir.path().join("claude").join("CLAUDE.md");
        std::fs::write(&md, "# Mine\nkeep this").unwrap();
        add_instruction(&cfg, "user", "", "Never add comments.").unwrap();
        add_instruction(&cfg, "user", "", "Never add comments.").unwrap();
        assert_eq!(
            std::fs::read_to_string(&md).unwrap(),
            "# Mine\nkeep this\n\nNever add comments.\n"
        );
        let proj = dir.path().join("proj");
        assert!(add_instruction(&cfg, "project", "relative", "x").is_err());
        assert!(add_instruction(&cfg, "project", &proj.to_string_lossy(), "x").is_err());
        std::fs::create_dir_all(&proj).unwrap();
        let p = add_instruction(&cfg, "project", &proj.to_string_lossy(), "Use pnpm.").unwrap();
        assert_eq!(std::fs::read_to_string(p).unwrap(), "Use pnpm.\n");
        assert!(add_instruction(&cfg, "team", "", "x").is_err());
        assert!(add_instruction(&cfg, "user", "", "  ").is_err());
    }

    #[test]
    fn change_requests_in_the_window_become_notes() {
        let dir = tempfile::tempdir().unwrap();
        let item = dir.path().join("proj").join("auth");
        std::fs::create_dir_all(&item).unwrap();
        std::fs::write(
            item.join("meta.json"),
            r#"{"title":"Auth","status":"diff-review","repoPath":"/w/app"}"#,
        )
        .unwrap();
        std::fs::write(
            item.join("review.md"),
            "## Iteration 1 — 2026-12-01 10:00\n\nSplit the module.\n\n\
             ### Decisions\n\n- **D1** Which cache? → LRU\n\n\
             ## Iteration 2 — 2020-01-01 10:00\n\nOld.\n\n\
             ## Iteration 3 — 2026-12-02 10:00\n\nApply agent review round 1 to the code.\n",
        )
        .unwrap();
        let notes = change_requests(dir.path(), ms_local("2026-11-30 00:00"), i64::MAX);
        assert_eq!(notes.len(), 1, "clash's apply note is left out");
        assert_eq!(notes[0].item, "Auth");
        assert_eq!(notes[0].project, "/w/app");
        assert_eq!(notes[0].text, "Split the module.");
    }

    fn ms_local(s: &str) -> i64 {
        use chrono::TimeZone;
        let t = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
        chrono::Local
            .from_local_datetime(&t)
            .earliest()
            .unwrap()
            .timestamp_millis()
    }
}
