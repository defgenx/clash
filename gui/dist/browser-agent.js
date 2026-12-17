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
        { label: "Allow every session", value: "always", title: "Settings → General → Let agents use a browser becomes “Always”" },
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

  /// Settings' browser-tools lines: one per installed agent CLI, its choice
  /// and the options it can take. `labelOf` names an agent id; `list` is
  /// `agent_browser_list`'s answer.
  function agentBrowserRows(list, labelOf) {
    return (list || []).map((a) => {
      const label = labelOf(a.agent) || a.agent;
      const chromeExt = a.claudeInChrome || {};
      const clash = a.clash || {};
      const why = (s) => (s.state === "unavailable" ? s.reason || "Not available here" : "");
      if (chromeExt.state === "builtin") {
        // Claude in Chrome is the CLI's own: clash's tools can only come on top.
        return {
          agent: a.agent,
          label,
          value: a.choice === "both" ? "clash" : "claude-in-chrome",
          options: [
            { value: "claude-in-chrome", label: "Claude in Chrome (built in)" },
            { value: "clash", label: "Claude in Chrome + clash's tools", disabled: !!why(clash), title: why(clash) },
          ],
        };
      }
      const options = [
        { value: "off", label: "None" },
        { value: "clash", label: "clash's tools", disabled: !!why(clash), title: why(clash) },
        { value: "claude-in-chrome", label: "Claude in Chrome", disabled: !!why(chromeExt), title: why(chromeExt) },
      ];
      if (a.choice === "both") options.push({ value: "both", label: "Both (set by hand)", disabled: true });
      return { agent: a.agent, label, value: a.choice, options };
    });
  }

  /// Settings' one "Browser they use" choice, folded from `browserEngine`
  /// and `browserChromeProfile`, with what each choice means.
  const BROWSER_PICK_HINTS = {
    yours: "Agents see your tabs, sign-ins and extensions.",
    separate: "clash opens Chrome on a profile of its own: sign in to sites there once.",
    clash: "Pages open in tabs inside clash, beside your sessions.",
  };
  function browserPick(engine, profile) {
    if (engine === "clash") return "clash";
    return profile === "separate" ? "separate" : "yours";
  }
  function browserPickSettings(pick) {
    if (pick === "clash") return { browserEngine: "clash" };
    return { browserEngine: "chrome", browserChromeProfile: pick === "separate" ? "separate" : "yours" };
  }

  const api = { AGENT_ACTIVE_MS, agentTabList, agentTabWorkspace, agentCaller, agentAsk, agentActivityLine, agentBrowserRows, BROWSER_PICK_HINTS, browserPick, browserPickSettings };

  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else Object.assign(window, api);
})();
