pub mod atomic;
pub mod backend;
pub mod dir_cache;
pub mod lock;
pub mod presets;
pub mod repo_config;
pub mod tail;
pub mod watcher;
pub mod workflows;

/// Copy a folder and everything under it into `to`, created as needed.
pub fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()))?;
        } else {
            std::fs::copy(&p, to.join(e.file_name()))?;
        }
    }
    Ok(())
}
