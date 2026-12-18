// node --test gui/tests/ — the top bar's items (topbar.js) and the live usage
// pill's model (insights-usage.js usagePulse). An item whose element, setting
// row, default or schema row is missing shows or hides nothing, silently.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const DIST = path.join(__dirname, "..", "dist");
const read = (f) => fs.readFileSync(path.join(DIST, f), "utf8");
const HTML = read("index.html");
const SCHEMA = fs.readFileSync(path.join(__dirname, "..", "..", "src", "infrastructure", "config", "schema.rs"), "utf8");
const SETTINGS = read("app/settings.js");
const CORE = read("app/core.js");

const sb = { window: {} };
sb.window = sb;
vm.createContext(sb);
for (const f of ["topbar.js", "insights-usage.js"]) vm.runInContext(read(f), sb);
const { TOPBAR_ITEMS, USAGE_FIGURES, topbarShown, topbarSeparators } = sb.TopbarItems;

test("every top bar item has its elements, a settings row, a default and a schema row", () => {
  const bar = HTML.slice(HTML.indexOf('<div id="topbar-actions">'), HTML.indexOf('<div id="inbox-page"'));
  for (const it of TOPBAR_ITEMS) {
    for (const id of it.els) assert.ok(bar.includes(`id="${id}"`), `${id} is not in the top bar`);
    assert.ok(HTML.includes(`data-key="appearance.topbar_${it.id}"`), `${it.id} has no settings row`);
    assert.match(SETTINGS, new RegExp(`${it.id}: "set-tb-[a-z-]+"`), `${it.id} has no row id`);
    assert.match(CORE, new RegExp(`\\b${it.key}: true,`), `${it.key} has no default`);
    assert.match(SCHEMA, new RegExp(`"appearance\\.topbar_${it.id}",[\\s\\S]{0,200}?\\.gui\\("${it.key}"\\)`), `${it.id} has no schema row`);
  }
  for (const f of USAGE_FIGURES) assert.match(HTML, new RegExp(`<option value="${f.id}">`), f.id);
  assert.match(SCHEMA, /"appearance\.topbar_usage_figure",\s*Kind::Enum\(&\["hour", "pace", "recent"\]\)/);
});

test("an item shows unless its setting says false", () => {
  const it = TOPBAR_ITEMS.find((i) => i.id === "usage");
  assert.equal(topbarShown({}, it), true, "a key never saved shows");
  assert.equal(topbarShown({ tbUsage: true }, it), true);
  assert.equal(topbarShown({ tbUsage: false }, it), false);
});

test("a separator shows only between two shown items, never twice in a row", () => {
  const bar = (spec) => spec.split(" ").map((t) => (t === "|" ? { sep: true } : { shown: t === "x" }));
  assert.deepEqual([...topbarSeparators(bar("x | x | x"))], [true, true]);
  assert.deepEqual([...topbarSeparators(bar("x | o | x"))], [true, false], "an empty group leaves one separator");
  assert.deepEqual([...topbarSeparators(bar("o | x x | o"))], [false, false], "none at either end");
  assert.deepEqual([...topbarSeparators(bar("x | o o | o | x"))], [true, false, false]);
  assert.deepEqual([...topbarSeparators(bar("o | o"))], [false]);
});

const LIVE = (() => {
  const root = {};
  vm.runInNewContext(read("../harness/fixtures.js"), { window: root });
  return root.HarnessFixtures.usageLive;
})();

test("the usage pill shows the chosen figure, its tone and the last 30 minutes", () => {
  const hour = sb.usagePulse(LIVE, "hour");
  assert.equal(hour.value, "$8.31");
  assert.equal(hour.unit, "1 h");
  assert.equal(hour.tone, "on", "an agent spent in the last 5 minutes");
  assert.equal(hour.spark.length, 30);
  assert.ok(hour.spark.every((h) => h >= 0 && h <= 1));
  assert.deepEqual({ ...sb.usagePulse(LIVE, "pace") }.unit, "/h");
  assert.equal(sb.usagePulse(LIVE, "pace").value, "$11.76");
  assert.equal(sb.usagePulse(LIVE, "recent").value, "$0.98");
  assert.equal(sb.usagePulse(LIVE, "nonsense").value, "$8.31", "an unknown figure is the last hour");
  assert.equal(sb.usagePulse(null), null);
});

test("quiet for 5 minutes the pace is idle; quiet for an hour the pill is dim", () => {
  const quiet = { ...LIVE, recent: { cost: 0, tokens: 0, requests: 0, sessions: 0 } };
  const v = sb.usagePulse(quiet, "pace");
  assert.equal(v.value, "idle");
  assert.equal(v.unit, "");
  assert.equal(v.tone, "");
  const none = { ...quiet, lastHour: { cost: 0, tokens: 0, requests: 0, sessions: 0 }, minutes: [] };
  assert.equal(sb.usagePulse(none, "hour").tone, "idle");
});
