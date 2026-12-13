//! The end of a file, as lines: transcripts keep their state at the bottom.

use std::path::Path;

/// Complete lines in the last `bytes` of a file.
pub fn read_tail(path: &Path, bytes: u64) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(bytes);
    let _ = f.seek(SeekFrom::Start(start));
    // Lossy: the cut may land inside a multibyte character.
    let mut raw = Vec::new();
    let _ = f.read_to_end(&mut raw);
    let buf = String::from_utf8_lossy(&raw);
    let mut lines: Vec<String> = buf.lines().map(str::to_string).collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0); // partial first line
    }
    lines
}
