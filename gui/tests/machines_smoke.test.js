// node --test gui/tests/ — the Machines view's actions on a paired clash,
// against a stub DOM: every call is a named `peer_call`, never a path, and a
// key that answers waits for a second click like the phone's.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { extractFunction, stubEl, descendants } = require("./extract-fn.js");

const DIST = path.join(__dirname, "..", "dist");
const APP = fs.readFileSync(path.join(DIST, "app.js"), "utf8");

function sandbox(replies) {
  const win = {};
  for (const f of ["remote-model.js", "status-info.js", "attention.js", "wf-decisions.js"]) {
    vm.runInNewContext(fs.readFileSync(path.join(DIST, f), "utf8"), { window: win });
  }
  const calls = [];
  const opened = new Map();
  const sb = {
    ...win,
    state: { open: new Map(), settings: {} },
    document: { createElement: (t) => stubEl(t), hidden: false, body: stubEl() },
    escapeHtml: (s) => String(s),
    flashToast: () => {},
    fitAll: () => {},
    hideBrowserWebviews: () => {},
    wireBackdropDismiss: () => {},
    busyButton: async (_b, fn) => fn(),
    TERM_THEME: {},
    setInterval: () => 0,
    clearInterval: () => {},
    // A pause (the watch loop's) never ends in the test: the loop parks
    // after its first round instead of keeping the process alive.
    setTimeout: (f, ms) => (ms > 300 ? 0 : setTimeout(f, ms)),
    openViewTab: (key, name, build) => {
      const el = stubEl();
      el.isConnected = true; // on screen: the screen watch runs
      opened.set(key, { name, el });
      sb.state.open.set(key, { el });
      build(el);
    },
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      const r = replies[args && args.call && args.call.call];
      if (r instanceof Error) throw r.message;
      return typeof r === "function" ? r(args) : r;
    },
  };
  vm.createContext(sb);
  vm.runInContext("var machinesStates = new Map();", sb);
  for (const fn of ["peerRowsEl", "openPeerSession", "openPeerDecisions"]) vm.runInContext(extractFunction(APP, fn), sb);
  return { sb, calls, opened };
}

const peer = { name: "studio", url: "http://100.1.2.3:7878" };
const tick = () => new Promise((r) => setTimeout(r, 0));
const find = (el, pred) => descendants(el).find(pred);

test("a paired clash's card lists what waits there, and a session opens to answer it", async () => {
  const state = {
    sessions: [{ id: "s1", name: "api work", status: "Prompting", is_running: true }],
    workflows: [],
  };
  const { sb, calls, opened } = sandbox({
    screen: { lines: ["Proceed?", "❯ 1. Yes", "  2. No"], prompt: { question: "Proceed?", choices: [{ key: "1", label: "Yes" }, { key: "2", label: "No" }] } },
    keys: null,
  });
  sb.machinesStates.set(peer.url, { state });
  const rows = sb.peerRowsEl(peer);
  assert.equal(rows.children.length, 1);
  rows.children[0].onclick({ stopPropagation() {} });
  await tick();
  const tab = opened.get(`view:peer:${peer.url}#s1`);
  assert.ok(tab, "the session opens in its own tab");
  assert.equal(JSON.stringify(calls.map((c) => c[1].call)), JSON.stringify([{ call: "screen", session: "s1" }]));

  // An option answers, so the first click arms and only the second sends.
  const yes = find(tab.el, (e) => e.className && e.className.startsWith("mx-choice") && /Yes/.test(e.textContent));
  yes.onclick();
  assert.ok(!calls.some((c) => c[1].call.call === "keys"));
  const armed = find(tab.el, (e) => e.className && e.className.startsWith("mx-choice") && /Click again/.test(e.textContent));
  armed.onclick();
  await tick();
  const keys = calls.find((c) => c[1].call.call === "keys");
  assert.equal(JSON.stringify(keys[1]), JSON.stringify({ url: peer.url, call: { call: "keys", key: "1", session: "s1" } }));
});

test("a refused call says why instead of failing silently", async () => {
  const { sb, opened } = sandbox({ screen: new Error("Actions are off on that clash: Settings → Remote → Allow actions.") });
  sb.openPeerSession(peer, "s1", "api work");
  await tick();
  const el = opened.get(`view:peer:${peer.url}#s1`).el;
  const err = find(el, (e) => e.className === "mx-error");
  assert.equal(err.hidden, false);
  assert.match(err.textContent, /Actions are off/);
});

test("a decision on a paired clash is answered there by option", async () => {
  const item = {
    project: "web",
    slug: "fix",
    meta: { title: "Fix login", status: "diff-review", iteration: 2 },
    decisions: [{ id: "D1", text: "Keep the flag?", status: "open", options: [{ key: "a", text: "keep" }, { key: "b", text: "drop" }], recommended: "a" }],
  };
  const { sb, calls } = sandbox({ decision: [] });
  const body = stubEl();
  sb.document.body = body;
  sb.openPeerDecisions(peer, item);
  const option = find(body, (e) => e.className && e.className.startsWith("mx-choice") && /^a\)/.test(e.textContent));
  assert.ok(option, "each option is a button");
  option.onclick();
  await tick();
  const sent = calls.find((c) => c[1].call.call === "decision");
  assert.equal(sent[1].call.project, "web");
  assert.equal(sent[1].call.id, "D1");
  assert.ok(!("token" in sent[1]), "the webview never sends a token");
});

test("the Machines view names calls, never paths or tokens", () => {
  const start = APP.indexOf("// ── Machines ──");
  const end = APP.indexOf("// Per-tab UI state (active sub-view");
  const section = APP.slice(start, end);
  assert.doesNotMatch(section, /\/api\//, "no route is spelled in the webview");
  // The model's own `token: ""` placeholder is the only token in the section.
  assert.doesNotMatch(section, /token:\s*(?!"")\S/, "no token is passed");
});

test("the screen is watched live, and typing goes in when that clash allows it", async () => {
  let n = 0;
  const { sb, calls, opened } = sandbox({
    screen: { lines: ["$"], hash: "aa", view: null },
    watch: () => (n++ === 0 ? { lines: ["$ ls"], hash: "bb", view: null } : new Promise(() => {})),
    input: null,
  });
  sb.machinesStates.set(peer.url, { state: { allow: { actions: true, control: true } } });
  sb.openPeerSession(peer, "s1", "shell");
  for (let i = 0; i < 5; i++) await tick();
  const kinds = calls.map((c) => c[1].call.call);
  assert.equal(JSON.stringify(kinds.slice(0, 2)), JSON.stringify(["screen", "watch"]));
  const watch = calls.find((c) => c[1].call.call === "watch")[1].call;
  assert.equal(watch.after, "aa", "the watch names the screen already shown");
  // With typing allowed the key bar is the keyboard one, and keys go at once.
  const el = opened.get(`view:peer:${peer.url}#s1`).el;
  const left = find(el, (e) => e.textContent === "←");
  assert.ok(left, "the keyboard key bar is shown");
  left.onclick();
  await tick();
  assert.ok(calls.some((c) => c[1].call.call === "keys" && c[1].call.key === "left"));
});
