//! The ngrok process behind the remote page's tunnel: finding the binary,
//! running it, reading its log, stopping it. What the log means and the
//! command line are `application::tunnel`; the lifecycle is the GUI's
//! `tunnel.rs`; the design is `docs/remote.md` → *From anywhere*.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use crate::application::tunnel::{parse_ngrok_line, NgrokEvent};
use crate::infrastructure::tunnel_proc::{self, Supervised};

/// The ngrok binary: `configured` when set (and executable), else the first
/// `ngrok` on `PATH`, else a well-known install dir.
pub fn find(configured: &str) -> Option<PathBuf> {
    tunnel_proc::find("ngrok", configured, &[])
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
/// How long `ngrok version` may take; a binary that hangs (an update prompt)
/// reads as no version.
const VERSION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

pub fn version(bin: &Path) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.arg("version");
    let out = crate::infrastructure::connections::run_bounded(cmd, VERSION_TIMEOUT).ok()?;
    out.stdout
        .split_whitespace()
        .last()
        .filter(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .map(str::to_string)
}

/// A running ngrok. Dropping it does not stop the process: call `stop`.
pub type Ngrok = Supervised;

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
    cmd.args(args);
    if let Some(t) = token.map(str::trim).filter(|t| !t.is_empty()) {
        cmd.env("NGROK_AUTHTOKEN", t);
    }
    // stderr carries what ngrok says before its log starts (a bad config
    // file); its first `ERROR:` line is the fallback reason.
    let failed = Arc::new(Mutex::new(None::<String>));
    let first_error = Arc::new(Mutex::new(None::<String>));
    let (f_out, e_err) = (failed.clone(), first_error.clone());
    tunnel_proc::start(
        cmd,
        "ngrok",
        move |line| {
            let ev = parse_ngrok_line(line);
            if let NgrokEvent::Failed(m) = &ev {
                *f_out.lock().unwrap() = Some(m.clone());
            }
            if ev != NgrokEvent::Other {
                on_event(ev);
            }
        },
        move |line| {
            let text = line.trim_start_matches("ERROR:").trim();
            let mut held = e_err.lock().unwrap();
            if held.is_none() && line.starts_with("ERROR:") && !text.is_empty() {
                *held = Some(text.chars().take(200).collect());
            }
        },
        move || {
            let why = failed.lock().unwrap().take();
            on_exit(why.or_else(|| first_error.lock().unwrap().take()))
        },
    )
}

/// Stop the ngrok a crashed clash left behind, if the pid file names one.
pub fn stop_stale(pid_file: &Path) {
    tunnel_proc::stop_stale(pid_file, "ngrok")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A stand-in ngrok: a script that logs like ngrok, then waits.
    fn fake_ngrok(dir: &Path, body: &str) -> PathBuf {
        let p = dir.join("ngrok");
        crate::infrastructure::test_script::executable(&p, &format!("#!/bin/sh\n{body}\n"));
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
        let o = |ps| tunnel_proc::is_orphaned(ps, "ngrok");
        assert!(o("    1 /opt/homebrew/bin/ngrok\n"));
        assert!(o("1 ngrok"));
        assert!(!o("4242 /opt/homebrew/bin/ngrok"), "another clash's");
        assert!(!o("1 /usr/bin/sleep"), "a reused pid");
        assert!(!o("1 /x/not-ngrok"));
        assert!(!o(""));
    }

    #[test]
    fn a_stale_pid_counts_only_when_it_is_an_ngrok() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ngrok.pid");
        std::fs::write(&file, std::process::id().to_string()).unwrap();
        assert_eq!(
            tunnel_proc::stale(&file, "ngrok"),
            None,
            "this test process is not ngrok"
        );
        std::fs::write(&file, "not a pid").unwrap();
        assert_eq!(tunnel_proc::stale(&file, "ngrok"), None);
        assert_eq!(
            tunnel_proc::stale(&dir.path().join("missing"), "ngrok"),
            None
        );
    }
}
