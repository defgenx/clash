//! Your own server: `ssh -N -R` to it, which serves `remote.public_url`
//! through its proxy, plus the Connections entry's checks and setup.
//! `docs/remote.md` → *Your own server (SSH)*.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use clash::application::tunnel as core;
use clash::infrastructure::config::Remote;
use clash::infrastructure::ssh_tunnel::{self as ssh, SshEvent, SshTunnel};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use super::{
    apply, data_file, off, online_url, refuse, status, Handle, Launch, Prepared, Provider, Refusal,
    Reporter, TunnelStatus, STOP_GRACE,
};
use crate::GuiState;

pub(super) struct OwnServer;

fn pid_file() -> PathBuf {
    data_file("ssh-tunnel.pid")
}

impl Provider for OwnServer {
    fn id(&self) -> &'static str {
        "ssh"
    }

    fn prepare(&self, cfg: &Remote, listening: SocketAddr) -> Result<Prepared, Refusal> {
        let host = core::ssh_host(&cfg.ssh_host).map_err(|_| {
            off(
                "error",
                Some("name your server (user@host or an ssh alias)".into()),
            )
        })?;
        let domain = core::domain_of_public_url(&cfg.public_url)
            .ok_or_else(|| refuse("error", Some("name your domain (clash.example.com)".into())))?;
        let port = core::ssh_remote_port(cfg.ssh_remote_port.into())
            .map_err(|e| refuse("error", Some(e)))?;
        let upstream = core::loopback_upstream(&listening).map_err(|e| refuse("error", Some(e)))?;
        let bin = ssh::find(&cfg.ssh_path).ok_or_else(|| refuse("missing", None))?;
        let creds = ssh_credentials(&host);
        let args = core::ssh_args(&host, port, &upstream, creds.login());
        let url = core::site_url(&domain, core::https_port_of_public_url(&cfg.public_url));
        Ok(Prepared {
            // The address rides the key: a new one is a new address to report.
            key: (bin.clone(), args.clone(), url.clone()),
            launch: Box::new(Start {
                bin,
                args,
                host,
                creds,
                url,
                upstream,
            }),
        })
    }

    fn sweep(&self) {
        ssh::stop_stale(&pid_file());
    }
}

struct Start {
    bin: PathBuf,
    args: Vec<String>,
    host: String,
    creds: ssh::Credentials,
    url: String,
    upstream: String,
}

impl Launch for Start {
    fn launch(self: Box<Self>, report: Reporter) -> Result<Arc<dyn Handle>, Refusal> {
        let Start {
            bin,
            args,
            host,
            creds,
            url,
            upstream,
        } = *self;
        let login = creds.login();
        let tunnel = ssh::run(
            &bin,
            &args,
            &host,
            &creds,
            |attempt| std::time::Duration::from_secs(core::ssh_backoff_secs(attempt)),
            move |ev| on_event(&report, &url, login, ev),
            |pid| {
                let _ = std::fs::write(pid_file(), pid.to_string());
            },
        )
        .map_err(|e| super::not_started(&bin, e))?;
        tracing::info!("remote: started the ssh tunnel to {host} for {upstream}");
        Ok(Arc::new(tunnel))
    }
}

impl Handle for SshTunnel {
    fn stop(&self) {
        SshTunnel::stop(self, STOP_GRACE);
        let _ = std::fs::remove_file(pid_file());
        tracing::info!("remote: stopped the ssh tunnel");
    }

    fn done(&self) -> bool {
        SshTunnel::done(self)
    }
}

fn on_event(report: &Reporter, url: &str, login: core::SshLogin, ev: SshEvent) {
    report.update(|t| {
        Some(match ev {
            // A reconnect keeps saying why it reconnects until it is up.
            SshEvent::Connecting if t.status.state == "reconnecting" => return None,
            SshEvent::Connecting => off("starting", None),
            SshEvent::Online => {
                tracing::info!("remote: ssh tunnel up, serving {url}");
                super::online(url.to_string(), None)
            }
            SshEvent::Retrying { why, secs } => {
                tracing::warn!("remote: ssh tunnel dropped, retrying in {secs}s: {why}");
                TunnelStatus {
                    retry_at: Some(clash::infrastructure::clock::now_ms() + secs as i64 * 1000),
                    ..off("reconnecting", Some(why))
                }
            }
            SshEvent::Failed { why, password } => {
                tracing::warn!("remote: ssh tunnel stopped: {why}");
                t.running = None;
                let _ = std::fs::remove_file(pid_file());
                // A refused password is not kept for the next try.
                if password && login == core::SshLogin::Password {
                    forget_password();
                }
                TunnelStatus {
                    needs_password: password,
                    ..off("error", Some(why))
                }
            }
        })
    });
}

// ── Your own server: settings, checks, setup ────────────────────────

/// The password the user typed for a server, in memory only, with the host
/// it is for: never written anywhere, gone when clash quits.
static SSH_PASSWORD: Mutex<Option<(String, Arc<ssh::Secret>)>> = Mutex::new(None);

fn forget_password() {
    *SSH_PASSWORD.lock().unwrap() = None;
}

/// How ssh logs in to `host`: keys, then the password typed for it.
fn ssh_credentials(host: &str) -> ssh::Credentials {
    let dir = crate::remote::data_dir();
    match SSH_PASSWORD.lock().unwrap().as_ref() {
        Some((h, pw)) if h == host => ssh::Credentials::with_password(&dir, pw.clone()),
        _ => ssh::Credentials::keys(&dir),
    }
}

fn password_held(host: &str) -> bool {
    SSH_PASSWORD
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|(h, _)| h == host)
}

/// What the checks last found, with the settings they ran against.
static SSH_CHECKS: Mutex<Option<(String, core::SshChecks)>> = Mutex::new(None);

/// The domain, not the whole address: a check that moves the address to
/// another port keeps what it found.
fn checks_key(cfg: &Remote) -> String {
    format!(
        "{}|{}|{}",
        cfg.ssh_host.trim(),
        core::domain_of_public_url(&cfg.public_url).unwrap_or_default(),
        cfg.ssh_remote_port
    )
}

fn ssh_checks(cfg: &Remote) -> core::SshChecks {
    SSH_CHECKS
        .lock()
        .unwrap()
        .as_ref()
        .filter(|(key, _)| *key == checks_key(cfg))
        .map(|(_, c)| c.clone())
        .unwrap_or_default()
}

/// The tunnel's state in words, for the checklist and the Connections row.
pub(crate) fn ssh_message(status: &TunnelStatus) -> String {
    let why = status.error.clone().unwrap_or_default();
    match status.state {
        "reconnecting" => {
            let secs = status
                .retry_at
                .map(|at| ((at - clash::infrastructure::clock::now_ms()).max(0) + 999) / 1000)
                .unwrap_or(0);
            match secs {
                0 => format!("Reconnecting: {why}"),
                s => format!("Reconnecting in {s} s: {why}"),
            }
        }
        "missing" => "ssh was not found: name its binary under Advanced.".into(),
        _ => why,
    }
}

/// The own-server tunnel as its Connections entry shows it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SshTunnelView {
    on: bool,
    host: String,
    domain: String,
    /// The public address, with its port when the server's setup took
    /// another than 443.
    site: String,
    remote_port: u16,
    email: String,
    /// `auto` | `manual`.
    setup: String,
    path_setting: String,
    found: Option<String>,
    /// A password for this server is held in memory (never what it is).
    password_held: bool,
    /// The server wants a password clash does not hold: the GUI asks.
    password_needed: bool,
    /// The distributions the setup script is written for.
    distros: &'static str,
    steps: Vec<core::SetupStep>,
    /// The server's files and commands, once the domain is valid: what
    /// "Set up my server" runs, and what the manual steps show.
    server: Option<ServerFiles>,
    /// Why they cannot be generated yet.
    server_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ServerFiles {
    dir: String,
    compose: &'static str,
    caddyfile: String,
    docker_run: &'static str,
    /// "Set up my server"'s script, written for the server's distribution;
    /// `None` until a check said which (or when it is not Linux).
    script: Option<String>,
    script_error: Option<String>,
    /// The system it is written for, in words.
    made_for: Option<String>,
    https_port: u16,
    http_port: u16,
}

fn server_files(cfg: &Remote) -> Result<ServerFiles, String> {
    let domain = core::domain_of_public_url(&cfg.public_url)
        .ok_or("Name your domain to see the server's files.")?;
    let email = core::ssh_email(&cfg.ssh_email)?;
    let checks = ssh_checks(cfg);
    let ports = match checks.ports.clone() {
        Some(Ok(p)) => p,
        // Both taken: the manual files still show the usual ports.
        Some(Err(_)) | None => core::ServerPorts {
            https: core::https_port_of_public_url(&cfg.public_url),
            http: 80,
        },
    };
    let (script, script_error) = match (&checks.os, &checks.ports) {
        (_, Some(Err(e))) => (None, Some(e.clone())),
        (Some(os), _) => {
            match core::server_setup_script(
                &domain,
                cfg.ssh_remote_port,
                email.as_deref(),
                ports,
                os,
            ) {
                Ok(s) => (Some(s), None),
                Err(e) => (None, Some(e)),
            }
        }
        (None, _) => (
            None,
            Some(
                "Press “Check now” first: the setup script is written for your server's Linux \
                 distribution."
                    .into(),
            ),
        ),
    };
    Ok(ServerFiles {
        dir: format!("~/{}", core::SERVER_DIR),
        compose: core::SERVER_COMPOSE,
        caddyfile: core::server_caddyfile(&domain, cfg.ssh_remote_port, email.as_deref(), ports)?,
        docker_run: core::SERVER_DOCKER_RUN,
        script,
        script_error,
        made_for: checks.os.as_ref().map(core::server_os_words),
        https_port: ports.https,
        http_port: ports.http,
    })
}

fn ssh_view(app: &AppHandle) -> SshTunnelView {
    let cfg = app.state::<GuiState>().config.get().remote;
    let on = cfg.tunnel == "ssh";
    let live = status();
    let domain = core::domain_of_public_url(&cfg.public_url).unwrap_or_default();
    let https_port = core::https_port_of_public_url(&cfg.public_url);
    let host = cfg.ssh_host.trim().to_string();
    // The tunnel follows the remote server: on, it still waits for the page.
    let (tunnel, message) = match (on, cfg.enabled) {
        (false, _) => ("off", String::new()),
        (true, false) => (
            "off",
            "Waits for the remote page: turn on “Serve the remote page” in Remote access.".into(),
        ),
        (true, true) => (live.state, ssh_message(&live)),
    };
    let checks = ssh_checks(&cfg);
    let held = password_held(&host);
    let steps = core::ssh_setup_steps(
        &host,
        &domain,
        https_port,
        cfg.ssh_setup == "manual",
        &checks,
        (tunnel, message.as_str()),
    );
    let (server, server_error) = match server_files(&cfg) {
        Ok(f) => (Some(f), None),
        Err(e) => (None, Some(e)),
    };
    SshTunnelView {
        on,
        site: if domain.is_empty() {
            String::new()
        } else {
            core::site_url(&domain, https_port)
        },
        host: host.clone(),
        domain,
        remote_port: cfg.ssh_remote_port,
        email: cfg.ssh_email.clone(),
        setup: cfg.ssh_setup.clone(),
        path_setting: cfg.ssh_path.clone(),
        found: ssh::find(&cfg.ssh_path).map(|p| p.to_string_lossy().into_owned()),
        password_held: held,
        password_needed: !host.is_empty()
            && !held
            && ((on && cfg.enabled && live.needs_password) || checks.wants_password),
        distros: core::SUPPORTED_DISTROS,
        steps,
        server,
        server_error,
    }
}

#[tauri::command]
pub(crate) fn ssh_tunnel_info(app: AppHandle) -> SshTunnelView {
    ssh_view(&app)
}

/// The own-server settings a change names; the rest stay as they are.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SshPatch {
    on: Option<bool>,
    host: Option<String>,
    /// Written as `remote.public_url = https://<domain>[:port]`: the address
    /// the pairing QR code shows.
    domain: Option<String>,
    remote_port: Option<u32>,
    email: Option<String>,
    setup: Option<String>,
    path: Option<String>,
    /// The server's password, held in memory for this run of clash only and
    /// never written anywhere; empty forgets it.
    password: Option<String>,
}

#[tauri::command]
pub(crate) fn set_ssh_tunnel(
    app: AppHandle,
    state: State<'_, GuiState>,
    change: SshPatch,
) -> Result<SshTunnelView, String> {
    use serde_json::Value;
    let before = state.config.get().remote;
    let mut patch: Vec<(&str, Value)> = Vec::new();
    if let Some(h) = change.host {
        let h = h.trim();
        let host = if h.is_empty() {
            String::new()
        } else {
            core::ssh_host(h)?
        };
        // A password belongs to the server it was typed for.
        if host != before.ssh_host.trim() {
            forget_password();
        }
        patch.push(("remote.ssh_host", Value::String(host)));
    }
    if let Some(d) = change.domain {
        let d = d.trim();
        let url = if d.is_empty() {
            String::new()
        } else {
            let port = core::https_port_of_public_url(&before.public_url);
            core::site_url(&core::ssh_domain(d)?, port)
        };
        patch.push(("remote.public_url", Value::String(url)));
    }
    if let Some(p) = change.remote_port {
        patch.push((
            "remote.ssh_remote_port",
            Value::from(core::ssh_remote_port(p)?),
        ));
    }
    if let Some(e) = change.email {
        let email = core::ssh_email(&e)?.unwrap_or_default();
        patch.push(("remote.ssh_email", Value::String(email)));
    }
    if let Some(s) = change.setup {
        patch.push(("remote.ssh_setup", Value::String(s)));
    }
    if let Some(p) = change.path {
        patch.push(("remote.ssh_path", Value::String(p.trim().to_string())));
    }
    if let Some(on) = change.on {
        let mode = if on { "ssh" } else { "off" };
        patch.push(("remote.tunnel", Value::String(mode.into())));
    }
    state.config.set_json(&patch).map_err(|e| e.to_string())?;
    if let Some(pw) = change.password {
        let host = state.config.get().remote.ssh_host.trim().to_string();
        *SSH_PASSWORD.lock().unwrap() =
            (!pw.is_empty() && !host.is_empty()).then(|| (host, Arc::new(ssh::Secret::new(pw))));
        // What the checks found and the tunnel's login were without it.
        *SSH_CHECKS.lock().unwrap() = None;
        if state.config.get().remote.tunnel == "ssh" {
            apply(&app, crate::remote::listening(), true);
        }
    }
    crate::remote::apply(&app);
    Ok(ssh_view(&app))
}

/// Run the checklist's checks: the server over ssh (never a prompt: keys,
/// or the password typed for it), what it runs and listens on, the domain's
/// DNS against the server's address, and — once the tunnel is up — the
/// public address. Blocking.
fn run_ssh_checks(cfg: &Remote) -> core::SshChecks {
    let mut checks = core::SshChecks::default();
    let Ok(host) = core::ssh_host(&cfg.ssh_host) else {
        return checks;
    };
    let Some(bin) = ssh::find(&cfg.ssh_path) else {
        checks.server = Some(Err(
            "ssh was not found: name its binary under Advanced.".into()
        ));
        return checks;
    };
    let domain = core::domain_of_public_url(&cfg.public_url);
    // Without a domain there is nothing to look for: `true` only logs in.
    let probe = domain
        .as_deref()
        .and_then(|d| core::server_probe_command(d, cfg.ssh_remote_port).ok())
        .unwrap_or_else(|| "echo clash-probe".into());
    match ssh::ask_server(&bin, &host, &probe, &ssh_credentials(&host)) {
        Ok(out) => {
            let found = core::parse_server_probe(&out);
            checks.server = Some(if found.there {
                Ok(())
            } else {
                Err("the server answered something unexpected: is a login shell there?".into())
            });
            if domain.is_some() {
                checks.proxy = Some(found.proxy);
                checks.ports = Some(core::choose_server_ports(&found, cfg.ssh_remote_port));
                checks.os = Some(found.os);
            }
        }
        Err(f) => {
            checks.wants_password = f.password;
            checks.server = Some(Err(f.message));
        }
    }
    let Some(domain) = domain else { return checks };
    let server_name = ssh::config_hostname(&bin, &host)
        .unwrap_or_else(|| host.rsplit('@').next().unwrap_or(&host).to_string());
    checks.dns = Some(core::dns_verdict(
        &domain,
        &ssh::resolve(&domain),
        &ssh::resolve(&server_name),
    ));
    if online_url().is_some() {
        let port = core::https_port_of_public_url(&cfg.public_url);
        let (code, body) = ssh::fetch(&format!("{}/api/status", core::site_url(&domain, port)));
        checks.public = Some(core::public_answer(code, &body, port));
    }
    checks
}

/// Make the public address carry the port the server serves on.
fn set_https_port(state: &GuiState, https_port: u16) -> Result<(), String> {
    let cfg = state.config.get().remote;
    let Some(domain) = core::domain_of_public_url(&cfg.public_url) else {
        return Ok(());
    };
    if core::https_port_of_public_url(&cfg.public_url) == https_port {
        return Ok(());
    }
    let url = core::site_url(&domain, https_port);
    state
        .config
        .set_json(&[("remote.public_url", serde_json::Value::String(url))])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The Connections entry's Check: run the checks, then the view. A server
/// clash already set up names its port, which the address follows.
#[tauri::command]
pub(crate) async fn check_ssh_tunnel(app: AppHandle) -> Result<SshTunnelView, String> {
    let state = app.state::<GuiState>();
    let cfg = state.config.get().remote;
    let key = checks_key(&cfg);
    let checks = tauri::async_runtime::spawn_blocking(move || run_ssh_checks(&cfg))
        .await
        .map_err(|e| e.to_string())?;
    let serving = match (&checks.proxy, &checks.ports) {
        (Some(true), Some(Ok(p))) => Some(p.https),
        _ => None,
    };
    *SSH_CHECKS.lock().unwrap() = Some((key, checks));
    if let Some(port) = serving {
        set_https_port(&state, port)?;
        crate::remote::apply(&app);
    }
    Ok(ssh_view(&app))
}

/// "Set up my server": a terminal tab that sends the shown script to the
/// server and runs it there, with a tty so `sudo` and the script can ask.
/// A password typed into clash answers ssh's own prompt. Returns the
/// terminal's session id.
#[tauri::command]
pub(crate) async fn ssh_tunnel_setup(
    app: AppHandle,
    state: State<'_, GuiState>,
    cols: u16,
    rows: u16,
) -> Result<String, String> {
    let cfg = state.config.get().remote;
    let host = core::ssh_host(&cfg.ssh_host)?;
    let files = server_files(&cfg)?;
    let script = files
        .script
        .ok_or_else(|| files.script_error.unwrap_or_default())?;
    let bin = ssh::find(&cfg.ssh_path).ok_or("ssh was not found")?;
    let dir = crate::remote::data_dir().join("tunnel-setup");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let local = dir.join("run.sh");
    let run = core::setup_terminal_script(&bin.to_string_lossy(), &host, &script)?;
    clash::infrastructure::fs::atomic::write_atomic(&local, run.as_bytes())
        .map_err(|e| e.to_string())?;
    // The page will be served where the script puts it.
    set_https_port(&state, files.https_port)?;
    crate::remote::apply(&app);
    let askpass = ssh_credentials(&host)
        .askpass("force")
        .map_err(|e| e.to_string())?;
    let env: std::collections::HashMap<String, String> = askpass
        .as_ref()
        .map(|a| a.env.iter().cloned().collect())
        .unwrap_or_default();
    let session_id = format!(
        "{}{}",
        clash::application::session_list::SHELL_TERMINAL_ID_PREFIX,
        uuid::Uuid::now_v7()
    );
    let mut control = state.control.lock().await;
    crate::ensure_connected(&mut control).await;
    control
        .create_session(
            &session_id,
            "/bin/sh",
            &[local.to_string_lossy().into_owned()],
            None,
            Some("server setup".to_string()),
            cols,
            rows,
            env,
            // sh and ssh keep the cooked terminal; ssh -t sets its own.
            false,
        )
        .await
        .map_err(|e| format!("Failed to open the setup terminal: {e}"))?;
    // The terminal's ssh asks once, on its own time.
    if let Some(a) = askpass {
        a.pipe.detach();
    }
    Ok(session_id)
}
