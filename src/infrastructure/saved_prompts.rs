//! `<clash data>/prompts.json`: the saved prompts
//! (`application::saved_prompts`).

use std::path::Path;
use std::sync::Mutex;

use crate::application::saved_prompts::{self, SavedPrompt};
use crate::infrastructure::fs::atomic::write_atomic;

const FILE: &str = "prompts.json";

/// The saved prompts; none when there is no file yet.
pub fn load(data_dir: &Path) -> Result<Vec<SavedPrompt>, String> {
    let path = data_dir.join(FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| format!("{} does not parse: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// [`saved_prompts::edit`] on the file. A file that does not parse is left
/// as it is and the edit refused, so a hand edit is never lost.
pub fn edit(data_dir: &Path, was: &str, next: Option<SavedPrompt>) -> Result<(), String> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _held = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = load(data_dir)?;
    saved_prompts::edit(&mut list, was, next)?;
    let text = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
    write_atomic(&data_dir.join(FILE), text.as_bytes()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_persist_and_a_broken_file_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let prompt = SavedPrompt {
            name: "tests".into(),
            text: "run them".into(),
        };
        assert!(load(dir.path()).unwrap().is_empty());
        edit(dir.path(), "", Some(prompt.clone())).unwrap();
        assert_eq!(load(dir.path()).unwrap(), std::slice::from_ref(&prompt));
        std::fs::write(dir.path().join(FILE), "[{").unwrap();
        assert!(edit(dir.path(), "", Some(prompt)).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.path().join(FILE)).unwrap(),
            "[{"
        );
    }
}
