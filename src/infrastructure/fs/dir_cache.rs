//! A flat directory of small files (`~/.clash/status`, `~/.clash/names`),
//! parsed once and re-read only where a file changed. The writers replace a
//! file by rename, which also moves the directory's own mtime: an unchanged
//! directory is answered without listing it (docs/sessions.md, *Session
//! cache*).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Coarsest mtime step of the filesystems clash runs on: a second write
/// within it can leave the mtime as it was, so a stamp this young proves
/// nothing.
const MTIME_STEP: Duration = Duration::from_secs(2);

/// What tells one content of a file, or of a directory, from the next.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    mtime: SystemTime,
    len: u64,
}

impl Stamp {
    fn of(meta: &std::fs::Metadata) -> Option<Self> {
        Some(Self {
            mtime: meta.modified().ok()?,
            len: meta.len(),
        })
    }

    /// Whether a write after `read_at` is sure to change this stamp.
    fn settled(&self, read_at: SystemTime) -> bool {
        read_at
            .duration_since(self.mtime)
            .is_ok_and(|age| age > MTIME_STEP)
    }
}

struct CachedFile<T> {
    /// `None` when it must be read again: written too recently, or unreadable.
    stamp: Option<Stamp>,
    /// `None` for a file that does not parse.
    value: Option<T>,
}

/// The parsed files of one directory, by file name.
pub struct DirCache<T> {
    dir: PathBuf,
    /// The directory's stamp, once every file under it has a trusted one.
    stamp: Option<Stamp>,
    files: HashMap<String, CachedFile<T>>,
}

impl<T> Default for DirCache<T> {
    fn default() -> Self {
        Self {
            dir: PathBuf::new(),
            stamp: None,
            files: HashMap::new(),
        }
    }
}

impl<T> DirCache<T> {
    /// Bring the cache up to date with `dir`. `parse` gets a changed file's
    /// content and mtime. Hidden files (a write in progress) are skipped.
    pub fn refresh(&mut self, dir: &Path, parse: impl Fn(&str, SystemTime) -> Option<T>) {
        self.refresh_at(dir, SystemTime::now(), parse);
    }

    /// The parsed files, by file name.
    pub fn values(&self) -> impl Iterator<Item = (&str, &T)> {
        self.files
            .iter()
            .filter_map(|(name, f)| Some((name.as_str(), f.value.as_ref()?)))
    }

    fn refresh_at(
        &mut self,
        dir: &Path,
        now: SystemTime,
        parse: impl Fn(&str, SystemTime) -> Option<T>,
    ) {
        if self.dir != dir {
            *self = Self {
                dir: dir.to_path_buf(),
                ..Self::default()
            };
        }
        // Stamped before it is listed: a write during the listing then shows
        // as a change on the next refresh.
        let stamp = std::fs::metadata(dir).ok().as_ref().and_then(Stamp::of);
        if stamp.is_some() && stamp == self.stamp {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            *self = Self::default();
            return;
        };
        let mut before = std::mem::take(&mut self.files);
        let mut all_trusted = true;
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let meta = match std::fs::metadata(&path) {
                Ok(meta) if meta.is_file() => meta,
                Ok(_) => continue,
                Err(_) => {
                    all_trusted = false;
                    continue;
                }
            };
            let Some(stamp) = Stamp::of(&meta) else {
                continue;
            };
            let file = match before.remove(&name) {
                Some(cached) if cached.stamp == Some(stamp) => cached,
                _ => {
                    let content = std::fs::read_to_string(&path);
                    let trusted = content.is_ok() && stamp.settled(now);
                    CachedFile {
                        stamp: trusted.then_some(stamp),
                        value: content.ok().and_then(|c| parse(&c, stamp.mtime)),
                    }
                }
            };
            all_trusted &= file.stamp.is_some();
            self.files.insert(name, file);
        }
        self.stamp = stamp.filter(|s| all_trusted && s.settled(now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::fs::atomic::write_atomic;
    use std::cell::Cell;
    use tempfile::TempDir;

    /// A cache over a temp directory that counts the files it reads.
    struct Fixture {
        dir: TempDir,
        cache: DirCache<String>,
        reads: Cell<usize>,
    }

    impl Fixture {
        fn new(files: &[(&str, &str)]) -> Self {
            let fixture = Self {
                dir: TempDir::new().unwrap(),
                cache: DirCache::default(),
                reads: Cell::new(0),
            };
            for (name, content) in files {
                fixture.write(name, content);
            }
            fixture
        }

        fn write(&self, name: &str, content: &str) {
            write_atomic(&self.dir.path().join(name), content.as_bytes()).unwrap();
        }

        /// Refresh as if `later` had passed; the files read by it.
        fn refresh(&mut self, later: Duration) -> usize {
            self.reads.set(0);
            let reads = &self.reads;
            self.cache
                .refresh_at(self.dir.path(), SystemTime::now() + later, |content, _| {
                    reads.set(reads.get() + 1);
                    Some(content.to_string()).filter(|c| c != "bad")
                });
            reads.get()
        }

        fn get(&self, name: &str) -> Option<&str> {
            self.cache
                .values()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
        }
    }

    const SETTLED: Duration = Duration::from_secs(60);

    #[test]
    fn an_unchanged_directory_is_read_once() {
        let mut f = Fixture::new(&[("a", "1"), ("b", "bad")]);
        assert_eq!(f.refresh(SETTLED), 2);
        assert_eq!(f.refresh(SETTLED), 0);
        assert_eq!((f.get("a"), f.get("b")), (Some("1"), None));
    }

    #[test]
    fn only_the_changed_file_is_read_again() {
        let mut f = Fixture::new(&[("a", "1"), ("b", "2")]);
        f.refresh(SETTLED);
        f.write("a", "changed");
        assert_eq!(f.refresh(SETTLED), 1);
        assert_eq!((f.get("a"), f.get("b")), (Some("changed"), Some("2")));
    }

    #[test]
    fn added_removed_and_hidden_files_are_followed() {
        let mut f = Fixture::new(&[("a", "1")]);
        f.refresh(SETTLED);
        std::fs::remove_file(f.dir.path().join("a")).unwrap();
        f.write("b", "2");
        f.write(".tmp.x", "half");
        f.refresh(SETTLED);
        assert_eq!(f.cache.values().count(), 1);
        assert_eq!(f.get("b"), Some("2"));
    }

    /// A same-length write within one mtime step leaves the stamp equal.
    #[test]
    fn a_file_just_written_is_read_again() {
        let mut f = Fixture::new(&[("a", "1")]);
        assert_eq!(f.refresh(Duration::ZERO), 1);
        assert_eq!(f.refresh(Duration::ZERO), 1);
        assert_eq!(f.refresh(SETTLED), 1);
        assert_eq!(f.refresh(SETTLED), 0);
    }

    /// Out of file descriptors, say: the next refresh tries again.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_file_is_not_remembered_as_empty() {
        let mut f = Fixture::new(&[("target", "1")]);
        let link = f.dir.path().join("link");
        std::os::unix::fs::symlink(f.dir.path().join(".later"), &link).unwrap();
        f.refresh(SETTLED);
        assert_eq!(f.get("link"), None);
        // Written in place of the missing target.
        f.write(".later", "2");
        f.refresh(SETTLED);
        assert_eq!(f.get("link"), Some("2"));
    }

    #[test]
    fn a_missing_or_another_directory_starts_empty() {
        let mut f = Fixture::new(&[("a", "1")]);
        f.refresh(SETTLED);
        let other = TempDir::new().unwrap();
        f.cache.refresh(other.path(), |c, _| Some(c.to_string()));
        assert_eq!(f.cache.values().count(), 0);
        f.refresh(SETTLED);
        f.cache
            .refresh(&other.path().join("absent"), |c, _| Some(c.to_string()));
        assert_eq!(f.cache.values().count(), 0);
    }
}
