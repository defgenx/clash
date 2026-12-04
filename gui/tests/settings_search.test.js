// node --test gui/tests/ — the Settings modal's pure half (settings-search.js).
const { test } = require("node:test");
const assert = require("node:assert/strict");
const {
  settingsTokens,
  settingMatches,
  settingsMarkRanges,
  settingsNavGroups,
  settingsTarget,
  settingsStep,
  settingsCrumb,
} = require("../dist/settings-search.js");

test("a query is its lowercased words", () => {
  assert.deepEqual(settingsTokens("  Font   SIZE "), ["font", "size"]);
  assert.deepEqual(settingsTokens(""), []);
  assert.deepEqual(settingsTokens(null), []);
});

test("every word must match, anywhere in the row — its key included", () => {
  const hay = "Terminal Font size The size of terminal text. appearance.font_size";
  assert.ok(settingMatches(hay, settingsTokens("font size")));
  assert.ok(settingMatches(hay, settingsTokens("FONT_SIZE")));
  assert.ok(settingMatches(hay, []), "no query matches everything");
  assert.ok(!settingMatches(hay, settingsTokens("font weight")));
});

test("marks are sorted and merged, overlapping words included", () => {
  assert.deepEqual(settingsMarkRanges("Font size", ["size", "font"]), [[0, 4], [5, 9]]);
  assert.deepEqual(settingsMarkRanges("teams team", ["team", "teams"]), [[0, 5], [6, 10]]);
  assert.deepEqual(settingsMarkRanges("aaa", ["aa"]), [[0, 2]]);
  assert.deepEqual(settingsMarkRanges("nothing", ["x"]), []);
});

test("the nav groups pages in document order, groups in order of first page", () => {
  const pages = [
    { id: "general", group: "clash" },
    { id: "claude", group: "Agents" },
    { id: "appearance", group: "clash" },
  ];
  const g = settingsNavGroups(pages);
  assert.deepEqual(
    g.map((x) => [x.group, x.pages.map((p) => p.id)]),
    [
      ["clash", ["general", "appearance"]],
      ["Agents", ["claude"]],
    ]
  );
});

test("a deep link names a page or the config key of a row", () => {
  const pages = [{ id: "teams" }, { id: "claude" }];
  const keyPages = { "teams.enabled": "claude" };
  assert.deepEqual(settingsTarget("teams", pages, keyPages), { page: "teams", key: null });
  assert.deepEqual(settingsTarget("teams.enabled", pages, keyPages), { page: "claude", key: "teams.enabled" });
  assert.equal(settingsTarget("nope", pages, keyPages), null);
  assert.equal(settingsTarget("", pages, keyPages), null);
});

test("↑/↓ wrap through the results and start at an end", () => {
  assert.equal(settingsStep(-1, 1, 3), 0);
  assert.equal(settingsStep(-1, -1, 3), 2);
  assert.equal(settingsStep(2, 1, 3), 0);
  assert.equal(settingsStep(0, -1, 3), 2);
  assert.equal(settingsStep(1, 1, 0), -1, "no results");
});

test("a hit says where it lives", () => {
  assert.equal(settingsCrumb({ group: "Automation", label: "Teams" }), "Automation › Teams");
  assert.equal(settingsCrumb({ label: "General" }), "General");
});
