use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// Monotonic counter making each temp file name unique within the process, so
/// concurrent writes to *different* targets never collide on the same temp path.
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// The file a write to `path` lands in: a symlink's target, so a file kept
/// elsewhere (a dotfiles repo) is updated and the link left in place. The
/// rename replaces whatever it names, a link included.
fn write_target(path: &Path) -> std::path::PathBuf {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => std::fs::canonicalize(path)
            .or_else(|_| {
                // Dangling: write where it points, creating the file.
                std::fs::read_link(path).map(|to| path.parent().unwrap_or(Path::new(".")).join(to))
            })
            .unwrap_or_else(|_| path.to_path_buf()),
        _ => path.to_path_buf(),
    }
}

/// Write data to a file atomically (temp file + rename).
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let target = write_target(path);
    let path = target.as_path();
    let parent = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_path = parent.join(format!(".clash-tmp-{}-{}", std::process::id(), seq));
    std::fs::write(&temp_path, data)?;
    std::fs::rename(&temp_path, path)?;
    Ok(())
}

/// [`write_atomic`] for a file holding secrets: the temp file is created
/// owner-only (0600) before a byte is written, so the content is never
/// readable by anyone else, not even between the write and the rename.
pub fn write_atomic_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let target = write_target(path);
    let path = target.as_path();
    let parent = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_path = parent.join(format!(".clash-tmp-{}-{}", std::process::id(), seq));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&temp_path)?;
    f.write_all(data)?;
    f.sync_all()?;
    std::fs::rename(&temp_path, path)?;
    Ok(())
}

/// Make an existing file owner-only when anyone else can read it. Best
/// effort: an error leaves the file as it was.
pub fn restrict_to_owner(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path) {
            if meta.permissions().mode() & 0o077 != 0 {
                let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_write_atomic_creates_file() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("test.json");
        write_atomic(&path, b"hello").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello");
    }

    /// A symlinked file (dotfiles) stays a link; its target gets the write.
    #[cfg(unix)]
    #[test]
    fn a_write_through_a_symlink_updates_its_target() {
        let dir = TempDir::new().unwrap();
        let real = dir.path().join("repo").join("config.toml");
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::write(&real, "old").unwrap();
        let link = dir.path().join("config.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_atomic(&link, b"new").unwrap();
        write_atomic_private(&link, b"newer").unwrap();
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "newer");

        let dangling = dir.path().join("gone.json");
        std::os::unix::fs::symlink("made.json", &dangling).unwrap();
        write_atomic(&dangling, b"x").unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("made.json")).unwrap(),
            "x"
        );
    }

    #[test]
    fn test_write_atomic_creates_parent_dirs() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("sub").join("dir").join("test.json");
        write_atomic(&path, b"nested").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "nested");
    }

    #[cfg(unix)]
    #[test]
    fn a_private_write_is_owner_only_and_an_open_file_is_tightened() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.toml");
        write_atomic_private(&path, b"token = 1").unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let open = dir.path().join("open.toml");
        std::fs::write(&open, b"x").unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o644)).unwrap();
        restrict_to_owner(&open);
        assert_eq!(
            std::fs::metadata(&open).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn test_write_atomic_overwrites() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("test.json");
        write_atomic(&path, b"first").unwrap();
        write_atomic(&path, b"second").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
    }
}
