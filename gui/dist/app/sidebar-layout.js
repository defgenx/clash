// ── Panel resizing (sidebar / details) ──────────────────────────

function loadPanelSizes() {
  try {
    const sizes = JSON.parse(localStorage.getItem("clash-panel-sizes") || "{}");
    const apply = (el, px) => {
      el.style.width = px + "px";
      el.style.minWidth = px + "px";
    };
    if (sizes.sidebar) apply($("sidebar"), sizes.sidebar);
    if (sizes.details) apply($("details"), sizes.details);
    if (sizes.files) apply($("files-panel"), sizes.files);
    if (sizes.sidebarRight) apply($("sidebar-right"), sizes.sidebarRight);
  } catch (e) {
    console.error("loadPanelSizes failed:", e);
  }
  applyDockHeight();
}

/// Dock's panel height, saved apart from the sidebar's width (`sizes.dock`).
/// It rides a CSS variable that only Dock's rules read, so the other layouts
/// never see it.
function applyDockHeight(px = panelSize("dock")) {
  const sidebar = $("sidebar");
  if (px) sidebar.style.setProperty("--dock-h", `${px}px`);
  else sidebar.style.removeProperty("--dock-h");
}

function savePanelSize(key, px) {
  try {
    const sizes = JSON.parse(localStorage.getItem("clash-panel-sizes") || "{}");
    sizes[key] = px;
    localStorage.setItem("clash-panel-sizes", JSON.stringify(sizes));
  } catch (e) {
    console.error("savePanelSize failed:", e);
  }
  // Mirror into the durable blob — localStorage alone does not survive the
  // bare WKWebView reliably.
  saveWorkspaces();
}

/// Horizontal drag-to-resize. `compute(clientX)` returns the new width.
/// `vertical`, when its `when()` holds at mousedown, drags a height instead
/// (Dock puts the sidebar under the terminals, so its handle sets the height).
function initResizer(handleId, panelId, storageKey, min, max, compute, vertical = null) {
  const handle = $(handleId);
  const panel = $(panelId);
  handle.addEventListener("mousedown", (e) => {
    e.preventDefault();
    if (vertical && vertical.when()) return dragHeight(handle, vertical);
    handle.classList.add("dragging");
    document.body.style.cursor = "col-resize";
    const onMove = (ev) => {
      const w = Math.max(min, Math.min(max, compute(ev.clientX)));
      panel.style.width = w + "px";
      panel.style.minWidth = w + "px";
      fitAll();
    };
    const onUp = () => {
      document.removeEventListener("mousemove", onMove);
      document.removeEventListener("mouseup", onUp);
      handle.classList.remove("dragging");
      document.body.style.cursor = "";
      savePanelSize(storageKey, parseInt(panel.style.width, 10));
      fitAll();
    };
    document.addEventListener("mousemove", onMove);
    document.addEventListener("mouseup", onUp);
  });
}

/// The vertical half of initResizer: `compute(clientY)` is the new height,
/// clamped to [min, max()], applied by `apply` and saved under `key`.
function dragHeight(handle, { key, min, max, compute, apply }) {
  handle.classList.add("dragging");
  document.body.style.cursor = "row-resize";
  let h = null;
  const onMove = (ev) => {
    h = Math.max(min, Math.min(max(), compute(ev.clientY)));
    apply(h);
    fitAll();
  };
  const onUp = () => {
    document.removeEventListener("mousemove", onMove);
    document.removeEventListener("mouseup", onUp);
    handle.classList.remove("dragging");
    document.body.style.cursor = "";
    if (h != null) savePanelSize(key, Math.round(h));
    fitAll();
  };
  document.addEventListener("mousemove", onMove);
  document.addEventListener("mouseup", onUp);
}

initResizer("sidebar-resizer", "sidebar", "sidebar", 180, 480, (x) => x, {
  when: () => currentLayout().place === "bottom",
  key: "dock",
  min: 140,
  max: () => Math.max(140, window.innerHeight - 220),
  compute: (y) => window.innerHeight - y,
  apply: (h) => applyDockHeight(h),
});
initResizer("sidebar-right-resizer", "sidebar-right", "sidebarRight", 220, 520, (x) => window.innerWidth - x);
initResizer("details-resizer", "details", "details", 240, 640, (x) => window.innerWidth - x);
initResizer(
  "files-resizer",
  "files-panel",
  "files",
  200,
  720,
  (x) => $("files-panel").getBoundingClientRect().right - x
);
loadPanelSizes();

// ── Sidebar layout adapter ──────────────────────────────────────
// The app speaks in layout-neutral actions — sidebarShow(view),
// sidebarToggle(view), sidebarCollapse(), syncSidebarRail() — and the layout
// chosen in Settings → Appearance → Sidebar layout decides what each one looks like.
// The decisions are the pure SidebarLayout (layout.js); this adapter only
// applies them. `state.wfOpen` / `notesOpen` / `keepersOpen` / `teamsOpen` stay the one answer
// to "is that list expanded", so every refresh path that reads them works the
// same under every layout. Full design: docs/gui.md → Layouts.

const SECTION_TOGGLES = {
  workflows: () => toggleWorkflows(),
  scratches: () => toggleNotes(),
  keepers: () => toggleKeepers(),
  teams: () => toggleTeams(),
};
/// (The adapter's state — sidebarView, panelOut, classicOpen — is declared
/// with sidebarPersistState, which reads it during load.)

function currentLayout() {
  return SidebarLayout.layoutOf(state.settings.layout, { stack: !!state.settings.railStack });
}

function sidebarOpenFlags() {
  return {
    wfOpen: !!state.wfOpen,
    notesOpen: !!state.notesOpen,
    keepersOpen: !!state.keepersOpen,
    teamsOpen: !!state.teamsOpen,
  };
}

function sidebarPlanNow() {
  return SidebarLayout.sidebarPlan(currentLayout().id, {
    active: sidebarView,
    open: sidebarOpenFlags(),
    panelOpen: panelOut,
    stack: !!state.settings.railStack,
    stacked: stackViews,
    sides: stackSides,
    hidden: sidebarHidden(),
  });
}

/// The sidebar a view sits in right now (layout.js `sideOf`).
function viewSide(id) {
  return SidebarLayout.sideOf(currentLayout().id, id, { stack: !!state.settings.railStack, sides: stackSides });
}

/// The split layouts move the views of `plan.right` (with their resizers)
/// into the right-hand sidebar and keep the rest in #sidebar, above its
/// footer, each side in catalogue order. The same nodes move, so their
/// bindings travel with them; nothing moves when the order is already right,
/// so a repaint never blurs a focused field. A side with nothing stacked
/// (Rail's Stack option) is hidden, not folded.
function placeSplitViews(plan) {
  const split = plan.place === "split";
  const sidebar = $("sidebar");
  const right = $("sidebar-right");
  const footer = $("sidebar-footer");
  const nodes = (onRight) =>
    SidebarLayout.SIDEBAR_VIEWS.filter((v) => plan.right.includes(v.id) === onRight)
      .flatMap((v) => [v.resizer, ...v.elements])
      .filter(Boolean)
      .map((id) => $(id))
      .filter(Boolean);
  const arrange = (box, els, before) => {
    const now = [...box.children].filter((c) => els.includes(c));
    if (now.length === els.length && now.every((c, i) => c === els[i])) return;
    for (const el of els) box.insertBefore(el, before);
  };
  arrange(sidebar, nodes(false), footer);
  arrange(right, nodes(true), null);
  right.classList.toggle("hidden", !split || plan.empty.right);
  $("sidebar-right-resizer").classList.toggle("hidden", !split || plan.empty.right);
  sidebar.classList.toggle("layout-empty", plan.empty.left);
  $("sidebar-resizer").classList.toggle("layout-empty", plan.empty.left);
}

/// Toggle the sections whose expanded flag differs from `want` (by view id).
async function setSectionsOpen(want) {
  const jobs = [];
  for (const [id, toggle] of Object.entries(SECTION_TOGGLES)) {
    const key = SidebarLayout.viewOf(id).openKey;
    if (id in want && !!state[key] !== !!want[id]) jobs.push(toggle());
  }
  await Promise.all(jobs).catch(() => {});
}

/// Paint the current layout: body classes, where the views sit, which show
/// and fill, the rail. Idempotent — call it after anything that changes the plan.
async function applySidebarLayout() {
  const layout = currentLayout();
  const plan = sidebarPlanNow();
  const managed = SidebarLayout.managesSections(layout);
  appliedLayout = layout.id;
  const body = document.body.classList;
  for (const l of SidebarLayout.LAYOUTS) body.toggle(`layout-${l.id}`, l.id === layout.id);
  body.toggle("layout-has-rail", plan.rail);
  body.toggle("layout-managed", managed);
  body.toggle("layout-panel-out", plan.panel);
  body.toggle("layout-stacking", plan.stacking);
  body.toggle("layout-view-teams", plan.views.some((v) => v.id === "teams" && v.shown));
  placeSplitViews(plan);
  placeStackDividers(plan.stacked);
  for (const v of plan.views) {
    const def = SidebarLayout.viewOf(v.id);
    for (const id of def.elements) {
      const el = $(id);
      if (!el) continue;
      el.classList.toggle("layout-off", !v.shown);
      el.classList.toggle("layout-fill", v.fill);
    }
    // Layouts that drive the sections size them themselves.
    if (def.resizer && managed) $(def.resizer)?.classList.add("hidden");
  }
  if (!managed) reapplySectionHeights();
  applyDockHeight();
  $("workspace-bar").classList.toggle("layout-off", !plan.workspaceChips);
  for (const m of ["stack", "single", "overlay"]) body.toggle(`panels-${m}`, plan.panels === m);
  // A switch to a one-at-a-time layout with both panels open keeps the inspector.
  if (plan.panels !== "stack" && filesPanel.open && detailsShown()) toggleFilesPanel(false);
  $("files-resizer").classList.toggle("hidden", plan.panels === "overlay" || !filesPanel.open);
  $("details-resizer").classList.toggle("hidden", plan.panels === "overlay" || !detailsShown());
  $("layout-rail").classList.toggle("hidden", !plan.rail);
  $("layout-tabs").classList.toggle("hidden", !plan.viewTabs);
  placeQuickSettings(plan.quickSettings);
  syncRailStackRow();
  syncSidebarRail();
  // What shows is painted above, before any list has to load: expanding a
  // section fetches its data, and a view switch must not wait on that.
  if (managed) {
    await setSectionsOpen(Object.fromEntries(plan.views.map((v) => [v.id, v.expanded])));
  }
  // An overlay panel paints over the panes, and the native browser webviews
  // paint over everything — hide them while it is out (fitAll restores).
  if (layout.overlay && plan.panel) hideBrowserWebviews();
  else fitAll();
}

/// Switch layouts (the setting's change). Classic's open sections are put
/// aside when another layout takes over, and given back on return.
async function switchSidebarLayout(next) {
  const wasManaged = SidebarLayout.managesSections(SidebarLayout.layoutOf(appliedLayout));
  const nowManaged = SidebarLayout.managesSections(SidebarLayout.layoutOf(next));
  panelOut = false;
  if (!wasManaged && nowManaged) {
    classicOpen = sidebarOpenFlags();
  } else if (wasManaged && !nowManaged && classicOpen) {
    await setSectionsOpen({
      workflows: classicOpen.wfOpen,
      scratches: classicOpen.notesOpen,
      keepers: classicOpen.keepersOpen,
      teams: classicOpen.teamsOpen,
    });
    classicOpen = null;
  }
  setSidebarCollapsed(false);
  await applySidebarLayout();
  saveWorkspaces();
}

/// The element of a sidebar side (layout.js `sideOf`).
const SIDEBAR_IDS = { left: "sidebar", right: "sidebar-right" };

/// Fold or unfold the sidebars: both by default (⌘B), or the `sides` given —
/// Rail's rail folds each side on its own.
function setSidebarCollapsed(collapsed, sides = ["left", "right"]) {
  for (const side of sides) $(SIDEBAR_IDS[side]).classList.toggle("collapsed", collapsed);
}

function sidebarFolded(side) {
  return $(SIDEBAR_IDS[side]).classList.contains("collapsed");
}

/// Put a view on screen, as the layout means it: Classic expands the section,
/// Tabbed switches to it, Topbar drops it down; Dock and Split already show
/// every view, Rail switches its right sidebar — or, stacking, adds the view
/// to its stack (Sessions always stays on the left). A folded side comes
/// back — a request to show must show.
async function sidebarShow(id) {
  const layout = currentLayout();
  setSidebarCollapsed(false, [viewSide(id)]);
  if (!SidebarLayout.managesSections(layout)) {
    const def = SidebarLayout.viewOf(id);
    if (def && def.openKey && !state[def.openKey]) await SECTION_TOGGLES[id]();
    fitAll();
    return;
  }
  // Rail's left panel is always Sessions: showing it must not replace the
  // right-hand view. Stacking adds the view to its side's stack.
  if (layout.sections === "some") {
    if (!stackViews.includes(id)) stackViews = SidebarLayout.normalizeStack([...stackViews, id]);
  } else if (!(layout.place === "split" && id === "sessions")) sidebarView = id;
  if (layout.overlay) panelOut = true;
  await applySidebarLayout();
  saveWorkspaces();
}

/// A click on a section's header: Classic collapses or expands it. In the
/// other layouts the header is the view's title and does nothing.
async function sidebarToggle(id) {
  if (!SidebarLayout.managesSections(currentLayout())) return SECTION_TOGGLES[id]();
}

/// ⌘B: hide or bring back the sidebar. Topbar's bar always stays — the key
/// drops its panel down and puts it away instead.
function sidebarCollapse() {
  if (currentLayout().overlay) {
    panelOut = !panelOut;
    applySidebarLayout();
    return;
  }
  setSidebarCollapsed(!sidebarFolded("left"));
  fitAll();
}

/// Where a tour step points under the current layout, made visible first:
/// the workspace chips are the rail's workspace buttons when there is a rail;
/// anything in the sidebar needs the sidebar back (⌘B may have folded it) and,
/// in Topbar, its panel out; a step about a view switches the one-view
/// layouts to that view. `startGuiTour` puts all of it back when it ends.
function tourAnchorFor(id) {
  const layout = currentLayout();
  if (id === "workspace-bar" && layout.rail) return { id: "layout-rail", revealed: false };
  if (id === "sidebar-footer" && layout.rail) {
    toggleRailSettings(true);
    return { id: "rail-settings", revealed: true };
  }
  const el = $(id);
  const box = el && el.closest("#sidebar, #sidebar-right");
  const inSidebar = !!box;
  let revealed = false;
  if (box && box.classList.contains("collapsed")) {
    setSidebarCollapsed(false);
    revealed = true;
  }
  const view = SidebarLayout.SIDEBAR_VIEWS.find((v) => v.elements.includes(id));
  const alwaysShown = layout.place === "split" && !layout.stacking && view?.id === "sessions";
  if (view && layout.sections === "one" && !alwaysShown && sidebarView !== view.id) {
    sidebarView = view.id;
    revealed = true;
  }
  if (view && layout.sections === "some" && !alwaysShown && !stackViews.includes(view.id)) {
    stackViews = SidebarLayout.normalizeStack([...stackViews, view.id]);
    revealed = true;
  }
  if (inSidebar && layout.overlay && !panelOut) {
    panelOut = true;
    revealed = true;
  }
  if (revealed) applySidebarLayout();
  return { id, revealed };
}

function closeOverlayPanel() {
  if (!currentLayout().overlay || !panelOut) return;
  panelOut = false;
  applySidebarLayout();
}

// An overlay panel (Topbar's drop-down) is a popover: a press outside it (and
// outside the bar, a menu or a dialog it opened) puts it away, and so does
// picking a session from it — the point of the layout is that the terminals
// get the room back.
document.addEventListener("mousedown", (ev) => {
  if (!panelOut || !currentLayout().overlay) return;
  const t = ev.target;
  if (!(t instanceof Element)) return;
  if (t.closest("#sidebar, #layout-rail, #context-menu, .dialog-backdrop, .settings-backdrop, #modal-backdrop, .tour-backdrop, .tour-tip")) return;
  closeOverlayPanel();
});
$("sidebar").addEventListener("click", (ev) => {
  if (!panelOut || !currentLayout().overlay) return;
  if (ev.target instanceof Element && ev.target.closest(".session-item")) setTimeout(closeOverlayPanel, 0);
});

/// Repaint the view switcher of the one-view layouts: the rail of Rail
/// and Topbar (workspaces, views with their badges, the inbox, quick settings and
/// an update button when one is found) or Tabbed's tab strip. Cheap, and
/// called after anything that changes a badge.
function syncSidebarRail() {
  if (currentLayout().tabs) return syncSidebarTabs();
  const rail = $("layout-rail");
  if (!rail || !currentLayout().rail) return;
  rail.replaceChildren();
  const button = (cls, html, title, onclick) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = cls;
    b.innerHTML = html;
    b.title = title;
    b.onclick = onclick;
    rail.appendChild(b);
    return b;
  };
  const badge = (n, hot) => (n > 0 ? `<span class="rail-badge${hot ? " hot" : ""}">${n}</span>` : "");
  state.workspaces.forEach((w, i) => {
    const b = button(
      "rail-ws" + (i === state.activeWs ? " active" : ""),
      escapeHtml(SidebarLayout.workspaceInitials(w.name, i)),
      `${w.name} — ⌘${i + 1}`,
      () => switchWorkspace(i)
    );
    b.ondblclick = () => renameWorkspace(i);
    b.oncontextmenu = (ev) => workspaceMenu(ev, i);
    wireWorkspaceDrag(b, i, currentLayout().place === "top" ? "x" : "y");
  });
  button("rail-ws rail-add", svgIcon("plus", 14), "New workspace (⌘N)", () => $("new-ws-btn").click());
  rail.appendChild(Object.assign(document.createElement("div"), { className: "rail-sep" }));
  const plan = sidebarPlanNow();
  const lit = SidebarLayout.railLit(plan, { left: !sidebarFolded("left"), right: !sidebarFolded("right") });
  for (const item of SidebarLayout.railItems(plan.active, { workflows: state.wfUnread.size, keepers: keepersNeedingYou(), teams: teamsRailNeeds }, sidebarHidden())) {
    const on = lit.includes(item.id);
    const stacks = !!plan.stacked;
    const title = stacks
      ? `${item.label} — click to stack or unstack · ⌥-click to show it alone on its side · right-click or drag to move it to the other side`
      : item.label;
    const b = button("rail-view" + (on ? " active" : ""), svgIcon(item.icon, 18) + badge(item.badge, false), title, (ev) => {
      if (b.dataset.dragged) return delete b.dataset.dragged;
      if (stacks) return stackClick(item.id, ev.altKey);
      // A second click on an open view puts it away: Topbar lifts it, Rail
      // folds that view's side (⌘B folds both).
      if (!on) return sidebarShow(item.id);
      if (plan.place !== "split") return sidebarCollapse();
      setSidebarCollapsed(true, [viewSide(item.id)]);
      syncSidebarRail();
      fitAll();
    });
    b.oncontextmenu = (ev) => railViewMenu(ev, item.id);
    if (stacks) b.addEventListener("mousedown", (ev) => dragViewToSide(ev, item.id, b));
  }
  rail.appendChild(Object.assign(document.createElement("div"), { className: "spacer" }));
  const inbox = attentionSummary(inboxActiveRows());
  button("rail-view", svgIcon("inbox", 18) + badge(inbox.total, inbox.blocking > 0), "Inbox (⌘I)", () =>
    $("inbox-btn").click()
  );
  button(
    "rail-view" + (state.insightsNew ? " has-news" : ""),
    svgIcon("bulb", 18),
    state.insightsNew
      ? `Insights — ${state.insightsNew.count} new suggestion${state.insightsNew.count === 1 ? "" : "s"}`
      : "Insights",
    () => openInsights()
  );
  button("rail-view", svgIcon("book", 18), "Skills — what your agent CLIs can run", () => toggleSkills());
  if (updateAvailable && !updateInstalled) {
    button("rail-view rail-update", svgIcon("download", 18), `clash v${updateAvailable} is available — install`, () =>
      startUpdateFlow()
    );
  }
  button(
    "rail-view rail-settings-btn" + (railSettingsOpen ? " active" : ""),
    svgIcon("gear", 18),
    "Quick settings — ⌘, opens every setting",
    () => toggleRailSettings()
  );
}

/// The stack's height shares: each view's body grows by its weight (a CSS
/// variable only the stacking rules read, so no other layout sees it).
function applyStackWeights(on, stacked = stackViews) {
  const grow = SidebarLayout.stackFlex(stacked, stackSides, stackWeights);
  for (const v of SidebarLayout.SIDEBAR_VIEWS) {
    const el = $(v.body);
    if (on) el.style.setProperty("--stack-w", String(grow[v.id]));
    else el.style.removeProperty("--stack-w");
  }
}

/// The stack's own dividers, one between each pair of stacked views (layout.js
/// `stackDividers`), rebuilt on every paint and removed when not stacking.
/// Dragging one moves height between its two neighbours only; a double-click
/// shares the height equally again.
function placeStackDividers(stacked) {
  document.querySelectorAll(".stack-divider").forEach((d) => d.remove());
  applyStackWeights(!!stacked, stacked || stackViews);
  if (!stacked) return;
  for (const { above, below } of SidebarLayout.stackDividers(stacked, stackSides)) {
    const div = document.createElement("div");
    div.className = "stack-divider";
    div.title = "Drag to resize · double-click to share the height equally";
    $(SidebarLayout.viewOf(below).elements[0]).before(div);
    div.addEventListener("mousedown", (e) => dragStackDivider(e, div, above, below));
    div.addEventListener("dblclick", () => {
      stackWeights = SidebarLayout.normalizeStackWeights({});
      applyStackWeights(true);
      saveWorkspaces();
    });
  }
}

function dragStackDivider(e, div, above, below) {
  e.preventDefault();
  const [a, b] = [above, below].map((id) => SidebarLayout.viewOf(id));
  const start = { ...stackWeights };
  const geometry = { hAbove: $(a.body).offsetHeight, hBelow: $(b.body).offsetHeight, minAbove: a.min, minBelow: b.min };
  const y0 = e.clientY;
  div.classList.add("dragging");
  document.body.style.cursor = "row-resize";
  const onMove = (ev) => {
    stackWeights = SidebarLayout.stackResize(start, above, below, { ...geometry, delta: ev.clientY - y0 });
    applyStackWeights(true);
  };
  const onUp = () => {
    document.removeEventListener("mousemove", onMove);
    document.removeEventListener("mouseup", onUp);
    div.classList.remove("dragging");
    document.body.style.cursor = "";
    saveWorkspaces();
  };
  document.addEventListener("mousemove", onMove);
  document.addEventListener("mouseup", onUp);
}

/// A stacking rail icon: on a folded side it brings that side back with the
/// view in it; otherwise it adds or removes the view (⌥: shows it alone on its
/// side), and removing a side's last view folds that side (layout.js
/// `stackToggle`).
async function stackClick(id, solo) {
  if (sidebarFolded(viewSide(id))) return sidebarShow(id);
  const next = SidebarLayout.stackToggle(stackViews, id, { solo, sides: stackSides, hidden: sidebarHidden() });
  stackViews = next.stacked;
  if (next.fold) setSidebarCollapsed(true, [next.fold]);
  await applySidebarLayout();
  saveWorkspaces();
}

/// Move a view to a sidebar (layout.js `stackMove`): stacked there, the side
/// unfolded so the move is seen.
async function moveViewToSide(id, side) {
  const next = SidebarLayout.stackMove(stackViews, stackSides, id, side);
  stackViews = next.stacked;
  stackSides = next.sides;
  setSidebarCollapsed(false, [side]);
  await applySidebarLayout();
  saveWorkspaces();
}

/// What a view offers from its rail icon's right-click, besides placing it.
const RAIL_VIEW_ACTIONS = {
  sessions: [
    { label: "New session…", icon: "plus", run: () => $("new-session-btn").click() },
    { label: "Search in all sessions", icon: "search", hint: "/", run: () => sidebarShow("sessions").then(() => $("search").focus()) },
    { label: "Stash all running", icon: "pause", run: () => $("stash-all-btn").click() },
  ],
  workflows: [
    { label: "New workflow item…", icon: "plus", run: () => $("new-wf-btn").click() },
    { label: "Board", icon: "columns", run: () => openWorkflowBoardTab() },
    { label: "Pull requests", icon: "columns", run: () => openWorkflowPrDashboardTab() },
    { label: "Select items…", run: () => wfToggleSelection() },
  ],
  keepers: [
    { label: "New keeper…", icon: "plus", run: () => newKeeperFlow() },
    { label: "All keepers", icon: "radar", run: () => openKeepersTab() },
  ],
  teams: [
    { label: "New team…", icon: "plus", run: () => newTeamFlow() },
    { label: "Start a team…", icon: "users", run: () => ((state.teamPresets || []).length ? startTeamFlow(null) : newTeamFlow()) },
    { label: "Teams page", icon: "columns", run: () => openTeamsTab() },
  ],
  scratches: [{ label: "New scratch…", icon: "plus", run: () => $("new-note-btn").click() }],
};

/// A rail icon's right-click: the view's own actions, then where it shows —
/// stacking, alone on its side or in the other sidebar; otherwise, show it.
function railViewMenu(ev, id) {
  ev.preventDefault();
  const view = SidebarLayout.viewOf(id);
  const items = (RAIL_VIEW_ACTIONS[id] || []).map((a) => ({ label: a.label, icon: a.icon, hint: a.hint, action: a.run }));
  if (items.length) items.push(null);
  if (currentLayout().stacking) {
    const here = stackSides[id];
    items.push(
      { label: `Show ${view.label} alone on its side`, icon: "expand", hint: "⌥-click", action: () => stackClick(id, true) },
      { label: "Move to left sidebar", icon: "sidebar", hint: here === "left" ? "✓" : "", action: () => moveViewToSide(id, "left") },
      { label: "Move to right sidebar", icon: "sidebar", hint: here === "right" ? "✓" : "", action: () => moveViewToSide(id, "right") }
    );
  } else {
    items.push({ label: `Show ${view.label}`, icon: "eye", action: () => sidebarShow(id) });
  }
  showContextMenu(ev.clientX, ev.clientY, items);
}

/// Drag a view (its rail icon, or its header in a sidebar) to the half of the
/// window it should sit in (layout.js `stackDropSide`). Pointer-driven, with a
/// hint over the landing side; a press that never moves stays a click, and a
/// drag swallows the click that follows it (`src.dataset.dragged`).
function dragViewToSide(e, id, src) {
  if (e.button !== 0 || !currentLayout().stacking) return;
  const x0 = e.clientX;
  const y0 = e.clientY;
  let hint = null;
  let side = null;
  const onMove = (ev) => {
    if (!hint && Math.hypot(ev.clientX - x0, ev.clientY - y0) < 6) return;
    if (!hint) {
      hint = document.createElement("div");
      hint.className = "stack-drop-hint";
      document.body.appendChild(hint);
      hideBrowserWebviews();
      document.body.style.cursor = "grabbing";
    }
    side = SidebarLayout.stackDropSide(ev.clientX, window.innerWidth);
    const box = $(SIDEBAR_IDS[side]);
    const r = box.classList.contains("hidden") || box.classList.contains("layout-empty") || sidebarFolded(side)
      ? null
      : box.getBoundingClientRect();
    const w = r ? r.width : 280;
    hint.style.left = `${r ? r.left : side === "left" ? $("main").getBoundingClientRect().left : window.innerWidth - w}px`;
    hint.style.width = `${w}px`;
    hint.textContent = `${SidebarLayout.viewOf(id).label} → ${side} sidebar`;
  };
  const onUp = () => {
    document.removeEventListener("mousemove", onMove);
    document.removeEventListener("mouseup", onUp);
    if (!hint) return;
    hint.remove();
    document.body.style.cursor = "";
    if (src) src.dataset.dragged = "1";
    // A header's own click (Classic's collapse) must not follow a drag either.
    setTimeout(() => src && delete src.dataset.dragged, 0);
    if (side && side !== stackSides[id]) moveViewToSide(id, side);
    else fitAll();
  };
  document.addEventListener("mousemove", onMove);
  document.addEventListener("mouseup", onUp);
}

// A view's header drags it to the other sidebar while Rail stacks.
for (const v of SidebarLayout.SIDEBAR_VIEWS) {
  const h = v.header && $(v.header);
  if (h) h.addEventListener("mousedown", (ev) => {
    if (ev.target instanceof Element && ev.target.closest("button")) return;
    dragViewToSide(ev, v.id, h);
  });
}

/// Tabbed's tab strip: one tab per view, badged like the rail's icons.
function syncSidebarTabs() {
  const strip = $("layout-tabs");
  if (!strip) return;
  strip.replaceChildren();
  const plan = sidebarPlanNow();
  for (const item of SidebarLayout.railItems(plan.active, { workflows: state.wfUnread.size, keepers: keepersNeedingYou(), teams: teamsRailNeeds }, sidebarHidden())) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "layout-tab" + (item.active ? " active" : "");
    b.setAttribute("role", "tab");
    b.setAttribute("aria-selected", item.active ? "true" : "false");
    b.title = item.label;
    b.innerHTML =
      svgIcon(item.icon, 13) +
      `<span class="layout-tab-label">${escapeHtml(item.label)}</span>` +
      (item.badge > 0 ? `<span class="rail-badge">${item.badge}</span>` : "");
    b.onclick = () => sidebarShow(item.id);
    strip.appendChild(b);
  }
}

/// Where the quick settings live (layout.js `quickSettings`): Classic's
/// sidebar footer, or the rail's ⚙ popover. The same nodes move, so their
/// bindings travel with them.
function placeQuickSettings(where) {
  const body = $("settings-body");
  const home = where === "popover" ? $("rail-settings") : $("sidebar-footer");
  if (body.parentElement !== home) {
    if (where === "popover") home.appendChild(body);
    else home.insertBefore(body, home.querySelector(".footer-row"));
  }
  if (where !== "popover" && railSettingsOpen) toggleRailSettings(false);
}

/// Open or close the rail's ⚙ popover. It paints over the panes, so the
/// native browser webviews hide while it is out (overlayOut).
function toggleRailSettings(open = !railSettingsOpen) {
  railSettingsOpen = !!open && currentLayout().rail;
  $("rail-settings").classList.toggle("hidden", !railSettingsOpen);
  if (railSettingsOpen) {
    closeOverlayPanel();
    syncQuickSettings();
    hideBrowserWebviews();
  } else {
    fitAll();
  }
  syncSidebarRail();
}

// A press outside the popover (and outside a menu or dialog it opened) puts
// it away; the ⚙ itself toggles.
document.addEventListener("mousedown", (ev) => {
  if (!railSettingsOpen) return;
  const t = ev.target;
  if (!(t instanceof Element)) return;
  if (t.closest("#rail-settings, .rail-settings-btn, #context-menu, .dialog-backdrop, .settings-backdrop, .tour-backdrop, .tour-tip")) return;
  toggleRailSettings(false);
});

/// Re-open the sections and re-apply the geometry saved in gui-state.json.
/// localStorage is only a same-session cache the bare WKWebView loses, so the
/// disk copy seeds it back before anything measures.
async function restoreSidebarState() {
  if (!savedSidebar) return;
  if (savedSidebar.sizes && typeof savedSidebar.sizes === "object") {
    try {
      localStorage.setItem("clash-panel-sizes", JSON.stringify(savedSidebar.sizes));
    } catch (e) {
      void e;
    }
    loadPanelSizes();
  }
  const open = savedSidebar.open || {};
  const jobs = [];
  if (open.wf && !state.wfOpen) jobs.push(toggleWorkflows());
  if (open.notes && !state.notesOpen) jobs.push(toggleNotes());
  if (open.keepers && !state.keepersOpen) jobs.push(toggleKeepers());
  if (open.teams && !state.teamsOpen) jobs.push(toggleTeams());
  if (open.settings) toggleSettings(true);
  filesPanel.showIgnored = !!savedSidebar.files?.showIgnored;
  filesPanel.changedOnly = !!savedSidebar.files?.changedOnly;
  if (open.files) toggleFilesPanel(true);
  await Promise.all(jobs).catch(() => {});
  if (SidebarLayout.viewOf(savedSidebar.view)) sidebarView = savedSidebar.view;
  // A stack saved before views had sides never listed Sessions, which was
  // always shown; it keeps showing.
  const savedStack = savedSidebar.stack && !savedSidebar.stackSides ? [...savedSidebar.stack, "sessions"] : savedSidebar.stack;
  stackViews = SidebarLayout.normalizeStack(savedStack);
  stackSides = SidebarLayout.normalizeSides(savedSidebar.stackSides);
  stackWeights = SidebarLayout.normalizeStackWeights(savedSidebar.stackWeights);
  if (SidebarLayout.managesSections(currentLayout())) classicOpen = sidebarOpenFlags();
  reapplySectionHeights();
}

// ── Sidebar section heights (WORKFLOWS / KEEPERS / TEAMS / SCRATCHES) ───
// The collapsible lower sidebar sections get a draggable divider on top so
// the user can trade vertical space between them and the session list (which
// flexes to absorb the difference). Heights persist alongside panel widths.

const MIN_SECTION_H = 56; // section label + one row
const MIN_SESSION_H = 80; // keep the session list usable

function panelSize(key) {
  try {
    return JSON.parse(localStorage.getItem("clash-panel-sizes") || "{}")[key];
  } catch (e) {
    void e;
    return undefined;
  }
}

/// Apply a section's persisted height when it's expanded (clamped so the
/// session list keeps a usable minimum), or clear it and hide the divider when
/// collapsed. With no saved height the section keeps its default content-sized,
/// CSS-capped look. Re-run on toggle and on window resize (to re-clamp).
function applySectionHeight(sectionId, resizerId, open, key) {
  const section = $(sectionId);
  const resizer = $(resizerId);
  if (!open) {
    section.style.height = "";
    section.style.maxHeight = "";
    resizer.classList.add("hidden");
    return;
  }
  resizer.classList.remove("hidden");
  const want = panelSize(key);
  if (!want) {
    // No saved height: keep the default content-sized, 35%-capped look.
    section.style.height = "";
    section.style.maxHeight = "";
    return;
  }
  // Sidebar hidden (⌘B collapse): keep the current inline height as-is —
  // re-clamping against a zero-height layout would wrongly shrink it.
  if ($("sidebar").offsetHeight === 0) return;
  // Reset before measuring so the clamp reads the true available give.
  section.style.height = "";
  section.style.maxHeight = "";
  const give = Math.max(0, $("session-list").offsetHeight - MIN_SESSION_H);
  const h = Math.max(MIN_SECTION_H, Math.min(section.offsetHeight + give, want));
  section.style.height = h + "px";
  section.style.maxHeight = "none";
}

function reapplySectionHeights() {
  applySectionHeight("keepers-section", "keepers-resizer", state.keepersOpen, "keepersHeight");
  applySectionHeight("teams-section", "teams-resizer", state.teamsOpen && teamsOn(), "teamsHeight");
  applySectionHeight("notes-section", "notes-resizer", state.notesOpen, "notesHeight");
  applySectionHeight("wf-section", "wf-resizer", state.wfOpen, "wfHeight");
}

/// Drag the divider to set the section height. The session list (the only
/// flexing item above) gives up its space, so the amount available to grow is
/// fixed at mousedown — a simple delta model, no live anchor tracking.
function initSectionResizer(handleId, sectionId, key) {
  const handle = $(handleId);
  const section = $(sectionId);
  handle.addEventListener("mousedown", (e) => {
    e.preventDefault();
    handle.classList.add("dragging");
    document.body.style.cursor = "row-resize";
    const startY = e.clientY;
    const startH = section.offsetHeight;
    const maxH = startH + Math.max(0, $("session-list").offsetHeight - MIN_SESSION_H);
    section.style.maxHeight = "none"; // allow growth past the CSS cap
    const onMove = (ev) => {
      const h = Math.max(MIN_SECTION_H, Math.min(maxH, startH + (startY - ev.clientY)));
      section.style.height = h + "px";
    };
    const onUp = () => {
      document.removeEventListener("mousemove", onMove);
      document.removeEventListener("mouseup", onUp);
      handle.classList.remove("dragging");
      document.body.style.cursor = "";
      savePanelSize(key, section.offsetHeight);
    };
    document.addEventListener("mousemove", onMove);
    document.addEventListener("mouseup", onUp);
  });
}

initSectionResizer("keepers-resizer", "keepers-section", "keepersHeight");
initSectionResizer("teams-resizer", "teams-section", "teamsHeight");
initSectionResizer("notes-resizer", "notes-section", "notesHeight");
initSectionResizer("wf-resizer", "wf-section", "wfHeight");
reapplySectionHeights();
window.addEventListener("resize", reapplySectionHeights);

$("new-ws-btn").onclick = newWorkspace;
