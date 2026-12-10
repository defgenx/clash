// ── Notes (scratch) ─────────────────────────────────────────────

async function toggleNotes() {
  state.notesOpen = !state.notesOpen;
  saveWorkspaces();
  $("notes-caret").textContent = state.notesOpen ? "▾" : "▸";
  $("notes-list").classList.toggle("hidden", !state.notesOpen);
  applySectionHeight("notes-section", "notes-resizer", state.notesOpen, "notesHeight");
  if (state.notesOpen) await refreshNotes();
}

async function refreshNotes() {
  try {
    state.notes = await invoke("list_scratch_notes");
  } catch (e) {
    console.error("list_scratch_notes failed:", e);
    state.notes = [];
  }
  renderNotes();
}

/// Which scratch entries are visible right now: everything except entries
/// nested under a collapsed folder. `state.notes` is a depth-first pre-order
/// flattening (folders first), so a collapsed folder hides the contiguous run
/// of deeper-depth entries that follow it. Mirrors the core's
/// `visible_scratch_indices`, keeping the GUI tree in step with the TUI.
function visibleNotes() {
  const out = [];
  let collapsedDepth = null;
  for (const n of state.notes) {
    if (collapsedDepth !== null) {
      if (n.depth > collapsedDepth) continue;
      collapsedDepth = null;
    }
    out.push(n);
    if (n.isDir && !state.notesExpanded.has(n.id)) collapsedDepth = n.depth;
  }
  return out;
}

function renderNotes() {
  const list = $("notes-list");
  list.innerHTML = "";
  if (state.notes.length === 0) {
    const empty = document.createElement("div");
    empty.className = "list-empty";
    empty.textContent = "no scratches — + to create one";
    list.appendChild(empty);
    return;
  }
  for (const n of visibleNotes()) {
    list.appendChild(buildNoteRow(n));
  }
}

/// One tree row — a file or a folder — with indentation, caret, drag source,
/// drop target (folders), click-to-open / click-to-toggle, and a context menu.
function buildNoteRow(n) {
  const item = document.createElement("div");
  item.className = "list-item note-item" + (n.isDir ? " note-dir" : "");
  item.style.paddingLeft = `${8 + n.depth * 14}px`;

  const caret = n.isDir
    ? `<span class="note-caret ${
        state.notesExpanded.has(n.id) ? "open" : ""
      }">${svgIcon("chevron", 12)}</span>`
    : `<span class="note-caret note-caret-spacer"></span>`;
  const icon = svgIcon(n.isDir ? "folder" : "file", 13);
  item.innerHTML = `${caret}<span class="list-icon">${icon}</span><span class="list-name">${escapeHtml(
    n.title
  )}</span>`;

  item.onclick = (ev) => {
    if (n.isDir) toggleNoteDir(n.id);
    else openScratchInEditor(n, ev.clientX, ev.clientY);
  };
  item.oncontextmenu = (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    noteContextMenu(n, ev.clientX, ev.clientY);
  };

  // Drag source: every entry can be moved.
  item.draggable = true;
  item.addEventListener("dragstart", (ev) => {
    state.notesDragId = n.id;
    ev.dataTransfer.effectAllowed = "move";
    try {
      ev.dataTransfer.setData("text/plain", n.id);
    } catch (_) {}
    item.classList.add("note-dragging");
  });
  item.addEventListener("dragend", () => {
    state.notesDragId = null;
    item.classList.remove("note-dragging");
    document
      .querySelectorAll(".note-drop-hover")
      .forEach((el) => el.classList.remove("note-drop-hover"));
  });
  // Drop target: folders accept a move into themselves.
  if (n.isDir) wireNoteDropTarget(item, n.id);
  return item;
}

/// Make `el` accept drops that move the dragged scratch entry into the folder
/// `targetId` (`""` = root). Rejects no-op and cycle moves up front.
function wireNoteDropTarget(el, targetId) {
  el.addEventListener("dragover", (ev) => {
    if (!canDropNote(targetId)) return;
    ev.preventDefault();
    ev.dataTransfer.dropEffect = "move";
    if (el.classList.contains("list-item")) el.classList.add("note-drop-hover");
  });
  el.addEventListener("dragleave", () => el.classList.remove("note-drop-hover"));
  el.addEventListener("drop", async (ev) => {
    el.classList.remove("note-drop-hover");
    const dragId = state.notesDragId;
    if (!canDropNote(targetId)) return;
    ev.preventDefault();
    ev.stopPropagation();
    await moveNote(dragId, targetId);
  });
}

/// Whether the in-flight drag may drop into folder `targetId`: not onto its own
/// current parent (no-op), and not into itself or a descendant (cycle).
function canDropNote(targetId) {
  const dragId = state.notesDragId;
  if (!dragId) return false;
  const dragged = state.notes.find((n) => n.id === dragId);
  if (!dragged) return false;
  if (dragged.parent === targetId) return false; // already there
  if (targetId === dragId || targetId.startsWith(dragId + "/")) return false; // cycle
  return true;
}

async function moveNote(id, newParent) {
  try {
    const moved = await invoke("move_scratch", { id, newParent });
    if (moved && moved.parent) state.notesExpanded.add(moved.parent);
    await refreshNotes();
  } catch (e) {
    uiAlert(`Move failed: ${e}`);
  }
}

function toggleNoteDir(id) {
  if (state.notesExpanded.has(id)) state.notesExpanded.delete(id);
  else state.notesExpanded.add(id);
  renderNotes();
}

/// Last path segment of an OS path (handles `/` and `\`); `""` if empty.
function baseName(p) {
  const parts = String(p || "").split(/[\\/]/);
  return parts[parts.length - 1] || "";
}

/// Copy `text` to the clipboard via the backend plugin and flash a toast.
///
/// The single copy path for the frontend: `navigator.clipboard` is often absent
/// in the bare WKWebView, where `?.` on it fails silently.
function copyText(text, kind) {
  if (!text) return;
  invoke("clipboard_write_text", { text })
    .then(() => flashToast(`Copied ${kind}`))
    .catch((e) => uiAlert(`Copy failed: ${e}`));
}

/// Context menu for a scratch entry. Folders also offer new file/folder
/// inside them; everything offers copy-path, rename, and delete.
function noteContextMenu(n, x, y) {
  const items = [];
  if (n.isDir) {
    items.push({
      label: "New scratch…",
      icon: "plus",
      action: () => newNotePrompt(x, y, n.id),
    });
    items.push({
      label: "New folder…",
      icon: "folder",
      action: () => newFolderPrompt(n.id),
    });
  } else {
    items.push({
      label: "Open in editor…",
      icon: "pencil",
      action: () => openScratchInEditor(n, x, y),
    });
  }
  // Copy path/reference — mirrors the TUI's `y` picker (absolute / relative /
  // name) so a path can be pasted straight into a Claude session.
  items.push(null);
  items.push({
    label: "Copy absolute path",
    icon: "copy",
    action: () => copyText(n.path, "absolute path"),
  });
  items.push({
    label: "Copy relative path",
    icon: "copy",
    action: () => copyText(n.id, "relative path"),
  });
  items.push({
    label: n.isDir ? "Copy folder name" : "Copy file name",
    icon: "copy",
    action: () => copyText(baseName(n.path) || n.title, "name"),
  });
  items.push(null);
  items.push({
    label: "Rename…",
    icon: "pencil",
    action: () => renameNotePrompt(n),
  });
  items.push({
    label: n.isDir ? "Delete folder…" : "Delete scratch…",
    icon: "alert",
    danger: true,
    action: () => deleteNoteConfirm(n),
  });
  showContextMenu(x, y, items);
}

/// Create a note inside `parent` (`""` = root). Opens the editor picker on the
/// new note when created from the root `+` button (x/y position the picker).
async function newNotePrompt(x, y, parent = "") {
  const where = parent ? ` in ${parent}` : "";
  const title = await uiPrompt(`New scratch title${where}`, "");
  if (title === null) return;
  const trimmed = (title || "").trim();
  if (!trimmed) return;
  try {
    const note = await invoke("create_scratch_note", { parent, title: trimmed });
    if (parent) state.notesExpanded.add(parent);
    await refreshNotes();
    openScratchInEditor(note, x, y);
  } catch (e) {
    uiAlert(`Create scratch failed: ${e}`);
  }
}

async function newFolderPrompt(parent = "") {
  const where = parent ? ` in ${parent}` : "";
  const name = await uiPrompt(`New folder name${where}`, "");
  if (name === null) return;
  const trimmed = (name || "").trim();
  if (!trimmed) return;
  try {
    const dir = await invoke("create_scratch_dir", { parent, name: trimmed });
    if (parent) state.notesExpanded.add(parent);
    if (dir && dir.id) state.notesExpanded.add(dir.id);
    await refreshNotes();
  } catch (e) {
    uiAlert(`Create folder failed: ${e}`);
  }
}

async function renameNotePrompt(n) {
  // Pre-fill with the on-disk name (file name with extension, or folder name).
  const current = n.id.includes("/") ? n.id.slice(n.id.lastIndexOf("/") + 1) : n.id;
  const name = await uiPrompt(`Rename "${current}" to`, current);
  if (name === null) return;
  const trimmed = (name || "").trim();
  if (!trimmed || trimmed === current) return;
  try {
    await invoke("rename_scratch", { id: n.id, newName: trimmed });
    await refreshNotes();
  } catch (e) {
    uiAlert(`Rename failed: ${e}`);
  }
}

async function deleteNoteConfirm(note) {
  const msg = note.isDir
    ? `Delete folder "${note.title}" and everything inside it?`
    : `Delete scratch "${note.title}"?`;
  if (!(await uiConfirm(msg, "Delete"))) return;
  try {
    await invoke("delete_scratch_note", { id: note.id });
    state.notesExpanded.delete(note.id);
    await refreshNotes();
  } catch (e) {
    uiAlert(`Delete failed: ${e}`);
  }
}

/// Open a scratch via the editor picker — the GUI equivalent of the TUI's
/// editor-picker flow. Terminal editors (vim/nvim/emacs/nano…) open in an
/// in-app terminal tab; GUI editors (VS Code/Cursor/Zed…) launch alongside,
/// like opening a project. (x, y) position the picker menu near the click.
async function openScratchInEditor(note, x, y) {
  let editors = [];
  try {
    editors = await invoke("detect_editors");
  } catch (e) {
    console.error("detect_editors failed:", e);
  }
  // clash's own editor first: it needs nothing installed, and it is where
  // every other picker (Files, diff viewer, skills) lands by default.
  const here = {
    label: "Edit here, in clash",
    hint: "Opens in a tab beside the session, with syntax colours — ⌘S saves",
    icon: "pencil",
    action: () => openFilePreview(note.path, { edit: true }),
  };
  if (!editors.length) {
    here.action();
    return;
  }
  const px = typeof x === "number" ? x : 220;
  const py = typeof y === "number" ? y : 220;
  showContextMenu(px, py, [
    here,
    null,
    ...editors.map((ed) => ({
      label: ed.label,
      hint: ed.description,
      icon: ed.value.startsWith("terminal:") ? "terminal" : "external-link",
      action: () => launchScratchEditor(note, ed.value),
    })),
  ]);
}

/// Launch the chosen editor on a scratch file. Terminal editors get an in-app
/// PTY tab (spawned via the daemon, dies when you quit the editor); GUI
/// editors are launched externally via open_in_ide on the note's file path.
async function launchScratchEditor(note, value) {
  try {
    if (value.startsWith("terminal:")) {
      const cmd = value.slice("terminal:".length);
      const sid = await invoke("open_scratch_terminal_editor", {
        editor: cmd,
        path: note.path,
        cols: 120,
        rows: 40,
      });
      await openSession(sid, `📝 ${note.title}`);
    } else {
      await invoke("open_in_ide", { value, projectDir: note.path });
    }
  } catch (e) {
    uiAlert(`Open failed: ${e}`);
  }
}
