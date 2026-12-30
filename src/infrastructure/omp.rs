//! OMP (oh-my-pi) adapter: session-file layout, transcript parsing and status
//! detection — the counterpart of the Claude Code transcript model in
//! `fs::backend`. Parsers are pure; the thin IO wrappers sit at the bottom.
//!
//! Identity: every OMP session clash spawns resumes a file clash itself
//! seeded at a path it chose — omp 18 stopped materializing a session at a
//! `--resume` path that does not exist ("Session … not found"), so the seed
//! (omp's own `newSession()` shape: title slot + session header, written by
//! [`new_session_seed`]) is what puts the file there. clash names the file
//! `<timestamp>_<clash-uuid>.jsonl`, so the uuid suffix — not the header id —
//! is the session id everywhere in clash, the same role `claude --session-id`
//! plays; the header carries the same uuid, so omp's picker and
//! `--resume <id-prefix>` agree with clash's row. Sessions omp creates itself
//! (`/new`) follow the same naming with omp's own uuid. See docs/hooks.md
//! ("OMP sessions").

use std::path::{Path, PathBuf};

use crate::domain::entities::{ConversationMessage, SessionStatus};

/// Default OMP agent directory (`~/.omp/agent`).
pub fn default_agent_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".omp")
        .join("agent")
}

/// `<agent_dir>/sessions` — one bucket directory per project cwd.
pub fn sessions_root(agent_dir: &Path) -> PathBuf {
    agent_dir.join("sessions")
}

// ── Pure: naming ─────────────────────────────────────────────────────

/// The clash session id of a transcript file name (`<ts>_<id>.jsonl` → `<id>`).
/// `None` for anything that is not a top-level session file.
pub fn session_id_from_file_name(name: &str) -> Option<&str> {
    use crate::application::harness::Harness;
    crate::application::harness::omp::Omp.transcript_session_id(name)
}

/// omp's session-file name for a session created at `now`
/// (`2026-09-24T09-23-29-158Z_<id>.jsonl`: ISO-8601 millis, `:`/`.` → `-`).
pub fn session_file_name(id: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let ts = now
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
        .replace([':', '.'], "-");
    format!("{ts}_{id}.jsonl")
}

/// omp's bucket name for a (canonical) cwd: `-<rel>` under home, `-tmp-<rel>`
/// under the temp root, `--<abs>--` elsewhere, separators mapped to `-`.
/// Mirrors `getDefaultSessionDirName` in omp's `session-paths.ts`.
pub fn encode_session_dir_name(cwd: &Path, home: &Path, tmp: &Path) -> String {
    fn rel(prefix: &str, relative: &Path) -> String {
        let encoded = relative.to_string_lossy().replace(['/', '\\', ':'], "-");
        if encoded.is_empty() {
            prefix.to_string()
        } else if prefix.ends_with('-') {
            format!("{prefix}{encoded}")
        } else {
            format!("{prefix}-{encoded}")
        }
    }
    if let Ok(r) = cwd.strip_prefix(home) {
        return rel("-", r);
    }
    if let Ok(r) = cwd.strip_prefix(tmp) {
        return rel("-tmp", r);
    }
    let abs = cwd.to_string_lossy();
    format!(
        "--{}--",
        abs.trim_start_matches(['/', '\\'])
            .replace(['/', '\\', ':'], "-")
    )
}

/// Width of omp's fixed-width title slot: 255 bytes of JSON padded with
/// spaces, plus the newline — every current session file physically begins
/// with exactly this many bytes.
const TITLE_SLOT_BYTES: usize = 256;

/// The 256-byte title slot omp writes for an untitled session:
/// `{"type":"title","v":1,"title":"","updatedAt":"<ts>","pad":"…"}` with the
/// pad filling the line to exactly 255 bytes. `title:""` keeps it the
/// *initial* slot — omp auto-generates a title later and rewrites the slot,
/// which only works on the fixed-width line it expects to replace.
fn title_slot(updated_at: &str) -> String {
    let mut line = String::with_capacity(TITLE_SLOT_BYTES);
    line.push_str(r#"{"type":"title","v":1,"title":"","updatedAt":""#);
    line.push_str(updated_at);
    line.push_str(r#"","pad":""#);
    // The slot is fixed-width: room for the closing `"}"` decides the pad.
    let pad = TITLE_SLOT_BYTES - 1 - line.len() - 2;
    line.push_str(&" ".repeat(pad));
    line.push_str(r#""}"#);
    line.push('\n');
    line
}

/// Bytes of a brand-new session file: omp's own `newSession()` shape — the
/// title slot followed by the session header, and nothing else.
///
/// omp 18 refuses `--resume` on a file that does not exist (`Session "<path>"
/// not found. Run `omp --resume` without an argument…`) instead of
/// materializing one there, so the file clash names has to exist before the
/// spawn — this seed is what exists. The header id is the clash session id
/// and the header cwd is the spawn cwd, so omp's session picker,
/// `--resume <id-prefix>` and its recorded-cwd re-rooting all agree with the
/// row clash lists. Loading a seeded file is also the one shape omp must keep
/// accepting: its loaders already read legacy files that begin directly with
/// the header, and every `/new` writes the slot + header before any entry
/// exists (upstream `docs/session.md`).
pub fn new_session_seed(id: &str, cwd: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let ts = now.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
    let mut seed = title_slot(&ts);
    seed.push_str(
        &serde_json::json!({
            "type": "session",
            "version": 3,
            "id": id,
            "timestamp": ts,
            "cwd": cwd,
        })
        .to_string(),
    );
    seed.push('\n');
    seed
}

// ── Pure: transcript parsing ─────────────────────────────────────────

/// What the head of an OMP transcript says about the session.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct OmpMeta {
    pub cwd: String,
    /// `/rename` or auto-generated title (title slot or header).
    pub title: String,
    /// First user message, whitespace-collapsed.
    pub first_prompt: String,
}

/// Text of an omp message `content` (string, or `[{type:"text",text}]`).
fn content_text(content: &serde_json::Value, joiner: &str) -> String {
    if let Some(s) = content.as_str() {
        return s.to_string();
    }
    content
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|b| b.get("type").and_then(|t| t.as_str()).unwrap_or("text") == "text")
                .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join(joiner)
        })
        .unwrap_or_default()
}

/// Parse the head lines of a transcript: title slot, header, first user turn.
pub fn parse_meta<'a>(lines: impl IntoIterator<Item = &'a str>) -> OmpMeta {
    let mut meta = OmpMeta::default();
    for line in lines {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match v.get("type").and_then(|t| t.as_str()) {
            Some("title") | Some("session") => {
                if meta.title.is_empty() {
                    if let Some(t) = v.get("title").and_then(|t| t.as_str()) {
                        meta.title = t.trim().to_string();
                    }
                }
                if meta.cwd.is_empty() {
                    if let Some(c) = v.get("cwd").and_then(|c| c.as_str()) {
                        meta.cwd = c.to_string();
                    }
                }
            }
            Some("message") => {
                let msg = v.get("message");
                let role = msg.and_then(|m| m.get("role")).and_then(|r| r.as_str());
                if meta.first_prompt.is_empty() && role == Some("user") {
                    let text = msg
                        .and_then(|m| m.get("content"))
                        .map(|c| content_text(c, " "))
                        .unwrap_or_default();
                    meta.first_prompt = text.split_whitespace().collect::<Vec<_>>().join(" ");
                }
            }
            _ => {}
        }
        if !meta.cwd.is_empty() && !meta.first_prompt.is_empty() {
            break;
        }
    }
    meta
}

/// Display summary: the title when there is one, else the first prompt.
pub fn display_summary(meta: &OmpMeta) -> String {
    if !meta.title.is_empty() {
        meta.title.clone()
    } else {
        crate::application::text::truncate(&meta.first_prompt, 60, "...")
    }
}

/// Baseline status from the transcript tail — the omp analogue of
/// `FsBackend::detect_session_status`. Like it, never answers `Stashed`:
/// liveness is the refresh pipeline's call, not the transcript's.
pub fn detect_status<'a>(tail: impl IntoIterator<Item = &'a str>) -> SessionStatus {
    let mut status = SessionStatus::Waiting;
    for line in tail {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match v.get("type").and_then(|t| t.as_str()) {
            Some("message") => {
                let msg = v.get("message");
                let role = msg.and_then(|m| m.get("role")).and_then(|r| r.as_str());
                status = match role {
                    Some("assistant") => {
                        match msg
                            .and_then(|m| m.get("stopReason"))
                            .and_then(|s| s.as_str())
                        {
                            Some("toolUse") | None => SessionStatus::Thinking,
                            Some(_) => SessionStatus::Waiting,
                        }
                    }
                    Some("user") | Some("toolResult") | Some("developer") | Some("fileMention") => {
                        SessionStatus::Thinking
                    }
                    _ => status,
                };
            }
            Some("custom") => match v.get("customType").and_then(|t| t.as_str()) {
                Some("tool_execution_start") => status = SessionStatus::Running,
                Some("session_exit") => status = SessionStatus::Waiting,
                _ => {}
            },
            _ => {}
        }
    }
    status
}

/// User/assistant turns of a transcript, for the conversation view.
pub fn parse_conversation<'a>(
    lines: impl IntoIterator<Item = &'a str>,
) -> Vec<ConversationMessage> {
    let mut out = Vec::new();
    for line in lines {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if v.get("type").and_then(|t| t.as_str()) != Some("message") {
            continue;
        }
        let Some(msg) = v.get("message") else {
            continue;
        };
        let role = match msg.get("role").and_then(|r| r.as_str()) {
            Some(r @ ("user" | "assistant")) => r,
            _ => continue,
        };
        let text = msg
            .get("content")
            .map(|c| content_text(c, "\n"))
            .unwrap_or_default();
        if !text.is_empty() {
            out.push(ConversationMessage {
                role: role.to_string(),
                text,
            });
        }
    }
    out
}

// ── IO wrappers ──────────────────────────────────────────────────────

/// Bucket directory omp uses for `cwd` under `agent_dir`. The cwd, home and
/// temp root are canonicalized first, as omp does, so `/tmp` and
/// `/private/tmp` land in the same bucket.
pub fn session_dir_for(agent_dir: &Path, cwd: &str) -> PathBuf {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let name = encode_session_dir_name(
        &canon(Path::new(cwd)),
        &canon(&home),
        &canon(&std::env::temp_dir()),
    );
    sessions_root(agent_dir).join(name)
}

/// Path a new session with clash id `id` should be created at.
pub fn new_session_path(agent_dir: &Path, cwd: &str, id: &str) -> PathBuf {
    session_dir_for(agent_dir, cwd).join(session_file_name(id, chrono::Utc::now()))
}

/// Write the [`new_session_seed`] for a brand-new session to `path`, unless
/// a file already sits there — a retried spawn resumes what it seeded, and a
/// transcript omp has written is never replaced. The write is atomic, so a
/// spawn can never resume a half-written header. Best-effort by design: a
/// caller that cannot seed still spawns, and omp's own error is what the
/// user sees.
pub fn seed_new_session_file(path: &Path, id: &str, cwd: &str) -> std::io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    crate::infrastructure::fs::atomic::write_atomic(
        path,
        new_session_seed(id, cwd, chrono::Utc::now()).as_bytes(),
    )
}

/// Every top-level session file under `agent_dir`, as `(id, path)`.
pub fn list_session_files(agent_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(buckets) = std::fs::read_dir(sessions_root(agent_dir)) else {
        return out;
    };
    for bucket in buckets.flatten() {
        let bucket = bucket.path();
        if bucket.is_dir() {
            out.extend(bucket_files(&bucket));
        }
    }
    out
}

/// The session files of one bucket directory, as `(id, path)`.
pub fn bucket_files(bucket: &Path) -> Vec<(String, PathBuf)> {
    let Ok(files) = std::fs::read_dir(bucket) else {
        return Vec::new();
    };
    files
        .flatten()
        .filter_map(|f| {
            let path = f.path();
            let id = session_id_from_file_name(path.file_name()?.to_str()?)?.to_string();
            Some((id, path))
        })
        .collect()
}

/// The transcript of session `id`, if omp has one on disk.
pub fn find_session_file(agent_dir: &Path, id: &str) -> Option<PathBuf> {
    if id.is_empty() {
        return None;
    }
    list_session_files(agent_dir)
        .into_iter()
        .find(|(sid, _)| sid == id)
        .map(|(_, p)| p)
}

/// First `n` lines of a file (metadata lives at the top).
pub fn read_head(path: &Path, n: usize) -> Vec<String> {
    use std::io::BufRead;
    let Ok(f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    std::io::BufReader::new(f)
        .lines()
        .take(n)
        .map_while(Result::ok)
        .collect()
}

/// What a session's transcript says of a subagent it started.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Started {
    /// The step that started it (`activity::subagent_call_id`).
    pub step: String,
    pub agent_type: String,
    pub what: String,
}

/// The subagents the `task` calls of a transcript started, by id: the name
/// the call gives one, or the id its result lists it under.
pub fn started_subagents<'a>(
    lines: impl IntoIterator<Item = &'a str>,
) -> std::collections::HashMap<String, Started> {
    use crate::application::activity::{handed_over, subagent_call_id};
    let mut started = std::collections::HashMap::new();
    let mut by_call: Vec<(String, usize, Started)> = Vec::new();
    // Parsed only where a call or a result can name one: a transcript is long.
    let named = |l: &&str| l.contains("\"task\"");
    for line in lines.into_iter().filter(named) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let msg = &v["message"];
        if msg["role"] == "toolResult" {
            let call = msg["toolCallId"].as_str().unwrap_or("");
            for p in msg["details"]["progress"].as_array().into_iter().flatten() {
                let at = p["index"].as_u64().unwrap_or(0) as usize;
                let same = by_call.iter().position(|(c, n, _)| c == call && *n == at);
                if let (Some(i), Some(id)) = (same, p["id"].as_str()) {
                    started.insert(id.to_string(), by_call.swap_remove(i).2);
                }
            }
            continue;
        }
        for item in msg["content"].as_array().into_iter().flatten() {
            if item["type"] != "toolCall" {
                continue;
            }
            let call = item["id"].as_str().unwrap_or("");
            let handed = handed_over(item["name"].as_str().unwrap_or(""), &item["arguments"]);
            for (n, h) in handed.into_iter().enumerate() {
                let it = Started {
                    step: subagent_call_id(call, n),
                    agent_type: h.agent_type,
                    what: h.what,
                };
                // Its result may list it under another id than its name.
                by_call.push((call.to_string(), n, it.clone()));
                if !h.name.is_empty() {
                    started.insert(h.name, it);
                }
            }
        }
    }
    started
}

/// A log of the files a session changed, beside its subagents' transcripts.
const CHANGES_LOG: &str = "changes";

/// Subagent transcripts: `<session file minus .jsonl>/<agent-id>.jsonl`.
pub fn subagent_files(session_file: &Path) -> Vec<(String, PathBuf)> {
    let dir = session_file.with_extension("");
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return out;
    };
    for e in entries.flatten() {
        let path = e.path();
        if let Some(stem) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".jsonl"))
            .filter(|stem| *stem != CHANGES_LOG)
        {
            out.push((stem.to_string(), path.clone()));
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subagent_is_known_by_its_name_or_the_id_its_call_answers_with() {
        let call = |id: &str, arguments: serde_json::Value| {
            serde_json::json!({"type":"message","message":{"role":"assistant","content":[
                {"type":"toolCall","id":id,"name":"task","arguments":arguments}]}})
            .to_string()
        };
        let lines = [
            call(
                "c1",
                serde_json::json!({"agent":"scout","name":"Flags","i":"Exploring flags","task":"READ-ONLY"}),
            ),
            call(
                "c2",
                serde_json::json!({"context":"# Goal","tasks":[{"task":"Review A"},{"task":"Review B"}]}),
            ),
            serde_json::json!({"type":"message","message":{"role":"toolResult","toolCallId":"c2",
                "toolName":"task","details":{"progress":[{"index":1,"id":"Task1"}]}}})
            .to_string(),
        ];
        let started = started_subagents(lines.iter().map(String::as_str));
        assert_eq!(
            started["Flags"],
            Started {
                step: "c1".into(),
                agent_type: "scout".into(),
                what: "Exploring flags".into(),
            }
        );
        assert_eq!(
            (
                started["Task1"].step.as_str(),
                started["Task1"].what.as_str()
            ),
            ("c2#1", "Review B")
        );
        assert_eq!(started.len(), 2);
    }

    #[test]
    fn a_seed_is_omps_newsession_shape() {
        let t = chrono::DateTime::parse_from_rfc3339("2026-09-29T09:17:29.844Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let seed = new_session_seed("0199aaaa-bbbb-7ccc-8ddd-eeeeffff0001", "/work/p", t);
        let mut lines = seed.lines();
        let title = lines.next().unwrap();
        let header = lines.next().unwrap();
        assert!(lines.next().is_none(), "{seed}");

        // The slot is exactly the 256 fixed-width bytes omp's own writer
        // produces (measured on omp 18: `head -1 <its file> | wc -c` == 256),
        // or its title rewriter would replace the wrong span later.
        assert_eq!(title.len(), 255);
        assert_eq!(seed.as_bytes()[255], b'\n');
        let slot: serde_json::Value = serde_json::from_str(title).unwrap();
        assert_eq!(slot["type"], "title");
        assert_eq!(slot["v"], 1);
        assert_eq!(slot["title"], "");
        assert_eq!(slot["updatedAt"], "2026-09-29T09:17:29.844Z");
        assert!(slot["pad"].as_str().unwrap().chars().all(|c| c == ' '));

        // The header names the clash session id and the spawn cwd, so omp's
        // picker and `--resume <id-prefix>` resolve to the row clash lists.
        let hdr: serde_json::Value = serde_json::from_str(header).unwrap();
        assert_eq!(hdr["type"], "session");
        assert_eq!(hdr["version"], 3);
        assert_eq!(hdr["id"], "0199aaaa-bbbb-7ccc-8ddd-eeeeffff0001");
        assert_eq!(hdr["timestamp"], "2026-09-29T09:17:29.844Z");
        assert_eq!(hdr["cwd"], "/work/p");

        // clash's own readers see what omp will see: a session with no
        // turns, parked at its prompt in the recorded cwd.
        let meta = parse_meta(seed.lines());
        assert_eq!(meta.cwd, "/work/p");
        assert_eq!(meta.title, "");
        assert_eq!(detect_status(seed.lines()), SessionStatus::Waiting);
    }

    #[test]
    fn seeding_never_replaces_what_is_already_on_disk() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("sessions").join("-work-p");
        seed_new_session_file(&path, "abc", "/work/p").unwrap();
        let first = std::fs::read_to_string(&path).unwrap();
        assert_eq!(first.lines().count(), 2);

        // A retried spawn must resume what it seeded, not rewrite it (omp
        // has already adopted the file by then).
        std::fs::write(&path, format!("{first}{{\"type\":\"model_change\"}}\n")).unwrap();
        let grown = std::fs::read_to_string(&path).unwrap();
        seed_new_session_file(&path, "abc", "/work/p").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), grown);
    }

    #[test]
    fn id_is_the_uuid_suffix_of_the_file_name() {
        assert_eq!(
            session_id_from_file_name("2026-09-24T09-23-29-158Z_01a0d2ba-2306-743d.jsonl"),
            Some("01a0d2ba-2306-743d")
        );
        assert_eq!(session_id_from_file_name("abc.jsonl"), None);
        assert_eq!(session_id_from_file_name("x_y.json"), None);
    }

    #[test]
    fn file_name_matches_omps_timestamp_format() {
        let t = chrono::DateTime::parse_from_rfc3339("2026-09-24T09:23:29.158Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert_eq!(
            session_file_name("u-1", t),
            "2026-09-24T09-23-29-158Z_u-1.jsonl"
        );
        assert_eq!(
            session_id_from_file_name(&session_file_name("u-1", t)),
            Some("u-1")
        );
    }

    #[test]
    fn bucket_names_follow_omps_three_scopes() {
        let home = Path::new("/Users/me");
        let tmp = Path::new("/private/tmp");
        assert_eq!(
            encode_session_dir_name(Path::new("/Users/me/work/alumni_connect"), home, tmp),
            "-work-alumni_connect"
        );
        assert_eq!(encode_session_dir_name(home, home, tmp), "-");
        assert_eq!(
            encode_session_dir_name(Path::new("/private/tmp/a/b"), home, tmp),
            "-tmp-a-b"
        );
        assert_eq!(
            encode_session_dir_name(Path::new("/opt/x"), home, tmp),
            "--opt-x--"
        );
    }

    const TRANSCRIPT: &str = r#"{"type":"title","v":1,"title":"Fix the build","updatedAt":"x"}
{"type":"session","version":3,"id":"hdr","timestamp":"t","cwd":"/work/p"}
{"type":"model_change","id":"1","parentId":null,"model":"a/b"}
{"type":"message","id":"2","parentId":"1","message":{"role":"user","content":[{"type":"text","text":"Make   it\ngreen"}]}}
{"type":"message","id":"3","parentId":"2","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hm"},{"type":"text","text":"On it."},{"type":"toolCall","id":"c"}],"stopReason":"toolUse"}}
{"type":"message","id":"4","parentId":"3","message":{"role":"toolResult","toolCallId":"c","content":[{"type":"text","text":"ok"}]}}
{"type":"message","id":"5","parentId":"4","message":{"role":"assistant","content":[{"type":"text","text":"Done."}],"stopReason":"stop"}}"#;

    #[test]
    fn meta_reads_title_cwd_and_first_prompt() {
        let m = parse_meta(TRANSCRIPT.lines());
        assert_eq!(m.cwd, "/work/p");
        assert_eq!(m.title, "Fix the build");
        assert_eq!(m.first_prompt, "Make it green");
        assert_eq!(display_summary(&m), "Fix the build");
        let untitled = OmpMeta {
            title: String::new(),
            ..m
        };
        assert_eq!(display_summary(&untitled), "Make it green");
    }

    #[test]
    fn status_follows_the_last_turn() {
        let lines: Vec<&str> = TRANSCRIPT.lines().collect();
        assert_eq!(detect_status(lines.iter().copied()), SessionStatus::Waiting);
        assert_eq!(
            detect_status(lines[..5].iter().copied()),
            SessionStatus::Thinking
        );
        assert_eq!(
            detect_status(lines[..6].iter().copied()),
            SessionStatus::Thinking
        );
        assert_eq!(
            detect_status(lines[..4].iter().copied()),
            SessionStatus::Thinking
        );
        let running = r#"{"type":"custom","customType":"tool_execution_start","data":{}}"#;
        assert_eq!(detect_status([lines[4], running]), SessionStatus::Running);
        let exit = r#"{"type":"custom","customType":"session_exit","data":{}}"#;
        assert_eq!(detect_status([lines[4], exit]), SessionStatus::Waiting);
        let errored = r#"{"type":"message","message":{"role":"assistant","content":[],"stopReason":"error"}}"#;
        assert_eq!(detect_status([errored]), SessionStatus::Waiting);
    }

    #[test]
    fn conversation_keeps_text_of_user_and_assistant_turns_only() {
        let c = parse_conversation(TRANSCRIPT.lines());
        let pairs: Vec<(&str, &str)> = c
            .iter()
            .map(|m| (m.role.as_str(), m.text.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("user", "Make   it\ngreen"),
                ("assistant", "On it."),
                ("assistant", "Done.")
            ]
        );
    }
}
