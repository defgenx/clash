//! Reads a transcript into `application::session_work::Work`, feeding only
//! what was appended since the last read: the keeper engine asks on every
//! refresh, and a working session's transcript grows by the second.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::application::session_work::Work;

struct Cached {
    /// Bytes fed so far (up to the last complete line).
    offset: u64,
    work: Work,
}

/// Transcripts kept; past it the cache starts over (each is read again whole).
const MAX_CACHED: usize = 256;

static CACHE: Mutex<Option<HashMap<PathBuf, Cached>>> = Mutex::new(None);

/// What `path` says about the work in flight, and when it was last written
/// (epoch ms). `None` when it cannot be read.
pub fn read(path: &Path) -> Option<(Work, i64)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = guard.get_or_insert_with(HashMap::new);
    if cache.len() >= MAX_CACHED && !cache.contains_key(path) {
        cache.clear();
    }
    let entry = cache.entry(path.to_path_buf()).or_insert(Cached {
        offset: 0,
        work: Work::default(),
    });
    // Rewritten or truncated: start over.
    if meta.len() < entry.offset {
        entry.offset = 0;
        entry.work = Work::default();
    }
    if meta.len() > entry.offset {
        let mut file = std::fs::File::open(path).ok()?;
        file.seek(SeekFrom::Start(entry.offset)).ok()?;
        let mut buf = Vec::new();
        file.take(meta.len() - entry.offset)
            .read_to_end(&mut buf)
            .ok()?;
        // A line still being written is read next time, whole.
        let complete = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        for line in String::from_utf8_lossy(&buf[..complete]).lines() {
            entry.work.feed(line);
        }
        entry.offset += complete as u64;
    }
    Some((entry.work.clone(), modified))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn appended_lines_are_read_and_a_partial_one_waits() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("s.jsonl");
        let line = |v: serde_json::Value| format!("{v}\n");
        std::fs::write(
            &path,
            line(serde_json::json!({"type":"user","timestamp":"2026-12-04T10:00:00Z","message":{"role":"user","content":"go"}})),
        )
        .unwrap();
        assert!(read(&path).unwrap().0.turn_open);
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        let done = line(
            serde_json::json!({"type":"assistant","timestamp":"2026-12-04T10:00:05Z",
            "message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Done."}]}}),
        );
        let (head, tail) = done.split_at(20);
        f.write_all(head.as_bytes()).unwrap();
        f.flush().unwrap();
        assert!(read(&path).unwrap().0.turn_open, "half a line is not read");
        f.write_all(tail.as_bytes()).unwrap();
        f.flush().unwrap();
        assert!(!read(&path).unwrap().0.turn_open);
        // Rewritten shorter: read from the start again.
        std::fs::write(
            &path,
            line(serde_json::json!({"type":"user","timestamp":"2026-12-04T11:00:00Z","message":{"role":"user","content":"x"}})),
        )
        .unwrap();
        assert!(read(&path).unwrap().0.turn_open);
        assert!(read(&tmp.path().join("missing.jsonl")).is_none());
    }
}
