// node --test gui/tests/ — workflow defects found by review, each pinned by
// the input that showed it.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const { workflowReasons } = require("../dist/attention.js");
const { applyReviewNote } = require("../dist/wf-plan.js");
const { agentReviewRounds, roundFindingsAt } = require("../dist/wf-compose.js");
const { prRepo } = require("../dist/wf-prs.js");
const { intralineRanges } = require("../dist/diff-view.js");
const { passSpec } = require("../dist/wf-checks.js");

test("a finished item is never in the inbox for its old PR threads or a gone agent", () => {
  const pr = { url: "https://github.com/o/r/pull/1", state: "MERGED", unansweredComments: 6 };
  assert.deepEqual(workflowReasons({ meta: { status: "done", pr }, agentAlive: false }), []);
  // The same threads on a live item still count.
  const live = workflowReasons({ meta: { status: "pr-ready", pr: { ...pr, state: "OPEN" } } });
  assert.ok(live.some((r) => /6 unanswered/.test(r.text)));
});

test("the inbox and the board agree on what waits on you", () => {
  const { boardCard } = require("../dist/wf-board.js");
  const cases = [
    { meta: { status: "pr-ready" } },
    { meta: { status: "changes-requested" } },
    { meta: { status: "diff-review" }, run: { id: 1 } },
    { meta: { status: "diff-review" } },
    { meta: { status: "implementing" }, agentAlive: false },
    { meta: { status: "done" }, agentAlive: false },
  ];
  for (const c of cases) {
    const item = { project: "p", slug: "s", ...c };
    assert.equal(
      workflowReasons(item).length > 0,
      boardCard(item).needs.length > 0,
      JSON.stringify(c)
    );
  }
  assert.deepEqual(boardCard({ project: "p", slug: "s", meta: { status: "pr-ready" } }).needs, []);
});

test("a stashed agent that can be resumed is not a gone agent", () => {
  const item = { meta: { status: "implementing" }, agentAlive: false, agentResumable: true };
  assert.deepEqual(workflowReasons(item), []);
  assert.equal(workflowReasons({ ...item, agentResumable: false }).length, 1);
});

test("a long apply note names the round's own heading, not the stage's artifact", () => {
  const findings = { text: Array.from({ length: 60 }, (_, i) => `${i + 1}. ${"finding ".repeat(12)}`).join("\n") };
  const verdict = applyReviewNote({ round: 2, target: "self-review" }, findings, "diff");
  assert.match(verdict, /`## Review 2 — self-review`/);
  const drift = applyReviewNote({ round: 1, target: "drift" }, findings, "diff");
  assert.match(drift, /`## Review 1 — drift`/);
  assert.match(drift, /divergences from `plan\.md`/);
  assert.match(applyReviewNote({ round: 3 }, findings, "plan"), /`## Review 3 — plan`/);
});

test("a heading quoted in a code fence neither ends nor starts a round", () => {
  const md = [
    "## Review 1 — plan",
    "",
    "1. Replace the section:",
    "",
    "```markdown",
    "## Rollout",
    "## Review 9 — plan",
    "```",
    "",
    "2. Add the migration step.",
    "",
  ].join("\n");
  assert.equal(agentReviewRounds(md).length, 1);
  assert.match(roundFindingsAt(md, 0).text, /2\. Add the migration step\./);
});

test("round headings are read with any separator", () => {
  const rounds = agentReviewRounds("## Review 2 – diff · deep\n\n## Review  3: plan\n");
  assert.deepEqual(rounds.map((r) => [r.round, r.target]), [[2, "diff"], [3, "plan"]]);
});

test("a GitHub Enterprise PR keeps its repository name", () => {
  assert.equal(prRepo("https://github.acme.com/org/api/pull/12"), "org/api");
  assert.equal(prRepo("https://github.com/o/r/pull/3"), "o/r");
  assert.equal(prRepo("https://gitlab.com/o/r/-/merge_requests/3"), "");
});

test("word marks never split an emoji in half", () => {
  const [a] = intralineRanges("status: 🚀 shipped", "status: 🔥 shipped");
  assert.deepEqual(a, [[8, 10]]);
});

test("the drift composer's depth is what runs", () => {
  assert.equal(passSpec("drift", { depth: "deep" }).depth, "deep");
  assert.equal(passSpec("drift", {}).depth, "standard");
  const scoped = passSpec("drift", { publish: "pr-comments", prUrls: ["u1", "u2"] });
  assert.deepEqual([scoped.publish, scoped.prUrls], ["pr-comments", ["u1", "u2"]]);
  // A drift round never ends in a verdict.
  assert.equal(passSpec("drift", { publish: "verdict" }).publish, "local");
});
