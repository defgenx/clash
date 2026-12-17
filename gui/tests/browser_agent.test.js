// node --test gui/tests/ — the frontend model of agents in the browser
// (gui/dist/browser-agent.js) and the wiring that answers the backend.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { agentTabList, agentTabWorkspace, agentCaller, agentAsk, agentActivityLine, agentBrowserRows, browserPick, browserPickSettings, BROWSER_PICK_HINTS, AGENT_ACTIVE_MS } = require("../dist/browser-agent.js");

const DIST = path.join(__dirname, "..", "dist");

const browser = (tabId, extra = {}) => ({ kind: "browser", tabId, url: `https://t${tabId}.dev/`, name: `t${tabId}.dev`, ...extra });

test("the tab list says where each tab is and who opened it", () => {
  const workspaces = [
    { name: "main", sessions: ["s1", "browser-1", "browser-2"], panes: ["s1", "browser-1"], focused: 1 },
    { name: "", sessions: ["browser-3"], panes: ["browser-3"], focused: 0 },
  ];
  const tabs = agentTabList({
    entries: [
      ["s1", { kind: "agent" }],
      ["browser-1", browser("1")],
      ["browser-2", browser("2", { openedBy: "s1" })],
      ["browser-3", browser("3")],
    ],
    workspaces,
    activeWs: 0,
    focusedId: "browser-1",
  });
  assert.deepEqual(tabs, [
    { tab: "1", url: "https://t1.dev/", title: "t1.dev", workspace: "main", visible: true, focused: true },
    { tab: "2", url: "https://t2.dev/", title: "t2.dev", workspace: "main", visible: false, focused: false, openedBy: "s1" },
    { tab: "3", url: "https://t3.dev/", title: "t3.dev", workspace: "Workspace 2", visible: false, focused: false },
  ]);
  // A zoomed workspace shows only its focused pane.
  const zoomed = agentTabList({
    entries: [["browser-1", browser("1")]],
    workspaces: [{ name: "w", sessions: ["browser-1", "s1"], panes: ["s1", "browser-1"], focused: 0, zoomed: true }],
    activeWs: 0,
    focusedId: "s1",
  });
  assert.equal(zoomed[0].visible, false);
});

test("an agent's tab goes to its session's workspace", () => {
  assert.equal(agentTabWorkspace(2, 0), 2);
  assert.equal(agentTabWorkspace(-1, 1), 1);
});

test("the dialog names who asks and what it could do", () => {
  const sessions = [{ id: "abc123456789", name: "fix login" }];
  assert.equal(agentCaller("abc123456789", sessions), "The session “fix login”");
  assert.equal(agentCaller("ffff0000aaaa", sessions), "Session ffff0000");
  assert.match(agentCaller("", sessions), /outside clash/);
  const ask = agentAsk("abc123456789", sessions);
  assert.match(ask.message, /fix login.*clash's browser/);
  assert.match(ask.detail, /signed in/);
  assert.deepEqual(ask.choices.map((c) => c.value), ["always", "session"]);
  assert.ok(ask.choices.find((c) => c.value === "session").primary, "allowing one session is the default");
});

test("a driven tab says so for a minute", () => {
  const sessions = [{ id: "s1", name: "fix login" }];
  const at = 1_000_000;
  assert.equal(agentActivityLine({ session: "s1", at }, sessions, at + 10), "fix login is using this tab");
  assert.equal(agentActivityLine({ session: "s9", at }, sessions, at), "An agent session is using this tab");
  assert.equal(agentActivityLine({ session: "s1", at }, sessions, at + AGENT_ACTIVE_MS + 1), "");
  assert.equal(agentActivityLine(null, sessions, at), "");
});

test("the wiring answers every request the backend sends", () => {
  const rust = fs.readFileSync(path.join(__dirname, "..", "src-tauri", "src", "browser_agent.rs"), "utf8");
  const kinds = new Set([...rust.matchAll(/ask_frontend\(\s*app,\s*"(\w+)"/g)].map((m) => m[1]));
  assert.deepEqual([...kinds].sort(), ["ask", "close", "ensure", "open", "tabs"]);
  const wiring = fs.readFileSync(path.join(DIST, "app", "browser-agent.js"), "utf8");
  for (const k of kinds) assert.match(wiring, new RegExp(`case "${k}"`), `no answer for ${k}`);
  // The tabs it makes for agents are out of sight until the human looks.
  assert.match(wiring, /hidden: true/);
});

test("each agent CLI offers the browser tools it can have", () => {
  const label = (id) => ({ claude: "Claude Code", omp: "OMP", hermes: "Hermes" })[id];
  const rows = agentBrowserRows(
    [
      { agent: "claude", choice: "claude-in-chrome", clash: { state: "missing" }, claudeInChrome: { state: "builtin" } },
      { agent: "omp", choice: "clash", clash: { state: "added" }, claudeInChrome: { state: "unavailable", reason: "needs Claude Code" } },
      { agent: "hermes", choice: "both", clash: { state: "added" }, claudeInChrome: { state: "added" } },
    ],
    label,
  );
  // Claude Code keeps Claude in Chrome; clash's tools come on top.
  assert.deepEqual(rows[0].options.map((o) => o.value), ["claude-in-chrome", "clash"]);
  assert.equal(rows[0].value, "claude-in-chrome");
  // OMP: a choice it cannot have is shown, greyed, with the reason.
  assert.equal(rows[1].value, "clash");
  const cic = rows[1].options.find((o) => o.value === "claude-in-chrome");
  assert.equal(cic.disabled, true);
  assert.equal(cic.title, "needs Claude Code");
  // Both listed by hand: shown as such, and picking one fixes it.
  assert.equal(rows[2].value, "both");
  assert.ok(rows[2].options.find((o) => o.value === "both").disabled);
  assert.deepEqual(agentBrowserRows(null, label), []);
});

test("one browser choice stands for the engine and the Chrome profile", () => {
  assert.equal(browserPick("auto", "yours"), "yours");
  assert.equal(browserPick(undefined, undefined), "yours");
  assert.equal(browserPick("chrome", "separate"), "separate");
  assert.equal(browserPick("clash", "separate"), "clash");
  for (const pick of ["yours", "separate", "clash"]) {
    const s = browserPickSettings(pick);
    assert.equal(browserPick(s.browserEngine, s.browserChromeProfile), pick);
    assert.ok(BROWSER_PICK_HINTS[pick]);
  }
  // Picking clash's tabs keeps the profile for a later switch back.
  assert.deepEqual(browserPickSettings("clash"), { browserEngine: "clash" });
});
