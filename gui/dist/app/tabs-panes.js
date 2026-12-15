// ── Context menu ────────────────────────────────────────────────

function hideContextMenu() {
  const menu = $("context-menu");
  if (menu) {
    menu.remove();
    // Restore browser webviews hidden while the menu was up (they are
    // native views that would otherwise paint over the menu).
    fitAll();
  }
}

/// items: [{ label, action, danger? }] — null entries become separators.
function showContextMenu(x, y, items) {
  hideContextMenu();
  const menu = document.createElement("div");
  menu.id = "context-menu";
  // The icon column only exists when at least one item carries an icon,
  // so icon-less menus don't render an empty gutter.
  const hasIcons = items.some((it) => it && it.icon);
  // A separator only between two items: a section that came out empty leaves none.
  items = items.filter((it, i, all) => it || (i > 0 && all[i - 1] && all.slice(i + 1).some(Boolean)));
  for (const it of items) {
    if (!it) {
      const sep = document.createElement("div");
      sep.className = "ctx-sep";
      menu.appendChild(sep);
      continue;
    }
    const row = document.createElement("div");
    row.className = "ctx-item" + (it.danger ? " danger" : "");
    if (hasIcons) {
      const icon = document.createElement("span");
      icon.className = "ctx-icon";
      if (it.icon) icon.innerHTML = svgIcon(it.icon, 14);
      row.appendChild(icon);
    }
    const label = document.createElement("span");
    label.className = "ctx-label";
    label.textContent = it.label;
    row.appendChild(label);
    if (it.hint) {
      const hint = document.createElement("span");
      hint.className = "ctx-hint";
      hint.textContent = it.hint;
      row.appendChild(hint);
    }
    row.onclick = (ev) => {
      ev.stopPropagation();
      hideContextMenu();
      it.action();
    };
    menu.appendChild(row);
  }
  document.body.appendChild(menu);
  // Clamp to the viewport so the menu never opens off-screen
  const r = menu.getBoundingClientRect();
  menu.style.left = `${Math.min(x, window.innerWidth - r.width - 4)}px`;
  menu.style.top = `${Math.min(y, window.innerHeight - r.height - 4)}px`;
  // Native browser webviews paint over all DOM — drop them while the
  // menu is open so it stays visible; hideContextMenu restores them.
  hideBrowserWebviews();
}

document.addEventListener("click", hideContextMenu);
window.addEventListener("blur", hideContextMenu);

/// Brief, non-blocking confirmation toast (bottom-center, auto-dismiss).
let _toastTimer = null;
function flashToast(msg) {
  let el = $("gui-toast");
  if (!el) {
    el = document.createElement("div");
    el.id = "gui-toast";
    document.body.appendChild(el);
  }
  el.textContent = msg;
  el.classList.add("show");
  if (_toastTimer) clearTimeout(_toastTimer);
  _toastTimer = setTimeout(() => el.classList.remove("show"), 1600);
}

/// A toast with buttons (`[{ label, run }]`), up long enough to reach for.
/// Its own element: a flashToast landing meanwhile must not replace the
/// buttons with plain text. Any button click, or ✕, dismisses it.
let _actionToastTimer = null;
function flashActionToast(msg, actions = []) {
  let el = $("gui-action-toast");
  if (!el) {
    el = document.createElement("div");
    el.id = "gui-action-toast";
    document.body.appendChild(el);
  }
  el.innerHTML = "";
  const hide = () => {
    el.classList.remove("show");
    if (_actionToastTimer) clearTimeout(_actionToastTimer);
  };
  el.appendChild(Object.assign(document.createElement("span"), { textContent: msg }));
  for (const a of actions) {
    const b = document.createElement("button");
    b.textContent = a.label;
    b.onclick = () => {
      hide();
      a.run();
    };
    el.appendChild(b);
  }
  const x = document.createElement("button");
  x.className = "x";
  x.textContent = "✕";
  x.title = "Dismiss";
  x.onclick = hide;
  el.appendChild(x);
  el.classList.add("show");
  if (_actionToastTimer) clearTimeout(_actionToastTimer);
  _actionToastTimer = setTimeout(hide, 9000);
}

/// A toast that stays up: for work that takes long enough that its absence
/// reads as a hang. Its own element rather than a pinned `#gui-toast`, so a
/// flashToast landing mid-progress can't overwrite the line the user is
/// watching (nor re-arm the timer that would hide it).
///
/// `showProgress` is idempotent per message, so a per-percent repaint costs
/// one textContent write; `hideProgress` always runs from a `finally`, because
/// a status line left behind after a failure is worse than none.
function showProgress(msg) {
  let el = $("gui-progress");
  if (!el) {
    el = document.createElement("div");
    el.id = "gui-progress";
    document.body.appendChild(el);
  }
  el.textContent = msg;
  el.classList.add("show");
}

function hideProgress() {
  const el = $("gui-progress");
  if (el) el.classList.remove("show");
}

/// Rename a session via dialog — used by the tab context menu.
async function renameSessionDialog(sid) {
  const s = state.sessions.find((x) => x.id === sid);
  const entry = state.open.get(sid);
  const current = (s && s.name) || (entry && entry.name) || "";
  const name = await uiPrompt("Session name:", current);
  if (!name || !name.trim()) return;
  try {
    await invoke("rename_session", { sessionId: sid, name: name.trim() });
  } catch (e) {
    uiAlert(`Rename failed: ${e}`);
    return;
  }
  if (entry) entry.name = name.trim();
  renderTabs();
  refreshSessions();
}

/// Rename any tab. Claude sessions go through the registry (rename_session,
/// kept in sync with the TUI); shell/view/browser tabs are display-only —
/// shellterms die with the app, browser names persist via gui-state.
async function renameTabDialog(id) {
  const entry = state.open.get(id);
  if (!entry) return;
  if (entry.kind === "agent") return renameSessionDialog(id);
  const name = await uiPrompt("Tab name:", entry.name || "");
  if (!name || !name.trim()) return;
  entry.name = name.trim();
  if (entry.kind === "browser") {
    entry.renamed = true;
    saveWorkspaces();
  }
  renderTabs();
  renderPanes();
}

function tabContextMenu(ev, sid) {
  ev.preventDefault();
  ev.stopPropagation();
  showContextMenu(ev.clientX, ev.clientY, tabMenuItems(sid));
}

/// A tab's actions: its right-click menu and its ⋯ button show the same list.
function tabMenuItems(sid) {
  const entry = state.open.get(sid);
  if (isShellTerm(sid)) {
    return [
      { label: "Rename terminal…", icon: "pencil", action: () => renameTabDialog(sid) },
      ...moveToWorkspaceItems(sid),
      { label: "Close terminal", icon: "x", action: () => detachSession(sid) },
    ];
  }
  if (entry && entry.kind === "browser") {
    return [
      { label: "Rename tab…", icon: "pencil", action: () => renameTabDialog(sid) },
      { label: "Copy URL", icon: "copy", action: () => copyText(entry.url, "URL") },
      {
        label: "Open in system browser",
        icon: "external-link",
        action: () => invoke("open_external", { url: entry.url }).catch(console.error),
      },
      null,
      { label: "Zoom in", icon: "plus", hint: "⌘+", action: () => browserZoom(entry, 0.1) },
      { label: "Zoom out", icon: "minus", hint: "⌘-", action: () => browserZoom(entry, -0.1) },
      { label: "Reset zoom", icon: "square", hint: "⌘0", action: () => browserZoom(entry, 0) },
      null,
      { label: "Open DevTools", icon: "terminal", action: () => invoke("browser_devtools", { tab: entry.tabId }).catch(() => {}) },
      null,
      ...moveToWorkspaceItems(sid),
      { label: "Close tab", icon: "x", hint: "⌘W", action: () => detachSession(sid) },
    ];
  }
  const wfItem = sid.startsWith("view:workflow:") ? wfItemForTabKey(sid) : null;
  if (entry && wfItem) {
    // A workflow tab is named after its item, so renaming it renames the item.
    return [
      { label: "Rename workflow…", icon: "pencil", action: () => renameWorkflowItem(wfItem) },
      ...moveToWorkspaceItems(sid),
      { label: "Close tab", icon: "x", action: () => dropTerminal(sid) },
    ];
  }
  if (entry && !entry.term) {
    // Content tab (conversation/subagents/diff) — renamable + closable
    return [
      { label: "Rename tab…", icon: "pencil", action: () => renameTabDialog(sid) },
      ...moveToWorkspaceItems(sid),
      { label: "Close tab", icon: "x", action: () => closeTab(sid) },
    ];
  }
  const pr = state.prUrls.get(sid);
  const s = state.sessions.find((x) => x.id === sid);
  return [
    ...faceMenuItems(s),
    {
      label: "Reload (restart on latest agent binary)",
      icon: "reload",
      hint: "⌘R",
      // Same confirm as every other reload when the session is mid-turn.
      action: () => (s ? reloadSessionInteractive(s) : reloadSession(sid)),
    },
    null,
    { label: "Rename session…", icon: "pencil", action: () => renameSessionDialog(sid) },
    { label: "Details", icon: "info", action: () => showDetails(sid) },
    ...(pr
      ? [{ label: `Open PR #${pr.split("/").pop()}`, icon: "pr", action: () => openLink(pr) }]
      : []),
    null,
    ...moveToWorkspaceItems(sid),
    null,
    { label: "Close tab (stash)", icon: "x", hint: "⌘W", action: () => closeTab(sid) },
    {
      label: "Detach (keep running)",
      icon: "external-link",
      action: () => detachSession(sid),
    },
    {
      label: "Stash (stop, keep resumable)",
      icon: "pause",
      action: () => stashSessionById(sid),
    },
    {
      label: "Remove session…",
      icon: "alert",
      danger: true,
      action: async () => {
        const label = s ? displayName(s) : sid.slice(0, 8);
        const guard = await teamGuard(s, "kill");
        if (guard === false) return;
        if (guard === null && !(await confirmKillSession(`Remove session "${label}"? It stops and leaves clash — Stash keeps it resumable.`))) return;
        await invoke("kill_session", { sessionId: sid }).catch(console.error);
        dropTerminal(sid);
        refreshSessions();
      },
    },
  ];
}

// ── Tabs ────────────────────────────────────────────────────────

/// Utility shell terminals (GUI "new terminal") — daemon PTYs in the
/// shellterm- namespace; tabs/panes only, never Claude sessions.
function isShellTerm(id) {
  return id.startsWith("shellterm-");
}

/// True for a real Claude conversation id — i.e. an id that `list_sessions`
/// can report and that the registry can resolve forward. Excludes every
/// synthetic pane/tab key clash also persists: browser tabs, shell terminals
/// and view tabs (workflow board, skills, per-session views).
function isRealSessionId(id) {
  return !!id && !isBrowserTab(id) && !isShellTerm(id) && !id.startsWith("view:");
}

/// Session id behind a tab entry — view tabs (`view:subs:<sid>` …) belong
/// to the session in their key's last segment.
function tabSession(id) {
  return id.startsWith("view:") ? id.slice(id.lastIndexOf(":") + 1) : id;
}

/// The tab/pane drag in flight (see "Drag a tab to split"), or null.
let paneDrag = null;

function renderTabs() {
  // Repainting the strip mid-drag would detach the dragged tab (see renderPanes).
  if (paneDrag) {
    paneDrag.dirty = true;
    return;
  }
  enforceTabOwnership();
  const tabs = $("tabs");
  tabs.innerHTML = "";
  for (const [id, entry] of state.open) {
    // The tab strip is scoped to the active workspace (like the sidebar):
    // tabs owned by another workspace stay hidden until you switch back.
    if (tabWorkspace(id) !== state.activeWs) continue;
    const tab = document.createElement("div");
    tab.className =
      "tab" +
      (id === state.activeTab ? " active" : "") +
      (entry.transient ? " transient" : "") +
      (entry.dirty ? " dirty" : "");
    tab.onclick = () => assignToFocusedPane(id);
    tab.title = "Drag along the strip to reorder, onto a pane to split it";
    tab.dataset.tab = id;
    makePaneDragSource(tab, id, { fromStrip: true });
    tab.oncontextmenu = (ev) => tabContextMenu(ev, id);
    tab.onauxclick = (ev) => {
      // Middle-click closes the tab (Claude → stash), like a browser.
      if (ev.button === 1) {
        ev.preventDefault();
        closeTab(id);
      }
    };

    const s = state.sessions.find((x) => x.id === id);
    if (s) {
      const dot = document.createElement("span");
      dot.className = `tab-dot ${statusClass(s)}`;
      dot.title = statusInfo(s).detail || statusInfo(s).label;
      tab.appendChild(dot);
    }

    const label = document.createElement("span");
    label.className = "tab-label";
    label.textContent = entry.name;
    label.title = "Double-click to rename";
    label.ondblclick = (ev) => {
      ev.stopPropagation();
      renameTabDialog(id);
    };

    tab.appendChild(label);
    if (s && Number(s.teammates) > 0) {
      const team = document.createElement("span");
      team.className = "tab-team";
      team.innerHTML = `${svgIcon("users", 10)}${Number(s.teammates)}`;
      team.title = `Leads a team of ${s.teammates} teammate${Number(s.teammates) === 1 ? "" : "s"}`;
      tab.appendChild(team);
    }

    // One ⋯ for the tab's actions (face, reload, rename…): the right-click menu's list.
    const more = document.createElement("span");
    more.className = "tab-more";
    more.innerHTML = svgIcon("kebab", 14);
    more.title = entry.kind === "agent" ? "Session actions — terminal or conversation, reload, rename…" : "Tab actions";
    more.onclick = (ev) => {
      ev.stopPropagation();
      const r = more.getBoundingClientRect();
      showContextMenu(r.left, r.bottom + 4, tabMenuItems(id));
    };
    tab.appendChild(more);

    const close = document.createElement("span");
    close.className = "close";
    close.innerHTML = svgIcon("x", 13);
    close.title =
      entry.kind === "agent"
        ? "Close tab (stash — keeps resumable)"
        : "Close tab";
    close.onclick = (ev) => {
      ev.stopPropagation();
      closeTab(id);
    };

    tab.appendChild(close);
    tabs.appendChild(tab);
  }

  // "+" ghost tab — the same unified menu as the topbar button, where
  // the eye already is when looking at tabs.
  const plus = document.createElement("div");
  plus.className = "tab new-tab";
  plus.title = "New tab — terminal, browser, or agent session";
  plus.innerHTML = svgIcon("plus", 13);
  plus.onclick = (ev) => {
    ev.stopPropagation();
    const r = plus.getBoundingClientRect();
    showNewTabMenu(r.left, r.bottom + 4);
  };
  tabs.appendChild(plus);
  // A strip that scrolls keeps the active tab in sight, clear of the sticky "+".
  tabs.querySelector(".tab.active")?.scrollIntoView({ inline: "nearest", block: "nearest" });
  syncFilesRoot();
}

// ── Panes (split layout) ────────────────────────────────────────

/// What the last `renderPanes` built — the workspace, the inputs it read and
/// the root it mounted — so a repaint that would rebuild the same thing can skip.
let lastPaneRender = null;

function renderPanes() {
  // A tab or pane drag is in flight: repainting would detach its source and
  // the drop overlays, cancelling it. `endPaneDrag` repaints once it lands.
  if (paneDrag) {
    paneDrag.dirty = true;
    return;
  }
  enforceTabOwnership();
  const host = $("terminal-host");
  const w = ws();
  w.layout = PaneLayout.ensureLayout(w.layout, w.panes.length, w.colFracs, w.rowFracs);
  delete w.colFracs;
  delete w.rowFracs;
  const multi = w.panes.length > 1;

  // Nothing this paint depends on changed and every pane's content is still
  // mounted where it was: leave the DOM alone. A rebuild detaches every tab's
  // element, and a detached iframe (the explanation drawings) is destroyed and
  // reloaded on re-insertion — with ~15 callers, the 2s refresh among them,
  // that reload churn is what grew the web view's memory in steps.
  const sig = JSON.stringify([
    state.activeWs,
    w.layout,
    w.panes,
    w.focused,
    !!w.zoomed,
    w.panes.map((p) => (p && state.open.get(p)?.name) || null),
  ]);
  const shown = w.zoomed && multi ? [w.panes[w.focused]] : w.panes;
  const last = lastPaneRender;
  if (
    last &&
    last.w === w &&
    last.sig === sig &&
    last.root.isConnected &&
    shown.every((p) => {
      const e = p && state.open.get(p);
      return !e || last.root.contains(e.el);
    })
  ) {
    fitAll();
    return;
  }

  // Detach term elements first so re-appending doesn't destroy them.
  // Detaching an ancestor of the focused node blurs it, so remember what had
  // focus and give it back below — otherwise any repaint landing while a text
  // field in a view tab is being edited (a label sync, a gutter drag, a zoom)
  // silently drops the caret.
  const wasFocused = document.activeElement;
  for (const entry of state.open.values()) entry.el.remove();
  host.querySelectorAll(".pane-root").forEach((p) => p.remove());

  const anyAssigned = w.panes.some((p) => p);
  // The centered #empty-state welcome overlay spans the whole host, so it only
  // makes sense when there's a single, unfilled pane — otherwise it would paint
  // over (and clutter) the empty-pane placeholders. In every other empty case
  // the per-pane placeholder is the surface instead.
  const soleEmpty = !anyAssigned && (w.zoomed || !multi);
  $("empty-state").style.display = soleEmpty ? "flex" : "none";
  if (soleEmpty) paintHomeStream();

  const buildPane = (i) => {
    const sid = w.panes[i] ?? null;
    const pane = document.createElement("div");
    pane.className = "pane" + (i === w.focused ? " focused" : "");
    pane.dataset.pane = String(i);
    // Focus-follows-click, but a click that changes nothing must render
    // nothing: renderPanes detaches every pane element before re-appending it
    // (see the loop above), and detaching an ancestor of the focused node
    // blurs it. Clicking a text field in a view tab — the workflow ⚙ Settings
    // knobs — would otherwise drop the caret on every single click.
    pane.onclick = () => {
      if (w.focused === i) {
        if (w.panes[i]) focusTerm(w.panes[i]);
        return;
      }
      w.focused = i;
      syncActiveToFocused();
      if (w.panes[i]) focusTerm(w.panes[i]);
      renderPanes();
      renderTabs();
      renderSidebar();
    };

    const entry = sid ? state.open.get(sid) : null;
    if (entry) {
      if (multi) {
        const title = document.createElement("div");
        title.className = "pane-title";
        title.textContent = entry.name + (w.zoomed ? "  (zoomed)" : "");
        title.title = "Drag onto another pane to move it, or onto the tab strip to unsplit · double-click to zoom (⌘⇧↩)";
        title.ondblclick = toggleZoom;
        title.oncontextmenu = (ev) => tabContextMenu(ev, sid);
        if (!w.zoomed) {
          title.classList.add("draggable");
          makePaneDragSource(title, sid);
        }
        pane.appendChild(title);
      }
      pane.appendChild(entry.el);
    } else if (soleEmpty) {
      // Fresh workspace: let the #empty-state welcome overlay (spanning the
      // whole host, painted beneath the panes) be the visible, interactive
      // quick-start surface. Make this lone empty pane click-through so its
      // clicks/right-clicks reach the overlay underneath.
      pane.style.pointerEvents = "none";
    } else {
      const empty = document.createElement("div");
      empty.className = "pane-empty";
      empty.textContent = "click to focus · right-click to start · drop a tab here";
      // Quick-start: right-clicking an empty pane opens the unified new-tab
      // menu (terminal / browser / Claude session) and whatever you pick lands
      // right here. The menu's actions target the focused pane (via
      // assignToFocusedPane), so focus this pane first. Left-click keeps its
      // existing meaning (focus the pane, then assign from the sidebar/tabs).
      empty.oncontextmenu = (ev) => {
        ev.preventDefault();
        ev.stopPropagation();
        const w2 = ws();
        w2.focused = i;
        syncActiveToFocused();
        showNewTabMenu(ev.clientX, ev.clientY);
      };
      pane.appendChild(empty);
    }
    return pane;
  };

  // The split tree becomes nested flex boxes; each split's `fracs` are its
  // kids' flex-grow, edited in place by the gutters between them.
  const build = (node) => {
    if (typeof node.p === "number") return buildPane(node.p);
    const box = document.createElement("div");
    box.className = "pane-split " + node.dir;
    node.kids.forEach((kid, k) => {
      if (k > 0) box.appendChild(makeSplitGutter(box, node, k));
      const el = build(kid);
      el.style.flex = `${node.fracs[k]} 1 0`;
      box.appendChild(el);
    });
    return box;
  };
  const root = w.zoomed && multi ? buildPane(w.focused) : build(w.layout);
  root.classList.add("pane-root");
  host.appendChild(root);
  lastPaneRender = { w, sig, root };
  // Workflow tabs whose files changed while they were off screen rebuild now.
  for (const p of shown) {
    const e = p && state.open.get(p);
    if (e && e.rebuildWhenShown) {
      e.rebuildWhenShown = false;
      rebuildViewTab(p, e);
    }
  }

  // Give focus back to what the detach above blurred — but only when it lives
  // in the pane that still holds focus, so a repaint caused by a pane switch
  // doesn't drag focus back to the pane we just left.
  const focusedEl = state.open.get(w.panes[w.focused])?.el;
  if (wasFocused && wasFocused !== document.body && focusedEl?.contains(wasFocused)) {
    wasFocused.focus({ preventScroll: true });
  }

  fitAll();
}

/// The draggable divider between kids `k-1` and `k` of split `node`: moves
/// share between those two only, keeping each at least `MIN_PANE_PX` wide.
function makeSplitGutter(box, node, k) {
  const g = document.createElement("div");
  const col = node.dir === "row"; // a row split is divided by vertical lines
  g.className = "pane-gutter " + (col ? "col" : "row");
  g.title = col ? "Drag to resize columns" : "Drag to resize rows";
  g.addEventListener("mousedown", (e) => {
    e.preventDefault();
    e.stopPropagation();
    const kids = [...box.children].filter((c) => !c.classList.contains("pane-gutter"));
    const a = kids[k - 1];
    const b = kids[k];
    const dim = (el) => (col ? el.getBoundingClientRect().width : el.getBoundingClientRect().height);
    const pxA = dim(a);
    const pxTotal = pxA + dim(b);
    const share = node.fracs[k - 1] + node.fracs[k];
    const startPos = col ? e.clientX : e.clientY;
    const MIN_PANE_PX = Math.min(80, pxTotal / 2);
    g.classList.add("dragging");
    document.body.style.cursor = col ? "col-resize" : "row-resize";
    const onMove = (ev) => {
      const pos = col ? ev.clientX : ev.clientY;
      const nextA = Math.max(MIN_PANE_PX, Math.min(pxTotal - MIN_PANE_PX, pxA + pos - startPos));
      node.fracs[k - 1] = (share * nextA) / pxTotal;
      node.fracs[k] = share - node.fracs[k - 1];
      a.style.flex = `${node.fracs[k - 1]} 1 0`;
      b.style.flex = `${node.fracs[k]} 1 0`;
      fitAll();
    };
    const onUp = () => {
      document.removeEventListener("mousemove", onMove);
      document.removeEventListener("mouseup", onUp);
      g.classList.remove("dragging");
      document.body.style.cursor = "";
      saveWorkspaces();
      fitAll();
    };
    document.addEventListener("mousemove", onMove);
    document.addEventListener("mouseup", onUp);
  });
  return g;
}

// ── Drag a tab to split (iTerm-style) ───────────────────────────
//
// A tab from the strip, or a pane's title bar, can be dropped on any pane:
// the half under the cursor splits that pane (iTerm's diagonals), an empty
// pane or a title bar takes it whole, the area's outer band spans a side, and
// the tab strip turns a pane back into a plain tab at the insertion point (a
// tab dragged along the strip only reorders). The decisions are
// `PaneLayout.dropTarget`/`dropOn*` and `TabOrder`; this half is the DOM.
//
// Pointer-driven, not HTML5 drag-and-drop: native webviews and WebKit's drag
// session dropped drops, and over a terminal with mouse tracking on, the move
// would be reported to the agent. The drag layer covers the panes instead.

const PANE_DRAG_THRESHOLD_PX = 5;

function makePaneDragSource(el, sid, { fromStrip = false } = {}) {
  el.addEventListener("mousedown", (ev) => {
    if (ev.button !== 0 || ev.target.closest(".close, .reload")) return;
    // The press would otherwise start a text selection that the drag extends
    // over everything it crosses; `user-select: none` on the strip does not
    // stop WebKit from extending it into selectable content.
    ev.preventDefault();
    const x0 = ev.clientX;
    const y0 = ev.clientY;
    const onMove = (e) => {
      // Released outside the window: no mouseup ever reached us.
      if (e.buttons === 0) return onUp(e);
      if (!paneDrag) {
        if (Math.hypot(e.clientX - x0, e.clientY - y0) < PANE_DRAG_THRESHOLD_PX) return;
        beginPaneDrag(sid, fromStrip);
      }
      e.preventDefault();
      updatePaneDrag(e.clientX, e.clientY);
    };
    const onUp = (e) => {
      window.removeEventListener("mousemove", onMove, true);
      window.removeEventListener("mouseup", onUp, true);
      if (paneDrag && paneDrag.sid === sid) finishPaneDrag(e.clientX, e.clientY);
    };
    window.addEventListener("mousemove", onMove, true);
    window.addEventListener("mouseup", onUp, true);
  });
}

function beginPaneDrag(sid, fromStrip) {
  const host = $("terminal-host");
  const layer = document.createElement("div");
  layer.className = "pane-drag-layer";
  const hint = document.createElement("div");
  hint.className = "pane-drag-hint";
  const ghost = document.createElement("div");
  ghost.className = "pane-drag-ghost";
  ghost.textContent = state.open.get(sid)?.name || sid;
  host.append(layer, hint);
  document.body.appendChild(ghost);
  const onKey = (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      endPaneDrag();
    }
  };
  window.addEventListener("keydown", onKey, true);
  paneDrag = { sid, fromStrip, dirty: false, drop: null, layer, hint, ghost, onKey };
  window.getSelection()?.removeAllRanges();
  document.body.classList.add("pane-dragging");
  // Native webviews paint over every DOM element, the hint included.
  hideBrowserWebviews();
}

/// The pane area's geometry for `PaneLayout.dropTarget`, relative to the host.
function paneDragGeometry() {
  const host = $("terminal-host");
  const h = host.getBoundingClientRect();
  const w = ws();
  const panes = [...host.querySelectorAll(".pane[data-pane]")].map((el) => {
    const r = el.getBoundingClientRect();
    const p = Number(el.dataset.pane);
    return {
      p,
      left: r.left - h.left,
      top: r.top - h.top,
      width: r.width,
      height: r.height,
      empty: !w.panes[p],
      titleHeight: el.querySelector(".pane-title")?.getBoundingClientRect().height || 0,
    };
  });
  return { left: h.left, top: h.top, width: h.width, height: h.height, panes };
}

const overTabStrip = (x, y) => {
  const r = $("tabs").getBoundingClientRect();
  return x >= r.left && x < r.right && y >= r.top && y < r.bottom;
};

/// What releasing at (x, y) would do: `{ drop, result }`, `result` being the
/// new panes/layout/focus, or null when the drop would change nothing.
function paneDropAt(x, y) {
  const w = ws();
  const sid = paneDrag.sid;
  if (overTabStrip(x, y)) {
    const visible = [...$("tabs").querySelectorAll(".tab[data-tab]")].map((el) => {
      const r = el.getBoundingClientRect();
      return { id: el.dataset.tab, left: r.left, width: r.width };
    });
    const before = TabOrder.dropBefore(visible, x);
    const drop = { kind: "strip", before };
    const order = TabOrder.moveKey([...state.open.keys()], sid, before);
    // A pane title dropped on the strip also unsplits its pane.
    const from = paneDrag.fromStrip ? -1 : w.panes.indexOf(sid);
    const unsplit =
      from >= 0 && w.panes.length > 1
        ? PaneLayout.closePane(w.panes, w.layout, w.focused, from)
        : null;
    return { drop, result: order || unsplit ? { order, unsplit } : null };
  }
  const geom = paneDragGeometry();
  const drop = PaneLayout.dropTarget(geom, x - geom.left, y - geom.top, paneDrag.drop);
  const result = !drop
    ? null
    : drop.kind === "edge"
      ? PaneLayout.dropOnEdge(w.panes, w.layout, sid, drop.side)
      : PaneLayout.dropOnPane(w.panes, w.layout, sid, drop.target, drop.zone);
  return { drop, result, geom };
}

function updatePaneDrag(x, y) {
  const { drop, result, geom } = paneDropAt(x, y);
  paneDrag.drop = drop;
  paneDrag.ghost.style.transform = `translate(${x + 12}px, ${y + 10}px)`;
  const strip = drop?.kind === "strip" ? result : null;
  $("tabs").classList.toggle("pane-drop-target", !!strip?.unsplit);
  markTabDrop(strip ? drop.before : undefined);
  const rect = result && geom ? PaneLayout.dropHintRect(geom, drop) : null;
  const hint = paneDrag.hint;
  hint.style.display = rect ? "block" : "none";
  if (rect) {
    hint.style.left = `${rect.left}px`;
    hint.style.top = `${rect.top}px`;
    hint.style.width = `${rect.width}px`;
    hint.style.height = `${rect.height}px`;
  }
}

function finishPaneDrag(x, y) {
  const sid = paneDrag.sid;
  const { drop, result } = paneDropAt(x, y);
  endPaneDrag();
  // The release lands a click on whatever is under it (the tab itself, for a
  // drag that came back): it must not also assign or focus.
  const swallow = (e) => {
    e.stopPropagation();
    e.preventDefault();
  };
  window.addEventListener("click", swallow, { capture: true, once: true });
  setTimeout(() => window.removeEventListener("click", swallow, true), 0);
  if (!result) return;
  if (drop.kind === "strip") {
    if (result.order) reorderOpenTabs(result.order);
    const w = ws();
    if (result.unsplit) {
      w.panes = result.unsplit.panes;
      w.layout = result.unsplit.layout;
      w.focused = result.unsplit.focused;
      if (w.panes.length === 1) w.zoomed = false;
    }
    syncActiveToFocused();
    saveWorkspaces();
    renderPanes();
    renderTabs();
    renderSidebar();
    return;
  }
  applyPaneDrop(sid, result);
}

/// Clear the drag and repaint whatever it held back. Idempotent.
function endPaneDrag() {
  if (!paneDrag) return;
  const { dirty, layer, hint, ghost, onKey } = paneDrag;
  paneDrag = null;
  layer.remove();
  hint.remove();
  ghost.remove();
  window.removeEventListener("keydown", onKey, true);
  document.body.classList.remove("pane-dragging");
  $("tabs").classList.remove("pane-drop-target");
  markTabDrop(undefined);
  if (dirty) {
    renderPanes();
    renderTabs();
  } else fitAll(); // restores the webviews hidden at drag start
}

/// Rebuild `state.open` in `order` (its own keys, permuted) — the strip's order.
function reorderOpenTabs(order) {
  const entries = order.map((k) => [k, state.open.get(k)]);
  state.open.clear();
  for (const [k, e] of entries) state.open.set(k, e);
}

/// Show where a strip drop lands: a bar in front of tab `before`, or after the
/// last tab when `before` is null; `undefined` clears it.
function markTabDrop(before) {
  const tabs = $("tabs");
  for (const el of tabs.querySelectorAll(".drop-before, .drop-after")) {
    el.classList.remove("drop-before", "drop-after");
  }
  if (before === undefined) return;
  const all = tabs.querySelectorAll(".tab[data-tab]");
  const el = before === null ? all[all.length - 1] : [...all].find((t) => t.dataset.tab === before);
  if (el) el.classList.add(before === null ? "drop-after" : "drop-before");
}

function applyPaneDrop(sid, r) {
  const w = ws();
  if (!r) return;
  w.panes = r.panes;
  w.layout = r.layout;
  w.focused = r.focused;
  w.zoomed = false;
  syncActiveToFocused();
  state.unread.delete(sid);
  saveWorkspaces();
  renderPanes();
  renderTabs();
  renderSidebar();
  focusTerm(sid);
}

/// Which side a new split of the focused pane opens on: beside it when the
/// pane is wider than tall, below it otherwise.
function autoSplitSide() {
  const r = $("terminal-host")
    .querySelector(`.pane[data-pane="${ws().focused}"]`)
    ?.getBoundingClientRect();
  return r && r.height > r.width ? "bottom" : "right";
}

/// Push an empty pane split off the focused one, and focus it.
function splitFocusedPane() {
  const w = ws();
  const r = PaneLayout.splitPane(
    w.panes,
    PaneLayout.ensureLayout(w.layout, w.panes.length, w.colFracs, w.rowFracs),
    w.focused,
    autoSplitSide()
  );
  w.panes = r.panes;
  w.layout = r.layout;
  w.focused = r.focused;
  w.zoomed = false;
}

function fitAll() {
  requestAnimationFrame(() => {
    for (const sid of ws().panes) {
      const entry = sid && state.open.get(sid);
      if (entry && entry.fitAddon) entry.fitAddon.fit();
    }
    syncTerminalRenderers();
    if (typeof syncBrowserWebviews === "function") syncBrowserWebviews();
  });
}

function focusTerm(sid) {
  const entry = state.open.get(sid);
  if (!entry) return;
  // A conversation face reads a sleeping session without waking it.
  if (entry.conv) {
    setTimeout(() => {
      const { el, ctl } = entry.conv;
      // A click inside the conversation keeps what it focused (the search
      // field) or selected (the thread's text).
      const sel = window.getSelection();
      if (el.contains(document.activeElement)) return;
      if (sel && !sel.isCollapsed && el.contains(sel.anchorNode)) return;
      if (ctl.ta && !ctl.ta.disabled) ctl.ta.focus();
    }, 0);
    return;
  }
  if (entry.deferred) {
    resumeDeferred(sid);
    return;
  }
  if (entry.term) setTimeout(() => entry.term.focus(), 0);
}

/// Invariant enforced across every pane mutation: the active tab IS the
/// content of the focused pane (null when the focused pane is empty).
/// Tabs and panes stop drifting apart — clicking a tab fills the focused
/// pane, focusing a pane activates its tab.
function syncActiveToFocused() {
  const w = ws();
  state.activeTab = w.panes[w.focused] || null;
}

function addPane() {
  splitFocusedPane();
  syncActiveToFocused();
  saveWorkspaces();
  renderPanes();
  renderTabs();
}

/// Close the FOCUSED pane (not the last one). Its content survives as a
/// tab — closing a split never loses a session.
function removePane() {
  const w = ws();
  if (w.panes.length <= 1) return;
  closePaneAt(w, w.focused);
  syncActiveToFocused();
  saveWorkspaces();
  renderPanes();
  renderTabs();
}

/// Collapse pane `idx` of workspace `w` into its siblings (iTerm's close).
function closePaneAt(w, idx) {
  const r = PaneLayout.closePane(
    w.panes,
    PaneLayout.ensureLayout(w.layout, w.panes.length, w.colFracs, w.rowFracs),
    w.focused,
    idx
  );
  w.panes = r.panes;
  w.layout = r.layout;
  w.focused = r.focused;
  if (w.panes.length === 1) w.zoomed = false;
}

function toggleZoom() {
  const w = ws();
  if (w.panes.length <= 1) return;
  w.zoomed = !w.zoomed;
  renderPanes();
}

function focusPaneDelta(delta) {
  const w = ws();
  if (w.panes.length <= 1) return;
  w.focused = (w.focused + delta + w.panes.length) % w.panes.length;
  syncActiveToFocused();
  const sid = w.panes[w.focused];
  if (sid) focusTerm(sid);
  renderPanes();
  renderTabs();
}

function assignToFocusedPane(sid) {
  if (openingBehind.has(sid)) {
    renderTabs();
    return;
  }
  // A tab brought forward is what a page over the workspace led to: it gives way.
  closeInbox();
  closeInsights();
  closeMachines();
  const w = ws();
  // If already visible in a pane of this workspace, just focus that pane
  const existing = w.panes.indexOf(sid);
  if (existing >= 0) {
    w.focused = existing;
  } else {
    w.panes[w.focused] = sid;
  }
  state.activeTab = sid;
  state.unread.delete(sid);
  saveWorkspaces();
  renderPanes();
  renderTabs();
  renderSidebar();
  focusTerm(sid);
}
