use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use notify_debouncer_full::notify::RecursiveMode;
use notify_debouncer_full::{new_debouncer, Debouncer, RecommendedCache};

use crate::infrastructure::config::Config;
use crate::infrastructure::error::Result;

/// How often a healthy watcher is checked.
const CHECK_EVERY: Duration = Duration::from_secs(30);

/// How long to wait before the next [`FsWatcher::check`], after `failures`
/// failed ones in a row: a directory that cannot be watched is retried, less
/// and less often (up to every 16 minutes).
pub fn check_interval(failures: u32) -> Duration {
    CHECK_EVERY * 2u32.pow(failures.min(5))
}

/// A watcher over several directories. It can stop reporting without an error
/// (a directory replaced, events dropped by the OS), so its owner calls
/// [`check`](Self::check) every [`check_interval`] and rebuilds it on an `Err`.
pub struct FsWatcher {
    _debouncer: Debouncer<notify_debouncer_full::notify::RecommendedWatcher, RecommendedCache>,
    roots: Vec<WatchedRoot>,
    probe: Probe,
    /// The OS said it dropped events.
    dropped: Arc<AtomicBool>,
}

/// A directory asked to be watched, and which one was found there: `None`
/// when it is not watched (missing, or refused).
struct WatchedRoot {
    path: PathBuf,
    watched: Option<DirId>,
}

/// Tells a directory from another one put at the same path.
type DirId = (u64, u64);

fn dir_id(path: &Path) -> Option<DirId> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.dev(), meta.ino()))
}

/// A file each check writes, in a directory of its own: the watcher must have
/// reported it by the next check. One file for every clash running, since
/// another one's write proves as much.
struct Probe {
    file: PathBuf,
    /// Whether a write is waiting to be reported.
    written: bool,
    reported: Arc<AtomicBool>,
}

impl Probe {
    fn new(dir: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self {
            // The spelling the watcher reports.
            file: dir.canonicalize()?.join("probe"),
            written: false,
            reported: Arc::default(),
        })
    }

    /// Whether the last write was reported; then write the next.
    fn answered(&mut self) -> bool {
        let answered = !self.written || self.reported.load(Ordering::Relaxed);
        self.reported.store(false, Ordering::Relaxed);
        // A write that fails (a full disk) says nothing about the watcher.
        self.written = std::fs::write(&self.file, "").is_ok();
        answered
    }
}

/// Split a batch of changed paths by which root each one belongs to.
///
/// Longest prefix wins, so a root nested inside another (a scratch dir under
/// the Claude data dir, say) is attributed to the more specific one rather than
/// to both. Paths under no root are dropped.
///
/// Pure, so the routing rule is testable without a filesystem — the repo's
/// convention of extracting the decision and keeping the IO wrapper thin.
///
/// Reached through [`RoutedWatcher`], which only the GUI builds.
pub fn route_paths<'a, T: Clone>(
    roots: &'a [(T, PathBuf)],
    paths: &[PathBuf],
) -> Vec<(&'a T, Vec<PathBuf>)> {
    let mut grouped: Vec<(&T, Vec<PathBuf>)> = roots.iter().map(|(t, _)| (t, Vec::new())).collect();
    for path in paths {
        let best = roots
            .iter()
            .enumerate()
            .filter(|(_, (_, root))| path.starts_with(root))
            .max_by_key(|(_, (_, root))| root.components().count());
        if let Some((index, _)) = best {
            grouped[index].1.push(path.clone());
        }
    }
    grouped.retain(|(_, paths)| !paths.is_empty());
    grouped
}

/// Add each root's canonical form alongside the configured one.
///
/// `notify` reports the *resolved* path, so a root reached through a symlink
/// never prefix-matches what the caller configured and every event under it is
/// silently dropped — a scratch dir pointed at a symlink would simply stop
/// auto-refreshing, with nothing in the log to say why. Matching both spellings
/// is cheaper and more forgiving than canonicalizing incoming paths, which fails
/// outright for a file that has just been deleted.
///
/// Both entries carry the same tag, so a duplicate match is harmless.
fn with_canonical_roots<T: Clone>(roots: Vec<(T, PathBuf)>) -> Vec<(T, PathBuf)> {
    let mut out = Vec::with_capacity(roots.len() * 2);
    for (tag, path) in roots {
        if let Ok(canonical) = path.canonicalize() {
            if canonical != path {
                out.push((tag.clone(), canonical));
            }
        }
        out.push((tag, path));
    }
    out
}

/// One watcher over several tagged roots, with events routed back per root.
///
/// Replaces the pattern of standing up a separate `FsWatcher` (and a separate
/// debounce) per directory: with four interested subsystems that meant four
/// independent debounce windows to reason about, and adding config as a fifth
/// would have compounded it. One watcher, one debounce, one routing step.
/// The TUI's single watcher routes inline in its event loop.
pub struct RoutedWatcher {
    watcher: FsWatcher,
}

impl RoutedWatcher {
    /// Watch every root, forwarding `(tag, paths)` batches on `event_tx`.
    ///
    /// A root that doesn't exist yet is not watched until a [`check`](Self::check)
    /// finds it and the caller rebuilds the watcher.
    ///
    /// Routing happens on the watcher's own thread rather than in a spawned
    /// task: this is constructed from Tauri's `setup`, which runs on the main
    /// thread with no Tokio runtime entered, so a `tokio::spawn` here aborts the
    /// app at launch ("there is no reactor running").
    pub fn new<T: Clone + Send + 'static>(
        roots: Vec<(T, PathBuf)>,
        event_tx: tokio::sync::mpsc::UnboundedSender<(T, Vec<PathBuf>)>,
        debounce: Duration,
    ) -> Result<Self> {
        let paths: Vec<PathBuf> = roots.iter().map(|(_, p)| p.clone()).collect();
        let roots = with_canonical_roots(roots);
        let watcher = FsWatcher::spawn(&paths, debounce, move |batch| {
            for (tag, paths) in route_paths(&roots, &batch) {
                // An error means the receiver is gone: the app is shutting down.
                if event_tx.send((tag.clone(), paths)).is_err() {
                    return;
                }
            }
        })?;
        Ok(Self { watcher })
    }

    /// [`FsWatcher::check`].
    pub fn check(&mut self) -> std::result::Result<(), String> {
        self.watcher.check()
    }
}

impl FsWatcher {
    /// Whether a path is a direct child of `dir` — used to tell clash's own
    /// bookkeeping files (an advisory lock, `write_atomic`'s temp file) apart
    /// from real content changes in the same directory.
    pub fn is_child_of(path: &Path, dir: &Path) -> bool {
        path.parent() == Some(dir)
    }

    pub fn new(
        paths: &[PathBuf],
        event_tx: tokio::sync::mpsc::UnboundedSender<Vec<PathBuf>>,
        debounce: Duration,
    ) -> Result<Self> {
        Self::spawn(paths, debounce, move |batch| {
            let _ = event_tx.send(batch);
        })
    }

    /// Whether the watcher still reports: `Err` says why it must be rebuilt,
    /// and what it missed read again. A check asks a question the next one
    /// reads the answer to, so leave [`check_interval`] between two.
    pub fn check(&mut self) -> std::result::Result<(), String> {
        for root in &self.roots {
            if dir_id(&root.path) != root.watched {
                return Err(format!("{} is not the one watched", root.path.display()));
            }
        }
        if self.dropped.load(Ordering::Relaxed) {
            return Err("events were dropped".into());
        }
        if !self.probe.answered() {
            return Err("a write was not reported".into());
        }
        Ok(())
    }

    /// Watch `paths` and hand each debounced, non-empty batch to `on_batch` on
    /// the watcher's own thread.
    ///
    /// The shared core of [`FsWatcher::new`] and [`RoutedWatcher::new`] — the
    /// only difference between them is what the callback does with a batch, so
    /// neither needs its own thread or its own debouncer.
    fn spawn<F>(paths: &[PathBuf], debounce: Duration, on_batch: F) -> Result<Self>
    where
        F: FnMut(Vec<PathBuf>) + Send + 'static,
    {
        let probe_dir = Config::clash_data_dir().join("watch");
        Self::spawn_probing(paths, &probe_dir, debounce, on_batch)
    }

    fn spawn_probing<F>(
        paths: &[PathBuf],
        probe_dir: &Path,
        debounce: Duration,
        mut on_batch: F,
    ) -> Result<Self>
    where
        F: FnMut(Vec<PathBuf>) + Send + 'static,
    {
        let probe = Probe::new(probe_dir)?;
        let dropped = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let mut debouncer = new_debouncer(debounce, None, tx)?;

        debouncer.watch(probe_dir, RecursiveMode::NonRecursive)?;
        // One directory that cannot be watched leaves the others watched.
        let roots = paths
            .iter()
            .map(|path| WatchedRoot {
                path: path.clone(),
                watched: dir_id(path).filter(|_| {
                    debouncer
                        .watch(path, RecursiveMode::Recursive)
                        .map_err(|e| tracing::warn!("{} not watched: {e}", path.display()))
                        .is_ok()
                }),
            })
            .collect();

        let (probe_file, reported) = (probe.file.clone(), Arc::clone(&probe.reported));
        let events_dropped = Arc::clone(&dropped);
        std::thread::spawn(move || {
            while let Ok(result) = rx.recv() {
                match result {
                    Ok(events) => {
                        if events.iter().any(|e| e.need_rescan()) {
                            events_dropped.store(true, Ordering::Relaxed);
                        }
                        let mut paths: Vec<PathBuf> =
                            events.iter().flat_map(|e| e.paths.clone()).collect();
                        if paths.contains(&probe_file) {
                            reported.store(true, Ordering::Relaxed);
                            paths.retain(|p| *p != probe_file);
                        }
                        if !paths.is_empty() {
                            on_batch(paths);
                        }
                    }
                    Err(errors) => {
                        for e in errors {
                            tracing::warn!("FS watch error: {}", e);
                        }
                        events_dropped.store(true, Ordering::Relaxed);
                    }
                }
            }
        });

        Ok(Self {
            _debouncer: debouncer,
            roots,
            probe,
            dropped,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Root {
        Projects,
        Scratch,
        Config,
    }

    fn roots() -> Vec<(Root, PathBuf)> {
        vec![
            (Root::Projects, PathBuf::from("/home/u/.claude/projects")),
            (Root::Scratch, PathBuf::from("/home/u/.clash/scratch")),
            (Root::Config, PathBuf::from("/home/u/.config/clash")),
        ]
    }

    #[test]
    fn routes_each_path_to_its_root() {
        let roots = roots();
        let grouped = route_paths(
            &roots,
            &[
                PathBuf::from("/home/u/.claude/projects/a/s.jsonl"),
                PathBuf::from("/home/u/.config/clash/config.toml"),
                PathBuf::from("/home/u/.claude/projects/b/s.jsonl"),
            ],
        );
        assert_eq!(grouped.len(), 2);
        assert_eq!(*grouped[0].0, Root::Projects);
        assert_eq!(grouped[0].1.len(), 2);
        assert_eq!(*grouped[1].0, Root::Config);
    }

    /// A scratch dir living under the Claude data dir must be attributed to the
    /// scratch root only — otherwise every note edit would also trigger a full
    /// session rescan.
    #[test]
    fn the_longest_matching_root_wins() {
        let roots = vec![
            (Root::Projects, PathBuf::from("/home/u/.claude")),
            (Root::Scratch, PathBuf::from("/home/u/.clash/scratch")),
        ];
        let grouped = route_paths(&roots, &[PathBuf::from("/home/u/.clash/scratch/note.md")]);
        assert_eq!(grouped.len(), 1);
        assert_eq!(*grouped[0].0, Root::Scratch);
    }

    #[test]
    fn paths_under_no_root_are_dropped() {
        let roots = roots();
        assert!(route_paths(&roots, &[PathBuf::from("/tmp/elsewhere")]).is_empty());
        assert!(route_paths(&roots, &[]).is_empty());
    }

    /// A root reached through a symlink is reported by `notify` under its
    /// resolved path, so both spellings must route to the same tag — otherwise
    /// every event under it is dropped and the directory just quietly stops
    /// auto-refreshing.
    #[test]
    fn a_symlinked_root_routes_under_its_resolved_path() {
        let dir = tempfile::TempDir::new().unwrap();
        let real = dir.path().join("real");
        let link = dir.path().join("link");
        std::fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let roots = with_canonical_roots(vec![(Root::Scratch, link.clone())]);
        // Configured spelling…
        assert_eq!(
            route_paths(&roots, &[link.join("note.md")])
                .first()
                .map(|(t, _)| (*t).clone()),
            Some(Root::Scratch)
        );
        // …and the resolved one the watcher actually reports.
        let resolved = real.canonicalize().unwrap();
        assert_eq!(
            route_paths(&roots, &[resolved.join("note.md")])
                .first()
                .map(|(t, _)| (*t).clone()),
            Some(Root::Scratch)
        );
    }

    #[test]
    fn with_canonical_roots_keeps_a_single_entry_when_nothing_resolves() {
        // A path that doesn't exist can't be canonicalized; it must still be
        // watchable (the dir may be created later).
        let roots = with_canonical_roots(vec![(Root::Config, PathBuf::from("/nope/missing"))]);
        assert_eq!(roots.len(), 1);
    }

    /// A watcher over `<dir>/root`, and the batches it reports.
    fn watcher(dir: &Path, debounce: Duration) -> (FsWatcher, mpsc::Receiver<Vec<PathBuf>>) {
        let (tx, rx) = mpsc::channel();
        let roots = [dir.join("root")];
        let watcher = FsWatcher::spawn_probing(&roots, &dir.join("watch"), debounce, move |b| {
            let _ = tx.send(b);
        })
        .unwrap();
        (watcher, rx)
    }

    #[test]
    fn a_live_watcher_reports_its_probe_and_hides_it() {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join("root")).unwrap();
        let (mut w, batches) = watcher(dir.path(), Duration::from_millis(20));
        // The OS may take a moment to start reporting.
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        w.check().unwrap();
        while !w.probe.reported.load(Ordering::Relaxed) {
            assert!(std::time::Instant::now() < deadline, "never reported");
            std::thread::sleep(Duration::from_millis(50));
            std::fs::write(&w.probe.file, "").unwrap();
        }
        assert_eq!(w.check(), Ok(()));
        assert!(batches.try_iter().flatten().all(|p| p != w.probe.file));
    }

    #[test]
    fn a_silent_watcher_fails_its_check() {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join("root")).unwrap();
        // A debounce that outlives the test: nothing is reported in time.
        let (mut w, _batches) = watcher(dir.path(), Duration::from_secs(600));
        assert_eq!(w.check(), Ok(()));
        assert!(w.check().is_err());
    }

    #[test]
    fn a_directory_that_appears_or_is_replaced_fails_the_check() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path().join("root");
        let (mut w, _batches) = watcher(dir.path(), Duration::from_millis(20));
        assert_eq!(w.check(), Ok(()), "a missing directory is no failure");
        std::fs::create_dir(&root).unwrap();
        assert!(w.check().is_err());

        let (mut w, _batches) = watcher(dir.path(), Duration::from_millis(20));
        std::fs::rename(&root, dir.path().join("old")).unwrap();
        std::fs::create_dir(&root).unwrap();
        assert!(w.check().is_err());
    }

    #[test]
    fn a_failing_watcher_is_retried_less_and_less() {
        assert_eq!(check_interval(0), Duration::from_secs(30));
        assert_eq!(check_interval(1), Duration::from_secs(60));
        assert_eq!(check_interval(5), check_interval(50));
    }

    #[test]
    fn is_child_of_only_matches_direct_children() {
        let dir = Path::new("/home/u/.config/clash");
        assert!(FsWatcher::is_child_of(&dir.join("config.toml.lock"), dir));
        assert!(!FsWatcher::is_child_of(
            &dir.join("nested").join("f.toml"),
            dir
        ));
        assert!(!FsWatcher::is_child_of(Path::new("/elsewhere/f"), dir));
    }
}
