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

test("a usage limit counts until its reset time, or until an answer clears it", () => {
  const { usageLimit } = require("../dist/status-info.js");
  const limit = { message: "You've hit your 5-hour limit · resets 9pm", resetsAt: 2000 };
  assert.equal(usageLimit({ limit }, 1999), limit);
  assert.equal(usageLimit({ limit }, 2000), null);
  assert.deepEqual(usageLimit({ limit: { message: "Usage limit reached", resetsAt: 0 } }, 1e15).message, "Usage limit reached");
  assert.equal(usageLimit({}, 0), null);
  assert.equal(usageLimit(null), null);
});
