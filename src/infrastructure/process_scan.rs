//! Discover Claude Code processes running outside clash's daemon and
//! correlate them to sessions on disk.
//!
//! Pure helpers — `parse_ps_line`, `parse_lsof_n_output`, `should_signal`,
//! and the correlation in `application::wild` — are exhaustively
//! unit-tested. IO wrappers (`gather_wild_processes`, [`LinuxProcFs`],
//! [`DarwinLsof`], [`LiveProcessProbe`]) are thin shells over the pure
//! pieces, as `worktree::parse_gitdir_content` is to
//! `FsBackend::detect_worktree`.
//!
//! Correlation is authoritative when the running process holds the
//! session's `.jsonl` open as a file descriptor — the basename of that
//! `.jsonl` IS the session id. cwd matching is a dynamic fallback: the
//! session with the latest `last_modified` among those sharing the
//! process's cwd wins, re-evaluated on every scan so the association
//! always tracks the most recent conversation in that directory.
//!
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

pub use crate::application::wild::{agent_of_command, own_argv_session_ids, WildProcess};

// ── Types ─────────────────────────────────────────────────────────

/// Outcome of [`should_signal`] — whether SIGTERM is safe right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignalDecision {
    /// PID is alive and its cmdline still starts with the `claude`
    /// basename. Proceed with SIGTERM.
    Allow,
    /// PID is no longer alive. The caller should refresh the wild list.
    ProcessExited,
    /// PID is alive but its cmdline no longer starts with `claude` —
    /// the kernel reused the PID. Do not signal.
    CmdlineChanged,
}

// ── Pure parsers ──────────────────────────────────────────────────

/// The session id a `.jsonl` path names, by whichever harness's transcript
/// it is (`Harness::transcript_session_id`).
fn session_id_of_jsonl(path: &std::path::Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    crate::application::harness::all()
        .find_map(|h| h.transcript_session_id(name))
        .map(str::to_string)
}

/// Parse one row of `ps -p <pids> -o pid=,state=,command=` output.
///
/// Returns `None` when:
/// - The row is empty / unparseable.
/// - The process state is `Z` (zombie) — its fds are gone, no point
///   correlating.
/// - The command's executable basename is not exactly `claude` — paths
///   like `/Users/foo/claude-experiments/runner` must be rejected.
///
/// The entire remaining text after the state column becomes
/// [`WildProcess::command`]; embedded whitespace, long arg lists, and
/// non-ASCII paths are preserved verbatim.
pub fn parse_ps_line(line: &str) -> Option<WildProcess> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() {
        return None;
    }
    let mut tokens = trimmed.splitn(3, char::is_whitespace);
    let pid_str = tokens.next()?.trim();
    let state = tokens.next()?.trim();
    let command = tokens.next()?.trim();

    let pid: u32 = pid_str.parse().ok()?;
    if pid == 0 {
        return None; // PID 0 / scheduler — never a real claude
    }

    // Zombie state column on Linux is `Z`/`Z+`; macOS uses `Z` too.
    if state.starts_with('Z') {
        return None;
    }

    // Match basename only — `/path/to/claude-experiments/bin/runner`
    // must not look like a wild claude.
    agent_of_command(command)?;

    let argv_session_ids = parse_argv_session_ids(command);

    Some(WildProcess {
        pid,
        command: command.to_string(),
        cwd: None,
        open_jsonl_session_ids: Vec::new(),
        argv_session_ids,
        started_at: None,
    })
}

/// Pure: the agent processes in `ps -A -o pid=,state=,command=` output whose
/// argv names `session_id` — an agent binary (`parse_ps_line`) and the id as
/// its session (`parse_argv_session_ids`), never a mere mention of it (a
/// `tail -f` on its transcript). `own` is skipped.
pub fn pids_of_session(ps_output: &str, session_id: &str, own: u32) -> Vec<u32> {
    ps_output
        .lines()
        .filter_map(parse_ps_line)
        .filter(|p| p.pid != own && p.argv_session_ids.iter().any(|id| id == session_id))
        .map(|p| p.pid)
        .collect()
}

/// Whether `pid` is still an agent process naming `session_id` (PID reuse
/// defense before an escalation).
pub fn still_runs_session(pid: u32, session_id: &str, probe: &impl ProcessProbe) -> bool {
    matches!(should_signal(pid, probe), SignalDecision::Allow)
        && probe
            .cmdline(pid)
            .is_some_and(|c| parse_argv_session_ids(&c).iter().any(|id| id == session_id))
}

/// Pull session ids out of a command line — looks for `--resume` and
/// `--session-id` (and the `--resume=<id>` / `--session-id=<id>` forms).
///
/// Pure — pairs with [`parse_ps_line`] which calls it with the same
/// command string `ps -o command=` produced. The result feeds the
/// `argv_session_ids` field on [`WildProcess`], which Phase 5.5 in
/// `session_list::admit_wild_disk_sessions` uses to admit wild
/// sessions whose JSONL is on disk but whose process doesn't hold the
/// file open as an FD (the common case — Claude appends and closes).
///
/// Filters values that don't match a UUID-like shape so we never
/// admit a `Session` keyed off a mis-parsed token. We don't require
/// strict RFC 4122 — just ≥ 8 chars and `[0-9a-fA-F-]` only.
pub fn parse_argv_session_ids(command: &str) -> Vec<String> {
    if let Some(ids) = own_argv_session_ids(command) {
        return ids;
    }
    let mut out = Vec::new();
    let tokens: Vec<&str> = command.split_whitespace().collect();
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i];
        let candidate = if let Some(rest) = tok
            .strip_prefix("--resume=")
            .or_else(|| tok.strip_prefix("--session-id="))
        {
            i += 1;
            Some(rest.to_string())
        } else if matches!(tok, "--resume" | "--session-id") {
            i += 2;
            tokens.get(i - 1).map(|s| s.to_string())
        } else {
            i += 1;
            None
        };
        if let Some(c) = candidate {
            // `omp --resume <file>` names the transcript, not the id.
            let c = if c.contains('/') || c.ends_with(".jsonl") {
                match session_id_of_jsonl(std::path::Path::new(&c)) {
                    Some(id) => id,
                    None => continue,
                }
            } else {
                c
            };
            if looks_like_session_id(&c) {
                out.push(c);
            }
        }
    }
    out
}

fn looks_like_session_id(s: &str) -> bool {
    s.len() >= 8 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// Parse `ps -o etime=` output (`[[DD-]HH:]MM:SS`) into a Duration.
///
/// Pure — POSIX format, no platform branches. Examples:
/// - `"01:23"` → 1m 23s
/// - `"12:34:56"` → 12h 34m 56s
/// - `"5-12:34:56"` → 5d 12h 34m 56s
///
/// Returns `None` for any unparseable shape; callers treat that as
/// "process started time unknown" and drop the row from the visible
/// list (since we can't tell whether it's pre- or post-clash-start).
pub fn parse_etime(s: &str) -> Option<Duration> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let (days, rest) = if let Some((d, r)) = s.split_once('-') {
        (d.parse::<u64>().ok()?, r)
    } else {
        (0u64, s)
    };
    let parts: Vec<&str> = rest.split(':').collect();
    let (h, m, sec) = match parts.len() {
        2 => (
            0u64,
            parts[0].parse::<u64>().ok()?,
            parts[1].parse::<u64>().ok()?,
        ),
        3 => (
            parts[0].parse::<u64>().ok()?,
            parts[1].parse::<u64>().ok()?,
            parts[2].parse::<u64>().ok()?,
        ),
        _ => return None,
    };
    Some(Duration::from_secs(days * 86400 + h * 3600 + m * 60 + sec))
}

/// IO: batch `ps -p <pids> -o pid=,etime=` into a `pid → Duration` map.
/// Errors silently produce an empty map; per-PID parse failures drop
/// just that PID's entry.
fn fetch_etimes(pids: &[u32]) -> HashMap<u32, Duration> {
    if pids.is_empty() {
        return HashMap::new();
    }
    let pid_arg = pids
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let output = Command::new("ps")
        .args(["-p", &pid_arg, "-o", "pid=,etime="])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let mut out = HashMap::new();
    if let Ok(o) = output {
        if let Ok(s) = std::str::from_utf8(&o.stdout) {
            for line in s.lines() {
                let trimmed = line.trim();
                let mut parts = trimmed.splitn(2, char::is_whitespace);
                let pid_str = parts.next().unwrap_or("");
                let etime_str = parts.next().unwrap_or("").trim();
                if let (Ok(pid), Some(d)) = (pid_str.parse::<u32>(), parse_etime(etime_str)) {
                    out.insert(pid, d);
                }
            }
        }
    }
    out
}

/// IO: every process's parent, `pid → ppid` (`ps -A -o pid=,ppid=`). Errors
/// silently produce an empty map.
fn fetch_ppids() -> HashMap<u32, u32> {
    let output = Command::new("ps")
        .args(["-A", "-o", "pid=,ppid="])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let mut out = HashMap::new();
    if let Ok(o) = output {
        if let Ok(s) = std::str::from_utf8(&o.stdout) {
            for line in s.lines() {
                let mut parts = line.split_whitespace();
                if let (Some(Ok(pid)), Some(Ok(ppid))) = (
                    parts.next().map(str::parse::<u32>),
                    parts.next().map(str::parse::<u32>),
                ) {
                    out.insert(pid, ppid);
                }
            }
        }
    }
    out
}

/// Drop the agent processes that are not sessions of their own: a direct
/// child of `own_pid` is a PTY clash's daemon spawned (a managed session),
/// and one with another agent process among its ancestors is that agent's
/// subagent or worker (OMP and Hermes run some as processes) — it belongs to
/// its parent's row, never a row of its own under UNASSIGNED. An agent
/// started by hand in one of clash's shell terminals is kept. A process
/// missing from `ppids` (a `ps` race) is kept.
///
/// Pure so the ownership filter can be unit-tested without spawning `ps`.
pub fn drop_own_children(
    processes: Vec<WildProcess>,
    ppids: &HashMap<u32, u32>,
    own_pid: u32,
) -> Vec<WildProcess> {
    let agents: std::collections::HashSet<u32> = processes.iter().map(|w| w.pid).collect();
    let spawned = |pid: u32| {
        let mut at = pid;
        for step in 0..64 {
            let Some(&parent) = ppids.get(&at) else {
                return false;
            };
            if parent == own_pid {
                return step == 0;
            }
            if agents.contains(&parent) {
                return true;
            }
            if parent <= 1 || parent == at {
                return false;
            }
            at = parent;
        }
        false
    };
    processes.into_iter().filter(|w| !spawned(w.pid)).collect()
}

/// Parse `lsof -F n` output. Each path appears on its own line prefixed
/// with `n`; lines with other prefixes (`p`, `f`, etc.) are ignored.
///
/// Pure so it can be unit-tested without spawning lsof. Linux uses
/// `/proc/<pid>/fd` directly via [`LinuxProcFs`] and never spawns
/// lsof — gate the function behind the same predicate as
/// [`read_proc_fd_dir`] so Linux release builds don't see it as dead
/// code (the cross-platform fixture tests still keep it on macOS CI).
#[cfg(any(not(target_os = "linux"), test))]
pub fn parse_lsof_n_output(bytes: &[u8]) -> Vec<PathBuf> {
    let s = std::str::from_utf8(bytes).unwrap_or("");
    s.lines()
        .filter_map(|l| l.strip_prefix('n'))
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .collect()
}

// ── FdProbe ──────────────────────────────────────────────────────

/// Read filesystem state about a single process.
///
/// `open_files` is used to find the `.jsonl` that uniquely identifies
/// the Claude session — its basename IS the session id, giving an
/// authoritative correlation that cwd matching cannot. `cwd` is the
/// fallback used when the probe yields no matching `.jsonl`.
///
/// Implementations return empty / `None` on any error (permission
/// denied, process exited mid-probe, host platform without a working
/// source). Callers tolerate partial probe failures by design.
pub trait FdProbe {
    fn open_files(&self, pid: u32) -> Vec<PathBuf>;
    fn cwd(&self, pid: u32) -> Option<String>;
}

/// Linux: read `/proc/<pid>/fd/` directly via `read_dir` + `read_link`.
/// No subprocess; ~10× faster than shelling to `lsof`.
#[cfg(target_os = "linux")]
pub struct LinuxProcFs;

#[cfg(target_os = "linux")]
impl FdProbe for LinuxProcFs {
    fn open_files(&self, pid: u32) -> Vec<PathBuf> {
        read_proc_fd_dir(&format!("/proc/{}/fd", pid))
    }
    fn cwd(&self, pid: u32) -> Option<String> {
        let path = format!("/proc/{}/cwd", pid);
        std::fs::read_link(path)
            .ok()
            .and_then(|p| p.to_str().map(str::to_string))
    }
}

/// Pure helper for [`LinuxProcFs`] — exposed for tests that point at a
/// synthetic fd directory in a tempdir. Only compiled on Linux (where
/// LinuxProcFs uses it) and during `cargo test` (so the cross-platform
/// fixture test still runs on macOS CI).
#[cfg(any(target_os = "linux", test))]
pub fn read_proc_fd_dir(dir: &str) -> Vec<PathBuf> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        if let Ok(target) = std::fs::read_link(entry.path()) {
            out.push(target);
        }
    }
    out
}

/// macOS / non-Linux Unix: shell out to `lsof` once per PID for files,
/// and again with `-d cwd` for the working directory. Failures
/// (permission denied, lsof missing, process gone) yield empty / `None`.
#[cfg(not(target_os = "linux"))]
pub struct DarwinLsof;

#[cfg(not(target_os = "linux"))]
impl FdProbe for DarwinLsof {
    fn open_files(&self, pid: u32) -> Vec<PathBuf> {
        let output = Command::new("lsof")
            // -n/-P: no host or port name lookups. Without them lsof can take
            // seconds per PID, stalling the runtime the in-process daemon runs on.
            .args(["-n", "-P", "-p", &pid.to_string(), "-F", "n"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        match output {
            Ok(o) => parse_lsof_n_output(&o.stdout),
            Err(_) => Vec::new(),
        }
    }
    fn cwd(&self, pid: u32) -> Option<String> {
        // `-a` is critical: without it, lsof OR-combines `-p PID` and
        // `-d cwd`, dumping the cwd of every process on the system —
        // and we'd parse the first `n/` (root, owned by some unrelated
        // PID) as if it were the wild claude's cwd. With `-a`, the two
        // selectors AND together so we get exactly one record (the cwd
        // of the named PID) or nothing.
        let output = Command::new("lsof")
            .args([
                "-n",
                "-P",
                "-a",
                "-p",
                &pid.to_string(),
                "-d",
                "cwd",
                "-F",
                "n",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        parse_lsof_n_output(&output.stdout)
            .into_iter()
            .next()
            .and_then(|p| p.to_str().map(str::to_string))
    }
}

// ── Correlation ──────────────────────────────────────────────────

/// Run a full probe pass on a single PID and fill the IO-derived fields
/// of `WildProcess` (cwd + open `.jsonl` session-id basenames).
///
/// This is the boundary between the IO trait ([`FdProbe`]) and the pure
/// correlation function below — once the result is in `WildProcess`,
/// no probe is needed downstream.
pub fn fill_wild_process_io(probe: &impl FdProbe, mut w: WildProcess) -> WildProcess {
    if w.cwd.is_none() {
        w.cwd = probe.cwd(w.pid);
    }
    w.open_jsonl_session_ids = extract_jsonl_session_ids(&probe.open_files(w.pid));
    w
}

/// Pure: pull `.jsonl` basenames out of a list of open file paths.
pub fn extract_jsonl_session_ids(open_files: &[PathBuf]) -> Vec<String> {
    open_files
        .iter()
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("jsonl"))
        .filter_map(|p| session_id_of_jsonl(p))
        .collect()
}

// ── ProcessProbe + should_signal ─────────────────────────────────

/// Live-state probe for a single PID. Used by [`should_signal`] to
/// verify a wild PID is still the same claude process immediately
/// before SIGTERM is sent — defense against PID reuse races.
pub trait ProcessProbe {
    /// `true` if the PID currently exists (kill(pid, 0) on POSIX).
    fn is_alive(&self, pid: u32) -> bool;
    /// Current cmdline as a single string, or `None` if the PID is gone.
    fn cmdline(&self, pid: u32) -> Option<String>;
}

/// Decide whether SIGTERM is safe to send to `pid` right now.
///
/// Pure — accepts any [`ProcessProbe`] so tests can inject a fake.
pub fn should_signal(pid: u32, probe: &impl ProcessProbe) -> SignalDecision {
    if !probe.is_alive(pid) {
        return SignalDecision::ProcessExited;
    }
    let cmdline = match probe.cmdline(pid) {
        Some(c) => c,
        None => return SignalDecision::ProcessExited,
    };
    if agent_of_command(&cmdline).is_none() {
        return SignalDecision::CmdlineChanged;
    }
    SignalDecision::Allow
}

/// Best-effort kill of a wild claude process before its session is
/// resumed under the daemon: verify the PID still belongs to a `claude`
/// (PID-reuse defense), SIGTERM, poll up to 2s for exit (100ms cadence,
/// keeps perceived latency low for cooperative quitters while bounding
/// the worst case), escalate to SIGKILL. A process that already exited
/// — or a reused PID — is simply skipped: the `--resume` that follows
/// is correct either way.
pub async fn kill_wild_process(pid: u32) {
    use nix::sys::signal::{kill, Signal};
    use nix::unistd::Pid;

    let probe = LiveProcessProbe;
    match should_signal(pid, &probe) {
        SignalDecision::Allow => {}
        SignalDecision::ProcessExited | SignalDecision::CmdlineChanged => return,
    }
    let nix_pid = Pid::from_raw(pid as i32);
    let _ = kill(nix_pid, Signal::SIGTERM);
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if !probe.is_alive(pid) {
            return;
        }
    }
    let _ = kill(nix_pid, Signal::SIGKILL);
    // Give the kernel one tick to reap so --resume doesn't race the lock.
    tokio::time::sleep(Duration::from_millis(100)).await;
}

/// Real [`ProcessProbe`] — `kill(pid, 0)` for liveness, `ps -p` for cmdline.
pub struct LiveProcessProbe;

impl ProcessProbe for LiveProcessProbe {
    fn is_alive(&self, pid: u32) -> bool {
        // kill(pid, 0) returns Ok iff the PID exists and we have permission
        // to signal it. EPERM also implies the PID exists; treat that as
        // alive too. Use the `nix` errno wrapper for cross-platform errno.
        match nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid as i32), None) {
            Ok(()) => true,
            Err(nix::errno::Errno::EPERM) => true,
            Err(_) => false,
        }
    }

    fn cmdline(&self, pid: u32) -> Option<String> {
        let output = Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "command="])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let s = std::str::from_utf8(&output.stdout).ok()?.trim();
        if s.is_empty() {
            None
        } else {
            Some(s.to_string())
        }
    }
}

// ── IO: gather wild processes ────────────────────────────────────

/// Three-stage discovery:
///   1. `pgrep -fl '^claude($|[[:space:]])'` narrows the process table
///      down to processes whose cmdline begins with the `claude`
///      basename. `[[:space:]]` is POSIX-portable; `\s` is a Perl-ism
///      that macOS pgrep treats as the literal letter `s`, which would
///      silently exclude every `claude --resume …` / `claude
///      --session-id …` process — exactly the wild sessions we want
///      to see.
///   2. `ps -p <pids> -o pid=,state=,command=` enriches with state and
///      the full command (so [`parse_ps_line`] can drop zombies).
///   3. Per surviving PID, the [`FdProbe`] populates `cwd` and the
///      `.jsonl` basenames the process holds open.
///
/// Returns an empty Vec on any IO failure — callers treat that as "no
/// wild processes detected this cycle" rather than an error.
pub fn gather_wild_processes(probe: &impl FdProbe) -> Vec<WildProcess> {
    let pgrep = Command::new("pgrep")
        // Coarse on purpose — `parse_ps_line` is the exact filter. omp runs
        // as `bun /path/to/omp …` (its shebang), or as `omp` when compiled.
        .args([
            "-fl",
            r"^claude($|[[:space:]])|^[^[:space:]]*omp($|[[:space:]])|^(bun|node)[[:space:]]+[^[:space:]]*/omp($|[[:space:]])|hermes_cli\.main import main|^[^[:space:]]*hermes($|[[:space:]])",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let pgrep_out = match pgrep {
        Ok(o) if o.status.success() => o.stdout,
        _ => return Vec::new(),
    };

    let pids: Vec<u32> = std::str::from_utf8(&pgrep_out)
        .unwrap_or("")
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter_map(|s| s.parse().ok())
        .collect();
    if pids.is_empty() {
        return Vec::new();
    }

    let pid_arg = pids
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let ps = Command::new("ps")
        .args(["-p", &pid_arg, "-o", "pid=,state=,command="])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let ps_out = match ps {
        Ok(o) => o.stdout,
        Err(_) => return Vec::new(),
    };

    // Exclude clash's own daemon-spawned claude PTYs (direct children of
    // this process) BEFORE the expensive fd probe — they are managed
    // sessions, not wild claudes.
    let parsed: Vec<WildProcess> = std::str::from_utf8(&ps_out)
        .unwrap_or("")
        .lines()
        .filter_map(parse_ps_line)
        .collect();
    let ppids = fetch_ppids();
    let parsed = drop_own_children(parsed, &ppids, std::process::id());

    let etimes = fetch_etimes(&pids);
    let now = SystemTime::now();

    parsed
        .into_iter()
        .map(|mut w| {
            if let Some(etime) = etimes.get(&w.pid) {
                w.started_at = now.checked_sub(*etime);
            }
            fill_wild_process_io(probe, w)
        })
        .collect()
}

/// The [`FdProbe`] used in production. Linux reads `/proc` directly;
/// every other Unix shells out to `lsof` (most BSD derivatives ship a
/// compatible one).
#[cfg(target_os = "linux")]
pub type DefaultFdProbe = LinuxProcFs;
#[cfg(not(target_os = "linux"))]
pub type DefaultFdProbe = DarwinLsof;

/// Construct the host-appropriate probe.
/// Pure: keep only processes known to have started at or after `since`.
/// An unknown start time (exited mid-scan, `ps` unavailable) is dropped, so
/// a process that predates clash never surfaces by accident.
pub fn started_since(wild: Vec<WildProcess>, since: SystemTime) -> Vec<WildProcess> {
    wild.into_iter()
        .filter(|w| w.started_at.is_some_and(|t| t >= since))
        .collect()
}

/// One background scan, as both frontends run it every couple of seconds:
/// [`gather_wild_processes`] on the blocking pool, filtered to processes
/// started since `since`.
///
/// The blocking pool is the point. `ps`/`lsof` can take many seconds on a
/// loaded machine, and run on an async worker they starved the in-process
/// daemon on the same runtime until its clients' requests timed out.
pub async fn scan_wild_processes_since(since: SystemTime) -> Vec<WildProcess> {
    tokio::task::spawn_blocking(move || {
        started_since(gather_wild_processes(&default_fd_probe()), since)
    })
    .await
    .unwrap_or_default()
}

pub fn default_fd_probe() -> DefaultFdProbe {
    #[cfg(target_os = "linux")]
    {
        LinuxProcFs
    }
    #[cfg(not(target_os = "linux"))]
    {
        DarwinLsof
    }
}

// ── The clash TUI ─────────────────────────────────────────────────

/// Is this `ps` command line the clash TUI: the binary with no subcommand?
/// The daemon, `attach` and the `browser mcp` servers agents keep open all
/// run under the same process name. The flags skipped here are `Args`' own
/// in `src/main.rs`; keep the two in step.
pub fn is_tui_command(command: &str) -> bool {
    let mut words = command.split_whitespace();
    // argv[0] may hold spaces: skip to the word that names the binary.
    if !words.any(|w| w == "clash" || w.ends_with("/clash")) {
        return false;
    }
    while let Some(w) = words.next() {
        match w {
            "--debug" => {}
            "--data-dir" | "--claude-bin" => {
                words.next();
            }
            w if w.starts_with("--data-dir=") || w.starts_with("--claude-bin=") => {}
            _ => return false,
        }
    }
    true
}

/// Is a clash TUI running anywhere on this machine?
pub fn tui_running() -> bool {
    use crate::infrastructure::connections::run_bounded;
    let bound = Duration::from_secs(2);
    let mut pgrep = Command::new("pgrep");
    pgrep.args(["-x", "clash"]);
    let pids: Vec<String> = match run_bounded(pgrep, bound) {
        Ok(ran) if ran.success => ran.stdout.split_whitespace().map(str::to_owned).collect(),
        _ => return false,
    };
    if pids.is_empty() {
        return false;
    }
    let mut ps = Command::new("ps");
    ps.args(["-o", "args=", "-p", &pids.join(",")]);
    run_bounded(ps, bound).is_ok_and(|ran| ran.stdout.lines().any(is_tui_command))
}

// ── Tests ────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    // ── parse_ps_line ─────────────────────────────────────────────

    #[test]
    fn only_processes_known_to_start_after_clash_are_kept() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        let at = |pid: u32, t: Option<SystemTime>| WildProcess {
            pid,
            started_at: t,
            ..Default::default()
        };
        let kept = started_since(
            vec![
                at(1, Some(t0 - Duration::from_secs(1))),
                at(2, Some(t0)),
                at(3, Some(t0 + Duration::from_secs(5))),
                at(4, None),
            ],
            t0,
        );
        assert_eq!(kept.iter().map(|w| w.pid).collect::<Vec<_>>(), vec![2, 3]);
    }

    #[test]
    fn hermes_chats_are_agents_and_other_hermes_processes_are_not() {
        use crate::domain::entities::AgentKind;
        let launcher = "/h/python3 -I -c import os, re, sys\\012from hermes_cli.main import main\\012\
                        sys.argv[0] = x\\012sys.exit(main())\\012 chat -c clash:0199aaaa --create-if-missing";
        assert_eq!(agent_of_command(launcher), Some(AgentKind::Hermes));
        assert_eq!(parse_argv_session_ids(launcher), ["0199aaaa"]);
        let resumed =
            "/h/python3 -I -c from hermes_cli.main import main\\012sys.exit(main())\\012 \
                       chat --resume local-5192";
        assert_eq!(parse_argv_session_ids(resumed), ["local-5192"]);
        // Bare `hermes` is a chat; `-c` without a clash title names nothing.
        assert_eq!(
            agent_of_command("/usr/local/bin/hermes"),
            Some(AgentKind::Hermes)
        );
        assert!(parse_argv_session_ids("hermes chat -c Refactor").is_empty());
        assert!(parse_argv_session_ids("hermes chat --resume latest").is_empty());
        // The gateway and one-off subcommands are not sessions.
        assert_eq!(
            agent_of_command("/h/python3 -m hermes_cli.main --profile default gateway run --quiet"),
            None
        );
        assert_eq!(agent_of_command("hermes sessions list"), None);
        assert_eq!(
            agent_of_command("/opt/python3 /h/bin/hermes chat"),
            Some(AgentKind::Hermes)
        );
        assert_eq!(agent_of_command("/opt/python3 /h/bin/server.py"), None);
    }

    #[test]
    fn an_omp_resume_path_yields_the_file_names_session_id() {
        let line = "84964 S bun /Users/me/.bun/bin/omp --resume \
                    /Users/me/.omp/agent/sessions/-p/2026-09-24T10-00-00-000Z_0199aaaa-bbbb-7ccc.jsonl";
        let w = parse_ps_line(line).expect("omp is a wild agent");
        assert_eq!(w.argv_session_ids, vec!["0199aaaa-bbbb-7ccc".to_string()]);
        let fd = extract_jsonl_session_ids(&[PathBuf::from(
            "/x/2026-09-24T10-00-00-000Z_0199aaaa-bbbb-7ccc.jsonl",
        )]);
        assert_eq!(fd, vec!["0199aaaa-bbbb-7ccc".to_string()]);
        // Claude transcripts keep their plain stem.
        let fd = extract_jsonl_session_ids(&[PathBuf::from("/x/0199aaaa-bbbb.jsonl")]);
        assert_eq!(fd, vec!["0199aaaa-bbbb".to_string()]);
    }

    #[test]
    fn parse_ps_line_basic() {
        let line = "12345 S claude --resume abc";
        let p = parse_ps_line(line).expect("should parse");
        assert_eq!(p.pid, 12345);
        assert_eq!(p.command, "claude --resume abc");
        assert_eq!(p.cwd, None);
    }

    #[test]
    fn parse_ps_line_path_prefixed_basename_matches() {
        let line = "777 S /opt/homebrew/bin/claude --foo bar";
        let p = parse_ps_line(line).expect("should match basename");
        assert_eq!(p.pid, 777);
    }

    #[test]
    fn parse_ps_line_substring_does_not_match() {
        // /Users/foo/claude-experiments/bin/runner must NOT be wild claude
        let line = "555 S /Users/foo/claude-experiments/bin/runner --x";
        assert!(parse_ps_line(line).is_none());
    }

    #[test]
    fn parse_ps_line_command_named_claude_anywhere_in_path_is_safe() {
        // Path *contains* claude, basename is `clauded` — must not match
        let line = "601 S /opt/claude/clauded --watch";
        assert!(parse_ps_line(line).is_none());
    }

    #[test]
    fn parse_ps_line_zombie_filtered() {
        let line = "404 Z claude --resume xyz";
        assert!(parse_ps_line(line).is_none());
        let line2 = "405 Z+ claude --resume xyz";
        assert!(parse_ps_line(line2).is_none());
    }

    #[test]
    fn parse_ps_line_kernel_thread_or_short_command_skipped() {
        // ps may report kernel threads with bracketed names — never claude
        let line = "2 S [kthreadd]";
        assert!(parse_ps_line(line).is_none());
    }

    #[test]
    fn parse_ps_line_long_args_with_whitespace_preserved() {
        let line =
            "8888 R claude --resume abc-def-ghi --arg \"with spaces and a path /tmp/very long/x\"";
        let p = parse_ps_line(line).unwrap();
        assert_eq!(p.pid, 8888);
        assert!(p.command.contains("\"with spaces"));
        assert!(p.command.contains("/tmp/very long/x"));
    }

    #[test]
    fn parse_ps_line_leading_whitespace_tolerated() {
        // ps right-aligns PIDs by default; we strip leading whitespace.
        let line = "    99 S claude";
        let p = parse_ps_line(line).unwrap();
        assert_eq!(p.pid, 99);
    }

    #[test]
    fn parse_ps_line_empty_returns_none() {
        assert!(parse_ps_line("").is_none());
        assert!(parse_ps_line("   ").is_none());
    }

    #[test]
    fn parse_ps_line_pid_zero_rejected() {
        // PID 0 is the scheduler — never a real claude.
        let line = "0 S claude";
        assert!(parse_ps_line(line).is_none());
    }

    // ── parse_argv_session_ids ────────────────────────────────────

    #[test]
    fn parse_argv_session_ids_resume_flag() {
        let ids = parse_argv_session_ids("claude --resume 019dfd34-0313-70a1-b3f0-27ce3366ebcd");
        assert_eq!(
            ids,
            vec!["019dfd34-0313-70a1-b3f0-27ce3366ebcd".to_string()]
        );
    }

    #[test]
    fn parse_argv_session_ids_session_id_flag() {
        let ids =
            parse_argv_session_ids("claude --session-id 019dfd46-0545-72b3-86e7-d2b55d8d8c2d");
        assert_eq!(
            ids,
            vec!["019dfd46-0545-72b3-86e7-d2b55d8d8c2d".to_string()]
        );
    }

    #[test]
    fn parse_argv_session_ids_eq_form() {
        let ids = parse_argv_session_ids("claude --resume=019dfd34-0313-70a1-b3f0-27ce3366ebcd");
        assert_eq!(
            ids,
            vec!["019dfd34-0313-70a1-b3f0-27ce3366ebcd".to_string()]
        );
        let ids2 = parse_argv_session_ids(
            "/opt/homebrew/bin/claude --session-id=019dfd34-0313-70a1-b3f0-27ce3366ebcd --foo",
        );
        assert_eq!(
            ids2,
            vec!["019dfd34-0313-70a1-b3f0-27ce3366ebcd".to_string()]
        );
    }

    #[test]
    fn parse_argv_session_ids_bare_returns_empty() {
        assert!(parse_argv_session_ids("claude").is_empty());
        assert!(parse_argv_session_ids("claude --foo bar --baz qux").is_empty());
    }

    #[test]
    fn parse_argv_session_ids_rejects_non_uuid_shape() {
        // Defensive: someone aliasing `claude` to take a different flag
        // value must not poison the session list.
        let ids = parse_argv_session_ids("claude --resume hi");
        assert!(ids.is_empty());
        let ids2 = parse_argv_session_ids("claude --session-id /etc/passwd");
        assert!(ids2.is_empty());
    }

    #[test]
    fn parse_argv_session_ids_missing_value_after_flag() {
        // `claude --resume` with no following token — must not panic
        // or produce a phantom id.
        assert!(parse_argv_session_ids("claude --resume").is_empty());
    }

    #[test]
    fn parse_ps_line_populates_argv_session_ids() {
        let line = "8601 S claude --resume 019dfd34-0313-70a1-b3f0-27ce3366ebcd";
        let p = parse_ps_line(line).expect("should parse");
        assert_eq!(
            p.argv_session_ids,
            vec!["019dfd34-0313-70a1-b3f0-27ce3366ebcd".to_string()]
        );
    }

    // ── parse_etime ────────────────────────────────────────────────

    #[test]
    fn parse_etime_mm_ss_form() {
        assert_eq!(parse_etime("01:23"), Some(Duration::from_secs(83)));
        assert_eq!(parse_etime("00:05"), Some(Duration::from_secs(5)));
    }

    #[test]
    fn parse_etime_hh_mm_ss_form() {
        // 1h 2m 3s = 3723s
        assert_eq!(parse_etime("01:02:03"), Some(Duration::from_secs(3723)));
        // ps left-pads HH so single-digit hours can show as `1:02:03` or `01:02:03`
        assert_eq!(parse_etime("12:34:56"), Some(Duration::from_secs(45296)));
    }

    #[test]
    fn parse_etime_dd_form() {
        // 5d 12h 34m 56s = 5*86400 + 12*3600 + 34*60 + 56 = 477296
        assert_eq!(parse_etime("5-12:34:56"), Some(Duration::from_secs(477296)));
    }

    #[test]
    fn parse_etime_handles_whitespace() {
        // ps right-aligns etime; tolerate leading/trailing whitespace.
        assert_eq!(parse_etime("   01:23  "), Some(Duration::from_secs(83)));
    }

    #[test]
    fn parse_etime_rejects_unparseable() {
        assert_eq!(parse_etime(""), None);
        assert_eq!(parse_etime("garbage"), None);
        assert_eq!(parse_etime("1:2:3:4"), None);
        assert_eq!(parse_etime(":"), None);
    }

    // ── parse_lsof_n_output ───────────────────────────────────────

    #[test]
    fn parse_lsof_n_output_extracts_paths() {
        let bytes = b"p12345\nfcwd\nn/Users/me/repo\nf3\nn/Users/me/.claude/projects/p/abc.jsonl\n";
        let paths = parse_lsof_n_output(bytes);
        assert_eq!(
            paths,
            vec![
                PathBuf::from("/Users/me/repo"),
                PathBuf::from("/Users/me/.claude/projects/p/abc.jsonl"),
            ]
        );
    }

    #[test]
    fn parse_lsof_n_output_handles_empty() {
        assert!(parse_lsof_n_output(b"").is_empty());
    }

    #[test]
    fn parse_lsof_n_output_skips_non_n_lines() {
        let bytes = b"p123\nf0\nf1\nf2\n";
        assert!(parse_lsof_n_output(bytes).is_empty());
    }

    // ── extract_jsonl_session_ids ─────────────────────────────────

    #[test]
    fn extract_jsonl_keeps_basenames_strips_extension() {
        let paths = vec![
            PathBuf::from("/dev/tty"),
            PathBuf::from("/Users/me/.claude/projects/p/abc-def.jsonl"),
            PathBuf::from("/tmp/ignore.txt"),
            PathBuf::from("/Users/me/.claude/projects/p/xyz.jsonl"),
        ];
        let ids = extract_jsonl_session_ids(&paths);
        assert_eq!(ids, vec!["abc-def".to_string(), "xyz".to_string()]);
    }

    #[test]
    fn extract_jsonl_empty_input_empty_output() {
        assert!(extract_jsonl_session_ids(&[]).is_empty());
    }

    fn wild(pid: u32, cwd: Option<&str>, open_jsonl: &[&str]) -> WildProcess {
        WildProcess {
            pid,
            command: "claude".into(),
            cwd: cwd.map(|s| s.to_string()),
            open_jsonl_session_ids: open_jsonl.iter().map(|s| (*s).to_string()).collect(),
            argv_session_ids: Vec::new(),
            started_at: None,
        }
    }

    #[test]
    fn drop_own_children_excludes_clashs_sessions_and_agents_spawned_by_agents() {
        let own = 11759u32;
        let procs = vec![
            wild(11806, None, &[]),
            wild(67948, None, &[]),
            wild(500, None, &[]),
            wild(901, None, &[]),
            wild(902, None, &[]),
            wild(950, None, &[]),
            wild(960, None, &[]),
        ];
        let ppids: HashMap<u32, u32> = [
            (11806, own),   // clash's own daemon PTY child
            (67948, 67774), // IDE agent — different parent
            (67774, 1),
            // pid 500 absent from the map (ps race) — kept conservatively.
            (901, 11806), // OMP's subagent of clash's session
            (902, 880),   // …through a wrapper (bun, a shell)
            (880, 11806),
            (950, 940), // claude typed in one of clash's shell terminals
            (940, own),
            (960, 67948), // an outside agent's own subagent
        ]
        .into_iter()
        .collect();
        let kept = drop_own_children(procs, &ppids, own);
        let kept_pids: Vec<u32> = kept.iter().map(|w| w.pid).collect();
        assert_eq!(kept_pids, vec![67948, 500, 950]);
    }

    // ── fill_wild_process_io ──────────────────────────────────────

    /// Test probe — returns canned cwd + open files keyed by pid.
    struct FakeProbe {
        cwds: HashMap<u32, String>,
        files: HashMap<u32, Vec<PathBuf>>,
    }
    impl FdProbe for FakeProbe {
        fn open_files(&self, pid: u32) -> Vec<PathBuf> {
            self.files.get(&pid).cloned().unwrap_or_default()
        }
        fn cwd(&self, pid: u32) -> Option<String> {
            self.cwds.get(&pid).cloned()
        }
    }

    #[test]
    fn fill_wild_process_io_populates_cwd_and_open_jsonl() {
        let probe = FakeProbe {
            cwds: HashMap::from([(7, "/repo".to_string())]),
            files: HashMap::from([(
                7,
                vec![
                    PathBuf::from("/dev/tty"),
                    PathBuf::from("/Users/me/.claude/projects/p/sess.jsonl"),
                ],
            )]),
        };
        let w = WildProcess {
            pid: 7,
            command: "claude".into(),
            ..Default::default()
        };
        let filled = fill_wild_process_io(&probe, w);
        assert_eq!(filled.cwd.as_deref(), Some("/repo"));
        assert_eq!(filled.open_jsonl_session_ids, vec!["sess".to_string()]);
    }

    #[test]
    fn fill_wild_process_io_does_not_clobber_existing_cwd() {
        // If cwd was already set (e.g. by a prior probe), keep it.
        let probe = FakeProbe {
            cwds: HashMap::from([(7, "/probed".to_string())]),
            files: HashMap::new(),
        };
        let w = WildProcess {
            pid: 7,
            command: "claude".into(),
            cwd: Some("/preexisting".to_string()),
            ..Default::default()
        };
        let filled = fill_wild_process_io(&probe, w);
        assert_eq!(filled.cwd.as_deref(), Some("/preexisting"));
    }

    // ── should_signal ─────────────────────────────────────────────

    struct FakeProcessProbe {
        alive: HashSet<u32>,
        cmdlines: HashMap<u32, String>,
    }
    impl ProcessProbe for FakeProcessProbe {
        fn is_alive(&self, pid: u32) -> bool {
            self.alive.contains(&pid)
        }
        fn cmdline(&self, pid: u32) -> Option<String> {
            self.cmdlines.get(&pid).cloned()
        }
    }

    /// A kill stops the agents running the session, never a process that only
    /// mentions its id or one that merely contains "omp" in a path.
    #[test]
    fn a_kill_finds_the_agents_running_the_session_only() {
        let sid = "1f2e3d4c-aaaa-bbbb-cccc-000000000001";
        let ps = format!(
            " 10 S /usr/local/bin/claude --resume {sid}\n\
             11 S tail -f /Users/thompson/.claude/projects/x/{sid}.jsonl\n\
             12 S /Users/thompson/components/run {sid}\n\
             13 S claude --resume 1f2e3d4c-aaaa-bbbb-cccc-000000000002\n\
             14 Z claude --resume {sid}\n\
             15 S claude --session-id={sid}\n"
        );
        assert_eq!(pids_of_session(&ps, sid, 999), vec![10, 15]);
        assert_eq!(pids_of_session(&ps, sid, 10), vec![15]);
    }

    #[test]
    fn an_escalation_rechecks_the_pid_still_runs_the_session() {
        let sid = "1f2e3d4c-aaaa-bbbb-cccc-000000000001";
        let probe = FakeProcessProbe {
            alive: HashSet::from([1, 2, 3]),
            cmdlines: HashMap::from([
                (1, format!("claude --resume {sid}")),
                (
                    2,
                    "claude --resume 1f2e3d4c-aaaa-bbbb-cccc-000000000009".to_string(),
                ),
                (3, "vim notes.txt".to_string()),
            ]),
        };
        assert!(still_runs_session(1, sid, &probe));
        assert!(!still_runs_session(2, sid, &probe));
        assert!(!still_runs_session(3, sid, &probe));
        assert!(!still_runs_session(4, sid, &probe));
    }

    #[test]
    fn should_signal_allow_when_alive_and_cmdline_starts_with_claude() {
        let probe = FakeProcessProbe {
            alive: HashSet::from([42]),
            cmdlines: HashMap::from([(42, "claude --resume abc".to_string())]),
        };
        assert_eq!(should_signal(42, &probe), SignalDecision::Allow);
    }

    #[test]
    fn should_signal_allow_with_path_prefixed_basename() {
        let probe = FakeProcessProbe {
            alive: HashSet::from([42]),
            cmdlines: HashMap::from([(42, "/opt/homebrew/bin/claude --foo".to_string())]),
        };
        assert_eq!(should_signal(42, &probe), SignalDecision::Allow);
    }

    #[test]
    fn should_signal_process_exited_when_dead() {
        let probe = FakeProcessProbe {
            alive: HashSet::new(),
            cmdlines: HashMap::new(),
        };
        assert_eq!(should_signal(99, &probe), SignalDecision::ProcessExited);
    }

    #[test]
    fn should_signal_process_exited_when_alive_but_no_cmdline() {
        // Edge case: kill(pid, 0) said alive but ps didn't return cmdline
        // (process exited mid-call). Treat as ProcessExited.
        let probe = FakeProcessProbe {
            alive: HashSet::from([42]),
            cmdlines: HashMap::new(),
        };
        assert_eq!(should_signal(42, &probe), SignalDecision::ProcessExited);
    }

    #[test]
    fn should_signal_cmdline_changed_when_basename_differs() {
        // PID was reused after the original claude exited.
        let probe = FakeProcessProbe {
            alive: HashSet::from([42]),
            cmdlines: HashMap::from([(42, "/usr/bin/zsh".to_string())]),
        };
        assert_eq!(should_signal(42, &probe), SignalDecision::CmdlineChanged);
    }

    #[test]
    fn should_signal_cmdline_changed_for_substring_match() {
        // Substring `claude` in path but basename is different — must NOT
        // be Allow. Mirrors the parse_ps_line basename rule.
        let probe = FakeProcessProbe {
            alive: HashSet::from([42]),
            cmdlines: HashMap::from([(
                42,
                "/Users/foo/claude-experiments/bin/runner --x".to_string(),
            )]),
        };
        assert_eq!(should_signal(42, &probe), SignalDecision::CmdlineChanged);
    }

    // ── read_proc_fd_dir ──────────────────────────────────────────

    #[test]
    fn read_proc_fd_dir_missing_returns_empty() {
        let paths = read_proc_fd_dir("/nonexistent/path/we/do/not/expect/12345");
        assert!(paths.is_empty());
    }

    #[test]
    fn read_proc_fd_dir_reads_symlink_targets() {
        // Build a synthetic /proc/<pid>/fd-shaped directory with symlinks.
        // Works on any UNIX; the LinuxProcFs impl just delegates here.
        let tmp = tempfile::tempdir().unwrap();
        let target_a = tmp.path().join("a.jsonl");
        let target_b = tmp.path().join("b.txt");
        std::fs::write(&target_a, "x").unwrap();
        std::fs::write(&target_b, "x").unwrap();
        let fd_dir = tmp.path().join("fd");
        std::fs::create_dir_all(&fd_dir).unwrap();
        std::os::unix::fs::symlink(&target_a, fd_dir.join("3")).unwrap();
        std::os::unix::fs::symlink(&target_b, fd_dir.join("4")).unwrap();

        let mut got = read_proc_fd_dir(fd_dir.to_str().unwrap());
        got.sort();
        let mut want = vec![target_a, target_b];
        want.sort();
        assert_eq!(got, want);
    }

    // ── is_tui_command ────────────────────────────────────────────

    #[test]
    fn only_clash_without_a_subcommand_is_the_tui() {
        for tui in [
            "clash",
            "/usr/local/bin/clash",
            "/Users/me/My Tools/clash --debug",
            "clash --data-dir /tmp/x --claude-bin claude",
            "clash --data-dir=/tmp/x",
        ] {
            assert!(is_tui_command(tui), "{tui}");
        }
        for other in [
            "/Users/me/clash/target/release/clash browser mcp",
            "clash daemon",
            "clash attach 123",
            "clash --debug daemon",
            "clash --data-dir /tmp/x keeper call k hi",
            "/Applications/Clash.app/Contents/MacOS/clash-gui",
            "",
        ] {
            assert!(!is_tui_command(other), "{other}");
        }
    }
}
