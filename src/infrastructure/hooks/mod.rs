//! Agent hooks integration for instant session status detection: a hook
//! script for Claude Code, a status extension for OMP (`omp-status.js`) and a
//! status plugin for Hermes (`hermes-status.py`), all writing the same status
//! files.
//!
//! Everything clash needs lives in clash's own data directory
//! (`~/.clash/`): the status/name state files, the hook script, and
//! the settings file that registers it. Sessions get the hooks because the
//! daemon passes `--settings <that file>` when it spawns `claude` — clash
//! writes no file it does not own.
//!
//! Registration used to be merged into `~/.claude/settings.local.json`.
//! Claude Code does not load that file: the settings it reads are
//! `~/.claude/settings.json` plus the project's `.claude/settings.json` and
//! `.claude/settings.local.json`. A hook registered there therefore never
//! fired, and clash never learned a session had started thinking, gone idle
//! or blocked on a permission prompt — every row stayed pinned at the
//! `starting` clash itself wrote at spawn. `--settings` is immune to that:
//! the path is explicit, so which files Claude Code searches cannot matter.
//! See `docs/hooks.md`.

pub mod registry;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use crate::domain::entities::{SessionStatus, UsageLimit};
use crate::infrastructure::config::Config;
use crate::infrastructure::fs::atomic::write_atomic;
use crate::infrastructure::fs::dir_cache::DirCache;

/// Subdirectories under the clash data dir.
const STATUS_DIR: &str = "status";
const NAMES_DIR: &str = "names";
const LIMITS_DIR: &str = "limits";
const PROJECT_NAMES_DIR: &str = "project-names";
const HOOKS_DIR: &str = "hooks";
const HOOK_SCRIPT_NAME: &str = "status-hook.sh";
/// Settings file clash owns outright and hands to `claude --settings`.
const HOOK_SETTINGS_NAME: &str = "settings.json";
/// Extension clash owns outright and hands to `omp -e` — the OMP
/// counterpart of the hook script + settings pair.
const OMP_EXTENSION_NAME: &str = "omp-status.js";
/// Source of that extension; `{DATA_DIR}` is replaced at install time.
const OMP_EXTENSION_TEMPLATE: &str = include_str!("omp-status.js");
/// Source of the Hermes status plugin's `__init__.py`; `{DATA_DIR}` likewise.
const HERMES_PLUGIN_TEMPLATE: &str = include_str!("hermes-status.py");
/// The Hermes plugin's manifest.
const HERMES_PLUGIN_MANIFEST: &str = "name: clash-status\nversion: \"1.0\"\n\
description: Session status for clash (thinking, waiting, blocked on an approval)\n\
provides_hooks:\n  - on_session_open\n  - pre_llm_call\n  - on_session_end\n  \
- pre_approval_request\n  - post_approval_response\n  - on_human_input_request\n  \
- on_human_input_resolved\n  - on_session_finalize\n  - api_request_error\n  \
- post_api_request\n";

/// The hook script that Claude Code calls on lifecycle events.
/// It reads JSON from stdin, extracts event + session_id, and writes
/// a status file atomically to the clash data directory.
///
/// NOTE: The DATA_DIR placeholder is replaced at install time with the
/// actual clash data directory path.
const HOOK_SCRIPT_TEMPLATE: &str = r#"#!/bin/sh
# clash status hook — called by Claude Code on lifecycle events.
# Writes session status to {DATA_DIR}/status/{session_id}.
input=$(cat)
event=$(printf '%s' "$input" | grep -o '"hook_event_name":"[^"]*"' | head -1 | cut -d'"' -f4)
sid=$(printf '%s' "$input" | grep -o '"session_id":"[^"]*"' | head -1 | cut -d'"' -f4)
[ -z "$sid" ] && exit 0
case "$event" in
  UserPromptSubmit|PostToolUse|PostToolUseFailure) status="thinking" ;;
  Stop) status="waiting" ;;
  SessionEnd) status="idle" ;;
  PermissionRequest) status="prompting" ;;
  SessionStart)
    # A compaction is no start: the session keeps the status it had.
    printf '%s' "$input" | grep -q '"source":"compact"' && exit 0
    status="starting" ;;
  *) exit 0 ;;
esac
dir="{DATA_DIR}/status"
mkdir -p "$dir"
tmp=$(mktemp "$dir/.tmp.XXXXXX")
printf '{"status":"%s","session_id":"%s"}' "$status" "$sid" > "$tmp"
mv "$tmp" "$dir/$sid"
# Keeper hook wakes: one JSON line per event, only while a keeper listens
# (the keeper engine creates and removes events/.on).
if [ -f "{DATA_DIR}/events/.on" ]; then
  case "$event" in
    Stop|PostToolUseFailure|PermissionRequest|SessionEnd|SessionStart)
      ecwd=$(printf '%s' "$input" | grep -o '"cwd":"[^"]*"' | head -1 | cut -d'"' -f4)
      etool=$(printf '%s' "$input" | grep -o '"tool_name":"[^"]*"' | head -1 | cut -d'"' -f4)
      printf '{"at":%s,"event":"%s","sid":"%s","cwd":"%s","tool":"%s"}\n' \
        "$(date +%s)" "$event" "$sid" "$ecwd" "$etool" >> "{DATA_DIR}/events/$(date +%Y%m%d).jsonl"
      ;;
  esac
fi
# On SessionStart from /clear, inherit the previous session name with suffix
# and update the clash session registry to link the new session ID.
if [ "$event" = "SessionStart" ]; then
  source=$(printf '%s' "$input" | grep -o '"source":"[^"]*"' | head -1 | cut -d'"' -f4)
  if [ "$source" = "clear" ]; then
    cwd=$(printf '%s' "$input" | grep -o '"cwd":"[^"]*"' | head -1 | cut -d'"' -f4)
    if [ -n "$cwd" ]; then
      encoded_cwd=$(printf '%s' "$cwd" | tr '/' '-')
      pdir="{DATA_DIR}/project-names"
      old_name=""
      [ -f "$pdir/$encoded_cwd" ] && old_name=$(cat "$pdir/$encoded_cwd")
      if [ -n "$old_name" ]; then
        base=$(printf '%s' "$old_name" | sed 's/-[0-9][0-9]*$//')
        suffix=$(printf '%s' "$old_name" | grep -o -- '-[0-9][0-9]*$' | tr -d '-')
        if [ -n "$suffix" ]; then
          new_suffix=$((suffix + 1))
        else
          new_suffix=2
        fi
        new_name="${base}-${new_suffix}"
        ndir="{DATA_DIR}/names"
        mkdir -p "$ndir"
        ntmp=$(mktemp "$ndir/.tmp.XXXXXX")
        printf '%s' "$new_name" > "$ntmp"
        mv "$ntmp" "$ndir/$sid"
        ptmp=$(mktemp "$pdir/.tmp.XXXXXX")
        printf '%s' "$new_name" > "$ptmp"
        mv "$ptmp" "$pdir/$encoded_cwd"
      fi
      # Update clash session registry: find the entry matching this cwd
      # and replace its claude_session_id with the new session ID. Values go
      # in as arguments, never spliced into the program text.
      if [ -f "{DATA_DIR}/sessions.json" ] && command -v python3 >/dev/null 2>&1; then
        python3 - "{DATA_DIR}" "$sid" "$cwd" <<'PY' || true
import json, os, sys, tempfile, time
data, sid, cwd = sys.argv[1:4]
reg_path = os.path.join(data, 'sessions.json')
lock = reg_path + '.lock'

# clash's registry lock (src/infrastructure/fs/lock.rs): O_EXCL, retry every
# 20 ms, stale after 30 s, broken after 2 s, removed when done.
deadline = time.time() + 2
while True:
    try:
        os.close(os.open(lock, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o644))
        break
    except FileExistsError:
        try:
            if time.time() - os.path.getmtime(lock) > 30:
                os.remove(lock)
                continue
        except OSError:
            continue
        if time.time() >= deadline:
            try: os.remove(lock)
            except OSError: pass
            continue
        time.sleep(0.02)
try:
    try:
        with open(reg_path) as f: reg = json.load(f)
    except (OSError, ValueError):
        sys.exit(0)
    cands = [(k, v) for k, v in reg.items()
             if (v.get('cwd', '') or '').rstrip('/') == cwd.rstrip('/')
             and k != sid and (v.get('claude_session_id') or '') != sid]
    if not cands:
        sys.exit(0)
    def last_seen(kv):
        k, v = kv
        best = -1.0
        for i in (v.get('claude_session_id') or '', k):
            try: best = max(best, os.path.getmtime(os.path.join(data, 'status', i))) if i else best
            except OSError: pass
        return (best, k)
    # Several sessions can share a cwd, and only one of them was cleared:
    # the one whose status file this hook touched last. The key breaks ties.
    k, v = max(cands, key=last_seen)
    new_entry = dict(v)
    new_entry['claude_session_id'] = sid
    new_entry['session_id'] = sid
    # The old key joins the lineage, so an id persisted elsewhere (a GUI
    # pane) resolves forward to this session.
    prev = list(new_entry.get('previous_ids') or [])
    if k not in prev:
        prev.append(k)
    new_entry['previous_ids'] = prev
    del reg[k]
    reg[sid] = new_entry
    fd, tmp = tempfile.mkstemp(dir=data, prefix='.tmp.')
    try:
        with os.fdopen(fd, 'w') as f: json.dump(reg, f, indent=2)
        os.replace(tmp, reg_path)
    except Exception:
        try: os.remove(tmp)
        except OSError: pass
finally:
    try: os.remove(lock)
    except OSError: pass
PY
      fi
    fi
  fi
fi
"#;

/// Get the clash data directory path.
fn clash_data_dir() -> PathBuf {
    Config::clash_data_dir()
}

/// Install every agent CLI's status hook (`Runtime::install_status_hook`)
/// into clash's own data dir, beside the status directories they write.
/// Safe to call multiple times — idempotent. A failure is one agent's: the
/// others are still installed, and the first error is returned.
pub fn install_status_hooks(agents: &crate::infrastructure::agent::Agents) -> std::io::Result<()> {
    let data_dir = clash_data_dir();
    std::fs::create_dir_all(data_dir.join(STATUS_DIR))?;
    std::fs::create_dir_all(data_dir.join(NAMES_DIR))?;
    std::fs::create_dir_all(data_dir.join(PROJECT_NAMES_DIR))?;
    let mut first = None;
    for runtime in crate::infrastructure::harness::all() {
        if let Err(e) = runtime.install_status_hook(agents.settings(runtime.kind())) {
            tracing::warn!(
                "{}: status hook not installed: {}",
                runtime.kind().as_str(),
                e
            );
            first.get_or_insert(e);
        }
    }
    first.map_or(Ok(()), Err)
}

/// Install Claude Code's hook script and the settings file that registers it.
/// Safe to call multiple times — idempotent.
///
/// Both go to clash's own data dir (`~/.clash/hooks/`); the daemon
/// points `claude --settings` at the settings file. `claude_dir` is only
/// read from, to clear the registration older versions left in
/// `settings.local.json`.
pub fn install_hooks(claude_dir: &Path) -> std::io::Result<()> {
    let data_dir = clash_data_dir();

    // 1. Write the hook script (to clash data dir)
    let hooks_dir = data_dir.join(HOOKS_DIR);
    std::fs::create_dir_all(&hooks_dir)?;
    let script_path = hooks_dir.join(HOOK_SCRIPT_NAME);
    let script_content = HOOK_SCRIPT_TEMPLATE.replace("{DATA_DIR}", &data_dir.to_string_lossy());
    std::fs::write(&script_path, script_content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))?;
    }

    // 2. Ensure state directories exist (in clash data dir)
    std::fs::create_dir_all(data_dir.join(STATUS_DIR))?;
    std::fs::create_dir_all(data_dir.join(NAMES_DIR))?;
    std::fs::create_dir_all(data_dir.join(PROJECT_NAMES_DIR))?;

    // 3. Write the settings file the daemon hands to `--settings`. clash owns
    //    it outright, so it is generated rather than merged — but only when
    //    the bytes actually change, because the config dir is watched and a
    //    rewrite per startup would wake the watcher for nothing.
    let settings_path = hook_settings_path();
    let desired = serde_json::to_string_pretty(&build_hook_settings(&script_path))?;
    let current = std::fs::read_to_string(&settings_path).unwrap_or_default();
    if current != desired {
        write_atomic(&settings_path, desired.as_bytes())?;
    }

    // 4. Withdraw the registration older versions merged into
    //    `~/.claude/settings.local.json`. Claude Code never reads it, so the
    //    entries are dead weight — and leaving them would have a downgraded
    //    clash silently depend on a file that does nothing.
    remove_legacy_hook_settings(claude_dir);

    Ok(())
}

/// Write the status extension the daemon passes to `omp -e`, only when its
/// bytes change (the hooks dir is watched).
pub fn install_omp_extension() -> std::io::Result<()> {
    let data_dir = clash_data_dir();
    let ext_path = omp_extension_path();
    if let Some(dir) = ext_path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let desired = OMP_EXTENSION_TEMPLATE.replace("{DATA_DIR}", &data_dir.to_string_lossy());
    if std::fs::read_to_string(&ext_path).unwrap_or_default() != desired {
        write_atomic(&ext_path, desired.as_bytes())?;
    }
    Ok(())
}

/// Startup, both frontends: write the status plugin, then on a background
/// thread enable it through Hermes's own `hermes plugins enable` when Hermes
/// has never been told about it (in neither `plugins.enabled` nor
/// `plugins.disabled`), or have the running gateway load a new version of it.
/// clash never edits Hermes's config, and a plugin the user disabled stays
/// disabled. Returns the state found, `None` when Hermes is not installed.
pub fn ensure_hermes_plugin(
    hermes_home: &Path,
    hermes_bin: &str,
) -> std::io::Result<Option<crate::infrastructure::hermes::PluginState>> {
    use crate::infrastructure::hermes::{self, PluginState};
    let Some(updated) = install_hermes_plugin(hermes_home)? else {
        return Ok(None);
    };
    let state = hermes::plugin_state(hermes_home);
    let (home, bin) = (hermes_home.to_path_buf(), hermes_bin.to_string());
    match state {
        PluginState::Unset => in_background("hermes-plugin-enable", move || {
            // Generous: Hermes may install its Python dependencies first.
            match hermes::enable_plugin(&bin, &home, std::time::Duration::from_secs(180)) {
                Ok(()) => tracing::info!("Hermes: enabled clash's status plugin"),
                Err(e) => tracing::warn!(
                    "Hermes: clash's status plugin not enabled ({e}) — run \
                     `hermes plugins enable clash-status`"
                ),
            }
        }),
        PluginState::On if updated => {
            in_background(
                "hermes-plugin-reload",
                move || match hermes::reload_plugins(&home, std::time::Duration::from_secs(30)) {
                    Ok(true) => tracing::info!("Hermes: loaded the new status plugin"),
                    Ok(false) => {}
                    Err(e) => tracing::warn!(
                        "Hermes: the new status plugin is not loaded yet ({e}) — run \
                     `hermes gateway restart`"
                    ),
                },
            )
        }
        _ => {}
    }
    Ok(Some(state))
}

fn in_background(name: &str, work: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new().name(name.into()).spawn(work);
    if let Err(e) = spawned {
        tracing::warn!("{name} not started: {e}");
    }
}

/// Write clash's status plugin into `<hermes_home>/plugins/clash-status/`, when
/// Hermes is installed (its home exists; `None` otherwise) — only the bytes
/// that changed. Hermes loads it only once `plugins.enabled` lists it (see
/// [`ensure_hermes_plugin`]). Returns whether anything changed.
pub fn install_hermes_plugin(hermes_home: &Path) -> std::io::Result<Option<bool>> {
    if !hermes_home.is_dir() {
        return Ok(None);
    }
    let dir = hermes_home
        .join("plugins")
        .join(crate::infrastructure::hermes::PLUGIN_NAME);
    std::fs::create_dir_all(&dir)?;
    let init = HERMES_PLUGIN_TEMPLATE.replace("{DATA_DIR}", &clash_data_dir().to_string_lossy());
    let mut updated = false;
    for (name, body) in [
        ("plugin.yaml", HERMES_PLUGIN_MANIFEST),
        ("__init__.py", init.as_str()),
    ] {
        let path = dir.join(name);
        if std::fs::read_to_string(&path).unwrap_or_default() != body {
            write_atomic(&path, body.as_bytes())?;
            updated = true;
        }
    }
    Ok(Some(updated))
}

/// Path of the settings file that registers clash's hooks — what the daemon
/// passes to `claude --settings`.
pub fn hook_settings_path() -> PathBuf {
    clash_data_dir().join(HOOKS_DIR).join(HOOK_SETTINGS_NAME)
}

/// Path of the status extension the daemon passes to `omp -e`.
pub fn omp_extension_path() -> PathBuf {
    clash_data_dir().join(HOOKS_DIR).join(OMP_EXTENSION_NAME)
}

/// Get the path to the status directory (for FS watcher).
pub fn status_dir() -> PathBuf {
    clash_data_dir().join(STATUS_DIR)
}

/// Save a session name to disk so it survives daemon restarts.
/// Also persists a project->name mapping so the hook script can inherit
/// the name when `/clear` creates a new session in the same project.
pub fn save_session_name(session_id: &str, name: &str, cwd: Option<&str>) {
    let data_dir = clash_data_dir();

    // Replaced, never written in place: `read_all_session_names` relies on it.
    let _ = write_atomic(&data_dir.join(NAMES_DIR).join(session_id), name.as_bytes());

    if let Some(cwd) = cwd {
        let pdir = data_dir.join(PROJECT_NAMES_DIR);
        let _ = std::fs::create_dir_all(&pdir);
        let encoded = encode_cwd(cwd);
        let _ = std::fs::write(pdir.join(encoded), name);
    }
}

/// Encode a CWD path to a safe filename (matching the hook script's `tr '/' '-'`).
fn encode_cwd(cwd: &str) -> String {
    cwd.replace('/', "-")
}

/// Every saved session name, by session id. Only changed files are read.
pub fn read_all_session_names() -> HashMap<String, String> {
    static NAMES: LazyLock<Mutex<DirCache<String>>> = LazyLock::new(Mutex::default);
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    names.refresh(&clash_data_dir().join(NAMES_DIR), |name, _| {
        Some(name.to_string()).filter(|n| !n.is_empty())
    });
    names
        .values()
        .map(|(id, name)| (id.to_string(), name.clone()))
        .collect()
}

/// Write a specific status for a session (e.g. "idle").
pub fn write_session_status(session_id: &str, status: &str) {
    let dir = clash_data_dir().join(STATUS_DIR);
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(session_id);
    let json = format!(r#"{{"status":"{}","session_id":"{}"}}"#, status, session_id);
    let _ = write_atomic(&path, json.as_bytes());
}

/// A session's status and when it was written, to compare with its transcript.
type StampedStatus = (SessionStatus, Option<SystemTime>);

/// Every session's status, by session id. Only changed files are read.
pub fn read_all_statuses() -> HashMap<String, StampedStatus> {
    static STATUSES: LazyLock<Mutex<DirCache<(String, StampedStatus)>>> =
        LazyLock::new(Mutex::default);
    let mut statuses = STATUSES.lock().unwrap_or_else(|e| e.into_inner());
    statuses.refresh(&status_dir(), |content, written_at| {
        let (id, status) = parse_status(content)?;
        Some((id, (status, Some(written_at))))
    });
    statuses.values().map(|(_, entry)| entry.clone()).collect()
}

/// The usage limit each Hermes session stopped on, by session id, as clash's
/// plugin noted it.
pub fn read_hermes_limits() -> HashMap<String, UsageLimit> {
    static LIMITS: LazyLock<Mutex<DirCache<(String, UsageLimit)>>> = LazyLock::new(Mutex::default);
    let mut limits = LIMITS.lock().unwrap_or_else(|e| e.into_inner());
    limits.refresh(&clash_data_dir().join(LIMITS_DIR), |content, _| {
        let note: serde_json::Value = serde_json::from_str(content).ok()?;
        let id = note.get("session_id")?.as_str()?.to_string();
        Some((id, crate::application::usage_limit::hermes(&note)?))
    });
    limits.values().map(|(_, entry)| entry.clone()).collect()
}

/// The session id and status of one status file (pure).
fn parse_status(content: &str) -> Option<(String, SessionStatus)> {
    let val: serde_json::Value = serde_json::from_str(content).ok()?;
    let id = val
        .get("session_id")?
        .as_str()
        .filter(|id| !id.is_empty())?;
    let status = val.get("status")?.as_str()?.parse().ok()?;
    Some((id.to_string(), status))
}

/// The statuses last seen by a watcher of [`status_dir`]. An agent writes the
/// same status again after every tool call, which changes nothing.
#[derive(Default)]
pub struct SeenStatuses(HashMap<String, SessionStatus>);

impl SeenStatuses {
    /// Whether the files written at `paths` give a session another status.
    pub fn changed(&mut self, paths: &[PathBuf]) -> bool {
        let mut changed = false;
        for path in paths {
            let Some((id, status)) = std::fs::read_to_string(path)
                .ok()
                .and_then(|content| parse_status(&content))
            else {
                continue;
            };
            changed |= self.0.insert(id, status) != Some(status);
        }
        changed
    }
}

/// Marker file name for sessions stashed during quit.
/// Written atomically before process termination so that startup can trust it
/// even if dying Claude processes overwrite the status files.
const QUIT_STASHED_FILE: &str = "quit_stashed.json";

/// Write a marker file listing session IDs that were stashed during quit.
/// This survives the race where dying Claude processes overwrite "idle" with "waiting".
pub fn write_quit_stashed(session_ids: &[String]) {
    let path = clash_data_dir().join(QUIT_STASHED_FILE);
    if let Ok(json) = serde_json::to_string(session_ids) {
        let _ = write_atomic(&path, json.as_bytes());
    }
}

/// Read and delete the quit stash marker file. Returns session IDs that were
/// stashed during the previous quit, or an empty vec if no marker exists.
pub fn take_quit_stashed() -> Vec<String> {
    let path = clash_data_dir().join(QUIT_STASHED_FILE);
    let ids = match std::fs::read_to_string(&path) {
        Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    // Clean up marker file
    let _ = std::fs::remove_file(&path);
    ids
}

/// The hook registration clash hands to `claude --settings`.
///
/// Pure — the whole file, generated from the script path. `--settings`
/// merges with the settings Claude Code loads on its own rather than
/// replacing them, so naming only clash's own handlers here leaves the
/// user's hooks, permissions and env untouched.
fn build_hook_settings(script_path: &Path) -> serde_json::Value {
    let handler = serde_json::json!({
        "type": "command",
        "command": script_path.to_string_lossy(),
        "async": true
    });

    let mut hooks = serde_json::Map::new();
    // Events that don't use matchers.
    for event in ["UserPromptSubmit", "Stop", "SessionStart", "SessionEnd"] {
        hooks.insert(
            event.to_string(),
            serde_json::json!([{ "hooks": [handler] }]),
        );
    }
    // Events that use matchers (need "*" to match all tools).
    for event in ["PostToolUse", "PostToolUseFailure", "PermissionRequest"] {
        hooks.insert(
            event.to_string(),
            serde_json::json!([{ "matcher": "*", "hooks": [handler] }]),
        );
    }

    serde_json::json!({ "hooks": hooks })
}

/// True when `command` is some clash `status-hook.sh`.
///
/// Matches on the trailing `hooks/status-hook.sh` under a `clash` directory
/// rather than on the current data dir, so an entry left by a run with a
/// different data dir (the GUI's app-support path, an isolated `HOME`) is
/// recognised as clash's own and cleaned up too.
fn is_clash_hook_command(command: &str) -> bool {
    command.contains("clash/hooks/") && command.ends_with(HOOK_SCRIPT_NAME)
}

/// Strip every clash hook handler from a parsed settings document, pruning
/// the groups, events and the `hooks` key itself once they are empty.
/// Returns whether anything changed.
///
/// Pure, and deliberately surgical: this edits a file whose other contents
/// (a user's `permissions`, `env`, their own hooks) are none of clash's
/// business.
fn strip_clash_hooks(settings: &mut serde_json::Value) -> bool {
    let Some(root) = settings.as_object_mut() else {
        return false;
    };
    let Some(hooks) = root.get_mut("hooks").and_then(|h| h.as_object_mut()) else {
        return false;
    };

    let mut changed = false;
    let events: Vec<String> = hooks.keys().cloned().collect();
    for event in events {
        let Some(groups) = hooks.get_mut(&event).and_then(|g| g.as_array_mut()) else {
            continue;
        };
        for group in groups.iter_mut() {
            let Some(handlers) = group.get_mut("hooks").and_then(|h| h.as_array_mut()) else {
                continue;
            };
            let before = handlers.len();
            handlers.retain(|h| {
                !h.get("command")
                    .and_then(|c| c.as_str())
                    .is_some_and(is_clash_hook_command)
            });
            changed |= handlers.len() != before;
        }
        // A group whose handler list we emptied is ours; drop it.
        groups.retain(|g| {
            g.get("hooks")
                .and_then(|h| h.as_array())
                .is_none_or(|h| !h.is_empty())
        });
        if groups.is_empty() {
            hooks.remove(&event);
            changed = true;
        }
    }

    if hooks.is_empty() {
        root.remove("hooks");
        changed = true;
    }
    changed
}

/// Remove clash's hook registration from `~/.claude/settings.local.json`.
///
/// Best-effort: a missing or unparseable file is left exactly as it is —
/// rewriting one clash cannot read would destroy settings it does not
/// understand, and the entries being stale is harmless in itself.
fn remove_legacy_hook_settings(claude_dir: &Path) {
    let path = claude_dir.join("settings.local.json");
    let Ok(content) = std::fs::read_to_string(&path) else {
        return;
    };
    let Ok(mut settings) = serde_json::from_str::<serde_json::Value>(&content) else {
        return;
    };
    if !strip_clash_hooks(&mut settings) {
        return;
    }
    if let Ok(output) = serde_json::to_string_pretty(&settings) {
        let _ = write_atomic(&path, output.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// The plugin lands only where Hermes is installed, and its manifest
    /// declares exactly the hooks its `register()` registers.
    #[test]
    fn the_hermes_plugin_installs_only_into_an_existing_hermes_home() {
        let dir = TempDir::new().unwrap();
        assert_eq!(
            install_hermes_plugin(&dir.path().join("absent")).unwrap(),
            None
        );
        assert!(!dir.path().join("absent").exists());

        assert_eq!(install_hermes_plugin(dir.path()).unwrap(), Some(true));
        assert_eq!(install_hermes_plugin(dir.path()).unwrap(), Some(false));
        let plugin = dir.path().join("plugins").join("clash-status");
        let init = std::fs::read_to_string(plugin.join("__init__.py")).unwrap();
        assert!(!init.contains("{DATA_DIR}"));
        let manifest = std::fs::read_to_string(plugin.join("plugin.yaml")).unwrap();
        assert!(manifest.starts_with("name: clash-status\n"));
        let registered: Vec<&str> = init
            .split("ctx.register_hook(\"")
            .skip(1)
            .filter_map(|r| r.split('"').next())
            .collect();
        let declared: Vec<&str> = manifest
            .lines()
            .filter_map(|l| l.trim().strip_prefix("- "))
            .collect();
        assert_eq!(registered, declared);

        // Python that does not parse would be a plugin Hermes skips quietly.
        if let Ok(out) = std::process::Command::new("python3")
            .args(["-c", "import ast,sys; ast.parse(open(sys.argv[1]).read())"])
            .arg(plugin.join("__init__.py"))
            .output()
        {
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    /// The refusal a turn ends on is noted, one Hermes sends again is not,
    /// and the next answer removes the note.
    #[test]
    fn the_hermes_plugin_notes_the_refusal_a_turn_ends_on() {
        let dir = TempDir::new().unwrap();
        let plugin = dir.path().join("plugin.py");
        std::fs::write(&plugin, HERMES_PLUGIN_TEMPLATE).unwrap();
        let script = r#"
import runpy, sys
p = runpy.run_path(sys.argv[1])
p["_write"].__globals__["DATA_DIR"] = sys.argv[2]
p["_ids"]["local-1"] = "row"
def refused(status, **kw):
    p["_on_refused"](session_id="local-1", status_code=status, provider="openrouter",
                     error={"type": "E", "message": "Key limit exceeded"}, max_retries=3, **kw)
step = sys.argv[3]
if step == "retried": refused(429, retryable=True, retry_count=0)
if step == "last": refused(429, retryable=True, retry_count=2)
if step == "final": refused(403, retryable=False, retry_count=0)
if step == "answered": p["_on_answered"](session_id="local-1", model="m")
"#;
        let note = dir.path().join(LIMITS_DIR).join("row");
        let run = |step: &str| {
            let out = std::process::Command::new("python3")
                .args(["-c", script])
                .args([&plugin, dir.path()])
                .arg(step)
                .output()
                .ok()?;
            let err = String::from_utf8_lossy(&out.stderr).to_string();
            assert!(out.status.success(), "{step}: {err}");
            Some(note.exists())
        };
        // No python3 here: nothing to run the plugin with.
        let Some(retried) = run("retried") else {
            return;
        };
        assert!(!retried);
        assert_eq!(run("last"), Some(true));
        assert_eq!(run("answered"), Some(false));
        assert_eq!(run("final"), Some(true));
        let text = std::fs::read_to_string(&note).unwrap();
        let note: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(note["session_id"], "row");
        let limit = crate::application::usage_limit::hermes(&note).unwrap();
        assert_eq!(limit.message, "Key limit exceeded");
        assert_eq!(limit.provider, "openrouter");
        assert!(limit.at > 0);
    }

    #[test]
    fn install_writes_the_settings_file_the_spawn_points_at() {
        let dir = TempDir::new().unwrap();
        install_hooks(dir.path()).unwrap();

        // The file the daemon hands to `--settings` — not anything under
        // the Claude dir, which clash no longer writes.
        let settings_path = hook_settings_path();
        assert!(settings_path.is_file());
        assert!(!dir.path().join("settings.local.json").exists());

        let val: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&settings_path).unwrap()).unwrap();
        for event in [
            "UserPromptSubmit",
            "Stop",
            "SessionStart",
            "SessionEnd",
            "PostToolUse",
            "PostToolUseFailure",
            "PermissionRequest",
        ] {
            assert!(
                val["hooks"].get(event).is_some(),
                "{event} missing from the hook settings"
            );
        }
    }

    #[test]
    fn install_is_idempotent() {
        let dir = TempDir::new().unwrap();
        install_hooks(dir.path()).unwrap();
        let first = std::fs::read_to_string(hook_settings_path()).unwrap();
        install_hooks(dir.path()).unwrap();
        let second = std::fs::read_to_string(hook_settings_path()).unwrap();
        assert_eq!(first, second);

        let val: serde_json::Value = serde_json::from_str(&second).unwrap();
        assert_eq!(val["hooks"]["Stop"].as_array().unwrap().len(), 1);
    }

    /// `--settings` merges with the settings Claude Code loads on its own,
    /// so clash's file names only clash's handlers.
    #[test]
    fn hook_settings_name_only_clash_handlers() {
        let val = build_hook_settings(Path::new("/data/clash/hooks/status-hook.sh"));
        let stop = val["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 1);
        let handlers = stop[0]["hooks"].as_array().unwrap();
        assert_eq!(handlers.len(), 1);
        assert_eq!(
            handlers[0]["command"].as_str().unwrap(),
            "/data/clash/hooks/status-hook.sh"
        );
        // Matcher events carry "*", matcher-less ones carry none.
        assert_eq!(val["hooks"]["PostToolUse"][0]["matcher"], "*");
        assert!(val["hooks"]["Stop"][0].get("matcher").is_none());
    }

    #[test]
    fn legacy_registration_is_withdrawn_and_nothing_else_touched() {
        let dir = TempDir::new().unwrap();
        let legacy = dir.path().join("settings.local.json");
        std::fs::write(
            &legacy,
            r#"{
              "env": {"FOO": "bar"},
              "permissions": {"allow": ["Bash(ls:*)"]},
              "hooks": {
                "Stop": [
                  {"hooks": [{"type": "command", "command": "/home/me/.claude/clash/hooks/status-hook.sh", "async": true}]},
                  {"hooks": [{"type": "command", "command": "my-own-hook.sh"}]}
                ],
                "PostToolUse": [
                  {"matcher": "*", "hooks": [{"type": "command", "command": "/somewhere/else/clash/hooks/status-hook.sh"}]}
                ]
              }
            }"#,
        )
        .unwrap();

        install_hooks(dir.path()).unwrap();

        let val: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&legacy).unwrap()).unwrap();
        // The user's own hook survives; both clash entries are gone —
        // including the one written under a different data dir.
        let stop = val["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 1);
        assert_eq!(stop[0]["hooks"][0]["command"], "my-own-hook.sh");
        // An event left with nothing but clash's handler is removed outright.
        assert!(val["hooks"].get("PostToolUse").is_none());
        // Everything that was never clash's business is untouched.
        assert_eq!(val["env"]["FOO"], "bar");
        assert_eq!(val["permissions"]["allow"][0], "Bash(ls:*)");
    }

    #[test]
    fn stripping_drops_the_hooks_key_once_it_is_empty() {
        let mut val: serde_json::Value = serde_json::json!({
            "includeCoAuthoredBy": false,
            "hooks": {
                "Stop": [{"hooks": [{"command": "/x/clash/hooks/status-hook.sh"}]}]
            }
        });
        assert!(strip_clash_hooks(&mut val));
        assert!(val.get("hooks").is_none());
        assert_eq!(val["includeCoAuthoredBy"], false);
        // Nothing left to strip — a second pass reports no change, so the
        // caller never rewrites the file for nothing.
        assert!(!strip_clash_hooks(&mut val));
    }

    #[test]
    fn a_foreign_hook_named_status_hook_is_not_clash() {
        assert!(is_clash_hook_command("/a/clash/hooks/status-hook.sh"));
        assert!(is_clash_hook_command(
            "/Users/me/Library/Application Support/clash/hooks/status-hook.sh"
        ));
        assert!(!is_clash_hook_command("/a/other/hooks/status-hook.sh"));
        assert!(!is_clash_hook_command("/a/clash/hooks/something-else.sh"));
    }

    #[test]
    fn test_read_all_statuses() {
        let data_dir = clash_data_dir();
        let status_dir = data_dir.join(STATUS_DIR);
        let _ = std::fs::create_dir_all(&status_dir);

        let test_id = format!("test-status-{}", std::process::id());
        std::fs::write(
            status_dir.join(&test_id),
            format!(r#"{{"status":"thinking","session_id":"{}"}}"#, test_id),
        )
        .unwrap();

        let statuses = read_all_statuses();
        assert_eq!(statuses[&test_id].0, SessionStatus::Thinking);
        assert!(statuses[&test_id].1.is_some()); // mtime should be present

        // Cleanup
        let _ = std::fs::remove_file(status_dir.join(&test_id));
    }

    #[test]
    fn a_status_written_again_is_no_change() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("s1");
        let write = |status: &str| {
            let json = format!(r#"{{"status":"{status}","session_id":"s1"}}"#);
            std::fs::write(&path, json).unwrap();
            [path.clone(), dir.path().join(".tmp.gone")]
        };
        let mut seen = SeenStatuses::default();
        assert!(seen.changed(&write("thinking")));
        assert!(!seen.changed(&write("thinking")));
        assert!(seen.changed(&write("waiting")));
    }

    #[test]
    fn test_encode_cwd() {
        assert_eq!(encode_cwd("/Users/me/project"), "-Users-me-project");
        assert_eq!(encode_cwd("/"), "-");
        assert_eq!(encode_cwd("no-slash"), "no-slash");
    }

    #[test]
    fn test_hook_script_template_has_placeholder() {
        assert!(HOOK_SCRIPT_TEMPLATE.contains("{DATA_DIR}"));
    }

    /// Runs the hook script on one payload with `dir` as its data dir.
    fn run_hook(dir: &Path, payload: &str) {
        let script = dir.join("hook.sh");
        std::fs::write(
            &script,
            HOOK_SCRIPT_TEMPLATE.replace("{DATA_DIR}", &dir.to_string_lossy()),
        )
        .unwrap();
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(r#"printf '%s' "$1" | sh "$2""#)
            .arg("sh")
            .arg(payload)
            .arg(&script)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn a_compaction_keeps_the_status_it_had() {
        let dir = TempDir::new().unwrap();
        let status = || std::fs::read_to_string(dir.path().join("status/s1")).unwrap();
        run_hook(
            dir.path(),
            r#"{"hook_event_name":"SessionStart","session_id":"s1","source":"startup"}"#,
        );
        assert!(status().contains("starting"));
        run_hook(
            dir.path(),
            r#"{"hook_event_name":"Stop","session_id":"s1"}"#,
        );
        run_hook(
            dir.path(),
            r#"{"hook_event_name":"SessionStart","session_id":"s1","source":"compact"}"#,
        );
        assert!(status().contains("waiting"), "{}", status());
    }

    #[test]
    fn the_hook_script_records_keeper_events_only_while_asked() {
        let dir = TempDir::new().unwrap();
        let stop = r#"{"hook_event_name":"Stop","session_id":"s1","cwd":"/w/api"}"#;
        run_hook(dir.path(), stop);
        assert!(dir.path().join("status/s1").is_file());
        assert!(
            !dir.path().join("events").exists(),
            "nothing while .on is absent"
        );

        std::fs::create_dir_all(dir.path().join("events")).unwrap();
        std::fs::write(dir.path().join("events/.on"), "").unwrap();
        run_hook(dir.path(), stop);
        run_hook(
            dir.path(),
            r#"{"hook_event_name":"PostToolUseFailure","session_id":"s1","cwd":"/w/api","tool_name":"Bash"}"#,
        );
        run_hook(
            dir.path(),
            r#"{"hook_event_name":"UserPromptSubmit","session_id":"s1","cwd":"/w/api"}"#,
        );
        let files = crate::infrastructure::keepers::event_files(&dir.path().join("events"));
        assert_eq!(files.len(), 1);
        let text = std::fs::read_to_string(&files[0].1).unwrap();
        let events: Vec<_> = text
            .lines()
            .filter_map(crate::application::keeper_bus::parse_event_line)
            .collect();
        assert_eq!(events.len(), 2, "{text}");
        assert_eq!(
            (
                events[0].event.as_str(),
                events[0].sid.as_str(),
                events[0].cwd.as_str()
            ),
            ("stop", "s1", "/w/api")
        );
        assert_eq!(
            (events[1].event.as_str(), events[1].tool.as_str()),
            ("tool-failed", "Bash")
        );
        assert!(events[0].at > 1_700_000_000);
    }

    fn clear_payload(sid: &str, cwd: &str) -> String {
        serde_json::json!({
            "hook_event_name": "SessionStart",
            "session_id": sid,
            "source": "clear",
            "cwd": cwd,
        })
        .to_string()
    }

    fn read_registry(dir: &Path) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(dir.join("sessions.json")).unwrap()).unwrap()
    }

    /// A `/clear` re-keys the entry of its cwd; a quote in the path is data,
    /// not program text.
    #[test]
    fn a_clear_rekeys_the_entry_of_its_cwd() {
        let dir = TempDir::new().unwrap();
        let cwd = "/w/it's here";
        std::fs::write(
            dir.path().join("sessions.json"),
            serde_json::json!({
                "old": {"session_id": "old", "claude_session_id": "old", "cwd": cwd},
                "other": {"session_id": "other", "claude_session_id": "other", "cwd": "/w/x"},
            })
            .to_string(),
        )
        .unwrap();
        run_hook(dir.path(), &clear_payload("new", cwd));
        let reg = read_registry(dir.path());
        assert!(reg.get("old").is_none(), "{reg}");
        assert_eq!(reg["new"]["claude_session_id"], "new");
        assert_eq!(reg["new"]["previous_ids"], serde_json::json!(["old"]));
        assert_eq!(reg["other"]["claude_session_id"], "other");
        assert!(!dir.path().join("sessions.json.lock").exists());
    }

    /// The re-key waits for clash's registry lock and reads the file only
    /// once it holds it, so a write made meanwhile is kept.
    #[test]
    fn a_clear_waits_for_the_registry_lock() {
        let dir = TempDir::new().unwrap();
        let reg_path = dir.path().join("sessions.json");
        std::fs::write(
            &reg_path,
            serde_json::json!({"old": {"session_id": "old", "claude_session_id": "old", "cwd": "/w/a"}})
                .to_string(),
        )
        .unwrap();
        let (lock, _) = crate::infrastructure::fs::lock::FileLock::acquire(&reg_path);
        let holder = {
            let reg_path = reg_path.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(400));
                std::fs::write(
                    &reg_path,
                    serde_json::json!({
                        "old": {"session_id": "old", "claude_session_id": "old", "cwd": "/w/a"},
                        "added": {"session_id": "added", "claude_session_id": "added", "cwd": "/w/b"},
                    })
                    .to_string(),
                )
                .unwrap();
                drop(lock);
            })
        };
        run_hook(dir.path(), &clear_payload("new", "/w/a"));
        holder.join().unwrap();
        let reg = read_registry(dir.path());
        assert_eq!(reg["new"]["claude_session_id"], "new", "{reg}");
        assert_eq!(reg["added"]["claude_session_id"], "added", "{reg}");
    }
}
