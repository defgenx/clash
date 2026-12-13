//! Shared log-file setup for the TUI and GUI binaries.
//!
//! Both write to the same `clash.log` in the app-support dir (appending —
//! multiple instances can interleave safely) so Finder/Dock launches, whose
//! stderr goes nowhere, still leave a trail. The file is rotated (deleted)
//! at start-up once it was created longer ago than the retention window, or
//! has grown past [`MAX_BYTES`].

use std::fs::File;
use std::path::PathBuf;

/// Default retention before the log file is rotated away, in hours.
/// Override with `CLASH_LOG_RETENTION_HOURS`.
const DEFAULT_RETENTION_HOURS: u64 = 24;
/// A log past this size is rotated away whatever its age.
const MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Is the log due to be rotated away? Its age is counted from its creation:
/// a file written to every day always has a fresh modification time.
fn due(age: std::time::Duration, bytes: u64, retention: std::time::Duration) -> bool {
    age > retention || bytes > MAX_BYTES
}

/// Path of the shared log file (`…/clash/clash.log` under the platform
/// data dir).
pub fn log_path() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("clash")
        .join("clash.log")
}

/// Open `clash.log` for appending, rotating it away first when stale.
/// Returns `None` when the directory or file cannot be created — callers
/// fall back to stderr-only logging.
pub fn open_log_file() -> Option<File> {
    let path = log_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok()?;
    }

    let retention_hours: u64 = std::env::var("CLASH_LOG_RETENTION_HOURS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_RETENTION_HOURS);
    if let Ok(meta) = std::fs::metadata(&path) {
        // No creation time on this filesystem: the last write stands in.
        let age = meta
            .created()
            .or_else(|_| meta.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .unwrap_or_default();
        let retention = std::time::Duration::from_secs(retention_hours * 3600);
        if due(age, meta.len(), retention) {
            let _ = std::fs::remove_file(&path);
        }
    }

    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_log_is_rotated_on_age_or_size() {
        let day = Duration::from_secs(24 * 3600);
        assert!(!due(Duration::from_secs(3600), 10, day));
        assert!(due(day + Duration::from_secs(1), 10, day));
        assert!(due(Duration::ZERO, MAX_BYTES + 1, day));
    }
}
