//! An advisory lock around a file's read-modify-write: `<file>.lock`,
//! created `O_EXCL`, with a short backoff and a stale age-out so a crashed
//! process cannot wedge the file forever. Released on `Drop`, panic included.
//!
//! `write_atomic` makes a write whole, not serialized: two writers that both
//! read version N lose one's change. Best-effort by design — past the budget
//! the lock is broken and the write goes ahead.
//!
//! The protocol (create `O_EXCL`, retry every 20 ms, a lock older than 30 s
//! is stale, break it after 2 s, delete it when done) is also implemented by
//! the status hooks that edit `sessions.json` (`hooks/mod.rs`,
//! `hooks/omp-status.js`); keep them in step.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How long to keep trying before treating the holder as dead.
const ACQUIRE_TIMEOUT: Duration = Duration::from_millis(2_000);
/// Delay between attempts.
const BACKOFF: Duration = Duration::from_millis(20);
/// A lock file older than this belonged to a process that died holding it.
/// Generous relative to a read-modify-write (single-digit milliseconds) so a
/// merely slow machine is never mistaken for a crashed one.
const STALE_AFTER: Duration = Duration::from_secs(30);

/// Held for the duration of a read-modify-write. Removes the lock file when
/// dropped.
pub struct FileLock {
    path: PathBuf,
}

impl FileLock {
    /// Take the lock for `file`, waiting for a current holder.
    ///
    /// Never fails: on timeout the lock is aged out and taken anyway, which is
    /// reported through the returned flag so the caller can log it.
    pub fn acquire(file: &Path) -> (Self, bool) {
        let path = lock_path(file);
        let deadline = SystemTime::now() + ACQUIRE_TIMEOUT;
        let mut forced = false;

        loop {
            if try_create(&path) {
                break;
            }
            if is_stale(&path) {
                // The holder died. Clearing it races with any other waiter
                // doing the same, which is harmless: whoever wins the next
                // `try_create` holds the lock.
                let _ = std::fs::remove_file(&path);
                continue;
            }
            if SystemTime::now() >= deadline {
                let _ = std::fs::remove_file(&path);
                forced = try_create(&path);
                break;
            }
            std::thread::sleep(BACKOFF);
        }

        (Self { path }, forced)
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// `<file>.lock`, beside the file so both share a filesystem (and so the
/// `O_EXCL` create is meaningful — it is not across NFS, hence "advisory").
fn lock_path(file: &Path) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".lock");
    file.with_file_name(name)
}

/// `O_EXCL` create: succeeds for exactly one caller.
fn try_create(path: &Path) -> bool {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut file) => {
            // The pid makes a wedged lock diagnosable by hand.
            use std::io::Write;
            let _ = write!(file, "{}", std::process::id());
            true
        }
        Err(_) => false,
    }
}

fn is_stale(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        // Vanished between our create attempt and now — not stale, just gone.
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    SystemTime::now()
        .duration_since(modified)
        .map(|age| age > STALE_AFTER)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn acquire_creates_and_drop_removes() {
        let dir = TempDir::new().unwrap();
        let config = dir.path().join("config.toml");
        let lock_file = dir.path().join("config.toml.lock");
        {
            let (_lock, forced) = FileLock::acquire(&config);
            assert!(!forced);
            assert!(lock_file.exists());
        }
        assert!(!lock_file.exists(), "the lock must be released on drop");
    }

    #[test]
    fn lock_is_reentrant_across_sequential_acquires() {
        let dir = TempDir::new().unwrap();
        let config = dir.path().join("config.toml");
        for _ in 0..3 {
            let (_lock, forced) = FileLock::acquire(&config);
            assert!(!forced);
        }
    }

    #[test]
    fn a_stale_lock_is_aged_out() {
        let dir = TempDir::new().unwrap();
        let config = dir.path().join("config.toml");
        let lock_file = lock_path(&config);
        std::fs::write(&lock_file, "99999").unwrap();
        // Backdate past the stale threshold.
        let old = SystemTime::now() - STALE_AFTER - Duration::from_secs(60);
        filetime_set(&lock_file, old);

        let (_lock, forced) = FileLock::acquire(&config);
        // Aged out cleanly, so this is a normal acquire rather than a forced one.
        assert!(!forced);
        assert!(lock_file.exists());
    }

    #[test]
    fn a_live_lock_is_forced_after_the_timeout() {
        let dir = TempDir::new().unwrap();
        let config = dir.path().join("config.toml");
        let lock_file = lock_path(&config);
        // A fresh lock nobody will release: not stale, so acquire has to wait
        // out ACQUIRE_TIMEOUT and then break it: a file nobody can save is
        // worse than one lost change.
        std::fs::write(&lock_file, "99999").unwrap();

        let started = std::time::Instant::now();
        let (_lock, forced) = FileLock::acquire(&config);
        assert!(forced, "a live lock must be forced, not silently skipped");
        assert!(
            started.elapsed() >= ACQUIRE_TIMEOUT,
            "must wait the full budget before breaking a live lock"
        );
    }

    /// Two threads hammering the same lock must never both hold it. Each
    /// increments a counter while holding, asserting it was zero on entry.
    #[test]
    fn the_lock_actually_excludes() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let dir = TempDir::new().unwrap();
        let config = dir.path().join("config.toml");
        let inside = Arc::new(AtomicUsize::new(0));
        let violations = Arc::new(AtomicUsize::new(0));

        let threads: Vec<_> = (0..4)
            .map(|_| {
                let config = config.clone();
                let inside = Arc::clone(&inside);
                let violations = Arc::clone(&violations);
                std::thread::spawn(move || {
                    for _ in 0..25 {
                        let (_lock, _) = FileLock::acquire(&config);
                        if inside.fetch_add(1, Ordering::SeqCst) != 0 {
                            violations.fetch_add(1, Ordering::SeqCst);
                        }
                        std::thread::yield_now();
                        inside.fetch_sub(1, Ordering::SeqCst);
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(violations.load(Ordering::SeqCst), 0);
    }

    /// Set a file's mtime without pulling in a new dependency.
    fn filetime_set(path: &Path, when: SystemTime) {
        let secs = when
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let times = [
            libc::timeval {
                tv_sec: secs,
                tv_usec: 0,
            },
            libc::timeval {
                tv_sec: secs,
                tv_usec: 0,
            },
        ];
        let c_path = std::ffi::CString::new(path.to_string_lossy().as_bytes()).unwrap();
        // SAFETY: a valid NUL-terminated path and a two-element timeval array,
        // which is exactly what utimes(2) expects.
        let rc = unsafe { libc::utimes(c_path.as_ptr(), times.as_ptr()) };
        assert_eq!(rc, 0, "utimes failed");
    }
}
