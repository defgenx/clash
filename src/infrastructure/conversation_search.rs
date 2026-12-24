//! Reads every past conversation for a query, IO half of
//! `application::conversation_search`: each agent CLI searches its own
//! (`Runtime::search`), and clash's registry names them. Reads only.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::application::activity::said;
use crate::application::conversation_search::{self as rules, Found, Query, SearchReport};
use crate::application::registry::entry_key_for;
use crate::domain::entities::AgentKind;
use crate::infrastructure::config::Config;
use crate::infrastructure::hooks::registry;

/// How long one search reads for; the newest conversations are read first.
const BUDGET: Duration = Duration::from_secs(12);

/// The search running now: a newer one ends those before it.
static LATEST: AtomicU64 = AtomicU64::new(0);

/// When a search gives up: its time is over, or a newer one started.
#[derive(Debug, Clone, Copy)]
pub struct Limit {
    id: u64,
    until: Instant,
}

impl Limit {
    fn start() -> Self {
        Self {
            id: LATEST.fetch_add(1, Ordering::SeqCst) + 1,
            until: Instant::now() + BUDGET,
        }
    }
    pub fn over(&self) -> bool {
        Instant::now() >= self.until || LATEST.load(Ordering::SeqCst) != self.id
    }
}

/// The conversations of every agent CLI that answer `text`, newest first.
/// Empty for a query too short to run.
pub fn search(cfg: &Config, text: &str) -> SearchReport {
    let limit = Limit::start();
    let Some(query) = Query::parse(text) else {
        return SearchReport::default();
    };
    let mut reports: Vec<SearchReport> = crate::infrastructure::harness::all()
        .map(|r| r.search(&r.settings(cfg).home, &query, &limit))
        .collect();
    let known = registry::load();
    let names = crate::infrastructure::hooks::read_all_session_names();
    for found in reports.iter_mut().flat_map(|r| &mut r.found) {
        name(found, &known, &names);
    }
    rules::merge(reports)
}

/// The row clash lists a conversation under, and the name it has there.
fn name(
    f: &mut Found,
    known: &HashMap<String, registry::ClashSession>,
    names: &HashMap<String, String>,
) {
    let conversation = f.id.clone();
    if let Some(key) = entry_key_for(known, &conversation) {
        if let Some(entry) = known.get(&key) {
            if !entry.name.is_empty() {
                f.title.clone_from(&entry.name);
            }
            if f.cwd.is_empty() {
                f.cwd.clone_from(&entry.cwd);
            }
        }
        f.id = key;
    } else if let Some(n) = names.get(&conversation).filter(|n| !n.is_empty()) {
        f.title.clone_from(n);
    }
}

/// A transcript to search: the conversation's id, its project folder's name
/// and its file.
pub struct Transcript {
    pub id: String,
    pub project: String,
    pub path: PathBuf,
}

impl Transcript {
    pub fn new(id: String, path: PathBuf) -> Self {
        let project = path
            .parent()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self { id, project, path }
    }
}

/// Search one agent CLI's transcript files, newest first, on a few threads.
pub fn in_files(
    agent: AgentKind,
    files: Vec<Transcript>,
    query: &Query,
    limit: &Limit,
) -> SearchReport {
    let mut files: Vec<(std::time::SystemTime, Transcript)> = files
        .into_iter()
        .filter_map(|t| {
            let m = std::fs::metadata(&t.path).ok()?;
            (m.len() > 0).then_some((m.modified().ok()?, t))
        })
        .collect();
    files.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    let (searched, hit) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let found = crate::infrastructure::usage::each(files.len(), |i| {
        if hit.load(Ordering::Relaxed) >= rules::MAX_FOUND || limit.over() {
            return None;
        }
        let f = in_file(agent, &files[i].1, query, limit);
        if !limit.over() {
            searched.fetch_add(1, Ordering::Relaxed);
        }
        if f.is_some() {
            hit.fetch_add(1, Ordering::Relaxed);
        }
        f
    });
    SearchReport {
        found: found.into_iter().flatten().collect(),
        searched: searched.into_inner(),
        total: files.len(),
    }
}

fn in_file(agent: AgentKind, t: &Transcript, query: &Query, limit: &Limit) -> Option<Found> {
    let file = std::fs::File::open(&t.path).ok()?;
    let mut reader = BufReader::with_capacity(1 << 20, file);
    let finder = memchr::memmem::Finder::new(query.needle());
    let (mut line, mut low) = (Vec::new(), Vec::new());
    let mut out = Found {
        id: t.id.clone(),
        agent,
        project: t.project.clone(),
        ..Found::default()
    };
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if limit.over() {
            break;
        }
        low.clear();
        low.extend(line.iter().map(u8::to_ascii_lowercase));
        // Every line until the first prompt is read, for the title.
        if finder.find(&low).is_none() && !out.title.is_empty() {
            continue;
        }
        let Some(s) = said(&String::from_utf8_lossy(&line)) else {
            continue;
        };
        if out.title.is_empty() && s.you {
            out.title = rules::title_of(&s.text);
        }
        if query.matches(&s.text) {
            if !s.cwd.is_empty() {
                out.cwd = s.cwd;
            }
            out.note(query, s.you, s.at, &s.text);
        }
    }
    (out.hits > 0).then_some(out)
}

/// `<folder>/*.jsonl`, each a conversation named by its file.
pub fn jsonl_in(folder: &Path) -> Vec<Transcript> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|path| {
            let id = path.file_stem()?.to_string_lossy().into_owned();
            Some(Transcript::new(id, path))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Limit::start` ends the searches before it, so these run in one test.
    #[test]
    fn transcripts_are_searched_newest_first_and_a_newer_search_ends_it() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("-tmp-demo");
        std::fs::create_dir_all(&folder).unwrap();
        let user = |t: &str, at: &str| {
            format!(
                r#"{{"type":"user","cwd":"/tmp/demo","timestamp":"{at}","message":{{"role":"user","content":"{t}"}}}}"#
            )
        };
        let agent = |t: &str, at: &str| {
            format!(
                r#"{{"type":"assistant","timestamp":"{at}","message":{{"role":"assistant","content":[{{"type":"text","text":"{t}"}}]}}}}"#
            )
        };
        std::fs::write(
            folder.join("one.jsonl"),
            [
                user("Fix the login page", "2026-12-01T10:00:00Z"),
                agent("The Kafka lag comes from here", "2026-12-01T10:01:00Z"),
                r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"kafka lag"}]}}"#.into(),
            ]
            .join("\n"),
        )
        .unwrap();
        std::fs::write(
            folder.join("two.jsonl"),
            user("Nothing to see", "2026-12-02T10:00:00Z"),
        )
        .unwrap();
        let q = Query::parse("kafka lag").unwrap();
        let limit = Limit::start();
        let r = in_files(AgentKind::default(), jsonl_in(&folder), &q, &limit);
        assert_eq!((r.searched, r.total, r.found.len()), (2, 2, 1));
        let f = &r.found[0];
        assert_eq!(
            (f.id.as_str(), f.title.as_str()),
            ("one", "Fix the login page")
        );
        assert_eq!(
            (f.hits, f.you),
            (1, false),
            "a tool's output is not a message"
        );
        assert_eq!(f.project, "-tmp-demo");

        let newer = Limit::start();
        assert!(limit.over() && !newer.over());
        let r = in_files(AgentKind::default(), jsonl_in(&folder), &q, &limit);
        assert_eq!((r.searched, r.found.len()), (0, 0));
    }
}
