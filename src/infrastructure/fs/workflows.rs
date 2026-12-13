//! Filesystem IO for workflow items.
//!
//! Layout, rooted at the dedicated workflows directory (independent of the
//! scratch tree):
//!
//! ```text
//! <root>/<project>/<slug>/
//! ├── meta.json          # WorkflowMeta — status, PR info, timestamps
//! ├── plan.md            # the plan (freely editable)
//! ├── review.md          # append-only iteration audit trail (clash-written)
//! ├── agent-review.md    # append-only agent review rounds (agent-written)
//! ├── annotations.json   # AnnotationsFile — line-level diff comments
//! ├── decisions.json     # DecisionsFile — the hand-offs' decisions (clash-only)
//! └── history/<NNN>/     # per-iteration snapshots (diff.patch + annotations)
//! ```
//!
//! Unlike scratch notes, file *contents* are read and written here — these
//! are structured, clash-owned documents that the agent co-edits. Every
//! mutation goes through `write_atomic`; `project`/`slug` always pass
//! `sanitize_component`, so nothing can escape the root.

use crate::infrastructure::clock::now_ms;
use std::path::{Path, PathBuf};

use crate::domain::error::{DomainError, Result};
use crate::domain::workflow::{
    Annotation, AnnotationStatus, AnnotationsFile, NewWorkflowItem, PlanHistory, PlanRevision,
    WorkflowItem, WorkflowMeta,
};
use crate::infrastructure::fs::atomic::write_atomic;
use crate::infrastructure::fs::backend::sanitize_component;

pub const META_FILE: &str = "meta.json";
pub const PLAN_FILE: &str = "plan.md";
pub const REVIEW_FILE: &str = "review.md";
/// Agent-authored review rounds. Distinct from `review.md` (clash's own
/// append-only record of *human* decisions) so ownership of each file stays
/// unambiguous: the agent appends here, never there.
pub const AGENT_REVIEW_FILE: &str = "agent-review.md";
// ── The explainer's four documents ──────────────────────────────────────
//
// Two artifacts get explained — the plan (before the work exists) and the
// diff (after it lands) — and each explanation comes in two forms, because
// they answer the question differently and neither replaces the other:
//
// - a **markdown** document: prose and mermaid diagrams, the thing you read
//   top to bottom;
// - a **self-contained HTML page**: boxes, arrows, the repos and features it
//   touches — the high-level picture you take in at a glance.
//
// Written (overwritten — living documents, not logs) by the `clash-explain`
// skill, rendered by the GUI's two Explain tabs. `structure.md` and
// `blueprint.md` are the names these had before the pairs existed; they are
// still read so no existing item loses its explanation, and the constants
// naming them say `LEGACY_` — nothing writes those files, and the whole
// feature says "explain" everywhere else.
pub const EXPLAIN_PLAN_FILE: &str = "explain-plan.md";
pub const EXPLAIN_PLAN_HTML: &str = "explain-plan.html";
pub const EXPLAIN_DIFF_FILE: &str = "explain-diff.md";
pub const EXPLAIN_DIFF_HTML: &str = "explain-diff.html";
/// Legacy name of [`EXPLAIN_DIFF_FILE`].
pub const STRUCTURE_FILE: &str = "structure.md";
/// Legacy name of [`EXPLAIN_PLAN_FILE`].
pub const BLUEPRINT_FILE: &str = "blueprint.md";
/// The drift report: `plan.md` against what was built from it. Written by a
/// `drift` review round in the same two forms as an explanation — the prose
/// comparison and the drawn one — because a divergence is argued from the two
/// shapes side by side.
pub const DRIFT_FILE: &str = "drift.md";
pub const DRIFT_HTML: &str = "drift.html";
pub const ANNOTATIONS_FILE: &str = "annotations.json";
/// The executor's note to the human at the end of each phase, overwritten
/// every phase. Agent-written, read-only to clash.
pub const HANDOFF_FILE: &str = "handoff.md";
/// clash-only record of the decisions the hand-offs asked for — see
/// `application::decisions`.
pub const DECISIONS_FILE: &str = "decisions.json";
/// clash-only record of the explainer rounds launched alongside the item's
/// other agents — see `WorkflowExplainer`.
pub const EXPLAINERS_FILE: &str = "explainers.json";
/// Where each signed-off wave's documents are frozen: `waves/<id>/`.
pub const WAVE_DOCS_DIR: &str = "waves";
/// The stems whose documents are kept per wave.
pub const WAVE_DOC_STEMS: [&str; 2] = ["explain-diff", "drift"];
/// clash-only record of the check run in flight — see `RunBatch`.
pub const RUN_FILE: &str = "run.json";
/// Jev's cached answers for the item (clash-only, `application::jev`).
pub const JEV_FILE: &str = "jev.json";
/// The waves of a multi-wave item, written by the planner (plan phases) —
/// see `application::waves`. Absent on a single-task item.
pub const WAVES_FILE: &str = "waves.json";
pub const HISTORY_DIR: &str = "history";
/// Per-item plan revision store: `plan-history/index.json` + `NNNN.md`.
pub const PLAN_HISTORY_DIR: &str = "plan-history";
pub const PLAN_HISTORY_INDEX: &str = "index.json";

fn parse_err(msg: impl Into<String>) -> DomainError {
    DomainError::Parse(msg.into())
}

/// Sanitized absolute item directory. Does not check existence.
fn item_dir(root: &Path, project: &str, slug: &str) -> Result<PathBuf> {
    let project = sanitize_component(project)?;
    let slug = sanitize_component(slug)?;
    Ok(root.join(project).join(slug))
}

/// One item, as the list builds it (ids sanitized).
pub fn load_item(root: &Path, project: &str, slug: &str) -> Result<WorkflowItem> {
    let dir = existing_item_dir(root, project, slug)?;
    let project = dir
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let slug = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    build_item(root, &project, &slug)
}

/// Jev's cache for an item; an absent or unreadable one is empty (answers
/// are only an optimisation over asking again).
pub fn read_jev_cache(root: &Path, project: &str, slug: &str) -> crate::domain::workflow::JevCache {
    item_dir(root, project, slug)
        .ok()
        .and_then(|d| std::fs::read_to_string(d.join(JEV_FILE)).ok())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

/// Write Jev's cache when it changed (an unchanged write would wake the
/// watcher, which asks Jev for advice again).
pub fn write_jev_cache(
    root: &Path,
    project: &str,
    slug: &str,
    cache: &crate::domain::workflow::JevCache,
) -> Result<bool> {
    let dir = existing_item_dir(root, project, slug)?;
    if read_jev_cache(root, project, slug) == *cache {
        return Ok(false);
    }
    write_atomic(
        &dir.join(JEV_FILE),
        serde_json::to_string_pretty(cache)?.as_bytes(),
    )?;
    Ok(true)
}

/// Existing, sanitized item directory.
fn existing_item_dir(root: &Path, project: &str, slug: &str) -> Result<PathBuf> {
    let dir = item_dir(root, project, slug)?;
    if !dir.is_dir() {
        return Err(parse_err(format!(
            "No workflow item '{}/{}'",
            project, slug
        )));
    }
    Ok(dir)
}

// ── Listing ─────────────────────────────────────────────────────────────

/// Sorted iterations found under `history/` (zero-padded dir names).
fn list_history(dir: &Path) -> Vec<u32> {
    let mut iters: Vec<u32> = std::fs::read_dir(dir.join(HISTORY_DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_string_lossy().parse::<u32>().ok())
        .collect();
    iters.sort_unstable();
    iters
}

/// Count `open` annotations in an item dir (0 when the file is absent or
/// malformed — listing must never fail on one bad item).
fn count_open_annotations(dir: &Path) -> usize {
    let path = dir.join(ANNOTATIONS_FILE);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return 0;
    };
    match AnnotationsFile::parse(&raw) {
        Ok(file) => file
            .annotations
            .iter()
            .filter(|a| a.status == AnnotationStatus::Open)
            .count(),
        Err(e) => {
            tracing::warn!("malformed {}: {}", path.display(), e);
            0
        }
    }
}

/// Non-empty file check (an empty seeded `review.md` doesn't count as a
/// review yet).
fn has_content(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.len() > 0)
        .unwrap_or(false)
}

/// Build the runtime DTO for one item directory. Identity comes from the
/// directory names, never from `meta.json`.
fn build_item(root: &Path, project: &str, slug: &str) -> Result<WorkflowItem> {
    let dir = existing_item_dir(root, project, slug)?;
    let meta = read_meta(root, project, slug)?;
    // Terminal items skip the per-item annotation/history reads: their open
    // count is irrelevant and the extra IO would grow unboundedly as done
    // items accumulate. Detail views read those files on demand instead.
    let terminal = meta.status.is_terminal();
    let (open_annotations, history_iterations) = if terminal {
        (0, Vec::new())
    } else {
        (count_open_annotations(&dir), list_history(&dir))
    };
    let has_agent_review = has_content(&dir.join(AGENT_REVIEW_FILE));
    let explainers = read_explainers_in(&dir);
    let run = read_run_in(&dir);
    // A finished item still reads the report while it has explainers on
    // record: explaining a done item is allowed, and its round entry is what
    // says the explainer finished.
    let md = if has_agent_review && (!terminal || !explainers.explainers.is_empty()) {
        std::fs::read_to_string(dir.join(AGENT_REVIEW_FILE)).unwrap_or_default()
    } else {
        String::new()
    };
    let rounds = crate::application::workflow::all_agent_reviews(&md);
    // Dives finish by writing their level, so the trees are read only while
    // one is on record.
    let mut dive_targets: Vec<crate::domain::workflow::ReviewTarget> = Vec::new();
    for e in explainers.explainers.iter().filter(|e| !e.node.is_empty()) {
        if !dive_targets.contains(&e.target) {
            dive_targets.push(e.target);
        }
    }
    let dives: Vec<_> = dive_targets
        .into_iter()
        .map(|t| (t, read_explain_levels_in(&dir, t)))
        .collect();
    let explainer_states =
        crate::application::workflow::explainer_states(&explainers, &rounds, &dives);
    // The latest judging round's verdict/published lines, so the GUI can say
    // what a finished round concluded without the user opening the whole
    // report.
    let review_streaks = if terminal {
        Default::default()
    } else {
        crate::application::workflow::review_streaks(&rounds)
    };
    let (last_agent_review, review_rounds) = if !terminal {
        // Per-target tally from the same parse: round numbers restart per
        // target, so the GUI needs the count of *this* target to label the
        // next one.
        let mut per_target: std::collections::BTreeMap<String, u32> = Default::default();
        for r in &rounds {
            if r.target.is_empty() {
                continue;
            }
            *per_target.entry(r.target.clone()).or_insert(0) += 1;
        }
        (
            crate::application::workflow::latest_agent_review(&md),
            per_target,
        )
    } else {
        (None, Default::default())
    };
    let handoff_md = std::fs::read_to_string(dir.join(HANDOFF_FILE)).unwrap_or_default();
    // A finished item's hand-off is final: its decisions are shown, not synced.
    let decisions = if terminal {
        read_decisions_in(&dir).unwrap_or_default().decisions
    } else {
        sync_decisions_in(&dir, &handoff_md, meta.iteration).decisions
    };
    Ok(WorkflowItem {
        project: project.to_string(),
        slug: slug.to_string(),
        path: dir.to_string_lossy().into_owned(),
        has_plan: has_content(&dir.join(PLAN_FILE)),
        has_review: has_content(&dir.join(REVIEW_FILE)),
        has_agent_review,
        plan_explain: explain_forms(&dir, EXPLAIN_PLAN_FILE, EXPLAIN_PLAN_HTML, BLUEPRINT_FILE),
        diff_explain: explain_forms(&dir, EXPLAIN_DIFF_FILE, EXPLAIN_DIFF_HTML, STRUCTURE_FILE),
        // No legacy spelling: the drift report has only ever had this name.
        drift_report: explain_forms(&dir, DRIFT_FILE, DRIFT_HTML, DRIFT_FILE),
        open_annotations,
        history_iterations,
        agent_alive: true, // `application::workflow::apply_session_facts`
        agent_resumable: false,
        session_rows: Default::default(),
        last_agent_review,
        review_rounds,
        review_streaks,
        explainers: explainer_states,
        handoff: crate::application::workflow::parse_handoff(&handoff_md),
        decisions,
        run: run.batch,
        autopilot_steps: run.autopilot_steps,
        // Stacking is a setting plus a forge question; the GUI layer answers it.
        pr_stacking: false,
        pr_stack: None,
        pr_stack_issue: None,
        // `waves.json` against `meta.waves` and the status: the GUI layer.
        waves: None,
        // Found by scanning the workspace's checkouts: the GUI layer.
        repos: Vec::new(),
        doc_scopes: WAVE_DOC_STEMS
            .iter()
            .filter_map(|stem| read_doc_scope_in(&dir, stem).map(|s| (stem.to_string(), s)))
            .collect(),
        wave_docs: read_wave_docs_in(&dir),
        // The forge's answers live in the GUI process.
        pr_checked_at: 0,
        pr_errors: Default::default(),
        pr_names: Default::default(),
        jev: Default::default(),
        team_missing: false,
        // Needs every item at once: the GUI layer.
        waiting_on: Vec::new(),
        // Asked of the agent's own board: the GUI layer.
        board: Vec::new(),
        meta,
    })
}

/// List every workflow item under the root (two-level walk), sorted by
/// project then slug. Directories without a readable `meta.json` are skipped
/// with a warning — one malformed item never fails the list.
pub fn load_items(root: &Path) -> Result<Vec<WorkflowItem>> {
    let mut items = Vec::new();
    if !root.is_dir() {
        return Ok(items);
    }
    for project_entry in std::fs::read_dir(root)?.flatten() {
        if !project_entry.path().is_dir() {
            continue;
        }
        let project = project_entry.file_name().to_string_lossy().into_owned();
        for item_entry in std::fs::read_dir(project_entry.path())?.flatten() {
            if !item_entry.path().is_dir() {
                continue;
            }
            let slug = item_entry.file_name().to_string_lossy().into_owned();
            if !item_entry.path().join(META_FILE).is_file() {
                continue; // not a workflow item
            }
            match build_item(root, &project, &slug) {
                Ok(item) => items.push(item),
                Err(e) => tracing::warn!("skipping workflow item {}/{}: {}", project, slug, e),
            }
        }
    }
    items.sort_by(|a, b| {
        (a.project.as_str(), a.slug.as_str()).cmp(&(b.project.as_str(), b.slug.as_str()))
    });
    Ok(items)
}

// ── Create / delete ─────────────────────────────────────────────────────

/// Create a new item with a slug derived from its title (deduplicated with
/// `-2`, `-3`, … suffixes). Seeds `meta.json` (iteration 1, status from the
/// entry mode), `plan.md` (the request's seed content, usually empty),
/// `review.md`, and an empty `annotations.json`.
pub fn create_item(root: &Path, req: &NewWorkflowItem) -> Result<WorkflowItem> {
    let project = sanitize_component(&req.project)?;
    let base = crate::application::workflow::slugify(&req.title);
    let project_dir = root.join(&project);
    std::fs::create_dir_all(&project_dir)?;

    let mut slug = base.clone();
    let mut n = 1;
    while project_dir.join(&slug).exists() {
        n += 1;
        slug = format!("{}-{}", base, n);
    }
    let dir = project_dir.join(&slug);
    std::fs::create_dir_all(&dir)?;

    let now = now_ms();
    let meta = WorkflowMeta {
        title: req.title.trim().to_string(),
        description: req.description.trim().to_string(),
        status: req.mode.initial_status(),
        mode: req.mode,
        repo_path: req.repo_path.clone(),
        branch: req.branch.clone(),
        base: req.base.clone(),
        worktree: req.worktree.clone(),
        pr: req.pr.clone(),
        iteration: 1,
        created_at: now,
        updated_at: now,
        ..WorkflowMeta::default()
    };
    write_atomic(
        &dir.join(META_FILE),
        serde_json::to_string_pretty(&meta)?.as_bytes(),
    )?;
    write_atomic(&dir.join(PLAN_FILE), req.plan.as_bytes())?;
    write_atomic(&dir.join(REVIEW_FILE), b"")?;
    write_atomic(
        &dir.join(ANNOTATIONS_FILE),
        serde_json::to_string_pretty(&AnnotationsFile::default())?.as_bytes(),
    )?;

    build_item(root, &project, &slug)
}

/// Delete an item directory recursively.
pub fn delete_item(root: &Path, project: &str, slug: &str) -> Result<()> {
    let dir = existing_item_dir(root, project, slug)?;
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

// ── meta.json ───────────────────────────────────────────────────────────

pub fn read_meta(root: &Path, project: &str, slug: &str) -> Result<WorkflowMeta> {
    let dir = existing_item_dir(root, project, slug)?;
    let raw = std::fs::read_to_string(dir.join(META_FILE))?;
    Ok(serde_json::from_str(&raw)?)
}

/// Persist `meta.json`, stamping `updated_at`.
pub fn write_meta(root: &Path, project: &str, slug: &str, meta: &WorkflowMeta) -> Result<()> {
    let dir = existing_item_dir(root, project, slug)?;
    let mut meta = meta.clone();
    meta.updated_at = now_ms();
    write_atomic(
        &dir.join(META_FILE),
        serde_json::to_string_pretty(&meta)?.as_bytes(),
    )
    .map_err(DomainError::from)
}

// ── Documents (plan.md / review.md) ─────────────────────────────────────

/// Which forms of one explanation exist on disk: the markdown document, the
/// graphical HTML page, or neither. The legacy single-file name counts as the
/// markdown form, so an item explained by an older clash keeps its tab.
fn explain_forms(
    dir: &Path,
    md: &str,
    html: &str,
    legacy: &str,
) -> crate::domain::workflow::ExplainForms {
    crate::domain::workflow::ExplainForms {
        md: has_content(&dir.join(md)) || has_content(&dir.join(legacy)),
        html: has_content(&dir.join(html)),
    }
}

fn doc_path(dir: &Path, doc: &str) -> Result<PathBuf> {
    match doc {
        PLAN_FILE | REVIEW_FILE | AGENT_REVIEW_FILE | EXPLAIN_PLAN_FILE | EXPLAIN_PLAN_HTML
        | EXPLAIN_DIFF_FILE | EXPLAIN_DIFF_HTML | STRUCTURE_FILE | BLUEPRINT_FILE | DRIFT_FILE
        | DRIFT_HTML | HANDOFF_FILE => Ok(dir.join(doc)),
        _ => Err(parse_err(format!("Not a workflow document: '{}'", doc))),
    }
}

/// Read a whitelisted item document. Missing file reads as empty.
pub fn read_doc(root: &Path, project: &str, slug: &str, doc: &str) -> Result<String> {
    let dir = existing_item_dir(root, project, slug)?;
    let path = doc_path(&dir, doc)?;
    match std::fs::read_to_string(&path) {
        Ok(s) => Ok(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.into()),
    }
}

/// Write a whitelisted item document, atomically.
pub fn write_doc(root: &Path, project: &str, slug: &str, doc: &str, content: &str) -> Result<()> {
    let dir = existing_item_dir(root, project, slug)?;
    let path = doc_path(&dir, doc)?;
    write_atomic(&path, content.as_bytes()).map_err(DomainError::from)
}

/// Drop an already-written `## Iteration {n} — ` section (and everything
/// after it) from the accumulated review text. Idempotency guard for
/// [`append_review_iteration`]: request-changes appends the section *before*
/// the meta write that bumps `iteration`, so a crash between the two makes the
/// retry arrive with the same number — without this, the file would grow a
/// second `## Iteration N` and the audit trail would lie.
///
/// Truncating from the stale heading (rather than skipping the append) keeps
/// the retry's note, which is the fresher one. The ` — ` suffix in the needle
/// keeps `Iteration 1` from matching `Iteration 10`.
fn drop_stale_iteration_section(existing: &str, iteration: u32) -> String {
    let needle = format!("## Iteration {} — ", iteration);
    let pos = if existing.starts_with(&needle) {
        Some(0)
    } else {
        existing.find(&format!("\n{}", needle)).map(|p| p + 1) // keep the preceding newline's content boundary
    };
    match pos {
        Some(p) => existing[..p].trim_end().to_string(),
        None => existing.to_string(),
    }
}

/// Append an iteration section to `review.md` — the human-readable audit
/// trail. Called by request-changes with the user's note and the digest of
/// currently-open annotations. Idempotent per iteration number: a retry after
/// a crash replaces the stale section instead of duplicating it.
pub fn append_review_iteration(
    root: &Path,
    project: &str,
    slug: &str,
    iteration: u32,
    note: &str,
    open_annotations: &[Annotation],
) -> Result<()> {
    let existing = read_doc(root, project, slug, REVIEW_FILE)?;
    let mut out = drop_stale_iteration_section(&existing, iteration);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    let date = chrono::Local::now().format("%Y-%m-%d %H:%M");
    out.push_str(&format!("\n## Iteration {} — {}\n\n", iteration, date));
    let note = note.trim();
    if !note.is_empty() {
        out.push_str(note);
        out.push('\n');
    }
    if !open_annotations.is_empty() {
        out.push_str("\n### Open annotations\n\n");
        for a in open_annotations {
            out.push_str(&crate::application::workflow::annotation_digest_line(a));
            out.push('\n');
        }
    }
    write_doc(root, project, slug, REVIEW_FILE, &out)
}

// ── annotations.json ────────────────────────────────────────────────────

/// Read `annotations.json`. Missing file reads as empty; a malformed file is
/// an error (never risk clobbering review data with a blind overwrite).
pub fn read_annotations(root: &Path, project: &str, slug: &str) -> Result<AnnotationsFile> {
    let dir = existing_item_dir(root, project, slug)?;
    match std::fs::read_to_string(dir.join(ANNOTATIONS_FILE)) {
        Ok(raw) => Ok(AnnotationsFile::parse(&raw)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(AnnotationsFile::default()),
        Err(e) => Err(e.into()),
    }
}

pub fn write_annotations(
    root: &Path,
    project: &str,
    slug: &str,
    file: &AnnotationsFile,
) -> Result<()> {
    let dir = existing_item_dir(root, project, slug)?;
    write_atomic(
        &dir.join(ANNOTATIONS_FILE),
        serde_json::to_string_pretty(file)?.as_bytes(),
    )
    .map_err(DomainError::from)
}

// ── Explainer records (explainers.json) ─────────────────────────────────

/// Missing or malformed reads as empty: the file only says which explainers
/// are in flight, and losing that re-offers the button — never loses work.
fn read_explainers_in(dir: &Path) -> crate::domain::workflow::ExplainersFile {
    let path = dir.join(EXPLAINERS_FILE);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Default::default();
    };
    serde_json::from_str(&raw).unwrap_or_else(|e| {
        tracing::warn!("malformed {}: {}", path.display(), e);
        Default::default()
    })
}

// ── Drill-down explanation trees ────────────────────────────────────────
//
// `explain-<target>.json` indexes the overview; every zoomed-in part has its
// own `explain-<target>/<id>.{md,html,json}`. Agent-written; read here, and
// what is expanded or stale is derived by `application::explain_tree`.

fn mtime_ms(path: &Path) -> Option<i64> {
    let t = std::fs::metadata(path).ok()?.modified().ok()?;
    let d = t.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(d.as_millis() as i64)
}

/// The overview's markdown/html file names for a tree's stem — the files the
/// item has always had (`explain-diff.md`, `drift.html`, …).
fn root_forms(dir: &Path, stem: &str) -> (bool, bool) {
    let legacy = match stem {
        "explain-diff" => STRUCTURE_FILE,
        "explain-plan" => BLUEPRINT_FILE,
        _ => "",
    };
    let md = has_content(&dir.join(format!("{stem}.md")))
        || (!legacy.is_empty() && has_content(&dir.join(legacy)));
    (md, has_content(&dir.join(format!("{stem}.html"))))
}

/// Every level of one target's tree that has an index, overview included.
/// A level without its `.json` is a dive still being written, so it is left
/// out until it lands.
pub(crate) fn read_explain_levels_in(
    dir: &Path,
    target: crate::domain::workflow::ReviewTarget,
) -> Vec<crate::application::explain_tree::RawLevel> {
    use crate::application::explain_tree::{tree_dir, valid_node_id, RawLevel};
    let Some(stem) = tree_dir(target) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let root_json = dir.join(format!("{stem}.json"));
    if let (Ok(json), Some(at)) = (std::fs::read_to_string(&root_json), mtime_ms(&root_json)) {
        let (md, html) = root_forms(dir, stem);
        out.push(RawLevel {
            node: String::new(),
            json,
            written_at: at,
            md,
            html,
            views: view_pages(dir, Some(stem), ""),
        });
    }
    let sub = dir.join(stem);
    let Ok(entries) = std::fs::read_dir(&sub) else {
        return out;
    };
    let names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    for name in &names {
        let Some(id) = name.strip_suffix(".json") else {
            continue;
        };
        if !valid_node_id(id) {
            continue;
        }
        let path = sub.join(name);
        let (Ok(json), Some(at)) = (std::fs::read_to_string(&path), mtime_ms(&path)) else {
            continue;
        };
        out.push(RawLevel {
            node: id.to_string(),
            json,
            written_at: at,
            md: has_content(&sub.join(format!("{id}.md"))),
            html: has_content(&sub.join(format!("{id}.html"))),
            views: view_pages(&sub, None, id),
        });
    }
    out
}

/// Ids of the non-empty view pages of one level: `<stem>.<view>.html` in the
/// item dir for the overview (`stem` given), `<node>.<view>.html` in the
/// tree dir for a part.
fn view_pages(dir: &Path, stem: Option<&str>, node: &str) -> Vec<String> {
    use crate::application::explain_tree::split_view_file;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let (n, v) = split_view_file(&name, stem)?;
            (n == node && has_content(&e.path())).then(|| v.to_string())
        })
        .collect();
    out.sort();
    out
}

pub fn read_explain_levels(
    root: &Path,
    project: &str,
    slug: &str,
    target: crate::domain::workflow::ReviewTarget,
    wave: Option<&str>,
) -> Result<Vec<crate::application::explain_tree::RawLevel>> {
    Ok(read_explain_levels_in(
        &tree_home(&existing_item_dir(root, project, slug)?, wave)?,
        target,
    ))
}

/// A wave id as a path component: what `waves.json` ids look like, never a
/// separator or `..`.
pub fn valid_wave_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The folder a tree's documents live in: the item's, or a wave's frozen
/// copy (`waves/<id>/`).
fn tree_home(item_dir: &Path, wave: Option<&str>) -> Result<PathBuf> {
    match wave.map(str::trim).filter(|w| !w.is_empty()) {
        None => Ok(item_dir.to_path_buf()),
        Some(w) if valid_wave_id(w) => Ok(item_dir.join(WAVE_DOCS_DIR).join(w)),
        Some(w) => Err(parse_err(format!("Not a wave: '{}'", w))),
    }
}

fn scope_path(dir: &Path, stem: &str) -> PathBuf {
    dir.join(format!("{stem}.scope.json"))
}

pub fn read_doc_scope_in(dir: &Path, stem: &str) -> Option<crate::domain::workflow::DocScope> {
    serde_json::from_str(&std::fs::read_to_string(scope_path(dir, stem)).ok()?).ok()
}

/// Record which waves the round about to write `stem` covers.
pub fn write_doc_scope(
    root: &Path,
    project: &str,
    slug: &str,
    stem: &str,
    scope: &crate::domain::workflow::DocScope,
) -> Result<()> {
    let dir = existing_item_dir(root, project, slug)?;
    write_atomic(
        &scope_path(&dir, stem),
        serde_json::to_string_pretty(scope)?.as_bytes(),
    )
    .map_err(DomainError::from)
}

/// When the item's current `stem` document was last written, if it exists.
pub fn doc_written_at(root: &Path, project: &str, slug: &str, stem: &str) -> Option<i64> {
    let dir = existing_item_dir(root, project, slug).ok()?;
    [format!("{stem}.md"), format!("{stem}.html")]
        .iter()
        .filter_map(|n| {
            let p = dir.join(n);
            has_content(&p).then(|| mtime_ms(&p)).flatten()
        })
        .max()
}

fn read_wave_docs_in(
    dir: &Path,
) -> std::collections::BTreeMap<String, crate::domain::workflow::WaveDocs> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(dir.join(WAVE_DOCS_DIR)) else {
        return out;
    };
    for e in entries.flatten() {
        let id = e.file_name().to_string_lossy().into_owned();
        if !valid_wave_id(&id) || !e.path().is_dir() {
            continue;
        }
        let w = e.path();
        let (dm, dh) = root_forms(&w, "explain-diff");
        let (fm, fh) = root_forms(&w, "drift");
        let docs = crate::domain::workflow::WaveDocs {
            diff: crate::domain::workflow::ExplainForms { md: dm, html: dh },
            drift: crate::domain::workflow::ExplainForms { md: fm, html: fh },
        };
        if docs.diff.any() || docs.drift.any() {
            out.insert(id, docs);
        }
    }
    out
}

/// Freeze the item's current `stem` document — every form, its views, its
/// drill-down levels and its scope record — as `wave`'s copy, replacing an
/// earlier one.
pub fn freeze_wave_doc(
    root: &Path,
    project: &str,
    slug: &str,
    stem: &str,
    wave: &str,
) -> Result<()> {
    let dir = existing_item_dir(root, project, slug)?;
    let dest = tree_home(&dir, Some(wave))?;
    std::fs::create_dir_all(&dest)?;
    let _ = std::fs::remove_dir_all(dest.join(stem));
    if let Ok(entries) = std::fs::read_dir(dest.clone()) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(&format!("{stem}.")) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    for e in std::fs::read_dir(&dir)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with(&format!("{stem}.")) && e.path().is_file() {
            std::fs::copy(e.path(), dest.join(&name))?;
        }
    }
    let sub = dir.join(stem);
    if sub.is_dir() {
        copy_dir(&sub, &dest.join(stem))?;
    }
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()))?;
        } else {
            std::fs::copy(&p, to.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// Read one level's markdown or HTML (`form` = `md` | `html`), or one of its
/// view pages (`view` set, HTML only). The overview is `node = ""` and reads
/// the item's existing documents. Missing reads as empty, like every item
/// document.
// One argument per address part of a document (item, tree, level, form, view, wave).
#[allow(clippy::too_many_arguments)]
pub fn read_explain_node_doc(
    root: &Path,
    project: &str,
    slug: &str,
    target: crate::domain::workflow::ReviewTarget,
    node: &str,
    form: &str,
    view: Option<&str>,
    wave: Option<&str>,
) -> Result<String> {
    use crate::application::explain_tree::{tree_dir, valid_node_id, valid_view_id};
    let dir = tree_home(&existing_item_dir(root, project, slug)?, wave)?;
    let stem =
        tree_dir(target).ok_or_else(|| parse_err(format!("{} has no drill-down", target)))?;
    if form != "md" && form != "html" {
        return Err(parse_err(format!("Not an explanation form: '{}'", form)));
    }
    let view = view.map(str::trim).filter(|v| !v.is_empty());
    if let Some(v) = view {
        if form != "html" || !valid_view_id(v) {
            return Err(parse_err(format!("Not a view of the explanation: '{}'", v)));
        }
    }
    let path = if let Some(v) = view {
        if node.is_empty() {
            dir.join(format!("{stem}.{v}.html"))
        } else if valid_node_id(node) {
            dir.join(stem).join(format!("{node}.{v}.html"))
        } else {
            return Err(parse_err(format!(
                "Not a part of the explanation: '{}'",
                node
            )));
        }
    } else if node.is_empty() {
        let main = dir.join(format!("{stem}.{form}"));
        let legacy = match (stem, form) {
            ("explain-diff", "md") => Some(dir.join(STRUCTURE_FILE)),
            ("explain-plan", "md") => Some(dir.join(BLUEPRINT_FILE)),
            _ => None,
        };
        match legacy {
            Some(l) if !has_content(&main) => l,
            _ => main,
        }
    } else if valid_node_id(node) {
        dir.join(stem).join(format!("{node}.{form}"))
    } else {
        return Err(parse_err(format!(
            "Not a part of the explanation: '{}'",
            node
        )));
    };
    match std::fs::read_to_string(&path) {
        Ok(s) => Ok(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.into()),
    }
}

pub fn read_explainers(
    root: &Path,
    project: &str,
    slug: &str,
) -> Result<crate::domain::workflow::ExplainersFile> {
    Ok(read_explainers_in(&existing_item_dir(root, project, slug)?))
}

pub fn write_explainers(
    root: &Path,
    project: &str,
    slug: &str,
    file: &crate::domain::workflow::ExplainersFile,
) -> Result<()> {
    let dir = existing_item_dir(root, project, slug)?;
    write_atomic(
        &dir.join(EXPLAINERS_FILE),
        serde_json::to_string_pretty(file)?.as_bytes(),
    )
    .map_err(DomainError::from)
}

// ── Decisions (decisions.json) ──────────────────────────────────────────

/// Serializes every read-modify-write of `decisions.json` in this process:
/// the list-time sync and an answer from the GUI would otherwise race.
static DECISIONS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Missing reads as empty; malformed is an error, so nothing written over it
/// can lose the human's answers.
fn read_decisions_in(dir: &Path) -> Result<crate::domain::workflow::DecisionsFile> {
    match std::fs::read_to_string(dir.join(DECISIONS_FILE)) {
        Ok(raw) => serde_json::from_str(&raw)
            .map_err(|e| parse_err(format!("malformed {}: {}", DECISIONS_FILE, e))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
        Err(e) => Err(e.into()),
    }
}

fn write_decisions_in(dir: &Path, file: &crate::domain::workflow::DecisionsFile) -> Result<()> {
    write_atomic(
        &dir.join(DECISIONS_FILE),
        serde_json::to_string_pretty(file)?.as_bytes(),
    )
    .map_err(DomainError::from)
}

/// Merge the hand-off's decisions into `decisions.json`, writing only on
/// change (the item tree is watched). A malformed file is left alone.
fn sync_decisions_in(
    dir: &Path,
    handoff_md: &str,
    iteration: u32,
) -> crate::domain::workflow::DecisionsFile {
    use crate::application::decisions::{handoff_hash, merge_decisions, parse_decisions};
    let _guard = DECISIONS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut file = match read_decisions_in(dir) {
        Ok(f) => f,
        Err(e) => {
            tracing::warn!("{}: {}", dir.display(), e);
            return Default::default();
        }
    };
    let parsed = parse_decisions(handoff_md);
    // An item that never had a decision gets no file.
    let nothing = parsed.is_empty() && !dir.join(DECISIONS_FILE).exists();
    if merge_decisions(&mut file, &parsed, &handoff_hash(handoff_md), iteration) && !nothing {
        if let Err(e) = write_decisions_in(dir, &file) {
            tracing::warn!("cannot write {}: {}", dir.join(DECISIONS_FILE).display(), e);
        }
    }
    file
}

pub fn read_decisions(
    root: &Path,
    project: &str,
    slug: &str,
) -> Result<crate::domain::workflow::DecisionsFile> {
    read_decisions_in(&existing_item_dir(root, project, slug)?)
}

/// Read-modify-write `decisions.json` under the process lock; `edit` returns
/// whether it changed anything, and only then is the file written.
pub fn update_decisions(
    root: &Path,
    project: &str,
    slug: &str,
    edit: &mut dyn FnMut(&mut crate::domain::workflow::DecisionsFile) -> bool,
) -> Result<crate::domain::workflow::DecisionsFile> {
    let dir = existing_item_dir(root, project, slug)?;
    let _guard = DECISIONS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut file = read_decisions_in(&dir)?;
    if edit(&mut file) {
        write_decisions_in(&dir, &file)?;
    }
    Ok(file)
}

// ── Check runs (run.json) ───────────────────────────────────────────────

/// Missing reads as empty. Malformed also reads as empty, with a warning: the
/// file records what clash intended, and the rounds it launched are still on
/// record in meta.json and agent-review.md.
fn read_run_in(dir: &Path) -> crate::domain::workflow::RunFile {
    let path = dir.join(RUN_FILE);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Default::default();
    };
    serde_json::from_str(&raw).unwrap_or_else(|e| {
        tracing::warn!("malformed {}: {}", path.display(), e);
        Default::default()
    })
}

pub fn read_run(
    root: &Path,
    project: &str,
    slug: &str,
) -> Result<crate::domain::workflow::RunFile> {
    Ok(read_run_in(&existing_item_dir(root, project, slug)?))
}

pub fn write_run(
    root: &Path,
    project: &str,
    slug: &str,
    file: &crate::domain::workflow::RunFile,
) -> Result<()> {
    let dir = existing_item_dir(root, project, slug)?;
    write_atomic(
        &dir.join(RUN_FILE),
        serde_json::to_string_pretty(file)?.as_bytes(),
    )
    .map_err(DomainError::from)
}

// ── History snapshots ───────────────────────────────────────────────────

/// Snapshot the current iteration into `history/{iteration:03}/`: the given
/// diff, a frozen copy of `annotations.json`, and a frozen copy of `plan.md`
/// (when the item has one) — without the plan copy, a revision round leaves
/// no trace of what it changed in the plan — and of `handoff.md` when there
/// is one.
///
/// Does NOT bump `iteration` or touch `meta.json` — the caller performs the
/// single meta write (iteration+1 + status) *after* this succeeds, so a
/// failure here is a clean abort and a retry simply overwrites the orphaned
/// snapshot dir (it is keyed by the un-bumped iteration).
pub fn snapshot_iteration(root: &Path, project: &str, slug: &str, diff: &str) -> Result<u32> {
    let dir = existing_item_dir(root, project, slug)?;
    let meta = read_meta(root, project, slug)?;
    let iter = meta.iteration.max(1);
    let snap_dir = dir.join(HISTORY_DIR).join(format!("{:03}", iter));
    std::fs::create_dir_all(&snap_dir)?;
    write_atomic(&snap_dir.join("diff.patch"), diff.as_bytes())?;
    let annotations = read_annotations(root, project, slug)?;
    write_atomic(
        &snap_dir.join(ANNOTATIONS_FILE),
        serde_json::to_string_pretty(&annotations)?.as_bytes(),
    )?;
    if let Ok(plan) = std::fs::read_to_string(dir.join(PLAN_FILE)) {
        if !plan.trim().is_empty() {
            write_atomic(&snap_dir.join(PLAN_FILE), plan.as_bytes())?;
        }
    }
    // The hand-off is overwritten every phase: the round's copy is kept here.
    if let Ok(handoff) = std::fs::read_to_string(dir.join(HANDOFF_FILE)) {
        if !handoff.trim().is_empty() {
            write_atomic(&snap_dir.join(HANDOFF_FILE), handoff.as_bytes())?;
        }
    }
    Ok(iter)
}

// ── Plan revision history ───────────────────────────────────────────────
//
// `plan-history/index.json` + `plan-history/NNNN.md`: every distinct version
// of `plan.md` clash has seen, oldest first. Separate from `history/<NNN>/`
// on purpose — that directory freezes *a round's whole artifact set* (diff,
// annotations, plan) and only exists where a round happened, so a plan the
// planning agent wrote, or one the human hand-edited between rounds, left no
// trace at all. This store follows the file instead of the pipeline.

/// `(project, slug)` for every `plan.md` in a watcher batch, deduplicated in
/// first-seen order.
///
/// Pure path logic on purpose: it decides which items a filesystem event
/// touched, and getting it wrong makes the plan silently stop being versioned
/// with nothing in the log. `notify` reports the path the OS *resolved*, so a
/// root reached through a symlink never prefix-matches the configured
/// spelling — both are tried, the same reason `RoutedWatcher` watches both.
pub fn changed_plan_items(root: &Path, paths: &[PathBuf]) -> Vec<(String, String)> {
    let canonical = std::fs::canonicalize(root).ok();
    let mut out: Vec<(String, String)> = Vec::new();
    for path in paths {
        if path.file_name().and_then(|n| n.to_str()) != Some(PLAN_FILE) {
            continue;
        }
        let Some(parts) = rel_parts(root, canonical.as_deref(), path) else {
            continue;
        };
        // Exactly `<project>/<slug>/plan.md` — a plan.md nested anywhere else
        // (a history snapshot, a stray copy) is not an item's live plan.
        if parts.len() != 3 {
            continue;
        }
        let pair = (parts[0].clone(), parts[1].clone());
        if !out.contains(&pair) {
            out.push(pair);
        }
    }
    out
}

/// The items a watcher batch touched, as `project/slug` keys in first-seen
/// order, and whether anything in it is not inside one item (a project
/// folder created or removed, a path outside the root) — which the GUI must
/// treat as "everything may have changed". Same symlink tolerance as
/// [`changed_plan_items`].
pub fn changed_items(root: &Path, paths: &[PathBuf]) -> (Vec<String>, bool) {
    let canonical = std::fs::canonicalize(root).ok();
    let mut items: Vec<String> = Vec::new();
    let mut other = false;
    for path in paths {
        match rel_parts(root, canonical.as_deref(), path) {
            Some(parts) if parts.len() >= 2 => {
                let key = format!("{}/{}", parts[0], parts[1]);
                if !items.contains(&key) {
                    items.push(key);
                }
            }
            _ => other = true,
        }
    }
    (items, other)
}

/// `path`'s components under `root` (or its canonical spelling), or `None`
/// when it is outside both.
fn rel_parts(root: &Path, canonical: Option<&Path>, path: &Path) -> Option<Vec<String>> {
    let rel = [Some(root), canonical]
        .into_iter()
        .flatten()
        .find_map(|base| path.strip_prefix(base).ok())?;
    Some(
        rel.components()
            .filter_map(|c| c.as_os_str().to_str())
            .map(str::to_string)
            .collect(),
    )
}

/// Recorded revisions of `plan.md`, oldest first. Empty when nothing has been
/// recorded yet (including for items that predate this store).
pub fn list_plan_versions(root: &Path, project: &str, slug: &str) -> Result<Vec<PlanRevision>> {
    let dir = existing_item_dir(root, project, slug)?;
    Ok(read_plan_history(&dir).versions)
}

/// Read one recorded revision's text. `Ok(None)` when there is no such
/// revision (a stale link, a hand-deleted file).
pub fn read_plan_version(root: &Path, project: &str, slug: &str, n: u32) -> Result<Option<String>> {
    let dir = existing_item_dir(root, project, slug)?;
    match std::fs::read_to_string(plan_version_path(&dir, n)) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Record the current `plan.md` as this iteration's version.
///
/// **One version per iteration**, which is one per applied review: `iteration`
/// is bumped only by request-changes, so it counts exactly the rounds that
/// have been applied to the plan. A second write inside the same iteration
/// *replaces* that version instead of appending one — an agent that saves the
/// plan twice while revising it, or a hand-edit between rounds, is not a new
/// revision of the plan, it is the same revision still being written. Keying
/// on content instead produced a stream of near-identical entries whose
/// numbers meant nothing.
///
/// Returns the recorded version when something changed, `None` when the
/// content already is what this iteration holds. That idempotence is what
/// makes it safe to call from every path that might have seen a change — the
/// watcher, a plan read, a change round — instead of enumerating the writers.
pub fn record_plan_version(root: &Path, project: &str, slug: &str) -> Result<Option<PlanRevision>> {
    let dir = existing_item_dir(root, project, slug)?;
    let Ok(plan) = std::fs::read_to_string(dir.join(PLAN_FILE)) else {
        return Ok(None);
    };
    if plan.trim().is_empty() {
        return Ok(None);
    }
    let mut history = read_plan_history(&dir);
    // First touch on an item that predates this store: adopt whatever the
    // round snapshots preserved, so its early plans are not lost to the
    // upgrade.
    if history.versions.is_empty() {
        import_round_snapshots(&dir, &mut history)?;
    }
    let hash = crate::application::workflow::line_hash(&plan);
    let iteration = read_meta(root, project, slug)
        .map(|m| m.iteration.max(1))
        .unwrap_or(1);

    // Same iteration → update it in place. The version number and the file it
    // lives in stay put, so a link to `v2` keeps meaning "the plan of round 2"
    // however many times that round saved it.
    if let Some(last) = history.versions.last_mut() {
        if last.iteration == iteration {
            if last.hash == hash {
                return Ok(None);
            }
            last.hash = hash;
            last.saved_at = now_ms();
            last.reason = plan_version_reason(iteration);
            let rev = last.clone();
            write_plan_version(&dir, rev.n, &plan)?;
            write_plan_history(&dir, &history)?;
            return Ok(Some(rev));
        }
        // A later iteration whose content is unchanged is not a version: the
        // round asked for changes and none were made yet.
        if last.hash == hash {
            return Ok(None);
        }
    }

    let rev = PlanRevision {
        n: history.versions.last().map_or(1, |v| v.n + 1),
        saved_at: now_ms(),
        iteration,
        hash,
        reason: plan_version_reason(iteration),
        ..Default::default()
    };
    write_plan_version(&dir, rev.n, &plan)?;
    history.versions.push(rev.clone());
    write_plan_history(&dir, &history)?;
    Ok(Some(rev))
}

/// What a version is, in one phrase. Derived from the iteration rather than
/// passed in by the caller: every writer would otherwise supply its own wording
/// for the same thing, and the one that happened to write last would win.
fn plan_version_reason(iteration: u32) -> String {
    if iteration <= 1 {
        "the first plan".to_string()
    } else {
        format!("after the changes requested at iteration {}", iteration - 1)
    }
}

fn plan_version_path(dir: &Path, n: u32) -> PathBuf {
    dir.join(PLAN_HISTORY_DIR).join(format!("{:04}.md", n))
}

/// Lenient by design: a corrupt or half-written index must not make the Plan
/// tab fail, only start over — the version files are still on disk and the
/// live plan is the source of truth.
fn read_plan_history(dir: &Path) -> PlanHistory {
    std::fs::read_to_string(dir.join(PLAN_HISTORY_DIR).join(PLAN_HISTORY_INDEX))
        .ok()
        .and_then(|raw| serde_json::from_str::<PlanHistory>(&raw).ok())
        .unwrap_or_default()
}

fn write_plan_history(dir: &Path, history: &PlanHistory) -> Result<()> {
    let hist_dir = dir.join(PLAN_HISTORY_DIR);
    std::fs::create_dir_all(&hist_dir)?;
    write_atomic(
        &hist_dir.join(PLAN_HISTORY_INDEX),
        serde_json::to_string_pretty(history)?.as_bytes(),
    )?;
    Ok(())
}

fn write_plan_version(dir: &Path, n: u32, text: &str) -> Result<()> {
    let hist_dir = dir.join(PLAN_HISTORY_DIR);
    std::fs::create_dir_all(&hist_dir)?;
    write_atomic(&plan_version_path(dir, n), text.as_bytes())?;
    Ok(())
}

/// Seed the store from `history/<NNN>/plan.md` — the only plan history items
/// created before this store have. Distinct consecutive contents only: a round
/// that changed nothing in the plan is not a revision.
fn import_round_snapshots(dir: &Path, history: &mut PlanHistory) -> Result<()> {
    for iter in list_history(dir) {
        let path = dir
            .join(HISTORY_DIR)
            .join(format!("{:03}", iter))
            .join(PLAN_FILE);
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        let hash = crate::application::workflow::line_hash(&text);
        if history.versions.last().is_some_and(|v| v.hash == hash) {
            continue;
        }
        let n = history.versions.last().map_or(1, |v| v.n + 1);
        write_plan_version(dir, n, &text)?;
        history.versions.push(PlanRevision {
            n,
            saved_at: std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .map(|t| {
                    t.duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or_default()
                })
                .unwrap_or_default(),
            iteration: iter,
            hash,
            reason: plan_version_reason(iter),
            ..Default::default()
        });
    }
    if !history.versions.is_empty() {
        write_plan_history(dir, history)?;
    }
    Ok(())
}

/// List snapshotted iterations (detail views need this even for terminal
/// items, whose listing DTO skips it).
pub fn history_iterations(root: &Path, project: &str, slug: &str) -> Result<Vec<u32>> {
    let dir = existing_item_dir(root, project, slug)?;
    Ok(list_history(&dir))
}

/// Read a snapshotted diff from `history/{iteration:03}/diff.patch`.
pub fn read_history_diff(root: &Path, project: &str, slug: &str, iteration: u32) -> Result<String> {
    let dir = existing_item_dir(root, project, slug)?;
    let path = dir
        .join(HISTORY_DIR)
        .join(format!("{:03}", iteration))
        .join("diff.patch");
    std::fs::read_to_string(&path).map_err(|e| {
        parse_err(format!(
            "No snapshot for iteration {} ({}): {}",
            iteration,
            path.display(),
            e
        ))
    })
}

/// Read a snapshotted plan from `history/{iteration:03}/plan.md`. `Ok(None)`
/// when the snapshot predates plan snapshotting or the item had no plan.
pub fn read_history_plan(
    root: &Path,
    project: &str,
    slug: &str,
    iteration: u32,
) -> Result<Option<String>> {
    let dir = existing_item_dir(root, project, slug)?;
    let path = dir
        .join(HISTORY_DIR)
        .join(format!("{:03}", iteration))
        .join(PLAN_FILE);
    match std::fs::read_to_string(&path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::workflow::WorkflowStatus;
    use tempfile::TempDir;

    fn root() -> (TempDir, PathBuf) {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("workflows");
        (dir, root)
    }

    /// Plain full-mode creation request — the shape most tests need.
    fn req(project: &str, title: &str, repo_path: &str) -> NewWorkflowItem {
        NewWorkflowItem {
            project: project.to_string(),
            title: title.to_string(),
            repo_path: repo_path.to_string(),
            ..NewWorkflowItem::default()
        }
    }

    #[test]
    fn explanation_views_are_read_beside_their_level() {
        use crate::domain::workflow::ReviewTarget;
        let (_g, root) = root();
        let item = create_item(&root, &req("clash", "Views", "/w/clash")).unwrap();
        let dir = PathBuf::from(&item.path);
        std::fs::write(dir.join("explain-diff.json"), r#"{"nodes":[{"id":"3"}]}"#).unwrap();
        std::fs::write(dir.join("explain-diff.flow.html"), "<p>flow</p>").unwrap();
        std::fs::write(dir.join("explain-diff.empty.html"), "").unwrap();
        std::fs::create_dir_all(dir.join("explain-diff")).unwrap();
        std::fs::write(dir.join("explain-diff/3.json"), "{}").unwrap();
        std::fs::write(dir.join("explain-diff/3.state.html"), "<p>state</p>").unwrap();
        let levels = read_explain_levels_in(&dir, ReviewTarget::ExplainDiff);
        let by = |n: &str| levels.iter().find(|l| l.node == n).unwrap();
        assert_eq!(by("").views, ["flow"]);
        assert_eq!(by("3").views, ["state"]);

        let read = |node: &str, view: Option<&str>| {
            read_explain_node_doc(
                &root,
                "clash",
                "views",
                ReviewTarget::ExplainDiff,
                node,
                "html",
                view,
                None,
            )
        };
        assert_eq!(read("", Some("flow")).unwrap(), "<p>flow</p>");
        assert_eq!(read("3", Some("state")).unwrap(), "<p>state</p>");
        assert_eq!(read("3", Some("nope")).unwrap(), "");
        assert!(read("", Some("../plan")).is_err());
        assert!(read("../x", Some("flow")).is_err());
        assert!(read_explain_node_doc(
            &root,
            "clash",
            "views",
            ReviewTarget::ExplainDiff,
            "",
            "md",
            Some("flow"),
            None,
        )
        .is_err());
    }

    #[test]
    fn a_signed_off_waves_documents_are_frozen_and_read_back() {
        use crate::domain::workflow::ReviewTarget;
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        let dir = root.join("p/item");
        std::fs::write(dir.join("drift.md"), "w2 report").unwrap();
        std::fs::write(dir.join("drift.html"), "<p>w2</p>").unwrap();
        std::fs::write(dir.join("drift.json"), "{}").unwrap();
        std::fs::create_dir_all(dir.join("drift")).unwrap();
        std::fs::write(dir.join("drift/1.md"), "part").unwrap();
        freeze_wave_doc(&root, "p", "item", "drift", "w2").unwrap();
        // The live document moves on; the frozen one stays.
        std::fs::write(dir.join("drift.md"), "w3 report").unwrap();
        let read = |node: &str, wave: Option<&str>| {
            read_explain_node_doc(
                &root,
                "p",
                "item",
                ReviewTarget::Drift,
                node,
                "md",
                None,
                wave,
            )
            .unwrap()
        };
        assert_eq!(read("", Some("w2")), "w2 report");
        assert_eq!(read("1", Some("w2")), "part");
        assert_eq!(read("", None), "w3 report");
        assert!(read_explain_node_doc(
            &root,
            "p",
            "item",
            ReviewTarget::Drift,
            "",
            "md",
            None,
            Some("../x")
        )
        .is_err());
        let item = load_items(&root).unwrap().into_iter().next().unwrap();
        assert!(item.wave_docs["w2"].drift.md && item.wave_docs["w2"].drift.html);
        assert!(!item.wave_docs["w2"].diff.any());
        // The scope record beside the live document reads back.
        let scope = crate::domain::workflow::DocScope {
            waves: vec!["w3".into()],
            whole: false,
            started_at: 5,
        };
        write_doc_scope(&root, "p", "item", "drift", &scope).unwrap();
        let item = load_items(&root).unwrap().into_iter().next().unwrap();
        assert_eq!(item.doc_scopes["drift"], scope);
    }

    #[test]
    fn create_then_load_round_trip() {
        let (_g, root) = root();
        let item = create_item(&root, &req("clash", "Auth Refactor!", "/w/clash")).unwrap();
        assert_eq!(item.project, "clash");
        assert_eq!(item.slug, "auth-refactor");
        assert_eq!(item.meta.title, "Auth Refactor!");
        assert_eq!(item.meta.status, WorkflowStatus::Draft);
        assert_eq!(item.meta.iteration, 1);
        assert!(!item.has_plan); // seeded empty
        assert!(!item.has_review);
        assert_eq!(item.open_annotations, 0);

        let items = load_items(&root).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].slug, "auth-refactor");
        assert!(items[0].path.ends_with("clash/auth-refactor"));
    }

    #[test]
    fn create_from_plan_seeds_the_plan_and_lands_on_review() {
        use crate::domain::workflow::WorkflowMode;
        let (_g, root) = root();
        let item = create_item(
            &root,
            &NewWorkflowItem {
                mode: WorkflowMode::FromPlan,
                plan: "# Plan\n\nDo the thing.\n".to_string(),
                ..req("p", "Supplied plan", "/w/p")
            },
        )
        .unwrap();
        assert_eq!(item.meta.mode, WorkflowMode::FromPlan);
        assert_eq!(item.meta.status, WorkflowStatus::PlanReview);
        assert!(item.has_plan);
        assert_eq!(
            read_doc(&root, "p", &item.slug, PLAN_FILE).unwrap(),
            "# Plan\n\nDo the thing.\n"
        );
        // One approval away from implementation.
        assert!(item
            .meta
            .status
            .can_transition_to(WorkflowStatus::Implementing));
    }

    #[test]
    fn create_review_only_starts_at_diff_review_with_the_existing_code() {
        use crate::domain::workflow::{WorkflowMode, WorkflowPr};
        let (_g, root) = root();
        let item = create_item(
            &root,
            &NewWorkflowItem {
                mode: WorkflowMode::ReviewOnly,
                branch: "feat/thing".to_string(),
                base: "develop".to_string(),
                worktree: Some("/w/p-worktrees/feat-thing".to_string()),
                pr: Some(WorkflowPr {
                    url: "https://github.com/o/r/pull/9".to_string(),
                    number: 9,
                    ..WorkflowPr::default()
                }),
                ..req("p", "Review the thing", "/w/p")
            },
        )
        .unwrap();
        assert_eq!(item.meta.mode, WorkflowMode::ReviewOnly);
        assert_eq!(item.meta.status, WorkflowStatus::DiffReview);
        assert_eq!(item.meta.branch, "feat/thing");
        assert_eq!(item.meta.base, "develop");
        assert_eq!(
            item.meta.worktree.as_deref(),
            Some("/w/p-worktrees/feat-thing")
        );
        assert_eq!(item.meta.pr.as_ref().unwrap().number, 9);
        assert!(!item.has_plan); // review-only never gets a plan

        // Everything survives the round-trip through meta.json.
        let back = read_meta(&root, "p", &item.slug).unwrap();
        assert_eq!(back.mode, WorkflowMode::ReviewOnly);
        assert_eq!(back.base, "develop");
    }

    #[test]
    fn slug_dedup_appends_counter() {
        let (_g, root) = root();
        assert_eq!(
            create_item(&root, &req("p", "Same", "")).unwrap().slug,
            "same"
        );
        assert_eq!(
            create_item(&root, &req("p", "Same", "")).unwrap().slug,
            "same-2"
        );
        assert_eq!(
            create_item(&root, &req("p", "Same", "")).unwrap().slug,
            "same-3"
        );
    }

    // ── Plan revision history ────────────────────────────────────────

    /// Bump the item's iteration, the way request-changes does.
    fn bump_iteration(root: &Path, project: &str, slug: &str) {
        let mut meta = read_meta(root, project, slug).unwrap();
        meta.iteration = meta.iteration.max(1) + 1;
        write_meta(root, project, slug, &meta).unwrap();
    }

    #[test]
    fn one_version_per_iteration_replaced_while_that_round_is_written() {
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        // No plan yet: nothing to record, and no empty version either.
        assert!(record_plan_version(&root, "p", "item").unwrap().is_none());

        write_doc(&root, "p", "item", PLAN_FILE, "# draft\n").unwrap();
        let first = record_plan_version(&root, "p", "item").unwrap().unwrap();
        assert_eq!((first.n, first.iteration), (1, 1));
        assert_eq!(first.reason, "the first plan");

        // Same content, called again — every read path calls this, so
        // idempotence is what stops the store growing on every glance.
        assert!(record_plan_version(&root, "p", "item").unwrap().is_none());

        // Changed content *within the same iteration* replaces the version:
        // an agent saving the plan twice while writing it is one revision
        // still being written, not two revisions.
        write_doc(&root, "p", "item", PLAN_FILE, "# draft, fixed\n").unwrap();
        let again = record_plan_version(&root, "p", "item").unwrap().unwrap();
        assert_eq!((again.n, again.iteration), (1, 1), "same version, updated");
        assert_eq!(list_plan_versions(&root, "p", "item").unwrap().len(), 1);
        assert_eq!(
            read_plan_version(&root, "p", "item", 1).unwrap().unwrap(),
            "# draft, fixed\n"
        );

        // A new iteration — one applied review — is what makes a new version.
        bump_iteration(&root, "p", "item");
        write_doc(&root, "p", "item", PLAN_FILE, "# revised\n").unwrap();
        let second = record_plan_version(&root, "p", "item").unwrap().unwrap();
        assert_eq!((second.n, second.iteration), (2, 2));
        assert_eq!(second.reason, "after the changes requested at iteration 1");
        let vs = list_plan_versions(&root, "p", "item").unwrap();
        assert_eq!(vs.iter().map(|v| v.n).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(
            read_plan_version(&root, "p", "item", 1).unwrap().unwrap(),
            "# draft, fixed\n",
            "the earlier round's plan is untouched by the new one"
        );
        assert!(read_plan_version(&root, "p", "item", 9).unwrap().is_none());
    }

    #[test]
    fn an_iteration_that_changed_nothing_is_not_a_version() {
        // Request-changes bumps the iteration before the agent has written
        // anything. Recording then would create a version identical to the
        // previous one — a round that "changed the plan" without changing it.
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        write_doc(&root, "p", "item", PLAN_FILE, "# v1\n").unwrap();
        record_plan_version(&root, "p", "item").unwrap();
        bump_iteration(&root, "p", "item");
        assert!(record_plan_version(&root, "p", "item").unwrap().is_none());
        assert_eq!(list_plan_versions(&root, "p", "item").unwrap().len(), 1);
    }

    #[test]
    fn whitespace_only_changes_are_not_revisions() {
        // The hash is over trimmed content: an editor adding a trailing
        // newline is not a plan revision, and recording it would bury the real
        // ones in noise.
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        write_doc(&root, "p", "item", PLAN_FILE, "# v1").unwrap();
        record_plan_version(&root, "p", "item").unwrap();
        write_doc(&root, "p", "item", PLAN_FILE, "# v1\n\n").unwrap();
        assert!(record_plan_version(&root, "p", "item").unwrap().is_none());
    }

    #[test]
    fn an_older_item_adopts_the_plans_its_rounds_froze() {
        // Items created before this store have plan copies only under
        // `history/<NNN>/`. First touch imports them, so upgrading does not
        // present a multi-round item as having no history.
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        write_doc(&root, "p", "item", PLAN_FILE, "# round one plan\n").unwrap();
        snapshot_iteration(&root, "p", "item", "diff-1").unwrap();
        bump_iteration(&root, "p", "item");
        write_doc(&root, "p", "item", PLAN_FILE, "# round two plan\n").unwrap();
        snapshot_iteration(&root, "p", "item", "diff-2").unwrap();
        bump_iteration(&root, "p", "item");
        write_doc(&root, "p", "item", PLAN_FILE, "# live plan\n").unwrap();

        let rec = record_plan_version(&root, "p", "item").unwrap().unwrap();
        let vs = list_plan_versions(&root, "p", "item").unwrap();
        assert_eq!(vs.len(), 3, "two imported round plans plus the live one");
        assert_eq!((rec.n, rec.iteration), (3, 3));
        assert_eq!(
            read_plan_version(&root, "p", "item", 1).unwrap().unwrap(),
            "# round one plan\n"
        );
        assert_eq!(vs[0].reason, "the first plan");
        assert_eq!(vs[1].reason, "after the changes requested at iteration 1");
        // The import runs once: a second call adds nothing.
        assert!(record_plan_version(&root, "p", "item").unwrap().is_none());
        assert_eq!(list_plan_versions(&root, "p", "item").unwrap().len(), 3);
    }

    #[test]
    fn a_corrupt_index_starts_over_instead_of_failing() {
        // The version files are still on disk and the live plan is the source
        // of truth, so the Plan tab must render either way.
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        write_doc(&root, "p", "item", PLAN_FILE, "# v1\n").unwrap();
        record_plan_version(&root, "p", "item").unwrap();
        let idx = root
            .join("p")
            .join("item")
            .join(PLAN_HISTORY_DIR)
            .join(PLAN_HISTORY_INDEX);
        std::fs::write(&idx, "{ not json").unwrap();
        assert!(list_plan_versions(&root, "p", "item").unwrap().is_empty());
        // And recording again rebuilds a usable index.
        assert!(record_plan_version(&root, "p", "item").unwrap().is_some());
        assert_eq!(list_plan_versions(&root, "p", "item").unwrap().len(), 1);
    }

    #[test]
    fn only_an_items_own_plan_counts_as_a_plan_change() {
        let (_g, root) = root();
        let plan = |p: &str| root.join(p);
        let paths = vec![
            plan("proj/item/plan.md"),
            plan("proj/item/plan.md"), // duplicate event in one batch
            plan("proj/other/plan.md"),
            plan("proj/item/review.md"),                   // another doc
            plan("proj/item/history/001/plan.md"),         // a frozen copy
            plan("proj/item/plan-history/0001.md"),        // our own write
            plan("plan.md"),                               // root-level stray
            PathBuf::from("/elsewhere/proj/item/plan.md"), // outside the root
        ];
        assert_eq!(
            changed_plan_items(&root, &paths),
            vec![
                ("proj".to_string(), "item".to_string()),
                ("proj".to_string(), "other".to_string())
            ]
        );
        assert!(changed_plan_items(&root, &[]).is_empty());
        let (items, other) = changed_items(
            &root,
            &[
                root.join("p/a/meta.json"),
                root.join("p/a/history/001/plan.md"),
                root.join("p/b/annotations.json"),
            ],
        );
        assert_eq!(
            (items, other),
            (vec!["p/a".to_string(), "p/b".to_string()], false)
        );
        // A project folder itself, or a stray path, may touch anything.
        assert!(changed_items(&root, &[root.join("p")]).1);
        assert!(changed_items(&root, &[PathBuf::from("/elsewhere/x")]).1);
    }

    #[test]
    fn a_symlinked_root_still_matches_its_own_events() {
        // notify reports the resolved path; on macOS a /tmp root resolves to
        // /private/tmp. Matching only the configured spelling is how live
        // versioning would quietly stop under an isolated HOME.
        let (_g, root) = root();
        // The root has to exist for a symlink to it to resolve — `root()`
        // hands back a path the item-creating helpers make on demand.
        std::fs::create_dir_all(&root).unwrap();
        let link = root.parent().unwrap().join("link-root");
        if std::os::unix::fs::symlink(&root, &link).is_err() {
            return; // no symlink support: nothing to assert
        }
        // The configured root is the link; the event carries the resolved
        // path, which shares no prefix with it.
        let resolved = std::fs::canonicalize(&link)
            .unwrap()
            .join("proj/item/plan.md");
        assert!(!resolved.starts_with(&link));
        assert_eq!(
            changed_plan_items(&link, &[resolved]),
            vec![("proj".to_string(), "item".to_string())]
        );
    }

    #[test]
    fn sanitization_rejects_traversal() {
        let (_g, root) = root();
        assert!(create_item(&root, &req("../evil", "x", "")).is_err());
        assert!(read_meta(&root, "p", "../../etc").is_err());
        assert!(read_doc(&root, "p/x", "s", PLAN_FILE).is_err());
    }

    #[test]
    fn doc_whitelist_enforced() {
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        assert!(write_doc(&root, "p", "item", "meta.json", "{}").is_err());
        assert!(read_doc(&root, "p", "item", "../plan.md").is_err());
        write_doc(&root, "p", "item", PLAN_FILE, "# Plan").unwrap();
        assert_eq!(read_doc(&root, "p", "item", PLAN_FILE).unwrap(), "# Plan");
        // has_plan flips once content exists.
        assert!(load_items(&root).unwrap()[0].has_plan);
    }

    #[test]
    fn agent_review_doc_is_readable_writable_and_flagged() {
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        // Never created by item setup — a missing file reads as empty, so the
        // reviewer's first round can append without a seed step.
        assert_eq!(read_doc(&root, "p", "item", AGENT_REVIEW_FILE).unwrap(), "");
        assert!(!load_items(&root).unwrap()[0].has_agent_review);

        write_doc(&root, "p", "item", AGENT_REVIEW_FILE, "## Review 1\n").unwrap();
        assert_eq!(
            read_doc(&root, "p", "item", AGENT_REVIEW_FILE).unwrap(),
            "## Review 1\n"
        );
        let item = &load_items(&root).unwrap()[0];
        assert!(item.has_agent_review);
        // The two review files stay independent — writing the agent's must never
        // be mistaken for the human decision trail.
        assert!(!item.has_review);
    }

    #[test]
    fn each_explanation_reports_the_forms_it_has() {
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        // Never seeded — a missing file reads as empty so the explain round's
        // first write needs no setup step.
        assert_eq!(read_doc(&root, "p", "item", EXPLAIN_DIFF_FILE).unwrap(), "");
        let item = &load_items(&root).unwrap()[0];
        assert!(!item.diff_explain.md && !item.diff_explain.html);
        assert!(!item.plan_explain.md && !item.plan_explain.html);

        // The two forms of one explanation are tracked apart: the GUI opens on
        // the picture when there is one and falls back to the prose when not.
        write_doc(&root, "p", "item", EXPLAIN_DIFF_FILE, "# What it does\n").unwrap();
        let item = &load_items(&root).unwrap()[0];
        assert!(item.diff_explain.md && !item.diff_explain.html);
        write_doc(&root, "p", "item", EXPLAIN_DIFF_HTML, "<h1>map</h1>").unwrap();
        assert!(load_items(&root).unwrap()[0].diff_explain.html);

        // The two artifacts are tracked apart too — explaining the diff says
        // nothing about the plan.
        assert!(!load_items(&root).unwrap()[0].plan_explain.md);
        write_doc(&root, "p", "item", EXPLAIN_PLAN_FILE, "# What it will do\n").unwrap();
        assert!(load_items(&root).unwrap()[0].plan_explain.md);
    }

    #[test]
    fn the_drift_report_is_a_third_pair_and_nothing_else_writes_it() {
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        let item = &load_items(&root).unwrap()[0];
        assert!(!item.drift_report.md && !item.drift_report.html);
        // Whitelisted for read and write like the other pairs — a document
        // the frontend's tab fetches by name is refused otherwise.
        assert_eq!(read_doc(&root, "p", "item", DRIFT_FILE).unwrap(), "");
        assert_eq!(read_doc(&root, "p", "item", DRIFT_HTML).unwrap(), "");

        // Each form tracked apart, so the tab opens on the map when there is
        // one and falls back to the comparison text when not.
        write_doc(&root, "p", "item", DRIFT_FILE, "# Plan vs changes\n").unwrap();
        let item = &load_items(&root).unwrap()[0];
        assert!(item.drift_report.md && !item.drift_report.html);
        write_doc(&root, "p", "item", DRIFT_HTML, "<h1>map</h1>").unwrap();
        assert!(load_items(&root).unwrap()[0].drift_report.html);

        // Writing it says nothing about either explanation: three documents,
        // three rounds, and a round on one must never claim another's tab.
        let item = &load_items(&root).unwrap()[0];
        assert!(!item.diff_explain.any());
        assert!(!item.plan_explain.any());

        // …and neither explanation's files feed the drift pair. The legacy
        // fallback is what makes this worth asserting: the other two pairs
        // each accept a second filename, so a copy-paste of that argument
        // would silently make `structure.md` light up this tab.
        write_doc(&root, "p", "item", STRUCTURE_FILE, "# old\n").unwrap();
        write_doc(&root, "p", "item", BLUEPRINT_FILE, "# older\n").unwrap();
        std::fs::remove_file(root.join("p").join("item").join(DRIFT_FILE)).unwrap();
        std::fs::remove_file(root.join("p").join("item").join(DRIFT_HTML)).unwrap();
        let item = &load_items(&root).unwrap()[0];
        assert!(
            !item.drift_report.any(),
            "the drift pair must have no legacy filename"
        );
        assert!(item.diff_explain.md && item.plan_explain.md);
    }

    #[test]
    fn an_older_items_single_file_explanation_still_counts() {
        // `structure.md` / `blueprint.md` predate the md+html pairs. An item
        // explained by an older clash must keep its tab, so the legacy name
        // reads as the markdown form.
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        write_doc(&root, "p", "item", STRUCTURE_FILE, "# old\n").unwrap();
        write_doc(&root, "p", "item", BLUEPRINT_FILE, "# older\n").unwrap();
        let item = &load_items(&root).unwrap()[0];
        assert!(item.diff_explain.md && !item.diff_explain.html);
        assert!(item.plan_explain.md && !item.plan_explain.html);
    }

    #[test]
    fn meta_write_stamps_updated_at() {
        let (_g, root) = root();
        let item = create_item(&root, &req("p", "item", "")).unwrap();
        let mut meta = item.meta.clone();
        meta.status = WorkflowStatus::Planning;
        meta.updated_at = 0;
        write_meta(&root, "p", "item", &meta).unwrap();
        let back = read_meta(&root, "p", "item").unwrap();
        assert_eq!(back.status, WorkflowStatus::Planning);
        assert!(back.updated_at > 0);
        assert_eq!(back.created_at, item.meta.created_at);
    }

    #[test]
    fn annotations_round_trip_and_open_count() {
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        let mut file = AnnotationsFile::default();
        file.annotations.push(Annotation {
            id: "a-1".into(),
            file: "src/lib.rs".into(),
            line: 3,
            body: "open one".into(),
            ..Annotation::default()
        });
        file.annotations.push(Annotation {
            id: "a-2".into(),
            status: AnnotationStatus::Addressed,
            ..Annotation::default()
        });
        write_annotations(&root, "p", "item", &file).unwrap();
        let back = read_annotations(&root, "p", "item").unwrap();
        assert_eq!(back.annotations.len(), 2);
        assert_eq!(load_items(&root).unwrap()[0].open_annotations, 1);
    }

    #[test]
    fn malformed_annotations_error_on_read_but_not_listing() {
        let (_g, root) = root();
        let item = create_item(&root, &req("p", "item", "")).unwrap();
        std::fs::write(Path::new(&item.path).join(ANNOTATIONS_FILE), "{not json").unwrap();
        // Direct read errors (a blind save would clobber review data)…
        assert!(read_annotations(&root, "p", "item").is_err());
        // …but the listing survives with a zero count.
        let items = load_items(&root).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].open_annotations, 0);
    }

    #[test]
    fn an_agent_written_bare_array_reads_as_the_same_annotations() {
        let (_g, root) = root();
        let item = create_item(&root, &req("p", "item", "")).unwrap();
        std::fs::write(
            Path::new(&item.path).join(ANNOTATIONS_FILE),
            r#"[{"id":"r1-1","status":"open","author":"agent"},{"id":"r1-2","status":"addressed"}]"#,
        )
        .unwrap();
        assert_eq!(load_items(&root).unwrap()[0].open_annotations, 1);
        let file = read_annotations(&root, "p", "item").unwrap();
        assert_eq!(file.annotations.len(), 2);
        // The next write restores the canonical shape.
        write_annotations(&root, "p", "item", &file).unwrap();
        let raw = std::fs::read_to_string(Path::new(&item.path).join(ANNOTATIONS_FILE)).unwrap();
        assert!(raw.trim_start().starts_with('{'));
    }

    #[test]
    fn malformed_meta_skips_item_not_list() {
        let (_g, root) = root();
        create_item(&root, &req("p", "good", "")).unwrap();
        let bad = root.join("p").join("bad");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join(META_FILE), "{not json").unwrap();
        // A dir without meta.json is not an item at all.
        std::fs::create_dir_all(root.join("p").join("not-an-item")).unwrap();

        let items = load_items(&root).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].slug, "good");
    }

    #[test]
    fn snapshot_writes_history_and_leaves_meta_alone() {
        let (_g, root) = root();
        let item = create_item(&root, &req("p", "item", "")).unwrap();
        let iter = snapshot_iteration(&root, "p", "item", "diff --git a/x b/x\n").unwrap();
        assert_eq!(iter, 1);
        let snap = Path::new(&item.path).join("history").join("001");
        assert!(snap.join("diff.patch").is_file());
        assert!(snap.join(ANNOTATIONS_FILE).is_file());
        // meta untouched — the caller owns the iteration bump.
        assert_eq!(read_meta(&root, "p", "item").unwrap().iteration, 1);
        assert_eq!(
            read_history_diff(&root, "p", "item", 1).unwrap(),
            "diff --git a/x b/x\n"
        );

        // Retry after a partial failure overwrites the same snapshot dir.
        let again = snapshot_iteration(&root, "p", "item", "diff v2\n").unwrap();
        assert_eq!(again, 1);
        assert_eq!(
            read_history_diff(&root, "p", "item", 1).unwrap(),
            "diff v2\n"
        );

        // Listing picks up the snapshot.
        assert_eq!(load_items(&root).unwrap()[0].history_iterations, vec![1]);
    }

    #[test]
    fn snapshot_freezes_the_plan_when_one_exists() {
        let (_g, root) = root();
        // No plan → no plan file in the snapshot, and reading it says so.
        create_item(&root, &req("p", "no-plan", "")).unwrap();
        snapshot_iteration(&root, "p", "no-plan", "d").unwrap();
        assert_eq!(read_history_plan(&root, "p", "no-plan", 1).unwrap(), None);

        // With a plan → frozen copy, still readable after the live plan moves on.
        create_item(&root, &req("p", "planned", "")).unwrap();
        write_doc(&root, "p", "planned", PLAN_FILE, "# v1 plan\n").unwrap();
        snapshot_iteration(&root, "p", "planned", "d").unwrap();
        write_doc(&root, "p", "planned", PLAN_FILE, "# v2 plan\n").unwrap();
        assert_eq!(
            read_history_plan(&root, "p", "planned", 1)
                .unwrap()
                .as_deref(),
            Some("# v1 plan\n")
        );
        // A snapshot that predates plan snapshotting reads as None, not an error.
        assert_eq!(read_history_plan(&root, "p", "planned", 7).unwrap(), None);
    }

    #[test]
    fn a_handoffs_decisions_are_kept_and_written_only_when_it_changes() {
        let (_g, root) = root();
        create_item(&root, &req("p", "asks", "")).unwrap();
        let dir = root.join("p").join("asks");
        // A hand-off that asks nothing leaves no file behind.
        std::fs::write(dir.join(HANDOFF_FILE), "# Hand-off\n## Unsure\n- nothing\n").unwrap();
        load_items(&root).unwrap();
        assert!(!dir.join(DECISIONS_FILE).exists());
        let handoff = "# Hand-off — implement\n## Unsure / needs your decision\n- [D1] keep it?\n";
        std::fs::write(dir.join(HANDOFF_FILE), handoff).unwrap();
        let items = load_items(&root).unwrap();
        assert_eq!(items[0].decisions[0].id, "D1");
        let first = std::fs::metadata(dir.join(DECISIONS_FILE))
            .unwrap()
            .modified()
            .unwrap();
        update_decisions(&root, "p", "asks", &mut |f| {
            crate::application::decisions::answer_decision(f, "D1", "yes", 1).is_ok()
        })
        .unwrap();
        // The next hand-off overwrites handoff.md; the answer stays.
        std::fs::write(dir.join(HANDOFF_FILE), "# Hand-off\n## Unsure\n- nothing\n").unwrap();
        let items = load_items(&root).unwrap();
        assert_eq!(
            items[0].decisions[0].status,
            crate::domain::workflow::DecisionStatus::Answered
        );
        // An unchanged hand-off writes nothing.
        let written = std::fs::metadata(dir.join(DECISIONS_FILE))
            .unwrap()
            .modified()
            .unwrap();
        load_items(&root).unwrap();
        let again = std::fs::metadata(dir.join(DECISIONS_FILE))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(written, again);
        assert!(written >= first);
        // A malformed file is neither synced over nor written by an answer.
        std::fs::write(dir.join(DECISIONS_FILE), "{oops").unwrap();
        assert!(load_items(&root).unwrap()[0].decisions.is_empty());
        assert!(update_decisions(&root, "p", "asks", &mut |_| true).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join(DECISIONS_FILE)).unwrap(),
            "{oops"
        );
    }

    #[test]
    fn snapshot_freezes_the_handoff() {
        let (_g, root) = root();
        create_item(&root, &req("p", "h", "")).unwrap();
        let dir = root.join("p").join("h");
        std::fs::write(dir.join(HANDOFF_FILE), "# Hand-off — plan\n").unwrap();
        snapshot_iteration(&root, "p", "h", "d").unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join(HISTORY_DIR).join("001").join(HANDOFF_FILE)).unwrap(),
            "# Hand-off — plan\n"
        );
    }

    #[test]
    fn terminal_items_skip_annotation_and_history_reads() {
        let (_g, root) = root();
        let item = create_item(&root, &req("p", "item", "")).unwrap();
        snapshot_iteration(&root, "p", "item", "d").unwrap();
        let mut file = AnnotationsFile::default();
        file.annotations.push(Annotation::default()); // open by default
        write_annotations(&root, "p", "item", &file).unwrap();

        let mut meta = item.meta.clone();
        meta.status = WorkflowStatus::Done;
        write_meta(&root, "p", "item", &meta).unwrap();

        let listed = &load_items(&root).unwrap()[0];
        assert_eq!(listed.open_annotations, 0);
        assert!(listed.history_iterations.is_empty());
    }

    #[test]
    fn review_audit_trail_appends() {
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        let ann = Annotation {
            file: "src/a.rs".into(),
            line: 12,
            body: "rename this".into(),
            ..Annotation::default()
        };
        append_review_iteration(&root, "p", "item", 1, "Tighten the API", &[ann]).unwrap();
        append_review_iteration(&root, "p", "item", 2, "Second round", &[]).unwrap();
        let review = read_doc(&root, "p", "item", REVIEW_FILE).unwrap();
        assert!(review.contains("## Iteration 1"));
        assert!(review.contains("Tighten the API"));
        assert!(review.contains("`src/a.rs:12` — rename this"));
        assert!(review.contains("## Iteration 2"));
        let one = review.find("## Iteration 1").unwrap();
        let two = review.find("## Iteration 2").unwrap();
        assert!(one < two, "append-only ordering");
    }

    #[test]
    fn review_append_retry_replaces_the_stale_section() {
        // Request-changes appends the section before the meta write bumps
        // `iteration`; a crash between the two retries with the same number.
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        append_review_iteration(&root, "p", "item", 1, "first attempt", &[]).unwrap();
        append_review_iteration(&root, "p", "item", 1, "retried note", &[]).unwrap();
        let review = read_doc(&root, "p", "item", REVIEW_FILE).unwrap();
        assert_eq!(review.matches("## Iteration 1").count(), 1, "{review}");
        // The retry's note wins — it is the fresher one.
        assert!(review.contains("retried note"));
        assert!(!review.contains("first attempt"));

        // Earlier iterations are untouched by a later retry, and `Iteration 1`
        // never matches `Iteration 10`.
        append_review_iteration(&root, "p", "item", 10, "round ten", &[]).unwrap();
        append_review_iteration(&root, "p", "item", 10, "round ten retry", &[]).unwrap();
        let review = read_doc(&root, "p", "item", REVIEW_FILE).unwrap();
        assert!(review.contains("retried note"));
        assert_eq!(review.matches("## Iteration 10").count(), 1);
        assert!(review.contains("round ten retry"));
    }

    #[test]
    fn missing_history_diff_is_a_clear_error() {
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        let err = read_history_diff(&root, "p", "item", 7).unwrap_err();
        assert!(err.to_string().contains("iteration 7"));
    }

    #[test]
    fn delete_item_removes_recursively() {
        let (_g, root) = root();
        create_item(&root, &req("p", "item", "")).unwrap();
        snapshot_iteration(&root, "p", "item", "d").unwrap();
        delete_item(&root, "p", "item").unwrap();
        assert!(load_items(&root).unwrap().is_empty());
        assert!(delete_item(&root, "p", "item").is_err());
    }
}
