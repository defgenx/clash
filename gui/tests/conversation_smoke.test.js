// node --test gui/tests/ — smoke-render the Conversation and Subagents tabs
// against a stub DOM: the real app.js bodies, so a name that is not in scope
// fails here rather than at click time in a webview with no console.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { extractFunction, stubEl, descendants } = require("./extract-fn.js");

const APP = fs.readFileSync(path.join(__dirname, "..", "dist", "app.js"), "utf8");
const dist = (f) => fs.readFileSync(path.join(__dirname, "..", "dist", f), "utf8");

/// Every function of the Conversation view section.
const FUNCTIONS = [
  "openConversationTab",
  "openSubagentsTab",
  "mountConversation",
  "convLoad",
  "convSyncFollow",
  "convPaintStats",
  "convPaint",
  "convTurnEl",
  "convToolsEl",
  "convPaintOutline",
  "convJump",
  "convMarkActive",
  "convApplySearch",
  "convNextMatch",
  "buildSubagentsView",
];
const HELPERS = ["keeperEl"];

const T0 = Date.now() - 3600000;
const step = (o) => ({ at: T0 + 1000, kind: "tool", doing: "", done: "", what: "", detail: "", failed: false, ...o });
const TURNS = {
  turns: [
    {
      startedAt: T0,
      endedAt: T0 + 60000,
      prompt: "Fix the flaky test",
      end: "finished",
      tools: 2,
      files: ["src/a.rs"],
      todos: [],
      started: [],
      answer: "Done.",
      steps: [
        step({ doing: "Reading", done: "Read", what: "src/a.rs" }),
        step({ doing: "Asking a subagent to", done: "Asked a subagent to", what: "Check the rest", id: "toolu_1" }),
        step({ kind: "say", done: "Said", what: "Done.", detail: "Done." }),
      ],
    },
    { startedAt: T0 + 120000, endedAt: T0 + 130000, prompt: "Now the docs", end: "working", tools: 0, files: [], todos: [], started: [], answer: "", steps: [] },
  ],
  total: 40,
  truncated: false,
  stamp: "c1",
};
const CARDS = [
  { id: "agent-1", agentType: "Explore", description: "Check the rest", toolUseId: "toolu_1", model: "haiku", startedAt: T0 + 2000, endedAt: T0 + 9000, state: "finished", task: "Look", line: "Nothing else.", tools: 4, files: 0, turns: 1 },
];

function sandboxFor() {
  const win = {};
  vm.runInNewContext(dist("status-info.js"), { window: win });
  vm.runInNewContext(dist("conversation.js"), { window: win });
  const calls = [];
  const timers = [];
  const seen = { opened: [], subs: [] };
  const session = { id: "s1", name: "Feature work", project: "-w-app", is_running: true };
  const sandbox = {
    ...win,
    state: { open: new Map(), sessions: [session] },
    document: { createElement: (tag) => stubEl(tag), body: stubEl(), hidden: false },
    setInterval: (fn, ms) => (timers.push({ fn, ms }), timers.length),
    clearInterval: (id) => timers[id - 1] && (timers[id - 1].cleared = true),
    requestAnimationFrame: (fn) => fn(),
    renderMarkdown: (e, md) => (e.textContent = md),
    displayName: (s) => s.name,
    openSession: (sid) => seen.opened.push(sid),
    openViewTab: (key, name, build) => {
      if (!sandbox.state.open.has(key)) {
        const el = stubEl();
        el.isConnected = true;
        sandbox.state.open.set(key, { kind: "view", el, name });
      }
      build(sandbox.state.open.get(key).el);
    },
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "get_session_turns") return args.agentId ? { ...TURNS, turns: TURNS.turns.slice(0, 1), total: 1, stamp: "s1" } : args.stamp === "c1" ? null : TURNS;
      if (cmd === "get_subagent_cards") return CARDS;
      return null;
    },
  };
  vm.createContext(sandbox);
  for (const fn of [...FUNCTIONS, ...HELPERS]) vm.runInContext(extractFunction(APP, fn), sandbox);
  // `openConversationTab` hands subagents to the real opener: record them.
  const real = sandbox.openSubagentsTab;
  sandbox.openSubagentsTab = (s, pick) => (seen.subs.push(pick), real(s, pick));
  return { sb: sandbox, calls, timers, seen, session };
}

const settle = () => new Promise((r) => setImmediate(r));
const texts = (root) => descendants(root).map((e) => e.textContent).filter(Boolean);
const button = (root, label) => descendants(root).find((e) => e.tagName === "BUTTON" && e.textContent === label);
const cards = (root) => descendants(root).filter((e) => String(e.className || "").startsWith("conv-turn "));

test("FUNCTIONS covers every function of the Conversation view section", () => {
  const start = APP.indexOf("// ── Conversation view ──");
  const end = APP.indexOf("// ── Diff viewer ──");
  assert.ok(start > 0 && end > start, "the section markers exist");
  const declared = [...APP.slice(start, end).matchAll(/^(?:async )?function (\w+)\(/gm)].map((m) => m[1]);
  for (const name of declared) assert.ok(FUNCTIONS.includes(name), `${name} is not smoke-tested`);
});

test("the conversation lists its turns, figures, outline and subagent links", async () => {
  const { sb, calls, seen, session } = sandboxFor();
  sb.openConversationTab(session);
  await settle();
  await settle();
  const root = sb.state.open.get("view:conv:s1").el;
  const t = texts(root);
  for (const want of ["Feature work", "Conversation", "40 turns", "2 tool calls", "1 file changed", "Fix the flaky test", "Now the docs", "Done.", "Show 30 earlier turns", "TURNS · 40", "Read 1 file · started 1 subagent"])
    assert.ok(t.includes(want), want);
  assert.equal(cards(root).length, 2);
  assert.ok(cards(root)[1].className.includes("working"), "the live session's last turn is working");
  assert.equal(cards(root)[0].children[0].children[0].textContent, "#39", "turns are numbered in the whole conversation");
  assert.ok(calls.some(([c, a]) => c === "get_subagent_cards" && a.sessionId === "s1"), "a turn that started a subagent asks for the cards");
  await button(root, "Open subagent").onclick({ preventDefault() {} });
  assert.deepEqual(seen.subs, ["agent-1"]);
  button(root, "Open session").onclick();
  assert.deepEqual(seen.opened, ["s1"]);
});

test("a poll with nothing new repaints nothing, and closing the tab stops it", async () => {
  const { sb, calls, timers, session } = sandboxFor();
  sb.openConversationTab(session);
  await settle();
  await settle();
  const root = sb.state.open.get("view:conv:s1").el;
  root.isConnected = true;
  const before = cards(root);
  const poll = timers[0];
  assert.equal(poll.ms, sb.CONV_POLL_MS);
  poll.fn();
  await settle();
  const last = calls.filter(([c]) => c === "get_session_turns").pop()[1];
  assert.equal(last.stamp, "c1", "the poll sends what it has");
  assert.deepEqual(cards(root), before);
  sb.state.open.delete("view:conv:s1");
  poll.fn();
  assert.ok(poll.cleared, "a closed tab's poll stops");
});

test("search hides the turns without every word, and says how many are left", async () => {
  const { sb, session } = sandboxFor();
  sb.openConversationTab(session);
  await settle();
  await settle();
  const root = sb.state.open.get("view:conv:s1").el;
  const search = descendants(root).find((e) => e.tagName === "INPUT");
  search.value = "docs";
  search.oninput();
  const [first, second] = cards(root);
  assert.ok(first.classList.contains("hidden") && !second.classList.contains("hidden"));
  assert.ok(texts(root).includes("1 of 2 turns"));
});

test("Subagents lists each subagent and reads the picked one in full", async () => {
  const { sb, calls, session } = sandboxFor();
  sb.openSubagentsTab(session, "agent-1");
  await settle();
  await settle();
  await settle();
  const root = sb.state.open.get("view:subs:s1").el;
  const t = texts(root);
  for (const want of ["Subagents", "1 subagent", "Check the rest", "Nothing else.", "4 tool calls · took 7 s", "Explore · haiku", "Its task"]) assert.ok(t.includes(want), want);
  assert.ok(calls.some(([c, a]) => c === "get_session_turns" && a.agentId === "agent-1"));
  const card = descendants(root).find((e) => String(e.className || "").startsWith("sub-card "));
  assert.ok(card.className.includes(" on"), "the picked one is lit");
});
