//! The session list, built from everything the refresh gathered — pure: no
//! IO, no mutation of external state. `build_session_list` produces a fully
//! sorted list; `merge_sessions` merges it in place into the displayed one,
//! removing a row only after it has been absent for
//! `MISSING_STREAK_THRESHOLD` consecutive cycles. The gathering half is
//! `infrastructure::session_refresh`.

use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use crate::domain::entities::SessionInfo;
use crate::domain::entities::{Background, Session, SessionStatus};
use crate::domain::registry::ClashSession;

/// Number of consecutive refresh cycles a session can be absent from the
/// incoming list before it is removed from the displayed list.
pub const MISSING_STREAK_THRESHOLD: u8 = 3;

/// How long a killed session stays out of the list. A dying agent is still
/// reported by the daemon (until /exit → SIGTERM → SIGKILL lands and the 5 s
/// reaper sweeps) and by the wild scan (until its next tick), so the
/// pipeline would re-admit it; once back in the displayed list as running,
/// the daemon-hiccup preservation keeps it forever. 3 s /exit grace + 3 s
/// SIGTERM grace + 5 s reaper + a scan tick ≈ 12 s. Time, not refresh
/// cycles: the two frontends refresh at different rates.
pub const KILL_GUARD_FOR: std::time::Duration = std::time::Duration::from_secs(20);

/// The sessions just killed, kept out of the list for [`KILL_GUARD_FOR`].
#[derive(Debug, Default)]
pub struct KillGuard(HashMap<String, std::time::Instant>);

impl KillGuard {
    /// Keep `ids` (every alias of one session) out from `now` on.
    pub fn guard(&mut self, ids: impl IntoIterator<Item = String>, now: std::time::Instant) {
        for id in ids {
            self.0.insert(id, now);
        }
    }

    /// Drop the guarded rows from a freshly built list, forget the expired
    /// guards, and return the ids still guarded, for [`merge_sessions`].
    pub fn apply(
        &mut self,
        sessions: &mut Vec<Session>,
        now: std::time::Instant,
    ) -> HashSet<String> {
        self.0
            .retain(|_, at| now.duration_since(*at) < KILL_GUARD_FOR);
        sessions.retain(|s| !self.0.contains_key(&s.id));
        self.0.keys().cloned().collect()
    }
}

/// How long a hook "idle" status file outranks a LIVE daemon PTY. Long
/// enough to suppress the status flicker while a stash kill is in flight;
/// short enough that a stale idle file (resume without a hook firing)
/// cannot pin a running session to STASHED.
pub const HOOK_IDLE_GRACE_SECS: u64 = 10;

// ── Input ────────────────────────────────────────────────────────

/// All data needed to build the session list, gathered via IO.
///
/// `previous_sessions` is borrowed (not cloned) to avoid allocation on every
/// 500ms refresh cycle. `jsonl_mtimes` are pre-fetched so `build_session_list`
/// remains truly pure.
pub struct RefreshInput<'a> {
    /// Sessions loaded from disk (JSONL files).
    pub disk_sessions: Vec<Session>,
    /// Clash session registry (maps session ID → entry).
    pub registry: HashMap<String, ClashSession>,
    /// Hook-derived statuses with file mtimes (session_id → (status, mtime)).
    pub hook_statuses: HashMap<String, (SessionStatus, Option<SystemTime>)>,
    /// Daemon-reported session infos. `None` = daemon unreachable.
    pub daemon_infos: Option<Vec<SessionInfo>>,
    /// Saved session names from disk persistence.
    pub saved_names: HashMap<String, String>,
    /// Snapshot of the previous session list (borrowed for zero-cost merge).
    pub previous_sessions: &'a [Session],
    /// Pre-fetched JSONL file mtimes: (project, session_id) → mtime.
    pub jsonl_mtimes: HashMap<(String, String), SystemTime>,
    /// Wild claude processes detected by the background scan task. Used
    /// by `build_session_list` to overlay `Session.source = Wild` /
    /// `External` for sessions whose process is alive but not in
    /// `daemon_infos`. Empty when the scan task has not produced a
    /// snapshot yet, or when no `claude` process matches.
    pub wild_processes: Vec<crate::application::wild::WildProcess>,
    /// Sessions clash spawned in another pane/tab/window via `o`/`O`.
    /// Required by the `External` source-precedence rule: an id is
    /// `External` only if it appears here AND the wild scan still finds
    /// a live PID for it. The "AND wild" requirement self-heals across
    /// clash restarts (the in-memory set resets to empty, and the row
    /// falls through to `Wild` if its process is still alive).
    pub externally_opened: HashSet<String>,
    /// Claude Code's team configs (`~/.claude/teams/*/config.json`), for the
    /// teammate count of each running lead.
    pub team_configs: Vec<crate::application::teams::TeamConfig>,
    /// clash's own team runs, for the member count of each running lead.
    pub team_runs: Vec<crate::application::team_run::TeamRun>,
    /// The cycle's wall clock, for the grace windows.
    pub now: SystemTime,
}

/// Team configs are read only when teams are on or a registered session is
/// a lead (one started before teams were turned off).
pub fn wants_team_configs(teams_enabled: bool, registry: &HashMap<String, ClashSession>) -> bool {
    teams_enabled || registry.values().any(|e| e.team.is_some())
}

// ── Building (pure) ──────────────────────────────────────────────

/// Build a complete, sorted session list from all gathered input.
///
/// This function is pure: no IO, no side effects, fully testable.
pub fn build_session_list(input: &RefreshInput<'_>) -> Vec<Session> {
    // Phase 1: Filter by registry, overlay registry fields
    let mut sessions = filter_by_registry(&input.disk_sessions, &input.registry);

    // Keep a side-map of ALL disk sessions (before registry filtering) so we
    // can enrich daemon-only sessions with disk metadata later.
    let disk_by_id: HashMap<&str, &Session> = input
        .disk_sessions
        .iter()
        .map(|s| (s.id.as_str(), s))
        .collect();

    // Phase 2: Merge with previous — preserve status/is_running for existing sessions
    merge_with_previous(&mut sessions, input.previous_sessions);

    // Phase 3: Overlay hook statuses
    overlay_hook_statuses(&mut sessions, &input.hook_statuses, &input.jsonl_mtimes);

    // Phase 4: Overlay daemon statuses, add daemon-only sessions
    overlay_daemon_sessions(
        &mut sessions,
        &input.daemon_infos,
        &input.hook_statuses,
        &input.registry,
        &disk_by_id,
        input.previous_sessions,
        input.now,
    );

    // Phase 5: Add registry-only sessions (no disk file, no daemon) as
    // stashed — but only while something vouches for them: a live claude, or
    // an entry young enough that Claude may not have written its transcript
    // yet. "Whose files were cleaned up" is exactly the case that must NOT
    // produce a row: Claude Code prunes transcripts after 30 days, and such
    // an entry names a conversation that no longer exists.
    add_registry_only_sessions(
        &mut sessions,
        &input.registry,
        &input.hook_statuses,
        &input.wild_processes,
        input.now,
    );

    // Phase 5.5: Admit wild-only disk sessions — claude processes the
    // user started outside clash (e.g. `claude --resume <id>` in some
    // terminal) have a JSONL on disk but no clash registry entry, so
    // the registry filter in Phase 1 dropped them. Re-add any disk
    // session whose id appears in some `WildProcess.session_ids()` (a
    // union of fd-derived and argv-derived ids — Claude opens the
    // `.jsonl` in append-and-close mode, so fd evidence is rare in
    // practice and argv parsing of `--resume` / `--session-id` is the
    // workhorse). The Phase 7 source overlay then badges them as Wild.
    let owned = daemon_owned_ids(&input.registry, &input.daemon_infos);
    admit_wild_disk_sessions(
        &mut sessions,
        &input.disk_sessions,
        &input.wild_processes,
        &owned,
    );

    // Phase 5.75: one row per registry entry. A session's *conversation* id
    // changes under it (`/clear` re-keys the entry, `claude --resume` forks
    // into a new transcript), and the phases above match on ids, so one
    // session can arrive here as several rows: the pre-`/clear` transcript,
    // the new one, and the daemon's PTY — which still answers to the id it
    // was spawned with. Every extra row is a session the user never started,
    // owned by no GUI workspace, listed under UNASSIGNED.
    collapse_registry_aliases(
        &mut sessions,
        &input.registry,
        &input.daemon_infos,
        input.previous_sessions,
    );

    // Phase 5.8: the registry records which agent a clash session runs (and
    // which workflow item launched it); rows built from the daemon or the
    // registry alone carry no transcript to say so, and a relaunch reads the
    // agent off the row.
    stamp_registered_agents(&mut sessions, &input.registry);

    // Phase 6: Resolve names from daemon infos and saved names
    resolve_names(&mut sessions, &input.daemon_infos, &input.saved_names);

    // Phase 7: Overlay Session.source per the precedence rule
    //   Daemon > External > Wild > Unknown
    // External requires BOTH externally_opened membership AND a wild PID
    // match — that way clash restarts (which empty externally_opened)
    // demote the row to Wild rather than silently strand it as External.
    // Note: this `External` source is for non-daemon wild claudes; the ⊞
    // tab indicator for daemon sessions is driven separately in the view
    // from `AppState::externally_opened` (see `render_sessions_table`).
    overlay_session_source(
        &mut sessions,
        &input.daemon_infos,
        &input.wild_processes,
        &input.externally_opened,
        &owned,
    );

    // Phase 7.5: Synthesize PID-keyed rows for live wild claudes that
    // no existing session claimed via fd/argv/cwd correlation. This is
    // the bare-`claude` path: with no `--resume <id>` / `--session-id <id>`
    // in argv and no held `.jsonl` fd, there is nothing to match on, so
    // we just surface the live process itself. The synthetic row carries
    // wild_pid + cwd-derived project so the user can SEE that a claude
    // is running there, even though there is no session id to attach
    // to. When the process exits, the next scan tick stops emitting it
    // and the existing missing-streak removal sweeps it out — we never
    // surface stopped/closed bare claudes.
    synthesize_orphan_wild_rows(&mut sessions, &input.wild_processes, &owned);

    // Phase 7.6: a row with nothing running behind it is not running.
    // The disk heuristic never reports a stashed session (it reads a
    // transcript, and a transcript cannot say whether a process is alive),
    // so without this every registered session came back ACTIVE the moment
    // clash reopened.
    demote_unbacked_sessions(
        &mut sessions,
        input.daemon_infos.is_some(),
        &input.hook_statuses,
        input.now,
    );

    // Phase 7.7: a running lead's live teammates; nothing else has any.
    stamp_teammates(
        &mut sessions,
        &input.registry,
        &input.team_configs,
        &input.team_runs,
    );

    // Phase 7.8: which waiting sessions are surely at their prompt.
    mark_at_prompt(
        &mut sessions,
        &input.daemon_infos,
        &input.hook_statuses,
        &input.jsonl_mtimes,
    );

    // Phase 8: Sort by section (Active/Done/Fail/External) then name
    sort_sessions_by_section(&mut sessions);

    sessions
}

// ── Phase 7.8: Surely at its prompt ──────────────────────────────

/// A waiting session whose agent is surely at its prompt, not in a silence
/// the screen detector reads as waiting: the daemon sees its input box
/// (`SessionInfo::at_prompt`, Claude Code's), or its status hook said
/// `waiting` — the turn's end, for every agent — no earlier than its
/// transcript's last write.
fn mark_at_prompt(
    sessions: &mut [Session],
    daemon_infos: &Option<Vec<SessionInfo>>,
    hook_statuses: &HashMap<String, (SessionStatus, Option<SystemTime>)>,
    jsonl_mtimes: &HashMap<(String, String), SystemTime>,
) {
    for s in sessions.iter_mut() {
        if s.status != SessionStatus::Waiting || !s.is_running {
            s.at_prompt = false;
            continue;
        }
        let boxed = daemon_infos
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .any(|i| i.session_id == s.id && i.at_prompt);
        let hooked = match hook_statuses.get(&s.id) {
            Some((SessionStatus::Waiting, Some(at))) => jsonl_mtimes
                .get(&(s.project.clone(), s.id.clone()))
                .is_none_or(|written| at >= written),
            _ => false,
        };
        s.at_prompt = boxed || hooked;
    }
}

// ── Phase 7.6: Demote rows with no live process ───────────────────

/// How long a `starting` hook status keeps a row ACTIVE on its own. A spawn
/// is recorded (registry entry + "starting" status) before the PTY exists, so
/// the row would otherwise read STASHED for the tick between the two.
pub const SPAWN_GRACE_SECS: u64 = 20;

/// Clear `is_running` for every session no daemon PTY and no live process
/// backs — `SessionSource::Unknown` after the Phase 7 overlay, which is
/// exactly "session file on disk, no daemon entry, no matching PID".
///
/// This is the only phase that can report a session stashed from disk state
/// alone. `detect_session_status` reads a transcript, and a transcript never
/// says whether the process that wrote it is alive: its most idle answer is
/// `Waiting` (at the REPL prompt). A hook status is no better — `starting`
/// and `prompting` are applied with no expiry, so a session killed between
/// those events and its `SessionEnd` stayed ACTIVE across every later launch.
/// Both frontends therefore listed every registered session as running after
/// a restart, with no PTY to attach to.
///
/// A terminal status (`Errored`) is kept — an error is worth reading — but it
/// still loses `is_running`, so the row sorts into Fail instead of Active.
///
/// `daemon_answered` gates the whole phase: with the daemon unreachable there
/// is no liveness evidence to reason from, and `preserve_daemon_only_sessions`
/// is deliberately keeping the previous cycle's running rows.
///
/// A claude the user started outside clash *before* clash launched is
/// demoted too: the wild scan hides pre-launch processes on purpose, so
/// nothing vouches for the row. Stashed is the honest answer — clash can
/// neither attach to nor kill a process it cannot see.
fn demote_unbacked_sessions(
    sessions: &mut [Session],
    daemon_answered: bool,
    hook_statuses: &HashMap<String, (SessionStatus, Option<SystemTime>)>,
    now: SystemTime,
) {
    use crate::domain::entities::SessionSource;

    if !daemon_answered {
        return;
    }
    for session in sessions.iter_mut() {
        if !matches!(session.source, SessionSource::Unknown) {
            continue;
        }
        if !session.is_running && matches!(session.status, SessionStatus::Stashed) {
            continue;
        }
        if spawn_in_flight(&session.id, hook_statuses, now) {
            continue;
        }
        session.is_running = false;
        if !matches!(session.status, SessionStatus::Errored | SessionStatus::Done) {
            session.status = SessionStatus::Stashed;
        }
    }
}

/// True while a `starting` hook status is young enough that the PTY may not
/// exist yet (see [`SPAWN_GRACE_SECS`]).
fn spawn_in_flight(
    id: &str,
    hook_statuses: &HashMap<String, (SessionStatus, Option<SystemTime>)>,
    now: SystemTime,
) -> bool {
    match hook_statuses.get(id) {
        Some((SessionStatus::Starting, Some(mtime))) => now
            .duration_since(*mtime)
            .map(|age| age.as_secs() < SPAWN_GRACE_SECS)
            .unwrap_or(true),
        _ => false,
    }
}

// ── Phase 7.5: Synthesize orphan wild rows ────────────────────────

/// Prefix used for synthetic wild-row session ids. Distinguishable from
/// real Claude session UUIDs (which are hex+hyphen only, never start
/// with the literal `wild-pid-`). Used by `Session::takeover_pid` to
/// refuse takeover on synthetic rows — there's no session id to resume.
pub const SYNTHETIC_WILD_ID_PREFIX: &str = "wild-pid-";

/// Prefix for utility shell-terminal PTYs (the GUI's "new terminal").
/// They share the in-process daemon with Claude sessions but are NOT
/// Claude sessions — the refresh pipeline never admits them to the list.
pub const SHELL_TERMINAL_ID_PREFIX: &str = "shellterm-";

/// For every live wild claude PID that no existing session row claimed,
/// push a synthetic Session keyed by `wild-pid-<pid>`.
///
/// "Claimed" means: any of the wild process's known session ids
/// (fd-derived or argv-derived) appears in `sessions`, OR the process's
/// cwd matches at least one session in `sessions` (Phase 7's dynamic
/// latest-conversation correlation will have associated it). We only
/// emit synthetics for the truly orphaned: bare `claude` invocations
/// in a directory with no on-disk conversation at all — typically the
/// few seconds before a brand-new conversation's JSONL appears.
fn synthesize_orphan_wild_rows(
    sessions: &mut Vec<Session>,
    wild_processes: &[crate::application::wild::WildProcess],
    owned: &HashSet<String>,
) {
    use crate::domain::entities::{SessionSource, SessionStatus};

    if wild_processes.is_empty() {
        return;
    }
    // Snapshot the read-only state up front so the synthesized rows can
    // be pushed into `sessions` inside the same loop.
    let session_ids: HashSet<String> = sessions.iter().map(|s| s.id.clone()).collect();
    // Directories with at least one real conversation — mirrors the
    // cwd/project_path matching in `latest_session_for_cwd`.
    let matchable_dirs: HashSet<String> = sessions
        .iter()
        .filter(|s| !s.is_synthetic_wild() && !owned.contains(&s.id))
        .flat_map(|s| {
            s.cwd
                .clone()
                .into_iter()
                .chain(Some(s.project_path.clone()).filter(|p| !p.is_empty()))
        })
        .collect();

    for w in wild_processes {
        // Already claimed by fd/argv: a session with that id is in the list.
        let claimed_by_id = w.session_ids().any(|id| session_ids.contains(id));
        if claimed_by_id {
            continue;
        }
        // Already claimed by latest-conversation correlation (Phase 7
        // set wild_pid on the most recent conversation in this cwd).
        if let Some(cwd) = w.cwd.as_deref() {
            if matchable_dirs.contains(cwd) {
                continue;
            }
        }
        // Already synthesized in a prior cycle (preserved via merge).
        let synth_id = format!("{}{}", SYNTHETIC_WILD_ID_PREFIX, w.pid);
        if session_ids.contains(&synth_id) {
            continue;
        }

        let project_path = w.cwd.clone().unwrap_or_default();
        let project = std::path::Path::new(&project_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let agent = crate::application::wild::agent_of_command(&w.command).unwrap_or_default();
        sessions.push(Session {
            id: synth_id,
            agent,
            project,
            project_path,
            cwd: w.cwd.clone(),
            name: Some(format!("{} (PID {})", agent.as_str(), w.pid)),
            is_running: true,
            status: SessionStatus::Running,
            source: SessionSource::Wild,
            wild_pid: Some(w.pid),
            ..Default::default()
        });
    }
}

// ── Phase 5.5: Admit wild-only disk sessions ──────────────────────

/// Re-introduce disk sessions that the registry filter dropped, but only
/// when the wild scan can vouch for them. Three evidence sources, in
/// decreasing strength:
///
/// 1. The process holds the session's `.jsonl` open as a file
///    descriptor — basename IS the session id (rare in practice;
///    Claude appends and closes).
/// 2. The session id appears as the value of a `--resume` /
///    `--session-id` argv flag (the common path).
/// 3. Dynamic latest-conversation fallback: a process with no exact id
///    evidence is vouched by its cwd — the most recently modified
///    conversation in that directory is admitted, so the Phase 7
///    overlay can associate the bare `claude` with it. Re-evaluated
///    every refresh, so the association always tracks the latest
///    conversation.
///
/// This is what makes "I started `claude` in another terminal and want
/// to see it in clash" work without the user having to register the
/// session up front.
fn admit_wild_disk_sessions(
    sessions: &mut Vec<Session>,
    disk_sessions: &[Session],
    wild_processes: &[crate::application::wild::WildProcess],
    owned: &HashSet<String>,
) {
    if wild_processes.is_empty() {
        return;
    }
    let mut already: HashSet<String> = sessions.iter().map(|s| s.id.clone()).collect();
    let wild_ids: HashSet<&str> = wild_processes
        .iter()
        .flat_map(|w| w.session_ids())
        .collect();
    for s in disk_sessions {
        if !already.contains(&s.id) && wild_ids.contains(s.id.as_str()) {
            already.insert(s.id.clone());
            sessions.push(s.clone());
        }
    }

    // 3. Latest-conversation fallback for processes with no id evidence.
    for w in wild_processes {
        if w.session_ids().any(|id| already.contains(id)) {
            continue;
        }
        let Some(cwd) = w.cwd.as_deref() else {
            continue;
        };
        // Already associable: some admitted/registered session matches
        // this cwd, so Phase 7 will correlate without our help.
        if crate::application::wild::latest_session_for_cwd(sessions, cwd, owned).is_some() {
            continue;
        }
        if let Some(id) =
            crate::application::wild::latest_session_for_cwd(disk_sessions, cwd, owned)
                .filter(|id| !already.contains(*id))
        {
            if let Some(disk) = disk_sessions.iter().find(|s| s.id == id) {
                let mut admitted = disk.clone();
                // Stamp the process cwd so the Phase 7 cwd correlation
                // (and DaemonAttach cwd resolution) see it directly.
                admitted.cwd = Some(cwd.to_string());
                already.insert(admitted.id.clone());
                sessions.push(admitted);
            }
        }
    }
}

/// Every id a live clash PTY answers to: the PTY's own id and, through the
/// registry, every conversation its entry has been through.
fn daemon_owned_ids(
    registry: &HashMap<String, ClashSession>,
    daemon_infos: &Option<Vec<SessionInfo>>,
) -> HashSet<String> {
    let aliases = registry_alias_map(registry);
    let live: Vec<&str> = daemon_infos
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|i| i.is_alive)
        .map(|i| i.session_id.as_str())
        .collect();
    let keys: HashSet<&str> = live
        .iter()
        .filter_map(|id| aliases.get(id).copied())
        .collect();
    live.iter()
        .copied()
        .chain(
            aliases
                .iter()
                .filter(|(_, key)| keys.contains(*key))
                .map(|(id, _)| *id),
        )
        .map(str::to_string)
        .collect()
}

// ── Phase 5.75: One row per registry entry ────────────────────────

/// Every id a registry entry answers to, mapped to that entry's key.
///
/// An entry accumulates ids: its key is the current conversation, and
/// `previous_ids` holds the ones it has been through (`/clear` re-keys the
/// entry and pushes the old key; `record_resumed_conversation` moves
/// `claude_session_id` forward and pushes the id that was resumed). Any of
/// them can still name a row — a transcript stays on disk after the
/// conversation forks away from it, and a live PTY keeps answering to the id
/// it was spawned with.
///
/// Current ids are claimed before lineage ids so the map is deterministic: an
/// id that *is* some entry's key or current conversation belongs to that
/// entry, never to another entry that merely used to hold it.
fn registry_alias_map(registry: &HashMap<String, ClashSession>) -> HashMap<&str, &str> {
    let mut out: HashMap<&str, &str> = HashMap::with_capacity(registry.len() * 2);
    for (key, entry) in registry {
        out.insert(key.as_str(), key.as_str());
        if !entry.claude_session_id.is_empty() {
            out.insert(entry.claude_session_id.as_str(), key.as_str());
        }
    }
    for (key, entry) in registry {
        for prev in &entry.previous_ids {
            if !prev.is_empty() {
                out.entry(prev.as_str()).or_insert(key.as_str());
            }
        }
    }
    out
}

/// The entry's current conversation: `claude_session_id`, else the key.
fn current_conversation<'a>(key: &'a str, entry: &'a ClashSession) -> &'a str {
    if entry.claude_session_id.is_empty() {
        key
    } else {
        entry.claude_session_id.as_str()
    }
}

/// Collapse every group of rows that resolve to the same registry entry into
/// one row — the entry *is* the session, whatever its conversation is called
/// today.
///
/// The surviving row keeps **the id the daemon owns**, not the current
/// conversation id, and that direction is load-bearing: a live PTY is
/// registered under the id it was spawned with, and the row id is the handle
/// every caller uses against it — attach, input, resize, stash, kill, and the
/// GUI's persisted pane and ownership lists. Re-keying a live row to the new
/// conversation would make `open_session` find no PTY and resume a *second*
/// claude on the same conversation. The current conversation id only has to
/// be right for a resume, and `resolve_latest_conversation` derives it there.
///
/// Content is taken from the current conversation's row instead: after a
/// `/clear` the survivor was enriched from the abandoned transcript, so its
/// summary and mtime describe work the session has moved on from.
fn collapse_registry_aliases(
    sessions: &mut Vec<Session>,
    registry: &HashMap<String, ClashSession>,
    daemon_infos: &Option<Vec<SessionInfo>>,
    previous: &[Session],
) {
    if registry.is_empty() {
        return;
    }
    let aliases = registry_alias_map(registry);

    // Group row indices by entry key, in list order. Rows with no registry
    // entry (wild claudes) are never grouped.
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut keys: Vec<&str> = Vec::new();
    let mut group_of: HashMap<&str, usize> = HashMap::new();
    for (i, s) in sessions.iter().enumerate() {
        let Some(key) = aliases.get(s.id.as_str()).copied() else {
            continue;
        };
        match group_of.get(key) {
            Some(&g) => groups[g].push(i),
            None => {
                group_of.insert(key, groups.len());
                keys.push(key);
                groups.push(vec![i]);
            }
        }
    }
    // The entry's name is the one `registry::rename` writes. A row known by a
    // lineage id (the live PTY after a `/clear`) carries the daemon's
    // spawn-time name instead, and the survivor below keeps its own name.
    for (g, group) in groups.iter().enumerate() {
        if let Some(entry) = registry.get(keys[g]).filter(|e| !e.name.is_empty()) {
            for &i in group {
                sessions[i].name = Some(entry.name.clone());
            }
        }
    }
    if groups.iter().all(|g| g.len() < 2) {
        return;
    }

    let alive: HashSet<&str> = daemon_infos
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|i| i.is_alive)
        .map(|i| i.session_id.as_str())
        .collect();
    let known_to_daemon: HashSet<&str> = daemon_infos
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|i| i.session_id.as_str())
        .collect();
    // A row that was running last cycle keeps its id until the daemon says
    // otherwise: a cycle without daemon evidence would otherwise flip it to
    // the current conversation and back, and the GUI moves ownership on each
    // flip — stranding the real row under UNASSIGNED.
    let was_running: HashSet<&str> = previous
        .iter()
        .filter(|s| s.is_running)
        .map(|s| s.id.as_str())
        .collect();

    let mut drop: Vec<usize> = Vec::new();
    for (g, group) in groups.iter().enumerate() {
        if group.len() < 2 {
            continue;
        }
        let key = keys[g];
        let current = registry
            .get(key)
            .map(|e| current_conversation(key, e))
            .unwrap_or(key);
        // Attachability first, then the conversation a resume would reach.
        let rank = |id: &str| -> u8 {
            if alive.contains(id) {
                4
            } else if known_to_daemon.contains(id) {
                3
            } else if was_running.contains(id) {
                2
            } else if id == current {
                1
            } else {
                0
            }
        };
        let mut survivor = group[0];
        for &i in &group[1..] {
            if rank(&sessions[i].id) > rank(&sessions[survivor].id) {
                survivor = i;
            }
        }
        let content = group
            .iter()
            .copied()
            .find(|&i| sessions[i].id == current)
            .unwrap_or(survivor);
        if content != survivor {
            let from = sessions[content].clone();
            adopt_conversation_content(&mut sessions[survivor], &from);
        }
        drop.extend(group.iter().copied().filter(|&i| i != survivor));
    }

    if drop.is_empty() {
        return;
    }
    let dropped: HashSet<usize> = drop.into_iter().collect();
    let mut i = 0;
    sessions.retain(|_| {
        let keep = !dropped.contains(&i);
        i += 1;
        keep
    });
}

/// Move the current conversation's content onto the row that survives the
/// collapse. Identity, liveness and the user's own labels stay with the
/// survivor; everything that describes *the conversation* comes from the row
/// that actually read it.
fn adopt_conversation_content(survivor: &mut Session, from: &Session) {
    survivor.summary = from.summary.clone();
    survivor.first_prompt = from.first_prompt.clone();
    survivor.last_modified = from.last_modified.clone();
    survivor.has_subagents = from.has_subagents;
    survivor.subagent_count = from.subagent_count;
    survivor.limit = from.limit.clone();
    if !from.git_branch.is_empty() {
        survivor.git_branch = from.git_branch.clone();
    }
    if survivor.project.is_empty() {
        survivor.project = from.project.clone();
    }
    if survivor.project_path.is_empty() {
        survivor.project_path = from.project_path.clone();
    }
    if survivor.name.is_none() {
        survivor.name = from.name.clone();
    }
    if survivor.worktree.is_none() {
        survivor.worktree = from.worktree.clone();
    }
}

// ── Phase 7: Source precedence overlay ────────────────────────────

/// Compute and write `Session.source` for every session in `sessions`.
///
/// Pure — invokes the (also pure) `correlate_wild_to_sessions` against
/// the current session list and applies the precedence rule
/// `Daemon > External > Wild > Unknown`.
fn overlay_session_source(
    sessions: &mut [Session],
    daemon_infos: &Option<Vec<SessionInfo>>,
    wild_processes: &[crate::application::wild::WildProcess],
    externally_opened: &HashSet<String>,
    owned: &HashSet<String>,
) {
    use crate::domain::entities::SessionSource;

    let daemon_ids: HashSet<&str> = daemon_infos
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|info| info.session_id.as_str())
        .collect();

    let wild_pids =
        crate::application::wild::correlate_wild_to_sessions(wild_processes, sessions, owned);

    for session in sessions.iter_mut() {
        let wild_pid = wild_pids.get(&session.id).copied();
        // Daemon dominance: a daemon-managed session stays Daemon even when
        // the user has opened it in an external pane/tab. The "opened in a
        // tab" state is tracked separately (`externally_opened`) and drives
        // only the ⊞ row prefix in the view — it must NOT pull the row into
        // the EXTERNAL section or offer takeover, which is what a
        // `SessionSource::External` badge would do. `External` here is
        // reserved for non-daemon wild claudes the user opened externally.
        session.source = if daemon_ids.contains(session.id.as_str()) {
            SessionSource::Daemon
        } else if externally_opened.contains(&session.id) && wild_pid.is_some() {
            SessionSource::External
        } else if wild_pid.is_some() {
            SessionSource::Wild
        } else {
            SessionSource::Unknown
        };
        // Carry the matching pid alongside source so the takeover
        // confirm and kill effect don't have to re-correlate.
        session.wild_pid = match session.source {
            SessionSource::Wild | SessionSource::External => wild_pid,
            _ => None,
        };
    }
}

// ── Phase 1: Registry filtering ──────────────────────────────────

/// Filter disk sessions to only those in the clash registry, and overlay
/// registry fields (name, cwd, source_branch).
fn filter_by_registry(
    disk_sessions: &[Session],
    registry: &HashMap<String, ClashSession>,
) -> Vec<Session> {
    use crate::application::registry::find_entry;

    if registry.is_empty() {
        // Empty registry = no clash sessions yet; show nothing from disk
        return Vec::new();
    }

    let mut result: Vec<Session> = disk_sessions
        .iter()
        .filter(|s| find_entry(registry, &s.id).is_some())
        .cloned()
        .collect();

    // Overlay registry fields onto matching sessions
    for session in &mut result {
        if let Some((_, entry)) = find_entry(registry, &session.id) {
            if !entry.name.is_empty() {
                session.name = Some(entry.name.clone());
            }
            if !entry.cwd.is_empty() {
                session.cwd = Some(entry.cwd.clone());
                // A Hermes session created by title records no cwd in its
                // store; the registry knows where clash started it.
                if session.project_path.is_empty() {
                    session.project_path = entry.cwd.clone();
                }
            }
            if entry.source_branch.is_some() {
                session.source_branch = entry.source_branch.clone();
            }
        }
    }

    result
}

// ── Phase 2: Merge with previous ─────────────────────────────────

/// For sessions that existed in the previous cycle, preserve their in-memory
/// status and is_running. Disk-based status detection is only a baseline for
/// NEW sessions — hooks and daemon overlays are the authoritative sources.
fn merge_with_previous(sessions: &mut [Session], previous: &[Session]) {
    let old_by_id: HashMap<&str, &Session> = previous.iter().map(|s| (s.id.as_str(), s)).collect();

    for session in sessions.iter_mut() {
        if let Some(old) = old_by_id.get(session.id.as_str()) {
            session.is_running = old.is_running;
            session.status = old.status;
            // Preserve daemon-assigned name
            if session.name.is_none() && old.name.is_some() {
                session.name = old.name.clone();
            }
        }
    }
}

// ── Phase 3: Hook status overlay ─────────────────────────────────

/// Apply hook-derived statuses. Hooks provide authoritative signals for:
/// - `prompting`: from PermissionRequest event
/// - `starting`: from SessionStart event
/// - `idle`: from SessionEnd event (only if hook file is newer than JSONL)
///
/// None of these is evidence that the process still lives — a status file is
/// only ever as current as the last event that fired, and a killed session
/// fires nothing. Liveness is settled later, by `demote_unbacked_sessions`.
fn overlay_hook_statuses(
    sessions: &mut [Session],
    hook_statuses: &HashMap<String, (SessionStatus, Option<SystemTime>)>,
    jsonl_mtimes: &HashMap<(String, String), SystemTime>,
) {
    for session in sessions.iter_mut() {
        if let Some((hook_status, hook_mtime)) = hook_statuses.get(&session.id) {
            match hook_status {
                SessionStatus::Prompting => {
                    session.status = SessionStatus::Prompting;
                    session.is_running = true;
                }
                SessionStatus::Starting => {
                    session.status = SessionStatus::Starting;
                    session.is_running = true;
                }
                SessionStatus::Stashed => {
                    let jsonl_mtime =
                        jsonl_mtimes.get(&(session.project.clone(), session.id.clone()));
                    let hook_is_fresher = match (hook_mtime, jsonl_mtime) {
                        (Some(h), Some(j)) => h >= j,
                        (Some(_), None) => true,
                        _ => false,
                    };
                    if hook_is_fresher {
                        session.status = SessionStatus::Stashed;
                        session.is_running = false;
                    }
                }
                // Waiting/Thinking/Running: defer to daemon screen detection
                _ => {}
            }
        }
    }
}

// ── Phase 4: Daemon status overlay ───────────────────────────────

/// Overlay daemon-reported statuses onto sessions, and add daemon-only sessions.
///
/// If `daemon_infos` is `None` (daemon unreachable), preserve running
/// daemon-only sessions from `previous_sessions` to prevent flickering.
fn overlay_daemon_sessions(
    sessions: &mut Vec<Session>,
    daemon_infos: &Option<Vec<SessionInfo>>,
    hook_statuses: &HashMap<String, (SessionStatus, Option<SystemTime>)>,
    registry: &HashMap<String, ClashSession>,
    disk_by_id: &HashMap<&str, &Session>,
    previous_sessions: &[Session],
    now: SystemTime,
) {
    let infos = match daemon_infos {
        Some(infos) if !infos.is_empty() => infos,
        None => {
            // Daemon unreachable — always preserve running daemon-only sessions.
            preserve_daemon_only_sessions(sessions, previous_sessions, hook_statuses);
            return;
        }
        Some(_) => {
            // Empty list — preserve only if previous had running daemon-only
            // sessions (suspicious hiccup). If no previous running sessions
            // existed, this is a genuine "all stopped" response.
            let current_ids: HashSet<String> = sessions.iter().map(|s| s.id.clone()).collect();
            if previous_sessions
                .iter()
                .any(|s| s.is_running && !current_ids.contains(&s.id))
            {
                preserve_daemon_only_sessions(sessions, previous_sessions, hook_statuses);
            }
            return;
        }
    };

    let mut claimed_indices = HashSet::new();

    let now_secs = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    for info in infos {
        // Utility shell terminals ride the same daemon but are not
        // Claude sessions — never admit them to the session list.
        if info.session_id.starts_with(SHELL_TERMINAL_ID_PREFIX) {
            continue;
        }
        // Hook-idle is trusted while the PTY is dead, and for a short
        // grace window while it is alive (stash kill in flight — the
        // daemon may still list the dying session for a tick). A STALE
        // idle file must not outrank a live PTY: after a stash → resume
        // where no lifecycle hook has fired yet (hooks missing for the
        // project, /clear, write race), the session would otherwise show
        // STASHED forever despite running.
        let hook_says_idle = hook_statuses
            .get(&info.session_id)
            .is_some_and(|(s, mtime)| {
                matches!(s, SessionStatus::Stashed)
                    && (!info.is_alive
                        || mtime.is_some_and(|m| {
                            now.duration_since(m)
                                .map(|d| d.as_secs() < HOOK_IDLE_GRACE_SECS)
                                .unwrap_or(true)
                        }))
            });

        let mut status = info
            .status
            .parse::<SessionStatus>()
            .unwrap_or(SessionStatus::Stashed);

        // If the process died shortly after creation, mark as errored
        // (not a stash/drop — hook would have said idle).
        if !hook_says_idle && !info.is_alive && matches!(status, SessionStatus::Stashed) {
            let age_secs = now_secs.saturating_sub(info.created_at);
            if age_secs < 120 {
                status = SessionStatus::Errored;
            }
        }

        let is_running = !matches!(status, SessionStatus::Stashed);
        let spawned_at = if info.is_alive {
            info.created_at as i64 * 1000
        } else {
            0
        };

        // Try to match by ID first
        let matched_by_id = sessions.iter().position(|s| s.id == info.session_id);

        if let Some(idx) = matched_by_id {
            let existing = &mut sessions[idx];
            if !holds_against_daemon(existing.status, status, hook_says_idle, info) {
                existing.status = status;
                existing.is_running = is_running;
                existing.background = background_of(status, info);
            }
            if existing.name.is_none() && info.name.is_some() {
                existing.name = info.name.clone();
            }
            existing.spawned_at = spawned_at;
            claimed_indices.insert(idx);
        } else if info.name.is_some() && !info.cwd.is_empty() {
            // Don't re-add intentionally killed or dead sessions
            if hook_says_idle || !info.is_alive {
                continue;
            }

            // Try to match by CWD (unnamed disk session in same directory)
            let daemon_cwd = info.cwd.trim_end_matches('/');
            let matched_by_cwd = sessions.iter().enumerate().find_map(|(idx, s)| {
                let disk_path = s.project_path.trim_end_matches('/');
                if disk_path == daemon_cwd && s.name.is_none() && !claimed_indices.contains(&idx) {
                    Some(idx)
                } else {
                    None
                }
            });

            if let Some(idx) = matched_by_cwd {
                let existing = &mut sessions[idx];
                if !holds_against_daemon(existing.status, status, hook_says_idle, info) {
                    existing.status = status;
                    existing.is_running = is_running;
                    existing.background = background_of(status, info);
                }
                existing.name = info.name.clone();
                existing.spawned_at = spawned_at;
                claimed_indices.insert(idx);
            } else {
                // Daemon-only session — create from daemon info, enriched with disk data
                let mut new_session =
                    session_from_daemon_info(info, String::new(), status, is_running, registry);
                // Enrich with disk metadata if available
                if let Some(disk) = disk_by_id.get(info.session_id.as_str()) {
                    enrich_from_disk(&mut new_session, disk);
                }
                sessions.push(new_session);
            }
        } else {
            // No name or no CWD — don't add dead/idle-hooked sessions
            if hook_says_idle || !info.is_alive {
                continue;
            }

            let summary = if !info.cwd.is_empty() {
                format!("New session in {}", info.cwd)
            } else {
                let clients_info = if info.attached_clients > 0 {
                    format!("{} attached", info.attached_clients)
                } else {
                    "detached".to_string()
                };
                format!("PID {} | {}", info.pid, clients_info)
            };
            let mut new_session =
                session_from_daemon_info(info, summary, status, is_running, registry);
            if let Some(disk) = disk_by_id.get(info.session_id.as_str()) {
                enrich_from_disk(&mut new_session, disk);
            }
            sessions.push(new_session);
        }
    }
}

/// Preserve daemon-only running sessions from the previous cycle when the
/// daemon is unreachable. A session is "daemon-only" if it was running in the
/// previous cycle but doesn't appear in the current disk-loaded list.
///
/// Two kinds of row are deliberately *not* preserved, because preserving one
/// is permanent: it lands back in `previous` as running, which satisfies this
/// condition again on the next cycle, forever.
fn preserve_daemon_only_sessions(
    sessions: &mut Vec<Session>,
    previous: &[Session],
    hook_statuses: &HashMap<String, (SessionStatus, Option<SystemTime>)>,
) {
    use crate::domain::entities::SessionSource;

    let current_ids: HashSet<String> = sessions.iter().map(|s| s.id.clone()).collect();
    for old in previous {
        if !old.is_running || current_ids.contains(&old.id) {
            continue;
        }
        // A wild row is not the daemon's to preserve. Phases 5.5/7.5 re-admit
        // it from the live scan on every cycle, so a row the scan no longer
        // vouches for has no process left behind it — and preserving it also
        // strips its Wild badge (Phase 7 finds no pid), moving a dead
        // terminal claude into the ACTIVE section as a session clash cannot
        // attach to, kill, or ever get rid of.
        if matches!(old.source, SessionSource::Wild) || old.is_synthetic_wild() {
            continue;
        }
        // SessionEnd fired: the session is over. Preserving it would freeze
        // that stale status too — Phase 3's hook overlay has already run by
        // the time this row is pushed.
        if matches!(
            hook_statuses.get(&old.id),
            Some((SessionStatus::Stashed, _))
        ) {
            continue;
        }
        sessions.push(old.clone());
    }
}

/// Enrich a daemon-only session with metadata from a disk-backed session.
fn enrich_from_disk(session: &mut Session, disk: &Session) {
    if session.summary.is_empty() && !disk.summary.is_empty() {
        session.summary = disk.summary.clone();
    }
    if session.git_branch.is_empty() && !disk.git_branch.is_empty() {
        session.git_branch = disk.git_branch.clone();
    }
    if session.first_prompt.is_empty() && !disk.first_prompt.is_empty() {
        session.first_prompt = disk.first_prompt.clone();
    }
    if disk.has_subagents {
        session.has_subagents = true;
    }
    if session.subagent_count == 0 && disk.subagent_count > 0 {
        session.subagent_count = disk.subagent_count;
    }
    if session.project.is_empty() && !disk.project.is_empty() {
        session.project = disk.project.clone();
    }
    if session.project_path.is_empty() && !disk.project_path.is_empty() {
        session.project_path = disk.project_path.clone();
    }
    if session.last_modified.is_empty() && !disk.last_modified.is_empty() {
        session.last_modified = disk.last_modified.clone();
    }
    if session.worktree.is_none() && disk.worktree.is_some() {
        session.worktree = disk.worktree.clone();
    }
    if session.worktree_project.is_none() && disk.worktree_project.is_some() {
        session.worktree_project = disk.worktree_project.clone();
    }
}

// ── Phase 5: Registry-only sessions ──────────────────────────────

/// How long a registry entry with no transcript, no daemon PTY and no live
/// process is still listed. Covers spawn-in-flight and a session created
/// seconds ago; past it, a row with nothing behind it is not a session.
pub const REGISTRY_ONLY_GRACE_SECS: i64 = 300;

/// Does anything besides the registry itself vouch for a transcript-less
/// entry?
///
/// Claude writes a conversation's transcript on the first message, so an
/// entry with no transcript **anywhere** on disk (Phase 1 matches by id, not
/// by path, so a worktree or a moved cwd does not hide one) has never been
/// messaged. It is therefore either brand new, or a session that died empty
/// — and the registry keeps the entry either way, since that is what makes a
/// session resumable. Only external evidence separates the two: a live
/// `claude` the daemon does not own, or the entry's own age.
///
/// Without this the row was permanent, and Claude Code's 30-day transcript
/// cleanup turns *every* older entry into one: a STASHED row (UNASSIGNED
/// too, since no workspace claims it) for a conversation that no longer
/// exists, which resumes into a blank session instead of the work it names.
fn registry_only_is_vouched_for(
    key: &str,
    entry: &ClashSession,
    wild: &[crate::application::wild::WildProcess],
    now: SystemTime,
) -> bool {
    // A live claude the daemon does not own: clash restarted under it, or
    // the user resumed it in a terminal. Exact id first, then the cwd — a
    // bare `claude` carries no id in argv.
    let cwd = entry.cwd.trim_end_matches('/');
    let vouched = wild.iter().any(|w| {
        w.session_ids()
            .any(|id| id == key || id == entry.claude_session_id)
            || (!cwd.is_empty()
                && w.cwd
                    .as_deref()
                    .is_some_and(|c| c.trim_end_matches('/') == cwd))
    });
    if vouched {
        return true;
    }
    // Freshly registered: the spawn may still be in flight, and Claude
    // writes nothing until the first message lands.
    let Ok(created) = chrono::DateTime::parse_from_rfc3339(&entry.created_at) else {
        // No parseable creation time (hand-edited, or predating the field):
        // nothing behind the row and no age to defend it.
        return false;
    };
    let now_secs = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // Negative age (clock skew) counts as fresh — never hide a session that
    // claims to have just been created.
    now_secs - created.timestamp() < REGISTRY_ONLY_GRACE_SECS
}

/// Add sessions that exist in the registry but have no disk or daemon
/// presence — a session created and quit before Claude wrote anything, or
/// one whose claude is alive outside the daemon. Entries nothing vouches for
/// are skipped: see [`registry_only_is_vouched_for`].
fn add_registry_only_sessions(
    sessions: &mut Vec<Session>,
    registry: &HashMap<String, ClashSession>,
    hook_statuses: &HashMap<String, (SessionStatus, Option<std::time::SystemTime>)>,
    wild: &[crate::application::wild::WildProcess],
    now: SystemTime,
) {
    let existing_ids: std::collections::HashSet<String> =
        sessions.iter().map(|s| s.id.clone()).collect();

    for (id, entry) in registry {
        if existing_ids.contains(id.as_str()) {
            continue;
        }
        if !registry_only_is_vouched_for(id, entry, wild, now) {
            continue;
        }

        let status = hook_statuses
            .get(id.as_str())
            .map(|(s, _)| *s)
            .unwrap_or(SessionStatus::Stashed);
        let is_running = !matches!(
            status,
            SessionStatus::Stashed | SessionStatus::Done | SessionStatus::Errored
        );

        sessions.push(Session {
            id: id.clone(),
            name: Some(entry.name.clone()),
            cwd: Some(entry.cwd.clone()),
            source_branch: entry.source_branch.clone(),
            status,
            is_running,
            ..Default::default()
        });
    }
}

// ── Phase 5.8: Agent of registered rows ─────────────────────────

fn stamp_registered_agents(sessions: &mut [Session], registry: &HashMap<String, ClashSession>) {
    for s in sessions.iter_mut() {
        if let Some(agent) = crate::application::registry::registered_agent(registry, &s.id) {
            s.agent = agent;
        }
        s.workflow_item = crate::application::registry::registered_workflow_item(registry, &s.id);
        s.keeper = crate::application::registry::registered_keeper(registry, &s.id);
        s.started_by = crate::application::registry::registered_started_by(registry, &s.id);
        s.team = crate::application::registry::registered_team(registry, &s.id);
        s.preset_name = crate::application::registry::registered_preset(registry, &s.id);
        s.registered = crate::application::registry::find_entry(registry, &s.id).is_some();
    }
}

// ── Phase 7.7: Teammates of running leads ────────────────────────

fn stamp_teammates(
    sessions: &mut [Session],
    registry: &HashMap<String, ClashSession>,
    configs: &[crate::application::teams::TeamConfig],
    runs: &[crate::application::team_run::TeamRun],
) {
    let members: HashMap<String, u32> = runs
        .iter()
        .map(|r| {
            (
                r.id.clone(),
                crate::application::team_run::running_members(r, sessions),
            )
        })
        .collect();
    for s in sessions.iter_mut() {
        s.team_resumes = members.contains_key(&s.id);
        s.teammates = if !s.is_running {
            0
        } else if let Some(n) = members.get(&s.id) {
            *n
        } else if !configs.is_empty() {
            crate::application::teams::live_teammates(
                crate::application::teams::config_for(configs, registry, &s.id),
                true,
            )
        } else {
            0
        };
    }
}

// ── Phase 6: Name resolution ─────────────────────────────────────

/// Resolve session names from daemon infos and saved disk names.
/// Single pass — no second daemon IPC call.
fn resolve_names(
    sessions: &mut [Session],
    daemon_infos: &Option<Vec<SessionInfo>>,
    saved_names: &HashMap<String, String>,
) {
    // A name the user saved for this very id comes first, then the name the
    // daemon spawned the same id with. Both match by id only: two sessions
    // in one folder are different sessions.
    for session in sessions.iter_mut() {
        if session.name.is_none() {
            session.name = saved_names.get(&session.id).cloned();
        }
    }
    let Some(infos) = daemon_infos else {
        return;
    };
    for info in infos {
        if info.session_id.starts_with(SHELL_TERMINAL_ID_PREFIX) {
            continue; // a shell's name must never label an agent session
        }
        let Some(daemon_name) = &info.name else {
            continue;
        };
        for session in sessions.iter_mut() {
            if session.name.is_none() && session.id == info.session_id {
                session.name = Some(daemon_name.clone());
            }
        }
    }
}

// ── Merge-based refresh ──────────────────────────────────────────

/// Sort sessions by display section (Active/Done/Fail/External) then alphabetically by name.
///
/// `display_section` (not `status.section`) so wild/external rows always
/// land in the External bucket at the bottom regardless of their lifecycle
/// status — keeping non-clash-managed claude out of the global UI mix.
pub fn sort_sessions_by_section(sessions: &mut [Session]) {
    sessions.sort_by(|a, b| {
        let name_key = |s: &Session| s.name.clone().unwrap_or_else(|| s.id.clone());
        a.display_section()
            .cmp(&b.display_section())
            .then_with(|| name_key(a).to_lowercase().cmp(&name_key(b).to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// Merge incoming sessions into the existing list in-place.
///
/// - Sessions present in both lists are replaced (incoming wins), but the
///   existing `name` is preserved when the incoming name is `None`.
/// - Sessions in `existing` but absent from `incoming` have their
///   `missing_streaks` counter incremented; they are removed once the
///   counter exceeds `MISSING_STREAK_THRESHOLD`.
/// - New sessions from `incoming` are appended unless their ID appears in
///   `recently_removed` (prevents zombies after drop/kill).
/// - The list is re-sorted only when something changed.
///
/// Returns `true` if the session list was modified (addition, removal, or
/// any field change detected via `PartialEq`).
pub fn merge_sessions(
    existing: &mut Vec<Session>,
    incoming: Vec<Session>,
    missing_streaks: &mut HashMap<String, u8>,
    recently_removed: &HashSet<String>,
) -> bool {
    let mut changed = false;

    // Build owned map of incoming sessions, consuming the vec
    let mut incoming_by_id: HashMap<String, Session> =
        incoming.into_iter().map(|s| (s.id.clone(), s)).collect();

    // Update existing sessions
    for session in existing.iter_mut() {
        if let Some(mut inc) = incoming_by_id.remove(&session.id) {
            // Preserve name if incoming doesn't have one
            if inc.name.is_none() && session.name.is_some() {
                inc.name = session.name.clone();
            }
            // Preserve visible fields when incoming has empty values —
            // prevents flickering when a refresh cycle produces incomplete data.
            if inc.source_branch.is_none() && session.source_branch.is_some() {
                inc.source_branch = session.source_branch.clone();
            }
            if inc.git_branch.is_empty() && !session.git_branch.is_empty() {
                inc.git_branch = session.git_branch.clone();
            }
            if inc.worktree.is_none() && session.worktree.is_some() {
                inc.worktree = session.worktree.clone();
            }
            if inc.worktree_project.is_none() && session.worktree_project.is_some() {
                inc.worktree_project = session.worktree_project.clone();
            }
            if inc.summary.is_empty() && !session.summary.is_empty() {
                inc.summary = session.summary.clone();
            }
            if *session != inc {
                changed = true;
                *session = inc;
            }
            // Reset streak — session is present
            missing_streaks.remove(&session.id);
        } else {
            // Session not in incoming — increment streak
            let streak = missing_streaks.entry(session.id.clone()).or_insert(0);
            *streak += 1;
        }
    }

    // Remove sessions that have exceeded the threshold
    let len_before = existing.len();
    existing.retain(|s| {
        let streak = missing_streaks.get(&s.id).copied().unwrap_or(0);
        streak <= MISSING_STREAK_THRESHOLD
    });
    if existing.len() != len_before {
        changed = true;
        // Clean up streaks for removed sessions
        missing_streaks.retain(|id, _| existing.iter().any(|s| s.id == *id));
    }

    // Add new sessions (not in existing, not recently removed)
    for (_id, session) in incoming_by_id {
        if !recently_removed.contains(&session.id) {
            existing.push(session);
            changed = true;
        }
    }

    // Re-sort only when something changed
    if changed {
        sort_sessions_by_section(existing);
    }

    changed
}

/// Returns `true` if the two session lists differ (using derived `PartialEq`).
///
/// For callers holding two snapshots. `merge_sessions` reports its own
/// changes inline; the TUI's delta subagent reload compares before/after
/// lists with this.
pub fn sessions_changed(old: &[Session], new: &[Session]) -> bool {
    old != new
}

// ── Helpers ──────────────────────────────────────────────────────

/// Returns `true` if the `existing` status should NOT be overridden by `new`.
///
/// Priority rules:
/// - Prompting (hook-derived) > Waiting/Stashed (daemon-derived)
/// - Stashed (intentional) cannot be overridden to Errored
/// - Hook-idle blocks any non-idle daemon override
pub fn is_status_dominated(
    existing: SessionStatus,
    new: SessionStatus,
    hook_says_idle: bool,
) -> bool {
    // Prompting is authoritative (from hook PermissionRequest event)
    (matches!(existing, SessionStatus::Prompting)
        && matches!(new, SessionStatus::Waiting | SessionStatus::Stashed))
    // Stashed cannot become Errored (intentional stop, not a crash)
    || (matches!(existing, SessionStatus::Stashed) && matches!(new, SessionStatus::Errored))
    // Hook-idle blocks daemon from overriding to any non-idle status
    || (hook_says_idle && !matches!(new, SessionStatus::Stashed))
}

/// [`is_status_dominated`], except that a hook's `Prompting` gives way once
/// the daemon sees the agent's input box (`SessionInfo::at_prompt`): a
/// question refused or dismissed fires no hook, so the status file would say
/// `prompting` until the next prompt, which nothing could then send.
fn holds_against_daemon(
    existing: SessionStatus,
    new: SessionStatus,
    hook_says_idle: bool,
    info: &SessionInfo,
) -> bool {
    let answered =
        existing == SessionStatus::Prompting && new == SessionStatus::Waiting && info.at_prompt;
    !answered && is_status_dominated(existing, new, hook_says_idle)
}

/// What still runs behind a session the daemon reports: only a session
/// waiting at its prompt has any.
fn background_of(status: SessionStatus, info: &SessionInfo) -> Background {
    if status == SessionStatus::Waiting {
        info.background
    } else {
        Background::default()
    }
}

/// Build a `Session` from daemon `SessionInfo` for sessions with no disk file.
/// Takes registry as parameter instead of loading from disk (eliminates hidden IO).
fn session_from_daemon_info(
    info: &SessionInfo,
    summary: String,
    status: SessionStatus,
    is_running: bool,
    registry: &HashMap<String, ClashSession>,
) -> Session {
    let registry_entry =
        crate::application::registry::find_entry(registry, &info.session_id).map(|(_, e)| e);
    let cwd = if info.cwd.is_empty() {
        registry_entry
            .map(|e| e.cwd.clone())
            .filter(|c| !c.is_empty())
    } else {
        Some(info.cwd.clone())
    };
    // The registry is the source of truth for names — `rename` writes there,
    // but the daemon only learns a name at spawn time and never hears about a
    // later rename. Prefer the registry name (falling back to the daemon's
    // spawn-time name) so a rename sticks even for daemon-only sessions that
    // have no disk transcript yet.
    let name = registry_entry
        .map(|e| e.name.clone())
        .filter(|n| !n.is_empty())
        .or_else(|| info.name.clone());
    Session {
        id: info.session_id.clone(),
        project: path_last_component(&info.cwd).to_string(),
        project_path: info.cwd.clone(),
        summary,
        is_running,
        status,
        background: background_of(status, info),
        name,
        cwd,
        spawned_at: if info.is_alive {
            info.created_at as i64 * 1000
        } else {
            0
        },
        ..Default::default()
    }
}

/// Extract the last component of a path string (e.g., "/foo/bar" → "bar").
fn path_last_component(path: &str) -> &str {
    std::path::Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
}

// ── Tests ────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_session_is_surely_at_its_prompt_by_its_box_or_its_hook() {
        let t = |secs| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
        let row = |id: &str| Session {
            id: id.into(),
            project: "p".into(),
            status: SessionStatus::Waiting,
            is_running: true,
            ..Default::default()
        };
        let mut sessions = vec![row("boxed"), row("hooked"), row("stale"), row("silent")];
        sessions.push(Session {
            status: SessionStatus::Thinking,
            ..row("working")
        });
        let infos = Some(vec![SessionInfo {
            session_id: "boxed".into(),
            at_prompt: true,
            ..Default::default()
        }]);
        let hooks: HashMap<String, (SessionStatus, Option<SystemTime>)> = [
            ("hooked".to_string(), (SessionStatus::Waiting, Some(t(20)))),
            // The transcript moved after the hook: the agent went on working.
            ("stale".to_string(), (SessionStatus::Waiting, Some(t(10)))),
            ("working".to_string(), (SessionStatus::Waiting, Some(t(20)))),
        ]
        .into_iter()
        .collect();
        let mtimes: HashMap<(String, String), SystemTime> = [
            (("p".to_string(), "hooked".to_string()), t(15)),
            (("p".to_string(), "stale".to_string()), t(15)),
        ]
        .into_iter()
        .collect();
        mark_at_prompt(&mut sessions, &infos, &hooks, &mtimes);
        let sure: Vec<&str> = sessions
            .iter()
            .filter(|s| s.at_prompt)
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(sure, ["boxed", "hooked"]);
    }

    #[test]
    fn a_killed_session_stays_out_for_the_guard_time_whatever_the_cadence() {
        let t0 = std::time::Instant::now();
        let mut guard = KillGuard::default();
        guard.guard(["a".to_string(), "a2".to_string()], t0);
        let rows = || {
            vec![
                make_session("a", SessionStatus::Running, true),
                make_session("a2", SessionStatus::Running, true),
                make_session("b", SessionStatus::Running, true),
            ]
        };
        // Many fast cycles do not wear the guard out.
        for i in 0..50 {
            let mut list = rows();
            let held = guard.apply(&mut list, t0 + std::time::Duration::from_millis(200 * i));
            assert_eq!(
                list.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
                ["b"]
            );
            assert!(held.contains("a") && held.contains("a2"));
        }
        let mut list = rows();
        let held = guard.apply(&mut list, t0 + KILL_GUARD_FOR);
        assert_eq!(list.len(), 3);
        assert!(held.is_empty());
    }

    fn make_session(id: &str, status: SessionStatus, is_running: bool) -> Session {
        Session {
            id: id.to_string(),
            status,
            is_running,
            ..Default::default()
        }
    }

    fn make_disk_session(id: &str, project: &str, summary: &str) -> Session {
        Session {
            id: id.to_string(),
            project: project.to_string(),
            project_path: format!("/home/user/{}", project),
            summary: summary.to_string(),
            git_branch: "main".to_string(),
            ..Default::default()
        }
    }

    fn make_registry_entry(session_id: &str, name: &str, cwd: &str) -> ClashSession {
        ClashSession {
            session_id: session_id.to_string(),
            name: name.to_string(),
            cwd: cwd.to_string(),
            claude_session_id: session_id.to_string(),
            created_at: String::new(),
            source_branch: None,
            previous_ids: Vec::new(),
            agent: Default::default(),
            workflow: false,
            workflow_item: None,
            keeper: None,
            started_by: None,
            team: None,
            preset: None,
            lead_model: None,
            subagent_model: None,
        }
    }

    fn make_daemon_info(session_id: &str, cwd: &str, status: &str, is_alive: bool) -> SessionInfo {
        SessionInfo {
            session_id: session_id.to_string(),
            pid: 1234,
            is_alive,
            attached_clients: 0,
            created_at: 0,
            status: status.to_string(),
            cwd: cwd.to_string(),
            name: Some("test-session".to_string()),
            ..Default::default()
        }
    }

    fn empty_input<'a>(previous: &'a [Session]) -> RefreshInput<'a> {
        RefreshInput {
            disk_sessions: Vec::new(),
            registry: HashMap::new(),
            hook_statuses: HashMap::new(),
            daemon_infos: None,
            saved_names: HashMap::new(),
            previous_sessions: previous,
            jsonl_mtimes: HashMap::new(),
            wild_processes: Vec::new(),
            externally_opened: HashSet::new(),
            team_configs: Vec::new(),
            team_runs: Vec::new(),
            now: SystemTime::now(),
        }
    }

    // ── Phase 4: background work ─────────────────────────────────

    /// A session at its prompt keeps what the daemon saw still running behind
    /// it; one at work has none.
    #[test]
    fn a_waiting_row_carries_its_background_work_and_no_other_does() {
        let entry = make_registry_entry("pty", "Answer", "/w");
        let mut input = empty_input(&[]);
        input.registry = HashMap::from([("pty".to_string(), entry)]);
        let bg = Background {
            shells: 1,
            tasks: 2,
            teammates: 0,
        };
        let info = |status: &str| SessionInfo {
            background: bg,
            ..make_daemon_info("pty", "/w", status, true)
        };
        input.daemon_infos = Some(vec![info("waiting")]);
        let row = |input: &RefreshInput<'_>| {
            build_session_list(input)
                .into_iter()
                .find(|s| s.id == "pty")
                .unwrap()
        };
        assert_eq!(row(&input).background, bg);
        input.daemon_infos = Some(vec![info("running")]);
        assert!(row(&input).background.is_empty());
    }

    // ── Phase 7.7: teammates ─────────────────────────────────────

    #[test]
    fn team_configs_are_read_only_with_teams_on_or_a_lead_registered() {
        let plain = make_registry_entry("a", "A", "/w");
        let mut lead = make_registry_entry("b", "B", "/w");
        lead.team = Some("crew".to_string());
        let solo = HashMap::from([("a".to_string(), plain.clone())]);
        let with_lead = HashMap::from([("a".to_string(), plain), ("b".to_string(), lead)]);
        assert!(!wants_team_configs(false, &solo));
        assert!(wants_team_configs(true, &solo));
        assert!(wants_team_configs(false, &with_lead));
    }

    /// The guard asks before a lead with teammates is stopped; a lead found
    /// under its pre-resume conversation id still counts, a stopped one never.
    #[test]
    fn a_running_lead_counts_its_teammates_and_a_stopped_one_none() {
        let mut entry = make_registry_entry("pty", "Crew team", "/w");
        entry.claude_session_id = "conv".to_string();
        entry.team = Some("crew".to_string());
        let mut input = empty_input(&[]);
        input.registry = HashMap::from([("pty".to_string(), entry)]);
        input.daemon_infos = Some(vec![make_daemon_info("pty", "/w", "thinking", true)]);
        input.team_configs = vec![crate::application::teams::parse_config(
            r#"{"name":"session-conv","leadSessionId":"conv",
                "members":[{"name":"team-lead"},{"name":"a"},{"name":"b"}]}"#,
        )
        .unwrap()];
        let list = build_session_list(&input);
        let lead = list.iter().find(|s| s.id == "pty").unwrap();
        assert_eq!(lead.team.as_deref(), Some("crew"));
        assert_eq!(lead.teammates, 2);
        input.daemon_infos = Some(Vec::new());
        assert!(build_session_list(&input).iter().all(|s| s.teammates == 0));
    }

    /// A clash team's lead counts its members whose sessions run.
    #[test]
    fn a_clash_team_lead_counts_its_running_members() {
        let preset = crate::application::teams::TeamPreset {
            id: "crew".into(),
            roles: ["a", "b"]
                .map(|n| crate::application::teams::Role {
                    name: n.into(),
                    ..Default::default()
                })
                .to_vec(),
            ..Default::default()
        };
        let mut run = crate::application::team_run::new_run(&preset, "lead", "/w", 1);
        run.member_mut("a").unwrap().session_id = "ma".into();
        run.member_mut("b").unwrap().session_id = "mb".into();
        let mut input = empty_input(&[]);
        input.registry = HashMap::from([
            (
                "lead".to_string(),
                make_registry_entry("lead", "Crew", "/w"),
            ),
            ("ma".to_string(), make_registry_entry("ma", "a", "/w")),
            ("mb".to_string(), make_registry_entry("mb", "b", "/w")),
        ]);
        input.daemon_infos = Some(vec![
            make_daemon_info("lead", "/w", "thinking", true),
            make_daemon_info("ma", "/w", "thinking", true),
        ]);
        input.team_runs = vec![run];
        let list = build_session_list(&input);
        assert_eq!(list.iter().find(|s| s.id == "lead").unwrap().teammates, 1);
        assert_eq!(list.iter().find(|s| s.id == "ma").unwrap().teammates, 0);
    }

    // ── Phase 5.8: registry fields on the row ────────────────────

    /// The GUI keeps a workflow item's sessions with its tab by this key, so
    /// it must survive a `/clear` re-key — the live row keeps the PTY's id.
    #[test]
    fn a_workflow_session_row_names_its_item_under_any_of_its_ids() {
        let mut entry = make_registry_entry("new-conv", "Auth · implement", "/home/user/proj");
        entry.previous_ids = vec!["old-conv".to_string()];
        entry.workflow = true;
        entry.workflow_item = Some("proj/auth".to_string());
        let mut input = empty_input(&[]);
        input.registry = HashMap::from([("new-conv".to_string(), entry)]);
        input.disk_sessions = vec![
            make_disk_session("new-conv", "proj", "after the clear"),
            make_disk_session("plain", "proj", "not a workflow session"),
        ];
        input.daemon_infos = Some(vec![make_daemon_info(
            "old-conv",
            "/home/user/proj",
            "thinking",
            true,
        )]);
        let list = build_session_list(&input);
        let item = |id: &str| {
            list.iter()
                .find(|s| s.id == id)
                .and_then(|s| s.workflow_item.clone())
        };
        assert_eq!(item("old-conv").as_deref(), Some("proj/auth"));
        assert_eq!(item("plain"), None);
    }

    /// Dropping the row runs the preset's teardown, found by this name.
    #[test]
    fn a_preset_session_row_names_its_preset() {
        let mut entry = make_registry_entry("s1", "api", "/home/user/proj");
        entry.preset = Some("backend".to_string());
        let mut input = empty_input(&[]);
        input.registry = HashMap::from([("s1".to_string(), entry)]);
        input.disk_sessions = vec![
            make_disk_session("s1", "proj", "from a preset"),
            make_disk_session("plain", "proj", "no preset"),
        ];
        let list = build_session_list(&input);
        let preset = |id: &str| {
            list.iter()
                .find(|s| s.id == id)
                .and_then(|s| s.preset_name.clone())
        };
        assert_eq!(preset("s1").as_deref(), Some("backend"));
        assert_eq!(preset("plain"), None);
    }

    // ── Phase 5.75: one row per registry entry ───────────────────

    /// The state right after `/clear` on a session open in a pane: the hook
    /// re-keyed the entry to the new conversation and pushed the old key into
    /// the lineage, the new transcript is on disk, and the daemon's PTY still
    /// answers to the id it was spawned with. That used to list the session
    /// twice — and the second row, owned by no GUI workspace, is the
    /// UNASSIGNED row for a session the user never started.
    #[test]
    fn a_cleared_session_is_one_row_keyed_by_the_live_pty() {
        let mut entry = make_registry_entry("new-conv", "my session", "/home/user/proj");
        entry.previous_ids = vec!["old-conv".to_string()];
        let mut registry = HashMap::new();
        registry.insert("new-conv".to_string(), entry);

        let previous: Vec<Session> = Vec::new();
        let mut input = empty_input(&previous);
        // Both transcripts exist on disk — a fork does not delete the one it
        // forked from.
        input.disk_sessions = vec![
            make_disk_session("old-conv", "proj", "work before the clear"),
            make_disk_session("new-conv", "proj", "work after the clear"),
        ];
        input.registry = registry;
        input.daemon_infos = Some(vec![make_daemon_info(
            "old-conv",
            "/home/user/proj",
            "thinking",
            true,
        )]);

        let sessions = build_session_list(&input);
        assert_eq!(sessions.len(), 1, "one entry is one session: {sessions:?}");
        // The id the daemon owns, so attach/input/kill still reach the PTY
        // and the GUI's persisted pane + ownership ids still match.
        assert_eq!(sessions[0].id, "old-conv");
        // ...but the content of the conversation it is actually in.
        assert_eq!(sessions[0].summary, "work after the clear");
        assert!(sessions[0].is_running);
    }

    /// A rename writes the registry entry, which after a `/clear` no longer
    /// answers to the live PTY's id except through its lineage — so the row
    /// showed the daemon's spawn-time name and the rename never appeared.
    #[test]
    fn a_cleared_session_shows_the_name_it_was_renamed_to() {
        for with_new_transcript in [true, false] {
            let mut entry = make_registry_entry("new-conv", "renamed", "/home/user/proj");
            entry.previous_ids = vec!["old-conv".to_string()];
            let mut input = empty_input(&[]);
            input.registry = HashMap::from([("new-conv".to_string(), entry)]);
            input.disk_sessions = vec![make_disk_session("old-conv", "proj", "before")];
            if with_new_transcript {
                input
                    .disk_sessions
                    .push(make_disk_session("new-conv", "proj", "after"));
            }
            input.daemon_infos = Some(vec![make_daemon_info(
                "old-conv",
                "/home/user/proj",
                "thinking",
                true,
            )]);
            let sessions = build_session_list(&input);
            let row = sessions
                .iter()
                .find(|s| s.id == "old-conv")
                .expect("live row");
            assert_eq!(row.name.as_deref(), Some("renamed"), "{sessions:?}");
        }
    }

    /// Same cleared session, but the daemon did not answer this cycle. The
    /// row must keep the PTY's id: flipping to the new conversation for one
    /// tick moved GUI ownership onto it, and the flip back left the real row
    /// owned by nobody — permanently UNASSIGNED.
    #[test]
    fn a_daemon_hiccup_does_not_flip_a_live_cleared_session_to_its_new_id() {
        let mut entry = make_registry_entry("new-conv", "my session", "/home/user/proj");
        entry.previous_ids = vec!["old-conv".to_string()];
        let mut registry = HashMap::new();
        registry.insert("new-conv".to_string(), entry);

        let mut live = make_disk_session("old-conv", "proj", "work after the clear");
        live.status = SessionStatus::Thinking;
        live.is_running = true;
        live.name = Some("my session".to_string());
        let previous = vec![live];
        let mut input = empty_input(&previous);
        input.disk_sessions = vec![
            make_disk_session("old-conv", "proj", "work before the clear"),
            make_disk_session("new-conv", "proj", "work after the clear"),
        ];
        input.registry = registry;
        input.daemon_infos = None;

        let sessions = build_session_list(&input);
        assert_eq!(sessions.len(), 1, "{sessions:?}");
        assert_eq!(sessions[0].id, "old-conv");
        assert_eq!(sessions[0].summary, "work after the clear");
    }

    /// Same entry, no live PTY (clash reopened after the `/clear`): nothing
    /// pins the row to the old id, so it takes the current conversation —
    /// the one a resume would reach.
    #[test]
    fn without_a_pty_the_row_takes_the_current_conversation() {
        let mut entry = make_registry_entry("new-conv", "my session", "/home/user/proj");
        entry.previous_ids = vec!["old-conv".to_string()];
        let mut registry = HashMap::new();
        registry.insert("new-conv".to_string(), entry);

        let previous: Vec<Session> = Vec::new();
        let mut input = empty_input(&previous);
        input.disk_sessions = vec![
            make_disk_session("old-conv", "proj", "work before the clear"),
            make_disk_session("new-conv", "proj", "work after the clear"),
        ];
        input.registry = registry;
        input.daemon_infos = Some(Vec::new());

        let sessions = build_session_list(&input);
        assert_eq!(sessions.len(), 1, "{sessions:?}");
        assert_eq!(sessions[0].id, "new-conv");
        assert_eq!(sessions[0].summary, "work after the clear");
    }

    /// `record_resumed_conversation` moves `claude_session_id` forward and
    /// keeps the key, so one entry matches two transcripts through
    /// `find_entry` alone — no lineage and no daemon needed to double a row.
    #[test]
    fn an_entry_matching_two_transcripts_is_still_one_row() {
        let mut entry = make_registry_entry("key-conv", "my session", "/home/user/proj");
        entry.claude_session_id = "forked-conv".to_string();
        let mut registry = HashMap::new();
        registry.insert("key-conv".to_string(), entry);

        let previous: Vec<Session> = Vec::new();
        let mut input = empty_input(&previous);
        input.disk_sessions = vec![
            make_disk_session("key-conv", "proj", "pre-fork"),
            make_disk_session("forked-conv", "proj", "post-fork"),
        ];
        input.registry = registry;
        input.daemon_infos = Some(Vec::new());

        let sessions = build_session_list(&input);
        assert_eq!(sessions.len(), 1, "{sessions:?}");
        assert_eq!(sessions[0].id, "forked-conv");
        assert_eq!(sessions[0].summary, "post-fork");
    }

    /// Two genuinely different sessions must never collapse, however similar
    /// their rows look — same project, same cwd, both live.
    #[test]
    fn two_sessions_in_one_directory_stay_two_rows() {
        let mut registry = HashMap::new();
        registry.insert(
            "sid-a".to_string(),
            make_registry_entry("sid-a", "session A", "/home/user/proj"),
        );
        registry.insert(
            "sid-b".to_string(),
            make_registry_entry("sid-b", "session B", "/home/user/proj"),
        );

        let previous: Vec<Session> = Vec::new();
        let mut input = empty_input(&previous);
        input.disk_sessions = vec![
            make_disk_session("sid-a", "proj", "work A"),
            make_disk_session("sid-b", "proj", "work B"),
        ];
        input.registry = registry;
        input.daemon_infos = Some(vec![
            make_daemon_info("sid-a", "/home/user/proj", "thinking", true),
            make_daemon_info("sid-b", "/home/user/proj", "thinking", true),
        ]);

        let sessions = build_session_list(&input);
        assert_eq!(sessions.len(), 2, "{sessions:?}");
    }

    /// An id another entry has since taken as its *current* conversation is
    /// that entry's, not the lineage-holder's — otherwise a stale
    /// `previous_ids` entry (a registry a `/clear` mis-linked) would swallow
    /// a live session's row.
    #[test]
    fn a_current_conversation_outranks_another_entrys_lineage() {
        let mut stale = make_registry_entry("stale-key", "old session", "/home/user/proj");
        stale.previous_ids = vec!["live-sid".to_string()];
        let mut registry = HashMap::new();
        registry.insert("stale-key".to_string(), stale);
        registry.insert(
            "live-sid".to_string(),
            make_registry_entry("live-sid", "live session", "/home/user/proj"),
        );

        let previous: Vec<Session> = Vec::new();
        let mut input = empty_input(&previous);
        input.disk_sessions = vec![
            make_disk_session("stale-key", "proj", "old work"),
            make_disk_session("live-sid", "proj", "live work"),
        ];
        input.registry = registry;
        input.daemon_infos = Some(Vec::new());

        let sessions = build_session_list(&input);
        assert_eq!(sessions.len(), 2, "{sessions:?}");
        let live = sessions
            .iter()
            .find(|s| s.id == "live-sid")
            .expect("live row");
        assert_eq!(live.summary, "live work");
    }

    // ── Phase 7.6: liveness demotion ─────────────────────────────

    #[test]
    fn registered_session_with_no_pty_is_stashed_not_active() {
        // Exactly the state after clash is closed and reopened: the registry
        // and the transcripts are on disk, the daemon owns nothing.
        let mut registry = HashMap::new();
        registry.insert(
            "sid-1".to_string(),
            make_registry_entry("sid-1", "my session", "/home/user/proj"),
        );
        let previous: Vec<Session> = Vec::new();
        let mut input = empty_input(&previous);
        input.disk_sessions = vec![make_disk_session("sid-1", "proj", "some work")];
        input.registry = registry;
        // The transcript tail says Waiting — the most idle answer disk can give.
        input.disk_sessions[0].status = SessionStatus::Waiting;
        input.disk_sessions[0].is_running = true;
        input.daemon_infos = Some(Vec::new());

        let sessions = build_session_list(&input);
        assert_eq!(sessions.len(), 1);
        assert!(!sessions[0].is_running, "no PTY behind it — not running");
        assert_eq!(sessions[0].status, SessionStatus::Stashed);
    }

    #[test]
    fn stale_starting_hook_does_not_pin_a_dead_session_active() {
        // A session killed between SessionStart and SessionEnd leaves
        // "starting" behind forever; it must not read as ACTIVE on the next
        // launch, however often the list is rebuilt.
        let mut registry = HashMap::new();
        registry.insert(
            "sid-1".to_string(),
            make_registry_entry("sid-1", "my session", "/home/user/proj"),
        );
        let previous: Vec<Session> = Vec::new();
        let mut input = empty_input(&previous);
        input.disk_sessions = vec![make_disk_session("sid-1", "proj", "some work")];
        input.registry = registry;
        input.daemon_infos = Some(Vec::new());
        let stale = SystemTime::now() - std::time::Duration::from_secs(SPAWN_GRACE_SECS + 60);
        input
            .hook_statuses
            .insert("sid-1".to_string(), (SessionStatus::Starting, Some(stale)));

        let sessions = build_session_list(&input);
        assert_eq!(sessions[0].status, SessionStatus::Stashed);
        assert!(!sessions[0].is_running);
    }

    #[test]
    fn fresh_starting_hook_keeps_a_spawning_session_active() {
        // The spawn is recorded before the PTY exists — the row must not
        // blink through STASHED on the way to ACTIVE.
        let mut registry = HashMap::new();
        registry.insert(
            "sid-1".to_string(),
            make_registry_entry("sid-1", "my session", "/home/user/proj"),
        );
        let previous: Vec<Session> = Vec::new();
        let mut input = empty_input(&previous);
        input.disk_sessions = vec![make_disk_session("sid-1", "proj", "")];
        input.registry = registry;
        input.daemon_infos = Some(Vec::new());
        input.hook_statuses.insert(
            "sid-1".to_string(),
            (SessionStatus::Starting, Some(SystemTime::now())),
        );

        let sessions = build_session_list(&input);
        assert_eq!(sessions[0].status, SessionStatus::Starting);
        assert!(sessions[0].is_running);
    }

    #[test]
    fn daemon_owned_session_is_never_demoted() {
        let mut registry = HashMap::new();
        registry.insert(
            "sid-1".to_string(),
            make_registry_entry("sid-1", "my session", "/home/user/proj"),
        );
        let previous: Vec<Session> = Vec::new();
        let mut input = empty_input(&previous);
        input.disk_sessions = vec![make_disk_session("sid-1", "proj", "")];
        input.registry = registry;
        input.daemon_infos = Some(vec![make_daemon_info(
            "sid-1",
            "/home/user/proj",
            "thinking",
            true,
        )]);

        let sessions = build_session_list(&input);
        assert_eq!(sessions[0].status, SessionStatus::Thinking);
        assert!(sessions[0].is_running);
    }

    #[test]
    fn unreachable_daemon_demotes_nothing() {
        // No liveness evidence at all — the preservation branch is holding
        // the previous cycle's rows, and demoting them would fight it.
        let mut registry = HashMap::new();
        registry.insert(
            "sid-1".to_string(),
            make_registry_entry("sid-1", "my session", "/home/user/proj"),
        );
        let previous = vec![make_session("sid-1", SessionStatus::Thinking, true)];
        let mut input = empty_input(&previous);
        input.disk_sessions = vec![make_disk_session("sid-1", "proj", "")];
        input.registry = registry;
        input.daemon_infos = None;

        let sessions = build_session_list(&input);
        assert!(sessions[0].is_running);
        assert_eq!(sessions[0].status, SessionStatus::Thinking);
    }

    #[test]
    fn errored_row_keeps_its_status_but_stops_running() {
        let previous: Vec<Session> = Vec::new();
        let mut sessions = vec![make_session("sid-1", SessionStatus::Errored, true)];
        let _ = &previous;
        demote_unbacked_sessions(&mut sessions, true, &HashMap::new(), SystemTime::now());
        assert_eq!(sessions[0].status, SessionStatus::Errored);
        assert!(!sessions[0].is_running);
    }

    // ── Shell-terminal exclusion ─────────────────────────────────

    #[test]
    fn test_shell_terminals_never_admitted_to_session_list() {
        // A live shell PTY in the daemon (the GUI's "new terminal") must
        // not surface as a Claude session — and its name must not label
        // unnamed sessions sharing the same directory.
        let previous = Vec::new();
        let mut input = empty_input(&previous);
        input.daemon_infos = Some(vec![make_daemon_info(
            "shellterm-0199-aaaa",
            "/tmp/proj",
            "running",
            true,
        )]);

        let sessions = build_session_list(&input);
        assert!(
            sessions
                .iter()
                .all(|s| !s.id.starts_with(SHELL_TERMINAL_ID_PREFIX)),
            "shell terminal leaked into the session list: {:?}",
            sessions.iter().map(|s| &s.id).collect::<Vec<_>>()
        );
    }

    // ── Stale hook-idle vs live PTY ──────────────────────────────

    #[test]
    fn test_stale_idle_hook_file_does_not_pin_running_session_to_stashed() {
        // Stash → resume where no lifecycle hook fired afterwards: the
        // status file still says idle, but the daemon has a live PTY.
        // The live PTY must win — the session is running, not stashed.
        let previous = Vec::new();
        let mut input = empty_input(&previous);
        input.disk_sessions = vec![make_disk_session("s1", "proj", "work")];
        input.registry.insert(
            "s1".to_string(),
            make_registry_entry("s1", "my-session", "/home/user/proj"),
        );
        let stale = SystemTime::now() - std::time::Duration::from_secs(HOOK_IDLE_GRACE_SECS + 50);
        input
            .hook_statuses
            .insert("s1".to_string(), (SessionStatus::Stashed, Some(stale)));
        input.daemon_infos = Some(vec![make_daemon_info(
            "s1",
            "/home/user/proj",
            "running",
            true,
        )]);

        let sessions = build_session_list(&input);
        let s = sessions.iter().find(|s| s.id == "s1").expect("s1 present");
        assert_eq!(
            s.status,
            SessionStatus::Running,
            "live PTY must override stale idle file"
        );
        assert!(s.is_running);
    }

    #[test]
    fn test_fresh_idle_hook_file_suppresses_dying_pty_flicker() {
        // Stash in flight: idle file just written, daemon still lists the
        // dying session as alive for a tick — idle must dominate so the
        // UI doesn't flicker back to RUNNING.
        let previous = Vec::new();
        let mut input = empty_input(&previous);
        input.disk_sessions = vec![make_disk_session("s1", "proj", "work")];
        input.registry.insert(
            "s1".to_string(),
            make_registry_entry("s1", "my-session", "/home/user/proj"),
        );
        input.hook_statuses.insert(
            "s1".to_string(),
            (SessionStatus::Stashed, Some(SystemTime::now())),
        );
        input.daemon_infos = Some(vec![make_daemon_info(
            "s1",
            "/home/user/proj",
            "running",
            true,
        )]);

        let sessions = build_session_list(&input);
        let s = sessions.iter().find(|s| s.id == "s1").expect("s1 present");
        assert_eq!(
            s.status,
            SessionStatus::Stashed,
            "fresh idle file must suppress the dying PTY"
        );
        assert!(!s.is_running);
    }

    // ── is_status_dominated truth table ──────────────────────────

    #[test]
    fn test_is_status_dominated_truth_table() {
        // Prompting > Waiting (hook-derived prompting shouldn't be downgraded)
        assert!(is_status_dominated(
            SessionStatus::Prompting,
            SessionStatus::Waiting,
            false
        ));
        // Prompting > Stashed
        assert!(is_status_dominated(
            SessionStatus::Prompting,
            SessionStatus::Stashed,
            false
        ));
        // Prompting does NOT dominate Running (daemon upgrade is OK)
        assert!(!is_status_dominated(
            SessionStatus::Prompting,
            SessionStatus::Running,
            false
        ));
        // Stashed > Errored (intentional stop, not a crash)
        assert!(is_status_dominated(
            SessionStatus::Stashed,
            SessionStatus::Errored,
            false
        ));
        // Stashed does NOT dominate Running (session restarted)
        assert!(!is_status_dominated(
            SessionStatus::Stashed,
            SessionStatus::Running,
            false
        ));
        // Hook-idle blocks daemon Running override
        assert!(is_status_dominated(
            SessionStatus::Stashed,
            SessionStatus::Running,
            true
        ));
        // Hook-idle blocks daemon Waiting override
        assert!(is_status_dominated(
            SessionStatus::Stashed,
            SessionStatus::Waiting,
            true
        ));
        // Hook-idle does NOT block Stashed (consistent)
        assert!(!is_status_dominated(
            SessionStatus::Running,
            SessionStatus::Stashed,
            true
        ));
        // Normal: Running can be overridden by Waiting
        assert!(!is_status_dominated(
            SessionStatus::Running,
            SessionStatus::Waiting,
            false
        ));
        // Normal: Waiting can be overridden by Running
        assert!(!is_status_dominated(
            SessionStatus::Waiting,
            SessionStatus::Running,
            false
        ));
        // Normal: Thinking can be overridden by Running
        assert!(!is_status_dominated(
            SessionStatus::Thinking,
            SessionStatus::Running,
            false
        ));
    }

    // ── Registry filtering ───────────────────────────────────────

    #[test]
    fn test_registry_filtering() {
        let disk = vec![
            make_disk_session("s1", "proj-a", "summary 1"),
            make_disk_session("s2", "proj-b", "summary 2"),
            make_disk_session("s3", "proj-c", "summary 3"),
        ];
        let mut registry = HashMap::new();
        registry.insert(
            "s1".to_string(),
            make_registry_entry("s1", "session-1", "/tmp/a"),
        );
        registry.insert(
            "s3".to_string(),
            make_registry_entry("s3", "session-3", "/tmp/c"),
        );

        let result = filter_by_registry(&disk, &registry);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].id, "s1");
        assert_eq!(result[0].name.as_deref(), Some("session-1"));
        assert_eq!(result[0].cwd.as_deref(), Some("/tmp/a"));
        assert_eq!(result[1].id, "s3");
    }

    #[test]
    fn test_registry_empty_returns_nothing() {
        let disk = vec![make_disk_session("s1", "proj-a", "summary")];
        let registry = HashMap::new();
        let result = filter_by_registry(&disk, &registry);
        assert!(result.is_empty());
    }

    // ── Merge with previous ──────────────────────────────────────

    #[test]
    fn test_merge_preserves_running_status() {
        let mut sessions = vec![make_session("s1", SessionStatus::Stashed, false)];
        let previous = vec![make_session("s1", SessionStatus::Running, true)];
        merge_with_previous(&mut sessions, &previous);
        assert_eq!(sessions[0].status, SessionStatus::Running);
        assert!(sessions[0].is_running);
    }

    #[test]
    fn test_merge_preserves_idle_status() {
        let mut sessions = vec![make_session("s1", SessionStatus::Running, true)];
        let previous = vec![make_session("s1", SessionStatus::Stashed, false)];
        merge_with_previous(&mut sessions, &previous);
        assert_eq!(sessions[0].status, SessionStatus::Stashed);
        assert!(!sessions[0].is_running);
    }

    #[test]
    fn test_merge_new_session_keeps_disk_status() {
        let mut sessions = vec![make_session("s1", SessionStatus::Waiting, true)];
        let previous: Vec<Session> = vec![]; // no previous — brand new
        merge_with_previous(&mut sessions, &previous);
        assert_eq!(sessions[0].status, SessionStatus::Waiting);
    }

    // ── Hook overlay ─────────────────────────────────────────────

    #[test]
    fn test_hook_overlay_prompting_authoritative() {
        let mut sessions = vec![make_session("s1", SessionStatus::Waiting, true)];
        let mut hooks = HashMap::new();
        hooks.insert(
            "s1".to_string(),
            (SessionStatus::Prompting, Some(SystemTime::UNIX_EPOCH)),
        );
        overlay_hook_statuses(&mut sessions, &hooks, &HashMap::new());
        assert_eq!(sessions[0].status, SessionStatus::Prompting);
        assert!(sessions[0].is_running);
    }

    #[test]
    fn a_prompting_hook_gives_way_once_the_input_box_is_back() {
        // A refused or dismissed question fires no hook: the file still says
        // `prompting` while the agent sits at its prompt.
        let hook = SessionStatus::Prompting;
        let waiting = SessionStatus::Waiting;
        let mut info = make_daemon_info("s1", "/p", "waiting", true);
        assert!(
            holds_against_daemon(hook, waiting, false, &info),
            "a silent screen is no proof the question is gone"
        );
        info.at_prompt = true;
        assert!(!holds_against_daemon(hook, waiting, false, &info));
        assert!(
            holds_against_daemon(waiting, SessionStatus::Running, true, &info),
            "hook-idle still holds"
        );
    }

    #[test]
    fn test_hook_stale_idle_ignored() {
        let now = SystemTime::now();
        let earlier = now - std::time::Duration::from_secs(10);
        let mut sessions = vec![{
            let mut s = make_session("s1", SessionStatus::Running, true);
            s.project = "proj".to_string();
            s
        }];
        let mut hooks = HashMap::new();
        hooks.insert("s1".to_string(), (SessionStatus::Stashed, Some(earlier)));
        let mut mtimes = HashMap::new();
        mtimes.insert(("proj".to_string(), "s1".to_string()), now);

        overlay_hook_statuses(&mut sessions, &hooks, &mtimes);
        // Hook is older than JSONL → should NOT override
        assert_eq!(sessions[0].status, SessionStatus::Running);
        assert!(sessions[0].is_running);
    }

    // ── Daemon overlay ───────────────────────────────────────────

    #[test]
    fn test_daemon_overlay_merges_status() {
        let mut sessions = vec![make_session("s1", SessionStatus::Stashed, false)];
        let infos = Some(vec![make_daemon_info("s1", "/tmp", "running", true)]);
        overlay_daemon_sessions(
            &mut sessions,
            &infos,
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            &[],
            SystemTime::now(),
        );
        assert_eq!(sessions[0].status, SessionStatus::Running);
        assert!(sessions[0].is_running);
    }

    #[test]
    fn test_daemon_only_sessions_added() {
        let mut sessions = Vec::new();
        let infos = Some(vec![make_daemon_info(
            "s1",
            "/tmp/project",
            "running",
            true,
        )]);
        overlay_daemon_sessions(
            &mut sessions,
            &infos,
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            &[],
            SystemTime::now(),
        );
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, "s1");
        assert!(sessions[0].is_running);
    }

    #[test]
    fn test_daemon_unreachable_preserves_running_sessions() {
        let mut sessions = vec![make_session("s1", SessionStatus::Waiting, true)];
        let previous = vec![
            make_session("s1", SessionStatus::Waiting, true),
            make_session("s2", SessionStatus::Running, true), // daemon-only from previous
        ];
        // daemon_infos = None → daemon unreachable
        overlay_daemon_sessions(
            &mut sessions,
            &None,
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            &previous,
            SystemTime::now(),
        );
        // s2 should be preserved from previous
        assert_eq!(sessions.len(), 2);
        assert!(sessions.iter().any(|s| s.id == "s2" && s.is_running));
    }

    #[test]
    fn test_multi_cycle_stability() {
        // Simulate 3 refresh cycles: daemon present → absent → present
        let registry = {
            let mut r = HashMap::new();
            r.insert(
                "s1".to_string(),
                make_registry_entry("s1", "sess-1", "/tmp"),
            );
            r
        };
        let disk = vec![make_disk_session("s1", "proj", "summary")];

        // Cycle 1: daemon present, reports s1 running + s2 daemon-only
        let mut input = empty_input(&[]);
        input.disk_sessions = disk.clone();
        input.registry = registry.clone();
        input.daemon_infos = Some(vec![
            make_daemon_info("s1", "/tmp", "running", true),
            make_daemon_info("s2", "/tmp/other", "waiting", true),
        ]);
        let cycle1 = build_session_list(&input);
        assert_eq!(cycle1.len(), 2);

        // Cycle 2: daemon unreachable
        let mut input2 = empty_input(&cycle1);
        input2.disk_sessions = disk.clone();
        input2.registry = registry.clone();
        input2.daemon_infos = None; // unreachable
        let cycle2 = build_session_list(&input2);
        // Both sessions should survive
        assert_eq!(cycle2.len(), 2);
        assert!(cycle2.iter().any(|s| s.id == "s2"));

        // Cycle 3: daemon back, reports same sessions
        let mut input3 = empty_input(&cycle2);
        input3.disk_sessions = disk;
        input3.registry = registry;
        input3.daemon_infos = Some(vec![
            make_daemon_info("s1", "/tmp", "running", true),
            make_daemon_info("s2", "/tmp/other", "waiting", true),
        ]);
        let cycle3 = build_session_list(&input3);
        assert_eq!(cycle3.len(), 2);
    }

    // ── Daemon enrichment from disk ──────────────────────────────

    #[test]
    fn test_daemon_only_session_enriched_with_disk_metadata() {
        let mut sessions = Vec::new();
        let infos = Some(vec![make_daemon_info(
            "s1",
            "/home/user/proj-a",
            "running",
            true,
        )]);
        let disk_session = make_disk_session("s1", "proj-a", "My task summary");
        let disk_by_id: HashMap<&str, &Session> = [("s1", &disk_session)].into_iter().collect();

        overlay_daemon_sessions(
            &mut sessions,
            &infos,
            &HashMap::new(),
            &HashMap::new(),
            &disk_by_id,
            &[],
            SystemTime::now(),
        );

        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].summary, "My task summary");
        assert_eq!(sessions[0].git_branch, "main");
    }

    // ── Name resolution ──────────────────────────────────────────

    #[test]
    fn test_rename_wins_over_stale_daemon_name_daemon_only() {
        // Reproduce the GUI rename regression: a renamed session updates the
        // registry (+ saved names) but the daemon keeps the spawn-time name.
        // For a daemon-only session (no disk transcript yet) the new name must
        // still win.
        let mut input = empty_input(&[]);
        input.registry.insert(
            "s1".to_string(),
            make_registry_entry("s1", "renamed", "/home/user/proj"),
        );
        // Daemon reports the stale spawn-time name.
        input.daemon_infos = Some(vec![SessionInfo {
            session_id: "s1".to_string(),
            pid: 100,
            is_alive: true,
            attached_clients: 0,
            created_at: 0,
            status: "running".to_string(),
            cwd: "/home/user/proj".to_string(),
            name: Some("old-spawn-name".to_string()),
            ..Default::default()
        }]);
        // save_session_name mirror written by rename.
        input
            .saved_names
            .insert("s1".to_string(), "renamed".to_string());

        let sessions = build_session_list(&input);
        let s = sessions.iter().find(|s| s.id == "s1").expect("s1 present");
        assert_eq!(
            s.name.as_deref(),
            Some("renamed"),
            "rename must win over stale daemon name for daemon-only sessions"
        );
    }

    #[test]
    fn test_name_resolution_single_pass() {
        let in_project = |id: &str, name: Option<&str>| {
            let mut s = make_session(id, SessionStatus::Running, true);
            s.project_path = "/home/user/project".to_string();
            s.name = name.map(str::to_string);
            s
        };
        let mut sessions = vec![
            in_project("s1", None),
            in_project("s2", Some("already-named")),
            make_session("s3", SessionStatus::Stashed, false),
            in_project("s4", None),
        ];

        let daemon_infos = Some(vec![SessionInfo {
            session_id: "s1".to_string(),
            pid: 100,
            is_alive: true,
            attached_clients: 0,
            created_at: 0,
            status: "running".to_string(),
            cwd: "/home/user/project".to_string(),
            name: Some("daemon-name".to_string()),
            ..Default::default()
        }]);

        let mut saved = HashMap::new();
        saved.insert("s3".to_string(), "saved-name".to_string());

        resolve_names(&mut sessions, &daemon_infos, &saved);

        // s1 gets the name its daemon PTY was spawned with
        assert_eq!(sessions[0].name.as_deref(), Some("daemon-name"));
        // s4 only shares the folder: it is another session
        assert_eq!(sessions[3].name, None);
        // s2 already had a name — not overwritten
        assert_eq!(sessions[1].name.as_deref(), Some("already-named"));
        // s3 gets saved name from disk
        assert_eq!(sessions[2].name.as_deref(), Some("saved-name"));

        // A saved name beats the daemon's spawn-time one
        let mut sessions = vec![in_project("s1", None)];
        saved.insert("s1".to_string(), "renamed".to_string());
        resolve_names(&mut sessions, &daemon_infos, &saved);
        assert_eq!(sessions[0].name.as_deref(), Some("renamed"));
    }

    // ── Sort ─────────────────────────────────────────────────────

    #[test]
    fn test_sort_active_before_done() {
        let previous: Vec<Session> = vec![];
        let mut input = empty_input(&previous);
        input.disk_sessions = vec![
            make_session("s1", SessionStatus::Stashed, false),
            make_session("s2", SessionStatus::Running, true),
            make_session("s3", SessionStatus::Errored, false),
        ];
        // No registry filtering — use a registry with all sessions
        input.registry = [
            ("s1".to_string(), make_registry_entry("s1", "a-done", "")),
            ("s2".to_string(), make_registry_entry("s2", "b-active", "")),
            ("s3".to_string(), make_registry_entry("s3", "c-fail", "")),
        ]
        .into_iter()
        .collect();

        let result = build_session_list(&input);
        // Active first, then Done, then Fail
        assert_eq!(result[0].id, "s2"); // Running → Active
        assert_eq!(result[1].id, "s1"); // Stashed → Done
        assert_eq!(result[2].id, "s3"); // Errored → Fail
    }

    // ── Merge-based refresh ───────────────────────────────────────

    fn make_named_session(id: &str, name: Option<&str>, status: SessionStatus) -> Session {
        Session {
            id: id.to_string(),
            name: name.map(|n| n.to_string()),
            status,
            is_running: !matches!(status, SessionStatus::Stashed),
            ..Default::default()
        }
    }

    #[test]
    fn test_merge_updates_existing() {
        let mut existing = vec![make_named_session(
            "s1",
            Some("alpha"),
            SessionStatus::Stashed,
        )];
        let incoming = vec![make_named_session(
            "s1",
            Some("alpha"),
            SessionStatus::Running,
        )];
        let mut streaks = HashMap::new();
        let recently_removed = HashSet::new();

        let changed = merge_sessions(&mut existing, incoming, &mut streaks, &recently_removed);
        assert!(changed);
        assert_eq!(existing.len(), 1);
        assert_eq!(existing[0].status, SessionStatus::Running);
        assert!(existing[0].is_running);
    }

    #[test]
    fn test_merge_adds_new_session() {
        let mut existing = vec![make_named_session(
            "s1",
            Some("alpha"),
            SessionStatus::Running,
        )];
        let incoming = vec![
            make_named_session("s1", Some("alpha"), SessionStatus::Running),
            make_named_session("s2", Some("beta"), SessionStatus::Waiting),
        ];
        let mut streaks = HashMap::new();
        let recently_removed = HashSet::new();

        let changed = merge_sessions(&mut existing, incoming, &mut streaks, &recently_removed);
        assert!(changed);
        assert_eq!(existing.len(), 2);
        assert!(existing.iter().any(|s| s.id == "s2"));
    }

    #[test]
    fn test_merge_removes_after_threshold() {
        let mut existing = vec![make_named_session(
            "s1",
            Some("alpha"),
            SessionStatus::Running,
        )];
        let mut streaks = HashMap::new();
        streaks.insert("s1".to_string(), MISSING_STREAK_THRESHOLD); // already at threshold
        let recently_removed = HashSet::new();

        // Incoming has no s1 — streak will be incremented past threshold
        let changed = merge_sessions(&mut existing, vec![], &mut streaks, &recently_removed);
        assert!(changed);
        assert!(existing.is_empty());
    }

    #[test]
    fn test_merge_retains_below_threshold() {
        let mut existing = vec![make_named_session(
            "s1",
            Some("alpha"),
            SessionStatus::Running,
        )];
        let mut streaks = HashMap::new();
        streaks.insert("s1".to_string(), MISSING_STREAK_THRESHOLD - 1);
        let recently_removed = HashSet::new();

        // Incoming has no s1 — streak incremented but still at threshold (not above)
        let changed = merge_sessions(&mut existing, vec![], &mut streaks, &recently_removed);
        // s1 is still retained (streak == MISSING_STREAK_THRESHOLD, which is <= threshold)
        assert_eq!(existing.len(), 1);
        assert_eq!(existing[0].id, "s1");
        // The list itself didn't shrink, but the streak changed — however merge only reports
        // changed=true when sessions are added/removed/field-changed, not just streak bumps.
        // The session was not in incoming and streak was bumped but not removed, so no field change.
        // changed should be false here since the session stayed.
        assert!(!changed);
    }

    #[test]
    fn test_merge_skips_recently_removed() {
        let mut existing = vec![];
        let incoming = vec![make_named_session(
            "s1",
            Some("alpha"),
            SessionStatus::Running,
        )];
        let mut streaks = HashMap::new();
        let recently_removed: HashSet<String> = ["s1".to_string()].into_iter().collect();

        let changed = merge_sessions(&mut existing, incoming, &mut streaks, &recently_removed);
        assert!(!changed);
        assert!(existing.is_empty());
    }

    #[test]
    fn test_merge_preserves_name() {
        let mut existing = vec![make_named_session(
            "s1",
            Some("my-name"),
            SessionStatus::Running,
        )];
        // Incoming has None for name
        let incoming = vec![make_named_session("s1", None, SessionStatus::Running)];
        let mut streaks = HashMap::new();
        let recently_removed = HashSet::new();

        merge_sessions(&mut existing, incoming, &mut streaks, &recently_removed);
        assert_eq!(existing[0].name.as_deref(), Some("my-name"));
    }

    #[test]
    fn test_merge_empty_incoming() {
        let mut existing = vec![
            make_named_session("s1", Some("alpha"), SessionStatus::Running),
            make_named_session("s2", Some("beta"), SessionStatus::Waiting),
        ];
        let mut streaks = HashMap::new();
        let recently_removed = HashSet::new();

        let changed = merge_sessions(&mut existing, vec![], &mut streaks, &recently_removed);
        // Streaks incremented but sessions still within threshold — no removal
        assert!(!changed);
        assert_eq!(existing.len(), 2);
        assert_eq!(streaks.get("s1").copied(), Some(1));
        assert_eq!(streaks.get("s2").copied(), Some(1));
    }

    #[test]
    fn test_merge_sort_order() {
        let mut existing = vec![];
        let incoming = vec![
            make_named_session("s1", Some("charlie"), SessionStatus::Stashed),
            make_named_session("s2", Some("alpha"), SessionStatus::Running),
            make_named_session("s3", Some("bravo"), SessionStatus::Running),
        ];
        let mut streaks = HashMap::new();
        let recently_removed = HashSet::new();

        merge_sessions(&mut existing, incoming, &mut streaks, &recently_removed);
        // Active sessions first (alphabetically), then Done
        assert_eq!(existing[0].id, "s2"); // alpha (Active)
        assert_eq!(existing[1].id, "s3"); // bravo (Active)
        assert_eq!(existing[2].id, "s1"); // charlie (Done)
    }

    #[test]
    fn test_sessions_changed_identical() {
        let a = vec![make_session("s1", SessionStatus::Running, true)];
        let b = vec![make_session("s1", SessionStatus::Running, true)];
        assert!(!sessions_changed(&a, &b));
    }

    #[test]
    fn test_sessions_changed_status_diff() {
        let a = vec![make_session("s1", SessionStatus::Running, true)];
        let b = vec![make_session("s1", SessionStatus::Waiting, true)];
        assert!(sessions_changed(&a, &b));
    }

    // ── Empty daemon list handling ──────────────────────────────

    #[test]
    fn test_daemon_empty_list_preserves_when_previous_had_running() {
        let mut sessions = vec![make_session("s1", SessionStatus::Waiting, true)];
        let previous = vec![
            make_session("s1", SessionStatus::Waiting, true),
            make_session("s2", SessionStatus::Running, true), // daemon-only from previous
        ];
        // Some(vec![]) — empty daemon response
        overlay_daemon_sessions(
            &mut sessions,
            &Some(vec![]),
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            &previous,
            SystemTime::now(),
        );
        // s2 was running in previous and not in current → should be preserved
        assert_eq!(sessions.len(), 2);
        assert!(sessions.iter().any(|s| s.id == "s2" && s.is_running));
    }

    #[test]
    fn test_daemon_empty_list_accepts_when_no_previous_running() {
        let mut sessions = vec![make_session("s1", SessionStatus::Stashed, false)];
        let previous = vec![make_session("s1", SessionStatus::Stashed, false)];
        // Some(vec![]) — empty daemon response, but no running daemon-only sessions
        overlay_daemon_sessions(
            &mut sessions,
            &Some(vec![]),
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            &previous,
            SystemTime::now(),
        );
        // No daemon-only running sessions to preserve — list unchanged
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, "s1");
    }

    // ── Phase 5: transcript-less registry entries ────────────────

    /// A registry entry `created_at` seconds ago, RFC3339 like the real one.
    fn aged_entry(id: &str, cwd: &str, age_secs: i64) -> ClashSession {
        let mut e = make_registry_entry(id, id, cwd);
        e.created_at = (chrono::Utc::now() - chrono::Duration::seconds(age_secs)).to_rfc3339();
        e
    }

    #[test]
    fn a_registry_entry_whose_transcript_is_gone_is_not_a_session() {
        // Claude Code prunes transcripts after 30 days while the registry
        // entry lives forever, so every older session used to degrade into a
        // permanent STASHED row (UNASSIGNED too — no workspace claims it)
        // naming a conversation that no longer exists. Nothing vouches for
        // it: no transcript, no daemon PTY, no live process.
        let mut input = empty_input(&[]);
        input.registry = HashMap::from([(
            "old".to_string(),
            aged_entry("old", "/repo", 40 * 24 * 3600),
        )]);
        assert!(build_session_list(&input).is_empty());
    }

    #[test]
    fn a_freshly_registered_entry_is_listed_before_its_transcript_exists() {
        // Phase 5's original job: a session clash just created is visible
        // even though Claude writes nothing until the first message.
        let mut input = empty_input(&[]);
        input.registry = HashMap::from([("new".to_string(), aged_entry("new", "/repo", 5))]);
        let out = build_session_list(&input);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].id, "new");
        assert_eq!(out[0].status, SessionStatus::Stashed);
    }

    #[test]
    fn a_live_claude_keeps_its_transcript_less_entry_visible() {
        // Clash restarted under a session it spawned: no daemon PTY, no
        // transcript (never messaged), but the process is alive and the scan
        // sees it. Age must not hide a running session.
        let entry = aged_entry("sid", "/repo", 40 * 24 * 3600);
        // By id (argv `--resume sid`)…
        let mut input = empty_input(&[]);
        input.registry = HashMap::from([("sid".to_string(), entry.clone())]);
        input.wild_processes = vec![wild_with_argv(42, "sid")];
        assert_eq!(build_session_list(&input).len(), 1);

        // …and by cwd, which is all a bare `claude` gives us (trailing
        // slash tolerated; Phase 7.5 may add its own synthetic row for the
        // same process, which is not what this asserts).
        let mut input = empty_input(&[]);
        input.registry = HashMap::from([("sid".to_string(), entry)]);
        input.wild_processes = vec![wild_bare(42, "/repo/")];
        let out = build_session_list(&input);
        assert!(out.iter().any(|s| s.id == "sid"), "{:?}", out);
    }

    #[test]
    fn an_entry_with_a_transcript_is_untouched_by_the_age_rule() {
        // The rule only ever governs Phase 5. A registered session with a
        // conversation on disk is admitted by Phase 1 whatever its age.
        let (disk, mut entry) = registered_session("sid", "/repo");
        entry.created_at = (chrono::Utc::now() - chrono::Duration::days(400)).to_rfc3339();
        let mut input = empty_input(&[]);
        input.disk_sessions = vec![disk];
        input.registry = HashMap::from([("sid".to_string(), entry)]);
        let out = build_session_list(&input);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].id, "sid");
    }

    // ── Preservation must not resurrect the dead ─────────────────

    #[test]
    fn a_dead_wild_claude_is_not_preserved_as_a_managed_session() {
        // The scan is the only authority on a wild row's liveness: it
        // re-admits one every cycle while the process lives. Preserving a
        // row it no longer vouches for made a *terminal* claude the user
        // quit reappear as an ACTIVE clash session — Phase 7 finds no pid,
        // so it even loses the Wild badge — and, once back in `previous`,
        // forever.
        let mut wild = make_session("wild-sid", SessionStatus::Running, true);
        wild.source = crate::domain::entities::SessionSource::Wild;
        let synthetic = {
            let mut s = make_session("wild-pid-4242", SessionStatus::Running, true);
            s.source = crate::domain::entities::SessionSource::Wild;
            s.wild_pid = Some(4242);
            s
        };
        let previous = vec![wild, synthetic];

        // Daemon reachable and empty (nothing spawned) — the branch that
        // used to preserve, and the common state while browsing wild rows.
        let mut input = empty_input(&previous);
        input.daemon_infos = Some(Vec::new());
        assert!(build_session_list(&input).is_empty());

        // Same when the daemon is unreachable: no process, no row.
        let mut input = empty_input(&previous);
        input.daemon_infos = None;
        assert!(build_session_list(&input).is_empty());
    }

    #[test]
    fn a_session_the_hooks_report_ended_is_not_preserved() {
        // SessionEnd fired, so the session is over. Preserving it would also
        // freeze its stale status: Phase 3's hook overlay has already run by
        // the time a preserved row is pushed, so it would never go STASHED.
        let previous = vec![make_session("s1", SessionStatus::Waiting, true)];
        let mut input = empty_input(&previous);
        input.daemon_infos = None; // unreachable
        input.hook_statuses = HashMap::from([(
            "s1".to_string(),
            (SessionStatus::Stashed, Some(SystemTime::now())),
        )]);
        assert!(build_session_list(&input).is_empty());
    }

    #[test]
    fn a_daemon_only_session_still_survives_an_unreachable_daemon() {
        // The case preservation exists for, unchanged: clash spawned it, the
        // daemon hiccuped, no hook has said otherwise.
        let previous = vec![make_session("s1", SessionStatus::Waiting, true)];
        let mut input = empty_input(&previous);
        input.daemon_infos = None;
        let out = build_session_list(&input);
        assert_eq!(out.len(), 1);
        assert!(out[0].is_running);
    }

    // ── Multi-cycle stability with empty daemon ─────────────────

    #[test]
    fn test_multi_cycle_stability_empty_daemon() {
        // Simulate 3 refresh cycles: daemon present → empty → present
        let registry = {
            let mut r = HashMap::new();
            r.insert(
                "s1".to_string(),
                make_registry_entry("s1", "sess-1", "/tmp"),
            );
            r
        };
        let disk = vec![make_disk_session("s1", "proj", "summary")];

        // Cycle 1: daemon present, reports s1 running + s2 daemon-only
        let mut input = empty_input(&[]);
        input.disk_sessions = disk.clone();
        input.registry = registry.clone();
        input.daemon_infos = Some(vec![
            make_daemon_info("s1", "/tmp", "running", true),
            make_daemon_info("s2", "/tmp/other", "waiting", true),
        ]);
        let cycle1 = build_session_list(&input);
        assert_eq!(cycle1.len(), 2);

        // Cycle 2: daemon returns empty list (hiccup)
        let mut input2 = empty_input(&cycle1);
        input2.disk_sessions = disk.clone();
        input2.registry = registry.clone();
        input2.daemon_infos = Some(vec![]); // empty, not None
        let cycle2 = build_session_list(&input2);
        // s2 was running+daemon-only → should be preserved
        assert_eq!(cycle2.len(), 2);
        assert!(cycle2.iter().any(|s| s.id == "s2"));

        // Cycle 3: daemon back, reports same sessions
        let mut input3 = empty_input(&cycle2);
        input3.disk_sessions = disk;
        input3.registry = registry;
        input3.daemon_infos = Some(vec![
            make_daemon_info("s1", "/tmp", "running", true),
            make_daemon_info("s2", "/tmp/other", "waiting", true),
        ]);
        let cycle3 = build_session_list(&input3);
        assert_eq!(cycle3.len(), 2);
    }

    // ── Source precedence overlay (Issue 3 / Task 4 / Issue T2) ──

    /// Helper: build a registry-bound session and a registered set so
    /// `filter_by_registry` lets it through.
    fn registered_session(id: &str, cwd: &str) -> (Session, ClashSession) {
        let mut s = make_disk_session(id, "proj", "x");
        s.cwd = Some(cwd.to_string());
        (s, make_registry_entry(id, id, cwd))
    }

    fn wild_with_open_jsonl(pid: u32, session_id: &str) -> crate::application::wild::WildProcess {
        crate::application::wild::WildProcess {
            pid,
            command: "claude".into(),
            cwd: None,
            open_jsonl_session_ids: vec![session_id.to_string()],
            argv_session_ids: Vec::new(),
            started_at: None,
        }
    }

    fn wild_with_argv(pid: u32, session_id: &str) -> crate::application::wild::WildProcess {
        crate::application::wild::WildProcess {
            pid,
            command: format!("claude --resume {}", session_id),
            cwd: None,
            open_jsonl_session_ids: Vec::new(),
            argv_session_ids: vec![session_id.to_string()],
            started_at: None,
        }
    }

    fn wild_bare(pid: u32, cwd: &str) -> crate::application::wild::WildProcess {
        crate::application::wild::WildProcess {
            pid,
            command: "claude".into(),
            cwd: Some(cwd.to_string()),
            open_jsonl_session_ids: Vec::new(),
            argv_session_ids: Vec::new(),
            started_at: None,
        }
    }

    #[test]
    fn source_precedence_daemon_wins_over_wild() {
        // Session is in BOTH daemon_infos and wild_processes — Daemon
        // dominance must hold, otherwise we'd badge a daemon-managed
        // session as wild and offer takeover on it.
        let (s, entry) = registered_session("sid", "/repo");
        let registry = HashMap::from([(s.id.clone(), entry)]);
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.disk_sessions = vec![s];
        input.registry = registry;
        input.daemon_infos = Some(vec![make_daemon_info("sid", "/repo", "running", true)]);
        input.wild_processes = vec![wild_with_open_jsonl(99, "sid")];

        let out = build_session_list(&input);
        let row = out.iter().find(|r| r.id == "sid").expect("sid present");
        assert_eq!(row.source, crate::domain::entities::SessionSource::Daemon);
    }

    #[test]
    fn source_precedence_external_when_in_set_and_pid_match() {
        // Session is in externally_opened AND wild_processes finds the
        // PID — must badge as External, not Wild.
        let (s, entry) = registered_session("sid", "/repo");
        let registry = HashMap::from([(s.id.clone(), entry)]);
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.disk_sessions = vec![s];
        input.registry = registry;
        input.wild_processes = vec![wild_with_open_jsonl(123, "sid")];
        input.externally_opened = HashSet::from(["sid".to_string()]);

        let out = build_session_list(&input);
        let row = out.iter().find(|r| r.id == "sid").expect("sid present");
        assert_eq!(row.source, crate::domain::entities::SessionSource::External);
    }

    #[test]
    fn source_precedence_daemon_wins_when_also_externally_opened() {
        // The `o` path: opening a session externally runs
        // ensure_daemon_session, so the row is BOTH daemon-managed and in
        // externally_opened. It must stay Daemon (not External) so it keeps
        // its normal lifecycle section and no takeover confirm — the ⊞ tab
        // indicator is applied separately in the view from externally_opened.
        let (s, entry) = registered_session("sid", "/repo");
        let registry = HashMap::from([(s.id.clone(), entry)]);
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.disk_sessions = vec![s];
        input.registry = registry;
        input.daemon_infos = Some(vec![make_daemon_info("sid", "/repo", "running", true)]);
        input.externally_opened = HashSet::from(["sid".to_string()]);

        let out = build_session_list(&input);
        let row = out.iter().find(|r| r.id == "sid").expect("sid present");
        assert_eq!(row.source, crate::domain::entities::SessionSource::Daemon);
        assert_eq!(
            row.display_section(),
            crate::domain::entities::SessionSection::Active
        );
    }

    #[test]
    fn source_precedence_restart_self_heal_externally_opened_alone_demotes_to_unknown() {
        // After a clash restart externally_opened is empty BUT a wild
        // process for the session may still be alive — the row must
        // show as Wild, not "stuck External" (which we'd never recover
        // from). Conversely, if externally_opened says yes but wild
        // detection finds no PID, the External condition fails and we
        // fall through to Unknown (process is gone).
        let (s, entry) = registered_session("sid", "/repo");
        let registry = HashMap::from([(s.id.clone(), entry)]);
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.disk_sessions = vec![s];
        input.registry = registry;
        // externally_opened says yes; wild_processes empty (no live PID).
        input.externally_opened = HashSet::from(["sid".to_string()]);

        let out = build_session_list(&input);
        let row = out.iter().find(|r| r.id == "sid").expect("sid present");
        assert_eq!(row.source, crate::domain::entities::SessionSource::Unknown);
    }

    #[test]
    fn source_precedence_wild_when_pid_match_only() {
        // Wild PID matches but the session was never externally_opened —
        // this is the bare `claude` case. Must badge as Wild.
        let (s, entry) = registered_session("sid", "/repo");
        let registry = HashMap::from([(s.id.clone(), entry)]);
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.disk_sessions = vec![s];
        input.registry = registry;
        input.wild_processes = vec![wild_with_open_jsonl(444, "sid")];

        let out = build_session_list(&input);
        let row = out.iter().find(|r| r.id == "sid").expect("sid present");
        assert_eq!(row.source, crate::domain::entities::SessionSource::Wild);
    }

    #[test]
    fn admit_wild_disk_session_not_in_registry() {
        // The user runs `claude` in a terminal outside clash. Its JSONL
        // exists on disk but it's NOT in clash's registry, so the
        // registry filter in Phase 1 would normally drop it. The wild
        // scan finds the process holding the JSONL open — Phase 5.5
        // must admit the session so it appears in the list as Wild.
        let mut s = make_disk_session("wild-sid", "p", "x");
        s.cwd = Some("/repo".into());
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.disk_sessions = vec![s];
        // Empty registry → Phase 1 returns Vec::new(). Without Phase 5.5
        // the session never enters the list.
        input.wild_processes = vec![wild_with_open_jsonl(777, "wild-sid")];

        let out = build_session_list(&input);
        let row = out
            .iter()
            .find(|r| r.id == "wild-sid")
            .expect("wild-sid must be admitted by Phase 5.5");
        assert_eq!(row.source, crate::domain::entities::SessionSource::Wild);
        assert_eq!(row.wild_pid, Some(777));
    }

    #[test]
    fn admit_wild_disk_session_via_argv_when_no_fd() {
        // Regression test for the bug fixed alongside the :external
        // filter: in production, Claude Code opens its .jsonl with
        // append-and-close, so lsof never reports it as held — the
        // fd-derived `open_jsonl_session_ids` is empty. Argv parsing
        // of `claude --resume <id>` is the path that actually finds
        // wild sessions on real users' machines.
        let mut s = make_disk_session("argv-sid", "p", "x");
        s.cwd = Some("/repo".into());
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.disk_sessions = vec![s];
        // Empty registry (Phase 1 returns Vec::new()); empty
        // `open_jsonl_session_ids` (the real-world case); the only
        // signal is `argv_session_ids` populated by parse_ps_line.
        input.wild_processes = vec![wild_with_argv(8601, "argv-sid")];

        let out = build_session_list(&input);
        let row = out
            .iter()
            .find(|r| r.id == "argv-sid")
            .expect("argv-sid must be admitted by Phase 5.5 via argv");
        assert_eq!(row.source, crate::domain::entities::SessionSource::Wild);
        assert_eq!(row.wild_pid, Some(8601));
    }

    #[test]
    fn synthesize_emits_row_for_bare_claude_with_no_match() {
        // The user's case: a bare `claude` process running in a project
        // that clash has no registry entry for. Phase 5.5 admit doesn't
        // run (no fd/argv ids), correlate-by-cwd in Phase 7 finds nothing
        // (sessions list is empty). Phase 7.5 must surface the live PID.
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.wild_processes = vec![wild_bare(
            12345,
            "/Users/adelvecchio/Documents/workspace/alumni_connect",
        )];

        let out = build_session_list(&input);
        let row = out
            .iter()
            .find(|r| r.id == "wild-pid-12345")
            .expect("synthetic row for bare claude must exist");
        assert_eq!(row.source, crate::domain::entities::SessionSource::Wild);
        assert_eq!(row.wild_pid, Some(12345));
        assert!(row.is_running);
        assert_eq!(row.status, crate::domain::entities::SessionStatus::Running);
        assert_eq!(
            row.cwd.as_deref(),
            Some("/Users/adelvecchio/Documents/workspace/alumni_connect")
        );
        assert_eq!(row.project, "alumni_connect");
        assert_eq!(
            row.display_section(),
            crate::domain::entities::SessionSection::External
        );
        // No real session id → takeover refused so the confirm won't
        // promise an action we cannot perform.
        assert!(row.is_synthetic_wild());
        assert!(row.takeover_pid().is_err());
    }

    #[test]
    fn synthesize_skips_when_argv_already_matched_a_real_session() {
        // Daemon-spawned claude carries `--session-id X` in argv — the
        // existing fd/argv path already claims it via Phase 7. We must
        // NOT also emit a synthetic row for the same PID, otherwise
        // every clash-managed session would get a duplicate.
        let (s, entry) = registered_session("real-sid", "/repo");
        let registry = HashMap::from([(s.id.clone(), entry)]);
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.disk_sessions = vec![s];
        input.registry = registry;
        input.wild_processes = vec![wild_with_argv(7777, "real-sid")];

        let out = build_session_list(&input);
        assert!(
            !out.iter().any(|r| r.id == "wild-pid-7777"),
            "argv-claimed PID must not produce a synthetic row"
        );
        // The real session is in the list with wild_pid attached.
        let real = out
            .iter()
            .find(|r| r.id == "real-sid")
            .expect("real-sid present");
        assert_eq!(real.wild_pid, Some(7777));
    }

    #[test]
    fn synthesize_skips_when_unique_cwd_match_exists() {
        // Bare claude in a cwd where exactly one disk session lives —
        // `correlate_wild_to_sessions`'s cwd-fallback already claims it,
        // so the row is Wild on the real session id, not synthetic.
        let (s, entry) = registered_session("only-one", "/lonely");
        let registry = HashMap::from([(s.id.clone(), entry)]);
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.disk_sessions = vec![s];
        input.registry = registry;
        input.wild_processes = vec![wild_bare(8888, "/lonely")];

        let out = build_session_list(&input);
        assert!(
            !out.iter().any(|r| r.id == "wild-pid-8888"),
            "unique-cwd-claimed PID must not produce a synthetic row"
        );
    }

    #[test]
    fn bare_claude_in_shared_cwd_associates_with_latest_conversation() {
        // Two disk sessions in same cwd → the bare claude is dynamically
        // associated with the most recently modified conversation; no
        // synthetic PID row is emitted.
        let (mut a, ea) = registered_session("disk-a", "/shared");
        a.last_modified = "2026-06-10 09:00".to_string();
        let (mut b, eb) = registered_session("disk-b", "/shared");
        b.last_modified = "2026-06-11 14:30".to_string();
        let registry = HashMap::from([(a.id.clone(), ea), (b.id.clone(), eb)]);
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.disk_sessions = vec![a, b];
        input.registry = registry;
        input.wild_processes = vec![wild_bare(9999, "/shared")];

        let out = build_session_list(&input);
        assert!(
            !out.iter().any(|r| r.id == "wild-pid-9999"),
            "latest-conv association must prevent the synthetic row"
        );
        let latest = out.iter().find(|r| r.id == "disk-b").unwrap();
        assert_eq!(latest.source, crate::domain::entities::SessionSource::Wild);
        assert_eq!(latest.wild_pid, Some(9999));
        let older = out.iter().find(|r| r.id == "disk-a").unwrap();
        assert_eq!(older.wild_pid, None);
    }

    #[test]
    fn bare_claude_admits_latest_unregistered_disk_conversation() {
        // No registry entry at all (clash never saw this project) — the
        // latest disk conversation in the process cwd is admitted and
        // associated, so the wild row is attachable instead of a dead
        // PID-only synthetic.
        let mut a = make_disk_session("disk-old", "proj", "x");
        a.project_path = "/shared".to_string();
        a.last_modified = "2026-06-10 09:00".to_string();
        let mut b = make_disk_session("disk-new", "proj", "x");
        b.project_path = "/shared".to_string();
        b.last_modified = "2026-06-11 14:30".to_string();
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.disk_sessions = vec![a, b];
        input.wild_processes = vec![wild_bare(7777, "/shared")];

        let out = build_session_list(&input);
        assert!(
            !out.iter().any(|r| r.id == "wild-pid-7777"),
            "admission must prevent the synthetic row"
        );
        let admitted = out.iter().find(|r| r.id == "disk-new").unwrap();
        assert_eq!(
            admitted.source,
            crate::domain::entities::SessionSource::Wild
        );
        assert_eq!(admitted.wild_pid, Some(7777));
        assert_eq!(admitted.cwd.as_deref(), Some("/shared"));
        assert!(
            !out.iter().any(|r| r.id == "disk-old"),
            "only the latest conversation is admitted"
        );
    }

    #[test]
    fn a_bare_claude_beside_a_running_clash_session_is_listed() {
        // clash runs a session in /repo; the user starts `claude` by hand in
        // the same folder. The clash row keeps its PTY, and the outside
        // process still gets a row of its own.
        let (mut ours, entry) = registered_session("ours", "/repo");
        ours.last_modified = "2026-06-11 14:30".to_string();
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.disk_sessions = vec![ours];
        input.registry = HashMap::from([("ours".to_string(), entry)]);
        input.daemon_infos = Some(vec![make_daemon_info("ours", "/repo", "running", true)]);
        input.wild_processes = vec![wild_bare(4242, "/repo")];

        let out = build_session_list(&input);
        let row = out.iter().find(|r| r.id == "ours").unwrap();
        assert_eq!(row.source, crate::domain::entities::SessionSource::Daemon);
        assert!(
            out.iter().any(|r| r.wild_pid == Some(4242)),
            "the outside process is listed: {:?}",
            out.iter().map(|r| &r.id).collect::<Vec<_>>()
        );
    }

    #[test]
    fn synthesize_idempotent_across_cycles() {
        // Two ticks in a row with the same wild process — the synthetic
        // row from cycle 1 must not be duplicated in cycle 2 (id-keyed
        // dedup catches it).
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.wild_processes = vec![wild_bare(123, "/a")];
        let cycle1 = build_session_list(&input);
        assert_eq!(cycle1.iter().filter(|r| r.id == "wild-pid-123").count(), 1);

        let mut input2 = empty_input(&cycle1);
        input2.wild_processes = vec![wild_bare(123, "/a")];
        let cycle2 = build_session_list(&input2);
        assert_eq!(
            cycle2.iter().filter(|r| r.id == "wild-pid-123").count(),
            1,
            "synthetic row must not duplicate across refresh cycles"
        );
    }

    #[test]
    fn admit_wild_disk_session_idempotent_when_already_present() {
        // Same session in BOTH registry and wild_processes — must not
        // duplicate the row.
        let (s, entry) = registered_session("sid", "/repo");
        let registry = HashMap::from([(s.id.clone(), entry)]);
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.disk_sessions = vec![s];
        input.registry = registry;
        input.wild_processes = vec![wild_with_open_jsonl(444, "sid")];

        let out = build_session_list(&input);
        assert_eq!(out.iter().filter(|r| r.id == "sid").count(), 1);
    }

    #[test]
    fn source_precedence_unknown_when_no_signals() {
        let (s, entry) = registered_session("sid", "/repo");
        let registry = HashMap::from([(s.id.clone(), entry)]);
        let prev = vec![];
        let mut input = empty_input(&prev);
        input.disk_sessions = vec![s];
        input.registry = registry;
        // No daemon, no wild, no external.

        let out = build_session_list(&input);
        let row = out.iter().find(|r| r.id == "sid").expect("sid present");
        assert_eq!(row.source, crate::domain::entities::SessionSource::Unknown);
    }
}
