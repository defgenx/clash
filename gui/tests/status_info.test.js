// node --test gui/tests/ — status-info.js's shared text helpers.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const SI = require("../dist/status-info.js");
const { escapeHtml, stepLine, stepAside } = SI;

test("escapeHtml is safe in element content and in attribute values", () => {
  assert.equal(escapeHtml(`<a href="x" title='y'>&</a>`), "&lt;a href=&quot;x&quot; title=&#39;y&#39;&gt;&amp;&lt;/a&gt;");
  assert.equal(escapeHtml(42), "42");
});

test("no page module carries an HTML escaper of its own", () => {
  const dist = path.join(__dirname, "..", "dist");
  const files = [
    ...fs.readdirSync(dist).filter((f) => f.endsWith(".js")),
    ...fs.readdirSync(path.join(dist, "remote")).filter((f) => f.endsWith(".js")).map((f) => `remote/${f}`),
  ].filter((f) => f !== "status-info.js");
  for (const f of files) {
    const src = fs.readFileSync(path.join(dist, f), "utf8");
    assert.doesNotMatch(src, /function escapeHtml\s*\(/, `${f} defines escapeHtml; use status-info.js's`);
  }
});

test("a command reads as what the agent said it is for, the command beside it", () => {
  const cmd = { doing: "Running", done: "Ran", what: "`gh pr list`", detail: "List PRs" };
  assert.equal(stepLine(cmd, true), "List PRs");
  assert.equal(stepAside(cmd), "`gh pr list`");
  const bare = { ...cmd, detail: "" };
  assert.equal(stepLine(bare, true), "Running `gh pr list`");
  assert.equal(stepLine(bare, false), "Ran `gh pr list`");
  assert.equal(stepAside(bare), "");
  const grep = { doing: "Searching for", done: "Searched for", what: '"x"', detail: "src" };
  assert.equal(stepLine(grep, false), 'Searched for "x"');
  assert.equal(stepAside(grep), "src");
  assert.equal(stepLine(null), "");
  // A text that opens with code keeps its own line, and its body is no aside.
  const said = { kind: "say", doing: "Writing", done: "Said", what: "`x` passes.", detail: "`x` passes.\nAll of it." };
  assert.equal(stepLine(said, false), "Said `x` passes.");
  assert.equal(stepAside(said), "");
  // The Rust side says the same: step_line in application/activity.rs.
  const rust = fs.readFileSync(path.join(__dirname, "..", "..", "src", "application", "activity.rs"), "utf8");
  assert.match(rust, /pub fn step_line\(step: &Step, current: bool\)/);
});

test("a session at its prompt with work still running reads BACKGROUND, and says what runs", () => {
  const waiting = { status: "Waiting", is_running: true };
  assert.equal(SI.statusInfo(waiting).label, "WAITING");
  const bg = { ...waiting, background: { shells: 1, tasks: 0, teammates: 2 } };
  assert.equal(SI.statusInfo(bg).label, "BACKGROUND");
  assert.equal(SI.statusInfo(bg).cls, "background");
  assert.equal(SI.statusInfo(bg).detail, "At its prompt; 1 shell, 2 teammates still running");
  assert.equal(SI.statusInfo({ ...bg, status: "Thinking" }).label, "THINKING");
  assert.equal(SI.backgroundWords({ shells: 0, tasks: 3, teammates: 0 }), "3 background tasks");
  assert.equal(SI.backgroundWords(undefined), "");
});

test("a limited session goes on just after its reset, only while it runs", () => {
  const s = { is_running: true, limit: { message: "limit", resetsAt: 1000 } };
  assert.equal(SI.limitHold(s, 1000), 61000);
  assert.equal(SI.limitHold(s, 61000), 0);
  assert.equal(SI.limitHold({ ...s, is_running: false }, 0), 0);
  assert.equal(SI.limitHold({ ...s, limit: { message: "limit", resetsAt: 0 } }, 0), 0);
});

test("a usage limit counts until its reset time, or until an answer clears it", () => {
  const { usageLimit } = require("../dist/status-info.js");
  const limit = { message: "You've hit your 5-hour limit · resets 9pm", resetsAt: 2000 };
  assert.equal(usageLimit({ limit }, 1999), limit);
  assert.equal(usageLimit({ limit }, 2000), null);
  assert.deepEqual(usageLimit({ limit: { message: "Usage limit reached", resetsAt: 0 } }, 1e15).message, "Usage limit reached");
  assert.equal(usageLimit({}, 0), null);
  assert.equal(usageLimit(null), null);
});

test("a row says where a session stands, in a tone and a sentence", () => {
  const run = (status, extra = {}) => SI.sessionLine({ status, is_running: true, ...extra });
  assert.deepEqual(run("Prompting"), { tone: "ask", say: "Needs your answer", more: "" });
  assert.equal(run("Thinking").tone, "think");
  assert.equal(run("Running").say, "Working");
  assert.deepEqual(run("Waiting", { background: { shells: 1 } }), { tone: "turn", say: "Your turn", more: "1 shell still running" });
  assert.equal(SI.sessionLine({ status: "idle" }).say, "Asleep");
  assert.equal(SI.sessionLine({ status: "Errored" }).say, "Stopped on an error");
  const limited = SI.sessionLine({ status: "Errored", limit: { message: "limit", resetsAt: Date.now() + 3600000 } });
  assert.equal(limited.say, "Hit its usage limit");
  assert.match(limited.more, /^resets /);
  assert.equal(SI.sessionLine({ status: "Running", is_running: true, source: "Wild" }).tone, "wild");
  assert.equal(SI.sessionLine({ status: "done" }).tone, "done");
});

test("a workflow row says whose move it is, and a gone agent first", () => {
  const w = (status, agentAlive) => SI.wfLine({ meta: { status }, agentAlive });
  assert.deepEqual(w("diff-review"), { tone: "ask", say: "Changes wait for your review", more: "" });
  assert.equal(w("implementing").tone, "work");
  assert.equal(w("implementing", false).say, "Its agent is gone");
  assert.equal(w("diff-review", false).tone, "ask", "a parked item has no agent to lose");
  assert.equal(w("mystery").say, "mystery");
});

test("a narrow row's age is short, and a session's local stamp reads", () => {
  const now = new Date(2026, 11, 11, 12, 0).getTime();
  assert.equal(SI.shortAgo(now - 20000, now), "now");
  assert.equal(SI.shortAgo(now - 4 * 60000, now), "4m");
  assert.equal(SI.shortAgo(now - 3 * 3600000, now), "3h");
  assert.equal(SI.shortAgo(now - 2 * 86400000, now), "2d");
  assert.equal(SI.shortAgo("2026-12-11 11:55", now), "5m");
  assert.equal(SI.shortAgo("", now), "");
});

test("a row's move says who holds it: you, the agents, or nobody", () => {
  const run = (status, extra = {}) => SI.moveOf({ status, is_running: true, ...extra });
  assert.equal(run("Prompting"), "you");
  assert.equal(run("Waiting"), "you", "a finished turn waits on you");
  assert.equal(SI.moveOf({ status: "Errored" }), "you", "an error waits on you");
  assert.equal(run("Running"), "them");
  assert.equal(run("Thinking"), "them");
  assert.equal(run("Starting"), "them");
  assert.equal(SI.moveOf({ status: "idle" }), "rest");
  assert.equal(SI.moveOf({ status: "Waiting", is_running: true, keeper: "ci" }), "rest", "a keeper at its prompt waits for a call");
  assert.equal(SI.moveOf({ status: "Prompting", is_running: true, keeper: "ci" }), "you");
  assert.equal(SI.moveOf({ status: "done" }), "rest");
  const item = (status, agentAlive) => SI.wfMoveOf({ meta: { status }, agentAlive });
  assert.equal(item("plan-review"), "you");
  assert.equal(item("implementing"), "them");
  assert.equal(item("implementing", false), "you", "a lost agent is yours to relaunch");
  assert.equal(item("changes-requested"), "you", "a queued round waits on your launch");
  assert.equal(item("pr-draft"), "rest");
  assert.equal(item("done"), "rest");
  assert.deepEqual(SI.wfMoveLine({ meta: { status: "diff-review", updatedAt: 5000 } }), {
    move: "you",
    label: "Your move",
    say: "Changes wait for your review",
    since: 5000,
  });
  assert.deepEqual(SI.wfMoveLine({ meta: { status: "implementing", updatedAt: 5000 } }), {
    move: "them",
    label: "Their move",
    say: "Being built",
    since: 0,
  });
});

test("a wait heats up over a quarter of an hour", () => {
  const now = 100 * 60000;
  assert.equal(SI.heatOf(now, now), 0.3);
  assert.equal(SI.heatOf(now - SI.HEAT_FULL_MS / 2, now), 0.65);
  assert.equal(SI.heatOf(now - SI.HEAT_FULL_MS * 3, now), 1);
  assert.equal(SI.heatOf("", now), 0.3, "an unknown start reads as fresh");
});

test("the balance counts whose move it is and the oldest wait that is yours", () => {
  const now = new Date(2026, 11, 11, 12, 0).getTime();
  const b = SI.balanceOf(
    [
      { status: "Prompting", is_running: true, last_modified: "2026-12-11 11:48" },
      { status: "Waiting", is_running: true, last_modified: "2026-12-11 11:55" },
      { status: "Running", is_running: true },
      { status: "Running", is_running: true, source: "Wild" },
      { status: "idle" },
    ],
    [{ meta: { status: "diff-review", updatedAt: now - 60000 } }, { meta: { status: "implementing" } }],
    now
  );
  assert.deepEqual(b, { you: 3, them: 2, oldest: new Date(2026, 11, 11, 11, 48).getTime() }, "an outside process is nobody's move here");
  assert.deepEqual(SI.balanceOf([], [], now), { you: 0, them: 0, oldest: 0 });
});

test("a sidebar lists sessions by whose move they are, the longest wait on you first", () => {
  const rows = [
    { id: "a", status: "done" },
    { id: "b", is_running: true, status: "Waiting", last_modified: "2026-12-11 11:30" },
    { id: "c", status: "idle" },
    { id: "d", status: "Errored", last_modified: "2026-12-11 11:59" },
    { id: "e", is_running: true, status: "Running" },
    { id: "f", is_running: true, status: "Prompting", last_modified: "2026-12-11 11:58" },
    { id: "g", is_running: true, status: "Waiting", last_modified: "2026-12-11 11:10" },
  ];
  assert.deepEqual(
    SI.moveSections(rows).map((g) => [g.move, g.label, g.rows.map((r) => r.id)]),
    [["you", "YOUR MOVE", ["f", "d", "g", "b"]], ["them", "THEIR MOVE", ["e"]], ["rest", "AT REST", ["a", "c"]]]
  );
  assert.deepEqual(SI.moveSections([{ id: "x", status: "idle" }]).map((g) => g.label), ["AT REST"], "an empty section is left out");
});
