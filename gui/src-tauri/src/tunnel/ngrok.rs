//! ngrok: `ngrok http` to the page, its address read from its log.
//! `docs/remote.md` → *ngrok*.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use clash::application::tunnel::{self as core, NgrokEvent};
use clash::infrastructure::config::Remote;
use clash::infrastructure::ngrok;

use super::{
    data_file, not_started, note_address, off, refuse, Handle, Launch, Prepared, Process, Provider,
    Refusal, Reporter, TunnelStatus,
};

pub(super) struct Ngrok;

fn pid_file() -> PathBuf {
    data_file("ngrok.pid")
}

/// The address ngrok last gave this clash: what an empty domain resolves to
/// (on current accounts, the account's static dev domain).
fn url_file() -> PathBuf {
    data_file("ngrok-url")
}

pub(crate) fn last_url() -> Option<String> {
    let url = std::fs::read_to_string(url_file()).ok()?;
    let url = url.trim();
    url.starts_with("https://").then(|| url.to_string())
}

/// The ngrok `remote.ngrok_path` names (or the one found), and its version.
pub(crate) fn detect(configured: &str) -> Option<(PathBuf, Option<String>)> {
    static VERSIONS: Mutex<Vec<(PathBuf, Option<String>)>> = Mutex::new(Vec::new());
    let bin = ngrok::find(configured)?;
    if let Some((_, v)) = VERSIONS.lock().unwrap().iter().find(|(p, _)| *p == bin) {
        return Some((bin, v.clone()));
    }
    // Asked off the lock: no other caller waits behind a slow binary.
    let v = ngrok::version(&bin);
    let mut known = VERSIONS.lock().unwrap();
    if !known.iter().any(|(p, _)| *p == bin) {
        known.push((bin.clone(), v.clone()));
    }
    Some((bin, v))
}

impl Provider for Ngrok {
    fn id(&self) -> &'static str {
        "ngrok"
    }

    fn prepare(&self, cfg: &Remote, listening: SocketAddr) -> Result<Prepared, Refusal> {
        let domain = core::ngrok_domain(&cfg.ngrok_domain).map_err(|e| refuse("error", Some(e)))?;
        let (bin, _) = detect(&cfg.ngrok_path).ok_or_else(|| refuse("missing", None))?;
        let overlay = data_file("ngrok-clash.yml");
        std::fs::write(&overlay, core::NGROK_OVERLAY).map_err(|e| {
            off(
                "error",
                Some(format!("could not write {}: {e}", overlay.display())),
            )
        })?;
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
        let token = cfg.ngrok_authtoken.clone();
        Ok(Prepared {
            key: (bin.clone(), args.clone(), token.clone()),
            launch: Box::new(Start { bin, args, token }),
        })
    }

    fn sweep(&self) {
        ngrok::stop_stale(&pid_file());
    }
}

struct Start {
    bin: PathBuf,
    args: Vec<String>,
    token: String,
}

impl Launch for Start {
    fn launch(self: Box<Self>, report: Reporter) -> Result<Arc<dyn Handle>, Refusal> {
        let (ev, exit) = (report.clone(), report);
        ngrok::start(
            &self.bin,
            &self.args,
            Some(self.token.as_str()),
            move |e| on_event(&ev, e),
            move |why| exit.ended("ngrok", &pid_file(), why),
        )
        .map(|n| Process::kept("ngrok", n, pid_file()))
        .map_err(|e| not_started(&self.bin, e))
    }
}

fn on_event(report: &Reporter, ev: NgrokEvent) {
    report.update(|t| {
        let st = &t.status;
        Some(match ev {
            NgrokEvent::Online(url) => {
                tracing::info!("remote: ngrok tunnel online at {url}");
                let previous = note_address(&url_file(), &url);
                super::online(url, previous)
            }
            NgrokEvent::Reconnecting(why) => {
                tracing::warn!("remote: ngrok lost its session, retrying: {why}");
                TunnelStatus {
                    state: "reconnecting",
                    error: Some(why),
                    ..st.clone()
                }
            }
            // Back after a drop: the tunnel keeps its address.
            NgrokEvent::Connected if st.state == "reconnecting" && st.url.is_some() => {
                TunnelStatus {
                    state: "online",
                    error: None,
                    ..st.clone()
                }
            }
            NgrokEvent::Failed(why) => off("error", Some(why)),
            _ => return None,
        })
    });
}
