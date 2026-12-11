// node --test gui/tests/ — the briefing's pure model.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const { briefingView, awayWords } = require("../dist/briefing.js");
const { BAND } = require("../dist/attention.js");

const NOW = Date.parse("2026-09-01T12:00:00Z");
const MIN = 60000;
const row = (over) => ({ kind: "session", sessionId: "s1", title: "one", reasons: ["x"], band: BAND.waiting, since: NOW - 5 * MIN, ...over });
const text = (line) => line.parts.map((p) => (typeof p === "string" ? p : p.text)).join("");

test("away time reads in words", () => {
  assert.equal(awayWords(10000), "a moment");
  assert.equal(awayWords(4 * MIN), "4 min");
  assert.equal(awayWords(130 * MIN), "2 h 10 min");
  assert.equal(awayWords(120 * MIN), "2 h");
  assert.equal(awayWords(26 * 60 * MIN), "1 day");
  assert.equal(awayWords(72 * 60 * MIN), "3 days");
});

test("the lead says how long you were away", () => {
  assert.equal(briefingView({ now: NOW }).lead, "Where things stand");
  assert.equal(briefingView({ since: NOW - 5 * MIN, now: NOW }).lead, "Since you looked, 5 min ago");
  assert.equal(briefingView({ since: NOW - 90 * MIN, now: NOW }).lead, "While you were away · 1 h 30 min");
});

test("nothing to tell is said calmly", () => {
  const b = briefingView({ since: NOW - MIN, now: NOW });
  assert.equal(b.mood, "calm");
  assert.deepEqual(b.lines.map(text), ["Nothing moved, and nothing needs you."]);
  assert.equal(text(briefingView({ now: NOW }).lines[0]), "Nothing needs you, and nothing is running.");
});

test("what is blocked on you comes first, with its action", () => {
  const rows = [row({ band: BAND.prompting, title: "Deploy", sessionId: "d" }), row({ band: BAND.errored, title: "Crash", sessionId: "c" })];
  const b = briefingView({ rows, since: NOW - 60 * MIN, now: NOW });
  assert.equal(b.mood, "blocked");
  assert.equal(text(b.lines[0]), "Deploy is asking for your approval.");
  assert.deepEqual(b.lines[0].act, { label: "Answer", ref: { kind: "session", id: "d" } });
  assert.equal(text(b.lines[1]), "Crash errored.");
  assert.equal(b.lines[1].act, undefined);
  assert.deepEqual(b.lines[0].parts[0].ref, { kind: "session", id: "d" });
});

test("a stalled workflow item says why after its name", () => {
  const b = briefingView({ rows: [{ kind: "workflow", project: "p", slug: "a", title: "Auth", reasons: ["agent session is gone"], band: BAND.stalled, since: 0 }], now: NOW });
  assert.equal(text(b.lines[0]), "Auth: agent session is gone.");
  assert.deepEqual(b.lines[0].parts[0].ref, { kind: "item", key: "p/a" });
});

test("a usage limit is told apart from an error", () => {
  const b = briefingView({ rows: [row({ band: BAND.errored, limited: true, title: "Big" })], now: NOW });
  assert.equal(text(b.lines[0]), "Big stopped on its usage limit.");
});

test("past three blocked rows the rest are counted", () => {
  const rows = [1, 2, 3, 4, 5].map((i) => row({ band: BAND.prompting, title: `s${i}`, sessionId: `s${i}` }));
  const b = briefingView({ rows, now: NOW });
  assert.equal(b.lines.length, 4);
  assert.equal(text(b.lines[3]), "And 2 more need you — they are in the list below.");
  assert.equal(text(briefingView({ rows: rows.slice(0, 4), now: NOW }).lines[3]), "And 1 more needs you — they are in the list below.");
});

test("a keeper waiting on you names what it needs", () => {
  const b = briefingView({ rows: [{ kind: "keeper", keeperId: "ci", title: "CI keeper", reasons: ["a PR needs you"], band: BAND.decision, since: 0 }], now: NOW });
  assert.equal(text(b.lines[0]), "CI keeper needs you: a PR needs you.");
  assert.deepEqual(b.lines[0].parts[0].ref, { kind: "keeper", id: "ci" });
  assert.equal(b.lines[0].act, undefined);
});

test("workflow decisions: one gets an action, several are listed", () => {
  const wf = (slug) => ({ kind: "workflow", project: "p", slug, title: slug, reasons: ["plan to review"], band: BAND.decision, since: 0 });
  const one = briefingView({ rows: [wf("auth")], now: NOW });
  assert.equal(text(one.lines[0]), "auth is waiting on your decision: plan to review.");
  assert.deepEqual(one.lines[0].act, { label: "Decide", ref: { kind: "item", key: "p/auth" } });
  const many = briefingView({ rows: [wf("a"), wf("b"), wf("c"), wf("d")], now: NOW });
  assert.equal(text(many.lines[0]), "a, b, c and 1 other are waiting on your decision.");
  assert.equal(many.mood, "needs");
});

test("finished turns since your visit are news; older ones a count", () => {
  const since = NOW - 30 * MIN;
  const rows = [row({ title: "new1", sessionId: "n1", since: NOW - 10 * MIN }), row({ title: "old", sessionId: "o", since: NOW - 60 * MIN })];
  const b = briefingView({ rows, since, now: NOW });
  assert.deepEqual(b.lines.map(text), ["new1 finished.", "1 older finished turn waits in the list below."]);
  const two = briefingView({ rows: [rows[0], row({ title: "new2", sessionId: "n2", since: NOW - MIN })], since, now: NOW });
  assert.equal(text(two.lines[0]), "2 sessions finished: new1 and new2.");
});

test("without a last visit, finished turns are what waits for you", () => {
  const b = briefingView({ rows: [row({ title: "a" }), row({ title: "b", sessionId: "b" })], now: NOW });
  assert.equal(text(b.lines[0]), "a and b are waiting for your next message.");
});

test("sessions still working are named last", () => {
  const sessions = [
    { id: "w", name: "Worker", is_running: true, status: "Thinking" },
    { id: "i", name: "Idle", is_running: true, status: "Waiting" },
    { id: "g", name: "Gone", is_running: false, status: "Running" },
  ];
  const b = briefingView({ sessions, now: NOW });
  assert.deepEqual(b.lines.map(text), ["Worker is still working."]);
  assert.deepEqual(b.lines[0].parts[0].ref, { kind: "session", id: "w" });
});
