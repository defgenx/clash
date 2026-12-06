//! What a keeper's run achieved: the things it acted on (a PR, an issue, a
//! session it started…) and how each went. Two sources, merged: the report
//! the keeper writes (`outbox/report/<call id>.json`) and what its tool
//! calls show. Pure; the IO is `infrastructure::activity`. Contract:
//! `docs/keepers.md` → *What a run did*.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::application::activity::{plain_line, run_line, run_status};
use crate::domain::activity::{Link, Outcome, Run, RunResult};
use crate::domain::keeper::{Call, StartedSession};

/// Results kept per run, and outcomes per keeper (the newest).
pub const MAX_RESULTS: usize = 40;
pub const MAX_OUTCOMES: usize = 30;
/// How many handled results a keeper remembers.
pub const MAX_SETTLED: usize = 200;
/// A report larger than this is not read.
pub const MAX_REPORT_BYTES: u64 = 64 * 1024;
const MAX_LINKS: usize = 4;
/// How much of a `gh` command's output is kept to read titles from.
pub const MAX_OUTPUT: usize = 12_000;
const DAY_MS: i64 = 86_400_000;

const KINDS: [&str; 7] = [
    "pr", "issue", "branch", "file", "message", "session", "note",
];

/// What one tool call shows, as `application::activity` hands it over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seen {
    /// A shell command, whether it failed, and its output (kept for `gh`
    /// commands only; an error's first lines otherwise).
    Command {
        text: String,
        failed: bool,
        output: String,
    },
    /// A write to `outbox/start/<file>.json`.
    Start { file: String, json: String },
}

// ── The report a keeper writes ───────────────────────────────────

/// `outbox/report/<call id>.json`, read leniently.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// When the file last changed, epoch millis.
    pub at: i64,
    pub summary: String,
    pub results: Vec<RunResult>,
}

/// One line of plain text: control characters dropped, whitespace folded.
fn clean(s: &str, max: usize) -> String {
    let folded = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    crate::application::text::truncate(&folded, max, "…")
}

fn web_url(s: &str) -> String {
    let s = s.trim();
    let ok = (s.starts_with("https://") || s.starts_with("http://"))
        && s.len() <= 500
        && !s.chars().any(|c| c.is_control() || c.is_whitespace());
    if ok {
        s.to_string()
    } else {
        String::new()
    }
}

fn outcome_word(s: &str) -> &'static str {
    match s.trim().to_ascii_lowercase().as_str() {
        "attention" | "needs-you" | "needs you" | "warning" | "blocked" => "attention",
        "failed" | "error" | "fail" => "failed",
        _ => "ok",
    }
}

/// A report's text as results. Anything it cannot read is left out; a text
/// that is not JSON is no report.
pub fn parse_report(text: &str, at: i64) -> Option<Report> {
    let v: Value = serde_json::from_str(text).ok()?;
    let (summary, list) = match &v {
        Value::Array(a) => (String::new(), a.as_slice()),
        Value::Object(o) => (
            o.get("summary")
                .and_then(Value::as_str)
                .map(|s| clean(s, 300))
                .unwrap_or_default(),
            o.get("results")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice),
        ),
        _ => return None,
    };
    let mut results: Vec<RunResult> = Vec::new();
    for it in list.iter().filter(|x| x.is_object()) {
        let s = |k: &str, max: usize| {
            it.get(k)
                .and_then(Value::as_str)
                .map(|x| clean(x, max))
                .unwrap_or_default()
        };
        let url = web_url(it.get("url").and_then(Value::as_str).unwrap_or(""));
        let kind = s("kind", 20).to_ascii_lowercase();
        let mut r = RunResult {
            kind: if KINDS.contains(&kind.as_str()) {
                kind
            } else {
                "note".into()
            },
            reference: s("ref", 120),
            title: s("title", 200),
            did: s("did", 40),
            outcome: outcome_word(it.get("outcome").and_then(Value::as_str).unwrap_or(""))
                .to_string(),
            summary: s("summary", 400),
            session: s("session", 80),
            links: it
                .get("links")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|l| {
                    let url = web_url(l.get("url").and_then(Value::as_str)?);
                    (!url.is_empty()).then(|| Link {
                        label: clean(l.get("label").and_then(Value::as_str).unwrap_or(""), 40),
                        url,
                    })
                })
                .take(MAX_LINKS)
                .collect(),
            url,
            ..Default::default()
        };
        if let Some(t) = forge_target(&r.url) {
            if r.reference.is_empty() {
                r.reference = t.reference();
            }
        } else if let Some(t) = forge_target(&r.reference) {
            // A URL given as the reference.
            r.url = t.url.clone();
            r.reference = t.reference();
        }
        if r.reference.is_empty() && r.title.is_empty() && r.summary.is_empty() {
            continue;
        }
        if !results
            .iter()
            .any(|x| x.kind == r.kind && x.reference == r.reference && x.title == r.title)
        {
            results.push(r);
        }
        if results.len() == MAX_RESULTS {
            break;
        }
    }
    Some(Report {
        at,
        summary,
        results,
    })
}

// ── What the tool calls show ─────────────────────────────────────

/// A PR or an issue a command or a URL names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Target {
    kind: &'static str,
    /// `owner/repo`; empty when the command ran in a checkout.
    repo: String,
    number: String,
    url: String,
}

impl Target {
    fn reference(&self) -> String {
        format!("{}#{}", self.repo, self.number)
    }
}

/// A PR or issue link with its scheme (`forge_url::parse_link`).
fn forge_target(s: &str) -> Option<Target> {
    use crate::application::forge_url::{parse_link, LinkKind};
    let scheme = ["https://", "http://"]
        .into_iter()
        .find(|p| s.starts_with(p))?;
    let l = parse_link(s)?;
    let (kind, word) = match l.kind {
        LinkKind::Pull => ("pr", "pull"),
        LinkKind::Issue => ("issue", "issues"),
    };
    Some(Target {
        kind,
        repo: l.slug(),
        url: format!(
            "{scheme}{}/{}/{}/{word}/{}",
            l.host, l.owner, l.repo, l.number
        ),
        number: l.number.to_string(),
    })
}

/// The first PR or issue a text names: a URL, else `owner/repo#12`.
fn target_in(text: &str) -> Option<Target> {
    let words = || text.split(|c: char| c.is_whitespace() || "()[]<>,;'\"`".contains(c));
    if let Some(t) = words().find_map(forge_target) {
        return Some(t);
    }
    words().find_map(|w| {
        let w = w.trim_end_matches(['.', ':', '!', '?']);
        let (repo, n) = w.split_once('#')?;
        let (owner, name) = repo.split_once('/')?;
        let ok = |x: &str| {
            !x.is_empty()
                && x.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        (ok(owner) && ok(name) && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).then(
            || Target {
                kind: "pr",
                repo: repo.to_string(),
                number: n.to_string(),
                url: String::new(),
            },
        )
    })
}

/// A command line as simple commands, each as its words: split on `&&`,
/// `||`, `;`, `|` and newlines outside quotes.
fn commands(line: &str) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = vec![Vec::new()];
    let mut word = String::new();
    let mut has_word = false;
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    let end_word = |word: &mut String, has: &mut bool, out: &mut Vec<Vec<String>>| {
        if *has {
            out.last_mut().unwrap().push(std::mem::take(word));
            *has = false;
        }
    };
    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some('"') if c == '\\' => {
                if let Some(n) = chars.next() {
                    word.push(n);
                }
            }
            Some(_) => word.push(c),
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    has_word = true;
                }
                '\\' => {
                    if let Some(n) = chars.next() {
                        if n != '\n' {
                            word.push(n);
                            has_word = true;
                        }
                    }
                }
                ';' | '\n' | '|' | '&' => {
                    end_word(&mut word, &mut has_word, &mut out);
                    if !out.last().unwrap().is_empty() {
                        out.push(Vec::new());
                    }
                }
                c if c.is_whitespace() => end_word(&mut word, &mut has_word, &mut out),
                c => {
                    word.push(c);
                    has_word = true;
                }
            },
        }
    }
    end_word(&mut word, &mut has_word, &mut out);
    out.retain(|c| !c.is_empty());
    out
}

/// One `gh` command's meaning for a PR or an issue.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Act {
    target: Option<Target>,
    did: &'static str,
    /// What was tried, for a failure's line (`approve`, `comment`).
    verb: String,
    /// `pr create`: the target is in the output.
    creates: bool,
    /// The command's first words, to name one that has no target.
    label: String,
}

/// How much an action says, so the strongest one names the result.
fn rank(did: &str) -> u8 {
    match did {
        "looked at" => 1,
        "started a session for" | "started a review of" => 2,
        "edited" => 3,
        "commented on" => 4,
        "opened" | "marked ready" => 5,
        "reviewed" => 6,
        "requested changes on" | "approved" => 7,
        "closed" => 8,
        "merged" => 9,
        _ => 0,
    }
}

const REPO_FLAGS: [&str; 2] = ["-R", "--repo"];

/// The first argument that is a number or a PR/issue URL, skipping flags
/// and the values of those in `valued`; and the `--repo` given.
fn positional(args: &[String], valued: &[&str]) -> (Option<String>, String) {
    let mut repo = String::new();
    let mut target = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if let Some(v) = a
            .strip_prefix("--repo=")
            .or_else(|| a.strip_prefix("-R=").filter(|_| true))
        {
            repo = v.to_string();
        } else if REPO_FLAGS.contains(&a) {
            repo = args.get(i + 1).cloned().unwrap_or_default();
            i += 1;
        } else if a.starts_with('-') {
            if valued.contains(&a) {
                i += 1;
            }
        } else if target.is_none() {
            target = Some(a.to_string());
        }
        i += 1;
    }
    (target, repo)
}

fn gh_act(words: &[String]) -> Option<Act> {
    let at = words.iter().position(|w| w == "gh" || w.ends_with("/gh"))?;
    let args = &words[at + 1..];
    let group = args.first()?.as_str();
    let label = |n: usize| {
        let mut l = vec!["gh".to_string()];
        l.extend(args.iter().take(n).cloned());
        l.join(" ")
    };
    match group {
        "pr" | "issue" => {
            let verb = args.get(1)?.as_str();
            let kind = if group == "pr" { "pr" } else { "issue" };
            let rest = &args[2..];
            let has = |flags: &[&str]| rest.iter().any(|a| flags.contains(&a.as_str()));
            let did = match verb {
                "review" if has(&["--approve", "-a"]) => "approved",
                "review" if has(&["--request-changes", "-r"]) => "requested changes on",
                "review" => "reviewed",
                "comment" => "commented on",
                "merge" => "merged",
                "ready" => "marked ready",
                "close" => "closed",
                "create" => "opened",
                "edit" | "reopen" => "edited",
                "view" | "diff" | "checks" | "checkout" | "status" => "looked at",
                _ => return None,
            };
            let valued: &[&str] = if verb == "review" {
                &["-b", "--body", "-F", "--body-file"]
            } else {
                &[
                    "-b",
                    "--body",
                    "-F",
                    "--body-file",
                    "-t",
                    "--title",
                    "-B",
                    "--base",
                    "-H",
                    "--head",
                    "--json",
                    "-q",
                    "--jq",
                    "--template",
                    "-m",
                    "--milestone",
                    "-l",
                    "--label",
                    "-a",
                    "--assignee",
                    "-r",
                    "--reviewer",
                    "-s",
                    "--subject",
                    "-c",
                    "--comments",
                ]
            };
            let (pos, repo) = positional(rest, valued);
            let target = pos.and_then(|p| {
                if let Some(mut t) = forge_target(&p) {
                    t.kind = kind;
                    return Some(t);
                }
                p.chars().all(|c| c.is_ascii_digit()).then(|| Target {
                    kind,
                    repo: repo.clone(),
                    number: p,
                    url: String::new(),
                })
            });
            let tried = match (verb, did) {
                ("review", "approved") => "approve",
                ("review", "requested changes on") => "request changes",
                _ => verb,
            };
            Some(Act {
                target,
                did,
                verb: tried.to_string(),
                creates: verb == "create",
                label: label(2),
            })
        }
        "api" => {
            let rest = &args[1..];
            let valued = [
                "-X",
                "--method",
                "-f",
                "-F",
                "--field",
                "--raw-field",
                "-H",
                "--header",
                "-q",
                "--jq",
                "--input",
                "-t",
                "--template",
                "--cache",
                "--hostname",
                "-p",
                "--preview",
            ];
            let mut method = String::new();
            let mut path = None;
            let mut i = 0;
            while i < rest.len() {
                let a = rest[i].as_str();
                if a == "-X" || a == "--method" {
                    method = rest.get(i + 1).cloned().unwrap_or_default();
                }
                if let Some(m) = a.strip_prefix("--method=") {
                    method = m.to_string();
                }
                if ["-f", "-F", "--field", "--raw-field", "--input"].contains(&a)
                    && method.is_empty()
                {
                    method = "POST".into();
                }
                if a.starts_with('-') {
                    if valued.contains(&a) {
                        i += 1;
                    }
                } else if path.is_none() {
                    path = Some(a.to_string());
                }
                i += 1;
            }
            let path = path?;
            let mut p = path.trim_start_matches('/').split('/');
            if p.next()? != "repos" {
                return None;
            }
            let (owner, repo) = (p.next()?, p.next()?);
            let kind = match p.next()? {
                "pulls" => "pr",
                "issues" => "issue",
                _ => return None,
            };
            let number = p.next()?.to_string();
            if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let tail: Vec<&str> = p.collect();
            let method = method.to_ascii_uppercase();
            let (did, verb) = match (method.as_str(), tail.last().copied()) {
                ("POST", Some("reviews")) => ("reviewed", "review"),
                ("POST", Some("comments" | "replies")) => ("commented on", "comment"),
                ("PUT", Some("merge")) => ("merged", "merge"),
                ("" | "GET", _) => ("looked at", "read"),
                _ => ("edited", "edit"),
            };
            Some(Act {
                target: Some(Target {
                    kind,
                    repo: format!("{owner}/{repo}"),
                    number,
                    url: String::new(),
                }),
                did,
                verb: verb.to_string(),
                creates: false,
                label: label(1),
            })
        }
        _ => Some(Act {
            target: None,
            did: "",
            verb: String::new(),
            creates: false,
            label: label(2),
        }),
    }
}

/// An error's first line that says something.
fn error_line(output: &str) -> String {
    let line = output
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    clean(line, 200)
}

/// Titles and URLs a `gh` output names: JSON with `number` and `title`
/// (`--json`, one object or a list), or `gh pr view`'s `title:` line.
fn read_output(output: &str, about: Option<&Target>, known: &mut Vec<(Target, String)>) {
    let text = output.trim();
    let mut note = |repo: String, number: String, url: String, title: String| {
        if number.is_empty() || (title.is_empty() && url.is_empty()) {
            return;
        }
        let repo = match forge_target(&url) {
            Some(t) if repo.is_empty() => t.repo,
            _ => repo,
        };
        known.push((
            Target {
                kind: "pr",
                repo,
                number,
                url,
            },
            title,
        ));
    };
    if text.starts_with('{') || text.starts_with('[') {
        let Ok(v) = serde_json::from_str::<Value>(text) else {
            return;
        };
        let items: Vec<&Value> = match &v {
            Value::Array(a) => a.iter().collect(),
            other => vec![other],
        };
        for it in items {
            let title = it
                .get("title")
                .and_then(Value::as_str)
                .map(|t| clean(t, 200))
                .unwrap_or_default();
            let url = web_url(it.get("url").and_then(Value::as_str).unwrap_or(""));
            let from_url = forge_target(&url);
            let number = it
                .get("number")
                .and_then(Value::as_i64)
                .map(|n| n.to_string())
                .or_else(|| from_url.as_ref().map(|t| t.number.clone()))
                .or_else(|| about.map(|t| t.number.clone()))
                .unwrap_or_default();
            let repo = it
                .pointer("/repository/nameWithOwner")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| from_url.as_ref().map(|t| t.repo.clone()))
                .or_else(|| about.map(|t| t.repo.clone()))
                .unwrap_or_default();
            note(repo, number, url, title);
        }
        return;
    }
    let Some(t) = about else { return };
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name))
            .map(str::trim)
            .unwrap_or("")
            .to_string()
    };
    let url = web_url(&field("url:"));
    note(
        t.repo.clone(),
        t.number.clone(),
        url,
        clean(&field("title:"), 200),
    );
}

/// The results a run's tool calls show, in the order it first touched each.
pub fn extract(seen: &[Seen]) -> Vec<RunResult> {
    // Per target: (target, did, failure not made good, start file, session).
    struct Row {
        target: Target,
        did: &'static str,
        failure: Option<(u8, String)>,
        start: String,
        session: String,
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut loose: Vec<RunResult> = Vec::new();
    let mut known: Vec<(Target, String)> = Vec::new();
    let same = |a: &Target, b: &Target| {
        a.number == b.number && (a.repo == b.repo || a.repo.is_empty() || b.repo.is_empty())
    };
    let row_of = |rows: &mut Vec<Row>, t: &Target| -> usize {
        if let Some(i) = rows.iter().position(|r| same(&r.target, t)) {
            let r = &mut rows[i].target;
            if r.repo.is_empty() {
                r.repo = t.repo.clone();
            }
            if r.url.is_empty() {
                r.url = t.url.clone();
            }
            return i;
        }
        rows.push(Row {
            target: t.clone(),
            did: "",
            failure: None,
            start: String::new(),
            session: String::new(),
        });
        rows.len() - 1
    };
    for s in seen {
        match s {
            Seen::Command {
                text,
                failed,
                output,
            } => {
                let acts: Vec<Act> = commands(text).iter().filter_map(|c| gh_act(c)).collect();
                // One output for the whole line: it is read for the line's
                // only target, or for none.
                let targets: Vec<&Target> = acts.iter().filter_map(|a| a.target.as_ref()).collect();
                let only = (targets.len() == 1).then(|| targets[0].clone());
                for a in &acts {
                    let target = match (&a.target, a.creates, *failed) {
                        (Some(t), _, _) => Some(t.clone()),
                        (None, true, false) => output
                            .split_whitespace()
                            .rev()
                            .find_map(forge_target)
                            .filter(|t| t.kind == "pr"),
                        _ => None,
                    };
                    let Some(t) = target else {
                        if *failed && acts.len() == 1 {
                            let r = RunResult {
                                kind: "note".into(),
                                reference: a.label.clone(),
                                did: "could not run".into(),
                                outcome: "failed".into(),
                                summary: error_line(output),
                                ..Default::default()
                            };
                            if !loose.contains(&r) {
                                loose.push(r);
                            }
                        }
                        continue;
                    };
                    let i = row_of(&mut rows, &t);
                    let row = &mut rows[i];
                    let r = rank(a.did);
                    if *failed {
                        // A chained line fails as a whole: blame its last act.
                        if std::ptr::eq(a, acts.last().unwrap()) && r > 1 {
                            row.failure =
                                Some((r, format!("{} failed: {}", a.verb, error_line(output))));
                        }
                        continue;
                    }
                    if r >= rank(row.did) {
                        row.did = a.did;
                    }
                    if row.failure.as_ref().is_some_and(|(fr, _)| r >= *fr) {
                        row.failure = None;
                    }
                }
                if !failed {
                    read_output(output, only.as_ref(), &mut known);
                }
            }
            Seen::Start { file, json } => {
                let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
                let f = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").trim();
                let name = clean(f("name"), 80);
                let review = format!("{} {}", f("skill"), f("prompt"))
                    .to_ascii_lowercase()
                    .contains("review");
                match target_in(f("prompt")).or_else(|| target_in(&name)) {
                    Some(t) => {
                        let i = row_of(&mut rows, &t);
                        let row = &mut rows[i];
                        let did = if review {
                            "started a review of"
                        } else {
                            "started a session for"
                        };
                        if rank(did) >= rank(row.did) {
                            row.did = did;
                        }
                        row.start = file.clone();
                        row.session = name;
                    }
                    None => loose.push(RunResult {
                        kind: "session".into(),
                        reference: if name.is_empty() {
                            file.clone()
                        } else {
                            name.clone()
                        },
                        did: if f("team").is_empty() {
                            "started".into()
                        } else {
                            "started the team".into()
                        },
                        outcome: "ok".into(),
                        session: name,
                        start: file.clone(),
                        ..Default::default()
                    }),
                }
            }
        }
    }
    let mut out: Vec<RunResult> = rows
        .into_iter()
        .filter(|r| !r.did.is_empty() || r.failure.is_some())
        .map(|mut r| {
            let mut title = String::new();
            for (t, name) in &known {
                if !same(t, &r.target) {
                    continue;
                }
                if r.target.repo.is_empty() {
                    r.target.repo = t.repo.clone();
                }
                if r.target.url.is_empty() {
                    r.target.url = t.url.clone();
                }
                if title.is_empty() {
                    title = name.clone();
                }
            }
            let t = &r.target;
            let url = if !t.url.is_empty() || t.repo.is_empty() {
                t.url.clone()
            } else {
                let word = if t.kind == "pr" { "pull" } else { "issues" };
                format!("https://github.com/{}/{word}/{}", t.repo, t.number)
            };
            let (outcome, summary) = match r.failure {
                Some((_, why)) => ("failed", why),
                None => ("ok", String::new()),
            };
            RunResult {
                kind: t.kind.to_string(),
                reference: t.reference(),
                url,
                title,
                did: if r.did.is_empty() {
                    "tried".to_string()
                } else {
                    r.did.to_string()
                },
                outcome: outcome.to_string(),
                summary,
                session: r.session,
                start: r.start,
                ..Default::default()
            }
        })
        .collect();
    out.extend(loose);
    out.truncate(MAX_RESULTS);
    out
}

// ── Outcomes ─────────────────────────────────────────────────────

/// How a session stands right now, from the session list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Live {
    Working,
    /// Held on a question or an approval.
    Blocked,
    /// At its prompt.
    Idle,
    Errored,
}

/// Everything [`outcomes`] reads; a session absent from `live` is gone.
pub struct Inputs<'a> {
    pub keeper_name: &'a str,
    /// Oldest first, each with what its tool calls show.
    pub runs: &'a [Run],
    pub calls: &'a [Call],
    /// Whether the keeper's own session runs.
    pub running: bool,
    /// Call id → its report.
    pub reports: &'a BTreeMap<String, Report>,
    /// clash's record of the sessions it started for this keeper.
    pub started: &'a [StartedSession],
    /// Start file → why clash refused it.
    pub refused: &'a BTreeMap<String, String>,
    /// Started session id → its latest run.
    pub followed: &'a BTreeMap<String, Run>,
    pub live: &'a BTreeMap<String, Live>,
    /// Whether the keeper's agent keeps a transcript clash can read.
    pub followable: bool,
    /// Results the user marked handled ([`settle_key`]).
    pub settled: &'a [String],
    pub now: i64,
}

fn severity(outcome: &str) -> u8 {
    match outcome {
        "failed" => 3,
        "attention" => 2,
        "working" => 1,
        _ => 0,
    }
}

fn worsen(r: &mut RunResult, outcome: &str) {
    if severity(outcome) > severity(&r.outcome) {
        r.outcome = outcome.to_string();
    }
}

/// Fill in how the session a result names stands. `after` is the run's
/// start (0 when unknown): the session was started no earlier.
fn follow(r: &mut RunResult, inp: &Inputs, after: i64, run_working: bool) {
    if r.session.is_empty() && r.start.is_empty() {
        return;
    }
    if r.session.is_empty() {
        r.session = format!("{} · {}", inp.keeper_name, r.start);
    }
    let named = || inp.started.iter().filter(|s| s.name == r.session);
    let found = named()
        .filter(|s| after > 0 && s.at >= after)
        .min_by_key(|s| s.at)
        .or_else(|| named().max_by_key(|s| s.at));
    let Some(st) = found else {
        if let Some(why) = inp.refused.get(&r.start).filter(|_| !r.start.is_empty()) {
            worsen(r, "failed");
            r.session_line = format!("clash did not start it: {}", clean(why, 200));
        } else if !r.start.is_empty() && (run_working || inp.now - after < 60_000) {
            worsen(r, "working");
            r.session_line = "waiting for clash to start it".into();
        }
        return;
    };
    r.session_id = st.sid.clone();
    let live = inp.live.get(&st.sid).copied();
    let run = inp.followed.get(&st.sid);
    match (live, run) {
        (Some(Live::Blocked), _) => {
            worsen(r, "attention");
            r.session_line = "waiting for your answer".into();
        }
        (Some(Live::Errored), _) => {
            worsen(r, "failed");
            r.session_line = "its session errored".into();
        }
        (_, Some(run)) => {
            let status = run_status(run, live.is_some());
            let line = run_line(run, live.is_some());
            match status {
                "working" => worsen(r, "working"),
                "failed" => worsen(r, "failed"),
                "stopped" => worsen(r, "attention"),
                _ => {}
            }
            r.session_line = clean(&format!("{status} · {line}"), 300);
            // What the session itself did to the same thing says more.
            if let Some(own) = run
                .found
                .iter()
                .find(|x| x.kind == r.kind && x.reference == r.reference)
            {
                if own.outcome == "failed" {
                    worsen(r, "failed");
                    r.session_line = own.summary.clone();
                } else if status == "finished" && rank(&own.did) > rank(&r.did) {
                    r.did = own.did.clone();
                }
                if r.title.is_empty() {
                    r.title = own.title.clone();
                }
                if r.url.is_empty() {
                    r.url = own.url.clone();
                }
            }
        }
        // Without a transcript no run ever shows up: at its prompt is done.
        (Some(Live::Idle), None) if !inp.followable => {
            r.session_line = "at its prompt".into();
        }
        (Some(_), None) => {
            worsen(r, "working");
            r.session_line = "starting".into();
        }
        (None, None) if inp.followable && inp.now - st.at < DAY_MS => {
            worsen(r, "attention");
            r.session_line = "it ended before doing anything".into();
        }
        (None, None) => {}
    }
}

fn plural(kind: &str) -> &'static str {
    match kind {
        "pr" => "PRs",
        "issue" => "issues",
        "branch" => "branches",
        "file" => "files",
        "message" => "messages",
        "session" => "sessions",
        _ => "things",
    }
}

/// A run in a line: what it did to how many, then how many of those need
/// you (the ones that failed included) and how many are still going.
pub fn outcome_line(o: &Outcome) -> String {
    let mut groups: Vec<(&str, &str, Vec<&RunResult>)> = Vec::new();
    for r in &o.results {
        match groups
            .iter_mut()
            .find(|(d, k, _)| *d == r.did && *k == r.kind)
        {
            Some(g) => g.2.push(r),
            None => groups.push((&r.did, &r.kind, vec![r])),
        }
    }
    // The largest group names the run; the rest are counted.
    groups.sort_by_key(|g| std::cmp::Reverse(g.2.len()));
    let mut bits: Vec<String> = Vec::new();
    let extra: usize = groups.iter().skip(1).map(|g| g.2.len()).sum();
    let did: Vec<String> = groups
        .iter()
        .take(1)
        .map(|(did, kind, rs)| {
            let what = if rs.len() == 1 {
                let r = rs[0];
                if r.reference.is_empty() {
                    r.title.clone()
                } else {
                    r.reference.clone()
                }
            } else {
                format!("{} {}", rs.len(), plural(kind))
            };
            format!("{did} {what}").trim().to_string()
        })
        .collect();
    if !did.is_empty() {
        let more = if extra > 0 {
            format!(" +{extra} more")
        } else {
            String::new()
        };
        bits.push(format!("{}{more}", did.join(", ")));
    } else if o.status == "failed" {
        bits.push(format!("failed: {}", o.summary));
    } else if !o.summary.is_empty() {
        bits.push(o.summary.clone());
    } else if o.status == "stopped" {
        bits.push("stopped before it finished".into());
    }
    // What failed is yours to look at too.
    let needs = o.attention + o.failed;
    if needs > 0 {
        let s = if needs == 1 { "s" } else { "" };
        bits.push(format!("{needs} need{s} you"));
    }
    if o.working > 0 {
        bits.push(format!("{} in progress", o.working));
    }
    bits.join(" · ")
}

/// One result in a line, for a terminal: glyph, what was done to what,
/// then how it went.
pub fn result_line(r: &RunResult) -> String {
    let glyph = match r.outcome.as_str() {
        "failed" => "✗",
        "attention" => "!",
        "working" => "◐",
        _ => "✓",
    };
    let mut out = format!("{glyph} {} {}", r.did, r.reference)
        .trim()
        .to_string();
    if !r.title.is_empty() {
        out.push_str(&format!(" — {}", r.title));
    }
    let tail = if r.session_line.is_empty() {
        &r.summary
    } else {
        &r.session_line
    };
    if !tail.is_empty() {
        out.push_str(&format!(" · {tail}"));
    }
    out
}

fn woke(call: Option<&Call>) -> String {
    match call {
        None => "you, in its terminal".into(),
        Some(c) if !c.reason.is_empty() => c.reason.clone(),
        Some(c) if c.source.is_empty() => "a call".into(),
        Some(c) => c.source.clone(),
    }
}

/// What names one result of one call: `thing` is its reference, else its
/// title.
pub fn settle_key(call_id: &str, kind: &str, thing: &str) -> String {
    format!("{call_id}|{kind}|{thing}")
}

/// A result the user marked handled no longer needs them.
fn settle(results: &mut [RunResult], call_id: &str, settled: &[String]) {
    for r in results {
        if !matches!(r.outcome.as_str(), "attention" | "failed") {
            continue;
        }
        let thing = if r.reference.is_empty() {
            &r.title
        } else {
            &r.reference
        };
        if settled.contains(&settle_key(call_id, &r.kind, thing)) {
            r.outcome = "ok".into();
            r.settled = true;
        }
    }
}

fn finish(mut o: Outcome) -> Outcome {
    let count = |w: &str| o.results.iter().filter(|r| r.outcome == w).count();
    o.attention = count("attention");
    o.failed = count("failed");
    o.working = count("working");
    o.line = outcome_line(&o);
    o
}

/// What each run achieved, newest first: its report's results when the
/// keeper wrote one (completed by what its tool calls show about the same
/// things), else what the tool calls show; each with how the session it
/// started stands. A report whose run is no longer read still counts.
pub fn outcomes(inp: &Inputs) -> Vec<Outcome> {
    let mut out: Vec<Outcome> = Vec::new();
    for run in inp.runs {
        let status = run_status(run, inp.running);
        let report = inp
            .reports
            .get(&run.call_id)
            .filter(|_| !run.call_id.is_empty());
        let mut results = match report {
            Some(rep) => rep
                .results
                .iter()
                .cloned()
                .map(|mut r| {
                    let seen = run.found.iter().find(|f| {
                        f.kind == r.kind
                            && (f.reference == r.reference
                                || (!r.session.is_empty() && f.session == r.session))
                    });
                    if let Some(f) = seen {
                        if r.url.is_empty() {
                            r.url = f.url.clone();
                        }
                        if r.title.is_empty() {
                            r.title = f.title.clone();
                        }
                        if r.session.is_empty() {
                            r.session = f.session.clone();
                        }
                        r.start = f.start.clone();
                    }
                    r
                })
                .collect(),
            None => run.found.clone(),
        };
        for r in &mut results {
            follow(r, inp, run.started_at, status == "working");
        }
        settle(&mut results, &run.call_id, inp.settled);
        let summary = match (report, status) {
            (Some(rep), _) if !rep.summary.is_empty() => rep.summary.clone(),
            (_, "finished") => plain_line(&run.answer),
            (_, "failed") => run.error.clone(),
            _ => String::new(),
        };
        out.push(finish(Outcome {
            call_id: run.call_id.clone(),
            started_at: run.started_at,
            at: run.ended_at.max(run.started_at),
            status: status.to_string(),
            woke: woke(inp.calls.iter().find(|c| c.id == run.call_id)),
            summary: clean(&summary, 300),
            results,
            reported: report.is_some(),
            ..Default::default()
        }));
    }
    for (id, rep) in inp.reports {
        if inp.runs.iter().any(|r| &r.call_id == id) {
            continue;
        }
        let Some(call) = inp.calls.iter().find(|c| &c.id == id) else {
            continue;
        };
        let mut results = rep.results.clone();
        for r in &mut results {
            follow(r, inp, 0, false);
        }
        settle(&mut results, id, inp.settled);
        out.push(finish(Outcome {
            call_id: id.clone(),
            at: rep.at,
            status: "finished".into(),
            woke: woke(Some(call)),
            summary: rep.summary.clone(),
            results,
            reported: true,
            ..Default::default()
        }));
    }
    out.sort_by_key(|o| std::cmp::Reverse(o.at));
    out.truncate(MAX_OUTCOMES);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::activity::RunEnd;

    fn cmd(text: &str, failed: bool, output: &str) -> Seen {
        Seen::Command {
            text: text.into(),
            failed,
            output: output.into(),
        }
    }

    #[test]
    fn a_report_is_read_leniently_and_never_as_markup() {
        let text = r#"{"summary":"Reviewed 2 PRs\nand more","results":[
            {"kind":"pr","url":"https://github.com/acme/api/pull/412/files","title":"Rate <b>limit</b>","did":"reviewed","outcome":"needs-you","summary":"2 findings","links":[{"label":"review","url":"https://github.com/acme/api/pull/412#r1"},{"label":"x","url":"javascript:alert(1)"}]},
            {"kind":"weird","ref":"notes","outcome":"error","summary":"s\u0007trange","url":"file:///etc/passwd"},
            {"kind":"pr"},
            "nonsense"]}"#;
        let rep = parse_report(text, 7).unwrap();
        assert_eq!(rep.summary, "Reviewed 2 PRs and more");
        assert_eq!(rep.results.len(), 2);
        let pr = &rep.results[0];
        assert_eq!(
            (pr.reference.as_str(), pr.outcome.as_str(), pr.links.len()),
            ("acme/api#412", "attention", 1)
        );
        assert_eq!(pr.title, "Rate <b>limit</b>", "kept as text, shown as text");
        let note = &rep.results[1];
        assert_eq!(
            (note.kind.as_str(), note.outcome.as_str(), note.url.as_str()),
            ("note", "failed", "")
        );
        assert_eq!(note.summary, "s trange");
        assert!(parse_report("not json", 0).is_none());
        // A bare list is a report too, and results are capped.
        let many: Vec<String> = (0..60)
            .map(|i| format!(r#"{{"kind":"note","ref":"n{i}"}}"#))
            .collect();
        let rep = parse_report(&format!("[{}]", many.join(",")), 0).unwrap();
        assert_eq!(rep.results.len(), MAX_RESULTS);
    }

    #[test]
    fn gh_commands_name_the_prs_they_acted_on() {
        let seen = [
            cmd(
                "gh search prs --review-requested=@me --state open --json number,title,repository,url",
                false,
                r#"[{"number":412,"title":"Rate-limit the export endpoint","repository":{"name":"api","nameWithOwner":"acme/api"},"url":"https://github.com/acme/api/pull/412"},
                    {"number":77,"title":"Drop the legacy cache","repository":{"nameWithOwner":"acme/web"},"url":"https://github.com/acme/web/pull/77"}]"#,
            ),
            cmd("gh pr view 412 --repo acme/api --json additions,deletions", false, r#"{"additions":10,"deletions":2}"#),
            cmd("cd /w/api && gh pr diff 412 -R acme/api | head -50", false, "diff --git"),
            cmd(
                "gh pr review 412 --repo acme/api --approve --body \"Looks right; gh pr merge 1 is not run\"",
                false,
                "",
            ),
            cmd("gh pr review https://github.com/acme/web/pull/77 --request-changes -b 'see comments'", true, "GraphQL: Can not request changes on your own pull request"),
            cmd("gh api repos/acme/web/pulls/77/comments -f body='nit' -F line=3", false, "{}"),
            cmd("gh pr view 9", false, "title:\tFix the flaky spec\nstate:\tOPEN\nurl:\thttps://github.com/acme/tools/pull/9\n"),
            cmd("gh auth status", true, "You are not logged into any GitHub hosts."),
            cmd("cargo test", true, "error: test failed"),
        ];
        let got = extract(&seen);
        let line = |r: &RunResult| format!("{} {} [{}] {}", r.did, r.reference, r.outcome, r.title);
        assert_eq!(
            got.iter().map(line).collect::<Vec<_>>(),
            [
                "approved acme/api#412 [ok] Rate-limit the export endpoint",
                "commented on acme/web#77 [failed] Drop the legacy cache",
                "looked at acme/tools#9 [ok] Fix the flaky spec",
                "could not run gh auth status [failed] ",
            ]
        );
        assert_eq!(got[0].url, "https://github.com/acme/api/pull/412");
        assert_eq!(
            got[1].summary,
            "request changes failed: GraphQL: Can not request changes on your own pull request"
        );
        assert_eq!(got[2].url, "https://github.com/acme/tools/pull/9");
    }

    #[test]
    fn a_failure_made_good_later_is_not_a_failure() {
        let seen = [
            cmd("gh pr comment 5 -R o/r -b hi", true, "HTTP 502"),
            cmd(
                "gh pr comment 5 -R o/r -b hi",
                false,
                "https://github.com/o/r/pull/5#issuecomment-1",
            ),
            cmd(
                "gh pr create --title x --body y",
                false,
                "Creating pull request\nhttps://github.com/o/r/pull/6",
            ),
        ];
        let got = extract(&seen);
        assert_eq!(
            got.iter()
                .map(|r| (r.did.as_str(), r.reference.as_str(), r.outcome.as_str()))
                .collect::<Vec<_>>(),
            [("commented on", "o/r#5", "ok"), ("opened", "o/r#6", "ok")]
        );
    }

    #[test]
    fn a_start_request_is_a_result_for_the_pr_it_names() {
        let seen = [
            Seen::Start {
                file: "review-412".into(),
                json: r#"{"cwd":"/w/api","name":"Review api#412","skill":"clash-pr-review","prompt":"https://github.com/acme/api/pull/412 Depth: deep"}"#.into(),
            },
            Seen::Start {
                file: "tidy".into(),
                json: r#"{"cwd":"/w","prompt":"tidy the notes"}"#.into(),
            },
        ];
        let got = extract(&seen);
        assert_eq!(
            (
                got[0].did.as_str(),
                got[0].reference.as_str(),
                got[0].session.as_str(),
                got[0].start.as_str()
            ),
            (
                "started a review of",
                "acme/api#412",
                "Review api#412",
                "review-412"
            )
        );
        assert_eq!(
            (got[1].kind.as_str(), got[1].reference.as_str()),
            ("session", "tidy")
        );
    }

    fn run(call: &str, at: i64, end: RunEnd, found: Vec<RunResult>) -> Run {
        Run {
            call_id: call.into(),
            started_at: at,
            ended_at: at + 60_000,
            end,
            answer: "All done.".into(),
            found,
            ..Default::default()
        }
    }

    fn started_review(file: &str, name: &str, reference: &str) -> RunResult {
        RunResult {
            kind: "pr".into(),
            reference: reference.into(),
            did: "started a review of".into(),
            outcome: "ok".into(),
            session: name.into(),
            start: file.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_started_session_says_how_the_result_went() {
        let runs = [run(
            "c1",
            1_000_000,
            RunEnd::Finished,
            vec![
                started_review("a", "Review a", "o/r#1"),
                started_review("b", "Review b", "o/r#2"),
                started_review("c", "Review c", "o/r#3"),
                started_review("d", "Review d", "o/r#4"),
                started_review("e", "Review e", "o/r#5"),
            ],
        )];
        let started: Vec<StartedSession> = ["a", "b", "c", "e"]
            .iter()
            .map(|n| StartedSession {
                sid: format!("s-{n}"),
                name: format!("Review {n}"),
                at: 1_010_000,
                call: String::new(),
            })
            .collect();
        let mut followed = BTreeMap::new();
        followed.insert(
            "s-a".to_string(),
            Run {
                end: RunEnd::Finished,
                answer: "**Approved**: nothing to change.".into(),
                found: vec![RunResult {
                    kind: "pr".into(),
                    reference: "o/r#1".into(),
                    did: "approved".into(),
                    outcome: "ok".into(),
                    title: "Fix it".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        followed.insert(
            "s-b".to_string(),
            Run {
                end: RunEnd::Failed,
                error: "You've hit your 5-hour limit".into(),
                ..Default::default()
            },
        );
        followed.insert("s-c".to_string(), Run::default());
        let mut live = BTreeMap::new();
        live.insert("s-c".to_string(), Live::Blocked);
        let mut refused = BTreeMap::new();
        refused.insert(
            "d".to_string(),
            "today's 3 session starts are used up".to_string(),
        );
        let calls = [Call {
            id: "c1".into(),
            reason: "every 30 min".into(),
            ..Default::default()
        }];
        let got = outcomes(&Inputs {
            keeper_name: "Review requests",
            runs: &runs,
            calls: &calls,
            running: true,
            reports: &BTreeMap::new(),
            started: &started,
            refused: &refused,
            followed: &followed,
            live: &live,
            followable: true,
            settled: &[],
            now: 1_100_000,
        });
        let o = &got[0];
        let facts: Vec<(&str, &str, &str)> = o
            .results
            .iter()
            .map(|r| (r.did.as_str(), r.outcome.as_str(), r.session_line.as_str()))
            .collect();
        assert_eq!(
            facts,
            [
                ("approved", "ok", "finished · Approved: nothing to change."),
                (
                    "started a review of",
                    "failed",
                    "failed · You've hit your 5-hour limit"
                ),
                (
                    "started a review of",
                    "attention",
                    "waiting for your answer"
                ),
                (
                    "started a review of",
                    "failed",
                    "clash did not start it: today's 3 session starts are used up"
                ),
                (
                    "started a review of",
                    "attention",
                    "it ended before doing anything"
                ),
            ]
        );
        assert_eq!(o.results[0].title, "Fix it");
        assert_eq!(o.results[0].session_id, "s-a");
        assert_eq!(o.line, "started a review of 4 PRs +1 more · 4 need you");
        assert_eq!(
            (o.woke.as_str(), o.status.as_str()),
            ("every 30 min", "finished")
        );
    }

    #[test]
    fn a_report_wins_and_outlives_its_run() {
        let mut reports = BTreeMap::new();
        reports.insert(
            "c1".to_string(),
            parse_report(
                r#"{"summary":"Reviewed one PR.","results":[{"kind":"pr","ref":"o/r#1","did":"reviewed","outcome":"attention","summary":"2 findings wait for you"}]}"#,
                5,
            )
            .unwrap(),
        );
        reports.insert(
            "c0".to_string(),
            parse_report(r#"{"summary":"Nothing waiting.","results":[]}"#, 3).unwrap(),
        );
        reports.insert("ghost".to_string(), Report::default());
        let found = vec![
            RunResult {
                kind: "pr".into(),
                reference: "o/r#1".into(),
                url: "https://github.com/o/r/pull/1".into(),
                title: "Fix it".into(),
                did: "looked at".into(),
                outcome: "ok".into(),
                ..Default::default()
            },
            RunResult {
                kind: "pr".into(),
                reference: "o/r#2".into(),
                did: "looked at".into(),
                outcome: "ok".into(),
                ..Default::default()
            },
        ];
        let runs = [run("c1", 10, RunEnd::Finished, found)];
        let calls = [
            Call {
                id: "c1".into(),
                source: "schedule".into(),
                ..Default::default()
            },
            Call {
                id: "c0".into(),
                source: "schedule".into(),
                ..Default::default()
            },
        ];
        let got = outcomes(&Inputs {
            keeper_name: "K",
            runs: &runs,
            calls: &calls,
            running: false,
            reports: &reports,
            started: &[],
            refused: &BTreeMap::new(),
            followed: &BTreeMap::new(),
            live: &BTreeMap::new(),
            followable: true,
            settled: &[],
            now: 100_000,
        });
        assert_eq!(got.len(), 2, "a report naming no call is nobody's");
        let o = &got[0];
        assert!(o.reported);
        assert_eq!(o.results.len(), 1, "what it only looked at is left out");
        assert_eq!(
            (o.results[0].url.as_str(), o.results[0].title.as_str()),
            ("https://github.com/o/r/pull/1", "Fix it")
        );
        assert_eq!(o.line, "reviewed o/r#1 · 1 needs you");
        assert_eq!(
            (got[1].started_at, got[1].line.as_str()),
            (0, "Nothing waiting.")
        );
        // Marked handled, the same result needs nobody.
        let got = outcomes(&Inputs {
            keeper_name: "K",
            runs: &runs,
            calls: &calls,
            running: false,
            reports: &reports,
            started: &[],
            refused: &BTreeMap::new(),
            followed: &BTreeMap::new(),
            live: &BTreeMap::new(),
            followable: true,
            settled: &[
                settle_key("c1", "pr", "o/r#1"),
                settle_key("c0", "pr", "o/r#1"),
            ],
            now: 100_000,
        });
        let r = &got[0].results[0];
        assert_eq!((r.outcome.as_str(), r.settled), ("ok", true));
        assert_eq!(got[0].line, "reviewed o/r#1");
    }

    #[test]
    fn an_unfollowable_session_at_its_prompt_is_not_working() {
        let runs = [run(
            "c1",
            1_000,
            RunEnd::Finished,
            vec![started_review("a", "Review a", "o/r#1")],
        )];
        let started = [StartedSession {
            sid: "s-a".into(),
            name: "Review a".into(),
            at: 1_010,
            call: String::new(),
        }];
        let calls = [Call {
            id: "c1".into(),
            ..Default::default()
        }];
        let outcome = |live: Live, followable: bool| {
            let live = BTreeMap::from([("s-a".to_string(), live)]);
            let got = outcomes(&Inputs {
                keeper_name: "K",
                runs: &runs,
                calls: &calls,
                running: true,
                reports: &BTreeMap::new(),
                started: &started,
                refused: &BTreeMap::new(),
                followed: &BTreeMap::new(),
                live: &live,
                followable,
                settled: &[],
                now: 2_000,
            });
            got[0].results[0].outcome.clone()
        };
        assert_eq!(outcome(Live::Idle, false), "ok");
        assert_eq!(outcome(Live::Idle, true), "working");
        assert_eq!(outcome(Live::Working, false), "working");
    }

    #[test]
    fn a_run_with_nothing_to_show_says_how_it_ended() {
        let line = |status: &str, summary: &str| {
            outcome_line(&Outcome {
                status: status.into(),
                summary: summary.into(),
                ..Default::default()
            })
        };
        assert_eq!(line("finished", "Nothing to review."), "Nothing to review.");
        assert_eq!(line("failed", "limit reached"), "failed: limit reached");
        assert_eq!(line("stopped", ""), "stopped before it finished");
        assert_eq!(
            result_line(&RunResult {
                kind: "pr".into(),
                reference: "o/r#1".into(),
                title: "Fix".into(),
                did: "reviewed".into(),
                outcome: "attention".into(),
                summary: "2 findings".into(),
                ..Default::default()
            }),
            "! reviewed o/r#1 — Fix · 2 findings"
        );
    }
}
