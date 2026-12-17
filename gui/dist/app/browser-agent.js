// ── Agents in the browser ───────────────────────────────────────
// `clash browser` reaches the tabs through the backend
// (gui/src-tauri/src/browser_agent.rs), which asks this part what only the
// frontend knows: the tabs, a new tab, a tab not shown yet, closing one,
// and the human's permission. Model: gui/dist/browser-agent.js.

/// Tell the backend the browser settings (at boot and on change).
function pushBrowserAgentSettings() {
  invoke("browser_agent_settings", {
    mode: state.settings.browserAgents || "ask",
    engine: state.settings.browserEngine || "auto",
    profile: state.settings.browserChromeProfile || "yours",
  }).catch(() => {});
}

/// Opens Chrome's remote-debugging switch for the human to turn it on.
async function openChromeSetup() {
  try {
    const name = await invoke("browser_chrome_setup");
    flashToast(`In ${name}: tick “Allow remote debugging for this browser instance”, then allow clash when it asks`);
  } catch (e) {
    flashToast(`${e}`);
  }
}

function browserAgentReply(id, value) {
  invoke("browser_agent_reply", { id, value }).catch(() => {});
}

/// Create a tab's webview out of sight, sized like the pane area, so an
/// agent can use a tab the human has not looked at.
async function materializeBrowserTab(entry) {
  if (entry.created) return;
  const host = $("terminal-host").getBoundingClientRect();
  entry.creating = true;
  try {
    await invoke("browser_open", {
      tab: entry.tabId,
      url: entry.url,
      x: 0,
      y: 0,
      w: Math.max(800, Math.round(host.width) || 1280),
      h: Math.max(600, Math.round(host.height) || 800),
      signins: state.settings.browserSignins === "auto",
      hidden: true,
    });
    entry.created = true;
  } finally {
    entry.creating = false;
  }
  // Shown at once when it is in fact on screen.
  syncBrowserWebviews();
}

/// A new background tab for `session`, in its workspace.
async function openAgentBrowserTab(url, session) {
  const id = "browser-" + browserNextTabId++;
  const entry = makeBrowserEntry(id, url);
  if (session) entry.openedBy = session;
  state.open.set(id, entry);
  claimSession(id, agentTabWorkspace(sessionWorkspace(session), state.activeWs));
  saveWorkspaces();
  renderTabs();
  renderSidebar();
  if (!browserUrlPoll) browserUrlPoll = setInterval(syncBrowserUrls, 1500);
  await materializeBrowserTab(entry);
  return entry.tabId;
}

function browserEntryOf(tab) {
  const entry = state.open.get("browser-" + tab);
  return entry && entry.kind === "browser" ? entry : null;
}

async function answerBrowserAgent(req) {
  switch (req.kind) {
    case "tabs": {
      const w = ws();
      return {
        tabs: agentTabList({
          entries: [...state.open],
          workspaces: state.workspaces,
          activeWs: state.activeWs,
          focusedId: w.panes[w.focused],
        }),
      };
    }
    case "open":
      return { tab: await openAgentBrowserTab(req.url, req.session) };
    case "ensure": {
      const entry = browserEntryOf(req.tab);
      if (!entry) return { error: `no browser tab ${req.tab}` };
      await materializeBrowserTab(entry);
      return {};
    }
    case "close": {
      if (!browserEntryOf(req.tab)) return {};
      await closeTab("browser-" + req.tab);
      return {};
    }
    case "ask": {
      const answer = await uiChoice(agentAsk(req.session, state.sessions));
      if (answer === "always") {
        state.settings.browserAgents = "on";
        persistSetting("browserAgents");
        const sel = $("set-browser-agents");
        if (sel) sel.value = "on";
      }
      return { answer: answer || "deny" };
    }
  }
  return { error: `unknown request ${req.kind}` };
}

listen("browser-agent", async (event) => {
  const req = event.payload || {};
  let value;
  try {
    value = await answerBrowserAgent(req);
  } catch (e) {
    value = { error: String(e) };
  }
  browserAgentReply(req.id, value);
});

/// "<session> is using this tab" in the tab's chrome while an agent acts on it.
function paintBrowserAgent(entry) {
  if (!entry.agentEl) return;
  const line = agentActivityLine(entry.agent, state.sessions, Date.now());
  entry.agentEl.textContent = line;
  entry.agentEl.hidden = !line;
  entry.el.classList.toggle("agent-on", !!line);
}

listen("browser-agent-activity", (event) => {
  const { tab, session, op } = event.payload || {};
  const entry = browserEntryOf(tab);
  if (!entry) return;
  entry.agent = { session, op, at: Date.now() };
  paintBrowserAgent(entry);
  clearTimeout(entry.agentTimer);
  entry.agentTimer = setTimeout(() => paintBrowserAgent(entry), AGENT_ACTIVE_MS + 100);
});

// ── Browser tools in every agent (docs/gui.md) ──
// Per agent CLI, which MCP server its sessions get browser tools from:
// clash's own (`clash browser mcp`) or Claude in Chrome (Claude Code's).
async function syncAgentBrowserUi() {
  const box = $("set-agent-browser");
  if (!box) return;
  let list;
  try {
    list = await invoke("agent_browser_list");
  } catch (e) {
    box.textContent = `${e}`;
    return;
  }
  box.replaceChildren();
  for (const row of agentBrowserRows(list, agentLabel)) {
    const line = document.createElement("label");
    line.className = "agent-tools-row";
    const name = Object.assign(document.createElement("span"), { className: "agent-tools-name", textContent: row.label });
    const pick = document.createElement("select");
    for (const o of row.options) {
      const opt = new Option(o.label, o.value);
      opt.disabled = !!o.disabled;
      if (o.title) opt.title = o.title;
      pick.add(opt);
    }
    pick.value = row.value;
    pick.onchange = async () => {
      pick.disabled = true;
      try {
        await invoke("agent_browser_set", { agent: row.agent, choice: pick.value });
        flashToast(`${row.label}: ${pick.selectedOptions[0].textContent} — new sessions get it`);
      } catch (e) {
        uiAlert(`${row.label}'s browser tools not changed: ${e}`);
      }
      syncAgentBrowserUi();
    };
    line.append(name, pick);
    box.appendChild(line);
  }
}
