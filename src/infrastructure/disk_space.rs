//! The IO half of `application::disk_space`: measure what each spot holds and
//! run its cleaner. Every subprocess goes through `run_bounded`, and every
//! run re-checks its spot first, so nothing listed earlier is trusted.

use crate::application::disk_space::{self as pure, Cache, Clean, Docker, Spot};
use crate::infrastructure::connections::run_bounded;
use crate::infrastructure::worktree_cleanup::{bytes, repos_in, resolved, running_agents};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const ASK: Duration = Duration::from_secs(15);
const CLEAN: Duration = Duration::from_secs(600);
/// Folders measured at once.
const MEASURE_THREADS: usize = 6;

fn run(argv: &[&str], timeout: Duration) -> Result<String, String> {
    let mut cmd = Command::new(argv[0]);
    cmd.args(&argv[1..]);
    let ran = run_bounded(cmd, timeout)?;
    if ran.success {
        Ok(ran.stdout)
    } else {
        Err(ran.stderr.trim().to_string())
    }
}

/// Whether `tool` is on the PATH.
fn installed(tool: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(tool).is_file()))
}

/// Whether git ignores `dir` in `repo`.
fn ignored(repo: &Path, dir: &str) -> bool {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo).args(["check-ignore", "-q", dir]);
    run_bounded(cmd, ASK).is_ok_and(|r| r.success)
}

/// Where a cache lives, or None when the tool is missing or will not say.
fn cache_dir(c: Cache) -> Option<PathBuf> {
    let argv = c.locate();
    if !installed(argv[0]) {
        return None;
    }
    let dir = PathBuf::from(run(argv, ASK).ok()?.trim());
    // npm's folder holds its logs too; `npm cache clean` clears `_cacache`.
    let dir = if c == Cache::Npm {
        dir.join("_cacache")
    } else {
        dir
    };
    dir.is_dir().then_some(dir)
}

fn docker_df() -> Result<String, String> {
    if !installed("docker") {
        return Err("Docker is not installed".into());
    }
    run(&["docker", "system", "df", "--format", "{{json .}}"], ASK)
        .map_err(|e| format!("Docker is not running ({e})"))
}

/// One step of a scan, for a caller showing its progress. Stages run in
/// this order: `repos`, `builds`, `caches`, `docker`; each starts with
/// `done: 0`. A `total` of 0 is a step whose size is not known yet.
#[derive(Debug, Clone, Serialize)]
pub struct ScanStep {
    pub stage: &'static str,
    pub done: usize,
    pub total: usize,
    /// What was just read: a repository, a folder, a cache.
    pub label: String,
}

/// Where a scan reports its steps; called from several threads at once.
pub type Progress<'a> = &'a (dyn Fn(ScanStep) + Sync);

fn step(progress: Progress, stage: &'static str, done: usize, total: usize, label: &str) {
    progress(ScanStep {
        stage,
        done,
        total,
        label: label.to_string(),
    });
}

/// `(path, spot)` pairs measured several at a time; the scan's slow part.
fn measure(spots: &mut [(PathBuf, Spot)], stage: &'static str, progress: Progress) {
    let total = spots.len();
    step(progress, stage, 0, total, "");
    let done = std::sync::atomic::AtomicUsize::new(0);
    let chunk = total.div_ceil(MEASURE_THREADS).max(1);
    std::thread::scope(|s| {
        for part in spots.chunks_mut(chunk) {
            let done = &done;
            s.spawn(move || {
                for (path, spot) in part {
                    spot.bytes = bytes(path);
                    let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    step(progress, stage, n, total, &spot.label);
                }
            });
        }
    });
}

/// Everything clash can free under `root` and on this machine. `sessions`
/// is each running session's (name, folder); agents the process scan finds
/// count too.
pub fn scan(root: &Path, sessions: Vec<(String, String)>, progress: Progress) -> Vec<Spot> {
    let mut out = builds(root, &running_agents(sessions), progress);
    out.extend(machine(progress));
    out
}

/// The build output in `root`'s repositories, measured. `busy` folders are
/// [`resolved`].
fn builds(root: &Path, busy: &[(String, String)], progress: Progress) -> Vec<Spot> {
    let mut measured: Vec<(PathBuf, Spot)> = Vec::new();
    let repos = repos_in(root);
    step(progress, "repos", 0, repos.len(), "");
    for (i, repo) in repos.iter().enumerate() {
        let repo_s = repo.to_string_lossy().into_owned();
        let name = repo
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| repo_s.clone());
        step(progress, "repos", i, repos.len(), &name);
        for dir in pure::BUILD_DIRS {
            let path = repo.join(dir);
            if !path.is_dir() {
                continue;
            }
            // A folder git does not ignore is source, not output.
            if !ignored(repo, dir) {
                continue;
            }
            let refusal = pure::build_refusal(true, pure::in_use(&resolved(&repo_s), busy));
            let clean = Clean::Build {
                repo: repo_s.clone(),
                dir: dir.to_string(),
            };
            measured.push((
                path.clone(),
                Spot {
                    id: clean.id(),
                    kind: "build".into(),
                    label: format!("{name}/{dir}"),
                    path: path.to_string_lossy().into_owned(),
                    bytes: None,
                    up_to: false,
                    removable: refusal.is_none(),
                    reason: refusal
                        .unwrap_or_else(|| "rebuilt or reinstalled when next needed".into()),
                },
            ));
        }
    }
    step(progress, "repos", repos.len(), repos.len(), "");
    measure(&mut measured, "builds", progress);
    let mut out: Vec<Spot> = measured
        .into_iter()
        .map(|(_, s)| s)
        .filter(|s| s.bytes.is_none_or(|b| b >= pure::MIN_LISTED))
        .collect();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.label.cmp(&b.label)));
    out
}

/// The package caches and Docker leftovers, measured.
fn machine(progress: Progress) -> Vec<Spot> {
    let mut measured: Vec<(PathBuf, Spot)> = Vec::new();
    for c in Cache::ALL {
        step(progress, "caches", 0, 0, c.label());
        if let Some(dir) = cache_dir(c) {
            measured.push((
                dir.clone(),
                Spot {
                    id: Clean::Cache(c).id(),
                    kind: "cache".into(),
                    label: c.label().into(),
                    path: dir.to_string_lossy().into_owned(),
                    bytes: None,
                    up_to: c.partial(),
                    removable: true,
                    reason: c.after().into(),
                },
            ));
        }
    }
    measure(&mut measured, "caches", progress);
    let mut out: Vec<Spot> = measured.into_iter().map(|(_, s)| s).collect();
    step(progress, "docker", 0, 1, "");
    let df = docker_df();
    step(progress, "docker", 1, 1, "");
    for d in Docker::ALL {
        let (bytes, removable, reason) = match &df {
            Ok(text) => (
                pure::docker_reclaimable(text, d),
                true,
                "volumes are never touched".to_string(),
            ),
            Err(e) => (None, false, e.clone()),
        };
        out.push(Spot {
            id: Clean::Docker(d).id(),
            kind: "docker".into(),
            label: d.label().into(),
            path: String::new(),
            bytes,
            up_to: d.partial(),
            removable,
            reason,
        });
        if df.is_err() {
            break;
        }
    }
    out
}

/// What a run did with each id it was given.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    /// (id, bytes freed when measurable).
    pub freed: Vec<(String, Option<u64>)>,
    /// (id, why it was not run or failed).
    pub failed: Vec<(String, String)>,
}

/// Re-check one spot now and say what to measure before and after.
fn checked(c: &Clean, root: &Path, busy: &[(String, String)]) -> Result<Option<PathBuf>, String> {
    match c {
        Clean::Build { repo, dir } => {
            let repo_path = PathBuf::from(repo);
            if !repos_in(root).contains(&repo_path) {
                return Err(format!("{repo} is not a repository in {}", root.display()));
            }
            let user = pure::in_use(&resolved(repo), busy);
            if let Some(why) = pure::build_refusal(ignored(&repo_path, dir), user) {
                return Err(why);
            }
            Ok(Some(repo_path.join(dir)))
        }
        Clean::Cache(cache) => cache_dir(*cache)
            .map(Some)
            .ok_or_else(|| format!("{} is not installed", cache.locate()[0])),
        Clean::Docker(_) => docker_df().map(|_| None),
    }
}

/// Free each spot in `ids`, re-checked first: one that is in use now, or
/// that clash did not list, is reported and left alone. `sessions` as for
/// [`scan`].
pub fn run_clean(ids: &[String], root: &Path, sessions: Vec<(String, String)>) -> Outcome {
    clean(ids, root, &running_agents(sessions))
}

fn clean(ids: &[String], root: &Path, busy: &[(String, String)]) -> Outcome {
    let mut out = Outcome::default();
    for id in ids {
        let Some(c) = Clean::parse(id) else {
            out.failed
                .push((id.clone(), "not something clash frees".into()));
            continue;
        };
        let target = match checked(&c, root, busy) {
            Ok(t) => t,
            Err(e) => {
                out.failed.push((id.clone(), e));
                continue;
            }
        };
        let size = |t: &Option<PathBuf>| match (&c, t) {
            (Clean::Docker(d), _) => docker_df()
                .ok()
                .and_then(|o| pure::docker_reclaimable(&o, *d)),
            (_, Some(p)) => bytes(p),
            (_, None) => None,
        };
        let before = size(&target);
        let argv = c.argv();
        let words: Vec<&str> = argv.iter().map(String::as_str).collect();
        match run(&words, CLEAN) {
            Ok(_) => out
                .freed
                .push((id.clone(), pure::freed(before, size(&target)))),
            Err(e) => out
                .failed
                .push((id.clone(), format!("{}: {e}", argv.join(" ")))),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn ignored_build_output_is_listed_and_cleared_tracked_folders_stay() {
        let tmp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        let repo = root.join("app");
        std::fs::create_dir_all(repo.join("target/debug")).unwrap();
        std::fs::create_dir_all(repo.join("dist")).unwrap();
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(repo.join("target/debug/big"), vec![1u8; 2 << 20]).unwrap();
        std::fs::write(repo.join("dist/kept.js"), "x").unwrap();

        let steps = std::sync::Mutex::new(Vec::new());
        let spots = builds(&root, &[], &|s| steps.lock().unwrap().push(s));
        let steps = steps.into_inner().unwrap();
        let seen: Vec<_> = steps.iter().map(|s| (s.stage, s.done, s.total)).collect();
        assert_eq!(
            seen,
            [
                ("repos", 0, 1),
                ("repos", 0, 1),
                ("repos", 1, 1),
                ("builds", 0, 1),
                ("builds", 1, 1)
            ]
        );
        assert_eq!(steps[1].label, "app");
        assert_eq!(steps[4].label, "app/target");
        let target = spots.iter().find(|s| s.label == "app/target").unwrap();
        assert!(target.removable);
        assert!(target.bytes.unwrap() >= 2 << 20);
        assert!(
            !spots.iter().any(|s| s.label == "app/dist"),
            "dist is not ignored here: source, not output"
        );
        let dist = Clean::Build {
            repo: repo.to_string_lossy().into_owned(),
            dir: "dist".into(),
        };

        let busy = vec![("agent".to_string(), repo.to_string_lossy().into_owned())];
        let refused = clean(std::slice::from_ref(&target.id), &root, &busy);
        assert!(refused.failed[0].1.contains("in use by agent"));
        assert!(repo.join("target/debug/big").exists());

        let ran = clean(&[target.id.clone(), dist.id(), "x:y".into()], &root, &[]);
        assert_eq!(ran.freed.len(), 1);
        assert!(ran.freed[0].1.unwrap() >= 2 << 20);
        assert!(!repo.join("target/debug/big").exists());
        assert!(repo.join("dist/kept.js").exists());
        assert_eq!(ran.failed.len(), 2);
    }
}
