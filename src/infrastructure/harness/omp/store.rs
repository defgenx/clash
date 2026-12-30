//! OMP's session store: `<home>/sessions/<bucket>/<ts>_<id>.jsonl`, with a
//! session's subagents in the folder named like its file. Rows are cached
//! per bucket and rebuilt when the watcher reports a transcript write.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::domain::entities::{AgentKind, ConversationMessage, Session, Subagent};
use crate::infrastructure::fs::backend::FsBackend;
use crate::infrastructure::harness::SessionStore;
use crate::infrastructure::{limit_resets, omp};

pub struct Store {
    home: PathBuf,
    cache: Mutex<Buckets>,
}

#[derive(Default)]
struct Buckets {
    rows: HashMap<PathBuf, Arc<Vec<Session>>>,
    dirty: HashSet<PathBuf>,
    initialized: bool,
}

impl Store {
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            cache: Mutex::new(Buckets::default()),
        }
    }

    fn file(&self, id: &str) -> Option<PathBuf> {
        omp::find_session_file(&self.home, id)
    }
}

impl SessionStore for Store {
    fn kind(&self) -> AgentKind {
        AgentKind::Omp
    }

    fn sessions(&self) -> Vec<Session> {
        let root = omp::sessions_root(&self.home);
        let Ok(buckets) = std::fs::read_dir(&root) else {
            return Vec::new();
        };
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let mut rows = HashMap::new();
        let mut out = Vec::new();
        for bucket in buckets.flatten() {
            let path = bucket.path();
            if !path.is_dir() {
                continue;
            }
            let sessions = match cache.rows.get(&path) {
                Some(c) if cache.initialized && !cache.dirty.contains(&path) => Arc::clone(c),
                _ => Arc::new(scan_bucket(&path)),
            };
            out.extend(sessions.iter().cloned());
            rows.insert(path, sessions);
        }
        *cache = Buckets {
            rows,
            dirty: HashSet::new(),
            initialized: true,
        };
        limit_resets::fill(self.kind(), &self.home, &mut out);
        out
    }

    fn root(&self) -> Option<PathBuf> {
        Some(omp::sessions_root(&self.home))
    }

    /// Transcripts only: omp writes lock and temp files beside them on every
    /// append, and those change no row.
    fn changes(&self, path: &Path) -> bool {
        path.extension().and_then(|e| e.to_str()) == Some("jsonl")
    }

    /// A transcript write dirties its bucket.
    fn invalidate(&self, paths: &[PathBuf]) {
        let root = omp::sessions_root(&self.home);
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        for path in paths {
            if let Some(bucket) = path
                .strip_prefix(&root)
                .ok()
                .and_then(|r| r.components().next())
            {
                cache.dirty.insert(root.join(bucket));
            }
        }
    }

    fn invalidate_all(&self) {
        *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = Buckets::default();
    }

    fn holds(&self, _project: &str, id: &str) -> bool {
        self.file(id).is_some()
    }

    /// Looked up in its own bucket first: the refresh asks for every row.
    fn transcript(&self, project: &str, id: &str) -> Option<PathBuf> {
        omp::bucket_files(&omp::sessions_root(&self.home).join(project))
            .into_iter()
            .find(|(sid, _)| sid == id)
            .map(|(_, path)| path)
            .or_else(|| self.file(id))
    }

    fn subagent_file(&self, _project: &str, id: &str, agent_id: &str) -> Option<PathBuf> {
        let file = self.file(id)?;
        Some(file.with_extension("").join(format!("{agent_id}.jsonl")))
    }

    fn subagents(&self, project: &str, id: &str) -> Vec<Subagent> {
        self.file(id)
            .map(|file| subagents(&file, project, id))
            .unwrap_or_default()
    }

    fn conversation(&self, _project: &str, id: &str) -> Vec<ConversationMessage> {
        self.file(id).map(|f| conversation(&f)).unwrap_or_default()
    }

    fn subagent_conversation(
        &self,
        project: &str,
        id: &str,
        agent_id: &str,
    ) -> Vec<ConversationMessage> {
        self.subagent_file(project, id, agent_id)
            .map(|f| conversation(&f))
            .unwrap_or_default()
    }

    fn cwd_of(&self, id: &str) -> Option<String> {
        let head = omp::read_head(&self.file(id)?, 50);
        Some(omp::parse_meta(head.iter().map(String::as_str)).cwd).filter(|c| !c.is_empty())
    }
}

/// Build a Session from an OMP transcript (`<bucket>/<ts>_<id>.jsonl`).
fn build_session(path: &Path, session_id: &str, bucket: &str) -> Session {
    let head = omp::read_head(path, 50);
    let meta = omp::parse_meta(head.iter().map(String::as_str));
    let tail = crate::infrastructure::fs::tail::read_tail(path, 16384);
    let status = omp::detect_status(tail.iter().map(String::as_str));
    let limit = crate::application::usage_limit::latest(tail.iter().map(String::as_str));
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
    let (worktree, worktree_project) = match FsBackend::detect_worktree(&meta.cwd) {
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
        git_branch: FsBackend::detect_git_branch(&meta.cwd),
        is_running: true,
        status,
        worktree,
        worktree_project,
        limit,
        ..Session::default()
    }
}

/// Sessions of one OMP bucket directory.
fn scan_bucket(bucket_path: &Path) -> Vec<Session> {
    let Some(bucket) = bucket_path.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };
    omp::bucket_files(bucket_path)
        .iter()
        .map(|(id, path)| build_session(path, id, bucket))
        .collect()
}

/// The messages of an OMP transcript.
fn conversation(path: &Path) -> Vec<ConversationMessage> {
    let content = std::fs::read_to_string(path).unwrap_or_default();
    omp::parse_conversation(content.lines())
}

/// OMP subagents: task-tool children written beside the parent transcript.
fn subagents(session_file: &Path, project: &str, session_id: &str) -> Vec<Subagent> {
    use crate::domain::entities::SessionStatus;
    let files = omp::subagent_files(session_file);
    if files.is_empty() {
        return Vec::new();
    }
    let parent = std::fs::read_to_string(session_file).unwrap_or_default();
    let mut started = omp::started_subagents(parent.lines());
    let mut out: Vec<Subagent> = files
        .into_iter()
        .map(|(agent_id, path)| {
            let head = omp::read_head(&path, 50);
            let meta = omp::parse_meta(head.iter().map(String::as_str));
            let tail = crate::infrastructure::fs::tail::read_tail(&path, 16384);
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
            let (worktree, worktree_project) = match FsBackend::detect_worktree(&meta.cwd) {
                Some(info) => (Some(info.name), info.parent_project),
                None => (None, None),
            };
            let asked = started.remove(&agent_id).unwrap_or_default();
            Subagent {
                id: agent_id,
                agent_type: asked.agent_type,
                tool_use_id: asked.step,
                model: String::new(),
                parent_session_id: session_id.to_string(),
                project: project.to_string(),
                last_modified,
                summary: if asked.what.is_empty() {
                    omp::display_summary(&meta)
                } else {
                    asked.what
                },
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
