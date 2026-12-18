//! Usage statistics, IO half: asks every agent CLI what its sessions spent
//! (`Runtime::usage`), names them from clash's registry, and builds the
//! report (`application::usage`). Reads only. `docs/insights.md` → *Usage*.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use crate::application::insights as ins;
use crate::application::usage::{self, Known, SessionUsage, UsageReport};
use crate::infrastructure::config::Config;
use crate::infrastructure::hooks::registry;
use crate::infrastructure::keepers::local;

/// `f(0..n)`, on a few threads, in order: the work is parsing.
pub fn each<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism()
        .map(|t| t.get())
        .unwrap_or(1)
        .clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut out: Vec<(usize, T)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= n {
                            break;
                        }
                        mine.push((i, f(i)));
                    }
                    mine
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_default())
            .collect()
    });
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, v)| v).collect()
}

/// One transcript, streamed line by line through its agent CLI's reader.
pub fn read_file(path: &Path, read: fn(&str, &mut SessionUsage), out: &mut SessionUsage) {
    let Ok(file) = std::fs::File::open(path) else {
        return;
    };
    let mut reader = BufReader::with_capacity(1 << 20, file);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        read(&String::from_utf8_lossy(&buf), out);
    }
}

pub fn written_since(path: &Path, from_ms: i64) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .is_some_and(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX) >= from_ms)
}

/// Every `.jsonl` under `dir`, at most `depth` folders down.
pub fn jsonl_under(dir: &Path, depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.extension().is_some_and(|x| x == "jsonl") {
            out.push(path);
        } else if depth > 1 && path.is_dir() {
            out.extend(jsonl_under(&path, depth - 1));
        }
    }
    out.sort();
    out
}

/// Which GUI workspace owns each session, from the GUI's saved state — the
/// file `gui_state_path` names in gui/src-tauri/src/main.rs. Empty without it.
fn gui_workspaces() -> HashMap<String, String> {
    dirs::data_dir()
        .map(|d| d.join("clash").join("gui-state.json"))
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|blob| usage::workspaces(&blob))
        .unwrap_or_default()
}

/// What clash knows of every session it started: the registry under each id
/// an entry went by, then the names saved for sessions it no longer lists.
fn known_sessions() -> HashMap<String, Known> {
    let mut out = HashMap::new();
    let workspaces = gui_workspaces();
    for (key, entry) in registry::load() {
        let mut fact = usage::known(&entry);
        let ids: Vec<String> = std::iter::once(key)
            .chain(std::iter::once(entry.claude_session_id.clone()))
            .chain(entry.previous_ids.iter().cloned())
            .filter(|id| !id.is_empty())
            .collect();
        if let Some(name) = ids.iter().find_map(|id| workspaces.get(id)) {
            fact.workspace.clone_from(name);
        }
        for id in ids {
            out.entry(id).or_insert_with(|| fact.clone());
        }
    }
    for (id, name) in crate::infrastructure::hooks::read_all_session_names() {
        out.entry(id).or_insert_with(|| usage::known_by_name(&name));
    }
    out
}

/// Every agent CLI's sessions written since `from`, and `build` over them.
fn over<T>(cfg: &Config, from: i64, build: impl FnOnce(usage::Sources) -> T) -> T {
    let sessions: Vec<SessionUsage> = crate::infrastructure::harness::all()
        .flat_map(|r| r.usage(&r.settings(cfg).home, from))
        .collect();
    let home = dirs::home_dir()
        .map(|h| h.to_string_lossy().into_owned())
        .unwrap_or_default();
    build(usage::Sources {
        sessions,
        known: &known_sessions(),
        exclude: &ins::exclude_list(&cfg.insights.exclude, &home),
        from_ms: from,
        to_ms: i64::MAX,
        days: 0,
        home: &home,
        local: &local,
        agent_label: &|kind| crate::application::harness::of(kind).label(),
        filter: &usage::Filter::default(),
    })
}

/// The last `days` days of usage under `filter`, over every agent CLI.
/// Writes nothing.
pub fn report(cfg: &Config, days: u32, now: i64, filter: &usage::Filter) -> UsageReport {
    let days = days.clamp(1, usage::MAX_DAYS);
    let from = now - i64::from(days) * 86_400_000;
    over(cfg, from, |src| {
        usage::build_report(usage::Sources {
            to_ms: now,
            days,
            filter,
            ..src
        })
    })
}

/// One local day of usage (`YYYY-MM-DD`) under `filter`: today up to now.
pub fn report_day(
    cfg: &Config,
    date: &str,
    now: i64,
    filter: &usage::Filter,
) -> Result<UsageReport, String> {
    let (from, to) = usage::day_window(date, now, |d| {
        use chrono::TimeZone;
        chrono::Local
            .from_local_datetime(&d.and_hms_opt(0, 0, 0)?)
            .earliest()
            .map(|t| t.timestamp_millis())
    })?;
    Ok(over(cfg, from, |src| {
        usage::build_report(usage::Sources {
            to_ms: to,
            days: 1,
            filter,
            ..src
        })
    }))
}

/// The last hour, minute by minute, under `filter`. Reads only the
/// transcripts written in that hour.
pub fn live(cfg: &Config, now: i64, filter: &usage::Filter) -> usage::LiveUsage {
    over(cfg, usage::live_from(now), |src| {
        usage::build_live(usage::Sources { filter, ..src }, now)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_keeps_the_order_and_finds_nested_transcripts() {
        assert_eq!(
            each(50, |i| i * 2),
            (0..50).map(|i| i * 2).collect::<Vec<_>>()
        );
        assert!(each(0, |i| i).is_empty());
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(dir.path().join("a/b/c")).unwrap();
        for f in [
            "x.jsonl",
            "a/y.jsonl",
            "a/b/z.jsonl",
            "a/b/c/deep.jsonl",
            "a/n.json",
        ] {
            std::fs::write(dir.path().join(f), "{}\n").unwrap();
        }
        let names: Vec<String> = jsonl_under(dir.path(), 3)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["z.jsonl", "y.jsonl", "x.jsonl"]);
        assert!(written_since(&dir.path().join("x.jsonl"), 0));
        assert!(!written_since(&dir.path().join("x.jsonl"), i64::MAX));
        assert!(!written_since(&dir.path().join("gone"), 0));
    }

    #[test]
    fn a_claude_code_session_is_read_with_its_subagents() {
        let home = tempfile::TempDir::new().unwrap();
        let project = home.path().join("projects/-Users-me-app");
        std::fs::create_dir_all(project.join("s1/subagents")).unwrap();
        let line = |id: &str| {
            format!(
                r#"{{"message":{{"model":"claude-opus-5-5","id":"{id}","role":"assistant","content":[],"usage":{{"input_tokens":1000000,"output_tokens":0}}}},"type":"assistant","timestamp":"2026-12-16T07:11:33.071Z","cwd":"/Users/me/app"}}"#
            )
        };
        std::fs::write(project.join("s1.jsonl"), format!("{}\n", line("m1"))).unwrap();
        std::fs::write(
            project.join("s1/subagents/agent-a.jsonl"),
            format!("{}\n{}\n", line("m2"), line("m1")),
        )
        .unwrap();
        let got = crate::infrastructure::harness::all()
            .flat_map(|r| r.usage(home.path(), 0))
            .collect::<Vec<_>>();
        assert_eq!(got.len(), 1);
        let s = &got[0];
        assert_eq!((s.id.as_str(), s.cwd.as_str()), ("s1", "/Users/me/app"));
        assert_eq!(
            s.calls.len(),
            2,
            "m1 copied into the subagent is one answer"
        );
        assert_eq!(s.calls.iter().filter(|c| c.sub).count(), 1);
        assert_eq!(s.calls[0].cost, Some(4.0));
        // Nothing written since: nothing read.
        assert!(crate::infrastructure::harness::all()
            .flat_map(|r| r.usage(home.path(), i64::MAX))
            .next()
            .is_none());
    }
}
