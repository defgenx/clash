//! Stand-in programs for tests that run one.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Write `contents` to `path` as an executable script. A child `sh` writes
/// it, so this process never holds a write handle on the file: on Linux, a
/// handle inherited by another test thread's fork makes running the script
/// fail with "Text file busy".
pub(crate) fn executable(path: &Path, contents: &str) {
    let mut sh = Command::new("sh")
        .args(["-c", r#"cat > "$0" && chmod 755 "$0""#])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    sh.stdin
        .take()
        .unwrap()
        .write_all(contents.as_bytes())
        .unwrap();
    assert!(sh.wait().unwrap().success(), "writing {}", path.display());
}
