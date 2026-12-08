//! Where proposals wait: `<clash data>/proposals/<id>.json`, one file each,
//! written by `clash keeper propose` / `clash team propose|request` and removed when
//! the desktop app creates or declines them. Rules: `application::proposals`.

use crate::application::proposals::{self as rules, Proposal};
use crate::infrastructure::config::Config;
use crate::infrastructure::fs::atomic::write_atomic;
use std::path::{Path, PathBuf};

pub fn root() -> PathBuf {
    Config::clash_data_dir().join("proposals")
}

/// Every proposal waiting, oldest first; unreadable files are skipped.
pub fn list(root: &Path) -> Vec<Proposal> {
    let mut out: Vec<Proposal> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|t| serde_json::from_str::<Proposal>(&t).ok())
        .filter(|p| {
            valid_id(&p.id) && (p.keeper.is_some() || p.team.is_some() || p.start.is_some())
        })
        .collect();
    out.sort_by_key(|p| p.at);
    out
}

/// File `p` (its id, time and proposer already set by the caller, or a
/// revision's id from [`rules::place`]). Returns its id.
pub fn file(root: &Path, mut p: Proposal) -> Result<String, String> {
    if let Some(id) = rules::place(&list(root), &p)? {
        p.id = id;
    }
    if !valid_id(&p.id) {
        p.id = uuid::Uuid::now_v7().to_string();
    }
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let body = serde_json::to_string_pretty(&p).map_err(|e| e.to_string())?;
    write_atomic(&root.join(format!("{}.json", p.id)), body.as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(p.id)
}

/// Remove one (created or declined). Gone already is fine.
pub fn remove(root: &Path, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err(format!("invalid proposal id '{id}'"));
    }
    match std::fs::remove_file(root.join(format!("{id}.json"))) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// A proposal's id names its file, so it must be a slug (a uuid is one).
fn valid_id(id: &str) -> bool {
    crate::application::ids::valid_slug(id, 64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proposals_are_filed_listed_revised_and_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("proposals");
        let draft =
            r#"{"name":"CI","cwd":"/w","charter":"Watch CI.","why":"you keep re-running CI"}"#;
        let mut p = rules::keeper_draft(draft).unwrap();
        p.at = 1;
        p.by_session = "s1".into();
        let id = file(&root, p.clone()).unwrap();
        assert_eq!(list(&root).len(), 1);
        assert_eq!(list(&root)[0].why, "you keep re-running CI");
        // The same session revising its draft replaces it.
        p.why = "revised".into();
        assert_eq!(file(&root, p).unwrap(), id);
        assert_eq!(list(&root).len(), 1);
        assert_eq!(list(&root)[0].why, "revised");
        // A stray file is skipped, a path is never an id.
        std::fs::write(root.join("junk.json"), "{}").unwrap();
        assert_eq!(list(&root).len(), 1);
        assert!(remove(&root, "../x").is_err());
        remove(&root, &id).unwrap();
        remove(&root, &id).unwrap();
        assert!(list(&root).is_empty());
    }
}
