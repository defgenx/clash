//! A per-user launch agent (`~/Library/LaunchAgents/<label>.plist`, loaded
//! with `launchctl`), for the closed-clash helper. macOS only: elsewhere
//! every call says so.

use std::path::PathBuf;

/// Where the agent's file lives.
pub fn path(label: &str) -> Option<PathBuf> {
    dirs::home_dir().map(|h| {
        h.join("Library/LaunchAgents")
            .join(format!("{label}.plist"))
    })
}

/// Write `plist` and (re)load it. Nothing runs when the file already holds
/// exactly this text and the agent is loaded.
#[cfg(target_os = "macos")]
pub fn install(label: &str, plist: &str) -> Result<(), String> {
    let file = path(label).ok_or("no home folder")?;
    let same = std::fs::read_to_string(&file).is_ok_and(|t| t == plist);
    if same && loaded(label) {
        return Ok(());
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    if loaded(label) {
        let _ = launchctl(&["bootout", &target(label)]);
    }
    crate::infrastructure::fs::atomic::write_atomic(&file, plist.as_bytes())
        .map_err(|e| e.to_string())?;
    launchctl(&["bootstrap", &domain(), &file.to_string_lossy()])
}

/// Unload the agent and remove its file; nothing to do is no error.
#[cfg(target_os = "macos")]
pub fn uninstall(label: &str) -> Result<(), String> {
    // No file: never installed, and no launchctl run to learn it.
    let Some(file) = path(label).filter(|f| f.exists()) else {
        return Ok(());
    };
    if loaded(label) {
        launchctl(&["bootout", &target(label)])?;
    }
    std::fs::remove_file(file).map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
fn loaded(label: &str) -> bool {
    launchctl(&["print", &target(label)]).is_ok()
}

#[cfg(target_os = "macos")]
fn domain() -> String {
    // SAFETY: getuid has no preconditions and cannot fail.
    format!("gui/{}", unsafe { libc::getuid() })
}

#[cfg(target_os = "macos")]
fn target(label: &str) -> String {
    format!("{}/{label}", domain())
}

#[cfg(target_os = "macos")]
fn launchctl(args: &[&str]) -> Result<(), String> {
    let out = std::process::Command::new("/bin/launchctl")
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("could not run launchctl: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let why: String = String::from_utf8_lossy(&out.stderr)
            .chars()
            .take(200)
            .collect();
        Err(format!("launchctl {}: {}", args[0], why.trim()))
    }
}

#[cfg(not(target_os = "macos"))]
pub fn install(_label: &str, _plist: &str) -> Result<(), String> {
    Err("the closed-clash helper runs on macOS only".into())
}

#[cfg(not(target_os = "macos"))]
pub fn uninstall(_label: &str) -> Result<(), String> {
    Ok(())
}
