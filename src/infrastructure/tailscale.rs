//! The `tailscale` CLI behind the remote page's Tailscale reach: its status,
//! what it serves, and `tailscale serve|funnel --bg` on and off. Tailscale
//! keeps serving by itself, so clash runs nothing long-lived. The meaning of
//! its answers is `application::tunnel_services`; the lifecycle the GUI's
//! `tunnel.rs`.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::application::tunnel_services::{self as core, TailscaleSelf};
use crate::infrastructure::connections::run_bounded;
use crate::infrastructure::tunnel_proc;

/// The CLI inside the Mac app, when no `tailscale` is on `PATH`.
const MAC_APP_CLI: &str = "/Applications/Tailscale.app/Contents/MacOS/Tailscale";

pub fn find(configured: &str) -> Option<PathBuf> {
    tunnel_proc::find("tailscale", configured, &[MAC_APP_CLI])
}

fn cli(bin: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    cmd
}

/// `tailscale status --json`, read.
pub fn status(bin: &Path) -> Result<TailscaleSelf, String> {
    let ran = run_bounded(cli(bin, &["status", "--json"]), Duration::from_secs(8))?;
    core::parse_tailscale_status(&ran.stdout).map_err(|e| {
        let said = ran.stderr.lines().map(str::trim).find(|l| !l.is_empty());
        said.map_or(e, |l| {
            format!("Tailscale: {}", l.chars().take(200).collect::<String>())
        })
    })
}

/// `tailscale serve status --json` as text (empty when nothing is served).
pub fn serve_status(bin: &Path) -> Result<String, String> {
    let ran = run_bounded(
        cli(bin, &["serve", "status", "--json"]),
        Duration::from_secs(8),
    )?;
    Ok(ran.stdout)
}

/// Why a serve did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeRefused {
    pub why: String,
    /// The admin page that turns on what it waits for.
    pub link: Option<String>,
}

/// Run `tailscale serve|funnel --bg <target>`. When the tailnet has not
/// turned the feature on, the CLI prints a link and waits for it: that
/// answers at once with the link, and the wait is cut short.
pub fn serve(bin: &Path, funnel: bool, target: &str) -> Result<(), ServeRefused> {
    let args = core::tailscale_serve_args(funnel, target);
    let mut cmd = Command::new(bin);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let refused = |why: String| ServeRefused { why, link: None };
    let mut child = cmd
        .spawn()
        .map_err(|e| refused(format!("could not run {}: {e}", bin.display())))?;
    let said = Arc::new(Mutex::new(String::new()));
    let pipes: Vec<Box<dyn Read + Send>> = [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    .collect();
    let readers: Vec<_> = pipes
        .into_iter()
        .map(|mut p| {
            let said = said.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                while let Ok(n) = p.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    said.lock()
                        .unwrap()
                        .push_str(&String::from_utf8_lossy(&buf[..n]));
                }
            })
        })
        .collect();
    let deadline = Instant::now() + Duration::from_secs(20);
    let kill = |child: &mut std::process::Child| {
        if let Ok(pid) = i32::try_from(child.id()) {
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(pid),
                nix::sys::signal::Signal::SIGKILL,
            );
        }
        let _ = child.kill();
        let _ = child.wait();
    };
    let outcome = loop {
        if let Some(link) = core::tailscale_enable_link(&said.lock().unwrap()) {
            kill(&mut child);
            break Err(ServeRefused {
                why: format!(
                    "Tailscale asks you to turn on {} for your tailnet first: open the page, accept, then Retry",
                    if funnel { "Funnel" } else { "Serve" }
                ),
                link: Some(link),
            });
        }
        match child.try_wait() {
            Ok(Some(st)) if st.success() => break Ok(()),
            Ok(Some(_)) => break Err(refused(String::new())),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            Ok(None) => {
                kill(&mut child);
                break Err(refused("Tailscale gave no answer in 20 s".into()));
            }
            Err(e) => {
                kill(&mut child);
                break Err(refused(e.to_string()));
            }
        }
    };
    for r in readers {
        let _ = r.join();
    }
    outcome.map_err(|mut e| {
        if e.why.is_empty() {
            let text = said.lock().unwrap().clone();
            e.link = core::tailscale_enable_link(&text);
            e.why = text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(|l| format!("Tailscale: {}", l.chars().take(200).collect::<String>()))
                .unwrap_or_else(|| "Tailscale refused to serve the page".into());
        }
        e
    })
}

/// Stop serving the page on port 443.
pub fn serve_off(bin: &Path, funnel: bool) -> Result<(), String> {
    let args = core::tailscale_off_args(funnel);
    let ran = run_bounded(
        cli(bin, &args.iter().map(String::as_str).collect::<Vec<_>>()),
        Duration::from_secs(8),
    )?;
    if ran.success {
        Ok(())
    } else {
        Err(ran.stderr.trim().chars().take(200).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("tailscale");
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn a_serve_that_waits_for_the_admin_page_answers_with_its_link_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let bin = fake(
            dir.path(),
            "echo 'Serve is not enabled on your tailnet.'\necho 'To enable, visit:'\necho '  https://login.tailscale.com/f/serve?node=n1'\nexec sleep 30",
        );
        let started = Instant::now();
        let e = serve(&bin, false, "http://127.0.0.1:7878").unwrap_err();
        assert_eq!(
            e.link.as_deref(),
            Some("https://login.tailscale.com/f/serve?node=n1")
        );
        assert!(e.why.contains("turn on Serve"));
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the wait is cut short"
        );
    }

    #[test]
    fn serve_passes_its_target_and_a_refusal_reads_as_tailscale_said() {
        let dir = tempfile::tempdir().unwrap();
        let ok = fake(
            dir.path(),
            r#"[ "$1 $2 $3" = "serve --bg http://127.0.0.1:7878" ] || exit 3"#,
        );
        assert_eq!(serve(&ok, false, "http://127.0.0.1:7878"), Ok(()));
        let no = fake(
            dir.path(),
            "echo 'error: failed to connect to local tailscaled' >&2\nexit 1",
        );
        let e = serve(&no, true, "http://127.0.0.1:7878").unwrap_err();
        assert_eq!(
            e.why,
            "Tailscale: error: failed to connect to local tailscaled"
        );
        assert_eq!(e.link, None);
    }

    #[test]
    fn status_reads_json_or_says_what_the_cli_said() {
        let dir = tempfile::tempdir().unwrap();
        let ok = fake(
            dir.path(),
            r#"echo '{"BackendState":"Running","CertDomains":["a.ts.net"],"Self":{"DNSName":"a.ts.net."}}'"#,
        );
        assert_eq!(status(&ok).unwrap().dns_name, "a.ts.net");
        let down = fake(
            dir.path(),
            "echo 'failed to connect to local Tailscale daemon' >&2\nexit 1",
        );
        assert_eq!(
            status(&down).unwrap_err(),
            "Tailscale: failed to connect to local Tailscale daemon"
        );
    }
}
