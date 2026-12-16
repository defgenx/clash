// node --test gui/tests/*.test.js — the command palette: what it lists and how it ranks.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const P = require("../dist/palette.js");

const state = {
  sessions: [
    { id: "s1", name: "Release notes", status: "Waiting", is_running: true, cwd: "/Users/dev/code/clash" },
    { id: "s2", name: "", status: "idle", is_running: false, cwd: "/tmp/x/" },
    { id: "w1", name: "vim", source: "Wild", is_running: true },
  ],
  workflows: [{ project: "clash", slug: "auth", meta: { title: "Auth refactor", status: "diff-review" } }],
  keepers: [{ keeper: { id: "ci", name: "CI watcher" } }],
  workspaces: [{ name: "main" }, { name: "" }],
};

test("commands come first, then sessions, items, keepers and workspaces", () => {
  const entries = P.paletteEntries(state);
  assert.equal(entries[0].kind, "command");
  const rest = entries.slice(P.PALETTE_COMMANDS.length);
  assert.deepEqual(rest.map((e) => e.id), ["session:s1", "session:s2", "workflow:clash/auth", "keeper:ci", "workspace:0", "workspace:1"]);
  assert.deepEqual([rest[0].title, rest[0].detail], ["Release notes", "waiting · clash"]);
  assert.deepEqual([rest[1].title, rest[1].detail], ["s2", "stashed · x"]);
  assert.equal(rest[2].detail, "diff review · clash");
  assert.deepEqual([rest[5].title, rest[5].keys], ["Workspace 2", "⌘2"]);
  assert.equal(P.paletteEntries().length, P.PALETTE_COMMANDS.length);
});

test("a query ranks a title's start over a word's start over the middle", () => {
  const e = (title, kind = "command") => ({ id: title, kind, title, detail: "" });
  const rows = P.paletteRank([e("Unsettled"), e("Open Settings"), e("Settings sync")], "set");
  assert.deepEqual(rows.map((r) => r.title), ["Settings sync", "Open Settings", "Unsettled"]);
  assert.deepEqual(P.paletteRank([e("New session")], "nw ssn").map((r) => r.title), ["New session"]);
  assert.deepEqual(P.paletteRank([e("New session")], "xyz"), []);
  // The kind and the detail match too, after titles.
  const both = P.paletteRank([e("Auth refactor", "workflow"), e("Workflow board")], "workflow");
  assert.deepEqual(both.map((r) => r.title), ["Workflow board", "Auth refactor"]);
});

test("no query lists everything in order, capped; the arrows stop at the ends", () => {
  const many = Array.from({ length: 100 }, (_, i) => ({ id: String(i), kind: "command", title: `c${i}`, detail: "" }));
  assert.equal(P.paletteRank(many, "  ").length, P.PALETTE_LIMIT);
  assert.equal(P.paletteRank(many, "")[0].title, "c0");
  assert.deepEqual([P.paletteStep(0, -1, 3), P.paletteStep(2, 1, 3), P.paletteStep(1, 1, 3), P.paletteStep(0, 1, 0)], [0, 2, 2, 0]);
});

test("every command has a runner, and nothing runs that is not listed", () => {
  const src = fs.readFileSync(path.join(__dirname, "..", "dist", "app", "palette.js"), "utf8");
  const body = src.slice(src.indexOf("const PALETTE_RUN = {"), src.indexOf("\n};"));
  const runners = [...body.matchAll(/^  "?([a-z-]+)"?: \(\) =>/gm)].map((m) => m[1]).sort();
  assert.deepEqual(runners, P.PALETTE_COMMANDS.map((c) => c.id).sort());
});

test("⌘K clears a focused terminal and opens the palette elsewhere", () => {
  const keys = fs.readFileSync(path.join(__dirname, "..", "dist", "app", "font-picker.js"), "utf8");
  assert.match(keys, /xterm-helper-textarea"\)\) clearActiveTerminal\(\);\s+else togglePalette\(\);/);
});
