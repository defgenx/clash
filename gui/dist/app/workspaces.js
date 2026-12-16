// ── Workspace persistence (layout + session ownership) ─────────
// Primary store is a disk file via the backend (gui-state.json) — the
// bare-binary WKWebView's localStorage is not reliably persisted across
// restarts. localStorage is kept as a same-session fallback only.

let saveTimer = null;

function workspacesJson() {
  const browserTabs = [];
  const viewTabs = [];
  for (const [id, e] of state.open) {
    if (e.kind === "browser") {
      browserTabs.push({ id, url: e.url, name: e.name, renamed: !!e.renamed, ...(e.openedBy ? { openedBy: e.openedBy } : {}) });
    } else if (TabOrder.restorableView(id)) {
      // Rebuilt from the key at boot (restoreViewTab); the name and a workflow
      // tab's sub-view are kept so the restore lands where we were.
      const ts = id.startsWith("view:workflow:")
        ? wfTabState.get(id.slice("view:workflow:".length))
        : null;
      viewTabs.push({ id, name: e.name, subView: ts ? ts.subView : null });
    }
  }
  return JSON.stringify({
    workspaces: state.workspaces.map((w) => ({
      name: w.name,
      panes: w.panes,
      sessions: w.sessions,
      layout: w.layout,
      // "Where we were": which pane was focused and whether it was zoomed, so a
      // relaunch restores the exact view — not just the set of open tabs.
      focused: w.focused,
      zoomed: w.zoomed,
    })),
    browserTabs,
    viewTabs,
    // Tab strip order (drag to reorder); shell terminals don't survive a relaunch.
    tabOrder: [...state.open.keys()].filter((id) => !isShellTerm(id)),
    active: state.activeWs,
    // Only the GUI-local settings. The cross-frontend ones live in config.toml
    // from the migration onward; keeping a copy here would let this blob — or
    // WKWebView's localStorage, which is not HOME-isolated — quietly overwrite
    // a hand-edited config.toml on the next boot (plan Finding 5).
    settings: guiLocalSettings(),
    // Sidebar geometry + which sections are open. Duplicated from
    // localStorage ("clash-panel-sizes") because the bare WKWebView loses
    // localStorage — gui-state.json is the durable copy, seeded back at boot.
    sidebar: sidebarPersistState(),
    // First-run guided tour: shown once, rerunnable from Settings.
    tour: { seen: tourSeen, itemSeen: itemTourSeen },
    // The first-launch setup checklist: shown once, reopened from Settings.
    setup: { seen: setupSeen },
    // Inbox rows snoozed until they change or for an hour (attention.js), the
    // Inbox tab's mode, and when you last left the window (the stream's "since").
    inbox: { snoozes: inboxSnoozes, mode: inboxMode, seenAt: streamSeenAt },
    // Which sessions show as their conversation, and the new-session pick.
    faces: sessionFaces,
    // The Insights run whose suggestions were seen (its inbox row is gone).
    insights: { seenRun: insightsSeenRun },
    // The diff viewer's layout and options (diff-view.js diffPrefsFrom).
    diffView: diffPrefs,
  });
}

/// What the sidebar looks like right now, for persistence: open/collapsed per
/// section plus every panel size (widths + section heights).
// Sidebar layout adapter state (see "Sidebar layout adapter").
/// The view the one-view layouts show.
let sidebarView = "sessions";
/// Whether an overlay layout's panel (Topbar's drop-down) is out.
let panelOut = false;
/// The views Rail's Stack option shows together (layout.js `normalizeStack`),
/// and the sidebar each one sits in (`normalizeSides`).
let stackViews = SidebarLayout.DEFAULT_STACK.slice();
let stackSides = SidebarLayout.normalizeSides({});
/// The stack's share of the height per view, set by its dividers (`stackResize`).
let stackWeights = SidebarLayout.normalizeStackWeights({});
/// Whether the rail's ⚙ quick-settings popover is out (Rail, Topbar).
let railSettingsOpen = false;
/// Classic's own open sections, kept while another layout drives the flags —
/// switching back restores them, and they are what gets persisted.
let classicOpen = null;
/// The layout last painted — what a switch moves away from.
let appliedLayout = "classic";

function sidebarPersistState() {
  let sizes = {};
  try {
    sizes = JSON.parse(localStorage.getItem("clash-panel-sizes") || "{}");
  } catch (e) {
    void e;
  }
  return {
    // Classic's own sections, even while another layout drives the flags.
    open: {
      keepers: !!(classicOpen ? classicOpen.keepersOpen : state.keepersOpen),
      teams: !!(classicOpen ? classicOpen.teamsOpen : state.teamsOpen),
      notes: !!(classicOpen ? classicOpen.notesOpen : state.notesOpen),
      wf: !!(classicOpen ? classicOpen.wfOpen : state.wfOpen),
      settings: !$("settings-body").classList.contains("hidden"),
      files: filesPanel.open,
    },
    files: { showIgnored: filesPanel.showIgnored, changedOnly: filesPanel.changedOnly },
    view: sidebarView,
    stack: stackViews,
    stackSides,
    stackWeights,
    sizes,
  };
}

/// The settings blob minus everything that now lives in config.toml.
function guiLocalSettings() {
  // Until loadSettings() resolves, `state.settings` still holds the in-code
  // defaults — the persisted values are parked, not applied. A flush in that
  // window (blur/pagehide fire on any click away, and they run before boot
  // finishes) would write defaults into the blob, and the next boot would
  // migrate those defaults straight over the user's real config.toml values.
  // Echo back what we read instead, verbatim.
  if (!settingsResolved) return loadedSettingsBlob || {};
  const out = {};
  for (const [key, value] of Object.entries(state.settings)) {
    if (!sharedSettingKeys.has(key)) out[key] = value;
  }
  return out;
}

/// Write the workspace/layout state to disk *now*, bypassing the debounce.
/// Called when clash loses focus / is hidden / is closing so the latest
/// "where we were" is never lost to a pending debounce timer. Returns the
/// disk-write promise so callers that must guarantee the write lands before
/// something drastic (e.g. an update re-exec) can await it; the always-.catch
/// means the promise resolves even on failure. Event-listener callers ignore
/// the return and stay fire-and-forget.
function flushWorkspaces() {
  clearTimeout(saveTimer);
  const json = workspacesJson();
  try {
    localStorage.setItem("clash-workspaces", json);
  } catch (e) {
    void e;
  }
  return invoke("save_gui_state", { stateJson: json }).catch(() => {});
}

function saveWorkspaces() {
  const json = workspacesJson();
  try {
    localStorage.setItem("clash-workspaces", json);
  } catch (e) {
    console.error("saveWorkspaces (localStorage) failed:", e);
  }
  // Debounced disk write — frequent calls during drag/assign collapse to one
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => {
    invoke("save_gui_state", { stateJson: workspacesJson() }).catch((e) =>
      console.error("save_gui_state failed:", e)
    );
  }, 250);
}

/// The raw settings blob from the persisted state, awaiting validation.
///
/// Validation and migration happen in Rust (`config_migrate_gui_blob`), so the
/// range checks and legacy fixups exist once and the TUI can reuse them — this
/// used to be ~50 lines of hand-written per-key checks that duplicated the
/// schema's own constraints. `applyWorkspacesData` is synchronous and runs
/// before the first paint, so it parks the blob here and `loadSettings()`
/// awaits the backend.
let pendingSettingsBlob = null;
/// The same blob, kept after `loadSettings()` consumes it, so a flush that races
/// boot can echo it back instead of persisting unresolved defaults.
let loadedSettingsBlob = null;
/// Whether the parked blob may seed the one-shot migration into config.toml.
/// False for anything read from localStorage — see `loadWorkspaces`.
let pendingSettingsMigratable = false;
/// Set once `loadSettings()` has applied real values to `state.settings`.
let settingsResolved = false;
/// Setting keys that live in config.toml rather than gui-state.json. Filled
/// from the backend (the schema is the source of truth), so this never drifts.
let sharedSettingKeys = new Set();
/// Sidebar geometry + open sections from the persisted blob, applied at boot.
let savedSidebar = null;
/// Whether the guided tour already ran once (completed or skipped). A
/// top-level blob field like `sidebar` — not a setting, so it stays out of
/// the schema-validated settings blob.
let tourSeen = false;
/// Whether the workflow item tour already ran once — same rules as `tourSeen`.
let itemTourSeen = false;
/// Whether the setup checklist was shown once — same rules as `tourSeen`.
let setupSeen = false;

function applyWorkspacesData(data, { migratable = false } = {}) {
  if (!data) return false;
  // Same first-source-wins rule as settings: disk before localStorage.
  if (data.sidebar && typeof data.sidebar === "object" && !savedSidebar) {
    savedSidebar = data.sidebar;
  }
  if (data.tour && data.tour.seen) tourSeen = true;
  if (data.tour && data.tour.itemSeen) itemTourSeen = true;
  if (data.setup && data.setup.seen) setupSeen = true;
  if (data.inbox) {
    inboxSnoozes = normalizeSnoozes(data.inbox.snoozes);
    if (data.inbox.mode === "stream" || data.inbox.mode === "list") inboxMode = data.inbox.mode;
    if (Number.isFinite(data.inbox.seenAt) && data.inbox.seenAt > 0) streamSeenAt = streamSince = data.inbox.seenAt;
  }
  if (data.faces) sessionFaces = normalizeFaces(data.faces);
  if (data.insights && typeof data.insights.seenRun === "string") insightsSeenRun = data.insights.seenRun;
  if (data.diffView) Object.assign(diffPrefs, DiffView.diffPrefsFrom(data.diffView));
  // Settings ride along with the workspaces blob but load independently — a
  // fresh install with no workspaces yet still gets its saved settings. First
  // source wins: loadWorkspaces tries disk before the localStorage fallback,
  // and the fallback must not override what disk already provided.
  if (data.settings && typeof data.settings === "object" && !pendingSettingsBlob) {
    pendingSettingsBlob = data.settings;
    loadedSettingsBlob = data.settings;
    pendingSettingsMigratable = migratable;
  }
  if (!Array.isArray(data.workspaces) || !data.workspaces.length) return false;
  // Shell terminals die with the app (in-process daemon) — drop any
  // persisted from the previous run. Browser tabs survive: their URLs
  // are persisted and the webviews are recreated lazily.
  const livePane = (p) => (p && isShellTerm(p) ? null : p);
  // Ownership of a tab that won't come back would linger forever: only the
  // view tabs listed in `viewTabs` are rebuilt (see restoreWorkspaceSessions).
  const views = new Set(
    (Array.isArray(data.viewTabs) ? data.viewTabs : []).map((t) => t && t.id)
  );
  const restorable = (id) => !isShellTerm(id) && (!id.startsWith("view:") || views.has(id));
  state.workspaces = data.workspaces.map((w) => {
    const panes =
      Array.isArray(w.panes) && w.panes.length ? w.panes.map(livePane) : [null];
    // Restore the focused pane (clamped to the pane count) and zoom, so the
    // relaunched app lands on the same view we left.
    const focused =
      Number.isInteger(w.focused) && w.focused >= 0 && w.focused < panes.length
        ? w.focused
        : 0;
    return {
      name: w.name || "ws",
      panes,
      focused,
      zoomed: !!w.zoomed && panes.length > 1,
      sessions: Array.isArray(w.sessions) ? w.sessions.filter(restorable) : [],
      // Split tree (pane-layout.js); renderPanes falls back to the balanced
      // grid when it no longer matches the pane count. `colFracs`/`rowFracs`
      // are the pre-tree grid sizes, read once to seed that fallback.
      layout: w.layout,
      colFracs: Array.isArray(w.colFracs) ? w.colFracs : undefined,
      rowFracs: Array.isArray(w.rowFracs) ? w.rowFracs : undefined,
    };
  });
  pendingBrowserTabs = Array.isArray(data.browserTabs) ? data.browserTabs : [];
  pendingWorkflowTabs = Array.isArray(data.viewTabs) ? data.viewTabs : [];
  pendingTabOrder = Array.isArray(data.tabOrder) ? data.tabOrder : [];
  state.activeWs = Math.min(data.active || 0, state.workspaces.length - 1);
  return true;
}

let pendingWorkflowTabs = []; // persisted workflow tabs awaiting restore at boot
let pendingTabOrder = []; // persisted tab strip order, applied once tabs are restored

async function loadWorkspaces() {
  try {
    const raw = await invoke("load_gui_state");
    // `migratable`: only the disk blob may seed the one-shot settings migration.
    // WKWebView's localStorage resolves the real user home even when clash runs
    // under an isolated HOME, so a stale copy there must never be allowed to
    // write into config.toml (plan Finding 5).
    if (raw && applyWorkspacesData(JSON.parse(raw), { migratable: true })) return;
  } catch (e) {
    console.error("load_gui_state failed:", e);
  }
  try {
    const raw = localStorage.getItem("clash-workspaces");
    if (raw) applyWorkspacesData(JSON.parse(raw), { migratable: false });
  } catch (e) {
    console.error("loadWorkspaces (localStorage) failed:", e);
  }
}

/// Resolve settings through the backend, then apply them to `state.settings`.
///
/// Two halves, one schema: the cross-frontend keys come back from config.toml,
/// the GUI-local ones come back validated and normalised from the same Rust
/// property table (including the legacy `embedLinks` → `linkOpen` fixup). Must
/// be awaited before the first paint — `applyTheme` and `syncSettingsUi` both
/// read `state.settings`.
async function loadSettings() {
  const blob = pendingSettingsBlob;
  const migratable = pendingSettingsMigratable;
  pendingSettingsBlob = null;
  pendingSettingsMigratable = false;

  let result = null;
  try {
    result = migratable
      ? await invoke("config_migrate_gui_blob", { blob: blob || {} })
      : await invoke("config_get");
  } catch (e) {
    console.error("loading settings failed:", e);
  }
  if (!result) {
    // A backend that can't answer must not leave the window unstyled; the
    // in-code defaults already in state.settings stand in. Deliberately *not*
    // marked resolved: with no answer we don't know which keys are shared, so
    // the blob keeps being echoed back rather than rewritten from a guess.
    if (blob) Object.assign(state.settings, blob);
    return;
  }

  sharedSettingKeys = new Set(
    Object.keys(result.settings || {}).filter((k) => k in state.settings)
  );
  // A non-migratable (localStorage) blob still supplies the GUI-local half.
  if (blob && !migratable) {
    for (const [key, value] of Object.entries(blob)) {
      if (!sharedSettingKeys.has(key) && key in state.settings) state.settings[key] = value;
    }
  }
  Object.assign(state.settings, result.guiLocal || {});
  Object.assign(state.settings, result.settings || {});
  settingsResolved = true;

  for (const warning of result.warnings || []) dlog(`settings: ${warning}`);
  for (const issue of result.issues || []) dlog(`config: ${issue}`);
  if (result.error) showConfigError(result.error);
  if (result.applied && result.applied.length) {
    dlog(`settings migrated into config.toml: ${result.applied.join(", ")}`);
    // Rewrite the blob without the migrated keys straight away, so even one
    // crash later they cannot come back and overwrite config.toml.
    await flushWorkspaces();
  }
}

/// Persist one setting to wherever it lives.
///
/// Cross-frontend settings round-trip through config.toml (so the TUI agrees and
/// the schema validates them); GUI-local ones stay in gui-state.json.
function persistSetting(key) {
  if (!sharedSettingKeys.has(key)) {
    saveWorkspaces();
    return;
  }
  invoke("config_set", { key, value: state.settings[key] }).catch((e) => {
    console.error(`config_set ${key} failed:`, e);
    flashToast(`Could not save ${key}: ${e}`);
  });
}

/// Tabs being reopened behind the panes at boot: opening one shows it in no pane.
const openingBehind = new Set();

/// A saved view tab comes back when it is rebuilt from its key and, for one
/// showing a session, that session still exists.
function viewComesBack(id) {
  if (!TabOrder.restorableView(id)) return false;
  return !TabOrder.sessionView(id) || state.sessions.some((s) => s.id === tabSession(id));
}

function savedView(id) {
  return pendingWorkflowTabs.find((t) => t && t.id === id);
}

/// Reopen the tabs of the last run: those in a pane into their pane, every
/// other one behind the panes of its workspace. Running sessions re-attach;
/// stashed ones reopen as deferred tabs that resume only when first
/// focused/clicked. Sessions gone from disk are cleared from their slots.
async function restoreWorkspaceSessions() {
  // A persisted id can be stale in two ways: `/clear` re-keyed the registry,
  // and `claude --resume` forks the conversation into a new transcript (healed
  // into the registry by `heal_registry_forks` at backend startup). Either way
  // list_sessions now reports a DIFFERENT id than we saved. Resolve every
  // persisted id forward — panes AND workspace ownership, not just panes: an
  // owned-but-not-open session whose id moved would otherwise be pruned from
  // `w.sessions` while its current id, owned by nobody, surfaces under
  // UNASSIGNED on every relaunch. Unknown ids pass through unchanged.
  const saved = persistedSessionIds(state.workspaces, isRealSessionId);
  if (saved.length) {
    try {
      const resolved = await invoke("resolve_session_ids", { ids: saved });
      const remap = new Map();
      saved.forEach((id, i) => {
        if (resolved[i] && resolved[i] !== id) remap.set(id, resolved[i]);
      });
      if (remapWorkspaceIds(state.workspaces, remap)) saveWorkspaces();
      pendingTabOrder = pendingTabOrder.map((id) => remap.get(id) || id);
    } catch (e) {
      console.error("resolve_session_ids failed:", e);
    }
  }

  const byId = new Map(state.sessions.map((s) => [s.id, s]));
  const savedActive = state.activeWs;
  // The restore loop drives w.focused pane-by-pane as it assigns sessions, so
  // remember the saved focus per workspace and restore it afterwards — that's
  // the pane we were actually on.
  const savedFocused = state.workspaces.map((w) => w.focused);
  for (let wi = 0; wi < state.workspaces.length; wi++) {
    const w = state.workspaces[wi];
    for (let pi = 0; pi < w.panes.length; pi++) {
      const sid = w.panes[pi];
      if (!sid) continue;
      if (isBrowserTab(sid)) continue; // restored separately
      if (sid.startsWith("view:")) {
        if (viewComesBack(sid)) {
          state.activeWs = wi;
          w.focused = pi;
          await restoreViewTab(sid, savedView(sid));
        } else {
          w.panes[pi] = null;
        }
        continue;
      }
      const s = byId.get(sid);
      if (!s) {
        w.panes[pi] = null; // gone from disk — drop the empty slot
        continue;
      }
      state.activeWs = wi;
      w.focused = pi;
      await openSession(sid, null, { defer: !s.is_running });
    }
  }
  // The tabs no pane showed come back too, behind the panes of their workspace.
  const shown = new Set(state.workspaces.flatMap((w) => w.panes).filter(Boolean));
  for (const id of TabOrder.backgroundTabs(pendingTabOrder, shown)) {
    if (state.open.has(id) || isBrowserTab(id) || isShellTerm(id)) continue;
    const wi = tabWorkspace(id);
    const view = id.startsWith("view:");
    if (wi < 0 || (view ? !viewComesBack(id) : !byId.has(id))) continue;
    state.activeWs = wi;
    openingBehind.add(id);
    try {
      if (view) await restoreViewTab(id, savedView(id));
      else await openSession(id, null, { defer: !byId.get(id).is_running });
    } catch (e) {
      console.error(`restoring tab ${id} failed:`, e);
    } finally {
      openingBehind.delete(id);
    }
  }
  pendingWorkflowTabs = [];
  reorderOpenTabs(TabOrder.applyOrder([...state.open.keys()], pendingTabOrder));
  pendingTabOrder = [];
  state.activeWs = savedActive;
  // Restore the focused pane we left off on (clamped), without focusing the
  // terminal — focusing a deferred/stashed tab would auto-resume it, and resume
  // should stay a deliberate click.
  state.workspaces.forEach((w, i) => {
    const f = savedFocused[i];
    w.focused = Number.isInteger(f) && f >= 0 && f < w.panes.length ? f : 0;
  });
  syncActiveToFocused();
  renderAll();
}

function renderAll() {
  renderWorkspaceBar();
  renderPanes();
  renderTabs();
  renderSidebar();
}

// ── Workspace bar ───────────────────────────────────────────────

function renderWorkspaceBar() {
  const chips = $("workspace-chips");
  chips.innerHTML = "";
  state.workspaces.forEach((w, i) => {
    const chip = document.createElement("div");
    chip.className = "ws-chip" + (i === state.activeWs ? " active" : "");
    chip.title = `${w.name} — ⌘${i + 1}`;
    chip.innerHTML = `<span class="n">${i + 1}</span><span class="label">${escapeHtml(
      w.name
    )}</span>`;
    if (state.workspaces.length > 1) {
      const close = document.createElement("span");
      close.className = "ws-close";
      close.innerHTML = svgIcon("x", 11);
      close.title = "Close workspace and remove its sessions (⌘⇧W)";
      close.onclick = (ev) => {
        ev.stopPropagation();
        state.activeWs = i;
        closeWorkspace();
      };
      chip.appendChild(close);
    }
    chip.onclick = () => switchWorkspace(i);
    chip.ondblclick = () => renameWorkspace(i);
    chip.oncontextmenu = (ev) => workspaceMenu(ev, i);
    wireWorkspaceDrag(chip, i, "x");
    chips.appendChild(chip);
  });
  if (typeof syncSidebarRail === "function") syncSidebarRail();
}

/// Drag a workspace (a sidebar chip, `axis` "x", or a rail button, "y") to
/// reorder. Mouse-driven like the pane drag: the rail repaints on every badge
/// change, which would orphan an HTML5 drag source mid-drag.
function wireWorkspaceDrag(el, i, axis) {
  el.dataset.wsIndex = String(i);
  el.addEventListener("mousedown", (ev) => {
    if (ev.button !== 0 || ev.target.closest(".ws-close")) return;
    const box = el.parentElement;
    const x0 = ev.clientX;
    const y0 = ev.clientY;
    let dragging = false;
    let before;
    const onMove = (e) => {
      if (e.buttons === 0) return onUp(e);
      if (!dragging) {
        if (Math.hypot(e.clientX - x0, e.clientY - y0) < PANE_DRAG_THRESHOLD_PX) return;
        dragging = true;
        window.getSelection()?.removeAllRanges();
        document.body.classList.add("ws-dragging");
      }
      e.preventDefault();
      before = workspaceDropBefore(box, axis, e.clientX, e.clientY);
      markWorkspaceDrop(box, i, before);
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove, true);
      window.removeEventListener("mouseup", onUp, true);
      if (!dragging) return;
      document.body.classList.remove("ws-dragging");
      markWorkspaceDrop(box, i, undefined);
      // The release clicks whatever is under it: it must not also switch.
      const swallow = (e) => {
        e.stopPropagation();
        e.preventDefault();
      };
      window.addEventListener("click", swallow, { capture: true, once: true });
      setTimeout(() => window.removeEventListener("click", swallow, true), 0);
      if (before !== undefined) reorderWorkspace(i, before);
    };
    window.addEventListener("mousemove", onMove, true);
    window.addEventListener("mouseup", onUp, true);
  });
}

/// Where a workspace drag at (x, y) over `box` lands: the index of the
/// workspace it goes in front of, null for the end, undefined when the
/// pointer is over no workspace.
function workspaceDropBefore(box, axis, x, y) {
  const hit = document.elementFromPoint(x, y)?.closest("[data-ws-index]");
  if (!hit || hit.parentElement !== box) return undefined;
  const r = hit.getBoundingClientRect();
  const after = axis === "y" ? y > r.top + r.height / 2 : x > r.left + r.width / 2;
  const at = Number(hit.dataset.wsIndex) + (after ? 1 : 0);
  return at >= state.workspaces.length ? null : at;
}

function markWorkspaceDrop(box, from, before) {
  for (const el of box.querySelectorAll(".ws-drop-before, .ws-drop-after")) {
    el.classList.remove("ws-drop-before", "ws-drop-after");
  }
  if (before === undefined || !workspaceOrderAfter(from, before)) return;
  const all = box.querySelectorAll("[data-ws-index]");
  const el = before === null ? all[all.length - 1] : all[before];
  if (el) el.classList.add(before === null ? "ws-drop-after" : "ws-drop-before");
}

/// The workspace list with `from` moved in front of index `before` (null =
/// the end), or null when that changes nothing — TabOrder's rule.
function workspaceOrderAfter(from, before) {
  const list = state.workspaces;
  return TabOrder.moveKey(list, list[from], before === null ? null : list[before]);
}

/// Reorder the workspaces; the active one stays active wherever it lands.
/// Ownership lives on the workspace objects, so only indices move.
function reorderWorkspace(from, before) {
  const order = workspaceOrderAfter(from, before);
  if (!order) return;
  const active = ws();
  state.workspaces.splice(0, state.workspaces.length, ...order);
  state.activeWs = state.workspaces.indexOf(active);
  saveWorkspaces();
  renderWorkspaceBar();
  renderTabs();
  renderSidebar();
}

/// A workspace's right-click menu — shared by the sidebar chips and the
/// layouts' rail, so both offer the same actions.
function workspaceMenu(ev, i) {
  const w = state.workspaces[i];
  if (!w) return;
  ev.preventDefault();
  ev.stopPropagation();
  // Only sessions that still exist (and aren't wild) are killable.
  const known = new Set(
    state.sessions.filter((s) => s.source !== "Wild").map((s) => s.id)
  );
  const ids = w.sessions.filter((sid) => known.has(sid));
  showContextMenu(ev.clientX, ev.clientY, [
    { label: "Rename workspace…", icon: "pencil", hint: "⌘⇧R", action: () => renameWorkspace(i) },
    ...(state.workspaces.length > 1
      ? [
          {
            label: "Close workspace",
            icon: "x",
            hint: "⌘⇧W",
            action: () => {
              state.activeWs = i;
              closeWorkspace();
            },
          },
        ]
      : []),
    ...(ids.length
      ? [
          null,
          {
            label: `Remove all ${ids.length} session${ids.length === 1 ? "" : "s"}…`,
            icon: "alert",
            danger: true,
            action: () =>
              massKill(
                ids,
                `session${ids.length === 1 ? "" : "s"} in workspace "${w.name}"`
              ),
          },
        ]
      : []),
  ]);
}

function switchWorkspace(i) {
  if (i < 0 || i >= state.workspaces.length) return;
  state.activeWs = i;
  // Sessions launched for this workspace while it was in the background sit
  // in its panes unopened (see openSession's `home`); open them now.
  ws().panes.forEach((sid, pi) => {
    if (!sid || !pendingOpens.has(sid)) return;
    const label = pendingOpens.get(sid);
    pendingOpens.delete(sid);
    if (state.open.has(sid)) return;
    // Killed meanwhile: opening it would resume it. Finished: a placeholder.
    // A shell is never in the session list; its PTY is already running.
    const s = state.sessions.find((x) => x.id === sid);
    if (isShellTerm(sid)) openSession(sid, label);
    else if (!s) ws().panes[pi] = null;
    else openSession(sid, label, { defer: !s.is_running });
  });
  syncActiveToFocused();
  const sid = ws().panes[ws().focused];
  saveWorkspaces();
  renderAll();
  if (sid) focusTerm(sid);
}

/// Keepers' sessions, and the sessions they started, that no workspace owns
/// go to the Keepers workspace (ws-ownership.js), made on first need — while
/// `keepers.workspace` is on. Without it such a session would belong to
/// whichever workspace first opened it.
function claimKeeperSessions(sessions) {
  if (!(state.keeperSettings && state.keeperSettings.workspace)) return;
  const claims = keeperSessionClaims(sessions, state.workspaces);
  if (!claims.length) return;
  let i = keepersWorkspaceIndex(state.workspaces);
  if (i < 0) {
    i = createWorkspace();
    state.workspaces[i].name = KEEPERS_WORKSPACE;
    renderWorkspaceBar();
  }
  state.workspaces[i].sessions.push(...claims);
  saveWorkspaces();
}

/// A session clash started that no workspace owns two refreshes running (from
/// the phone, by a keeper, a tab nobody opened) is filed where
/// `startedSessionClaims` says. The wait leaves a launch from the desktop to
/// its own claim, in the workspace it was clicked in.
function claimStartedSessions(sessions) {
  const home = (key) => {
    const at = key.indexOf("/");
    const w = at > 0 ? wfHomeWs(key.slice(0, at), key.slice(at + 1)) : null;
    return w ? state.workspaces.indexOf(w) : -1;
  };
  const strays = new Set();
  let claimed = false;
  for (const [id, i] of startedSessionClaims(sessions, state.workspaces, home)) {
    strays.add(id);
    const seen = (state.strayStreak.get(id) || 0) + 1;
    state.strayStreak.set(id, seen);
    if (seen < 2) continue;
    state.workspaces[i].sessions.push(id);
    claimed = true;
  }
  for (const id of [...state.strayStreak.keys()]) if (!strays.has(id) || sessionWorkspace(id) >= 0) state.strayStreak.delete(id);
  if (claimed) saveWorkspaces();
}

/// A session a device (the phone page) started: filed in the workspace it
/// named, else the active one, as a launch from here would be.
function claimStartedElsewhere(id, workspace) {
  if (!id || sessionWorkspace(id) >= 0) return;
  claimSession(id, workspaceNamed(state.workspaces, workspace, state.activeWs));
  renderSidebar();
}

/// Append an empty workspace and return its index (without switching to it).
function createWorkspace() {
  state.workspaces.push({
    name: `ws-${state.workspaces.length + 1}`,
    panes: [null],
    focused: 0,
    zoomed: false,
    sessions: [],
  });
  return state.workspaces.length - 1;
}

function newWorkspace() {
  switchWorkspace(createWorkspace());
}

/// Index of the workspace owning a session, or -1 if unassigned.
function sessionWorkspace(sid) {
  return state.workspaces.findIndex((w) => w.sessions.includes(sid));
}

/// Index of the workspace a tab belongs to, or -1 when nobody owns it yet.
/// A tab owned under its own key wins (a moved view tab); otherwise a view tab
/// follows its session (`view:subs:<sid>` lives wherever `<sid>` does).
function tabWorkspace(id) {
  const own = sessionWorkspace(id);
  return own !== -1 ? own : sessionWorkspace(tabSession(id));
}

/// Every open tab — session, shell, browser, view — belongs to exactly one
/// workspace, and only that workspace's panes may show it. Repairs any path
/// that opened a tab without claiming it: an orphan goes to the workspace
/// whose pane holds it, else the active one. Run before every strip/pane paint.
function enforceTabOwnership() {
  let changed = false;
  for (const id of state.open.keys()) {
    if (tabWorkspace(id) !== -1) continue;
    const shown = state.workspaces.findIndex((w) => w.panes.includes(id));
    moveTabToWorkspace(state.workspaces, id, shown >= 0 ? shown : state.activeWs, { place: false });
    changed = true;
  }
  state.workspaces.forEach((w, i) => {
    const panes = w.panes.map((p) => (p && state.open.has(p) && tabWorkspace(p) !== i ? null : p));
    if (String(panes) === String(w.panes)) return;
    w.panes = panes;
    changed = true;
  });
  if (changed) saveWorkspaces();
}

/// Move a tab or session to workspace `to` (`"new"` creates one), then switch
/// there. The session's own view tabs go with it unless they were moved apart.
function moveToWorkspace(id, to) {
  if (to === "new") to = createWorkspace();
  // A workflow tab takes every agent session of its item, any round, open or
  // stashed — they would otherwise stay listed in the workspace it left.
  const item = id.startsWith("view:workflow:") ? id.slice("view:workflow:".length) : null;
  const along = item ? state.sessions.filter((s) => s.workflow_item === item).map((s) => s.id) : [];
  const carried = new Set([id, ...along]);
  const follows = (p) => !carried.has(p) && sessionWorkspace(p) === -1 && carried.has(tabSession(p));
  // Only a tab that is open can sit in a pane; a closed session is just owned.
  const place = state.open.has(id);
  if (!moveTabToWorkspace(state.workspaces, id, to, { follows, place, along })) return;
  switchWorkspace(to);
  flashToast(`Moved to workspace "${state.workspaces[to].name}"`);
}

/// Context-menu entries moving `id` to a new or another existing workspace.
function moveToWorkspaceItems(id) {
  const here = tabWorkspace(id);
  const others = state.workspaces
    .map((w, i) => ({ w, i }))
    .filter(({ i }) => i !== here);
  return [
    { label: "Move to new workspace", icon: "plus", action: () => moveToWorkspace(id, "new") },
    ...(others.length
      ? [
          {
            label: "Move to workspace…",
            icon: "arrow-right",
            action: async () => {
              const to = await uiListChoice({
                message: "Move to workspace:",
                items: [
                  ...others.map(({ w, i }) => ({
                    label: w.name,
                    detail: `⌘${i + 1}`,
                    value: i,
                  })),
                  { label: "New workspace", value: "new" },
                ],
              });
              if (to !== null) moveToWorkspace(id, to);
            },
          },
        ]
      : []),
  ];
}

/// Claim a session for workspace `i` (the active one by default) if no
/// workspace owns it yet.
function claimSession(sid, i = state.activeWs) {
  if (sessionWorkspace(sid) === -1) {
    state.workspaces[i].sessions.push(sid);
    saveWorkspaces();
  }
}

/// Sessions placed in a background workspace's pane, opened on its next visit
/// (sid → tab label). In-memory: a restart opens every pane anyway.
const pendingOpens = new Map();

/// Where a workflow item's agents go when no click says otherwise: the
/// workspace its tab was moved to, else the one holding one of its agents.
function wfHomeWs(project, slug) {
  const key = wfKey(project, slug);
  const it = wfItem(project, slug);
  const latest = it && wfSid(it, it.meta.sessionId);
  const ids = [
    `view:workflow:${key}`,
    ...(latest ? [latest] : []),
    ...state.sessions.filter((s) => s.workflow_item === key).map((s) => s.id),
  ];
  for (const id of ids) {
    const i = sessionWorkspace(id);
    if (i >= 0) return state.workspaces[i];
  }
  return null;
}

async function renameWorkspace(i) {
  const name = await uiPrompt("Workspace name:", state.workspaces[i].name);
  if (name && name.trim()) {
    state.workspaces[i].name = name.trim();
    saveWorkspaces();
    renderWorkspaceBar();
  }
}

/// Close a workspace and everything in it: its sessions are killed and its
/// other tabs closed, never handed to another workspace — an orphaned session
/// would otherwise be adopted by whichever workspace is on screen. Wild rows
/// are left running (clash did not start them), only their ownership goes.
async function closeWorkspace(i = state.activeWs) {
  if (state.workspaces.length <= 1) return;
  const w = state.workspaces[i];
  const byId = new Map(state.sessions.map((s) => [s.id, s]));
  const sessions = w.sessions.filter((sid) => byId.has(sid) && byId.get(sid).source !== "Wild");
  if (
    sessions.length &&
    !(await uiConfirm(
      `Close workspace "${w.name}" and remove its ${sessions.length} session${
        sessions.length === 1 ? "" : "s"
      }? They are removed from clash, not moved to another workspace.${
        teamBatchNote(sessions.map((sid) => byId.get(sid)), { removes: true })
          ? ` ${teamBatchNote(sessions.map((sid) => byId.get(sid)), { removes: true })}`
          : ""
      }`,
      "Close and remove"
    ))
  )
    return;
  // Re-find it: the confirm is async and the list may have changed meanwhile.
  const at = state.workspaces.indexOf(w);
  if (at < 0 || state.workspaces.length <= 1) return;
  const tabs = [...state.open.keys()].filter((id) => tabWorkspace(id) === at && !sessions.includes(id));
  const results = await Promise.allSettled(
    sessions.map((sid) => invoke("kill_session", { sessionId: sid }))
  );
  for (const sid of sessions) dropTerminal(sid);
  // Shells are killed, browser and view tabs closed — the same as closing each.
  for (const id of tabs) await detachSession(id);
  const idx = state.workspaces.indexOf(w);
  if (idx < 0) return;
  state.workspaces.splice(idx, 1);
  saveWorkspaces();
  // The workspace before the closed one, like closing a tab.
  const next = idx <= state.activeWs ? state.activeWs - 1 : state.activeWs;
  switchWorkspace(Math.max(0, Math.min(next, state.workspaces.length - 1)));
  const failed = results.filter((r) => r.status === "rejected").length;
  if (failed) uiAlert(`${failed} of ${sessions.length} sessions could not be removed.`);
  refreshSessions();
}
