//! The keeper engine end to end: `KeeperDriver::tick` over a fake host, the
//! way both frontends drive it after each session refresh. `tick` reads
//! `<clash data>/keepers` under `$HOME`, so this binary moves `HOME` to a temp
//! dir (and puts a fake `gh` first on `PATH`) before anything reads them, and
//! runs its scenarios one at a time. Contract: `docs/keepers.md`.
#![cfg(unix)]

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use clash::application::keeper::{self as rules, Pause};
use clash::application::keeper_report as report;
use clash::domain::entities::{AgentKind, Session, SessionSource, SessionStatus};
use clash::domain::keeper::{Call, CallState, Keeper, SignalKind, Wake, WakeOn};
use clash::infrastructure::activity::TranscriptDirs;
use clash::infrastructure::agent::{Agents, Launch};
use clash::infrastructure::clock::now_ms;
use clash::infrastructure::config::Config;
use clash::infrastructure::fs::backend::encode_project_dir;
use clash::infrastructure::hooks::registry::{self, ClashSession};
use clash::infrastructure::keeper_driver::{
    self as driver, Cleared, KeeperDriver, KeeperHost, Notify,
};
use clash::infrastructure::keepers as store;

const MIN: i64 = 60_000;

/// `gh api <path>`: the viewer, or a repository's issue comments from
/// `$HOME/gh/<repo>.json`; every other page is empty.
const FAKE_GH: &str = r#"#!/bin/sh
case "$2" in
  user) echo '{"login":"me"}' ;;
  repos/o/*/issues/comments*)
    r=${2#repos/o/}; r=${r%%/*}
    cat "$HOME/gh/$r.json" 2>/dev/null || echo '[]' ;;
  *) echo '[]' ;;
esac
"#;

struct Env {
    home: PathBuf,
    claude_bin: PathBuf,
}

/// The process environment every scenario shares, set up once before any
/// path under `HOME` is read.
fn env() -> &'static Env {
    static ENV: OnceLock<Env> = OnceLock::new();
    ENV.get_or_init(|| {
        let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("keeper-engine-home");
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        std::env::set_var("HOME", &home);
        let bin = home.join("fake-bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("gh"), FAKE_GH).unwrap();
        std::fs::set_permissions(bin.join("gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut dirs = vec![bin];
        dirs.extend(std::env::split_paths(&path));
        std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());
        // The host's `start` is fake: the agent binary only has to exist.
        let claude_bin = home.join("agent-bin").join("claude");
        std::fs::create_dir_all(claude_bin.parent().unwrap()).unwrap();
        std::fs::write(&claude_bin, "").unwrap();
        assert!(
            store::root().starts_with(&home),
            "keepers must never be read from the real home"
        );
        Env { home, claude_bin }
    })
}

/// Run one scenario alone, on a clean state: `tick` lists every keeper under
/// the shared root, so two at once would drive each other's.
fn scenario<F: Future<Output = ()>>(body: impl FnOnce(&'static Env) -> F) {
    static SERIAL: Mutex<()> = Mutex::new(());
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = env();
    for d in [".claude", ".clash", "work", "base", "gh"] {
        let _ = std::fs::remove_dir_all(env.home.join(d));
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(body(env));
}

/// A frontend as the engine sees it: what it was asked to do, and the
/// follow-ups, input record and terminals the test sets.
struct Host {
    base: PathBuf,
    agents: Agents,
    delivered: Vec<(String, String)>,
    started: Vec<(String, Vec<String>)>,
    killed: Vec<String>,
    follow_ups: HashMap<String, usize>,
    /// A follow-up queued between the engine's check and its write.
    late_follow_up: bool,
    inputs: HashMap<String, i64>,
    attached: HashSet<String>,
    /// Every start errors, as a daemon reply that timed out does.
    fail_start: bool,
}

impl KeeperHost for Host {
    async fn deliver_call(&mut self, sid: &str, bytes: &[u8]) -> Result<bool, String> {
        if self.late_follow_up {
            return Ok(false);
        }
        let text = String::from_utf8_lossy(bytes);
        let text = text
            .strip_prefix("\x1b[200~")
            .and_then(|t| t.strip_suffix("\x1b[201~\r"))
            .expect("a call is one bracketed paste and one CR");
        self.delivered.push((sid.to_string(), text.to_string()));
        Ok(true)
    }
    fn inputs(&self) -> HashMap<String, i64> {
        self.inputs.clone()
    }
    fn note_input(&mut self, sid: &str, at: i64) {
        self.inputs.insert(sid.to_string(), at);
    }
    async fn start(
        &mut self,
        sid: &str,
        launch: Launch,
        _cwd: &str,
        _name: &str,
    ) -> Result<(), String> {
        self.started.push((sid.to_string(), launch.args));
        if self.fail_start {
            return Err("no reply in 10 s".into());
        }
        Ok(())
    }
    async fn kill(&mut self, sid: &str) {
        self.killed.push(sid.to_string());
    }
    async fn attached(&self, sid: &str) -> bool {
        self.attached.contains(sid)
    }
    fn queued(&self, sid: &str) -> usize {
        self.follow_ups.get(sid).copied().unwrap_or(0)
    }
    fn queue_prompt(&mut self, _sid: &str, _text: &str) -> Result<(), String> {
        unreachable!("no scenario replies into a session")
    }
    fn agents(&self) -> Agents {
        self.agents.clone()
    }
    fn relaunch(&self, _reg: &HashMap<String, ClashSession>, sid: &str, _cwd: &str) -> Launch {
        Launch {
            bin: "claude".into(),
            args: vec!["--resume".into(), sid.into()],
            ..Default::default()
        }
    }
    fn base_dir(&self) -> PathBuf {
        self.base.clone()
    }
    fn propose(&self, _k: &Keeper, _p: &rules::Proposal) -> Option<Result<String, String>> {
        None
    }
}

struct World {
    cfg: Config,
    host: Host,
    engine: KeeperDriver,
    notify: Notify,
}

impl World {
    fn new(env: &Env, notify: Notify) -> Self {
        let mut cfg = Config::default();
        cfg.keepers.enabled = true;
        cfg.keepers.stash_when_done = true;
        cfg.keepers.sleep_after = 20;
        cfg.general.claude_bin = env.claude_bin.to_string_lossy().into_owned();
        let base = env.home.join("base");
        std::fs::create_dir_all(&base).unwrap();
        let host = Host {
            base,
            agents: Agents::from_config(&cfg),
            delivered: Vec::new(),
            started: Vec::new(),
            killed: Vec::new(),
            follow_ups: HashMap::new(),
            late_follow_up: false,
            inputs: HashMap::new(),
            attached: HashSet::new(),
            fail_start: false,
        };
        Self {
            cfg,
            host,
            engine: KeeperDriver::new(notify.clone()),
            notify,
        }
    }

    /// A refresh past the engine's own pacing (schedules every 15 s, a wake's
    /// 30 s grace): a new driver, as after a restart.
    fn later(&mut self) {
        self.engine = KeeperDriver::new(self.notify.clone());
    }

    /// One refresh: `rows` now, each of them `before` at the last one.
    async fn tick(&mut self, rows: &[Session], before: SessionStatus) -> bool {
        self.tick_after(rows, before, &[]).await
    }

    /// A refresh in which the prompt queue just delivered into `delivered_now`.
    async fn tick_after(
        &mut self,
        rows: &[Session],
        before: SessionStatus,
        delivered_now: &[&str],
    ) -> bool {
        let prev = rows.iter().map(|s| (s.id.clone(), before)).collect();
        let now = delivered_now.iter().map(|s| s.to_string()).collect();
        self.engine
            .tick(&mut self.host, &self.cfg, rows, &prev, &now)
            .await
    }

    fn delivered(&self) -> Vec<&str> {
        self.host
            .delivered
            .iter()
            .map(|(_, t)| t.as_str())
            .collect()
    }
}

fn quiet() -> Notify {
    Arc::new(|| {})
}

fn root() -> PathBuf {
    store::root()
}

fn keeper(env: &Env, id: &str, wakes: Vec<Wake>) -> Keeper {
    let cwd = env.home.join("work").join(id);
    std::fs::create_dir_all(&cwd).unwrap();
    let k = rules::normalize(Keeper {
        id: id.into(),
        name: id.to_uppercase(),
        cwd: cwd.to_string_lossy().into_owned(),
        wakes,
        ..Default::default()
    })
    .unwrap();
    store::save(&root(), &k).unwrap();
    k
}

fn every(minutes: u32, prompt: &str) -> Wake {
    Wake {
        on: WakeOn::Every { minutes },
        prompt: prompt.into(),
        ..Default::default()
    }
}

/// Make `wake` of keeper `id` last fire `minutes` ago.
fn fired_ago(id: &str, wake: &str, minutes: i64) {
    let mut st = store::load_state(&root(), id);
    st.last_fired.insert(wake.into(), now_ms() - minutes * MIN);
    store::save_state(&root(), id, &st).unwrap();
}

/// Keeper `k`'s session, running in this clash's daemon.
fn row(sid: &str, k: &Keeper, status: SessionStatus) -> Session {
    Session {
        id: sid.into(),
        name: Some(k.name.clone()),
        agent: AgentKind::Claude,
        project_path: k.cwd.clone(),
        cwd: Some(k.cwd.clone()),
        is_running: true,
        source: SessionSource::Daemon,
        keeper: Some(k.id.clone()),
        status,
        ..Default::default()
    }
}

fn calls(id: &str) -> Vec<Call> {
    store::load_calls(&root(), id)
}

fn states(id: &str) -> Vec<CallState> {
    calls(id).iter().map(|c| c.state).collect()
}

/// Session `sid`'s Claude Code transcript: `prompt` (when given) and a turn
/// that ended, last written `ago`.
fn transcript(k: &Keeper, sid: &str, prompt: Option<&str>, ago: Duration) -> PathBuf {
    let dir = Config::default()
        .claude_dir()
        .join("projects")
        .join(encode_project_dir(&k.cwd));
    std::fs::create_dir_all(&dir).unwrap();
    let at = (chrono::Utc::now() - chrono::Duration::from_std(ago).unwrap())
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string();
    let mut lines = String::new();
    if let Some(p) = prompt {
        let user = serde_json::json!({"type":"user","timestamp":at,
            "message":{"role":"user","content":p}});
        lines.push_str(&format!("{user}\n"));
    }
    let done = serde_json::json!({"type":"assistant","timestamp":at,
        "message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Done."}]}});
    lines.push_str(&format!("{done}\n"));
    let path = dir.join(format!("{sid}.jsonl"));
    std::fs::write(&path, lines).unwrap();
    written_ago(&path, ago);
    path
}

fn written_ago(path: &Path, ago: Duration) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - ago)
        .unwrap();
}

#[test]
fn a_call_waits_while_its_keeper_is_busy_and_is_delivered_once_after_your_follow_ups() {
    use SessionStatus::{Thinking, Waiting};
    scenario(|env| async move {
        let mut w = World::new(env, quiet());
        let k = keeper(env, "ci", vec![every(60, "look at CI")]);
        fired_ago("ci", &k.wakes[0].id, 61);
        let sid = "s-deliver";

        w.tick(&[row(sid, &k, Thinking)], Thinking).await;
        let raised = calls("ci");
        assert_eq!(raised.len(), 1);
        assert_eq!(
            (raised[0].source.as_str(), raised[0].state),
            ("schedule", CallState::Pending)
        );
        assert!(w.delivered().is_empty(), "the keeper is working");
        driver::call(&root(), "ci", "check the deploy", true).unwrap();

        // One sample at the prompt is not proof the turn is over.
        w.tick(&[row(sid, &k, Waiting)], Thinking).await;
        assert!(w.delivered().is_empty());

        // Your follow-ups go first: one waiting, one just delivered, one
        // queued between the engine's check and its write.
        w.host.follow_ups.insert(sid.into(), 1);
        w.tick(&[row(sid, &k, Waiting)], Waiting).await;
        w.host.follow_ups.clear();
        w.tick_after(&[row(sid, &k, Waiting)], Waiting, &[sid])
            .await;
        w.host.late_follow_up = true;
        w.tick(&[row(sid, &k, Waiting)], Waiting).await;
        w.host.late_follow_up = false;
        assert!(w.delivered().is_empty());
        assert_eq!(states("ci"), [CallState::Pending, CallState::Pending]);

        let typed = now_ms();
        w.tick(&[row(sid, &k, Waiting)], Waiting).await;
        assert_eq!(w.delivered().len(), 1);
        assert!(w.delivered()[0].contains("look at CI"));
        assert!(
            w.delivered()[0].contains(&raised[0].id),
            "it names its call"
        );
        assert_eq!(states("ci"), [CallState::Sent, CallState::Pending]);
        assert!(calls("ci")[0].sent_at > 0);
        assert!(w.host.inputs[sid] >= typed, "the write is on record");

        // Working on it, then back at its prompt: the next call, once.
        w.tick(&[row(sid, &k, Thinking)], Waiting).await;
        w.tick(&[row(sid, &k, Waiting)], Thinking).await;
        assert_eq!(w.delivered().len(), 1);
        w.tick(&[row(sid, &k, Waiting)], Waiting).await;
        w.tick(&[row(sid, &k, Waiting)], Waiting).await;
        assert_eq!(w.delivered().len(), 2);
        assert!(w.delivered()[1].contains("check the deploy"));
        assert_eq!(states("ci"), [CallState::Sent, CallState::Sent]);
        assert!(w.host.delivered.iter().all(|(to, _)| to == sid));
        assert!(w.host.started.is_empty() && w.host.killed.is_empty());
    });
}

#[test]
fn a_sleeping_keeper_starts_with_its_call_and_is_stashed_once_its_run_is_over() {
    use SessionStatus::Waiting;
    scenario(|env| async move {
        let mut w = World::new(env, quiet());
        let k = keeper(env, "ci", vec![]);
        driver::call(&root(), "ci", "summarise the night", true).unwrap();

        w.tick(&[], Waiting).await;
        assert_eq!(w.host.started.len(), 1);
        let (sid, args) = w.host.started[0].clone();
        assert!(args[0].contains("summarise the night"), "{args:?}");
        assert_eq!(states("ci"), [CallState::Sent]);
        assert_eq!(store::load(&root(), "ci").unwrap().session_id, sid);
        let reg = registry::load();
        assert_eq!(reg[&sid].keeper.as_deref(), Some("ci"));

        // Not started twice while its row has not shown up.
        driver::call(&root(), "ci", "and the morning", true).unwrap();
        w.tick(&[], Waiting).await;
        assert_eq!(w.host.started.len(), 1);
        let up = [row(&sid, &k, Waiting)];
        w.tick(&up, Waiting).await;
        assert_eq!(w.delivered().len(), 1);
        assert!(w.delivered()[0].contains("and the morning"));

        // Its turn just ended: not over for a minute yet. The call typed into
        // it is aged with the file, since clash's own input restarts the clock.
        let file = transcript(&k, &sid, None, Duration::from_secs(10));
        w.host.inputs.insert(sid.clone(), now_ms() - 10_000);
        w.tick(&up, Waiting).await;
        assert!(w.host.killed.is_empty());

        // Over, but a terminal shows it.
        written_ago(&file, Duration::from_secs(120));
        w.host.inputs.insert(sid.clone(), now_ms() - 120_000);
        w.host.attached.insert(sid.clone());
        w.tick(&up, Waiting).await;
        assert!(w.host.killed.is_empty());

        w.host.attached.clear();
        w.tick(&up, Waiting).await;
        assert_eq!(w.host.killed, [sid.as_str()]);

        // The next call resumes the same conversation with it as its prompt.
        driver::call(&root(), "ci", "anything new?", true).unwrap();
        w.later();
        w.tick(&[], Waiting).await;
        assert_eq!(w.host.started.len(), 2);
        let (again, args) = &w.host.started[1];
        assert_eq!(again, &sid);
        assert!(args[0].contains("anything new?"));
        assert_eq!(&args[1..], ["--resume", sid.as_str()]);
    });
}

#[test]
fn with_stash_when_done_off_a_keeper_sleeps_only_after_its_idle_minutes() {
    use SessionStatus::Waiting;
    scenario(|env| async move {
        let mut w = World::new(env, quiet());
        w.cfg.keepers.stash_when_done = false;
        let k = keeper(env, "ci", vec![]);
        let sid = "s-idle";
        let up = [row(sid, &k, Waiting)];
        let file = transcript(&k, sid, None, Duration::from_secs(11 * 60));

        w.cfg.keepers.sleep_after = 0;
        w.tick(&up, Waiting).await;
        assert!(w.host.killed.is_empty(), "0 minutes never stashes");

        w.cfg.keepers.sleep_after = 10;
        written_ago(&file, Duration::from_secs(2 * 60));
        w.tick(&up, Waiting).await;
        assert!(w.host.killed.is_empty(), "idle 2 of its 10 minutes");

        written_ago(&file, Duration::from_secs(11 * 60));
        w.tick(&up, Waiting).await;
        assert_eq!(w.host.killed, [sid]);
    });
}

#[test]
fn holding_raises_calls_but_delivers_only_yours_then_the_held_ones_oldest_first() {
    use SessionStatus::Waiting;
    scenario(|env| async move {
        let mut w = World::new(env, quiet());
        let k = keeper(env, "ci", vec![every(60, "first"), every(120, "second")]);
        let up = [row("s-hold", &k, Waiting)];
        driver::set_pause(&root(), "ci", Pause::Hold).unwrap();

        fired_ago("ci", &k.wakes[0].id, 61);
        w.tick(&up, Waiting).await;
        assert_eq!(
            states("ci"),
            [CallState::Pending],
            "a held wake still raises"
        );
        assert!(w.delivered().is_empty());

        driver::call(&root(), "ci", "yours", true).unwrap();
        fired_ago("ci", &k.wakes[1].id, 121);
        w.later();
        w.tick(&up, Waiting).await;
        assert_eq!(w.delivered().len(), 1);
        assert!(w.delivered()[0].contains("yours"));
        w.tick(&up, Waiting).await;
        assert_eq!(w.delivered().len(), 1, "the rest is held");
        let texts: Vec<(String, CallState)> =
            calls("ci").into_iter().map(|c| (c.text, c.state)).collect();
        assert_eq!(
            texts,
            [
                ("first".to_string(), CallState::Pending),
                ("yours".to_string(), CallState::Sent),
                ("second".to_string(), CallState::Pending),
            ]
        );

        driver::set_pause(&root(), "ci", Pause::Off).unwrap();
        for _ in 0..3 {
            w.tick(&up, Waiting).await;
        }
        assert_eq!(w.delivered().len(), 3);
        assert!(w.delivered()[1].contains("first"));
        assert!(w.delivered()[2].contains("second"));
        assert!(states("ci").iter().all(|s| *s == CallState::Sent));
    });
}

/// `/keeper <id>` comments on `o/<repo>`, as the fake `gh` answers them.
fn comments(env: &Env, repo: &str, keeper: &str, ids: &[u64]) {
    let page: Vec<serde_json::Value> = ids
        .iter()
        .map(|id| {
            serde_json::json!({
                "id": id,
                "body": format!("/keeper {keeper} look at #7"),
                "html_url": format!("https://github.com/o/{repo}/issues/7#issuecomment-{id}"),
                "user": {"login": "alice", "type": "User"},
                "issue_url": format!("https://api.github.com/repos/o/{repo}/issues/7"),
            })
        })
        .collect();
    let dir = env.home.join("gh");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("{repo}.json")),
        serde_json::to_string(&page).unwrap(),
    )
    .unwrap();
}

fn github(repo: &str) -> Wake {
    Wake {
        on: WakeOn::Github {
            repos: vec![format!("o/{repo}")],
            from: vec!["alice".into()],
            every: 5,
        },
        ..Default::default()
    }
}

fn errored() -> Wake {
    Wake {
        on: WakeOn::Signal {
            signal: SignalKind::SessionErrored,
            project: String::new(),
            item: String::new(),
        },
        ..Default::default()
    }
}

fn github_calls(id: &str) -> Vec<Call> {
    calls(id)
        .into_iter()
        .filter(|c| c.source == "github")
        .collect()
}

#[test]
fn a_full_pause_records_only_your_calls_skips_polls_and_resumes_on_a_baseline() {
    use SessionStatus::Waiting;
    scenario(|env| async move {
        let (tx, polled) = mpsc::channel();
        let tx = Mutex::new(tx);
        let mut w = World::new(
            env,
            Arc::new(move || {
                let _ = tx.lock().unwrap().send(());
            }),
        );
        // `ops` is the control: the same wakes, never paused. A poll run ends
        // with one notify once every keeper due was polled.
        let finished = || {
            polled
                .recv_timeout(Duration::from_secs(30))
                .expect("the poll raised a call for ops")
        };
        let ci = keeper(env, "ci", vec![every(60, "look"), github("ci"), errored()]);
        let ops = keeper(
            env,
            "ops",
            vec![every(60, "look"), github("ops"), errored()],
        );
        let issue_key = |k: &Keeper| format!("{}:o/{}:issue", k.wakes[1].id, k.id);
        let before = now_ms() - 30 * MIN;
        for k in [&ci, &ops] {
            store::update_private(&root(), &k.id, |pv| {
                for kind in ["issue", "review"] {
                    let key = format!("{}:o/{}:{kind}", k.wakes[1].id, k.id);
                    pv.polled.insert(key.clone(), before);
                    pv.seen.insert(key, Vec::new());
                }
            })
            .unwrap();
            fired_ago(&k.id, &k.wakes[0].id, 61);
        }
        let ci_private = store::load_private(&root(), "ci");
        let up = [row("s-ci", &ci, Waiting), row("s-ops", &ops, Waiting)];
        let api = |status| Session {
            id: "s-api".into(),
            is_running: true,
            source: SessionSource::Daemon,
            status,
            ..Default::default()
        };

        driver::set_pause(&root(), "ci", Pause::Full).unwrap();
        driver::call(&root(), "ci", "are you there?", true).unwrap();
        comments(env, "ci", "ci", &[101]);
        comments(env, "ops", "ops", &[201]);
        let paused_at = now_ms();
        w.tick(&up, Waiting).await;
        finished();
        assert_eq!(states("ci"), [CallState::Sent], "only your call, delivered");
        assert!(w.delivered().iter().any(|t| t.contains("are you there?")));
        assert_eq!(
            store::load_private(&root(), "ci"),
            ci_private,
            "its poll was skipped"
        );
        assert!(
            store::load_state(&root(), "ci").last_fired[&ci.wakes[0].id] >= paused_at,
            "its schedule moved on without a call"
        );
        assert!(calls("ops").iter().any(|c| c.source == "schedule"));
        assert_eq!(github_calls("ops").len(), 1);

        // A session errors while it is paused: a signal for ops only.
        let with_api = |status| [up[0].clone(), up[1].clone(), api(status)];
        w.tick(&with_api(SessionStatus::Running), Waiting).await;
        w.tick(&with_api(SessionStatus::Errored), Waiting).await;
        assert!(calls("ops").iter().any(|c| c.source == "signal"));
        assert_eq!(states("ci"), [CallState::Sent], "nothing recorded");

        driver::set_pause(&root(), "ci", Pause::Off).unwrap();
        assert!(store::load_private(&root(), "ci").polled.is_empty());
        comments(env, "ops", "ops", &[201, 202]);
        w.later();
        w.tick(&up, Waiting).await;
        finished();
        assert!(
            github_calls("ci").is_empty(),
            "what came during the pause is a baseline"
        );
        assert!(!calls("ci").iter().any(|c| c.source == "schedule"));
        let pv = store::load_private(&root(), "ci");
        assert!(pv.polled.contains_key(&issue_key(&ci)));
        assert_eq!(pv.seen[&issue_key(&ci)], ["issue:101"]);

        comments(env, "ci", "ci", &[101, 102]);
        comments(env, "ops", "ops", &[201, 202, 203]);
        w.later();
        w.tick(&up, Waiting).await;
        finished();
        let asked = github_calls("ci");
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].from, "alice");
        assert!(
            asked[0].text.contains("issuecomment-102"),
            "{}",
            asked[0].text
        );
    });
}

#[test]
fn a_clear_removes_what_waits_and_settles_what_needs_you_but_keeps_what_was_delivered() {
    use SessionStatus::Waiting;
    scenario(|env| async move {
        let mut w = World::new(env, quiet());
        let sid = "s-clear";
        let mut k = keeper(env, "ci", vec![]);
        store::update(&root(), "ci", |cur| cur.session_id = sid.into()).unwrap();
        k.session_id = sid.into();
        let up = [row(sid, &k, Waiting)];
        let dirs = TranscriptDirs::from_config(&w.cfg);

        driver::call(&root(), "ci", "triage the inbox", true).unwrap();
        w.tick(&up, Waiting).await;
        let delivered = calls("ci")[0].clone();
        assert_eq!(delivered.state, CallState::Sent);
        // Its run: the prompt it was typed, a turn that ended, a report.
        transcript(&k, sid, Some(w.delivered()[0]), Duration::from_secs(5));
        let reports = store::outbox(&root(), "ci").join("report");
        std::fs::create_dir_all(&reports).unwrap();
        std::fs::write(
            reports.join(format!("{}.json", delivered.id)),
            r#"{"results":[{"kind":"pr","ref":"o/r#1","outcome":"attention"},
                           {"kind":"pr","ref":"o/r#2","outcome":"ok"}]}"#,
        )
        .unwrap();

        store::update_calls(&root(), "ci", |c| {
            c.push(Call {
                id: "missed".into(),
                at: now_ms(),
                source: "schedule".into(),
                state: CallState::Missed,
                ..Default::default()
            })
        })
        .unwrap();
        driver::call(&root(), "ci", "one", true).unwrap();
        driver::call(&root(), "ci", "two", true).unwrap();
        driver::call(&root(), "ci", "three", true).unwrap();
        let three = calls("ci").last().unwrap().id.clone();
        driver::cancel_call(&root(), "ci", &three).unwrap();
        let start = store::outbox(&root(), "ci").join("start");
        std::fs::create_dir_all(&start).unwrap();
        std::fs::write(start.join("review.json"), r#"{"cwd":"/","prompt":"x"}"#).unwrap();

        let view = driver::view(&root(), &dirs, &up, "ci").unwrap();
        assert_eq!((view.calls_waiting, view.calls_skipped), (2, 1));
        assert_eq!(view.starts_waiting, 1);
        assert_eq!(rules::results_waiting(&view.outcomes), 1);

        // What both frontends run for Clear.
        let cleared = driver::clear_calls(&root(), "ci").unwrap();
        assert_eq!(
            cleared,
            Cleared {
                calls: 2,
                starts: 1,
                skipped: 1
            }
        );
        assert_eq!(driver::settle_waiting(&root(), &view).unwrap(), 1);

        let view = driver::view(&root(), &dirs, &up, "ci").unwrap();
        assert_eq!((view.calls_waiting, view.calls_skipped), (0, 0));
        assert_eq!(view.starts_waiting, 0);
        assert_eq!(rules::results_waiting(&view.outcomes), 0);
        assert_eq!(
            store::load_private(&root(), "ci").settled,
            [report::settle_key(&delivered.id, "pr", "o/r#1")]
        );
        let left: Vec<(String, CallState)> =
            calls("ci").into_iter().map(|c| (c.id, c.state)).collect();
        assert_eq!(
            left,
            [
                (delivered.id.clone(), CallState::Sent),
                ("missed".to_string(), CallState::Missed),
            ]
        );
        assert!(store::outbox(&root(), "ci")
            .join("cancelled/review.json")
            .is_file());

        w.tick(&up, Waiting).await;
        assert_eq!(w.delivered().len(), 1, "nothing is left to deliver");
    });
}

#[test]
fn trimming_drops_the_oldest_settled_calls_and_never_a_waiting_one() {
    use SessionStatus::Waiting;
    scenario(|env| async move {
        let mut w = World::new(env, quiet());
        w.cfg.keepers.keep_calls = 200;
        let k = keeper(env, "ci", vec![]);
        store::update(&root(), "ci", |cur| cur.keep_calls = 50).unwrap();
        // Held, so its waiting calls stay waiting through the tick.
        driver::set_pause(&root(), "ci", Pause::Hold).unwrap();
        let settled = [CallState::Sent, CallState::Skipped, CallState::Missed];
        let mut seeded: Vec<Call> = (0..3)
            .map(|i| Call {
                id: format!("p{i}"),
                at: i,
                source: "schedule".into(),
                ..Default::default()
            })
            .collect();
        seeded.extend((0..57).map(|i| Call {
            id: format!("s{i}"),
            at: 10 + i,
            source: "schedule".into(),
            state: settled[i as usize % 3],
            ..Default::default()
        }));
        store::save_calls(&root(), "ci", &seeded).unwrap();

        w.tick(&[row("s-trim", &k, Waiting)], Waiting).await;
        let ids: Vec<String> = calls("ci").into_iter().map(|c| c.id).collect();
        let mut kept = vec!["p0".to_string(), "p1".into(), "p2".into()];
        kept.extend((10..57).map(|i| format!("s{i}")));
        assert_eq!(ids, kept, "the keeper's own keep_calls (50) wins over 200");
        assert!(w.delivered().is_empty());
    });
}

/// A start the host reports failed may still have run (a reply that timed
/// out): it is killed and unregistered, so nothing runs that no keeper
/// records, and the request is refused.
#[test]
fn a_start_request_that_fails_leaves_no_session_behind() {
    use SessionStatus::Waiting;
    scenario(|env| async move {
        let mut w = World::new(env, quiet());
        let mut k = keeper(env, "starter", vec![]);
        k.may_start = true;
        store::save(&root(), &k).unwrap();
        let dir = store::outbox(&root(), "starter").join("start");
        std::fs::create_dir_all(&dir).unwrap();
        let req = dir.join("review.json");
        let body = serde_json::json!({"cwd": k.cwd, "prompt": "review it"});
        std::fs::write(&req, body.to_string()).unwrap();
        written_ago(&req, Duration::from_secs(60));

        w.host.fail_start = true;
        w.tick(&[], Waiting).await;
        assert_eq!(w.host.started.len(), 1, "the request was tried");
        let sid = w.host.started[0].0.clone();
        assert_eq!(w.host.killed, [sid.as_str()]);
        assert!(registry::entry_for(&registry::load(), &sid).is_none());
        assert!(store::load_private(&root(), "starter").started.is_empty());
        assert!(!req.exists(), "the request is settled, not retried");
    });
}
