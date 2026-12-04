//! The keeper store: one folder per keeper under `<clash data>/keepers/`
//! holding `keeper.json`, `charter.md`, `notebook.md`, `calls.json` and
//! `state.json`. Thin IO over `application::keeper`; the layout is
//! `docs/keepers.md` → *Files*.

use std::path::{Path, PathBuf};

use crate::application::keeper;
use crate::domain::keeper::{Call, Keeper, KeeperState};
use crate::infrastructure::config::Config;
use crate::infrastructure::fs::atomic::write_atomic;

const SPEC: &str = "keeper.json";
const CHARTER: &str = "charter.md";
const NOTEBOOK: &str = "notebook.md";
const CALLS: &str = "calls.json";
const STATE: &str = "state.json";

// ── Clock ── local time is the keepers' (a "09:00" wake is the user's 9).

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn local(ms: i64) -> chrono::NaiveDateTime {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.naive_local())
        .unwrap_or_default()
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

/// An id is a slug: it names a folder, so it can never escape the root.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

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
    for (file, body) in [
        (CHARTER, keeper::charter_template(&k.name)),
        (NOTEBOOK, keeper::notebook_template()),
    ] {
        let path = dir.join(file);
        if !path.exists() {
            write_atomic(&path, body.as_bytes())?;
        }
    }
    write_json(&dir.join(SPEC), k)
}

/// A fresh id for `name`: its slug, suffixed until no folder holds it.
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
pub fn remove(root: &Path, id: &str) -> std::io::Result<()> {
    if !valid_id(id) {
        return Err(std::io::Error::other(format!("invalid keeper id '{id}'")));
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::keeper::CallState;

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
        // An edited charter survives a later save.
        std::fs::write(home(root, &id).join("charter.md"), "mine").unwrap();
        save(root, &k).unwrap();
        assert_eq!(
            std::fs::read_to_string(home(root, &id).join("charter.md")).unwrap(),
            "mine"
        );
        assert_eq!(charter_stamp(root, &id).len(), 8);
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
