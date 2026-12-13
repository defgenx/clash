//! Tauri command layer for the Workflows feature.
//!
//! Thin adapters over the shared core: storage goes through the
//! `WorkflowRepository` port on `FsBackend`, pure logic (anchoring, attention
//! transitions) lives in `clash::application::workflow`. Nothing in here owns
//! business rules beyond wiring.

use clash::infrastructure::clock::now_ms;
use std::collections::HashSet;
use std::path::Path;

use clash::application::diff::parse_file_diffs;
use clash::application::workflow::anchor_annotations;
use clash::application::workflow::AnchoredAnnotation;
use clash::domain::ports::WorkflowRepository;
use clash::domain::workflow::{
    AnnotationsFile, ReviewDepth, ReviewPublish, ReviewTarget, WorkflowItem, WorkflowMode,
    WorkflowReview, WorkflowStatus,
};
use tauri::{Emitter, Manager, State};

use crate::{native_notify, GuiState};

fn e2s(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// `meta.json` as it is on disk now. A command that awaits after reading meta
/// re-reads with this (or [`fresh_meta`]) before it writes: agents, PR polls
/// and other commands write the file meanwhile, and a copy held across an
/// await writes their changes away. Pinned by a source test.
fn reload_meta(
    state: &GuiState,
    project: &str,
    slug: &str,
) -> Result<clash::domain::workflow::WorkflowMeta, String> {
    state.backend.load_workflow_meta(project, slug).map_err(e2s)
}

/// A refused launch that already created its worktree: record the checkout
/// on the item as it is now, or the next launch trips over its own branch
/// and cleanup never finds the folder. Best effort.
fn record_created_worktree(
    state: &GuiState,
    project: &str,
    slug: &str,
    prepared: &clash::domain::workflow::WorkflowMeta,
) {
    if let Ok(mut now) = reload_meta(state, project, slug) {
        now.worktree = prepared.worktree.clone();
        now.branch = prepared.branch.clone();
        let _ = state.backend.write_workflow_meta(project, slug, &now);
    }
}

/// [`reload_meta`] for a command whose checks ran against status `seen`: an
/// item that moved meanwhile is refused (`item-moved:`) rather than written
/// over, since those checks no longer hold.
fn fresh_meta(
    state: &GuiState,
    project: &str,
    slug: &str,
    seen: WorkflowStatus,
) -> Result<clash::domain::workflow::WorkflowMeta, String> {
    let meta = reload_meta(state, project, slug)?;
    if meta.status != seen {
        return Err(format!(
            "item-moved: the item moved from {} to {} while this was being set up — try again",
            seen, meta.status
        ));
    }
    Ok(meta)
}

/// Payload for `workflow-attention` events (sidebar badges + toasts).
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct WorkflowAttention {
    project: String,
    slug: String,
    title: String,
    status: WorkflowStatus,
    /// The status the item left — `reviewing` means a round just handed back.
    from: WorkflowStatus,
    /// The round that just finished, when `from` was `reviewing` — lets the
    /// toast state the verdict and what was published instead of a bare
    /// "decision needed".
    #[serde(skip_serializing_if = "Option::is_none")]
    review: Option<clash::domain::workflow::AgentReviewSummary>,
}

/// Every workflow item with what clash knows about it beyond its files:
/// its agent's liveness, PR stack, repositories, waves, PR freshness, Jev.
fn gather_workflow_items(app: &tauri::AppHandle) -> Result<Vec<WorkflowItem>, String> {
    let state = app.state::<GuiState>();
    let mut items = state.backend.load_workflow_items().map_err(e2s)?;

    // A dead agent session must not leave an item claiming "agent working"
    // forever: cross-reference against the last session list.
    let rows: Vec<(String, bool)> = state
        .previous
        .lock()
        .unwrap()
        .iter()
        .map(|s| (s.id.clone(), s.is_running))
        .collect();
    // An item records the id its agent was launched under, but a `/clear`, a
    // resume fork or a restart lists that session under another id. Compared
    // raw, a running agent read as gone and opening it resumed a second one.
    let registry = clash::infrastructure::hooks::registry::load();
    let resolve = |sid: &str| {
        let aliases = clash::infrastructure::hooks::registry::session_aliases(&registry, sid);
        clash::application::workflow::listed_row(&aliases, &rows).cloned()
    };
    let now = now_ms();
    for item in &mut items {
        clash::application::workflow::apply_session_facts(item, resolve, now);
        let (stacking, stack) = item_stack(&state, &item.meta);
        item.pr_stacking = stacking;
        item.team_missing = team_preset_missing(&item.meta.team);
        match stack {
            Ok(s) => item.pr_stack = s,
            Err(issue) => item.pr_stack_issue = Some(issue),
        }
        item.pr_names = clash::application::workflow::pr_names(&item.meta);
        let pr_refs = clash::application::waves::pr_refs(&item.meta);
        item.repos = item_repos_cached(&item.meta, &item.slug, Path::new(&item.path));
        item.waves = load_wave_plan(Path::new(&item.path)).map(|plan| {
            let mut board = clash::application::waves::wave_board(
                plan,
                &item.meta.waves,
                item.meta.status,
                &pr_refs,
                &clash::application::workflow::item_branch(&item.meta, &item.slug),
            );
            let trackers = state.config.get().trackers();
            for w in &mut board.waves {
                for key in &w.tickets {
                    if let Some(url) = trackers.link(key) {
                        w.ticket_urls.insert(key.clone(), url);
                    }
                }
            }
            board
        });
        {
            let key = (item.project.clone(), item.slug.clone());
            item.pr_checked_at = state
                .pr_checked
                .lock()
                .unwrap()
                .get(&key)
                .copied()
                .unwrap_or(0);
            item.pr_errors = state
                .pr_errors
                .lock()
                .unwrap()
                .get(&key)
                .cloned()
                .unwrap_or_default();
        }
        // From the cache only: the network is asked by `workflow_jev_advise`.
        item.jev = crate::jev::advice_for(&state, item);
    }
    fill_boards(&state, &mut items);
    clash::application::workflow_queue::fill_waiting(&mut items);
    Ok(items)
}

/// Each open item's cards on its agent's own task board, where that agent
/// has one — the last answer only: the board clock (`run_board_clock`) asks
/// the agent's CLI and runs its dispatcher, for the items named here as
/// still moving. An agent without a board costs nothing.
fn fill_boards(state: &GuiState, items: &mut [WorkflowItem]) {
    use clash::domain::entities::AgentKind;
    use clash::infrastructure::task_board::{self, Watch};
    let agents = state.agents();
    let mut live: Vec<Watch> = Vec::new();
    let mut keep: Vec<(AgentKind, String)> = Vec::new();
    for item in items.iter_mut() {
        if item.meta.status.is_terminal() || item.meta.agent.is_empty() {
            continue;
        }
        let agent = AgentKind::parse(&item.meta.agent);
        let Some(board) = clash::application::harness::of(agent).task_board() else {
            continue;
        };
        let bin = agents.bin(agent);
        if !crate::bin_available(&bin) {
            continue;
        }
        let tenant = item_key(&item.project, &item.slug);
        item.board = task_board::cards(agent, &bin, &tenant, false);
        keep.push((agent, tenant.clone()));
        // Kept fresh while something can still move it.
        let open = item.board.iter().any(|c| board.is_open(&c.status));
        if (item.meta.status.is_working() && item.agent_alive) || open {
            live.push(Watch { agent, bin, tenant });
        }
    }
    task_board::watch(live, &keep);
}

/// How often the board clock looks.
const BOARD_CLOCK: std::time::Duration = std::time::Duration::from_secs(10);

/// The board clock: without it a board's workers would start only when the
/// item list happens to be refreshed. One thread for the app's life; a pass
/// with nothing watched costs nothing.
pub(crate) fn run_board_clock(app: tauri::AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(BOARD_CLOCK);
        if clash::infrastructure::task_board::tick() {
            let _ = app.emit("workflows-changed", ());
        }
    });
}

/// List every workflow item, decorated with the agent-liveness cross-check,
/// and fire attention notifications for *external* transitions into
/// decision-needed states (the `AttentionLedger` suppresses clash's own
/// writes — see the mutating commands, which pre-seed it).
#[tauri::command]
pub(crate) async fn list_workflow_items(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
) -> Result<Vec<WorkflowItem>, String> {
    // Every item's files, the registry, git and the workspace walk: the
    // blocking pool, since the in-process daemon shares this runtime.
    let gather = app.clone();
    let items = tokio::task::spawn_blocking(move || gather_workflow_items(&gather))
        .await
        .map_err(e2s)??;

    let events = state.attention.lock().unwrap().observe(&items);
    let handbacks: Vec<(String, String, String)> = events
        .iter()
        .map(|ev| {
            (
                format!("{}/{}", ev.project, ev.slug),
                ev.title.clone(),
                ev.status.as_str().to_string(),
            )
        })
        .collect();
    if !events.is_empty() {
        let focused = app
            .get_webview_window("main")
            .and_then(|w| w.is_focused().ok())
            .unwrap_or(false);
        for ev in events {
            let review = (ev.from == WorkflowStatus::Reviewing)
                .then(|| {
                    items
                        .iter()
                        .find(|i| i.project == ev.project && i.slug == ev.slug)
                        .and_then(|i| i.last_agent_review.clone())
                })
                .flatten();
            let _ = app.emit(
                "workflow-attention",
                WorkflowAttention {
                    project: ev.project.clone(),
                    slug: ev.slug.clone(),
                    title: ev.title.clone(),
                    status: ev.status,
                    from: ev.from,
                    review,
                },
            );
            let what = if ev.from == WorkflowStatus::Reviewing {
                "review round finished — read the findings"
            } else {
                match ev.status {
                    WorkflowStatus::PlanReview => "plan ready for review",
                    WorkflowStatus::DiffReview => "changes ready for review",
                    WorkflowStatus::PrDraft => "draft PR awaiting validation",
                    WorkflowStatus::PrReady => "PR ready — merge or keep iterating",
                    _ => "needs your decision",
                }
            };
            let title = if ev.title.is_empty() {
                ev.slug.clone()
            } else {
                ev.title.clone()
            };
            if !focused
                && state
                    .notify_enabled
                    .load(std::sync::atomic::Ordering::Relaxed)
            {
                native_notify(&format!("clash · {}", title), what);
            }
            // Webhook announcement — the `workflows.notify_webhook` opt-in.
            // Deliberately NOT gated on window focus: a channel ping is team
            // visibility, and "posted only when your window was blurred"
            // makes the channel's record unexplainable. The ledger already
            // limits events to agent-driven transitions, never own clicks.
            {
                use clash::infrastructure::webhook::{self, WebhookKind};
                let cfg = state.config.get();
                if let Some(kind) = WebhookKind::parse(&cfg.workflows.notify_webhook) {
                    let url = match kind {
                        WebhookKind::Slack => cfg.chat.slack.webhook.clone(),
                        WebhookKind::Discord => cfg.chat.discord.webhook.clone(),
                    };
                    if !url.trim().is_empty() {
                        let pr_url = items
                            .iter()
                            .find(|i| i.project == ev.project && i.slug == ev.slug)
                            .and_then(|i| i.meta.pr.as_ref())
                            .map(|p| p.url.clone())
                            .filter(|u| !u.is_empty());
                        let text = format!(
                            "⧉ {} — {} · {}/{}{}",
                            title,
                            what,
                            ev.project,
                            ev.slug,
                            pr_url.map(|u| format!("\n{}", u)).unwrap_or_default()
                        );
                        // Fire-and-forget: a slow or dead webhook must never
                        // stall the session-list refresh it piggybacks on.
                        tauri::async_runtime::spawn_blocking(move || {
                            if let Err(e) = webhook::send(kind, &url, &text) {
                                tracing::warn!("notify webhook failed: {}", e);
                            }
                        });
                    }
                }
            }
        }
    }

    crate::keepers::observe_workflows(&app, &state, &items, &handbacks);
    sweep_done_worktrees(&app, &state, &items);
    *state.last_workflows.lock().unwrap() = items.clone();
    state
        .workflows_at
        .store(now_ms(), std::sync::atomic::Ordering::Relaxed);
    Ok(items)
}

/// Working directories of the sessions the last refresh saw running, for the
/// cleanup's "a session works in it" guard.
pub(crate) fn running_session_cwds(state: &GuiState) -> Vec<(String, String)> {
    state
        .previous
        .lock()
        .unwrap()
        .iter()
        .filter(|s| s.is_running)
        .filter_map(|s| {
            let cwd = s
                .cwd
                .clone()
                .filter(|c| !c.is_empty())
                .or_else(|| Some(s.project_path.clone()).filter(|p| !p.is_empty()))?;
            Some((s.name.clone().unwrap_or_else(|| s.id.clone()), cwd))
        })
        .collect()
}

/// However an item reaches `done` — the ✓ button, a move, its PR merging, an
/// agent — its worktrees are cleaned up: each one clean, pushed and unused is
/// removed (`infrastructure::worktree_cleanup`), the rest kept and said why;
/// branches stay. Run from the list refresh, once per item per process, off
/// the async pool, with the guards gathered once for the whole batch.
fn sweep_done_worktrees(app: &tauri::AppHandle, state: &GuiState, items: &[WorkflowItem]) {
    use clash::domain::workflow::WorkflowStatus;
    let now = std::time::Instant::now();
    let mut batch = Vec::new();
    {
        let mut seen = state.done_cleaned.lock().unwrap();
        for item in items {
            let key = format!("{}/{}", item.project, item.slug);
            if item.meta.status != WorkflowStatus::Done {
                seen.remove(&key);
                continue;
            }
            // None: never swept. Some(None): swept, nothing to wait for.
            // Some(Some(t)): kept for a session, checked again from `t`.
            let retry = match seen.get(&key) {
                None => false,
                Some(Some(t)) if *t <= now => true,
                Some(_) => continue,
            };
            seen.insert(key.clone(), None);
            let item_dir = state
                .backend
                .workflows_dir()
                .join(&item.project)
                .join(&item.slug);
            batch.push((key, retry, item.meta.clone(), item.slug.clone(), item_dir));
        }
    }
    if batch.is_empty() {
        return;
    }
    let workflows_root = state.backend.workflows_dir();
    let sessions = running_session_cwds(state);
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        use clash::infrastructure::worktree_cleanup as wc;
        let mut guards = None;
        for (key, retry, meta, slug, item_dir) in batch {
            let (pairs, _) = cleanup_list(&meta, &slug, &item_dir);
            if pairs.is_empty() {
                continue;
            }
            let guards =
                guards.get_or_insert_with(|| wc::guards(&workflows_root, sessions.clone()));
            let out = wc::run(&wc::scan_pairs(&pairs, guards), guards);
            if out.waiting {
                let again = std::time::Instant::now() + DONE_SWEEP_RETRY;
                let state = app.state::<GuiState>();
                state
                    .done_cleaned
                    .lock()
                    .unwrap()
                    .insert(key.clone(), Some(again));
            }
            // A retry speaks only when it removed something: the first sweep
            // already said what was kept and why.
            let quiet = if retry {
                out.removed.is_empty()
            } else {
                out.removed.is_empty() && out.kept.is_empty() && out.failed.is_empty()
            };
            if quiet {
                continue;
            }
            tracing::info!(
                "done item {key}: worktrees removed {:?}, kept {:?}, failed {:?}",
                out.removed,
                out.kept,
                out.failed
            );
            let _ = app.emit(
                "workflow-worktrees-cleaned",
                serde_json::json!({ "item": key, "title": meta.title, "outcome": out }),
            );
        }
    });
}

/// How long a done item's worktree kept for a running session waits before
/// it is checked again.
const DONE_SWEEP_RETRY: std::time::Duration = std::time::Duration::from_secs(60);

/// The folder "Clean up worktrees…" scans: the one given, else the workspace,
/// which must be a folder of repositories (`no-workspace:` otherwise, so the
/// dialog asks for one).
pub(crate) fn cleanup_root(
    state: &GuiState,
    root: Option<String>,
) -> Result<std::path::PathBuf, String> {
    if let Some(root) = root
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .map(std::path::PathBuf::from)
    {
        if !root.is_dir() {
            return Err(format!("Not a folder: {}", root.display()));
        }
        return Ok(root);
    }
    let root = state.config.get().workspace_root().ok_or_else(|| {
        "no-workspace: no workspace folder is set (Settings → Workflows)".to_string()
    })?;
    match clash::infrastructure::workspace::workspace_refusal(&root) {
        Some(why) => Err(format!("no-workspace: {why}")),
        None => Ok(root),
    }
}

/// What "Clean up worktrees…" would do: every worktree of every repository
/// under the root (git's own list, not folder names), with its verdict and size.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorktreeCleanupPreview {
    root: String,
    candidates: Vec<clash::infrastructure::worktree_cleanup::Candidate>,
}

#[tauri::command]
pub(crate) async fn worktree_cleanup_preview(
    state: State<'_, GuiState>,
    root: Option<String>,
) -> Result<WorktreeCleanupPreview, String> {
    let root = cleanup_root(&state, root)?;
    let workflows_root = state.backend.workflows_dir();
    let sessions = running_session_cwds(&state);
    tauri::async_runtime::spawn_blocking(move || {
        use clash::infrastructure::worktree_cleanup as wc;
        let guards = wc::guards(&workflows_root, sessions);
        WorktreeCleanupPreview {
            candidates: wc::scan(&root, &guards, true),
            root: root.to_string_lossy().into_owned(),
        }
    })
    .await
    .map_err(e2s)
}

/// Remove the picked worktrees. Each is re-checked first: one that stopped
/// being safe since the preview is kept and reported, never forced.
#[tauri::command]
pub(crate) async fn worktree_cleanup_run(
    state: State<'_, GuiState>,
    root: Option<String>,
    paths: Vec<String>,
) -> Result<clash::infrastructure::worktree_cleanup::Outcome, String> {
    let root = cleanup_root(&state, root)?;
    let workflows_root = state.backend.workflows_dir();
    let sessions = running_session_cwds(&state);
    tauri::async_runtime::spawn_blocking(move || {
        use clash::infrastructure::worktree_cleanup as wc;
        let guards = wc::guards(&workflows_root, sessions);
        let picked: Vec<_> = wc::scan(&root, &guards, false)
            .into_iter()
            .filter(|c| paths.contains(&c.path))
            .collect();
        wc::run(&picked, &guards)
    })
    .await
    .map_err(e2s)
}

/// Read `plan.md` or `review.md` (whitelisted by the port).
#[tauri::command]
pub(crate) fn get_workflow_doc(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    doc: String,
) -> Result<String, String> {
    state
        .backend
        .read_workflow_doc(&project, &slug, &doc)
        .map_err(e2s)
}

/// Read `annotations.json` verbatim (the raw threads, unanchored).
#[tauri::command]
pub(crate) fn get_workflow_annotations(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
) -> Result<AnnotationsFile, String> {
    state
        .backend
        .load_workflow_annotations(&project, &slug)
        .map_err(e2s)
}

/// The diff text for an item: a history snapshot when `iteration` is given,
/// otherwise the live diff of the item's worktree/repo against the merge-base
/// with its base branch (committed + uncommitted work).
///
/// The base is `meta.base` when recorded — a review-only item created from a PR
/// carries that PR's target branch, which is not necessarily the repo default —
/// and the origin default branch otherwise.
pub(crate) async fn workflow_diff_text(
    state: &GuiState,
    project: &str,
    slug: &str,
    iteration: Option<u32>,
) -> Result<String, String> {
    if let Some(iter) = iteration {
        return state
            .backend
            .read_workflow_history_diff(project, slug, iter)
            .map_err(e2s);
    }
    let meta = state
        .backend
        .load_workflow_meta(project, slug)
        .map_err(e2s)?;
    if clash::infrastructure::workspace::is_workspace_home(&meta.repo_path) {
        let item_dir = state.backend.workflows_dir().join(project).join(slug);
        return workspace_diff_text(&meta, slug, &item_dir).await;
    }
    // The item's diff lives in its own checkout: its worktree, or the repo
    // itself when the item works in place. Before either exists (a plan not
    // yet implemented) or in a directory git doesn't know, there is nothing
    // to diff — the main checkout's changes are not this item's.
    // A missing worktree stays an error: an empty diff would be frozen as
    // what the human reviewed.
    let dir = match meta.worktree.clone().filter(|w| !w.is_empty()) {
        Some(wt) => wt,
        None if meta.work_in_place
            && clash::infrastructure::git::is_repository(Path::new(&meta.repo_path)).await =>
        {
            meta.repo_path.clone()
        }
        None => return Ok(String::new()),
    };
    // Deleted outside git (a `rm -rf` of the worktrees folder): git would
    // only say ENOENT. The GUI answers this prefix with `wfWorktreeRecovery`.
    if !Path::new(&dir).is_dir() {
        return Err(format!("worktree-missing: {dir}"));
    }
    // A stacked PR's own change starts at its parent layer's head; measured
    // from the trunk it would include every layer below it.
    let stacked_base = match item_stack_base_for(state, &meta).await {
        Some(Ok(Some(b))) => Some(b.branch),
        _ => None,
    };
    let base = if !meta.base.trim().is_empty() {
        meta.base.clone()
    } else if let Some(parent) = stacked_base {
        parent
    } else {
        crate::origin_default_branch(&dir).await
    };
    clash::infrastructure::git::git_diff(
        Path::new(&dir),
        &clash::infrastructure::git::DiffBase::MergeBase(base),
    )
    .await
}

/// A workspace item's diff: every repository's worktree from its merge base,
/// its paths under the repository's name (`api/src/x.rs`), so the one diff
/// view, its comments and the iteration snapshots cover every repository.
/// The branch that stands for a repository is the most advanced one the item
/// owns there (`workspace::pick_worktree`). A repository whose diff fails
/// fails the whole: a partial diff would be frozen as what was reviewed.
async fn workspace_diff_text(
    meta: &clash::domain::workflow::WorkflowMeta,
    slug: &str,
    item_dir: &Path,
) -> Result<String, String> {
    let branch = clash::application::workflow::item_branch(meta, slug);
    let wave = |id: &String| clash::application::waves::wave_branch(&branch, id);
    let mut preferred: Vec<String> = meta.waves.scope.iter().rev().map(wave).collect();
    if let Some(Ok(plan)) = load_wave_plan(item_dir) {
        preferred.extend(plan.waves.iter().rev().map(|w| wave(&w.id)));
    }
    preferred.push(branch.clone());
    let mut repos = item_repos(meta, slug, item_dir);
    repos.sort_by(|a, b| a.name.cmp(&b.name));
    let mut out = String::new();
    for r in &repos {
        let Some(wt) = clash::application::workspace::pick_worktree(&r.worktrees, &preferred)
        else {
            continue;
        };
        if !Path::new(&wt.path).is_dir() {
            continue;
        }
        let base = match meta.base.trim() {
            "" => crate::origin_default_branch(&wt.path).await,
            b => b.to_string(),
        };
        let diff = clash::infrastructure::git::git_diff(
            Path::new(&wt.path),
            &clash::infrastructure::git::DiffBase::MergeBase(base),
        )
        .await
        .map_err(|e| format!("{}: {e}", r.name))?;
        out.push_str(&clash::application::diff::prefix_diff_paths(&diff, &r.name));
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
    }
    Ok(out)
}

/// Raw unified diff for the item (live or a history iteration).
#[tauri::command]
pub(crate) async fn get_workflow_diff(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    iteration: Option<u32>,
) -> Result<String, String> {
    workflow_diff_text(&state, &project, &slug, iteration).await
}

/// Raw unified diff of one of the item's **linked** PRs, fetched from the
/// forge (`gh pr diff --repo …`) — the linked repo has no local checkout, so
/// the forge is the only source. View-only by design: annotations anchor to
/// the item's own diff, never to a linked one.
#[tauri::command]
pub(crate) async fn get_linked_pr_diff(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    url: String,
) -> Result<String, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    if !meta.linked_prs.iter().any(|p| p.url == url) {
        return Err(format!("This item does not track the linked PR {}", url));
    }
    let (repo, number) = clash::application::forge_url::parse_pr_url(&url)
        .ok_or_else(|| format!("Not a GitHub PR URL: {}", url))?;
    let dir = pr_dir(&meta)?;
    let forge = state.forge_for_dir(&dir);
    tauri::async_runtime::spawn_blocking(move || {
        forge.change_diff(Path::new(&dir), number, Some(&repo))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(forge_err)
}

/// Annotations resolved against the current (or a snapshotted) diff — the
/// single anchor implementation lives in the core; the GUI just renders
/// `currentLine` / `orphaned`.
#[tauri::command]
pub(crate) async fn get_anchored_annotations(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    iteration: Option<u32>,
) -> Result<Vec<AnchoredAnnotation>, String> {
    let diff = workflow_diff_text(&state, &project, &slug, iteration).await?;
    let annotations = state
        .backend
        .load_workflow_annotations(&project, &slug)
        .map_err(e2s)?;
    Ok(anchor_annotations(
        &parse_file_diffs(&diff),
        &annotations.annotations,
    ))
}

/// Current workflows directory (absolute path) for the Settings field.
#[tauri::command]
pub(crate) fn get_workflows_dir(state: State<'_, GuiState>) -> String {
    state.backend.workflows_dir().to_string_lossy().into_owned()
}

/// Set (or reset) the workflows directory. An empty path resets to the
/// default. Persists to the shared `config.toml`, applies live to the
/// running backend, and re-points the watcher. Returns the effective path.
#[tauri::command]
pub(crate) fn set_workflows_dir(
    state: State<'_, GuiState>,
    app: tauri::AppHandle,
    path: String,
) -> Result<String, String> {
    let effective =
        crate::set_path_setting(&state, "paths.workflows_dir", &path, |c| c.workflows_dir())?;
    state.backend.set_workflows_dir(effective.clone());
    // Rebuild the single routed watcher so the new directory is watched.
    crate::rebuild_watcher(&app);
    Ok(effective.to_string_lossy().into_owned())
}

/// The workspace folder new items live in (`workflows.workspace_dir`), as
/// typed; empty when unset.
#[tauri::command]
pub(crate) fn get_workflow_workspace(state: State<'_, GuiState>) -> String {
    state
        .config
        .get()
        .workflows
        .workspace_dir
        .trim()
        .to_string()
}

/// Set (or, empty, reset) the workspace folder. It must already exist:
/// clash never creates it.
#[tauri::command]
pub(crate) fn set_workflow_workspace(
    state: State<'_, GuiState>,
    dir: String,
) -> Result<String, String> {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        state
            .config
            .reset_values(&["workflows.workspace_dir"])
            .map_err(|e| e.to_string())?;
    } else {
        let dir = clash::infrastructure::home::expand(trimmed);
        if let Some(why) = clash::infrastructure::workspace::workspace_refusal(&dir) {
            return Err(why);
        }
        state
            .config
            .set_json(&[(
                "workflows.workspace_dir",
                serde_json::Value::String(trimmed.to_string()),
            )])
            .map_err(|e| e.to_string())?;
    }
    Ok(state.config.get().workflows.workspace_dir)
}

/// The configured PR-creation skill, for the Settings field.
#[tauri::command]
pub(crate) fn get_workflow_pr_skill(state: State<'_, GuiState>) -> String {
    state.config.get().workflows.pr_skill.trim().to_string()
}

/// Set (or reset) the PR-creation skill workflow agents open PRs with.
/// Empty resets to the schema default (`hivebrite-engineering:github-pr`);
/// `none` disables it (repo conventions via `gh`). Persisted to the shared
/// `config.toml` and read live at the next agent launch; items can override
/// per item in their ⚙ Settings tab.
#[tauri::command]
pub(crate) fn set_workflow_pr_skill(
    state: State<'_, GuiState>,
    skill: String,
) -> Result<String, String> {
    let trimmed = skill.trim();
    if trimmed.is_empty() {
        state
            .config
            .reset_values(&["workflows.pr_skill"])
            .map_err(|e| e.to_string())?;
    } else {
        state
            .config
            .set_json(&[(
                "workflows.pr_skill",
                serde_json::Value::String(trimmed.to_string()),
            )])
            .map_err(|e| e.to_string())?;
    }
    Ok(state.config.get().workflows.pr_skill)
}

/// The configured forge override, for the Settings field.
#[tauri::command]
pub(crate) fn get_workflow_forge(state: State<'_, GuiState>) -> String {
    state.config.get().workflows.forge
}

/// Set the forge override: `auto` (detect from the origin remote), `github`,
/// or `none`. `auto` resets to the default. Persisted to the shared
/// `config.toml` and read live at the next forge operation (overrides never
/// consult the detection cache).
#[tauri::command]
pub(crate) fn set_workflow_forge(
    state: State<'_, GuiState>,
    forge: String,
) -> Result<String, String> {
    let value = forge.trim().to_ascii_lowercase();
    if !["auto", "github", "none"].contains(&value.as_str()) {
        return Err(format!("Unknown forge '{}'", forge));
    }
    if value == "auto" {
        state
            .config
            .reset_values(&["workflows.forge"])
            .map_err(|e| e.to_string())?;
    } else {
        state
            .config
            .set_json(&[("workflows.forge", serde_json::Value::String(value))])
            .map_err(|e| e.to_string())?;
    }
    Ok(state.config.get().workflows.forge)
}

/// The global PR stacking setting, for the Settings field.
#[tauri::command]
pub(crate) fn get_workflow_pr_stacking(state: State<'_, GuiState>) -> bool {
    state.config.get().workflows.pr_stacking
}

/// Turn PR stacking on or off globally (`workflows.pr_stacking` in the shared
/// `config.toml`); items with their own override keep it.
#[tauri::command]
pub(crate) fn set_workflow_pr_stacking(
    state: State<'_, GuiState>,
    enabled: bool,
) -> Result<bool, String> {
    state
        .config
        .set_json(&[("workflows.pr_stacking", serde_json::Value::Bool(enabled))])
        .map_err(|e| e.to_string())?;
    Ok(state.config.get().workflows.pr_stacking)
}

/// The item names a team preset that no longer exists.
fn team_preset_missing(id: &str) -> bool {
    !id.is_empty()
        && clash::infrastructure::teams::load(&clash::infrastructure::teams::root(), id).is_none()
}

/// Patch the per-item settings (the item ⚙ Settings tab). Every field is
/// optional: `Some` sets, `None` leaves the current value — one command for
/// the whole tab, so it grows without new commands per knob.
///
/// - `bare_session_names`: bare job names vs the title-prefixed default.
/// - `pr_skill`: per-item PR-skill override; empty inherits the global
///   setting, `none` disables for this item.
/// - `interaction_default`: `""`/`ask` | `interactive` | `autonomous` — how
///   this item's agent rounds run unless chosen at launch.
/// - `ticket`: the item's ticket (`PROJ-123`), in whichever tracker owns its
///   prefix; pre-fills and is remembered by the share dialog's Post-to-ticket.
///   Empty clears it.
/// - `description`: the item's free-form intent — the planning agent's
///   primary source. Editable so it can be refined before launching a plan.
/// - `agent_setting`: `claude` | `omp` | `hermes` | `ask`; empty inherits the global
///   `workflows.agent`.
/// - `work_in_place`: never create a worktree; refused once one exists,
///   since the recorded worktree is the item's checkout from then on.
/// - `pr_stacking`: `on` | `off`; empty inherits `workflows.pr_stacking`.
/// - `drive`: `guided` | `checks` | `auto`; empty follows `workflows.assist`.
/// - `after`: the items (`project/slug`) this one waits on; a loop is refused.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) fn set_workflow_item_settings(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    bare_session_names: Option<bool>,
    pr_skill: Option<String>,
    interaction_default: Option<String>,
    ticket: Option<String>,
    description: Option<String>,
    agent_setting: Option<String>,
    title: Option<String>,
    base: Option<String>,
    work_in_place: Option<bool>,
    pr_stacking: Option<String>,
    team: Option<String>,
    drive: Option<String>,
    after: Option<Vec<String>>,
) -> Result<clash::domain::workflow::WorkflowMeta, String> {
    // Checked against every item before this one is read: nothing is held
    // across the listing.
    let after = match after {
        Some(list) => {
            let nodes: Vec<_> = state
                .backend
                .load_workflow_items()
                .map_err(e2s)?
                .iter()
                .map(clash::application::workflow_queue::Node::of)
                .collect();
            Some(clash::application::workflow_queue::normalize_after(
                &item_key(&project, &slug),
                &list,
                &nodes,
            )?)
        }
        None => None,
    };
    let mut meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    if let Some(in_place) = work_in_place {
        if in_place != meta.work_in_place && meta.worktree.as_deref().is_some_and(|w| !w.is_empty())
        {
            return Err("This item already works in its own worktree".to_string());
        }
        meta.work_in_place = in_place;
    }
    if let Some(title) = title {
        meta.title = clash::application::workflow::normalize_item_title(&title)?;
    }
    if let Some(base) = base {
        meta.base = clash::application::workflow::normalize_diff_base(&base)?;
    }
    if let Some(bare) = bare_session_names {
        meta.bare_session_names = bare;
    }
    if let Some(skill) = pr_skill {
        let skill = skill.trim().to_string();
        if skill.chars().any(char::is_whitespace) {
            return Err(format!("Skill names contain no whitespace: '{}'", skill));
        }
        meta.pr_skill = skill;
    }
    if let Some(mode) = interaction_default {
        let mode = mode.trim().to_ascii_lowercase();
        if !["", "ask", "interactive", "autonomous"].contains(&mode.as_str()) {
            return Err(format!("Unknown interaction mode '{}'", mode));
        }
        meta.interaction_default = if mode == "ask" { String::new() } else { mode };
    }
    if let Some(ticket) = ticket {
        let ticket = ticket.trim().to_ascii_uppercase();
        if !ticket.is_empty() && !clash::application::trackers::valid_ticket_key(&ticket) {
            return Err(format!("Not a ticket key: '{}'", ticket));
        }
        meta.ticket = ticket;
    }
    if let Some(desc) = description {
        meta.description = desc.trim().to_string();
    }
    if let Some(agent) = agent_setting {
        let agent = agent.trim().to_ascii_lowercase();
        let known = ["", "ask"].contains(&agent.as_str())
            || clash::application::harness::ALL
                .iter()
                .any(|k| k.as_str() == agent);
        if !known {
            return Err(format!("Unknown agent '{}'", agent));
        }
        meta.agent_setting = agent;
    }
    if let Some(stacking) = pr_stacking {
        let stacking = stacking.trim().to_ascii_lowercase();
        if !["", "on", "off"].contains(&stacking.as_str()) {
            return Err(format!("Unknown PR stacking setting '{}'", stacking));
        }
        meta.pr_stacking = stacking;
    }
    if let Some(team) = team {
        let team = team.trim().to_ascii_lowercase();
        if team_preset_missing(&team) {
            return Err(format!("No team preset '{}'", team));
        }
        meta.team = team;
    }
    if let Some(drive) = drive {
        meta.drive = clash::application::workflow_queue::normalize_drive(&drive)?;
    }
    if let Some(after) = after {
        meta.after = after;
    }
    state
        .backend
        .write_workflow_meta(&project, &slug, &meta)
        .map_err(e2s)?;
    seed_local(&state, &project, &slug, meta.status);
    Ok(meta)
}

/// What a skills upgrade would touch across every installed agent CLI's
/// folder, computed fresh from disk. The frontend asks at boot: `needsDecision`
/// (an edit in any harness's copy) drives the popup, or the automatic
/// application when `general.skills_update` is not `ask`.
#[tauri::command]
pub(crate) fn get_skills_plan(
    state: State<'_, GuiState>,
) -> clash::infrastructure::skills::SkillsPlan {
    clash::infrastructure::skills::plan_folders(&skill_folders(&state))
}

/// Apply a skills-update decision (`all` | `untouched` | `keep`) to the
/// folders waiting for one, and stamp them, so the question only returns on
/// the next actual upgrade.
#[tauri::command]
pub(crate) fn apply_skills_decision(
    state: State<'_, GuiState>,
    mode: String,
) -> Result<clash::infrastructure::skills::SkillsReport, String> {
    let mode = clash::infrastructure::skills::ApplyMode::parse(&mode)
        .ok_or_else(|| format!("Unknown skills-update mode '{}'", mode))?;
    Ok(clash::infrastructure::skills::apply_decision_folders(
        &skill_folders(&state),
        mode,
    ))
}

/// The startup policy for changed skills, for the Settings field.
#[tauri::command]
pub(crate) fn get_skills_update_mode(state: State<'_, GuiState>) -> String {
    state.config.get().general.skills_update
}

/// Set the startup policy: `ask` shows the popup, the other three apply
/// silently. `ask` resets to the default.
#[tauri::command]
pub(crate) fn set_skills_update_mode(
    state: State<'_, GuiState>,
    mode: String,
) -> Result<String, String> {
    let value = mode.trim().to_ascii_lowercase();
    if !["ask", "all", "untouched", "keep"].contains(&value.as_str()) {
        return Err(format!("Unknown skills-update mode '{}'", mode));
    }
    if value == "ask" {
        state
            .config
            .reset_values(&["general.skills_update"])
            .map_err(|e| e.to_string())?;
    } else {
        state
            .config
            .set_json(&[("general.skills_update", serde_json::Value::String(value))])
            .map_err(|e| e.to_string())?;
    }
    Ok(state.config.get().general.skills_update)
}

// ── Write path ──────────────────────────────────────────────────────────

/// Record a status clash itself just wrote, so the watcher-triggered reload
/// never notifies the user about their own click.
fn seed_local(state: &GuiState, project: &str, slug: &str, status: WorkflowStatus) {
    state
        .attention
        .lock()
        .unwrap()
        .record_local_write(project, slug, status);
}

/// Enforced on every mutating annotation command; the frontend shows the
/// same lock as a banner.
fn ensure_annotations_unlocked(meta: &clash::domain::workflow::WorkflowMeta) -> Result<(), String> {
    if meta.status.annotations_locked() {
        Err("agent is working — annotations are locked until it finishes".to_string())
    } else {
        Ok(())
    }
}

/// Create a workflow item in `full` or `from-plan` mode (iteration 1; the mode
/// picks the initial status). `plan_file` seeds `plan.md` from a file on disk —
/// that is how both the "a markdown file" and the "a scratch note" plan sources
/// work (the frontend passes the note's absolute path); `plan` carries pasted
/// text. Review-only items go through [`create_workflow_review`], which has git
/// work to do first.
// Tauri command parameters map 1:1 onto the frontend's named invoke args —
// same reasoning as `start_workflow_agent`.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) fn create_workflow_item(
    state: State<'_, GuiState>,
    project: String,
    title: String,
    repo_path: String,
    mode: Option<WorkflowMode>,
    plan: Option<String>,
    plan_file: Option<String>,
    description: Option<String>,
) -> Result<WorkflowItem, String> {
    let mode = mode.unwrap_or_default();
    if mode.is_review_only() {
        return Err("review-only items are created by create_workflow_review".to_string());
    }
    let repo_path = new_item_home(&state, &repo_path)?;
    let plan = read_plan_seed(plan, plan_file)?;
    if mode == WorkflowMode::FromPlan && plan.trim().is_empty() {
        return Err("A from-plan item needs a plan — the supplied plan is empty".to_string());
    }
    let item = state
        .backend
        .create_workflow_item(&clash::domain::workflow::NewWorkflowItem {
            project,
            title,
            repo_path,
            mode,
            plan,
            description: description.unwrap_or_default(),
            ..Default::default()
        })
        .map_err(e2s)?;
    seed_local(&state, &item.project, &item.slug, item.meta.status);
    Ok(item)
}

/// Where a new item lives: the repository given, or with none the workspace,
/// where the ticket and the plan decide which repositories change.
fn new_item_home(state: &GuiState, repo_path: &str) -> Result<String, String> {
    Ok(match repo_path.trim() {
        "" => {
            let ws = state
                .config
                .get()
                .workflows
                .workspace_dir
                .trim()
                .to_string();
            if ws.is_empty() {
                return Err("no-workspace: choose the folder that holds your repositories".into());
            }
            let dir = clash::infrastructure::home::expand(&ws);
            if let Some(why) = clash::infrastructure::workspace::workspace_refusal(&dir) {
                return Err(format!("no-workspace: {why}"));
            }
            dir.to_string_lossy().into_owned()
        }
        p => p.to_string(),
    })
}

/// One item of a swarm, as the dialog sends it.
#[derive(serde::Deserialize)]
pub(crate) struct SwarmPartInput {
    title: String,
    #[serde(default)]
    description: String,
}

/// Create a swarm: one item per part, and a last item that waits on all of
/// them (docs/workflows.md → *Queue, dependencies and swarms*). Everything is
/// checked before the first item is made; a creation that fails halfway
/// names the items already there.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) fn create_workflow_swarm(
    state: State<'_, GuiState>,
    project: String,
    repo_path: String,
    goal: String,
    brief: Option<String>,
    parts: Vec<SwarmPartInput>,
    last: Option<SwarmPartInput>,
    drive: Option<String>,
    agent_setting: Option<String>,
) -> Result<Vec<WorkflowItem>, String> {
    use clash::application::workflow_queue as queue;
    let part = |p: SwarmPartInput| queue::SwarmPart {
        title: p.title,
        description: p.description,
    };
    let spec = queue::check_swarm(&queue::SwarmSpec {
        goal,
        brief: brief.unwrap_or_default(),
        parts: parts.into_iter().map(part).collect(),
        last: last.map(part),
    })?;
    let drive = queue::normalize_drive(drive.as_deref().unwrap_or("auto"))?;
    let agent = agent_setting
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !["", "ask"].contains(&agent.as_str())
        && !clash::application::harness::ALL
            .iter()
            .any(|k| k.as_str() == agent)
    {
        return Err(format!("Unknown agent '{agent}'"));
    }
    let repo_path = new_item_home(&state, &repo_path)?;

    // Two passes: every item first, none of them driving itself, then the
    // drive — a swarm that fails halfway leaves nothing running on its own.
    let mut made: Vec<WorkflowItem> = Vec::new();
    let named = |made: &[WorkflowItem]| {
        let names: Vec<&str> = made.iter().map(|i| i.meta.title.as_str()).collect();
        if names.is_empty() {
            String::new()
        } else {
            format!(" — already created: {}", names.join(", "))
        }
    };
    let create =
        |made: &mut Vec<WorkflowItem>, title: &str, description: String, after: Vec<String>| {
            let mut item = state
                .backend
                .create_workflow_item(&clash::domain::workflow::NewWorkflowItem {
                    project: project.clone(),
                    title: title.to_string(),
                    repo_path: repo_path.clone(),
                    description,
                    ..Default::default()
                })
                .map_err(|e| format!("{e}{}", named(made)))?;
            item.meta.swarm = spec.goal.clone();
            item.meta.agent_setting = agent.clone();
            item.meta.after = after;
            let wrote = state
                .backend
                .write_workflow_meta(&item.project, &item.slug, &item.meta);
            seed_local(&state, &item.project, &item.slug, item.meta.status);
            made.push(item);
            wrote.map_err(|e| format!("{e}{}", named(made)))
        };
    for (i, p) in spec.parts.iter().enumerate() {
        create(
            &mut made,
            &p.title,
            queue::part_description(&spec, i),
            Vec::new(),
        )?;
    }
    if let Some(last) = &spec.last {
        let parts: Vec<(String, String)> = made
            .iter()
            .map(|i| (i.meta.title.clone(), i.path.clone()))
            .collect();
        let after = made.iter().map(|i| item_key(&i.project, &i.slug)).collect();
        create(
            &mut made,
            &last.title,
            queue::last_description(&spec, &parts),
            after,
        )?;
    }
    for item in made.iter_mut() {
        item.meta.drive = drive.clone();
        state
            .backend
            .write_workflow_meta(&item.project, &item.slug, &item.meta)
            .map_err(|e| {
                format!("{e} — every item was created; set how each one moves in its Settings")
            })?;
    }
    Ok(made)
}

/// Resolve the plan seed: a file's content when `plan_file` is given, else the
/// pasted text, else empty. Reading happens here rather than in the frontend so
/// no generic read-any-file command has to be exposed to the webview.
fn read_plan_seed(plan: Option<String>, plan_file: Option<String>) -> Result<String, String> {
    let Some(path) = plan_file
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
    else {
        return Ok(plan.unwrap_or_default());
    };
    let path = clash::infrastructure::home::expand(&path);
    std::fs::read_to_string(&path).map_err(|e| format!("Cannot read {}: {}", path.display(), e))
}

/// Create a review-only item over code that already exists: a PR (by URL or
/// number) or a local branch. Resolves the PR through `gh`, materializes a
/// checkout of the branch, and lands the item straight in `diff-review` — no
/// planning, no implementation phase, just the review loop.
///
/// The checkout is done *before* creating the item so a failure (missing branch,
/// gh unavailable, dirty worktree) surfaces as "couldn't start the review"
/// instead of leaving a half-usable item on disk.
#[tauri::command]
pub(crate) async fn create_workflow_review(
    state: State<'_, GuiState>,
    project: String,
    repo_path: String,
    pr: Option<String>,
    branch: Option<String>,
    title: Option<String>,
) -> Result<WorkflowItem, String> {
    let repo = clash::infrastructure::home::expand(repo_path.trim());
    if !repo.is_dir() {
        return Err(format!("Not a directory: {}", repo.display()));
    }
    let pr_selector = pr.map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
    let branch = branch
        .map(|b| b.trim().to_string())
        .filter(|b| !b.is_empty());

    // Resolve the source into (branch, base, pr block, fallback title).
    let (head, base, pr_block, pr_title) = match pr_selector {
        Some(selector) => {
            // A PR *number* is only meaningful against a repo. Parse the URL for
            // its `owner/repo` and pass that to gh explicitly — dropping it and
            // resolving the bare number in `repo` would hit a different PR (or
            // none) whenever the link came from another repository.
            let (selector, pr_repo) = match clash::application::forge_url::parse_pr_url(&selector) {
                Some((slug, number)) => (number.to_string(), Some(slug)),
                None if selector.chars().all(|c| c.is_ascii_digit()) => (selector, None),
                None => return Err(format!("Not a GitHub PR URL or number: {}", selector)),
            };
            // The review checkout fetches `refs/pull/<n>/head` from *this* repo's
            // origin, so a PR from elsewhere can't be materialized here — say so
            // instead of fetching an unrelated PR that happens to share the number.
            if let (Some(pr_repo), Some(local)) = (
                pr_repo.as_deref(),
                clash::infrastructure::git::review::origin_repo_slug(&repo).await,
            ) {
                if !pr_repo.eq_ignore_ascii_case(&local) {
                    return Err(format!(
                        "That PR is in {} but the selected repository is {} ({}). \
                         Pick the {} repository, or paste a PR from {}.",
                        pr_repo,
                        local,
                        repo.display(),
                        pr_repo,
                        local
                    ));
                }
            }
            let dir = repo.clone();
            let sel = selector.clone();
            let scope = pr_repo.clone();
            let forge = state.forge_for_dir(&repo.to_string_lossy());
            let view = tauri::async_runtime::spawn_blocking(move || {
                forge.view(&dir, &sel, scope.as_deref())
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(forge_err)?;
            if view.head_ref.is_empty() {
                return Err(format!(
                    "the forge did not report a head branch for PR {}",
                    selector
                ));
            }
            let block = clash::domain::workflow::WorkflowPr {
                url: view.url.clone(),
                number: view.number,
                draft: view.draft,
                state: view.state.as_str().to_string(),
                last_checked_at: now_ms(),
                health: view.health.clone(),
                ..Default::default()
            };
            (
                view.head_ref.clone(),
                view.base_ref.clone(),
                Some(block),
                view.title.clone(),
            )
        }
        None => {
            let head = branch.ok_or_else(|| "No PR or branch to review".to_string())?;
            let base = crate::origin_default_branch(&repo.to_string_lossy()).await;
            (head, base, None, String::new())
        }
    };

    let worktree = clash::infrastructure::git::review::checkout_for_review(
        &repo,
        &head,
        pr_block.as_ref().map(|p| p.number),
    )
    .await?;

    let title = title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .or_else(|| (!pr_title.is_empty()).then_some(pr_title))
        .unwrap_or_else(|| head.clone());

    let item = state
        .backend
        .create_workflow_item(&clash::domain::workflow::NewWorkflowItem {
            project,
            title,
            repo_path: repo.to_string_lossy().into_owned(),
            mode: WorkflowMode::ReviewOnly,
            branch: head,
            base,
            worktree: Some(worktree),
            pr: pr_block,
            ..Default::default()
        })
        .map_err(e2s)?;
    seed_local(&state, &item.project, &item.slug, item.meta.status);
    let mut item = item;
    item.pr_names = clash::application::workflow::pr_names(&item.meta);
    Ok(item)
}

/// One local repository and the `owner/repo` its origin points at.
#[derive(serde::Serialize)]
pub(crate) struct RepoOrigin {
    path: String,
    origin: String,
}

/// The origin `owner/repo` of each candidate checkout — what lets "Explain a
/// PR…" find the repository a pasted URL belongs to instead of asking. A path
/// that is not a repository, or has no recognizable origin, is left out.
#[tauri::command]
pub(crate) async fn repo_origin_slugs(paths: Vec<String>) -> Vec<RepoOrigin> {
    let mut out = Vec::new();
    for path in paths {
        let dir = clash::infrastructure::home::expand(path.trim());
        if !dir.is_dir() {
            continue;
        }
        if let Some(origin) = clash::infrastructure::git::review::origin_repo_slug(&dir).await {
            out.push(RepoOrigin { path, origin });
        }
    }
    out
}

/// Local branches of a repo, newest first — the picker for "review a branch".
#[tauri::command]
pub(crate) async fn list_repo_branches(
    repo_path: String,
) -> Result<Vec<clash::infrastructure::git::review::LocalBranch>, String> {
    clash::infrastructure::git::review::list_local_branches(&clash::infrastructure::home::expand(
        repo_path.trim(),
    ))
    .await
}

/// Human-initiated status transition, validated against the transition
/// table. Carries no note: **every** change request goes through
/// [`workflow_request_changes`], which snapshots the iteration before the
/// note lands — a bare note-append here once let plan revisions bypass the
/// snapshot flow and leave no trace in history.
#[tauri::command]
pub(crate) fn update_workflow_status(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    status: WorkflowStatus,
) -> Result<clash::domain::workflow::WorkflowMeta, String> {
    let mut meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    if !meta.status.can_transition_to(status) {
        return Err(format!(
            "cannot transition from {} to {}",
            meta.status, status
        ));
    }
    meta.status = status;
    state
        .backend
        .write_workflow_meta(&project, &slug, &meta)
        .map_err(e2s)?;
    seed_local(&state, &project, &slug, status);
    Ok(meta)
}

/// Move an item to another stage — back, forward, or anywhere the human
/// picks ([`WorkflowStatus::move_targets`]).
///
/// Deliberately not `update_workflow_status`: that command validates against
/// the forward transition table, which is why going back only ever existed
/// where somebody had hardcoded a button for it. This one validates against
/// [`WorkflowStatus::rewind_targets`] — the parked stages behind the item, in
/// its own entry mode — so "back to plan review from a PR" is one move
/// instead of an impossibility.
///
/// From a working status (`planning` / `implementing` / `reviewing`) it
/// takes [`WorkflowStatus::stop_targets`] instead — forward to the stage the
/// round hands back to, or anywhere behind it. The agent owns the item's files
/// while it works, so the GUI stops it before calling this (`wfMoveBack`).
#[tauri::command]
pub(crate) fn rewind_workflow_item(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    status: WorkflowStatus,
) -> Result<clash::domain::workflow::WorkflowMeta, String> {
    let mut meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    // The agent stopped for this move may have handed back on its way out.
    if meta.status == status {
        return Ok(meta);
    }
    let allowed = meta.status.move_targets(
        meta.mode,
        &meta.phase,
        meta.review.as_ref().map(|r| r.return_status),
    );
    if !allowed.contains(&status) {
        return Err(format!(
            "cannot move this item to {} from {}",
            status, meta.status
        ));
    }
    // Back at the plan, the round's waves no longer stand: they are started
    // again from the plan's approval. Their start commits are kept.
    if matches!(
        status,
        WorkflowStatus::Draft | WorkflowStatus::Planning | WorkflowStatus::PlanReview
    ) {
        meta.waves.scope.clear();
    }
    // A move by hand takes the wheel: the item stops driving itself, or the
    // dispatcher would undo the move on the next refresh.
    if meta.drive == "auto" {
        meta.drive = "guided".to_string();
    }
    meta.status = status;
    state
        .backend
        .write_workflow_meta(&project, &slug, &meta)
        .map_err(e2s)?;
    seed_local(&state, &project, &slug, status);
    Ok(meta)
}

/// Upsert an annotation (by id; empty id = new). The backend owns hashing:
/// `line_content_hash` is always recomputed from `line_content` here, so
/// there is exactly one hash implementation (FNV-1a in the core).
#[tauri::command]
pub(crate) fn save_workflow_annotation(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    mut annotation: clash::domain::workflow::Annotation,
) -> Result<AnnotationsFile, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    ensure_annotations_unlocked(&meta)?;

    let now = now_ms();
    if annotation.id.trim().is_empty() {
        annotation.id = format!("a-{}", uuid::Uuid::now_v7());
        annotation.created_at = now;
        if annotation.iteration == 0 {
            annotation.iteration = meta.iteration;
        }
    }
    annotation.updated_at = now;
    if annotation.author.is_empty() {
        annotation.author = "user".to_string();
    }
    annotation.line_content_hash =
        clash::application::workflow::line_hash(&annotation.line_content);

    let mut file = state
        .backend
        .load_workflow_annotations(&project, &slug)
        .map_err(e2s)?;
    match file.annotations.iter_mut().find(|a| a.id == annotation.id) {
        Some(existing) => {
            // Preserve creation metadata on edits.
            annotation.created_at = existing.created_at;
            *existing = annotation;
        }
        None => file.annotations.push(annotation),
    }
    state
        .backend
        .write_workflow_annotations(&project, &slug, &file)
        .map_err(e2s)?;
    Ok(file)
}

/// Change one annotation's resolution state (open / addressed / wontfix).
#[tauri::command]
pub(crate) fn set_workflow_annotation_status(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    id: String,
    status: clash::domain::workflow::AnnotationStatus,
) -> Result<AnnotationsFile, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    ensure_annotations_unlocked(&meta)?;
    let mut file = state
        .backend
        .load_workflow_annotations(&project, &slug)
        .map_err(e2s)?;
    let ann = file
        .annotations
        .iter_mut()
        .find(|a| a.id == id)
        .ok_or_else(|| format!("No annotation '{}'", id))?;
    ann.status = status;
    ann.updated_at = now_ms();
    state
        .backend
        .write_workflow_annotations(&project, &slug, &file)
        .map_err(e2s)?;
    Ok(file)
}

/// Delete an annotation thread.
#[tauri::command]
pub(crate) fn delete_workflow_annotation(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    id: String,
) -> Result<AnnotationsFile, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    ensure_annotations_unlocked(&meta)?;
    let mut file = state
        .backend
        .load_workflow_annotations(&project, &slug)
        .map_err(e2s)?;
    let before = file.annotations.len();
    file.annotations.retain(|a| a.id != id);
    if file.annotations.len() == before {
        return Err(format!("No annotation '{}'", id));
    }
    state
        .backend
        .write_workflow_annotations(&project, &slug, &file)
        .map_err(e2s)?;
    Ok(file)
}

/// The diff-review "request changes" flow, ordered for crash-safety
/// (review C2): park the comments the human excluded, snapshot the current
/// diff + annotations into `history/{iteration:03}/`, append the note +
/// open-annotation digest to review.md, then ONE meta write carrying both
/// `iteration+1` and status `changes-requested`. Any failure before the meta
/// write aborts cleanly; a retry overwrites the orphaned snapshot.
///
/// `park` holds annotation ids the composer excluded from this round: they
/// flip to `parked` (kept, but no longer `open`, so the agent contract —
/// address every open annotation — skips them without any skill change).
/// Parking happens *before* the snapshot so `history/<NNN>/annotations.json`
/// records the round exactly as it was sent.
#[tauri::command]
pub(crate) async fn workflow_request_changes(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    note: Option<String>,
    park: Option<Vec<String>>,
    applied_keys: Option<Vec<String>>,
) -> Result<clash::domain::workflow::WorkflowMeta, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    if !meta
        .status
        .can_transition_to(WorkflowStatus::ChangesRequested)
    {
        return Err(format!(
            "cannot request changes from status {}",
            meta.status
        ));
    }

    // The snapshot is this iteration's only record — freezing an empty
    // `diff.patch` because `git diff` failed would silently erase what the
    // human reviewed. Only a plan-parked item tolerates it: there may be no
    // diffable worktree yet, and the plan (snapshotted below) is the artifact.
    let diff = match workflow_diff_text(&state, &project, &slug, None).await {
        Ok(d) => d,
        Err(_) if meta.status == WorkflowStatus::PlanReview => String::new(),
        Err(e) => return Err(format!("cannot freeze this iteration's diff: {}", e)),
    };
    let mut meta = fresh_meta(&state, &project, &slug, meta.status)?;
    // Parked only once the round is certain: a refused request must not
    // leave comments the agent contract skips.
    let park = park.unwrap_or_default();
    if !park.is_empty() {
        let mut file = state
            .backend
            .load_workflow_annotations(&project, &slug)
            .map_err(e2s)?;
        let mut changed = false;
        for ann in file.annotations.iter_mut() {
            if ann.status == clash::domain::workflow::AnnotationStatus::Open
                && park.iter().any(|id| id == &ann.id)
            {
                ann.status = clash::domain::workflow::AnnotationStatus::Parked;
                ann.updated_at = now_ms();
                changed = true;
            }
        }
        if changed {
            state
                .backend
                .write_workflow_annotations(&project, &slug, &file)
                .map_err(e2s)?;
        }
    }
    let snapped = state
        .backend
        .snapshot_workflow_iteration(&project, &slug, &diff)
        .map_err(e2s)?;
    // Close this iteration's version before the bump: the plan as it stands
    // now is what the round was requested against, and the executor's rewrite
    // will land in the *next* iteration's version. Without this, a round whose
    // plan clash never happened to read would leave no "before".
    let _ = state.backend.record_workflow_plan_version(&project, &slug);

    let open: Vec<clash::domain::workflow::Annotation> = state
        .backend
        .load_workflow_annotations(&project, &slug)
        .map_err(e2s)?
        .annotations
        .into_iter()
        .filter(|a| a.status == clash::domain::workflow::AnnotationStatus::Open)
        .collect();
    // Answered decisions ride along, so the round reads them with the note.
    let (decisions, decision_ids) = clash::application::decisions::change_request_section(
        &state
            .backend
            .load_workflow_decisions(&project, &slug)
            .unwrap_or_default(),
    );
    let note = note.as_deref().unwrap_or("").trim_end();
    let note = match (note.is_empty(), decisions.is_empty()) {
        (_, true) => note.to_string(),
        (true, false) => decisions,
        (false, false) => format!("{}\n\n{}", note, decisions),
    };
    state
        .backend
        .append_workflow_review_iteration(&project, &slug, snapped, &note, &open)
        .map_err(e2s)?;

    meta.iteration = snapped + 1;
    // Every change round hands the latest review round to the executor — its
    // contract has it read `agent-review.md` as input — so that round is now
    // applied, whether the note repeated its findings or not. Recording its
    // identity is what lets the UI stop offering "apply this review" once it
    // has been applied, instead of nagging forever. Read from the file rather
    // than from a counter: the file is what the executor will read.
    if let Some(latest) = clash::application::workflow::latest_agent_review(
        &state
            .backend
            .read_workflow_doc(
                &project,
                &slug,
                clash::infrastructure::fs::workflows::AGENT_REVIEW_FILE,
            )
            .unwrap_or_default(),
    ) {
        meta.applied_review_key =
            clash::application::workflow::review_round_key(&latest.target, latest.round);
        let latest_key = meta.applied_review_key.clone();
        clash::application::workflow_run::stamp_applied_keys(&mut meta, &[latest_key]);
    }
    // A check run's combined apply carries several rounds; it is complete
    // once these keys are stamped, in this same meta write.
    clash::application::workflow_run::stamp_applied_keys(
        &mut meta,
        &applied_keys.unwrap_or_default(),
    );
    // Which phase the round this just queued must run in — decided here,
    // from the stage the request was made at, because that is the only place
    // that still knows. `changes-requested` does not say which artifact the
    // note is about, so the launch button would otherwise have to guess, and
    // guessing `revise` on a code round rewrites the plan.
    meta.phase = clash::application::workflow::change_round_phase(meta.status).to_string();
    meta.status = WorkflowStatus::ChangesRequested;
    state
        .backend
        .write_workflow_meta(&project, &slug, &meta)
        .map_err(e2s)?;
    seed_local(&state, &project, &slug, WorkflowStatus::ChangesRequested);
    stamp_decisions(&state, &project, &slug, &decision_ids, meta.iteration);
    Ok(meta)
}

/// The text of one plan revision, or the live file when `n` is `None`.
fn plan_version_text(
    state: &State<'_, GuiState>,
    project: &str,
    slug: &str,
    n: Option<u32>,
) -> Result<Option<String>, String> {
    match n {
        Some(n) => state
            .backend
            .read_workflow_plan_version(project, slug, n)
            .map_err(e2s),
        None => state
            .backend
            .read_workflow_doc(
                project,
                slug,
                clash::infrastructure::fs::workflows::PLAN_FILE,
            )
            .map(Some)
            .map_err(e2s),
    }
}

/// Every recorded revision of `plan.md`, newest flagged `current`.
///
/// Records the live file first: this is the read path the Plan tab uses, so
/// anything written since the last look — an agent's revision, a hand-edit
/// through the Edit button — becomes a revision here rather than silently
/// replacing the newest one.
#[tauri::command]
pub(crate) fn list_workflow_plan_versions(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
) -> Result<Vec<clash::domain::workflow::PlanVersion>, String> {
    let _ = state.backend.record_workflow_plan_version(&project, &slug);
    let revisions = state
        .backend
        .list_workflow_plan_versions(&project, &slug)
        .map_err(e2s)?;
    let mut sized: Vec<(clash::domain::workflow::PlanRevision, usize)> = Vec::new();
    for r in revisions {
        let lines = state
            .backend
            .read_workflow_plan_version(&project, &slug, r.n)
            .map_err(e2s)?
            .map_or(0, |t| t.lines().count());
        sized.push((r, lines));
    }
    Ok(clash::application::workflow::plan_version_list(&sized))
}

/// Unified diff between two plan revisions. `from`/`to` are revision numbers;
/// a `None` `to` means the live `plan.md`. Empty string when a requested
/// revision is missing — the caller renders that as "nothing recorded", not an
/// error.
///
/// One command for every plan comparison on purpose: "what did this round
/// change" and "what changed between v1 and v4" are the same question with
/// different arguments, and two commands would have been two answers.
#[tauri::command]
pub(crate) fn get_workflow_plan_diff(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    from: u32,
    to: Option<u32>,
) -> Result<String, String> {
    let Some(old) = plan_version_text(&state, &project, &slug, Some(from))? else {
        return Ok(String::new());
    };
    let Some(new) = plan_version_text(&state, &project, &slug, to)? else {
        return Ok(String::new());
    };
    let label = |n: Option<u32>| match n {
        Some(n) => format!("plan.md (v{})", n),
        None => "plan.md (current)".to_string(),
    };
    Ok(clash::application::diff::unified_diff(
        &old,
        &new,
        &label(Some(from)),
        &label(to),
    ))
}

/// Everything the Timeline view needs beyond the item DTO: the parsed
/// change-round notes from `review.md`, every agent review round from
/// `agent-review.md`, and which history snapshots carry a frozen plan. The
/// merge/ordering into cards is the frontend's pure `wf-timeline.js` model.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkflowTimeline {
    iterations: Vec<clash::domain::workflow::ReviewIterationNote>,
    reviews: Vec<clash::domain::workflow::AgentReviewSummary>,
    history: Vec<u32>,
    plan_snapshots: Vec<u32>,
}

/// The item's full revision record, for the Timeline sub-view.
#[tauri::command]
pub(crate) fn get_workflow_timeline(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
) -> Result<WorkflowTimeline, String> {
    let review_md = state
        .backend
        .read_workflow_doc(
            &project,
            &slug,
            clash::infrastructure::fs::workflows::REVIEW_FILE,
        )
        .map_err(e2s)?;
    let agent_md = state
        .backend
        .read_workflow_doc(
            &project,
            &slug,
            clash::infrastructure::fs::workflows::AGENT_REVIEW_FILE,
        )
        .map_err(e2s)?;
    let history = state
        .backend
        .list_workflow_history(&project, &slug)
        .map_err(e2s)?;
    let plan_snapshots = history
        .iter()
        .copied()
        .filter(|&it| {
            state
                .backend
                .read_workflow_history_plan(&project, &slug, it)
                .ok()
                .flatten()
                .is_some()
        })
        .collect();
    Ok(WorkflowTimeline {
        iterations: clash::application::workflow::parse_review_iterations(&review_md),
        reviews: clash::application::workflow::all_agent_reviews(&agent_md),
        history,
        plan_snapshots,
    })
}

/// Full text of the plan as frozen at `iteration` — the Timeline's
/// One recorded plan revision's text, for the Plan tab's version reader.
#[tauri::command]
pub(crate) fn get_workflow_plan_version(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    n: u32,
) -> Result<String, String> {
    Ok(state
        .backend
        .read_workflow_plan_version(&project, &slug, n)
        .map_err(e2s)?
        .unwrap_or_default())
}

/// `(repository, worktree or branch)`.
type RepoPath = (String, String);

/// What removing an item may clean up: `(repo, worktree)` and
/// `(repo, branch)` pairs. A one-repo item has at most one of each
/// (`cleanup_targets`); a workspace item has those of every repository it
/// touches, never a trunk or the base.
fn cleanup_list(
    meta: &clash::domain::workflow::WorkflowMeta,
    slug: &str,
    item_dir: &Path,
) -> (Vec<RepoPath>, Vec<RepoPath>) {
    let repos = item_repos(meta, slug, item_dir);
    if repos.is_empty() {
        let t = clash::application::workflow::cleanup_targets(meta);
        let repo = meta.repo_path.clone();
        return (
            t.worktree.map(|w| (repo.clone(), w)).into_iter().collect(),
            t.branch.map(|b| (repo, b)).into_iter().collect(),
        );
    }
    let protected = ["main", "master", "develop", "trunk", meta.base.trim()];
    let mut worktrees = Vec::new();
    let mut branches = Vec::new();
    for r in repos {
        for w in &r.worktrees {
            worktrees.push((r.path.clone(), w.path.clone()));
        }
        for b in r
            .branches
            .iter()
            .filter(|b| !protected.contains(&b.as_str()))
        {
            branches.push((r.path.clone(), b.clone()));
        }
    }
    (worktrees, branches)
}

/// [`cleanup_list`] minus what another open item owns, with a line for each
/// thing kept: a shared branch name must not cost that item its work.
fn cleanup_list_owned(
    state: &GuiState,
    project: &str,
    slug: &str,
    meta: &clash::domain::workflow::WorkflowMeta,
    item_dir: &Path,
) -> (Vec<RepoPath>, Vec<RepoPath>, Vec<String>) {
    use clash::application::worktree_cleanup::owner_besides;
    let (worktrees, branches) = cleanup_list(meta, slug, item_dir);
    let items =
        clash::infrastructure::worktree_cleanup::item_guards(&state.backend.workflows_dir());
    let me = format!("{project}/{slug}");
    let mut kept = Vec::new();
    let worktrees = worktrees
        .into_iter()
        .filter(|(_, wt)| {
            let path = clash::infrastructure::worktree_cleanup::resolved(wt);
            match owner_besides(&items, &me, None, &path) {
                Some(owner) => {
                    kept.push(format!("worktree {wt} kept: {owner} uses it"));
                    false
                }
                None => true,
            }
        })
        .collect();
    let branches = branches
        .into_iter()
        .filter(|(_, b)| match owner_besides(&items, &me, Some(b), "") {
            Some(owner) => {
                kept.push(format!("branch {b} kept: {owner} uses it"));
                false
            }
            None => true,
        })
        .collect();
    (worktrees, branches, kept)
}

/// One worktree removal would delete, with how many uncommitted paths it
/// holds.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorktreePreview {
    path: String,
    dirty: Option<usize>,
}

/// One local branch removal would delete, with how many of its commits no
/// remote has.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BranchPreview {
    repo: String,
    name: String,
    local_only: u64,
}

/// What removing an item would clean up, read before asking.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CleanupPreview {
    worktrees: Vec<WorktreePreview>,
    branches: Vec<BranchPreview>,
}

#[tauri::command]
pub(crate) async fn workflow_cleanup_preview(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
) -> Result<CleanupPreview, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    let item_dir = state.backend.workflows_dir().join(&project).join(&slug);
    let (worktrees, branches, _) = cleanup_list_owned(&state, &project, &slug, &meta, &item_dir);
    let mut out = CleanupPreview::default();
    for (_, wt) in worktrees.into_iter().filter(|(_, w)| Path::new(w).exists()) {
        let dirty = clash::infrastructure::git::dirty_count(Path::new(&wt)).await;
        out.worktrees.push(WorktreePreview { path: wt, dirty });
    }
    for (repo, b) in branches {
        let repo_path = Path::new(&repo);
        if !repo_path.is_dir() {
            continue;
        }
        // A branch that no longer exists has nothing to delete.
        if let Some(n) = clash::infrastructure::git::local_only_commits(repo_path, &b).await {
            out.branches.push(BranchPreview {
                repo: repo_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_string(),
                name: b,
                local_only: n,
            });
        }
    }
    Ok(out)
}

/// The item's recorded worktree, when its folder is gone (`worktree-missing:`).
fn lost_worktree(meta: &clash::domain::workflow::WorkflowMeta) -> Result<String, String> {
    let wt = meta
        .worktree
        .clone()
        .filter(|w| !w.is_empty())
        .ok_or("this item records no worktree")?;
    if Path::new(&wt).exists() {
        return Err(format!("the worktree {wt} exists"));
    }
    Ok(wt)
}

#[derive(serde::Serialize)]
pub(crate) struct RestoreChoice {
    branch: String,
    why: &'static str,
}

/// The branches `wfWorktreeRecovery` offers for a lost worktree, most likely
/// first (`application::worktree_cleanup::restore_choices`).
#[tauri::command]
pub(crate) async fn workflow_worktree_restore_choices(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
) -> Result<Vec<RestoreChoice>, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    let wt = lost_worktree(&meta)?;
    let repo = meta.repo_path.clone();
    let path = wt.clone();
    let recorded = tauri::async_runtime::spawn_blocking(move || {
        use clash::infrastructure::worktree_cleanup as wc;
        let want = wc::resolved(&path);
        wc::worktrees_of(Path::new(&repo))
            .into_iter()
            .find(|w| wc::resolved(&w.path) == want)
            .and_then(|w| w.branch)
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(
        clash::application::worktree_cleanup::restore_choices(recorded.as_deref(), &meta)
            .into_iter()
            .map(|(branch, why)| RestoreChoice { branch, why })
            .collect(),
    )
}

/// Check `branch` out again at the item's recorded worktree path, after the
/// folder was deleted outside git. Git's dead registration of that path is
/// dropped first (git refuses a registered path) — that one only, never
/// `git worktree prune`, which would drop other items' too. Writes no meta:
/// the path is the one already recorded.
#[tauri::command]
pub(crate) async fn restore_workflow_worktree(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    branch: String,
) -> Result<(), String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    let wt = lost_worktree(&meta)?;
    let branch = branch.trim();
    if branch.is_empty() || branch.starts_with('-') {
        return Err(format!("not a branch name: {branch:?}"));
    }
    let repo = Path::new(&meta.repo_path);
    let (r, p) = (meta.repo_path.clone(), wt.clone());
    tauri::async_runtime::spawn_blocking(move || {
        use clash::infrastructure::worktree_cleanup as wc;
        let want = wc::resolved(&p);
        match wc::worktrees_of(Path::new(&r))
            .into_iter()
            .find(|w| !w.main && wc::resolved(&w.path) == want)
        {
            Some(w) => wc::forget(Path::new(&r), &w.path),
            None => Ok(()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("could not drop git's record of {wt}: {e}"))?;
    if let Some(parent) = Path::new(&wt).parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let key = format!("{project}/{slug}");
    crate::launch_stage(&app, &key, "worktree", Some(branch));
    clash::infrastructure::git::worktree_add(repo, &[wt.as_str(), branch], |p| {
        crate::checkout_stage(&app, &key, branch, p)
    })
    .await
}

/// Remove an item for good: its worktrees and local branches when asked
/// (confirmed against [`workflow_cleanup_preview`]), then its directory. A
/// worktree that cannot be removed keeps the item, so nothing is orphaned; a
/// branch that cannot be deleted is reported and the removal goes on.
#[tauri::command]
pub(crate) async fn remove_workflow_item(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    worktree: bool,
    branch: bool,
) -> Result<Vec<String>, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    let item_dir = state.backend.workflows_dir().join(&project).join(&slug);
    let (worktrees, branches, mut warnings) =
        cleanup_list_owned(&state, &project, &slug, &meta, &item_dir);
    if worktree {
        for (repo, wt) in worktrees.iter().filter(|(_, w)| Path::new(w).exists()) {
            clash::infrastructure::git::worktree_remove(Path::new(repo), wt, true)
                .await
                .map_err(|e| format!("Could not remove the worktree {wt}: {e}"))?;
        }
    }
    if branch {
        for (repo, b) in &branches {
            if let Err(e) = clash::infrastructure::git::branch_delete(Path::new(repo), b).await {
                warnings.push(format!("branch {b} kept: {e}"));
            }
        }
    }
    state
        .backend
        .delete_workflow_item(&project, &slug)
        .map_err(e2s)?;
    Ok(warnings)
}

/// Sessions the last refresh saw in a turn — working, or held on a tool
/// approval — under every id their registry entry answers to.
fn busy_session_ids(state: &GuiState) -> Vec<String> {
    use clash::domain::entities::SessionStatus;
    let busy: Vec<String> = state
        .previous
        .lock()
        .unwrap()
        .iter()
        .filter(|s| {
            s.is_running
                && matches!(
                    s.status,
                    SessionStatus::Starting
                        | SessionStatus::Running
                        | SessionStatus::Thinking
                        | SessionStatus::Prompting
                )
        })
        .map(|s| s.id.clone())
        .collect();
    if busy.is_empty() {
        return busy;
    }
    let registry = clash::infrastructure::hooks::registry::load();
    let mut ids: Vec<String> = busy
        .iter()
        .flat_map(|id| clash::infrastructure::hooks::registry::session_aliases(&registry, id))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// Ids of the sessions the last refresh saw running.
fn live_session_ids(state: &GuiState) -> HashSet<String> {
    state
        .previous
        .lock()
        .unwrap()
        .iter()
        .filter(|s| s.is_running)
        .map(|s| s.id.clone())
        .collect()
}

// ── Agent launch ────────────────────────────────────────────────────────

/// Marker prefix for "this item's agent is already starting". Machine-readable
/// like `no-pr:` and `branch-exists:`: the GUI answers it by saying so and
/// waiting, never by reporting a failed launch — nothing failed.
pub(crate) const ALREADY_LAUNCHING: &str = "already-launching:";

/// Holds the launch claim on one item for as long as the launch runs.
///
/// A `Drop` guard rather than a release call at the end, because the launch
/// has five exits — three `?`s, the spawn rollback and success — and a claim
/// leaked on any of them locks the item out of launching for the life of the
/// process, which is worse than the duplicate it was preventing.
pub(crate) struct LaunchClaim<'a> {
    state: &'a GuiState,
    key: String,
}

impl Drop for LaunchClaim<'_> {
    fn drop(&mut self) {
        self.state.launching.lock().unwrap().remove(&self.key);
    }
}

/// Claim `(project, slug)` for a launch, or refuse because one is in flight.
///
/// The window this closes is not theoretical: a first launch spends the better
/// part of a minute checking out the worktree, and the item still reads
/// `draft` throughout (meta is written only once the worktree exists), so any
/// rebuild of the action bar in between hands back a fresh, clickable "Start
/// planning".
fn claim_launch<'a>(
    state: &'a GuiState,
    project: &str,
    slug: &str,
) -> Result<LaunchClaim<'a>, String> {
    claim_launch_key(state, item_key(project, slug))
}

/// [`claim_launch`] under an explicit key. An explainer claims
/// `<item>#<target>`, so it neither waits on nor blocks the item's own
/// launches — it runs alongside them — while a doubled click on the same
/// explain button is still refused.
pub(crate) fn claim_launch_key(state: &GuiState, key: String) -> Result<LaunchClaim<'_>, String> {
    if !state.launching.lock().unwrap().insert(key.clone()) {
        return Err(format!("{}{}", ALREADY_LAUNCHING, key));
    }
    Ok(LaunchClaim { state, key })
}

/// The one spelling of an item's identity outside its directory path — the
/// launch claim and the launch's status-line events must agree on it, or the
/// frontend watches a key nothing reports under.
fn item_key(project: &str, slug: &str) -> String {
    format!("{}/{}", project, slug)
}

/// Spawn a Claude Code session for this item in `cwd`, with a kickoff prompt
/// built from the item directory. Reuses the exact session machinery of
/// `create_new_session`/`create_worktree_session`: registry + name + status
/// files, then a daemon spawn with `--session-id` and the prompt as the
/// positional initial argument.
///
/// Shared by the executor (`start_workflow_agent`) and the reviewer
/// (`start_workflow_review_agent`) — everything except which skill the prompt
/// names is identical, and the two drifting apart would be a real bug (an
/// unregistered session shows up as wild, a missing status file makes it look
/// dead).
/// Everything a workflow session spawn needs except the prompt. A struct
/// rather than a long parameter list, same reasoning as `NewWorkflowItem`.
struct ItemSessionSpawn<'a> {
    project: &'a str,
    slug: &'a str,
    /// Pre-generated session id. The caller persists it into `meta.json`
    /// **before** spawning — a live agent on an item that doesn't record it
    /// has no recovery path, while "recorded but never spawned" is exactly
    /// what the ⚠ relaunch/end-round affordances already handle.
    session_id: &'a str,
    /// Session display name — says what the agent DOES, not just which item
    /// it belongs to (`workflow::executor_session_name` /
    /// `review_session_name`): `wf-auth · implement`, `wf-auth · explain`.
    name: &'a str,
    meta: &'a clash::domain::workflow::WorkflowMeta,
    /// Directory the agent works in: the item's worktree, or its repo.
    cwd: &'a str,
    cols: u16,
    rows: u16,
    /// A sized review round's models (`review_size::models_for_round`);
    /// default = the workflow pins. Recorded on the registry entry.
    round: clash::application::review_size::RoundModels,
    /// A round run as a team (an implement round, a code review or a
    /// verdict): the agent is its lead.
    team: Option<&'a clash::infrastructure::teams::Prepared>,
}

/// The agent a launch runs on (`workflow::resolve_launch_agent`), recorded as
/// the item's last agent so a relaunch or an auto-applied round under `ask`
/// keeps it. Refused before any set-up when its binary does not resolve — a
/// worktree checkout ending in ENOENT is a wasted minute.
fn launch_agent(
    state: &GuiState,
    requested: Option<&str>,
    meta: &mut clash::domain::workflow::WorkflowMeta,
) -> Result<clash::domain::entities::AgentKind, String> {
    let cfg = state.config.get();
    let agent = clash::application::workflow::resolve_launch_agent(
        requested,
        &meta.agent_setting,
        &cfg.workflows.agent,
        &meta.agent,
    );
    meta.agent = agent.as_str().to_string();
    let bin = state.agents().bin(agent);
    if !crate::bin_available(&bin) {
        return Err(format!(
            "agent-unavailable: {} not found ({}) — set its binary in Settings",
            agent.as_str(),
            bin
        ));
    }
    Ok(agent)
}

async fn spawn_item_session(
    state: &GuiState,
    spawn: ItemSessionSpawn<'_>,
    prompt: impl FnOnce(&str) -> String,
) -> Result<(), String> {
    let ItemSessionSpawn {
        project,
        slug,
        session_id,
        name,
        meta,
        cwd,
        cols,
        rows,
        round,
        team,
    } = spawn;
    let name = name.to_string();
    // Resolved and recorded by `launch_agent`, which every caller runs first.
    let agent = clash::domain::entities::AgentKind::parse(&meta.agent);
    // Startup syncs an agent's skills only where it is installed; one
    // installed since then would otherwise start without the skills its
    // kickoff names.
    let home = state.agents().settings(agent).home.clone();
    clash::infrastructure::harness::of(agent).sync_skills(&home);
    clash::infrastructure::hooks::registry::register(
        session_id,
        &name,
        cwd,
        Some(meta.branch.as_str()).filter(|b| !b.is_empty()),
        agent,
        // Marks it for every relaunch to re-apply the workflow models, and
        // ties it to its item for the GUI's workspace ownership.
        Some(format!("{}/{}", project, slug).as_str()),
        &round,
    );
    // A round run as a team: this session leads a clash team run, whose
    // members clash starts as the lead hands them work.
    if let Some(t) = team {
        clash::infrastructure::hooks::registry::mark_team(session_id, &t.preset.id);
        let how = clash::infrastructure::team_runs::Begin {
            // The lead runs on the workflow's models, applied below.
            lead_model: Some(""),
            ..Default::default()
        };
        clash::infrastructure::team_runs::begin(&t.preset, session_id, cwd, how)?;
    }
    clash::infrastructure::hooks::save_session_name(session_id, &name, Some(cwd));
    clash::infrastructure::hooks::write_session_status(session_id, "starting");

    let item_dir = state
        .backend
        .workflows_dir()
        .join(project)
        .join(slug)
        .to_string_lossy()
        .into_owned();
    let prompt = prompt(&item_dir);

    // The lead model (`--model`) and the subagent pin (env), per harness —
    // the same call every relaunch of this session makes, so a resume after a
    // restart comes back on the same models. The prompt goes last. A team's
    // members are sessions of their own, on their roles' models.
    let agents = state.agents();
    let fresh = agents.fresh(agent, session_id, cwd);
    let launch = agents.with_workflow_models(agent, fresh, &round);
    let args = clash::application::harness::of(agent).with_prompt(launch.args, &prompt);
    let env = launch.env;
    let mut control = state.control.lock().await;
    crate::ensure_connected(&mut control).await;
    let spawned = control
        .create_session(
            session_id,
            &launch.bin,
            &args,
            if cwd.is_empty() { None } else { Some(cwd) },
            Some(name),
            cols,
            rows,
            env,
            launch.raw_startup,
        )
        .await;
    if let Err(e) = spawned {
        crate::withdraw_start(&mut control, session_id).await;
        return Err(format!("Failed to spawn session: {}", e));
    }
    Ok(())
}

/// Spawn a Claude Code session working on this item, in a dedicated worktree
/// (created on first launch, persisted in meta). The kickoff prompt routes
/// the session to the executor skill (`clash-workflow`, or the `skill`
/// override — the composer's escape hatch for routing a round through a
/// custom skill that honors the same file contract) with the item directory
/// and the requested phase (`plan` | `revise` | `implement` | `pr`).
/// `interactive` pre-answers the skill's opening question when the human
/// already chose at launch.
// Tauri command parameters map 1:1 onto the frontend's named invoke args —
// same reasoning as `start_workflow_review_agent`.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) async fn start_workflow_agent(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    phase: String,
    branch: Option<String>,
    skill: Option<String>,
    interactive: Option<bool>,
    agent: Option<String>,
    // The waves an `implement` round covers, on a multi-wave item. `None`
    // keeps the current scope (a change round, a relaunch).
    waves: Option<Vec<String>>,
    // The round's last agent stopped on its usage limit: the new one is told
    // to carry on from its work (`workflow::takeover_clause`).
    takeover: Option<bool>,
    // A launch nobody clicked names the status it decided on: an item that
    // moved meanwhile is refused instead of getting a second agent.
    expect_status: Option<WorkflowStatus>,
    cols: u16,
    rows: u16,
) -> Result<String, String> {
    let _claim = claim_launch(&state, &project, &slug)?;
    // Every step of the set-up says so: the status line is the only thing
    // standing between a minute of worktree checkout and an app that looks
    // wedged. `read` first, because it is the click's own acknowledgement.
    let key = item_key(&project, &slug);
    crate::launch_stage(&app, &key, "read", None);
    // The skill name lands verbatim in the kickoff prompt — one token only.
    let skill = skill
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(s) = &skill {
        if s.chars().any(char::is_whitespace) {
            return Err(format!("Skill names contain no whitespace: '{}'", s));
        }
    }
    let mut meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    if let Some(expected) = expect_status.filter(|s| *s != meta.status) {
        return Err(format!(
            "item-moved: the item moved from {} to {} — nothing was started",
            expected, meta.status
        ));
    }
    if meta.repo_path.trim().is_empty() {
        return Err("This item has no repository path — set repoPath in meta.json".to_string());
    }
    let takeover_clause = if takeover == Some(true) {
        clash::application::workflow::takeover_clause(clash::domain::entities::AgentKind::parse(
            &meta.agent,
        ))
    } else {
        String::new()
    };
    launch_agent(&state, agent.as_deref(), &mut meta)?;
    // A multi-wave item implements the waves the human picked, and nothing
    // else — checked before the worktree exists, so a refusal costs nothing.
    let item_dir = state.backend.workflows_dir().join(&project).join(&slug);
    let wave_scope = if phase == "implement" || phase == "pr" {
        plan_wave_scope(
            &meta,
            &item_dir,
            waves.as_deref().filter(|_| phase == "implement"),
        )?
    } else {
        None
    };

    // The first round that writes code isolates the item in its own worktree
    // + branch; planning, an in-place item and a non-git directory run in
    // `repo_path`. The branch defaults to the slug; when that name is taken
    // the structured `branch-exists:` error makes the GUI ask for another
    // name and retry.
    let work_dir = clash::application::workflow::resolve_work_dir(
        &meta,
        &phase,
        clash::infrastructure::git::is_repository(Path::new(&meta.repo_path)).await,
    );
    if work_dir == clash::application::workflow::WorkDir::CreateWorktree {
        let branch_name = branch
            .as_deref()
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .unwrap_or(&slug)
            .to_string();
        crate::launch_stage(&app, &key, "branch", Some(&branch_name));
        if crate::branch_exists(&meta.repo_path, &branch_name).await {
            return Err(format!("branch-exists:{}", branch_name));
        }
        let (wt, _source_branch) =
            crate::create_worktree(&app, &key, &meta.repo_path, &branch_name).await?;
        meta.worktree = Some(wt);
        meta.branch = branch_name;
    }
    let cwd = match work_dir {
        clash::application::workflow::WorkDir::Worktree
        | clash::application::workflow::WorkDir::CreateWorktree => {
            meta.worktree.clone().unwrap_or_default()
        }
        _ => meta.repo_path.clone(),
    };
    let mut scoped = false;
    let waves_clause = match wave_scope {
        Some(WaveLaunch::Plan(plan, ordered)) => {
            if phase == "implement" {
                record_wave_scope(&mut meta, &cwd, ordered).await;
                scoped = true;
            }
            clash::application::waves::executor_clause(
                &plan,
                &meta.waves,
                &clash::application::workflow::item_branch(&meta, &slug),
            )
        }
        Some(WaveLaunch::Unusable(issue)) => {
            clash::application::waves::unusable_clause(&issue, &meta.waves)
        }
        // A plan revision keeps the signed-off waves as they are.
        None if load_wave_plan(&item_dir).is_some() => {
            clash::application::waves::plan_clause(&meta.waves)
        }
        None => String::new(),
    };
    let repos_clause = repos_clause(&meta, &slug, &item_dir);
    // Code-writing rounds hear about each repository's worktree setup.
    let setup_clause = if phase == "implement" || phase == "pr" || meta.mode.is_review_only() {
        let setups: Vec<(String, Vec<String>)> = seal_repos(&meta, &slug, &item_dir)
            .into_iter()
            .map(|r| {
                let scripts =
                    clash::infrastructure::fs::repo_config::load_repo_config(Path::new(&r.path))
                        .setup_scripts;
                (r.name, scripts)
            })
            .collect();
        clash::application::workspace::setup_clause(
            &setups,
            clash::infrastructure::workspace::is_workspace_home(&meta.repo_path),
        )
    } else {
        String::new()
    };
    // An implement round on an item that names a team runs as its lead, the
    // members started by clash as it hands them work; a deleted preset runs
    // the round solo (docs/teams.md).
    let wants_team = clash::application::teams::workflow_round_is_team(
        state.config.get().teams.enabled,
        &phase,
        &meta.team,
    );
    let team_missing = wants_team && team_preset_missing(&meta.team);
    let team = if wants_team && !team_missing {
        let agents = state.agents();
        let (id, dir) = (meta.team.clone(), cwd.clone());
        let ready = tauri::async_runtime::spawn_blocking(move || {
            clash::infrastructure::teams::prepare(&agents, &id, Some(&dir))
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        match ready {
            Ok(t) => Some(t),
            Err(e) => {
                if work_dir == clash::application::workflow::WorkDir::CreateWorktree {
                    record_created_worktree(&state, &project, &slug, &meta);
                }
                return Err(format!("team {}: {e}", meta.team));
            }
        }
    } else {
        None
    };
    let team_clause = match &team {
        Some(t) => clash::application::teams::kickoff_clause(&t.preset),
        None if team_missing => clash::application::teams::missing_team_clause(&meta.team),
        None => String::new(),
    };
    // Everything above may have awaited (a worktree checkout takes a minute):
    // carry this launch's own fields onto the file as it is now.
    let prepared = meta;
    let mut meta = match fresh_meta(&state, &project, &slug, prepared.status) {
        Ok(m) => m,
        Err(e) => {
            // The worktree exists on disk: record it, or the next launch
            // refuses its own branch and cleanup never finds the checkout.
            if work_dir == clash::application::workflow::WorkDir::CreateWorktree {
                record_created_worktree(&state, &project, &slug, &prepared);
            }
            return Err(e);
        }
    };
    let rollback_waves = meta.waves.clone();
    // Only this launch's own scope: a sign-off that landed meanwhile stays.
    if scoped {
        meta.waves.scope = prepared.waves.scope;
        for (id, sha) in prepared.waves.starts {
            meta.waves.starts.entry(id).or_insert(sha);
        }
    }
    meta.agent = prepared.agent;
    meta.worktree = prepared.worktree;
    meta.branch = prepared.branch;
    let (decisions_clause, handed) = decisions_kickoff(&state, &project, &slug, meta.iteration);
    let session_id = uuid::Uuid::now_v7().to_string();

    // Persist the launch BEFORE spawning (session id + phase-appropriate
    // status; invalid transitions — e.g. relaunching a dead agent mid-phase —
    // keep the current status). This ordering is the crash-safety choice: a
    // "recorded but never spawned" item surfaces the existing ⚠ relaunch
    // affordance, while a live agent on an item that never recorded it has no
    // recovery path at all. The worktree/branch created above are persisted by
    // this same write, so a failed spawn can't strand them unrecorded either.
    // A review-only item has no planning phase, so its agent always lands in
    // `implementing`.
    let mut rollback = meta.clone();
    rollback.waves = rollback_waves;
    meta.session_id = Some(session_id.clone());
    // The phase of the round now in flight. A relaunch after the agent dies
    // has to resume the same one, and the status cannot say which it was:
    // `implementing` is where a plan approval and a code change round both
    // land.
    meta.phase = phase.clone();
    // A plan about to be (re)written is unreviewed: only a plan round
    // launched after this one counts for it.
    if matches!(phase.as_str(), "plan" | "revise") {
        let report = state
            .backend
            .read_workflow_doc(
                &project,
                &slug,
                clash::infrastructure::fs::workflows::AGENT_REVIEW_FILE,
            )
            .unwrap_or_default();
        let round = clash::application::workflow::next_review_round(&report, "plan");
        clash::application::workflow::stamp_review_mark(&mut meta, "plan", round);
    }
    if !clash::application::workflow::phase_keeps_status(&phase) {
        let target = if phase == "plan" && meta.mode.has_plan_phase() {
            WorkflowStatus::Planning
        } else {
            WorkflowStatus::Implementing
        };
        if meta.status.can_transition_to(target) {
            meta.status = target;
        }
    }
    crate::launch_stage(&app, &key, "record", None);
    state
        .backend
        .write_workflow_meta(&project, &slug, &meta)
        .map_err(e2s)?;
    seed_local(&state, &project, &slug, meta.status);

    // Item override → global setting; the item's interaction default fills
    // in when the launch surface offered no explicit choice.
    let pr_skill = clash::application::workflow::effective_pr_skill(
        &meta.pr_skill,
        state.config.get().workflow_pr_skill().as_deref(),
    );
    let interactive = interactive
        .or_else(|| clash::application::workflow::interaction_param(&meta.interaction_default));
    // Only the phases that open PRs need to know where the item's PR goes.
    let stack_base = if matches!(phase.as_str(), "implement" | "pr") {
        item_stack_base_for(&state, &meta).await
    } else {
        None
    };
    crate::launch_stage(&app, &key, "spawn", None);
    let spawned = spawn_item_session(
        &state,
        ItemSessionSpawn {
            project: &project,
            slug: &slug,
            session_id: &session_id,
            name: &clash::application::workflow::workflow_session_name(&meta, &slug, &phase),
            meta: &meta,
            cwd: &cwd,
            cols,
            rows,
            round: Default::default(),
            team: team.as_ref(),
        },
        |item_dir| {
            clash::application::workflow::build_agent_prompt(
                item_dir,
                &clash::application::workflow::ExecutorKickoff {
                    phase: &phase,
                    mode: meta.mode,
                    pr_skill: pr_skill.as_deref(),
                    skill: skill.as_deref(),
                    interactive,
                    delegation: state.config.get().workflow_delegation(
                        clash::domain::entities::AgentKind::parse(&meta.agent),
                    ),
                    // A workspace item says where its repositories are
                    // instead (`Repos:`); "directory" would mean "no git".
                    workspace: if repos_clause.is_empty() {
                        work_dir.kickoff_field()
                    } else {
                        None
                    },
                    stacking: stack_base.as_ref().map(|b| {
                        use clash::application::workflow::StackingClause;
                        match b {
                            Ok(Some(base)) => StackingClause::Base(&base.branch),
                            Ok(None) => StackingClause::Bottom,
                            Err(why) => StackingClause::Unclear(why),
                        }
                    }),
                },
            ) + &waves_clause
                + &team_clause
                + &repos_clause
                + &setup_clause
                + &decisions_clause
                + &takeover_clause
                + &state.config.get().ticket_links_clause()
        },
    )
    .await;

    if let Err(e) = spawned {
        // Undo the launch record (keep the worktree/branch — they exist on
        // disk). Best-effort: if this write also fails, the item still shows
        // the recoverable "agent gone" state rather than a phantom session.
        // Undo only what the launch wrote, onto the file as it is now.
        let mut restored = reload_meta(&state, &project, &slug).unwrap_or_else(|_| meta.clone());
        restored.session_id = rollback.session_id;
        restored.phase = rollback.phase;
        restored.status = rollback.status;
        restored.waves = rollback.waves;
        if let Err(e2) = state
            .backend
            .write_workflow_meta(&project, &slug, &restored)
        {
            tracing::warn!(
                "launch rollback write failed for {}/{}: {}",
                project,
                slug,
                e2
            );
        } else {
            seed_local(&state, &project, &slug, restored.status);
        }
        return Err(e);
    }
    stamp_decisions(&state, &project, &slug, &handed, meta.iteration);

    Ok(session_id)
}

// ── Decisions ───────────────────────────────────────────────────────────

/// The `Decisions:` kickoff field at `iteration`, and the answers it hands
/// out for the first time (stamped by [`stamp_decisions`] once spawned).
fn decisions_kickoff(
    state: &GuiState,
    project: &str,
    slug: &str,
    iteration: u32,
) -> (String, Vec<String>) {
    let file = state
        .backend
        .load_workflow_decisions(project, slug)
        .unwrap_or_default();
    (
        clash::application::decisions::decisions_clause(&file, iteration),
        clash::application::decisions::undelivered_answer_ids(&file),
    )
}

/// Best-effort: an unstamped answer is only handed out again.
fn stamp_decisions(state: &GuiState, project: &str, slug: &str, ids: &[String], iteration: u32) {
    if ids.is_empty() {
        return;
    }
    if let Err(e) = state
        .backend
        .update_workflow_decisions(project, slug, &mut |f| {
            clash::application::decisions::stamp_delivered(f, ids, iteration)
        })
    {
        tracing::warn!("decisions stamp failed for {}/{}: {}", project, slug, e);
    }
}

/// Record the human's answer to one decision; it goes to the next round.
#[tauri::command]
pub(crate) fn answer_workflow_decision(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    id: String,
    answer: String,
) -> Result<Vec<clash::domain::workflow::DecisionRecord>, String> {
    edit_decision(&state, &project, &slug, |f| {
        clash::application::decisions::answer_decision(f, &id, &answer, now_ms())
    })
}

/// Drop a decision nobody needs to answer any more.
#[tauri::command]
pub(crate) fn drop_workflow_decision(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    id: String,
) -> Result<Vec<clash::domain::workflow::DecisionRecord>, String> {
    edit_decision(&state, &project, &slug, |f| {
        clash::application::decisions::drop_decision(f, &id, now_ms())
    })
}

fn edit_decision(
    state: &GuiState,
    project: &str,
    slug: &str,
    mut op: impl FnMut(&mut clash::domain::workflow::DecisionsFile) -> Result<(), String>,
) -> Result<Vec<clash::domain::workflow::DecisionRecord>, String> {
    let mut failed = None;
    let file = state
        .backend
        .update_workflow_decisions(project, slug, &mut |f| match op(f) {
            Ok(()) => true,
            Err(e) => {
                failed = Some(e);
                false
            }
        })
        .map_err(e2s)?;
    match failed {
        Some(e) => Err(e),
        None => Ok(file.decisions),
    }
}

// ── Waves ───────────────────────────────────────────────────────────────

/// The item's `waves.json`, when its plan declares waves: `None` for a
/// single-task item, `Some(Err)` for a file that cannot be used.
fn load_wave_plan(item_dir: &Path) -> Option<Result<clash::domain::workflow::WavePlan, String>> {
    let raw =
        std::fs::read_to_string(item_dir.join(clash::infrastructure::fs::workflows::WAVES_FILE))
            .ok()?;
    match clash::application::waves::parse_wave_plan(&raw) {
        // A file listing no wave is a single task.
        Ok(plan) if plan.waves.is_empty() => None,
        other => Some(other),
    }
}

/// The repositories a workspace item touches, found from its branch, its
/// wave branches and its PRs. Empty for an item tied to one repository.
fn item_repos(
    meta: &clash::domain::workflow::WorkflowMeta,
    slug: &str,
    item_dir: &Path,
) -> Vec<clash::domain::workflow::ItemRepo> {
    if !clash::infrastructure::workspace::is_workspace_home(&meta.repo_path) {
        return Vec::new();
    }
    let branch = clash::application::workflow::item_branch(meta, slug);
    let mut branches = vec![branch.clone()];
    if let Some(Ok(plan)) = load_wave_plan(item_dir) {
        branches.extend(
            plan.waves
                .iter()
                .map(|w| clash::application::waves::wave_branch(&branch, &w.id)),
        );
    }
    let pr_repos: Vec<String> = meta
        .pr
        .iter()
        .chain(meta.linked_prs.iter())
        .filter_map(|p| clash::application::forge_url::parse_pr_url(&p.url).map(|(r, _)| r))
        .collect();
    clash::infrastructure::workspace::discover(
        Path::new(meta.repo_path.trim()),
        &branches,
        &pr_repos,
    )
}

/// [`item_repos`] for the item list, reused for [`REPOS_TTL`]: the list
/// refreshes on every workflow change, and a workspace scan is ~10 ms per item.
/// Launches, removal and the kickoff always scan afresh.
fn item_repos_cached(
    meta: &clash::domain::workflow::WorkflowMeta,
    slug: &str,
    item_dir: &Path,
) -> Vec<clash::domain::workflow::ItemRepo> {
    use std::sync::{Mutex, OnceLock};
    type Cache = std::collections::HashMap<
        std::path::PathBuf,
        (std::time::Instant, Vec<clash::domain::workflow::ItemRepo>),
    >;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    if !clash::infrastructure::workspace::is_workspace_home(&meta.repo_path) {
        return Vec::new();
    }
    let cache = CACHE.get_or_init(Default::default);
    if let Some((at, repos)) = cache.lock().unwrap().get(item_dir) {
        if at.elapsed() < REPOS_TTL {
            return repos.clone();
        }
    }
    let repos = item_repos(meta, slug, item_dir);
    cache.lock().unwrap().insert(
        item_dir.to_path_buf(),
        (std::time::Instant::now(), repos.clone()),
    );
    repos
}

/// How long the item list reuses a workspace scan: an agent's new worktree
/// shows up within it.
const REPOS_TTL: std::time::Duration = std::time::Duration::from_secs(15);

/// The `Waves:` field of a round that judges or explains a waved item's
/// changes: the waves in review with their branches and PRs, the signed-off
/// and not-started ones, or the whole-project mode once every wave is signed
/// off. A round writing a per-wave document (`drift`, `explain-diff`) also
/// records which waves it covers beside it. Empty for an item without waves.
fn wave_review_clause(
    state: &GuiState,
    project: &str,
    slug: &str,
    meta: &clash::domain::workflow::WorkflowMeta,
    target: ReviewTarget,
) -> String {
    let item_dir = state.backend.workflows_dir().join(project).join(slug);
    let Some(Ok(plan)) = load_wave_plan(&item_dir) else {
        return String::new();
    };
    let prs = clash::application::waves::pr_refs(meta);
    let branch = clash::application::workflow::item_branch(meta, slug);
    let owner = clash::application::waves::assign_prs(&plan, &prs, &branch);
    let by_wave = clash::application::waves::prs_by_wave(&owner, &prs);
    if let Some(stem) = clash::application::explain_tree::tree_dir(target)
        .filter(|s| clash::infrastructure::fs::workflows::WAVE_DOC_STEMS.contains(s))
    {
        let scope = clash::application::waves::doc_scope(&plan, &meta.waves, now_ms());
        if let Err(e) = clash::infrastructure::fs::workflows::write_doc_scope(
            &state.backend.workflows_dir(),
            project,
            slug,
            stem,
            &scope,
        ) {
            tracing::warn!("doc scope for {}/{} {}: {}", project, slug, stem, e);
        }
    }
    clash::application::waves::review_clause(&plan, &meta.waves, &branch, &by_wave)
}

/// The `Repos:` kickoff field of a workspace item; empty otherwise.
fn repos_clause(
    meta: &clash::domain::workflow::WorkflowMeta,
    slug: &str,
    item_dir: &Path,
) -> String {
    if !clash::infrastructure::workspace::is_workspace_home(&meta.repo_path) {
        return String::new();
    }
    clash::application::workspace::workspace_clause(
        meta.repo_path.trim(),
        &clash::application::workflow::item_branch(meta, slug),
        &item_repos(meta, slug, item_dir),
    )
}

/// The repositories a wave may have changed, with the worktrees that have
/// their branches checked out: a workspace item's discovered repositories,
/// else the item's own repository and worktree.
fn seal_repos(
    meta: &clash::domain::workflow::WorkflowMeta,
    slug: &str,
    item_dir: &Path,
) -> Vec<clash::domain::workflow::ItemRepo> {
    let found = item_repos(meta, slug, item_dir);
    if !found.is_empty() || meta.repo_path.trim().is_empty() {
        return found;
    }
    let path = meta.repo_path.trim().to_string();
    let name = Path::new(&path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    vec![clash::domain::workflow::ItemRepo {
        name,
        worktrees: meta
            .worktree
            .iter()
            .filter(|w| !w.is_empty())
            .map(|w| clash::domain::workflow::RepoWorktree {
                path: w.clone(),
                branch: clash::application::workflow::item_branch(meta, slug),
            })
            .collect(),
        path,
        ..Default::default()
    }]
}

/// What signing the waves in review off would seal, per repository: each
/// wave branch found (or, for a wave started on the item branch, the item
/// branch and its commits since the wave's start), with unpushed commits and
/// uncommitted changes. Read before the sign-off dialog, and again by the
/// sign-off itself to record the heads.
async fn wave_seals(
    meta: &clash::domain::workflow::WorkflowMeta,
    slug: &str,
    item_dir: &Path,
) -> Vec<clash::domain::workflow::WaveSeal> {
    use clash::infrastructure::git;
    let repos = seal_repos(meta, slug, item_dir);
    let workspace = clash::infrastructure::workspace::is_workspace_home(&meta.repo_path);
    let item_br = clash::application::workflow::item_branch(meta, slug);
    let mut out = Vec::new();
    for wave in &meta.waves.scope {
        let wave_br = clash::application::waves::wave_branch(&item_br, wave);
        let mut seals = Vec::new();
        for repo in &repos {
            let rp = Path::new(&repo.path);
            // A wave's branch, else — on a one-repository item only, where a
            // wave started before per-wave branches lives on the item branch —
            // the item branch. In a workspace, a repository without the
            // wave's branch is not part of the wave.
            let (branch, head) = match git::branch_head(rp, &wave_br).await {
                Some(h) => (wave_br.clone(), h),
                None if !workspace => match git::branch_head(rp, &item_br).await {
                    Some(h) => (item_br.clone(), h),
                    None => continue,
                },
                None => continue,
            };
            let since_start = match meta.waves.starts.get(wave) {
                Some(start) if branch == item_br => git::commits_between(rp, start, &head).await,
                _ => None,
            };
            let dirty = match repo.worktrees.iter().find(|w| w.branch == branch) {
                Some(w) => git::dirty_count(Path::new(&w.path)).await.unwrap_or(0) as u64,
                None => 0,
            };
            seals.push(clash::domain::workflow::RepoSeal {
                repo: repo.name.clone(),
                branch: branch.clone(),
                unpushed: git::local_only_commits(rp, &branch).await.unwrap_or(0),
                dirty,
                since_start,
                head,
            });
        }
        out.push(clash::domain::workflow::WaveSeal {
            wave: wave.clone(),
            repos: seals,
        });
    }
    out
}

/// What signing the round's waves off would seal — for the sign-off dialog.
#[tauri::command]
pub(crate) async fn workflow_wave_seal_preview(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
) -> Result<Vec<clash::domain::workflow::WaveSeal>, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    let item_dir = state.backend.workflows_dir().join(&project).join(&slug);
    Ok(wave_seals(&meta, &slug, &item_dir).await)
}

/// How an executor round launches on a multi-wave item.
enum WaveLaunch {
    /// The plan and the waves this round covers (in plan order).
    Plan(clash::domain::workflow::WavePlan, Vec<String>),
    /// `waves.json` cannot be read: the round runs on the recorded scope.
    Unusable(String),
}

/// The waves the implementation round about to launch covers, validated
/// against the schedule: `waves`, or the current scope when `None` (a change
/// round or a relaunch continues the same waves; with no scope, a fix round
/// that starts no wave). `None` for an item without `waves.json`. Runs before anything is created or recorded, so a refusal
/// leaves nothing behind.
fn plan_wave_scope(
    meta: &clash::domain::workflow::WorkflowMeta,
    item_dir: &Path,
    waves: Option<&[String]>,
) -> Result<Option<WaveLaunch>, String> {
    let Some(plan) = load_wave_plan(item_dir) else {
        return Ok(None);
    };
    match (plan, waves) {
        // Only a new pick is checked against the schedule. A change round or
        // a relaunch continues the recorded scope as it is: the file may have
        // been edited since, and refusing would strand the item with a fix
        // round queued that nothing can start.
        (Ok(plan), Some(ids)) => {
            let ordered = clash::application::waves::check_start(&plan, &meta.waves, ids)?;
            Ok(Some(WaveLaunch::Plan(plan, ordered)))
        }
        (Ok(plan), None) => Ok(Some(WaveLaunch::Plan(plan, meta.waves.scope.clone()))),
        (Err(issue), Some(_)) => Err(issue),
        (Err(issue), None) => Ok(Some(WaveLaunch::Unusable(issue))),
    }
}

/// Record a validated scope on `meta`, with the commit each wave starts from
/// — kept from the wave's first round, so a change round does not move it.
async fn record_wave_scope(
    meta: &mut clash::domain::workflow::WorkflowMeta,
    cwd: &str,
    ordered: Vec<String>,
) {
    let head = clash::infrastructure::git::head_sha(Path::new(cwd)).await;
    for id in &ordered {
        if let Some(sha) = &head {
            meta.waves
                .starts
                .entry(id.clone())
                .or_insert_with(|| sha.clone());
        }
    }
    meta.waves.scope = ordered;
}

/// Sign off the waves of the item's current round: they join the signed-off
/// set, sealed at the worktree's HEAD (the end of their range, beside the
/// start recorded at launch) with the moment, and the scope is cleared — so
/// the next round can start whichever waves that made ready, and every later
/// executor kickoff names the sealed waves as accepted work. The status does
/// not move — the bar then offers the next waves, or, once none remain, the
/// item's own approval.
#[tauri::command]
pub(crate) async fn approve_workflow_waves(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
) -> Result<Vec<String>, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    if meta.status.is_working() {
        return Err("An agent is working on this item — let it finish first".into());
    }
    // A wave is signed off where its code is reviewed — not while a fix
    // round for it is queued, nor while the plan is being reworked.
    if !matches!(
        meta.status,
        WorkflowStatus::DiffReview | WorkflowStatus::PrDraft | WorkflowStatus::PrReady
    ) {
        return Err(format!(
            "Waves are signed off at diff review or a PR stage, not at {}",
            meta.status
        ));
    }
    if meta.waves.scope.is_empty() {
        return Err("No wave is waiting for sign-off".into());
    }
    let item_dir = state.backend.workflows_dir().join(&project).join(&slug);
    if let Some(Ok(plan)) = load_wave_plan(&item_dir) {
        let unknown: Vec<&String> = meta
            .waves
            .scope
            .iter()
            .filter(|id| !plan.waves.iter().any(|w| w.id.trim() == id.trim()))
            .collect();
        if !unknown.is_empty() {
            return Err(format!(
                "waves.json no longer has {} — fix the file or move the item to plan review",
                unknown
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    let approved = meta.waves.scope.clone();
    // The seal: the commit the waves' work ends at, read where they were built.
    let cwd = meta
        .worktree
        .clone()
        .unwrap_or_else(|| meta.repo_path.clone());
    let head = clash::infrastructure::git::head_sha(Path::new(&cwd)).await;
    // The waves' documents are kept as they stood when they were accepted.
    let root = state.backend.workflows_dir();
    for stem in clash::infrastructure::fs::workflows::WAVE_DOC_STEMS {
        let scope = clash::infrastructure::fs::workflows::read_doc_scope_in(&item_dir, stem);
        let written =
            clash::infrastructure::fs::workflows::doc_written_at(&root, &project, &slug, stem);
        for wave in clash::application::waves::freeze_for(scope.as_ref(), &approved, written) {
            if let Err(e) = clash::infrastructure::fs::workflows::freeze_wave_doc(
                &root, &project, &slug, stem, &wave,
            ) {
                tracing::warn!("freezing {} for {}/{} {}: {}", stem, project, slug, wave, e);
            }
        }
    }
    let seals = wave_seals(&meta, &slug, &item_dir).await;
    let mut meta = fresh_meta(&state, &project, &slug, meta.status)?;
    if meta.waves.scope != approved {
        return Err("item-moved: the waves in review changed meanwhile — try again".into());
    }
    meta.waves =
        clash::application::waves::approve_scope(&meta.waves, head.as_deref(), now_ms(), &seals);
    state
        .backend
        .write_workflow_meta(&project, &slug, &meta)
        .map_err(e2s)?;
    seed_local(&state, &project, &slug, meta.status);
    Ok(approved)
}

// ── Agent review rounds ─────────────────────────────────────────────────

/// Launch an agent review round over the item, as many times as the human
/// wants. The round is bounded and self-returning: it records where the item
/// was, parks it in `reviewing` while the agent works, and the agent's last act
/// is to put it back — so round N+1 starts from exactly where round N did.
///
/// The target is *derived* from the current status (a plan review only makes
/// sense at `plan-review`), the depth and publish mode come from the human.
/// The reviewer runs in the item's worktree when it has one and in the repo
/// otherwise — a `from-plan` item parked at `plan-review` has no branch yet,
/// and a plan review needs none.
// Tauri command parameters map 1:1 onto the frontend's named invoke args, so
// grouping them into a struct would only move the same list into a shape the
// caller must mirror field-for-field.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) async fn start_workflow_review_agent(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    depth: ReviewDepth,
    publish: ReviewPublish,
    interactive: Option<bool>,
    target: Option<ReviewTarget>,
    pr_urls: Option<Vec<String>>,
    auto_apply: Option<bool>,
    focus: Option<String>,
    detail: Option<clash::domain::workflow::ExplainDetail>,
    agent: Option<String>,
    team: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<String, String> {
    launch_review(
        &app,
        &state,
        ReviewLaunch {
            project,
            slug,
            depth,
            publish,
            interactive,
            target,
            pr_urls,
            auto_apply,
            focus,
            detail,
            agent,
            team,
            cols,
            rows,
        },
    )
    .await
}

/// `start_workflow_review_agent`'s arguments, shared with the check-run
/// driver so a pass launches exactly like a click.
pub(crate) struct ReviewLaunch {
    pub project: String,
    pub slug: String,
    pub depth: ReviewDepth,
    pub publish: ReviewPublish,
    pub interactive: Option<bool>,
    pub target: Option<ReviewTarget>,
    pub pr_urls: Option<Vec<String>>,
    pub auto_apply: Option<bool>,
    pub focus: Option<String>,
    /// An explainer's detail; `None` = the `workflows.explain_detail` setting.
    pub detail: Option<clash::domain::workflow::ExplainDetail>,
    pub agent: Option<String>,
    /// A code review's team preset; `None`/empty = one reviewer.
    pub team: Option<String>,
    pub cols: u16,
    pub rows: u16,
}

pub(crate) async fn launch_review(
    app: &tauri::AppHandle,
    state: &GuiState,
    launch: ReviewLaunch,
) -> Result<String, String> {
    let ReviewLaunch {
        project,
        slug,
        depth,
        publish,
        interactive,
        target,
        pr_urls,
        auto_apply,
        focus,
        detail,
        agent,
        team,
        cols,
        rows,
    } = launch;
    if let Some(t) = target.filter(|t| t.explains()) {
        return start_explainer(
            app,
            state,
            ExplainerLaunch {
                project,
                slug,
                target: t,
                depth,
                interactive,
                focus,
                detail,
                agent,
                cols,
                rows,
            },
        )
        .await;
    }
    // Same claim as the executor launch: a round is one agent parked on one
    // item, so a doubled click must not become two of them.
    let _claim = claim_launch(state, &project, &slug)?;
    let key = item_key(&project, &slug);
    crate::launch_stage(app, &key, "read", None);
    let mut meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    if meta.repo_path.trim().is_empty() {
        return Err("This item has no repository path — set repoPath in meta.json".to_string());
    }
    launch_agent(state, agent.as_deref(), &mut meta)?;
    // A `drift` round is deliberately gated here and not with the explainers:
    // it grades divergences and writes annotations, like every other review.
    if !meta.status.can_request_review() {
        return Err(format!(
            "Can't review an item in '{}' — wait for the current phase to hand back",
            meta.status
        ));
    }
    // The PRs the round is about: the item's own change by default, or the
    // ones the launcher picked. Every pick must be one of the item's recorded
    // PRs — anything else is a typo or a stale frontend, not a target — and
    // the same resolver every PR-scoped action uses answers that, so "this
    // item does not track that PR" is one rule with one wording.
    let pr_urls: Vec<String> = pr_urls
        .unwrap_or_default()
        .into_iter()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .collect();
    let pr_urls = if pr_urls.is_empty() {
        Vec::new()
    } else {
        clash::application::workflow::select_prs(&meta, Some(&pr_urls))?
            .into_iter()
            .map(|p| p.url)
            .collect()
    };
    // Plan/diff stay DERIVED from the launch status (a plan review at
    // diff-review has nothing to read); the targets with their own action
    // button may be requested explicitly — the two ◫ Explain rounds, the
    // ⇄ drift comparison and the self-review, none of which the status
    // implies. Any other explicit value is ignored rather than trusted.
    let target = match target {
        Some(t) if t.requestable() => t,
        _ => ReviewTarget::for_status(meta.status, meta.mode),
    };
    // A self-review's verdict exists to be read on the PR, so whatever mode
    // the caller sent, it publishes.
    let publish = if target.publishes() {
        ReviewPublish::PrComments
    } else {
        publish
    };
    // Fail before spawning rather than letting the agent discover it: a round
    // that talks to the forge needs a PR to talk to. An explicit pick IS that
    // PR, even when the item has no primary (linked-only items).
    if publish.needs_pr() && pr_urls.is_empty() && meta.pr.as_ref().is_none_or(|p| p.url.is_empty())
    {
        return Err("no-pr: this item has no pull request yet".to_string());
    }
    if target.needs_plan() && !has_plan_content(state, &project, &slug) {
        return Err("This item has no plan yet — there is nothing to read".to_string());
    }
    // A drift round measures the plan against what was built from it, so at
    // plan-review there is nothing on the other side of the comparison —
    // only a plan. `can_request_review` allows that stage (a plan review
    // belongs there), which is why this is its own check.
    if target.needs_diff()
        && matches!(
            meta.status,
            WorkflowStatus::Draft | WorkflowStatus::PlanReview
        )
    {
        return Err(format!(
            "Nothing is implemented yet ('{}') — there is no change to {}",
            meta.status,
            if target == ReviewTarget::Drift {
                "compare the plan against"
            } else {
                "review"
            }
        ));
    }

    // The item's interaction default fills in when the launch surface offered
    // no explicit choice (the composer pre-selects it, so its answer arrives
    // explicit; the one-click actions don't ask).
    let interactive = interactive
        .or_else(|| clash::application::workflow::interaction_param(&meta.interaction_default));
    let auto_apply = auto_apply.unwrap_or(false);
    // Per-target numbering, counted from the report itself: a well-planned
    // item's first code review is round 1, not round 7.
    let round = clash::application::workflow::next_review_round(
        &state
            .backend
            .read_workflow_doc(
                &project,
                &slug,
                clash::infrastructure::fs::workflows::AGENT_REVIEW_FILE,
            )
            .unwrap_or_default(),
        target.as_str(),
    );
    // Context, not scope: the reviewer reads each layer against its parent
    // whichever PRs it was pointed at. An unorderable stack is no stack.
    let stack: Vec<String> = match item_stack(state, &meta).1 {
        Ok(Some(s)) => s.layers.into_iter().map(|l| l.url).collect(),
        _ => Vec::new(),
    };
    // A diff-judging round picks its models from the size of the change.
    let cfg = state.config.get();
    let measured = if target.is_sized() && cfg.review_sizing().enabled() {
        crate::launch_stage(app, &key, "measure", None);
        measure_round(state, &project, &slug, &meta, &pr_urls, stack.len()).await
    } else {
        None
    };
    let agent_kind = clash::domain::entities::AgentKind::parse(&meta.agent);
    let round_models = clash::application::review_size::models_for_round(
        agent_kind,
        measured.map(|(size, _, _)| size),
        &cfg.review_sizing(),
    );
    let mut review = WorkflowReview {
        target,
        depth,
        publish,
        return_status: meta.status,
        round,
        interactive,
        auto_apply,
        pr_urls,
        stack,
        // What this pass must concentrate on, when the human said so at launch.
        focus: focus.map(|f| f.trim().to_string()).unwrap_or_default(),
        size: measured.map(|(size, _, _)| size),
        size_lines: measured.map_or(0, |(_, lines, _)| lines),
        size_files: measured.map_or(0, |(_, _, files)| files),
        started_at: now_ms(),
        ..Default::default()
    };

    // The worktree is not created here — a reviewer never makes branches.
    let cwd = meta
        .worktree
        .clone()
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| meta.repo_path.clone());
    let mode = meta.mode;
    let ticket_links = cfg.ticket_links_clause();
    let session_id = uuid::Uuid::now_v7().to_string();

    // A code review or verdict run as a team: the reviewer leads the preset's
    // read-only roles; a deleted preset runs the round alone (docs/teams.md).
    // Before anything is written.
    let team_id = team
        .map(|t| t.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let wants_team =
        clash::application::teams::review_round_is_team(cfg.teams.enabled, target, &team_id);
    let team_missing = wants_team && team_preset_missing(&team_id);
    let team = if wants_team && !team_missing {
        let agents = state.agents();
        let (id, dir) = (team_id.clone(), cwd.clone());
        let prepared = tauri::async_runtime::spawn_blocking(move || {
            let root = clash::infrastructure::teams::root();
            if let Some(why) = clash::infrastructure::teams::load(&root, &id)
                .as_ref()
                .and_then(clash::application::teams::review_team_problem)
            {
                return Err(why);
            }
            clash::infrastructure::teams::prepare(&agents, &id, Some(&dir))
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r)
        .map_err(|e| format!("team {team_id}: {e}"))?;
        review.team = prepared.preset.id.clone();
        Some(prepared)
    } else {
        None
    };
    let team_clause = match &team {
        Some(t) => clash::application::teams::kickoff_clause(&t.preset),
        None if team_missing => clash::application::teams::missing_team_clause(&team_id),
        None => String::new(),
    };

    // Persist the round BEFORE spawning — same crash-safety ordering as
    // `start_workflow_agent`. A parked-but-never-spawned round is unwedged by
    // "End round" / the agent-gone cross-check; a live reviewer writing
    // `annotations.json` on an item that isn't in `reviewing` (approval open,
    // annotations unlocked, cancel refusing) has no recovery path.
    crate::launch_stage(app, &key, "record", None);
    let agent_name = meta.agent.clone();
    let mut meta = fresh_meta(state, &project, &slug, review.return_status)?;
    meta.agent = agent_name;
    let rollback = meta.clone();
    meta.session_id = Some(session_id.clone());
    // The item-wide total keeps climbing — it is what "Agent reviews (n)" and
    // the share summary count. The round's own number is per target.
    meta.review_round = meta.review_round.saturating_add(1);
    // Answering PR threads is not a review of this iteration's code.
    if review.publish != clash::domain::workflow::ReviewPublish::RespondPrComments {
        clash::application::workflow::stamp_review_mark(
            &mut meta,
            review.target.as_str(),
            review.round,
        );
    }
    meta.review = Some(review.clone());
    if meta.status.can_transition_to(WorkflowStatus::Reviewing) {
        meta.status = WorkflowStatus::Reviewing;
    }
    state
        .backend
        .write_workflow_meta(&project, &slug, &meta)
        .map_err(e2s)?;
    seed_local(state, &project, &slug, meta.status);

    // A round over a multi-wave item's code judges the waves in review —
    // their commits — with the rest of the branch as context.
    let waves_clause = if matches!(
        review.target,
        ReviewTarget::Diff | ReviewTarget::SelfReview | ReviewTarget::Drift
    ) {
        wave_review_clause(state, &project, &slug, &meta, review.target)
    } else {
        String::new()
    };
    let repos_clause = repos_clause(
        &meta,
        &slug,
        &state.backend.workflows_dir().join(&project).join(&slug),
    );
    // A judging round respects what the human decided; it hands out nothing.
    let decisions_clause = if review.target.explains() {
        String::new()
    } else {
        decisions_kickoff(state, &project, &slug, meta.iteration).0
    };
    crate::launch_stage(app, &key, "spawn", None);
    let spawned = spawn_item_session(
        state,
        ItemSessionSpawn {
            project: &project,
            slug: &slug,
            session_id: &session_id,
            name: &clash::application::workflow::workflow_session_name(
                &meta,
                &slug,
                &clash::application::workflow::review_job(&review),
            ),
            meta: &meta,
            cwd: &cwd,
            cols,
            rows,
            round: round_models.clone(),
            team: team.as_ref(),
        },
        |item_dir| {
            clash::application::workflow::build_review_prompt(
                item_dir,
                &review,
                mode,
                &cfg.workflow_delegation(agent_kind)
                    .with_subagent(round_models.subagent.as_deref()),
            ) + &waves_clause
                + &repos_clause
                + &decisions_clause
                + &team_clause
                + &ticket_links
        },
    )
    .await;

    if let Err(e) = spawned {
        // Undo only what the launch wrote, onto the file as it is now.
        let mut restored = reload_meta(state, &project, &slug).unwrap_or_else(|_| meta.clone());
        restored.session_id = rollback.session_id;
        restored.review_round = rollback.review_round;
        restored.review_marks = rollback.review_marks;
        restored.review = rollback.review;
        restored.status = rollback.status;
        if let Err(e2) = state
            .backend
            .write_workflow_meta(&project, &slug, &restored)
        {
            tracing::warn!(
                "review rollback write failed for {}/{}: {}",
                project,
                slug,
                e2
            );
        } else {
            seed_local(state, &project, &slug, restored.status);
        }
        return Err(e);
    }

    Ok(session_id)
}

/// Carry on the review round in flight on `agent`, after its reviewer stopped
/// on its provider's usage limit: the same round (target, depth, scope,
/// number) under a new session, told it takes over (`workflow::takeover_clause`).
/// The item stays `reviewing`, so a check run waiting on the round sees it
/// finish. The caller stops the old session first; a team round goes on as
/// one reviewer.
#[tauri::command]
pub(crate) async fn continue_workflow_review(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    agent: String,
) -> Result<String, String> {
    let state = &*state;
    let _claim = claim_launch(state, &project, &slug)?;
    let key = item_key(&project, &slug);
    crate::launch_stage(&app, &key, "read", None);
    let mut meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    let Some(mut review) = meta
        .review
        .clone()
        .filter(|_| meta.status == WorkflowStatus::Reviewing)
    else {
        return Err("No review round is in flight on this item".to_string());
    };
    let previous = clash::domain::entities::AgentKind::parse(&meta.agent);
    launch_agent(state, Some(&agent), &mut meta)?;
    let agent_kind = clash::domain::entities::AgentKind::parse(&meta.agent);
    review.team = String::new();
    let cfg = state.config.get();
    let round_models = clash::application::review_size::models_for_round(
        agent_kind,
        review.size,
        &cfg.review_sizing(),
    );
    let cwd = meta
        .worktree
        .clone()
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| meta.repo_path.clone());
    let session_id = uuid::Uuid::now_v7().to_string();
    crate::launch_stage(&app, &key, "record", None);
    let agent_name = meta.agent.clone();
    let mut meta = fresh_meta(state, &project, &slug, WorkflowStatus::Reviewing)?;
    let rollback = meta.clone();
    meta.agent = agent_name;
    meta.session_id = Some(session_id.clone());
    meta.review = Some(review.clone());
    state
        .backend
        .write_workflow_meta(&project, &slug, &meta)
        .map_err(e2s)?;
    seed_local(state, &project, &slug, meta.status);

    let waves_clause = if matches!(
        review.target,
        ReviewTarget::Diff | ReviewTarget::SelfReview | ReviewTarget::Drift
    ) {
        wave_review_clause(state, &project, &slug, &meta, review.target)
    } else {
        String::new()
    };
    let repos_clause = repos_clause(
        &meta,
        &slug,
        &state.backend.workflows_dir().join(&project).join(&slug),
    );
    let decisions_clause = decisions_kickoff(state, &project, &slug, meta.iteration).0;
    let takeover_clause = clash::application::workflow::takeover_clause(previous);
    let ticket_links = cfg.ticket_links_clause();
    crate::launch_stage(&app, &key, "spawn", None);
    let spawned = spawn_item_session(
        state,
        ItemSessionSpawn {
            project: &project,
            slug: &slug,
            session_id: &session_id,
            name: &clash::application::workflow::workflow_session_name(
                &meta,
                &slug,
                &clash::application::workflow::review_job(&review),
            ),
            meta: &meta,
            cwd: &cwd,
            cols: 120,
            rows: 40,
            round: round_models.clone(),
            team: None,
        },
        |item_dir| {
            clash::application::workflow::build_review_prompt(
                item_dir,
                &review,
                meta.mode,
                &cfg.workflow_delegation(agent_kind)
                    .with_subagent(round_models.subagent.as_deref()),
            ) + &waves_clause
                + &repos_clause
                + &decisions_clause
                + &takeover_clause
                + &ticket_links
        },
    )
    .await;
    if let Err(e) = spawned {
        let mut restored = reload_meta(state, &project, &slug).unwrap_or_else(|_| meta.clone());
        restored.session_id = rollback.session_id;
        restored.agent = rollback.agent;
        restored.review = rollback.review;
        if let Err(e2) = state
            .backend
            .write_workflow_meta(&project, &slug, &restored)
        {
            tracing::warn!("takeover rollback write failed for {project}/{slug}: {e2}");
        }
        return Err(e);
    }
    Ok(session_id)
}

/// Measure the change a sized round reads: the item's own diff (what its
/// Changes view shows) for the primary PR or an unscoped round, plus each
/// other picked PR's diff from the forge. `(size, changed lines, files)`;
/// any failure is `None` — the regular models, never a failed launch.
async fn measure_round(
    state: &GuiState,
    project: &str,
    slug: &str,
    meta: &clash::domain::workflow::WorkflowMeta,
    pr_urls: &[String],
    stack_layers: usize,
) -> Option<(clash::domain::workflow::ReviewSize, usize, usize)> {
    use clash::application::diff::change_size;
    let primary = meta
        .pr
        .as_ref()
        .map(|p| p.url.clone())
        .filter(|u| !u.is_empty());
    let mut remote: Vec<String> = pr_urls
        .iter()
        .filter(|u| Some(*u) != primary.as_ref())
        .cloned()
        .collect();
    let mut texts = Vec::new();
    if pr_urls.is_empty() || remote.len() < pr_urls.len() {
        let local = workflow_diff_text(state, project, slug, None).await.ok()?;
        // No checkout to diff (an item reviewing a PR it never checked out):
        // the primary's own diff is the change.
        match &primary {
            Some(url) if change_size(&local).1 == 0 => remote.push(url.clone()),
            _ => texts.push(local),
        }
    }
    if !remote.is_empty() {
        let dir = pr_dir(meta).ok()?;
        let forge = state.forge_for_dir(&dir);
        let fetched = tauri::async_runtime::spawn_blocking(move || {
            remote
                .iter()
                .map(|url| {
                    let (repo, number) = clash::application::forge_url::parse_pr_url(url)?;
                    forge.change_diff(Path::new(&dir), number, Some(&repo)).ok()
                })
                .collect::<Option<Vec<String>>>()
        })
        .await
        .ok()??;
        texts.extend(fetched);
    }
    let (lines, files) = texts
        .iter()
        .map(|t| change_size(t))
        .fold((0, 0), |(l, f), (dl, df)| (l + dl, f + df));
    if files == 0 {
        return None;
    }
    let prs = pr_urls.len().max(stack_layers).max(1);
    Some((
        clash::application::review_size::review_size(lines, files, prs),
        lines,
        files,
    ))
}

/// An explainer launch's arguments — `start_workflow_review_agent`'s, minus
/// the ones an explainer has no use for (publish, PRs, auto-apply).
struct ExplainerLaunch {
    project: String,
    slug: String,
    target: ReviewTarget,
    depth: ReviewDepth,
    interactive: Option<bool>,
    focus: Option<String>,
    detail: Option<clash::domain::workflow::ExplainDetail>,
    agent: Option<String>,
    cols: u16,
    rows: u16,
}

/// Launch an explainer **alongside** whatever else the item is doing.
///
/// Unlike a review it never parks the item and never touches `meta.json`:
/// it is recorded in `explainers.json`, and it finishes by appending its
/// round entry to `agent-review.md`. What stops it is only its artifact being
/// rewritten under it (`WorkflowStatus::can_explain`) or the same target
/// already explaining. See `docs/workflows.md` → *Parallel rounds*.
async fn start_explainer(
    app: &tauri::AppHandle,
    state: &GuiState,
    launch: ExplainerLaunch,
) -> Result<String, String> {
    let ExplainerLaunch {
        project,
        slug,
        target,
        depth,
        interactive,
        focus,
        detail,
        agent,
        cols,
        rows,
    } = launch;
    let key = item_key(&project, &slug);
    let _claim = claim_launch_key(state, format!("{}#{}", key, target))?;
    crate::launch_stage(app, &key, "read", None);
    let mut meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    if meta.repo_path.trim().is_empty() {
        return Err("This item has no repository path — set repoPath in meta.json".to_string());
    }
    // Picks the agent for this spawn only: nothing here writes `meta.json`.
    launch_agent(state, agent.as_deref(), &mut meta)?;
    if !meta.status.can_explain(
        target,
        &meta.phase,
        meta.review.as_ref().map(|r| r.return_status),
    ) {
        return Err(if target == ReviewTarget::ExplainPlan {
            format!(
                "The plan is not settled yet ('{}') — explain it once it is written",
                meta.status
            )
        } else {
            format!(
                "There is no settled change to explain yet ('{}') — wait until the code is written",
                meta.status
            )
        });
    }
    if target.needs_plan() && !has_plan_content(state, &project, &slug) {
        return Err("This item has no plan yet — there is nothing to read".to_string());
    }
    let report = state
        .backend
        .read_workflow_doc(
            &project,
            &slug,
            clash::infrastructure::fs::workflows::AGENT_REVIEW_FILE,
        )
        .unwrap_or_default();
    let mut file = state
        .backend
        .load_workflow_explainers(&project, &slug)
        .map_err(e2s)?;
    // Two explainers on one target would overwrite the same document pair.
    let live = live_session_ids(state);
    let busy = clash::application::workflow::explainer_states(
        &file,
        &clash::application::workflow::all_agent_reviews(&report),
        &[],
    )
    .iter()
    .any(|e| {
        e.target == target
            && e.node.is_empty()
            && clash::application::workflow::explainer_running(
                e,
                live.contains(&e.session_id),
                now_ms(),
            )
    });
    if busy {
        return Err(format!(
            "{}{}#{} — this explanation is already being written",
            ALREADY_LAUNCHING, key, target
        ));
    }

    let review = WorkflowReview {
        target,
        depth,
        publish: ReviewPublish::Local,
        return_status: meta.status,
        round: clash::application::workflow::next_review_round(&report, target.as_str()),
        interactive: interactive
            .or_else(|| clash::application::workflow::interaction_param(&meta.interaction_default)),
        focus: focus.map(|f| f.trim().to_string()).unwrap_or_default(),
        detail: detail
            .filter(|d| *d != clash::domain::workflow::ExplainDetail::Unknown)
            .unwrap_or_else(|| {
                clash::domain::workflow::ExplainDetail::parse(
                    &state.config.get().workflows.explain_detail,
                )
            }),
        started_at: now_ms(),
        ..Default::default()
    };
    let cwd = meta
        .worktree
        .clone()
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| meta.repo_path.clone());
    let session_id = uuid::Uuid::now_v7().to_string();

    // Recorded before the spawn, like every launch: a record whose session
    // never appears simply stops counting as running after the grace.
    crate::launch_stage(app, &key, "record", None);
    clash::application::workflow::record_explainer(
        &mut file,
        clash::domain::workflow::WorkflowExplainer {
            target,
            round: review.round,
            session_id: session_id.clone(),
            started_at: review.started_at,
            iteration: meta.iteration,
            ..Default::default()
        },
    );
    state
        .backend
        .write_workflow_explainers(&project, &slug, &file)
        .map_err(e2s)?;

    // The changes explanation of a waved item explains the waves in review
    // (and is kept per wave); the plan explanation stays whole.
    let explain_waves = if target == ReviewTarget::ExplainDiff {
        wave_review_clause(state, &project, &slug, &meta, target)
    } else {
        String::new()
    };
    let explain_repos = repos_clause(
        &meta,
        &slug,
        &state.backend.workflows_dir().join(&project).join(&slug),
    );
    crate::launch_stage(app, &key, "spawn", None);
    let spawned = spawn_item_session(
        state,
        ItemSessionSpawn {
            project: &project,
            slug: &slug,
            session_id: &session_id,
            name: &clash::application::workflow::workflow_session_name(
                &meta,
                &slug,
                &clash::application::workflow::review_job(&review),
            ),
            meta: &meta,
            cwd: &cwd,
            cols,
            rows,
            round: Default::default(),
            team: None,
        },
        |item_dir| {
            clash::application::workflow::build_review_prompt(
                item_dir,
                &review,
                meta.mode,
                &state
                    .config
                    .get()
                    .workflow_delegation(clash::domain::entities::AgentKind::parse(&meta.agent)),
            ) + &explain_waves
                + &explain_repos
                + &state.config.get().ticket_links_clause()
        },
    )
    .await;
    if let Err(e) = spawned {
        // Drop only this launch's record, re-read so a record written since
        // (the other target's) survives.
        if let Ok(mut fresh) = state.backend.load_workflow_explainers(&project, &slug) {
            fresh
                .explainers
                .retain(|x| !(x.session_id == session_id && x.node.is_empty()));
            if let Err(e2) = state
                .backend
                .write_workflow_explainers(&project, &slug, &fresh)
            {
                tracing::warn!("explainer rollback failed for {}/{}: {}", project, slug, e2);
            }
        }
        return Err(e);
    }
    Ok(session_id)
}

/// Forget an explainer's record — the way out when its session is alive but
/// will never write its round entry (it stopped, or is waiting on a question
/// nobody will answer). The session itself is left alone, like `End round`.
#[tauri::command]
pub(crate) fn end_workflow_explainer(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    target: ReviewTarget,
    node: Option<String>,
) -> Result<(), String> {
    let node = node.unwrap_or_default();
    let mut file = state
        .backend
        .load_workflow_explainers(&project, &slug)
        .map_err(e2s)?;
    file.explainers
        .retain(|e| !(e.target == target && e.node == node));
    state
        .backend
        .write_workflow_explainers(&project, &slug, &file)
        .map_err(e2s)
}

// ── Drill-down explanations ─────────────────────────────────────────────

/// Every level of one explanation tree, with what is expanded, stale and
/// diveable derived. See `application::explain_tree`.
#[tauri::command]
pub(crate) fn get_workflow_explain_tree(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    target: ReviewTarget,
    // A signed-off wave's frozen copy instead of the live document.
    wave: Option<String>,
) -> Result<Vec<clash::domain::workflow::ExplainLevel>, String> {
    let raw = clash::infrastructure::fs::workflows::read_explain_levels(
        &state.backend.workflows_dir(),
        &project,
        &slug,
        target,
        wave.as_deref(),
    )
    .map_err(e2s)?;
    Ok(clash::application::explain_tree::build_tree(&raw))
}

/// One level's markdown or HTML (`form` = `md` | `html`); `node` empty is the
/// overview. Tauri commands map 1:1 onto the frontend's named invoke args.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) fn get_workflow_explain_node(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    target: ReviewTarget,
    node: String,
    form: String,
    view: Option<String>,
    wave: Option<String>,
) -> Result<String, String> {
    clash::infrastructure::fs::workflows::read_explain_node_doc(
        &state.backend.workflows_dir(),
        &project,
        &slug,
        target,
        &node,
        &form,
        view.as_deref(),
        wave.as_deref(),
    )
    .map_err(e2s)
}

/// How a dive was started: queued into a session that already holds the
/// code (`warm`), or a fresh one.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DiveStart {
    session_id: String,
    warm: bool,
}

/// The live session that drew `target`'s overview and is idle now — the
/// warm path for a dive. An explainer's is its finished top-level record; a
/// drift round's is the reviewer session once it has handed the item back.
fn warm_dive_session(
    meta: &clash::domain::workflow::WorkflowMeta,
    target: ReviewTarget,
    states: &[clash::domain::workflow::ExplainerState],
    live: &HashSet<String>,
) -> Option<String> {
    let sid = if target == ReviewTarget::Drift {
        let review = meta.review.as_ref()?;
        if review.target != ReviewTarget::Drift || meta.status == WorkflowStatus::Reviewing {
            return None;
        }
        meta.session_id.clone()?
    } else {
        let top = states
            .iter()
            .find(|e| e.target == target && e.node.is_empty() && e.finished)?;
        top.session_id.clone()
    };
    (!sid.is_empty() && live.contains(&sid)).then_some(sid)
}

/// Explain one more level of an explanation: the part `node` of `target`'s
/// tree. Writes only that part's three files and appends no round, so it
/// never touches the item's status or its other agents.
///
/// The follow-up goes into the explainer session that drew the overview when
/// it is still alive and idle — it has already read the code, which is the
/// whole cost of a dive — and into a fresh session otherwise.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) async fn start_workflow_dive(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    target: ReviewTarget,
    node: String,
    focus: Option<String>,
    agent: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<DiveStart, String> {
    let node = node.trim().to_string();
    let key = item_key(&project, &slug);
    let _claim = claim_launch_key(&state, format!("{}#{}#{}", key, target, node))?;
    let mut meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    if meta.repo_path.trim().is_empty() {
        return Err("This item has no repository path — set repoPath in meta.json".to_string());
    }
    // A drift dive reads the plan and the change: settled like a diff's.
    let artifact = if target == ReviewTarget::Drift {
        ReviewTarget::ExplainDiff
    } else {
        target
    };
    if !meta.status.can_explain(
        artifact,
        &meta.phase,
        meta.review.as_ref().map(|r| r.return_status),
    ) {
        return Err(format!(
            "What this explains is being rewritten right now ('{}') — dive once it settles",
            meta.status
        ));
    }
    let root = state.backend.workflows_dir();
    let raw = clash::infrastructure::fs::workflows::read_explain_levels(
        &root, &project, &slug, target, None,
    )
    .map_err(e2s)?;
    clash::application::explain_tree::can_dive(
        target,
        &node,
        &clash::application::explain_tree::build_tree(&raw),
    )?;

    let report = state
        .backend
        .read_workflow_doc(
            &project,
            &slug,
            clash::infrastructure::fs::workflows::AGENT_REVIEW_FILE,
        )
        .unwrap_or_default();
    let mut file = state
        .backend
        .load_workflow_explainers(&project, &slug)
        .map_err(e2s)?;
    let live = live_session_ids(&state);
    let now = now_ms();
    let states = clash::application::workflow::explainer_states(
        &file,
        &clash::application::workflow::all_agent_reviews(&report),
        &[(target, raw)],
    );
    if states.iter().any(|e| {
        e.target == target
            && e.node == node
            && clash::application::workflow::explainer_running(e, live.contains(&e.session_id), now)
    }) {
        return Err(format!(
            "{}{}#{}#{} — this part is already being explained",
            ALREADY_LAUNCHING, key, target, node
        ));
    }
    // The overview round itself may be writing the critical parts' levels.
    if target != ReviewTarget::Drift
        && states.iter().any(|e| {
            e.target == target
                && e.node.is_empty()
                && clash::application::workflow::explainer_running(
                    e,
                    live.contains(&e.session_id),
                    now,
                )
        })
    {
        return Err(format!(
            "{}{}#{} — the overview is still being drawn; dive once it lands",
            ALREADY_LAUNCHING, key, target
        ));
    }

    let item_dir = root
        .join(&project)
        .join(&slug)
        .to_string_lossy()
        .into_owned();
    let cfg = state.config.get();
    let delegation =
        cfg.workflow_delegation(clash::domain::entities::AgentKind::parse(&meta.agent));
    let focus = focus.map(|f| f.trim().to_string()).unwrap_or_default();
    let prompt = clash::application::workflow::build_dive_prompt(
        &item_dir,
        target,
        &node,
        &focus,
        meta.mode,
        &delegation,
    ) + &cfg.ticket_links_clause();
    let iteration = meta.iteration;
    let record = |session_id: &str| clash::domain::workflow::WorkflowExplainer {
        target,
        session_id: session_id.to_string(),
        started_at: now,
        iteration,
        node: node.clone(),
        ..Default::default()
    };

    if let Some(sid) = warm_dive_session(&meta, target, &states, &live) {
        clash::application::workflow::record_explainer(&mut file, record(&sid));
        state
            .backend
            .write_workflow_explainers(&project, &slug, &file)
            .map_err(e2s)?;
        let queued = state.prompt_queue.lock().unwrap().enqueue(&sid, &prompt);
        if queued.is_ok() {
            tracing::info!(
                "explain dive {}#{}#{} queued into {}",
                key,
                target,
                node,
                sid
            );
            return Ok(DiveStart {
                session_id: sid,
                warm: true,
            });
        }
        // A full queue falls through to a fresh session.
        file.explainers
            .retain(|e| !(e.target == target && e.node == node));
    }

    launch_agent(&state, agent.as_deref(), &mut meta)?;
    let cwd = meta
        .worktree
        .clone()
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| meta.repo_path.clone());
    let session_id = uuid::Uuid::now_v7().to_string();
    crate::launch_stage(&app, &key, "record", None);
    clash::application::workflow::record_explainer(&mut file, record(&session_id));
    state
        .backend
        .write_workflow_explainers(&project, &slug, &file)
        .map_err(e2s)?;
    crate::launch_stage(&app, &key, "spawn", None);
    let spawned = spawn_item_session(
        &state,
        ItemSessionSpawn {
            project: &project,
            slug: &slug,
            session_id: &session_id,
            name: &clash::application::workflow::workflow_session_name(
                &meta,
                &slug,
                &format!("explain part {}", node),
            ),
            meta: &meta,
            cwd: &cwd,
            cols,
            rows,
            round: Default::default(),
            team: None,
        },
        |_| prompt.clone(),
    )
    .await;
    if let Err(e) = spawned {
        if let Ok(mut fresh) = state.backend.load_workflow_explainers(&project, &slug) {
            fresh.explainers.retain(|x| x.session_id != session_id);
            if let Err(e2) = state
                .backend
                .write_workflow_explainers(&project, &slug, &fresh)
            {
                tracing::warn!("dive rollback failed for {}/{}: {}", project, slug, e2);
            }
        }
        return Err(e);
    }
    tracing::info!(
        "explain dive {}#{}#{} spawned as {}",
        key,
        target,
        node,
        session_id
    );
    Ok(DiveStart {
        session_id,
        warm: false,
    })
}

/// True when `plan.md` has something in it — a plan review with no plan would
/// just have the reviewer report that back after a full session spawn.
fn has_plan_content(state: &GuiState, project: &str, slug: &str) -> bool {
    state
        .backend
        .read_workflow_doc(
            project,
            slug,
            clash::infrastructure::fs::workflows::PLAN_FILE,
        )
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

/// Put a review round's item back where it came from without waiting for the
/// agent — the escape hatch for a reviewer that died or was killed mid-round.
/// Without it a crashed reviewer would wedge the item in `reviewing` with its
/// Approve button disabled, which is exactly the dead-end the gating choice
/// risks.
#[tauri::command]
pub(crate) fn cancel_workflow_review(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
) -> Result<clash::domain::workflow::WorkflowMeta, String> {
    let mut meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    if meta.status != WorkflowStatus::Reviewing {
        return Err("This item is not in a review round".to_string());
    }
    // Fall back to diff-review rather than trusting a missing/unknown return
    // status: it is the state every mode can sit in.
    let back = meta
        .review
        .as_ref()
        .map(|r| r.return_status)
        .filter(|s| !matches!(s, WorkflowStatus::Unknown | WorkflowStatus::Reviewing))
        .unwrap_or(WorkflowStatus::DiffReview);
    meta.status = back;
    state
        .backend
        .write_workflow_meta(&project, &slug, &meta)
        .map_err(e2s)?;
    seed_local(&state, &project, &slug, back);
    Ok(meta)
}

// ── PR lifecycle (gh) ───────────────────────────────────────────────────

/// Map forge errors to the GUI degradation contract: `gh-unavailable:` /
/// `gh-unauthenticated:` prefixes disable PR buttons with a setup hint, and
/// `forge-unsupported:` explains a repo whose forge clash can't drive. The
/// `gh-` spelling is a frontend contract, kept even though the tool name now
/// rides in the error.
fn forge_err(e: clash::domain::forge::ForgeError) -> String {
    use clash::domain::forge::ForgeError;
    match e {
        ForgeError::NotInstalled(tool) => format!("gh-unavailable: {} CLI not installed", tool),
        ForgeError::NotAuthenticated(m) => format!("gh-unauthenticated: {}", m),
        ForgeError::Unsupported(m) => format!("forge-unsupported: {}", m),
        ForgeError::Other(m) => m,
    }
}

/// The directory gh commands run in: the item's worktree, else its repo.
fn pr_dir(meta: &clash::domain::workflow::WorkflowMeta) -> Result<String, String> {
    let dir = meta
        .worktree
        .clone()
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| meta.repo_path.clone());
    if dir.is_empty() {
        Err("No repository directory recorded for this item".to_string())
    } else {
        Ok(dir)
    }
}

/// The item's PR stack: whether stacking is on (item override over the
/// global setting, GitHub only) and, when it is, the ordered stack or why the
/// PRs do not order into one. Reads only recorded branches — no forge call,
/// so a stale record degrades to "no stack" rather than failing anything.
fn item_stack(
    state: &GuiState,
    meta: &clash::domain::workflow::WorkflowMeta,
) -> (
    bool,
    Result<Option<clash::domain::workflow::PrStack>, String>,
) {
    use clash::application::pr_stack;
    let has_prs = meta
        .pr
        .iter()
        .chain(&meta.linked_prs)
        .any(|p| !p.url.is_empty());
    let global = state.config.get().workflows.pr_stacking;
    // Decided before the forge is resolved, so an item that could never
    // stack costs no remote lookup.
    let wanted = match meta.pr_stacking.as_str() {
        "on" => true,
        "off" => false,
        _ => global,
    };
    let Ok(dir) = pr_dir(meta) else {
        return (false, Ok(None));
    };
    if !has_prs
        || !wanted
        || !pr_stack::stacking_enabled(&meta.pr_stacking, global, state.forge_for_dir(&dir).kind())
    {
        return (false, Ok(None));
    }
    let inputs = pr_stack::stack_inputs(meta);
    (
        true,
        pr_stack::order_stack(&inputs).map_err(|e| e.to_string()),
    )
}

/// What the item's own change builds on when stacking is on for it
/// (`pr_stack::item_stack_base`): `None` when stacking is off, else the
/// parent layer's head (`Ok(None)` for a bottom layer) or why it is unclear.
/// The item's repository is its primary PR's, else its `origin` remote's.
async fn item_stack_base_for(
    state: &GuiState,
    meta: &clash::domain::workflow::WorkflowMeta,
) -> Option<Result<Option<clash::application::pr_stack::StackBase>, String>> {
    use clash::application::pr_stack;
    let global = state.config.get().workflows.pr_stacking;
    let wanted = match meta.pr_stacking.as_str() {
        "on" => true,
        "off" => false,
        _ => global,
    };
    let dir = pr_dir(meta).ok()?;
    if !wanted
        || !pr_stack::stacking_enabled(&meta.pr_stacking, global, state.forge_for_dir(&dir).kind())
    {
        return None;
    }
    let repo_of = |url: &str| {
        clash::application::forge_url::parse_link(url)
            .map(|l| l.slug())
            .unwrap_or_default()
    };
    let inputs = pr_stack::stack_inputs(meta);
    let primary = meta
        .pr
        .as_ref()
        .map(|p| p.url.as_str())
        .filter(|u| !u.is_empty());
    let item_repo = match primary {
        Some(url) => repo_of(url),
        None => crate::output_within(
            tokio::process::Command::new("git")
                .args(["remote", "get-url", "origin"])
                .current_dir(&dir),
            crate::TOOL_TIMEOUT,
        )
        .await
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            clash::application::forge_url::remote_slug(&String::from_utf8_lossy(&o.stdout))
        })
        .unwrap_or_default(),
    };
    Some(
        pr_stack::item_stack_base(&inputs, primary, &item_repo, &meta.branch)
            .map_err(|e| e.to_string()),
    )
}

/// Create a draft PR for the item's branch via `gh pr create --draft`,
/// record it in meta, and move the item to `pr-draft`.
#[tauri::command]
pub(crate) async fn workflow_create_pr(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    title: Option<String>,
    body: Option<String>,
) -> Result<clash::domain::workflow::WorkflowMeta, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    if clash::infrastructure::workspace::is_workspace_home(&meta.repo_path) {
        return Err(
            "workspace-item: this item spans repositories — its agent opens the PRs, each from its repository's worktree"
                .into(),
        );
    }
    let dir = pr_dir(&meta)?;
    // An explicit diff base wins; with stacking on, a new layer goes on top
    // of its parent, and a parent nobody can name is asked for, not guessed.
    let base = if !meta.base.trim().is_empty() {
        meta.base.clone()
    } else {
        match item_stack_base_for(&state, &meta).await {
            Some(Ok(Some(b))) => b.branch,
            Some(Err(why)) => return Err(format!("stack-unclear: {why}")),
            _ => crate::origin_default_branch(&dir).await,
        }
    };
    let pr_title = title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| meta.title.clone());
    // An explicit body wins; otherwise transcribe the item's plan rather than
    // opening an empty PR (which is what a bare `unwrap_or_default()` did).
    let pr_body = body.filter(|b| !b.trim().is_empty()).unwrap_or_else(|| {
        state
            .backend
            .read_workflow_doc(
                &project,
                &slug,
                clash::infrastructure::fs::workflows::PLAN_FILE,
            )
            .ok()
            .and_then(|plan| {
                clash::application::workflow::pr_body_from_plan(
                    &plan,
                    meta.iteration,
                    meta.review_round,
                )
            })
            .unwrap_or_default()
    });

    let forge = state.forge_for_dir(&dir);
    let view = tauri::async_runtime::spawn_blocking(move || {
        forge.create_draft(Path::new(&dir), &pr_title, &pr_body, Some(&base))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(forge_err)?;

    let mut meta = reload_meta(&state, &project, &slug)?;
    clash::application::workflow::merge_pr_view(&mut meta, &view, now_ms());
    if !meta.status.is_working() && meta.status.can_transition_to(WorkflowStatus::PrDraft) {
        meta.status = WorkflowStatus::PrDraft;
    }
    state
        .backend
        .write_workflow_meta(&project, &slug, &meta)
        .map_err(e2s)?;
    seed_local(&state, &project, &slug, meta.status);
    Ok(meta)
}

/// Refresh the recorded PR state from `gh pr view` — the primary *and* every
/// linked PR. Throttled in-memory (30s unless `force`); meta is written only
/// when something changed, so polling never feeds the FS watcher. The item
/// then **follows its primary PR** (`status_after_pr_refresh`): observed
/// MERGED moves it to `done` (once every wave is signed off), observed
/// open-and-not-a-draft moves a `pr-draft`
/// item to `pr-ready`. Linked PRs are tracked, never drivers, with one
/// exception: an item that has *only* linked PRs has no primary to drive it,
/// so all of them merging closes it (see `linked_only_all_merged`). A linked
/// PR that fails to refresh keeps its previous state (best-effort, like the
/// unanswered count).
#[tauri::command]
pub(crate) async fn refresh_workflow_pr(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    force: bool,
) -> Result<clash::domain::workflow::WorkflowMeta, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    let primary = meta.pr.clone().filter(|p| !p.url.is_empty());
    if primary.is_none() && meta.linked_prs.is_empty() {
        return Err("No PR recorded for this item".to_string());
    }

    // In-memory throttle: several viewports polling the same item collapse
    // into one gh call per window.
    {
        let mut checked = state.pr_checked.lock().unwrap();
        let key = (project.clone(), slug.clone());
        let now = now_ms();
        if !force && checked.get(&key).is_some_and(|t| now - t < 30_000) {
            return Ok(meta);
        }
        checked.insert(key, now);
    }

    let dir = pr_dir(&meta)?;
    // Prefer the number (from the record, or derived from the URL), then the
    // branch — a URL-only record must still be refreshable, it is the state
    // the agent contract deliberately produces.
    let primary_selector = primary.as_ref().map(|pr| {
        let number = clash::application::workflow::recorded_pr_number(pr);
        let selector = if number > 0 {
            number.to_string()
        } else {
            meta.branch.clone()
        };
        (selector, clash::application::workflow::recorded_pr_repo(pr))
    });
    // A linked PR lives in another repository, so every call about it is
    // scoped by the `owner/repo` its URL names; an unparseable URL is skipped
    // (nothing to ask gh about).
    let linked_ids: Vec<(usize, String, u64)> = meta
        .linked_prs
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            clash::application::forge_url::parse_pr_url(&p.url).map(|(repo, n)| (i, repo, n))
        })
        .collect();

    type LinkedRefresh = (usize, clash::domain::forge::ChangeView, Option<u64>);
    let forge = state.forge_for_dir(&dir);
    let dir_owned = dir.clone();
    let linked_urls: Vec<String> = meta.linked_prs.iter().map(|p| p.url.clone()).collect();
    let (primary_result, linked_results, linked_errors) =
        tauri::async_runtime::spawn_blocking(move || {
            let d = Path::new(&dir_owned);
            let primary = primary_selector.map(|(selector, repo)| {
                forge.view(d, &selector, repo.as_deref()).map(|view| {
                    // Best-effort: a failed count keeps the previous value rather
                    // than failing the refresh — a button label, not PR state.
                    let unanswered = (view.number > 0)
                        .then(|| {
                            forge
                                .unanswered_review_comments(d, view.number, repo.as_deref())
                                .ok()
                        })
                        .flatten();
                    (view, unanswered)
                })
            });
            // Linked PRs are asked about side by side: on an item with ten of
            // them, one after another (two `gh` calls each) is half a minute of a
            // stale list. A few at a time, so a big item does not trip GitHub's
            // secondary rate limit.
            const AT_ONCE: usize = 6;
            let mut linked: Vec<LinkedRefresh> = Vec::new();
            let mut errors: Vec<(usize, String)> = Vec::new();
            for chunk in linked_ids.chunks(AT_ONCE) {
                let answers: Vec<_> = std::thread::scope(|scope| {
                    let jobs: Vec<_> = chunk
                        .iter()
                        .map(|(i, repo, n)| {
                            let forge = &forge;
                            scope.spawn(move || {
                                let view = forge.view(d, &n.to_string(), Some(repo));
                                let unanswered = view.as_ref().ok().and_then(|_| {
                                    forge.unanswered_review_comments(d, *n, Some(repo)).ok()
                                });
                                (*i, view, unanswered)
                            })
                        })
                        .collect();
                    jobs.into_iter().filter_map(|j| j.join().ok()).collect()
                });
                for (i, view, unanswered) in answers {
                    match view {
                        Ok(view) => linked.push((i, view, unanswered)),
                        Err(e) => errors.push((i, e.to_string())),
                    }
                }
            }
            (primary, linked, errors)
        })
        .await
        .map_err(|e| e.to_string())?;
    // `gh` took seconds; fold its answers onto the file as it is now.
    let mut meta = reload_meta(&state, &project, &slug)?;
    // What failed this time, by URL — the list says which PR is stale and
    // why, instead of showing its last known state as if it were current.
    let mut failures: std::collections::BTreeMap<String, String> = linked_errors
        .into_iter()
        .filter_map(|(i, e)| linked_urls.get(i).map(|u| (u.clone(), e)))
        .collect();

    let mut changed = false;
    if let Some(result) = primary_result {
        let (view, unanswered) = match result {
            Ok(ok) => ok,
            Err(e) => {
                if let Some(pr) = primary.as_ref() {
                    failures.insert(pr.url.clone(), e.to_string());
                }
                state
                    .pr_errors
                    .lock()
                    .unwrap()
                    .insert((project.clone(), slug.clone()), failures);
                return Err(forge_err(e));
            }
        };
        // Only onto the PR that was asked about: one attached or replaced
        // while gh answered keeps its record, and the next poll reads it.
        let asked = primary.as_ref().map_or("", |p| p.url.as_str());
        let now = meta.pr.as_ref().map_or("", |p| p.url.as_str());
        if asked == now {
            changed |= clash::application::workflow::merge_pr_view(&mut meta, &view, now_ms());
            if let (Some(n), Some(pr)) = (unanswered, meta.pr.as_mut()) {
                if pr.unanswered_comments != Some(n) {
                    pr.unanswered_comments = Some(n);
                    changed = true;
                }
            }
        }
    }
    for (i, view, unanswered) in linked_results {
        // By URL: the list may have changed while gh answered.
        let Some(pr) = linked_urls
            .get(i)
            .and_then(|url| meta.linked_prs.iter_mut().find(|p| &p.url == url))
        else {
            continue;
        };
        changed |= clash::application::workflow::fold_pr_view(pr, &view, now_ms());
        if let Some(n) = unanswered {
            if pr.unanswered_comments != Some(n) {
                pr.unanswered_comments = Some(n);
                changed = true;
            }
        }
    }
    state
        .pr_errors
        .lock()
        .unwrap()
        .insert((project.clone(), slug.clone()), failures);
    // Decided on the merged record, not on this cycle's views: a state that was
    // observed earlier but could not move the item then (a round was in
    // flight) still moves it now.
    let item_dir = state.backend.workflows_dir().join(&project).join(&slug);
    let waves_open = match load_wave_plan(&item_dir) {
        None => false,
        Some(Ok(plan)) => !clash::application::waves::remaining(&plan, &meta.waves).is_empty(),
        Some(Err(_)) => true,
    };
    if let Some(next) = clash::application::workflow::status_after_pr_refresh(&meta, waves_open) {
        meta.status = next;
        changed = true;
    }
    if changed {
        state
            .backend
            .write_workflow_meta(&project, &slug, &meta)
            .map_err(e2s)?;
        seed_local(&state, &project, &slug, meta.status);
    }
    Ok(meta)
}

/// Post the latest agent-review round to the item's PR as one comment.
///
/// This is the recovery path for a round whose findings stayed local — a
/// `local` round the human decided is worth sharing, or a
/// `respond-pr-comments` round that found nothing to answer. Publishing was
/// previously only choosable at launch, so getting findings onto the PR
/// afterwards meant burning a whole new review round.
///
/// `prs` is the scope pick: which of the item's PRs the round goes to. A
/// multi-repo item's round covered the whole change, so posting it to every
/// PR is legitimate — and so is posting it to the one repo it actually found
/// something in. Omitting the pick means the primary.
#[tauri::command]
pub(crate) async fn publish_workflow_review(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    prs: Option<Vec<String>>,
) -> Result<PublishOutcome, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    let targets = clash::application::workflow::select_prs(&meta, prs.as_deref())?;
    let report = state
        .backend
        .read_workflow_doc(
            &project,
            &slug,
            clash::infrastructure::fs::workflows::AGENT_REVIEW_FILE,
        )
        .map_err(e2s)?;
    let (round, section) = clash::application::workflow::latest_agent_review_section(&report)
        .ok_or_else(|| "This item has no agent review round to post".to_string())?;
    let body = format!(
        "### clash · agent review round {}\n\n{}",
        round,
        section
            .strip_prefix(&format!("## Review {}", round))
            .map(|rest| {
                // Drop the duplicated heading line, keep everything after it.
                rest.split_once('\n')
                    .map(|(_, b)| b)
                    .unwrap_or("")
                    .to_string()
            })
            .unwrap_or(section)
    );
    let (jobs, mut failed) = plan_pr_jobs(&targets)?;
    let dir = pr_dir(&meta)?;
    let forge = state.forge_for_dir(&dir);
    let dir_owned = dir.clone();
    // Every target is attempted: one repository's `gh` failure must not
    // decide whether the round reached the others.
    let results: Vec<(String, Result<(), String>)> =
        tauri::async_runtime::spawn_blocking(move || {
            let d = Path::new(&dir_owned);
            jobs.into_iter()
                .map(|(_, url, number, repo)| {
                    let r = forge
                        .comment(d, number, repo.as_deref(), &body)
                        .map_err(|e| e.to_string());
                    (url, r)
                })
                .collect()
        })
        .await
        .map_err(|e| e.to_string())?;
    let mut posted = Vec::new();
    for (url, r) in results {
        match r {
            Ok(()) => posted.push(url),
            Err(e) => failed.push(format!("{}: {}", url, e)),
        }
    }
    // Nothing posted: the round is still unpublished, so this is a failure
    // rather than a partial success to report.
    if posted.is_empty() {
        return Err(failed
            .into_iter()
            .next()
            .unwrap_or_else(|| "The review round could not be posted".to_string()));
    }
    Ok(PublishOutcome {
        round,
        posted,
        failed,
    })
}

/// What `publish_workflow_review` did: the round it posted and, per PR,
/// where it landed and where it didn't.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PublishOutcome {
    round: u32,
    posted: Vec<String>,
    failed: Vec<String>,
}

/// One PR job: the record to write back afterwards (`None` = the primary),
/// the PR's URL and number, and the `owner/repo` a linked PR's `gh` call must
/// be scoped to.
type PrJob = (Option<usize>, String, u64, Option<String>);
/// The same job, with what the forge said about it.
type PrJobResult = (Option<usize>, String, u64, Result<(), String>);

/// Turn a scope selection into forge-callable jobs, plus the targets that
/// could not be resolved at all.
///
/// Two rules live here so both PR-scoped commands share them. A URL-only
/// record's number comes from parsing the URL — the one forge-specific step,
/// which is why `select_prs` (pure, in the application layer) leaves it to
/// the caller. Every PR — primary included — is scoped by the `--repo` its
/// URL names (see [`recorded_pr_repo`]).
///
/// A primary whose number cannot be told is the *recoverable* case: it errors
/// with the machine prefix the GUI turns into "paste the PR URL", since
/// re-attaching the primary is a thing the human can do. A linked one becomes
/// a reported failure instead — the action still runs for the rest.
fn plan_pr_jobs(
    targets: &[clash::application::workflow::SelectedPr],
) -> Result<(Vec<PrJob>, Vec<String>), String> {
    let mut jobs = Vec::new();
    let mut unresolved = Vec::new();
    for t in targets {
        let parsed = clash::application::forge_url::parse_pr_url(&t.url);
        // The URL wins over the recorded number (see `recorded_pr_number`).
        let number = match parsed.as_ref() {
            Some((_, n)) if *n > 0 => *n,
            _ => t.number,
        };
        if number == 0 {
            if t.primary {
                return Err(format!(
                    "pr-number-unknown: cannot tell the PR number from '{}'",
                    t.url
                ));
            }
            unresolved.push(format!("{}: cannot tell the PR number from the URL", t.url));
            continue;
        }
        let repo = parsed.map(|(r, _)| r);
        jobs.push((t.index, t.url.clone(), number, repo));
    }
    Ok((jobs, unresolved))
}

/// Flip draft PRs to ready-for-review (`gh pr ready`) — the validation act.
///
/// `prs` is the human's scope pick (URLs of PRs this item tracks); omitting
/// it means the primary alone. Multi-repo work is why the scope exists:
/// "ready for review" is a statement about one repository's change, and
/// flipping all three at once is a release, not a step — so which ones is a
/// decision, never a default.
///
/// The status only advances when the **primary** flips: linked PRs never
/// drive an item's status, so a linked-only flip records the new draft state
/// and leaves the item where it is.
#[tauri::command]
pub(crate) async fn mark_workflow_pr_ready(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    prs: Option<Vec<String>>,
) -> Result<MarkReadyOutcome, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    // Identity-shaped failures carry machine prefixes (`no-pr:` /
    // `pr-number-unknown:`): the frontend turns them into "paste the PR URL"
    // prompts that attach and retry, so a data gap never dead-ends the user.
    let targets = clash::application::workflow::select_prs(&meta, prs.as_deref())?;
    let (flips, mut failed) = plan_pr_jobs(&targets)?;
    let dir = pr_dir(&meta)?;
    let forge = state.forge_for_dir(&dir);
    let dir_owned = dir.clone();
    // Every flip is attempted: one repo's `gh` failure must not decide the
    // other repos' outcome, and the report says which is which.
    let results: Vec<PrJobResult> = tauri::async_runtime::spawn_blocking(move || {
        let d = Path::new(&dir_owned);
        flips
            .into_iter()
            .map(|(index, url, number, repo)| {
                let r = forge
                    .mark_ready(d, number, repo.as_deref())
                    .map_err(|e| e.to_string());
                (index, url, number, r)
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())?;

    // The flips happened on the forge; record them on the file as it is now.
    let mut meta = reload_meta(&state, &project, &slug)?;
    let mut flipped: Vec<String> = Vec::new();
    let mut primary_flipped = false;
    for (index, url, number, result) in results {
        let record = match index {
            None => meta.pr.as_mut().filter(|p| p.url == url),
            Some(_) => meta.linked_prs.iter_mut().find(|p| p.url == url),
        };
        let Some(pr) = record else { continue };
        match result {
            Ok(()) => {
                pr.number = number; // heal a URL-only record while we're writing anyway
                pr.draft = false;
                pr.last_checked_at = now_ms();
                if index.is_none() {
                    primary_flipped = true;
                }
                flipped.push(url);
            }
            Err(e) => failed.push(format!("{}: {}", url, e)),
        }
    }
    // Nothing flipped: there is no state change to record and no partial
    // outcome to report, so this is the forge's error, surfaced as one.
    if flipped.is_empty() {
        return Err(failed
            .into_iter()
            .next()
            .unwrap_or_else(|| "No pull request could be marked ready".to_string()));
    }
    // Only the primary advances the item — the documented invariant that keeps
    // a five-repo item from reaching `pr-ready` on its smallest change.
    // Never under a working agent: `reviewing → pr-ready` is the reviewer's
    // hand-back edge, and taking it here would leave a live round unrecorded.
    if primary_flipped
        && !meta.status.is_working()
        && meta.status.can_transition_to(WorkflowStatus::PrReady)
    {
        meta.status = WorkflowStatus::PrReady;
    }
    state
        .backend
        .write_workflow_meta(&project, &slug, &meta)
        .map_err(e2s)?;
    seed_local(&state, &project, &slug, meta.status);
    Ok(MarkReadyOutcome {
        meta,
        flipped,
        failed,
    })
}

/// What `mark_workflow_pr_ready` did: the updated meta plus which PRs flipped
/// and which failed. Best-effort per PR — one repository's `gh` failure never
/// rolls back another's flip, so both lists are reported.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MarkReadyOutcome {
    meta: clash::domain::workflow::WorkflowMeta,
    flipped: Vec<String>,
    failed: Vec<String>,
}

/// Attach an existing PR by URL (e.g. one the agent created, sniffed from
/// terminal output). Works without gh — state stays unknown until a refresh
/// succeeds.
#[tauri::command]
pub(crate) async fn attach_workflow_pr(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    url: String,
) -> Result<clash::domain::workflow::WorkflowMeta, String> {
    let (_repo, number) = clash::application::forge_url::parse_pr_url(&url)
        .ok_or_else(|| format!("Not a GitHub PR URL: {}", url))?;
    let mut meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    let pr = meta.pr.get_or_insert_with(Default::default);
    pr.url = url.trim().to_string();
    pr.number = number;
    // Attach doubles as the recovery path for identity-shaped PR errors, so
    // it must never move an item BACKWARDS: re-attaching at `pr-ready` (whose
    // → pr-draft edge is legal) keeps the status.
    if meta.status != WorkflowStatus::PrReady
        && !meta.status.is_working()
        && meta.status.can_transition_to(WorkflowStatus::PrDraft)
    {
        meta.status = WorkflowStatus::PrDraft;
    }
    state
        .backend
        .write_workflow_meta(&project, &slug, &meta)
        .map_err(e2s)?;
    seed_local(&state, &project, &slug, meta.status);

    // Best-effort detail fill; ignored when the forge tool is unavailable.
    let dir = pr_dir(&meta)?;
    let selector = number.to_string();
    let repo = meta
        .pr
        .as_ref()
        .and_then(clash::application::workflow::recorded_pr_repo);
    let forge = state.forge_for_dir(&dir);
    if let Ok(Ok(view)) = tauri::async_runtime::spawn_blocking(move || {
        forge.view(Path::new(&dir), &selector, repo.as_deref())
    })
    .await
    .map(|r| r.map_err(forge_err))
    {
        let mut fresh = reload_meta(&state, &project, &slug)?;
        // Only while the attached PR is still the item's primary.
        if fresh.pr.as_ref().is_some_and(|p| p.url == url.trim())
            && clash::application::workflow::merge_pr_view(&mut fresh, &view, now_ms())
        {
            meta = fresh;
            state
                .backend
                .write_workflow_meta(&project, &slug, &meta)
                .map_err(e2s)?;
        }
    }
    Ok(meta)
}

/// Link a PR from *another* repository to this item (a backend/frontend/
/// contract split lands as several PRs; the item tracks all of them). The
/// linked list never drives the item's status — that stays the primary PR's
/// job, which is also why this command, unlike `attach_workflow_pr`, touches
/// no status at all.
#[tauri::command]
pub(crate) async fn attach_workflow_linked_pr(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    url: String,
) -> Result<clash::domain::workflow::WorkflowMeta, String> {
    let url = url.trim().to_string();
    let (repo, number) = clash::application::forge_url::parse_pr_url(&url)
        .ok_or_else(|| format!("Not a GitHub PR URL: {}", url))?;
    let mut meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    // Identity is `owner/repo#number` (two URL spellings of one PR must not
    // create two rows) — refuse duplicates of the primary or of the list.
    let same = |u: &str| {
        clash::application::forge_url::parse_pr_url(u)
            .is_some_and(|(r, n)| r == repo && n == number)
    };
    if meta.pr.as_ref().is_some_and(|p| same(&p.url)) {
        return Err("That PR is already this item's primary PR".to_string());
    }
    if meta.linked_prs.iter().any(|p| same(&p.url)) {
        return Err("That PR is already linked to this item".to_string());
    }
    meta.linked_prs.push(clash::domain::workflow::WorkflowPr {
        url: url.clone(),
        number,
        ..Default::default()
    });
    state
        .backend
        .write_workflow_meta(&project, &slug, &meta)
        .map_err(e2s)?;
    seed_local(&state, &project, &slug, meta.status);

    // Best-effort detail fill (state, draft) — ignored when gh is
    // unavailable; the next refresh heals it, same as the primary attach.
    if let Ok(dir) = pr_dir(&meta) {
        let forge = state.forge_for_dir(&dir);
        let selector = number.to_string();
        let scope = repo.clone();
        if let Ok(Ok(view)) = tauri::async_runtime::spawn_blocking(move || {
            forge.view(Path::new(&dir), &selector, Some(&scope))
        })
        .await
        {
            meta = reload_meta(&state, &project, &slug)?;
            if let Some(pr) = meta.linked_prs.iter_mut().find(|p| p.url == url) {
                clash::application::workflow::fold_pr_view(pr, &view, now_ms());
                state
                    .backend
                    .write_workflow_meta(&project, &slug, &meta)
                    .map_err(e2s)?;
            }
        }
    }
    Ok(meta)
}

/// Unlink a linked PR (by its recorded URL). The PR itself is untouched —
/// this only stops clash from tracking it on this item.
#[tauri::command]
pub(crate) fn remove_workflow_linked_pr(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    url: String,
) -> Result<clash::domain::workflow::WorkflowMeta, String> {
    let mut meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    let before = meta.linked_prs.len();
    meta.linked_prs.retain(|p| p.url != url);
    if meta.linked_prs.len() == before {
        return Err(format!("No linked PR with URL {}", url));
    }
    state
        .backend
        .write_workflow_meta(&project, &slug, &meta)
        .map_err(e2s)?;
    seed_local(&state, &project, &slug, meta.status);
    Ok(meta)
}

// ── Share & export ──────────────────────────────────────────────────────

/// The tracker, chat and notify settings, as one row for Settings →
/// Connections and the share dialog.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ShareSettings {
    notify_webhook: String,
    /// `[trackers]`: `jira` | `linear` | `none`.
    primary_tracker: String,
    jira_site: String,
    jira_prefixes: String,
    /// How each tool is reached: `agent` | `clash`.
    jira_via: String,
    jira_skill: String,
    jira_email: String,
    /// Secrets never reach the webview: only whether one is stored.
    jira_token_set: bool,
    linear_workspace: String,
    linear_prefixes: String,
    linear_via: String,
    linear_skill: String,
    linear_key_set: bool,
    slack_via: String,
    slack_skill: String,
    /// A webhook URL is a credential: anyone holding it can post.
    slack_webhook_set: bool,
    discord_via: String,
    discord_skill: String,
    discord_webhook_set: bool,
}

fn share_settings(state: &GuiState) -> ShareSettings {
    let cfg = state.config.get();
    let (j, l, c) = (&cfg.trackers.jira, &cfg.trackers.linear, &cfg.chat);
    let t = |s: &str| s.trim().to_string();
    ShareSettings {
        notify_webhook: t(&cfg.workflows.notify_webhook),
        primary_tracker: t(&cfg.trackers.primary),
        jira_site: t(&j.site),
        jira_prefixes: t(&j.prefixes),
        jira_via: t(&j.via),
        jira_skill: t(&j.skill),
        jira_email: t(&j.email),
        jira_token_set: !j.api_token.trim().is_empty(),
        linear_workspace: t(&l.workspace),
        linear_prefixes: t(&l.prefixes),
        linear_via: t(&l.via),
        linear_skill: t(&l.skill),
        linear_key_set: !l.api_key.trim().is_empty(),
        slack_via: t(&c.slack.via),
        slack_skill: t(&c.slack.skill),
        slack_webhook_set: !c.slack.webhook.trim().is_empty(),
        discord_via: t(&c.discord.via),
        discord_skill: t(&c.discord.skill),
        discord_webhook_set: !c.discord.webhook.trim().is_empty(),
    }
}

#[tauri::command]
pub(crate) fn get_workflow_share_settings(state: State<'_, GuiState>) -> ShareSettings {
    share_settings(&state)
}

/// What [`set_workflow_share_settings`] changes: a named field is set, an
/// absent one keeps its value.
#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct SharePatch {
    notify_webhook: Option<String>,
    primary_tracker: Option<String>,
    jira_site: Option<String>,
    jira_prefixes: Option<String>,
    jira_via: Option<String>,
    jira_skill: Option<String>,
    jira_email: Option<String>,
    jira_api_token: Option<String>,
    linear_workspace: Option<String>,
    linear_prefixes: Option<String>,
    linear_via: Option<String>,
    linear_skill: Option<String>,
    linear_api_key: Option<String>,
    slack_via: Option<String>,
    slack_skill: Option<String>,
    slack_webhook: Option<String>,
    discord_via: Option<String>,
    discord_skill: Option<String>,
    discord_webhook: Option<String>,
}

/// Patch the tracker, chat and notify settings. A value equal to the schema
/// default is reset (the key leaves config.toml) rather than written out.
#[tauri::command]
pub(crate) fn set_workflow_share_settings(
    state: State<'_, GuiState>,
    change: SharePatch,
) -> Result<ShareSettings, String> {
    use clash::application::trackers;
    let mut sets: Vec<(&str, serde_json::Value)> = Vec::new();
    let mut resets: Vec<&str> = Vec::new();
    let mut url_setting = |key: &'static str, value: Option<String>| -> Result<(), String> {
        let Some(value) = value else { return Ok(()) };
        let value = value.trim().to_string();
        if value.is_empty() {
            resets.push(key);
        } else if !clash::infrastructure::webhook::valid_url(&value) {
            return Err("Not an http(s) URL".to_string());
        } else {
            sets.push((key, serde_json::Value::String(value)));
        }
        Ok(())
    };
    url_setting("chat.slack.webhook", change.slack_webhook)?;
    url_setting("chat.discord.webhook", change.discord_webhook)?;
    // A bare host is accepted and stored with its scheme: clash posts to it,
    // and the link template is read from it.
    url_setting(
        "trackers.jira.site",
        change.jira_site.map(|v| match v.trim() {
            "" => String::new(),
            t if t.contains("://") => t.to_string(),
            t => format!("https://{}", t),
        }),
    )?;
    if let Some(ws) = change.linear_workspace {
        let ws = ws.trim().to_string();
        if ws.is_empty() {
            resets.push("trackers.linear.workspace");
        } else if trackers::linear_template(&ws).is_none() {
            return Err(format!(
                "Not a Linear workspace: '{}' — use its slug (acme) or a linear.app URL",
                ws
            ));
        } else {
            sets.push(("trackers.linear.workspace", serde_json::Value::String(ws)));
        }
    }
    let mut prefix_setting = |key: &'static str, value: Option<String>| {
        let Some(value) = value else { return };
        let joined = trackers::parse_prefixes(&value).join(", ");
        if joined.is_empty() {
            resets.push(key);
        } else {
            sets.push((key, serde_json::Value::String(joined)));
        }
    };
    prefix_setting("trackers.jira.prefixes", change.jira_prefixes);
    prefix_setting("trackers.linear.prefixes", change.linear_prefixes);
    if let Some(primary) = change.primary_tracker {
        let primary = primary.trim().to_ascii_lowercase();
        match primary.as_str() {
            "jira" => resets.push("trackers.primary"),
            "linear" | "none" => {
                sets.push(("trackers.primary", serde_json::Value::String(primary)))
            }
            other => return Err(format!("Unknown tracker '{}'", other)),
        }
    }
    let mut text_setting = |key: &'static str, value: Option<String>| {
        let Some(value) = value else { return };
        let value = value.trim().to_string();
        if value.is_empty() {
            resets.push(key);
        } else {
            sets.push((key, serde_json::Value::String(value)));
        }
    };
    text_setting("trackers.jira.email", change.jira_email);
    text_setting("trackers.jira.api_token", change.jira_api_token);
    text_setting("trackers.jira.skill", change.jira_skill);
    text_setting("trackers.linear.api_key", change.linear_api_key);
    text_setting("trackers.linear.skill", change.linear_skill);
    text_setting("chat.slack.skill", change.slack_skill);
    text_setting("chat.discord.skill", change.discord_skill);
    let mut via_setting = |key: &'static str, value: Option<String>| -> Result<(), String> {
        let Some(value) = value else { return Ok(()) };
        let value = value.trim().to_ascii_lowercase();
        match value.as_str() {
            "agent" => resets.push(key),
            "clash" => sets.push((key, serde_json::Value::String(value))),
            other => return Err(format!("Unknown value '{}': agent or clash", other)),
        }
        Ok(())
    };
    via_setting("trackers.jira.via", change.jira_via)?;
    via_setting("trackers.linear.via", change.linear_via)?;
    via_setting("chat.slack.via", change.slack_via)?;
    via_setting("chat.discord.via", change.discord_via)?;
    if let Some(notify) = change.notify_webhook {
        let notify = notify.trim().to_ascii_lowercase();
        if !["off", "slack", "discord"].contains(&notify.as_str()) {
            return Err(format!("Unknown notify destination '{}'", notify));
        }
        if notify == "off" {
            resets.push("workflows.notify_webhook");
        } else {
            sets.push((
                "workflows.notify_webhook",
                serde_json::Value::String(notify),
            ));
        }
    }
    if !sets.is_empty() {
        state.config.set_json(&sets).map_err(|e| e.to_string())?;
    }
    if !resets.is_empty() {
        state
            .config
            .reset_values(&resets)
            .map_err(|e| e.to_string())?;
    }
    Ok(share_settings(&state))
}

/// Compose the share document for an item — the exact markdown every
/// destination sends, built by the pure core builder so the dialog's preview
/// *is* the payload. The diff is only read when the caller asked for it.
#[tauri::command]
pub(crate) async fn build_workflow_share(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    sections: clash::application::workflow_share::ShareSections,
) -> Result<String, String> {
    let meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    let read = |doc: &str| {
        state
            .backend
            .read_workflow_doc(&project, &slug, doc)
            .unwrap_or_default()
    };
    let plan = if sections.plan {
        read(clash::infrastructure::fs::workflows::PLAN_FILE)
    } else {
        String::new()
    };
    let review_md = if sections.timeline {
        read(clash::infrastructure::fs::workflows::REVIEW_FILE)
    } else {
        String::new()
    };
    let agent_md = if sections.reviews {
        read(clash::infrastructure::fs::workflows::AGENT_REVIEW_FILE)
    } else {
        String::new()
    };
    let annotations = if sections.annotations {
        state
            .backend
            .load_workflow_annotations(&project, &slug)
            .map(|f| f.annotations)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let diff = if sections.diff {
        workflow_diff_text(&state, &project, &slug, None)
            .await
            .unwrap_or_default()
    } else {
        String::new()
    };
    use clash::domain::workflow::ReviewTarget;
    use clash::infrastructure::fs::workflows as wf;
    // The explanations' overview write-ups, legacy file names included.
    let explanation = |on: bool, target: ReviewTarget| {
        if !on {
            return String::new();
        }
        wf::read_explain_node_doc(
            &state.backend.workflows_dir(),
            &project,
            &slug,
            target,
            "",
            "md",
            None,
            None,
        )
        .unwrap_or_default()
    };
    let explain_plan = explanation(sections.explain_plan, ReviewTarget::ExplainPlan);
    let explain_diff = explanation(sections.explain_diff, ReviewTarget::ExplainDiff);
    let drift = explanation(sections.drift, ReviewTarget::Drift);
    let handoff = if sections.handoff {
        read(wf::HANDOFF_FILE)
    } else {
        String::new()
    };
    Ok(clash::application::workflow_share::build_share_markdown(
        &clash::application::workflow_share::ShareInput {
            meta: &meta,
            project: &project,
            slug: &slug,
            plan: &plan,
            review_md: &review_md,
            agent_review_md: &agent_md,
            annotations: &annotations,
            diff: &diff,
            explain_plan: &explain_plan,
            explain_diff: &explain_diff,
            drift: &drift,
            handoff: &handoff,
        },
        &sections,
    ))
}

/// POST a share document to the configured Slack/Discord webhook. Returns
/// whether the message was truncated to the service's size limit. Only ever
/// called from the share dialog's explicit send — never automatically.
#[tauri::command]
pub(crate) async fn share_workflow_webhook(
    state: State<'_, GuiState>,
    kind: String,
    text: String,
) -> Result<bool, String> {
    use clash::infrastructure::webhook::{self, WebhookKind};
    let kind = WebhookKind::parse(&kind).ok_or_else(|| format!("Unknown webhook '{}'", kind))?;
    let cfg = state.config.get();
    let url = match kind {
        WebhookKind::Slack => cfg.chat.slack.webhook.clone(),
        WebhookKind::Discord => cfg.chat.discord.webhook.clone(),
    };
    if url.trim().is_empty() {
        return Err(format!(
            "no {} webhook configured — set it in Settings → Connections",
            kind.as_str()
        ));
    }
    tauri::async_runtime::spawn_blocking(move || webhook::send(kind, &url, &text))
        .await
        .map_err(|e| e.to_string())?
}

/// POST a share document as one comment on a ticket, through clash's own
/// client for `tracker` (`jira`: wiki markup, Jira's limit; `linear`:
/// markdown through the GraphQL API). Returns whether it was truncated. Only
/// ever called from the share dialog's explicit send — never automatically.
#[tauri::command]
pub(crate) async fn share_workflow_ticket(
    state: State<'_, GuiState>,
    tracker: String,
    ticket: String,
    text: String,
) -> Result<bool, String> {
    use clash::application::trackers::TrackerKind;
    let cfg = state.config.get();
    match TrackerKind::parse(&tracker) {
        Some(TrackerKind::Jira) => {
            let t = &cfg.trackers.jira;
            let base = clash::application::trackers::jira_template(&t.site)
                .map(|tpl| tpl.trim_end_matches("/browse/{key}").to_string())
                .unwrap_or_default();
            let (email, token) = (t.email.clone(), t.api_token.clone());
            if base.is_empty() || email.trim().is_empty() || token.trim().is_empty() {
                return Err(
                    "Jira is not configured — set the site, email and API token in Settings → \
                     Connections"
                        .to_string(),
                );
            }
            tauri::async_runtime::spawn_blocking(move || {
                clash::infrastructure::jira::post_comment(&base, &email, &token, &ticket, &text)
            })
            .await
            .map_err(|e| e.to_string())?
        }
        Some(TrackerKind::Linear) => {
            let key = cfg.trackers.linear.api_key.clone();
            if key.trim().is_empty() {
                return Err(
                    "Linear is not configured — set the API key in Settings → Connections"
                        .to_string(),
                );
            }
            tauri::async_runtime::spawn_blocking(move || {
                clash::infrastructure::linear::post_comment(&key, &ticket, &text)
            })
            .await
            .map_err(|e| e.to_string())?
        }
        None => Err(format!("Unknown tracker '{}'", tracker)),
    }
}

/// Hand a share document to a Claude Code session.
///
/// The third transport, next to the webhook and the trackers' API tokens, and the
/// only one that can reach a destination clash has no client for: whatever the
/// session's own skills and MCP servers can post to. clash's part is
/// deliberately small — write the document where the session can read it,
/// launch the session with the destination stated, and get out of the way. No
/// credentials pass through clash, and the payload is still exactly the
/// markdown the dialog previewed.
///
/// `skill` is optional. Naming one routes the post through it; with none, the
/// session is told to use whatever it has connected. Requiring a skill made
/// "I already have MCP access to this destination" the one case this transport
/// could not serve, which is most of the reason to want it.
///
/// The document is written under the clash data dir, not the item directory:
/// the item's files are an agent-facing contract, and a share payload is not
/// part of it. Returns the session id so the caller can open the tab.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) async fn share_workflow_via_agent(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    destination: String,
    skill: Option<String>,
    text: String,
    ticket: Option<String>,
    agent: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<String, String> {
    let skill = skill
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    // The destination is named in the prompt, so it must be one clash means:
    // an arbitrary string here would be an instruction the human never gave.
    let destination = match destination.as_str() {
        "jira" | "linear" | "slack" | "discord" => destination,
        other => return Err(format!("Unknown share destination '{}'", other)),
    };
    if text.trim().is_empty() {
        return Err("nothing to share".to_string());
    }
    let mut meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    // Not persisted: a share is not a round, so it does not re-point the item.
    launch_agent(&state, agent.as_deref(), &mut meta)?;

    // One file per send, named by item and stamp: a session that outlives the
    // click can still read what it was given, and two sends never collide.
    let dir = clash::infrastructure::config::Config::clash_data_dir().join("share");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot write the share payload: {}", e))?;
    // `load_workflow_meta` above resolved the item, which means the core
    // already rejected separators and `..` in both parts — they are safe as
    // one filename component here without a second sanitizer.
    let path = dir.join(format!("{}-{}-{}.md", project, slug, now_ms()));
    clash::infrastructure::fs::atomic::write_atomic(&path, text.as_bytes())
        .map_err(|e| format!("cannot write the share payload: {}", e))?;

    let ticket = ticket
        .map(|t| t.trim().to_uppercase())
        .filter(|t| !t.is_empty());
    let session_id = uuid::Uuid::now_v7().to_string();
    let job = format!("share to {}", destination);
    let cwd = meta
        .worktree
        .clone()
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| meta.repo_path.clone());
    let name = clash::application::workflow::workflow_session_name(&meta, &slug, &job);
    let payload = path.to_string_lossy().into_owned();
    let title = if meta.title.trim().is_empty() {
        slug.clone()
    } else {
        meta.title.clone()
    };
    spawn_item_session(
        &state,
        ItemSessionSpawn {
            project: &project,
            slug: &slug,
            session_id: &session_id,
            name: &name,
            meta: &meta,
            cwd: &cwd,
            cols,
            rows,
            round: Default::default(),
            team: None,
        },
        |_item_dir| {
            clash::application::workflow_share::share_prompt(
                skill.as_deref(),
                &destination,
                &payload,
                &title,
                ticket.as_deref(),
            )
        },
    )
    .await?;
    Ok(session_id)
}

/// Start a **discussion** about an item: a session with the item's context
/// that talks rather than works (`application::workflow::discussion_prompt`).
/// It parks nothing and writes no meta — like a share, it is not a round, so
/// the item keeps its status and its recorded agent while you talk.
#[tauri::command]
pub(crate) async fn start_workflow_discussion(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    topic: Option<String>,
    agent: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<String, String> {
    let mut meta = state
        .backend
        .load_workflow_meta(&project, &slug)
        .map_err(e2s)?;
    // Not persisted: a discussion does not re-point the item's agent.
    launch_agent(&state, agent.as_deref(), &mut meta)?;
    let session_id = uuid::Uuid::now_v7().to_string();
    let cwd = meta
        .worktree
        .clone()
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| meta.repo_path.clone());
    let name = clash::application::workflow::workflow_session_name(&meta, &slug, "discuss");
    let topic = topic
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    let prompt_meta = meta.clone();
    let repos = repos_clause(
        &meta,
        &slug,
        &state.backend.workflows_dir().join(&project).join(&slug),
    );
    spawn_item_session(
        &state,
        ItemSessionSpawn {
            project: &project,
            slug: &slug,
            session_id: &session_id,
            name: &name,
            meta: &meta,
            cwd: &cwd,
            cols,
            rows,
            round: Default::default(),
            team: None,
        },
        |item_dir| {
            // Top-level names only: the session gets a map, never the contents.
            let files: Vec<String> = std::fs::read_dir(item_dir)
                .map(|rd| {
                    rd.filter_map(Result::ok)
                        .map(|e| {
                            let name = e.file_name().to_string_lossy().into_owned();
                            if e.path().is_dir() {
                                format!("{name}/")
                            } else {
                                name
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            clash::application::workflow::discussion_prompt(
                &prompt_meta,
                &slug,
                item_dir,
                &files,
                topic.as_deref(),
                &repos,
            )
        },
    )
    .await?;
    Ok(session_id)
}

fn export_ext(format: &str) -> Result<&str, String> {
    match format {
        "md" | "html" => Ok(format),
        other => Err(format!("Unknown export format '{}'", other)),
    }
}

/// `<Downloads>/clash-<project>-<slug>.<ext>`, or `-2`, `-3`, … when taken.
/// The name is clash-derived, never caller-supplied.
fn free_export_path(project: &str, slug: &str, ext: &str) -> Result<std::path::PathBuf, String> {
    let dir = dirs::download_dir()
        .or_else(dirs::home_dir)
        .ok_or_else(|| "Cannot resolve a folder to export into".to_string())?;
    let base = clash::application::workflow_share::share_file_stem(project, slug);
    let mut path = dir.join(format!("{}.{}", base, ext));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{}-{}.{}", base, n, ext));
        n += 1;
    }
    Ok(path)
}

/// The path the export's save dialog opens on.
#[tauri::command]
pub(crate) fn default_share_export_path(
    project: String,
    slug: String,
    format: String,
) -> Result<String, String> {
    let ext = export_ext(&format)?;
    Ok(free_export_path(&project, &slug, ext)?
        .to_string_lossy()
        .into_owned())
}

/// Write an export (`.md` / `.html`) to `path`, the file the native save
/// dialog returned (which asked about overwriting); a fresh clash-named file
/// in Downloads when omitted. The path is checked (`validate_export_path`)
/// and gets the format's extension, so this stays an export command rather
/// than a generic write-any-file hole. Returns the written path.
#[tauri::command]
pub(crate) fn export_workflow_share(
    project: String,
    slug: String,
    format: String,
    content: String,
    path: Option<String>,
) -> Result<String, String> {
    let ext = export_ext(&format)?;
    let path = match path.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => clash::application::workflow_share::validate_export_path(p, ext)?,
        None => free_export_path(&project, &slug, ext)?,
    };
    if !path.parent().is_some_and(Path::is_dir) {
        return Err(format!("Not a folder: {}", path.display()));
    }
    clash::infrastructure::fs::atomic::write_atomic(&path, content.as_bytes())
        .map_err(|e| format!("Cannot write {}: {}", path.display(), e))?;
    Ok(path.to_string_lossy().into_owned())
}

// ── Skills (every agent CLI's skills, grouped by name) ──────────────────

use clash::domain::entities::AgentKind;

/// One skill as listed to the GUI: one row per name, one copy per agent CLI
/// whose skills folder exists. Model and chips: `gui/dist/skills-view.js`.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkillInfo {
    name: String,
    /// First `description:` line of the frontmatter (may be long; the GUI
    /// truncates for display).
    description: String,
    /// True when this skill is embedded in the clash binary (managed).
    managed: bool,
    copies: Vec<SkillCopy>,
}

/// One harness's copy of a skill.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkillCopy {
    /// `claude` | `omp` | `hermes`.
    agent: &'static str,
    /// Managed: `current` | `edited` | `outdated` | `missing`. Others: `present`.
    state: &'static str,
    /// Absolute path of the SKILL.md (empty when `missing`).
    path: String,
}

/// A skill's text for one harness, plus what the viewer marks.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkillText {
    text: String,
    path: String,
    /// Managed skills: the passages written for this harness only.
    passages: Vec<String>,
    /// This harness's tool names, highlighted where they appear.
    tokens: Vec<String>,
}

/// Each installed agent CLI with the folder clash installs its skills into.
pub(crate) fn skill_folders(state: &GuiState) -> Vec<(AgentKind, std::path::PathBuf)> {
    clash::infrastructure::skills::installed_folders(&state.agents().homes())
}

/// Every skill of every installed agent CLI, grouped by name, managed first.
#[tauri::command]
pub(crate) fn list_skills(state: State<'_, GuiState>) -> Vec<SkillInfo> {
    use clash::infrastructure::skills::{plan_install_in, SKILLS};
    let mut by_name: std::collections::BTreeMap<String, SkillInfo> = Default::default();
    for (kind, folder) in skill_folders(&state) {
        let plan = plan_install_in(&folder, kind);
        for skill in SKILLS {
            let name = skill.name.to_string();
            let has = |list: &Vec<String>| list.contains(&name);
            let state = if has(&plan.missing) {
                "missing"
            } else if has(&plan.locally_edited) {
                "edited"
            } else if has(&plan.outdated) {
                "outdated"
            } else {
                "current"
            };
            let path = if state == "missing" {
                String::new()
            } else {
                folder
                    .join(skill.name)
                    .join("SKILL.md")
                    .to_string_lossy()
                    .into_owned()
            };
            by_name
                .entry(name.clone())
                .or_insert_with(|| SkillInfo {
                    name,
                    description: clash::infrastructure::skill_catalog::skill_description(
                        skill.content,
                    ),
                    managed: true,
                    copies: Vec::new(),
                })
                .copies
                .push(SkillCopy {
                    agent: kind.as_str(),
                    state,
                    path,
                });
        }
        for (name, path) in clash::infrastructure::skill_catalog::skill_files(kind, &folder) {
            if SKILLS.iter().any(|s| s.name == name) {
                continue;
            }
            let info = by_name.entry(name.clone()).or_insert_with(|| SkillInfo {
                description: clash::infrastructure::skill_catalog::skill_description(
                    &std::fs::read_to_string(&path).unwrap_or_default(),
                ),
                name,
                managed: false,
                copies: Vec::new(),
            });
            if info.copies.iter().all(|c| c.agent != kind.as_str()) {
                info.copies.push(SkillCopy {
                    agent: kind.as_str(),
                    state: "present",
                    path: path.to_string_lossy().into_owned(),
                });
            }
        }
    }
    let mut out: Vec<SkillInfo> = by_name.into_values().collect();
    out.sort_by_key(|s| (!s.managed, s.name.clone()));
    out
}

/// One harness's copy of a skill for the viewer (`agent` defaults to
/// Claude Code). `name` is sanitized against traversal the same way workflow
/// components are.
#[tauri::command]
pub(crate) fn get_skill(
    state: State<'_, GuiState>,
    name: String,
    agent: Option<String>,
) -> Result<SkillText, String> {
    use clash::application::skill_template::{render_lines, TOKENS};
    if name.is_empty() || name.contains(['/', '\\', '\0']) || name == "." || name == ".." {
        return Err(format!("Invalid skill name: '{}'", name));
    }
    let kind = AgentKind::parse(agent.as_deref().unwrap_or_default());
    let folder = skill_folders(&state)
        .into_iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, f)| f)
        .ok_or_else(|| format!("{} is not installed", kind.as_str()))?;
    let path = clash::infrastructure::skill_catalog::skill_files(kind, &folder)
        .into_iter()
        .find(|(n, _)| *n == name)
        .map(|(_, p)| p)
        .ok_or_else(|| format!("{} has no skill '{}'", kind.as_str(), name))?;
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("Cannot read {}: {}", path.display(), e))?;
    let mut passages = Vec::new();
    let mut tokens = Vec::new();
    if let Some(skill) = clash::infrastructure::skills::SKILLS
        .iter()
        .find(|s| s.name == name)
    {
        let mut run: Vec<String> = Vec::new();
        for line in render_lines(skill.content, kind).unwrap_or_default() {
            if line.varies {
                run.push(line.text);
            } else if !run.is_empty() {
                passages.push(std::mem::take(&mut run).join("\n"));
            }
        }
        if !run.is_empty() {
            passages.push(run.join("\n"));
        }
        let h = clash::application::harness::of(kind);
        tokens = TOKENS
            .iter()
            .filter_map(|t| h.skill_token(t))
            .map(str::to_string)
            .collect();
    }
    Ok(SkillText {
        text,
        path: path.to_string_lossy().into_owned(),
        passages,
        tokens,
    })
}

// ── Check runs ──────────────────────────────────────────────────────────
//
// Several review/explain rounds over one iteration, then one change round for
// all of them, recorded in the item's clash-only `run.json` so a restart
// resumes them. The decisions are `clash::application::workflow_run`; these
// commands read the disk for it, persist its answer and launch what it asks
// for. The combined apply is the frontend's half: its note is composed from
// the rounds' findings there, like every other apply. Contract:
// docs/workflows.md → Check runs.

/// One pass this step launched, so the frontend can open its session.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LaunchedPass {
    session_id: String,
    target: ReviewTarget,
    publish: ReviewPublish,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunStepResult {
    run: clash::domain::workflow::RunFile,
    /// `none` | `apply`.
    action: &'static str,
    /// The rounds to apply, for `apply`.
    keys: Vec<String>,
    launched: Vec<LaunchedPass>,
    /// Another step on this item is running; this one did nothing.
    busy: bool,
    /// This step wrote `run.json` or launched something — the frontend's cue
    /// to refresh, and the reason a refresh-driven step cannot loop.
    changed: bool,
}

/// The run lock: one step per item at a time, so two drivers (a hand-back and
/// a refresh) can never both launch the same queued pass.
fn claim_run<'a>(state: &'a GuiState, project: &str, slug: &str) -> Option<LaunchClaim<'a>> {
    claim_launch_key(state, format!("{}!run", item_key(project, slug))).ok()
}

/// Read the run against the disk, persist what changed, and launch what it
/// asks for. Bounded: a launch settles in the next reconcile, which may then
/// ask for the following one.
async fn run_step(
    app: &tauri::AppHandle,
    state: &GuiState,
    project: &str,
    slug: &str,
    cols: u16,
    rows: u16,
) -> Result<RunStepResult, String> {
    use clash::application::workflow_run as wr;
    let Some(_lock) = claim_run(state, project, slug) else {
        return Ok(RunStepResult {
            busy: true,
            ..Default::default()
        });
    };
    let key = item_key(project, slug);
    let mut launched = Vec::new();
    let mut changed = false;
    for _ in 0..4 {
        let run = state
            .backend
            .load_workflow_run(project, slug)
            .map_err(e2s)?;
        if run.batch.is_none() {
            return Ok(RunStepResult {
                run,
                action: "none",
                launched,
                changed,
                ..Default::default()
            });
        }
        // Jev may hold an automatic apply back. Asked before meta is read for
        // reconcile, so no copy is held across the call.
        let vetoed = if run.batch.as_ref().is_some_and(|b| b.auto_apply) {
            let seen = state
                .backend
                .load_workflow_meta(project, slug)
                .map_err(e2s)?;
            crate::jev::run_vetoes(state, project, slug, &seen).await
        } else {
            Vec::new()
        };
        let meta = state
            .backend
            .load_workflow_meta(project, slug)
            .map_err(e2s)?;
        let md = state
            .backend
            .read_workflow_doc(
                project,
                slug,
                clash::infrastructure::fs::workflows::AGENT_REVIEW_FILE,
            )
            .unwrap_or_default();
        let rounds = clash::application::workflow::all_agent_reviews(&md);
        let explainers = clash::application::workflow::explainer_states(
            &state
                .backend
                .load_workflow_explainers(project, slug)
                .unwrap_or_default(),
            &rounds,
            // A run's passes are top-level rounds; dives never join one.
            &[],
        );
        let applied = wr::applied_keys(&meta);
        let (item_claimed, explainers_claimed) = {
            let held = state.launching.lock().unwrap();
            let explaining: Vec<ReviewTarget> = ReviewTarget::ALL
                .iter()
                .copied()
                .filter(|t| t.explains() && held.contains(&format!("{}#{}", key, t)))
                .collect();
            (held.contains(&key), explaining)
        };
        let busy = busy_session_ids(state);
        let (next, action) = wr::reconcile(
            &run,
            &wr::RunInput {
                status: meta.status,
                iteration: meta.iteration,
                review: meta.review.as_ref(),
                session_id: meta.session_id.as_deref(),
                rounds: &rounds,
                explainers: &explainers,
                applied_keys: &applied,
                item_claimed,
                explainers_claimed: &explainers_claimed,
                busy_sessions: &busy,
                vetoed: &vetoed,
                now: now_ms(),
            },
        );
        let mut run = next;
        if run
            != state
                .backend
                .load_workflow_run(project, slug)
                .map_err(e2s)?
        {
            {
                state
                    .backend
                    .write_workflow_run(project, slug, &run)
                    .map_err(e2s)?;
                changed = true;
            }
        }
        let indices = match action {
            wr::RunAction::None => {
                return Ok(RunStepResult {
                    run,
                    action: "none",
                    launched,
                    changed,
                    ..Default::default()
                })
            }
            wr::RunAction::Apply(keys) => {
                return Ok(RunStepResult {
                    run,
                    action: "apply",
                    keys,
                    launched,
                    changed,
                    ..Default::default()
                })
            }
            wr::RunAction::Launch(indices) => indices,
        };
        let Some(batch) = run.batch.clone() else {
            break;
        };
        for i in indices {
            // Recorded before the spawn: a crash between the two is what the
            // lost-launch rule recovers.
            let pass = wr::begin_launch(&mut run, batch.id, i, now_ms())?;
            {
                state
                    .backend
                    .write_workflow_run(project, slug, &run)
                    .map_err(e2s)?;
                changed = true;
            }
            let result = launch_review(
                app,
                state,
                ReviewLaunch {
                    project: project.to_string(),
                    slug: slug.to_string(),
                    depth: pass.depth,
                    publish: pass.publish,
                    interactive: batch.interactive,
                    // `plan`/`diff` are derived again by the launcher.
                    target: Some(pass.target),
                    pr_urls: Some(pass.pr_urls.clone()),
                    auto_apply: Some(batch.auto_apply),
                    focus: Some(pass.focus.clone()),
                    detail: pass.detail,
                    agent: Some(batch.agent.clone()).filter(|a| !a.is_empty()),
                    team: Some(pass.team.clone()).filter(|t| !t.is_empty()),
                    cols,
                    rows,
                },
            )
            .await;
            match result {
                Ok(session_id) => launched.push(LaunchedPass {
                    session_id,
                    target: pass.target,
                    publish: pass.publish,
                }),
                Err(e) if e.starts_with(ALREADY_LAUNCHING) => {
                    wr::requeue_launch(&mut run, batch.id, i)?;
                    {
                        state
                            .backend
                            .write_workflow_run(project, slug, &run)
                            .map_err(e2s)?;
                        changed = true;
                    }
                }
                Err(e) => {
                    tracing::warn!("check run {}: pass {} failed to launch: {}", key, i, e);
                    wr::fail_launch(&mut run, batch.id, i, &e)?;
                    {
                        state
                            .backend
                            .write_workflow_run(project, slug, &run)
                            .map_err(e2s)?;
                        changed = true;
                    }
                }
            }
        }
    }
    Ok(RunStepResult {
        run: state
            .backend
            .load_workflow_run(project, slug)
            .map_err(e2s)?,
        action: "none",
        launched,
        changed,
        ..Default::default()
    })
}

/// Start a check run over the item's current iteration and launch its first
/// passes.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) async fn workflow_run_start(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    passes: Vec<clash::application::workflow_run::PassSpec>,
    interactive: Option<bool>,
    auto_apply: bool,
    agent: Option<String>,
    by: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<RunStepResult, String> {
    {
        let Some(_lock) = claim_run(&state, &project, &slug) else {
            return Err(format!(
                "{}{}",
                ALREADY_LAUNCHING,
                item_key(&project, &slug)
            ));
        };
        let meta = state
            .backend
            .load_workflow_meta(&project, &slug)
            .map_err(e2s)?;
        let mut run = state
            .backend
            .load_workflow_run(&project, &slug)
            .map_err(e2s)?;
        clash::application::workflow_run::start_batch(
            &mut run,
            passes,
            clash::application::workflow_run::BatchStart {
                status: meta.status,
                iteration: meta.iteration,
                by: by.unwrap_or_else(|| "human".to_string()),
                interactive,
                auto_apply,
                agent: agent.unwrap_or_default(),
                now: now_ms(),
            },
        )?;
        state
            .backend
            .write_workflow_run(&project, &slug, &run)
            .map_err(e2s)?;
    }
    run_step(&app, &state, &project, &slug, cols, rows).await
}

/// Advance the item's check run: called after every hand-back, at startup and
/// whenever the item's files change.
#[tauri::command]
pub(crate) async fn workflow_run_step(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    cols: u16,
    rows: u16,
) -> Result<RunStepResult, String> {
    run_step(&app, &state, &project, &slug, cols, rows).await
}

/// Stop, skip, retry or dismiss — then advance, so a retry launches at once.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) async fn workflow_run_control(
    app: tauri::AppHandle,
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    batch: u32,
    control: clash::application::workflow_run::RunControl,
    cols: u16,
    rows: u16,
) -> Result<RunStepResult, String> {
    {
        let Some(_lock) = claim_run(&state, &project, &slug) else {
            return Err("busy: the check run is being updated — try again".to_string());
        };
        let mut run = state
            .backend
            .load_workflow_run(&project, &slug)
            .map_err(e2s)?;
        clash::application::workflow_run::control(&mut run, batch, control, now_ms())?;
        state
            .backend
            .write_workflow_run(&project, &slug, &run)
            .map_err(e2s)?;
    }
    run_step(&app, &state, &project, &slug, cols, rows).await
}

/// Claim the run's pending apply; returns the round keys it covers.
#[tauri::command]
pub(crate) fn workflow_run_begin_apply(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    batch: u32,
) -> Result<Vec<String>, String> {
    let Some(_lock) = claim_run(&state, &project, &slug) else {
        return Err("busy: the check run is being updated — try again".to_string());
    };
    let mut run = state
        .backend
        .load_workflow_run(&project, &slug)
        .map_err(e2s)?;
    let keys = clash::application::workflow_run::begin_apply(&mut run, batch, now_ms())?;
    state
        .backend
        .write_workflow_run(&project, &slug, &run)
        .map_err(e2s)?;
    Ok(keys)
}

/// The change round did not start: hand the apply back to the human, with why.
#[tauri::command]
pub(crate) fn workflow_run_abort_apply(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
    batch: u32,
    error: String,
) -> Result<(), String> {
    let Some(_lock) = claim_run(&state, &project, &slug) else {
        return Err("busy: the check run is being updated — try again".to_string());
    };
    let mut run = state
        .backend
        .load_workflow_run(&project, &slug)
        .map_err(e2s)?;
    clash::application::workflow_run::abort_apply(&mut run, batch, &error)?;
    state
        .backend
        .write_workflow_run(&project, &slug, &run)
        .map_err(e2s)
}

/// A human acted on the item: autopilot's budget starts over. Writes only
/// when there is something to reset, so a click never wakes the watcher.
#[tauri::command]
pub(crate) fn workflow_run_reset_autopilot(
    state: State<'_, GuiState>,
    project: String,
    slug: String,
) -> Result<(), String> {
    let Some(_lock) = claim_run(&state, &project, &slug) else {
        return Ok(());
    };
    let mut run = state
        .backend
        .load_workflow_run(&project, &slug)
        .map_err(e2s)?;
    if run.autopilot_steps == 0 {
        return Ok(());
    }
    run.autopilot_steps = 0;
    state
        .backend
        .write_workflow_run(&project, &slug, &run)
        .map_err(e2s)
}

#[cfg(test)]
mod workspace_diff_tests {
    use super::workspace_diff_text;
    use std::path::Path;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .args([
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .current_dir(dir)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        assert!(ok, "git {args:?} in {}", dir.display());
    }

    /// Two repositories of a workspace, each with a worktree on the item's
    /// branch: one diff, each file under its repository's name.
    #[tokio::test]
    async fn a_workspace_items_diff_covers_every_repository_under_its_name() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let ws = std::env::temp_dir().join(format!("clash-ws-{nanos}"));
        for (repo, file) in [("api", "src/auth.rs"), ("web", "app.ts")] {
            let main = ws.join(repo);
            std::fs::create_dir_all(main.join(Path::new(file).parent().unwrap())).unwrap();
            git(&main, &["init", "-q"]);
            std::fs::write(main.join(file), "one\n").unwrap();
            git(&main, &["add", "."]);
            git(&main, &["commit", "-q", "-m", "init"]);
            let wt = format!("../{repo}-worktrees/fix");
            git(&main, &["worktree", "add", "-q", "-b", "fix", &wt]);
            std::fs::write(ws.join(format!("{repo}-worktrees/fix")).join(file), "two\n").unwrap();
        }
        let meta = clash::domain::workflow::WorkflowMeta {
            repo_path: ws.to_string_lossy().into_owned(),
            branch: "fix".into(),
            base: "main".into(),
            ..Default::default()
        };
        let item_dir = ws.join("item");
        let diff = workspace_diff_text(&meta, "fix", &item_dir).await.unwrap();
        let parsed = clash::application::diff::parse_diff(&diff);
        let files: Vec<_> = parsed.files.iter().map(|f| f.new_path.as_str()).collect();
        assert_eq!(files, ["api/src/auth.rs", "web/app.ts"]);
        // Uncommitted work in the worktree counts, as in a one-repo item.
        assert!(diff.contains("+two"));
        let _ = std::fs::remove_dir_all(&ws);
    }
}

#[cfg(test)]
mod tests {
    use super::plan_pr_jobs;
    use clash::application::workflow::SelectedPr;

    /// The primary carries its URL's repo like a linked PR does: an item whose
    /// directory is not a git repository has no remote for a bare number to
    /// resolve against, so `gh pr ready 209` failed there.
    #[test]
    fn a_primary_pr_job_is_scoped_by_its_url_repo() {
        let (jobs, failed) = plan_pr_jobs(&[SelectedPr {
            index: None,
            url: "https://github.com/acme/tools/pull/209".into(),
            number: 0,
            primary: true,
        }])
        .unwrap();
        assert!(failed.is_empty());
        assert_eq!(jobs[0].2, 209);
        assert_eq!(jobs[0].3.as_deref(), Some("acme/tools"));
    }

    /// Every round clash starts, or queues, records the phase it runs in.
    ///
    /// Pinned against the source because the property is unreachable from a
    /// unit test (both writers need a live Tauri app and a real repo) and the
    /// failure is silent: the launch works, and only the *next* launch — a
    /// relaunch after the agent died, or the button that starts the queued
    /// round — picks the wrong phase. A code round launched as `revise`
    /// rewrites `plan.md` and hands the item back at `plan-review` with the
    /// change it was meant to fix still sitting in its PR.
    ///
    /// The status cannot stand in for it: `implementing` is reached from a
    /// plan approval and from a code change round alike, and
    /// `changes-requested` says a round is waiting without saying about what.
    /// No command writes a `meta.json` copy it held across an await.
    ///
    /// The file is co-edited by agents, the PR poll and other commands; a copy
    /// read before a slow step (`gh`, a checkout, a diff) and written after it
    /// writes away whatever landed meanwhile. That is how a PR poll undid an
    /// apply: the item fell back a stage and pointed at the finished reviewer
    /// instead of the agent just launched.
    #[test]
    fn no_command_writes_meta_it_read_before_an_await() {
        const SRC: &str = include_str!("workflows.rs");
        let code = SRC.split("\n#[cfg(test)]").next().unwrap();
        let mut offenders = Vec::new();
        for chunk in code
            .split("\nasync fn ")
            .chain(code.split("pub(crate) async fn "))
            .skip(1)
        {
            let name = chunk.split('(').next().unwrap_or("").to_string();
            let body = chunk.split("\n}\n").next().unwrap_or(chunk);
            let Some(load) = body.find("load_workflow_meta") else {
                continue;
            };
            let mut from = load;
            while let Some(w) = body[from..].find("write_workflow_meta") {
                let write = from + w;
                if let Some(a) = body[load..write].rfind(".await") {
                    let after = &body[load + a..write];
                    if !after.contains("reload_meta(") && !after.contains("fresh_meta(") {
                        offenders.push(name.clone());
                    }
                }
                from = write + 1;
            }
        }
        assert!(
            offenders.is_empty(),
            "re-read meta (reload_meta / fresh_meta) after the last await before writing it: {offenders:?}"
        );
    }

    #[test]
    fn a_round_records_the_phase_it_runs_in() {
        const SRC: &str = include_str!("workflows.rs");

        // The launch: the phase it was given, recorded in the same write as
        // the session id — the write that precedes the spawn.
        let launch = SRC
            .split_once("pub(crate) async fn start_workflow_agent(")
            .expect("start_workflow_agent")
            .1;
        let recorded = launch
            .find("meta.phase = phase.clone();")
            .expect("start_workflow_agent must record the phase it launches");
        let written = launch
            .find("write_workflow_meta")
            .expect("start_workflow_agent writes meta");
        assert!(
            recorded < written,
            "the phase must be recorded by the pre-spawn meta write, not after it"
        );

        // Request-changes queues a round that nothing has launched yet, so it
        // records the phase the launch button must use — derived from the
        // stage the changes were requested at, which is the only place that
        // still knows. Before the status write, which overwrites that stage.
        let req = SRC
            .split_once("pub(crate) async fn workflow_request_changes(")
            .expect("workflow_request_changes")
            .1;
        let derived = req
            .find("change_round_phase(meta.status)")
            .expect("request-changes must derive the phase from the stage it was called at");
        let parked = req
            .find("meta.status = WorkflowStatus::ChangesRequested;")
            .expect("request-changes parks the item");
        assert!(
            derived < parked,
            "the phase must be derived before the status is overwritten"
        );
    }

    /// An item with many PRs is refreshed side by side, and a PR the forge
    /// could not answer about is reported rather than shown as current.
    #[test]
    fn linked_prs_refresh_in_parallel_and_failures_are_recorded() {
        const SRC: &str = include_str!("workflows.rs");
        let refresh = SRC
            .split_once("pub(crate) async fn refresh_workflow_pr(")
            .expect("refresh_workflow_pr")
            .1;
        let refresh = &refresh[..refresh.find("\n}\n").expect("end of fn")];
        assert!(
            refresh.contains("linked_ids.chunks(AT_ONCE)"),
            "fetch in bounded batches"
        );
        assert!(
            refresh.contains("std::thread::scope"),
            "fetch each batch concurrently"
        );
        assert!(
            refresh.contains("Err(e) => errors.push((i, e.to_string()))"),
            "a failed fetch is kept, not dropped"
        );
        assert_eq!(
            refresh.matches(".pr_errors").count(),
            2,
            "errors are recorded on success and on a failed primary"
        );
        let list = SRC
            .split_once("pub(crate) async fn list_workflow_items(")
            .expect("list_workflow_items")
            .1;
        assert!(
            list.contains("item.pr_checked_at = state"),
            "the item says when it was checked"
        );
        assert!(
            list.contains("item.pr_errors = state"),
            "the item carries the failures"
        );
    }

    /// Every way of reaching done is cleaned up because the sweep hangs off
    /// the list refresh, not off one button; it touches only the item's own
    /// worktrees; and the on-demand run removes only what the backend's own
    /// scan approves — a path from the frontend is a pick, never a licence.
    #[test]
    fn worktree_cleanup_is_one_guarded_path() {
        const SRC: &str = include_str!("workflows.rs");
        let body = |name: &str| {
            let rest = SRC.split_once(name).expect(name).1;
            &rest[..rest.find("\n}\n").expect("end of fn")]
        };
        assert!(
            body("pub(crate) async fn list_workflow_items(")
                .contains("sweep_done_worktrees(&app, &state, &items)"),
            "the list refresh runs the done sweep"
        );
        let sweep = body("fn sweep_done_worktrees(");
        assert!(
            sweep.contains("cleanup_list(&meta, &slug, &item_dir)")
                && sweep.contains("spawn_blocking"),
            "only the item's own worktrees"
        );
        assert!(sweep.contains("wc::scan_pairs(") && sweep.contains("wc::run("));
        assert!(
            sweep.contains("seen.remove(&key)"),
            "a reopened item is cleaned again"
        );
        let run = body("pub(crate) async fn worktree_cleanup_run(");
        assert!(
            run.contains("wc::scan(&root, &guards, false)")
                && run.contains(".filter(|c| paths.contains(&c.path))"),
            "the run re-scans and filters the picks"
        );
        assert!(
            !run.contains("wc::remove("),
            "never a removal of a raw path"
        );
        // The item Remove dialog (the human ticked the worktree, uncommitted
        // count shown) stays the only forced removal outside the verdict.
        let forced = concat!("worktree_remove(", "Path::new(repo), wt, true)");
        assert!(SRC.matches(forced).count() <= 1);
    }

    /// A multi-wave launch is refused before anything exists: the pick is
    /// validated before the worktree is created (a refusal after it would
    /// leave a branch the next attempt trips over as `branch-exists:`), and
    /// recorded by the pre-spawn meta write, with the kickoff naming it.
    #[test]
    fn a_wave_pick_is_validated_before_the_worktree_and_recorded_before_the_spawn() {
        const SRC: &str = include_str!("workflows.rs");
        let launch = SRC
            .split_once("pub(crate) async fn start_workflow_agent(")
            .expect("start_workflow_agent")
            .1;
        let checked = launch
            .find("plan_wave_scope(\n            &meta,")
            .expect("the launch validates the wave pick");
        let worktree = launch
            .find("crate::create_worktree(")
            .expect("the launch creates the worktree");
        assert!(
            checked < worktree,
            "validate the waves before creating anything"
        );
        let recorded = launch
            .find("record_wave_scope(&mut meta, &cwd, ordered).await;")
            .expect("the launch records the scope");
        let written = launch
            .find("write_workflow_meta")
            .expect("start_workflow_agent writes meta");
        assert!(
            recorded < written,
            "the scope rides the pre-spawn meta write"
        );
        assert!(
            launch.contains("+ &waves_clause"),
            "the kickoff names the waves"
        );
        assert!(
            launch.contains("rollback.waves = rollback_waves;"),
            "a failed spawn restores the previous scope"
        );
    }

    /// Both agent launches must claim the item, and must *bind* the claim.
    ///
    /// Pinned against the source because neither property is reachable from a
    /// unit test (both commands need a live Tauri app and a real repo) and
    /// both fail silently: `let _ = claim_launch(…)` drops the guard on the
    /// spot, which reads exactly like the working version and disables the
    /// whole protection.
    ///
    /// What it protects: a first launch spends the better part of a minute
    /// checking out the item's worktree, and meta is written only once that
    /// finishes — so the item reads `draft` throughout and any rebuild of the
    /// action bar in between hands back a fresh, clickable "Start planning".
    /// The second launch then overwrites `sessionId`, orphaning a live agent
    /// nothing can reach, and leaves two agents editing one item's files.
    #[test]
    fn every_agent_launch_claims_the_item_first() {
        const SRC: &str = include_str!("workflows.rs");

        // The review command is a thin wrapper: its body is `launch_review`,
        // which the check-run driver also calls, so every pass claims too.
        for (cmd, claim_call) in [
            (
                "pub(crate) async fn start_workflow_agent(",
                "claim_launch(&state, &project, &slug)?",
            ),
            (
                "pub(crate) async fn launch_review(",
                "claim_launch(state, &project, &slug)?",
            ),
        ] {
            let body = SRC.split_once(cmd).expect(cmd).1;
            let claim = body
                .find(claim_call)
                .unwrap_or_else(|| panic!("{} must claim the launch", cmd));
            assert!(
                body[..claim].contains("let _claim ="),
                "{} must bind the claim — `let _` drops it immediately",
                cmd
            );
            // Before any write or spawn: a claim taken later leaves the whole
            // load_meta → create_worktree stretch unguarded, which is where
            // the entire minute is spent.
            for later in [
                "write_workflow_meta",
                "create_worktree",
                "spawn_item_session",
            ] {
                let at = body.find(later);
                assert!(
                    at.is_none_or(|at| claim < at),
                    "{} must claim before {}",
                    cmd,
                    later
                );
            }
        }
    }
}
