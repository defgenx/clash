// ── Wiring ──────────────────────────────────────────────────────

$("search").addEventListener("input", (e) => {
  state.query = e.target.value.trim();
  renderSidebar();
});

$("new-session-btn").onclick = showNewSessionModal;
$("ns-cancel").onclick = hideNewSessionModal;
$("ns-browse").innerHTML = svgIcon("folder", 14);
$("ns-browse").onclick = async () => {
  const dir = await pickDirectory($("ns-cwd").value);
  if (dir) {
    $("ns-cwd").value = dir;
    loadPresetsForCwd();
  }
};
$("ns-create").onclick = createSession;

// Fresh workspace: the "no session" overlay is home — the stream, and around
// it a quick-start surface: a click (or right-click) outside the stream opens
// the unified new-tab menu, whose pick lands in the focused pane.
{
  const quickStart = (ev) => {
    if (ev.target.closest("#home-stream")) return;
    ev.preventDefault();
    ev.stopPropagation();
    showNewTabMenu(ev.clientX, ev.clientY);
  };
  $("empty-state").addEventListener("click", quickStart);
  $("empty-state").addEventListener("contextmenu", quickStart);
}
wireBackdropDismiss($("modal-backdrop"), hideNewSessionModal);
// Enter submits from ANY field in the modal (name, working directory, preset,
// or the worktree checkbox) — not just the working-directory input, which was
// the only field that used to react. Escape is handled by the global keydown
// handler (hideNewSessionModal). Modifier-Enter combos (e.g. ⌘⇧↩ zoom) fall
// through to the global handler untouched.
$("new-session-modal").addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.metaKey && !e.ctrlKey && !e.altKey) {
    e.preventDefault();
    createSession();
  }
});
$("ns-cwd").addEventListener("blur", loadPresetsForCwd);
$("ns-preset").addEventListener("change", () => {
  const p = selectedPreset();
  if (p && !$("ns-name").value) $("ns-name").value = p.name;
  if (p && p.worktree === true) $("ns-worktree").checked = true;
});

$("resources-btn").onclick = (e) => openResources(e.target.closest(".res-pulse-scan") ? "disk" : "memory");
resWatch((live) => {
  paintResPulse(live);
  if (state.detailsFor) paintDetailsResources();
});
$("stash-all-btn").onclick = async () => {
  const teams = teamBatchNote(state.sessions.filter((s) => s.is_running && s.source !== "Wild"));
  if (!(await uiConfirm(`Stash all running sessions?${teams ? ` ${teams}` : ""}`, "Stash all"))) return;
  try {
    const n = await invoke("stash_all");
    for (const sid of [...state.open.keys()]) dropTerminal(sid);
    refreshSessions();
    console.log(`stashed ${n} sessions`);
  } catch (e) {
    uiAlert(`Stash all failed: ${e}`);
  }
};

$("notes-toggle").onclick = () => sidebarToggle("scratches");
// Manual refresh (re-list the scratch dir). A backend watcher also pushes
// `scratch-changed` on external edits, but the button is an always-works
// fallback (and expands the section if collapsed).
$("refresh-notes-btn").innerHTML = svgIcon("reload", 13);
$("refresh-notes-btn").onclick = (e) => {
  e.stopPropagation();
  spinButton($("refresh-notes-btn"), async () => {
    if (!state.notesOpen) await sidebarShow("scratches"); // opening already refreshes
    else await refreshNotes();
  });
};
// The list itself is a drop target → moving an entry to the scratch root.
// Wired once (the element persists across re-renders; rows are rebuilt each time).
wireNoteDropTarget($("notes-list"), "");
// Backend scratch-directory watcher: auto-refresh the tree when files change
// outside clash (an editor saving, the TUI, git…). Only re-list when the
// section is open — a collapsed section refreshes on next expand anyway.
listen("scratch-changed", () => {
  if (state.notesOpen) refreshNotes();
});
$("new-note-btn").onclick = (e) => {
  e.stopPropagation();
  // Make sure the section is expanded so the new entry is visible after refresh.
  if (!state.notesOpen) sidebarShow("scratches");
  // Offer a new note or a new folder at the scratch root.
  showContextMenu(e.clientX, e.clientY, [
    {
      label: "New scratch…",
      icon: "plus",
      action: () => newNotePrompt(e.clientX, e.clientY, ""),
    },
    {
      label: "New folder…",
      icon: "folder",
      action: () => newFolderPrompt(""),
    },
  ]);
};

function startUpdateFlow() {
  $("version").textContent = "checking…";
  invoke("start_update").catch(console.error);
}
$("update-btn").onclick = startUpdateFlow;

/// The release the background check found (`null`: none known), and whether
/// one was already installed this run — the running binary stays the old one
/// until the restart, so a later check would announce it again.
let updateAvailable = null;
let updateInstalled = false;
const UPDATE_RECHECK_MS = 6 * 60 * 60 * 1000;

/// Background release check (`general.update_check`, at boot and every 6h):
/// announce once per version, never install. The footer's version label is
/// the button because it is always visible — the ⟳ Update button sits in the
/// settings list, collapsed most of the time.
async function checkForUpdate() {
  if (updateInstalled) return;
  let found = null;
  try {
    found = await invoke("check_update");
  } catch {
    return;
  }
  if (!found || found === updateAvailable) return;
  updateAvailable = found;
  $("update-btn").textContent = `⟳ Update to v${found}`;
  setVersionLabel();
  syncSidebarRail();
  flashToast(`clash v${found} is available — click the version in the sidebar to install it`);
}
$("version").onclick = () => {
  if (updateAvailable && !updateInstalled) startUpdateFlow();
};

listen("update-phase", (event) => {
  const { phase, version, message } = event.payload;
  const v = $("version");
  switch (phase) {
    case "checking":
      v.textContent = "checking…";
      break;
    case "downloading":
      v.textContent = `downloading v${version}…`;
      break;
    case "extracting":
      v.textContent = "extracting…";
      break;
    case "installing":
      v.textContent = "installing…";
      break;
    case "done":
      updateInstalled = true;
      syncSidebarRail();
      v.classList.remove("has-update");
      v.textContent = `v${version} installed — restart`;
      uiDialog({
        message: `clash v${version} installed. Restart now? Running sessions will be closed.`,
        okLabel: "Restart",
      }).then(async (restart) => {
        if (!restart) return;
        // Persist "where we were" BEFORE the re-exec. app.restart() (see the
        // backend restart_app) replaces the process without firing any window
        // teardown events, so the blur/pagehide/beforeunload flushes never run
        // on this path — without this await, the restored layout is stale and
        // sessions don't come back where we left them.
        await flushWorkspaces();
        invoke("restart_app").catch((e) => uiAlert(`Restart failed: ${e}`));
      });
      break;
    case "failed":
      v.textContent = message || "update failed";
      setTimeout(setVersionLabel, 5000);
      break;
  }
});

async function setVersionLabel() {
  const v = $("version");
  const offer = updateAvailable && !updateInstalled;
  try {
    v.textContent = `v${await invoke("get_version")}` + (offer ? ` → v${updateAvailable}` : "");
  } catch {
    v.textContent = "";
  }
  v.classList.toggle("has-update", !!offer);
  v.title = offer ? `clash v${updateAvailable} is available — click to install it` : "";
}

$("split-btn").onclick = addPane;
$("unsplit-btn").onclick = removePane;
$("details-close").onclick = () => hideDetails();
// Rail shows one right panel at a time; each panel's header switches to the other.
for (const b of document.querySelectorAll(".panel-switch button")) {
  b.onclick = () => {
    if (b.dataset.panel === "files") toggleFilesPanel(true);
    else $("details-btn").click();
  };
}
// A right-panel drawer closes like Topbar's drop-down: a press outside it (and
// outside a menu or dialog it opened) puts it away.
document.addEventListener("mousedown", (ev) => {
  if (!rightDrawerOpen()) return;
  const t = ev.target;
  if (!(t instanceof Element)) return;
  if (
    t.closest(
      "#details, #files-panel, #details-btn, #files-btn, #context-menu, .dialog-backdrop, .settings-backdrop, #modal-backdrop, .tour-backdrop, .tour-tip"
    )
  )
    return;
  closeRightDrawers();
});
$("details-btn").onclick = () => {
  if ($("details").classList.contains("hidden")) {
    if (state.activeTab) showDetails(state.activeTab);
    else if (state.sessions[0]) showDetails(state.sessions[0].id);
  } else {
    hideDetails();
  }
};
$("keepers-toggle").onclick = () => sidebarToggle("keepers");
$("keepers-overview-btn").onclick = (e) => {
  e.stopPropagation();
  openKeepersTab();
};
$("new-keeper-btn").onclick = (e) => {
  e.stopPropagation();
  newKeeperFlow();
};
$("teams-toggle").onclick = () => sidebarToggle("teams");
$("teams-overview-btn").onclick = (e) => {
  e.stopPropagation();
  openTeamsTab();
};
$("new-team-btn").onclick = (e) => {
  e.stopPropagation();
  newTeamFlow();
};

// SETTINGS section collapses like SCRATCHES; the choice persists. Collapsed
// by default — the footer rows (session count, version) stay visible.
function toggleSettings(open) {
  const want = open ?? $("settings-body").classList.contains("hidden");
  $("settings-body").classList.toggle("hidden", !want);
  saveWorkspaces();
  $("settings-caret").textContent = want ? "▾" : "▸";
  try {
    localStorage.setItem("clash-settings-open", want ? "1" : "0");
  } catch (e) {
    void e;
  }
}
$("settings-toggle").onclick = () => toggleSettings();
try {
  if (localStorage.getItem("clash-settings-open") === "1") toggleSettings(true);
} catch (e) {
  void e;
}
