//! GitHub CLI (`gh`) integration for workflow PRs.
//!
//! Everything shells out to the user's `gh` binary — clash never talks to the
//! GitHub API directly, so auth is entirely gh's concern. All functions are
//! synchronous `std::process::Command` (matching the raw-subprocess git
//! style); the async Tauri layer wraps calls in `spawn_blocking`.
//!
//! Degradation contract: [`GhError::NotInstalled`] / [`GhError::NotAuthenticated`]
//! map to the GUI's `gh-unavailable:` / `gh-unauthenticated:` error prefixes,
//! which disable PR buttons with a setup hint instead of failing flows.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::domain::forge::{ChangeHealth, MAX_FAILING_CHECKS};

/// Timeout for a read-only query (`gh auth status`, `gh pr view`, `gh pr ready`).
/// These are one small API call; a minute is already pathological.
const QUERY_TIMEOUT: Duration = Duration::from_secs(60);

/// Timeout for `gh pr create`. Longer than a query because gh may resolve the
/// repo, push and open the PR in one go.
const CREATE_TIMEOUT: Duration = Duration::from_secs(180);

/// Timeout for `git push`. The one call here that legitimately takes minutes —
/// a first push of a long-lived branch over a slow link is real work.
const PUSH_TIMEOUT: Duration = Duration::from_secs(600);

/// A pull request as reported by `gh pr view`.
///
/// One struct for both uses — the PR-lifecycle commands read the first four
/// fields, review-only item creation also needs the title and refs — so there
/// is a single `--json` field list and a single parser.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GhPrView {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub number: u64,
    #[serde(default)]
    pub is_draft: bool,
    /// "OPEN" | "MERGED" | "CLOSED".
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub title: String,
    /// Branch the PR is *from* — the one to check out for review.
    #[serde(default)]
    pub head_ref_name: String,
    /// Branch the PR is *into* — the diff base.
    #[serde(default)]
    pub base_ref_name: String,
    /// Every check run and commit status on the head commit.
    #[serde(default)]
    pub status_check_rollup: Vec<RollupEntry>,
    /// "MERGEABLE" | "CONFLICTING" | "UNKNOWN".
    #[serde(default)]
    pub mergeable: String,
    /// "BEHIND" | "BLOCKED" | "CLEAN" | "DIRTY" | "UNSTABLE" | … .
    #[serde(default)]
    pub merge_state_status: String,
    /// "APPROVED" | "CHANGES_REQUESTED" | "REVIEW_REQUIRED" | "".
    #[serde(default)]
    pub review_decision: String,
}

/// One entry of `statusCheckRollup`: a `CheckRun` (`name`, `status`,
/// `conclusion`) or a `StatusContext` (`context`, `state`).
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RollupEntry {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub conclusion: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub workflow_name: String,
}

/// The `--json` fields every `gh pr view` call in clash requests.
const PR_VIEW_FIELDS: &str = "url,number,isDraft,state,title,headRefName,baseRefName,\
statusCheckRollup,mergeable,mergeStateStatus,reviewDecision";

/// How one rollup entry stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckOutcome {
    Pass,
    Fail,
    Pending,
}

fn check_outcome(e: &RollupEntry) -> CheckOutcome {
    let upper = |s: &str| s.trim().to_ascii_uppercase();
    // A StatusContext carries `state`; a CheckRun `status` + `conclusion`.
    let verdict = if e.context.is_empty() && e.state.is_empty() {
        if !upper(&e.status).is_empty() && upper(&e.status) != "COMPLETED" {
            return CheckOutcome::Pending;
        }
        upper(&e.conclusion)
    } else {
        upper(&e.state)
    };
    match verdict.as_str() {
        "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE" => {
            CheckOutcome::Fail
        }
        "PENDING" | "EXPECTED" | "QUEUED" | "IN_PROGRESS" | "WAITING" | "REQUESTED" | "" => {
            CheckOutcome::Pending
        }
        _ => CheckOutcome::Pass,
    }
}

/// Pure: reduce `gh pr view`'s raw health fields to a [`ChangeHealth`].
///
/// A re-run leaves the earlier run of the same check in the rollup, so each
/// check (workflow + name, or status context) counts once, by its latest
/// start. Any failure makes the PR `fail`, else anything unfinished makes it
/// `pending`.
pub fn pr_health(v: &GhPrView) -> ChangeHealth {
    let mut latest: Vec<(String, &RollupEntry)> = Vec::new();
    for e in &v.status_check_rollup {
        let key = if e.context.is_empty() {
            format!("{}\u{1f}{}", e.workflow_name, e.name)
        } else {
            e.context.clone()
        };
        match latest.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) if slot.1.started_at <= e.started_at => slot.1 = e,
            Some(_) => {}
            None => latest.push((key, e)),
        }
    }
    let mut failing: Vec<String> = Vec::new();
    let mut pending = false;
    for (_, e) in &latest {
        match check_outcome(e) {
            CheckOutcome::Fail => {
                let name = if e.context.is_empty() {
                    &e.name
                } else {
                    &e.context
                };
                if !failing.contains(name) {
                    failing.push(name.clone());
                }
            }
            CheckOutcome::Pending => pending = true,
            CheckOutcome::Pass => {}
        }
    }
    let checks = if latest.is_empty() {
        "none"
    } else if !failing.is_empty() {
        "fail"
    } else if pending {
        "pending"
    } else {
        "pass"
    };
    failing.truncate(MAX_FAILING_CHECKS);
    let mergeable = match v.mergeable.trim().to_ascii_uppercase().as_str() {
        "MERGEABLE" => "yes",
        "CONFLICTING" => "conflicts",
        _ => "unknown",
    };
    let review = match v.review_decision.trim().to_ascii_uppercase().as_str() {
        "APPROVED" => "approved",
        "CHANGES_REQUESTED" => "changes",
        "REVIEW_REQUIRED" => "required",
        _ => "",
    };
    ChangeHealth {
        checks: checks.to_string(),
        failing,
        mergeable: mergeable.to_string(),
        behind: v.merge_state_status.trim().eq_ignore_ascii_case("BEHIND"),
        review: review.to_string(),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum GhError {
    #[error("gh CLI not installed")]
    NotInstalled,
    #[error("gh not authenticated: {0}")]
    NotAuthenticated(String),
    #[error("no pull request found for this branch")]
    NoPr,
    #[error("gh failed: {0}")]
    Command(String),
    #[error("could not parse gh output: {0}")]
    Parse(String),
    #[error("`{cmd}` did not finish within {secs}s — it was killed. {hint}")]
    TimedOut {
        cmd: String,
        secs: u64,
        hint: &'static str,
    },
}

/// Spawn `program` so it can never block on a prompt. Every `gh`/`git` call
/// here must go through this (or [`run_bounded`]).
///
/// Closed stdin alone is not enough — `ssh` reads `/dev/tty` directly, so the
/// env below is load-bearing, and the timeout backstops both. See the PR
/// integration section of `docs/workflows.md`.
fn spawn_quiet(program: &str, args: &[&str], dir: &Path) -> std::io::Result<std::process::Child> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("GIT_TERMINAL_PROMPT", "0")
        // Empty, not unset: an askpass helper would pop a dialog or hang
        // headless instead of erroring.
        .env("GIT_ASKPASS", "")
        .env("SSH_ASKPASS", "")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1");
    // Only when unset: clobbering a custom ssh command would break working
    // proxy/identity setups.
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        cmd.env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes -oConnectTimeout=15");
    }
    cmd.spawn()
}

/// Read a child pipe to EOF on its own thread. Required, not an optimization:
/// polling `try_wait` while a child fills a pipe buffer deadlocks.
fn drain<P: Read + Send + 'static>(pipe: Option<P>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    })
}

/// Run `program args` in `dir`, killing it if it outruns `timeout`.
fn run_bounded(
    program: &str,
    args: &[&str],
    dir: &Path,
    timeout: Duration,
    hint: &'static str,
) -> Result<std::process::Output, GhError> {
    let mut child = spawn_quiet(program, args, dir).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            if program == "gh" {
                GhError::NotInstalled
            } else {
                GhError::Command(format!("could not run {}: {}", program, e))
            }
        } else {
            GhError::Command(e.to_string())
        }
    })?;

    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Err(e) => return Err(GhError::Command(e.to_string())),
            Ok(None) => {}
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            tracing::warn!(
                "killed `{} {}` after {}s — exceeded timeout",
                program,
                args.join(" "),
                timeout.as_secs()
            );
            return Err(GhError::TimedOut {
                cmd: format!("{} {}", program, args.join(" ")),
                secs: timeout.as_secs(),
                hint,
            });
        }
        std::thread::sleep(Duration::from_millis(50));
    };

    Ok(std::process::Output {
        status,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

fn run(dir: &Path, args: &[&str]) -> Result<std::process::Output, GhError> {
    run_bounded(
        "gh",
        args,
        dir,
        QUERY_TIMEOUT,
        "Check `gh auth status` in a terminal.",
    )
}

/// Pure: parse the JSON emitted by `gh pr view --json url,number,isDraft,state`.
pub fn parse_pr_view_json(s: &str) -> Result<GhPrView, GhError> {
    serde_json::from_str(s.trim()).map_err(|e| GhError::Parse(e.to_string()))
}

/// Pure: extract `owner/repo` and PR number from a GitHub PR URL.
///
/// Lenient about how the link was copied: the scheme and `www.` are optional
/// (a URL pasted from a chat message or a `gh pr view` line often has neither)
/// and trailing sub-pages (`/files`, `/commits/<sha>`) are ignored. What it
/// still refuses is a link that isn't a PR (`/issues/42`) or isn't GitHub.
pub fn parse_pr_url(url: &str) -> Option<(String, u64)> {
    let rest = url.trim().trim_end_matches('/');
    let rest = rest
        .strip_prefix("https://")
        .or_else(|| rest.strip_prefix("http://"))
        .unwrap_or(rest);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let rest = rest.strip_prefix("github.com/")?;
    let mut parts = rest.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next()? != "pull" {
        return None;
    }
    let number: u64 = parts.next()?.split(['?', '#']).next()?.parse().ok()?;
    if owner.is_empty() || repo.is_empty() {
        return None;
    }
    Some((format!("{}/{}", owner, repo), number))
}

/// `gh pr view [selector] --json …` in `dir`. The selector is a PR number, a
/// branch or a URL; `""` means "the PR of the current branch".
pub fn pr_view(dir: &Path, branch: &str) -> Result<GhPrView, GhError> {
    pr_view_scoped(dir, branch, None)
}

/// [`pr_view`] scoped to an explicit `owner/repo` (`gh pr view <n> --repo …`).
///
/// A bare number is resolved against whatever repo `dir`'s remotes point at,
/// so a PR *number* taken from a URL must carry that URL's repo with it —
/// otherwise the same number silently resolves to a different PR in the local
/// repo (or to nothing at all).
pub fn pr_view_scoped(dir: &Path, selector: &str, repo: Option<&str>) -> Result<GhPrView, GhError> {
    let mut args = vec!["pr", "view"];
    if !selector.is_empty() {
        args.push(selector);
    }
    if let Some(repo) = repo {
        args.extend(["--repo", repo]);
    }
    args.extend(["--json", PR_VIEW_FIELDS]);
    let output = run(dir, &args)?;
    if output.status.success() {
        parse_pr_view_json(&String::from_utf8_lossy(&output.stdout))
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if err.to_lowercase().contains("no pull requests found") {
            Err(GhError::NoPr)
        } else if err.to_lowercase().contains("auth") && err.to_lowercase().contains("login") {
            Err(GhError::NotAuthenticated(err))
        } else {
            Err(GhError::Command(err))
        }
    }
}

/// Pure: does this `gh pr create` failure mean "the branch is not on the remote
/// yet"?
///
/// Run from a terminal, `gh` offers to push the branch itself; clash always
/// runs it non-interactively, so instead it aborts with
/// `aborted: you must first push the current branch to a remote, or use the
/// --head flag`. There is no distinct exit code, so the message is the only
/// signal — match the stable middle of it, not the punctuation around it.
pub fn is_unpushed_branch_error(stderr: &str) -> bool {
    stderr
        .to_lowercase()
        .contains("must first push the current branch")
}

/// Pure: pick the remote to push to out of `git remote`'s output. `origin`
/// wins when present (that is what `gh` resolves the repo from), otherwise the
/// first one listed; `None` when the repo has no remotes at all.
pub fn pick_push_remote(remote_list: &str) -> Option<String> {
    let mut first = None;
    for name in remote_list.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if name == "origin" {
            return Some(name.to_string());
        }
        first = first.or_else(|| Some(name.to_string()));
    }
    first
}

fn git(dir: &Path, args: &[&str]) -> Result<String, GhError> {
    git_bounded(dir, args, QUERY_TIMEOUT)
}

/// `git` with an explicit timeout — `push` needs a far longer one than the
/// local queries (`rev-parse`, `remote`) that surround it.
fn git_bounded(dir: &Path, args: &[&str], timeout: Duration) -> Result<String, GhError> {
    let output = run_bounded(
        "git",
        args,
        dir,
        timeout,
        "It was most likely waiting on a credential prompt — \
         try the same command in a terminal.",
    )?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(GhError::Command(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ))
    }
}

/// `git push --set-upstream <remote> <current branch>` in `dir`.
///
/// Publishing the branch is the missing half of "create a PR" — a PR cannot
/// exist without a remote branch — so this is not a separate decision the user
/// has to make; it is what `gh` itself would have offered interactively.
fn push_current_branch(dir: &Path) -> Result<(), GhError> {
    let branch = git(dir, &["rev-parse", "--abbrev-ref", "HEAD"])?
        .trim()
        .to_string();
    if branch.is_empty() || branch == "HEAD" {
        return Err(GhError::Command(
            "cannot push a detached HEAD — check out a branch first".to_string(),
        ));
    }
    let remote = pick_push_remote(&git(dir, &["remote"])?).ok_or_else(|| {
        GhError::Command("this repo has no git remote to push the branch to".to_string())
    })?;
    tracing::info!("pushing {} to {} so a PR can be opened", branch, remote);
    git_bounded(
        dir,
        &["push", "--set-upstream", &remote, &branch],
        PUSH_TIMEOUT,
    )
    .map(|_| ())
    .map_err(|e| match e {
        // Passed through unwrapped: its message already names the cause.
        timed_out @ GhError::TimedOut { .. } => timed_out,
        other => GhError::Command(format!("git push {} {}: {}", remote, branch, other)),
    })
}

/// `gh pr create --draft` for the current branch in `dir`, then read the
/// created PR back via [`pr_view`].
///
/// A branch that has never been pushed is pushed first and the create retried
/// once — see [`is_unpushed_branch_error`]. The retry is single and gated on
/// that one message, so any other failure still surfaces as gh reported it.
pub fn pr_create_draft(
    dir: &Path,
    title: &str,
    body: &str,
    base: Option<&str>,
) -> Result<GhPrView, GhError> {
    let mut args = vec!["pr", "create", "--draft", "--title", title, "--body", body];
    if let Some(base) = base {
        args.extend(["--base", base]);
    }
    let create = |args: &[&str]| {
        run_bounded(
            "gh",
            args,
            dir,
            CREATE_TIMEOUT,
            "It may have been waiting on a credential or remote prompt — \
             try `gh pr create --draft` in a terminal.",
        )
    };
    let output = create(&args)?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if !is_unpushed_branch_error(&err) {
            return Err(GhError::Command(err));
        }
        push_current_branch(dir)?;
        let retry = create(&args)?;
        if !retry.status.success() {
            return Err(GhError::Command(
                String::from_utf8_lossy(&retry.stderr).trim().to_string(),
            ));
        }
    }
    pr_view(dir, "")
}

/// `gh pr comment <number> --body-file <tmp>` in `dir` — post one issue-level
/// comment on the PR. The body travels through a temp file: the hardened
/// runner closes stdin (see `spawn_quiet`), and a full review round pasted
/// into argv can exceed platform limits.
pub fn pr_comment(dir: &Path, number: u64, repo: Option<&str>, body: &str) -> Result<(), GhError> {
    let tmp = std::env::temp_dir().join(format!(
        "clash-pr-comment-{}-{}.md",
        std::process::id(),
        number
    ));
    std::fs::write(&tmp, body).map_err(|e| GhError::Command(e.to_string()))?;
    let n = number.to_string();
    let tmp_arg = tmp.to_string_lossy().into_owned();
    let mut args = vec!["pr", "comment", n.as_str(), "--body-file", tmp_arg.as_str()];
    if let Some(repo) = repo {
        args.extend(["--repo", repo]);
    }
    let result = run(dir, &args);
    let _ = std::fs::remove_file(&tmp);
    let output = result?;
    if output.status.success() {
        Ok(())
    } else {
        Err(GhError::Command(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ))
    }
}

/// One review comment from `GET /pulls/{n}/comments` — only the fields
/// threading needs. GitHub flattens threads: every reply's `in_reply_to_id`
/// points at the thread's root comment.
#[derive(serde::Deserialize)]
struct ReviewComment {
    #[serde(default)]
    id: u64,
    #[serde(default)]
    in_reply_to_id: Option<u64>,
    #[serde(default)]
    user: CommentUser,
}

#[derive(Default, serde::Deserialize)]
struct CommentUser {
    #[serde(default)]
    login: String,
}

/// Pure: count review-comment threads that still owe a reply from `viewer`.
///
/// A thread is **settled** when the viewer has replied *in* it and nobody has
/// spoken after them. Everything else is open. That one sentence covers the
/// two jobs a `respond-pr-comments` round actually has, and no simpler rule
/// does:
///
/// - **A reviewer's comment nobody answered** — the obvious case.
/// - **A finding this pipeline published itself, with no decision posted
///   under it.** A line comment clash's own review round posted is a
///   *question*, not an answer: until the thread says "fixed in abc1234" or
///   "not doing this, because…", the loop is open and the PR shows a pile of
///   remarks with no outcome. Counting only *other people's* comments hid
///   exactly that — seven findings, zero replies, and a button reporting
///   nothing to do.
/// - **A thread the viewer answered and somebody answered back** — open
///   again, even though its root has a reply.
///
/// So a root of the viewer's own is settled only once the viewer has replied
/// *under* it, and a root of theirs answered by somebody else is not: the last
/// word has to be the viewer's, and it has to be a reply.
///
/// `viewer` is `None` when `gh` could not say who is authenticated; the count
/// then falls back to "threads with no reply at all", which is the same answer
/// for every thread nobody has touched and never invents work.
///
/// `json` may hold several pages back to back (see
/// [`parse_review_comment_pages`]).
pub fn count_unanswered_review_comments(json: &str, viewer: Option<&str>) -> Result<u64, GhError> {
    let comments = parse_review_comment_pages(json)?;
    let Some(viewer) = viewer.map(str::trim).filter(|v| !v.is_empty()) else {
        let replied: std::collections::HashSet<u64> =
            comments.iter().filter_map(|c| c.in_reply_to_id).collect();
        return Ok(comments
            .iter()
            .filter(|c| c.in_reply_to_id.is_none() && !replied.contains(&c.id))
            .count() as u64);
    };
    // Per thread, in the order the API reports them (ascending creation):
    // whether the viewer has a *reply* in it, and who spoke last.
    struct Thread<'a> {
        viewer_replied: bool,
        last_author: &'a str,
    }
    let mut threads: std::collections::HashMap<u64, Thread<'_>> = std::collections::HashMap::new();
    let mut order: Vec<u64> = Vec::new();
    for c in &comments {
        let root = c.in_reply_to_id.unwrap_or(c.id);
        let mine = c.user.login.eq_ignore_ascii_case(viewer);
        let entry = threads.entry(root).or_insert_with(|| {
            order.push(root);
            Thread {
                viewer_replied: false,
                last_author: "",
            }
        });
        // Only a reply settles a thread; the root is the remark being settled.
        if mine && c.in_reply_to_id.is_some() {
            entry.viewer_replied = true;
        }
        entry.last_author = c.user.login.as_str();
    }
    Ok(order
        .iter()
        .filter(|root| {
            threads
                .get(*root)
                .is_some_and(|t| !(t.viewer_replied && t.last_author.eq_ignore_ascii_case(viewer)))
        })
        .count() as u64)
}

/// Pure: the `login` from `gh api user`.
pub fn parse_viewer_login(json: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct User {
        #[serde(default)]
        login: String,
    }
    let user: User = serde_json::from_str(json.trim()).ok()?;
    let login = user.login.trim();
    (!login.is_empty()).then(|| login.to_string())
}

/// Who `gh` is authenticated as, for "is this thread waiting on me".
///
/// A login is kept for the life of the process: it only changes if the user
/// re-authenticates as somebody else, and a restart fixes that. A failure is
/// kept a minute only, so one network blip does not refuse every later
/// `/keeper` comment of yours (those are seen once, never retried).
pub fn viewer_login(dir: &Path) -> Option<String> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static VIEWER: Mutex<(Option<String>, Option<Instant>)> = Mutex::new((None, None));
    let mut held = VIEWER.lock().unwrap_or_else(|e| e.into_inner());
    if held.0.is_some() {
        return held.0.clone();
    }
    if held
        .1
        .is_some_and(|at| at.elapsed() < Duration::from_secs(60))
    {
        return None;
    }
    let login = run(dir, &["api", "user"])
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| parse_viewer_login(&String::from_utf8_lossy(&o.stdout)));
    *held = (login.clone(), Some(Instant::now()));
    login
}

/// `gh api <path>` (a GET), its body. For keeper polls: the caller builds
/// `path` from validated parts only.
pub fn api_get(path: &str) -> Result<String, GhError> {
    let dir = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
    let output = run(&dir, &["api", path])?;
    if !output.status.success() {
        return Err(GhError::Command(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// `POST <path>` with `{"body": markdown}` — a comment or a thread reply.
/// The body travels in a file, never argv.
pub fn api_post_comment(path: &str, markdown: &str) -> Result<(), GhError> {
    let dir = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
    let tmp = crate::infrastructure::secure_post::private_temp("gh-comment", "json");
    crate::infrastructure::secure_post::write_private(
        &tmp,
        &serde_json::json!({ "body": markdown }).to_string(),
    )
    .map_err(GhError::Command)?;
    let file = tmp.to_string_lossy().into_owned();
    let result = run(&dir, &["api", "-X", "POST", path, "--input", &file]);
    let _ = std::fs::remove_file(&tmp);
    let output = result?;
    if output.status.success() {
        Ok(())
    } else {
        Err(GhError::Command(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ))
    }
}

/// Review comments are fetched this many per page…
const REVIEW_COMMENTS_PER_PAGE: usize = 100;
/// …for at most this many pages. A PR past a thousand line comments gets a
/// count of its first thousand: the number is a button label, not an audit.
const MAX_REVIEW_COMMENT_PAGES: usize = 10;

/// Pure: every review comment in `s`, which holds one JSON array per page
/// back to back (`[…][…]`, the shape `gh api --paginate` also prints).
/// Threads span pages, so they are only countable once all pages are merged.
fn parse_review_comment_pages(s: &str) -> Result<Vec<ReviewComment>, GhError> {
    let mut all = Vec::new();
    for page in serde_json::Deserializer::from_str(s).into_iter::<Vec<ReviewComment>>() {
        all.extend(page.map_err(|e| GhError::Parse(e.to_string()))?);
    }
    Ok(all)
}

/// Count of this PR's review-comment threads waiting on the authenticated
/// user, via `gh api repos/{owner}/{repo}/pulls/<n>/comments`. The placeholders resolve
/// from `dir`'s remotes; an explicit `repo` (`owner/repo`) replaces them —
/// a linked PR's repository is not the one `dir` points at. Pages are
/// requested one by one (so the walk is bounded, which `--paginate` is not)
/// until a short page or [`MAX_REVIEW_COMMENT_PAGES`].
pub fn pr_unanswered_review_comments(
    dir: &Path,
    number: u64,
    repo: Option<&str>,
) -> Result<u64, GhError> {
    let slug = repo.unwrap_or("{owner}/{repo}");
    let mut pages = String::new();
    // One budget for every page: a slow API must not hold the PR refresh for
    // ten query timeouts.
    let deadline = Instant::now() + QUERY_TIMEOUT;
    for page in 1..=MAX_REVIEW_COMMENT_PAGES {
        let path = format!(
            "repos/{}/pulls/{}/comments?per_page={}&page={}",
            slug, number, REVIEW_COMMENTS_PER_PAGE, page
        );
        let left = deadline.saturating_duration_since(Instant::now());
        if left < Duration::from_secs(1) {
            return Err(GhError::TimedOut {
                cmd: format!("gh api {path}"),
                secs: QUERY_TIMEOUT.as_secs(),
                hint: "Check `gh auth status` in a terminal.",
            });
        }
        let output = run_bounded(
            "gh",
            &["api", &path],
            dir,
            left,
            "Check `gh auth status` in a terminal.",
        )?;
        if !output.status.success() {
            return Err(GhError::Command(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        let body = String::from_utf8_lossy(&output.stdout);
        let len = parse_review_comment_pages(&body)?.len();
        pages.push_str(body.trim());
        if len < REVIEW_COMMENTS_PER_PAGE {
            break;
        }
    }
    count_unanswered_review_comments(&pages, viewer_login(dir).as_deref())
}

/// `gh pr ready <number>` in `dir` — flips a draft PR to ready-for-review.
/// The PR's unified diff as GitHub serves it (`gh pr diff`). Repo-scoped for
/// linked PRs, whose repository is not the one `dir`'s remotes point at.
pub fn pr_diff(dir: &Path, number: u64, repo: Option<&str>) -> Result<String, GhError> {
    let number = number.to_string();
    let mut args = vec!["pr", "diff", number.as_str()];
    if let Some(repo) = repo {
        args.extend(["--repo", repo]);
    }
    let output = run(dir, &args)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(GhError::Command(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ))
    }
}

pub fn pr_ready(dir: &Path, number: u64, repo: Option<&str>) -> Result<(), GhError> {
    let number = number.to_string();
    let mut args = vec!["pr", "ready", number.as_str()];
    if let Some(repo) = repo {
        args.extend(["--repo", repo]);
    }
    let output = run(dir, &args)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(GhError::Command(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_pr_view_json_full() {
        let json = r#"{"url":"https://github.com/o/r/pull/7","number":7,"isDraft":true,
            "state":"OPEN","title":"Add auth","headRefName":"feat/auth","baseRefName":"develop"}"#;
        let pr = parse_pr_view_json(json).unwrap();
        assert_eq!(pr.number, 7);
        assert!(pr.is_draft);
        assert_eq!(pr.state, "OPEN");
        assert_eq!(pr.url, "https://github.com/o/r/pull/7");
        // The review-only creation path needs these three.
        assert_eq!(pr.title, "Add auth");
        assert_eq!(pr.head_ref_name, "feat/auth");
        assert_eq!(pr.base_ref_name, "develop");
    }

    #[test]
    fn parse_pr_view_json_missing_fields_default() {
        let pr = parse_pr_view_json(r#"{"number": 3}"#).unwrap();
        assert_eq!(pr.number, 3);
        assert!(!pr.is_draft);
        assert_eq!(pr.state, "");
        assert_eq!(pr.title, "");
        assert_eq!(pr.head_ref_name, "");
        assert_eq!(pr.base_ref_name, "");
        assert!(parse_pr_view_json("not json").is_err());
    }

    #[test]
    fn pr_view_fields_cover_every_struct_field() {
        // The `--json` list and the struct must not drift apart: every field
        // parsed here has to be requested from gh.
        for field in [
            "url",
            "number",
            "isDraft",
            "state",
            "title",
            "headRefName",
            "baseRefName",
            "statusCheckRollup",
            "mergeable",
            "mergeStateStatus",
            "reviewDecision",
        ] {
            assert!(
                PR_VIEW_FIELDS.split(',').any(|f| f == field),
                "{} missing from PR_VIEW_FIELDS",
                field
            );
        }
    }

    #[test]
    fn parse_pr_url_variants() {
        assert_eq!(
            parse_pr_url("https://github.com/acme/clash/pull/42"),
            Some(("acme/clash".to_string(), 42))
        );
        assert_eq!(
            parse_pr_url("https://github.com/acme/clash/pull/42/"),
            Some(("acme/clash".to_string(), 42))
        );
        assert_eq!(
            parse_pr_url("https://github.com/acme/clash/pull/42#discussion_r1"),
            Some(("acme/clash".to_string(), 42))
        );
        assert_eq!(
            parse_pr_url("https://github.com/acme/clash/pull/42?diff=split"),
            Some(("acme/clash".to_string(), 42))
        );
        assert!(parse_pr_url("https://github.com/acme/clash/issues/42").is_none());
        assert!(parse_pr_url("https://gitlab.com/acme/clash/pull/42").is_none());
        assert!(parse_pr_url("https://github.com/acme/clash/pull/abc").is_none());
    }

    /// Shapes a user actually pastes: a sub-page of the PR, no scheme (copied
    /// from a chat message), `www.`, `http://`, surrounding whitespace.
    #[test]
    fn parse_pr_url_tolerates_real_world_pastes() {
        let expected = Some(("acme/clash".to_string(), 42));
        assert_eq!(
            parse_pr_url("https://github.com/acme/clash/pull/42/files"),
            expected
        );
        assert_eq!(
            parse_pr_url("https://github.com/acme/clash/pull/42/commits/abc123"),
            expected
        );
        assert_eq!(parse_pr_url("github.com/acme/clash/pull/42"), expected);
        assert_eq!(parse_pr_url("www.github.com/acme/clash/pull/42"), expected);
        assert_eq!(
            parse_pr_url("http://www.github.com/acme/clash/pull/42"),
            expected
        );
        assert_eq!(
            parse_pr_url("  https://github.com/acme/clash/pull/42  "),
            expected
        );
        // Still not a PR / not GitHub.
        assert!(parse_pr_url("github.com/acme/clash/issues/42").is_none());
        assert!(parse_pr_url("gitlab.com/acme/clash/pull/42").is_none());
    }

    /// The message gh actually prints when a PR is opened from a branch that
    /// has never been pushed. Only this one aborts into a push-and-retry —
    /// everything else must keep surfacing as gh reported it.
    #[test]
    fn unpushed_branch_error_is_recognized() {
        assert!(is_unpushed_branch_error(
            "aborted: you must first push the current branch to a remote, or use the --head flag"
        ));
        // Case is not guaranteed across gh versions.
        assert!(is_unpushed_branch_error(
            "You must first push the current branch to a remote"
        ));
        assert!(!is_unpushed_branch_error(
            "pull request create failed: GraphQL: No commits between main and feat/x"
        ));
        assert!(!is_unpushed_branch_error(
            "a pull request for branch \"feat/x\" already exists"
        ));
        assert!(!is_unpushed_branch_error(""));
    }

    #[test]
    fn a_thread_is_settled_only_once_we_replied_and_nobody_spoke_after() {
        // A reviewer's remark nobody answered, and one we answered: one open.
        let json = r#"[
            {"id": 2, "body": "please rename this", "user": {"login": "alice"}},
            {"id": 3, "body": "asked", "user": {"login": "alice"}},
            {"id": 4, "in_reply_to_id": 3, "body": "done", "user": {"login": "me"}}
        ]"#;
        assert_eq!(
            count_unanswered_review_comments(json, Some("me")).unwrap(),
            1
        );
        // Case is GitHub's business, not ours.
        assert_eq!(
            count_unanswered_review_comments(json, Some("ME")).unwrap(),
            1
        );
        // Findings this pipeline published itself are open until a decision is
        // posted under them: a line comment is a question, not an answer. This
        // is the state a real PR was in — 7 findings, 0 replies.
        let ours = r#"[
            {"id": 1, "user": {"login": "me"}},
            {"id": 2, "user": {"login": "me"}},
            {"id": 3, "user": {"login": "me"}}
        ]"#;
        assert_eq!(
            count_unanswered_review_comments(ours, Some("me")).unwrap(),
            3
        );
        // …and settled once each carries our decision.
        let decided = r#"[
            {"id": 1, "user": {"login": "me"}},
            {"id": 9, "in_reply_to_id": 1, "body": "fixed in abc1234", "user": {"login": "me"}}
        ]"#;
        assert_eq!(
            count_unanswered_review_comments(decided, Some("me")).unwrap(),
            0
        );
        // A thread we opened and somebody else answered is open: the last word
        // must be ours.
        let back = r#"[
            {"id": 1, "user": {"login": "me"}},
            {"id": 2, "in_reply_to_id": 1, "user": {"login": "alice"}}
        ]"#;
        assert_eq!(
            count_unanswered_review_comments(back, Some("me")).unwrap(),
            1
        );
        // Answered, then answered back — open again.
        let again = r#"[
            {"id": 1, "user": {"login": "alice"}},
            {"id": 2, "in_reply_to_id": 1, "user": {"login": "me"}},
            {"id": 3, "in_reply_to_id": 1, "user": {"login": "alice"}}
        ]"#;
        assert_eq!(
            count_unanswered_review_comments(again, Some("me")).unwrap(),
            1
        );
        assert_eq!(
            count_unanswered_review_comments("[]", Some("me")).unwrap(),
            0
        );
        assert!(count_unanswered_review_comments("not json", Some("me")).is_err());
    }

    #[test]
    fn unanswered_falls_back_to_replyless_threads_without_a_viewer() {
        // `gh` could not say who we are: count threads with no reply at all,
        // the same answer for everything nobody has touched.
        let json = r#"[
            {"id": 1, "user": {"login": "me"}},
            {"id": 2, "in_reply_to_id": 1, "user": {"login": "alice"}},
            {"id": 3, "user": {"login": "alice"}}
        ]"#;
        assert_eq!(count_unanswered_review_comments(json, None).unwrap(), 1);
        assert_eq!(
            count_unanswered_review_comments(json, Some("  ")).unwrap(),
            1
        );
    }

    /// A reply that lands on page 2 settles a thread whose root is on page 1:
    /// threads are only countable once every page is merged.
    #[test]
    fn a_reply_on_a_later_page_settles_its_thread() {
        let page1 = r#"[{"id": 1, "user": {"login": "alice"}}]"#;
        let page2 = r#"[{"id": 2, "in_reply_to_id": 1, "user": {"login": "me"}}]"#;
        assert_eq!(
            count_unanswered_review_comments(page1, Some("me")).unwrap(),
            1
        );
        let both = format!("{}{}", page1, page2);
        assert_eq!(
            count_unanswered_review_comments(&both, Some("me")).unwrap(),
            0
        );
        // `gh api --paginate` separates pages with a newline; same answer.
        let both = format!("{}\n{}\n", page1, page2);
        assert_eq!(parse_review_comment_pages(&both).unwrap().len(), 2);
        assert_eq!(
            count_unanswered_review_comments(&both, Some("me")).unwrap(),
            0
        );
        assert!(parse_review_comment_pages("[] not json").is_err());
    }

    fn health_of(json: &str) -> ChangeHealth {
        pr_health(&parse_pr_view_json(json).unwrap())
    }

    /// The shapes `gh pr view --json statusCheckRollup,…` prints: CheckRuns
    /// (`status` + `conclusion`) and StatusContexts (`context` + `state`).
    #[test]
    fn pr_health_reduces_the_rollup() {
        let pass = health_of(
            r#"{"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN","reviewDecision":"APPROVED",
            "statusCheckRollup":[
              {"__typename":"CheckRun","name":"lint","status":"COMPLETED","conclusion":"SUCCESS","workflowName":"CI"},
              {"__typename":"CheckRun","name":"docs","status":"COMPLETED","conclusion":"SKIPPED","workflowName":"CI"},
              {"__typename":"StatusContext","context":"Build","state":"SUCCESS"}]}"#,
        );
        assert_eq!(pass.checks, "pass");
        assert!(pass.failing.is_empty());
        assert_eq!(pass.mergeable, "yes");
        assert!(!pass.behind);
        assert_eq!(pass.review, "approved");

        let fail = health_of(
            r#"{"mergeable":"CONFLICTING","mergeStateStatus":"DIRTY","reviewDecision":"CHANGES_REQUESTED",
            "statusCheckRollup":[
              {"name":"unit","status":"IN_PROGRESS","conclusion":""},
              {"name":"lint","status":"COMPLETED","conclusion":"FAILURE"},
              {"context":"Integration tests","state":"ERROR"}]}"#,
        );
        assert_eq!(fail.checks, "fail");
        assert_eq!(fail.failing, vec!["lint", "Integration tests"]);
        assert_eq!(fail.mergeable, "conflicts");
        assert_eq!(fail.review, "changes");

        let pending = health_of(
            r#"{"mergeStateStatus":"BEHIND","reviewDecision":"REVIEW_REQUIRED",
            "statusCheckRollup":[
              {"name":"lint","status":"COMPLETED","conclusion":"SUCCESS"},
              {"context":"Build","state":"PENDING"}]}"#,
        );
        assert_eq!(pending.checks, "pending");
        assert!(pending.behind);
        assert_eq!(pending.mergeable, "unknown");
        assert_eq!(pending.review, "required");

        let none = health_of(r#"{"number": 3}"#);
        assert_eq!(none.checks, "none");
        assert_eq!(none.review, "");
    }

    /// A re-run leaves the failed run in the rollup; the latest one decides.
    #[test]
    fn pr_health_counts_a_rerun_check_once_by_its_latest_run() {
        let h = health_of(
            r#"{"statusCheckRollup":[
              {"name":"test","workflowName":"CI","status":"COMPLETED","conclusion":"FAILURE","startedAt":"2026-01-01T10:00:00Z"},
              {"name":"test","workflowName":"CI","status":"COMPLETED","conclusion":"SUCCESS","startedAt":"2026-01-01T11:00:00Z"}]}"#,
        );
        assert_eq!(h.checks, "pass");
        // Same name in two workflows is two checks.
        let h = health_of(
            r#"{"statusCheckRollup":[
              {"name":"test","workflowName":"A","status":"COMPLETED","conclusion":"FAILURE"},
              {"name":"test","workflowName":"B","status":"COMPLETED","conclusion":"SUCCESS"}]}"#,
        );
        assert_eq!(h.checks, "fail");
        assert_eq!(h.failing, vec!["test"]);
    }

    #[test]
    fn pr_health_caps_the_failing_names() {
        let entries: Vec<String> = (0..8)
            .map(|i| format!(r#"{{"context":"c{}","state":"FAILURE"}}"#, i))
            .collect();
        let h = health_of(&format!(
            r#"{{"statusCheckRollup":[{}]}}"#,
            entries.join(",")
        ));
        assert_eq!(h.checks, "fail");
        assert_eq!(h.failing.len(), MAX_FAILING_CHECKS);
        assert_eq!(h.failing[0], "c0");
    }

    #[test]
    fn viewer_login_reads_the_login_field() {
        assert_eq!(
            parse_viewer_login(r#"{"login": "octocat", "id": 1}"#).as_deref(),
            Some("octocat")
        );
        assert_eq!(parse_viewer_login(r#"{"login": ""}"#), None);
        assert_eq!(parse_viewer_login("{}"), None);
        assert_eq!(parse_viewer_login("not json"), None);
    }

    #[test]
    fn push_remote_prefers_origin() {
        assert_eq!(
            pick_push_remote("upstream\norigin\nfork\n"),
            Some("origin".to_string())
        );
        // No origin: the first one listed, which is what a single-remote fork
        // (`git remote` → "upstream") needs.
        assert_eq!(
            pick_push_remote("upstream\nfork\n"),
            Some("upstream".to_string())
        );
        assert_eq!(
            pick_push_remote("  \n  origin  \n"),
            Some("origin".to_string())
        );
        // No remotes at all — the caller turns this into a real error rather
        // than pushing to a guessed name.
        assert_eq!(pick_push_remote(""), None);
        assert_eq!(pick_push_remote("\n \n"), None);
    }
}
