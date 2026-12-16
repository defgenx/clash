//! The keeper store: one folder per keeper under `<clash data>/keepers/`
//! holding `keeper.json`, `charter.md`, `notebook.md`, `calls.json` and
//! `state.json`. Thin IO over `application::keeper`; the layout is
//! `docs/keepers.md` → *Files*.

use std::path::{Path, PathBuf};

use crate::application::{keeper, keeper_report};
use crate::domain::keeper::{Call, Keeper, KeeperPrivate, KeeperState};
use crate::infrastructure::config::Config;
use crate::infrastructure::fs::atomic::write_atomic;

const SPEC: &str = "keeper.json";
const CHARTER: &str = "charter.md";
const NOTEBOOK: &str = "notebook.md";
const CHARTER_BACKUP: &str = "charter.before-rewrite.md";
const LEDGER: &str = "ledger.json";
const CALLS: &str = "calls.json";
const STATE: &str = "state.json";

// ── Clock ── local time is the keepers' (a "09:00" wake is the user's 9).

pub fn local(ms: i64) -> chrono::NaiveDateTime {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.naive_local())
        .unwrap_or_default()
}

pub fn moment(ms: i64) -> crate::application::keeper::Moment {
    crate::application::keeper::Moment {
        ms,
        local: local(ms),
    }
}

/// Local midnight of the day holding `ms`, epoch millis.
pub fn day_start(ms: i64) -> i64 {
    use chrono::TimeZone;
    let midnight = local(ms).date().and_hms_opt(0, 0, 0).unwrap_or_default();
    chrono::Local
        .from_local_datetime(&midnight)
        .earliest()
        .map(|t| t.timestamp_millis())
        .unwrap_or(ms)
}

/// `<clash data>/keepers`.
pub fn root() -> PathBuf {
    Config::clash_data_dir().join("keepers")
}

/// A keeper's folder. `id` is checked by every caller that takes it from
/// outside ([`valid_id`]).
pub fn home(root: &Path, id: &str) -> PathBuf {
    root.join(id)
}

pub use crate::application::keeper::{checked_id, valid_id};

fn read_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let body = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
    // Written only on change, so a tick that changed nothing wakes no watcher.
    if std::fs::read(path).ok().as_deref() == Some(body.as_slice()) {
        return Ok(());
    }
    write_atomic(path, &body)
}

/// Every keeper, by name. A folder without a readable `keeper.json` is not
/// a keeper.
pub fn list(root: &Path) -> Vec<Keeper> {
    let Ok(dir) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out: Vec<Keeper> = dir
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().into_owned();
            valid_id(&id).then(|| load(root, &id)).flatten()
        })
        .collect();
    out.sort_by_key(|k| k.name.to_lowercase());
    out
}

pub fn load(root: &Path, id: &str) -> Option<Keeper> {
    let text = std::fs::read_to_string(home(root, id).join(SPEC)).ok()?;
    let mut k: Keeper = serde_json::from_str(&text).ok()?;
    // The folder is the identity.
    k.id = id.to_string();
    Some(k)
}

/// Whether `text` is the charter clash writes for `k`, untouched.
fn clash_wrote(text: &str, k: &Keeper) -> bool {
    text == keeper::charter_template(k) || text == keeper::legacy_charter_template(&k.name)
}

/// Whether `k`'s charter still follows its settings: nobody edited it, so
/// the next save rewrites it.
pub fn charter_follows(root: &Path, k: &Keeper) -> bool {
    std::fs::read_to_string(home(root, &k.id).join(CHARTER)).is_ok_and(|t| clash_wrote(&t, k))
}

/// Write `k`'s charter again from its settings. What was there is kept
/// beside it as `charter.before-rewrite.md`.
pub fn reset_charter(root: &Path, k: &Keeper) -> std::io::Result<()> {
    let dir = home(root, &k.id);
    if let Ok(old) = std::fs::read(dir.join(CHARTER)) {
        write_atomic(&dir.join(CHARTER_BACKUP), &old)?;
    }
    write_atomic(&dir.join(CHARTER), keeper::charter_template(k).as_bytes())
}

/// Save `k` (already normalized), writing a charter and a notebook the
/// first time.
pub fn save(root: &Path, k: &Keeper) -> std::io::Result<()> {
    if !valid_id(&k.id) {
        return Err(std::io::Error::other(format!(
            "invalid keeper id '{}'",
            k.id
        )));
    }
    let dir = home(root, &k.id);
    std::fs::create_dir_all(&dir)?;
    // A charter nobody touched is written again whole; an edited one keeps
    // the user's text and gets clash's sections (`keeper::sync_charter`).
    let before = load(root, &k.id);
    let before = before.as_ref().unwrap_or(k);
    let charter = dir.join(CHARTER);
    match std::fs::read_to_string(&charter) {
        Ok(text) if !clash_wrote(&text, before) => {
            let next = keeper::sync_charter(&text, before, k);
            if next != text {
                if keeper::sync_overwrites(&text, before) {
                    write_atomic(&dir.join(CHARTER_BACKUP), text.as_bytes())?;
                }
                write_atomic(&charter, next.as_bytes())?;
            }
        }
        _ => write_atomic(&charter, keeper::charter_template(k).as_bytes())?,
    }
    let notebook = dir.join(NOTEBOOK);
    if !notebook.exists() {
        write_atomic(&notebook, keeper::notebook_template().as_bytes())?;
    }
    write_json(&dir.join(SPEC), k)
}

/// A fresh id for `name`: its slug, suffixed until no folder holds it.
/// Creating keepers is the GUI's (its editor); the TUI never calls this.
pub fn new_id(root: &Path, name: &str) -> String {
    let mut base = crate::application::workflow::slugify(name);
    base.truncate(48);
    let base = base.trim_matches('-').to_string();
    let base = if base.is_empty() {
        "keeper".to_string()
    } else {
        base
    };
    let mut id = base.clone();
    let mut n = 2;
    while home(root, &id).exists() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// Delete a keeper's folder — charter, notebook and calls with it.
/// Removing keepers is the GUI's, like creating them.
pub fn remove(root: &Path, id: &str) -> std::io::Result<()> {
    if !valid_id(id) {
        return Err(std::io::Error::other(format!("invalid keeper id '{id}'")));
    }
    let _ = std::fs::remove_file(private_path(root, id));
    let _ = std::fs::remove_dir_all(inbox(root, id));
    std::fs::remove_dir_all(home(root, id))
}

pub fn load_calls(root: &Path, id: &str) -> Vec<Call> {
    read_json(&home(root, id).join(CALLS))
}

pub fn save_calls(root: &Path, id: &str, calls: &[Call]) -> std::io::Result<()> {
    write_json(&home(root, id).join(CALLS), &calls)
}

pub fn load_state(root: &Path, id: &str) -> KeeperState {
    read_json(&home(root, id).join(STATE))
}

pub fn save_state(root: &Path, id: &str, state: &KeeperState) -> std::io::Result<()> {
    write_json(&home(root, id).join(STATE), state)
}

/// What a keeper is for, in a line (`keeper_bus::about_line`); the charter
/// is read only when its `about` is empty.
pub fn about(root: &Path, k: &Keeper) -> String {
    let charter = if k.about.is_empty() {
        std::fs::read_to_string(home(root, &k.id).join(CHARTER)).unwrap_or_default()
    } else {
        String::new()
    };
    crate::application::keeper_bus::about_line(k, &charter)
}

/// A short hash of `charter.md`, named in every call so the keeper notices
/// an edit. Empty when there is no charter.
pub fn charter_stamp(root: &Path, id: &str) -> String {
    std::fs::read_to_string(home(root, id).join(CHARTER))
        .map(|s| {
            let h = crate::application::workflow::line_hash(&s);
            h.chars().take(8).collect()
        })
        .unwrap_or_default()
}

// ── Owner ── one clash process drives keepers; another one leaves them be.

/// Whether this process drives keepers: the first caller takes an exclusive
/// `flock` on `<root>/.owner` and holds it for the life of the process; a
/// second instance gets `false` until the first exits.
pub fn claim_owner(root: &Path) -> bool {
    use std::sync::Mutex;
    static HELD: Mutex<Option<nix::fcntl::Flock<std::fs::File>>> = Mutex::new(None);
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if held.is_some() {
        return true;
    }
    if std::fs::create_dir_all(root).is_err() {
        return false;
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(".owner"))
    else {
        return false;
    };
    match nix::fcntl::Flock::lock(file, nix::fcntl::FlockArg::LockExclusiveNonblock) {
        Ok(lock) => {
            *held = Some(lock);
            true
        }
        Err(_) => false,
    }
}

// ── Private ── outside the keeper's folder: its agent can write that one.

fn private_path(root: &Path, id: &str) -> PathBuf {
    root.with_file_name("keepers-private")
        .join(format!("{id}.json"))
}

pub fn load_private(root: &Path, id: &str) -> KeeperPrivate {
    read_json(&private_path(root, id))
}

/// Written owner-only from the first byte: it holds the webhook secret.
pub fn save_private(root: &Path, id: &str, p: &KeeperPrivate) -> std::io::Result<()> {
    let path = private_path(root, id);
    let body = serde_json::to_vec_pretty(p).map_err(std::io::Error::other)?;
    if std::fs::read(&path).ok().as_deref() == Some(body.as_slice()) {
        return Ok(());
    }
    crate::infrastructure::fs::atomic::write_atomic_private(&path, &body)
}

// ── Updates ── every change to a keeper's files is a reload, an edit and a
// save under its lock, so no writer (a poll, the tick, a command, another
// clash) saves a copy over a change made since it read.

/// Run `f` holding keeper `id`'s lock (`flock`, so it holds across threads
/// and processes alike). Never held across an await, and `f` must not take
/// it again (another `update*`): a second `flock` in one process waits on
/// the first.
fn locked<T>(root: &Path, id: &str, f: impl FnOnce() -> T) -> T {
    let path = private_path(root, id).with_extension("lock");
    let file = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)
        });
    let lock = file.ok().and_then(|f| {
        nix::fcntl::Flock::lock(f, nix::fcntl::FlockArg::LockExclusive)
            .map_err(|(_, e)| tracing::warn!("keeper {id}: no lock ({e}); writing anyway"))
            .ok()
    });
    let out = f();
    drop(lock);
    out
}

/// Edit keeper `id`'s calls; saved only when `f` changed them.
pub fn update_calls<T>(
    root: &Path,
    id: &str,
    f: impl FnOnce(&mut Vec<Call>) -> T,
) -> std::io::Result<T> {
    locked(root, id, || {
        let mut calls = load_calls(root, id);
        let before = calls.clone();
        let out = f(&mut calls);
        if calls != before {
            save_calls(root, id, &calls)?;
        }
        Ok(out)
    })
}

/// Edit keeper `id`'s private state; saved only when `f` changed it.
pub fn update_private<T>(
    root: &Path,
    id: &str,
    f: impl FnOnce(&mut KeeperPrivate) -> T,
) -> std::io::Result<T> {
    locked(root, id, || {
        let mut pv = load_private(root, id);
        let before = pv.clone();
        let out = f(&mut pv);
        if pv != before {
            save_private(root, id, &pv)?;
        }
        Ok(out)
    })
}

/// Edit keeper `id` itself (`keeper.json`); `None` when it is gone.
pub fn update<T>(
    root: &Path,
    id: &str,
    f: impl FnOnce(&mut Keeper) -> T,
) -> std::io::Result<Option<T>> {
    locked(root, id, || {
        let Some(mut k) = load(root, id) else {
            return Ok(None);
        };
        let before = k.clone();
        let out = f(&mut k);
        if k != before {
            save(root, &k)?;
        }
        Ok(Some(out))
    })
}

/// Keeper `id`'s marks (`application::keeper_ledger`).
pub fn load_ledger(root: &Path, id: &str) -> crate::application::keeper_ledger::Ledger {
    read_json(&home(root, id).join(LEDGER))
}

/// Edit keeper `id`'s marks; saved only when `f` changed them.
pub fn update_ledger<T>(
    root: &Path,
    id: &str,
    f: impl FnOnce(&mut crate::application::keeper_ledger::Ledger) -> T,
) -> std::io::Result<T> {
    locked(root, id, || {
        let mut l = load_ledger(root, id);
        let before = l.clone();
        let out = f(&mut l);
        if l != before {
            write_json(&home(root, id).join(LEDGER), &l)?;
        }
        Ok(out)
    })
}

/// The size of keeper `id`'s notebook in bytes; 0 when it has none.
pub fn notebook_bytes(root: &Path, id: &str) -> u64 {
    file_len(&home(root, id).join(NOTEBOOK))
}

// ── Outbox ── what the keeper wrote for clash to post or file.

/// A file in `outbox/` is taken once it has not changed for this long (the
/// agent may still be writing it).
const SETTLED_MS: i64 = 2_000;
/// Anything longer is cut: a reply is a message, not a document.
const MAX_OUTBOX_BYTES: u64 = 256 * 1024;
/// Archived files kept per folder (`sent/`, `failed/`).
const KEEP_ARCHIVED: usize = 50;

pub struct OutboxEntry {
    /// The file name without its extension: the call id for a reply, any
    /// name for a proposal.
    pub name: String,
    pub path: PathBuf,
    pub text: String,
    /// When it was last written, epoch millis.
    pub modified: i64,
}

pub fn outbox(root: &Path, id: &str) -> PathBuf {
    home(root, id).join("outbox")
}

fn settled(dir: &Path, ext: &str, now: i64) -> Vec<OutboxEntry> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<OutboxEntry> = rd
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let meta = std::fs::symlink_metadata(&path).ok()?;
            if !meta.is_file() || path.extension().and_then(|x| x.to_str()) != Some(ext) {
                return None;
            }
            let modified = meta
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_millis() as i64;
            if now - modified < SETTLED_MS {
                return None;
            }
            let mut bytes = Vec::new();
            use std::io::Read;
            std::fs::File::open(&path)
                .ok()?
                .take(MAX_OUTBOX_BYTES)
                .read_to_end(&mut bytes)
                .ok()?;
            Some(OutboxEntry {
                name: path.file_stem()?.to_string_lossy().into_owned(),
                text: String::from_utf8_lossy(&bytes).into_owned(),
                path,
                modified,
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Replies waiting to be posted: `outbox/<call id>.md`.
pub fn outbox_replies(root: &Path, id: &str, now: i64) -> Vec<OutboxEntry> {
    settled(&outbox(root, id), "md", now)
}

/// Workflow items it proposes: `outbox/items/<name>.json`.
pub fn outbox_items(root: &Path, id: &str, now: i64) -> Vec<OutboxEntry> {
    settled(&outbox(root, id).join("items"), "json", now)
}

/// Messages it types into other sessions: `outbox/tell/<name>.json`.
pub fn outbox_tells(root: &Path, id: &str, now: i64) -> Vec<OutboxEntry> {
    settled(&outbox(root, id).join("tell"), "json", now)
}

/// Sessions it starts: `outbox/start/<name>.json`.
pub fn outbox_starts(root: &Path, id: &str, now: i64) -> Vec<OutboxEntry> {
    settled(&outbox(root, id).join("start"), "json", now)
}

/// Leave `<name>.refused.txt` beside a refused request saying why, then
/// archive the request to `failed/`.
pub fn refuse_entry(root: &Path, id: &str, entry: &OutboxEntry, why: &str) {
    if let Some(dir) = entry.path.parent() {
        let _ = write_atomic(
            &dir.join(format!("{}.refused.txt", entry.name)),
            why.as_bytes(),
        );
    }
    archive(root, id, entry, "failed");
}

/// The keeper's reports, `outbox/report/<call id>.json`: call id → (when
/// it last changed, its text). Larger than a report may be, or unreadable:
/// left out.
pub fn reports(root: &Path, id: &str) -> std::collections::BTreeMap<String, (i64, String)> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(outbox(root, id).join("report")) else {
        return out;
    };
    for e in rd.flatten() {
        let path = e.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let json = path.extension().and_then(|x| x.to_str()) == Some("json");
        if !meta.is_file() || !json || meta.len() > keeper_report::MAX_REPORT_BYTES {
            continue;
        }
        let at = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |t| t.as_millis() as i64);
        let (Some(stem), Ok(text)) = (path.file_stem(), std::fs::read_to_string(&path)) else {
            continue;
        };
        out.insert(stem.to_string_lossy().into_owned(), (at, text));
    }
    out
}

/// Drop all but the newest `keep` reports: one per call kept.
pub fn prune_reports(root: &Path, id: &str, keep: usize) {
    let Ok(rd) = std::fs::read_dir(outbox(root, id).join("report")) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() > keep {
        files.sort();
        for (_, p) in &files[..files.len() - keep] {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Start requests clash refused and why: `outbox/start/<name>.refused.txt`.
pub fn start_refusals(root: &Path, id: &str) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(outbox(root, id).join("start")) else {
        return out;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(stem) = name.strip_suffix(".refused.txt") {
            if let Ok(why) = std::fs::read_to_string(e.path()) {
                out.insert(stem.to_string(), why);
            }
        }
    }
    out
}

/// Delete `*.refused.txt` notes in `dir` older than `ttl_ms`.
pub fn expire_refusals(dir: &Path, now: i64, ttl_ms: i64) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let path = e.path();
        let is_note = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(".refused.txt"));
        let old = e
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .is_some_and(|t| now - t.as_millis() as i64 >= ttl_ms);
        if is_note && old {
            let _ = std::fs::remove_file(path);
        }
    }
}

// ── Inbox ── calls from sessions (`clash keeper call`), outside the
// keeper's folder so its own agent cannot forge a caller.

/// `<clash data>/keepers-inbox/<id>`.
pub fn inbox(root: &Path, id: &str) -> PathBuf {
    root.with_file_name("keepers-inbox").join(id)
}

/// Write one call request for keeper `id`; returns its file.
pub fn post_inbox(
    root: &Path,
    id: &str,
    req: &crate::application::keeper_bus::InboxRequest,
) -> std::io::Result<PathBuf> {
    if !valid_id(id) {
        return Err(std::io::Error::other(format!("invalid keeper id '{id}'")));
    }
    let dir = inbox(root, id);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.json", uuid::Uuid::now_v7()));
    let body = serde_json::to_vec_pretty(req).map_err(std::io::Error::other)?;
    write_atomic(&path, &body)?;
    Ok(path)
}

/// Requests waiting in keeper `id`'s inbox, oldest first (written whole by
/// `post_inbox`, so nothing needs to settle).
pub fn inbox_requests(root: &Path, id: &str) -> Vec<OutboxEntry> {
    settled(&inbox(root, id), "json", i64::MAX)
}

// ── Hook events ── `<clash data>/events/`, appended by the hook script
// while `.on` exists.

pub fn events_dir() -> PathBuf {
    Config::clash_data_dir().join("events")
}

/// Create or remove `events/.on`, which the hook script checks before
/// recording anything. Whether it changed.
pub fn set_events_on(dir: &Path, on: bool) -> bool {
    let flag = dir.join(".on");
    match (on, flag.exists()) {
        (true, false) => std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::write(&flag, b""))
            .is_ok(),
        (false, true) => std::fs::remove_file(&flag).is_ok(),
        _ => false,
    }
}

fn cursor_path(root: &Path) -> PathBuf {
    root.with_file_name("keepers-private").join("_events.json")
}

pub fn load_cursor(root: &Path) -> crate::application::keeper_bus::EventCursor {
    read_json(&cursor_path(root))
}

pub fn save_cursor(
    root: &Path,
    c: &crate::application::keeper_bus::EventCursor,
) -> std::io::Result<()> {
    let path = cursor_path(root);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_json(&path, c)
}

/// Event files (`YYYYMMDD.jsonl`) in `dir`, by name.
pub fn event_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (name.ends_with(".jsonl") && e.path().is_file()).then(|| (name, e.path()))
        })
        .collect();
    out.sort();
    out
}

/// Complete lines of `path` from byte `offset`, and the offset after the
/// last complete one (a line still being written waits for the next read).
/// A file shorter than `offset` was replaced: it is read from the start.
pub fn read_lines_from(path: &Path, offset: u64) -> (Vec<String>, u64) {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else {
        return (Vec::new(), offset);
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = if len < offset { 0 } else { offset };
    // Bounded: a runaway file is read a megabyte at a time.
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(start)).is_err() || f.take(1024 * 1024).read_to_end(&mut buf).is_err()
    {
        return (Vec::new(), offset);
    }
    let Some(end) = buf.iter().rposition(|b| *b == b'\n') else {
        return (Vec::new(), start);
    };
    let text = String::from_utf8_lossy(&buf[..end]);
    let lines = text.lines().map(str::to_string).collect();
    (lines, start + end as u64 + 1)
}

/// Length of `path` in bytes (0 when unreadable).
pub fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

// ── CLI ── how a session reaches `clash keeper …`.

/// The `clash` CLI next to this binary: the binary itself when it is the
/// CLI, else a `clash` beside it (the GUI's bundle ships one), else one on
/// `PATH`. `None` when there is none.
pub fn cli_bin() -> Option<PathBuf> {
    use std::sync::OnceLock;
    static BIN: OnceLock<Option<PathBuf>> = OnceLock::new();
    BIN.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
        if exe.file_name().is_some_and(|n| n == "clash") {
            return Some(exe);
        }
        let sibling = exe.with_file_name("clash");
        if sibling.is_file() {
            return Some(sibling);
        }
        which_clash()
    })
    .clone()
}

fn which_clash() -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_string_lossy()
        .split(':')
        .map(|d| Path::new(d).join("clash"))
        .find(|p| p.is_file())
}

/// Move a handled file to `outbox/<folder>/`, keeping the newest
/// [`KEEP_ARCHIVED`] there.
pub fn archive(root: &Path, id: &str, entry: &OutboxEntry, folder: &str) {
    let dir = outbox(root, id).join(folder);
    if std::fs::create_dir_all(&dir).is_err() {
        let _ = std::fs::remove_file(&entry.path);
        return;
    }
    let name = entry.path.file_name().unwrap_or_default();
    if std::fs::rename(&entry.path, dir.join(name)).is_err() {
        let _ = std::fs::remove_file(&entry.path);
    }
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() > KEEP_ARCHIVED {
        files.sort();
        for (_, p) in &files[..files.len() - KEEP_ARCHIVED] {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::keeper::CallState;
    use crate::infrastructure::clock::now_ms;

    /// Writers at once (a poll, the tick, a command) each reload under the
    /// lock: none saves over another's call.
    #[test]
    fn concurrent_updates_lose_no_call() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("keepers");
        std::fs::create_dir_all(home(&root, "ci")).unwrap();
        let threads: Vec<_> = (0..4)
            .map(|t| {
                let root = root.clone();
                std::thread::spawn(move || {
                    for n in 0..25 {
                        update_calls(&root, "ci", |calls| {
                            calls.push(Call {
                                id: format!("{t}-{n}"),
                                ..Default::default()
                            })
                        })
                        .unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(load_calls(&root, "ci").len(), 100);
        update_private(&root, "ci", |pv| pv.tells.push(1)).unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(private_path(&root, "ci"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_charter_follows_the_keeper_until_someone_edits_it() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let charter = || std::fs::read_to_string(home(root, "rr").join(CHARTER)).unwrap();
        let mut k = Keeper {
            id: "rr".into(),
            name: "Review requests".into(),
            autonomy: "auto".into(),
            ..Default::default()
        };
        // A keeper from before charters followed its settings: rewritten.
        std::fs::create_dir_all(home(root, "rr")).unwrap();
        std::fs::write(
            home(root, "rr").join(CHARTER),
            keeper::legacy_charter_template(&k.name),
        )
        .unwrap();
        save(root, &k).unwrap();
        assert_eq!(charter(), keeper::charter_template(&k));
        // A setting changes: the untouched charter follows it.
        k.may_review = true;
        save(root, &k).unwrap();
        assert!(charter().contains("post the review myself"));
        // Once edited, the text is the user's and clash's sections follow.
        std::fs::write(home(root, "rr").join(CHARTER), "# Mine\n\nMy steps.\n").unwrap();
        k.may_review = false;
        save(root, &k).unwrap();
        assert!(charter().starts_with("# Mine\n\nMy steps.\n\n## On every call\n"));
        assert!(charter().contains("- Post a pull-request review.\n"));
        assert!(!home(root, "rr").join(CHARTER_BACKUP).exists());
        k.may_review = true;
        save(root, &k).unwrap();
        assert!(charter().starts_with("# Mine\n\nMy steps.\n\n## On every call\n"));
        assert!(charter().contains("post the review myself"));
        assert!(!charter().contains("- Post a pull-request review.\n"));
        // Words of the user's inside a section clash writes are kept aside.
        let mine = charter().replace("## I never\n", "## I never\n- Post on Slack.\n");
        std::fs::write(home(root, "rr").join(CHARTER), &mine).unwrap();
        save(root, &k).unwrap();
        assert!(!charter().contains("Post on Slack"));
        assert_eq!(
            std::fs::read_to_string(home(root, "rr").join(CHARTER_BACKUP)).unwrap(),
            mine
        );
    }

    #[test]
    fn reports_and_start_refusals_are_read_from_the_outbox_and_bounded() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert!(reports(root, "ci").is_empty(), "no outbox yet");
        let dir = outbox(root, "ci").join("report");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("c1.json"), r#"{"summary":"ok"}"#).unwrap();
        std::fs::write(dir.join("notes.txt"), "not a report").unwrap();
        let big = "x".repeat(keeper_report::MAX_REPORT_BYTES as usize + 1);
        std::fs::write(dir.join("big.json"), big).unwrap();
        let got = reports(root, "ci");
        assert_eq!(got.keys().collect::<Vec<_>>(), ["c1"]);
        assert_eq!(got["c1"].1, r#"{"summary":"ok"}"#);
        assert!(got["c1"].0 > 0, "its time is the file's");

        for i in 0..55 {
            std::fs::write(dir.join(format!("n{i}.json")), "{}").unwrap();
        }
        prune_reports(root, "ci", 50);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 50);

        let start = outbox(root, "ci").join("start");
        std::fs::create_dir_all(&start).unwrap();
        std::fs::write(start.join("api-1.refused.txt"), "over today's limit").unwrap();
        std::fs::write(start.join("api-2.json"), "{}").unwrap();
        let refused = start_refusals(root, "ci");
        assert_eq!(refused.len(), 1);
        assert_eq!(refused["api-1"], "over today's limit");
    }

    #[test]
    fn what_a_keeper_is_for_is_its_line_else_its_charters() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut k = Keeper {
            id: "ci".into(),
            name: "CI".into(),
            ..Default::default()
        };
        save(root, &k).unwrap();
        std::fs::write(
            home(root, "ci").join(CHARTER),
            "# CI\n\nWatches the build.\n",
        )
        .unwrap();
        assert_eq!(about(root, &k), "Watches the build.");
        k.about = "Says why CI broke".into();
        assert_eq!(about(root, &k), "Says why CI broke");
    }

    #[test]
    fn a_keeper_round_trips_with_its_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let id = new_id(root, "CI keeper!");
        assert_eq!(id, "ci-keeper");
        let k = Keeper {
            id: id.clone(),
            name: "CI keeper".into(),
            cwd: "/w".into(),
            ..Default::default()
        };
        save(root, &k).unwrap();
        assert_eq!(new_id(root, "CI keeper"), "ci-keeper-2");
        assert!(home(root, &id).join("charter.md").exists());
        assert!(home(root, &id).join("notebook.md").exists());
        // An edited charter keeps its text through a later save.
        std::fs::write(home(root, &id).join("charter.md"), "mine").unwrap();
        save(root, &k).unwrap();
        let synced = std::fs::read_to_string(home(root, &id).join("charter.md")).unwrap();
        assert!(synced.starts_with("mine\n\n## On every call\n"));
        assert_eq!(charter_stamp(root, &id).len(), 8);
        let k = load(root, &id).unwrap();
        assert!(!charter_follows(root, &k), "an edited one is yours");
        reset_charter(root, &k).unwrap();
        assert!(charter_follows(root, &k), "clash's own charter follows");
        assert_eq!(
            std::fs::read_to_string(home(root, &id).join(CHARTER_BACKUP)).unwrap(),
            synced,
            "a rewrite keeps what it replaced"
        );
        assert_eq!(list(root).len(), 1);
        assert_eq!(load(root, &id).unwrap().name, "CI keeper");

        let calls = vec![Call {
            id: "c1".into(),
            state: CallState::Sent,
            ..Default::default()
        }];
        save_calls(root, &id, &calls).unwrap();
        assert_eq!(load_calls(root, &id), calls);
        remove(root, &id).unwrap();
        assert!(list(root).is_empty());
    }

    #[test]
    fn private_state_lives_outside_the_folder_and_outbox_files_settle() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("keepers");
        let k = Keeper {
            id: "ci".into(),
            name: "CI".into(),
            cwd: "/w".into(),
            ..Default::default()
        };
        save(&root, &k).unwrap();
        let p = KeeperPrivate {
            hook_secret: "s".into(),
            ..Default::default()
        };
        save_private(&root, "ci", &p).unwrap();
        let path = tmp.path().join("keepers-private/ci.json");
        assert!(path.is_file() && !home(&root, "ci").join("ci.json").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(load_private(&root, "ci"), p);

        let dir = outbox(&root, "ci");
        std::fs::create_dir_all(dir.join("items")).unwrap();
        std::fs::write(dir.join("c1.md"), "Found it").unwrap();
        std::fs::write(dir.join("items/fix.json"), "{}").unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        assert!(
            outbox_replies(&root, "ci", now_ms()).is_empty(),
            "still settling"
        );
        let later = now_ms() + 5_000;
        let replies = outbox_replies(&root, "ci", later);
        assert_eq!(replies.len(), 1);
        assert_eq!(
            (replies[0].name.as_str(), replies[0].text.as_str()),
            ("c1", "Found it")
        );
        assert_eq!(outbox_items(&root, "ci", later).len(), 1);
        archive(&root, "ci", &replies[0], "sent");
        assert!(dir.join("sent/c1.md").is_file());
        assert!(outbox_replies(&root, "ci", later).is_empty());
        remove(&root, "ci").unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn ids_never_leave_the_root() {
        assert!(valid_id("ci-keeper-2"));
        for bad in ["", "..", "a/b", "A", "a b", "../x"] {
            assert!(!valid_id(bad), "{bad}");
        }
        let tmp = tempfile::tempdir().unwrap();
        assert!(remove(tmp.path(), "../x").is_err());
        assert!(save(
            tmp.path(),
            &Keeper {
                id: "..".into(),
                ..Default::default()
            }
        )
        .is_err());
    }
}
