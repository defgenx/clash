// The GUI harness's fake backend (gui/harness) must answer what the boot path
// asks, or `scripts/gui-shot.mjs` renders a half-booted window and nobody
// notices. Read statically from the scripts index.html loads, so a file split
// or a new boot step needs no change here. docs/gui-harness.md.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const DIST = path.join(__dirname, "..", "dist");
const HARNESS = path.join(__dirname, "..", "harness");

const html = fs.readFileSync(path.join(DIST, "index.html"), "utf8");
const scripts = [...html.matchAll(/<script src="([^"]+)"/g)].map((m) => m[1]).filter((s) => !s.startsWith("vendor/"));
const SRC = scripts.map((s) => fs.readFileSync(path.join(DIST, s), "utf8")).join("\n");

/// The `{…}` block opening at `open`, by brace matching.
function block(src, open) {
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    if (src[i] === "{") depth++;
    else if (src[i] === "}" && --depth === 0) return src.slice(open, i + 1);
  }
  return null;
}

/// Top-level functions by name → body.
function functions(src) {
  const out = new Map();
  for (const m of src.matchAll(/^(?:async )?function (\w+)\(/gm)) {
    const body = /\)\s*\{/.exec(src.slice(m.index));
    const b = body && block(src, m.index + body.index + body[0].length - 1);
    if (b) out.set(m[1], b);
  }
  return out;
}

/// The boot block — the top-level async IIFE that logs `frontend booted:` —
/// plus the functions it calls, two calls deep (refreshSessions →
/// refreshSessionsOnce → list_sessions). Deeper is every handler in the app.
function bootCommands() {
  const mark = SRC.indexOf("frontend booted:");
  assert.ok(mark > 0, "some app script logs `frontend booted:`");
  const start = [...SRC.matchAll(/^\(async \(\) => \{/gm)].map((m) => m.index).filter((i) => i < mark).pop();
  assert.ok(start !== undefined, "the boot is a top-level `(async () => {` block");
  const fns = functions(SRC);
  const bodies = [block(SRC, SRC.indexOf("{", start))];
  const seen = new Set();
  let frontier = bodies.slice();
  for (let depth = 0; depth < 2; depth++) {
    const next = [];
    for (const body of frontier)
      for (const m of body.matchAll(/\b(\w+)\(/g))
        if (fns.has(m[1]) && !seen.has(m[1])) {
          seen.add(m[1]);
          next.push(fns.get(m[1]));
        }
    bodies.push(...next);
    frontier = next;
  }
  const cmds = new Set();
  for (const body of bodies) for (const m of body.matchAll(/invoke\("(\w+)"/g)) cmds.add(m[1]);
  return cmds;
}

function loadFake(search = "") {
  const sandbox = { location: { search }, URLSearchParams, console: { warn() {} } };
  vm.createContext(sandbox);
  for (const f of ["fixtures.js", "fake-tauri.js"])
    vm.runInContext(fs.readFileSync(path.join(HARNESS, f), "utf8"), sandbox);
  return sandbox;
}

test("the fake answers every command the boot path invokes", () => {
  const { __HARNESS__ } = loadFake();
  const boot = bootCommands();
  assert.ok(boot.has("list_sessions") && boot.has("load_gui_state"), "the walk reaches the boot's own loads");
  const missing = [...boot].filter((c) => !__HARNESS__.commands.includes(c));
  assert.deepEqual(missing, [], "add these to gui/harness/fake-tauri.js");
});

test("the fake answers only commands the app invokes", () => {
  const { __HARNESS__ } = loadFake();
  const used = new Set([...SRC.matchAll(/invoke\("(\w+)"/g)].map((m) => m[1]));
  assert.deepEqual([...__HARNESS__.commands].filter((c) => !used.has(c)), []);
});

test("the query picks the theme and layout, and an unknown command answers null", async () => {
  const { __TAURI__, __HARNESS__ } = loadFake("?theme=clash-light&layout=rail");
  const cfg = await __TAURI__.core.invoke("config_get");
  assert.equal(cfg.guiLocal.theme, "clash-light");
  assert.equal(cfg.settings.layout, "rail");
  assert.equal(JSON.parse(await __TAURI__.core.invoke("load_gui_state")).tour.seen, true);
  assert.equal(await __TAURI__.core.invoke("no_such_command"), null);
  assert.ok(__HARNESS__.unknown.has("no_such_command"), "logged, so the gap is visible");
  await __TAURI__.core.invoke("gui_log", { msg: "frontend booted: x" });
  assert.ok(__HARNESS__.log.includes("frontend booted: x"), "gui_log lines are what the shot script waits on");
});

test("the fake's agents are the backend's descriptors", () => {
  const sandbox = { location: { search: "" }, URLSearchParams, console: { warn() {} } };
  vm.createContext(sandbox);
  vm.runInContext(fs.readFileSync(path.join(HARNESS, "fixtures.js"), "utf8"), sandbox);
  const want = JSON.parse(fs.readFileSync(path.join(__dirname, "fixtures", "agents.json"), "utf8"));
  const have = sandbox.HarnessFixtures.agents.map((a) => Object.fromEntries(Object.keys(want[0]).map((k) => [k, a[k]])));
  assert.deepEqual(JSON.parse(JSON.stringify(have)), want);
});
