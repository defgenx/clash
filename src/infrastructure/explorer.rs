//! IO half of the file explorer: directory listings, `git status`, the file
//! index the fuzzy finder searches, the search in files, file previews and
//! the editor's save.
//! Every decision is in `application::explorer`; `write_text` is the only
//! wrapper that writes.
//!
//! All of it is blocking (`std::fs`, `std::process`). The GUI runs it on the
//! blocking pool: the daemon shares the async runtime, and a `git status` on
//! a large repository holding a worker would starve it.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use base64::Engine;

use crate::application::explorer::{self, ExplorerEntry, GitSummary, PreviewKind, SearchHit};

/// Cap on the fuzzy finder's index. A checkout past this is searched only in
/// its first `MAX_INDEXED_FILES` paths; the panel says so.
pub const MAX_INDEXED_FILES: usize = 200_000;

fn resolve(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let sub = explorer::safe_rel(rel).ok_or_else(|| format!("invalid path: {rel}"))?;
    Ok(root.join(sub))
}

/// Children of `rel` under `root`, sorted. Ignored entries are flagged, and
/// dropped unless `show_ignored`.
pub fn list_dir(root: &Path, rel: &str, show_ignored: bool) -> Result<Vec<ExplorerEntry>, String> {
    let dir = resolve(root, rel)?;
    let read = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut entries = Vec::new();
    for item in read.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        if explorer::always_hidden(&name) {
            continue;
        }
        let is_symlink = item.file_type().map(|t| t.is_symlink()).unwrap_or(false);
        // Follow links for the kind, so a linked folder expands like a folder.
        let meta = std::fs::metadata(item.path()).ok();
        entries.push(ExplorerEntry {
            rel: explorer::join_rel(rel, &name),
            name,
            is_dir: meta.as_ref().is_some_and(|m| m.is_dir()),
            is_symlink,
            ignored: false,
            size: meta.map(|m| m.len()).unwrap_or(0),
        });
    }
    let rels: Vec<&str> = entries.iter().map(|e| e.rel.as_str()).collect();
    let ignored = ignored_among(root, &rels);
    for e in &mut entries {
        e.ignored = ignored.contains(&e.rel);
    }
    if !show_ignored {
        entries.retain(|e| !e.ignored);
    }
    explorer::sort_entries(&mut entries);
    Ok(entries)
}

/// Which of `rels` git ignores, in one `git check-ignore --stdin` call.
/// Outside a repository (or without git) nothing is ignored.
fn ignored_among(root: &Path, rels: &[&str]) -> HashSet<String> {
    if rels.is_empty() {
        return HashSet::new();
    }
    let child = Command::new("git")
        .args(["check-ignore", "-z", "--stdin"])
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return HashSet::new();
    };
    if let Some(mut stdin) = child.stdin.take() {
        let input: Vec<u8> = rels
            .iter()
            .flat_map(|r| [r.as_bytes(), b"\0"].concat())
            .collect();
        let _ = stdin.write_all(&input);
    }
    let mut out = Vec::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_end(&mut out);
    }
    let _ = child.wait();
    String::from_utf8_lossy(&out)
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn git_output(root: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// Branch, ahead/behind and per-path status under `root`; `None` outside a
/// repository.
pub fn git_status(root: &Path) -> Option<GitSummary> {
    let prefix = git_output(root, &["rev-parse", "--show-prefix"])?;
    let prefix = String::from_utf8_lossy(&prefix).trim().to_string();
    let out = git_output(root, &["status", "--porcelain=v1", "-z", "-b"])?;
    Some(explorer::parse_status(&out, &prefix))
}

/// Every file under `root` the finder can search: git's view (tracked plus
/// untracked-but-not-ignored) inside a repository, otherwise a bounded walk
/// that skips dot-folders and dependency/build trees. The flag says the cap
/// was hit.
pub fn list_files(root: &Path) -> (Vec<String>, bool) {
    if let Some(out) = git_output(
        root,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ],
    ) {
        let mut files: Vec<String> = String::from_utf8_lossy(&out)
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        // A file both staged-deleted and present lists twice; and --cached
        // lists files deleted from the work tree, which cannot be opened.
        files.sort_unstable();
        files.dedup();
        files.retain(|f| root.join(f).exists());
        let capped = files.len() > MAX_INDEXED_FILES;
        files.truncate(MAX_INDEXED_FILES);
        return (files, capped);
    }
    let mut files = Vec::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, rel)) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in read.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            let child_rel = explorer::join_rel(&rel, &name);
            match item.file_type() {
                Ok(t) if t.is_dir() => {
                    if !explorer::skip_in_walk(&name) {
                        stack.push((item.path(), child_rel));
                    }
                }
                Ok(_) => files.push(child_rel),
                Err(_) => {}
            }
            if files.len() >= MAX_INDEXED_FILES {
                return (files, true);
            }
        }
    }
    (files, false)
}

/// What the preview tab renders. Text comes as text, images as base64 with
/// their MIME type; the other kinds carry only the size.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePreview {
    pub kind: PreviewKind,
    pub path: String,
    pub size: u64,
    pub text: Option<String>,
    pub base64: Option<String>,
    pub mime: Option<String>,
    /// Text kinds only: what `write_text` must be given to save over it.
    pub stamp: Option<String>,
    /// The text is a lossy decoding (not UTF-8), so it cannot be edited.
    pub lossy: bool,
}

pub fn read_preview(root: &Path, rel: &str) -> Result<FilePreview, String> {
    let path = resolve(root, rel)?;
    let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.is_dir() {
        return Err(format!("{} is a folder", path.display()));
    }
    let size = meta.len();
    let mut sample = vec![0u8; 8192];
    let n = std::fs::File::open(&path)
        .and_then(|mut f| f.read(&mut sample))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    sample.truncate(n);
    let kind = explorer::classify(rel, size, &sample);
    let mut preview = FilePreview {
        kind,
        path: path.to_string_lossy().into_owned(),
        size,
        text: None,
        base64: None,
        mime: None,
        stamp: None,
        lossy: false,
    };
    match kind {
        PreviewKind::Text | PreviewKind::Markdown => {
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            preview.stamp = Some(explorer::content_stamp(&bytes));
            preview.lossy = std::str::from_utf8(&bytes).is_err();
            preview.text = Some(String::from_utf8_lossy(&bytes).into_owned());
        }
        PreviewKind::Image => {
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            preview.base64 = Some(base64::engine::general_purpose::STANDARD.encode(bytes));
            preview.mime = explorer::image_mime(rel).map(str::to_string);
        }
        PreviewKind::Binary | PreviewKind::TooLarge => {}
    }
    Ok(preview)
}

/// What a save reports back: the stamp the next save must name.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteOutcome {
    pub stamp: String,
    pub size: u64,
}

/// Save `text` over `rel` under `root` — only when the file is still the one
/// `expected` names (`application::explorer::write_refusal`). A symlink is
/// written through, and the file keeps its permissions.
pub fn write_text(
    root: &Path,
    rel: &str,
    text: &str,
    expected: Option<&str>,
) -> Result<WriteOutcome, String> {
    let path = resolve(root, rel)?;
    if rel.is_empty() || path.is_dir() {
        return Err(format!("{} is a folder", path.display()));
    }
    // Atomic write renames over the target, which would replace a link.
    let target = std::fs::canonicalize(&path).unwrap_or(path);
    let existing = match std::fs::read(&target) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", target.display())),
    };
    if let Some(why) = explorer::write_refusal(existing.as_deref(), expected, text.len()) {
        return Err(why);
    }
    let perms = std::fs::metadata(&target).ok().map(|m| m.permissions());
    crate::infrastructure::fs::atomic::write_atomic(&target, text.as_bytes())
        .map_err(|e| format!("{}: {e}", target.display()))?;
    if let Some(perms) = perms {
        // Best effort: the content is saved either way.
        let _ = std::fs::set_permissions(&target, perms);
    }
    Ok(WriteOutcome {
        stamp: explorer::content_stamp(text.as_bytes()),
        size: text.len() as u64,
    })
}

/// What a search is asked for. `definition` looks for the declaration of
/// `query` (a whole word, exact case) and falls back to its uses.
#[derive(Debug, Clone, Default)]
pub struct SearchRequest {
    pub query: String,
    /// `None` is smart case.
    pub case_sensitive: Option<bool>,
    pub whole_word: bool,
    pub definition: bool,
    /// The file a definition is looked up from; its hits rank first.
    pub from: Option<String>,
    pub limit: usize,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchOutcome {
    pub hits: Vec<SearchHit>,
    /// Files holding a hit, counted before the list was cut.
    pub files: usize,
    /// The list was cut at the limit.
    pub capped: bool,
    /// The search was cancelled before it covered every file.
    pub stopped: bool,
}

/// Search `files` (paths relative to `root`) for the request, on a few
/// threads. Binary files and files over the preview limit are skipped.
/// `cancelled` is polled between files.
pub fn search_files(
    root: &Path,
    files: &[String],
    req: &SearchRequest,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> SearchOutcome {
    let (case, word) = if req.definition {
        (Some(true), true)
    } else {
        (req.case_sensitive, req.whole_word)
    };
    let Some(matcher) = explorer::Matcher::new(&req.query, case, word) else {
        return SearchOutcome::default();
    };
    let limit = req.limit.clamp(1, explorer::MAX_SEARCH_HITS);
    let next = AtomicUsize::new(0);
    let total = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(1, 8);
    let search_one = |rel: &str| -> Vec<SearchHit> {
        let path = root.join(rel);
        let small = std::fs::metadata(&path).is_ok_and(|m| m.len() <= explorer::MAX_TEXT_BYTES);
        let Some(bytes) = small.then(|| std::fs::read(&path).ok()).flatten() else {
            return Vec::new();
        };
        if explorer::looks_binary(&bytes) {
            return Vec::new();
        }
        let content = String::from_utf8_lossy(&bytes);
        explorer::line_matches(&content, &matcher, explorer::MAX_HITS_PER_FILE)
            .iter()
            .map(|m| {
                let def = req.definition && explorer::is_definition(m.text, m.at, matcher.len());
                explorer::search_hit(rel, m, matcher.len(), def)
            })
            .collect()
    };
    let mut found: Vec<(usize, Vec<SearchHit>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        // A definition lookup reads everything: its hits are
                        // filtered afterwards.
                        let full = !req.definition && total.load(Ordering::Relaxed) >= limit;
                        if i >= files.len() || full || cancelled() {
                            break;
                        }
                        let hits = search_one(&files[i]);
                        if !hits.is_empty() {
                            total.fetch_add(hits.len(), Ordering::Relaxed);
                            mine.push((i, hits));
                        }
                    }
                    mine
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    found.sort_by_key(|(i, _)| *i);
    let mut hits: Vec<SearchHit> = found.into_iter().flat_map(|(_, h)| h).collect();
    if req.definition {
        if hits.iter().any(|h| h.definition) {
            hits.retain(|h| h.definition);
        }
        explorer::rank_definitions(&mut hits, req.from.as_deref());
    }
    let mut files_hit: Vec<&str> = hits.iter().map(|h| h.rel.as_str()).collect();
    files_hit.sort_unstable();
    files_hit.dedup();
    let files_hit = files_hit.len();
    let capped = hits.len() > limit || (!req.definition && total.load(Ordering::Relaxed) >= limit);
    hits.truncate(limit);
    SearchOutcome {
        hits,
        files: files_hit,
        capped,
        stopped: cancelled(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_reads_text_files_and_finds_definitions() {
        let dir = std::env::temp_dir().join(format!("clash-search-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("src/a.rs"),
            "fn boot() {}\nfn main() { boot(); }\n",
        )
        .unwrap();
        std::fs::write(dir.join("src/b.py"), "def boot():\n    pass\nBoot = boot\n").unwrap();
        std::fs::write(dir.join("blob.bin"), b"boot\0boot").unwrap();
        let files: Vec<String> = ["blob.bin", "gone.rs", "src/a.rs", "src/b.py"]
            .map(String::from)
            .to_vec();
        let never = || false;

        let req = SearchRequest {
            query: "boot".into(),
            limit: 100,
            ..Default::default()
        };
        let all = search_files(&dir, &files, &req, &never);
        let at: Vec<_> = all.hits.iter().map(|h| (h.rel.as_str(), h.line)).collect();
        assert_eq!(
            at,
            [
                ("src/a.rs", 1),
                ("src/a.rs", 2),
                ("src/b.py", 1),
                ("src/b.py", 3)
            ]
        );
        assert_eq!((all.files, all.capped, all.stopped), (2, false, false));

        let cut = search_files(
            &dir,
            &files,
            &SearchRequest {
                limit: 1,
                ..req.clone()
            },
            &never,
        );
        assert_eq!((cut.hits.len(), cut.capped), (1, true));

        // The declaration, the clicked file's kind first; never the uses.
        let def = SearchRequest {
            definition: true,
            from: Some("src/other.py".into()),
            ..req.clone()
        };
        let found = search_files(&dir, &files, &def, &never);
        let at: Vec<_> = found
            .hits
            .iter()
            .map(|h| (h.rel.as_str(), h.line))
            .collect();
        assert_eq!(at, [("src/b.py", 1), ("src/a.rs", 1)]);
        // A name nothing declares falls back to where it is used.
        let used = SearchRequest {
            query: "pass".into(),
            ..def
        };
        let found = search_files(&dir, &files, &used, &never);
        assert_eq!(found.hits.len(), 1);
        assert!(!found.hits[0].definition);

        let stopped = search_files(&dir, &files, &req, &|| true);
        assert!(stopped.hits.is_empty() && stopped.stopped);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn listing_sorts_hides_git_and_rejects_escapes() {
        let dir = std::env::temp_dir().join(format!("clash-explorer-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join("b.txt"), "b").unwrap();
        std::fs::write(dir.join("sub/a.txt"), "a").unwrap();

        let top = list_dir(&dir, "", true).unwrap();
        let names: Vec<_> = top.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["sub", "b.txt"]);
        let sub = list_dir(&dir, "sub", true).unwrap();
        assert_eq!(sub[0].rel, "sub/a.txt");
        assert!(list_dir(&dir, "../", true).is_err());

        let p = read_preview(&dir, "b.txt").unwrap();
        assert_eq!(p.kind, PreviewKind::Text);
        assert_eq!(p.text.as_deref(), Some("b"));
        assert!(read_preview(&dir, "sub").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_save_needs_the_stamp_it_read_and_keeps_links_and_modes() {
        let dir = std::env::temp_dir().join(format!("clash-explorer-w-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("run.sh"), "echo a\n").unwrap();
        let stamp = read_preview(&dir, "run.sh").unwrap().stamp.unwrap();

        let saved = write_text(&dir, "run.sh", "echo b\n", Some(&stamp)).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("run.sh")).unwrap(),
            "echo b\n"
        );
        // The stale stamp is refused and the file is left alone.
        let err = write_text(&dir, "run.sh", "echo c\n", Some(&stamp)).unwrap_err();
        assert!(err.starts_with(explorer::CHANGED_ON_DISK), "{err}");
        assert_eq!(
            std::fs::read_to_string(dir.join("run.sh")).unwrap(),
            "echo b\n"
        );
        // The stamp a save returns is the one the next save names.
        write_text(&dir, "run.sh", "echo c\n", Some(&saved.stamp)).unwrap();

        assert!(write_text(&dir, "../out.txt", "x", None).is_err());
        assert!(write_text(&dir, "", "x", None).is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.join("run.sh"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
            std::os::unix::fs::symlink(dir.join("run.sh"), dir.join("link.sh")).unwrap();
            write_text(&dir, "link.sh", "echo d\n", None).unwrap();
            assert!(dir.join("link.sh").symlink_metadata().unwrap().is_symlink());
            assert_eq!(
                std::fs::read_to_string(dir.join("run.sh")).unwrap(),
                "echo d\n"
            );
            let mode = std::fs::metadata(dir.join("run.sh"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_repository_hides_ignored_entries_and_reports_status() {
        let dir = std::env::temp_dir().join(format!("clash-explorer-git-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(dir.join("target")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .args(["-c", "user.email=t@t", "-c", "user.name=t"])
                .args(args)
                .current_dir(&dir)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(dir.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(dir.join("src/app.rs"), "fn a() {}").unwrap();
        std::fs::write(dir.join("target/out.bin"), "x").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "init"]);
        std::fs::write(dir.join("src/app.rs"), "fn b() {}").unwrap();
        std::fs::write(dir.join("src/new.rs"), "").unwrap();

        let names = |show| -> Vec<String> {
            list_dir(&dir, "", show)
                .unwrap()
                .into_iter()
                .map(|e| e.name)
                .collect()
        };
        assert_eq!(names(false), ["src", ".gitignore"]);
        assert_eq!(names(true), ["src", "target", ".gitignore"]);
        assert!(list_dir(&dir, "", true).unwrap()[1].ignored);

        let st = git_status(&dir.join("src")).unwrap();
        assert_eq!(st.branch.as_deref(), Some("main"));
        let marks: Vec<_> = st
            .entries
            .iter()
            .map(|e| (e.rel.as_str(), e.mark))
            .collect();
        assert_eq!(
            marks,
            [
                ("app.rs", explorer::GitMark::Modified),
                ("new.rs", explorer::GitMark::Untracked)
            ]
        );

        let (files, capped) = list_files(&dir);
        assert!(!capped);
        assert_eq!(files, [".gitignore", "src/app.rs", "src/new.rs"]);
        let found = explorer::rank_files("app", files.iter().map(String::as_str), 10);
        assert_eq!(found[0].rel, "src/app.rs");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
