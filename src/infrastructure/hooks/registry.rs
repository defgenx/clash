//! Clash session registry — tracks which sessions are managed by clash.
//!
//! Sessions created via clash's `c`/`n` commands are registered here.
//! Only registered sessions appear in the UI. The registry is stored as
//! `sessions.json` in the clash data directory.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::clash_data_dir;
use crate::application::review_size::RoundModels;
use crate::domain::entities::AgentKind;

const REGISTRY_FILE: &str = "sessions.json";

/// Cached registry that avoids re-reading `sessions.json` on every refresh cycle.
/// Invalidated by FS-watcher when the file changes.
#[derive(Default)]
pub struct RegistryCache {
    cached: Option<HashMap<String, ClashSession>>,
}

impl RegistryCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Return the cached registry, loading from disk on first call or after invalidation.
    pub fn get(&mut self) -> HashMap<String, ClashSession> {
        if let Some(ref cached) = self.cached {
            return cached.clone();
        }
        let registry = load();
        self.cached = Some(registry.clone());
        registry
    }

    /// Clear the cache so the next `get()` re-reads from disk.
    pub fn invalidate(&mut self) {
        self.cached = None;
    }

    /// Path to the registry file, for adding to FS watcher.
    pub fn watched_path() -> PathBuf {
        clash_data_dir()
    }
}

/// A clash-managed session entry in the registry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClashSession {
    pub session_id: String,
    pub name: String,
    pub cwd: String,
    /// The Claude Code session ID currently linked to this entry.
    /// Updated on `/clear` when Claude creates a new session.
    pub claude_session_id: String,
    #[serde(default)]
    pub created_at: String,
    /// The original branch a worktree session was created from.
    #[serde(default)]
    pub source_branch: Option<String>,
    /// Prior Claude session IDs this entry was keyed by before a `/clear`
    /// re-keyed it (oldest first). The hook appends the old key here so a
    /// stale id persisted elsewhere (e.g. a GUI workspace pane) can be
    /// resolved forward to the current `claude_session_id` — see
    /// [`resolve_resume_id`]. Kept out of display lookups (`find_entry`) so
    /// the pre-`/clear` transcript stays hidden.
    #[serde(default)]
    pub previous_ids: Vec<String>,
    /// Which agent CLI the session runs; absent in entries older clash wrote,
    /// which were all Claude Code.
    #[serde(default)]
    pub agent: AgentKind,
    /// Launched by a workflow (an executor, reviewer or explainer round), so
    /// every relaunch re-applies the workflow models — `claude --resume` /
    /// `omp --resume` keep none of the original command line.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub workflow: bool,
    /// `<project>/<slug>` of the workflow item that launched it, so the GUI
    /// can keep every round's session with the item's tab across workspaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_item: Option<String>,
    /// A sized review round's lead / subagent models where they differ from
    /// the workflow pins, so every relaunch keeps the launch's choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_model: Option<String>,
    /// Id of the keeper this session is, so every relaunch re-applies the
    /// keeper's launch flags (`docs/keepers.md`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keeper: Option<String>,
    /// `keeper:<id>` when a keeper started it (`outbox/start/*.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<String>,
    /// Id of the team preset this session leads, so every relaunch re-applies
    /// the lead's env and flags (`docs/teams.md`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
}

/// Path to the session registry file.
fn registry_path() -> std::path::PathBuf {
    clash_data_dir().join(REGISTRY_FILE)
}

/// Previous registry content, kept beside the live file.
const REGISTRY_BACKUP: &str = "sessions.json.bak";

/// Path of the registry backup written before every replace.
fn backup_path() -> std::path::PathBuf {
    clash_data_dir().join(REGISTRY_BACKUP)
}

/// Pure: decode registry JSON. `Ok(empty)` only for a genuinely empty registry
/// (`{}`); an empty or malformed file is an `Err`, never silently zero sessions.
fn parse_registry(content: &str) -> Result<HashMap<String, ClashSession>, String> {
    if content.trim().is_empty() {
        return Err("file is empty".to_string());
    }
    serde_json::from_str(content).map_err(|e| e.to_string())
}

/// Pure: does persisting `new_len` entries over `old_len` look like data loss
/// rather than an intended edit?
///
/// Every mutation here either grows the registry, keeps its size, or removes the
/// one entry it was asked to remove — `unregister` can take a second when a
/// duplicate is keyed by the same conversation id, and that is the worst
/// legitimate case. A larger drop means the map was built from a bad read, so the
/// write is refused instead of persisting the loss. `clear()` opts out.
fn shrink_is_suspicious(old_len: usize, new_len: usize) -> bool {
    old_len > new_len && old_len - new_len > 2
}

/// Read the registry, telling "not there yet" apart from "there but unusable".
///
/// This distinction is the whole point of the module's write discipline: every
/// mutation is load → mutate → save, so folding an unreadable file into an empty
/// map would persist that emptiness on the next write and lose every session
/// permanently, silently. A missing file is normal (first run) and maps to an
/// empty registry; anything else is an error the caller must respect.
fn read_registry() -> Result<HashMap<String, ClashSession>, String> {
    let path = registry_path();
    match std::fs::read_to_string(&path) {
        Ok(content) => parse_registry(&content).map_err(|e| format!("{}: {}", path.display(), e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(e) => Err(format!("{}: {}", path.display(), e)),
    }
}

/// Load the session registry for reading (display, resume-id resolution).
///
/// Never fails: an unusable file falls back to the backup in memory so the UI
/// still lists sessions, and [`heal_registry_file`] does the repair on disk at
/// the next startup. Read-only by design — the refresh loop calls this every
/// couple of seconds.
pub fn load() -> HashMap<String, ClashSession> {
    match read_registry() {
        Ok(registry) => registry,
        Err(e) => {
            tracing::error!("session registry unusable ({}) — falling back to backup", e);
            read_backup().unwrap_or_default()
        }
    }
}

/// The backup's entries, if it is readable and non-empty.
fn read_backup() -> Option<HashMap<String, ClashSession>> {
    let content = std::fs::read_to_string(backup_path()).ok()?;
    let registry = parse_registry(&content).ok()?;
    (!registry.is_empty()).then_some(registry)
}

/// Load for mutation. `None` means "the file exists but could not be read" —
/// callers abort rather than persist a partial view of the registry.
fn load_for_mutation(op: &str) -> Option<HashMap<String, ClashSession>> {
    match read_registry() {
        Ok(registry) => Some(registry),
        Err(e) => {
            tracing::error!(
                "session registry {} aborted — {}. The file was left untouched; \
                 restart clash to restore it from {}",
                op,
                e,
                REGISTRY_BACKUP
            );
            None
        }
    }
}

/// Startup repair: put `sessions.json.bak` back when the live file is unusable
/// and the backup is not. No-op in the normal case. Also logs the registry size,
/// so "the session list came back empty" is answerable from clash.log alone.
pub fn heal_registry_file() {
    match read_registry() {
        Ok(registry) => {
            tracing::info!("session registry: {} entries", registry.len());
            // Seed the backup so a recovery point exists from the first launch,
            // not only after the first mutation writes one.
            if !registry.is_empty() && read_backup().is_none() {
                if let Ok(json) = serde_json::to_string_pretty(&registry) {
                    let _ = crate::infrastructure::fs::atomic::write_atomic(
                        &backup_path(),
                        json.as_bytes(),
                    );
                }
            }
        }
        Err(e) => match read_backup() {
            Some(backup) => {
                tracing::warn!(
                    "session registry unusable ({}) — restoring {} entries from {}",
                    e,
                    backup.len(),
                    REGISTRY_BACKUP
                );
                // Keep the unusable bytes for post-mortem instead of overwriting
                // them; the backup becomes the live file.
                let broken = registry_path().with_extension("json.broken");
                let _ = std::fs::rename(registry_path(), &broken);
                write_registry(&backup);
            }
            None => tracing::error!(
                "session registry unusable ({}) and no usable {} — sessions \
                 registered before now will not be listed",
                e,
                REGISTRY_BACKUP
            ),
        },
    }
}

/// Save the registry (atomic), refusing a write that would drop entries en
/// masse. `op` names the caller in the log; `allow_shrink` is for `clear()`,
/// the one operation whose job is to empty the file.
fn save_checked(registry: &HashMap<String, ClashSession>, op: &str, allow_shrink: bool) {
    if !allow_shrink {
        // Compare against what is on disk *now*: this catches loss introduced
        // between our read and this write (a concurrent writer — the `/clear`
        // hook script rewrites this same file from a shell), not just loss from
        // a bad read of our own.
        if let Ok(on_disk) = read_registry() {
            if shrink_is_suspicious(on_disk.len(), registry.len()) {
                tracing::error!(
                    "session registry {} refused: would drop {} of {} entries",
                    op,
                    on_disk.len() - registry.len(),
                    on_disk.len()
                );
                return;
            }
        }
    }
    write_registry(registry);
}

/// Unconditional write: back up the current content, then replace atomically.
fn write_registry(registry: &HashMap<String, ClashSession>) {
    let path = registry_path();
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
    // Copy-then-replace: the backup is always the last known-good content, so a
    // future bad read has something to recover from.
    if let Ok(current) = std::fs::read_to_string(&path) {
        if parse_registry(&current).is_ok() {
            let _ =
                crate::infrastructure::fs::atomic::write_atomic(&backup_path(), current.as_bytes());
        }
    }
    match serde_json::to_string_pretty(registry) {
        Ok(json) => {
            if let Err(e) = crate::infrastructure::fs::atomic::write_atomic(&path, json.as_bytes())
            {
                tracing::error!("writing session registry failed: {}", e);
            }
        }
        Err(e) => tracing::error!("serializing session registry failed: {}", e),
    }
}

/// Register a new session in the registry.
pub fn register(
    session_id: &str,
    name: &str,
    cwd: &str,
    source_branch: Option<&str>,
    agent: AgentKind,
    workflow_item: Option<&str>,
    round: &RoundModels,
) {
    let Some(mut registry) = load_for_mutation("register") else {
        return;
    };
    registry.insert(
        session_id.to_string(),
        ClashSession {
            session_id: session_id.to_string(),
            name: name.to_string(),
            cwd: cwd.to_string(),
            claude_session_id: session_id.to_string(),
            created_at: chrono::Utc::now().to_rfc3339(),
            source_branch: source_branch.map(|s| s.to_string()),
            previous_ids: Vec::new(),
            agent,
            workflow: workflow_item.is_some(),
            workflow_item: workflow_item.map(str::to_string),
            lead_model: round.lead.clone(),
            subagent_model: round.subagent.clone(),
            keeper: None,
            started_by: None,
            team: None,
        },
    );
    save_checked(&registry, "register", false);
}

/// Register a keeper's session (`docs/keepers.md`): an ordinary entry that
/// also names its keeper.
pub fn register_keeper(session_id: &str, name: &str, cwd: &str, agent: AgentKind, keeper: &str) {
    register_tagged(session_id, name, cwd, agent, Some(keeper), None, None);
}

/// Register a session a keeper started: an ordinary entry that records who
/// started it (`started_by`, e.g. `keeper:<id>`).
pub fn register_started(session_id: &str, name: &str, cwd: &str, agent: AgentKind, by: &str) {
    register_tagged(session_id, name, cwd, agent, None, Some(by), None);
}

/// Register the lead of team preset `team` (`docs/teams.md`), and who
/// started it when not you.
pub fn register_lead(session_id: &str, name: &str, cwd: &str, team: &str, by: Option<&str>) {
    register_tagged(
        session_id,
        name,
        cwd,
        AgentKind::Claude,
        None,
        by,
        Some(team),
    );
}

fn register_tagged(
    session_id: &str,
    name: &str,
    cwd: &str,
    agent: AgentKind,
    keeper: Option<&str>,
    started_by: Option<&str>,
    team: Option<&str>,
) {
    let Some(mut registry) = load_for_mutation("register") else {
        return;
    };
    registry.insert(
        session_id.to_string(),
        ClashSession {
            session_id: session_id.to_string(),
            name: name.to_string(),
            cwd: cwd.to_string(),
            claude_session_id: session_id.to_string(),
            created_at: chrono::Utc::now().to_rfc3339(),
            source_branch: None,
            previous_ids: Vec::new(),
            agent,
            workflow: false,
            workflow_item: None,
            lead_model: None,
            subagent_model: None,
            keeper: keeper.map(str::to_string),
            started_by: started_by.map(str::to_string),
            team: team.map(str::to_string),
        },
    );
    save_checked(&registry, "register", false);
}

/// Find a registry entry matching the given session ID (by registry key or claude_session_id).
pub fn find_entry<'a>(
    registry: &'a HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<(&'a String, &'a ClashSession)> {
    registry.get_key_value(session_id).or_else(|| {
        registry
            .iter()
            .find(|(_, v)| v.claude_session_id == session_id)
    })
}

/// Does this entry answer to `session_id` — as its key, as its current
/// conversation, or anywhere in its lineage?
///
/// The three are the same session at different points in its life, and which
/// one a caller holds is an accident of when it was handed the id.
fn entry_answers_to(key: &str, entry: &ClashSession, session_id: &str) -> bool {
    key == session_id
        || entry.claude_session_id == session_id
        || entry.previous_ids.iter().any(|p| p == session_id)
}

/// The agent CLI of the entry answering to `session_id` (key, current
/// conversation or lineage); `None` for an id the registry does not know.
pub fn registered_agent(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<AgentKind> {
    registry
        .iter()
        .find(|(k, v)| entry_answers_to(k, v, session_id))
        .map(|(_, v)| v.agent)
}

/// The workflow item (`<project>/<slug>`) that launched `session_id`, under
/// any of its ids.
pub fn registered_workflow_item(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<String> {
    registry
        .iter()
        .find(|(k, v)| entry_answers_to(k, v, session_id))
        .and_then(|(_, v)| v.workflow_item.clone())
}

/// The keeper `session_id` is, under any of its ids.
pub fn registered_keeper(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<String> {
    registry
        .iter()
        .find(|(k, v)| entry_answers_to(k, v, session_id))
        .and_then(|(_, v)| v.keeper.clone())
}

/// Who started `session_id` (`keeper:<id>`), under any of its ids.
pub fn registered_started_by(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<String> {
    registry
        .iter()
        .find(|(k, v)| entry_answers_to(k, v, session_id))
        .and_then(|(_, v)| v.started_by.clone())
}

/// Mark the entry `session_id` registered as the lead of team preset `team`.
/// `dead_code` allowed: only the GUI's workflow launcher runs rounds as teams.
#[allow(dead_code)]
pub fn mark_team(session_id: &str, team: &str) {
    let Some(mut registry) = load_for_mutation("mark team") else {
        return;
    };
    let Some(key) = registry
        .iter()
        .find(|(k, v)| entry_answers_to(k, v, session_id))
        .map(|(k, _)| k.clone())
    else {
        return;
    };
    if let Some(entry) = registry.get_mut(&key) {
        entry.team = Some(team.to_string());
    }
    save_checked(&registry, "mark team", false);
}

/// The team preset `session_id` leads, under any of its ids.
pub fn registered_team(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<String> {
    registry
        .iter()
        .find(|(k, v)| entry_answers_to(k, v, session_id))
        .and_then(|(_, v)| v.team.clone())
}

/// The registry entry answering to `session_id` under any of its ids (key,
/// current conversation or lineage).
pub fn entry_for<'a>(
    registry: &'a HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<(&'a String, &'a ClashSession)> {
    registry
        .iter()
        .find(|(k, v)| entry_answers_to(k, v, session_id))
}

/// The sized-round model overrides recorded for `session_id`, under any of
/// its ids; empty when it has none.
pub fn registered_round_models(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> RoundModels {
    registry
        .iter()
        .find(|(k, v)| entry_answers_to(k, v, session_id))
        .map(|(_, v)| RoundModels {
            lead: v.lead_model.clone(),
            subagent: v.subagent_model.clone(),
        })
        .unwrap_or_default()
}

/// Was `session_id` (under any of its ids) launched by a workflow?
pub fn is_workflow_session(registry: &HashMap<String, ClashSession>, session_id: &str) -> bool {
    registry
        .iter()
        .any(|(k, v)| v.workflow && entry_answers_to(k, v, session_id))
}

/// Resolve a possibly-stale session ID to the Claude session ID that should
/// actually be resumed. After a `/clear`, the hook re-keys the entry to the
/// new conversation id and records the old id in `previous_ids`; a caller
/// holding the old id (e.g. a persisted GUI workspace pane) would otherwise
/// resume a stale pre-`/clear` transcript. Resolution order: a direct
/// `find_entry` match (current key / claude_session_id), then a `previous_ids`
/// lineage match. Returns `None` when the id is unknown to the registry.
pub fn resolve_resume_id(
    registry: &HashMap<String, ClashSession>,
    session_id: &str,
) -> Option<String> {
    if let Some((_, entry)) = find_entry(registry, session_id) {
        if !entry.claude_session_id.is_empty() {
            return Some(entry.claude_session_id.clone());
        }
    }
    registry
        .values()
        .find(|v| v.previous_ids.iter().any(|p| p == session_id))
        .map(|v| v.claude_session_id.clone())
        .filter(|s| !s.is_empty())
}

/// Maximum resume-fork hops to chase (defensive bound; real chains are short —
/// one hop per app restart/reload).
const MAX_FORK_HOPS: usize = 32;
/// Per-transcript line cap while searching for the parent reference. The
/// first user turn (whose hook payload echoes the resumed id) sits near the
/// top of the file; full transcripts can be tens of MB.
const FORK_SCAN_LINES: usize = 5_000;

/// Chase resume forks on disk and return the id of the newest descendant
/// conversation.
///
/// `claude --resume <id>` does NOT continue writing to `<id>.jsonl`: it
/// forks the conversation into a NEW transcript (fresh session id) — while
/// hook payloads keep reporting the *resumed* id, so unlike `/clear` there
/// is no SessionStart event carrying the new id and the registry cannot be
/// re-keyed by the hook. The linkage lives inside the forked transcript:
/// its hook entries embed `"session_id":"<resumed-id>"`. This walks those
/// references (newest match wins when a conversation was resumed twice)
/// until no descendant exists, so a restart resumes where the user actually
/// left off instead of the first-ever quit point.
pub fn chase_resume_forks(projects_dir: &Path, cwd: &str, start: &str) -> String {
    use std::io::BufRead;

    let dir = projects_dir.join(crate::infrastructure::fs::backend::encode_project_dir(cwd));
    let mut current = start.to_string();
    let mut visited: std::collections::HashSet<String> = std::collections::HashSet::new();
    visited.insert(current.clone());

    for _ in 0..MAX_FORK_HOPS {
        let needle = format!("\"session_id\":\"{}\"", current);
        let mut best: Option<(std::time::SystemTime, String)> = None;

        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => break,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()).map(String::from) else {
                continue;
            };
            if visited.contains(&id) {
                continue;
            }
            let Ok(file) = std::fs::File::open(&path) else {
                continue;
            };
            let mut reader = std::io::BufReader::new(file);
            let mut line = String::new();
            let mut found = false;
            for i in 0..FORK_SCAN_LINES {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                // Subagent sidechain transcripts live in the same project
                // dir and may echo hook payloads — never resume those.
                if i == 0 && line.contains("\"isSidechain\":true") {
                    break;
                }
                if line.contains(&needle) {
                    found = true;
                    break;
                }
            }
            if !found {
                continue;
            }
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            let better = match &best {
                None => true,
                Some((t, _)) => mtime > *t,
            };
            if better {
                best = Some((mtime, id));
            }
        }

        match best {
            Some((_, next)) => {
                visited.insert(next.clone());
                current = next;
            }
            None => break,
        }
    }
    current
}

/// Registry resolution + on-disk fork chase in one step: the id to actually
/// pass to `claude --resume` for a session. Every resume site should use
/// this (and then [`record_resumed_conversation`]) instead of the bare
/// [`resolve_resume_id`].
pub fn resolve_latest_conversation(
    registry: &HashMap<String, ClashSession>,
    projects_dir: &Path,
    cwd: &str,
    session_id: &str,
) -> String {
    let rid = resolve_resume_id(registry, session_id).unwrap_or_else(|| session_id.to_string());
    // Only `claude --resume` forks; omp appends to its file and Hermes
    // follows its own compression chain.
    if cwd.is_empty()
        || matches!(
            registered_agent(registry, session_id),
            Some(AgentKind::Omp | AgentKind::Hermes)
        )
    {
        return rid;
    }
    chase_resume_forks(projects_dir, cwd, &rid)
}

/// Point a session's `claude_session_id` at the conversation that was
/// actually resumed, recording the old id in the lineage (like the `/clear`
/// hook does). The registry key stays stable. No-op when nothing changed.
pub fn record_resumed_conversation(session_id: &str, resumed: &str) {
    if resumed.is_empty() {
        return;
    }
    let Some(mut registry) = load_for_mutation("resume-record") else {
        return;
    };
    let key = match find_entry(&registry, session_id) {
        Some((k, _)) => k.clone(),
        None => match registry
            .values()
            .find(|v| v.previous_ids.iter().any(|p| p == session_id))
        {
            Some(v) => v.session_id.clone(),
            None => return,
        },
    };
    let Some(entry) = registry.get_mut(&key) else {
        return;
    };
    if entry.claude_session_id == resumed {
        return;
    }
    let old = std::mem::replace(&mut entry.claude_session_id, resumed.to_string());
    if !old.is_empty() && old != resumed && !entry.previous_ids.contains(&old) {
        entry.previous_ids.push(old);
    }
    save_checked(&registry, "resume-record", false);
}

/// Startup pass: chase every registry entry's conversation forward through
/// resume forks and re-key the stale ones, so the session list, persisted
/// pane ids, and the first resume all agree on the *current* conversation.
/// Cheap — a handful of transcript-head scans per stale entry.
pub fn heal_registry_forks(projects_dir: &Path) {
    let Some(registry) = load_for_mutation("fork-heal") else {
        return;
    };
    let healed = rekey_forked_entries(registry, |cwd, from| {
        chase_resume_forks(projects_dir, cwd, from)
    });
    if let Some(healed) = healed {
        save_checked(&healed, "fork-heal", false);
    }
}

/// Pure: re-key every entry whose conversation moved on, using `latest` to
/// resolve an entry's current conversation. `None` when nothing moved.
///
/// The entry is re-keyed to the new conversation id, not just updated in place —
/// the same shape the `/clear` hook produces, and the invariant the rest of the
/// code relies on: **the registry key IS the current conversation**. Leaving the
/// pre-fork id as the key would make `find_entry` match two transcripts for one
/// session (the key's and `claude_session_id`'s), and `filter_by_registry` would
/// then list the session twice — once showing the abandoned pre-fork
/// conversation. The old key moves into `previous_ids`, so ids persisted
/// elsewhere (GUI panes) still resolve forward via [`resolve_resume_id`].
fn rekey_forked_entries(
    registry: HashMap<String, ClashSession>,
    latest: impl Fn(&str, &str) -> String,
) -> Option<HashMap<String, ClashSession>> {
    let mut out: HashMap<String, ClashSession> = HashMap::with_capacity(registry.len());
    let mut changed = false;
    for (key, mut entry) in registry {
        if entry.cwd.is_empty()
            || entry.claude_session_id.is_empty()
            || entry.agent != AgentKind::Claude
        {
            out.insert(key, entry);
            continue;
        }
        let current = latest(&entry.cwd, &entry.claude_session_id);
        if current == entry.claude_session_id && current == key {
            out.insert(key, entry);
            continue;
        }
        changed = true;
        for old in [
            std::mem::replace(&mut entry.claude_session_id, current.clone()),
            key,
        ] {
            if !old.is_empty() && old != current && !entry.previous_ids.contains(&old) {
                entry.previous_ids.push(old);
            }
        }
        entry.session_id = current.clone();
        out.insert(current, entry);
    }
    changed.then_some(out)
}

/// Remove a session from the registry.
pub fn unregister(session_id: &str) {
    let Some(mut registry) = load_for_mutation("unregister") else {
        return;
    };
    // Match every id the entry answers to, lineage included. A caller holds
    // whichever id it was given — a GUI pane, a workspace ownership list and
    // a row whose PTY predates a `/clear` all hold ids that have since moved
    // into `previous_ids`. Matching only the current ones left the entry in
    // place, and the next refresh re-admitted the session under its current
    // conversation id: a row the user had just deleted, back as a new one.
    registry.retain(|k, v| !entry_answers_to(k, v, session_id));
    save_checked(&registry, "unregister", false);
}

/// Every id the entry owning `session_id` answers to — its key, its current
/// conversation and its whole lineage — with `session_id` itself always
/// included.
///
/// Which of those a caller holds is an accident of when it was handed the id,
/// so anything that must suppress a session rather than find it (a kill
/// guard, a dedupe) has to cover all of them: guarding one id lets the same
/// session come straight back under another.
pub fn session_aliases(registry: &HashMap<String, ClashSession>, session_id: &str) -> Vec<String> {
    let mut out = vec![session_id.to_string()];
    let Some((key, entry)) = registry
        .iter()
        .find(|(k, v)| entry_answers_to(k, v, session_id))
        .map(|(k, v)| (k.clone(), v))
    else {
        return out;
    };
    for id in std::iter::once(key)
        .chain(std::iter::once(entry.claude_session_id.clone()))
        .chain(entry.previous_ids.iter().cloned())
    {
        if !id.is_empty() && !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Key of the entry answering to `session_id`: an exact key/conversation match
/// first, else the entry holding it in its lineage.
///
/// A live row keeps its PTY's id after a `/clear` or resume fork, and that id
/// lives only in `previous_ids` — `find_entry` alone misses it.
fn entry_key_for(registry: &HashMap<String, ClashSession>, session_id: &str) -> Option<String> {
    find_entry(registry, session_id)
        .or_else(|| {
            registry
                .iter()
                .find(|(k, v)| entry_answers_to(k, v, session_id))
        })
        .map(|(k, _)| k.clone())
}

/// Rename a session in the registry.
pub fn rename(session_id: &str, new_name: &str) {
    let Some(mut registry) = load_for_mutation("rename") else {
        return;
    };
    let Some(key) = entry_key_for(&registry, session_id) else {
        tracing::warn!("rename: no registry entry answers to {}", session_id);
        return;
    };
    if let Some(entry) = registry.get_mut(&key) {
        entry.name = new_name.to_string();
    }
    save_checked(&registry, "rename", false);
}

/// Remove all sessions from the registry. The one operation allowed to empty
/// the file, so it bypasses the shrink guard.
pub fn clear() {
    save_checked(&HashMap::new(), "clear", true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_registry_round_trip() {
        let mut reg = HashMap::new();
        reg.insert(
            "test-1".to_string(),
            ClashSession {
                session_id: "test-1".to_string(),
                name: "my-session".to_string(),
                cwd: "/tmp/project".to_string(),
                claude_session_id: "test-1".to_string(),
                created_at: String::new(),
                source_branch: None,
                previous_ids: Vec::new(),
                agent: Default::default(),
                workflow: false,
                workflow_item: None,
                keeper: None,
                started_by: None,
                team: None,
                lead_model: None,
                subagent_model: None,
            },
        );

        let json = serde_json::to_string(&reg).unwrap();
        let loaded: HashMap<String, ClashSession> = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded["test-1"].name, "my-session");
        assert_eq!(loaded["test-1"].cwd, "/tmp/project");
    }

    /// The GUI renames a live row by its PTY id, which a `/clear` or resume
    /// fork has moved into the entry's lineage.
    #[test]
    fn rename_finds_the_entry_by_a_lineage_id() {
        let entry = |key: &str, previous: &[&str]| ClashSession {
            session_id: key.to_string(),
            name: format!("clash-{key}"),
            cwd: String::new(),
            claude_session_id: key.to_string(),
            created_at: String::new(),
            source_branch: None,
            previous_ids: previous.iter().map(|p| p.to_string()).collect(),
            agent: Default::default(),
            workflow: false,
            workflow_item: None,
            keeper: None,
            started_by: None,
            team: None,
            lead_model: None,
            subagent_model: None,
        };
        let mut reg = HashMap::new();
        reg.insert("new".to_string(), entry("new", &["pty", "older"]));
        reg.insert("other".to_string(), entry("other", &[]));

        assert_eq!(entry_key_for(&reg, "new").as_deref(), Some("new"));
        assert_eq!(entry_key_for(&reg, "pty").as_deref(), Some("new"));
        assert_eq!(entry_key_for(&reg, "older").as_deref(), Some("new"));
        assert_eq!(entry_key_for(&reg, "unknown"), None);

        // An exact match outranks a stale lineage mention elsewhere.
        reg.insert("stale".to_string(), entry("stale", &["other"]));
        assert_eq!(entry_key_for(&reg, "other").as_deref(), Some("other"));
    }

    /// An unusable file must never decode to "zero sessions": every mutation is
    /// load → mutate → save, so that would persist the loss on the next write.
    /// Only `{}` — what `clear()` writes — is a legitimately empty registry.
    #[test]
    fn unusable_registry_content_is_an_error_not_an_empty_registry() {
        assert!(parse_registry("").is_err());
        assert!(parse_registry("   \n").is_err());
        assert!(parse_registry("{\"a\":").is_err()); // truncated write
        assert!(parse_registry("not json at all").is_err());
        assert!(parse_registry("[]").is_err()); // array, not a map
        let empty = parse_registry("{}").expect("{} is a valid empty registry");
        assert!(empty.is_empty());
        let one = parse_registry(
            r#"{"s1":{"session_id":"s1","name":"n","cwd":"/p","claude_session_id":"s1"}}"#,
        )
        .expect("a well-formed entry parses");
        assert_eq!(one.len(), 1);
        assert_eq!(one["s1"].name, "n");
    }

    fn entry(key: &str, claude: &str, cwd: &str) -> ClashSession {
        ClashSession {
            session_id: key.to_string(),
            name: "n".to_string(),
            cwd: cwd.to_string(),
            claude_session_id: claude.to_string(),
            created_at: String::new(),
            source_branch: None,
            previous_ids: Vec::new(),
            agent: Default::default(),
            workflow: false,
            workflow_item: None,
            keeper: None,
            started_by: None,
            team: None,
            lead_model: None,
            subagent_model: None,
        }
    }

    /// A forked entry must end up keyed by the conversation it now points at.
    /// Keyed by the pre-fork id, `find_entry` matches both transcripts and the
    /// session is listed twice — the second row showing an abandoned fork.
    #[test]
    fn fork_heal_rekeys_the_entry_to_the_current_conversation() {
        let mut reg = HashMap::new();
        reg.insert("old".to_string(), entry("old", "old", "/p"));
        let healed = rekey_forked_entries(reg, |_, from| {
            if from == "old" {
                "new".to_string()
            } else {
                from.to_string()
            }
        })
        .expect("a moved conversation is a change");
        assert!(healed.contains_key("new"), "re-keyed to the current id");
        assert!(!healed.contains_key("old"), "stale key must not survive");
        let e = &healed["new"];
        assert_eq!(e.session_id, "new");
        assert_eq!(e.claude_session_id, "new");
        assert_eq!(e.previous_ids, vec!["old".to_string()]);
        // The lineage is what lets a persisted pane id resolve forward.
        assert_eq!(resolve_resume_id(&healed, "old").as_deref(), Some("new"));
    }

    #[test]
    fn fork_heal_leaves_settled_entries_alone() {
        let mut reg = HashMap::new();
        reg.insert("a".to_string(), entry("a", "a", "/p"));
        reg.insert("b".to_string(), entry("b", "b", String::new().as_str()));
        assert!(
            rekey_forked_entries(reg, |_, from| from.to_string()).is_none(),
            "no fork anywhere = no write"
        );
    }

    /// A caller that deletes a session holds whichever id it was given, and
    /// after a `/clear` that is a lineage id. Matching only the current ones
    /// left the entry behind, and the next refresh re-admitted the session
    /// under its current conversation id — the row came back as a new one.
    #[test]
    fn an_entry_answers_to_its_whole_lineage() {
        let mut e = entry("current", "current", "/p");
        e.previous_ids = vec!["first".to_string(), "second".to_string()];
        assert!(entry_answers_to("current", &e, "current"));
        assert!(entry_answers_to("current", &e, "first"));
        assert!(entry_answers_to("current", &e, "second"));
        assert!(!entry_answers_to("current", &e, "someone-else"));

        // A key that has not caught up with the conversation (the shape
        // `record_resumed_conversation` leaves) answers to both.
        let mut forked = entry("key", "key", "/p");
        forked.claude_session_id = "fork".to_string();
        assert!(entry_answers_to("key", &forked, "key"));
        assert!(entry_answers_to("key", &forked, "fork"));
    }

    /// Anything that must *suppress* a session — a kill guard, an idle
    /// status write — has to name every id the refresh pipeline might report
    /// it under, or the session reappears under a sibling id.
    #[test]
    fn session_aliases_names_every_id_the_session_answers_to() {
        let mut e = entry("current", "current", "/p");
        e.previous_ids = vec!["old".to_string()];
        let mut reg = HashMap::new();
        reg.insert("current".to_string(), e);

        for asked in ["current", "old"] {
            let mut got = session_aliases(&reg, asked);
            got.sort();
            assert_eq!(
                got,
                vec!["current".to_string(), "old".to_string()],
                "asked for {asked}"
            );
        }
        // An id no entry claims is still returned, so a caller can guard it
        // without checking whether the lookup found anything.
        assert_eq!(
            session_aliases(&reg, "unknown"),
            vec!["unknown".to_string()]
        );
    }

    #[test]
    fn only_mass_loss_counts_as_a_suspicious_shrink() {
        assert!(!shrink_is_suspicious(0, 1)); // first register
        assert!(!shrink_is_suspicious(5, 6)); // register
        assert!(!shrink_is_suspicious(5, 5)); // rename / resume-record
        assert!(!shrink_is_suspicious(5, 4)); // unregister
        assert!(!shrink_is_suspicious(5, 3)); // unregister + duplicate key
        assert!(!shrink_is_suspicious(1, 0)); // unregister of the last session
        assert!(shrink_is_suspicious(5, 2)); // three gone in one write
        assert!(shrink_is_suspicious(4, 0)); // the failure this guards against
    }

    #[test]
    fn test_registry_backward_compat_no_source_branch() {
        // Old JSON without source_branch field should deserialize fine
        let json = r#"{"test-2":{"session_id":"test-2","name":"old","cwd":"/tmp","claude_session_id":"test-2","created_at":""}}"#;
        let loaded: HashMap<String, ClashSession> = serde_json::from_str(json).unwrap();
        assert_eq!(loaded["test-2"].name, "old");
        assert!(loaded["test-2"].source_branch.is_none());
        assert_eq!(
            registered_round_models(&loaded, "test-2"),
            RoundModels::default()
        );
    }

    /// A sized round's override is found under any of the session's ids.
    #[test]
    fn round_models_follow_the_entry_across_a_clear() {
        let json = r#"{"new":{"session_id":"new","name":"r","cwd":"/p","claude_session_id":"new",
            "previous_ids":["old"],"workflow":true,"lead_model":"claude-sonnet-5-5"}}"#;
        let loaded: HashMap<String, ClashSession> = serde_json::from_str(json).unwrap();
        let round = registered_round_models(&loaded, "old");
        assert_eq!(round.lead.as_deref(), Some("claude-sonnet-5-5"));
        assert_eq!(round.subagent, None);
    }

    #[test]
    fn test_registry_round_trip_with_source_branch() {
        let mut reg = HashMap::new();
        reg.insert(
            "test-3".to_string(),
            ClashSession {
                session_id: "test-3".to_string(),
                name: "wt-session".to_string(),
                cwd: "/tmp/worktree".to_string(),
                claude_session_id: "test-3".to_string(),
                created_at: String::new(),
                source_branch: Some("main".to_string()),
                previous_ids: Vec::new(),
                agent: Default::default(),
                workflow: false,
                workflow_item: None,
                keeper: None,
                started_by: None,
                team: None,
                lead_model: None,
                subagent_model: None,
            },
        );

        let json = serde_json::to_string(&reg).unwrap();
        let loaded: HashMap<String, ClashSession> = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded["test-3"].source_branch.as_deref(), Some("main"));
    }

    fn make_session(session_id: &str, claude_session_id: &str) -> ClashSession {
        ClashSession {
            session_id: session_id.to_string(),
            name: "test".to_string(),
            cwd: "/tmp".to_string(),
            claude_session_id: claude_session_id.to_string(),
            created_at: String::new(),
            source_branch: None,
            previous_ids: Vec::new(),
            agent: Default::default(),
            workflow: false,
            workflow_item: None,
            keeper: None,
            started_by: None,
            team: None,
            lead_model: None,
            subagent_model: None,
        }
    }

    #[test]
    fn test_find_entry_by_key() {
        let mut reg = HashMap::new();
        reg.insert("sess-1".to_string(), make_session("sess-1", "sess-1"));
        let result = find_entry(&reg, "sess-1");
        assert!(result.is_some());
        assert_eq!(result.unwrap().0, "sess-1");
    }

    #[test]
    fn test_find_entry_by_claude_session_id() {
        let mut reg = HashMap::new();
        // Key is the original session ID, but claude_session_id was updated (e.g. after /clear)
        reg.insert("orig-id".to_string(), make_session("orig-id", "new-id"));
        let result = find_entry(&reg, "new-id");
        assert!(result.is_some());
        assert_eq!(result.unwrap().0, "orig-id");
    }

    #[test]
    fn test_find_entry_not_found() {
        let mut reg = HashMap::new();
        reg.insert("sess-1".to_string(), make_session("sess-1", "sess-1"));
        assert!(find_entry(&reg, "unknown").is_none());
    }

    #[test]
    fn test_resolve_resume_id_identity_for_known() {
        let mut reg = HashMap::new();
        reg.insert("sess-1".to_string(), make_session("sess-1", "sess-1"));
        assert_eq!(resolve_resume_id(&reg, "sess-1").as_deref(), Some("sess-1"));
    }

    #[test]
    fn test_resolve_resume_id_follows_lineage_after_clear() {
        // After /clear the hook re-keyed orig-id → new-id and recorded the
        // old id in previous_ids. A stale persisted "orig-id" must resolve
        // forward to the current conversation "new-id".
        let mut reg = HashMap::new();
        let mut entry = make_session("new-id", "new-id");
        entry.previous_ids = vec!["orig-id".to_string()];
        reg.insert("new-id".to_string(), entry);
        assert_eq!(
            resolve_resume_id(&reg, "orig-id").as_deref(),
            Some("new-id")
        );
        // And the current id still resolves to itself.
        assert_eq!(resolve_resume_id(&reg, "new-id").as_deref(), Some("new-id"));
    }

    #[test]
    fn test_resolve_resume_id_unknown_is_none() {
        let reg = HashMap::new();
        assert!(resolve_resume_id(&reg, "nope").is_none());
    }

    // ── resume-fork chasing ─────────────────────────────────────────

    /// Build a fake `projects/<encoded-cwd>` dir. `parent = Some(id)` embeds
    /// the hook echo (`"session_id":"<id>"`) a resumed transcript carries.
    fn write_transcript(
        projects: &Path,
        cwd: &str,
        id: &str,
        parent: Option<&str>,
        sidechain: bool,
    ) {
        let dir = projects.join(crate::infrastructure::fs::backend::encode_project_dir(cwd));
        std::fs::create_dir_all(&dir).unwrap();
        let mut lines = Vec::new();
        if sidechain {
            lines.push(format!(
                r#"{{"isSidechain":true,"type":"user","sessionId":"{}"}}"#,
                id
            ));
        } else {
            lines.push(format!(r#"{{"type":"mode","sessionId":"{}"}}"#, id));
        }
        if let Some(p) = parent {
            lines.push(format!(
                r#"{{"type":"user","sessionId":"{}","hookInfos":[{{"session_id":"{}"}}]}}"#,
                id, p
            ));
        }
        lines.push(format!(r#"{{"type":"assistant","sessionId":"{}"}}"#, id));
        std::fs::write(dir.join(format!("{}.jsonl", id)), lines.join("\n")).unwrap();
        // Distinct mtimes so "newest match wins" is deterministic.
        std::thread::sleep(std::time::Duration::from_millis(15));
    }

    #[test]
    fn test_chase_resume_forks_follows_chain() {
        let tmp = tempfile::TempDir::new().unwrap();
        let projects = tmp.path();
        let cwd = "/tmp/proj";
        write_transcript(projects, cwd, "aaa", None, false);
        write_transcript(projects, cwd, "bbb", Some("aaa"), false);
        write_transcript(projects, cwd, "ccc", Some("bbb"), false);
        // A conversation in the same cwd that is NOT part of the lineage.
        write_transcript(projects, cwd, "other", None, false);

        assert_eq!(chase_resume_forks(projects, cwd, "aaa"), "ccc");
        assert_eq!(chase_resume_forks(projects, cwd, "bbb"), "ccc");
        assert_eq!(chase_resume_forks(projects, cwd, "ccc"), "ccc");
        assert_eq!(chase_resume_forks(projects, cwd, "other"), "other");
        // Unknown id / missing dir: identity.
        assert_eq!(chase_resume_forks(projects, cwd, "nope"), "nope");
        assert_eq!(chase_resume_forks(projects, "/elsewhere", "aaa"), "aaa");
    }

    #[test]
    fn test_chase_resume_forks_newest_of_two_children_wins() {
        let tmp = tempfile::TempDir::new().unwrap();
        let projects = tmp.path();
        let cwd = "/tmp/proj";
        write_transcript(projects, cwd, "aaa", None, false);
        write_transcript(projects, cwd, "child-early", Some("aaa"), false);
        write_transcript(projects, cwd, "child-late", Some("aaa"), false);
        assert_eq!(chase_resume_forks(projects, cwd, "aaa"), "child-late");
    }

    #[test]
    fn test_chase_resume_forks_skips_sidechains() {
        let tmp = tempfile::TempDir::new().unwrap();
        let projects = tmp.path();
        let cwd = "/tmp/proj";
        write_transcript(projects, cwd, "aaa", None, false);
        // A subagent sidechain echoing the parent id must never be resumed.
        write_transcript(projects, cwd, "side", Some("aaa"), true);
        assert_eq!(chase_resume_forks(projects, cwd, "aaa"), "aaa");
    }

    #[test]
    fn test_resolve_latest_conversation_composes_lineages() {
        let tmp = tempfile::TempDir::new().unwrap();
        let projects = tmp.path();
        let cwd = "/tmp/proj";
        // /clear lineage in the registry: orig → cleared…
        let mut reg = HashMap::new();
        let mut entry = make_session("cleared", "cleared");
        entry.previous_ids = vec!["orig".to_string()];
        reg.insert("cleared".to_string(), entry);
        // …then a resume fork on disk: cleared → forked.
        write_transcript(projects, cwd, "cleared", None, false);
        write_transcript(projects, cwd, "forked", Some("cleared"), false);

        assert_eq!(
            resolve_latest_conversation(&reg, projects, cwd, "orig"),
            "forked"
        );
        // Empty cwd: registry resolution only, no disk walk.
        assert_eq!(
            resolve_latest_conversation(&reg, projects, "", "orig"),
            "cleared"
        );
    }
}
