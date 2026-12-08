//! The IO half of `application::resources`: one `ps` for every process, the
//! machine's memory, and stopping a process clash's terminals run.

use crate::application::resources::{self as pure, Proc};
use crate::infrastructure::connections::run_bounded;
use std::process::Command;
use std::time::Duration;

const PS_TIMEOUT: Duration = Duration::from_secs(5);

/// Every process with its memory and CPU. `-A` and these columns mean the
/// same on macOS and Linux.
pub fn processes() -> Result<Vec<Proc>, String> {
    let mut cmd = Command::new("ps");
    cmd.args(["-A", "-o", "pid=,ppid=,rss=,%cpu=,comm="]);
    let ran = run_bounded(cmd, PS_TIMEOUT)?;
    if !ran.success {
        return Err(format!("ps failed: {}", ran.stderr.trim()));
    }
    Ok(pure::parse_ps(&ran.stdout))
}

/// The machine's memory in bytes; 0 when it cannot be read.
pub fn memory_total() -> u64 {
    let text = if cfg!(target_os = "linux") {
        std::fs::read_to_string("/proc/meminfo").ok()
    } else {
        let mut cmd = Command::new("sysctl");
        cmd.args(["-n", "hw.memsize"]);
        run_bounded(cmd, PS_TIMEOUT).ok().map(|r| r.stdout)
    };
    text.and_then(|t| pure::parse_mem_total(&t)).unwrap_or(0)
}

/// The machine's cores; 0 when unknown.
pub fn cpus() -> u32 {
    std::thread::available_parallelism().map_or(0, |n| n.get() as u32)
}

/// Stop `pid` with SIGTERM once a fresh snapshot shows it still runs in one
/// of `terminals` (`pure::may_stop`).
pub fn stop(pid: u32, terminals: &[pure::Terminal]) -> Result<(), String> {
    pure::may_stop(pid, &processes()?, terminals)?;
    let raw = i32::try_from(pid).map_err(|e| e.to_string())?;
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(raw),
        nix::sys::signal::Signal::SIGTERM,
    )
    .map_err(|e| format!("process {pid} not stopped: {e}"))
}
