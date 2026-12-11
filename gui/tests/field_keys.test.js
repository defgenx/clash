// node --test gui/tests/ — forward delete and the function-key filter that
// keep macOS from typing U+F728 into a text field when Delete/Suppr is pressed.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { isFunctionKeyText, forwardDeleteRange } = require("../dist/field-keys.js");

const del = (value, start, end = start, mods) => {
  const r = forwardDeleteRange(value, start, end, mods);
  return r && value.slice(0, r.from) + value.slice(r.to);
};

test("forward delete removes the next character", () => {
  assert.equal(del("hello", 0), "ello");
  assert.equal(del("hello", 4), "hell");
});

test("forward delete at the end deletes nothing", () => {
  assert.equal(forwardDeleteRange("hello", 5, 5), null);
});

test("a selection is deleted whatever the modifiers", () => {
  assert.equal(del("hello world", 2, 7), "heorld");
  assert.equal(del("hello world", 2, 7, { altKey: true }), "heorld");
});

test("a surrogate pair is removed whole", () => {
  assert.equal(del("a😀b", 1), "ab");
});

test("⌥ deletes to the end of the next word", () => {
  assert.equal(del("foo bar baz", 3, 3, { altKey: true }), "foo baz");
  assert.equal(del("foo bar", 1, 1, { altKey: true }), "f bar");
  assert.equal(del("foo --", 3, 3, { altKey: true }), "foo");
});

test("⌘ deletes to the end of the line", () => {
  assert.equal(del("one two\nthree", 3, 3, { metaKey: true }), "one\nthree");
  assert.equal(del("one\nthree", 3, 3, { metaKey: true }), "onethree");
});

test("only macOS function-key characters are filtered", () => {
  assert.equal(isFunctionKeyText(""), true); // NSDeleteFunctionKey
  assert.equal(isFunctionKeyText(""), true); // Home, End
  assert.equal(isFunctionKeyText("a"), false);
  assert.equal(isFunctionKeyText("a"), false);
  assert.equal(isFunctionKeyText(""), false);
  assert.equal(isFunctionKeyText(null), false);
});

test("index.html loads field-keys.js before app.js", () => {
  const html = fs.readFileSync(path.join(__dirname, "../dist/index.html"), "utf8");
  const mod = html.indexOf('src="field-keys.js"');
  assert.ok(mod !== -1 && mod < html.indexOf('src="app/'));
});

test("Home and End move the caret to its line's start and end", () => {
  const { lineEdgeSelection: edge } = require("../dist/field-keys.js");
  const v = "first line\nsecond line\nthird";
  const at = (start, end = start, direction = "none") => [start, end, direction];
  const run = (sel, key, mods) => {
    const r = edge(v, sel[0], sel[1], sel[2], key, mods);
    return [r.start, r.end, r.direction];
  };
  assert.deepEqual(run(at(14), "End"), at(22), "the end of the second line, before its newline");
  assert.deepEqual(run(at(14), "Home"), at(11), "its start, after the first newline");
  assert.deepEqual(run(at(3), "Home"), at(0), "the first line starts the field");
  assert.deepEqual(run(at(25), "End"), at(v.length), "the last line ends the field");
  assert.deepEqual(run(at(22), "End"), at(22), "already at the end: it stays");
  assert.deepEqual(run(at(11), "Home"), at(11), "already at the start: it stays");
  assert.deepEqual(run(at(14), "End", { metaKey: true }), at(v.length), "⌘End: the end of the field");
  assert.deepEqual(run(at(14), "Home", { ctrlKey: true }), at(0), "Ctrl+Home: its start");
  assert.deepEqual(run(at(14), "End", { shiftKey: true }), [14, 22, "forward"], "⇧End selects to the end of the line");
  assert.deepEqual(run(at(14), "Home", { shiftKey: true }), [11, 14, "backward"], "⇧Home selects back to its start");
  assert.deepEqual(run(at(12, 16, "backward"), "End", { shiftKey: true }), [16, 22, "forward"], "from a backward selection, the caret moves past its anchor");
  assert.deepEqual(run(at(12, 16, "forward"), "Home"), at(11), "without ⇧ a selection collapses at the line's edge");
  assert.deepEqual(edge("", 0, 0, "none", "End"), { start: 0, end: 0, direction: "none" });
});
