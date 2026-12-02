// node --test gui/tests/ — Jev in the next-step recommender. The rule under
// test everywhere: Jev can hold a step back or point at one, but nothing it
// alone asked for ever starts on autopilot. docs/workflows.md → Jev.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { wfNextStep, jevHint } = require("../dist/wf-next.js");

const ALL = new Set([
  "apply-review", "plan-review", "code-review", "drift", "request-changes",
  "answer-comments", "approve-plan", "approve-pr-draft", "approve-done",
  "create-pr", "pr-is-ready", "mark-ready", "attach-pr", "mark-done", "open-prs", "self-review",
]);
const item = (status, extra = {}, meta = {}) => ({
  project: "p",
  slug: "s",
  agentAlive: true,
  openAnnotations: 0,
  reviewRounds: {},
  ...extra,
  meta: { status, iteration: 1, ...meta },
});
const facts = (extra = {}) => ({ available: ALL, pending: null, prs: [], hasPlan: true, ...extra });
const reviewed = { reviewRounds: { diff: 1, drift: 1 } };
const marks = { reviewMarks: { diff: { iteration: 1, round: 1 }, drift: { iteration: 1, round: 1 } } };

test("Jev's pick is a hint after the agents', in the agents' vocabulary", () => {
  assert.equal(jevHint({ jev: { next: { label: "nonsense", p: 0.99 } } }), null);
  const h = jevHint({ jev: { next: { label: "drift", p: 0.934 } } });
  assert.deepEqual([h.next, h.from, h.reason, h.jev], ["drift", "Jev", "93% sure", true]);
  // The agent's own Next line wins over Jev's.
  const both = item(
    "diff-review",
    { ...reviewed, jev: { next: { label: "drift", p: 0.95 } }, handoff: { next: "approve", nextReason: "done" } },
    marks
  );
  assert.match(wfNextStep(both, facts()).reason, /hand-off recommends it/);
});

test("a check only Jev asked for is suggested but never run on autopilot", () => {
  const it = item("diff-review", { ...reviewed, jev: { next: { label: "drift", p: 0.95 } } }, marks);
  // The change was compared with the plan an iteration ago: nothing says to
  // compare again but Jev.
  it.reviewRounds = { diff: 1, drift: 1 };
  it.meta.reviewMarks = { diff: { iteration: 1, round: 1 }, drift: { iteration: 0, round: 1 } };
  const step = wfNextStep(it, facts());
  assert.equal(step.id, "drift");
  assert.match(step.reason, /Jev recommends it/);
  assert.equal(step.auto, false);
});

test("a risky change makes the review deep, and that is not autopilot either", () => {
  const it = item(
    "diff-review",
    { reviewRounds: { diff: 1 }, jev: { deep: true, risk: 1.8 } },
    { reviewMarks: { diff: { iteration: 1, round: 1 } }, review: { target: "diff", depth: "standard" } }
  );
  const step = wfNextStep(it, facts());
  assert.equal(step.id, "code-review");
  assert.equal(step.params.depth, "deep");
  assert.match(step.reason, /Jev rates the change risky \(risk 1\.8 of 2\)/);
  assert.equal(step.auto, false);
  // A first review of a risky change is deep, and still autopilot's: it was
  // due anyway, Jev only chose its depth.
  const first = item("diff-review", { jev: { deep: true, risk: 1.9 } });
  const s2 = wfNextStep(first, facts());
  assert.equal(s2.params.depth, "deep");
  assert.equal(s2.auto, true);
});

test("a round Jev vetoes is held back, with the reason said", () => {
  const pending = { round: 2, target: "diff", apply: true };
  const it = item("diff-review", { ...reviewed, jev: { vetoed: ["diff:2"] } }, marks);
  const step = wfNextStep(it, facts({ pending }));
  assert.notEqual(step.id, "apply-review");
  assert.ok(step.settled.some((t) => /Jev judges review round 2's findings not worth/.test(t)));
  // Another round's veto changes nothing.
  const other = item("diff-review", { ...reviewed, jev: { vetoed: ["diff:1"] } }, marks);
  assert.equal(wfNextStep(other, facts({ pending })).id, "apply-review");
});

test("the Rust vocabulary Jev chooses from is the recommender's", () => {
  const rs = fs.readFileSync(path.join(__dirname, "../../src/application/jev.rs"), "utf8");
  const block = rs.split("pub fn next_choices")[1].split("\n}\n")[0];
  const words = [...block.matchAll(/^\s*"([a-z-]+)",$/gm)].map((m) => m[1]);
  const { NEXT_ACTIONS } = require("../dist/wf-next.js");
  for (const w of words) assert.ok(NEXT_ACTIONS.includes(w), `${w} is not a Next word`);
  assert.ok(words.length >= 6, words.join(","));
});
