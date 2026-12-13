// ── Terminal file drops ─────────────────────────────────────────────
// Native file drops are off (`dragDropEnabled: false`, which in-page DnD
// needs), so a Finder drop arrives as DOM `File`s with bytes and no path.
// A drop on a terminal types paths, like iTerm2: real ones when the drop
// carries file:// URLs, otherwise a copy stored by `save_dropped_file`.
// Claude Code and OMP turn a typed image path into an attachment.

const dragHasFiles = (ev) => [...(ev.dataTransfer?.types || [])].includes("Files");

function fileToBase64(file) {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).replace(/^data:[^,]*,/, ""));
    r.onerror = () => reject(r.error || new Error("could not read the file"));
    r.readAsDataURL(file);
  });
}

async function droppedPaths(dt) {
  const real = fileUriPaths(dt.getData("text/uri-list"));
  const files = [...(dt.files || [])];
  if (real.length && real.length >= files.length) return real;
  const out = [];
  for (const f of files) {
    out.push(await invoke("save_dropped_file", { name: f.name, data: await fileToBase64(f) }));
  }
  return out;
}

/// An image file's picture as a data URL, read as the Files panel previews
/// one; "" for a file that is not an image or is too large to show.
async function fileImageUrl(path) {
  const cut = path.lastIndexOf("/");
  const p = await invoke("explorer_read", { root: path.slice(0, cut) || "/", rel: path.slice(cut + 1) });
  return p && p.kind === "image" ? `data:${p.mime};base64,${p.base64}` : "";
}

function wireTerminalDrop(el, sid) {
  el.addEventListener("dragover", (ev) => {
    if (!dragHasFiles(ev)) return;
    ev.preventDefault();
    ev.dataTransfer.dropEffect = "copy";
  });
  el.addEventListener("drop", async (ev) => {
    if (!dragHasFiles(ev)) return;
    ev.preventDefault();
    ev.stopPropagation();
    const entry = state.open.get(sid);
    if (!entry || !entry.term) return;
    if (entry.deferred) {
      flashToast("Resume the session, then drop the file again");
      return;
    }
    try {
      const paths = await droppedPaths(ev.dataTransfer);
      if (!paths.length) return;
      entry.term.paste(`${dropPasteText(paths)} `);
      entry.term.focus();
    } catch (e) {
      uiAlert(`Drop failed: ${e}`);
    }
  });
}

// A file dropped anywhere else must not navigate the webview to it.
document.addEventListener("dragover", (ev) => {
  if (dragHasFiles(ev)) ev.preventDefault();
});
document.addEventListener("drop", (ev) => {
  if (dragHasFiles(ev)) ev.preventDefault();
});

// ── Files panel ─────────────────────────────────────────────────
// A file explorer docked right of the panes (⌘E), rooted at the focused
// session's directory unless pinned. Pure half: files.js; backend:
// explorer_* commands. Behaviour: README → Files.

const filesPanel = {
  open: false,
  root: null, // absolute folder the tree shows
  rootSession: null, // session the root was taken from — the mention target
  pinned: false,
  showIgnored: false,
  changedOnly: false, // list only what git reports as changed
  children: {}, // folder rel ("" = root) -> sorted entries
  expanded: new Set(),
  expandedByRoot: new Map(), // each root's open folders, kept across switches
  status: null, // GitSummary | null outside a repo
  index: null,
  query: "",
  matches: null, // finder results while a query is typed
  capped: false,
  selected: null, // rel of the keyboard selection
  error: null,
  seq: 0, // drops out-of-order results after a root switch
  sig: "", // last rendered data, so a poll that changed nothing repaints nothing
};
const FILES_POLL_MS = 4000;
const FILES_FIND_LIMIT = 200;

function sessionDir(s) {
  return s ? s.cwd || s.project_path || null : null;
}

function toggleFilesPanel(open) {
  const want = open ?? !filesPanel.open;
  // The layout decides whether the inspector makes room (sidebar layout adapter).
  if (want && !filesPanel.open && typeof rightPanelOpening === "function") rightPanelOpening("files");
  filesPanel.open = want;
  $("files-panel").classList.toggle("hidden", !want);
  $("files-resizer").classList.toggle("hidden", !want);
  $("files-btn").classList.toggle("on", want);
  saveWorkspaces();
  if (want && typeof afterRightPanelOpened === "function") afterRightPanelOpened();
  else fitAll();
  if (!want) return;
  if (!filesPanel.root || !filesPanel.pinned) {
    const s = state.sessions.find((x) => x.id === state.activeTab);
    const dir = sessionDir(s) || filesPanel.root || state.settings.defaultCwd || null;
    if (dir && dir !== filesPanel.root) {
      setFilesRoot(dir, s ? s.id : null);
      return;
    }
  }
  if (filesPanel.root) refreshFiles();
  else renderFilesPanel();
}

/// Follow the focused tab: called from renderTabs, so every way of focusing
/// a session lands here. Tabs without a directory (previews, browsers) keep
/// the current root.
function syncFilesRoot() {
  if (!filesPanel.open || filesPanel.pinned) return;
  const s = state.sessions.find((x) => x.id === state.activeTab);
  const dir = sessionDir(s);
  if (!dir) return;
  filesPanel.rootSession = s.id;
  if (dir !== filesPanel.root) setFilesRoot(dir, s.id);
}

function setFilesRoot(dir, sessionId) {
  if (filesPanel.root) filesPanel.expandedByRoot.set(filesPanel.root, filesPanel.expanded);
  filesPanel.root = dir;
  filesPanel.rootSession = sessionId ?? filesPanel.rootSession;
  filesPanel.children = {};
  filesPanel.expanded = new Set(filesPanel.expandedByRoot.get(dir) || []);
  filesPanel.status = null;
  filesPanel.index = null;
  filesPanel.matches = null;
  filesPanel.selected = null;
  filesPanel.error = null;
  filesPanel.sig = "";
  $("files-filter").value = filesPanel.query = "";
  $("files-list").scrollTop = 0;
  renderFilesPanel();
  refreshFiles();
}

/// Re-list the root and every visible expanded folder, and re-read git
/// status, in one round. Repaints only when something changed.
async function refreshFiles() {
  const root = filesPanel.root;
  if (!root) return;
  const seq = ++filesPanel.seq;
  const dirs = foldersToRefresh(filesPanel.expanded);
  let children;
  let status = null;
  try {
    [children, status] = await Promise.all([
      invoke("explorer_list", { root, dirs, showIgnored: filesPanel.showIgnored }),
      invoke("explorer_git_status", { root }).catch(() => null),
    ]);
  } catch (e) {
    children = {};
    dlog(`explorer_list failed: ${e}`);
  }
  if (seq !== filesPanel.seq || root !== filesPanel.root) return;
  filesPanel.error = children[""] ? null : `Can't read ${root}`;
  // An expanded folder that no longer lists was deleted (or renamed away).
  for (const d of dirs) if (d && !children[d]) filesPanel.expanded.delete(d);
  filesPanel.children = children;
  filesPanel.status = status;
  filesPanel.index = statusIndex(status);
  const sig = JSON.stringify([children, status]);
  if (sig === filesPanel.sig) return;
  filesPanel.sig = sig;
  if (filesPanel.query) runFilesFind();
  else renderFilesPanel();
}

async function toggleFilesDir(rel) {
  if (filesPanel.expanded.has(rel)) {
    filesPanel.expanded.delete(rel);
    renderFilesPanel();
    return;
  }
  filesPanel.expanded.add(rel);
  renderFilesPanel();
  if (filesPanel.children[rel]) return;
  const root = filesPanel.root;
  try {
    const got = await invoke("explorer_list", {
      root,
      dirs: [rel],
      showIgnored: filesPanel.showIgnored,
    });
    if (root !== filesPanel.root) return;
    Object.assign(filesPanel.children, got);
    renderFilesPanel();
  } catch (e) {
    flashToast(`Can't open ${rel}: ${e}`);
  }
}

let filesFindTimer = null;
function onFilesFilterInput() {
  filesPanel.query = $("files-filter").value.trim();
  clearTimeout(filesFindTimer);
  if (!filesPanel.query) {
    filesPanel.matches = null;
    filesPanel.selected = null;
    renderFilesPanel();
    return;
  }
  filesFindTimer = setTimeout(runFilesFind, 120);
}

async function runFilesFind() {
  const root = filesPanel.root;
  const query = filesPanel.query;
  if (!root || !query) return;
  try {
    const res = await invoke("explorer_find", { root, query, limit: FILES_FIND_LIMIT });
    if (root !== filesPanel.root || query !== filesPanel.query) return;
    filesPanel.matches = res.matches;
    filesPanel.capped = res.capped;
    if (!res.matches.some((m) => m.rel === filesPanel.selected)) {
      filesPanel.selected = res.matches[0]?.rel ?? null;
    }
  } catch (e) {
    dlog(`explorer_find failed: ${e}`);
    if (root !== filesPanel.root || query !== filesPanel.query) return;
    filesPanel.matches = [];
  }
  renderFilesPanel();
}

/// The rows on screen, in order — the tree, or the finder's results.
function visibleFileRows() {
  if (filesPanel.matches) {
    return filesPanel.matches.map((m) => ({
      rel: m.rel,
      name: m.rel.split("/").pop(),
      isDir: false,
      match: m,
    }));
  }
  if (filesPanel.changedOnly && filesPanel.status) {
    return filesPanel.status.entries.map((e) => {
      const rel = e.rel.replace(/\/$/, "");
      return { rel, name: rel.split("/").pop(), isDir: e.rel.endsWith("/"), changed: e.mark };
    });
  }
  return fileTreeRows(filesPanel.children, filesPanel.expanded);
}

function renderFilesPanel() {
  const root = filesPanel.root;
  const st = filesPanel.status;
  $("files-root").textContent = root ? root.split("/").pop() || root : "No folder";
  $("files-root").title = root || "";
  const branch = $("files-branch");
  if (st && st.branch) {
    const ab = `${st.ahead ? ` ↑${st.ahead}` : ""}${st.behind ? ` ↓${st.behind}` : ""}`;
    branch.textContent = `⎇ ${st.branch}${ab}`;
    branch.title = `${st.entries.length} changed path${st.entries.length === 1 ? "" : "s"}`;
    branch.classList.remove("hidden");
  } else {
    branch.classList.add("hidden");
  }
  $("files-pin-btn").classList.toggle("on", filesPanel.pinned);
  $("files-pin-btn").title = filesPanel.pinned
    ? "Pinned to this folder — click to follow the focused session again"
    : "Following the focused session — click to pin this folder";
  $("files-ignored-btn").classList.toggle("on", filesPanel.showIgnored);
  $("files-changed-btn").classList.toggle("on", filesPanel.changedOnly);
  $("files-changed-btn").disabled = !st;

  const list = $("files-list");
  const scroll = list.scrollTop;
  list.innerHTML = "";
  if (!root) {
    list.innerHTML = "<p class='hint files-empty'>Focus a session, or pick a folder with 📁.</p>";
    return;
  }
  if (filesPanel.error) {
    list.innerHTML = `<p class='hint files-empty'>${escapeHtml(filesPanel.error)}</p>`;
    return;
  }
  const rows = visibleFileRows();
  if (filesPanel.matches && !rows.length) {
    list.innerHTML = "<p class='hint files-empty'>No matching files.</p>";
    return;
  }
  if (!filesPanel.matches && filesPanel.changedOnly && st && !rows.length) {
    list.innerHTML = "<p class='hint files-empty'>No changes — the working tree is clean.</p>";
    return;
  }
  for (const row of rows) list.appendChild(buildFileRow(row));
  if (filesPanel.matches && filesPanel.capped) {
    const note = document.createElement("p");
    note.className = "hint files-empty";
    note.textContent = "Large folder: only part of it was searched.";
    list.appendChild(note);
  }
  list.scrollTop = scroll;
}

function buildFileRow(row) {
  const item = document.createElement("div");
  item.className =
    "list-item note-item file-item" +
    (row.isDir ? " note-dir" : "") +
    (row.ignored ? " file-ignored" : "") +
    (row.rel === filesPanel.selected ? " selected" : "");
  item.dataset.rel = row.rel;
  const mark = markFor(filesPanel.index, row.rel, row.isDir);
  const glyph = mark && markGlyph(mark);
  const open = row.isDir && filesPanel.expanded.has(row.rel);
  const kind = row.isDir ? { icon: open ? "folder-open" : "folder", tone: "folder" } : fileKind(row.name);
  const icon = `<span class="file-icon fk-${kind.tone}">${svgIcon(kind.icon, 14)}</span>`;
  if (row.match || row.changed) {
    // A flat list (finder results, changed files): the folder rides after the name.
    item.style.paddingLeft = "10px";
    const dir = row.rel.includes("/") ? row.rel.slice(0, row.rel.lastIndexOf("/")) : "";
    const name = row.match ? highlightMatch(row.rel, row.match.positions) : escapeHtml(row.name);
    const where = row.changed && dir ? ` <span class="file-dir">${escapeHtml(dir)}</span>` : "";
    item.innerHTML = `${icon}<span class="list-name file-match">${name}${where}</span>`;
    item.title = dir ? row.rel : row.name;
  } else {
    item.style.paddingLeft = `${8 + row.depth * 14}px`;
    const caret = row.isDir
      ? `<span class="note-caret ${open ? "open" : ""}">${svgIcon("chevron", 12)}</span>`
      : `<span class="note-caret note-caret-spacer"></span>`;
    item.innerHTML = `${caret}${icon}<span class="list-name">${escapeHtml(row.name)}${
      row.isSymlink ? " <span class='dim'>↪</span>" : ""
    }</span>`;
    item.title = row.isDir ? row.rel : `${row.rel} · ${formatSize(row.size)}`;
  }
  if (glyph) {
    const m = document.createElement("span");
    m.className = `file-mark mark-${mark}`;
    m.textContent = glyph.letter;
    m.title = glyph.title;
    item.appendChild(m);
  }
  item.onclick = () => {
    filesPanel.selected = row.rel;
    // In the changed-files list a click is "what changed here", IntelliJ's
    // Local Changes; everywhere else it previews.
    if (row.changed) {
      showFileChanges(row.rel);
      renderFilesPanel();
    } else if (row.isDir) toggleFilesDir(row.rel);
    else {
      openFilePreview(joinPath(filesPanel.root, row.rel));
      renderFilesPanel();
    }
  };
  item.ondblclick = () => {
    if (!row.isDir) openFilePreview(joinPath(filesPanel.root, row.rel), { keep: true });
  };
  item.oncontextmenu = (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    fileContextMenu(row, ev.clientX, ev.clientY);
  };
  // Dragging a row into a terminal types its path, like a Finder drop.
  item.draggable = true;
  item.addEventListener("dragstart", (ev) => {
    ev.dataTransfer.setData("text/plain", joinPath(filesPanel.root, row.rel));
    ev.dataTransfer.effectAllowed = "copy";
  });
  return item;
}

/// The diff viewer narrowed to `rel` (a file or a folder under the root),
/// or the whole root when `rel` is empty.
function showFileChanges(rel) {
  const root = filesPanel.root;
  if (!root) return;
  const name = rel ? rel.split("/").pop() : root.split("/").pop() || root;
  openDiffViewer({ title: name, dir: root, paths: rel ? [rel] : [] });
}

/// The session a mention goes to: the focused one, else the session the
/// panel took its root from.
function mentionTarget() {
  const focused = state.sessions.find((x) => x.id === state.activeTab);
  if (focused) return focused;
  return state.sessions.find((x) => x.id === filesPanel.rootSession) || null;
}

async function mentionInSession(abs) {
  const s = mentionTarget();
  const entry = s && state.open.get(s.id);
  if (!s || !entry || !entry.term || entry.deferred) {
    flashToast("Open a running session to mention a file in it");
    return;
  }
  try {
    await invoke("send_input", { sessionId: s.id, text: mentionText(sessionDir(s), abs) });
    assignToFocusedPane(s.id);
  } catch (e) {
    uiAlert(`Mention failed: ${e}`);
  }
}

function fileContextMenu(row, x, y) {
  const abs = joinPath(filesPanel.root, row.rel);
  const target = mentionTarget();
  const items = [];
  if (row.isDir) {
    items.push({
      label: filesPanel.expanded.has(row.rel) ? "Collapse" : "Expand",
      icon: "chevron",
      action: () => toggleFilesDir(row.rel),
    });
    items.push({
      label: "Show as root",
      icon: "folder",
      action: () => {
        filesPanel.pinned = true;
        setFilesRoot(abs);
      },
    });
    items.push({ label: "New terminal here", icon: "terminal", action: () => openShellAt(abs) });
  } else {
    items.push({ label: "Preview", icon: "file", action: () => openFilePreview(abs, { keep: true }) });
    items.push({
      label: "Open in editor…",
      icon: "pencil",
      action: () => openScratchInEditor({ title: row.name, path: abs }, x, y),
    });
  }
  items.push({
    label: "Mention in session",
    icon: "at",
    hint: target ? displayName(target) : "",
    action: () => mentionInSession(abs),
  });
  if (filesPanel.status) {
    items.push(null);
    items.push({
      label: "Show changes",
      icon: "diff",
      hint: markFor(filesPanel.index, row.rel, row.isDir) ? "" : "unchanged",
      action: () => showFileChanges(row.rel),
    });
    if (!row.isDir) {
      items.push({ label: "Show history", icon: "history", action: () => openFileHistory(filesPanel.root, row.rel) });
      if (row.changed !== "deleted" && row.changed !== "untracked") {
        items.push({ label: "Annotate", icon: "annotate", action: () => openFilePreview(abs, { keep: true, blame: true }) });
      }
    }
  }
  items.push(null);
  items.push({ label: "Copy absolute path", icon: "copy", action: () => copyText(abs, "absolute path") });
  items.push({ label: "Copy relative path", icon: "copy", action: () => copyText(row.rel, "relative path") });
  items.push({ label: "Copy name", icon: "copy", action: () => copyText(row.name, "name") });
  items.push(null);
  items.push({
    label: navigator.platform.startsWith("Mac") ? "Reveal in Finder" : "Show in file manager",
    icon: "external-link",
    action: () => invoke("explorer_reveal", { path: abs }).catch((e) => uiAlert(`${e}`)),
  });
  showContextMenu(x, y, items);
}

async function openShellAt(cwd) {
  const home = ws();
  try {
    const sid = await invoke("create_terminal", {
      shell: state.settings.termShell || null,
      cwd,
      cols: 120,
      rows: 40,
    });
    await openSession(sid, `$ ${cwd.split("/").pop()}`, { home });
  } catch (e) {
    uiAlert(`New terminal failed: ${e}`);
  }
}

async function pickFilesRoot() {
  const dir = await pickDirectory(filesPanel.root || "", "Show a folder in Files");
  if (!dir) return;
  filesPanel.pinned = true;
  setFilesRoot(dir);
}

function moveFilesSelection(delta) {
  const rows = visibleFileRows();
  if (!rows.length) return;
  const i = rows.findIndex((r) => r.rel === filesPanel.selected);
  const next = rows[Math.max(0, Math.min(rows.length - 1, i < 0 ? 0 : i + delta))];
  filesPanel.selected = next.rel;
  renderFilesPanel();
  $("files-list")
    .querySelector(`.file-item.selected`)
    ?.scrollIntoView({ block: "nearest" });
}

/// Arrow keys / Enter in the filter box and on the tree: ↑↓ move, → / ← open
/// and close a folder, Enter previews (⌥Enter mentions it in the session).
function onFilesKey(e) {
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    moveFilesSelection(e.key === "ArrowDown" ? 1 : -1);
    return;
  }
  const row = visibleFileRows().find((r) => r.rel === filesPanel.selected);
  if (e.key === "Escape") {
    if (filesPanel.query) {
      $("files-filter").value = "";
      onFilesFilterInput();
    } else {
      document.activeElement?.blur();
    }
    e.stopPropagation();
    return;
  }
  if (!row) return;
  const open = filesPanel.expanded.has(row.rel);
  if (row.isDir && ((e.key === "ArrowRight" && !open) || (e.key === "ArrowLeft" && open))) {
    e.preventDefault();
    toggleFilesDir(row.rel);
    return;
  }
  if (e.key === "Enter") {
    e.preventDefault();
    const abs = joinPath(filesPanel.root, row.rel);
    if (e.altKey) mentionInSession(abs);
    else if (row.isDir) toggleFilesDir(row.rel);
    else openFilePreview(abs, { keep: true });
  }
}

function initFilesPanel() {
  $("files-btn").innerHTML = svgIcon("folder");
  $("files-btn").onclick = () => toggleFilesPanel();
  $("files-close-btn").innerHTML = svgIcon("x", 13);
  $("files-close-btn").onclick = () => toggleFilesPanel(false);
  $("files-refresh-btn").innerHTML = svgIcon("reload", 12);
  $("files-refresh-btn").onclick = () => {
    filesPanel.sig = "";
    refreshFiles();
  };
  $("files-collapse-btn").innerHTML = svgIcon("minus", 12);
  $("files-collapse-btn").onclick = () => {
    filesPanel.expanded.clear();
    renderFilesPanel();
  };
  $("files-pick-btn").innerHTML = svgIcon("folder-open", 12);
  $("files-pin-btn").innerHTML = svgIcon("pin", 12);
  $("files-ignored-btn").innerHTML = svgIcon("eye", 12);
  $("files-changed-btn").innerHTML = svgIcon("git-commit", 12);
  $("files-changed-btn").onclick = () => {
    filesPanel.changedOnly = !filesPanel.changedOnly;
    filesPanel.selected = null;
    saveWorkspaces();
    renderFilesPanel();
  };
  $("files-diff-btn").innerHTML = svgIcon("diff", 12);
  $("files-diff-btn").onclick = () => showFileChanges("");
  $("files-pick-btn").onclick = pickFilesRoot;
  $("files-pin-btn").onclick = () => {
    filesPanel.pinned = !filesPanel.pinned;
    if (!filesPanel.pinned) syncFilesRoot();
    renderFilesPanel();
  };
  $("files-ignored-btn").onclick = () => {
    filesPanel.showIgnored = !filesPanel.showIgnored;
    filesPanel.children = {};
    filesPanel.sig = "";
    saveWorkspaces();
    refreshFiles();
  };
  $("files-root").onclick = () => {
    if (filesPanel.root) invoke("explorer_reveal", { path: filesPanel.root }).catch(() => {});
  };
  $("files-filter").addEventListener("input", onFilesFilterInput);
  $("files-filter").addEventListener("keydown", onFilesKey);
  $("files-list").addEventListener("keydown", onFilesKey);
  // Polled rather than watched: a checkout's build output would flood a
  // recursive watcher, and the panel only needs to be fresh while visible.
  setInterval(() => {
    if (filesPanel.open && filesPanel.root && !document.hidden) refreshFiles();
  }, FILES_POLL_MS);
  window.addEventListener("focus", () => {
    if (filesPanel.open && filesPanel.root) refreshFiles();
  });
}

// ── File preview tabs ───────────────────────────────────────────

/// Open `abs` in a preview tab. Previews share one pane beside the session:
/// a click replaces the previous preview unless that one was kept (double-
/// click, Enter, or the tab's Keep button), the VS Code preview convention.
function openFilePreview(abs, opts = {}) {
  const key = `view:file:${abs}`;
  const name = abs.split("/").pop();
  const w = ws();
  if (!state.open.has(key)) {
    const slot = w.panes.findIndex((p) => p && p.startsWith("view:file:"));
    if (slot >= 0) {
      w.focused = slot;
      const old = state.open.get(w.panes[slot]);
      if (old && old.transient) {
        old.el.remove();
        state.open.delete(w.panes[slot]);
        w.panes[slot] = null;
      }
    } else {
      ensureFreePane();
    }
  }
  openViewTab(key, `▤ ${name}`, (el) =>
    renderFilePreview(el, abs, { blame: !!opts.blame, edit: !!opts.edit, line: opts.line })
  );
  const entry = state.open.get(key);
  entry.transient = opts.keep || opts.edit ? false : entry.transient ?? true;
  renderTabs();
}

let hljsLoading = null;
/// Lazy-load the vendored highlight.js (the mermaid precedent): parsed the
/// first time a preview needs it, never at boot.
function ensureHighlight() {
  if (typeof hljs !== "undefined") return Promise.resolve(true);
  if (!hljsLoading) {
    hljsLoading = new Promise((resolve) => {
      const s = document.createElement("script");
      s.src = "vendor/highlight.min.js";
      s.onload = () => resolve(typeof hljs !== "undefined");
      s.onerror = () => resolve(false);
      document.head.appendChild(s);
    });
  }
  return hljsLoading;
}
// Highlighting cost grows with size; past this a preview stays plain.
const HIGHLIGHT_MAX_CHARS = 400_000;
// The editor re-highlights on every keystroke up to this size; past it the
// colours follow a pause in typing.
const EDIT_SYNC_HIGHLIGHT_MAX = 60_000;

async function renderFilePreview(el, abs, opts = {}) {
  el.classList.add("file-view");
  const dir = abs.slice(0, abs.lastIndexOf("/")) || "/";
  const name = abs.split("/").pop();
  el.innerHTML = `<div class="file-view-bar">
      <span class="file-view-path" title="${escapeHtml(abs)}">${escapeHtml(abs)}</span>
      <span class="file-view-size dim"></span>
      <span class="spacer"></span>
      <span class="file-view-actions"></span>
    </div>
    <div class="file-view-body">${loaderMarkup("Opening the file…")}</div>`;
  const body = el.querySelector(".file-view-body");
  const actions = el.querySelector(".file-view-actions");
  const key = `view:file:${abs}`;
  // An icon, and a label when there is one; `on` marks a toggle that is set.
  const btn = (icon, label, title, fn, on = false) => {
    const b = document.createElement("button");
    b.className = "mini-btn" + (on ? " on" : "");
    b.innerHTML = `${svgIcon(icon, 12)}${label ? `<span>${escapeHtml(label)}</span>` : ""}`;
    b.title = title;
    b.onclick = fn;
    actions.appendChild(b);
    return b;
  };
  const entry = state.open.get(key);
  // Unsaved edits live on the tab, so a rebuild of it returns to the editor.
  if (entry && entry.edit) {
    if (opts.line) entry.edit.start = entry.edit.end = gotoOffset(entry.edit.text, String(opts.line));
    renderFileEditor(el, abs, entry);
    return;
  }
  let p;
  try {
    p = await invoke("explorer_read", { root: dir, rel: name });
  } catch (e) {
    body.innerHTML = `<p class="hint">${escapeHtml(String(e))}</p>`;
    btn("reload", "Reload", "Read the file again", () => renderFilePreview(el, abs));
    return;
  }
  el.querySelector(".file-view-size").textContent = formatSize(p.size);
  const blocked = editBlocker(p);
  if (opts.edit && entry) {
    if (!blocked) {
      const text = toEditorText(p.text);
      const at = opts.line ? gotoOffset(text, String(opts.line)) : 0;
      entry.edit = {
        text,
        base: text,
        stamp: p.stamp,
        eol: eolOf(p.text || ""),
        indent: detectIndent(text),
        history: createHistory({ text, start: at, end: at }),
        start: at,
        end: at,
        saving: false,
      };
      entry.transient = false;
      renderFileEditor(el, abs, entry);
      return;
    }
    flashToast(`Can't edit ${name} here: ${blocked}`);
  }
  const showSource = opts.source ?? false;
  const isText = p.kind === "text" || (p.kind === "markdown" && showSource);
  if (p.kind === "markdown") {
    btn(showSource ? "eye" : "file-code", showSource ? "Rendered" : "Source", "Switch between rendered and source", () =>
      renderFilePreview(el, abs, { source: !showSource })
    );
  }
  if (entry && entry.transient) {
    const keep = btn("pin", "Keep", "Keep this tab open — the next file you click opens beside it", () => {
      entry.transient = false;
      keep.remove();
    });
  }
  if (isText) {
    btn("annotate", "Annotate", "Who last changed each line (git blame)", () =>
      renderFilePreview(el, abs, { ...opts, blame: !opts.blame }), !!opts.blame
    );
  }
  btn("history", "", "Show history — the commits that touched this file", () => openFileHistory(dir, name));
  btn("diff", "", "Show changes in this file", () => openDiffViewer({ title: name, dir, paths: [name] }));
  btn("at", "", "Mention in the session — types @path (⌥↵ in Files)", () => mentionInSession(abs));
  if (!blocked && entry) {
    btn("pencil", "Edit", "Edit this file here, with syntax colours (⌘S saves)", () =>
      renderFilePreview(el, abs, { edit: true })
    );
  }
  btn("external-link", "", "Open in an external editor", (ev) => openScratchInEditor({ title: name, path: abs }, ev.clientX, ev.clientY));
  btn("copy", "", "Copy the absolute path", () => copyText(abs, "absolute path"));
  btn("reload", "", "Reload from disk", () => renderFilePreview(el, abs, opts));

  if (p.kind === "image") {
    body.innerHTML = `<div class="file-image"><img alt="${escapeHtml(name)}" src="data:${p.mime};base64,${p.base64}" /></div>`;
    return;
  }
  if (p.kind === "binary" || p.kind === "too-large") {
    body.innerHTML = `<p class="hint">${
      p.kind === "binary" ? "Binary file" : `Too large to preview (${formatSize(p.size)})`
    } — open it in an editor instead.</p>`;
    return;
  }
  if (p.kind === "markdown" && !showSource) {
    const md = document.createElement("div");
    md.className = "wf-md file-md";
    renderMarkdown(md, p.text);
    body.innerHTML = "";
    body.appendChild(md);
    renderMermaidIn(md);
    return;
  }
  const text = p.text || "";
  const lines = text.split("\n");
  if (lines.length > 1 && lines[lines.length - 1] === "") lines.pop();
  const code = document.createElement("code");
  code.textContent = lines.join("\n");
  body.innerHTML = `<div class="file-code"><pre class="file-gutter">${lines
    .map((_, i) => i + 1)
    .join("\n")}</pre><pre class="file-text"></pre></div>`;
  body.querySelector(".file-text").appendChild(code);
  if (opts.blame) renderBlameGutter(body.querySelector(".file-code"), abs);
  const lang = hljsLanguage(abs);
  if (lang && text.length <= HIGHLIGHT_MAX_CHARS && (await ensureHighlight()) && code.isConnected) {
    try {
      code.innerHTML = hljs.highlight(code.textContent, { language: lang, ignoreIllegals: true }).value;
      code.classList.add("hljs");
    } catch (e) {
      dlog(`highlight failed for ${abs}: ${e}`);
    }
  }
}

/// Save a file tab's edits. A file that changed on disk since it was loaded
/// is never replaced silently: the choice is overwrite, or reload and lose
/// the edits. Resolves true once the text is on disk.
async function saveFileEdit(abs, entry, force = false) {
  const ed = entry.edit;
  if (!ed || ed.saving) return false;
  const dir = abs.slice(0, abs.lastIndexOf("/")) || "/";
  const name = abs.split("/").pop();
  const text = ed.text;
  ed.saving = true;
  if (ed.repaint) ed.repaint();
  let failure = null;
  try {
    const out = await invoke("explorer_write", {
      root: dir,
      rel: name,
      text: toFileText(text, ed.eol),
      expected: force ? null : ed.stamp,
    });
    ed.stamp = out.stamp;
    ed.base = text;
  } catch (e) {
    failure = saveFailure(e);
  }
  ed.saving = false;
  if (ed.repaint) ed.repaint();
  if (!failure) return true;
  if (failure.kind !== "changed") {
    uiAlert(`Could not save ${name}: ${failure.message}`);
    return false;
  }
  const pick = await uiChoice({
    message: `${name} is not the file you opened`,
    detail: `${failure.message}. Overwrite it with your version, or reload it and lose your edits.`,
    choices: [
      { label: "Overwrite", value: "overwrite" },
      { label: "Reload from disk", value: "reload" },
    ],
  });
  if (pick === "overwrite") return saveFileEdit(abs, entry, true);
  if (pick === "reload" && entry.edit === ed) {
    entry.edit = null;
    renderFilePreview(entry.el, abs, { edit: true });
  }
  return false;
}

/// Before a file tab closes or leaves edit mode: unsaved edits are saved or
/// dropped, by choice. Resolves false when the tab should stay as it is.
async function settleFileEdits(key) {
  const entry = state.open.get(key);
  const ed = entry && entry.edit;
  if (!ed || ed.text === ed.base) return true;
  const abs = key.slice("view:file:".length);
  const pick = await uiChoice({
    message: `Save your changes to ${abs.split("/").pop()}?`,
    detail: "Unsaved edits are lost when the tab closes.",
    choices: [
      { label: "Save", value: "save", primary: true },
      { label: "Discard", value: "discard" },
    ],
  });
  if (pick === "discard") return true;
  return pick === "save" ? saveFileEdit(abs, entry) : false;
}

/// The preview tab in edit mode: a transparent textarea over the highlighted
/// code, so the colours are the preview's. Keys and undo are decided in
/// file-edit.js; the session (`entry.edit`) outlives a rebuild of the tab.
function renderFileEditor(el, abs, entry) {
  const ed = entry.edit;
  const name = abs.split("/").pop();
  const key = `view:file:${abs}`;
  const body = el.querySelector(".file-view-body");
  const actions = el.querySelector(".file-view-actions");
  const status = el.querySelector(".file-view-size");
  actions.innerHTML = "";
  body.innerHTML = "";

  const wrap = document.createElement("div");
  wrap.className = "file-code editing";
  const gutter = document.createElement("pre");
  gutter.className = "file-gutter";
  const holder = document.createElement("div");
  holder.className = "file-edit";
  const pre = document.createElement("pre");
  pre.className = "file-text";
  const code = document.createElement("code");
  pre.appendChild(code);
  const ta = document.createElement("textarea");
  ta.className = "file-edit-input";
  ta.spellcheck = false;
  ta.wrap = "off";
  for (const a of ["autocapitalize", "autocomplete", "autocorrect"]) ta.setAttribute(a, "off");
  ta.setAttribute("aria-label", `Edit ${name}`);
  ta.value = ed.text;
  // Find marks sit between the coloured text and the transparent textarea.
  const marks = document.createElement("div");
  marks.className = "file-find-layer";
  holder.append(pre, marks, ta);
  wrap.append(gutter, holder);
  body.appendChild(wrap);

  // The find bar (⌘F): a row between the toolbar and the code.
  const findBar = document.createElement("div");
  findBar.className = "file-find";
  findBar.hidden = true;
  const findInput = document.createElement("input");
  findInput.className = "file-find-input";
  findInput.type = "text";
  findInput.spellcheck = false;
  findInput.placeholder = "Find";
  findInput.setAttribute("aria-label", `Find in ${name}`);
  const findCount = document.createElement("span");
  findCount.className = "file-find-count dim";
  findBar.append(findInput, findCount);
  const findBtn = (icon, title, fn) => {
    const b = document.createElement("button");
    b.className = "mini-btn";
    b.innerHTML = svgIcon(icon, 12);
    b.title = title;
    b.onclick = fn;
    findBar.appendChild(b);
  };
  el.insertBefore(findBar, body);

  const mk = (icon, label, title, fn) => {
    const b = document.createElement("button");
    b.className = "mini-btn";
    b.innerHTML = `${svgIcon(icon, 12)}<span>${escapeHtml(label)}</span>`;
    b.title = title;
    b.onclick = fn;
    actions.appendChild(b);
    return b;
  };
  const saveBtn = mk("check", "Save", "Save to disk (⌘S)", () => saveFileEdit(abs, entry));
  mk("eye", "Done", "Leave the editor — unsaved changes ask first", async () => {
    if (!(await settleFileEdits(key)) || entry.edit !== ed) return;
    entry.edit = null;
    entry.dirty = false;
    renderTabs();
    renderFilePreview(el, abs);
  });

  const lang = hljsLanguage(abs);
  let colours = false;
  let lines = 0;
  let timer = null;
  const colour = () => {
    if (!colours || entry.edit !== ed) return;
    const text = ta.value;
    try {
      code.innerHTML =
        hljs.highlight(text, { language: lang, ignoreIllegals: true }).value +
        (text.endsWith("\n") || !text ? " " : "");
      code.classList.add("hljs");
    } catch (e) {
      dlog(`highlight failed for ${abs}: ${e}`);
    }
  };
  const paint = () => {
    if (entry.edit !== ed) return;
    const text = ta.value;
    const n = lineCount(text);
    if (n !== lines) {
      lines = n;
      gutter.textContent = Array.from({ length: n }, (_, i) => i + 1).join("\n");
    }
    clearTimeout(timer);
    if (colours && text.length <= EDIT_SYNC_HIGHLIGHT_MAX) colour();
    else {
      // A trailing newline needs something after it to get a line box.
      code.textContent = text + (text.endsWith("\n") || !text ? " " : "");
      if (colours && text.length <= HIGHLIGHT_MAX_CHARS) timer = setTimeout(colour, 200);
    }
    const dirty = text !== ed.base;
    status.textContent = editStatus({ dirty, saving: ed.saving });
    saveBtn.disabled = !dirty || ed.saving;
    if (!!entry.dirty !== dirty) {
      entry.dirty = dirty;
      renderTabs();
    }
  };
  ed.repaint = paint;

  // The pane scrolls, not the textarea, so the caret is kept in view by hand.
  let metrics = null;
  const measure = () => {
    if (!metrics) {
      metrics = { lh: 18, cw: 7.2 };
      try {
        const probe = document.createElement("span");
        probe.textContent = "0".repeat(40);
        pre.appendChild(probe);
        const cw = probe.getBoundingClientRect().width / 40;
        probe.remove();
        // The line box, not the glyph box: a span is shorter than its line.
        const lh = parseFloat(getComputedStyle(pre).lineHeight);
        if (cw > 0 && lh > 0) metrics = { lh, cw };
      } catch (_) {}
    }
    return metrics;
  };
  const reveal = () => {
    measure();
    const { line, col } = caretPosition(ta.value, ta.selectionEnd);
    const top = 8 + line * metrics.lh;
    const left = 16 + col * metrics.cw;
    const gutterW = gutter.offsetWidth || 0;
    if (top < body.scrollTop) body.scrollTop = Math.max(0, top - metrics.lh);
    else if (top + 2 * metrics.lh > body.scrollTop + body.clientHeight)
      body.scrollTop = top + 2 * metrics.lh - body.clientHeight;
    const room = body.clientWidth - gutterW;
    if (left < body.scrollLeft + 16) body.scrollLeft = Math.max(0, left - 4 * metrics.cw);
    else if (left + 2 * metrics.cw > body.scrollLeft + room)
      body.scrollLeft = left + 4 * metrics.cw - room;
  };

  const current = () => ({ text: ta.value, start: ta.selectionStart, end: ta.selectionEnd });
  const sync = () => {
    ed.text = ta.value;
    ed.start = ta.selectionStart;
    ed.end = ta.selectionEnd;
    paint();
    reveal();
    // Matches move with the text (defined below; only called from events).
    if (ed.find.open) drawMarks();
  };
  const show = (edit) => {
    ta.value = edit.text;
    ta.setSelectionRange(edit.start, edit.end);
    sync();
  };
  const apply = (edit, kind) => {
    ed.history.record(edit, kind);
    show(edit);
  };
  // Remember where the caret was, so an undo puts it back there.
  const noteSelection = () => {
    ed.history.record(current());
    ed.start = ta.selectionStart;
    ed.end = ta.selectionEnd;
  };

  ta.addEventListener("input", (e) => {
    const typing = e.inputType === "insertText" || e.inputType === "deleteContentBackward";
    ed.history.record(current(), typing ? "type" : "edit");
    sync();
  });
  ta.addEventListener("keyup", () => {
    noteSelection();
    reveal();
  });
  ta.addEventListener("mouseup", noteSelection);
  // Its box is the content's size; any scroll of its own would misalign it.
  ta.addEventListener("scroll", () => {
    ta.scrollTop = 0;
    ta.scrollLeft = 0;
  });
  // ── Find (⌘F, ⌘G / ⇧⌘G) and go to line (⌘L).
  ed.find = ed.find || { open: false, query: "" };
  let found = [];
  let hit = -1;
  const drawMarks = () => {
    marks.replaceChildren();
    if (!ed.find.open) return;
    found = findMatches(ta.value, ed.find.query);
    if (hit >= found.length) hit = -1;
    findCount.textContent = ed.find.query ? matchLabel(found, hit) : "";
    findBar.classList.toggle("none", !!ed.find.query && !found.length);
    const { lh, cw } = measure();
    const len = ed.find.query.length;
    for (const [i, at] of found.entries()) {
      const { line, col } = caretPosition(ta.value, at);
      const box = document.createElement("div");
      box.className = "file-find-hit" + (i === hit ? " current" : "");
      box.style.top = `${8 + line * lh}px`;
      box.style.left = `${16 + col * cw}px`;
      box.style.width = `${Math.max(1, columnAt(ta.value, at + len) - col) * cw}px`;
      box.style.height = `${lh}px`;
      marks.appendChild(box);
    }
  };
  const goMatch = (dir) => {
    drawMarks();
    if (!found.length) return;
    hit = nextMatch(found, dir > 0 ? ta.selectionEnd : ta.selectionStart, dir);
    ta.setSelectionRange(found[hit], found[hit] + ed.find.query.length);
    noteSelection();
    reveal();
    drawMarks();
  };
  const openFind = () => {
    const sel = ta.value.slice(ta.selectionStart, ta.selectionEnd);
    if (sel && !sel.includes("\n")) ed.find.query = sel;
    ed.find.open = true;
    findBar.hidden = false;
    findInput.value = ed.find.query;
    findInput.focus();
    findInput.select();
    hit = -1;
    drawMarks();
  };
  const closeFind = () => {
    ed.find.open = false;
    findBar.hidden = true;
    drawMarks();
    ta.focus({ preventScroll: true });
  };
  const gotoLine = async () => {
    const { line } = caretPosition(ta.value, ta.selectionStart);
    const ans = await uiPrompt("Go to line (line or line:column)", String(line + 1));
    const at = ans === null ? null : gotoOffset(ta.value, ans);
    ta.focus({ preventScroll: true });
    if (at === null) return;
    ta.setSelectionRange(at, at);
    noteSelection();
    reveal();
  };
  findBtn("arrow-up", "Previous match (⇧⌘G, ⇧↵)", () => goMatch(-1));
  findBtn("arrow-down", "Next match (⌘G, ↵)", () => goMatch(1));
  findBtn("x", "Close (Esc)", closeFind);
  findInput.addEventListener("input", () => {
    ed.find.query = findInput.value;
    hit = -1;
    // As you type, the nearest match from where the search started.
    goMatch(1);
    if (!found.length) drawMarks();
  });
  findInput.addEventListener("keydown", (e) => {
    const mod = (e.metaKey || e.ctrlKey) && !e.altKey;
    const k = (e.key || "").toLowerCase();
    if (e.key === "Enter") goMatch(e.shiftKey ? -1 : 1);
    else if (e.key === "Escape") closeFind();
    else if (mod && k === "g") goMatch(e.shiftKey ? -1 : 1);
    else if (mod && k === "f") findInput.select();
    else if (mod && k === "s") saveFileEdit(abs, entry);
    else return;
    e.preventDefault();
    e.stopPropagation();
  });
  if (ed.find.open) {
    findBar.hidden = false;
    findInput.value = ed.find.query;
  }

  ta.addEventListener("keydown", (e) => {
    const mod = (e.metaKey || e.ctrlKey) && !e.altKey;
    const k = (e.key || "").toLowerCase();
    let edit = null;
    if (mod && k === "f") openFind();
    else if (mod && k === "g") goMatch(e.shiftKey ? -1 : 1);
    else if (mod && k === "l") gotoLine();
    else if (e.key === "Escape" && ed.find.open) closeFind();
    else if (mod && k === "s") saveFileEdit(abs, entry);
    else if (mod && k === "z") {
      const back = e.shiftKey ? ed.history.redo() : ed.history.undo();
      if (back) show(back);
    } else if (e.key === "Tab" && !mod && !e.altKey) edit = tabKey(current(), ed.indent, e.shiftKey);
    else if (e.key === "Enter" && !mod && !e.altKey && !e.shiftKey && !e.isComposing)
      edit = enterKey(current(), ed.indent);
    else return;
    e.preventDefault();
    e.stopPropagation();
    if (edit) apply(edit, e.key === "Enter" ? "type" : "edit");
  });

  paint();
  // Focusing a textarea as tall as the file would scroll the pane to it.
  ta.focus({ preventScroll: true });
  ta.setSelectionRange(ed.start, ed.end);
  reveal();
  if (ed.find.open) drawMarks();
  if (lang) {
    ensureHighlight().then((ok) => {
      colours = ok;
      paint();
    });
  }
}
