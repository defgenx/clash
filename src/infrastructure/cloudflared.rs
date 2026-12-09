//! The cloudflared process behind the remote page's Cloudflare Tunnel: a
//! quick tunnel (no account) or a named one (its token in `TUNNEL_TOKEN`,
//! never argv). What its log means is `application::tunnel_services`; the
//! lifecycle the GUI's `tunnel.rs`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use crate::application::tunnel_services::{parse_cloudflared_line, CloudflaredEvent};
use crate::infrastructure::tunnel_proc::{self, Supervised};

pub fn find(configured: &str) -> Option<PathBuf> {
    tunnel_proc::find("cloudflared", configured, &[])
}

/// Start `bin args…`. `on_event` sees every line that means something;
/// `on_exit` runs once, after the process is reaped, with its last error.
pub fn start(
    bin: &Path,
    args: &[String],
    token: Option<&str>,
    on_event: impl Fn(CloudflaredEvent) + Send + Sync + 'static,
    on_exit: impl FnOnce(Option<String>) + Send + 'static,
) -> std::io::Result<Supervised> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    if let Some(t) = token.map(str::trim).filter(|t| !t.is_empty()) {
        cmd.env("TUNNEL_TOKEN", t);
    }
    let last_error = Arc::new(Mutex::new(None::<String>));
    let on_event = Arc::new(on_event);
    let (le_out, le_err) = (last_error.clone(), last_error.clone());
    let (ev_out, ev_err) = (on_event.clone(), on_event);
    let handle = move |held: &Mutex<Option<String>>, ev: &dyn Fn(CloudflaredEvent), line: &str| {
        let e = parse_cloudflared_line(line);
        if let CloudflaredEvent::Error(m) = &e {
            *held.lock().unwrap() = Some(m.clone());
        }
        if e != CloudflaredEvent::Other {
            ev(e);
        }
    };
    tunnel_proc::start(
        cmd,
        "cloudflared",
        move |l| handle(&le_out, &*ev_out, l),
        move |l| handle(&le_err, &*ev_err, l),
        move || on_exit(last_error.lock().unwrap().take()),
    )
}

/// Stop the cloudflared a crashed clash left behind, if the pid file names one.
pub fn stop_stale(pid_file: &Path) {
    tunnel_proc::stop_stale(pid_file, "cloudflared")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn fake(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("cloudflared");
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn a_quick_tunnel_reports_its_address_then_its_connection() {
        let dir = tempfile::tempdir().unwrap();
        let bin = fake(
            dir.path(),
            r#"echo "2026-12-09T10:00:00Z INF |  https://a-b-c.trycloudflare.com  |" >&2
echo "2026-12-09T10:00:01Z INF Registered tunnel connection connIndex=0 tok=$TUNNEL_TOKEN" >&2
exec sleep 30"#,
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let p = start(&bin, &[], None, move |e| tx.send(e).unwrap(), |_| {}).unwrap();
        let t = Duration::from_secs(5);
        assert_eq!(
            rx.recv_timeout(t).unwrap(),
            CloudflaredEvent::Url("https://a-b-c.trycloudflare.com".into())
        );
        assert_eq!(rx.recv_timeout(t).unwrap(), CloudflaredEvent::Connected);
        p.stop(Duration::from_secs(2));
        assert!(p.exited());
    }

    #[test]
    fn the_token_rides_the_env_and_the_last_error_is_the_exit_reason() {
        let dir = tempfile::tempdir().unwrap();
        let bin = fake(
            dir.path(),
            r#"[ "$TUNNEL_TOKEN" = "tok" ] || exit 9
echo "2026-12-09T10:00:00Z ERR Provided Tunnel token is not valid." >&2
exit 1"#,
        );
        let (etx, erx) = std::sync::mpsc::channel();
        start(
            &bin,
            &[],
            Some(" tok "),
            |_| {},
            move |why| etx.send(why).unwrap(),
        )
        .unwrap();
        let why = erx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
        assert!(why.contains("tunnel token"), "{why}");
    }
}
