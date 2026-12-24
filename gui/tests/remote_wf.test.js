// node --test gui/tests/*.test.js — the phone's workflow screens
// (gui/dist/remote-wf.js), mirrored against `application::remote_workflow`.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const w = require("../dist/remote-wf.js");
const { wfPipelineModel } = require("../dist/wf-pipeline.js");

const item = (status, extra = {}, metaExtra = {}) => ({
  project: "proj",
  slug: "item",
  agentAlive: false,
  meta: { status, mode: "full", title: "Auth refactor", ...metaExtra },
  ...extra,
});
const ids = (i) => w.itemActions(i).actions.map((a) => a.id);

test("each stage offers what the server would accept", () => {
  assert.deepEqual(ids(item("draft")), ["launch"]);
  assert.deepEqual(ids(item("draft", {}, { mode: "from-plan" })), []);
  assert.deepEqual(ids(item("plan-review")), ["approve-plan", "approve-plan-only", "request-changes", "check"]);
  assert.deepEqual(ids(item("diff-review")), ["request-changes", "approve-done", "check"]);
  assert.deepEqual(ids(item("pr-ready")), ["request-changes", "approve-done", "check"]);
  assert.deepEqual(ids(item("reviewing")), ["end-round"]);
  assert.deepEqual(ids(item("changes-requested")), ["launch"]);
  assert.deepEqual(ids(item("done")), []);
  assert.deepEqual(ids(item("abandoned")), []);
});

test("a working agent is never relaunched, a gone one is", () => {
  const live = item("implementing", { agentAlive: true }, { sessionId: "s1" });
  assert.deepEqual(ids(live), []);
  const gone = item("implementing", { agentAlive: false }, { sessionId: "s1" });
  assert.deepEqual(ids(gone), ["launch"]);
  assert.equal(w.itemActions(gone).actions[0].label, "Relaunch the agent");
  assert.equal(w.launchPhase(gone), "implement");
});

test("a pr phase is left to the Mac, with the reason said", () => {
  const i = item("changes-requested", {}, { phase: "pr" });
  const { actions, notes } = w.itemActions(i);
  assert.deepEqual(actions, []);
  assert.match(notes[0], /launch it on the desktop/);
});

test("waves hold the approvals and say so", () => {
  const waves = { waves: [{ id: "w1", state: "active" }, { id: "w2", state: "done" }] };
  const plan = w.itemActions(item("plan-review", { waves }));
  assert.ok(!plan.actions.some((a) => a.id.startsWith("approve")));
  assert.match(plan.notes.join(" "), /waves/);
  const done = w.itemActions(item("diff-review", { waves }));
  assert.ok(!done.actions.some((a) => a.id === "approve-done"));
  const signed = item("diff-review", { waves: { waves: [{ id: "w1", state: "done" }] } });
  assert.ok(ids(signed).includes("approve-done"));
});

test("checks per stage, none while a run is in flight", () => {
  assert.deepEqual(w.devicePasses(item("plan-review")), ["plan", "explain-plan"]);
  assert.deepEqual(w.devicePasses(item("diff-review")), ["diff", "drift", "explain-diff"]);
  assert.deepEqual(w.devicePasses(item("diff-review", {}, { mode: "review-only" })), ["diff", "explain-diff"]);
  assert.ok(!ids(item("diff-review", { run: { passes: [] } })).includes("check"));
  const choices = w.checkChoices(item("diff-review"));
  assert.deepEqual(
    choices.map((c) => [c.id, c.checked]),
    [
      ["diff", true],
      ["drift", false],
      ["explain-diff", false],
    ],
  );
  assert.deepEqual(w.checkOp(["diff", "diff", "bogus"], null).op, { op: "check", passes: ["diff"], interactive: undefined });
  assert.ok(w.checkOp([], true).error);
});

test("a change request needs words, within the server's limit", () => {
  assert.ok(w.changeOp("   ", true).error);
  assert.ok(w.changeOp("x".repeat(w.MAX_NOTE + 1), true).error);
  assert.deepEqual(w.changeOp("  fix it  ", true).op, { op: "request-changes", note: "fix it", launch: true });
});

test("every op the page can post is one the server parses", () => {
  // `parse_op`'s allowlist, by op.
  const fields = {
    launch: [],
    "approve-plan": ["launch"],
    "approve-done": [],
    "request-changes": ["note", "launch"],
    "end-round": [],
    check: ["passes", "interactive"],
    "drop-decision": ["id"],
  };
  const statuses = ["draft", "planning", "plan-review", "changes-requested", "implementing", "reviewing", "diff-review", "pr-draft", "pr-ready"];
  for (const s of statuses) {
    for (const a of w.itemActions(item(s)).actions) {
      if (!a.op) continue;
      const extra = Object.keys(a.op).filter((k) => k !== "op" && !fields[a.op.op].includes(k));
      assert.deepEqual(extra, [], `${s}/${a.id}`);
    }
  }
  const src = fs.readFileSync(path.join(__dirname, "../../src/application/remote_workflow.rs"), "utf8");
  for (const op of Object.keys(fields)) assert.ok(src.includes(`"${op}"`), op);
  const domain = fs.readFileSync(path.join(__dirname, "../../src/domain/workflow.rs"), "utf8");
  for (const pass of Object.keys(w.PASSES)) assert.ok(domain.includes(`=> "${pass}",`), `${pass} is a ReviewTarget`);
  assert.ok(src.includes(`MAX_NOTE: usize = ${w.MAX_NOTE}`), "MAX_NOTE in sync");
});

test("the next step: the agent first, then your questions, then the stage", () => {
  const live = item("implementing", { agentAlive: true }, { sessionId: "s1" });
  assert.equal(w.nextStep(live, [], 0).go, "session");
  const asks = item("diff-review");
  assert.equal(w.nextStep(asks, w.itemActions(asks).actions, 2).go, "decisions");
  const draft = item("draft");
  assert.equal(w.nextStep(draft, w.itemActions(draft).actions, 0).action, "launch");
  const plan = item("plan-review");
  assert.equal(w.nextStep(plan, w.itemActions(plan).actions, 0).action, "approve-plan");
  assert.equal(w.nextStep(item("done"), [], 0).title, "Done");
  const rev = item("reviewing", {}, { sessionId: "r1", review: { target: "diff" } });
  assert.match(w.nextStep(rev, [], 0).text, /Code review/);
});

test("the agent row follows a re-keyed session", () => {
  assert.equal(w.agentRow(item("implementing", {}, { sessionId: "old" })), "old");
  assert.equal(w.agentRow(item("implementing", { sessionRows: { old: "new" } }, { sessionId: "old" })), "new");
  assert.equal(w.agentRow(item("draft")), "");
});

test("progress reads the stepper", () => {
  const p = w.progressOf(wfPipelineModel(w.pipelineInput(item("diff-review"))));
  assert.equal(p.total, 6);
  assert.equal(p.done, 3);
  assert.ok(p.pct > 50 && p.pct < 70);
  assert.equal(w.progressOf(wfPipelineModel(w.pipelineInput(item("done")))).pct, 100);
});

test("PRs: primary first, health as states", () => {
  const i = item("pr-draft", { prErrors: { "https://g/o/b/pull/9": "gone" } }, {
    pr: { url: "https://g/o/a/pull/7", number: 7, draft: true, health: { checks: "fail", failing: ["lint"], mergeable: "conflicts" } },
    linkedPrs: [{ url: "https://g/o/b/pull/9", state: "MERGED", unansweredComments: 2 }],
  });
  const prs = w.itemPrs(i);
  assert.deepEqual(
    prs.map((p) => [p.number, p.primary, p.state, p.checks, p.conflicts, p.unanswered, p.error]),
    [
      [7, true, "draft", "fail", true, 0, ""],
      [9, false, "merged", "", false, 2, "gone"],
    ],
  );
});

test("PRs: the settled ones come last, ask nothing, and fold", () => {
  const url = (n) => `https://github.com/o/r/pull/${n}`;
  const broken = { checks: "fail", failing: ["ci"], mergeable: "conflicts" };
  const prs = w.itemPrs({
    project: "p",
    slug: "s",
    meta: {
      pr: { url: url(1), state: "MERGED", health: broken },
      linkedPrs: [
        { url: url(2), state: "OPEN", health: broken },
        { url: url(3), state: "CLOSED", unansweredComments: 1 },
      ],
    },
  });
  assert.deepEqual(prs.map((p) => p.number), [2, 1, 3]);
  assert.equal(prs[0].checks, "fail");
  assert.deepEqual([prs[1].checks, prs[1].failing, prs[1].conflicts], ["", [], false]);
  // An unanswered thread keeps a closed one in sight.
  assert.deepEqual(prs.map((p) => p.over), [false, true, false]);
});

test("the list: filters, counts and search", () => {
  const items = [
    item("diff-review", { slug: "a" }, { title: "Billing export" }),
    item("implementing", { slug: "b", agentAlive: true }, { title: "Auth", sessionId: "s" }),
    item("done", { slug: "c" }, { title: "Old thing", updatedAt: 5 }),
  ];
  const reasonsOf = (i) => (i.meta.status === "diff-review" ? [{ text: "parked on your decision" }] : []);
  const needs = w.workflowList(items, { filter: "needs" }, reasonsOf);
  assert.deepEqual(needs.counts, { needs: 1, active: 2, all: 3 });
  assert.deepEqual(needs.sections.map((s) => s.id), ["you"]);
  assert.deepEqual(w.workflowList(items, { filter: "active" }, reasonsOf).sections.map((s) => s.label), ["YOUR MOVE", "THEIR MOVE"]);
  const all = w.workflowList(items, { filter: "all" }, reasonsOf);
  assert.deepEqual(all.sections.map((s) => s.id), ["you", "them", "finished"]);
  assert.equal(all.sections[1].cards[0].live, true);
  assert.deepEqual(all.sections.map((s) => s.cards[0].move), ["you", "them", "finished"]);
  // An open item no agent works on rests.
  const resting = w.workflowList([item("pr-ready", { slug: "d" })], { filter: "active" }, () => []);
  assert.deepEqual(resting.sections.map((s) => s.label), ["AT REST"]);
  const found = w.workflowList(items, { filter: "all", query: "parked bill" }, reasonsOf);
  assert.deepEqual(found.sections.flatMap((s) => s.cards.map((c) => c.key)), ["proj/a"]);
});

test("docs: only the allowlisted ones, only when they exist", () => {
  const i = item("diff-review", { hasPlan: true, hasAgentReview: true, diffExplain: { md: true, html: true } });
  assert.deepEqual(w.itemDocs(i).map((d) => d.name), ["plan.md", "agent-review.md", "explain-diff.md", "explain-diff.html"]);
  const src = fs.readFileSync(path.join(__dirname, "../../src/application/remote_workflow.rs"), "utf8");
  const all = item("x", {
    hasPlan: true,
    hasReview: true,
    hasAgentReview: true,
    handoff: {},
    planExplain: { md: true, html: true },
    diffExplain: { md: true, html: true },
    driftReport: { md: true },
  });
  for (const d of w.itemDocs(all)) assert.ok(src.includes(`"${d.name}"`), `${d.name} is in DEVICE_DOCS`);
});

test("Jev's picks: only those naming an option of an open decision", () => {
  const open = [
    { id: "D1", options: [{ key: "a", label: "a) keep it" }, { key: "b", label: "b) drop it" }] },
    { id: "D2", options: [{ key: "a", label: "a) yes" }] },
    { id: "D3", options: [] },
  ];
  const i = item("diff-review", { jev: { threshold: 0.7, decisions: { D1: { label: "b", p: 0.823 }, D2: { label: "z", p: 0.9 }, D3: { label: "a", p: 0.9 }, D9: { label: "a", p: 1 } } } });
  assert.deepEqual(w.jevPicks(i, open), [{ id: "D1", key: "b", answer: "b) drop it", pct: 82 }]);
  assert.deepEqual(w.jevPicks(item("diff-review"), open), []);
});

test("the browser build publishes one namespace", () => {
  const code = fs.readFileSync(path.join(__dirname, "../dist/remote-wf.js"), "utf8");
  const window = {};
  vm.runInNewContext(code, { window });
  assert.deepEqual(Object.keys(window), ["RemoteWf"]);
  assert.equal(typeof window.RemoteWf.itemActions, "function");
});

test("the phone's page: a tap paints at once, and an unsent answer is kept", () => {
  const src = fs.readFileSync(path.join(__dirname, "../dist/remote/remote.js"), "utf8");
  // An emptied pane waiting for a glide to stop is a blank page.
  assert.match(src, /const holds = \(host, now\) => !now && host\.hasChildNodes\(\) && interacting\(\);/);
  // A phone's button leaves the focus in the field: an answered question must still go.
  assert.match(src, /if \(\(typingHere && !now\) \|\|/);
  // A poll replaces the item a card was drawn with: the answer goes on the shown one.
  assert.equal(src.match(/keepDecisions\(item, r\.body\)/g).length, 3);
  assert.doesNotMatch(src, /item\.decisions = r\.body/);
  assert.match(src, /ta\.value = answers\.get\(draftKey\(d\.id\)\)/);
});
