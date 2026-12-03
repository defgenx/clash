//! The ngrok process behind the remote page's tunnel: finding the binary,
//! running it, reading its log, stopping it. What the log means and the
//! command line are `application::tunnel`; the lifecycle is the GUI's
//! `tunnel.rs`; the design is `docs/remote.md` → *From anywhere*.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::application::tunnel::{parse_ngrok_line, NgrokEvent};

/// Where ngrok usually lives when it is not on `PATH` (a Finder launch's
/// `PATH` is adopted from the login shell, but that can fail).
const KNOWN_DIRS: &[&str] = &[
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/usr/bin",
    "/snap/bin",
];

fn executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// The ngrok binary: `configured` when set (and executable), else the first
/// `ngrok` on `PATH`, else a well-known install dir.
pub fn find(configured: &str) -> Option<PathBuf> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let p = PathBuf::from(configured);
        return executable(&p).then_some(p);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(KNOWN_DIRS.iter().map(PathBuf::from))
        .map(|d| d.join("ngrok"))
        .find(|p| executable(p))
}

/// The ngrok.yml ngrok reads when given none: naming any `--config` stops
/// it from reading this one, so clash passes it along explicitly.
pub fn default_config() -> Option<PathBuf> {
    let v3 = dirs::config_dir().map(|d| d.join("ngrok").join("ngrok.yml"));
    let v2 = dirs::home_dir().map(|h| h.join(".ngrok2").join("ngrok.yml"));
    [v3, v2].into_iter().flatten().find(|p| p.is_file())
}

/// Where ngrok gets its authtoken when clash names none: `NGROK_AUTHTOKEN`
/// in this process's environment, else the user's ngrok.yml.
pub fn authtoken_source() -> Option<&'static str> {
    if std::env::var("NGROK_AUTHTOKEN").is_ok_and(|v| !v.trim().is_empty()) {
        return Some("NGROK_AUTHTOKEN");
    }
    let text = std::fs::read_to_string(default_config()?).ok()?;
    yml_has_authtoken(&text).then_some("ngrok.yml")
}

/// An ngrok.yml sets a non-empty `authtoken` (top level in v2, under
/// `agent:` in v3). Read by line: no YAML parser for one key.
fn yml_has_authtoken(text: &str) -> bool {
    text.lines().any(|l| {
        let l = l.split('#').next().unwrap_or("").trim();
        l.strip_prefix("authtoken:")
            .map(|v| v.trim().trim_matches(['"', '\'']))
            .is_some_and(|v| !v.is_empty())
    })
}

/// `ngrok version` → `3.39.13`, when it answers.
pub fn version(bin: &Path) -> Option<String> {
    let out = Command::new(bin)
        .arg("version")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.split_whitespace()
        .last()
        .filter(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .map(str::to_string)
}

/// A running ngrok. Dropping it does not stop the process: call `stop`.
pub struct Ngrok {
    child: Arc<Mutex<Child>>,
    exited: Arc<AtomicBool>,
    pub pid: u32,
}

/// Start `bin args…`. `token`, when given, rides the environment
/// (`NGROK_AUTHTOKEN`), never argv. `on_event` sees every log line that
/// means something; `on_exit` runs once, after the process is reaped, with
/// the reason it gave (`None` when it said nothing).
pub fn start(
    bin: &Path,
    args: &[String],
    token: Option<&str>,
    on_event: impl Fn(NgrokEvent) + Send + 'static,
    on_exit: impl FnOnce(Option<String>) + Send + 'static,
) -> std::io::Result<Ngrok> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(t) = token.map(str::trim).filter(|t| !t.is_empty()) {
        cmd.env("NGROK_AUTHTOKEN", t);
    }
    let mut child = cmd.spawn()?;
    let pid = child.id();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let child = Arc::new(Mutex::new(child));
    let exited = Arc::new(AtomicBool::new(false));

    // stderr carries what ngrok says before its log starts (a bad config
    // file); keep its first `ERROR:` line as the fallback reason.
    let first_error = Arc::new(Mutex::new(None::<String>));
    let err_thread = stderr.map(|e| {
        let first_error = first_error.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(e).lines().map_while(Result::ok) {
                let text = line.trim_start_matches("ERROR:").trim();
                let mut held = first_error.lock().unwrap();
                if held.is_none() && line.starts_with("ERROR:") && !text.is_empty() {
                    *held = Some(text.chars().take(200).collect());
                }
            }
        })
    });

    let (child2, exited2) = (child.clone(), exited.clone());
    std::thread::Builder::new()
        .name("ngrok".into())
        .spawn(move || {
            let mut failed = None;
            if let Some(out) = stdout {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    let ev = parse_ngrok_line(&line);
                    if let NgrokEvent::Failed(m) = &ev {
                        failed = Some(m.clone());
                    }
                    if ev != NgrokEvent::Other {
                        on_event(ev);
                    }
                }
            }
            if let Some(t) = err_thread {
                let _ = t.join();
            }
            // Reap under the lock `stop` signals under, so no signal can
            // reach a pid that was reaped and reused.
            loop {
                if let Ok(Some(_)) | Err(_) = child2.lock().unwrap().try_wait() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            exited2.store(true, Ordering::SeqCst);
            on_exit(failed.or_else(|| first_error.lock().unwrap().take()));
        })?;
    Ok(Ngrok { child, exited, pid })
}

impl Ngrok {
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
        while !self.exited.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        if !self.exited.load(Ordering::SeqCst) {
            signal(libc::SIGKILL);
            let deadline = Instant::now() + grace;
            while !self.exited.load(Ordering::SeqCst) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }

    pub fn exited(&self) -> bool {
        self.exited.load(Ordering::SeqCst)
    }
}

/// A pid file's process, when it is still an orphaned ngrok: one a crashed
/// clash left running (its parent gone, so reparented to launchd/init).
/// Anything else under that pid — reused, or another clash's — is left alone.
pub fn stale_ngrok(pid_file: &Path) -> Option<u32> {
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
    is_orphaned_ngrok(&String::from_utf8_lossy(&out.stdout)).then_some(pid)
}

/// `ps -o ppid=,comm=` says an ngrok whose parent is pid 1.
fn is_orphaned_ngrok(ps: &str) -> bool {
    let mut parts = ps.split_whitespace();
    let ppid = parts.next();
    let comm = parts.collect::<Vec<_>>().join(" ");
    ppid == Some("1") && comm.rsplit('/').next() == Some("ngrok")
}

/// Stop the ngrok a crashed clash left behind, if the pid file names one.
pub fn stop_stale(pid_file: &Path) {
    if let Some(pid) = stale_ngrok(pid_file) {
        tracing::info!("remote: stopping the ngrok (pid {pid}) a previous clash left running");
        // SAFETY: `stale_ngrok` checked the pid is an orphaned ngrok.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    }
    let _ = std::fs::remove_file(pid_file);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in ngrok: a script that logs like ngrok, then waits.
    fn fake_ngrok(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("ngrok");
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn a_configured_path_must_be_an_executable() {
        let dir = tempfile::tempdir().unwrap();
        let bin = fake_ngrok(dir.path(), "exit 0");
        assert_eq!(find(bin.to_str().unwrap()), Some(bin.clone()));
        assert_eq!(find(dir.path().join("nope").to_str().unwrap()), None);
        let plain = dir.path().join("plain");
        std::fs::write(&plain, "x").unwrap();
        assert_eq!(find(plain.to_str().unwrap()), None);
    }

    #[test]
    fn the_url_arrives_the_token_rides_the_env_and_stop_reaps() {
        let dir = tempfile::tempdir().unwrap();
        let bin = fake_ngrok(
            dir.path(),
            r#"echo '{"lvl":"info","msg":"started tunnel","url":"https://x-'"$NGROK_AUTHTOKEN"'.ngrok-free.app"}'
exec sleep 30"#,
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let (etx, erx) = std::sync::mpsc::channel();
        let ngrok = start(
            &bin,
            &[],
            Some("tok"),
            move |e| tx.send(e).unwrap(),
            move |why| etx.send(why).unwrap(),
        )
        .unwrap();
        let ev = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            ev,
            NgrokEvent::Online("https://x-tok.ngrok-free.app".into())
        );
        assert!(!ngrok.exited());
        ngrok.stop(Duration::from_secs(2));
        assert!(ngrok.exited());
        assert_eq!(erx.recv_timeout(Duration::from_secs(5)).unwrap(), None);
    }

    #[test]
    fn a_failure_is_the_exit_reason() {
        let dir = tempfile::tempdir().unwrap();
        let bin = fake_ngrok(
            dir.path(),
            r#"printf '%s\n' '{"lvl":"crit","msg":"command failed","err":"authentication failed\r\n\r\nERR_NGROK_4018\r\n"}'
echo 'ERROR:  authentication failed' >&2
exit 1"#,
        );
        let (etx, erx) = std::sync::mpsc::channel();
        start(&bin, &[], None, |_| {}, move |why| etx.send(why).unwrap()).unwrap();
        let why = erx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
        assert!(why.contains("ERR_NGROK_4018"), "{why}");
    }

    #[test]
    fn a_bad_config_reads_from_stderr() {
        let dir = tempfile::tempdir().unwrap();
        let bin = fake_ngrok(
            dir.path(),
            r#"echo 'ERROR:  Error reading configuration file: version property is required.' >&2
exit 1"#,
        );
        let (etx, erx) = std::sync::mpsc::channel();
        start(&bin, &[], None, |_| {}, move |why| etx.send(why).unwrap()).unwrap();
        let why = erx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
        assert!(why.starts_with("Error reading configuration file"), "{why}");
    }

    #[test]
    fn an_authtoken_is_found_in_either_config_version() {
        assert!(yml_has_authtoken(
            "version: \"3\"\nagent:\n    authtoken: 2abc_def\n"
        ));
        assert!(yml_has_authtoken("authtoken: '2abc'\nversion: \"2\"\n"));
        assert!(!yml_has_authtoken(
            "version: \"3\"\nagent:\n  authtoken: \"\"\n"
        ));
        assert!(!yml_has_authtoken("# authtoken: 2abc\nversion: \"3\"\n"));
        assert!(!yml_has_authtoken("api_key: x\n"));
    }

    #[test]
    fn only_an_orphaned_ngrok_is_stale() {
        assert!(is_orphaned_ngrok("    1 /opt/homebrew/bin/ngrok\n"));
        assert!(is_orphaned_ngrok("1 ngrok"));
        assert!(
            !is_orphaned_ngrok("4242 /opt/homebrew/bin/ngrok"),
            "another clash's"
        );
        assert!(!is_orphaned_ngrok("1 /usr/bin/sleep"), "a reused pid");
        assert!(!is_orphaned_ngrok("1 /x/not-ngrok"));
        assert!(!is_orphaned_ngrok(""));
    }

    #[test]
    fn a_stale_pid_counts_only_when_it_is_an_ngrok() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ngrok.pid");
        std::fs::write(&file, std::process::id().to_string()).unwrap();
        assert_eq!(stale_ngrok(&file), None, "this test process is not ngrok");
        std::fs::write(&file, "not a pid").unwrap();
        assert_eq!(stale_ngrok(&file), None);
        assert_eq!(stale_ngrok(&dir.path().join("missing")), None);
    }
}
