// node --test gui/tests/ — the Resources dialog's model: sizes, the bar, the
// tree's order, what each row offers, and the Disk space list and report.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const R = require("../dist/resources.js");

const GB = 1 << 30;
const MB = 1 << 20;
const row = (name, bytes, cpu, extra = {}) => ({ id: name, name, detail: "", agent: true, status: "Waiting", bytes, cpu, procs: [{ pid: 1, name: "claude", bytes, cpu, root: true }], more: 0, dead: false, ...extra });

test("sizes and CPU read plainly", () => {
  assert.equal(R.resSize(3 * GB / 2), "1.5 GB");
  assert.equal(R.resSize(340 * MB), "340 MB");
  assert.equal(R.resSize(10), "1 KB");
  assert.equal(R.resSize(0), "0 KB");
  assert.equal(R.resSize(null), "");
  assert.equal(R.resCpu(0), "0%");
  assert.equal(R.resCpu(0.4), "<1%");
  assert.equal(R.resCpu(16.4), "16%");
});

test("the bar shares the machine's memory", () => {
  const bar = R.resourcesBar({ totalBytes: 36 * GB, clashBytes: 2 * GB, agentsBytes: 9 * GB, terminalsBytes: 0 });
  assert.equal(bar.used, "11.0 GB of 36.0 GB");
  assert.equal(bar.parts[1].label, "Agents");
  assert.equal(Math.round(bar.parts[1].pct), 25);
  assert.equal(R.resourcesBar({ totalBytes: 0, clashBytes: MB, agentsBytes: MB, terminalsBytes: 0 }).used, "2 MB");
});

test("the tree sorts by memory or CPU, heaviest first", () => {
  const s = {
    groups: [
      { label: "small", bytes: MB, cpu: 50, rows: [row("a", MB, 50)] },
      { label: "big", bytes: 3 * GB, cpu: 1, rows: [row("light", GB, 1), row("heavy", 2 * GB, 0)] },
    ],
  };
  const mem = R.resourcesTree(s, "mem");
  assert.deepEqual(mem.map((g) => g.label), ["big", "small"]);
  assert.deepEqual(mem[0].rows.map((r) => r.name), ["heavy", "light"]);
  assert.deepEqual(R.resourcesTree(s, "cpu").map((g) => g.label), ["small", "big"]);
  assert.deepEqual(s.groups[0].label, "small", "the snapshot itself is untouched");
});

test("each row offers what can be done to it", () => {
  assert.deepEqual(R.resourceRowActions(row("a", 1, 0)).map((a) => a.act), ["open", "stash", "reload"]);
  assert.deepEqual(R.resourceRowActions(row("t", 1, 0, { agent: false }), true).map((a) => a.act), ["open", "close"]);
  assert.deepEqual(R.resourceRowActions(row("t", 1, 0, { agent: false })).map((a) => a.act), ["close"], "no tab to show");
  assert.deepEqual(R.resourceRowActions(row("d", 0, 0, { dead: true })).map((a) => a.act), ["close"]);
  assert.equal(R.resourceRowLine(row("a", 1, 0, { detail: "keeper ci", more: 2 })), "keeper ci · 3 processes");
  assert.equal(R.resourceRowLine(row("t", 1, 0, { agent: false })), "terminal");
});

const spot = (id, kind, bytes, extra = {}) => ({ id, kind, label: id, path: "", bytes, upTo: false, removable: true, reason: "why", ...extra });

test("the disk list groups by kind, removable and heaviest first, and totals the pick", () => {
  const preview = { root: "/w", candidates: [{ path: "/w/app-worktrees/x", branch: "feat/x", removable: true, reason: "clean and pushed", bytes: GB }, { path: "/w/app-worktrees/y", branch: "", removable: false, reason: "3 uncommitted", bytes: 2 * GB }] };
  const spots = [
    ...R.worktreeSpots(preview),
    spot("build:target:/w/app", "build", 2 * GB),
    spot("build:node_modules:/w/web", "build", 3 * GB, { removable: false, reason: "in use by Spec 26" }),
    spot("cache:pnpm", "cache", 10 * GB, { upTo: true }),
    spot("docker:images", "docker", GB, { upTo: true }),
  ];
  assert.equal(spots[0].label, "app-worktrees/x");
  assert.equal(spots[1].reason, "detached · 3 uncommitted");
  const picked = new Set(["build:target:/w/app", "cache:pnpm", "build:node_modules:/w/web"]);
  const m = R.spaceModel(spots, picked);
  assert.deepEqual(m.sections.map((s) => s.title), ["Worktrees", "Build output", "Package caches", "Docker"]);
  assert.deepEqual(m.sections[0].items.map((i) => i.removable), [true, false], "removable first");
  assert.equal(m.sections[1].items[1].checked, false, "a spot in use is never ticked");
  assert.equal(m.sections[2].items[0].size, "up to 10.0 GB");
  assert.equal(m.count, 2);
  assert.equal(m.amount, "2.0 GB, up to 12.0 GB");
  assert.equal(m.available, "3.0 GB, up to 14.0 GB");
  assert.equal(R.spaceModel([], new Set()).empty.startsWith("Nothing to free"), true);
});

test("a pick splits between the worktree cleanup and the disk cleaners", () => {
  assert.deepEqual(R.spaceSplit(["worktree:/w/a", "cache:go", "docker:builder"]), { worktrees: ["/w/a"], spots: ["cache:go", "docker:builder"] });
});

test("a run says what it freed and what it could not", () => {
  const spots = [spot("worktree:/w/a", "worktree", GB, { label: "a" }), spot("cache:go", "cache", 0, { label: "Go build cache" }), spot("docker:builder", "docker", 0, { label: "Docker build cache" })];
  const r = R.spaceReport({ removed: ["/w/a"], kept: [], failed: [] }, { freed: [["cache:go", 512 * MB]], failed: [["docker:builder", "Docker is not running"]] }, spots);
  assert.equal(r.toast, "Freed 1.5 GB from 2 places · 1 not freed");
  assert.equal(r.failures, "Some could not be freed:\n\nDocker build cache: Docker is not running");
  assert.equal(R.spaceReport(null, { freed: [["cache:go", null]], failed: [] }, spots).failures, null);
});
