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

test("brackets and quotes close themselves, wrap a selection, and step over their closer", () => {
  assert.deepEqual(E.typeChar(at("f", 1), "("), at("f()", 2));
  assert.deepEqual(E.typeChar(at("f()", 2), ")"), at("f()", 3));
  assert.deepEqual(E.typeChar(at("x = ", 4), '"'), at('x = ""', 5));
  assert.deepEqual(E.typeChar(at("abc", 0, 3), "["), at("[abc]", 1, 4));
  // An apostrophe in a word, and a bracket in front of text, are just typed.
  assert.equal(E.typeChar(at("don", 3), "'"), null);
  assert.equal(E.typeChar(at("ab", 0), "("), null);
  assert.equal(E.typeChar(at("a", 1), "x"), null);
});

test("backspace takes an empty pair, or one indentation step", () => {
  assert.deepEqual(E.backspaceKey(at("f()", 2), "  "), at("f", 1));
  assert.deepEqual(E.backspaceKey(at("      x", 6), "    "), at("    x", 4));
  assert.equal(E.backspaceKey(at("ab", 1), "  "), null);
  assert.equal(E.backspaceKey(at("\t\tx", 2), "\t"), null);
  assert.equal(E.backspaceKey(at("abc", 1, 2), "  "), null);
});

test("enter between a bracket pair opens an indented line", () => {
  assert.deepEqual(E.enterKey(at("  f() {}", 7), "  "), at("  f() {\n    \n  }", 12));
});

test("the comment key follows the file's language and toggles", () => {
  const rs = E.commentMarks("src/a.rs");
  assert.deepEqual(rs, { open: "//", close: "" });
  assert.equal(E.commentMarks("a.py").open, "#");
  assert.equal(E.commentMarks("Makefile").open, "#");
  assert.equal(E.commentMarks("a.json"), null);
  // Marks go at the block's shallowest indentation; blank lines are skipped.
  const on = E.toggleComment(at("  a\n\n    b", 0, 10), rs);
  assert.equal(on.text, "  // a\n\n  //   b");
  assert.equal(E.toggleComment(at(on.text, 0, on.text.length), rs).text, "  a\n\n    b");
  // A mixed block is commented, not half-uncommented.
  assert.equal(E.toggleComment(at("// a\nb", 0, 6), rs).text, "// // a\n// b");
  // The caret stays on its character.
  assert.deepEqual(E.toggleComment(at("  a", 3), rs), at("  // a", 6));
  assert.deepEqual(E.toggleComment(at("  // a", 6), rs), at("  a", 3));
  const css = E.commentMarks("a.css");
  assert.equal(E.toggleComment(at("a {}", 0), css).text, "/* a {} */");
  assert.equal(E.toggleComment(at("/* a {} */", 0), css).text, "a {}");
  assert.equal(E.toggleComment(at("a", 0), null), null);
});

test("lines are duplicated, moved and deleted with their selection", () => {
  assert.deepEqual(E.duplicateLines(at("a\nb", 1)), at("a\na\nb", 3));
  assert.deepEqual(E.duplicateLines(at("ab", 0, 1)), at("aab", 1, 2));
  assert.deepEqual(E.moveLines(at("a\nb\nc", 2), -1), at("b\na\nc", 0));
  assert.deepEqual(E.moveLines(at("a\nb\nc", 0, 3), 1), at("c\na\nb", 2, 5));
  assert.equal(E.moveLines(at("a\nb", 0), -1), null);
  assert.equal(E.moveLines(at("a\nb", 3), 1), null);
  assert.deepEqual(E.deleteLines(at("a\nb\nc", 2)), at("a\nc", 2));
  assert.deepEqual(E.deleteLines(at("a\nb", 3)), at("a", 0));
});

test("the name under the caret, and the bracket that pairs with the one beside it", () => {
  assert.deepEqual(E.wordAt("let foo_bar = 1", 6), { start: 4, end: 11, word: "foo_bar" });
  assert.equal(E.wordAt("a + b", 2), null);
  assert.equal(E.wordAt("x = 42", 5), null);
  assert.deepEqual(E.matchingBracket("f(a[1])", 1), [1, 6]);
  assert.deepEqual(E.matchingBracket("f(a[1])", 7), [1, 6]);
  assert.deepEqual(E.matchingBracket("f(a[1])", 4), [3, 5]);
  assert.equal(E.matchingBracket("f(", 1), null);
  assert.equal(E.matchingBracket("abc", 1), null);
});

test("replace works on the selected match, or on all of them", () => {
  const matches = E.findMatches("a b a", "a");
  assert.deepEqual(E.replaceMatch(at("a b a", 0, 1), matches, 1, "xx"), at("xx b a", 2));
  assert.equal(E.replaceMatch(at("a b a", 1), matches, 1, "xx"), null);
  assert.deepEqual(E.replaceAll(at("a b a", 5), matches, 1, "xx"), at("xx b xx", 7));
  assert.equal(E.replaceAll(at("a b a", 0), [], 1, "xx"), null);
});

test("a place asked of a file becomes a selection", () => {
  const text = "ab\ncdef\n";
  assert.deepEqual(E.caretFor(text, { line: 2, col: 1, len: 2 }), { start: 4, end: 6 });
  assert.deepEqual(E.caretFor(text, { line: 2 }), { start: 3, end: 3 });
  assert.deepEqual(E.caretFor(text, { offset: 99, len: 4 }), { start: 8, end: 8 });
  assert.equal(E.caretFor(text, {}), null);
});

test("the footer says where the caret is and how the file is written", () => {
  assert.deepEqual(
    E.editorFooter({ text: "ab\ncd", start: 4, end: 4, indent: "    ", eol: "\n", language: "rust" }),
    ["Ln 2, Col 2", "Spaces: 4", "LF", "rust"]
  );
  assert.deepEqual(
    E.editorFooter({ text: "ab\ncd", start: 0, end: 4, indent: "\t", eol: "\r\n", language: null }),
    ["Ln 2, Col 2", "2 lines selected", "Tabs", "CRLF"]
  );
});
