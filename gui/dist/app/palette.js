// ── Command palette ──
// What it lists and how it ranks is the pure gui/dist/palette.js.

/// What each command of PALETTE_COMMANDS runs.
const PALETTE_RUN = {
  "new-session": () => showNewSessionModal(),
  "new-shell": () => openShellTerminal(state.settings.termShell || ""),
  "new-browser": () => openBrowserTab(null, "split"),
  "new-workflow": () => newWorkflowFlow(),
  "new-workspace": () => newWorkspace(),
  inbox: () => openInbox(),
  insights: () => openInsights(),
  board: () => openWorkflowBoardTab(),
  prs: () => openWorkflowPrDashboardTab(),
  keepers: () => openKeepersTab(),
  teams: () => openTeamsTab(),
  skills: () => openSkills(),
  machines: () => openMachines(),
  tui: () => launchTui(state.settings.tuiTerminal || ""),
  settings: () => openSettings(),
  resources: () => openResources("memory"),
  files: () => toggleFilesPanel(),
  "find-file": () => focusFilesFilter("files"),
  "search-files": () => focusFilesFilter("search"),
  split: () => addPane(),
  unsplit: () => removePane(),
  zoom: () => toggleZoom(),
  sidebar: () => sidebarCollapse(),
  "clear-terminal": () => clearActiveTerminal(),
  "reload-session": () => {
    const s = state.sessions.find((x) => x.id === ws().panes[ws().focused]);
    if (s) reloadSessionInteractive(s);
  },
  shortcuts: () => toggleShortcuts(),
};

function clearActiveTerminal() {
  const entry = state.activeTab && state.open.get(state.activeTab);
  if (entry && entry.term) entry.term.clear();
}

/// Run a palette entry: a command, or the thing it names opened.
function runPaletteEntry(entry) {
  if (entry.kind === "command") return PALETTE_RUN[entry.ref]();
  if (entry.kind === "session") return openSession(entry.ref);
  if (entry.kind === "keeper") return openKeeperTab(entry.ref);
  if (entry.kind === "workspace") return switchWorkspace(entry.ref);
  const item = state.workflows.find((w) => `${w.project}/${w.slug}` === entry.ref);
  if (item) openWorkflowTab(item);
}

/// Open the palette, or close it when it is already up.
function togglePalette() {
  const up = document.getElementById("palette");
  if (up) return up.remove();
  const backdrop = document.createElement("div");
  backdrop.className = "dialog-backdrop";
  backdrop.classList.add("palette-backdrop");
  backdrop.id = "palette";
  const box = document.createElement("div");
  box.className = "dialog-box palette-box";
  const input = document.createElement("input");
  input.type = "text";
  input.placeholder = "Run a command, or open a session, a workflow item, a keeper…";
  input.spellcheck = false;
  const list = document.createElement("div");
  list.className = "palette-list";
  box.append(input, list);
  backdrop.appendChild(box);

  const entries = paletteEntries({
    sessions: state.sessions,
    workflows: state.workflows,
    keepers: state.keeperViews || [],
    workspaces: state.workspaces,
  });
  let rows = [];
  let selected = 0;
  const done = () => {
    backdrop.remove();
    if (typeof fitAll === "function") fitAll();
  };
  const run = (entry) => {
    done();
    if (entry) runPaletteEntry(entry);
  };
  const paint = () => {
    list.innerHTML = rows.length
      ? rows
          .map(
            (r, i) =>
              `<div class="palette-row${i === selected ? " selected" : ""}" data-i="${i}"><span class="palette-kind">${escapeHtml(KIND_LABELS[r.kind])}</span><span class="palette-title">${escapeHtml(r.title)}</span><span class="palette-detail">${escapeHtml(r.detail)}</span>${r.keys ? `<kbd>${escapeHtml(r.keys)}</kbd>` : ""}</div>`
          )
          .join("")
      : `<p class="palette-none">Nothing matches.</p>`;
    const at = list.querySelector(".palette-row.selected");
    if (at && at.scrollIntoView) at.scrollIntoView({ block: "nearest" });
  };
  const search = () => {
    rows = paletteRank(entries, input.value);
    selected = 0;
    paint();
  };
  input.oninput = search;
  list.onclick = (e) => {
    const row = e.target.closest(".palette-row");
    if (row) run(rows[Number(row.dataset.i)]);
  };
  wireBackdropDismiss(backdrop, done);
  backdrop.addEventListener("keydown", (e) => {
    e.stopPropagation();
    const k = e.key.toLowerCase();
    if (e.key === "Escape" || (e.metaKey && (k === "k" || (e.shiftKey && k === "p")))) {
      e.preventDefault();
      done();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      selected = paletteStep(selected, e.key === "ArrowDown" ? 1 : -1, rows.length);
      paint();
    } else if (e.key === "Enter") {
      e.preventDefault();
      run(rows[selected]);
    }
  });
  // Native browser webviews paint over the DOM; fitAll() brings them back.
  if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
  document.body.appendChild(backdrop);
  search();
  setTimeout(() => input.focus(), 0);
}
