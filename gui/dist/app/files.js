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
// explorer_* commands. Behaviour: docs/gui.md → Files.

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
  mode: "files", // what the filter box does: find a file, or "search" in files
  // `note` titles a result the box did not ask for (definitions, uses).
  search: { query: "", caseSensitive: false, wholeWord: false, result: null, busy: false, note: null, seq: 0 },
};
const FILES_POLL_MS = 4000;
const FILES_FIND_LIMIT = 200;
const FILES_SEARCH_DELAY_MS = 220;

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
  filesPanel.query = "";
  filesPanel.search.result = null;
  filesPanel.search.seq++;
  const searching = filesPanel.mode === "search";
  $("files-filter").value = searching ? filesPanel.search.query : "";
  $("files-list").scrollTop = 0;
  renderFilesPanel();
  refreshFiles();
  // The same question, asked of the new folder.
  if (searching && !filesPanel.search.note) runFilesSearch();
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
  // A search is not re-run by the poll: it reads every file.
  if (filesPanel.mode === "search") return;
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

/// What the filter box does: "files" finds a file by name, "search" looks
/// inside them. `query` (search only) fills the box and runs.
function setFilesMode(mode, query) {
  const searching = mode === "search";
  filesPanel.mode = searching ? "search" : "files";
  filesPanel.selected = null;
  const box = $("files-filter");
  if (searching) {
    if (query != null) {
      filesPanel.search.query = query;
      filesPanel.search.note = null;
    }
    box.value = filesPanel.search.query;
  } else {
    box.value = filesPanel.query;
  }
  renderFilesPanel();
  if (searching && (query != null || !filesPanel.search.result)) runFilesSearch();
}

/// ⌘P and ⇧⌘F: the panel open in that mode, the box focused. A search
/// starts from the text selected in the focused editor.
function focusFilesFilter(mode) {
  if (!filesPanel.open) toggleFilesPanel(true);
  const el = document.activeElement;
  const picked =
    mode === "search" && el && el.classList && el.classList.contains("file-edit-input")
      ? el.value.slice(el.selectionStart, el.selectionEnd)
      : "";
  if (mode !== filesPanel.mode || picked) setFilesMode(mode, picked && !picked.includes("\n") ? picked : undefined);
  $("files-filter").focus();
  $("files-filter").select();
}

/// Search the text of the files under the root for the box's query.
async function runFilesSearch() {
  const root = filesPanel.root;
  const search = filesPanel.search;
  const seq = ++search.seq;
  if (!root || search.query.trim().length < SEARCH_MIN_CHARS) {
    search.result = null;
    search.busy = false;
    renderFilesPanel();
    return;
  }
  search.busy = true;
  renderFilesPanel();
  let result = null;
  try {
    result = await invoke("explorer_search", searchArgs(root, search));
  } catch (e) {
    dlog(`explorer_search failed: ${e}`);
  }
  if (seq !== search.seq || root !== filesPanel.root) return;
  search.busy = false;
  // A search a newer one stopped says nothing about the folder.
  if (!result || result.stopped) result = { hits: [], files: 0, capped: false, partial: false };
  search.result = result;
  if (!result.hits.some((h) => hitKey(h) === filesPanel.selected)) {
    filesPanel.selected = result.hits[0] ? hitKey(result.hits[0]) : null;
  }
  renderFilesPanel();
}

/// Open a search hit in the editor, its match selected.
function openSearchHit(hit, keep) {
  openFilePreview(joinPath(filesPanel.root, hit.rel), { line: hit.line, col: hit.col, len: hit.len, keep });
}

/// A row's identity in the list: a search row's own id, else its path.
function fileRowId(row) {
  return row.id ?? row.rel;
}

let filesFindTimer = null;
function onFilesFilterInput() {
  clearTimeout(filesFindTimer);
  if (filesPanel.mode === "search") {
    filesPanel.search.query = $("files-filter").value;
    filesPanel.search.note = null;
    filesFindTimer = setTimeout(runFilesSearch, FILES_SEARCH_DELAY_MS);
    return;
  }
  filesPanel.query = $("files-filter").value.trim();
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
  if (filesPanel.mode === "search") {
    return searchRows(filesPanel.search.result ? filesPanel.search.result.hits : []);
  }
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
  const searching = filesPanel.mode === "search";
  $("files-filter").placeholder = searching ? "Search in files…  (⇧⌘F)" : "Find a file…  (⌘P)";
  $("files-search-btn").classList.toggle("on", searching);
  $("files-case-btn").classList.toggle("hidden", !searching);
  $("files-word-btn").classList.toggle("hidden", !searching);
  $("files-case-btn").classList.toggle("on", filesPanel.search.caseSensitive);
  $("files-word-btn").classList.toggle("on", filesPanel.search.wholeWord);
  const note = $("files-search-note");
  note.classList.toggle("hidden", !searching || !root);
  note.textContent = searching ? searchSummary(filesPanel.search) : "";

  const list = $("files-list");
  const scroll = list.scrollTop;
  list.innerHTML = "";
  if (!root) {
    list.innerHTML = "<p class='hint files-empty'>Focus a session, or pick a folder with 📁.</p>";
    return;
  }
  if (searching) {
    for (const row of visibleFileRows()) list.appendChild(buildSearchRow(row));
    list.scrollTop = scroll;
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

/// A row of a search result: a file's header, or one matching line.
function buildSearchRow(row) {
  const item = document.createElement("div");
  item.dataset.rel = row.id;
  const selected = row.id === filesPanel.selected ? " selected" : "";
  if (row.header) {
    const kind = fileKind(row.name);
    const dir = row.rel.includes("/") ? row.rel.slice(0, row.rel.lastIndexOf("/")) : "";
    item.className = `list-item note-item file-item search-file${selected}`;
    item.innerHTML =
      `<span class="file-icon fk-${kind.tone}">${svgIcon(kind.icon, 14)}</span>` +
      `<span class="list-name">${escapeHtml(row.name)}${dir ? ` <span class="file-dir">${escapeHtml(dir)}</span>` : ""}</span>` +
      `<span class="search-count">${row.count}</span>`;
    item.title = row.rel;
    item.onclick = () => {
      filesPanel.selected = row.id;
      openFilePreview(joinPath(filesPanel.root, row.rel));
      renderFilesPanel();
    };
    return item;
  }
  item.className = `list-item file-item search-hit${selected}`;
  item.innerHTML = `<span class="search-line">${row.hit.line}</span><span class="search-text">${hitMarkup(row.hit)}</span>`;
  item.title = `${row.rel}:${row.hit.line}`;
  item.onclick = () => {
    filesPanel.selected = row.id;
    openSearchHit(row.hit, false);
    renderFilesPanel();
  };
  item.ondblclick = () => openSearchHit(row.hit, true);
  return item;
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
  const i = rows.findIndex((r) => fileRowId(r) === filesPanel.selected);
  const next = rows[Math.max(0, Math.min(rows.length - 1, i < 0 ? 0 : i + delta))];
  filesPanel.selected = fileRowId(next);
  renderFilesPanel();
  $("files-list")
    .querySelector(`.file-item.selected`)
    ?.scrollIntoView({ block: "nearest" });
}

/// Arrow keys / Enter in the filter box and on the tree: ↑↓ move, → / ← open
/// and close a folder, Enter opens (⌥Enter mentions it in the session). Esc
/// clears the box, then leaves the search.
function onFilesKey(e) {
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    moveFilesSelection(e.key === "ArrowDown" ? 1 : -1);
    return;
  }
  const row = visibleFileRows().find((r) => fileRowId(r) === filesPanel.selected);
  if (e.key === "Escape") {
    if ($("files-filter").value) {
      $("files-filter").value = "";
      onFilesFilterInput();
    } else if (filesPanel.mode === "search") {
      setFilesMode("files");
    } else {
      document.activeElement?.blur();
    }
    e.stopPropagation();
    return;
  }
  if (filesPanel.mode === "search") {
    // Enter with nothing listed yet runs the search now.
    if (e.key !== "Enter") return;
    e.preventDefault();
    if (!row) {
      clearTimeout(filesFindTimer);
      runFilesSearch();
    } else if (e.altKey) mentionInSession(joinPath(filesPanel.root, row.rel));
    else if (row.hit) openSearchHit(row.hit, true);
    else openFilePreview(joinPath(filesPanel.root, row.rel), { keep: true });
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
  $("files-search-btn").innerHTML = svgIcon("search", 12);
  $("files-search-btn").onclick = () => focusFilesFilter(filesPanel.mode === "search" ? "files" : "search");
  for (const [id, flag] of [["files-case-btn", "caseSensitive"], ["files-word-btn", "wholeWord"]]) {
    $(id).onclick = () => {
      filesPanel.search[flag] = !filesPanel.search[flag];
      filesPanel.search.note = null;
      runFilesSearch();
    };
  }
  $("files-filter").addEventListener("input", onFilesFilterInput);
  $("files-filter").addEventListener("keydown", onFilesKey);
  $("files-list").addEventListener("keydown", onFilesKey);
  // Polled rather than watched: a checkout's build output would flood a
  // recursive watcher, and the panel only needs to be fresh while visible.
  setInterval(() => {
    if (document.hidden) return;
    if (filesPanel.open && filesPanel.root) refreshFiles();
    refreshCleanEditors();
  }, FILES_POLL_MS);
  window.addEventListener("focus", () => {
    if (filesPanel.open && filesPanel.root) refreshFiles();
  });
}

// ── File preview tabs ───────────────────────────────────────────
// A file's tab: text opens in the editor, Markdown rendered, images shown.
// Behaviour: docs/gui.md → Files.

/// Open `abs` in a file tab. File tabs share one pane beside the session: a
/// click replaces the previous one unless that one was kept (double-click,
/// Enter, the tab's Keep button, or an edit), the VS Code preview
/// convention. `opts` may name a place: `line` (+ `col`, `len`) or `offset`.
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
  const { keep, ...view } = opts;
  openViewTab(key, `▤ ${name}`, (el) => renderFilePreview(el, abs, view));
  const entry = state.open.get(key);
  entry.transient = keep || opts.edit ? false : entry.transient ?? true;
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

/// The toolbar buttons every file view shares. `add(icon, label, title, fn)`
/// makes one.
function fileCommonActions(add, abs) {
  const dir = abs.slice(0, abs.lastIndexOf("/")) || "/";
  const name = abs.split("/").pop();
  add("history", "", "Show history — the commits that touched this file", () => openFileHistory(dir, name));
  add("diff", "", "Show changes in this file", () => openDiffViewer({ title: name, dir, paths: [name] }));
  add("at", "", "Mention in the session — types @path (⌥↵ in Files)", () => mentionInSession(abs));
  add("external-link", "", "Open in an external editor", (ev) =>
    openScratchInEditor({ title: name, path: abs }, ev.clientX, ev.clientY)
  );
  add("copy", "", "Copy the absolute path", () => copyText(abs, "absolute path"));
}

/// Build a file tab. Text that can be edited opens in the editor; the
/// read-only view is for Markdown as rendered, Annotate (`opts.blame`),
/// images and what cannot be edited here. `opts.source` is Markdown as text.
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
  let kept = null;
  if (entry && entry.edit) {
    const ed = entry.edit;
    // Unsaved edits live on the tab, so a rebuild of it returns to them.
    if (ed.text !== ed.base) {
      const at = caretFor(ed.text, opts);
      if (at) Object.assign(ed, at);
      renderFileEditor(el, abs, entry);
      return;
    }
    // A clean editor is rebuilt from disk, the caret where it was.
    kept = { start: ed.start, end: ed.end, find: ed.find, source: ed.kind === "markdown" };
    entry.edit = null;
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
  const showSource = opts.source ?? opts.edit ?? (kept ? kept.source : false);
  const asText = p.kind === "text" || (p.kind === "markdown" && showSource);
  if (asText && !blocked && !opts.blame && entry) {
    const text = toEditorText(p.text);
    const at = caretFor(text, opts) || (kept && caretFor(text, { offset: kept.start, len: kept.end - kept.start })) || { start: 0, end: 0 };
    entry.edit = {
      text,
      base: text,
      stamp: p.stamp,
      kind: p.kind,
      eol: eolOf(p.text || ""),
      indent: detectIndent(text),
      history: createHistory({ text, ...at }),
      ...at,
      find: kept ? kept.find : null,
      saving: false,
    };
    renderFileEditor(el, abs, entry);
    return;
  }
  if (opts.edit && blocked) flashToast(`Can't edit ${name} here: ${blocked}`);
  if (p.kind === "markdown") {
    if (blocked) {
      btn(showSource ? "eye" : "file-code", showSource ? "Rendered" : "Source", "Switch between rendered and source", () =>
        renderFilePreview(el, abs, { source: !showSource })
      );
    } else {
      btn(showSource ? "eye" : "pencil", showSource ? "Rendered" : "Edit", "Switch between the rendered page and its text", () =>
        renderFilePreview(el, abs, { source: !showSource })
      );
    }
  }
  if (entry && entry.transient) {
    const keep = btn("pin", "Keep", "Keep this tab open — the next file you click opens beside it", () => {
      entry.transient = false;
      keep.remove();
    });
  }
  if (asText) {
    btn("annotate", "Annotate", "Who last changed each line (git blame)", () =>
      renderFilePreview(el, abs, { source: showSource, blame: !opts.blame }), !!opts.blame
    );
  }
  fileCommonActions(btn, abs);
  btn("reload", "", "Reload from disk", () => renderFilePreview(el, abs, opts));

  if (p.kind === "image") {
    body.innerHTML = `<div class="file-image"><img alt="${escapeHtml(name)}" src="data:${p.mime};base64,${p.base64}" /></div>`;
    return;
  }
  if (p.kind === "binary" || p.kind === "too-large") {
    body.innerHTML = `<p class="hint">${
      p.kind === "binary" ? "Binary file" : `Too large to open here (${formatSize(p.size)})`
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
    renderFilePreview(entry.el, abs, { source: true });
  }
  return false;
}

/// Before a file tab closes or leaves the editor: unsaved edits are saved or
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

// Where go-to-definition left from, newest last (⌃- goes back).
let fileJumps = [];

/// Back to where the last jump left from. False when there is nowhere.
function fileJumpBack() {
  const place = fileJumps[fileJumps.length - 1];
  if (!place) return false;
  fileJumps = fileJumps.slice(0, -1);
  openFilePreview(place.abs, { offset: place.start, len: place.end - place.start });
  return true;
}

/// Go to where `word` (`wordAt`'s answer in the editor `ed` of `abs`) is
/// declared: one declaration is a jump, several are listed in Files, and a
/// click on the declaration itself lists its uses. Found by searching the
/// files, not by a language server.
async function goToDefinition(abs, word, ed) {
  const scope = definitionScope(filesPanel.root, abs);
  const here = { rel: scope.rel, line: caretPosition(ed.text, word.start).line + 1 };
  let result;
  try {
    result = await invoke("explorer_search", {
      root: scope.root,
      query: word.word,
      caseSensitive: true,
      wholeWord: true,
      definition: true,
      from: scope.rel,
      limit: SEARCH_LIMIT,
    });
  } catch (e) {
    flashToast(`Go to definition failed: ${e}`);
    return;
  }
  if (!result || result.stopped) return;
  const plan = definitionPlan(word.word, result, here);
  if (plan.kind === "none") {
    flashToast(`No definition of ${word.word} found`);
    return;
  }
  fileJumps = pushJump(fileJumps, { abs, start: ed.start, end: ed.end });
  if (plan.kind === "jump") {
    const { rel, line, col, len } = plan.hit;
    openFilePreview(joinPath(scope.root, rel), { line, col, len });
    return;
  }
  // Several places: they are listed where a search lists its results.
  if (!filesPanel.open) toggleFilesPanel(true);
  if (scope.root !== filesPanel.root) {
    filesPanel.pinned = true;
    setFilesRoot(scope.root);
  }
  const search = filesPanel.search;
  Object.assign(search, { query: word.word, caseSensitive: true, wholeWord: true, note: plan.note });
  filesPanel.mode = "search";
  filesPanel.selected = null;
  $("files-filter").value = word.word;
  if (plan.result) {
    search.seq++;
    search.busy = false;
    search.result = plan.result;
    renderFilesPanel();
  } else {
    runFilesSearch();
  }
}

/// Editors showing a file with no unsaved edit follow the disk: an agent
/// writes the same files. Called from the Files poll.
function refreshCleanEditors() {
  const shown = new Set(ws().panes);
  for (const [key, entry] of state.open) {
    if (key.startsWith("view:file:") && shown.has(key) && entry.edit && entry.edit.reload) entry.edit.reload();
  }
}

/// A file tab's editor: a transparent textarea over the highlighted code, so
/// the colours are highlight.js's. Keys and undo are decided in file-edit.js;
/// the session (`entry.edit`) outlives a rebuild of the tab.
function renderFileEditor(el, abs, entry) {
  const ed = entry.edit;
  const dir = abs.slice(0, abs.lastIndexOf("/")) || "/";
  const name = abs.split("/").pop();
  const key = `view:file:${abs}`;
  const body = el.querySelector(".file-view-body");
  const actions = el.querySelector(".file-view-actions");
  const status = el.querySelector(".file-view-size");
  const isMac = navigator.platform.startsWith("Mac");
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
  // Under the text: the caret's line and the bracket pair next to it.
  const caretLayer = document.createElement("div");
  caretLayer.className = "file-caret-layer";
  const lineMark = document.createElement("div");
  lineMark.className = "file-line-cur";
  caretLayer.appendChild(lineMark);
  // Find marks sit between the coloured text and the transparent textarea.
  const marks = document.createElement("div");
  marks.className = "file-find-layer";
  holder.append(caretLayer, pre, marks, ta);
  wrap.append(gutter, holder);
  body.appendChild(wrap);

  // The find bar (⌘F): a row between the toolbar and the code.
  const findBar = document.createElement("div");
  findBar.className = "file-find";
  findBar.hidden = true;
  const field = (placeholder, label) => {
    const input = document.createElement("input");
    input.className = "file-find-input";
    input.type = "text";
    input.spellcheck = false;
    input.placeholder = placeholder;
    input.setAttribute("aria-label", label);
    return input;
  };
  const findInput = field("Find", `Find in ${name}`);
  const findCount = document.createElement("span");
  findCount.className = "file-find-count dim";
  findBar.append(findInput, findCount);
  const findBtn = (icon, label, title, fn) => {
    const b = document.createElement("button");
    b.className = "mini-btn";
    b.innerHTML = icon ? svgIcon(icon, 12) : `<span>${escapeHtml(label)}</span>`;
    b.title = title;
    b.onclick = fn;
    findBar.appendChild(b);
    return b;
  };
  for (const old of el.querySelectorAll(".file-find, .file-view-foot")) old.remove();
  el.insertBefore(findBar, body);

  // The footer: caret position, selection, indentation, line endings.
  const foot = document.createElement("div");
  foot.className = "file-view-foot";
  el.appendChild(foot);

  const mk = (icon, label, title, fn) => {
    const b = document.createElement("button");
    b.className = "mini-btn";
    b.innerHTML = `${svgIcon(icon, 12)}${label ? `<span>${escapeHtml(label)}</span>` : ""}`;
    b.title = title;
    b.onclick = fn;
    actions.appendChild(b);
    return b;
  };
  /// Leave the editor for another view of the file; unsaved edits ask first.
  const leave = async (opts) => {
    if (!(await settleFileEdits(key)) || entry.edit !== ed) return;
    entry.edit = null;
    entry.dirty = false;
    renderTabs();
    renderFilePreview(el, abs, opts);
  };
  const markdown = ed.kind === "markdown";
  const backBtn = mk("arrow-left", "", "Back to where you jumped from (⌃-)", () => fileJumpBack());
  const saveBtn = mk("check", "Save", "Save to disk (⌘S)", () => saveFileEdit(abs, entry));
  if (markdown) mk("eye", "Rendered", "The rendered page — unsaved changes ask first", () => leave({ source: false }));
  if (entry.transient) {
    const keep = mk("pin", "Keep", "Keep this tab open — the next file you click opens beside it", () => {
      entry.transient = false;
      keep.remove();
      renderTabs();
    });
    ed.keepBtn = keep;
  }
  mk("annotate", "", "Annotate — who last changed each line (git blame)", () => leave({ source: markdown, blame: true }));
  fileCommonActions(mk, abs);
  mk("reload", "", "Reload from disk — unsaved changes ask first", () => leave({ source: markdown }));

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
    backBtn.disabled = !fileJumps.length;
    if (!!entry.dirty !== dirty) {
      entry.dirty = dirty;
      // An edited file is no longer a passing preview.
      if (dirty && entry.transient) {
        entry.transient = false;
        if (ed.keepBtn) ed.keepBtn.remove();
      }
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
  /// What follows the caret without changing the text: its line's band, the
  /// bracket pair beside it, and the footer.
  const place = () => {
    const { lh, cw } = measure();
    const text = ta.value;
    const { line } = caretPosition(text, ta.selectionEnd);
    lineMark.style.top = `${8 + line * lh}px`;
    lineMark.style.height = `${lh}px`;
    caretLayer.replaceChildren(lineMark);
    const pair = ta.selectionStart === ta.selectionEnd ? matchingBracket(text, ta.selectionEnd) : null;
    for (const at of pair || []) {
      const pos = caretPosition(text, at);
      const box = document.createElement("div");
      box.className = "file-bracket";
      box.style.top = `${8 + pos.line * lh}px`;
      box.style.left = `${16 + pos.col * cw}px`;
      box.style.width = `${cw}px`;
      box.style.height = `${lh}px`;
      caretLayer.appendChild(box);
    }
    foot.textContent = editorFooter({
      text,
      start: ta.selectionStart,
      end: ta.selectionEnd,
      indent: ed.indent,
      eol: ed.eol,
      language: lang,
    }).join("   ·   ");
  };

  const current = () => ({ text: ta.value, start: ta.selectionStart, end: ta.selectionEnd });
  const sync = () => {
    ed.text = ta.value;
    ed.start = ta.selectionStart;
    ed.end = ta.selectionEnd;
    paint();
    reveal();
    place();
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
    place();
  };

  // While nothing is unsaved the editor shows what is on disk.
  ed.reload = async () => {
    if (entry.edit !== ed || ed.saving || ed.checking || ta.value !== ed.base) return;
    ed.checking = true;
    let p = null;
    try {
      p = await invoke("explorer_read", { root: dir, rel: name });
    } catch (_) {}
    ed.checking = false;
    if (!p || !p.stamp || p.stamp === ed.stamp || editBlocker(p)) return;
    if (entry.edit !== ed || ta.value !== ed.base) return;
    const text = toEditorText(p.text);
    const start = Math.min(ta.selectionStart, text.length);
    const end = Math.min(ta.selectionEnd, text.length);
    Object.assign(ed, { text, base: text, stamp: p.stamp, eol: eolOf(p.text || ""), start, end });
    ed.history = createHistory({ text, start, end });
    ta.value = text;
    ta.setSelectionRange(start, end);
    paint();
    place();
    if (ed.find.open) drawMarks();
  };

  ta.addEventListener("input", (e) => {
    const typing = e.inputType === "insertText" || e.inputType === "deleteContentBackward";
    ed.history.record(current(), typing ? "type" : "edit");
    sync();
  });
  ta.addEventListener("keyup", (e) => {
    if (e.key === "Meta" || e.key === "Control") ta.classList.remove("jump");
    noteSelection();
    reveal();
  });
  ta.addEventListener("mouseup", noteSelection);
  ta.addEventListener("blur", () => ta.classList.remove("jump"));
  // ⌘-click (Ctrl-click off the Mac) on a name goes to its definition.
  ta.addEventListener("click", (e) => {
    if (!(isMac ? e.metaKey : e.ctrlKey)) return;
    const word = wordAt(ta.value, ta.selectionStart);
    if (!word) return;
    e.preventDefault();
    noteSelection();
    goToDefinition(abs, word, ed);
  });
  // Its box is the content's size; any scroll of its own would misalign it.
  ta.addEventListener("scroll", () => {
    ta.scrollTop = 0;
    ta.scrollLeft = 0;
  });
  // ── Find and replace (⌘F, ⌘G / ⇧⌘G) and go to line (⌘L).
  ed.find = ed.find || { open: false, query: "", by: "" };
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
  /// Replace the selected match and move to the next; the first press only
  /// selects one.
  const replaceOne = () => {
    drawMarks();
    const edit = replaceMatch(current(), found, ed.find.query.length, ed.find.by);
    if (edit) apply(edit, "edit");
    goMatch(1);
  };
  const replaceEvery = () => {
    drawMarks();
    const n = found.length;
    const edit = replaceAll(current(), found, ed.find.query.length, ed.find.by);
    if (!edit) return;
    hit = -1;
    apply(edit, "edit");
    flashToast(`Replaced ${n}${n >= MAX_MATCHES ? " (the first ones; repeat for the rest)" : ""}`);
  };
  findBtn("arrow-up", "", "Previous match (⇧⌘G, ⇧↵)", () => goMatch(-1));
  findBtn("arrow-down", "", "Next match (⌘G, ↵)", () => goMatch(1));
  const replaceInput = field("Replace with", `Replace in ${name}`);
  replaceInput.value = ed.find.by || "";
  findBar.appendChild(replaceInput);
  findBtn("", "Replace", "Replace this match and go to the next (↵ in this box)", replaceOne);
  findBtn("", "All", "Replace every match", replaceEvery);
  findBtn("x", "", "Close (Esc)", closeFind);
  findInput.addEventListener("input", () => {
    ed.find.query = findInput.value;
    hit = -1;
    // As you type, the nearest match from where the search started.
    goMatch(1);
    if (!found.length) drawMarks();
  });
  replaceInput.addEventListener("input", () => {
    ed.find.by = replaceInput.value;
  });
  const findKeys = (onEnter) => (e) => {
    const mod = (e.metaKey || e.ctrlKey) && !e.altKey;
    const k = (e.key || "").toLowerCase();
    if (e.key === "Enter") onEnter(e);
    else if (e.key === "Escape") closeFind();
    else if (mod && k === "g") goMatch(e.shiftKey ? -1 : 1);
    else if (mod && k === "f" && !e.shiftKey) findInput.select();
    else if (mod && k === "s") saveFileEdit(abs, entry);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  findInput.addEventListener("keydown", findKeys((e) => goMatch(e.shiftKey ? -1 : 1)));
  replaceInput.addEventListener("keydown", findKeys(replaceOne));
  if (ed.find.open) {
    findBar.hidden = false;
    findInput.value = ed.find.query;
  }

  const marksOf = commentMarks(abs);
  ta.addEventListener("keydown", (e) => {
    const mod = (e.metaKey || e.ctrlKey) && !e.altKey;
    const k = (e.key || "").toLowerCase();
    if (e.key === "Meta" || (!isMac && e.key === "Control")) {
      ta.classList.add("jump");
      return;
    }
    // `edit` is a change to apply; `done` a key handled without one.
    let edit = null;
    let done = true;
    let kind = "edit";
    if (mod && k === "f" && !e.shiftKey) openFind();
    else if (mod && k === "g") goMatch(e.shiftKey ? -1 : 1);
    else if (mod && k === "l") gotoLine();
    else if (e.key === "Escape" && ed.find.open) closeFind();
    else if (mod && k === "s") saveFileEdit(abs, entry);
    else if (mod && k === "z") {
      const back = e.shiftKey ? ed.history.redo() : ed.history.undo();
      if (back) show(back);
    } else if (mod && e.key === "/") edit = toggleComment(current(), marksOf);
    else if (mod && e.shiftKey && k === "d") edit = duplicateLines(current());
    else if (mod && e.shiftKey && k === "k") edit = deleteLines(current());
    else if (e.altKey && !e.metaKey && !e.ctrlKey && (e.key === "ArrowUp" || e.key === "ArrowDown"))
      edit = moveLines(current(), e.key === "ArrowUp" ? -1 : 1);
    else if (e.key === "F12") {
      const word = wordAt(ta.value, ta.selectionStart);
      if (word) goToDefinition(abs, word, ed);
    } else if (e.ctrlKey && !e.metaKey && e.key === "-") fileJumpBack();
    else if (e.key === "Tab" && !mod && !e.altKey) edit = tabKey(current(), ed.indent, e.shiftKey);
    else if (e.key === "Enter" && !mod && !e.altKey && !e.shiftKey && !e.isComposing) {
      edit = enterKey(current(), ed.indent);
      kind = "type";
    } else if (e.key === "Backspace" && !e.metaKey && !e.ctrlKey && !e.altKey) {
      edit = backspaceKey(current(), ed.indent);
      kind = "type";
      done = !!edit;
    } else if ((e.key || "").length === 1 && !e.metaKey && !e.ctrlKey && !e.isComposing) {
      // Brackets and quotes close themselves (⌥ types them on some layouts).
      edit = typeChar(current(), e.key);
      kind = "type";
      done = !!edit;
    } else return;
    if (!done) return;
    e.preventDefault();
    e.stopPropagation();
    if (edit) apply(edit, kind);
  });

  paint();
  // Focusing a textarea as tall as the file would scroll the pane to it.
  ta.focus({ preventScroll: true });
  ta.setSelectionRange(ed.start, ed.end);
  reveal();
  place();
  // A place asked for (a search hit, a definition) lands mid-pane, not at an edge.
  if (ed.start > 0) {
    const { line } = caretPosition(ta.value, ed.start);
    const top = 8 + line * measure().lh;
    if (body.clientHeight > 0) body.scrollTop = Math.max(0, top - body.clientHeight / 3);
  }
  if (ed.find.open) drawMarks();
  if (lang) {
    ensureHighlight().then((ok) => {
      colours = ok;
      paint();
    });
  }
}
