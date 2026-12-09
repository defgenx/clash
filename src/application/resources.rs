//! Resources: how much memory and CPU each of clash's terminals holds, with
//! every process it started. Pure: a process snapshot and the daemon's
//! terminals in, totals and a tree out. IO in `infrastructure::resources`;
//! `docs/gui.md` → *Resources and disk space*.

use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

/// One process, as `ps -A -o pid=,ppid=,rss=,%cpu=,comm=` lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub rss_kb: u64,
    pub cpu: f32,
    pub command: String,
}

/// One line per process; `comm` comes last because it may hold spaces.
pub fn parse_ps(out: &str) -> Vec<Proc> {
    out.lines()
        .filter_map(|line| {
            let mut it = line.split_whitespace();
            let pid = it.next()?.parse().ok()?;
            let ppid = it.next()?.parse().ok()?;
            let rss_kb = it.next()?.parse().ok()?;
            let cpu = it.next()?.replace(',', ".").parse().ok()?;
            let command = it.collect::<Vec<_>>().join(" ");
            Some(Proc {
                pid,
                ppid,
                rss_kb,
                cpu,
                command,
            })
        })
        .collect()
}

/// macOS's `sysctl -n hw.memsize` (bytes) or Linux's `/proc/meminfo`.
pub fn parse_mem_total(out: &str) -> Option<u64> {
    let t = out.trim();
    if let Ok(bytes) = t.parse::<u64>() {
        return Some(bytes);
    }
    let line = t.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

/// A process's short name: the last part of its path.
pub fn proc_name(command: &str) -> String {
    let first = command.rsplit('/').next().unwrap_or(command);
    first.trim().to_string()
}

/// A terminal clash's daemon runs, with what the frontend knows of it.
#[derive(Debug, Clone, Default)]
pub struct Terminal {
    pub id: String,
    /// Its child's pid (an agent or a shell).
    pub pid: u32,
    pub name: String,
    /// The project it groups under.
    pub group: String,
    /// What it belongs to: a workflow item, a keeper, a team; may be empty.
    pub detail: String,
    /// An agent session, as opposed to a shell or an editor tab.
    pub agent: bool,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcRow {
    pub pid: u32,
    pub name: String,
    pub bytes: u64,
    pub cpu: f32,
    /// The terminal's own child: stopping it is stopping the session.
    pub root: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub agent: bool,
    pub status: String,
    pub bytes: u64,
    pub cpu: f32,
    /// Heaviest first, at most [`PROCS_SHOWN`].
    pub procs: Vec<ProcRow>,
    /// How many more it holds than `procs` lists.
    pub more: usize,
    /// The daemon still runs it but its child is gone.
    pub dead: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub label: String,
    pub bytes: u64,
    pub cpu: f32,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// The machine's memory; 0 when unknown.
    pub total_bytes: u64,
    /// clash itself and what it runs outside its terminals.
    pub clash_bytes: u64,
    pub clash_cpu: f32,
    pub agents_bytes: u64,
    pub terminals_bytes: u64,
    pub groups: Vec<Group>,
    /// Every process's CPU, summed (100 per busy core).
    pub machine_cpu: f32,
    /// The machine's cores; 0 when unknown. Set by the caller.
    pub cpus: u32,
}

pub const PROCS_SHOWN: usize = 12;

/// The terminal a daemon `info` runs, named and grouped from its session row
/// when there is one; a shell or editor tab has none.
pub fn terminal_from(
    info: &crate::domain::entities::SessionInfo,
    row: Option<&crate::domain::entities::Session>,
) -> Terminal {
    use crate::application::session_list::SHELL_TERMINAL_ID_PREFIX;
    let folder = || {
        std::path::Path::new(&info.cwd)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let shell = info.session_id.starts_with(SHELL_TERMINAL_ID_PREFIX);
    let Some(s) = row.filter(|_| !shell) else {
        return Terminal {
            id: info.session_id.clone(),
            pid: info.pid,
            name: info
                .name
                .clone()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| "Terminal".into()),
            group: folder(),
            detail: String::new(),
            agent: !shell,
            status: if info.is_alive { "running" } else { "exited" }.into(),
        };
    };
    let detail = if let Some(item) = &s.workflow_item {
        format!("workflow item {item}")
    } else if let Some(k) = &s.keeper {
        format!("keeper {k}")
    } else if let Some(t) = &s.team {
        format!("team {t}")
    } else if let Some(by) = s
        .started_by
        .as_deref()
        .and_then(|b| b.strip_prefix("keeper:"))
    {
        format!("started by keeper {by}")
    } else {
        String::new()
    };
    Terminal {
        id: info.session_id.clone(),
        pid: info.pid,
        name: s.display_name().to_string(),
        group: if s.project.trim().is_empty() {
            folder()
        } else {
            s.project.clone()
        },
        detail,
        agent: true,
        status: serde_json::to_value(s.status)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default(),
    }
}

/// Each process's children, by pid.
fn children(procs: &[Proc]) -> HashMap<u32, Vec<u32>> {
    let mut out: HashMap<u32, Vec<u32>> = HashMap::new();
    for p in procs {
        if p.pid != p.ppid {
            out.entry(p.ppid).or_default().push(p.pid);
        }
    }
    out
}

/// `root` and every process below it, skipping the subtrees in `stop`.
fn subtree(root: u32, kids: &HashMap<u32, Vec<u32>>, stop: &HashSet<u32>) -> Vec<u32> {
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        if let Some(ks) = kids.get(&out[i]) {
            out.extend(ks.iter().filter(|k| !stop.contains(k)));
        }
        i += 1;
    }
    out
}

/// The snapshot: every terminal with the processes below its child, grouped
/// by project (heaviest first), and clash's own process with the rest of its
/// children. `own` is clash's pid.
pub fn snapshot(procs: &[Proc], terminals: &[Terminal], own: u32, total: u64) -> Snapshot {
    let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    let kids = children(procs);
    let roots: HashSet<u32> = terminals.iter().map(|t| t.pid).collect();
    let mut groups: BTreeMap<String, Vec<Row>> = BTreeMap::new();
    let (mut agents, mut shells) = (0u64, 0u64);
    for t in terminals {
        let alive = by_pid.contains_key(&t.pid);
        let mut list: Vec<ProcRow> = if alive {
            let mut others = roots.clone();
            others.remove(&t.pid);
            subtree(t.pid, &kids, &others)
                .into_iter()
                .filter_map(|pid| by_pid.get(&pid))
                .map(|p| ProcRow {
                    pid: p.pid,
                    name: proc_name(&p.command),
                    bytes: p.rss_kb * 1024,
                    cpu: p.cpu,
                    root: p.pid == t.pid,
                })
                .collect()
        } else {
            Vec::new()
        };
        let bytes = list.iter().map(|p| p.bytes).sum();
        let cpu = list.iter().map(|p| p.cpu).sum();
        list.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.pid.cmp(&b.pid)));
        let more = list.len().saturating_sub(PROCS_SHOWN);
        list.truncate(PROCS_SHOWN);
        if t.agent {
            agents += bytes;
        } else {
            shells += bytes;
        }
        let label = if t.group.trim().is_empty() {
            "Other".to_string()
        } else {
            t.group.clone()
        };
        groups.entry(label).or_default().push(Row {
            id: t.id.clone(),
            name: t.name.clone(),
            detail: t.detail.clone(),
            agent: t.agent,
            status: t.status.clone(),
            bytes,
            cpu,
            procs: list,
            more,
            dead: !alive,
        });
    }
    let mut groups: Vec<Group> = groups
        .into_iter()
        .map(|(label, mut rows)| {
            rows.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.name.cmp(&b.name)));
            Group {
                bytes: rows.iter().map(|r| r.bytes).sum(),
                cpu: rows.iter().map(|r| r.cpu).sum(),
                label,
                rows,
            }
        })
        .collect();
    groups.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.label.cmp(&b.label)));
    let mine: Vec<&Proc> = if by_pid.contains_key(&own) {
        subtree(own, &kids, &roots)
            .into_iter()
            .filter_map(|pid| by_pid.get(&pid).copied())
            .collect()
    } else {
        Vec::new()
    };
    Snapshot {
        total_bytes: total,
        clash_bytes: mine.iter().map(|p| p.rss_kb * 1024).sum(),
        clash_cpu: mine.iter().map(|p| p.cpu).sum(),
        agents_bytes: agents,
        terminals_bytes: shells,
        groups,
        machine_cpu: procs.iter().map(|p| p.cpu).sum(),
        cpus: 0,
    }
}

/// `clash resources`: the totals, then each project, terminal and process.
pub fn render_text(s: &Snapshot) -> String {
    use crate::application::disk_space::human_bytes;
    let mut out = format!(
        "clash {} · agents {} · other terminals {}",
        human_bytes(s.clash_bytes),
        human_bytes(s.agents_bytes),
        human_bytes(s.terminals_bytes)
    );
    if s.total_bytes > 0 {
        out.push_str(&format!(
            " · this machine has {}",
            human_bytes(s.total_bytes)
        ));
    }
    out.push('\n');
    let line = |indent: usize, name: &str, cpu: f32, bytes: u64| {
        format!(
            "{:indent$}{name:<48} {cpu:>5.0}% {:>9}\n",
            "",
            human_bytes(bytes)
        )
    };
    for g in &s.groups {
        out.push('\n');
        out.push_str(&line(0, &g.label, g.cpu, g.bytes));
        for r in &g.rows {
            let name = if r.dead {
                format!("{} (exited)", r.name)
            } else {
                r.name.clone()
            };
            out.push_str(&line(2, &name, r.cpu, r.bytes));
            for p in &r.procs {
                out.push_str(&line(
                    4,
                    &format!("{} · pid {}", p.name, p.pid),
                    p.cpu,
                    p.bytes,
                ));
            }
            if r.more > 0 {
                out.push_str(&format!("    … and {} more\n", r.more));
            }
        }
    }
    out
}

/// Whether clash may stop `pid`: a process running in one of its terminals,
/// below the terminal's own child — that one is the session, and stopping it
/// is the stash, not this. Checked against a fresh snapshot, so a pid reused
/// since the panel listed it is refused.
pub fn may_stop(pid: u32, procs: &[Proc], terminals: &[Terminal]) -> Result<(), String> {
    if terminals.iter().any(|t| t.pid == pid) {
        return Err("that process is the session itself: stash or close it instead".into());
    }
    let kids = children(procs);
    let roots: HashSet<u32> = terminals.iter().map(|t| t.pid).collect();
    let inside = terminals
        .iter()
        .filter(|t| procs.iter().any(|p| p.pid == t.pid))
        .any(|t| {
            let mut others = roots.clone();
            others.remove(&t.pid);
            subtree(t.pid, &kids, &others).contains(&pid)
        });
    if inside {
        Ok(())
    } else {
        Err(format!(
            "process {pid} does not run in a clash terminal any more"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ppid: u32, kb: u64, cpu: f32, cmd: &str) -> Proc {
        Proc {
            pid,
            ppid,
            rss_kb: kb,
            cpu,
            command: cmd.into(),
        }
    }

    fn term(id: &str, pid: u32, group: &str, agent: bool) -> Terminal {
        Terminal {
            id: id.into(),
            pid,
            name: id.into(),
            group: group.into(),
            agent,
            ..Default::default()
        }
    }

    #[test]
    fn a_terminal_takes_its_rows_name_and_a_shell_its_folder() {
        use crate::domain::entities::{Session, SessionInfo, SessionStatus};
        let info = |id: &str| SessionInfo {
            session_id: id.into(),
            pid: 7,
            is_alive: true,
            attached_clients: 0,
            created_at: 0,
            status: String::new(),
            cwd: "/w/alumni_connect".into(),
            name: None,
            ..Default::default()
        };
        let row = Session {
            id: "a".into(),
            name: Some("Spec 26 · review".into()),
            project: "alumni_connect".into(),
            status: SessionStatus::Thinking,
            workflow_item: Some("alumni_connect/spec-26".into()),
            ..Default::default()
        };
        let t = terminal_from(&info("a"), Some(&row));
        assert_eq!(
            (
                t.name.as_str(),
                t.group.as_str(),
                t.detail.as_str(),
                t.agent
            ),
            (
                "Spec 26 · review",
                "alumni_connect",
                "workflow item alumni_connect/spec-26",
                true
            )
        );
        assert_eq!(t.status, "Thinking");
        let sh = terminal_from(&info("shellterm-1"), Some(&row));
        assert_eq!(
            (sh.name.as_str(), sh.group.as_str(), sh.agent),
            ("Terminal", "alumni_connect", false)
        );
    }

    #[test]
    fn ps_lines_parse_with_spaces_in_the_command() {
        let out = "  1     0   1024   0.0 /sbin/launchd\n 42     1  20480  12,5 /Applications/Visual Studio Code.app/x\nbad line\n";
        let procs = parse_ps(out);
        assert_eq!(procs.len(), 2);
        assert_eq!(procs[1].cpu, 12.5);
        assert_eq!(procs[1].command, "/Applications/Visual Studio Code.app/x");
        assert_eq!(proc_name(&procs[1].command), "x");
        assert_eq!(proc_name("claude"), "claude");
    }

    #[test]
    fn memory_totals_read_on_both_systems() {
        assert_eq!(parse_mem_total("38654705664\n"), Some(38_654_705_664));
        assert_eq!(
            parse_mem_total("MemTotal:       16384 kB\nMemFree: 1 kB\n"),
            Some(16_384 * 1024)
        );
        assert_eq!(parse_mem_total("nonsense"), None);
    }

    #[test]
    fn each_terminal_holds_its_subtree_and_clash_the_rest() {
        let procs = vec![
            p(
                100,
                1,
                200_000,
                3.0,
                "/Applications/Clash.app/Contents/MacOS/clash-gui",
            ),
            p(101, 100, 1000, 0.0, "gh"),
            p(200, 100, 400_000, 5.0, "claude"),
            p(201, 200, 100_000, 1.0, "node"),
            p(202, 201, 50_000, 1.0, "rspec"),
            p(300, 100, 10_000, 0.0, "/bin/zsh"),
            p(301, 300, 6_000_000, 6.0, "ruby"),
            p(999, 1, 9_000_000, 50.0, "Safari"),
        ];
        let terms = vec![
            term("a", 200, "alumni_connect", true),
            term("shell-1", 300, "alumni_connect", false),
            term("gone", 400, "", true),
        ];
        let s = snapshot(&procs, &terms, 100, 36 << 30);
        assert_eq!(
            s.clash_bytes,
            201_000 * 1024,
            "clash and gh, not its terminals"
        );
        assert_eq!(s.agents_bytes, 550_000 * 1024);
        assert_eq!(s.terminals_bytes, 6_010_000 * 1024);
        assert_eq!(s.groups[0].label, "alumni_connect");
        let rows = &s.groups[0].rows;
        assert_eq!(rows[0].id, "shell-1", "heaviest first");
        assert_eq!(rows[1].procs.len(), 3);
        assert_eq!(rows[1].procs[0].name, "claude");
        assert!(rows[1].procs[0].root);
        assert_eq!(rows[1].cpu, 7.0);
        let other = &s.groups[1];
        assert_eq!(other.label, "Other");
        assert!(other.rows[0].dead);
        let all: f32 = procs.iter().map(|p| p.cpu).sum();
        assert_eq!(s.machine_cpu, all, "the whole machine, Safari included");
    }

    #[test]
    fn the_text_lists_totals_then_the_tree() {
        let procs = vec![p(1, 0, 1024, 0.0, "clash"), p(2, 1, 2048, 4.0, "claude")];
        let s = snapshot(&procs, &[term("a", 2, "proj", true)], 1, 4 << 30);
        let text = render_text(&s);
        assert!(text.starts_with(
            "clash 1 MB · agents 2 MB · other terminals 0 KB · this machine has 4.0 GB\n"
        ));
        assert!(text.contains("\nproj "));
        assert!(text.contains("    claude · pid 2 "));
    }

    #[test]
    fn a_long_subtree_is_cut_and_counted() {
        let mut procs = vec![p(10, 1, 1, 0.0, "claude")];
        for i in 0..(PROCS_SHOWN as u32 + 3) {
            procs.push(p(100 + i, 10, u64::from(i), 0.0, "node"));
        }
        let s = snapshot(&procs, &[term("a", 10, "x", true)], 1, 0);
        let row = &s.groups[0].rows[0];
        assert_eq!(row.procs.len(), PROCS_SHOWN);
        assert_eq!(row.more, 4);
    }

    #[test]
    fn only_a_process_inside_a_terminal_may_be_stopped() {
        let procs = vec![
            p(100, 1, 1, 0.0, "clash"),
            p(200, 100, 1, 0.0, "claude"),
            p(201, 200, 1, 0.0, "node"),
            p(999, 1, 1, 0.0, "Safari"),
        ];
        let terms = vec![term("a", 200, "x", true)];
        assert!(may_stop(201, &procs, &terms).is_ok());
        assert!(may_stop(200, &procs, &terms)
            .unwrap_err()
            .contains("session itself"));
        assert!(may_stop(999, &procs, &terms).is_err());
        assert!(may_stop(100, &procs, &terms).is_err(), "never clash itself");
    }
}
