//! Claude Code's session store: `<home>/projects/<project>/<id>.jsonl`,
//! the project's `sessions-index.json` and `<id>/subagents/`. Rows are
//! cached per project and rebuilt per session as the watcher reports writes.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::domain::entities::{AgentKind, ConversationMessage, Session, Subagent};
use crate::infrastructure::fs::backend::FsBackend;
use crate::infrastructure::harness::SessionStore;

pub struct Store {
    home: PathBuf,
    cache: Mutex<SessionCache>,
}

impl Store {
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            cache: Mutex::new(SessionCache::new()),
        }
    }

    fn projects(&self) -> PathBuf {
        self.home.join("projects")
    }

    fn file(&self, project: &str, id: &str) -> PathBuf {
        self.projects().join(project).join(format!("{id}.jsonl"))
    }

    fn subagents_dir(&self, project: &str, id: &str) -> PathBuf {
        self.projects().join(project).join(id).join("subagents")
    }
}

impl SessionStore for Store {
    fn kind(&self) -> AgentKind {
        AgentKind::Claude
    }

    fn sessions(&self) -> Vec<Session> {
        let projects_dir = self.projects();
        if !projects_dir.exists() {
            return Vec::new();
        }
        // Determine which projects need re-scanning vs can use cached data
        let (needs_full_scan, dirty_projects, dirty_sessions, cached_projects) = {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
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

        let project_entries: Vec<PathBuf> = std::fs::read_dir(&projects_dir)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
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
                                let jsonl_meta = extract_session_metadata(&jsonl_path);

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

                                let session = build_session(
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
                    let meta = extract_session_metadata(&path);
                    let resolved_path = if !meta.cwd.is_empty() {
                        meta.cwd
                    } else {
                        decoded_project_path.clone()
                    };

                    let session = build_session(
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

        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.projects = new_cache_entries;
        cache.dirty_projects.clear();
        cache.initialized = true;
        sessions
    }

    fn root(&self) -> Option<PathBuf> {
        Some(self.projects())
    }

    /// One session where a transcript changed, a whole project only for its
    /// index (`classify_project_change`).
    fn invalidate(&self, paths: &[PathBuf]) {
        let projects_dir = self.projects();
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        for path in paths {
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

    fn invalidate_all(&self) {
        *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = SessionCache::new();
    }

    fn holds(&self, project: &str, id: &str) -> bool {
        self.file(project, id).is_file() || self.projects().join(project).join(id).is_dir()
    }

    fn transcript(&self, project: &str, id: &str) -> Option<PathBuf> {
        Some(self.file(project, id)).filter(|p| p.is_file())
    }

    fn subagent_file(&self, project: &str, id: &str, agent_id: &str) -> Option<PathBuf> {
        Some(
            self.subagents_dir(project, id)
                .join(format!("{agent_id}.jsonl")),
        )
    }

    fn subagents(&self, project: &str, session_id: &str) -> Vec<Subagent> {
        let subagents_dir = self.subagents_dir(project, session_id);
        let Ok(entries) = std::fs::read_dir(&subagents_dir) else {
            return Vec::new();
        };
        let mut subagents = Vec::new();
        for entry in entries.flatten() {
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

            let mut status = detect_session_status(&path);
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
            let sub_meta = extract_session_metadata(&path);
            let summary = sub_meta.summary;
            let sub_cwd = if !sub_meta.cwd.is_empty() {
                sub_meta.cwd
            } else {
                decoded_path.clone()
            };
            let wt_info = FsBackend::detect_worktree(&sub_cwd);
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
                ..Subagent::default()
            });
        }
        subagents.sort_by(|a, b| b.last_modified.cmp(&a.last_modified).then(a.id.cmp(&b.id)));
        subagents
    }

    fn conversation(&self, project: &str, id: &str) -> Vec<ConversationMessage> {
        parse_conversation(&self.file(project, id))
    }

    fn subagent_conversation(
        &self,
        project: &str,
        id: &str,
        agent_id: &str,
    ) -> Vec<ConversationMessage> {
        parse_conversation(
            &self
                .subagents_dir(project, id)
                .join(format!("{agent_id}.jsonl")),
        )
    }

    fn cwd_of(&self, id: &str) -> Option<String> {
        crate::infrastructure::agent::find_transcript_cwd(&self.projects(), id)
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
pub(crate) enum ProjectChange {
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
pub(crate) fn classify_project_change(projects_dir: &Path, path: &Path) -> ProjectChange {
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

    let tail = read_tail(jsonl_path);
    let status = tail.as_deref().map_or(
        crate::domain::entities::SessionStatus::Stashed,
        status_from_tail,
    );
    let limit = tail
        .as_deref()
        .and_then(|t| crate::application::usage_limit::latest(t.lines()));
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
        crate::application::text::truncate(&clean, 60, "...")
    } else {
        String::new()
    };

    // Resolve git branch: use provided value, or detect from project path
    let resolved_branch = if !git_branch.is_empty() {
        git_branch.to_string()
    } else {
        FsBackend::detect_git_branch(project_path_str)
    };

    // Detect if running inside a git worktree
    let wt_info = FsBackend::detect_worktree(project_path_str);
    let (worktree, worktree_project) = match wt_info {
        Some(info) => (Some(info.name), info.parent_project),
        None => (None, None),
    };

    Session {
        registered: false,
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
        team: None,
        teammates: 0,
        team_resumes: false,
        background: Default::default(),
        repo_config: None,
        source: crate::domain::entities::SessionSource::default(),
        wild_pid: None,
        spawned_at: 0,
        at_prompt: false,
        limit,
    }
}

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
        if meta.summary.is_empty() && parsed.get("type").and_then(|t| t.as_str()) == Some("user") {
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
                        let clean: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
                        meta.summary = crate::application::text::truncate(&clean, 60, "...");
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
/// Metadata extracted from JSONL file header entries.
#[derive(Default)]
struct SessionMetadata {
    cwd: String,
    git_branch: String,
    summary: String,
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
    read_tail(jsonl_path).map_or(crate::domain::entities::SessionStatus::Stashed, |tail| {
        status_from_tail(&tail)
    })
}

/// The last 16 KB of a transcript; `None` when it cannot be read.
fn read_tail(jsonl_path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(jsonl_path).ok()?;
    let file_len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = file.seek(SeekFrom::Start(file_len.saturating_sub(16384)));
    // Lossy: the cut may land inside a multibyte character, and a strict
    // decode would then lose the whole tail.
    let mut raw = Vec::new();
    file.read_to_end(&mut raw).ok()?;
    Some(String::from_utf8_lossy(&raw).into_owned())
}

fn status_from_tail(tail: &str) -> crate::domain::entities::SessionStatus {
    use crate::domain::entities::SessionStatus;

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
fn parse_conversation(path: &Path) -> Vec<ConversationMessage> {
    use std::io::BufRead;

    if !path.exists() {
        return Vec::new();
    }

    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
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

    messages
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tail's 16 KB cut can land inside a multibyte character; the
    /// status must still come from the lines after it.
    #[test]
    fn a_tail_cut_inside_a_character_still_reads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        let last = "{\"type\":\"assistant\",\"message\":{\"stop_reason\":\"end_turn\"}}\n";
        let head = "{\"type\":\"user\",\"message\":{\"content\":\"";
        let build = |pad: &str| format!("{head}{}{pad}\"}}}}\n{last}", "é".repeat(12_000));
        let mut text = build("");
        let cut = text.len() - 16_384;
        if (cut - head.len()).is_multiple_of(2) {
            text = build("x");
        }
        let cut = text.len() - 16_384;
        assert!(
            !text.is_char_boundary(cut),
            "the cut must split a character"
        );
        std::fs::write(&path, &text).unwrap();
        assert_eq!(
            detect_session_status(&path),
            crate::domain::entities::SessionStatus::Waiting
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
}
