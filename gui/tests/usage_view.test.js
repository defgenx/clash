// node --test gui/tests/ — the Usage view (usage-view.js), its two hosts and
// the suggestion card both pages draw (insight-card.js).
//
// The desktop (app/insights.js `insightsUsageHost`) and the phone (remote.js
// `usageHost`) each hand the view a host; a name one of them lacks fails only
// when the tab opens, in a webview with no console.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { extractFunction, stubEl, descendants } = require("./extract-fn.js");

const DIST = path.join(__dirname, "..", "dist");
const read = (f) => fs.readFileSync(path.join(DIST, f), "utf8");
const APP = require("./app-src").appSource();
const REMOTE = read("remote/remote.js");
const FIXTURES = (() => {
  const root = {};
  vm.runInNewContext(read("../harness/fixtures.js"), { window: root });
  return root.HarnessFixtures;
})();

/// The object literal that follows `marker` in `src`, by brace matching.
function literalAfter(src, marker) {
  const at = src.indexOf(marker);
  assert.ok(at >= 0, `${marker} must exist`);
  let i = src.indexOf("{", at);
  const start = i;
  for (let depth = 0; i < src.length; i++) {
    if (src[i] === "{") depth++;
    else if (src[i] === "}" && --depth === 0) break;
  }
  return src.slice(start, i + 1);
}

/// A page with the view loaded: its timers held, not run.
function page({ hidden = false } = {}) {
  const timers = [];
  const listeners = {};
  const sb = {
    timers,
    listeners,
    document: {
      hidden,
      createElement: (t) => stubEl(t),
      createTextNode: (t) => ({ textContent: String(t) }),
      addEventListener: (type, fn) => (listeners[type] = fn),
      removeEventListener: (type) => delete listeners[type],
    },
    setTimeout: (fn, ms) => timers.push({ fn, ms }),
    clearTimeout: () => {},
    Date,
    JSON,
  };
  sb.window = sb;
  vm.createContext(sb);
  for (const f of ["insights-usage.js", "usage-view.js", "insight-card.js"]) vm.runInContext(read(f), sb);
  return sb;
}
const settle = async () => {
  for (let i = 0; i < 3; i++) await new Promise((r) => setImmediate(r));
};
const texts = (root) => descendants(root).map((e) => e.textContent).filter(Boolean);
const button = (root, label) => descendants(root).find((e) => e.tagName === "BUTTON" && (e.textContent === label || texts(e).join("") === label));

function host(over = {}) {
  const calls = [];
  return {
    calls,
    read: async (ask, filter) => (calls.push(["read", JSON.parse(JSON.stringify({ ask, filter }))]), FIXTURES.usage),
    readLive: async (filter) => (calls.push(["live", JSON.parse(JSON.stringify(filter))]), FIXTURES.usageLive),
    defaultDays: () => 30,
    listed: () => false,
    openSession: () => {},
    ...over,
  };
}

test("both hosts give the view everything UsageView.HOST names", () => {
  const { UsageView } = page();
  assert.deepEqual([...UsageView.HOST], ["read", "readLive", "defaultDays", "listed", "openSession"]);
  const hosts = {
    desktop: literalAfter(extractFunction(APP, "insightsUsageHost"), "return"),
    phone: literalAfter(REMOTE, "const usageHost ="),
  };
  for (const [who, src] of Object.entries(hosts)) {
    for (const k of UsageView.HOST) assert.match(src, new RegExp(`(^|[\\s{,])${k}\\s*[:,(\\n}]`), `the ${who}'s host lacks ${k}`);
  }
});

test("a host that lacks a name is refused when the view is made", () => {
  const { UsageView } = page();
  assert.throws(() => UsageView.create({ read() {} }), /lacks readLive/);
});

test("the view opens on the host's period and reads it once", async () => {
  const sb = page();
  const h = host();
  const v = sb.UsageView.create(h);
  const root = stubEl();
  v.mount(root);
  v.refresh(false);
  await settle();
  assert.deepEqual(h.calls.map(([, a]) => a.ask), [{ days: 30 }], "a second ask for what is being read waits for it");
  assert.ok(texts(root).includes("Day by day"));
  assert.equal(v.state().range, 30);
});

test("a failed read keeps the toolbar and says why", async () => {
  const sb = page();
  const v = sb.UsageView.create(host({ read: async () => Promise.reject("Another usage read is running on that clash") }));
  const root = stubEl();
  v.mount(root);
  await settle();
  assert.ok(texts(root).some((x) => x.includes("Another usage read is running")));
  assert.ok(button(root, "Refresh") && button(root, "Live"), "the time control stays to try again");
});

test("Live polls every 5 s, keeps what it shows on a null answer, and stops", async () => {
  const sb = page();
  let answer = FIXTURES.usageLive;
  const h = host({ readLive: async () => answer });
  const v = sb.UsageView.create(h);
  const root = stubEl();
  v.mount(root);
  v.setRange("live");
  await settle();
  assert.equal(sb.timers.at(-1).ms, 5000);
  assert.ok(texts(root).includes("Spending now"));
  answer = null;
  await sb.timers.at(-1).fn();
  await settle();
  assert.ok(texts(root).includes("Spending now"), "a busy machine's null answer keeps the figures");
  const before = sb.timers.length;
  v.stop();
  await sb.timers.at(-1).fn();
  assert.equal(sb.timers.length, before, "a stopped view schedules nothing");
  assert.equal(v.state().live, false);
});

test("a hidden page reads nothing live, only schedules the next look", async () => {
  const sb = page({ hidden: true });
  const h = host();
  const v = sb.UsageView.create(h);
  v.mount(stubEl());
  v.setRange("live");
  await settle();
  assert.ok(!h.calls.some(([c]) => c === "live"));
  assert.equal(sb.timers.at(-1).ms, 5000);
});

test("a menu closes on a press outside it, not on one inside", async () => {
  const sb = page();
  const overlay = [];
  const v = sb.UsageView.create(host({ overlay: (open) => overlay.push(open) }));
  const root = stubEl();
  v.mount(root);
  await settle();
  v.openMenu("model");
  const wrap = descendants(root).find((e) => e.className === "usage-dd-wrap" && descendants(e).some((x) => x.className === "usage-menu"));
  sb.listeners.pointerdown({ target: { closest: () => wrap } });
  assert.equal(v.state().menu, "model", "a press in the menu keeps it");
  sb.listeners.pointerdown({ target: { closest: () => null } });
  assert.equal(v.state().menu, "");
  assert.deepEqual(overlay, [true, false]);
});

/// A host with a bottom sheet, as the phone gives it.
function sheetHost(over = {}) {
  const sheets = [];
  const h = host({
    pullToRefresh: true,
    sheet: (title, fill, closed) => {
      const node = stubEl();
      const s = { title, node, closed, open: true };
      sheets.push(s);
      fill(node);
      return () => {
        if (!s.open) return;
        s.open = false;
        closed();
      };
    },
    ...over,
  });
  h.sheets = sheets;
  return h;
}

test("with a sheet, the filters are one button and their chips; the sheet lists them all", async () => {
  const sb = page();
  const h = sheetHost();
  const v = sb.UsageView.create(h);
  const root = stubEl();
  v.mount(root);
  await settle();
  assert.ok(!descendants(root).some((e) => e.className === "usage-filters"), "no panel in the page");
  assert.ok(!button(root, "Refresh"), "the page pulls to refresh");
  const open = descendants(root).find((e) => (e.className || "").startsWith("usage-fbtn"));
  open.onclick();
  open.onclick();
  assert.equal(h.sheets.length, 1, "a second tap while it is open opens nothing more");
  const sheet = h.sheets[0];
  assert.equal(sheet.title, "Filters");
  const labels = descendants(sheet.node).filter((e) => e.className === "usage-filter-label").map((e) => e.textContent);
  assert.deepEqual(labels, ["Billing", "Agent CLI", "Provider", "Model", "Project", "Kind of work", "Workspace"]);
  const omp = descendants(sheet.node).find((e) => e.tagName === "BUTTON" && (e.className || "").startsWith("usage-pill") && e.textContent === "OMP");
  omp.onclick();
  await settle();
  assert.deepEqual(h.calls.at(-1)[1].filter.agent, ["omp"]);
  const model = descendants(sheet.node).find((e) => e.tagName === "BUTTON" && (e.className || "").startsWith("usage-menu-row") && texts(e).includes("claude-opus-5-5"));
  assert.ok(model, "the sheet repaints with the filter; a long dimension lists its rows");
  model.onclick();
  await settle();
  assert.deepEqual(h.calls.at(-1)[1].filter.model, ["claude-opus-5-5"]);
  assert.ok(button(root, "Agent CLI: OMP ×") && button(root, "Model: claude-opus-5-5 ×"), "the strip carries a chip per kept value");
  const count = descendants(root).find((e) => e.className === "usage-fbtn-count");
  assert.equal(count.textContent, "2");
  button(sheet.node, "Done").onclick();
  assert.equal(sheet.open, false);
  open.onclick();
  assert.equal(h.sheets.length, 2, "closed, the button opens it again");
  v.stop();
  assert.equal(h.sheets[1].open, false, "leaving the view closes the sheet");
});

test("a sheet closed by the page (a swipe, the scrim) can be opened again", async () => {
  const sb = page();
  const h = sheetHost();
  const v = sb.UsageView.create(h);
  const root = stubEl();
  v.mount(root);
  await settle();
  v.openFilters();
  h.sheets[0].open = false;
  h.sheets[0].closed();
  v.openFilters();
  assert.equal(h.sheets.length, 2);
});

test("the per-session spread names each value's column, for the narrow layout", async () => {
  const sb = page();
  const v = sb.UsageView.create(host());
  const root = stubEl();
  v.mount(root);
  await settle();
  const rows = descendants(root).filter((e) => e.className === "usage-spread-row");
  assert.ok(rows.length >= 4);
  const cells = descendants(rows[0]).filter((e) => (e.className || "").startsWith("usage-spread-value"));
  assert.deepEqual(cells.map((c) => c.dataset.h), ["low", "median", "avg", "90%", "high"]);
  assert.ok(cells[1].className.includes("median"));
});

test("the phone's pull to refresh reads the usage again on its Insights tab", () => {
  const at = REMOTE.indexOf("const ptrEnd");
  assert.ok(at > 0);
  assert.match(REMOTE.slice(at, at + 1500), /usageView\.refresh\(\)/);
});

const CARD = {
  identity: "skill:x",
  kind: "skill",
  kindLabel: "Skill",
  glyph: "✎",
  title: "A skill",
  why: "Why",
  saves: "time",
  evidence: { line: "4 times", about: "", examples: ["one"] },
  confidence: { id: "high", label: "High" },
  action: { label: "Install skill", does: "Installs it", problem: null },
};

test("a card draws the page's handlers; locked, every button is off", () => {
  const sb = page();
  const did = [];
  const on = { act: (b) => did.push(["act", b.textContent]), done: () => did.push(["done"]), dismiss: () => did.push(["dismiss"]) };
  const card = sb.insightCardNode(CARD, on);
  for (const label of ["Install skill", "Done already", "Dismiss…"]) button(card, label).onclick();
  assert.deepEqual(did, [["act", "Install skill"], ["done"], ["dismiss"]]);
  const locked = sb.insightCardNode(CARD, { ...on, locked: "Needs Allow actions" });
  const buttons = descendants(locked).filter((e) => e.tagName === "BUTTON");
  assert.equal(buttons.length, 3);
  assert.ok(buttons.every((b) => b.disabled && b.title === "Needs Allow actions"));
  const noAct = sb.insightCardNode(CARD, { ...on, act: null, actNote: "Do it from the desktop" });
  assert.ok(!button(noAct, "Install skill") && texts(noAct).includes("Do it from the desktop"));
  const broken = sb.insightCardNode({ ...CARD, action: { ...CARD.action, problem: "its draft is missing" } }, on);
  assert.ok(button(broken, "Install skill").disabled);
  assert.ok(texts(broken).some((x) => x.includes("its draft is missing")));
});
