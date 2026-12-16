// node --test gui/tests/ — the stream's view (stream-view.js) and its two hosts.
//
// The desktop (app/inbox.js `deskStream`) and the phone (remote.js
// `streamHost`) each hand the view a host; a name one of them lacks fails only
// when a card is clicked, in a webview with no console. This pins both hosts
// to `StreamView.HOST`, and renders the desktop's stream against a stub DOM.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { extractFunction, stubEl, descendants } = require("./extract-fn.js");

const DIST = path.join(__dirname, "..", "dist");
const read = (f) => fs.readFileSync(path.join(DIST, f), "utf8");
const APP = require("./app-src").appSource();
const REMOTE = read("remote/remote.js");

function loadView(doc) {
  const win = { getSelection: () => ({ removeAllRanges() {} }) };
  for (const f of ["keys.js", "status-info.js", "wf-pipeline.js", "attention.js", "briefing.js", "wf-decisions.js", "stream.js"]) vm.runInNewContext(read(f), { window: win });
  vm.runInNewContext(read("stream-view.js"), { window: win, document: doc, setTimeout });
  return win;
}

/// The object literal that follows `marker` in `src`, by brace matching.
function literalAfter(src, marker) {
  const at = src.indexOf(marker);
  assert.ok(at >= 0, `${marker} must exist`);
  let i = src.indexOf("{", at);
  const start = i;
  for (let depth = 0; i < src.length; i++) {
    if (src[i] === "{") depth++;
    else if (src[i] === "}" && --depth === 0) break;
  }
  return src.slice(start, i + 1);
}

test("both hosts give the view everything StreamView.HOST names", () => {
  const { StreamView } = loadView({});
  const hosts = {
    desktop: literalAfter(extractFunction(APP, "deskStream"), "StreamView.create("),
    phone: literalAfter(REMOTE, "const streamHost ="),
  };
  for (const [who, src] of Object.entries(hosts)) {
    for (const k of StreamView.HOST) assert.match(src, new RegExp(`(^|[\\s{,])${k}\\s*[:,(\\n}]`), `the ${who}'s host lacks ${k}`);
  }
});

test("a host that lacks a name is refused when the view is made", () => {
  const { StreamView } = loadView({});
  assert.throws(() => StreamView.create({ invoke() {} }), /lacks decide/);
});

function desktop() {
  const doc = { activeElement: null, createElement: (t) => stubEl(t), createTextNode: (t) => ({ text: t }) };
  const win = loadView(doc);
  const calls = [];
  const inboxEl = stubEl();
  const home = stubEl();
  const empty = stubEl();
  empty.style.display = "flex";
  const item = { project: "p", slug: "auth", decisions: [{ id: "D1", status: "open", text: "Gateway or services?", recommended: "a", options: [{ key: "a", text: "In the gateway" }, { key: "b", text: "In each service" }] }] };
  const rows = [
    { key: "session:m", kind: "session", sessionId: "m", title: "Migrate", reasons: ["is asking"], band: win.BAND.prompting, since: Date.now() },
    { key: "session:w", kind: "session", sessionId: "w", title: "Write docs", reasons: ["finished"], band: win.BAND.waiting, since: Date.now() },
    { key: "workflow:p/auth", kind: "workflow", project: "p", slug: "auth", title: "Auth refactor", reasons: ["1 decision"], band: win.BAND.decision, since: Date.now() },
  ];
  const sandbox = {
    ...win,
    window: win,
    document: doc,
    state: {
      sessions: [
        { id: "m", name: "Migrate", status: "Prompting", is_running: true, project: "-p" },
        { id: "w", name: "Write docs", status: "Waiting", is_running: true, project: "-p" },
      ],
      workflows: [item],
      open: new Map(),
    },
    inboxFilter: { filter: "all", query: "" },
    inboxSnoozes: {},
    inboxSelected: null,
    inboxMode: "stream",
    streamSince: 0,
    deskStreamView: null,
    homeMount: null,
    wfSelfWriteAt: 0,
    $: (id) => (id === "home-stream" ? home : id === "empty-state" ? empty : stubEl()),
    escapeHtml: String,
    saveWorkspaces: () => {},
    syncInbox: () => calls.push(["syncInbox"]),
    pruneSnoozes: (s) => s,
    flashToast: (t) => calls.push(["flash", t]),
    questionCardFor: () => null,
    refreshSessions: async () => calls.push(["refreshSessions"]),
    refreshWorkflows: async () => calls.push(["refreshWorkflows"]),
    openInboxRow: (r) => calls.push(["open", r.key]),
    openInbox: () => calls.push(["openInbox"]),
    inboxPageEl: () => inboxEl,
    showNewSessionModal: (o) => calls.push(["new", o.firstMessage]),
    streamInsight: async (what, identity) => (calls.push(["insight", what, identity]), what !== "dismiss"),
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "conversation_screen") return { prompt: { question: "Run the migration?", choices: [{ key: "1", label: "Yes" }, { key: "2", label: "No" }] } };
      if (cmd === "get_session_turns") return { turns: [{ answer: "The docs are written." }] };
      return [];
    },
  };
  vm.createContext(sandbox);
  for (const fn of ["inboxRows", "buildInboxShell", "renderInbox", "setInboxMode", "openStreamRef", "deskStream", "paintStream", "paintHomeStream", "paintStreams", "snoozeInboxRow", "unsnoozeInboxRow"]) {
    vm.runInContext(extractFunction(APP, fn), sandbox);
  }
  sandbox.inboxRows = () => rows;
  sandbox.inboxView = (rs) => ({ total: rs.length, blocking: 1, counts: {}, groups: [], filter: "all" });
  return { sandbox, calls, inboxEl, home };
}

const settle = () => new Promise((r) => setTimeout(r, 0));
const byClass = (root, cls) => descendants(root).filter((n) => n && String(n.className || "").split(/\s+/).includes(cls));
const textOf = (n) => [n.textContent || n.text || "", ...(n.children || []).map(textOf)].join("");

test("the Inbox tab in Stream mode paints one card per row, and reads what they quote", async () => {
  const { sandbox, calls, inboxEl } = desktop();
  sandbox.renderInbox(inboxEl);
  await settle();
  const cards = byClass(inboxEl, "sv-card");
  assert.equal(cards.length, 3);
  const all = cards.map(textOf).join("\n");
  assert.match(all, /Run the migration\?/);
  assert.match(all, /The docs are written\./);
  assert.match(all, /Gateway or services\?/);
  // The finished turn is read from the session's own project.
  const turns = calls.find(([c]) => c === "get_session_turns");
  assert.deepEqual(JSON.parse(JSON.stringify(turns[1])), { project: "-p", sessionId: "w", count: 1 });
  // The Inbox page has the talk box too, as the phone's does.
  assert.equal(byClass(inboxEl, "sv-talk").length, 1);
});

test("Mark as read hides a card until it changes, with nothing else done", async () => {
  const { sandbox, calls, inboxEl } = desktop();
  sandbox.renderInbox(inboxEl);
  await settle();
  const crosses = byClass(inboxEl, "sv-read");
  assert.deepEqual(crosses.map(textOf), ["Mark as read", "Mark as read", "Mark as read"]);
  assert.equal(crosses.length, 3);
  const before = calls.length;
  crosses[1].onclick();
  await new Promise((r) => setTimeout(r, 260));
  assert.deepEqual(Object.keys(sandbox.inboxSnoozes), ["session:w"]);
  assert.equal(sandbox.inboxSnoozes["session:w"].until, null);
  // Nothing was sent to the session, and nothing was opened.
  assert.deepEqual(calls.slice(before).filter(([c]) => c !== "flash"), [["syncInbox"]]);
});

test("the ball pulses when a card arrives or leaves, and not on the first paint", async () => {
  const { sandbox, inboxEl } = desktop();
  const all = sandbox.inboxRows();
  sandbox.renderInbox(inboxEl);
  await settle();
  const ball = byClass(inboxEl, "sv-ball")[0];
  const shots = () => ["hit"].filter((c) => ball.classList.contains(c));
  assert.deepEqual(shots(), []);
  sandbox.inboxRows = () => all.slice(0, 2);
  sandbox.paintStreams();
  await settle();
  assert.deepEqual(shots(), ["hit"]);
  // The class goes when the pulse ends, so the next one can start.
  ball.listeners.animationend.at(-1)();
  assert.deepEqual(shots(), []);
  sandbox.inboxRows = () => all;
  sandbox.paintStreams();
  await settle();
  assert.deepEqual(shots(), ["hit"]);
});

test("a decision answered on its card goes through the desktop's own command, then refreshes", async () => {
  const { sandbox, calls, inboxEl } = desktop();
  sandbox.renderInbox(inboxEl);
  await settle();
  const opt = byClass(inboxEl, "sv-opt").find((b) => /In the gateway/.test(textOf(b)));
  await opt.onclick();
  await settle();
  const done = calls.find(([c]) => c === "answer_workflow_decision");
  assert.deepEqual(JSON.parse(JSON.stringify(done[1])), { project: "p", slug: "auth", id: "D1", answer: "a) In the gateway" });
  assert.ok(calls.some(([c]) => c === "refreshWorkflows"));
});

test("a suggestion is decided on its card through the host, and stays when it was not", async () => {
  const { sandbox, calls, inboxEl } = desktop();
  const item = { identity: "workflow:deps", kind: "workflow", kindLabel: "Workflow item", title: "Bump the deps", why: "You asked 7 times.", saves: "", act: "Start planning", page: true };
  const rows = [{ key: "insights:workflow:deps", kind: "insights", identity: "workflow:deps", suggestion: item, title: "Bump the deps", reasons: ["review it"], band: sandbox.BAND.suggestions, since: Date.now() }];
  sandbox.inboxRows = () => rows;
  sandbox.renderInbox(inboxEl);
  await settle();
  const btn = (label) => byClass(inboxEl, "sv-btn").find((b) => textOf(b) === label);
  // A dismissal cancelled in its dialog decides nothing: the card stays.
  await btn("Dismiss").onclick({ currentTarget: btn("Dismiss") });
  await settle();
  assert.deepEqual(calls.filter(([c]) => c === "insight"), [["insight", "dismiss", "workflow:deps"]]);
  assert.equal(byClass(inboxEl, "sv-card").length, 1);
  await btn("Start planning").onclick({ currentTarget: btn("Start planning") });
  await settle();
  assert.deepEqual(calls.filter(([c]) => c === "insight")[1], ["insight", "act", "workflow:deps"]);
  assert.equal(byClass(inboxEl, "sv-card").length, 0);
  assert.match(byClass(inboxEl, "sv-done").map(textOf).join(""), /You acted on Bump the deps\./);
});

test("home shows a few cards and a talk box that starts a session with its text", async () => {
  const { sandbox, calls, home } = desktop();
  sandbox.paintHomeStream();
  await settle();
  assert.equal(byClass(home, "sv-card").length, 3);
  const talk = byClass(home, "sv-talk")[0];
  const input = descendants(talk).find((n) => n.tagName === "INPUT");
  input.value = "fix the flaky test";
  await talk.onsubmit({ preventDefault() {} });
  assert.deepEqual(calls.find(([c]) => c === "new"), ["new", "fix the flaky test"]);
});

test("a stream mount is not painted while home is hidden", () => {
  const { sandbox, home } = desktop();
  sandbox.$("empty-state").style.display = "none";
  sandbox.paintHomeStream();
  assert.equal(home.children.length, 0);
});

test("the phone's host reads no name before it is declared", () => {
  // The host is built at load: a shorthand naming a later `const` is a
  // TDZ error, and the phone's Inbox stays blank.
  const at = REMOTE.indexOf("const streamHost =");
  const lit = literalAfter(REMOTE, "const streamHost =");
  // Its top-level entries: split at depth-0 commas, comments dropped.
  const body = lit.slice(1, -1).replace(/\/\/[^\n]*/g, "");
  const entries = [];
  let depth = 0;
  let cur = "";
  for (const ch of body) {
    if ("([{".includes(ch)) depth++;
    else if (")]}".includes(ch)) depth--;
    if (ch === "," && depth === 0) {
      entries.push(cur.trim());
      cur = "";
    } else cur += ch;
  }
  entries.push(cur.trim());
  const named = entries.map((e) => /^(?:[\w$]+\s*:\s*)?([A-Za-z_$][\w$]*)$/.exec(e)).filter(Boolean).map((m) => m[1]);
  assert.ok(named.includes("flash"), "the host's names are read");
  for (const name of new Set(named)) {
    if (new RegExp(`function\\s+${name}\\s*\\(`).test(REMOTE)) continue;
    const decl = new RegExp(`(?:const|let)\\s+${name}\\b`).exec(REMOTE);
    assert.ok(decl && decl.index < at, `streamHost reads ${name} before it is declared`);
  }
});
