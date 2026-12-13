// node --test gui/tests/ — smoke-run the Teams section of app.js against a
// stub DOM: the page in each of its states, the editor, the start dialog, a
// running team's tab and Inspector card, the guard and the poll. The whole
// section runs, so a name that is not in scope fails here rather than at
// click time in a webview with no console; the last test checks that every
// function of the section was called.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { AGENTS, AGENTS_JS } = require("./agents-fixture.js");
const { extractFunction, stubEl, descendants } = require("./extract-fn.js");

const APP = require("./app-src").appSource();
const MODEL = fs.readFileSync(path.join(__dirname, "..", "dist", "teams.js"), "utf8");
const START = APP.indexOf("// ── Teams ──");
const END = APP.indexOf("// ── Insights ──");
const SECTION = APP.slice(START, END);
const DECLARED = [...SECTION.matchAll(/^(?:async )?function (\w+)\(/gm)].map((m) => m[1]);
const HELPERS = ["keeperEl", "keeperDialog", "keeperSection", "keeperField", "keeperSegmented"];
const called = new Set();

const ROLES = [
  { name: "backend", description: "Server side.", model: "sonnet", effort: "", tools: [], disallowedTools: [], color: "blue", owns: ["src/server/**"], instructions: "You are backend." },
  { name: "reviewer", description: "Reviews.", model: "", effort: "high", tools: ["Read"], disallowedTools: [], color: "purple", owns: [], instructions: "" },
];
const PRESET = {
  id: "feature-crew",
  name: "Feature crew",
  about: "Implementers and a reviewer.",
  scope: "project",
  project: "/src/clash",
  roles: ROLES,
  prompts: [
    { id: "build", label: "Build a feature", text: "Build it." },
    { id: "fix", label: "Fix a bug", text: "Fix it." },
  ],
  gate: { backend: "cargo test" },
  localOnly: true,
};
const TEMPLATES = [
  { ...PRESET, project: "", gate: {}, localOnly: false },
  { id: "debug-squad", name: "Debug squad", about: "Competing hypotheses.", scope: "project", project: "", roles: ROLES.slice(0, 1), prompts: [], gate: {}, localOnly: false },
];
const LEAD = { id: "s1", name: "crew lead", status: "Thinking", is_running: true, team: "feature-crew", teammates: 2 };
const LIVE = {
  team: { name: "session-1", leadSessionId: "s1", createdAt: Date.now() - 600000, preset: "feature-crew" },
  members: [
    { name: "team-lead", agentType: "team-lead", model: "", color: "", lead: true, isActive: true, joinedAt: 0, backendType: "" },
    { name: "backend", agentType: "feature-crew-backend", model: "sonnet", color: "blue", lead: false, isActive: true, joinedAt: Date.now() - 500000, backendType: "in-process" },
    { name: "reviewer", agentType: "feature-crew-reviewer", model: "", color: "purple", lead: false, isActive: false, joinedAt: 0, backendType: "in-process",
      task: "Review the API", steps: 9,
      run: { startedAt: Date.now() - 300000, endedAt: Date.now() - 60000, prompt: "Review it", steps: [{ at: Date.now() - 200000, doing: "Running", done: "Ran", what: "`ls`", detail: "List files" }], skipped: 0, end: "finished", answer: "**Fine.**", tools: 1 } },
  ],
  tasks: [
    { id: "1", subject: "API", description: "", activeForm: "", owner: "backend", status: "completed", blocks: ["2"], blockedBy: [] },
    { id: "2", subject: "Review the API", description: "Read it", activeForm: "Reviewing", owner: "reviewer", status: "in_progress", blocks: [], blockedBy: ["1"] },
    { id: "3", subject: "Docs", description: "", activeForm: "", owner: "", status: "pending", blocks: [], blockedBy: ["2"] },
  ],
  messages: [
    { from: "backend", to: "team-lead", at: new Date().toISOString(), text: "API done", summary: "", read: true, event: "", color: "blue" },
    { from: "reviewer", to: "team-lead", at: new Date().toISOString(), text: "", summary: "wants its plan approved", read: false, event: "plan-approval-request", color: "purple" },
  ],
  needsYou: [{ kind: "plan", text: "reviewer waits for its plan to be approved", from: "reviewer" }],
  orphaned: false,
};

function sandboxFor({ settings = { enabled: true }, presets = [{ ...PRESET, install: "outdated" }], sessions = [LEAD], live = LIVE, fail = {}, choice = true, path: picked = "/w/app" } = {}) {
  const win = {};
  vm.runInNewContext(AGENTS_JS, { window: win });
  win.setAgents(AGENTS);
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "..", "dist", "status-info.js"), "utf8"), { window: win });
  vm.runInNewContext(MODEL, { window: win });
  const calls = [];
  const seen = { toasts: [], alerts: [], settings: [], opened: [], choices: [], menus: [], timers: [], closed: 0 };
  const els = {};
  const body = stubEl("body");
  const sandbox = {
    ...win,
    console: { error: () => {} },
    renderMarkdown: (el, md) => (el.textContent = md),
    Date,
    JSON,
    Promise,
    state: { open: new Map(), sessions, settings: { defaultCwd: "/home/me" }, detailsFor: null },
    document: { createElement: (tag) => stubEl(tag), createTextNode: (t) => Object.assign(stubEl("#text"), { textContent: t }), body, hidden: false },
    $: (id) => {
      if (!els[id]) {
        els[id] = stubEl(id.startsWith("set-teams-enabled") ? "input" : "div");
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
    uiChoice: async (opts) => (seen.choices.push(opts), choice),
    uiConfirm: async () => true,
    uiAlert: (m) => seen.alerts.push(m),
    uiPathPrompt: async () => picked,
    flashToast: (m) => seen.toasts.push(m),
    flashActionToast: (m, acts) => seen.toasts.push([m, acts.map((a) => a.label)]),
    openSettings: (t) => seen.settings.push(t),
    closeSettings: () => seen.closed++,
    settingsOpen: () => true,
    syncSettingsNavState: () => {},
    showContextMenu: (_x, _y, items) => seen.menus.push(items),
    pickDirectory: async () => "/w/picked",
    openSession: (sid, label, opts) => seen.opened.push([sid, label, opts]),
    refreshSessions: async () => {},
    dropTerminal: () => {},
    ws: () => ({ name: "main" }),
    displayName: (s) => s.name,
    statusClass: () => "thinking",
    detailsShown: () => true,
    syncInbox: () => {},
    applySidebarLayout: () => (seen.layouts = (seen.layouts || 0) + 1),
    reapplySectionHeights: () => {},
    applySectionHeight: () => {},
    syncSidebarRail: () => (seen.rails = (seen.rails || 0) + 1),
    saveWorkspaces: () => {},
    proposalsOf: () => [],
    keeperHarnessOptions: async () => [
      { agent: "claude", installed: true, models: [{ value: "", label: "Default" }, { value: "opus", label: "Opus" }] },
      { agent: "omp", installed: true, models: [{ value: "", label: "Default" }, { value: "gpt-5", label: "gpt-5" }] },
    ],
    appendProposalRows: () => {},
    setTimeout: (fn, ms) => (seen.timers.push(ms), seen.timers.length),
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
      if (fail[cmd]) throw new Error(fail[cmd]);
      if (cmd === "teams_settings") return settings;
      if (cmd === "set_teams_enabled") return void (settings.enabled = args.enabled);
      if (cmd === "team_presets") return presets;
      if (cmd === "team_templates") return TEMPLATES;
      if (cmd === "team_preset_save") return args.preset;
      if (cmd === "team_adopt") return { preset: { ...PRESET, id: "", name: "app", project: args.project }, notes: ["skills: a teammate ignores it"] };
      if (cmd === "team_install")
        return args.overwriteEdited === null
          ? { needsDecision: true, edited: ["/src/clash/.claude/agents/feature-crew-backend.md"], written: [], removed: [], kept: [] }
          : { needsDecision: false, edited: [], written: ["a.md"], removed: [], kept: ["b.md"] };
      if (cmd === "team_uninstall" || cmd === "team_preset_delete") return { needsDecision: false, edited: [], written: [], removed: ["a.md"], kept: [] };
      if (cmd === "team_start") return { sessionId: "s9" };
      if (cmd === "team_live") return live;
      if (cmd === "team_guard") return { activeTeammates: 3 };
      if (cmd === "team_send") return null;
      return null;
    },
  };
  Object.assign(sandbox, require("../dist/agents.js"));
  vm.createContext(sandbox);
  for (const fn of HELPERS) vm.runInContext(extractFunction(APP, fn), sandbox);
  vm.runInContext(SECTION, sandbox);
  for (const name of DECLARED) {
    const real = sandbox[name];
    sandbox[name] = function (...args) {
      called.add(name);
      return real.apply(this, args);
    };
  }
  return { sb: sandbox, calls, seen, els, body };
}

const flush = async () => {
  for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r));
};
const texts = (root) => descendants(root).map((e) => e.textContent).filter((t) => typeof t === "string" && t);
const button = (root, label) => descendants(root).find((e) => e.tagName === "BUTTON" && e.textContent === label);
const page = (sb, key = "view:teams") => sb.state.open.get(key).el;
const lastDialog = (body) => body.children[body.children.length - 1];
/// Values made in the sandbox's realm: compared by their JSON.
const same = (actual, expected, msg) => assert.equal(JSON.stringify(actual), JSON.stringify(expected), msg);

test("the section declares functions and every one is wrapped", () => {
  assert.ok(START > 0 && END > START, "the section markers exist");
  assert.ok(DECLARED.length > 30);
});

test("off, the page says so and points at the switch", async () => {
  const { sb, seen } = sandboxFor({ settings: { enabled: false }, presets: [] });
  sb.openTeamsTab();
  await flush();
  const root = page(sb);
  assert.ok(texts(root).includes("Teams are off"));
  button(root, "Turn them on").onclick({ stopPropagation() {} });
  assert.deepEqual(seen.settings, ["teams.enabled"]);
  assert.equal(sb.teamsOn(), false);
  await sb.newTeamFlow();
  await sb.startTeamFlow(null);
  assert.deepEqual(seen.settings, ["teams.enabled", "teams.enabled", "teams.enabled"], "nothing starts while teams are off");
});

test("loading, then a failure that offers Retry", async () => {
  const { sb } = sandboxFor({ fail: { teams_settings: "no such command" } });
  sb.openTeamsTab();
  assert.ok(texts(page(sb)).includes("Loading presets…"));
  await flush();
  const root = page(sb);
  assert.ok(texts(root).includes("Teams could not be loaded"));
  assert.ok(texts(root).some((t) => t.includes("no such command")));
  assert.ok(button(root, "Retry"));
});

test("on, the page lists running leads and presets with their state; templates wait under New team", async () => {
  const { sb, calls, seen, els } = sandboxFor({ choice: "overwrite" });
  sb.openTeamsTab();
  await flush();
  const root = page(sb);
  const t = texts(root);
  for (const want of ["Running", "crew lead", "Presets", "Feature crew", "Export out of date", "＋ New team…"]) assert.ok(t.includes(want), want);
  for (const gone of ["Blank team", "Adopt from a project", "Adopt…"]) assert.ok(!t.includes(gone), `${gone} is under New team… once there are presets`);
  assert.ok(button(root, "Start team…") && button(root, "Edit…") && button(root, "Open team"));
  // The Settings › Teams list mirrors the presets.
  assert.ok(texts(els["set-teams-presets"]).includes("Feature crew"));
  // Updating the export with an edited file asks, then keeps the edits.
  await button(root, "Update export").onclick({ stopPropagation() {} });
  await flush();
  const installs = calls.filter(([c]) => c === "team_install").map(([, a]) => a.overwriteEdited);
  assert.deepEqual(installs, [null, true], "the answer picked is sent");
  assert.match(seen.choices[0].message, /edited outside clash/);
  assert.ok(seen.toasts.some((m) => typeof m === "string" && m.includes("1 role file written")));
  // The ⋯ menu: duplicate, remove the export, delete.
  const more = descendants(root).find((e) => e.tagName === "BUTTON" && e.title === "More");
  more.getBoundingClientRect = () => ({ left: 0, bottom: 0 });
  more.onclick({ stopPropagation() {} });
  const items = seen.menus[0].filter(Boolean);
  same(items.map((i) => i.label), ["Duplicate…", "Remove the export…", "Delete preset…"]);
  await items[1].action();
  await items[2].action();
  assert.ok(calls.some(([c]) => c === "team_uninstall") && calls.some(([c]) => c === "team_preset_delete"));
  items[0].action();
  await flush();
  // A preset never exported offers the export instead.
  const plain = sandboxFor({ presets: [PRESET] });
  plain.sb.openTeamsTab();
  await flush();
  const more2 = descendants(page(plain.sb)).find((e) => e.tagName === "BUTTON" && e.title === "More");
  more2.getBoundingClientRect = () => ({ left: 0, bottom: 0 });
  more2.onclick({ stopPropagation() {} });
  const export_ = plain.seen.menus[0].filter(Boolean)[1];
  assert.equal(export_.label, "Export roles to Claude Code");
  await export_.action();
  assert.ok(plain.calls.some(([c]) => c === "team_install"));
});

test("the settings switch and the shortcut to the page", async () => {
  const { sb, els, seen, calls } = sandboxFor({ presets: [] });
  await sb.syncTeams();
  assert.equal(els["set-teams-enabled"].checked, true);
  await sb.setTeamsEnabled(false);
  assert.equal(JSON.stringify(calls.find(([c]) => c === "set_teams_enabled")[1]), '{"enabled":false}');
  assert.equal(sb.teamsOn(), false, "the switch is read back from teams_settings");
  els["set-teams-open"].onclick();
  assert.deepEqual(seen.settings, []);
  assert.ok(sb.state.open.has("view:teams"));
});

test("the editor marks what is wrong, then saves the draft", async () => {
  const { sb, calls, body, seen } = sandboxFor();
  await sb.syncTeams();
  await sb.editTeamFlow({ name: "", roles: [] }, { isNew: true });
  const d = lastDialog(body);
  const save = button(d, "Create");
  await save.onclick();
  assert.ok(!calls.some(([c]) => c === "team_preset_save"), "nothing is saved while fields are wrong");
  assert.ok(texts(d).some((t) => /need your attention|Give the team a name|Say in one line/.test(t)));
  const input = (ph) => descendants(d).find((e) => e.tagName === "INPUT" && e.placeholder === ph);
  const name = input("Feature crew");
  name.value = "Web crew";
  name.oninput();
  assert.equal(input("feature-crew").value, "web-crew", "a new team's id follows its name");
  const desc = descendants(d).find((e) => e.tagName === "INPUT" && /server and core side/.test(e.placeholder || ""));
  desc.value = "Builds the web UI.";
  desc.oninput();
  // Roles: fold, add, recolour, remove; prompts: add, remove; scope.
  descendants(d).find((e) => (e.className || "").includes("team-role-head")).onclick();
  button(d, "＋ Add role").onclick({ stopPropagation() {} });
  const swatch = descendants(d).find((e) => (e.className || "").startsWith("team-swatch "));
  swatch.onclick();
  const removeRole = descendants(d).filter((e) => e.title === "Remove this role").pop();
  removeRole.onclick({ stopPropagation() {} });
  button(d, "＋ Add prompt").onclick({ stopPropagation() {} });
  descendants(d).filter((e) => e.title === "Remove this prompt").pop().onclick({ stopPropagation() {} });
  // The lead on OMP; the first role keeps following it, the second picks Claude Code.
  const selects = () => descendants(d).filter((e) => e.tagName === "SELECT");
  const leadAgent = selects()[0];
  leadAgent.value = "omp";
  leadAgent.onchange();
  const leadModel = selects()[1];
  same(leadModel.children.map((o) => o.value), ["", "gpt-5"], "the lead's models are OMP's");
  leadModel.value = "gpt-5";
  leadModel.onchange();
  // The add/remove above left every role folded: open the first.
  if (selects().length < 3) descendants(d).find((e) => (e.className || "").includes("team-role-head")).onclick();
  const roleAgent = selects()[2];
  assert.equal(roleAgent.children[0].textContent, "Same as the lead (OMP)");
  roleAgent.value = "claude";
  roleAgent.onchange();
  const roleModel = selects()[3];
  same(roleModel.children.map((o) => o.value), ["", "inherit", "opus"], "the role's models follow its own agent");
  roleModel.value = "opus";
  roleModel.onchange();
  assert.ok(texts(d).some((t) => /Claude Code enforces both lists/.test(t)), "the tool note follows the agent");
  button(d, "Every project").onclick();
  button(d, "One project").onclick();
  const browse = descendants(d).find((e) => e.title === "Choose a folder");
  await browse.onclick();
  await save.onclick();
  const saved = calls.find(([c]) => c === "team_preset_save");
  assert.ok(saved, "saved once the draft is valid");
  assert.equal(saved[1].preset.id, "web-crew");
  assert.equal(saved[1].preset.project, "/w/picked");
  same([saved[1].preset.agent, saved[1].preset.model, saved[1].preset.roles[0].agent, saved[1].preset.roles[0].model], ["omp", "gpt-5", "claude", "opus"]);
  same(seen.toasts.pop(), ["Web crew created", ["Start team…"]]);
});

test("Adopt opens the editor on the project's roles, saying what was left out", async () => {
  const { sb, body } = sandboxFor();
  await sb.syncTeams();
  await sb.adoptTeamFlow();
  await flush();
  const d = lastDialog(body);
  assert.ok(texts(d).includes("Not carried over"));
  assert.ok(texts(d).includes("skills: a teammate ignores it"));
});

test("New team picks a template, Blank or Adopt", async () => {
  const { sb, body } = sandboxFor();
  await sb.syncTeams();
  sb.newTeamFlow();
  const picker = lastDialog(body);
  descendants(picker).find((e) => e.tagName === "BUTTON" && (e.className || "") === "keeper-tpl").onclick();
  await flush();
  assert.ok(texts(lastDialog(body)).includes("Roles"), "the editor opened on the template");
  sb.startTeamDraft("blank");
  sb.startTeamDraft(null);
});

test("Start team sends the preset, the prompt and the folder, and opens the lead", async () => {
  const { sb, calls, seen, body } = sandboxFor();
  await sb.syncTeams();
  await sb.startTeamFlow("feature-crew");
  const d = lastDialog(body);
  assert.ok(texts(d).some((t) => /2 members and the lead/.test(t)), "the cost is said before the start");
  button(d, "Fix a bug").onclick();
  const sel = descendants(d).find((e) => e.tagName === "SELECT");
  sel.onchange();
  await button(d, "Start team").onclick();
  const [, args] = calls.find(([c]) => c === "team_start");
  assert.equal(JSON.stringify(args), JSON.stringify({ id: "feature-crew", promptId: "fix", cwd: "/src/clash", cols: 120, rows: 40 }));
  same(seen.opened.pop(), ["s9", null, { home: { name: "main" } }]);
});

test("a folder chosen with Browse survives a change of preset", async () => {
  const { sb, calls, body } = sandboxFor();
  await sb.syncTeams();
  await sb.startTeamFlow("feature-crew");
  const d = lastDialog(body);
  await descendants(d).find((e) => e.tagName === "BUTTON" && e.title === "Choose a folder").onclick();
  descendants(d).find((e) => e.tagName === "SELECT").onchange();
  await button(d, "Start team").onclick();
  assert.equal(calls.find(([c]) => c === "team_start")[1].cwd, "/w/picked");
});

test("with no preset, Start team offers to make one", async () => {
  const { sb, seen } = sandboxFor({ presets: [] });
  await sb.syncTeams();
  await sb.startTeamFlow(null);
  same(seen.toasts.pop(), ["No team presets yet", ["New team…"]]);
});

test("a team tab shows teammates with their state, the tasks and the messages", async () => {
  const { sb } = sandboxFor();
  await sb.syncTeams();
  sb.openTeamTab(LEAD);
  await flush();
  const root = page(sb, "view:team:s1");
  const t = texts(root);
  for (const want of ["crew lead", "Feature crew", "Live", "Teammates", "backend", "Working", "Tasks", "In progress · 1", "Done · 1", "Messages", "API done", "Plan to approve", "reviewer waits for its plan to be approved", "Answer in the terminal"])
    assert.ok(t.includes(want), want);
  assert.ok(t.includes("waits on #2"), "an open blocker is said");
  // Five seconds: the team in a sentence, and each teammate's line.
  assert.ok(t.includes("One teammate waits for you"), "the headline");
  assert.ok(t.includes("finished #1 API"), "what backend last did");
  assert.ok(t.includes("waits for you to approve its plan") && t.includes("Needs you"), "who waits for you");
  assert.ok(t.includes("2 of 3 tasks still open"), "the lead's line is what is left");
  // A teammate whose transcript was read opens on its card, and stays open.
  for (const want of ["Review the API", "9 steps · 1 min ago", "Review it", "List files", "ls", "**Fine.**"]) assert.ok(t.includes(want), want);
  const card = () => descendants(page(sb, "view:team:s1")).find((e) => (e.className || "").startsWith("team-mate ") && texts(e).includes("reviewer"));
  card().children[0].onclick();
  assert.ok(card().classList.contains("open"));
  button(card(), "Show all").onclick();
  sb.renderTeamTab(page(sb, "view:team:s1"), "s1");
  assert.ok(card().classList.contains("open"), "a repaint keeps it open");
});

test("Stop team asks with the guard, stashes the lead and says how to get it back", async () => {
  const { sb, seen, calls } = sandboxFor();
  await sb.syncTeams();
  sb.openTeamTab(LEAD);
  await flush();
  const stop = button(page(sb, "view:team:s1"), "Stop team…");
  assert.ok(stop, "the tab's own stop");
  await sb.stopTeam("s1");
  assert.equal(seen.choices.at(-1).message, "Stash “crew lead”?");
  assert.ok(calls.some(([c, a]) => c === "stash_session" && a.sessionId === "s1"));
  assert.match(seen.toasts.pop(), /Resume the lead/);
  // Declined: nothing is stashed.
  const no = sandboxFor({ choice: null });
  await no.sb.stopTeam("s1");
  assert.ok(!no.calls.some(([c]) => c === "stash_session"));
});

test("a lead without a team, and a team that cannot be read", async () => {
  const none = sandboxFor({ live: null });
  await none.sb.syncTeams();
  none.sb.openTeamTab(LEAD);
  await flush();
  assert.ok(texts(page(none.sb, "view:team:s1")).includes("No team yet"));
  const bad = sandboxFor({ fail: { team_live: "unreadable" } });
  await bad.sb.syncTeams();
  bad.sb.openTeamTab(LEAD);
  await flush();
  assert.ok(texts(page(bad.sb, "view:team:s1")).includes("The team could not be read"));
});

test("a long timeline shows its tail first", async () => {
  const messages = Array.from({ length: 70 }, (_, i) => ({ from: "a", to: "b", at: "", text: `m${i}`, summary: "", read: true, event: "", color: "" }));
  const { sb } = sandboxFor({ live: { ...LIVE, messages } });
  sb.openTeamTab(LEAD);
  await flush();
  const root = page(sb, "view:team:s1");
  const earlier = button(root, "Show 10 earlier");
  assert.ok(earlier);
  earlier.onclick({ stopPropagation() {} });
  assert.ok(texts(root).includes("m0"));
});

test("the Inspector's card, the row's count and the resume notice", async () => {
  const { sb, els, seen } = sandboxFor();
  await sb.syncTeams();
  await sb.fetchTeamLive("s1");
  sb.paintDetailsTeam(LEAD);
  const t = texts(els["d-team"]);
  for (const want of ["Team", "Feature crew", "2 teammates · 1 working · 1 of 3 tasks done", "backend", "Open team"]) assert.ok(t.includes(want), want);
  const chip = sb.teamCountChip(LEAD, 2);
  chip.onclick({ stopPropagation() {} });
  assert.ok(sb.state.open.has("view:team:s1"));
  sb.noteTeamResume({ ...LEAD, is_running: false });
  assert.match(seen.toasts.pop(), /earlier teammates are gone/);
});

test("the guard asks with the live count, and asks nothing of a session without a team", async () => {
  const { sb, seen, calls } = sandboxFor();
  assert.equal(await sb.teamGuard({ id: "x", name: "solo", teammates: 0 }, "kill"), null);
  assert.ok(!calls.some(([c]) => c === "team_guard"));
  assert.equal(await sb.teamGuard(LEAD, "kill"), true);
  assert.equal(seen.choices[0].message, "Remove “crew lead”?");
  assert.equal(seen.choices[0].detail, "Its 3 teammates stop and do not come back.");
  const failing = sandboxFor({ fail: { team_guard: "gone" }, choice: null });
  assert.equal(await failing.sb.teamGuard(LEAD, "stash"), false, "the row's own count still asks");
  assert.equal(failing.seen.choices[0].detail, "Its 2 teammates stop and do not come back.");
});

test("the poll reads watched teams now and the other leads for the inbox", async () => {
  const other = { id: "s2", name: "other", is_running: true, teammates: 1 };
  const { sb, calls, seen } = sandboxFor({ sessions: [LEAD, other] });
  sb.state.detailsFor = "s1";
  sb.syncTeamPolling();
  assert.deepEqual(seen.timers, [2000]);
  await sb.teamTick();
  const read = calls.filter(([c]) => c === "team_live").map(([, a]) => a.sessionId).sort();
  same(read, ["s1", "s2"]);
  same(Object.keys(sb.teamNeeds()).sort(), ["s1", "s2"]);
  assert.equal(sb.teamPresetName("feature-crew"), "feature-crew", "an unknown preset reads as its id");
});

test("the TEAMS sidebar section: running teams with their teammates, then the presets", async () => {
  const { sb, seen, els } = sandboxFor();
  await sb.syncTeams();
  assert.equal(seen.layouts, 1, "turning up on repaints the layout once");
  await sb.syncTeams();
  assert.equal(seen.layouts, 1, "and not again while nothing changed");
  same(sb.sidebarHidden(), []);
  await sb.fetchTeamLive("s1");
  await sb.toggleTeams();
  const list = els["teams-list"];
  const t = texts(list);
  for (const want of ["Running", "crew lead", "backend", "Working", "reviewer", "Idle", "Presets", "Feature crew", "Update"])
    assert.ok(t.includes(want), `the section shows ${want}`);
  assert.equal(els["teams-badge"].textContent, "1", "the badge counts what waits on you");
  assert.ok(seen.rails >= 1, "the rail's badge follows");
  const rows = descendants(list).filter((e) => typeof e.className === "string" && e.className.includes("team-side-row"));
  const ev = { preventDefault() {}, clientX: 0, clientY: 0 };
  rows[0].onclick();
  assert.ok(sb.state.open.has("view:team:s1"), "a lead's row opens its team");
  rows[0].oncontextmenu(ev);
  same(seen.menus.at(-1).map((i) => i.label), ["Open team", "Open the lead's terminal"]);
  seen.menus.at(-1)[1].action();
  assert.equal(seen.opened.at(-1)[0], "s1");
  rows[1].oncontextmenu(ev);
  same(seen.menus.at(-1).map((i) => i && i.label), ["Start team…", "Edit…", "Update export", null, "Delete preset…"]);
  rows[1].onclick();
  await flush();
  // Nothing yet: the section offers a first team.
  const fresh = sandboxFor({ presets: [], sessions: [] });
  await fresh.sb.syncTeams();
  await fresh.sb.toggleTeams();
  assert.ok(button(fresh.els["teams-list"], "＋ New team…"));
  // Off: the view is hidden everywhere.
  const off = sandboxFor({ settings: { enabled: false } });
  await off.sb.syncTeams();
  same(off.sb.sidebarHidden(), ["teams"]);
});

test("a clash team: members on their own sessions, questions answered by message", async () => {
  const live = {
    ...LIVE,
    members: [
      { name: "team-lead", agentType: "Claude Code", lead: true, isActive: true, backendType: "clash", sessionId: "s1", doing: "working" },
      { name: "dev", agentType: "OMP", model: "gpt-5", color: "blue", isActive: false, backendType: "clash", sessionId: "m1", doing: "at its prompt" },
      { name: "qa", agentType: "Hermes", color: "purple", backendType: "clash", sessionId: "", doing: "not started" },
    ],
    needsYou: [{ kind: "question", text: "Which API version?", from: "dev" }],
  };
  const { sb, calls, seen, body } = sandboxFor({ live });
  await sb.syncTeams();
  sb.openTeamTab(LEAD);
  await flush();
  const root = page(sb, "view:team:s1");
  const t = texts(root);
  for (const want of ["Not started", "dev: Which API version?", "Message…"]) assert.ok(t.includes(want), want);
  // A started member opens on its own session; the one not started has no button.
  const open = descendants(root).filter((e) => e.tagName === "BUTTON" && /'s session$/.test(e.title || ""));
  same(open.map((b) => b.title), ["Open dev's session"]);
  open[0].onclick({ stopPropagation() {} });
  assert.equal(seen.opened.at(-1)[0], "m1");
  // Answer… writes back to whoever asked.
  await button(root, "Answer…").onclick({ stopPropagation() {} });
  const d = lastDialog(body);
  const to = descendants(d).find((e) => e.tagName === "SELECT");
  assert.equal(to.value, "dev");
  const text = descendants(d).find((e) => e.tagName === "TEXTAREA");
  await button(d, "Send").onclick();
  assert.ok(!calls.some(([c]) => c === "team_send"), "an empty message is not sent");
  text.value = "v2";
  await button(d, "Send").onclick();
  const [, args] = calls.find(([c]) => c === "team_send");
  same(args, { sessionId: "s1", to: "dev", text: "v2" });
  assert.equal(seen.toasts.at(-1), "Sent to dev");
  // A change in the run reads the teams again at once.
  const before = calls.filter(([c]) => c === "team_live").length;
  await sb.teamsChanged();
  assert.ok(calls.filter(([c]) => c === "team_live").length > before);
});

test("every function of the Teams section ran", () => {
  const missing = DECLARED.filter((n) => !called.has(n));
  assert.deepEqual(missing, []);
});
