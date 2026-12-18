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

const LIVE = (() => {
  const root = {};
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "harness", "fixtures.js"), "utf8"), { window: root });
  return root.HarnessFixtures.usageLive;
})();
const NONE = { billing: [], agent: [], provider: [], model: [], project: [], kind: [], workspace: [] };

test("a filter has every dimension, and every value ticked is no filter", () => {
  assert.deepEqual(U.usageFilterOf(null), NONE);
  assert.deepEqual(U.usageFilterOf({ model: ["a"], nonsense: ["x"], kind: "you" }), { ...NONE, model: ["a"] }, "unknown or malformed fields are dropped");
  assert.ok(U.usageFilterEmpty({}) && !U.usageFilterEmpty({ agent: ["omp"] }));
  assert.deepEqual(U.usageFilterSet({}, "billing", ["api", "api"]).billing, ["api"]);
  assert.deepEqual(U.usageFilterSet({}, "billing", ["api", "subscription"], ["subscription", "api"]).billing, []);
  const on = U.usageFilterToggle({}, "project", "~/a");
  assert.deepEqual(on.project, ["~/a"]);
  assert.deepEqual(U.usageFilterToggle(on, "project", "~/a").project, []);
  assert.equal(U.usageFilterKey({ agent: ["omp"] }), U.usageFilterKey({ ...NONE, agent: ["omp"] }), "one spelling per filter");
});

test("the filter menus offer each dimension with two values or more", () => {
  const bar = U.usageFilterBar(REPORT.facets, { billing: ["api"] });
  assert.deepEqual(bar.map((g) => g.dim), ["billing", "agent", "provider", "model", "project", "kind", "workspace"]);
  const billing = bar[0];
  assert.ok(billing.active && billing.pills, "billing's few values are pills");
  assert.equal(bar.find((g) => g.dim === "kind").pills, false, "a long dimension opens a menu");
  assert.equal(billing.summary, "API");
  assert.deepEqual(JSON.parse(JSON.stringify(billing.options.map((o) => [o.key, o.on, o.value]))), [["subscription", false, "$156"], ["api", true, "$15.10"]]);
  assert.equal(bar.find((g) => g.dim === "agent").summary, "All", "nothing chosen: every value counts");
  assert.equal(bar.find((g) => g.dim === "workspace").options[2].label, "No workspace");
  const single = U.usageFilterBar({ ...REPORT.facets, provider: [REPORT.facets.provider[0]] }, {});
  assert.ok(!single.some((g) => g.dim === "provider"), "one value is nothing to filter on");
  const gone = U.usageFilterBar(REPORT.facets, { model: ["old-model"] }).find((g) => g.dim === "model");
  assert.ok(gone.options.some((o) => o.key === "old-model" && o.on), "a chosen value the period lacks is still there to take off");
  assert.equal(gone.summary, "old-model");
  assert.deepEqual(
    U.usageFilterChips(REPORT.facets, { agent: ["omp"], workspace: [""] }).map((c) => c.label),
    ["Agent CLI: OMP", "Workspace: No workspace"]
  );
  const two = U.usageFilterBar(REPORT.facets, { kind: REPORT.facets.kind.slice(0, 2).map((v) => v.key) }).find((g) => g.dim === "kind");
  assert.equal(two.summary, `2 of ${REPORT.facets.kind.length}`);
});

test("one time control: Live, a day, then the periods", () => {
  assert.deepEqual(U.usageRanges(14).map((r) => r.id), ["live", "day", 7, 14, 30, 60, 90]);
  assert.deepEqual(U.usageRanges(21).map((r) => r.label), ["Live", "Day", "7 d", "14 d", "21 d", "30 d", "60 d", "90 d"], "the settings' own period is one of them");
  assert.ok(U.usageRanges(14).every((r) => r.title));
});

test("a day steps back to 90 days ago and forward to today, never past", () => {
  const today = "2026-12-18";
  const t = U.usageDayStep(today, today);
  assert.deepEqual([t.prev, t.next], ["2026-12-17", ""], "nothing after today");
  assert.match(t.title, /^Today, /);
  const mid = U.usageDayStep("2026-03-01", "2026-12-18", 400);
  assert.deepEqual([mid.prev, mid.next], ["2026-02-28", "2026-03-02"], "across a month's end");
  assert.ok(!/^Today/.test(mid.title));
  const oldest = U.usageDayStep("2026-09-20", today);
  assert.equal(oldest.prev, "", "the 90th day back is the last");
  assert.equal(U.usageDayStep("2026-09-21", today).prev, "2026-09-20");
  assert.equal(U.usageLocalDate(new Date(2026, 11, 18, 23, 30).getTime()), "2026-12-18", "a local date, not UTC's");
});

test("breakdown rows name the filter a click sets; the folded rest names none", () => {
  const report = { ...REPORT, byModel: [...REPORT.byModel, { key: "other", label: "4 more", sessions: 1, tokens: 1, cost: 0.1, share: 0 }] };
  const tables = Object.fromEntries(U.usageTables(report).map((t) => [t.id, t]));
  assert.deepEqual(tables.model.rows[0].filter, { dim: "model", key: "claude-opus-5-5" });
  assert.equal(tables.model.rows.at(-1).filter, null);
  assert.equal(tables.agent.dim, "agent");
  assert.ok(tables.job.rows.every((r) => r.filter === null), "a job is no filter dimension");
});

test("one day hour by hour", () => {
  const worked = REPORT.days.filter((d) => d.sessions);
  const last = worked.at(-1);
  const h = U.usageHours(REPORT, "");
  assert.equal(h.date, last.date, "no day asked: the latest day with work");
  assert.equal(h.bars.length, 24);
  assert.equal(h.bars[3].tick, "03");
  assert.match(h.peak, /^busiest 11:00–12:00/);
  const sum = REPORT.hourly.filter((x) => x.time.startsWith(last.date)).reduce((a, x) => a + x.cost, 0);
  assert.equal(h.total, U.usageMoney(sum));
  assert.equal(h.bars[2].title, "02:00: nothing");
  assert.equal(U.usageHourDay(REPORT, "1999-01-01"), last.date, "a day out of the period falls back");
  assert.equal(U.usageHours({ days: [] }, "").peak, "nothing that day");
});

test("the live view: the pace, the last hour by minute and who is spending", () => {
  const v = U.usageLive(LIVE);
  assert.equal(v.measure, "cost");
  assert.equal(v.empty, false);
  const tiles = Object.fromEntries(v.tiles.map((t) => [t.id, t]));
  assert.equal(tiles.recent.value, U.usageMoney(LIVE.recent.cost));
  assert.equal(tiles.pace.value, `${U.usageMoney(LIVE.recent.cost * 12)} an hour`);
  assert.equal(tiles.sessions.value, "2");
  assert.equal(v.bars.length, 60);
  assert.ok(v.bars[59].now && v.bars[59].tick === "now" && !v.bars[58].now);
  assert.ok(v.sessions[0].hot && !v.sessions[2].hot, "only a session that spent in the last 5 minutes is hot");
  assert.equal(v.sessions[0].when, "8 s ago");
  assert.equal(v.sessions[2].when, "22 min ago");
  assert.match(v.sessions[0].facts, /claude-opus-5-5 · Subscription · ~\/code\/app/);
  const idle = U.usageLive({ ...LIVE, recent: { sessions: 0, requests: 0, tokens: 0, cost: 0 }, lastHour: { sessions: 0, requests: 0, tokens: 0, cost: 0 } });
  assert.equal(idle.empty, true);
  assert.equal(idle.measure, "tokens");
  assert.equal(idle.tiles.find((t) => t.id === "pace").value, "idle");
  assert.equal(U.usageLive(null), null);
  assert.deepEqual([0, 4000, 40000, 90000, 7200000].map(U.usageAgo), ["just now", "just now", "40 s ago", "2 min ago", "2 h ago"]);
});
