// node --test gui/tests/ — the stream's pure model.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const { streamView, simplePrompt } = require("../dist/stream.js");
const { BAND, snoozeEntry } = require("../dist/attention.js");

const NOW = Date.parse("2026-09-01T12:00:00Z");
const MIN = 60000;
const row = (over) => ({ key: `session:${over.sessionId || "s1"}`, kind: "session", sessionId: "s1", title: "one", reasons: ["x"], band: BAND.waiting, since: NOW - 5 * MIN, ...over });
const sess = (over) => ({ id: "s1", name: "one", status: "Waiting", is_running: true, ...over });
const ask = { question: "Do you want to proceed?", about: "psql -f 0042.sql", choices: [{ key: "1", label: "Yes" }, { key: "2", label: "Yes, and don't ask again" }, { key: "3", label: "No" }] };

test("an approval is answered on the card once its question is read", () => {
  const rows = [row({ band: BAND.prompting, sessionId: "m", title: "Migrate" })];
  const sessions = [sess({ id: "m", status: "Prompting" })];
  const unread = streamView({ rows, sessions, now: NOW }).cards[0];
  assert.equal(unread.kind, "ask");
  assert.equal(unread.loading, true);
  assert.equal(unread.primary.label, "Answer it");
  const c = streamView({ rows, sessions, now: NOW, prompts: new Map([["m", ask]]) }).cards[0];
  assert.equal(c.text, "Do you want to proceed?");
  assert.equal(c.about, "psql -f 0042.sql");
  assert.deepEqual(c.choices.map((x) => x.label), ["Yes", "Yes, and don't ask again", "No"]);
  // A digit sent with the question it answers, so a changed screen refuses it.
  assert.deepEqual(c.primary.op, { op: "key", key: "1", shown: ask });
  assert.equal(c.loading, false);
});

test("a question the card cannot answer in one tap opens the conversation", () => {
  assert.equal(simplePrompt({ choices: [{ key: "1", label: "a", checked: false }] }), false);
  assert.equal(simplePrompt({ choices: [{ key: "1", label: "a", typed: true }] }), false);
  assert.equal(simplePrompt({ steps: true, choices: [{ key: "1", label: "a" }] }), false);
  assert.equal(simplePrompt(null), false);
  const rows = [row({ band: BAND.prompting })];
  const c = streamView({ rows, sessions: [sess({ status: "Prompting" })], now: NOW, prompts: new Map([["s1", null]]) }).cards[0];
  assert.deepEqual(c.choices, []);
  assert.deepEqual(c.primary.op, { op: "open" });
});

test("without actions every card only opens", () => {
  const rows = [row({ band: BAND.prompting }), row({ band: BAND.errored, sessionId: "e", key: "session:e" }), row({ band: BAND.waiting, sessionId: "w", key: "session:w" })];
  const v = streamView({ rows, sessions: [sess({ status: "Prompting" })], now: NOW, prompts: new Map([["s1", ask]]), actions: false });
  for (const c of v.cards) assert.deepEqual(c.acts.map((a) => a.op.op), ["open"], c.key);
  assert.equal(v.cards[0].loading, false);
  assert.equal(v.cards[2].reply, false);
});

test("an error resumes a stopped session and reloads a running one", () => {
  const rows = [row({ band: BAND.errored })];
  const stopped = streamView({ rows, sessions: [sess({ is_running: false, status: "Errored" })], now: NOW }).cards[0];
  assert.deepEqual(stopped.acts.map((a) => a.label), ["Resume", "Open"]);
  assert.deepEqual(stopped.primary.op, { op: "session", what: "start" });
  const running = streamView({ rows, sessions: [sess({ status: "Errored" })], now: NOW }).cards[0];
  assert.deepEqual(running.acts.map((a) => a.label), ["Reload", "Stash it", "Open"]);
  const limited = streamView({ rows: [row({ band: BAND.errored, limited: true })], sessions: [sess()], now: NOW }).cards[0];
  assert.equal(limited.text, "stopped on its usage limit.");
  assert.deepEqual(limited.acts.map((a) => a.label), ["Open"]);
  // A known reset ahead: the card offers to go on then.
  const known = sess({ limit: { message: "limit", resetsAt: NOW + 3600000 } });
  const later = streamView({ rows: [row({ band: BAND.errored, limited: true })], sessions: [known], now: NOW }).cards[0];
  assert.deepEqual(later.acts.map((a) => a.label), ["Continue when it resets", "Open"]);
  assert.deepEqual(later.primary.op, { op: "session", what: "resume-later" });
});

test("a finished turn quotes its answer and takes a reply", () => {
  const c = streamView({ rows: [row({})], sessions: [sess()], now: NOW, answers: new Map([["s1", "Drafted the notes."]]) }).cards[0];
  assert.equal(c.kind, "reply");
  assert.equal(c.quote, "Drafted the notes.");
  assert.equal(c.reply, true);
});

test("a workflow decision shows its options, the recommended one as the swipe", () => {
  const item = { project: "p", slug: "auth", decisions: [{ id: "D1", status: "open", text: "Gateway or services?", recommended: "a", options: [{ key: "a", text: "In the gateway" }, { key: "b", text: "In each service" }] }, { id: "D2", status: "open", text: "Later", options: [] }] };
  const rows = [{ key: "workflow:p/auth", kind: "workflow", project: "p", slug: "auth", title: "Auth refactor", reasons: ["2 decisions"], band: BAND.decision, since: NOW }];
  const c = streamView({ rows, workflows: [item], now: NOW }).cards[0];
  assert.equal(c.kind, "decide");
  assert.equal(c.text, "has 2 questions for you. The first:");
  assert.equal(c.quote, "Gateway or services?");
  assert.deepEqual(c.options.map((o) => [o.label, o.recommended]), [["In the gateway", true], ["In each service", false]]);
  assert.deepEqual(c.primary.op, { op: "decide", project: "p", slug: "auth", id: "D1", answer: "a) In the gateway" });
  assert.equal(c.acts[0].label, "Let the agent decide");
  // No open decision: the card opens the item.
  const none = streamView({ rows, workflows: [{ ...item, decisions: [] }], now: NOW }).cards[0];
  assert.equal(none.kind, "open");
  assert.deepEqual(none.ref, { kind: "item", key: "p/auth" });
});

test("a row put off leaves the stream until it changes", () => {
  const r = row({});
  const later = { [r.key]: snoozeEntry(r, "change", NOW) };
  const v = streamView({ rows: [r], sessions: [sess()], now: NOW, later });
  assert.deepEqual(v.cards, []);
  assert.deepEqual(v.later, [{ key: r.key, title: "one" }]);
  assert.equal(v.headline, "Nothing needs you.");
  const moved = streamView({ rows: [{ ...r, since: NOW }], sessions: [sess()], now: NOW, later });
  assert.equal(moved.cards.length, 1);
});

test("the headline counts what is on you", () => {
  const rows = [row({ band: BAND.prompting, key: "a" }), row({ band: BAND.errored, key: "b" }), row({ key: "c" }), { key: "k", kind: "keeper", keeperId: "k", title: "CI", reasons: ["a result"], band: BAND.decision }];
  assert.equal(streamView({ rows, now: NOW }).headline, "2 things are stuck on you, 1 decision waits and 1 session finished.");
  assert.equal(streamView({ rows: [row({})], now: NOW }).headline, "1 session finished.");
});

test("past the cap the rest is a count", () => {
  const rows = Array.from({ length: 11 }, (_, i) => row({ key: `r${i}`, sessionId: `s${i}` }));
  const v = streamView({ rows, now: NOW });
  assert.equal(v.cards.length, 8);
  assert.equal(v.more, 3);
});

test("their move lists the sessions an agent is on, the longest at it first", () => {
  const sessions = [
    sess({ id: "a", name: "alpha", status: "Waiting" }),
    sess({ id: "b", name: "beta", status: "Thinking", last_modified: "2026-09-01 11:58" }),
    sess({ id: "c", name: "gamma", status: "Running", last_modified: "2026-09-01 11:40" }),
    sess({ id: "d", name: "off", is_running: false }),
    sess({ id: "w", name: "outside", status: "Running", source: "Wild" }),
  ];
  const v = streamView({ sessions, now: NOW });
  assert.deepEqual(v.them.map((o) => [o.name, o.tone, o.doing]), [["gamma", "work", "Working"], ["beta", "think", "Thinking"]]);
});

test("the oldest wait on you is the stream's longest-standing row", () => {
  const rows = [row({ key: "a", since: NOW - 5000 }), row({ key: "b", since: NOW - 60000 }), row({ key: "c", since: 0 })];
  assert.equal(streamView({ rows, now: NOW }).oldest, NOW - 60000);
  assert.equal(streamView({ rows: [], now: NOW }).oldest, 0);
});

test("an item with open decisions gets its decision card whatever else it waits on", () => {
  const item = { project: "p", slug: "x", decisions: [{ id: "D1", status: "open", text: "Which?", options: [{ key: "a", text: "A" }] }] };
  const rows = [{ key: "workflow:p/x", kind: "workflow", project: "p", slug: "x", title: "X", reasons: ["agent session is gone", "1 decision"], band: BAND.stalled, since: NOW }];
  const c = streamView({ rows, workflows: [item], now: NOW }).cards[0];
  assert.equal(c.kind, "decide");
  assert.equal(c.note, "Also: agent session is gone.");
  assert.equal(streamView({ rows: [{ ...rows[0], band: BAND.decision }], workflows: [item], now: NOW }).cards[0].note, "");
});

test("an Insights suggestion is decided on its card", () => {
  const item = { identity: "workflow:deps", kind: "workflow", kindLabel: "Workflow item", title: "Bump the deps", why: "You asked 7 times.", saves: "15 minutes a week", act: "Start planning", page: true };
  const sug = (over = {}) => ({ key: "insights:workflow:deps", kind: "insights", identity: "workflow:deps", suggestion: { ...item, ...over }, title: "Bump the deps", reasons: ["review it"], band: BAND.suggestions, since: NOW });
  const c = streamView({ rows: [sug()], now: NOW }).cards[0];
  assert.equal(c.kind, "suggest");
  assert.equal(c.text, "Workflow item suggested by Insights.");
  assert.equal(c.quote, "You asked 7 times.");
  assert.equal(c.note, "Saves 15 minutes a week.");
  assert.deepEqual(c.acts.map((a) => a.label), ["Start planning", "Done already", "Dismiss", "Open"]);
  assert.deepEqual(c.primary.op, { op: "insight", what: "act", identity: "workflow:deps" });
  assert.deepEqual(c.acts[2].op, { op: "insight", what: "dismiss", identity: "workflow:deps" });
  // A phone: no page to open, and no start unless the machine allows it.
  const phone = streamView({ rows: [sug({ act: "", page: false })], now: NOW }).cards[0];
  assert.deepEqual(phone.acts.map((a) => a.label), ["Done already", "Dismiss"]);
  assert.equal(phone.primary, null);
  assert.equal(phone.ref, null);
  // Actions off: the card is only read.
  const off = streamView({ rows: [sug({ page: false })], now: NOW, actions: false }).cards[0];
  assert.deepEqual(off.acts, []);
});
