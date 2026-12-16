// node --test gui/tests/ — smoke-render the ◉ Keepers view and its editor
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
const MODEL = fs.readFileSync(path.join(__dirname, "..", "dist", "keepers.js"), "utf8");

const SETTINGS = {
  enabled: true,
  dailyCalls: 24,
  sleepAfter: 20,
  pageSize: 20,
  slackBy: "keeper",
  slackSkill: "",
  slackWebhookSet: false,
  chatWebhookSet: true,
  trackers: ["linear"],
  remoteOn: true,
  webhooks: true,
  pollEvery: 5,
};
const HARNESS = [
  {
    agent: "claude",
    label: "Claude Code",
    installed: true,
    defaultAutonomy: "auto",
    models: [{ value: "", label: "Default", detail: "" }, { value: "claude-opus-5-5", label: "Opus 5.5", detail: "" }],
    autonomy: [
      { level: "look", label: "Look only", detail: "", native: "--permission-mode plan", exact: true },
      { level: "auto", label: "Auto", detail: "", native: "--permission-mode auto", exact: true },
    ],
  },
  { agent: "hermes", label: "Hermes", installed: false, defaultAutonomy: "ask", models: [], autonomy: [{ level: "ask", label: "Ask first", detail: "", native: "its default", exact: true }] },
];

function sandboxFor(views, calls, settingsPatch = {}) {
  const settings = { ...SETTINGS, ...settingsPatch };
  const win = {};
  vm.runInNewContext(AGENTS_JS, { window: win });
  win.setAgents(AGENTS);
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "dist", "status-info.js"), "utf8"), { window: win });
  vm.runInNewContext(MODEL, { window: win });
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "dist", "loader.js"), "utf8"), { window: win });
  const el = (tag) => {
    const e = stubEl(tag);
    e.add = (o) => (e.options = [...(e.options || []), o]);
    return e;
  };
  const sandbox = {
    ...win,
    state: {
      sessions: [{ id: "s1", keeper: "ci", status: "Waiting", is_running: true }],
      open: new Map(),
      keeperViews: views,
      keeperSettings: settings,
      workflows: [{ project: "keepers", slug: "fix", meta: { title: "Fix it", status: "draft", proposedBy: "keeper:ci" } }],
      keepersOpen: true,
      activeTab: null,
    },
    keeperHarness: null,
    document: { createElement: el, body: stubEl(), activeElement: null },
    $: (() => {
      const els = {};
      return (id) => els[id] || (els[id] = stubEl());
    })(),
    Option: function (label, value) {
      this.label = label;
      this.value = value;
      (sandbox.optionLabels || (sandbox.optionLabels = [])).push(label);
    },
    svgIcon: () => "<svg/>",
    escapeHtml: (s) => String(s),
    busyButton: async (_b, fn) => fn(),
    hideBrowserWebviews: () => {},
    fitAll: () => {},
    wireBackdropDismiss: () => {},
    renderMarkdown: (e, md) => (e.textContent = md),
    uiConfirm: async () => false,
    uiChoice: async () => null,
    uiTextPrompt: async () => null,
    uiCheckChoice: async () => null,
    uiAlert: () => {},
    flashToast: () => {},
    copyText: () => {},
    keeperConnNeeds: (wakes, report) => (sandbox.connNeeds = { wakes, report }, ["slack"]),
    connHintsEl: (ids) => (sandbox.connHints = ids, null),
    openKeepersTab: () => {},
    openKeeperTab: () => {},
    openSession: (sid) => (sandbox.opened = sid),
    openLink: (url) => (sandbox.link = url),
    statusClass: () => "",
    KEEPER_RUN_STEPS: 8,
    KEEPER_FEED_RESULTS: 6,
    KEEPER_PAGE_TABS: [
      { id: "activity", label: "Activity", title: "" },
      { id: "setup", label: "Setup", title: "" },
      { id: "files", label: "Charter & notebook", title: "" },
    ],
    syncKeepersView: async () => {},
    agoWords: () => "2 min ago",
    showContextMenu: (_x, _y, items) => (sandbox.menu = items),
    loadTeams: async () => {},
    teamsOn: () => !!sandbox.teamsEnabled,
    editTeamFlow: (preset, opts) => (sandbox.teamEditor = { preset, opts }),
    setTimeout: () => {},
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "list_keepers") return views;
      if (cmd === "get_keeper_settings") return settings;
      if (cmd === "keeper_harness_options") return HARNESS;
      if (cmd === "keeper_hook_info") return { url: "https://x/api/keepers/ci/hook", hasSecret: true };
      if (cmd === "read_keeper_file") return "# CI\n\nwatch CI";
      if (cmd === "keepers_for_item") return [];
      return {};
    },
  };
  Object.assign(sandbox, require("../dist/agents.js"));
  vm.createContext(sandbox);
  for (const fn of [
    "keeperEditing",
    "balanceBar",
    "keeperEl",
    "keeperPresetSelect",
    "keeperStartTeamSelect",
    "renderKeepersView",
    "keepersHowItWorks",
    "keeperTile",
    "keeperMeter",
    "keeperViewById",
    "renderKeeperTab",
    "keeperHero",
    "keeperWiringEl",
    "keeperBusEdit",
    "paintKeeperStarted",
    "keeperPageView",
    "keeperPager",
    "keeperFeedGo",
    "keeperPickRun",
    "keeperPageTab",
    "keeperPageTabs",
    "keeperShowActivity",
    "paintKeeperHeadline",
    "keeperResultEl",
    "keeperCliRow",
    "keeperTimelineEl",
    "paintKeeperFeed",
    "paintKeeperRun",
    "keeperFilesEl",
    "keeperRuleProposalsEl",
    "keeperProposalsEl",
    "keeperHookRow",
    "renderKeepersList",
    "keeperHarnessOptions",
    "keeperLimit",
    "modelPickerEl",
    "openModelList",
    "continueKeeperFlow",
    "keeperSegmented",
    "keeperDialog",
    "pickKeeperTemplate",
    "keeperSection",
    "keeperField",
    "keeperSkillCatalog",
    "keeperSkillPicker",
    "editKeeperFlow",
    "editOneWake",
    "wakeEditor",
    "keeperWorkflowScopes",
    "keeperKnownRepos",
    "keeperKnownFolders",
    "wfKeepersFlow",
    "proposalsOf",
    "proposalName",
    "reviewProposal",
    "declineProposal",
    "proposalCreated",
    "appendProposalRows",
    "proposalBanner",
  ])
    vm.runInContext(extractFunction(APP, fn), sandbox);
  return sandbox;
}

const view = {
  keeper: {
    id: "ci",
    name: "CI watcher",
    agent: "claude",
    cwd: "/w",
    sessionId: "s1",
    wakes: [
      { id: "w1", on: { kind: "daily", at: "09:00", days: ["mon"] }, prompt: "brief", enabled: true },
      { id: "w2", on: { kind: "signal", signal: "ci-failing", project: "" }, prompt: "", enabled: true },
      { id: "w3", on: { kind: "every", minutes: 60 }, prompt: "look", enabled: false },
      { id: "w4", on: { kind: "github", repos: ["o/r"], from: [] }, prompt: "", enabled: true },
      { id: "w5", on: { kind: "tracker", tracker: "linear", label: "keeper" }, prompt: "", enabled: true },
      { id: "w6", on: { kind: "slack", channels: ["ops"], from: [], every: 30 }, prompt: "", enabled: true },
      { id: "w7", on: { kind: "webhook" }, prompt: "", enabled: true },
    ],
    report: "slack:ops",
    autonomy: "auto",
    propose: true,
  },
  home: "/k/ci",
  calls: [{ id: "c1", state: "pending", source: "you", text: "hi", at: 1 }],
  callsToday: 1,
  next: { w1: "09:00" },
  nextAt: { w1: 1e15, w3: 1e15 },
  lastFired: {},
  wakes: ["mon at 09:00", "when a PR's checks fail", "every hour", "on /keeper in o/r", "when a Linear issue gets the label keeper", "when asked on Slack", "on a signed webhook"],
};

const texts = (root) => descendants(root).map((e) => e.textContent).filter(Boolean);

test("the overview renders the switch and a tile per keeper", () => {
  const sb = sandboxFor([view], []);
  const root = stubEl();
  sb.renderKeepersView(root);
  const t = texts(root);
  assert.ok(t.includes("Keepers"));
  assert.ok(!t.includes("Something wakes it"), "how keepers work is for the empty page");
  assert.ok(t.includes("CI watcher") && t.includes("call due"));
  assert.ok(t.includes("Auto"), "the tile names its autonomy");
  assert.ok(descendants(root).some((e) => e.className === "move-balance"), "the balance over the tiles");
  assert.ok(t.includes("THEIR MOVE") && t.includes("call today"), "tiles grouped by move, the other figures beside the balance");
  assert.ok(t.includes("mon at 09:00") && t.includes("+3"), "the tile lists three wakes and counts the rest");
  assert.ok(t.includes("Recent calls"), "the latest calls across keepers");
  assert.ok(t.some((x) => x.includes(" · you · hi")), "a recent call says where it came from and what it asked");
  assert.ok(t.includes("＋ New keeper…"));
  const before = root.children.length;
  sb.renderKeepersView(root);
  assert.equal(root.children.length, before, "nothing changed: the second paint writes nothing");
});

test("a keeper's page renders its hero, wiring, timeline, calls, files and proposals", async () => {
  const calls = [];
  const sb = sandboxFor([view], calls);
  const root = stubEl();
  // One tab at a time: Activity first, then Setup, then its files.
  const tab = (label) => {
    descendants(root).find((e) => e.tagName === "BUTTON" && e.textContent === label).onclick();
    return texts(root);
  };
  const HERO = ["▶ Call…", "Open session", "Pause", "Edit…", "Remove…", "Activity", "Setup", "Charter & notebook"];
  const SETUP = ["WAKES IT", "ITS WORK GOES", "NEXT 24 HOURS", "SUGGESTED WORK", "Fix it", "＋ Add a wake", "you, when you call it", "replies in Slack ops", "Copy address"];
  sb.renderKeeperTab(root, "ci");
  let t = texts(root);
  for (const want of [...HERO, "CALLS AND WHAT THEY DID"]) assert.ok(t.includes(want), want);
  for (const not of ["WAKES IT", "NOTEBOOK"]) assert.ok(!t.includes(not), `${not} is on another tab`);
  t = tab("Setup");
  for (const want of [...HERO, ...SETUP]) assert.ok(t.includes(want), want);
  assert.ok(!t.includes("CALLS AND WHAT THEY DID"));
  assert.ok(t.some((x) => x.startsWith("suggests work · 1 draft")));
  t = tab("Charter & notebook");
  for (const want of [...HERO, "CHARTER", "NOTEBOOK"]) assert.ok(t.includes(want), want);
  assert.ok(calls.some(([c, a]) => c === "read_keeper_file" && a.file === "charter.md"), "the charter is read inline");
  assert.ok(!t.includes("PROPOSED RULES"), "no block while it proposed nothing");
  assert.ok(t.includes("empty") && t.includes("0 marks"), "the notebook says its size and its marks");
  // A rule it proposed is answered on this tab, and its notebook says when it is too big.
  const ruleCalls = [];
  const ruled = { ...view, ruleProposals: [{ id: "r1", text: "Never review a draft.", why: "asked twice", at: 1 }], notebookBytes: 40 * 1024, marks: 12 };
  const ruleSb = sandboxFor([ruled], ruleCalls);
  ruleSb.state.keeperTab = "files";
  const rulePage = stubEl();
  ruleSb.renderKeeperTab(rulePage, "ci");
  const rt = texts(rulePage);
  for (const want of ["PROPOSED RULES", "1 waiting for you", "Never review a draft.", "Accept", "Decline", "40 KB of 16", "12 marks"]) assert.ok(rt.includes(want), want);
  assert.ok(rt.some((x) => x.startsWith("Why: asked twice")));
  descendants(rulePage).find((e) => e.tagName === "BUTTON" && e.textContent === "Accept").onclick();
  await new Promise((r) => setTimeout(r, 0));
  assert.ok(ruleCalls.some(([c, a]) => c === "answer_keeper_rule" && a.proposal === "r1" && a.accept === true));
  const off = stubEl();
  const offSb = sandboxFor([view], [], { webhooks: false });
  offSb.state.keeperTab = "setup";
  offSb.renderKeeperTab(off, "ci");
  assert.ok(texts(off).includes("WAKES IT"));
  assert.ok(!texts(off).includes("Copy address"), "no webhook address while keeper webhooks are off");
  const gone = stubEl();
  sb.renderKeeperTab(gone, "nope");
  assert.ok(texts(gone).includes("This keeper no longer exists."));
});

test("the sidebar lists each keeper with its state", () => {
  const sb = sandboxFor([view], []);
  sb.renderKeepersList();
  const list = sb.$("keepers-list");
  assert.ok(texts(list).includes("CI watcher"));
  assert.ok(texts(list).includes("1 waiting"));
});

test("an empty list explains what a keeper is", () => {
  const sb = sandboxFor([], []);
  const root = stubEl();
  sb.renderKeepersView(root);
  assert.ok(descendants(root).some((e) => /a session with a job/.test(e.innerHTML || "")));
  const t = texts(root);
  assert.ok(t.includes("Something wakes it") && t.includes("Its work goes somewhere"));
});

test("the editor offers only the agent's choices and every kind of wake row", async () => {
  const sb = sandboxFor([view], []);
  await sb.editKeeperFlow(view);
  const dialog = sb.document.body.children[0];
  const t = texts(dialog);
  assert.ok(t.includes("Edit CI watcher"));
  assert.ok(t.includes("Claude Code") && t.includes("Hermes"));
  const hermes = descendants(dialog).find((e) => e.textContent === "Hermes");
  assert.equal(hermes.disabled, true, "an agent that is not installed is offered disabled");
  assert.ok(t.some((x) => x.startsWith("Auto")) && t.some((x) => x.startsWith("Look only")));
  assert.ok(t.includes("Claude Code: --permission-mode auto"), "the native mode is shown");
  assert.ok(t.includes("Weekdays") && t.includes("Mon"), "the day toggles");
  assert.ok(descendants(dialog).some((e) => (e.className || "") === "keeper-time-btn" && /09:00/.test(e.innerHTML || "")), "the time is a picker button");
  assert.ok(t.includes("＋ Add a wake"));
  assert.ok(descendants(dialog).some((e) => /Can suggest work/.test(e.innerHTML || "")), "the proposals explanation");
  const selects = descendants(dialog).filter((e) => e.tagName === "SELECT");
  assert.ok(selects.length >= 6, "intervals, signals, trackers and limits are choices");
  // What it will do, said once at the top, in plain words.
  assert.ok(t.some((x) => x.startsWith("CI watcher wakes ") && x.includes("runs on Claude Code (Auto)") && x.includes("posts its answers in Slack ops")), "the summary sentence");
  // Each wake says when it fires, and offers a skill to run instead of a prompt.
  assert.ok(t.some((x) => x.startsWith("Fires when someone comments")), "a wake kind explains itself");
  assert.ok(t.filter((x) => x === "Runs").length >= 7, "every wake has a skill picker");
  assert.ok(t.includes("Calls run the skill"), "the keeper's own calls can run a skill");
  // The wakes say which connections they rest on, from the drafts being edited.
  assert.ok(Array.isArray(sb.connNeeds.wakes), "the editor asks what its wakes need");
  assert.deepEqual(sb.connHints, ["slack"]);
});

test("the editor shows how a keeper does its job, and saves it", async () => {
  const calls = [];
  const withJob = { ...view, keeper: { ...view.keeper, job: "1. Read the failing job.\n2. Say why." } };
  const sb = sandboxFor([withJob], calls);
  await sb.editKeeperFlow(withJob);
  const dialog = sb.document.body.children[0];
  assert.ok(texts(dialog).includes("How it does its job"));
  const box = descendants(dialog).find((e) => (e.className || "").includes("keeper-job"));
  assert.equal(box.value, "1. Read the failing job.\n2. Say why.");
  box.value = "1. Say why.";
  box.oninput();
  const save = descendants(dialog).find((e) => e.textContent === "Save" && e.onclick);
  await save.onclick();
  const saved = calls.find(([c]) => c === "save_keeper");
  assert.ok(saved, "it saves");
  assert.equal(saved[1].keeper.job, "1. Say why.");
});

test("the editor says who may call a keeper and what it may do to sessions", async () => {
  const bus = { ...view, keeper: { ...view.keeper, accepts: ["sessions"], tell: "callers", mayStart: true, wakes: [{ id: "h", on: { kind: "hook", event: "tool-failed", cwd: "", tool: "Bash" }, prompt: "", enabled: true }] } };
  const sb = sandboxFor([bus], []);
  await sb.editKeeperFlow(bus);
  const dialog = sb.document.body.children[0];
  const t = texts(dialog);
  for (const label of ["Any session", "Workflow agents", "Other keepers", "No session", "Its callers", "Who else may call it", "May message"]) assert.ok(t.includes(label), label);
  assert.ok(descendants(dialog).some((e) => /Working with other sessions/.test(e.innerHTML || "")), "the folded section");
  assert.ok(descendants(dialog).some((e) => e.tagName === "DETAILS" && e.open), "unfolded when it is in use");
  assert.ok(descendants(dialog).some((e) => /May start sessions/.test(e.innerHTML || "")), "the start switch");
  const multi = descendants(dialog).find((e) => (e.className || "") === "keeper-seg multi");
  const on = multi.children.filter((e) => (e.className || "").includes(" on")).map((e) => e.textContent);
  assert.ok(on.includes("Any session") && !on.includes("Other keepers"), "the chips show who may call it");
  assert.ok(t.some((x) => x.startsWith("Claude Code sessions only")), "a hook wake says which sessions count");
});

test("with teams on, a keeper that may start sessions picks the team they run as", async () => {
  const bus = { ...view, keeper: { ...view.keeper, mayStart: true, startTeam: "old-crew" } };
  const sb = sandboxFor([bus], []);
  sb.teamsEnabled = true;
  sb.state.teamPresets = [{ id: "review-panel" }];
  await sb.editKeeperFlow(bus);
  const dialog = sb.document.body.children[0];
  const sel = descendants(dialog).find((e) => e.tagName === "SELECT" && /session per role/.test(e.title || ""));
  assert.ok(sel, "the start-team pick");
  const labels = sb.optionLabels;
  assert.ok(labels.some((l) => /one session per job/.test(l)));
  assert.ok(labels.some((l) => /as the review-panel team/.test(l)));
  assert.ok(labels.some((l) => /old-crew team \(deleted\)/.test(l)), "a deleted preset stays visible");
  const off = sandboxFor([bus], []);
  await off.editKeeperFlow(bus);
  assert.ok(!descendants(off.document.body.children[0]).some((e) => e.tagName === "SELECT" && /session per role/.test(e.title || "")), "hidden while teams are off");
});

test("one wake edits in its own dialog", async () => {
  const sb = sandboxFor([view], []);
  await sb.editOneWake(view, 0);
  const t = texts(sb.document.body.children[0]);
  assert.ok(t.includes("CI watcher — wake"));
  assert.ok(t.includes("Weekdays"), "the wake's own row");
});

test("an item with no keepers offers to make one", async () => {
  const calls = [];
  const sb = sandboxFor([view], calls);
  await sb.wfKeepersFlow({ project: "p", slug: "a", meta: { title: "A" } });
  assert.deepEqual(calls.map((c) => c[0]), ["keepers_for_item"]);
  assert.equal(JSON.stringify(calls[0][1]), JSON.stringify({ item: "p/a" }));
});

test("the run panel follows a working keeper, then says how each run ended", () => {
  const now = Date.now();
  const step = (dt, doing, done, what, extra = {}) => ({ at: now - dt, kind: "tool", doing, done, what, detail: "", failed: false, ...extra });
  const run = (over) => ({ callId: "", startedAt: now - 60000, endedAt: now - 1000, prompt: "[clash keeper call · you] go", steps: [], skipped: 0, end: "working", error: "", answer: "", todos: [], files: [], started: [], tools: 0, ...over });
  const working = run({
    callId: "c2",
    steps: [step(50000, "Reading", "Read", "charter.md"), step(2000, "Running", "Ran", "`gh pr list`", { detail: "List PRs" })],
    todos: [{ text: "Sweep", state: "done" }, { text: "Start", state: "in-progress" }],
    tools: 2,
  });
  const failed = run({ callId: "c3", startedAt: now - 3600000, endedAt: now - 3600000, end: "failed", error: "You've hit your 5-hour limit" });
  const v = {
    ...view,
    keeper: { ...view.keeper, mayStart: true },
    calls: [
      { id: "c2", state: "sent", source: "you", text: "Sweep now", at: now - 61000, sentAt: now - 60000 },
      { id: "c3", state: "sent", source: "schedule", reason: "every 30 min", text: "Sweep", at: now - 3600000, sentAt: now - 3600000 },
    ],
    runs: [failed, working],
  };
  const sb = sandboxFor([v], []);
  sb.state.sessions = [{ id: "s1", keeper: "ci", status: "Thinking", is_running: true }];
  const root = stubEl();
  sb.renderKeeperTab(root, "ci");
  const panel = root._runBox;
  let t = texts(panel);
  for (const want of ["◐ Working", "Now", "Woken by you", "Sweep now", "List PRs", "`gh pr list`", "Read charter.md", "ITS PLAN · 1 of 2 done", "Sessions it started", "none so far", "Watch its terminal"])
    assert.ok(t.includes(want), want);
  assert.ok(texts(root).some((x) => x.startsWith("✗ Failed · You've hit")), "the feed says how the failed call's run ended");
  // Picking the failed call shows its run, and Latest run comes back.
  const failedCall = descendants(root).find((e) => (e.className || "").includes("has-run") && texts(e).some((x) => x.startsWith("✗ Failed")));
  root._runBox.scrollIntoView = () => {};
  failedCall.onclick({ target: { closest: () => null } });
  t = texts(root._runBox);
  assert.ok(t.includes("This run") && t.includes("You've hit your 5-hour limit"));
  assert.ok(t.some((x) => /limit resets/.test(x)), "it says what to do");
  descendants(root._runBox).find((e) => e.textContent === "Latest run").onclick();
  assert.ok(texts(root._runBox).includes("Now"));
  // A keeper that never ran says what the panel will show.
  const fresh = sandboxFor([{ ...view, runs: [] }], []);
  const r2 = stubEl();
  fresh.renderKeeperTab(r2, "ci");
  assert.ok(texts(r2._runBox).some((x) => x.startsWith("No run yet.")));
});

test("a run's results show on the page, the feed, the tile and the sidebar, each one click from its PR or session", () => {
  const now = Date.now();
  const res = (over) => ({ kind: "pr", ref: "acme/api#1", url: "https://github.com/acme/api/pull/1", title: "Rate limit", did: "approved", outcome: "ok", summary: "", session: "", sessionId: "", sessionLine: "", links: [], ...over });
  const results = [
    res({}),
    res({ ref: "acme/web#7", url: "https://github.com/acme/web/pull/7", title: "Drop cache", did: "started a review of", outcome: "attention", session: "Review web#7", sessionId: "rv7", sessionLine: "waiting for your answer" }),
    res({ ref: "acme/infra#2", url: "", title: "Rotate certs", did: "tried", outcome: "failed", summary: "No checkout of acme/infra." }),
  ];
  const v = {
    ...view,
    keeper: { ...view.keeper, mayStart: true },
    calls: [{ id: "c9", state: "sent", source: "schedule", reason: "every 30 min", text: "Sweep", at: now - 61000, sentAt: now - 60000 }],
    runs: [{ callId: "c9", startedAt: now - 60000, endedAt: now - 30000, prompt: "[clash keeper call · schedule] Sweep", steps: [], skipped: 0, end: "finished", error: "", answer: "Done.", todos: [], files: [], started: [], tools: 3 }],
    started: [{ sid: "rv7", name: "Review web#7", at: now - 40000 }],
    outcomes: [{ callId: "c9", startedAt: now - 60000, at: now - 30000, status: "finished", woke: "every 30 min", summary: "Done.", results, reported: false, line: "approved acme/api#1 +2 more · 2 need you", attention: 1, failed: 1, working: 0 }],
  };
  const sb = sandboxFor([v], []);
  sb.state.sessions = [{ id: "s1", keeper: "ci", status: "Waiting", is_running: true }, { id: "rv7", name: "Review web#7", started_by: "keeper:ci", status: "Prompting", is_running: true }];
  const root = stubEl();
  sb.renderKeeperTab(root, "ci");
  let t = texts(root);
  for (const want of ["WHAT IT DID · 3", "read from its commands", "acme/api#1", "Rate limit", "✓ done", "! needs you", "✗ failed", "No checkout of acme/infra.", "waiting for your answer", "2 need you", "CALLS AND WHAT THEY DID", "Needs you", "SESSIONS IT STARTED"])
    assert.ok(t.some((x) => x.includes(want)), want);
  const headline = texts(root._nowBox)[0];
  assert.ok(headline.startsWith("approved acme/api#1 +2 more") && !/need you/.test(headline), "the headline says what the last run did, the count beside it");
  assert.ok(t.some((x) => x.startsWith("for acme/web#7")), "a started session says what it is for");
  // A PR chip opens the PR; a session chip opens the session.
  descendants(root._runBox).find((e) => String(e.textContent || "").endsWith("acme/api#1")).onclick({ stopPropagation() {} });
  assert.equal(sb.link, "https://github.com/acme/api/pull/1");
  descendants(root._runBox).find((e) => e.textContent === "Review web#7").onclick({ stopPropagation() {} });
  assert.equal(sb.opened, "rv7");
  assert.ok(!descendants(root._runBox).some((e) => e.tagName === "BUTTON" && String(e.textContent || "").endsWith("acme/infra#2")), "a result with no URL is not a link");
  // Needs you: the feed keeps only what waits for the human.
  const feed = root._feedBox;
  descendants(feed).find((e) => e.tagName === "BUTTON" && String(e.textContent || "").startsWith("Needs you")).onclick();
  t = texts(feed);
  const has = (ref) => t.some((x) => x.endsWith(ref));
  assert.ok(has("acme/web#7") && has("acme/infra#2") && !has("acme/api#1"));
  descendants(feed).find((e) => e.tagName === "BUTTON" && String(e.textContent || "").startsWith("All")).onclick();
  // The tile and the sidebar row count them.
  const tiles = stubEl();
  sb.renderKeepersView(tiles);
  assert.ok(texts(tiles).includes("2 need you"));
  sb.renderKeepersList();
  assert.ok(descendants(sb.$("keepers-list")).some((e) => (e.className || "") === "keeper-side-needs" && e.textContent === "2"));
});

test("a failed run offers to run the same call again", async () => {
  const now = Date.now();
  const calls = [];
  const v = {
    ...view,
    calls: [{ id: "c3", state: "sent", source: "schedule", reason: "every 30 min", text: "Sweep the PRs", at: now - 3600000, sentAt: now - 3600000 }],
    runs: [{ callId: "c3", startedAt: now - 3600000, endedAt: now - 3590000, prompt: "[clash keeper call · schedule] Sweep the PRs", steps: [], skipped: 0, end: "failed", error: "boom", answer: "", todos: [], files: [], started: [], tools: 0 }],
  };
  const sb = sandboxFor([v], calls);
  const root = stubEl();
  sb.renderKeeperTab(root, "ci");
  const again = descendants(root._runBox).find((e) => e.textContent === "↻ Run again");
  assert.ok(again, "the button");
  await again.onclick();
  const sent = calls.find(([c]) => c === "recall_keeper_call");
  assert.deepEqual({ ...sent[1] }, { id: "ci", call: "c3" });
});

test("a failed run of an empty call can be run again too", () => {
  const now = Date.now();
  const v = {
    ...view,
    calls: [{ id: "c4", state: "sent", source: "you", reason: "run now", text: "", at: now - 60000, sentAt: now - 60000 }],
    runs: [{ callId: "c4", startedAt: now - 60000, endedAt: now - 50000, prompt: "[clash keeper call · you]", steps: [], skipped: 0, end: "failed", error: "boom", answer: "", todos: [], files: [], started: [], tools: 0 }],
  };
  const sb = sandboxFor([v], []);
  const root = stubEl();
  sb.renderKeeperTab(root, "ci");
  assert.ok(descendants(root._runBox).some((e) => e.textContent === "↻ Run again"));
});

test("a proposed keeper waits in the sidebar, opens its editor pre-filled, and is created only from there", async () => {
  const calls = [];
  const proposal = {
    id: "p1",
    kind: "keeper",
    at: 1,
    by: "session Review bot",
    why: "You re-run CI by hand every morning.",
    notes: ["It asked for full autonomy (no checks at all); it is proposed at Auto — raise it yourself if you mean it."],
    charter: "# CI watcher\n\nI watch CI.",
    keeper: { ...view.keeper, id: "", name: "Morning CI", wakes: [view.keeper.wakes[0]] },
  };
  const sb = sandboxFor([view], calls);
  sb.state.proposals = [proposal, { id: "p2", kind: "team", by: "you", team: { name: "PR review", roles: [] } }];
  sb.renderKeepersList();
  const list = sb.$("keepers-list");
  assert.ok(texts(list).includes("Morning CI") && texts(list).includes("Review"), "it is listed above the keepers");
  assert.ok(texts(list).includes("proposed by session Review bot · 2 min ago"));
  assert.ok(!texts(list).includes("PR review"), "a team proposal waits in TEAMS, not here");
  const row = descendants(list).find((e) => (e.className || "").includes("proposal-row"));
  row.oncontextmenu({ preventDefault() {}, clientX: 0, clientY: 0 });
  assert.equal(JSON.stringify(sb.menu.map((i) => i && i.label)), JSON.stringify(["Review…", null, "Decline…"]));
  // Review: the editor says who proposed it, why, what clash changed, and holds its charter.
  await sb.reviewProposal("p1");
  const dialog = sb.document.body.children.at(-1);
  const t = texts(dialog);
  assert.ok(t.includes("Review Morning CI"));
  assert.ok(t.includes("Proposed by session Review bot") && t.includes(proposal.why));
  assert.ok(t.some((x) => x.startsWith("It asked for full autonomy")));
  const charter = descendants(dialog).find((e) => (e.className || "") === "proposal-charter");
  assert.equal(charter.value, proposal.charter);
  // Created: the keeper is saved, its charter written, the proposal removed.
  await sb.proposalCreated(proposal, { id: "morning-ci", name: "Morning CI" }, "# edited");
  assert.equal(JSON.stringify(calls.filter(([c]) => c === "write_keeper_file").at(-1)[1]), JSON.stringify({ id: "morning-ci", file: "charter.md", text: "# edited" }));
  assert.equal(JSON.stringify(calls.filter(([c]) => c === "remove_proposal").at(-1)[1]), JSON.stringify({ id: "p1" }));
  // A team proposal opens the team editor.
  await sb.reviewProposal("p2");
  assert.equal(sb.teamEditor.opts.proposal.id, "p2");
  assert.equal(sb.teamEditor.opts.isNew, true);
  // Declining asks first: the stub says no, so nothing is removed.
  const removals = calls.filter(([c]) => c === "remove_proposal").length;
  await sb.declineProposal(proposal);
  assert.equal(calls.filter(([c]) => c === "remove_proposal").length, removals);
  await sb.reviewProposal("gone");
});

test("a webhook wake is offered only while keeper webhooks are on", () => {
  const kinds = (settings, wake) => {
    const sb = sandboxFor([view], []);
    const row = sb.wakeEditor(sb.wakeDraft(wake), null, () => {}, settings);
    const select = descendants(row).find((e) => e.options && e.options.some((o) => o.value === "daily"));
    return select.options.map((o) => o.value);
  };
  const daily = { on: { kind: "daily", at: "09:00", days: [] }, prompt: "" };
  assert.ok(!kinds({ webhooks: false }, daily).includes("webhook"));
  assert.ok(kinds({ webhooks: true }, daily).includes("webhook"));
  assert.ok(kinds({ webhooks: false }, { on: { kind: "webhook" }, prompt: "" }).includes("webhook"), "a stored webhook wake stays listed");
});

test("a Slack wake's editor offers the apps it can read, and toggles them", () => {
  const sb = sandboxFor([view], []);
  const d = sb.wakeDraft({ on: { kind: "slack", channels: [], from: [], apps: ["github"], every: 30 }, prompt: "" });
  const row = sb.wakeEditor(d, null, () => {}, SETTINGS);
  const t = texts(row);
  for (const want of ["GitHub", "Linear", "Jira", "Read what these apps send you:"]) assert.ok(t.includes(want), want);
  assert.ok(t.some((x) => /answers nothing there/.test(x)), "no channel: it answers nothing in Slack");
  const linear = descendants(row).find((e) => e.textContent === "Linear" && e.onclick);
  linear.onclick();
  assert.equal(JSON.stringify(d.apps), JSON.stringify(["github", "linear"]));
});

test("a keeper stopped on its usage limit offers to go on with another agent", async () => {
  const calls = [];
  const sb = sandboxFor([view], calls);
  sb.refreshSessions = async () => {};
  sb.state.sessions[0].limit = { message: "You've hit your 5-hour limit · resets 9pm", resetsAt: 0 };
  sb.keeperHarness = [...HARNESS, { agent: "omp", label: "OMP", installed: true, models: [], autonomy: [] }];
  const root = stubEl();
  sb.renderKeeperTab(root, "ci");
  const go = descendants(root).find((e) => e.textContent === "↻ Continue on another agent…");
  assert.ok(go, "the button");
  assert.equal(go.className, "primary");
  assert.notEqual(descendants(root).find((e) => e.textContent === "▶ Call…").className, "primary");
  assert.ok(descendants(root).some((e) => /Stopped on its usage limit: You've hit your 5-hour limit/.test(e.textContent || "")));
  let offered = null;
  sb.uiChoice = async (o) => {
    offered = o.choices;
    return "omp";
  };
  await go.onclick();
  // Only the other agents, the one not installed disabled.
  assert.deepEqual(offered.map((c) => [c.value, !!c.disabled]), [["hermes", true], ["omp", false]]);
  const sent = calls.find(([c]) => c === "continue_keeper_elsewhere");
  assert.deepEqual({ ...sent[1] }, { id: "ci", agent: "omp" });
  // Without a limit: no such button.
  delete sb.state.sessions[0].limit;
  const again = stubEl();
  sb.renderKeeperTab(again, "ci");
  assert.ok(!descendants(again).some((e) => e.textContent === "↻ Continue on another agent…"));
});
