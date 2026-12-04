// node --test gui/tests/*.test.js — the ◉ Keepers view's model
// (gui/dist/keepers.js), kept in step with `application::keeper`.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const k = require("../dist/keepers.js");

const view = (extra = {}, calls = []) => ({
  keeper: { id: "ci", name: "CI watcher", agent: "claude", cwd: "/w", wakes: [], ...extra },
  home: "/k/ci",
  calls,
  callsToday: 2,
  next: {},
  wakes: [],
});
const row = (status, running = true) => ({ id: "s1", keeper: "ci", status, is_running: running });

test("a keeper's state reads its session and its calls", () => {
  const pending = [{ id: "c", state: "pending" }];
  assert.equal(k.keeperState(view(), null, false).id, "off");
  assert.equal(k.keeperState(view({ paused: true }), null, true).id, "paused");
  assert.equal(k.keeperState(view(), null, true).id, "asleep");
  assert.equal(k.keeperState(view({}, pending), row("Idle", false), true).id, "waking");
  assert.equal(k.keeperState(view(), row("Waiting"), true).id, "idle");
  assert.equal(k.keeperState(view({}, pending), row("Waiting"), true).id, "due");
  assert.equal(k.keeperState(view(), row("Prompting"), true).id, "blocked");
  assert.equal(k.keeperState(view(), row("Thinking"), true).id, "working");
});

test("the running row wins over a stale one", () => {
  const rows = [{ id: "old", keeper: "ci", is_running: false }, { id: "new", keeper: "ci", is_running: true }, { id: "x" }];
  assert.equal(k.keeperRow(rows, "ci").id, "new");
  assert.equal(k.keeperRow(rows, "nope"), null);
});

test("a card carries the limit, the wakes and the calls", () => {
  const v = {
    ...view({ wakes: [{ id: "w1", on: { kind: "every", minutes: 60 } }, { id: "w2", enabled: false, on: { kind: "signal", signal: "handback" } }] }, [
      { id: "c2", state: "pending", source: "you", text: "check main\nplease", at: 1000 },
      { id: "c1", state: "skipped", source: "schedule", reason: "every hour", note: "paused", at: 10 },
    ]),
    wakes: ["every hour", "when an agent hands an item back"],
    next: { w1: "10:00" },
  };
  const card = k.keeperCard(v, [row("Waiting")], { enabled: true, dailyCalls: 24 }, 61_000);
  assert.equal(card.today, "2/24 calls today");
  assert.deepEqual(card.wakes.map((w) => [w.text, w.next, w.enabled]), [
    ["every hour", "10:00", true],
    ["when an agent hands an item back", "", false],
  ]);
  assert.equal(card.pending, 1);
  assert.equal(card.calls[0].text, "you · check main");
  assert.equal(card.calls[0].cancellable, true);
  assert.equal(card.calls[1].note, "paused");
  assert.equal(card.calls[1].when, "1 min ago");
  assert.equal(k.keeperCard(view({ dailyCalls: 5 }), [], { dailyCalls: 24 }, 0).today, "2/5 calls today");
});

test("wake drafts round-trip and refuse what the backend refuses", () => {
  for (const w of [
    { id: "w1", on: { kind: "daily", at: "09:00", days: ["mon", "fri"] }, prompt: "brief", enabled: true },
    { id: "w2", on: { kind: "every", minutes: 90 }, prompt: "look", enabled: false },
    { id: "w3", on: { kind: "signal", signal: "ci-failing", project: "api" }, prompt: "", enabled: true },
  ])
    assert.deepEqual(k.wakeFromDraft(k.wakeDraft(w)).wake, w);
  // Every day is stored as none.
  const daily = k.wakeDraft({ on: { kind: "daily", at: "08:30", days: [] }, prompt: "x" });
  assert.equal(daily.days.length, 7);
  assert.deepEqual(k.wakeFromDraft(daily).wake.on.days, []);
  const bad = (d) => k.wakeFromDraft({ ...k.wakeDraft(null), prompt: "x", ...d }).error;
  assert.ok(bad({ kind: "every", minutes: 2 }));
  assert.ok(bad({ at: "25:00" }));
  assert.ok(bad({ days: [] }));
  assert.ok(bad({ prompt: " " }));
  assert.ok(bad({ kind: "signal", signal: "comet" }));
  assert.equal(bad({ kind: "signal", signal: "handback", prompt: "" }), undefined);
});

test("templates are valid wakes", () => {
  for (const t of k.KEEPER_TEMPLATES)
    for (const w of t.wakes) assert.equal(k.wakeFromDraft(k.wakeDraft(w)).error, undefined, t.id);
});

test("signals and permissions match the Rust side", () => {
  const src = fs.readFileSync(path.join(__dirname, "../../src/domain/keeper.rs"), "utf8");
  const rust = [...src.matchAll(/SignalKind::\w+ => "([a-z-]+)",/g)].map((m) => m[1]).filter((s) => s !== "unknown");
  assert.deepEqual(k.KEEPER_SIGNALS.map((s) => s.id), rust);
  const rules = fs.readFileSync(path.join(__dirname, "../../src/application/keeper.rs"), "utf8");
  for (const s of k.KEEPER_SIGNALS) assert.ok(rules.includes(`=> "${s.label}",`), s.id);
  for (const p of k.KEEPER_PERMISSIONS) assert.ok(rules.includes(`"${p.id}"`), p.id);
});

test("only unowned keeper rows are listed under KEEPERS", () => {
  const rows = [{ id: "a", keeper: "ci" }, { id: "b", keeper: "x" }, { id: "c" }];
  assert.deepEqual(k.sidebarKeeperRows(rows, (id) => id === "b").map((s) => s.id), ["a"]);
});

test("the browser build publishes what app.js reads", () => {
  const code = fs.readFileSync(path.join(__dirname, "../dist/keepers.js"), "utf8");
  const window = {};
  vm.runInNewContext(code, { window });
  const app = fs.readFileSync(path.join(__dirname, "../dist/app.js"), "utf8");
  // A rename here fails at click time, not at boot: pin every name app.js reads.
  for (const name of ["keeperCard", "wakeDraft", "wakeFromDraft", "sidebarKeeperRows", "KEEPER_TEMPLATES", "KEEPER_SIGNALS", "KEEPER_PERMISSIONS", "KEEPER_DAYS"]) {
    assert.ok(app.includes(name), `${name} is read by app.js`);
    assert.notEqual(window[name], undefined, `${name} is published`);
  }
});
