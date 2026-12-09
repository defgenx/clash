//! A tunnel program clash keeps running for the remote page (ngrok,
//! cloudflared): finding its binary, running it with its log read line by
//! line, stopping it, and stopping one a crashed clash left behind. What the
//! log lines mean is `application::tunnel`; the lifecycle is the GUI's
//! `tunnel.rs`.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Where these tools usually live when they are not on `PATH` (a Finder
/// launch's `PATH` is adopted from the login shell, but that can fail).
pub const KNOWN_DIRS: &[&str] = &[
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/usr/bin",
    "/snap/bin",
];

pub fn executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// The `name` binary: `configured` when set (and executable), else the first
/// on `PATH`, else in a well-known install dir, else one of `also` (full paths).
pub fn find(name: &str, configured: &str, also: &[&str]) -> Option<PathBuf> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let p = PathBuf::from(configured);
        return executable(&p).then_some(p);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(KNOWN_DIRS.iter().map(PathBuf::from))
        .map(|d| d.join(name))
        .chain(also.iter().map(PathBuf::from))
        .find(|p| executable(p))
}

/// A running tunnel program. Dropping it does not stop the process: call `stop`.
pub struct Supervised {
    child: Arc<Mutex<Child>>,
    exited: Arc<AtomicBool>,
    pub pid: u32,
}

/// Start `cmd`, handing every stdout line to `on_out` and every stderr line
/// to `on_err`; `on_exit` runs once, after the process is reaped.
pub fn start(
    mut cmd: Command,
    thread: &str,
    mut on_out: impl FnMut(&str) + Send + 'static,
    mut on_err: impl FnMut(&str) + Send + 'static,
    on_exit: impl FnOnce() + Send + 'static,
) -> std::io::Result<Supervised> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    let pid = child.id();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let child = Arc::new(Mutex::new(child));
    let exited = Arc::new(AtomicBool::new(false));
    let read = |pipe: Option<Box<dyn Read + Send>>, mut f: Box<dyn FnMut(&str) + Send>| {
        std::thread::spawn(move || {
            if let Some(p) = pipe {
                for line in BufReader::new(p).lines().map_while(Result::ok) {
                    f(&line);
                }
            }
        })
    };
    let err_thread = read(
        stderr.map(|p| Box::new(p) as Box<dyn Read + Send>),
        Box::new(move |l| on_err(l)),
    );
    let (child2, exited2) = (child.clone(), exited.clone());
    std::thread::Builder::new()
        .name(thread.into())
        .spawn(move || {
            if let Some(out) = stdout {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    on_out(&line);
                }
            }
            let _ = err_thread.join();
            // Reap under the lock `stop` signals under, so no signal can
            // reach a pid that was reaped and reused.
            loop {
                if let Ok(Some(_)) | Err(_) = child2.lock().unwrap().try_wait() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            exited2.store(true, Ordering::SeqCst);
            on_exit();
        })?;
    Ok(Supervised { child, exited, pid })
}

impl Supervised {
    /// Stop it: SIGTERM, then SIGKILL after `grace`. Returns once it is gone
    /// (or `grace` twice over has passed).
    pub fn stop(&self, grace: Duration) {
        let signal = |sig| {
            let mut c = self.child.lock().unwrap();
            if let Ok(None) = c.try_wait() {
                // SAFETY: the child is not reaped (try_wait said so, under
                // the lock the reaper takes), so the pid is still ours.
                unsafe { libc::kill(c.id() as libc::pid_t, sig) };
            }
        };
        signal(libc::SIGTERM);
        let deadline = Instant::now() + grace;
        while !self.exited() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        if !self.exited() {
            signal(libc::SIGKILL);
            let deadline = Instant::now() + grace;
            while !self.exited() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }

    pub fn exited(&self) -> bool {
        self.exited.load(Ordering::SeqCst)
    }
}

/// A pid file's process, when it is still an orphaned `name`: one a crashed
/// clash left running (its parent gone, so reparented to launchd/init).
/// Anything else under that pid — reused, or another clash's — is left alone.
pub fn stale(pid_file: &Path, name: &str) -> Option<u32> {
    let pid: u32 = std::fs::read_to_string(pid_file)
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let out = Command::new("ps")
        .args(["-o", "ppid=,comm=", "-p", &pid.to_string()])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    is_orphaned(&String::from_utf8_lossy(&out.stdout), name).then_some(pid)
}

/// `ps -o ppid=,comm=` says a `name` whose parent is pid 1.
pub fn is_orphaned(ps: &str, name: &str) -> bool {
    let mut parts = ps.split_whitespace();
    let ppid = parts.next();
    let comm = parts.collect::<Vec<_>>().join(" ");
    ppid == Some("1") && comm.rsplit('/').next() == Some(name)
}

/// Stop the `name` a crashed clash left behind, if the pid file names one.
pub fn stop_stale(pid_file: &Path, name: &str) {
    if let Some(pid) = stale(pid_file, name) {
        tracing::info!("remote: stopping the {name} (pid {pid}) a previous clash left running");
        // SAFETY: `stale` checked the pid is an orphaned `name`.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    }
    let _ = std::fs::remove_file(pid_file);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_orphan_of_that_name_is_stale() {
        assert!(is_orphaned(
            "    1 /opt/homebrew/bin/cloudflared\n",
            "cloudflared"
        ));
        assert!(
            !is_orphaned("4242 cloudflared", "cloudflared"),
            "another clash's"
        );
        assert!(
            !is_orphaned("1 /usr/bin/sleep", "cloudflared"),
            "a reused pid"
        );
        assert!(!is_orphaned("", "cloudflared"));
    }

    #[test]
    fn a_configured_path_must_be_an_executable_and_also_paths_are_tried_last() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("tool-x");
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            find("tool-x", bin.to_str().unwrap(), &[]),
            Some(bin.clone())
        );
        assert_eq!(
            find("tool-x", dir.path().join("no").to_str().unwrap(), &[]),
            None
        );
        assert_eq!(
            find("clash-no-such-tool", "", &[bin.to_str().unwrap()]),
            Some(bin)
        );
    }
}
