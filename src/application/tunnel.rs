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
/// otherwise serves one on 127.0.0.1:4040, where any process on this Mac can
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

/// The domain of `remote.public_url` when it is exactly `https://<domain>`,
/// which is what the ssh tunnel's "Your domain" field writes.
pub fn domain_of_public_url(url: &str) -> Option<String> {
    let rest = url.trim().strip_prefix("https://")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    (!rest.contains('/'))
        .then(|| ssh_domain(rest).ok())
        .flatten()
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

/// The server's loopback forwards only to this machine's loopback: the
/// remote server must be reachable there (a loopback or unspecified bind), so
/// every tunnelled request arrives from 127.0.0.1 and `pair_guard::caller_ip`
/// reads the proxy's `X-Forwarded-For`.
pub fn ssh_upstream(listening: &SocketAddr) -> Result<String, String> {
    let ip = listening.ip();
    if ip.is_loopback() || ip.is_unspecified() {
        Ok(ngrok_upstream(listening))
    } else {
        Err(format!(
            "the tunnel needs the remote page on this Mac's loopback: set “Listen on” to \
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
    /// A password clash saved, which ssh asks [`SSH_ASKPASS_SCRIPT`] for;
    /// keys are still tried first.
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

/// The `SSH_ASKPASS` helper: answers a password prompt (argument 1) with
/// the saved password file, and refuses every other question — a host key
/// to accept, a key's passphrase — as `BatchMode` would. A refusal matters:
/// ssh asks a yes/no question again until it gets yes or no.
pub const SSH_ASKPASS_SCRIPT: &str = r#"#!/bin/sh
case "$1" in
  *assword*) exec cat -- "$CLASH_SSH_PASSWORD_FILE" ;;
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
    let fail = |fatal: bool, message: String| SshFailure { fatal, message };
    if has("permission denied") || has("too many authentication failures") {
        let message = match login {
            SshLogin::Key => format!(
                "the server refused your key: `ssh {host}` must log in without a password \
                 (load the key with ssh-add, name it as IdentityFile in ~/.ssh/config, \
                 or save the server's password)"
            ),
            SshLogin::Password => format!(
                "the server refused the saved password for `{host}`: save the right one, \
                 or check the server allows password logins"
            ),
        };
        return fail(true, message);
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
/// `/api/status` is refused with a 401 saying so.
pub fn public_answer(http_code: u32, body: &str) -> Result<(), String> {
    match http_code {
        401 if body.contains("pairing token required") => Ok(()),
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
    /// The server let clash log in (keys, or the saved password); `Err`
    /// says why not.
    pub server: Option<Result<(), String>>,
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
            format!("`ssh {host}` logs in on its own."),
            None,
        ),
        Some(Err(e)) => step(
            "server",
            "Server reachable over ssh",
            "failing",
            e.clone(),
            Some("check"),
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
            format!("Its proxy serves {domain} to the tunnel."),
            None,
        ),
        Some(false) if manual => step(
            "proxy",
            "Server set up",
            "failing",
            format!("Something else answers at https://{domain}: follow the steps below."),
            Some("check"),
        ),
        Some(false) => step(
            "proxy",
            "Server set up",
            "failing",
            format!("Nothing on the server serves {domain} to the tunnel yet."),
            Some("setup"),
        ),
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
            format!("https://{domain} reaches this clash."),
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

/// The Caddyfile: the domain, proxied to the tunnel's port. Caddy gets the
/// certificate itself and sets `X-Forwarded-For` to the caller's address.
pub fn server_caddyfile(domain: &str, port: u16, email: Option<&str>) -> Result<String, String> {
    let domain = ssh_domain(domain)?;
    let port = ssh_remote_port(port.into())?;
    let global = match ssh_email(email.unwrap_or(""))? {
        Some(e) => format!("{{\n\temail {e}\n}}\n\n"),
        None => String::new(),
    };
    Ok(format!(
        "{global}{domain} {{\n\treverse_proxy 127.0.0.1:{port}\n}}\n"
    ))
}

/// The script "Set up my server" runs there. It writes `~/clash-tunnel/` and
/// nothing else, installs nothing, and can be run again. Every value in it
/// went through its validator; the files ride quoted here-documents.
pub fn server_setup_script(domain: &str, port: u16, email: Option<&str>) -> Result<String, String> {
    let caddyfile = server_caddyfile(domain, port, email)?;
    let domain = ssh_domain(domain)?;
    Ok(format!(
        r#"#!/bin/sh
# clash: serve https://{domain} from this server with Caddy in Docker.
# Writes ~/{dir}/ and nothing else. Safe to run again.
set -eu
say() {{ printf 'clash-setup: %s\n' "$*"; }}
die() {{ say "$*"; exit 1; }}

command -v docker >/dev/null 2>&1 || die "Docker is not installed on this server. Install it (https://docs.docker.com/engine/install/), then run this again."
DOCKER="docker"
if ! docker info >/dev/null 2>&1; then
  say "docker needs sudo here"
  DOCKER="sudo docker"
  $DOCKER info >/dev/null 2>&1 || die "Docker is installed but not running, or this user may not use it."
fi
$DOCKER compose version >/dev/null 2>&1 || die "The Docker compose plugin is missing. Install it (docker-compose-plugin), then run this again."

DIR="$HOME/{dir}"
mkdir -p "$DIR/data" "$DIR/config"
cd "$DIR"

if [ -z "$($DOCKER compose ps -q caddy 2>/dev/null || true)" ] && command -v ss >/dev/null 2>&1; then
  for port in 80 443; do
    held="$(ss -ltnpH "sport = :$port" 2>/dev/null | head -n 1 || true)"
    [ -z "$held" ] || die "Port $port is already in use on this server: $held. Stop what holds it (often nginx or apache), then run this again."
  done
fi

cat > docker-compose.yml <<'CLASH_EOF'
{compose}CLASH_EOF
cat > Caddyfile <<'CLASH_EOF'
{caddyfile}CLASH_EOF

$DOCKER compose up -d
tries=0
until $DOCKER compose exec -T caddy caddy reload --config /etc/caddy/Caddyfile >/dev/null 2>&1; do
  tries=$((tries + 1))
  [ "$tries" -lt 15 ] || die "Caddy did not take the configuration. See: cd $DIR && $DOCKER compose logs caddy"
  sleep 1
done
say "done: https://{domain} -> 127.0.0.1:{port}"
"#,
        dir = SERVER_DIR,
        compose = SERVER_COMPOSE,
    ))
}

/// The one command clash asks the server over ssh: is it there, and does its
/// Caddyfile serve this domain to this port. Answers `clash-probe`, then
/// `clash-proxy` when it does.
pub fn server_probe_command(domain: &str, port: u16) -> Result<String, String> {
    let domain = ssh_domain(domain)?;
    let port = ssh_remote_port(port.into())?;
    Ok(format!(
        "echo clash-probe; f=\"$HOME/{SERVER_DIR}/Caddyfile\"; \
         grep -qsF '{domain} {{' \"$f\" && grep -qsF 'reverse_proxy 127.0.0.1:{port}' \"$f\" \
         && echo clash-proxy; true"
    ))
}

/// What the probe's stdout says: (the server answered, its proxy is set up).
pub fn parse_server_probe(stdout: &str) -> (bool, bool) {
    let has = |word: &str| stdout.lines().any(|l| l.trim() == word);
    (has("clash-probe"), has("clash-proxy"))
}

/// A path or word in single quotes for `sh`.
fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The local script the setup terminal runs: copy the server script over,
/// run it with a terminal (so `sudo` can ask for a password), then wait for
/// Enter so its last lines stay readable.
pub fn setup_terminal_script(ssh: &str, host: &str, script_path: &str) -> Result<String, String> {
    let host = ssh_host(host)?;
    let (ssh, script) = (sh_quote(ssh), sh_quote(script_path));
    Ok(format!(
        "#!/bin/sh\n\
         echo \"Setting up {host} — the script is the one clash showed you.\"\n\
         {ssh} -- {host} 'mkdir -p \"$HOME/{SERVER_DIR}\" && cat > \"$HOME/{SERVER_DIR}/setup.sh\"' < {script} \\\n  \
         && {ssh} -t -- {host} 'sh \"$HOME/{SERVER_DIR}/setup.sh\"'\n\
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
        assert_eq!(domain_of_public_url("http://clash.example.com"), None);
        assert_eq!(domain_of_public_url(""), None);
        assert!(ssh_remote_port(7878).is_ok());
        assert!(ssh_remote_port(80).is_err());
        assert!(ssh_remote_port(70000).is_err());
    }

    #[test]
    fn a_saved_password_lifts_batch_mode_for_one_prompt() {
        let args = ssh_args("me@vps", 7878, "127.0.0.1:7878", SshLogin::Password);
        assert!(!args.iter().any(|a| a.starts_with("BatchMode")), "{args:?}");
        assert!(args
            .windows(2)
            .any(|w| w == ["-o", "NumberOfPasswordPrompts=1"]));
        let denied = vec!["me@vps: Permission denied (publickey,password).".to_string()];
        let f = classify_ssh_exit(&denied, "me@vps", false, SshLogin::Password);
        assert!(
            f.fatal && f.message.contains("refused the saved password"),
            "{f:?}"
        );
        let f = classify_ssh_exit(&denied, "me@vps", false, SshLogin::Key);
        assert!(f.message.contains("save the server's password"), "{f:?}");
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
        let up = |s: &str| ssh_upstream(&s.parse().unwrap());
        assert_eq!(up("127.0.0.1:7878").unwrap(), "127.0.0.1:7878");
        assert_eq!(up("0.0.0.0:7000").unwrap(), "127.0.0.1:7000");
        assert!(up("100.101.102.103:7878")
            .unwrap_err()
            .contains("127.0.0.1:7878"));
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
        assert!(public_answer(401, "pairing token required").is_ok());
        assert!(public_answer(401, "Unauthorized").is_err());
        assert!(public_answer(200, "<html>welcome to nginx")
            .unwrap_err()
            .contains("not clash"));
        assert!(public_answer(502, "").unwrap_err().contains("tunnel"));
        assert!(public_answer(0, "").unwrap_err().contains("no answer"));
    }

    #[test]
    fn the_setup_checklist_ticks_itself_and_names_one_fix_per_step() {
        let states = |steps: &[SetupStep]| steps.iter().map(|s| s.state).collect::<Vec<_>>();
        let fixes = |steps: &[SetupStep]| steps.iter().map(|s| s.fix).collect::<Vec<_>>();
        let fresh = ssh_setup_steps("", "", false, &SshChecks::default(), ("off", ""));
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
        };
        let steps = ssh_setup_steps("vps", "clash.example.com", false, &mid, ("off", ""));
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
        };
        let steps = ssh_setup_steps("vps", "clash.example.com", false, &done, ("online", ""));
        assert_eq!(states(&steps), ["done"; 5]);
        assert!(steps.iter().all(|s| s.fix.is_none()));

        let dropped = ssh_setup_steps(
            "vps",
            "clash.example.com",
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
            };
            ssh_setup_steps("vps", "clash.example.com", true, &c, ("online", ""))[1].clone()
        };
        assert_eq!((manual(None).state, manual(None).fix), ("todo", None));
        assert_eq!(manual(Some(Ok(()))).state, "done");
        let other = manual(Some(public_answer(200, "nginx")));
        assert_eq!((other.state, other.fix), ("failing", Some("check")));
        assert_eq!(
            manual(Some(public_answer(502, ""))).state,
            "todo",
            "may only be the tunnel"
        );

        let unreachable = SshChecks {
            server: Some(Err("the server refused your key".into())),
            ..SshChecks::default()
        };
        let steps = ssh_setup_steps("vps", "clash.example.com", false, &unreachable, ("off", ""));
        assert_eq!(steps[0].state, "failing");
        assert_eq!(steps[1].fix, None, "the proxy waits for the server");
    }

    // ── the server side ─────────────────────────────────────────────

    #[test]
    fn the_caddyfile_proxies_the_domain_to_the_tunnel_port() {
        assert_eq!(
            server_caddyfile("Clash.Example.com", 7878, None).unwrap(),
            "clash.example.com {\n\treverse_proxy 127.0.0.1:7878\n}\n"
        );
        let with = server_caddyfile("clash.example.com", 9000, Some("ops@example.com")).unwrap();
        assert!(
            with.starts_with("{\n\temail ops@example.com\n}\n\nclash.example.com {"),
            "{with}"
        );
        assert!(with.contains("reverse_proxy 127.0.0.1:9000"));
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
        let script =
            server_setup_script("clash.example.com", 7878, Some("ops@example.com")).unwrap();
        assert!(script.starts_with("#!/bin/sh\n"));
        assert!(script.contains("set -eu"));
        assert!(script.contains(SERVER_COMPOSE));
        assert!(script.contains("clash.example.com {\n\treverse_proxy 127.0.0.1:7878\n}\n"));
        assert!(script.contains("email ops@example.com"));
        assert!(script.contains("$DOCKER compose up -d"));
        assert!(script.contains("caddy reload --config /etc/caddy/Caddyfile"));
        assert!(script.contains("say \"done: https://clash.example.com -> 127.0.0.1:7878\""));
        assert!(script.contains(&format!("say() {{ printf '{} ", "clash-setup:")));
        assert!(SERVER_SETUP_DONE.starts_with("clash-setup:"));
        // Docker is checked, never installed; nothing outside the folder.
        assert!(script.contains("Docker is not installed"));
        assert!(script.contains("compose plugin is missing"));
        for never in ["apt", "dnf", "curl ", "/etc/"] {
            let outside: Vec<&str> = script
                .lines()
                .filter(|l| l.contains(never) && !l.contains("/etc/caddy/Caddyfile"))
                .collect();
            assert!(outside.is_empty(), "{never}: {outside:?}");
        }
        assert!(script.contains("Port $port is already in use"));
        // Both files ride quoted here-documents, closed where they should be.
        assert_eq!(script.matches("<<'CLASH_EOF'").count(), 2);
        assert_eq!(script.lines().filter(|l| *l == "CLASH_EOF").count(), 2);
        // No email: no global block.
        let bare = server_setup_script("clash.example.com", 7878, None).unwrap();
        assert!(!bare.contains("email"));
        for (domain, port, email) in [
            ("clash.example.com; rm -rf ~", 7878, None),
            ("clash.example.com\nCLASH_EOF\nid", 7878, None),
            ("$(id).example.com", 7878, None),
            ("clash.example.com", 80, None),
            ("clash.example.com", 7878, Some("x@y.z\nCLASH_EOF")),
        ] {
            assert!(
                server_setup_script(domain, port, email).is_err(),
                "{domain:?} {port} {email:?}"
            );
        }
    }

    #[test]
    fn the_probe_reads_only_what_the_setup_wrote() {
        let cmd = server_probe_command("clash.example.com", 7878).unwrap();
        assert!(cmd.contains("$HOME/clash-tunnel/Caddyfile"));
        assert!(cmd.contains("'clash.example.com {'"));
        assert!(cmd.contains("'reverse_proxy 127.0.0.1:7878'"));
        assert!(server_probe_command("x'; id; '.example.com", 7878).is_err());
        assert_eq!(
            parse_server_probe("clash-probe\nclash-proxy\n"),
            (true, true)
        );
        assert_eq!(parse_server_probe("Welcome!\nclash-probe\n"), (true, false));
        assert_eq!(parse_server_probe("clash-proxy-ish\n"), (false, false));
    }

    #[test]
    fn the_setup_terminal_copies_then_runs_with_a_tty() {
        let sh =
            setup_terminal_script("/usr/bin/ssh", "me@vps", "/tmp/Application Support/it's.sh")
                .unwrap();
        assert!(sh.contains("'/usr/bin/ssh' -- me@vps 'mkdir -p \"$HOME/clash-tunnel\" && cat > \"$HOME/clash-tunnel/setup.sh\"' < '/tmp/Application Support/it'\\''s.sh'"), "{sh}");
        assert!(
            sh.contains("'/usr/bin/ssh' -t -- me@vps 'sh \"$HOME/clash-tunnel/setup.sh\"'"),
            "{sh}"
        );
        assert!(sh.contains("read _"));
        assert!(setup_terminal_script("ssh", "-oProxyCommand=x", "/tmp/s.sh").is_err());
    }
}
