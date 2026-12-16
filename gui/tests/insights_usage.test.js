// node --test gui/tests/ — the Usage tab's pure model (gui/dist/insights-usage.js).
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const U = require("../dist/insights-usage.js");

const REPORT = (() => {
  const root = {};
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "harness", "fixtures.js"), "utf8"), { window: root });
  return root.HarnessFixtures.usage;
})();

test("figures read the way the CLI prints them", () => {
  assert.equal(U.usageMoney(0), "$0.00");
  assert.equal(U.usageMoney(0.004), "under $0.01");
  assert.equal(U.usageMoney(12.345), "$12.35");
  assert.equal(U.usageMoney(5014.4), "$5,014");
  assert.deepEqual([999, 1500, 2_400_000, 13_010_000_000].map(U.usageCount), ["999", "1.5K", "2.4M", "13.01B"]);
  assert.deepEqual([0, 20000, 61000, 3 * 3600000 + 5 * 60000].map(U.usageDuration), ["0 min", "under a minute", "1 min", "3 h 05 min"]);
  assert.equal(U.usageMoney("nonsense"), "$0.00");
});

test("the period picker always holds the period in use", () => {
  assert.deepEqual(U.usagePeriods(14).map((p) => [p.days, p.on]), [[7, false], [14, true], [30, false], [60, false], [90, false]]);
  assert.deepEqual(U.usagePeriods(21).map((p) => p.days), [7, 14, 21, 30, 60, 90]);
});

test("tiles carry the headline figures and how the tokens were paid", () => {
  const tiles = Object.fromEntries(U.usageTiles(REPORT).map((t) => [t.id, t]));
  assert.equal(tiles.sessions.value, "64");
  assert.equal(tiles.sessions.hint, "on 10 days");
  assert.equal(tiles.prompts.hint, "6.4 a session");
  assert.equal(tiles.time.hint, "3 h 06 min a working day");
  assert.equal(tiles.tokens.value, "425.0M");
  assert.match(tiles.tokens.hint, /94% read from cache/);
  assert.equal(tiles.cost.value, "$171");
  assert.equal(tiles.cost.hint, "$38.20 (22%) by subagents");
  assert.equal(tiles.billing.value, "91%");
  assert.equal(tiles.billing.hint, "Subscription · $15.10 billed to API keys");
});

test("an API-only period leads with the API share", () => {
  const api = { ...REPORT, byBilling: [{ key: "api", label: "API", cost: 4, tokens: 10 }, { key: "unknown", label: "Not recorded", cost: 1, tokens: 2 }] };
  const b = U.usageBilling(api);
  assert.equal(b.value, "80%");
  assert.equal(b.hint, "API · Not recorded 20%");
  assert.equal(U.usageBilling({ byBilling: [] }), null);
});

test("each breakdown scales its bars to its own largest row", () => {
  const tables = U.usageTables(REPORT);
  assert.deepEqual(tables.map((t) => t.id), ["agent", "provider", "billing", "model", "project", "kind", "job", "item", "workspace"]);
  const items = tables.find((t) => t.id === "item").rows;
  assert.deepEqual([items[0].label, items[0].value], ["Auth refactor", "$41.90"]);
  assert.equal(tables.find((t) => t.id === "workspace").rows[2].label, "No workspace");
  const agents = tables[0].rows;
  assert.equal(agents[0].bar, 1);
  assert.equal(agents[0].value, "$153");
  assert.equal(agents[0].share, "89%");
  assert.equal(agents[0].facts, "51 sessions · 398.0M tokens · 27 h 00 min");
  assert.ok(agents[2].bar > 0 && agents[2].bar < 0.05);
  assert.equal(agents[2].facts, "4 sessions · 5.0M tokens", "no working time recorded: none shown");
  assert.deepEqual(U.usageTables({ ...REPORT, byJob: [] }).map((t) => t.id).includes("job"), false);
});

test("with nothing priced, bars and values measure tokens", () => {
  const free = { ...REPORT, totals: { ...REPORT.totals, cost: 0 } };
  assert.equal(U.usageMeasure(free), "tokens");
  assert.equal(U.usageTables(free)[0].rows[0].value, "398.0M");
  assert.equal(U.usageDays(free).measure, "tokens");
});

test("days and the rhythm are columns scaled to their highest", () => {
  const days = U.usageDays(REPORT);
  assert.equal(days.bars.length, 15);
  assert.equal(Math.max(...days.bars.map((b) => b.height)), 1);
  assert.ok(days.bars.some((b) => b.height === 0 && b.title.endsWith(": nothing")), "a day off is listed, empty");
  assert.ok(days.bars[0].tick && days.bars[14].tick, "the first and last day are named");
  const r = U.usageRhythm(REPORT);
  assert.equal(r.hours.length, 24);
  assert.equal(r.weekdays.length, 7);
  assert.equal(r.weekdays[0].height, 1);
  assert.match(r.busiest, /is your busiest hour, Mon your busiest day/);
});

test("session lists say what, where and how much; the longest ranks on time", () => {
  const lists = U.usageSessions(REPORT);
  assert.deepEqual(lists.map((l) => l.id), ["costliest", "cheapest", "longest"]);
  const top = lists[0].rows[0];
  assert.equal(top.value, "$41.30");
  assert.equal(top.facts, "~/code/app · Workflow rounds · claude-opus-5-5 · 96.0M tokens · 5 h 12 min · 58 prompts");
  assert.equal(lists[2].rows[0].value, "5 h 12 min");
  assert.deepEqual(U.usageSessions({}), []);
});

test("the spread, the unpriced note and the empty check", () => {
  const cost = U.usageSpread(REPORT)[0];
  assert.deepEqual([cost.min, cost.median, cost.avg, cost.p90, cost.max], ["$0.02", "$0.81", "$2.68", "$6.40", "$41.30"]);
  assert.match(U.usageUnpriced(REPORT), /local\/qwen \(1\.2M tokens\) — no list price is known for it/);
  assert.equal(U.usageUnpriced({}), "");
  assert.equal(U.usageEmpty(REPORT), false);
  assert.equal(U.usageEmpty({}), true);
  assert.ok(U.usageHeadline(REPORT).includes(" to "));
});
