//! The remote page's tunnel, run by clash while the server is on. One
//! lifecycle — start, keep, restart on a change, stop — over a [`Provider`]
//! per way of going online: [`tailscale`], [`cloudflare`], [`ngrok`] and
//! [`ssh`] (the user's own server). `remote::apply` calls [`apply`] after
//! every server change; the processes are `infrastructure::{tailscale,
//! cloudflared, ngrok, ssh_tunnel}`, the pure half `application::{tunnel,
//! tunnel_services}`. Design: `docs/remote.md` → *From anywhere*.

mod cloudflare;
pub(crate) mod ngrok;
pub(crate) mod ssh;
mod tailscale;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use clash::infrastructure::config::Remote;
use clash::infrastructure::tunnel_proc::Supervised;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::GuiState;

pub(crate) use ngrok::{detect, last_url};
pub(crate) use ssh::ssh_message;

/// What the tunnel is doing, as Settings shows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TunnelStatus {
    /// `off` | `missing` | `starting` | `online` | `reconnecting` | `error`.
    pub state: &'static str,
    /// The public origin, once the tunnel reported it.
    pub url: Option<String>,
    pub error: Option<String>,
    /// The address the tunnel had before, when this start gave another one:
    /// devices paired there must pair again.
    pub previous: Option<String>,
    /// When a dropped ssh tunnel starts again (epoch ms).
    pub retry_at: Option<i64>,
    /// The own server refused for want of a password: the GUI asks for one.
    pub needs_password: bool,
    /// The page that fixes `error` (a Tailscale admin setting).
    pub link: Option<String>,
}

/// One way of putting the remote page online. The lifecycle is shared; a
/// provider only says what the settings ask it to run, and runs it.
trait Provider: Sync {
    /// Its `remote.tunnel` value.
    fn id(&self) -> &'static str;

    /// What the settings ask for, or the status saying why not
    /// (`missing`, `error`). Cheap: an unchanged start is left alone.
    fn prepare(&self, cfg: &Remote, listening: SocketAddr) -> Result<Prepared, Refusal>;

    /// Stop what a crashed clash left running.
    fn sweep(&self) {}
}

/// A start the settings ask for.
struct Prepared {
    /// What it starts with; a change restarts it.
    key: Key,
    launch: Box<dyn Launch>,
}

/// The start itself. It reports through `report`, which ignores it once a
/// newer start owns the tunnel; a refusal is the status to show.
trait Launch: Send {
    fn launch(self: Box<Self>, report: Reporter) -> Result<Arc<dyn Handle>, Refusal>;
}

/// A running tunnel.
trait Handle: Send + Sync {
    /// Stop it, waiting for it to go.
    fn stop(&self);
    /// It already ended (it failed before it was kept).
    fn done(&self) -> bool {
        false
    }
}

/// Why a tunnel does not start: the status to show.
type Refusal = Box<TunnelStatus>;

fn refuse(state: &'static str, error: Option<String>) -> Refusal {
    Box::new(off(state, error))
}

/// The binary, its arguments, and what else decides the start.
type Key = (PathBuf, Vec<String>, String);

const PROVIDERS: &[&dyn Provider] = &[
    &ngrok::Ngrok,
    &ssh::OwnServer,
    &tailscale::Tailscale,
    &cloudflare::Cloudflare,
];

struct Running {
    handle: Arc<dyn Handle>,
    key: Key,
}

struct Tunnel {
    running: Option<Running>,
    status: TunnelStatus,
    /// Bumped on every start, so a stopped tunnel's late events change nothing.
    generation: u64,
    /// What a crashed clash left was checked.
    swept: bool,
    /// The key of the last start, so a failed start is not retried by an
    /// unrelated settings change (a new device limit) with the same inputs.
    last_key: Option<Key>,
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
        link: None,
    },
    generation: 0,
    swept: false,
    last_key: None,
});

/// Serializes reconciles: they run on threads of their own, since stopping
/// a tunnel waits for it.
static RECONCILE: Mutex<()> = Mutex::new(());

const STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

/// How a start reports what happens to it.
#[derive(Clone)]
struct Reporter {
    app: AppHandle,
    generation: u64,
}

impl Reporter {
    /// It is still the tunnel's current start.
    fn current(&self) -> bool {
        TUNNEL.lock().unwrap().generation == self.generation
    }

    fn set(&self, status: TunnelStatus) {
        self.update(|_| Some(status));
    }

    /// Change the status from the tunnel as it is, unless a newer start owns
    /// it; `None` leaves it as it is.
    fn update(&self, f: impl FnOnce(&mut Tunnel) -> Option<TunnelStatus>) {
        let next = {
            let mut t = TUNNEL.lock().unwrap();
            if t.generation != self.generation {
                return;
            }
            f(&mut t)
        };
        if let Some(status) = next {
            set(&self.app, status);
        }
    }

    /// The tunnel ended on its own: drop it and say why.
    fn ended(&self, name: &str, pid_file: &Path, why: Option<String>) {
        let why = why.unwrap_or_else(|| format!("{name} exited"));
        self.update(|t| {
            t.running = None;
            let _ = std::fs::remove_file(pid_file);
            tracing::warn!("remote: {name} exited: {why}");
            Some(off("error", Some(why)))
        });
    }
}

/// A process clash runs and stops, with its pid file for the sweep.
struct Process {
    name: &'static str,
    proc: Supervised,
    pid_file: PathBuf,
}

impl Process {
    fn kept(name: &'static str, proc: Supervised, pid_file: PathBuf) -> Arc<dyn Handle> {
        let _ = std::fs::write(&pid_file, proc.pid.to_string());
        tracing::info!("remote: started {name} (pid {})", proc.pid);
        Arc::new(Process {
            name,
            proc,
            pid_file,
        })
    }
}

impl Handle for Process {
    fn stop(&self) {
        self.proc.stop(STOP_GRACE);
        let _ = std::fs::remove_file(&self.pid_file);
        tracing::info!("remote: stopped {}", self.name);
    }

    fn done(&self) -> bool {
        self.proc.exited()
    }
}

fn data_file(name: &str) -> PathBuf {
    crate::remote::data_dir().join(name)
}

/// Record the address a start was given; the one before it, when it
/// differs, is returned: devices paired there must pair again.
fn note_address(file: &Path, url: &str) -> Option<String> {
    let prev = std::fs::read_to_string(file)
        .ok()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty() && p != url);
    let _ = std::fs::write(file, url);
    prev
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

/// Make the tunnel match the settings and the server: start, stop or
/// restart it. `force` restarts it even when nothing changed (Settings'
/// Retry). Returns at once; the work runs on a thread.
pub(crate) fn apply(app: &AppHandle, listening: Option<SocketAddr>, force: bool) {
    static LEGACY: std::sync::Once = std::sync::Once::new();
    LEGACY.call_once(|| {
        clash::infrastructure::ssh_tunnel::remove_saved_password(&crate::remote::data_dir())
    });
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

/// Why a process could not be started.
fn not_started(bin: &Path, e: std::io::Error) -> Refusal {
    refuse(
        "error",
        Some(format!("could not start {}: {e}", bin.display())),
    )
}

fn off(state: &'static str, error: Option<String>) -> TunnelStatus {
    TunnelStatus {
        state,
        error,
        ..TunnelStatus::default()
    }
}

fn online(url: String, previous: Option<String>) -> TunnelStatus {
    TunnelStatus {
        url: Some(url),
        previous,
        ..off("online", None)
    }
}

fn reconcile(app: &AppHandle, listening: Option<SocketAddr>, force: bool) {
    let cfg = app.state::<GuiState>().config.get().remote;
    let provider = PROVIDERS.iter().find(|p| p.id() == cfg.tunnel);
    let (Some(listening), Some(provider)) = (listening.filter(|_| cfg.enabled), provider) else {
        stop();
        return set(app, off("off", None));
    };
    let Prepared { key, launch } = match provider.prepare(&cfg, listening) {
        Ok(p) => p,
        Err(status) => {
            stop();
            return set(app, *status);
        }
    };
    if unchanged(&key, force) {
        return;
    }
    let generation = begin(app, &key);
    let report = Reporter {
        app: app.clone(),
        generation,
    };
    match launch.launch(report) {
        Ok(handle) => {
            let mut t = TUNNEL.lock().unwrap();
            // It may have ended, or been replaced or stopped, before this line;
            // one nobody keeps is stopped here, or nothing ever would.
            if t.generation == generation && !handle.done() {
                t.running = Some(Running { handle, key });
            } else {
                drop(t);
                handle.stop();
            }
        }
        Err(status) => {
            tracing::warn!(
                "remote: the {} tunnel did not start: {}",
                provider.id(),
                status.error.as_deref().unwrap_or("")
            );
            if TUNNEL.lock().unwrap().generation == generation {
                set(app, *status);
            }
        }
    }
}

/// The same start as last time and not forced: leave it, whatever it is
/// doing. A failed one waits for a change or a Retry — never a restart loop
/// against a refusal.
fn unchanged(key: &Key, force: bool) -> bool {
    let t = TUNNEL.lock().unwrap();
    let same = t.running.as_ref().is_some_and(|r| r.key == *key);
    let failed = t.status.state == "error" && t.running.is_none();
    !force && (same || (failed && t.last_key.as_ref() == Some(key)))
}

/// Stop what runs and start a new generation for `key`.
fn begin(app: &AppHandle, key: &Key) -> u64 {
    stop();
    sweep_stale();
    set(app, off("starting", None));
    let mut t = TUNNEL.lock().unwrap();
    t.last_key = Some(key.clone());
    t.generation += 1;
    t.generation
}

/// Once per process: stop what a crashed clash left running.
fn sweep_stale() {
    let first = {
        let mut t = TUNNEL.lock().unwrap();
        !std::mem::replace(&mut t.swept, true)
    };
    if first {
        PROVIDERS.iter().for_each(|p| p.sweep());
    }
}

/// Stop the tunnel, waiting for it to go. Bumps the generation first, so
/// its exit does not read as a failure.
pub(crate) fn stop() {
    let running = {
        let mut t = TUNNEL.lock().unwrap();
        t.generation += 1;
        t.running.take()
    };
    if let Some(r) = running {
        r.handle.stop();
    }
}

/// At quit: stop the tunnel once a start in flight has returned (it then
/// stops what it started, being no longer current), waiting at most a while.
pub(crate) fn shutdown() {
    const WAIT: std::time::Duration = std::time::Duration::from_secs(5);
    TUNNEL.lock().unwrap().generation += 1;
    let until = std::time::Instant::now() + WAIT;
    while matches!(
        RECONCILE.try_lock(),
        Err(std::sync::TryLockError::WouldBlock)
    ) && std::time::Instant::now() < until
    {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    stop();
}

/// Settings' Retry: start it again with the current settings.
#[tauri::command]
pub(crate) fn retry_remote_tunnel(app: AppHandle) {
    let listening = crate::remote::listening();
    apply(&app, listening, true);
}
