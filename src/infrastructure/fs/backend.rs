//! Filesystem implementation of the DataRepository port.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::adapters::format;
use crate::domain::entities::{InboxMessage, ScratchNote, Session, Subagent, Task, Team};
use crate::domain::error::Result;
use crate::domain::ports::DataRepository;
use crate::infrastructure::fs::atomic::write_atomic;

/// Allowed text extensions for scratch notes; anything else gets `.md` appended.
const SCRATCH_TEXT_EXTS: &[&str] = &["md", "markdown", "txt", "text", "org", "rst"];

/// Shorthand for a scratch validation error.
fn scratch_err(msg: impl Into<String>) -> crate::domain::error::DomainError {
    crate::domain::error::DomainError::Parse(msg.into())
}

/// Validate a single path component (a file or folder name).
///
/// Rejects empties, path separators, `.`/`..`, and NULs so a component can
/// never traverse out of the scratch root. Pure — unit-tested directly.
/// `pub(crate)` because the workflows store reuses the same guarantee.
pub(crate) fn sanitize_component(name: &str) -> Result<String> {
    let t = name.trim();
    if t.is_empty() {
        return Err(scratch_err("Name cannot be empty"));
    }
    if t.contains('/') || t.contains('\\') || t.contains('\0') || t == "." || t == ".." {
        return Err(scratch_err(format!("Invalid name: '{}'", t)));
    }
    Ok(t.to_string())
}

/// Validate a team name used as a directory: non-empty, no path separators or
/// `..`. Shared by create/update/rename so the rules never drift.
fn validate_team_name(name: &str) -> Result<()> {
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
        return Err(crate::domain::error::DomainError::Parse(format!(
            "Invalid team name: '{}'",
            name
        )));
    }
    Ok(())
}

/// Validate a relative parent path (POSIX `/` separators; empty = scratch root).
///
/// Every segment is checked with [`sanitize_component`], so `..`/absolute
/// segments are rejected and the joined result can never escape the scratch
/// root. Returns the cleaned segments. Pure — unit-tested directly.
fn sanitize_rel_path(rel: &str) -> Result<Vec<String>> {
    let rel = rel.trim().trim_matches('/');
    if rel.is_empty() {
        return Ok(Vec::new());
    }
    rel.split('/')
        .filter(|s| !s.is_empty())
        .map(sanitize_component)
        .collect()
}

/// Turn a user-supplied note title into a safe file name.
///
/// Rejects path separators and `..` (no escaping the scratch dir), trims
/// whitespace, and appends `.md` unless the title already ends in a known
/// text extension. Pure so it can be unit-tested directly.
fn sanitize_note_filename(title: &str) -> Result<String> {
    let trimmed = sanitize_component(title)
        .map_err(|_| scratch_err(format!("Invalid scratch title: '{}'", title.trim())))?;
    let has_text_ext = std::path::Path::new(&trimmed)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| SCRATCH_TEXT_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false);
    if has_text_ext {
        Ok(trimmed)
    } else {
        Ok(format!("{}.md", trimmed))
    }
}

/// Relative POSIX path of `path` under `root` (e.g. `sql/query.sql`).
/// Returns `None` when `path` is not strictly under `root` or contains a
/// non-normal component (so it can double as a containment check).
fn rel_id(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for comp in rel.components() {
        match comp {
            std::path::Component::Normal(s) => parts.push(s.to_string_lossy().to_string()),
            _ => return None,
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

/// Relative path of the containing directory of `rel` (`""` = root).
fn parent_of(rel: &str) -> String {
    match rel.rfind('/') {
        Some(i) => rel[..i].to_string(),
        None => String::new(),
    }
}

/// Build a `ScratchNote` view DTO for a file *or* directory under `root`
/// (reads filesystem metadata). Returns `None` for entries that are neither
/// a file nor a directory, or that resolve outside `root`.
fn node_from_entry(root: &Path, path: &Path) -> Option<ScratchNote> {
    let meta = std::fs::metadata(path).ok()?;
    let is_dir = meta.is_dir();
    if !is_dir && !meta.is_file() {
        return None;
    }
    let id = rel_id(root, path)?;
    let file_name = path.file_name()?.to_string_lossy().to_string();
    let title = if is_dir {
        file_name
    } else {
        path.file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or(file_name)
    };
    let updated_at = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Some(ScratchNote {
        depth: id.matches('/').count(),
        parent: parent_of(&id),
        title,
        path: path.to_string_lossy().to_string(),
        updated_at,
        size: if is_dir { 0 } else { meta.len() },
        is_dir,
        id,
    })
}

/// Recursively flatten the scratch tree under `dir` into `out` in depth-first
/// **pre-order**: at each level, directories (alphabetical, case-insensitive)
/// come first — each immediately followed by its own subtree — then files. The
/// resulting order is exactly what both frontends render as an indented tree.
fn collect_scratch_tree(root: &Path, dir: &Path, out: &mut Vec<ScratchNote>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in entries.filter_map(|e| e.ok()) {
        match entry.file_type() {
            Ok(ft) if ft.is_dir() => dirs.push(entry.path()),
            Ok(ft) if ft.is_file() => files.push(entry.path()),
            _ => {}
        }
    }
    let by_name = |a: &PathBuf, b: &PathBuf| {
        let an = a
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        let bn = b
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        an.cmp(&bn)
    };
    dirs.sort_by(by_name);
    files.sort_by(by_name);
    for d in dirs {
        if let Some(node) = node_from_entry(root, &d) {
            out.push(node);
        }
        collect_scratch_tree(root, &d, out);
    }
    for f in files {
        if let Some(node) = node_from_entry(root, &f) {
            out.push(node);
        }
    }
}

/// Per-project cached session data with cheap shared ownership.
struct SessionCache {
    /// Cached sessions per project directory.
    projects: HashMap<PathBuf, Arc<Vec<Session>>>,
    /// Project directories that need re-scanning on next load.
    dirty_projects: HashSet<PathBuf>,
    /// Sessions to rebuild inside an otherwise cached project. A project
    /// holds a hundred transcripts; one of them being written is no reason
    /// to re-parse the other ninety-nine.
    dirty_sessions: HashMap<PathBuf, HashSet<String>>,
    /// Whether the cache has been populated at least once.
    initialized: bool,
}

impl SessionCache {
    fn new() -> Self {
        Self {
            projects: HashMap::new(),
            dirty_projects: HashSet::new(),
            dirty_sessions: HashMap::new(),
            initialized: false,
        }
    }
}

/// What a change under `~/.claude/projects` means for the session list.
#[derive(Debug, PartialEq, Eq)]
pub enum ProjectChange {
    /// Nothing the list reads: memory files, tool results, subagent metadata.
    Ignore,
    /// One session's row: its transcript, or its subagent transcripts.
    Session { project: PathBuf, id: String },
    /// The whole project (its index, or a file clash doesn't know).
    Project(PathBuf),
}

/// Classify one changed path (pure). The rows are built from
/// `<project>/<id>.jsonl`, `<project>/sessions-index.json` and the
/// `.jsonl` count of `<project>/<id>/subagents/`, so only those count.
pub fn classify_project_change(projects_dir: &Path, path: &Path) -> ProjectChange {
    let Ok(rel) = path.strip_prefix(projects_dir) else {
        return ProjectChange::Ignore;
    };
    let parts: Vec<&str> = rel.iter().filter_map(|c| c.to_str()).collect();
    let project = |p: &str| projects_dir.join(p);
    let is_jsonl = |f: &str| f.ends_with(".jsonl");
    match parts.as_slice() {
        [p] => ProjectChange::Project(project(p)),
        [p, f] if is_jsonl(f) => ProjectChange::Session {
            project: project(p),
            id: f.trim_end_matches(".jsonl").to_string(),
        },
        [_, "memory"] => ProjectChange::Ignore,
        // A session's own directory (`<id>/`, holding subagents and tool
        // results) appearing changes nothing until a subagent lands in it.
        [_, f] if !f.contains('.') => ProjectChange::Ignore,
        [p, _] => ProjectChange::Project(project(p)),
        [p, id, "subagents"] => ProjectChange::Session {
            project: project(p),
            id: id.to_string(),
        },
        [p, id, "subagents", f] if is_jsonl(f) => ProjectChange::Session {
            project: project(p),
            id: id.to_string(),
        },
        _ => ProjectChange::Ignore,
    }
}

/// Claude Code's project-dir encoding: every non-alphanumeric byte becomes
/// `-` (e.g. `/Users/x/alumni_connect` → `-Users-x-alumni-connect`). Used to
/// locate a session's transcript directory under `~/.claude/projects/`.
pub fn encode_project_dir(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Production filesystem-based data repository.
pub struct FsBackend {
    base_dir: PathBuf,
    /// Where scratch notes are stored. Defaults to `<base_dir>/clash/scratch`
    /// but can be overridden from config (`with_scratch_dir`) or changed at
    /// runtime from the GUI Settings panel (`set_scratch_dir`). Interior
    /// mutability mirrors `session_cache`, so the `&self` port methods and the
    /// shared GUI state can both see updates without rebuilding the backend.
    scratch_dir: Mutex<PathBuf>,
    /// Where workflow items are stored. A dedicated root, deliberately
    /// independent of `scratch_dir` (scratches are free-form notes; workflows
    /// are a structured store). Defaults to `<base_dir>/clash/workflows`,
    /// overridable from config (`with_workflows_dir`) or at runtime from the
    /// GUI Settings panel (`set_workflows_dir`). Same interior-mutability
    /// rationale as `scratch_dir`.
    workflows_dir: Mutex<PathBuf>,
    /// Per-project session cache to avoid re-parsing unchanged projects.
    /// OMP buckets are cached in the same map, keyed by their own path.
    session_cache: Mutex<SessionCache>,
    /// OMP agent dir (`~/.omp/agent`) whose `sessions/` is listed alongside
    /// Claude's projects. `None` lists Claude sessions only.
    omp_dir: Option<PathBuf>,
    /// Hermes home whose `state.db` is listed alongside, when set.
    hermes_home: Option<PathBuf>,
}

impl FsBackend {
    pub fn new(base_dir: PathBuf) -> Self {
        let scratch_dir = base_dir.join("clash").join("scratch");
        let workflows_dir = base_dir.join("clash").join("workflows");
        Self {
            base_dir,
            scratch_dir: Mutex::new(scratch_dir),
            workflows_dir: Mutex::new(workflows_dir),
            session_cache: Mutex::new(SessionCache::new()),
            omp_dir: None,
            hermes_home: None,
        }
    }

    /// Builder: also list OMP sessions from `dir` (its `sessions/` subtree).
    pub fn with_omp_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.omp_dir = dir;
        self
    }

    /// Builder: also list Hermes sessions from the store under `home`.
    pub fn with_hermes_home(mut self, home: Option<PathBuf>) -> Self {
        self.hermes_home = home;
        self
    }

    /// The Hermes conversation of `session_id` (a clash id or any Hermes id).
    fn hermes_conversation(
        &self,
        session_id: &str,
    ) -> Option<crate::infrastructure::hermes::Conversation> {
        let home = self.hermes_home.as_deref()?;
        let convs = crate::infrastructure::hermes::load_conversations(home);
        crate::infrastructure::hermes::find(&convs, session_id).cloned()
    }

    /// One Hermes conversation as a session row. Status is the most idle
    /// thing a store can say (`Waiting`); liveness is the pipeline's call.
    fn build_hermes_session(
        home: &Path,
        c: &crate::infrastructure::hermes::Conversation,
    ) -> Session {
        let first_prompt = crate::infrastructure::hermes::first_prompt(home, &c.root);
        let summary = match c.title.as_deref() {
            Some(t) => t.to_string(),
            None => first_prompt
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .chars()
                .take(80)
                .collect(),
        };
        let last_modified = chrono::DateTime::from_timestamp(c.last_activity as i64, 0)
            .map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        let (worktree, worktree_project) = match Self::detect_worktree(&c.cwd) {
            Some(info) => (Some(info.name), info.parent_project),
            None => (None, None),
        };
        Session {
            id: c.row_id.clone(),
            agent: crate::domain::entities::AgentKind::Hermes,
            project: encode_project_dir(&c.cwd),
            project_path: c.cwd.clone(),
            last_modified,
            summary,
            first_prompt,
            git_branch: Self::detect_git_branch(&c.cwd),
            is_running: true,
            status: crate::domain::entities::SessionStatus::Waiting,
            worktree,
            worktree_project,
            ..Session::default()
        }
    }

    /// `<omp_dir>/sessions`, when OMP sessions are listed.
    pub fn omp_sessions_dir(&self) -> Option<PathBuf> {
        self.omp_dir
            .as_deref()
            .map(crate::infrastructure::omp::sessions_root)
    }

    /// The OMP transcript of `session_id`, if it is an OMP session.
    fn omp_session_file(&self, session_id: &str) -> Option<PathBuf> {
        crate::infrastructure::omp::find_session_file(self.omp_dir.as_deref()?, session_id)
    }

    /// Builder: override the scratch directory from config. `None` keeps the
    /// default established in `new`.
    pub fn with_scratch_dir(self, dir: Option<PathBuf>) -> Self {
        if let Some(dir) = dir {
            *self.scratch_dir.lock().unwrap() = dir;
        }
        self
    }

    /// Current scratch-notes directory.
    pub fn scratch_dir(&self) -> PathBuf {
        self.scratch_dir.lock().unwrap().clone()
    }

    /// Change the scratch-notes directory at runtime (GUI Settings).
    ///
    /// `dead_code` is allowed because the only non-test caller is the sibling
    /// `clash-gui` crate; the TUI sets the directory once via `with_scratch_dir`.
    #[allow(dead_code)]
    pub fn set_scratch_dir(&self, dir: PathBuf) {
        *self.scratch_dir.lock().unwrap() = dir;
    }

    /// Builder: override the workflows directory from config. `None` keeps
    /// the default established in `new`.
    pub fn with_workflows_dir(self, dir: Option<PathBuf>) -> Self {
        if let Some(dir) = dir {
            *self.workflows_dir.lock().unwrap() = dir;
        }
        self
    }

    /// Current workflow-items directory.
    ///
    /// `dead_code` is allowed temporarily: the workflow port impls (next
    /// commit) become the in-crate callers; the GUI Settings panel is the
    /// external one.
    #[allow(dead_code)]
    pub fn workflows_dir(&self) -> PathBuf {
        self.workflows_dir.lock().unwrap().clone()
    }

    /// Change the workflow-items directory at runtime (GUI Settings).
    ///
    /// `dead_code` is allowed because the only non-test caller is the sibling
    /// `clash-gui` crate; the TUI sets the directory once via
    /// `with_workflows_dir`.
    #[allow(dead_code)]
    pub fn set_workflows_dir(&self, dir: PathBuf) {
        *self.workflows_dir.lock().unwrap() = dir;
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn projects_dir(&self) -> PathBuf {
        self.base_dir.join("projects")
    }

    /// Mark what the changed paths affect for re-loading next time: one
    /// session where a transcript changed, a whole project only for its
    /// index (`classify_project_change`). Paths outside the projects tree
    /// and the OMP sessions root are ignored.
    pub fn invalidate_session_cache(&self, changed_paths: &[PathBuf]) {
        let projects_dir = self.projects_dir();
        let omp_root = self.omp_sessions_dir();
        if let Ok(mut cache) = self.session_cache.lock() {
            for path in changed_paths {
                // OMP: the bucket is the first component under the sessions root.
                if let Some(root) = omp_root.as_deref() {
                    if let Ok(rel) = path.strip_prefix(root) {
                        if let Some(bucket) = rel.components().next() {
                            cache.dirty_projects.insert(root.join(bucket));
                        }
                        continue;
                    }
                }
                match classify_project_change(&projects_dir, path) {
                    ProjectChange::Ignore => {}
                    ProjectChange::Session { project, id } => {
                        cache.dirty_sessions.entry(project).or_default().insert(id);
                    }
                    ProjectChange::Project(project) => {
                        cache.dirty_projects.insert(project);
                    }
                }
            }
        }
    }

    /// Force a full re-scan of all project directories on next load.
    pub fn invalidate_session_cache_all(&self) {
        if let Ok(mut cache) = self.session_cache.lock() {
            cache.initialized = false;
            cache.projects.clear();
            cache.dirty_projects.clear();
            cache.dirty_sessions.clear();
        }
    }

    /// Get the mtime of a session's JSONL file (for freshness comparison).
    pub fn session_jsonl_mtime(
        &self,
        project: &str,
        session_id: &str,
    ) -> Option<std::time::SystemTime> {
        if let Some(p) = self.omp_session_file(session_id) {
            return p.metadata().ok().and_then(|m| m.modified().ok());
        }
        let path = self
            .base_dir
            .join("projects")
            .join(project)
            .join(format!("{}.jsonl", session_id));
        path.metadata().ok().and_then(|m| m.modified().ok())
    }

    /// Build a Session from an OMP transcript (`<bucket>/<ts>_<id>.jsonl`).
    fn build_omp_session(path: &Path, session_id: &str, bucket: &str) -> Session {
        use crate::infrastructure::omp;
        let head = omp::read_head(path, 50);
        let meta = omp::parse_meta(head.iter().map(String::as_str));
        let tail = omp::read_tail(path, 16384);
        let status = omp::detect_status(tail.iter().map(String::as_str));
        let last_modified = path
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .map(|mtime| {
                let dt: chrono::DateTime<chrono::Local> = mtime.into();
                dt.format("%Y-%m-%d %H:%M").to_string()
            })
            .unwrap_or_default();
        let subagent_count = omp::subagent_files(path).len();
        let (worktree, worktree_project) = match Self::detect_worktree(&meta.cwd) {
            Some(info) => (Some(info.name), info.parent_project),
            None => (None, None),
        };
        Session {
            id: session_id.to_string(),
            agent: crate::domain::entities::AgentKind::Omp,
            project: bucket.to_string(),
            project_path: meta.cwd.clone(),
            last_modified,
            summary: omp::display_summary(&meta),
            first_prompt: meta.first_prompt.clone(),
            has_subagents: subagent_count > 0,
            subagent_count,
            git_branch: Self::detect_git_branch(&meta.cwd),
            is_running: true,
            status,
            worktree,
            worktree_project,
            ..Session::default()
        }
    }

    /// Sessions of one OMP bucket directory.
    fn scan_omp_bucket(bucket_path: &Path) -> Vec<Session> {
        let Some(bucket) = bucket_path.file_name().and_then(|n| n.to_str()) else {
            return Vec::new();
        };
        let Ok(entries) = std::fs::read_dir(bucket_path) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for e in entries.flatten() {
            let path = e.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if let Some(id) = crate::infrastructure::omp::session_id_from_file_name(name) {
                out.push(Self::build_omp_session(&path, id, bucket));
            }
        }
        out
    }

    fn read_json_file<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
        let content = std::fs::read_to_string(path)?;
        let value = serde_json::from_str(&content)?;
        Ok(value)
    }

    /// Build a Session from metadata + filesystem checks.
    #[allow(clippy::too_many_arguments)]
    fn build_session(
        jsonl_path: &Path,
        session_id: &str,
        project_dir_name: &str,
        project_path_str: &str,
        summary: &str,
        first_prompt: &str,
        git_branch: &str,
        fallback_modified: &str,
        project_dir: &Path,
        _now: std::time::SystemTime,
    ) -> Session {
        // Detect status from JSONL tail content
        let file_meta = jsonl_path.metadata().ok();
        let file_mtime = file_meta.as_ref().and_then(|m| m.modified().ok());

        let status = Self::detect_session_status(jsonl_path);
        let is_running = !matches!(status, crate::domain::entities::SessionStatus::Stashed);

        // Format last_modified from actual file mtime for accuracy
        let last_modified = file_mtime
            .map(|mtime| {
                let dt: chrono::DateTime<chrono::Local> = mtime.into();
                dt.format("%Y-%m-%d %H:%M").to_string()
            })
            .unwrap_or_else(|| fallback_modified.to_string());

        // Check for subagents
        let subagents_dir = project_dir.join(session_id).join("subagents");
        let has_subagents = subagents_dir.is_dir();
        let subagent_count = if has_subagents {
            std::fs::read_dir(&subagents_dir)
                .map(|entries| {
                    entries
                        .filter_map(|e| e.ok())
                        .filter(|e| {
                            e.path()
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(|n| n.ends_with(".jsonl"))
                                .unwrap_or(false)
                        })
                        .count()
                })
                .unwrap_or(0)
        } else {
            0
        };

        // Use summary if available, fall back to first_prompt truncated
        let display_summary = if !summary.is_empty() {
            summary.to_string()
        } else if !first_prompt.is_empty() {
            let clean: String = first_prompt
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            format::truncate(&clean, 60, "...")
        } else {
            String::new()
        };

        // Resolve git branch: use provided value, or detect from project path
        let resolved_branch = if !git_branch.is_empty() {
            git_branch.to_string()
        } else {
            Self::detect_git_branch(project_path_str)
        };

        // Detect if running inside a git worktree
        let wt_info = Self::detect_worktree(project_path_str);
        let (worktree, worktree_project) = match wt_info {
            Some(info) => (Some(info.name), info.parent_project),
            None => (None, None),
        };

        Session {
            id: session_id.to_string(),
            agent: crate::domain::entities::AgentKind::Claude,
            project: project_dir_name.to_string(),
            project_path: project_path_str.to_string(),
            last_modified,
            summary: display_summary,
            first_prompt: first_prompt.to_string(),
            has_subagents,
            subagent_count,
            git_branch: resolved_branch,
            is_running,
            status,
            worktree,
            worktree_project,
            name: None,
            cwd: None,
            source_branch: None,
            preset_name: None,
            workflow_item: None,
            keeper: None,
            started_by: None,
            repo_config: None,
            source: crate::domain::entities::SessionSource::default(),
            wild_pid: None,
        }
    }

    /// Detect the current git branch from a project path by reading .git/HEAD.
    /// Handles both regular repos (.git is a directory) and worktrees (.git is a file).
    pub fn detect_git_branch(project_path: &str) -> String {
        if project_path.is_empty() {
            return String::new();
        }
        let git_path = std::path::Path::new(project_path).join(".git");

        // For worktrees, .git is a file containing "gitdir: /path/to/.git/worktrees/<name>"
        let head_path = if git_path.is_file() {
            std::fs::read_to_string(&git_path).ok().and_then(|content| {
                content
                    .trim()
                    .strip_prefix("gitdir: ")
                    .map(|gitdir| std::path::PathBuf::from(gitdir).join("HEAD"))
            })
        } else {
            Some(git_path.join("HEAD"))
        };

        let head_path = match head_path {
            Some(p) => p,
            None => return String::new(),
        };

        if let Ok(content) = std::fs::read_to_string(&head_path) {
            let content = content.trim();
            // "ref: refs/heads/my-branch" → "my-branch"
            if let Some(branch) = content.strip_prefix("ref: refs/heads/") {
                return branch.to_string();
            }
            // Detached HEAD — return short hash
            if content.len() >= 8 {
                return content[..8].to_string();
            }
        }
        String::new()
    }

    /// Detect if a project path is inside a git worktree.
    ///
    /// Delegates to `adapters::format::detect_worktree` — the shared implementation.
    pub fn detect_worktree(project_path: &str) -> Option<format::WorktreeInfo> {
        format::detect_worktree(project_path)
    }

    /// Extract metadata (cwd, gitBranch, summary) from JSONL file in a single pass.
    /// Reads only the first ~50 lines to stay fast.
    fn extract_session_metadata(path: &Path) -> SessionMetadata {
        use std::io::BufRead;

        let mut meta = SessionMetadata::default();

        let file = match std::fs::File::open(path) {
            Ok(f) => f,
            Err(_) => return meta,
        };

        let reader = std::io::BufReader::new(file);
        for (i, line) in reader.lines().enumerate() {
            if i > 50 {
                break; // metadata is always near the top
            }
            let line = match line {
                Ok(l) => l,
                Err(_) => break,
            };
            if line.trim().is_empty() {
                continue;
            }
            let parsed: serde_json::Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(_) => continue,
            };

            // Extract cwd and gitBranch from any entry that has them
            if meta.cwd.is_empty() {
                if let Some(cwd) = parsed.get("cwd").and_then(|v| v.as_str()) {
                    if !cwd.is_empty() {
                        meta.cwd = cwd.to_string();
                    }
                }
            }
            if meta.git_branch.is_empty() {
                if let Some(branch) = parsed.get("gitBranch").and_then(|v| v.as_str()) {
                    if !branch.is_empty() {
                        meta.git_branch = branch.to_string();
                    }
                }
            }

            // Extract first user message as summary
            if meta.summary.is_empty()
                && parsed.get("type").and_then(|t| t.as_str()) == Some("user")
            {
                if let Some(msg) = parsed.get("message") {
                    if let Some(content) = msg.get("content") {
                        let text = if let Some(s) = content.as_str() {
                            s.to_string()
                        } else if let Some(arr) = content.as_array() {
                            arr.iter()
                                .filter_map(|item| item.get("text").and_then(|t| t.as_str()))
                                .next()
                                .unwrap_or("")
                                .to_string()
                        } else {
                            String::new()
                        };

                        if !text.is_empty() {
                            let clean: String =
                                text.split_whitespace().collect::<Vec<_>>().join(" ");
                            meta.summary = format::truncate(&clean, 60, "...");
                        }
                    }
                }
            }

            // Early exit if we have everything
            if !meta.cwd.is_empty() && !meta.git_branch.is_empty() && !meta.summary.is_empty() {
                break;
            }
        }

        meta
    }
}

/// Metadata extracted from JSONL file header entries.
#[derive(Default)]
struct SessionMetadata {
    cwd: String,
    git_branch: String,
    summary: String,
}

impl DataRepository for FsBackend {
    fn load_teams(&self) -> Result<Vec<Team>> {
        let teams_dir = self.teams_dir();
        if !teams_dir.exists() {
            return Ok(Vec::new());
        }

        let mut teams = Vec::new();
        let entries = std::fs::read_dir(&teams_dir)?;

        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }

            let config_path = path.join("config.json");
            if !config_path.exists() {
                continue;
            }

            match Self::read_json_file::<Team>(&config_path) {
                Ok(mut team) => {
                    if team.name.is_empty() {
                        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                            team.name = name.to_string();
                        }
                    }
                    teams.push(team);
                }
                Err(e) => {
                    tracing::warn!("Failed to parse team config at {:?}: {}", config_path, e);
                    teams.push(Team {
                        name: path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("unknown")
                            .to_string(),
                        description: format!("Parse error: {}", e),
                        ..Default::default()
                    });
                }
            }
        }

        teams.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(teams)
    }

    fn load_tasks(&self, team: &str) -> Result<Vec<Task>> {
        let tasks_dir = self.tasks_dir().join(team);
        if !tasks_dir.exists() {
            return Ok(Vec::new());
        }

        let mut tasks = Vec::new();
        let entries = std::fs::read_dir(&tasks_dir)?;

        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }

            match Self::read_json_file::<Task>(&path) {
                Ok(task) => tasks.push(task),
                Err(e) => tracing::warn!("Failed to parse task at {:?}: {}", path, e),
            }
        }

        tasks.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(tasks)
    }

    fn write_task(&self, team: &str, task: &Task) -> Result<()> {
        let path = self
            .tasks_dir()
            .join(team)
            .join(format!("{}.json", task.id));
        let data = serde_json::to_vec_pretty(task)?;
        write_atomic(&path, &data)?;
        Ok(())
    }

    fn create_team(&self, name: &str, description: &str) -> Result<()> {
        validate_team_name(name)?;
        let team_dir = self.teams_dir().join(name);
        let config_path = team_dir.join("config.json");
        if config_path.exists() {
            return Err(crate::domain::error::DomainError::Parse(format!(
                "Team '{}' already exists",
                name
            )));
        }
        // inboxes/ matches the on-disk layout Claude Code's team feature uses.
        std::fs::create_dir_all(team_dir.join("inboxes"))?;
        let team = Team {
            name: name.to_string(),
            description: description.to_string(),
            ..Default::default()
        };
        let json = serde_json::to_string_pretty(&team)?;
        write_atomic(&config_path, json.as_bytes())?;
        Ok(())
    }

    fn update_team(&self, team: &Team) -> Result<()> {
        validate_team_name(&team.name)?;
        let config_path = self.teams_dir().join(&team.name).join("config.json");
        if !config_path.exists() {
            return Err(crate::domain::error::DomainError::Parse(format!(
                "Team '{}' does not exist",
                team.name
            )));
        }
        let json = serde_json::to_string_pretty(team)?;
        write_atomic(&config_path, json.as_bytes())?;
        Ok(())
    }

    fn delete_team(&self, name: &str) -> Result<()> {
        let team_dir = self.teams_dir().join(name);
        if team_dir.exists() {
            std::fs::remove_dir_all(&team_dir)?;
        }
        let tasks_dir = self.tasks_dir().join(name);
        if tasks_dir.exists() {
            std::fs::remove_dir_all(&tasks_dir)?;
        }
        Ok(())
    }

    fn rename_team(&self, old: &str, new_name: &str) -> Result<()> {
        validate_team_name(new_name)?;
        if old == new_name {
            return Ok(());
        }
        let old_dir = self.teams_dir().join(old);
        let new_dir = self.teams_dir().join(new_name);
        if !old_dir.join("config.json").exists() {
            return Err(crate::domain::error::DomainError::Parse(format!(
                "Team '{}' does not exist",
                old
            )));
        }
        if new_dir.exists() {
            return Err(crate::domain::error::DomainError::Parse(format!(
                "Team '{}' already exists",
                new_name
            )));
        }
        std::fs::rename(&old_dir, &new_dir)?;
        // Keep the config's `name` field in sync with the new directory so a
        // later load doesn't read the stale name out of the JSON.
        let config_path = new_dir.join("config.json");
        if let Ok(mut team) = Self::read_json_file::<Team>(&config_path) {
            team.name = new_name.to_string();
            let json = serde_json::to_string_pretty(&team)?;
            write_atomic(&config_path, json.as_bytes())?;
        }
        // Move the team's tasks dir alongside it (task ids are unaffected).
        let old_tasks = self.tasks_dir().join(old);
        if old_tasks.exists() {
            let new_tasks = self.tasks_dir().join(new_name);
            if !new_tasks.exists() {
                std::fs::rename(&old_tasks, &new_tasks)?;
            }
        }
        Ok(())
    }

    fn delete_task(&self, team: &str, task_id: &str) -> Result<()> {
        let path = self
            .tasks_dir()
            .join(team)
            .join(format!("{}.json", task_id));
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        Ok(())
    }

    fn load_inbox(&self, team: &str, agent: &str) -> Result<Vec<InboxMessage>> {
        // Path-safety guard: agent/team are user-facing names — never let them
        // traverse out of the inboxes dir.
        let unsafe_seg = |s: &str| s.contains('/') || s.contains('\\') || s.contains("..");
        if unsafe_seg(team) || unsafe_seg(agent) {
            return Ok(Vec::new());
        }
        let path = self
            .teams_dir()
            .join(team)
            .join("inboxes")
            .join(format!("{}.json", agent));
        if !path.exists() {
            return Ok(Vec::new());
        }
        Self::read_json_file::<Vec<InboxMessage>>(&path)
    }

    fn teams_dir(&self) -> PathBuf {
        self.base_dir.join("teams")
    }

    fn tasks_dir(&self) -> PathBuf {
        self.base_dir.join("tasks")
    }

    fn load_scratch_notes(&self) -> Result<Vec<ScratchNote>> {
        let dir = self.scratch_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        // Depth-first pre-order tree flattening (folders first, alphabetical).
        // Ordering is presentation-stable here rather than recency-based so the
        // indented tree both frontends draw stays put as files are edited.
        let mut notes = Vec::new();
        collect_scratch_tree(&dir, &dir, &mut notes);
        Ok(notes)
    }

    fn create_scratch_note(&self, parent: &str, title: &str) -> Result<ScratchNote> {
        let root = self.scratch_dir();
        let parent_parts = sanitize_rel_path(parent)?;
        let filename = sanitize_note_filename(title)?;
        let mut path = root.clone();
        path.extend(&parent_parts);
        path.push(&filename);
        if path.exists() {
            return Err(scratch_err(format!(
                "Scratch '{}' already exists",
                filename
            )));
        }
        // write_atomic creates parent dirs; start the note empty.
        write_atomic(&path, b"")?;
        node_from_entry(&root, &path)
            .ok_or_else(|| scratch_err("Created scratch could not be read"))
    }

    fn create_scratch_dir(&self, parent: &str, name: &str) -> Result<ScratchNote> {
        let root = self.scratch_dir();
        let parent_parts = sanitize_rel_path(parent)?;
        let dirname = sanitize_component(name)?;
        let mut path = root.clone();
        path.extend(&parent_parts);
        path.push(&dirname);
        if path.exists() {
            return Err(scratch_err(format!("'{}' already exists", dirname)));
        }
        std::fs::create_dir_all(&path)?;
        node_from_entry(&root, &path).ok_or_else(|| scratch_err("Created folder could not be read"))
    }

    fn rename_scratch(&self, id: &str, new_name: &str) -> Result<ScratchNote> {
        let root = self.scratch_dir();
        let parts = sanitize_rel_path(id)?;
        if parts.is_empty() {
            return Err(scratch_err("Cannot rename the scratch root"));
        }
        let mut src = root.clone();
        src.extend(&parts);
        if !src.exists() {
            return Err(scratch_err(format!("'{}' not found", id)));
        }
        // A folder keeps its bare name; a file goes through the title rules
        // (which append `.md` when no known text extension is given).
        let new_file = if src.is_dir() {
            sanitize_component(new_name)?
        } else {
            sanitize_note_filename(new_name)?
        };
        let dst = src
            .parent()
            .map(|p| p.join(&new_file))
            .ok_or_else(|| scratch_err("Invalid path"))?;
        if dst == src {
            return node_from_entry(&root, &src)
                .ok_or_else(|| scratch_err("Renamed entry could not be read"));
        }
        if dst.exists() {
            return Err(scratch_err(format!("'{}' already exists", new_file)));
        }
        std::fs::rename(&src, &dst)?;
        node_from_entry(&root, &dst).ok_or_else(|| scratch_err("Renamed entry could not be read"))
    }

    fn move_scratch(&self, id: &str, new_parent: &str) -> Result<ScratchNote> {
        let root = self.scratch_dir();
        let src_parts = sanitize_rel_path(id)?;
        if src_parts.is_empty() {
            return Err(scratch_err("Cannot move the scratch root"));
        }
        let dst_parent_parts = sanitize_rel_path(new_parent)?;
        // Cycle guard: a folder may not move into itself or its own descendant.
        let src_id = src_parts.join("/");
        let dst_parent_id = dst_parent_parts.join("/");
        if dst_parent_id == src_id || dst_parent_id.starts_with(&format!("{}/", src_id)) {
            return Err(scratch_err("Cannot move a folder into itself"));
        }
        let mut src = root.clone();
        src.extend(&src_parts);
        if !src.exists() {
            return Err(scratch_err(format!("'{}' not found", id)));
        }
        let name = src
            .file_name()
            .ok_or_else(|| scratch_err("Invalid path"))?
            .to_owned();
        let mut dst = root.clone();
        dst.extend(&dst_parent_parts);
        if !dst.exists() || !dst.is_dir() {
            return Err(scratch_err("Target folder not found"));
        }
        dst.push(&name);
        if dst == src {
            return node_from_entry(&root, &src)
                .ok_or_else(|| scratch_err("Moved entry could not be read"));
        }
        if dst.exists() {
            return Err(scratch_err(format!(
                "'{}' already exists in the target folder",
                name.to_string_lossy()
            )));
        }
        std::fs::rename(&src, &dst)?;
        node_from_entry(&root, &dst).ok_or_else(|| scratch_err("Moved entry could not be read"))
    }

    fn delete_scratch_note(&self, id: &str) -> Result<()> {
        let root = self.scratch_dir();
        let parts = sanitize_rel_path(id)?;
        if parts.is_empty() {
            return Err(scratch_err("Cannot delete the scratch root"));
        }
        let mut path = root.clone();
        path.extend(&parts);
        if path.is_dir() {
            std::fs::remove_dir_all(&path)?;
        } else if path.exists() {
            std::fs::remove_file(&path)?;
        }
        Ok(())
    }

    fn load_sessions(&self) -> Result<Vec<Session>> {
        let projects_dir = self.base_dir.join("projects");
        let omp_root = self.omp_sessions_dir().filter(|d| d.is_dir());
        // Read afresh every cycle: one indexed query, and the store is
        // written by Hermes's gateway, which the watcher does not follow.
        let hermes: Vec<Session> = match self.hermes_home.as_deref() {
            Some(home) => crate::infrastructure::hermes::load_conversations(home)
                .iter()
                .map(|c| Self::build_hermes_session(home, c))
                .collect(),
            None => Vec::new(),
        };
        if !projects_dir.exists() && omp_root.is_none() {
            return Ok(hermes);
        }

        // Determine which projects need re-scanning vs can use cached data
        let (needs_full_scan, dirty_projects, dirty_sessions, cached_projects) = {
            let mut cache = self.session_cache.lock().unwrap_or_else(|e| e.into_inner());
            if !cache.initialized {
                (true, HashSet::new(), HashMap::new(), HashMap::new())
            } else {
                (
                    false,
                    cache.dirty_projects.clone(),
                    std::mem::take(&mut cache.dirty_sessions),
                    cache.projects.clone(),
                )
            }
        };

        let mut sessions = Vec::new();
        let mut global_seen_ids = std::collections::HashSet::new();
        let now = std::time::SystemTime::now();
        let mut new_cache_entries: HashMap<PathBuf, Arc<Vec<Session>>> = HashMap::new();

        let project_entries: Vec<PathBuf> = if projects_dir.exists() {
            std::fs::read_dir(&projects_dir)?
                .map(|e| e.map(|e| e.path()))
                .collect::<std::io::Result<_>>()?
        } else {
            Vec::new()
        };
        for project_path in project_entries {
            if !project_path.is_dir() {
                continue;
            }

            // Check if we can use cached data for this project
            let project_dirty = needs_full_scan || dirty_projects.contains(&project_path);
            let rebuild = dirty_sessions.get(&project_path);
            if !project_dirty && rebuild.is_none() {
                if let Some(cached) = cached_projects.get(&project_path) {
                    for s in cached.iter() {
                        if global_seen_ids.insert(s.id.clone()) {
                            sessions.push(s.clone());
                        }
                    }
                    new_cache_entries.insert(project_path, Arc::clone(cached));
                    continue;
                }
            }

            // Cache miss or dirty — scan this project. When only some of its
            // sessions changed, every other row is taken from the cache as is.
            let reuse: HashMap<&str, &Session> = match (project_dirty, rebuild) {
                (false, Some(ids)) => cached_projects
                    .get(&project_path)
                    .map(|c| {
                        c.iter()
                            .filter(|s| !ids.contains(&s.id))
                            .map(|s| (s.id.as_str(), s))
                            .collect()
                    })
                    .unwrap_or_default(),
                _ => HashMap::new(),
            };
            let mut project_sessions = Vec::new();

            let project_dir_name = match project_path.file_name().and_then(|n| n.to_str()) {
                Some(n) => n.to_string(),
                None => continue,
            };

            let decoded_project_path = format!(
                "/{}",
                project_dir_name.trim_start_matches('-').replace('-', "/")
            );

            // Track which session IDs we've already found from the index
            let mut indexed_ids = std::collections::HashSet::new();

            // Try sessions-index.json first (has pre-computed summaries)
            let index_path = project_path.join("sessions-index.json");
            if index_path.exists() {
                if let Ok(index_content) = std::fs::read_to_string(&index_path) {
                    if let Ok(index) = serde_json::from_str::<serde_json::Value>(&index_content) {
                        if let Some(entries) = index.get("entries").and_then(|e| e.as_array()) {
                            for entry in entries {
                                let session_id = entry
                                    .get("sessionId")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                if session_id.is_empty() {
                                    continue;
                                }

                                // Skip if we've already seen this session from another project
                                if !global_seen_ids.insert(session_id.clone()) {
                                    continue;
                                }

                                indexed_ids.insert(session_id.clone());

                                if let Some(kept) = reuse.get(session_id.as_str()) {
                                    project_sessions.push((*kept).clone());
                                    continue;
                                }

                                let summary = entry
                                    .get("summary")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let first_prompt = entry
                                    .get("firstPrompt")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let index_project_path = entry
                                    .get("projectPath")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let jsonl_path = project_path.join(format!("{}.jsonl", session_id));
                                let index_git_branch = entry
                                    .get("gitBranch")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let modified = entry
                                    .get("modified")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string();

                                // Read JSONL metadata for accurate cwd/gitBranch
                                let jsonl_meta = Self::extract_session_metadata(&jsonl_path);

                                // Priority: JSONL cwd > index projectPath > lossy decode
                                let resolved_path = if !jsonl_meta.cwd.is_empty() {
                                    jsonl_meta.cwd
                                } else if !index_project_path.is_empty() {
                                    index_project_path
                                } else {
                                    decoded_project_path.clone()
                                };

                                // Priority: JSONL gitBranch > index gitBranch
                                let resolved_branch = if !jsonl_meta.git_branch.is_empty() {
                                    jsonl_meta.git_branch
                                } else {
                                    index_git_branch
                                };

                                let session = Self::build_session(
                                    &jsonl_path,
                                    &session_id,
                                    &project_dir_name,
                                    &resolved_path,
                                    &summary,
                                    &first_prompt,
                                    &resolved_branch,
                                    &modified,
                                    &project_path,
                                    now,
                                );
                                project_sessions.push(session);
                            }
                        }
                    }
                }
            }

            // Scan for .jsonl files not covered by the index
            if let Ok(dir_entries) = std::fs::read_dir(&project_path) {
                for entry in dir_entries {
                    let entry = match entry {
                        Ok(e) => e,
                        Err(_) => continue,
                    };
                    let path = entry.path();
                    let fname = match path.file_name().and_then(|n| n.to_str()) {
                        Some(n) if n.ends_with(".jsonl") => n.to_string(),
                        _ => continue,
                    };

                    let session_id = fname.trim_end_matches(".jsonl").to_string();
                    if indexed_ids.contains(&session_id) {
                        continue;
                    }
                    // Skip if we've already seen this session from another project
                    if !global_seen_ids.insert(session_id.clone()) {
                        continue;
                    }
                    if let Some(kept) = reuse.get(session_id.as_str()) {
                        project_sessions.push((*kept).clone());
                        continue;
                    }

                    // Extract metadata from JSONL (cwd, gitBranch, summary)
                    let meta = Self::extract_session_metadata(&path);
                    let resolved_path = if !meta.cwd.is_empty() {
                        meta.cwd
                    } else {
                        decoded_project_path.clone()
                    };

                    let session = Self::build_session(
                        &path,
                        &session_id,
                        &project_dir_name,
                        &resolved_path,
                        &meta.summary,
                        "",
                        &meta.git_branch,
                        "",
                        &project_path,
                        now,
                    );
                    project_sessions.push(session);
                }
            }

            // Move project sessions to the main list and cache them.
            // Pushed unconditionally: both discovery loops above already
            // deduped through `global_seen_ids`, so re-checking the set here
            // reports every scanned session as a duplicate and silently drops
            // the whole project from this cycle's list.
            let project_sessions = Arc::new(project_sessions);
            sessions.extend(project_sessions.iter().cloned());
            new_cache_entries.insert(project_path, project_sessions);
        }

        // OMP buckets, through the same cache.
        if let Some(root) = omp_root.as_deref() {
            for bucket in std::fs::read_dir(root)?.flatten() {
                let bucket_path = bucket.path();
                if !bucket_path.is_dir() {
                    continue;
                }
                let bucket_sessions = match cached_projects.get(&bucket_path) {
                    Some(c) if !needs_full_scan && !dirty_projects.contains(&bucket_path) => {
                        Arc::clone(c)
                    }
                    _ => Arc::new(Self::scan_omp_bucket(&bucket_path)),
                };
                for s in bucket_sessions.iter() {
                    if global_seen_ids.insert(s.id.clone()) {
                        sessions.push(s.clone());
                    }
                }
                new_cache_entries.insert(bucket_path, bucket_sessions);
            }
        }

        // Update the session cache
        {
            let mut cache = self.session_cache.lock().unwrap_or_else(|e| e.into_inner());
            cache.projects = new_cache_entries;
            cache.dirty_projects.clear();
            cache.initialized = true;
        }

        for s in hermes {
            if global_seen_ids.insert(s.id.clone()) {
                sessions.push(s);
            }
        }

        // No sorting here — session_refresh::build_session_list() sorts after
        // all status overlays are applied.
        Ok(sessions)
    }

    fn load_subagents(&self, project: &str, session_id: &str) -> Result<Vec<Subagent>> {
        if let Some(file) = self.omp_session_file(session_id) {
            return Ok(Self::load_omp_subagents(&file, project, session_id));
        }
        let subagents_dir = self
            .base_dir
            .join("projects")
            .join(project)
            .join(session_id)
            .join("subagents");

        if !subagents_dir.exists() {
            return Ok(Vec::new());
        }

        let mut subagents = Vec::new();
        let entries = std::fs::read_dir(&subagents_dir)?;

        for entry in entries {
            let entry = entry?;
            let path = entry.path();

            // Only process .jsonl files (skip .meta.json)
            let fname = match path.file_name().and_then(|n| n.to_str()) {
                Some(n) if n.ends_with(".jsonl") => n.to_string(),
                _ => continue,
            };

            let agent_id = fname.trim_end_matches(".jsonl").to_string();

            // Read agent type from .meta.json if it exists
            let meta_path = subagents_dir.join(format!("{}.meta.json", agent_id));
            let agent_type = if meta_path.exists() {
                std::fs::read_to_string(&meta_path)
                    .ok()
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                    .and_then(|v| {
                        v.get("agentType")
                            .and_then(|t| t.as_str())
                            .map(String::from)
                    })
                    .unwrap_or_default()
            } else {
                String::new()
            };

            let file_meta = path.metadata().ok();
            let file_mtime = file_meta.as_ref().and_then(|m| m.modified().ok());

            let last_modified = file_mtime
                .map(|mtime| {
                    let dt: chrono::DateTime<chrono::Local> = mtime.into();
                    dt.format("%Y-%m-%d %H:%M").to_string()
                })
                .unwrap_or_else(|| "unknown".to_string());

            let mut status = Self::detect_session_status(&path);
            // Subagents don't wait for user input — a Waiting or Stashed
            // subagent has finished its work.
            if matches!(
                status,
                crate::domain::entities::SessionStatus::Waiting
                    | crate::domain::entities::SessionStatus::Stashed
            ) {
                status = crate::domain::entities::SessionStatus::Done;
            }
            let is_running = !matches!(
                status,
                crate::domain::entities::SessionStatus::Done
                    | crate::domain::entities::SessionStatus::Stashed
            );

            // Decode project name to path
            let decoded_path = format!("/{}", project.trim_start_matches('-').replace('-', "/"));

            // Extract metadata from JSONL in a single pass (summary + cwd)
            let sub_meta = Self::extract_session_metadata(&path);
            let summary = sub_meta.summary;
            let sub_cwd = if !sub_meta.cwd.is_empty() {
                sub_meta.cwd
            } else {
                decoded_path.clone()
            };
            let wt_info = Self::detect_worktree(&sub_cwd);
            let (worktree, worktree_project) = match wt_info {
                Some(info) => (Some(info.name), info.parent_project),
                None => (None, None),
            };

            subagents.push(Subagent {
                id: agent_id,
                agent_type,
                parent_session_id: session_id.to_string(),
                project: project.to_string(),
                last_modified,
                summary,
                file_path: sub_cwd,
                is_running,
                status,
                worktree,
                worktree_project,
            });
        }

        subagents.sort_by(|a, b| b.last_modified.cmp(&a.last_modified).then(a.id.cmp(&b.id)));
        Ok(subagents)
    }

    fn load_conversation(
        &self,
        project: &str,
        session_id: &str,
    ) -> Result<Vec<crate::domain::entities::ConversationMessage>> {
        if let Some(file) = self.omp_session_file(session_id) {
            return Ok(Self::parse_omp_conversation(&file));
        }
        let path = self
            .base_dir
            .join("projects")
            .join(project)
            .join(format!("{}.jsonl", session_id));
        if !path.exists() {
            if let (Some(home), Some(c)) = (
                self.hermes_home.as_deref(),
                self.hermes_conversation(session_id),
            ) {
                return Ok(crate::infrastructure::hermes::load_messages(home, &c.chain)
                    .into_iter()
                    .map(
                        |(role, text, _)| crate::domain::entities::ConversationMessage {
                            role,
                            text,
                        },
                    )
                    .collect());
            }
        }
        Self::parse_conversation(&path)
    }

    fn load_subagent_conversation(
        &self,
        project: &str,
        session_id: &str,
        agent_id: &str,
    ) -> Result<Vec<crate::domain::entities::ConversationMessage>> {
        if let Some(file) = self.omp_session_file(session_id) {
            let sub = file.with_extension("").join(format!("{agent_id}.jsonl"));
            return Ok(Self::parse_omp_conversation(&sub));
        }
        let path = self
            .base_dir
            .join("projects")
            .join(project)
            .join(session_id)
            .join("subagents")
            .join(format!("{}.jsonl", agent_id));
        Self::parse_conversation(&path)
    }
}

impl FsBackend {
    fn parse_omp_conversation(path: &Path) -> Vec<crate::domain::entities::ConversationMessage> {
        let content = std::fs::read_to_string(path).unwrap_or_default();
        crate::infrastructure::omp::parse_conversation(content.lines())
    }

    /// OMP subagents: task-tool children written beside the parent transcript.
    fn load_omp_subagents(session_file: &Path, project: &str, session_id: &str) -> Vec<Subagent> {
        use crate::domain::entities::SessionStatus;
        use crate::infrastructure::omp;
        let mut out: Vec<Subagent> = omp::subagent_files(session_file)
            .into_iter()
            .map(|(agent_id, path)| {
                let head = omp::read_head(&path, 50);
                let meta = omp::parse_meta(head.iter().map(String::as_str));
                let tail = omp::read_tail(&path, 16384);
                let status = match omp::detect_status(tail.iter().map(String::as_str)) {
                    // Subagents don't wait for input: a settled one is done.
                    SessionStatus::Waiting | SessionStatus::Stashed => SessionStatus::Done,
                    s => s,
                };
                let last_modified = path
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .map(|mtime| {
                        let dt: chrono::DateTime<chrono::Local> = mtime.into();
                        dt.format("%Y-%m-%d %H:%M").to_string()
                    })
                    .unwrap_or_default();
                let (worktree, worktree_project) = match Self::detect_worktree(&meta.cwd) {
                    Some(info) => (Some(info.name), info.parent_project),
                    None => (None, None),
                };
                Subagent {
                    id: agent_id,
                    agent_type: String::new(),
                    parent_session_id: session_id.to_string(),
                    project: project.to_string(),
                    last_modified,
                    summary: omp::display_summary(&meta),
                    file_path: meta.cwd,
                    is_running: !matches!(status, SessionStatus::Done),
                    status,
                    worktree,
                    worktree_project,
                }
            })
            .collect();
        out.sort_by(|a, b| b.last_modified.cmp(&a.last_modified).then(a.id.cmp(&b.id)));
        out
    }

    /// Detect session status by reading the tail of the JSONL file.
    ///
    /// This is the **baseline** — hooks and daemon overlay on top.
    ///
    /// Key principle: **Idle means the session process is not running.**
    /// A session at the REPL prompt is Waiting, not Idle.
    /// We only mark Idle when we're confident the process has exited.
    ///
    /// - **Waiting**: turn completed, session is likely at the REPL prompt
    /// - **Thinking**: Claude is mid-generation or processing
    /// - **Running**: active tool output or very recent activity
    ///
    /// This heuristic never returns Idle — only hooks (SessionEnd) or manual
    /// drop should set a session to idle.
    fn detect_session_status(jsonl_path: &Path) -> crate::domain::entities::SessionStatus {
        use crate::domain::entities::SessionStatus;
        use std::io::{Read, Seek, SeekFrom};

        let mut file = match std::fs::File::open(jsonl_path) {
            Ok(f) => f,
            Err(_) => return SessionStatus::Stashed,
        };

        let file_len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let seek_pos = file_len.saturating_sub(16384);
        let _ = file.seek(SeekFrom::Start(seek_pos));

        let mut tail = String::new();
        if file.read_to_string(&mut tail).is_err() {
            return SessionStatus::Stashed;
        }

        // Track the last meaningful entry's type and metadata
        let mut last_type = "";
        let mut last_subtype = "";
        let mut last_assistant_stop_reason = "";
        let mut has_end_turn_in_current_turn = false;

        for line in tail.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let parsed: serde_json::Value = match serde_json::from_str(line) {
                Ok(v) => v,
                Err(_) => continue,
            };

            let msg_type = parsed.get("type").and_then(|t| t.as_str()).unwrap_or("");
            if msg_type.is_empty() {
                continue;
            }

            last_type = match msg_type {
                "last-prompt" => "last-prompt",
                "assistant" => "assistant",
                "user" => "user",
                "system" => "system",
                "progress" => "progress",
                "result" => "result",
                "queue-operation" => "queue-operation",
                "file-history-snapshot" => "file-history-snapshot",
                _ => "other",
            };

            last_subtype = match parsed.get("subtype").and_then(|s| s.as_str()) {
                Some("stop_hook_summary") => "stop_hook_summary",
                Some("turn_duration") => "turn_duration",
                Some("api_error") => "api_error",
                Some("success") => "success",
                _ => "",
            };

            if msg_type == "assistant" {
                let sr = parsed
                    .get("message")
                    .and_then(|m| m.get("stop_reason"))
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                last_assistant_stop_reason = match sr {
                    "end_turn" => {
                        has_end_turn_in_current_turn = true;
                        "end_turn"
                    }
                    "tool_use" => "tool_use",
                    _ => "",
                };
            } else if msg_type == "user" {
                // User message means new turn — Claude is processing
                has_end_turn_in_current_turn = false;
                last_assistant_stop_reason = "";
            }
        }

        // JSONL heuristics provide a baseline status from the conversation log.
        // Hook statuses (from Claude Code lifecycle events) overlay these and are
        // more authoritative. Only hooks (SessionEnd) or manual drop set idle —
        // the JSONL heuristic never returns idle so stale sessions show their
        // logical state rather than falsely appearing idle.

        // 1. last-prompt → session is at the REPL prompt (waiting for user input)
        if last_type == "last-prompt" {
            return SessionStatus::Waiting;
        }

        // 2. result with subtype=success → turn completed, at REPL prompt
        if last_type == "result" && last_subtype == "success" {
            return SessionStatus::Waiting;
        }

        // 3. Turn completed (end_turn seen) + system bookkeeping after.
        if has_end_turn_in_current_turn
            && (last_type == "system" || last_type == "file-history-snapshot")
        {
            return SessionStatus::Waiting;
        }

        // 4. assistant with end_turn → turn finished, session is at REPL prompt
        if last_type == "assistant" && last_assistant_stop_reason == "end_turn" {
            return SessionStatus::Waiting;
        }

        // 5. assistant with tool_use → Claude invoked a tool, processing
        if last_type == "assistant" && last_assistant_stop_reason == "tool_use" {
            return SessionStatus::Thinking;
        }

        // 6. progress entries = tool is actively producing output
        if last_type == "progress" {
            return SessionStatus::Running;
        }

        // 7. user entry as last = Claude is processing the user's message
        if last_type == "user" {
            return SessionStatus::Thinking;
        }

        // 8. assistant mid-generation (no stop_reason yet) = actively thinking
        if last_type == "assistant" && last_assistant_stop_reason.is_empty() {
            return SessionStatus::Thinking;
        }

        // 9. No clear signal → default to waiting (hooks will set idle if session ended)
        SessionStatus::Waiting
    }

    /// Parse conversation messages from a .jsonl file.
    fn parse_conversation(
        path: &Path,
    ) -> Result<Vec<crate::domain::entities::ConversationMessage>> {
        use std::io::BufRead;

        if !path.exists() {
            return Ok(Vec::new());
        }

        let file = std::fs::File::open(path)?;
        let reader = std::io::BufReader::new(file);
        let mut messages = Vec::new();

        for line in reader.lines() {
            let line = match line {
                Ok(l) => l,
                Err(_) => continue,
            };
            if line.trim().is_empty() {
                continue;
            }
            let parsed: serde_json::Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(_) => continue,
            };

            let msg_type = match parsed.get("type").and_then(|t| t.as_str()) {
                Some(t) if t == "user" || t == "assistant" => t.to_string(),
                _ => continue,
            };

            if let Some(msg) = parsed.get("message") {
                if let Some(content) = msg.get("content") {
                    let text = if let Some(s) = content.as_str() {
                        s.to_string()
                    } else if let Some(arr) = content.as_array() {
                        arr.iter()
                            .filter_map(|item| item.get("text").and_then(|t| t.as_str()))
                            .collect::<Vec<_>>()
                            .join("\n")
                    } else {
                        continue;
                    };

                    if !text.is_empty() {
                        messages.push(crate::domain::entities::ConversationMessage {
                            role: msg_type,
                            text,
                        });
                    }
                }
            }
        }

        Ok(messages)
    }
}

impl crate::domain::ports::WorkflowRepository for FsBackend {
    fn load_workflow_items(&self) -> Result<Vec<crate::domain::workflow::WorkflowItem>> {
        super::workflows::load_items(&self.workflows_dir())
    }

    fn create_workflow_item(
        &self,
        req: &crate::domain::workflow::NewWorkflowItem,
    ) -> Result<crate::domain::workflow::WorkflowItem> {
        super::workflows::create_item(&self.workflows_dir(), req)
    }

    fn load_workflow_meta(
        &self,
        project: &str,
        slug: &str,
    ) -> Result<crate::domain::workflow::WorkflowMeta> {
        super::workflows::read_meta(&self.workflows_dir(), project, slug)
    }

    fn write_workflow_meta(
        &self,
        project: &str,
        slug: &str,
        meta: &crate::domain::workflow::WorkflowMeta,
    ) -> Result<()> {
        super::workflows::write_meta(&self.workflows_dir(), project, slug, meta)
    }

    fn read_workflow_doc(&self, project: &str, slug: &str, doc: &str) -> Result<String> {
        super::workflows::read_doc(&self.workflows_dir(), project, slug, doc)
    }

    fn record_workflow_plan_version(
        &self,
        project: &str,
        slug: &str,
    ) -> Result<Option<crate::domain::workflow::PlanRevision>> {
        super::workflows::record_plan_version(&self.workflows_dir(), project, slug)
    }

    fn list_workflow_plan_versions(
        &self,
        project: &str,
        slug: &str,
    ) -> Result<Vec<crate::domain::workflow::PlanRevision>> {
        super::workflows::list_plan_versions(&self.workflows_dir(), project, slug)
    }

    fn read_workflow_plan_version(
        &self,
        project: &str,
        slug: &str,
        n: u32,
    ) -> Result<Option<String>> {
        super::workflows::read_plan_version(&self.workflows_dir(), project, slug, n)
    }

    fn append_workflow_review_iteration(
        &self,
        project: &str,
        slug: &str,
        iteration: u32,
        note: &str,
        open_annotations: &[crate::domain::workflow::Annotation],
    ) -> Result<()> {
        super::workflows::append_review_iteration(
            &self.workflows_dir(),
            project,
            slug,
            iteration,
            note,
            open_annotations,
        )
    }

    fn load_workflow_annotations(
        &self,
        project: &str,
        slug: &str,
    ) -> Result<crate::domain::workflow::AnnotationsFile> {
        super::workflows::read_annotations(&self.workflows_dir(), project, slug)
    }

    fn write_workflow_annotations(
        &self,
        project: &str,
        slug: &str,
        file: &crate::domain::workflow::AnnotationsFile,
    ) -> Result<()> {
        super::workflows::write_annotations(&self.workflows_dir(), project, slug, file)
    }

    fn load_workflow_explainers(
        &self,
        project: &str,
        slug: &str,
    ) -> Result<crate::domain::workflow::ExplainersFile> {
        super::workflows::read_explainers(&self.workflows_dir(), project, slug)
    }

    fn write_workflow_explainers(
        &self,
        project: &str,
        slug: &str,
        file: &crate::domain::workflow::ExplainersFile,
    ) -> Result<()> {
        super::workflows::write_explainers(&self.workflows_dir(), project, slug, file)
    }

    fn load_workflow_run(
        &self,
        project: &str,
        slug: &str,
    ) -> Result<crate::domain::workflow::RunFile> {
        super::workflows::read_run(&self.workflows_dir(), project, slug)
    }

    fn write_workflow_run(
        &self,
        project: &str,
        slug: &str,
        file: &crate::domain::workflow::RunFile,
    ) -> Result<()> {
        super::workflows::write_run(&self.workflows_dir(), project, slug, file)
    }

    fn load_workflow_decisions(
        &self,
        project: &str,
        slug: &str,
    ) -> Result<crate::domain::workflow::DecisionsFile> {
        super::workflows::read_decisions(&self.workflows_dir(), project, slug)
    }

    fn update_workflow_decisions(
        &self,
        project: &str,
        slug: &str,
        edit: &mut dyn FnMut(&mut crate::domain::workflow::DecisionsFile) -> bool,
    ) -> Result<crate::domain::workflow::DecisionsFile> {
        super::workflows::update_decisions(&self.workflows_dir(), project, slug, edit)
    }

    fn snapshot_workflow_iteration(&self, project: &str, slug: &str, diff: &str) -> Result<u32> {
        super::workflows::snapshot_iteration(&self.workflows_dir(), project, slug, diff)
    }

    fn list_workflow_history(&self, project: &str, slug: &str) -> Result<Vec<u32>> {
        super::workflows::history_iterations(&self.workflows_dir(), project, slug)
    }

    fn read_workflow_history_diff(
        &self,
        project: &str,
        slug: &str,
        iteration: u32,
    ) -> Result<String> {
        super::workflows::read_history_diff(&self.workflows_dir(), project, slug, iteration)
    }

    fn read_workflow_history_plan(
        &self,
        project: &str,
        slug: &str,
        iteration: u32,
    ) -> Result<Option<String>> {
        super::workflows::read_history_plan(&self.workflows_dir(), project, slug, iteration)
    }

    fn delete_workflow_item(&self, project: &str, slug: &str) -> Result<()> {
        super::workflows::delete_item(&self.workflows_dir(), project, slug)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn setup_test_dir() -> (TempDir, FsBackend) {
        let dir = TempDir::new().unwrap();
        let backend = FsBackend::new(dir.path().to_path_buf());
        (dir, backend)
    }

    #[test]
    fn test_load_teams_empty_dir() {
        let (_dir, backend) = setup_test_dir();
        let teams = backend.load_teams().unwrap();
        assert!(teams.is_empty());
    }

    #[test]
    fn test_rename_team_moves_config_and_tasks() {
        let (_dir, backend) = setup_test_dir();
        backend.create_team("squad", "the squad").unwrap();
        // A task under the old name.
        backend
            .write_task(
                "squad",
                &Task {
                    id: "t1".to_string(),
                    subject: "x".to_string(),
                    ..Default::default()
                },
            )
            .unwrap();

        backend.rename_team("squad", "alpha").unwrap();

        // Old dirs gone, new dirs present with synced name.
        assert!(!backend.teams_dir().join("squad").exists());
        assert!(backend.teams_dir().join("alpha/config.json").exists());
        assert!(backend.tasks_dir().join("alpha/t1.json").exists());
        let teams = backend.load_teams().unwrap();
        assert_eq!(teams.len(), 1);
        assert_eq!(teams[0].name, "alpha");
        assert_eq!(teams[0].description, "the squad");

        // Collision + invalid-name rejected.
        backend.create_team("beta", "").unwrap();
        assert!(backend.rename_team("alpha", "beta").is_err());
        assert!(backend.rename_team("alpha", "../evil").is_err());
    }

    #[test]
    fn test_delete_task() {
        let (_dir, backend) = setup_test_dir();
        backend.create_team("squad", "").unwrap();
        backend
            .write_task(
                "squad",
                &Task {
                    id: "t1".to_string(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(backend.load_tasks("squad").unwrap().len(), 1);
        backend.delete_task("squad", "t1").unwrap();
        assert_eq!(backend.load_tasks("squad").unwrap().len(), 0);
        // Deleting a missing task is a no-op, not an error.
        assert!(backend.delete_task("squad", "nope").is_ok());
    }

    #[test]
    fn test_load_inbox() {
        let (_dir, backend) = setup_test_dir();
        backend.create_team("squad", "").unwrap();
        // Absent inbox → empty.
        assert!(backend.load_inbox("squad", "alice").unwrap().is_empty());
        // Write a message file and read it back.
        let inbox_path = backend.teams_dir().join("squad/inboxes/alice.json");
        std::fs::write(&inbox_path, r#"[{"from":"bob","text":"hi","read":false}]"#).unwrap();
        let msgs = backend.load_inbox("squad", "alice").unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].from, "bob");
        assert_eq!(msgs[0].text, "hi");
        // Path traversal in the agent name is refused (returns empty).
        assert!(backend.load_inbox("squad", "../secret").unwrap().is_empty());
    }

    #[test]
    fn test_sanitize_note_filename() {
        // Plain title gets .md appended.
        assert_eq!(sanitize_note_filename("ideas").unwrap(), "ideas.md");
        // Existing text extension is preserved.
        assert_eq!(sanitize_note_filename("todo.txt").unwrap(), "todo.txt");
        assert_eq!(sanitize_note_filename("notes.md").unwrap(), "notes.md");
        // Unknown extension still gets .md (so "v1.2" → "v1.2.md").
        assert_eq!(sanitize_note_filename("v1.2").unwrap(), "v1.2.md");
        // Whitespace trimmed.
        assert_eq!(sanitize_note_filename("  spaced  ").unwrap(), "spaced.md");
        // Path traversal / separators rejected.
        assert!(sanitize_note_filename("../escape").is_err());
        assert!(sanitize_note_filename("a/b").is_err());
        assert!(sanitize_note_filename("   ").is_err());
    }

    #[test]
    fn test_sanitize_rel_path() {
        assert!(sanitize_rel_path("").unwrap().is_empty());
        assert!(sanitize_rel_path("  /  ").unwrap().is_empty());
        assert_eq!(sanitize_rel_path("sql").unwrap(), vec!["sql"]);
        assert_eq!(sanitize_rel_path("a/b/c").unwrap(), vec!["a", "b", "c"]);
        // Collapses empty segments from extra slashes.
        assert_eq!(sanitize_rel_path("a//b/").unwrap(), vec!["a", "b"]);
        // Traversal rejected at any segment.
        assert!(sanitize_rel_path("a/../b").is_err());
        assert!(sanitize_rel_path("..").is_err());
        assert!(sanitize_rel_path("a/b\\c").is_err());
    }

    #[test]
    fn test_scratch_note_crud_roundtrip() {
        let (_dir, backend) = setup_test_dir();

        // Empty when the scratch dir doesn't exist yet.
        assert!(backend.load_scratch_notes().unwrap().is_empty());

        // Create at the root (empty parent).
        let note = backend.create_scratch_note("", "My Ideas").unwrap();
        assert_eq!(note.id, "My Ideas.md");
        assert_eq!(note.title, "My Ideas");
        assert!(!note.is_dir);
        assert_eq!(note.parent, "");
        assert_eq!(note.depth, 0);
        assert!(note.path.ends_with("clash/scratch/My Ideas.md"));

        // Listing finds it.
        let notes = backend.load_scratch_notes().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].id, "My Ideas.md");

        // Duplicate create errors.
        assert!(backend.create_scratch_note("", "My Ideas").is_err());

        // Delete.
        backend.delete_scratch_note("My Ideas.md").unwrap();
        assert!(backend.load_scratch_notes().unwrap().is_empty());
        // Deleting a missing note is a no-op (not an error).
        assert!(backend.delete_scratch_note("My Ideas.md").is_ok());
    }

    #[test]
    fn test_scratch_tree_listing_order_and_metadata() {
        let (_dir, backend) = setup_test_dir();
        // Build:  notes/idea.md, sql/q.md, todo.md
        backend.create_scratch_dir("", "sql").unwrap();
        backend.create_scratch_dir("", "notes").unwrap();
        backend.create_scratch_note("sql", "q").unwrap();
        backend.create_scratch_note("notes", "idea").unwrap();
        backend.create_scratch_note("", "todo").unwrap();

        let notes = backend.load_scratch_notes().unwrap();
        let ids: Vec<&str> = notes.iter().map(|n| n.id.as_str()).collect();
        // Folders first (alphabetical), each immediately followed by its
        // subtree; root-level files last.
        assert_eq!(
            ids,
            vec!["notes", "notes/idea.md", "sql", "sql/q.md", "todo.md"]
        );
        let nested = notes.iter().find(|n| n.id == "sql/q.md").unwrap();
        assert_eq!(nested.parent, "sql");
        assert_eq!(nested.depth, 1);
        assert!(!nested.is_dir);
        let dir = notes.iter().find(|n| n.id == "sql").unwrap();
        assert!(dir.is_dir);
        assert_eq!(dir.title, "sql");
    }

    #[test]
    fn test_scratch_rename_file_and_dir() {
        let (_dir, backend) = setup_test_dir();
        backend.create_scratch_dir("", "old").unwrap();
        backend.create_scratch_note("old", "note").unwrap();

        // Rename the file (no extension given → .md appended).
        let renamed = backend.rename_scratch("old/note.md", "fresh").unwrap();
        assert_eq!(renamed.id, "old/fresh.md");
        assert!(backend.scratch_dir().join("old/fresh.md").exists());

        // Rename the folder; children move with it.
        let dir = backend.rename_scratch("old", "new").unwrap();
        assert_eq!(dir.id, "new");
        assert!(dir.is_dir);
        assert!(backend.scratch_dir().join("new/fresh.md").exists());
        assert!(!backend.scratch_dir().join("old").exists());
    }

    #[test]
    fn test_scratch_move_into_folder() {
        let (_dir, backend) = setup_test_dir();
        backend.create_scratch_dir("", "box").unwrap();
        backend.create_scratch_note("", "loose").unwrap();

        let moved = backend.move_scratch("loose.md", "box").unwrap();
        assert_eq!(moved.id, "box/loose.md");
        assert_eq!(moved.parent, "box");
        assert!(backend.scratch_dir().join("box/loose.md").exists());
        assert!(!backend.scratch_dir().join("loose.md").exists());

        // Move back to root (empty parent).
        let back = backend.move_scratch("box/loose.md", "").unwrap();
        assert_eq!(back.id, "loose.md");
    }

    #[test]
    fn test_scratch_move_rejects_cycles_and_collisions() {
        let (_dir, backend) = setup_test_dir();
        backend.create_scratch_dir("", "a").unwrap();
        backend.create_scratch_dir("a", "b").unwrap();
        // Folder into itself / descendant.
        assert!(backend.move_scratch("a", "a").is_err());
        assert!(backend.move_scratch("a", "a/b").is_err());
        // Name collision in the target.
        backend.create_scratch_note("", "dup").unwrap();
        backend.create_scratch_note("a", "dup").unwrap();
        assert!(backend.move_scratch("dup.md", "a").is_err());
    }

    #[test]
    fn test_scratch_delete_directory_recursive() {
        let (_dir, backend) = setup_test_dir();
        backend.create_scratch_dir("", "trash").unwrap();
        backend.create_scratch_note("trash", "a").unwrap();
        backend.create_scratch_note("trash", "b").unwrap();
        assert_eq!(backend.load_scratch_notes().unwrap().len(), 3);

        backend.delete_scratch_note("trash").unwrap();
        assert!(backend.load_scratch_notes().unwrap().is_empty());
        assert!(!backend.scratch_dir().join("trash").exists());
    }

    #[test]
    fn test_scratch_dir_override() {
        let (_dir, backend) = setup_test_dir();
        let custom = _dir.path().join("my-notes");
        backend.set_scratch_dir(custom.clone());
        assert_eq!(backend.scratch_dir(), custom);

        // Notes now land in the overridden directory.
        let note = backend.create_scratch_note("", "Elsewhere").unwrap();
        assert!(note.path.starts_with(custom.to_string_lossy().as_ref()));
        assert_eq!(backend.load_scratch_notes().unwrap().len(), 1);
    }

    #[test]
    fn test_workflows_dir_override_and_independence() {
        let (_dir, backend) = setup_test_dir();
        // Default lives under <base>/clash/workflows.
        assert!(backend.workflows_dir().ends_with("clash/workflows"));

        // Own override sticks.
        let custom = _dir.path().join("my-flows");
        backend.set_workflows_dir(custom.clone());
        assert_eq!(backend.workflows_dir(), custom);

        // Scratches and workflows are separate stores: moving the scratch
        // dir must never move the workflows root.
        backend.set_scratch_dir(_dir.path().join("my-notes"));
        assert_eq!(backend.workflows_dir(), custom);
    }

    #[test]
    fn test_encode_project_dir() {
        assert_eq!(
            encode_project_dir("/Users/x/alumni_connect"),
            "-Users-x-alumni-connect"
        );
        assert_eq!(encode_project_dir("/tmp/a.b"), "-tmp-a-b");
    }

    #[test]
    fn test_load_teams_with_config() {
        let (dir, backend) = setup_test_dir();
        let team_dir = dir.path().join("teams").join("my-team");
        std::fs::create_dir_all(&team_dir).unwrap();
        std::fs::write(
            team_dir.join("config.json"),
            r#"{"name": "my-team", "description": "Test team", "members": []}"#,
        )
        .unwrap();

        let teams = backend.load_teams().unwrap();
        assert_eq!(teams.len(), 1);
        assert_eq!(teams[0].name, "my-team");
    }

    #[test]
    fn test_load_teams_malformed_json() {
        let (dir, backend) = setup_test_dir();
        let team_dir = dir.path().join("teams").join("bad-team");
        std::fs::create_dir_all(&team_dir).unwrap();
        std::fs::write(team_dir.join("config.json"), "not valid json").unwrap();

        let teams = backend.load_teams().unwrap();
        assert_eq!(teams.len(), 1);
        assert_eq!(teams[0].name, "bad-team");
        assert!(teams[0].description.contains("Parse error"));
    }

    #[test]
    fn test_write_and_load_task() {
        let (dir, backend) = setup_test_dir();
        let tasks_dir = dir.path().join("tasks").join("my-team");
        std::fs::create_dir_all(&tasks_dir).unwrap();

        let task = Task {
            id: "task-1".to_string(),
            subject: "Test task".to_string(),
            ..Default::default()
        };

        backend.write_task("my-team", &task).unwrap();
        let tasks = backend.load_tasks("my-team").unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].id, "task-1");
    }

    /// A freshly scanned project must appear in the *returned* list, not only
    /// in the cache: the first load scans everything, and every load after a
    /// watcher invalidation re-scans the dirty project. Dropping those rows
    /// emptied the first refresh entirely and made a busy session's row blink
    /// in and out on every subsequent one.
    #[test]
    fn load_sessions_returns_freshly_scanned_projects() {
        let (dir, backend) = setup_test_dir();
        let project = dir.path().join("projects").join("-tmp-demo");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(
            project.join("11111111-1111-1111-1111-111111111111.jsonl"),
            "{\"type\":\"user\",\"cwd\":\"/tmp/demo\"}\n",
        )
        .unwrap();

        // First call: nothing is cached, so every project is scanned.
        let first = backend.load_sessions().unwrap();
        assert_eq!(first.len(), 1, "first scan must return the session");

        // Second call: served from the cache — same result.
        let cached = backend.load_sessions().unwrap();
        assert_eq!(cached, first);

        // Invalidated (what the FS watcher does on every transcript write):
        // the project is re-scanned and must still be returned.
        backend.invalidate_session_cache(&[
            project.join("11111111-1111-1111-1111-111111111111.jsonl")
        ]);
        let rescanned = backend.load_sessions().unwrap();
        assert_eq!(
            rescanned.len(),
            1,
            "re-scanned project must still be listed"
        );
    }

    #[test]
    fn a_changed_path_dirties_only_what_the_list_reads() {
        let root = Path::new("/c/projects");
        let p = root.join("-tmp-demo");
        let id = "11111111-1111-1111-1111-111111111111";
        let session = ProjectChange::Session {
            project: p.clone(),
            id: id.to_string(),
        };
        let at = |rel: &str| classify_project_change(root, &root.join(rel));
        assert_eq!(at(&format!("-tmp-demo/{id}.jsonl")), session);
        assert_eq!(
            at(&format!("-tmp-demo/{id}/subagents/agent-a.jsonl")),
            session
        );
        assert_eq!(at(&format!("-tmp-demo/{id}/subagents")), session);
        assert_eq!(
            at("-tmp-demo/sessions-index.json"),
            ProjectChange::Project(p.clone())
        );
        assert_eq!(at("-tmp-demo"), ProjectChange::Project(p.clone()));
        // Written all the time by busy sessions; none of them is in a row.
        for noise in [
            format!("-tmp-demo/{id}/subagents/agent-a.meta.json"),
            format!("-tmp-demo/{id}/tool-results/toolu_1.txt"),
            format!("-tmp-demo/{id}"),
            "-tmp-demo/memory/MEMORY.md".to_string(),
            "-tmp-demo/memory".to_string(),
        ] {
            assert_eq!(at(&noise), ProjectChange::Ignore, "{noise}");
        }
        assert_eq!(
            classify_project_change(root, Path::new("/elsewhere/x.jsonl")),
            ProjectChange::Ignore
        );
    }

    #[test]
    fn a_session_write_rebuilds_that_session_and_keeps_its_siblings() {
        let (dir, backend) = setup_test_dir();
        let project = dir.path().join("projects").join("-tmp-demo");
        std::fs::create_dir_all(&project).unwrap();
        let a = "11111111-1111-1111-1111-111111111111";
        let b = "22222222-2222-2222-2222-222222222222";
        let line = |text: &str| {
            format!(
                "{{\"type\":\"user\",\"cwd\":\"/tmp/demo\",\"message\":{{\"role\":\"user\",\"content\":\"{text}\"}}}}\n"
            )
        };
        std::fs::write(project.join(format!("{a}.jsonl")), line("one")).unwrap();
        std::fs::write(project.join(format!("{b}.jsonl")), line("one")).unwrap();
        let first = backend.load_sessions().unwrap();
        assert_eq!(first.len(), 2);

        // Both transcripts finish a turn on disk; only `a` is reported.
        let row = |list: &[Session], id: &str| list.iter().find(|s| s.id == id).cloned().unwrap();
        let mut grown = line("one");
        grown.push_str(
            "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"stop_reason\":\"end_turn\",\"content\":[{\"type\":\"text\",\"text\":\"done\"}]}}\n",
        );
        std::fs::write(project.join(format!("{a}.jsonl")), &grown).unwrap();
        std::fs::write(project.join(format!("{b}.jsonl")), &grown).unwrap();
        backend.invalidate_session_cache(&[project.join(format!("{a}.jsonl"))]);
        let next = backend.load_sessions().unwrap();
        assert_ne!(
            row(&next, a).status,
            row(&first, a).status,
            "the written session is rebuilt"
        );
        assert_eq!(
            row(&next, b),
            row(&first, b),
            "an unreported sibling is kept from the cache"
        );

        // A removal reported for `b` drops it; a new transcript in the same
        // project is found by the directory listing.
        let c = "33333333-3333-3333-3333-333333333333";
        std::fs::remove_file(project.join(format!("{b}.jsonl"))).unwrap();
        std::fs::write(project.join(format!("{c}.jsonl")), line("one")).unwrap();
        backend.invalidate_session_cache(&[
            project.join(format!("{b}.jsonl")),
            project.join(format!("{c}.jsonl")),
        ]);
        let mut ids: Vec<String> = backend
            .load_sessions()
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect();
        ids.sort();
        assert_eq!(ids, vec![a.to_string(), c.to_string()]);
    }

    #[test]
    fn tool_results_and_memory_writes_rescan_nothing() {
        let (dir, backend) = setup_test_dir();
        let project = dir.path().join("projects").join("-tmp-demo");
        std::fs::create_dir_all(&project).unwrap();
        let a = "11111111-1111-1111-1111-111111111111";
        std::fs::write(
            project.join(format!("{a}.jsonl")),
            "{\"type\":\"user\",\"cwd\":\"/tmp/demo\"}\n",
        )
        .unwrap();
        assert_eq!(backend.load_sessions().unwrap().len(), 1);
        // Deleted behind the cache's back: a rescan would drop it.
        std::fs::remove_file(project.join(format!("{a}.jsonl"))).unwrap();
        backend.invalidate_session_cache(&[
            project.join(a).join("tool-results").join("toolu_1.txt"),
            project.join("memory").join("MEMORY.md"),
        ]);
        assert_eq!(
            backend.load_sessions().unwrap().len(),
            1,
            "noise paths must not re-scan the project"
        );
    }

    #[test]
    fn test_load_tasks_empty() {
        let (_dir, backend) = setup_test_dir();
        let tasks = backend.load_tasks("nonexistent").unwrap();
        assert!(tasks.is_empty());
    }
}
