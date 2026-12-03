//! The remote page's ngrok tunnel, run by clash while the server is on.
//! `remote::apply` calls [`apply`] after every server change; the process is
//! `infrastructure::ngrok`, the pure half `application::tunnel`. Design:
//! `docs/remote.md` → *From anywhere*.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use clash::application::tunnel::{self as core, NgrokEvent};
use clash::infrastructure::ngrok::{self, Ngrok};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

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
}

struct Running {
    ngrok: Arc<Ngrok>,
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
    }
}

fn reconcile(app: &AppHandle, listening: Option<SocketAddr>, force: bool) {
    let cfg = app.state::<GuiState>().config.get().remote;
    let wanted = cfg.enabled && cfg.tunnel == "ngrok";
    let Some(listening) = listening.filter(|_| wanted) else {
        stop();
        return set(app, off("off", None));
    };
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
    {
        let mut t = TUNNEL.lock().unwrap();
        if !t.swept {
            t.swept = true;
            ngrok::stop_stale(&pid_file());
        }
    }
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
                ngrok: Arc::new(n),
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
                }
            }
            NgrokEvent::Reconnecting(why) => {
                tracing::warn!("remote: ngrok lost its session, retrying: {why}");
                TunnelStatus {
                    state: "reconnecting",
                    url,
                    error: Some(why),
                    previous: t.status.previous.clone(),
                }
            }
            // Back after a drop: the tunnel keeps its address.
            NgrokEvent::Connected if t.status.state == "reconnecting" && url.is_some() => {
                TunnelStatus {
                    state: "online",
                    url,
                    error: None,
                    previous: t.status.previous.clone(),
                }
            }
            NgrokEvent::Failed(why) => TunnelStatus {
                state: "error",
                url: None,
                error: Some(why),
                previous: None,
            },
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

/// Stop ngrok, waiting for it to go. Bumps the generation first, so its exit
/// does not read as a failure.
pub(crate) fn stop() {
    let running = {
        let mut t = TUNNEL.lock().unwrap();
        t.generation += 1;
        t.running.take()
    };
    if let Some(r) = running {
        r.ngrok.stop(STOP_GRACE);
        let _ = std::fs::remove_file(pid_file());
        tracing::info!("remote: stopped ngrok");
    }
}

/// Settings' Retry: start it again with the current settings.
#[tauri::command]
pub(crate) fn retry_remote_tunnel(app: AppHandle) {
    let listening = crate::remote::listening();
    apply(&app, listening, true);
}
