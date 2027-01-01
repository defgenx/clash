//! A keeper's runs, read from its transcripts: the IO half of
//! `application::activity`. A parse is cached per file until it changes,
//! because both frontends list keepers every few seconds.

use crate::application::activity::{self as rules, Roots};
use crate::domain::activity::{AgentSummary, Run, Transcript};
use crate::domain::entities::AgentKind;
use crate::domain::entities::Subagent;
use crate::domain::keeper::{Call, Keeper};
use crate::infrastructure::config::Config;
use crate::infrastructure::fs::tail::read_tail;
use crate::infrastructure::harness;
use crate::infrastructure::hooks::registry;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

/// How much of a transcript's end is read: enough for the latest runs.
const TAIL_BYTES: u64 = 2 * 1024 * 1024;

/// Where transcripts live: each agent CLI's home (`Runtime::transcript`
/// finds a session's file under it), and the user's home for paths.
#[derive(Debug, Clone, Default)]
pub struct TranscriptDirs {
    pub homes: HashMap<AgentKind, PathBuf>,
    pub user: PathBuf,
}

impl TranscriptDirs {
    pub fn from_config(cfg: &Config) -> Self {
        Self {
            homes: harness::all()
                .map(|r| (r.kind(), r.settings(cfg).home))
                .collect(),
            user: dirs::home_dir().unwrap_or_default(),
        }
    }
}

type Cached = (u64, Option<SystemTime>, Vec<Run>);
static CACHE: Mutex<Option<HashMap<PathBuf, Cached>>> = Mutex::new(None);

/// The keeper's runs, newest last, each paired with the call that started
/// it. Hermes keeps no transcript file, so it has none.
pub fn keeper_runs(dirs: &TranscriptDirs, keeper: &Keeper, home: &str, calls: &[Call]) -> Vec<Run> {
    if keeper.session_id.is_empty() {
        return Vec::new();
    }
    let agent = AgentKind::parse(&keeper.agent);
    let ids = registry::session_aliases(&registry::load(), &keeper.session_id);
    let user = dirs.user.to_string_lossy();
    let roots = Roots {
        home,
        cwd: &keeper.cwd,
        user: &user,
    };
    let mut runs: Vec<Run> = Vec::new();
    for path in transcripts(dirs, agent, &keeper.cwd, &ids) {
        for r in parsed(&path, &roots, false) {
            if !runs
                .iter()
                .any(|x| x.started_at == r.started_at && x.prompt == r.prompt)
            {
                runs.push(r);
            }
        }
    }
    let mut runs = rules::newest(runs);
    rules::match_calls(&mut runs, calls);
    runs
}

/// The latest run of each session a keeper started, by session id — how a
/// result's session went. A session whose transcript is gone has none.
pub fn started_runs(
    dirs: &TranscriptDirs,
    keeper: &Keeper,
    started: &[crate::domain::keeper::StartedSession],
) -> std::collections::BTreeMap<String, Run> {
    let mut out = std::collections::BTreeMap::new();
    if started.is_empty() {
        return out;
    }
    let reg = registry::load();
    let user = dirs.user.to_string_lossy();
    for st in started {
        let ids = registry::session_aliases(&reg, &st.sid);
        let entry = reg
            .iter()
            .find(|(k, e)| ids.contains(k) || ids.contains(&e.claude_session_id))
            .map(|(_, e)| e);
        // A team's lead is Claude Code whatever the keeper runs on.
        let agent = entry.map_or(AgentKind::parse(&keeper.agent), |e| e.agent);
        let cwd = entry.map_or("", |e| e.cwd.as_str());
        let roots = Roots {
            home: "",
            cwd,
            user: &user,
        };
        let latest = transcripts(dirs, agent, cwd, &ids)
            .iter()
            .flat_map(|p| parsed(p, &roots, false))
            .max_by_key(|r| r.started_at);
        if let Some(run) = latest {
            out.insert(st.sid.clone(), run);
        }
    }
    out
}

/// The transcript of `ids` written last: the one a live process appends to.
pub fn latest_transcript(
    dirs: &TranscriptDirs,
    agent: AgentKind,
    cwd: &str,
    ids: &[String],
) -> Option<PathBuf> {
    transcripts(dirs, agent, cwd, ids)
        .into_iter()
        .max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
}

/// Every transcript file the ids have (`Runtime::transcript`).
fn transcripts(dirs: &TranscriptDirs, agent: AgentKind, cwd: &str, ids: &[String]) -> Vec<PathBuf> {
    let Some(home) = dirs.homes.get(&agent) else {
        return Vec::new();
    };
    let runtime = harness::of(agent);
    let mut out = Vec::new();
    for id in ids {
        if let Some(p) = runtime
            .transcript(home, cwd, id)
            .filter(|p| !out.contains(p))
        {
            out.push(p);
        }
    }
    out
}

/// What changes whenever the file does: its size and time.
pub fn file_stamp(path: &Path) -> String {
    let meta = std::fs::metadata(path).ok();
    let len = meta.as_ref().map_or(0, |m| m.len());
    let at = meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis());
    format!("{len}:{at}")
}

/// [`file_stamp`] of several files written as one, in the characters the
/// phone may send back (`application::remote::turns_query`).
pub fn files_stamp(files: &[PathBuf]) -> String {
    let stamps: Vec<String> = files.iter().map(|f| file_stamp(f)).collect();
    stamps.join("_")
}

/// Conversations kept parsed at once; past it the one read longest ago goes.
const MAX_CACHED: usize = 16;

/// A conversation as far as its file was read: a long one is read whole once,
/// then only what was appended.
struct Followed {
    conversation: rules::Conversation,
    /// Bytes read, up to the last complete line.
    offset: u64,
    /// The last bytes read: other ones there mean the file was rewritten.
    end: Vec<u8>,
    /// Where each line that carries pictures starts, by its id.
    pictured: HashMap<String, u64>,
}

/// Bytes kept of what was read, to recognise the file by.
const END_BYTES: u64 = 256;

impl Followed {
    fn new(own: bool) -> Self {
        Self {
            conversation: rules::Conversation::new(own),
            offset: 0,
            end: Vec::new(),
            pictured: HashMap::new(),
        }
    }

    /// Whether `file` still starts with what was read of it.
    fn continues(&self, file: &mut File) -> bool {
        let mut end = vec![0; self.end.len()];
        file.seek(SeekFrom::Start(self.offset - self.end.len() as u64))
            .and_then(|_| file.read_exact(&mut end))
            .is_ok_and(|_| end == self.end)
    }

    /// Read what `path` holds past the last read. A last line without its end
    /// counts once it is whole JSON; until then it waits.
    fn catch_up(&mut self, path: &Path, roots: &Roots, own: bool) -> std::io::Result<()> {
        let mut file = File::open(path)?;
        if !self.continues(&mut file) {
            *self = Self::new(own);
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::with_capacity(1 << 20, file);
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line)? > 0 {
            let whole = line.ends_with(b"\n");
            if !whole && serde_json::from_slice::<serde::de::IgnoredAny>(&line).is_err() {
                break;
            }
            if let Some(id) = self
                .conversation
                .feed(&String::from_utf8_lossy(&line), roots)
            {
                self.pictured.insert(id, self.offset);
            }
            self.offset += line.len() as u64;
            self.end
                .extend_from_slice(&line[line.len().saturating_sub(END_BYTES as usize)..]);
            let extra = self.end.len().saturating_sub(END_BYTES as usize);
            self.end.drain(..extra);
            line.clear();
        }
        Ok(())
    }
}

/// A followed conversation, and when it was last asked for. Each has its own
/// lock: reading a long one holds up no other.
type Slot = (Instant, Arc<Mutex<Followed>>);
static FOLLOWED: Mutex<Option<HashMap<(PathBuf, bool), Slot>>> = Mutex::new(None);

fn followed(path: &Path, own: bool) -> Arc<Mutex<Followed>> {
    let key = (path.to_path_buf(), own);
    let mut guard = FOLLOWED.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if map.len() >= MAX_CACHED && !map.contains_key(&key) {
        let oldest = map.iter().min_by_key(|(_, (at, _))| *at);
        if let Some(oldest) = oldest.map(|(k, _)| k.clone()) {
            map.remove(&oldest);
        }
    }
    let slot = map
        .entry(key)
        .or_insert_with(|| (Instant::now(), Arc::new(Mutex::new(Followed::new(own)))));
    slot.0 = Instant::now();
    slot.1.clone()
}

/// Where a conversation is read from: the CLI's transcript file, or the lines
/// its store makes of a database (`SessionStore::lines`).
#[derive(Debug, Clone)]
pub enum Source {
    File(PathBuf),
    Lines(Vec<serde_json::Value>),
}

/// [`transcript`] of a conversation its store hands over as `lines`, read
/// whole each time; `stamp` is the caller's.
pub fn transcript_of(
    lines: &[serde_json::Value],
    roots: &Roots,
    own: bool,
    count: usize,
    stamp: String,
) -> Transcript {
    let mut conversation = rules::Conversation::new(own);
    for line in lines {
        conversation.feed_value(line, roots);
    }
    shown(&conversation, count, stamp)
}

fn shown(conversation: &rules::Conversation, count: usize, stamp: String) -> Transcript {
    let (model, model_name) = conversation
        .model()
        .map_or((None, None), |m| (Some(m.id), Some(m.name)));
    Transcript {
        turns: conversation.newest(count),
        total: conversation.total(),
        waiting: conversation.waiting().to_vec(),
        plan: conversation.plan(),
        stamp,
        model,
        model_name,
        effort: conversation.effort.clone(),
        mode: conversation.mode.clone(),
    }
}

/// The newest `count` turns of the whole conversation at `path`
/// ([`rules::Conversation`]; `own`: a subagent's own file).
pub fn transcript(path: &Path, roots: &Roots, own: bool, count: usize) -> Transcript {
    // Before the read: a write meanwhile then shows as a change to the next.
    let stamp = file_stamp(path);
    let slot = followed(path, own);
    let mut read = slot.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(e) = read.catch_up(path, roots, own) {
        tracing::warn!("could not read the conversation {}: {e}", path.display());
    }
    shown(&read.conversation, count, stamp)
}

/// The largest picture handed to a page, as base64.
const MAX_PICTURE: usize = 12 * 1024 * 1024;

/// The picture `id` names in the conversation at `path`
/// ([`rules::picture_in`]): `(mime, base64 data)`.
pub fn picture(path: &Path, roots: &Roots, own: bool, id: &str) -> Option<(String, String)> {
    if !rules::is_picture_id(id) {
        return None;
    }
    let (key, _) = id.rsplit_once(':')?;
    let at = {
        let slot = followed(path, own);
        let mut read = slot.lock().unwrap_or_else(|e| e.into_inner());
        read.catch_up(path, roots, own).ok()?;
        *read.pictured.get(key)?
    };
    let mut file = File::open(path).ok()?;
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut line = String::new();
    BufReader::new(file).read_line(&mut line).ok()?;
    rules::picture_in(&line, id).filter(|(_, data)| data.len() <= MAX_PICTURE)
}

/// Each subagent's card, from its conversation, the `.meta.json` beside a
/// transcript, and what its store knows of it.
pub fn agent_summaries(subs: &[(Subagent, Source)], roots: &Roots) -> Vec<AgentSummary> {
    let or = |said: String, known: &str| if said.is_empty() { known.into() } else { said };
    subs.iter()
        .map(|(sub, source)| {
            let (meta, runs) = match source {
                Source::File(file) => (
                    std::fs::read_to_string(file.with_extension("meta.json"))
                        .ok()
                        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                        .unwrap_or_default(),
                    parsed(file, roots, true),
                ),
                Source::Lines(lines) => {
                    (serde_json::Value::Null, rules::agent_runs_of(lines, roots))
                }
            };
            let a = rules::agent_summary(&sub.id, &meta, &runs, sub.is_running);
            AgentSummary {
                agent_type: or(a.agent_type, &sub.agent_type),
                description: or(a.description, &sub.summary),
                tool_use_id: or(a.tool_use_id, &sub.tool_use_id),
                model: or(a.model, &sub.model),
                ..a
            }
        })
        .collect()
}

/// The runs of a subagent's or a teammate's own transcript at `path`.
pub fn agent_runs(path: &Path, roots: &Roots) -> Vec<Run> {
    parsed(path, roots, true)
}

/// The runs of one file, parsed again only when its size or time moved.
/// `own`: the file is an agent's own transcript ([`rules::parse_agent_runs`]).
fn parsed(path: &Path, roots: &Roots, own: bool) -> Vec<Run> {
    let meta = std::fs::metadata(path).ok();
    let key = (
        meta.as_ref().map_or(0, |m| m.len()),
        meta.and_then(|m| m.modified().ok()),
    );
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = cache.get_or_insert_with(HashMap::new);
    if let Some((len, at, runs)) = map.get(path) {
        if (*len, *at) == key {
            return runs.clone();
        }
    }
    let lines = read_tail(path, TAIL_BYTES);
    let lines = lines.iter().map(String::as_str);
    let runs = if own {
        rules::parse_agent_runs(lines, roots)
    } else {
        rules::parse_runs(lines, roots)
    };
    map.insert(path.to_path_buf(), (key.0, key.1, runs.clone()));
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transcript_lists_its_newest_turns_and_follows_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("s.jsonl");
        let turn = |n: u32| {
            format!(
                "{}\n{}\n",
                serde_json::json!({"type":"user","timestamp":format!("2026-12-04T10:0{n}:00Z"),"message":{"role":"user","content":format!("ask {n}")}}),
                serde_json::json!({"type":"assistant","timestamp":format!("2026-12-04T10:0{n}:05Z"),"message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":format!("answer {n}")}]}}),
            )
        };
        std::fs::write(&file, turn(1) + &turn(2) + &turn(3)).unwrap();
        let roots = Roots::default();
        let t = transcript(&file, &roots, false, 2);
        assert_eq!(t.total, 3);
        assert_eq!(
            t.turns
                .iter()
                .map(|r| r.prompt.as_str())
                .collect::<Vec<_>>(),
            ["ask 2", "ask 3"]
        );
        assert_eq!(t.stamp, file_stamp(&file));
        std::fs::write(&file, turn(1) + &turn(2) + &turn(3) + &turn(4)).unwrap();
        let t2 = transcript(&file, &roots, false, 10);
        assert_ne!(t2.stamp, t.stamp);
        assert_eq!(t2.total, 4, "a change is read again");
        assert_eq!(t2.turns[3].answer, "answer 4");

        // A subagent's card reads the meta beside its transcript.
        let sub_file = tmp.path().join("agent-1.jsonl");
        std::fs::write(&sub_file, turn(5)).unwrap();
        std::fs::write(
            tmp.path().join("agent-1.meta.json"),
            r#"{"agentType":"Explore","description":"Look around","toolUseId":"toolu_9"}"#,
        )
        .unwrap();
        let sub = Subagent {
            id: "agent-1".into(),
            ..Default::default()
        };
        let cards = agent_summaries(&[(sub, Source::File(sub_file))], &roots);
        assert_eq!(
            (
                cards[0].agent_type.as_str(),
                cards[0].tool_use_id.as_str(),
                cards[0].task.as_str()
            ),
            ("Explore", "toolu_9", "ask 5")
        );
    }

    #[test]
    fn a_conversation_is_read_whole_however_long_its_file() {
        use std::io::Write;
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("long.jsonl");
        let ask = |text: &str| {
            serde_json::json!({"type":"user","message":{"role":"user","content":text}}).to_string()
        };
        let data = "A".repeat(9 * 1024 * 1024);
        let shot = serde_json::json!({"type":"user","uuid":"shot","message":{"role":"user","content":[
            {"type":"image","source":{"type":"base64","media_type":"image/png","data":data}}]}});
        let roots = Roots::default();
        let prompts = || -> Vec<String> {
            let t = transcript(&file, &roots, false, 100);
            assert_eq!(t.total, t.turns.len());
            t.turns.into_iter().map(|r| r.prompt).collect()
        };
        std::fs::write(&file, format!("{}\n{shot}\n", ask("first"))).unwrap();
        assert_eq!(prompts(), ["first", "[image]"]);
        let (mime, read) = picture(&file, &roots, false, "shot:0").unwrap();
        assert_eq!((mime.as_str(), read.len()), ("image/png", data.len()));
        assert!(picture(&file, &roots, false, "other:0").is_none());

        // What is appended joins it; half a line waits for its other half.
        let mut end = std::fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap();
        let third = ask("third");
        let (half, rest) = third.split_at(20);
        end.write_all(half.as_bytes()).unwrap();
        assert_eq!(prompts().len(), 2);
        end.write_all(rest.as_bytes()).unwrap();
        assert_eq!(
            prompts(),
            ["first", "[image]", "third"],
            "whole, its newline still to come"
        );
        end.write_all(format!("\n{}\n", ask("fourth")).as_bytes())
            .unwrap();
        assert_eq!(prompts(), ["first", "[image]", "third", "fourth"]);

        // Rewritten, longer than what was read of it or shorter: read again.
        let other = serde_json::json!({"type":"user","message":{"role":"user","content":"B".repeat(10 * 1024 * 1024)}});
        std::fs::write(&file, format!("{other}\n{}\n", ask("new"))).unwrap();
        assert_eq!(prompts()[1..], ["new"]);
        std::fs::write(&file, ask("short")).unwrap();
        assert_eq!(prompts(), ["short"]);
    }

    #[test]
    fn a_keepers_runs_come_from_its_transcript_and_pair_with_its_calls() {
        use crate::infrastructure::fs::backend::encode_project_dir;
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path().join("projects");
        let dir = projects.join(encode_project_dir("/w/repo"));
        std::fs::create_dir_all(&dir).unwrap();
        let lines = [
            r#"{"type":"user","timestamp":"2026-12-04T10:00:00Z","message":{"role":"user","content":"[clash keeper call · you] go"}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-04T10:00:05Z","message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"Done."}]}}"#,
        ];
        let file = dir.join("k-1.jsonl");
        std::fs::write(&file, lines.join("\n")).unwrap();
        let dirs = TranscriptDirs {
            homes: [(AgentKind::Claude, tmp.path().to_path_buf())].into(),
            user: tmp.path().to_path_buf(),
        };
        let keeper = Keeper {
            session_id: "k-1".into(),
            cwd: "/w/repo".into(),
            agent: "claude".into(),
            ..Default::default()
        };
        let call = Call {
            id: "c1".into(),
            state: crate::domain::keeper::CallState::Sent,
            sent_at: 1_796_378_400_000,
            ..Default::default()
        };
        let runs = keeper_runs(&dirs, &keeper, "/k", std::slice::from_ref(&call));
        assert_eq!(runs.len(), 1);
        assert_eq!(
            (runs[0].call_id.as_str(), runs[0].answer.as_str()),
            ("c1", "Done.")
        );
        // A transcript in another project folder is found too, and a change
        // is read again.
        std::fs::remove_file(&file).unwrap();
        let other = projects.join("-elsewhere");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("k-1.jsonl"), lines[0]).unwrap();
        let runs = keeper_runs(&dirs, &keeper, "/k", &[]);
        assert_eq!(runs[0].end, crate::domain::activity::RunEnd::Working);
        let hermes = Keeper {
            agent: "hermes".into(),
            ..keeper
        };
        assert!(
            keeper_runs(&dirs, &hermes, "/k", &[]).is_empty(),
            "Hermes keeps no transcript file"
        );
    }
}
