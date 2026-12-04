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

test("templates are valid wakes once their blanks are filled", () => {
  for (const t of k.KEEPER_TEMPLATES)
    for (const w of t.wakes) {
      const d = k.wakeDraft(w);
      // A GitHub wake names your repositories: the template cannot.
      if (d.kind === "github") d.repos = "o/r";
      assert.equal(k.wakeFromDraft(d).error, undefined, t.id);
    }
});

test("outside wakes round-trip and refuse what the backend refuses", () => {
  for (const w of [
    { id: "w1", on: { kind: "github", repos: ["o/r", "o/s"], from: ["ana"] }, prompt: "", enabled: true },
    { id: "w2", on: { kind: "tracker", tracker: "jira", label: "keeper" }, prompt: "triage", enabled: true },
    { id: "w3", on: { kind: "slack", channels: ["C01"], from: ["U1"] }, prompt: "", enabled: true },
    { id: "w4", on: { kind: "webhook" }, prompt: "", enabled: false },
    { id: "w5", on: { kind: "signal", signal: "ci-failing", project: "", item: "api/auth" }, prompt: "", enabled: true },
  ])
    assert.deepEqual(k.wakeFromDraft(k.wakeDraft(w)).wake, w);
  const bad = (d) => k.wakeFromDraft({ ...k.wakeDraft(null), ...d }).error;
  assert.ok(bad({ kind: "github", repos: "" }));
  assert.ok(bad({ kind: "github", repos: "not-a-repo" }));
  assert.ok(bad({ kind: "tracker", label: 'a"b' }));
  assert.ok(bad({ kind: "slack", from: "" }));
  assert.ok(bad({ kind: "slack", from: "bob" }));
  assert.ok(bad({ kind: "signal", signal: "handback", item: "noslash" }));
  assert.ok(bad({ kind: "signal", signal: "session-errored", item: "a/b" }));
  // Every kind the editor offers is one the backend knows.
  const rust = fs.readFileSync(path.join(__dirname, "../../src/domain/keeper.rs"), "utf8");
  for (const kind of k.KEEPER_KINDS) {
    const variant = kind.id.charAt(0).toUpperCase() + kind.id.slice(1);
    assert.ok(new RegExp(`^\\s+${variant}\\b`, "m").test(rust), kind.id);
  }
});

test("a call line says where its reply went", () => {
  const sent = { id: "c", state: "sent", source: "github", from: "ana", reason: "/keeper on o/r#4", replyTo: "o/r#4", at: 1 };
  assert.equal(k.callLine(sent, 2).text, "GitHub from ana · /keeper on o/r#4");
  assert.equal(k.callLine(sent, 2).reply, "↩ reply goes to o/r#4");
  assert.equal(k.callLine({ ...sent, replied: "posted" }, 2).reply, "↩ replied to o/r#4");
  const failed = k.callLine({ ...sent, replied: "not posted: 403" }, 2);
  assert.equal(failed.reply, "↩ not posted: 403");
  assert.ok(failed.replyFailed);
  assert.equal(k.callLine({ id: "x", state: "sent", source: "you" }, 2).reply, "");
});

test("an item's keepers say what they watch it for", () => {
  const lines = k.itemKeeperLines([
    { id: "ci", name: "CI", watching: ["ci-failing", "handback"] },
    { id: "b", name: "Brief", watching: [] },
  ]);
  assert.equal(lines[0].text, "watches it: when a PR's checks fail, when an agent hands an item back");
  assert.equal(lines[1].watching, false);
  assert.ok(!k.ITEM_SIGNALS.some((s) => s.id === "session-errored"));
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
  for (const name of ["keeperCard", "wakeDraft", "wakeFromDraft", "sidebarKeeperRows", "KEEPER_TEMPLATES", "KEEPER_SIGNALS", "KEEPER_PERMISSIONS", "KEEPER_DAYS", "KEEPER_KINDS", "ITEM_SIGNALS", "reportChoices", "itemKeeperLines"]) {
    assert.ok(app.includes(name), `${name} is read by app.js`);
    assert.notEqual(window[name], undefined, `${name} is published`);
  }
});

test("the phone page shows keepers through the desktop's own model", () => {
  const dist = path.join(__dirname, "..", "dist");
  const page = fs.readFileSync(path.join(dist, "remote", "index.html"), "utf8");
  const js = fs.readFileSync(path.join(dist, "remote", "remote.js"), "utf8");
  const rs = fs.readFileSync(path.join(__dirname, "..", "src-tauri", "src", "remote.rs"), "utf8");
  assert.match(page, /<script src="keepers\.js"><\/script>/);
  assert.match(rs, /"\/remote\/keepers\.js"/);
  assert.match(js, /keeperCard\(v, data\.sessions/);
  // Call and pause are actions: offered only when the desktop allows them.
  assert.match(js, /const may = actionsOn\(\);/);
  for (const route of ["/call`", "/pause`"]) assert.ok(js.includes(route), route);
});
