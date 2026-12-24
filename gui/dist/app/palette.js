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
  "search-conversations": () => openConversationSearch(),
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
  if (entry.kind === "search") return openConversationSearch(entry.ref);
  if (entry.kind === "command") return PALETTE_RUN[entry.ref]();
  if (entry.kind === "session") return openSession(entry.ref);
  if (entry.kind === "keeper") return openKeeperTab(entry.ref);
  if (entry.kind === "workspace") return switchWorkspace(entry.ref);
  const item = state.workflows.find((w) => `${w.project}/${w.slug}` === entry.ref);
  if (item) openWorkflowTab(item);
}

/// A dialog that is an input over a list of rows: ↑ ↓ choose, ↩ or a click
/// picks, Esc or `isShortcut` closes. `rowEl(row)` builds a row and
/// `pick(row, query)` runs with the dialog gone. Returns null when `id` was
/// already up, which closes it.
function paletteDialog({ id, className = "", placeholder, value = "", empty = "", rowEl, pick, isShortcut, onClose = () => {} }) {
  const up = document.getElementById(id);
  if (up) {
    up.remove();
    return null;
  }
  const backdrop = document.createElement("div");
  backdrop.className = "dialog-backdrop";
  backdrop.classList.add("palette-backdrop");
  backdrop.id = id;
  const box = document.createElement("div");
  box.className = `dialog-box palette-box ${className}`.trim();
  const input = document.createElement("input");
  Object.assign(input, { type: "text", placeholder, value, spellcheck: false });
  const list = document.createElement("div");
  list.className = "palette-list";
  box.append(input, list);
  backdrop.appendChild(box);

  let rows = [];
  let selected = 0;
  const close = () => {
    onClose();
    backdrop.remove();
    if (typeof fitAll === "function") fitAll();
  };
  const choose = (row) => {
    if (!row) return;
    const query = input.value.trim();
    close();
    pick(row, query);
  };
  const paint = () => {
    list.replaceChildren(
      ...rows.map((r, i) => {
        const el = rowEl(r);
        el.classList.toggle("selected", i === selected);
        el.onclick = () => choose(r);
        return el;
      })
    );
    if (!rows.length && empty) list.innerHTML = `<p class="palette-none">${escapeHtml(empty)}</p>`;
    const at = list.children[selected];
    if (at && at.scrollIntoView) at.scrollIntoView({ block: "nearest" });
  };
  wireBackdropDismiss(backdrop, close);
  backdrop.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape" || isShortcut(e)) close();
    else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      selected = paletteStep(selected, e.key === "ArrowDown" ? 1 : -1, rows.length);
      paint();
    } else if (e.key === "Enter") choose(rows[selected]);
    else return;
    e.preventDefault();
  });
  // Native browser webviews paint over the DOM; fitAll() brings them back.
  if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
  document.body.appendChild(backdrop);
  setTimeout(() => input.focus(), 0);
  const show = (next) => {
    rows = next;
    selected = 0;
    paint();
  };
  return { box, input, show };
}

function paletteRow(r) {
  const row = document.createElement("div");
  row.className = "palette-row";
  row.innerHTML =
    `<span class="palette-kind">${escapeHtml(KIND_LABELS[r.kind])}</span>` +
    `<span class="palette-title">${escapeHtml(r.title)}</span>` +
    `<span class="palette-detail">${escapeHtml(r.detail)}</span>` +
    (r.keys ? `<kbd>${escapeHtml(r.keys)}</kbd>` : "");
  return row;
}

/// Open the palette, or close it when it is already up.
function togglePalette() {
  const dialog = paletteDialog({
    id: "palette",
    placeholder: "Run a command, or open a session, a workflow item, a keeper…",
    empty: "Nothing matches.",
    rowEl: paletteRow,
    pick: runPaletteEntry,
    isShortcut: (e) => e.metaKey && (e.key.toLowerCase() === "k" || (e.shiftKey && e.key.toLowerCase() === "p")),
  });
  if (!dialog) return;
  const entries = paletteEntries({
    sessions: state.sessions,
    workflows: state.workflows,
    keepers: state.keeperViews || [],
    workspaces: state.workspaces,
  });
  const search = () => {
    const rows = paletteRank(entries, dialog.input.value);
    // What was said in a conversation is a search away, not in this list.
    const q = dialog.input.value.trim();
    if (searchable(q)) rows.push({ kind: "search", title: `Search all conversations for “${q}”`, detail: "", keys: "", ref: q });
    dialog.show(rows);
  };
  dialog.input.oninput = search;
  search();
}

// ── Search all conversations ──
// `search_conversations` reads them (`docs/gui.md` → *Search all conversations*).

const SEARCH_PAUSE_MS = 350;

/// Open the search over every past conversation, or close it when already up.
function openConversationSearch(first = "") {
  let asked = 0;
  let timer = null;
  // Whatever is still being read is for a query no longer on screen.
  const forget = () => {
    clearTimeout(timer);
    asked++;
  };
  const dialog = paletteDialog({
    id: "conv-search",
    className: "conv-find-box",
    placeholder: "Search everything you and your agents said…",
    value: first,
    rowEl: (f) => {
      const s = state.sessions.find((x) => x.id === f.id);
      return foundRow(f, dialog.input.value, s && displayName(s));
    },
    pick: openFoundConversation,
    isShortcut: (e) => e.metaKey && e.altKey && e.code === "KeyF",
    onClose: forget,
  });
  if (!dialog) return;
  const foot = keeperEl("div", "conv-find-foot");
  dialog.box.append(foot);
  const run = async () => {
    const seq = ++asked;
    const query = dialog.input.value.trim();
    dialog.show([]);
    if (!searchable(query)) {
      foot.textContent = "Type at least three letters. A result holds every word, in one message.";
      return;
    }
    foot.innerHTML = loaderMarkup("Reading your conversations…", { inline: true });
    try {
      const report = await invoke("search_conversations", { query });
      if (seq !== asked) return;
      foot.textContent = foundSummary(report);
      dialog.show(report.found);
    } catch (e) {
      if (seq === asked) foot.textContent = `The search failed: ${e}`;
    }
  };
  dialog.input.oninput = () => {
    forget();
    timer = setTimeout(run, SEARCH_PAUSE_MS);
  };
  run();
}

/// Open a search result on what was found: its session's conversation, or
/// the transcript alone for a conversation clash no longer lists.
async function openFoundConversation(f, query) {
  const s = state.sessions.find((x) => x.id === f.id);
  if (s && s.source !== "Wild") {
    await setSessionFace(f.id, "conv");
    const entry = state.open.get(f.id);
    if (entry && entry.conv) entry.conv.ctl.find(query);
    return;
  }
  const key = `view:conv:${f.id}`;
  openViewTab(key, f.title || f.id.slice(0, 8), (el) => {
    const host = keeperEl("div", "conv-host");
    el.appendChild(host);
    mountConversation(host, { tools: "always", tabKey: key, project: f.project, sessionId: f.id, agentId: null, title: f.title || f.id, kind: "Past conversation", live: () => false }).find(query);
  });
}
