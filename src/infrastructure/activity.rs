//! A keeper's runs, read from its transcripts: the IO half of
//! `application::activity`. A parse is cached per file until it changes,
//! because both frontends list keepers every few seconds.

use crate::application::activity::{self as rules, Roots};
use crate::domain::activity::{AgentSummary, Run, Transcript};
use crate::domain::entities::AgentKind;
use crate::domain::entities::Subagent;
use crate::domain::keeper::{Call, Keeper};
use crate::infrastructure::config::Config;
use crate::infrastructure::fs::backend::encode_project_dir;
use crate::infrastructure::hooks::registry;
use crate::infrastructure::omp;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

/// How much of a transcript's end is read: enough for the latest runs.
const TAIL_BYTES: u64 = 2 * 1024 * 1024;

/// Where transcripts live: Claude Code's projects and OMP's agent folder.
#[derive(Debug, Clone, Default)]
pub struct TranscriptDirs {
    pub projects: PathBuf,
    pub omp: PathBuf,
    pub user: PathBuf,
}

impl TranscriptDirs {
    pub fn from_config(cfg: &Config) -> Self {
        Self {
            projects: cfg.claude_dir().join("projects"),
            omp: cfg.omp_dir(),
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

/// Every transcript file the ids have: Claude Code's under the cwd's project
/// folder (else any project folder), OMP's by its file name.
fn transcripts(dirs: &TranscriptDirs, agent: AgentKind, cwd: &str, ids: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for id in ids {
        let found = match agent {
            AgentKind::Claude => claude_transcript(&dirs.projects, cwd, id),
            AgentKind::Omp => omp::find_session_file(&dirs.omp, id),
            AgentKind::Hermes => None,
        };
        if let Some(p) = found.filter(|p| !out.contains(p)) {
            out.push(p);
        }
    }
    out
}

fn claude_transcript(projects: &Path, cwd: &str, id: &str) -> Option<PathBuf> {
    let name = format!("{id}.jsonl");
    let direct = projects.join(encode_project_dir(cwd)).join(&name);
    if direct.is_file() {
        return Some(direct);
    }
    std::fs::read_dir(projects)
        .ok()?
        .flatten()
        .map(|d| d.path().join(&name))
        .find(|p| p.is_file())
}

/// How much of a transcript the Conversation view reads: the newest turns
/// of even a long session; past it, `truncated` says earlier ones are left out.
const TRANSCRIPT_BYTES: u64 = 8 * 1024 * 1024;

/// A parsed transcript: its stamp, runs, model and effort.
type CachedTranscript = (String, Vec<Run>, Option<rules::SeenModel>, Option<String>);
static TRANSCRIPTS: Mutex<Option<HashMap<(PathBuf, bool), CachedTranscript>>> = Mutex::new(None);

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

/// Conversations kept parsed at once; past it the cache starts over.
const MAX_CACHED: usize = 16;

/// The newest `count` turns of the conversation at `path`, read whole
/// ([`rules::parse_transcript`]; `own`: a subagent's own file), parsed again
/// only when the file changed.
pub fn transcript(path: &Path, roots: &Roots, own: bool, count: usize) -> Transcript {
    let stamp = file_stamp(path);
    let len = std::fs::metadata(path).map_or(0, |m| m.len());
    let key = (path.to_path_buf(), own);
    let cached = || {
        let cache = TRANSCRIPTS.lock().unwrap_or_else(|e| e.into_inner());
        let (at, runs, model, effort) = cache.as_ref()?.get(&key)?;
        (*at == stamp).then(|| (runs.clone(), model.clone(), effort.clone()))
    };
    let (runs, model, effort) = cached().unwrap_or_else(|| {
        // Read and parsed with the cache unlocked: a long conversation at
        // work must not hold up the read of another.
        let lines = omp::read_tail(path, TRANSCRIPT_BYTES);
        let all = || lines.iter().map(String::as_str);
        let runs = rules::parse_transcript(all(), roots, own);
        let model = rules::latest_model(all());
        let effort = rules::latest_effort(all());
        let mut cache = TRANSCRIPTS.lock().unwrap_or_else(|e| e.into_inner());
        let map = cache.get_or_insert_with(HashMap::new);
        if map.len() >= MAX_CACHED && !map.contains_key(&key) {
            map.clear();
        }
        map.insert(
            key.clone(),
            (stamp.clone(), runs.clone(), model.clone(), effort.clone()),
        );
        (runs, model, effort)
    });
    let (turns, total) = rules::newest_turns(runs, count);
    let (model, model_name) = model.map_or((None, None), |m| (Some(m.id), Some(m.name)));
    Transcript {
        turns,
        total,
        truncated: len > TRANSCRIPT_BYTES,
        stamp,
        model,
        model_name,
        effort,
    }
}

/// The largest picture handed to a page, as base64.
const MAX_PICTURE: usize = 12 * 1024 * 1024;

/// The picture `id` names in the conversation at `path`
/// ([`rules::picture_in`]): `(mime, base64 data)`, read from the part of the
/// file its turns come from.
pub fn picture(path: &Path, id: &str) -> Option<(String, String)> {
    if !rules::is_picture_id(id) {
        return None;
    }
    omp::read_tail(path, TRANSCRIPT_BYTES)
        .iter()
        .rev()
        .find_map(|line| rules::picture_in(line, id))
        .filter(|(_, data)| data.len() <= MAX_PICTURE)
}

/// Each subagent's card, from its transcript and the `.meta.json` beside it.
pub fn agent_summaries(subs: &[(Subagent, PathBuf)], roots: &Roots) -> Vec<AgentSummary> {
    subs.iter()
        .map(|(sub, file)| {
            let meta = std::fs::read_to_string(file.with_extension("meta.json"))
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .unwrap_or_default();
            let runs = parsed(file, roots, true);
            let mut a = rules::agent_summary(&sub.id, &meta, &runs, sub.is_running);
            if a.agent_type.is_empty() {
                a.agent_type = sub.agent_type.clone();
            }
            if a.description.is_empty() {
                a.description = sub.summary.clone();
            }
            a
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
    let lines = omp::read_tail(path, TAIL_BYTES);
    let lines = lines.iter().map(String::as_str);
    let runs = if own {
        rules::parse_agent_runs(lines, roots)
    } else {
        rules::parse_runs(lines, roots)
    };
    map.insert(path.to_path_buf(), (key.0, key.1, runs.clone()));
    runs
}

/// The model the Claude Code process `pid` started on, for a session whose
/// transcript names none yet (`rules::claude_launch_model`).
pub fn claude_launch_model(pid: Option<u32>, cwd: &str) -> Option<rules::SeenModel> {
    let argv = pid
        .and_then(|pid| {
            let mut cmd = std::process::Command::new("ps");
            cmd.args(["-o", "args=", "-p", &pid.to_string()]);
            crate::infrastructure::connections::run_bounded(cmd, std::time::Duration::from_secs(2))
                .ok()
        })
        .map(|ran| ran.stdout)
        .unwrap_or_default();
    let env = std::env::var("ANTHROPIC_MODEL").ok();
    let home = dirs::home_dir().unwrap_or_default();
    let cwd = Path::new(cwd);
    let files = [
        cwd.join(".claude/settings.local.json"),
        cwd.join(".claude/settings.json"),
        home.join(".claude/settings.json"),
    ];
    let texts: Vec<String> = files
        .iter()
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    rules::claude_launch_model(&argv, env.as_deref(), &texts)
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
        assert_eq!((t.total, t.truncated), (3, false));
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
        let cards = agent_summaries(&[(sub, sub_file)], &roots);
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
    fn a_keepers_runs_come_from_its_transcript_and_pair_with_its_calls() {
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
            projects: projects.clone(),
            omp: tmp.path().join("omp"),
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
