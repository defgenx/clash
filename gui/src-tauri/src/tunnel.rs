//! The remote page's tunnel, run by clash while the server is on: ngrok, or
//! `ssh -R` to the user's own server. `remote::apply` calls [`apply`] after
//! every server change; the processes are `infrastructure::{ngrok,
//! ssh_tunnel}`, the pure half `application::tunnel`. Design:
//! `docs/remote.md` → *From anywhere*.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use clash::application::tunnel::{self as core, NgrokEvent};
use clash::infrastructure::ngrok::{self, Ngrok};
use clash::infrastructure::ssh_tunnel::{self as ssh, SshEvent, SshTunnel};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::GuiState;

/// What the tunnel is doing, as Settings shows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TunnelStatus {
    /// `off` | `missing` | `starting` | `online` | `reconnecting` | `error`.
    pub state: &'static str,
    /// The public origin, once ngrok reported it.
    pub url: Option<String>,
    pub error: Option<String>,
    /// The address the tunnel had before, when this start gave another one:
    /// devices paired there must pair again.
    pub previous: Option<String>,
    /// When a dropped ssh tunnel starts again (epoch ms).
    pub retry_at: Option<i64>,
    /// The own server refused for want of a password: the GUI asks for one.
    pub needs_password: bool,
}

enum Proc {
    Ngrok(Arc<Ngrok>),
    Ssh(Arc<SshTunnel>),
}

struct Running {
    proc: Proc,
    /// What it was started with; a change restarts it.
    key: (PathBuf, Vec<String>, String),
}

struct Tunnel {
    running: Option<Running>,
    status: TunnelStatus,
    /// Bumped on every start, so a stopped process's late events change nothing.
    generation: u64,
    /// The pid file of a crashed clash was checked.
    swept: bool,
}

static TUNNEL: Mutex<Tunnel> = Mutex::new(Tunnel {
    running: None,
    status: TunnelStatus {
        state: "off",
        url: None,
        error: None,
        previous: None,
        retry_at: None,
        needs_password: false,
    },
    generation: 0,
    swept: false,
});

/// Serializes reconciles: they run on threads of their own, since stopping
/// ngrok waits for it.
static RECONCILE: Mutex<()> = Mutex::new(());

const STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

fn pid_file() -> PathBuf {
    crate::remote::data_dir().join("ngrok.pid")
}

fn ssh_pid_file() -> PathBuf {
    crate::remote::data_dir().join("ssh-tunnel.pid")
}

/// The address ngrok last gave this clash: what an empty domain resolves to
/// (on current accounts, the account's static dev domain).
fn url_file() -> PathBuf {
    crate::remote::data_dir().join("ngrok-url")
}

pub(crate) fn last_url() -> Option<String> {
    let url = std::fs::read_to_string(url_file()).ok()?;
    let url = url.trim();
    url.starts_with("https://").then(|| url.to_string())
}

pub(crate) fn status() -> TunnelStatus {
    TUNNEL.lock().unwrap().status.clone()
}

/// The public origin while the tunnel is up.
pub(crate) fn online_url() -> Option<String> {
    let t = TUNNEL.lock().unwrap();
    (t.status.state == "online")
        .then(|| t.status.url.clone())
        .flatten()
}

/// The ngrok `remote.ngrok_path` names (or the one found), and its version.
pub(crate) fn detect(configured: &str) -> Option<(PathBuf, Option<String>)> {
    static VERSIONS: Mutex<Vec<(PathBuf, Option<String>)>> = Mutex::new(Vec::new());
    let bin = ngrok::find(configured)?;
    let mut known = VERSIONS.lock().unwrap();
    if let Some((_, v)) = known.iter().find(|(p, _)| *p == bin) {
        return Some((bin, v.clone()));
    }
    let v = ngrok::version(&bin);
    known.push((bin.clone(), v.clone()));
    Some((bin, v))
}

/// Make the tunnel match the settings and the server: start, stop or restart
/// ngrok. `force` restarts it even when nothing changed (Settings' Retry).
/// Returns at once; the work runs on a thread.
pub(crate) fn apply(app: &AppHandle, listening: Option<SocketAddr>, force: bool) {
    static LEGACY: std::sync::Once = std::sync::Once::new();
    LEGACY.call_once(|| ssh::remove_saved_password(&crate::remote::data_dir()));
    let app = app.clone();
    std::thread::spawn(move || {
        let _one = RECONCILE.lock().unwrap();
        reconcile(&app, listening, force);
    });
}

fn set(app: &AppHandle, status: TunnelStatus) {
    let changed = {
        let mut t = TUNNEL.lock().unwrap();
        let changed = t.status != status;
        t.status = status;
        changed
    };
    if changed {
        let _ = app.emit("remote-tunnel", ());
    }
}

fn off(state: &'static str, error: Option<String>) -> TunnelStatus {
    TunnelStatus {
        state,
        url: None,
        error,
        previous: None,
        retry_at: None,
        needs_password: false,
    }
}

fn reconcile(app: &AppHandle, listening: Option<SocketAddr>, force: bool) {
    let cfg = app.state::<GuiState>().config.get().remote;
    let wanted = cfg.enabled && matches!(cfg.tunnel.as_str(), "ngrok" | "ssh");
    let Some(listening) = listening.filter(|_| wanted) else {
        stop();
        return set(app, off("off", None));
    };
    if cfg.tunnel == "ssh" {
        return reconcile_ssh(app, &cfg, listening, force);
    }
    let domain = match core::ngrok_domain(&cfg.ngrok_domain) {
        Ok(d) => d,
        Err(e) => {
            stop();
            return set(app, off("error", Some(e)));
        }
    };
    let Some((bin, _)) = detect(&cfg.ngrok_path) else {
        stop();
        return set(app, off("missing", None));
    };
    let overlay = crate::remote::data_dir().join("ngrok-clash.yml");
    if let Err(e) = std::fs::write(&overlay, core::NGROK_OVERLAY) {
        stop();
        let msg = format!("could not write {}: {e}", overlay.display());
        return set(app, off("error", Some(msg)));
    }
    let configs: Vec<String> = ngrok::default_config()
        .into_iter()
        .chain([overlay])
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let args = core::ngrok_args(
        &core::ngrok_upstream(&listening),
        domain.as_deref(),
        &configs,
    );
    let key = (bin.clone(), args.clone(), cfg.ngrok_authtoken.clone());
    {
        let t = TUNNEL.lock().unwrap();
        // The same ngrok: leave it, whatever it is doing. A failed one waits
        // for a change or a Retry — never a restart loop against a refusal.
        let same = t.running.as_ref().is_some_and(|r| r.key == key);
        let failed = t.status.state == "error";
        if !force && (same || (failed && t.running.is_none() && same_as_last(&key))) {
            return;
        }
    }
    stop();
    sweep_stale();
    remember(&key);
    set(app, off("starting", None));
    let generation = {
        let mut t = TUNNEL.lock().unwrap();
        t.generation += 1;
        t.generation
    };
    let (app_ev, app_exit) = (app.clone(), app.clone());
    let started = ngrok::start(
        &bin,
        &args,
        Some(cfg.ngrok_authtoken.as_str()),
        move |ev| on_event(&app_ev, generation, ev),
        move |why| on_exit(&app_exit, generation, why),
    );
    match started {
        Ok(n) => {
            let _ = std::fs::write(pid_file(), n.pid.to_string());
            tracing::info!(
                "remote: started ngrok (pid {}) for {}",
                n.pid,
                core::ngrok_upstream(&listening)
            );
            TUNNEL.lock().unwrap().running = Some(Running {
                proc: Proc::Ngrok(Arc::new(n)),
                key,
            });
        }
        Err(e) => {
            tracing::warn!("remote: could not start {}: {e}", bin.display());
            set(
                app,
                off(
                    "error",
                    Some(format!("could not start {}: {e}", bin.display())),
                ),
            );
        }
    }
}

/// Once per process: stop what a crashed clash left running.
fn sweep_stale() {
    let mut t = TUNNEL.lock().unwrap();
    if !t.swept {
        t.swept = true;
        ngrok::stop_stale(&pid_file());
        ssh::stop_stale(&ssh_pid_file());
    }
}

/// Keep `ssh -R` up to the user's server. The server side (a proxy serving
/// `remote.public_url`) is theirs; clash only holds the tunnel.
fn reconcile_ssh(
    app: &AppHandle,
    cfg: &clash::infrastructure::config::Remote,
    listening: SocketAddr,
    force: bool,
) {
    let fail = |app: &AppHandle, state: &'static str, why: String| {
        stop();
        set(app, off(state, Some(why)));
    };
    let plan = (|| {
        let host = core::ssh_host(&cfg.ssh_host)
            .map_err(|_| "name your server (user@host or an ssh alias)".to_string())?;
        let domain = core::domain_of_public_url(&cfg.public_url)
            .ok_or("name your domain (clash.example.com)")?;
        let port = core::ssh_remote_port(cfg.ssh_remote_port.into())?;
        let upstream = core::ssh_upstream(&listening)?;
        Ok::<_, String>((host, domain, port, upstream))
    })();
    let (host, domain, port, upstream) = match plan {
        Ok(p) => p,
        Err(e) => return fail(app, "error", e),
    };
    let Some(bin) = ssh::find(&cfg.ssh_path) else {
        stop();
        return set(app, off("missing", None));
    };
    let creds = ssh_credentials(&host);
    let args = core::ssh_args(&host, port, &upstream, creds.login());
    let url = core::site_url(&domain, core::https_port_of_public_url(&cfg.public_url));
    // The address rides the key: a new one is a new address to report.
    let key = (bin.clone(), args.clone(), url.clone());
    {
        let t = TUNNEL.lock().unwrap();
        let same = t.running.as_ref().is_some_and(|r| r.key == key);
        let failed = t.status.state == "error";
        if !force && (same || (failed && t.running.is_none() && same_as_last(&key))) {
            return;
        }
    }
    stop();
    sweep_stale();
    remember(&key);
    set(app, off("starting", None));
    let generation = {
        let mut t = TUNNEL.lock().unwrap();
        t.generation += 1;
        t.generation
    };
    let app_ev = app.clone();
    let login = creds.login();
    let started = ssh::run(
        &bin,
        &args,
        &host,
        &creds,
        |attempt| std::time::Duration::from_secs(core::ssh_backoff_secs(attempt)),
        move |ev| on_ssh_event(&app_ev, generation, &url, login, ev),
        |pid| {
            let _ = std::fs::write(ssh_pid_file(), pid.to_string());
        },
    );
    match started {
        Ok(tunnel) => {
            tracing::info!("remote: started the ssh tunnel to {host} for {upstream}");
            let mut t = TUNNEL.lock().unwrap();
            // It may have failed for good before this line: keep no handle then.
            if t.generation == generation && !tunnel.done() {
                t.running = Some(Running {
                    proc: Proc::Ssh(Arc::new(tunnel)),
                    key,
                });
            }
        }
        Err(e) => fail(
            app,
            "error",
            format!("could not start {}: {e}", bin.display()),
        ),
    }
}

fn on_ssh_event(app: &AppHandle, generation: u64, url: &str, login: core::SshLogin, ev: SshEvent) {
    let next = {
        let mut t = TUNNEL.lock().unwrap();
        if t.generation != generation {
            return;
        }
        match ev {
            // A reconnect keeps saying why it reconnects until it is up.
            SshEvent::Connecting if t.status.state == "reconnecting" => return,
            SshEvent::Connecting => off("starting", None),
            SshEvent::Online => {
                tracing::info!("remote: ssh tunnel up, serving {url}");
                TunnelStatus {
                    state: "online",
                    url: Some(url.to_string()),
                    error: None,
                    previous: None,
                    retry_at: None,
                    needs_password: false,
                }
            }
            SshEvent::Retrying { why, secs } => {
                tracing::warn!("remote: ssh tunnel dropped, retrying in {secs}s: {why}");
                TunnelStatus {
                    state: "reconnecting",
                    url: None,
                    error: Some(why),
                    previous: None,
                    retry_at: Some(clash::infrastructure::clock::now_ms() + secs as i64 * 1000),
                    needs_password: false,
                }
            }
            SshEvent::Failed { why, password } => {
                tracing::warn!("remote: ssh tunnel stopped: {why}");
                t.running = None;
                let _ = std::fs::remove_file(ssh_pid_file());
                // A refused password is not kept for the next try.
                if password && login == core::SshLogin::Password {
                    forget_password();
                }
                TunnelStatus {
                    needs_password: password,
                    ..off("error", Some(why))
                }
            }
        }
    };
    set(app, next);
}

/// The key of the last start, so a failed start is not retried by an
/// unrelated settings change (a new device limit) with the same inputs.
static LAST_KEY: Mutex<Option<(PathBuf, Vec<String>, String)>> = Mutex::new(None);

fn remember(key: &(PathBuf, Vec<String>, String)) {
    *LAST_KEY.lock().unwrap() = Some(key.clone());
}

fn same_as_last(key: &(PathBuf, Vec<String>, String)) -> bool {
    LAST_KEY.lock().unwrap().as_ref() == Some(key)
}

fn on_event(app: &AppHandle, generation: u64, ev: NgrokEvent) {
    let next = {
        let t = TUNNEL.lock().unwrap();
        if t.generation != generation {
            return;
        }
        let url = t.status.url.clone();
        match ev {
            NgrokEvent::Online(url) => {
                tracing::info!("remote: ngrok tunnel online at {url}");
                let previous = last_url().filter(|prev| *prev != url);
                let _ = std::fs::write(url_file(), &url);
                TunnelStatus {
                    state: "online",
                    url: Some(url),
                    error: None,
                    previous,
                    retry_at: None,
                    needs_password: false,
                }
            }
            NgrokEvent::Reconnecting(why) => {
                tracing::warn!("remote: ngrok lost its session, retrying: {why}");
                TunnelStatus {
                    state: "reconnecting",
                    url,
                    error: Some(why),
                    previous: t.status.previous.clone(),
                    retry_at: None,
                    needs_password: false,
                }
            }
            // Back after a drop: the tunnel keeps its address.
            NgrokEvent::Connected if t.status.state == "reconnecting" && url.is_some() => {
                TunnelStatus {
                    state: "online",
                    url,
                    error: None,
                    previous: t.status.previous.clone(),
                    retry_at: None,
                    needs_password: false,
                }
            }
            NgrokEvent::Failed(why) => off("error", Some(why)),
            _ => return,
        }
    };
    set(app, next);
}

fn on_exit(app: &AppHandle, generation: u64, why: Option<String>) {
    {
        let mut t = TUNNEL.lock().unwrap();
        if t.generation != generation {
            return;
        }
        t.running = None;
    }
    let _ = std::fs::remove_file(pid_file());
    let why = why.unwrap_or_else(|| "ngrok exited".to_string());
    tracing::warn!("remote: ngrok exited: {why}");
    set(app, off("error", Some(why)));
}

/// Stop the tunnel, waiting for it to go. Bumps the generation first, so
/// its exit does not read as a failure.
pub(crate) fn stop() {
    let running = {
        let mut t = TUNNEL.lock().unwrap();
        t.generation += 1;
        t.running.take()
    };
    match running.map(|r| r.proc) {
        Some(Proc::Ngrok(n)) => {
            n.stop(STOP_GRACE);
            let _ = std::fs::remove_file(pid_file());
            tracing::info!("remote: stopped ngrok");
        }
        Some(Proc::Ssh(t)) => {
            t.stop(STOP_GRACE);
            let _ = std::fs::remove_file(ssh_pid_file());
            tracing::info!("remote: stopped the ssh tunnel");
        }
        None => {}
    }
}

/// Settings' Retry: start it again with the current settings.
#[tauri::command]
pub(crate) fn retry_remote_tunnel(app: AppHandle) {
    let listening = crate::remote::listening();
    apply(&app, listening, true);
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
fn checks_key(cfg: &clash::infrastructure::config::Remote) -> String {
    format!(
        "{}|{}|{}",
        cfg.ssh_host.trim(),
        core::domain_of_public_url(&cfg.public_url).unwrap_or_default(),
        cfg.ssh_remote_port
    )
}

fn ssh_checks(cfg: &clash::infrastructure::config::Remote) -> core::SshChecks {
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

fn server_files(cfg: &clash::infrastructure::config::Remote) -> Result<ServerFiles, String> {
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
fn run_ssh_checks(cfg: &clash::infrastructure::config::Remote) -> core::SshChecks {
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
    std::fs::write(&local, run).map_err(|e| e.to_string())?;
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
