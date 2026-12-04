// node --test gui/tests/ — the Settings modal's structure in index.html.
//
// Every control's binding finds it by id, so a setting dropped outside the
// modal, or a quick setting mirroring an id that moved, fails silently: the
// row renders and nothing happens when it changes.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const HTML = fs.readFileSync(path.join(__dirname, "..", "dist", "index.html"), "utf8");
const paneStart = HTML.indexOf('<div id="settings-pane">');
const paneEnd = HTML.indexOf('id="settings-empty"');
const pane = HTML.slice(paneStart, paneEnd);

test("every setting control lives in a tab of the Settings modal", () => {
  assert.ok(paneStart > 0 && paneEnd > paneStart, "the modal's pane exists");
  const ids = [...HTML.matchAll(/id="(set-[a-z0-9-]+)"/g)].map((m) => m[1]);
  assert.ok(ids.length > 40, "the settings were found");
  const outside = ids.filter((id) => !pane.includes(`id="${id}"`));
  assert.deepEqual(outside, []);
});

test("tabs are unique and labelled", () => {
  const tabs = [...pane.matchAll(/class="settings-tab" data-tab="([a-z]+)" data-label="([^"]+)"/g)];
  assert.ok(tabs.length >= 5);
  const keys = tabs.map((t) => t[1]);
  assert.equal(new Set(keys).size, keys.length, "duplicate tab");
  assert.ok(keys.includes("general"), "the modal opens on General by default");
});

test("every quick setting mirrors a control that exists in the modal", () => {
  const mirrors = [...HTML.matchAll(/data-mirror="([a-z0-9-]+)"/g)].map((m) => m[1]);
  assert.ok(mirrors.length >= 3);
  for (const id of mirrors) assert.ok(pane.includes(`id="${id}"`), `${id} is not in the modal`);
  // The quick panel holds mirrors only: a real control there would be a
  // second element with a binding nobody wired.
  const quick = HTML.slice(HTML.indexOf('<div id="settings-body"'), HTML.indexOf('<div class="footer-row">'));
  assert.doesNotMatch(quick, /id="set-/);
});

const SCHEMA = fs.readFileSync(path.join(__dirname, "..", "..", "src", "infrastructure", "config", "schema.rs"), "utf8");
const { settingsNavGroups, settingsTarget } = require("../dist/settings-search.js");
const pages = [...pane.matchAll(/<section class="settings-tab" data-tab="([a-z]+)" data-label="([^"]+)" data-group="([^"]+)"/g)].map((m) => ({
  id: m[1],
  label: m[2],
  group: m[3],
}));
const keyPages = {};
for (const sec of pane.split(/(?=<section class="settings-tab")/).slice(1)) {
  const id = /data-tab="([a-z]+)"/.exec(sec)[1];
  for (const m of sec.matchAll(/data-key="([^"]+)"/g)) keyPages[m[1]] = id;
}

test("every page is in the nav, under one of the four groups", () => {
  const sections = [...pane.matchAll(/<section class="settings-tab"/g)].length;
  assert.equal(pages.length, sections, "every page carries a tab id, a label and a group");
  const groups = settingsNavGroups(pages);
  assert.deepEqual(
    groups.map((g) => g.group),
    ["clash", "Agents", "Automation", "Connections"]
  );
  const listed = groups.flatMap((g) => g.pages.map((p) => p.id));
  assert.deepEqual(listed.sort(), pages.map((p) => p.id).sort());
});

test("every config setting has a row findable by its key", () => {
  const start = SCHEMA.indexOf("pub const PROPS");
  const props = [...SCHEMA.slice(start, SCHEMA.indexOf("\n];", start)).matchAll(/Prop::new\(\s*"([a-z0-9_.]+)"/g)].map((m) => m[1]);
  assert.ok(props.length > 60, "the schema's keys were found");
  // Not a GUI setting: the watcher's debounce and the CLIs' data dirs are
  // config-file only (docs/config-file.md).
  const fileOnly = ["general.debounce_ms", "paths.claude_dir", "paths.omp_dir", "paths.hermes_dir"];
  const missing = props.filter((k) => !fileOnly.includes(k) && !(k in keyPages));
  assert.deepEqual(missing, []);
  for (const k of Object.keys(keyPages)) assert.ok(props.includes(k), `${k} names no setting`);
  for (const k of props) if (k in keyPages) assert.ok(settingsTarget(k, pages, keyPages), `${k} cannot be deep-linked`);
});

test("every row says in one line what it does", () => {
  const rows = pane.split(/(?=<(?:label|div) class="setting-(?:row|check)[ "])/).slice(1);
  assert.ok(rows.length > 80);
  for (const r of rows) {
    const own = r.split(/<\/(?:label|div)>\s*(?=<(?:label|div) class="setting-(?:row|check))/)[0];
    assert.match(own, /class="setting-label"/, own.slice(0, 120));
    assert.match(own, /class="setting-hint[ "]/, own.slice(0, 120));
  }
});

test("links inside the modal open a page or a setting that exists", () => {
  for (const m of HTML.matchAll(/data-open="([^"]+)"/g)) assert.ok(settingsTarget(m[1], pages, keyPages), m[1]);
});

test("the agent teams switch is Claude Code's, and the Teams page points at it", () => {
  assert.equal(keyPages["teams.enabled"], "claude");
  const teams = pane.slice(pane.indexOf('data-tab="teams"'), pane.indexOf('data-tab="insights"'));
  for (const id of ["set-teams-state", "set-teams-goto", "set-teams-presets", "set-teams-open"]) assert.ok(teams.includes(`id="${id}"`), id);
});
