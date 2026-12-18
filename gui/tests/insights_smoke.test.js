// node --test gui/tests/ — smoke-render the Insights page and its actions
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
const MODEL = fs.readFileSync(path.join(__dirname, "..", "dist", "insights.js"), "utf8");
const USAGE_MODEL = fs.readFileSync(path.join(__dirname, "..", "dist", "insights-usage.js"), "utf8");
const USAGE = (() => {
  const root = {};
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "harness", "fixtures.js"), "utf8"), { window: root });
  return root.HarnessFixtures.usage;
})();
const USAGE_LIVE = (() => {
  const root = {};
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "harness", "fixtures.js"), "utf8"), { window: root });
  return root.HarnessFixtures.usageLive;
})();

/// Every function of the Insights section, plus the helpers it borrows.
const FUNCTIONS = [
  "loadInsights",
  "paintInsights",
  "syncInsights",
  "markInsightsSeen",
  "openInsights",
  "closeInsights",
  "toggleInsights",
  "pollInsights",
  "buildInsightsShell",
  "renderInsights",
  "insightsOffEl",
  "insightsSummaryEl",
  "insightsEmptyEl",
  "insightsHistoryEl",
  "insightsStateEl",
  "insightCardEl",
  "runInsightsNow",
  "openInsightsSession",
  "insightsEndRun",
  "insightsOutcome",
  "insightsDismiss",
  "insightsAct",
  "insightsCreateKeeper",
  "insightsStartWorkflow",
  "insightsBuildFeature",
  "insightsClashCheckout",
  "insightsStartItem",
  "insightsInstallSkill",
  "insightsAddInstruction",
  "publishRemoteInsights",
  "insightByIdentity",
  "insightsRemoteAct",
  "streamInsight",
  "insightsItemHome",
  "setInsightsTab",
  "loadInsightsUsage",
  "renderInsightsUsage",
  "usageHeadEl",
  "usageTilesEl",
  "usageSpreadEl",
  "usageColumnsEl",
  "usageTimeEl",
  "setUsageView",
  "setUsageFilter",
  "usageFilterBarEl",
  "usageLiveWanted",
  "stopUsageLive",
  "pollUsageLive",
  "paintUsageLive",
  "usageRhythmEl",
  "usageTableEl",
  "usageSessionsEl",
];
const HELPERS = ["keeperEl", "keeperDialog", "keeperField", "keeperSegmented", "skillFrontmatter", "syncInsightsSettingsUi", "fillInsightsModels", "setInsightsSettings", "modelFieldPicker", "modelPickerEl", "openModelList"];

const DAY = 86400000;
const NOW = Date.now();
const STATUS = {
  enabled: true,
  agent: "claude",
  running: null,
  lastRunAt: NOW - 3 * DAY,
  nextRunAt: NOW + 4 * DAY,
  lastError: null,
  featureRepo: "clash-org/clash",
  runs: [{ runId: "r2", status: "done", startedAt: NOW - 3 * DAY, suggestions: 5, sessionId: "an-1" }],
};
const ev = (count, days, signal) => ({ signal, count, days, examples: ["bump the deps and open a PR", "update dependencies again"] });
const SUGGESTIONS = [
  {
    identity: "keeper:dep-bump",
    key: "dep-bump",
    kind: "keeper",
    title: "A keeper that bumps dependencies on Mondays",
    why: "You asked for dependency updates 7 times in 2 weeks, always on Monday morning.",
    evidence: ev(7, 2, "repeated:12"),
    saves: "about 15 minutes a week",
    confidence: "high",
    runId: "r2",
    keeper: { name: "Dependency bumper", about: "", autonomy: "edits", skill: "", wakes: [{ on: { kind: "daily", at: "09:00", days: [1] }, prompt: "Bump the dependencies and open a draft PR.", skill: "" }] },
  },
  {
    identity: "workflow:flaky-login",
    key: "flaky-login",
    kind: "workflow",
    title: "Fix the flaky login test",
    why: "You re-ran the login test by hand in 5 sessions this week.",
    evidence: ev(5, 4, "command:3"),
    saves: "a re-run a day",
    confidence: "medium",
    runId: "r2",
    workflow: { title: "Fix the flaky login test", description: "It fails about one run in five.", repo_path: "/w/app" },
  },
  {
    identity: "skill:release-notes",
    key: "release-notes",
    kind: "skill",
    title: "A skill that drafts release notes",
    why: "You wrote the same release-notes prompt 4 times.",
    evidence: ev(4, 4, "repeated:2"),
    saves: "10 minutes a release",
    confidence: "high",
    runId: "r2",
    skill: { name: "release-notes", description: "Draft release notes from merged PRs", body: "---\nname: release-notes\ndescription: Draft release notes\n---\n# Release notes\n\nRead the merged PRs." },
  },
  {
    identity: "instruction:fmt-first",
    key: "fmt-first",
    kind: "instruction",
    title: "Tell agents to run cargo fmt before committing",
    why: "You reminded agents to format 6 times.",
    evidence: ev(6, 5, "restated:1"),
    saves: "one reminder a day",
    confidence: "low",
    runId: "r2",
    instruction: { text: "Run cargo fmt before every commit.", scope: "user" },
  },
  {
    identity: "clash-feature:stash-all",
    key: "stash-all",
    kind: "clash-feature",
    title: "Stash every idle session at once",
    why: "You stashed sessions one by one 9 times.",
    evidence: ev(9, 3, "clash:1"),
    saves: "a minute a day",
    confidence: "medium",
    runId: "r2",
    feature: { title: "Stash all idle sessions", problem: "Stashing is one session at a time.", proposal: "A Stash idle button on the section header." },
  },
];
const LIST = { runId: "r2", finishedAt: NOW - 3 * DAY, summary: "You work across two repositories, mostly in the morning.", dropped: 1, suggestions: SUGGESTIONS };
const HARNESS = [
  { agent: "claude", label: "Claude Code", installed: true },
  {
    agent: "omp",
    label: "OMP",
    installed: true,
    models: [
      { value: "", label: "Default", detail: "", group: "" },
      { value: "opus", label: "opus", detail: "OMP model alias", group: "" },
      { value: "openrouter/glm-5", label: "GLM 5", detail: "", group: "openrouter" },
    ],
  },
  { agent: "hermes", label: "Hermes", installed: false },
];

function sandboxFor({ usage = USAGE, live = USAGE_LIVE, checks = null, status = STATUS, list = LIST, keepersOn = true, dialog = null, choice = null, sessions = [], confirm = true, checkout = "/src/clash", workspace = "/w" } = {}) {
  const win = {};
  vm.runInNewContext(AGENTS_JS, { window: win });
  win.setAgents(AGENTS);
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "dist", "status-info.js"), "utf8"), { window: win });
  vm.runInNewContext(MODEL, { window: win });
  vm.runInNewContext(USAGE_MODEL, { window: win });
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "dist", "loader.js"), "utf8"), { window: win });
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "dist", "keepers.js"), "utf8"), { window: win });
  const calls = [];
  const seen = { claimed: [], keeperFlow: null, launches: [], tabs: [], toasts: [], timers: [], opened: [], alerts: [], settings: [], homePicks: 0 };
  const els = {};
  const sandbox = {
    ...win,
    state: { open: new Map(), sessions, settings: {}, homeDir: "/Users/me", insightsStatus: null, insightsList: null, insightsSettings: { enabled: true, days: 14 }, keeperSettings: { enabled: keepersOn } },
    insightsSeenRun: "",
    insightsLoading: null,
    insightsTimer: null,
    insightsSent: null,
    insightsPage: null,
    insightsTab: "suggestions",
    insightsUsage: { days: 0, filter: {}, read: "", report: null, loading: null, error: "", view: "daily", hourDay: "" },
    usageLiveState: { data: null, error: "", timer: null, busy: false, box: null },
    USAGE_LIVE_MS: 5000,
    uiCheckChoice: async ({ items }) => (seen.checkChoice = items, checks),
    closeInbox: () => {},
    closeMachines: () => {},
    document: { createElement: (tag) => stubEl(tag), body: stubEl(), hidden: false },
    $: (id) => {
      if (!els[id]) {
        els[id] = stubEl(id === "set-insights-every" ? "select" : "input");
        els[id].closest = () => stubEl();
      }
      return els[id];
    },
    Option: function (label, value) {
      this.textContent = label;
      this.value = value;
    },
    svgIcon: () => "<svg/>",
    busyButton: async (_b, fn) => fn(),
    hideBrowserWebviews: () => {},
    fitAll: () => {},
    wireBackdropDismiss: () => {},
    renderMarkdown: (e, md) => (e.textContent = md),
    uiDialog: async () => dialog,
    uiChoice: async () => choice,
    uiConfirm: async () => confirm,
    uiAlert: (m) => seen.alerts.push(m),
    flashToast: (m) => seen.toasts.push(m),
    openSettings: (tab) => seen.settings.push(tab),
    saveWorkspaces: () => {},
    syncInbox: () => {},
    setTimeout: (fn, ms) => (seen.timers.push(ms), seen.timers.length),
    clearTimeout: () => {},
    editKeeperFlow: async (view, opts) => (seen.keeperFlow = { view, opts }),
    wfRepoCandidates: () => new Map([["/src/clash/gui", "clash"]]),
    repoBaseName: (p) => String(p).split("/").filter(Boolean).pop() || "",
    pickWorkflowHome: async () => (seen.homePicks++, { project: "picked", repoPath: "" }),
    refreshWorkflows: async () => {},
    openWorkflowTab: (item) => seen.tabs.push(item.slug),
    wfItem: () => null,
    launchWfAgent: async (item, phase, root, branch, opts) => seen.launches.push({ slug: item.slug, phase, root, branch, opts }),
    setKeeperSettings: async (patch) => (sandbox.state.keeperSettings = { ...sandbox.state.keeperSettings, ...patch }),
    loadKeepers: async () => {},
    openKeepersTab: () => seen.opened.push("keepers"),
    keeperHarnessOptions: async () => HARNESS,
    pickDirectory: async () => "/w/app",
    homeDir: "/Users/me",
    openSession: (sid, label, opts) => seen.opened.push([sid, label, opts]),
    claimSession: (sid, i) => seen.claimed.push([sid, i]),
    mainWorkspaceIndex: () => 0,
    refreshSessions: async () => {},
    ws: () => ({ name: "main" }),
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "insights_status") return status;
      if (cmd === "insights_list") return list;
      if (cmd === "insights_usage") {
        if (usage instanceof Error) throw usage.message;
        return usage;
      }
      if (cmd === "insights_usage_live") {
        if (live instanceof Error) throw live.message;
        return live;
      }
      if (cmd === "insights_run") return { runId: "r3", sessionId: "an-2" };
      if (cmd === "insights_install_skill") return `/Users/me/.claude/skills/${args.name}/SKILL.md`;
      if (cmd === "insights_add_instruction") return "/Users/me/.claude/CLAUDE.md";
      if (cmd === "insights_clash_checkout") return checkout && (args.candidates.includes("/w/app") ? null : checkout);
      if (cmd === "get_workflow_workspace") return workspace;
      if (cmd === "create_workflow_item") return { project: args.project, slug: "new-item", meta: { title: args.title } };
      if (cmd === "set_insights_settings") return { enabled: true, days: 14, everyDays: 7, exclude: "", agent: "claude", ...args };
      if (cmd === "get_insights_settings") return { enabled: true, days: 14, everyDays: 7, exclude: "", agent: "claude" };
      return null;
    },
  };
  Object.assign(sandbox, require("../dist/agents.js"));
  vm.createContext(sandbox);
  for (const fn of [...FUNCTIONS, ...HELPERS]) vm.runInContext(extractFunction(APP, fn), sandbox);
  return { sb: sandbox, calls, seen, els };
}

const texts = (root) => descendants(root).map((e) => e.textContent).filter(Boolean);
const button = (root, label) => descendants(root).find((e) => e.tagName === "BUTTON" && e.textContent === label);
const cardOf = (root, title) =>
  descendants(root).find((e) => (e.className || "").startsWith("ins-card ") && descendants(e).some((x) => x.textContent === title));
const page = (sb) => sb.insightsPage;

async function openPage(opts) {
  const ctx = sandboxFor(opts);
  ctx.sb.openInsights();
  await ctx.sb.insightsLoading;
  await new Promise((r) => setImmediate(r));
  return ctx;
}

test("FUNCTIONS covers every function of the Insights section", () => {
  const start = APP.indexOf("// ── Insights ──");
  const end = APP.indexOf("// ── Machines ──");
  assert.ok(start > 0 && end > start, "the section markers exist");
  const declared = [...APP.slice(start, end).matchAll(/^(?:async )?function (\w+)\(/gm)].map((m) => m[1]);
  for (const name of declared) assert.ok(FUNCTIONS.includes(name), `${name} is not smoke-tested`);
});

test("the page shows the summary, the status line and one card per suggestion", async () => {
  const { sb, calls } = await openPage();
  const root = page(sb);
  const t = texts(root);
  assert.ok(calls.some(([c]) => c === "insights_status") && calls.some(([c]) => c === "insights_list"));
  for (const want of ["Insights", "Open session", "Settings…", "Analyze now", "HOW YOU WORK", "You work across two repositories, mostly in the morning."])
    assert.ok(t.includes(want), want);
  assert.ok(t.some((x) => x.startsWith("Last analysis 3 d ago")), "the status line");
  assert.ok(t.some((x) => x.includes("1 unreadable suggestion left out")), "dropped entries are said");
  for (const label of ["Create keeper…", "Start planning", "Install skill…", "Add to CLAUDE.md…", "Build it"])
    assert.ok(button(root, label), label);
  assert.equal(descendants(root).filter((e) => e.tagName === "BUTTON" && e.textContent === "Dismiss…").length, 5);
  assert.equal(descendants(root).filter((e) => e.tagName === "BUTTON" && e.textContent === "Done already").length, 5);
  assert.ok(t.includes("Clear patterns") && t.includes("Likely patterns") && t.includes("Weaker signals"), "grouped by confidence");
  const keeper = cardOf(root, "A keeper that bumps dependencies on Mondays");
  assert.ok(texts(keeper).includes("High confidence") && texts(keeper).includes("7 times on 2 days"));
  assert.ok(descendants(keeper).some((e) => e.tagName === "DETAILS"), "the examples fold away");
  const before = descendants(root).length;
  sb.renderInsights(root);
  assert.equal(descendants(root).length, before, "unchanged data: the repaint writes nothing");
});

test("Insights off explains itself and turns on through the settings path", async () => {
  const { sb, calls } = await openPage({ status: { ...STATUS, enabled: false }, list: { ...LIST, suggestions: [] } });
  const root = page(sb);
  assert.ok(texts(root).includes("Insights is off"));
  assert.equal(button(root, "Analyze now").disabled, true);
  await button(root, "Turn on Insights").onclick();
  assert.ok(calls.some(([c, a]) => c === "set_insights_settings" && a.enabled === true));
});

test("a running analysis disables Analyze now and offers its session", async () => {
  const running = { ...STATUS, running: { runId: "r3", sessionId: "an-2", startedAt: NOW - 120000 } };
  const sessions = [{ id: "an-2", is_running: true, source: "Daemon" }];
  const { sb, seen } = await openPage({ status: running, list: { ...LIST, runId: "r2" }, sessions });
  const root = page(sb);
  const run = button(root, "Analyzing…");
  assert.ok(run && run.disabled, "the button says what is happening");
  assert.ok(texts(root).some((x) => x.startsWith("Analyzing — started 2 min ago")));
  assert.equal(seen.timers.at(-1), 5000, "polled faster while it runs");
  await button(root, "Open session").onclick();
  assert.deepEqual(seen.opened.at(-1).slice(0, 2), ["an-2", "Insights"]);
  assert.deepEqual(seen.claimed.at(-1), ["an-2", 0], "it opens in the main workspace");
});

test("Open session never starts an analyst another process holds, or one that is gone", async () => {
  const running = { ...STATUS, running: { runId: "r3", sessionId: "an-2", startedAt: NOW - 120000 } };
  // `clash insights run` in a terminal: listed, not this window's daemon.
  const cli = await openPage({ status: running, sessions: [{ id: "an-2", is_running: true, source: "Wild" }] });
  const held = button(page(cli.sb), "Open session");
  assert.equal(held.disabled, true, "offered, but not clickable");
  await cli.sb.openInsightsSession();
  assert.equal(cli.seen.opened.length, 0, "nothing is opened");
  assert.ok(cli.seen.toasts.at(-1).includes("clash insights run"), "it says where the run is");
  // A finished run whose session is no longer listed: nothing to open.
  const gone = await openPage();
  await gone.sb.openInsightsSession();
  assert.equal(gone.seen.opened.length, 0);
  // A finished run's stopped analyst is reopened to discuss it.
  const done = await openPage({ sessions: [{ id: "an-1", is_running: false, source: "Unknown" }] });
  await button(page(done.sb), "Open session").onclick();
  assert.equal(done.seen.opened.at(-1)[0], "an-1");
});

test("an analysis started here opens before it is listed", async () => {
  const { sb, seen } = await openPage();
  await sb.runInsightsNow(button(page(sb), "Analyze now"));
  assert.deepEqual(seen.claimed.at(-1), ["an-2", 0], "claimed by the main workspace at once");
  sb.state.insightsStatus = { ...STATUS, running: { runId: "r3", sessionId: "an-2", startedAt: NOW, here: true } };
  await sb.openInsightsSession();
  assert.equal(seen.opened.at(-1)[0], "an-2");
});

test("End run stops the analysis in flight, after asking", async () => {
  const running = { ...STATUS, running: { runId: "r3", sessionId: "an-2", startedAt: NOW - 120000 } };
  const no = await openPage({ status: running, confirm: false });
  await button(page(no.sb), "End run").onclick();
  assert.ok(!no.calls.some(([c]) => c === "insights_end_run"), "cancelled: nothing ends");
  const { sb, calls, seen } = await openPage({ status: running });
  await button(page(sb), "End run").onclick();
  assert.deepEqual({ ...calls.find(([c]) => c === "insights_end_run")[1] }, { runId: "r3" });
  assert.ok(seen.toasts.includes("Analysis ended"));
});

test("Analyze now starts a run and polls", async () => {
  const { sb, calls, seen } = await openPage();
  await sb.runInsightsNow(button(page(sb), "Analyze now"));
  assert.ok(calls.some(([c, a]) => c === "insights_run" && a.cols === 120 && a.rows === 40));
  assert.ok(seen.toasts.some((m) => m.startsWith("Analysis started")));
});

test("a keeper suggestion opens the editor filled in and is acted on once saved", async () => {
  const { sb, calls, seen } = await openPage();
  await button(cardOf(page(sb), "A keeper that bumps dependencies on Mondays"), "Create keeper…").onclick();
  const { view, opts } = seen.keeperFlow;
  assert.equal(view.keeper.id, "", "a new keeper");
  assert.equal(view.keeper.name, "Dependency bumper");
  assert.equal(view.keeper.wakes[0].on.days[0], "mon");
  assert.ok(!calls.some(([c]) => c === "insights_outcome"), "nothing is recorded before the save");
  await opts.onSaved({ id: "dependency-bumper" });
  assert.ok(calls.some(([c, a]) => c === "insights_outcome" && a.identity === "keeper:dep-bump" && a.outcome === "acted"));
  assert.ok(!sb.state.insightsList.suggestions.some((s) => s.identity === "keeper:dep-bump"), "the card leaves the page");
});

test("with keepers off, a keeper suggestion asks first", async () => {
  const { sb, seen } = await openPage({ keepersOn: false, choice: "page" });
  await sb.insightsAct(SUGGESTIONS[0]);
  assert.equal(seen.keeperFlow, null, "the editor waits");
  assert.ok(seen.opened.includes("keepers"));
  const on = await openPage({ keepersOn: false, choice: "on" });
  await on.sb.insightsAct(SUGGESTIONS[0]);
  assert.equal(on.sb.state.keeperSettings.enabled, true);
  assert.ok(on.seen.keeperFlow, "then the editor opens");
});

test("Start planning creates the item where it was drafted and starts planning, no dialogs", async () => {
  const { sb, calls, seen } = await openPage();
  await sb.insightsAct(SUGGESTIONS[1]);
  const [, args] = calls.find(([c]) => c === "create_workflow_item");
  assert.deepEqual({ ...args }, {
    project: "app",
    title: "Fix the flaky login test",
    repoPath: "/w/app",
    mode: "full",
    plan: null,
    planFile: null,
    description: "It fails about one run in five.",
  });
  assert.ok(calls.some(([c, a]) => c === "insights_outcome" && a.identity === "workflow:flaky-login" && a.outcome === "acted"));
  assert.deepEqual(seen.tabs, ["new-item"], "the item opens");
  const [launch] = seen.launches;
  assert.equal(launch.phase, "plan");
  assert.deepEqual({ ...launch.opts }, { agent: null, interactive: false, home: { name: "main" } }, "no agent picker, no opening question");
  assert.ok(seen.toasts.some((m) => m.includes("is planning")));
  assert.equal(seen.homePicks, 0);
});

test("a workflow draft with no folder goes to the workspace, else asks where", async () => {
  const noRepo = { ...SUGGESTIONS[1], workflow: { title: "t", description: "" } };
  const ws = await openPage();
  await ws.sb.insightsAct(noRepo);
  const [, args] = ws.calls.find(([c]) => c === "create_workflow_item");
  assert.equal(args.project, "w");
  assert.equal(args.repoPath, "");
  const none = await openPage({ workspace: "" });
  await none.sb.insightsAct(noRepo);
  assert.equal(none.seen.homePicks, 1, "no workspace set: it asks");
  assert.equal(none.calls.find(([c]) => c === "create_workflow_item")[1].project, "picked");
});

test("Build it starts a planned item in clash's own checkout, never an issue", async () => {
  const { sb, calls, seen } = await openPage();
  const card = cardOf(page(sb), "Stash every idle session at once");
  await button(card, "Build it").onclick();
  const [, look] = calls.find(([c]) => c === "insights_clash_checkout");
  assert.deepEqual([...look.candidates], ["/src/clash/gui"], "the folders the GUI knows");
  const [, args] = calls.find(([c]) => c === "create_workflow_item");
  assert.equal(args.repoPath, "/src/clash");
  assert.equal(args.project, "clash");
  assert.equal(args.title, "Stash all idle sessions");
  assert.ok(args.description.includes("## Proposal") && args.description.includes("A Stash idle button"));
  assert.equal(seen.launches[0].phase, "plan");
  assert.ok(calls.some(([c, a]) => c === "insights_outcome" && a.identity === "clash-feature:stash-all" && a.outcome === "acted"));
  assert.ok(!calls.some(([c]) => c === "open_external"), "no GitHub issue");
});

test("Build it with no checkout found asks for the folder, and refuses a wrong one", async () => {
  const declined = await openPage({ checkout: null, confirm: false });
  await declined.sb.insightsAct(SUGGESTIONS[4]);
  assert.ok(!declined.calls.some(([c]) => c === "create_workflow_item"), "cancelled: nothing is created");
  const wrong = await openPage({ checkout: null });
  await wrong.sb.insightsAct(SUGGESTIONS[4]);
  assert.ok(wrong.seen.alerts.at(-1).includes("is not a checkout of clash-org/clash"));
  assert.equal(wrong.seen.launches.length, 0);
});

test("a skill suggestion previews the SKILL.md and installs it for the chosen agent", async () => {
  const { sb, calls, seen } = await openPage();
  await sb.insightsAct(SUGGESTIONS[2]);
  const dialog = sb.document.body.children.at(-1);
  const t = texts(dialog);
  assert.ok(t.includes("Install the skill “release-notes”"));
  assert.ok(t.includes("Preview") && t.includes("SKILL.md source"));
  assert.equal(button(dialog, "Hermes").disabled, true, "an agent that is not installed is offered disabled");
  assert.ok(t.some((x) => x.startsWith("Written to Claude Code's skills folder")));
  button(dialog, "OMP").onclick();
  assert.ok(texts(dialog).some((x) => x.startsWith("Written to OMP's skills folder")), "the note follows the pick");
  await button(dialog, "Install").onclick();
  const [, args] = calls.find(([c]) => c === "insights_install_skill");
  assert.deepEqual({ ...args }, { agent: "omp", name: "release-notes", body: SUGGESTIONS[2].skill.body });
  assert.ok(seen.toasts.some((m) => m.includes("/release-notes/SKILL.md")));
  assert.ok(calls.some(([c, a]) => c === "insights_outcome" && a.outcome === "acted"));
});

test("an instruction suggestion shows its target and appends on confirm", async () => {
  const { sb, calls } = await openPage();
  await sb.insightsAct(SUGGESTIONS[3]);
  const dialog = sb.document.body.children.at(-1);
  assert.ok(texts(dialog).includes("Appends to") && texts(dialog).includes("~/.claude/CLAUDE.md"), "the target is named");
  await button(dialog, "Append").onclick();
  const [, args] = calls.find(([c]) => c === "insights_add_instruction");
  assert.deepEqual({ ...args }, { scope: "user", project: null, text: "Run cargo fmt before every commit." });
  // One project: the target follows the folder, and an empty one is refused.
  await sb.insightsAct({ ...SUGGESTIONS[3], instruction: { text: "x", scope: "project" } });
  const second = sb.document.body.children.at(-1);
  assert.ok(texts(second).includes("Pick the project whose CLAUDE.md gets the line"));
  await button(second, "Append").onclick();
  assert.equal(calls.filter(([c]) => c === "insights_add_instruction").length, 1, "nothing appended without a project");
});

test("Dismiss records the reason; cancelling records nothing; Done already is one click", async () => {
  const cancelled = await openPage({ dialog: null });
  await cancelled.sb.insightsDismiss(SUGGESTIONS[1]);
  assert.ok(!cancelled.calls.some(([c]) => c === "insights_outcome"));
  const { sb, calls } = await openPage({ dialog: "  we already have a test owner  " });
  await button(cardOf(page(sb), "Fix the flaky login test"), "Dismiss…").onclick();
  const [, args] = calls.find(([c]) => c === "insights_outcome");
  assert.deepEqual({ ...args }, { identity: "workflow:flaky-login", outcome: "dismissed", reason: "we already have a test owner" });
  await button(cardOf(page(sb), "Stash every idle session at once"), "Done already").onclick();
  assert.ok(calls.some(([c, a]) => c === "insights_outcome" && a.identity === "clash-feature:stash-all" && a.outcome === "done" && a.reason === null));
});

test("new suggestions stay news until the page has shown them", async () => {
  const { sb } = sandboxFor();
  await sb.loadInsights(true);
  sb.paintInsights();
  assert.equal(sb.state.insightsNew.count, 5);
  sb.openInsights();
  await sb.insightsLoading;
  await new Promise((r) => setImmediate(r));
  assert.equal(sb.insightsSeenRun, "r2");
  assert.equal(sb.state.insightsNew, null);
});

test("the page is put away by its button, and stops polling", async () => {
  const { sb, els } = await openPage();
  assert.equal(page(sb), els["insights-page-body"]);
  sb.toggleInsights();
  assert.equal(page(sb), null);
  assert.equal(els["insights-page-body"].innerHTML, "");
  sb.pollInsights();
  assert.equal(sb.insightsTimer, null);
});

test("the new suggestions are pushed to the phone, startable only where no folder is asked for", async () => {
  const { sb, calls } = sandboxFor();
  await sb.loadInsights(true);
  sb.paintInsights();
  await new Promise((r) => setImmediate(r));
  const pushed = calls.filter(([c]) => c === "set_remote_insights");
  assert.equal(pushed.length, 1);
  const { news } = pushed[0][1];
  assert.equal(news.runId, "r2");
  assert.equal(news.items.length, 5);
  assert.ok(news.items.every((it) => !("page" in it)));
  const remote = Object.fromEntries(news.items.map((it) => [it.kind, it.remote]));
  assert.deepEqual(remote, { keeper: false, workflow: true, skill: false, instruction: false, "clash-feature": true });
  // Painting the same list again sends nothing.
  sb.paintInsights();
  await new Promise((r) => setImmediate(r));
  assert.equal(calls.filter(([c]) => c === "set_remote_insights").length, 1);
});

test("a stream card decides a suggestion as the page's card does", async () => {
  const { sb, calls, seen } = sandboxFor({ dialog: null });
  await sb.loadInsights(true);
  const id = (kind) => sb.state.insightsList.suggestions.find((x) => x.kind === kind).identity;
  // A dismissal cancelled in its dialog decides nothing.
  const skill = id("skill");
  assert.equal(await sb.streamInsight("dismiss", skill), false);
  assert.equal(await sb.streamInsight("done", skill), true);
  assert.deepEqual({ ...calls.find(([c]) => c === "insights_outcome")[1] }, { identity: skill, outcome: "done", reason: null });
  assert.equal(await sb.streamInsight("act", id("workflow")), true);
  assert.deepEqual(seen.launches.map((l) => l.phase), ["plan"]);
  await assert.rejects(() => sb.streamInsight("done", "skill:gone"));
});

test("a phone's start runs only where no folder has to be picked", async () => {
  const { sb, calls, seen } = sandboxFor({ checkout: null });
  await sb.loadInsights(true);
  const of = (kind) => sb.state.insightsList.suggestions.find((x) => x.kind === kind);
  await sb.insightsRemoteAct(of("clash-feature"));
  assert.equal(calls.some(([c]) => c === "create_workflow_item"), false);
  assert.match(seen.toasts[0], /its folder has to be picked/);
  await sb.insightsRemoteAct(of("workflow"));
  assert.ok(calls.some(([c]) => c === "create_workflow_item"));
});

test("Settings → Insights fills in, and a change reaches the page", async () => {
  const { sb, els, calls, seen } = sandboxFor();
  sb.syncInsightsSettingsUi({ enabled: true, days: 21, everyDays: 10, exclude: "~/personal", agent: "omp" });
  assert.equal(els["set-insights-days"].value, "21");
  assert.equal(els["set-insights-every"].value, "10");
  assert.ok(els["set-insights-every"].children.some((o) => o.textContent === "Every 10 days"), "a stored value off the presets is kept");
  assert.equal(els["set-insights-exclude"].value, "~/personal");
  assert.equal(els["set-insights-agent"].value, "omp");
  // The model list is the chosen agent's, by provider, the saved one selected.
  sb.state.insightsSettings = { enabled: true, agent: "omp", model: "opus" };
  await sb.fillInsightsModels(sb.state.insightsSettings);
  // The field stays (hidden) and the model picker beside it shows the saved one.
  const model = els["set-insights-model"];
  assert.equal(model.value, "opus");
  assert.equal(model.followers[0], model._picker);
  assert.equal(model._picker.children[0].textContent, "opus");
  await sb.setInsightsSettings({ everyDays: 0 });
  assert.ok(calls.some(([c, a]) => c === "set_insights_settings" && a.everyDays === 0));
  assert.ok(calls.some(([c]) => c === "insights_status"), "the page follows the change");
  assert.equal(seen.alerts.length, 0);
});

// ── Usage ───────────────────────────────────────────────────────────

async function openUsage(opts) {
  const ctx = await openPage(opts);
  ctx.sb.setInsightsTab("usage");
  await ctx.sb.insightsUsage.loading;
  await new Promise((r) => setImmediate(r));
  return ctx;
}

test("the Usage tab reads the figures once and shows every part", async () => {
  const { sb, calls } = await openUsage();
  const root = page(sb);
  const t = texts(root);
  assert.deepEqual(calls.filter(([c]) => c === "insights_usage").map(([, a]) => a.days), [14], "the settings' period, read once");
  for (const want of ["Sessions", "64", "Working time", "31 h 00 min", "Cost at list prices", "$171", "Paid through", "91%"])
    assert.ok(t.includes(want), want);
  for (const want of ["Per session", "Median", "$0.81", "$41.30", "Over time", "Daily", "Hourly", "Live", "By agent CLI", "By provider", "Subscription or API", "By model", "By project", "By kind of work", "Workflow rounds by job", "Tools agents used most", "When you work", "Costliest sessions", "Cheapest sessions", "Longest sessions"])
    assert.ok(t.includes(want), want);
  assert.ok(t.some((x) => x.includes("local/qwen")), "an unpriced model is named");
  for (const label of ["Analyze now", "End run", "Open session"]) assert.ok(button(root, label).classList.contains("hidden"), `${label} is the other tab's`);
  assert.ok(button(root, "Usage").classList.contains("on") && !button(root, "Suggestions").classList.contains("on"), "the switch shows the open tab");
  assert.ok(!button(root, "Refresh").classList.contains("hidden"));
  const before = descendants(root).length;
  sb.renderInsights(root);
  assert.equal(descendants(root).length, before, "unchanged figures: the repaint writes nothing");
});

test("Usage works with Insights off, and going back shows the suggestions again", async () => {
  const { sb } = await openUsage({ status: { ...STATUS, enabled: false } });
  const root = page(sb);
  assert.ok(texts(root).includes("By model") && !texts(root).includes("Insights is off"));
  sb.setInsightsTab("suggestions");
  assert.ok(texts(root).includes("Insights is off") && !texts(root).includes("By model"));
  assert.ok(button(root, "Refresh").classList.contains("hidden"));
});

test("a new period reads again; the same one does not", async () => {
  const { sb, calls } = await openUsage();
  const reads = () => calls.filter(([c]) => c === "insights_usage").map(([, a]) => a.days);
  await sb.loadInsightsUsage(14);
  assert.deepEqual(reads(), [14]);
  await sb.loadInsightsUsage(30);
  assert.deepEqual(reads(), [14, 30]);
  await sb.loadInsightsUsage(30, true);
  assert.deepEqual(reads(), [14, 30, 30], "Refresh reads again");
});

test("a failed read says why; an empty period says so", async () => {
  const failed = await openUsage({ usage: new Error("no transcripts folder") });
  assert.ok(texts(page(failed.sb)).some((x) => x.includes("no transcripts folder")));
  const empty = await openUsage({ usage: { ...USAGE, totals: { ...USAGE.totals, sessions: 0 } } });
  assert.ok(texts(page(empty.sb)).includes("Nothing in this period"));
});

test("a costly session still listed opens on a click", async () => {
  const { sb, seen } = await openUsage({ sessions: [{ id: "u2", is_running: false }] });
  const rows = descendants(page(sb)).filter((e) => (e.className || "") === "usage-session");
  const listed = rows.filter((e) => e.tagName === "BUTTON");
  assert.equal(listed.length, 1, "only the session the sidebar lists");
  listed[0].onclick();
  assert.deepEqual(seen.opened.pop().slice(0, 2), ["u2", "Billing export"]);
});

// Through JSON: the filters are built in the sandbox's realm.
const usageReads = (calls) => calls.filter(([c]) => c === "insights_usage").map(([, a]) => JSON.parse(JSON.stringify(a.filter)));
const settle = async (sb) => {
  await sb.insightsUsage.loading;
  await new Promise((r) => setImmediate(r));
};

test("a billing pill filters the figures, its chip and Clear take it off", async () => {
  const { sb, calls } = await openUsage();
  const root = page(sb);
  assert.deepEqual(usageReads(calls)[0], { billing: [], agent: [], provider: [], model: [], project: [], kind: [], workspace: [] }, "the first read keeps everything");
  for (const want of ["Billing", "Agent CLI", "Subscription", "API", "Claude Code", "OMP"]) assert.ok(texts(root).includes(want), want);
  button(root, "API").onclick();
  await settle(sb);
  assert.deepEqual(usageReads(calls).pop().billing, ["api"]);
  assert.ok(button(root, "API").classList.contains("on") && !button(root, "All").classList.contains("on"));
  const chip = button(root, "Billing: API ×");
  assert.ok(chip, "the filter in force has a chip");
  button(root, "Subscription").onclick();
  await settle(sb);
  assert.deepEqual(usageReads(calls).pop().billing, [], "every value ticked is no filter at all");
  button(root, "Claude Code").onclick();
  await settle(sb);
  button(page(sb), "Clear filters").onclick();
  await settle(sb);
  assert.deepEqual(usageReads(calls).pop(), { billing: [], agent: [], provider: [], model: [], project: [], kind: [], workspace: [] });
});

test("a picker filters on the values ticked, and a breakdown row filters on a click", async () => {
  const { sb, calls, seen } = await openUsage({ checks: ["claude-opus-5-5"] });
  const root = page(sb);
  const picks = descendants(root).filter((e) => e.tagName === "BUTTON" && (e.className || "").includes("usage-filter-pick"));
  assert.equal(picks.length, 5, "provider, model, project, kind of work, workspace");
  await picks[1].onclick();
  await settle(sb);
  assert.ok(seen.checkChoice.every((i) => i.checked), "with no filter every value starts ticked");
  assert.deepEqual(usageReads(calls).pop().model, ["claude-opus-5-5"]);
  const row = descendants(page(sb)).find((e) => e.tagName === "BUTTON" && (e.className || "").startsWith("usage-row") && texts(e).includes("~/code/app"));
  row.onclick();
  await settle(sb);
  const f = usageReads(calls).pop();
  assert.deepEqual([f.model, f.project], [["claude-opus-5-5"], ["~/code/app"]], "filters on two dimensions add up");
  const tools = descendants(page(sb)).filter((e) => (e.className || "").startsWith("usage-row") && texts(e).includes("Bash"));
  assert.ok(tools.length && tools.every((e) => e.tagName !== "BUTTON"), "a tool is no value a filter names");
});

test("an empty filtered period says so and keeps the bar to take the filter off", async () => {
  const { sb } = await openUsage({ usage: { ...USAGE, totals: { ...USAGE.totals, sessions: 0 } } });
  sb.insightsUsage.filter = sb.usageFilterOf({ billing: ["api"] });
  sb.renderInsights(page(sb));
  assert.ok(texts(page(sb)).includes("Nothing matches the filter"));
  assert.ok(button(page(sb), "Clear filters"));
});

test("a day opens hour by hour, and the arrows step through the period", async () => {
  const { sb } = await openUsage();
  const root = page(sb);
  const dayCols = descendants(root).filter((e) => e.tagName === "BUTTON" && (e.className || "").startsWith("usage-col"));
  assert.equal(dayCols.length, USAGE.days.length, "a column per day, each a button");
  const busy = USAGE.days.filter((d) => d.sessions).pop();
  descendants(root).find((e) => e.tagName === "BUTTON" && e.className === "usage-day-row").onclick();
  assert.equal(sb.insightsUsage.view, "hourly");
  assert.equal(sb.insightsUsage.hourDay, busy.date, "the newest day with work is the first row");
  const hours = descendants(page(sb)).find((e) => (e.className || "") === "usage-cols hours24");
  assert.equal(hours.children.length, 24);
  assert.ok(hours.children.some((c) => (c.title || "").includes("tokens")), "the day's hours have figures");
  button(page(sb), "‹").onclick();
  assert.notEqual(sb.insightsUsage.hourDay, busy.date);
  assert.ok(button(page(sb), "Daily"));
});

test("the live view reads the last hour on its own, filtered, and stops when left", async () => {
  const { sb, calls, seen } = await openUsage({ sessions: [{ id: "u1", is_running: true }] });
  sb.insightsUsage.filter = sb.usageFilterOf({ agent: ["claude"] });
  sb.setUsageView("live");
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));
  const live = calls.filter(([c]) => c === "insights_usage_live");
  assert.ok(live.length >= 1 && live.every(([, a]) => a.filter.agent[0] === "claude"), "the live read carries the filter");
  const t = texts(page(sb));
  for (const want of ["Last 5 minutes", "Pace", "Last hour", "Spending now", "Minute by minute", "Auth refactor · implement", "Glm migration notes"]) assert.ok(t.includes(want), want);
  const minutes = descendants(page(sb)).find((e) => (e.className || "") === "usage-cols minutes");
  assert.equal(minutes.children.length, 60);
  assert.ok((minutes.children[59].className || "").includes("now"), "the minute in progress is marked");
  assert.ok(seen.timers.includes(5000), "the next read is scheduled");
  const open = descendants(sb.usageLiveState.box).filter((e) => e.tagName === "BUTTON" && (e.className || "").startsWith("usage-session"));
  assert.equal(open.length, 1, "only the session the sidebar lists opens");
  sb.setInsightsTab("suggestions");
  assert.equal(sb.usageLiveState.box, null, "leaving the tab stops the live view");
  assert.equal(sb.usageLiveWanted(), false);
});

test("a failed live read says why", async () => {
  const { sb } = await openUsage({ live: new Error("no projects folder") });
  sb.setUsageView("live");
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));
  assert.ok(texts(page(sb)).some((x) => x.includes("no projects folder")));
});
