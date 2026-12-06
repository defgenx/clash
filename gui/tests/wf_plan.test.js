// node --test gui/tests/ — plan versions and review application, pure half.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const {
  planVersionLabel,
  planVersionCaption,
  planDiffBase,
  planCanCompare,
  planDiffTo,
  applyReviewNote,
  pendingReviewRound,
  reviewAppliedState,
  wfNextReviewRound,
  planVersionForIteration,
  isExplainTarget,
  canonicalTarget,
  canExplain,
  runningExplainer,
  explainersFinished,
} = require("../dist/wf-plan.js");

const NOW = new Date(2026, 8, 2, 12, 0).getTime();
// One version per applied review round, so the numbers and the iterations
// advance together — that is the property the store guarantees.
const versions = [
  {
    n: 1,
    current: false,
    lines: 40,
    savedAt: NOW - 7200_000,
    iteration: 1,
    reason: "the first plan",
  },
  {
    n: 2,
    current: false,
    lines: 52,
    savedAt: NOW - 600_000,
    iteration: 2,
    reason: "after the changes requested at iteration 1",
  },
  {
    n: 3,
    current: true,
    lines: 61,
    savedAt: NOW - 30_000,
    iteration: 3,
    reason: "after the changes requested at iteration 2",
  },
];

test("a revision is labelled by number, and the newest also by role", () => {
  // The number is how a revision is referred to; the role is how the live one
  // is found. The newest needs both.
  assert.equal(planVersionLabel(versions[0]), "v1");
  assert.equal(planVersionLabel(versions[2]), "v3 · current");
  assert.equal(planVersionLabel(null), "v1");
});

test("a revision's caption says when, why and how big", () => {
  assert.equal(
    planVersionCaption(versions[0], NOW),
    "2 h ago · 40 lines — the first plan"
  );
  assert.equal(
    planVersionCaption(versions[2], NOW),
    "the live plan · just now · 61 lines — after the changes requested at iteration 2"
  );
  // No stamp and no reason recorded: still says what it is.
  assert.equal(planVersionCaption({ n: 4, lines: 1 }, NOW), "1 line");
});

test("the default comparison is against the previous revision", () => {
  assert.equal(planDiffBase(versions, 3), 2);
  assert.equal(planDiffBase(versions, 2), 1);
  // Nothing precedes the first revision, so it cannot be compared.
  assert.equal(planDiffBase(versions, 1), null);
  assert.equal(planCanCompare(versions, 1), false);
  assert.equal(planCanCompare(versions, 3), true);
  // An unknown revision is not comparable rather than a crash.
  assert.equal(planDiffBase(versions, 99), null);
});

test("the newest revision diffs against the live file", () => {
  // `to: null` tells the backend to read plan.md, so a write that landed since
  // the list was built still shows up.
  assert.equal(planDiffTo(versions, 3), null);
  assert.equal(planDiffTo(versions, 2), 2);
});

test("an iteration maps to its one version", () => {
  // One per round, so this is a lookup rather than a pick among several.
  assert.equal(planVersionForIteration(versions, 1), 1);
  assert.equal(planVersionForIteration(versions, 2), 2);
  assert.equal(planVersionForIteration(versions, 3), 3);
  // An iteration that recorded nothing — a round that asked for changes and
  // got none — falls back to the newest before it.
  assert.equal(planVersionForIteration(versions, 9), 3);
  // Nothing at or before it: no answer rather than a wrong one.
  assert.equal(planVersionForIteration([{ n: 5, iteration: 4 }], 2), null);
  assert.equal(planVersionForIteration([], 1), null);
});

test("the apply note carries the findings, not a pointer to them", () => {
  const note = applyReviewNote(
    { round: 2, verdict: "Two problems" },
    { round: 2, text: "### Findings\n1. Step 3 has no migration" },
    "plan"
  );
  assert.match(note, /^Apply agent review round 2 to plan\.md\./);
  assert.match(note, /Step 3 has no migration/);
  // The instruction that stops a finding from being dropped in silence.
  assert.match(note, /say so in your summary rather than skipping it silently/);
});

test("the apply note tells the executor to verify what the reviewer only inferred", () => {
  const text = [
    "### 🔴 Fix",
    "1. `src/auth.rs:42` — token compared with `==`.",
    "   **Confidence:** high — traced every caller.",
    "2. `src/watch.rs:88` — debounce may drop the last event.",
    "   **Confidence:** low — inferred from naming.",
  ].join("\n");
  const note = applyReviewNote({ round: 2 }, { round: 2, text }, "diff");
  // The per-finding lines ride along verbatim…
  assert.match(note, /\*\*Confidence:\*\* low — inferred from naming\./);
  // …and the note says what to do with them, with the round's tally.
  assert.match(note, /reviewer's confidence \(1 high · 1 low\)/);
  assert.match(note, /Verify `low` and `medium` findings against the code before changing anything/);
  // A round written before confidence existed gets no such sentence.
  const old = applyReviewNote({ round: 1 }, { round: 1, text: "1. `a.rs:1` — x" }, "diff");
  assert.doesNotMatch(old, /confidence/);
});

test("wf-plan.js reads its confidence helpers from wf-compose.js, loaded first", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const html = fs.readFileSync(path.join(__dirname, "..", "dist", "index.html"), "utf8");
  assert.ok(html.indexOf("wf-compose.js") < html.indexOf("wf-plan.js"));
});

test("a findings-free round records its verdict instead of an empty note", () => {
  // "No changes needed" is a real outcome; the note is the item's only record
  // of why the round happened, so it must not be blank.
  const note = applyReviewNote({ round: 3, verdict: "Plan is sound" }, null, "plan");
  assert.match(note, /no separate findings/);
  assert.match(note, /Plan is sound/);
  const bare = applyReviewNote({ round: 4 }, { text: "   " }, "diff");
  assert.match(bare, /Apply agent review round 4 to the code\./);
  assert.match(bare, /agent-review\.md/);
});

test("a round counts as pending until a change round hands it over", () => {
  const item = (over = {}) => ({
    lastAgentReview: { round: 2, target: "plan", verdict: "v" },
    meta: { status: "plan-review", appliedReviewKey: "", ...(over.meta || {}) },
    ...over,
  });
  assert.equal(pendingReviewRound(item()).round, 2);
  // Applied — the executor already read this exact round.
  assert.equal(pendingReviewRound(item({ meta: { appliedReviewKey: "plan:2" } })), null);
  // A later round supersedes an older application.
  assert.equal(
    pendingReviewRound({
      lastAgentReview: { round: 3, target: "plan" },
      meta: { status: "plan-review", appliedReviewKey: "plan:2" },
    }).round,
    3
  );
  // Mid-round there is nothing to apply yet.
  assert.equal(pendingReviewRound(item({ meta: { status: "reviewing" } })), null);
  assert.equal(pendingReviewRound({ meta: {} }), null);
  assert.equal(pendingReviewRound(null), null);
});

test("a restarted number does not read as already applied", () => {
  // The bug per-phase numbering would have introduced with a numeric
  // comparison: three applied plan rounds, then code review 1 lands and
  // 3 >= 1 hides the action on a review nobody has acted on.
  const item = {
    lastAgentReview: { round: 1, target: "diff" },
    meta: { status: "diff-review", appliedReviewKey: "plan:3", review: { target: "diff" } },
  };
  assert.equal(pendingReviewRound(item).round, 1);
  assert.equal(reviewAppliedState(item), "pending");
  // The same number under the same target *is* applied, so the comparison is
  // an identity and not just "different target wins".
  assert.equal(
    reviewAppliedState({
      lastAgentReview: { round: 1, target: "diff" },
      meta: { status: "diff-review", appliedReviewKey: "diff:1", review: { target: "diff" } },
    }),
    "applied"
  );
  // Case in the stored target must not create a second identity.
  assert.equal(
    reviewAppliedState({
      lastAgentReview: { round: 1, target: "Diff" },
      meta: { status: "diff-review", appliedReviewKey: "diff:1", review: { target: "diff" } },
    }),
    "applied"
  );
});

test("the next round's number counts only its own phase", () => {
  const item = { reviewRounds: { plan: 3, diff: 1 } };
  assert.equal(wfNextReviewRound(item, "plan"), 4);
  assert.equal(wfNextReviewRound(item, "diff"), 2);
  // An untouched phase starts at 1 however many rounds the other one had.
  assert.equal(wfNextReviewRound({ reviewRounds: { plan: 6 } }, "diff"), 1);
  assert.equal(wfNextReviewRound({}, "plan"), 1);
  assert.equal(wfNextReviewRound(null, "plan"), 1);
});

test("an explainer round is never offered as work to apply — either of them", () => {
  // An explainer round writes its own document and judges nothing, so "apply
  // its findings" has no meaning — and it still bumps reviewRound and shows
  // up as the latest round, so it has to be excluded explicitly.
  //
  // BOTH targets. This checked `structure` alone, so a plan explanation on a
  // `plan-review` item read as a pending review: it demoted the stage's own
  // Approve and offered "↻ Apply review → revise plan" for findings that do
  // not exist.
  const rounds = [
    ["explain-diff", "diff-review"],
    ["explain-plan", "plan-review"],
    // The pre-rename spellings explain exactly as much.
    ["structure", "diff-review"],
    ["blueprint", "plan-review"],
  ];
  for (const [target, status] of rounds) {
    const explained = {
      lastAgentReview: { round: 4, verdict: "n/a", target },
      meta: { status, appliedReviewKey: "", review: { target } },
    };
    assert.equal(pendingReviewRound(explained), null, `${target} at ${status}`);
    // And the header claims neither state for it.
    assert.equal(reviewAppliedState(explained), "", `${target} state`);
  }
});

test("a key stamped under a target's old name still matches its round", () => {
  // `appliedReviewKey` is `<target>:<round>`, and the explainer targets were
  // renamed. Without normalizing, a round applied before the rename reads as
  // unapplied forever — the strip says "not applied yet" and the stage's
  // approve stays demoted.
  const applied = (target, key) => ({
    lastAgentReview: { round: 2, target },
    meta: { status: "plan-review", appliedReviewKey: key, review: { target: "plan" } },
  });
  assert.equal(reviewAppliedState(applied("blueprint", "explain-plan:2")), "applied");
  assert.equal(reviewAppliedState(applied("explain-plan", "blueprint:2")), "applied");
  assert.equal(reviewAppliedState(applied("plan", "plan:2")), "applied");
});

test("a round about the other artifact is not applyable at this stage", () => {
  // Approving a plan over an unapplied plan review leaves that round as the
  // latest one; once the item reaches diff review, "apply this plan review to
  // the code" is not a thing.
  const stale = {
    lastAgentReview: { round: 1 },
    meta: { status: "diff-review", appliedReviewKey: "", review: { target: "plan" } },
  };
  assert.equal(pendingReviewRound(stale), null);
  assert.equal(reviewAppliedState(stale), "");
  // A diff round at plan-review is the mirror case.
  assert.equal(
    pendingReviewRound({
      lastAgentReview: { round: 1 },
      meta: { status: "plan-review", review: { target: "diff" } },
    }),
    null
  );
  // Stage and target agreeing is the applyable case.
  assert.equal(
    pendingReviewRound({
      lastAgentReview: { round: 1 },
      meta: { status: "diff-review", review: { target: "diff" } },
    }).round,
    1
  );
  // An item with no review block predates the field; don't gate on it.
  assert.equal(
    pendingReviewRound({ lastAgentReview: { round: 1 }, meta: { status: "diff-review" } }).round,
    1
  );
});

test("the header says applied only once a change round carried that round", () => {
  const item = (applied) => ({
    lastAgentReview: { round: 2, target: "plan" },
    meta: { status: "plan-review", appliedReviewKey: applied, review: { target: "plan" } },
  });
  assert.equal(reviewAppliedState(item("")), "pending");
  assert.equal(reviewAppliedState(item("plan:2")), "applied");
  // An older round's key is not this round's.
  assert.equal(reviewAppliedState(item("plan:1")), "pending");
  assert.equal(reviewAppliedState({ meta: {} }), "");
});

test("a check run owns its rounds, and the run's key list counts as applied", () => {
  const item = (meta = {}, extra = {}) => ({
    lastAgentReview: { round: 2, target: "diff", apply: true },
    meta: { status: "diff-review", ...meta },
    ...extra,
  });
  assert.ok(pendingReviewRound(item()));
  // The run applies its rounds together and offers it in its own strip.
  assert.equal(pendingReviewRound(item({}, { run: { id: 1, passes: [] } })), null);
  // A combined apply stamps the list; the single key may name another round.
  assert.equal(
    pendingReviewRound(item({ appliedReviewKeys: ["drift:1", "diff:2"], appliedReviewKey: "drift:1" })),
    null
  );
  assert.equal(reviewAppliedState(item({ appliedReviewKeys: ["diff:2"] })), "applied");
});

test("the browser branch publishes every name app.js calls", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const vm = require("node:vm");
  const src = fs.readFileSync(path.join(__dirname, "..", "dist", "wf-plan.js"), "utf8");
  const win = {};
  vm.runInNewContext(src, { window: win });
  const app = fs.readFileSync(path.join(__dirname, "..", "dist", "app.js"), "utf8");
  for (const name of [
    "planVersionLabel",
    "planVersionCaption",
    "planDiffBase",
    "planCanCompare",
    "planDiffTo",
    "applyReviewNote",
    "pendingReviewRound",
    "reviewAppliedState",
    "wfNextReviewRound",
    "planVersionForIteration",
    "canExplain",
    "runningExplainer",
    "explainersFinished",
  ]) {
    assert.equal(typeof win[name], "function", `${name} must be on window`);
    assert.ok(app.includes(name), `app.js is expected to use ${name}`);
  }
  const html = fs.readFileSync(path.join(__dirname, "..", "dist", "index.html"), "utf8");
  assert.ok(
    html.indexOf("wf-plan.js") < html.indexOf("app.js"),
    "wf-plan.js must be loaded before app.js"
  );
});

test("a drift round is pending where the code is the artifact, and nowhere else", () => {
  // It grades divergences and files them as annotations on the diff, so it is
  // an ordinary pending review at every code stage — that is what puts
  // "↻ Apply review" on the item and demotes the stage's own approve while
  // the round is unread.
  const item = (status) => ({
    meta: { status, review: { target: "drift" } },
    lastAgentReview: { round: 1, target: "drift", verdict: "1 issue", apply: true },
  });
  for (const status of ["diff-review", "pr-draft", "pr-ready"]) {
    assert.ok(pendingReviewRound(item(status)), `${status} must offer it`);
  }
  // Not at plan-review: an item rewound there after a drift round would
  // otherwise offer "apply this to the code" on the stage where the plan is
  // the artifact. The plan-side outcome travels the other route by design —
  // a code fix round may not write plan.md.
  assert.equal(pendingReviewRound(item("plan-review")), null);
  // Still not while the round itself is running.
  assert.equal(pendingReviewRound(item("reviewing")), null);
  // And once applied, the key matches and it stops being pending.
  const applied = item("diff-review");
  applied.meta.appliedReviewKey = "drift:1";
  assert.equal(pendingReviewRound(applied), null);
  assert.equal(reviewAppliedState(applied), "applied");
});

test("the drift apply note names the plan as the specification", () => {
  // The executor gets the note, not the whole report, and a drift finding is
  // not a defect someone found by reading the code — it is a promise the
  // change did not keep. Without that framing the note reads as an ordinary
  // review, and "the plan said X" has no weight.
  const note = applyReviewNote(
    { round: 2, verdict: "1 issue" },
    { text: "1. `layers.rs:88` — MISSING: the env override." },
    "drift"
  );
  assert.match(note, /Apply agent review round 2 to the code\./);
  assert.match(note, /divergences from `plan\.md`, which is the specification/);
  assert.match(note, /the env override/);
  // And it forbids the one edit an executor must never make from here.
  assert.match(note, /do not edit plan\.md yourself/);
  // The other targets keep their own wording.
  assert.doesNotMatch(applyReviewNote({ round: 1 }, { text: "x" }, "diff"), /specification/);
  assert.match(applyReviewNote({ round: 1 }, { text: "x" }, "plan"), /to plan\.md\./);
});

test("an explainer is still not a drift round", () => {
  // The predicate that drives every "no findings to apply" exemption. A drift
  // round judges, so it must NOT be in it — and the explainers must stay in,
  // or a plan explanation starts offering to apply findings it never made.
  assert.ok(isExplainTarget("explain-plan"));
  assert.ok(isExplainTarget("explain-diff"));
  assert.ok(isExplainTarget("blueprint"));
  assert.ok(isExplainTarget("structure"));
  assert.ok(!isExplainTarget("drift"));
  assert.ok(!isExplainTarget("diff"));
  // `drift` never had another spelling, so it is already canonical.
  assert.equal(canonicalTarget("drift"), "drift");
  assert.equal(canonicalTarget("DRIFT"), "drift");
});

test("an explainer runs alongside other agents, gated only on its artifact", () => {
  // Mirrors WorkflowStatus::can_explain — the Rust side validates.
  const at = (status, extra = {}) => ({ meta: { repoPath: "/r", status, ...extra } });
  const plan = "explain-plan";
  const diff = "explain-diff";
  // The two cases this exists for: beside a plan review, beside the
  // implementation of the approved plan.
  assert.ok(canExplain(at("reviewing", { review: { returnStatus: "plan-review" } }), plan));
  assert.ok(canExplain(at("implementing", { phase: "implement" }), plan));
  // Beside a code review, both explanations.
  const codeReview = at("reviewing", { review: { returnStatus: "diff-review" } });
  assert.ok(canExplain(codeReview, plan) && canExplain(codeReview, diff));
  // Never while its own artifact is being written, or before it exists.
  assert.ok(!canExplain(at("planning"), plan));
  assert.ok(!canExplain(at("implementing", { phase: "revise" }), plan));
  assert.ok(!canExplain(at("implementing", { phase: "implement" }), diff));
  assert.ok(!canExplain(at("reviewing", { review: { returnStatus: "plan-review" } }), diff));
  assert.ok(!canExplain(at("plan-review"), diff));
  assert.ok(!canExplain(at("changes-requested", { phase: "revise" }), diff));
  assert.ok(canExplain(at("changes-requested", { phase: "implement" }), diff));
  assert.ok(canExplain(at("done"), diff));
  // No repository, or a judging target, is never an explainer launch.
  assert.ok(!canExplain({ meta: { status: "diff-review" } }, diff));
  assert.ok(!canExplain(at("diff-review"), "drift"));
});

test("a dive is not the overview's explainer, and is announced as its own part", () => {
  const item = (explainers) => ({ project: "p", slug: "a", meta: {}, explainers });
  // A dive in flight never blocks (or stands in for) the overview's button.
  const dive = { target: "explain-diff", node: "3", sessionId: "s1", running: true };
  assert.equal(runningExplainer(item([dive]), "explain-diff"), null);
  // A warm dive shares the overview's session: both finish separately.
  const top = { target: "explain-diff", node: "", sessionId: "s1", round: 1 };
  const prev = [item([{ ...top, finished: true }, dive])];
  const next = [item([{ ...top, finished: true }, { ...dive, running: false, finished: true }])];
  assert.deepEqual(
    explainersFinished(prev, next).map((d) => [d.target, d.node]),
    [["explain-diff", "3"]]
  );
});

test("a running explainer is found by target and announced once it finishes", () => {
  const e = (over) => ({ target: "explain-plan", round: 1, sessionId: "s1", ...over });
  const item = (explainers) => ({ project: "p", slug: "a", meta: {}, explainers });
  assert.equal(runningExplainer(item([e({ running: true })]), "explain-plan").sessionId, "s1");
  assert.equal(runningExplainer(item([e({ running: true })]), "explain-diff"), null);
  // Legacy spelling on record still counts.
  assert.ok(runningExplainer(item([e({ target: "blueprint", running: true })]), "explain-plan"));
  const prev = [item([e({ running: true })])];
  const done = explainersFinished(prev, [item([e({ finished: true })])]);
  assert.deepEqual(done.map((d) => d.target), ["explain-plan"]);
  // A session that died unfinished is not "ready", and nothing is announced twice.
  assert.equal(explainersFinished(prev, [item([e({})])]).length, 0);
  assert.equal(
    explainersFinished([item([e({ finished: true })])], [item([e({ finished: true })])]).length,
    0
  );
});

test("the pending round is judged by its own heading, not the last meta.review", () => {
  // Explainers no longer write meta.review, so the block may describe an
  // older round than the one shown; the round's own target wins.
  const item = {
    lastAgentReview: { round: 1, target: "diff" },
    meta: { status: "diff-review", review: { target: "explain-diff" } },
  };
  assert.equal(pendingReviewRound(item).round, 1);
});

test("a self-review round is pending at the code stages, never at plan-review", () => {
  // Its findings land as annotations on the PR's diff, so a change request
  // verdict can become a fix round like any code review's.
  const item = (status) => ({
    meta: { status, review: { target: "self-review" } },
    lastAgentReview: { round: 1, target: "self-review", verdict: "REQUEST CHANGES", apply: true },
  });
  for (const status of ["diff-review", "pr-draft", "pr-ready"]) {
    assert.ok(pendingReviewRound(item(status)), `${status} must offer it`);
  }
  assert.equal(pendingReviewRound(item("plan-review")), null);
  const applied = item("pr-ready");
  applied.meta.appliedReviewKey = "self-review:1";
  assert.equal(pendingReviewRound(applied), null);
});

test("a long round is applied by reference, with an index of its findings", () => {
  const finding = (i) =>
    `${i}. \`internal/api/file${i}.go:${i}0\` (saturn#474, r7-${i}) — ${"a long explanation of the defect ".repeat(4)}\n` +
    `   **Confidence:** high — ${"read the code and the spec ".repeat(6)}`;
  const text = `### 🟠 Decide\n${[1, 2, 3, 4, 5, 6, 7, 8].map(finding).join("\n")}\n\n### ⚪ Tidy\n${finding(9)}`;
  assert.ok(text.length > 3000);
  const note = applyReviewNote({ round: 7 }, { round: 7, text }, "diff");
  assert.match(note, /under `## Review 7 — diff` — read them there/);
  assert.match(note, /### 🟠 Decide\n1\. `internal\/api\/file1\.go:10`/);
  assert.match(note, /### ⚪ Tidy\n9\./);
  assert.doesNotMatch(note, /Confidence:\*\* high — read the code/, "evidence stays in agent-review.md");
  assert.ok(note.length < text.length * 0.7, `${note.length} vs ${text.length}`);
  // A short round is still pasted whole: cheap, and the preview shows it all.
  const short = applyReviewNote({ round: 2 }, { round: 2, text: "1. `a.rs:1` — x\n   **Confidence:** high" }, "diff");
  assert.match(short, /\*\*Confidence:\*\* high/);
});
