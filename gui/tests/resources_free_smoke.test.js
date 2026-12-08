// node --test gui/tests/ — freeing disk space runs app.js's own code against a
// stub DOM: the loop goes on with the dialog closed, the topbar badge shows it
// throughout, reopening shows the progress, and the end clears both.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { extractFunction, stubEl, descendants } = require("./extract-fn.js");

const APP = fs.readFileSync(path.join(__dirname, "../dist/app.js"), "utf8");
const R = require("../dist/resources.js");
const GB = 1 << 30;

function sandboxFor() {
  const els = {};
  const pending = [];
  const sb = {
    ...R,
    console,
    calls: [],
    toasts: [],
    document: { createElement: (tag) => stubEl(tag), removeEventListener: () => {} },
    $: (id) => els[id] || (els[id] = stubEl("button")),
    svgIcon: (n) => `<svg data-icon="${n}"/>`,
    escapeHtml: (s) => String(s),
    flashToast: (t) => sb.toasts.push(t),
    uiConfirm: async () => true,
    uiAlert: (t) => (sb.alert = t),
    fitAll: () => {},
    openKeeperTab: (id) => (sb.openedKeeper = id),
    openSettings: () => {},
    newKeeperFromTemplate: () => {},
    state: { keeperViews: [{ keeper: { id: "release-disk-space", name: "Release disk space", mayClean: true } }], keeperSettings: { enabled: true } },
    setInterval: () => 1,
    clearInterval: () => {},
    resScanDisk: () => (sb.rescanned = true),
    // Each backend call waits until the test lets it answer.
    invoke: (cmd, args) =>
      new Promise((resolve) => {
        sb.calls.push([cmd, args]);
        pending.push(() =>
          resolve(cmd === "worktree_cleanup_run" ? { removed: args.paths, kept: [], failed: [] } : { freed: args.ids.map((id) => [id, GB]), failed: [] })
        );
      }),
  };
  sb.answer = async () => {
    pending.shift()();
    for (let i = 0; i < 5; i++) await Promise.resolve();
  };
  vm.createContext(sb);
  const start = APP.indexOf("const diskScan = {");
  vm.runInContext(APP.slice(start, APP.indexOf("\n};\n", start) + 3) + "\nlet resOpen = null;", sb);
  for (const fn of ["resDiskRepaint", "resDiskChanged", "paintResPulseScan", "resIconButton", "resButton", "resNote", "resFreeProgressEl", "paintResDisk", "resAutomateButton", "resFreeDisk", "resFreeBackground", "resClose"]) {
    vm.runInContext(extractFunction(APP, fn), sb);
  }
  sb.run = (code) => vm.runInContext(code, sb);
  return sb;
}

function openDialog(sb) {
  const res = { tab: "disk", body: stubEl(), foot: stubEl(), backdrop: stubEl(), tabs: stubEl() };
  sb.res = res;
  sb.run("resOpen = res;");
  return res;
}

const badges = (sb) => sb.$("resources-btn").children.filter((c) => /res-pulse-scan/.test(c.className || ""));
const tick = async () => {
  for (let i = 0; i < 5; i++) await Promise.resolve();
};

test("freeing goes on with the dialog closed, the topbar says so, and reopening shows where it is", async () => {
  const sb = sandboxFor();
  sb.run(`diskScan.scan = { root: "/w", spots: [
    { id: "worktree:/w/a", label: "a", bytes: 3 * ${GB}, removable: true },
    { id: "build:target:/w/b", label: "b/target", bytes: ${GB}, removable: true },
    { id: "cache:go", label: "Go build cache", bytes: ${GB}, removable: true },
  ] };
  diskScan.picked = new Set(["worktree:/w/a", "build:target:/w/b", "cache:go"]);`);
  const res = openDialog(sb);
  const done = sb.run("resFreeDisk()");
  await tick();
  // The tab shows the progress, the topbar its badge.
  assert.ok(descendants(res.body).some((e) => /res-free/.test(e.className || "")), "progress panel");
  assert.match(badges(sb).at(-1).innerHTML, /res-spin[\s\S]*free/);
  // Worktrees go in one call; the rest one at a time.
  const same = (a, b) => assert.equal(JSON.stringify(a), JSON.stringify(b));
  same(sb.calls.map(([c, a]) => [c, a.paths || a.ids]), [["worktree_cleanup_run", ["/w/a"]]]);
  // Run in background: the dialog goes, the free does not.
  sb.run("resFreeBackground()");
  assert.equal(sb.run("resOpen"), null);
  await sb.answer();
  same(sb.calls.at(-1), ["disk_space_run", { root: null, ids: ["build:target:/w/b"] }]);
  assert.ok(sb.run("diskScan.free"), "still freeing with the dialog closed");
  assert.ok(badges(sb).length, "the badge stays");
  // Reopened mid-run: the progress, with the place being deleted.
  const again = openDialog(sb);
  sb.run("paintResDisk(resOpen)");
  const rows = descendants(again.body).filter((e) => /res-scan-row/.test(e.className || ""));
  same(rows.map((r) => r.className.split(" ")[1]), ["done", "running", "waiting"]);
  // Stop after this one: the last place is left as it was.
  const stop = again.foot.children.find((b) => /Stop after this one/.test(b.innerHTML || ""));
  stop.onclick();
  await sb.answer();
  await done;
  assert.equal(sb.calls.length, 2, "nothing started after the stop");
  assert.equal(sb.run("diskScan.free"), null);
  assert.match(sb.toasts.at(-1), /^Freed 4\.0 GB from 2 places · stopped, 1 left as they were$/);
  assert.ok(sb.rescanned, "measures again");
  // The stub's remove() keeps old children: done means no new badge is added.
  const before = badges(sb).length;
  sb.run("paintResPulseScan()");
  assert.equal(badges(sb).length, before, "no free badge once done");
});

test("the schedule button says it is a schedule, and frees nothing", () => {
  const sb = sandboxFor();
  const b = sb.run("resAutomateButton()");
  assert.match(b.innerHTML, /On a schedule: Release disk space/);
  assert.match(b.title, /To free now, tick places and press Free/);
  b.onclick();
  assert.equal(sb.openedKeeper, "release-disk-space");
  assert.equal(sb.calls.length, 0);
});
