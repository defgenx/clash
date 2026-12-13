//! The `ssh -R` process behind the remote page's own-server tunnel: finding
//! ssh, keeping one tunnel up (reconnecting with a capped backoff), and
//! stopping it. What ssh's stderr means and the command line are
//! `application::tunnel`; the lifecycle is the GUI's `tunnel.rs`; the design
//! is `docs/remote.md` → *Your own server (SSH)*.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::application::tunnel::{
    classify_ssh_exit, ssh_line_is_online, SshFailure, SshLogin, SSH_ASKPASS_SCRIPT,
};

/// What the tunnel is doing, as it changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshEvent {
    /// ssh was started (again).
    Connecting,
    /// The forward is up.
    Online,
    /// It dropped; ssh starts again in `secs`.
    Retrying { why: String, secs: u64 },
    /// It ended on something a retry cannot fix. Nothing runs any more.
    /// `password`: the server wants one (none was given, or it was wrong).
    Failed { why: String, password: bool },
}

fn executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// The ssh binary: `configured` when set (and executable), else the first
/// `ssh` on `PATH`, else `/usr/bin/ssh`.
pub fn find(configured: &str) -> Option<PathBuf> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let p = PathBuf::from(configured);
        return executable(&p).then_some(p);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain([PathBuf::from("/usr/bin")])
        .map(|d| d.join("ssh"))
        .find(|p| executable(p))
}

/// A password held in memory only: never written to disk, never on a
/// command line or in an environment variable. Its bytes are wiped when it
/// is dropped (best effort: copies the IPC layer made are out of reach).
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(password: String) -> Self {
        Secret(password.into_bytes())
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        for b in self.0.iter_mut() {
            // SAFETY: a valid, aligned byte of our own buffer.
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(…)")
    }
}

/// How ssh logs in: the user's keys, or a password the user typed, which
/// ssh gets from the `SSH_ASKPASS` helper through a one-shot named pipe in
/// `dir` (owner-only). Nothing secret is ever written to a file.
#[derive(Debug, Clone)]
pub struct Credentials {
    dir: PathBuf,
    password: Option<Arc<Secret>>,
}

/// The askpass helper (not a secret), and the private folder of its pipes.
const ASKPASS_FILE: &str = "remote-ssh-askpass";
const PIPE_DIR: &str = "ssh-askpass";
/// What an older clash saved; removed by [`remove_saved_password`].
const LEGACY_PASSWORD_FILE: &str = "remote-ssh-password";

/// How long a pipe waits for ssh to ask: past ssh's connect timeout.
const PIPE_WAIT: Duration = Duration::from_secs(60);

/// Remove the password file an older clash saved in `dir`.
pub fn remove_saved_password(dir: &Path) {
    match std::fs::remove_file(dir.join(LEGACY_PASSWORD_FILE)) {
        Ok(()) => tracing::info!("remote: removed the ssh password an older clash saved"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!("remote: could not remove the saved ssh password: {e}"),
    }
}

impl Credentials {
    /// The user's keys only.
    pub fn keys(dir: &Path) -> Self {
        Credentials {
            dir: dir.to_path_buf(),
            password: None,
        }
    }

    /// Keys first, then `password`.
    pub fn with_password(dir: &Path, password: Arc<Secret>) -> Self {
        Credentials {
            dir: dir.to_path_buf(),
            password: Some(password),
        }
    }

    pub fn login(&self) -> SshLogin {
        if self.password.is_some() {
            SshLogin::Password
        } else {
            SshLogin::Key
        }
    }

    /// The environment that lets one ssh ask for the password, and the pipe
    /// that answers it once. `None` without a password, so a key-only ssh
    /// stays exactly as it was. `require` is `SSH_ASKPASS_REQUIRE`: `force`
    /// without a terminal, `prefer` in one.
    pub fn askpass(&self, require: &str) -> std::io::Result<Option<Askpass>> {
        let Some(secret) = &self.password else {
            return Ok(None);
        };
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let helper = self.dir.join(ASKPASS_FILE);
        if std::fs::read_to_string(&helper).ok().as_deref() != Some(SSH_ASKPASS_SCRIPT) {
            crate::infrastructure::fs::atomic::write_atomic_private(
                &helper,
                SSH_ASKPASS_SCRIPT.as_bytes(),
            )?;
            std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700))?;
        }
        let pipes = self.dir.join(PIPE_DIR);
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&pipes)?;
        std::fs::set_permissions(&pipes, std::fs::Permissions::from_mode(0o700))?;
        let pipe = pipes.join(uuid::Uuid::now_v7().simple().to_string());
        nix::unistd::mkfifo(
            &pipe,
            nix::sys::stat::Mode::S_IRUSR | nix::sys::stat::Mode::S_IWUSR,
        )
        .map_err(std::io::Error::from)?;
        let mut env = vec![
            (
                "SSH_ASKPASS".to_string(),
                helper.to_string_lossy().into_owned(),
            ),
            ("SSH_ASKPASS_REQUIRE".to_string(), require.to_string()),
            (
                "CLASH_SSH_PASSWORD_PIPE".to_string(),
                pipe.to_string_lossy().into_owned(),
            ),
        ];
        // ssh before 8.4 has no SSH_ASKPASS_REQUIRE and wants a DISPLAY.
        if std::env::var_os("DISPLAY").is_none() {
            env.push(("DISPLAY".to_string(), "clash".to_string()));
        }
        Ok(Some(Askpass {
            env,
            pipe: PipeServe::start(pipe, secret.clone()),
        }))
    }

    fn apply(&self, cmd: &mut Command) -> std::io::Result<Option<PipeServe>> {
        Ok(self.askpass("force")?.map(|a| {
            cmd.envs(a.env);
            a.pipe
        }))
    }
}

/// What an ssh needs to ask for the password: its environment, and the pipe
/// serving it.
pub struct Askpass {
    pub env: Vec<(String, String)>,
    pub pipe: PipeServe,
}

/// A named pipe that hands the password to the first reader, then goes.
/// Dropping it, or a minute passing, removes it unread.
pub struct PipeServe {
    stop: Arc<AtomicBool>,
}

impl PipeServe {
    fn start(path: PathBuf, secret: Arc<Secret>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        std::thread::Builder::new()
            .name("ssh-askpass".into())
            .spawn(move || {
                use std::io::Write;
                use std::os::unix::fs::OpenOptionsExt;
                let until = Instant::now() + PIPE_WAIT;
                while !stopping.load(Ordering::SeqCst) && Instant::now() < until {
                    // Non-blocking: ENXIO until a reader has the pipe open.
                    let opened = std::fs::OpenOptions::new()
                        .write(true)
                        .custom_flags(libc::O_NONBLOCK)
                        .open(&path);
                    match opened {
                        Ok(mut w) => {
                            let _ = w.write_all(&secret.0);
                            break;
                        }
                        Err(e) if e.raw_os_error() == Some(libc::ENXIO) => {
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        Err(_) => break,
                    }
                }
                let _ = std::fs::remove_file(&path);
            })
            .ok();
        PipeServe { stop }
    }

    /// Keep serving after this handle goes, until read or timed out: for an
    /// ssh clash does not wait for (the setup terminal's).
    pub fn detach(self) {
        std::mem::forget(self);
    }
}

impl Drop for PipeServe {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// A tunnel being kept up. Dropping it does not stop it: call `stop`.
pub struct SshTunnel {
    stopping: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    done: Arc<AtomicBool>,
}

/// Lines of ssh's stderr kept for the reason it ended.
const KEPT_LINES: usize = 40;

/// Keep `bin args…` running: start it, report when its forward is up, and
/// start it again after `backoff(attempt)` when it ends on something that
/// can pass. `host` only words the messages; `creds` answer a password
/// prompt (`args` carry [`Credentials::login`]'s options). `on_event` runs
/// on the tunnel's thread; `on_pid` gets each ssh's pid as it starts.
pub fn run(
    bin: &Path,
    args: &[String],
    host: &str,
    creds: &Credentials,
    backoff: impl Fn(u32) -> Duration + Send + 'static,
    on_event: impl Fn(SshEvent) + Send + 'static,
    on_pid: impl Fn(u32) + Send + 'static,
) -> std::io::Result<SshTunnel> {
    let tunnel = SshTunnel {
        stopping: Arc::new(AtomicBool::new(false)),
        child: Arc::new(Mutex::new(None)),
        done: Arc::new(AtomicBool::new(false)),
    };
    let (stopping, slot, done) = (
        tunnel.stopping.clone(),
        tunnel.child.clone(),
        tunnel.done.clone(),
    );
    let (bin, args, host) = (bin.to_path_buf(), args.to_vec(), host.to_string());
    let creds = creds.clone();
    std::thread::Builder::new()
        .name("ssh-tunnel".into())
        .spawn(move || {
            let mut attempt = 0u32;
            let mut was_online = false;
            while !stopping.load(Ordering::SeqCst) {
                on_event(SshEvent::Connecting);
                let mut cmd = Command::new(&bin);
                cmd.args(&args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped());
                let spawned = creds
                    .apply(&mut cmd)
                    .and_then(|pipe| cmd.spawn().map(|c| (c, pipe)));
                let (mut child, mut pipe) = match spawned {
                    Ok(c) => c,
                    Err(e) => {
                        on_event(SshEvent::Failed {
                            why: format!("could not start {}: {e}", bin.display()),
                            password: false,
                        });
                        break;
                    }
                };
                on_pid(child.id());
                let stderr = child.stderr.take();
                {
                    let mut held = slot.lock().unwrap();
                    // A stop that came while ssh was starting found no child
                    // to signal: this one would run on unsupervised.
                    if stopping.load(Ordering::SeqCst) {
                        let _ = child.kill();
                    }
                    *held = Some(child);
                }
                let mut said: Vec<String> = Vec::new();
                if let Some(err) = stderr {
                    for line in BufReader::new(err).lines().map_while(Result::ok) {
                        if ssh_line_is_online(&line) {
                            // Logged in: nothing will read the pipe now.
                            pipe = None;
                            was_online = true;
                            attempt = 0;
                            on_event(SshEvent::Online);
                        }
                        if said.len() == KEPT_LINES {
                            said.remove(0);
                        }
                        said.push(line);
                    }
                }
                // Reap under the lock `stop` signals under, so no signal can
                // reach a pid that was reaped and reused.
                loop {
                    let mut held = slot.lock().unwrap();
                    match held.as_mut().map(|c| c.try_wait()) {
                        Some(Ok(None)) => {}
                        _ => {
                            *held = None;
                            break;
                        }
                    }
                    drop(held);
                    std::thread::sleep(Duration::from_millis(50));
                }
                drop(pipe);
                if stopping.load(Ordering::SeqCst) {
                    break;
                }
                let end = classify_ssh_exit(&said, &host, was_online, creds.login());
                if end.fatal {
                    on_event(SshEvent::Failed {
                        why: end.message,
                        password: end.password,
                    });
                    break;
                }
                let wait = backoff(attempt);
                attempt = attempt.saturating_add(1);
                on_event(SshEvent::Retrying {
                    why: end.message,
                    secs: wait.as_secs(),
                });
                let until = Instant::now() + wait;
                while Instant::now() < until && !stopping.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
            done.store(true, Ordering::SeqCst);
        })?;
    Ok(tunnel)
}

impl SshTunnel {
    /// Stop it for good: no reconnect, SIGTERM to ssh, SIGKILL after
    /// `grace`. Returns once the tunnel's thread is done (or `grace` twice
    /// over has passed).
    pub fn stop(&self, grace: Duration) {
        self.stopping.store(true, Ordering::SeqCst);
        let signal = |sig| {
            let mut held = self.child.lock().unwrap();
            if let Some(c) = held.as_mut() {
                if let Ok(None) = c.try_wait() {
                    // SAFETY: not reaped (try_wait said so, under the lock
                    // the reaper takes), so the pid is still ours.
                    unsafe { libc::kill(c.id() as libc::pid_t, sig) };
                }
            }
        };
        for sig in [libc::SIGTERM, libc::SIGKILL] {
            signal(sig);
            let deadline = Instant::now() + grace;
            while !self.done.load(Ordering::SeqCst) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(25));
            }
            if self.done.load(Ordering::SeqCst) {
                return;
            }
        }
    }

    /// The tunnel's thread has ended (stopped, or failed for good).
    pub fn done(&self) -> bool {
        self.done.load(Ordering::SeqCst)
    }
}

const CHECK_TIMEOUT: Duration = Duration::from_secs(15);

/// Ask the server one command over ssh, never waiting on a person: keys,
/// or the password the user typed. Returns its stdout; an ssh that could
/// not log in reads as [`classify_ssh_exit`] words it.
pub fn ask_server(
    bin: &Path,
    host: &str,
    command: &str,
    creds: &Credentials,
) -> Result<String, SshFailure> {
    let login = creds.login();
    let mut cmd = Command::new(bin);
    cmd.arg("-T");
    for opt in login.options().iter().chain(&["ConnectTimeout=8"]) {
        cmd.args(["-o", opt]);
    }
    cmd.arg("--").arg(host).arg(command);
    let plain = |message: String| SshFailure {
        fatal: true,
        message,
        password: false,
    };
    let _pipe = creds.apply(&mut cmd).map_err(|e| plain(e.to_string()))?;
    let ran = crate::infrastructure::connections::run_bounded(cmd, CHECK_TIMEOUT).map_err(plain)?;
    if ran.success {
        return Ok(ran.stdout);
    }
    let said: Vec<String> = ran.stderr.lines().map(str::to_string).collect();
    Err(classify_ssh_exit(&said, host, false, login))
}

/// The name `host` really connects to, per the user's ssh config (`ssh -G`
/// reads the config and connects nowhere).
pub fn config_hostname(bin: &Path, host: &str) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(["-G", "--"]).arg(host);
    let ran = crate::infrastructure::connections::run_bounded(cmd, CHECK_TIMEOUT).ok()?;
    crate::application::tunnel::ssh_config_hostname(&ran.stdout)
}

/// The addresses `name` resolves to, without duplicates.
pub fn resolve(name: &str) -> Vec<String> {
    use std::net::ToSocketAddrs;
    let mut ips: Vec<String> = (name, 443)
        .to_socket_addrs()
        .map(|addrs| addrs.map(|a| a.ip().to_string()).collect())
        .unwrap_or_default();
    ips.sort();
    ips.dedup();
    ips
}

/// GET `url` without credentials: the HTTP status (0 when nothing answered)
/// and the start of the body.
pub fn fetch(url: &str) -> (u32, String) {
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "--max-time", "10", "-w", "\n%{http_code}", "--"])
        .arg(url);
    let Ok(ran) = crate::infrastructure::connections::run_bounded(cmd, CHECK_TIMEOUT) else {
        return (0, String::new());
    };
    let (body, code) = ran.stdout.rsplit_once('\n').unwrap_or(("", &ran.stdout));
    (
        code.trim().parse().unwrap_or(0),
        body.chars().take(400).collect(),
    )
}

/// `ps -o ppid=,comm=` says an ssh whose parent is pid 1: one a crashed
/// clash left running.
fn is_orphaned_ssh(ps: &str) -> bool {
    let mut parts = ps.split_whitespace();
    let ppid = parts.next();
    let comm = parts.collect::<Vec<_>>().join(" ");
    ppid == Some("1") && comm.rsplit('/').next() == Some("ssh")
}

/// Stop the ssh a crashed clash left behind, if the pid file names one: it
/// would hold the tunnel's port on the server. Anything else under that pid
/// (reused, or another clash's) is left alone.
pub fn stop_stale(pid_file: &Path) {
    let pid = std::fs::read_to_string(pid_file)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok());
    let _ = std::fs::remove_file(pid_file);
    let Some(pid) = pid else { return };
    let orphan = Command::new("ps")
        .args(["-o", "ppid=,comm=", "-p", &pid.to_string()])
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|out| is_orphaned_ssh(&String::from_utf8_lossy(&out.stdout)));
    if orphan {
        tracing::info!("remote: stopping the ssh tunnel (pid {pid}) a previous clash left running");
        // SAFETY: checked above that the pid is an orphaned ssh.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// A fake `ssh`: a shell script that plays `body`. Never the real one.
    fn fake_ssh(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("ssh");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn start(bin: &Path) -> (SshTunnel, mpsc::Receiver<SshEvent>) {
        start_with(bin, &Credentials::keys(bin.parent().unwrap()))
    }

    fn start_with(bin: &Path, creds: &Credentials) -> (SshTunnel, mpsc::Receiver<SshEvent>) {
        let (tx, rx) = mpsc::channel();
        let t = run(
            bin,
            &["-N".to_string()],
            "vps",
            creds,
            |_| Duration::from_millis(30),
            move |ev| {
                let _ = tx.send(ev);
            },
            |_| {},
        )
        .unwrap();
        (t, rx)
    }

    fn next(rx: &mpsc::Receiver<SshEvent>) -> SshEvent {
        rx.recv_timeout(Duration::from_secs(10)).expect("an event")
    }

    const UP: &str = "echo 'debug1: remote forward success for: listen 127.0.0.1:7878, connect 127.0.0.1:7878' >&2";

    /// ssh gets the typed password from the helper, once, through a pipe
    /// that leaves nothing behind; any other question is refused. No file
    /// ever holds the password.
    #[test]
    fn a_typed_password_answers_ssh_once_and_is_never_written() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Credentials::keys(dir.path()).login(), SshLogin::Key);
        let secret = Arc::new(Secret::new("s3cret pass".into()));
        let creds = Credentials::with_password(dir.path(), secret);
        assert_eq!(creds.login(), SshLogin::Password);
        assert_eq!(format!("{creds:?}").matches("s3cret").count(), 0);
        let seen = dir.path().join("seen");
        let bin = fake_ssh(
            dir.path(),
            &format!(
                "[ \"$SSH_ASKPASS_REQUIRE\" = force ] || exit 9\n\
                 env | grep -q 's3cret' && exit 8\n\
                 \"$SSH_ASKPASS\" \"me@vps's password: \" > '{s}'\n\
                 if \"$SSH_ASKPASS\" \"me@vps's password: \"; then echo twice >> '{s}'; fi\n\
                 if \"$SSH_ASKPASS\" 'Are you sure you want to continue connecting (yes/no)?'; then echo yes >> '{s}'; fi\n\
                 {UP}\nexec sleep 30",
                s = seen.display()
            ),
        );
        let (t, rx) = start_with(&bin, &creds);
        assert_eq!(next(&rx), SshEvent::Connecting);
        assert_eq!(next(&rx), SshEvent::Online);
        t.stop(Duration::from_secs(2));
        assert_eq!(std::fs::read_to_string(&seen).unwrap(), "s3cret pass");
        // Nothing on disk holds it: only the helper script and an empty pipe folder.
        let mut found = Vec::new();
        // The fake ssh and what it wrote are the test's own.
        for entry in walk(dir.path())
            .into_iter()
            .filter(|p| *p != seen && *p != bin)
        {
            if std::fs::read(&entry).is_ok_and(|b| b.windows(6).any(|w| w == b"s3cret")) {
                found.push(entry);
            }
        }
        assert!(found.is_empty(), "{found:?}");
        assert_eq!(
            std::fs::read_dir(dir.path().join(PIPE_DIR))
                .unwrap()
                .count(),
            0
        );
    }

    fn walk(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walk(&p));
            } else if p.is_file() {
                out.push(p);
            }
        }
        out
    }

    /// An unread pipe goes when its ssh does; the password of an older
    /// clash is removed.
    #[test]
    fn an_unread_pipe_is_removed_and_the_old_saved_password_too() {
        let dir = tempfile::tempdir().unwrap();
        let creds = Credentials::with_password(dir.path(), Arc::new(Secret::new("pw".into())));
        let a = creds.askpass("force").unwrap().unwrap();
        let pipe = a
            .env
            .iter()
            .find(|(k, _)| k == "CLASH_SSH_PASSWORD_PIPE")
            .map(|(_, v)| PathBuf::from(v))
            .unwrap();
        use std::os::unix::fs::{FileTypeExt, PermissionsExt};
        let meta = std::fs::metadata(&pipe).unwrap();
        assert!(meta.file_type().is_fifo());
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        let dir_mode = std::fs::metadata(dir.path().join(PIPE_DIR))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(dir_mode & 0o777, 0o700);
        drop(a);
        let deadline = Instant::now() + Duration::from_secs(5);
        while pipe.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!pipe.exists());
        assert!(Credentials::keys(dir.path())
            .askpass("force")
            .unwrap()
            .is_none());

        let legacy = dir.path().join(LEGACY_PASSWORD_FILE);
        std::fs::write(&legacy, "old").unwrap();
        remove_saved_password(dir.path());
        assert!(!legacy.exists());
        remove_saved_password(dir.path());
    }

    #[test]
    fn a_tunnel_comes_up_and_stops_without_reconnecting() {
        let dir = tempfile::tempdir().unwrap();
        let bin = fake_ssh(dir.path(), &format!("{UP}\nexec sleep 30"));
        let (t, rx) = start(&bin);
        assert_eq!(next(&rx), SshEvent::Connecting);
        assert_eq!(next(&rx), SshEvent::Online);
        t.stop(Duration::from_secs(2));
        assert!(t.done());
        assert!(rx.try_recv().is_err(), "a stop is not a failure");
    }

    #[test]
    fn a_dropped_tunnel_reconnects_and_a_refused_key_stops() {
        let dir = tempfile::tempdir().unwrap();
        // First run: up, then the link drops. Second: the key is refused.
        let marker = dir.path().join("ran");
        let bin = fake_ssh(
            dir.path(),
            &format!(
                "if [ -e '{m}' ]; then echo 'me@vps: Permission denied (publickey).' >&2; exit 255; fi\n\
                 touch '{m}'\n{UP}\necho 'client_loop: send disconnect: Broken pipe' >&2\nexit 255",
                m = marker.display()
            ),
        );
        let (t, rx) = start(&bin);
        assert_eq!(next(&rx), SshEvent::Connecting);
        assert_eq!(next(&rx), SshEvent::Online);
        assert_eq!(
            next(&rx),
            SshEvent::Retrying {
                why: "client_loop: send disconnect: Broken pipe".into(),
                secs: 0
            }
        );
        assert_eq!(next(&rx), SshEvent::Connecting);
        match next(&rx) {
            SshEvent::Failed { why, password } => {
                assert!(why.contains("refused your key") && !password, "{why}")
            }
            other => panic!("{other:?}"),
        }
        // Failed for good: the thread ended by itself.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !t.done() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(t.done());
    }

    #[test]
    fn an_unreachable_server_keeps_retrying_until_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let bin = fake_ssh(
            dir.path(),
            "echo 'ssh: connect to host vps port 22: Connection refused' >&2; exit 255",
        );
        let (t, rx) = start(&bin);
        let mut retries = 0;
        while retries < 3 {
            if let SshEvent::Retrying { why, .. } = next(&rx) {
                assert!(why.contains("Connection refused"));
                retries += 1;
            }
        }
        t.stop(Duration::from_secs(2));
        assert!(t.done());
    }

    #[test]
    fn a_missing_binary_fails_at_once() {
        let (t, rx) = start(Path::new("/nonexistent/clash-test/ssh"));
        assert_eq!(next(&rx), SshEvent::Connecting);
        assert!(
            matches!(next(&rx), SshEvent::Failed { why, .. } if why.contains("could not start"))
        );
        t.stop(Duration::from_millis(200));
        assert!(find("/nonexistent/clash-test/ssh").is_none());
    }

    #[test]
    fn only_an_orphaned_ssh_is_stale() {
        assert!(is_orphaned_ssh("    1 /usr/bin/ssh\n"));
        assert!(is_orphaned_ssh("1 ssh"));
        assert!(!is_orphaned_ssh("  812 /usr/bin/ssh"));
        assert!(!is_orphaned_ssh("    1 /usr/sbin/sshd"));
        assert!(!is_orphaned_ssh(""));
    }
}
