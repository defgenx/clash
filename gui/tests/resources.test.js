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

const snap = (over = {}) => ({
  totalBytes: 32 * GB,
  clashBytes: 400 * MB,
  agentsBytes: 2 * GB,
  terminalsBytes: 100 * MB,
  clashCpu: 20,
  machineCpu: 300,
  cpus: 10,
  groups: [{ key: "app", name: "app", bytes: 2 * GB, cpu: 80, rows: [row("a", 2 * GB, 80, { procs: [{ pid: 1, name: "claude", bytes: GB, cpu: 60 }, { pid: 2, name: "node", bytes: GB, cpu: 20 }], more: 3 }), row("gone", 0, 0, { dead: true })] }],
  ...over,
});

test("the pulse reads clash's share of every core and of the memory", () => {
  const p = R.resPulse(snap());
  assert.equal(p.cpu, 100);
  assert.equal(p.cpuPct, 10);
  assert.equal(p.machinePct, 30);
  assert.equal(p.cpuText, "10%");
  assert.equal(p.memText, "2.5 GB");
  assert.equal(p.tone, "calm");
  assert.match(p.title, /10% CPU of 10 cores, 2\.5 GB of 32\.0 GB memory · the machine: 30% CPU/);
  assert.equal(R.resPulse(snap({ clashCpu: 0.5, groups: [] })).cpuText, "<1%");
  assert.equal(R.resPulse(snap({ clashCpu: 400, groups: [] })).tone, "busy");
  assert.equal(R.resPulse(snap({ totalBytes: 3 * GB })).tone, "hot");
  // An answer without a core count reads one core and names none.
  const one = R.resPulse(snap({ cpus: 0, groups: [], clashCpu: 50 }));
  assert.equal(one.cpuPct, 50);
  assert.doesNotMatch(one.title, /cores/);
});

test("the history keeps the last samples and only live terminals", () => {
  let h = null;
  for (let i = 0; i < 5; i++) h = R.resRecord(h, snap(), i, 3);
  assert.deepEqual(h.totals.map((t) => t.at), [2, 3, 4]);
  assert.equal(h.totals[0].cpu, 10);
  assert.equal(h.totals[0].machine, 30);
  assert.deepEqual(Object.keys(h.rows), ["a"]);
  assert.equal(h.rows.a.length, 3);
  // A terminal that went away loses its series.
  h = R.resRecord(h, snap({ groups: [] }), 5, 3);
  assert.deepEqual(h.rows, {});
  assert.equal(R.RES_HISTORY, 40);
});

test("a sparkline is scaled to its peak or the given ceiling", () => {
  assert.equal(R.sparkPath([1], 10, 10), "");
  assert.equal(R.sparkPath([0, 2], 10, 10), "M0.0,9.0 L10.0,1.0");
  assert.equal(R.sparkPath([0, 2], 10, 10, 4), "M0.0,9.0 L10.0,5.0");
  assert.equal(R.sparkPath([0, 2], 10, 10, 0, true), "M0.0,9.0 L10.0,1.0 L10,10 L0,10 Z");
  assert.equal(R.sparkPath([0, 0], 10, 10), "M0.0,9.0 L10.0,9.0");
});

test("a session's card shows its own share, heaviest processes first", () => {
  const s = snap();
  assert.equal(R.resRowOf(s, "a").name, "a");
  assert.equal(R.resRowOf(s, "nope"), null);
  assert.equal(R.resRowOf(null, "a"), null);
  const h = R.resRecord(R.resRecord(null, s, 1), s, 2);
  const v = R.sessionResView(s, h, "a");
  assert.equal(v.cpuText, "80%");
  assert.equal(v.memText, "2.0 GB");
  assert.equal(v.cpuRing, 80);
  assert.equal(v.memRing, 6.25);
  assert.equal(v.memOf, "of 32.0 GB");
  assert.equal(v.cpuOf, "of one core");
  assert.equal(v.count, "5 processes");
  assert.deepEqual(v.procs.map((p) => [p.name, p.share]), [["claude", 50], ["node", 50]]);
  assert.deepEqual(v.cpuSeries, [80, 80]);
  assert.deepEqual(v.memSeries, [2 * GB, 2 * GB]);
  // Past one core the ring is full and the line says how many.
  const busy = R.sessionResView(snap({ groups: [{ ...s.groups[0], rows: [row("a", GB, 250)] }] }), null, "a");
  assert.equal(busy.cpuRing, 100);
  assert.equal(busy.cpuOf, "2.5 cores");
  assert.equal(busy.count, "1 process");
  assert.deepEqual(busy.cpuSeries, []);
  // Nothing for a session clash runs nothing for, or whose terminal died.
  assert.equal(R.sessionResView(s, h, "gone"), null);
  assert.equal(R.sessionResView(s, h, "nope"), null);
});

test("the footer counts the running sessions against all of them", () => {
  const c = R.sessionCounts([{ is_running: true }, { is_running: false }, { is_running: true }]);
  assert.equal(c.text, "2 active · 3 sessions");
  assert.equal(c.active, 2);
  assert.equal(c.all, 3);
  assert.match(c.title, /2 running a process.*1 stashed or finished/);
  assert.equal(R.sessionCounts([{ is_running: false }]).text, "0 active · 1 session");
  assert.equal(R.sessionCounts(null).text, "0 active · 0 sessions");
});

test("the disk scan shows each stage as it runs, with its count and the time spent", () => {
  let p = R.scanProgress({}, { elapsedMs: 0 });
  assert.deepEqual(p.rows.map((r) => r.state), ["running", "waiting", "waiting", "waiting", "running"]);
  assert.equal(p.rows[0].detail, "starting…");
  assert.equal(p.elapsed, "0 s");

  p = R.scanProgress({ repos: { done: 3, total: 12, label: "clash" } }, { elapsedMs: 4200 });
  assert.equal(p.rows[0].detail, "3 of 12 repositories · clash");
  assert.equal(p.rows[0].pct, 25);
  assert.equal(p.elapsed, "4 s");

  const steps = {
    repos: { done: 12, total: 12, label: "" },
    builds: { done: 20, total: 20, label: "app/target" },
    caches: { done: 0, total: 0, label: "Cargo registry" },
  };
  p = R.scanProgress(steps, { worktrees: true, elapsedMs: 75_000 });
  assert.deepEqual(p.rows.map((r) => r.state), ["done", "done", "running", "waiting", "done"]);
  assert.equal(p.rows[0].detail, "12 repositories");
  assert.equal(p.rows[2].detail, "finding Cargo registry…");
  assert.equal(p.rows[2].pct, null, "a size not known yet is no percentage");
  assert.equal(p.elapsed, "1 min 15 s");

  p = R.scanProgress({ ...steps, docker: { done: 1, total: 1, label: "" } });
  assert.deepEqual(p.rows.slice(0, 4).map((r) => r.state), ["done", "done", "done", "done"]);
});

test("every stage the scan reports has a row", () => {
  const rust = require("node:fs").readFileSync(require("node:path").join(__dirname, "../../src/infrastructure/disk_space.rs"), "utf8");
  const stages = new Set([...rust.matchAll(/step\(progress, "(\w+)"/g), ...rust.matchAll(/, "(\w+)", progress\)/g)].map((m) => m[1]));
  assert.ok(stages.has("repos") && stages.has("builds"));
  assert.deepEqual([...stages].sort(), R.SCAN_STAGES.map((s) => s.key).sort());
});

test("the disk scan outlives the dialog: closing it neither stops nor forgets the scan", () => {
  const app = require("node:fs").readFileSync(require("node:path").join(__dirname, "../dist/app.js"), "utf8");
  const body = (name) => {
    const at = app.indexOf(`function ${name}(`);
    assert.ok(at >= 0, name);
    return app.slice(at, app.indexOf("\n}\n", at));
  };
  // The scan's state is module-level, never on the dialog's `res`.
  assert.match(app, /^const diskScan = \{/m);
  assert.doesNotMatch(body("openResources"), /scan|picked|freeing/);
  assert.doesNotMatch(app, /\bres\.(scan\w*|picked|freeing)\b/);
  // Closing the dialog leaves the scan and its clock running.
  assert.doesNotMatch(body("resClose"), /clearInterval|diskScan/);
  // Reopening shows a scan in flight instead of starting another.
  assert.match(body("resScanDisk"), /if \(diskScan\.scanning\) return/);
  assert.match(body("resShowTab"), /!diskScan\.scanning && \(!diskScan\.scan \|\| diskScan\.error\)/);
  // A scan that ends with the tab closed says so.
  assert.match(body("resScanDisk"), /flashToast\(/);
});
