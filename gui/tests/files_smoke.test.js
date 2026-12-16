// node --test gui/tests/ — smoke-run the Files panel against a stub DOM.
//
// The panel repaints from a 4s poll and from renderTabs on every focus change,
// so a dangling name in its render path breaks far more than the panel. This
// executes the real bodies extracted from app.js with files.js's real helpers.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { extractFunction, stubEl, descendants } = require("./extract-fn.js");

const APP = require("./app-src").appSource();
const FILES = fs.readFileSync(path.join(__dirname, "..", "dist", "files.js"), "utf8");
const FILE_EDIT = fs.readFileSync(path.join(__dirname, "..", "dist", "file-edit.js"), "utf8");
const FILE_SEARCH = fs.readFileSync(path.join(__dirname, "..", "dist", "file-search.js"), "utf8");
const STATUS = fs.readFileSync(path.join(__dirname, "..", "dist", "status-info.js"), "utf8");

const FUNCTIONS = [
  "sessionDir",
  "syncFilesRoot",
  "setFilesRoot",
  "refreshFiles",
  "toggleFilesDir",
  "runFilesFind",
  "onFilesFilterInput",
  "setFilesMode",
  "focusFilesFilter",
  "runFilesSearch",
  "openSearchHit",
  "fileRowId",
  "buildSearchRow",
  "visibleFileRows",
  "renderFilesPanel",
  "buildFileRow",
  "showFileChanges",
  "mentionTarget",
  "mentionInSession",
  "fileContextMenu",
  "moveFilesSelection",
  "onFilesKey",
  "openFilePreview",
  "fileCommonActions",
  "renderFilePreview",
  "fileJumpBack",
  "goToDefinition",
  "refreshCleanEditors",
  "saveFileEdit",
  "settleFileEdits",
  "renderFileEditor",
];

function sandboxFor({ replies = {}, sessions = [] } = {}) {
  const win = {};
  vm.runInNewContext(STATUS, { window: win });
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "dist", "loader.js"), "utf8"), { window: win });
  vm.runInNewContext(FILES, { window: win });
  vm.runInNewContext(FILE_EDIT, { window: win });
  vm.runInNewContext(FILE_SEARCH, { window: win });
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "dist", "shortcuts.js"), "utf8"), { window: win });
  const els = new Map();
  // The stub keeps children across `innerHTML = ""`; a real list does not.
  const list = stubEl();
  const clearing = new Proxy(list, {
    set(t, p, v) {
      if (p === "innerHTML") t.children.length = 0;
      t[p] = v;
      return true;
    },
  });
  els.set("files-list", clearing);
  const calls = [];
  const menus = [];
  const workspace = { panes: [null], focused: 0 };
  const sandbox = {
    ...win,
    state: { sessions, activeTab: null, open: new Map(), settings: {} },
    document: { createElement: () => stubEl(), hidden: false, activeElement: null },
    $: (id) => els.get(id) || (els.set(id, stubEl()), els.get(id)),
    svgIcon: () => "<svg/>",
    escapeHtml: (s) => String(s),
    displayName: (s) => s.name,
    dlog: () => {},
    flashToast: () => {},
    uiAlert: (m) => calls.push(["alert", m]),
    copyText: () => {},
    renderMarkdown: () => {},
    renderMermaidIn: () => {},
    openScratchInEditor: () => {},
    openSession: async () => {},
    pickDirectory: async () => null,
    ensureHighlight: async () => false,
    showContextMenu: (_x, _y, items) => menus.push(items),
    renderTabs: () => {},
    openDiffViewer: (spec) => calls.push(["openDiffViewer", spec]),
    openFileHistory: (dir, rel) => calls.push(["openFileHistory", dir, rel]),
    renderBlameGutter: async (_code, abs) => calls.push(["renderBlameGutter", abs]),
    ensureFreePane: () => {
      if (workspace.panes[workspace.focused] != null) {
        workspace.panes.push(null);
        workspace.focused = workspace.panes.length - 1;
      }
    },
    ws: () => workspace,
    assignToFocusedPane: (key) => {
      workspace.panes[workspace.focused] = key;
      sandbox.state.activeTab = key;
    },
    openViewTab: (key, name, build) => {
      if (!sandbox.state.open.has(key)) {
        sandbox.state.open.set(key, { kind: "view", el: stubEl(), name });
      }
      sandbox.assignToFocusedPane(key);
      build(sandbox.state.open.get(key).el);
    },
    navigator: { platform: "MacIntel" },
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      const r = replies[cmd];
      return typeof r === "function" ? r(args) : r;
    },
    uiChoice: async (spec) => {
      calls.push(["uiChoice", spec.message]);
      return typeof replies.uiChoice === "function" ? replies.uiChoice(spec) : replies.uiChoice ?? null;
    },
    setTimeout,
    clearTimeout,
    FILES_FIND_LIMIT: 200,
    FILES_SEARCH_DELAY_MS: 0,
    toggleFilesPanel: (open) => calls.push(["toggleFilesPanel", open]),
    uiPrompt: async () => null,
    HIGHLIGHT_MAX_CHARS: 400000,
    EDIT_SYNC_HIGHLIGHT_MAX: 60000,
  };
  vm.createContext(sandbox);
  vm.runInContext(
    `var filesPanel = { open: true, root: null, rootSession: null, pinned: false,
      showIgnored: false, changedOnly: false, children: {}, expanded: new Set(), expandedByRoot: new Map(),
      status: null, index: null, query: "", matches: null, capped: false,
      selected: null, error: null, seq: 0, sig: "", mode: "files",
      search: { query: "", caseSensitive: false, wholeWord: false, result: null, busy: false, note: null, seq: 0 } };
    var fileJumps = [];
    var filesFindTimer = null;`,
    sandbox
  );
  for (const fn of FUNCTIONS) vm.runInContext(extractFunction(APP, fn), sandbox);
  return { sandbox, els, calls, menus, workspace };
}

const entry = (rel, isDir = false) => ({
  rel,
  name: rel.split("/").pop(),
  isDir,
  isSymlink: false,
  ignored: false,
  size: 12,
});

test("FUNCTIONS covers every function of the panel section", () => {
  const start = APP.indexOf("// ── Files panel ──");
  const end = APP.indexOf("// ── Workflows (plan → review → implement → PR pipeline)");
  const declared = [...APP.slice(start, end).matchAll(/^(?:async )?function (\w+)\(/gm)].map(
    (m) => m[1]
  );
  const exempt = new Set([
    "toggleFilesPanel",
    "openShellAt",
    "pickFilesRoot",
    "initFilesPanel",
    "ensureHighlight",
  ]);
  for (const name of declared) {
    assert.ok(FUNCTIONS.includes(name) || exempt.has(name), `${name} is not smoke-tested`);
  }
});

test("the panel follows the focused session and renders the tree with marks", async () => {
  const { sandbox, els } = sandboxFor({
    sessions: [{ id: "s1", name: "work", cwd: "/r/clash" }],
    replies: {
      explorer_list: ({ dirs }) =>
        Object.fromEntries(
          dirs.map((d) => [d, d === "" ? [entry("src", true), entry("README.md")] : [entry("src/a.rs")]])
        ),
      explorer_git_status: {
        branch: "main",
        ahead: 1,
        behind: 0,
        entries: [{ rel: "src/a.rs", mark: "modified", staged: false }],
      },
      explorer_read: { kind: "text", size: 1, text: "x" },
    },
  });
  sandbox.state.activeTab = "s1";
  sandbox.syncFilesRoot();
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(sandbox.filesPanel.root, "/r/clash");
  assert.equal(sandbox.filesPanel.rootSession, "s1");
  assert.match(els.get("files-branch").textContent, /main ↑1/);
  let rows = els.get("files-list").children;
  assert.deepEqual(rows.map((r) => r.dataset.rel), ["src", "README.md"]);
  // The collapsed folder carries the "contains changes" dot.
  assert.ok(descendants(rows[0]).some((c) => c.textContent === "•"));

  await sandbox.toggleFilesDir("src");
  rows = els.get("files-list").children;
  assert.deepEqual(rows.map((r) => r.dataset.rel), ["src", "src/a.rs", "README.md"]);
  assert.ok(descendants(rows[1]).some((c) => c.textContent === "M"));

  // Keyboard: ↓ selects, Enter on a file opens its preview.
  const key = (k, extra = {}) => sandbox.onFilesKey({ key: k, preventDefault() {}, stopPropagation() {}, ...extra });
  key("ArrowDown");
  key("ArrowDown");
  assert.equal(sandbox.filesPanel.selected, "src/a.rs");
  key("Enter");
  assert.ok(sandbox.state.open.has("view:file:/r/clash/src/a.rs"));
  await new Promise((r) => setTimeout(r, 0));
});

test("previews share one pane and a click replaces a transient one", async () => {
  const { sandbox, workspace } = sandboxFor({
    replies: { explorer_read: { kind: "text", size: 3, text: "a\nb\n", path: "/x" } },
  });
  workspace.panes = ["s1"];
  sandbox.openFilePreview("/r/a.rs");
  assert.deepEqual(workspace.panes, ["s1", "view:file:/r/a.rs"]);
  sandbox.openFilePreview("/r/b.rs");
  assert.deepEqual(workspace.panes, ["s1", "view:file:/r/b.rs"]);
  assert.ok(!sandbox.state.open.has("view:file:/r/a.rs"), "transient preview was replaced");
  sandbox.openFilePreview("/r/b.rs", { keep: true });
  sandbox.openFilePreview("/r/c.rs");
  assert.ok(sandbox.state.open.has("view:file:/r/b.rs"), "kept preview survives");
  assert.deepEqual(workspace.panes, ["s1", "view:file:/r/c.rs"]);
  await new Promise((r) => setTimeout(r, 0));
});

test("every preview kind renders without throwing", async () => {
  for (const p of [
    { kind: "text", size: 5, text: "fn main() {}\n" },
    { kind: "markdown", size: 5, text: "# hi" },
    { kind: "image", size: 5, base64: "AAAA", mime: "image/png" },
    { kind: "binary", size: 5 },
    { kind: "too-large", size: 5e7 },
  ]) {
    const { sandbox } = sandboxFor({ replies: { explorer_read: p } });
    await sandbox.renderFilePreview(stubEl(), "/r/main.rs");
  }
  const { sandbox } = sandboxFor({
    replies: {
      explorer_read: () => {
        throw "gone";
      },
    },
  });
  await sandbox.renderFilePreview(stubEl(), "/r/missing.rs");
});

test("finder results render, and mention types into the running session", async () => {
  const { sandbox, els, calls, menus } = sandboxFor({
    sessions: [{ id: "s1", name: "work", cwd: "/r/clash" }],
    replies: {
      explorer_find: { matches: [{ rel: "src/app.rs", score: 9, positions: [4, 5, 6] }], capped: true },
      send_input: null,
    },
  });
  sandbox.filesPanel.root = "/r/clash";
  sandbox.filesPanel.query = "app";
  await sandbox.runFilesFind();
  const rows = els.get("files-list").children;
  assert.equal(rows[0].dataset.rel, "src/app.rs");
  assert.equal(sandbox.filesPanel.selected, "src/app.rs");

  sandbox.state.activeTab = "s1";
  sandbox.state.open.set("s1", { kind: "agent", term: {}, el: stubEl() });
  await sandbox.mentionInSession("/r/clash/src/app.rs");
  assert.equal(
    JSON.stringify(calls.find((c) => c[0] === "send_input")),
    JSON.stringify(["send_input", { sessionId: "s1", text: "@src/app.rs " }])
  );

  sandbox.fileContextMenu({ ...entry("src", true) }, 0, 0);
  sandbox.fileContextMenu(entry("src/app.rs"), 0, 0);
  assert.ok(menus[1].some((it) => it && it.label === "Mention in session"));
});

test("a mention with no running session explains instead of failing", async () => {
  const { sandbox, calls } = sandboxFor();
  await sandbox.mentionInSession("/r/a.rs");
  assert.ok(!calls.some((c) => c[0] === "send_input"));
});

test("the changed-files list: flat rows, a click shows what changed, the menu offers history", async () => {
  const { sandbox, els, calls, menus } = sandboxFor({
    replies: {
      explorer_list: { "": [entry("src", true)] },
      explorer_git_status: {
        branch: "main",
        ahead: 0,
        behind: 0,
        entries: [
          { rel: "src/a.rs", mark: "modified", staged: false },
          { rel: "new/", mark: "untracked", staged: false },
        ],
      },
    },
  });
  sandbox.setFilesRoot("/r/clash");
  await new Promise((r) => setTimeout(r, 0));
  sandbox.filesPanel.changedOnly = true;
  sandbox.renderFilesPanel();
  const rows = els.get("files-list").children;
  assert.equal(JSON.stringify(rows.map((r) => r.dataset.rel)), JSON.stringify(["src/a.rs", "new"]));
  rows[0].onclick();
  const opened = calls.find((c) => c[0] === "openDiffViewer");
  assert.equal(JSON.stringify(opened[1]), JSON.stringify({ title: "a.rs", dir: "/r/clash", paths: ["src/a.rs"] }));

  sandbox.fileContextMenu({ rel: "src/a.rs", name: "a.rs", isDir: false, changed: "modified" }, 0, 0);
  const labels = menus[0].filter(Boolean).map((it) => it.label);
  assert.ok(labels.includes("Show changes") && labels.includes("Show history") && labels.includes("Annotate"));
  menus[0].find((it) => it && it.label === "Show history").action();
  assert.equal(JSON.stringify(calls.find((c) => c[0] === "openFileHistory")), JSON.stringify(["openFileHistory", "/r/clash", "src/a.rs"]));

  // A clean tree says so instead of showing nothing.
  sandbox.filesPanel.status = { branch: "main", entries: [] };
  sandbox.renderFilesPanel();
  assert.match(els.get("files-list").innerHTML, /working tree is clean/);
});

test("Annotate asks for the blame gutter on a text preview", async () => {
  const { sandbox, calls } = sandboxFor({ replies: { explorer_read: { kind: "text", size: 3, text: "a\nb\n" } } });
  await sandbox.renderFilePreview(stubEl(), "/r/main.rs", { blame: true });
  assert.equal(JSON.stringify(calls.find((c) => c[0] === "renderBlameGutter")), JSON.stringify(["renderBlameGutter", "/r/main.rs"]));
});

// A DOM stand-in that keeps listeners, so the editor's keys can be driven.
function liveEl(tag = "div") {
  const o = {
    tagName: tag.toUpperCase(),
    children: [],
    listeners: {},
    style: {},
    dataset: {},
    value: "",
    selectionStart: 0,
    selectionEnd: 0,
    classList: { add() {}, remove() {}, toggle() {}, contains: () => false },
    setAttribute() {},
    querySelectorAll: () => [],
    querySelector: () => liveEl(),
    select() {},
    replaceChildren: () => (o.children.length = 0),
    insertBefore: (c) => (o.children.unshift(c), c),
    append: (...c) => o.children.push(...c),
    appendChild: (c) => (o.children.push(c), c),
    addEventListener: (t, f) => (o.listeners[t] = f),
    focus() {},
    remove() {},
    setSelectionRange: (a, b) => ((o.selectionStart = a), (o.selectionEnd = b)),
    getBoundingClientRect: () => ({ width: 0, height: 0 }),
  };
  return o;
}

// Open `/r/a.rs` in edit mode; returns the pieces a test drives.
async function editorFor(replies, opts = { edit: true }) {
  const ctx = sandboxFor({ replies });
  const made = [];
  ctx.sandbox.document.createElement = (tag) => (made.push(liveEl(tag)), made[made.length - 1]);
  const parts = new Map();
  const root = liveEl();
  root.querySelector = (sel) => parts.get(sel) || (parts.set(sel, liveEl()), parts.get(sel));
  const key = "view:file:/r/a.rs";
  ctx.sandbox.state.open.set(key, { kind: "view", el: root, transient: true });
  await ctx.sandbox.renderFilePreview(root, "/r/a.rs", opts);
  const entry = ctx.sandbox.state.open.get(key);
  const ta = made.find((e) => e.tagName === "TEXTAREA");
  const findInput = made.find((e) => e.className === "file-find-input");
  const marks = made.find((e) => e.className === "file-find-layer");
  const press = (k, extra = {}) =>
    ta.listeners.keydown({ key: k, preventDefault() {}, stopPropagation() {}, ...extra });
  const type = (value) => {
    ta.value = value;
    ta.selectionStart = ta.selectionEnd = value.length;
    ta.listeners.input({ inputType: "insertText" });
  };
  const tick = () => new Promise((r) => setTimeout(r, 0));
  return { ...ctx, entry, ta, findInput, marks, press, type, tick, key, root, parts, made };
}

test("edit mode: typing marks the tab dirty and ⌘S saves against the stamp it loaded", async () => {
  const { entry, ta, press, type, tick, calls } = await editorFor({
    explorer_read: { kind: "text", size: 6, text: "a\r\nb\r\n", stamp: "s1" },
    explorer_write: { stamp: "s2", size: 9 },
  });
  assert.ok(entry.edit, "the tab is in edit mode");
  assert.equal(entry.transient, true, "a file only looked at is still replaced by the next click");
  assert.equal(ta.value, "a\nb\n");
  type("a\nb\nc");
  assert.equal(entry.dirty, true);
  assert.equal(entry.transient, false, "an edited tab is never replaced by the next click");
  press("s", { metaKey: true });
  await tick();
  const write = calls.find((c) => c[0] === "explorer_write");
  // The file's own line endings go back to disk.
  assert.equal(
    JSON.stringify(write[1]),
    JSON.stringify({ root: "/r", rel: "a.rs", text: "a\r\nb\r\nc", expected: "s1" })
  );
  assert.equal(entry.edit.stamp, "s2");
  assert.equal(entry.dirty, false);
});

test("edit mode: Tab indents, ⌘Z undoes, and a rebuild of the tab keeps the text", async () => {
  const { sandbox, entry, ta, press, root } = await editorFor({
    explorer_read: { kind: "text", size: 1, text: "x", stamp: "s1" },
  });
  ta.setSelectionRange(1, 1);
  press("Tab");
  assert.equal(ta.value, "x ");
  press("Enter");
  assert.equal(ta.value, "x \n");
  press("z", { metaKey: true });
  press("z", { metaKey: true });
  assert.equal(ta.value, "x");
  press("z", { metaKey: true, shiftKey: true });
  assert.equal(entry.edit.text, "x ");
  // Reopening the same file re-renders the tab: the unsaved text survives.
  await sandbox.renderFilePreview(root, "/r/a.rs");
  assert.equal(entry.edit.text, "x ");
});

test("a save over a file that changed asks, and overwrite drops the stamp", async () => {
  let n = 0;
  const { entry, type, press, tick, calls } = await editorFor({
    explorer_read: { kind: "text", size: 1, text: "x", stamp: "s1" },
    explorer_write: () => {
      if (n++ === 0) throw "changed-on-disk: the file changed since it was opened";
      return { stamp: "s3", size: 2 };
    },
    uiChoice: "overwrite",
  });
  type("xy");
  press("s", { metaKey: true });
  await tick();
  await tick();
  const writes = calls.filter((c) => c[0] === "explorer_write");
  assert.equal(JSON.stringify(writes.map((w) => w[1].expected)), JSON.stringify(["s1", null]));
  assert.equal(entry.edit.stamp, "s3");
});

test("closing an edited tab asks first, and a clean one does not", async () => {
  const { sandbox, type, key, calls } = await editorFor({
    explorer_read: { kind: "text", size: 1, text: "x", stamp: "s1" },
    uiChoice: null,
  });
  assert.equal(await sandbox.settleFileEdits(key), true);
  assert.ok(!calls.some((c) => c[0] === "uiChoice"));
  type("xy");
  assert.equal(await sandbox.settleFileEdits(key), false, "Cancel keeps the tab");
  // Every user-facing close of a file tab goes through the question.
  const closeTab = extractFunction(APP, "closeTab");
  assert.match(closeTab, /settleFileEdits\(sid\)/);
});

test("a file that cannot be edited says why instead of opening an editor", async () => {
  const ctx = sandboxFor({ replies: { explorer_read: { kind: "text", size: 1, text: "x", stamp: "s", lossy: true } } });
  const toasts = [];
  ctx.sandbox.flashToast = (m) => toasts.push(m);
  const key = "view:file:/r/a.rs";
  ctx.sandbox.state.open.set(key, { kind: "view", el: stubEl() });
  await ctx.sandbox.renderFilePreview(stubEl(), "/r/a.rs", { edit: true });
  assert.equal(ctx.sandbox.state.open.get(key).edit, undefined);
  assert.match(toasts[0], /UTF-8/);
});

test("edit mode: ⌘F finds, Enter and ⌘G move between matches, ⌘L goes to a line", async () => {
  const { sandbox, entry, ta, findInput, marks, press, tick } = await editorFor({
    explorer_read: { kind: "text", size: 20, text: "foo\nbar foo\nFoo\n", stamp: "s1" },
  });
  press("f", { metaKey: true });
  assert.equal(entry.edit.find.open, true);
  findInput.value = "foo";
  findInput.listeners.input({});
  // Smart case: three matches, the first selected.
  assert.equal(marks.children.length, 3);
  assert.deepEqual([ta.selectionStart, ta.selectionEnd], [0, 3]);
  findInput.listeners.keydown({ key: "Enter", preventDefault() {}, stopPropagation() {} });
  assert.deepEqual([ta.selectionStart, ta.selectionEnd], [8, 11]);
  press("g", { metaKey: true, shiftKey: true });
  assert.equal(ta.selectionStart, 0);
  findInput.listeners.keydown({ key: "Escape", preventDefault() {}, stopPropagation() {} });
  assert.equal(entry.edit.find.open, false);
  assert.equal(marks.children.length, 0);
  // Go to line 3, column 2.
  sandbox.uiPrompt = async () => "3:2";
  press("l", { metaKey: true });
  await tick();
  assert.equal(ta.selectionStart, 13);
});

test("a file opened at a line starts the editor's caret there, also when already editing", async () => {
  const ctx = sandboxFor({ replies: { explorer_read: { kind: "text", size: 9, text: "a\nbb\nccc\n", stamp: "s" } } });
  const key = "view:file:/r/a.rs";
  ctx.sandbox.state.open.set(key, { kind: "view", el: stubEl() });
  await ctx.sandbox.renderFilePreview(stubEl(), "/r/a.rs", { edit: true, line: 3 });
  const entry = ctx.sandbox.state.open.get(key);
  assert.equal(entry.edit.start, 5);
  await ctx.sandbox.renderFilePreview(stubEl(), "/r/a.rs", { line: 2 });
  assert.equal(entry.edit.start, 2);
  // The diff viewer's double-click hands its line to the preview.
  assert.match(extractFunction(APP, "buildDiffFile"), /openFilePreview\(abs, \{ edit: true, line: Number\(row\.dataset\.ln\) \}\)/);
  ctx.sandbox.openFilePreview("/r/b.rs", { line: 3, col: 1, len: 2 });
  await new Promise((r) => setTimeout(r, 0));
  const opened = ctx.sandbox.state.open.get("view:file:/r/b.rs").edit;
  assert.deepEqual([opened.start, opened.end], [6, 8]);
});

test("a text file opens straight in the editor; Markdown opens rendered, with Edit", async () => {
  const text = await editorFor({ explorer_read: { kind: "text", size: 1, text: "x", stamp: "s1" } }, {});
  assert.ok(text.entry.edit, "no Edit step for a text file");
  const md = await editorFor({ explorer_read: { kind: "markdown", size: 4, text: "# hi", stamp: "s1" } }, {});
  assert.equal(md.entry.edit, undefined);
  const edit = md.parts.get(".file-view-actions").children.find((b) => /Edit/.test(b.innerHTML));
  await edit.onclick();
  assert.equal(md.entry.edit.kind, "markdown");
  // Annotate is a read-only view: the editor is left for it.
  const blame = await editorFor({ explorer_read: { kind: "text", size: 1, text: "x", stamp: "s1" } }, { blame: true });
  assert.equal(blame.entry.edit, undefined);
  assert.ok(blame.calls.some((c) => c[0] === "renderBlameGutter"));
});

test("the editor's keys: pairs close, ⌘/ comments, ⌥↓ moves a line, ⇧⌘K deletes it", async () => {
  const { ta, press } = await editorFor({ explorer_read: { kind: "text", size: 4, text: "a\nb\n", stamp: "s1" } });
  ta.setSelectionRange(1, 1);
  press("(");
  assert.equal(ta.value, "a()\nb\n");
  press(")");
  assert.deepEqual([ta.value, ta.selectionStart], ["a()\nb\n", 3]);
  press("Backspace");
  press("Backspace");
  press("Backspace");
  assert.equal(ta.value, "a()\nb\n", "a plain backspace is the field's own");
  press("/", { metaKey: true });
  assert.equal(ta.value, "// a()\nb\n");
  press("ArrowDown", { altKey: true });
  assert.equal(ta.value, "b\n// a()\n");
  press("k", { metaKey: true, shiftKey: true });
  assert.equal(ta.value, "b\n");
  ta.setSelectionRange(0, 0);
  press("d", { metaKey: true, shiftKey: true });
  assert.equal(ta.value, "b\nb\n");
});

test("replace: one match at a time, or all of them, each an undo step", async () => {
  const { ta, findInput, press, made } = await editorFor({
    explorer_read: { kind: "text", size: 12, text: "foo bar foo\n", stamp: "s1" },
  });
  press("f", { metaKey: true });
  findInput.value = "foo";
  findInput.listeners.input({});
  const replace = made.filter((e) => e.className === "file-find-input")[1];
  replace.value = "x";
  replace.listeners.input({});
  replace.listeners.keydown({ key: "Enter", preventDefault() {}, stopPropagation() {} });
  assert.equal(ta.value, "x bar foo\n");
  assert.deepEqual([ta.selectionStart, ta.selectionEnd], [6, 9], "the next match is selected");
  press("z", { metaKey: true });
  assert.equal(ta.value, "foo bar foo\n");
  made.find((b) => b.tagName === "BUTTON" && /All/.test(b.innerHTML)).onclick();
  assert.equal(ta.value, "x bar x\n");
});

test("an editor with nothing unsaved follows the file on disk", async () => {
  let disk = { kind: "text", size: 1, text: "x", stamp: "s1" };
  const { sandbox, entry, ta, type, tick, workspace, key } = await editorFor({ explorer_read: () => disk });
  workspace.panes = [key];
  disk = { kind: "text", size: 2, text: "xy", stamp: "s2" };
  sandbox.refreshCleanEditors();
  await tick();
  assert.deepEqual([ta.value, entry.edit.stamp, !!entry.dirty], ["xy", "s2", false]);
  // Unsaved text is never replaced: the save is what asks.
  type("mine");
  disk = { kind: "text", size: 3, text: "xyz", stamp: "s3" };
  sandbox.refreshCleanEditors();
  await tick();
  assert.deepEqual([ta.value, entry.edit.stamp], ["mine", "s2"]);
});

const hit = (rel, line, definition = false) => ({ rel, line, col: 2, len: 3, text: "a run b", start: 2, end: 5, definition });
const found = (hits) => ({ hits, files: new Set(hits.map((h) => h.rel)).size, capped: false, stopped: false, partial: false });

test("search in files: the box asks, results group by file, Enter opens the line", async () => {
  const { sandbox, els, calls } = sandboxFor({
    replies: {
      explorer_search: found([hit("src/a.rs", 3), hit("src/a.rs", 9), hit("b.rs", 1)]),
      explorer_read: { kind: "text", size: 20, text: "l1\nl2\nl3 run\n", stamp: "s" },
    },
  });
  sandbox.filesPanel.root = "/r";
  sandbox.setFilesMode("search", "run");
  await new Promise((r) => setTimeout(r, 0));
  const asked = calls.find((c) => c[0] === "explorer_search")[1];
  assert.equal(
    JSON.stringify(asked),
    JSON.stringify({ root: "/r", query: "run", caseSensitive: null, wholeWord: false, definition: false, from: null, limit: 500 })
  );
  assert.equal(els.get("files-search-note").textContent, "3 results in 2 files");
  const rows = els.get("files-list").children;
  assert.deepEqual(rows.map((r) => r.dataset.rel), ["src/a.rs", "src/a.rs:3", "src/a.rs:9", "b.rs", "b.rs:1"]);
  assert.match(rows[1].innerHTML, /a <mark>run<\/mark> b/);
  // The first hit is selected: Enter opens it with the match selected.
  assert.equal(sandbox.filesPanel.selected, "src/a.rs:3");
  const key = (k) => sandbox.onFilesKey({ key: k, preventDefault() {}, stopPropagation() {} });
  key("Enter");
  await new Promise((r) => setTimeout(r, 0));
  const ed = sandbox.state.open.get("view:file:/r/src/a.rs").edit;
  assert.deepEqual([ed.start, ed.end], [8, 11]);
  // Too short to search; Esc clears the box, then goes back to the tree.
  els.get("files-filter").value = "r";
  sandbox.filesPanel.search.query = "r";
  await sandbox.runFilesSearch();
  assert.match(els.get("files-search-note").textContent, /at least 2/);
  key("Escape");
  key("Escape");
  assert.equal(sandbox.filesPanel.mode, "files");
});

test("go to definition: one declaration is a jump with a way back, several are listed", async () => {
  let answer = found([hit("lib.rs", 7, true)]);
  const { sandbox, els, entry, ta, tick, calls } = await editorFor({
    explorer_read: { kind: "text", size: 10, text: "let a = run();\n", stamp: "s1" },
    explorer_search: () => answer,
  });
  const toasts = [];
  sandbox.flashToast = (m) => toasts.push(m);
  sandbox.filesPanel.root = "/r";
  ta.setSelectionRange(9, 9);
  ta.listeners.click({ metaKey: true, preventDefault() {} });
  await tick();
  await tick();
  const asked = calls.find((c) => c[0] === "explorer_search")[1];
  assert.deepEqual([asked.query, asked.definition, asked.wholeWord, asked.from], ["run", true, true, "a.rs"]);
  assert.ok(sandbox.state.open.has("view:file:/r/lib.rs"), "the declaring file opened");
  assert.equal(sandbox.fileJumps.length, 1);
  assert.equal(sandbox.fileJumpBack(), true);
  await tick();
  assert.equal(sandbox.state.activeTab, "view:file:/r/a.rs");
  assert.equal(sandbox.fileJumpBack(), false);

  // Several declarations: listed where a search lists its results.
  answer = found([hit("lib.rs", 7, true), hit("other.rs", 2, true)]);
  await sandbox.goToDefinition("/r/a.rs", { word: "run", start: 8, end: 11 }, entry.edit);
  assert.equal(sandbox.filesPanel.mode, "search");
  assert.match(els.get("files-search-note").textContent, /^2 definitions of run — 2 results in 2 files/);
  // Nothing found at all says so, and remembers no jump.
  const before = sandbox.fileJumps.length;
  answer = found([]);
  await sandbox.goToDefinition("/r/a.rs", { word: "run", start: 8, end: 11 }, entry.edit);
  assert.match(toasts.pop(), /No definition of run/);
  assert.equal(sandbox.fileJumps.length, before);
});
