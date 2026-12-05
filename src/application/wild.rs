//! Agent processes running outside clash's daemon ("wild"), as the session
//! pipeline sees them: what each one runs and which session it belongs to.
//! The scan that finds them is `infrastructure::process_scan`.

use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use crate::domain::entities::Session;

/// A running `claude` process discovered outside clash's daemon.
///
/// All correlation-relevant data is captured at scan time so the pure
/// [`correlate_wild_to_sessions`] never needs to do IO.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WildProcess {
    pub pid: u32,
    /// Full command line as `ps` reported it.
    pub command: String,
    /// Working directory, if a probe was able to read it. `None` on
    /// permission errors or if the process exited mid-scan.
    pub cwd: Option<String>,
    /// Session ids derived from `.jsonl` files the process holds open
    /// (basename without the `.jsonl` extension). Populated by the probe
    /// during gather; empty if the probe yielded nothing or the process
    /// holds no `.jsonl` file (e.g. transient state).
    ///
    /// Note: Claude Code opens the `.jsonl` in append-and-close mode, so
    /// in practice this is empty for live wild sessions. `argv_session_ids`
    /// is the workhorse for those.
    pub open_jsonl_session_ids: Vec<String>,
    /// Session ids parsed out of argv flags `--resume <id>` /
    /// `--session-id <id>` (and the `=`-form variants). Pure to compute,
    /// no probe IO required, and survives Claude's append-and-close
    /// pattern that defeats fd-based correlation.
    pub argv_session_ids: Vec<String>,
    /// Wall-clock instant the process started, computed at gather time
    /// as `SystemTime::now() - etime`. `None` when the etime probe
    /// failed (process exited mid-scan, ps unavailable). Consumers
    /// filter wild rows so only post-clash-start processes appear in
    /// the EXTERNAL section — pre-existing claudes from before this
    /// clash launched are intentionally hidden.
    pub started_at: Option<SystemTime>,
}

impl WildProcess {
    /// Iterate over all session ids associated with this process —
    /// fd-derived first, then argv-derived. Order matters because
    /// [`correlate_wild_to_sessions`] uses first-match-wins and fd
    /// evidence (when available) is strictly more authoritative than
    /// argv (which can lie if a user passed a stale `--resume`).
    pub fn session_ids(&self) -> impl Iterator<Item = &str> {
        self.open_jsonl_session_ids
            .iter()
            .map(String::as_str)
            .chain(self.argv_session_ids.iter().map(String::as_str))
    }
}

/// Which agent CLI a command line runs, by executable basename — `claude`,
/// `omp`, or a JS runtime (`bun`/`node`) running an `omp` script, which is how
/// omp's `#!/usr/bin/env bun` shebang shows up in `ps`. Basename-exact, so
/// `/Users/foo/claude-experiments/runner` is not an agent. A Hermes chat is
/// recognised by [`hermes_chat_args`].
pub fn agent_of_command(command: &str) -> Option<crate::domain::entities::AgentKind> {
    use crate::domain::entities::AgentKind;
    let base = |t: &str| t.rsplit('/').next().unwrap_or(t).to_string();
    let mut tokens = command.split_whitespace();
    match base(tokens.next()?).as_str() {
        "claude" => Some(AgentKind::Claude),
        "omp" => Some(AgentKind::Omp),
        "bun" | "node" => (base(tokens.next()?) == "omp").then_some(AgentKind::Omp),
        _ => hermes_chat_args(command).map(|_| AgentKind::Hermes),
    }
}

/// The line `hermes`'s launcher ends its inline Python with; what follows it
/// in `ps` is the user's argv. The launcher runs as `python3 -I -c '<script>'
/// <args>`, so no basename names it.
const HERMES_LAUNCHER_MARKER: &str = "from hermes_cli.main import main";

/// The argv of a Hermes **chat** (bare `hermes` is one too): after the
/// launcher's inline script, or after a `python3 …/hermes` script path. Any
/// other subcommand — the gateway, `sessions list` — is not a session.
pub fn hermes_chat_args(command: &str) -> Option<Vec<String>> {
    let base = |t: &str| t.rsplit('/').next().unwrap_or(t).to_string();
    // `ps` prints the inline script's newlines as `\012`.
    let command = command.replace("\\012", " ");
    let mut tokens = command.split_whitespace();
    let first = base(tokens.next()?);
    let args: Vec<String> = if first == "hermes" {
        tokens.map(str::to_string).collect()
    } else if first.starts_with("python") {
        match command.split_once(HERMES_LAUNCHER_MARKER) {
            Some((_, rest)) => rest
                .split_once("sys.exit(main())")
                .map_or(rest, |(_, a)| a)
                .split_whitespace()
                .map(str::to_string)
                .collect(),
            None => {
                let mut rest = command
                    .split_whitespace()
                    .skip(1)
                    .skip_while(|t| t.starts_with('-'));
                if base(rest.next()?) != "hermes" {
                    return None;
                }
                rest.map(str::to_string).collect()
            }
        }
    } else {
        return None;
    };
    let sub = args.iter().position(|a| !a.starts_with('-'));
    // A flag's value can come first (`-m x chat`); only a non-chat
    // subcommand in first position disqualifies on sight.
    match sub {
        None => Some(args),
        Some(i) if args[i] == "chat" => Some(args),
        Some(0) => None,
        Some(_) => args.iter().any(|a| a == "chat").then_some(args),
    }
}

/// Map wild processes to session ids — `session_id → pid`. **Pure** —
/// uses only fields already populated on [`WildProcess`].
///
/// Strategy:
/// 1. If the process has any `open_jsonl_session_ids` and at least one
///    of them matches a session in `sessions`, that's an authoritative
///    correlation; first match wins.
/// 2. If no `.jsonl` match, fall back to cwd: among the sessions whose
///    cwd (or project_path) matches the process's cwd, pick the one
///    with the **latest** `last_modified` — the most recent
///    conversation in that directory. The association is dynamic:
///    re-evaluated on every scan, so it follows the newest conversation
///    as the wild claude writes new JSONLs.
/// 3. Process with no `.jsonl` match and no cwd: no entry.
pub fn correlate_wild_to_sessions(
    wild: &[WildProcess],
    sessions: &[Session],
) -> HashMap<String, u32> {
    let mut result = HashMap::new();
    let session_ids: HashSet<&str> = sessions.iter().map(|s| s.id.as_str()).collect();

    for w in wild {
        // 1. Open .jsonl OR argv flag → session id (authoritative).
        //    fd-derived ids come first (see `WildProcess::session_ids`)
        //    so they win over argv when both are present.
        let mut matched: Option<String> = None;
        for sid in w.session_ids() {
            if session_ids.contains(sid) {
                matched = Some(sid.to_string());
                break;
            }
        }
        if let Some(id) = matched {
            result.insert(id, w.pid);
            continue;
        }

        // 2. cwd fallback — latest conversation in that directory wins.
        if let Some(cwd) = &w.cwd {
            if let Some(id) = latest_session_for_cwd(sessions, cwd) {
                result.insert(id.to_string(), w.pid);
            }
            // Zero matches: leave the row Unknown.
        }
    }

    result
}

/// Pure: id of the session with the latest `last_modified` among those
/// whose cwd or project_path equals `cwd`. `last_modified` strings are
/// timestamp-prefixed (`YYYY-MM-DD HH:MM` or ISO 8601) so a plain
/// lexicographic max picks the most recent conversation.
pub fn latest_session_for_cwd<'a>(sessions: &'a [Session], cwd: &str) -> Option<&'a str> {
    if cwd.is_empty() {
        return None;
    }
    sessions
        .iter()
        .filter(|s| !s.is_synthetic_wild())
        .filter(|s| s.cwd.as_deref() == Some(cwd) || s.project_path == cwd)
        .max_by(|a, b| a.last_modified.cmp(&b.last_modified))
        .map(|s| s.id.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session_with(id: &str, cwd: Option<&str>) -> Session {
        Session {
            id: id.to_string(),
            cwd: cwd.map(|s| s.to_string()),
            ..Default::default()
        }
    }

    fn wild(pid: u32, cwd: Option<&str>, open_jsonl: &[&str]) -> WildProcess {
        WildProcess {
            pid,
            command: "claude".into(),
            cwd: cwd.map(|s| s.to_string()),
            open_jsonl_session_ids: open_jsonl.iter().map(|s| (*s).to_string()).collect(),
            argv_session_ids: Vec::new(),
            started_at: None,
        }
    }

    fn wild_argv(pid: u32, cwd: Option<&str>, argv_ids: &[&str]) -> WildProcess {
        WildProcess {
            pid,
            command: "claude".into(),
            cwd: cwd.map(|s| s.to_string()),
            open_jsonl_session_ids: Vec::new(),
            argv_session_ids: argv_ids.iter().map(|s| (*s).to_string()).collect(),
            started_at: None,
        }
    }

    #[test]
    fn omp_processes_are_agents_in_either_shape() {
        use crate::domain::entities::AgentKind;
        assert_eq!(
            agent_of_command("claude --resume x"),
            Some(AgentKind::Claude)
        );
        assert_eq!(agent_of_command("/opt/bin/omp"), Some(AgentKind::Omp));
        assert_eq!(
            agent_of_command("bun /Users/me/.bun/bin/omp --resume /s/-p/2026_ab.jsonl"),
            Some(AgentKind::Omp)
        );
        assert_eq!(agent_of_command("bun run dev"), None);
        assert_eq!(
            agent_of_command("/Users/me/claude-experiments/runner"),
            None
        );
    }

    #[test]
    fn correlate_basename_match_wins_over_cwd() {
        // Two sessions share /repo. Open .jsonl points at sess-A — must
        // pick sess-A, not pick arbitrarily from the cwd-matching pair.
        let wild = vec![wild(123, Some("/repo"), &["sess-A"])];
        let sessions = vec![
            session_with("sess-A", Some("/repo")),
            session_with("sess-B", Some("/repo")),
        ];
        let map = correlate_wild_to_sessions(&wild, &sessions);
        assert_eq!(map.get("sess-A"), Some(&123));
        assert!(!map.contains_key("sess-B"));
    }

    #[test]
    fn correlate_cwd_unique_match_used_when_no_fd_match() {
        let wild = vec![wild(200, Some("/repo"), &[])];
        let sessions = vec![session_with("only-one", Some("/repo"))];
        let map = correlate_wild_to_sessions(&wild, &sessions);
        assert_eq!(map.get("only-one"), Some(&200));
    }

    #[test]
    fn correlate_cwd_multiple_matches_picks_latest_conversation() {
        // Two sessions in same repo, no .jsonl info → the most recently
        // modified conversation wins (dynamic latest-conv association).
        let wild = vec![wild(300, Some("/repo"), &[])];
        let mut older = session_with("a", Some("/repo"));
        older.last_modified = "2026-06-10 09:00".to_string();
        let mut newer = session_with("b", Some("/repo"));
        newer.last_modified = "2026-06-11 14:30".to_string();
        let map = correlate_wild_to_sessions(&wild, &[older, newer]);
        assert_eq!(
            map.get("b"),
            Some(&300),
            "latest conversation must claim the wild PID"
        );
        assert!(!map.contains_key("a"));
    }

    #[test]
    fn latest_session_for_cwd_matches_project_path_too() {
        // Disk sessions have cwd=None but carry the decoded project
        // path — the fallback must still associate them.
        let mut s = session_with("disk", None);
        s.project_path = "/repo".to_string();
        s.last_modified = "2026-06-11 10:00".to_string();
        assert_eq!(latest_session_for_cwd(&[s], "/repo"), Some("disk"));
    }

    #[test]
    fn latest_session_for_cwd_skips_synthetic_rows() {
        let mut synth = session_with("wild-pid-300", Some("/repo"));
        synth.last_modified = "2026-06-11 23:59".to_string();
        assert_eq!(latest_session_for_cwd(&[synth], "/repo"), None);
    }

    #[test]
    fn correlate_no_cwd_no_fd_yields_no_entry() {
        let wild = vec![wild(400, None, &[])];
        let sessions = vec![session_with("a", Some("/repo"))];
        let map = correlate_wild_to_sessions(&wild, &sessions);
        assert!(map.is_empty());
    }

    #[test]
    fn correlate_ignores_open_jsonl_for_unknown_session() {
        // Process holds a .jsonl open whose basename matches NO session
        // in the list — that's not the session we're looking for.
        let wild = vec![wild(500, None, &["stale-id"])];
        let sessions = vec![session_with("abc", None)];
        let map = correlate_wild_to_sessions(&wild, &sessions);
        assert!(map.is_empty());
    }

    #[test]
    fn correlate_argv_session_id_match_when_no_fd() {
        // The bug we shipped against: lsof returns no .jsonl FD for
        // real wild claude sessions, but argv has the id. Correlation
        // must succeed.
        let wild = vec![wild_argv(8601, None, &["sess-A"])];
        let sessions = vec![session_with("sess-A", Some("/repo"))];
        let map = correlate_wild_to_sessions(&wild, &sessions);
        assert_eq!(map.get("sess-A"), Some(&8601));
    }

    #[test]
    fn correlate_fd_wins_over_argv_when_both_present() {
        // Defense-in-depth: if argv says one thing but the held .jsonl
        // says another, trust the fd evidence — the user might be in
        // a `--resume X` invocation that already swapped to session Y.
        let wild = vec![WildProcess {
            pid: 99,
            command: "claude --resume sess-ARGV".into(),
            cwd: None,
            open_jsonl_session_ids: vec!["sess-FD".into()],
            argv_session_ids: vec!["sess-ARGV".into()],
            started_at: None,
        }];
        let sessions = vec![
            session_with("sess-FD", None),
            session_with("sess-ARGV", None),
        ];
        let map = correlate_wild_to_sessions(&wild, &sessions);
        assert_eq!(map.get("sess-FD"), Some(&99));
        assert!(!map.contains_key("sess-ARGV"));
    }

    #[test]
    fn correlate_multiple_processes_independent() {
        let wild = vec![wild(11, Some("/r1"), &[]), wild(22, Some("/r2"), &[])];
        let sessions = vec![
            session_with("s1", Some("/r1")),
            session_with("s2", Some("/r2")),
        ];
        let map = correlate_wild_to_sessions(&wild, &sessions);
        assert_eq!(map.get("s1"), Some(&11));
        assert_eq!(map.get("s2"), Some(&22));
    }
}
