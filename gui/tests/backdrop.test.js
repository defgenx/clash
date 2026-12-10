// node --test gui/tests/ — backdrop.js: an animated theme's tempo from the sessions.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { backdropMood, rampStep, CALM_RATE, MAX_RATE } = require("../dist/backdrop.js");

const run = (status, extra = {}) => ({ id: status, status, is_running: true, ...extra });

test("nothing at work is calm, whatever is stashed, done or at its prompt", () => {
  const m = backdropMood([run("Waiting"), { status: "idle" }, { status: "done" }, { status: "Errored" }]);
  assert.deepEqual(m, { mood: "calm", rate: CALM_RATE, working: 0, needs: 0 });
  assert.equal(backdropMood([]).mood, "calm");
  assert.equal(backdropMood(undefined).mood, "calm");
});

test("each session at work speeds the backdrop up, to a ceiling", () => {
  assert.equal(backdropMood([run("Thinking")]).rate, 1);
  const two = backdropMood([run("Thinking"), run("Running")]);
  assert.equal(two.mood, "busy");
  assert.ok(two.rate > 1);
  const many = backdropMood(Array.from({ length: 20 }, () => run("Thinking")));
  assert.equal(many.rate, MAX_RATE);
  // Starting counts before the PTY reports running.
  assert.equal(backdropMood([{ status: "Starting", is_running: false }]).working, 1);
  // A status left over from a dead process is not work.
  assert.equal(backdropMood([{ status: "Thinking", is_running: false }]).working, 0);
});

test("a session at its prompt works on while its background jobs run", () => {
  assert.equal(backdropMood([run("Waiting", { background: { shells: 1 } })]).working, 1);
  assert.equal(backdropMood([run("Waiting", { background: { shells: 0, tasks: 0 } })]).working, 0);
});

test("a held approval glows, at the tempo of whatever else works", () => {
  const alone = backdropMood([run("Prompting")]);
  assert.equal(alone.mood, "needs");
  assert.equal(alone.rate, CALM_RATE);
  const busy = backdropMood([run("Prompting"), run("Thinking")]);
  assert.equal(busy.mood, "needs");
  assert.equal(busy.rate, 1);
  assert.equal(busy.needs, 1);
});

test("the tempo eases toward its target and lands on it", () => {
  let rate = 1;
  let steps = 0;
  while (rate !== CALM_RATE && steps < 100) {
    const next = rampStep(rate, CALM_RATE);
    assert.ok(next < rate);
    rate = next;
    steps += 1;
  }
  assert.equal(rate, CALM_RATE);
  assert.ok(steps > 5 && steps < 60, `${steps} steps`);
});

test("both pages load the backdrop, and the phone is served it", () => {
  const dist = (f) => fs.readFileSync(path.join(__dirname, "..", "dist", f), "utf8");
  assert.match(dist("index.html"), /<script src="backdrop.js"><\/script>/);
  assert.match(dist("remote/index.html"), /<script src="backdrop.js"><\/script>/);
  const rs = fs.readFileSync(path.join(__dirname, "..", "src-tauri", "src", "remote.rs"), "utf8");
  assert.match(rs, /"\/remote\/backdrop.js"/);
  // The desktop follows its sessions and the setting; the phone the Mac's flag.
  assert.match(require("./app-src").appSource(), /Backdrop\.backdropMood\(state\.sessions\)/);
  assert.match(require("./app-src").appSource(), /backdropLive: s\.backdropLive !== false/);
  assert.match(dist("remote/remote.js"), /look\.backdropLive/);
});
