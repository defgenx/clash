//! Cloudflare Tunnel: a quick tunnel (a new `*.trycloudflare.com` address
//! each start, no account), or the named tunnel of `remote.cloudflare_token`
//! at `remote.public_url`. `docs/remote.md` → *Cloudflare Tunnel*.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use clash::application::tunnel as core;
use clash::application::tunnel_services::{self as services, CloudflaredEvent};
use clash::infrastructure::cloudflared;
use clash::infrastructure::config::Remote;

use super::{
    data_file, not_started, note_address, off, online, refuse, Handle, Launch, Prepared, Process,
    Provider, Refusal, Reporter, TunnelStatus,
};

pub(super) struct Cloudflare;

fn pid_file() -> PathBuf {
    data_file("cloudflared.pid")
}

/// The address the last quick tunnel had.
fn url_file() -> PathBuf {
    data_file("cloudflare-url")
}

impl Provider for Cloudflare {
    fn id(&self) -> &'static str {
        "cloudflare"
    }

    fn prepare(&self, cfg: &Remote, listening: SocketAddr) -> Result<Prepared, Refusal> {
        let token = services::cloudflare_token(&cfg.cloudflare_token)
            .map_err(|e| refuse("error", Some(e)))?;
        let named = !token.is_empty();
        let site = if named {
            let domain = core::domain_of_public_url(&cfg.public_url).ok_or_else(|| {
                off(
                    "error",
                    Some(
                        "name the hostname your tunnel serves (its public hostname in \
                         Cloudflare's dashboard)"
                            .into(),
                    ),
                )
            })?;
            Some(core::site_url(
                &domain,
                core::https_port_of_public_url(&cfg.public_url),
            ))
        } else {
            None
        };
        let bin = cloudflared::find(&cfg.cloudflare_path).ok_or_else(|| refuse("missing", None))?;
        let target = services::tailscale_target(&core::ngrok_upstream(&listening));
        let args = services::cloudflared_args(&target, named);
        Ok(Prepared {
            // The hostname rides the key: a new one is a new address to report.
            key: (
                bin.clone(),
                args.clone(),
                format!("{token}\n{}", site.clone().unwrap_or_default()),
            ),
            launch: Box::new(Start {
                bin,
                args,
                token,
                site,
            }),
        })
    }

    fn sweep(&self) {
        cloudflared::stop_stale(&pid_file());
    }
}

struct Start {
    bin: PathBuf,
    args: Vec<String>,
    /// Empty for a quick tunnel.
    token: String,
    /// A named tunnel's address; a quick tunnel's comes from its log.
    site: Option<String>,
}

impl Launch for Start {
    fn launch(self: Box<Self>, report: Reporter) -> Result<Arc<dyn Handle>, Refusal> {
        let (ev, exit) = (report.clone(), report);
        let site = self.site;
        cloudflared::start(
            &self.bin,
            &self.args,
            (!self.token.is_empty()).then_some(self.token.as_str()),
            move |e| on_event(&ev, site.as_deref(), e),
            move |why| exit.ended("cloudflared", &pid_file(), why),
        )
        .map(|p| Process::kept("cloudflared", p, pid_file()))
        .map_err(|e| not_started(&self.bin, e))
    }
}

fn on_event(report: &Reporter, site: Option<&str>, ev: CloudflaredEvent) {
    report.update(|t| {
        let st = &t.status;
        Some(match ev {
            // A quick tunnel's address, before its connection is up.
            CloudflaredEvent::Url(url) if site.is_none() => TunnelStatus {
                url: Some(url),
                ..st.clone()
            },
            CloudflaredEvent::Connected => {
                let url = site.map(str::to_string).or_else(|| st.url.clone())?;
                if st.state == "online" && st.url.as_deref() == Some(url.as_str()) {
                    return None;
                }
                let previous = if site.is_none() && st.state != "reconnecting" {
                    note_address(&url_file(), &url)
                } else {
                    st.previous.clone()
                };
                tracing::info!("remote: cloudflare tunnel online at {url}");
                online(url, previous)
            }
            CloudflaredEvent::Error(why) => TunnelStatus {
                state: "reconnecting",
                error: Some(why),
                ..st.clone()
            },
            _ => return None,
        })
    });
}
