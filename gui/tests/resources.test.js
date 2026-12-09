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
  // A kept worktree says why it was kept.
  const kept = R.spaceReport({ removed: [], kept: [["/w/a", "a session works in it"]], failed: [] }, null, spots);
  assert.equal(kept.failures, "Some could not be freed:\n\na: a session works in it");
});

test("freeing shows where it is: a row per place, a bar by bytes, and the time spent", () => {
  const spots = [
    spot("worktree:/w/a", "worktree", 3 * GB, { label: "a" }),
    spot("build:target:/w/b", "build", GB, { label: "b/target" }),
    spot("cache:go", "cache", 0, { label: "Go build cache" }),
  ];
  const job = R.freeJob(spots, 1000);
  let p = R.freeProgress(job, 1000);
  assert.equal(p.title, "Freeing 4.0 GB…");
  assert.equal(p.count, "0 of 3");
  assert.equal(p.pct, 0);
  assert.deepEqual(p.rows.map((r) => [r.state, r.detail]), [["waiting", "3.0 GB"], ["waiting", "1.0 GB"], ["waiting", ""]]);
  // The worktree batch: removed, freeing what the scan measured.
  job.items[0].state = "running";
  assert.equal(R.freeProgress(job, 1000).rows[0].detail, "deleting 3.0 GB…");
  R.freeSettle(job.items[0], { removed: ["/w/a"], kept: [], failed: [] }, null);
  // One build folder at a time: the clean's own measure wins.
  R.freeSettle(job.items[1], null, { freed: [["build:target:/w/b", 512 * MB]], failed: [] });
  p = R.freeProgress(job, 73_000);
  assert.equal(p.count, "2 of 3");
  assert.equal(p.pct, 100, "by bytes: the last place measured nothing");
  assert.equal(p.freed, "3.5 GB freed so far");
  assert.equal(p.elapsed, "1 min 12 s");
  assert.deepEqual(p.rows.map((r) => r.detail).slice(0, 2), ["freed 3.0 GB", "freed 512 MB"]);
  // A failure says why; an unmeasurable clean says done.
  const fail = R.freeSettle({ ...job.items[2] }, null, { freed: [], failed: [["cache:go", "go is not installed"]] });
  assert.deepEqual([fail.state, fail.note], ["failed", "go is not installed"]);
  const unknown = R.freeSettle({ ...job.items[2] }, null, { freed: [["cache:go", null]], failed: [] });
  assert.deepEqual([unknown.state, unknown.freed], ["done", 0]);
  assert.equal(R.freeSettle({ ...job.items[2] }, null, { freed: [], failed: [] }).state, "failed", "no answer is not freed");
  const kept = R.freeSettle({ ...job.items[0] }, { removed: [], kept: [["/w/a", "changed since the scan"]], failed: [] }, null);
  assert.deepEqual([kept.state, R.freeProgress({ ...job, items: [kept] }).rows[0].state], ["kept", "failed"]);
  // Stopping skips what has not started.
  job.stopping = true;
  p = R.freeProgress(job);
  assert.equal(p.title, "Stopping after this one…");
  assert.equal(p.rows[2].detail, "skipped");
});

test("freeing shows its loader in the tab and on the topbar, and outlives the dialog", () => {
  const app = require("node:fs").readFileSync(require("node:path").join(__dirname, "../dist/app.js"), "utf8");
  const body = (name) => {
    const at = app.indexOf(`function ${name}(`);
    assert.ok(at >= 0, name);
    return app.slice(at, app.indexOf("\n}\n", at));
  };
  assert.match(body("paintResDisk"), /if \(diskScan\.free\) \{\s+body\.appendChild\(resFreeProgressEl\(\)\)/);
  assert.match(body("paintResPulseScan"), /diskScan\.free/);
  assert.match(body("resFreeDisk"), /diskScan\.free = job;[\s\S]*resDiskChanged\(\)[\s\S]*for \(const batch of batches\)/);
  assert.match(body("resFreeDisk"), /clearInterval\(diskScan\.freeClock\)/);
  assert.doesNotMatch(body("resClose"), /diskScan/);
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
  assert.match(p.memShort, /^\d+(\.\d)?[KMG]$/, "the folded badge's figure carries no space or label");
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
  const stages = new Set([...rust.matchAll(/step\(progress, "(\w+)"/g), ...rust.matchAll(/, "(\w+)", progress, ctl\)/g)].map((m) => m[1]));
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

const DAY = 86400000;
const NOW = Date.UTC(2026, 11, 8);

test("the shown list carries each row's share, age and staleness, and each section's pick", () => {
  const spots = [
    spot("build:target:/w/a", "build", 4 * GB, { label: "a/target", touched: NOW - 60 * DAY }),
    spot("build:target:/w/b", "build", 2 * GB, { label: "b/target", touched: NOW - 2 * DAY }),
    spot("build:node_modules:/w/c", "build", GB, { label: "c/node_modules", removable: false }),
    spot("cache:go", "cache", GB),
  ];
  const v = R.spaceView(spots, new Set(["build:target:/w/a"]), { now: NOW });
  const build = v.sections[0];
  assert.equal(build.pick, "some");
  assert.deepEqual(build.ids, ["build:target:/w/a", "build:target:/w/b"], "only tickable rows");
  assert.equal(build.items[0].share, 100);
  assert.equal(build.items[1].share, 50);
  assert.equal(build.items[0].stale, true);
  assert.equal(build.items[1].stale, false);
  assert.match(build.items[0].age, /^built 2 mo ago$/);
  assert.equal(v.sections[1].items[0].age, "", "no date, no age");
  const f = R.spaceView(spots, new Set(), { now: NOW, query: "TARGET" });
  assert.deepEqual(f.sections.map((s) => s.items.length), [2]);
  assert.equal(f.hidden, 2);
  assert.equal(R.spaceView(spots, new Set(), { query: "zzz" }).empty, "Nothing matches “zzz”.");
});

test("quick picks cover everything, the stale, the biggest and each build folder kind, without repeats", () => {
  const spots = [
    ...[1, 2, 3, 4, 5, 6].map((n) => spot(`build:target:/w/r${n}`, "build", n * GB, { label: `r${n}/target`, touched: NOW - (n > 4 ? 90 : 1) * DAY })),
    spot("build:node_modules:/w/r1", "build", GB, { label: "r1/node_modules" }),
    spot("cache:go", "cache", 0),
    spot("docker:images", "docker", GB, { removable: false }),
  ];
  const picks = R.spaceQuickPicks(spots, new Set(), NOW);
  assert.deepEqual(picks.map((p) => p.key), ["all", "stale", "biggest", "dir:target"]);
  assert.equal(picks[0].ids.length, 7, "nothing empty, nothing kept");
  assert.deepEqual(picks[1].ids, ["build:target:/w/r5", "build:target:/w/r6"]);
  assert.equal(picks[1].amount, "11.0 GB");
  assert.equal(picks[2].ids[0], "build:target:/w/r6");
  const on = R.spaceQuickPicks(spots, new Set(picks[1].ids), NOW);
  assert.equal(on.find((p) => p.key === "stale").on, true);
  // Two targets: the biggest five and every target are both everything, so neither is offered again.
  assert.deepEqual(R.spaceQuickPicks(spots.slice(0, 2), new Set(), NOW).map((p) => p.key), ["all"]);
});

test("a toggle adds what is missing or takes all out; a range follows the list's order", () => {
  const picked = new Set(["a"]);
  assert.deepEqual([...R.spaceToggle(picked, ["a", "b"])], ["a", "b"]);
  assert.deepEqual([...R.spaceToggle(new Set(["a", "b", "c"]), ["a", "b"])], ["c"]);
  assert.deepEqual([...picked], ["a"], "never mutated");
  const order = ["a", "b", "c", "d", "e"];
  assert.deepEqual([...R.spaceRange(new Set(), order, "d", "b", true)].sort(), ["b", "c", "d"]);
  assert.deepEqual([...R.spaceRange(new Set(order), order, "a", "c", false)], ["d", "e"]);
  assert.deepEqual([...R.spaceRange(new Set(["x"]), order, "zz", "c", true)], ["x"], "an unknown anchor changes nothing");
});

test("the disk bar splits what is used, what clash can free (picked solid) and what is free", () => {
  const spots = [spot("build:t", "build", 100 * GB), spot("cache:go", "cache", 50 * GB, { upTo: true }), spot("w", "worktree", 10 * GB, { removable: false })];
  const vol = R.spaceVolume({ total: 1000 * GB, free: 50 * GB }, spots, new Set(["build:t"]));
  assert.equal(vol.line, "950.0 GB used of 1000.0 GB");
  assert.deepEqual(vol.segments.map((s) => [s.kind, s.pct, s.pickedPct]), [["build", 10, 10], ["cache", 5, 0]]);
  assert.equal(vol.otherPct, 80);
  assert.equal(vol.freePct, 5);
  assert.equal(vol.tone, "hot");
  assert.equal(vol.after, "150.0 GB");
  assert.equal(vol.gain, "100.0 GB");
  assert.equal(R.spaceVolume({ total: 1000 * GB, free: 500 * GB }, spots, new Set()).after, null);
  assert.equal(R.spaceVolume(null, spots, new Set()), null);
  // What clash can free never exceeds what is used.
  const full = R.spaceVolume({ total: 120 * GB, free: 100 * GB }, spots, new Set());
  assert.equal(full.segments.reduce((n, s) => n + s.pct, 0) + full.otherPct + full.freePct, 100);
});

test("the insights say where the space is, in at most three sentences", () => {
  const spots = [
    spot("a", "build", 40 * GB, { label: "a/target", touched: NOW - 90 * DAY }),
    spot("b", "build", 30 * GB, { label: "b/target" }),
    spot("c", "build", 2 * GB, { label: "c/node_modules" }),
    spot("d", "cache", GB, { label: "Go" }),
    spot("e", "cache", GB, { label: "npm" }),
  ];
  const tips = R.spaceInsights(spots, NOW);
  assert.equal(tips.length, 3);
  assert.match(tips[0], /^1 spot nothing touched in 30\+ days hold 40\.0 GB/);
  assert.match(tips[1], /The 3 biggest — a\/target, b\/target, c\/node_modules — are 97%/);
  assert.equal(tips[2], "target folders alone are 70.0 GB.");
  assert.deepEqual(R.spaceInsights([], NOW), []);
});

test("a paused scan's clock stands still", () => {
  assert.equal(R.scanElapsedMs({ started: 1000, pausedMs: 2000 }, 10_000), 7000);
  assert.equal(R.scanElapsedMs({ started: 1000, pausedMs: 0, pausedAt: 4000 }, 10_000), 3000);
  assert.equal(R.scanElapsedMs({}, 10_000), 0);
  assert.equal(R.scanProgress({}, { paused: true }).title, "Paused");
});

test("the scan can be paused, stopped and sent to the background from the tab", () => {
  const app = require("node:fs").readFileSync(require("node:path").join(__dirname, "../dist/app.js"), "utf8");
  const rust = require("node:fs").readFileSync(require("node:path").join(__dirname, "../src-tauri/src/resources.rs"), "utf8");
  for (const action of ["pause", "resume", "stop"]) {
    assert.match(app, new RegExp(`resScanControl\\("${action}"\\)`), action);
    assert.match(rust, new RegExp(`"${action}" =>`), `the backend knows ${action}`);
  }
  assert.match(app, /resScanBackground\(\)/);
  // A stopped scan is no error: the last list stays.
  assert.match(app, /String\(e\) === "stopped"/);
});
