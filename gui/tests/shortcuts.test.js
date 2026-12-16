// node --test gui/tests/*.test.js — the keyboard shortcuts sheet's content.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const S = require("../dist/shortcuts.js");

test("with no search every group is listed, each row with keys and an action", () => {
  const groups = S.shortcutGroups("");
  assert.equal(groups.length, S.SHORTCUT_GROUPS.length);
  for (const g of groups) for (const r of g.rows) assert.ok(r.what && r.keys.length, g.title);
});

test("a search matches the action, the key or the group's title", () => {
  assert.deepEqual(S.shortcutGroups("definition").map((g) => g.rows.map((r) => r.what)), [["Go to definition"]]);
  assert.ok(S.shortcutGroups("⌘K").some((g) => g.rows.some((r) => r.what.startsWith("Command palette"))));
  const editor = S.shortcutGroups("editor").find((g) => g.title === "Editor");
  assert.equal(editor.rows.length, S.SHORTCUT_GROUPS.find((g) => g.title === "Editor").rows.length);
  assert.deepEqual(S.shortcutGroups("no such thing"), []);
});

test("editor keys follow the platform, the window's own stay ⌘", () => {
  const save = (mac) => S.shortcutGroups("Save", mac)[0].rows[0].keys;
  assert.deepEqual(save(true), ["⌘S"]);
  assert.deepEqual(save(false), ["Ctrl+S"]);
  assert.deepEqual(S.shortcutGroups("New session", false)[0].rows[0].keys, ["⌘T"]);
});

test("the sheet opens from the top bar, ? and ⌘/, and the docs name it", () => {
  const dist = path.join(__dirname, "..", "dist");
  const keys = fs.readFileSync(path.join(dist, "app", "font-picker.js"), "utf8");
  assert.match(keys, /e\.key === "\?" && !inInput/);
  assert.match(keys, /toggleShortcuts\(\)/);
  assert.match(fs.readFileSync(path.join(dist, "app", "wiring.js"), "utf8"), /\$\("shortcuts-btn"\)\.onclick = \(\) => toggleShortcuts\(\)/);
  assert.match(fs.readFileSync(path.join(__dirname, "..", "..", "docs", "gui.md"), "utf8"), /the shortcuts sheet/);
});

test("a slash is a slash on a layout that shifts it", () => {
  assert.ok(S.slashKey({ key: "/" }));
  assert.ok(S.slashKey({ key: ":", shiftKey: true }));
  assert.ok(!S.slashKey({ key: ":" }));
});

test("⌘B leaves ⇧⌘B to the browser tab", () => {
  const keys = fs.readFileSync(path.join(__dirname, "..", "dist", "app", "font-picker.js"), "utf8");
  assert.match(keys, /e\.metaKey && !e\.shiftKey && e\.key === "b"/);
});
