//! Running clash teams on disk and in the daemon (`docs/teams.md` → *How a
//! team runs*): `<clash data>/team-runs/<lead id>/run.json`, edited under a
//! lock by the `clash team …` commands members run and by the driver, which
//! starts members and delivers what is due through each one's prompt. The
//! rules are `application::team_run`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::application::prompt_queue;
use crate::application::team_run::{self as rules, TeamRun};
use crate::application::teams::TeamPreset;
use crate::domain::entities::{Session, SessionSource, SessionStatus};
use crate::infrastructure::agent::{self, Agents, Launch};
use crate::infrastructure::clock::now_ms;
use crate::infrastructure::config::Config;
use crate::infrastructure::fs::atomic::write_atomic;
use crate::infrastructure::hooks;
use crate::infrastructure::hooks::registry;
use crate::infrastructure::keeper_driver::KeeperHost;

const RUN: &str = "run.json";
/// A member restarted this recently is not restarted again.
const WAKE_GRACE_MS: i64 = 30_000;

pub fn root() -> PathBuf {
    Config::clash_data_dir().join("team-runs")
}

fn dir(root: &Path, id: &str) -> PathBuf {
    root.join(id)
}

/// A run id is a session id: one path component, nothing else.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn load(root: &Path, id: &str) -> Option<TeamRun> {
    if !valid_id(id) {
        return None;
    }
    let text = std::fs::read_to_string(dir(root, id).join(RUN)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Every run, oldest first.
pub fn list(root: &Path) -> Vec<TeamRun> {
    let mut out: Vec<TeamRun> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| load(root, &e.file_name().to_string_lossy()))
        .collect();
    out.sort_by_key(|r| r.created_at);
    out
}

fn save(root: &Path, run: &TeamRun) -> std::io::Result<()> {
    let d = dir(root, &run.id);
    std::fs::create_dir_all(&d)?;
    let body = serde_json::to_vec_pretty(run).map_err(std::io::Error::other)?;
    write_atomic(&d.join(RUN), &body)
}

fn locked<T>(root: &Path, id: &str, f: impl FnOnce() -> T) -> T {
    let path = dir(root, id).join("run.lock");
    let file = std::fs::create_dir_all(dir(root, id)).and_then(|()| {
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
    });
    let lock = file.ok().and_then(|f| {
        nix::fcntl::Flock::lock(f, nix::fcntl::FlockArg::LockExclusive)
            .map_err(|(_, e)| tracing::warn!("team run {id}: no lock ({e}); writing anyway"))
            .ok()
    });
    let out = f();
    drop(lock);
    out
}

/// Edit run `id`; saved only when `f` changed it. `None` when there is no
/// such run.
pub fn update<T>(
    root: &Path,
    id: &str,
    f: impl FnOnce(&mut TeamRun) -> T,
) -> std::io::Result<Option<T>> {
    if !valid_id(id) {
        return Ok(None);
    }
    locked(root, id, || {
        let Some(mut run) = load(root, id) else {
            return Ok(None);
        };
        let before = run.clone();
        let out = f(&mut run);
        if run != before {
            save(root, &run)?;
        }
        Ok(Some(out))
    })
}

pub fn create(root: &Path, run: &TeamRun) -> Result<(), String> {
    if !valid_id(&run.id) {
        return Err(format!("{} is not a session id", run.id));
    }
    locked(root, &run.id, || save(root, run)).map_err(|e| e.to_string())
}

/// The run session `sid` belongs to, and its member name there.
pub fn find_by_session(root: &Path, sid: &str) -> Option<(TeamRun, String)> {
    if sid.is_empty() {
        return None;
    }
    if let Some(run) = load(root, sid) {
        let name = run.member_by_session(sid)?.name.clone();
        return Some((run, name));
    }
    list(root).into_iter().find_map(|run| {
        let name = run.member_by_session(sid)?.name.clone();
        Some((run, name))
    })
}

/// A member's launch flags, re-applied when its session is relaunched: a
/// resume keeps none of them.
pub fn relaunch_args(sid: &str) -> Option<Vec<String>> {
    let (run, name) = find_by_session(&root(), sid)?;
    Some(run.member(&name)?.args())
}

// ── Starting ─────────────────────────────────────────────────────────

/// Check that every agent the preset names is installed.
pub fn check_agents(agents: &Agents, p: &TeamPreset) -> Result<(), String> {
    let lead = crate::application::teams::lead_kind(p);
    let mut kinds = vec![("the lead".to_string(), lead)];
    kinds.extend(p.roles.iter().map(|r| {
        (
            format!("the {} role", r.name),
            crate::application::teams::role_kind(p, r),
        )
    }));
    for (who, kind) in kinds {
        let bin = agents.bin(kind);
        if !agent::bin_available(&bin) {
            return Err(format!(
                "{who} runs on {}, which was not found ({bin}) — set its binary in Settings",
                crate::application::harness::of(kind).label()
            ));
        }
    }
    Ok(())
}

/// How a run is started, beyond its preset.
#[derive(Default)]
pub struct Begin<'a> {
    /// The lead's model in place of the preset's (a workflow round's).
    pub lead_model: Option<&'a str>,
    /// The keeper that started it: every member gets its capped autonomy.
    pub keeper: Option<&'a crate::domain::keeper::Keeper>,
}

/// Record a run of `p` led by session `lead` in `cwd`; the lead's own launch
/// is the caller's.
pub fn begin(p: &TeamPreset, lead: &str, cwd: &str, how: Begin) -> Result<TeamRun, String> {
    let mut run = rules::new_run(p, lead, cwd, now_ms());
    if let Some(m) = how.lead_model {
        rules::set_lead_model(&mut run, m);
    }
    if let Some(k) = how.keeper {
        for m in &mut run.members {
            m.flags = crate::application::keeper_bus::team_start_flags(m.kind(), k);
        }
    }
    create(&root(), &run)?;
    Ok(run)
}

/// Forget the run led by `lead`, for a start whose lead never ran.
pub fn discard(lead: &str) {
    let _ = std::fs::remove_dir_all(dir(&root(), lead));
}

/// The lead's command line: a fresh session on the lead's agent with its
/// model, and `first` as its first input.
pub fn lead_launch(agents: &Agents, sid: &str, run: &TeamRun, first: &str) -> Launch {
    let lead = &run.members[0];
    let kind = lead.kind();
    let mut launch = agents.fresh(kind, sid, &run.cwd);
    launch.args.extend(lead.args());
    launch.args = crate::application::harness::of(kind).with_prompt(launch.args, first);
    launch
}

// ── The driver ───────────────────────────────────────────────────────

/// Per-process bookkeeping. A run is driven by the clash whose daemon holds
/// its lead: that is where its members start, and no other clash can type
/// into them.
#[derive(Default)]
pub struct TeamDriver {
    /// Runs whose lead this clash saw running.
    driving: HashSet<String>,
    /// Member sessions seen at work since their last turn ended.
    working: HashSet<String>,
    /// Member session → when this clash last started it.
    woken_at: HashMap<String, i64>,
    /// `<run>/<member>` → when its first start last failed; retried after
    /// `WAKE_GRACE_MS`, not on every refresh.
    failed_at: HashMap<String, i64>,
    last_prune: i64,
}

const PRUNE_EVERY_MS: i64 = 3_600_000;

/// Remove the runs [`rules::expired`] says can go.
pub fn prune(root: &Path, now: i64) -> usize {
    let mut gone = 0;
    for run in list(root).into_iter().filter(|r| rules::expired(r, now)) {
        if std::fs::remove_dir_all(dir(root, &run.id)).is_ok() {
            gone += 1;
        }
    }
    gone
}

fn row<'a>(sessions: &'a [Session], sid: &str) -> Option<&'a Session> {
    (!sid.is_empty())
        .then(|| sessions.iter().find(|s| s.id == sid))
        .flatten()
}

fn ours(s: &Session) -> bool {
    s.is_running && matches!(s.source, SessionSource::Daemon)
}

impl TeamDriver {
    /// Run after each session refresh, once the follow-up queue and the
    /// keepers made their deliveries (`delivered_now`). Whether anything
    /// changed.
    pub async fn tick<H: KeeperHost>(
        &mut self,
        host: &mut H,
        cfg: &Config,
        sessions: &[Session],
        prev_status: &HashMap<String, SessionStatus>,
        delivered_now: &HashSet<String>,
    ) -> bool {
        if !cfg.teams.enabled {
            return false;
        }
        let root = root();
        let now = now_ms();
        if now - self.last_prune >= PRUNE_EVERY_MS {
            self.last_prune = now;
            prune(&root, now);
        }
        let runs = list(&root);
        let mut dirty = false;
        for run in runs {
            let lead = row(sessions, &run.id);
            if !lead.is_some_and(ours) {
                if self.driving.remove(&run.id) {
                    dirty |= self.stop_members(host, &root, &run, sessions).await;
                }
                continue;
            }
            self.driving.insert(run.id.clone());
            if run.stopped {
                let _ = update(&root, &run.id, |r| r.stopped = false);
            }
            dirty |= self.notice_idle(&root, &run, sessions, prev_status, now);
            let Some(run) = load(&root, &run.id) else {
                continue;
            };
            for (name, msgs) in rules::due(&run) {
                let Some(member) = run.member(&name) else {
                    continue;
                };
                let ids: Vec<u64> = msgs.iter().map(|m| m.id).collect();
                if member.session_id.is_empty() {
                    let key = format!("{}/{name}", run.id);
                    if self
                        .failed_at
                        .get(&key)
                        .is_some_and(|t| now - t < WAKE_GRACE_MS)
                    {
                        continue;
                    }
                    let sid = uuid::Uuid::now_v7().to_string();
                    let text = rules::first_prompt(&run, member, &msgs);
                    match start_member(host, &run, member, &sid, &text).await {
                        Ok(()) => {
                            let _ = update(&root, &run.id, |r| {
                                if let Some(m) = r.member_mut(&name) {
                                    m.session_id = sid.clone();
                                    m.started_at = now;
                                }
                                rules::mark_delivered(r, &ids);
                            });
                            self.woken_at.insert(sid, now);
                            self.failed_at.remove(&key);
                        }
                        Err(e) => {
                            tracing::warn!("team {}: {name} not started: {e}", run.preset);
                            self.failed_at.insert(key, now);
                        }
                    }
                    dirty = true;
                    continue;
                }
                let sid = member.session_id.clone();
                match row(sessions, &sid) {
                    Some(r) if ours(r) => {
                        let busy = delivered_now.contains(&sid) || host.queued(&sid) > 0;
                        if busy || !prompt_queue::is_ready(prev_status.get(&sid).copied(), r) {
                            continue;
                        }
                        let text = rules::delivery_text(&run, &msgs);
                        match host
                            .deliver_call(&sid, &prompt_queue::pty_paste(&text))
                            .await
                        {
                            Ok(true) => {
                                host.note_input(&sid, now);
                                let _ = update(&root, &run.id, |r| rules::mark_delivered(r, &ids));
                                dirty = true;
                            }
                            Ok(false) => {}
                            Err(e) => {
                                tracing::warn!("team {}: {name} not reached: {e}", run.preset)
                            }
                        }
                    }
                    // Running in another clash: it waits.
                    Some(r) if r.is_running => {}
                    _ => {
                        let recent = self
                            .woken_at
                            .get(&sid)
                            .is_some_and(|t| now - t < WAKE_GRACE_MS);
                        if !recent {
                            self.woken_at.insert(sid.clone(), now);
                            let reg = registry::load();
                            let launch = host.relaunch(&reg, &sid, &run.cwd);
                            let label = member_name(&run, &name);
                            hooks::write_session_status(&sid, "starting");
                            if let Err(e) = host.start(&sid, launch, &run.cwd, &label).await {
                                tracing::warn!("team {}: {name} not resumed: {e}", run.preset);
                            }
                            dirty = true;
                        }
                    }
                }
            }
        }
        dirty
    }

    /// The lead stopped: stash the members this clash runs with it.
    async fn stop_members<H: KeeperHost>(
        &mut self,
        host: &mut H,
        root: &Path,
        run: &TeamRun,
        sessions: &[Session],
    ) -> bool {
        for m in run.members.iter().filter(|m| !m.is_lead()) {
            if row(sessions, &m.session_id).is_some_and(ours) {
                host.kill(&m.session_id).await;
            }
        }
        let _ = update(root, &run.id, |r| r.stopped = true);
        true
    }

    /// Tell the lead about members that ended a turn with a task open.
    fn notice_idle(
        &mut self,
        root: &Path,
        run: &TeamRun,
        sessions: &[Session],
        prev_status: &HashMap<String, SessionStatus>,
        now: i64,
    ) -> bool {
        let mut dirty = false;
        for m in run.members.iter().filter(|m| !m.is_lead()) {
            let Some(r) = row(sessions, &m.session_id) else {
                continue;
            };
            if matches!(
                r.status,
                SessionStatus::Running | SessionStatus::Thinking | SessionStatus::Starting
            ) {
                self.working.insert(m.session_id.clone());
            } else if prompt_queue::is_ready(prev_status.get(&m.session_id).copied(), r)
                && self.working.remove(&m.session_id)
            {
                let name = m.name.clone();
                dirty |= update(root, &run.id, |r| rules::idle_notice(r, &name, now))
                    .ok()
                    .flatten()
                    .unwrap_or(false);
            }
        }
        dirty
    }
}

/// A member's session name.
pub fn member_name(run: &TeamRun, member: &str) -> String {
    format!("{} · {member}", run.name)
}

async fn start_member<H: KeeperHost>(
    host: &mut H,
    run: &TeamRun,
    member: &rules::Member,
    sid: &str,
    first: &str,
) -> Result<(), String> {
    let agents = host.agents();
    let kind = member.kind();
    let bin = agents.bin(kind);
    if !agent::bin_available(&bin) {
        return Err(format!("{} not found ({bin})", kind.as_str()));
    }
    let name = member_name(run, &member.name);
    registry::register_started(sid, &name, &run.cwd, kind, &format!("team:{}", run.id));
    hooks::save_session_name(sid, &name, Some(&run.cwd));
    hooks::write_session_status(sid, "starting");
    let mut launch = agents.fresh(kind, sid, &run.cwd);
    launch.args.extend(member.args());
    launch.args = crate::application::harness::of(kind).with_prompt(launch.args, first);
    crate::infrastructure::keeper_driver::start_or_withdraw(host, sid, launch, &run.cwd, &name)
        .await
}

// ── The gate ─────────────────────────────────────────────────────────

/// Run task `id`'s gate in the run's folder: the failure, when it fails.
pub fn run_gate(run: &TeamRun, id: u32, by: &str) -> Result<(), String> {
    let Some(cmd) = rules::gate_for(run, id, by) else {
        return Ok(());
    };
    let subject = run.task(id).map(|t| t.subject.clone()).unwrap_or_default();
    let cwd = if Path::new(&run.cwd).is_dir() {
        run.cwd.clone()
    } else {
        ".".into()
    };
    let mut command = std::process::Command::new("sh");
    command
        .args(["-c", cmd])
        .current_dir(&cwd)
        .stdin(std::process::Stdio::null());
    let timeout = std::time::Duration::from_secs(crate::application::teams::GATE_TIMEOUT_SECS);
    match crate::infrastructure::connections::run_bounded(command, timeout) {
        Ok(ran) if ran.success => Ok(()),
        Ok(ran) => Err(crate::application::teams::gate_failure(
            &subject,
            cmd,
            Some(1),
            &format!("{}{}", ran.stdout, ran.stderr),
        )),
        Err(e) => Err(crate::application::teams::gate_failure(
            &subject, cmd, None, &e,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::teams::{Role, LEAD_NAME};

    fn preset() -> TeamPreset {
        TeamPreset {
            id: "crew".into(),
            name: "Crew".into(),
            roles: vec![Role {
                name: "dev".into(),
                description: "writes code".into(),
                agent: "omp".into(),
                ..Role::default()
            }],
            ..TeamPreset::default()
        }
    }

    #[test]
    fn a_run_is_found_by_any_of_its_sessions_and_edited_under_its_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut run = rules::new_run(&preset(), "lead-1", "/repo", 1);
        run.member_mut("dev").unwrap().session_id = "dev-1".into();
        create(root, &run).unwrap();
        assert_eq!(find_by_session(root, "lead-1").unwrap().1, LEAD_NAME);
        assert_eq!(find_by_session(root, "dev-1").unwrap().1, "dev");
        assert!(find_by_session(root, "other").is_none());
        let id = update(root, "lead-1", |r| {
            rules::add_task(r, LEAD_NAME, "build", "", "dev", &[], 2)
        })
        .unwrap()
        .unwrap()
        .unwrap();
        assert_eq!(
            load(root, "lead-1").unwrap().task(id).unwrap().subject,
            "build"
        );
        assert!(update(root, "../x", |_| ()).unwrap().is_none());
        assert!(load(root, "nope").is_none());
        assert_eq!(list(root).len(), 1);
        assert_eq!(prune(root, 2), 0);
        update(root, "lead-1", |r| r.stopped = true).unwrap();
        assert_eq!(prune(root, 3 + rules::KEEP_STOPPED_MS), 1);
        assert!(list(root).is_empty());
    }

    #[test]
    fn a_gate_that_fails_keeps_the_task_open_with_its_output() {
        let tmp = tempfile::tempdir().unwrap();
        let mut p = preset();
        p.gate.insert("dev".into(), "echo broken; exit 3".into());
        let mut run = rules::new_run(&p, "lead-1", &tmp.path().to_string_lossy(), 1);
        let id = rules::add_task(&mut run, LEAD_NAME, "build", "", "dev", &[], 1).unwrap();
        let err = run_gate(&run, id, "dev").unwrap_err();
        assert!(
            err.contains("Task \"build\" stays open") && err.contains("broken"),
            "{err}"
        );
        run.gate.insert("dev".into(), "true".into());
        assert!(run_gate(&run, id, "dev").is_ok());
        assert!(run_gate(&run, id, LEAD_NAME).is_ok());
    }
}
