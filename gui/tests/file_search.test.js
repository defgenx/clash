// node --test gui/tests/*.test.js — search in files and go to definition:
// what the Files panel lists and where a jump lands.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const S = require("../dist/file-search.js");

const hit = (rel, line, definition = false) => ({ rel, line, col: 0, len: 3, text: "run it", start: 0, end: 3, definition });
const result = (hits, extra = {}) => ({ hits, files: new Set(hits.map((h) => h.rel)).size, capped: false, stopped: false, partial: false, ...extra });

test("results are one header per file, then its lines", () => {
  const rows = S.searchRows([hit("src/a.rs", 3), hit("src/a.rs", 9), hit("b.rs", 1)]);
  assert.deepEqual(rows.map((r) => r.id), ["src/a.rs", "src/a.rs:3", "src/a.rs:9", "b.rs", "b.rs:1"]);
  assert.deepEqual([rows[0].header, rows[0].count, rows[0].name], [true, 2, "a.rs"]);
  assert.equal(rows[1].hit.line, 3);
  assert.deepEqual(S.searchRows(null), []);
});

test("an excerpt marks its match and escapes the rest", () => {
  const h = { text: "if a<b && run()", start: 10, end: 13 };
  assert.equal(S.hitMarkup(h), "if a&lt;b &amp;&amp; <mark>run</mark>()");
  // A range past the excerpt (a cut line) marks nothing rather than throwing.
  assert.equal(S.hitMarkup({ text: "ab", start: 5, end: 9 }), "ab<mark></mark>");
});

test("the summary counts results, and says when the list is not the whole answer", () => {
  const search = (extra) => ({ query: "run", busy: false, result: null, note: null, ...extra });
  assert.equal(S.searchSummary(search({ query: "r" })), "Type at least 2 characters");
  assert.equal(S.searchSummary(search({ busy: true })), "Searching…");
  assert.equal(S.searchSummary(search({ result: result([]) })), "no results");
  assert.equal(S.searchSummary(search({ result: result([hit("a", 1)]) })), "1 result in 1 file");
  assert.equal(
    S.searchSummary(search({ result: result([hit("a", 1), hit("b", 1)], { capped: true, files: 9 }) })),
    "first 2 of many in 9 files"
  );
  assert.match(S.searchSummary(search({ result: result([hit("a", 1)], { partial: true }) })), /partly searched$/);
  assert.equal(
    S.searchSummary(search({ note: "Uses of run", result: result([hit("a", 1)]) })),
    "Uses of run — 1 result in 1 file"
  );
});

test("the panel's toggles become the search's arguments", () => {
  const args = S.searchArgs("/r", { query: "Run", caseSensitive: false, wholeWord: true });
  // Off is smart case, which is the backend's `null`.
  assert.deepEqual(args, { root: "/r", query: "Run", caseSensitive: null, wholeWord: true, definition: false, from: null, limit: S.SEARCH_LIMIT });
  assert.equal(S.searchArgs("/r", { query: "x", caseSensitive: true }).caseSensitive, true);
});

test("a definition lookup jumps, lists, or falls back to the uses", () => {
  const here = { rel: "a.rs", line: 4 };
  const one = S.definitionPlan("run", result([hit("lib.rs", 7, true)]), here);
  assert.deepEqual([one.kind, one.hit.rel], ["jump", "lib.rs"]);
  // The click's own line is not a place to go.
  const self = S.definitionPlan("run", result([hit("a.rs", 4, true)]), here);
  assert.deepEqual(self, { kind: "uses", note: "Uses of run" });
  const elsewhere = S.definitionPlan("run", result([hit("a.rs", 4, true), hit("lib.rs", 7, true)]), here);
  assert.equal(elsewhere.kind, "jump");
  const many = S.definitionPlan("run", result([hit("b.rs", 1, true), hit("c.rs", 2, true)]), here);
  assert.deepEqual([many.kind, many.note, many.result.hits.length], ["list", "2 definitions of run", 2]);
  const none = S.definitionPlan("run", result([hit("b.rs", 1), hit("c.rs", 2)]), here);
  assert.deepEqual([none.kind, none.note], ["list", "No definition of run found, its uses"]);
  assert.deepEqual(S.definitionPlan("run", result([]), here), { kind: "none" });
});

test("a definition is looked up under the panel's folder when the file is in it", () => {
  assert.deepEqual(S.definitionScope("/r/app/", "/r/app/src/a.rs"), { root: "/r/app", rel: "src/a.rs" });
  assert.deepEqual(S.definitionScope("/r/app", "/r/app-old/a.rs"), { root: "/r/app-old", rel: "a.rs" });
  assert.deepEqual(S.definitionScope(null, "/a.rs"), { root: "/", rel: "a.rs" });
});

test("the way back keeps the latest places and no repeats", () => {
  let stack = [];
  stack = S.pushJump(stack, { abs: "/a", start: 1, end: 1 });
  stack = S.pushJump(stack, { abs: "/a", start: 1, end: 1 });
  assert.equal(stack.length, 1);
  for (let i = 0; i < 80; i++) stack = S.pushJump(stack, { abs: "/b", start: i, end: i });
  assert.equal(stack.length, 50);
  assert.equal(stack[stack.length - 1].start, 79);
});
