// node --test gui/tests/ — how far an item moves on its own, the pure half.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const q = require("../dist/wf-queue.js");

const it = (slug, status, extra = {}, meta = {}) => ({
  project: "p",
  slug,
  agentAlive: true,
  ...extra,
  meta: { title: slug.toUpperCase(), status, iteration: 1, createdAt: 1, ...meta },
});

test("an item's own drive wins, else the assist setting decides", () => {
  assert.equal(q.driveOf(it("a", "draft"), "suggest"), "guided");
  assert.equal(q.driveOf(it("a", "draft"), "autopilot"), "checks");
  assert.equal(q.driveOf(it("a", "draft", {}, { drive: "auto" }), "suggest"), "auto");
  assert.equal(q.driveOf(it("a", "draft", {}, { drive: "guided" }), "autopilot"), "guided");
  assert.equal(q.driveOf(it("a", "draft", {}, { drive: "nonsense" }), "suggest"), "guided");
  assert.equal(q.runsChecks(it("a", "draft", {}, { drive: "checks" }), "suggest"), true);
  assert.equal(q.runsChecks(it("a", "draft"), "suggest"), false);
});

test("only auto drafts that wait on nothing are started, oldest first", () => {
  const auto = { drive: "auto" };
  const items = [
    it("late", "draft", {}, { ...auto, createdAt: 9 }),
    it("early", "draft", {}, { ...auto, createdAt: 2 }),
    it("manual", "draft"),
    it("waiting", "draft", { waitingOn: [{ key: "p/x", title: "X", state: "open" }] }, auto),
    it("moving", "plan-review", {}, auto),
  ];
  const picks = q.dispatchPicks(items, { limit: 5 }).map((i) => i.slug);
  assert.deepEqual(picks, ["early", "late"]);
});

test("the limit counts every busy item, yours and the ones starting", () => {
  const auto = { drive: "auto" };
  const drafts = [it("a", "draft", {}, { ...auto, createdAt: 1 }), it("b", "draft", {}, { ...auto, createdAt: 2 })];
  const slugs = (items, opts) => q.dispatchPicks(items, opts).map((i) => i.slug);
  assert.deepEqual(slugs([...drafts, it("mine", "implementing")], { limit: 2 }), ["a"]);
  // An agent that is gone holds no slot; a check run does.
  assert.deepEqual(slugs([...drafts, it("dead", "implementing", { agentAlive: false })], { limit: 2 }), ["a", "b"]);
  assert.deepEqual(slugs([...drafts, it("run", "diff-review", { run: {} })], { limit: 2 }), ["a"]);
  // One being launched is neither picked again nor free.
  assert.deepEqual(slugs(drafts, { limit: 2, launching: new Set(["p/a"]) }), ["b"]);
  assert.deepEqual(slugs(drafts, { limit: 1, launching: new Set(["p/a"]) }), []);
  assert.deepEqual(slugs(drafts, { limit: 0 }), []);
});

test("a draft left out for now takes nobody's turn", () => {
  const auto = { drive: "auto" };
  const drafts = [it("a", "draft", {}, { ...auto, createdAt: 1 }), it("b", "draft", {}, { ...auto, createdAt: 2 })];
  const picks = q.dispatchPicks(drafts, { limit: 1, skip: new Set(["p/a"]) }).map((i) => i.slug);
  assert.deepEqual(picks, ["b"]);
});

const agrees = { round: 1, target: "plan", apply: false, next: "approve" };
const reviewed = { reviewRounds: { plan: 1 }, reviewStreaks: {}, lastAgentReview: agrees };
const approve = { kind: "action", id: "approve-plan" };
const plan = (extra = {}, meta = {}) => it("a", "plan-review", { ...reviewed, ...extra }, { drive: "auto", ...meta });

test("a plan is built only when its reviews agree and the item is on auto", () => {
  assert.deepEqual(q.autoApproval(plan(), approve, "suggest"), { waves: null });
  // Not on auto, even under autopilot: approvals stay yours.
  assert.equal(q.autoApproval(plan({}, { drive: "checks" }), approve, "autopilot"), null);
  assert.equal(q.autoApproval(plan({}, { drive: "" }), approve, "autopilot"), null);
  // Something else is the next step: a review to run, comments, a decision.
  assert.equal(q.autoApproval(plan(), { kind: "check", id: "plan-review" }, "suggest"), null);
  assert.equal(q.autoApproval(plan(), { kind: "action", id: "request-changes" }, "suggest"), null);
  assert.equal(q.autoApproval(plan(), null, "suggest"), null);
  // The round did not say "build it": findings to apply, a stop for a
  // person, no next step, or a round about something other than the plan.
  const said = (r) => q.autoApproval(plan({ lastAgentReview: { ...agrees, ...r } }), approve, "suggest");
  assert.equal(said({ apply: true }), null);
  assert.equal(said({ apply: null }), null);
  assert.equal(said({ next: "" }), null);
  assert.equal(said({ next: "plan-review" }), null);
  assert.equal(said({ target: "diff" }), null);
  assert.equal(q.autoApproval(plan({ lastAgentReview: null }), approve, "suggest"), null);
  // Nobody reviewed this revision.
  assert.equal(q.autoApproval(plan({ reviewRounds: {} }), approve, "suggest"), null);
  // The reviews are circling: the approval is offered to you, not taken.
  assert.equal(q.autoApproval(plan({ reviewStreaks: { plan: 3 } }), approve, "suggest"), null);
  assert.equal(q.autoApproval(plan({ run: {} }), approve, "suggest"), null);
  assert.equal(q.autoApproval(it("a", "diff-review", reviewed, { drive: "auto" }), approve, "suggest"), null);
});

test("a plan in waves starts its first ready wave, and none means no", () => {
  const board = (states) => ({
    waves: { waves: states.map((state, i) => ({ id: `w${i + 1}`, title: `W${i + 1}`, state, dependsOn: [] })) },
  });
  assert.deepEqual(q.autoApproval(plan(board(["ready", "ready"])), approve, "suggest"), { waves: ["w1"] });
  assert.equal(q.autoApproval(plan(board(["blocked"])), approve, "suggest"), null);
  assert.equal(q.autoApproval(plan({ waves: { issue: "bad json", waves: [] } }), approve, "suggest"), null);
});

test("a draft says what it waits for", () => {
  const open = { key: "p/x", title: "X", state: "open" };
  assert.deepEqual(q.queueLine(it("a", "draft", { waitingOn: [open, { key: "p/y", title: "Y", state: "open" }] })), {
    tone: "waits",
    text: "Waits on X, Y",
  });
  assert.deepEqual(q.queueLine(it("a", "draft", { waitingOn: [open, { key: "p/z", title: "Z", state: "abandoned" }] })), {
    tone: "blocked",
    text: "Blocked — Z was abandoned",
  });
  assert.equal(q.queueLine(it("a", "draft", { waitingOn: [{ key: "p/g", title: "p/g", state: "missing" }] })).text, "Blocked — p/g no longer exists");
  assert.equal(q.queueLine(it("a", "draft", {}, { drive: "auto" })).tone, "queued");
  assert.equal(q.queueLine(it("a", "draft")), null);
});

test("an item may wait on any other open item, and keeps a finished one it already names", () => {
  const me = it("me", "draft", {}, { after: ["p/done"] });
  const rows = q.afterChoices(me, [
    me,
    it("b", "implementing"),
    it("done", "done"),
    it("old", "done"),
    { ...it("far", "draft"), project: "other" },
  ]);
  assert.deepEqual(
    rows.map((r) => [r.key, r.checked]),
    [["p/b", false], ["p/done", true], ["other/far", false]]
  );
  assert.equal(rows[2].label, "FAR · other");
  // One that is gone is listed, ticked, so it can be removed.
  const gone = q.afterChoices(it("me", "draft", {}, { after: ["p/ghost"] }), [it("b", "draft")]);
  assert.deepEqual(gone.map((r) => [r.key, r.checked, !!r.gone]), [["p/ghost", true, true], ["p/b", false, false]]);
});

test("a swarm request is tidied or says what is missing", () => {
  const ok = q.swarmRequest({
    goal: " Audit   logs ",
    brief: " why ",
    parts: [{ title: "API", description: " x " }, { title: " Admin  screen " }, { title: "", description: "" }],
    last: { title: "Wire up" },
  });
  assert.deepEqual(ok, {
    goal: "Audit logs",
    brief: "why",
    parts: [{ title: "API", description: "x" }, { title: "Admin screen", description: "" }],
    last: { title: "Wire up", description: "" },
  });
  const err = (req) => q.swarmRequest(req).error;
  assert.match(err({ goal: "", parts: [] }), /what the swarm is for/);
  assert.match(err({ goal: "g", parts: [{ title: "a" }] }), /two parts/);
  assert.match(err({ goal: "g", parts: [{ title: "a" }, { title: "", description: "x" }] }), /title/);
  assert.match(err({ goal: "g", parts: [{ title: "a" }, { title: "A" }] }), /named/);
  assert.match(err({ goal: "g", parts: [{ title: "a" }, { title: "b" }], last: { title: "B" } }), /named/);
  assert.equal(q.swarmRequest({ goal: "g", parts: [{ title: "a" }, { title: "b" }], last: { title: " " } }).last, null);
});

test("the dial's positions are the backend's", () => {
  const src = require("node:fs").readFileSync(require("node:path").join(__dirname, "../../src/application/workflow_queue.rs"), "utf8");
  const list = src.match(/pub const DRIVES: \[&str; 3\] = \[([^\]]+)\]/)[1].match(/"([a-z]+)"/g).map((s) => s.slice(1, -1));
  assert.deepEqual(q.DRIVES.map((d) => d.id), list);
});
