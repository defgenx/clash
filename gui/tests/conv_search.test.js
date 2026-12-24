// node --test gui/tests/ — the search over every conversation (gui/dist/conv-search.js).
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const P = require("../dist/conv-search.js");

test("a search result marks the words it was found by, and says what was read", () => {
  assert.deepEqual(P.markWords("Fix the Fixture (a+b)", "fix a+b"), [
    { text: "Fix", hit: true },
    { text: " the ", hit: false },
    { text: "Fix", hit: true },
    { text: "ture (", hit: false },
    { text: "a+b", hit: true },
    { text: ")", hit: false },
  ]);
  assert.deepEqual(P.markWords("plain", "  "), [{ text: "plain", hit: false }]);
  assert.equal(P.foundSummary({ found: [{}, {}], searched: 9, total: 9 }), "Found in 2 · 9 conversations read");
  assert.equal(P.foundSummary({ found: [], searched: 5, total: 9 }), "Nothing found · the 5 most recent of 9 conversations read");
});

test("a query is as long as the backend asks for", () => {
  const rust = fs.readFileSync(path.join(__dirname, "../../src/application/conversation_search.rs"), "utf8");
  assert.equal(Number(/MIN_LETTERS: usize = (\d+)/.exec(rust)[1]), P.SEARCH_MIN_LETTERS);
  assert.deepEqual(["a b", " abc", "a bc"].map(P.searchable), [false, true, true]);
});
