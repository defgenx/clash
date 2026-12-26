// ── Boot ────────────────────────────────────────────────────────

/// (Re)start the session-list poll at the configured cadence. One handle, so
/// changing the interval in Settings never leaves two timers running.
let sessionPoll = null;
function restartSessionPoll() {
  clearInterval(sessionPoll);
  sessionPoll = setInterval(refreshSessions, state.settings.refreshSecs * 1000);
}

// Pane-area geometry changes that bypass renderPanes (details panel
// open/close, sidebar drag) still move the slots. Observed here, not in
// browser.js: it can fire before the parts loaded after that one.
new ResizeObserver(() => syncBrowserWebviews()).observe($("terminal-host"));

(async () => {
  applyStaticIcons(); // before first paint — never show the unicode fallbacks
  initFilesPanel();
  await loadWorkspaces(); // disk-backed — must complete before first render
  // Settings come from the backend (config.toml + the schema-validated
  // GUI-local half), so this must land before anything reads state.settings.
  await loadSettings();
  pushBrowserAgentSettings();
  listenForConfigReload();
  // Theme and mono font before the first render, so the window never flashes
  // the default palette on the way to the chosen one.
  applyTheme(currentTheme());
  applyMonoFont();
  restoreBrowserTabs(); // entries only — webviews materialize on first visibility
  $("default-cwd").value = state.settings.defaultCwd;
  syncSettingsUi();
  loadScratchDir();
  // The agent registry (agents.js) before anything draws an agent.
  await invoke("get_agent_settings").then(syncAgentSettingsUi, (e) => console.error("agent settings:", e));
  invoke("get_workflow_pr_skill")
    .then((s) => ($("set-wf-pr-skill").value = s))
    .catch(() => {});
  invoke("get_workflow_workspace")
    .then((s) => ($("set-wf-workspace").value = s))
    .catch(() => {});
  invoke("get_update_check")
    .then((on) => ($("set-update-check").checked = !!on))
    .catch(() => {});
  invoke("get_workflow_forge")
    .then((f) => ($("set-wf-forge").value = f || "auto"))
    .catch(() => {});
  invoke("get_remote_info")
    .then(renderRemoteInfo)
    .catch(() => {});
  invoke("get_workflow_pr_stacking")
    .then((on) => ($("set-wf-pr-stacking").value = on ? "on" : "off"))
    .catch(() => {});
  invoke("get_skills_update_mode")
    // `untouched` predates the split and now says exactly what `keep` says:
    // untouched skills are refreshed without asking either way.
    .then((m) => ($("set-skills-update").value = m === "untouched" ? "keep" : m || "ask"))
    .catch(() => {});
  invoke("get_workflow_share_settings").then(syncShareSettingsUi, () => {});
  // A tunnel that failed before the page listened still gets its password asked.
  refreshSsh();
  refreshConnections();
  // Everything clash itself wrote (missing skills, untouched ones a new
  // release changed, retired dirs) was already synced by the backend — no
  // question there, nothing of the user's is at stake. What can reach here is
  // the real diff: skills edited by hand that an update would overwrite. Ask
  // (default), or apply the Settings policy silently.
  (async () => {
    try {
      const plan = await invoke("get_skills_plan");
      if (!plan || !plan.needsDecision) return;
      const apply = async (mode) => {
        const r = await invoke("apply_skills_decision", { mode });
        const bits = [];
        if (r.updated.length) bits.push(`updated: ${r.updated.join(", ")}`);
        if (r.locallyEdited.length)
          bits.push(`local edits overwritten: ${r.locallyEdited.join(", ")}`);
        if (r.kept.length) bits.push(`kept as-is: ${r.kept.join(", ")}`);
        if (r.removed.length) bits.push(`retired: ${r.removed.join(", ")}`);
        flashToast(`Skills — ${bits.join(" · ") || "nothing to change"}`);
        dlog(`skills decision applied: ${JSON.stringify(r)}`);
      };
      const policy = await invoke("get_skills_update_mode").catch(() => "ask");
      if (policy && policy !== "ask") {
        await apply(policy);
        return;
      }
      const parts = [];
      if (plan.locallyEdited.length)
        parts.push(`your edits: ${plan.locallyEdited.join(", ")}`);
      if (plan.retiredEdited.length)
        parts.push(`retired but edited: ${plan.retiredEdited.join(", ")}`);
      const how = await uiChoice({
        message: `clash v${plan.version} ships agent skills you have edited by hand — overwrite your edits?`,
        detail:
          parts.join(" · ") +
          ". Skills you never touched are already up to date. Choosing here settles it until the next upgrade; automate it in Settings › Workflows › Skills you edited.",
        choices: [
          // Keeping is focused: the only reason this popup exists is that the
          // other answer destroys something.
          { label: "Keep my edits", value: "keep", primary: true },
          { label: "Overwrite with the new skills", value: "all" },
        ],
      });
      // Esc = decide later: asked again next launch.
      if (how) await apply(how);
    } catch (e) {
      dlog(`skills plan failed: ${e}`);
    }
  })();
  if (!state.settings.notifications) {
    invoke("set_notifications_enabled", { enabled: false }).catch(console.error);
  }
  state.homeDir = await invoke("get_home_dir").catch(() => "");
  if (state.homeDir) $("default-cwd").placeholder = state.homeDir;
  renderAll();
  await restoreSidebarState();
  await applySidebarLayout();
  setVersionLabel();
  refreshTuiIndicator();
  setInterval(refreshTuiIndicator, 5000);
  // Detection resolves after the first syncSettingsUi, so refill the selects
  // that are built from it once the lists land.
  invoke("list_terminals")
    .then((t) => {
      detectedTerminals = t;
      syncPickerSelects();
    })
    .catch(() => {});
  invoke("list_shells")
    .then((s) => {
      detectedShells = s;
      syncPickerSelects();
    })
    .catch(() => {});
  await refreshSessions();
  await restoreWorkspaceSessions();
  restartSessionPoll();
  // Check runs resume at boot whether or not the Workflows section is open:
  // the list refresh is what drives them (wfScheduleRunDrives).
  await refreshWorkflows();
  syncKeepersView();
  syncInsights();
  syncTeams();
  // First launch only: walk the window once the layout has settled. Skipping
  // or finishing persists the flag; Settings › General › Guided tours reruns.
  // The setup checklist comes first, once: always on a first launch, and
  // after an update only when something clash needs is missing.
  setTimeout(async () => {
    const first = !tourSeen;
    await refreshConnections();
    if (!setupSeen && (first || !setupChecklist(connView ? connView.rows : []).ready)) await openSetupChecklist();
    if (first) startGuiTour();
  }, 800);
  // One line in clash.log per launch saying the webview got all the way through
  // boot. Without it, a frontend that dies early is indistinguishable from a
  // backend problem: WKWebView has no visible console, so the only symptom is a
  // blank or half-drawn window and a log that looks perfectly healthy.
  dlog(
    `frontend booted: ${state.workspaces.length} workspace(s), ` +
      `${state.sessions.length} session(s), theme ${currentTheme()} ` +
      `(bg ${getComputedStyle(document.documentElement).getPropertyValue("--bg").trim()}), ` +
      `font "${state.settings.fontFamily}" ${state.settings.fontSize}px, ` +
      `refresh ${state.settings.refreshSecs}s`
  );
  // Out of the way of boot: the check spawns curl and may wait on the network.
  setTimeout(checkForUpdate, 8000);
  setInterval(checkForUpdate, UPDATE_RECHECK_MS);
})();
