//! Tailscale Serve (tailnet only) or Funnel (public): Tailscale serves the
//! page itself (`tailscale serve|funnel --bg`), clash only checks that it
//! still does. Nothing of the user's is replaced: a different page already
//! served at the machine's address refuses the start.
//! `docs/remote.md` → *Tailscale*.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use clash::application::tunnel as core;
use clash::application::tunnel_services as services;
use clash::infrastructure::config::Remote;
use clash::infrastructure::tailscale;

use super::{
    off, online, refuse, Handle, Launch, Prepared, Provider, Refusal, Reporter, TunnelStatus,
};

pub(super) struct Tailscale;

impl Provider for Tailscale {
    fn id(&self) -> &'static str {
        "tailscale"
    }

    fn prepare(&self, cfg: &Remote, listening: SocketAddr) -> Result<Prepared, Refusal> {
        let bin = tailscale::find(&cfg.tailscale_path).ok_or_else(|| refuse("missing", None))?;
        let upstream = core::loopback_upstream(&listening).map_err(|e| refuse("error", Some(e)))?;
        let target = services::tailscale_target(&upstream);
        let funnel = cfg.tailscale_funnel;
        let args = services::tailscale_serve_args(funnel, &target);
        Ok(Prepared {
            key: (bin.clone(), args, String::new()),
            launch: Box::new(Serve {
                bin,
                funnel,
                target,
                stopped: AtomicBool::new(false),
            }),
        })
    }
}

/// What clash asked Tailscale to serve, and the watch over it.
struct Serve {
    bin: PathBuf,
    funnel: bool,
    target: String,
    stopped: AtomicBool,
}

impl Launch for Serve {
    fn launch(self: Box<Self>, report: Reporter) -> Result<Arc<dyn Handle>, Refusal> {
        let serve: Arc<Serve> = Arc::from(self);
        let url = serve.up().map_err(|(why, link)| {
            Box::new(TunnelStatus {
                link,
                ..off("error", Some(why))
            })
        })?;
        tracing::info!("remote: tailscale serves {} at {url}", serve.target);
        report.set(online(url, None));
        let watch = serve.clone();
        std::thread::spawn(move || watch.watch(&report));
        Ok(serve)
    }
}

impl Serve {
    /// Check, then serve: the page's Tailscale address, or why not and the
    /// admin page that fixes it.
    fn up(&self) -> Result<String, (String, Option<String>)> {
        let me = tailscale::status(&self.bin).map_err(|e| (e, None))?;
        if let Some(block) = services::tailscale_blocker(&me, self.funnel) {
            return Err(block);
        }
        let served = tailscale::serve_status(&self.bin).map_err(|e| (e, None))?;
        if let Some(why) = services::tailscale_conflict(&served, &self.target) {
            return Err((why, None));
        }
        let funnel_on = services::tailscale_funnel_on(&served);
        if !services::tailscale_serves(&served, &self.target) || funnel_on != self.funnel {
            if funnel_on && !self.funnel {
                // Funnel stays on until it is turned off itself.
                let _ = tailscale::serve_off(&self.bin, true);
            }
            tailscale::serve(&self.bin, self.funnel, &self.target).map_err(|r| (r.why, r.link))?;
        }
        Ok(services::tailscale_url(&me.dns_name))
    }

    /// Stop serving the page, only while it is still clash's page there.
    fn withdraw(&self) {
        let ours = || {
            tailscale::serve_status(&self.bin)
                .is_ok_and(|st| services::tailscale_serves(&st, &self.target))
        };
        if !ours() {
            return;
        }
        if self.funnel {
            let _ = tailscale::serve_off(&self.bin, true);
            if !ours() {
                return;
            }
        }
        match tailscale::serve_off(&self.bin, false) {
            Ok(()) => tracing::info!("remote: stopped tailscale serve"),
            Err(e) => tracing::warn!("remote: tailscale serve could not be turned off: {e}"),
        }
    }

    /// Every 30 s while it is the current start: Tailscale still up, still
    /// serving the page. A drop reads as reconnecting; back, it serves again.
    fn watch(&self, report: &Reporter) {
        const EVERY: Duration = Duration::from_secs(30);
        let gone = || self.stopped.load(Ordering::SeqCst) || !report.current();
        loop {
            let until = Instant::now() + EVERY;
            while Instant::now() < until {
                if gone() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            let next = match self.up() {
                Ok(url) => online(url, None),
                Err((why, link)) => TunnelStatus {
                    link,
                    ..off("reconnecting", Some(why))
                },
            };
            if gone() {
                // A stop that ran meanwhile may have seen nothing to turn off
                // before `up` served the page again.
                if self.stopped.load(Ordering::SeqCst) {
                    self.withdraw();
                }
                return;
            }
            report.set(next);
        }
    }
}

impl Handle for Serve {
    /// Stop watching, and stop serving the page — only while it is still
    /// clash's page Tailscale serves.
    fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        self.withdraw();
    }
}
