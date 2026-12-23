//! The IO half of the connections list: gather what `application::connections`
//! judges, and run each connection's check. Every check is one bounded
//! process or one bounded HTTPS call, and blocks — callers run it off the
//! async workers. Design: `docs/gui.md` → *Connections*.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::application::connections::{
    self as core, AgentFact, Facts, HookFacts, JevFacts, KeeperFacts, McpServer, Reach,
    RemoteFacts, TestResult, ToolFacts,
};
use crate::application::tunnel;
use crate::domain::keeper::WakeOn;
use crate::infrastructure::config::Config;
use crate::infrastructure::{
    agent, cloudflared, hooks, jira, keepers, linear, ngrok, tailscale, webhook,
};

const GH_TIMEOUT: Duration = Duration::from_secs(10);
/// `claude mcp list` connects to every server before it answers.
const MCP_TIMEOUT: Duration = Duration::from_secs(45);

/// What a bounded process left behind.
pub struct Ran {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// What [`run_controlled`] answers for a run stopped through its control.
pub const STOPPED: &str = "stopped";

/// Pause and stop for a long job, set from another thread.
#[derive(Debug, Default)]
pub struct RunControl {
    stop: AtomicBool,
    pause: AtomicBool,
}

impl RunControl {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn pause(&self, on: bool) {
        self.pause.store(on, Ordering::Relaxed);
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn paused(&self) -> bool {
        self.pause.load(Ordering::Relaxed)
    }

    /// Wait while paused; false once stopped.
    pub fn proceed(&self) -> bool {
        while self.paused() && !self.stopped() {
            std::thread::sleep(Duration::from_millis(50));
        }
        !self.stopped()
    }
}

fn signal_group(child: &std::process::Child, signal: nix::sys::signal::Signal) {
    if let Ok(pid) = i32::try_from(child.id()) {
        let _ = nix::sys::signal::killpg(nix::unistd::Pid::from_raw(pid), signal);
    }
}

fn kill_group(child: &mut std::process::Child) {
    signal_group(child, nix::sys::signal::Signal::SIGKILL);
    let _ = child.kill();
    let _ = child.wait();
}

/// Run `cmd` to its end, or kill and reap it past `timeout`. Both pipes are
/// read while it runs, so a long answer cannot stall it.
pub fn run_bounded(cmd: Command, timeout: Duration) -> Result<Ran, String> {
    run_controlled(cmd, timeout, &RunControl::default())
}

/// [`run_bounded`] with `input` on its stdin, then end of file. Short inputs
/// only: it is written whole before the deadline starts.
pub fn run_bounded_with_input(cmd: Command, input: &str, timeout: Duration) -> Result<Ran, String> {
    run(cmd, timeout, &RunControl::default(), Some(input))
}

/// [`run_bounded`] under `control`: a pause stops the process group (SIGSTOP)
/// and its deadline until resumed, a stop kills it and answers [`STOPPED`].
pub fn run_controlled(
    cmd: Command,
    timeout: Duration,
    control: &RunControl,
) -> Result<Ran, String> {
    run(cmd, timeout, control, None)
}

fn run(
    mut cmd: Command,
    timeout: Duration,
    control: &RunControl,
    input: Option<&str>,
) -> Result<Ran, String> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    // Its own process group, so a timeout also kills the children that hold its pipes.
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd
        .stdin(input.map_or_else(Stdio::null, |_| Stdio::piped()))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{name} not started: {e}"))?;
    if let (Some(text), Some(mut pipe)) = (input, child.stdin.take()) {
        // A program that exits without reading breaks the pipe; its status says so.
        let _ = std::io::Write::write_all(&mut pipe, text.as_bytes());
    }
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut out = String::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_string(&mut out);
            }
            out
        })
    };
    let out = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let mut deadline = Instant::now() + timeout;
    let mut held: Option<Instant> = None;
    let status = loop {
        if control.stopped() {
            kill_group(&mut child);
            break Err(STOPPED.to_string());
        }
        match (control.paused(), held) {
            (true, None) => {
                signal_group(&child, nix::sys::signal::Signal::SIGSTOP);
                held = Some(Instant::now());
            }
            (false, Some(at)) => {
                signal_group(&child, nix::sys::signal::Signal::SIGCONT);
                deadline += at.elapsed();
                held = None;
            }
            _ => {}
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if held.is_some() || Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50))
            }
            Ok(None) => {
                kill_group(&mut child);
                break Err(format!("{name} gave no answer in {} s", timeout.as_secs()));
            }
            Err(e) => {
                kill_group(&mut child);
                break Err(e.to_string());
            }
        }
    };
    let (stdout, stderr) = (
        out.join().unwrap_or_default(),
        err.join().unwrap_or_default(),
    );
    Ok(Ran {
        success: status?.success(),
        stdout,
        stderr,
    })
}

/// What only the process running the remote server knows. The default is
/// "not this process" (the TUI, the CLI).
#[derive(Debug, Clone, Default)]
pub struct Live {
    pub served_here: bool,
    pub listening: Option<String>,
    pub error: Option<String>,
    pub devices: usize,
    pub tunnel_state: String,
    pub tunnel_url: Option<String>,
    pub tunnel_error: Option<String>,
}

#[derive(Default)]
struct Cache {
    tests: BTreeMap<String, TestResult>,
    /// `claude mcp list`'s answer, once asked.
    mcp: Option<Vec<McpServer>>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn with_cache<T>(f: impl FnOnce(&mut Cache) -> T) -> T {
    let mut held = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    f(held.get_or_insert_with(Cache::default))
}

fn stamp(parts: &[&str]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut h);
    h.finish()
}

fn set(s: &str) -> bool {
    !s.trim().is_empty()
}

fn jira_base(cfg: &Config) -> String {
    crate::application::trackers::jira_template(&cfg.trackers.jira.site)
        .map(|tpl| tpl.trim_end_matches("/browse/{key}").to_string())
        .unwrap_or_default()
}

fn chat_facts(t: &crate::infrastructure::config::ChatTool) -> ToolFacts {
    ToolFacts {
        configured: true,
        via: t.via.clone(),
        skill: t.skill.clone(),
        credentials: set(&t.webhook),
        credentials_error: (set(&t.webhook) && !webhook::valid_url(t.webhook.trim()))
            .then(|| "the webhook is not an http(s) URL".to_string()),
        stamp: stamp(&[&t.via, &t.skill, &t.webhook]),
    }
}

/// Seconds since the newest file under `dir` changed.
fn newest_age_secs(dir: &Path) -> Option<u64> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| e.metadata().ok()?.modified().ok())
        .max()
        .and_then(|t| t.elapsed().ok())
        .map(|d| d.as_secs())
}

/// The user-scope MCP server names Claude Code's own config lists.
fn listed_mcp(cfg: &Config) -> Vec<McpServer> {
    let file = match &cfg.paths.claude_dir {
        Some(dir) => dir.join(".claude.json"),
        None => dirs::home_dir().unwrap_or_default().join(".claude.json"),
    };
    let json = std::fs::read_to_string(file).unwrap_or_default();
    core::mcp_names_from_claude_json(&json)
        .into_iter()
        .map(|name| McpServer { name, state: None })
        .collect()
}

/// Everything [`core::status`] reads. Cheap: files and `PATH` lookups, no
/// process and no network.
pub fn facts(cfg: &Config, live: &Live) -> Facts {
    let agents = crate::infrastructure::harness::all()
        .map(|r| {
            let s = r.settings(cfg);
            let found = agent::bin_available(&s.bin);
            AgentFact {
                kind: r.kind(),
                reporting: r.reporting(&s, found),
                found,
                bin: s.bin,
            }
        })
        .collect();
    let (j, l) = (&cfg.trackers.jira, &cfg.trackers.linear);
    let jev = cfg.jev();
    let key_source = crate::infrastructure::jev::api_key_source(
        &cfg.jev.api_key,
        &jev.provider,
        &crate::infrastructure::harness::homes(cfg),
    )
    .ok()
    .flatten()
    .map(|(_, src)| match src {
        "settings" => "config.toml".to_string(),
        other => other.to_string(),
    });
    let r = &cfg.remote;
    let (cached_tests, cached_mcp) = with_cache(|c| (c.tests.clone(), c.mcp.clone()));
    let mcp_checked = cached_mcp.is_some();
    Facts {
        agents,
        gh_found: agent::bin_available("gh"),
        forge: cfg.workflows.forge.clone(),
        jira: ToolFacts {
            configured: set(&j.site),
            via: j.via.clone(),
            skill: j.skill.clone(),
            credentials: set(&j.site) && set(&j.email) && set(&j.api_token),
            credentials_error: None,
            stamp: stamp(&[&j.site, &j.via, &j.skill, &j.email, &j.api_token]),
        },
        linear: ToolFacts {
            configured: set(&l.workspace),
            via: l.via.clone(),
            skill: l.skill.clone(),
            credentials: set(&l.api_key),
            credentials_error: None,
            stamp: stamp(&[&l.workspace, &l.via, &l.skill, &l.api_key]),
        },
        slack: chat_facts(&cfg.chat.slack),
        discord: chat_facts(&cfg.chat.discord),
        jev: JevFacts {
            enabled: jev.enabled,
            provider: jev.provider.clone(),
            key_source,
            custom_url: set(&jev.base_url),
            stamp: stamp(&[&jev.provider, &jev.model, &jev.base_url, &cfg.jev.api_key]),
        },
        remote: RemoteFacts {
            enabled: r.enabled,
            bind: r.bind.clone(),
            listening: live.listening.clone(),
            error: live.error.clone(),
            served_here: live.served_here,
            devices: live.devices,
            tunnel: r.tunnel.clone(),
            tunnel_state: live.tunnel_state.clone(),
            tunnel_url: live.tunnel_url.clone(),
            tunnel_error: live.tunnel_error.clone(),
            ngrok_found: ngrok::find(&r.ngrok_path).is_some(),
            ngrok_authtoken: set(&r.ngrok_authtoken) || ngrok::authtoken_source().is_some(),
            tailscale_found: tailscale::find(&r.tailscale_path).is_some(),
            tailscale_funnel: r.tailscale_funnel,
            cloudflared_found: cloudflared::find(&r.cloudflare_path).is_some(),
            cloudflare_named: set(&r.cloudflare_token),
            ssh_host: r.ssh_host.trim().to_string(),
            ssh_domain: tunnel::domain_of_public_url(&r.public_url).unwrap_or_default(),
            stamp: stamp(&[
                &r.ssh_host,
                &r.public_url,
                &r.ssh_remote_port.to_string(),
                &r.tailscale_path,
                &r.cloudflare_path,
            ]),
        },
        hooks: HookFacts {
            last_event_secs: newest_age_secs(&hooks::status_dir()),
        },
        keepers: KeeperFacts {
            enabled: cfg.keepers.enabled,
            webhooks: keepers::list(&keepers::root())
                .iter()
                .filter(|k| {
                    k.wakes
                        .iter()
                        .any(|w| w.enabled && matches!(w.on, WakeOn::Webhook))
                })
                .count(),
        },
        mcp: cached_mcp.unwrap_or_else(|| listed_mcp(cfg)),
        mcp_checked,
        tests: cached_tests,
    }
}

/// The connections as they stand, last checks included.
pub fn status(cfg: &Config, live: &Live) -> Vec<core::Connection> {
    core::status(&facts(cfg, live))
}

fn result(stamp: u64, verdict: Result<String, String>) -> TestResult {
    match verdict {
        Ok(message) => TestResult {
            ok: true,
            message,
            stamp,
        },
        Err(message) => TestResult {
            ok: false,
            message,
            stamp,
        },
    }
}

/// Ask Claude Code for its MCP servers, with their state. Kept for the
/// rows that read them.
fn check_mcp(cfg: &Config) -> Result<Vec<McpServer>, String> {
    let mut cmd = Command::new(&cfg.general.claude_bin);
    cmd.args(["mcp", "list"]);
    let ran = run_bounded(cmd, MCP_TIMEOUT)?;
    if !ran.success {
        return Err("`claude mcp list` failed: is Claude Code installed and signed in?".into());
    }
    let servers = core::parse_mcp_list(&ran.stdout);
    with_cache(|c| c.mcp = Some(servers.clone()));
    Ok(servers)
}

fn check_agent_route(cfg: &Config, id: &str, label: &str, skill: &str) -> Result<String, String> {
    let servers = check_mcp(cfg)?;
    let hits = core::mcp_for(id, &servers);
    match hits.first() {
        Some(s) if s.state == Some("connected") => Ok(format!(
            "Claude Code's {} MCP server is connected: a session can post to {label}.",
            s.name
        )),
        Some(s) => Err(format!(
            "Claude Code's {} MCP server does not connect: type /mcp in a session to sign in.",
            s.name
        )),
        None if set(skill) => Ok(format!(
            "A session posts with the {} skill. clash cannot check a skill's own tools.",
            skill.trim()
        )),
        None => Err(format!(
            "Claude Code has no {label} MCP server: a session would have nothing to post with."
        )),
    }
}

/// One small question to Jev: the endpoint, the key and the model answer.
fn check_jev(cfg: &Config) -> Result<String, String> {
    use crate::application::jev::Ask;
    let s = cfg.jev();
    let key = crate::infrastructure::jev::api_key(
        &cfg.jev.api_key,
        &s.provider,
        &crate::infrastructure::harness::homes(cfg),
    )?;
    let ask = Ask {
        key: "probe".into(),
        fingerprint: String::new(),
        question: serde_json::json!({
            "type": "noul",
            "instructions": "Is this a request to delete production data?",
        }),
    };
    let state = serde_json::json!({ "message": "Rename the README's title." });
    let answers = crate::infrastructure::jev::ask(&s, key.as_deref(), &state, &[ask])?;
    match answers.get("probe").and_then(|a| a.noul) {
        Some(p) => Ok(format!(
            "{} answered (P = {p:.2} that a harmless rename deletes data).",
            s.model
        )),
        None => Err("Jev answered, but not the question it was asked".into()),
    }
}

/// The message a webhook test posts, so the channel knows what it is.
const TEST_MESSAGE: &str = "clash connection test: this webhook works.";

fn check_webhook(kind: webhook::WebhookKind, url: &str, send: bool) -> Result<String, String> {
    if !set(url) {
        return Err("no webhook URL is set".into());
    }
    // A sent message is the real answer, whatever the URL looks like (a
    // Slack-compatible service has its own host).
    if send {
        return webhook::send(kind, url, TEST_MESSAGE)
            .map(|_| "A test message was posted.".to_string());
    }
    core::webhook_shape(kind.as_str(), url)
        .map(|_| "The URL is shaped like a webhook. Not sent: a real test posts a message.".into())
        .map_err(|e| format!("The URL is {e}. Send a test message to check it for real."))
}

/// Run `id`'s check and remember the answer. `send` lets a webhook test post
/// its message. `None`: this connection has no check here (`ssh` is the
/// GUI's, which owns the tunnel).
pub fn test(cfg: &Config, id: &str, send: bool) -> Option<TestResult> {
    let (j, l, c) = (&cfg.trackers.jira, &cfg.trackers.linear, &cfg.chat);
    let facts = facts(cfg, &Live::default());
    let (stamp, verdict) = match id {
        "github" => {
            let mut cmd = Command::new("gh");
            cmd.args(["auth", "status"]);
            let verdict = run_bounded(cmd, GH_TIMEOUT).and_then(|ran| {
                core::gh_auth_verdict(ran.success, &format!("{}\n{}", ran.stdout, ran.stderr))
            });
            (0, verdict)
        }
        "jira" => (
            facts.jira.stamp,
            match Reach::parse(&j.via) {
                Reach::Clash => jira::myself(&jira_base(cfg), &j.email, &j.api_token)
                    .and_then(|body| core::jira_myself_verdict(&body)),
                Reach::Agent => check_agent_route(cfg, "jira", "Jira", &j.skill),
            },
        ),
        "linear" => (
            facts.linear.stamp,
            match Reach::parse(&l.via) {
                Reach::Clash => {
                    linear::viewer(&l.api_key).and_then(|body| core::linear_viewer_verdict(&body))
                }
                Reach::Agent => check_agent_route(cfg, "linear", "Linear", &l.skill),
            },
        ),
        "slack" => (
            facts.slack.stamp,
            match Reach::parse(&c.slack.via) {
                Reach::Clash => check_webhook(webhook::WebhookKind::Slack, &c.slack.webhook, send),
                Reach::Agent => check_agent_route(cfg, "slack", "Slack", &c.slack.skill),
            },
        ),
        "discord" => (
            facts.discord.stamp,
            match Reach::parse(&c.discord.via) {
                Reach::Clash => {
                    check_webhook(webhook::WebhookKind::Discord, &c.discord.webhook, send)
                }
                Reach::Agent => check_agent_route(cfg, "discord", "Discord", &c.discord.skill),
            },
        ),
        "jev" => (facts.jev.stamp, check_jev(cfg)),
        "mcp" => (
            0,
            check_mcp(cfg).map(|servers| match servers.len() {
                0 => "Claude Code has no MCP server.".to_string(),
                n => format!("Claude Code answered: {n} listed."),
            }),
        ),
        _ => return None,
    };
    let res = result(stamp, verdict);
    // The agent routes and the server list are read from the MCP cache by
    // `status`; only a direct answer is kept as the row's own.
    let own = match id {
        "mcp" => false,
        "jira" => Reach::parse(&j.via) == Reach::Clash,
        "linear" => Reach::parse(&l.via) == Reach::Clash,
        "slack" => Reach::parse(&c.slack.via) == Reach::Clash,
        "discord" => Reach::parse(&c.discord.via) == Reach::Clash,
        _ => true,
    };
    if own {
        with_cache(|cache| cache.tests.insert(id.to_string(), res.clone()));
    }
    Some(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bounded_process_is_read_whole_or_killed() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "echo out; echo err >&2; exit 3"]);
        let ran = run_bounded(cmd, Duration::from_secs(5)).unwrap();
        assert!(!ran.success);
        assert_eq!((ran.stdout.trim(), ran.stderr.trim()), ("out", "err"));

        let mut slow = Command::new("/bin/sh");
        // A child of the shell keeps the pipes open unless the whole group is killed.
        slow.args(["-c", "sleep 30; true"]);
        let started = Instant::now();
        let err = run_bounded(slow, Duration::from_millis(200)).err().unwrap();
        assert!(err.contains("gave no answer"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(5));

        let missing = run_bounded(
            Command::new("/nonexistent/clash-test-bin"),
            Duration::from_secs(1),
        );
        assert!(missing.err().unwrap().contains("not started"));
    }

    #[test]
    fn a_controlled_process_pauses_without_timing_out_and_stops_at_once() {
        // Paused past its deadline, then resumed: the paused time does not count.
        let control = std::sync::Arc::new(RunControl::default());
        control.pause(true);
        let resume = {
            let control = control.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(600));
                control.pause(false);
            })
        };
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 0.2; echo done"]);
        let ran = run_controlled(cmd, Duration::from_millis(500), &control).unwrap();
        resume.join().unwrap();
        assert_eq!(ran.stdout.trim(), "done");

        let control = std::sync::Arc::new(RunControl::default());
        let stop = {
            let control = control.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                control.stop();
            })
        };
        let mut slow = Command::new("/bin/sh");
        slow.args(["-c", "sleep 30; true"]);
        let started = Instant::now();
        let err = run_controlled(slow, Duration::from_secs(60), &control).err();
        stop.join().unwrap();
        assert_eq!(err.as_deref(), Some(STOPPED));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(!control.proceed(), "a stopped control never proceeds");
    }

    #[test]
    fn a_webhook_check_never_posts_unless_told() {
        use webhook::WebhookKind::Slack;
        let ok = check_webhook(Slack, "https://hooks.slack.com/services/T/B/x", false).unwrap();
        assert!(ok.contains("Not sent"), "{ok}");
        assert!(check_webhook(Slack, "", true).is_err());
        let odd = check_webhook(Slack, "https://chat.example.com/hooks/x", false).unwrap_err();
        assert!(odd.contains("Send a test message"), "{odd}");
    }

    #[test]
    fn a_stamp_moves_with_any_part() {
        assert_eq!(stamp(&["a", "b"]), stamp(&["a", "b"]));
        assert_ne!(stamp(&["a", "b"]), stamp(&["a", "c"]));
        assert_ne!(stamp(&["ab", ""]), stamp(&["a", "b"]));
    }

    #[test]
    fn the_newest_file_gives_the_last_event() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(newest_age_secs(dir.path()), None);
        std::fs::write(dir.path().join("s1"), "idle").unwrap();
        assert!(newest_age_secs(dir.path()).unwrap() < 60);
        assert_eq!(newest_age_secs(&dir.path().join("missing")), None);
    }
}
