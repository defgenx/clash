// node --test gui/tests/ — the in-app editor's pure decisions.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const E = require("../dist/file-edit.js");

const at = (text, start, end = start) => ({ text, start, end });

test("line endings survive the round trip through the textarea", () => {
  const file = "a\r\nb\r\n";
  assert.equal(E.eolOf(file), "\r\n");
  const editor = E.toEditorText(file);
  assert.equal(editor, "a\nb\n");
  assert.equal(E.toFileText(editor, E.eolOf(file)), file);
  assert.equal(E.eolOf("a\nb\n"), "\n");
  assert.equal(E.eolOf("one line"), "\n");
  assert.equal(E.toFileText("a\nb", "\n"), "a\nb");
});

test("the indentation step is the file's own", () => {
  assert.equal(E.detectIndent("fn a() {\n    b();\n        c();\n}"), "    ");
  assert.equal(E.detectIndent("a:\n  b:\n    c: 1"), "  ");
  assert.equal(E.detectIndent("a {\n\tb\n}"), "\t");
  assert.equal(E.detectIndent("no indentation\nat all"), "  ");
  // A doc comment's one-space continuation is not a step.
  assert.equal(E.detectIndent("/**\n * x\n */\nfn a() {\n    b\n}"), "    ");
});

test("tab inserts to the next stop, or indents the selected lines", () => {
  assert.deepEqual(E.tabKey(at("ab", 1), "    "), at("a   b", 4));
  assert.deepEqual(E.tabKey(at("ab", 2), "\t"), at("ab\t", 3));
  // A selection across lines indents both, and keeps covering them.
  const s = E.tabKey(at("a\nb\nc", 0, 3), "  ");
  assert.deepEqual(s, at("  a\n  b\nc", 2, 7));
  // Ending at a line's start leaves that line alone; empty lines stay empty.
  assert.equal(E.tabKey(at("a\n\nb\nc", 0, 5), "  ").text, "  a\n\n  b\nc");
});

test("shift-tab outdents and never moves the caret before its line", () => {
  assert.deepEqual(E.tabKey(at("    a", 5), "    ", true), at("a", 1));
  assert.deepEqual(E.tabKey(at("  a", 1), "    ", true), at("a", 0));
  assert.deepEqual(E.tabKey(at("\ta\n\tb", 0, 5), "\t", true), at("a\nb", 0, 3));
  // Nothing to remove changes nothing.
  assert.deepEqual(E.tabKey(at("a", 1), "  ", true), at("a", 1));
});

test("enter keeps the indentation and deepens after an opening bracket", () => {
  assert.deepEqual(E.enterKey(at("  a", 3), "  "), at("  a\n  ", 6));
  assert.deepEqual(E.enterKey(at("fn a() {", 8), "    "), at("fn a() {\n    ", 13));
  // Only what is before the caret counts.
  assert.deepEqual(E.enterKey(at("    ab", 2), "  "), at("  \n    ab", 5));
  assert.deepEqual(E.enterKey(at("abc", 1, 2), "  "), at("a\nc", 2));
});

test("line count and caret position follow the text", () => {
  assert.equal(E.lineCount(""), 1);
  assert.equal(E.lineCount("a\nb"), 2);
  assert.equal(E.lineCount("a\nb\n"), 3);
  assert.deepEqual(E.caretPosition("a\n\tb", 4), { line: 1, col: 5 });
  assert.deepEqual(E.caretPosition("abc", 0), { line: 0, col: 0 });
  // A caret right after a newline is on the next line.
  assert.deepEqual(E.caretPosition("a\nb", 2), { line: 1, col: 0 });
});

test("undo steps back one edit, and typing coalesces into one step", () => {
  const h = E.createHistory(at("", 0));
  h.record(at("a", 1), "type", 1000);
  h.record(at("ab", 2), "type", 1200);
  h.record(at("abc", 3), "type", 1300);
  assert.deepEqual(h.undo(), at("", 0));
  assert.deepEqual(h.redo(), at("abc", 3));
  // A pause, or a non-typing edit, starts a new step.
  h.record(at("abcd", 4), "type", 5000);
  h.record(at("abcd!", 5), "edit", 5100);
  assert.equal(h.undo().text, "abcd");
  assert.equal(h.undo().text, "abc");
  assert.equal(h.undo().text, "");
  assert.equal(h.undo(), null);
});

test("a new edit drops the redo branch and a selection move is no step", () => {
  const h = E.createHistory(at("a", 1));
  h.record(at("ab", 2), "edit");
  h.undo();
  h.record(at("ax", 2), "edit");
  assert.equal(h.redo(), null);
  h.record(at("ax", 0), "edit");
  assert.deepEqual(h.undo(), at("a", 1));
  assert.equal(h.undo(), null);
});

test("only UTF-8 text with a stamp is editable", () => {
  assert.equal(E.editBlocker({ kind: "text", stamp: "1-x" }), null);
  assert.equal(E.editBlocker({ kind: "markdown", stamp: "1-x" }), null);
  assert.match(E.editBlocker({ kind: "image" }), /text/);
  assert.match(E.editBlocker({ kind: "text", stamp: "1-x", lossy: true }), /UTF-8/);
  assert.ok(E.editBlocker({ kind: "text" }));
  assert.ok(E.editBlocker(null));
});

test("a save refused for a changed file is told apart from a failure", () => {
  assert.deepEqual(E.saveFailure("changed-on-disk: the file was deleted"), {
    kind: "changed",
    message: "the file was deleted",
  });
  assert.deepEqual(E.saveFailure("permission denied"), { kind: "failed", message: "permission denied" });
  assert.equal(E.editStatus({ dirty: true }), "● unsaved");
  assert.equal(E.editStatus({ dirty: false }), "saved");
  assert.equal(E.editStatus({ dirty: true, saving: true }), "saving…");
});

test("the changed-on-disk prefix is the one the backend sends", () => {
  const rust = require("node:fs").readFileSync(
    require("node:path").join(__dirname, "..", "..", "src", "application", "explorer.rs"),
    "utf8"
  );
  const m = rust.match(/pub const CHANGED_ON_DISK: &str = "([^"]+)";/);
  assert.ok(m, "CHANGED_ON_DISK must exist in application::explorer");
  assert.equal(E.saveFailure(`${m[1]} x`).kind, "changed");
});

test("find is smart-case, single-line and capped", () => {
  assert.deepEqual(E.findMatches("Foo foo FOO", "foo"), [0, 4, 8]);
  assert.deepEqual(E.findMatches("Foo foo FOO", "Foo"), [0]);
  assert.deepEqual(E.findMatches("aaaa", "aa"), [0, 2], "matches never overlap");
  assert.deepEqual(E.findMatches("a\nb", "a\nb"), []);
  assert.deepEqual(E.findMatches("abc", ""), []);
  assert.equal(E.findMatches("x".repeat(5000), "x").length, E.MAX_MATCHES);
  assert.equal(E.matchLabel(E.findMatches("x".repeat(5000), "x"), 0), "1 of 1000+");
  assert.equal(E.matchLabel([], -1), "no results");
  assert.equal(E.matchLabel([3, 9], -1), "2 found");
});

test("next and previous match wrap around", () => {
  const m = [2, 10, 20];
  assert.equal(E.nextMatch(m, 0, 1), 0);
  assert.equal(E.nextMatch(m, 10, 1), 1);
  assert.equal(E.nextMatch(m, 21, 1), 0);
  assert.equal(E.nextMatch(m, 10, -1), 0);
  assert.equal(E.nextMatch(m, 2, -1), 2);
  assert.equal(E.nextMatch([], 0, 1), -1);
});

test("go to line accepts line or line:column and clamps", () => {
  const t = "ab\ncde\nf";
  assert.equal(E.gotoOffset(t, "2"), 3);
  assert.equal(E.gotoOffset(t, "2:3"), 5);
  assert.equal(E.gotoOffset(t, "2:99"), 6);
  assert.equal(E.gotoOffset(t, "99"), 7);
  assert.equal(E.gotoOffset(t, "0"), 0);
  assert.equal(E.gotoOffset(t, "x"), null);
});
