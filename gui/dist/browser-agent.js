// Agents in the browser, frontend model (pure): the tabs `clash browser`
// sees, whose tab is whose, and the words the permission dialog and a
// driven tab's chrome use. Contract: docs/gui.md → Agents in the browser.
// The wiring is the *Agents in the browser* part, gui/dist/app/browser-agent.js.
(() => {
  /// A tab shows "<session> is using this tab" this long after its last command.
  const AGENT_ACTIVE_MS = 60_000;

  /// The browser tabs, as the backend's `TabInfo`. `entries` are
  /// `[id, entry]` pairs of `state.open`; `focusedId` is the tab in the
  /// focused pane of the active workspace.
  function agentTabList({ entries, workspaces, activeWs, focusedId }) {
    const out = [];
    for (const [id, e] of entries) {
      if (!e || e.kind !== "browser") continue;
      const wi = workspaces.findIndex((w) => (w.sessions || []).includes(id));
      const w = workspaces[wi];
      const onScreen = wi === activeWs && w && (w.zoomed ? [w.panes[w.focused]] : w.panes || []).includes(id);
      const t = {
        tab: e.tabId,
        url: e.url || "",
        title: e.name || "",
        workspace: w ? w.name || `Workspace ${wi + 1}` : "",
        visible: !!onScreen,
        focused: !!onScreen && id === focusedId,
      };
      if (e.openedBy) t.openedBy = e.openedBy;
      out.push(t);
    }
    return out;
  }

  /// The workspace an agent's new tab goes to: its session's, else the
  /// one on screen.
  function agentTabWorkspace(sessionWs, activeWs) {
    return sessionWs >= 0 ? sessionWs : activeWs;
  }

  /// Who is asking, in words: the session's name, else what it is.
  function agentCaller(session, sessions) {
    if (!session) return "A program outside clash's sessions";
    const s = (sessions || []).find((x) => x.id === session);
    return s && s.name ? `The session “${s.name}”` : `Session ${String(session).slice(0, 8)}`;
  }

  /// The permission dialog (uiChoice; its Cancel is a no).
  function agentAsk(session, sessions) {
    return {
      message: `${agentCaller(session, sessions)} wants to use clash's browser.`,
      detail:
        "It could open tabs, read pages and act on them — click, type, run scripts — on sites you are signed in to. " +
        "Tabs it opens stay in the background; a tab it uses says so.",
      choices: [
        { label: "Allow every session", value: "always", title: "Settings → General → Agents in the browser becomes “Allow”" },
        { label: "Allow this session", value: "session", primary: true },
      ],
    };
  }

  /// The line a driven tab's chrome shows, or "" once it is quiet.
  function agentActivityLine(agent, sessions, now) {
    if (!agent || now - agent.at > AGENT_ACTIVE_MS) return "";
    const s = (sessions || []).find((x) => x.id === agent.session);
    const who = s && s.name ? s.name : agent.session ? "An agent session" : "A program";
    return `${who} is using this tab`;
  }

  /// Settings' Claude in Chrome lines: one per installed agent CLI, what it
  /// has and whether it can be added. `labelOf` names an agent id.
  function claudeInChromeRows(states, labelOf) {
    return (states || []).map((s) => {
      const label = labelOf(s.agent) || s.agent;
      switch (s.state) {
        case "builtin":
          return { agent: s.agent, label, text: "Built in", canAdd: false, ok: true };
        case "added":
          return { agent: s.agent, label, text: "Added — its new sessions have the Claude in Chrome tools", canAdd: false, ok: true };
        case "missing":
          return { agent: s.agent, label, text: "Not added yet", canAdd: true, ok: false };
        default:
          return { agent: s.agent, label, text: s.reason || "Not available", canAdd: false, ok: false };
      }
    });
  }

  const api = { AGENT_ACTIVE_MS, agentTabList, agentTabWorkspace, agentCaller, agentAsk, agentActivityLine, claudeInChromeRows };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
