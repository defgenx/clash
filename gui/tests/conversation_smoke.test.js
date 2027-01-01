// node --test gui/tests/ — smoke-render the Conversation and Subagents tabs
// against a stub DOM: the real app.js bodies, so a name that is not in scope
// fails here rather than at click time in a webview with no console.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { AGENTS, AGENTS_JS } = require("./agents-fixture.js");
const { extractFunction, stubEl, descendants } = require("./extract-fn.js");

const APP = require("./app-src").appSource();
const dist = (f) => fs.readFileSync(path.join(__dirname, "..", "dist", f), "utf8");

/// The desktop's wiring of the view: every function of app.js's section.
const WIRING = ["sessionConversation", "openSubagentsTab", "conversationView", "showPictures", "openPictureInApp", "pictureMenu", "mountConversation", "buildSubagentsView", "questionCardFor", "pruneQuestionCards"];
/// Every function of the shared view, gui/dist/conv-view.js.
const FUNCTIONS = [
  "mountConversation",
  "convModelPalette",
  "convHold",
  "convShown",
  "convModelFilter",
  "convLoad",
  "convWiden",
  "convReading",
  "convRead",
  "convReadCards",
  "convCardsMoved",
  "convCrewWorking",
  "convLive",
  "convAgentsEl",
  "convAgentRow",
  "convCrew",
  "convCrewPaint",
  "convSyncFollow",
  "convShowTools",
  "convPaintStats",
  "convPaint",
  "convTurnEl",
  "convTasksEl",
  "convKeepPlace",
  "convPlanPaint",
  "convToolsEl",
  "convPaintOutline",
  "convJump",
  "convMarkActive",
  "convApplySearch",
  "convFind",
  "convPromptForm",
  "convLimitCard",
  "convNextMatch",
  "buildSubagentsView",
  // the composer
  "convTick",
  "convBusy",
  "convMemory",
  "mountComposer",
  "convGrow",
  "convPaletteSettle",
  "convIsField",
  "convFieldFocus",
  "convSetText",
  "convComposerSync",
  "convComposerKey",
  "convPrimaryClick",
  "convStopClick",
  "convHeadSync",
  "convSendClick",
  "convSend",
  "convCaps",
  "convInterrupt",
  "convCycleMode",
  "convModeClick",
  "convModeSend",
  "convModelClick",
  "convModelSend",
  "convEffortClick",
  "convMoreRows",
  "convMoreClick",
  "convEffortSend",
  "convCommands",
  "convPaletteRefresh",
  "convPaletteSet",
  "convPaletteMark",
  "convPaletteAccept",
  "convThumb",
  "convRevoke",
  "convAttachFiles",
  "convAttach",
  "convLoadThumb",
  "convDetach",
  "convDetachSent",
  "convAttachPaint",
  "convPollScreen",
  "convQuestionPaint",
  "mountQuestion",
  "convOutlinePin",
  "convModeChord", "convScreen", "convPanelDue", "convPanelFollow", "convQuestionSync", "convPanelOpen", "convPanelWatch", "convPanelExpect", "convPanelsSync", "convTitleSync", "convChipSend", "convPanelEl", "convPanelClose", "convPanelCloseBtn", "convPanelBarPaint",
  "convAnswer",
  "convChoice",
  "convChoiceBox",
  "convTypedChoice",
  "convDialog",
  "convDialogSend",
  "convTailPaint",
  "convWaiting",
  "convDraftSync",
  "convSettlePending",
  "convLiveTick",
  "convGlyphEl",
  "convGlyphSet",
  "convInkShift",
  "convPicture",
  "convPicturesEl",
  "convEnter",
  "convHero",
];
const HELPERS = ["keeperEl", "busyButton", "restoreClassAttr", "droppedPaths", "fileToBase64", "fileImageUrl"];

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
  stamp: "c1",
};
const CARDS = [
  { id: "agent-1", agentType: "Explore", description: "Check the rest", toolUseId: "toolu_1", model: "haiku", startedAt: T0 + 2000, endedAt: T0 + 9000, state: "finished", task: "Look", line: "Nothing else.", tools: 4, files: 0, turns: 1 },
];

// What the backend reports for each agent, on every `get_session_turns` reply.
const REPORTED = {
  claude: { label: "Claude Code", interject: true, interjectVia: "type", blocked: null, mode: { key: "shift-tab", chord: "shift+Tab", label: "⇧⇥ Mode", title: "Cycle the mode", modes: [{ name: "manual mode", label: "Manual", detail: "asks" }, { name: "plan mode", label: "Plan", detail: "plans" }, { name: "auto mode", label: "Auto", detail: "acts" }] }, stopKey: "esc", modelSwitch: { command: "model" }, effortSwitch: { command: "effort", levels: ["low", "medium", "high", "xhigh", "max", "auto"] } },
  omp: { label: "OMP", interject: true, interjectVia: "type", screenPanels: true, printsAnswers: true, blocked: null, mode: { key: "alt-shift-p", chord: "alt+shift+KeyP", label: "⌥⇧P Mode", title: "Toggle plan mode" }, stopKey: "esc", modelSwitch: { command: "model" }, effortSwitch: { command: "effort", levels: ["off", "minimal", "low", "medium", "high", "xhigh", "max", "auto"] } },
  hermes: { label: "Hermes", interject: true, interjectVia: "command", screenPanels: true, printsAnswers: true, blocked: null, mode: { command: "yolo", chord: "shift+Tab", label: "⇧⇥ Mode", title: "Toggle YOLO mode" }, stopKey: "ctrl-c", stopGuardMs: 2000, modelSwitch: { command: "model" }, effortSwitch: { command: "reasoning", levels: ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"] } },
};

function sandboxFor(opts = {}) {
  const win = {};
  vm.runInNewContext(AGENTS_JS, { window: win });
  win.setAgents(AGENTS);
  vm.runInNewContext(dist("keys.js"), { window: win });
  vm.runInNewContext(dist("status-info.js"), { window: win });
  vm.runInNewContext(dist("conversation.js"), { window: win });
  vm.runInNewContext(dist("composer.js"), { window: win });
  vm.runInNewContext(dist("keepers.js"), { window: win });
  vm.runInNewContext(dist("loader.js"), { window: win, module: undefined });
  vm.runInNewContext(dist("files.js"), { window: win, module: undefined });
  const calls = [];
  const timers = [];
  const seen = { opened: [], subs: [], toasts: [], alerts: [], refreshed: 0 };
  const session = { id: "s1", name: "Feature work", project: "-w-app", is_running: true, status: "Waiting", agent: "claude", cwd: "/w/app", ...opts.session };
  const capsBox = { value: "caps" in opts ? opts.caps : REPORTED[session.agent] || null };
  const replies = { conversation_send: { outcome: "sent", queued: 0 }, conversation_commands: [], conversation_models: [], conversation_screen: { prompt: null, hash: "0" }, explorer_find: { matches: [], capped: false }, ...opts.replies };
  const clock = { now: Date.now() };
  class FakeDate extends Date {
    static now() {
      return clock.now;
    }
  }
  const sandbox = {
    ...win,
    Date: FakeDate,
    state: { open: new Map(), sessions: [session], queued: {}, activeTab: null },
    document: { createElement: (tag) => stubEl(tag), body: stubEl(), hidden: false },
    setInterval: (fn, ms) => (timers.push({ fn, ms }), timers.length),
    clearInterval: (id) => timers[id - 1] && (timers[id - 1].cleared = true),
    setTimeout: (fn) => (setImmediate(fn), 1),
    clearTimeout: () => {},
    requestAnimationFrame: (fn) => fn(),
    renderMarkdown: (e, md) => (e.textContent = md),
    displayName: (s) => s.name,
    sessionDir: (s) => (s ? s.cwd || s.project_path || null : null),
    isShellTerm: (id) => String(id).startsWith("shellterm-"),
    flashToast: (m) => seen.toasts.push(m),
    uiAlert: (m) => seen.alerts.push(m),
    dlog: () => {},
    svgIcon: (name) => `<svg data-icon="${name}"></svg>`,
    dragHasFiles: (ev) => [...((ev.dataTransfer && ev.dataTransfer.types) || [])].includes("Files"),
    refreshSessions: () => seen.refreshed++,
    refreshQueuedPrompts: async () => {
      sandbox.state.queued = (await sandbox.invoke("list_queued_prompts")) || {};
    },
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
      if (typeof replies[cmd] === "function") return replies[cmd](args);
      if (cmd === "get_session_turns" && replies[cmd] && typeof replies[cmd] === "object") return { caps: capsBox.value, ...replies[cmd] };
      if (cmd === "get_session_turns" && !replies[cmd]) return args.agentId ? { ...TURNS, turns: TURNS.turns.slice(0, 1), total: 1, stamp: "s1" } : args.stamp === "c1" ? { caps: capsBox.value } : { ...TURNS, caps: capsBox.value };
      if (cmd === "get_subagent_cards") return CARDS;
      if (cmd === "list_queued_prompts") return opts.queued || {};
      return replies[cmd] === undefined ? null : replies[cmd];
    },
  };
  vm.createContext(sandbox);
  vm.runInContext(dist("conv-view.js"), sandbox);
  vm.runInContext("let convView = null; let pictureViewer = null; const questionCards = new Map();", sandbox);
  for (const fn of [...WIRING, ...HELPERS]) vm.runInContext(extractFunction(APP, fn), sandbox);
  // A drop's paths, as the desktop's `droppedPaths` would answer them.
  if (opts.dropped) sandbox.droppedPaths = async () => opts.dropped;
  // The session's conversation in a tab of its own, as its face mounts it.
  sandbox.openConversationTab = (s) =>
    sandbox.openViewTab(s.id, s.name, (el) => {
      if (el._convStop) el._convStop();
      const ctl = sandbox.sessionConversation(el, s.id, s.name, () => seen.opened.push(s.id));
      el._convStop = () => ctl.stop();
    });
  // The conversation hands subagents to the real opener: record them.
  const real = sandbox.openSubagentsTab;
  sandbox.openSubagentsTab = (s, pick) => (seen.subs.push(pick), real(s, pick));
  return { sb: sandbox, calls, timers, seen, session, clock, replies, capsBox };
}

const settle = () => new Promise((r) => setImmediate(r));
const texts = (root) => descendants(root).map((e) => e.textContent).filter(Boolean);
/// A button by its text, or by its name when it shows an icon (`aria-label`).
const button = (root, label) => descendants(root).find((e) => e.tagName === "BUTTON" && (e.textContent === label || (e.attrs && e.attrs["aria-label"] === label)));
/// The round button of the composer, and what it is doing: `send` or `stop`.
const round = (root) => descendants(root).find((e) => e.tagName === "BUTTON" && String(e.className || "").includes("conv-send"));
const roundKind = (root) => round(root).dataset.kind;
const roundLabel = (root) => round(root).attrs["aria-label"];
const cards = (root) => descendants(root).filter((e) => String(e.className || "").startsWith("conv-turn "));

test("FUNCTIONS covers every function of the Conversation view section", () => {
  const start = APP.indexOf("// ── Conversation view ──");
  const end = APP.indexOf("// ── Diff viewer ──");
  assert.ok(start > 0 && end > start, "the section markers exist");
  const wiring = [...APP.slice(start, end).matchAll(/^(?:async )?function (\w+)\(/gm)].map((m) => m[1]);
  for (const name of wiring) assert.ok(WIRING.includes(name), `${name} is not smoke-tested`);
  const shared = [...dist("conv-view.js").matchAll(/^ {4}(?:async )?function (\w+)\(/gm)].map((m) => m[1]);
  assert.ok(shared.length > 40, "the shared view's functions are found");
  for (const name of shared) assert.ok(FUNCTIONS.includes(name), `${name} is not smoke-tested`);
  for (const name of FUNCTIONS) assert.ok(shared.includes(name), `${name} is not in conv-view.js`);
});

test("the shared view reaches its frontend only through the host", () => {
  const src = dist("conv-view.js");
  for (const banned of ["state.", "window.__TAURI__", "openSession(", "openViewTab("]) {
    assert.ok(!src.includes(banned), `conv-view.js uses ${banned}`);
  }
  const { sb } = sandboxFor();
  assert.throws(() => sb.ConvView.create({}), /host: invoke is missing/);
  assert.equal(sb.ConvView.HOST.length, 19);
});

test("the conversation lists its turns, figures, outline and subagent links", async () => {
  const { sb, calls, seen, session } = sandboxFor();
  sb.openConversationTab(session);
  await settle();
  await settle();
  const root = sb.state.open.get("s1").el;
  const t = texts(root);
  for (const want of ["Feature work", "Conversation", "40 turns", "2 tool calls", "1 file changed", "Fix the flaky test", "Now the docs", "Done.", "Show 30 earlier turns", "TURNS · 40", "Read 1 file", "Started a subagent", "Check the rest", "Explore · haiku", "Nothing else.", "4 tool calls · took 7 s"])
    assert.ok(t.includes(want), want);
  assert.equal(cards(root).length, 2);
  assert.ok(cards(root)[1].className.includes("working"), "the live session's last turn is working");
  assert.equal(cards(root)[0].children[0].children[0].textContent, "#39", "turns are numbered in the whole conversation");
  assert.ok(calls.some(([c, a]) => c === "get_subagent_cards" && a.sessionId === "s1"), "a turn that started a subagent asks for the cards");
  // The outline: a segment and a row per turn, and a button that lists them.
  const cls = (name) => descendants(root).filter((e) => String(e.className || "").split(" ").includes(name));
  assert.deepEqual([cls("conv-seg").length, cls("conv-outline-row").length], [2, 2]);
  const outline = cls("conv-outline")[0];
  const pin = cls("conv-outline-pin").find((b) => b.textContent === "≡");
  pin.onclick();
  assert.ok(outline.className.includes("open"), "pinned open");
  pin.onclick();
  assert.ok(!outline.className.includes("open"));
  emit(cls("conv-seg")[0], "mouseenter", {});
  const card = cls("conv-strip-card")[0];
  assert.ok(card.className.includes("show") && texts(card).includes("Fix the flaky test"), "a segment shows its turn");
  emit(cls("conv-strip")[0], "mouseleave", {});
  assert.ok(!card.className.includes("show"));
  cls("conv-seg")[0].onclick();
  pin.onclick();
  cls("conv-outline-row")[0].onclick();
  assert.ok(!outline.className.includes("open"), "a row jumps and closes the list");
  // A jump leaves the end: the rail offers the way back, which follows again.
  const end = cls("conv-end")[0];
  assert.ok(!end.className.includes("hidden"), "away from the end, ⤓ shows");
  end.onclick();
  assert.ok(end.className.includes("hidden"), "following, ⤓ goes");
  // 🔍 folds the head's bar and shows it again; folding drops the search.
  const find = cls("conv-find")[0];
  const bar = cls("conv-bar")[0];
  const search = cls("conv-search")[0];
  const has = (e, c) => String(e.className).split(" ").includes(c);
  assert.ok(!has(bar, "hidden") && has(find, "on"));
  search.value = "flaky";
  search.oninput();
  find.onclick();
  assert.ok(has(bar, "hidden") && !has(find, "on"), "folded");
  assert.equal(search.value, "", "folding empties the search");
  find.onclick();
  assert.ok(!bar.className.includes("hidden"), "shown again");
  const row = descendants(root).find((e) => e.tagName === "BUTTON" && String(e.className || "").startsWith("conv-agent "));
  assert.ok(row.className.includes("finished"), "the subagent's row says how it ended");
  await row.onclick();
  assert.deepEqual(seen.subs, ["agent-1"], "its row opens it");
  const toTerm = descendants(root).find((e) => e.tagName === "BUTTON" && String(e.className || "").includes("conv-open"));
  assert.ok(texts(toTerm).includes("Terminal"));
  toTerm.onclick();
  assert.deepEqual(seen.opened, ["s1"]);
});

test("a turn's pictures show by reference, read once each, and zoom on a click", async () => {
  const pictured = {
    ...TURNS,
    turns: [
      {
        ...TURNS.turns[0],
        prompt: "[image]",
        images: [{ id: "u-1:0", mime: "image/png" }],
        steps: [step({ doing: "Reading", done: "Read", what: "shot.png", images: [{ id: "u-2:0", mime: "image/jpeg" }, { id: "u-2:1", mime: "image/png" }] })],
      },
    ],
  };
  const { sb, calls, session } = sandboxFor({
    replies: {
      get_session_turns: pictured,
      get_session_image: (a) => (a.image === "u-2:1" ? Promise.reject(new Error("this picture is gone")) : { mime: "image/png", data: a.image === "u-1:0" ? "AAA" : "BBB" }),
    },
  });
  sb.openConversationTab(session);
  for (let i = 0; i < 4; i++) await settle();
  const root = sb.state.open.get("s1").el;
  const pics = descendants(root).filter((e) => e.tagName === "BUTTON" && String(e.className || "").startsWith("conv-picture"));
  assert.equal(pics.length, 3, "the prompt's picture and the tool's two");
  assert.ok(!texts(root).includes("[image]"), "a picture sent alone shows the picture, not its placeholder");
  const asked = calls.filter(([c]) => c === "get_session_image").map(([, a]) => [a.sessionId, a.image]);
  assert.deepEqual(asked, [["s1", "u-1:0"], ["s1", "u-2:0"], ["s1", "u-2:1"]]);
  assert.equal(pics[0].children[0].src, "data:image/png;base64,AAA");
  assert.ok(pics[2].className.includes("gone") && pics[2].disabled, "a picture no longer read says so");
  pics[0].onclick();
  assert.ok(pics[0].className.includes("zoomed"));
  pics[0].onclick();
  assert.ok(!pics[0].className.includes("zoomed"));
});

test("a picture opens in the viewer from its corner or its right-click, and in the default app", async () => {
  const step2 = step({ doing: "Reading", done: "Read", what: "shot.png", images: [{ id: "u-2:0", mime: "image/png" }, { id: "u-2:1", mime: "image/png" }] });
  const { sb, calls, session } = sandboxFor({
    replies: { get_session_turns: { ...TURNS, turns: [{ ...TURNS.turns[0], steps: [step2] }] }, get_session_image: (a) => ({ mime: "image/png", data: a.image }) },
  });
  const viewed = [];
  let host = null;
  let menu = null;
  Object.assign(sb, {
    ImageViewer: { create: (h) => ((host = h), { show: (list, at) => viewed.push([list, at]) }) },
    hideBrowserWebviews: () => {},
    fitAll: () => {},
    showContextMenu: (_x, _y, items) => (menu = items.filter(Boolean)),
    fetch: async (url) => ({ blob: async () => ({ type: "image/png", url }) }),
    fileToBase64: async (blob) => blob.url.split(",")[1],
  });
  sb.openConversationTab(session);
  for (let i = 0; i < 4; i++) await settle();
  const boxes = descendants(sb.state.open.get("s1").el).filter((e) => String(e.className || "") === "conv-picture-box");
  assert.equal(boxes.length, 2);
  button(boxes[1], "Open in viewer").onclick();
  assert.equal(viewed[0][1], 1, "on the picture asked for");
  assert.equal(await viewed[0][0][0].load(), "data:image/png;base64,u-2:0", "with its row's others beside it");

  let kept = 0;
  boxes[0].oncontextmenu({ clientX: 1, clientY: 2, preventDefault: () => kept++, stopPropagation: () => kept++ });
  assert.equal(kept, 2);
  assert.deepEqual([...menu].map((i) => i.label), ["Open in viewer", "Open in the default app", "Show larger"]);
  menu[0].action();
  assert.equal(viewed[1][1], 0);
  await menu[1].action();
  assert.deepEqual({ ...calls.find(([c]) => c === "open_picture")[1] }, { mime: "image/png", data: "u-2:0" });
  menu[2].action();
  assert.ok(boxes[0].className.includes("large"));
  assert.equal(typeof host.openApp, "function");
});

test("a subagent at work shows in the thread after its turn ended, and its card is read again", async () => {
  const solo = { ...TURNS, turns: TURNS.turns.slice(0, 1), total: 1, stamp: "solo" };
  let card = { ...CARDS[0], state: "working", endedAt: Date.now(), line: "Reading src/b.rs" };
  const { sb, calls, timers, session, clock } = sandboxFor({
    replies: {
      get_session_turns: (args) => (args.stamp === "solo" ? { caps: REPORTED.claude } : { ...solo, caps: REPORTED.claude }),
      get_subagent_cards: () => [card],
    },
  });
  sb.openConversationTab(session);
  await settle();
  await settle();
  const root = sb.state.open.get("s1").el;
  root.isConnected = true;
  const cls = (name) => descendants(root).filter((e) => String(e.className || "").split(" ").includes(name));
  const reads = () => calls.filter(([c]) => c === "get_subagent_cards").length;
  assert.ok(cls("conv-agent")[0].className.includes("working"), "the row works while its subagent does");
  assert.ok(texts(root).includes("Started a subagent · working"));
  assert.ok(texts(root).includes("Reading src/b.rs"), "with what it is doing");
  const badge = cls("conv-live")[0];
  assert.equal(badge.textContent, "◐ A subagent is working", "the head says so though the turn is over");
  assert.ok(!badge.className.includes("hidden"));
  const first = reads();
  // Each read answers new objects, as the backend's JSON does.
  card = { ...card, state: "finished", endedAt: card.startedAt + 7000, line: "Nothing else." };
  clock.now += 1000;
  timers[0].fn();
  await settle();
  await settle();
  assert.equal(reads(), first, "the cards are not read every second");
  clock.now += sb.CARDS_EVERY_MS;
  timers[0].fn();
  await settle();
  await settle();
  assert.equal(reads(), first + 1, "a working subagent's card is read again though the transcript stands still");
  assert.ok(cls("conv-agent")[0].className.includes("finished"), "and the thread follows it");
  assert.ok(texts(root).includes("Started a subagent"));
  assert.ok(cls("conv-live")[0].className.includes("hidden"), "nothing works any more");
  clock.now += sb.CARDS_EVERY_MS + sb.POLL_IDLE_MS;
  timers[0].fn();
  await settle();
  assert.equal(reads(), first + 1, "a finished subagent is not read again");
});

test("a turn left open in the transcript stops saying Working once the agent sits at its prompt", async () => {
  const open = { ...TURNS, turns: [{ ...TURNS.turns[1], startedAt: Date.now() - 600000, endedAt: Date.now() - 600000 }], total: 1, stamp: "open" };
  const { sb, session, timers } = sandboxFor({
    replies: { get_session_turns: (args) => (args.stamp === "open" ? { caps: REPORTED.claude } : { ...open, caps: REPORTED.claude }) },
  });
  sb.openConversationTab(session);
  await settle();
  await settle();
  const root = sb.state.open.get("s1").el;
  root.isConnected = true;
  const cls = (name) => descendants(root).filter((e) => String(e.className || "").split(" ").includes(name));
  assert.ok(cards(root)[0].className.includes("working"), "seen by the transcript alone, it works");
  assert.ok(!cls("conv-live")[0].className.includes("hidden"));
  session.at_prompt = true;
  timers[0].fn();
  await settle();
  assert.ok(cards(root)[0].className.includes("stopped"), "the agent at its prompt: the turn is over");
  assert.ok(cls("conv-live")[0].className.includes("hidden"), "the head no longer says Working");
  const line = descendants(root).find((e) => (e.children || []).some((k) => String(k.className || "") === "conv-live-text"));
  assert.ok(line && line.className.includes("hidden"), "nor the line under the turn");
});

test("a poll with nothing new repaints nothing, and closing the tab stops it", async () => {
  const { sb, calls, timers, session, clock } = sandboxFor();
  sb.openConversationTab(session);
  await settle();
  await settle();
  const root = sb.state.open.get("s1").el;
  root.isConnected = true;
  const before = cards(root);
  const poll = timers[0];
  assert.equal(poll.ms, sb.CONV_TICK_MS);
  const reads = () => calls.filter(([c]) => c === "get_session_turns").length;
  const first = reads();
  poll.fn();
  await settle();
  assert.equal(reads(), first, "a second after a read, a quiet session is not read again");
  clock.now += sb.POLL_IDLE_MS;
  poll.fn();
  await settle();
  const last = calls.filter(([c]) => c === "get_session_turns").pop()[1];
  assert.equal(last.stamp, "c1", "the poll sends what it has");
  assert.deepEqual(cards(root), before);
  sb.state.open.delete("s1");
  poll.fn();
  assert.ok(poll.cleared, "a closed tab's poll stops");
});

test("Show earlier is read at once while a held read waits, and the held read's late answer is not painted", async () => {
  let release = null;
  const reads = [];
  const { sb, session, clock, timers } = sandboxFor({
    replies: {
      get_session_turns: (args) => {
        reads.push([args.count, args.stamp, args.waitMs]);
        const reply = args.stamp === "c1" ? { caps: REPORTED.claude } : { ...TURNS, caps: REPORTED.claude };
        // The second read (the tick's held read) is held until the test lets
        // it go, and then answers a narrower, newer transcript.
        if (reads.length === 2) return new Promise((done) => (release = () => done({ ...TURNS, turns: TURNS.turns.slice(0, 1), stamp: "c2", caps: REPORTED.claude })));
        return reply;
      },
    },
  });
  sb.openConversationTab(session);
  await settle();
  await settle();
  const root = sb.state.open.get("s1").el;
  root.isConnected = true;
  clock.now += sb.POLL_IDLE_MS;
  timers[0].fn();
  await settle();
  assert.equal(reads.length, 2, "a held read is in flight");
  assert.deepEqual(reads[1], [reads[0][0], "c1", sb.TURNS_HOLD_MS], "it carries the stamp shown and how long to wait");
  timers[0].fn();
  await settle();
  assert.equal(reads.length, 2, "the tick makes no second read while one is held");
  descendants(root)
    .find((e) => e.tagName === "BUTTON" && /^Show \d+ earlier/.test(e.textContent))
    .onclick();
  await settle();
  await settle();
  assert.equal(reads.length, 3, "the wider read does not wait for the held one");
  assert.ok(reads[2][0] > reads[0][0] && reads[2][1] === null && reads[2][2] === null, "in full, at once");
  assert.equal(cards(root).length, 2);
  release();
  await settle();
  await settle();
  assert.equal(cards(root).length, 2, "the held read's answer, older than the wider read's, is dropped");
  assert.deepEqual(reads[3], [reads[2][0], "c1", sb.TURNS_HOLD_MS], "and the transcript moved: it is held again at once, for the wider count");
});

test("older turns come in as the reader nears the first one, a search reads them all, and the end needs only the newest", async () => {
  const counts = [];
  const { sb, session } = sandboxFor({
    replies: {
      get_session_turns: (args) => {
        counts.push(args.count);
        return { ...TURNS, caps: REPORTED.claude };
      },
    },
  });
  sb.openConversationTab(session);
  await settle();
  await settle();
  const root = sb.state.open.get("s1").el;
  const main = descendants(root).find((e) => e.classList.contains("conv-main"));
  const scrollTo = async (top) => {
    Object.assign(main, { clientHeight: 500, scrollHeight: 5000, scrollTop: top });
    main.listeners.scroll.forEach((f) => f());
    await settle();
    await settle();
  };
  await scrollTo(2000);
  assert.deepEqual(counts, [30], "in the middle of what is shown: nothing more is read");
  await scrollTo(100);
  assert.deepEqual(counts, [30, 60]);
  const search = descendants(root).find((e) => e.classList.contains("conv-search"));
  search.value = "flaky";
  search.oninput();
  await settle();
  await settle();
  assert.equal(counts.at(-1), 5000, "a search looks at every turn");
  search.value = "";
  search.oninput();
  await scrollTo(4500);
  descendants(root).find((e) => e.tagName === "BUTTON" && /^Show \d+ earlier/.test(e.textContent)).onclick();
  await settle();
  assert.equal(counts.at(-1), 60, "back at the end, the count started over");
});

test("an agent's words reach the page without images or the app's classes", () => {
  const view = extractFunction(APP, "conversationView");
  assert.match(view, /renderMarkdown: \(el, md\) => renderMarkdown\(el, md, \{ agent: true \}\)/);
  const rules = APP.slice(APP.indexOf("const AGENT_MD = {"), APP.indexOf("function renderMarkdown("));
  for (const tag of ["img", "svg", "iframe", "video"]) assert.ok(rules.includes(`"${tag}"`), tag);
  for (const attr of ["style", "id"]) assert.ok(rules.includes(`"${attr}"`), attr);
});

test("a click inside a conversation keeps the focus it gave", () => {
  const focus = extractFunction(APP, "focusTerm");
  assert.ok(focus.includes("el.contains(document.activeElement)"), "the search field keeps the keyboard");
  assert.ok(focus.includes("sel.isCollapsed"), "selected text stays selected");
});

test("search hides the turns without every word, and says how many are left", async () => {
  const { sb, session } = sandboxFor();
  sb.openConversationTab(session);
  await settle();
  await settle();
  const root = sb.state.open.get("s1").el;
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

// ── The composer ────────────────────────────────────────────────

const emit = (el, type, ev = {}) => (el.listeners && el.listeners[type] ? el.listeners[type].map((fn) => fn({ preventDefault() {}, stopPropagation() {}, target: el, ...ev })) : []);
const keydown = (el, key, extra = {}) => {
  let prevented = false;
  emit(el, "keydown", { key, shiftKey: false, metaKey: false, ctrlKey: false, altKey: false, isComposing: false, preventDefault: () => (prevented = true), ...extra });
  return prevented;
};
const field = (root) => descendants(root).find((e) => e.tagName === "TEXTAREA");
const type = (ta, text) => {
  ta.value = text;
  ta.selectionStart = ta.selectionEnd = text.length;
  emit(ta, "input");
};
const open = async (opts) => {
  const h = sandboxFor(opts);
  h.sb.openConversationTab(h.session);
  await settle();
  await settle();
  const root = h.sb.state.open.get("s1").el;
  root.isConnected = true;
  return { ...h, root, ta: field(root) };
};
const plain = (x) => JSON.parse(JSON.stringify(x));
const sends = (calls) => calls.filter(([c]) => c === "conversation_send").map(([, a]) => plain(a));

test("the conversation has a composer, its strip, and no composer on a subagent", async () => {
  const { root, ta, sb, session } = await open();
  assert.ok(ta, "a field to type in");
  const t = texts(root);
  assert.ok(t.some((x) => x.startsWith("Claude Code")), "the agent chip");
  const state = descendants(root).find((e) => (e.className || "").startsWith("conv-state-text"));
  assert.ok(state.className.includes("hidden"), "waiting says nothing: the last answer says it");
  assert.deepEqual([roundKind(root), round(root).disabled], ["send", true], "nothing to send yet");
  type(ta, "hi");
  assert.equal(round(root).disabled, false);
  sb.openSubagentsTab(session, "agent-1");
  await settle();
  await settle();
  await settle();
  assert.equal(field(sb.state.open.get("view:subs:s1").el), undefined, "a subagent is read, not talked to");
});

test("Enter sends the text, shows it as a pending bubble, and keeps shift-Enter for a new line", async () => {
  const { root, ta, calls, seen } = await open();
  type(ta, "run the tests");
  assert.equal(keydown(ta, "Enter", { shiftKey: true }), false, "shift-Enter is left to the field");
  assert.deepEqual(sends(calls), []);
  assert.equal(keydown(ta, "Enter"), true);
  await settle();
  await settle();
  assert.deepEqual(sends(calls), [{ sessionId: "s1", text: "run the tests", when: "auto" }]);
  assert.equal(ta.value, "", "the field is emptied");
  const bubbles = descendants(root).filter((e) => String(e.className || "").startsWith("conv-prompt pending"));
  assert.equal(bubbles.length, 1);
  assert.ok(texts(bubbles[0]).includes("run the tests"));
  assert.ok(seen.refreshed > 0, "the session list is asked for its new status");
  assert.ok(calls.some(([c, a]) => c === "get_session_turns" && a.stamp === null), "the transcript is read at once");
});

test("a working session takes a message now; Queue holds one, and a queued prompt can be cancelled", async () => {
  const { root, ta, calls } = await open({ session: { status: "Thinking" }, replies: { conversation_send: { outcome: "queued", queued: 1 } }, queued: { s1: ["then this"] } });
  const t = texts(root);
  assert.ok(t.some((x) => x.startsWith("Working")), "the strip says it works");
  assert.equal(roundKind(root), "stop", "the round button is Stop while the field is empty");
  type(ta, "then this");
  assert.deepEqual([roundKind(root), roundLabel(root)], ["send", "Send"], "text turns it into a send, into the turn");
  assert.equal(button(root, "Queue").className.includes("hidden"), false, "and offers the other way");
  assert.match(button(root, "Queue").title, /idle/);
  await button(root, "Queue").onclick();
  await settle();
  await settle();
  assert.equal(sends(calls)[0].when, "auto");
  assert.ok(calls.some(([c]) => c === "list_queued_prompts"), "the queue is read again after a queued send");
  const bubble = descendants(root).find((e) => String(e.className || "").startsWith("conv-prompt queued"));
  assert.ok(bubble && texts(bubble).includes("then this"), "it shows at the end of the thread");
  assert.equal(descendants(root).filter((e) => String(e.className || "").startsWith("conv-prompt pending")).length, 0, "a queued prompt is not also pending");
  await button(bubble, "Cancel").onclick();
  assert.deepEqual(plain(calls.find(([c]) => c === "cancel_queued_prompt")[1]), { sessionId: "s1", index: 0 });
});

test("Enter sends into the turn under way; option-Enter queues", async () => {
  const { ta, calls } = await open({ session: { status: "Thinking" } });
  type(ta, "stop and look at x");
  keydown(ta, "Enter");
  await settle();
  assert.deepEqual(sends(calls)[0], { sessionId: "s1", text: "stop and look at x", when: "now" });
  type(ta, "later");
  keydown(ta, "Enter", { altKey: true });
  await settle();
  assert.deepEqual(sends(calls)[1].when, "auto");
});

test("an agent that takes a command mid-turn queues by default, and its second button interjects", async () => {
  const { root, ta, calls } = await open({ session: { status: "Thinking", agent: "hermes" } });
  type(ta, "look at x");
  assert.equal(roundLabel(root), "Queue");
  await button(root, "Interject now").onclick();
  assert.deepEqual(sends(calls)[0], { sessionId: "s1", text: "look at x", when: "now" });
});

test("a stashed session offers Resume and send", async () => {
  const { root, ta, calls } = await open({ session: { is_running: false, status: "idle" }, replies: { conversation_send: { outcome: "started", queued: 0 } } });
  type(ta, "pick it up");
  assert.equal(roundLabel(root), "Resume and send");
  keydown(ta, "Enter");
  await settle();
  assert.equal(sends(calls).length, 1);
});

test("Stop sends Esc to the session", async () => {
  const { root, calls } = await open({ session: { status: "Thinking" } });
  await round(root).onclick();
  assert.ok(calls.some(([c, a]) => c === "conversation_key" && a.key === "esc" && a.sessionId === "s1"));
});

test("Enter in an empty field never stops the agent", async () => {
  const { ta, calls } = await open({ session: { status: "Thinking" } });
  keydown(ta, "Enter");
  await settle();
  assert.deepEqual(calls.filter(([c]) => c === "conversation_key" || c === "conversation_send"), []);
});

test("a failed send keeps the text and says why", async () => {
  const { ta, seen } = await open({ replies: { conversation_send: () => Promise.reject("prompting: a question is on screen") } });
  type(ta, "hello");
  keydown(ta, "Enter");
  await settle();
  await settle();
  assert.equal(ta.value, "hello", "nothing is lost");
  assert.deepEqual(seen.toasts, ["a question is on screen"]);
  const foreign = await open({ replies: { conversation_send: () => Promise.reject("foreign: this session runs outside clash, take it over first") } });
  type(foreign.ta, "x");
  keydown(foreign.ta, "Enter");
  await settle();
  await settle();
  assert.deepEqual(foreign.seen.toasts, ["this session runs outside clash, take it over first"]);
  assert.equal(foreign.ta.value, "x");
  const other = await open({ replies: { conversation_send: () => Promise.reject("disk full") } });
  type(other.ta, "x");
  keydown(other.ta, "Enter");
  await settle();
  await settle();
  assert.equal(other.ta.value, "x");
  assert.match(other.seen.toasts[0], /disk full/);
  assert.deepEqual(other.seen.alerts, [], "a failed send never opens a modal");
});

test("a slash opens the palette from conversation_commands; Tab completes it", async () => {
  const commands = [
    { name: "review", description: "Review a PR", source: "builtin" },
    { name: "rewind", description: "Rewind", source: "builtin" },
    { name: "clear", description: "Clear", source: "builtin" },
  ];
  const { root, ta, calls } = await open({ replies: { conversation_commands: commands } });
  type(ta, "/re");
  await settle();
  await settle();
  assert.ok(calls.some(([c, a]) => c === "conversation_commands" && a.sessionId === "s1"));
  const rows = () => descendants(root).filter((e) => String(e.className || "").startsWith("conv-pal-row"));
  assert.deepEqual(rows().map((r) => r.children[0].textContent), ["/review", "/rewind"]);
  assert.ok(rows()[0].className.includes("active"));
  assert.equal(keydown(ta, "ArrowDown"), true);
  assert.ok(rows()[1].className.includes("active"), "↓ moves the active row");
  assert.equal(keydown(ta, "Tab"), true);
  assert.equal(ta.value, "/rewind ");
  assert.deepEqual(rows(), [], "the palette closes");
  assert.deepEqual(sends(calls), [], "completing never sends");
});

test("Escape closes the palette and it stays closed for that word", async () => {
  const { root, ta } = await open({ replies: { conversation_commands: [{ name: "review", description: "", source: "builtin" }] } });
  type(ta, "/r");
  await settle();
  await settle();
  const rows = () => descendants(root).filter((e) => String(e.className || "").startsWith("conv-pal-row"));
  assert.equal(rows().length, 1);
  keydown(ta, "Escape");
  assert.equal(rows().length, 0);
  type(ta, "/re");
  await settle();
  await settle();
  assert.equal(rows().length, 0, "typing on does not reopen what was dismissed");
});

test("Enter pressed before the list arrives never sends the half-typed word", async () => {
  let answer;
  const { root, ta, calls } = await open({ replies: { conversation_commands: () => new Promise((r) => (answer = r)) } });
  type(ta, "/re");
  await settle();
  assert.equal(keydown(ta, "Enter"), true);
  await settle();
  assert.deepEqual(sends(calls), [], "it waits for the list");
  answer([{ name: "review", description: "", source: "builtin" }]);
  await settle();
  await settle();
  assert.deepEqual(sends(calls), [], "a match is there to be picked");
  assert.ok(descendants(root).some((e) => String(e.className || "").startsWith("conv-pal-row")));
  assert.equal(ta.value, "/re");
});

test("Enter pressed before the list arrives sends once nothing matches, and only the same words", async () => {
  for (const [more, sent] of [["", 1], [" and more", 0]]) {
    let answer;
    const { ta, calls } = await open({ replies: { explorer_find: () => new Promise((r) => (answer = r)) } });
    type(ta, "thanks @bob");
    await settle();
    keydown(ta, "Enter");
    ta.value += more;
    assert.equal(sends(calls).length, 0);
    answer({ matches: [], capped: false });
    await settle();
    await settle();
    assert.equal(sends(calls).length, sent, more || "unchanged");
  }
});

test("what is typed while a message goes out is kept, sent or refused", async () => {
  for (const refused of [false, true]) {
    let answer;
    const { ta } = await open({ replies: { conversation_send: () => new Promise((ok, no) => (answer = () => (refused ? no("busy: later") : ok({ outcome: "sent", queued: 0 })))) } });
    type(ta, "first");
    keydown(ta, "Enter");
    await settle();
    assert.ok(!ta.disabled && !ta.readOnly, "the field is free");
    type(ta, "second");
    answer();
    await settle();
    await settle();
    assert.equal(ta.value, refused ? "first\nsecond" : "second");
  }
});

test("on a phone Return is a new line and the button sends", async () => {
  const { sb, root, ta, calls } = await open();
  sb.touchKeyboard = () => true;
  type(ta, "first line");
  assert.equal(keydown(ta, "Enter"), false, "left to the field");
  await settle();
  assert.deepEqual(sends(calls), []);
  round(root).onclick();
  await settle();
  assert.equal(sends(calls).length, 1);
});

test("an @ searches the session's folder and inserts the path", async () => {
  const { root, ta, calls } = await open({ replies: { explorer_find: { matches: [{ rel: "src/app.js" }, { rel: "src/api.js" }], capped: false } } });
  type(ta, "look at @ap");
  await settle();
  await settle();
  const find = calls.find(([c]) => c === "explorer_find")[1];
  assert.deepEqual(plain(find), { root: "/w/app", query: "ap", limit: 8 });
  const rows = descendants(root).filter((e) => String(e.className || "").startsWith("conv-pal-row"));
  assert.equal(rows.length, 2);
  rows[0].onclick();
  assert.equal(ta.value, "look at @src/app.js ");
});

test("↑ on the first line recalls the last prompt and ↓ brings the draft back", async () => {
  const { ta } = await open();
  type(ta, "first one");
  keydown(ta, "Enter");
  await settle();
  await settle();
  type(ta, "my draft");
  ta.selectionStart = ta.selectionEnd = 3;
  assert.equal(keydown(ta, "ArrowUp"), true);
  assert.equal(ta.value, "first one");
  assert.equal(keydown(ta, "ArrowDown"), true);
  assert.equal(ta.value, "my draft");
});

test("a question on screen shows its choices; a button or a digit answers, nothing answers by itself", async () => {
  const screen = { prompt: { question: "Do you want to proceed?", choices: [{ key: "1", label: "Yes" }, { key: "2", label: "No" }] }, hash: "h1" };
  const { sb, root, ta, calls, timers, session } = await open({ session: { status: "Prompting" }, replies: { conversation_screen: screen } });
  timers[0].fn();
  await settle();
  await settle();
  const t = texts(root);
  assert.ok(t.includes("Do you want to proceed?") && t.includes("Yes") && t.includes("No"));
  assert.ok(calls.some(([c]) => c === "conversation_screen"));
  assert.deepEqual(calls.filter(([c]) => c === "conversation_key"), [], "nothing was answered");
  assert.ok(texts(root).some((x) => /Answer it first/.test(x)), "sending is blocked meanwhile");
  type(ta, "hello");
  keydown(ta, "Enter");
  assert.deepEqual(sends(calls), [], "Enter does not send past a question");
  ta.value = "";
  const digit = root.children[0].listeners.keydown[0];
  digit({ key: "2", metaKey: false, ctrlKey: false, altKey: false, target: root, preventDefault() {} });
  await settle();
  assert.deepEqual(plain(calls.filter(([c]) => c === "conversation_key").map(([, a]) => a)), [{ sessionId: "s1", key: "2", shown: screen.prompt }], "the card names the question it showed");
  void sb;
  void session;
});

test("a question whose options cannot be read says so and offers the session", async () => {
  const { root, timers } = await open({ session: { status: "Prompting" }, replies: { conversation_screen: { prompt: null, hash: "h" } } });
  timers[0].fn();
  await settle();
  await settle();
  assert.ok(texts(root).some((x) => /could not be read/.test(x)));
});

test("the composer is off, with the reason, when the session is gone or a shell", async () => {
  const gone = sandboxFor();
  gone.sb.state.sessions = [];
  gone.sb.openConversationTab(gone.session);
  await settle();
  await settle();
  const root = gone.sb.state.open.get("s1").el;
  assert.equal(field(root).disabled, true);
  assert.ok(texts(root).some((x) => /gone/.test(x)));
  const shell = sandboxFor({ session: { id: "shellterm-1" } });
  shell.sb.openConversationTab(shell.session);
  await settle();
  const sroot = shell.sb.state.open.get("shellterm-1").el;
  assert.equal(field(sroot).disabled, true);
  assert.ok(texts(sroot).some((x) => /shell terminal/.test(x)));
});

test("the draft and the history survive a rebuilt tab", async () => {
  const h = await open();
  type(h.ta, "half a thought");
  h.sb.openConversationTab(h.session);
  await settle();
  assert.equal(field(h.sb.state.open.get("s1").el).value, "half a thought");
});

test("a prompt waits as a bubble until the transcript holds it", async () => {
  const { replies, root, ta, timers, clock } = await open();
  type(ta, "Now the docs please");
  keydown(ta, "Enter");
  await settle();
  await settle();
  const pending = () => descendants(root).filter((e) => String(e.className || "").startsWith("conv-prompt pending")).length;
  assert.equal(pending(), 1);
  // The transcript now has it as a turn.
  const turns = { ...TURNS, stamp: "c2", turns: [...TURNS.turns, { startedAt: clock.now + 500, endedAt: clock.now + 900, prompt: "Now the docs please", end: "working", tools: 0, files: [], todos: [], started: [], answer: "", steps: [] }] };
  replies.get_session_turns = () => turns;
  clock.now += 2000;
  timers[0].fn();
  await settle();
  await settle();
  assert.equal(pending(), 0, "settled by the turn");
});

test("the session's tasks show at the thread's end while one is left, whichever turn wrote them", async () => {
  const plan = [{ text: "Living place", state: "in-progress" }, { text: "Hidden room", state: "pending" }];
  const shown = async (over) => {
    const { root } = await open({ replies: { get_session_turns: { ...TURNS, ...over } } });
    const rows = descendants(root).filter((e) => String(e.className || "").startsWith("keeper-todo"));
    return { root, rows: rows.map((e) => `${e.className} ${e.textContent}`) };
  };
  // The last turn wrote the same plan: it is not said twice.
  const turns = TURNS.turns.map((t, i) => (i === TURNS.turns.length - 1 ? { ...t, todos: plan } : t));
  const going = await shown({ plan, turns });
  assert.deepEqual(going.rows, ["keeper-todo in-progress Living place", "keeper-todo pending Hidden room"]);
  assert.ok(texts(going.root).includes("0 of 2 done"));
  const over = await shown({ plan: plan.map((t) => ({ ...t, state: "done" })) });
  assert.deepEqual(over.rows, [], "nothing left to do");
});

test("the live line counts the seconds while the agent works, and the strip says nothing", async () => {
  const { root, timers, clock } = await open({ session: { status: "Thinking" } });
  const live = () => descendants(root).find((e) => e.className === "conv-live-text");
  assert.ok(live().textContent.startsWith("Working…"));
  const before = live().textContent;
  clock.now += 5000;
  timers[0].fn();
  assert.notEqual(live().textContent, before, "the figure moved");
  assert.ok(!texts(root).some((x) => x.startsWith("Working ·")), "the live line is the one place it is said");
});

test("a question the agent asks shows its card though the status says working", async () => {
  const asked = { ...TURNS, stamp: "q1", turns: [{ ...TURNS.turns[1], steps: [step({ kind: "ask", doing: "Asking you", done: "Asked you", what: "How should this round run?" })] }] };
  const prompt = { question: "How should this round run?", about: "", choices: [{ key: "1", label: "Interactive" }, { key: "2", label: "Autonomous" }] };
  const h = await open({ session: { status: "Thinking", agent: "claude" }, replies: { get_session_turns: asked, conversation_screen: { prompt, hash: "1", mode: null } } });
  h.timers[0].fn();
  await settle();
  await settle();
  assert.ok(button(h.root, "Autonomous") || texts(h.root).some((x) => x.includes("Autonomous")), "the choices are offered");
  assert.equal(descendants(h.root).find((e) => (e.className || "").startsWith("conv-compose ")  || e.className === "conv-compose").dataset.tone, "question", "the card takes the question's tone");
  type(h.ta, "x");
  assert.equal(round(h.root).disabled, true, "nothing is sent over a question");
});

test("a question with ticks, an answer of your own and several steps is answered from its card", async () => {
  const asked = { ...TURNS, stamp: "q2", turns: [{ ...TURNS.turns[1], steps: [step({ kind: "ask", doing: "Asking you", done: "Asked you", what: "Which fruits?" })] }] };
  const prompt = {
    question: "Which fruits do you like?",
    about: "Ask  Colour   Fruits   Submit",
    choices: [
      { key: "1", label: "Apple", detail: "crisp", checked: true, typed: false },
      { key: "2", label: "Pear", detail: "soft", checked: false, typed: false },
      { key: "3", label: "Type something else", detail: "", checked: false, typed: true },
    ],
    cursor: 0,
    action: "Next",
    steps: true,
    editing: false,
  };
  const h = await open({ session: { status: "Thinking", agent: "claude" }, replies: { get_session_turns: asked, conversation_screen: { prompt, hash: "1", mode: null } } });
  h.timers[0].fn();
  await settle();
  await settle();
  const all = () => descendants(h.root);
  assert.ok(texts(h.root).includes("crisp"), "each option carries its description");
  const apple = all().find((e) => e.tagName === "BUTTON" && String(e.className).includes("conv-choice") && texts(e).includes("Apple"));
  assert.equal(apple.attrs["aria-pressed"], "true");
  assert.ok(String(apple.className).includes(" on"));
  const sent = (name) => plain(h.calls.filter(([c]) => c === name).map(([, a]) => a));
  // A tick keeps the card up.
  await apple.onclick();
  await settle();
  assert.deepEqual(sent("conversation_key"), [{ sessionId: "s1", key: "1", shown: prompt }]);
  assert.ok(texts(h.root).includes("Pear"), "the card is still there");
  // An answer of your own goes with its option's key, on Enter.
  const field = all().find((e) => String(e.className || "").includes("conv-choice-input"));
  const add = button(h.root, "Add");
  assert.equal(add.disabled, true, "nothing to add yet");
  field.value = "Kiwi";
  field.oninput();
  assert.equal(add.disabled, false);
  let stopped = 0;
  field.onkeydown({ key: "Enter", preventDefault() {}, stopPropagation: () => stopped++ });
  await settle();
  await settle();
  assert.equal(stopped, 1, "Enter in the field never reaches the composer");
  // Its confirming row, and its other questions.
  assert.equal(button(h.root, "Next ›"), undefined, "the confirming row is the way on");
  await button(h.root, "‹ Back").onclick();
  await button(h.root, "Next").onclick();
  assert.deepEqual(sent("conversation_dialog"), [
    { sessionId: "s1", op: { kind: "type", key: "3", text: "Kiwi" }, shown: prompt },
    { sessionId: "s1", op: { kind: "back" }, shown: prompt },
    { sessionId: "s1", op: { kind: "submit" }, shown: prompt },
  ]);
  assert.equal(button(h.root, "‹ Back"), undefined, "confirming ends the card");
});

test("a list without numbers keeps what was typed, and its review sends the answers", async () => {
  const choice = (key, label, checked, more = {}) => ({ key, label, detail: "", checked, typed: false, ...more });
  let prompt = { question: "Which fruits?", about: "Ask", choices: [choice("1", "Apple", false), choice("2", "Other", true, { typed: true, detail: "Fig" })], cursor: 0, action: "Submit", steps: true, walk: true };
  const h = await open({ session: { status: "Prompting", agent: "omp" }, replies: { conversation_screen: () => ({ prompt, hash: prompt.about, mode: null }) } });
  const read = async () => {
    h.clock.now += 10000;
    h.timers.filter((t) => !t.cleared).forEach((t) => t.fn());
    for (let i = 0; i < 4; i++) await settle();
  };
  await read();
  const typed = descendants(h.root).find((e) => String(e.className || "").includes("conv-choice typed"));
  assert.ok(String(typed.className).includes(" on") && texts(typed).includes("✓"));
  assert.equal(descendants(typed).find((e) => String(e.className || "").includes("conv-choice-input")).value, "Fig");
  prompt = { question: null, about: "✓ Which fruits?", choices: [], cursor: 0, action: "Submit", steps: true, walk: true };
  await read();
  const seen = texts(h.root);
  assert.ok(seen.includes("Check your answers") && seen.includes("✓ Which fruits?"));
  await button(h.root, "Submit").onclick();
  assert.deepEqual(plain(h.calls.filter(([c]) => c === "conversation_dialog").map(([, a]) => a.op)), [{ kind: "submit" }]);
});

test("the mode chip names the mode the screen shows, and follows a press", async () => {
  let mode = "auto mode";
  const h = await open({ session: { status: "Waiting", agent: "claude" }, replies: { conversation_screen: () => ({ prompt: null, hash: "1", mode }), conversation_key: () => ((mode = "plan mode"), null) } });
  h.timers[0].fn();
  await settle();
  await settle();
  const chip = () => descendants(h.root).find((e) => String(e.className || "").includes("conv-mode"));
  const label = () => chip().children[0].textContent;
  assert.equal(label(), "Auto");
  keydown(h.ta, "Tab", { code: "Tab", shiftKey: true });
  await settle();
  await settle();
  assert.equal(label(), "Plan");
  assert.ok(h.seen.toasts.includes("Mode: Plan"));
});

test("the mode menu lists the agent's modes and switches straight to the one picked", async () => {
  const h = await open({ session: { status: "Waiting", agent: "claude" }, replies: { conversation_screen: () => ({ prompt: null, hash: "1", mode: "auto mode" }), conversation_mode: ({ mode }) => (mode === "plan mode" ? "auto mode" : mode) } });
  h.timers[0].fn();
  await settle();
  await settle();
  const chip = descendants(h.root).find((e) => String(e.className || "").includes("conv-mode"));
  const rows = () => classed(h.root, "conv-pal-row");
  await chip.onclick();
  assert.deepEqual(rows().map((r) => r.children[0].textContent), ["Manual", "Plan", "Auto"]);
  rows()[0].onclick();
  await settle();
  await settle();
  assert.deepEqual(plain(h.calls.filter(([c]) => c === "conversation_mode").map(([, a]) => a)), [{ sessionId: "s1", mode: "manual mode" }]);
  assert.equal(chip.children[0].textContent, "Manual");
  assert.ok(h.seen.toasts.includes("Mode: Manual"));
  await chip.onclick();
  rows()[1].onclick();
  await settle();
  await settle();
  assert.ok(h.seen.toasts.includes("This session does not offer Plan: it is in Auto"), h.seen.toasts.join("|"));
});

test("a mode picked on a toggle command is never sent blind", async () => {
  const modes = [
    { name: "asks first", label: "Asks first" },
    { name: "YOLO", label: "YOLO" },
  ];
  const caps = { ...REPORTED.hermes, mode: { ...REPORTED.hermes.mode, modes } };
  // The chip read `shown`; the screen has moved on to `mode` by the pick.
  const pick = async (shown, mode, want, queued = []) => {
    let live = shown;
    const h = await open({ session: { status: "Waiting", agent: "hermes" }, caps, replies: { conversation_screen: () => ({ prompt: null, hash: "1", mode: live }) } });
    h.timers[0].fn();
    await settle();
    await settle();
    h.sb.state.queued = { s1: queued };
    const chip = descendants(h.root).find((e) => String(e.className || "").includes("conv-mode"));
    await chip.onclick();
    live = mode;
    classed(h.root, "conv-pal-row")[want].onclick();
    await settle();
    await settle();
    return [h.calls.filter(([c]) => c === "conversation_send").length, h.seen.toasts.join("|")];
  };
  assert.deepEqual(await pick(null, null, 0), [0, "The session's screen does not show its mode: nothing was changed"]);
  assert.deepEqual(await pick("YOLO", "asks first", 0), [0, "Mode: Asks first"]);
  assert.equal((await pick("YOLO", "YOLO", 0))[0], 1);
  assert.deepEqual(await pick("YOLO", "YOLO", 0, ["/yolo"]), [0, "A mode change is already waiting for this session"]);
});

test("every agent's mode is switched by its own keys from the field, the way its console takes it", async () => {
  const shiftTab = { code: "Tab", shiftKey: true };
  const claude = await open({ session: { status: "Waiting", agent: "claude" } });
  assert.equal(keydown(claude.ta, "Tab", shiftTab), true, "the focus stays in the field");
  await settle();
  assert.deepEqual(plain(claude.calls.filter(([c]) => c === "conversation_key").map(([, a]) => a)), [{ sessionId: "s1", key: "shift-tab" }]);
  assert.ok(texts(claude.root).some((x) => x.includes("⇧⇥ mode")), "the hints teach the key");

  const omp = await open({ session: { status: "Waiting", agent: "omp" } });
  keydown(omp.ta, "Tab", shiftTab);
  await settle();
  assert.equal(omp.calls.filter(([c]) => c === "conversation_key").length, 0, "Shift+Tab is not OMP's mode key");
  assert.equal(keydown(omp.ta, "∏", { code: "KeyP", shiftKey: true, altKey: true }), true, "the chord types nothing");
  await settle();
  assert.deepEqual(plain(omp.calls.filter(([c]) => c === "conversation_key").map(([, a]) => a)), [{ sessionId: "s1", key: "alt-shift-p" }]);

  const hermes = await open({ session: { status: "Thinking", agent: "hermes" }, replies: { conversation_send: { outcome: "queued", queued: 1 } } });
  keydown(hermes.ta, "Tab", shiftTab);
  await settle();
  await settle();
  assert.deepEqual(plain(hermes.calls.filter(([c]) => c === "conversation_send").map(([, a]) => a)), [{ sessionId: "s1", text: "/yolo", when: "auto" }], "Hermes takes a command");
  assert.ok(hermes.seen.toasts.includes("The mode changes when the session is next idle"), hermes.seen.toasts.join("|"));

  const asked = await open({ session: { status: "Prompting", agent: "claude" } });
  const held = keydown(asked.ta, "Tab", shiftTab);
  await settle();
  assert.deepEqual([held, asked.calls.filter(([c]) => c === "conversation_key").length], [false, 0], "no mode switch while the chip is away");
});

test("every agent has the controls its terminal has", async () => {
  const claude = await open({ session: { status: "Thinking", agent: "claude" } });
  const names = (root) => texts(root);
  type(claude.ta, "x");
  assert.ok(names(claude.root).includes("Mode") && names(claude.root).includes("Queue"));
  assert.ok(names(claude.root).some((x) => x.includes("⌥↵ queue")));
  keydown(claude.ta, "Tab", { code: "Tab", shiftKey: true });
  await settle();
  assert.deepEqual(plain(claude.calls.filter(([c]) => c === "conversation_key").map(([, a]) => a)), [{ sessionId: "s1", key: "shift-tab" }]);
  for (const agent of ["omp", "hermes"]) {
    const other = await open({ session: { status: "Thinking", agent } });
    type(other.ta, "x");
    assert.ok(names(other.root).includes(agent === "omp" ? "OMP" : "Hermes"), "its own name in the strip");
    const mode = descendants(other.root).find((e) => String(e.className || "").includes("conv-mode"));
    assert.equal(mode.children[0].textContent, "Mode", "a mode chip, before the screen named one");
    assert.ok(names(other.root).some((x) => x.includes("⌥↵")));
    if (agent === "omp") {
      assert.equal(roundLabel(other.root), "Send", "typed text steers the turn, as in its terminal");
      assert.equal(button(other.root, "Queue").className.includes("hidden"), false);
    } else {
      assert.match(button(other.root, "Interject now").title, /own command/, "it says how the text goes in");
      assert.equal(roundLabel(other.root), "Queue", "it still queues");
    }
  }
});

test("what the backend reports decides every control, and nothing shows before it has", async () => {
  const noCaps = await open({ session: { status: "Thinking" }, caps: null });
  type(noCaps.ta, "x");
  assert.equal(button(noCaps.root, "Interject now").className.includes("hidden"), true, "no Interject before the caps");
  assert.ok(descendants(noCaps.root).find((e) => String(e.className || "").includes("conv-mode")).className.includes("hidden"));
  noCaps.ta.value = "";
  emit(noCaps.ta, "input");
  assert.equal(roundKind(noCaps.root), "send", "no Stop whose key is unknown");

  const hermes = await open({ session: { status: "Thinking", agent: "hermes" } });
  assert.equal(hermes.calls.filter(([c]) => c === "conversation_caps").length, 0, "the caps ride the turns, no command of their own");
  await round(hermes.root).onclick();
  assert.ok(hermes.calls.some(([c, a]) => c === "conversation_key" && a.key === "ctrl-c"), "Hermes interrupts on Ctrl+C");
  assert.equal(round(hermes.root).disabled, true, "a second press would exit Hermes: Stop waits");

  const steer = await open({
    session: { status: "Thinking", agent: "hermes" },
    caps: { ...REPORTED.hermes, interject: true, interjectVia: "type" },
  });
  type(steer.ta, "x");
  assert.equal(roundLabel(steer.root), "Send", "what it reports wins, whoever the agent is");
  assert.equal(button(steer.root, "Queue").className.includes("hidden"), false);
});

test("the palette lists every command the backend names", async () => {
  const commands = [
    { name: "review", description: "", source: "builtin" },
    { name: "recap", description: "", source: "command" },
  ];
  const omp = await open({ session: { agent: "omp" }, replies: { conversation_commands: commands } });
  type(omp.ta, "/re");
  await settle();
  await settle();
  const rows = (root) => descendants(root).filter((e) => String(e.className || "").startsWith("conv-pal-row")).map((r) => r.children[0].textContent);
  assert.deepEqual(rows(omp.root).sort(), ["/recap", "/review"], "the backend's list is final");
});

test("the Conversation view asks the capability descriptor, never which agent it is", () => {
  const section = APP.slice(APP.indexOf("// ── Conversation view ──"), APP.indexOf("// ── Diff viewer ──"));
  assert.doesNotMatch(section, /\.agent\s*[!=]==?\s*["']|["'](claude|omp|hermes)["']\s*[!=]==?|AGENT_BADGES/, "use agentCaps");
});

// ── The look: welcome, motion, the card's tone ──────────────────

const classed = (root, name) => descendants(root).filter((e) => String(e.className || "").split(/\s+/).includes(name));
const EMPTY = { turns: [], total: 0, stamp: "e0" };

test("a session with no turn shows a welcome whose openings fill the field and never send", async () => {
  const { root, ta, calls } = await open({ replies: { get_session_turns: EMPTY } });
  const [hero] = classed(root, "conv-hero");
  assert.ok(hero, "the welcome is there");
  const t = texts(hero);
  assert.ok(t.includes("What should Claude Code do?") && t.some((x) => /app/.test(x)), "it names the agent and the folder");
  const picks = classed(hero, "conv-pick");
  assert.ok(picks.length >= 3);
  picks[0].onclick();
  assert.match(ta.value, /codebase/, "the opening is in the field");
  assert.deepEqual(sends(calls), [], "and nothing was sent");
  assert.equal(classed(root, "conv-empty").length, 0, "the plain hint gives way");
  for (const agent of ["omp", "hermes"]) {
    const other = await open({ session: { agent }, replies: { get_session_turns: EMPTY } });
    assert.ok(texts(other.root).includes(`What should ${agent === "omp" ? "OMP" : "Hermes"} do?`));
  }
});

test("no welcome while turns exist, once a prompt is on its way, or for a session that is gone", async () => {
  const withTurns = await open();
  assert.equal(classed(withTurns.root, "conv-hero").length, 0);
  const sent = await open({ replies: { get_session_turns: EMPTY } });
  type(sent.ta, "go");
  keydown(sent.ta, "Enter");
  await settle();
  await settle();
  assert.equal(classed(sent.root, "conv-hero").length, 0, "the pending prompt replaces it");
  const gone = sandboxFor({ replies: { get_session_turns: EMPTY } });
  gone.sb.state.sessions = [];
  gone.sb.openConversationTab(gone.session);
  await settle();
  await settle();
  assert.equal(classed(gone.sb.state.open.get("s1").el, "conv-hero").length, 0);
});

test("a turn animates in once, when it is new, and a repaint never replays it", async () => {
  let more = false;
  const third = { ...TURNS.turns[1], startedAt: T0 + 999999, prompt: "Third", end: "finished" };
  const read = () => ({ ...TURNS, turns: more ? [...TURNS.turns, third] : TURNS.turns, total: more ? 3 : 2, stamp: more ? "c9" : "c0" });
  const { root, timers, clock } = await open({ replies: { get_session_turns: read } });
  assert.deepEqual(cards(root).map((c) => c.className.includes("enter")), [false, false], "the first paint is still");
  more = true;
  clock.now += 5000;
  timers[0].fn();
  await settle();
  await settle();
  assert.deepEqual(cards(root).map((c) => c.className.includes("enter")), [false, false, true], "only the new turn comes in");
  const last = cards(root)[2];
  last.listeners.animationend[0]({ target: last });
  assert.equal(last.className.includes("enter"), false, "the class comes off when the animation ends");
  clock.now += 5000;
  third.prompt = "Third, edited";
  timers[0].fn();
  await settle();
  await settle();
  assert.equal(cards(root).some((c) => c.className.includes("enter")), false, "a changed turn is rebuilt but not replayed");
});

test("the card takes the session's tone, and no choice of the question card leads", async () => {
  const screen = { prompt: { question: "Proceed?", choices: [{ key: "1", label: "Yes" }, { key: "2", label: "No" }] }, hash: "h1" };
  const asking = await open({ session: { status: "Prompting" }, replies: { conversation_screen: screen } });
  asking.timers[0].fn();
  await settle();
  await settle();
  assert.equal(classed(asking.root, "conv-compose")[0].dataset.tone, "question");
  const choices = descendants(asking.root).filter((e) => e.tagName === "BUTTON" && String(e.className || "").startsWith("conv-choice"));
  assert.deepEqual(choices.map((c) => c.className), ["conv-choice", "conv-choice"], "every option weighs the same");
  assert.ok(texts(asking.root).includes("Press 1–2 to answer"));
  const working = await open({ session: { status: "Thinking" } });
  assert.equal(classed(working.root, "conv-compose")[0].dataset.tone, "working");
  const idle = await open();
  assert.equal(classed(idle.root, "conv-compose")[0].dataset.tone, "idle");
});

// ── Keys that answer, and refusals ──────────────────────────────

const QUESTION = { prompt: { question: "Do you want to proceed?", choices: [{ key: "1", label: "Yes" }, { key: "2", label: "No" }] }, hash: "h1" };
const asking = async (opts = {}) => {
  const h = await open({ session: { status: "Prompting" }, replies: { conversation_screen: QUESTION, ...opts.replies } });
  h.timers[0].fn();
  await settle();
  await settle();
  h.digit = (key, target = h.root, extra = {}) => h.root.children[0].listeners.keydown[0]({ key, metaKey: false, ctrlKey: false, altKey: false, target, preventDefault() {}, ...extra });
  h.keyCalls = () => plain(h.calls.filter(([c]) => c === "conversation_key").map(([, a]) => a));
  return h;
};

test("a digit typed in the composer is text, never an answer", async () => {
  const h = await asking();
  h.digit("1", h.ta);
  await settle();
  assert.deepEqual(h.keyCalls(), []);
});

test("a held or double-tapped digit answers once", async () => {
  const h = await asking();
  h.digit("1", h.root, { repeat: true });
  assert.deepEqual(h.keyCalls(), [], "auto-repeat is ignored");
  h.digit("1");
  h.digit("1");
  await settle();
  assert.deepEqual(h.keyCalls().map((k) => k.key), ["1"], "the card is gone after the first tap");
});

test("the screen still showing the answered question does not bring the card back", async () => {
  const h = await asking();
  h.digit("2");
  await settle();
  h.timers[0].fn();
  await settle();
  await settle();
  assert.equal(descendants(h.root).some((e) => e.tagName === "BUTTON" && String(e.className || "").startsWith("conv-choice")), false);
  h.digit("2");
  assert.deepEqual(h.keyCalls().map((k) => k.key), ["2"]);
});

test("a question appearing never moves the keyboard: a typed digit stays text", async () => {
  const h = sandboxFor({ session: { status: "Prompting" }, replies: { conversation_screen: QUESTION } });
  const focused = [];
  const make = h.sb.document.createElement;
  h.sb.document.createElement = (tag) => Object.assign(make(tag), { focus: function () { focused.push(this); } });
  h.sb.openConversationTab(h.session);
  await settle();
  await settle();
  const root = h.sb.state.open.get("s1").el;
  const ta = field(root);
  const before = focused.length;
  h.timers[0].fn();
  await settle();
  await settle();
  assert.ok(classed(root, "conv-question").length, "the card is up");
  assert.equal(focused.slice(before).length, 0, "nothing took the focus");
  const keydown = root.children[0].listeners.keydown[0];
  keydown({ key: "1", metaKey: false, ctrlKey: false, altKey: false, target: ta, preventDefault() { assert.fail("a digit typed in the composer is not swallowed"); } });
  await settle();
  assert.equal(h.calls.filter(([c]) => c === "conversation_key").length, 0, "and it answered nothing");
});

test("the card's hint follows the keyboard: field or card", async () => {
  const h = await asking();
  const hint = () => classed(h.root, "conv-question-hint")[0].textContent;
  const focusin = h.root.children[0].listeners.focusin[0];
  const focusout = h.root.children[0].listeners.focusout[0];
  focusin({ target: h.ta });
  assert.match(hint(), /Shift\+Tab to the card and press 1–2/);
  focusout({ relatedTarget: stubEl("button") });
  assert.equal(hint(), "Press 1–2 to answer");
  h.digit("1", stubEl("button"));
  await settle();
  assert.deepEqual(h.keyCalls().map((k) => k.key), ["1"], "a digit with the keyboard on the card answers");
});

test("the mode key's refusal is said in its own words", async () => {
  const h = await open({ session: { status: "Thinking" }, replies: { conversation_key: () => Promise.reject("prompting: a question is on screen, answer it first") } });
  keydown(h.ta, "Tab", { code: "Tab", shiftKey: true });
  await settle();
  await settle();
  assert.ok(h.seen.toasts.includes("a question is on screen, answer it first"), h.seen.toasts.join("|"));
});

test("the model chip lists the agent's models and a pick sends its command", async () => {
  const models = [
    { value: "opus", label: "Opus", detail: "Most capable", group: "" },
    { value: "sonnet", label: "Sonnet", detail: "Faster", group: "" },
  ];
  const h = await open({ replies: { conversation_models: models, get_session_turns: { ...TURNS, model: "claude-sonnet-5-5" } } });
  const chip = classed(h.root, "model")[0];
  assert.equal(chip.disabled, false);
  await chip.onclick();
  await settle();
  const rows = classed(h.root, "conv-pal-row");
  assert.deepEqual(rows.map((r) => r.children[0].textContent), ["Opus", "Sonnet"]);
  assert.ok(String(rows[1].className).includes("active"), "the session's model is the lit row");
  await rows[0].onclick();
  await settle();
  assert.ok(h.calls.some(([c, a]) => c === "conversation_send" && a.text === "/model opus" && a.when === "auto"));
  assert.ok(h.seen.toasts.includes("Switching to Opus"), h.seen.toasts.join("|"));
  assert.equal(classed(h.root, "conv-pal-row").length, 0);
  // Claude Code records the switch as a command turn: the thread leaves it out.
  h.replies.get_session_turns = { ...TURNS, stamp: "m2", model: "claude-opus-5-5", turns: [...TURNS.turns, { startedAt: h.clock.now + 100, endedAt: h.clock.now + 100, prompt: "/model opus", end: "finished", tools: 0, files: [], todos: [], started: [], answer: "Set model to Opus", steps: [] }] };
  h.clock.now += 5000;
  h.timers.filter((t) => !t.cleared).forEach((t) => t.fn());
  for (let i = 0; i < 4; i++) await settle();
  assert.ok(!descendants(h.root).some((e) => e.textContent === "Set model to Opus" || e.textContent === "/model opus"), "no /model in the thread");
});

for (const agent of ["omp", "hermes"]) {
  test(`${agent}'s chip lists its models and switches without leaving the conversation`, async () => {
    const models = [{ value: "anthropic/claude-x", label: "claude-x", group: "anthropic" }];
    const h = await open({ session: { agent }, replies: { conversation_models: models } });
    await classed(h.root, "model")[0].onclick();
    await settle();
    const rows = classed(h.root, "conv-pal-row");
    assert.equal(rows.length, 1);
    await rows[0].onclick();
    await settle();
    assert.ok(h.calls.some(([c, a]) => c === "conversation_send" && a.text === "/model anthropic/claude-x"));
    assert.ok(!h.calls.some(([c, a]) => c === "conversation_send" && a.text === "/model"), "never the bare picker command");
    assert.equal(h.seen.opened.length, 0, "the terminal is never brought up");
  });
}

for (const [agent, command, level, recorded] of [["claude", "effort", "max", "high"], ["omp", "effort", "off", "medium"], ["hermes", "reasoning", "ultra", null]]) {
  test(`${agent}'s effort chip shows the level and sets another from the conversation`, async () => {
    const h = await open({ session: { agent }, replies: { get_session_turns: { ...TURNS, effort: recorded } } });
    const chip = classed(h.root, "effort")[0];
    assert.equal(chip.className.includes("hidden"), false);
    assert.equal(chip.children[0].textContent, recorded ? `Effort: ${recorded}` : "Effort");
    await chip.onclick();
    await settle();
    const rows = classed(h.root, "conv-pal-row");
    assert.deepEqual(rows.map((r) => r.children[0].textContent), REPORTED[agent].effortSwitch.levels);
    if (recorded) assert.ok(String(rows[REPORTED[agent].effortSwitch.levels.indexOf(recorded)].className).includes("active"), "the session's level is the lit row");
    await rows[REPORTED[agent].effortSwitch.levels.indexOf(level)].onclick();
    await settle();
    assert.ok(h.calls.some(([c, a]) => c === "conversation_send" && a.text === `/${command} ${level}` && a.when === "auto"));
    assert.ok(!h.calls.some(([c, a]) => c === "conversation_send" && a.text === `/${command}`), "never the bare picker command");
    assert.ok(h.seen.toasts.includes(`Effort set to ${level}`), h.seen.toasts.join("|"));
    assert.equal(h.seen.opened.length, 0, "the terminal is never brought up");
  });
}

test("a narrow composer's … lists the usable chips, and a row does what its chip does", async () => {
  const models = [{ value: "opus", label: "Opus", detail: "Most capable", group: "" }];
  const h = await open({ replies: { conversation_models: models } });
  const more = classed(h.root, "conv-more")[0];
  assert.equal(more.className.includes("hidden"), false, "model and effort can switch: … is there");
  await more.onclick();
  await settle();
  assert.deepEqual(classed(h.root, "conv-pal-row").map((r) => r.children[0].textContent), ["Model", "Effort"]);
  assert.deepEqual(classed(h.root, "conv-pal-group").map((g) => g.textContent), ["Claude Code"], "the menu is headed by the agent it sets");
  assert.match(more.title, /^Claude Code: /, "the button names the agent whose settings it opens");
  await classed(h.root, "conv-pal-row")[0].onclick();
  await settle();
  assert.deepEqual(classed(h.root, "conv-pal-row").map((r) => r.children[0].textContent), ["Opus"], "the model row opens the model menu");
  const none = await open({ caps: { ...REPORTED.claude, effortSwitch: null, modelSwitch: null, mode: null } });
  assert.ok(classed(none.root, "conv-more")[0].className.includes("hidden"), "nothing to fold: no …");
});

test("an agent with no effort command shows no effort chip", async () => {
  const h = await open({ caps: { ...REPORTED.claude, effortSwitch: null } });
  assert.ok(classed(h.root, "effort")[0].className.includes("hidden"));
});

test("a dropped or pasted file is a chip above the field, and its path goes in ahead of the text", async () => {
  const h = await open({ dropped: ["/tmp/shot 1.png", "/tmp/notes.md"] });
  const files = [{ name: "shot 1.png", type: "image/png" }, { name: "notes.md", type: "text/markdown" }];
  emit(h.ta, "paste", { clipboardData: { files } });
  await settle();
  const chips = classed(h.root, "conv-att");
  assert.deepEqual(chips.map((c) => classed(c, "conv-att-name")[0].textContent), ["shot 1.png", "notes.md"]);
  assert.equal(h.ta.value, "", "nothing is typed into the field");
  assert.equal(round(h.root).disabled, false, "a file alone can be sent");
  type(h.ta, "what is wrong here?");
  keydown(h.ta, "Enter");
  await settle();
  const sent = h.calls.find(([c]) => c === "conversation_send");
  assert.equal(sent[1].text, "/tmp/shot\\ 1.png /tmp/notes.md what is wrong here?");
  assert.equal(classed(h.root, "conv-att").length, 0, "sent files leave the field");
});

test("⌘V's files arrive as paths: attached, an image read for its picture", async () => {
  const h = await open({ replies: { explorer_read: { kind: "image", mime: "image/png", base64: "AAAA" } } });
  assert.equal(h.ta.dataset.pasteFiles, "1", "the field asks ⌘V for files");
  emit(h.ta, "clash-paste-files", { detail: ["/data/drops/1-clipboard.png"] });
  await settle();
  const read = h.calls.find(([c]) => c === "explorer_read");
  assert.deepEqual({ ...read[1] }, { root: "/data/drops", rel: "1-clipboard.png" });
  const chip = classed(h.root, "conv-att")[0];
  assert.ok(chip.className.includes("thumb"), "the picture, not an icon");
  assert.equal(descendants(chip).find((e) => e.tagName === "IMG").src, "data:image/png;base64,AAAA");
});

test("an attached file comes off by its ✕, or by ⌫ in an empty field", async () => {
  const h = await open({ dropped: ["/tmp/a.png", "/tmp/b.png"] });
  emit(h.ta, "paste", { clipboardData: { files: [{ type: "image/png" }, { type: "image/png" }] } });
  await settle();
  classed(h.root, "conv-att-remove")[0].onclick();
  assert.deepEqual(classed(h.root, "conv-att-name").map((e) => e.textContent), ["b.png"]);
  assert.equal(keydown(h.ta, "Backspace"), true);
  assert.equal(classed(h.root, "conv-att").length, 0);
  assert.ok(classed(h.root, "conv-attach")[0].className.includes("hidden"));
  assert.equal(round(h.root).disabled, true, "nothing left to send");
});

test("a console with no model command leaves the chip a label", async () => {
  const h = await open({ caps: { ...REPORTED.claude, modelSwitch: null } });
  const chip = classed(h.root, "model")[0];
  assert.equal(chip.disabled, true);
  await chip.onclick();
  assert.ok(!h.calls.some(([c]) => c === "conversation_models" || c === "conversation_send"));
});

test("a changed question is refused, said, and read again", async () => {
  const h = await asking({ replies: { conversation_key: () => Promise.reject("screen-changed: the question is not the one you saw") } });
  const before = h.calls.filter(([c]) => c === "conversation_screen").length;
  h.digit("1");
  await settle();
  await settle();
  assert.ok(h.seen.toasts.includes("the question is not the one you saw"));
  assert.ok(h.calls.filter(([c]) => c === "conversation_screen").length > before, "the screen is read again");
});

test("a message that started a session shows once, not as a bubble and as queued", async () => {
  const h = await open({
    session: { is_running: false, status: "idle" },
    replies: { conversation_send: { outcome: "started", queued: 1 }, list_queued_prompts: { s1: ["pick it up"] } },
  });
  type(h.ta, "pick it up");
  keydown(h.ta, "Enter");
  await settle();
  await settle();
  const bubbles = classed(h.root, "conv-prompt").map((e) => e.className);
  assert.equal(bubbles.filter((c) => c.includes("pending")).length, 0, "no pending bubble");
});

test("a session another process owns cannot be written to, stopped or cycled from here", async () => {
  const h = await open({ session: { status: "Thinking" }, caps: { ...REPORTED.claude, blocked: "foreign" } });
  type(h.ta, "x");
  assert.equal(h.ta.disabled, true);
  assert.equal(round(h.root).disabled, true);
  assert.equal(roundKind(h.root), "send", "no Stop that would do nothing");
  assert.ok(descendants(h.root).find((e) => String(e.className || "").includes("conv-mode")).className.includes("hidden"));
  assert.ok(texts(h.root).some((x) => /outside clash/.test(x)));
});

test("Stop comes back after the agent's guard window, and a refused stop gives it back at once", async () => {
  const h = await open({ session: { status: "Thinking", agent: "hermes" } });
  await round(h.root).onclick();
  assert.equal(round(h.root).disabled, true);
  h.clock.now += 2500;
  h.timers[0].fn();
  await settle();
  assert.equal(round(h.root).disabled, false, "the window is over");
  const refused = await open({ session: { status: "Thinking", agent: "hermes" }, replies: { conversation_key: () => Promise.reject("stopped: the session is not running") } });
  await round(refused.root).onclick();
  await settle();
  assert.equal(round(refused.root).disabled, false);
  assert.ok(refused.seen.toasts.includes("the session is not running"));
});

test("a session that is still starting takes no interject, whoever the agent", async () => {
  const h = await open({ session: { status: "Starting" } });
  type(h.ta, "x");
  assert.equal(button(h.root, "Interject now").className.includes("hidden"), true);
});

// ── The head with no turn, and stopping ─────────────────────────

test("a session with no turn shows no outline, search or follow, and a first prompt brings them back", async () => {
  const h = await open({ replies: { get_session_turns: EMPTY } });
  const hidden = (name) => classed(h.root, name)[0].className.includes("hidden");
  assert.equal(hidden("conv-outline"), true);
  assert.equal(hidden("conv-bar"), true);
  assert.equal(hidden("conv-stats"), true);
  type(h.ta, "go");
  keydown(h.ta, "Enter");
  await settle();
  await settle();
  assert.equal(hidden("conv-outline"), false);
  assert.equal(hidden("conv-bar"), false);
});

const stopBtn = (root) => classed(root, "conv-stop")[0];
const keyCalls = (calls) => plain(calls.filter(([c]) => c === "conversation_key").map(([, a]) => a));

test("with a draft typed, a small Stop is still there", async () => {
  const h = await open({ session: { status: "Thinking" } });
  assert.ok(stopBtn(h.root).className.includes("hidden"), "the round button is Stop while the field is empty");
  type(h.ta, "also this");
  assert.equal(stopBtn(h.root).className.includes("hidden"), false);
  await stopBtn(h.root).onclick();
  assert.deepEqual(keyCalls(h.calls), [{ sessionId: "s1", key: "esc" }]);
  assert.equal(h.ta.value, "also this", "the draft is untouched");
});

test("Esc in an empty field stops the agent; with a draft it does nothing", async () => {
  const h = await open({ session: { status: "Thinking" } });
  type(h.ta, "draft");
  keydown(h.ta, "Escape");
  await settle();
  assert.deepEqual(keyCalls(h.calls), []);
  type(h.ta, "");
  keydown(h.ta, "Escape");
  await settle();
  assert.deepEqual(keyCalls(h.calls), [{ sessionId: "s1", key: "esc" }]);
  const idle = await open();
  keydown(idle.ta, "Escape");
  await settle();
  assert.deepEqual(keyCalls(idle.calls), [], "nothing to stop when it is idle");
});

test("the round button does not become Stop under the pointer right after a send", async () => {
  const h = await open({ session: { status: "Thinking" } });
  type(h.ta, "queue this");
  h.sb.state.queued = {};
  keydown(h.ta, "Enter");
  await settle();
  await settle();
  assert.equal(roundKind(h.root), "send", "still the arrow just after the send");
  assert.equal(round(h.root).disabled, true);
  h.clock.now += 2000;
  h.timers[0].fn();
  await settle();
  assert.equal(roundKind(h.root), "stop", "a moment later it may stop");
  round(h.root).listeners.mouseenter[0]();
  h.clock.now += 2000;
  h.timers[0].fn();
  await settle();
  assert.equal(roundKind(h.root), "send", "not while the pointer is still on it");
  round(h.root).listeners.mouseleave[0]();
  assert.equal(roundKind(h.root), "stop");
});

test("an unknown session or a repeated Stop is a toast, never a modal", async () => {
  const gone = await open({ replies: { conversation_send: () => Promise.reject("unknown: no such session") } });
  type(gone.ta, "x");
  keydown(gone.ta, "Enter");
  await settle();
  await settle();
  assert.deepEqual(gone.seen.toasts, ["no such session"]);
  assert.deepEqual(gone.seen.alerts, []);
  const again = await open({ session: { status: "Thinking", agent: "hermes" }, replies: { conversation_key: () => Promise.reject("stop-again: it would exit; wait a moment") } });
  await round(again.root).onclick();
  await settle();
  assert.ok(again.seen.toasts.includes("it would exit; wait a moment"));
  assert.deepEqual(again.seen.alerts, []);
});

test("the caps ride every reply, a current stamp's too, and move the composer without a transcript write", async () => {
  const h = await open({ session: { status: "Thinking" }, caps: { ...REPORTED.claude, blocked: "foreign" } });
  type(h.ta, "x");
  assert.equal(h.ta.disabled, true, "outside clash: the field is off");
  assert.equal(h.calls.filter(([c]) => c === "conversation_caps").length, 0);
  h.capsBox.value = REPORTED.claude;
  h.clock.now += 10000;
  h.timers[0].fn();
  await settle();
  await settle();
  assert.equal(h.calls.filter(([c]) => c === "get_session_turns").pop()[1].stamp, "c1", "the transcript is not read whole again");
  assert.equal(h.ta.disabled, false, "taken over: the composer follows, though no turn changed");
  assert.equal(roundKind(h.root), "send");
  h.capsBox.value = null;
  h.clock.now += 10000;
  h.timers[0].fn();
  await settle();
  assert.equal(h.ta.disabled, false, "a session no longer listed keeps what it last reported");
});

test("a null stop guard is no guard, and a stopped session still takes a message but no key", async () => {
  const h = await open({ session: { status: "Thinking" }, caps: { ...REPORTED.claude, stopGuardMs: null } });
  await round(h.root).onclick();
  assert.equal(round(h.root).disabled, false, "no window to wait out");
  const stopped = await open({ session: { status: "Thinking" }, caps: { ...REPORTED.claude, blocked: "stopped" } });
  type(stopped.ta, "x");
  assert.equal(stopped.ta.disabled, false, "it can be written to");
  assert.equal(roundLabel(stopped.root), "Queue");
  assert.ok(descendants(stopped.root).find((e) => String(e.className || "").includes("conv-mode")).className.includes("hidden"), "no mode key");
  stopped.ta.value = "";
  emit(stopped.ta, "input");
  assert.equal(roundKind(stopped.root), "send", "no Stop that would be refused");
});

test("the keys line names Esc only while Esc would stop", async () => {
  const h = await open({ session: { status: "Thinking" } });
  const keys = () => descendants(h.root).map((e) => e.textContent).find((x) => x && x.includes("↵ send")) || "";
  assert.match(keys(), /Esc stop/, "empty field, working");
  type(h.ta, "draft");
  assert.doesNotMatch(keys(), /Esc stop/, "a draft: Esc does nothing");
  type(h.ta, "");
  assert.match(keys(), /Esc stop/);
  const idle = await open();
  assert.doesNotMatch(descendants(idle.root).map((e) => e.textContent).find((x) => x && x.includes("↵ send")) || "", /Esc stop/);
});

test("a built-in command's panel is read off the terminal into the thread, and stays when it closes", async () => {
  const before = ["banner", "", "─".repeat(40), "❯ ", "─".repeat(40), "  status line"];
  const usage = ["banner", "", "▔".repeat(40), "  Settings  Status   Config   Usage", "", "  Current session", "  23% used", "", "  ←/→ to switch · esc to close"];
  let shown = before;
  const h = await open({
    caps: REPORTED.omp,
    replies: {
      conversation_commands: [{ name: "usage", description: "Plan limits", source: "builtin" }, { name: "review", description: "A skill", source: "skill" }],
      conversation_screen: () => ({ prompt: null, hash: String(shown.length), mode: null, lines: shown }),
      conversation_key: () => ((shown = before), null),
      // The command draws its panel once it is sent.
      conversation_send: (a) => (a.text === "/usage" && (shown = usage), { outcome: "sent", queued: 0 }),
    },
  });
  try {
  const panels = () => descendants(h.root).filter((e) => String(e.className || "").startsWith("conv-panel") && e.tagName === "SECTION");
  // The palette loads the commands; Enter completes the row, the next one sends.
  type(h.ta, "/usage");
  await settle();
  await settle();
  keydown(h.ta, "Enter");
  assert.equal(h.ta.value.trim(), "/usage");
  keydown(h.ta, "Enter");
  for (let i = 0; i < 6; i++) await settle();
  assert.equal(panels().length, 1, "one card for the command");
  const text = texts(panels()[0]).join("\n");
  assert.ok(text.includes("/usage") && text.includes("23% used") && text.includes("On the terminal now"));
  assert.ok(!text.includes("banner") && !text.includes("▔"), "only what the command added");
  assert.equal(descendants(h.root).filter((e) => String(e.className || "").startsWith("conv-prompt pending")).length, 0, "no bubble waiting for a transcript line that never comes");
  // Close presses Esc in the session; the text stays in the thread.
  const close = descendants(panels()[0]).find((e) => e.tagName === "BUTTON" && e.textContent === "Close");
  assert.ok(close, "a panel that says how to leave offers Close");
  close.onclick();
  for (let i = 0; i < 6; i++) await settle();
  assert.ok(h.calls.some(([c, a]) => c === "conversation_key" && a.key === "esc"));
  const after = texts(panels()[0]).join("\n");
  assert.ok(after.includes("23% used") && after.includes("What the terminal showed"));
  assert.ok(!descendants(panels()[0]).some((e) => e.tagName === "BUTTON"), "nothing left to close");
  // A skill is the transcript's to tell: a bubble, no panel.
  type(h.ta, "/review");
  keydown(h.ta, "Enter");
  for (let i = 0; i < 4; i++) await settle();
  assert.equal(panels().length, 1);
  } finally {
    // The watch ends on its own clock: no screen read outlives the test.
    h.clock.now += 10 * 60 * 1000;
  }
});

test("a command that opens a panel instead of printing has one card, which follows the panel", async () => {
  const idle = ["banner", "─".repeat(40), "❯ ", "─".repeat(40)];
  let panel = [];
  const h = await open({
    session: { status: "Waiting", agent: "omp" },
    replies: {
      conversation_commands: [{ name: "jobs", description: "Background jobs", source: "builtin" }],
      conversation_screen: () => ({ prompt: null, hash: `h${panel.length}`, mode: null, lines: [...idle, ...panel], panel }),
      conversation_send: () => ((panel = ["Background Jobs", " none", " ⎋ to close"]), { outcome: "sent", queued: 0 }),
      conversation_key: () => ((panel = []), null),
    },
  });
  try {
    h.ta.value = "/jobs";
    keydown(h.ta, "Escape");
    emit(h.ta, "input");
    for (let i = 0; i < 3; i++) await settle();
    keydown(h.ta, "Enter");
    for (let i = 0; i < 3; i++) await settle();
    if (h.ta.value.trim()) keydown(h.ta, "Enter");
    for (let i = 0; i < 12; i++) await settle();
    const panels = () => descendants(h.root).filter((e) => String(e.className || "").startsWith("conv-panel") && e.tagName === "SECTION");
    assert.equal(panels().length, 1);
    const text = texts(panels()[0]).join("\n");
    assert.ok(text.includes("/jobs") && text.includes("Background Jobs") && text.includes("On the terminal now"), text);
    const read = h.calls.filter(([c]) => c === "conversation_screen").map(([, a]) => a);
    assert.ok(read.some((a) => a.above) && read.some((a) => !a.above), "what was printed is read with the scrollback, a panel without");
  } finally {
    h.clock.now += 10 * 60 * 1000;
  }
});

test("a panel the terminal draws in place of its input box is a card, whoever opened it, and outlives its dismissal", async () => {
  const usage = ["  Settings  Status   Config   Usage   Stats", "", "  Current session", "  8% used"];
  let panel = [];
  const turns = { ...TURNS };
  const h = await open({
    caps: { ...REPORTED.claude, screenPanels: true },
    replies: {
      conversation_commands: [{ name: "usage", description: "Plan limits", source: "builtin" }],
      conversation_screen: () => ({ prompt: null, hash: String(panel.length), mode: null, lines: [], panel }),
      conversation_key: () => ((panel = []), null),
      conversation_send: () => ((panel = usage), { outcome: "sent", queued: 0 }),
      get_session_turns: (a) => (a.stamp === turns.stamp ? { caps: { ...REPORTED.claude, screenPanels: true } } : { ...turns, caps: { ...REPORTED.claude, screenPanels: true } }),
    },
  });
  const panels = () => descendants(h.root).filter((e) => String(e.className || "").startsWith("conv-panel") && e.tagName === "SECTION");
  const tick = async () => {
    h.clock.now += h.sb.PANEL_POLL_MS;
    h.timers.filter((t) => !t.cleared).forEach((t) => t.fn());
    for (let i = 0; i < 4; i++) await settle();
  };
  // Sent before the palette ever loaded its commands: the send loads them.
  h.ta.value = "/usage";
  keydown(h.ta, "Escape");
  emit(h.ta, "input");
  for (let i = 0; i < 3; i++) await settle();
  keydown(h.ta, "Enter");
  for (let i = 0; i < 3; i++) await settle();
  if (h.ta.value.trim()) keydown(h.ta, "Enter");
  for (let i = 0; i < 12; i++) await settle();
  assert.equal(panels().length, 1, "one card");
  let text = texts(panels()[0]).join("\n");
  assert.ok(text.includes("/usage") && text.includes("8% used") && text.includes("On the terminal now"), text);
  assert.equal(descendants(h.root).filter((e) => String(e.className || "").startsWith("conv-prompt pending")).length, 0);
  // The panel moves (another tab of the dialog): the card follows.
  panel = [...usage, "  Current week", "  25% used"];
  await tick();
  assert.ok(texts(panels()[0]).join("\n").includes("25% used"));
  // Dismissed: Claude Code records the command as a turn that says only so.
  panel = [];
  Object.assign(turns, { stamp: "c9", turns: [...TURNS.turns, { startedAt: h.clock.now, endedAt: h.clock.now, prompt: "/usage", end: "finished", tools: 0, files: [], todos: [], started: [], answer: "Settings dialog dismissed", steps: [] }] });
  await tick();
  h.root && (await tick());
  assert.equal(panels().length, 1, "the card stays although its command became a turn");
  text = texts(panels()[0]).join("\n");
  assert.ok(text.includes("25% used") && text.includes("What the terminal showed"), text);
  // Opened in the terminal, by nobody here: a card all the same.
  panel = ["  MCP servers", "  49 servers"];
  await tick();
  assert.equal(panels().length, 2);
  assert.ok(texts(panels()[1]).join("\n").includes("On the terminal") && texts(panels()[1]).join("\n").includes("49 servers"));
  const close = descendants(panels()[1]).find((e) => e.tagName === "BUTTON" && e.textContent === "Close");
  assert.ok(close, "a panel in place of the input box offers Close");
});

test("the subagents at work stand over the field, whatever turn started them, and leave when they end", async () => {
  const now = Date.now();
  const at = (id, o) => ({ ...CARDS[0], id, toolUseId: `x-${id}`, description: `Job ${id}`, state: "working", line: "Reading a.rs", startedAt: now - 5000, endedAt: now, ...o });
  let cards = () => [at("a"), at("b", { startedAt: now - 9000 }), at("dead", { endedAt: now - 3 * 3600000 }), at("done", { state: "finished" })];
  const none = { ...TURNS, turns: TURNS.turns.map((t) => ({ ...t, steps: [] })) };
  const h = await open({
    replies: { get_subagent_cards: () => cards(), get_session_turns: (a) => (a.agentId ? none : { ...none, caps: REPORTED.claude }) },
  });
  const crew = () => descendants(h.root).find((e) => String(e.className || "").startsWith("conv-crew"));
  const rows = () => descendants(crew()).filter((e) => String(e.className || "").startsWith("conv-agent "));
  const tick = async () => {
    h.clock.now += h.sb.CARDS_EVERY_MS + 1;
    h.timers.filter((t) => !t.cleared).forEach((t) => t.fn());
    for (let i = 0; i < 6; i++) await settle();
  };
  assert.deepEqual(rows().map((r) => texts(r)[0]), ["Job b", "Job a"], "the oldest first; one long silent and one finished are out");
  assert.ok(texts(crew()).includes("2 subagents working"));
  const first = rows()[0];
  cards = () => [at("a"), at("b", { startedAt: now - 9000, line: "Running tests" })];
  await tick();
  assert.equal(rows()[0], first, "a row stays under the finger");
  assert.ok(texts(first).includes("Running tests"));
  first.onclick();
  assert.deepEqual(h.seen.subs, ["b"]);
  descendants(crew()).find((e) => e.className === "conv-crew-head").onclick();
  assert.ok(crew().classList.contains("shut"));
  cards = () => [at("a", { state: "finished" }), at("b", { state: "finished" })];
  await tick();
  assert.ok(crew().classList.contains("hidden"));
});

test("a command shows as sent at once, and its panel as soon as the terminal draws it", async () => {
  const caps = { ...REPORTED.claude, screenPanels: true };
  const idle = { prompt: null, hash: "a0", mode: null, lines: [], panel: [] };
  const held = [];
  let sent;
  const h = await open({
    caps,
    replies: {
      conversation_send: () => new Promise((done) => (sent = done)),
      // With `after` the backend answers when the screen changes, no sooner.
      conversation_screen: (a) => (a.after ? new Promise((done) => held.push({ after: a.after, done })) : idle),
    },
  });
  const bubbles = () => descendants(h.root).filter((e) => String(e.className || "").startsWith("conv-prompt pending"));
  const panels = () => descendants(h.root).filter((e) => String(e.className || "").startsWith("conv-panel") && e.tagName === "SECTION");
  const turn = async () => {
    for (let i = 0; i < 8; i++) await settle();
  };
  type(h.ta, "/anything");
  keydown(h.ta, "Escape");
  keydown(h.ta, "Enter");
  await turn();
  assert.equal(h.ta.value, "", "the field is free before the send is answered");
  assert.equal(bubbles().length, 1);
  sent({ outcome: "sent", queued: 0 });
  await turn();
  // No tick, no clock: only the terminal's own change brings the panel.
  assert.deepEqual(held.map((x) => x.after), ["a0"]);
  held[0].done({ ...idle, hash: "a1", panel: ["  Settings  Usage", "  Loading…"] });
  await turn();
  assert.equal(panels().length, 1);
  assert.ok(texts(panels()[0]).join("\n").includes("/anything"));
  assert.equal(bubbles().length, 0, "the card takes the bubble's place");
  assert.equal(held[1].after, "a1");
  held[1].done({ ...idle, hash: "a2", panel: ["  Settings  Usage", "  8% used"] });
  await turn();
  assert.ok(texts(panels()[0]).join("\n").includes("8% used"));
  // Closed on the terminal: nothing is left to follow.
  held[2].done({ ...idle, hash: "a3" });
  await turn();
  assert.equal(held.length, 3);
});

test("a command that opens a picker shows its question, though no status reports one", async () => {
  const prompt = { question: "Select a model", choices: [{ key: "1", label: "Default" }, { key: "2", label: "Opus" }] };
  let up = null;
  const h = await open({
    caps: { ...REPORTED.claude, screenPanels: true },
    replies: {
      conversation_screen: () => ({ prompt: up, hash: up ? "b1" : "b0", mode: null, lines: [], panel: [] }),
      conversation_send: () => ((up = prompt), { outcome: "sent", queued: 0 }),
    },
  });
  type(h.ta, "/model");
  keydown(h.ta, "Escape");
  keydown(h.ta, "Enter");
  for (let i = 0; i < 10; i++) await settle();
  assert.ok(texts(h.root).includes("Select a model"));
});

test("an open panel can always be left: a bar over the field, Esc, or sending", async () => {
  let panel = ["  Settings  Usage", "  8% used"];
  const caps = { ...REPORTED.claude, screenPanels: true };
  const h = await open({
    // The panel's moving art keeps the session reading as at work.
    session: { status: "Running" },
    caps,
    replies: {
      conversation_screen: () => ({ prompt: null, hash: "x", mode: null, lines: [], panel }),
      conversation_key: () => ((panel = []), null),
      conversation_send: () => ({ outcome: "sent", queued: 0 }),
    },
  });
  const tick = async () => {
    h.clock.now += h.sb.PANEL_POLL_MS;
    h.timers.filter((t) => !t.cleared).forEach((t) => t.fn());
    for (let i = 0; i < 4; i++) await settle();
  };
  const bar = () => descendants(h.root).find((e) => String(e.className || "").startsWith("conv-panel-bar"));
  const keys = () => h.calls.filter(([cmd]) => cmd === "conversation_key").map(([, args]) => args.key);
  await tick();
  assert.ok(!bar().classList.contains("hidden"));
  const button = descendants(bar()).find((e) => e.tagName === "BUTTON");
  panel = ["  Settings  Usage", "  9% used"];
  await tick();
  assert.equal(descendants(bar()).find((e) => e.tagName === "BUTTON"), button, "a moving panel keeps the button under the finger");
  button.onclick();
  for (let i = 0; i < 6; i++) await settle();
  assert.deepEqual(keys(), ["esc"]);
  assert.ok(bar().classList.contains("hidden"));
  // Again, left by Esc in the field, a draft in it or not.
  panel = ["  MCP servers"];
  await tick();
  h.ta.value = "a draft";
  keydown(h.ta, "Escape");
  for (let i = 0; i < 6; i++) await settle();
  assert.deepEqual(keys(), ["esc", "esc"]);
  assert.equal(h.ta.value, "a draft");
});

test("a renamed session shows its new name in the open conversation", async () => {
  const h = await open();
  const title = () => descendants(h.root).find((e) => e.className === "conv-title").textContent;
  assert.equal(title(), "Feature work");
  h.session.name = "Auth refactor";
  h.timers.filter((t) => !t.cleared).forEach((t) => t.fn());
  await settle();
  assert.equal(title(), "Auth refactor");
});

test("a question card away from the conversation answers the same way, and goes when the session stops asking", async () => {
  const screen = { prompt: { question: "Run the migration?", choices: [{ key: "1", label: "Yes" }, { key: "2", label: "No" }] }, hash: "h1" };
  const { sb, calls, timers, session } = sandboxFor({ session: { status: "Prompting" }, replies: { conversation_screen: screen } });
  const el = sb.questionCardFor(session.id, "inbox");
  assert.ok(el, "a prompting session gets a card");
  assert.equal(sb.questionCardFor(session.id, "inbox"), el, "the same card across repaints");
  assert.notEqual(sb.questionCardFor(session.id, "keeper"), el, "one card per page");
  el.isConnected = true;
  timers[timers.length - 1].fn();
  await settle();
  await settle();
  assert.ok(texts(el).includes("Run the migration?") && texts(el).includes("Yes"));
  assert.ok(!String(el.className).includes("hidden"));
  const yes = descendants(el).find((e) => e.tagName === "BUTTON" && texts(e).includes("Yes"));
  yes.onclick();
  await settle();
  assert.deepEqual(plain(calls.filter(([c]) => c === "conversation_key").map(([, a]) => a)), [{ sessionId: "s1", key: "1", shown: screen.prompt }]);
  // Answered: the session works again, and its cards stop.
  session.status = "Thinking";
  sb.pruneQuestionCards();
  assert.equal(vm.runInContext("questionCards.size", sb), 0);
  assert.equal(sb.questionCardFor(session.id, "inbox"), null);
  const stopped = timers.filter((t) => t.cleared).length;
  assert.ok(stopped >= 2, "both cards' polls stopped");
});

test("the inbox and the keeper page place the card under what is waiting", () => {
  assert.match(APP, /const ask = r\.kind === "session" \? questionCardFor\(r\.sessionId, "inbox"\) : null;/);
  assert.match(APP, /questionCardFor\(card\.rowId, "keeper"\)/);
  assert.match(APP, /function syncInbox\(\) \{\n  pruneQuestionCards\(\);/);
});

test("a long model list comes by provider, and typing in its filter narrows it", async () => {
  const models = [
    { value: "openrouter/anthropic/claude-x", label: "anthropic/claude-x", group: "openrouter" },
    { value: "openrouter/meta/llama-4", label: "meta/llama-4", group: "openrouter" },
    { value: "amazon-bedrock/claude-haiku", label: "Claude Haiku", group: "amazon-bedrock" },
  ];
  const h = await open({ session: { agent: "omp" }, replies: { conversation_models: models } });
  await classed(h.root, "model")[0].onclick();
  await settle();
  const heads = () => classed(h.root, "conv-pal-group").map((e) => e.textContent);
  assert.deepEqual(heads(), ["OpenRouter", "Amazon Bedrock"]);
  const filter = classed(h.root, "conv-pal-filter")[0];
  assert.ok(filter, "the filter");
  filter.value = "llama";
  filter.oninput();
  const rows = () => classed(h.root, "conv-pal-row").map((r) => r.children[0].textContent);
  assert.deepEqual(rows(), ["meta/llama-4"]);
  filter.onkeydown({ key: "Enter", preventDefault() {}, stopPropagation() {} });
  await settle();
  assert.ok(h.calls.some(([c, a]) => c === "conversation_send" && a.text === "/model openrouter/meta/llama-4"));
});

// The view is shared with the phone page, which loads fewer scripts: a global
// only a desktop script defines is a ReferenceError there, at click time.
test("the shared view calls no global the phone page does not load", () => {
  const scripts = (html) => [...fs.readFileSync(path.join(__dirname, "..", "dist", html), "utf8").matchAll(/<script src="([^"]+)"/g)].map((m) => m[1].split("/").pop());
  const phone = new Set(scripts("remote/index.html"));
  const desktopOnly = scripts("index.html").filter((s) => !phone.has(s) && fs.existsSync(path.join(__dirname, "..", "dist", s)));
  const src = dist("conv-view.js");
  for (const file of desktopOnly) {
    const window = {};
    try {
      vm.runInNewContext(dist(file), { window, document: undefined, console });
    } catch {
      continue; // a script that needs the page to load publishes nothing here
    }
    for (const name of Object.keys(window)) {
      assert.ok(!new RegExp(`(?<![\\w.])${name}\\(`).test(src), `conv-view.js calls ${name}, which only ${file} (desktop) defines`);
    }
  }
});

test("a conversation still being read shows the loader, under the head it will keep", () => {
  const { sb, session } = sandboxFor();
  const box = stubEl();
  const src = { project: "", sessionId: session.id, agentId: "agent-1", title: "x", kind: "Subagent", live: () => false };
  const ctl = sb.mountConversation(box, { ...src, tools: "hidden" });
  assert.match(ctl.turns.innerHTML, /class="loader"/);
  assert.ok(ctl.bar.classList.contains("hidden"), "no search bar that would leave once the turns show");
  ctl.stop();
  const shown = sb.mountConversation(stubEl(), { ...src, tools: "always" });
  assert.ok(!shown.bar.classList.contains("hidden"));
  shown.stop();
});

test("text left in the terminal's input shows over the field, and Send presses Enter there", async () => {
  let draft = "also check the tests";
  const h = await open({ session: { status: "Waiting", agent: "claude" }, replies: { get_session_turns: { ...TURNS, caps: { ...REPORTED.claude, screenPanels: true } }, conversation_screen: () => ({ prompt: null, hash: "1", panel: [], draft }), conversation_key: () => null } });
  const bar = () => classed(h.root, "conv-draft")[0];
  const read = async () => {
    h.clock.now += 3000;
    h.timers[0].fn();
    await settle();
    await settle();
  };
  await read();
  await read();
  assert.ok(!bar().classList.contains("hidden"));
  assert.ok(texts(bar()).includes("also check the tests"));
  draft = null;
  await descendants(bar()).find((e) => e.textContent === "Send").onclick();
  await settle();
  assert.deepEqual(plain(h.calls.filter(([c]) => c === "conversation_key").pop()[1]), { sessionId: "s1", key: "enter" });
  assert.ok(bar().classList.contains("hidden"));
});
