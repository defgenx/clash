//! Filesystem implementation of the DataRepository port.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::domain::entities::{AgentKind, ConversationMessage, ScratchNote, Session, Subagent};
use crate::domain::error::Result;
use crate::domain::ports::DataRepository;
use crate::infrastructure::activity::Source;
use crate::infrastructure::fs::atomic::write_atomic;
use crate::infrastructure::harness::{self, SessionStore};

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
    /// Where scratch notes are stored: both binaries set `Config::scratch_dir`
    /// (`with_scratch_dir`), the GUI Settings panel changes it at runtime
    /// (`set_scratch_dir`); `<base_dir>/clash/scratch` serves tests only. Interior
    /// mutability lets the `&self` port methods and the shared GUI state
    /// both see updates without rebuilding the backend.
    scratch_dir: Mutex<PathBuf>,
    /// Where workflow items are stored. A dedicated root, deliberately
    /// independent of `scratch_dir` (scratches are free-form notes; workflows
    /// are a structured store). Set like `scratch_dir`, from
    /// `Config::workflows_dir` (`with_workflows_dir`, `set_workflows_dir`). Same interior-mutability
    /// rationale as `scratch_dir`.
    workflows_dir: Mutex<PathBuf>,
    /// One store per agent CLI whose sessions are listed, in
    /// `harness::ALL` order.
    stores: Vec<Box<dyn SessionStore>>,
}

impl FsBackend {
    /// A backend over `base_dir`, the default agent's home, listing its
    /// sessions only until [`with_homes`](Self::with_homes) names the others.
    pub fn new(base_dir: PathBuf) -> Self {
        let scratch_dir = base_dir.join("clash").join("scratch");
        let workflows_dir = base_dir.join("clash").join("workflows");
        let stores = vec![harness::of(AgentKind::default()).store(&base_dir)];
        Self {
            base_dir,
            scratch_dir: Mutex::new(scratch_dir),
            workflows_dir: Mutex::new(workflows_dir),
            stores,
        }
    }

    /// Builder: list the sessions of every agent CLI under its own home.
    pub fn with_homes(mut self, homes: impl IntoIterator<Item = (AgentKind, PathBuf)>) -> Self {
        self.stores = homes
            .into_iter()
            .map(|(kind, home)| harness::of(kind).store(&home))
            .collect();
        self
    }

    /// The store that holds session `id` (listed under `project`).
    fn owner(&self, project: &str, id: &str) -> Option<&dyn SessionStore> {
        self.stores
            .iter()
            .map(AsRef::as_ref)
            .find(|s| s.holds(project, id))
    }

    /// The directories sessions are written under, for the watchers.
    pub fn session_roots(&self) -> Vec<PathBuf> {
        self.stores.iter().filter_map(|s| s.root()).collect()
    }

    /// What a write at `path` is to the session list: `None` when it is
    /// under no store's directory, else whether it can change a row.
    pub fn session_change(&self, path: &Path) -> Option<bool> {
        let store = self
            .stores
            .iter()
            .find(|s| s.root().is_some_and(|r| path.starts_with(r)))?;
        Some(store.changes(path))
    }

    /// The transcript file of a session, when it has one.
    pub fn transcript_file(&self, project: &str, session_id: &str) -> Option<PathBuf> {
        self.owner(project, session_id)?
            .transcript(project, session_id)
    }

    /// The files session `id`'s messages are written in when it has no
    /// transcript (`SessionStore::database_files`).
    pub fn database_files(&self, id: &str) -> Vec<PathBuf> {
        self.stores
            .iter()
            .map(|s| (s, s.database_files()))
            .find(|(s, files)| !files.is_empty() && s.holds("", id))
            .map(|(_, files)| files)
            .unwrap_or_default()
    }

    /// A subagent's transcript, and its `.meta.json` beside it.
    pub fn subagent_file(
        &self,
        project: &str,
        session_id: &str,
        agent_id: &str,
    ) -> Option<PathBuf> {
        self.owner(project, session_id)?
            .subagent_file(project, session_id, agent_id)
    }

    /// Where session `id`'s conversation, or its subagent's, is read from.
    pub fn conversation_source(
        &self,
        project: &str,
        id: &str,
        agent_id: Option<&str>,
    ) -> Option<Source> {
        let store = self.owner(project, id)?;
        let file = match agent_id {
            Some(agent) => store.subagent_file(project, id, agent),
            None => store.transcript(project, id),
        };
        match file {
            Some(file) => file.is_file().then_some(Source::File(file)),
            None => store.lines(id, agent_id).map(Source::Lines),
        }
    }

    /// The model a session runs on now, where only its store says
    /// (`SessionStore::live_model`): its chip value and its name.
    pub fn live_model(&self, session_id: &str) -> Option<(String, String)> {
        self.stores.iter().find_map(|s| s.live_model(session_id))
    }

    /// The agent and working directory of a session no registry entry names.
    pub fn find_session(&self, session_id: &str) -> Option<(AgentKind, String)> {
        self.stores
            .iter()
            .find_map(|s| Some((s.kind(), s.cwd_of(session_id)?)))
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

    /// Change the scratch-notes directory at runtime (GUI Settings); the TUI
    /// sets it once via `with_scratch_dir`.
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
    pub fn workflows_dir(&self) -> PathBuf {
        self.workflows_dir.lock().unwrap().clone()
    }

    /// Change the workflow-items directory at runtime (GUI Settings); the TUI
    /// sets it once via `with_workflows_dir`.
    pub fn set_workflows_dir(&self, dir: PathBuf) {
        *self.workflows_dir.lock().unwrap() = dir;
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn projects_dir(&self) -> PathBuf {
        self.base_dir.join("projects")
    }

    /// Mark what the changed paths affect for re-loading next time; each
    /// store reads only the paths under its own root.
    pub fn invalidate_session_cache(&self, changed_paths: &[PathBuf]) {
        for store in &self.stores {
            let Some(root) = store.root() else { continue };
            let mine: Vec<PathBuf> = changed_paths
                .iter()
                .filter(|p| p.starts_with(&root) && store.changes(p))
                .cloned()
                .collect();
            if !mine.is_empty() {
                store.invalidate(&mine);
            }
        }
    }

    /// Force a full re-scan of every store on next load.
    pub fn invalidate_session_cache_all(&self) {
        for store in &self.stores {
            store.invalidate_all();
        }
    }

    /// When a listed session's transcript was last written. Asks its own
    /// agent's store only: `owner` would search every store for each row.
    pub fn transcript_mtime(&self, session: &Session) -> Option<std::time::SystemTime> {
        let store = self.stores.iter().find(|s| s.kind() == session.agent)?;
        let file = store.transcript(&session.project, &session.id)?;
        file.metadata().ok()?.modified().ok()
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

    /// The linked git worktree `project_path` is, if it is one: its `.git`
    /// is a file naming a repository's `worktrees/` entry.
    pub fn detect_worktree(
        project_path: &str,
    ) -> Option<crate::application::worktree::WorktreeInfo> {
        if project_path.is_empty() {
            return None;
        }
        let content = std::fs::read_to_string(Path::new(project_path).join(".git")).ok()?;
        crate::application::worktree::parse_gitdir_content(&content)
    }
}

impl DataRepository for FsBackend {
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

    /// Every store's rows; a session two stores list is the first one's.
    fn load_sessions(&self) -> Result<Vec<Session>> {
        let mut seen = HashSet::new();
        let mut sessions = Vec::new();
        for store in &self.stores {
            for s in store.sessions() {
                if seen.insert(s.id.clone()) {
                    sessions.push(s);
                }
            }
        }
        // No sorting here — session_list::build_session_list() sorts after
        // all status overlays are applied.
        Ok(sessions)
    }

    fn load_subagents(&self, project: &str, session_id: &str) -> Result<Vec<Subagent>> {
        Ok(self
            .owner(project, session_id)
            .map(|s| s.subagents(project, session_id))
            .unwrap_or_default())
    }

    fn load_conversation(
        &self,
        project: &str,
        session_id: &str,
    ) -> Result<Vec<ConversationMessage>> {
        Ok(self
            .owner(project, session_id)
            .map(|s| s.conversation(project, session_id))
            .unwrap_or_default())
    }

    fn load_subagent_conversation(
        &self,
        project: &str,
        session_id: &str,
        agent_id: &str,
    ) -> Result<Vec<ConversationMessage>> {
        Ok(self
            .owner(project, session_id)
            .map(|s| s.subagent_conversation(project, session_id, agent_id))
            .unwrap_or_default())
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
}
