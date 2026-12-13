//! Workflow domain entities — the plan → review → implement → PR pipeline.
//!
//! Persisted types (`WorkflowMeta`, `Annotation`, …) follow the same lenient
//! serde conventions as [`crate::domain::entities`]: `#[serde(default)]` for
//! every field plus `#[serde(flatten)]` extras, because the agent and clash
//! both read-modify-write these JSON files.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Workflow item lifecycle status (kebab-case on disk in `meta.json`).
///
/// The pipeline: `draft → planning → plan-review → changes-requested →
/// implementing → diff-review → pr-draft → pr-ready → done`, with `abandoned`
/// reachable from anywhere. Decision states (`needs_attention`) are the ones
/// where the pipeline is blocked on a human.
///
/// The `pr-*` stages are **optional**: approving at `diff-review` may go
/// straight to `done`. Requiring a draft PR to approve would strand every repo
/// that merges to its default branch without one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkflowStatus {
    #[default]
    Draft,
    Planning,
    PlanReview,
    ChangesRequested,
    Implementing,
    /// An agent reviewer is working on the item. Entered from any state where
    /// there is something to review and always left by returning to
    /// [`WorkflowReview::return_status`] — that round-trip is what makes
    /// reviews repeatable without number: run one, land back where you were,
    /// run another.
    Reviewing,
    DiffReview,
    PrDraft,
    PrReady,
    Done,
    Abandoned,
    #[serde(other)]
    Unknown,
}

impl WorkflowStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Planning => "planning",
            Self::PlanReview => "plan-review",
            Self::ChangesRequested => "changes-requested",
            Self::Implementing => "implementing",
            Self::Reviewing => "reviewing",
            Self::DiffReview => "diff-review",
            Self::PrDraft => "pr-draft",
            Self::PrReady => "pr-ready",
            Self::Done => "done",
            Self::Abandoned => "abandoned",
            Self::Unknown => "unknown",
        }
    }

    /// States where the pipeline is blocked on a human decision — these drive
    /// notifications and the "NEEDS DECISION" grouping.
    pub fn needs_attention(&self) -> bool {
        matches!(self, Self::PlanReview | Self::DiffReview | Self::PrDraft)
    }

    /// True when the item is finished (skips expensive per-item reads during
    /// listing and collapses into the DONE group).
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Done | Self::Abandoned)
    }

    /// Transition table. Deliberately permissive on back-edges (a human can
    /// always send an item backwards); `Abandoned` is reachable from every
    /// live state; nothing may transition *to* `Unknown` (it is a serde
    /// fallback, not a real state). Agent-side writes are not hard-gated by
    /// this — the GUI validates human-initiated transitions and a stale agent
    /// write self-heals on the next validated transition.
    pub fn can_transition_to(&self, next: WorkflowStatus) -> bool {
        use WorkflowStatus::*;
        if next == Unknown || *self == next {
            return false;
        }
        // Every live (non-terminal, known) state may be abandoned.
        if next == Abandoned {
            return !matches!(self, Abandoned);
        }
        // An agent review can be launched from any state that has something to
        // review, and returns to the one it came from — so a human may run as
        // many rounds as they want without the item ever advancing.
        if next == Reviewing {
            return self.can_request_review();
        }
        match self {
            Draft => matches!(next, Planning),
            Planning => matches!(next, PlanReview | Draft),
            PlanReview => matches!(next, Implementing | ChangesRequested | Planning),
            ChangesRequested => matches!(next, Implementing | PlanReview),
            // `PlanReview` is included because a `revise` launch parks the item
            // in `implementing` while the agent works, and a revision that only
            // touched the plan legally hands back to `plan-review`.
            Implementing => matches!(next, DiffReview | PrDraft | ChangesRequested | PlanReview),
            // Back to wherever the review was launched from. `ChangesRequested`
            // is included so findings can be turned into a change round
            // directly, without a detour through the origin state.
            Reviewing => matches!(
                next,
                PlanReview | DiffReview | PrDraft | PrReady | ChangesRequested
            ),
            // `Done` closes the item outright. Approval at `diff-review` means
            // the human is satisfied with the diff; the PR stages are one way to
            // continue, never a precondition — a repo that merges straight to
            // its default branch has no PR to shepherd, and review-only items
            // track a PR clash doesn't own.
            DiffReview => matches!(next, PrDraft | ChangesRequested | Implementing | Done),
            // `Implementing` from both PR states starts a multi-wave item's
            // next wave on a branch whose PR is already open (see
            // `application::waves`).
            PrDraft => matches!(
                next,
                PrReady | Done | DiffReview | ChangesRequested | Implementing
            ),
            // `ChangesRequested` is reachable from both PR states: review
            // feedback (agent rounds, GitHub review comments) keeps arriving
            // after the PR exists, and without this edge those findings could
            // never become a fix round — the item was a dead end.
            PrReady => matches!(next, Done | PrDraft | ChangesRequested | Implementing),
            // Reopen path for finished items.
            Done => matches!(next, DiffReview),
            Abandoned => matches!(next, DiffReview | Draft),
            // An unknown on-disk status can be repaired to anything.
            Unknown => true,
        }
    }

    /// States a human may launch an agent review round from: the ones where an
    /// artifact worth reviewing already exists and the pipeline is parked on a
    /// decision. Deliberately excludes the states where an agent is already
    /// working (`planning`, `implementing`, `reviewing`) and the terminal ones.
    pub fn can_request_review(&self) -> bool {
        matches!(
            self,
            Self::PlanReview | Self::DiffReview | Self::PrDraft | Self::PrReady
        )
    }

    /// An agent of clash's own is working on the item right now.
    ///
    /// The one thing that must gate a second agent: two of them on one item is
    /// two writers on the same files.
    pub fn is_working(&self) -> bool {
        matches!(self, Self::Planning | Self::Implementing | Self::Reviewing)
    }

    /// The agent owns `annotations.json` (it reads and answers the comments);
    /// the human owns it at every other stage.
    pub fn annotations_locked(&self) -> bool {
        matches!(
            self,
            Self::ChangesRequested | Self::Implementing | Self::Reviewing
        )
    }

    /// The stages an item may be sent **back** to from here, nearest first.
    ///
    /// Going backwards is a normal move — a diff review that reveals the plan
    /// was wrong, a PR opened too early, a done item that has to be reopened
    /// three stages up — and it used to exist only as two hardcoded buttons
    /// (`pr-draft → diff-review`, and Reopen at `done`), so from anywhere else
    /// the pipeline was a one-way street.
    ///
    /// Only the **parked** stages are offered. `planning`, `implementing` and
    /// `reviewing` mean "an agent of ours is writing this item right now", so
    /// they are not somewhere a human can move an item *to*: sending it there
    /// would claim an agent that does not exist. For the same reason the list
    /// is empty while one of them is the current status — end the round or let
    /// the agent finish first, which the GUI already offers.
    ///
    /// `changes-requested` is left out too, in the other direction: it is a
    /// queued change round, and the way to queue one is to request changes
    /// (which records the note and freezes the snapshot). A bare status move
    /// there would leave an agent with nothing to read.
    pub fn rewind_targets(&self, mode: WorkflowMode) -> Vec<WorkflowStatus> {
        use WorkflowStatus::*;
        if self.is_working() || *self == Unknown {
            return Vec::new();
        }
        // The parked main line, in pipeline order. `Done` is not a rewind
        // target — finishing an item is an approval, not a move backwards.
        const LINE: [WorkflowStatus; 5] = [Draft, PlanReview, DiffReview, PrDraft, PrReady];
        // Where this status sits on that line. The loop states anchor to the
        // stage whose artifact they produce, matching the GUI's stepper.
        let at = match self {
            Draft => 0,
            PlanReview => 1,
            ChangesRequested | DiffReview => 2,
            PrDraft => 3,
            PrReady => 4,
            // A finished item may go back anywhere the mode has.
            Done | Abandoned => LINE.len(),
            Planning | Implementing | Reviewing | Unknown => return Vec::new(),
        };
        LINE[..at]
            .iter()
            .rev()
            .copied()
            .filter(|s| match s {
                // No plan phase means no plan stages to go back to, and only
                // the full pipeline ever had a `draft`.
                Draft => mode.has_plan_phase() && !matches!(mode, WorkflowMode::FromPlan),
                PlanReview => mode.has_plan_phase(),
                _ => true,
            })
            .collect()
    }

    /// Where an item whose agent is working may be put once that agent is
    /// **stopped**, nearest first; empty for a parked status.
    ///
    /// The stage the round would have handed back to (forward: planning →
    /// plan review, implementing → code review) and every parked stage behind
    /// it. Not part of [`Self::rewind_targets`]: a move from a working stage is
    /// only safe once the agent is gone, so the GUI stops it first and the
    /// command takes these only from a working status. `phase` is `meta.phase`
    /// (an `implementing` revise round hands back to plan review), and
    /// `review_return` is where a `reviewing` round returns to.
    pub fn stop_targets(
        &self,
        mode: WorkflowMode,
        phase: &str,
        review_return: Option<WorkflowStatus>,
    ) -> Vec<WorkflowStatus> {
        use WorkflowStatus::*;
        let anchor = match self {
            Planning => PlanReview,
            Implementing if phase == "revise" => PlanReview,
            Implementing => DiffReview,
            Reviewing => review_return
                .filter(|s| s.can_request_review())
                .unwrap_or(DiffReview),
            _ => return Vec::new(),
        };
        let anchor = if anchor == PlanReview && !mode.has_plan_phase() {
            DiffReview
        } else {
            anchor
        };
        std::iter::once(anchor)
            .chain(anchor.rewind_targets(mode))
            .collect()
    }

    /// Every stage the human may put the item in by hand, the suggested ones
    /// first (`stop_targets` while an agent works, else `rewind_targets`),
    /// then the rest in pipeline order. Moving to `planning`/`implementing`
    /// starts no agent: the bar then offers to relaunch one. Never
    /// `reviewing`, which only a launched round can be in, and never a plan
    /// stage on a review-only item, which has no plan.
    pub fn move_targets(
        &self,
        mode: WorkflowMode,
        phase: &str,
        review_return: Option<WorkflowStatus>,
    ) -> Vec<WorkflowStatus> {
        use WorkflowStatus::*;
        const ORDER: [WorkflowStatus; 10] = [
            Draft,
            Planning,
            PlanReview,
            ChangesRequested,
            Implementing,
            DiffReview,
            PrDraft,
            PrReady,
            Done,
            Abandoned,
        ];
        let mut out = if self.is_working() {
            self.stop_targets(mode, phase, review_return)
        } else {
            self.rewind_targets(mode)
        };
        for s in ORDER {
            let planless = !mode.has_plan_phase() && matches!(s, Draft | Planning | PlanReview);
            if s != *self && !planless && !out.contains(&s) {
                out.push(s);
            }
        }
        out
    }

    /// May an explainer on `target` start now, alongside whatever else the
    /// item is doing?
    ///
    /// An explainer writes only its own document pair and never the status,
    /// so another agent on the item is no obstacle — the one thing that is,
    /// is the artifact it reads being rewritten under it. `phase` is
    /// `meta.phase`, because `implementing` alone does not say whether the plan
    /// or the code is the thing being written. `review_return` is where a
    /// `reviewing` round hands back to: a plan review has no diff to explain.
    /// Full rules: `docs/workflows.md` → *Parallel rounds*.
    pub fn can_explain(
        &self,
        target: ReviewTarget,
        phase: &str,
        review_return: Option<WorkflowStatus>,
    ) -> bool {
        use WorkflowStatus::*;
        let at = match self {
            Reviewing => review_return.unwrap_or(DiffReview),
            s => *s,
        };
        let revising = phase == "revise";
        match target {
            ReviewTarget::ExplainPlan => match at {
                Draft | Planning | Unknown | Reviewing => false,
                Implementing => !revising,
                _ => true,
            },
            ReviewTarget::ExplainDiff => match at {
                Draft | Planning | PlanReview | Implementing | Unknown | Reviewing => false,
                ChangesRequested => !revising,
                _ => true,
            },
            _ => false,
        }
    }
}

impl std::fmt::Display for WorkflowStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How an item entered the pipeline — the entry mode chosen at creation.
/// Kebab-case in `meta.json`; absent (items created before modes existed)
/// reads as [`WorkflowMode::Full`], so nothing on disk needs migrating.
///
/// The mode is fixed for the item's life: it decides the initial status, which
/// phases exist, and how approval ends the item.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkflowMode {
    /// The whole pipeline: an agent plans, the human reviews the plan, the
    /// agent implements, the human reviews the diff, then — optionally — the PR
    /// stages. Approving the diff may close the item directly.
    #[default]
    Full,
    /// The human supplies the plan (a file, a scratch note, pasted text), so
    /// no planning agent runs: the item starts at `plan-review` with `plan.md`
    /// already written and one approval away from implementation.
    FromPlan,
    /// The review loop only, over code that already exists (a PR or a branch):
    /// the item starts at `diff-review`, has no plan, and approval finishes
    /// it. `changes-requested → implementing → diff-review` still cycles, so
    /// the agent addresses annotations exactly as in the full pipeline.
    ReviewOnly,
    #[serde(other)]
    Unknown,
}

impl WorkflowMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::FromPlan => "from-plan",
            Self::ReviewOnly => "review-only",
            Self::Unknown => "unknown",
        }
    }

    /// Status a freshly created item of this mode starts in. Creation is not a
    /// transition, so this deliberately does not consult `can_transition_to`.
    pub fn initial_status(&self) -> WorkflowStatus {
        match self {
            Self::FromPlan => WorkflowStatus::PlanReview,
            Self::ReviewOnly => WorkflowStatus::DiffReview,
            // An unknown on-disk mode degrades to the full pipeline.
            Self::Full | Self::Unknown => WorkflowStatus::Draft,
        }
    }

    /// False for review-only, which has no plan phase at all: the frontends
    /// hide the plan sub-view and the agent must never write `plan.md` nor
    /// transition to `plan-review`.
    pub fn has_plan_phase(&self) -> bool {
        !matches!(self, Self::ReviewOnly)
    }

    /// True when the code under review predates the item, so clash neither
    /// created the branch nor owns the PR: approval ends the item instead of
    /// running the draft-PR ceremony, and the agent may push its fixes to the
    /// existing branch.
    pub fn is_review_only(&self) -> bool {
        matches!(self, Self::ReviewOnly)
    }
}

impl std::fmt::Display for WorkflowMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What an agent review round looks at. Plan/diff are derived from the item's
/// status at launch (see [`ReviewTarget::for_status`]) rather than chosen by
/// the human, because a plan review at `diff-review` (or vice versa) has
/// nothing to read; `structure` is launched by its own explicit action (the
/// "Explain changes" button) and never derived.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewTarget {
    /// `plan.md` — is the plan right, complete, and grounded in the real code?
    #[default]
    Plan,
    /// The working diff — is the implementation correct?
    Diff,
    /// The working diff again, but to *explain* rather than judge: the round
    /// writes the changes explanation (`explain-diff.md` + `.html`) instead of
    /// findings.
    ///
    /// `structure` was this target's original name, kept as a read alias:
    /// items carry it in `meta.review.target` and in every
    /// `## Review N — structure` heading already written to `agent-review.md`.
    #[serde(alias = "structure")]
    ExplainDiff,
    /// The plan, explained *forward*: what the implementation is going to do,
    /// with diagrams, before any of it exists (`explain-plan.md` + `.html`).
    /// The sibling of [`Self::ExplainDiff`] at the other end of the pipeline —
    /// one says what a change will do, the other what it did.
    ///
    /// `blueprint` was this target's original name, kept as a read alias for
    /// the same reason as `structure` above. Nothing writes either spelling:
    /// the feature says "explain" everywhere else — the files, the tabs, the
    /// actions — and one feature with two vocabularies is how a word the UI
    /// never uses surfaces in a round heading.
    #[serde(alias = "blueprint")]
    ExplainPlan,
    /// `plan.md` **against** the change that was built from it — the drift
    /// round. It reads both, inventories every divergence, and says of each
    /// one whether it is intended, harmless, or a problem.
    ///
    /// A reviewer, not an explainer, and the distinction is the feature: the
    /// explainers describe one artifact each and judge nothing, so neither can
    /// answer "did we build what we agreed to". This one judges, so its
    /// findings become work through the single mechanism every other review
    /// round uses — annotations, then a change round. It writes an
    /// explanation-shaped *document* as well (`drift.md` + `drift.html`),
    /// because a divergence is only arguable once you can see both shapes side
    /// by side.
    Drift,
    /// The PR as a reviewer would judge it, ending in a verdict posted on the
    /// forge — an approval or a change request, with line comments. The
    /// "Self-review" action.
    ///
    /// The one round that may approve or request changes: every other
    /// reviewer is forbidden to, because their findings go to the human first.
    /// Here posting the verdict *is* the job, so it always talks to the PR
    /// (see [`Self::publishes`]) and is offered only where one exists.
    SelfReview,
    #[serde(other)]
    Unknown,
}

impl ReviewTarget {
    /// Every variant, so the exhaustive consumers (the engine test, the
    /// round-label coverage test) cannot silently skip a new one. Kept honest
    /// by `all_targets_are_listed`, whose `match` fails to compile when a
    /// variant is added and not listed here.
    pub const ALL: &'static [Self] = &[
        Self::Plan,
        Self::Diff,
        Self::ExplainDiff,
        Self::ExplainPlan,
        Self::Drift,
        Self::SelfReview,
        Self::Unknown,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Diff => "diff",
            Self::ExplainDiff => "explain-diff",
            Self::ExplainPlan => "explain-plan",
            Self::Drift => "drift",
            Self::SelfReview => "self-review",
            Self::Unknown => "unknown",
        }
    }

    /// Does this round *explain* rather than judge? Both explainer targets
    /// answer yes.
    ///
    /// A predicate rather than a comparison against one variant: every
    /// "explainers are different here" site checked `structure` alone, so the
    /// plan explainer inherited none of them — it counted as a pending review
    /// (demoting the stage's own Approve and offering to "apply" findings that
    /// do not exist) and had no round label of its own.
    pub fn explains(&self) -> bool {
        matches!(self, Self::ExplainDiff | Self::ExplainPlan)
    }

    /// [`Self::explains`] for a target read off disk — a round heading's first
    /// word — in any spelling [`Self::canonical`] accepts.
    pub fn name_explains(raw: &str) -> bool {
        let name = Self::canonical(raw);
        name == Self::ExplainDiff.as_str() || name == Self::ExplainPlan.as_str()
    }

    /// May a launcher ask for this target **by name**?
    ///
    /// `plan` and `diff` stay derived from the launch status — a plan review at
    /// diff-review has nothing to read, so letting a caller name one only
    /// creates a round that cannot work. The rest are their own actions with
    /// their own buttons, and nothing about the status implies them: an item at
    /// diff-review could equally want a code review, an explanation or a drift
    /// comparison, and only the human knows which.
    pub fn requestable(&self) -> bool {
        self.explains() || matches!(self, Self::Drift | Self::SelfReview)
    }

    /// Does a round on this target always post to the PR, whatever publish
    /// mode it was launched with? Only the self-review: its verdict exists to
    /// be read on the forge, so a "local" self-review is a round with no
    /// output. The launcher forces `pr-comments` and refuses an item with no
    /// PR before spawning.
    pub fn publishes(&self) -> bool {
        matches!(self, Self::SelfReview)
    }

    /// Does a round on this target need `plan.md` to exist?
    ///
    /// The plan reviewer and the plan explainer read it as their artifact; the
    /// drift round reads it as one of the two things it compares. A
    /// `review-only` item has no plan at all, so the answer decides whether
    /// the round is even offered there.
    pub fn needs_plan(&self) -> bool {
        matches!(self, Self::Plan | Self::ExplainPlan | Self::Drift)
    }

    /// Does a round on this target need an implemented change to read?
    ///
    /// Everything about the code does. It is what makes `drift` illegal at
    /// `plan-review`: nothing has been built yet, so there is no divergence
    /// from the plan to measure — only a plan.
    pub fn needs_diff(&self) -> bool {
        matches!(
            self,
            Self::Diff | Self::ExplainDiff | Self::Drift | Self::SelfReview
        )
    }

    /// Is a round on this target sized — its models picked from the size of
    /// the change (`workflows.review_sizing`)? Only the rounds that judge a
    /// diff: more change is more to find. A plan, a drift comparison and an
    /// explanation keep the regular pins.
    pub fn is_sized(&self) -> bool {
        matches!(self, Self::Diff | Self::SelfReview)
    }

    /// Normalize a target string off disk — a `meta.review.target` or an
    /// `agent-review.md` heading — to its current spelling, so rounds written
    /// under the old names keep counting toward the same per-target tally.
    pub fn canonical(raw: &str) -> String {
        match raw.trim().to_ascii_lowercase().as_str() {
            "structure" => Self::ExplainDiff.as_str().to_string(),
            "blueprint" => Self::ExplainPlan.as_str().to_string(),
            other => other.to_string(),
        }
    }

    /// The only sensible target for an item parked in `status`. `plan-review`
    /// reviews the plan; everything else reviews the code. A mode with no plan
    /// phase (`review-only`) can only ever review the diff.
    pub fn for_status(status: WorkflowStatus, mode: WorkflowMode) -> Self {
        if status == WorkflowStatus::PlanReview && mode.has_plan_phase() {
            Self::Plan
        } else {
            Self::Diff
        }
    }
}

impl std::fmt::Display for ReviewTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How hard the reviewer digs. The distinction is about *grounding*, not
/// verbosity: a standard round reasons about the artifact in front of it, a
/// deep round goes and reads the surrounding implementation to check the
/// artifact against how the code actually works.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewDepth {
    /// Read the artifact plus the files it names. Fast pass.
    #[default]
    Standard,
    /// Trace the subsystems the change touches end to end — callers, invariants,
    /// tests, adjacent code — and verify the artifact against them.
    Deep,
    #[serde(other)]
    Unknown,
}

impl ReviewDepth {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Deep => "deep",
            Self::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for ReviewDepth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How big the change a diff-judging round reads is, measured at launch —
/// what picks its models and how far its skill scales its passes. Thresholds:
/// `application::review_size`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewSize {
    Small,
    #[default]
    Medium,
    Large,
    #[serde(other)]
    Unknown,
}

impl ReviewSize {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
            Self::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for ReviewSize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How much of an explanation's tree a top-level explain round writes up
/// front — the cost knob. Every level below what it writes stays a *dive*,
/// written only when someone asks for it. See `docs/workflows.md` →
/// *Drill-down explanations*.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExplainDetail {
    /// The overview and its index only; every part is a dive.
    Overview,
    /// The overview, plus the inside of the parts it flags critical.
    #[default]
    Critical,
    /// The overview, plus the inside of every part that has one.
    Full,
    #[serde(other)]
    Unknown,
}

impl ExplainDetail {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Critical => "critical",
            Self::Full => "full",
            Self::Unknown => "unknown",
        }
    }

    /// A setting value off disk; anything unrecognized is the default.
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "overview" => Self::Overview,
            "full" => Self::Full,
            _ => Self::Critical,
        }
    }
}

impl std::fmt::Display for ExplainDetail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What the round does with its findings beyond writing them into the item.
/// Chosen per round, because the answer genuinely changes over the life of an
/// item: early rounds stay local, a round before handing the PR to reviewers
/// publishes, and a round after they comment answers them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewPublish {
    /// Findings stay in the item (`agent-review.md` + annotations). Nothing
    /// leaves the machine.
    #[default]
    Local,
    /// Also post the findings to the PR as a review with line comments.
    PrComments,
    /// Read the PR's existing review comments, address them, and reply on the
    /// PR thread. Findings still land locally.
    RespondPrComments,
    #[serde(other)]
    Unknown,
}

impl ReviewPublish {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::PrComments => "pr-comments",
            Self::RespondPrComments => "respond-pr-comments",
            Self::Unknown => "unknown",
        }
    }

    /// True when the round talks to the forge, so the launcher can refuse it
    /// on an item with no PR instead of letting the agent discover that.
    pub fn needs_pr(&self) -> bool {
        matches!(self, Self::PrComments | Self::RespondPrComments)
    }
}

impl std::fmt::Display for ReviewPublish {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The review round currently in flight, recorded in `meta.json.review` when
/// clash launches a reviewer and left in place afterwards as the record of the
/// last round.
///
/// `return_status` is the whole reason this block exists: the reviewer reads it
/// to know where to put the item back, so N rounds in a row all land the item
/// exactly where the human started from.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowReview {
    #[serde(default)]
    pub target: ReviewTarget,
    #[serde(default)]
    pub depth: ReviewDepth,
    #[serde(default)]
    pub publish: ReviewPublish,
    /// Status to restore when the round finishes — the status the item was in
    /// when the round was launched.
    #[serde(default)]
    pub return_status: WorkflowStatus,
    /// 1-based round number, matching the `## Review N` section the agent
    /// appends to `agent-review.md`.
    #[serde(default)]
    pub round: u32,
    /// How the round runs: `Some(true)` = interactive (checkpoints, no
    /// opening question), `Some(false)` = autonomous, `None` = the human
    /// chose neither at launch, so the skill asks in-session before starting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interactive: Option<bool>,
    /// Whether clash may act on the round's own `**Apply:** yes` without a
    /// second click: the composer's "apply the findings when the round
    /// finishes" checkbox. Pre-authorization, not automation — the reviewer
    /// still decides whether there is anything worth applying, and a round
    /// that answers `no` applies nothing however this is set.
    ///
    /// Defaults to false so an older round, or one launched by a surface that
    /// never asked, can never spawn an executor nobody authorized.
    #[serde(default)]
    pub auto_apply: bool,
    /// The PRs this round is about, when the launcher picked any. Empty means
    /// the item's own change — its whole local diff, and its primary
    /// `meta.pr` as the PR to talk to.
    ///
    /// A list because a cross-repo change is one change: one round reads the
    /// API PR and the web PR that consumes it, since reviewing half of it is
    /// how the contract between the halves goes unchecked. Two rounds would
    /// be two agents on one item, which the `reviewing` status forbids — the
    /// set is what makes the fan-out possible without that.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pr_urls: Vec<String>,
    /// The single-PR spelling this predates. Read-only: rounds are transient
    /// ("in flight" while `reviewing`, "the most recent" afterwards), so the
    /// only item this can matter for is one mid-round across an upgrade —
    /// `review_pr_urls` folds it in, and nothing writes it any more.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pr_url: String,
    /// What this round must concentrate on, in the human's words — asked at
    /// launch ("the migration step", "node 3 of the graph"). Empty means the
    /// whole artifact, which is the common case.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub focus: String,
    /// The item's PR stack at launch, base → tip, when stacking is on — the
    /// kickoff's `Stack:` field. Empty means no stack.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stack: Vec<String>,
    /// How much of the explanation tree an explain round writes up front.
    /// Read only by explainers; every other round ignores it.
    #[serde(default)]
    pub detail: ExplainDetail,
    /// Size of the change a diff-judging round (`ReviewTarget::is_sized`)
    /// reads, measured at launch — the kickoff's `Size:` field. `None` when
    /// sizing is off, the target judges no diff, or measuring failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<ReviewSize>,
    /// The team preset this round's reviewer leads (`docs/teams.md`), when
    /// it runs as a team. Empty = one reviewer.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub team: String,
    /// Changed lines (additions + deletions) and files behind `size`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub size_lines: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub size_files: usize,
    #[serde(default)]
    pub started_at: i64,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// An explainer round clash launched alongside the item's other agents,
/// recorded in the item's `explainers.json` (clash-only) rather than in
/// `meta.json`: it never parks the item, and an agent's read-modify-write of
/// `meta.json` would silently drop a record kept there.
///
/// Finished is derived, not written: the round appends its
/// `## Review <round> — <target>` entry to `agent-review.md`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowExplainer {
    #[serde(default)]
    pub target: ReviewTarget,
    #[serde(default)]
    pub round: u32,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub started_at: i64,
    /// `meta.iteration` at launch: the explanation describes that iteration's
    /// plan or diff, and is stale once a change round bumps it. 0 on records
    /// written before the field existed.
    #[serde(default)]
    pub iteration: u32,
    /// The node a **dive** explains (`3`, `3.2`, `3.2.1`); empty for the
    /// top-level round. A dive writes only that node's files and appends no
    /// round, so it is finished once its `<node>.json` lands.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub node: String,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Shape of `explainers.json`: at most one record per explainer target and
/// node (a launch replaces that pair's previous record).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplainersFile {
    #[serde(default)]
    pub explainers: Vec<WorkflowExplainer>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Runtime view of one recorded explainer, for the listing DTO.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplainerState {
    pub target: ReviewTarget,
    pub round: u32,
    pub session_id: String,
    pub started_at: i64,
    /// See [`WorkflowExplainer::iteration`].
    pub iteration: u32,
    /// See [`WorkflowExplainer::node`]; empty for the top-level round.
    #[serde(default)]
    pub node: String,
    /// Its round entry is in `agent-review.md` — or, for a dive, its node's
    /// index was written after it launched.
    pub finished: bool,
    /// Not finished and its session is alive (or still within the launch
    /// grace). Set by `application::workflow::apply_session_facts`, like
    /// [`WorkflowItem::agent_alive`].
    pub running: bool,
}

/// Where one pass of a check run stands. See [`RunBatch`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PassState {
    /// Waiting for its turn.
    #[default]
    Queued,
    /// clash recorded the launch and has not seen its round start yet — the
    /// state a crash between the two leaves behind.
    Launching,
    /// Its round is under way (`round` / `session_id` say which).
    Running,
    /// Its round entry landed in `agent-review.md`.
    Done,
    /// The launch failed or the round ended without a report. Pauses the run.
    Failed,
    /// Skipped by the human, or by a stop.
    Skipped,
    #[serde(other)]
    Unknown,
}

impl PassState {
    /// Nothing more will happen to this pass.
    pub fn is_settled(&self) -> bool {
        matches!(
            self,
            Self::Done | Self::Failed | Self::Skipped | Self::Unknown
        )
    }
}

/// One pass of a check run: the arguments of one review/explain round.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunPass {
    /// `plan`/`diff` stand for "the stage's own review" and are derived again
    /// at launch, like every review; the other targets are their own actions.
    #[serde(default)]
    pub target: ReviewTarget,
    #[serde(default)]
    pub depth: ReviewDepth,
    #[serde(default)]
    pub publish: ReviewPublish,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pr_urls: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub focus: String,
    /// An explainer pass's detail; absent means the `workflows.explain_detail`
    /// setting at launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<ExplainDetail>,
    /// A code review's team preset; empty = one reviewer.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub team: String,
    #[serde(default)]
    pub state: PassState,
    /// The round number it runs as — known once it is running.
    #[serde(default)]
    pub round: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub session_id: String,
    /// Epoch ms clash recorded the launch: a round whose `startedAt` is older
    /// belongs to someone else.
    #[serde(default)]
    pub launched_at: i64,
    /// Launch attempts so far; bounds the relaunch-after-crash loop.
    #[serde(default)]
    pub attempts: u32,
    /// Why it failed, in words the strip can show.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Where the run's combined change round stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApplyState {
    /// The judging passes are not all settled yet.
    #[default]
    None,
    /// Findings are waiting to be applied — by clash when `auto` is set,
    /// otherwise by the human.
    Pending,
    /// clash recorded the apply and has not seen `workflow_request_changes`
    /// stamp its keys yet.
    Applying,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunApply {
    #[serde(default)]
    pub state: ApplyState,
    /// The rounds the apply covers, as `"<target>:<round>"`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
    /// clash applies without a click (the run was pre-authorized and every
    /// key's round said `Apply: yes`). False waits for the human.
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub started_at: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

/// A check run in flight: several review/explain rounds over one iteration,
/// then at most one change round for all of them. Stored in the item's
/// clash-only `run.json`, so a restart resumes it — see
/// `application::workflow_run` and `docs/workflows.md` → *Check runs*.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunBatch {
    #[serde(default)]
    pub id: u32,
    /// `meta.iteration` at start: every pass judges this iteration's
    /// artifact, and the run is stale once something else moves it.
    #[serde(default)]
    pub iteration: u32,
    /// The parked stage it started at.
    #[serde(default)]
    pub stage: WorkflowStatus,
    /// `human` | `autopilot`.
    #[serde(default)]
    pub by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interactive: Option<bool>,
    /// Pre-authorizes the combined apply of the rounds that say `Apply: yes`.
    #[serde(default)]
    pub auto_apply: bool,
    /// The agent CLI every pass runs on; empty = the item's own rule.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// In launch order (see `application::workflow_run::pass_rank`).
    #[serde(default)]
    pub passes: Vec<RunPass>,
    #[serde(default)]
    pub apply: RunApply,
    /// Stop after the judging pass under way: the rest are skipped.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopping: bool,
    /// A pass failed: nothing more launches until it is retried or skipped.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// A finished run, kept for the record.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRecord {
    #[serde(default)]
    pub id: u32,
    #[serde(default)]
    pub iteration: u32,
    #[serde(default)]
    pub by: String,
    /// One `"<target>:<round>"` or `"<target>:<state>"` per pass.
    #[serde(default)]
    pub passes: Vec<String>,
    /// Why it closed, in one phrase.
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub closed_at: i64,
}

/// Shape of `run.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<RunBatch>,
    /// Steps autopilot started since a human last acted on the item.
    #[serde(default)]
    pub autopilot_steps: u32,
    #[serde(default)]
    pub next_id: u32,
    /// Newest last, capped.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<RunRecord>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// PR block inside a workflow item's `meta.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowPr {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub number: u64,
    #[serde(default)]
    pub draft: bool,
    /// Forge state as reported by `gh`: "OPEN" | "MERGED" | "CLOSED", or ""
    /// when never checked (e.g. manually attached URL without gh available).
    #[serde(default)]
    pub state: String,
    /// Epoch ms of the last successful `gh pr view` refresh (poll throttle).
    #[serde(default)]
    pub last_checked_at: i64,
    /// Review-comment threads on the PR nobody has replied to, as of the last
    /// refresh. `None` until first fetched (gh unavailable, pre-existing
    /// items) — the GUI shows the count on its "Answer PR comments" action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unanswered_comments: Option<u64>,
    /// Branch the PR proposes, as of the last refresh. With `base_ref`, what
    /// orders an item's PRs into a stack (`application::pr_stack`). Empty
    /// until first fetched.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub head_ref: String,
    /// Branch the PR targets, as of the last refresh.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub base_ref: String,
    /// CI / mergeability / review state as of the last refresh.
    #[serde(
        default,
        skip_serializing_if = "crate::domain::forge::ChangeHealth::is_empty"
    )]
    pub health: crate::domain::forge::ChangeHealth,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// How a PR is named: `owner/repo` and `repo#42`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrName {
    pub repo: String,
    pub label: String,
}

/// One layer of an item's PR stack: a PR whose base branch is the previous
/// layer's head. Derived on listing, never stored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackLayer {
    pub url: String,
    pub head_ref: String,
    pub base_ref: String,
}

/// An item's PRs ordered into a GitHub stack, base → tip. Layer `i`'s parent
/// is layer `i - 1`; the first layer targets the trunk. See
/// `docs/workflows.md` → *PR stacks*.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrStack {
    pub layers: Vec<StackLayer>,
}

/// One wave of a multi-wave item, as the planner declared it in
/// `waves.json`. A wave is a slice of the plan that is implemented and
/// approved on its own, in dependency order. Agent-owned (plan phases).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Wave {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    /// Waves that must be approved before this one may start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    /// Repo-relative paths (a directory, a file, or a `dir/**` glob) the wave
    /// will touch. Two waves run together only when theirs are disjoint, so
    /// an empty list never runs alongside anything.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub areas: Vec<String>,
    /// Ticket keys the wave delivers (`TT-15360`). A PR whose branch names a
    /// ticket of exactly one wave belongs to that wave.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tickets: Vec<String>,
    /// PR URLs the wave delivers — the explicit answer, which wins over the
    /// ticket match. The executor appends the PRs it opens for the wave.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prs: Vec<String>,
}

/// `waves.json`: the item's waves, in the planner's order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WavePlan {
    #[serde(default)]
    pub waves: Vec<Wave>,
}

/// Where the item's waves stand. Clash-only: the executor never writes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaveProgress {
    /// Waves the human approved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub done: Vec<String>,
    /// The waves of the current (or latest) implementation round.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope: Vec<String>,
    /// The commit each wave started from — what scopes its review to its own
    /// changes.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub starts: std::collections::BTreeMap<String, String>,
    /// The commit each wave was signed off at. With `starts`, the range a
    /// signed-off wave's changes cover — sealed: later executor rounds are
    /// told to leave it alone (`application::waves::executor_clause`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub ends: std::collections::BTreeMap<String, String>,
    /// When each wave was signed off, in epoch millis.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub signed_off: std::collections::BTreeMap<String, i64>,
    /// Per wave, the commit each repository's wave branch stood at when the
    /// wave was signed off (`repo name → sha`): what a wave spread over
    /// several repositories actually sealed.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub repo_ends: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
}

impl WaveProgress {
    pub fn is_empty(&self) -> bool {
        self.done.is_empty()
            && self.scope.is_empty()
            && self.starts.is_empty()
            && self.ends.is_empty()
            && self.signed_off.is_empty()
            && self.repo_ends.is_empty()
    }
}

/// Where one wave stands, derived from `waves.json`, [`WaveProgress`] and
/// the item's status. Never stored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WaveState {
    /// A dependency is not approved yet.
    #[default]
    Blocked,
    /// Every dependency is approved; it may start.
    Ready,
    /// In the round an agent is implementing now (or that is queued).
    Active,
    /// Implemented, waiting for the human's approval.
    Review,
    /// Approved.
    Done,
}

/// One wave on the item's board. Computed by the GUI layer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaveView {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub depends_on: Vec<String>,
    pub areas: Vec<String>,
    pub state: WaveState,
    /// The dependencies not approved yet.
    pub blocked_by: Vec<String>,
    /// Dependency depth: 0 for a wave with no dependencies. Waves of one
    /// level are the ones that *may* run side by side.
    pub level: u32,
    /// The other waves this one may run alongside: no dependency path between
    /// them and disjoint areas.
    pub compatible_with: Vec<String>,
    /// The commit it started from, once it has.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub start: String,
    /// The commit it was signed off at, once it has been.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub end: String,
    /// When it was signed off (epoch millis), 0 before.
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub signed_off_at: i64,
    pub tickets: Vec<String>,
    /// Each ticket's URL, from the configured trackers. Filled by the GUI
    /// layer; a key with no tracker has none.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub ticket_urls: std::collections::BTreeMap<String, String>,
    /// The item's PRs that belong to this wave (see `application::waves`).
    pub prs: Vec<String>,
}

/// The item's waves as the GUI shows them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaveBoard {
    pub waves: Vec<WaveView>,
    /// Why `waves.json` could not be used (unreadable, a duplicate id, an
    /// unknown dependency, a cycle). Nothing starts while it is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    /// The item's PRs no wave claims.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unassigned_prs: Vec<String>,
}

/// One repository a workspace item touches: its main checkout, the
/// item's worktrees and local branches in it. Derived, never stored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRepo {
    /// The checkout's folder name under the workspace.
    pub name: String,
    /// Absolute path of the main checkout.
    pub path: String,
    /// `owner/repo` of its origin remote, when it is a GitHub URL.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub worktrees: Vec<RepoWorktree>,
    /// The item's local branches in this repository.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<String>,
}

/// A worktree of one of the item's branches.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoWorktree {
    pub path: String,
    pub branch: String,
}

/// Persisted shape of a workflow item's `meta.json`. Lenient serde like
/// [`crate::domain::entities::Task`]: missing fields default, unknown fields
/// survive round-trips via `extra` (the agent and clash both read-modify-write
/// this file).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowMeta {
    #[serde(default)]
    pub title: String,
    /// Free-form intent from the human: what is being built and why. The
    /// planning agent reads it as the primary source before opening its
    /// requirements discussion; empty means the title is all there is.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// `keeper:<id>` when a keeper proposed the item; clash-only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proposed_by: String,
    #[serde(default)]
    pub status: WorkflowStatus,
    /// Entry mode, fixed at creation. Missing on pre-mode items → `full`.
    #[serde(default)]
    pub mode: WorkflowMode,
    /// Absolute path of the main repo checkout this item works on.
    #[serde(default)]
    pub repo_path: String,
    #[serde(default)]
    pub branch: String,
    /// Ref the diff is taken against (a branch name, e.g. a PR's base).
    /// Empty means "the repo's origin default branch".
    #[serde(default)]
    pub base: String,
    /// Absolute worktree path when the item works in a dedicated worktree.
    #[serde(default)]
    pub worktree: Option<String>,
    /// The human's choice (item Settings tab) to have agents work in
    /// `repo_path` itself and never create a worktree. False (the default)
    /// creates one on the first round that writes code — see
    /// `application::workflow::resolve_work_dir`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub work_in_place: bool,
    /// Last clash session spawned for this item (drives "open agent session"
    /// and the liveness cross-check).
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub pr: Option<WorkflowPr>,
    /// Change requests in *other* repositories that belong to this piece of
    /// work (a backend/frontend/contract split lands as several PRs). Tracked,
    /// refreshed and opened alongside the primary `pr`, but they never drive
    /// the item's status — only the primary does. Each entry's `url` is the
    /// identity; the owning repo is derived from it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_prs: Vec<WorkflowPr>,
    /// The agent review round in flight, or the last one that ran. Absent on
    /// items that were never reviewed by an agent.
    #[serde(default)]
    pub review: Option<WorkflowReview>,
    /// How many agent review rounds have been launched. Bumped only by clash
    /// (never by the agent), like `iteration` — reviews are unbounded, so this
    /// just keeps climbing and numbers the `agent-review.md` sections.
    #[serde(default)]
    pub review_round: u32,
    /// When true, this item's agent sessions carry the bare job name
    /// (`implement`) instead of the title-prefixed default
    /// (`Auth refactor · implement`). Stored as the negative so both serde's
    /// missing-field default and `WorkflowMeta::default()` agree on
    /// "prefixed" — a `default = "true_fn"` field silently reads `false` on
    /// every struct-literal construction. Toggled in the item Settings tab.
    #[serde(default)]
    pub bare_session_names: bool,
    /// Per-item PR-creation skill override (item Settings tab). Empty
    /// inherits the global `workflows.pr_skill` setting; `none` disables the
    /// skill for this item.
    #[serde(default)]
    pub pr_skill: String,
    /// Per-item PR stacking override (item Settings tab): `on` | `off`, empty
    /// inherits the global `workflows.pr_stacking` setting.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pr_stacking: String,
    /// Team preset whose lead runs this item's implement rounds (item
    /// Settings tab); empty runs them solo (`docs/teams.md`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub team: String,
    /// Per-item default for how agent rounds run (item Settings tab):
    /// `""`/`ask` (the skill asks in-session), `interactive`, or
    /// `autonomous`. Pre-fills the review composer and applies to executor
    /// launches that offer no interaction choice of their own.
    #[serde(default)]
    pub interaction_default: String,
    /// The agent CLI this item last launched on (`claude` | `omp`) — what a
    /// relaunch or an auto-applied round runs on when the setting is `ask`,
    /// and what the picker pre-selects. Clash-only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// Per-item agent setting (item Settings tab): `claude` | `omp` | `ask`.
    /// Empty inherits the global `workflows.agent` setting.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent_setting: String,
    /// Ticket this item belongs to (`PROJ-123`), in whichever tracker owns
    /// its prefix. Pre-fills the share dialog's Post-to-ticket prompt and is
    /// remembered after the first post; also editable in the item Settings
    /// tab. Empty means "detect from title/branch". Read under its old name
    /// too, from before trackers other than Jira existed.
    #[serde(
        default,
        alias = "jiraTicket",
        skip_serializing_if = "String::is_empty"
    )]
    pub ticket: String,
    /// The review round whose findings have been handed to the executor, as
    /// `"<target>:<round>"`. Every change round does that — the executor's
    /// contract has it read the latest `agent-review.md` round as input — so
    /// clash records it on request-changes. When it does not match the latest
    /// round, that round is "landed and nothing done with it yet", which is
    /// what stops a review from looking like it evaporated.
    ///
    /// A key rather than a number because round numbers restart per target: 3
    /// plan rounds followed by code round 1 would compare as already applied.
    /// Empty (an older item, or nothing applied yet) reads as *not* applied —
    /// offering the action once more is recoverable; hiding it is not. Never
    /// written by the agent.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub applied_review_key: String,
    /// Every round key a change round has carried, newest last and capped —
    /// [`Self::applied_review_key`] names one round, while a check run's
    /// combined apply carries several. Clash-only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applied_review_keys: Vec<String>,
    /// The executor phase of the round clash launched, or queued: `plan` |
    /// `revise` | `implement` | `pr`. Written on every executor launch and by
    /// request-changes (which queues a round before any launch); clash-only,
    /// like `iteration`.
    ///
    /// It exists because the phase is **not** derivable from the status once
    /// the round is under way: `implementing` is reached from a plan approval
    /// and from a code change round alike, and `changes-requested` says a
    /// round is queued without saying which artifact it is about. Relaunching
    /// a dead agent, or launching the queued round, therefore has to read
    /// what clash decided rather than guess — a code round mis-launched as
    /// `revise` rewrites `plan.md` and hands the item back at `plan-review`,
    /// with the change it was supposed to fix still sitting in its PR.
    ///
    /// Empty on items predating the field: callers fall back to the phase
    /// they used before it existed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub phase: String,
    /// Per review target, the iteration its latest round was launched against
    /// — what lets the GUI tell "the code was reviewed" from "this iteration's
    /// code was reviewed". Clash-only.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub review_marks: std::collections::BTreeMap<String, ReviewMark>,
    /// Wave progress of a multi-wave item (`waves.json`). Clash-only.
    #[serde(default, skip_serializing_if = "WaveProgress::is_empty")]
    pub waves: WaveProgress,
    /// Items (`project/slug`) this one waits on: it starts once each is
    /// `done` (`application::workflow_queue`). Clash-only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    /// How far the item moves without a click: empty (follow
    /// `workflows.assist`), `guided`, `checks` or `auto`
    /// (`application::workflow_queue::Drive`). Clash-only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub drive: String,
    /// The swarm this item was created in (its goal's title). Clash-only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub swarm: String,
    /// Review iteration, starting at 1. Bumped only by clash on
    /// request-changes (never by the agent).
    #[serde(default)]
    pub iteration: u32,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Everything needed to create a workflow item. A struct rather than a long
/// parameter list because the three entry modes contribute different subsets:
/// `full` needs only project/title/repo, `from-plan` adds `plan`, `review-only`
/// adds the already-existing `branch`/`base`/`worktree`/`pr`.
#[derive(Debug, Clone, Default)]
pub struct NewWorkflowItem {
    /// Project directory (first level under the workflows root).
    pub project: String,
    /// Human title; the slug is derived from it.
    pub title: String,
    /// Free-form intent: what is being built and why, in the human's words.
    /// The planning agent reads it before anything else — a title alone
    /// forces the requirements discussion to start from nothing.
    pub description: String,
    /// Absolute path of the repo checkout the item works on.
    pub repo_path: String,
    pub mode: WorkflowMode,
    /// Seed content for `plan.md` (from-plan). Empty leaves the file empty.
    pub plan: String,
    /// Branch under review (review-only). Full-mode items get theirs when the
    /// first agent launch creates the worktree.
    pub branch: String,
    /// Diff base ref; empty means the repo's origin default branch.
    pub base: String,
    /// Pre-materialized checkout for review-only items (the reused or freshly
    /// created worktree holding `branch`).
    pub worktree: Option<String>,
    /// PR being reviewed (review-only, when the source was a PR).
    pub pr: Option<WorkflowPr>,
}

/// One recorded revision of `plan.md`, as stored in the item's
/// `plan-history/` index.
///
/// The plan is versioned **continuously**, not per change round: clash records
/// a revision whenever it sees the file's content differ from the newest one it
/// holds, whoever wrote it — the planning agent's first draft, a revise round,
/// a hand-edit through the Edit button. Tying versions to change rounds lost
/// every plan written between them, which is most of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanRevision {
    /// 1-based revision number and file name (`plan-history/0003.md`). The
    /// identity: iterations repeat and timestamps collide.
    #[serde(default)]
    pub n: u32,
    /// When clash recorded it (epoch ms) — not when it was written, which no
    /// writer tells us.
    #[serde(default)]
    pub saved_at: i64,
    /// The item's iteration at record time, so a revision can be tied back to
    /// the round it belongs to.
    #[serde(default)]
    pub iteration: u32,
    /// FNV-1a of the trimmed content — how "unchanged" is decided.
    #[serde(default)]
    pub hash: String,
    /// Why it was recorded, in one phrase ("first plan", "revision requested
    /// at iteration 2", "changed on disk"). Numbered versions are unreadable
    /// on their own.
    #[serde(default)]
    pub reason: String,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// The `plan-history/index.json` file: every recorded revision, oldest first.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanHistory {
    #[serde(default)]
    pub versions: Vec<PlanRevision>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// One entry of the Plan tab's version switcher — a `PlanRevision` plus what
/// the view needs to label and order it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanVersion {
    /// Revision number (`v3`).
    pub n: u32,
    /// True for the newest revision — the live `plan.md`. Always exactly one,
    /// because clash records the current file before listing.
    pub current: bool,
    /// Line count, so the switcher can show growth without loading the text.
    pub lines: usize,
    /// Epoch ms this revision was recorded.
    pub saved_at: i64,
    /// The item's iteration when it was recorded.
    pub iteration: u32,
    /// Why it was recorded.
    pub reason: String,
}

/// One `## Iteration N` section of `review.md`, parsed at read time — a
/// runtime DTO, never persisted (the file is the source of truth). The
/// Timeline view renders one change-round card per entry: the human's note is
/// *why* that round happened, which the flat history list never showed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewIterationNote {
    /// Iteration number from the `## Iteration <n>` heading.
    pub iteration: u32,
    /// Heading tail after the number — normally the `YYYY-MM-DD HH:MM` stamp
    /// clash wrote.
    pub heading: String,
    /// The human's change-request note, verbatim markdown (open-annotations
    /// digest excluded).
    pub note: String,
    /// The `### Open annotations` digest lines, bullets stripped.
    pub annotations: Vec<String>,
}

/// The latest round of `agent-review.md`, parsed at list time — a runtime DTO,
/// never persisted (the file is the source of truth). What the GUI needs to
/// answer "what did the last review round conclude, and did it publish
/// anything?" without the user opening the whole report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentReviewSummary {
    /// Round number from the `## Review <n>` heading. Counted **per target**,
    /// so plan reviews and code reviews each start at 1 — the number of plan
    /// rounds an item went through says nothing about how many times its code
    /// has been reviewed, and one shared counter made the first code review of
    /// a well-planned item read as "round 7".
    ///
    /// Consequence: the number alone is not an identity. `(target, round)` is.
    pub round: u32,
    /// `plan` | `diff` | `structure`, read from the heading — the round's
    /// number is only meaningful alongside it.
    #[serde(default)]
    pub target: String,
    /// Heading tail after the round number, e.g. `diff · deep · 2026-08-04 17:27`.
    pub heading: String,
    /// The `**Verdict:**` paragraph, whitespace-collapsed to one line.
    pub verdict: String,
    /// The `### Published` bullet lines; empty when the round declared nothing.
    pub published: Vec<String>,
    /// The round's own call on whether its findings should be applied to the
    /// artifact now (`**Apply:** yes|no`). `None` when the round declared
    /// nothing — every round before this contract existed, and any round whose
    /// report is malformed. It is a *recommendation*: applying is still a
    /// change round clash runs, never something the reviewer did itself.
    #[serde(default)]
    pub apply: Option<bool>,
    /// The one-line reason the round gave for that call. Shown next to the
    /// action, because "the reviewer says apply this" is only useful with the
    /// because.
    #[serde(default)]
    pub apply_reason: String,
    /// The round's recommended next step (`**Next:** <action> — <reason>`),
    /// one of [`crate::application::workflow::NEXT_ACTIONS`]; empty when the
    /// round declared none or an unknown one. Input to the GUI's next-step
    /// recommender, never acted on by itself.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub next: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub next_reason: String,
}

/// The executor's `handoff.md`, parsed at list time — a runtime DTO; the file
/// is the source of truth and the GUI renders it whole.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffSummary {
    /// The `# Hand-off — …` heading tail, e.g. `implement · iteration 2`.
    pub heading: String,
    /// Same vocabulary and parse as [`AgentReviewSummary::next`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub next: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub next_reason: String,
}

/// Where a decision the executor asked for stands. `Unknown` keeps a newer
/// clash's value loadable; it counts as neither open nor answered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionStatus {
    #[default]
    Open,
    Answered,
    Dropped,
    #[serde(other)]
    Unknown,
}

/// One offered option of a decision: `a) keep the flag` → key `a`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionOption {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub text: String,
}

/// A decision from the executor's hand-off, as clash keeps it across rounds.
/// Contract: `docs/workflows.md` → *Decisions*.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionRecord {
    /// `D<n>`, stable across rounds.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub options: Vec<DecisionOption>,
    /// An option key, or the agent's words when it named none.
    #[serde(default)]
    pub recommended: String,
    #[serde(default)]
    pub first_seen_iteration: u32,
    #[serde(default)]
    pub status: DecisionStatus,
    #[serde(default)]
    pub answer: String,
    #[serde(default)]
    pub answered_at: i64,
    /// The iteration whose round was handed the answer (kickoff or change
    /// request); 0 = not handed to any round yet.
    #[serde(default)]
    pub delivered_iteration: u32,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Shape of `decisions.json` (clash-only, in the item dir).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionsFile {
    #[serde(default)]
    pub decisions: Vec<DecisionRecord>,
    /// Hash of the `handoff.md` last merged: only a new hand-off is merged.
    #[serde(default)]
    pub handoff_hash: String,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Which iteration a review round on one target was launched against, and the
/// number it carries. Clash-only, stamped by every review launch into
/// `meta.reviewMarks[<target>]`; the round counts as done once that target's
/// tally reaches `round`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewMark {
    #[serde(default)]
    pub iteration: u32,
    #[serde(default)]
    pub round: u32,
}

/// Which waves the item's current `explain-diff` or `drift` document was
/// written for, recorded by clash beside it (`<stem>.scope.json`) when the
/// round is launched. `whole` marks the final round over every wave.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocScope {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waves: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole: bool,
    /// When the round was launched (epoch ms): a document older than this
    /// was written by an earlier round.
    #[serde(default)]
    pub started_at: i64,
}

/// What signing a wave off would seal in one repository: its wave branch
/// (or the item branch, for a wave started there) and how it stands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoSeal {
    pub repo: String,
    pub branch: String,
    /// The branch's head commit.
    pub head: String,
    /// Commits on the branch that no remote has.
    #[serde(default)]
    pub unpushed: u64,
    /// Uncommitted paths in the worktree that has the branch checked out.
    #[serde(default)]
    pub dirty: u64,
    /// Commits since the wave started, when that is knowable (a wave started
    /// on the item branch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_start: Option<u64>,
}

/// What signing one wave off would seal, across the item's repositories.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaveSeal {
    pub wave: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<RepoSeal>,
}

/// The documents frozen for one signed-off wave (`waves/<id>/`).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaveDocs {
    #[serde(default)]
    pub diff: ExplainForms,
    #[serde(default)]
    pub drift: ExplainForms,
}

/// Which forms one explanation exists in. Both may be present: the markdown
/// document is read top to bottom, the HTML page is the diagram you take in at
/// a glance, and neither is a substitute for the other.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplainForms {
    /// `explain-<target>.md` (or the legacy single-file name) has content.
    #[serde(default)]
    pub md: bool,
    /// `explain-<target>.html` has content.
    #[serde(default)]
    pub html: bool,
}

impl ExplainForms {
    /// Anything to show at all.
    pub fn any(&self) -> bool {
        self.md || self.html
    }
}

/// What one explanation level was drawn from: the plan iteration and, for a
/// change, the head commit. A level drawn from a different basis than its
/// parent describes something else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplainBasis {
    #[serde(default)]
    pub iteration: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub head: String,
}

/// One part of an explanation level, as its agent wrote it in the level's
/// `.json` index.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplainNode {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub summary: String,
    /// Where a reader's attention pays — not a grade.
    #[serde(default)]
    pub critical: bool,
    /// Why it is critical, in one line.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(default)]
    pub is_new: bool,
    /// Nothing below this part is worth a level of its own.
    #[serde(default)]
    pub leaf: bool,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// One relationship between two parts of a level.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplainEdge {
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

/// A second drawing of one level from another angle — a request's flow, a
/// lifecycle, a schema — written beside the level's main page as
/// `<level>.<id>.html`. Catalogue and when each pays: `skills/clash-explain`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplainView {
    #[serde(default)]
    pub id: String,
    /// `flow`, `state`, `data`, `before-after`, `rollout`, `dependency`, …
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    /// The question this view answers that the main page cannot.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

/// Shape of a level's `.json` index — the overview's `explain-<target>.json`
/// or a node's `explain-<target>/<id>.json`. Lenient like every agent-written
/// file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplainIndex {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub basis: ExplainBasis,
    #[serde(default)]
    pub nodes: Vec<ExplainNode>,
    #[serde(default)]
    pub edges: Vec<ExplainEdge>,
    #[serde(default)]
    pub views: Vec<ExplainView>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// A part of a level as the GUI shows it: what the agent wrote plus what is
/// derived from the files on disk.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplainNodeView {
    #[serde(flatten)]
    pub node: ExplainNode,
    /// Its own level exists.
    pub expanded: bool,
    /// A level can be written for it: a well-formed id within the depth cap,
    /// not a leaf.
    pub diveable: bool,
    /// Its level exists but was drawn before this one, or from another basis.
    pub stale: bool,
}

/// One level of an explanation tree. `node` is empty for the overview.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplainLevel {
    pub node: String,
    pub title: String,
    pub basis: ExplainBasis,
    /// Epoch ms the level's index was written.
    pub written_at: i64,
    pub md: bool,
    pub html: bool,
    /// Drawn before its parent level, from another basis, or for a part its
    /// parent no longer has.
    pub stale: bool,
    pub nodes: Vec<ExplainNodeView>,
    pub edges: Vec<ExplainEdge>,
    /// The extra views whose page exists, in the index's order.
    pub views: Vec<ExplainView>,
}

/// A workflow item as listed to the frontends — a runtime DTO like
/// [`crate::domain::entities::ScratchNote`]: `project`/`slug` are computed
/// from the directory layout (the path *is* the identity, never trusted from
/// `meta.json`), the summary fields are derived from sibling files at load
/// time.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowItem {
    /// Project directory name (first level under the workflows root).
    pub project: String,
    /// Item directory name — with `project`, the stable identifier.
    pub slug: String,
    /// Absolute path of the item directory on disk.
    pub path: String,
    pub meta: WorkflowMeta,
    pub has_plan: bool,
    pub has_review: bool,
    /// True once `agent-review.md` holds at least one review round.
    pub has_agent_review: bool,
    /// Which forms of the **diff** explanation exist (`explain-diff.md` /
    /// `.html`) — gates the GUI's "Changes explained" tab and decides whether
    /// it opens on the picture or the prose.
    #[serde(default)]
    pub diff_explain: ExplainForms,
    /// The same for the **plan** explanation (`explain-plan.md` / `.html`).
    /// Two artifacts, explained separately: what the work is going to do is a
    /// different document from what it did, and both are worth keeping.
    #[serde(default)]
    pub plan_explain: ExplainForms,
    /// Which forms of the **drift report** exist (`drift.md` / `drift.html`) —
    /// gates the GUI's "Plan vs changes" tab, exactly like the two
    /// explanations gate theirs. Written by a `drift` review round, which
    /// unlike an explainer also leaves findings behind.
    #[serde(default)]
    pub drift_report: ExplainForms,
    /// Count of annotations with status `open` (0 for terminal items, whose
    /// annotations are not read during listing).
    pub open_annotations: usize,
    /// Snapshotted iterations found under `history/`, sorted ascending.
    pub history_iterations: Vec<u32>,
    /// False when `meta.session_id` points at a session that is no longer
    /// alive while the item claims an agent is working (planning /
    /// implementing). Set by `application::workflow::apply_session_facts`.
    pub agent_alive: bool,
    /// The dead agent is still a listed (stopped) session, so opening it
    /// resumes its conversation instead of a relaunch starting over.
    #[serde(default)]
    pub agent_resumable: bool,
    /// Recorded session id (agent, explainers, check-run passes) → the id its
    /// session is listed under now, for each one that moved: a `/clear`, a
    /// resume fork or a restart re-keys the row. Set by
    /// `application::workflow::apply_session_facts`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub session_rows: std::collections::BTreeMap<String, String>,
    /// Latest *judging* round parsed from `agent-review.md`, when one exists
    /// — explanation rounds are skipped, since they land whenever they finish.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_agent_review: Option<AgentReviewSummary>,
    /// How many rounds each target has had, from the same parse — the GUI
    /// labels the next round with it ("Code review 1" on an item with three
    /// plan rounds behind it). A `BTreeMap` so the JSON is stable.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub review_rounds: std::collections::BTreeMap<String, u32>,
    /// Per judging target, the latest unbroken run of rounds that asked to be
    /// applied ([`crate::application::workflow::review_streaks`]) — what lets
    /// the next-step recommender stop a review → fix loop.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub review_streaks: std::collections::BTreeMap<String, u32>,
    /// The explainer rounds recorded in `explainers.json`, one per target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub explainers: Vec<ExplainerState>,
    /// The executor's latest `handoff.md`, when it wrote one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<HandoffSummary>,
    /// Every decision in `decisions.json`, synced from the latest hand-off
    /// at list time (`application::decisions`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<DecisionRecord>,
    /// The check run in flight, from `run.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunBatch>,
    /// `run.json`'s autopilot step count.
    #[serde(default)]
    pub autopilot_steps: u32,
    /// Effective PR stacking (item override over the global setting, off on
    /// a non-GitHub forge). Computed by the GUI layer.
    #[serde(default)]
    pub pr_stacking: bool,
    /// The item's PRs ordered into a stack, when stacking is on and they form
    /// one. Computed by the GUI layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_stack: Option<PrStack>,
    /// Why the item's PRs could not be ordered (a fork, a cycle, a missing
    /// layer), when stacking is on. Computed by the GUI layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_stack_issue: Option<String>,
    /// The item's waves, when its plan declares some (`waves.json`).
    /// Computed by the GUI layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waves: Option<WaveBoard>,
    /// The repositories a workspace item's work touches (its home is a
    /// folder of repositories, not one), found from the item's branches and
    /// PRs. Empty for an item tied to one repository. Computed by the GUI
    /// layer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<ItemRepo>,
    /// What the current `explain-diff` / `drift` documents cover, by stem.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub doc_scopes: std::collections::BTreeMap<String, DocScope>,
    /// The documents frozen at each wave's sign-off, by wave id.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub wave_docs: std::collections::BTreeMap<String, WaveDocs>,
    /// When this process last asked the forge about the item's PRs (epoch
    /// ms; 0 = not yet). A PR record's own `lastCheckedAt` moves only when
    /// its state changed, so it cannot answer "how fresh is this".
    /// Computed by the GUI layer.
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub pr_checked_at: i64,
    /// Why a PR could not be refreshed on the last check, by URL. Computed
    /// by the GUI layer.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub pr_errors: std::collections::BTreeMap<String, String>,
    /// Each PR's names, by URL (`application::workflow::pr_names`). Computed
    /// by the GUI layer.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub pr_names: std::collections::BTreeMap<String, PrName>,
    /// What Jev advises on this item, from its cache (`jev.json`), when Jev
    /// is on and has answered for the item as it stands now. Computed by the
    /// GUI layer (`application::jev::advice`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jev: Option<JevAdvice>,
    /// `meta.team` names a team preset that no longer exists: its rounds
    /// run solo. Computed by the GUI layer.
    #[serde(default)]
    pub team_missing: bool,
    /// The items in `meta.after` that are not done yet. Computed by the GUI
    /// layer (`application::workflow_queue::fill_waiting`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting_on: Vec<Prerequisite>,
    /// The cards its agent's own task board holds for it (`TaskBoard`).
    /// Computed by the GUI layer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub board: Vec<BoardCard>,
}

/// One card on an agent's own task board, as that agent reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardCard {
    pub id: String,
    pub title: String,
    /// The board's own word (`ready`, `running`, `done`…).
    pub status: String,
    pub assignee: String,
}

/// One item another item waits on, as it stands now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prerequisite {
    /// `project/slug`.
    pub key: String,
    pub title: String,
    /// `open` (still under way), `abandoned` or `missing` (no such item).
    pub state: String,
}

// ── Jev ─────────────────────────────────────────────────────────────────
// TypeSafe's decision model (`application::jev`, `docs/workflows.md` → Jev).

/// One answer, as Jev returned it: a yes/no probability (`noul`), a pick
/// among labels (`choice` + `probabilities`) or a graded level (`score`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct JevAnswer {
    /// `noul` | `choice` | `score` | `refusal`.
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub noul: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub probabilities: std::collections::BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
}

/// One cached answer: what it was asked about (`fingerprint`), when, by
/// which model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct JevEntry {
    pub fingerprint: String,
    pub at: i64,
    pub model: String,
    pub answer: JevAnswer,
}

/// Shape of `jev.json` (clash-only, in the item dir): answers by question key.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct JevCache {
    pub entries: std::collections::BTreeMap<String, JevEntry>,
}

/// A pick Jev made with at least the configured confidence.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct JevPick {
    pub label: String,
    pub p: f64,
}

/// What Jev advises on an item, already thresholded: every field is empty
/// when Jev was not confident enough, so a reader never weighs raw scores.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct JevAdvice {
    /// The next step, in the `**Next:**` vocabulary.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<JevPick>,
    /// P(worth a change round) for each scored review round, by round key.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub apply: std::collections::BTreeMap<String, f64>,
    /// Round keys Jev is confident are not worth a change round: their
    /// automatic apply is held for a human.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub vetoed: Vec<String>,
    /// The option Jev picks for each open decision, by decision id.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub decisions: std::collections::BTreeMap<String, JevPick>,
    /// The change's risk, 0 (trivial) to 2 (risky), when scored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub risk: Option<f64>,
    /// The risk is high enough that a code review should run deep.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub deep: bool,
    /// The confidence a pick needs, as configured.
    pub threshold: f64,
    /// Display only, never acted on: every next step Jev weighed, likeliest
    /// first, below the threshold included.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub next_spread: Vec<JevPick>,
    /// Display only: the option each open decision leans to, however sure.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub leanings: std::collections::BTreeMap<String, JevPick>,
    /// Epoch millis of the newest answer shown.
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub asked_at: i64,
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

/// Resolution state of a diff annotation.
///
/// `Parked` is "kept but not sent": the human wrote it, chose not to include
/// it in a change round yet, and can reopen it later. The agent contract is
/// untouched by parking — agents act on `open` annotations only, so a parked
/// one is invisible to them without any skill change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationStatus {
    #[default]
    Open,
    Addressed,
    Wontfix,
    Parked,
    #[serde(other)]
    Unknown,
}

/// Which side of a unified diff a line-level annotation anchors to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffSide {
    Old,
    #[default]
    New,
}

/// How sure a reviewer is that a finding is real, graded by the evidence
/// behind it and orthogonal to its severity. Contract: `docs/workflows.md` →
/// *Finding confidence*.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingConfidence {
    /// Verified against the code: the exact path read, traced or run.
    High,
    /// Strong evidence with one link not verified.
    Medium,
    /// Plausible and unverified — worth a look before acting on it.
    Low,
    /// A value clash does not know; kept so the finding still loads.
    Unknown,
}

impl FindingConfidence {
    /// Case-insensitive; anything unrecognized is `Unknown`, never an error.
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "high" => Self::High,
            "medium" | "med" => Self::Medium,
            "low" => Self::Low,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
            Self::Unknown => "unknown",
        }
    }
}

/// `confidence` is agent-written: a non-string must cost the field, not the
/// whole `annotations.json`.
fn lenient_confidence<'de, D>(d: D) -> Result<Option<FindingConfidence>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) if s.trim().is_empty() => None,
        serde_json::Value::String(s) => Some(FindingConfidence::parse(&s)),
        _ => Some(FindingConfidence::Unknown),
    })
}

/// `side` is agent-written too, and GitHub's own spelling is LEFT/RIGHT:
/// anything that is not the old side anchors to the new one.
fn lenient_side<'de, D>(d: D) -> Result<DiffSide, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s)
            if matches!(s.trim().to_ascii_lowercase().as_str(), "old" | "left") =>
        {
            DiffSide::Old
        }
        _ => DiffSide::New,
    })
}

/// A line number as a number or a numeric string; anything else is 0, which
/// anchors nowhere and lands the comment in the orphan tray.
fn lenient_line<'de, D>(d: D) -> Result<u32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Number(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        serde_json::Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .unwrap_or(0))
}

/// Same leniency for the agent-written basis line.
fn lenient_string<'de, D>(d: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s,
        other => other.to_string(),
    })
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// A reply on an annotation thread.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationReply {
    /// "user" | "agent".
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub created_at: i64,
}

/// A line-level diff comment, persisted in a workflow item's
/// `annotations.json`. Anchored by `file + side + line` at creation time and
/// re-anchored by `line_content_hash` when the diff drifts across iterations.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Annotation {
    #[serde(default)]
    pub id: String,
    /// Path relative to the repo root, as it appears in the diff.
    #[serde(default)]
    pub file: String,
    #[serde(default, deserialize_with = "lenient_side")]
    pub side: DiffSide,
    /// Line number on `side` at anchor time.
    #[serde(default, deserialize_with = "lenient_line")]
    pub line: u32,
    /// `@@ -a,b +c,d @@ ctx` header of the hunk the line lived in at anchor
    /// time (display context for orphaned annotations).
    #[serde(default)]
    pub hunk_header: String,
    /// Raw text of the anchored line (display context; hash input).
    #[serde(default)]
    pub line_content: String,
    /// FNV-1a hash (hex) of the trimmed line text — computed by the backend
    /// on save; the re-anchoring key when line numbers drift.
    #[serde(default)]
    pub line_content_hash: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub status: AnnotationStatus,
    /// "user" | "agent".
    #[serde(default)]
    pub author: String,
    /// A reviewer's confidence in the finding; absent on human comments and
    /// on findings written before the field existed.
    #[serde(
        default,
        deserialize_with = "lenient_confidence",
        skip_serializing_if = "Option::is_none"
    )]
    pub confidence: Option<FindingConfidence>,
    /// One line naming the evidence behind `confidence`.
    #[serde(
        default,
        deserialize_with = "lenient_string",
        skip_serializing_if = "String::is_empty"
    )]
    pub confidence_basis: String,
    /// Iteration the annotation was written against.
    #[serde(default)]
    pub iteration: u32,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub replies: Vec<AnnotationReply>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// On-disk wrapper for `annotations.json` (room for future top-level fields
/// without breaking the array shape).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AnnotationsFile {
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
}

impl AnnotationsFile {
    /// Parse `annotations.json`: the canonical `{"annotations": [...]}`, or a
    /// bare array of annotations — the shape an agent writes when it leaves the
    /// wrapper off. That is the same data, so refusing it would wedge the item
    /// (no Apply, no Diff view, zero open comments) over a missing pair of
    /// braces; the next write restores the canonical shape. Anything else is
    /// still an error, so a blind save never overwrites review data.
    pub fn parse(raw: &str) -> serde_json::Result<Self> {
        match serde_json::from_str::<serde_json::Value>(raw)? {
            serde_json::Value::Array(items) => Ok(Self {
                annotations: serde_json::from_value(serde_json::Value::Array(items))?,
                ..Self::default()
            }),
            other => serde_json::from_value(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ReviewTarget::ALL` must hold every variant. The `match` is what
    /// enforces it: adding a variant without listing it fails to compile here,
    /// so the exhaustive consumers (every engine resolves to an installed
    /// skill; every target has a round label) cannot silently skip it.
    #[test]
    fn all_targets_are_listed() {
        for t in ReviewTarget::ALL {
            let named = match t {
                ReviewTarget::Plan => ReviewTarget::Plan,
                ReviewTarget::Diff => ReviewTarget::Diff,
                ReviewTarget::ExplainDiff => ReviewTarget::ExplainDiff,
                ReviewTarget::ExplainPlan => ReviewTarget::ExplainPlan,
                ReviewTarget::Drift => ReviewTarget::Drift,
                ReviewTarget::SelfReview => ReviewTarget::SelfReview,
                ReviewTarget::Unknown => ReviewTarget::Unknown,
            };
            assert_eq!(&named, t);
        }
        // Every variant, exactly once, each with a distinct wire value.
        let mut wires: Vec<&str> = ReviewTarget::ALL.iter().map(|t| t.as_str()).collect();
        wires.sort_unstable();
        let n = wires.len();
        wires.dedup();
        assert_eq!(wires.len(), n, "two targets share a wire value");
    }

    /// The drift round judges, so it must be gated and applied as a review —
    /// not as an explainer. Both halves of that matter: `explains()` drives
    /// the "no findings to apply" exemptions (no pending round, no Apply
    /// button, no auto-apply), and the launch gate picks `can_explain` from
    /// it. A drift round wrongly marked as explaining would grade divergences
    /// nobody could ever act on.
    #[test]
    fn drift_is_a_reviewer_that_may_be_asked_for_by_name() {
        assert!(!ReviewTarget::Drift.explains());
        assert!(ReviewTarget::Drift.requestable());
        // It reads both sides of the comparison, so it needs both artifacts —
        // which is what keeps it off `review-only` items (no plan) and off
        // `plan-review` (nothing built).
        assert!(ReviewTarget::Drift.needs_plan());
        assert!(ReviewTarget::Drift.needs_diff());
        assert_eq!(ReviewTarget::Drift.as_str(), "drift");
        // Already canonical: unlike the explainers it never had another name.
        assert_eq!(ReviewTarget::canonical("drift"), "drift");
        // Round-trips through serde, so a `meta.review.target` written by one
        // clash is read by the next.
        let json = serde_json::to_string(&ReviewTarget::Drift).unwrap();
        assert_eq!(json, "\"drift\"");
        assert_eq!(
            serde_json::from_str::<ReviewTarget>(&json).unwrap(),
            ReviewTarget::Drift
        );
    }

    /// The self-review posts a verdict, so it is requestable by name, always
    /// publishes, and needs a built change — but not a plan: review-only
    /// items, which have none, are its most common customer.
    #[test]
    fn self_review_always_publishes_and_needs_no_plan() {
        let t = ReviewTarget::SelfReview;
        assert!(!t.explains());
        assert!(t.requestable());
        assert!(t.publishes());
        assert!(t.needs_diff());
        assert!(!t.needs_plan());
        assert_eq!(t.as_str(), "self-review");
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(json, "\"self-review\"");
        assert_eq!(serde_json::from_str::<ReviewTarget>(&json).unwrap(), t);
        // Nothing else forces a publish: every other round's destination is
        // the human's choice.
        for other in ReviewTarget::ALL.iter().filter(|o| **o != t) {
            assert!(!other.publishes(), "{other} must not force a publish");
        }
    }

    /// `plan` and `diff` stay derived from the launch status. A launcher that
    /// could name them would be able to start a plan review at diff-review,
    /// which has nothing to read.
    #[test]
    fn plan_and_diff_are_never_requestable_by_name() {
        assert!(!ReviewTarget::Plan.requestable());
        assert!(!ReviewTarget::Diff.requestable());
        assert!(!ReviewTarget::Unknown.requestable());
    }

    #[test]
    fn move_targets_offer_every_stage_suggested_first() {
        use WorkflowStatus::*;
        let full = Done.move_targets(WorkflowMode::Full, "", None);
        // The rewind stages lead, the rest follow in pipeline order.
        assert_eq!(
            full,
            vec![
                PrReady,
                PrDraft,
                DiffReview,
                PlanReview,
                Draft,
                Planning,
                ChangesRequested,
                Implementing,
                Abandoned
            ]
        );
        assert!(!full.contains(&Done) && !full.contains(&Reviewing));
        // While an agent works, where its round hands back comes first.
        let working = Implementing.move_targets(WorkflowMode::Full, "implement", None);
        assert_eq!(working[0], DiffReview);
        assert!(working.contains(&Done) && !working.contains(&Implementing));
        // A review-only item has no plan stage to go to.
        let ro = PrReady.move_targets(WorkflowMode::ReviewOnly, "", None);
        assert!(!ro
            .iter()
            .any(|s| matches!(s, Draft | Planning | PlanReview)));
        assert!(ro.contains(&Done));
    }

    #[test]
    fn rewind_targets_offer_the_parked_stages_behind_you() {
        use WorkflowStatus::*;
        // Nearest first: the common move is one stage back.
        assert_eq!(
            PrReady.rewind_targets(WorkflowMode::Full),
            vec![PrDraft, DiffReview, PlanReview, Draft]
        );
        assert_eq!(
            DiffReview.rewind_targets(WorkflowMode::Full),
            vec![PlanReview, Draft]
        );
        // A finished item may go back anywhere — reopening three stages up is
        // exactly what "go back at any point" means.
        assert_eq!(
            Done.rewind_targets(WorkflowMode::Full),
            vec![PrReady, PrDraft, DiffReview, PlanReview, Draft]
        );
        assert_eq!(
            Abandoned.rewind_targets(WorkflowMode::Full),
            Done.rewind_targets(WorkflowMode::Full)
        );
        // The first stage of each mode has nothing behind it.
        assert!(Draft.rewind_targets(WorkflowMode::Full).is_empty());
        assert!(PlanReview.rewind_targets(WorkflowMode::FromPlan).is_empty());
        assert!(DiffReview
            .rewind_targets(WorkflowMode::ReviewOnly)
            .is_empty());
        // Mode filters: no `draft` without a planning agent, no plan stages at
        // all in review-only.
        assert_eq!(
            DiffReview.rewind_targets(WorkflowMode::FromPlan),
            vec![PlanReview]
        );
        assert_eq!(
            PrDraft.rewind_targets(WorkflowMode::ReviewOnly),
            vec![DiffReview]
        );
        // A queued change round anchors where its fix is heading.
        assert_eq!(
            ChangesRequested.rewind_targets(WorkflowMode::Full),
            vec![PlanReview, Draft]
        );
    }

    #[test]
    fn nothing_rewinds_while_an_agent_is_working() {
        // Sending an item to a parked stage under an agent's feet would take
        // the files out from under it; the GUI offers End round / relaunch.
        for st in [
            WorkflowStatus::Planning,
            WorkflowStatus::Implementing,
            WorkflowStatus::Reviewing,
            WorkflowStatus::Unknown,
        ] {
            assert!(st.rewind_targets(WorkflowMode::Full).is_empty(), "{st}");
        }
    }

    #[test]
    fn a_stopped_agent_lets_the_item_go_forward_or_back() {
        use WorkflowStatus::*;
        let full = WorkflowMode::Full;
        // Forward to the stage the round hands back to, then everything behind.
        assert_eq!(
            Planning.stop_targets(full, "plan", None),
            vec![PlanReview, Draft]
        );
        assert_eq!(
            Implementing.stop_targets(full, "implement", None),
            vec![DiffReview, PlanReview, Draft]
        );
        assert_eq!(
            Implementing.stop_targets(full, "revise", None),
            vec![PlanReview, Draft]
        );
        assert_eq!(
            Reviewing.stop_targets(full, "", Some(PrDraft)),
            vec![PrDraft, DiffReview, PlanReview, Draft]
        );
        // A review with no usable return falls back to code review.
        assert_eq!(
            Reviewing.stop_targets(WorkflowMode::ReviewOnly, "", None),
            vec![DiffReview]
        );
        // No plan stages without a plan phase, even for a revise round.
        assert_eq!(
            Implementing.stop_targets(WorkflowMode::ReviewOnly, "revise", None),
            vec![DiffReview]
        );
        // Parked stages have nothing to stop.
        for st in [
            Draft,
            PlanReview,
            DiffReview,
            PrDraft,
            ChangesRequested,
            Done,
        ] {
            assert!(st.stop_targets(full, "", None).is_empty(), "{st}");
        }
    }

    #[test]
    fn no_rewind_target_is_a_working_or_terminal_stage() {
        // The list is what a human may move an item *to*: an agent-owned
        // stage would claim an agent that does not exist, and `done` is an
        // approval rather than a move backwards.
        for st in [
            WorkflowStatus::PlanReview,
            WorkflowStatus::DiffReview,
            WorkflowStatus::PrDraft,
            WorkflowStatus::PrReady,
            WorkflowStatus::Done,
            WorkflowStatus::Abandoned,
            WorkflowStatus::ChangesRequested,
        ] {
            for mode in [
                WorkflowMode::Full,
                WorkflowMode::FromPlan,
                WorkflowMode::ReviewOnly,
            ] {
                for t in st.rewind_targets(mode) {
                    assert!(!t.is_working(), "{st} → {t}");
                    assert!(!t.is_terminal(), "{st} → {t}");
                    assert_ne!(t, st, "{st} → itself");
                }
            }
        }
    }
    /// An explainer runs alongside other agents; only its artifact being
    /// rewritten under it (or not existing yet) stops it.
    #[test]
    fn explaining_runs_alongside_every_agent_that_leaves_its_artifact_alone() {
        use WorkflowStatus::*;
        let plan = ReviewTarget::ExplainPlan;
        let diff = ReviewTarget::ExplainDiff;
        // The plan explanation beside a plan review, and beside the code
        // being implemented from the approved plan — the two cases this exists
        // for.
        assert!(Reviewing.can_explain(plan, "", Some(PlanReview)));
        assert!(Implementing.can_explain(plan, "implement", None));
        // …but not while the plan itself is being written.
        assert!(!Planning.can_explain(plan, "plan", None));
        assert!(!Implementing.can_explain(plan, "revise", None));
        assert!(!Draft.can_explain(plan, "", None));
        // The diff explanation beside any reviewer of a built change…
        for back in [DiffReview, PrDraft, PrReady] {
            assert!(Reviewing.can_explain(diff, "", Some(back)), "{back}");
        }
        // …never while the code is being written, nor before it exists.
        assert!(!Implementing.can_explain(diff, "implement", None));
        assert!(!Reviewing.can_explain(diff, "", Some(PlanReview)));
        assert!(!PlanReview.can_explain(diff, "", None));
        assert!(!ChangesRequested.can_explain(diff, "revise", None));
        assert!(ChangesRequested.can_explain(diff, "implement", None));
        // Parked and finished stages, as before.
        for st in [DiffReview, PrDraft, PrReady, Done, Abandoned] {
            assert!(st.can_explain(plan, "", None), "{st}");
            assert!(st.can_explain(diff, "", None), "{st}");
        }
        assert!(Done.can_explain(diff, "", None) && !Done.can_request_review());
        // Not a door for judging rounds, and not from the serde fallback.
        assert!(!DiffReview.can_explain(ReviewTarget::Drift, "", None));
        assert!(!Unknown.can_explain(plan, "", None));
    }

    const ALL_WORKFLOW_STATUSES: [WorkflowStatus; 12] = [
        WorkflowStatus::Draft,
        WorkflowStatus::Planning,
        WorkflowStatus::PlanReview,
        WorkflowStatus::ChangesRequested,
        WorkflowStatus::Implementing,
        WorkflowStatus::Reviewing,
        WorkflowStatus::DiffReview,
        WorkflowStatus::PrDraft,
        WorkflowStatus::PrReady,
        WorkflowStatus::Done,
        WorkflowStatus::Abandoned,
        WorkflowStatus::Unknown,
    ];

    #[test]
    fn test_workflow_status_serde_kebab_case() {
        assert_eq!(
            serde_json::to_string(&WorkflowStatus::PlanReview).unwrap(),
            r#""plan-review""#
        );
        assert_eq!(
            serde_json::to_string(&WorkflowStatus::PrDraft).unwrap(),
            r#""pr-draft""#
        );
        let parsed: WorkflowStatus = serde_json::from_str(r#""changes-requested""#).unwrap();
        assert_eq!(parsed, WorkflowStatus::ChangesRequested);
        // Unknown on-disk value falls back instead of failing the parse.
        let unknown: WorkflowStatus = serde_json::from_str(r#""half-baked""#).unwrap();
        assert_eq!(unknown, WorkflowStatus::Unknown);
        // as_str agrees with the serde representation for every variant.
        for s in ALL_WORKFLOW_STATUSES {
            assert_eq!(
                serde_json::to_string(&s).unwrap(),
                format!("\"{}\"", s.as_str())
            );
        }
    }

    #[test]
    fn test_workflow_status_needs_attention() {
        for s in ALL_WORKFLOW_STATUSES {
            let expected = matches!(
                s,
                WorkflowStatus::PlanReview | WorkflowStatus::DiffReview | WorkflowStatus::PrDraft
            );
            assert_eq!(s.needs_attention(), expected, "{}", s);
        }
    }

    #[test]
    fn test_workflow_status_graph_consistency() {
        use WorkflowStatus::*;
        // Every real status is reachable from Draft via the transition table
        // (Unknown is a serde fallback, not a state, and is never a target).
        let mut reachable = std::collections::HashSet::from([Draft]);
        loop {
            let mut grew = false;
            for from in ALL_WORKFLOW_STATUSES {
                if !reachable.contains(&from) {
                    continue;
                }
                for to in ALL_WORKFLOW_STATUSES {
                    if from.can_transition_to(to) && reachable.insert(to) {
                        grew = true;
                    }
                }
            }
            if !grew {
                break;
            }
        }
        for s in ALL_WORKFLOW_STATUSES {
            if s == Unknown {
                assert!(!reachable.contains(&s), "unknown must be unreachable");
            } else {
                assert!(reachable.contains(&s), "{} unreachable from draft", s);
            }
        }

        // Nothing transitions to Unknown or to itself.
        for s in ALL_WORKFLOW_STATUSES {
            assert!(!s.can_transition_to(Unknown), "{} -> unknown", s);
            assert!(!s.can_transition_to(s), "{} -> self", s);
        }
    }

    #[test]
    fn test_workflow_action_bar_transitions_allowed() {
        use WorkflowStatus::*;
        // Every transition the GUI action bar performs must pass the table.
        let action_bar = [
            (Draft, Planning),              // Start planning
            (PlanReview, Implementing),     // Approve plan
            (PlanReview, ChangesRequested), // Request changes
            (DiffReview, PrDraft),          // Approve → PR draft (PR exists)
            (DiffReview, Done),             // Approve → done (no PR required)
            (DiffReview, ChangesRequested), // Request changes
            (PrDraft, PrReady),             // Mark PR ready
            (PrDraft, ChangesRequested),    // Request changes on the draft PR
            (PrReady, Done),                // Mark done
            (PrReady, ChangesRequested),    // Request changes on the ready PR
            (Done, DiffReview),             // Reopen
            (Abandoned, DiffReview),        // Reopen
        ];
        for (from, to) in action_bar {
            assert!(
                from.can_transition_to(to),
                "{} -> {} must be allowed",
                from,
                to
            );
        }
        // Abandon is available from every live state.
        for s in ALL_WORKFLOW_STATUSES {
            if !matches!(s, Abandoned) {
                assert!(s.can_transition_to(Abandoned), "{} -> abandoned", s);
            }
        }
        // Agent-side contract transitions.
        let agent = [
            (Planning, PlanReview),
            (ChangesRequested, PlanReview), // plan revision round
            (ChangesRequested, Implementing),
            (Implementing, DiffReview),
            (Implementing, PrDraft),
            // A `revise` launch parks the item in `implementing`; a revision
            // that only touched the plan hands back to `plan-review`.
            (Implementing, PlanReview),
        ];
        for (from, to) in agent {
            assert!(
                from.can_transition_to(to),
                "{} -> {} must be allowed",
                from,
                to
            );
        }
    }

    #[test]
    fn test_workflow_mode_serde_and_entry_points() {
        // Kebab-case on disk, and as_str agrees with it for every variant.
        for m in [
            WorkflowMode::Full,
            WorkflowMode::FromPlan,
            WorkflowMode::ReviewOnly,
            WorkflowMode::Unknown,
        ] {
            assert_eq!(
                serde_json::to_string(&m).unwrap(),
                format!("\"{}\"", m.as_str())
            );
        }
        let parsed: WorkflowMode = serde_json::from_str(r#""review-only""#).unwrap();
        assert_eq!(parsed, WorkflowMode::ReviewOnly);
        // A mode clash doesn't know degrades to the full pipeline.
        let odd: WorkflowMode = serde_json::from_str(r#""telepathy""#).unwrap();
        assert_eq!(odd, WorkflowMode::Unknown);
        assert_eq!(odd.initial_status(), WorkflowStatus::Draft);
        assert!(odd.has_plan_phase());
        assert!(!odd.is_review_only());

        assert_eq!(WorkflowMode::Full.initial_status(), WorkflowStatus::Draft);
        assert_eq!(
            WorkflowMode::FromPlan.initial_status(),
            WorkflowStatus::PlanReview
        );
        assert_eq!(
            WorkflowMode::ReviewOnly.initial_status(),
            WorkflowStatus::DiffReview
        );
        assert!(!WorkflowMode::ReviewOnly.has_plan_phase());
        assert!(WorkflowMode::ReviewOnly.is_review_only());
        assert!(WorkflowMode::FromPlan.has_plan_phase());
        assert!(!WorkflowMode::FromPlan.is_review_only());
    }

    #[test]
    fn test_entry_mode_pipelines_are_walkable() {
        use WorkflowStatus::*;
        // from-plan: land on plan-review, approve into implementation.
        assert!(WorkflowMode::FromPlan
            .initial_status()
            .can_transition_to(Implementing));
        // review-only: land on diff-review, then either close out or loop
        // through the agent and come back.
        let start = WorkflowMode::ReviewOnly.initial_status();
        assert!(start.can_transition_to(Done));
        assert!(start.can_transition_to(ChangesRequested));
        assert!(ChangesRequested.can_transition_to(Implementing));
        assert!(Implementing.can_transition_to(DiffReview));
        // …and a closed review-only item reopens into the same loop.
        assert!(Done.can_transition_to(DiffReview));
    }

    #[test]
    fn test_parse_workflow_meta_lenient() {
        // Missing fields default; unknown fields survive a round-trip.
        let json = r#"{
            "title": "Auth refactor",
            "status": "diff-review",
            "repoPath": "/w/clash",
            "iteration": 3,
            "pr": {"url": "https://github.com/o/r/pull/7", "number": 7, "draft": true, "futureField": 1},
            "somethingNew": {"x": true}
        }"#;
        let meta: WorkflowMeta = serde_json::from_str(json).unwrap();
        assert_eq!(meta.status, WorkflowStatus::DiffReview);
        assert_eq!(meta.repo_path, "/w/clash");
        assert_eq!(meta.iteration, 3);
        assert_eq!(meta.branch, "");
        assert!(meta.worktree.is_none());
        let pr = meta.pr.as_ref().unwrap();
        assert_eq!(pr.number, 7);
        assert!(pr.draft);
        assert!(meta.extra.contains_key("somethingNew"));
        assert!(pr.extra.contains_key("futureField"));

        let back = serde_json::to_string(&meta).unwrap();
        let reparsed: WorkflowMeta = serde_json::from_str(&back).unwrap();
        assert!(reparsed.extra.contains_key("somethingNew"));
        assert!(reparsed.pr.unwrap().extra.contains_key("futureField"));
    }

    #[test]
    fn test_linked_prs_round_trip_and_stay_off_disk_when_empty() {
        // Items written before linked PRs existed read back with an empty
        // list, and an empty list never lands on disk (no churn on every
        // meta write of every existing item).
        let old: WorkflowMeta = serde_json::from_str(r#"{"title":"pre-linked"}"#).unwrap();
        assert!(old.linked_prs.is_empty());
        let back = serde_json::to_string(&old).unwrap();
        assert!(!back.contains("linkedPrs"));

        let json = r#"{
            "pr": {"url": "https://github.com/o/r/pull/7", "number": 7},
            "linkedPrs": [
                {"url": "https://github.com/o/front/pull/12", "number": 12, "draft": true},
                {"url": "https://github.com/o/contracts/pull/3", "state": "MERGED", "futureField": 1}
            ]
        }"#;
        let meta: WorkflowMeta = serde_json::from_str(json).unwrap();
        assert_eq!(meta.linked_prs.len(), 2);
        assert_eq!(meta.linked_prs[0].number, 12);
        assert!(meta.linked_prs[0].draft);
        // A URL-only entry is legal — number derives from the URL at need,
        // same as the primary's agent contract.
        assert_eq!(meta.linked_prs[1].number, 0);
        assert_eq!(meta.linked_prs[1].state, "MERGED");
        let back = serde_json::to_string(&meta).unwrap();
        let reparsed: WorkflowMeta = serde_json::from_str(&back).unwrap();
        assert_eq!(reparsed.linked_prs.len(), 2);
        assert!(reparsed.linked_prs[1].extra.contains_key("futureField"));
    }

    #[test]
    fn test_parse_workflow_meta_empty_json() {
        let meta: WorkflowMeta = serde_json::from_str("{}").unwrap();
        assert_eq!(meta.status, WorkflowStatus::Draft);
        assert_eq!(meta.iteration, 0);
        assert!(meta.pr.is_none());
        // Items written before modes existed read as the full pipeline.
        assert_eq!(meta.mode, WorkflowMode::Full);
        assert_eq!(meta.base, "");
        // Items written before the toggle existed keep prefixed sessions
        // (and so does a bare struct-literal construction).
        assert!(!meta.bare_session_names);
        assert!(!WorkflowMeta::default().bare_session_names);
        let off: WorkflowMeta = serde_json::from_str(r#"{"bareSessionNames": true}"#).unwrap();
        assert!(off.bare_session_names);
    }

    #[test]
    fn test_parse_annotation_lenient() {
        let json = r#"{
            "id": "a-1",
            "file": "src/lib.rs",
            "side": "old",
            "line": 42,
            "status": "wontfix",
            "author": "agent",
            "replies": [{"author": "user", "body": "ok"}],
            "futureField": true
        }"#;
        let ann: Annotation = serde_json::from_str(json).unwrap();
        assert_eq!(ann.side, DiffSide::Old);
        assert_eq!(ann.line, 42);
        assert_eq!(ann.status, AnnotationStatus::Wontfix);
        assert_eq!(ann.replies.len(), 1);
        assert!(ann.extra.contains_key("futureField"));
        // An agent's odd `side` or `line` costs the anchor, never the file.
        let odd: Annotation = serde_json::from_str(r#"{"side": "RIGHT", "line": "12"}"#).unwrap();
        assert_eq!((odd.side, odd.line), (DiffSide::New, 12));
        let left: Annotation = serde_json::from_str(r#"{"side": "LEFT", "line": null}"#).unwrap();
        assert_eq!((left.side, left.line), (DiffSide::Old, 0));
        let neg: Annotation = serde_json::from_str(r#"{"side": 3, "line": -4}"#).unwrap();
        assert_eq!((neg.side, neg.line), (DiffSide::New, 0));
        // Parked round-trips (kept-but-not-sent; agents act on `open` only).
        let parked: Annotation = serde_json::from_str(r#"{"status": "parked"}"#).unwrap();
        assert_eq!(parked.status, AnnotationStatus::Parked);
        assert_eq!(
            serde_json::to_string(&AnnotationStatus::Parked).unwrap(),
            r#""parked""#
        );
        // Unknown status value degrades, never fails.
        let odd: Annotation = serde_json::from_str(r#"{"status": "deferred"}"#).unwrap();
        assert_eq!(odd.status, AnnotationStatus::Unknown);
        assert_eq!(odd.side, DiffSide::New);
    }

    #[test]
    fn test_annotations_file_round_trip() {
        let file = AnnotationsFile {
            annotations: vec![Annotation {
                id: "a-1".into(),
                body: "rename this".into(),
                ..Annotation::default()
            }],
            ..AnnotationsFile::default()
        };
        let json = serde_json::to_string(&file).unwrap();
        let back: AnnotationsFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back.annotations.len(), 1);
        assert_eq!(back.annotations[0].body, "rename this");
        // Empty file is valid too.
        let empty: AnnotationsFile = serde_json::from_str("{}").unwrap();
        assert!(empty.annotations.is_empty());
    }

    #[test]
    fn annotations_parse_accepts_a_bare_array_and_nothing_else() {
        let wrapped = AnnotationsFile::parse(r#"{"annotations":[{"id":"a","body":"x"}]}"#).unwrap();
        assert_eq!(wrapped.annotations.len(), 1);
        // The wrapper an agent left off: same data.
        let bare = AnnotationsFile::parse(r#"[{"id":"a","body":"x"},{"id":"b"}]"#).unwrap();
        assert_eq!(bare.annotations.len(), 2);
        assert_eq!(bare.annotations[1].id, "b");
        // Still errors: a blind save must never replace these with nothing.
        assert!(AnnotationsFile::parse("{not json").is_err());
        assert!(AnnotationsFile::parse(r#"[1, 2]"#).is_err());
        assert!(AnnotationsFile::parse(r#""annotations""#).is_err());
    }

    #[test]
    fn a_finding_confidence_loads_leniently_and_round_trips() {
        let raw = r#"{"annotations":[
            {"id":"a","confidence":"high","confidenceBasis":"traced the caller at x.rs:120"},
            {"id":"b","confidence":"Medium"},
            {"id":"c","confidence":"very sure","confidenceBasis":3},
            {"id":"d","confidence":2},
            {"id":"e","confidence":null},
            {"id":"f","confidence":""},
            {"id":"g"}
        ]}"#;
        let f = AnnotationsFile::parse(raw).unwrap();
        let c: Vec<_> = f.annotations.iter().map(|a| a.confidence).collect();
        assert_eq!(
            c,
            vec![
                Some(FindingConfidence::High),
                Some(FindingConfidence::Medium),
                Some(FindingConfidence::Unknown),
                Some(FindingConfidence::Unknown),
                None,
                None,
                None,
            ]
        );
        assert_eq!(
            f.annotations[0].confidence_basis,
            "traced the caller at x.rs:120"
        );
        assert_eq!(f.annotations[2].confidence_basis, "3");

        // Typed fields, not extras: they come back under their own names, and
        // a human comment without one writes neither key.
        let back = serde_json::to_string(&f).unwrap();
        assert!(back.contains(r#""confidence":"high""#));
        assert!(back.contains(r#""confidenceBasis":"traced the caller at x.rs:120""#));
        let human = serde_json::to_string(&Annotation::default()).unwrap();
        assert!(!human.contains("confidence"));
    }

    // ── Agent review rounds ─────────────────────────────────────────

    #[test]
    fn review_is_reachable_from_every_decision_state_and_nowhere_else() {
        use WorkflowStatus::*;
        for s in [PlanReview, DiffReview, PrDraft, PrReady] {
            assert!(s.can_request_review(), "{s} should allow a review round");
            assert!(s.can_transition_to(Reviewing), "{s} -> reviewing");
        }
        // States where an agent is already working, or that are finished, have
        // nothing to hand to a reviewer.
        for s in [
            Draft,
            Planning,
            ChangesRequested,
            Implementing,
            Done,
            Abandoned,
        ] {
            assert!(!s.can_request_review(), "{s} should refuse a review round");
            assert!(!s.can_transition_to(Reviewing), "{s} -> reviewing");
        }
        // Not even from itself — a second round is launched after the first
        // returns, never on top of it.
        assert!(!Reviewing.can_transition_to(Reviewing));
    }

    #[test]
    fn a_review_round_returns_to_where_it_came_from() {
        use WorkflowStatus::*;
        // The repeatability contract: every state a round can start in must be
        // a legal destination when it ends, or round two could never run.
        for s in [PlanReview, DiffReview, PrDraft, PrReady] {
            assert!(
                Reviewing.can_transition_to(s),
                "reviewing must be able to return to {s}"
            );
        }
        // Plus the shortcut straight into a change round.
        assert!(Reviewing.can_transition_to(ChangesRequested));
        // A round is still an agent-working state: it must not silently finish
        // the item.
        assert!(!Reviewing.can_transition_to(Done));
    }

    #[test]
    fn reviewing_is_agent_work_not_a_human_decision() {
        // It must not join the NEEDS DECISION grouping or fire a notification —
        // the agent is busy, there is nothing to decide yet.
        assert!(!WorkflowStatus::Reviewing.needs_attention());
        assert!(!WorkflowStatus::Reviewing.is_terminal());
        // An abandon is always available, so a wedged round is never a dead end.
        assert!(WorkflowStatus::Reviewing.can_transition_to(WorkflowStatus::Abandoned));
    }

    #[test]
    fn review_target_follows_the_status_and_the_mode() {
        use WorkflowStatus::*;
        assert_eq!(
            ReviewTarget::for_status(PlanReview, WorkflowMode::Full),
            ReviewTarget::Plan
        );
        assert_eq!(
            ReviewTarget::for_status(PlanReview, WorkflowMode::FromPlan),
            ReviewTarget::Plan
        );
        // review-only has no plan at all, so even at plan-review (which it
        // never reaches) the only reviewable artifact is the diff.
        assert_eq!(
            ReviewTarget::for_status(PlanReview, WorkflowMode::ReviewOnly),
            ReviewTarget::Diff
        );
        for s in [DiffReview, PrDraft, PrReady] {
            assert_eq!(
                ReviewTarget::for_status(s, WorkflowMode::Full),
                ReviewTarget::Diff
            );
        }
    }

    #[test]
    fn publish_modes_know_when_they_need_a_forge() {
        assert!(!ReviewPublish::Local.needs_pr());
        assert!(ReviewPublish::PrComments.needs_pr());
        assert!(ReviewPublish::RespondPrComments.needs_pr());
    }

    #[test]
    fn review_enums_are_kebab_case_and_lenient() {
        assert_eq!(
            serde_json::to_string(&ReviewPublish::RespondPrComments).unwrap(),
            r#""respond-pr-comments""#
        );
        assert_eq!(
            serde_json::to_string(&ReviewDepth::Deep).unwrap(),
            r#""deep""#
        );
        assert_eq!(
            serde_json::to_string(&WorkflowStatus::Reviewing).unwrap(),
            r#""reviewing""#
        );
        // The explainer targets round-trip under their current names…
        assert_eq!(
            serde_json::to_string(&ReviewTarget::ExplainDiff).unwrap(),
            r#""explain-diff""#
        );
        assert_eq!(
            serde_json::to_string(&ReviewTarget::ExplainPlan).unwrap(),
            r#""explain-plan""#
        );
        // …and still read under the names they were first written with, which
        // is what stops an item mid-round across an upgrade from losing its
        // target and re-deriving a *review* where an explanation was asked for.
        assert_eq!(
            serde_json::from_str::<ReviewTarget>(r#""structure""#).unwrap(),
            ReviewTarget::ExplainDiff
        );
        assert_eq!(
            serde_json::from_str::<ReviewTarget>(r#""blueprint""#).unwrap(),
            ReviewTarget::ExplainPlan
        );
        // Both explain; neither judges. Every "explainers are different here"
        // site asks this, rather than naming one variant and missing the other.
        assert!(ReviewTarget::ExplainDiff.explains() && ReviewTarget::ExplainPlan.explains());
        assert!(!ReviewTarget::Plan.explains() && !ReviewTarget::Diff.explains());
        // Old spellings normalize, so a round written as `structure` counts
        // toward `explain-diff`'s per-target tally.
        assert_eq!(ReviewTarget::canonical(" Structure "), "explain-diff");
        assert_eq!(ReviewTarget::canonical("blueprint"), "explain-plan");
        assert_eq!(ReviewTarget::canonical("DIFF"), "diff");
        // Unknown on-disk values degrade instead of failing the whole meta read.
        let d: ReviewDepth = serde_json::from_str(r#""paranoid""#).unwrap();
        assert_eq!(d, ReviewDepth::Unknown);
        let p: ReviewPublish = serde_json::from_str(r#""telepathy""#).unwrap();
        assert_eq!(p, ReviewPublish::Unknown);
        let t: ReviewTarget = serde_json::from_str(r#""vibes""#).unwrap();
        assert_eq!(t, ReviewTarget::Unknown);
    }

    #[test]
    fn meta_without_a_review_block_round_trips() {
        // Items written before reviews existed must read back unchanged.
        let meta: WorkflowMeta = serde_json::from_str(r#"{"title":"old","status":"diff-review"}"#)
            .expect("pre-review meta must parse");
        assert!(meta.review.is_none());
        assert_eq!(meta.review_round, 0);
        assert_eq!(meta.status, WorkflowStatus::DiffReview);
    }

    #[test]
    fn meta_preserves_a_review_block_and_unknown_fields() {
        let raw = r#"{
            "title": "auth",
            "status": "reviewing",
            "reviewRound": 3,
            "review": {
                "target": "diff", "depth": "deep", "publish": "pr-comments",
                "returnStatus": "pr-draft", "round": 3, "startedAt": 42,
                "interactive": false,
                "futureField": "kept"
            },
            "somethingNew": true
        }"#;
        let meta: WorkflowMeta = serde_json::from_str(raw).unwrap();
        let review = meta.review.clone().expect("review block");
        assert_eq!(review.target, ReviewTarget::Diff);
        assert_eq!(review.depth, ReviewDepth::Deep);
        assert_eq!(review.publish, ReviewPublish::PrComments);
        assert_eq!(review.return_status, WorkflowStatus::PrDraft);
        assert_eq!(review.round, 3);
        assert_eq!(review.interactive, Some(false));
        assert_eq!(meta.review_round, 3);
        // A review block written before `interactive` existed reads as None —
        // "ask in-session", the safe default.
        let old: WorkflowReview = serde_json::from_str(r#"{"target":"plan"}"#).unwrap();
        assert_eq!(old.interactive, None);
        // Unknown fields survive the round-trip at both levels — the agent and
        // clash both read-modify-write this file.
        let back = serde_json::to_string(&meta).unwrap();
        assert!(back.contains("somethingNew"));
        assert!(back.contains("futureField"));
    }
}
