//! The remote page's tunnels, pure half. ngrok: the command line clash runs,
//! what its JSON log says, how its errors read to a person. Your own server
//! (ssh): the validated destination, domain and port, the `ssh -R` command
//! line, what ssh's stderr means, the reconnect delay and the setup
//! checklist. The processes are `infrastructure::{ngrok, ssh_tunnel}`, their
//! lifecycle `gui/src-tauri/src/tunnel.rs`; the design is `docs/remote.md` →
//! *From anywhere*.

use std::net::SocketAddr;

/// What one line of `ngrok … --log stdout --log-format json` reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NgrokEvent {
    /// The tunnel is up at this `https://` origin.
    Online(String),
    /// The session dropped; ngrok is retrying on its own.
    Reconnecting(String),
    /// A session to ngrok is (again) established: after a drop, the tunnel
    /// is back at the address it had.
    Connected,
    /// ngrok gave up: the readable reason.
    Failed(String),
    /// Anything else.
    Other,
}

/// The address ngrok forwards to: the server's own, with an unspecified bind
/// (`0.0.0.0`, `::`) read as loopback, where it also listens.
pub fn ngrok_upstream(listening: &SocketAddr) -> String {
    match listening {
        SocketAddr::V4(a) if a.ip().is_unspecified() => format!("127.0.0.1:{}", a.port()),
        SocketAddr::V6(a) if a.ip().is_unspecified() => format!("[::1]:{}", a.port()),
        SocketAddr::V4(a) => a.to_string(),
        SocketAddr::V6(a) => format!("[{}]:{}", a.ip(), a.port()),
    }
}

/// `remote.ngrok_domain` as ngrok's `--url`: `name.ngrok-free.app` or
/// `https://name.ngrok-free.app`, a host and nothing else. `None` when empty
/// (ngrok then picks a new address on every start).
pub fn ngrok_domain(raw: &str) -> Result<Option<String>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let host = raw
        .strip_prefix("https://")
        .unwrap_or(raw)
        .trim_end_matches('/');
    let ok = !host.is_empty()
        && host.contains('.')
        && !host.starts_with(['.', '-'])
        && !host.ends_with(['.', '-'])
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if ok {
        Ok(Some(format!("https://{}", host.to_ascii_lowercase())))
    } else {
        Err(format!(
            "not an ngrok domain: `{raw}` (want your-name.ngrok-free.app — a host, no path)"
        ))
    }
}

/// The config clash adds over the user's own: no local agent API. ngrok
/// otherwise serves one on 127.0.0.1:4040, where any process on this computer can
/// list and open tunnels.
pub const NGROK_OVERLAY: &str = "version: \"3\"\nagent:\n  web_addr: false\n";

/// The arguments clash runs ngrok with. `configs` are merged in order (the
/// user's ngrok.yml, then [`NGROK_OVERLAY`]'s file). `--inspect=false`:
/// ngrok's inspector would record every request — device tokens included.
pub fn ngrok_args(upstream: &str, domain: Option<&str>, configs: &[String]) -> Vec<String> {
    let mut args: Vec<String> = [
        "http",
        upstream,
        "--inspect=false",
        "--log",
        "stdout",
        "--log-format",
        "json",
        "--log-level",
        "info",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if let Some(d) = domain {
        args.push("--url".into());
        args.push(d.into());
    }
    for c in configs {
        args.push("--config".into());
        args.push(c.clone());
    }
    args
}

/// Read one log line. Lines that are not JSON (ngrok prints a few `ERROR:`
/// lines on stderr-like paths) are `Other`.
pub fn parse_ngrok_line(line: &str) -> NgrokEvent {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
        return NgrokEvent::Other;
    };
    let msg = v["msg"].as_str().unwrap_or("");
    let lvl = v["lvl"].as_str().unwrap_or("");
    if msg == "started tunnel" {
        if let Some(url) = v["url"].as_str().filter(|u| u.starts_with("https://")) {
            return NgrokEvent::Online(url.trim_end_matches('/').to_string());
        }
    }
    let err = v["err"].as_str().unwrap_or("");
    match (lvl, msg) {
        ("crit", _) if !err.is_empty() => NgrokEvent::Failed(ngrok_error(err)),
        ("eror", "failed to reconnect session") => NgrokEvent::Reconnecting(ngrok_error(err)),
        (_, "client session established") => NgrokEvent::Connected,
        _ => NgrokEvent::Other,
    }
}

/// An ngrok error as a person reads it: what is wrong and the fix, for the
/// codes a first setup meets; otherwise ngrok's own first line and its code.
pub fn ngrok_error(err: &str) -> String {
    let code = err
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .find(|w| w.starts_with("ERR_NGROK_"))
        .unwrap_or("");
    let fix = match code {
        "ERR_NGROK_4018" => Some(
            "ngrok has no authtoken: sign up at ngrok.com, then paste your authtoken in Settings → \
             Remote (or run `ngrok config add-authtoken` once)",
        ),
        "ERR_NGROK_105" | "ERR_NGROK_106" | "ERR_NGROK_107" => Some(
            "ngrok refused the authtoken: copy it again from dashboard.ngrok.com → Your Authtoken",
        ),
        "ERR_NGROK_108" => Some(
            "your ngrok account already has an agent running elsewhere (a free account allows \
             one): stop that one, then retry",
        ),
        "ERR_NGROK_313" | "ERR_NGROK_320" | "ERR_NGROK_15013" => Some(
            "ngrok refused the domain: use the static domain listed for your account on \
             dashboard.ngrok.com → Domains, or leave it empty",
        ),
        "ERR_NGROK_334" => Some(
            "that domain is already online through another ngrok agent: stop it, then retry",
        ),
        _ => None,
    };
    if let Some(fix) = fix {
        return format!("{fix} ({code})");
    }
    let first = err
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("ngrok failed");
    let first: String = first.chars().take(200).collect();
    if code.is_empty() || first.contains(code) {
        first
    } else {
        format!("{first} ({code})")
    }
}

// ── Your own server (ssh) ───────────────────────────────────────────

/// `remote.ssh_host` as ssh takes it: `[user@]host` or a `~/.ssh/config`
/// alias. Letters, digits and `. _ - @` only, never starting with `-`, so it
/// can be neither an option nor shell syntax.
pub fn ssh_host(raw: &str) -> Result<String, String> {
    let host = raw.trim();
    let ok = !host.is_empty()
        && host.len() <= 255
        && !host.starts_with(['-', '@', '.'])
        && !host.ends_with(['@', '.'])
        && host.matches('@').count() <= 1
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@'));
    if ok {
        Ok(host.to_string())
    } else {
        Err(format!(
            "not an ssh destination: `{raw}` (want user@host or a ~/.ssh/config alias)"
        ))
    }
}

/// A public hostname (`clash.example.com`), lower-cased: dot-separated labels
/// of letters, digits and inner hyphens, at least two of them. A pasted
/// `https://` and a trailing slash are dropped; anything else is refused.
pub fn ssh_domain(raw: &str) -> Result<String, String> {
    let host = raw.trim();
    let host = host.strip_prefix("https://").unwrap_or(host);
    let host = host.strip_suffix('/').unwrap_or(host).to_ascii_lowercase();
    let label = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    let labels: Vec<&str> = host.split('.').collect();
    let tld_alpha = labels
        .last()
        .is_some_and(|l| l.chars().any(|c| c.is_ascii_alphabetic()));
    if host.len() <= 253 && labels.len() >= 2 && labels.iter().all(|l| label(l)) && tld_alpha {
        Ok(host)
    } else {
        Err(format!(
            "not a domain: `{raw}` (want a name like clash.example.com — no path, no port)"
        ))
    }
}

/// `remote.public_url` read as the ssh tunnel writes it, `https://<domain>`
/// or `https://<domain>:<port>`: the domain and the HTTPS port (443 bare).
fn public_site(url: &str) -> Option<(String, u16)> {
    let rest = url.trim().strip_prefix("https://")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains('/') {
        return None;
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok().filter(|p| *p > 0)?),
        None => (rest, 443),
    };
    Some((ssh_domain(host).ok()?, port))
}

/// The domain of `remote.public_url`, which the "Your domain" field writes.
pub fn domain_of_public_url(url: &str) -> Option<String> {
    public_site(url).map(|(d, _)| d)
}

/// The HTTPS port of `remote.public_url`: 443 unless the server's setup
/// had to take another.
pub fn https_port_of_public_url(url: &str) -> u16 {
    public_site(url).map_or(443, |(_, p)| p)
}

/// The public address of `domain` served on `https_port`.
pub fn site_url(domain: &str, https_port: u16) -> String {
    if https_port == 443 {
        format!("https://{domain}")
    } else {
        format!("https://{domain}:{https_port}")
    }
}

/// A port the tunnel may open on the server: unprivileged.
pub fn ssh_remote_port(port: u32) -> Result<u16, String> {
    match u16::try_from(port) {
        Ok(p) if p >= 1024 => Ok(p),
        _ => Err(format!(
            "not a port the tunnel can open: {port} (1024–65535)"
        )),
    }
}

/// Where the remote server listens: `bind`, except that a tunnel which
/// forwards to this computer's loopback (Tailscale, SSH — `loopback_upstream`)
/// needs it there, so with such a tunnel on, any other address is listened
/// on as `127.0.0.1:<its port>`, and the second half says why. The two
/// settings then never collide into a tunnel that cannot reach the page.
pub fn server_addr(bind: SocketAddr, tunnel: &str) -> (SocketAddr, Option<String>) {
    let name = match tunnel {
        "tailscale" => "Tailscale",
        "ssh" => "SSH",
        _ => return (bind, None),
    };
    let ip = bind.ip();
    if ip.is_loopback() || ip.is_unspecified() {
        return (bind, None);
    }
    let addr = SocketAddr::from(([127, 0, 0, 1], bind.port()));
    let why = format!(
        "listening on {addr}, not {bind}: the {name} tunnel forwards to this computer's loopback, \
         and devices open the tunnel's address"
    );
    (addr, Some(why))
}

/// Where a tunnel that runs on this computer forwards to: its loopback, so the
/// remote server must be reachable there (a loopback or unspecified bind).
/// Every tunnelled request then arrives from 127.0.0.1, and
/// `pair_guard::caller_ip` reads the proxy's `X-Forwarded-For`. The SSH
/// tunnel's server forwards only to loopback; Tailscale's Mac network
/// extension never answers a proxy to the machine's own tailnet address.
pub fn loopback_upstream(listening: &SocketAddr) -> Result<String, String> {
    let ip = listening.ip();
    if ip.is_loopback() || ip.is_unspecified() {
        Ok(ngrok_upstream(listening))
    } else {
        Err(format!(
            "the tunnel needs the remote page on this computer's loopback: set “Listen on” to \
             127.0.0.1:{} (it is {listening})",
            listening.port()
        ))
    }
}

/// How clash logs in to the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshLogin {
    /// The user's own keys and agent, never a prompt (`BatchMode`).
    Key,
    /// A password the user typed into clash, which ssh asks
    /// [`SSH_ASKPASS_SCRIPT`] for; keys are still tried first.
    Password,
}

impl SshLogin {
    /// The `-o` options that log in this way. `BatchMode` would refuse the
    /// askpass helper, and one prompt makes a wrong password fail at once.
    pub fn options(self) -> &'static [&'static str] {
        match self {
            SshLogin::Key => &["BatchMode=yes"],
            SshLogin::Password => &["NumberOfPasswordPrompts=1"],
        }
    }
}

/// The `SSH_ASKPASS` helper: answers a password prompt (argument 1) from the
/// named pipe clash writes the password into once, and refuses every other
/// question — a host key to accept, a key's passphrase — as `BatchMode`
/// would. A refusal matters: ssh asks a yes/no question again until it gets
/// yes or no.
pub const SSH_ASKPASS_SCRIPT: &str = r#"#!/bin/sh
case "$1" in
  *assword*) [ -p "$CLASH_SSH_PASSWORD_PIPE" ] && exec cat -- "$CLASH_SSH_PASSWORD_PIPE" ;;
esac
exit 1
"#;

/// The arguments clash runs ssh with: no shell, `login`'s options, a
/// forward that must succeed, keep-alives that notice a dead link in ~45 s,
/// and `-v` because ssh says nothing when a forward comes up otherwise. The
/// server side binds its loopback only, so `GatewayPorts` is not needed.
pub fn ssh_args(host: &str, remote_port: u16, upstream: &str, login: SshLogin) -> Vec<String> {
    let mut args: Vec<String> = ["-N", "-v", "-T"].iter().map(|s| s.to_string()).collect();
    for opt in login.options().iter().copied().chain([
        "ExitOnForwardFailure=yes",
        "ServerAliveInterval=15",
        "ServerAliveCountMax=3",
        "ConnectTimeout=10",
    ]) {
        args.push("-o".into());
        args.push(opt.into());
    }
    args.push("-R".into());
    args.push(format!("127.0.0.1:{remote_port}:{upstream}"));
    args.push("--".into());
    args.push(host.into());
    args
}

/// ssh's `-v` line saying the remote forward is up.
pub fn ssh_line_is_online(line: &str) -> bool {
    let l = line.to_ascii_lowercase();
    l.contains("remote forward success") || l.contains("all expected forwarding replies received")
}

/// Why an ssh tunnel ended, and whether trying again can help.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshFailure {
    /// Waits for a change or Retry; otherwise clash reconnects.
    pub fatal: bool,
    pub message: String,
    /// The server would take a password (none was given, or it refused the
    /// one given): clash asks the user for it.
    pub password: bool,
}

/// The methods `Permission denied (publickey,password).` lists, lower-cased.
fn denied_methods(said: &[&str]) -> Option<Vec<String>> {
    said.iter().rev().find_map(|l| {
        let lower = l.to_ascii_lowercase();
        let at = lower.find("permission denied (")? + "permission denied (".len();
        let end = lower[at..].find(')')? + at;
        Some(
            lower[at..end]
                .split(',')
                .map(|m| m.trim().to_string())
                .filter(|m| !m.is_empty())
                .collect(),
        )
    })
}

/// Read what ssh wrote on stderr before it exited. `was_online`: this tunnel
/// has been up before, so a failure a laptop meets while it changes networks
/// (no DNS, the server still holding the port of the dropped session) is
/// retried rather than final.
pub fn classify_ssh_exit(
    stderr: &[String],
    host: &str,
    was_online: bool,
    login: SshLogin,
) -> SshFailure {
    let said: Vec<&str> = stderr
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with("debug") && !l.starts_with("OpenSSH_"))
        .collect();
    let has = |needle: &str| {
        said.iter().any(|l| {
            l.to_ascii_lowercase()
                .contains(&needle.to_ascii_lowercase())
        })
    };
    let fail = |fatal: bool, message: String| SshFailure {
        fatal,
        message,
        password: false,
    };
    if has("permission denied") || has("too many authentication failures") {
        let methods = denied_methods(&said);
        let takes_password = methods.as_ref().map(|m| {
            m.iter()
                .any(|m| m == "password" || m == "keyboard-interactive")
        });
        let (message, password) = match (login, takes_password) {
            (SshLogin::Key, Some(true)) => (
                format!(
                    "`{host}` wants a password: enter it when clash asks (kept in memory only), \
                     or let your key in — load it with ssh-add, or name it as IdentityFile in \
                     ~/.ssh/config"
                ),
                true,
            ),
            (SshLogin::Key, _) => (
                format!(
                    "the server refused your key: `ssh {host}` must log in without a password \
                     (load the key with ssh-add, or name it as IdentityFile in ~/.ssh/config)"
                ),
                false,
            ),
            (SshLogin::Password, Some(false)) => (
                format!(
                    "`{host}` takes no password (it allows {}): it needs your ssh key",
                    methods.unwrap_or_default().join(", ")
                ),
                false,
            ),
            (SshLogin::Password, _) => (
                format!("the server refused the password for `{host}`: enter it again"),
                true,
            ),
        };
        return SshFailure {
            fatal: true,
            message,
            password,
        };
    }
    if has("host key verification failed") || has("remote host identification has changed") {
        return fail(
            true,
            format!(
                "ssh does not trust the server's key: run `ssh {host}` once in a terminal and \
                 accept it (or fix the changed key it names)"
            ),
        );
    }
    if has("bad configuration option") || has("bad remote forwarding specification") {
        let line = said.first().copied().unwrap_or("ssh refused its options");
        return fail(true, line.chars().take(200).collect());
    }
    if has("could not resolve hostname") {
        return fail(
            !was_online,
            format!("ssh cannot find `{host}`: check the name, or your ~/.ssh/config alias"),
        );
    }
    if has("remote port forwarding failed") {
        return fail(
            !was_online,
            "the server could not open the tunnel's port: another tunnel or program holds it \
             — stop that one, or pick another port under Advanced"
                .into(),
        );
    }
    // The line ssh ended on says why best (`Connection refused`, `Timeout,
    // server not responding`, `Connection reset by peer`).
    let last = said.last().copied().unwrap_or("ssh exited");
    fail(false, last.chars().take(200).collect())
}

/// Seconds before reconnect number `attempt` (0 = the first): 2, 4, 8 … 60.
pub fn ssh_backoff_secs(attempt: u32) -> u64 {
    (2u64 << attempt.min(5)).min(60)
}

/// What clash found when it resolved the domain and the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DnsVerdict {
    /// The domain resolves to the server.
    Match,
    /// It does not: what to point where.
    Mismatch(String),
    /// One of the two names did not resolve.
    Unknown(String),
}

/// Compare what `domain` resolves to with the server's addresses.
pub fn dns_verdict(domain: &str, domain_ips: &[String], server_ips: &[String]) -> DnsVerdict {
    let Some(target) = server_ips.first() else {
        return DnsVerdict::Unknown(
            "clash could not find the server's address: check “Your server”".into(),
        );
    };
    if domain_ips.iter().any(|ip| server_ips.contains(ip)) {
        return DnsVerdict::Match;
    }
    let record = if target.contains(':') { "AAAA" } else { "A" };
    let now = if domain_ips.is_empty() {
        "it does not resolve yet".to_string()
    } else {
        format!("it points at {}", domain_ips.join(", "))
    };
    DnsVerdict::Mismatch(format!(
        "Point {domain} at {target} ({record} record at your DNS provider): {now}. A new \
         record can take a few minutes."
    ))
}

/// `hostname <name>` from `ssh -G <host>`: the name an alias really connects to.
pub fn ssh_config_hostname(ssh_g: &str) -> Option<String> {
    ssh_g
        .lines()
        .find_map(|l| l.trim().strip_prefix("hostname "))
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
}

/// The public address answered: is it this clash? An unauthenticated
/// `/api/status` is refused with a 401 saying so. `https_port`: where the
/// server serves it, since a port other than 443 is often firewalled.
pub fn public_answer(http_code: u32, body: &str, https_port: u16) -> Result<(), String> {
    match http_code {
        401 if body.contains("pairing token required") => Ok(()),
        0 if https_port != 443 => Err(format!(
            "no answer on port {https_port}: open it in the server's firewall (and in your \
             cloud provider's, if it has one)"
        )),
        0 => Err("no answer: the address does not respond over https".into()),
        502..=504 => Err(format!(
            "the server answers, but cannot reach this clash (HTTP {http_code}): the tunnel \
             is down, or the proxy forwards to another port"
        )),
        code => Err(format!(
            "something else answers there (HTTP {code}), not clash: check the proxy's site \
             for this domain"
        )),
    }
}

/// What the checks found, as far as each was run (`None` = not checked yet).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SshChecks {
    /// The server let clash log in (keys, or the password typed for it);
    /// `Err` says why not.
    pub server: Option<Result<(), String>>,
    /// It refused for want of a password: the step asks for one.
    pub wants_password: bool,
    /// The ports the setup serves on, from what the server listens on;
    /// `Err` when none can work. `None`: not checked, so 443 and 80.
    pub ports: Option<Result<ServerPorts, String>>,
    /// The server's system, once it answered: the setup script is written
    /// for it.
    pub os: Option<ServerOs>,
    /// The proxy on the server serves this domain to the tunnel's port.
    pub proxy: Option<bool>,
    pub dns: Option<DnsVerdict>,
    pub public: Option<Result<(), String>>,
}

/// One line of the ssh tunnel's setup checklist.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SetupStep {
    /// `server` | `proxy` | `dns` | `tunnel` | `public`.
    pub id: &'static str,
    pub label: &'static str,
    /// `done` | `todo` (not checked, or waiting on an earlier step) | `failing`.
    pub state: &'static str,
    pub detail: String,
    /// The one thing to press: `check` | `setup` | `retry` | `turn-on`.
    pub fix: Option<&'static str>,
}

/// The checklist, in the order a first setup goes. `tunnel` is the live
/// state (`off` | `starting` | `online` | `reconnecting` | `error`) and its
/// message. `manual` (`remote.ssh_setup = manual`): clash runs nothing on
/// the server, so its proxy is judged from outside, by the public address.
pub fn ssh_setup_steps(
    host: &str,
    domain: &str,
    https_port: u16,
    manual: bool,
    checks: &SshChecks,
    tunnel: (&str, &str),
) -> Vec<SetupStep> {
    let step = |id, label, state, detail: String, fix| SetupStep {
        id,
        label,
        state,
        detail,
        fix,
    };
    let unchecked = || "Not checked yet.".to_string();
    let server = match &checks.server {
        _ if host.is_empty() => step(
            "server",
            "Server reachable over ssh",
            "todo",
            "Name your server above.".into(),
            None,
        ),
        Some(Ok(())) => step(
            "server",
            "Server reachable over ssh",
            "done",
            match &checks.os {
                Some(os) => format!("`ssh {host}` logs in: {}.", server_os_words(os)),
                None => format!("`ssh {host}` logs in."),
            },
            None,
        ),
        Some(Err(e)) => step(
            "server",
            "Server reachable over ssh",
            "failing",
            e.clone(),
            Some(if checks.wants_password {
                "password"
            } else {
                "check"
            }),
        ),
        None => step(
            "server",
            "Server reachable over ssh",
            "todo",
            unchecked(),
            Some("check"),
        ),
    };
    let reachable = matches!(checks.server, Some(Ok(())));
    let from_outside = match &checks.public {
        Some(Ok(())) => Some(true),
        // Another program answering there is a proxy set up wrong; no answer
        // at all may only be the tunnel.
        Some(Err(e)) if e.contains("not clash") => Some(false),
        _ => None,
    };
    let site = site_url(domain, https_port);
    let ports = checks.ports.clone().unwrap_or(Ok(ServerPorts::default()));
    let proxy = match if manual { from_outside } else { checks.proxy } {
        _ if domain.is_empty() => step(
            "proxy",
            "Server set up",
            "todo",
            "Name your domain above.".into(),
            None,
        ),
        Some(true) => step(
            "proxy",
            "Server set up",
            "done",
            format!("Its proxy serves {site} to the tunnel."),
            None,
        ),
        Some(false) if manual => step(
            "proxy",
            "Server set up",
            "failing",
            format!("Something else answers at {site}: follow the steps below."),
            Some("check"),
        ),
        Some(false) => match (checks.os.as_ref().map(linux_family), ports) {
            (Some(Err(e)), _) => step("proxy", "Server set up", "failing", e, None),
            (_, Err(e)) => step("proxy", "Server set up", "failing", e, Some("check")),
            (_, Ok(p)) => step(
                "proxy",
                "Server set up",
                "failing",
                format!(
                    "Nothing on the server serves {domain} to the tunnel yet.{}",
                    p.note()
                ),
                Some("setup"),
            ),
        },
        None if manual => step(
            "proxy",
            "Server set up",
            "todo",
            "Follow the steps below; it ticks when the public address answers.".into(),
            None,
        ),
        None if reachable => step("proxy", "Server set up", "todo", unchecked(), Some("check")),
        None => step(
            "proxy",
            "Server set up",
            "todo",
            "Checked once the server is reachable.".into(),
            None,
        ),
    };
    let dns = match &checks.dns {
        _ if domain.is_empty() => step(
            "dns",
            "Domain points at the server",
            "todo",
            "Name your domain above.".into(),
            None,
        ),
        Some(DnsVerdict::Match) => step(
            "dns",
            "Domain points at the server",
            "done",
            format!("{domain} resolves to your server."),
            None,
        ),
        Some(DnsVerdict::Mismatch(m)) | Some(DnsVerdict::Unknown(m)) => step(
            "dns",
            "Domain points at the server",
            "failing",
            m.clone(),
            Some("check"),
        ),
        None => step(
            "dns",
            "Domain points at the server",
            "todo",
            unchecked(),
            Some("check"),
        ),
    };
    let (state, message) = tunnel;
    let tunnel_step = match state {
        "online" => step(
            "tunnel",
            "Tunnel connected",
            "done",
            "clash holds the ssh tunnel open.".into(),
            None,
        ),
        "starting" => step(
            "tunnel",
            "Tunnel connected",
            "todo",
            "Connecting…".into(),
            None,
        ),
        "reconnecting" => step(
            "tunnel",
            "Tunnel connected",
            "failing",
            message.to_string(),
            Some("retry"),
        ),
        "error" => step(
            "tunnel",
            "Tunnel connected",
            "failing",
            message.to_string(),
            Some("retry"),
        ),
        _ => step(
            "tunnel",
            "Tunnel connected",
            "todo",
            if message.is_empty() {
                "Off: turn the tunnel on.".into()
            } else {
                message.to_string()
            },
            Some("turn-on"),
        ),
    };
    let public = match &checks.public {
        Some(Ok(())) => step(
            "public",
            "Public address answers",
            "done",
            format!("{site} reaches this clash."),
            None,
        ),
        Some(Err(e)) => step(
            "public",
            "Public address answers",
            "failing",
            e.clone(),
            Some("check"),
        ),
        None if state == "online" => step(
            "public",
            "Public address answers",
            "todo",
            unchecked(),
            Some("check"),
        ),
        None => step(
            "public",
            "Public address answers",
            "todo",
            "Checked once the tunnel is connected.".into(),
            None,
        ),
    };
    vec![server, proxy, dns, tunnel_step, public]
}

// ── The server side: Caddy in Docker ────────────────────────────────

/// The folder on the server everything is written to, under its home.
pub const SERVER_DIR: &str = "clash-tunnel";

/// The line the setup script ends on when it worked.
pub const SERVER_SETUP_DONE: &str = "clash-setup: done";

/// `remote.ssh_email`, for Let's Encrypt's notices: empty is none. One
/// address of plain characters, since it is written into the Caddyfile.
pub fn ssh_email(raw: &str) -> Result<Option<String>, String> {
    let email = raw.trim();
    if email.is_empty() {
        return Ok(None);
    }
    let ok = email.split_once('@').is_some_and(|(local, host)| {
        !local.is_empty()
            && local.len() <= 64
            && !local.starts_with(['-', '.'])
            && local
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
            && ssh_domain(host).is_ok_and(|h| h == host.to_ascii_lowercase())
    });
    if ok {
        Ok(Some(email.to_string()))
    } else {
        Err(format!("not an email address: `{raw}`"))
    }
}

/// The ports Caddy takes on the server: HTTPS for the page, HTTP for the
/// redirect and the certificate's HTTP challenge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerPorts {
    pub https: u16,
    pub http: u16,
}

impl Default for ServerPorts {
    fn default() -> Self {
        ServerPorts {
            https: 443,
            http: 80,
        }
    }
}

impl ServerPorts {
    /// What taking other ports means, for the checklist; empty on 443 + 80.
    pub fn note(self) -> String {
        if self.https != 443 {
            format!(
                " Port 443 is taken there, so the page will be served on {} (the address \
                 carries the port).",
                self.https
            )
        } else if self.http != 80 {
            " Port 80 is taken there: Caddy gets its certificate over 443 instead.".into()
        } else {
            String::new()
        }
    }
}

/// Where Caddy goes when 443 / 80 are taken, in order.
const HTTPS_PORTS: [u16; 4] = [443, 8443, 9443, 10443];
const HTTP_PORTS: [u16; 4] = [80, 8080, 8880, 10080];

/// The server's system, from the probe: `uname -s` and `/etc/os-release`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerOs {
    /// `Linux`, `Darwin`, `FreeBSD`…
    pub kernel: String,
    /// os-release `ID` (`ubuntu`), checked to `[a-z0-9._-]`; empty if unknown.
    pub id: String,
    /// os-release `ID_LIKE` (`debian`), the same characters.
    pub like: Vec<String>,
    /// os-release `PRETTY_NAME`, for display only: never in a script.
    pub name: String,
}

/// The Linux distributions the setup script is written for: each installs
/// Docker its own way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinuxFamily {
    Debian,
    Fedora,
    Rhel,
    Amazon,
    Alpine,
    Arch,
    Suse,
    /// Linux, but none of the above: Docker must already be there.
    Other,
}

/// The distributions the setup script knows, for the settings' wording.
pub const SUPPORTED_DISTROS: &str =
    "Debian, Ubuntu, Fedora, RHEL, Rocky, Alma, Amazon Linux, Alpine, Arch, openSUSE";

impl LinuxFamily {
    pub fn label(self) -> &'static str {
        match self {
            LinuxFamily::Debian => "Debian / Ubuntu",
            LinuxFamily::Fedora => "Fedora",
            LinuxFamily::Rhel => "RHEL / Rocky / Alma / CentOS",
            LinuxFamily::Amazon => "Amazon Linux",
            LinuxFamily::Alpine => "Alpine",
            LinuxFamily::Arch => "Arch",
            LinuxFamily::Suse => "openSUSE / SLES",
            LinuxFamily::Other => "Linux",
        }
    }

    /// The command that installs Docker here, `$SUDO` in front of each step.
    /// `id` picks Docker's repository on the RHEL family.
    fn docker_install(self, id: &str) -> Option<String> {
        Some(match self {
            LinuxFamily::Debian => {
                "$SUDO apt-get update && $SUDO apt-get install -y docker.io".to_string()
            }
            LinuxFamily::Fedora => "$SUDO dnf install -y moby-engine".to_string(),
            LinuxFamily::Rhel => {
                let repo = if id == "rhel" { "rhel" } else { "centos" };
                format!(
                    "$SUDO dnf install -y dnf-plugins-core && $SUDO dnf config-manager --add-repo \
                     https://download.docker.com/linux/{repo}/docker-ce.repo && $SUDO dnf install \
                     -y docker-ce docker-ce-cli containerd.io"
                )
            }
            LinuxFamily::Amazon => {
                "$SUDO dnf install -y docker || $SUDO yum install -y docker".to_string()
            }
            LinuxFamily::Alpine => "$SUDO apk add docker".to_string(),
            LinuxFamily::Arch => "$SUDO pacman -Sy --noconfirm docker".to_string(),
            LinuxFamily::Suse => "$SUDO zypper --non-interactive install docker".to_string(),
            LinuxFamily::Other => return None,
        })
    }

    /// Start Docker now and at boot: OpenRC on Alpine, systemd elsewhere.
    fn docker_start(self) -> &'static str {
        match self {
            LinuxFamily::Alpine => {
                "$SUDO rc-update add docker default && $SUDO rc-service docker start"
            }
            _ => "$SUDO systemctl enable --now docker",
        }
    }

    /// SELinux labels a bind mount must carry for the container to read it.
    fn mount_label(self) -> &'static str {
        match self {
            LinuxFamily::Fedora | LinuxFamily::Rhel => ",z",
            _ => "",
        }
    }
}

/// The family the setup script is written for; `Err` for a server that is
/// not Linux, which clash does not set up.
pub fn linux_family(os: &ServerOs) -> Result<LinuxFamily, String> {
    if os.kernel != "Linux" {
        let what = if os.kernel.is_empty() {
            "clash could not tell which system it runs".to_string()
        } else {
            format!("this one runs {}", os.kernel)
        };
        return Err(format!(
            "clash sets up Linux servers only: {what}. Choose “I'll set it up myself” to \
             follow the steps on it."
        ));
    }
    let by = |id: &str| match id {
        "debian" | "ubuntu" | "raspbian" | "linuxmint" | "pop" => Some(LinuxFamily::Debian),
        "fedora" => Some(LinuxFamily::Fedora),
        "rhel" | "centos" | "rocky" | "almalinux" | "ol" => Some(LinuxFamily::Rhel),
        "amzn" => Some(LinuxFamily::Amazon),
        "alpine" => Some(LinuxFamily::Alpine),
        "arch" | "manjaro" | "endeavouros" => Some(LinuxFamily::Arch),
        id if id.starts_with("opensuse") || id == "sles" || id == "suse" => Some(LinuxFamily::Suse),
        _ => None,
    };
    // `ID` first: Rocky's `ID_LIKE` names fedora too.
    Ok(by(&os.id)
        .or_else(|| {
            [
                "rhel", "centos", "debian", "ubuntu", "fedora", "arch", "suse",
            ]
            .into_iter()
            .find(|l| os.like.iter().any(|x| x == l))
            .and_then(by)
        })
        .unwrap_or(LinuxFamily::Other))
}

/// What the setup is written for, in words: `Ubuntu 24.04 LTS (Debian /
/// Ubuntu)`.
pub fn server_os_words(os: &ServerOs) -> String {
    match linux_family(os) {
        Ok(f) if os.name.is_empty() => f.label().to_string(),
        Ok(LinuxFamily::Other) => format!("{} (Linux)", os.name),
        Ok(f) => format!("{} ({})", os.name, f.label()),
        Err(_) if os.kernel.is_empty() => "an unknown system".into(),
        Err(_) => os.kernel.clone(),
    }
}

/// One os-release value: unquoted, plain, and short.
fn os_word(raw: &str) -> String {
    raw.trim().trim_matches(['"', '\'']).to_string()
}

fn os_id(raw: &str) -> String {
    let id = os_word(raw).to_ascii_lowercase();
    let ok = !id.is_empty()
        && id.len() <= 32
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if ok {
        id
    } else {
        String::new()
    }
}

/// What the probe found on the server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerProbe {
    /// A shell answered.
    pub there: bool,
    /// clash's Caddyfile serves this domain to the tunnel's port.
    pub proxy: bool,
    /// The ports clash's Caddyfile names, when there is one.
    pub caddy: Option<ServerPorts>,
    /// The TCP ports something listens on; `None`: neither `ss` nor
    /// `netstat` is there to say.
    pub listening: Option<Vec<u16>>,
    pub os: ServerOs,
}

/// The ports the setup serves on. clash's own Caddy keeps the ones it
/// holds; otherwise 443 and 80, or the next free ones. A certificate needs
/// 80 or 443 (Let's Encrypt reaches no other), so both taken is an error.
pub fn choose_server_ports(probe: &ServerProbe, tunnel_port: u16) -> Result<ServerPorts, String> {
    let Some(held) = &probe.listening else {
        return Ok(probe.caddy.unwrap_or_default());
    };
    if let Some(ours) = probe.caddy {
        // Both listening: clash's Caddy is up on them. Otherwise it is not,
        // and they are chosen again like a first setup's.
        if held.contains(&ours.https) && held.contains(&ours.http) {
            return Ok(ours);
        }
    }
    let free = |p: &u16| *p != tunnel_port && !held.contains(p);
    let https = HTTPS_PORTS.iter().copied().find(free);
    let http = HTTP_PORTS.iter().copied().find(free);
    match (https, http) {
        (Some(https), Some(http)) if https == 443 || http == 80 => Ok(ServerPorts { https, http }),
        _ => Err(
            "Ports 80 and 443 are both in use on the server, and a certificate needs one of \
             them: free one (often nginx or apache holds them), or choose “I'll set it up \
             myself” and add your domain to the web server that holds them."
                .into(),
        ),
    }
}

/// `docker-compose.yml`: Caddy on the host's network (the tunnel's port is on
/// the server's loopback, which a bridged container cannot reach), with its
/// certificates kept in `./data`.
pub const SERVER_COMPOSE: &str = "services:
  caddy:
    image: caddy:2-alpine
    network_mode: host
    restart: unless-stopped
    volumes:
      - ./Caddyfile:/etc/caddy/Caddyfile:ro
      - ./data:/data
      - ./config:/config
";

/// The same Caddy without compose, run from the folder holding the Caddyfile.
pub const SERVER_DOCKER_RUN: &str = "docker run -d --name clash-caddy --network host \
     --restart unless-stopped -v $PWD/Caddyfile:/etc/caddy/Caddyfile:ro -v $PWD/data:/data \
     -v $PWD/config:/config caddy:2-alpine";

/// The Caddyfile: the domain, proxied to the tunnel's port, served on
/// `ports`. Caddy gets the certificate itself — over the one challenge its
/// ports allow — and sets `X-Forwarded-For` to the caller's address.
pub fn server_caddyfile(
    domain: &str,
    port: u16,
    email: Option<&str>,
    ports: ServerPorts,
) -> Result<String, String> {
    let domain = ssh_domain(domain)?;
    let port = ssh_remote_port(port.into())?;
    let mut global = String::new();
    if let Some(e) = ssh_email(email.unwrap_or(""))? {
        global.push_str(&format!("\temail {e}\n"));
    }
    if ports.http != 80 {
        global.push_str(&format!("\thttp_port {}\n", ports.http));
    }
    if ports.https != 443 {
        global.push_str(&format!("\thttps_port {}\n", ports.https));
    }
    // Let's Encrypt calls on 80 (HTTP) and 443 (TLS-ALPN) only.
    let challenge = match (ports.http == 80, ports.https == 443) {
        (false, _) => Some("disable_http_challenge"),
        (true, false) => Some("disable_tlsalpn_challenge"),
        (true, true) => None,
    };
    if let Some(off) = challenge {
        global.push_str(&format!("\tcert_issuer acme {{\n\t\t{off}\n\t}}\n"));
    }
    let global = if global.is_empty() {
        global
    } else {
        format!("{{\n{global}}}\n\n")
    };
    Ok(format!(
        "{global}{domain} {{\n\treverse_proxy 127.0.0.1:{port}\n}}\n"
    ))
}

/// The script "Set up my server" runs there, written for the server's
/// distribution: Docker (installed with the user's OK when missing, by the
/// distribution's own package manager), Caddy in it serving `ports`, and
/// those ports opened in ufw or firewalld when one is on (asked too). It
/// writes `~/clash-tunnel/` and nothing else of its own, and can be run
/// again. Every value in it went through its validator, and nothing the
/// server said reaches it but the os-release `ID` it checks again; the
/// Caddyfile rides a quoted here-document.
pub fn server_setup_script(
    domain: &str,
    port: u16,
    email: Option<&str>,
    ports: ServerPorts,
    os: &ServerOs,
) -> Result<String, String> {
    let family = linux_family(os)?;
    let caddyfile = server_caddyfile(domain, port, email, ports)?;
    let domain = ssh_domain(domain)?;
    let site = site_url(&domain, ports.https);
    let id = os_id(&os.id);
    // Run elsewhere than where clash looked, it stops rather than guess.
    let same_system = if id.is_empty() {
        String::new()
    } else {
        format!(
            "[ \"${{ID:-}}\" = \"{id}\" ] || die \"This script was written for {label} ({id}), but this server is ${{ID:-unknown}}. Press “Check now” in clash, then set it up again.\"\n",
            label = family.label()
        )
    };
    let install = match family.docker_install(&id) {
        Some(cmd) => format!(
            "  ask \"Docker is not installed. Install it now with: {shown}?\" || die \"Install Docker, then run this again.\"\n  {cmd}\n",
            shown = cmd.replace("$SUDO ", "sudo ")
        ),
        None => "  die \"Docker is not installed. Install it for this distribution (https://docs.docker.com/engine/install/), then run this again.\"\n".to_string(),
    };
    let label = family.mount_label();
    let cloud = if ports.https == 443 {
        String::new()
    } else {
        format!(
            "say \"if your provider has its own firewall (a security group), open {https}/tcp there too\"\n",
            https = ports.https
        )
    };
    Ok(format!(
        r#"#!/bin/sh
# clash: serve {site} from this server with Caddy in Docker.
# Written for {family} — Linux only. Writes ~/{dir}/; installs Docker and
# opens ports {http} and {https} in the firewall only if you say yes. Safe to run again.
set -eu
say() {{ printf 'clash-setup: %s\n' "$*"; }}
die() {{ say "$*"; exit 1; }}
ask() {{ printf 'clash-setup: %s [y/N] ' "$1"; read -r yes; case "$yes" in y|Y|yes|Yes) return 0 ;; esac; return 1; }}

[ "$(uname -s)" = Linux ] || die "This script is for Linux servers only."
ID=""
[ -r /etc/os-release ] && ID="$(sed -n 's/^ID=//p' /etc/os-release | tr -d '"' | head -n 1)"
{same_system}SUDO=""
[ "$(id -u)" = 0 ] || SUDO="sudo"

if ! command -v docker >/dev/null 2>&1; then
{install}fi
DOCKER="docker"
if ! docker info >/dev/null 2>&1; then
  DOCKER="$SUDO docker"
  $DOCKER info >/dev/null 2>&1 || {{ {start} >/dev/null 2>&1 || true; }}
  $DOCKER info >/dev/null 2>&1 || die "Docker is installed but not running, or this user may not use it."
fi

DIR="$HOME/{dir}"
mkdir -p "$DIR/data" "$DIR/config"
cd "$DIR"

held() {{
  if command -v ss >/dev/null 2>&1; then ss -ltnH "sport = :$1" 2>/dev/null | head -n 1
  else netstat -ltn 2>/dev/null | awk -v p=":$1" '$4 ~ p"$"' | head -n 1; fi
}}
# clash's Caddy, or the one an older clash started with compose.
OURS="$($DOCKER ps -q -f name='^clash-caddy$' -f name='^clash-tunnel-caddy-1$' 2>/dev/null || true)"
if [ -z "$OURS" ]; then
  for port in {http} {https}; do
    busy="$(held "$port" || true)"
    [ -z "$busy" ] || die "Port $port is in use on this server now: $busy. Press “Check now” in clash, which picks free ports, then set it up again."
  done
fi

cat > Caddyfile <<'CLASH_EOF'
{caddyfile}CLASH_EOF

if command -v ufw >/dev/null 2>&1 && $SUDO ufw status 2>/dev/null | grep -q "Status: active"; then
  if ask "ufw is on. Open ports {http} and {https}/tcp for Caddy?"; then
    $SUDO ufw allow {http}/tcp >/dev/null && $SUDO ufw allow {https}/tcp >/dev/null
    say "ufw: opened {http} and {https}/tcp"
  fi
elif command -v firewall-cmd >/dev/null 2>&1 && $SUDO firewall-cmd --state >/dev/null 2>&1; then
  if ask "firewalld is on. Open ports {http} and {https}/tcp for Caddy?"; then
    $SUDO firewall-cmd --permanent --add-port={http}/tcp --add-port={https}/tcp >/dev/null
    $SUDO firewall-cmd --reload >/dev/null
    say "firewalld: opened {http} and {https}/tcp"
  fi
fi

$DOCKER rm -f clash-caddy clash-tunnel-caddy-1 >/dev/null 2>&1 || true
rm -f docker-compose.yml
$DOCKER run -d --name clash-caddy --network host --restart unless-stopped \
  -v "$DIR/Caddyfile:/etc/caddy/Caddyfile:ro{label}" -v "$DIR/data:/data{label_rw}" \
  -v "$DIR/config:/config{label_rw}" caddy:2-alpine >/dev/null
sleep 3
[ -n "$($DOCKER ps -q -f name='^clash-caddy$')" ] || {{ $DOCKER logs --tail 20 clash-caddy 2>&1 || true; die "Caddy did not start: its log is above."; }}
{cloud}say "done: {site} -> 127.0.0.1:{port}"
"#,
        family = family.label(),
        dir = SERVER_DIR,
        http = ports.http,
        https = ports.https,
        start = family.docker_start(),
        label_rw = if label.is_empty() { "" } else { ":z" },
    ))
}

/// The one command clash asks the server over ssh: is it there, which
/// system it runs, does its Caddyfile serve this domain to this port, which
/// ports that Caddyfile names, and what listens on the server. Run by `sh`
/// whatever the login shell. Read by [`parse_server_probe`].
pub fn server_probe_command(domain: &str, port: u16) -> Result<String, String> {
    let domain = ssh_domain(domain)?;
    let port = ssh_remote_port(port.into())?;
    let script = format!(
        "echo clash-probe; echo \"clash-kernel $(uname -s)\"; \
         grep -E '^(ID|ID_LIKE|PRETTY_NAME)=' /etc/os-release 2>/dev/null | sed 's/^/clash-os /'; \
         f=\"$HOME/{SERVER_DIR}/Caddyfile\"; \
         grep -qsF '{domain} {{' \"$f\" && grep -qsF 'reverse_proxy 127.0.0.1:{port}' \"$f\" \
         && echo clash-proxy; \
         [ -f \"$f\" ] && echo \"clash-caddy https=$(sed -n 's/^[[:space:]]*https_port[[:space:]]*//p' \"$f\" | head -n 1) \
         http=$(sed -n 's/^[[:space:]]*http_port[[:space:]]*//p' \"$f\" | head -n 1)\"; \
         if command -v ss >/dev/null 2>&1; then echo clash-listen-known; \
         ss -ltn 2>/dev/null | awk '{{print \"clash-listen \" $4}}'; \
         elif command -v netstat >/dev/null 2>&1; then echo clash-listen-known; \
         netstat -ltn 2>/dev/null | awk '{{print \"clash-listen \" $4}}'; fi; true"
    );
    Ok(format!("sh -c {}", sh_quote(&script)))
}

/// What the probe's stdout says.
pub fn parse_server_probe(stdout: &str) -> ServerProbe {
    let lines: Vec<&str> = stdout.lines().map(str::trim).collect();
    let has = |word: &str| lines.contains(&word);
    let caddy = lines
        .iter()
        .find_map(|l| l.strip_prefix("clash-caddy "))
        .map(|rest| {
            let field = |key: &str, default: u16| {
                rest.split_whitespace()
                    .find_map(|kv| kv.strip_prefix(key))
                    .and_then(|v| v.parse::<u16>().ok())
                    .unwrap_or(default)
            };
            ServerPorts {
                https: field("https=", 443),
                http: field("http=", 80),
            }
        });
    // `0.0.0.0:80`, `[::]:443`, `*:8080`: the port is after the last `:`.
    let listening = has("clash-listen-known").then(|| {
        let mut ports: Vec<u16> = lines
            .iter()
            .filter_map(|l| l.strip_prefix("clash-listen "))
            .filter_map(|addr| addr.rsplit(':').next()?.parse().ok())
            .collect();
        ports.sort_unstable();
        ports.dedup();
        ports
    });
    let os_value = |key: &str| {
        lines
            .iter()
            .filter_map(|l| l.strip_prefix("clash-os "))
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or("")
    };
    let os = ServerOs {
        kernel: lines
            .iter()
            .find_map(|l| l.strip_prefix("clash-kernel "))
            .map(|k| {
                os_word(k)
                    .chars()
                    .filter(char::is_ascii_alphanumeric)
                    .take(32)
                    .collect()
            })
            .unwrap_or_default(),
        id: os_id(os_value("ID")),
        like: os_word(os_value("ID_LIKE"))
            .split_whitespace()
            .map(os_id)
            .filter(|l| !l.is_empty())
            .collect(),
        name: os_word(os_value("PRETTY_NAME"))
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect(),
    };
    ServerProbe {
        there: has("clash-probe"),
        proxy: has("clash-proxy"),
        caddy,
        listening,
        os,
    }
}

/// A path or word in single quotes for `sh`.
fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The local script the setup terminal runs: one ssh that writes the server
/// script there and runs it with a terminal (so `sudo` can ask for a
/// password, and a password login is asked once), then waits for Enter so
/// its last lines stay readable. The script rides base64 in the command.
pub fn setup_terminal_script(ssh: &str, host: &str, script: &str) -> Result<String, String> {
    use base64::Engine as _;
    let host = ssh_host(host)?;
    let ssh = sh_quote(ssh);
    let b64 = base64::engine::general_purpose::STANDARD.encode(script);
    Ok(format!(
        "#!/bin/sh\n\
         echo \"Setting up {host} — the script is the one clash showed you.\"\n\
         {ssh} -t -- {host} 'mkdir -p \"$HOME/{SERVER_DIR}\" && printf %s {b64} | base64 -d > \"$HOME/{SERVER_DIR}/setup.sh\" && sh \"$HOME/{SERVER_DIR}/setup.sh\"'\n\
         echo\n\
         printf 'Press Enter to close this tab. '\n\
         read _\n"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ngrok_forwards_to_where_the_server_listens() {
        let up = |s: &str| ngrok_upstream(&s.parse().unwrap());
        assert_eq!(up("127.0.0.1:7878"), "127.0.0.1:7878");
        assert_eq!(up("0.0.0.0:7878"), "127.0.0.1:7878");
        assert_eq!(up("100.101.102.103:7878"), "100.101.102.103:7878");
        assert_eq!(up("[::]:7878"), "[::1]:7878");
        assert_eq!(up("[::1]:9"), "[::1]:9");
    }

    #[test]
    fn a_domain_is_a_host_and_nothing_else() {
        let ok = |s: &str| ngrok_domain(s).unwrap();
        assert_eq!(ok(""), None);
        assert_eq!(
            ok("me.ngrok-free.app").as_deref(),
            Some("https://me.ngrok-free.app")
        );
        assert_eq!(
            ok(" https://Me.ngrok-free.app/ ").as_deref(),
            Some("https://me.ngrok-free.app")
        );
        for bad in [
            "me",
            "https://me.ngrok-free.app/remote",
            "me.ngrok-free.app?x=1",
            "user@me.ngrok-free.app",
            "-me.ngrok.app",
            "me.ngrok.app.",
            "me ngrok.app",
            "me.ngrok.app --log=/tmp/x",
        ] {
            assert!(ngrok_domain(bad).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn the_command_line_turns_the_inspector_off_and_logs_json() {
        let args = ngrok_args("127.0.0.1:7878", None, &[]);
        assert_eq!(args[..2], ["http", "127.0.0.1:7878"]);
        assert!(args.contains(&"--inspect=false".to_string()));
        assert!(args.windows(2).any(|w| w == ["--log-format", "json"]));
        assert!(!args.contains(&"--url".to_string()));
        assert!(!args.contains(&"--config".to_string()));
        let configs = ["/u/ngrok.yml".to_string(), "/c/overlay.yml".to_string()];
        let args = ngrok_args(
            "127.0.0.1:7878",
            Some("https://me.ngrok-free.app"),
            &configs,
        );
        assert!(args
            .windows(2)
            .any(|w| w == ["--url", "https://me.ngrok-free.app"]));
        let at = |c: &str| args.windows(2).position(|w| w == ["--config", c]).unwrap();
        assert!(
            at("/u/ngrok.yml") < at("/c/overlay.yml"),
            "the overlay merges last"
        );
        assert!(NGROK_OVERLAY.contains("web_addr: false"));
    }

    // Lines as ngrok 3.39 writes them.
    const STARTED: &str = r#"{"t":"2026-12-02T22:16:05+0100","lvl":"info","msg":"started tunnel","obj":"tunnels","name":"command_line","addr":{"Scheme":"http","Host":"127.0.0.1:1"},"url":"https://ab12-34.ngrok-free.app"}"#;
    const NO_TOKEN: &str = r#"{"t":"2026-12-02T22:15:52+0100","lvl":"crit","msg":"command failed","err":"authentication failed: This ngrok session is not authenticated. ngrok requires an account and a valid credential to start a session.\n\nSign up for an account: https://dashboard.ngrok.com/signup\nGet your credential: https://dashboard.ngrok.com/get-started/your-authtoken\r\n\r\nERR_NGROK_4018\r\n"}"#;
    const RECONNECT: &str = r#"{"t":"2026-12-02T22:15:52+0100","lvl":"eror","msg":"failed to reconnect session","obj":"tunnels.session","err":"dial tcp: lookup connect.ngrok-agent.com: no such host"}"#;

    #[test]
    fn the_log_says_when_the_tunnel_is_up_and_why_it_failed() {
        assert_eq!(
            parse_ngrok_line(STARTED),
            NgrokEvent::Online("https://ab12-34.ngrok-free.app".into())
        );
        match parse_ngrok_line(NO_TOKEN) {
            NgrokEvent::Failed(m) => {
                assert!(m.contains("no authtoken"), "{m}");
                assert!(m.ends_with("(ERR_NGROK_4018)"), "{m}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            parse_ngrok_line(RECONNECT),
            NgrokEvent::Reconnecting(
                "dial tcp: lookup connect.ngrok-agent.com: no such host".into()
            )
        );
        let session =
            r#"{"lvl":"info","msg":"client session established","obj":"tunnels.session"}"#;
        assert_eq!(parse_ngrok_line(session), NgrokEvent::Connected);
        let info = r#"{"lvl":"info","msg":"open config file","path":"/x/ngrok.yml","err":null}"#;
        assert_eq!(parse_ngrok_line(info), NgrokEvent::Other);
        assert_eq!(
            parse_ngrok_line("ERROR:  ERR_NGROK_4018"),
            NgrokEvent::Other
        );
        // A plain-http url is never taken as the page's address.
        let http = STARTED.replace("https://", "http://");
        assert_eq!(parse_ngrok_line(&http), NgrokEvent::Other);
    }

    #[test]
    fn an_unknown_error_keeps_ngroks_first_line_and_code() {
        let m = ngrok_error("something broke\nmore\r\n\r\nERR_NGROK_9999\r\n");
        assert_eq!(m, "something broke (ERR_NGROK_9999)");
        assert_eq!(ngrok_error(""), "ngrok failed");
        assert!(ngrok_error("x ERR_NGROK_108").contains("already has an agent"));
    }

    // ── ssh ─────────────────────────────────────────────────────────

    #[test]
    fn an_ssh_destination_is_never_an_option_or_shell_syntax() {
        assert_eq!(
            ssh_host(" me@vps.example.com ").unwrap(),
            "me@vps.example.com"
        );
        assert_eq!(ssh_host("my_vps").unwrap(), "my_vps");
        for bad in [
            "",
            "-oProxyCommand=x",
            "me@host; rm -rf /",
            "host name",
            "a@b@c",
            "host:22",
            "$(id)",
            "host'",
            "@host",
            "me@",
        ] {
            assert!(ssh_host(bad).is_err(), "{bad:?} should be refused");
        }
    }

    #[test]
    fn a_domain_is_a_plain_hostname() {
        assert_eq!(
            ssh_domain("Clash.Example.com").unwrap(),
            "clash.example.com"
        );
        assert_eq!(
            ssh_domain("https://clash.example.com/").unwrap(),
            "clash.example.com"
        );
        for bad in [
            "",
            "localhost",
            "clash.example.com/remote",
            "clash.example.com:8443",
            "-x.example.com",
            "x-.example.com",
            "a..b",
            "clash.example.com; id",
            "clash.example.com {",
            "1.2.3.4",
            "http://clash.example.com",
            "clash example.com",
        ] {
            assert!(ssh_domain(bad).is_err(), "{bad:?} should be refused");
        }
        assert_eq!(
            domain_of_public_url("https://clash.example.com").as_deref(),
            Some("clash.example.com")
        );
        assert_eq!(domain_of_public_url("https://clash.example.com/x"), None);
        assert_eq!(
            domain_of_public_url("https://clash.example.com:8443").as_deref(),
            Some("clash.example.com")
        );
        assert_eq!(
            https_port_of_public_url("https://clash.example.com:8443"),
            8443
        );
        assert_eq!(https_port_of_public_url("https://clash.example.com"), 443);
        assert_eq!(domain_of_public_url("https://clash.example.com:0"), None);
        assert_eq!(domain_of_public_url("https://clash.example.com:x"), None);
        assert_eq!(
            site_url("clash.example.com", 443),
            "https://clash.example.com"
        );
        assert_eq!(
            site_url("clash.example.com", 8443),
            "https://clash.example.com:8443"
        );
        assert_eq!(domain_of_public_url("http://clash.example.com"), None);
        assert_eq!(domain_of_public_url(""), None);
        assert!(ssh_remote_port(7878).is_ok());
        assert!(ssh_remote_port(80).is_err());
        assert!(ssh_remote_port(70000).is_err());
    }

    #[test]
    fn a_password_lifts_batch_mode_for_one_prompt() {
        let args = ssh_args("me@vps", 7878, "127.0.0.1:7878", SshLogin::Password);
        assert!(!args.iter().any(|a| a.starts_with("BatchMode")), "{args:?}");
        assert!(args
            .windows(2)
            .any(|w| w == ["-o", "NumberOfPasswordPrompts=1"]));
    }

    /// A refusal that lists a password method asks the user for one; a
    /// key-only server never does.
    #[test]
    fn a_server_that_takes_a_password_gets_asked_for_one() {
        let denied = lines("me@vps: Permission denied (publickey,password).");
        let f = classify_ssh_exit(&denied, "me@vps", false, SshLogin::Key);
        assert!(f.fatal && f.password, "{f:?}");
        assert!(f.message.contains("wants a password"), "{f:?}");
        let f = classify_ssh_exit(&denied, "me@vps", false, SshLogin::Password);
        assert!(f.fatal && f.password, "{f:?}");
        assert!(f.message.contains("refused the password"), "{f:?}");
        let kbd = lines("me@vps: Permission denied (publickey,keyboard-interactive).");
        assert!(classify_ssh_exit(&kbd, "me@vps", false, SshLogin::Key).password);

        let key_only = lines("me@vps: Permission denied (publickey).");
        let f = classify_ssh_exit(&key_only, "me@vps", false, SshLogin::Key);
        assert!(
            !f.password && f.message.contains("refused your key"),
            "{f:?}"
        );
        let f = classify_ssh_exit(&key_only, "me@vps", false, SshLogin::Password);
        assert!(!f.password, "{f:?}");
        assert!(
            f.message
                .contains("takes no password (it allows publickey)"),
            "{f:?}"
        );
        // Nothing listed: a key login is not offered a password.
        let many = lines("Received disconnect from 1.2.3.4: Too many authentication failures");
        assert!(!classify_ssh_exit(&many, "vps", false, SshLogin::Key).password);
        assert!(
            !classify_ssh_exit(&lines("Connection refused"), "vps", false, SshLogin::Key).password
        );
    }

    #[test]
    fn the_ssh_command_line_never_prompts_and_binds_loopback() {
        let args = ssh_args("me@vps", 7878, "127.0.0.1:7878", SshLogin::Key);
        for opt in [
            "BatchMode=yes",
            "ExitOnForwardFailure=yes",
            "ServerAliveInterval=15",
            "ServerAliveCountMax=3",
            "ConnectTimeout=10",
        ] {
            assert!(args.windows(2).any(|w| w == ["-o", opt]), "{opt}");
        }
        assert!(args.contains(&"-N".to_string()));
        assert!(args
            .windows(2)
            .any(|w| w == ["-R", "127.0.0.1:7878:127.0.0.1:7878"]));
        assert_eq!(
            args[args.len() - 2..],
            ["--", "me@vps"],
            "the host comes last"
        );
        let up = |s: &str| loopback_upstream(&s.parse().unwrap());
        assert_eq!(up("127.0.0.1:7878").unwrap(), "127.0.0.1:7878");
        assert_eq!(up("0.0.0.0:7000").unwrap(), "127.0.0.1:7000");
        assert!(up("100.101.102.103:7878")
            .unwrap_err()
            .contains("127.0.0.1:7878"));
    }

    #[test]
    fn a_loopback_tunnel_moves_the_server_to_loopback() {
        let at = |s: &str| s.parse::<SocketAddr>().unwrap();
        let (addr, why) = server_addr(at("100.101.102.103:7878"), "tailscale");
        assert_eq!(addr, at("127.0.0.1:7878"));
        assert!(why
            .unwrap()
            .contains("the Tailscale tunnel forwards to this computer's loopback"));
        assert_eq!(
            server_addr(at("192.168.1.5:7000"), "ssh").0,
            at("127.0.0.1:7000")
        );
        // Already reachable there, or a tunnel that reaches any address.
        for (bind, tunnel) in [
            ("127.0.0.1:7878", "tailscale"),
            ("0.0.0.0:7878", "ssh"),
            ("100.101.102.103:7878", "ngrok"),
            ("100.101.102.103:7878", ""),
        ] {
            assert_eq!(
                server_addr(at(bind), tunnel),
                (at(bind), None),
                "{bind} {tunnel}"
            );
        }
    }

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn ssh_stderr_says_when_the_forward_is_up() {
        assert!(ssh_line_is_online(
            "debug1: remote forward success for: listen 127.0.0.1:7878, connect 127.0.0.1:7878"
        ));
        assert!(ssh_line_is_online(
            "debug1: forwarding_success: All expected forwarding replies received"
        ));
        assert!(!ssh_line_is_online(
            "debug1: Authenticated to vps ([1.2.3.4]:22)."
        ));
    }

    #[test]
    fn ssh_failures_that_cannot_fix_themselves_stop() {
        let denied = lines(
            "debug1: Next authentication method: publickey\nme@vps: Permission denied (publickey).",
        );
        let f = classify_ssh_exit(&denied, "me@vps", true, SshLogin::Key);
        assert!(f.fatal && f.message.contains("refused your key"), "{f:?}");
        let key = lines("Host key verification failed.");
        assert!(classify_ssh_exit(&key, "vps", true, SshLogin::Key).fatal);
        let option = lines("command-line: line 0: Bad configuration option: nope");
        assert!(classify_ssh_exit(&option, "vps", false, SshLogin::Key).fatal);
    }

    #[test]
    fn a_dropped_tunnel_reconnects_but_a_first_failure_of_the_same_kind_stops() {
        let dns = lines(
            "ssh: Could not resolve hostname vps: nodename nor servname provided, or not known",
        );
        assert!(
            classify_ssh_exit(&dns, "vps", false, SshLogin::Key).fatal,
            "a wrong name"
        );
        assert!(
            !classify_ssh_exit(&dns, "vps", true, SshLogin::Key).fatal,
            "a laptop offline"
        );
        let port = lines("Warning: remote port forwarding failed for listen port 7878");
        let first = classify_ssh_exit(&port, "vps", false, SshLogin::Key);
        assert!(
            first.fatal && first.message.contains("another tunnel"),
            "{first:?}"
        );
        assert!(
            !classify_ssh_exit(&port, "vps", true, SshLogin::Key).fatal,
            "the dropped session's port"
        );
        for transient in [
            "ssh: connect to host vps port 22: Connection refused",
            "ssh: connect to host vps port 22: Operation timed out",
            "Timeout, server vps not responding.",
            "client_loop: send disconnect: Broken pipe",
            "Connection to vps closed by remote host.",
        ] {
            let f = classify_ssh_exit(&lines(transient), "vps", false, SshLogin::Key);
            assert!(!f.fatal, "{transient}");
            assert_eq!(f.message, transient);
        }
        let silent = classify_ssh_exit(
            &lines("debug1: Exit status -1"),
            "vps",
            false,
            SshLogin::Key,
        );
        assert_eq!(
            (silent.fatal, silent.message.as_str()),
            (false, "ssh exited")
        );
    }

    #[test]
    fn reconnects_back_off_to_a_minute() {
        let delays: Vec<u64> = (0..8).map(ssh_backoff_secs).collect();
        assert_eq!(delays, [2, 4, 8, 16, 32, 60, 60, 60]);
    }

    #[test]
    fn dns_says_what_to_point_where() {
        let ips = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let d = "clash.example.com";
        assert_eq!(
            dns_verdict(d, &ips(&["1.2.3.4"]), &ips(&["1.2.3.4"])),
            DnsVerdict::Match
        );
        assert_eq!(
            dns_verdict(
                d,
                &ips(&["9.9.9.9", "1.2.3.4"]),
                &ips(&["1.2.3.4", "2001:db8::1"])
            ),
            DnsVerdict::Match
        );
        match dns_verdict(d, &[], &ips(&["1.2.3.4"])) {
            DnsVerdict::Mismatch(m) => {
                assert!(
                    m.starts_with("Point clash.example.com at 1.2.3.4 (A record"),
                    "{m}"
                );
                assert!(m.contains("does not resolve yet"), "{m}");
            }
            other => panic!("{other:?}"),
        }
        match dns_verdict(d, &ips(&["5.6.7.8"]), &ips(&["2001:db8::1"])) {
            DnsVerdict::Mismatch(m) => assert!(m.contains("AAAA") && m.contains("5.6.7.8"), "{m}"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            dns_verdict(d, &ips(&["1.2.3.4"]), &[]),
            DnsVerdict::Unknown(_)
        ));
        assert_eq!(
            ssh_config_hostname("user me\nhostname vps.example.com\nport 22\n").as_deref(),
            Some("vps.example.com")
        );
        assert_eq!(ssh_config_hostname("user me\n"), None);
    }

    #[test]
    fn only_clashs_own_refusal_counts_as_an_answer() {
        assert!(public_answer(401, "pairing token required", 443).is_ok());
        assert!(public_answer(401, "Unauthorized", 443).is_err());
        assert!(public_answer(200, "<html>welcome to nginx", 443)
            .unwrap_err()
            .contains("not clash"));
        assert!(public_answer(502, "", 443).unwrap_err().contains("tunnel"));
        assert!(public_answer(0, "", 443).unwrap_err().contains("no answer"));
        assert!(public_answer(0, "", 8443)
            .unwrap_err()
            .contains("no answer on port 8443: open it in the server's firewall"));
    }

    #[test]
    fn the_setup_checklist_ticks_itself_and_names_one_fix_per_step() {
        let states = |steps: &[SetupStep]| steps.iter().map(|s| s.state).collect::<Vec<_>>();
        let fixes = |steps: &[SetupStep]| steps.iter().map(|s| s.fix).collect::<Vec<_>>();
        let fresh = ssh_setup_steps("", "", 443, false, &SshChecks::default(), ("off", ""));
        assert_eq!(
            fresh.iter().map(|s| s.id).collect::<Vec<_>>(),
            ["server", "proxy", "dns", "tunnel", "public"]
        );
        assert_eq!(states(&fresh), ["todo"; 5]);
        assert_eq!(fixes(&fresh), [None, None, None, Some("turn-on"), None]);

        let mid = SshChecks {
            server: Some(Ok(())),
            proxy: Some(false),
            dns: Some(DnsVerdict::Mismatch("Point x at 1.2.3.4".into())),
            public: None,
            ..SshChecks::default()
        };
        let steps = ssh_setup_steps("vps", "clash.example.com", 443, false, &mid, ("off", ""));
        assert_eq!(
            states(&steps),
            ["done", "failing", "failing", "todo", "todo"]
        );
        assert_eq!(
            fixes(&steps),
            [None, Some("setup"), Some("check"), Some("turn-on"), None]
        );
        assert_eq!(steps[2].detail, "Point x at 1.2.3.4");

        let done = SshChecks {
            server: Some(Ok(())),
            proxy: Some(true),
            dns: Some(DnsVerdict::Match),
            public: Some(Ok(())),
            ..SshChecks::default()
        };
        let steps = ssh_setup_steps(
            "vps",
            "clash.example.com",
            443,
            false,
            &done,
            ("online", ""),
        );
        assert_eq!(states(&steps), ["done"; 5]);
        assert!(steps.iter().all(|s| s.fix.is_none()));

        let dropped = ssh_setup_steps(
            "vps",
            "clash.example.com",
            443,
            false,
            &done,
            ("reconnecting", "retrying in 8 s: Broken pipe"),
        );
        assert_eq!(dropped[3].state, "failing");
        assert_eq!(dropped[3].fix, Some("retry"));
        assert_eq!(dropped[3].detail, "retrying in 8 s: Broken pipe");

        // Manual: the proxy is judged from outside.
        let manual = |public| {
            let c = SshChecks {
                server: Some(Ok(())),
                proxy: None,
                dns: None,
                public,
                ..SshChecks::default()
            };
            ssh_setup_steps("vps", "clash.example.com", 443, true, &c, ("online", ""))[1].clone()
        };
        assert_eq!((manual(None).state, manual(None).fix), ("todo", None));
        assert_eq!(manual(Some(Ok(()))).state, "done");
        let other = manual(Some(public_answer(200, "nginx", 443)));
        assert_eq!((other.state, other.fix), ("failing", Some("check")));
        assert_eq!(
            manual(Some(public_answer(502, "", 443))).state,
            "todo",
            "may only be the tunnel"
        );

        let unreachable = SshChecks {
            server: Some(Err("the server refused your key".into())),
            ..SshChecks::default()
        };
        let steps = ssh_setup_steps(
            "vps",
            "clash.example.com",
            443,
            false,
            &unreachable,
            ("off", ""),
        );
        assert_eq!(steps[0].state, "failing");
        assert_eq!(steps[0].fix, Some("check"));
        assert_eq!(steps[1].fix, None, "the proxy waits for the server");

        let password = SshChecks {
            server: Some(Err("`vps` wants a password".into())),
            wants_password: true,
            ..SshChecks::default()
        };
        let steps = ssh_setup_steps(
            "vps",
            "clash.example.com",
            443,
            false,
            &password,
            ("off", ""),
        );
        assert_eq!(steps[0].fix, Some("password"));

        // Another port: the checklist says so, and names the address with it.
        let moved = SshChecks {
            server: Some(Ok(())),
            proxy: Some(false),
            ports: Some(Ok(ServerPorts {
                https: 8443,
                http: 80,
            })),
            ..SshChecks::default()
        };
        let steps = ssh_setup_steps(
            "vps",
            "clash.example.com",
            8443,
            false,
            &moved,
            ("online", ""),
        );
        assert!(
            steps[1].detail.contains("served on 8443"),
            "{}",
            steps[1].detail
        );
        assert_eq!(steps[1].fix, Some("setup"));
        let blocked = SshChecks {
            ports: Some(Err("Ports 80 and 443 are both in use".into())),
            ..moved.clone()
        };
        let steps = ssh_setup_steps(
            "vps",
            "clash.example.com",
            443,
            false,
            &blocked,
            ("off", ""),
        );
        assert_eq!((steps[1].state, steps[1].fix), ("failing", Some("check")));
        let up = SshChecks {
            proxy: Some(true),
            public: Some(Ok(())),
            ..moved
        };
        let steps = ssh_setup_steps("vps", "clash.example.com", 8443, false, &up, ("online", ""));
        assert_eq!(
            steps[4].detail,
            "https://clash.example.com:8443 reaches this clash."
        );
    }

    #[test]
    fn taken_ports_move_the_page_to_free_ones() {
        let probe = |listening: Option<&[u16]>, caddy| ServerProbe {
            there: true,
            proxy: false,
            caddy,
            listening: listening.map(<[u16]>::to_vec),
            os: ServerOs::default(),
        };
        let pick = |p: &ServerProbe| choose_server_ports(p, 7878);
        let ok = |https, http| Ok(ServerPorts { https, http });
        assert_eq!(pick(&probe(Some(&[22, 7878]), None)), ok(443, 80));
        assert_eq!(pick(&probe(Some(&[22, 443]), None)), ok(8443, 80));
        assert_eq!(pick(&probe(Some(&[80]), None)), ok(443, 8080));
        assert_eq!(pick(&probe(Some(&[443, 8443]), None)), ok(9443, 80));
        assert!(pick(&probe(Some(&[80, 443]), None))
            .unwrap_err()
            .contains("both in use"));
        // The tunnel's own port is never offered to Caddy.
        assert_eq!(
            choose_server_ports(&probe(Some(&[443]), None), 8443),
            ok(9443, 80)
        );
        // clash's Caddy up on its ports keeps them; down, they are chosen again.
        let ours = Some(ServerPorts {
            https: 8443,
            http: 80,
        });
        assert_eq!(pick(&probe(Some(&[80, 443, 8443]), ours)), ok(8443, 80));
        assert_eq!(pick(&probe(Some(&[22]), ours)), ok(443, 80));
        // Nothing says what listens: what the Caddyfile names, else the defaults.
        assert_eq!(pick(&probe(None, ours)), ok(8443, 80));
        assert_eq!(pick(&probe(None, None)), ok(443, 80));
        assert_eq!(ServerPorts::default().note(), "");
    }

    // ── the server side ─────────────────────────────────────────────

    #[test]
    fn the_caddyfile_proxies_the_domain_to_the_tunnel_port() {
        let std = ServerPorts::default();
        assert_eq!(
            server_caddyfile("Clash.Example.com", 7878, None, std).unwrap(),
            "clash.example.com {\n\treverse_proxy 127.0.0.1:7878\n}\n"
        );
        let with =
            server_caddyfile("clash.example.com", 9000, Some("ops@example.com"), std).unwrap();
        assert!(
            with.starts_with("{\n\temail ops@example.com\n}\n\nclash.example.com {"),
            "{with}"
        );
        assert!(with.contains("reverse_proxy 127.0.0.1:9000"));
        // 443 taken: HTTPS elsewhere, and only the HTTP challenge can work.
        let moved = server_caddyfile(
            "clash.example.com",
            7878,
            None,
            ServerPorts {
                https: 8443,
                http: 80,
            },
        )
        .unwrap();
        assert_eq!(
            moved,
            "{\n\thttps_port 8443\n\tcert_issuer acme {\n\t\tdisable_tlsalpn_challenge\n\t}\n}\n\n\
             clash.example.com {\n\treverse_proxy 127.0.0.1:7878\n}\n"
        );
        // 80 taken: HTTP elsewhere, and only the TLS-ALPN challenge can work.
        let moved = server_caddyfile(
            "clash.example.com",
            7878,
            Some("ops@example.com"),
            ServerPorts {
                https: 443,
                http: 8080,
            },
        )
        .unwrap();
        assert!(moved.starts_with("{\n\temail ops@example.com\n\thttp_port 8080\n\tcert_issuer acme {\n\t\tdisable_http_challenge\n"), "{moved}");
        assert!(SERVER_COMPOSE.contains("image: caddy:2-alpine"));
        assert!(SERVER_COMPOSE.contains("network_mode: host"));
        assert!(SERVER_COMPOSE.contains("restart: unless-stopped"));
        assert!(
            SERVER_DOCKER_RUN.contains("--network host")
                && SERVER_DOCKER_RUN.ends_with("caddy:2-alpine")
        );
        for mount in [
            "./Caddyfile:/etc/caddy/Caddyfile:ro",
            "./data:/data",
            "./config:/config",
        ] {
            assert!(SERVER_COMPOSE.contains(mount), "{mount}");
        }
    }

    #[test]
    fn an_email_is_optional_and_plain() {
        assert_eq!(ssh_email("  ").unwrap(), None);
        assert_eq!(
            ssh_email("ops+tls@example.com").unwrap().as_deref(),
            Some("ops+tls@example.com")
        );
        for bad in [
            "ops",
            "ops@localhost",
            "ops@example.com }\nimport /etc/passwd",
            "a b@example.com",
            "-x@example.com",
            "ops@example.com; id",
            "o'ps@example.com",
        ] {
            assert!(ssh_email(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_setup_script_carries_only_validated_values() {
        let std = ServerPorts::default();
        let ubuntu = os("Linux", "ubuntu", &["debian"], "Ubuntu 24.04 LTS");
        let script = server_setup_script(
            "clash.example.com",
            7878,
            Some("ops@example.com"),
            std,
            &ubuntu,
        )
        .unwrap();
        assert!(script.starts_with("#!/bin/sh\n"));
        assert!(script.contains("set -eu"));
        assert!(script.contains("# Written for Debian / Ubuntu — Linux only."));
        assert!(script.contains("clash.example.com {\n\treverse_proxy 127.0.0.1:7878\n}\n"));
        assert!(script.contains("email ops@example.com"));
        assert!(script.contains("$DOCKER run -d --name clash-caddy --network host"));
        assert!(script.contains("-v \"$DIR/Caddyfile:/etc/caddy/Caddyfile:ro\""));
        assert!(script.contains("say \"done: https://clash.example.com -> 127.0.0.1:7878\""));
        assert!(script.contains(&format!("say() {{ printf '{} ", "clash-setup:")));
        assert!(SERVER_SETUP_DONE.starts_with("clash-setup:"));
        // Linux only, and only the system clash looked at.
        assert!(script.contains("[ \"$(uname -s)\" = Linux ] || die"));
        assert!(script.contains("[ \"${ID:-}\" = \"ubuntu\" ] || die"));
        // Docker comes from the distribution, and only with a yes.
        assert!(script.contains(
            "ask \"Docker is not installed. Install it now with: sudo apt-get update && sudo apt-get install -y docker.io?\""
        ));
        assert!(script.contains("  $SUDO apt-get update && $SUDO apt-get install -y docker.io\n"));
        assert!(script.contains("$SUDO systemctl enable --now docker"));
        // The firewall is opened only when on, and only with a yes.
        assert!(script.contains("ask \"ufw is on. Open ports 80 and 443/tcp for Caddy?\""));
        assert!(script.contains("--add-port=80/tcp --add-port=443/tcp"));
        // A setup an older clash made with compose is replaced, not doubled.
        assert!(script.contains("$DOCKER rm -f clash-caddy clash-tunnel-caddy-1"));
        // Nothing the server said reaches the script but the checked ID.
        assert!(!script.contains("Ubuntu 24.04"));
        assert!(!script.contains("curl "));
        assert!(script.contains("for port in 80 443; do"));
        assert!(script.contains("Port $port is in use on this server now"));
        assert!(!script.contains("security group"));
        let moved = server_setup_script(
            "clash.example.com",
            7878,
            None,
            ServerPorts {
                https: 8443,
                http: 80,
            },
            &ubuntu,
        )
        .unwrap();
        assert!(moved.contains("for port in 80 8443; do"));
        assert!(moved.contains("https_port 8443"));
        assert!(moved.contains("ufw allow 8443/tcp"));
        assert!(moved.contains("open 8443/tcp there too"));
        assert!(moved.contains("say \"done: https://clash.example.com:8443 -> 127.0.0.1:7878\""));
        // The Caddyfile rides a quoted here-document, closed where it should be.
        assert_eq!(script.matches("<<'CLASH_EOF'").count(), 1);
        assert_eq!(script.lines().filter(|l| *l == "CLASH_EOF").count(), 1);
        // No email: no global block.
        let bare = server_setup_script("clash.example.com", 7878, None, std, &ubuntu).unwrap();
        assert!(!bare.contains("email"));
        for (domain, port, email) in [
            ("clash.example.com; rm -rf ~", 7878, None),
            ("clash.example.com\nCLASH_EOF\nid", 7878, None),
            ("$(id).example.com", 7878, None),
            ("clash.example.com", 80, None),
            ("clash.example.com", 7878, Some("x@y.z\nCLASH_EOF")),
        ] {
            assert!(
                server_setup_script(domain, port, email, std, &ubuntu).is_err(),
                "{domain:?} {port} {email:?}"
            );
        }
    }

    fn os(kernel: &str, id: &str, like: &[&str], name: &str) -> ServerOs {
        ServerOs {
            kernel: kernel.into(),
            id: id.into(),
            like: like.iter().map(|l| l.to_string()).collect(),
            name: name.into(),
        }
    }

    #[test]
    fn the_script_is_written_for_the_servers_linux_distribution() {
        let family = |id: &str, like: &[&str]| linux_family(&os("Linux", id, like, "")).unwrap();
        assert_eq!(family("ubuntu", &["debian"]), LinuxFamily::Debian);
        assert_eq!(family("debian", &[]), LinuxFamily::Debian);
        assert_eq!(family("fedora", &[]), LinuxFamily::Fedora);
        // Rocky names fedora too: its ID wins.
        assert_eq!(
            family("rocky", &["rhel", "centos", "fedora"]),
            LinuxFamily::Rhel
        );
        assert_eq!(family("rhel", &["fedora"]), LinuxFamily::Rhel);
        assert_eq!(
            family("amzn", &["centos", "rhel", "fedora"]),
            LinuxFamily::Amazon
        );
        assert_eq!(family("alpine", &[]), LinuxFamily::Alpine);
        assert_eq!(family("manjaro", &["arch"]), LinuxFamily::Arch);
        assert_eq!(
            family("opensuse-tumbleweed", &["opensuse", "suse"]),
            LinuxFamily::Suse
        );
        assert_eq!(family("zorin", &["ubuntu", "debian"]), LinuxFamily::Debian);
        assert_eq!(family("nixos", &[]), LinuxFamily::Other);

        // Not Linux: no script, and the reason says what to do instead.
        for kernel in ["Darwin", "FreeBSD", ""] {
            let e = linux_family(&os(kernel, "", &[], "")).unwrap_err();
            assert!(
                e.contains("Linux servers only") && e.contains("set it up myself"),
                "{e}"
            );
            assert!(server_setup_script(
                "clash.example.com",
                7878,
                None,
                ServerPorts::default(),
                &os(kernel, "", &[], "")
            )
            .is_err());
        }

        let script = |o: &ServerOs| {
            server_setup_script("clash.example.com", 7878, None, ServerPorts::default(), o).unwrap()
        };
        let rocky = script(&os("Linux", "rocky", &["rhel"], "Rocky Linux 9.4"));
        assert!(rocky.contains("download.docker.com/linux/centos/docker-ce.repo"));
        assert!(
            rocky.contains("Caddyfile:ro,z\"") && rocky.contains("/data:z\""),
            "SELinux"
        );
        let rhel = script(&os("Linux", "rhel", &["fedora"], "RHEL 9"));
        assert!(rhel.contains("download.docker.com/linux/rhel/docker-ce.repo"));
        assert!(script(&os("Linux", "fedora", &[], "")).contains("dnf install -y moby-engine"));
        let alpine = script(&os("Linux", "alpine", &[], ""));
        assert!(alpine.contains("$SUDO apk add docker"));
        assert!(alpine.contains("rc-update add docker default"));
        assert!(!alpine.contains("systemctl"));
        assert!(script(&os("Linux", "arch", &[], "")).contains("pacman -Sy --noconfirm docker"));
        assert!(script(&os("Linux", "sles", &[], ""))
            .contains("zypper --non-interactive install docker"));
        // Unknown Linux: Docker must be there already.
        let other = script(&os("Linux", "nixos", &[], "NixOS"));
        assert!(other.contains("die \"Docker is not installed. Install it for this distribution"));
        assert!(!other.contains("ask \"Docker"));
        // No ID at all: nothing to check it against.
        assert!(!script(&os("Linux", "", &[], "")).contains("${ID:-}\" ="));

        assert_eq!(
            server_os_words(&os("Linux", "ubuntu", &["debian"], "Ubuntu 24.04 LTS")),
            "Ubuntu 24.04 LTS (Debian / Ubuntu)"
        );
        assert_eq!(
            server_os_words(&os("Linux", "nixos", &[], "NixOS")),
            "NixOS (Linux)"
        );
        assert_eq!(server_os_words(&os("Linux", "alpine", &[], "")), "Alpine");
        assert_eq!(server_os_words(&os("FreeBSD", "", &[], "")), "FreeBSD");
        assert!(SUPPORTED_DISTROS.contains("Ubuntu") && SUPPORTED_DISTROS.contains("Alpine"));
    }

    #[test]
    fn the_probe_reads_only_what_the_setup_wrote() {
        let cmd = server_probe_command("clash.example.com", 7878).unwrap();
        assert!(
            cmd.starts_with("sh -c '"),
            "run by sh whatever the login shell: {cmd}"
        );
        assert!(cmd.contains("$HOME/clash-tunnel/Caddyfile"));
        assert!(cmd.contains("clash.example.com {"));
        assert!(cmd.contains("reverse_proxy 127.0.0.1:7878"));
        assert!(cmd.contains("uname -s") && cmd.contains("/etc/os-release"));
        assert!(server_probe_command("x'; id; '.example.com", 7878).is_err());
        assert!(cmd.contains("https_port") && cmd.contains("ss -ltn"));
        let p = parse_server_probe("clash-probe\nclash-proxy\n");
        assert!(p.there && p.proxy);
        assert_eq!((p.caddy, p.listening), (None, None));
        let p = parse_server_probe("Welcome!\nclash-probe\n");
        assert!(p.there && !p.proxy);
        let p = parse_server_probe("clash-proxy-ish\n");
        assert!(!p.there && !p.proxy);
        let p = parse_server_probe(
            "clash-probe\nclash-caddy https=8443 http=\nclash-listen-known\n\
             clash-listen Local\nclash-listen 0.0.0.0:80\nclash-listen [::]:443\n\
             clash-listen *:8443\nclash-listen 127.0.0.1:7878\nclash-listen [::]:80\n",
        );
        assert_eq!(
            p.caddy,
            Some(ServerPorts {
                https: 8443,
                http: 80
            })
        );
        assert_eq!(p.listening, Some(vec![80, 443, 7878, 8443]));
        assert_eq!(p.os, ServerOs::default());
        let p = parse_server_probe(
            "clash-probe\nclash-kernel Linux\nclash-os PRETTY_NAME=\"Ubuntu 24.04 LTS\"\n\
             clash-os ID=ubuntu\nclash-os ID_LIKE=\"debian\"\n",
        );
        assert_eq!(p.os, os("Linux", "ubuntu", &["debian"], "Ubuntu 24.04 LTS"));
        // What the server says is data: an odd ID is dropped, a name kept short.
        let p = parse_server_probe(&format!(
            "clash-kernel Linux\nclash-os ID=\"x; rm -rf ~\"\nclash-os ID_LIKE=\"a b$c\"\n\
             clash-os PRETTY_NAME=\"{}\"\n",
            "N".repeat(200)
        ));
        assert_eq!(
            (p.os.id.as_str(), p.os.like.clone()),
            ("", vec!["a".to_string()])
        );
        assert_eq!(p.os.name.len(), 80);
    }

    #[test]
    fn the_setup_terminal_logs_in_once_with_a_tty() {
        use base64::Engine as _;
        let script = "#!/bin/sh\necho 'it''s' $HOME\n";
        let sh = setup_terminal_script("/usr/bin/My Tools/ssh", "me@vps", script).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(script);
        assert!(sh.contains(&format!("'/usr/bin/My Tools/ssh' -t -- me@vps 'mkdir -p \"$HOME/clash-tunnel\" && printf %s {b64} | base64 -d > \"$HOME/clash-tunnel/setup.sh\" && sh \"$HOME/clash-tunnel/setup.sh\"'")), "{sh}");
        assert_eq!(sh.matches("ssh' ").count(), 1, "one login: {sh}");
        assert!(sh.contains("read _"));
        assert!(setup_terminal_script("ssh", "-oProxyCommand=x", script).is_err());
    }
}
