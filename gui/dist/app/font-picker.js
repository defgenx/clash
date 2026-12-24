// ── Font picker ─────────────────────────────────────────────────
// The font field is read-only and opens a searchable list instead: typing a
// family name blind (and getting a silent fallback when it's misspelled) is the
// worst way to pick a font. Families come from the OS via `list_font_families`
// (AppKit on macOS); if that yields nothing, a curated set is probed with
// `document.fonts.check`, which confirms a family without loading it.

const FONT_CANDIDATES = [
  "SF Mono", "Menlo", "Monaco", "JetBrains Mono", "JetBrains Mono NL", "Fira Code",
  "Fira Mono", "Hack", "Source Code Pro", "IBM Plex Mono", "Cascadia Code",
  "Cascadia Mono", "Consolas", "Inconsolata", "Ubuntu Mono", "DejaVu Sans Mono",
  "Roboto Mono", "Iosevka", "Iosevka Term", "Victor Mono", "Geist Mono",
  "Berkeley Mono", "MesloLGS NF", "Liberation Mono", "PT Mono", "Space Mono",
  "Noto Sans Mono", "Andale Mono", "Courier New", "Courier", "Menlo Regular",
  "Operator Mono", "Dank Mono", "Comic Mono", "Anonymous Pro", "Monoid",
  "Terminus", "ProggyClean", "Go Mono", "Nimbus Mono PS", "Recursive Mono",
];

let fontFamilyCache = null; // [{ name, mono }] — resolved once per launch

/// Monospace test: in a fixed-pitch family every glyph advances the same, so a
/// narrow and a wide character measure identically. Canvas keeps this cheap
/// enough to run over a few hundred families.
function isMonospaceFamily(name, ctx) {
  ctx.font = `16px "${name}", serif`;
  const i = ctx.measureText("iiiiiiiiii").width;
  const w = ctx.measureText("WWWWWWWWWW").width;
  if (!i || !w) return false;
  return Math.abs(i - w) < 0.5;
}

/// Every family we can offer, monospace flagged. Cached: enumeration hops to the
/// main thread and the measuring loop is pure work — neither changes mid-launch.
///
/// The list is a union, because neither source alone is complete: AppKit knows
/// the installed families but omits system faces the webview can still render
/// (`SF Mono` — clash's own default — is absent from `availableFontFamilies`),
/// while the curated probe only ever finds fonts someone thought to list. The
/// configured family is added too, so the current choice is always in its list.
async function loadFontFamilies() {
  if (fontFamilyCache) return fontFamilyCache;
  let names = [];
  try {
    names = (await invoke("list_font_families")) || [];
  } catch (e) {
    console.error("list_font_families failed:", e);
  }
  const probed = FONT_CANDIDATES.filter((f) => {
    try {
      return document.fonts.check(`12px "${f}"`);
    } catch (e) {
      void e;
      return false;
    }
  });
  // A stack ("SF Mono, Menlo, monospace") isn't a family — it can't be measured
  // or previewed as one, and "Custom…" is where stacks are edited.
  const current = state.settings.fontFamily.includes(",") ? [] : [state.settings.fontFamily];
  const seen = new Set();
  const merged = [];
  for (const name of [...names, ...probed, ...current]) {
    const key = name.trim().toLowerCase();
    if (!key || seen.has(key)) continue;
    seen.add(key);
    merged.push(name.trim());
  }
  merged.sort((a, b) => a.localeCompare(b));
  const ctx = document.createElement("canvas").getContext("2d");
  fontFamilyCache = merged.map((name) => ({
    name,
    mono: ctx ? isMonospaceFamily(name, ctx) : /mono|code|courier|consol/i.test(name),
  }));
  return fontFamilyCache;
}

/// Modal font list: search box, monospace families first (they are what a
/// terminal wants), each row previewed in its own face. Resolves to the chosen
/// family, or null when cancelled. "Custom…" hands over to a text prompt so a
/// full fallback stack ("SF Mono, Menlo, monospace") stays expressible.
///
/// The dialog opens *before* the families are known and fills in when they
/// arrive: enumeration hops to AppKit's main thread (up to a 3s bounded wait)
/// and the monospace measuring loop runs over a few hundred names, so awaiting
/// it first made the click look like it had done nothing at all.
function pickFontFamily(current) {
  let families = null;
  return new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = document.createElement("div");
    box.className = "dialog-box font-picker";
    const msg = document.createElement("p");
    msg.textContent = "Terminal font";
    box.appendChild(msg);

    const search = document.createElement("input");
    search.type = "search";
    search.placeholder = "Search fonts…";
    search.spellcheck = false;
    box.appendChild(search);

    const monoOnly = document.createElement("label");
    monoOnly.className = "setting-check";
    const monoBox = document.createElement("input");
    monoBox.type = "checkbox";
    monoBox.checked = true;
    monoOnly.appendChild(monoBox);
    monoOnly.appendChild(document.createTextNode(" Monospace only"));
    box.appendChild(monoOnly);

    const list = document.createElement("div");
    list.className = "dialog-list";
    box.appendChild(list);

    const done = (val) => {
      backdrop.remove();
      resolve(val);
      if (typeof fitAll === "function") fitAll();
    };

    const render = () => {
      list.innerHTML = "";
      if (families === null) {
        const loading = document.createElement("div");
        loading.className = "dialog-list-loading";
        loading.textContent = "loading the fonts installed on this machine…";
        list.appendChild(loading);
        return;
      }
      const q = search.value.trim().toLowerCase();
      const shown = families
        .filter((f) => (monoBox.checked ? f.mono : true))
        .filter((f) => !q || f.name.toLowerCase().includes(q))
        .sort((a, b) => Number(b.mono) - Number(a.mono) || a.name.localeCompare(b.name));
      if (!shown.length) {
        const empty = document.createElement("div");
        empty.className = "dialog-list-loading";
        empty.textContent = monoBox.checked
          ? "No monospace family matches — try unchecking “Monospace only”."
          : "No font matches.";
        list.appendChild(empty);
      }
      for (const f of shown) {
        const row = document.createElement("div");
        row.className = "dialog-list-row";
        if (f.name === current) row.classList.add("current");
        const label = document.createElement("div");
        label.className = "dialog-list-label";
        const name = document.createElement("span");
        name.className = "name";
        name.textContent = f.name;
        label.appendChild(name);
        // With "Monospace only" off the list fills with faces whose name says
        // nothing about their shape — tag each one rather than leave the user
        // to infer it from the sample.
        const kind = document.createElement("span");
        kind.className = `font-kind${f.mono ? " mono" : ""}`;
        kind.textContent = f.mono ? "mono" : "proportional";
        label.appendChild(kind);
        row.appendChild(label);
        // Preview in the face itself — the whole point of a picker. The
        // fallback is the generic family, so a face that fails to load still
        // reads as text instead of silently borrowing another sample's shape.
        const sample = document.createElement("div");
        sample.className = "font-sample";
        sample.style.fontFamily = `"${f.name}", ${f.mono ? "monospace" : "sans-serif"}`;
        sample.textContent = "if (x === 0) { i1lO0 —> ~/.claude }";
        row.appendChild(sample);
        row.onclick = () => done(f.name);
        list.appendChild(row);
      }
    };
    search.addEventListener("input", render);
    monoBox.addEventListener("change", render);
    render();
    // Fill in when the enumeration lands — unless the dialog is already gone.
    loadFontFamilies().then((f) => {
      if (!backdrop.isConnected) return;
      families = f;
      render();
    });

    const actions = document.createElement("div");
    actions.className = "modal-actions";
    const cancel = document.createElement("button");
    cancel.textContent = "Cancel";
    cancel.onclick = () => done(null);
    actions.appendChild(cancel);
    const custom = document.createElement("button");
    custom.textContent = "Custom…";
    custom.title = "Type a font stack by hand";
    custom.onclick = async () => {
      backdrop.remove();
      const typed = await uiPrompt("Font family (CSS font stack)", current);
      resolve(typed === null ? null : typed.trim() || null);
      if (typeof fitAll === "function") fitAll();
    };
    actions.appendChild(custom);
    box.appendChild(actions);

    backdrop.appendChild(box);
    if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
    document.body.appendChild(backdrop);
    wireBackdropDismiss(backdrop, () => done(null));
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done(null);
      // Enter takes the first row — search, Enter, done.
      else if (e.key === "Enter") {
        const first = list.querySelector(".dialog-list-row .dialog-list-label .name");
        if (first) done(first.textContent);
      }
    });
    setTimeout(() => search.focus(), 0);
  });
}

/// Point the app's `--mono` at the terminal font, so in-app monospace text
/// (markdown code, diffs, paths) is the same face as the terminals.
function applyMonoFont() {
  document.documentElement.style.setProperty(
    "--mono",
    `${state.settings.fontFamily}, monospace`
  );
}

async function openFontPicker() {
  const picked = await pickFontFamily(state.settings.fontFamily);
  if (!picked) return;
  state.settings.fontFamily = picked;
  $("set-fontfamily").value = picked;
  applyTermOption("fontFamily", picked);
  applyMonoFont();
  fitAll();
}

// Both the (read-only) field and its button open the picker. The button sits
// inside the row's <label>, so the click is stopped here — otherwise a browser
// that forwards label clicks to the labeled input would open two pickers.
$("set-fontfamily").onclick = openFontPicker;
$("set-fontfamily-pick").innerHTML = svgIcon("search", 14);
$("set-fontfamily-pick").onclick = (e) => {
  e.preventDefault();
  e.stopPropagation();
  openFontPicker();
};

/// ⌘C/⌘X/⌘V/⌘A inside a text field, done by hand — clash ships no macOS menu
/// bar, and the Edit menu is what dispatches those to a WKWebView text field.
/// The terminal equivalent is in attachCustomKeyEventHandler. See CLAUDE.md.
///
/// Returns true when it consumed the event.
function handleInputClipboard(e) {
  const el = document.activeElement;
  if (!el) return false;
  const tag = el.tagName;
  if (tag !== "INPUT" && tag !== "TEXTAREA") return false;
  // xterm's hidden helper textarea is a terminal, not a text field — its own
  // handler owns these keys.
  if (el.classList.contains("xterm-helper-textarea")) return false;
  if (!e.metaKey || e.ctrlKey || e.altKey) return false;
  const key = e.key.toLowerCase();
  const sel = () => el.value.slice(el.selectionStart ?? 0, el.selectionEnd ?? 0);

  if (key === "a") {
    el.select();
    e.preventDefault();
    return true;
  }
  if (key === "c" || key === "x") {
    const text = sel();
    if (!text) return false; // nothing selected — let the keystroke be
    invoke("clipboard_write_text", { text }).catch(console.error);
    if (key === "x" && !el.readOnly && !el.disabled) {
      const start = el.selectionStart;
      el.value = el.value.slice(0, start) + el.value.slice(el.selectionEnd);
      el.selectionStart = el.selectionEnd = start;
      el.dispatchEvent(new Event("input", { bubbles: true }));
    }
    e.preventDefault();
    return true;
  }
  if (key === "v") {
    if (el.readOnly || el.disabled) return false;
    const pasteText = () =>
      invoke("clipboard_read_text")
        .then((text) => {
          if (!text) return;
          const start = el.selectionStart ?? el.value.length;
          const end = el.selectionEnd ?? el.value.length;
          el.value = el.value.slice(0, start) + text + el.value.slice(end);
          el.selectionStart = el.selectionEnd = start + text.length;
          el.dispatchEvent(new Event("input", { bubbles: true }));
        })
        .catch(console.error);
    // A field that takes files (`data-paste-files`) gets the clipboard's files
    // or image as paths first; text pastes as text.
    if (el.dataset.pasteFiles)
      invoke("clipboard_files")
        .then((paths) => (Array.isArray(paths) && paths.length ? el.dispatchEvent(new CustomEvent("clash-paste-files", { detail: paths })) : pasteText()))
        .catch(pasteText);
    else pasteText();
    e.preventDefault();
    return true;
  }
  return false;
}

// Capture phase, so it also covers inputs inside dialogs — every dialog's own
// keydown handler calls stopPropagation(), which would starve a bubble-phase
// listener exactly where text entry matters most.
document.addEventListener("keydown", handleInputClipboard, true);
// WebKit's own right-click menu (Reload, AutoFill, Inspect Element…) is not
// clash's and never shows. Capture phase, so no handler's stopPropagation can
// skip it; preventDefault stops nothing else, so clash's menus and xterm's
// right-click still run. Copy/paste stay on ⌘C/⌘V (above).
document.addEventListener("contextmenu", (e) => e.preventDefault(), true);

/// The text field `handleFieldForwardDelete` may edit, or null.
function editableTextField(el) {
  if (!el || (el.tagName !== "INPUT" && el.tagName !== "TEXTAREA")) return null;
  if (el.classList.contains("xterm-helper-textarea")) return null;
  if (el.readOnly || el.disabled || el.selectionStart == null) return null;
  return el;
}

/// Forward delete (fn+⌫ / Suppr) by hand — macOS would otherwise type U+F728
/// into the field. See gui/dist/field-keys.js.
function handleFieldForwardDelete(e) {
  if (e.key !== "Delete" || e.ctrlKey || e.shiftKey) return;
  const el = editableTextField(document.activeElement);
  if (!el) return;
  e.preventDefault();
  const r = forwardDeleteRange(el.value, el.selectionStart, el.selectionEnd, e);
  if (!r) return;
  el.setRangeText("", r.from, r.to, "start");
  el.dispatchEvent(new Event("input", { bubbles: true }));
}
document.addEventListener("keydown", handleFieldForwardDelete, true);

/// Home / End (Début / Fin) by hand: the caret to the line's start or end,
/// the field's with ⌘ or Ctrl, ⇧ selecting. See gui/dist/field-keys.js.
function handleFieldLineEdge(e) {
  if ((e.key !== "Home" && e.key !== "End") || e.altKey) return;
  const el = editableTextField(document.activeElement);
  if (!el) return;
  e.preventDefault();
  const r = lineEdgeSelection(el.value, el.selectionStart, el.selectionEnd, el.selectionDirection, e.key, e);
  el.setSelectionRange(r.start, r.end, r.direction);
}
document.addEventListener("keydown", handleFieldLineEdge, true);
// Every other function key (Home, End, F1…) arrives the same way — never type it.
document.addEventListener(
  "beforeinput",
  (e) => {
    if (isFunctionKeyText(e.data)) e.preventDefault();
  },
  true
);

// Esc puts a page over the workspace (Inbox, Insights, Machines, Skills) away. In the
// capture phase: a terminal behind the page keeps the keyboard and would
// swallow it. A dialog, Settings, an open menu or a page field with text
// takes it first.
document.addEventListener(
  "keydown",
  (e) => {
    if (e.key !== "Escape" || e.defaultPrevented) return;
    const page = inboxPageEl() ? $("inbox-page") : insightsPage ? $("insights-page") : machinesPage ? $("machines-page") : skillsPage ? $("skills-page") : null;
    if (!page || settingsOpen() || document.querySelector(".dialog-backdrop, .usage-menu")) return;
    const at = document.activeElement;
    const field = !!at && (["INPUT", "TEXTAREA", "SELECT"].includes(at.tagName) || at.isContentEditable === true);
    if (field && page.contains(at) && at.value) return;
    e.preventDefault();
    e.stopPropagation();
    closePages();
  },
  true
);

document.addEventListener("keydown", (e) => {
  // Any field takes its own keys: the Conversation composer is a textarea.
  const typing = document.activeElement;
  const inInput =
    !!typing &&
    (["INPUT", "TEXTAREA", "SELECT"].includes(typing.tagName) || typing.isContentEditable === true);

  if (e.metaKey && e.key === ",") {
    e.preventDefault();
    if (settingsOpen()) closeSettings();
    else openSettings();
    return;
  }
  if (e.key === "Escape") {
    if (settingsOpen()) {
      // A search is cleared first; the next Esc closes.
      if ($("settings-filter").value) clearSettingsSearch();
      else closeSettings();
      return;
    }
    if (rightDrawerOpen()) {
      closeRightDrawers();
      return;
    }
    if (railSettingsOpen) {
      toggleRailSettings(false);
      return;
    }
    if (panelOut) {
      closeOverlayPanel();
      return;
    }
    hideNewSessionModal();
    if (document.activeElement === $("search")) {
      $("search").blur();
      state.query = "";
      $("search").value = "";
      renderSidebar();
    }
    return;
  }
  if (e.metaKey && e.shiftKey && e.key.toLowerCase() === "t") {
    e.preventDefault();
    openShellTerminal(state.settings.termShell || "");
    return;
  }
  if (e.metaKey && e.key === "t") {
    e.preventDefault();
    showNewSessionModal();
    return;
  }
  if (e.metaKey && e.key.toLowerCase() === "d") {
    e.preventDefault();
    if (e.shiftKey) removePane();
    else addPane();
    return;
  }
  // Workspace shortcuts: ⌘N new, ⌘1-9 switch, ⌘⇧R rename, ⌘⇧W close
  if (e.metaKey && !e.shiftKey && e.key === "n") {
    e.preventDefault();
    newWorkspace();
    return;
  }
  if (e.metaKey && !e.shiftKey && !e.altKey && keyDigit(e) >= "1") {
    e.preventDefault();
    switchWorkspace(Number(keyDigit(e)) - 1);
    return;
  }
  if (e.metaKey && e.shiftKey && e.key.toLowerCase() === "r") {
    e.preventDefault();
    renameWorkspace(state.activeWs);
    return;
  }
  if (e.metaKey && e.shiftKey && e.key.toLowerCase() === "w") {
    e.preventDefault();
    closeWorkspace();
    return;
  }
  if (e.metaKey && !e.shiftKey && e.key.toLowerCase() === "e") {
    e.preventDefault();
    toggleFilesPanel();
    return;
  }
  if (e.metaKey && !e.shiftKey && e.key.toLowerCase() === "p") {
    e.preventDefault();
    focusFilesFilter("files");
    return;
  }
  if (e.metaKey && e.shiftKey && e.key.toLowerCase() === "f") {
    e.preventDefault();
    focusFilesFilter("search");
    return;
  }
  // ⇧⌘B is the browser tab, below: with ⌘ held the key reads "b" either way.
  if (e.metaKey && !e.shiftKey && e.key === "b") {
    e.preventDefault();
    sidebarCollapse();
    return;
  }
  if (e.metaKey && e.shiftKey && e.key === "Enter") {
    e.preventDefault();
    toggleZoom();
    return;
  }
  if (e.metaKey && e.shiftKey && e.key.toLowerCase() === "b") {
    e.preventDefault();
    // Blank tab, address bar focused, in its own split — see openBrowserTab's
    // note on why no browser open evicts the focused pane.
    openBrowserTab(null, "split");
    return;
  }
  // Browser-pane shortcuts (apply when the focused pane holds a browser
  // tab; keystrokes inside the native page never reach this handler).
  {
    const focusedEntry = state.open.get(ws().panes[ws().focused]);
    if (focusedEntry?.kind === "browser" && e.metaKey && !e.shiftKey && !e.altKey) {
      if (e.key.toLowerCase() === "l") {
        e.preventDefault();
        focusedEntry.urlInput?.focus();
        return;
      }
      if (e.key === "=" || e.key === "+") {
        e.preventDefault();
        browserZoom(focusedEntry, 0.1);
        return;
      }
      if (e.key === "-") {
        e.preventDefault();
        browserZoom(focusedEntry, -0.1);
        return;
      }
      if (keyDigit(e) === "0") {
        e.preventDefault();
        browserZoom(focusedEntry, 0);
        return;
      }
      if (e.key.toLowerCase() === "r") {
        e.preventDefault();
        invoke("browser_reload", { tab: focusedEntry.tabId }).catch(() => {});
        return;
      }
    }
  }
  // ⌘R — reload (restart) the focused session on the latest Claude, resuming
  // its conversation: the ⟳ button as a shortcut. Browser panes handled their
  // own ⌘R above. preventDefault unconditionally so ⌘R never reloads the whole
  // GUI webview; it's a no-op when the focused pane isn't a Claude session.
  if (e.metaKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "r") {
    e.preventDefault();
    const focusKey = ws().panes[ws().focused];
    const entry = focusKey && state.open.get(focusKey);
    if (entry && entry.kind === "agent") {
      reloadSessionInteractive(state.sessions.find((x) => x.id === focusKey));
    }
    return;
  }
  if (e.metaKey && e.altKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
    e.preventDefault();
    focusPaneDelta(e.key === "ArrowRight" ? 1 : -1);
    return;
  }
  if (e.metaKey && !e.shiftKey && e.key === "w") {
    e.preventDefault();
    if (state.activeTab) closeTab(state.activeTab);
    return;
  }
  // By its place on the keyboard: ⌥ turns the letter into another character.
  if (e.metaKey && e.altKey && !e.shiftKey && e.code === "KeyF") {
    e.preventDefault();
    openConversationSearch();
    return;
  }
  if (e.metaKey && e.key === "f") {
    e.preventDefault();
    $("search").focus();
    return;
  }
  if (e.metaKey && !e.shiftKey && e.key.toLowerCase() === "i") {
    e.preventDefault();
    toggleInbox();
    return;
  }
  // ⌘K clears a terminal that has the keyboard, and is the palette elsewhere;
  // ⇧⌘P is the palette everywhere.
  if (e.metaKey && !e.shiftKey && e.key === "k") {
    e.preventDefault();
    if (typing && typing.classList && typing.classList.contains("xterm-helper-textarea")) clearActiveTerminal();
    else togglePalette();
    return;
  }
  if (e.metaKey && e.shiftKey && e.key.toLowerCase() === "p") {
    e.preventDefault();
    togglePalette();
    return;
  }
  // ⌘/ is the editor's comment key while a file is being edited.
  const editing = !!typing && typing.classList && typing.classList.contains("file-edit-input");
  if ((e.key === "?" && !inInput) || (e.metaKey && slashKey(e) && !editing)) {
    e.preventDefault();
    toggleShortcuts();
    return;
  }
  if (e.key === "/" && !inInput) {
    e.preventDefault();
    $("search").focus();
  }
});

window.addEventListener("resize", fitAll);

// Persist "where we were" the moment clash loses focus / is hidden / closes —
// the debounced saveWorkspaces might not have flushed the latest layout yet,
// and Tauri's async IPC can't reliably complete during teardown, so we write
// eagerly on these signals (blur fires well before a Cmd+Q quit).
window.addEventListener("blur", flushWorkspaces);
window.addEventListener("pagehide", flushWorkspaces);
window.addEventListener("beforeunload", flushWorkspaces);
document.addEventListener("visibilitychange", () => {
  if (document.hidden) flushWorkspaces();
});


// Workflows sidebar section.
$("wf-toggle").onclick = () => sidebarToggle("workflows");
$("inbox-btn").onclick = (e) => {
  e.stopPropagation();
  toggleInbox();
};
$("inbox-close").onclick = () => closeInbox();
$("insights-btn").innerHTML = svgIcon("bulb", 13);
$("insights-btn").onclick = (e) => {
  e.stopPropagation();
  toggleInsights();
};
$("insights-close").onclick = () => closeInsights();
fitLogo(document.querySelector("#sidebar-header > .logo"));
$("machines-btn").innerHTML = svgIcon("monitor", 13);
$("machines-btn").onclick = (e) => {
  e.stopPropagation();
  toggleMachines();
};
$("machines-close").onclick = () => closeMachines();
$("new-wf-btn").onclick = (e) => {
  e.stopPropagation();
  newWorkflowFlow();
};
$("wf-board-btn").onclick = (e) => {
  e.stopPropagation();
  openWorkflowBoardTab();
};
/// Everything else the WORKFLOWS header does, behind ⋯.
function wfToggleSelection() {
  if (state.wfSelecting) return wfEndSelection();
  state.wfSelecting = true;
  // Selecting is pointless on a collapsed list.
  if (!state.wfOpen) sidebarShow("workflows");
  renderWorkflows();
}
$("wf-select-btn").onclick = (e) => {
  e.stopPropagation();
  wfToggleSelection();
};
// Backend workflows watcher: refresh the sidebar list and rebuild any open
// workflow tabs. The rebuild refetches only the active sub-view's data
// (buildWorkflowView is sub-view-scoped), so an agent write burst never
// spawns git subprocesses for invisible diffs.
listen("workflows-changed", async (ev) => {
  await refreshWorkflows();
  // Only the items this batch touched; an unscoped event (clash's own emit,
  // or a path naming no item) rebuilds every open view.
  const p = ev && ev.payload;
  rebuildOpenWorkflowTabs(p && !p.all && Array.isArray(p.items) ? new Set(p.items) : null);
});

/// When clash itself last wrote an item's meta. The watcher can't tell our
/// own write from an agent's, and a skipped rebuild must not claim "changed on
/// disk" about a value the user just typed.
let wfSelfWriteAt = 0;

/// Rebuild every open workflow tab in place, preserving sub-view + scroll.
/// Skipped while any of the tab's own text fields has focus — a rebuild
/// replaces the DOM, which eats an unsent composer draft and a ⚙ Settings
/// value that only commits on blur; a banner offers a manual refresh instead.
/// Rebuild every open workflow view against the files on disk. Only views on
/// screen rebuild now; the rest are marked and rebuild when `renderPanes`
/// shows them — re-rendering hidden tabs (markdown, diff highlighting,
/// mermaid, explanation iframes) on every file change was pure churn.
function rebuildOpenWorkflowTabs(only = null) {
  for (const [key, entry] of state.open) {
    if (key !== "view:wfboard" && key !== "view:wfprs" && !key.startsWith("view:workflow:")) continue;
    // The board and the PR dashboard span every item; an item tab only its own.
    if (only && key.startsWith("view:workflow:") && !only.has(key.slice("view:workflow:".length))) continue;
    if (entry.el.isConnected) rebuildViewTab(key, entry);
    else entry.rebuildWhenShown = true;
  }
}

/// Rebuild one workflow view (item, board or PR dashboard) in place.
function rebuildViewTab(key, entry) {
  if (key === "view:wfboard") return renderWorkflowBoard(entry.el);
  if (key === "view:wfprs") return renderWorkflowPrDashboard(entry.el);
  const rest = key.slice("view:workflow:".length);
  const slash = rest.indexOf("/");
  if (slash < 0) return;
  const project = rest.slice(0, slash);
  const slug = rest.slice(slash + 1);
  const el = entry.el;
  const active = document.activeElement;
  const composer = el.querySelector(".wf-composer");
  // An open comment composer holding a draft (focused or not — the draft
  // lives only in its textarea), or any focused text field on the tab.
  const draft = composer && [...composer.querySelectorAll("textarea")].some((t) => t.value.trim());
  const editing =
    !!draft ||
    (!!active &&
      ((composer && composer.contains(active)) ||
        (el.contains(active) &&
          (active.tagName === "INPUT" ||
            active.tagName === "TEXTAREA" ||
            active.isContentEditable))));
  if (editing) {
    if (Date.now() - wfSelfWriteAt < 3000) return; // our own save echoing back
    if (!el.querySelector(".wf-stale-banner")) {
      const banner = document.createElement("div");
      banner.className = "wf-stale-banner";
      banner.innerHTML = `content changed on disk — <a href="#">refresh</a>`;
      banner.querySelector("a").onclick = (ev) => {
        ev.preventDefault();
        buildWorkflowView(el, project, slug);
      };
      el.prepend(banner);
    }
    return;
  }
  const body = el.querySelector(".wf-body");
  const ts = wfTabState.get(wfKey(project, slug));
  // Never 0 over a saved position: a body still loading reads 0.
  if (body && ts && body.scrollTop) ts.scrollTop = body.scrollTop;
  buildWorkflowView(el, project, slug);
}

// An item that reached done had its worktrees cleaned up backend-side
// (`sweep_done_worktrees`): say what went and what stayed.
listen("workflow-worktrees-cleaned", (event) => {
  const line = wtDoneToast(event.payload);
  if (line) flashToast(line);
});

// Decision-needed transitions (agent writes only — clash's own clicks are
// suppressed backend-side by the AttentionLedger): badge the row unless the
// item's tab is visible and the window focused; always toast. The native
// desktop notification fires backend-side with the same suppression rules
// as sessions.
listen("workflow-attention", (event) => {
  const { project, slug, title, status, from, review } = event.payload;
  const key = wfKey(project, slug);
  const tabVisible =
    ws().panes.includes(`view:workflow:${key}`) && document.hasFocus();
  if (!tabVisible) {
    state.wfUnread.add(key);
    if (state.wfOpen) renderWorkflows();
    else updateWfBadge();
  }
  // A review hand-back gets its outcome in the toast: the verdict and whether
  // anything left the machine — "nothing was posted" must be visible without
  // opening agent-review.md.
  if (from === "reviewing" && review) {
    const posted = (review.published || []).length
      ? `Published: ${review.published.join(" · ")}`
      : "Nothing published — findings are local";
    flashToast(
      `${title || slug}: review round ${review.round} finished — ${wfShort(review.verdict, 120)}. ${wfShort(posted, 160)}`
    );
    wfAfterHandBack(project, slug);
  } else {
    flashToast(`${title || slug}: ${wfStatusInfo(status).label} — decision needed`);
    wfAfterHandBack(project, slug);
  }
});

/// One-line truncation for toast/strip copy.
function wfShort(s, n) {
  const t = (s || "").trim();
  return t.length > n ? `${t.slice(0, n - 1)}…` : t;
}

// Lazy PR polling: while any PR-bearing item parked on a decision is on
// screen (sidebar section or open tab), refresh its recorded PR state — with
// the unanswered review-comment count and the PR's health (CI, mergeability,
// review) — once a minute. diff-review is
// included because review-only items park there with a PR clash doesn't own.
// The backend throttles to one gh call per 30s per item and only writes meta
// on actual change, so this never churns the FS watcher.
setInterval(() => {
  for (const item of state.workflows) {
    const st = item.meta.status;
    if (st !== "pr-draft" && st !== "pr-ready" && st !== "diff-review") continue;
    if (!itemPrs(item.meta, null, item.prNames).length) continue;
    const key = wfKey(item.project, item.slug);
    const visible =
      state.wfOpen ||
      state.open.has(`view:workflow:${key}`) ||
      state.open.has("view:wfprs") ||
      !!inboxPageEl();
    if (!visible) continue;
    invoke("refresh_workflow_pr", {
      project: item.project,
      slug: item.slug,
      force: false,
    }).catch(() => {}); // gh absent → buttons already degrade; polling stays quiet
  }
}, 60_000);
