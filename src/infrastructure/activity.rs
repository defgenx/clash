//! A keeper's runs, read from its transcripts: the IO half of
//! `application::activity`. A parse is cached per file until it changes,
//! because both frontends list keepers every few seconds.

use crate::application::activity::{self as rules, Roots};
use crate::domain::activity::Run;
use crate::domain::entities::AgentKind;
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

/// The runs of one file, parsed again only when its size or time moved.
/// The runs of a subagent's or a teammate's own transcript at `path`.
pub fn agent_runs(path: &Path, roots: &Roots) -> Vec<Run> {
    parsed(path, roots, true)
}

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

#[cfg(test)]
mod tests {
    use super::*;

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
