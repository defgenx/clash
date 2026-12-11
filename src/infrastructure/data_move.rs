//! Moves clash's data folder out of Claude Code's (`~/.claude/clash` →
//! `~/.clash`) at startup, in both binaries, before anything reads it. The
//! decisions are `application::data_move`; `docs/data.md` → *Where clash
//! keeps its files*.
//!
//! The old name is left as a link to the new folder: sessions already
//! running hold the old path (their status hook, a resumed agent's item
//! folder) and must keep working.

use std::io;
use std::path::{Path, PathBuf};

use crate::application::data_move::{self, Entry, Kind, Plan};
use crate::infrastructure::config::Config;

/// The folder versions before `~/.clash` kept everything in.
pub fn legacy_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".claude")
        .join("clash")
}

/// Move the data folder; with `settings`, also the scratch and workflow
/// folders that followed a Claude Code folder configured elsewhere
/// (`paths.claude_dir`) when their own paths are not set. Logs what it did;
/// a failure leaves the old folder where it was.
pub fn migrate(settings: Option<&Config>) {
    let new = Config::clash_data_dir();
    let old = legacy_dir();
    run(&old, &new);
    let Some(s) = settings else { return };
    let claude = s.claude_dir();
    if old.parent() == Some(claude.as_path()) {
        return;
    }
    if s.paths.scratch_dir.is_none() {
        run(&claude.join("clash").join("scratch"), &new.join("scratch"));
    }
    if s.paths.workflows_dir.is_none() {
        run(
            &claude.join("clash").join("workflows"),
            &new.join("workflows"),
        );
    }
}

fn run(old: &Path, new: &Path) {
    match move_folder(old, new, now_secs()) {
        Ok(Some(done)) => tracing::info!("data: {done}"),
        Ok(None) => {}
        Err(e) => tracing::warn!("data: {} stays where it is: {e}", old.display()),
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn kind_of_old(old: &Path, new: &Path) -> Kind {
    match std::fs::symlink_metadata(old) {
        Err(_) => Kind::Missing,
        Ok(m) if m.file_type().is_symlink() => {
            let to = std::fs::canonicalize(old).ok();
            if to.is_some() && to == std::fs::canonicalize(new).ok() {
                Kind::LinkToNew
            } else {
                Kind::Link
            }
        }
        Ok(m) if m.is_dir() => Kind::Dir,
        Ok(_) => Kind::File,
    }
}

fn kind_of_new(new: &Path) -> Kind {
    match std::fs::metadata(new) {
        Err(_) => Kind::Missing,
        Ok(m) if m.is_dir() => Kind::Dir,
        Ok(_) => Kind::File,
    }
}

/// An entry being merged: a link inside the folder is moved, never followed.
fn kind_of_entry(p: &Path) -> Kind {
    match std::fs::symlink_metadata(p) {
        Err(_) => Kind::Missing,
        Ok(m) if m.file_type().is_symlink() => Kind::Link,
        Ok(m) if m.is_dir() => Kind::Dir,
        Ok(_) => Kind::File,
    }
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

/// Move `old` to `new` (see `Plan`). Answers what was done, for the log, or
/// None when there was nothing to do. A second process racing this one finds
/// the work done and answers None.
pub fn move_folder(old: &Path, new: &Path, now: u64) -> io::Result<Option<String>> {
    let done = attempt(old, new, now);
    match done {
        Err(_) if data_move::plan(kind_of_old(old, new), kind_of_new(new)) == Plan::Nothing => {
            Ok(None)
        }
        other => other,
    }
}

fn attempt(old: &Path, new: &Path, now: u64) -> io::Result<Option<String>> {
    let (o, n) = (old.display(), new.display());
    match data_move::plan(kind_of_old(old, new), kind_of_new(new)) {
        Plan::Nothing => Ok(None),
        Plan::Rename => {
            if let Some(parent) = new.parent() {
                std::fs::create_dir_all(parent)?;
            }
            match std::fs::rename(old, new) {
                Ok(()) => {
                    link(new, old)?;
                    Ok(Some(format!("moved {o} to {n}")))
                }
                // Another volume (~/.claude itself a link to one): the data
                // stays put and the new name leads to it.
                Err(e) if e.raw_os_error() == Some(nix::errno::Errno::EXDEV as i32) => {
                    link(&std::fs::canonicalize(old)?, new)?;
                    Ok(Some(format!("{o} is on another volume: {n} links to it")))
                }
                Err(e) => Err(e),
            }
        }
        Plan::LinkNew => {
            if let Some(parent) = new.parent() {
                std::fs::create_dir_all(parent)?;
            }
            link(&std::fs::canonicalize(old)?, new)?;
            Ok(Some(format!(
                "{o} links elsewhere: {n} now links there too"
            )))
        }
        Plan::Merge => {
            let kept = merge(old, new)?;
            if kept == 0 {
                remove_empty(old)?;
                link(new, old)?;
                return Ok(Some(format!("merged {o} into {n}")));
            }
            let name = old.file_name().and_then(|s| s.to_str()).unwrap_or("clash");
            let aside = old.with_file_name(data_move::left_name(name, now));
            std::fs::rename(old, &aside)?;
            link(new, old)?;
            Ok(Some(format!(
                "merged {o} into {n}; {kept} entries both held stay in {}",
                aside.display()
            )))
        }
        Plan::Blocked => Err(io::Error::other(format!(
            "{n} is already taken by something it cannot merge with"
        ))),
    }
}

/// Move into `new` what it lacks; answers how many entries stay behind.
fn merge(old: &Path, new: &Path) -> io::Result<usize> {
    let mut kept = 0;
    for e in std::fs::read_dir(old)? {
        let name = e?.file_name();
        let (o, n) = (old.join(&name), new.join(&name));
        match data_move::entry(kind_of_entry(&o), kind_of_new(&n)) {
            Entry::Move => std::fs::rename(&o, &n)?,
            Entry::Descend => kept += merge(&o, &n)?,
            Entry::Keep => kept += 1,
        }
    }
    Ok(kept)
}

/// Remove a tree of empty folders; a file anywhere in it stops the removal.
fn remove_empty(dir: &Path) -> io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let p = e?.path();
        if kind_of_entry(&p) == Kind::Dir {
            remove_empty(&p)?;
        }
    }
    std::fs::remove_dir(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[test]
    fn the_folder_moves_and_the_old_name_leads_to_it() {
        let t = tempfile::tempdir().unwrap();
        let (old, new) = (t.path().join(".claude/clash"), t.path().join(".clash"));
        write(&old.join("sessions.json"), "{}");
        write(&old.join("workflows/p/s/meta.json"), "m");
        assert!(move_folder(&old, &new, 1).unwrap().is_some());
        assert_eq!(read(&new.join("workflows/p/s/meta.json")), "m");
        assert!(std::fs::symlink_metadata(&old)
            .unwrap()
            .file_type()
            .is_symlink());
        // A session still writing to the old path lands in the new folder.
        write(&old.join("status/s1"), "waiting");
        assert_eq!(read(&new.join("status/s1")), "waiting");
        // Once moved, a second run does nothing.
        assert_eq!(move_folder(&old, &new, 2).unwrap(), None);
    }

    #[test]
    fn nothing_to_move_is_nothing() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(
            move_folder(&t.path().join("a"), &t.path().join("b"), 1).unwrap(),
            None
        );
    }

    #[test]
    fn two_folders_merge_and_what_both_held_is_set_aside() {
        let t = tempfile::tempdir().unwrap();
        let (old, new) = (t.path().join(".claude/clash"), t.path().join(".clash"));
        write(&old.join("names/a"), "old a");
        write(&old.join("names/b"), "old b");
        write(&old.join("sessions.json"), "old");
        write(&new.join("names/a"), "new a");
        write(&new.join("sessions.json"), "new");
        let said = move_folder(&old, &new, 7).unwrap().unwrap();
        assert!(said.contains("2 entries"), "{said}");
        assert_eq!(read(&new.join("names/a")), "new a");
        assert_eq!(read(&new.join("names/b")), "old b");
        let aside = t.path().join(".claude/clash.left-7");
        assert_eq!(read(&aside.join("names/a")), "old a");
        assert_eq!(read(&aside.join("sessions.json")), "old");
        assert!(std::fs::symlink_metadata(&old)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn a_merge_with_nothing_in_common_leaves_nothing_behind() {
        let t = tempfile::tempdir().unwrap();
        let (old, new) = (t.path().join(".claude/clash"), t.path().join(".clash"));
        write(&old.join("drops/x.png"), "x");
        std::fs::create_dir_all(old.join("empty")).unwrap();
        write(&new.join("status/s1"), "idle");
        move_folder(&old, &new, 1).unwrap();
        assert_eq!(read(&new.join("drops/x.png")), "x");
        assert!(!t.path().join(".claude/clash.left-1").exists());
        assert!(std::fs::symlink_metadata(&old)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn a_folder_the_user_linked_elsewhere_stays_there() {
        let t = tempfile::tempdir().unwrap();
        let synced = t.path().join("Sync/clash");
        write(&synced.join("sessions.json"), "{}");
        let old = t.path().join(".claude/clash");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        link(&synced, &old).unwrap();
        let new = t.path().join(".clash");
        move_folder(&old, &new, 1).unwrap();
        assert_eq!(read(&new.join("sessions.json")), "{}");
        assert_eq!(
            std::fs::canonicalize(&new).unwrap(),
            std::fs::canonicalize(&synced).unwrap()
        );
    }

    #[test]
    fn a_file_on_the_new_name_leaves_the_old_folder_alone() {
        let t = tempfile::tempdir().unwrap();
        let (old, new) = (t.path().join(".claude/clash"), t.path().join(".clash"));
        write(&old.join("sessions.json"), "{}");
        write(&new, "not a folder");
        assert!(move_folder(&old, &new, 1).is_err());
        assert_eq!(read(&old.join("sessions.json")), "{}");
    }
}
