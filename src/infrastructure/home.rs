//! Paths written with `~`.

use std::path::PathBuf;

/// `path` with a leading `~` or `~/` made the user's home folder; as it is
/// when there is none, or no home is known.
pub fn expand(path: &str) -> PathBuf {
    match dirs::home_dir() {
        Some(home) => PathBuf::from(crate::application::text::expand_tilde(
            path,
            &home.to_string_lossy(),
        )),
        None => PathBuf::from(path),
    }
}
