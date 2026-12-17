//! Agents in the browser, IO half: where the desktop app's browser socket
//! lives, and the one round trip `clash browser` makes to it. The app side
//! is `gui/src-tauri/src/browser_agent.rs`; the pure rules
//! `application::browser_agent`.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;

use crate::application::browser_agent::{self as rules, Request};

/// The folder every clash socket lives in (the daemons' too).
fn socket_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("clash")
}

/// This process's browser socket (the desktop app binds it).
pub fn socket_path() -> PathBuf {
    socket_dir().join(rules::socket_name(std::process::id()))
}

/// Browser sockets of running desktop apps, newest first.
fn discover() -> Vec<PathBuf> {
    let mut found: Vec<(PathBuf, std::time::SystemTime)> = Vec::new();
    let Ok(entries) = std::fs::read_dir(socket_dir()) else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(rules::socket_pid) else {
            continue;
        };
        // SAFETY: signal 0 only checks that the process exists.
        if unsafe { libc::kill(pid as i32, 0) } != 0 {
            continue;
        }
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        found.push((entry.path(), mtime));
    }
    found.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
    found.into_iter().map(|(p, _)| p).collect()
}

/// What the app answers: `text` for a person or an agent to read, `data`
/// for `--json`, or an `error`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Reply {
    pub ok: bool,
    pub text: String,
    pub data: serde_json::Value,
    pub error: String,
}

impl Reply {
    /// Its `(text, data)`, or the refusal.
    pub fn into_result(self) -> Result<(String, serde_json::Value), String> {
        match (self.ok, self.error.is_empty()) {
            (true, _) => Ok((self.text, self.data)),
            (false, true) => Err("the desktop app refused without saying why".into()),
            (false, false) => Err(self.error),
        }
    }
}

/// Sends one request to the newest running desktop app and waits for its
/// answer. Asking the human can take a while, so the wait is long.
pub fn send(req: &Request) -> Result<Reply, String> {
    let Some(path) = discover().into_iter().next() else {
        return Err(
            "clash's desktop app is not running: its browser lives there. Ask the human to open it."
                .into(),
        );
    };
    let mut stream = UnixStream::connect(&path)
        .map_err(|e| format!("could not reach clash's desktop app ({e})"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(rules::MAX_WAIT_SECS + 150)))
        .map_err(|e| e.to_string())?;
    let mut line = serde_json::to_string(req).map_err(|e| e.to_string())?;
    line.push('\n');
    stream
        .write_all(line.as_bytes())
        .map_err(|e| format!("could not reach clash's desktop app ({e})"))?;
    let mut answer = String::new();
    BufReader::new(stream)
        .read_line(&mut answer)
        .map_err(|e| format!("clash's desktop app did not answer ({e})"))?;
    if answer.trim().is_empty() {
        return Err("clash's desktop app closed the connection without answering".into());
    }
    serde_json::from_str(&answer).map_err(|e| format!("unreadable answer from clash ({e})"))
}

/// Screenshots kept in the default folder; older ones are deleted.
const KEEP_SHOTS: usize = 50;

pub struct SavedShot {
    pub path: PathBuf,
    pub width: u64,
    pub height: u64,
}

/// Writes the PNG a `screenshot` answer carries to `out`, else to
/// `<clash data>/browser-shots/`, which keeps the newest [`KEEP_SHOTS`].
pub fn save_shot(data: &serde_json::Value, out: Option<PathBuf>) -> Result<SavedShot, String> {
    use base64::Engine as _;
    let png = data
        .get("png")
        .and_then(|v| v.as_str())
        .ok_or("the answer carried no picture")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(png)
        .map_err(|e| format!("unreadable picture ({e})"))?;
    let dim = |k: &str| data.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
    let path = match out {
        Some(p) => p,
        None => {
            let dir = crate::infrastructure::config::Config::clash_data_dir().join("browser-shots");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            prune_shots(&dir);
            let tab = data.get("tab").and_then(|v| v.as_str()).unwrap_or("");
            dir.join(rules::shot_name(
                tab,
                crate::infrastructure::clock::now_ms(),
            ))
        }
    };
    std::fs::write(&path, bytes).map_err(|e| format!("could not save {} ({e})", path.display()))?;
    let path = std::fs::canonicalize(&path).unwrap_or(path);
    Ok(SavedShot {
        path,
        width: dim("width"),
        height: dim("height"),
    })
}

fn prune_shots(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut shots: Vec<(PathBuf, std::time::SystemTime)> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "png"))
        .map(|e| {
            let t = e
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            (e.path(), t)
        })
        .collect();
    shots.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
    for (p, _) in shots.into_iter().skip(KEEP_SHOTS - 1) {
        let _ = std::fs::remove_file(p);
    }
}
