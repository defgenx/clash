//! Pure workflow logic — no IO, unit-tested directly.
//!
//! Home of everything the Workflows feature computes without touching the
//! filesystem: slugs, line hashing, annotation re-anchoring (over
//! `application::diff`'s structural parse), attention/notification
//! transition detection, and the agent kickoff prompt.

use std::collections::HashMap;

use crate::application::diff::{FileDiff, HunkLine};
use crate::domain::workflow::{
    AgentReviewSummary, Annotation, DiffSide, WorkflowItem, WorkflowMode, WorkflowStatus,
};

// ── Slugs ───────────────────────────────────────────────────────────────

/// Turn a human title into a filesystem-safe item slug: lowercase ASCII
/// alphanumerics, runs of anything else collapse to a single `-`, trimmed.
/// Never emits path separators or `..`, and never returns an empty string
/// (falls back to `"item"`).
///
/// Colons are excluded by construction — the GUI embeds `project/slug` in
/// `view:workflow:<project>/<slug>` tab keys, where a `:` would break the
/// tab-owner parsing.
pub fn slugify(title: &str) -> String {
    let out = crate::application::ids::slugify(title, usize::MAX);
    if out.is_empty() {
        "item".to_string()
    } else {
        out
    }
}

/// A renamed item title: trimmed, one line, never empty. Renaming changes only
/// the title — the slug is the item's on-disk identity (directory, tab keys,
/// recorded sessions), so it stays as created.
pub fn normalize_item_title(title: &str) -> Result<String, String> {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return Err("A workflow item needs a title".to_string());
    }
    Ok(title)
}

/// A user-supplied diff base: a branch name on `origin`, empty for "the origin
/// default branch". A leading `origin/` is dropped because the diff already
/// prefixes it (`origin/origin/main` resolves to nothing and the diff silently
/// falls back to uncommitted changes only).
pub fn normalize_diff_base(base: &str) -> Result<String, String> {
    let base = base.trim();
    let base = base.strip_prefix("origin/").unwrap_or(base);
    if base.starts_with('-')
        || base.contains("..")
        || base
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c))
    {
        return Err(format!("Not a branch name: '{}'", base));
    }
    Ok(base.to_string())
}

// ── Line hashing ────────────────────────────────────────────────────────

/// FNV-1a 64-bit over the *trimmed* line text, rendered as lowercase hex.
///
/// Trimming makes the hash robust to indentation changes and CRLF/LF
/// differences (`\r` is whitespace). Hand-rolled because clash has no hashing
/// crate and stability across versions matters more than speed here.
pub fn line_hash(line: &str) -> String {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    for b in line.trim().bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(PRIME);
    }
    format!("{:016x}", hash)
}

// ── Annotation anchoring ────────────────────────────────────────────────

/// An annotation resolved against the *current* diff.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnchoredAnnotation {
    pub annotation: Annotation,
    /// Line number (on the annotation's side) in the current diff, when the
    /// anchor still resolves. `None` when orphaned.
    pub current_line: Option<u32>,
    /// The file the annotation resolves to in the current diff (follows
    /// renames). Falls back to the stored file when orphaned.
    pub current_file: String,
    /// True when the anchor no longer exists in the current diff. The GUI
    /// renders these in a per-file "unanchored" tray — never dropped.
    pub orphaned: bool,
}

/// Line number of `rec` on the given diff side, if it exists there.
fn side_line_no(rec: &HunkLine, side: DiffSide) -> Option<u32> {
    match side {
        DiffSide::Old => rec.old_no,
        DiffSide::New => rec.new_no,
    }
}

/// Resolve every annotation against the current diff.
///
/// Match order per annotation:
/// 1. exact `file + side + line` whose trimmed-content hash still matches;
/// 2. content-hash search within the same file (renames followed via
///    `rename from` headers), nearest to the stored line wins;
/// 3. no match → `orphaned: true`.
///
/// Annotations with an empty hash (hand-written files) get one computed from
/// `line_content` when available; with neither, only an exact line-number
/// match can anchor them.
pub fn anchor_annotations(
    files: &[FileDiff],
    annotations: &[Annotation],
) -> Vec<AnchoredAnnotation> {
    annotations
        .iter()
        .map(|ann| anchor_one(files, ann))
        .collect()
}

fn anchor_one(files: &[FileDiff], ann: &Annotation) -> AnchoredAnnotation {
    let hash = if !ann.line_content_hash.is_empty() {
        ann.line_content_hash.clone()
    } else if !ann.line_content.is_empty() {
        line_hash(&ann.line_content)
    } else {
        String::new()
    };

    // The annotated file in the current diff: direct path match first, then
    // follow a rename (old annotated path == `rename from`).
    let file = files
        .iter()
        .find(|f| f.path() == ann.file || f.old_path == ann.file)
        .or_else(|| {
            files
                .iter()
                .find(|f| f.renamed_from.as_deref() == Some(ann.file.as_str()))
        });

    let Some(file) = file else {
        return AnchoredAnnotation {
            annotation: ann.clone(),
            current_line: None,
            current_file: ann.file.clone(),
            orphaned: true,
        };
    };

    let lines = file.hunks.iter().flat_map(|h| h.lines.iter());

    // Pass 1: exact position, content still matching (or no hash to check).
    for rec in lines.clone() {
        if side_line_no(rec, ann.side) == Some(ann.line) {
            let content_ok = hash.is_empty() || line_hash(&rec.text) == hash;
            if content_ok {
                return AnchoredAnnotation {
                    annotation: ann.clone(),
                    current_line: Some(ann.line),
                    current_file: file.path().to_string(),
                    orphaned: false,
                };
            }
            break;
        }
    }

    // Pass 2: content search, nearest to the original line.
    if !hash.is_empty() {
        let mut best: Option<u32> = None;
        for rec in lines {
            let Some(no) = side_line_no(rec, ann.side) else {
                continue;
            };
            if line_hash(&rec.text) != hash {
                continue;
            }
            let better = match best {
                None => true,
                Some(b) => no.abs_diff(ann.line) < b.abs_diff(ann.line),
            };
            if better {
                best = Some(no);
            }
        }
        if let Some(no) = best {
            return AnchoredAnnotation {
                annotation: ann.clone(),
                current_line: Some(no),
                current_file: file.path().to_string(),
                orphaned: false,
            };
        }
    }

    AnchoredAnnotation {
        annotation: ann.clone(),
        current_line: None,
        current_file: file.path().to_string(),
        orphaned: true,
    }
}

// ── Attention ledger (notification transition detection) ───────────────

/// A workflow item that just entered a decision-needed state through an
/// external write (i.e. the agent, not a clash button).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttentionEvent {
    pub project: String,
    pub slug: String,
    pub title: String,
    pub status: WorkflowStatus,
    /// The status the item left — `Reviewing` means a review round just
    /// handed back, which the GUI reports with the round's verdict.
    pub from: WorkflowStatus,
}

/// Pure transition detector behind workflow notifications.
///
/// The GUI holds one of these in a mutex: every reload calls [`observe`];
/// every clash-side mutation calls [`record_local_write`] right after
/// persisting, so the watcher-triggered reload that follows sees no
/// transition — the user is never notified about their own click. Only
/// external (agent) writes produce events.
///
/// [`observe`]: AttentionLedger::observe
/// [`record_local_write`]: AttentionLedger::record_local_write
#[derive(Debug, Default)]
pub struct AttentionLedger {
    prev: HashMap<(String, String), WorkflowStatus>,
}

impl AttentionLedger {
    /// Pre-seed the ledger with a status clash itself just wrote.
    pub fn record_local_write(&mut self, project: &str, slug: &str, status: WorkflowStatus) {
        self.prev
            .insert((project.to_string(), slug.to_string()), status);
    }

    /// Compare the freshly-loaded items against the previous observation and
    /// return the items that transitioned *into* a `needs_attention` state.
    /// The first observation of an item seeds the ledger silently (no
    /// notification replay on app start).
    pub fn observe(&mut self, items: &[WorkflowItem]) -> Vec<AttentionEvent> {
        let mut events = Vec::new();
        for item in items {
            let key = (item.project.clone(), item.slug.clone());
            let status = item.meta.status;
            match self.prev.insert(key, status) {
                Some(prev) if prev != status && status.needs_attention() => {
                    events.push(AttentionEvent {
                        project: item.project.clone(),
                        slug: item.slug.clone(),
                        title: item.meta.title.clone(),
                        status,
                        from: prev,
                    });
                }
                _ => {}
            }
        }
        events
    }
}

// ── Agent review report parsing ─────────────────────────────────────────

/// Pure: parse the **last** judging `## Review <n> …` round out of
/// `agent-review.md` (explanation rounds skipped — see `last_round_bounds`).
///
/// The section shape is contractual (the `clash-review` skill's Finish step):
/// a `## Review <n> — <heading>` heading, a `**Verdict:**` paragraph, and a
/// `### Published` list. Everything is parsed leniently — a missing piece
/// yields an empty field, never a parse failure, because the file is
/// agent-written prose.
pub fn latest_agent_review(md: &str) -> Option<AgentReviewSummary> {
    let lines: Vec<&str> = md.lines().collect();
    let (start, end, round) = last_round_bounds(&lines)?;
    Some(parse_round(&lines, start, end, round))
}

/// Pure: every `## Review <n>` round of `agent-review.md`, in file order —
/// the Timeline view renders one card per round, not just the latest.
pub fn all_agent_reviews(md: &str) -> Vec<AgentReviewSummary> {
    let lines: Vec<&str> = md.lines().collect();
    round_starts(&lines)
        .into_iter()
        .map(|(start, round)| {
            // A round's section ends at the next H2 of any kind — same rule as
            // `last_round_bounds`, so an interleaved "## Addendum" never leaks
            // into the preceding round's content.
            let end = next_h2(&lines, start).unwrap_or(lines.len());
            parse_round(&lines, start, end, round)
        })
        .collect()
}

/// Pure: the kickoff of a **discussion** session — a conversation about a
/// workflow item, not a round. Change requests carry decisions; this carries
/// questions ("why did the plan pick X?", "what is left in w2?"), so it gives
/// the session the item's context and keeps it from acting: it reads every
/// file it likes, changes none of the item's and none of the code unless the
/// human asks in the conversation, and never moves the item. A decision that
/// comes out of it is recorded the way every decision is — as a change
/// request in clash — so the item's history stays the one record. `topic` is
/// what the human wanted to talk about, if they said.
/// What each file of an item directory holds, for the discussion's file map.
/// Directories end in `/`.
const DISCUSSION_FILES: &[(&str, &str)] = &[
    ("meta.json", "status, branch, PRs, waves record (clash's)"),
    ("plan.md", "the current plan"),
    ("waves.json", "the waves: ids, dependencies, areas, tickets, PRs"),
    ("review.md", "the human's change requests, one section per iteration, newest last"),
    ("agent-review.md", "every review round's findings and verdict, newest last — large; grep for the round you need"),
    ("annotations.json", "line comments on the diff (human's and reviewers')"),
    ("handoff.md", "the last agent's hand-off: what landed, what is left"),
    ("decisions.json", "the decisions agents asked the human, with any answers (clash's)"),
    ("explain-plan.md", "an explanation of what the plan will do"),
    ("explain-diff.md", "an explanation of what the change did"),
    ("structure.md", "an older explanation of the change"),
    ("drift.md", "plan vs what was built: every divergence, graded"),
    ("plan-history/", "earlier versions of the plan"),
    ("history/", "each change round's frozen plan and diff"),
];

/// Pure: the kickoff of a Discuss session. `files` names what the item
/// directory holds (top-level entries, directories ending in `/`); only the
/// known ones are mapped, so the session knows where an answer lives without
/// reading anything up front.
pub fn discussion_prompt(
    meta: &crate::domain::workflow::WorkflowMeta,
    slug: &str,
    item_dir: &str,
    files: &[String],
    topic: Option<&str>,
    repos: &str,
) -> String {
    let title = if meta.title.trim().is_empty() {
        slug
    } else {
        meta.title.trim()
    };
    let mut facts = vec![format!(
        "status `{}` (iteration {})",
        meta.status.as_str(),
        meta.iteration.max(1)
    )];
    if !meta.branch.trim().is_empty() {
        facts.push(format!("branch `{}`", meta.branch.trim()));
    }
    let prs: Vec<&str> = meta
        .pr
        .iter()
        .chain(meta.linked_prs.iter())
        .map(|p| p.url.trim())
        .filter(|u| !u.is_empty())
        .collect();
    if !prs.is_empty() {
        facts.push(format!("PRs {}", prs.join(", ")));
    }
    if !meta.waves.done.is_empty() {
        facts.push(format!("waves signed off: {}", meta.waves.done.join(", ")));
    }
    if !meta.waves.scope.is_empty() {
        facts.push(format!(
            "waves in the current round: {}",
            meta.waves.scope.join(", ")
        ));
    }
    if !meta.ticket.trim().is_empty() {
        facts.push(format!("ticket {}", meta.ticket.trim()));
    }
    let opening = match topic.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => format!("The human wants to talk about: {t}\n\nAnswer that first."),
        None => "Say in one or two lines where the item stands — from the facts above \
                 alone, reading nothing — then ask what they want to discuss."
            .to_string(),
    };
    let map: Vec<String> = DISCUSSION_FILES
        .iter()
        .filter(|(name, _)| files.iter().any(|f| f == name))
        .map(|(name, what)| format!("- {name} — {what}"))
        .collect();
    let map = if map.is_empty() {
        "- (no workflow files yet)".to_string()
    } else {
        map.join("\n")
    };
    let moves = discussion_moves(meta);
    let moves = if moves.is_empty() {
        "none from here".to_string()
    } else {
        moves
            .iter()
            .map(|s| format!("`{}`", s.as_str()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "This is a conversation about the clash workflow item \"{title}\" — not a \
         workflow round. Workflow item directory: {item_dir} ({facts}).\n\n\
         What the item directory holds:\n{map}\n\
         {code}\n\n\
         Do not read these up front. Start from the facts above; open a file only when \
         a question needs it, and only the one that answers it — the section you need \
         (grep, or a line range), not the whole file. Never read everything \"for \
         context\".\n\n\
         Rules for this session:\n\
         - Change the item only when the human asks for it in this conversation; then \
         you may edit plan.md, waves.json and annotations.json, and move its status. \
         Re-read meta.json right before any write: while its status is `planning`, \
         `implementing` or `reviewing`, another agent owns the item — say so and write \
         nothing.\n\
         - A status move is a change of `status` in meta.json, every other field left \
         as it is, to one of: {moves}. Never move an item in waves to `done` while a \
         wave is not signed off.\n\
         - Never edit what clash keeps: history/, plan-history/, run.json, \
         explainers.json, review.md, agent-review.md, and meta.json's other fields \
         (iteration, reviewRound, review, waves, phase, sessionId, appliedReviewKey).\n\
         - Do not edit code, commit, push or post anywhere unless the human asks for \
         it in this conversation.\n\
         - A decision that is work for the next round belongs in a change request: \
         suggest recording it in clash (Request changes…) with the note you would \
         write — that is what the next round reads, and it snapshots the round.\n\n\
         {opening}",
        facts = facts.join(", "),
        code = if repos.trim().is_empty() {
            "The code is in the current directory (git log / git diff against the item's \
             base for what changed)."
                .to_string()
        } else {
            repos.trim().to_string()
        }
    )
}

/// What removing an item may clean up besides its directory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CleanupTargets {
    /// The item's own worktree — never the repo checkout itself.
    pub worktree: Option<String>,
    /// The local branch clash created for the item. Never on review-only
    /// items (the branch predates the item), never the base or a trunk name.
    pub branch: Option<String>,
}

/// Pure: see [`CleanupTargets`].
pub fn cleanup_targets(meta: &crate::domain::workflow::WorkflowMeta) -> CleanupTargets {
    let repo = meta.repo_path.trim().trim_end_matches('/');
    let worktree = meta
        .worktree
        .as_deref()
        .map(|w| w.trim().trim_end_matches('/'))
        .filter(|w| !w.is_empty() && *w != repo)
        .map(str::to_string);
    let branch = meta.branch.trim();
    let protected = ["main", "master", "develop", "trunk", meta.base.trim()];
    let branch =
        (!branch.is_empty() && !meta.mode.is_review_only() && !protected.contains(&branch))
            .then(|| branch.to_string());
    CleanupTargets { worktree, branch }
}

/// Pure: the status moves a Discuss session may make when asked — the parked
/// stages reachable from here, forward or back. Never a stage that claims an
/// agent (`planning`, `implementing`, `reviewing`) and never
/// `changes-requested`, which is queued by requesting changes.
pub fn discussion_moves(meta: &crate::domain::workflow::WorkflowMeta) -> Vec<WorkflowStatus> {
    use WorkflowStatus::*;
    if meta.status.is_working() {
        return Vec::new();
    }
    let mut out = meta.status.rewind_targets(meta.mode);
    for next in [PlanReview, DiffReview, PrDraft, PrReady, Done, Abandoned] {
        if meta.status.can_transition_to(next) && !out.contains(&next) {
            out.push(next);
        }
    }
    out
}

/// Pure: per judging target, how many of its latest rounds in a row — counted
/// back from the newest — asked for their findings to be applied
/// (`**Apply:** yes`). It measures an unbroken review → fix → review run: a
/// round that judged its findings not worth applying, or declared nothing,
/// ends it. The next-step recommender stops proposing another round of a
/// target once its streak reaches its limit, so neither a suggestion nor
/// autopilot can circle review and fix forever. Explanations judge nothing
/// and are left out.
pub fn review_streaks(rounds: &[AgentReviewSummary]) -> std::collections::BTreeMap<String, u32> {
    let mut out = std::collections::BTreeMap::new();
    let mut closed = std::collections::BTreeSet::new();
    for r in rounds.iter().rev() {
        let target = crate::domain::workflow::ReviewTarget::canonical(&r.target);
        if target.is_empty()
            || crate::domain::workflow::ReviewTarget::name_explains(&target)
            || closed.contains(&target)
        {
            continue;
        }
        if r.apply == Some(true) {
            *out.entry(target).or_insert(0) += 1;
        } else {
            closed.insert(target);
        }
    }
    out
}

/// Which lines sit inside a fenced code block (the fence lines included). A
/// round that quotes plan text holds `## ` lines that are not headings.
fn fenced_lines(lines: &[&str]) -> Vec<bool> {
    let mut open: Option<(char, usize)> = None;
    lines
        .iter()
        .map(|l| {
            let t = l.trim_start();
            let c = t.chars().next().filter(|c| *c == '`' || *c == '~');
            let n = c.map_or(0, |c| t.chars().take_while(|x| *x == c).count());
            match (open, c) {
                (Some((oc, on)), Some(c)) if c == oc && n >= on && t[n..].trim().is_empty() => {
                    open = None;
                    true
                }
                (Some(_), _) => true,
                (None, Some(c)) if n >= 3 => {
                    open = Some((c, n));
                    true
                }
                (None, _) => false,
            }
        })
        .collect()
}

/// Indices and round numbers of every `## Review <n>` heading.
fn round_starts(lines: &[&str]) -> Vec<(usize, u32)> {
    let fenced = fenced_lines(lines);
    lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !fenced[*i])
        .filter_map(|(i, l)| {
            let round = l
                .strip_prefix("## Review ")?
                .split_whitespace()
                .next()?
                .trim_end_matches(|c: char| !c.is_ascii_digit())
                .parse::<u32>()
                .ok()?;
            Some((i, round))
        })
        .collect()
}

/// Index of the first `## ` heading after `start`, if any.
fn next_h2(lines: &[&str], start: usize) -> Option<usize> {
    let fenced = fenced_lines(lines);
    (start + 1..lines.len()).find(|&i| !fenced[i] && lines[i].starts_with("## "))
}

fn parse_round(lines: &[&str], start: usize, end: usize, round: u32) -> AgentReviewSummary {
    let rest = lines[start].strip_prefix("## Review ").unwrap_or_default();
    let rest = rest.trim_start();
    let round_tok = rest.split_whitespace().next().unwrap_or_default();
    let heading = rest
        .strip_prefix(round_tok)
        .unwrap_or_default()
        .trim_start()
        .trim_start_matches(['—', '–', '-', ':'])
        .trim()
        .to_string();
    let section = &lines[start + 1..end];

    // Verdict: from the `**Verdict:**` marker to the first blank line,
    // collapsed to one line.
    let verdict = section
        .iter()
        .position(|l| l.trim_start().starts_with("**Verdict:**"))
        .map(|i| {
            let mut parts: Vec<&str> = Vec::new();
            let first = section[i].trim_start().trim_start_matches("**Verdict:**");
            parts.push(first.trim());
            for l in &section[i + 1..] {
                if l.trim().is_empty() || l.starts_with('#') {
                    break;
                }
                parts.push(l.trim());
            }
            parts.join(" ").trim().to_string()
        })
        .unwrap_or_default();

    // Published: the non-empty lines under `### Published`, bullets stripped.
    let published = section
        .iter()
        .position(|l| l.trim() == "### Published")
        .map(|i| {
            let mut out = Vec::new();
            let mut para: Vec<&str> = Vec::new();
            for l in &section[i + 1..] {
                if l.starts_with('#') {
                    break;
                }
                let t = l.trim();
                if t.is_empty() {
                    continue;
                }
                // A new bullet closes the previous one; continuation lines of
                // a wrapped bullet are joined onto it.
                if let Some(item) = t.strip_prefix("- ") {
                    if !para.is_empty() {
                        out.push(para.join(" "));
                    }
                    para = vec![item.trim()];
                } else if !para.is_empty() {
                    para.push(t);
                } else {
                    para = vec![t];
                }
            }
            if !para.is_empty() {
                out.push(para.join(" "));
            }
            out
        })
        .unwrap_or_default();

    // Apply: the round's call on whether its findings should become a change
    // round now — `**Apply:** yes|no — <reason>`. Parsed like the verdict (one
    // marker, one paragraph) but reduced to a tri-state: anything that is not
    // recognizably yes or no leaves it undeclared rather than guessing, because
    // clash launches an agent off a `yes`.
    let (apply, apply_reason) = section
        .iter()
        .position(|l| l.trim_start().starts_with("**Apply:**"))
        .map(|i| {
            let mut parts: Vec<&str> = Vec::new();
            parts.push(
                section[i]
                    .trim_start()
                    .trim_start_matches("**Apply:**")
                    .trim(),
            );
            for l in &section[i + 1..] {
                if l.trim().is_empty() || l.starts_with('#') {
                    break;
                }
                parts.push(l.trim());
            }
            let text = parts.join(" ").trim().to_string();
            let head = text
                .split(['—', '-', '.', ',', ':'])
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let decided = match head.as_str() {
                "yes" | "y" | "true" | "apply" => Some(true),
                "no" | "n" | "false" | "hold" => Some(false),
                _ => None,
            };
            // The reason is whatever follows the verdict word; when the round
            // wrote only "yes", there is no reason and saying so is honest.
            let reason = text[head.len().min(text.len())..]
                .trim_start_matches(|c: char| "—-:., \t".contains(c))
                .trim()
                .to_string();
            (decided, if decided.is_some() { reason } else { text })
        })
        .unwrap_or((None, String::new()));

    // The target is the heading's first word (`## Review 2 — diff · deep · …`).
    // Round numbers restart per target, so the pair is the round's identity and
    // neither half is optional.
    //
    // Normalized, because the explainer targets were renamed: a round written
    // as `structure` counts toward `explain-diff`'s tally, or the next
    // explainer round on an existing item restarts at 1 and its identity
    // collides with a round already in the file.
    let (next, next_reason) = parse_next_marker(section);

    let target = crate::domain::workflow::ReviewTarget::canonical(
        heading
            .split(['·', ' '])
            .find(|t| !t.trim().is_empty())
            .unwrap_or_default(),
    );

    AgentReviewSummary {
        round,
        target,
        heading,
        verdict,
        published,
        apply,
        apply_reason,
        next,
        next_reason,
    }
}

/// The recommended-next-step vocabulary shared by every `**Next:**` line —
/// reviewer rounds in `agent-review.md` and the executor's `handoff.md`.
/// Mirrored by `gui/dist/wf-next.js`; contract in `docs/workflows.md`.
pub const NEXT_ACTIONS: &[&str] = &[
    "apply",
    "approve",
    "plan-review",
    "code-review",
    "deep-review",
    "drift",
    "answer-comments",
];

/// Pure: the `**Next:** <action> — <reason>` marker in `lines`, as
/// `(action, reason)`. An action outside [`NEXT_ACTIONS`] yields `("", "")`:
/// the recommender must never act on a word it does not know.
pub fn parse_next_marker(lines: &[&str]) -> (String, String) {
    let Some(line) = lines
        .iter()
        .find_map(|l| l.trim_start().strip_prefix("**Next:**"))
    else {
        return (String::new(), String::new());
    };
    let text = line.trim();
    let action = text
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .trim_matches(|c: char| "`*.,:;".contains(c))
        .to_ascii_lowercase();
    if !NEXT_ACTIONS.contains(&action.as_str()) {
        return (String::new(), String::new());
    }
    let reason = text
        .split_once(['—', ':'])
        .map(|(_, r)| r)
        .or_else(|| text.split_once(" - ").map(|(_, r)| r))
        .unwrap_or_default()
        .trim()
        .to_string();
    (action, reason)
}

/// Pure: parse the executor's `handoff.md`. `None` for an empty file.
pub fn parse_handoff(md: &str) -> Option<crate::domain::workflow::HandoffSummary> {
    if md.trim().is_empty() {
        return None;
    }
    let lines: Vec<&str> = md.lines().collect();
    let heading = lines
        .iter()
        .find_map(|l| l.strip_prefix("# "))
        .map(|h| {
            h.trim()
                .trim_start_matches("Hand-off")
                .trim_start_matches("Handoff")
                .trim_start()
                .trim_start_matches(['—', '-'])
                .trim()
                .to_string()
        })
        .unwrap_or_default();
    let (next, next_reason) = parse_next_marker(&lines);
    Some(crate::domain::workflow::HandoffSummary {
        heading,
        next,
        next_reason,
    })
}

/// Pure: record that a review round numbered `round` on `target` was launched
/// against the item's current iteration.
pub fn stamp_review_mark(
    meta: &mut crate::domain::workflow::WorkflowMeta,
    target: &str,
    round: u32,
) {
    meta.review_marks.insert(
        target.to_string(),
        crate::domain::workflow::ReviewMark {
            iteration: meta.iteration,
            round,
        },
    );
}

/// Pure: the number the next round against `target` should carry.
///
/// Counted from `agent-review.md` itself rather than from a stored counter:
/// the file is the record of rounds, so the count cannot drift from it, and
/// per-target numbering needs no migration for items whose rounds predate it.
pub fn next_review_round(agent_review_md: &str, target: &str) -> u32 {
    let target = crate::domain::workflow::ReviewTarget::canonical(target);
    all_agent_reviews(agent_review_md)
        .iter()
        .filter(|r| r.target == target)
        .count() as u32
        + 1
}

/// Pure: the identity of a round, for `meta.applied_review_key`. Numbers
/// restart per target, so neither half identifies a round on its own.
pub fn review_round_key(target: &str, round: u32) -> String {
    format!(
        "{}:{}",
        crate::domain::workflow::ReviewTarget::canonical(target),
        round
    )
}

/// Line span (start inclusive, end exclusive) and round number of the last
/// `## Review <n> …` section that **judged** something. `end` is the next H2
/// or EOF.
///
/// Explanation rounds are skipped: an explainer runs alongside the reviewers
/// and lands whenever it finishes, and every reader of "the latest round" —
/// apply, the applied-key stamp, post-to-PR — means the latest findings.
fn last_round_bounds(lines: &[&str]) -> Option<(usize, usize, u32)> {
    round_starts(lines)
        .into_iter()
        .rev()
        .find_map(|(start, round)| {
            let end = next_h2(lines, start).unwrap_or(lines.len());
            let target = parse_round(lines, start, end, round).target;
            (!crate::domain::workflow::ReviewTarget::name_explains(&target))
                .then_some((start, end, round))
        })
}

/// Pure: the full markdown of the last judging `## Review <n>` section,
/// heading included — what "Post round N to the PR" publishes as one PR comment.
pub fn latest_agent_review_section(md: &str) -> Option<(u32, String)> {
    let lines: Vec<&str> = md.lines().collect();
    let (start, end, round) = last_round_bounds(&lines)?;
    Some((round, lines[start..end].join("\n").trim_end().to_string()))
}

/// Pure: the full markdown of round `round` of `target` (heading included),
/// whatever the spelling its heading uses for the target.
pub fn agent_review_section(md: &str, target: &str, round: u32) -> Option<String> {
    let lines: Vec<&str> = md.lines().collect();
    let want = crate::domain::workflow::ReviewTarget::canonical(target);
    round_starts(&lines)
        .into_iter()
        .rev()
        .find_map(|(start, n)| {
            let end = next_h2(&lines, start).unwrap_or(lines.len());
            let summary = parse_round(&lines, start, end, n);
            (n == round
                && crate::domain::workflow::ReviewTarget::canonical(&summary.target) == want)
                .then(|| lines[start..end].join("\n").trim_end().to_string())
        })
}

/// Pure: one line of the `### Open annotations` digest that request-changes
/// appends to `review.md` — the list the next change round works from. A
/// finding's confidence rides along so the executor knows which to verify
/// before acting. Mirrored by `annotationsMarkdown` in `gui/dist/wf-compose.js`.
pub fn annotation_digest_line(a: &Annotation) -> String {
    let mut line = format!("- `{}:{}` — {}", a.file, a.line, a.body.trim());
    if let Some(c) = a.confidence {
        line.push_str(" [confidence: ");
        line.push_str(c.as_str());
        let basis = a.confidence_basis.trim();
        if !basis.is_empty() {
            line.push_str(" — ");
            line.push_str(basis);
        }
        line.push(']');
    } else if a.author == "agent" {
        line.push_str(" [confidence: unknown — the reviewer gave none]");
    }
    line
}

// ── review.md iteration parsing ─────────────────────────────────────────

/// Pure: every `## Iteration <n>` section of `review.md`, in file order.
///
/// A section runs to the next `## Iteration` heading — **not** to any H2,
/// because the human's note is markdown and legitimately contains its own H2s
/// (the change-request composer's template starts with `## What to change`).
/// The `### Open annotations` digest clash appends is split out so the
/// Timeline can render the note and the annotation count separately.
pub fn parse_review_iterations(md: &str) -> Vec<crate::domain::workflow::ReviewIterationNote> {
    let lines: Vec<&str> = md.lines().collect();
    let starts: Vec<(usize, u32)> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let n = l
                .strip_prefix("## Iteration ")?
                .split_whitespace()
                .next()?
                .parse::<u32>()
                .ok()?;
            Some((i, n))
        })
        .collect();
    starts
        .iter()
        .enumerate()
        .map(|(idx, &(start, iteration))| {
            let end = starts.get(idx + 1).map(|&(s, _)| s).unwrap_or(lines.len());
            let rest = lines[start]
                .strip_prefix("## Iteration ")
                .unwrap_or_default();
            let tok = rest.split_whitespace().next().unwrap_or_default();
            let heading = rest[tok.len()..]
                .trim_start()
                .trim_start_matches(['—', '-'])
                .trim()
                .to_string();
            let section = &lines[start + 1..end];
            let ann_pos = section
                .iter()
                .position(|l| l.trim() == "### Open annotations");
            let note = section[..ann_pos.unwrap_or(section.len())]
                .join("\n")
                .trim()
                .to_string();
            // One entry per digest line (`- \`file:line\` — body`); a body's
            // own lines, bullets included, stay with their comment.
            let mut annotations: Vec<String> = Vec::new();
            for l in ann_pos.map_or(&[][..], |i| &section[i + 1..]) {
                match (l.strip_prefix("- `"), annotations.last_mut()) {
                    (Some(rest), _) => annotations.push(format!("`{rest}")),
                    (None, Some(last)) if !l.trim().is_empty() => {
                        last.push('\n');
                        last.push_str(l.trim_end());
                    }
                    _ => {}
                }
            }
            crate::domain::workflow::ReviewIterationNote {
                iteration,
                heading,
                note,
                annotations,
            }
        })
        .collect()
}

// ── Model selection ─────────────────────────────────────────────────────

/// How a workflow session splits its work: `team` makes the session a lead
/// that fans work out to subagents, `solo` does it all itself. See
/// `docs/workflows.md` → Lead and subagents.
#[derive(Debug, Clone, Copy, Default)]
pub struct Delegation<'a> {
    /// Whether the lead may hand work to subagents.
    pub subagents: bool,
    /// Model the subagents run on; empty = they inherit the lead's.
    pub subagent_model: &'a str,
}

impl<'a> Delegation<'a> {
    /// From the `workflows.delegation` / `workflows.subagent_model` settings.
    /// Anything but `solo` delegates (`team` included, the setting's other
    /// spelling): the default must not depend on a typo.
    pub fn from_settings(delegation: &str, subagent_model: &'a str) -> Self {
        Self {
            subagents: !delegation.trim().eq_ignore_ascii_case("solo"),
            subagent_model: subagent_model.trim(),
        }
    }

    /// The same split with its subagents on `model` when one is given — a
    /// sized round's override, so the kickoff names the model they really run on.
    pub fn with_subagent(self, model: Option<&'a str>) -> Self {
        Self {
            subagent_model: model.map_or(self.subagent_model, str::trim),
            ..self
        }
    }

    /// The kickoff field. Always stated, so a skill never has to guess.
    fn clause(&self) -> String {
        match (self.subagents, self.subagent_model) {
            (false, _) => " Delegation: solo.".into(),
            (true, "") => " Delegation: subagents.".into(),
            (true, m) => format!(" Delegation: subagents (on {}).", m),
        }
    }
}

/// Env var Claude Code reads for the model of the subagents a session
/// launches. On its own it is only a *fallback*: a per-call `model`, an agent
/// definition's frontmatter and the built-in Explore agent all win over it.
pub const SUBAGENT_MODEL_ENV: &str = "CLAUDE_CODE_SUBAGENT_MODEL";
/// Makes [`SUBAGENT_MODEL_ENV`] binding: frontmatter and per-call models are
/// ignored (Explore keeps its own model — Claude Code's one exception).
pub const SUBAGENT_MODEL_FORCE_ENV: &str = "CLAUDE_CODE_SUBAGENT_MODEL_FORCE";
/// Path list of extra `config.yml` overlays omp layers over the user's own
/// config for one run — how clash pins an OMP session's task model.
pub const OMP_CONFIG_FILES_ENV: &str = "PI_CONFIG_FILES";

/// Pure: the env a workflow session is spawned with, which is what pins its
/// subagents' model. Claude Code: the model plus the force flag. OMP: the
/// overlay written from [`omp_subagent_overlay`] (`omp_overlay`), appended to
/// any overlays the user already passes (`inherited_omp_overlays`), since the
/// variable is a list and replacing it would drop theirs.
pub fn delegation_env(
    agent: crate::domain::entities::AgentKind,
    delegation: &Delegation,
    omp_overlay: Option<&str>,
    inherited_omp_overlays: &str,
) -> Vec<(String, String)> {
    use crate::domain::entities::AgentKind;
    if !delegation.subagents || delegation.subagent_model.is_empty() {
        return Vec::new();
    }
    match agent {
        AgentKind::Claude => vec![
            (
                SUBAGENT_MODEL_ENV.to_string(),
                delegation.subagent_model.to_string(),
            ),
            (SUBAGENT_MODEL_FORCE_ENV.to_string(), "1".to_string()),
        ],
        AgentKind::Omp => {
            let Some(overlay) = omp_overlay.filter(|o| !o.is_empty()) else {
                return Vec::new();
            };
            let sep = if cfg!(windows) { ";" } else { ":" };
            let inherited = inherited_omp_overlays.trim_matches(|c| c == ':' || c == ';');
            let value = if inherited.is_empty() {
                overlay.to_string()
            } else {
                format!("{inherited}{sep}{overlay}")
            };
            vec![(OMP_CONFIG_FILES_ENV.to_string(), value)]
        }
        AgentKind::Hermes => Vec::new(),
    }
}

/// Pure: the omp config overlay pinning an OMP session's subagents to
/// `model`. omp resolves a subagent's model as: a per-call model, then
/// `task.agentModelOverrides[<agent>]`, then the agent's own `model` (the
/// general-purpose `task` agent's is the `@task` role), then the session's
/// model — so both the role and the override for `task` are set. Overlays
/// deep-merge over the user's `config.yml`, so their other roles survive.
pub fn omp_subagent_overlay(model: &str) -> String {
    // A JSON string is a valid YAML scalar, and model ids carry `:` and `/`.
    let m = serde_json::to_string(model.trim()).unwrap_or_else(|_| "\"\"".into());
    format!(
        "# Written by clash from workflows.omp_subagent_model — regenerated on every\n\
         # workflow launch, so edits here are overwritten.\n\
         modelRoles:\n  task: {m}\n\
         task:\n  agentModelOverrides:\n    task: {m}\n"
    )
}

/// Phases that do not move the item into a working status when launched.
///
/// `pr` runs *on* an item parked at a human decision and its only output is a
/// PR; flipping it to `implementing` would advertise work that isn't happening
/// and, worse, let it re-enter the implement loop. The agent's own last act
/// sets `pr-draft`.
pub fn phase_keeps_status(phase: &str) -> bool {
    phase == "pr"
}

/// Pure: the executor phase a change round runs in, from the status the
/// changes were requested at.
///
/// The plan is the artifact at exactly one stage. Everywhere else the change
/// under review is code — a diff, a draft PR, a PR ready for review — and the
/// round that applies the note is an `implement` round. Sending `revise`
/// there made the *agent* decide from the note's wording, and a note about a
/// design mistake reads as being about the plan: it rewrote `plan.md` and
/// finished at `plan-review`, so an item with a draft PR open came back
/// asking for a plan review, with the code untouched.
pub fn change_round_phase(status: crate::domain::workflow::WorkflowStatus) -> &'static str {
    if status == crate::domain::workflow::WorkflowStatus::PlanReview {
        "revise"
    } else {
        "implement"
    }
}

/// Where an executor round runs. Full rules: `docs/workflows.md` → Workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkDir {
    /// The worktree already recorded on the item.
    Worktree,
    /// A worktree must be created first: this round writes code and the item
    /// has none yet.
    CreateWorktree,
    /// `repo_path`, a git checkout shared with the human.
    Repo,
    /// `repo_path`, which is not a git repository at all.
    Directory,
}

impl WorkDir {
    /// The kickoff's `Workspace:` value; `None` for a worktree, which is what
    /// an absent field means to the skill.
    pub fn kickoff_field(self) -> Option<&'static str> {
        match self {
            WorkDir::Worktree | WorkDir::CreateWorktree => None,
            WorkDir::Repo => Some("repo"),
            WorkDir::Directory => Some("directory"),
        }
    }
}

/// Pure: where an executor round in `phase` runs. A worktree is created only
/// for a round that writes code — planning reads the repository in place — and
/// never for a directory that is not a git repository or an item the human set
/// to work in place.
pub fn resolve_work_dir(
    meta: &crate::domain::workflow::WorkflowMeta,
    phase: &str,
    is_repository: bool,
) -> WorkDir {
    if meta
        .worktree
        .as_deref()
        .is_some_and(|w| !w.trim().is_empty())
    {
        return WorkDir::Worktree;
    }
    if !is_repository {
        return WorkDir::Directory;
    }
    // `revise` is a plan revision everywhere but review-only, where it
    // behaves like `implement` (and the item always has a worktree anyway).
    let writes_code = match phase {
        "plan" => false,
        "revise" => meta.mode.is_review_only(),
        _ => true,
    };
    if meta.work_in_place || !writes_code {
        WorkDir::Repo
    } else {
        WorkDir::CreateWorktree
    }
}

// ── PR body ─────────────────────────────────────────────────────────────

/// Pure: compose a draft PR body from the item's own `plan.md`. A transcription,
/// not a summary — no model runs. See `docs/workflows.md`.
///
/// `None` when there is no plan, so the caller leaves the body empty rather than
/// opening a PR described by a bare heading.
pub fn pr_body_from_plan(plan: &str, iteration: u32, review_rounds: u32) -> Option<String> {
    let plan = plan.trim();
    if plan.is_empty() {
        return None;
    }
    let mut body = String::from("## Plan\n\n");
    body.push_str(plan);
    body.push_str("\n\n---\n");
    let mut trail = Vec::new();
    if iteration > 0 {
        trail.push(format!(
            "{} change round{}",
            iteration,
            if iteration > 1 { "s" } else { "" }
        ));
    }
    if review_rounds > 0 {
        trail.push(format!(
            "{} agent review round{}",
            review_rounds,
            if review_rounds > 1 { "s" } else { "" }
        ));
    }
    if trail.is_empty() {
        body.push_str("Drafted from a clash workflow item.\n");
    } else {
        body.push_str(&format!(
            "Drafted from a clash workflow item after {}.\n",
            trail.join(" and ")
        ));
    }
    Some(body)
}

// ── Session naming ──────────────────────────────────────────────────────

/// The job half of a review-shaped round's session name: what the agent is
/// *doing* (plan review / code review / explain / answer PR comments), with
/// the round number where rounds accumulate.
pub fn review_job(review: &crate::domain::workflow::WorkflowReview) -> String {
    use crate::domain::workflow::{ReviewPublish, ReviewTarget};
    if review.publish == ReviewPublish::RespondPrComments {
        return "answer PR comments".to_string();
    }
    match review.target {
        // Named by what they explain, not by which file they write: the
        // sessions sidebar is read by a human deciding which pane to look at.
        ReviewTarget::ExplainDiff => "explain changes".to_string(),
        ReviewTarget::ExplainPlan => "explain plan".to_string(),
        // Named for the comparison, not the file: "drift" alone in a sessions
        // sidebar says nothing about which two things are being compared.
        ReviewTarget::Drift => format!("plan vs changes r{}", review.round.max(1)),
        ReviewTarget::SelfReview => format!("PR verdict r{}", review.round.max(1)),
        ReviewTarget::Plan => format!("plan review r{}", review.round.max(1)),
        ReviewTarget::Diff | ReviewTarget::Unknown => {
            format!("code review r{}", review.round.max(1))
        }
    }
}

/// Compose an item session's display name: the item title (shortened; falls
/// back to `wf-<slug>` when empty) followed by the job — `Auth refactor ·
/// implement` — so the sessions sidebar says what each agent is doing and for
/// which item. An item with `bareSessionNames: true` (the item Settings tab's
/// toggle) gets the bare job instead.
pub fn workflow_session_name(
    meta: &crate::domain::workflow::WorkflowMeta,
    slug: &str,
    job: &str,
) -> String {
    if meta.bare_session_names {
        return job.to_string();
    }
    let title = meta.title.trim();
    let prefix = if title.is_empty() {
        format!("wf-{}", slug)
    } else if title.chars().count() > 28 {
        let mut s: String = title.chars().take(27).collect();
        s.push('…');
        s
    } else {
        title.to_string()
    };
    format!("{} · {}", prefix, job)
}

// ── Agent liveness ──────────────────────────────────────────────────────

/// How long a recorded agent session counts as alive on the strength of the
/// launch alone. Mirrors `session_list::SPAWN_GRACE_SECS`, and for the same
/// reason: a launch records the session id *before* the process exists, and
/// the session list it would be cross-checked against is rebuilt on its own
/// schedule.
pub const AGENT_LAUNCH_GRACE_MS: i64 = 20_000;

/// Whether an item's recorded agent counts as alive.
///
/// `false` is what surfaces the "⚠ the agent is gone" affordance — and that
/// button *launches another agent*, so answering it too eagerly is not a
/// cosmetic mistake. Cross-checking the session list alone said "gone" for
/// every launch that had not reached the list yet: the meta write that records
/// the session id happens before the spawn, it wakes the watcher, and the
/// rebuilt action bar then offered `⚠ Relaunch agent` over a launch that was
/// perfectly healthy. Clicking it — which is the obvious thing to do — put two
/// agents on one item and left the first one orphaned, its id overwritten in
/// meta by the second.
///
/// So "not listed yet" and "gone" are only the same answer after the ramp-up.
/// A recorded id is required either way: a meta with a working status and no
/// session id at all was never spawned, which is exactly what the affordance
/// is for.
pub fn agent_alive(
    session_recorded: bool,
    listed_running: bool,
    launched_at: i64,
    now_ms: i64,
) -> bool {
    session_recorded
        && (listed_running || now_ms.saturating_sub(launched_at) < AGENT_LAUNCH_GRACE_MS)
}

/// When the recorded agent was launched, for [`agent_alive`]'s grace: the
/// timestamp of its UUIDv7 session id, else `fallback`. Never `meta.updated_at`
/// alone — every meta write bumps it, which re-armed the grace on a dead agent.
pub fn agent_launched_at(session_id: &str, fallback: i64) -> i64 {
    uuid::Uuid::parse_str(session_id)
        .ok()
        .filter(|u| u.get_version_num() == 7)
        .and_then(|u| u.get_timestamp())
        .map(|t| {
            let (secs, nanos) = t.to_unix();
            (secs as i64) * 1000 + (nanos / 1_000_000) as i64
        })
        .unwrap_or(fallback)
}

/// The listed session row a recorded id belongs to now. `aliases` is every id
/// its registry entry answers to (`registry::session_aliases`); `rows` is the
/// session list as `(id, is_running)`. A running row wins over a stopped one.
pub fn listed_row<'a>(
    aliases: &[String],
    rows: &'a [(String, bool)],
) -> Option<&'a (String, bool)> {
    rows.iter()
        .filter(|(id, _)| aliases.contains(id))
        .max_by_key(|(_, running)| *running)
}

/// Pure: an explainer is in flight until its round entry lands, or until its
/// session is gone past the launch grace.
pub fn explainer_running(
    e: &crate::domain::workflow::ExplainerState,
    listed_running: bool,
    now: i64,
) -> bool {
    !e.finished && agent_alive(!e.session_id.is_empty(), listed_running, e.started_at, now)
}

/// Pure: what the session list says about an item's agents — the row each
/// recorded session is listed under now (`session_rows`), whether its
/// explainers still run, and, while a working status claims an agent,
/// whether that agent is alive or can be resumed. `resolve` maps a recorded
/// id to its listed row and whether that row runs ([`listed_row`]).
pub fn apply_session_facts(
    item: &mut crate::domain::workflow::WorkflowItem,
    resolve: impl Fn(&str) -> Option<(String, bool)>,
    now: i64,
) {
    let recorded: std::collections::BTreeSet<String> = item
        .meta
        .session_id
        .iter()
        .chain(item.explainers.iter().map(|e| &e.session_id))
        .chain(
            item.run
                .iter()
                .flat_map(|b| b.passes.iter().map(|p| &p.session_id)),
        )
        .filter(|sid| !sid.is_empty())
        .cloned()
        .collect();
    for sid in recorded {
        if let Some((row, _)) = resolve(&sid).filter(|(row, _)| *row != sid) {
            item.session_rows.insert(sid, row);
        }
    }
    for e in &mut item.explainers {
        let listed_running = resolve(&e.session_id).is_some_and(|(_, running)| running);
        e.running = explainer_running(e, listed_running, now);
    }
    // `Reviewing` counts as working, so a dead reviewer gets the same "the
    // agent is gone" affordance instead of a gated item with no way out.
    if item.meta.status.is_working() {
        let sid = item.meta.session_id.as_deref();
        let row = sid.and_then(&resolve);
        item.agent_alive = agent_alive(
            sid.is_some(),
            row.as_ref().is_some_and(|(_, running)| *running),
            agent_launched_at(sid.unwrap_or_default(), item.meta.updated_at),
            now,
        );
        item.agent_resumable = !item.agent_alive && row.is_some();
    }
}

/// Pure: the listing view of an item's recorded explainers. `running` is
/// left false — [`apply_session_facts`] sets it from the session list.
///
/// `dives` is each target's tree as read off disk: a dive appends no round,
/// so it is finished once its node's index lands (see
/// [`crate::application::explain_tree::dive_finished`]).
pub fn explainer_states(
    file: &crate::domain::workflow::ExplainersFile,
    rounds: &[AgentReviewSummary],
    dives: &[(
        crate::domain::workflow::ReviewTarget,
        Vec<crate::application::explain_tree::RawLevel>,
    )],
) -> Vec<crate::domain::workflow::ExplainerState> {
    file.explainers
        .iter()
        .map(|e| crate::domain::workflow::ExplainerState {
            target: e.target,
            round: e.round,
            session_id: e.session_id.clone(),
            started_at: e.started_at,
            iteration: e.iteration,
            node: e.node.clone(),
            finished: if e.node.is_empty() {
                rounds
                    .iter()
                    .any(|r| r.round == e.round && r.target == e.target.as_str())
            } else {
                dives.iter().any(|(t, raw)| {
                    *t == e.target
                        && crate::application::explain_tree::dive_finished(
                            raw,
                            &e.node,
                            e.started_at,
                        )
                })
            },
            running: false,
        })
        .collect()
}

/// Pure: record a launched explainer, replacing that target and node's
/// previous record — one explainer per level is the most that can be
/// meaningfully in flight, since both would overwrite the same files.
pub fn record_explainer(
    file: &mut crate::domain::workflow::ExplainersFile,
    explainer: crate::domain::workflow::WorkflowExplainer,
) {
    file.explainers
        .retain(|e| !(e.target == explainer.target && e.node == explainer.node));
    file.explainers.push(explainer);
}

// ── PR-skill resolution ─────────────────────────────────────────────────

/// Whether a workflow start asks which agent CLI to run on: the item's
/// setting when set, else the global `workflows.agent`, is `ask`.
pub fn agent_asks(item_setting: &str, global: &str) -> bool {
    let item = item_setting.trim();
    let value = if item.is_empty() { global.trim() } else { item };
    value.eq_ignore_ascii_case("ask")
}

/// The agent a workflow launch runs on: the one picked for this start, else
/// the item's or the global fixed setting, else — under `ask`, for a launch
/// nobody was asked about (relaunch, auto-applied round) — the agent the item
/// last ran on.
pub fn resolve_launch_agent(
    requested: Option<&str>,
    item_setting: &str,
    global: &str,
    last: &str,
) -> crate::domain::entities::AgentKind {
    use crate::domain::entities::AgentKind;
    if let Some(r) = requested.map(str::trim).filter(|r| !r.is_empty()) {
        return AgentKind::parse(r);
    }
    if agent_asks(item_setting, global) {
        return AgentKind::parse(last);
    }
    let item = item_setting.trim();
    AgentKind::parse(if item.is_empty() { global } else { item })
}

/// The `--model` a workflow session is launched with. Claude sessions run on
/// `workflows.lead_model`; OMP ones on `workflows.omp_model`, since clash's
/// Claude model ids mean nothing to a provider omp may be configured with.
/// Empty means the agent's own default either way.
pub fn launch_model<'a>(
    agent: crate::domain::entities::AgentKind,
    lead_model: &'a str,
    omp_model: &'a str,
    hermes_model: &'a str,
) -> Option<&'a str> {
    let m = match agent {
        crate::domain::entities::AgentKind::Claude => lead_model,
        crate::domain::entities::AgentKind::Omp => omp_model,
        crate::domain::entities::AgentKind::Hermes => hermes_model,
    };
    Some(m.trim()).filter(|m| !m.is_empty())
}

/// The PR skill a launch actually carries: the item's override when set
/// (`none` = explicitly disabled for this item), else the global setting.
pub fn effective_pr_skill(item_value: &str, global: Option<&str>) -> Option<String> {
    let item = item_value.trim();
    if item.eq_ignore_ascii_case("none") {
        return None;
    }
    if !item.is_empty() {
        return Some(item.to_string());
    }
    global
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Pure: should a **linked-only** item auto-close? True when the item has no
/// primary PR (nothing else can drive its status) and every linked PR — at
/// least one — is merged. Items *with* a primary keep the invariant that
/// linked PRs never drive status: their auto-close rides the primary's merge
/// alone, so a merged primary with pending siblings still closes.
pub fn linked_only_all_merged(meta: &crate::domain::workflow::WorkflowMeta) -> bool {
    let has_primary = meta.pr.as_ref().is_some_and(|p| !p.url.trim().is_empty());
    !has_primary
        && !meta.linked_prs.is_empty()
        && meta.linked_prs.iter().all(|p| p.state == "MERGED")
}

/// Pure: the status an item's *recorded* PR state says it should be in, when
/// that differs from the one on disk — `None` means leave it.
///
/// Two forge facts drive the pipeline. A **merged** primary (or every linked
/// PR of a linked-only item) closes the item. A primary that is **open and no
/// longer a draft** while the item still says `pr-draft` moves it to
/// `pr-ready`: "Ready for review" clicked on GitHub, or a PR opened non-draft
/// by a PR skill, *is* the validation step, and without following it the item
/// was stranded — its only forward action there flips a draft, and nothing
/// was a draft any more. Only exactly `pr-draft` advances: a `reviewing` round
/// in flight must hand back where it started, and the refresh after that
/// hand-back is what moves it.
///
/// `waves_open` (the item has waves not signed off, or an unusable
/// `waves.json`) holds the close: a wave's PR merging finishes that wave, not
/// the item.
pub fn status_after_pr_refresh(
    meta: &crate::domain::workflow::WorkflowMeta,
    waves_open: bool,
) -> Option<WorkflowStatus> {
    let primary = meta.pr.as_ref().filter(|p| !p.url.trim().is_empty());
    let primary_merged = primary.is_some_and(|p| p.state == "MERGED");
    if !waves_open
        && (primary_merged || linked_only_all_merged(meta))
        && meta.status.can_transition_to(WorkflowStatus::Done)
    {
        return Some(WorkflowStatus::Done);
    }
    if meta.status == WorkflowStatus::PrDraft
        && primary.is_some_and(|p| !p.draft && p.state == "OPEN")
    {
        return Some(WorkflowStatus::PrReady);
    }
    None
}

// ── PR selection (which of an item's PRs an action acts on) ─────────────

/// One of an item's PRs, resolved for an action to act on.
///
/// `index` locates the record for the write-back: `None` is the primary
/// `meta.pr`, `Some(i)` indexes `meta.linked_prs`. `number` is the *recorded*
/// number and is 0 on a URL-only record — healing it means parsing the URL,
/// which is forge-specific and therefore the caller's job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedPr {
    pub index: Option<usize>,
    pub url: String,
    pub number: u64,
    pub primary: bool,
}

/// Resolve an action's PR selection against the PRs an item records.
///
/// Multi-repo work lands as several PRs, so every PR-shaped action carries a
/// scope question — this one, or all of them — and only the human can answer
/// it: flipping three repos' drafts to ready is a release, flipping one is a
/// step. `None` means "the primary", which is what every action did before
/// the scope existed, so an un-migrated caller keeps its old behaviour.
///
/// A URL the item does not track is rejected rather than acted on: it is a
/// typo or a stale frontend, and the alternative is a `gh` call against a PR
/// nobody linked to this item. Duplicates and blanks are dropped, and the
/// caller's order is preserved — the picker lists the primary first.
///
/// The missing-primary error keeps the `no-pr:` machine prefix, which is what
/// the GUI turns into "paste the PR URL" instead of a dead end.
pub fn select_prs(
    meta: &crate::domain::workflow::WorkflowMeta,
    urls: Option<&[String]>,
) -> Result<Vec<SelectedPr>, String> {
    let mk = |index: Option<usize>, pr: &crate::domain::workflow::WorkflowPr| SelectedPr {
        index,
        url: pr.url.clone(),
        number: pr.number,
        primary: index.is_none(),
    };
    let primary = meta.pr.as_ref().filter(|p| !p.url.trim().is_empty());
    let Some(urls) = urls else {
        let p = primary
            .ok_or_else(|| "no-pr: this item has no pull request recorded yet".to_string())?;
        return Ok(vec![mk(None, p)]);
    };
    let mut out: Vec<SelectedPr> = Vec::new();
    for want in urls {
        let want = want.trim();
        if want.is_empty() || out.iter().any(|s| s.url == want) {
            continue;
        }
        let found = primary
            .filter(|p| p.url == want)
            .map(|p| mk(None, p))
            .or_else(|| {
                meta.linked_prs
                    .iter()
                    .position(|p| p.url == want)
                    .map(|i| mk(Some(i), &meta.linked_prs[i]))
            });
        out.push(found.ok_or_else(|| format!("This item does not track the PR {}", want))?);
    }
    if out.is_empty() {
        return Err("No pull request selected".to_string());
    }
    Ok(out)
}

/// Map an item's `interactionDefault` setting to the kickoff tri-state:
/// `interactive`/`autonomous` pre-answer the skill's opening question,
/// anything else leaves it to be asked in-session.
pub fn interaction_param(mode: &str) -> Option<bool> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "interactive" => Some(true),
        "autonomous" => Some(false),
        _ => None,
    }
}

// ── Agent kickoff prompt ────────────────────────────────────────────────

/// Everything that shapes an executor kickoff beyond the item directory.
/// A struct because the launch surfaces keep growing options (the composer's
/// "launch now" carries interaction mode and a skill override) and a
/// five-positional-argument prompt builder is how fields get swapped.
#[derive(Debug, Clone, Copy, Default)]
pub struct ExecutorKickoff<'a> {
    /// `plan` | `revise` | `implement` | `pr`.
    pub phase: &'a str,
    pub mode: WorkflowMode,
    /// PR-creation skill from config; the agent must open PRs through it.
    pub pr_skill: Option<&'a str>,
    /// Executor skill override. `None`/blank means `clash-workflow`; a value
    /// routes the round through a custom skill that honors the same file
    /// contract (`docs/workflows.md`) — the power-user escape hatch.
    pub skill: Option<&'a str>,
    /// Launch-time interactivity choice; `None` means the skill's opening
    /// question asks in-session.
    pub interactive: Option<bool>,
    pub delegation: Delegation<'a>,
    /// `WorkDir::kickoff_field` — `None` means the item's worktree.
    pub workspace: Option<&'a str>,
    /// PR stacking for this item (`pr_stack::stacking_enabled`); `None` is
    /// off, and states nothing.
    pub stacking: Option<StackingClause<'a>>,
}

/// What the executor is told about PR stacking (`Stacking:`), from
/// `pr_stack::item_stack_base`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackingClause<'a> {
    /// On, and nothing below this item yet: it is the bottom layer.
    Bottom,
    /// On: the item's PR targets this branch, its parent layer's head.
    Base(&'a str),
    /// On, but the parent cannot be determined; the reason, verbatim.
    Unclear(&'a str),
}

/// Build the initial prompt for a workflow agent session. The skill owns the
/// actual behavior; the prompt only routes it to the item directory, the
/// requested phase and the item's entry mode.
///
/// The mode is also in `meta.json`, but stating it up front is what makes a
/// `review-only` run reliably skip the plan: the agent knows before it reads
/// anything that there is no plan to write and no `plan-review` to hand back to.
pub fn build_agent_prompt(item_dir: &str, kickoff: &ExecutorKickoff) -> String {
    let skill = kickoff
        .skill
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("clash-workflow");
    let mut prompt = format!(
        "Use the {} skill. Workflow item directory: {}. Phase: {}. Mode: {}.",
        skill, item_dir, kickoff.phase, kickoff.mode
    );
    prompt.push_str(&kickoff.delegation.clause());
    if let Some(w) = kickoff.workspace {
        prompt.push_str(&format!(" Workspace: {}.", w));
    }
    match kickoff.stacking {
        Some(StackingClause::Base(base)) => {
            prompt.push_str(&format!(" Stacking: on (base: {}).", base))
        }
        Some(StackingClause::Bottom) => prompt.push_str(" Stacking: on."),
        Some(StackingClause::Unclear(why)) => {
            prompt.push_str(&format!(" Stacking: on (unclear: {}).", why))
        }
        None => {}
    }
    if let Some(s) = kickoff.pr_skill.map(str::trim).filter(|s| !s.is_empty()) {
        prompt.push_str(&format!(" PR skill: {}.", s));
    }
    match kickoff.interactive {
        Some(true) => prompt.push_str(" Interactive: yes."),
        Some(false) => prompt.push_str(" Interactive: no."),
        None => {}
    }
    prompt
}

/// The kickoff field of a round that takes over from `previous`, an agent
/// that stopped mid-round on its provider's usage limit (`Taking over:`,
/// `docs/workflows.md` → *Usage limits*).
pub fn takeover_clause(previous: crate::domain::entities::AgentKind) -> String {
    format!(
        " Taking over: a {} session started this round and stopped before it finished \
         (its provider's usage limit). What it did is on disk — read handoff.md if it wrote \
         one, annotations.json, and git status and git log where you work — and carry on \
         from there: do not redo or repeat what it already did.",
        crate::application::harness::agent_label(previous)
    )
}

/// Pure: the PRs a round is about — `pr_urls`, falling back to the legacy
/// single `pr_url` for a round recorded before the field was a list.
///
/// One accessor because two spellings with two readers is how a round ends up
/// scoped differently in the kickoff and in the UI that launched it.
pub fn review_pr_urls(review: &crate::domain::workflow::WorkflowReview) -> Vec<String> {
    if !review.pr_urls.is_empty() {
        return review
            .pr_urls
            .iter()
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .collect();
    }
    let legacy = review.pr_url.trim();
    if legacy.is_empty() {
        Vec::new()
    } else {
        vec![legacy.to_string()]
    }
}

/// Pure: the review skill for a round's target. Plan reviews and code reviews
/// are deliberately **separate skills** — a reviewer that may rewrite what it
/// reviews has reviewed nothing, and a skill that does both jobs describes
/// neither well. Each skill is self-contained: it owns its file contract
/// (`agent-review.md` + `annotations.json`) and the status hand-back.
///
/// Engines are always clash-owned embedded skills, so a review round needs no
/// third-party plugin installed to work.
pub fn review_engine_for(target: crate::domain::workflow::ReviewTarget) -> &'static str {
    use crate::domain::workflow::ReviewTarget;
    match target {
        ReviewTarget::Plan => "clash-plan-review",
        // The explainer: writes structure.md (what a change did) or
        // blueprint.md (what it is going to do) instead of findings.
        ReviewTarget::ExplainDiff | ReviewTarget::ExplainPlan => "clash-explain",
        // The drift reviewer: compares the plan against what was built and
        // grades each divergence. Its own skill rather than a mode of the code
        // reviewer, for the same reason plan and code review are separate —
        // "is this code good" and "is this the code we agreed to" are
        // different questions, and one skill answering both answers neither
        // sharply.
        ReviewTarget::Drift => "clash-drift-review",
        // The code reviewer, for every outcome: findings kept local, posted
        // as comments, threads answered, or a verdict (`SelfReview`). One
        // skill, because the review itself is the same job however it ends.
        // Unknown degrades to it: every mode has a diff to read, while a plan
        // may not exist at all.
        ReviewTarget::Diff | ReviewTarget::SelfReview | ReviewTarget::Unknown => "clash-pr-review",
    }
}

/// Build the kickoff prompt for an agent **review** round — a different skill
/// per target (see [`review_engine_for`]), never the executor: reviewing and
/// implementing are different jobs and mixing them into one skill makes both
/// vaguer.
///
/// Every parameter is also in `meta.json.review`, but stating them up front is
/// what lets the reviewer refuse impossible work immediately: a `plan` target
/// with no plan, or a publish mode needing a PR that does not exist.
/// `Return to:` is the repeatability contract — the round ends by putting the
/// item back exactly where the human launched it from, so the next round can
/// start from the same place.
///
/// `Interactive:` carries the human's launch-time choice; when they made none
/// the field is omitted and the skill's own opening question asks in-session.
pub fn build_review_prompt(
    item_dir: &str,
    review: &crate::domain::workflow::WorkflowReview,
    mode: WorkflowMode,
    delegation: &Delegation,
) -> String {
    let engine = review_engine_for(review.target);
    // The PRs the round is about, when the launcher picked any (each may live
    // in another repository, so the reviewer must know before reading
    // anything). Absent means the item's own change.
    let picked = review_pr_urls(review);
    let pr = if picked.is_empty() {
        String::new()
    } else {
        format!(" PR: {}.", picked.join(", "))
    };
    // The PR stack base → tip, so each layer is reviewed against its parent
    // and nothing that lands in a sibling layer is reported missing.
    let stack = if review.stack.len() > 1 {
        format!(" Stack: {}.", review.stack.join(" > "))
    } else {
        String::new()
    };
    // What the human asked this pass to settle. A blueprint they sent back for
    // a deeper look is the case this exists for: without it the next round
    // redraws the same document and answers the same questions.
    let focus = if review.focus.trim().is_empty() {
        String::new()
    } else {
        format!(" Focus: {}.", review.focus.trim())
    };
    let interactive = match review.interactive {
        Some(true) => " Interactive: yes.",
        Some(false) => " Interactive: no.",
        None => "",
    };
    // The skill must know whether its own `**Apply:** yes` will actually fire:
    // in an interactive round it is about to tell the human what happens next,
    // and "I'll apply it" is a lie when clash is only going to recommend it.
    let auto_apply = if review.auto_apply {
        " Auto-apply: yes."
    } else {
        " Auto-apply: no."
    };
    // An explainer runs alongside the item's other agents and never writes the
    // status, so it is given none to restore.
    let return_to = if review.target.explains() {
        String::new()
    } else {
        format!(" Return to: {}.", review.return_status)
    };
    // How much of the tree to write up front — the explainer's cost knob.
    let detail = if review.target.explains() {
        format!(" Detail: {}.", review.detail)
    } else {
        String::new()
    };
    // How big the change is, so the reviewer scales its passes to it.
    let size = match review.size.filter(|_| review.target.is_sized()) {
        Some(size) => format!(
            " Size: {} ({} lines, {} files).",
            size, review.size_lines, review.size_files
        ),
        None => String::new(),
    };
    format!(
        "Use the {} skill. Workflow item directory: {}. \
         Target: {}. Depth: {}.{} Publish: {}. Round: {}.{}{} Mode: {}.{}{}{}{}{}{}",
        engine,
        item_dir,
        review.target,
        review.depth,
        size,
        review.publish,
        review.round.max(1),
        return_to,
        detail,
        mode,
        delegation.clause(),
        pr,
        stack,
        focus,
        interactive,
        auto_apply
    )
}

/// Pure: the kickoff of a **dive** — one more level of an explanation tree,
/// written by the explainer for one part (`Node:`). `target` is the tree's
/// (`explain-diff`, `explain-plan` or `drift`): a drift dive still runs the
/// explainer, because it explains a divergence and never re-grades it.
///
/// The same text serves a fresh session and a follow-up queued into the
/// explainer session that drew the overview, which already holds the code
/// in its context — that reuse is the point of the warm path.
pub fn build_dive_prompt(
    item_dir: &str,
    target: crate::domain::workflow::ReviewTarget,
    node: &str,
    focus: &str,
    mode: WorkflowMode,
    delegation: &Delegation,
) -> String {
    let focus = if focus.trim().is_empty() {
        String::new()
    } else {
        format!(" Focus: {}.", focus.trim())
    };
    format!(
        "Use the clash-explain skill. Workflow item directory: {}. \
         Target: {}. Node: {}. Depth: deep. Publish: local. Mode: {}.{} Interactive: no.{}",
        item_dir,
        target,
        node,
        mode,
        delegation.clause(),
        focus
    )
}

/// Pure: the Plan tab's version list from the item's recorded plan revisions,
/// oldest first, with the newest flagged `current`.
///
/// The newest revision *is* the live `plan.md` — every caller records the
/// current file before listing, so there is no separate head to synthesize.
/// Flagging it instead of appending one is what keeps "current" from
/// appearing twice with identical content.
///
/// `lines` per revision is supplied by the caller (it has the text; this
/// function must not read files).
pub fn plan_version_list(
    revisions: &[(crate::domain::workflow::PlanRevision, usize)],
) -> Vec<crate::domain::workflow::PlanVersion> {
    let mut out: Vec<crate::domain::workflow::PlanVersion> = revisions
        .iter()
        .map(|(r, lines)| crate::domain::workflow::PlanVersion {
            n: r.n,
            current: false,
            lines: *lines,
            saved_at: r.saved_at,
            iteration: r.iteration,
            reason: r.reason.clone(),
        })
        .collect();
    out.sort_by_key(|v| v.n);
    if let Some(last) = out.last_mut() {
        last.current = true;
    }
    out
}

/// The item's branch: the recorded one, else its slug — a workspace item's
/// agents create it in every repository the work changes.
pub fn item_branch(meta: &crate::domain::workflow::WorkflowMeta, slug: &str) -> String {
    match meta.branch.trim() {
        "" => slug.to_string(),
        b => b.to_string(),
    }
}

/// A recorded PR's number, read from the URL first: the agent contract lets
/// an agent record only `pr.url`, and a new URL may sit beside an old number.
pub fn recorded_pr_number(pr: &crate::domain::workflow::WorkflowPr) -> u64 {
    match crate::application::forge_url::parse_pr_url(&pr.url) {
        Some((_, n)) if n > 0 => n,
        _ => pr.number,
    }
}

/// The `owner/repo` a recorded PR's URL names, passed as `--repo` on every
/// forge call about it: a bare number resolves against the directory's git
/// remote, and an item whose directory is not a git repository has none, so
/// the call fails. `None` for a URL clash cannot parse (GHE), which keeps the
/// directory-resolved behaviour there.
pub fn recorded_pr_repo(pr: &crate::domain::workflow::WorkflowPr) -> Option<String> {
    crate::application::forge_url::parse_pr_url(&pr.url).map(|(repo, _)| repo)
}

/// The names of the item's PRs (primary and linked), by URL; a URL that is
/// not a pull-request link has none.
pub fn pr_names(
    meta: &crate::domain::workflow::WorkflowMeta,
) -> std::collections::BTreeMap<String, crate::domain::workflow::PrName> {
    use crate::application::forge_url::{parse_link, pr_label, LinkKind};
    meta.pr
        .iter()
        .chain(&meta.linked_prs)
        .filter_map(|pr| {
            let l = parse_link(&pr.url).filter(|l| l.kind == LinkKind::Pull)?;
            Some((
                pr.url.clone(),
                crate::domain::workflow::PrName {
                    repo: l.slug(),
                    label: pr_label(&pr.url),
                },
            ))
        })
        .collect()
}

/// Fold a forge view into the meta's PR block. Returns true when anything
/// (besides the check timestamp) actually changed — the caller only writes
/// meta on change, so the 60s poll never churns the FS watcher.
pub fn merge_pr_view(
    meta: &mut crate::domain::workflow::WorkflowMeta,
    view: &crate::domain::forge::ChangeView,
    now: i64,
) -> bool {
    let pr = meta.pr.get_or_insert_with(Default::default);
    let moved = pr.url != view.url;
    if moved {
        pr.url = view.url.clone();
    }
    fold_pr_view(pr, view, now) || moved
}

/// Fold a forge view into one PR record, primary or linked. True when
/// anything besides the check timestamp changed. Health is reduced to states
/// (never timestamps or durations), so a PR whose CI stands still compares
/// equal poll after poll.
pub fn fold_pr_view(
    pr: &mut crate::domain::workflow::WorkflowPr,
    view: &crate::domain::forge::ChangeView,
    now: i64,
) -> bool {
    let state_str = view.state.as_str();
    let changed = pr.number != view.number
        || pr.draft != view.draft
        || pr.state != state_str
        || pr.head_ref != view.head_ref
        || pr.base_ref != view.base_ref
        || pr.health != view.health;
    if changed {
        pr.number = view.number;
        pr.draft = view.draft;
        pr.state = state_str.to_string();
        pr.head_ref = view.head_ref.clone();
        pr.base_ref = view.base_ref.clone();
        pr.health = view.health.clone();
        pr.last_checked_at = now;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_taken_over_names_the_agent_that_stopped() {
        let c = takeover_clause(crate::domain::entities::AgentKind::Claude);
        assert!(c.starts_with(" Taking over: a Claude Code session"));
        assert!(c.contains("usage limit") && c.contains("do not redo"));
    }
    use crate::application::diff::parse_file_diffs;
    use crate::domain::workflow::AnnotationStatus;

    /// An agent listed under another id is recorded under that row and alive;
    /// one gone past the grace is dead, resumable only while still listed.
    #[test]
    fn session_facts_follow_the_listed_row() {
        use crate::domain::workflow::{ExplainerState, WorkflowItem, WorkflowStatus};
        let item_with = |sid: &str| {
            let mut item = WorkflowItem::default();
            item.meta.status = WorkflowStatus::Implementing;
            item.meta.session_id = Some(sid.to_string());
            item.explainers = vec![ExplainerState {
                session_id: "ex".into(),
                started_at: 0,
                ..Default::default()
            }];
            item
        };
        let late = AGENT_LAUNCH_GRACE_MS * 10;
        let mut item = item_with("old");
        apply_session_facts(
            &mut item,
            |sid| match sid {
                "old" => Some(("new".to_string(), true)),
                "ex" => Some(("ex".to_string(), true)),
                _ => None,
            },
            late,
        );
        assert_eq!(
            item.session_rows.get("old").map(String::as_str),
            Some("new")
        );
        assert!(!item.session_rows.contains_key("ex"));
        assert!(item.agent_alive && !item.agent_resumable);
        assert!(item.explainers[0].running);

        let mut stopped = item_with("old");
        apply_session_facts(
            &mut stopped,
            |sid| (sid == "old").then(|| ("old".to_string(), false)),
            late,
        );
        assert!(!stopped.agent_alive && stopped.agent_resumable);
        assert!(!stopped.explainers[0].running);

        let mut gone = item_with("old");
        apply_session_facts(&mut gone, |_| None, late);
        assert!(!gone.agent_alive && !gone.agent_resumable);
    }

    /// A CI flip is a change worth a meta write; the same health again is not,
    /// so polling a PR whose checks stand still never wakes the watcher.
    #[test]
    fn pr_health_changes_are_folded_and_a_repeat_is_not_a_change() {
        use crate::domain::forge::{ChangeHealth, ChangeState, ChangeView};
        let mut pr = crate::domain::workflow::WorkflowPr::default();
        let mut view = ChangeView {
            url: "https://github.com/o/r/pull/1".into(),
            number: 1,
            state: ChangeState::Open,
            health: ChangeHealth {
                checks: "pending".into(),
                mergeable: "yes".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(super::fold_pr_view(&mut pr, &view, 1));
        assert!(!super::fold_pr_view(&mut pr, &view, 1));
        view.health.checks = "fail".into();
        view.health.failing = vec!["test".into()];
        assert!(super::fold_pr_view(&mut pr, &view, 1));
        assert_eq!(pr.health.failing, vec!["test".to_string()]);
        assert!(!super::fold_pr_view(&mut pr, &view, 1));
    }

    /// A change round is a plan revision at exactly one stage. Everywhere
    /// else the artifact is code, and `revise` there let the *agent* decide
    /// from the note's wording — a note about a design mistake reads as being
    /// about the plan, so a change requested on a draft PR rewrote `plan.md`
    /// and handed the item back at `plan-review` with nothing fixed.
    #[test]
    fn a_change_round_revises_the_plan_only_where_the_plan_is_the_artifact() {
        use crate::domain::workflow::WorkflowStatus as S;
        assert_eq!(change_round_phase(S::PlanReview), "revise");
        for st in [S::DiffReview, S::PrDraft, S::PrReady] {
            assert_eq!(change_round_phase(st), "implement", "{}", st);
        }
        // Every phase it can name must be one the executor skill implements.
        for st in [S::PlanReview, S::DiffReview, S::PrDraft, S::PrReady] {
            let phase = change_round_phase(st);
            assert!(["plan", "revise", "implement", "pr"].contains(&phase));
            // A change round always works, so it never keeps the status.
            assert!(!phase_keeps_status(phase));
        }
    }

    #[test]
    fn a_just_launched_agent_is_not_reported_gone() {
        let now = 1_700_000_000_000i64;
        // Recorded and listed: alive, obviously.
        assert!(agent_alive(true, true, now - 3_600_000, now));
        // Recorded a second ago and not listed yet — the session list has not
        // caught up. Reporting this as gone is what offered "⚠ Relaunch
        // agent" over a healthy launch and produced a second agent.
        assert!(agent_alive(true, false, now - 1_000, now));
        // Recorded long ago and still not listed: genuinely gone.
        assert!(!agent_alive(true, false, now - AGENT_LAUNCH_GRACE_MS, now));
        // No session id at all: never spawned, whatever the clock says. This
        // is precisely the case the affordance exists for.
        assert!(!agent_alive(false, false, now, now));
        // A clock that moved backwards (a meta stamp from the future) must not
        // read as an expired grace.
        assert!(agent_alive(true, false, now + 60_000, now));
    }

    #[test]
    fn a_recorded_session_is_found_under_the_id_it_is_listed_as_now() {
        // After a resume fork the row is listed under the new conversation id,
        // not the clash id the item recorded at launch.
        let aliases = vec!["clash-id".to_string(), "conv-2".to_string()];
        let rows = vec![("other".to_string(), true), ("conv-2".to_string(), true)];
        assert_eq!(
            listed_row(&aliases, &rows).map(|r| r.0.as_str()),
            Some("conv-2")
        );
        // A running row wins over a stale stopped one of the same entry.
        let rows = vec![
            ("clash-id".to_string(), false),
            ("conv-2".to_string(), true),
        ];
        assert_eq!(
            listed_row(&aliases, &rows),
            Some(&("conv-2".to_string(), true))
        );
        assert_eq!(listed_row(&aliases, &[("other".to_string(), true)]), None);
    }

    #[test]
    fn the_launch_grace_runs_from_the_session_id_not_the_last_meta_write() {
        // A v7 id carries its launch time; an unrelated meta write a second ago
        // (PR refresh, settings save) must not make an hour-old dead agent
        // read alive.
        let id = uuid::Uuid::now_v7().to_string();
        let launched = agent_launched_at(&id, 0);
        let now = launched + 3_600_000;
        assert!(launched > 0);
        assert!(!agent_alive(
            true,
            false,
            agent_launched_at(&id, now - 1_000),
            now
        ));
        // An id with no timestamp falls back to what the caller has.
        let v4 = "9b2c7d1e-4f3a-4b6c-8d9e-0a1b2c3d4e5f";
        assert_eq!(agent_launched_at(v4, 42), 42);
        assert_eq!(agent_launched_at("not-a-uuid", 42), 42);
    }

    #[test]
    fn an_explainer_is_finished_by_its_own_round_entry() {
        use crate::domain::workflow::{ExplainersFile, ReviewTarget, WorkflowExplainer};
        let rec = |target, round| WorkflowExplainer {
            target,
            round,
            session_id: format!("s-{round}"),
            ..Default::default()
        };
        let mut file = ExplainersFile::default();
        record_explainer(&mut file, rec(ReviewTarget::ExplainPlan, 1));
        record_explainer(&mut file, rec(ReviewTarget::ExplainDiff, 1));
        // A relaunch replaces its target's record, never the other one's.
        record_explainer(&mut file, rec(ReviewTarget::ExplainPlan, 2));
        assert_eq!(file.explainers.len(), 2);
        // `(target, round)` is the identity: plan round 1 being in the report
        // does not finish plan round 2, and a diff review 1 does not finish
        // the diff explanation 1.
        let md = "\
## Review 1 — explain-plan · standard · d

**Verdict:** x

## Review 1 — diff · standard · d

**Verdict:** y

## Review 1 — structure · standard · d

**Verdict:** legacy spelling of explain-diff
";
        let states = explainer_states(&file, &all_agent_reviews(md), &[]);
        let plan = states
            .iter()
            .find(|s| s.target == ReviewTarget::ExplainPlan)
            .unwrap();
        let diff = states
            .iter()
            .find(|s| s.target == ReviewTarget::ExplainDiff)
            .unwrap();
        assert!(!plan.finished && plan.round == 2);
        assert!(diff.finished);
        assert!(states.iter().all(|s| !s.running));
    }

    #[test]
    fn a_dive_is_its_own_record_finished_by_its_level() {
        use crate::application::explain_tree::RawLevel;
        use crate::domain::workflow::{ExplainersFile, ReviewTarget, WorkflowExplainer};
        let rec = |node: &str, at| WorkflowExplainer {
            target: ReviewTarget::ExplainDiff,
            round: 1,
            session_id: "s".to_string(),
            started_at: at,
            node: node.to_string(),
            ..Default::default()
        };
        let mut file = ExplainersFile::default();
        record_explainer(&mut file, rec("", 1));
        record_explainer(&mut file, rec("3", 50));
        record_explainer(&mut file, rec("4", 50));
        // A re-dive replaces only that node's record.
        record_explainer(&mut file, rec("3", 60));
        assert_eq!(file.explainers.len(), 3);
        let dives = vec![(
            ReviewTarget::ExplainDiff,
            vec![RawLevel {
                node: "3".to_string(),
                written_at: 70,
                ..Default::default()
            }],
        )];
        let states = explainer_states(&file, &[], &dives);
        let by = |n: &str| states.iter().find(|s| s.node == n).unwrap();
        assert!(by("3").finished);
        assert!(!by("4").finished);
        // The top-level round still needs its round entry.
        assert!(!by("").finished);
    }

    #[test]
    fn an_explain_round_states_its_detail_and_a_dive_its_node() {
        use crate::domain::workflow::{ExplainDetail, ReviewTarget, WorkflowReview};
        let review = WorkflowReview {
            target: ReviewTarget::ExplainDiff,
            detail: ExplainDetail::Overview,
            ..Default::default()
        };
        let p = build_review_prompt(
            "/x/i",
            &review,
            WorkflowMode::ReviewOnly,
            &Delegation::default(),
        );
        assert!(p.contains("Detail: overview."), "{p}");
        // Judging rounds have no tree to size.
        let p = build_review_prompt(
            "/x/i",
            &WorkflowReview {
                target: ReviewTarget::Diff,
                ..review
            },
            WorkflowMode::Full,
            &Delegation::default(),
        );
        assert!(!p.contains("Detail:"), "{p}");
        // The default is the critical parts only.
        assert_eq!(WorkflowReview::default().detail, ExplainDetail::Critical);

        let p = build_dive_prompt(
            "/x/i",
            ReviewTarget::Drift,
            "3.2",
            " the retry ",
            WorkflowMode::Full,
            &Delegation::default(),
        );
        assert!(p.starts_with("Use the clash-explain skill."), "{p}");
        assert!(p.contains("Target: drift. Node: 3.2."), "{p}");
        assert!(p.contains("Focus: the retry."), "{p}");
        assert!(!p.contains("Round:") && !p.contains("Return to:"), "{p}");
    }

    #[test]
    fn delegation_is_a_team_unless_explicitly_solo() {
        assert!(Delegation::from_settings("subagents", "").subagents);
        assert!(Delegation::from_settings("team", "").subagents);
        assert!(Delegation::from_settings("", "").subagents);
        assert!(Delegation::from_settings("tema", "").subagents);
        assert!(!Delegation::from_settings(" Solo ", "x").subagents);
    }

    #[test]
    fn delegation_clause_names_the_subagent_model() {
        let d = Delegation::from_settings("team", " claude-sonnet-5-5 ");
        assert_eq!(d.clause(), " Delegation: subagents (on claude-sonnet-5-5).");
        assert_eq!(
            Delegation::from_settings("team", "").clause(),
            " Delegation: subagents."
        );
        assert_eq!(
            Delegation::from_settings("solo", "m").clause(),
            " Delegation: solo."
        );
    }

    /// The env var alone is a fallback that frontmatter and per-call models
    /// beat, so a Claude pin always carries the force flag with it.
    #[test]
    fn a_claude_subagent_pin_is_forced_not_a_fallback() {
        use crate::domain::entities::AgentKind;
        let team = Delegation::from_settings("team", "claude-sonnet-5-5");
        assert_eq!(
            delegation_env(AgentKind::Claude, &team, Some("/x.yml"), ""),
            vec![
                (
                    SUBAGENT_MODEL_ENV.to_string(),
                    "claude-sonnet-5-5".to_string()
                ),
                (SUBAGENT_MODEL_FORCE_ENV.to_string(), "1".to_string()),
            ]
        );
        // Solo launches no subagents; an empty model means "inherit the lead".
        for d in [
            Delegation::from_settings("solo", "m"),
            Delegation::from_settings("team", ""),
        ] {
            assert!(delegation_env(AgentKind::Claude, &d, None, "").is_empty());
            assert!(delegation_env(AgentKind::Omp, &d, Some("/x.yml"), "").is_empty());
        }
    }

    /// OMP is pinned through a config overlay, appended to the user's own
    /// overlays rather than replacing them.
    #[test]
    fn an_omp_subagent_pin_rides_a_config_overlay() {
        use crate::domain::entities::AgentKind;
        let team = Delegation::from_settings("team", "openrouter/z-ai/glm-5:high");
        assert_eq!(
            delegation_env(AgentKind::Omp, &team, Some("/c/omp.yml"), ""),
            vec![(OMP_CONFIG_FILES_ENV.to_string(), "/c/omp.yml".to_string())]
        );
        assert_eq!(
            delegation_env(AgentKind::Omp, &team, Some("/c/omp.yml"), "/mine.yml:")[0].1,
            "/mine.yml:/c/omp.yml"
        );
        // No overlay could be written: no pin, never a broken path.
        assert!(delegation_env(AgentKind::Omp, &team, None, "").is_empty());
        let y = omp_subagent_overlay(" openrouter/z-ai/glm-5:high ");
        assert!(
            y.contains("modelRoles:\n  task: \"openrouter/z-ai/glm-5:high\"\n"),
            "{y}"
        );
        assert!(
            y.contains("task:\n  agentModelOverrides:\n    task: \"openrouter/z-ai/glm-5:high\"\n"),
            "{y}"
        );
    }

    #[test]
    fn both_kickoffs_state_the_delegation_right_after_the_mode() {
        let d = Delegation::from_settings("team", "claude-sonnet-5-5");
        let exec = build_agent_prompt(
            "/x/i",
            &ExecutorKickoff {
                phase: "implement",
                mode: WorkflowMode::Full,
                delegation: d,
                ..ExecutorKickoff::default()
            },
        );
        assert!(exec.contains("Mode: full. Delegation: subagents (on claude-sonnet-5-5)."));
        let review = build_review_prompt(
            "/x/i",
            &crate::domain::workflow::WorkflowReview::default(),
            WorkflowMode::Full,
            &d,
        );
        assert!(review.contains("Mode: full. Delegation: subagents (on claude-sonnet-5-5)."));
    }

    #[test]
    fn the_item_agent_setting_overrides_the_global_ask() {
        assert!(agent_asks("", "ask"));
        assert!(agent_asks("ask", "claude"));
        assert!(!agent_asks("omp", "ask"));
        assert!(!agent_asks("", "claude"));
    }

    #[test]
    fn a_launch_runs_on_the_pick_then_the_fixed_setting_then_the_last_agent() {
        use crate::domain::entities::AgentKind;
        // A pick made for this start wins over everything.
        assert_eq!(
            resolve_launch_agent(Some("omp"), "claude", "claude", ""),
            AgentKind::Omp
        );
        // A fixed setting ignores the last agent.
        assert_eq!(
            resolve_launch_agent(None, "", "omp", "claude"),
            AgentKind::Omp
        );
        assert_eq!(
            resolve_launch_agent(Some(" "), "claude", "omp", "omp"),
            AgentKind::Claude
        );
        // Under `ask`, a launch nobody was asked about stays on the last agent.
        assert_eq!(resolve_launch_agent(None, "", "ask", "omp"), AgentKind::Omp);
        assert_eq!(
            resolve_launch_agent(None, "ask", "omp", ""),
            AgentKind::Claude
        );
    }

    #[test]
    fn launch_model_picks_per_agent_and_empty_means_default() {
        use crate::domain::entities::AgentKind;
        assert_eq!(
            launch_model(AgentKind::Claude, "claude-opus-5-5", "x", "y"),
            Some("claude-opus-5-5")
        );
        assert_eq!(launch_model(AgentKind::Claude, " ", "x", "y"), None);
        assert_eq!(
            launch_model(AgentKind::Omp, "claude-opus-5-5", "", "y"),
            None
        );
        assert_eq!(
            launch_model(AgentKind::Omp, "a", "sonnet", "y"),
            Some("sonnet")
        );
        assert_eq!(
            launch_model(AgentKind::Hermes, "a", "b", "anthropic/claude-opus-4.6"),
            Some("anthropic/claude-opus-4.6")
        );
        assert_eq!(launch_model(AgentKind::Hermes, "a", "b", ""), None);
    }

    #[test]
    fn review_engine_routes_by_target() {
        use crate::domain::workflow::ReviewTarget;
        // Plan review and code review are separate skills — that split is a
        // correctness property, not packaging.
        assert_eq!(review_engine_for(ReviewTarget::Plan), "clash-plan-review");
        assert_eq!(review_engine_for(ReviewTarget::Diff), "clash-pr-review");
        // The explainer writes structure.md instead of findings.
        assert_eq!(
            review_engine_for(ReviewTarget::ExplainDiff),
            "clash-explain"
        );
        // Unknown degrades to the code reviewer: every mode has a diff.
        assert_eq!(review_engine_for(ReviewTarget::Unknown), "clash-pr-review");
        // The drift reviewer is its own skill: "is this code good" and "is
        // this the code we agreed to" are different questions.
        assert_eq!(review_engine_for(ReviewTarget::Drift), "clash-drift-review");
        // A verdict is an outcome of the code review, not another reviewer.
        assert_eq!(
            review_engine_for(ReviewTarget::SelfReview),
            "clash-pr-review"
        );
    }

    /// The self-review kickoff names the PR reviewer and carries the forced
    /// publish, so the skill knows the verdict goes to the PR before it reads
    /// anything — and the return status, since it is still a workflow round.
    #[test]
    fn a_self_review_kickoff_names_the_pr_reviewer() {
        use crate::domain::workflow::{ReviewDepth, ReviewPublish, ReviewTarget, WorkflowReview};
        let review = WorkflowReview {
            target: ReviewTarget::SelfReview,
            depth: ReviewDepth::Deep,
            publish: ReviewPublish::PrComments,
            round: 1,
            return_status: WorkflowStatus::PrReady,
            ..Default::default()
        };
        let p = build_review_prompt(
            "/items/x",
            &review,
            WorkflowMode::ReviewOnly,
            &Delegation::default(),
        );
        assert!(p.contains("Use the clash-pr-review skill"), "{p}");
        assert!(p.contains("Target: self-review."), "{p}");
        assert!(p.contains("Publish: pr-comments."), "{p}");
        assert!(p.contains("Return to: pr-ready."), "{p}");
        assert_eq!(review_job(&review), "PR verdict r1");
    }

    /// Every target's session name says what the agent is doing. `drift`
    /// alone would not: the sessions sidebar is read by a human choosing a
    /// pane, and the name has to say which two things are compared.
    #[test]
    fn every_target_has_a_job_name_and_drift_says_what_it_compares() {
        use crate::domain::workflow::{ReviewDepth, ReviewPublish, ReviewTarget, WorkflowReview};
        for &target in ReviewTarget::ALL {
            let review = WorkflowReview {
                target,
                depth: ReviewDepth::Standard,
                publish: ReviewPublish::Local,
                round: 2,
                ..Default::default()
            };
            let job = review_job(&review);
            assert!(!job.is_empty(), "{target} has no job name");
            assert_eq!(job, job.trim(), "{target}'s job name is padded");
        }
        let drift = WorkflowReview {
            target: ReviewTarget::Drift,
            round: 2,
            ..Default::default()
        };
        assert_eq!(review_job(&drift), "plan vs changes r2");
    }

    #[test]
    fn review_prompt_names_the_skill_for_the_target() {
        use crate::domain::workflow::{ReviewDepth, ReviewTarget, WorkflowReview};
        let diff = WorkflowReview {
            target: ReviewTarget::Diff,
            depth: ReviewDepth::Deep,
            ..Default::default()
        };
        let p = build_review_prompt(
            "/items/x",
            &diff,
            WorkflowMode::Full,
            &Delegation::default(),
        );
        assert!(p.contains("Use the clash-pr-review skill"));

        let plan = WorkflowReview {
            target: ReviewTarget::Plan,
            ..Default::default()
        };
        let p = build_review_prompt(
            "/items/x",
            &plan,
            WorkflowMode::Full,
            &Delegation::default(),
        );
        assert!(p.contains("Use the clash-plan-review skill"));
        // The retired harness must never come back into a kickoff.
        assert!(!p.contains("clash-review skill"));
    }

    /// The drift kickoff must carry the whole shape of the round, because the
    /// skill refuses impossible work from the prompt alone — before it reads a
    /// file. `Auto-apply:` is the one worth pinning: the round asks the human
    /// what happens when it finishes, and promising an apply that clash will
    /// only *recommend* is a lie told in the session.
    #[test]
    fn a_drift_kickoff_states_the_comparison_and_what_its_answer_does() {
        use crate::domain::workflow::{ReviewDepth, ReviewPublish, ReviewTarget, WorkflowReview};
        let review = WorkflowReview {
            target: ReviewTarget::Drift,
            depth: ReviewDepth::Deep,
            publish: ReviewPublish::PrComments,
            round: 2,
            return_status: WorkflowStatus::DiffReview,
            auto_apply: true,
            focus: "the migration step".to_string(),
            ..Default::default()
        };
        let p = build_review_prompt(
            "/items/x",
            &review,
            WorkflowMode::Full,
            &Delegation::default(),
        );
        assert!(p.contains("Use the clash-drift-review skill"), "{p}");
        assert!(p.contains("Target: drift."), "{p}");
        assert!(p.contains("Depth: deep."), "{p}");
        assert!(p.contains("Publish: pr-comments."), "{p}");
        assert!(p.contains("Round: 2."), "{p}");
        // The repeatability contract: the round puts the item back where the
        // human launched it, so round N+1 starts from the same place.
        assert!(p.contains("Return to: diff-review."), "{p}");
        assert!(p.contains("Auto-apply: yes."), "{p}");
        assert!(p.contains("Focus: the migration step."), "{p}");
        // No explainer is ever named for this target — that skill judges
        // nothing, so it would grade no divergence at all.
        assert!(!p.contains("clash-explain"), "{p}");
    }

    #[test]
    fn review_prompt_states_the_size_after_the_depth_for_diff_judging_rounds() {
        use crate::domain::workflow::{ReviewSize, ReviewTarget, WorkflowReview};
        let sized = |target| WorkflowReview {
            target,
            size: Some(ReviewSize::Large),
            size_lines: 1234,
            size_files: 30,
            ..Default::default()
        };
        for target in [ReviewTarget::Diff, ReviewTarget::SelfReview] {
            let p = build_review_prompt(
                "/x",
                &sized(target),
                WorkflowMode::Full,
                &Delegation::default(),
            );
            assert!(
                p.contains("Depth: standard. Size: large (1234 lines, 30 files). Publish: local."),
                "{p}"
            );
        }
        // Only diff-judging rounds are sized, and an unmeasured one says nothing.
        let drift = build_review_prompt(
            "/x",
            &sized(ReviewTarget::Drift),
            WorkflowMode::Full,
            &Delegation::default(),
        );
        assert!(!drift.contains("Size:"), "{drift}");
        let unmeasured = build_review_prompt(
            "/x",
            &WorkflowReview::default(),
            WorkflowMode::Full,
            &Delegation::default(),
        );
        assert!(!unmeasured.contains("Size:"), "{unmeasured}");
    }

    #[test]
    fn review_prompt_states_the_stack_base_to_tip_or_omits_it() {
        use crate::domain::workflow::WorkflowReview;
        let none = WorkflowReview::default();
        let p = build_review_prompt("/x", &none, WorkflowMode::Full, &Delegation::default());
        assert!(!p.contains("Stack:"), "{p}");
        let stacked = WorkflowReview {
            pr_urls: vec!["u2".into()],
            stack: vec!["u1".into(), "u2".into(), "u3".into()],
            ..Default::default()
        };
        let p = build_review_prompt("/x", &stacked, WorkflowMode::Full, &Delegation::default());
        assert!(p.contains(" PR: u2. Stack: u1 > u2 > u3."), "{p}");
    }

    #[test]
    fn review_prompt_carries_the_interactivity_choice_or_omits_it() {
        use crate::domain::workflow::WorkflowReview;
        // No launch-time choice → no field: the skill asks in-session.
        let ask = WorkflowReview::default();
        let p = build_review_prompt("/x", &ask, WorkflowMode::Full, &Delegation::default());
        assert!(!p.contains("Interactive:"));

        let yes = WorkflowReview {
            interactive: Some(true),
            ..Default::default()
        };
        assert!(
            build_review_prompt("/x", &yes, WorkflowMode::Full, &Delegation::default())
                .contains("Interactive: yes.")
        );

        let no = WorkflowReview {
            interactive: Some(false),
            ..Default::default()
        };
        assert!(
            build_review_prompt("/x", &no, WorkflowMode::Full, &Delegation::default())
                .contains("Interactive: no.")
        );
    }

    #[test]
    fn review_prompt_always_states_whether_applying_is_pre_authorized() {
        use crate::domain::workflow::WorkflowReview;
        // Never omitted, unlike `Interactive:`: an interactive round is about
        // to tell the human what happens after they answer, and "I'll apply
        // it" is a lie when clash is only going to recommend it. Silence would
        // leave the skill guessing.
        let off = WorkflowReview::default();
        assert!(
            build_review_prompt("/x", &off, WorkflowMode::Full, &Delegation::default())
                .ends_with("Auto-apply: no.")
        );
        let on = WorkflowReview {
            auto_apply: true,
            ..Default::default()
        };
        assert!(
            build_review_prompt("/x", &on, WorkflowMode::Full, &Delegation::default())
                .ends_with("Auto-apply: yes.")
        );
    }

    #[test]
    fn pr_body_transcribes_the_plan_and_the_round_trail() {
        let b = pr_body_from_plan("Add a widget.\n\n- step one", 2, 1).unwrap();
        assert!(b.starts_with("## Plan\n\nAdd a widget."));
        assert!(b.contains("- step one"));
        assert!(b.contains("2 change rounds and 1 agent review round"));
    }

    #[test]
    fn pr_body_is_none_without_a_plan() {
        // Better an empty body than a PR described only by a bare heading.
        assert!(pr_body_from_plan("", 0, 0).is_none());
        assert!(pr_body_from_plan("   \n\t\n ", 3, 2).is_none());
    }

    #[test]
    fn pr_body_omits_a_trail_it_has_no_counts_for() {
        let b = pr_body_from_plan("Do the thing.", 0, 0).unwrap();
        assert!(b.contains("Drafted from a clash workflow item.\n"));
        assert!(!b.contains("after"));
    }

    fn ann(file: &str, side: DiffSide, line: u32, content: &str) -> Annotation {
        Annotation {
            id: format!("a-{}-{}", file, line),
            file: file.to_string(),
            side,
            line,
            line_content: content.to_string(),
            line_content_hash: line_hash(content),
            body: "comment".into(),
            status: AnnotationStatus::Open,
            ..Annotation::default()
        }
    }

    // ── slugify ─────────────────────────────────────────────────────

    #[test]
    fn slugify_basic() {
        assert_eq!(slugify("Auth Refactor"), "auth-refactor");
        assert_eq!(slugify("  Fix: PTY / locale bug!  "), "fix-pty-locale-bug");
        assert_eq!(slugify("émoji 🚀 title"), "moji-title");
        assert_eq!(slugify("---"), "item");
        assert_eq!(slugify(""), "item");
        assert_eq!(slugify("../evil"), "evil");
        assert!(!slugify("a:b/c\\d").contains([':', '/', '\\']));
    }

    #[test]
    fn a_renamed_title_is_one_trimmed_line_and_never_empty() {
        assert_eq!(
            normalize_item_title("  Auth\n  refactor\t v2 ").unwrap(),
            "Auth refactor v2"
        );
        assert!(normalize_item_title(" \n\t").is_err());
    }

    #[test]
    fn a_diff_base_is_a_bare_origin_branch_name() {
        assert_eq!(normalize_diff_base("  develop ").unwrap(), "develop");
        assert_eq!(
            normalize_diff_base("origin/release/1.2").unwrap(),
            "release/1.2"
        );
        assert_eq!(normalize_diff_base("").unwrap(), "");
        for bad in ["-rf", "a b", "main..x", "HEAD~1", "x:y", "a^"] {
            assert!(normalize_diff_base(bad).is_err(), "{bad} accepted");
        }
    }

    #[test]
    fn a_round_heading_is_read_whatever_separates_number_and_target() {
        for h in [
            "## Review 2 – diff · deep",
            "## Review  2 — diff",
            "## Review 2: diff",
        ] {
            let md = format!("{h}\n\n**Verdict:** fine\n");
            let r = latest_agent_review(&md).unwrap();
            assert_eq!((r.round, r.target.as_str()), (2, "diff"), "{h}");
        }
        // No panic on a multi-byte space before the number.
        let _ = all_agent_reviews("## Review \u{a0}2 — diff\n");
    }

    #[test]
    fn a_heading_quoted_in_a_fence_does_not_end_or_start_a_round() {
        let md = "## Review 1 — plan\n\n**Verdict:** revise\n\n```markdown\n## Rollout\n## Review 9 — plan\n```\n\n### Published\n\nnothing\n";
        let rounds = all_agent_reviews(md);
        assert_eq!(rounds.len(), 1);
        assert_eq!(next_review_round(md, "plan"), 2);
        let (_, section) = latest_agent_review_section(md).unwrap();
        assert!(section.contains("### Published"), "{section}");
    }

    // ── line_hash ───────────────────────────────────────────────────

    #[test]
    fn line_hash_trims_and_is_stable() {
        // Indentation and CRLF do not change the hash.
        assert_eq!(line_hash("let x = 1;"), line_hash("    let x = 1;"));
        assert_eq!(line_hash("let x = 1;"), line_hash("let x = 1;\r"));
        assert_ne!(line_hash("let x = 1;"), line_hash("let x = 2;"));
        // Known FNV-1a vector: empty input → offset basis.
        assert_eq!(line_hash(""), "cbf29ce484222325");
    }

    const SIMPLE_DIFF: &str = "\
diff --git a/src/lib.rs b/src/lib.rs
index 111..222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,4 +10,5 @@ fn ctx()
 keep one
-old line
+new line
+added line
 keep two
";

    // ── anchor_annotations ──────────────────────────────────────────

    #[test]
    fn anchor_exact_match() {
        let files = parse_file_diffs(SIMPLE_DIFF);
        let a = ann("src/lib.rs", DiffSide::New, 11, "new line");
        let out = anchor_annotations(&files, &[a]);
        assert!(!out[0].orphaned);
        assert_eq!(out[0].current_line, Some(11));
        assert_eq!(out[0].current_file, "src/lib.rs");
    }

    #[test]
    fn anchor_old_side() {
        let files = parse_file_diffs(SIMPLE_DIFF);
        let a = ann("src/lib.rs", DiffSide::Old, 11, "old line");
        let out = anchor_annotations(&files, &[a]);
        assert!(!out[0].orphaned);
        assert_eq!(out[0].current_line, Some(11));
    }

    #[test]
    fn anchor_reanchors_when_line_shifts() {
        // Same content, but the annotation was recorded at line 5 in an older
        // iteration; the line now lives at new 11.
        let files = parse_file_diffs(SIMPLE_DIFF);
        let a = ann("src/lib.rs", DiffSide::New, 5, "new line");
        let out = anchor_annotations(&files, &[a]);
        assert!(!out[0].orphaned);
        assert_eq!(out[0].current_line, Some(11));
    }

    #[test]
    fn anchor_orphans_when_content_gone() {
        let files = parse_file_diffs(SIMPLE_DIFF);
        let a = ann("src/lib.rs", DiffSide::New, 11, "content that vanished");
        let out = anchor_annotations(&files, &[a]);
        assert!(out[0].orphaned);
        assert_eq!(out[0].current_line, None);
        // File context is preserved for the orphan tray.
        assert_eq!(out[0].current_file, "src/lib.rs");
    }

    #[test]
    fn anchor_orphans_when_file_gone() {
        let files = parse_file_diffs(SIMPLE_DIFF);
        let a = ann("src/other.rs", DiffSide::New, 1, "whatever");
        let out = anchor_annotations(&files, &[a]);
        assert!(out[0].orphaned);
        assert_eq!(out[0].current_file, "src/other.rs");
    }

    #[test]
    fn anchor_follows_renames() {
        let text = "\
diff --git a/old_name.rs b/new_name.rs
rename from old_name.rs
rename to new_name.rs
--- a/old_name.rs
+++ b/new_name.rs
@@ -3 +3 @@
+let x = qux();
";
        let files = parse_file_diffs(text);
        let a = ann("old_name.rs", DiffSide::New, 3, "let x = qux();");
        let out = anchor_annotations(&files, &[a]);
        assert!(!out[0].orphaned);
        assert_eq!(out[0].current_file, "new_name.rs");
        assert_eq!(out[0].current_line, Some(3));
    }

    #[test]
    fn anchor_duplicate_lines_nearest_wins() {
        let text = "\
diff --git a/dup.rs b/dup.rs
--- a/dup.rs
+++ b/dup.rs
@@ -1,7 +1,7 @@
+let x = 1;
 a
 b
+let x = 1;
 c
 d
+let x = 1;
";
        let files = parse_file_diffs(text);
        // Duplicates live at new 1, 4, 7. Recorded at 5 → nearest is 4.
        let a = ann("dup.rs", DiffSide::New, 5, "let x = 1;");
        let out = anchor_annotations(&files, &[a]);
        assert_eq!(out[0].current_line, Some(4));
    }

    #[test]
    fn anchor_crlf_content_still_matches() {
        // The stored content came from a CRLF checkout; the diff has LF.
        let files = parse_file_diffs(SIMPLE_DIFF);
        let a = ann("src/lib.rs", DiffSide::New, 11, "new line\r");
        let out = anchor_annotations(&files, &[a]);
        assert!(!out[0].orphaned);
    }

    #[test]
    fn anchor_context_line_dropped_from_shrunken_hunk() {
        // The annotated context line fell out of the hunk in this iteration.
        let a = ann("src/lib.rs", DiffSide::New, 42, "some far away context");
        let out = anchor_annotations(&parse_file_diffs(SIMPLE_DIFF), &[a]);
        assert!(out[0].orphaned);
    }

    #[test]
    fn anchor_without_hash_uses_exact_line_only() {
        let files = parse_file_diffs(SIMPLE_DIFF);
        let mut a = ann("src/lib.rs", DiffSide::New, 11, "");
        a.line_content_hash = String::new();
        let out = anchor_annotations(&files, &[a]);
        // Line 11 exists on the new side → anchors by position alone.
        assert!(!out[0].orphaned);
        assert_eq!(out[0].current_line, Some(11));
    }

    // ── latest_agent_review ─────────────────────────────────────────

    const REVIEW_MD: &str = "\
# Agent review\n\n\
## Review 1 — plan · deep · 2026-08-03 11:52\n\n\
**Verdict:** ship it\n\n\
### 🔴 Fix\n\nnone\n\n\
## Review 4 — diff · deep · 2026-08-04 17:27\n\n\
**Verdict:** 2 blockers, both procedural fallout from round 3's decisions\n\
not landing in the branch: the commit message still ships a MAJOR.\n\n\
### 🔴 Fix\n\n1. `a.yml:99` — wrong\n\n\
### Published\n\n\
- Publish mode was `respond-pr-comments`, but PR #571 has **zero review\n\
  comments** — nothing to answer, so nothing was posted.\n\
- Findings live in `annotations.json` (r4-1 … r4-12).\n";

    #[test]
    fn latest_agent_review_parses_last_round() {
        let s = latest_agent_review(REVIEW_MD).expect("summary");
        assert_eq!(s.round, 4);
        assert_eq!(s.heading, "diff · deep · 2026-08-04 17:27");
        // Wrapped verdict collapses to one line and stops at the blank line.
        assert!(s.verdict.starts_with("2 blockers, both procedural"));
        assert!(s.verdict.ends_with("ships a MAJOR."));
        assert!(!s.verdict.contains('\n'));
        // Wrapped bullets are joined; both entries survive.
        assert_eq!(s.published.len(), 2);
        assert!(s.published[0].contains("nothing was posted"));
        assert!(s.published[1].starts_with("Findings live"));
    }

    #[test]
    fn latest_agent_review_without_published_or_verdict() {
        let s = latest_agent_review("## Review 2 — plan · standard · x\n\nprose only\n")
            .expect("summary");
        assert_eq!(s.round, 2);
        assert_eq!(s.verdict, "");
        assert!(s.published.is_empty());
    }

    #[test]
    fn latest_agent_review_ignores_non_round_h2s() {
        // Interleaved sections like "## Addendum 2 …" or decision logs must not
        // shadow the last real round (both occur in real files).
        let md = format!(
            "{}\n## Addendum 2 — refined against sprint\n\nmore\n",
            REVIEW_MD
        );
        let s = latest_agent_review(&md).expect("summary");
        assert_eq!(s.round, 4);
    }

    #[test]
    fn latest_agent_review_none_when_no_rounds() {
        assert!(latest_agent_review("").is_none());
        assert!(latest_agent_review("# notes\n\njust prose\n").is_none());
    }

    #[test]
    fn a_discussion_gives_context_and_acts_only_when_asked() {
        let mut meta = crate::domain::workflow::WorkflowMeta {
            title: "Saturn audit".into(),
            status: WorkflowStatus::PrReady,
            iteration: 15,
            branch: "saturn-audit".into(),
            pr: Some(crate::domain::workflow::WorkflowPr {
                url: "https://github.com/o/s/pull/1".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        meta.waves.done = vec!["w1".into()];
        let files = vec![
            "meta.json".to_string(),
            "plan.md".to_string(),
            "agent-review.md".to_string(),
            "history/".to_string(),
            "notes.txt".to_string(),
        ];
        let p = discussion_prompt(&meta, "s", "/w/p/s", &files, None, "");
        assert!(p.contains("not a workflow round"), "{p}");
        assert!(p.contains("Workflow item directory: /w/p/s (status `pr-ready` (iteration 15), branch `saturn-audit`, PRs https://github.com/o/s/pull/1, waves signed off: w1)"), "{p}");
        assert!(
            p.contains("Change the item only when the human asks"),
            "{p}"
        );
        assert!(p.contains("you may edit plan.md, waves.json and annotations.json"));
        assert!(p.contains("another agent owns the item"));
        assert!(
            p.contains("to one of: `pr-draft`, `diff-review`, `plan-review`, `draft`, `done`, `abandoned`."),
            "{p}"
        );
        assert!(p.contains("Never edit what clash keeps: history/"));
        assert!(p.contains("unless the human asks for it in this conversation"));
        assert!(p.contains("recording it in clash (Request changes…)"));
        assert!(p.contains("then ask what they want to discuss"));
        // A map of what exists, read on demand — never everything up front.
        assert!(p.contains("- plan.md — the current plan"), "{p}");
        assert!(p.contains("- history/ — "), "{p}");
        assert!(!p.contains("- waves.json — "), "only files that exist: {p}");
        assert!(!p.contains("notes.txt"), "only known files: {p}");
        assert!(p.contains("Do not read these up front"));
        assert!(p.contains("from the facts above alone, reading nothing"));
        let t = discussion_prompt(&meta, "s", "/w/p/s", &files, Some("why is w2 blocked?"), "");
        assert!(
            t.ends_with("The human wants to talk about: why is w2 blocked?\n\nAnswer that first."),
            "{t}"
        );
        // A workspace item names its repositories instead of "the current
        // directory".
        let w = discussion_prompt(
            &meta,
            "s",
            "/w/p/s",
            &files,
            None,
            " Repos: from the ticket",
        );
        assert!(
            w.contains("Repos: from the ticket")
                && !w.contains("The code is in the current directory")
        );
        // While an agent works, the session may move nothing.
        meta.status = WorkflowStatus::Implementing;
        assert!(discussion_prompt(&meta, "s", "/d", &[], None, "")
            .contains("to one of: none from here."));
        // An untitled item is named by its slug.
        meta.title.clear();
        assert!(discussion_prompt(&meta, "s", "/d", &[], None, "").contains("item \"s\""));
    }

    #[test]
    fn review_streaks_count_the_latest_unbroken_run_of_rounds_asking_to_apply() {
        let r = |target: &str, apply: Option<bool>| AgentReviewSummary {
            target: target.into(),
            apply,
            ..Default::default()
        };
        let rounds = vec![
            r("diff", Some(true)),
            r("diff", Some(false)), // ends the earlier run
            r("plan", Some(true)),
            r("diff", Some(true)),
            r("structure", Some(true)), // an explanation: never counted
            r("diff", Some(true)),
            r("drift", None), // declared nothing: no streak
        ];
        let s = review_streaks(&rounds);
        assert_eq!(s.get("diff"), Some(&2));
        assert_eq!(s.get("plan"), Some(&1));
        assert_eq!(s.get("drift"), None);
        assert_eq!(s.get("explain-diff"), None);
        assert!(review_streaks(&[]).is_empty());
    }

    #[test]
    fn all_agent_reviews_returns_every_round_in_order() {
        let rounds = all_agent_reviews(REVIEW_MD);
        assert_eq!(rounds.len(), 2);
        assert_eq!(rounds[0].round, 1);
        assert_eq!(rounds[0].verdict, "ship it");
        assert_eq!(rounds[1].round, 4);
        assert_eq!(rounds[1].published.len(), 2);
        // Interleaved non-round H2s neither become rounds nor leak into one.
        let md = format!("{}\n## Addendum 2 — notes\n\nmore\n", REVIEW_MD);
        let rounds = all_agent_reviews(&md);
        assert_eq!(rounds.len(), 2);
        assert!(!rounds[1].published.iter().any(|p| p.contains("more")));
        assert!(all_agent_reviews("just prose\n").is_empty());
    }

    // ── parse_review_iterations ─────────────────────────────────────

    #[test]
    fn a_digest_line_carries_the_findings_confidence() {
        use crate::domain::workflow::FindingConfidence;
        let mut a = Annotation {
            file: "src/auth.rs".into(),
            line: 42,
            body: " FIX — timing leak \n".into(),
            ..Annotation::default()
        };
        // A human comment: unchanged shape.
        assert_eq!(
            annotation_digest_line(&a),
            "- `src/auth.rs:42` — FIX — timing leak"
        );
        a.confidence = Some(FindingConfidence::Low);
        assert_eq!(
            annotation_digest_line(&a),
            "- `src/auth.rs:42` — FIX — timing leak [confidence: low]"
        );
        a.confidence_basis = " inferred from naming, not traced ".into();
        let line = annotation_digest_line(&a);
        assert_eq!(
            line,
            "- `src/auth.rs:42` — FIX — timing leak [confidence: low — inferred from naming, not traced]"
        );
        // Still one digest entry when parsed back.
        let md = format!("## Iteration 2 — x\n\n### Open annotations\n\n{line}\n");
        let it = parse_review_iterations(&md);
        assert_eq!(it[0].annotations.len(), 1);
        assert!(it[0].annotations[0].ends_with("not traced]"));
        let mut unrated = Annotation {
            file: "src/auth.rs".into(),
            line: 42,
            body: "FIX — timing leak".into(),
            author: "agent".into(),
            ..Default::default()
        };
        assert_eq!(
            annotation_digest_line(&unrated),
            "- `src/auth.rs:42` — FIX — timing leak [confidence: unknown — the reviewer gave none]"
        );
        unrated.author = "user".into();
        assert_eq!(
            annotation_digest_line(&unrated),
            "- `src/auth.rs:42` — FIX — timing leak"
        );
    }

    #[test]
    fn review_iterations_parse_notes_and_annotation_digests() {
        let md = "\
## Iteration 1 — 2026-08-01 10:00\n\n\
Tighten the API.\n\n\
### Open annotations\n\n\
- `src/a.rs:12` — rename this\n\
- `src/b.rs:3` — split it\n\n\
## Iteration 2 — 2026-08-02 11:30\n\n\
## What to change\n\nUse the helper instead.\n\n## Out of scope\n\nPerf.\n";
        let its = parse_review_iterations(md);
        assert_eq!(its.len(), 2);
        assert_eq!(its[0].iteration, 1);
        assert_eq!(its[0].heading, "2026-08-01 10:00");
        assert_eq!(its[0].note, "Tighten the API.");
        assert_eq!(its[0].annotations.len(), 2);
        assert!(its[0].annotations[0].contains("src/a.rs:12"));
        // The composer template's own H2s stay inside the note — a section
        // ends only at the next `## Iteration` heading.
        assert_eq!(its[1].iteration, 2);
        assert!(its[1].note.contains("## What to change"));
        assert!(its[1].note.contains("## Out of scope"));
        assert!(its[1].annotations.is_empty());
    }

    #[test]
    fn review_iterations_empty_and_noteless_sections() {
        assert!(parse_review_iterations("").is_empty());
        // A round sent with annotations only (no note) parses to an empty note.
        let md = "## Iteration 3 — x\n\n### Open annotations\n\n- `f:1` — fix\n";
        let its = parse_review_iterations(md);
        assert_eq!(its.len(), 1);
        assert_eq!(its[0].note, "");
        assert_eq!(its[0].annotations, vec!["`f:1` — fix".to_string()]);
        // A comment whose body has bullets of its own is still one comment.
        let md = "## Iteration 4 — x\n\n### Open annotations\n\n- `f:1` — Fix:\n- a\n- b\n- `g:2` — ok\n";
        let its = parse_review_iterations(md);
        assert_eq!(its[0].annotations.len(), 2);
        assert_eq!(its[0].annotations[0], "`f:1` — Fix:\n- a\n- b");
    }

    #[test]
    fn latest_agent_review_section_returns_whole_round() {
        let (round, section) = latest_agent_review_section(REVIEW_MD).expect("section");
        assert_eq!(round, 4);
        assert!(section.starts_with("## Review 4 — diff · deep"));
        assert!(section.contains("### Published"));
        // Round 1's content stays out.
        assert!(!section.contains("ship it"));
    }

    // ── Next-step markers ───────────────────────────────────────────

    #[test]
    fn next_marker_reads_known_actions_with_their_reason() {
        let md = "## Review 1 — diff · standard\n\n**Verdict:** ok\n\n**Apply:** no — nits\n**Next:** deep-review — touches the auth middleware\n";
        let r = latest_agent_review(md).unwrap();
        assert_eq!(r.next, "deep-review");
        assert_eq!(r.next_reason, "touches the auth middleware");
        assert_eq!(
            parse_next_marker(&["**Next:** `approve`: nothing material"]),
            ("approve".into(), "nothing material".into())
        );
    }

    #[test]
    fn an_unknown_next_action_is_ignored_not_guessed() {
        assert_eq!(
            parse_next_marker(&["**Next:** merge-it — looks fine"]),
            (String::new(), String::new())
        );
        assert_eq!(
            parse_next_marker(&["no marker here"]),
            (String::new(), String::new())
        );
    }

    #[test]
    fn handoff_parses_heading_and_next() {
        let h = parse_handoff(
            "# Hand-off — implement · iteration 2\n## Done\n- x\n**Next:** drift — the migration step moved\n",
        )
        .unwrap();
        assert_eq!(h.heading, "implement · iteration 2");
        assert_eq!(h.next, "drift");
        assert_eq!(h.next_reason, "the migration step moved");
        assert!(parse_handoff("  \n").is_none());
    }

    #[test]
    fn a_review_mark_records_the_current_iteration() {
        let mut meta = crate::domain::workflow::WorkflowMeta {
            iteration: 3,
            ..Default::default()
        };
        stamp_review_mark(&mut meta, "diff", 2);
        assert_eq!(meta.review_marks["diff"].iteration, 3);
        assert_eq!(meta.review_marks["diff"].round, 2);
    }

    // ── AttentionLedger ─────────────────────────────────────────────

    fn item(project: &str, slug: &str, status: WorkflowStatus) -> WorkflowItem {
        WorkflowItem {
            project: project.into(),
            slug: slug.into(),
            meta: crate::domain::workflow::WorkflowMeta {
                title: format!("{} title", slug),
                status,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn ledger_external_transition_notifies() {
        let mut ledger = AttentionLedger::default();
        // First sight seeds silently — even in an attention state.
        let first = ledger.observe(&[item("p", "a", WorkflowStatus::PlanReview)]);
        assert!(first.is_empty());

        // Agent moves it planning → plan-review externally.
        ledger.observe(&[item("p", "a", WorkflowStatus::Planning)]);
        let events = ledger.observe(&[item("p", "a", WorkflowStatus::PlanReview)]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].status, WorkflowStatus::PlanReview);
        assert_eq!(events[0].slug, "a");
        assert_eq!(events[0].from, WorkflowStatus::Planning);
    }

    #[test]
    fn ledger_review_handback_carries_from_reviewing() {
        let mut ledger = AttentionLedger::default();
        ledger.observe(&[item("p", "a", WorkflowStatus::Reviewing)]);
        let events = ledger.observe(&[item("p", "a", WorkflowStatus::PrDraft)]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].from, WorkflowStatus::Reviewing);
    }

    #[test]
    fn ledger_local_write_is_suppressed() {
        let mut ledger = AttentionLedger::default();
        ledger.observe(&[item("p", "a", WorkflowStatus::Implementing)]);
        // Clash itself moves the item into diff-review (e.g. a test flow),
        // pre-seeding the ledger — the reload must stay silent.
        ledger.record_local_write("p", "a", WorkflowStatus::DiffReview);
        let events = ledger.observe(&[item("p", "a", WorkflowStatus::DiffReview)]);
        assert!(events.is_empty());
    }

    #[test]
    fn ledger_silent_when_an_item_is_born_needing_attention() {
        // from-plan and review-only items are *created* in an attention state.
        // Creation seeds the ledger, so the very first reload must not notify
        // the user about a decision they just asked for.
        for born in [
            WorkflowMode::FromPlan.initial_status(),
            WorkflowMode::ReviewOnly.initial_status(),
        ] {
            assert!(born.needs_attention(), "{} should need a decision", born);
            let mut ledger = AttentionLedger::default();
            ledger.record_local_write("p", "a", born);
            assert!(
                ledger.observe(&[item("p", "a", born)]).is_empty(),
                "{}",
                born
            );
        }
    }

    #[test]
    fn ledger_does_not_renotify_same_status() {
        let mut ledger = AttentionLedger::default();
        ledger.observe(&[item("p", "a", WorkflowStatus::Planning)]);
        assert_eq!(
            ledger
                .observe(&[item("p", "a", WorkflowStatus::PlanReview)])
                .len(),
            1
        );
        // Subsequent reloads with the unchanged status stay quiet.
        assert!(ledger
            .observe(&[item("p", "a", WorkflowStatus::PlanReview)])
            .is_empty());
        assert!(ledger
            .observe(&[item("p", "a", WorkflowStatus::PlanReview)])
            .is_empty());
    }

    #[test]
    fn ledger_non_attention_transition_is_silent() {
        let mut ledger = AttentionLedger::default();
        ledger.observe(&[item("p", "a", WorkflowStatus::Draft)]);
        assert!(ledger
            .observe(&[item("p", "a", WorkflowStatus::Planning)])
            .is_empty());
    }

    // ── linked_only_all_merged ──────────────────────────────────────

    #[test]
    fn linked_only_items_close_when_every_linked_pr_merged() {
        use crate::domain::workflow::WorkflowMeta;
        let meta = |json: &str| -> WorkflowMeta { serde_json::from_str(json).unwrap() };
        // No PRs at all: nothing to close on.
        assert!(!linked_only_all_merged(&meta(r#"{"title":"x"}"#)));
        // Linked-only, all merged → closes.
        assert!(linked_only_all_merged(&meta(
            r#"{"title":"x","linkedPrs":[{"url":"https://github.com/o/a/pull/1","state":"MERGED"},
                {"url":"https://github.com/o/b/pull/2","state":"MERGED"}]}"#
        )));
        // One still open → stays.
        assert!(!linked_only_all_merged(&meta(
            r#"{"title":"x","linkedPrs":[{"url":"https://github.com/o/a/pull/1","state":"MERGED"},
                {"url":"https://github.com/o/b/pull/2","state":"OPEN"}]}"#
        )));
        // A primary exists → linked PRs never drive status, merged or not.
        assert!(!linked_only_all_merged(&meta(
            r#"{"title":"x","pr":{"url":"https://github.com/o/c/pull/3"},
                "linkedPrs":[{"url":"https://github.com/o/a/pull/1","state":"MERGED"}]}"#
        )));
    }

    // ── status_after_pr_refresh ─────────────────────────────────────

    #[test]
    fn an_item_at_pr_draft_follows_its_primary_pr_to_ready() {
        use crate::domain::workflow::WorkflowMeta;
        let meta = |json: &str| -> WorkflowMeta { serde_json::from_str(json).unwrap() };
        // The stranding case: the PR was flipped on GitHub (or opened
        // non-draft), the item still says draft, and no draft is left to flip.
        assert_eq!(
            status_after_pr_refresh(
                &meta(
                    r#"{"status":"pr-draft","pr":{"url":"https://github.com/o/a/pull/1","draft":false,"state":"OPEN"},
                    "linkedPrs":[{"url":"https://github.com/o/b/pull/2","draft":false,"state":"OPEN"}]}"#
                ),
                false
            ),
            Some(WorkflowStatus::PrReady)
        );
        // Still a draft → nothing to follow.
        assert_eq!(
            status_after_pr_refresh(
                &meta(
                    r#"{"status":"pr-draft","pr":{"url":"https://github.com/o/a/pull/1","draft":true,"state":"OPEN"}}"#
                ),
                false
            ),
            None
        );
        // Non-draft but closed without merging is not "ready for review".
        assert_eq!(
            status_after_pr_refresh(
                &meta(
                    r#"{"status":"pr-draft","pr":{"url":"https://github.com/o/a/pull/1","draft":false,"state":"CLOSED"}}"#
                ),
                false
            ),
            None
        );
        // Never checked (no state yet) → wait for a real observation.
        assert_eq!(
            status_after_pr_refresh(
                &meta(r#"{"status":"pr-draft","pr":{"url":"https://github.com/o/a/pull/1"}}"#),
                false
            ),
            None
        );
        // Linked PRs never drive status: a linked-only item with a ready
        // linked PR stays where it is.
        assert_eq!(
            status_after_pr_refresh(
                &meta(
                    r#"{"status":"pr-draft","linkedPrs":[{"url":"https://github.com/o/b/pull/2","draft":false,"state":"OPEN"}]}"#
                ),
                false
            ),
            None
        );
    }

    #[test]
    fn only_exactly_pr_draft_advances_to_ready() {
        use crate::domain::workflow::WorkflowMeta;
        let meta = |json: &str| -> WorkflowMeta { serde_json::from_str(json).unwrap() };
        // A review round in flight hands back to `pr-draft`; the refresh after
        // that hand-back is what moves the item — never mid-round, which would
        // unlock approval under a running reviewer.
        for st in [
            "reviewing",
            "diff-review",
            "changes-requested",
            "implementing",
            "pr-ready",
        ] {
            assert_eq!(
                status_after_pr_refresh(
                    &meta(&format!(
                        r#"{{"status":"{st}","pr":{{"url":"https://github.com/o/a/pull/1","draft":false,"state":"OPEN"}}}}"#
                    )),
                    false
                ),
                None,
                "status {st} must not advance to pr-ready on refresh"
            );
        }
    }

    #[test]
    fn a_merged_primary_closes_the_item_from_either_pr_stage() {
        use crate::domain::workflow::WorkflowMeta;
        let meta = |json: &str| -> WorkflowMeta { serde_json::from_str(json).unwrap() };
        for st in ["pr-draft", "pr-ready", "diff-review"] {
            assert_eq!(
                status_after_pr_refresh(
                    &meta(&format!(
                        r#"{{"status":"{st}","pr":{{"url":"https://github.com/o/a/pull/1","draft":false,"state":"MERGED"}}}}"#
                    )),
                    false
                ),
                Some(WorkflowStatus::Done),
                "a merged primary closes an item at {st}"
            );
        }
        // Merged wins over "ready": one move, to done.
        assert_eq!(
            status_after_pr_refresh(
                &meta(
                    r#"{"status":"pr-draft","linkedPrs":[{"url":"https://github.com/o/b/pull/2","state":"MERGED"}]}"#
                ),
                false
            ),
            Some(WorkflowStatus::Done)
        );
        // A running reviewer is never closed under.
        assert_eq!(
            status_after_pr_refresh(
                &meta(
                    r#"{"status":"reviewing","pr":{"url":"https://github.com/o/a/pull/1","state":"MERGED"}}"#
                ),
                false
            ),
            None
        );
    }

    #[test]
    fn removal_cleans_up_only_what_the_item_created() {
        use crate::domain::workflow::{WorkflowMeta, WorkflowMode};
        let mut meta = WorkflowMeta {
            repo_path: "/r/app".into(),
            worktree: Some("/r/app-wt/item".into()),
            branch: "feat/item".into(),
            base: "release".into(),
            ..Default::default()
        };
        assert_eq!(
            cleanup_targets(&meta),
            CleanupTargets {
                worktree: Some("/r/app-wt/item".into()),
                branch: Some("feat/item".into()),
            }
        );
        // Working in place: the checkout is the repo, never removed.
        meta.worktree = Some("/r/app/".into());
        assert_eq!(cleanup_targets(&meta).worktree, None);
        // Trunks and the base are never deleted.
        for b in ["main", "master", "release"] {
            meta.branch = b.into();
            assert_eq!(cleanup_targets(&meta).branch, None, "{b}");
        }
        // A review-only item reviews a branch it did not create.
        meta.branch = "feat/theirs".into();
        meta.mode = WorkflowMode::ReviewOnly;
        assert_eq!(cleanup_targets(&meta).branch, None);
    }

    #[test]
    fn a_merged_pr_does_not_close_an_item_with_waves_left() {
        use crate::domain::workflow::WorkflowMeta;
        let meta = |json: &str| -> WorkflowMeta { serde_json::from_str(json).unwrap() };
        let merged = meta(
            r#"{"status":"pr-ready","pr":{"url":"https://github.com/o/a/pull/1","state":"MERGED"}}"#,
        );
        // Wave 1's PR merged while later waves are still to come.
        assert_eq!(status_after_pr_refresh(&merged, true), None);
        // Every wave signed off: the merge closes the item as before.
        assert_eq!(
            status_after_pr_refresh(&merged, false),
            Some(WorkflowStatus::Done)
        );
        // Linked-only items are held the same way.
        let linked = meta(
            r#"{"status":"pr-ready","linkedPrs":[{"url":"https://github.com/o/b/pull/2","state":"MERGED"}]}"#,
        );
        assert_eq!(status_after_pr_refresh(&linked, true), None);
        // Following a PR to ready is not a close, so waves do not hold it.
        let ready = meta(
            r#"{"status":"pr-draft","pr":{"url":"https://github.com/o/a/pull/1","draft":false,"state":"OPEN"}}"#,
        );
        assert_eq!(
            status_after_pr_refresh(&ready, true),
            Some(WorkflowStatus::PrReady)
        );
    }

    #[test]
    fn a_renamed_target_keeps_counting_the_rounds_already_written() {
        // The explainer targets were renamed (`structure` → `explain-diff`,
        // `blueprint` → `explain-plan`). Headings already on disk carry the old
        // spelling, so without normalizing, the next round restarts at 1 and
        // collides with a round the file already holds — and `appliedReviewKey`
        // stops matching the round it was stamped for.
        let md = concat!(
            "## Review 1 — structure\n\n**Verdict:** ok\n\n",
            "## Review 2 — structure\n\n**Verdict:** ok\n\n",
            "## Review 1 — blueprint\n\n**Verdict:** ok\n"
        );
        assert_eq!(next_review_round(md, "explain-diff"), 3);
        assert_eq!(next_review_round(md, "explain-plan"), 2);
        // Asking under the old name is the same question.
        assert_eq!(next_review_round(md, "structure"), 3);
        // A parsed round reports its target canonically, so the UI and the
        // key both see one spelling.
        let rounds = all_agent_reviews(md);
        assert_eq!(rounds[0].target, "explain-diff");
        assert_eq!(rounds[2].target, "explain-plan");
        assert_eq!(review_round_key("blueprint", 1), "explain-plan:1");
        assert_eq!(review_round_key("explain-plan", 1), "explain-plan:1");
    }

    // ── select_prs ──────────────────────────────────────────────────

    #[test]
    fn pr_selection_defaults_to_the_primary_and_rejects_untracked_urls() {
        use crate::domain::workflow::WorkflowMeta;
        let meta: WorkflowMeta = serde_json::from_str(
            r#"{"title":"x","pr":{"url":"https://github.com/o/c/pull/3","number":3},
                "linkedPrs":[{"url":"https://github.com/o/a/pull/1","number":1},
                             {"url":"https://github.com/o/b/pull/2"}]}"#,
        )
        .unwrap();

        // No selection = the primary, exactly as every action behaved before
        // the scope question existed.
        let d = select_prs(&meta, None).unwrap();
        assert_eq!(d.len(), 1);
        assert!(d[0].primary && d[0].index.is_none() && d[0].number == 3);

        // An explicit pick resolves to its record; a linked one carries the
        // index the write-back needs, and a URL-only record reports number 0
        // for the caller to heal.
        let one = select_prs(&meta, Some(&["https://github.com/o/b/pull/2".to_string()])).unwrap();
        assert_eq!(one.len(), 1);
        assert!(!one[0].primary);
        assert_eq!((one[0].index, one[0].number), (Some(1), 0));

        // Order is the caller's, blanks and duplicates drop out.
        let all = select_prs(
            &meta,
            Some(&[
                "https://github.com/o/c/pull/3".to_string(),
                "  ".to_string(),
                "https://github.com/o/a/pull/1".to_string(),
                "https://github.com/o/c/pull/3".to_string(),
            ]),
        )
        .unwrap();
        assert_eq!(all.len(), 2);
        assert!(all[0].primary && all[1].index == Some(0));

        // A PR the item does not track is a typo, not a target: acting on it
        // would run gh against someone else's PR.
        assert!(select_prs(&meta, Some(&["https://github.com/o/z/pull/9".to_string()])).is_err());
        // An empty pick is a UI bug, not a missing datum — no `no-pr:` prefix,
        // so it never opens the paste-the-URL recovery.
        let empty = select_prs(&meta, Some(&[])).unwrap_err();
        assert!(!empty.starts_with("no-pr:"));
    }

    #[test]
    fn pr_selection_without_a_primary_stays_recoverable() {
        use crate::domain::workflow::WorkflowMeta;
        // Linked-only item: the default selection has nothing to resolve to,
        // and the error must keep the machine prefix the GUI recovers from.
        let meta: WorkflowMeta = serde_json::from_str(
            r#"{"title":"x","linkedPrs":[{"url":"https://github.com/o/a/pull/1"}]}"#,
        )
        .unwrap();
        assert!(select_prs(&meta, None).unwrap_err().starts_with("no-pr:"));
        // …while an explicit pick of the linked PR works: a linked-only item
        // is fully actionable, it just cannot advance its own status.
        let picked =
            select_prs(&meta, Some(&["https://github.com/o/a/pull/1".to_string()])).unwrap();
        assert_eq!(picked.len(), 1);
        assert!(!picked[0].primary);

        // A primary recorded as an empty-URL placeholder is not a PR.
        let placeholder: WorkflowMeta =
            serde_json::from_str(r#"{"title":"x","pr":{"url":""}}"#).unwrap();
        assert!(select_prs(&placeholder, None)
            .unwrap_err()
            .starts_with("no-pr:"));
    }

    // ── build_agent_prompt ──────────────────────────────────────────

    #[test]
    fn review_prompt_carries_the_whole_round() {
        use crate::domain::workflow::{ReviewDepth, ReviewPublish, ReviewTarget, WorkflowReview};
        let p = build_review_prompt(
            "/x/workflows/clash/auth",
            &WorkflowReview {
                target: ReviewTarget::Diff,
                depth: ReviewDepth::Deep,
                publish: ReviewPublish::RespondPrComments,
                return_status: WorkflowStatus::PrDraft,
                round: 4,
                ..WorkflowReview::default()
            },
            WorkflowMode::Full,
            &Delegation::default(),
        );
        // A different skill than the executor — reviewing is not implementing.
        assert!(p.contains("clash-pr-review skill"));
        assert!(!p.contains("clash-workflow skill"));
        assert!(p.contains("/x/workflows/clash/auth"));
        assert!(p.contains("Target: diff."));
        assert!(p.contains("Depth: deep."));
        assert!(p.contains("Publish: respond-pr-comments."));
        assert!(p.contains("Round: 4."));
        // The repeatability contract has to be in the prompt, not just on disk.
        assert!(p.contains("Return to: pr-draft."));
        assert!(p.contains("Mode: full."));
        // No PR field unless the launcher picked one.
        assert!(!p.contains("PR:"));
    }

    #[test]
    fn review_prompt_names_every_picked_pr() {
        use crate::domain::workflow::{ReviewPublish, WorkflowReview};
        // The reviewer must know which PRs before reading anything — each may
        // live in another repository.
        let one = build_review_prompt(
            "/x/i",
            &WorkflowReview {
                publish: ReviewPublish::RespondPrComments,
                pr_urls: vec!["https://github.com/o/other/pull/7".into()],
                ..WorkflowReview::default()
            },
            WorkflowMode::Full,
            &Delegation::default(),
        );
        assert!(one.contains("PR: https://github.com/o/other/pull/7."));

        // A cross-repo round names all of them: one round reads the API PR
        // and the web PR that consumes it.
        let many = build_review_prompt(
            "/x/i",
            &WorkflowReview {
                pr_urls: vec![
                    "https://github.com/o/api/pull/1".into(),
                    "https://github.com/o/web/pull/2".into(),
                ],
                ..WorkflowReview::default()
            },
            WorkflowMode::Full,
            &Delegation::default(),
        );
        assert!(
            many.contains("PR: https://github.com/o/api/pull/1, https://github.com/o/web/pull/2.")
        );
    }

    #[test]
    fn a_round_recorded_before_the_list_still_names_its_pr() {
        use crate::domain::workflow::WorkflowReview;
        // `prUrl` was the single-PR spelling. An item mid-round across an
        // upgrade must not silently lose its scope and review the wrong
        // repository, so the accessor folds the legacy field in.
        let legacy = WorkflowReview {
            pr_url: "https://github.com/o/other/pull/7".into(),
            ..WorkflowReview::default()
        };
        assert_eq!(
            review_pr_urls(&legacy),
            vec!["https://github.com/o/other/pull/7"]
        );
        assert!(
            build_review_prompt("/x/i", &legacy, WorkflowMode::Full, &Delegation::default())
                .contains("PR: https://github.com/o/other/pull/7.")
        );

        // The list wins when both are somehow present, and blanks never
        // become a PR.
        let both = WorkflowReview {
            pr_url: "https://github.com/o/stale/pull/1".into(),
            pr_urls: vec!["https://github.com/o/fresh/pull/2".into(), "  ".into()],
            ..WorkflowReview::default()
        };
        assert_eq!(
            review_pr_urls(&both),
            vec!["https://github.com/o/fresh/pull/2"]
        );
        assert!(review_pr_urls(&WorkflowReview::default()).is_empty());
    }

    #[test]
    fn review_prompt_never_says_round_zero() {
        // A default/legacy review block would otherwise ask the agent to write
        // a "## Review 0" section.
        let p = build_review_prompt(
            "/x/i",
            &crate::domain::workflow::WorkflowReview::default(),
            WorkflowMode::Full,
            &Delegation::default(),
        );
        assert!(p.contains("Round: 1."));
    }

    #[test]
    fn pr_skill_resolution_item_over_global_with_none_opt_out() {
        // Item override wins; `none` disables even against a global default;
        // empty inherits; a blank global reads as disabled.
        assert_eq!(
            effective_pr_skill("my-org:pr", Some("hivebrite-engineering:github-pr")),
            Some("my-org:pr".to_string())
        );
        assert_eq!(
            effective_pr_skill("none", Some("hivebrite-engineering:github-pr")),
            None
        );
        assert_eq!(effective_pr_skill("NONE", Some("x")), None);
        assert_eq!(
            effective_pr_skill("", Some("hivebrite-engineering:github-pr")),
            Some("hivebrite-engineering:github-pr".to_string())
        );
        assert_eq!(effective_pr_skill("", None), None);
        assert_eq!(effective_pr_skill("  ", Some("  ")), None);
    }

    #[test]
    fn session_names_say_what_the_agent_does() {
        use crate::domain::workflow::{
            ReviewDepth, ReviewPublish, ReviewTarget, WorkflowMeta, WorkflowReview,
        };
        let mk = |target, publish, round| WorkflowReview {
            target,
            publish,
            round,
            depth: ReviewDepth::Deep,
            ..Default::default()
        };
        assert_eq!(
            review_job(&mk(ReviewTarget::Plan, ReviewPublish::Local, 2)),
            "plan review r2"
        );
        assert_eq!(
            review_job(&mk(ReviewTarget::Diff, ReviewPublish::PrComments, 4)),
            "code review r4"
        );
        // The job overrides the target for a respond round, and explain rounds
        // name the job, not a round number (the document is regenerated).
        assert_eq!(
            review_job(&mk(ReviewTarget::Diff, ReviewPublish::RespondPrComments, 3)),
            "answer PR comments"
        );
        assert_eq!(
            review_job(&mk(ReviewTarget::ExplainDiff, ReviewPublish::Local, 5)),
            "explain changes"
        );
        assert_eq!(
            review_job(&mk(ReviewTarget::ExplainPlan, ReviewPublish::Local, 5)),
            "explain plan"
        );
        // A default/legacy round never says "r0".
        assert_eq!(
            review_job(&mk(ReviewTarget::Diff, ReviewPublish::Local, 0)),
            "code review r1"
        );

        // The prefix is the human title, shortened; wf-<slug> when untitled;
        // nothing at all when the item opted out in its Settings tab.
        let meta = WorkflowMeta {
            title: "Auth refactor".into(),
            ..Default::default()
        };
        assert_eq!(
            workflow_session_name(&meta, "auth-refactor", "implement"),
            "Auth refactor · implement"
        );
        let untitled = WorkflowMeta::default();
        assert_eq!(
            workflow_session_name(&untitled, "auth-refactor", "plan"),
            "wf-auth-refactor · plan"
        );
        let long = WorkflowMeta {
            title: "A very long workflow item title that keeps going".into(),
            ..Default::default()
        };
        let name = workflow_session_name(&long, "x", "explain");
        assert!(name.ends_with(" · explain"));
        assert!(name.starts_with("A very long workflow item"));
        assert!(name.contains('…'));
        let bare = WorkflowMeta {
            title: "Auth refactor".into(),
            bare_session_names: true,
            ..Default::default()
        };
        assert_eq!(
            workflow_session_name(&bare, "auth-refactor", "implement"),
            "implement"
        );
    }

    fn kickoff<'a>(phase: &'a str, mode: WorkflowMode) -> ExecutorKickoff<'a> {
        ExecutorKickoff {
            phase,
            mode,
            ..ExecutorKickoff::default()
        }
    }

    #[test]
    fn prompt_routes_dir_and_phase() {
        let p = build_agent_prompt(
            "/x/workflows/clash/auth",
            &kickoff("revise", WorkflowMode::Full),
        );
        assert!(p.contains("clash-workflow skill"));
        assert!(p.contains("/x/workflows/clash/auth"));
        assert!(p.contains("Phase: revise."));
        assert!(p.contains("Mode: full."));
    }

    #[test]
    fn prompt_carries_the_entry_mode() {
        // review-only must be visible before the agent reads any file — it is
        // what tells it there is no plan phase.
        let p = build_agent_prompt("/x/w/p/item", &kickoff("revise", WorkflowMode::ReviewOnly));
        assert!(p.contains("Mode: review-only."));
        let p = build_agent_prompt("/x/w/p/item", &kickoff("implement", WorkflowMode::FromPlan));
        assert!(p.contains("Mode: from-plan."));
    }

    #[test]
    fn prompt_names_the_pr_skill_only_when_configured() {
        let p = build_agent_prompt("/x/i", &kickoff("pr", WorkflowMode::Full));
        assert!(!p.contains("PR skill:"));
        // Blank config reads as "not configured".
        let p = build_agent_prompt(
            "/x/i",
            &ExecutorKickoff {
                pr_skill: Some("   "),
                ..kickoff("pr", WorkflowMode::Full)
            },
        );
        assert!(!p.contains("PR skill:"));
        let p = build_agent_prompt(
            "/x/i",
            &ExecutorKickoff {
                pr_skill: Some("hivebrite-engineering:github-pr"),
                ..kickoff("pr", WorkflowMode::Full)
            },
        );
        assert!(p.ends_with("PR skill: hivebrite-engineering:github-pr."));
    }

    #[test]
    fn prompt_states_stacking_only_when_it_is_on() {
        let p = build_agent_prompt("/x/i", &kickoff("pr", WorkflowMode::Full));
        assert!(!p.contains("Stacking:"), "absent means off: {p}");
        let on = |stacking| {
            build_agent_prompt(
                "/x/i",
                &ExecutorKickoff {
                    stacking,
                    pr_skill: Some("org:pr"),
                    ..kickoff("pr", WorkflowMode::Full)
                },
            )
        };
        assert!(on(Some(StackingClause::Bottom)).contains(" Stacking: on. PR skill: org:pr."));
        assert!(on(Some(StackingClause::Base("feat/parent")))
            .contains(" Stacking: on (base: feat/parent)."));
        assert!(on(Some(StackingClause::Unclear("two parents")))
            .contains(" Stacking: on (unclear: two parents)."));
    }

    #[test]
    fn prompt_honors_the_executor_skill_override() {
        // The composer's escape hatch: route a round through a custom skill
        // that honors the same file contract. Blank falls back to the default.
        let p = build_agent_prompt(
            "/x/i",
            &ExecutorKickoff {
                skill: Some("my-org-flow"),
                ..kickoff("revise", WorkflowMode::Full)
            },
        );
        assert!(p.starts_with("Use the my-org-flow skill."));
        assert!(!p.contains("clash-workflow"));
        let p = build_agent_prompt(
            "/x/i",
            &ExecutorKickoff {
                skill: Some("  "),
                ..kickoff("revise", WorkflowMode::Full)
            },
        );
        assert!(p.starts_with("Use the clash-workflow skill."));
    }

    #[test]
    fn prompt_carries_the_executor_interactivity_choice_or_omits_it() {
        // Absent → the skill's opening question asks in-session.
        let p = build_agent_prompt("/x/i", &kickoff("implement", WorkflowMode::Full));
        assert!(!p.contains("Interactive:"));
        let p = build_agent_prompt(
            "/x/i",
            &ExecutorKickoff {
                interactive: Some(true),
                ..kickoff("implement", WorkflowMode::Full)
            },
        );
        assert!(p.ends_with("Interactive: yes."));
        let p = build_agent_prompt(
            "/x/i",
            &ExecutorKickoff {
                interactive: Some(false),
                ..kickoff("implement", WorkflowMode::Full)
            },
        );
        assert!(p.ends_with("Interactive: no."));
    }

    #[test]
    fn prompt_names_the_workspace_only_when_it_is_not_a_worktree() {
        let p = build_agent_prompt("/x/i", &kickoff("plan", WorkflowMode::Full));
        assert!(!p.contains("Workspace:"));
        let p = build_agent_prompt(
            "/x/i",
            &ExecutorKickoff {
                workspace: WorkDir::Directory.kickoff_field(),
                ..kickoff("implement", WorkflowMode::Full)
            },
        );
        assert!(p.contains(" Workspace: directory."));
    }

    #[test]
    fn a_worktree_is_created_only_by_a_code_round_in_a_git_repository() {
        use crate::domain::workflow::WorkflowMeta;
        let fresh = WorkflowMeta::default();
        // Planning reads the repository; it never needs its own checkout.
        assert_eq!(resolve_work_dir(&fresh, "plan", true), WorkDir::Repo);
        assert_eq!(resolve_work_dir(&fresh, "revise", true), WorkDir::Repo);
        assert_eq!(
            resolve_work_dir(&fresh, "implement", true),
            WorkDir::CreateWorktree
        );
        // Nothing to check out from a plain directory, whatever the phase.
        for phase in ["plan", "revise", "implement", "pr"] {
            assert_eq!(resolve_work_dir(&fresh, phase, false), WorkDir::Directory);
        }
        // The human's in-place choice wins over the default.
        let in_place = WorkflowMeta {
            work_in_place: true,
            ..WorkflowMeta::default()
        };
        assert_eq!(
            resolve_work_dir(&in_place, "implement", true),
            WorkDir::Repo
        );
        // A recorded worktree is the item's checkout from then on.
        let with_wt = WorkflowMeta {
            worktree: Some("/r-worktrees/x".into()),
            work_in_place: true,
            ..WorkflowMeta::default()
        };
        assert_eq!(resolve_work_dir(&with_wt, "plan", false), WorkDir::Worktree);
        // Review-only's `revise` is a code round.
        let review_only = WorkflowMeta {
            mode: WorkflowMode::ReviewOnly,
            ..WorkflowMeta::default()
        };
        assert_eq!(
            resolve_work_dir(&review_only, "revise", true),
            WorkDir::CreateWorktree
        );
    }

    // ── Apply declaration ────────────────────────────────────────────

    #[test]
    fn a_round_carries_the_focus_it_was_launched_for() {
        use crate::domain::workflow::{ReviewPublish, ReviewTarget, WorkflowReview};
        let review = WorkflowReview {
            target: ReviewTarget::ExplainPlan,
            publish: ReviewPublish::Local,
            round: 2,
            focus: "  node 3 — how the migration handles existing rows  ".to_string(),
            ..Default::default()
        };
        let p = build_review_prompt("/x/i", &review, WorkflowMode::Full, &Delegation::default());
        // Trimmed, and a sentence of its own so the skill can lead with it.
        assert!(p.contains("Focus: node 3 — how the migration handles existing rows."));
        // Every other round has no focus and says nothing about one.
        let p = build_review_prompt(
            "/x/i",
            &WorkflowReview {
                focus: String::new(),
                ..review
            },
            WorkflowMode::Full,
            &Delegation::default(),
        );
        assert!(!p.contains("Focus:"));
    }

    #[test]
    fn the_plan_explanation_is_the_explainers_other_direction() {
        use crate::domain::workflow::{ReviewTarget, WorkflowReview};
        // Same skill, because it is the same job — explain, judge nothing —
        // pointed the other way along the pipeline.
        assert_eq!(
            review_engine_for(ReviewTarget::ExplainPlan),
            "clash-explain"
        );
        assert_eq!(
            review_engine_for(ReviewTarget::ExplainDiff),
            "clash-explain"
        );
        // The session is named by what it explains — the sidebar is read by a
        // human choosing a pane, and "which artifact" is the only distinction
        // that matters there. Rounds are not numbered: each one replaces the
        // document, so there is no round N to point at.
        let job = review_job(&WorkflowReview {
            target: ReviewTarget::ExplainPlan,
            round: 2,
            ..Default::default()
        });
        assert_eq!(job, "explain plan");
        assert_eq!(
            review_job(&WorkflowReview {
                target: ReviewTarget::ExplainDiff,
                round: 2,
                ..Default::default()
            }),
            "explain changes"
        );
        // And the kickoff names the target, which is what routes the skill.
        let p = build_review_prompt(
            "/items/x",
            &WorkflowReview {
                target: ReviewTarget::ExplainPlan,
                round: 1,
                ..Default::default()
            },
            WorkflowMode::Full,
            &Delegation::default(),
        );
        assert!(p.contains("Use the clash-explain skill"));
        assert!(p.contains("Target: explain-plan."));
        // It runs alongside other agents and never writes the status.
        assert!(!p.contains("Return to:"), "{p}");
    }

    #[test]
    fn the_latest_round_is_the_latest_judgement() {
        // An explainer lands whenever it finishes, so it routinely follows a
        // review it ran beside; apply / post / the applied stamp must still see
        // the review.
        let md = "\
## Review 1 — diff · deep · d

**Verdict:** two bugs

## Review 1 — explain-plan · standard · d

**Verdict:** the shape

## Review 2 — structure · standard · d

**Verdict:** legacy spelling
";
        let r = latest_agent_review(md).unwrap();
        assert_eq!((r.target.as_str(), r.round), ("diff", 1));
        let (round, section) = latest_agent_review_section(md).unwrap();
        assert_eq!(round, 1);
        assert!(section.contains("two bugs") && !section.contains("the shape"));
        // Nothing judged at all: there is no latest judgement.
        assert!(latest_agent_review("## Review 1 — explain-diff\n\n**Verdict:** x\n").is_none());
        // Every round is still listed and counted.
        assert_eq!(all_agent_reviews(md).len(), 3);
    }

    #[test]
    fn round_numbers_restart_per_target() {
        // The whole point: a well-planned item's first code review is round 1,
        // not round 7. Counted from the report, so it cannot drift from it.
        let md = "\
## Review 1 — plan · standard · d

**Verdict:** ok

## Review 2 — plan · standard · d

**Verdict:** ok

## Review 1 — diff · deep · d

**Verdict:** ok
";
        assert_eq!(next_review_round(md, "plan"), 3);
        assert_eq!(next_review_round(md, "diff"), 2);
        // An explainer round has its own count and never inflates a review's.
        assert_eq!(next_review_round(md, "structure"), 1);
        assert_eq!(next_review_round("", "plan"), 1);
        // Case and padding in the target don't create a second series.
        assert_eq!(next_review_round(md, " Plan "), 3);
    }

    #[test]
    fn a_rounds_identity_is_its_target_and_number_together() {
        // Numbers restart, so the number alone identifies nothing — comparing
        // "3 plan rounds applied" against "code round 1" would read as already
        // applied and hide the action.
        let md = "## Review 1 — diff · deep · d\n\n**Verdict:** ok\n";
        let r = latest_agent_review(md).unwrap();
        assert_eq!(r.round, 1);
        assert_eq!(r.target, "diff");
        assert_eq!(review_round_key(&r.target, r.round), "diff:1");
        assert_ne!(review_round_key("plan", 1), review_round_key("diff", 1));
        // A heading with no recognizable target still parses, with no target.
        let bare = latest_agent_review("## Review 4\n\n**Verdict:** ok\n").unwrap();
        assert_eq!((bare.round, bare.target.as_str()), (4, ""));
    }

    #[test]
    fn a_round_declares_whether_its_findings_should_be_applied() {
        let md = "\
## Review 1 — plan · standard · 2026-09-02 10:00

**Verdict:** Two real problems.

**Apply:** yes — both findings change the migration step.

### Findings
1. No migration step.
";
        let r = latest_agent_review(md).unwrap();
        assert_eq!(r.apply, Some(true));
        assert_eq!(r.apply_reason, "both findings change the migration step.");
    }

    #[test]
    fn a_round_can_decline_to_be_applied() {
        let md = "## Review 2 — x\n\n**Apply:** no — wording only, not worth a round.\n";
        let r = latest_agent_review(md).unwrap();
        assert_eq!(r.apply, Some(false));
        assert_eq!(r.apply_reason, "wording only, not worth a round.");
    }

    #[test]
    fn an_undeclared_or_unreadable_apply_line_stays_undecided() {
        // clash launches an agent off a `yes`, so anything it cannot read as a
        // decision must not become one. A round from before this contract, or
        // one that hedged, leaves the call to the human.
        assert_eq!(
            latest_agent_review("## Review 1 — x\n\n**Verdict:** ok\n")
                .unwrap()
                .apply,
            None
        );
        let hedged =
            latest_agent_review("## Review 1 — x\n\n**Apply:** maybe, if you like\n").unwrap();
        assert_eq!(hedged.apply, None);
        // The text survives so the human can read what the round actually said.
        assert_eq!(hedged.apply_reason, "maybe, if you like");
    }

    #[test]
    fn a_bare_yes_needs_no_reason() {
        let r = latest_agent_review("## Review 3 — x\n\n**Apply:** yes\n").unwrap();
        assert_eq!(r.apply, Some(true));
        assert_eq!(r.apply_reason, "");
    }

    #[test]
    fn each_round_keeps_its_own_apply_call() {
        let md = "\
## Review 1 — a

**Apply:** yes — do it.

## Review 2 — b

**Apply:** no — nothing material.
";
        let all = all_agent_reviews(md);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].apply, Some(true));
        assert_eq!(all[1].apply, Some(false));
        // And the latest is the one clash acts on.
        assert_eq!(latest_agent_review(md).unwrap().apply, Some(false));
    }

    // ── plan_version_list ────────────────────────────────────────────

    fn rev(n: u32, iteration: u32, reason: &str) -> crate::domain::workflow::PlanRevision {
        crate::domain::workflow::PlanRevision {
            n,
            saved_at: 1_000 * n as i64,
            iteration,
            hash: format!("h{n}"),
            reason: reason.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn the_newest_revision_is_the_current_plan() {
        // Not a synthesized head: the caller records the live file before
        // listing, so the newest revision already *is* it. Appending one
        // instead would show the same content twice.
        let vs = plan_version_list(&[
            (rev(1, 1, "first plan"), 40),
            (rev(2, 2, "revision requested at iteration 1"), 52),
            (rev(3, 2, "changed on disk"), 61),
        ]);
        assert_eq!(
            vs.iter().map(|v| (v.n, v.current)).collect::<Vec<_>>(),
            [(1, false), (2, false), (3, true)]
        );
        assert_eq!(vs[1].reason, "revision requested at iteration 1");
        assert_eq!(vs[2].lines, 61);
        assert_eq!(vs[0].saved_at, 1_000);
    }

    #[test]
    fn one_revision_is_the_current_one() {
        let vs = plan_version_list(&[(rev(1, 1, "first plan"), 12)]);
        assert_eq!(vs.len(), 1);
        assert!(vs[0].current);
        assert_eq!(plan_version_list(&[]), vec![]);
    }

    #[test]
    fn versions_are_ordered_by_number_whatever_the_input_order() {
        let vs = plan_version_list(&[
            (rev(3, 2, "c"), 1),
            (rev(1, 1, "a"), 2),
            (rev(2, 1, "b"), 3),
        ]);
        assert_eq!(vs.iter().map(|v| v.n).collect::<Vec<_>>(), [1, 2, 3]);
        // And the flag follows the ordering, not the input.
        assert!(vs[2].current && !vs[0].current);
    }

    // The same fixture as wf_compose.test.js's "round headings are read the
    // way the backend reads them".
    #[test]
    fn round_headings_read_like_the_gui() {
        let md = "## Review 2a — diff · deep\n\n## Review x — plan\n\n## Review 3: plan\n";
        let got: Vec<(u32, String)> = all_agent_reviews(md)
            .into_iter()
            .map(|r| (r.round, r.target))
            .collect();
        assert_eq!(got, [(2, "diff".to_string()), (3, "plan".to_string())]);
    }

    #[test]
    fn pr_names_come_from_the_url() {
        let pr = |url: &str| crate::domain::workflow::WorkflowPr {
            url: url.into(),
            ..Default::default()
        };
        let meta = crate::domain::workflow::WorkflowMeta {
            pr: Some(pr("https://ghe.corp/org/api/pull/12")),
            linked_prs: vec![
                pr("https://github.com/org/web/pull/3/files"),
                pr("https://gitlab.com/g/p/-/merge_requests/1"),
            ],
            ..Default::default()
        };
        let names = pr_names(&meta);
        assert_eq!(names.len(), 2);
        let api = &names["https://ghe.corp/org/api/pull/12"];
        assert_eq!(
            (api.repo.as_str(), api.label.as_str()),
            ("org/api", "api#12")
        );
        let web = &names["https://github.com/org/web/pull/3/files"];
        assert_eq!(
            (web.repo.as_str(), web.label.as_str()),
            ("org/web", "web#3")
        );
    }
}
