// ── Browser tabs (first-class tabs, one child webview each) ──────
// A browser tab is a regular `state.open` entry living in panes and
// workspaces like terminals do. Its page is a native child webview the
// backend positions over the tab's .b-slot rect; the frontend owns
// visibility (created lazily the first time the tab becomes visible).

let browserNextTabId = 1; // monotonic: webview labels are never reused
let browserUrlPoll = null;

/// Forward frontend diagnostics to clash.log (the webview console is
/// invisible in release builds). Uncaught errors and unhandled promise
/// rejections always go through here.
function dlog(...a) {
  invoke("gui_log", { msg: a.map((x) => (typeof x === "object" ? JSON.stringify(x) : String(x))).join(" ") }).catch(() => {});
}
window.addEventListener("error", (e) => dlog("uncaught error:", e.message, e.filename + ":" + e.lineno));
window.addEventListener("unhandledrejection", (e) => dlog("unhandled rejection:", e.reason && e.reason.stack ? e.reason.stack : e.reason));
let pendingBrowserTabs = []; // persisted tabs awaiting restore at boot

function isBrowserTab(id) {
  return id.startsWith("browser-");
}

function hostnameOf(url) {
  try {
    return new URL(url).hostname.replace(/^www\./, "") || url;
  } catch {
    return url || "tab";
  }
}

/// Address-bar input → navigable URL. Explicit schemes pass through,
/// host-looking strings get https:// (http:// for localhost), anything
/// else becomes a web search.
function normalizeBrowserInput(raw) {
  const s = raw.trim();
  if (!s) return null;
  if (/^[a-z][a-z0-9+.-]*:/i.test(s)) return s; // explicit scheme
  if (s === "localhost" || /^localhost[:/]/.test(s)) return "http://" + s;
  if (/^(\d{1,3}\.){3}\d{1,3}(:\d+)?(\/|$)/.test(s)) return "http://" + s;
  if (!/\s/.test(s) && /^[\w-]+(\.[\w-]+)+/.test(s)) return "https://" + s;
  return "https://duckduckgo.com/?q=" + encodeURIComponent(s);
}

function browserNavigate(entry, url) {
  entry.url = url;
  if (!entry.renamed) entry.name = hostnameOf(url);
  renderTabs();
  saveWorkspaces();
  if (entry.created) {
    invoke("browser_navigate", { tab: entry.tabId, url }).catch((err) =>
      uiAlert(`Navigate failed: ${err}`),
    );
  }
}

function browserZoom(entry, delta) {
  entry.zoom = delta === 0 ? 1 : Math.min(5, Math.max(0.25, (entry.zoom || 1) + delta));
  invoke("browser_set_zoom", { tab: entry.tabId, factor: entry.zoom }).catch(() => {});
}

// ── Design mode ─────────────────────────────────────────────────
// Pick an element in a browser tab and paste it, as data, into a session's
// input (never sent: the user finishes the message). The picker runs in the
// page; Rust cleans what it answers (`application::design_pick`).

/// Start picking in `entry`'s tab, or stop when a pick is under way.
async function browserPickElement(entry, button) {
  if (entry.pickKey) {
    entry.pickKey = null;
    button.classList.remove("on");
    invoke("browser_pick_cancel", { tab: entry.tabId }).catch(() => {});
    return;
  }
  let key;
  try {
    key = await invoke("browser_pick_start", { tab: entry.tabId });
  } catch (e) {
    flashToast(`Design mode: ${e}`);
    return;
  }
  entry.pickKey = key;
  button.classList.add("on");
  flashToast("Click an element on the page — Esc or ◎ to cancel");
  try {
    while (entry.pickKey === key) {
      await new Promise((r) => setTimeout(r, 300));
      if (entry.pickKey !== key) return;
      const r = await invoke("browser_pick_poll", { tab: entry.tabId, key });
      if (r.state === "pending") continue;
      entry.pickKey = null;
      button.classList.remove("on");
      if (r.state === "picked") await sendPickedElement(r.pick);
      return;
    }
  } catch (e) {
    if (entry.pickKey === key && !/no such tab/.test(String(e))) flashToast(`Design mode: ${e}`);
  }
  if (entry.pickKey === key) entry.pickKey = null;
  button.classList.remove("on");
}

/// Running sessions with a live terminal, this workspace's visible ones first.
function pickTargets() {
  const w = ws();
  const live = state.sessions.filter((s) => {
    const e = state.open.get(s.id);
    return s.is_running && e && e.term && !e.deferred;
  });
  const rank = (s) => (w.panes.includes(s.id) ? 0 : sessionWorkspace(s.id) === state.activeWs ? 1 : 2);
  return live.sort((a, b) => rank(a) - rank(b));
}

/// The picked element's dialog: a note, the session it goes to, and the
/// exact message that will be pasted.
async function sendPickedElement(pick) {
  const targets = pickTargets();
  const backdrop = document.createElement("div");
  backdrop.className = "dialog-backdrop";
  const box = document.createElement("div");
  box.className = "dialog-box pick-dialog";
  const title = document.createElement("h3");
  title.textContent = "Send this element";
  const head = document.createElement("div");
  head.className = "pick-head";
  const sel = document.createElement("code");
  sel.textContent = pick.selector;
  const dims = document.createElement("span");
  dims.className = "hint";
  dims.textContent = `${pick.tag || "element"} · ${pick.width}×${pick.height}${pick.url ? ` · ${pick.url}` : ""}`;
  head.append(sel, dims);
  const note = document.createElement("textarea");
  note.className = "pick-note";
  note.rows = 3;
  note.placeholder = "What should change? (optional) — e.g. make it match the primary button";
  const to = document.createElement("select");
  for (const s of targets) to.add(new Option(s.name || s.id, s.id));
  const toRow = document.createElement("label");
  toRow.className = "pick-to";
  toRow.append(Object.assign(document.createElement("span"), { textContent: "Paste into" }), to);
  const preview = document.createElement("pre");
  preview.className = "pick-preview";
  const actions = document.createElement("div");
  actions.className = "modal-actions";
  const cancel = Object.assign(document.createElement("button"), { textContent: "Cancel" });
  const copy = Object.assign(document.createElement("button"), { textContent: "Copy" });
  const send = Object.assign(document.createElement("button"), { textContent: "Paste into session", className: "primary" });
  send.disabled = !targets.length;
  actions.append(cancel, copy, send);
  box.append(title, head, note);
  if (targets.length) box.appendChild(toRow);
  else box.appendChild(Object.assign(document.createElement("p"), { className: "hint", textContent: "No running session is open — copy it, or open one first." }));
  box.append(preview, actions);
  backdrop.appendChild(box);
  hideBrowserWebviews();
  document.body.appendChild(backdrop);
  const close = () => {
    backdrop.remove();
    fitAll();
  };
  const message = () => invoke("design_pick_message", { pick, note: note.value });
  let pending = 0;
  const repaint = async () => {
    const n = ++pending;
    const text = await message().catch((e) => `${e}`);
    if (n === pending) preview.textContent = text;
  };
  note.oninput = repaint;
  repaint();
  cancel.onclick = close;
  copy.onclick = async () => {
    copyText(await message(), "Element");
    close();
  };
  send.onclick = async () => {
    const sid = to.value;
    const entry = state.open.get(sid);
    if (!entry || !entry.term) return;
    // A paste, not keystrokes: bracketed when the agent asks for it, and no
    // Enter — the user reads it in the session and sends it.
    entry.term.paste(await message());
    close();
    if (ws().panes.includes(sid)) assignToFocusedPane(sid);
    else flashToast(`Pasted into ${(state.sessions.find((s) => s.id === sid) || {}).name || "the session"} — open it to send`);
  };
  wireBackdropDismiss(backdrop, close);
  backdrop.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") close();
    else if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && !send.disabled) send.click();
  });
  setTimeout(() => note.focus(), 0);
}

/// Per-pane chrome strip — back/forward, reload⇄stop, address bar
/// (URL or search), copy-URL, open-external — above the .b-slot div
/// the native webview covers.
function buildBrowserPaneEl(entry) {
  const el = document.createElement("div");
  el.className = "browser-pane";

  const chrome = document.createElement("div");
  chrome.className = "b-chrome";
  // Clicks inside the native webview never reach the DOM — clicking the
  // chrome strip is how a browser pane takes focus.
  chrome.addEventListener("mousedown", () => {
    const w = ws();
    const i = w.panes.indexOf(entry.id);
    if (i >= 0 && w.focused !== i) {
      w.focused = i;
      syncActiveToFocused();
      renderPanes();
      renderTabs();
    }
  });

  const btn = (icon, title, fn) => {
    const b = document.createElement("button");
    b.className = "icon-btn";
    b.title = title;
    b.innerHTML = svgIcon(icon);
    b.onclick = fn;
    chrome.appendChild(b);
    return b;
  };
  btn("arrow-left", "Back", () =>
    invoke("browser_history", { tab: entry.tabId, delta: -1 }).catch(() => {}),
  );
  btn("arrow-right", "Forward", () =>
    invoke("browser_history", { tab: entry.tabId, delta: 1 }).catch(() => {}),
  );
  const navBtn = btn("reload", "Reload", () => {
    if (entry.loading) invoke("browser_stop", { tab: entry.tabId }).catch(() => {});
    else invoke("browser_reload", { tab: entry.tabId }).catch(() => {});
  });
  // Reload ⇄ Stop, driven by browser-nav page-load events.
  entry.setNavState = () => {
    navBtn.innerHTML = svgIcon(entry.loading ? "x" : "reload");
    navBtn.title = entry.loading ? "Stop" : "Reload";
    navBtn.classList.toggle("loading", !!entry.loading);
  };

  const urlInput = document.createElement("input");
  urlInput.type = "text";
  urlInput.className = "b-url";
  urlInput.spellcheck = false;
  urlInput.placeholder = "Search or enter address";
  urlInput.value = entry.url === "about:blank" ? "" : entry.url;
  // Select-all on focus EXCEPT from a mouse press, where the pointer decides.
  // Selecting on `focus` unconditionally makes the URL unselectable by hand:
  // mousedown focuses first, so the ensuing mouseup collapses the selection to a
  // caret and a drag has nothing left to extend.
  let mouseFocus = false;
  urlInput.addEventListener("mousedown", () => {
    mouseFocus = document.activeElement !== urlInput;
  });
  urlInput.addEventListener("focus", () => {
    if (!mouseFocus) urlInput.select();
  });
  urlInput.addEventListener("mouseup", () => {
    // Only a click with no drag (empty selection) means "select all".
    if (mouseFocus && urlInput.selectionStart === urlInput.selectionEnd) urlInput.select();
    mouseFocus = false;
  });
  urlInput.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      urlInput.value = entry.url === "about:blank" ? "" : entry.url;
      urlInput.blur();
      return;
    }
    if (e.key !== "Enter") return;
    const url = normalizeBrowserInput(urlInput.value);
    if (!url) return;
    browserNavigate(entry, url);
    urlInput.blur();
  });
  chrome.appendChild(urlInput);
  entry.urlInput = urlInput;

  // Shown while an agent acts on the tab (app/browser-agent.js).
  const agentEl = document.createElement("span");
  agentEl.className = "b-agent";
  agentEl.hidden = true;
  chrome.appendChild(agentEl);
  entry.agentEl = agentEl;

  const pickBtn = btn("target", "Design mode — pick an element and send it to a session", () => browserPickElement(entry, pickBtn));
  btn("copy", "Copy URL", () => copyText(entry.url, "URL"));
  btn("external-link", "Open in system browser", () =>
    invoke("open_external", { url: entry.url }).catch(console.error),
  );

  const slot = document.createElement("div");
  slot.className = "b-slot";

  el.appendChild(chrome);
  el.appendChild(slot);
  entry.slot = slot;
  return el;
}

/// Build the `state.open` entry for a browser tab (no webview yet —
/// `syncBrowserWebviews` materializes it on first visibility).
function makeBrowserEntry(id, url, name, renamed, openedBy) {
  const entry = {
    kind: "browser",
    id,
    tabId: id.slice("browser-".length),
    url,
    name: name || (url === "about:blank" ? "New tab" : hostnameOf(url)),
    renamed: !!renamed,
    openedBy: openedBy || null, // the agent session that opened it
    created: false,
    creating: false,
    loading: false,
    zoom: 1,
    el: null,
    slot: null,
    urlInput: null,
    setNavState: null,
  };
  entry.el = buildBrowserPaneEl(entry);
  return entry;
}

/// Open `url` as a first-class tab in the active workspace. Reuses an
/// existing tab showing the same URL instead of duplicating it. Without
/// a URL, opens a blank tab with the address bar focused (browser-like).
/// If the focused pane already holds something, push a fresh split pane
/// and focus it — so a browser open lands beside the current session
/// instead of replacing it. No-op when the focused pane is empty.
function ensureFreePane() {
  if (ws().panes[ws().focused] != null) splitFocusedPane();
}

/// Open a URL in a clash browser tab. `mode` controls placement:
///   - "split": a NEW split pane beside the current session, which stays
///     visible. Every open path uses this — PR/link/port/repo and the blank
///     "new tab" command — so a browser never evicts what you were looking at.
///   - undefined: take over the focused pane. No caller uses it; `ensureFreePane`
///     is what makes "split" non-destructive and this opts out.
///   - "background": always create a fresh tab in the strip/sidebar without
///     stealing focus — used by link clicks (target="_blank", window.open)
///     inside the embedded browser; no dedup, no pane takeover, no switch.
function openBrowserTab(url, mode) {
  const blank = !url;
  if (blank) url = "about:blank";
  const w = ws();
  const background = mode === "background";
  const split = mode === "split";
  if (!blank && !background) {
    for (const [id, entry] of state.open) {
      if (entry.kind === "browser" && entry.url === url && w.sessions.includes(id)) {
        // Already open here — surface it (in its own split if split-mode
        // and it isn't already in a pane) rather than spawning a duplicate.
        if (split && w.panes.indexOf(id) < 0) ensureFreePane();
        assignToFocusedPane(id);
        return;
      }
    }
  }
  const id = "browser-" + browserNextTabId++;
  const entry = makeBrowserEntry(id, url);
  state.open.set(id, entry);
  claimSession(id);
  if (background) {
    // Surface the new tab in the strip/sidebar without stealing focus.
    saveWorkspaces();
    renderTabs();
    renderSidebar();
  } else {
    if (split) ensureFreePane();
    assignToFocusedPane(id);
    saveWorkspaces();
  }
  if (!browserUrlPoll) browserUrlPoll = setInterval(syncBrowserUrls, 1500);
  if (blank) setTimeout(() => entry.urlInput?.focus(), 50);
}

/// Recreate persisted browser tabs (entries only — webviews are lazy).
function restoreBrowserTabs() {
  const owned = new Set(state.workspaces.flatMap((w) => w.sessions));
  let maxId = 0;
  for (const t of pendingBrowserTabs) {
    if (!t || typeof t.id !== "string" || !isBrowserTab(t.id)) continue;
    const n = parseInt(t.id.slice("browser-".length), 10);
    if (Number.isFinite(n)) maxId = Math.max(maxId, n);
    if (!owned.has(t.id) || typeof t.url !== "string" || !t.url) continue;
    state.open.set(t.id, makeBrowserEntry(t.id, t.url, t.name, t.renamed, typeof t.openedBy === "string" ? t.openedBy : null));
  }
  browserNextTabId = maxId + 1;
  pendingBrowserTabs = [];
  if (state.open.size && !browserUrlPoll) {
    browserUrlPoll = setInterval(syncBrowserUrls, 1500);
  }
}

/// Single source of truth for webview geometry/visibility — runs after
/// every layout change (fitAll). A browser tab's webview is shown iff
/// the tab sits in a visible pane of the active workspace.
function syncBrowserWebviews() {
  // A modal dialog is up: native webviews paint over all DOM, so leave them
  // hidden. Matters for *nested* dialogs (the Jira ticket prompt over the
  // share dialog): the inner one's close calls fitAll() while the outer is
  // still open. Whichever dialog closes last runs fitAll() with no backdrop
  // left, and that call restores the webviews.
  if (document.querySelector(".dialog-backdrop")) return;
  // The same for the Settings modal and the layouts' overlays (Topbar's
  // drop-down, the right-panel drawers): they are not `.dialog-backdrop`s.
  if (typeof overlayOut === "function" && overlayOut()) return;
  const w = ws();
  const visible = new Set(
    (w.zoomed ? [w.panes[w.focused]] : w.panes).filter(
      (id) => id && isBrowserTab(id),
    ),
  );
  for (const [id, entry] of state.open) {
    if (entry.kind !== "browser") continue;
    // Pre-creation states are the diagnostic gold: why a webview did or
    // didn't materialize. Quiet once created (set_bounds churn is noise).
    if (!entry.created)
      dlog("browser sync:", id, "visible=" + visible.has(id), "connected=" + !!(entry.slot && entry.slot.isConnected), "creating=" + entry.creating);
    if (visible.has(id) && entry.slot && entry.slot.isConnected) {
      const r = entry.slot.getBoundingClientRect();
      if (!entry.created)
        dlog("browser sync rect:", id, JSON.stringify({ x: r.x, y: r.y, w: r.width, h: r.height }));
      if (r.width <= 0 || r.height <= 0) continue; // layout not settled yet
      const rect = { x: r.x, y: r.y, w: r.width, h: r.height };
      if (!entry.created) {
        if (entry.creating) continue;
        entry.creating = true;
        invoke("browser_open", { tab: entry.tabId, url: entry.url, ...rect, signins: state.settings.browserSignins === "auto" })
          .then(() => {
            entry.created = true;
            if (entry.zoom && entry.zoom !== 1) {
              invoke("browser_set_zoom", { tab: entry.tabId, factor: entry.zoom }).catch(() => {});
            }
          })
          .catch((e) => dlog("browser_open failed:", entry.tabId, e))
          .finally(() => {
            entry.creating = false;
          });
      } else {
        invoke("browser_set_bounds", { tab: entry.tabId, ...rect }).catch(() => {});
        invoke("browser_set_visible", { tab: entry.tabId, visible: true }).catch(() => {});
      }
    } else if (entry.created) {
      invoke("browser_set_visible", { tab: entry.tabId, visible: false }).catch(() => {});
    }
  }
}

/// Native webviews paint over the DOM — hide them while a modal dialog
/// is up so it stays visible and clickable. fitAll() restores them.
function hideBrowserWebviews() {
  for (const entry of state.open.values()) {
    if (entry.kind === "browser" && entry.created) {
      invoke("browser_set_visible", { tab: entry.tabId, visible: false }).catch(() => {});
    }
  }
}

/// Keep tab labels and URL bars in sync with in-page navigation.
async function syncBrowserUrls() {
  const w = ws();
  const visible = w.zoomed ? [w.panes[w.focused]] : w.panes;
  for (const id of visible) {
    const entry = id && state.open.get(id);
    if (!entry || entry.kind !== "browser" || !entry.created) continue;
    try {
      const url = await invoke("browser_get_url", { tab: entry.tabId });
      if (url && url !== entry.url) {
        entry.url = url;
        if (!entry.renamed) entry.name = hostnameOf(url);
        renderTabs();
        saveWorkspaces();
      }
      if (entry.urlInput && document.activeElement !== entry.urlInput) {
        entry.urlInput.value = entry.url === "about:blank" ? "" : entry.url;
      }
    } catch (e) {
      void e;
    }
  }
}

// Page-load lifecycle from the backend — spinner/stop state, plus
// instant URL-bar and tab-label updates (the poll only covers SPAs).
listen("browser-nav", (event) => {
  const { tab, event: phase, url } = event.payload;
  for (const entry of state.open.values()) {
    if (entry.kind !== "browser" || entry.tabId !== tab) continue;
    entry.loading = phase === "started";
    if (url && url !== entry.url) {
      entry.url = url;
      if (!entry.renamed) {
        entry.name = url === "about:blank" ? "New tab" : hostnameOf(url);
      }
      renderTabs();
      saveWorkspaces();
    }
    if (entry.urlInput && document.activeElement !== entry.urlInput) {
      entry.urlInput.value = entry.url === "about:blank" ? "" : entry.url;
    }
    entry.setNavState?.();
    break;
  }
});

// A link inside the embedded browser that wants a new window/tab
// (target="_blank", window.open) opens a new clash browser tab in the
// background — the tab the user is reading stays focused.
listen("browser-open-tab", (event) => {
  const url = event.payload;
  if (typeof url === "string" && /^https?:\/\//.test(url)) openBrowserTab(url, "background");
});

// Pane-area geometry changes that bypass renderPanes (details panel
// open/close, sidebar drag) still move the slots — observe the host.
new ResizeObserver(() => {
  syncBrowserWebviews();
}).observe($("terminal-host"));
