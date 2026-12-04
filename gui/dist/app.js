// clash GUI frontend — cmux-style sidebar + split terminal panes.
// No build step: plain JS against the Tauri global API (withGlobalTauri).

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const state = {
  sessions: [],
  query: "",
  open: new Map(), // session id -> { term, fitAddon, el, name }
  // cmux-style workspaces: each owns its pane layout AND its sessions —
  // the sidebar is scoped to the active workspace's sessions.
  workspaces: [{ name: "main", panes: [null], focused: 0, zoomed: false, sessions: [] }],
  activeWs: 0,
  activeTab: null, // session id highlighted in the tab bar
  detailsFor: null, // session id shown in the details panel, or null
  keepersOpen: false,
  keeperViews: null, // list_keepers, cached; null until the first load
  keeperSettings: null,
  notes: [],
  notesOpen: false,
  notesExpanded: new Set(), // scratch folder ids (rel paths) expanded in the tree
  notesDragId: null, // id of the scratch entry currently being dragged
  workflows: [], // workflow items (plan → review → implement → PR pipeline)
  wfOpen: false,
  wfUnread: new Set(), // "project/slug" keys with unseen attention events
  wfDoneOpen: false, // DONE/ABANDONED sidebar group expanded
  wfSelecting: false, // the WORKFLOWS list shows checkboxes
  wfSelected: new Set(), // keys (`<project>/<slug>`) ticked for a bulk action
  wfSelectAnchor: null, // last key clicked, for shift-click ranges
  renaming: null, // session id with an open inline-rename input
  prevStatuses: new Map(), // session id -> status (attention transitions)
  // Follow-up prompts queued per session id (backend-owned; mirrored here for
  // the row badges). Refreshed with the session list and after every change.
  queued: {},
  unread: new Set(), // session ids with unseen attention events
  missingStreak: new Map(), // session id -> consecutive refreshes absent (ownership prune)
  // Persisted with workspaces in gui-state.json. optionMeta: ⌥ sends
  // Esc (Meta) in terminals; off = ⌥ always composes characters.
  settings: {
    theme: "clash-dark", // key into THEMES — drives the chrome and the terminals
    layout: "classic", // a SidebarLayout id (layout.js) — how the sidebar is arranged
    railStack: false, // Rail's Stack option: the right sidebar stacks its views
    workflowView: "workbench", // a WfOutline item view (wf-outline.js) — how an item tab is laid out
    defaultCwd: "",
    fontSize: 13,
    fontFamily: "SF Mono, Menlo, monospace",
    fontWeight: "normal", // 300 | normal | 500 | 600 | bold
    fontWeightBold: "bold",
    lineHeight: 1,
    letterSpacing: 0,
    scrollback: 10000,
    cursorStyle: "block", // block | bar | underline
    cursorInactiveStyle: "outline", // outline | block | bar | underline | none
    cursorWidth: 1, // bar-cursor thickness in px
    cursorBlink: false,
    minimumContrast: 1, // 1 = off; xterm's minimumContrastRatio
    brightBold: false, // draw bold text in bright colors
    scrollSpeed: 1, // lines per wheel notch (xterm scrollSensitivity)
    smoothScroll: 0, // ms; 0 = instant
    copyOnSelect: false,
    rightClickWord: true, // right-click selects the word under the pointer
    optionMeta: true,
    bellToast: false, // surface a terminal bell as an in-app toast
    linkOpen: "ask", // ask | embedded | external — how terminal links open
    notifications: true,
    titleAttention: true, // "clash (2!)" window title when sessions need input
    confirmKill: true, // confirm dialog before a kill (never for stash)
    refreshSecs: 2, // session-list poll cadence
    tuiTerminal: "", // last terminal picked for the TUI launcher ("" = auto)
    termShell: "", // last shell picked for in-app terminals ("" = $SHELL)
  },
  homeDir: "", // resolved at startup — last-resort new-session prefill
};

const $ = (id) => document.getElementById(id);

/// Swap a labelled button for a spinner ring and lock it while `work` runs.
/// Sibling of spinButton(), which spins an icon button's SVG instead.
///
/// The lock is load-bearing, not cosmetic: a second click on an in-flight
/// "Create draft PR" opens a second PR.
async function busyButton(btn, work) {
  if (!btn) return work();
  if (btn.dataset.busy) return;
  btn.dataset.busy = "1";
  const before = btn.getAttribute("class");
  btn.classList.add("busy");
  btn.disabled = true;
  try {
    return await work();
  } finally {
    // `work` often re-renders the bar, detaching this node; harmless to touch.
    delete btn.dataset.busy;
    btn.classList.remove("busy");
    restoreClassAttr(btn, before);
    btn.disabled = false;
  }
}

/// Put back a class attribute a state class was added to and removed from:
/// classList leaves `class=""` behind, which the classless-button look in
/// style.css does not match.
function restoreClassAttr(el, before) {
  if (before === null && !el.classList.length) el.removeAttribute("class");
}

/// Spin an icon button's glyph while an async task runs, so a click gives
/// immediate visible feedback. A minimum spin time keeps near-instant work
/// (e.g. re-listing scratches) perceptible; the class is always cleared, even
/// if the task throws. Reusable for any `.icon-btn` that fires async work.
async function spinButton(btn, work, minMs = 500) {
  if (!btn) return work();
  const before = btn.getAttribute("class");
  btn.classList.add("spinning");
  const start = performance.now();
  try {
    return await work();
  } finally {
    const wait = Math.max(0, minMs - (performance.now() - start));
    if (wait) await new Promise((r) => setTimeout(r, wait));
    btn.classList.remove("spinning");
    restoreClassAttr(btn, before);
  }
}

// ── SVG icon set ────────────────────────────────────────────────
// Feather-style stroke icons. Unicode glyphs render inconsistently
// across fonts; these inherit color via currentColor and scale crisply.

const ICONS = {
  radar:
    '<circle cx="12" cy="12" r="2"/><path d="M16.24 7.76a6 6 0 0 1 0 8.49"/><path d="M7.76 16.24a6 6 0 0 1 0-8.49"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/><path d="M4.93 19.07a10 10 0 0 1 0-14.14"/>',
  target: '<circle cx="12" cy="12" r="8"/><circle cx="12" cy="12" r="2"/><path d="M12 1v4M12 19v4M1 12h4M19 12h4"/>',
  clock: '<circle cx="12" cy="12" r="10"/><path d="M12 6v6l4 2"/>',
  pencil: '<path d="M17 3a2.828 2.828 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5L17 3z"/>',
  check: '<polyline points="20 6 9 17 4 12"/>',
  x: '<line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/>',
  pause: '<rect x="6" y="4" width="4" height="16"/><rect x="14" y="4" width="4" height="16"/>',
  info: '<circle cx="12" cy="12" r="10"/><line x1="12" y1="16" x2="12" y2="12"/><line x1="12" y1="8" x2="12.01" y2="8"/>',
  alert: '<path d="M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"/><line x1="12" y1="9" x2="12" y2="13"/><line x1="12" y1="17" x2="12.01" y2="17"/>',
  pr: '<circle cx="18" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><path d="M13 6h3a2 2 0 0 1 2 2v7"/><line x1="6" y1="9" x2="6" y2="21"/>',
  zap: '<polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/>',
  kebab: '<circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/><circle cx="5" cy="12" r="1"/>',
  plus: '<line x1="12" y1="5" x2="12" y2="19"/><line x1="5" y1="12" x2="19" y2="12"/>',
  minus: '<line x1="5" y1="12" x2="19" y2="12"/>',
  "arrow-left": '<line x1="19" y1="12" x2="5" y2="12"/><polyline points="12 19 5 12 12 5"/>',
  "arrow-right": '<line x1="5" y1="12" x2="19" y2="12"/><polyline points="12 5 19 12 12 19"/>',
  reload: '<polyline points="23 4 23 10 17 10"/><path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10"/>',
  "external-link": '<path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/><polyline points="15 3 21 3 21 9"/><line x1="10" y1="14" x2="21" y2="3"/>',
  copy: '<rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>',
  columns: '<rect x="3" y="3" width="18" height="18" rx="2"/><line x1="12" y1="3" x2="12" y2="21"/>',
  square: '<rect x="3" y="3" width="18" height="18" rx="2"/>',
  terminal: '<polyline points="4 17 10 11 4 5"/><line x1="12" y1="19" x2="20" y2="19"/>',
  search: '<circle cx="11" cy="11" r="8"/><line x1="21" y1="21" x2="16.65" y2="16.65"/>',
  folder:
    '<path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/>',
  file: '<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/>',
  chevron: '<polyline points="9 18 15 12 9 6"/>',
  "folder-open": '<path d="M2 19V5a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v2"/><path d="M2 19l2.6-7.1A2 2 0 0 1 6.5 10.5H21a1 1 0 0 1 .95 1.3l-2.3 7A2 2 0 0 1 17.75 20H3a1 1 0 0 1-1-1z"/>',
  "file-code": '<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><polyline points="10 12.5 8 14.5 10 16.5"/><polyline points="14 12.5 16 14.5 14 16.5"/>',
  "file-text": '<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="8" y1="13" x2="16" y2="13"/><line x1="8" y1="17" x2="13" y2="17"/>',
  "file-data": '<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><path d="M10 11.5c-1 0-1.5.5-1.5 1.4v.6c0 .6-.4 1-1 1 .6 0 1 .4 1 1v.6c0 .9.5 1.4 1.5 1.4"/><path d="M14 11.5c1 0 1.5.5 1.5 1.4v.6c0 .6.4 1 1 1-.6 0-1 .4-1 1v.6c0 .9-.5 1.4-1.5 1.4"/>',
  "file-image": '<rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="8.5" cy="8.5" r="1.5"/><polyline points="21 15 16 10 5 21"/>',
  "file-lock": '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>',
  "file-shell": '<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><polyline points="8 13 10.5 15 8 17"/><line x1="12" y1="17.5" x2="16" y2="17.5"/>',
  "file-config": '<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><circle cx="12" cy="15" r="2"/><path d="M12 11.5v1M12 17.5v1M8.5 15h1M14.5 15h1"/>',
  "file-archive": '<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="10" y1="10" x2="12" y2="10"/><line x1="12" y1="12" x2="10" y2="12"/><rect x="9.5" y="14" width="3" height="4" rx="1"/>',
  "file-test": '<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><path d="M10 11v3.5L7.8 18.4A1 1 0 0 0 8.7 20h6.6a1 1 0 0 0 .9-1.6L14 14.5V11"/><line x1="9.5" y1="11" x2="14.5" y2="11"/>',
  "file-git": '<circle cx="6" cy="18" r="2.5"/><circle cx="6" cy="6" r="2.5"/><circle cx="18" cy="9" r="2.5"/><path d="M6 8.5v7"/><path d="M18 11.5c0 3-3 3.5-9.5 5"/>',
  pin: '<line x1="12" y1="17" x2="12" y2="22"/><path d="M5 17h14v-1.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V6h1a2 2 0 0 0 0-4H8a2 2 0 0 0 0 4h1v4.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24z"/>',
  eye: '<path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"/><circle cx="12" cy="12" r="3"/>',
  "git-commit": '<circle cx="12" cy="12" r="4"/><line x1="1.05" y1="12" x2="7" y2="12"/><line x1="17.01" y1="12" x2="22.96" y2="12"/>',
  diff: '<path d="M12 3v10"/><path d="M7 8h10"/><path d="M7 19h10"/>',
  history: '<polyline points="1 4 1 10 7 10"/><path d="M3.51 15a9 9 0 1 0 2.13-9.36L1 10"/><polyline points="12 7 12 12 15 14"/>',
  wrap: '<line x1="3" y1="6" x2="21" y2="6"/><path d="M3 12h15a3 3 0 1 1 0 6h-4"/><polyline points="16 16 14 18 16 20"/><line x1="3" y1="18" x2="10" y2="18"/>',
  space: '<path d="M4 10v4h16v-4"/>',
  "file-plus": '<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="12" y1="18" x2="12" y2="12"/><line x1="9" y1="15" x2="15" y2="15"/>',
  "arrow-up": '<line x1="12" y1="19" x2="12" y2="5"/><polyline points="5 12 12 5 19 12"/>',
  "arrow-down": '<line x1="12" y1="5" x2="12" y2="19"/><polyline points="19 12 12 19 5 12"/>',
  expand: '<polyline points="7 15 12 20 17 15"/><polyline points="7 9 12 4 17 9"/>',
  collapse: '<polyline points="7 20 12 15 17 20"/><polyline points="7 4 12 9 17 4"/>',
  rows: '<line x1="4" y1="7" x2="20" y2="7"/><line x1="4" y1="12" x2="20" y2="12"/><line x1="4" y1="17" x2="20" y2="17"/>',
  sidebar: '<rect x="3" y="3" width="18" height="18" rx="2"/><line x1="9" y1="3" x2="9" y2="21"/>',
  "git-branch": '<line x1="6" y1="3" x2="6" y2="15"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M18 9a9 9 0 0 1-9 9"/>',
  annotate: '<line x1="3" y1="6" x2="7" y2="6"/><line x1="3" y1="12" x2="7" y2="12"/><line x1="3" y1="18" x2="7" y2="18"/><line x1="10" y1="6" x2="21" y2="6"/><line x1="10" y1="12" x2="18" y2="12"/><line x1="10" y1="18" x2="20" y2="18"/>',
  at: '<circle cx="12" cy="12" r="4"/><path d="M16 8v5a3 3 0 0 0 6 0v-1a10 10 0 1 0-3.92 7.94"/>',
  gear:
    '<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/>',
  download: '<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/>',
  monitor: '<rect x="2" y="3" width="20" height="14" rx="2"/><line x1="8" y1="21" x2="16" y2="21"/><line x1="12" y1="17" x2="12" y2="21"/>',
  bulb: '<path d="M9 18h6"/><path d="M10 22h4"/><path d="M12 2a7 7 0 0 0-4 12.74V16a1 1 0 0 0 1 1h6a1 1 0 0 0 1-1v-1.26A7 7 0 0 0 12 2z"/>',
  inbox:
    '<polyline points="22 12 16 12 14 15 10 15 8 12 2 12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/>',
};

function svgIcon(name, size = 15) {
  const body = ICONS[name];
  if (!body) return "";
  return `<svg viewBox="0 0 24 24" width="${size}" height="${size}" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;
}

/// Swap the static buttons' unicode glyphs for SVG icons at boot.
function applyStaticIcons() {
  const map = {
    "new-ws-btn": "plus",
    "new-note-btn": "plus",
    "new-wf-btn": "plus",
    "split-btn": "columns",
    "unsplit-btn": "square",
    "details-btn": "info",
    "new-term-btn": "terminal",
  };
  for (const [id, name] of Object.entries(map)) {
    const el = $(id);
    if (el) el.innerHTML = svgIcon(name);
  }
  // The toolbar's place already says "every session"; the tooltip names it.
  $("stash-all-btn").innerHTML = svgIcon("pause", 13);
  // Labeled launcher, not a bare glyph — it must read as "click to get
  // the TUI" next to the GUI badge, not as a mystery toolbar icon.
  $("tui-btn").innerHTML = `${svgIcon("terminal", 12)}<span>TUI</span>`;
  renderInboxBadge();
}

// ── In-app dialogs ──────────────────────────────────────────────
// wry's WKWebView does not implement native alert/confirm/prompt —
// they silently return undefined — so modal equivalents are built in-page.

/// Click-outside dismissal for a modal, wired so that releasing a
/// text-selection drag over the scrim does not count as clicking it.
/// `click` fires on the nearest common ancestor of the mousedown and mouseup
/// targets, so drag-selecting inside a field and releasing past the box edge
/// targets the backdrop itself — indistinguishable from a real outside click,
/// which cancelled the dialog mid-edit. Press *and* release must both land on
/// the backdrop, which mousedown/mouseup can tell apart and click cannot.
/// `hits` widens what counts as the scrim (the tour also treats its ring).
function wireBackdropDismiss(backdrop, dismiss, hits = (t) => t === backdrop) {
  let pressedScrim = false;
  backdrop.addEventListener("mousedown", (e) => {
    pressedScrim = hits(e.target);
  });
  backdrop.addEventListener("mouseup", (e) => {
    const outside = pressedScrim && hits(e.target);
    pressedScrim = false;
    if (outside) dismiss();
  });
}

function uiDialog({
  message,
  input = null,
  okLabel = "OK",
  cancelable = true,
  danger = false,
  multiline = false,
  browse = false,
  browseFilters = null,
}) {
  return new Promise((resolve) => {
    const cancelValue = input !== null ? null : false;
    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = document.createElement("div");
    box.className = "dialog-box";
    const msg = document.createElement("p");
    msg.textContent = message;
    box.appendChild(msg);
    let field = null;
    if (input !== null) {
      // A pasted plan is many lines: same dialog, textarea instead of input,
      // and Enter types a newline (⌘/Ctrl+Enter submits — see keydown below).
      field = document.createElement(multiline ? "textarea" : "input");
      if (!multiline) field.type = "text";
      else field.rows = 14;
      field.value = input;
      field.spellcheck = false;
      if (browse && !multiline) {
        // Every path prompt gets the native picker, whether it names a
        // directory (`browse: true` / `"dir"`) or a file (`browse: "file"`) —
        // typing an absolute path from memory is the fallback, not the only
        // way in.
        const wantsFile = browse === "file";
        const row = document.createElement("div");
        row.className = "input-with-btn";
        row.appendChild(field);
        const pick = document.createElement("button");
        pick.type = "button";
        pick.className = "icon-btn";
        pick.title = wantsFile ? "Browse for a file" : "Browse for a directory";
        pick.innerHTML = svgIcon(wantsFile ? "file" : "folder", 14);
        pick.onclick = async () => {
          const picked = wantsFile
            ? await pickFile(field.value, message, browseFilters)
            : await pickDirectory(field.value, message);
          if (picked) field.value = picked;
          field.focus();
        };
        row.appendChild(pick);
        box.appendChild(row);
      } else {
        box.appendChild(field);
      }
    }
    const actions = document.createElement("div");
    actions.className = "modal-actions";
    const ok = document.createElement("button");
    ok.textContent = okLabel;
    ok.className = danger ? "danger-primary" : "primary";
    if (cancelable) {
      const cancel = document.createElement("button");
      cancel.textContent = "Cancel";
      cancel.onclick = () => done(cancelValue);
      actions.appendChild(cancel);
    }
    actions.appendChild(ok);
    box.appendChild(actions);
    backdrop.appendChild(box);
    // Native browser webviews paint over the DOM and would hide the
    // dialog — drop them while it's up; fitAll() brings them back.
    if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
    document.body.appendChild(backdrop);
    const done = (val) => {
      backdrop.remove();
      resolve(val);
      if (typeof fitAll === "function") fitAll();
    };
    ok.onclick = () => done(input !== null ? field.value : true);
    if (cancelable) wireBackdropDismiss(backdrop, () => done(cancelValue));
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Enter" && (!multiline || e.metaKey || e.ctrlKey))
        done(input !== null ? field.value : true);
      else if (e.key === "Escape" && cancelable) done(cancelValue);
    });
    setTimeout(() => (field || ok).focus(), 0);
  });
}

const uiConfirm = (message, okLabel = "Confirm") =>
  uiDialog({ message, okLabel, danger: true });
/// Confirm a single-session kill, unless the user turned that prompt off in
/// Settings. Batch kills (`massKill`) always ask — one click taking out several
/// sessions is a different order of mistake.
const confirmKillSession = (message, okLabel = "Kill") =>
  state.settings.confirmKill ? uiConfirm(message, okLabel) : Promise.resolve(true);
const uiPrompt = (message, def = "") => uiDialog({ message, input: def });
/// Prompt for a directory: text field plus the native folder picker.
const uiPathPrompt = (message, def = "") =>
  uiDialog({ message, input: def, browse: true });
/// Prompt for a file path: text field plus the native file picker. `filters` is
/// tauri-plugin-dialog's `[{ name, extensions }]`; omit it for "any file".
const uiFilePrompt = (message, def = "", filters = null) =>
  uiDialog({ message, input: def, browse: "file", browseFilters: filters });
const uiAlert = (message) => uiDialog({ message, cancelable: false });
/// Multi-line prompt for text that doesn't fit one line (a pasted plan).
const uiTextPrompt = (message, def = "", okLabel = "OK") =>
  uiDialog({ message, input: def, multiline: true, okLabel });

/// A modal that picks **several** entries from a list: an all/none toggle
/// over scrollable checkbox rows, each with a label and a dim detail line.
/// Resolves to the array of picked values, or null when cancelled.
///
/// The sibling of `uiListChoice` for questions whose honest answer is a set
/// rather than one entry — "which of this item's pull requests". A one-or-all
/// list could not express "these two of the four", which is the normal shape
/// of a multi-repo change where three repos are ready and one is not.
///
/// An empty selection is not an answer, so the confirm button stays disabled
/// until something is checked; that is what lets the dialog open with a
/// deliberate default (often just the primary) without also making "confirm
/// immediately" mean "act on nothing".
/// `allowNone` makes an empty selection an answer (resolves `[]`). An item
/// with `disabled: true` is shown — with its detail saying why — but can never
/// be ticked, and the all/none toggle leaves it alone.
function uiCheckChoice({
  message,
  detail = null,
  items,
  allLabel = "All",
  okLabel = "OK",
  allowNone = false,
}) {
  return new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = document.createElement("div");
    box.className = "dialog-box";
    const msg = document.createElement("p");
    msg.textContent = message;
    box.appendChild(msg);
    if (detail !== null) {
      const d = document.createElement("p");
      d.className = "dialog-detail";
      d.textContent = detail;
      box.appendChild(d);
    }
    const done = (val) => {
      backdrop.remove();
      resolve(val);
      if (typeof fitAll === "function") fitAll();
    };

    const list = document.createElement("div");
    list.className = "dialog-list check-list";
    // The all/none row is a row of the list, not a button beside it: it is
    // the answer people want most often on a multi-repo item, and a checkbox
    // that mirrors the rows below it also *shows* the current state.
    const allRow = document.createElement("label");
    allRow.className = "dialog-list-row check-all";
    const allBox = document.createElement("input");
    allBox.type = "checkbox";
    const allText = document.createElement("div");
    allText.className = "dialog-list-label";
    allText.textContent = allLabel;
    allRow.append(allBox, allText);
    list.appendChild(allRow);

    const boxes = [];
    for (const it of items) {
      const row = document.createElement("label");
      row.className = "dialog-list-row";
      const cb = document.createElement("input");
      cb.type = "checkbox";
      cb.disabled = !!it.disabled;
      cb.checked = !it.disabled && !!it.checked;
      if (it.disabled) row.classList.add("disabled");
      const text = document.createElement("div");
      text.className = "dialog-list-text";
      const label = document.createElement("div");
      label.className = "dialog-list-label";
      label.textContent = it.label;
      text.appendChild(label);
      if (it.detail) {
        const d = document.createElement("div");
        d.className = "dialog-list-detail";
        d.textContent = it.detail;
        text.appendChild(d);
      }
      row.append(cb, text);
      list.appendChild(row);
      boxes.push({ cb, value: it.value });
    }
    box.appendChild(list);

    const actions = document.createElement("div");
    actions.className = "modal-actions";
    const cancel = document.createElement("button");
    cancel.textContent = "Cancel";
    cancel.onclick = () => done(null);
    const ok = document.createElement("button");
    ok.className = "primary";
    const picked = () => boxes.filter((b) => b.cb.checked).map((b) => b.value);
    const pickable = boxes.filter((b) => !b.cb.disabled);
    allBox.disabled = !pickable.length;
    const sync = () => {
      const n = picked().length;
      allBox.checked = n > 0 && n === pickable.length;
      // Neither all nor none: say so on the box rather than reading as "none".
      allBox.indeterminate = n > 0 && n < pickable.length;
      ok.disabled = n === 0 && !allowNone;
      ok.textContent = n > 1 ? `${okLabel} (${n})` : okLabel;
    };
    allBox.onchange = () => {
      const on = allBox.checked;
      for (const b of pickable) b.cb.checked = on;
      sync();
    };
    for (const b of boxes) b.cb.onchange = sync;
    ok.onclick = () => {
      const sel = picked();
      if (sel.length || allowNone) done(sel);
    };
    actions.append(cancel, ok);
    box.appendChild(actions);
    sync();

    backdrop.appendChild(box);
    // Native browser webviews paint over the DOM and would hide the dialog —
    // drop them while it's up; fitAll() (in done) brings them back.
    if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
    document.body.appendChild(backdrop);
    wireBackdropDismiss(backdrop, () => done(null));
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done(null);
      // Enter confirms, but only a selection that exists — the same rule the
      // button follows.
      else if (e.key === "Enter" && !ok.disabled) ok.onclick();
    });
    setTimeout(() => ok.focus(), 0);
  });
}

/// A modal that picks one entry from a (possibly long) list: scrollable
/// rows with a label and an optional dim detail line. Resolves to the
/// picked value, or null when cancelled. Use this instead of uiChoice when
/// the options are data (repos, branches…) rather than 2-3 actions.
function uiListChoice({ message, items }) {
  return new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = document.createElement("div");
    box.className = "dialog-box";
    const msg = document.createElement("p");
    msg.textContent = message;
    box.appendChild(msg);
    const done = (val) => {
      backdrop.remove();
      resolve(val);
      if (typeof fitAll === "function") fitAll();
    };
    const list = document.createElement("div");
    list.className = "dialog-list";
    for (const it of items) {
      const row = document.createElement("div");
      row.className = "dialog-list-row";
      const label = document.createElement("div");
      label.className = "dialog-list-label";
      label.textContent = it.label;
      row.appendChild(label);
      if (it.detail) {
        const d = document.createElement("div");
        d.className = "dialog-list-detail";
        d.textContent = it.detail;
        row.appendChild(d);
      }
      row.onclick = () => done(it.value);
      list.appendChild(row);
    }
    box.appendChild(list);
    const actions = document.createElement("div");
    actions.className = "modal-actions";
    const cancel = document.createElement("button");
    cancel.textContent = "Cancel";
    cancel.onclick = () => done(null);
    actions.appendChild(cancel);
    box.appendChild(actions);
    backdrop.appendChild(box);
    if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
    document.body.appendChild(backdrop);
    wireBackdropDismiss(backdrop, () => done(null));
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done(null);
    });
    setTimeout(() => cancel.focus(), 0);
  });
}

/// A modal that asks the user to pick one of several labeled actions.
/// `choices` is [{ label, value, primary? }]; resolves to the chosen value,
/// or null if cancelled. `detail` renders on its own line under the message
/// (used to show the URL being opened, wrapped so long links don't overflow).
function uiChoice({ message, detail = null, choices }) {
  return new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = document.createElement("div");
    box.className = "dialog-box";
    const msg = document.createElement("p");
    msg.textContent = message;
    box.appendChild(msg);
    if (detail !== null) {
      const d = document.createElement("p");
      d.className = "dialog-detail";
      d.textContent = detail;
      box.appendChild(d);
    }
    const actions = document.createElement("div");
    actions.className = "modal-actions";
    const done = (val) => {
      backdrop.remove();
      resolve(val);
      if (typeof fitAll === "function") fitAll();
    };
    const cancel = document.createElement("button");
    cancel.textContent = "Cancel";
    cancel.onclick = () => done(null);
    actions.appendChild(cancel);
    let firstBtn = null;
    for (const c of choices) {
      const b = document.createElement("button");
      b.textContent = c.label;
      if (c.primary) b.className = "primary";
      if (c.title) b.title = c.title;
      // Shown but greyed: a choice that exists and can't be taken right now
      // (a binary that isn't installed) says why, rather than vanishing.
      b.disabled = !!c.disabled;
      b.onclick = () => done(c.value);
      actions.appendChild(b);
      if (!c.disabled && (!firstBtn || c.primary)) firstBtn = b;
    }
    box.appendChild(actions);
    backdrop.appendChild(box);
    // Native browser webviews paint over the DOM and would hide the dialog —
    // drop them while it's up; fitAll() (in done) brings them back.
    if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
    document.body.appendChild(backdrop);
    // The dialog box is fixed-width and buttons never shrink below their
    // label, so wordy or numerous choices overflow the row (the skills-update
    // popup's three labeled options did). Once mounted, measure; on overflow
    // stack the buttons full-width, choices first, Cancel last. Summed widths,
    // not scrollWidth: flex-end rows overflow past the *left* edge, which
    // scrollWidth does not count.
    const needed = [...actions.children].reduce(
      (w, b) => w + b.offsetWidth + 8,
      -8
    );
    if (needed > actions.clientWidth) {
      actions.classList.add("stacked");
      actions.appendChild(cancel);
    }
    wireBackdropDismiss(backdrop, () => done(null));
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done(null);
    });
    setTimeout(() => firstBtn && firstBtn.focus(), 0);
  });
}

/// Open a URL from terminal output per the "Open links" setting: inside the
/// embedded browser panel, in the system browser, or (default) by asking each
/// time. The per-open prompt is the requested behavior — a link could belong
/// in either place, so let the user choose at click time.
/// Where a link should open: the `linkOpen` setting, asking when it says
/// `ask`. Returns "embedded" | "external", or null when the human dismissed
/// the question.
///
/// Its own function because *every* link in the app has to route through this
/// one decision. Half the URL-opening sites used to call `openBrowserTab`
/// directly — the workflow PR buttons among them — so the setting worked for
/// terminal links and was silently ignored everywhere else.
async function resolveLinkMode(detail) {
  const mode = state.settings.linkOpen;
  if (mode === "embedded" || mode === "external") return mode;
  return await uiChoice({
    message: "Open link",
    detail,
    choices: [
      { label: "In clash", value: "embedded", primary: true },
      { label: "System browser", value: "external" },
    ],
  });
}

const openExternal = (uri) => invoke("open_external", { url: uri }).catch(() => {});

async function openLink(uri) {
  // Non-http(s) schemes (mailto:, tel:, file:, …) can't render in the panel —
  // always hand them to the OS regardless of the setting.
  if (!/^https?:\/\//.test(uri)) return openExternal(uri);
  const mode = await resolveLinkMode(uri);
  if (mode === "embedded") openBrowserTab(uri, "split");
  else if (mode === "external") openExternal(uri);
}

/// Open several links as one action — an item's pull requests, typically.
///
/// One decision for the batch: asking per URL would pop the same question
/// three times for one click. Embedded keeps the layout rule that made the
/// multi-PR open usable — the first takes a split pane, the rest land as
/// background tabs, and PRs already open are left where they are rather than
/// duplicated (background mode never dedupes, which is correct for its other
/// caller, in-page `window.open`).
async function openLinks(uris, detail) {
  const list = [...new Set((uris || []).filter(Boolean))];
  if (!list.length) return;
  if (list.length === 1) return openLink(list[0]);
  const mode = await resolveLinkMode(detail || `${list.length} links`);
  if (!mode) return;
  if (mode === "external") {
    for (const uri of list) await openExternal(uri);
    return;
  }
  const w = ws();
  const alreadyOpen = new Set(
    [...state.open.entries()]
      .filter(([id, e]) => e.kind === "browser" && w.sessions.includes(id))
      .map(([, e]) => e.url)
  );
  list.forEach((uri, i) => {
    // A non-http link can't render in the panel whatever the mode says.
    if (!/^https?:\/\//.test(uri)) openExternal(uri);
    else if (i === 0) openBrowserTab(uri, "split"); // split-mode dedupes itself
    else if (!alreadyOpen.has(uri)) openBrowserTab(uri, "background");
  });
}

/// The active workspace.
function ws() {
  return state.workspaces[state.activeWs];
}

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
      browserTabs.push({ id, url: e.url, name: e.name, renamed: !!e.renamed });
    } else if (
      id === "view:wfboard" ||
      id === "view:wfprs" ||
      id === "view:skills" ||
      id === "view:keepers" ||
      id === "view:insights" ||
      id.startsWith("view:keeper:") ||
      id.startsWith("view:workflow:")
    ) {
      // Workflow tabs are recreatable from their key alone (files on disk);
      // persist the name + active sub-view so restore lands where we were.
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
    // Inbox rows snoozed until they change or for an hour (attention.js).
    inbox: { snoozes: inboxSnoozes },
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

function applyWorkspacesData(data, { migratable = false } = {}) {
  if (!data) return false;
  // Same first-source-wins rule as settings: disk before localStorage.
  if (data.sidebar && typeof data.sidebar === "object" && !savedSidebar) {
    savedSidebar = data.sidebar;
  }
  if (data.tour && data.tour.seen) tourSeen = true;
  if (data.tour && data.tour.itemSeen) itemTourSeen = true;
  if (data.inbox) inboxSnoozes = normalizeSnoozes(data.inbox.snoozes);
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

/// Restore sessions referenced by saved workspace panes. Running sessions
/// re-attach immediately; stashed sessions reopen as deferred tabs that
/// resume (claude --resume) only when first focused/clicked. Sessions that
/// no longer exist on disk are cleared from their slots.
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
        // Workflow tabs are rebuilt from disk state; other view tabs
        // (conversation / subagents / session diff) keep the historical
        // drop-on-restart behavior.
        if (
          sid === "view:wfboard" ||
          sid === "view:wfprs" ||
          sid === "view:skills" ||
          sid === "view:keepers" ||
          sid.startsWith("view:keeper:") ||
          sid.startsWith("view:workflow:")
        ) {
          state.activeWs = wi;
          w.focused = pi;
          restoreWorkflowTab(sid, pendingWorkflowTabs.find((t) => t && t.id === sid));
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
      close.title = "Close workspace and kill its sessions (⌘⇧W)";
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
            label: `Kill all ${ids.length} session${ids.length === 1 ? "" : "s"}…`,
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
/// follows its session (`view:conv:<sid>` lives wherever `<sid>` does).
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
      `Close workspace "${w.name}" and kill its ${sessions.length} session${
        sessions.length === 1 ? "" : "s"
      }? They are removed from clash, not moved to another workspace.`,
      "Close and kill"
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
  if (failed) uiAlert(`${failed} of ${sessions.length} sessions could not be killed.`);
  refreshSessions();
}

// ── Session helpers ─────────────────────────────────────────────

// A session is "actively working" when a turn is in flight — its newest
// conversation id may not be persisted to disk yet, so restarting it would
// lose the exchange. Reload deliberately skips these (see `reloadSession`).
const WORKING_STATUSES = new Set(["Thinking", "Prompting", "Waiting", "Starting"]);
function isActivelyWorking(s) {
  return WORKING_STATUSES.has(s.status);
}

// Subsequence fuzzy match: every char of q appears in order in hay.
function fuzzyMatch(q, hay) {
  q = q.toLowerCase();
  hay = (hay || "").toLowerCase();
  if (hay.includes(q)) return true;
  let i = 0;
  for (const c of hay) {
    if (c === q[i]) i++;
    if (i === q.length) return true;
  }
  return false;
}

function visibleSessions() {
  if (!state.query) return state.sessions;
  return state.sessions.filter((s) =>
    fuzzyMatch(
      state.query,
      `${displayName(s)} ${s.git_branch} ${s.worktree_project || s.project} ${s.summary}`
    )
  );
}

// ── Sidebar ─────────────────────────────────────────────────────

/// A small ✕ button for a section header that mass-kills `ids` after one
/// confirmation. `what` is the pluralized noun phrase shown in the dialog.
function sectionKillAllButton(ids, what, title) {
  const btn = document.createElement("button");
  btn.className = "icon-btn mini danger";
  btn.innerHTML = svgIcon("x", 13);
  btn.title = title;
  btn.onclick = (ev) => {
    ev.stopPropagation();
    massKill(ids, what);
  };
  return btn;
}

/// A small ⟳ button for a section header that hot-reloads every session in
/// the group (skipping any that are actively working) after one confirm.
function sectionReloadAllButton(ids, what, title) {
  const btn = document.createElement("button");
  btn.className = "icon-btn mini";
  btn.innerHTML = svgIcon("reload", 13);
  btn.title = title;
  btn.onclick = (ev) => {
    ev.stopPropagation();
    reloadAll(ids, what);
  };
  return btn;
}

function renderStatusSections(list, items) {
  const sections = { ACTIVE: [], FAILED: [], STASHED: [], DONE: [] };
  for (const s of items) sections[sectionOf(s)].push(s);
  for (const [label, group] of Object.entries(sections)) {
    if (group.length === 0) continue;
    const header = document.createElement("div");
    header.className = "section-label";
    header.innerHTML = `${label}<span class="count">${group.length}</span>`;
    // Every status section gets a kill-all on its header: one confirmation
    // clears the whole group instead of one kebab menu per row.
    const noun = label.toLowerCase();
    const ids = group.map((s) => s.id);
    const plural = `${noun} session${group.length === 1 ? "" : "s"}`;
    header.appendChild(
      sectionReloadAllButton(
        ids,
        plural,
        `Reload all ${noun} sessions on the latest agent binary (skips any still working)`
      )
    );
    header.appendChild(
      sectionKillAllButton(ids, plural, `Kill all ${noun} sessions`)
    );
    list.appendChild(header);
    for (const s of group) list.appendChild(sessionItem(s));
  }
}

function renderExternalSection(list, items) {
  if (!items.length) return;
  const header = document.createElement("div");
  header.className = "section-label external";
  header.innerHTML = `⚡ EXTERNAL<span class="count">${items.length}</span>`;
  header.title = "Agent processes (Claude Code / OMP / Hermes) running outside clash — click to take over and attach";
  // Kill every associated (wild) claude process at once — each row's
  // dynamically-associated PID is signalled, same as a per-row kill.
  header.appendChild(
    sectionKillAllButton(
      items.map((s) => s.id),
      `associated claude process${items.length === 1 ? "" : "es"}`,
      "Kill all associated claude processes"
    )
  );
  list.appendChild(header);
  for (const s of items) list.appendChild(sessionItem(s));
}

function renderSidebar() {
  sidebarPaintKey = sidebarKey();
  const list = $("session-list");
  list.innerHTML = "";

  const visible = visibleSessions();
  // External (wild) claudes are segregated at the bottom, like the TUI's
  // EXTERNAL section — never interleaved with clash-managed rows.
  const wild = visible.filter((s) => s.source === "Wild");
  const managed = visible.filter((s) => s.source !== "Wild");

  if (state.query) {
    // Searching: global, across all workspaces. Items owned by another
    // workspace carry a ⌘n badge; clicking switches there and opens.
    renderStatusSections(list, managed);
    renderExternalSection(list, wild);
  } else {
    // Scoped: the active workspace's sessions, then sessions no
    // workspace has claimed yet. Other workspaces' sessions live in
    // their own workspace (switch via chips / ⌘1-9 / search).
    const mine = managed.filter((s) => ws().sessions.includes(s.id));
    // Keepers belong to clash rather than a workspace: unowned, they are
    // listed in the KEEPERS section, never as UNASSIGNED.
    const unassigned = managed.filter((s) => !s.keeper && !startedByKeeper(s, state.keeperViews) && sessionWorkspace(s.id) === -1);
    renderStatusSections(list, mine);
    if (unassigned.length) {
      const header = document.createElement("div");
      header.className = "section-label unassigned";
      header.innerHTML = `UNASSIGNED<span class="count">${unassigned.length}</span>`;
      header.title = "Not in any workspace — opening one claims it for this workspace";
      const ids = unassigned.map((s) => s.id);
      const plural = `unassigned session${unassigned.length === 1 ? "" : "s"}`;
      header.appendChild(
        sectionReloadAllButton(
          ids,
          plural,
          "Reload all unassigned sessions on the latest agent binary (skips any still working)"
        )
      );
      header.appendChild(
        sectionKillAllButton(ids, plural, "Kill all unassigned sessions")
      );
      list.appendChild(header);
      for (const s of unassigned) list.appendChild(sessionItem(s));
    }
    renderExternalSection(list, wild);
    if (mine.length === 0 && unassigned.length === 0 && wild.length === 0) {
      const empty = document.createElement("div");
      empty.className = "list-empty";
      empty.textContent = "no sessions in this workspace — / to search all";
      list.appendChild(empty);
    }
  }

  const scoped = state.query ? visible.length : null;
  const n = state.sessions.length;
  $("session-count").textContent =
    scoped !== null
      ? `${scoped} match${scoped === 1 ? "" : "es"}`
      : `${n} session${n === 1 ? "" : "s"}`;
}

function sessionItem(s) {
  const wild = s.source === "Wild";
  const item = document.createElement("div");
  item.className =
    "session-item" +
    (s.id === state.activeTab ? " selected" : "") +
    (wild ? " wild" : "");
  // Wild claudes are owned by another process — clicking takes over
  // (one confirm: kill the outside process, resume its conversation
  // here, terminal opens). Synthetic PID-only rows (no conversation on
  // disk yet) fall back to details.
  item.onclick = () =>
    wild
      ? s.id.startsWith("wild-pid-")
        ? showDetails(s.id)
        : adoptWild(s)
      : openSession(s.id);

  const ring = document.createElement("div");
  ring.className = "status-ring " + statusClass(s);

  const meta = document.createElement("div");
  meta.className = "session-meta";

  const name = document.createElement("div");
  name.className = "session-name";
  if (state.renaming === s.id) {
    const input = document.createElement("input");
    input.value = s.name || "";
    input.onclick = (ev) => ev.stopPropagation();
    input.onkeydown = async (ev) => {
      if (ev.key === "Enter") {
        const v = input.value.trim();
        state.renaming = null;
        if (v) {
          try {
            await invoke("rename_session", { sessionId: s.id, name: v });
          } catch (e) {
            console.error("rename failed:", e);
          }
        }
        refreshSessions();
      } else if (ev.key === "Escape") {
        state.renaming = null;
        renderSidebar();
      }
    };
    input.onblur = () => {
      if (state.renaming === s.id) {
        state.renaming = null;
        renderSidebar();
      }
    };
    name.appendChild(input);
    setTimeout(() => input.focus(), 0);
  } else {
    name.textContent = displayName(s);
    name.ondblclick = (ev) => {
      ev.stopPropagation();
      startRename(s.id);
    };
  }

  const sub = document.createElement("div");
  sub.className = "session-sub";
  const st = statusInfo(s);
  const stLabel = document.createElement("span");
  stLabel.className = `status-label ${st.cls}`;
  stLabel.textContent = `${st.icon} ${st.label}`;
  const badge = AGENT_BADGES[s.agent] || AGENT_BADGES.claude;
  const agentBadge = document.createElement("span");
  agentBadge.className = "agent-badge";
  agentBadge.textContent = badge.short;
  agentBadge.title = badge.title;
  sub.appendChild(agentBadge);
  if (s.keeper) {
    const kb = document.createElement("span");
    kb.className = "keeper-badge";
    kb.textContent = "◉";
    kb.title = "A keeper — clash wakes it and stashes it when idle (◉ Keepers view)";
    sub.appendChild(kb);
  }
  const startedBy = startedByKeeper(s, state.keeperViews);
  if (startedBy) {
    const kb = document.createElement("span");
    kb.className = "keeper-badge";
    kb.textContent = "◉→";
    kb.title = `Started by the keeper ${(keeperViewById(startedBy) || { keeper: { name: startedBy } }).keeper.name}`;
    sub.appendChild(kb);
  }
  sub.appendChild(stLabel);
  // Queued follow-ups: the whole point is to be visible while the session is
  // busy, which is exactly when you are looking at this list and not at the
  // terminal.
  const queuedCount = (state.queued[s.id] || []).length;
  if (queuedCount) {
    const chip = document.createElement("span");
    chip.className = "queued-chip";
    chip.textContent = `⧖${queuedCount}`;
    chip.title = `${queuedCount} follow-up${
      queuedCount === 1 ? "" : "s"
    } queued — delivered when this session is next idle. Click to review.`;
    chip.onclick = (ev) => {
      ev.stopPropagation();
      reviewFollowUps(s);
    };
    sub.appendChild(chip);
  }
  const owner = sessionWorkspace(s.id);
  if (owner >= 0 && owner !== state.activeWs) {
    const wsBadge = document.createElement("span");
    wsBadge.className = "ws-badge";
    wsBadge.textContent = `⌘${owner + 1} ${state.workspaces[owner].name}`;
    wsBadge.title = "Owned by another workspace — click opens it there";
    sub.appendChild(wsBadge);
  }
  const pr = state.prUrls.get(s.id);
  if (pr) {
    const chip = document.createElement("span");
    chip.className = "pr-chip";
    chip.textContent = `⇄ PR #${pr.split("/").pop()}`;
    chip.title = `${pr} — click to open in the browser panel`;
    chip.onclick = (ev) => {
      ev.stopPropagation();
      openLink(pr);
    };
    sub.appendChild(chip);
  }
  if (s.git_branch) {
    const branch = document.createElement("span");
    branch.className = "branch";
    branch.textContent = s.git_branch;
    sub.appendChild(branch);
  }
  const proj = document.createElement("span");
  proj.className = "proj";
  proj.textContent = s.worktree_project || s.project;
  sub.appendChild(proj);

  meta.appendChild(name);
  meta.appendChild(sub);

  if (state.unread.has(s.id)) {
    const dot = document.createElement("div");
    dot.className = "unread-dot";
    dot.title = "Needs attention";
    meta.querySelector(".session-name").appendChild(dot);
  }

  // A single kebab replaces the row of hover buttons — every action
  // lives in the same menu UI as the tab/workspace context menus.
  // Right-clicking the row opens it too.
  const actions = document.createElement("div");
  actions.className = "session-actions";
  // Reload: restart this session on the latest Claude, resuming its
  // conversation. Wild (externally-owned) rows have nothing for us to
  // restart — take-over is their action instead.
  if (!wild) {
    const reload = document.createElement("button");
    reload.innerHTML = svgIcon("reload", 14);
    reload.title = "Reload — restart on the latest agent binary, resuming the conversation";
    reload.onclick = (ev) => {
      ev.stopPropagation();
      reloadSessionInteractive(s);
    };
    actions.appendChild(reload);
  }
  const kebab = document.createElement("button");
  kebab.innerHTML = svgIcon("kebab", 16);
  kebab.title = "Actions";
  kebab.onclick = (ev) => {
    ev.stopPropagation();
    const r = kebab.getBoundingClientRect();
    sessionMenu(s, r.left, r.bottom + 4);
  };
  actions.appendChild(kebab);
  item.oncontextmenu = (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    sessionMenu(s, ev.clientX, ev.clientY);
  };

  item.appendChild(ring);
  item.appendChild(meta);
  item.appendChild(actions);
  return item;
}

/// Sidebar session action menu (kebab button / right-click on the row).
function sessionMenu(s, x, y) {
  const pr = state.prUrls.get(s.id);
  showContextMenu(x, y, [
    { label: "Rename session…", icon: "pencil", action: () => startRename(s.id) },
    { label: "Details", icon: "info", action: () => showDetails(s.id) },
    ...(s.source !== "Wild"
      ? [
          {
            label: "Reload (restart on latest agent binary)",
            icon: "reload",
            action: () => reloadSessionInteractive(s),
          },
        ]
      : []),
    ...(pr
      ? [{ label: `Open PR #${pr.split("/").pop()}`, icon: "pr", action: () => openLink(pr) }]
      : []),
    ...(s.source === "Wild" && !s.id.startsWith("wild-pid-")
      ? [{ label: "Take over wild claude", icon: "zap", action: () => adoptWild(s) }]
      : []),
    // A wild row's id is the process's, not a session's — take it over first.
    ...(s.source !== "Wild" ? [null, ...moveToWorkspaceItems(s.id)] : []),
    null,
    ...(s.is_running
      ? [
          {
            label: "Queue follow-up…",
            icon: "pencil",
            action: () => queueFollowUp(s),
          },
        ]
      : []),
    ...((state.queued[s.id] || []).length
      ? [
          {
            label: `Cancel a queued follow-up… (${(state.queued[s.id] || []).length})`,
            icon: "x",
            action: () => reviewFollowUps(s),
          },
        ]
      : []),
    ...(s.is_running
      ? [
          {
            label: "Stash (stop, keep resumable)",
            icon: "pause",
            action: async () => {
              await invoke("stash_session", { sessionId: s.id }).catch(console.error);
              dropTerminal(s.id);
              refreshSessions();
            },
          },
        ]
      : []),
    {
      label: "Kill session…",
      icon: "alert",
      danger: true,
      action: async () => {
        if (!(await confirmKillSession(`Kill session "${displayName(s)}"?`))) return;
        await invoke("kill_session", { sessionId: s.id }).catch(console.error);
        dropTerminal(s.id);
        refreshSessions();
      },
    },
  ]);
}

// ── Queued follow-up prompts ────────────────────────────────────
// Type the next instruction while the agent is still working; the backend
// delivers it to the PTY the moment that session is idle at its input prompt
// (`clash::application::prompt_queue` owns the decision and the safety rules).
// The queue lives in the backend — this is a mirror for the row badges, so a
// delivery by the backend can never leave the UI claiming something is still
// pending.

/// Pull the whole queue map. `repaint` is false on the session-poll path,
/// where the caller repaints everything a moment later anyway.
async function refreshQueuedPrompts({ repaint = true } = {}) {
  try {
    state.queued = await invoke("list_queued_prompts");
  } catch (e) {
    console.error("list_queued_prompts failed:", e);
    return;
  }
  if (repaint) {
    renderSidebar();
    syncInbox();
  }
}

/// Compose a follow-up for one session. Multi-line by construction: this text
/// becomes a message to Claude, and a single-line field would make a prompt
/// with a list in it impossible to write (the change-request composer learned
/// the same lesson).
async function queueFollowUp(s) {
  const pending = (state.queued[s.id] || []).length;
  const text = await uiTextPrompt(
    `Follow-up for “${displayName(s)}” — delivered when this session is next idle` +
      (pending ? ` (${pending} already queued)` : ""),
    "",
    "Queue"
  );
  if (text === null) return;
  try {
    const n = await invoke("queue_prompt", { sessionId: s.id, text });
    flashToast(`Follow-up queued (${n}) — delivers when the session goes idle`);
  } catch (e) {
    uiAlert(`Queue failed: ${e}`);
  }
  await refreshQueuedPrompts();
}

/// Review what is queued for a session and drop one entry. Cancelling by
/// position is why the list is worth showing at all: with three queued you
/// want to remove the second, not start over.
async function reviewFollowUps(s) {
  const pending = state.queued[s.id] || [];
  if (!pending.length) {
    flashToast("No follow-ups queued for this session");
    return;
  }
  const picked = await uiListChoice({
    message: `Cancel which follow-up for “${displayName(s)}”?`,
    items: pending.map((text, i) => ({
      label: `${i + 1}. ${text.split("\n")[0].slice(0, 80)}`,
      detail: text.includes("\n") ? `${text.split("\n").length} lines` : "",
      value: i,
    })),
  });
  if (picked === null) return;
  try {
    await invoke("cancel_queued_prompt", { sessionId: s.id, index: picked });
    flashToast("Follow-up cancelled");
  } catch (e) {
    // A delivery can land between rendering the list and the click; that is an
    // ordinary outcome, so say what happened rather than raising an alert.
    flashToast(String(e));
  }
  await refreshQueuedPrompts();
}

function startRename(id) {
  state.renaming = id;
  renderSidebar();
}

// One refresh at a time: a poll that lands while the previous one is still
// scanning is folded into a single follow-up instead of queueing behind it.
let sessionRefreshRunning = false;
let sessionRefreshAgain = false;
async function refreshSessions() {
  if (sessionRefreshRunning) {
    sessionRefreshAgain = true;
    return;
  }
  sessionRefreshRunning = true;
  try {
    do {
      sessionRefreshAgain = false;
      await refreshSessionsOnce();
    } while (sessionRefreshAgain);
  } finally {
    sessionRefreshRunning = false;
  }
}

/// Everything `renderSidebar` reads. A refresh whose key is unchanged skips
/// the rebuild; the minute keeps age labels moving.
let sidebarPaintKey = "";
function sidebarKey() {
  return JSON.stringify([
    Math.floor(Date.now() / 60000),
    state.sessions,
    state.query,
    state.renaming,
    state.queued,
    [...state.unread],
    [...state.prUrls],
    state.workspaces.map((w) => w.sessions),
    state.activeWs,
    state.activeTab,
  ]);
}

async function refreshSessionsOnce() {
  try {
    const sessions = await invoke("list_sessions");
    // Attention transitions: flash title when a session starts prompting
    let attention = 0;
    for (const s of sessions) {
      const prev = state.prevStatuses.get(s.id);
      if (s.status === "Prompting" || s.status === "Waiting") attention++;
      state.prevStatuses.set(s.id, s.status);
      void prev;
    }
    document.title =
      attention > 0 && state.settings.titleAttention ? `clash (${attention}!)` : "clash";
    state.sessions = sessions;
    await refreshQueuedPrompts({ repaint: false });

    // Prune workspace ownership of sessions gone from the list for 3
    // consecutive refreshes (killed/removed) — tolerates transient
    // daemon hiccups without orphaning the workspace's session list.
    const known = new Set(sessions.map((s) => s.id));
    const owned = state.workspaces.flatMap((w) => w.sessions);
    const missing = [];
    const vanished = new Set();
    for (const w of state.workspaces) {
      for (const id of [...w.sessions]) {
        // Shell terminals, browser and view tabs are never in the session list
        if (!isRealSessionId(id)) continue;
        if (known.has(id)) {
          state.missingStreak.delete(id);
          continue;
        }
        const streak = (state.missingStreak.get(id) || 0) + 1;
        state.missingStreak.set(id, streak);
        // An open tab stays owned while it is open — losing its owner would
        // show it in whichever workspace is on screen. It still gets its three
        // ticks to transfer; closing the tab is what lets it be dropped.
        if (state.open.has(id)) {
          if (streak <= 3) missing.push(id);
          continue;
        }
        missing.push(id);
        if (streak >= 3) vanished.add(id);
      }
    }
    // A missing id is not necessarily a dead session: a `/clear` (hook
    // re-key) or a resume fork moves the conversation to a NEW id, and the
    // old one simply stops being listed. Resolve each forward and transfer
    // ownership to the id it became, so the session stays in its workspace.
    //
    // The transfer does not wait for the 3-cycle grace, because by then the
    // damage is already on screen: the new id is in the list from the first
    // tick, owned by nobody, sitting under UNASSIGNED as a session the user
    // never started. A rename is evidence, not a guess. *Dropping* ownership
    // is the irreversible half and keeps the grace. Unowned rows are resolved
    // too, because a live row can move *back* to its older PTY id (see
    // `ownershipTransfers`).
    //
    // The probe is bounded: an id is either transferred or dropped within
    // three ticks (an open tab just stops being asked about), so `missing`
    // cannot keep asking forever. A failed resolve
    // defers everything to the next tick rather than guessing "dead".
    const unowned = sessions
      .filter((s) => s.source !== "Wild" && !owned.includes(s.id))
      .map((s) => s.id);
    if (vanished.size || (missing.length && unowned.length)) {
      try {
        const all = await invoke("resolve_session_ids", { ids: [...missing, ...unowned] });
        const resolved = all.slice(0, missing.length);
        const unownedResolved = all.slice(missing.length);
        const moved = ownershipTransfers(
          missing,
          resolved,
          known,
          owned,
          unowned,
          unownedResolved
        );
        // Anything that moved is applied now; only ids past the grace are
        // dropped. `pruneOwnership` replaces a `gone` id by its target, so
        // the union is exactly "rewrite the renamed, remove the expired".
        const gone = new Set([...vanished, ...moved.keys()]);
        const isOpen = (id) => state.open.has(id);
        if (pruneOwnership(state.workspaces, gone, moved, isOpen)) saveWorkspaces();
        for (const id of gone) if (!isOpen(id)) state.missingStreak.delete(id);
      } catch (e) {
        console.error("resolve_session_ids failed:", e);
      }
    }

    // Keep open-terminal labels (tabs, pane titles) in sync with the
    // authoritative names from the backend, so a rename made anywhere
    // (sidebar, tab menu, TUI) propagates to every view.
    let labelsChanged = false;
    for (const [id, entry] of state.open) {
      const s = sessions.find((x) => x.id === id);
      if (s && entry.term) {
        const label = displayName(s);
        if (entry.name !== label) {
          entry.name = label;
          labelsChanged = true;
        }
      }
    }
    if (labelsChanged) renderPanes();

    // While an inline rename is in progress, rebuilding the sidebar would
    // destroy the input mid-typing (value reset, focus stolen) — skip it;
    // the next tick after Enter/Escape repaints with fresh data.
    if (!state.renaming) {
      const key = sidebarKey();
      if (key !== sidebarPaintKey) renderSidebar();
    }
    renderTabs();
    syncInbox();
    keepersTick();
    if (state.detailsFor) renderDetails();
    wfSyncAgentLiveness();
    wfDriveTurnEnds();
  } catch (e) {
    console.error("list_sessions failed:", e);
  }
}

/// Kill a batch of sessions after a single confirmation — used by the
/// workspace-chip context menu and the UNASSIGNED header. `what` is the
/// already-pluralized noun phrase shown in the confirm dialog.
async function massKill(ids, what) {
  if (!ids.length) return;
  if (
    !(await uiConfirm(
      `Kill ${ids.length} ${what}? This removes them from clash.`,
      "Kill all"
    ))
  )
    return;
  const results = await Promise.allSettled(
    ids.map((sid) => invoke("kill_session", { sessionId: sid }))
  );
  for (const sid of ids) dropTerminal(sid);
  // Drop workspace ownership now instead of waiting for the 3-refresh prune.
  for (const w of state.workspaces) {
    w.sessions = w.sessions.filter((sid) => !ids.includes(sid));
  }
  saveWorkspaces();
  const failed = results.filter((r) => r.status === "rejected").length;
  if (failed) uiAlert(`${failed} of ${ids.length} kills failed.`);
  refreshSessions();
}

/// Hot-reload one session: stop its current process (kept resumable, waiting
/// for it to actually exit) and reopen it resuming its latest conversation id —
/// so it comes back on the newest `claude` binary without losing the
/// conversation. The backend `reload_session` does the stop-and-wait; then
/// `open_session` resolves the lineage forward (`resolve_resume_id`) and starts
/// fresh when no transcript survives, so "reopen on the latest id" is free.
/// Reopens in place for an open tab; opens (resumes) a currently-closed one.
async function reloadSession(sid) {
  const wasOpen = state.open.has(sid);
  const entry = wasOpen ? state.open.get(sid) : null;
  if (entry && entry.term) {
    entry.term.writeln("\r\n\x1b[90m⟳ reloading on the latest agent binary…\x1b[0m");
  }
  try {
    await invoke("reload_session", { sessionId: sid });
  } catch (e) {
    console.error("reload failed", e);
    if (entry && entry.term) entry.term.writeln(`\x1b[31mReload failed: ${e}\x1b[0m`);
    return;
  }
  if (wasOpen) {
    // Reopen in the same pane: openSession fills the focused one.
    const w = ws();
    const idx = w.panes.indexOf(sid);
    dropTerminal(sid);
    if (idx >= 0) w.focused = idx;
  }
  openSession(sid);
}

/// Reload one session with the "actively working" confirm guard — shared by
/// the sidebar row button, the tab button, the context menus, and the ⌘R
/// shortcut. No-ops on wild rows (take-over is their action) and returns
/// without reloading if the user cancels the confirm.
async function reloadSessionInteractive(s) {
  if (!s || s.source === "Wild") return;
  if (
    isActivelyWorking(s) &&
    !(await uiConfirm(
      `"${displayName(s)}" is working right now. Reload anyway? The in-flight turn may be lost.`,
      "Reload"
    ))
  )
    return;
  reloadSession(s.id);
}

/// Reload every non-actively-working session in `ids` after one confirm.
/// Actively-working sessions (a turn in flight) are skipped, per design.
/// `what` is the pluralized noun phrase for the dialog.
async function reloadAll(ids, what) {
  const sessions = ids
    .map((id) => state.sessions.find((s) => s.id === id))
    .filter(Boolean);
  const todo = sessions.filter((s) => !isActivelyWorking(s));
  const skipped = sessions.length - todo.length;
  if (!todo.length) {
    uiAlert(
      skipped
        ? `All ${skipped} ${what} are working right now — nothing reloaded.`
        : `No ${what} to reload.`
    );
    return;
  }
  const skipNote = skipped
    ? ` ${skipped} working ${skipped === 1 ? "session is" : "sessions are"} left alone.`
    : "";
  if (
    !(await uiConfirm(
      `Reload ${todo.length} ${what}? Each restarts on the latest agent binary, ` +
        `resuming its conversation.${skipNote}`,
      "Reload all"
    ))
  )
    return;
  // Sequential so we don't stampede the daemon with concurrent spawns.
  for (const s of todo) await reloadSession(s.id);
  refreshSessions();
}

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
  if (entry.kind === "claude") return renameSessionDialog(id);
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
  const entry = state.open.get(sid);
  if (isShellTerm(sid)) {
    showContextMenu(ev.clientX, ev.clientY, [
      { label: "Rename terminal…", icon: "pencil", action: () => renameTabDialog(sid) },
      ...moveToWorkspaceItems(sid),
      { label: "Close terminal", icon: "x", action: () => detachSession(sid) },
    ]);
    return;
  }
  if (entry && entry.kind === "browser") {
    showContextMenu(ev.clientX, ev.clientY, [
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
    ]);
    return;
  }
  const wfItem = sid.startsWith("view:workflow:") ? wfItemForTabKey(sid) : null;
  if (entry && wfItem) {
    // A workflow tab is named after its item, so renaming it renames the item.
    showContextMenu(ev.clientX, ev.clientY, [
      { label: "Rename workflow…", icon: "pencil", action: () => renameWorkflowItem(wfItem) },
      ...moveToWorkspaceItems(sid),
      { label: "Close tab", icon: "x", action: () => dropTerminal(sid) },
    ]);
    return;
  }
  if (entry && !entry.term) {
    // Content tab (conversation/subagents/diff) — renamable + closable
    showContextMenu(ev.clientX, ev.clientY, [
      { label: "Rename tab…", icon: "pencil", action: () => renameTabDialog(sid) },
      ...moveToWorkspaceItems(sid),
      { label: "Close tab", icon: "x", action: () => closeTab(sid) },
    ]);
    return;
  }
  const pr = state.prUrls.get(sid);
  showContextMenu(ev.clientX, ev.clientY, [
    { label: "Rename session…", icon: "pencil", action: () => renameSessionDialog(sid) },
    {
      label: "Reload (restart on latest agent binary)",
      icon: "reload",
      // Same confirm as every other reload when the session is mid-turn.
      action: () => {
        const s = state.sessions.find((x) => x.id === sid);
        return s ? reloadSessionInteractive(s) : reloadSession(sid);
      },
    },
    { label: "Close tab (stash)", icon: "x", hint: "⌘W", action: () => closeTab(sid) },
    {
      label: "Detach (keep running)",
      icon: "external-link",
      action: () => detachSession(sid),
    },
    ...(pr
      ? [{ label: `Open PR #${pr.split("/").pop()}`, icon: "pr", action: () => openLink(pr) }]
      : []),
    null,
    ...moveToWorkspaceItems(sid),
    null,
    {
      label: "Stash (stop, keep resumable)",
      icon: "pause",
      action: async () => {
        await invoke("stash_session", { sessionId: sid }).catch(console.error);
        dropTerminal(sid);
        refreshSessions();
      },
    },
    {
      label: "Kill session…",
      icon: "alert",
      danger: true,
      action: async () => {
        const s = state.sessions.find((x) => x.id === sid);
        const label = s ? displayName(s) : sid.slice(0, 8);
        if (!(await confirmKillSession(`Kill session "${label}"?`))) return;
        await invoke("kill_session", { sessionId: sid }).catch(console.error);
        dropTerminal(sid);
        refreshSessions();
      },
    },
    null,
    { label: "Details", icon: "info", action: () => showDetails(sid) },
  ]);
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

/// Session id behind a tab entry — view tabs (`view:conv:<sid>` …) belong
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
      dot.title = statusInfo(s).label;
      tab.appendChild(dot);
    }

    const label = document.createElement("span");
    label.textContent = entry.name;
    label.title = "Double-click to rename";
    label.ondblclick = (ev) => {
      ev.stopPropagation();
      renameTabDialog(id);
    };

    tab.appendChild(label);

    // Reload (Claude tabs only): restart on the latest Claude, resuming the
    // conversation. Shells/browsers/views have nothing to resume.
    if (entry.kind === "claude") {
      const reload = document.createElement("span");
      reload.className = "reload";
      reload.innerHTML = svgIcon("reload", 12);
      reload.title = "Reload — restart on the latest agent binary, resuming the conversation";
      reload.onclick = (ev) => {
        ev.stopPropagation();
        // `s` is the session for this claude tab; if it's briefly missing
        // from the list (just removed) reload by id directly.
        if (s) reloadSessionInteractive(s);
        else reloadSession(id);
      };
      tab.appendChild(reload);
    }

    const close = document.createElement("span");
    close.className = "close";
    close.innerHTML = svgIcon("x", 13);
    close.title =
      entry.kind === "claude"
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

// ── Terminals ───────────────────────────────────────────────────

// ── Themes ──────────────────────────────────────────────────────
// A theme drives the CSS custom properties in style.css *and* the xterm
// palette, so the chrome and the terminals always agree. Only the colours
// below are per-theme; everything derivable is derived (see applyTheme):
// the status palette from the semantic colours, `on-accent` from the
// accent's luminance, and the 8 bright ANSI slots from the 8 base ones.
//
// `ansi` is [black, red, green, yellow, blue, magenta, cyan, white]. Omit it
// to keep xterm's built-in palette (clash dark does, so its terminals look
// exactly as they always have).

const THEMES = {
  "clash-dark": {
    label: "clash dark",
    dark: true,
    ui: {
      bg: "#141414",
      "bg-sidebar": "#1b1b1d",
      "bg-hover": "#242428",
      "bg-active": "#2c2c31",
      "bg-raised": "#1f1f23",
      border: "#2a2a2e",
      fg: "#d4d4d8",
      "fg-dim": "#76767e",
      accent: "#e8a33d",
      green: "#4ec975",
      red: "#e5534b",
      blue: "#539bf5",
      purple: "#b083f0",
      // The one theme with a hand-tuned status palette (it mirrors the TUI's
      // theme.rs); every other theme derives these from its semantic colours.
      "st-running": "#82c396",
      "st-thinking": "#91afd2",
      "st-waiting": "#d2be78",
      "st-starting": "#a591d7",
      "st-prompting": "#d29187",
      "st-idle": "#5f5873",
      "st-error": "#c88287",
    },
    selection: "#3a3a40",
  },
  "clash-light": {
    label: "clash light",
    dark: false,
    ui: {
      bg: "#fbfaf8",
      "bg-sidebar": "#f3f1ed",
      "bg-hover": "#e9e5df",
      "bg-active": "#ded9d1",
      "bg-raised": "#ffffff",
      border: "#dcd6cd",
      fg: "#26241f",
      "fg-dim": "#6e6960",
      accent: "#b0741a",
      green: "#17803d",
      red: "#c02b28",
      blue: "#1f6feb",
      purple: "#7b3fd4",
    },
    ansi: ["#3b3833", "#c02b28", "#17803d", "#96700f", "#1f6feb", "#7b3fd4", "#0f7c8c", "#e9e5df"],
  },
  "solarized-dark": {
    label: "Solarized Dark",
    dark: true,
    ui: {
      bg: "#002b36",
      "bg-sidebar": "#01222b",
      "bg-hover": "#073642",
      "bg-active": "#0b4a59",
      "bg-raised": "#073642",
      border: "#0d4b59",
      fg: "#93a1a1",
      "fg-dim": "#657b83",
      accent: "#b58900",
      green: "#859900",
      red: "#dc322f",
      blue: "#268bd2",
      purple: "#6c71c4",
    },
    ansi: ["#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#eee8d5"],
  },
  "solarized-light": {
    label: "Solarized Light",
    dark: false,
    ui: {
      bg: "#fdf6e3",
      "bg-sidebar": "#f4edda",
      "bg-hover": "#eee8d5",
      "bg-active": "#ded8c4",
      "bg-raised": "#fffdf6",
      border: "#ded8c6",
      fg: "#586e75",
      "fg-dim": "#93a1a1",
      accent: "#b58900",
      green: "#859900",
      red: "#dc322f",
      blue: "#268bd2",
      purple: "#6c71c4",
    },
    ansi: ["#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#eee8d5"],
  },
  nord: {
    label: "Nord",
    dark: true,
    ui: {
      bg: "#2e3440",
      "bg-sidebar": "#292e39",
      "bg-hover": "#3b4252",
      "bg-active": "#434c5e",
      "bg-raised": "#3b4252",
      border: "#3b4252",
      fg: "#d8dee9",
      "fg-dim": "#7b88a1",
      accent: "#88c0d0",
      green: "#a3be8c",
      red: "#bf616a",
      blue: "#81a1c1",
      purple: "#b48ead",
    },
    ansi: ["#3b4252", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#88c0d0", "#e5e9f0"],
  },
  "tokyo-night": {
    label: "Tokyo Night",
    dark: true,
    ui: {
      bg: "#1a1b26",
      "bg-sidebar": "#16161e",
      "bg-hover": "#24283b",
      "bg-active": "#2f334d",
      "bg-raised": "#1f2335",
      border: "#292e42",
      fg: "#c0caf5",
      "fg-dim": "#6b7396",
      accent: "#7aa2f7",
      green: "#9ece6a",
      red: "#f7768e",
      blue: "#7dcfff",
      purple: "#bb9af7",
    },
    ansi: ["#32344a", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#c0caf5"],
  },
  "catppuccin-mocha": {
    label: "Catppuccin Mocha",
    dark: true,
    ui: {
      bg: "#1e1e2e",
      "bg-sidebar": "#181825",
      "bg-hover": "#313244",
      "bg-active": "#45475a",
      "bg-raised": "#232334",
      border: "#313244",
      fg: "#cdd6f4",
      "fg-dim": "#9399b2",
      accent: "#cba6f7",
      green: "#a6e3a1",
      red: "#f38ba8",
      blue: "#89b4fa",
      purple: "#cba6f7",
    },
    ansi: ["#45475a", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5", "#bac2de"],
  },
  "catppuccin-latte": {
    label: "Catppuccin Latte",
    dark: false,
    ui: {
      bg: "#eff1f5",
      "bg-sidebar": "#e6e9ef",
      "bg-hover": "#dce0e8",
      "bg-active": "#ccd0da",
      "bg-raised": "#ffffff",
      border: "#ccd0da",
      fg: "#4c4f69",
      "fg-dim": "#7c7f93",
      accent: "#8839ef",
      green: "#40a02b",
      red: "#d20f39",
      blue: "#1e66f5",
      purple: "#8839ef",
    },
    ansi: ["#5c5f77", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#ea76cb", "#179299", "#acb0be"],
  },
  "gruvbox-dark": {
    label: "Gruvbox Dark",
    dark: true,
    ui: {
      bg: "#282828",
      "bg-sidebar": "#1d2021",
      "bg-hover": "#3c3836",
      "bg-active": "#504945",
      "bg-raised": "#32302f",
      border: "#3c3836",
      fg: "#ebdbb2",
      "fg-dim": "#a89984",
      accent: "#fabd2f",
      green: "#b8bb26",
      red: "#fb4934",
      blue: "#83a598",
      purple: "#d3869b",
    },
    ansi: ["#3c3836", "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b", "#8ec07c", "#ebdbb2"],
  },
  dracula: {
    label: "Dracula",
    dark: true,
    ui: {
      bg: "#282a36",
      "bg-sidebar": "#21222c",
      "bg-hover": "#343746",
      "bg-active": "#44475a",
      "bg-raised": "#2f3140",
      border: "#3a3d4d",
      fg: "#f8f8f2",
      "fg-dim": "#6272a4",
      accent: "#bd93f9",
      green: "#50fa7b",
      red: "#ff5555",
      blue: "#8be9fd",
      purple: "#ff79c6",
    },
    ansi: ["#44475a", "#ff5555", "#50fa7b", "#f1fa8c", "#bd93f9", "#ff79c6", "#8be9fd", "#f8f8f2"],
  },
  "one-dark": {
    label: "One Dark",
    dark: true,
    ui: {
      bg: "#282c34",
      "bg-sidebar": "#21252b",
      "bg-hover": "#2c313a",
      "bg-active": "#3a3f4b",
      "bg-raised": "#2c313a",
      border: "#3a3f4b",
      fg: "#abb2bf",
      "fg-dim": "#7f848e",
      accent: "#61afef",
      green: "#98c379",
      red: "#e06c75",
      blue: "#56b6c2",
      purple: "#c678dd",
    },
    ansi: ["#3f4451", "#e06c75", "#98c379", "#e5c07b", "#61afef", "#c678dd", "#56b6c2", "#abb2bf"],
  },
  "github-light": {
    label: "GitHub Light",
    dark: false,
    ui: {
      bg: "#ffffff",
      "bg-sidebar": "#f6f8fa",
      "bg-hover": "#eaeef2",
      "bg-active": "#dfe3e8",
      "bg-raised": "#ffffff",
      border: "#d0d7de",
      fg: "#1f2328",
      "fg-dim": "#636c76",
      accent: "#0969da",
      green: "#1a7f37",
      red: "#cf222e",
      blue: "#0969da",
      purple: "#8250df",
    },
    ansi: ["#24292f", "#cf222e", "#1a7f37", "#9a6700", "#0969da", "#8250df", "#1b7c83", "#6e7781"],
  },
  aubergine: {
    label: "Aubergine",
    dark: true,
    ui: {
      bg: "#19151c",
      "bg-sidebar": "#3f0e40",
      "bg-hover": "#4d2350",
      "bg-active": "#5c2b60",
      "bg-raised": "#251b29",
      border: "#3d2a43",
      fg: "#ece4ee",
      "fg-dim": "#ab97b1",
      accent: "#ecb22e",
      green: "#2bac76",
      red: "#e01e5a",
      blue: "#36c5f0",
      purple: "#c38bd9",
    },
    // Two-stop gradients: the chrome fades top → bottom (left → right along
    // the top bar), the accent fills fade corner to corner.
    gradient: { chrome: ["#4a154b", "#26092a"], accent: ["#ecb22e", "#e8743b"] },
    selection: "#5a3a63",
    ansi: ["#2c2230", "#e01e5a", "#2bac76", "#ecb22e", "#36c5f0", "#c38bd9", "#5fd4c8", "#d9cfdc"],
  },
};

/// The gradient custom properties of a theme. A theme without `gradient`
/// gets its flat colours, so the rules that read them look exactly as before.
function themeGradients(t) {
  const u = t.ui;
  const g = t.gradient;
  if (!g) {
    return {
      "grad-chrome": u["bg-sidebar"],
      "grad-topbar": u["bg-sidebar"],
      "grad-rail": u.bg,
      "grad-accent": u.accent,
      "grad-select": u["bg-active"],
      "grad-tab": u.bg,
    };
  }
  const [c1, c2] = g.chrome;
  const [a1, a2] = g.accent;
  return {
    "grad-chrome": `linear-gradient(180deg, ${c1} 0%, ${c2} 100%)`,
    "grad-topbar": `linear-gradient(90deg, ${c1} 0%, ${c2} 100%)`,
    "grad-rail": `linear-gradient(180deg, ${c2} 0%, ${c1} 100%)`,
    "grad-accent": `linear-gradient(135deg, ${a1} 0%, ${a2} 100%)`,
    "grad-select": `linear-gradient(90deg, ${a1}40 0%, ${a2}14 100%)`,
    "grad-tab": `linear-gradient(${u.bg}, ${u.bg}) top / 100% calc(100% - 2px) no-repeat, linear-gradient(90deg, ${a1}, ${a2})`,
  };
}

/// Mix `hex` toward white (amount > 0) or black (amount < 0) by that fraction.
/// Used for the bright ANSI slots and hover tints — a straight linear mix, which
/// is enough for palette variants and needs no colour-space machinery.
function mixColor(hex, amount) {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim());
  if (!m) return hex;
  const n = parseInt(m[1], 16);
  const target = amount > 0 ? 255 : 0;
  const t = Math.abs(amount);
  const ch = (shift) => {
    const v = (n >> shift) & 0xff;
    return Math.round(v + (target - v) * t);
  };
  return `#${[ch(16), ch(8), ch(0)].map((v) => v.toString(16).padStart(2, "0")).join("")}`;
}

/// Perceived brightness (sRGB luma, 0-1) — decides whether text on top of a
/// colour should be near-black or near-white.
function luma(hex) {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim());
  if (!m) return 0;
  const n = parseInt(m[1], 16);
  return (0.2126 * ((n >> 16) & 0xff) + 0.7152 * ((n >> 8) & 0xff) + 0.0722 * (n & 0xff)) / 255;
}

/// The xterm palette currently in force. Reassigned by applyTheme and read when
/// a terminal is constructed, so new panes match the theme already on screen.
let TERM_THEME = {
  background: "#141414",
  foreground: "#d4d4d8",
  cursor: "#e8a33d",
  selectionBackground: "#3a3a40",
};

/// Paint a theme: CSS custom properties for the chrome, `TERM_THEME` (plus a
/// live update of every open terminal) for the panes. Unknown id → the default.
function applyTheme(id) {
  const t = THEMES[id] || THEMES["clash-dark"];
  const u = t.ui;
  const root = document.documentElement;
  for (const [key, value] of Object.entries(u)) root.style.setProperty(`--${key}`, value);
  // Derived: code/menu surface, text on filled accent, and the status palette
  // (unless the theme spelled it out, as clash dark does).
  root.style.setProperty("--bg-3", u["bg-raised"]);
  root.style.setProperty("--on-accent", luma(u.accent) > 0.55 ? "#14161a" : "#ffffff");
  const derived = {
    "st-running": u.green,
    "st-thinking": u.blue,
    "st-waiting": u.accent,
    "st-starting": u.purple,
    "st-prompting": u.red,
    "st-idle": u["fg-dim"],
    "st-error": u.red,
  };
  for (const [key, value] of Object.entries(derived)) {
    if (!u[key]) root.style.setProperty(`--${key}`, value);
  }
  for (const [key, value] of Object.entries(themeGradients(t))) root.style.setProperty(`--${key}`, value);
  // A few rules can't be expressed as a colour (icon filters, image blending).
  root.classList.toggle("theme-light", !t.dark);

  TERM_THEME = {
    background: u.bg,
    foreground: u.fg,
    cursor: u.accent,
    cursorAccent: u.bg,
    selectionBackground: t.selection || mixColor(u.bg, t.dark ? 0.16 : -0.12),
  };
  if (t.ansi) {
    const names = ["Black", "Red", "Green", "Yellow", "Blue", "Magenta", "Cyan", "White"];
    t.ansi.forEach((color, i) => {
      TERM_THEME[names[i].toLowerCase()] = color;
      // Bright slots: lighten on dark themes, deepen on light ones, so bold
      // text stays legible instead of washing into the background.
      TERM_THEME[`bright${names[i]}`] = mixColor(color, t.dark ? 0.22 : -0.18);
    });
  }
  for (const entry of state.open.values()) {
    if (entry.term) entry.term.options.theme = TERM_THEME;
  }
  pushRemoteAppearance();
}

/// Hand the phone page this window's look — the theme's colours exactly as
/// applyTheme set them, the terminal palette and font — so it always matches
/// (docs/remote.md → *Same look as the desktop*). Cheap; stored, not sent.
function pushRemoteAppearance() {
  const root = document.documentElement;
  const vars = {};
  for (const name of root.style) if (name.startsWith("--")) vars[name] = root.style.getPropertyValue(name).trim();
  const s = state.settings;
  invoke("set_remote_appearance", {
    appearance: {
      theme: s.theme,
      light: root.classList.contains("theme-light"),
      vars,
      terminal: {
        theme: TERM_THEME,
        fontFamily: s.fontFamily,
        fontSize: s.fontSize,
        fontWeight: s.fontWeight,
        lineHeight: s.lineHeight,
        letterSpacing: s.letterSpacing,
      },
    },
  }).catch(() => {});
}

/// Take over a wild claude in one step: confirm, kill the outside
/// process, resume its (dynamically associated, latest) conversation
/// under our daemon, then open the terminal — same flow as the TUI's
/// `a` on a wild row.
async function adoptWild(s) {
  if (
    !(await uiConfirm(
      `Take over "${displayName(s)}"? The outside claude (PID ${s.wild_pid}) is killed and its conversation resumes here.`,
      "Take over"
    ))
  )
    return;
  try {
    await invoke("takeover_wild", {
      sessionId: s.id,
      pid: s.wild_pid,
      cwd: s.cwd || s.project_path || "",
      cols: 120,
      rows: 40,
    });
  } catch (e) {
    uiAlert(`Take over failed: ${e}`);
    refreshSessions();
    return;
  }
  refreshSessions();
  openSession(s.id);
}

/// Attach xterm's WebGL renderer, reacquiring it when the GL context is lost.
///
/// A lost context (WKWebView backgrounding, GPU pressure, the ~16-context cap
/// with many panes) used to silently drop the terminal to the DOM renderer —
/// whose stale/half-refreshed glyphs are exactly the "statusline redraws
/// badly" symptom — with nothing in clash.log to say it happened. Losses are
/// routinely transient, so try to get the context back a couple of times;
/// only then settle for the DOM renderer, and say so in the log either way.
function attachWebgl(entry, label, attempt = 0) {
  if (!window.WebglAddon || entry.webgl || entry.webglGaveUp) return;
  const term = entry.term;
  try {
    const webgl = new WebglAddon.WebglAddon();
    webgl.onContextLoss(() => {
      if (entry.webgl === webgl) entry.webgl = null;
      webgl.dispose();
      if (attempt < 2) {
        dlog(`webgl context lost on "${label}" — reacquiring (attempt ${attempt + 1})`);
        setTimeout(() => {
          // The terminal may have been closed or moved off screen while we
          // waited; syncTerminalRenderers attaches it when it is shown again.
          if (term.element && term.element.isConnected) attachWebgl(entry, label, attempt + 1);
        }, 1500);
      } else {
        entry.webglGaveUp = true;
        dlog(
          `webgl context lost on "${label}" ${attempt + 1}× — staying on the DOM renderer ` +
            `(rapid redraws like statuslines will look rougher until this terminal reopens)`
        );
      }
    });
    term.loadAddon(webgl);
    entry.webgl = webgl;
  } catch (e) {
    dlog(`webgl unavailable on "${label}": ${e} — DOM renderer in use`);
  }
}

/// Give an off-screen terminal's GPU memory back. Each WebGL renderer holds
/// Retina-sized drawing buffers for its pane plus glyph-atlas textures, and
/// every open tab of every workspace kept one alive — the bulk of the web
/// view's footprint. The addon's dispose never calls `loseContext`, so the
/// context (and its buffers) would otherwise wait for a GC; lose it
/// explicitly, after dispose has removed the addon's own context-loss handler.
function releaseWebgl(entry) {
  const webgl = entry.webgl;
  if (!webgl) return;
  entry.webgl = null;
  const canvases = entry.term.element ? [...entry.term.element.querySelectorAll("canvas")] : [];
  webgl.dispose();
  for (const c of canvases) {
    try {
      c.getContext("webgl2")?.getExtension("WEBGL_lose_context")?.loseContext();
    } catch {
      /* not a WebGL canvas */
    }
  }
}

/// WebGL only for terminals on screen: attach when a terminal's element is
/// mounted in a pane, release it when it is not (another tab, another
/// workspace, a zoomed-away pane). Runs after every layout pass (`fitAll`).
/// A hidden terminal keeps its buffer and keeps receiving output; xterm pauses
/// its rendering while the element is not visible.
function syncTerminalRenderers() {
  for (const [sid, entry] of state.open) {
    if (!entry.term) continue;
    if (entry.el.isConnected) attachWebgl(entry, entry.name || sid);
    else releaseWebgl(entry);
  }
}

async function openSession(sid, label, opts = {}) {
  // Sessions are workspace-scoped: owned elsewhere → switch there first;
  // unowned → `opts.home` (the workspace a launch was clicked in) claims it,
  // else the active workspace.
  const owner = sessionWorkspace(sid);
  const home = opts.home ? state.workspaces.indexOf(opts.home) : -1;
  if (owner === -1 && home >= 0 && home !== state.activeWs) {
    // The user left that workspace while the launch ran: the session goes
    // there without pulling them back, and opens on their next visit.
    moveTabToWorkspace(state.workspaces, sid, home, { place: true });
    pendingOpens.set(sid, label);
    saveWorkspaces();
    renderSidebar();
    flashToast(`${label || "Session"} started in workspace "${opts.home.name}"`);
    return;
  }
  if (owner >= 0 && owner !== state.activeWs) switchWorkspace(owner);
  claimSession(sid, home >= 0 ? home : state.activeWs);

  // `defer`: restore a stashed session as a placeholder tab (no process)
  // that resumes on first focus — see resumeDeferred / focusTerm.
  const defer = !!opts.defer;

  if (state.open.has(sid)) {
    assignToFocusedPane(sid); // focusing a deferred tab resumes it
    return;
  }

  const el = document.createElement("div");
  el.className = "term-wrap";

  const term = new Terminal({
    fontFamily: state.settings.fontFamily,
    fontSize: state.settings.fontSize,
    fontWeight: state.settings.fontWeight,
    fontWeightBold: state.settings.fontWeightBold,
    lineHeight: state.settings.lineHeight,
    letterSpacing: state.settings.letterSpacing,
    theme: TERM_THEME,
    scrollback: state.settings.scrollback,
    cursorStyle: state.settings.cursorStyle,
    cursorInactiveStyle: state.settings.cursorInactiveStyle,
    cursorWidth: state.settings.cursorWidth,
    cursorBlink: state.settings.cursorBlink,
    minimumContrastRatio: state.settings.minimumContrast,
    drawBoldTextInBrightColors: state.settings.brightBold,
    scrollSensitivity: state.settings.scrollSpeed,
    smoothScrollDuration: state.settings.smoothScroll,
    macOptionIsMeta: state.settings.optionMeta,
    // Claude Code turns on mouse tracking, so plain mouse drags are reported to
    // it as mouse events and never produce a text selection — making ⌘C / copy
    // impossible (and any stray partial selection copies garbled text). Match
    // the native macOS terminal convention (iTerm2 / Terminal.app): hold ⌥ while
    // dragging to force a real text selection that ⌘C and copy-on-select grab.
    // (On non-mac, xterm already lets Shift+drag force selection.) This is
    // mouse-only and independent of macOptionIsMeta, so it never affects typing
    // ⌥-composed glyphs (brackets/braces on AZERTY, etc.).
    macOptionClickForcesSelection: true,
    // Right-click selects the word under the pointer (parity with double-click),
    // a quick native affordance for grabbing a token to copy. Off for anyone who
    // wants right-click to stay out of the selection.
    rightClickSelectsWord: state.settings.rightClickWord,
    // OSC 8 hyperlinks (Claude Code emits these) — routed through openLink,
    // which asks / embeds / opens externally per the "Open links" setting.
    linkHandler: {
      activate: (_e, uri) => openLink(uri),
    },
  });
  // International layouts (e.g. AZERTY) type brackets/braces with Option
  // (⌥( = {, ⌥⇧( = [ …). macOptionIsMeta would turn those into ESC
  // sequences, making the characters impossible to type. Bypassing xterm
  // isn't enough either: WKWebView fires no keypress for Option combos,
  // and xterm's input-event fallback drops any insertText preceded by a
  // keydown (`!e.composed || !this._keyDownSeen`), so the glyph would be
  // silently swallowed. Send the composed character to the PTY directly.
  // With optionMeta on, Alt+letter stays Meta for readline word jumps
  // (⌥B/⌥F); with it off, ⌥ always composes — letters included.
  term.attachCustomKeyEventHandler((e) => {
    // Copy / paste. WKWebView has no native edit menu and xterm's canvas
    // selection isn't a DOM selection, so ⌘C/⌘V (macOS) and Ctrl+Shift+C/V
    // (Linux) never reach the clipboard on their own — handle them here via
    // the backend clipboard. Plain Ctrl+C (no Shift/Meta) is deliberately
    // left for xterm to forward to the PTY as SIGINT.
    const clipMod = e.metaKey || (e.ctrlKey && e.shiftKey);
    if (e.type === "keydown" && clipMod && (e.key === "c" || e.key === "C")) {
      // Only intercept when there's a selection to copy; otherwise let the
      // keystroke through (e.g. bare ⌘C with no selection is a no-op).
      if (term.hasSelection()) {
        const sel = term.getSelection();
        if (sel) invoke("clipboard_write_text", { text: sel }).catch(console.error);
        e.preventDefault();
        return false;
      }
    }
    if (e.type === "keydown" && clipMod && (e.key === "v" || e.key === "V")) {
      // term.paste() respects bracketed-paste mode, so multi-line pastes
      // don't auto-execute in the shell / Claude's input.
      invoke("clipboard_read_text")
        .then((text) => {
          if (text) term.paste(text);
        })
        .catch(console.error);
      e.preventDefault();
      return false;
    }
    // Shift+Enter inserts a newline in agent sessions instead of
    // submitting. xterm encodes Enter and Shift+Enter identically (\r);
    // Claude Code treats ESC+CR as "insert newline" (the same sequence
    // its /terminal-setup binds in iTerm/VS Code), and so does Hermes's
    // prompt (escape, enter); OMP binds Ctrl+J (LF).
    // Agent sessions only: in shells ESC+CR is readline M-RET and would
    // surprise.
    if (
      e.type === "keydown" &&
      e.key === "Enter" &&
      e.shiftKey &&
      !e.metaKey &&
      !e.ctrlKey &&
      !e.altKey &&
      !isShellTerm(sid)
    ) {
      const agent = (state.sessions.find((x) => x.id === sid) || {}).agent;
      const newline = agent === "omp" ? "\n" : "\x1b\r";
      invoke("send_input", { sessionId: sid, text: newline }).catch(console.error);
      e.preventDefault();
      return false;
    }
    if (
      e.type === "keydown" &&
      e.altKey &&
      !e.metaKey &&
      !e.ctrlKey &&
      e.key.length === 1 &&
      (!/[a-zA-Z]/.test(e.key) || !state.settings.optionMeta)
    ) {
      invoke("send_input", { sessionId: sid, text: e.key }).catch(console.error);
      e.preventDefault();
      return false;
    }
    return true;
  });

  const fitAddon = new FitAddon.FitAddon();
  term.loadAddon(fitAddon);

  const s = state.sessions.find((x) => x.id === sid);
  state.open.set(sid, {
    kind: isShellTerm(sid) ? "shell" : "claude",
    term,
    fitAddon,
    el,
    name: label || (s ? displayName(s) : sid.slice(0, 8)),
    deferred: defer,
  });

  // Deferred restores keep their saved pane slot and must not steal focus
  // (focusing would resume them); live opens claim the focused pane.
  // Wired before the first fit: the layout's real fit (renderPanes' rAF) lands
  // while `open_session` is in flight, and a resize missed then leaves the PTY
  // at the stale size — Claude drawn in part of the pane.
  term.onResize(({ cols, rows }) => {
    invoke("resize_session", { sessionId: sid, cols, rows }).catch(() => {});
  });
  if (!defer) assignToFocusedPane(sid);
  term.open(el);
  wireTerminalDrop(el, sid);
  // GPU-accelerated rendering. The default DOM renderer repaints cells as
  // styled <span>s and, under Claude Code's rapid streaming output (spinners,
  // progressive tokens, statusline redraws), leaves stale/half-refreshed
  // glyphs — the "not native, badly refreshed text" symptom. The WebGL
  // renderer draws the whole grid to one GPU-backed canvas each frame.
  if (el.isConnected) attachWebgl(state.open.get(sid), label || sid);
  fitAddon.fit();

  if (defer) {
    term.writeln("\x1b[90m○ stashed — click to resume\x1b[0m");
  } else {
    try {
      await invoke("open_session", {
        sessionId: sid,
        cols: term.cols,
        rows: term.rows,
      });
      // A resize sent before the attach finished was refused ("Not attached").
      invoke("resize_session", { sessionId: sid, cols: term.cols, rows: term.rows }).catch(() => {});
    } catch (e) {
      term.writeln(`\x1b[31mFailed to open session: ${e}\x1b[0m`);
    }
  }

  term.onData((data) => {
    // First keystroke on a stashed tab resumes it instead of being lost.
    const en = state.open.get(sid);
    if (en && en.deferred) {
      resumeDeferred(sid);
      return;
    }
    invoke("send_input", { sessionId: sid, text: data }).catch(console.error);
  });
  // Copy-on-select (off by default). The bare WKWebView's navigator.clipboard
  // is unreliable (no secure-context/edit-menu plumbing), so route through the
  // backend clipboard plugin — same path as ⌘C — instead of navigator.clipboard,
  // which silently dropped the copy. Failures are ignored (⌘C still works).
  term.onSelectionChange(() => {
    if (!state.settings.copyOnSelect || !term.hasSelection()) return;
    const text = term.getSelection();
    if (text) invoke("clipboard_write_text", { text }).catch(() => {});
  });
  // BEL (\a) — a script or a shell prompt signalling "done / attention". xterm
  // has no audible bell, so surface it as the toast the rest of the app uses,
  // naming the session so a bell from a background pane is still actionable.
  term.onBell(() => {
    if (!state.settings.bellToast) return;
    const s = state.sessions.find((x) => x.id === sid);
    flashToast(`🔔 ${s ? displayName(s) : label || sid.slice(0, 8)}`);
  });

  // URLs in terminal output are clickable — they open in the embedded
  // browser panel (cmux-style).
  const URL_RE = /https?:\/\/[^\s"'`<>)\]]+/g;
  term.registerLinkProvider({
    provideLinks(y, cb) {
      const line = term.buffer.active.getLine(y - 1);
      if (!line) return cb(undefined);
      const text = line.translateToString(true);
      const links = [];
      URL_RE.lastIndex = 0;
      let m;
      while ((m = URL_RE.exec(text))) {
        links.push({
          range: {
            start: { x: m.index + 1, y },
            end: { x: m.index + m[0].length, y },
          },
          text: m[0],
          activate: (_e, uri) => openLink(uri),
        });
      }
      cb(links.length ? links : undefined);
    },
  });

  if (!defer) focusTerm(sid);
}

/// Resume a deferred (restored-stashed) tab: spawn `claude --resume` and let
/// the daemon replay history + stream output into the existing terminal.
async function resumeDeferred(sid) {
  const entry = state.open.get(sid);
  if (!entry || !entry.deferred) return;
  entry.deferred = false;
  entry.term.clear();
  entry.fitAddon?.fit();
  try {
    await invoke("open_session", {
      sessionId: sid,
      cols: entry.term.cols,
      rows: entry.term.rows,
    });
    invoke("resize_session", { sessionId: sid, cols: entry.term.cols, rows: entry.term.rows }).catch(() => {});
  } catch (e) {
    entry.term.writeln(`\x1b[31mFailed to resume: ${e}\x1b[0m`);
  }
  refreshSessions();
}

/// Close a tab from the top strip. A Claude session is STASHED (process
/// stopped, conversation kept resumable) so that closing its tab and
/// stashing from the sidebar are the same action regardless of origin —
/// they stay linked. Shells are killed (nothing to resume), browser and
/// content tabs just close. For the "leave it running in the background"
/// case, use Detach from the tab context menu.
async function closeTab(sid) {
  // A file tab with unsaved edits asks before it goes.
  if (sid.startsWith("view:file:") && !(await settleFileEdits(sid))) return;
  const entry = state.open.get(sid);
  if (entry && entry.kind === "claude") {
    // A deferred (not-yet-resumed) tab has no live process — it's already
    // stashed on disk, so just drop the placeholder.
    if (!entry.deferred) {
      await invoke("stash_session", { sessionId: sid }).catch(console.error);
    }
    dropTerminal(sid);
    refreshSessions();
    return;
  }
  await detachSession(sid);
}

/// Detach (keep session running in the backend). Shell terminals are
/// killed instead — a detached shell has nothing to resume. View tabs
/// just close.
async function detachSession(sid) {
  const entry = state.open.get(sid);
  if (entry && entry.kind === "browser") {
    // Closing a browser tab destroys its webview — nothing to keep alive.
    if (entry.created) await invoke("browser_close_tab", { tab: entry.tabId }).catch(() => {});
  } else if (entry && entry.term) {
    try {
      if (isShellTerm(sid)) await invoke("close_terminal", { sessionId: sid });
      else await invoke("close_session", { sessionId: sid });
    } catch (e) {
      console.error("close_session failed:", e);
    }
  }
  dropTerminal(sid);
}

/// Remove the local terminal/view for a tab (after detach/stash/kill/exit).
/// Its pane stays, empty, so the layout survives; closing a pane is its own act.
function dropTerminal(sid) {
  const entry = state.open.get(sid);
  if (!entry) return;
  if (entry.term) entry.term.dispose();
  entry.el.remove();
  state.open.delete(sid);
  for (const w of state.workspaces) {
    w.panes = w.panes.map((p) => (p === sid ? null : p));
    // Shell terminals, browser and view tabs leave ownership on close — the
    // session prune intentionally skips them, so nothing else would.
    if (!isRealSessionId(sid)) {
      w.sessions = w.sessions.filter((x) => x !== sid);
    }
  }
  saveWorkspaces();
  if (state.activeTab === sid) syncActiveToFocused();
  renderPanes();
  renderTabs();
  renderSidebar();
}

// ── View tabs (conversation / subagents / diff in the main area) ──

/// Open (or focus) a non-terminal content tab. `build(el)` fills it.
function openViewTab(key, name, build) {
  // A view tab owned elsewhere (moved there, or following its session) opens
  // there, like a session; a new one belongs to the workspace it opened in.
  const owner = tabWorkspace(key);
  if (owner >= 0 && owner !== state.activeWs) switchWorkspace(owner);
  if (owner === -1) claimSession(key);
  if (state.open.has(key)) {
    // Rebuild content so reopening shows fresh data
    const entry = state.open.get(key);
    entry.el.innerHTML = "";
    assignToFocusedPane(key);
    build(entry.el);
    return;
  }
  const el = document.createElement("div");
  el.className = "view-wrap";
  state.open.set(key, { kind: "view", el, name });
  assignToFocusedPane(key);
  build(el);
}

function openConversationTab(s) {
  openViewTab(`view:conv:${s.id}`, `🗨 ${displayName(s)}`, async (el) => {
    el.innerHTML = "<h4>CONVERSATION</h4><p class='hint'>loading…</p>";
    try {
      const msgs = await invoke("get_conversation", {
        project: s.project,
        sessionId: s.id,
      });
      el.innerHTML = "<h4>CONVERSATION</h4>";
      renderChat(el, msgs);
    } catch (e) {
      el.innerHTML = `<h4>CONVERSATION</h4><p class='hint'>failed: ${escapeHtml(e)}</p>`;
    }
  });
}

function openSubagentsTab(s) {
  openViewTab(`view:subs:${s.id}`, `⛭ ${displayName(s)}`, (el) => buildSubagentsList(el, s));
}

async function buildSubagentsList(el, s) {
  el.innerHTML = "<h4>SUBAGENTS</h4><p class='hint'>loading…</p>";
  try {
    const subs = await invoke("get_subagents", {
      project: s.project,
      sessionId: s.id,
    });
    el.innerHTML = `<h4>SUBAGENTS (${subs.length})</h4>`;
    if (!subs.length) {
      el.innerHTML += "<p class='hint'>no subagents — they appear when this session spawns Task agents</p>";
      return;
    }
    for (const sub of subs) {
      const row = document.createElement("div");
      row.className = "row-item";
      row.innerHTML = `<span class="list-icon">${svgIcon("zap", 12)}</span><span>${escapeHtml(
        sub.agent_type || sub.id
      )}</span><span class="dim">${escapeHtml(sub.summary || "")}</span>`;
      row.onclick = async () => {
        el.innerHTML = `<div class="row-item back">← all subagents</div><h4>SUBAGENT · ${escapeHtml(
          sub.agent_type || sub.id
        )}</h4>`;
        el.querySelector(".back").onclick = () => buildSubagentsList(el, s);
        try {
          const msgs = await invoke("get_subagent_conversation", {
            project: s.project,
            sessionId: s.id,
            agentId: sub.id,
          });
          renderChat(el, msgs);
        } catch (e) {
          el.innerHTML += `<p class='hint'>failed: ${escapeHtml(e)}</p>`;
        }
      };
      el.appendChild(row);
    }
  } catch (e) {
    el.innerHTML = `<h4>SUBAGENTS</h4><p class='hint'>failed: ${escapeHtml(e)}</p>`;
  }
}

// ── Diff viewer ─────────────────────────────────────────────────
// One viewer for every directory diff: the session ± tab, Files' "Show
// changes", a file history's commits and a blame line's commit. Pure half:
// diff-view.js (parsing: wf-diff.js); backend: diff_dir / git_refs / git_log /
// git_blame. Behaviour: docs/gui.md → Diff viewer.

const diffPrefs = { ...DiffView.DIFF_PREF_DEFAULTS };
// Past this many changed lines a file opens collapsed; past the total, all do.
const DV_FILE_COLLAPSE = 600;
const DV_TOTAL_COLLAPSE = 6000;

function openDiffTab(s) {
  const dir = sessionDir(s);
  if (!dir) {
    flashToast("This session has no working directory");
    return;
  }
  openDiffViewer({ key: `view:diff:${s.id}`, title: displayName(s), dir });
}

/// A diff viewer tab. `spec`: `{ title, dir, target?, rev?, paths?, key? }`,
/// `target`/`rev` as `diff_dir` takes them (default: uncommitted changes).
function openDiffViewer(spec) {
  const paths = spec.paths || [];
  const key =
    spec.key || `view:changes:${spec.dir}${spec.rev ? `@${spec.rev}` : ""}${paths.length ? `|${paths.join(",")}` : ""}`;
  openViewTab(key, `± ${spec.title}`, (el) =>
    mountDiffViewer(el, { target: "head", rev: null, ...spec, paths })
  );
}

/// One commit's own changes (a blame line, a history row).
function openCommitDiff(dir, sha, subject = "") {
  openDiffViewer({
    key: `view:commit:${dir}@${sha}`,
    title: `${sha.slice(0, 7)}${subject ? ` ${subject}` : ""}`,
    dir,
    target: "commit",
    rev: sha,
  });
}

/// Build a viewer into `el`. `embedded`: inside the file history, which owns
/// the target and shows one file, so no compare picker and no navigator.
function mountDiffViewer(el, spec, { embedded = false } = {}) {
  el.classList.add("dv-host");
  if (embedded) el.classList.add("dv-embedded");
  el.tabIndex = -1;
  el.innerHTML = `
    <div class="dv-toolbar">
      <button class="dv-compare" type="button" title="Compare with… — local changes, a branch, a tag or a commit"></button>
      <span class="dv-summary"></span>
      <span class="spacer"></span>
      <span class="dv-seg" role="group" aria-label="Layout">
        <button type="button" data-mode="unified" title="Unified">${svgIcon("rows", 13)}</button>
        <button type="button" data-mode="split" title="Side by side">${svgIcon("columns", 13)}</button>
      </span>
      <select class="dv-context" title="Lines of context around each change"></select>
      <button type="button" class="icon-btn mini dv-pref" data-pref="wrap" title="Soft-wrap long lines">${svgIcon("wrap", 13)}</button>
      <button type="button" class="icon-btn mini dv-pref" data-pref="ignoreWhitespace" title="Ignore whitespace changes">${svgIcon("space", 13)}</button>
      <button type="button" class="icon-btn mini dv-pref" data-pref="untracked" title="Include untracked files">${svgIcon("file-plus", 13)}</button>
      <span class="dv-sep"></span>
      <button type="button" class="icon-btn mini" data-act="prev" title="Previous change (⇧F7)">${svgIcon("arrow-up", 13)}</button>
      <button type="button" class="icon-btn mini" data-act="next" title="Next change (F7)">${svgIcon("arrow-down", 13)}</button>
      <button type="button" class="icon-btn mini" data-act="expand" title="Expand all files">${svgIcon("expand", 13)}</button>
      <button type="button" class="icon-btn mini" data-act="collapse" title="Collapse all files">${svgIcon("collapse", 13)}</button>
      <button type="button" class="icon-btn mini dv-pref" data-pref="nav" title="Show the file list">${svgIcon("sidebar", 13)}</button>
      <button type="button" class="icon-btn mini" data-act="reload" title="Refresh">${svgIcon("reload", 13)}</button>
    </div>
    <div class="dv-main">
      <nav class="dv-nav">
        <input class="dv-filter" type="search" placeholder="Filter files…" autocomplete="off" spellcheck="false" />
        <div class="dv-tree"></div>
      </nav>
      <div class="dv-files"></div>
    </div>`;
  const v = {
    el,
    spec,
    embedded,
    files: [],
    top: null,
    error: null,
    query: "",
    collapsed: new Set(), // paths
    navClosed: new Set(), // navigator folders
    active: null,
    loaded: false,
    seq: 0,
    choices: null,
  };
  const ctx = el.querySelector(".dv-context");
  for (const n of DiffView.CONTEXT_CHOICES) {
    const o = document.createElement("option");
    o.value = n === null ? "" : String(n);
    o.textContent = n === null ? "3 lines" : n >= 100000 ? "Whole file" : `${n} lines`;
    ctx.appendChild(o);
  }
  ctx.onchange = () => setDiffPref(v, "context", ctx.value === "" ? null : Number(ctx.value));
  el.querySelector(".dv-compare").onclick = (ev) => openComparePicker(v, ev.currentTarget);
  for (const b of el.querySelectorAll(".dv-seg button")) b.onclick = () => setDiffPref(v, "mode", b.dataset.mode);
  for (const b of el.querySelectorAll(".dv-pref")) b.onclick = () => setDiffPref(v, b.dataset.pref, !diffPrefs[b.dataset.pref]);
  for (const b of el.querySelectorAll("[data-act]")) b.onclick = () => diffViewerAction(v, b.dataset.act);
  const filter = el.querySelector(".dv-filter");
  filter.addEventListener("input", () => {
    v.query = filter.value.trim();
    renderDiffNav(v);
    applyDiffFilter(v);
  });
  const files = el.querySelector(".dv-files");
  let ticking = false;
  files.addEventListener("scroll", () => {
    if (ticking) return;
    ticking = true;
    requestAnimationFrame(() => {
      ticking = false;
      trackActiveDiffFile(v);
    });
  });
  el.addEventListener("keydown", (e) => {
    if (e.key === "F7") {
      e.preventDefault();
      diffStep(v, e.shiftKey ? -1 : 1);
    }
  });
  syncDiffToolbar(v);
  loadDiffViewer(v);
  return v;
}

async function loadDiffViewer(v) {
  const seq = ++v.seq;
  const filesEl = v.el.querySelector(".dv-files");
  if (!v.loaded) filesEl.innerHTML = "<p class='hint dv-pad'>loading…</p>";
  const spec = v.spec;
  const request = (paths) =>
    invoke("diff_dir", {
      dir: spec.dir,
      opts: {
        target: spec.target,
        rev: spec.rev,
        paths,
        ignoreWhitespace: diffPrefs.ignoreWhitespace,
        untracked: diffPrefs.untracked,
        context: diffPrefs.context,
      },
    });
  try {
    let res = await request(spec.paths);
    // A history row of a file that was renamed since: show the whole commit.
    if (spec.target === "commit" && spec.paths.length && !res.text.trim()) res = await request([]);
    if (seq !== v.seq) return;
    v.top = res.top;
    v.files = parseUnifiedDiff(res.text);
    v.error = null;
  } catch (e) {
    if (seq !== v.seq) return;
    v.files = [];
    v.error = String(e);
  }
  const total = v.files.reduce((n, f) => n + diffFileChangedLines(f), 0);
  const seen = new Set(v.files.map(diffFilePath));
  for (const p of [...v.collapsed]) if (!seen.has(p)) v.collapsed.delete(p);
  // One file (a history row, a file's own changes) is the point of the view: never folded.
  if (!v.loaded && v.files.length > 1) {
    for (const f of v.files) {
      if (total > DV_TOTAL_COLLAPSE || diffFileChangedLines(f) > DV_FILE_COLLAPSE) v.collapsed.add(diffFilePath(f));
    }
  }
  v.loaded = true;
  renderDiffViewer(v);
}

/// A preference change: layout and wrapping repaint, the rest re-run git.
function setDiffPref(v, key, value) {
  diffPrefs[key] = value;
  saveWorkspaces();
  syncDiffToolbar(v);
  if (key === "mode") renderDiffFiles(v);
  else if (key === "wrap" || key === "nav") return;
  else loadDiffViewer(v);
}

function diffViewerAction(v, act) {
  if (act === "reload") loadDiffViewer(v);
  else if (act === "next") diffStep(v, 1);
  else if (act === "prev") diffStep(v, -1);
  else if (act === "expand" || act === "collapse") {
    v.collapsed = act === "collapse" ? new Set(v.files.map(diffFilePath)) : new Set();
    renderDiffFiles(v);
  }
}

function syncDiffToolbar(v) {
  const el = v.el;
  el.classList.toggle("dv-wrap", diffPrefs.wrap);
  el.classList.toggle("dv-no-nav", !diffPrefs.nav || v.embedded);
  const cmp = el.querySelector(".dv-compare");
  cmp.innerHTML = `${svgIcon("git-branch", 12)}<span>${escapeHtml(DiffView.targetLabel(v.spec.target, v.spec.rev))}</span>${svgIcon("chevron", 10)}`;
  cmp.classList.toggle("hidden", v.embedded);
  for (const b of el.querySelectorAll(".dv-seg button")) b.classList.toggle("on", b.dataset.mode === diffPrefs.mode);
  for (const b of el.querySelectorAll(".dv-pref")) b.classList.toggle("on", !!diffPrefs[b.dataset.pref]);
  const untracked = el.querySelector('[data-pref="untracked"]');
  untracked.disabled = !DiffView.hasWorkTree(v.spec.target);
  untracked.classList.toggle("hidden", v.embedded);
  el.querySelector('[data-pref="nav"]').classList.toggle("hidden", v.embedded);
  el.querySelector(".dv-context").value = diffPrefs.context === null ? "" : String(diffPrefs.context);
}

function renderDiffViewer(v) {
  syncDiffToolbar(v);
  const sum = v.el.querySelector(".dv-summary");
  let adds = 0;
  let dels = 0;
  for (const f of v.files) {
    const s = DiffView.fileStats(f);
    adds += s.adds;
    dels += s.dels;
  }
  sum.innerHTML = v.files.length
    ? `${v.files.length} file${v.files.length === 1 ? "" : "s"} <span class="add">+${adds}</span> <span class="del">−${dels}</span>`
    : "";
  renderDiffNav(v);
  renderDiffFiles(v);
}

/// The navigator: the changed files as a folder tree, filtered like the
/// cards; a click jumps to (and opens) the file.
function renderDiffNav(v) {
  const tree = v.el.querySelector(".dv-tree");
  tree.innerHTML = "";
  const paths = v.files.map(diffFilePath);
  let skipBelow = Infinity;
  for (const row of DiffView.navRows(paths)) {
    if (row.depth > skipBelow) continue;
    skipBelow = Infinity;
    const item = document.createElement("div");
    item.style.paddingLeft = `${8 + row.depth * 12}px`;
    if (row.kind === "dir") {
      const closed = v.navClosed.has(row.path);
      if (closed) skipBelow = row.depth;
      item.className = "dv-tree-dir";
      item.innerHTML = `<span class="note-caret ${closed ? "" : "open"}">${svgIcon("chevron", 10)}</span>${svgIcon(
        closed ? "folder" : "folder-open",
        12
      )}<span class="dv-tree-name">${escapeHtml(row.name)}</span>`;
      item.onclick = () => {
        if (closed) v.navClosed.delete(row.path);
        else v.navClosed.add(row.path);
        renderDiffNav(v);
      };
    } else {
      const f = v.files[row.index];
      const path = paths[row.index];
      if (!DiffView.matchesQuery(path, v.query)) continue;
      const status = DiffView.fileStatus(f);
      const s = DiffView.fileStats(f);
      item.className = "dv-tree-file" + (v.active === path ? " active" : "");
      item.dataset.path = path;
      item.title = path;
      item.innerHTML = `<span class="dv-badge s-${status}">${DiffView.STATUS_LETTERS[status]}</span><span class="dv-tree-name">${escapeHtml(
        row.name
      )}</span><span class="dv-tree-stat"><span class="add">+${s.adds}</span><span class="del">−${s.dels}</span></span>`;
      item.onclick = () => (v.onPick ? v.onPick(path) : revealDiffFile(v, path));
    }
    tree.appendChild(item);
  }
}

function applyDiffFilter(v) {
  for (const card of v.el.querySelectorAll(".dv-file")) {
    card.classList.toggle("hidden", !DiffView.matchesQuery(card.dataset.path, v.query));
  }
}

function revealDiffFile(v, path) {
  if (v.collapsed.delete(path)) renderDiffFiles(v);
  const card = [...v.el.querySelectorAll(".dv-file")].find((c) => c.dataset.path === path);
  if (!card) return;
  v.el.querySelector(".dv-files").scrollTop = card.offsetTop;
  v.active = path;
  renderDiffNav(v);
}

/// The navigator highlights the file whose card is at the top of the view.
function trackActiveDiffFile(v) {
  const box = v.el.querySelector(".dv-files");
  let active = null;
  for (const card of box.querySelectorAll(".dv-file:not(.hidden)")) {
    if (card.offsetTop <= box.scrollTop + 4) active = card.dataset.path;
    else break;
  }
  if (active === v.active) return;
  v.active = active;
  for (const row of v.el.querySelectorAll(".dv-tree-file")) row.classList.toggle("active", row.dataset.path === active);
}

/// The absolute path of a diff path (diff paths are repo-root relative).
function diffAbsPath(v, path) {
  return v.top ? `${v.top}/${path}` : joinPath(v.spec.dir, path);
}

function renderDiffFiles(v) {
  const box = v.el.querySelector(".dv-files");
  const scroll = box.scrollTop;
  box.innerHTML = "";
  if (v.error) {
    box.innerHTML = `<p class="hint dv-pad">${escapeHtml(v.error)}</p>`;
    return;
  }
  if (!v.files.length) {
    const what = DiffView.targetLabel(v.spec.target, v.spec.rev).toLowerCase();
    box.innerHTML = `<div class="dv-empty">${svgIcon("git-commit", 28)}<p>No changes</p><p class="dim">${escapeHtml(what)}</p></div>`;
    return;
  }
  const frag = document.createDocumentFragment();
  for (const f of v.files) frag.appendChild(buildDiffFile(v, f));
  box.appendChild(frag);
  applyDiffFilter(v);
  box.scrollTop = scroll;
}

function buildDiffFile(v, f) {
  const path = diffFilePath(f);
  const status = DiffView.fileStatus(f);
  const { adds, dels } = DiffView.fileStats(f);
  const collapsed = v.collapsed.has(path);
  const card = document.createElement("section");
  card.className = "dv-file" + (collapsed ? " collapsed" : "");
  card.dataset.path = path;
  const slash = path.lastIndexOf("/");
  const blocks = DiffView.statBlocks(adds, dels)
    .map((b) => `<i class="dv-block ${b}"></i>`)
    .join("");
  const head = document.createElement("div");
  head.className = "dv-file-head";
  head.innerHTML =
    `<span class="note-caret ${collapsed ? "" : "open"}">${svgIcon("chevron", 11)}</span>` +
    `<span class="dv-badge s-${status}" title="${status}">${DiffView.STATUS_LETTERS[status]}</span>` +
    `<span class="dv-file-path"><span class="dim">${escapeHtml(slash >= 0 ? path.slice(0, slash + 1) : "")}</span>${escapeHtml(
      path.slice(slash + 1)
    )}</span>` +
    (f.renamedFrom ? `<span class="dim dv-renamed">← ${escapeHtml(f.renamedFrom)}</span>` : "") +
    `<span class="dv-file-stat"><span class="add">+${adds}</span> <span class="del">−${dels}</span><span class="dv-blocks">${blocks}</span></span>` +
    `<span class="dv-file-actions"></span>`;
  const actions = head.querySelector(".dv-file-actions");
  const action = (icon, title, fn) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "icon-btn mini";
    b.innerHTML = svgIcon(icon, 12);
    b.title = title;
    b.onclick = (ev) => {
      ev.stopPropagation();
      fn(ev);
    };
    actions.appendChild(b);
  };
  const abs = diffAbsPath(v, path);
  action("copy", "Copy path", () => copyText(path, "path"));
  if (status !== "deleted") {
    action("file", "Open the file", () => openFilePreview(abs, { keep: true }));
    action("check", "Edit here — or double-click any line to edit it", () =>
      openFilePreview(abs, { edit: true, line: firstChangedLine(f) })
    );
    action("pencil", "Open in an editor…", (ev) => openScratchInEditor({ title: path, path: abs }, ev.clientX, ev.clientY));
  }
  if (v.top && !v.embedded) action("history", "Show history", () => openFileHistory(v.top, path));
  head.onclick = () => {
    if (v.collapsed.has(path)) v.collapsed.delete(path);
    else v.collapsed.add(path);
    const fresh = buildDiffFile(v, f);
    card.replaceWith(fresh);
  };
  card.appendChild(head);
  if (!collapsed) {
    const fileBody = buildDiffFileBody(f, status);
    // Double-click a line: the file opens in the editor at that line.
    if (status !== "deleted") {
      fileBody.title = "Double-click a line to edit it here";
      fileBody.ondblclick = (ev) => {
        const row = ev.target.closest && ev.target.closest("[data-ln]");
        if (!row) return;
        ev.preventDefault();
        window.getSelection?.()?.removeAllRanges();
        openFilePreview(abs, { edit: true, line: Number(row.dataset.ln) });
      };
    }
    card.appendChild(fileBody);
  }
  return card;
}

/// The first changed line of a file diff, in the current file.
function firstChangedLine(f) {
  for (const h of f.hunks || []) {
    const k = h.lines.findIndex((l) => l.kind !== "ctx");
    if (k >= 0) return DiffView.editLineFor(h.lines, k);
  }
  return 1;
}

/// A file's hunks in the current layout, word changes marked. Rows that start
/// a run of changes carry `dv-start` — what F7 steps through.
function buildDiffFileBody(f, status) {
  const body = document.createElement("div");
  body.className = "dv-file-body";
  if (f.binary || !f.hunks.length) {
    const note = f.binary
      ? "Binary file"
      : status === "renamed"
        ? "Renamed, content unchanged"
        : status === "added"
          ? "Empty or too large to show"
          : "Mode change only";
    body.innerHTML = `<div class="dv-note">${escapeHtml(note)}</div>`;
    return body;
  }
  const split = diffPrefs.mode === "split";
  const html = [];
  const num = (n) => `<span class="dv-ln">${n ?? ""}</span>`;
  for (const h of f.hunks) {
    const m = /^(@@[^@]*@@)(.*)$/.exec(h.header);
    html.push(
      `<div class="dv-hunk"><span>${escapeHtml(m ? m[1] : h.header)}</span><span class="dim">${escapeHtml(m ? m[2] : "")}</span></div>`
    );
    const marks = DiffView.hunkWordMarks(h.lines);
    const text = (k) => DiffView.markedHtml(h.lines[k].text, marks.get(k));
    if (!split) {
      h.lines.forEach((l, k) => {
        const start = l.kind !== "ctx" && (k === 0 || h.lines[k - 1].kind === "ctx");
        const sign = l.kind === "add" ? "+" : l.kind === "del" ? "−" : " ";
        html.push(
          `<div class="dv-row ${l.kind}${start ? " dv-start" : ""}" data-ln="${DiffView.editLineFor(h.lines, k)}">${num(l.oldNo)}${num(l.newNo)}<span class="dv-sign">${sign}</span><span class="dv-code">${text(k)}</span></div>`
        );
      });
    } else {
      let prevCtx = true;
      for (const r of DiffView.splitRows(h.lines)) {
        const ctx = r.left !== null && r.left === r.right;
        const half = (k, side) => {
          if (k === null) return `<div class="dv-half empty"><span class="dv-ln"></span><span class="dv-code"></span></div>`;
          const l = h.lines[k];
          const kind = ctx ? "ctx" : l.kind;
          return `<div class="dv-half ${kind}" data-ln="${DiffView.editLineFor(h.lines, k)}">${num(side === "old" ? l.oldNo : l.newNo)}<span class="dv-code">${text(k)}</span></div>`;
        };
        html.push(
          `<div class="dv-row split${!ctx && prevCtx ? " dv-start" : ""}">${half(r.left, "old")}${half(r.right, "new")}</div>`
        );
        prevCtx = ctx;
      }
    }
  }
  body.innerHTML = html.join("");
  return body;
}

/// F7 / ⇧F7: the next or previous run of changes below or above the top of
/// the view, wrapping around. Collapsed files are skipped.
function diffStep(v, dir) {
  const box = v.el.querySelector(".dv-files");
  const starts = [...box.querySelectorAll(".dv-file:not(.hidden) .dv-start")];
  if (!starts.length) {
    flashToast("No changes to step through");
    return;
  }
  const top = box.getBoundingClientRect().top + 48;
  const pos = starts.map((s) => s.getBoundingClientRect().top - top);
  let i = dir > 0 ? pos.findIndex((p) => p > 2) : pos.map((p) => p < -2).lastIndexOf(true);
  if (i < 0) i = DiffView.stepChange(starts.length, -1, dir);
  const el = starts[i];
  el.scrollIntoView({ block: "center" });
  el.classList.remove("dv-flash");
  void el.offsetWidth;
  el.classList.add("dv-flash");
}

/// The Compare with… picker: searchable, grouped, keyboard-driven. Refs and
/// recent commits are read on first open.
async function openComparePicker(v, anchor) {
  v.el.querySelector(".dv-picker")?.remove();
  const pop = document.createElement("div");
  pop.className = "dv-picker";
  pop.innerHTML = `<input type="search" placeholder="Branch, tag or commit…" autocomplete="off" spellcheck="false" /><div class="dv-picker-list"><p class="hint dv-pad">loading…</p></div>`;
  const r = anchor.getBoundingClientRect();
  const host = v.el.getBoundingClientRect();
  pop.style.left = `${r.left - host.left}px`;
  pop.style.top = `${r.bottom - host.top + 4}px`;
  v.el.appendChild(pop);
  const input = pop.querySelector("input");
  const list = pop.querySelector(".dv-picker-list");
  input.focus();
  const close = () => {
    pop.remove();
    document.removeEventListener("mousedown", outside, true);
  };
  const outside = (e) => {
    if (!pop.contains(e.target) && e.target !== anchor && !anchor.contains(e.target)) close();
  };
  document.addEventListener("mousedown", outside, true);
  if (!v.choices) {
    try {
      const [refs, commits] = await Promise.all([
        invoke("git_refs", { dir: v.spec.dir }),
        invoke("git_log", { dir: v.spec.dir, path: null, limit: 30 }),
      ]);
      v.choices = DiffView.compareChoices({ refs: refs.refs, defaultBranch: refs.defaultBranch, commits });
    } catch (e) {
      dlog(`compare picker: ${e}`);
      v.choices = DiffView.compareChoices({});
    }
  }
  if (!pop.isConnected) return;
  let sel = 0;
  let flat = [];
  const pick = (it) => {
    close();
    v.spec.target = it.target;
    v.spec.rev = it.rev ?? null;
    v.loaded = false;
    v.collapsed.clear();
    syncDiffToolbar(v);
    loadDiffViewer(v);
  };
  const paint = () => {
    list.innerHTML = "";
    flat = [];
    for (const g of v.choices) {
      const items = g.items.filter((it) => DiffView.matchesQuery(`${it.label} ${it.detail || ""}`, input.value));
      if (!items.length) continue;
      const h = document.createElement("div");
      h.className = "dv-picker-group";
      h.textContent = g.label;
      list.appendChild(h);
      for (const it of items) {
        const row = document.createElement("div");
        const current = it.target === v.spec.target && (it.rev ?? null) === (v.spec.rev ?? null);
        row.className = "dv-picker-row" + (flat.length === sel ? " sel" : "") + (current ? " current" : "");
        row.innerHTML = `<span class="dv-picker-label">${escapeHtml(it.label)}</span><span class="dim">${escapeHtml(it.detail || "")}</span>`;
        row.onclick = () => pick(it);
        flat.push(it);
        list.appendChild(row);
      }
    }
    if (!flat.length) list.innerHTML = "<p class='hint dv-pad'>Nothing matches.</p>";
    list.querySelector(".sel")?.scrollIntoView({ block: "nearest" });
  };
  input.oninput = () => {
    sel = 0;
    paint();
  };
  input.onkeydown = (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      sel = Math.max(0, Math.min(flat.length - 1, sel + (e.key === "ArrowDown" ? 1 : -1)));
      paint();
    } else if (e.key === "Enter" && flat[sel]) {
      e.preventDefault();
      pick(flat[sel]);
    } else if (e.key === "Escape") {
      e.stopPropagation();
      close();
    }
  };
  paint();
}

/// A file's history (IntelliJ's Show History): its commits on the left — the
/// working tree's changes first — and the selected one's diff of that file.
/// `dir` is where git runs, `rel` the file relative to it.
function openFileHistory(dir, rel) {
  const abs = joinPath(dir, rel);
  openViewTab(`view:history:${abs}`, `◷ ${rel.split("/").pop()}`, (el) => mountFileHistory(el, dir, rel));
}

async function mountFileHistory(el, dir, rel) {
  el.classList.add("dv-history-host");
  el.innerHTML = `<div class="dv-history">
      <aside class="dv-commits">
        <div class="dv-commits-head">${svgIcon("history", 12)}<span title="${escapeHtml(rel)}">${escapeHtml(rel)}</span></div>
        <div class="dv-commit-list"><p class="hint dv-pad">loading…</p></div>
      </aside>
      <div class="dv-history-diff"></div>
    </div>`;
  const list = el.querySelector(".dv-commit-list");
  const pane = el.querySelector(".dv-history-diff");
  let commits = [];
  try {
    commits = await invoke("git_log", { dir, path: rel, limit: 200 });
  } catch (e) {
    list.innerHTML = `<p class="hint dv-pad">${escapeHtml(String(e))}</p>`;
    return;
  }
  const rows = [
    { target: "head", rev: null, label: "Working tree", detail: "uncommitted changes" },
    ...commits.map((c) => ({
      target: "commit",
      rev: c.sha,
      label: c.subject,
      detail: `${c.short} · ${c.author} · ${DiffView.relTime(c.time)}`,
    })),
  ];
  list.innerHTML = "";
  const select = (row, item) => {
    for (const x of list.querySelectorAll(".dv-commit")) x.classList.toggle("active", x === item);
    pane.innerHTML = "";
    const host = document.createElement("div");
    pane.appendChild(host);
    mountDiffViewer(host, { dir, target: row.target, rev: row.rev, paths: [rel], title: rel }, { embedded: true });
  };
  rows.forEach((row, i) => {
    const item = document.createElement("div");
    item.className = "dv-commit" + (row.target === "head" ? " worktree" : "");
    item.innerHTML = `<div class="dv-commit-subject">${escapeHtml(row.label)}</div><div class="dim">${escapeHtml(row.detail)}</div>`;
    item.onclick = () => select(row, item);
    if (row.rev) {
      item.oncontextmenu = (ev) => {
        ev.preventDefault();
        showContextMenu(ev.clientX, ev.clientY, [
          { label: "Show the whole commit", icon: "git-commit", action: () => openCommitDiff(dir, row.rev, row.label) },
          { label: "Copy commit id", icon: "copy", action: () => copyText(row.rev, "commit id") },
        ]);
      };
    }
    list.appendChild(item);
    if (i === 0) select(row, item);
  });
  if (!commits.length) {
    const none = document.createElement("p");
    none.className = "hint dv-pad";
    none.textContent = "No commits touch this file yet.";
    list.appendChild(none);
  }
}

/// The preview's Annotate gutter (IntelliJ's blame): who last changed each
/// line, the commit named where its run starts, tinted by age; a click opens
/// that commit.
async function renderBlameGutter(code, abs) {
  const dir = abs.slice(0, abs.lastIndexOf("/")) || "/";
  const name = abs.split("/").pop();
  let blame;
  try {
    blame = await invoke("git_blame", { dir, path: name });
  } catch (e) {
    flashToast(`Annotate: ${e}`);
    return false;
  }
  if (!code.isConnected) return false;
  const rows = DiffView.blameRows(blame);
  const gutter = document.createElement("pre");
  gutter.className = "file-blame";
  gutter.innerHTML = rows
    .map((r) => {
      const label = r.first ? `${r.short || "·······"} ${r.author.split(" ")[0].slice(0, 10).padEnd(10)} ${r.when}` : "";
      const tip = r.uncommitted ? "Not committed yet" : `${r.short} ${r.author} · ${r.when}\n${r.summary}`;
      return `<span class="ba-${r.age}${r.uncommitted ? " ba-new" : ""}" data-sha="${r.uncommitted ? "" : r.sha}" title="${escapeHtml(tip)}">${escapeHtml(label) || " "}</span>`;
    })
    .join("\n");
  gutter.onclick = (ev) => {
    const sha = ev.target.closest("[data-sha]")?.dataset.sha;
    if (!sha) return;
    const r = rows.find((x) => x.sha === sha);
    openCommitDiff(dir, sha, r ? r.summary : "");
  };
  code.prepend(gutter);
  return true;
}

// ── Details panel ───────────────────────────────────────────────

// Session id whose shell is currently built in #details-body. The shell is
// rebuilt only when this changes; refresh cycles just update field values
// in place so #d-out (conversation, subagents, IDE picker…) is never wiped.
let detailsShellFor = null;

function showDetails(sid) {
  state.detailsFor = sid;
  openDetailsPanel("Session");
  renderDetails();
}

/// Open the inspector (session details) as the layout presents it —
/// see `rightPanelOpening`.
function openDetailsPanel(title) {
  rightPanelOpening("details");
  $("details-title").textContent = title;
  $("details").classList.remove("hidden");
  $("details-btn").classList.add("on");
  afterRightPanelOpened();
}

function detailsShown() {
  return !$("details").classList.contains("hidden");
}

/// The right-hand panels (Files ⌘E, Inspector ⓘ) follow the layout's
/// `panels` mode (layout.js): Classic stacks them, Rail shows one at a time,
/// Topbar opens them as drawers over the panes. Called before a panel shows,
/// it closes whichever the mode says must make room.
function rightPanelOpening(which) {
  const open = [filesPanel.open ? "files" : null, detailsShown() ? "details" : null].filter(Boolean);
  const keep = SidebarLayout.rightPanelsAfterOpen(sidebarPlanNow().panels, open, which);
  if (filesPanel.open && !keep.includes("files")) toggleFilesPanel(false);
  if (detailsShown() && !keep.includes("details")) hideDetails();
}

/// After a right panel shows: a drawer paints over the panes, so the native
/// browser webviews hide (syncBrowserWebviews keeps them hidden while it is
/// out); a docked panel re-fits the panes. Resizers only exist when docked.
function afterRightPanelOpened() {
  const overlay = sidebarPlanNow().panels === "overlay";
  $("files-resizer").classList.toggle("hidden", overlay || !filesPanel.open);
  $("details-resizer").classList.toggle("hidden", overlay || !detailsShown());
  if (overlay) hideBrowserWebviews();
  else fitAll();
}

/// An open right-panel drawer (Topbar), if any.
function rightDrawerOpen() {
  return sidebarPlanNow().panels === "overlay" && (filesPanel.open || detailsShown());
}

function closeRightDrawers() {
  if (filesPanel.open) toggleFilesPanel(false);
  if (detailsShown()) hideDetails();
}

/// Whether something painted over the panes is out: the native browser
/// webviews must stay hidden under it (they paint over all DOM).
function overlayOut() {
  return (
    !!document.querySelector(".settings-backdrop:not(.hidden)") ||
    (currentLayout().overlay && panelOut) ||
    railSettingsOpen ||
    rightDrawerOpen()
  );
}

function hideDetails() {
  state.detailsFor = null;
  detailsShellFor = null;
  $("details").classList.add("hidden");
  $("details-resizer").classList.add("hidden");
  $("details-btn").classList.remove("on");
  fitAll();
}

function kv(k, v, id = "") {
  return `<div class="kv"><span class="k">${k}</span><span class="v"${
    id ? ` id="${id}"` : ""
  }>${escapeHtml(v || "—")}</span></div>`;
}

// Quotes too: the result also lands inside attribute values.
function escapeHtml(s) {
  return String(s)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

// Render markdown into an element. DOMPurify is load-bearing, not cosmetic:
// there is no CSP and withGlobalTauri is on, so unsanitized agent-generated
// markdown (plan.md!) could reach window.__TAURI__.core.invoke via an
// injected handler. Everything markdown goes through here.
function renderMarkdown(el, md) {
  let html;
  try {
    html = marked.parse(md ?? "", { async: false });
  } catch (e) {
    el.textContent = md ?? "";
    return;
  }
  el.innerHTML = DOMPurify.sanitize(html, { FORBID_TAGS: ["style", "form"] });
  // Neutralize link navigation inside the webview: markdown links open via
  // the OS/system browser path, never by navigating the app webview.
  for (const a of el.querySelectorAll("a[href]")) {
    a.addEventListener("click", (ev) => {
      ev.preventDefault();
      const href = a.getAttribute("href") || "";
      // Same decision as every other link: the setting says where links go,
      // and a plan's links are no different from a terminal's.
      if (/^\w+:/.test(href)) openLink(href);
      // An in-document anchor (a share's contents) scrolls to its heading.
      // No ids are added to the app's DOM: they could collide with its own.
      else if (href.startsWith("#")) markdownHeadingFor(el, href.slice(1))?.scrollIntoView({ block: "start" });
    });
  }
  // Fenced code in a language highlight.js knows gets the preview's colours.
  // Mermaid fences are drawn (renderMermaidIn), not coloured.
  const fences = [...el.querySelectorAll("pre > code[class*='language-']")].filter(
    (c) => !c.classList.contains("language-mermaid")
  );
  if (fences.length) {
    ensureHighlight().then((ok) => {
      for (const code of ok ? fences : []) {
        const lang = (/language-([\w+#-]+)/.exec(code.className) || [])[1];
        if (!lang || !hljs.getLanguage(lang) || !code.isConnected) continue;
        if (code.textContent.length > HIGHLIGHT_MAX_CHARS) continue;
        try {
          code.innerHTML = hljs.highlight(code.textContent, { language: lang, ignoreIllegals: true }).value;
          code.classList.add("hljs");
        } catch (e) {
          dlog(`highlight failed for a ${lang} fence: ${e}`);
        }
      }
    });
  }
}

/// The heading of rendered markdown that a `#slug` link names, by GitHub's
/// slug rule (`shareHeadingSlugs`), or null.
function markdownHeadingFor(el, slug) {
  const heads = [...el.querySelectorAll("h1, h2, h3, h4, h5, h6")];
  const slugs = shareHeadingSlugs(heads.map((h) => h.textContent));
  const i = slugs.indexOf(decodeURIComponent(slug));
  return i < 0 ? null : heads[i];
}

/// Lazy-load the vendored mermaid bundle (2.7MB — parsed only when a document
/// actually contains a diagram, never at boot). Resolves false when the
/// vendor file is missing, in which case the fenced code stays visible — the
/// readable fallback.
let mermaidLoading = null;
function ensureMermaid() {
  if (typeof mermaid !== "undefined") return Promise.resolve(true);
  if (!mermaidLoading) {
    mermaidLoading = new Promise((resolve) => {
      const s = document.createElement("script");
      s.src = "vendor/mermaid.min.js";
      s.onload = () => resolve(typeof mermaid !== "undefined");
      s.onerror = () => resolve(false);
      document.head.appendChild(s);
    });
  }
  return mermaidLoading;
}

let wfMermaidSeq = 0;
/// Render ```mermaid fences inside an element renderMarkdown just filled —
/// the explain documents carry architecture/flow diagrams, and any other may.
/// Each failure leaves that fence as visible code instead of a blank hole.
/// `themes` overrides the app's single theme: a saved page draws every
/// diagram once per mermaid theme (`["default", "dark"]`) and its own theme
/// shows one, since the reader may switch it after the colours are baked.
async function renderMermaidIn(el, { themes = null } = {}) {
  const blocks = el.querySelectorAll("pre > code.language-mermaid");
  if (!blocks.length) return;
  if (!(await ensureMermaid())) return;
  const appTheme = document.documentElement.classList.contains("theme-light") ? "default" : "dark";
  const want = themes && themes.length ? themes : [appTheme];
  const init = (theme) =>
    mermaid.initialize({
      startOnLoad: false,
      securityLevel: "strict",
      theme,
      // On a syntax error mermaid otherwise draws its "Syntax error in text"
      // bomb into <body>, below the whole app.
      suppressErrorRendering: true,
    });
  init(want[0]);
  for (const code of blocks) {
    if (!el.isConnected) return; // the tab was rebuilt while we loaded
    const id = `wf-mmd-${++wfMermaidSeq}`;
    const src = code.textContent || "";
    try {
      if (!(await mermaid.parse(src, { suppressErrors: true }))) {
        markBadMermaid(code, "the diagram has a syntax error");
        continue;
      }
      const drawn = [];
      for (const theme of want) {
        // Each drawing needs its own id: mermaid scopes the svg's styles to it.
        const rid = want.length > 1 ? `${id}-${theme}` : id;
        if (want.length > 1) init(theme);
        try {
          drawn.push({ theme, svg: (await mermaid.render(rid, src)).svg });
        } finally {
          removeMermaidLeftovers(rid);
        }
      }
      code.closest("pre").replaceWith(mermaidFigure(id, drawn, code));
    } catch (e) {
      dlog(`mermaid render failed: ${e}`);
      markBadMermaid(code, `the diagram could not be drawn: ${e}`);
    } finally {
      removeMermaidLeftovers(id);
    }
  }
}

/// A drawn fence keeps its source: Diagram / Source tabs that switch through
/// two radios and CSS alone, so they also work in a saved page with no
/// script. Styled by `.wf-mmd` in style.css and wf-share.js's DOC_STYLE.
/// `drawn` is `[{ theme, svg }]`; with both themes each holder is marked for
/// the page theme that shows it.
function mermaidFigure(id, drawn, code) {
  const fig = document.createElement("figure");
  fig.className = "wf-mmd";
  const name = `${id}-view`;
  const tabs = [
    ["d", "Diagram"],
    ["s", "Source"],
  ];
  const bar = document.createElement("div");
  bar.className = "wf-mmd-bar";
  for (const [k, label] of tabs) {
    const radio = document.createElement("input");
    radio.type = "radio";
    radio.name = name;
    radio.id = `${id}-${k}`;
    radio.className = `wf-mmd-${k}`;
    if (k === "d") radio.setAttribute("checked", "");
    fig.appendChild(radio);
    const l = document.createElement("label");
    l.htmlFor = radio.id;
    l.className = `wf-mmd-l${k}`;
    l.textContent = label;
    bar.appendChild(l);
  }
  fig.appendChild(bar);
  for (const { theme, svg } of drawn) {
    const holder = document.createElement("div");
    holder.className = "wf-mermaid";
    if (drawn.length > 1) holder.classList.add(theme === "dark" ? "wf-mmd-dark" : "wf-mmd-light");
    holder.innerHTML = svg;
    const root = holder.querySelector("svg");
    if (root && root.id) scopeSvgIds(root, root.id);
    fig.appendChild(holder);
  }
  const pre = document.createElement("pre");
  pre.className = "wf-mmd-src";
  pre.appendChild(code.cloneNode(true));
  fig.appendChild(pre);
  return fig;
}

/// Prefix every id inside a drawing with `scope` and follow its references.
/// Mermaid gives some defs fixed ids (`arrowhead` in sequence diagrams), so
/// two drawings in one page share the first one's markers — and when that
/// one is hidden (the other theme's drawing) the visible one has none.
function scopeSvgIds(svg, scope) {
  const renamed = new Map();
  for (const n of svg.querySelectorAll("[id]")) {
    if (n.id.startsWith(scope)) continue;
    renamed.set(n.id, `${scope}-${n.id}`);
    n.id = `${scope}-${n.id}`;
  }
  if (!renamed.size) return;
  const fix = (v) => v.replace(/#([\w.:-]+)/g, (m, id) => (renamed.has(id) ? `#${renamed.get(id)}` : m));
  for (const n of svg.querySelectorAll("*")) {
    for (const a of n.attributes) if (a.value.includes("#")) a.value = fix(a.value);
    if (n.localName === "style") n.textContent = fix(n.textContent);
  }
}

/// A fence mermaid could not draw stays as code, saying why.
function markBadMermaid(code, why) {
  const pre = code.closest("pre");
  if (!pre || pre.classList.contains("wf-mermaid-bad")) return;
  pre.classList.add("wf-mermaid-bad");
  pre.title = `${why} — shown as code`;
}

/// `mermaid.render` stages its work in `<body>` (`#d<id>`, `#i<id>`, the
/// `#<id>` svg) and leaves it there when it throws. Only direct children of
/// <body> are removed: the drawn svg itself carries `id` once it is placed.
function removeMermaidLeftovers(id) {
  for (const stray of [id, `d${id}`, `i${id}`]) {
    const n = document.getElementById(stray);
    if (n && n.parentNode === document.body) n.remove();
  }
}

/// Markdown → standalone HTML for a file that leaves the app: sanitized like
/// every render, mermaid drawn to inline SVG. The stage is attached off-screen
/// while it renders — `renderMermaidIn` skips a detached node, so a detached
/// stage exported its diagrams as bare code.
/// `idPrefix` keeps the heading ids of several documents in one page apart.
async function renderMarkdownForExport(md, idPrefix = "") {
  const stage = document.createElement("div");
  stage.style.cssText = "position:fixed;left:-10000px;top:0;width:900px;visibility:hidden";
  document.body.appendChild(stage);
  try {
    renderMarkdown(stage, md);
    await renderMermaidIn(stage, { themes: ["default", "dark"] });
    // A saved page is its own document, so its headings get the ids the
    // share's contents and cross-links point at.
    const heads = [...stage.querySelectorAll("h1, h2, h3, h4, h5, h6")];
    shareHeadingSlugs(heads.map((h) => h.textContent)).forEach((slug, i) => {
      heads[i].id = idPrefix + slug;
    });
    return stage.innerHTML;
  } finally {
    stage.remove();
  }
}

function renderDetails() {
  const body = $("details-body");
  const s = state.sessions.find((x) => x.id === state.detailsFor);
  if (!s) {
    body.innerHTML = "<p>Session not found.</p>";
    detailsShellFor = null;
    return;
  }
  if (detailsShellFor === s.id) {
    // Refresh tick: update the live fields without touching the DOM tree.
    const set = (id, v) => {
      const el = $(id);
      if (el) el.textContent = v || "—";
    };
    set("d-kv-name", displayName(s));
    set("d-kv-agents", s.subagent_count > 0 ? String(s.subagent_count) : "—");
    set("d-kv-modified", s.last_modified);
    set("d-kv-summary", s.summary || s.first_prompt || "—");
    const st = statusInfo(s);
    const stEl = $("d-kv-status");
    if (stEl) {
      stEl.className = `status-label ${st.cls}`;
      stEl.textContent = `${st.icon} ${st.label}`;
    }
    return;
  }
  detailsShellFor = s.id;
  const st = statusInfo(s);
  const agent = (AGENT_BADGES[s.agent] || AGENT_BADGES.claude).name;
  const where = s.cwd || s.project_path || "";
  // A path or id row copies on click: these are exactly the values one pastes
  // into a terminal or a ticket.
  const row = (k, v, { id = "", copy = false } = {}) =>
    `<div class="ins-row${copy && v ? " copyable" : ""}"${copy && v ? ` data-copy="${escapeHtml(v)}" data-what="${escapeHtml(k.toLowerCase())}" title="Click to copy"` : ""}>` +
    `<span class="k">${escapeHtml(k)}</span><span class="v"${id ? ` id="${id}"` : ""}>${escapeHtml(v || "—")}</span></div>`;
  body.innerHTML = `
    <div class="ins-hero">
      <h3 id="d-kv-name">${escapeHtml(displayName(s))}</h3>
      <div class="ins-chips">
        <span class="status-label ${st.cls}" id="d-kv-status">${st.icon} ${st.label}</span>
        <span class="ins-chip">${escapeHtml(agent)}</span>
        ${s.git_branch ? `<span class="ins-chip" title="Branch">⎇ ${escapeHtml(s.git_branch)}</span>` : ""}
        ${s.source === "Wild" ? `<span class="ins-chip" title="Started outside clash">🌿 Wild</span>` : ""}
      </div>
    </div>
    <div class="ins-actions">
      <button id="d-conv" title="Open the conversation as a tab">🗨<span>Conversation</span></button>
      <button id="d-subs" title="Open its subagents as a tab">⛭<span>Subagents</span></button>
      <button id="d-diff" title="Open its working-tree diff as a tab">±<span>Diff</span></button>
      <button id="d-ide" title="Open the folder in an editor">⌘<span>Open in IDE</span></button>
      <button id="d-browser" title="Open its repository or PR in a browser">↗<span>Browser</span></button>
      <button id="d-ports" title="List the ports its processes listen on">⇆<span>Ports</span></button>
    </div>
    <section class="ins-card">
      <h4>Summary</h4>
      <p class="ins-summary" id="d-kv-summary">${escapeHtml(s.summary || s.first_prompt || "—")}</p>
    </section>
    <section class="ins-card">
      <h4>Where</h4>
      ${row("Project", s.worktree_project || s.project)}
      ${s.worktree ? row("Worktree", s.worktree, { copy: true }) : ""}
      ${row("Directory", where, { copy: true })}
    </section>
    <section class="ins-card">
      <h4>Activity</h4>
      ${row("Subagents", s.subagent_count > 0 ? String(s.subagent_count) : "—", { id: "d-kv-agents" })}
      ${row("Modified", s.last_modified, { id: "d-kv-modified" })}
    </section>
    <div id="d-out"></div>
    <div class="ins-id copyable" data-copy="${escapeHtml(s.id)}" data-what="session id" title="Click to copy">ID ${escapeHtml(s.id)}</div>
  `;
  for (const el of body.querySelectorAll("[data-copy]")) {
    el.onclick = () => copyText(el.dataset.copy, el.dataset.what);
  }
  $("d-browser").onclick = () => showBrowserOpenPicker(s);
  $("d-diff").onclick = () => openDiffTab(s);
  $("d-conv").onclick = () => openConversationTab(s);
  $("d-subs").onclick = () => openSubagentsTab(s);
  $("d-ide").onclick = () => showIdePicker(s);
  $("d-ports").onclick = async () => {
    const out = $("d-out");
    out.innerHTML = "<section class='ins-card'><h4>Listening ports</h4><p class='hint'>scanning…</p></section>";
    try {
      const ports = await invoke("get_session_ports", { sessionId: s.id });
      out.innerHTML =
        "<section class='ins-card'><h4>Listening ports</h4>" +
        (ports.length
          ? ports
              .map(
                (p) =>
                  `<div class="row-item port" data-port="${escapeHtml(p)}"><span>:${escapeHtml(p)}</span><span class="dim">http://localhost:${escapeHtml(p)}</span></div>`
              )
              .join("")
          : "<p class='hint'>no listening ports</p>") +
        "</section>";
      out.querySelectorAll(".row-item.port").forEach((row) => {
        row.onclick = () => openLink(`http://localhost:${row.dataset.port}`);
      });
    } catch (e) {
      out.innerHTML = `<section class='ins-card'><h4>Listening ports</h4><p class='hint'>failed: ${escapeHtml(e)}</p></section>`;
    }
  };
}

function renderChat(out, msgs) {
  if (!msgs.length) {
    out.innerHTML += "<p class='hint'>empty conversation</p>";
    return;
  }
  const chat = document.createElement("div");
  chat.className = "chat";
  for (const m of msgs) {
    const div = document.createElement("div");
    div.className = `msg ${m.role === "user" ? "user" : "assistant"}`;
    const who = document.createElement("span");
    who.className = "who";
    who.textContent = m.role.toUpperCase();
    div.appendChild(who);
    div.appendChild(document.createTextNode(m.text));
    chat.appendChild(div);
  }
  out.appendChild(chat);
  chat.scrollTop = chat.scrollHeight;
}

/// "Open in browser" tool — pick what to show in the embedded browser
/// panel: the diff on GitHub, the session's PR, or the repository on
/// its forge. (The local diff lives in an in-app tab, not here.)
async function showBrowserOpenPicker(s) {
  const out = $("d-out");
  out.innerHTML = "<h4>OPEN IN BROWSER</h4>";
  const addRow = (label, desc, onclick) => {
    const row = document.createElement("div");
    row.className = "row-item";
    row.innerHTML = `<span>${escapeHtml(label)}</span><span class="dim">${escapeHtml(desc)}</span>`;
    row.onclick = onclick;
    out.appendChild(row);
  };
  const pr = state.prUrls.get(s.id);
  let repo = null;
  try {
    repo = await invoke("get_repo_url", { sessionId: s.id });
  } catch {
    /* no origin remote — skip the forge rows */
  }
  // GitHub diff first: the PR's files view, else a compare view of the
  // session branch against the default branch (pushed commits only).
  if (pr) {
    addRow("± Diff on GitHub", `PR #${pr.split("/").pop()} files`, () =>
      openLink(`${pr}/files`)
    );
  } else if (repo && repo.includes("github.com") && s.git_branch) {
    const branch = s.git_branch;
    addRow("± Diff on GitHub", `compare …${branch}`, async () => {
      const base = await invoke("get_default_branch", { sessionId: s.id }).catch(() => "main");
      if (base === branch) {
        uiAlert(`Branch ${branch} is the default branch — nothing to compare on GitHub.`);
        return;
      }
      openLink(`${repo}/compare/${encodeURIComponent(base)}...${encodeURIComponent(branch)}`);
    });
  }
  if (pr) addRow(`⇄ Pull request #${pr.split("/").pop()}`, pr, () => openLink(pr));
  if (repo) {
    const url =
      s.git_branch && repo.includes("github.com")
        ? `${repo}/tree/${encodeURIComponent(s.git_branch)}`
        : repo;
    addRow("⌂ Repository", url, () => openLink(url));
  }
}

async function showIdePicker(s) {
  const out = $("d-out");
  out.innerHTML = "<h4>OPEN IN IDE</h4>";
  const dir = s.worktree || s.cwd || s.project_path;
  const ides = await invoke("detect_ides").catch(() => []);
  if (!ides.length) {
    out.innerHTML += "<p class='hint'>no IDEs detected</p>";
    return;
  }
  for (const ide of ides) {
    const row = document.createElement("div");
    row.className = "row-item";
    row.innerHTML = `<span>${escapeHtml(ide.label)}</span><span class="dim">${escapeHtml(
      ide.description
    )}</span>`;
    row.onclick = async () => {
      try {
        await invoke("open_in_ide", { value: ide.value, projectDir: dir });
        out.innerHTML = `<p class='hint'>opened in ${escapeHtml(ide.label)}</p>`;
      } catch (e) {
        out.innerHTML += `<p class='hint'>failed: ${escapeHtml(e)}</p>`;
      }
    };
    out.appendChild(row);
  }
}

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
    filesPanel.matches = [];
    dlog(`explorer_find failed: ${e}`);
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
    <div class="file-view-body"><p class="hint">loading…</p></div>`;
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

// ── Workflows (plan → review → implement → PR pipeline) ────────

const wfKey = (project, slug) => `${project}/${slug}`;

// Status metadata — mirrors WorkflowStatus in src/domain/workflow.rs (the
// kebab-case strings are the shared vocabulary; keep both sites in sync).
// Mirrors WorkflowStatus::needs_attention — the decision-needed states.
const WF_DECISION = new Set(["plan-review", "diff-review", "pr-draft"]);

// Mirrors WorkflowMode::is_review_only / has_plan_phase. An absent mode (items
// created before entry modes existed) is the full pipeline.
const wfIsReviewOnly = (item) => item.meta.mode === "review-only";
const wfHasPlanPhase = (item) => !wfIsReviewOnly(item);

// Mirrors WorkflowStatus::can_request_review — the states holding an artifact
// worth reviewing while parked on a human decision. Reviews are unbounded, so
// this gates only *where* a round can start, never how many.
const WF_REVIEWABLE = new Set(["plan-review", "diff-review", "pr-draft", "pr-ready"]);
const wfCanReview = (item) =>
  WF_REVIEWABLE.has(item.meta.status) && !!(item.meta.repoPath || "").trim();

// Mirrors ReviewTarget::for_status — a plan review only makes sense where a
// plan exists to read.
const wfReviewTarget = (item) =>
  item.meta.status === "plan-review" && wfHasPlanPhase(item) ? "plan" : "diff";

const wfHasPr = (item) => !!(item.meta.pr && item.meta.pr.url);

function wfGroup(item) {
  const st = item.meta.status;
  if (st === "done" || st === "abandoned") return "DONE";
  if (WF_DECISION.has(st)) return "NEEDS DECISION";
  if (st === "pr-ready") return "PR READY";
  return "IN FLIGHT";
}

async function toggleWorkflows() {
  state.wfOpen = !state.wfOpen;
  saveWorkspaces();
  $("wf-caret").textContent = state.wfOpen ? "▾" : "▸";
  $("wf-list").classList.toggle("hidden", !state.wfOpen);
  applySectionHeight("wf-section", "wf-resizer", state.wfOpen, "wfHeight");
  if (state.wfOpen) await refreshWorkflows();
}

async function refreshWorkflows() {
  const prev = state.workflows;
  try {
    state.workflows = await invoke("list_workflow_items");
  } catch (e) {
    console.error("list_workflow_items failed:", e);
    state.workflows = [];
  }
  // An explainer finishes without a status change — it ran alongside the
  // item's other agents — so there is no workflow-attention event to say so.
  for (const { item, target, node } of explainersFinished(prev, state.workflows)) {
    const what = target === "explain-plan" ? "plan" : target === "drift" ? "plan vs changes" : "changes";
    flashToast(
      node
        ? `${item.meta.title || item.slug}: part ${node} of the ${what} explanation is ready`
        : `${item.meta.title || item.slug}: ${what} explanation ready`
    );
  }
  renderWorkflows();
  wfScheduleRunDrives();
}

function wfItem(project, slug) {
  return state.workflows.find((w) => w.project === project && w.slug === slug);
}

/// Count chip on the section label — visible even when collapsed, so a
/// pending decision is never invisible.
function updateWfBadge() {
  const badge = $("wf-badge");
  const n = state.wfUnread.size;
  badge.classList.toggle("hidden", n === 0);
  badge.textContent = n > 0 ? String(n) : "";
  if (typeof syncSidebarRail === "function") syncSidebarRail();
}

function renderWorkflows() {
  updateWfBadge();
  // Half the inbox is workflow items, so a list refresh repaints it too.
  syncInbox();
  const list = $("wf-list");
  list.innerHTML = "";
  // A selection never outlives its items.
  const keys = new Set(state.workflows.map((w) => wfKey(w.project, w.slug)));
  for (const k of [...state.wfSelected]) if (!keys.has(k)) state.wfSelected.delete(k);
  const selectBtn = $("wf-select-btn");
  if (selectBtn) selectBtn.classList.toggle("active", state.wfSelecting);
  if (state.wfSelecting || state.wfSelected.size) list.appendChild(buildWfSelectBar());
  if (state.workflows.length === 0) {
    const empty = document.createElement("div");
    empty.className = "list-empty";
    empty.textContent = "no workflows — + to create one";
    list.appendChild(empty);
    return;
  }
  const groups = new Map([
    ["NEEDS DECISION", []],
    ["IN FLIGHT", []],
    ["PR READY", []],
    ["DONE", []],
  ]);
  for (const item of state.workflows) groups.get(wfGroup(item)).push(item);
  for (const [name, items] of groups) {
    if (!items.length) continue;
    const label = document.createElement("div");
    label.className = "wf-group-label";
    if (name === "DONE") {
      // Finished items collapse by default — history on demand.
      label.textContent = `${state.wfDoneOpen ? "▾" : "▸"} DONE (${items.length})`;
      label.classList.add("clickable");
      label.onclick = () => {
        state.wfDoneOpen = !state.wfDoneOpen;
        renderWorkflows();
      };
      list.appendChild(label);
      if (!state.wfDoneOpen) continue;
    } else {
      label.textContent = name;
      list.appendChild(label);
    }
    for (const item of items) list.appendChild(buildWorkflowRow(item));
  }
}

/// Items in the order the list shows them (for shift-click ranges).
function wfListOrder() {
  const order = ["NEEDS DECISION", "IN FLIGHT", "PR READY", "DONE"];
  return [...state.workflows].sort((a, b) => order.indexOf(wfGroup(a)) - order.indexOf(wfGroup(b)));
}

/// Tick or untick one item; with `range`, everything between the last click
/// and this one takes this item's new state.
function wfToggleSelected(item, range = false) {
  const key = wfKey(item.project, item.slug);
  const on = !state.wfSelected.has(key);
  if (range && state.wfSelectAnchor) {
    const keys = wfListOrder().map((w) => wfKey(w.project, w.slug));
    const a = keys.indexOf(state.wfSelectAnchor);
    const b = keys.indexOf(key);
    if (a >= 0 && b >= 0) {
      for (const k of keys.slice(Math.min(a, b), Math.max(a, b) + 1)) {
        if (on) state.wfSelected.add(k);
        else state.wfSelected.delete(k);
      }
    }
  } else if (on) state.wfSelected.add(key);
  else state.wfSelected.delete(key);
  state.wfSelectAnchor = key;
  renderWorkflows();
}

function wfEndSelection() {
  state.wfSelecting = false;
  state.wfSelected.clear();
  state.wfSelectAnchor = null;
  renderWorkflows();
}

/// The bar above a selection: count, quick picks, and the bulk delete.
function buildWfSelectBar() {
  const bar = document.createElement("div");
  bar.className = "wf-select-bar";
  const n = state.wfSelected.size;
  const count = document.createElement("span");
  count.className = "wf-select-count";
  count.textContent = n ? `${n} selected` : "Select items";
  bar.appendChild(count);
  const btn = (label, title, onclick, cls = "") => {
    const b = document.createElement("button");
    b.className = `mini-btn ${cls}`.trim();
    b.textContent = label;
    b.title = title;
    b.onclick = (e) => {
      e.stopPropagation();
      onclick();
    };
    bar.appendChild(b);
    return b;
  };
  const finished = state.workflows.filter((w) => wfGroup(w) === "DONE");
  if (finished.length)
    btn(`Done (${finished.length})`, "Select every done or abandoned item", () => {
      for (const w of finished) state.wfSelected.add(wfKey(w.project, w.slug));
      renderWorkflows();
    });
  btn("All", "Select every item", () => {
    for (const w of state.workflows) state.wfSelected.add(wfKey(w.project, w.slug));
    renderWorkflows();
  });
  if (n) {
    btn("None", "Clear the selection", () => {
      state.wfSelected.clear();
      renderWorkflows();
    });
    btn(`🗑 Delete ${n}…`, "Delete the selected items for good — asks what else to clean up first", () =>
      wfRemoveItems(wfSelectedItems()), "danger");
  }
  btn("✕", "Stop selecting", wfEndSelection);
  return bar;
}

/// "Clean up worktrees…": every git worktree under the workspace folder,
/// found by asking git (not by folder name), each with what removing it means.
/// Only the clean, pushed, unused ones can be ticked; branches always stay.
/// The verdicts are the backend's (`worktree_cleanup_preview`), and the run
/// re-checks each one, so a worktree that changed meanwhile is kept.
async function wfCleanWorktrees(root = null) {
  let preview;
  flashToast("Looking for worktrees…");
  try {
    preview = await invoke("worktree_cleanup_preview", { root });
  } catch (e) {
    if (String(e).startsWith("no-workspace:") && root === null) {
      // The same folder new items live in, so it is asked once and saved,
      // like `pickWorkflowHome` does.
      const dir = await pickDirectory(
        state.settings.defaultCwd || state.homeDir || "",
        "Choose the folder that holds your repositories",
      );
      if (!dir) return;
      try {
        const ws = await invoke("set_workflow_workspace", { dir });
        const el = document.getElementById("set-wf-workspace");
        if (el) el.value = ws;
      } catch (err) {
        return uiAlert(`Workspace: ${err}`);
      }
      return wfCleanWorktrees(dir);
    }
    return uiAlert(`Could not list worktrees: ${e}`);
  }
  const dialog = wtCleanupDialog(preview);
  if (dialog.empty) return uiAlert(dialog.empty);
  const picked = await uiCheckChoice({
    message: dialog.message,
    detail: dialog.detail,
    items: dialog.items,
    allLabel: "Every worktree that can go",
    okLabel: "Remove",
  });
  if (!picked || !picked.length) return;
  try {
    const out = await invoke("worktree_cleanup_run", { root: preview.root, paths: picked });
    const report = wtRunReport(out, preview);
    flashToast(report.toast);
    if (report.failures) uiAlert(report.failures);
  } catch (e) {
    uiAlert(`Cleanup failed: ${e}`);
  }
}

function wfSelectedItems() {
  return state.workflows.filter((w) => state.wfSelected.has(wfKey(w.project, w.slug)));
}

function buildWorkflowRow(item) {
  const key = wfKey(item.project, item.slug);
  const info = wfStatusInfo(item.meta.status);
  const row = document.createElement("div");
  // Same skeleton as session rows: status ring column + two-line meta.
  row.className = "session-item wf-item";
  const bits = [escapeHtml(item.project), `it.${item.meta.iteration || 1}`];
  // Review-only items never planned or implemented from scratch — say so, or
  // their empty plan looks like a stalled full workflow.
  if (wfIsReviewOnly(item)) bits.push("review");
  if (item.openAnnotations > 0) bits.push(`💬${item.openAnnotations}`);
  {
    const prs = itemPrs(item.meta);
    if (prs.length > 1) bits.push(`PR×${prs.length}`);
    else if (prs.length) bits.push(prs[0].draft ? "PR·draft" : "PR");
  }
  const warn =
    item.agentAlive === false
      ? `<span class="wf-warn" title="agent session is gone — relaunch from the item tab">⚠</span>`
      : "";
  const unread = state.wfUnread.has(key) ? `<span class="unread-dot"></span>` : "";
  row.innerHTML =
    `<span class="status-ring wf-ring ${info.cls}" title="${info.label}"></span>` +
    `<span class="session-meta">` +
    `<span class="session-name">${escapeHtml(item.meta.title || item.slug)}${warn}${unread}</span>` +
    `<span class="session-sub"><span class="status-label ${info.cls}">${info.label}</span>` +
    `<span class="dim">${bits.join(" · ")}</span></span>` +
    `</span>`;
  row.title = `${item.meta.title || item.slug} — ${info.label} (⌘-click or ⇧-click to select)`;
  const picked = state.wfSelected.has(key);
  if (picked) row.classList.add("wf-picked");
  if (state.wfSelecting || state.wfSelected.size) {
    const box = document.createElement("input");
    box.type = "checkbox";
    box.className = "wf-pick";
    box.checked = picked;
    box.onclick = (e) => {
      e.stopPropagation();
      e.preventDefault();
      wfToggleSelected(item, e.shiftKey);
    };
    row.prepend(box);
  }
  row.onclick = (e) => {
    // ⌘/⇧-click, or any click while selecting, ticks instead of opening.
    if (e.metaKey || e.ctrlKey || e.shiftKey || state.wfSelecting) {
      e.preventDefault();
      wfToggleSelected(item, e.shiftKey);
      return;
    }
    openWorkflowTab(item);
  };
  row.oncontextmenu = (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    workflowContextMenu(item, ev.clientX, ev.clientY);
  };
  return row;
}

/// The loaded item behind a `view:workflow:<project>/<slug>` tab key.
function wfItemForTabKey(key) {
  const rest = key.slice("view:workflow:".length);
  return state.workflows.find((w) => wfKey(w.project, w.slug) === rest) || null;
}

/// Rename an item: the title only. The slug is its on-disk identity (item
/// directory, tab key, recorded sessions), so it keeps the one it was created
/// with. Sessions launched from now on carry the new name.
async function renameWorkflowItem(item) {
  const current = item.meta.title || item.slug;
  const name = await uiPrompt("Rename workflow:", current);
  if (name === null || !name.trim() || name.trim() === current) return;
  try {
    const meta = await invoke("set_workflow_item_settings", {
      project: item.project,
      slug: item.slug,
      title: name,
    });
    wfSelfWriteAt = Date.now();
    item.meta.title = meta.title;
    const tab = state.open.get(`view:workflow:${wfKey(item.project, item.slug)}`);
    if (tab) {
      tab.name = `⧉ ${meta.title}`;
      renderTabs();
      buildWorkflowView(tab.el, item.project, item.slug);
    }
    await refreshWorkflows();
    flashToast(`Renamed to “${meta.title}”`);
  } catch (e) {
    uiAlert(`Rename failed: ${e}`);
  }
}

function workflowContextMenu(item, x, y) {
  // Right-click inside a selection acts on the selection.
  const sel = wfSelectedItems();
  if (sel.length > 1 && state.wfSelected.has(wfKey(item.project, item.slug))) {
    showContextMenu(x, y, [
      { label: `Delete ${sel.length} selected…`, icon: "x", danger: true, action: () => wfRemoveItems(sel) },
      { label: "Clear selection", icon: "x", action: wfEndSelection },
    ]);
    return;
  }
  const items = [
    { label: "Open", icon: "file", action: () => openWorkflowTab(item) },
    { label: "Rename…", icon: "pencil", action: () => renameWorkflowItem(item) },
  ];
  const prs = itemPrs(item.meta);
  if (prs.length) {
    items.push({
      label: prs.length > 1 ? `Copy PR URLs (${prs.length})` : "Copy PR URL",
      icon: "copy",
      action: async () => {
        try {
          await invoke("clipboard_write_text", { text: prs.map((p) => p.url).join("\n") });
          flashToast(prs.length > 1 ? "PR URLs copied" : "PR URL copied");
        } catch (e) {
          uiAlert(`Copy failed: ${e}`);
        }
      },
    });
  }
  items.push({
    label: "Share / Export…",
    icon: "file",
    action: () => wfShareDialog(item),
  });
  items.push(null);
  if (item.meta.status !== "abandoned") {
    items.push({
      label: "Abandon…",
      icon: "x",
      danger: true,
      action: async () => {
        if (!(await uiConfirm(`Abandon "${item.meta.title || item.slug}"? The files stay on disk.`)))
          return;
        try {
          await invoke("update_workflow_status", {
            project: item.project,
            slug: item.slug,
            status: "abandoned",
          });
          refreshWorkflows();
        } catch (e) {
          uiAlert(`Abandon failed: ${e}`);
        }
      },
    });
  }
  items.push({
    label: "Delete…",
    icon: "x",
    danger: true,
    action: () => wfRemoveItem(item),
  });
  items.push({
    label: "Select…",
    icon: "square",
    action: () => {
      state.wfSelecting = true;
      state.wfSelected.add(wfKey(item.project, item.slug));
      state.wfSelectAnchor = wfKey(item.project, item.slug);
      renderWorkflows();
    },
  });
  showContextMenu(x, y, items);
}

/// Remove an item for good: its directory and history, plus — each one a
/// tick box, read from disk first — its worktree, its local branch and its
/// agent sessions. The remote branch and the PRs are never touched.
async function wfRemoveItem(item) {
  return wfRemoveItems([item]);
}

/// Remove items for good, one dialog for all of them: each item's directory
/// and history, plus — ticked boxes, read from disk first — their worktrees,
/// local branches and agent sessions. Remote branches and PRs stay.
async function wfRemoveItems(items) {
  items = items.map((it) => wfItem(it.project, it.slug) || it);
  if (!items.length) return;
  const plural = (n, one) => `${n} ${one}${n === 1 ? "" : "s"}`;
  let previews;
  try {
    previews = await Promise.all(
      items.map((it) => invoke("workflow_cleanup_preview", { project: it.project, slug: it.slug }))
    );
  } catch (e) {
    uiAlert(`Could not inspect the items: ${e}`);
    return;
  }
  const keys = new Set(items.map((it) => wfKey(it.project, it.slug)));
  const sessions = (state.sessions || []).filter((s) => keys.has(s.workflow_item) && !s.wild_pid);
  const wts = previews.flatMap((p) => p.worktrees || []);
  const brs = previews.flatMap((p) => p.branches || []);
  const many = items.length > 1;
  const rows = [];
  if (wts.length) {
    const dirty = wts.reduce((n, w) => n + (w.dirty || 0), 0);
    rows.push({
      value: "worktree",
      label: wts.length > 1 ? `Remove ${many ? "their" : "its"} ${wts.length} worktrees` : "Remove its worktree",
      detail: `${wts.length > 3 ? `${wts.slice(0, 3).map((w) => w.path).join(", ")} and ${wts.length - 3} more` : wts.map((w) => w.path).join(", ")} — ${
        dirty ? `${plural(dirty, "uncommitted file")} will be lost` : "nothing uncommitted"
      }`,
      checked: true,
    });
  }
  if (brs.length) {
    const lost = brs.reduce((n, b) => n + (b.localOnly || 0), 0);
    const names = brs.map((b) => `${b.repo}: ${b.name}`);
    rows.push({
      value: "branch",
      label: brs.length > 1 ? `Delete ${many ? "their" : "its"} ${brs.length} local branches` : `Delete its local branch ${brs[0].name}`,
      detail: `${brs.length > 1 ? `${names.length > 3 ? `${names.slice(0, 3).join(", ")} and ${names.length - 3} more` : names.join(", ")} — ` : ""}${
        lost
          ? `${plural(lost, "commit")} exist only locally and will be lost`
          : "every commit is on a remote — the remote branches and the PRs stay"
      }`,
      checked: !lost,
    });
  }
  if (sessions.length)
    rows.push({
      value: "sessions",
      label: `Stop and forget ${many ? "their" : "its"} ${plural(sessions.length, "agent session")}`,
      detail: sessions.map((s) => s.name || s.id).join(", "),
      checked: true,
    });
  const titles = items.map((it) => it.meta.title || it.slug);
  const message = many
    ? `Remove ${items.length} items and their whole history from disk?`
    : `Remove "${titles[0]}" and its whole history from disk?`;
  const detail = many
    ? `${titles.slice(0, 6).join(", ")}${titles.length > 6 ? ` and ${titles.length - 6} more` : ""}.`
    : null;
  let pick = [];
  if (rows.length) {
    pick = await uiCheckChoice({
      message,
      detail: `${detail ? `${detail} ` : ""}Also clean up (untick to keep):`,
      items: rows,
      allLabel: "Everything below",
      okLabel: many ? `Remove ${items.length}` : "Remove",
      allowNone: true,
    });
    if (!pick) return;
  } else if (!(await uiConfirm(detail ? `${message}\n\n${detail}` : message, many ? `Remove ${items.length}` : "Remove")))
    return;
  if (pick.includes("sessions")) {
    for (const s of sessions) {
      await invoke("kill_session", { sessionId: s.id }).catch(console.error);
      dropTerminal(s.id);
    }
  }
  const warnings = [];
  const failed = [];
  let removed = 0;
  for (const it of items) {
    const key = wfKey(it.project, it.slug);
    try {
      const w = await invoke("remove_workflow_item", {
        project: it.project,
        slug: it.slug,
        worktree: pick.includes("worktree"),
        branch: pick.includes("branch"),
      });
      warnings.push(...w);
      removed += 1;
      state.wfSelected.delete(key);
      // Nothing of a removed item outlives it: its badge, its draft, its tab
      // state (a new item may reuse the slug).
      state.wfUnread.delete(key);
      wfDrafts.delete(key);
      wfTabState.delete(key);
      for (const ask of wfRunAsked) if (ask.startsWith(`${key}#`)) wfRunAsked.delete(ask);
      const tab = `view:workflow:${key}`;
      if (state.open.has(tab)) await closeTab(tab);
    } catch (e) {
      failed.push(`${it.meta.title || it.slug}: ${e}`);
    }
  }
  if (!state.wfSelected.size) state.wfSelecting = false;
  if (failed.length) uiAlert(`Removed ${removed} of ${items.length}.\n\n${failed.join("\n")}`);
  else
    flashToast(
      `${many ? `Removed ${removed} items` : `Removed "${titles[0]}"`}${warnings.length ? ` — ${warnings.join("; ")}` : ""}`
    );
  await refreshSessions();
  await refreshWorkflows();
}

/// Entry modes — mirrors WorkflowMode in src/domain/workflow.rs (the
/// kebab-case strings are the shared vocabulary; keep both sites in sync).
const WF_MODES = [
  {
    value: "full",
    label: "Full workflow",
    detail: "agent plans → you approve → agent implements → you review the diff → PR",
  },
  {
    value: "from-plan",
    label: "From a plan I already have",
    detail: "no planning agent — starts at plan review, one approval from implementation",
  },
  {
    value: "review-only",
    label: "Review only — an existing PR or branch",
    detail: "no plan, no first implementation: straight to diff review ⇄ changes requested",
  },
];

/// Sentinel value for the repo picker's "Browse…" row — a real repo path can
/// never collide with it.
///
/// A `Symbol` rather than a magic string: `uiListChoice` hands `item.value` back
/// through a closure (it never round-trips through the DOM), so identity
/// comparison is enough, and nothing a user could type can equal it. It used to
/// be `"\x00browse"`, whose literal NUL byte made `grep` treat this entire file
/// as binary — `grep -n BROWSE app.js` returned *nothing* without `-a`, which is
/// a debugging tax on every future reader. Plain `"browse"` would have been a
/// plausible path fragment, i.e. a weaker invariant than the one it replaced.
const BROWSE = Symbol("browse");

/// Folder name of a repo path, tolerating a trailing slash.
const repoBaseName = (p) => baseName(String(p || "").replace(/[\\/]+$/, ""));

/// Pick the repo + project an item belongs to (from existing workflow projects
/// and open sessions, browsed for, else typed in). Resolves to
/// `{ project, repoPath }`, or null when cancelled. Shared by every entry mode.
/// Repositories clash already knows about — every workflow item's repo, then
/// every session's cwd — as path → project name, deduped by path (two repos
/// can share a basename — dedupe by name silently dropped one of them).
function wfRepoCandidates() {
  const candidates = new Map();
  for (const w of state.workflows) {
    const dir = w.meta.repoPath || "";
    if (dir && !candidates.has(dir)) candidates.set(dir, w.project);
  }
  for (const s of state.sessions || []) {
    const dir = s.cwd || s.project_path || "";
    const name = repoBaseName(dir);
    if (dir && name && !candidates.has(dir)) candidates.set(dir, name);
  }
  return candidates;
}

/// Where a new item lives. The workspace is the default: the ticket and the
/// plan decide which repositories change, and agents create a worktree in
/// each. Tying the item to one repository stays available.
async function pickWorkflowHome() {
  let ws = "";
  try {
    ws = await invoke("get_workflow_workspace");
  } catch (_) {}
  const pick = await uiListChoice({
    message: "Where does this item's work happen?",
    items: [
      {
        label: ws ? `Workspace — ${ws}` : "Workspace…",
        detail: "Whatever repositories the ticket and the plan need — agents create a worktree in each",
        value: "ws",
      },
      {
        label: "One repository…",
        detail: "Tie the item to a single repository (its diff and PR buttons work on that one)",
        value: "repo",
      },
    ],
  });
  if (pick === null) return null;
  if (pick === "repo") return pickWorkflowRepo();
  if (!ws) {
    const dir = await pickDirectory(
      state.settings.defaultCwd || state.homeDir || "",
      "Choose the folder that holds your repositories"
    );
    if (!dir) return null;
    try {
      ws = await invoke("set_workflow_workspace", { dir });
    } catch (e) {
      uiAlert(`Workspace: ${e}`);
      return null;
    }
    const el = document.getElementById("set-wf-workspace");
    if (el) el.value = ws;
  }
  return { project: repoBaseName(ws), repoPath: "" };
}

async function pickWorkflowRepo() {
  const candidates = wfRepoCandidates();
  let project;
  let repoPath = "";
  if (candidates.size === 0) {
    project = null; // straight to manual entry
  } else {
    const items = [...candidates.entries()]
      .sort((a, b) => a[1].localeCompare(b[1]) || a[0].localeCompare(b[0]))
      .map(([dir, name]) => ({ label: name, detail: dir, value: dir }));
    items.push({ label: "Browse…", detail: "pick a repository folder", value: BROWSE });
    items.push({ label: "Other…", detail: "enter a project name and repo path", value: "" });
    const picked = await uiListChoice({
      message: "Repository for this workflow item",
      items,
    });
    if (picked === null) return null;
    if (picked === BROWSE) {
      const dir = await pickDirectory(
        state.settings.defaultCwd || state.homeDir || "",
        "Choose a repository folder"
      );
      if (!dir) return null;
      repoPath = dir;
      project = candidates.get(dir) || repoBaseName(dir);
    } else if (picked) {
      repoPath = picked;
      project = candidates.get(picked);
    } else {
      project = null;
    }
  }
  if (!project) {
    // Manual entry: the path first (with the folder picker, like the
    // new-session modal), then the project name pre-filled from the folder.
    repoPath = (
      (await uiPathPrompt(
        "Repository path (absolute)",
        repoPath || state.settings.defaultCwd || state.homeDir || ""
      )) || ""
    ).trim();
    if (!repoPath) return null;
    project = (
      (await uiPrompt("Project name (group under the workflows root)", repoBaseName(repoPath))) ||
      ""
    ).trim();
    if (!project) return null;
  }
  return { project, repoPath };
}

/// Ask where the plan comes from and resolve it to the backend's two seed
/// arguments: `plan` (pasted text) or `planFile` (a path the backend reads —
/// a markdown file, or a scratch note's file). Null = cancelled.
async function pickWorkflowPlan() {
  const src = await uiListChoice({
    message: "Where is the plan?",
    items: [
      { label: "Paste it", detail: "type or paste the plan markdown", value: "paste" },
      { label: "A markdown file", detail: "absolute path to a file on disk", value: "file" },
      { label: "A scratch note", detail: "pick one of your scratches", value: "note" },
    ],
  });
  if (src === null) return null;

  if (src === "paste") {
    const text = await uiTextPrompt("Plan (markdown) — ⌘⏎ / Ctrl+⏎ to save", "", "Use this plan");
    if (text === null || !text.trim()) return null;
    return { plan: text, planFile: null };
  }
  if (src === "file") {
    const path = (
      (await uiFilePrompt("Path to the plan file", "", [
        { name: "Markdown", extensions: ["md", "markdown", "mdx", "txt"] },
      ])) || ""
    ).trim();
    if (!path) return null;
    return { plan: null, planFile: path };
  }
  // Scratch note: the backend reads the note's file, so only the path travels.
  if (!state.notes || !state.notes.length) {
    try {
      state.notes = await invoke("list_scratch_notes");
    } catch (e) {
      uiAlert(`Could not list scratches: ${e}`);
      return null;
    }
  }
  const files = (state.notes || []).filter((n) => !n.isDir);
  if (!files.length) {
    uiAlert("No scratch notes yet — write one first, or paste the plan instead.");
    return null;
  }
  const path = await uiListChoice({
    message: "Which scratch note is the plan?",
    items: files.map((n) => ({ label: n.title, detail: n.id, value: n.path })),
  });
  if (path === null) return null;
  return { plan: null, planFile: path };
}

/// Review-only creation: pick the PR or branch, then let the backend resolve
/// it (gh) and materialize a checkout before the item exists.
async function newReviewWorkflow({ project, repoPath }) {
  const src = await uiListChoice({
    message: "What are you reviewing?",
    items: [
      { label: "A pull request", detail: "its GitHub URL or number", value: "pr" },
      { label: "A local branch", detail: "a branch in this repo", value: "branch" },
    ],
  });
  if (src === null) return;

  let pr = null;
  let branch = null;
  if (src === "pr") {
    pr = ((await uiPrompt("GitHub PR URL (or number)")) || "").trim();
    if (!pr) return;
  } else {
    let branches = [];
    try {
      branches = await invoke("list_repo_branches", { repoPath });
    } catch (e) {
      uiAlert(`Could not list branches: ${e}`);
      return;
    }
    if (!branches.length) {
      uiAlert("No local branches found in this repo.");
      return;
    }
    branch = await uiListChoice({
      message: "Which branch holds the feature?",
      items: branches.map((b) => ({
        label: b.name,
        detail: b.worktree ? `${b.lastCommit} · checked out in ${b.worktree}` : b.lastCommit,
        value: b.name,
      })),
    });
    if (branch === null) return;
  }

  // Resolving a PR and checking the branch out can take a few seconds (fetch).
  flashToast("Preparing the review…");
  try {
    const item = await invoke("create_workflow_review", {
      project,
      repoPath,
      pr,
      branch,
      title: null,
    });
    await refreshWorkflows();
    openWorkflowTab(item);
  } catch (e) {
    uiAlert(wfGhHint(e) || `Could not start the review: ${e}`);
  }
}

/// ◫ Explain a PR… — a peer's pull request explained in one step: paste the
/// URL, pick how much to open up front, and clash finds the local checkout
/// whose origin is that repository, creates the review-only item and starts
/// the explanation. The item is an ordinary review-only one, so a review of
/// the same PR — or a verdict on it — is one click away afterwards.
async function explainPrFlow() {
  await sidebarShow("workflows");
  const url = ((await uiPrompt("Pull request to explain — paste its URL")) || "").trim();
  if (!url) return;
  const pr = parsePrUrl(url);
  if (!pr) {
    uiAlert(`Not a pull request URL: ${url}`);
    return;
  }
  const setting = (await wfAgentSettings()).explainDetail || "critical";
  const detail = await uiListChoice({
    message: "How much should the explanation open up front?",
    items: explainDetailChoices(setting),
  });
  if (detail === null) return;

  const candidates = wfRepoCandidates();
  let repo = null;
  if (candidates.size) {
    const origins = await invoke("repo_origin_slugs", { paths: [...candidates.keys()] }).catch(
      () => []
    );
    const hit = matchRepoForPr(pr.repo, origins);
    if (hit) repo = { project: candidates.get(hit.path), repoPath: hit.path };
  }
  if (!repo) {
    flashToast(`Pick the local checkout of ${pr.repo}`);
    repo = await pickWorkflowRepo();
  }
  if (!repo) return;

  flashToast(`Checking out ${pr.repo}#${pr.number}…`);
  let item;
  try {
    item = await invoke("create_workflow_review", {
      project: repo.project,
      repoPath: repo.repoPath,
      pr: url,
      branch: null,
      title: null,
    });
  } catch (e) {
    uiAlert(wfGhHint(e) || `Could not check the PR out: ${e}`);
    return;
  }
  await refreshWorkflows();
  // Open straight on the explanation it is about to receive.
  wfTabState.set(wfKey(item.project, item.slug), { subView: "explainDiff", iteration: null });
  openWorkflowTab(item);
  await spawnWfExplainer(wfItem(item.project, item.slug) || item, null, "explain-diff", null, detail);
}

/// New-item flow: entry mode → repo/project → whatever that mode needs.
/// `prefill` ({ title, description, repoPath }) fills its prompts in — an item
/// drafted by Insights; `onCreated` is told about the item once it exists.
async function newWorkflowFlow({ prefill = null, onCreated = null } = {}) {
  await sidebarShow("workflows");
  const mode = await uiListChoice({
    message: "How does this workflow item start?",
    // A review starts from a PR or branch, which a drafted item does not name.
    items: WF_MODES.filter((m) => !prefill || m.value !== "review-only").map((m) => ({
      label: m.label,
      detail: m.detail,
      value: m.value,
    })),
  });
  if (mode === null) return;

  // A drafted item offers the repository it was drafted for first.
  let repo = null;
  if (prefill && prefill.repoPath) {
    const rp = prefill.repoPath;
    const pick = await uiListChoice({
      message: "Where does this item's work happen?",
      items: [
        { label: `${repoBaseName(rp)} — the repository it was drafted for`, detail: rp, value: "drafted" },
        { label: "Somewhere else…", detail: "the workspace, or another repository", value: "other" },
      ],
    });
    if (pick === null) return;
    if (pick === "drafted") repo = { project: wfRepoCandidates().get(rp) || repoBaseName(rp), repoPath: rp };
  }
  // A review starts from one PR or branch, so it needs its repository.
  if (!repo) repo = mode === "review-only" ? await pickWorkflowRepo() : await pickWorkflowHome();
  if (!repo) return;

  // Review-only takes its title from the PR/branch, so it asks for neither.
  if (mode === "review-only") return newReviewWorkflow(repo);

  const title = await uiPrompt("Workflow item — title", (prefill && prefill.title) || "");
  if (!title || !title.trim()) return;

  // The intent in the human's words — the planning agent's primary source
  // (a bare title forces its requirements discussion to start from zero).
  // Optional, and skipped for from-plan items: there the plan IS the intent.
  let description = "";
  if (mode !== "from-plan") {
    const d = await uiTextPrompt(
      "What is this about? Goal, scope, constraints — the planning agent reads this first (optional)",
      (prefill && prefill.description) || "",
      "Continue"
    );
    if (d === null) return;
    description = (d || "").trim();
  }

  let seed = { plan: null, planFile: null };
  if (mode === "from-plan") {
    const picked = await pickWorkflowPlan();
    if (!picked) return;
    seed = picked;
  }

  try {
    const item = await invoke("create_workflow_item", {
      project: repo.project,
      title: title.trim(),
      repoPath: repo.repoPath,
      mode,
      plan: seed.plan,
      planFile: seed.planFile,
      description,
    });
    if (onCreated) onCreated(item);
    await refreshWorkflows();
    openWorkflowTab(item);
  } catch (e) {
    uiAlert(`Create failed: ${e}`);
  }
}

/// Recreate a persisted workflow tab at boot (state.open entry + builder);
/// the saved sub-view is restored so the relaunch lands where we were.
function restoreWorkflowTab(key, saved) {
  if (key === "view:wfboard") {
    openWorkflowBoardTab();
    return;
  }
  if (key === "view:wfprs") {
    openWorkflowPrDashboardTab();
    return;
  }
  if (key === "view:skills") {
    openSkillsTab();
    return;
  }
  if (key === "view:keepers") {
    openKeepersTab();
    return;
  }
  if (key.startsWith("view:keeper:")) {
    const id = key.slice("view:keeper:".length);
    loadKeepers().then(() => openKeeperTab(id));
    return;
  }
  if (key === "view:inbox") {
    openInboxTab();
    return;
  }
  if (key === "view:insights") {
    openInsightsTab();
    return;
  }
  if (key === "view:machines") {
    openMachinesTab();
    return;
  }
  const rest = key.slice("view:workflow:".length);
  const slash = rest.indexOf("/");
  if (slash < 0) return;
  const project = rest.slice(0, slash);
  const slug = rest.slice(slash + 1);
  if (saved && saved.subView) {
    wfTabState.set(wfKey(project, slug), { subView: saved.subView, iteration: null });
  }
  openViewTab(key, (saved && saved.name) || `⧉ ${slug}`, (el) =>
    buildWorkflowView(el, project, slug)
  );
}

/// Open (or focus) an item's detail tab and clear its unread badge.
function openWorkflowTab(item, opts = {}) {
  const key = wfKey(item.project, item.slug);
  state.wfUnread.delete(key);
  renderWorkflows();
  openViewTab(`view:workflow:${key}`, `⧉ ${item.meta.title || item.slug}`, (el) =>
    buildWorkflowView(el, item.project, item.slug, opts)
  );
}

/// Split a SKILL.md into its frontmatter's `name` / `description` and the
/// markdown body. A file without frontmatter is all body.
function skillFrontmatter(text) {
  const m = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?/.exec(text || "");
  if (!m) return { name: "", description: "", body: text || "" };
  const field = (k) => {
    const f = new RegExp(`^${k}:\\s*(.*)$`, "m").exec(m[1]);
    return f ? f[1].trim().replace(/^["']|["']$/g, "") : "";
  };
  return { name: field("name"), description: field("description"), body: text.slice(m[0].length) };
}

/// Skills viewer: the Claude Code skills clash ships (managed, auto-updated
/// at startup) and any other skills under ~/.claude/skills. Singleton tab.
function openSkillsTab(selectName = null) {
  openViewTab("view:skills", "☰ Skills", (el) => buildSkillsView(el, selectName));
}

// ── Keepers ─────────────────────────────────────────────────────────
//
// Sessions with a standing charter, woken by a schedule, by one of clash's
// signals or by you (docs/keepers.md). The backend runs them; this is the
// view: one card per keeper (model: keepers.js), the [keepers] settings, the
// editor, and calls you make yourself.

// The data both the sidebar section and the keeper tabs read: one load,
// cached on state, refreshed on `keepers-changed` and at most every 15 s
// from the session refresh.
let keepersLoading = null;
let keepersLoadedAt = 0;
function loadKeepers() {
  if (keepersLoading) return keepersLoading;
  keepersLoading = (async () => {
    try {
      const [views, settings] = await Promise.all([invoke("list_keepers"), invoke("get_keeper_settings")]);
      state.keeperViews = views;
      state.keeperSettings = settings;
    } catch (e) {
      console.error("list_keepers failed:", e);
      if (!state.keeperViews) state.keeperViews = [];
    }
    keepersLoadedAt = Date.now();
  })().finally(() => {
    keepersLoading = null;
  });
  return keepersLoading;
}

/// Repaint everything that shows keepers from the cache.
function paintKeepers() {
  renderKeepersList();
  syncSidebarRail();
  for (const [id, e] of state.open) {
    if (id === "view:keepers") renderKeepersView(e.el);
    else if (id.startsWith("view:keeper:")) renderKeeperTab(e.el, id.slice("view:keeper:".length));
  }
}

/// Reload, then repaint — the reaction to anything that changed a keeper.
async function syncKeepersView() {
  await loadKeepers();
  paintKeepers();
}

/// From the session refresh: repaint from the cache (states follow the
/// session rows), reloading when the cache is stale.
function keepersTick() {
  if (Date.now() - keepersLoadedAt > 15000) syncKeepersView();
  else paintKeepers();
}

function keepersNeedingYou() {
  return keepersNeedingYouCount(state.keeperViews, state.sessions);
}

async function toggleKeepers() {
  state.keepersOpen = !state.keepersOpen;
  saveWorkspaces();
  $("keepers-caret").textContent = state.keepersOpen ? "▾" : "▸";
  $("keepers-list").classList.toggle("hidden", !state.keepersOpen);
  applySectionHeight("keepers-section", "keepers-resizer", state.keepersOpen, "keepersHeight");
  if (state.keepersOpen) {
    if (!state.keeperViews) await loadKeepers();
    renderKeepersList();
  }
}

/// The sidebar's KEEPERS section: one row per keeper, its state as an orb.
function renderKeepersList() {
  const out = $("keepers-list");
  const views = state.keeperViews || [];
  const settings = state.keeperSettings || {};
  const now = Date.now();
  const lines = views.map((v) => keeperSidebarLine(v, state.sessions, settings, now));
  const need = lines.filter((l) => l.state.id === "blocked").length;
  const badge = $("keepers-badge");
  badge.textContent = need ? String(need) : views.length ? String(views.length) : "";
  badge.classList.toggle("hidden", !views.length);
  badge.classList.toggle("hot", need > 0);
  badge.title = need ? `${need} keeper${need === 1 ? "" : "s"} waiting for you` : `${views.length} keeper${views.length === 1 ? "" : "s"}`;
  if (!state.keepersOpen) return;
  const sig = JSON.stringify([lines, settings.enabled, state.activeTab, Math.floor(now / 60000)]);
  if (out._sig === sig) return;
  out._sig = sig;
  out.innerHTML = "";
  if (state.keeperViews && !views.length) {
    const empty = document.createElement("div");
    empty.className = "keepers-side-empty";
    empty.innerHTML =
      "<p>A keeper is a session with a job. clash wakes it on a schedule, when something happens, or when you or another session calls it.</p>";
    const b = document.createElement("button");
    b.className = "primary";
    b.textContent = "＋ New keeper…";
    b.onclick = () => newKeeperFlow();
    empty.appendChild(b);
    out.appendChild(empty);
    return;
  }
  if (!settings.enabled && views.length) {
    const off = document.createElement("div");
    off.className = "keepers-side-off hint";
    off.textContent = "Keepers are off — nothing is woken.";
    off.title = "Turn them on in the overview (⊞)";
    off.onclick = () => openKeepersTab();
    out.appendChild(off);
  }
  for (const l of lines) {
    const row = document.createElement("div");
    row.className = "keeper-side-row" + (state.activeTab === `view:keeper:${l.id}` ? " active" : "");
    row.title = `${l.name} — ${l.state.label}`;
    const orb = document.createElement("span");
    orb.className = `keeper-orb ${l.orb}`;
    row.appendChild(orb);
    const text = document.createElement("span");
    text.className = "keeper-side-text";
    const name = document.createElement("span");
    name.className = "keeper-side-name";
    name.textContent = l.name;
    const sub = document.createElement("span");
    sub.className = "keeper-side-sub";
    sub.textContent = l.sub;
    text.append(name, sub);
    row.appendChild(text);
    const badge = AGENT_BADGES[l.agent] || AGENT_BADGES.claude;
    const agent = document.createElement("span");
    agent.className = "agent-badge";
    agent.textContent = badge.short;
    agent.title = badge.title;
    row.appendChild(agent);
    row.onclick = () => openKeeperTab(l.id);
    row.oncontextmenu = (e) => {
      e.preventDefault();
      keeperMenu(e, l.id);
    };
    out.appendChild(row);
    const started = keeperStartedRows(state.sessions, l.id);
    for (const st of started.slice(0, 4)) {
      const child = document.createElement("div");
      child.className = "keeper-side-child" + (state.activeTab === st.id ? " active" : "");
      child.title = `Started by ${l.name} — click to open`;
      const ring = document.createElement("span");
      ring.className = "status-ring " + statusClass(st);
      const name = document.createElement("span");
      name.className = "keeper-side-sub";
      name.textContent = st.name || st.id.slice(0, 8);
      child.append(ring, name);
      child.onclick = () => openSession(st.id);
      out.appendChild(child);
    }
    if (started.length > 4) {
      const more = document.createElement("div");
      more.className = "keeper-side-child more hint";
      more.textContent = `+${started.length - 4} more on its page`;
      more.onclick = () => openKeeperTab(l.id);
      out.appendChild(more);
    }
  }
}

function keeperViewById(id) {
  return (state.keeperViews || []).find((v) => v.keeper.id === id) || null;
}

function keeperMenu(e, id) {
  const view = keeperViewById(id);
  if (!view) return;
  const card = keeperCard(view, state.sessions, state.keeperSettings || {}, Date.now());
  const sid = card.rowId || view.keeper.sessionId;
  showContextMenu(e.clientX, e.clientY, [
    { label: "Open", action: () => openKeeperTab(id) },
    { label: "Call…", action: () => callKeeperFlow(card) },
    ...(sid ? [{ label: "Open its session", action: () => openSession(sid) }] : []),
    {
      label: card.paused ? "Resume" : "Pause",
      action: () => invoke("set_keeper_paused", { id, paused: !card.paused }).then(syncKeepersView, (e) => uiAlert(`${e}`)),
    },
    { label: "Edit…", action: () => editKeeperFlow(view) },
    null,
    { label: "Remove…", danger: true, action: () => removeKeeperFlow(card, view) },
  ]);
}

/// A keeper's own tab.
function openKeeperTab(id) {
  const view = keeperViewById(id);
  const name = view ? view.keeper.name : id;
  openViewTab(`view:keeper:${id}`, `◉ ${name}`, (el) => {
    el._keeperSig = null;
    renderKeeperTab(el, id);
  });
  renderKeepersList();
}

function openKeepersTab() {
  openViewTab("view:keepers", "◉ Keepers", (el) => {
    el._keeperSig = null;
    if (!state.keeperViews) loadKeepers().then(() => renderKeepersView(el));
    else renderKeepersView(el);
  });
}

/// True while a field inside `el` has focus: a repaint would eat the edit.
function keeperEditing(el) {
  const f = document.activeElement;
  return !!(f && el.contains(f) && /^(INPUT|TEXTAREA|SELECT)$/.test(f.tagName));
}

function keeperEl(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

/// A labelled preset select; `fmt` turns a value into its label.
function keeperPresetSelect(values, current, fmt, onChange) {
  const sel = document.createElement("select");
  const all = values.includes(current) ? values : [...values, current].sort((a, b) => a - b);
  for (const v of all) sel.add(new Option(fmt(v), String(v), false, v === current));
  sel.onchange = () => onChange(Number(sel.value));
  return sel;
}

/// ⊞ All keepers: the switch, the shared limits, how keepers work, and a
/// tile per keeper.
function renderKeepersView(el) {
  const views = state.keeperViews;
  const settings = state.keeperSettings;
  if (!views || !settings) {
    el.innerHTML = "<p class='hint'>loading…</p>";
    return;
  }
  const now = Date.now();
  const tiles = views.map((v) => ({ v, card: keeperCard(v, state.sessions, settings, now) }));
  const sig = JSON.stringify([views, settings, tiles.map((t) => t.card.state.id), Math.floor(now / 60000)]);
  if (el._keeperSig === sig || keeperEditing(el)) return;
  el._keeperSig = sig;
  const scroll = el.scrollTop;
  el.classList.add("keepers-view");
  el.innerHTML = "";

  const head = keeperEl("div", "keepers-head");
  head.appendChild(keeperEl("h4", "", `KEEPERS${views.length ? ` · ${views.length}` : ""}`));
  const sw = keeperEl("label", "keeper-switch");
  sw.title = "Off: nothing is woken and nothing is delivered; keepers and their calls stay.";
  sw.innerHTML = `<input type="checkbox" ${settings.enabled ? "checked" : ""}/><span class="keeper-switch-track"></span><span>${settings.enabled ? "On" : "Off"}</span>`;
  sw.querySelector("input").onchange = (e) => setKeeperSettings({ enabled: e.target.checked });
  head.appendChild(sw);
  const lim = keeperEl("label", "setting-row inline", "Calls a day");
  lim.title = "Per keeper, unless its own limit says otherwise; calls past it are skipped.";
  lim.appendChild(
    keeperPresetSelect(DAILY_LIMITS.filter(Boolean), settings.dailyCalls, String, (n) => setKeeperSettings({ dailyCalls: n }))
  );
  head.appendChild(lim);
  const sleep = keeperEl("label", "setting-row inline", "Sleep when idle for");
  sleep.title = "An idle keeper is stashed after this long, unless its terminal is open; its next call resumes it.";
  sleep.appendChild(
    keeperPresetSelect(SLEEP_PRESETS, settings.sleepAfter, (m) => (m ? `${m} min` : "never"), (n) => setKeeperSettings({ sleepAfter: n }))
  );
  head.appendChild(sleep);
  head.appendChild(keeperEl("span", "spacer"));
  const add = keeperEl("button", "primary", "＋ New keeper…");
  add.onclick = () => newKeeperFlow();
  head.appendChild(add);
  el.appendChild(head);

  el.appendChild(keepersHowItWorks(settings));

  if (!views.length) {
    const empty = keeperEl("div", "keepers-empty");
    empty.innerHTML =
      "<p>A keeper is a session with a job: a charter that says what it is for, and a notebook it keeps between calls. " +
      "clash wakes it, hands it the reason, and stashes it again once it is idle, so a sleeping keeper costs nothing.</p>";
    el.appendChild(empty);
  }
  const grid = keeperEl("div", "keeper-grid");
  for (const { v, card } of tiles) grid.appendChild(keeperTile(v, card, settings, now));
  el.appendChild(grid);
  el.scrollTop = scroll;
}

/// The three steps every keeper goes through, with where each is set.
function keepersHowItWorks(settings) {
  const box = keeperEl("div", "keeper-how");
  const step = (glyph, title, text) => {
    const s = keeperEl("div", "keeper-how-step");
    s.appendChild(keeperEl("span", "keeper-how-glyph", glyph));
    const t = keeperEl("div", "keeper-how-text");
    t.appendChild(keeperEl("b", "", title));
    t.appendChild(keeperEl("span", "", text));
    s.appendChild(t);
    return s;
  };
  box.appendChild(step("◎", "Something wakes it", "A time, an interval, something clash sees, a session event, another session asking, or a GitHub, tracker, Slack or webhook request."));
  box.appendChild(keeperEl("span", "keeper-how-arrow", "→"));
  box.appendChild(step("◉", "It works as a session", "With its charter, its notebook and the autonomy you chose. It never approves anything."));
  box.appendChild(keeperEl("span", "keeper-how-arrow", "→"));
  const slack =
    settings.slackBy === "webhook"
      ? "Slack replies go through clash's webhook."
      : "On Slack it uses its own tools (a Slack MCP, the browser).";
  box.appendChild(step("↩", "Its work goes somewhere", `A reply where it was asked, notes in its notebook, suggested work as draft items. ${slack}`));
  return box;
}

function keeperTile(view, card, settings, now) {
  const tile = keeperEl("div", "keeper-tile");
  tile.tabIndex = 0;
  tile.onclick = () => openKeeperTab(card.id);
  tile.onkeydown = (e) => {
    if (e.key === "Enter") openKeeperTab(card.id);
  };
  const top = keeperEl("div", "keeper-tile-top");
  top.appendChild(keeperEl("span", `keeper-orb big ${keeperOrb(card.state)}`));
  const name = keeperEl("div", "keeper-tile-name");
  name.appendChild(keeperEl("span", "keeper-name", card.name));
  name.appendChild(keeperEl("span", "keeper-tile-state", card.state.label));
  top.appendChild(name);
  const badge = AGENT_BADGES[card.agent] || AGENT_BADGES.claude;
  const agent = keeperEl("span", "agent-badge", badge.short);
  agent.title = badge.title;
  top.appendChild(agent);
  tile.appendChild(top);
  const level = KEEPER_AUTONOMY.find((a) => a.id === autonomyOf(view.keeper));
  const facts = keeperEl("div", "keeper-tile-facts");
  const nw = nextWake(view, now);
  facts.appendChild(keeperEl("span", "", nw ? `next ${nw}` : `${card.wakes.filter((w) => w.enabled).length ? "waits for a signal" : "only when called"}`));
  facts.appendChild(keeperEl("span", "keeper-pill", level.label));
  tile.appendChild(facts);
  tile.appendChild(keeperMeter(usage(view, settings)));
  const acts = keeperEl("div", "keeper-tile-acts");
  const call = keeperEl("button", "", "Call…");
  call.title = "Ask it something now — delivered at its next prompt, waking it if it sleeps";
  call.onclick = (e) => {
    e.stopPropagation();
    callKeeperFlow(card);
  };
  acts.appendChild(call);
  if (card.pending) acts.appendChild(keeperEl("span", "keeper-pending", `${card.pending} waiting`));
  tile.appendChild(acts);
  return tile;
}

/// Calls today against the daily limit.
function keeperMeter(u) {
  const m = keeperEl("div", "keeper-meter" + (u.full ? " full" : ""));
  m.title = u.limit ? `${u.used} of ${u.limit} calls today${u.full ? " — further calls are skipped until tomorrow" : ""}` : `${u.used} calls today`;
  const bar = keeperEl("div", "keeper-meter-bar");
  const fill = keeperEl("div", "keeper-meter-fill");
  fill.style.width = `${Math.round(u.frac * 100)}%`;
  bar.appendChild(fill);
  m.appendChild(bar);
  m.appendChild(keeperEl("span", "keeper-meter-text", u.limit ? `${u.used}/${u.limit} today` : `${u.used} today`));
  return m;
}

async function setKeeperSettings(patch) {
  try {
    await invoke("set_keeper_settings", patch);
  } catch (e) {
    uiAlert(`Keepers: ${e}`);
  }
  syncKeepersView();
}

/// Save a keeper changed in place (a toggled wake, a new output), keeping
/// everything else as it is.
async function saveKeeperPatch(view, patch, done) {
  try {
    const saved = await invoke("save_keeper", { keeper: { ...view.keeper, ...patch } });
    if (done) flashToast(done.replace("{name}", saved.name));
  } catch (e) {
    uiAlert(`${e}`);
  }
  syncKeepersView();
}

/// One keeper's tab: who it is, what wakes it, where its work goes, what
/// it did, and what it keeps.
function renderKeeperTab(el, id) {
  const view = keeperViewById(id);
  const settings = state.keeperSettings;
  if (!state.keeperViews || !settings) {
    el.innerHTML = "<p class='hint'>loading…</p>";
    return;
  }
  if (!view) {
    el.innerHTML = "";
    el.classList.add("keeper-page");
    el.appendChild(keeperEl("p", "hint", "This keeper no longer exists."));
    return;
  }
  const now = Date.now();
  const card = keeperCard(view, state.sessions, settings, now);
  const proposals = keeperProposals(state.workflows, id);
  const sig = JSON.stringify([view, settings, card.state, card.rowId, proposals.map((p) => [p.slug, p.meta.status]), Math.floor(now / 60000)]);
  if (el._keeperSig === sig || keeperEditing(el)) return;
  el._keeperSig = sig;
  const scroll = el.scrollTop;
  el.classList.add("keeper-page");
  el.innerHTML = "";
  el.appendChild(keeperHero(view, card, settings));
  el.appendChild(keeperWiringEl(view, card, settings, proposals));
  if (card.hasWebhook) el.appendChild(keeperHookRow(card, settings));
  if ((view.keeper.accepts || []).length) el.appendChild(keeperCliRow(card));
  el.appendChild(keeperTimelineEl(view, now));
  const cols = keeperEl("div", "keeper-cols");
  const feed = keeperEl("div", "keeper-col");
  feed.appendChild(keeperCallsEl(card));
  const started = keeperStartedEl(view);
  if (started) feed.appendChild(started);
  cols.appendChild(feed);
  cols.appendChild(keeperFilesEl(card));
  el.appendChild(cols);
  el.appendChild(keeperProposalsEl(view, proposals));
  el.scrollTop = scroll;
}

function keeperHero(view, card, settings) {
  const k = view.keeper;
  const hero = keeperEl("div", `keeper-hero ${keeperOrb(card.state)}`);
  hero.appendChild(keeperEl("span", `keeper-orb huge ${keeperOrb(card.state)}`));
  const main = keeperEl("div", "keeper-hero-main");
  const line = keeperEl("div", "keeper-hero-line");
  line.appendChild(keeperEl("h3", "keeper-hero-name", card.name));
  line.appendChild(keeperEl("span", `wf-chip ${card.state.cls}`, card.state.label));
  const badge = AGENT_BADGES[card.agent] || AGENT_BADGES.claude;
  const agent = keeperEl("span", "agent-badge", badge.short);
  agent.title = badge.title;
  line.appendChild(agent);
  const level = KEEPER_AUTONOMY.find((a) => a.id === autonomyOf(k));
  const pill = keeperEl("button", "keeper-pill btn", `${level.label}${k.model ? ` · ${k.model}` : ""}`);
  pill.title = `${level.detail}\nClick to change how freely it works.`;
  pill.onclick = () => editKeeperFlow(view, { focus: "harness" });
  line.appendChild(pill);
  main.appendChild(line);
  const where = keeperEl("div", "keeper-hero-where hint", `works in ${card.cwd}`);
  where.title = `Charter and notebook in ${card.home}`;
  main.appendChild(where);
  main.appendChild(keeperMeter(usage(view, settings)));
  hero.appendChild(main);
  const acts = keeperEl("div", "keeper-acts");
  const btn = (label, title, fn, cls = "") => {
    const b = keeperEl("button", cls, label);
    b.title = title;
    b.onclick = () => busyButton(b, fn);
    acts.appendChild(b);
    return b;
  };
  btn("▶ Call…", "Ask it something now — delivered at its next prompt, waking it if it sleeps", () => callKeeperFlow(card), "primary");
  const sid = card.rowId || k.sessionId;
  btn("Open session", "Attach to its terminal (resumes it if it sleeps)", async () => openSession(sid)).disabled = !sid;
  btn(card.paused ? "Resume" : "Pause", card.paused ? "Let its wakes call it again" : "Hold its wakes; your own calls still go through", () =>
    invoke("set_keeper_paused", { id: card.id, paused: !card.paused }).then(syncKeepersView, (e) => uiAlert(`${e}`))
  );
  btn("Edit…", "Name, folder, agent, model, autonomy, limits and wakes", () => editKeeperFlow(view));
  btn("Remove…", "Delete this keeper and kill its session", () => removeKeeperFlow(card, view), "danger");
  hero.appendChild(acts);
  return hero;
}

/// Triggers → keeper → outputs, each chip live: toggle, edit, add.
function keeperWiringEl(view, card, settings, proposals) {
  const k = view.keeper;
  const w = keeperWiring(view, settings, proposals);
  const box = keeperEl("div", "keeper-wiring");
  const col = (title, cls) => {
    const c = keeperEl("div", `keeper-wire-col ${cls}`);
    c.appendChild(keeperEl("div", "keeper-wire-title", title));
    box.appendChild(c);
    return c;
  };
  const left = col("WAKES IT", "in");
  for (const t of w.triggers) {
    const chip = keeperEl("div", "keeper-wire-chip" + (t.on ? "" : " off") + (t.fixed ? " fixed" : ""));
    chip.appendChild(keeperEl("span", "keeper-wire-glyph", t.glyph));
    const text = keeperEl("span", "keeper-wire-text", t.text);
    if (t.fired) text.title = `last fired ${new Date(t.fired).toLocaleString()}`;
    chip.appendChild(text);
    if (t.skill) {
      const sk = keeperEl("span", "keeper-wire-skill", t.skill);
      sk.title = `Its calls run the ${t.skill} skill`;
      chip.appendChild(sk);
    }
    if (t.bus) chip.appendChild(keeperBusEdit(view, "Who may call it, and what it may do to their sessions"));
    if (!t.fixed) {
      const sw = keeperEl("label", "keeper-switch mini");
      sw.title = t.on ? "On — click to turn this wake off" : "Off — click to turn it on";
      sw.innerHTML = `<input type="checkbox" ${t.on ? "checked" : ""}/><span class="keeper-switch-track"></span>`;
      sw.querySelector("input").onchange = (e) => {
        const wakes = k.wakes.map((x, i) => (i === t.index ? { ...x, enabled: e.target.checked } : x));
        saveKeeperPatch(view, { wakes });
      };
      chip.appendChild(sw);
      const edit = keeperEl("button", "icon-btn mini");
      edit.innerHTML = svgIcon("pencil", 12);
      edit.title = "Edit this wake";
      edit.onclick = () => editOneWake(view, t.index);
      chip.appendChild(edit);
    }
    left.appendChild(chip);
  }
  const addWake = keeperEl("button", "keeper-wire-add", "＋ Add a wake");
  addWake.onclick = () => editOneWake(view, -1);
  left.appendChild(addWake);

  box.appendChild(keeperEl("div", "keeper-wire-link" + (card.state.id === "working" ? " live" : "")));
  const mid = col("KEEPER", "core");
  const core = keeperEl("div", `keeper-core ${keeperOrb(card.state)}`);
  core.appendChild(keeperEl("span", `keeper-orb big ${keeperOrb(card.state)}`));
  core.appendChild(keeperEl("b", "", card.name));
  const level = KEEPER_AUTONOMY.find((a) => a.id === autonomyOf(k));
  core.appendChild(keeperEl("span", "hint", level.label));
  mid.appendChild(core);
  box.appendChild(keeperEl("div", "keeper-wire-link" + (card.state.id === "working" ? " live" : "")));

  const right = col("ITS WORK GOES", "out");
  for (const o of w.outputs) {
    const chip = keeperEl("div", "keeper-wire-chip" + (o.on ? "" : " off"));
    chip.appendChild(keeperEl("span", "keeper-wire-glyph", o.glyph));
    chip.appendChild(keeperEl("span", "keeper-wire-text", o.text));
    if (o.id === "report") {
      const edit = keeperEl("button", "icon-btn mini");
      edit.innerHTML = svgIcon("pencil", 12);
      edit.title = "Where replies go for calls nobody outside asked";
      edit.onclick = () => pickKeeperReport(view);
      chip.appendChild(edit);
    } else if (o.id === "propose") {
      const sw = keeperEl("label", "keeper-switch mini");
      sw.title = "Let it suggest work as draft workflow items";
      sw.innerHTML = `<input type="checkbox" ${o.on ? "checked" : ""}/><span class="keeper-switch-track"></span>`;
      sw.querySelector("input").onchange = async (e) => {
        if (e.target.checked && !(await uiConfirm(PROPOSE_EXPLAINED, "Let it suggest work"))) {
          e.target.checked = false;
          return;
        }
        saveKeeperPatch(view, { propose: e.target.checked });
      };
      chip.appendChild(sw);
    } else if (o.id === "tell" || o.id === "start") {
      chip.appendChild(keeperBusEdit(view, o.id === "tell" ? "Which sessions it may type a follow-up into" : "Whether it may start sessions, and how many a day"));
    } else if (o.id === "notebook") {
      const open = keeperEl("button", "icon-btn mini");
      open.innerHTML = svgIcon("file-text", 12);
      open.title = "Show its notebook";
      open.onclick = () => {
        const page = open.closest(".keeper-page");
        const tab = page && page.querySelector('[data-file="notebook.md"]');
        if (tab) tab.click();
      };
      chip.appendChild(open);
    }
    right.appendChild(chip);
  }
  return box;
}

/// The pencil that opens the editor at its Sessions section.
function keeperBusEdit(view, title) {
  const edit = keeperEl("button", "icon-btn mini");
  edit.innerHTML = svgIcon("pencil", 12);
  edit.title = title;
  edit.onclick = () => editKeeperFlow(view, { focus: "bus" });
  return edit;
}

const PROPOSE_EXPLAINED =
  "Let this keeper suggest work? When it finds something worth doing, it can file a workflow item. " +
  "clash creates it as a draft, marked “proposed by” this keeper, and starts nothing: no agent runs until you open it and start it. " +
  "At most 5 a day; they appear under Workflows and on this keeper's page.";

async function pickKeeperReport(view) {
  const choices = keeperReportChoices(state.keeperSettings || {}, view.keeper.report || "");
  const pick = await uiChoice({
    message: `Where should ${view.keeper.name} send its answers?`,
    detail: "For its scheduled calls, signals and your calls. A question asked on GitHub, a ticket or in Slack is always answered right there.",
    choices: choices.map((c) => ({ value: c.id || "-", label: c.label, disabled: c.disabled, title: c.title, primary: c.id === (view.keeper.report || "") })),
  });
  if (pick === null) return;
  let report = pick === "-" ? "" : pick;
  if (report === "slack:") {
    const ch = await uiTextPrompt("Slack channel for its replies (a name like team-ci, or an id)", (view.keeper.report || "").replace(/^slack:/, ""), "Use");
    if (!ch || !/^[#]?[A-Za-z0-9._-]{1,80}$/.test(ch.trim())) return;
    report = `slack:${ch.trim().replace(/^#/, "")}`;
  }
  saveKeeperPatch(view, { report }, "Replies of {name} updated");
}

/// The next 24 h of its own wakes: a lane per wake, a mark per firing.
function keeperTimelineEl(view, now) {
  const box = keeperEl("div", "keeper-timeline");
  const head = keeperEl("div", "keeper-section-head");
  head.appendChild(keeperEl("span", "", "NEXT 24 HOURS"));
  const lanes = timelineLanes(view, now, 24);
  const n = lanes.reduce((t, l) => t + l.marks.length, 0);
  head.appendChild(
    keeperEl("span", "hint", n ? `${n} wake${n === 1 ? "" : "s"} on their own` : view.keeper.paused ? "paused" : "nothing scheduled — it waits for signals and calls")
  );
  box.appendChild(head);
  if (!lanes.length) return box;
  const grid = keeperEl("div", "keeper-lanes");
  const scale = keeperEl("div", "keeper-lane scale");
  scale.appendChild(keeperEl("span", "keeper-lane-label"));
  const ticks = keeperEl("div", "keeper-track");
  for (let h = 0; h <= 24; h += 3) {
    const at = new Date(now + h * 3600000);
    const tick = keeperEl("span", "keeper-tick", h === 0 ? "now" : `${String(at.getHours()).padStart(2, "0")}:00`);
    tick.style.left = `${(h / 24) * 100}%`;
    ticks.appendChild(tick);
  }
  scale.appendChild(ticks);
  for (const lane of lanes) {
    const row = keeperEl("div", "keeper-lane" + (lane.marks.length > 16 ? " dense" : ""));
    const label = keeperEl("span", "keeper-lane-label", lane.text);
    label.title = lane.text;
    row.appendChild(label);
    const track = keeperEl("div", "keeper-track");
    for (const m of lane.marks) {
      const dot = keeperEl("span", `keeper-mark k-${m.kind}`);
      dot.style.left = `${m.pos * 100}%`;
      dot.title = `${m.label} — ${m.text}`;
      track.appendChild(dot);
    }
    if (lane.marks[0]) {
      const first = keeperEl("span", "keeper-mark-label", lane.marks[0].label);
      first.style.left = `${lane.marks[0].pos * 100}%`;
      track.appendChild(first);
    }
    row.appendChild(track);
    grid.appendChild(row);
  }
  grid.appendChild(scale);
  box.appendChild(grid);
  return box;
}

function keeperCallsEl(card) {
  const box = keeperEl("div", "keeper-feed");
  const head = keeperEl("div", "keeper-section-head");
  head.appendChild(keeperEl("span", "", "CALLS"));
  head.appendChild(keeperEl("span", "hint", card.pending ? `${card.pending} waiting to be delivered` : card.today));
  box.appendChild(head);
  if (!card.calls.length) box.appendChild(keeperEl("p", "hint", "No calls yet."));
  for (const c of card.calls.slice(0, 30)) {
    const line = keeperEl("div", `keeper-call ${c.state}`);
    line.title = c.title;
    line.appendChild(keeperEl("span", "keeper-call-glyph", c.glyph));
    const body = keeperEl("div", "keeper-call-body");
    body.appendChild(keeperEl("span", "keeper-call-text", `${c.text}${c.note ? ` — ${c.note}` : ""}`));
    if (c.reply) body.appendChild(keeperEl("span", "keeper-reply" + (c.replyFailed ? " failed" : ""), c.reply));
    line.appendChild(body);
    line.appendChild(keeperEl("span", "hint", c.when));
    if (c.cancellable) {
      const x = keeperEl("button", "icon-btn mini");
      x.innerHTML = svgIcon("x", 12);
      x.title = "Cancel this call";
      x.onclick = () => invoke("cancel_keeper_call", { id: card.id, call: c.id }).then(syncKeepersView, (e) => flashToast(`${e}`));
      line.appendChild(x);
    }
    box.appendChild(line);
  }
  return box;
}

/// The sessions this keeper started, newest first, each openable.
function keeperStartedEl(view) {
  const list = view.started || [];
  if (!list.length && !view.keeper.mayStart) return null;
  const box = keeperEl("div", "keeper-feed");
  const head = keeperEl("div", "keeper-section-head");
  head.appendChild(keeperEl("span", "", "SESSIONS IT STARTED"));
  head.appendChild(keeperEl("span", "hint", `${view.startsToday || 0} today`));
  box.appendChild(head);
  if (!list.length) box.appendChild(keeperEl("p", "hint", "None yet."));
  for (const st of list.slice(0, 10)) {
    const live = (state.sessions || []).find((s) => s.id === st.sid);
    const line = keeperEl("div", "keeper-call");
    const ring = keeperEl("span", "status-ring " + (live ? statusClass(live) : ""));
    line.appendChild(ring);
    const body = keeperEl("div", "keeper-call-body");
    body.appendChild(keeperEl("span", "keeper-call-text", st.name || st.sid));
    line.appendChild(body);
    line.appendChild(keeperEl("span", "hint", st.at ? new Date(st.at).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }) : ""));
    const open = keeperEl("button", "", "Open");
    open.title = live ? "Attach to it" : "It is gone — its conversation may still resume";
    open.onclick = () => openSession(st.sid);
    line.appendChild(open);
    box.appendChild(line);
  }
  return box;
}

/// Charter and notebook, read rendered, edited in place.
function keeperFilesEl(card) {
  const box = keeperEl("div", "keeper-files");
  const head = keeperEl("div", "keeper-section-head");
  const tabs = keeperEl("div", "keeper-file-tabs");
  const body = keeperEl("div", "keeper-file-body");
  const files = [
    ["charter.md", "Charter", "Who it is and what it may do — named in every call"],
    ["notebook.md", "Notebook", "What it keeps between calls — it writes this itself"],
  ];
  let current = box._file || "charter.md";
  const show = async (file) => {
    current = file;
    for (const b of tabs.children) b.classList.toggle("active", b.dataset.file === file);
    body.innerHTML = "<p class='hint'>loading…</p>";
    let text = "";
    try {
      text = await invoke("read_keeper_file", { id: card.id, file });
    } catch (e) {
      body.textContent = `${e}`;
      return;
    }
    body.innerHTML = "";
    const doc = keeperEl("div", "keeper-doc wf-md");
    if (text.trim()) renderMarkdown(doc, text);
    else doc.appendChild(keeperEl("p", "hint", file === "notebook.md" ? "Empty — it fills this in as it works." : "Empty."));
    body.appendChild(doc);
    const edit = keeperEl("button", "", "Edit");
    edit.title = `${card.home}/${file}`;
    edit.onclick = () => {
      body.innerHTML = "";
      const ta = document.createElement("textarea");
      ta.className = "keeper-doc-edit";
      ta.value = text;
      ta.spellcheck = false;
      body.appendChild(ta);
      const row = keeperEl("div", "modal-actions");
      const cancel = keeperEl("button", "", "Cancel");
      cancel.onclick = () => show(file);
      const save = keeperEl("button", "primary", "Save");
      save.onclick = () =>
        busyButton(save, async () => {
          try {
            await invoke("write_keeper_file", { id: card.id, file, text: ta.value });
            flashToast(`${file === "charter.md" ? "Charter" : "Notebook"} saved`);
            show(file);
          } catch (e) {
            uiAlert(`${e}`);
          }
        });
      ta.addEventListener("keydown", (e) => {
        if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) save.click();
        if (e.key === "Escape") cancel.click();
      });
      row.append(cancel, save);
      body.appendChild(row);
      ta.focus();
    };
    body.appendChild(edit);
  };
  for (const [file, label, title] of files) {
    const b = keeperEl("button", "keeper-file-tab", label);
    b.dataset.file = file;
    b.title = title;
    b.onclick = () => show(file);
    tabs.appendChild(b);
  }
  head.appendChild(tabs);
  box.append(head, body);
  show(current);
  return box;
}

function keeperProposalsEl(view, proposals) {
  const box = keeperEl("div", "keeper-proposals");
  const head = keeperEl("div", "keeper-section-head");
  head.appendChild(keeperEl("span", "", "SUGGESTED WORK"));
  head.appendChild(keeperEl("span", "hint", view.keeper.propose ? `${proposals.length} draft item${proposals.length === 1 ? "" : "s"} · at most 5 a day` : "off"));
  box.appendChild(head);
  const explain = keeperEl("p", "keeper-explain");
  explain.textContent = view.keeper.propose
    ? "When it finds something worth doing, it files a workflow item. clash creates it as a draft marked “proposed by” this keeper and starts nothing — you read it, then start it or remove it."
    : "Off. Turned on, it may file what it finds as draft workflow items — nothing starts until you do.";
  box.appendChild(explain);
  for (const it of proposals) {
    const row = keeperEl("div", "keeper-proposal");
    row.appendChild(keeperEl("span", "keeper-proposal-title", it.meta.title || it.slug));
    row.appendChild(keeperEl("span", `wf-chip wf-${it.meta.status}`, it.meta.status));
    row.appendChild(keeperEl("span", "hint", `${it.project}`));
    const open = keeperEl("button", "", "Open");
    open.onclick = () => openWorkflowTab(it);
    row.appendChild(open);
    box.appendChild(row);
  }
  return box;
}

/// A keeper's webhook: its address and its secret, which is copied to the
/// clipboard by the backend and never shown here.
/// How a session calls this keeper: the command, with clash's own path.
function keeperCliRow(card) {
  const row = keeperEl("div", "keeper-hook");
  const text = keeperEl("span", "hint", "Sessions call it with: …");
  row.appendChild(text);
  let example = "";
  invoke("keeper_cli_hint", { id: card.id })
    .then((h) => {
      example = h.example;
      text.textContent = `Sessions call it with: ${h.example}`;
    })
    .catch(() => {});
  const b = keeperEl("button", "", "Copy command");
  b.title = "Agents know it through the clash-keepers skill; paste it into any other terminal";
  b.onclick = () => {
    if (!example) return;
    copyText(example);
    flashToast("Command copied");
  };
  row.appendChild(b);
  return row;
}

function keeperHookRow(card, settings) {
  const row = document.createElement("div");
  row.className = "keeper-hook";
  const text = document.createElement("span");
  text.className = "hint";
  text.textContent = settings.remoteOn ? "Webhook: …" : "Webhook: turn on Settings → Remote to receive it";
  row.appendChild(text);
  const btn = (label, title, fn) => {
    const b = document.createElement("button");
    b.textContent = label;
    b.title = title;
    b.onclick = () => busyButton(b, fn);
    row.appendChild(b);
    return b;
  };
  let url = null;
  invoke("keeper_hook_info", { id: card.id })
    .then((info) => {
      url = info.url;
      text.textContent = info.url ? `Webhook: ${info.url}` : text.textContent;
      secret.textContent = info.hasSecret ? "Copy secret" : "Make a secret";
    })
    .catch(() => {});
  btn("Copy address", "The URL to POST to", async () => {
    if (!url) return flashToast("The remote server is off — Settings → Remote");
    copyText(url);
    flashToast("Webhook address copied");
  });
  const secret = btn("Copy secret", "Sign each body with HMAC-SHA256: X-Clash-Signature: sha256=<hex> (GitHub's X-Hub-Signature-256 works too)", async () => {
    try {
      await invoke("copy_keeper_hook_secret", { id: card.id, rotate: false });
      secret.textContent = "Copy secret";
      flashToast("Webhook secret copied — it is not shown anywhere");
    } catch (e) {
      uiAlert(`${e}`);
    }
  });
  btn("Rotate", "Make a new secret; the old one stops working", async () => {
    if (!(await uiConfirm("Make a new webhook secret? Senders using the old one are refused from now on.", "Rotate"))) return;
    try {
      await invoke("copy_keeper_hook_secret", { id: card.id, rotate: true });
      flashToast("New webhook secret copied");
    } catch (e) {
      uiAlert(`${e}`);
    }
  });
  return row;
}

async function callKeeperFlow(card) {
  const text = await uiTextPrompt(`Call ${card.name} — what should it do?`, "", "Call");
  if (!text || !text.trim()) return;
  try {
    await invoke("call_keeper", { id: card.id, text });
    flashToast(`${card.name} will get it at its next prompt`);
    refreshSessions();
  } catch (e) {
    uiAlert(`${e}`);
  }
}

async function removeKeeperFlow(card, view) {
  const ok = await uiConfirm(
    `Remove ${card.name}? Its charter, notebook and calls are deleted and its session is killed.`,
    "Remove"
  );
  if (!ok) return;
  const sid = card.rowId || view.keeper.sessionId;
  if (sid) await invoke("kill_session", { sessionId: sid }).catch(() => {});
  try {
    await invoke("remove_keeper", { id: card.id });
  } catch (e) {
    uiAlert(`${e}`);
  }
  refreshSessions();
}

let keeperHarness = null;
/// Per agent CLI: installed, models, what each autonomy level becomes.
async function keeperHarnessOptions() {
  if (!keeperHarness) keeperHarness = await invoke("keeper_harness_options");
  return keeperHarness;
}

/// The new-keeper template picker: a card per template; resolves its id, or null.
function pickKeeperTemplate() {
  return new Promise((resolve) => {
    const d = keeperDialog("New keeper", false);
    d.box.classList.add("keeper-picker");
    d.save.remove();
    d.body.appendChild(keeperEl("p", "keeper-picker-intro", "Start from a template — every part of it can be changed in the next step."));
    const grid = keeperEl("div", "keeper-tpl-grid");
    let done = false;
    const finish = (id) => {
      if (done) return;
      done = true;
      d.close();
      resolve(id);
    };
    for (const c of keeperTemplateCards()) {
      const b = keeperEl("button", "keeper-tpl");
      b.type = "button";
      b.appendChild(keeperEl("span", "keeper-tpl-glyph", c.glyph));
      const text = keeperEl("span", "keeper-tpl-text");
      const head = keeperEl("span", "keeper-tpl-name", c.label);
      if (c.autonomy) head.appendChild(keeperEl("span", "keeper-tpl-level", c.autonomy));
      text.append(head, keeperEl("span", "keeper-tpl-detail", c.detail));
      b.appendChild(text);
      b.onclick = () => finish(c.id);
      grid.appendChild(b);
    }
    d.body.appendChild(grid);
    d.onClose(() => finish(null));
    setTimeout(() => grid.firstChild && grid.firstChild.focus(), 0);
  });
}

async function newKeeperFlow() {
  const pick = await pickKeeperTemplate();
  if (!pick) return;
  const t = KEEPER_TEMPLATES.find((x) => x.id === pick);
  editKeeperFlow({
    keeper: {
      id: "",
      name: t.name,
      agent: "",
      cwd: "",
      autonomy: t.autonomy || "",
      propose: !!t.propose,
      about: t.about || "",
      accepts: t.accepts || [],
      tell: t.tell || "",
      mayStart: !!t.mayStart,
      startsPerDay: t.startsPerDay || 0,
      skill: t.skill || "",
      wakes: t.wakes.map((w) => ({ ...w, enabled: true })),
    },
  }, { skillHints: t.skillHints || [] });
}

/// The skills an agent can run (`keeper_skills`), asked once per editor:
/// `fresh` starts a new cache, so a skill installed since shows up.
function keeperSkillCatalog(agent, fresh = false) {
  if (fresh || !keeperSkillCatalog.cache) keeperSkillCatalog.cache = new Map();
  const key = agent || "claude";
  if (!keeperSkillCatalog.cache.has(key))
    keeperSkillCatalog.cache.set(key, invoke("keeper_skills", { agent: key }).then((r) => (Array.isArray(r) ? r : []), () => []));
  return keeperSkillCatalog.cache.get(key);
}

/// A skill picker: none, the suggested ones, then clash's, yours, the
/// plugins' (model: `skillChoices`). With nothing picked, the suggestions
/// are one click away beneath it.
function keeperSkillPicker(current, catalog, hints, onPick, noneLabel) {
  const box = keeperEl("div", "keeper-skill-pick");
  const view = skillChoices(catalog, current, hints);
  const sel = document.createElement("select");
  sel.add(new Option(noneLabel || "No skill — it follows the prompt", "", false, !current));
  for (const g of view.groups) {
    const og = document.createElement("optgroup");
    og.label = g.label;
    for (const x of g.skills) {
      const opt = new Option(x.name, x.name, false, x.name === current);
      opt.title = x.description || "";
      og.appendChild(opt);
    }
    sel.appendChild(og);
  }
  const about = keeperEl("span", "hint keeper-skill-about");
  const describe = () => {
    const hit = (catalog || []).find((x) => x.name === sel.value);
    about.textContent = !sel.value ? "" : hit ? (hit.description || "").slice(0, 220) : "This agent has no such skill here — the call names it anyway.";
    about.classList.toggle("keeper-error-inline", !!sel.value && !hit);
  };
  sel.onchange = () => {
    onPick(sel.value);
    describe();
  };
  box.appendChild(sel);
  if (!current && view.suggested.length) {
    const sug = keeperEl("div", "keeper-skill-suggest");
    sug.appendChild(keeperEl("span", "hint", "A skill on this machine may fit:"));
    for (const name of view.suggested.slice(0, 4)) {
      const b = keeperEl("button", "keeper-chip-btn", `Use ${name}`);
      b.type = "button";
      b.onclick = () => {
        sel.value = name;
        sel.onchange();
        sug.remove();
      };
      sug.appendChild(b);
    }
    box.appendChild(sug);
  }
  box.appendChild(about);
  describe();
  return box;
}

/// A row of buttons, one lit: `items` = [{ id, label, title, disabled }].
function keeperSegmented(items, value, onPick) {
  const seg = keeperEl("div", "keeper-seg");
  for (const it of items) {
    const b = keeperEl("button", "keeper-seg-btn" + (it.id === value ? " on" : ""), it.label);
    b.type = "button";
    b.title = it.title || "";
    b.disabled = !!it.disabled;
    b.onclick = () => {
      for (const x of seg.children) x.classList.toggle("on", x === b);
      onPick(it.id);
    };
    seg.appendChild(b);
  }
  return seg;
}

/// A dialog shell shared by the editors: returns its parts and `close`.
function keeperDialog(titleText, wide = true) {
  const backdrop = document.createElement("div");
  backdrop.className = "dialog-backdrop";
  const box = keeperEl("div", "dialog-box keeper-dialog" + (wide ? " wide" : ""));
  box.appendChild(keeperEl("h3", "keeper-dialog-title", titleText));
  const body = keeperEl("div", "keeper-dialog-body");
  box.appendChild(body);
  // The footer stays put while the body scrolls, so Save is never off-screen.
  const foot = keeperEl("div", "keeper-dialog-foot");
  const err = keeperEl("p", "keeper-error hidden");
  const actions = keeperEl("div", "modal-actions");
  const cancel = keeperEl("button", "", "Cancel");
  const save = keeperEl("button", "primary", "Save");
  actions.append(cancel, save);
  foot.append(err, actions);
  box.appendChild(foot);
  backdrop.appendChild(box);
  hideBrowserWebviews();
  document.body.appendChild(backdrop);
  const onClosed = [];
  const close = () => {
    backdrop.remove();
    fitAll();
    for (const f of onClosed) f();
  };
  cancel.onclick = close;
  wireBackdropDismiss(backdrop, close);
  backdrop.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") close();
  });
  const fail = (msg) => {
    err.textContent = msg;
    err.classList.remove("hidden");
  };
  return { box, body, actions, save, close, fail, onClose: (f) => onClosed.push(f) };
}

function keeperSection(parent, title, hint) {
  const sec = keeperEl("div", "keeper-form-section");
  const head = keeperEl("div", "keeper-form-head");
  head.appendChild(keeperEl("b", "", title));
  if (hint) head.appendChild(keeperEl("span", "hint", hint));
  sec.appendChild(head);
  parent.appendChild(sec);
  return sec;
}

function keeperField(parent, label, control, hint) {
  const l = keeperEl("label", "keeper-field");
  l.appendChild(keeperEl("span", "keeper-field-label", label));
  l.appendChild(control);
  if (hint) l.appendChild(keeperEl("span", "keeper-field-hint hint", hint));
  parent.appendChild(l);
  return control;
}

/// The keeper editor: who, which agent and how freely, limits and outputs,
/// and its wakes. Every value that must be exact is a choice, and the
/// choices are the selected agent CLI's.
async function editKeeperFlow(view, opts = {}) {
  let harness;
  try {
    harness = await keeperHarnessOptions();
  } catch (e) {
    return uiAlert(`${e}`);
  }
  const settings = state.keeperSettings || (await invoke("get_keeper_settings"));
  const k = view.keeper;
  const firstInstalled = (harness.find((h) => h.installed) || harness[0]).agent;
  const form = {
    name: k.name || "",
    cwd: k.cwd || "",
    agent: k.agent || firstInstalled,
    model: k.model || "",
    autonomy: k.autonomy || k.permission || "",
    dailyCalls: k.dailyCalls || 0,
    report: k.report || "",
    propose: !!k.propose,
    about: k.about || "",
    accepts: [...(k.accepts || [])],
    tell: k.tell || "",
    mayStart: !!k.mayStart,
    startsPerDay: k.startsPerDay || 0,
    skill: k.skill || "",
  };
  const hints = opts.skillHints || [];
  let catalog = await keeperSkillCatalog(form.agent, true);
  const optsFor = () => harness.find((h) => h.agent === form.agent) || harness[0];
  if (!form.autonomy) form.autonomy = optsFor().defaultAutonomy;
  form.autonomy = autonomyOf({ autonomy: form.autonomy });
  const drafts = (k.wakes || []).map(wakeDraft);
  const d = keeperDialog(k.id ? `Edit ${k.name}` : "New keeper");
  d.save.textContent = k.id ? "Save" : "Create";
  // What the keeper will do, in one sentence, kept current as the form changes.
  const sentence = keeperEl("p", "keeper-sentence");
  d.body.appendChild(sentence);
  const resay = () => (sentence.textContent = keeperSentence(form, drafts, optsFor().label));
  d.body.addEventListener("input", () => setTimeout(resay, 0));
  d.body.addEventListener("change", () => setTimeout(resay, 0));
  d.body.addEventListener("click", () => setTimeout(resay, 0));

  const who = keeperSection(d.body, "Who it is", "its charter is written from the name — you can edit it afterwards");
  const name = keeperField(who, "Name", Object.assign(document.createElement("input"), { type: "text", value: form.name, placeholder: "CI watcher", spellcheck: false }));
  name.oninput = () => (form.name = name.value);
  const cwdRow = keeperEl("div", "input-with-btn");
  const cwd = Object.assign(document.createElement("input"), { type: "text", value: form.cwd, placeholder: "the folder it works in", spellcheck: false });
  cwd.oninput = () => (form.cwd = cwd.value);
  const browse = keeperEl("button", "icon-btn");
  browse.type = "button";
  browse.title = "Choose a folder";
  browse.innerHTML = svgIcon("folder", 14);
  browse.onclick = async () => {
    const picked = await pickDirectory(cwd.value, "Where the keeper works");
    if (picked) {
      cwd.value = picked;
      form.cwd = picked;
    }
  };
  cwdRow.append(cwd, browse);
  keeperField(who, "Works in", cwdRow, "its session starts here — pick the folder holding the repositories it looks at");
  const about = keeperField(
    who,
    "What it is for",
    Object.assign(document.createElement("input"), { type: "text", value: form.about, maxLength: 200, placeholder: "one line, e.g. “Watches CI on my PRs and says why a build broke”", spellcheck: true }),
    "other sessions read this line before calling it"
  );
  about.oninput = () => (form.about = about.value);

  const harnessSec = keeperSection(d.body, "How it runs", "which agent, which model, and how freely it may act");
  const agentSlot = keeperEl("div");
  const modelSlot = keeperEl("div");
  const autoSlot = keeperEl("div");
  harnessSec.append(agentSlot, modelSlot, autoSlot);
  const paintHarness = () => {
    const o = optsFor();
    agentSlot.innerHTML = "";
    keeperField(
      agentSlot,
      "Agent CLI",
      keeperSegmented(
        harness.map((h) => ({ id: h.agent, label: h.label, disabled: !h.installed && h.agent !== form.agent, title: h.installed ? "" : `${h.label} is not installed on this machine` })),
        form.agent,
        async (id) => {
          form.agent = id;
          if (!optsFor().models.some((m) => m.value === form.model)) form.model = "";
          paintHarness();
          // Skills are per agent: the pickers below offer the new agent's.
          catalog = await keeperSkillCatalog(id);
          paintWakes();
          paintCallSkill();
        }
      )
    );
    modelSlot.innerHTML = "";
    const pick = keeperEl("div", "keeper-model-pick");
    const model = document.createElement("select");
    const all = keeperModelGroups(o.models, form.model, "");
    const search = document.createElement("input");
    search.type = "search";
    search.placeholder = `Search ${all.total} models…`;
    search.className = "keeper-model-search";
    const fill = () => {
      const view = keeperModelGroups(o.models, form.model, search.value);
      model.innerHTML = "";
      for (const g of view.groups) {
        const parent = g.group ? document.createElement("optgroup") : model;
        if (g.group) {
          parent.label = `${g.label} · ${g.models.length}`;
          model.appendChild(parent);
        }
        for (const m of g.models) {
          const opt = new Option(m.label, m.value, false, m.value === form.model);
          opt.title = m.detail || "";
          parent.appendChild(opt);
        }
      }
    };
    search.oninput = fill;
    model.onchange = () => (form.model = model.value);
    if (all.catalog) pick.appendChild(search);
    pick.appendChild(model);
    fill();
    keeperField(modelSlot, "Model", pick, all.catalog ? `clash's presets, then every model ${o.label} lists, by provider` : "the models clash offers for this agent");
    autoSlot.innerHTML = "";
    const native = keeperEl("div", "keeper-native");
    const showNative = () => {
      const a = o.autonomy.find((x) => x.level === form.autonomy) || o.autonomy[0];
      native.innerHTML = "";
      native.appendChild(keeperEl("span", "", a.detail));
      const code = keeperEl("code", a.exact ? "" : "approx", a.exact ? `${o.label}: ${a.native}` : `≈ ${o.label} has no exact match — runs ${a.native}`);
      native.appendChild(code);
    };
    keeperField(
      autoSlot,
      "Autonomy",
      keeperSegmented(
        o.autonomy.map((a) => ({
          id: a.level,
          label: `${a.label}${a.exact ? "" : " ≈"}${a.level === o.defaultAutonomy ? " ★" : ""}`,
          title: `${a.detail}\n${a.exact ? "" : "≈ nearest safer mode: "}${a.native}${a.level === o.defaultAutonomy ? "\n★ the default for this agent" : ""}`,
        })),
        form.autonomy,
        (id) => {
          form.autonomy = id;
          showNative();
        }
      )
    );
    autoSlot.appendChild(native);
    showNative();
  };
  paintHarness();

  const wakesSec = keeperSection(d.body, "When it wakes", "besides these, you can always call it yourself (▶ Call… on its page)");
  const wakesBox = keeperEl("div", "keeper-wake-list");
  wakesSec.appendChild(wakesBox);
  const paintWakes = () => {
    wakesBox.innerHTML = "";
    if (!drafts.length) wakesBox.appendChild(keeperEl("p", "hint", "No wakes — it works only when you (or a session) call it."));
    drafts.forEach((dr, i) =>
      wakesBox.appendChild(
        wakeEditor(
          dr,
          () => {
            drafts.splice(i, 1);
            paintWakes();
          },
          paintWakes,
          settings,
          { catalog, hints }
        )
      )
    );
  };
  const addWake = keeperEl("button", "keeper-add-wake", "＋ Add a wake");
  addWake.type = "button";
  addWake.onclick = () => {
    drafts.push(wakeDraft(null));
    paintWakes();
  };
  wakesSec.appendChild(addWake);
  const limit = keeperPresetSelect(DAILY_LIMITS, form.dailyCalls, (n) => (n ? `${n} a day` : `the shared limit (${settings.dailyCalls} a day)`), (n) => (form.dailyCalls = n));
  keeperField(wakesSec, "At most", limit, "a safety limit on its wakes: past it, a call is skipped and recorded. Calls you make yourself never count");

  const out = keeperSection(d.body, "Where its answers go", "");
  const reportSel = document.createElement("select");
  const reportChoices = keeperReportChoices(settings, form.report);
  const isSlackChannel = isSlackChannelReport;
  const reportNow = reportChoices.some((c) => c.id === form.report) ? form.report : isSlackChannel(form.report) ? form.report : "";
  for (const c of reportChoices) {
    const opt = new Option(c.label + (c.disabled ? " — not set up" : ""), c.id, false, c.id === reportNow);
    opt.disabled = !!c.disabled;
    opt.title = c.title || "";
    reportSel.add(opt);
  }
  const slackCh = Object.assign(document.createElement("input"), {
    type: "text",
    placeholder: "channel, e.g. team-ci",
    value: isSlackChannel(form.report) ? form.report.slice(6) : "",
    spellcheck: false,
  });
  const reportRow = keeperEl("div", "input-with-btn");
  reportRow.append(reportSel, slackCh);
  const reportHint = keeperEl("span", "");
  const syncReport = () => {
    slackCh.classList.toggle("hidden", !isSlackChannel(reportSel.value));
    const c = reportChoices.find((x) => x.id === reportSel.value);
    reportHint.textContent = (c && c.title) || "";
  };
  reportSel.onchange = () => {
    form.report = reportSel.value;
    syncReport();
  };
  keeperField(out, "Answers go to", reportRow, "for its scheduled calls, signals and your calls. A question asked on GitHub, a ticket or in Slack is always answered right there");
  const reportBox = keeperEl("div", "keeper-native");
  reportBox.appendChild(reportHint);
  out.appendChild(reportBox);
  syncReport();
  const propose = keeperEl("label", "keeper-propose");
  propose.innerHTML =
    `<input type="checkbox" ${form.propose ? "checked" : ""}/>` +
    "<span><b>Can suggest work</b> — when it finds something worth doing, it files a workflow item. " +
    "clash creates it as a <i>draft</i> marked “proposed by” this keeper and starts nothing; you read it, then start or remove it. " +
    "At most 5 a day, listed under Workflows and on its page.</span>";
  propose.querySelector("input").onchange = (e) => (form.propose = e.target.checked);
  out.appendChild(propose);

  // Optional, and rarely needed by a keeper that only reports: folded until used.
  const busOpen = !!(form.accepts.length || form.tell || form.mayStart || form.skill || opts.focus === "bus");
  const busWrap = document.createElement("details");
  busWrap.className = "keeper-more";
  busWrap.open = busOpen;
  const busSum = document.createElement("summary");
  busSum.innerHTML = "<b>Working with other sessions</b> <span class='hint'>optional — let sessions call it, and let it message or start sessions</span>";
  busWrap.appendChild(busSum);
  d.body.appendChild(busWrap);
  const bus = keeperEl("div", "keeper-form-section");
  busWrap.appendChild(bus);
  const accepts = keeperEl("div", "keeper-seg multi");
  for (const a of KEEPER_ACCEPTS) {
    const b = keeperEl("button", "keeper-seg-btn" + (form.accepts.includes(a.id) ? " on" : ""), a.label);
    b.type = "button";
    b.title = a.detail;
    b.onclick = () => {
      form.accepts = form.accepts.includes(a.id) ? form.accepts.filter((x) => x !== a.id) : [...form.accepts, a.id];
      b.classList.toggle("on", form.accepts.includes(a.id));
    };
    accepts.appendChild(b);
  }
  keeperField(bus, "Who else may call it", accepts, "you always can. A session calls it with `clash keeper call` (the clash-keepers skill teaches agents how), and the answer goes back to that session");
  const callSkillSlot = keeperEl("div");
  bus.appendChild(callSkillSlot);
  const paintCallSkill = () => {
    callSkillSlot.innerHTML = "";
    keeperField(
      callSkillSlot,
      "Calls run the skill",
      keeperSkillPicker(form.skill, catalog, hints, (v) => (form.skill = v), "No skill — it follows the request"),
      "for calls from you and from sessions; each wake picks its own above"
    );
  };
  paintCallSkill();
  const tellHint = keeperEl("span", "");
  const tellSeg = keeperSegmented(
    KEEPER_TELL.map((t) => ({ id: t.id, label: t.label, title: t.detail })),
    form.tell,
    (id) => {
      form.tell = id;
      tellHint.textContent = KEEPER_TELL.find((t) => t.id === id).detail;
    }
  );
  tellHint.textContent = KEEPER_TELL.find((t) => t.id === form.tell).detail;
  keeperField(bus, "May message", tellSeg, "it can type a follow-up into these sessions, marked as coming from it");
  const tellBox = keeperEl("div", "keeper-native");
  tellBox.appendChild(tellHint);
  bus.appendChild(tellBox);
  const startRow = keeperEl("div", "keeper-start-row");
  const startOn = keeperEl("label", "keeper-propose");
  startOn.innerHTML =
    `<input type="checkbox" ${form.mayStart ? "checked" : ""}/>` +
    "<span><b>May start sessions</b> — for one job each (a review, a fix), with its agent and model, never freer than <i>Auto</i>. They appear under it in the sidebar and approve nothing.</span>";
  const starts = keeperPresetSelect(STARTS_PRESETS, form.startsPerDay || 3, (n) => `at most ${n} a day`, (n) => (form.startsPerDay = n));
  starts.disabled = !form.mayStart;
  startOn.querySelector("input").onchange = (e) => {
    form.mayStart = e.target.checked;
    starts.disabled = !form.mayStart;
  };
  startRow.append(startOn, starts);
  bus.appendChild(startRow);
  paintWakes();
  resay();

  d.save.onclick = () =>
    busyButton(d.save, async () => {
      const wakes = [];
      for (const dr of drafts) {
        const r = wakeFromDraft(dr);
        if (r.error) return d.fail(r.error);
        wakes.push(r.wake);
      }
      const callSkill = cleanSkill(form.skill);
      if (callSkill.error) return d.fail(callSkill.error);
      let report = reportSel.value;
      if (isSlackChannel(report)) {
        const ch = slackCh.value.trim().replace(/^#/, "");
        if (!/^[A-Za-z0-9._-]{1,80}$/.test(ch)) return d.fail("Name the Slack channel its replies go to");
        report = `slack:${ch}`;
      }
      try {
        const saved = await invoke("save_keeper", {
          keeper: { ...k, name: form.name, cwd: form.cwd, agent: form.agent, model: form.model, autonomy: form.autonomy, dailyCalls: form.dailyCalls, report, propose: form.propose,
            about: form.about, accepts: form.accepts, tell: form.tell, mayStart: form.mayStart, startsPerDay: form.mayStart ? form.startsPerDay || 3 : form.startsPerDay, skill: callSkill.skill, wakes },
        });
        d.close();
        flashToast(k.id ? `${saved.name} saved` : `${saved.name} created — its charter says what it may do`);
        if (opts.onSaved) opts.onSaved(saved);
        await syncKeepersView();
        if (!k.id) openKeeperTab(saved.id);
      } catch (e) {
        d.fail(`${e}`);
      }
    });
  const focus = opts.focus === "harness" ? autoSlot.querySelector(".keeper-seg-btn.on") : opts.focus === "bus" ? accepts.querySelector("button") : name;
  if (opts.focus === "bus") setTimeout(() => busWrap.scrollIntoView({ block: "start" }), 0);
  setTimeout(() => focus && focus.focus(), 0);
}

/// Edit (or add, `index` -1) one wake from the keeper's page.
async function editOneWake(view, index) {
  const settings = state.keeperSettings || {};
  const k = view.keeper;
  const draft = wakeDraft(index >= 0 ? k.wakes[index] : null);
  const catalog = await keeperSkillCatalog(k.agent, true);
  const d = keeperDialog(index >= 0 ? `${k.name} — wake` : `${k.name} — new wake`);
  const slot = keeperEl("div");
  d.body.appendChild(slot);
  const paint = () => {
    slot.innerHTML = "";
    slot.appendChild(wakeEditor(draft, null, paint, settings, { catalog }));
  };
  paint();
  if (index >= 0) {
    const del = keeperEl("button", "danger", "Remove this wake");
    del.onclick = async () => {
      d.close();
      await saveKeeperPatch(view, { wakes: k.wakes.filter((_, i) => i !== index) }, "Wake removed");
    };
    d.actions.insertBefore(del, d.actions.firstChild);
  }
  d.save.onclick = () =>
    busyButton(d.save, async () => {
      const r = wakeFromDraft(draft);
      if (r.error) return d.fail(r.error);
      const wakes = index >= 0 ? k.wakes.map((w, i) => (i === index ? r.wake : w)) : [...k.wakes, r.wake];
      d.close();
      await saveKeeperPatch(view, { wakes });
    });
}

/// Workflow projects and items, for the signal wake's pickers.
function keeperWorkflowScopes() {
  const projects = [...new Set((state.workflows || []).map((i) => i.project))].sort();
  return { projects, items: (p) => (state.workflows || []).filter((i) => i.project === p) };
}

/// owner/repo of every repository a workflow PR lives in, for suggestions.
function keeperKnownRepos() {
  const out = new Set();
  for (const it of state.workflows || []) {
    for (const pr of [it.meta.pr, ...(it.meta.linkedPrs || [])]) {
      const m = /github\.com\/([^/]+\/[^/]+)\/pull\//.exec((pr && pr.url) || "");
      if (m) out.add(m[1]);
    }
  }
  return [...out].sort();
}

/// Folders sessions work in, for a hook wake's "under…" choice.
function keeperKnownFolders() {
  const out = new Set();
  for (const s of state.sessions || []) if (s.cwd && !s.keeper) out.add(s.cwd.replace(/\/+$/, ""));
  return [...out].sort().slice(0, 15);
}

/// One wake row. `repaint` redraws (a kind change swaps the fields).
/// One wake in the editor. `skills` = { catalog, hints } for its skill picker.
function wakeEditor(d, remove, repaint, settings = {}, skills = {}) {
  const row = keeperEl("div", "keeper-wake-edit");
  const line = keeperEl("div", "keeper-wake-line");
  const kind = document.createElement("select");
  for (const k of KEEPER_KINDS) kind.add(new Option(k.label, k.id, false, k.id === d.kind));
  kind.onchange = () => {
    d.kind = kind.value;
    repaint();
  };
  line.appendChild(kind);
  const sel = (options, value, onChange, title = "") => {
    const s = document.createElement("select");
    for (const [v, label] of options) s.add(new Option(label, v, false, v === value));
    s.title = title;
    s.onchange = () => onChange(s.value);
    line.appendChild(s);
    return s;
  };
  const text = (value, placeholder, onInput, title = "", list = null) => {
    const i = Object.assign(document.createElement("input"), { type: "text", value: value || "", placeholder, spellcheck: false, title });
    if (list) {
      const id = `keeper-dl-${Math.random().toString(36).slice(2)}`;
      const dl = document.createElement("datalist");
      dl.id = id;
      for (const v of list) dl.appendChild(new Option(v, v));
      line.appendChild(dl);
      i.setAttribute("list", id);
    }
    i.oninput = () => onInput(i.value);
    line.appendChild(i);
    return i;
  };
  let schedule = null; // a daily wake's time panel and days, below the line
  if (d.kind === "daily") {
    // A time is two picks (hour, then minute) — never typed, so never mistyped.
    const at = keeperEl("button", "keeper-time-btn");
    at.type = "button";
    at.title = "When it wakes (local time)";
    const panel = keeperEl("div", "keeper-time-panel");
    panel.hidden = true;
    const paintTime = () => {
      const g = timeGrid(d.at);
      at.innerHTML = `${svgIcon("clock", 13)}<span>${g.label}</span>`;
      at.classList.toggle("open", !panel.hidden);
      panel.innerHTML = "";
      for (const [title, part, cells] of [["Hour", "h", g.hours], ["Minute", "m", g.minutes]]) {
        panel.appendChild(keeperEl("span", "keeper-time-label", title));
        const grid = keeperEl("div", `keeper-time-grid ${part === "h" ? "hours" : "minutes"}`);
        for (const c of cells) {
          const b = keeperEl("button", "keeper-time-cell" + (c.on ? " on" : ""), c.label);
          b.type = "button";
          b.onclick = () => {
            d.at = withTime(d.at, part, c.v);
            if (part === "m") panel.hidden = true;
            paintTime();
          };
          grid.appendChild(b);
        }
        panel.appendChild(grid);
      }
    };
    at.onclick = () => {
      panel.hidden = !panel.hidden;
      paintTime();
    };
    paintTime();
    line.appendChild(at);
    // Days: the editor's segmented control, the named sets beside it.
    const days = keeperEl("div", "keeper-schedule");
    const paintDays = () => {
      days.innerHTML = "";
      const seg = keeperEl("div", "keeper-seg multi keeper-days");
      for (const day of KEEPER_DAYS) {
        const b = keeperEl("button", "keeper-seg-btn" + (d.days.includes(day) ? " on" : ""), day[0].toUpperCase() + day.slice(1));
        b.type = "button";
        b.onclick = () => {
          d.days = d.days.includes(day) ? d.days.filter((x) => x !== day) : KEEPER_DAYS.filter((x) => x === day || d.days.includes(x));
          paintDays();
        };
        seg.appendChild(b);
      }
      const presets = keeperSegmented(DAY_PRESETS.map((p) => ({ id: p.id, label: p.label })), dayPresetOf(d.days), (id) => {
        d.days = [...DAY_PRESETS.find((p) => p.id === id).days];
        paintDays();
      });
      presets.classList.add("keeper-day-presets");
      days.append(seg, presets);
    };
    paintDays();
    schedule = { el: days, panel };
  } else if (d.kind === "every") {
    const values = EVERY_PRESETS.includes(Number(d.minutes)) ? EVERY_PRESETS : [...EVERY_PRESETS, Number(d.minutes)].sort((a, b) => a - b);
    sel(values.map((m) => [String(m), `every ${minutesLabel(m)}`]), String(d.minutes), (v) => (d.minutes = Number(v)));
  } else if (d.kind === "signal") {
    sel(KEEPER_SIGNALS.map((s) => [s.id, s.label]), d.signal, (v) => {
      d.signal = v;
      if (v === "session-errored") d.item = "";
      repaint();
    });
    if (d.signal !== "session-errored") {
      const scopes = keeperWorkflowScopes();
      const projects = scopes.projects.includes(d.project) || !d.project ? scopes.projects : [...scopes.projects, d.project];
      sel([["", "any project"], ...projects.map((p) => [p, p])], d.project, (v) => {
        d.project = v;
        d.item = "";
        repaint();
      }, "Only items of this workflow project");
      if (d.project) {
        const items = scopes.items(d.project).map((i) => [`${i.project}/${i.slug}`, i.meta.title || i.slug]);
        if (d.item && !items.some(([v]) => v === d.item)) items.push([d.item, d.item]);
        sel([["", "any item"], ...items], d.item, (v) => (d.item = v), "Only this item");
      }
    }
  } else if (d.kind === "github") {
    text(d.repos, "owner/repo, owner/other", (v) => (d.repos = v), "Comments saying /keeper <its id> on issues and PRs here wake it", keeperKnownRepos());
    text(d.from, "only you", (v) => (d.from = v), "GitHub logins who may call it (empty = only the account gh is signed in as)");
  } else if (d.kind === "tracker") {
    const trackers = settings.trackers || [];
    const names = { linear: "Linear", jira: "Jira" };
    if (!trackers.length) {
      line.appendChild(keeperEl("span", "keeper-error-inline", "No tracker is set up — Settings → Trackers & sharing"));
    } else {
      if (!trackers.includes(d.tracker)) d.tracker = trackers[0];
      sel(trackers.map((t) => [t, names[t] || t]), d.tracker, (v) => (d.tracker = v));
      text(d.label, "label", (v) => (d.label = v), "An issue that newly carries this label wakes it; the reply goes on the issue");
    }
  } else if (d.kind === "slack") {
    text(d.channels, "channels: team-ci, releases", (v) => (d.channels = v), "The channels it reads with its own Slack tools");
    text(d.from, "anyone", (v) => (d.from = v), "Only messages from these people (names as Slack shows them); empty = anyone mentioning it");
    const values = SLACK_PRESETS.includes(Number(d.every)) ? SLACK_PRESETS : [...SLACK_PRESETS, Number(d.every)].sort((a, b) => a - b);
    sel(values.map((m) => [String(m), `every ${minutesLabel(m)}`]), String(d.every), (v) => (d.every = Number(v)));
  } else if (d.kind === "hook") {
    sel(KEEPER_HOOK_EVENTS.map((e) => [e.id, `a session ${e.label}`]), d.event, (v) => {
      d.event = v;
      if (v !== "tool-failed") d.tool = "";
      repaint();
    });
    if (d.event === "tool-failed") sel(HOOK_TOOLS.map((t) => [t, t ? `${t} fails` : "any tool"]), d.tool, (v) => (d.tool = v), "Only when this tool fails");
    const folders = keeperKnownFolders();
    if (d.cwd && !folders.includes(d.cwd)) folders.push(d.cwd);
    sel(
      [["", "anywhere"], ...folders.map((f) => [f, `under ${f.replace(/^\/Users\/[^/]+/, "~")}`]), ["__pick", "Choose a folder…"]],
      d.cwd,
      async (v) => {
        if (v === "__pick") {
          const picked = await pickDirectory(d.cwd, "Sessions working under this folder");
          if (picked) d.cwd = picked.replace(/\/+$/, "");
          repaint();
        } else d.cwd = v;
      },
      "Only sessions working under this folder"
    );
  } else {
    line.appendChild(keeperEl("span", "hint", settings.remoteOn ? "a signed POST to its address — on its page once saved" : "needs Settings → Remote on to be reachable"));
  }
  const on = keeperEl("label", "keeper-switch mini");
  on.title = "On / off";
  on.innerHTML = `<input type="checkbox" ${d.enabled ? "checked" : ""}/><span class="keeper-switch-track"></span>`;
  on.querySelector("input").onchange = (e) => (d.enabled = e.target.checked);
  // The switch and × sit apart from the fields, so a wrapping line never strands them.
  const tools = keeperEl("div", "keeper-wake-tools");
  tools.appendChild(on);
  if (remove) {
    const x = keeperEl("button", "icon-btn mini danger");
    x.type = "button";
    x.innerHTML = svgIcon("x", 12);
    x.title = "Remove this wake";
    x.onclick = remove;
    tools.appendChild(x);
  }
  const head = keeperEl("div", "keeper-wake-head");
  head.append(line, tools);
  row.appendChild(head);
  const kindInfo = KEEPER_KINDS.find((x) => x.id === d.kind);
  if (kindInfo && kindInfo.detail) row.appendChild(keeperEl("p", "hint keeper-wake-detail", kindInfo.detail));
  if (schedule) row.append(schedule.panel, schedule.el);
  if (d.kind === "slack")
    row.appendChild(
      keeperEl(
        "p",
        "hint",
        settings.slackBy === "webhook"
          ? "It checks Slack with its own tools; its answers go through clash's Slack webhook."
          : `It checks Slack and answers there with its own tools${settings.slackSkill ? ` (${settings.slackSkill})` : " (a Slack MCP or the browser)"}.`
      )
    );
  if (d.kind === "hook")
    row.appendChild(
      keeperEl("p", "hint", "Claude Code sessions only, never a keeper's own. At most once per session every 5 minutes; what happened, and in which session, is added to the call.")
    );
  const prompt = document.createElement("textarea");
  prompt.rows = 3;
  const placeholder = () =>
    d.skill
      ? `What to hand ${d.skill} (optional) — e.g. a URL, “Depth: deep”, what to focus on`
      : d.kind === "daily" || d.kind === "every"
        ? "What it does when this wakes it"
        : "What it does with it (what happened, and who asked, is added)";
  const skillRow = keeperEl("div", "keeper-wake-skill");
  skillRow.appendChild(keeperEl("span", "keeper-field-label", "Runs"));
  skillRow.appendChild(
    keeperSkillPicker(d.skill, skills.catalog || [], skills.hints || [], (v) => {
      d.skill = v;
      prompt.placeholder = placeholder();
    })
  );
  row.appendChild(skillRow);
  prompt.placeholder = placeholder();
  prompt.value = d.prompt;
  prompt.oninput = () => (d.prompt = prompt.value);
  row.appendChild(prompt);
  return row;
}

/// The harness the skills viewer last showed — per window, so switching
/// skills keeps the comparison the reader is making.
let skillsViewerAgent = "";

/// ☰ Skills: one row per skill with a chip per agent CLI (model:
/// skills-view.js), and a viewer that switches between the harnesses' copies
/// and marks what clash wrote for the selected one only.
async function buildSkillsView(el, selectName) {
  el.classList.add("skills-view");
  el.innerHTML = "<p class='hint'>loading…</p>";
  let skills = [];
  let skillsVersion = "";
  try {
    skills = await invoke("list_skills");
    skillsVersion = (await invoke("get_skills_plan").catch(() => null))?.version || "";
  } catch (e) {
    el.innerHTML = `<h4>SKILLS</h4><p class='hint'>failed: ${escapeHtml(e)}</p>`;
    return;
  }
  el.innerHTML = "";
  const wrap = document.createElement("div");
  wrap.className = "skills-wrap";
  const list = document.createElement("div");
  list.className = "skills-list";
  const content = document.createElement("div");
  content.className = "skills-content";
  wrap.append(list, content);
  el.appendChild(wrap);

  if (!skills.length) {
    content.innerHTML =
      "<p class='hint'>no skills found — clash installs its own (clash-workflow, …) at startup</p>";
    return;
  }

  const chipsHtml = (skill) =>
    skillChips(skill)
      .map(
        (c) =>
          `<span class="skills-chip st-${c.state}" title="${escapeHtml(c.title)}">${c.short}${
            c.glyph ? ` ${c.glyph}` : ""
          }</span>`
      )
      .join("");

  let activeRow = null;
  const show = async (skill, row) => {
    if (activeRow) activeRow.classList.remove("active");
    activeRow = row;
    row.classList.add("active");
    const { agents, pick } = skillViewerChoice(skill, skillsViewerAgent);
    if (!pick) {
      content.innerHTML = "<p class='hint'>not installed for any agent CLI yet — clash installs it at the next start</p>";
      return;
    }
    content.innerHTML = "<p class='hint'>loading…</p>";
    let doc;
    try {
      doc = await invoke("get_skill", { name: skill.name, agent: pick });
    } catch (e) {
      content.innerHTML = `<p class='hint'>failed: ${escapeHtml(e)}</p>`;
      return;
    }
    const copy = (skill.copies || []).find((c) => c.agent === pick) || {};
    const tools = document.createElement("div");
    tools.className = "wf-doc-tools";
    if (agents.length > 1) {
      const sw = document.createElement("div");
      sw.className = "skills-switch";
      for (const h of SKILL_HARNESSES.filter((x) => agents.includes(x.agent))) {
        const b = document.createElement("button");
        b.className = `icon-btn${h.agent === pick ? " active" : ""}`;
        b.textContent = h.short;
        b.title = `Show the ${h.label} copy`;
        b.onclick = () => {
          skillsViewerAgent = h.agent;
          show(skill, row);
        };
        sw.appendChild(b);
      }
      tools.appendChild(sw);
    }
    if (skill.managed) {
      const note = document.createElement("span");
      note.className = "skills-managed-note";
      const v = skillsVersion ? ` (v${skillsVersion})` : "";
      note.textContent =
        copy.state === "current"
          ? `managed by clash${v} — rendered for this agent CLI; updates are applied at startup`
          : copy.state === "outdated"
            ? `managed by clash${v} — an older rendering; refreshed at the next start`
            : `managed by clash${v} — hand-edited; the startup popup (or your Skill-updates policy) decides what happens`;
      tools.appendChild(note);
    }
    const open = document.createElement("button");
    open.className = "icon-btn wide";
    open.innerHTML = `${svgIcon("pencil", 12)}<span>Open in editor</span>`;
    open.onclick = (ev) => openScratchInEditor({ path: doc.path, title: skill.name }, ev.clientX, ev.clientY);
    tools.appendChild(open);
    // The frontmatter is the skill's identity card, not its first heading:
    // rendered as markdown it came out as one giant bold paragraph of YAML.
    const { name: fmName, description: fmDesc, body } = skillFrontmatter(doc.text);
    const head = document.createElement("div");
    head.className = "skills-head";
    const h = document.createElement("h2");
    h.textContent = fmName || skill.name;
    h.insertAdjacentHTML("beforeend", chipsHtml(skill));
    head.appendChild(h);
    if (fmDesc) {
      const d = document.createElement("p");
      d.className = "skills-head-desc";
      d.textContent = fmDesc;
      head.appendChild(d);
    }
    head.appendChild(tools);
    content.replaceChildren(head);
    if (doc.passages?.length) {
      const det = document.createElement("details");
      det.className = "skills-varies";
      const label = SKILL_HARNESSES.find((x) => x.agent === pick)?.label || pick;
      det.innerHTML = `<summary>Written for ${escapeHtml(label)} only (${doc.passages.length})</summary>`;
      for (const passage of doc.passages) {
        const md = document.createElement("div");
        md.className = "wf-md skills-varies-passage";
        renderMarkdown(md, passage);
        det.appendChild(md);
      }
      content.appendChild(det);
    }
    const md = document.createElement("div");
    md.className = "wf-md";
    renderMarkdown(md, body);
    // Mark this harness's tool names where the text uses them.
    const tokens = new Set(doc.tokens || []);
    if (tokens.size) {
      for (const code of md.querySelectorAll("code")) {
        if (tokens.has(code.textContent.trim())) code.classList.add("skills-token");
      }
    }
    content.appendChild(md);
  };

  let first = null;
  for (const group of skillGroups(skills)) {
    const gh = document.createElement("div");
    gh.className = "skills-group";
    gh.textContent = group.title;
    list.appendChild(gh);
    for (const skill of group.skills) {
      const row = document.createElement("div");
      row.className = `skills-row${skillNeedsAttention(skill) ? " attention" : ""}`;
      row.innerHTML =
        `<div class="skills-row-name">${escapeHtml(skill.name)}</div>` +
        `<div class="skills-chips">${chipsHtml(skill)}</div>` +
        `<div class="skills-row-desc">${escapeHtml(
          (skill.description || "").replace(/^["']|["']$/g, "").slice(0, 140)
        )}</div>`;
      row.onclick = () => show(skill, row);
      list.appendChild(row);
      if (!first || skill.name === selectName) first = { skill, row };
    }
  }
  if (first) show(first.skill, first.row);
}

/// The board's filters — per window, kept across the rebuilds every workflow
/// change triggers, so a search survives an agent writing its meta.
const wfBoardFilter = { project: null, query: "", showDone: false };

/// Kanban-style board over all workflow items (singleton tab).
function openWorkflowBoardTab() {
  openViewTab("view:wfboard", "⧉ Workflows", async (el) => {
    el.classList.add("wf-board-wrap");
    el.innerHTML = "<p class='hint'>loading…</p>";
    if (!state.workflows.length) await refreshWorkflows();
    renderWorkflowBoard(el);
  });
}

/// The board: a header (what needs you, project filter, search) over one
/// lane per stage, filling the tab's width. Decisions are the pure
/// `boardModel` (wf-board.js). The header is built once and only repainted,
/// so a rebuild never steals the search field's focus mid-word.
function renderWorkflowBoard(el) {
  let head = el.querySelector(".wf-board-head");
  let lanesEl = el.querySelector(".wf-board");
  if (!head || !lanesEl) {
    el.innerHTML = "";
    el.classList.add("wf-board-view");
    head = document.createElement("div");
    head.className = "wf-board-head";
    const top = document.createElement("div");
    top.className = "wf-board-top";
    const h = document.createElement("h2");
    h.textContent = "Workflows";
    const sum = document.createElement("div");
    sum.className = "wf-board-summary";
    const search = document.createElement("input");
    search.type = "search";
    search.className = "wf-board-search";
    search.placeholder = "Filter by title, project, branch, ticket…";
    search.value = wfBoardFilter.query;
    search.oninput = () => {
      wfBoardFilter.query = search.value;
      renderWorkflowBoard(el);
    };
    const add = document.createElement("button");
    add.type = "button";
    add.className = "icon-btn wide";
    add.innerHTML = `${svgIcon("plus", 12)}<span>New item</span>`;
    add.onclick = () => $("new-wf-btn")?.click();
    top.append(h, sum, search, add);
    const projects = document.createElement("div");
    projects.className = "wf-board-projects";
    head.append(top, projects);
    lanesEl = document.createElement("div");
    lanesEl.className = "wf-board";
    el.append(head, lanesEl);
  }
  const m = boardModel(state.workflows, wfBoardFilter);

  // Counts that say what the board is for: what waits on you, first.
  const sum = head.querySelector(".wf-board-summary");
  sum.innerHTML = "";
  for (const [n, label, cls] of [
    [m.summary.needsYou, m.summary.needsYou === 1 ? "needs you" : "need you", "you"],
    [m.summary.working, m.summary.working === 1 ? "agent working" : "agents working", "agent"],
    [m.summary.inPr, "in PR", "pr"],
    [m.summary.done, "done", "done"],
  ]) {
    const pill = document.createElement("span");
    pill.className = `wf-board-pill k-${cls}${n ? "" : " zero"}`;
    pill.innerHTML = `<b>${n}</b> ${escapeHtml(label)}`;
    sum.appendChild(pill);
  }

  const projects = head.querySelector(".wf-board-projects");
  projects.innerHTML = "";
  const chip = (name, count, value) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = `wf-board-proj${wfBoardFilter.project === value ? " on" : ""}`;
    b.innerHTML = `${escapeHtml(name)} <span>${count}</span>`;
    b.onclick = () => {
      wfBoardFilter.project = wfBoardFilter.project === value ? null : value;
      renderWorkflowBoard(el);
    };
    projects.appendChild(b);
  };
  chip("All projects", state.workflows.length, null);
  for (const p of m.projects) chip(p.name, p.count, p.name);

  // Lanes fill the width; an empty one shrinks to a labelled strip.
  lanesEl.innerHTML = "";
  lanesEl.style.gridTemplateColumns = m.lanes
    .map((l) => (l.count ? "minmax(250px, 1fr)" : "44px"))
    .join(" ");
  for (const lane of m.lanes) {
    const col = document.createElement("section");
    col.className = `wf-lane k-${lane.kind}${lane.count ? "" : " empty"}`;
    const lh = document.createElement("div");
    lh.className = "wf-lane-head";
    lh.innerHTML = `<span class="wf-lane-dot"></span><span class="wf-lane-name">${escapeHtml(
      lane.label
    )}</span><span class="wf-lane-count">${lane.count}</span>`;
    col.appendChild(lh);
    const list = document.createElement("div");
    list.className = "wf-lane-cards";
    for (const c of lane.cards) {
      const item = state.workflows.find((w) => `${w.project}/${w.slug}` === c.key);
      if (item) list.appendChild(buildWorkflowCard(item, c));
    }
    if (lane.hidden) {
      const more = document.createElement("button");
      more.type = "button";
      more.className = "wf-lane-more";
      more.textContent = `Show ${lane.hidden} older`;
      more.onclick = () => {
        wfBoardFilter.showDone = true;
        renderWorkflowBoard(el);
      };
      list.appendChild(more);
    } else if (lane.id === "done" && wfBoardFilter.showDone && lane.count > DONE_SHOWN) {
      const less = document.createElement("button");
      less.type = "button";
      less.className = "wf-lane-more";
      less.textContent = "Show fewer";
      less.onclick = () => {
        wfBoardFilter.showDone = false;
        renderWorkflowBoard(el);
      };
      list.appendChild(less);
    }
    col.appendChild(list);
    lanesEl.appendChild(col);
  }
  if (!m.summary.total) {
    const none = document.createElement("p");
    none.className = "hint wf-board-none";
    none.textContent = state.workflows.length
      ? "No item matches the filter."
      : "No workflow items yet — + New item starts one.";
    lanesEl.appendChild(none);
  }
}

/// One board card (`c` is its `boardCard` model): stage and age, title,
/// project, then what it carries — waves, PRs, comments — and why it waits
/// on you, if it does.
function buildWorkflowCard(item, c = boardCard(item)) {
  const card = document.createElement("div");
  card.className =
    "wf-card" + (c.needs.length ? " needs-you" : "") + (c.working ? " working" : "") + (c.gone ? " gone" : "");
  card.dataset.status = c.status;
  const top = document.createElement("div");
  top.className = "wf-card-top";
  top.innerHTML =
    `<span class="wf-card-stage st-${escapeHtml(c.status)}">${c.working ? '<i class="wf-card-pulse"></i>' : ""}${escapeHtml(
      c.stage
    )}</span>` + `<span class="wf-card-ago">${escapeHtml(c.ago)}</span>`;
  const title = document.createElement("div");
  title.className = "wf-card-title";
  title.textContent = c.title;
  const sub = document.createElement("div");
  sub.className = "wf-card-sub";
  sub.textContent = `${c.project} · it.${c.iteration}`;
  card.append(top, title, sub);
  if (c.waves) {
    const w = document.createElement("div");
    w.className = "wf-card-waves";
    w.title = c.waves.text;
    w.innerHTML = `<span class="wf-card-bar"><i style="width:${Math.round(
      (100 * c.waves.done) / Math.max(1, c.waves.total)
    )}%"></i></span><span>${c.waves.done}/${c.waves.total} waves</span>`;
    card.appendChild(w);
  }
  const facts = [];
  if (c.prs)
    facts.push(
      `<span class="wf-card-fact" title="${c.prs.total} PRs · ${c.prs.merged} merged · ${c.prs.open} open">${svgIcon(
        "pr",
        11
      )}${c.prs.total === 1 ? (c.prs.merged ? "merged" : c.prs.drafts ? "draft" : "open") : `${c.prs.merged}/${c.prs.total}`}</span>`
    );
  if (c.comments) facts.push(`<span class="wf-card-fact" title="Open diff comments">💬 ${c.comments}</span>`);
  if (c.running) facts.push(`<span class="wf-card-fact" title="A check run is in flight">◌ checks</span>`);
  if (facts.length) {
    const f = document.createElement("div");
    f.className = "wf-card-facts";
    f.innerHTML = facts.join("");
    card.appendChild(f);
  }
  if (c.needs.length) {
    const n = document.createElement("div");
    n.className = "wf-card-needs";
    n.textContent = c.needs.join(" · ");
    card.appendChild(n);
  }
  card.onclick = () => openWorkflowTab(item);
  card.oncontextmenu = (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    workflowContextMenu(item, ev.clientX, ev.clientY);
  };
  return card;
}

/// Cross-project PR dashboard (singleton tab): every item holding at least
/// one PR — primary or linked — with state chips, unanswered counts and a
/// last-touched stamp. The ordering (decisions first, settled last) is the
/// pure `prDashboardModel` in wf-prs.js.
function openWorkflowPrDashboardTab() {
  openViewTab("view:wfprs", "⇄ PRs", async (el) => {
    el.classList.add("wf-board-wrap");
    el.innerHTML = "<p class='hint'>loading…</p>";
    if (!state.workflows.length) await refreshWorkflows();
    renderWorkflowPrDashboard(el);
  });
}

/// Compact "how long ago" for dashboard rows; empty for unknown stamps.

/// The PR dashboard's filters, kept across rebuilds like the board's.
const wfPrsFilter = { view: "active", project: null, query: "" };

/// The cross-project PR dashboard: a header (counts, Active / Needs you /
/// All, projects, search) over one section per item, one row per PR —
/// state, repo#number, branch, threads, actions. Filtering is the pure
/// `prDashboardView` over `prDashboardModel` (wf-prs.js); the header is built
/// once and repainted, so a rebuild never steals the search field's focus.
function renderWorkflowPrDashboard(el) {
  const all = prDashboardModel(state.workflows);
  // Passive state refresh for what's on screen: backend-throttled (30s/item,
  // write-on-change only), so redraws never churn gh or the FS watcher.
  for (const r of all) {
    if (r.allSettled) continue;
    invoke("refresh_workflow_pr", { project: r.project, slug: r.slug, force: false }).catch(() => {});
  }
  let head = el.querySelector(".wf-prd-head");
  let body = el.querySelector(".wf-prd-body");
  if (!head || !body) {
    el.innerHTML = "";
    el.classList.add("wf-board-view", "wf-prd-view");
    head = document.createElement("div");
    head.className = "wf-board-head wf-prd-head";
    const top = document.createElement("div");
    top.className = "wf-board-top";
    const h = document.createElement("h2");
    h.textContent = "Pull requests";
    const sum = document.createElement("div");
    sum.className = "wf-board-summary";
    const search = document.createElement("input");
    search.type = "search";
    search.className = "wf-board-search";
    search.placeholder = "Filter by item, repo, number, branch…";
    search.value = wfPrsFilter.query;
    search.oninput = () => {
      wfPrsFilter.query = search.value;
      renderWorkflowPrDashboard(el);
    };
    // A peer's PR is not an item yet; this is how it becomes one.
    const explain = document.createElement("button");
    explain.type = "button";
    explain.className = "icon-btn wide";
    explain.textContent = "◫ Explain a PR…";
    explain.title = "Paste any pull request URL — clash checks it out and explains what it does";
    explain.onclick = () => explainPrFlow();
    top.append(h, sum, search, explain);
    const bar = document.createElement("div");
    bar.className = "wf-prd-bar";
    const views = document.createElement("div");
    views.className = "wf-waves-modes wf-prd-views";
    const projects = document.createElement("div");
    projects.className = "wf-board-projects";
    bar.append(views, projects);
    head.append(top, bar);
    body = document.createElement("div");
    body.className = "wf-prd-body";
    el.append(head, body);
  }
  const v = prDashboardView(all, wfPrsFilter);

  const sum = head.querySelector(".wf-board-summary");
  sum.innerHTML = "";
  for (const [n, label, cls] of [
    [v.summary.open, "open", "agent"],
    [v.summary.drafts, v.summary.drafts === 1 ? "draft" : "drafts", "pr"],
    [v.summary.threads, v.summary.threads === 1 ? "thread waiting on you" : "threads waiting on you", "you"],
    [v.summary.merged, "merged", "done"],
  ]) {
    const pill = document.createElement("span");
    pill.className = `wf-board-pill k-${cls}${n ? "" : " zero"}`;
    pill.innerHTML = `<b>${n}</b> ${escapeHtml(label)}`;
    sum.appendChild(pill);
  }
  const views = head.querySelector(".wf-prd-views");
  views.innerHTML = "";
  for (const [id, label] of [
    ["active", "Active"],
    ["attention", "Needs you"],
    ["all", "All"],
  ]) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = `wf-seg${wfPrsFilter.view === id ? " on" : ""}`;
    b.innerHTML = `${escapeHtml(label)} <span class="wf-seg-n">${v.counts[id]}</span>`;
    b.onclick = () => {
      wfPrsFilter.view = id;
      renderWorkflowPrDashboard(el);
    };
    views.appendChild(b);
  }
  const projects = head.querySelector(".wf-board-projects");
  projects.innerHTML = "";
  const chip = (name, count, value) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = `wf-board-proj${wfPrsFilter.project === value ? " on" : ""}`;
    b.innerHTML = `${escapeHtml(name)} <span>${count}</span>`;
    b.onclick = () => {
      wfPrsFilter.project = wfPrsFilter.project === value ? null : value;
      renderWorkflowPrDashboard(el);
    };
    projects.appendChild(b);
  };
  chip("All projects", all.length, null);
  for (const p of v.projects) chip(p.name, p.count, p.name);

  body.innerHTML = "";
  if (!v.rows.length) {
    const empty = document.createElement("p");
    empty.className = "hint wf-prd-empty";
    empty.textContent = !all.length
      ? "No workflow item has a pull request yet — open one from an item's code review stage, or link existing PRs to an item."
      : wfPrsFilter.view === "attention"
        ? "Nothing waits on you: no open PR has unanswered threads or a decision pending."
        : "No item matches the filter.";
    body.appendChild(empty);
    return;
  }
  for (const r of v.rows) body.appendChild(wfPrdSection(r));
}

/// One item of the PR dashboard: its header (title, project, stage, age,
/// why it waits on you) and one row per PR, the open ones first and the
/// merged/closed folded behind a line while anything is open.
function wfPrdSection(r) {
  const item = wfItem(r.project, r.slug);
  const sec = document.createElement("section");
  sec.className = "wf-prd-item" + (r.allSettled ? " settled" : "") + (r.needsDecision || r.unanswered ? " needs-you" : "");
  const head = document.createElement("div");
  head.className = "wf-prd-item-head";
  const c = item ? boardCard(item) : null;
  head.innerHTML =
    `<span class="wf-card-stage st-${escapeHtml(r.status)}">${escapeHtml(c ? c.stage : r.status)}</span>` +
    `<span class="wf-prd-item-title">${escapeHtml(r.title)}</span>` +
    `<span class="wf-prd-item-meta">${escapeHtml(r.project)}${r.updatedAt ? ` · ${escapeHtml(wfAgo(r.updatedAt))}` : ""}</span>` +
    (r.needsDecision && !r.allSettled ? `<span class="wf-prd-needs">your decision</span>` : "");
  head.title = "Open the item";
  head.onclick = () => item && openWorkflowTab(item);
  if (r.stackIssue) head.appendChild(wfStackIssueChip(r.stackIssue));
  sec.appendChild(head);
  const settledPr = (p) => p.state === "MERGED" || p.state === "CLOSED";
  const live = r.prs.filter((p) => !settledPr(p));
  const done = r.prs.filter(settledPr);
  const list = document.createElement("div");
  list.className = "wf-prd-rows";
  for (const pr of live.length ? live : r.prs) list.appendChild(wfPrdRow(item, pr));
  if (live.length && done.length) {
    const more = document.createElement("button");
    more.type = "button";
    more.className = "wf-prd-more";
    more.textContent = `${done.length} merged or closed`;
    more.onclick = () => {
      more.remove();
      for (const pr of done) list.appendChild(wfPrdRow(item, pr));
    };
    list.appendChild(more);
  }
  sec.appendChild(list);
  return sec;
}

/// A PR's health as small badges (`prHealthBadges`): CI ✓/✗/●, conflicts,
/// behind base, review decision — each with its own tooltip. Null when the
/// PR has none to show.
function wfPrHealthEl(pr) {
  const badges = prHealthBadges(pr);
  if (!badges.length) return null;
  const wrap = document.createElement("span");
  wrap.className = "wf-pr-health";
  for (const b of badges) {
    const el = document.createElement("span");
    el.className = `wf-ph wf-ph-${b.kind}`;
    el.textContent = b.text;
    el.title = b.title;
    wrap.appendChild(el);
  }
  return wrap;
}

/// One PR row: state, repo#number (and its place in a stack), health,
/// branch, threads waiting on you, then open and the PR's own menu.
function wfPrdRow(item, pr) {
  const st = prStateLabel(pr) || "open";
  const row = document.createElement("div");
  row.className = `wf-prd-row st-${st}`;
  const health = prHealthTitle(pr);
  row.title = `${pr.url}${pr.primary ? " · primary" : ""}${wfPrStackHint(pr)}${health ? ` · ${health}` : ""}`;
  row.innerHTML =
    `<span class="wf-prd-state">${escapeHtml(st)}</span>` +
    `<span class="wf-prd-name">${svgIcon("pr", 12)}<b>${escapeHtml(prChipLabel(pr))}</b>${
      pr.primary ? '<span class="wf-prd-tag">primary</span>' : ""
    }${pr.stack ? `<span class="wf-prd-tag">${escapeHtml(prStackLabel(pr))}</span>` : ""}</span>` +
    `<span class="wf-prd-branch">${escapeHtml(pr.headRef || "")}</span>` +
    `<span class="wf-prd-threads">${pr.unanswered > 0 ? `💬 ${pr.unanswered} waiting on you` : ""}</span>`;
  const healthEl = wfPrHealthEl(pr);
  if (healthEl) row.querySelector(".wf-prd-name").appendChild(healthEl);
  const menu = document.createElement("button");
  menu.type = "button";
  menu.className = "icon-btn mini wf-prd-menu";
  menu.textContent = "⋯";
  menu.title = "This PR's actions";
  menu.onclick = (ev) => {
    ev.stopPropagation();
    if (!item) return;
    const r = menu.getBoundingClientRect();
    showContextMenu(r.left, r.bottom + 2, wfPrMenu(item, pr, null));
  };
  row.appendChild(menu);
  row.onclick = () => openLink(pr.url);
  row.oncontextmenu = (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    if (item) showContextMenu(ev.clientX, ev.clientY, wfPrMenu(item, pr, null));
  };
  return row;
}

// ── Attention inbox ─────────────────────────────────────────────
// The one surface that answers "what is waiting on me". Everything it shows
// is already signalled somewhere — a sidebar ring, a badge, a toast, the
// board — which is exactly the problem it solves: with a dozen agents in
// flight those signals live in five places and none of them is a list. The
// ordering model is `attention.js`; this is the view.

/// Open (or focus) the inbox. Singleton tab, like the board and the PR list.
function openInboxTab() {
  openViewTab("view:inbox", "◎ Inbox", async (el) => {
    el.classList.add("wf-board-wrap");
    el.innerHTML = "<p class='hint'>loading…</p>";
    // Workflow items load lazily when the sidebar section is first opened.
    // The inbox is global, so it must not silently omit them just because
    // that section was never expanded.
    if (!state.workflows.length) await refreshWorkflows();
    renderInbox(el);
  });
}

/// The rows, from live frontend state. Called on every session refresh and
/// every workflow change while the tab is open — cheap (a fold over two
/// arrays already in memory) and it has no text inputs to blur.
function inboxRows() {
  return attentionRows({
    sessions: state.sessions,
    workflows: state.workflows,
    unread: state.unread,
    wfUnread: state.wfUnread,
    insights: state.insightsNew || null,
  });
}

/// The inbox's filter and search survive repaints; its snoozes are saved
/// (gui-state.json `inbox.snoozes`, attention.js `normalizeSnoozes`), and
/// `inboxSelected` is the keyboard's row.
const inboxFilter = { filter: "all", query: "" };
let inboxSnoozes = {};
let inboxSelected = null;

/// What the badge and the rail count: the inbox minus what is snoozed.
function inboxActiveRows() {
  return splitSnoozed(inboxRows(), inboxSnoozes, Date.now()).active;
}

function snoozeInboxRow(row, kind) {
  inboxSnoozes = { ...inboxSnoozes, [row.key]: snoozeEntry(row, kind, Date.now()) };
  saveWorkspaces();
  syncInbox();
}

function unsnoozeInboxRow(row) {
  const next = { ...inboxSnoozes };
  delete next[row.key];
  inboxSnoozes = next;
  saveWorkspaces();
  syncInbox();
}

/// The snooze choice for a row, at the pointer.
function inboxSnoozeMenu(ev, row) {
  showContextMenu(ev.clientX, ev.clientY, [
    { label: "Snooze until it changes", icon: "pause", action: () => snoozeInboxRow(row, "change") },
    { label: "Snooze for an hour", icon: "history", action: () => snoozeInboxRow(row, "hour") },
  ]);
}

/// Open what a row is about: the session, the workflow item's tab, or Insights.
function openInboxRow(r) {
  if (r.kind === "session") {
    openSession(r.sessionId, r.title);
  } else if (r.kind === "insights") {
    openInsightsTab();
  } else {
    const item = wfItem(r.project, r.slug);
    if (item) openWorkflowTab(item);
  }
  // Jumping to a row is how you acknowledge it: the unread dot and the badge
  // must drop on this click, not on the next poll tick.
  syncInbox();
}

/// The buttons a row carries (attention.js `rowActions`), plus Snooze or,
/// in the Snoozed filter, Unsnooze.
function inboxRowButtons(r, snoozed) {
  const sess = r.kind === "session" ? state.sessions.find((x) => x.id === r.sessionId) : null;
  const item = r.kind === "workflow" ? wfItem(r.project, r.slug) : null;
  const prUrls = item ? problemPrUrls(item.meta) : [];
  const out = [];
  const add = (label, title, onclick) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "inbox-action";
    b.textContent = label;
    b.title = title;
    b.onclick = (ev) => {
      ev.stopPropagation();
      onclick(ev);
    };
    out.push(b);
  };
  for (const act of rowActions(r, { running: !!(sess && sess.is_running), hasPr: prUrls.length > 0 })) {
    if (act === "followup") {
      add("Queue follow-up…", "Type the next instruction now — delivered when this session is idle (f)", () =>
        queueFollowUp(sess)
      );
    } else if (act === "stash") {
      add("Stash", "Stop this session and keep it resumable", async () => {
        await invoke("stash_session", { sessionId: sess.id }).catch(console.error);
        dropTerminal(sess.id);
        refreshSessions();
      });
    } else if (act === "reload") {
      add("Reload", "Restart this session on the latest agent binary", () =>
        reloadSessionInteractive(sess || { id: r.sessionId })
      );
    } else if (act === "open-pr") {
      add(prUrls.length > 1 ? `Open ${prUrls.length} PRs` : "Open PR", "The pull requests this row is about", () =>
        openLinks(prUrls)
      );
    }
  }
  if (snoozed) add("Unsnooze", "Bring this row back now", () => unsnoozeInboxRow(r));
  else add("Snooze ▾", "Hide this row until it changes, or for an hour (z / ⇧Z)", (ev) => inboxSnoozeMenu(ev, r));
  return out;
}

/// The tab's fixed parts — header, filter chips, search, body — built once
/// and kept on the element, so a repaint never steals the search field's
/// focus (the PR dashboard's pattern).
function buildInboxShell(el) {
  el.innerHTML = "";
  el.classList.add("wf-board-view");
  const head = document.createElement("div");
  head.className = "wf-board-head inbox-head";
  const top = document.createElement("div");
  top.className = "wf-board-top";
  const h = document.createElement("h2");
  h.textContent = "Inbox";
  const summary = document.createElement("div");
  summary.className = "wf-board-summary";
  const search = document.createElement("input");
  search.type = "search";
  search.className = "wf-board-search";
  search.placeholder = "Filter by title, project or reason…  ( / )";
  search.value = inboxFilter.query;
  search.oninput = () => {
    inboxFilter.query = search.value;
    renderInbox(el);
  };
  top.append(h, summary, search);
  const filters = document.createElement("div");
  filters.className = "wf-waves-modes inbox-filters";
  head.append(top, filters);
  const body = document.createElement("div");
  body.className = "inbox";
  body.tabIndex = 0;
  body.addEventListener("keydown", (e) => inboxKey(e, el));
  search.addEventListener("keydown", (e) => {
    if (e.key === "Escape" || e.key === "ArrowDown") {
      e.preventDefault();
      e.stopPropagation();
      body.focus();
    }
  });
  el.append(head, body);
  return { summary, search, filters, body, keys: [], rows: new Map(), snoozed: false };
}

/// The inbox's keys while its list has focus: ↑/↓ or j/k move, Enter opens,
/// z snoozes until the row changes, ⇧Z for an hour, f queues a follow-up, /
/// searches. Handled keys stop here, before the window's own shortcuts.
function inboxKey(e, el) {
  if (e.metaKey || e.ctrlKey || e.altKey) return;
  const shell = el._inbox;
  const row = shell.rows.get(inboxSelected);
  const move = { ArrowDown: 1, j: 1, ArrowUp: -1, k: -1 }[e.key];
  if (move) {
    inboxSelected = inboxMove(shell.keys, inboxSelected, move);
    renderInbox(el);
  } else if (e.key === "Enter" && row) {
    openInboxRow(row);
  } else if ((e.key === "z" || e.key === "Z") && row) {
    if (shell.snoozed) unsnoozeInboxRow(row);
    else snoozeInboxRow(row, e.key === "Z" ? "hour" : "change");
  } else if (e.key === "f" && row && row.kind === "session") {
    const sess = state.sessions.find((x) => x.id === row.sessionId);
    if (sess && sess.is_running) queueFollowUp(sess);
  } else if (e.key === "/") {
    shell.search.focus();
  } else {
    return;
  }
  e.preventDefault();
  e.stopPropagation();
}

function renderInbox(el) {
  const rows = inboxRows();
  const now = Date.now();
  const kept = pruneSnoozes(inboxSnoozes, rows, now);
  if (Object.keys(kept).length !== Object.keys(inboxSnoozes).length) {
    inboxSnoozes = kept;
    saveWorkspaces();
  }
  const v = inboxView(rows, { ...inboxFilter, snoozes: inboxSnoozes, now });
  if (!el._inbox) el._inbox = buildInboxShell(el);
  const shell = el._inbox;

  shell.summary.textContent = v.total
    ? `${v.total} waiting on you${v.blocking ? ` · ${v.blocking} blocked` : ""}`
    : "all clear";
  shell.filters.innerHTML = "";
  const labels = { all: "All" };
  for (const g of INBOX_GROUPS) labels[g.id] = g.label;
  labels.snoozed = "Snoozed";
  for (const id of INBOX_FILTERS) {
    if (id === "snoozed" && !v.counts.snoozed && v.filter !== "snoozed") continue;
    const b = document.createElement("button");
    b.type = "button";
    b.className = `wf-seg${v.filter === id ? " on" : ""}`;
    b.innerHTML = `${escapeHtml(labels[id])} <span class="wf-seg-n">${v.counts[id]}</span>`;
    b.onclick = () => {
      inboxFilter.filter = id;
      renderInbox(el);
    };
    shell.filters.appendChild(b);
  }

  const body = shell.body;
  body.innerHTML = "";
  shell.snoozed = v.filter === "snoozed";
  shell.rows = new Map();
  shell.keys = [];
  if (!v.groups.length) {
    const empty = document.createElement("p");
    empty.className = "hint";
    empty.textContent = inboxFilter.query.trim()
      ? "nothing here matches the filter"
      : v.filter === "snoozed"
        ? "nothing is snoozed"
        : v.total
          ? "nothing in this section — the other filters still hold rows"
          : "nothing is waiting on you — every session has been answered and no workflow item is parked on a decision";
    body.appendChild(empty);
    return;
  }
  // A selection whose row is briefly absent (a list reloading) is kept, not
  // cleared: it highlights nothing until the row is back.
  for (const g of v.groups) for (const r of g.rows) shell.keys.push(r.key);

  for (const g of v.groups) {
    const label = document.createElement("div");
    label.className = "inbox-group";
    label.innerHTML = `${escapeHtml(g.label)} <span class="wf-seg-n">${g.rows.length}</span>`;
    body.appendChild(label);
    for (const r of g.rows) {
      shell.rows.set(r.key, r);
      const row = document.createElement("div");
      row.className = `inbox-row band-${r.band}${r.key === inboxSelected ? " selected" : ""}`;
      const info =
        r.kind === "session"
          ? statusInfo(state.sessions.find((x) => x.id === r.sessionId) || { status: r.status })
          : r.kind === "insights"
            ? { cls: "insights", label: "INSIGHTS" }
            : wfStatusInfo(r.status);
      const ringCls = r.kind === "session" ? "status-ring" : "status-ring wf-ring";
      row.innerHTML =
        `<span class="${ringCls} ${info.cls}" title="${info.label}"></span>` +
        `<span class="inbox-main">` +
        `<span class="inbox-title">${escapeHtml(r.title)}${
          r.unread ? '<span class="unread-dot"></span>' : ""
        }</span>` +
        `<span class="inbox-sub">` +
        `<span class="status-label ${info.cls}">${info.label}</span>` +
        `<span class="dim">${escapeHtml(r.context)}</span>` +
        `</span>` +
        `<span class="inbox-why">${escapeHtml(r.reasons.join(" · "))}</span>` +
        `</span>` +
        `<span class="inbox-age dim">${escapeHtml(wfAgo(r.since))}</span>`;
      for (const b of inboxRowButtons(r, shell.snoozed)) row.appendChild(b);
      row.title =
        r.kind === "session"
          ? "Open this session (Enter)"
          : r.kind === "insights"
            ? "Open Insights (Enter)"
            : "Open this workflow item (Enter)";
      row.onclick = () => {
        inboxSelected = r.key;
        openInboxRow(r);
      };
      body.appendChild(row);
    }
  }
}

/// The sidebar-header button: icon plus a count pill, `hot` when something is
/// actually blocked. Blocked and total are separate numbers because a long
/// tail of finished-turn sessions would otherwise keep one number permanently
/// high — a badge that never drops is a badge nobody reads.
function renderInboxBadge() {
  const btn = $("inbox-btn");
  if (!btn) return;
  const { total, blocking } = attentionSummary(inboxActiveRows());
  btn.innerHTML =
    svgIcon("inbox", 13) +
    (total ? `<span class="inbox-pill${blocking ? " hot" : ""}">${total}</span>` : "");
  btn.classList.toggle("has-attention", total > 0);
  btn.title = total
    ? `Inbox (⌘I) — ${total} waiting on you${blocking ? `, ${blocking} blocked` : ""}`
    : "Inbox (⌘I) — nothing waiting on you";
  if (typeof syncSidebarRail === "function") syncSidebarRail();
}

/// Repaint the badge, and the tab when it is open. One call after anything
/// that can change what the inbox holds.
function syncInbox() {
  renderInboxBadge();
  syncWaveLive();
  const entry = state.open.get("view:inbox");
  if (entry) renderInbox(entry.el);
}

// ── Insights ────────────────────────────────────────────────────────
// What clash noticed you keep doing, and what could do it for you
// (docs/insights.md). The model is insights.js; this is the page and the
// actions behind its cards. Settings → Insights is bound with the settings.

/// The run whose suggestions the page has shown (gui-state.json
/// `insights.seenRun`); the inbox row lasts until then.
let insightsSeenRun = "";
let insightsLoading = null;
let insightsTimer = null;

/// `insights_status`, then `insights_list` when the status moved, nothing
/// is cached yet, or `force`. One load at a time.
function loadInsights(force = false) {
  if (insightsLoading) return insightsLoading;
  insightsLoading = (async () => {
    try {
      const key = (st) =>
        st ? JSON.stringify([st.enabled, st.running && st.running.runId, st.lastRunAt, st.lastError, (st.runs || []).length]) : "";
      const before = key(state.insightsStatus);
      state.insightsStatus = await invoke("insights_status");
      if (force || !state.insightsList || before !== key(state.insightsStatus))
        state.insightsList = await invoke("insights_list");
    } catch (e) {
      console.error("insights failed:", e);
    }
  })().finally(() => {
    insightsLoading = null;
  });
  return insightsLoading;
}

/// Repaint what shows Insights — the page, the header button, the inbox
/// row — from the cache.
function paintInsights() {
  state.insightsNew = insightsNews(state.insightsList, insightsSeenRun, state.insightsStatus);
  const btn = $("insights-btn");
  if (btn) btn.classList.toggle("has-news", !!state.insightsNew);
  const entry = state.open.get("view:insights");
  if (entry) renderInsights(entry.el);
  syncInbox();
}

async function syncInsights(force = false) {
  await loadInsights(force);
  markInsightsSeen();
  paintInsights();
}

/// The page is on screen with the latest run: that run's inbox row goes.
function markInsightsSeen() {
  const list = state.insightsList;
  const entry = state.open.get("view:insights");
  if (!entry || !entry.el.isConnected || !list || !list.runId || list.runId === insightsSeenRun) return;
  insightsSeenRun = list.runId;
  saveWorkspaces();
}

/// Open (or focus) the Insights page. Singleton tab, like the inbox.
function openInsightsTab() {
  openViewTab("view:insights", "✦ Insights", (el) => {
    el.classList.add("insights-view");
    el._insights = null;
    el._insightsSig = null;
    renderInsights(el);
    syncInsights(true).then(pollInsights);
  });
}

/// While the page is open and on screen: every 5 s during a run, every 30 s
/// otherwise. Ends once the tab is closed.
function pollInsights() {
  clearTimeout(insightsTimer);
  insightsTimer = null;
  if (!state.open.has("view:insights")) return;
  const running = !!(state.insightsStatus && state.insightsStatus.running);
  insightsTimer = setTimeout(async () => {
    const entry = state.open.get("view:insights");
    if (!entry) return;
    if (entry.el.isConnected && !document.hidden) await syncInsights();
    pollInsights();
  }, running ? 5000 : 30000);
}

/// The header — built once and kept on the element, so a repaint never
/// rebuilds the buttons under the pointer — and the body it repaints.
function buildInsightsShell(el) {
  el.innerHTML = "";
  const head = keeperEl("div", "ins-head");
  const top = keeperEl("div", "ins-head-top");
  top.appendChild(keeperEl("h2", "", "Insights"));
  const status = keeperEl("span", "ins-status");
  top.appendChild(status);
  top.appendChild(keeperEl("span", "spacer"));
  const session = keeperEl("button", "ins-btn hidden", "Open session");
  session.type = "button";
  session.onclick = () => busyButton(session, () => openInsightsSession());
  const settings = keeperEl("button", "ins-btn", "Settings…");
  settings.type = "button";
  settings.title = "What Insights reads, how often it runs, and which agent writes the suggestions";
  settings.onclick = () => openSettings("insights");
  const run = keeperEl("button", "primary", "Analyze now");
  run.type = "button";
  run.onclick = () => runInsightsNow(run);
  top.append(session, settings, run);
  head.appendChild(top);
  const intro = keeperEl(
    "p",
    "ins-intro",
    "clash reads how you have worked lately, finds what you keep doing, and suggests what could do it for you: a keeper, a workflow item, a skill, an instruction for your agents, or an idea for clash itself. Nothing is created until you click."
  );
  head.appendChild(intro);
  const body = keeperEl("div", "ins-body");
  el.append(head, body);
  return { status, run, session, intro, body };
}

/// The page: the header's status and buttons on every paint, the summary
/// and the cards only when what they show changed.
function renderInsights(el) {
  if (!el._insights) el._insights = buildInsightsShell(el);
  const shell = el._insights;
  const status = state.insightsStatus;
  const list = state.insightsList;
  const line = insightsStatusLine(status, Date.now());
  const on = !!(status && status.enabled);
  const running = !!(status && status.running);
  // Off, the body says so and explains it; the header stays quiet.
  shell.status.textContent = line.tone === "off" ? "" : line.text;
  shell.status.className = `ins-status ${line.tone}`;
  shell.intro.classList.toggle("hidden", !!status && !on);
  if (!shell.run.dataset.busy) {
    shell.run.disabled = !on || running;
    shell.run.textContent = running ? "Analyzing…" : "Analyze now";
  }
  shell.run.title = !on
    ? "Turn Insights on first"
    : running
      ? "An analysis is running — Open session to watch it"
      : "Read your recent conversations now and ask an agent for suggestions";
  const sid = insightsRunSession(status);
  shell.session.classList.toggle("hidden", !sid || !on);
  shell.session.title = running
    ? "Watch the analysis as it runs"
    : "Reopen the agent that wrote these suggestions, to ask it about them";
  const days = state.insightsSettings && state.insightsSettings.days;
  const sig = JSON.stringify([on, running, status && status.lastRunAt, status && status.featureRepo, days, list]);
  if (el._insightsSig === sig) return;
  el._insightsSig = sig;
  const body = shell.body;
  body.innerHTML = "";
  if (!status) {
    body.appendChild(keeperEl("p", "hint", "loading…"));
    return;
  }
  if (!on) {
    body.appendChild(insightsOffEl());
    return;
  }
  if (list && (list.summary || "").trim()) body.appendChild(insightsSummaryEl(list));
  const view = insightsView(list, { featureRepo: status.featureRepo });
  if (!view.total) {
    body.appendChild(insightsEmptyEl(status, list));
    return;
  }
  for (const g of view.groups) {
    const head = keeperEl("div", "ins-group");
    head.appendChild(keeperEl("b", "", g.label));
    head.appendChild(keeperEl("span", "", `${g.cards.length} · ${g.hint}`));
    body.appendChild(head);
    const grid = keeperEl("div", "ins-grid");
    for (const { s, card } of g.cards) grid.appendChild(insightCardEl(s, card));
    body.appendChild(grid);
  }
}

/// Insights is off: what it would do, what it reads, and the switch.
function insightsOffEl() {
  const days = (state.insightsSettings && state.insightsSettings.days) || 14;
  const box = keeperEl("div", "ins-off");
  box.appendChild(keeperEl("h3", "", "Insights is off"));
  box.appendChild(
    keeperEl(
      "p",
      "",
      `When it is on, clash reads your Claude Code conversations of the last ${days} days on this machine and counts what you keep asking for, restating or running. An agent then turns those patterns into a few suggestions you can act on in one click — or dismiss.`
    )
  );
  box.appendChild(
    keeperEl(
      "p",
      "",
      "What it reads stays on this machine. The agent sees only a digest — counts, times of day and a few short examples with keys, tokens and e-mail addresses removed — in a session you can open like any other."
    )
  );
  const acts = keeperEl("div", "ins-acts");
  const turnOn = keeperEl("button", "primary", "Turn on Insights");
  turnOn.type = "button";
  turnOn.onclick = () => busyButton(turnOn, () => setInsightsSettings({ enabled: true }));
  const more = keeperEl("button", "ins-btn", "Settings…");
  more.type = "button";
  more.onclick = () => openSettings("insights");
  acts.append(turnOn, more);
  box.appendChild(acts);
  return box;
}

/// The analyst's summary of how you work, with where it comes from.
function insightsSummaryEl(list) {
  const box = keeperEl("div", "ins-summary");
  box.appendChild(keeperEl("div", "ins-summary-label", "HOW YOU WORK"));
  box.appendChild(keeperEl("p", "ins-summary-text", list.summary.trim()));
  const facts = [];
  if (list.finishedAt)
    facts.push(`From the analysis of ${new Date(list.finishedAt).toLocaleDateString(undefined, { day: "numeric", month: "long" })}`);
  const n = (list.suggestions || []).length;
  facts.push(`${n} open suggestion${n === 1 ? "" : "s"}`);
  if (list.dropped) facts.push(`${list.dropped} unreadable suggestion${list.dropped === 1 ? "" : "s"} left out`);
  box.appendChild(keeperEl("div", "ins-summary-facts", facts.join(" · ")));
  return box;
}

function insightsEmptyEl(status, list) {
  const text = status.running
    ? "An analysis is running. Its suggestions appear here when the agent is done — usually within a few minutes."
    : !status.lastRunAt && !(list && list.runId)
      ? "No analysis yet. Analyze now reads your recent conversations and asks an agent what could save you time; it takes a few minutes."
      : "Nothing open. Every suggestion of the last analysis was dismissed or acted on, or it found nothing worth suggesting. The next analysis looks again.";
  return keeperEl("p", "ins-empty", text);
}

/// One suggestion: what it is, why, the evidence, and what to do with it.
function insightCardEl(s, card) {
  const el = keeperEl("div", `ins-card kind-${card.kind}`);
  const top = keeperEl("div", "ins-card-top");
  const kind = keeperEl("span", "ins-kind");
  kind.appendChild(keeperEl("span", "ins-kind-glyph", card.glyph));
  kind.appendChild(keeperEl("span", "", card.kindLabel));
  top.appendChild(kind);
  top.appendChild(keeperEl("span", `ins-conf ${card.confidence.id}`, card.confidence.label));
  el.appendChild(top);
  el.appendChild(keeperEl("h3", "ins-title", card.title));
  if (card.why) el.appendChild(keeperEl("p", "ins-why", card.why));
  const facts = keeperEl("div", "ins-facts");
  const fact = (label, text) => {
    const f = keeperEl("span", "ins-fact");
    f.appendChild(keeperEl("b", "", label));
    f.appendChild(keeperEl("span", "", text));
    facts.appendChild(f);
  };
  if (card.evidence.line) fact("Seen", card.evidence.line);
  if (card.saves) fact("Saves", card.saves);
  if (facts.children.length) el.appendChild(facts);
  if (card.evidence.examples.length) {
    const ex = document.createElement("details");
    ex.className = "ins-examples";
    const sum = document.createElement("summary");
    sum.textContent = card.evidence.about ? `What it saw — ${card.evidence.about}` : "What it saw";
    ex.appendChild(sum);
    const ul = keeperEl("ul");
    for (const x of card.evidence.examples) ul.appendChild(keeperEl("li", "", x));
    ex.appendChild(ul);
    el.appendChild(ex);
  }
  el.appendChild(
    card.action.problem
      ? keeperEl("p", "ins-problem", `This one cannot be acted on: ${card.action.problem}. Dismiss it, or mark it done.`)
      : keeperEl("p", "ins-does", card.action.does)
  );
  const acts = keeperEl("div", "ins-acts");
  const go = keeperEl("button", "primary", card.action.label);
  go.type = "button";
  go.disabled = !!card.action.problem;
  go.onclick = () => busyButton(go, () => insightsAct(s));
  acts.appendChild(go);
  if (card.copy) {
    const copy = keeperEl("button", "ins-btn", "Copy");
    copy.type = "button";
    copy.title = "Copy the whole proposal as markdown";
    copy.onclick = () => copyText(featureIssueText(s), "the proposal");
    acts.appendChild(copy);
  }
  // The two that retire the card stay together, at the end, when the row wraps.
  const retire = keeperEl("span", "ins-acts-end");
  const done = keeperEl("button", "ins-btn", "Done already");
  done.type = "button";
  done.title = "You already have this, or did it yourself — it will not be suggested again";
  done.onclick = () =>
    busyButton(done, async () => {
      if (await insightsOutcome(s, "done")) flashToast("Marked done — it will not be suggested again");
    });
  const dismiss = keeperEl("button", "ins-btn", "Dismiss…");
  dismiss.type = "button";
  dismiss.title = "Not useful — it will not be suggested again. You can say why; the next analysis reads it";
  dismiss.onclick = () => busyButton(dismiss, () => insightsDismiss(s));
  retire.append(done, dismiss);
  acts.appendChild(retire);
  el.appendChild(acts);
  return el;
}

/// Start an analysis now. The button repaints as running once the busy
/// lock lets go of it.
async function runInsightsNow(btn) {
  const started = await busyButton(btn, async () => {
    try {
      await invoke("insights_run", { cols: 120, rows: 40 });
      return true;
    } catch (e) {
      uiAlert(`Could not start the analysis: ${e}`);
      return false;
    }
  });
  if (started) flashToast("Analysis started — Open session to watch it; the suggestions appear here when it is done");
  await syncInsights(true);
  pollInsights();
}

async function openInsightsSession() {
  const sid = insightsRunSession(state.insightsStatus);
  if (!sid) return;
  await refreshSessions();
  openSession(sid, "Insights", { home: ws() });
}

/// Record what became of a suggestion; it leaves the page at once.
async function insightsOutcome(s, outcome, reason = null) {
  try {
    await invoke("insights_outcome", { identity: s.identity, outcome, reason });
  } catch (e) {
    uiAlert(`Insights: ${e}`);
    return false;
  }
  const list = state.insightsList;
  if (list) state.insightsList = { ...list, suggestions: (list.suggestions || []).filter((x) => x.identity !== s.identity) };
  paintInsights();
  return true;
}

async function insightsDismiss(s) {
  const reason = await uiDialog({
    message:
      "Dismiss this suggestion? It will not come back. Saying why is optional — the next analysis reads it and suggests better.",
    input: "",
    okLabel: "Dismiss",
  });
  if (reason === null) return;
  if (await insightsOutcome(s, "dismissed", reason.trim() || null)) flashToast("Dismissed — it will not be suggested again");
}

/// A card's primary action, by kind (docs/insights.md → Acting on a suggestion).
function insightsAct(s) {
  if (s.kind === "keeper") return insightsCreateKeeper(s);
  if (s.kind === "workflow") return insightsCreateItem(s);
  if (s.kind === "skill") return insightsInstallSkill(s);
  if (s.kind === "instruction") return insightsAddInstruction(s);
  if (s.kind === "clash-feature") return insightsProposeFeature(s);
}

/// The keeper editor, filled in; the suggestion is acted on once it is saved.
async function insightsCreateKeeper(s) {
  if (!state.keeperSettings) await loadKeepers();
  if (!(state.keeperSettings && state.keeperSettings.enabled)) {
    const pick = await uiChoice({
      message: "Keepers are off",
      detail:
        "A keeper you create now would not wake until keepers are on. Turn them on and continue, or open the keepers settings first.",
      choices: [
        { label: "Keepers settings…", value: "page" },
        { label: "Turn on and continue", value: "on", primary: true },
      ],
    });
    if (pick === "page") return openKeepersTab();
    if (pick !== "on") return;
    await setKeeperSettings({ enabled: true });
  }
  await editKeeperFlow(insightsKeeperView(s), { onSaved: () => insightsOutcome(s, "acted") });
}

function insightsCreateItem(s) {
  const d = s.workflow || {};
  return newWorkflowFlow({
    prefill: { title: d.title || s.title || "", description: d.description || "", repoPath: d.repo_path || d.repoPath || "" },
    onCreated: () => insightsOutcome(s, "acted"),
  });
}

/// The SKILL.md, rendered and as source, and the agent it is installed for.
async function insightsInstallSkill(s) {
  const draft = s.skill;
  const harness = await keeperHarnessOptions().catch(() => null);
  const choice = insightsAgentChoices(harness, state.insightsStatus && state.insightsStatus.agent);
  let agent = choice.value;
  const d = keeperDialog(`Install the skill “${draft.name}”`);
  d.save.textContent = "Install";
  if (draft.description) d.body.appendChild(keeperEl("p", "ins-dialog-lead", draft.description));
  const where = keeperEl("p", "ins-dialog-note");
  const sayWhere = () => {
    const a = choice.items.find((x) => x.id === agent);
    where.textContent = `Written to ${a ? a.label : agent}'s skills folder as ${draft.name}/SKILL.md. A skill of that name already there is never replaced: the install is refused.`;
  };
  keeperField(d.body, "Install for", keeperSegmented(choice.items, agent, (id) => ((agent = id), sayWhere())));
  d.body.appendChild(where);
  sayWhere();
  const md = keeperEl("div", "wf-md ins-preview");
  renderMarkdown(md, skillFrontmatter(draft.body).body);
  const src = keeperEl("pre", "ins-preview ins-source hidden", draft.body);
  const show = (id) => {
    md.classList.toggle("hidden", id !== "read");
    src.classList.toggle("hidden", id !== "src");
  };
  keeperField(d.body, "What it says", keeperSegmented([{ id: "read", label: "Preview" }, { id: "src", label: "SKILL.md source" }], "read", show));
  d.body.append(md, src);
  d.save.onclick = () =>
    busyButton(d.save, async () => {
      try {
        const path = await invoke("insights_install_skill", { agent, name: draft.name, body: draft.body });
        d.close();
        flashToast(`Installed ${draft.name} — ${path}`);
        insightsOutcome(s, "acted");
      } catch (e) {
        d.fail(`${e}`);
      }
    });
}

/// The line and the CLAUDE.md it goes into; confirming appends it.
function insightsAddInstruction(s) {
  const draft = s.instruction;
  const form = { scope: draft.scope === "project" ? "project" : "user", project: draft.project || "", text: draft.text || "" };
  const d = keeperDialog("Add an instruction for your agents");
  d.save.textContent = "Append";
  d.body.appendChild(
    keeperEl("p", "ins-dialog-lead", "Your agents read CLAUDE.md at the start of every session, so this is something you will not have to say again.")
  );
  const text = document.createElement("textarea");
  text.rows = 3;
  text.className = "ins-instruction";
  text.value = form.text;
  text.oninput = () => (form.text = text.value);
  keeperField(d.body, "The line", text, "appended as written — edit it here if you like");
  const target = keeperEl("div", "ins-target");
  const projSlot = keeperEl("div");
  const sayTarget = () => {
    projSlot.classList.toggle("hidden", form.scope !== "project");
    const t = instructionTarget(form.scope, form.project);
    target.replaceChildren(
      ...(t ? [keeperEl("span", "", "Appends to"), keeperEl("code", "", t)] : [keeperEl("span", "", "Pick the project whose CLAUDE.md gets the line")])
    );
  };
  keeperField(
    d.body,
    "Read by",
    keeperSegmented(
      [
        { id: "user", label: "Every project", title: "~/.claude/CLAUDE.md — read in every session" },
        { id: "project", label: "One project", title: "The project's CLAUDE.md — read in that project's sessions" },
      ],
      form.scope,
      (id) => ((form.scope = id), sayTarget())
    )
  );
  const projRow = keeperEl("div", "input-with-btn");
  const proj = Object.assign(document.createElement("input"), { type: "text", value: form.project, placeholder: "the project's folder", spellcheck: false });
  proj.oninput = () => ((form.project = proj.value), sayTarget());
  const browse = keeperEl("button", "icon-btn");
  browse.type = "button";
  browse.title = "Choose a folder";
  browse.innerHTML = svgIcon("folder", 14);
  browse.onclick = async () => {
    const picked = await pickDirectory(proj.value, "The project whose CLAUDE.md gets the line");
    if (picked) {
      proj.value = picked;
      form.project = picked;
      sayTarget();
    }
  };
  projRow.append(proj, browse);
  keeperField(projSlot, "Project", projRow);
  d.body.append(projSlot, target);
  sayTarget();
  d.save.onclick = () =>
    busyButton(d.save, async () => {
      if (!form.text.trim()) return d.fail("The line is empty");
      if (form.scope === "project" && !form.project.trim()) return d.fail("Pick the project whose CLAUDE.md gets the line");
      try {
        const path = await invoke("insights_add_instruction", {
          scope: form.scope,
          project: form.scope === "project" ? form.project.trim() : null,
          text: form.text.trim(),
        });
        d.close();
        flashToast(`Added to ${path}`);
        insightsOutcome(s, "acted");
      } catch (e) {
        d.fail(`${e}`);
      }
    });
}

/// GitHub's new-issue form, filled in; you submit it there.
function insightsProposeFeature(s) {
  const url = featureIssueUrl(state.insightsStatus && state.insightsStatus.featureRepo, s);
  if (!url) return uiAlert("clash's repository is not known here, so the issue form cannot be opened. Copy the proposal instead.");
  openLink(url);
  flashToast("The issue is filled in — review and submit it on GitHub, then mark this suggestion Done already");
}

// ── Machines ──────────────────────────────────────────────────────────
//
// The clash instances this GUI can see (docs/remote.md): this one first, read
// from its own backend, then every paired instance, polled by the backend with
// the token it keeps (the webview never holds one). What is said about each
// comes from remote-model.js — the same model as the phone page.

const machinesPolls = new Map(); // instanceKey → poll record
const machinesStates = new Map(); // peer url → { state, error }: its session and item lists
let machinesPeers = []; // [{ name, url }] — no tokens
let machinesTimer = null;

/// Open (or focus) the Machines view. Singleton tab, like the inbox.
function openMachinesTab() {
  openViewTab("view:machines", "⌬ Machines", (el) => {
    el.classList.add("wf-board-wrap");
    buildMachinesView(el);
    pollMachines();
  });
}

/// The header (with the pairing field) is built once and the list repainted,
/// so a poll never steals the field's focus.
function buildMachinesView(el) {
  el.innerHTML = "";
  const head = document.createElement("div");
  head.className = "mx-head";
  head.innerHTML =
    "<h2>Machines</h2>" +
    "<p class='hint'>This clash and the clash instances paired with it — whether each one is running, its sessions and what waits on you there. Open a paired clash's session to answer it, or its item to answer a decision (that clash must allow actions: Settings → Remote).</p>";
  // Pairing like a TV: the other clash shows a code (its Settings → Remote →
  // Pair a new device); type its address and that code here.
  const form = document.createElement("form");
  form.className = "mx-pair";
  const input = document.createElement("input");
  input.type = "text";
  input.placeholder = "Address of the other clash (100.64.1.2:7878)";
  input.autocomplete = "off";
  input.spellcheck = false;
  const code = document.createElement("input");
  code.type = "text";
  code.inputMode = "numeric";
  code.placeholder = "Code";
  code.autocomplete = "one-time-code";
  code.className = "mx-pair-code";
  const add = document.createElement("button");
  add.type = "submit";
  add.textContent = "Pair";
  form.append(input, code, add);
  form.onsubmit = async (e) => {
    e.preventDefault();
    if (!parseOrigin(input.value)) {
      flashToast("Type the other clash's address, as its Settings → Remote shows it");
      return;
    }
    if (pairCode(code.value).length !== 6) {
      flashToast("Type the 6-digit code the other clash shows");
      return;
    }
    await busyButton(add, async () => {
      try {
        machinesPeers = await invoke("pair_remote_peer", { address: input.value.trim(), code: code.value });
        input.value = "";
        code.value = "";
        pollMachines();
      } catch (err) {
        uiAlert(`Pairing failed: ${err}`);
      }
    });
  };
  head.appendChild(form);
  const list = document.createElement("div");
  list.className = "mx-list";
  el.append(head, list);
  renderMachines(el);
}

/// One poll of every instance, then a repaint. Stops itself once the tab is closed.
async function pollMachines() {
  if (!state.open.has("view:machines")) {
    clearInterval(machinesTimer);
    machinesTimer = null;
    return;
  }
  if (!machinesTimer) machinesTimer = setInterval(pollMachines, REMOTE_POLL_MS);
  try {
    machinesPeers = await invoke("list_remote_peers");
  } catch (_) {}
  const local = await invoke("local_instance_status").then(
    (status) => ({ ok: true, status }),
    (e) => ({ error: String(e) })
  );
  machinesPolls.set("local", recordPoll(machinesPolls.get("local"), local, Date.now()));
  await Promise.all(
    machinesPeers.map(async (p) => {
      const r = await invoke("poll_remote_peer", { url: p.url }).catch((e) => ({ error: String(e) }));
      machinesPolls.set(p.url, recordPoll(machinesPolls.get(p.url), r, Date.now()));
      // What waits there, for the card's rows — only from a clash that answers.
      if (r.ok) {
        const st = await invoke("peer_call", { url: p.url, call: { call: "state" } }).then(
          (state) => ({ state }),
          (e) => ({ error: String(e) })
        );
        machinesStates.set(p.url, st);
      } else {
        machinesStates.delete(p.url);
      }
    })
  );
  const entry = state.open.get("view:machines");
  if (entry) renderMachines(entry.el);
}

function renderMachines(el) {
  const list = el.querySelector(".mx-list");
  if (!list) return;
  const now = Date.now();
  const instances = orderInstances([
    localInstance(),
    ...machinesPeers.map((p) => ({ kind: "remote", name: p.name, url: p.url, token: "" })),
  ]);
  list.replaceChildren();
  for (const inst of instances) {
    const v = instanceView(inst, machinesPolls.get(instanceKey(inst)), now);
    const card = document.createElement("div");
    card.className = `mx-card mx-${v.state}`;
    const chip = { connected: "wf-done", reconnecting: "wf-active", checking: "wf-active" }[v.state] || "mx-lost";
    card.innerHTML =
      `<div class="mx-top"><span class="mx-name">${escapeHtml(v.name)}</span>` +
      `<span class="wf-chip ${chip}">${escapeHtml(v.kind === "local" ? "this clash" : v.state)}</span>` +
      (v.needsYou != null
        ? `<span class="mx-needs${v.needsYou ? " hot" : ""}">${Number(v.needsYou) || 0} need you</span>`
        : "") +
      `</div><div class="mx-detail">${escapeHtml(v.detail)}</div>` +
      (v.facts.length ? `<div class="mx-facts">${escapeHtml(v.facts.join(" · "))}</div>` : "") +
      (v.kind === "remote" ? `<div class="mx-url">${escapeHtml(v.url)}</div>` : "");
    if (v.kind === "local") {
      card.title = "Open the inbox";
      card.onclick = () => openInboxTab();
    } else {
      const forget = document.createElement("button");
      forget.className = "mx-forget";
      forget.textContent = "Forget";
      forget.onclick = async () => {
        try {
          machinesPeers = await invoke("remove_remote_peer", { url: v.url });
          machinesPolls.delete(v.url);
          machinesStates.delete(v.url);
          renderMachines(el);
        } catch (err) {
          uiAlert(`Could not forget ${v.name}: ${err}`);
        }
      };
      card.querySelector(".mx-top").appendChild(forget);
      if (v.state === "connected") card.appendChild(peerRowsEl({ name: v.name, url: v.url }));
    }
    list.appendChild(card);
  }
}

/// What waits on you on a paired clash, as the inbox's own rows; a session
/// opens in a tab to answer, a workflow item opens its decisions.
function peerRowsEl(peer) {
  const box = document.createElement("div");
  box.className = "mx-rows";
  const got = machinesStates.get(peer.url);
  if (!got) return box;
  if (got.error) {
    box.innerHTML = `<p class="hint">${escapeHtml(got.error)}</p>`;
    return box;
  }
  const st = got.state || {};
  const rows = attentionRows({ sessions: st.sessions || [], workflows: st.workflows || [] });
  if (!rows.length) {
    box.innerHTML = '<p class="hint">Nothing waits on you there.</p>';
    return box;
  }
  for (const row of rows.slice(0, 8)) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "mx-row";
    b.innerHTML =
      `<span class="mx-row-title">${escapeHtml(row.title)}</span>` +
      `<span class="mx-row-why">${escapeHtml(row.reasons.join(" · "))}</span>`;
    b.onclick = (ev) => {
      ev.stopPropagation();
      if (row.kind === "session") openPeerSession(peer, row.sessionId, row.title);
      else {
        const item = (st.workflows || []).find((i) => i.project === row.project && i.slug === row.slug);
        if (item) openPeerDecisions(peer, item);
      }
    };
    box.appendChild(b);
  }
  if (rows.length > 8) box.insertAdjacentHTML("beforeend", `<p class="hint">and ${rows.length - 8} more</p>`);
  return box;
}

/// A paired clash's session in a tab: its screen (re-read every 1.5s, drawn
/// by xterm like the phone's), the prompt's options, the phone's key bar
/// with its second-click rule, a queued follow-up and stash. Every call goes
/// through `peer_call`, so the token never reaches the webview.
function openPeerSession(peer, sessionId, title) {
  const key = `view:peer:${peer.url}#${sessionId}`;
  openViewTab(key, `⌬ ${title} · ${peer.name}`, (el) => {
    el.classList.add("mx-session");
    el.innerHTML = "";
    const call = (c) => invoke("peer_call", { url: peer.url, call: { ...c, session: sessionId } });
    // That clash lets devices type into sessions: the terminal is a keyboard.
    const typing = () => {
      const st = machinesStates.get(peer.url);
      return !!(st && st.state && st.state.allow && st.state.allow.control);
    };
    const head = document.createElement("div");
    head.className = "mx-session-head";
    head.innerHTML = `<h2>${escapeHtml(title)}</h2><span class="dim">${escapeHtml(peer.name)} · ${escapeHtml(peer.url)}</span>`;
    const err = document.createElement("p");
    err.className = "mx-error";
    err.hidden = true;
    const prompt = document.createElement("div");
    prompt.className = "mx-prompt";
    const screenBox = document.createElement("div");
    screenBox.className = "mx-screen";
    const keys = document.createElement("div");
    keys.className = "mx-keys";
    const follow = document.createElement("div");
    follow.className = "mx-follow";
    const ta = document.createElement("textarea");
    ta.placeholder = "Queue a follow-up — sent when the session is next idle at its prompt";
    const send = document.createElement("button");
    send.textContent = "Queue follow-up";
    const stash = document.createElement("button");
    stash.className = "mx-stash";
    follow.append(ta, send, stash);
    const note = document.createElement("p");
    note.className = "hint";
    el.append(head, err, prompt, screenBox, keys, follow, note);

    let screen = null;
    let armed = null;
    let term = null;
    const fail = (e) => {
      err.textContent = String(e);
      err.hidden = false;
    };
    const paint = (v) => {
      if (!v || !v.ansi || typeof Terminal === "undefined") return;
      const { cols, rows } = termSize(v);
      if (!term) {
        const t = new Terminal({
          cols,
          rows,
          disableStdin: !typing(),
          cursorBlink: false,
          scrollback: 0,
          fontFamily: state.settings.fontFamily,
          fontSize: state.settings.fontSize,
          lineHeight: state.settings.lineHeight,
          theme: TERM_THEME,
        });
        screenBox.replaceChildren();
        t.open(screenBox);
        // Keys typed into the terminal go to that clash's session, batched.
        t.onData((d) => typeIn(d));
        term = { t, cols, rows, ansi: "" };
      }
      if (term.cols !== cols || term.rows !== rows) {
        term.t.resize(cols, rows);
        Object.assign(term, { cols, rows, ansi: "" });
      }
      if (term.ansi === v.ansi) return;
      term.ansi = v.ansi;
      const bin = atob(v.ansi);
      const bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
      const [cr, cc] = v.cursor || [0, 0];
      term.t.write("\x1b[0m\x1b[H\x1b[2J");
      term.t.write(bytes);
      term.t.write(`\x1b[${cr + 1};${cc + 1}H\x1b[?25${v.cursor_hidden ? "l" : "h"}`);
    };
    const live = (id) => armed && armed.id === id && Date.now() - armed.at < ARM_MS;
    const press = async (b, id) => {
      const step = tapButton(b, armed, id, Date.now());
      armed = step.armed;
      if (step.do === "arm") {
        render();
        setTimeout(render, ARM_MS + 50);
        return;
      }
      try {
        await call({ call: "keys", key: b.key });
        err.hidden = true;
      } catch (e) {
        fail(e);
      }
    };
    const render = () => {
      const choices = choiceButtons(screen && screen.prompt);
      prompt.replaceChildren();
      prompt.hidden = !choices.length;
      if (choices.length) {
        const q = document.createElement("div");
        q.className = "mx-question";
        q.textContent = (screen.prompt && screen.prompt.question) || "Choose an option";
        prompt.appendChild(q);
        for (const c of choices) {
          const id = `choice-${c.key}`;
          const b = document.createElement("button");
          b.className = "mx-choice" + (live(id) ? " armed" : "");
          b.textContent = live(id) ? `Click again: ${c.label}` : c.label;
          b.onclick = () => press(c, id);
          prompt.appendChild(b);
        }
      }
      keys.replaceChildren(
        ...keyBar(typing()).map((k) => {
          const id = `key-${k.key}`;
          const b = document.createElement("button");
          b.className = live(id) ? "armed" : "";
          b.textContent = live(id) ? `Click again: ${k.label}` : k.label;
          b.onclick = () => press(k, id);
          return b;
        })
      );
      stash.textContent = live("stash") ? "Click again to stash" : "Stash session";
      stash.classList.toggle("armed", !!live("stash"));
      if (screen && screen.view && screen.view.ansi) paint(screen.view);
      else if (!term)
        screenBox.textContent = screen ? screenTail(screen.lines).join("\n") || "Empty screen." : "Loading…";
    };
    let typed = [];
    let typedTimer = null;
    let sending = Promise.resolve();
    const typeIn = (text) => {
      if (!text || !typing()) return;
      typed.push(text);
      if (typedTimer) return;
      typedTimer = setTimeout(() => {
        typedTimer = null;
        const batches = typedBatches(typed);
        typed = [];
        sending = sending.then(async () => {
          for (const t of batches) {
            try {
              await call({ call: "input", text: t });
            } catch (e) {
              fail(e);
              return;
            }
          }
        });
      }, 40);
    };
    // The screen, live: each call names the screen already shown and that
    // clash answers once it changes (or after a few seconds). Reopening the
    // tab rebuilds it, so the previous build's loop is ended first.
    if (el._mxStop) el._mxStop();
    let watching = true;
    el._mxStop = () => {
      watching = false;
    };
    const nap = (ms) => new Promise((r) => setTimeout(r, ms));
    const watch = async () => {
      while (watching && state.open.has(key)) {
        if (!el.isConnected || document.hidden) {
          await nap(800);
          continue;
        }
        try {
          screen = await call(
            screen && screen.hash ? { call: "watch", after: screen.hash, wait: 3 } : { call: "screen" }
          );
          err.hidden = true;
        } catch (e) {
          fail(e);
          await nap(1500);
        }
        render();
        // A clash too old to watch answers at once: pace it like before.
        if (!(screen && screen.hash)) await nap(1500);
      }
    };
    send.onclick = () =>
      busyButton(send, async () => {
        const text = ta.value.trim();
        if (!text) return;
        try {
          const r = await call({ call: "followup", text });
          ta.value = "";
          note.textContent = `Queued (${r && r.queued} waiting): sent when the session is next idle at its prompt.`;
        } catch (e) {
          fail(e);
        }
      });
    stash.onclick = async () => {
      const step = tapButton({ confirm: true }, armed, "stash", Date.now());
      armed = step.armed;
      if (step.do === "arm") {
        render();
        setTimeout(render, ARM_MS + 50);
        return;
      }
      try {
        await call({ call: "stash" });
        note.textContent = "Stashed on that clash — it stays resumable there.";
      } catch (e) {
        fail(e);
      }
    };
    render();
    watch();
  });
}

/// A paired clash's workflow item: its open decisions, answered there the
/// way its own Decisions tab would (an option, your words, or the agent's
/// call). The answers reach that item's next round on that clash.
function openPeerDecisions(peer, item) {
  const m = decisionsModel(item);
  const backdrop = document.createElement("div");
  backdrop.className = "dialog-backdrop";
  const box = document.createElement("div");
  box.className = "dialog-box mx-decisions";
  const close = () => {
    backdrop.remove();
    fitAll();
  };
  const head = document.createElement("p");
  head.innerHTML = `<strong>${escapeHtml(item.meta.title || item.slug)}</strong> <span class="dim">· ${escapeHtml(peer.name)}</span>`;
  box.appendChild(head);
  const err = document.createElement("p");
  err.className = "mx-error";
  err.hidden = true;
  box.appendChild(err);
  // `c` is the decision's card, removed once that clash recorded the answer.
  const answer = async (d, text, b, c) => {
    if (b.dataset.busy) return;
    try {
      await busyButton(b, () =>
        invoke("peer_call", {
          url: peer.url,
          call: { call: "decision", project: item.project, slug: item.slug, id: d.id, answer: text },
        })
      );
      c.remove();
      flashToast(`${d.id} answered on ${peer.name}`);
    } catch (e) {
      err.textContent = String(e);
      err.hidden = false;
    }
  };
  if (!m.open.length) {
    box.insertAdjacentHTML("beforeend", '<p class="hint">No open decisions on this item.</p>');
  }
  for (const d of m.open) {
    const c = document.createElement("div");
    c.className = "mx-decision";
    const q = document.createElement("div");
    q.className = "mx-question";
    q.textContent = `${d.id} · ${d.text}`;
    c.appendChild(q);
    for (const o of d.options) {
      const b = document.createElement("button");
      b.className = "mx-choice" + (o.recommended ? " primary" : "");
      b.textContent = `${o.key}) ${o.text}${o.recommended ? " — recommended" : ""}`;
      b.onclick = () => answer(d, o.label, b, c);
      c.appendChild(b);
    }
    const own = document.createElement("textarea");
    own.placeholder = "Or your own answer";
    const ownBtn = document.createElement("button");
    ownBtn.textContent = "Answer";
    ownBtn.onclick = () => {
      if (own.value.trim()) answer(d, own.value.trim(), ownBtn, c);
    };
    const agent = document.createElement("button");
    agent.textContent = "🤖 Let the agent decide";
    agent.onclick = () => answer(d, AGENT_DECIDES, agent, c);
    const row = document.createElement("div");
    row.className = "mx-decision-own";
    row.append(own, ownBtn, agent);
    c.appendChild(row);
    box.appendChild(c);
  }
  const actions = document.createElement("div");
  actions.className = "modal-actions";
  const done = document.createElement("button");
  done.textContent = "Close";
  done.onclick = close;
  actions.appendChild(done);
  box.appendChild(actions);
  backdrop.appendChild(box);
  hideBrowserWebviews();
  document.body.appendChild(backdrop);
  wireBackdropDismiss(backdrop, close);
}

// Per-tab UI state (active sub-view, viewed iteration) — survives rebuilds
// triggered by `workflows-changed` so a refresh never yanks you elsewhere.
const wfTabState = new Map(); // "project/slug" -> { subView, iteration }

/// Item detail view: header strip + sub-view bar + content + action bar.
async function buildWorkflowView(el, project, slug) {
  const key = wfKey(project, slug);
  const ts = wfTabState.get(key) || { subView: null, iteration: null };
  wfTabState.set(key, ts);
  el.classList.add("wf-view");
  el.innerHTML = "<p class='hint'>loading…</p>";

  let item = wfItem(project, slug);
  if (!item) {
    try {
      state.workflows = await invoke("list_workflow_items");
    } catch (e) {
      console.error("list_workflow_items failed:", e);
    }
    item = wfItem(project, slug);
  }
  if (!item) {
    el.innerHTML = "<h4>WORKFLOW</h4><p class='hint'>item not found (deleted?)</p>";
    return;
  }

  // Jev's advice, when it has something new to read (cached otherwise).
  wfJevAdvise(project, slug);

  // Opening a PR-bearing parked item refreshes its recorded PR state right
  // away (number, draft/merged state, unanswered-comment count) instead of
  // waiting for the next 60s poll tick — an agent-created PR is URL-only
  // until a refresh fills it. Fire-and-forget: the backend throttles to one
  // gh call per 30s per item and only writes meta on change, so this can
  // never loop the FS watcher.
  {
    const st = item.meta.status;
    if (
      (st === "pr-draft" || st === "pr-ready" || st === "diff-review") &&
      itemPrs(item.meta).length
    ) {
      invoke("refresh_workflow_pr", { project, slug, force: false }).catch(() => {});
    }
  }

  // Landing sub-view depends on the mode: a review-only item has no plan, so
  // the diff is what it is about. Resolved here (not at tab-state creation)
  // because the mode is only known once the item is loaded. A restored tab can
  // also carry a "plan" sub-view the item no longer offers — coerce it, or the
  // view would render a doc with no tab to leave it by.
  // A project in waves opens on its roadmap: where it stands and what is
  // next is the first question about one.
  const hasWaves = !!(waveSummary(item) || wavesIssue(item));
  if (!ts.subView && hasWaves) ts.subView = "waves";
  if (!ts.subView || (ts.subView === "plan" && !wfHasPlanPhase(item)))
    ts.subView = wfHasPlanPhase(item) ? "plan" : "diff";
  if (ts.subView === "waves" && !hasWaves) ts.subView = wfHasPlanPhase(item) ? "plan" : "diff";
  if (ts.subView === "prs" && itemPrs(item.meta).length < 2) ts.subView = "diff";
  // Same coercion for the agent-reviews tab, which only exists once a round has
  // run: a tab restored from a state where it did would otherwise render a doc
  // with no tab to leave it by.
  if (ts.subView === "agentReview" && !(item.hasAgentReview || item.meta.reviewRound))
    ts.subView = "diff";
  if (ts.subView === "handoff" && !item.handoff) ts.subView = "diff";
  // And for Structure, which only exists once an explain round wrote it.
  // Tab names from a persisted layout written before the pairs existed.
  if (ts.subView === "structure" || ts.subView === "explain") ts.subView = "explainDiff";
  if (ts.subView === "blueprint") ts.subView = "explainPlan";
  if (ts.subView === "explainDiff" && !wfExplainAny(item.diffExplain)) ts.subView = "diff";
  if (ts.subView === "explainPlan" && !wfExplainAny(item.planExplain)) ts.subView = "diff";
  // Same for the drift report, which only exists once a comparison round ran.
  if (ts.subView === "drift" && !wfExplainAny(item.driftReport)) ts.subView = "diff";
  // An item with no plan phase has no plan history either.
  if (ts.subView === "revisions" && !wfHasPlanPhase(item)) ts.subView = "diff";
  // The plan drill-downs are now versions of the Plan tab; a tab persisted
  // before that lands there instead of falling through to the diff.
  if (ts.subView === "planAt" || ts.subView === "planDiff") {
    ts.planVersion = ts.subView === "planAt" ? ts.iteration : null;
    ts.planCompare = ts.subView === "planDiff";
    ts.planBase = ts.subView === "planDiff" ? ts.iteration : null;
    ts.subView = wfHasPlanPhase(item) ? "revisions" : "diff";
  }

  el.innerHTML = "";
  const info = wfStatusInfo(item.meta.status);

  // The explanation the agent draws is read at a glance, so its ⤢ hands it
  // the whole tab: everything but the sub-view bar (the way back) steps
  // aside. Gated on the drawing actually existing — a stale `explainBig`
  // from another item would otherwise hide the chrome with no ⤢ to undo it,
  // since the written form has no zoom of its own.
  const explainWhich =
    ts.subView === "explainPlan"
      ? "plan"
      : ts.subView === "explainDiff"
        ? "diff"
        : ts.subView === "drift"
          ? "drift"
          : null;
  const explainForms = explainWhich ? wfExplainFormsFor(item, explainWhich) : null;
  const bigDrawing = !!(
    ts.explainBig &&
    explainForms &&
    explainForms.html &&
    ts.explainView !== "text"
  );

  // ── Header strip ──
  const head = document.createElement("div");
  head.className = "wf-head";
  const warn =
    item.agentAlive === false
      ? ` · <span class="wf-warn">⚠ agent gone</span>`
      : "";
  // Non-default entry modes get their own chip: it explains why the pipeline
  // is shorter than the canonical one (no plan, or a supplied plan).
  const modeChip = wfIsReviewOnly(item)
    ? `<span class="wf-chip wf-mode" title="Review-only item — no planning or first implementation phase">⌕ REVIEW ONLY</span>`
    : item.meta.mode === "from-plan"
      ? `<span class="wf-chip wf-mode" title="The plan was supplied, not written by an agent">◫ FROM PLAN</span>`
      : "";
  const branchBit = item.meta.branch ? ` · ${escapeHtml(item.meta.branch)}` : "";
  head.innerHTML =
    `<span class="wf-title" title="Double-click to rename">${escapeHtml(item.meta.title || item.slug)}</span>` +
    `<span class="wf-chip ${info.cls}">${info.icon} ${info.label}</span>` +
    modeChip +
    `<span class="wf-meta">${escapeHtml(item.project)}${branchBit} · it.${
      item.meta.iteration || 1
    }${warn}</span>` +
    (item.meta.proposedBy
      ? `<span class="wf-chip" title="A keeper proposed this item; nothing ran until you started it">◉ proposed by ${escapeHtml(
          item.meta.proposedBy.replace(/^keeper:/, "")
        )}</span>`
      : "") +
    `<span class="spacer"></span>`;
  head.querySelector(".wf-title").ondblclick = () => renameWorkflowItem(item);
  // One button per PR: the primary (numbers only — its repo is the item's),
  // then each linked PR named by repo. Right-clicking ANY of them opens that
  // PR's own action menu — on a multi-repo item the per-repo decisions have
  // to live somewhere, and the PR itself is the only surface that identifies
  // which repository they are about.
  // A stacked item lists its PRs base → tip, each with its layer. Past a
  // handful the row stops being readable — ten chips with ten states — so a
  // bigger item shows its primary and one summary that opens the Pull
  // requests tab, where every PR has a row of its own.
  const headPrs = itemPrs(item.meta, item.prStack);
  const manyPrs = headPrs.length > WF_HEAD_PR_LIMIT;
  if (manyPrs) {
    const sum = document.createElement("button");
    sum.className = "icon-btn wide wf-itemprs-summary wf-head-ctx";
    const counts = prCounts(headPrs);
    const errs = Object.keys(item.prErrors || {}).length;
    sum.innerHTML = `${svgIcon("pr", 12)}<span>${escapeHtml(prCountsText(counts))}${
      errs ? ` <span class="wf-warn">· ${errs} not refreshed</span>` : ""
    }</span>`;
    sum.title = `Every PR of this item, by ${item.waves ? "wave" : "repository"} — ${checkedAgo(item.prCheckedAt)}`;
    sum.onclick = () => {
      ts.subView = "prs";
      buildWorkflowView(el, item.project, item.slug);
    };
    head.appendChild(sum);
  }
  for (const pr of manyPrs ? headPrs.filter((p) => p.primary) : headPrs) {
    const prBtn = document.createElement("button");
    prBtn.className = "icon-btn wide wf-head-ctx" + (pr.primary ? "" : " wf-linked-pr");
    const label = pr.primary ? `#${pr.number || "PR"}` : prChipLabel(pr);
    const stateBit = prStateLabel(pr);
    prBtn.innerHTML = `${svgIcon("pr", 12)}<span>${escapeHtml(label)}${
      stateBit && stateBit !== "open" ? ` ${escapeHtml(stateBit)}` : ""
    }${pr.stack ? ` <span class="dim">${prStackLabel(pr)}</span>` : ""}</span>`;
    const healthEl = wfPrHealthEl(pr);
    if (healthEl) prBtn.appendChild(healthEl);
    const health = prHealthTitle(pr);
    prBtn.title =
      `${pr.url} — ${pr.primary ? "primary PR" : "linked PR"}${wfPrStackHint(pr)}` +
      (health ? ` · ${health}` : "") +
      "; right-click for this PR's own actions";
    prBtn.onclick = () => openLink(pr.url);
    prBtn.oncontextmenu = (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      showContextMenu(ev.clientX, ev.clientY, wfPrMenu(item, pr, el));
    };
    head.appendChild(prBtn);
  }
  if (item.prStackIssue) head.appendChild(wfStackIssueChip(item.prStackIssue));
  // A project in waves says where it stands from the header, one click from
  // its board.
  // An empty board has no summary: it shows no chip rather than a crash.
  const headWaves = waveSummary(item);
  if (headWaves || wavesIssue(item)) {
    const chip = document.createElement("button");
    chip.className = "icon-btn wide wf-waves-chip wf-head-ctx";
    chip.textContent = wavesIssue(item) ? "Waves ⚠" : headWaves.text;
    chip.title = wavesIssue(item)
      ? `waves.json can't be used: ${wavesIssue(item)}`
      : "Open the waves board";
    chip.onclick = () => {
      ts.subView = "waves";
      buildWorkflowView(el, item.project, item.slug);
    };
    head.appendChild(chip);
  }
  {
    const tourBtn = document.createElement("button");
    tourBtn.className = "icon-btn wf-tour-btn";
    tourBtn.textContent = "?";
    tourBtn.title = "A tour of this view";
    tourBtn.onclick = () => startItemTour(el);
    head.appendChild(tourBtn);
  }
  if (!bigDrawing) el.appendChild(head);

  // ── Pipeline stepper ──
  // "Where am I, what happened, what's left" at a glance: the mode's main
  // line with done/current/future states, the loop counters as chips.
  if (!bigDrawing) {
    const model = wfPipelineModel({
      status: item.meta.status,
      mode: item.meta.mode || "full",
      reviewRound: item.meta.reviewRound || 0,
      iteration: item.meta.iteration || 1,
      prDraft: item.meta.pr && item.meta.pr.url ? !!item.meta.pr.draft : null,
      reviewReturnStatus: item.meta.review ? item.meta.review.returnStatus : null,
      reviewRoundInFlight:
        item.meta.status === "reviewing" && item.meta.review ? item.meta.review.round : 0,
    });
    const strip = document.createElement("div");
    strip.className = "wf-pipeline" + (model.dead ? " dead" : "");
    // A stage you have already passed is clickable: the stepper is where you
    // look to ask "where am I", so it is where you reach when the answer is
    // "further along than I should be". Only the parked stages behind the item
    // qualify — see wfRewindTargets.
    const back = wfMoveTargets(item);
    model.nodes.forEach((n, i) => {
      if (i) {
        const sep = document.createElement("span");
        sep.className = "wf-pipe-sep" + (n.state === "future" ? " future" : "");
        strip.appendChild(sep);
      }
      const to = n.state === "done" ? wfNodeRewindStatus(n.id, back) : null;
      const node = document.createElement("span");
      node.className = `wf-pipe-node ${n.state}${to ? " back" : ""}`;
      // A narrow stepper shows only the dots; the label stays a hover away.
      node.title = n.label + (n.sub ? ` — ${n.sub}` : "");
      node.innerHTML =
        `<span class="wf-pipe-dot">${n.state === "done" ? "✓" : ""}</span>` +
        `<span class="wf-pipe-label">${escapeHtml(n.label)}</span>` +
        (n.sub ? `<span class="wf-pipe-sub">${escapeHtml(n.sub)}</span>` : "");
      if (to) {
        node.title = `Move this item back to ${wfStatusInfo(to).label} — ${wfStageBlurb(to)}. Nothing is deleted; no agent, no tokens.`;
        node.onclick = () => wfMoveBack(item, el, to);
      }
      strip.appendChild(node);
    });
    if (model.chips.length) {
      const sp = document.createElement("span");
      sp.className = "spacer";
      strip.appendChild(sp);
      for (const c of model.chips) {
        const chip = document.createElement("span");
        chip.className = "wf-pipe-chip";
        chip.textContent = c;
        strip.appendChild(chip);
      }
    }
    el.appendChild(strip);
  }

  // ── Sub-view bar ──
  const bar = document.createElement("div");
  bar.className = "wf-subbar";
  // Review-only items have no plan at all — an always-empty Plan tab would
  // read as a missing step rather than an absent phase.
  const subViews = [
    ...(wfHasPlanPhase(item)
      ? [
          ["plan", `Plan${item.hasPlan ? "" : " ·empty"}`],
          // Its own tab rather than a switcher inside Plan: reading the plan
          // and studying how it got here are different jobs, and the reading
          // one must always open on the current text.
          ["revisions", "◫ Revisions"],
        ]
      : []),
    // A project planned as waves: the schedule, what is approved, what runs
    // next and what may run alongside it.
    ...(waveSummary(item) || wavesIssue(item)
      ? [["waves", wavesIssue(item) ? "Waves ⚠" : waveSummary(item).text.split(" · ")[0]]]
      : []),
    // Several PRs get a list of their own: state, threads, stack, wave and
    // whether the last refresh reached them.
    ...(itemPrs(item.meta).length > 1
      ? [["prs", `Pull requests (${itemPrs(item.meta).length})`]]
      : []),
    // "Review" and "Agent reviews" side by side told you nothing about which
    // was which. One holds your notes, the other the reviewer's findings.
    ["review", `Change requests${item.hasReview ? "" : " ·empty"}`],
    // The executor's note at the end of its last phase: what it did, what it
    // is unsure about, what it ran, and what it suggests next.
    ...(item.handoff ? [["handoff", "↩ Hand-off"]] : []),
    // The hand-offs' questions, kept across rounds with your answers.
    ...((item.decisions || []).length ? [["decisions", decisionsTabLabel(item)]] : []),
    // Agent review rounds accumulate, so the tab counts them — that count is
    // the item's review history and the reason a round is worth repeating.
    ...(item.hasAgentReview || item.meta.reviewRound
      ? [["agentReview", `Agent reviews${item.meta.reviewRound ? ` (${item.meta.reviewRound})` : ""}`]]
      : []),
    // Two artifacts, explained separately: what the work is *going* to do and
    // what it *did* are different documents, and a round on one must never
    // overwrite the other. Each tab holds both forms of its explanation — the
    // diagram page and the prose — behind one toggle.
    ...(wfExplainAny(item.planExplain) ? [["explainPlan", "◫ Plan explained"]] : []),
    ...(wfExplainAny(item.diffExplain) ? [["explainDiff", "◫ Changes explained"]] : []),
    // The comparison between those two. Its own tab because it is a third
    // document with a third question — and unlike them it carries a verdict,
    // so it must not read as a variant of either.
    ...(wfExplainAny(item.driftReport) ? [["drift", "⇄ Plan vs changes"]] : []),
    ["diff", item.openAnnotations > 0 ? `Diff 💬${item.openAnnotations}` : "Diff"],
    // The timeline counts everything it feeds on: change rounds + review rounds.
    [
      "history",
      (() => {
        const n = item.historyIterations.length + (item.meta.reviewRound || 0);
        return `Timeline${n ? ` (${n})` : ""}`;
      })(),
    ],
    // Per-item configuration — right-aligned, meta rather than content.
    ["settings", "⚙ Settings"],
  ];
  const selectSubView = (id) => {
    ts.subView = id;
    if (id !== "diff") ts.iteration = null;
    // Clicking either plan tab means "show me the plan", not "show me the
    // comparison I was looking at ten minutes ago".
    if (id === "plan" || id === "revisions") {
      ts.planVersion = null;
      ts.planCompare = false;
      ts.planBase = null;
    }
    buildWorkflowView(el, project, slug);
  };
  // Two item views over the same sub-view list (Settings → Appearance →
  // Workflow item view): Tabs, the row above; Workbench, a grouped outline
  // beside a main column that opens on the next step. A full-screen drawing
  // keeps the bare tab row either way.
  const bench = !bigDrawing && WfOutline.itemViewOf(state.settings.workflowView).id === "workbench";
  el.classList.toggle("wf-bench-view", bench);
  let host = el;
  // Workbench: the outline, the content under its next-step card, and — when
  // the tab is wide — a context rail with the item's waves, PRs and agents
  // (a container query on the tab, so a split pane gets no rail; the header
  // carries the same facts there). See wf-rail.js.
  let rail = null;
  if (bench) {
    const wrap = document.createElement("div");
    wrap.className = "wf-bench";
    const main = document.createElement("div");
    main.className = "wf-bench-main";
    rail = document.createElement("aside");
    rail.className = "wf-rail";
    wrap.append(wfRenderOutline(subViews, ts.subView, selectSubView), rail, main);
    el.appendChild(wrap);
    host = main;
  } else {
    for (const [id, label] of subViews) {
      const b = document.createElement("button");
      const active = ts.subView === id;
      b.className = "wf-subtab" + (active ? " active" : "") + (id === "settings" ? " wf-subtab-end" : "");
      b.textContent = label;
      b.onclick = () => selectSubView(id);
      bar.appendChild(b);
    }
    el.appendChild(bar);
  }

  // ── Last review round outcome ──
  // The verdict and what (if anything) was published, without opening the
  // report. Hidden while a round is in flight — the action bar owns that —
  // and on the explanation tabs, where a review's verdict is a line of text
  // above a document that has nothing to do with it (the Agent reviews tab
  // is one click away).
  if (item.lastAgentReview && item.meta.status !== "reviewing" && !explainWhich) {
    const r = item.lastAgentReview;
    const strip = document.createElement("div");
    strip.className = "wf-review-strip";
    const posted = (r.published || []).length
      ? `Published: ${r.published.join(" · ")}`
      : "Nothing published — findings are local to this item";
    // Whether anything has been done with it yet is the state the strip was
    // missing: a round that reads as finished but was never applied is exactly
    // the case where the review looks like it evaporated. Silent for a round
    // that was never applyable (an explainer, or a round about the artifact of
    // another stage) — see reviewAppliedState.
    const applied = reviewAppliedState(item);
    if (applied === "pending") strip.classList.add("pending");
    const flag =
      applied === "pending"
        ? r.apply === false
          ? ' <span class="wf-review-strip-flag done">nothing to apply</span>'
          : ' <span class="wf-review-strip-flag">not applied yet</span>'
        : applied === "applied"
          ? ' <span class="wf-review-strip-flag done">applied</span>'
          : "";
    strip.innerHTML =
      `<span class="wf-review-strip-round">⌕ ${escapeHtml(roundLabel(r))}${
        r.heading ? ` · ${escapeHtml(r.heading)}` : ""
      }${flag}</span>` +
      `<span class="wf-review-strip-verdict">${escapeHtml(wfShort(r.verdict, 180))}</span>` +
      `<span class="wf-review-strip-published">${escapeHtml(wfShort(posted, 140))}</span>`;
    const says =
      r.apply === true
        ? `\n\nThe round recommends applying its findings${r.applyReason ? `: ${r.applyReason}` : "."}`
        : r.apply === false
          ? `\n\nThe round says its findings are not worth a change round${
              r.applyReason ? `: ${r.applyReason}` : "."
            }`
          : "";
    strip.title = `${r.verdict}\n\n${posted}${says}\n\nClick to open the full report`;
    strip.onclick = () => {
      ts.subView = "agentReview";
      buildWorkflowView(el, project, slug);
    };
    host.appendChild(strip);
  }

  // ── Content ──
  const body = document.createElement("div");
  body.className = "wf-body";
  host.appendChild(body);

  // ── Action bar ──
  // Tabs: below the content. Workbench: on top of it, as the next-step card —
  // "where am I" (the stepper) and "what now" sit together.
  if (!bigDrawing) {
    const actions = document.createElement("div");
    actions.className = "wf-actions";
    if (bench) host.insertBefore(actions, host.firstChild);
    else el.appendChild(actions);
    renderWfActions(actions, el, item);
    if (bench) wfFoldItemZone(actions);
  }
  if (rail) wfRenderRail(rail, el, item, ts);

  // A rebuild (the watcher's, or one after a mutation) returns to where the
  // reader was, on every sub-view.
  Promise.resolve(renderWfSubView(body, el, item, ts)).then(() => {
    if (ts.scrollTop && body.isConnected) {
      body.scrollTop = ts.scrollTop;
      ts.scrollTop = 0;
    }
  });

  // The first item anyone opens gets the item tour, once — after the window
  // tour, so a first launch is not two tours deep. Rebuilds re-check the flag.
  if (!itemTourSeen && tourSeen && !bigDrawing) {
    setTimeout(() => {
      if (!itemTourSeen && el.isConnected && el.offsetParent) startItemTour(el);
    }, 700);
  }
}

/// Workbench's outline: the item's sub-views grouped (Build, Feedback,
/// Explained, History) with counts as badges, Settings at the bottom. The
/// grouping is the pure `WfOutline.wfOutline`, fed the same list as the tabs.
/// The context rail's cards — the rail shows only when the tab is wide (the
/// header carries the same facts otherwise): the waves, the PRs at a glance
/// and the item's agents. Decided by `railModel` (wf-rail.js); each
/// card leads to the tab that holds the full story.
function wfRenderRail(rail, el, item, ts) {
  const m = railModel(item, state.sessions, { subView: ts.subView });
  const go = (view) => {
    ts.subView = view;
    buildWorkflowView(el, item.project, item.slug);
  };
  const card = (title, action) => {
    const c = document.createElement("section");
    c.className = "wf-rail-card";
    const h = document.createElement("div");
    h.className = "wf-rail-card-head";
    const t = document.createElement("span");
    t.className = "wf-actions-caption";
    t.textContent = title;
    h.appendChild(t);
    if (action) h.appendChild(action);
    c.appendChild(h);
    rail.appendChild(c);
    return c;
  };
  const link = (label, fn, title = "") => {
    const b = document.createElement("button");
    b.className = "wf-rail-link";
    b.textContent = label;
    if (title) b.title = title;
    b.onclick = fn;
    return b;
  };
  if (m.waves) {
    const c = card("Waves", link("Roadmap →", () => go("waves")));
    const now = document.createElement("p");
    now.className = "wf-rail-text";
    now.textContent = m.waves.now;
    c.appendChild(now);
    const track = document.createElement("div");
    track.className = "wf-rail-chips";
    for (const w of m.waves.track) {
      const chip = document.createElement("button");
      chip.className = `wf-chip wf-wave-chip wf-wave-chip-${w.state}`;
      chip.textContent = waveName(w.id);
      chip.title = `${w.label} — ${waveStateLabel(w.state)}`;
      chip.onclick = () => go("waves");
      track.appendChild(chip);
    }
    c.appendChild(track);
  }
  if (m.prs) {
    const refresh = document.createElement("button");
    refresh.className = "icon-btn mini";
    refresh.innerHTML = svgIcon("reload", 12);
    refresh.title = `Refresh every PR now — ${m.prs.fresh}`;
    refresh.onclick = () =>
      spinButton(refresh, async () => {
        try {
          await invoke("refresh_workflow_pr", { project: item.project, slug: item.slug, force: true });
        } catch (e) {
          flashToast(`Refresh failed: ${e}`);
        }
        await refreshWorkflows();
        buildWorkflowView(el, item.project, item.slug);
      });
    const c = card("Pull requests", refresh);
    const line = document.createElement("p");
    line.className = "wf-rail-text";
    line.textContent = `${m.prs.text} · ${m.prs.fresh}`;
    if (m.prs.errors) {
      const w = document.createElement("span");
      w.className = "wf-warn";
      w.textContent = ` · ${m.prs.errors} not refreshed`;
      line.appendChild(w);
    }
    c.appendChild(line);
    const chips = document.createElement("div");
    chips.className = "wf-rail-chips";
    for (const pr of m.prs.chips) chips.appendChild(wfPrStateChip(item, el, pr));
    c.appendChild(chips);
    if (m.prs.many)
      c.appendChild(
        link(m.prs.more ? `All pull requests (+${m.prs.more}) →` : "All pull requests →", () => go("prs"))
      );
  }
  if (m.decisions) {
    const d = card("Decisions", link("Answer →", () => go("decisions")));
    const line = document.createElement("p");
    line.className = "wf-rail-text";
    line.textContent = `${m.decisions.text} · ${m.decisions.ids.join(", ")}`;
    d.appendChild(line);
  }
  const c = card("Agents");
  if (!m.agents.length) {
    const none = document.createElement("p");
    none.className = "wf-rail-text dim";
    none.textContent = "No agent session yet.";
    c.appendChild(none);
  }
  for (const a of m.agents) {
    const row = document.createElement("button");
    row.className = "wf-rail-agent" + (a.running ? " running" : "");
    row.title = a.running ? "Open this session" : "Resume this session";
    const dot = document.createElement("span");
    dot.className = `wf-rail-agent-dot st-${a.status}`;
    const name = document.createElement("span");
    name.className = "wf-rail-agent-name";
    name.textContent = a.name;
    const st = document.createElement("span");
    st.className = "wf-rail-agent-status dim";
    st.textContent = a.running ? a.status || "running" : "stashed";
    row.append(dot, name, st);
    row.onclick = () => openSession(a.id, a.name);
    c.appendChild(row);
  }
}

function wfRenderOutline(subViews, active, onPick) {
  const nav = document.createElement("nav");
  nav.className = "wf-outline";
  nav.setAttribute("aria-label", "Item documents");
  const { groups, settings } = WfOutline.wfOutline(subViews, active);
  const entry = (it) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "wf-outline-item" + (it.active ? " active" : "") + (it.empty ? " empty" : "");
    b.innerHTML =
      `<span class="wf-outline-text">${escapeHtml(it.text)}</span>` +
      (it.badge ? `<span class="wf-outline-badge${it.hot ? " hot" : ""}">${it.badge}</span>` : "");
    b.title = it.empty ? `${it.text} — nothing written yet` : it.text;
    b.onclick = () => onPick(it.id);
    return b;
  };
  for (const g of groups) {
    const label = document.createElement("div");
    label.className = "wf-outline-group";
    label.textContent = g.label;
    nav.appendChild(label);
    for (const it of g.items) nav.appendChild(entry(it));
  }
  if (settings) {
    const sp = document.createElement("div");
    sp.className = "spacer";
    nav.appendChild(sp);
    nav.appendChild(entry({ ...settings, text: "⚙ Settings" }));
  }
  return nav;
}

/// Workbench folds the Item zone (move back, park, share, abandon) into one
/// More ▾ menu, so the card leads with this step and the decisions. The menu
/// clicks the real buttons: their handlers, busy state and confirmations are
/// exactly the bar's.
function wfFoldItemZone(bar) {
  const zone = bar.querySelector(".wf-actions-item");
  if (!zone) return;
  const btns = [...zone.querySelectorAll(".wf-actions-btns > button")];
  const items = WfOutline.moreMenuItems(
    btns.map((b) => ({ text: b.textContent, danger: b.classList.contains("danger") }))
  );
  if (!items.length) return;
  zone.classList.add("wf-actions-folded");
  const more = document.createElement("button");
  more.type = "button";
  more.className = "wf-more-btn";
  more.textContent = "More ▾";
  more.title = zone.title;
  more.onclick = (ev) => {
    ev.stopPropagation();
    const r = more.getBoundingClientRect();
    showContextMenu(
      r.left,
      r.bottom + 4,
      items.map((it) => ({ label: it.label, danger: it.danger, action: () => btns[it.index].click() }))
    );
  };
  zone.querySelector(".wf-actions-btns").appendChild(more);
}

/// Ask which of the item's PRs an action applies to — the one scope question
/// every PR-shaped action goes through.
///
/// The answer is a **set**: one PR, several, or all of them. A multi-repo
/// change where three repos are ready and one is not has no expression as
/// one-or-all, and that is the normal shape of the work. Nothing is asked
/// when the action has a single candidate (or none — the caller is told
/// why), so single-PR items behave exactly as before.
///
/// Resolves `{ all, urls }`, or null when the user cancelled or the action
/// has nothing to act on.
async function pickPrScope(item, action, opts = {}) {
  const prs = itemPrs(item.meta, item.prStack);
  const model = prScopeModel(prs, action, opts);
  if (!model.candidates.length) {
    if (opts.quiet !== true) uiAlert(model.empty);
    return null;
  }
  if (!model.needed) return model.only;
  const picked = await uiCheckChoice({
    message: model.message,
    detail: model.detail || null,
    allLabel: model.allLabel,
    okLabel: model.okLabel,
    items: model.rows.map((r) => ({
      value: r.url,
      label: r.label,
      detail: r.detail,
      checked: r.checked,
    })),
  });
  if (!picked) return null;
  return prScopeSelection(model, picked);
}

/// The menu one PR of an item gets: everything a PR-shaped action can do,
/// scoped to that PR alone.
///
/// The action bar answers "what happens to this item"; a multi-repo item also
/// needs "what happens to *this* repository's PR", and that question has no
/// home on a bar whose buttons are about the item. Right-clicking the PR is
/// where it belongs — the PR is the thing on screen. Same list wherever a PR
/// chip appears (the item header, the ⇄ PRs dashboard), so the answer never
/// depends on which surface you happened to be looking at.
///
/// Every entry pre-picks the scope and then goes through the *same* action as
/// the bar's button — a second implementation of "mark ready" is how the two
/// end up disagreeing about what the primary does to the item's status.
/// Title fragment naming a PR's stack layer and what it builds on.
function wfPrStackHint(pr) {
  if (!pr.stack) return "";
  const parent = pr.stack.parent ? `, on ${prChipLabel({ url: pr.stack.parent })}` : ", the stack's base";
  return ` · stack layer ${prStackLabel(pr)}${parent}`;
}

/// The "stacking is on but these PRs do not order" warning, with the reason.
function wfStackIssueChip(issue) {
  const chip = document.createElement("span");
  chip.className = "wf-meta wf-stack-issue";
  chip.textContent = "⚠ stack unclear";
  chip.title = `PR stacking is on, but ${issue}. PR actions and reviews treat the PRs as unstacked until this is fixed.`;
  return chip;
}

function wfPrMenu(item, pr, root) {
  const scope = { all: false, urls: [pr.url] };
  const name = prChipLabel(pr);
  const entries = [
    { label: "Open", icon: "file", action: () => openLink(pr.url) },
    {
      label: "Copy URL",
      icon: "copy",
      action: async () => {
        try {
          await invoke("clipboard_write_text", { text: pr.url });
          flashToast("PR URL copied");
        } catch (e) {
          uiAlert(`Copy failed: ${e}`);
        }
      },
    },
    {
      label: "Refresh state",
      icon: "reload",
      action: async () => {
        try {
          // Forced: the passive poll is throttled per item, and someone who
          // asks for a refresh is asking about now.
          await invoke("refresh_workflow_pr", {
            project: item.project,
            slug: item.slug,
            force: true,
          });
          await refreshWorkflows();
          if (root) buildWorkflowView(root, item.project, item.slug);
          flashToast(`${name} refreshed`);
        } catch (e) {
          uiAlert(wfGhHint(e) || `Refresh failed: ${e}`);
        }
      },
    },
  ];
  // Mark ready, only where it is a real act: a non-draft is already ready and
  // a merged one cannot go back.
  if (pr.draft && prLive(pr)) {
    entries.push(null);
    entries.push({
      label: `Mark ${name} ready…`,
      icon: "pr",
      action: () => wfMarkPrReady(item, root, { scope }),
    });
  }
  // A round is one agent session on one item, so these are launches, not
  // batch actions — the menu pre-picks the PR and the composer confirms it.
  if (wfCanReview(item)) {
    entries.push(null);
    entries.push({
      label: `Code review ${name}…`,
      icon: "search",
      action: () => launchWfReview(item, root, { prUrls: [pr.url] }),
    });
    entries.push({
      label: pr.unanswered
        ? `Answer ${pr.unanswered} thread${pr.unanswered > 1 ? "s" : ""} on ${name}…`
        : `Answer comments on ${name}…`,
      icon: "inbox",
      action: () => launchWfReviewRespond(item, root, { scope }),
    });
    if (wfCanSelfReview(item) && prLive(pr)) {
      entries.push({
        label: `Post a verdict on ${name}…`,
        icon: "search",
        action: () => launchWfSelfReview(item, root, { scope }),
      });
    }
  }
  if (item.lastAgentReview) {
    entries.push({
      label: `Post round ${item.lastAgentReview.round} to ${name}…`,
      icon: "external-link",
      action: () => publishWfReview(item, { scope }),
    });
  }
  // Unlinking is a linked PR's own lifecycle — the primary's is the pipeline.
  if (!pr.primary) {
    entries.push(null);
    entries.push({
      label: "Unlink…",
      icon: "x",
      danger: true,
      action: async () => {
        if (
          !(await uiConfirm(`Stop tracking ${name} on this item? The PR itself is untouched.`))
        )
          return;
        try {
          await invoke("remove_workflow_linked_pr", {
            project: item.project,
            slug: item.slug,
            url: pr.url,
          });
          await refreshWorkflows();
          if (root) buildWorkflowView(root, item.project, item.slug);
        } catch (e) {
          uiAlert(`Unlink failed: ${e}`);
        }
      },
    });
  }
  return entries;
}

/// Flip drafts to ready-for-review — the validation step.
///
/// Which drafts is the human's call, and on a multi-repo item it is the whole
/// question: "ready for review" is a statement about one repository's change,
/// so a five-repo item announcing all five at once is a release while flipping
/// one is a step. Only the primary advances the item to `pr-ready` (linked PRs
/// never drive status), and flips are best-effort per repository — one repo's
/// `gh` failure is reported, not allowed to decide the others' outcome.
///
/// `scope` lets a caller that already picked (the per-PR menu) skip the
/// picker; the confirmation still runs, because that is what is being
/// confirmed.
async function wfMarkPrReady(item, root, { scope = null, confirmed = false } = {}) {
  const prs = itemPrs(item.meta);
  const picked = scope || (await pickPrScope(item, "markReady"));
  if (!picked) return;
  const warn =
    item.openAnnotations > 0
      ? ` ${item.openAnnotations} comment${item.openAnnotations > 1 ? "s are" : " is"} still open —`
      : "";
  const what = prScopeSummary(picked, prs);
  if (
    !confirmed &&
    !(await uiConfirm(
      `This is the validation step:${warn} flip ${what} to ready-for-review?`,
      "Mark ready"
    ))
  )
    return;
  const run = async (target) => {
    try {
      const r = await invoke("mark_workflow_pr_ready", {
        project: target.project,
        slug: target.slug,
        prs: picked.urls,
      });
      // The status only moves on the primary, so say when it didn't:
      // otherwise a linked-only flip looks like a stage that failed. Keyed on
      // whether the primary actually flipped, not on the resulting status —
      // an item already at PR READY would otherwise claim it advanced again.
      const primaryUrl = (prs.find((p) => p.primary) || {}).url;
      const moved = !!primaryUrl && r.flipped.includes(primaryUrl);
      flashToast(
        `Ready for review: ${prScopeSummary({ urls: r.flipped }, prs)}` +
          (moved ? "" : ` · item stays at ${wfStatusInfo(item.meta.status).label}`)
      );
      if (r.failed.length)
        uiAlert(`Some drafts could not be flipped:\n${r.failed.join("\n")}`);
      await refreshWorkflows();
      if (root) buildWorkflowView(root, target.project, target.slug);
    } catch (e) {
      // PR-identity gaps recover in place: paste the URL, retry. The retry
      // re-picks — recovery re-attached the PR, so the failed URL is no
      // longer one the item tracks.
      if (await wfPrRecovery(target, e, (fresh) => wfMarkPrReady(fresh, root, { confirmed: true })))
        return;
      uiAlert(wfGhHint(e) || `Mark ready failed: ${e}`);
    }
  };
  await run(item);
}

/// Open the item's PRs — whichever of them you pick.
///
/// Opening all of a multi-repo item's PRs is one legitimate intent (reviewing
/// three repos' halves of one change) and opening exactly one is another;
/// this used to only do the first, so getting to a single PR meant closing
/// two tabs. The first link takes a split pane; the rest land as background
/// tabs — one split per PR would shred the layout into slivers. Already-open
/// PRs are left where they are, not duplicated (background mode never
/// dedupes: for its other caller, in-page window.open, a fresh tab is the
/// correct browser semantics). Falls back to the system browser when the
/// embedded panel is unavailable.
async function openWorkflowPr(item) {
  const sel = await pickPrScope(item, "open");
  if (!sel) return;
  openLinks(
    sel.urls,
    sel.urls.length > 1 ? `${sel.urls.length} pull requests for this item` : sel.urls[0]
  );
}

/// Label for the open-PR action: says how many PRs the item has, and — by the
/// ellipsis, the convention the rest of the bar uses — that the click asks
/// which of them rather than opening all.
function wfOpenPrLabel(item) {
  const prs = itemPrs(item.meta);
  return prs.length > 1 ? `Open PRs (${prs.length})${prScopeSuffix(prs, "open")}` : "Open PR";
}

/// Launches whose status line is on screen, keyed the way the backend keys its
/// `launch-stage` events: `<project>/<slug>` for an agent launch, the session
/// name for a worktree session. A set rather than one value so two launches at
/// once don't take each other's line down on the way out.
const wfLaunching = new Set();

/// The line for one launch step. Pure, and the only place the set-up is put
/// into words — the backend sends the step and its data, never the sentence.
function launchStageLine(p) {
  const b = p.branch ? `“${p.branch}”` : "";
  switch (p.stage) {
    case "read":
      return "Reading the item…";
    case "branch":
      return `Checking that the branch ${b} is free…`;
    case "worktree":
      // Says why it is about to sit there: this is the 44-second step, and a
      // percentage with no explanation reads as a stall rather than a copy.
      return `Creating the worktree ${b} — a first launch checks out the whole repo`;
    case "checkout":
      return `Checking out the repository — ${p.percent}% (${p.files}/${p.total} files)`;
    case "measure":
      return "Measuring the change to size the review…";
    case "record":
      return "Recording the launch…";
    case "spawn":
      return "Starting the agent session…";
    default:
      return "Setting up…";
  }
}

listen("launch-stage", (event) => {
  const p = event.payload;
  // Only a launch one of the callers below is watching gets to repaint the
  // line — a worktree session created elsewhere reports under its own key.
  if (!wfLaunching.has(p.key)) return;
  showProgress(launchStageLine(p));
}).catch((e) => console.error("launch-stage listen failed:", e));

/// Agent-CLI availability, fetched per launch: a binary installed or removed
/// since boot must show up in the very next picker.
async function wfAgentSettings() {
  try {
    return await invoke("get_agent_settings");
  } catch (_) {
    return {};
  }
}

/// The agent a start runs on. Asks only under the `ask` setting (the item's,
/// else the global one) — every agent listed, one whose binary does not
/// resolve greyed with the reason; otherwise the fixed setting, unasked.
/// Resolves to the agent, or null when cancelled.
async function pickWfAgent(item, job) {
  const settings = await wfAgentSettings();
  if (!wfAgentAsks(item.meta.agentSetting, settings)) {
    return wfFixedAgent(item.meta.agentSetting, settings);
  }
  const def = wfAgentDefault(item.meta.agent, settings);
  return uiChoice({
    message: `Run ${wfSessionName(item, job)} on which agent?`,
    detail: "A relaunch or an auto-applied round stays on the agent picked here.",
    choices: wfAgentChoices(settings).map((c) => ({
      label: c.available ? c.label : `${c.label} (not installed)`,
      value: c.value,
      primary: c.value === def,
      disabled: !c.available,
      title: c.reason,
    })),
  });
}

/// The change-request composer's agent row: a <select> whose unavailable
/// agents are disabled options carrying the reason. Availability arrives
/// async; a pick made before it lands is kept unless that agent turned out to
/// be unavailable. Hidden unless the agent setting is `ask`, the select then
/// holding the fixed agent.
function wfAgentSelect(item) {
  const sel = document.createElement("select");
  sel.className = "wf-agent-select";
  sel.title = "Which agent CLI this round runs on";
  let touched = false;
  sel.addEventListener("change", () => (touched = true));
  const fill = (settings) => {
    const keep = touched ? sel.value : null;
    sel.replaceChildren();
    const choices = wfAgentChoices(settings);
    for (const c of choices) {
      const o = document.createElement("option");
      o.value = c.value;
      o.textContent = c.available ? c.label : `${c.label} (not installed)`;
      o.disabled = !c.available;
      o.title = c.reason;
      sel.appendChild(o);
    }
    const asks = wfAgentAsks(item.meta.agentSetting, settings);
    sel.hidden = !asks;
    const keepOk = keep && choices.some((c) => c.value === keep && c.available);
    sel.value = !asks
      ? wfFixedAgent(item.meta.agentSetting, settings)
      : keepOk
        ? keep
        : wfAgentDefault(item.meta.agent, settings);
  };
  // Until the settings land, a composer is built as though it asks.
  fill({ workflowAgent: "ask" });
  wfAgentSettings().then(fill);
  return sel;
}

/// The review composer's agent question: a radio group shaped like the
/// round's other dimensions, so it is asked on the same screen and not
/// missed as a dropdown below the fold. Same rules as `wfAgentSelect` —
/// hidden unless the agent setting is `ask`, `value()` then the fixed agent.
function wfAgentGroup(item) {
  const fs = document.createElement("fieldset");
  fs.className = "wf-review-group";
  const lg = document.createElement("legend");
  lg.textContent = "Which agent runs it?";
  fs.appendChild(lg);
  let touched = false;
  let fixed = null;
  fs.addEventListener("change", () => (touched = true));
  const checked = () => {
    const el = fs.querySelector("input:checked");
    return el ? el.value : null;
  };
  const fill = (settings) => {
    const keep = touched ? checked() : null;
    for (const row of fs.querySelectorAll(".wf-review-opt")) row.remove();
    const asks = wfAgentAsks(item.meta.agentSetting, settings);
    fs.hidden = !asks;
    fixed = asks ? null : wfFixedAgent(item.meta.agentSetting, settings);
    const choices = wfAgentChoices(settings);
    const keepOk = keep && choices.some((c) => c.value === keep && c.available);
    const def = keepOk ? keep : wfAgentDefault(item.meta.agent, settings);
    for (const c of choices) {
      const row = document.createElement("label");
      row.className = "wf-review-opt";
      const input = document.createElement("input");
      input.type = "radio";
      input.name = "wf-review-agent";
      input.value = c.value;
      input.disabled = !c.available;
      input.checked = c.value === def;
      const text = document.createElement("span");
      text.className = "wf-review-opt-text";
      const label = document.createElement("span");
      label.className = "wf-review-opt-label";
      label.textContent = c.available ? c.label : `${c.label} (not installed)`;
      const detail = document.createElement("span");
      detail.className = "wf-review-opt-detail";
      detail.textContent = !c.available
        ? c.reason
        : { claude: "Claude Code (claude)", omp: "oh-my-pi (omp)", hermes: "Hermes Agent (hermes)" }[c.value] +
          (c.value === item.meta.agent ? " · this item's last agent" : "");
      text.append(label, detail);
      row.append(input, text);
      fs.appendChild(row);
    }
  };
  // Until the settings land, the group is built as though it asks.
  fill({ workflowAgent: "ask" });
  wfAgentSettings().then(fill);
  return { fs, value: () => fixed || checked() || wfAgentDefault(item.meta.agent, {}) };
}

/// Launch (or relaunch) the workflow agent for a phase and open its session
/// tab split next to the workflow tab. `opts` carries the composer's launch
/// choices: `interactive` (tri-state; null = the skill asks in-session) and
/// `skill` (executor override; null = clash-workflow).
///
/// The status line is not decoration. A launch is a sequence of set-up steps
/// — read the item, claim the branch, check out a worktree (28k files and the
/// better part of a minute on a large repo), record the launch, spawn — and
/// the only sign of any of it used to be a disabled button, read, reasonably,
/// as "loading forever, the agent never started". So every step announces
/// itself from the first frame, and the backend refuses a second launch of the
/// same item while this one runs (`already-launching:`), because clicking
/// again is exactly what a silent minute invites and two agents on one item is
/// the one thing the phase split forbids.
async function launchWfAgent(item, phase, root, branch = null, opts = {}) {
  // `home`: the workspace the session belongs to — where the click happened,
  // read before anything awaits; automatic launches pass the item's.
  opts = { ...opts, home: opts.home || ws() };
  // `agent`: undefined asks; null keeps the item's (relaunch, auto-apply).
  if (opts.agent === undefined) {
    const agent = await pickWfAgent(item, phase);
    if (agent === null) return;
    opts = { ...opts, agent };
  }
  const key = `${item.project}/${item.slug}`;
  wfLaunching.add(key);
  // Immediate: the backend's first step lands a round-trip later, and the
  // acknowledgement of the click must not wait on it.
  showProgress(`Setting up ${wfSessionName(item, phase)}…`);
  try {
    const sid = await invoke("start_workflow_agent", {
      project: item.project,
      slug: item.slug,
      phase,
      branch,
      skill: opts.skill || null,
      interactive: opts.interactive ?? null,
      agent: opts.agent,
      // A multi-wave item's round: the waves picked for it. Null keeps the
      // current scope (a change round, a relaunch).
      waves: opts.waves || null,
      cols: 120,
      rows: 40,
    });
    showProgress(`Opening ${wfSessionName(item, phase)}…`);
    await refreshSessions();
    await openSession(sid, wfSessionName(item, phase), { home: opts.home });
    await refreshWorkflows();
    if (root) buildWorkflowView(root, item.project, item.slug);
  } catch (e) {
    // The launch is over on every branch below, so its status line goes now —
    // before the branch-name prompt appears over the top of a line claiming a
    // checkout is still running.
    wfLaunching.delete(key);
    if (!wfLaunching.size) hideProgress();
    // The default branch name (the slug) already exists in the repo — ask
    // what to call this workflow's branch and retry with it.
    const msg = String(e);
    if (msg.startsWith("branch-exists:")) {
      const taken = msg.slice("branch-exists:".length);
      const next = await uiPrompt(
        `Branch "${taken}" already exists in this repo — branch name for this workflow:`,
        `${taken}-2`
      );
      if (next === null) return;
      const name = next.trim();
      if (!name) return;
      // `await`, not a bare `return` of the promise: the retry uses the same
      // key, and a returned-but-unawaited promise lets this function's
      // `finally` run *after* the retry has already registered that key —
      // deleting it out from under a launch that then reports no progress at
      // all. Awaiting puts the cleanup after the retry's own.
      return await launchWfAgent(item, phase, root, name, opts);
    }
    // Nothing failed — the click landed on an item already starting one.
    if (msg.includes("already-launching:")) {
      flashToast("This item's agent is already starting…");
      return;
    }
    uiAlert(`Agent launch failed: ${e}`);
  } finally {
    wfLaunching.delete(key);
    if (!wfLaunching.size) hideProgress();
  }
}

/// Launch one agent review round via the composer. The *target* is not asked —
/// it follows from the item's status (plan at plan-review, code everywhere
/// else), because the other choice has nothing to read.
///
/// Rounds are unbounded by design: the reviewer returns the item to the status
/// it started in, so this same button is available again the moment it finishes.
async function launchWfReview(item, root, opts = {}) {
  // A plan-vs-changes round is read beside the two explanations, so the ones
  // describing an older iteration are offered for a refresh in the same
  // dialog — pre-ticked, since three documents that disagree about which
  // change they describe are worse than one.
  const refresh =
    opts.target === "drift" ? staleExplanations(item, (t) => canExplain(item, t)) : [];
  const picked = await wfComposeReviewRound(item, { ...opts, refresh });
  if (!picked) return;
  // A one-pass check run (plus any explanation refresh ticked alongside), so
  // a standalone round resumes and applies exactly like a batch of them.
  const ctx = wfChecksCtx(item);
  // A code review that ends in a verdict is passSpec("review", { publish:
  // "verdict" }) — the catalogue turns it into the verdict round.
  const id = opts.target === "drift" ? "drift" : "review";
  const passes = [
    passSpec(id, { depth: picked.depth, publish: picked.publish, prUrls: picked.prUrls }, ctx),
    ...(picked.refresh || []).map((t) => passSpec(t, {}, ctx)),
  ];
  await wfStartRun(item, passes, {
    interactive: picked.interactive,
    autoApply: picked.autoApply,
    agent: picked.agent,
  });
}

/// Open the code-review composer with "post a verdict" picked, scoped to the
/// PRs a caller already chose (a PR chip's menu). The composer still shows
/// every other way the round can end: a verdict is an outcome of the code
/// review, not a reviewer of its own.
async function launchWfSelfReview(item, root, { scope = null } = {}) {
  await launchWfReview(item, root, { target: "self-review", prUrls: scope ? scope.urls : null });
}

/// The PRs a verdict round posts on: the composer's ticked PR rows when it
/// has any (kept to the PRs a verdict can be posted on), else the scope
/// rule's default — every open PR of the item.
function wfVerdictUrls(item, ticked) {
  const open = new Set(prActionCandidates(itemPrs(item.meta), "selfReview").map((p) => p.url));
  const picked = (ticked || []).filter((u) => open.has(u));
  return picked.length ? picked : wfDefaultPrUrls(item, "selfReview");
}

/// Whether a code review may end in a verdict: a reviewable stage with a
/// built change (nothing exists at draft or plan-review) and an open PR to
/// post on.
function wfCanSelfReview(item) {
  if (!wfCanReview(item)) return false;
  if (["draft", "plan-review"].includes(item.meta.status)) return false;
  return prActionCandidates(itemPrs(item.meta), "selfReview").length > 0;
}

/// Launch a respond round: the agent reads the PR's review comments, fixes
/// the trivial ones with commits, replies on each thread, and mirrors the
/// rest into the item's comment queue. Its own action, not a publish mode
/// buried two dialogs deep — answering reviewers is a different job from
/// producing a fresh review, and a job you can't see is a job you don't have.
/// A multi-repo item picks which PRs the round serves — one, several, or all
/// of them: the reviewers of one change are spread across its repositories,
/// and one round answering all of them is one pass, not several. The picks
/// ride the kickoff (`PR: <url>[, <url>]`) and `meta.review.prUrls`.
async function launchWfReviewRespond(item, root, { scope = null } = {}) {
  const prs = itemPrs(item.meta);
  const sel = scope || (await pickPrScope(item, "respond"));
  if (!sel || !sel.urls.length) return;
  const picked = prs.filter((p) => sel.urls.includes(p.url));
  // What the confirmation is about: one PR by name, several by count — and
  // the thread total across exactly the PRs picked, not across the item, so
  // the number the human agrees to is the number the round will work on.
  const prName =
    picked.length > 1
      ? `${picked.length} pull requests`
      : picked[0].primary && picked[0].number
        ? `#${picked[0].number}`
        : prChipLabel(picked[0]);
  const known = picked.filter((p) => p.unanswered != null);
  const count = known.length ? known.reduce((n, p) => n + p.unanswered, 0) : null;
  if (!(await uiConfirm(answerCommentsConfirm(prName, count), "Launch"))) return;
  await wfStartRun(item, [passSpec("respond", { prUrls: sel.urls }, wfChecksCtx(item))]);
}

/// Mirror of the backend's `workflow_session_name`: the item title (shortened,
/// `wf-<slug>` when empty) followed by the job — or the bare job when the
/// item's Settings tab turned the prefix off. Used for the tab title in the
/// instant before the registry name lands on the next session refresh.
function wfSessionName(item, job) {
  if (item.meta.bareSessionNames) return job;
  const t = (item.meta.title || "").trim();
  const prefix = t ? (t.length > 28 ? `${t.slice(0, 27)}…` : t) : `wf-${item.slug}`;
  return `${prefix} · ${job}`;
}

/// Mirrors `application::workflow::review_job` — the tab title for the instant
/// before the registry name lands, so a spelling of its own shows up as a
/// flicker of a word nothing else says.
function wfRoundJob(target, publish) {
  if (target === "explain-diff") return "explain changes";
  if (target === "explain-plan") return "explain plan";
  if (target === "drift") return "plan vs changes";
  if (target === "self-review") return "PR verdict";
  return publish === "respond-pr-comments" ? "answer PR comments" : "review";
}

/// Recovery for PR-identity errors (`no-pr:` / `pr-number-unknown:` from the
/// backend): instead of a dead-end alert, ask for the missing piece — the PR
/// URL — attach it, and retry the original action once. The user keeps
/// working; the underlying data gap can be fixed in parallel. Returns true
/// when the error was handled (recovered, retried, or the user declined).
async function wfPrRecovery(item, err, retry) {
  const msg = String(err);
  const noPr = msg.startsWith("no-pr:");
  if (!noPr && !msg.startsWith("pr-number-unknown:")) return false;
  const url = await uiPrompt(
    noPr
      ? "This item has no PR recorded — paste the PR URL to attach it and continue:"
      : "clash can't tell the PR number from what's recorded — paste the PR URL to re-attach it and continue:"
  );
  if (!url || !url.trim()) return true; // declined: handled, nothing to retry
  try {
    await invoke("attach_workflow_pr", {
      project: item.project,
      slug: item.slug,
      url: url.trim(),
    });
    await refreshWorkflows();
  } catch (e) {
    uiAlert(`Attach failed: ${e}`);
    return true;
  }
  if (retry) await retry(wfItem(item.project, item.slug) || item);
  return true;
}

/// The item's worktree folder is gone (`worktree-missing:` — deleted outside
/// git): offer to check a branch out at the same path again, then retry. True
/// when handled.
async function wfWorktreeRecovery(item, err, retry) {
  const msg = String(err);
  if (!msg.startsWith("worktree-missing:")) return false;
  const path = msg.slice("worktree-missing:".length).trim();
  const { project, slug } = item;
  let choices = [];
  try {
    choices = await invoke("workflow_worktree_restore_choices", { project, slug });
  } catch (e) {
    uiAlert(`This item's worktree is gone (${path}), and clash could not list its branches: ${e}`);
    return true;
  }
  let branch = await uiListChoice({
    message:
      `This item's worktree folder is gone: ${path}. Pick the branch to check out there again. ` +
      "Commits live on the branches; only uncommitted changes in the deleted folder are lost.",
    items: [
      ...choices.map((c) => ({ label: c.branch, detail: c.why, value: c.branch })),
      { label: "Another branch…", value: "" },
    ],
  });
  if (branch === null) return true;
  if (!branch) {
    branch = ((await uiPrompt("Branch to check out in the item's worktree:")) || "").trim();
    if (!branch) return true;
  }
  const key = `${project}/${slug}`;
  wfLaunching.add(key);
  showProgress(`Recreating the worktree on “${branch}”…`);
  try {
    await invoke("restore_workflow_worktree", { project, slug, branch });
  } catch (e) {
    uiAlert(`Recreating the worktree failed: ${e}`);
    return true;
  } finally {
    wfLaunching.delete(key);
    if (!wfLaunching.size) hideProgress();
  }
  flashToast(`Worktree recreated on “${branch}”`);
  await refreshWorkflows();
  if (retry) await retry(wfItem(project, slug) || item);
  return true;
}

/// A new PR whose parent layer cannot be told (`stack-unclear:` — stacking is
/// on and several linked PRs could be it): ask which branch it builds on,
/// save that as the item's diff base, and retry. True when handled.
async function wfStackRecovery(item, err, retry) {
  const msg = String(err);
  if (!msg.startsWith("stack-unclear:")) return false;
  const branch = await uiPrompt(
    `PR stacking is on, but ${msg.slice("stack-unclear:".length).trim()}\n\nWhich branch does this item's PR build on? It is saved as the item's diff base (⚙ Settings).`
  );
  if (!branch || !branch.trim()) return true;
  try {
    await invoke("set_workflow_item_settings", { project: item.project, slug: item.slug, base: branch.trim() });
    await refreshWorkflows();
    if (retry) await retry(wfItem(item.project, item.slug) || item);
  } catch (e) {
    uiAlert(wfGhHint(e) || `${e}`);
  }
  return true;
}

/// Launch one explanation round alongside whatever the item is doing, so its
/// session is registered, named and opened like every other round's. Every
/// *judging* round goes through a check run instead (`wfStartRun`).
///
/// `focus` is what the round must settle, in the human's words — the plan
/// explanation's "dive deeper into part 3".
async function spawnWfExplainer(item, root, target, focus, detail = null) {
  const home = ws();
  // Same `agent` rule as `launchWfAgent`.
  const agent = await pickWfAgent(item, "explain");
  if (agent === null) return;
  // Same status line as the executor launch: the spawn alone is long enough
  // that a bare disabled button reads as nothing happening.
  const key = `${item.project}/${item.slug}`;
  wfLaunching.add(key);
  showProgress(`Setting up an explanation for ${item.meta.title || item.slug}…`);
  try {
    const sid = await invoke("start_workflow_review_agent", {
      project: item.project,
      slug: item.slug,
      // A focused explanation digs deeper into what it was pointed at.
      depth: focus ? "deep" : "standard",
      publish: "local",
      interactive: null,
      target,
      prUrls: null,
      autoApply: false,
      focus,
      // null = the `workflows.explain_detail` setting.
      detail,
      agent,
      cols: 120,
      rows: 40,
    });
    showProgress("Opening the explanation session…");
    await refreshSessions();
    await openSession(sid, wfSessionName(item, wfRoundJob(target, "local")), { home });
    await refreshWorkflows();
    if (root) buildWorkflowView(root, item.project, item.slug);
  } catch (e) {
    // Nothing failed — this explanation is already starting.
    if (String(e).includes("already-launching:")) flashToast("This explanation is already starting…");
    else uiAlert(`Explanation launch failed: ${e}`);
  } finally {
    wfLaunching.delete(key);
    if (!wfLaunching.size) hideProgress();
  }
}

/// Open the change-request composer and record what it returns.
///
/// Top level because two surfaces open it: the action bar's ✎ Request changes,
/// and reading a plan explanation that shows the wrong shape — that means the
/// *plan* needs a round, and saying so is the same act as any other change
/// request, through the same composer and the same snapshotting flow.
async function wfRequestChanges(item, root, target = "diff", prefill = "", appliedKeys = null) {
  const home = ws();
  const annotations = target === "plan" ? [] : await wfOpenAnnotations(item);
  const req = await wfComposeChangeRequest({
    item,
    target,
    annotations,
    prefill,
    onJump: (annId) => wfJumpToAnnotation(root, item.project, item.slug, annId),
  });
  if (!req) return;
  const record = async () => {
    await invoke("workflow_request_changes", {
      project: item.project,
      slug: item.slug,
      note: req.note || null,
      park: req.park.length ? req.park : null,
      // A check run's rounds, when the note was composed from them: stamping
      // them is what closes the run as applied.
      appliedKeys,
    });
    req.clearDraft();
    await refreshWorkflows();
    if (req.launch) {
      const fresh = wfItem(item.project, item.slug) || item;
      // The phase follows the stage the changes were requested at, never the
      // note's wording: only at plan-review is the plan the artifact.
      await launchWfAgent(
        fresh,
        changeRoundPhase(item.meta.status),
        root,
        null,
        { ...req.launch, home }
      );
    } else {
      buildWorkflowView(root, item.project, item.slug);
    }
  };
  const failed = (e) => uiAlert(`Request changes failed: ${e}`);
  try {
    await record();
  } catch (e) {
    if (!(await wfWorktreeRecovery(item, e, () => record().catch(failed)))) failed(e);
  }
}

/// The note that applies one review round, composed from the round's own
/// findings. Reads `agent-review.md` because the summary carries the verdict,
/// not the findings — those are the work.
async function wfApplyReviewNoteFor(item, round, target) {
  let md = "";
  try {
    md = await invoke("get_workflow_doc", {
      project: item.project,
      slug: item.slug,
      doc: "agent-review.md",
    });
  } catch (e) {
    console.error("get_workflow_doc(agent-review.md) failed:", e);
  }
  // Always the latest section: the round being applied is the pending one, and
  // "the latest" needs no number — which is what keeps this correct now that
  // numbers restart per phase.
  return applyReviewNote(round, latestAgentRoundFindings(md), target);
}

/// Record a change round with `note` and launch the executor on it. The one
/// mechanism behind both ways of applying a review — the button and the
/// pre-authorized hand-back — so neither can drift into skipping the snapshot
/// that versions the plan.
async function wfRecordAndRevise(item, root, note, agent = undefined, appliedKeys = null, home = ws()) {
  // Asked before anything is recorded: cancelling must not leave a round
  // queued that nobody launched.
  if (agent === undefined) {
    agent = await pickWfAgent(item, changeRoundPhase(item.meta.status));
    if (agent === null) return;
  }
  await invoke("workflow_request_changes", {
    project: item.project,
    slug: item.slug,
    note,
    park: null,
    appliedKeys,
  });
  await refreshWorkflows();
  const fresh = wfItem(item.project, item.slug) || item;
  // Same rule as the composer's launch-now: the round applies the artifact of
  // the stage it was requested at. `item` is the pre-request item, so its
  // status is that stage — `fresh` is already `changes-requested`.
  await launchWfAgent(fresh, changeRoundPhase(item.meta.status), root, null, {
    interactive: interactiveParam(item.meta.interactionDefault),
    agent,
    home,
  });
}

// ── Check runs (the driver) ─────────────────────────────────────────────
//
// A run's state is `run.json`; what happens next is recomputed from it by the
// backend's `workflow_run_step`, which also launches the passes. This half
// opens the sessions it launched, does the combined apply (its note is
// composed here, like every apply's) and answers the recoveries that need a
// human. It is called after every hand-back, at boot and on every workflow
// refresh, so a run resumes wherever clash stopped. The in-memory sets below
// only stop this process from doubling a call; the run's own states (and the
// backend's per-item lock) are what make a crash recoverable.

const wfDriving = new Set();
const wfApplying = new Set();
// Failed passes whose PR recovery was already offered, so a refresh does not
// ask again: `<item>#<run>#<pass>#<attempt>`.
const wfRunAsked = new Set();

/// The bar's own gates, as the check catalogue reads them.
function wfChecksCtx(item) {
  const prs = itemPrs(item.meta);
  const known = prs.filter((p) => p.unanswered != null);
  const planned = wfHasPlanPhase(item) && !!item.hasPlan;
  return {
    status: item.meta.status,
    canReview: wfCanReview(item),
    reviewTarget: wfReviewTarget(item),
    hasPlan: planned,
    canExplainPlan:
      planned && canExplain(item, "explain-plan") && !runningExplainer(item, "explain-plan"),
    canExplainDiff: canExplain(item, "explain-diff") && !runningExplainer(item, "explain-diff"),
    hasPrs: prs.length > 0,
    canSelfReview: wfCanSelfReview(item),
    // Null until some PR's count was fetched: unfetched is not zero.
    unanswered: known.length ? known.reduce((n, p) => n + p.unanswered, 0) : null,
  };
}

/// Explanations describing an older iteration than the item's.
function wfStaleExplanations(item) {
  return staleExplanations(item, (t) => canExplain(item, t));
}

/// Start a check run of `passes` (backend `PassSpec`s). `agent` undefined
/// asks, like every launch; null keeps the item's.
async function wfStartRun(
  item,
  passes,
  { interactive = null, autoApply = false, agent, by = "human", home = ws() } = {}
) {
  if (agent === undefined) {
    agent = await pickWfAgent(item, "review");
    if (agent === null) return null;
  }
  const key = wfKey(item.project, item.slug);
  wfLaunching.add(key);
  const n = passes.length;
  showProgress(`Starting ${n === 1 ? "a check" : `${n} checks`} on ${item.meta.title || item.slug}…`);
  let r = null;
  try {
    r = await invoke("workflow_run_start", {
      project: item.project,
      slug: item.slug,
      passes,
      interactive,
      autoApply,
      agent: agent || null,
      by,
      cols: 120,
      rows: 40,
    });
  } catch (e) {
    if (String(e).includes("already-launching:")) flashToast("Checks for this item are already starting…");
    else uiAlert(`Could not start the checks: ${e}`);
  } finally {
    wfLaunching.delete(key);
    if (!wfLaunching.size) hideProgress();
  }
  if (r) await wfAfterRunStep(item.project, item.slug, r, home);
  return r;
}

/// Advance the item's run, if it has one.
async function wfDriveRun(project, slug) {
  const key = wfKey(project, slug);
  if (wfDriving.has(key)) return;
  wfDriving.add(key);
  let r = null;
  try {
    r = await invoke("workflow_run_step", { project, slug, cols: 120, rows: 40 });
  } catch (e) {
    console.error("workflow_run_step failed:", e);
  } finally {
    wfDriving.delete(key);
  }
  if (r) await wfAfterRunStep(project, slug, r);
}

/// Every open run, once the current call stack is done: a workflow refresh
/// is the cue, and driving from inside it would refresh inside a refresh.
let wfDrivesQueued = false;
function wfScheduleRunDrives() {
  if (wfDrivesQueued) return;
  wfDrivesQueued = true;
  setTimeout(() => {
    wfDrivesQueued = false;
    for (const it of state.workflows) if (it.run) wfDriveRun(it.project, it.slug);
  }, 0);
}

/// Stop, skip, retry or dismiss — `control` is `{ op, pass? }`.
async function wfRunControl(item, batchId, control) {
  const home = ws();
  try {
    const r = await invoke("workflow_run_control", {
      project: item.project,
      slug: item.slug,
      batch: batchId,
      control,
      cols: 120,
      rows: 40,
    });
    await wfAfterRunStep(item.project, item.slug, r, home);
  } catch (e) {
    uiAlert(`The check run could not be updated: ${e}`);
  }
}

/// `home`: where its sessions open — the click's workspace, else the item's.
async function wfAfterRunStep(project, slug, r, home = null) {
  if (!r || r.busy) return;
  home = home || wfHomeWs(project, slug);
  const launched = r.launched || [];
  if (launched.length) {
    await refreshSessions();
    const item = wfItem(project, slug) || { slug, meta: {} };
    for (const l of launched)
      await openSession(l.sessionId, wfSessionName(item, wfRoundJob(l.target, l.publish)), { home });
  }
  if (r.changed || launched.length) {
    await refreshWorkflows();
    wfRebuildItemTab(project, slug);
  }
  await wfRunRecover(project, slug, r.run && r.run.batch);
  if (r.action === "apply" && r.run && r.run.batch) await wfApplyRun(project, slug, r.run.batch);
}

function wfRebuildItemTab(project, slug) {
  const el = state.open.get(`view:workflow:${wfKey(project, slug)}`)?.el;
  if (el) buildWorkflowView(el, project, slug);
}

/// A pass that failed for want of a PR: ask for it and retry, once per
/// attempt. Any other failure is shown in the strip with Retry / Skip.
async function wfRunRecover(project, slug, batch) {
  if (!batch) return;
  for (const [i, p] of batch.passes.entries()) {
    if (p.state !== "failed" || !/^(no-pr|pr-number-unknown):/.test(p.error || "")) continue;
    const ask = `${wfKey(project, slug)}#${batch.id}#${i}#${p.attempts || 0}`;
    if (wfRunAsked.has(ask)) continue;
    wfRunAsked.add(ask);
    const item = wfItem(project, slug);
    if (!item) return;
    // Never a dead end: attach the PR and retry, keep the findings local, or
    // walk away. Only a review that chose to post comments has a local form —
    // a verdict and a reply to a thread *are* the post.
    const local = passIdOf(p) === "review" && p.publish === "pr-comments";
    const how = await uiChoice({
      message: `${passLabel(passIdOf(p), wfChecksCtx(item))} needs a pull request, and this item has none recorded.`,
      detail: local
        ? "Attach the PR to continue as planned, or keep this round's findings local."
        : "Attach the PR to continue — this check exists to talk to it.",
      choices: [
        { label: "Attach PR by URL…", value: "attach", primary: true },
        ...(local ? [{ label: "Run it locally instead", value: "local" }] : []),
      ],
    });
    if (how === "attach") {
      await wfPrRecovery(item, p.error, (fresh) => wfRunControl(fresh, batch.id, { op: "retry", pass: i }));
    } else if (how === "local") {
      await wfRunControl(item, batch.id, { op: "local", pass: i });
    }
  }
}

/// Apply a run's findings as one change round. `human` asks which agent and
/// offers to edit the note first; the pre-authorized path asks nothing.
async function wfApplyRun(project, slug, batch, { human = false } = {}) {
  const home = human ? ws() : wfHomeWs(project, slug);
  const key = wfKey(project, slug);
  if (wfApplying.has(key)) return;
  const item = wfItem(project, slug);
  if (!item || !batch.apply || !(batch.apply.keys || []).length) return;
  wfApplying.add(key);
  let claimed = false;
  try {
    let md = "";
    try {
      md = await invoke("get_workflow_doc", { project, slug, doc: "agent-review.md" });
    } catch (e) {
      console.error("get_workflow_doc(agent-review.md) failed:", e);
    }
    const root = state.open.get(`view:workflow:${key}`)?.el || null;
    const target = item.meta.status === "plan-review" ? "plan" : "diff";
    let agent = batch.agent || null;
    if (human) {
      const n = batch.apply.keys.length;
      const pick = await uiChoice({
        message: `Apply ${n === 1 ? "this check's findings" : `the findings of ${n} checks`}?`,
        detail:
          `They become iteration ${(item.meta.iteration || 0) + 1}'s instructions — one change round, ` +
          `${target === "plan" ? "the plan is versioned first" : "the diff is frozen first"} — and an agent applies them (spends tokens).`,
        choices: [
          { label: "Apply now", value: "go", primary: true },
          { label: "Edit the note first…", value: "edit" },
        ],
      });
      if (!pick) return;
      if (pick === "edit") {
        // The composer records it; stamping the keys closes the run as applied.
        await wfRequestChanges(item, root, target, combinedApplyNote(md, batch.apply.keys), batch.apply.keys);
        return;
      }
      agent = await pickWfAgent(item, changeRoundPhase(item.meta.status));
      if (agent === null) return;
    }
    const keys = await invoke("workflow_run_begin_apply", { project, slug, batch: batch.id });
    claimed = true;
    flashToast(
      `${item.meta.title || slug}: applying ${keys.length === 1 ? "the check's findings" : `${keys.length} checks' findings`} — ${
        target === "plan" ? "revising the plan" : "starting a fix round"
      }`
    );
    await wfRecordAndRevise(item, root, combinedApplyNote(md, keys), agent, keys, home);
  } catch (e) {
    if (claimed) {
      await invoke("workflow_run_abort_apply", { project, slug, batch: batch.id, error: String(e) }).catch(
        () => {}
      );
    }
    uiAlert(`Applying the findings failed: ${e}`);
  } finally {
    wfApplying.delete(key);
  }
  await wfDriveRun(project, slug);
}

// Autopilot's per-item budget, kept in run.json so a restart cannot reset it:
// runs it started since a human last pressed a button on that item. Bounded
// because a reviewer that keeps answering "apply" would otherwise loop
// review → fix → review with nobody watching.
const WF_AUTOPILOT_BUDGET = 3;

/// After an agent hands an item back: advance its run, then — under
/// `workflows.assist = autopilot` — start the recommended checks.
async function wfAfterHandBack(project, slug) {
  await wfDriveRun(project, slug);
  await wfAutopilot(project, slug);
}

/// Start the recommended checks without a click: the ticked ones that post
/// nothing, as a run pre-authorized to apply what its rounds say is worth
/// applying. Approvals, PR flips, change requests and anything posted on
/// GitHub always wait for a person.
async function wfAutopilot(project, slug) {
  if (state.wfAssist !== "autopilot") return;
  await refreshWorkflows();
  const item = wfItem(project, slug);
  // A run in flight drives itself.
  if (!item || item.run) return;
  const root = state.open.get(`view:workflow:${wfKey(project, slug)}`)?.el || null;
  // The bar decides what is offered; rendering it off-screen reuses every
  // gate instead of restating them here.
  const step = renderWfActions(document.createElement("div"), root, item);
  if (!step || step.kind !== "check") return;
  const picks = autopilotSelection(recommendedSelection(step, wfStaleExplanations(item)));
  if (!picks.length) return;
  const name = item.meta.title || slug;
  if ((item.autopilotSteps || 0) >= WF_AUTOPILOT_BUDGET) {
    flashToast(`${name}: autopilot paused after ${item.autopilotSteps} runs — your call. Suggested: ${step.reason}`);
    return;
  }
  const ctx = wfChecksCtx(item);
  flashToast(`${name}: autopilot — ${picks.map((p) => passLabel(p.id, ctx).toLowerCase()).join(" + ")}`);
  await wfStartRun(item, picks.map((p) => passSpec(p.id, p.params, ctx)), {
    interactive: false,
    autoApply: true,
    agent: null,
    by: "autopilot",
    // Nobody clicked: the item's own workspace, not whichever is on screen.
    home: wfHomeWs(item.project, item.slug),
  });
}

/// Launch one explanation on its own, alongside whatever the item is doing.
/// Never a check run: an explainer parks nothing and applies nothing, and
/// `explainers.json` already records it, so there is nothing to resume.
async function wfLaunchExplain(item, root, target) {
  const plan = target === "explain-plan";
  // How much of the tree to write up front — the cost knob. The setting's
  // value comes first; every part it leaves closed is a click away later.
  const setting = (await wfAgentSettings()).explainDetail || "critical";
  const detail = await uiListChoice({
    message: "How much should this explanation open up front?",
    items: explainDetailChoices(setting),
  });
  if (detail === null) return;
  // A focus is optional and per-run: "concentrate on the migration step"
  // beats re-reading a document that answered everything but that.
  const focus = await uiPrompt(
    `Spend tokens: an agent reads ${
      plan ? "plan.md and the code it will land in" : "the diff and the surrounding code"
    } and writes two documents — a written explanation with diagrams, and a ` +
      "graphical HTML overview (boxes, arrows, the repos and features it touches). " +
      "It runs alongside whatever else this item is doing — nothing is parked or blocked.\n\n" +
      "Anything specific to concentrate on? (optional)",
    ""
  );
  if (focus === null) return; // cancelled
  await spawnWfExplainer(item, root, target, focus.trim() || null, detail);
}

/// The ▾ menu: every check the stage allows, each launched on its own with
/// its own composer — exactly the standalone round. While a run is in flight
/// only the explanations, which run alongside it.
function wfSoloChecks(item, root, ctx) {
  const launch = {
    review: () => launchWfReview(item, root),
    drift: () => launchWfReview(item, root, { target: "drift" }),
    respond: () => launchWfReviewRespond(item, root),
    "explain-plan": () => wfLaunchExplain(item, root, "explain-plan"),
    "explain-diff": () => wfLaunchExplain(item, root, "explain-diff"),
  };
  const explains = (id) => id === "explain-plan" || id === "explain-diff";
  const again = { "explain-plan": item.planExplain, "explain-diff": item.diffExplain };
  return listedPasses(ctx)
    .filter((id) => !item.run || explains(id))
    .map((id) => ({
      label: `${passLabel(id, ctx)}${explains(id) && wfExplainAny(again[id]) ? " again" : ""}…`,
      hint: passBadge(id),
      action: launch[id],
    }));
}

/// The PRs a pass reads by default — the same rule the scope dialog
/// pre-ticks, so a run started from a chip promises what the dialog would.
function wfDefaultPrUrls(item, action) {
  const model = prScopeModel(itemPrs(item.meta, item.prStack), action);
  if (!model.candidates.length) return [];
  return model.needed ? model.rows.filter((r) => r.checked).map((r) => r.url) : model.only.urls;
}

/// The checklist: every check the stage allows, the recommended ones ticked
/// (never one that posts), each with its own options. Any subset runs as one
/// check run; "only this" runs one row on its own.
async function wfComposeChecks(item, { preselect = null } = {}) {
  const ctx = wfChecksCtx(item);
  // The recommender reads every pass the stage allows; the rows are the
  // listed ones, a verdict riding on the code review's row.
  const ids = listedPasses(ctx).filter(() => ctx.canReview);
  if (!ids.length) return;
  const detailDefault = (await wfAgentSettings()).explainDetail || "critical";
  const step = wfNextStep(item, {
    available: new Set(),
    passes: new Set(availablePasses(ctx)),
    pending: pendingReviewRound(item),
    prs: itemPrs(item.meta),
    hasPlan: ctx.hasPlan,
    agentStatus: wfAgentStatus(item),
  });
  // A recommended verdict is the code review row with "post a verdict"
  // picked — never ticked for you, since it posts.
  const rec = recommendedSelection(step, wfStaleExplanations(item)).map((r) =>
    r.id === "self-review"
      ? { ...r, id: "review", params: { ...r.params, publish: "verdict", depth: r.params.depth || "deep" } }
      : r
  );
  const ticked = new Set((preselect || rec.filter((r) => r.ticked).map((r) => r.id)).map(listedPassOf));
  const reasons = Object.fromEntries(rec.map((r) => [r.id, r.reason]));
  const recParams = Object.fromEntries(rec.map((r) => [r.id, r.params || {}]));
  if (preselect && preselect.includes("self-review"))
    recParams.review = { ...(recParams.review || {}), publish: "verdict" };

  const picked = await new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = document.createElement("div");
    box.className = "dialog-box wf-review wf-checks";
    const msg = document.createElement("p");
    msg.textContent = `Check “${item.meta.title || item.slug}”`;
    const intro = document.createElement("p");
    intro.className = "dialog-detail";
    intro.textContent =
      "Ticked checks run as one check run over this iteration: explanations alongside, the rest one after another over the same code. " +
      "Their findings become one change round. A restart resumes the run where it stopped.";
    box.append(msg, intro);
    const body = document.createElement("div");
    body.className = "wf-review-body";
    box.appendChild(body);

    const rows = [];
    const mkSelect = (options, value) => {
      const sel = document.createElement("select");
      for (const [v, label] of options) {
        const o = document.createElement("option");
        o.value = v;
        o.textContent = label;
        sel.appendChild(o);
      }
      sel.value = value;
      return sel;
    };
    for (const id of ids) {
      const row = document.createElement("div");
      row.className = "wf-check-row";
      const head = document.createElement("label");
      head.className = "wf-review-opt";
      const box2 = document.createElement("input");
      box2.type = "checkbox";
      box2.checked = ticked.has(id);
      const text = document.createElement("span");
      text.className = "wf-review-opt-text";
      const label = document.createElement("span");
      label.className = "wf-review-opt-label";
      label.textContent = passLabel(id, ctx);
      const badge = document.createElement("span");
      badge.className = "wf-check-badge";
      badge.textContent = passBadge(id);
      label.appendChild(badge);
      const detail = document.createElement("span");
      detail.className = "wf-review-opt-detail";
      const prs = itemPrs(item.meta);
      detail.textContent = reasons[id]
        ? `Suggested — ${reasons[id]}`
        : id === "respond"
          ? answerCommentsTitle(ctx.unanswered, prs.length > 1 ? `${prs.length} PRs` : "the PR")
          : passDetail(id, ctx);
      text.append(label, detail);
      head.append(box2, text);
      const only = document.createElement("button");
      only.className = "wf-check-only";
      only.textContent = "Run only this →";
      head.appendChild(only);
      row.appendChild(head);

      const opts = document.createElement("div");
      opts.className = "wf-check-opts";
      const read = {};
      if (id === "review") {
        const depth = mkSelect(
          [
            ["standard", "Standard — one pass, every finding verified"],
            ["deep", "Deep — pass after pass until one finds nothing new"],
          ],
          recParams.review && recParams.review.depth === "deep" ? "deep" : "standard"
        );
        opts.appendChild(depth);
        read.depth = () => depth.value;
        if (wfHasPr(item) && ctx.reviewTarget === "diff") {
          const publish = mkSelect(
            [
              ["local", "Findings stay here"],
              ["pr-comments", "Also post them on the PR"],
              ...(ctx.canSelfReview ? [["verdict", "Post a verdict on the PR — approve or request changes"]] : []),
            ],
            recParams.review && recParams.review.publish === "verdict" && ctx.canSelfReview
              ? "verdict"
              : "local"
          );
          opts.appendChild(publish);
          read.publish = () => publish.value;
          // Which PRs a verdict is posted on — the scope rule's answer, shown
          // and changeable only while the row ends in a verdict.
          let urls = wfDefaultPrUrls(item, "selfReview");
          const line = document.createElement("span");
          line.className = "wf-check-scope";
          const change = document.createElement("button");
          change.textContent = "Change…";
          change.onclick = async () => {
            const sel = await pickPrScope(item, "selfReview", { selected: urls });
            if (sel && sel.urls.length) {
              urls = sel.urls;
              show();
            }
          };
          const show = () => {
            const on = publish.value === "verdict";
            line.hidden = !on;
            change.hidden = !on || itemPrs(item.meta).length < 2;
            line.textContent = `PRs: ${prScopeSummary({ urls, all: false }, itemPrs(item.meta))}`;
          };
          publish.addEventListener("change", show);
          show();
          opts.append(line, change);
          read.prUrls = () => (publish.value === "verdict" ? urls : []);
        }
      } else if (id === "explain-plan" || id === "explain-diff") {
        const detail = mkSelect(
          explainDetailChoices(detailDefault).map((c) => [c.value, `${c.label} — ${c.detail}`]),
          detailDefault
        );
        opts.appendChild(detail);
        read.detail = () => detail.value;
        const focus = document.createElement("input");
        focus.type = "text";
        focus.placeholder = "Anything to concentrate on? (optional)";
        opts.appendChild(focus);
        read.focus = () => focus.value;
      } else if (id === "respond") {
        const action = "respond";
        let urls = wfDefaultPrUrls(item, action);
        const line = document.createElement("span");
        line.className = "wf-check-scope";
        const show = () => (line.textContent = `PRs: ${prScopeSummary({ urls, all: false }, itemPrs(item.meta))}`);
        show();
        opts.appendChild(line);
        if (itemPrs(item.meta).length > 1) {
          const change = document.createElement("button");
          change.textContent = "Change…";
          change.onclick = async () => {
            const sel = await pickPrScope(item, action, { selected: urls });
            if (sel && sel.urls.length) {
              urls = sel.urls;
              show();
            }
          };
          opts.appendChild(change);
        }
        read.prUrls = () => urls;
      }
      if (opts.childNodes.length) row.appendChild(opts);
      const sync = () => {
        opts.hidden = !box2.checked;
        row.classList.toggle("on", box2.checked);
      };
      box2.addEventListener("change", () => {
        sync();
        syncRun();
      });
      sync();
      body.appendChild(row);
      const spec = () =>
        passSpec(
          id,
          Object.fromEntries(Object.entries(read).map(([k, f]) => [k, f()])),
          ctx
        );
      rows.push({ id, box: box2, spec });
      only.onclick = (e) => {
        e.preventDefault();
        submit([rows.find((r) => r.id === id)]);
      };
    }

    const agentGroup = wfAgentGroup(item);
    body.appendChild(agentGroup.fs);
    const how = document.createElement("label");
    how.className = "wf-check-shared";
    how.textContent = "How the rounds run ";
    const interaction = mkSelect(
      [
        ["ask", "Ask in each session"],
        ["interactive", "Interactive — triage with me"],
        ["autonomous", "Autonomous"],
      ],
      ["interactive", "autonomous"].includes(item.meta.interactionDefault)
        ? item.meta.interactionDefault
        : "ask"
    );
    how.appendChild(interaction);
    body.appendChild(how);
    const applyRow = document.createElement("label");
    applyRow.className = "wf-review-opt wf-review-apply";
    const applyBox = document.createElement("input");
    applyBox.type = "checkbox";
    applyBox.checked = !!(item.meta.review && item.meta.review.autoApply);
    const applyText = document.createElement("span");
    applyText.className = "wf-review-opt-text";
    const applyLabel = document.createElement("span");
    applyLabel.className = "wf-review-opt-label";
    applyLabel.textContent = "Apply the findings when the run finishes";
    const applyDetail = document.createElement("span");
    applyDetail.className = "wf-review-opt-detail";
    applyDetail.textContent =
      "One change round for every round that says its findings are worth applying. Rounds that say nothing or no wait for you.";
    applyText.append(applyLabel, applyDetail);
    applyRow.append(applyBox, applyText);
    body.appendChild(applyRow);

    const done = (val) => {
      backdrop.remove();
      resolve(val);
      if (typeof fitAll === "function") fitAll();
    };
    const submit = (chosen) => {
      if (!chosen.length) return;
      done({
        passes: chosen.map((r) => r.spec()),
        interactive: interactiveParam(interaction.value),
        autoApply: applyBox.checked,
        agent: agentGroup.value(),
      });
    };
    const actions = document.createElement("div");
    actions.className = "modal-actions";
    const cancel = document.createElement("button");
    cancel.textContent = "Cancel";
    cancel.onclick = () => done(null);
    const run = document.createElement("button");
    run.className = "primary";
    const syncRun = () => {
      const n = rows.filter((r) => r.box.checked).length;
      run.disabled = n === 0;
      run.textContent = n === 1 ? "Run 1 check" : `Run ${n} checks`;
    };
    syncRun();
    run.onclick = () => submit(rows.filter((r) => r.box.checked));
    actions.append(cancel, run);
    box.appendChild(actions);
    backdrop.appendChild(box);
    if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
    document.body.appendChild(backdrop);
    wireBackdropDismiss(backdrop, () => done(null));
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done(null);
    });
    setTimeout(() => run.focus(), 0);
  });
  if (!picked) return;
  await wfStartRun(item, picked.passes, {
    interactive: picked.interactive,
    autoApply: picked.autoApply,
    agent: picked.agent,
  });
}

/// The share dialog: sections on the left, a live preview on the right, the
/// destinations underneath. The core rule it exists to keep: **the preview IS
/// the payload** — every destination sends exactly the markdown on screen
/// (the backend's pure builder composes it), so nothing leaves the machine
/// unseen. Section presets + availability are the pure model in wf-share.js.
/// The share destinations that post to a ticket, and the tracker each names.
const TRACKER_DESTS = new Map([
  ["jira", "Jira"],
  ["linear", "Linear"],
]);

async function wfShareDialog(item) {
  const home = ws();
  let settings = { slackWebhook: "", discordWebhook: "", notifyWebhook: "off" };
  try {
    settings = await invoke("get_workflow_share_settings");
  } catch (e) {
    void e; // webhooks just show as unconfigured
  }
  const forms = (which) => {
    const f = wfExplainFormsFor(item, which);
    return !!(f && f.md);
  };
  const model = shareModel({
    hasPlan: wfHasPlanPhase(item),
    has: {
      handoff: !!item.handoff,
      explainPlan: forms("plan"),
      explainDiff: forms("diff"),
      drift: forms("drift"),
    },
    slackConfigured: !!settings.slackWebhook,
    discordConfigured: !!settings.discordWebhook,
    chatTransport: settings.chatTransport || "agent",
    chatSkill: settings.chatSkill || "",
    trackers: {
      primary: settings.primaryTracker || "jira",
      jira: {
        configured: !!settings.jiraSite,
        clientConfigured: !!(settings.jiraSite && settings.jiraEmail && settings.jiraTokenSet),
        transport: settings.jiraTransport || "agent",
        skill: settings.jiraSkill || "",
      },
      linear: {
        configured: !!settings.linearWorkspace,
        clientConfigured: !!settings.linearKeySet,
        transport: settings.linearTransport || "agent",
        skill: settings.linearSkill || "",
      },
    },
    preset: "packet",
  });

  const backdrop = document.createElement("div");
  backdrop.className = "dialog-backdrop";
  const box = document.createElement("div");
  box.className = "dialog-box wf-share-box";
  const msg = document.createElement("p");
  msg.textContent = `Share “${item.meta.title || item.slug}”`;
  box.appendChild(msg);

  const layout = document.createElement("div");
  layout.className = "wf-share-layout";
  const side = document.createElement("div");
  side.className = "wf-share-side";
  const preview = document.createElement("div");
  preview.className = "wf-share-preview wf-md";
  layout.append(side, preview);
  box.appendChild(layout);

  const checks = {};
  const checkboxes = {};
  let current = ""; // the latest composed markdown — what every send uses
  let buildSeq = 0;
  const sizeNote = document.createElement("span");
  sizeNote.className = "dim";
  const rebuild = async () => {
    const seq = ++buildSeq;
    try {
      const md = await invoke("build_workflow_share", {
        project: item.project,
        slug: item.slug,
        sections: sectionsFromChecks(checks),
      });
      if (seq !== buildSeq) return; // a newer rebuild superseded this one
      current = md;
      preview.innerHTML = "";
      renderMarkdown(preview, md);
      sizeNote.textContent = `${md.length.toLocaleString()} characters`;
    } catch (e) {
      if (seq === buildSeq) preview.innerHTML = `<p class="hint">failed: ${escapeHtml(e)}</p>`;
    }
  };

  // Preset picker — a preset just sets the checkboxes; they stay editable.
  const presetRow = document.createElement("label");
  presetRow.className = "wf-share-preset";
  presetRow.textContent = "Preset ";
  const presetSel = document.createElement("select");
  for (const p of model.presets) {
    const o = document.createElement("option");
    o.value = p.id;
    o.textContent = p.label;
    if (p.id === model.preset) o.selected = true;
    presetSel.appendChild(o);
  }
  presetSel.onchange = () => {
    const wanted = presetSections(presetSel.value);
    for (const s of model.sections) {
      if (s.disabled) continue;
      checks[s.id] = wanted[s.id];
      checkboxes[s.id].checked = wanted[s.id];
    }
    rebuild();
  };
  presetRow.appendChild(presetSel);
  side.appendChild(presetRow);

  for (const s of model.sections) {
    checks[s.id] = s.checked;
    const row = document.createElement("label");
    row.className = "wf-share-section" + (s.disabled ? " disabled" : "");
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = s.checked;
    cb.disabled = !!s.disabled;
    cb.onchange = () => {
      checks[s.id] = cb.checked;
      rebuild();
    };
    checkboxes[s.id] = cb;
    const text = document.createElement("span");
    text.innerHTML =
      `<span class="wf-share-section-label">${escapeHtml(s.label)}</span>` +
      `<span class="dim">${escapeHtml(s.detail)}</span>`;
    row.append(cb, text);
    side.appendChild(row);
  }
  side.appendChild(sizeNote);

  // The explanation trees travel in the saved page only: the drawings need a
  // page to sit in, and every other destination carries the markdown.
  let explainDepth = "none";
  const explained = SHARE_EXPLAIN_PAIRS.some((p) => {
    const f = wfExplainFormsFor(item, p.which);
    return f && (f.md || f.html);
  });
  if (explained) {
    explainDepth = "all";
    const row = document.createElement("label");
    row.className = "wf-share-section wf-share-explain";
    const text = document.createElement("span");
    text.innerHTML =
      `<span class="wf-share-section-label">Explanation drawings</span>` +
      `<span class="dim">Drawings, views and write-ups, browsable like clash's explanation tab — in the saved .html only</span>`;
    const sel = document.createElement("select");
    for (const d of SHARE_EXPLAIN_DEPTHS) {
      const o = document.createElement("option");
      o.value = d.value;
      o.textContent = d.label;
      if (d.value === explainDepth) o.selected = true;
      sel.appendChild(o);
    }
    const outline = document.createElement("span");
    outline.className = "dim wf-share-outline";
    const showOutline = async () => {
      try {
        const groups = await wfShareExplanations(item, explainDepth, false);
        const lines = explainOutline(groups);
        outline.textContent = lines.length ? lines.join(" · ") : "nothing at this depth";
      } catch (e) {
        outline.textContent = `failed: ${e}`;
      }
    };
    sel.onchange = () => {
      explainDepth = sel.value;
      showOutline();
    };
    text.append(sel, outline);
    row.append(text);
    side.appendChild(row);
    showOutline();
  }

  const done = () => {
    backdrop.remove();
    if (typeof fitAll === "function") fitAll();
  };

  // Destinations: each sends `current` — the previewed document, nothing
  // else. The dialog stays open so one composition can go several places.
  const actions = document.createElement("div");
  actions.className = "modal-actions wf-share-actions";
  const closeBtn = document.createElement("button");
  closeBtn.textContent = "Close";
  closeBtn.onclick = done;
  actions.appendChild(closeBtn);
  for (const d of model.destinations) {
    const b = document.createElement("button");
    b.textContent = d.label;
    if (d.id === "clipboard") b.className = "primary";
    if (!d.enabled) {
      b.disabled = true;
      b.title = d.hint;
      actions.appendChild(b);
      continue;
    }
    b.onclick = () =>
      busyButton(b, async () => {
        try {
          if (d.id === "clipboard") {
            await invoke("clipboard_write_text", { text: current });
            flashToast("Markdown copied");
          } else if (d.id === "md" || d.id === "html") {
            let palette = null;
            if (d.id === "html") {
              const look = await pickShareExportTheme();
              if (look === null) return;
              palette = look;
            }
            const seed = await invoke("default_share_export_path", {
              project: item.project,
              slug: item.slug,
              format: d.id,
            });
            const path = await pickSavePath(
              seed,
              d.id === "html" ? "Save the share page" : "Save the share document",
              d.id === "html"
                ? [{ name: "Web page", extensions: ["html"] }]
                : [{ name: "Markdown", extensions: ["md"] }]
            );
            if (!path) return;
            let content = current;
            if (d.id === "html") {
              // One self-contained page: the document (markdown + mermaid →
              // inline SVG) plus the chosen explanation levels, browsed by the
              // page's own viewer (wf-share.js `shareViewer`).
              let explanations = [];
              try {
                showProgress("Rendering the page…");
                explanations = await wfShareExplanations(item, explainDepth, true);
                content = shareHtmlDocument(
                  item.meta.title || item.slug,
                  await renderMarkdownForExport(current),
                  explanations,
                  { palette: palette === "system" ? null : palette }
                );
              } finally {
                hideProgress();
              }
            }
            const written = await invoke("export_workflow_share", {
              project: item.project,
              slug: item.slug,
              format: d.id,
              content,
              path,
            });
            flashActionToast(`Saved ${written.split("/").pop()}`, [
              {
                label: navigator.platform.startsWith("Mac") ? "Reveal in Finder" : "Show in folder",
                run: () => invoke("explorer_reveal", { path: written }).catch((e) => uiAlert(`${e}`)),
              },
              { label: "Copy path", run: () => copyText(written, "path") },
            ]);
          } else if (d.route === "agent") {
            // clash hands the document to a Claude session and stops there —
            // through the named skill when there is one, otherwise through
            // whatever the session has connected. A tracker still needs a
            // ticket: nothing else can guess which one, and the prompt carries
            // the rest.
            let ticket = null;
            if (TRACKER_DESTS.has(d.id)) {
              const name = TRACKER_DESTS.get(d.id);
              const asked = await uiPrompt(
                d.skill
                  ? `Post to ${name} with the ${d.skill} skill — ticket key`
                  : `Post to ${name} from an agent session — ticket key`,
                item.meta.ticket ||
                  detectTicketKey(item.meta.title, item.meta.branch, item.slug)
              );
              if (!asked || !asked.trim()) return;
              ticket = asked.trim().toUpperCase();
            }
            // It spends tokens and posts something outward-facing with none of
            // clash's credentials behind it, so it asks first — once, naming
            // what will actually do the posting.
            const target = d.label.replace(/^(Send to|Post to) /, "").replace("…", "");
            if (
              !(await uiConfirm(
                `Send this to ${target} from an agent session? ` +
                  (d.skill
                    ? `It will use the ${d.skill} skill, falling back to the tools that session has connected.`
                    : "It will use the tools that session has connected — an MCP server for it, say.") +
                  " Spends tokens.",
                "Send"
              ))
            )
              return;
            const agent = await pickWfAgent(item, `share to ${d.id}`);
            if (agent === null) return;
            const sid = await invoke("share_workflow_via_agent", {
              project: item.project,
              slug: item.slug,
              destination: d.id,
              skill: d.skill || null,
              text: current,
              ticket,
              agent,
              cols: 120,
              rows: 40,
            });
            await refreshSessions();
            // Open it: the session is doing something outward-facing on your
            // behalf, and a post you cannot watch is a post you cannot check.
            await openSession(sid, wfSessionName(item, `share to ${d.id}`), { home });
            flashToast(
              d.skill
                ? `Handed the share to ${d.skill} — watch the session`
                : "Handed the share to an agent session — watch it post"
            );
            if (ticket && ticket !== (item.meta.ticket || "")) {
              item.meta.ticket = ticket;
              invoke("set_workflow_item_settings", {
                project: item.project,
                slug: item.slug,
                ticket,
              }).catch(() => {});
            }
          } else if (TRACKER_DESTS.has(d.id)) {
            // One comment on a ticket; the key is pre-filled from the item's
            // remembered ticket, else detected from title/branch/slug — and
            // remembered after a successful post so the next share is
            // one confirmation away.
            const ticket = await uiPrompt(
              `Post to ${TRACKER_DESTS.get(d.id)} — ticket key`,
              item.meta.ticket ||
                detectTicketKey(item.meta.title, item.meta.branch, item.slug)
            );
            if (!ticket || !ticket.trim()) return;
            const key = ticket.trim().toUpperCase();
            const truncated = await invoke("share_workflow_ticket", {
              tracker: d.id,
              ticket: key,
              text: current,
            });
            flashToast(`Posted to ${key}${truncated ? " (truncated to fit)" : ""}`);
            if (key !== (item.meta.ticket || "")) {
              item.meta.ticket = key; // this dialog's own pre-fill
              invoke("set_workflow_item_settings", {
                project: item.project,
                slug: item.slug,
                ticket: key,
              }).catch(() => {}); // remembering is best-effort, never the send
            }
          } else {
            // slack / discord — the backend truncates to the service limit
            // and says so, rather than letting the tail vanish silently.
            const truncated = await invoke("share_workflow_webhook", {
              kind: d.id,
              text: current,
            });
            flashToast(`Sent to ${d.label.replace("Send to ", "")}${truncated ? " (truncated to fit)" : ""}`);
          }
        } catch (e) {
          uiAlert(`${d.label} failed: ${e}`);
        }
      });
    actions.appendChild(b);
  }
  box.appendChild(actions);

  backdrop.appendChild(box);
  if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
  document.body.appendChild(backdrop);
  wireBackdropDismiss(backdrop, () => done());
  backdrop.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") done();
  });
  setTimeout(() => closeBtn.focus(), 0);
  rebuild();
}

/// The explanation trees for the saved share page, one chapter each
/// (`shareExplanationChapter`). Reads only through the explanation readers,
/// which serve whitelisted documents — nothing of clash's own bookkeeping can
/// come through here. `render` fetches and renders each level's two forms;
/// without it only the outline is known.
/// Which colours a saved `.html` page uses: one clash theme (the one on
/// screen first), or the reader's OS light/dark. Resolves to a
/// `shareThemePalette` result, "system", or null when cancelled.
async function pickShareExportTheme() {
  const current = THEMES[state.settings.theme] ? state.settings.theme : "clash-dark";
  const others = Object.keys(THEMES).filter((id) => id !== current);
  const picked = await uiListChoice({
    message: "Colours of the saved page?",
    items: [
      { label: `${THEMES[current].label} — the theme clash is using`, value: current },
      { label: "Follow the reader's system", detail: "Light or dark, with a toggle on the page", value: "system" },
      ...others.map((id) => ({ label: THEMES[id].label, detail: THEMES[id].dark ? "dark" : "light", value: id })),
    ],
  });
  if (picked === null || picked === "system") return picked;
  return shareThemePalette(picked, THEMES[picked]);
}

async function wfShareExplanations(item, depth, render) {
  const groups = [];
  for (const pair of SHARE_EXPLAIN_PAIRS) {
    const forms = wfExplainFormsFor(item, pair.which);
    const hasOverview = !!(forms && (forms.md || forms.html));
    let tree = [];
    try {
      tree = (await invoke("get_workflow_explain_tree", { project: item.project, slug: item.slug, target: pair.target })) || [];
    } catch (_) {
      tree = [];
    }
    const levels = explainLevelsToShare(tree, depth, hasOverview);
    if (!levels.length) continue;
    const docs = {};
    if (render) {
      const files = WF_DOC_PAIRS[pair.which];
      for (const l of levels) {
        const read = async (form) => {
          if (l.node)
            return invoke("get_workflow_explain_node", {
              project: item.project,
              slug: item.slug,
              target: pair.target,
              node: l.node,
              form,
            });
          const doc = form === "html" ? files.html : files.md;
          const text = await invoke("get_workflow_doc", { project: item.project, slug: item.slug, doc });
          if (form === "md" && !text.trim() && files.legacy)
            return invoke("get_workflow_doc", { project: item.project, slug: item.slug, doc: files.legacy });
          return text;
        };
        const md = (await read("md")) || "";
        const views = {};
        for (const v of l.views || []) {
          try {
            views[v.id] = await invoke("get_workflow_explain_node", {
              project: item.project,
              slug: item.slug,
              target: pair.target,
              node: l.node,
              form: "html",
              view: v.id,
            });
          } catch (e) {
            dlog(`share: view ${v.id} of ${pair.target}/${l.node || "overview"} unreadable: ${e}`);
          }
        }
        const anchor = shareAnchor(pair.target, l.node);
        docs[l.node] = {
          bodyHtml: md.trim() ? await renderMarkdownForExport(md, `${anchor}--`) : "",
          frameHtml: (await read("html")) || "",
          views,
        };
      }
    }
    groups.push(shareExplanationChapter(pair, levels, docs));
  }
  return groups;
}

/// The review-round composer: one dialog holding the whole shape of the round
/// — what will be reviewed, how deep, where the findings go — before anything
/// launches. Replaces two stacked uiChoice dialogs, which never showed the
/// publish question and the depth question on the same screen. Pure model in
/// wf-review.js. Resolves { depth, publish } or null on cancel.
/// `target` overrides the derived one for `drift`, and `self-review` opens
/// the code review with "post a verdict" picked. Plan/diff stay derived — the
/// backend ignores an explicit value for them anyway, so asking would be
/// theatre.
function wfComposeReviewRound(item, { prUrls = null, target = null, refresh = [] } = {}) {
  return new Promise((resolve) => {
    const t = target === "self-review" && !wfCanSelfReview(item) ? null : target;
    const own = t || wfReviewTarget(item);
    const model = reviewRoundModel({
      round: wfNextReviewRound(item, own === "self-review" ? "diff" : own),
      target: own,
      canVerdict: wfCanSelfReview(item),
      verdictRound: wfNextReviewRound(item, "self-review"),
      hasPr: wfHasPr(item),
      prNumber: item.meta.pr ? item.meta.pr.number : 0,
      prDraft: !!(item.meta.pr && item.meta.pr.draft),
      // Which changes the round reads is a dimension of the round on a
      // multi-repo item, so it belongs in this dialog rather than in a second
      // one nobody would find.
      prs: itemPrs(item.meta, item.prStack),
      // A launch that already named its PRs (a per-PR menu, a re-open) opens
      // with those rows checked — the dialog still shows the choice, so the
      // scope of the round is never something the human has to remember
      // having picked. A stacked item's code round reads the whole stack.
      prUrls:
        prUrls ||
        (own === "diff" || own === "drift"
          ? prStackUrls(itemPrs(item.meta, item.prStack))
          : null),
      interactionDefault: item.meta.interactionDefault || "",
      // Remember the last round's answer for this item: someone who wants the
      // loop hands-off wants it every round, and someone who reads findings
      // first always does.
      autoApplyDefault: !!(item.meta.review && item.meta.review.autoApply),
    });

    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = document.createElement("div");
    box.className = "dialog-box wf-review";
    const msg = document.createElement("p");
    msg.textContent = model.title;
    box.appendChild(msg);
    const intro = document.createElement("p");
    intro.className = "dialog-detail";
    intro.textContent = model.intro;
    box.appendChild(intro);
    // Shown while the round ends in a verdict: what will be posted where,
    // and the two cases GitHub changes.
    const notice = document.createElement("p");
    notice.className = "dialog-detail";
    notice.hidden = true;
    if (model.verdict) notice.textContent = model.verdict.notice;
    box.appendChild(notice);
    // The choices scroll, the actions don't: a multi-repo item adds a scope
    // group with a row per PR, and the fourth group was enough to push
    // "Launch round" off the bottom of a short window.
    const body = document.createElement("div");
    body.className = "wf-review-body";
    box.appendChild(body);

    const buildGroup = (group, name) => {
      const fs = document.createElement("fieldset");
      fs.className = "wf-review-group";
      const lg = document.createElement("legend");
      lg.textContent = group.legend;
      fs.appendChild(lg);
      for (const c of group.choices) {
        const row = document.createElement("label");
        row.className = "wf-review-opt";
        const input = document.createElement("input");
        input.type = "radio";
        input.name = name;
        input.value = c.value;
        input.checked = c.value === group.default;
        const text = document.createElement("span");
        text.className = "wf-review-opt-text";
        const label = document.createElement("span");
        label.className = "wf-review-opt-label";
        label.textContent = c.label;
        const detail = document.createElement("span");
        detail.className = "wf-review-opt-detail";
        detail.textContent = c.detail;
        text.appendChild(label);
        text.appendChild(detail);
        row.appendChild(input);
        row.appendChild(text);
        fs.appendChild(row);
      }
      body.appendChild(fs);
      return fs;
    };
    /// The scope group is checkboxes, not radios: a cross-repo change is one
    /// change, so "the API PR and the web PR" is a legitimate round. The
    /// local-diff row is the "no PR scope" state made visible — checking it
    /// clears the PRs and checking a PR clears it, because reading your own
    /// branch and reading a PR's diff from the forge are alternative sources
    /// for the same repository's change.
    const buildScope = (group) => {
      const fs = document.createElement("fieldset");
      fs.className = "wf-review-group";
      const lg = document.createElement("legend");
      lg.textContent = group.legend;
      fs.appendChild(lg);
      const rows = [];
      const mk = (c, local) => {
        const row = document.createElement("label");
        row.className = "wf-review-opt";
        const input = document.createElement("input");
        input.type = "checkbox";
        input.value = c.value;
        input.checked = !!c.checked;
        input.dataset.local = local ? "1" : "";
        const text = document.createElement("span");
        text.className = "wf-review-opt-text";
        const label = document.createElement("span");
        label.className = "wf-review-opt-label";
        label.textContent = c.label;
        const detail = document.createElement("span");
        detail.className = "wf-review-opt-detail";
        detail.textContent = c.detail;
        text.append(label, detail);
        row.append(input, text);
        fs.appendChild(row);
        rows.push({ input, local, linked: !!c.linked, label, detail, text, el: row });
        return input;
      };
      mk(group.local, true);
      // The PRs as a compact grid of `repo#n · state` tiles: ten full-width
      // rows of the same sentence buried the one choice that differs.
      const grid = document.createElement("div");
      grid.className = "wf-scope-grid";
      fs.appendChild(grid);
      const folded = [];
      for (const c of group.choices) {
        mk(c, false);
        const row = rows[rows.length - 1];
        const el = row.el;
        el.classList.add("wf-scope-tile");
        el.title = `${c.value}\n${c.detail}`;
        row.detail.textContent = "";
        row.detail.hidden = true;
        if (c.state) {
          const st = document.createElement("span");
          st.className = `wf-chip wf-pr-state wf-pr-state-${c.state}`;
          st.textContent = c.state;
          row.text.appendChild(st);
        }
        grid.appendChild(el);
        if (c.settled && !c.checked) {
          el.hidden = true;
          folded.push(el);
        }
      }
      if (folded.length) {
        const more = document.createElement("button");
        more.type = "button";
        more.className = "wf-scope-more";
        more.textContent = `+ ${folded.length} merged or closed`;
        more.onclick = () => {
          for (const el of folded) el.hidden = false;
          more.remove();
        };
        fs.appendChild(more);
      }
      fs.addEventListener("change", (e) => {
        const hit = rows.find((r) => r.input === e.target);
        if (!hit) return;
        if (hit.local && hit.input.checked) {
          for (const r of rows) if (!r.local) r.input.checked = false;
        } else if (!hit.local && hit.input.checked) {
          for (const r of rows) if (r.local) r.input.checked = false;
        }
        // Nothing checked is not a round: fall back to the local diff, which
        // is what an unscoped code round has always read.
        if (!rows.some((r) => r.input.checked)) {
          const local = rows.find((r) => r.local);
          if (local) local.input.checked = true;
        }
      });
      body.appendChild(fs);
      return { fs, rows };
    };

    // A null group means the dimension has one real answer — render nothing
    // and use the fallback, instead of offering a choice that isn't one.
    // Scope goes first: it decides *what* is reviewed, and the rest of the
    // dialog is how.
    const scope = model.prScope ? buildScope(model.prScope) : null;
    // Asked second, beside the other dimensions — as a dropdown at the bottom
    // of a scrolling body it was a question nobody saw being asked.
    const agentGroup = wfAgentGroup(item);
    body.appendChild(agentGroup.fs);
    const depthGroup = model.depth ? buildGroup(model.depth, "wf-review-depth") : null;
    const publishGroup = model.publish ? buildGroup(model.publish, "wf-review-publish") : null;
    const interactionGroup = buildGroup(model.interaction, "wf-review-interaction");
    const picked = (fs, fallback) => {
      const el = fs && fs.querySelector("input:checked");
      return el ? el.value : fallback;
    };
    const scopeUrls = () =>
      scope ? scope.rows.filter((r) => !r.local && r.input.checked).map((r) => r.input.value) : [];
    const isVerdict = () => picked(publishGroup, "local") === "verdict";
    // Scoping a round to a *linked* PR moves the findings' only sane
    // destination: that PR's files are in another repository, so they cannot
    // be annotations on this item's diff. Pre-select "post to the PR" rather
    // than let the round end with findings nobody can see — the human can
    // still change it back.
    if (scope && publishGroup) {
      scope.fs.addEventListener("change", () => {
        if (!scope.rows.some((r) => r.linked && r.input.checked)) return;
        // A verdict already posts on the PRs it is about.
        if (isVerdict()) return;
        const post = publishGroup.querySelector('input[value="pr-comments"]');
        if (post) post.checked = true;
      });
    }

    // One checkbox rather than a fourth radio group: it is a yes/no
    // pre-authorization, and the round's report is what decides whether
    // anything actually gets applied.
    const applyRow = document.createElement("label");
    applyRow.className = "wf-review-opt wf-review-apply";
    const applyBox = document.createElement("input");
    applyBox.type = "checkbox";
    applyBox.checked = !!model.autoApply.default;
    const applyText = document.createElement("span");
    applyText.className = "wf-review-opt-text";
    const applyLabel = document.createElement("span");
    applyLabel.className = "wf-review-opt-label";
    applyLabel.textContent = model.autoApply.label;
    const applyDetail = document.createElement("span");
    applyDetail.className = "wf-review-opt-detail";
    applyDetail.textContent = model.autoApply.detail;
    applyText.append(applyLabel, applyDetail);
    applyRow.append(applyBox, applyText);
    body.appendChild(applyRow);

    // A verdict is the same round ending differently: its own numbering
    // (verdict rounds are counted among themselves), the notice, and what
    // "no PR picked" means in the scope group.
    const localRow = scope ? scope.rows.find((r) => r.local) : null;
    const syncOutcome = () => {
      const v = isVerdict() && model.verdict;
      msg.textContent = v ? model.verdict.title : model.title;
      notice.hidden = !v;
      applyLabel.textContent = v ? model.verdict.autoApplyLabel : model.autoApply.label;
      if (launch) launch.textContent = v ? model.verdict.launchLabel : model.launchLabel;
      if (localRow) {
        localRow.label.textContent = v ? model.prScope.local.verdictLabel : model.prScope.local.label;
        localRow.detail.textContent = v ? model.prScope.local.verdictDetail : model.prScope.local.detail;
      }
    };
    if (publishGroup) publishGroup.addEventListener("change", syncOutcome);
    let launch = null;

    const refreshBoxes = refresh.map((r) => {
      const row = document.createElement("label");
      row.className = "wf-review-opt";
      const box = document.createElement("input");
      box.type = "checkbox";
      box.checked = true;
      box.value = r.target;
      const text = document.createElement("span");
      text.className = "wf-review-opt-text";
      const label = document.createElement("span");
      label.className = "wf-review-opt-label";
      label.textContent = `Refresh the ${r.label} alongside`;
      const detail = document.createElement("span");
      detail.className = "wf-review-opt-detail";
      detail.textContent =
        "It describes an earlier iteration than the one being compared. Runs in parallel — the comparison does not wait for it. Spends tokens.";
      text.append(label, detail);
      row.append(box, text);
      body.appendChild(row);
      return box;
    });

    const done = (val) => {
      backdrop.remove();
      resolve(val);
      if (typeof fitAll === "function") fitAll();
    };
    const actions = document.createElement("div");
    actions.className = "modal-actions";
    const cancel = document.createElement("button");
    cancel.textContent = "Cancel";
    cancel.onclick = () => done(null);
    launch = document.createElement("button");
    launch.className = "primary";
    launch.textContent = model.launchLabel;
    syncOutcome();
    launch.onclick = () =>
      done({
        depth: picked(depthGroup, "standard"),
        // No group = one real answer: local.
        publish: picked(publishGroup, "local"),
        interactive: interactiveParam(picked(interactionGroup, "ask")),
        autoApply: applyBox.checked,
        agent: agentGroup.value(),
        // Empty = the item's own diff (no PR scope); URLs pin the round to
        // those PRs, however many. A verdict is always about PRs: the ticked
        // ones, else every open PR of the item.
        prUrls: isVerdict()
          ? wfVerdictUrls(item, scope ? scopeUrls() : prUrls || [])
          : scope
            ? scopeUrls()
            : [],
        refresh: refreshBoxes.filter((b) => b.checked).map((b) => b.value),
      });
    actions.appendChild(cancel);
    actions.appendChild(launch);
    box.appendChild(actions);
    backdrop.appendChild(box);
    // Native browser webviews paint over the DOM and would hide the dialog —
    // drop them while it's up; fitAll() (in done) brings them back.
    if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
    document.body.appendChild(backdrop);
    wireBackdropDismiss(backdrop, () => done(null));
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done(null);
    });
    setTimeout(() => launch.focus(), 0);
  });
}

/// Post the latest agent-review round to the PR as one comment — the recovery
/// path for findings that stayed local: publish is otherwise only choosable
/// when launching a round, so sharing an already-written round meant burning
/// a whole new one.
async function publishWfReview(item, { scope = null, confirmed = false } = {}) {
  const r = item.lastAgentReview;
  const prs = itemPrs(item.meta);
  // Which PRs, then the confirmation — a multi-repo round is legitimately
  // posted to all of them or to the one repo it found something in, and
  // "posted to the PR" was never true of an item with three. A caller that
  // already picked (the per-PR menu) skips the picker, never the confirm:
  // publishing on GitHub is the thing being confirmed, not the choice of PR.
  const picked = scope || (await pickPrScope(item, "post"));
  if (!picked) return;
  const n = prScopeSummary(picked, prs);
  if (
    !confirmed &&
    !(await uiConfirm(
      `Post agent review round ${r ? r.round : ""} to ${n} as a comment? This publishes the findings on GitHub.`,
      "Post"
    ))
  )
    return;
  try {
    const out = await invoke("publish_workflow_review", {
      project: item.project,
      slug: item.slug,
      prs: picked.urls,
    });
    flashToast(`Review round ${out.round} posted to ${prScopeSummary({ urls: out.posted }, prs)}`);
    if (out.failed.length) uiAlert(`Some PRs did not take the comment:\n${out.failed.join("\n")}`);
  } catch (e) {
    // PR-identity gaps recover in place. The retry re-picks rather than
    // reusing the scope: recovery re-attaches the PR, so the URL that failed
    // is no longer one the item tracks.
    if (await wfPrRecovery(item, e, (fresh) => publishWfReview(fresh, { confirmed: true })))
      return;
    uiAlert(wfGhHint(e) || `Post to PR failed: ${e}`);
  }
}

/// Put a wedged review round back where it came from. The gated `reviewing`
/// state is the one place a dead agent could strand the item with its Approve
/// button disabled, so this escape hatch is always reachable.
/// Forget an explainer round that will never finish (`end_workflow_explainer`),
/// so its button is offered again. The session is left alone, like End round.
async function endWfExplainer(item, root, target) {
  try {
    await invoke("end_workflow_explainer", { project: item.project, slug: item.slug, target });
    await refreshWorkflows();
    if (root) buildWorkflowView(root, item.project, item.slug);
  } catch (e) {
    uiAlert(`Could not end the explanation round: ${e}`);
  }
}

/// Ids of the running agent sessions working on `item`: its recorded agent,
/// its running explainers, and any session the registry ties to it. The
/// recorded agent counts while the item says it is alive, which covers a
/// launch the session list has not caught up with yet.
function wfLiveAgents(item) {
  const key = `${item.project}/${item.slug}`;
  const ids = new Set(
    (item.explainers || []).filter((e) => e.running).map((e) => wfSid(item, e.sessionId))
  );
  const working = ["planning", "implementing", "reviewing"].includes(item.meta.status);
  if (working && item.agentAlive && item.meta.sessionId) ids.add(wfSid(item, item.meta.sessionId));
  for (const s of state.sessions)
    if (s.is_running && s.workflow_item === key) ids.add(s.id);
  return [...ids];
}

/// The id a session the item recorded is listed under now: a `/clear`, a
/// resume fork or a restart re-keys the row, so the recorded id alone opens a
/// second agent on the same conversation (`sessionRows`, backend-resolved).
function wfSid(item, sid) {
  return (sid && item.sessionRows && item.sessionRows[sid]) || sid;
}

/// What an item's agent affordances (■ Stop agent, ⚠ Relaunch) are drawn from.
function wfAgentSig(item) {
  return `${item.agentAlive}|${item.agentResumable}|${wfLiveAgents(item).sort().join(",")}`;
}

/// Agent liveness comes from the session list, but item views are rebuilt on
/// file changes — and an agent that exits, is stashed or crashes writes no
/// file. Re-derive it on each session tick: re-list the items when a running
/// set they depend on moved (or one still rides its launch grace) and rebuild
/// only the tabs whose agent state changed.
let wfLivenessSig = null;
let wfLivenessBusy = false;
/// A run whose reviewer handed back while still in its turn waits for that
/// turn to end (the backend's rule), and nothing on disk announces the end — so
/// re-drive those runs whenever their reviewer's session status moves.
let wfTurnSig = "";
function wfDriveTurnEnds() {
  const waiting = [];
  for (const it of state.workflows) {
    if (!it.run || it.meta.status === "reviewing") continue;
    for (const p of it.run.passes || []) {
      if (p.state !== "running" || !p.sessionId) continue;
      const sid = wfSid(it, p.sessionId);
      const row = state.sessions.find((s) => s.id === sid);
      waiting.push([it, `${wfKey(it.project, it.slug)}=${row && row.is_running ? row.status : "gone"}`]);
    }
  }
  const sig = waiting.map(([, k]) => k).join(",");
  if (sig === wfTurnSig) return;
  wfTurnSig = sig;
  for (const [it] of waiting) wfDriveRun(it.project, it.slug);
}

async function wfSyncAgentLiveness() {
  if (wfLivenessBusy || !state.workflows.length) return;
  const running = new Set(state.sessions.filter((s) => s.is_running).map((s) => s.id));
  const refs = new Set();
  let graced = false;
  for (const it of state.workflows) {
    const sid = wfSid(it, it.meta.sessionId);
    if (sid) refs.add(sid);
    // agentAlive is only computed for working items; elsewhere it is a default.
    const working = ["planning", "implementing", "reviewing"].includes(it.meta.status);
    if (working && it.agentAlive && sid && !running.has(sid)) graced = true;
    for (const e of it.explainers || []) {
      const esid = wfSid(it, e.sessionId);
      refs.add(esid);
      if (e.running && !running.has(esid)) graced = true;
    }
  }
  const sig = state.sessions
    .filter((s) => s.is_running && (s.workflow_item || refs.has(s.id)))
    .map((s) => s.id)
    .sort()
    .join(",");
  if (sig === wfLivenessSig && !graced) return;
  wfLivenessSig = sig;
  wfLivenessBusy = true;
  try {
    const before = new Map(state.workflows.map((it) => [wfKey(it.project, it.slug), wfAgentSig(it)]));
    await refreshWorkflows();
    for (const it of state.workflows) {
      const key = wfKey(it.project, it.slug);
      if (before.get(key) === wfAgentSig(it)) continue;
      const entry = state.open.get(`view:workflow:${key}`);
      if (!entry) continue;
      if (entry.el.isConnected) rebuildViewTab(`view:workflow:${key}`, entry);
      else entry.rebuildWhenShown = true;
    }
  } finally {
    wfLivenessBusy = false;
  }
}

/// Stop every running agent of `item`, each kept resumable. A stash, never a
/// kill: a kill unregisters the session the item still records, and reopening
/// it then has nothing to resume.
async function wfStopAgents(item, root) {
  // The button's `item` is the snapshot it was drawn from.
  item = wfItem(item.project, item.slug) || item;
  const agents = wfLiveAgents(item);
  if (!agents.length) return;
  const one = agents.length === 1 && state.sessions.find((s) => s.id === agents[0]);
  const what = one
    ? `“${displayName(one)}”`
    : agents.length === 1
      ? "this item's agent"
      : `${agents.length} agent sessions`;
  // An executor or reviewer stopped mid-round leaves the item in a working
  // stage, so the stop is also where to say where the item goes next.
  const owner =
    ["planning", "implementing", "reviewing"].includes(item.meta.status) &&
    item.agentAlive &&
    item.meta.sessionId
      ? wfSid(item, item.meta.sessionId)
      : null;
  const moves = owner ? wfMoveTargets(item) : [];
  if (moves.length) {
    const here = wfStatusInfo(item.meta.status).label;
    const pick = await uiListChoice({
      message: `Stop ${what}? The conversation is kept either way.`,
      items: [
        {
          label: `Stop — keep it at ${here}`,
          detail: "Resume picks the agent up where it left off",
          value: "__keep",
        },
        ...moves.map((t) => ({
          label: `Stop and move to ${wfStatusInfo(t).label}`,
          detail: wfStageBlurb(t),
          value: t,
        })),
      ],
    });
    if (!pick) return;
    if (pick !== "__keep") {
      const others = agents.filter((sid) => sid !== owner);
      await Promise.allSettled(
        others.map((sid) => invoke("stash_session", { sessionId: sid, wait: true }))
      );
      for (const sid of others) dropTerminal(sid);
      await wfMoveTo(item, root, pick, owner);
      return;
    }
  } else if (
    !(await uiConfirm(
      `Stop ${what}? The item stays where it is and the conversation is kept — Resume picks it up where it left off.`,
      "Stop"
    ))
  )
    return;
  const results = await Promise.allSettled(
    agents.map((sid) => invoke("stash_session", { sessionId: sid, wait: true }))
  );
  for (const sid of agents) dropTerminal(sid);
  const failed = results.filter((r) => r.status === "rejected").length;
  if (failed) uiAlert(`${failed} of ${agents.length} agents could not be stopped.`);
  await refreshSessions();
  await refreshWorkflows();
  if (root) buildWorkflowView(root, item.project, item.slug);
}

async function cancelWfReview(item, root) {
  if (
    !(await uiConfirm(
      "End this review round and unlock the item? Anything the agent already wrote is kept.",
      "End round"
    ))
  )
    return;
  try {
    await invoke("cancel_workflow_review", { project: item.project, slug: item.slug });
    await refreshWorkflows();
    buildWorkflowView(root, item.project, item.slug);
  } catch (e) {
    uiAlert(`Could not end the round: ${e}`);
  }
}

/// Human status transition + tab/sidebar refresh. Notes never ride a bare
/// transition — every change request goes through workflow_request_changes,
/// which snapshots the iteration first.
async function wfTransition(item, root, status) {
  try {
    // The item's own approval of a multi-wave item whose last waves wait:
    // those waves are approved by the same click. Not "pr-ready": that button
    // records GitHub's state, it approves nothing.
    const waves = waveBarState(item);
    if (waves && waves.kind === "approve-last" && ["done", "pr-draft"].includes(status))
      await invoke("approve_workflow_waves", { project: item.project, slug: item.slug });
    await invoke("update_workflow_status", {
      project: item.project,
      slug: item.slug,
      status,
    });
    await refreshWorkflows();
    buildWorkflowView(root, item.project, item.slug);
    return true;
  } catch (e) {
    uiAlert(`Transition failed: ${e}`);
    return false;
  }
}

/// Past this many PRs the item header summarizes instead of listing.
const WF_HEAD_PR_LIMIT = 3;

/// Pick the waves the next implementation round covers. Ready waves only;
/// the first is ticked (waves go in order), and ticking another is possible
/// only when the backend found the two compatible — no dependency between
/// them, disjoint areas — in which case the executor works them in parallel.
/// Resolves the ids, or null on cancel.
function wfPickWaves(item, { message = "Which waves does this round implement?", preselect = null } = {}) {
  return new Promise((resolve) => {
    const ready = new Set(wavePickRows(item, []).map((r) => r.id));
    const pre = (preselect || []).filter((id) => ready.has(id));
    let picked = pre.length ? pre : defaultWavePick(item);
    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = document.createElement("div");
    box.className = "dialog-box wf-review";
    const msg = document.createElement("p");
    msg.textContent = message;
    const intro = document.createElement("p");
    intro.className = "dialog-detail";
    intro.textContent =
      "Waves go one after another. Waves that don't depend on each other and touch different areas can run in the same round — the agent then works them in parallel, and you approve them together.";
    const body = document.createElement("div");
    body.className = "wf-review-body";
    box.append(msg, intro, body);
    const done = (val) => {
      backdrop.remove();
      resolve(val);
      if (typeof fitAll === "function") fitAll();
    };
    const go = document.createElement("button");
    go.className = "primary";
    const paint = () => {
      body.innerHTML = "";
      const rows = wavePickRows(item, picked);
      if (!rows.length) {
        const none = document.createElement("p");
        none.className = "dialog-detail";
        none.textContent = "No wave is ready: each one waits for a wave that isn't approved yet.";
        body.appendChild(none);
      }
      for (const r of rows) {
        const row = document.createElement("label");
        row.className = "wf-review-opt";
        const input = document.createElement("input");
        input.type = "checkbox";
        input.checked = r.checked;
        input.disabled = r.disabled;
        input.onchange = () => {
          picked = toggleWavePick(item, picked, r.id);
          paint();
        };
        const text = document.createElement("span");
        text.className = "wf-review-opt-text";
        const label = document.createElement("span");
        label.className = "wf-review-opt-label";
        label.textContent = r.label;
        const detail = document.createElement("span");
        detail.className = "wf-review-opt-detail";
        detail.textContent = r.reason ? `${r.reason}. ${r.detail}` : r.detail;
        text.append(label, detail);
        row.append(input, text);
        body.appendChild(row);
      }
      go.disabled = !picked.length;
      go.textContent =
        picked.length > 1 ? `Start ${picked.length} waves in parallel` : `Start ${picked[0] ? waveName(picked[0]) : "wave"}`;
    };
    const actions = document.createElement("div");
    actions.className = "modal-actions";
    const cancel = document.createElement("button");
    cancel.textContent = "Cancel";
    cancel.onclick = () => done(null);
    go.onclick = () => picked.length && done(picked);
    actions.append(cancel, go);
    box.appendChild(actions);
    backdrop.appendChild(box);
    paint();
    if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
    document.body.appendChild(backdrop);
    wireBackdropDismiss(backdrop, () => done(null));
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done(null);
    });
    setTimeout(() => go.focus(), 0);
  });
}

/// Start the next waves: pick them, then launch the implementation round
/// over exactly those (the backend validates the pick against the schedule).
async function wfStartWaves(item, root, opts = {}) {
  const home = opts.home || ws();
  const picks = await wfPickWaves(item, opts);
  if (!picks) return;
  await launchWfAgent(item, "implement", root, null, { waves: picks, home });
}

/// An item's keepers (docs/keepers.md → Keepers and workflows): pick one,
/// then ask it about the item or set what it watches the item for.
async function wfKeepersFlow(item) {
  const key = `${item.project}/${item.slug}`;
  let rows;
  try {
    rows = itemKeeperLines(await invoke("keepers_for_item", { item: key }));
  } catch (e) {
    return uiAlert(`${e}`);
  }
  if (!rows.length) {
    if (await uiConfirm("No keepers yet. A keeper is a session clash wakes for you — make one first?", "Open Keepers"))
      openKeepersTab();
    return;
  }
  const id = await uiChoice({
    message: `Keepers — ${item.meta.title || item.slug}`,
    detail: "A keeper reads the item and reports; moving or approving it stays yours.",
    choices: rows.map((r) => ({ value: r.id, label: `${r.name} — ${r.text}` })),
  });
  if (!id) return;
  const row = rows.find((r) => r.id === id);
  const act = await uiChoice({
    message: row.name,
    choices: [
      { value: "ask", label: "Ask it about this item…" },
      { value: "watch", label: row.watching ? "Change what it watches this item for…" : "Watch this item…" },
    ],
  });
  if (act === "ask") {
    const text = await uiTextPrompt(`Ask ${row.name} about ${item.meta.title || item.slug}`, "", "Call");
    if (!text || !text.trim()) return;
    try {
      await invoke("ask_keeper_about_item", { id, item: key, text });
      flashToast(`${row.name} will get it at its next prompt`);
    } catch (e) {
      uiAlert(`${e}`);
    }
  } else if (act === "watch") {
    const current = (await invoke("keepers_for_item", { item: key })).find((r) => r.id === id)?.watching || [];
    const picked = await uiCheckChoice({
      message: `${row.name} watches ${item.meta.title || item.slug} — wake it when:`,
      items: ITEM_SIGNALS.map((s) => ({ value: s.id, label: s.label, checked: current.includes(s.id) })),
      okLabel: "Save",
      allowNone: true,
    });
    if (!picked) return;
    try {
      await invoke("watch_item_with_keeper", { id, item: key, signals: picked });
      flashToast(picked.length ? `${row.name} watches this item` : `${row.name} stopped watching this item`);
      syncKeepersView();
    } catch (e) {
      uiAlert(`${e}`);
    }
  }
}

/// A conversation about an item (`start_workflow_discussion`): ask what it is
/// about (optional — an empty answer lets the agent open with where the item
/// stands), pick the agent, open the session. It parks nothing, so it runs
/// beside whatever the item is doing.
async function wfDiscuss(item, { topic: preset = null } = {}) {
  const home = ws();
  const topic =
    preset ??
    (await uiPrompt(
      "What do you want to talk about? (optional — leave empty and the agent opens with where the item stands)",
      ""
    ));
  if (topic === null) return;
  const agent = await pickWfAgent(item, "discuss");
  if (agent === null) return;
  try {
    const sid = await invoke("start_workflow_discussion", {
      project: item.project,
      slug: item.slug,
      topic: topic.trim() || null,
      agent,
      cols: 120,
      rows: 40,
    });
    await refreshSessions();
    await openSession(sid, wfSessionName(item, "discuss"), { home });
  } catch (e) {
    uiAlert(`Could not start the discussion: ${e}`);
  }
}

/// The sign-off dialog: what it does, what is still open, and the optional
/// hand-off of the waves' draft PRs to GitHub review. Resolves
/// `{ readyUrls }`, or null when cancelled.
function wfSignOffDialog(model) {
  return new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = document.createElement("div");
    box.className = "dialog-box wf-review wf-signoff";
    const title = document.createElement("p");
    title.textContent = model.title;
    box.appendChild(title);
    const list = (cls, lines) => {
      const ul = document.createElement("ul");
      ul.className = cls;
      for (const l of lines) {
        const li = document.createElement("li");
        li.textContent = l;
        ul.appendChild(li);
      }
      box.appendChild(ul);
    };
    list("wf-signoff-effects", model.effects);
    if (model.warnings.length) {
      const cap = document.createElement("div");
      cap.className = "wf-actions-caption wf-signoff-warn-cap";
      cap.textContent = "Still open";
      box.appendChild(cap);
      list("wf-signoff-warnings", model.warnings);
    }
    const boxes = [];
    if (model.drafts.length) {
      const fs = document.createElement("fieldset");
      fs.className = "wf-review-group";
      const lg = document.createElement("legend");
      lg.textContent = "Hand off to GitHub review (optional)";
      fs.appendChild(lg);
      for (const d of model.drafts) {
        const row = document.createElement("label");
        row.className = "wf-review-opt";
        const input = document.createElement("input");
        input.type = "checkbox";
        input.value = d.url;
        const text = document.createElement("span");
        text.className = "wf-review-opt-text";
        const label = document.createElement("span");
        label.className = "wf-review-opt-label";
        label.textContent = `Mark ${prChipLabel({ url: d.url })} ready for review`;
        const detail = document.createElement("span");
        detail.className = "wf-review-opt-detail";
        detail.textContent = `${waveList(d.waves || [d.wave])} · a draft — reviewers are notified on GitHub`;
        text.append(label, detail);
        row.append(input, text);
        fs.appendChild(row);
        boxes.push(input);
      }
      box.appendChild(fs);
    }
    const done = (v) => {
      backdrop.remove();
      fitAll();
      resolve(v);
    };
    const actions = document.createElement("div");
    actions.className = "modal-actions";
    const cancel = document.createElement("button");
    cancel.textContent = "Cancel";
    cancel.onclick = () => done(null);
    const ok = document.createElement("button");
    ok.className = "primary";
    ok.textContent = model.okLabel;
    ok.onclick = () => done({ readyUrls: boxes.filter((b) => b.checked).map((b) => b.value) });
    if (model.confirmEmpty) {
      const row = document.createElement("label");
      row.className = "wf-review-opt wf-signoff-confirm";
      const tick = document.createElement("input");
      tick.type = "checkbox";
      const text = document.createElement("span");
      text.textContent = model.confirmEmpty;
      row.append(tick, text);
      box.appendChild(row);
      ok.disabled = true;
      tick.onchange = () => (ok.disabled = !tick.checked);
    }
    actions.append(cancel, ok);
    box.appendChild(actions);
    backdrop.appendChild(box);
    hideBrowserWebviews();
    document.body.appendChild(backdrop);
    wireBackdropDismiss(backdrop, () => done(null));
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done(null);
    });
    setTimeout(() => ok.focus(), 0);
  });
}

/// Sign off the waves of the round in review: seal their work (the backend
/// records the commit it ends at, and later executor kickoffs name it as
/// accepted), optionally hand their draft PRs to GitHub review, then offer
/// the waves that made ready. Signing off without starting is the other
/// button: the waves stay signed off either way.
async function wfApproveWaves(item, root, { next = true } = {}) {
  const home = ws();
  const prs = itemPrs(item.meta, item.prStack).map((p) => ({ ...p, error: (item.prErrors || {})[p.url] || "" }));
  let seals = null;
  try {
    seals = await invoke("workflow_wave_seal_preview", { project: item.project, slug: item.slug });
  } catch (e) {
    dlog(`wave seal preview failed: ${e}`);
  }
  const model = signOffModel(item, prs, seals);
  if (!model) return;
  const pick = await wfSignOffDialog(model);
  if (!pick) return;
  const names = waveList(waveBarState(item).review);
  try {
    await invoke("approve_workflow_waves", { project: item.project, slug: item.slug });
  } catch (e) {
    uiAlert(`Could not sign off the waves: ${e}`);
    return;
  }
  await refreshWorkflows();
  let fresh = wfItem(item.project, item.slug) || item;
  if (root) buildWorkflowView(root, fresh.project, fresh.slug);
  flashToast(`${names} signed off — sealed`);
  // The hand-off goes through the one mark-ready path (its toast and its
  // per-repo failures); the dialog's tick was the confirmation.
  if (pick.readyUrls.length) {
    await wfMarkPrReady(fresh, root, { scope: { all: false, urls: pick.readyUrls }, confirmed: true });
    fresh = wfItem(item.project, item.slug) || fresh;
  }
  if (next && waveBarState(fresh) && waveBarState(fresh).kind === "start")
    await wfStartWaves(fresh, root, { home, message: "Start the next waves?" });
}

/// Move an item to another stage — back from a parked one, or, while an agent
/// works, forward to where its round hands back or anywhere behind it.
///
/// Backwards is a normal move — a diff review that shows the plan was wrong, a
/// PR opened a stage too early, a done item that needs another look. The
/// picker names the stage *and* what it is for. Nothing is deleted or
/// rewritten; only the stage moves. From a working stage the item's agent is
/// stopped first (stashed, so its conversation stays resumable): it owns the
/// item's files while it works.
async function wfMoveBack(item, root, status = null) {
  item = wfItem(item.project, item.slug) || item;
  const m = item.meta;
  const working = ["planning", "implementing", "reviewing"].includes(m.status);
  const targets = wfAllMoveTargetsOf(item);
  if (!targets.length) return;
  const owner = working && item.agentAlive && m.sessionId ? wfSid(item, m.sessionId) : null;
  const title = m.title || item.slug;
  let pick = status;
  if (!pick) {
    pick = await uiListChoice({
      message: working
        ? `${owner ? "Stop the agent and move" : "Move"} "${title}" to which stage?${
            owner ? " Its conversation is kept." : ""
          }`
        : `Move "${title}" to which stage? Nothing is deleted or rewritten.`,
      items: targets.map((t) => ({
        label: wfStatusInfo(t).label,
        detail: wfStageBlurb(t),
        value: t,
      })),
    });
  } else if (
    owner &&
    !(await uiConfirm(
      `Stop the agent and move "${title}" to ${wfStatusInfo(pick).label}? Its conversation is kept.`,
      "Stop and move"
    ))
  )
    return;
  if (!pick) return;
  await wfMoveTo(item, root, pick, owner);
}

/// Every stage the picker offers, suggested ones first (see wfAllMoveTargets).
function wfAllMoveTargetsOf(item) {
  const m = item.meta;
  return wfAllMoveTargets(m.status, m.mode || "full", m.phase || "", m.review && m.review.returnStatus);
}

/// The suggested moves from the current stage — what a stepper click and the
/// stop dialog offer (see wfMoveBack).
function wfMoveTargets(item) {
  const m = item.meta;
  const mode = m.mode || "full";
  return ["planning", "implementing", "reviewing"].includes(m.status)
    ? wfStopTargets(m.status, mode, m.phase || "", m.review && m.review.returnStatus)
    : wfRewindTargets(m.status, mode);
}

async function wfMoveTo(item, root, pick, owner) {
  try {
    if (owner) {
      await invoke("stash_session", { sessionId: owner, wait: true });
      dropTerminal(owner);
    }
    await invoke("rewind_workflow_item", { project: item.project, slug: item.slug, status: pick });
    flashToast(`${owner ? "Agent stopped — moved" : "Moved"} to ${wfStatusInfo(pick).label}`);
  } catch (e) {
    uiAlert(`Move failed: ${e}`);
  }
  if (owner) await refreshSessions();
  await refreshWorkflows();
  if (root) buildWorkflowView(root, item.project, item.slug);
}

/// In-memory change-request drafts, keyed by item.
///
/// Guards the real failure: a stray Esc or backdrop click destroying a paragraph
/// you just wrote. Deliberately not localStorage — that is documented as
/// unreliable in this webview, and a draft is not state worth promising to
/// persist across a relaunch.
const wfDrafts = new Map();

/// Compose a change request, then send it.
///
/// This is a prompt-authoring surface, not a form field: the note is appended
/// verbatim to `review.md` under `## Iteration N`, and the agent's first
/// instruction is to read that section. It replaced a one-line `uiPrompt` — in
/// which a multi-paragraph instruction was simply not typeable, and a newline was
/// impossible.
///
/// `target` is "plan" (plan-review) or "diff" (diff-review). One composer serves
/// both; they used to be two divergent inline prompts.
///
/// Resolves `{ note, park, launch }` (or null on dismiss): `park` holds the
/// ids of open comments the human excluded from this round, `launch` is null
/// for "record only" or `{ interactive, skill }` when the fix round should
/// start right away. `onJump(annId)` closes the composer (keeping the draft)
/// and navigates to a comment in the diff.
function wfComposeChangeRequest({ item, target, annotations, onJump, prefill = "" }) {
  return new Promise((resolve) => {
    const key = draftKey(item.project, item.slug);
    // Live copies: rows can be deleted and un/checked while the dialog is up.
    const included = new Map(annotations.map((a) => [a.id, true]));
    let live = [...annotations];
    const includedAnnotations = () => live.filter((a) => included.get(a.id));
    // A kept draft always wins over a prefill: the prefill is clash's
    // suggestion, the draft is the human's unfinished sentence.
    const kept = draftOf(wfDrafts.get(key));
    const seeded = draftHasContent(wfDrafts.get(key)) ? "" : prefill;
    const changes = [...kept.changes];
    const guidance = { ...kept.guidance };
    let filter = "all";
    let previewing = false;
    const collapsed = new Set();

    const el = (tag, cls, text) => {
      const n = document.createElement(tag);
      if (cls) n.className = cls;
      if (text != null) n.textContent = text;
      return n;
    };
    const btn = (label, cls, title, onclick) => {
      const b = el("button", cls, label);
      b.type = "button";
      if (title) b.title = title;
      if (onclick) b.onclick = onclick;
      return b;
    };

    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = el("div", `dialog-box wf-compose wfc${live.length ? " wfc-wide" : ""}`);

    // ── Header: what this is, which round it becomes.
    const head = el("div", "wfc-head");
    const titleRow = el("div", "wfc-title-row");
    titleRow.append(
      el("span", "wfc-title", target === "plan" ? "Request changes to the plan" : "Request changes"),
      el("span", `wf-chip ${target === "plan" ? "wf-review" : "wf-changes"}`, target === "plan" ? "plan" : "code"),
      el("span", "wf-chip", `round ${(item.meta.iteration || 0) + 1}`)
    );
    head.appendChild(titleRow);
    head.appendChild(el("p", "wfc-intro", composerIntro(target, live.length)));
    const answers = unsentAnswersNote(item).trim();
    if (answers) head.appendChild(el("p", "wfc-note-line", `❓ ${answers}`));
    box.appendChild(head);

    const body = el("div", "wfc-body");
    box.appendChild(body);

    // ── Left: the instructions.
    const main = el("section", "wfc-main");
    body.appendChild(main);
    const mainHead = el("div", "wfc-section-head");
    mainHead.appendChild(el("span", "wfc-section-title", noteCaption(target, live.length)));
    const seg = el("div", "wfc-seg");
    const writeTab = btn("Write", "on", "Edit the note");
    const previewTab = btn("Preview", "", "Exactly what lands in review.md — note, changes, guidance and the comments that ride along");
    seg.append(writeTab, previewTab);
    mainHead.appendChild(seg);
    main.appendChild(mainHead);

    const inserts = el("div", "wfc-inserts");
    const tmplBtn = btn(
      "＋ What / Why / Out of scope",
      "wfc-insert",
      "Insert the three-section scaffold for a thorough request — most rounds are fine as one sentence"
    );
    inserts.appendChild(tmplBtn);
    let findingsBtn = null;
    if (item.hasAgentReview || item.meta.reviewRound) {
      findingsBtn = btn(
        "＋ Review findings…",
        "wfc-insert",
        "Paste an agent review round's findings here, to edit into this round's instructions"
      );
      inserts.appendChild(findingsBtn);
    }
    main.appendChild(inserts);

    let suggest = null;
    if (!seeded && item.lastAgentReview && !draftHasContent(wfDrafts.get(key))) {
      suggest = el("p", "wf-compose-suggest");
      const slink = btn("insert them as your starting point", "wf-compose-suggest-link");
      suggest.append(el("span", null, `${roundLabel(item.lastAgentReview)} left findings — `), slink);
      main.appendChild(suggest);
    }

    const field = el("textarea", "wf-compose-input wfc-input");
    field.rows = live.length ? 9 : 12;
    field.spellcheck = false;
    field.value = kept.text || seeded || "";
    field.placeholder = composerPlaceholder(target, live.length);
    main.appendChild(field);
    if (suggest) {
      suggest.querySelector("button").onclick = () => {
        if (findingsBtn) findingsBtn.onclick();
        suggest.remove();
      };
      field.addEventListener("input", () => {
        if (field.value.trim()) suggest.remove();
      });
    }
    const preview = el("div", "wf-md wf-compose-preview wfc-preview");
    preview.hidden = true;
    main.appendChild(preview);

    // The change list: one line per thing to do, numbered in the note so the
    // agent can report on each.
    const changesWrap = el("div", "wfc-changes");
    main.appendChild(changesWrap);
    const renderChanges = () => {
      changesWrap.innerHTML = "";
      const h = el("div", "wfc-section-head");
      h.appendChild(el("span", "wfc-section-title", "Changes"));
      h.appendChild(el("span", "wfc-hint", changes.length ? `${changes.length} — numbered in the note` : "one line per thing to do, optional"));
      changesWrap.appendChild(h);
      const list = el("ol", "wfc-change-list");
      changes.forEach((c, i) => {
        const li = el("li", "wfc-change");
        const num = el("span", "wfc-change-num", String(i + 1));
        const input = el("input", "wfc-change-text");
        input.type = "text";
        input.value = c;
        input.oninput = () => {
          changes[i] = input.value;
          paintSummary();
        };
        const up = btn("↑", "icon-btn wfc-mini", "Move up", () => {
          if (i === 0) return;
          [changes[i - 1], changes[i]] = [changes[i], changes[i - 1]];
          renderChanges();
        });
        up.disabled = i === 0;
        const rm = btn("✕", "icon-btn wfc-mini danger", "Remove this change", () => {
          changes.splice(i, 1);
          renderChanges();
        });
        li.append(num, input, up, rm);
        list.appendChild(li);
      });
      changesWrap.appendChild(list);
      const add = el("div", "wfc-change-add");
      const input = el("input", "wfc-change-text");
      input.type = "text";
      input.placeholder = "Add a change — e.g. rename the flag to match the API (Enter)";
      const addBtn = btn("＋ Add", "wfc-add-btn", "Add this change to the list");
      const commit = () => {
        const v = input.value.trim();
        if (!v) return;
        changes.push(v);
        renderChanges();
        const next = changesWrap.querySelector(".wfc-change-add input");
        if (next && next.focus) next.focus();
      };
      addBtn.onclick = commit;
      input.onkeydown = (e) => {
        if (e.key === "Enter" && !e.metaKey && !e.ctrlKey) {
          e.preventDefault();
          commit();
        }
      };
      add.append(input, addBtn);
      changesWrap.appendChild(add);
      paintSummary();
    };

    // ── Right: the comments to fix.
    const side = el("section", "wfc-side");
    if (live.length) body.appendChild(side);
    const renderAnnos = () => {
      side.innerHTML = "";
      if (!live.length) {
        side.remove();
        box.classList.remove("wfc-wide");
        paintSummary();
        return;
      }
      const inc = includedAnnotations().length;
      const sh = el("div", "wfc-section-head");
      sh.appendChild(el("span", "wfc-section-title", "Comments to fix"));
      sh.appendChild(el("span", `wf-chip ${inc === live.length ? "wf-done" : "wf-changes"}`, `${inc} of ${live.length}`));
      side.appendChild(sh);
      side.appendChild(
        el(
          "p",
          "wfc-hint wfc-side-hint",
          "Ticked comments go to the agent with this round. Untick one to park it — it stays on the diff for a later round."
        )
      );

      const bar = el("div", "wfc-side-tools");
      const fseg = el("div", "wfc-seg");
      const count = (f) => filterAnnotations(live, f).length;
      for (const [f, label] of [
        ["all", `All ${live.length}`],
        ["you", `Yours ${count("you")}`],
        ["agent", `Agent ${count("agent")}`],
      ]) {
        if (f !== "all" && !count(f)) continue;
        const b = btn(label, filter === f ? "on" : "", null, () => {
          filter = f;
          renderAnnos();
        });
        fseg.appendChild(b);
      }
      bar.appendChild(fseg);
      const shown = filterAnnotations(live, filter);
      bar.appendChild(
        btn("Include all", "wfc-mini-btn", "Send every listed comment with this round", () => {
          for (const a of shown) included.set(a.id, true);
          renderAnnos();
        })
      );
      bar.appendChild(
        btn("Park all", "wfc-mini-btn", "Keep every listed comment for a later round", () => {
          for (const a of shown) included.set(a.id, false);
          renderAnnos();
        })
      );
      side.appendChild(bar);

      const groups = el("div", "wfc-groups");
      for (const g of groupAnnotationsByFile(shown)) {
        const grp = el("div", "wfc-group");
        const gin = g.items.filter((a) => included.get(a.id)).length;
        const gh = btn("", "wfc-group-head", collapsed.has(g.file) ? "Show this file's comments" : "Hide this file's comments");
        gh.innerHTML =
          `<span class="wfc-caret">${collapsed.has(g.file) ? "▸" : "▾"}</span>` +
          `<span class="wfc-file">${escapeHtml(g.file)}</span>` +
          `<span class="wfc-group-count">${gin}/${g.items.length}</span>`;
        gh.onclick = () => {
          if (collapsed.has(g.file)) collapsed.delete(g.file);
          else collapsed.add(g.file);
          renderAnnos();
        };
        grp.appendChild(gh);
        if (!collapsed.has(g.file)) for (const a of g.items) grp.appendChild(annoCard(a));
        groups.appendChild(grp);
      }
      side.appendChild(groups);
      paintSummary();
    };

    function annoCard(a) {
      const on = !!included.get(a.id);
      const card = el("div", `wfc-anno${on ? "" : " parked"}`);
      const top = el("div", "wfc-anno-top");
      const tick = el("label", "wfc-tick");
      const cb = el("input");
      cb.type = "checkbox";
      cb.checked = on;
      cb.title = "Send this comment with the round (unticked = park it for a later round)";
      cb.onchange = () => {
        included.set(a.id, cb.checked);
        renderAnnos();
      };
      tick.append(cb, el("span", "wfc-line", `L${a.line}`));
      top.appendChild(tick);
      const who = annotationAuthor(a);
      top.appendChild(el("span", `wf-chip ${who === "agent" ? "wf-pr" : "wf-review"}`, who === "agent" ? "agent" : "you"));
      const conf = wfConfidenceBadge(annotationConfidence(a));
      if (conf) top.appendChild(conf);
      if (!on) top.appendChild(el("span", "wfc-parked", "parked"));
      top.appendChild(el("span", "spacer"));
      const hasGuide = !!(guidance[a.id] || "").trim();
      const guideBtn = btn(hasGuide ? "✎ How to fix" : "＋ How to fix", "wfc-mini-btn", "Tell the agent how you want this one fixed — added to the note", () => {
        guidance[a.id] = guidance[a.id] || "";
        card.classList.add("guiding");
        const g = card.querySelector(".wfc-guide");
        if (g && g.focus) g.focus();
      });
      const jump = btn("↗", "icon-btn wfc-mini", "Show this comment in the diff (the dialog closes; everything here is kept as a draft)", () => {
        keepDraft();
        done(null);
        if (onJump) onJump(a.id);
      });
      const del = btn("✕", "icon-btn wfc-mini danger", "Delete this comment thread", async () => {
        if (!(await uiConfirm(`Delete the comment on ${a.file}:${a.line}?`, "Delete"))) return;
        try {
          await invoke("delete_workflow_annotation", { project: item.project, slug: item.slug, id: a.id });
          live = live.filter((x) => x.id !== a.id);
          included.delete(a.id);
          delete guidance[a.id];
          renderAnnos();
        } catch (e) {
          uiAlert(`Delete failed: ${e}`);
        }
      });
      top.append(guideBtn, jump, del);
      card.appendChild(top);
      const text = el("div", "wfc-anno-body", (a.body || "").trim() || "(no text)");
      text.title = "Click to expand";
      text.onclick = () => text.classList.toggle("open");
      card.appendChild(text);
      if ((a.lineContent || "").trim()) card.appendChild(el("code", "wfc-anno-code", a.lineContent.trim()));
      const guide = el("textarea", "wfc-guide");
      guide.rows = 2;
      guide.placeholder = "How should this be fixed? (goes to the agent under “On the comments”)";
      guide.value = guidance[a.id] || "";
      guide.oninput = () => {
        guidance[a.id] = guide.value;
        paintSummary();
      };
      if (hasGuide || guidance[a.id] !== undefined) card.classList.add("guiding");
      card.appendChild(guide);
      return card;
    }

    // ── Footer: what happens after, what will be sent, send.
    const foot = el("div", "wfc-foot");
    box.appendChild(foot);
    const nextRow = el("div", "wfc-next");
    nextRow.appendChild(el("span", "wfc-section-title", "Then"));
    const nseg = el("div", "wfc-seg");
    const recordTab = btn("Record only", "on", "Record the round; launch the agent later from the action bar");
    const launchTab = btn("Record & launch the fix round", "", "Record the round and start the agent right away");
    nseg.append(recordTab, launchTab);
    nextRow.appendChild(nseg);
    foot.appendChild(nextRow);
    let launching = false;
    const launchRow = el("div", "wfc-launch");
    launchRow.hidden = true;
    const field2 = (label, control) => {
      const l = el("label", "wfc-field");
      l.append(el("span", "wfc-field-label", label), control);
      return l;
    };
    const interactionSel = el("select");
    interactionSel.title = "How the round runs — the agent asks in-session when you leave it on 'ask'";
    for (const [v, l] of [
      ["ask", "Ask me when it starts"],
      ["interactive", "Interactive"],
      ["autonomous", "Autonomous"],
    ]) {
      const o = el("option", null, l);
      o.value = v;
      interactionSel.appendChild(o);
    }
    const skillInput = el("input");
    skillInput.type = "text";
    skillInput.placeholder = "clash-workflow";
    skillInput.spellcheck = false;
    skillInput.title =
      "Executor skill for this round. Leave empty for clash-workflow; a custom skill must honor the same file contract (docs/workflows.md).";
    const agentSel = wfAgentSelect(item);
    launchRow.append(field2("Agent", agentSel), field2("Mode", interactionSel), field2("Skill", skillInput));
    foot.appendChild(launchRow);

    const error = el("p", "wf-compose-error");
    error.hidden = true;
    foot.appendChild(error);
    const footRow = el("div", "wfc-foot-row");
    const summary = el("p", "wfc-summary");
    const actions = el("div", "modal-actions");
    const cancel = btn("Cancel", "", "Close — everything typed here is kept as a draft");
    const send = btn(submitLabel(false), "primary", "⌘↵");
    actions.append(cancel, send);
    footRow.append(summary, actions);
    foot.appendChild(footRow);

    function paintSummary() {
      const guided = includedAnnotations().filter((a) => (guidance[a.id] || "").trim()).length;
      summary.textContent = composerSummary({
        text: field.value,
        changes,
        included: includedAnnotations().length,
        total: live.length,
        guided,
      });
    }
    const setLaunch = (on) => {
      launching = on;
      recordTab.classList.toggle("on", !on);
      launchTab.classList.toggle("on", on);
      launchRow.hidden = !on;
      send.textContent = submitLabel(on);
    };
    recordTab.onclick = () => setLaunch(false);
    launchTab.onclick = () => setLaunch(true);

    const composed = () =>
      composeChangeNote({ text: field.value, changes, guidance, annotations: includedAnnotations() });
    const showPreview = (on) => {
      previewing = on;
      writeTab.classList.toggle("on", !on);
      previewTab.classList.toggle("on", on);
      field.hidden = on;
      changesWrap.hidden = on;
      inserts.hidden = on;
      preview.hidden = !on;
      if (on) {
        const note = composed();
        const annos = annotationsMarkdown(includedAnnotations());
        const full = note + (annos ? `${note ? "\n\n" : ""}### Open annotations\n\n${annos}` : "");
        renderMarkdown(preview, full || "_(nothing to send yet)_");
      } else field.focus();
    };
    writeTab.onclick = () => showPreview(false);
    previewTab.onclick = () => showPreview(true);
    field.addEventListener("input", paintSummary);

    tmplBtn.onclick = () => {
      const tmpl = changeRequestTemplate(target);
      // Prepend rather than replace — never destroy what is already typed.
      field.value = field.value.trim() ? `${tmpl}\n${field.value}` : tmpl;
      if (previewing) showPreview(false);
      field.focus();
      field.setSelectionRange(0, 0);
      paintSummary();
    };
    if (findingsBtn) {
      findingsBtn.onclick = async () => {
        let md = "";
        try {
          md = await invoke("get_workflow_doc", { project: item.project, slug: item.slug, doc: "agent-review.md" });
        } catch (e) {
          dlog(`insert findings failed: ${e}`);
        }
        const rounds = agentReviewRounds(md);
        if (!rounds.length) {
          flashToast("No agent review rounds to insert from");
          return;
        }
        // Picked by *index*, not by number: numbers restart per target, so
        // "Review 1" can name two different rounds in one file.
        let index = rounds.length - 1;
        if (rounds.length > 1) {
          const picked = await uiChoice({
            message: "Insert which review round's findings?",
            choices: [...rounds].reverse().map((r, i) => {
              const tally = confidenceTally(findingConfidenceCounts((roundFindingsAt(md, r.index) || {}).text));
              return {
                label: `${roundLabel(r)}${r.heading ? ` — ${r.heading}` : ""}` + (tally ? ` · ${tally} confidence` : ""),
                value: String(r.index),
                primary: i === 0,
              };
            }),
          });
          if (!picked) return;
          index = Number(picked);
        }
        const found = roundFindingsAt(md, index);
        if (!found) {
          flashToast(`${roundLabel(rounds[index])} has no findings to insert`);
          return;
        }
        // Append rather than replace — the note frames the findings.
        field.value = field.value.trim() ? `${field.value.replace(/\s+$/, "")}\n\n${found.text}\n` : `${found.text}\n`;
        if (previewing) showPreview(false);
        field.focus();
        field.setSelectionRange(field.value.length, field.value.length);
        paintSummary();
      };
    }

    const done = (value) => {
      backdrop.remove();
      resolve(value);
      if (typeof fitAll === "function") fitAll();
    };
    const keepDraft = () => {
      const d = { text: field.value, changes: changes.filter((c) => (c || "").trim()), guidance };
      if (draftHasContent(d)) wfDrafts.set(key, d);
      else wfDrafts.delete(key);
    };
    const dismiss = () => {
      keepDraft();
      done(null);
    };
    const submit = () => {
      const note = composed().trim();
      const check = canSubmitChangeRequest({ note, openCount: includedAnnotations().length, target });
      if (!check.ok) {
        error.textContent = check.reason;
        error.hidden = false;
        field.focus();
        return;
      }
      // Kept until the round is recorded: a refused request must not cost
      // the note. The caller clears it on success.
      keepDraft();
      done({
        clearDraft: () => wfDrafts.delete(key),
        note,
        park: live.filter((a) => !included.get(a.id)).map((a) => a.id),
        launch: launching
          ? {
              interactive: interactiveParam(interactionSel.value),
              skill: skillInput.value.trim() || null,
              agent: agentSel.value,
            }
          : null,
      });
    };

    cancel.onclick = dismiss;
    send.onclick = submit;
    wireBackdropDismiss(backdrop, dismiss);
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") dismiss();
      // Enter types a newline; ⌘/Ctrl+Enter sends — the multiline uiDialog's
      // contract, so the muscle memory carries over.
      if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        submit();
      }
    });

    renderChanges();
    renderAnnos();
    backdrop.appendChild(box);
    if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
    document.body.appendChild(backdrop);
    setTimeout(() => {
      field.focus();
      // Cursor at the end, so a restored draft is continued rather than overwritten.
      field.setSelectionRange(field.value.length, field.value.length);
    }, 0);
  });
}

/// Fetch the open annotations for an item, so the composer can show them.
/// Failure is non-fatal: the composer still opens, just without the list.
async function wfOpenAnnotations(item) {
  try {
    const file = await invoke("get_workflow_annotations", {
      project: item.project,
      slug: item.slug,
    });
    const all = (file && file.annotations) || [];
    return all.filter((a) => a.status === "open");
  } catch (e) {
    dlog(`wfOpenAnnotations failed: ${e}`);
    return [];
  }
}

/// PR-button degradation: gh missing/unauthenticated disables PR flows with
/// a setup hint instead of a hard failure.
function wfGhHint(e) {
  const msg = String(e);
  if (msg.startsWith("gh-unavailable:"))
    return "GitHub CLI (gh) is not installed — `brew install gh`, then retry.";
  if (msg.startsWith("gh-unauthenticated:"))
    return "gh is not authenticated — run `gh auth login`, then retry.";
  if (msg.startsWith("forge-unsupported:"))
    return (
      "This repository's forge isn't supported for PR features — " +
      "Settings → Workflows → Forge can force GitHub if the detection is wrong."
    );
  return null;
}

/// Action bar — per-status primary/secondary actions. The Mark-ready confirm
/// IS the validation act (there is deliberately no separate 'validated'
/// state).
function renderWfActions(bar, root, item) {
  bar.innerHTML = "";
  const st = item.meta.status;
  // A finished review round nobody has acted on yet. While one is waiting,
  // *applying* it is the default action and the stage's own approve is
  // demoted — approving over the top of an unread review should take a
  // deliberate click.
  // A round that judged its own findings not worth applying is not a reason to
  // demote the stage's approve — there is nothing waiting to be done.
  const pendingRound = pendingReviewRound(item);
  // A check run whose findings wait for you counts the same way.
  const runApply = item.run && item.run.apply;
  const reviewPending =
    (!!pendingRound && pendingRound.apply !== false) ||
    !!(runApply && runApply.state === "pending" && !runApply.auto);
  // Three labeled zones instead of one undifferentiated row: actions ON the
  // current step's artifact (reviews, explain, open things — nothing moves),
  // the decisions that ADVANCE the pipeline, and item-lifecycle actions.
  // Mixed together, "which button moves this forward?" was a guessing game.
  const zones = {};
  // The captions carry the *rule* of the zone, not just its name: "which of
  // these moves the item?" was still a guess when they read "This step" and
  // "Continue" — three words each answers it before any button is read.
  for (const [key, label, why] of [
    ["step", "This step · stays here", "Work on the current stage — none of these moves the item"],
    ["advance", "Continue · moves the item", "The decisions that move this item to its next stage"],
    ["item", "Item · back, park, share", "The item as a whole: send it back a stage, park it, share it"],
  ]) {
    const g = document.createElement("div");
    g.className = `wf-actions-group wf-actions-${key}`;
    g.title = why;
    const cap = document.createElement("span");
    cap.className = "wf-actions-caption";
    cap.textContent = label;
    g.appendChild(cap);
    const btns = document.createElement("span");
    btns.className = "wf-actions-btns";
    g.appendChild(btns);
    bar.appendChild(g);
    zones[key] = { group: g, btns };
  }
  // A multi-wave item is approved wave by wave: its own approvals wait
  // until no wave remains (the last waves are approved by the same click —
  // see wfTransition).
  const holdApproval = wavesHoldApproval(item);
  const FINAL_ACTS = new Set(["approve-done", "approve-pr-draft", "mark-done"]);
  // `act` names the action for the next-step recommender (wf-next.js); an
  // action without one is never recommended.
  const add = (label, cls, fn, title = "", zone = "advance", act = "") => {
    const b = document.createElement("button");
    if (holdApproval && FINAL_ACTS.has(act)) return b;
    b.textContent = label;
    if (cls) b.className = cls;
    if (title) b.title = title;
    if (act) b.dataset.act = act;
    // Wrapped centrally rather than per-handler so a *new* action cannot ship
    // without feedback: a sync handler settles before paint and never shows the
    // spinner, an async one shows it for exactly as long as it runs. A human
    // click also hands the item back from autopilot's step budget.
    // `fn` gets the click: a handler that opens a menu must stop it, or the
    // same click reaches the document listener that closes every menu.
    b.onclick = (ev) => {
      if (item.autopilotSteps)
        invoke("workflow_run_reset_autopilot", { project: item.project, slug: item.slug }).catch(
          () => {}
        );
      return busyButton(b, () => fn(ev));
    };
    zones[zone].btns.appendChild(b);
    return b;
  };
  // A line of guidance among the buttons, for a decision the bar cannot offer.
  const note = (text, zone = "advance") => {
    const s = document.createElement("span");
    s.className = "wf-actions-note wf-waves-issue";
    s.textContent = text;
    zones[zone].btns.appendChild(s);
  };
  // The waves of a multi-wave item, at every parked code stage: sign off the
  // round in review (and start the next), or start the next when nothing
  // waits. Wave approvals come before the stage's own. An unreadable
  // waves.json holds the item's approvals (the backend still counts its waves
  // as open), so the bar says why and how to repair it.
  const waveButtons = () => {
    const issue = wavesIssueGuidance(item);
    if (issue) {
      note(issue);
      return;
    }
    const wv = waveBarState(item);
    if (!wv) return;
    if (wv.kind === "approve-last") {
      // The item's own approvals sign these off on the way, but that is not
      // obvious from "Mark PR ready" or a merge: the sign-off is a button too.
      add(
        `✓ Sign off ${waveList(wv.review)}`,
        reviewPending ? "" : "primary",
        () => wfApproveWaves(item, root, { next: false }),
        `Seal the work of ${waveList(wv.review)} — the last waves; the item closes only once every wave is signed off`,
        "advance",
        "approve-waves"
      );
    } else if (wv.kind === "approve") {
      add(
        `✓ Sign off ${waveList(wv.review)} → next waves…`,
        reviewPending ? "" : "primary",
        () => wfApproveWaves(item, root),
        `Seal the work of ${waveList(wv.review)} and pick the waves that start next — ${wv.text}`,
        "advance",
        "approve-waves"
      );
      add(
        `✓ Sign off ${waveList(wv.review)} only`,
        "",
        () => wfApproveWaves(item, root, { next: false }),
        "Approve these waves and start nothing yet",
        "advance"
      );
    } else if (wv.kind === "start") {
      add(
        "▶ Start next waves…",
        reviewPending ? "" : "primary",
        () => wfStartWaves(item, root),
        `Pick the next waves — ready: ${waveList(wv.ready)}. Compatible ones can run in parallel. Spends tokens.`,
        "advance",
        "start-waves"
      );
    }
  };
  // Empty zones vanish at the end of the render (see the tail of this fn).
  const abandon = () =>
    add(
      "Abandon",
      "",
      async () => {
        if (
          !(await uiConfirm(`Abandon "${item.meta.title || item.slug}"? The files stay on disk.`))
        )
          return;
        wfTransition(item, root, "abandoned");
      },
      "Park this item — nothing is deleted, and Reopen brings it back",
      "item"
    );

  // One flow for both targets: it snapshots the iteration (diff + plan +
  // annotations) into history/ and bumps the counter, so every change round
  // has a before/after — a plan revision used to leave no trace of what it
  // changed. The composer decides the round's whole shape: which comments
  // ride along (unchecked ones are parked), and whether the fix round
  // launches immediately (with interaction mode + optional skill override).
  const requestChanges = (target = "diff", prefill = "") =>
    wfRequestChanges(item, root, target, prefill);

  // Apply a finished review round in one click.
  //
  // The mechanism is deliberately the same one "Request changes" uses — record
  // a change round (which freezes the current plan as a version and appends
  // the note to review.md), then launch the agent to carry it out. What
  // changes is who writes the note: the round's own findings do. A review that
  // only takes effect once the human retypes it reads as a review that
  // evaporated, which is exactly how this felt before the button existed.
  //
  // Both ways out stay available in one dialog: apply as it stands, or open
  // the composer pre-filled and say something of your own first.
  const applyReview = async () => {
    const round = pendingReviewRound(item);
    if (!round) return;
    const isPlan = item.meta.status === "plan-review";
    const target = isPlan ? "plan" : "diff";
    const note = await wfApplyReviewNoteFor(item, round, target);
    const what = isPlan ? "the plan" : "the code";
    const pick = await uiChoice({
      message: `Apply agent review round ${round.round} to ${what}?`,
      detail:
        `The round's findings become iteration ${(item.meta.iteration || 0) + 1}'s instructions, ` +
        `and an agent session applies them (spends tokens). ` +
        (isPlan
          ? "The current plan is frozen as a version first, so the Plan tab can show exactly what the round changed. "
          : "The current diff is frozen first, so the Timeline keeps what you reviewed. ") +
        `The item comes back to ${isPlan ? "plan review" : "diff review"} when it is done.`,
      choices: [
        { label: "Apply now", value: "go", primary: true },
        { label: "Edit the note first…", value: "edit" },
      ],
    });
    if (!pick) return;
    if (pick === "edit") return requestChanges(target, note);
    const failed = (e) => uiAlert(`Apply review failed: ${e}`);
    try {
      await wfRecordAndRevise(item, root, note);
    } catch (e) {
      const retry = (fresh) => wfRecordAndRevise(fresh, root, note).catch(failed);
      if (!(await wfWorktreeRecovery(item, e, retry))) failed(e);
    }
  };

  // Offered at every decision state while a round is waiting to be acted on.
  // Primary there, and the pipeline's own "approve" is demoted while it is:
  // you asked for a review, it came back with findings, so acting on them is
  // the default — approving over the top of an unread review should be a
  // deliberate click, not the one your hand is already on.
  const applyReviewButton = () => {
    const round = pendingReviewRound(item);
    if (!round || !WF_REVIEWABLE.has(item.meta.status)) return;
    const isPlan = item.meta.status === "plan-review";
    // The round's own call rides the label: it either found work worth a round
    // or it didn't, and that is the single most useful thing to know before
    // spending tokens on one.
    const says =
      round.apply === true ? " · recommended" : round.apply === false ? " · not needed" : "";
    add(
      `↻ Apply ${roundLabel(round).toLowerCase()} → ${isPlan ? "revise plan" : "fix round"}${says}`,
      round.apply === false ? "" : "primary",
      () => applyReview(),
      (round.apply === true
        ? `Round ${round.round} recommends applying${round.applyReason ? `: ${round.applyReason}` : ""}. `
        : round.apply === false
          ? `Round ${round.round} says this is not worth a round${
              round.applyReason ? `: ${round.applyReason}` : ""
            }. You can still apply it. `
          : "") +
        `Turns the findings into the next round's instructions and launches the agent — ` +
        `${isPlan ? "the plan is versioned" : "the diff is frozen"} first, and you can edit the note before it goes`,
      "advance",
      "apply-review"
    );
  };

  // Offered wherever a PR and a finished round coexist: sharing an existing
  // round must never cost a new one.
  const postRoundButton = () => {
    // Any PR will do: a linked-only item's reviewers are reviewers.
    const prs = itemPrs(item.meta);
    if (!item.lastAgentReview || !prs.length) return;
    add(
      `↗ Post round ${item.lastAgentReview.round} to PR${prScopeSuffix(prs, "post")}`,
      "",
      () => publishWfReview(item),
      prs.length > 1
        ? `Post the latest agent review round as one comment — the click asks which of this item's ${prs.length} pull requests it goes to: any of them, or all. No agent, no tokens.`
        : "Post the latest agent review round to the pull request as one comment — no agent, no tokens",
      "step"
    );
  };

  // Every agent pass that judges or explains this item without moving it —
  // the stage's review (which may end in a verdict on the PR), plan vs
  // changes, the explanations, answering PR comments — goes through one launcher. `🔍 Check…` runs
  // any subset as one check run, whose findings become one change round; `▾`
  // runs one pass on its own. Catalogue and gates: wf-checks.js. The run:
  // run.json, see docs/workflows.md → Check runs.
  const checkButtons = () => {
    const ctx = wfChecksCtx(item);
    if (ctx.canReview && !item.run) {
      add(
        "🔍 Check…",
        "",
        () => wfComposeChecks(item),
        "Pick the agent checks to run on this iteration — any subset. Explanations run alongside, the rest one after another, and their findings become one change round. Spends tokens.",
        "step",
        "checks"
      );
    }
    const solo = wfSoloChecks(item, root, ctx);
    if (!solo.length) return;
    // A bare ▾ only reads as "more checks" beside 🔍 Check…; on its own (a
    // run in flight, an agent at work) it says what it opens.
    const beside = ctx.canReview && !item.run;
    const menu = add(
      beside ? "▾" : "Run one check ▾",
      beside ? "wf-caret-btn" : "",
      (ev) => {
        ev.stopPropagation(); // the same click would bubble to hideContextMenu
        const r = menu.getBoundingClientRect();
        showContextMenu(r.left, r.bottom + 2, solo);
      },
      item.run
        ? "A check run is in flight — an explanation can still run alongside it"
        : "Run one check on its own, with its own options",
      "step"
    );
  };

  // An explainer runs alongside whatever else the item is doing, so a running
  // one shows as its own button: open its session, or stop tracking it.
  const explainRunning = () => {
    for (const [target, what] of [
      ["explain-plan", "plan"],
      ["explain-diff", "changes"],
    ]) {
      const running = runningExplainer(item, target);
      if (!running) continue;
      add(
        `◫ Explaining ${what}… · open`,
        "",
        () => openSession(wfSid(item, running.sessionId)),
        `An agent is writing the ${what} explanation alongside this item's other work — open its session. The tab updates when it finishes.`,
        "step"
      );
      add(
        "✕",
        "",
        () => endWfExplainer(item, root, target),
        "Stop tracking this explanation round (its session is left alone) — use it when the session will never finish, then launch a fresh one",
        "step"
      );
    }
  };

  // The item's PRs are one set: multi-repo work means the primary is just one
  // of them — or absent entirely (this repo merges without a PR while the
  // linked ones exist). Offered wherever the item HAS PRs; gating it on
  // `meta.pr` stranded linked-only items with no way to open anything.
  const openPrsButton = (style = "") => {
    if (!itemPrs(item.meta).length) return;
    add(
      wfOpenPrLabel(item),
      style,
      () => openWorkflowPr(item),
      itemPrs(item.meta).length > 1
        ? "Open this item's pull requests in the browser panel — the click asks which of them; all are pre-selected"
        : "Open this item's pull request in the browser panel",
      "step",
      "open-prs"
    );
  };

  // Multi-repo work lands as several PRs (backend + frontend + contracts);
  // linking the others makes the item track/refresh/open all of them. The
  // linked list never drives status — that stays the primary PR's job.
  const linkPrButton = () => {
    if (!["diff-review", "pr-draft", "pr-ready"].includes(st)) return;
    add(
      "🔗 Link a PR…",
      "",
      async () => {
        const url = await uiPrompt(
          "PR URL in another repository — this item will track it alongside its own PR:"
        );
        if (!url || !url.trim()) return;
        try {
          await invoke("attach_workflow_linked_pr", {
            project: item.project,
            slug: item.slug,
            url: url.trim(),
          });
          flashToast("PR linked");
          await refreshWorkflows();
          buildWorkflowView(root, item.project, item.slug);
        } catch (e) {
          uiAlert(`Link failed: ${e}`);
        }
      },
      "Track a pull request from another repository on this item — multi-repo work lands as several PRs, and Open PRs opens them all",
      "step"
    );
  };

  // The agent's open questions, at every stage parked on you: answered here,
  // the answers ride into the next round. `decisions` makes it recommendable.
  const openDecisionCount = openDecisions(item).length;
  if (openDecisionCount && DECISION_STAGES.includes(st)) {
    add(
      `❓ Decisions (${openDecisionCount})`,
      "",
      () => {
        const ts = wfTabState.get(wfKey(item.project, item.slug));
        if (ts) ts.subView = "decisions";
        buildWorkflowView(root, item.project, item.slug);
      },
      "The workflow agent asked questions only you can answer — answer them before the next round, which applies your answers",
      "step",
      "decisions"
    );
  }

  switch (st) {
    case "draft":
      add(
        "▶ Start planning",
        "primary",
        () => launchWfAgent(item, "plan", root),
        "Spend tokens: launch an agent session that explores the repo and writes plan.md, then hands it back for your review",
        "advance",
        "start-planning"
      );
      abandon();
      break;

    case "reviewing": {
      // Gated: no Approve while a round is in flight. The only ways out are the
      // agent finishing, ending the round, or abandoning the item.
      const r = item.meta.review || {};
      const via = r.returnStatus ? wfStatusInfo(r.returnStatus).label : "where it started";
      if (item.agentResumable) {
        add("▶ Resume reviewer", "primary", () => openSession(wfSid(item, item.meta.sessionId)),
          "The reviewer was stopped — resume its session where it left off", "step",
          "open-session");
      } else if (item.agentAlive === false) {
        add("⚠ End review round", "primary", () => cancelWfReview(item, root),
          "The reviewer session is gone — unlock the item", "step", "end-round");
      } else if (item.meta.sessionId) {
        add("Open review session", "primary", () => openSession(wfSid(item, item.meta.sessionId)),
          `Review round ${r.round || 1} — ${r.depth || "standard"} ${r.target || ""}`.trim(), "step",
          "open-session");
      }
      add("End round", "", () => cancelWfReview(item, root), `Returns the item to ${via}`, "step");
      abandon();
      break;
    }

    case "planning":
    case "implementing":
      if (item.agentResumable) {
        add(
          "▶ Resume agent",
          "primary",
          () => openSession(wfSid(item, item.meta.sessionId)),
          "The agent was stopped — resume its conversation where it left off",
          "step",
          "open-session"
        );
      }
      if (item.agentAlive === false) {
        add(
          "⚠ Relaunch agent",
          item.agentResumable ? "" : "primary",
          () =>
            launchWfAgent(
              item,
              // The same phase, which is why clash records it: at
              // `implementing` the status cannot say whether the round was a
              // plan revision or a code round. Items mid-round across the
              // upgrade have no record, and `implement` is the safer guess
              // for them — an item only reaches `implementing` with an
              // approved plan, and the phase that cannot rewind the pipeline
              // fails visibly (code work from a plan note) instead of
              // silently (a rewritten plan and a PR left as it was).
              recordedPhase(item.meta, st === "planning" ? "plan" : "implement"),
              root
            ),
          item.agentResumable
            ? "Start over: spend tokens on a fresh session on the same phase — the stopped one's conversation is not carried over"
            : "The recorded agent session is gone — spend tokens to start a fresh one on the same phase",
          "step",
          "relaunch"
        );
      } else if (item.meta.sessionId) {
        add(
          "Open agent session",
          "primary",
          () => openSession(wfSid(item, item.meta.sessionId)),
          "Open the running agent's terminal — watch it work or answer its questions",
          "step",
          "open-session"
        );
      }
      abandon();
      break;

    case "plan-review":
      applyReviewButton();
      // An unreadable waves.json cannot be approved: only a change request
      // can repair it, so that is the one decision on offer.
      if (wavesIssue(item)) {
        note(wavesIssueGuidance(item));
        add(
          "✎ Request changes…",
          "primary",
          () => requestChanges("plan"),
          "Say what should change — the planner repairs waves.json in the next round, and the current plan is frozen as a version first",
          "advance",
          "request-changes"
        );
        abandon();
        break;
      }
      // Every wave signed off: nothing to pick, the plan is approved as usual.
      if (waveBoard(item) && !waveSummary(item).allDone) {
        add(
          "✓ Approve plan → start waves…",
          reviewPending ? "" : "primary",
          () => wfStartWaves(item, root, { message: "Approve the plan and start which waves?" }),
          `Accept plan.md and its ${waveSummary(item).total} waves, and pick the first ones to implement — spends tokens`,
          "advance",
          "approve-plan"
        );
        add(
          "✎ Request changes…",
          "",
          () => requestChanges("plan"),
          "Say what should change in your own words — your note becomes the next round's instructions, and the current plan is frozen as a version first",
          "advance",
          "request-changes"
        );
        abandon();
        break;
      }
      add(
        "✓ Approve plan → implement",
        reviewPending ? "" : "primary",
        async () => {
          if (!(await uiConfirm("Approve this plan and move to implementation?", "Approve")))
            return;
          if (!(await wfTransition(item, root, "implementing"))) return;
          const go = await uiChoice({
            message: "Launch the implementation agent now?",
            choices: [{ label: "Launch agent", value: "go", primary: true }],
          });
          const fresh = wfItem(item.project, item.slug) || item;
          if (go === "go") launchWfAgent(fresh, "implement", root);
        },
        "Accept plan.md as written — the item moves to implementation (you choose whether to launch the agent right away)",
        "advance",
        "approve-plan"
      );
      add(
        "✎ Request changes…",
        "",
        () => requestChanges("plan"),
        "Say what should change in your own words — your note becomes the next round's instructions, and the current plan is frozen as a version first",
        "advance",
        "request-changes"
      );
      abandon();
      break;

    case "changes-requested":
      // A review-only item reaches this state without any agent having run
      // yet, so "relaunch" would be a lie on its first round.
      add(
        item.meta.sessionId ? "▶ Relaunch agent" : "▶ Launch agent",
        "primary",
        // The phase the request-changes call queued. This status says a round
        // is waiting without saying which artifact it is about, so it is read,
        // not derived — `revise` for an item that predates the field, which is
        // what it would have been launched on anyway.
        () => launchWfAgent(item, recordedPhase(item.meta, "revise"), root),
        "Spend tokens: launch the agent to apply the requested changes — it reads your latest note and every open annotation",
        "advance",
        "launch-round"
      );
      // Multi-repo items keep their PRs relevant mid-round (the fix round
      // pushes to them) — keep them one click away while composing.
      openPrsButton();
      abandon();
      break;

    case "diff-review": {
      // Approval at diff-review means one thing: the human is satisfied with
      // the diff. What happens *next* is their choice, so a draft PR is never a
      // precondition — it used to be, and for anyone who merges straight to
      // their default branch that made the only primary action a dead end.
      //
      // `→ done` is therefore always offered. The PR path stays primary only
      // when clash already knows about a PR (the item is evidently in a PR
      // flow); otherwise it is an opt-in secondary.
      const openWarning = () =>
        item.openAnnotations > 0
          ? ` ${item.openAnnotations} comment${item.openAnnotations > 1 ? "s are" : " is"} still open.`
          : "";
      const hasPr = !!(item.meta.pr && item.meta.pr.url);

      applyReviewButton();
      waveButtons();

      const approveDone = () =>
        add(
          "✓ Approve → done",
          hasPr || reviewPending ? "" : "primary",
          async () => {
            if (
              !(await uiConfirm(`Approve this diff and close the item?${openWarning()}`, "Approve"))
            )
              return;
            wfTransition(item, root, "done");
          },
          "Accept the diff as it stands and close the item — no PR required",
          "advance",
          "approve-done"
        );

      if (hasPr) {
        // Review-only items track a PR clash doesn't own, so there is no
        // draft-PR ceremony to advance into — only the full pipeline has one.
        if (!wfIsReviewOnly(item)) {
          add(
            "✓ Approve → PR draft",
            reviewPending ? "" : "primary",
            async () => {
              if (!(await uiConfirm(`Approve these changes?${openWarning()}`, "Approve"))) return;
              wfTransition(item, root, "pr-draft");
            },
            "Accept the diff and move to the PR stage — the draft PR becomes the thing under validation",
            "advance",
            "approve-pr-draft"
          );
        }
        approveDone();
      } else {
        approveDone();
        // Two ways to open the PR, because the description has two honest price
        // points: clash can transcribe plan.md for free and instantly, or a
        // Claude Code session can read the actual diff and write a real one.
        // Whether that is worth tokens is the human's call, not a default.
        add("Create draft PR…", "", async () => {
          // A workspace item's PRs are in several repositories: its agent
          // opens each from that repository's worktree.
          if (item.repos && item.repos.length) {
            if (
              await uiConfirm(
                "This item spans repositories, so its agent opens the PRs — one per repository (and per wave). It spends tokens. Start it?",
                "Start the agent"
              )
            )
              await launchWfAgent(item, "pr", root);
            return;
          }
          const how = await uiChoice({
            message: "Open a draft PR for this branch?",
            detail:
              "clash writes the description from this item's plan — free and instant. " +
              "The workflow agent reads the real diff and writes a proper one, in the repo's " +
              "PR conventions — spends tokens.",
            choices: [
              { label: "Open it now (from the plan)", value: "now", primary: true },
              { label: "Let the agent write it", value: "agent" },
            ],
          });
          if (!how) return;

          if (how === "agent") {
            // Same launcher as every other phase, so the session is registered,
            // named and status-stamped identically.
            await launchWfAgent(item, "pr", root);
            return;
          }
          const createNow = async (it) => {
            await invoke("workflow_create_pr", {
              project: it.project,
              slug: it.slug,
              title: null,
              body: null,
            });
            flashToast("Draft PR created");
            await refreshWorkflows();
            buildWorkflowView(root, it.project, it.slug);
          };
          try {
            await createNow(item);
          } catch (e) {
            if (await wfStackRecovery(item, e, createNow)) return;
            uiAlert(wfGhHint(e) || `Create PR failed: ${e}`);
          }
        }, "Open a draft PR for this branch — from the plan (free, instant) or written by the workflow agent (reads the real diff, spends tokens); you pick next",
        "advance", "create-pr");
      }
      openPrsButton();
      add(
        "✎ Request changes…",
        "",
        (ev) => requestChanges("diff", wfActPrefill(ev)),
        "Open the change-request composer — your note + the open annotations become the next fix round, and this iteration's diff is frozen into history first",
        "advance",
        "request-changes"
      );
      postRoundButton();
      linkPrButton();
      abandon();
      break;
    }

    case "pr-draft": {
      applyReviewButton();
      waveButtons();
      const prs = itemPrs(item.meta);
      // The primary is already ready-for-review while the item still says
      // draft — flipped on GitHub, or opened non-draft by a PR skill. The poll
      // moves the item within a minute; until then this stage's only forward
      // action (flip a draft) has nothing to flip, and a Continue zone with
      // nothing in it reads as a dead end. So offer the move itself: a status
      // write, no PR change, no tokens.
      const primaryReady = primaryPrReady(prs);
      if (primaryReady) {
        add(
          "✓ PR is ready → PR ready",
          reviewPending ? "" : "primary",
          () => wfTransition(item, root, "pr-ready"),
          "The primary PR is already ready-for-review on GitHub — record that and move the item to PR READY. Nothing changes on the PR; no tokens.",
          "advance",
          "pr-is-ready"
        );
      }
      // Gated on having a *draft* to flip, not on having a primary: a
      // linked-only item's drafts are just as flippable, they simply cannot
      // move the item's status.
      const drafts = prActionCandidates(prs, "markReady");
      if (drafts.length) {
        add(
          `✓ Mark PR ready${prScopeSuffix(prs, "markReady")}`,
          reviewPending || primaryReady ? "" : "primary",
          () => wfMarkPrReady(item, root),
          drafts.length > 1
            ? `Flip drafts to ready-for-review on GitHub — the validation step. This item tracks ${drafts.length} drafts across repositories, so the click asks which of them go up: any subset, or all. Only the primary moves this item to PR READY.`
            : `Flip PR ${drafts[0].number ? `#${drafts[0].number}` : drafts[0].url} from draft to ready-for-review on GitHub — the validation step`,
          "advance",
          "mark-ready"
        );
      }
      if (!wfHasPr(item)) {
        add(
          "Attach PR by URL…",
          drafts.length || primaryReady ? "" : "primary",
          async () => {
            const url = await uiPrompt("GitHub PR URL");
            if (!url || !url.trim()) return;
            try {
              await invoke("attach_workflow_pr", {
                project: item.project,
                slug: item.slug,
                url: url.trim(),
              });
              await refreshWorkflows();
              buildWorkflowView(root, item.project, item.slug);
            } catch (e) {
              uiAlert(`Attach failed: ${e}`);
            }
          },
          "Link an existing GitHub pull request to this item — clash then tracks its state and comments",
          "advance",
          "attach-pr"
        );
      }
      openPrsButton();
      // `pr-draft → done` has always been a legal move; the bar just never
      // offered it, so a PR that landed some other way (squashed by hand,
      // superseded, merged in a repo clash cannot poll) left the item with no
      // way to close. Secondary, like at PR READY: merging is the normal exit.
      add(
        "✓ Mark done",
        "",
        async () => {
          if (!(await uiConfirm("Mark this workflow item as done?", "Done"))) return;
          wfTransition(item, root, "done");
        },
        "Close the item without going through PR READY — a merged PR closes it automatically on the next refresh",
        "advance",
        "mark-done"
      );
      // Review feedback keeps arriving once a PR exists (agent rounds, GitHub
      // review comments) — without this the findings were a dead end here.
      add(
        "✎ Request changes…",
        "",
        (ev) => requestChanges("diff", wfActPrefill(ev)),
        "Open the change-request composer — your note + the open annotations become the next fix round (the agent pushes, so the PR picks up the fixes)",
        "advance",
        "request-changes"
      );
      postRoundButton();
      linkPrButton();
      abandon();
      break;
    }

    case "pr-ready":
      applyReviewButton();
      waveButtons();
      openPrsButton(reviewPending || waveBarState(item) ? "" : "primary");
      add(
        "✓ Mark done",
        "",
        async () => {
          if (!(await uiConfirm("Mark this workflow item as done?", "Done"))) return;
          wfTransition(item, root, "done");
        },
        "Close the item — merged PRs close it automatically on the next refresh",
        "advance",
        "mark-done"
      );
      // Same rationale as pr-draft: a ready PR still gets review comments and
      // agent-round findings; both need a way to become the next fix round.
      add(
        "✎ Request changes…",
        "",
        (ev) => requestChanges("diff", wfActPrefill(ev)),
        "Open the change-request composer — your note + the open annotations become the next fix round (the agent pushes, so the PR picks up the fixes)",
        "advance",
        "request-changes"
      );
      postRoundButton();
      linkPrButton();
      abandon();
      break;

    case "done":
    case "abandoned":
      openPrsButton();
      add(
        "↩ Reopen at diff review",
        "",
        () => wfTransition(item, root, "diff-review"),
        "Bring the item back at the DIFF REVIEW stage — no agent, no tokens. Move to… reopens it at any other stage.",
        "item"
      );
      add(
        "🗑 Remove…",
        "",
        () => wfRemoveItem(item),
        "Delete this item for good — its files and history, and if you tick them its worktree, local branch and agent sessions. The remote branch and PRs stay.",
        "item",
        "remove"
      );
      break;
  }

  // Sharing is stage-independent: a plan is shareable before any code
  // exists, a done item is shareable as a record. Always in the Item zone.
  add(
    "↗ Share…",
    "",
    () => wfShareDialog(item),
    "Compose a share document from this item — copy it, save it as .md/.html, or send it to Slack/Discord. The preview shows exactly what leaves the machine.",
    "item"
  );

  // Outside the switch on purpose: which checks a stage allows is one rule
  // (availablePasses), not a case per stage — per-case calls once left the
  // explanations missing from five of them.
  explainRunning();
  checkButtons();

  // Any agent working on this item — executor, reviewer, explainer — can be
  // stopped here and kept resumable. Without it the only stop was Kill, which
  // unregisters the session the item still records.
  {
    const live = wfLiveAgents(item);
    if (live.length) {
      add(
        live.length > 1 ? `■ Stop agents (${live.length})` : "■ Stop agent",
        "",
        () => wfStopAgents(item, root),
        "Stop this item's running agent — the item stays where it is and the conversation is kept, so Resume picks it up later",
        "step"
      );
    }
  }

  // Any stage, from any stage: one rule (wfAllMoveTargets), outside the
  // switch, so no stage is a one-way street.
  {
    const working = ["planning", "implementing", "reviewing"].includes(st);
    if (wfAllMoveTargetsOf(item).length) {
      add(
        "↩ Move to…",
        "",
        () => wfMoveBack(item, root),
        `${working ? "Stop the agent (its conversation is kept) and move" : "Move"} this item to any other stage — back, forward, done or abandoned. Nothing is deleted or rewritten; no tokens.`,
        "item"
      );
    }
  }

  // Talking about an item is not a change request: a question ("why this
  // order?", "what is left in w2?") gets a session with the item's context
  // that answers rather than acts. Every stage, finished items included.
  add(
    "💬 Discuss…",
    "",
    () => wfDiscuss(item),
    "Open a conversation about this item — an agent with its plan, reviews, waves and PRs in context. It changes nothing unless you ask; decisions go back through Request changes.",
    "step",
    "discuss"
  );
  add(
    "◉ Keepers…",
    "",
    () => wfKeepersFlow(item),
    "Ask a keeper about this item, or have one watch it — woken when an agent hands it back, its CI fails, new PR threads or decisions arrive. A keeper never moves or approves it.",
    "step",
    "keepers"
  );

  // A zone with no buttons would render as a floating caption.

  for (const { group, btns } of Object.values(zones)) {
    if (!btns.childNodes.length) group.remove();
  }

  return wfRenderNextStep(bar, item);
}

/// The next-step strip, and the one owner of which button is primary.
///
/// The per-stage `primary` classes above are the fallback for `assist =
/// off`; otherwise the recommender (wf-next.js) picks among the buttons the
/// bar actually rendered, so the highlight and the strip can never point at
/// something that is not there. Returns the step (autopilot reads it).
/// The live status of the item's recorded agent session, when it is listed.
function wfAgentStatus(item) {
  const sid = item.meta && item.meta.sessionId;
  if (!sid) return "";
  const s = (state.sessions || []).find((x) => x.id === sid || x.id === wfSid(item, sid));
  return s && s.is_running ? String(s.status || "") : "";
}

/// The note the recommender wrote for a suggested ✎ Request changes (a red
/// build, a rebase) — carried on the button as `data-prefill`.
function wfActPrefill(ev) {
  const b = ev && ev.target && ev.target.closest ? ev.target.closest("button") : null;
  return (b && b.dataset.prefill) || "";
}

function wfRenderNextStep(bar, item) {
  // A run in flight is the next step: its strip says where it is and holds
  // its controls, and nothing else is recommended over it.
  if (item.run) {
    bar.prepend(wfRunStrip(item));
    return null;
  }
  if ((state.wfAssist || "suggest") === "off") return null;
  const buttons = [...bar.querySelectorAll("button[data-act]")];
  const ctx = wfChecksCtx(item);
  const step = wfNextStep(item, {
    available: new Set(buttons.map((b) => b.dataset.act)),
    passes: ctx.canReview ? new Set(availablePasses(ctx)) : null,
    pending: pendingReviewRound(item),
    prs: itemPrs(item.meta),
    hasPlan: ctx.hasPlan,
    agentStatus: wfAgentStatus(item),
  });
  if (!step) return null;

  const strip = document.createElement("div");
  strip.className = "wf-next";
  const cap = document.createElement("span");
  cap.className = "wf-actions-caption";
  cap.textContent = state.wfAssist === "autopilot" && step.auto ? "Next · autopilot" : "Suggested next";
  const why = document.createElement("span");
  why.className = "wf-next-why";
  why.textContent = step.reason;

  if (step.kind === "check") {
    // The strip IS the before-launch decision: untick a chip and the run
    // shrinks, no dialog. Options… opens the full checklist with this pick.
    for (const b of bar.querySelectorAll("button.primary")) b.classList.remove("primary");
    const sel = recommendedSelection(step, wfStaleExplanations(item));
    const chips = document.createElement("span");
    chips.className = "wf-next-chips";
    const go = document.createElement("button");
    go.className = "wf-next-go primary";
    const picked = () => sel.filter((p) => p.ticked);
    const sync = () => {
      const on = picked();
      go.disabled = !on.length;
      go.textContent =
        on.length === 1 ? `▶ Run ${passLabel(on[0].id, ctx).toLowerCase()}` : `▶ Run ${on.length} checks`;
    };
    for (const p of sel) {
      const chip = document.createElement("button");
      chip.className = "wf-chip";
      const paint = () => {
        chip.classList.toggle("on", p.ticked);
        chip.setAttribute("aria-pressed", String(p.ticked));
        chip.textContent = `${p.ticked ? "✓ " : ""}${passLabel(p.id, ctx)}`;
      };
      chip.title =
        `${p.reason}${p.reason ? " — " : ""}${passBadge(p.id)}` +
        (passPosts(p.id, p.params) ? ". Starts unticked: it posts on GitHub in your name." : "");
      chip.onclick = () => {
        p.ticked = !p.ticked;
        paint();
        sync();
      };
      paint();
      chips.appendChild(chip);
    }
    go.title = "Run the ticked checks as one check run — spends tokens";
    go.onclick = () =>
      busyButton(go, () =>
        wfStartRun(
          item,
          picked().map((p) =>
            passSpec(
              p.id,
              {
                ...p.params,
                prUrls:
                  p.id === "respond" || p.id === "self-review" || p.params.publish === "verdict"
                    ? wfDefaultPrUrls(item, p.id === "respond" ? "respond" : "selfReview")
                    : [],
              },
              ctx
            )
          ),
          {
            interactive: interactiveParam(item.meta.interactionDefault || "ask"),
            // Never inherited from an earlier composer: a one-click run
            // applies nothing nobody ticked. "Options…" has the checkbox.
            autoApply: false,
          }
        )
      );
    const more = document.createElement("button");
    more.className = "wf-next-more";
    more.textContent = "Options…";
    more.title = "Open the checklist with this pick: depth, focus, PRs, how the rounds run";
    more.onclick = () => wfComposeChecks(item, { preselect: picked().map((p) => p.id) });
    sync();
    strip.append(cap, chips, go, more, why);
  } else {
    const target = buttons.find((b) => b.dataset.act === step.id);
    for (const b of bar.querySelectorAll("button.primary")) b.classList.remove("primary");
    target.classList.add("primary", "wf-next-go");
    if (step.params && step.params.prefill) target.dataset.prefill = step.params.prefill;
    // The suggested button moves into the suggestion, beside its reason —
    // the real button, so its handler, busy state and confirmation are the
    // bar's. A copy doubled every label; leaving it in its zone put the one
    // button that matters wherever its zone happened to sit.
    strip.append(cap, why, target);
  }
  if (step.settled.length) {
    const ok = document.createElement("span");
    ok.className = "wf-next-settled";
    ok.textContent = step.settled.map((t) => `✓ ${t}`).join("  ·  ");
    ok.title = "Checked before this suggestion, in order — each one is already settled";
    strip.appendChild(ok);
  }
  bar.prepend(strip);
  return step;
}

const WF_PASS_GLYPH = { queued: "○", launching: "◌", running: "◌", done: "✓", failed: "✕", skipped: "–" };

/// A check run in flight: one chip per pass, the line that says where it is,
/// and every control it needs — the human's decisions *during* the run.
function wfRunStrip(item) {
  const batch = item.run;
  const ctx = wfChecksCtx(item);
  const sum = runSummary(batch, ctx);
  const strip = document.createElement("div");
  strip.className = "wf-next wf-run";
  const cap = document.createElement("span");
  cap.className = "wf-actions-caption";
  cap.textContent = batch.by === "autopilot" ? "Check run · autopilot" : "Check run";
  const chips = document.createElement("span");
  chips.className = "wf-next-chips";
  for (const r of sum.rows) {
    const chip = document.createElement("span");
    chip.className = `wf-chip state-${r.state}`;
    chip.textContent = `${WF_PASS_GLYPH[r.state] || "?"} ${r.label}`;
    chip.title = r.error ? `${r.state}: ${r.error}` : r.state;
    chips.appendChild(chip);
  }
  const why = document.createElement("span");
  why.className = "wf-next-why";
  why.textContent = sum.text;
  strip.append(cap, chips, why);

  const btn = (label, cls, title, fn) => {
    const b = document.createElement("button");
    b.textContent = label;
    if (cls) b.className = cls;
    b.title = title;
    b.onclick = () => busyButton(b, fn);
    strip.appendChild(b);
    return b;
  };
  const control = (c) => wfRunControl(item, batch.id, c);
  const running = batch.passes.find(
    (p) => p.sessionId && ["launching", "running"].includes(p.state)
  );
  if (running)
    btn("Open session", "", "Open the running check's session", () =>
      openSession(wfSid(item, running.sessionId))
    );
  if (sum.canStop) {
    btn("Skip next", "", `Skip ${sum.next.label.toLowerCase()} — the rest still run`, () =>
      control({ op: "skip", pass: sum.next.index })
    );
    btn("Stop after this one", "", "Let the running check finish, skip the rest", () => control({ op: "stop" }));
  }
  for (const f of sum.failed) {
    btn(`↻ Retry ${f.label.toLowerCase()}`, "primary", f.error || "Launch it again", () =>
      control({ op: "retry", pass: f.index })
    );
    btn(`Skip ${f.label.toLowerCase()}`, "", "Carry on without it", () => control({ op: "skip", pass: f.index }));
  }
  if (sum.apply.state === "pending" && !sum.apply.auto) {
    const n = (sum.apply.keys || []).length;
    btn(
      `↻ Apply ${n === 1 ? "the findings" : `${n} rounds' findings`}`,
      "primary",
      (sum.apply.error ? `The last attempt failed: ${sum.apply.error}. ` : "") +
        "One change round for every round of this run worth applying — you can edit the note first",
      () => wfApplyRun(item.project, item.slug, batch, { human: true })
    );
  }
  if (sum.apply.error) {
    const err = document.createElement("span");
    err.className = "wf-next-settled";
    err.textContent = `apply failed: ${sum.apply.error}`;
    strip.appendChild(err);
  }
  btn("✕", "", "Close this run. A round already running keeps running on its own; nothing is applied.", async () => {
    if (!(await uiConfirm("Close this check run? Rounds already running carry on on their own; nothing is applied.", "Close run")))
      return;
    await control({ op: "dismiss" });
  });
  return strip;
}

/// Render a unified diff as coloured lines. Plans are prose, so this is the
/// plain reader — the code-diff view's annotation machinery would add nothing.
function renderUnifiedDiff(container, text) {
  const pre = document.createElement("pre");
  pre.className = "wf-plan-diff";
  for (const line of String(text || "").split("\n")) {
    const span = document.createElement("span");
    span.textContent = line + "\n";
    if (line.startsWith("+++") || line.startsWith("---")) span.className = "pd-file";
    else if (line.startsWith("@@")) span.className = "pd-hunk";
    else if (line.startsWith("+")) span.className = "pd-add";
    else if (line.startsWith("-")) span.className = "pd-del";
    pre.appendChild(span);
  }
  container.appendChild(pre);
}

/// The Plan tab: the live plan, and a way into its history.
///
/// Deliberately not a version switcher — that is the Revisions tab. What you
/// want nine times out of ten is to read the current plan, and a tab that
/// reopens on the comparison you were studying last week is not that.
async function renderWfPlanView(body, root, item, ts) {
  const { project, slug } = item;
  body.innerHTML = "<p class='hint'>loading plan…</p>";
  let text = "";
  let versions = [];
  try {
    // Listing records the live file as a revision when it has changed, so
    // opening the Plan tab is itself a checkpoint.
    versions = await invoke("list_workflow_plan_versions", { project, slug });
    text = await invoke("get_workflow_doc", { project, slug, doc: "plan.md" });
  } catch (e) {
    body.innerHTML = `<p class='hint'>failed: ${escapeHtml(e)}</p>`;
    return;
  }
  body.innerHTML = "";

  const tools = document.createElement("div");
  tools.className = "wf-doc-tools";
  const edit = document.createElement("button");
  edit.className = "icon-btn wide";
  edit.innerHTML = `${svgIcon("pencil", 12)}<span>Edit plan.md</span>`;
  edit.title = "Edit the plan here, in a tab beside this one";
  edit.onclick = () => openFilePreview(`${item.path}/plan.md`, { edit: true });
  tools.appendChild(edit);
  const ext = document.createElement("button");
  ext.className = "icon-btn wide";
  ext.innerHTML = `${svgIcon("external-link", 12)}<span>Open in editor…</span>`;
  ext.title = "Open plan.md in one of your own editors";
  ext.onclick = (ev) =>
    openScratchInEditor(
      { path: `${item.path}/plan.md`, title: `${slug} plan.md` },
      ev.clientX,
      ev.clientY
    );
  tools.appendChild(ext);
  if (versions.length > 1) {
    const link = document.createElement("button");
    link.className = "icon-btn wide";
    link.textContent = `◫ ${versions.length} revisions →`;
    link.title = "Every recorded version of this plan, with a diff between any two";
    link.onclick = () => {
      ts.subView = "revisions";
      ts.planVersion = null;
      ts.planCompare = false;
      ts.planBase = null;
      buildWorkflowView(root, project, slug);
    };
    tools.appendChild(link);
  }
  body.appendChild(tools);

  const md = document.createElement("div");
  md.className = "wf-md";
  if (text.trim()) {
    renderMarkdown(md, text);
    renderMermaidIn(md);
  } else {
    md.innerHTML =
      '<p class="hint">no plan yet — Start planning launches an agent that writes it</p>';
  }
  body.appendChild(md);
}

/// The Revisions tab: one version per applied review round, and the diff
/// between any two.
///
/// The plan loop is review → apply → revise → review again, so "what did that
/// round change" is asked every round; re-reading a whole plan to find three
/// edited paragraphs is how people stop reading it. One version per round is
/// the unit that answers it: an agent saving the plan twice while revising is
/// the same version still being written, and listing both would number the
/// history by accidents of when the file was saved.
async function renderWfRevisionsView(body, root, item, ts) {
  const { project, slug } = item;
  body.innerHTML = "<p class='hint'>loading revisions…</p>";
  let versions = [];
  try {
    versions = await invoke("list_workflow_plan_versions", { project, slug });
  } catch (e) {
    body.innerHTML = `<p class='hint'>failed: ${escapeHtml(e)}</p>`;
    return;
  }
  body.innerHTML = "";
  if (!versions.length) {
    body.innerHTML =
      "<p class='hint'>no plan recorded yet — one version is kept per applied review round, starting with the first plan an agent writes</p>";
    return;
  }
  const head = versions.find((v) => v.current) || versions[versions.length - 1];

  // A restored tab can name a revision this item no longer has (a deleted
  // plan-history dir, an older clash) — fall back to the live plan rather than
  // rendering an error where the plan should be.
  if (ts.planVersion != null && !versions.some((v) => v.n === ts.planVersion))
    ts.planVersion = null;
  const selN = ts.planVersion == null ? head.n : ts.planVersion;
  const sel = versions.find((v) => v.n === selN) || head;
  if (ts.planCompare && !planCanCompare(versions, selN)) ts.planCompare = false;
  if (ts.planBase != null && !versions.some((v) => v.n === ts.planBase && v.n < selN))
    ts.planBase = null;
  const base = ts.planBase != null ? ts.planBase : planDiffBase(versions, selN);
  const rerender = () => renderWfRevisionsView(body, root, item, ts);

  const wrap = document.createElement("div");
  wrap.className = "wf-revisions";

  // ── The list: newest first, because that is where you look ──
  const list = document.createElement("div");
  list.className = "wf-rev-list";
  for (const v of [...versions].reverse()) {
    const row = document.createElement("button");
    row.className = "wf-rev-row" + (v.n === selN ? " on" : "");
    row.innerHTML =
      `<span class="wf-rev-n">${planVersionLabel(v)}</span>` +
      `<span class="wf-rev-why">${escapeHtml(v.reason || "changed")}</span>` +
      `<span class="wf-rev-meta dim">${escapeHtml(planVersionCaption(v))}</span>`;
    row.onclick = () => {
      // Picking the newest means "follow the live plan", so it clears the pin
      // rather than freezing on today's number.
      ts.planVersion = v.current ? null : v.n;
      ts.planBase = null;
      rerender();
    };
    list.appendChild(row);
  }
  wrap.appendChild(list);

  // ── The pane: one revision's text, or the diff that produced it ──
  const pane = document.createElement("div");
  pane.className = "wf-rev-pane";
  const bar = document.createElement("div");
  bar.className = "wf-plan-versions";
  bar.appendChild(
    Object.assign(document.createElement("span"), {
      className: "wf-plan-vcaption",
      textContent: planVersionLabel(sel),
    })
  );
  if (planCanCompare(versions, selN)) {
    const cmp = document.createElement("button");
    cmp.className = "icon-btn wide" + (ts.planCompare ? " on" : "");
    cmp.textContent = ts.planCompare ? "◫ Full text" : "⇄ Changes";
    cmp.title = ts.planCompare
      ? "Show this revision's full text"
      : "Show what changed to produce this revision";
    cmp.onclick = () => {
      ts.planCompare = !ts.planCompare;
      rerender();
    };
    bar.appendChild(cmp);
    if (ts.planCompare) {
      bar.appendChild(
        Object.assign(document.createElement("span"), { className: "dim", textContent: "vs" })
      );
      const pick = document.createElement("select");
      pick.className = "wf-plan-base";
      pick.title = "Compare against any earlier revision, not just the previous one";
      for (const v of versions.filter((v) => v.n < selN)) {
        const o = document.createElement("option");
        o.value = String(v.n);
        o.textContent = planVersionLabel(v);
        pick.appendChild(o);
      }
      pick.value = String(base);
      pick.onchange = () => {
        ts.planBase = Number(pick.value);
        rerender();
      };
      bar.appendChild(pick);
    }
  }
  bar.appendChild(Object.assign(document.createElement("span"), { className: "spacer" }));
  pane.appendChild(bar);
  const cap = document.createElement("p");
  cap.className = "wf-plan-caption dim";
  cap.textContent = ts.planCompare
    ? `changes from ${planVersionLabel(versions.find((v) => v.n === base))} to ${planVersionLabel(
        sel
      )}`
    : planVersionCaption(sel);
  pane.appendChild(cap);
  wrap.appendChild(pane);
  body.appendChild(wrap);

  if (ts.planCompare) {
    let text = "";
    try {
      text = await invoke("get_workflow_plan_diff", {
        project,
        slug,
        from: base,
        to: planDiffTo(versions, selN),
      });
    } catch (e) {
      pane.appendChild(
        Object.assign(document.createElement("p"), {
          className: "hint",
          textContent: `plan diff failed: ${e}`,
        })
      );
      return;
    }
    if (!text.trim()) {
      pane.appendChild(
        Object.assign(document.createElement("p"), {
          className: "hint",
          textContent: "no difference between these two revisions",
        })
      );
      return;
    }
    renderUnifiedDiff(pane, text);
    return;
  }

  let text = "";
  try {
    text = sel.current
      ? await invoke("get_workflow_doc", { project, slug, doc: "plan.md" })
      : (await invoke("get_workflow_plan_version", { project, slug, n: sel.n })) || "";
  } catch (e) {
    pane.appendChild(
      Object.assign(document.createElement("p"), {
        className: "hint",
        textContent: `failed: ${e}`,
      })
    );
    return;
  }
  const md = document.createElement("div");
  md.className = "wf-md";
  if (text.trim()) {
    renderMarkdown(md, text);
    renderMermaidIn(md);
  } else {
    md.innerHTML = "<p class=\"hint\">this revision's text is missing from plan-history/</p>";
  }
  pane.appendChild(md);
}

/// Does this explanation exist in any form?
function wfExplainAny(forms) {
  return !!(forms && (forms.md || forms.html));
}

/// Which forms one of the item's document pairs exists in. One accessor
/// because four call sites picking the field themselves is how a new pair
/// ends up rendered by a tab that thinks it has no HTML.
function wfExplainFormsFor(item, which) {
  if (which === "plan") return item.planExplain;
  if (which === "diff") return item.diffExplain;
  if (which === "drift") return item.driftReport;
  return null;
}

/// The files, the caption and the tab label for one document pair, so the
/// renderer below holds no per-pair knowledge of its own.
const WF_DOC_PAIRS = {
  plan: {
    action: "◫ Explain plan",
    md: "explain-plan.md",
    html: "explain-plan.html",
    // The name this document had before the md+html pairs existed. A real
    // file on disk for older items, so the fallback is a filename, not a word
    // this UI still uses anywhere.
    legacy: "blueprint.md",
    caption:
      "What this plan is going to do, drawn before any of it exists — written by the ◫ Explain plan round. It judges nothing and changes nothing but this document.",
  },
  diff: {
    action: "◫ Explain changes",
    md: "explain-diff.md",
    html: "explain-diff.html",
    legacy: "structure.md",
    caption:
      "What this change actually does — written by the ◫ Explain changes round. It judges nothing and changes nothing but this document.",
  },
  drift: {
    action: "⇄ Compare plan vs changes",
    md: "drift.md",
    html: "drift.html",
    // Never had another name.
    legacy: null,
    // The one pair that carries a verdict, so the caption says so: a reader
    // who took this for a third explanation would miss that the problems it
    // lists are already waiting as diff comments.
    caption:
      "The plan against the change built from it — written by the ⇄ Compare plan vs changes round. Unlike the two explanations it judges: every divergence is graded intended, harmless or a problem, and the problems are filed as diff comments you can turn into a fix round.",
  },
};

/// Render one of the item's document pairs: the graphical page or the prose,
/// with a toggle when both exist — at whichever level of its drill-down tree
/// the tab is on (`ts.explainNodes[which]`, empty for the overview).
///
/// The **HTML page** is the agent's own hand-drawn overview — boxes, arrows,
/// the repos and features the work touches — so it is rendered in a sandboxed
/// iframe rather than injected into this document. `sandbox="allow-same-origin"`
/// is the load-bearing pair of choices: no `allow-scripts`, so nothing in the
/// page runs (inline handlers and `<img onerror>` included), and same-origin so
/// this side can measure the content and size the frame to it. Injecting the
/// same markup with `innerHTML` would put generated content in the same DOM as
/// the Tauri bridge. The drill-down controls therefore live outside the frame
/// (`renderWfExplainNav`); a part drawn as `<a href="#node-3">` is followed by
/// watching the frame's fragment, which needs no script inside it.
///
/// The **markdown** form goes through the normal renderer, so its mermaid
/// fences render exactly like every other document's.
/// Tabs whose kept copies are read-only records: a dive from one would
/// write into the live document, not the copy on screen.
const wfFrozenDocView = new WeakMap();

async function renderWfExplainView(body, root, item, ts, which) {
  const { project, slug } = item;
  const pair = WF_DOC_PAIRS[which] || WF_DOC_PAIRS.diff;
  const target = explainTreeTarget(which);
  // A waved item keeps each signed-off wave's changes explanation and plan
  // comparison (`waves/<id>/`); the picker switches between those copies and
  // the current document.
  const kept = wfKeptWaveDocs(item, which);
  ts.docWave = ts.docWave || {};
  if (ts.docWave[which] && !kept.includes(ts.docWave[which])) ts.docWave[which] = "";
  const wave = ts.docWave[which] || "";
  wfFrozenDocView.set(root, wave);

  body.innerHTML = "<p class='hint'>loading…</p>";
  // The tree is optional: an explanation written before drill-down existed
  // has no index, and is simply the overview.
  let tree = [];
  try {
    tree = (await invoke("get_workflow_explain_tree", { project, slug, target, wave: wave || null })) || [];
  } catch (_) {
    tree = [];
  }
  ts.explainNodes = ts.explainNodes || {};
  let node = ts.explainNodes[which] || "";
  let level = explainLevel(tree, node);
  // A part nobody has explained yet still has a page: what is already known
  // about it, and the ways to learn more.
  if (node && !level && !wave) {
    const preview = explainPartPreview(tree, node);
    if (preview) return renderWfExplainPartPage(body, root, item, ts, which, target, tree, preview);
  }
  if (node && !level) {
    node = "";
    ts.explainNodes[which] = "";
    level = explainLevel(tree, "");
  }
  // Legacy single-file items report `md` with no `explain-*.md` on disk; the
  // backend reads the old name for the same doc, so the fallback is a name.
  const forms = node
    ? { md: level.md, html: level.html }
    : wave
      ? (item.waveDocs[wave] || {})[which === "diff" ? "diff" : "drift"] || {}
      : wfExplainFormsFor(item, which) || {};
  const mdDoc = node ? `${target}/${node}.md` : pair.md;
  const htmlDoc = node ? `${target}/${node}.html` : pair.html;
  const legacy = node ? null : pair.legacy;
  // The picture is the headline when there is one — that is what it is for.
  // A level may also carry extra views (a request's flow, a lifecycle…),
  // each one more drawing of the same level.
  const views = (level && level.views) || [];
  const view = explainResolveView(ts.explainView, forms, views);
  const viewId = explainViewId(view);
  const drawn = view !== "text";

  let text = "";
  try {
    if (viewId) {
      text = await invoke("get_workflow_explain_node", {
        project,
        slug,
        target,
        node,
        form: "html",
        view: viewId,
        wave: wave || null,
      });
    } else if (node || wave) {
      text = await invoke("get_workflow_explain_node", {
        project,
        slug,
        target,
        node,
        form: view === "graphic" ? "html" : "md",
        wave: wave || null,
      });
    } else {
      text = await invoke("get_workflow_doc", {
        project,
        slug,
        doc: view === "graphic" ? htmlDoc : mdDoc,
      });
      if (view === "text" && !text.trim() && legacy) {
        text = await invoke("get_workflow_doc", { project, slug, doc: legacy });
      }
    }
  } catch (e) {
    body.innerHTML = `<p class='hint'>failed: ${escapeHtml(e)}</p>`;
    return;
  }
  body.innerHTML = "";

  // One slim bar, not three stacked rows: the drawing is the content here,
  // and a caption explaining what an explanation is spent a fifth of the
  // pane saying what the tab label already says. It rides the bar's tooltip.
  const bar = document.createElement("div");
  bar.className = "wf-explain-bar";
  bar.title = pair.caption;

  // More than one form: one segmented control (drawing, extra views,
  // write-up), because they answer the same question from different angles
  // and the reader picks. A real control rather than a pill row, since it is
  // the most-used thing on the tab and must show which one is on.
  const tabs = explainViewTabs(forms, views);
  if (tabs.length > 1) {
    const seg = document.createElement("div");
    seg.className = "wf-seg";
    seg.setAttribute("role", "tablist");
    for (const { key, label, hint } of tabs) {
      const b = document.createElement("button");
      b.textContent = label;
      b.title = hint;
      b.setAttribute("role", "tab");
      b.setAttribute("aria-selected", key === view ? "true" : "false");
      if (key === view) b.classList.add("on");
      b.onclick = () => {
        if (key === view) return; // already here: a repaint would only blur
        ts.explainView = key;
        buildWorkflowView(root, project, slug);
      };
      seg.appendChild(b);
    }
    bar.appendChild(seg);
  }
  const picker = wfWaveDocPicker(item, which, kept, wave, (w) => {
    ts.docWave[which] = w;
    ts.explainNodes[which] = "";
    buildWorkflowView(root, project, slug);
  });
  if (picker) bar.appendChild(picker);
  bar.appendChild(Object.assign(document.createElement("span"), { className: "spacer" }));

  // The drawing is the one document read at a glance, so it can take the
  // whole tab: header, pipeline stepper and action bar step aside.
  if (drawn) {
    const zoom = document.createElement("button");
    zoom.className = "icon-btn";
    zoom.textContent = ts.explainBig ? "⤡" : "⤢";
    zoom.title = ts.explainBig
      ? "Back to the item view"
      : "Fill the tab with the drawing — hides the header, the pipeline and the actions";
    zoom.onclick = () => {
      ts.explainBig = !ts.explainBig;
      buildWorkflowView(root, project, slug);
    };
    bar.appendChild(zoom);
  }

  const viewBase = node ? `${target}/${node}` : target;
  const doc = `${wave ? `waves/${wave}/` : ""}${viewId ? `${viewBase}.${viewId}.html` : drawn ? htmlDoc : mdDoc}`;
  const edit = document.createElement("button");
  edit.className = "icon-btn wide";
  edit.innerHTML = `${svgIcon("pencil", 12)}<span>Edit ${doc}</span>`;
  edit.onclick = (ev) =>
    openScratchInEditor(
      { path: `${item.path}/${doc}`, title: `${slug} ${doc}` },
      ev.clientX,
      ev.clientY
    );
  bar.appendChild(edit);
  body.appendChild(bar);

  if (level) body.appendChild(renderWfExplainNav(root, item, ts, which, target, tree, node));

  if (!text.trim()) {
    body.insertAdjacentHTML(
      "beforeend",
      node
        ? `<p class="hint">nothing written for part ${escapeHtml(node)} yet</p>`
        : `<p class="hint">nothing written yet — ${escapeHtml(pair.action)} writes it${
            item.waves && !item.waves.issue && (which === "diff" || which === "drift")
              ? ", one per wave: the waves in review, or the whole project once every wave is signed off"
              : ""
          }</p>`
    );
    return;
  }

  if (drawn) {
    // The frame fills the pane and scrolls its own content. Measuring the
    // page and growing the frame to fit left a short drawing — the fifteen
    // second overview, which is the whole point of the form — as a stamp at
    // the top of an empty tab.
    body.classList.add("wf-body-flush");
    const frame = document.createElement("iframe");
    frame.className = "wf-explain-frame";
    // No allow-scripts: the page is inert markup.
    frame.setAttribute("sandbox", "allow-same-origin");
    const srcdoc = wfExplainFrameDoc(text);
    frame.srcdoc = srcdoc;
    const onPart = level ? (id) => wfExplainActivate(root, item, ts, which, target, tree, id) : null;
    wfGuardExplainFrame(frame, srcdoc, onPart);
    body.appendChild(frame);
    if (level) wfWatchExplainFrame(frame, root, item, ts, which, target, tree);
    return;
  }

  const md = document.createElement("div");
  md.className = "wf-md wf-structure";
  renderMarkdown(md, text);
  renderMermaidIn(md);
  if (level) wfMarkExplainHeadings(md, root, item, ts, which, target, tree, level);
  if (ts.explainScrollTo) {
    const want = ts.explainScrollTo;
    ts.explainScrollTo = null;
    const h = [...md.querySelectorAll("h2, h3")].find((x) => headingPartId(x.textContent) === want);
    if (h) setTimeout(() => h.scrollIntoView({ block: "start" }), 0);
  }
  const heads = [...md.querySelectorAll("h2")];
  if (heads.length > 1) {
    const nav = document.createElement("div");
    nav.className = "wf-round-nav";
    heads.forEach((h) => {
      const chip = document.createElement("button");
      chip.textContent = wfShort(h.textContent || "", 28);
      chip.onclick = () => h.scrollIntoView({ block: "start" });
      nav.appendChild(chip);
    });
    body.appendChild(nav);
  }
  body.appendChild(md);
}

/// The drill-down strip above an explanation: where you are (a breadcrumb
/// back to the overview) and the parts of this level, each one a way down —
/// open when its level exists, a dive when it can be written.
function renderWfExplainNav(root, item, ts, which, target, tree, node) {
  // A part with no level of its own shows its parent's parts, itself marked.
  const own = explainLevel(tree, node);
  const level = own || explainLevel(tree, explainParentOf(node));
  const nav = document.createElement("div");
  nav.className = "wf-explain-nav";

  const crumbs = document.createElement("div");
  crumbs.className = "wf-explain-crumbs";
  const trail = explainBreadcrumb(tree, node);
  trail.forEach((c, i) => {
    if (i) crumbs.appendChild(Object.assign(document.createElement("span"), { textContent: "›" }));
    const b = document.createElement("button");
    b.textContent = c.label;
    if (c.node === node) b.classList.add("on");
    else b.onclick = () => wfExplainGo(root, item, ts, which, c.node);
    crumbs.appendChild(b);
  });
  if (own && level.stale) {
    const stale = document.createElement("button");
    stale.className = "wf-explain-stale";
    stale.textContent = "⟳ out of date — redraw";
    stale.title =
      "This level was drawn before the level above it was redrawn, or from an older plan or commit. It may describe parts that no longer exist.";
    stale.onclick = () => wfDive(item, root, target, [{ id: node, title: level.title }]);
    if (node) crumbs.appendChild(stale);
  }
  nav.appendChild(crumbs);

  const parts = document.createElement("div");
  parts.className = "wf-explain-parts";
  for (const part of level.nodes || []) {
    const st = explainPartState(item, target, part);
    const chip = document.createElement("button");
    chip.className = `wf-explain-part ${st}${part.critical ? " critical" : ""}${part.id === node ? " on" : ""}`;
    const mark = { open: "▸", stale: "⟳", diving: "…", dive: "⊕", none: "" }[st];
    chip.textContent = `${part.critical ? "● " : ""}${part.id} ${part.title || ""}${mark ? ` ${mark}` : ""}`;
    chip.title = [
      part.summary,
      part.critical && part.why ? `Critical: ${part.why}` : "",
      {
        open: "Open this part's own level.",
        stale: "Open this part's level — drawn before the level above was redrawn. ⇧-click to redraw it.",
        diving: "Being explained right now.",
        dive: "Not explained yet — open what is known about it, and explain it deeper from there.",
        none: "Nothing below this part — open what is known about it.",
      }[st],
    ]
      .filter(Boolean)
      .join("\n");
    chip.onclick = (ev) => {
      if (st === "stale" && ev.shiftKey) wfDive(item, root, target, [part]);
      else if (part.id !== node) wfExplainGo(root, item, ts, which, part.id);
    };
    parts.appendChild(chip);
  }
  const critical = criticalToDive(item, target, level);
  if (critical.length) {
    const all = document.createElement("button");
    all.className = "wf-explain-critical";
    all.textContent = `⊕ Explain the critical parts (${critical.length})`;
    all.title = critical.map((p) => `${p.id} ${p.title || ""} — ${p.why || "critical"}`).join("\n");
    all.onclick = () => wfDive(item, root, target, critical);
    parts.appendChild(all);
  }
  if (parts.children.length) nav.appendChild(parts);
  return nav;
}

/// Move the tab to another level of the tree (`""` = the overview).
function wfExplainGo(root, item, ts, which, node) {
  ts.explainNodes = ts.explainNodes || {};
  ts.explainNodes[which] = node || "";
  buildWorkflowView(root, item.project, item.slug);
}

/// A part reached from the drawing or the write-up: open its page.
/// The last part activated and when: a click can reach here twice (the
/// frame's click listener, then its fragment poll or a restored navigation).
let wfLastExplainActivate = { id: "", at: 0 };

function wfExplainActivate(root, item, ts, which, target, tree, id) {
  const now = Date.now();
  if (wfLastExplainActivate.id === id && now - wfLastExplainActivate.at < 800) return;
  wfLastExplainActivate = { id, at: now };
  // Explained or not, a listed part has a page: its level, or what is known
  // about it with the ways to learn more (renderWfExplainPartPage).
  if (explainLevel(tree, id) || explainPartPreview(tree, id)) return wfExplainGo(root, item, ts, which, id);
  flashToast(`The explanation lists no part ${id}`);
}

const WF_DIVE_COST =
  "Spends tokens: the explainer reads that code and writes one more level — a write-up, a drawing and its parts. " +
  "When the session that drew the overview is still open the follow-up goes there, since it already has the code in context.";

/// The page of a part nobody has explained yet. A click on a box used to
/// start a dive outright (or, worse, follow a link out of the frame); what a
/// reader wants first is what is already known — the part's summary, why it
/// matters, what it exchanges with its neighbours, where it lives — and then
/// a deliberate way to learn more, with a question of their own.
function renderWfExplainPartPage(body, root, item, ts, which, target, tree, preview) {
  const { part } = preview;
  const st = explainPartState(item, target, part);
  body.innerHTML = "";
  body.appendChild(renderWfExplainNav(root, item, ts, which, target, tree, part.id));

  const page = document.createElement("div");
  page.className = "wf-part-page";
  const esc = escapeHtml;
  const badges = [
    part.isNew ? `<span class="wf-part-badge new">NEW</span>` : "",
    part.critical ? `<span class="wf-part-badge critical" title="${esc(part.why || "")}">● critical</span>` : "",
    {
      dive: `<span class="wf-part-badge">not explained yet</span>`,
      diving: `<span class="wf-part-badge busy">being explained…</span>`,
      none: `<span class="wf-part-badge">nothing deeper</span>`,
    }[st] || "",
  ].join("");
  page.insertAdjacentHTML(
    "beforeend",
    `<h2>${esc(part.id)} · ${esc(part.title || "Untitled part")} ${badges}</h2>` +
      `<p class="hint">Part of <b>${esc(preview.parentTitle)}</b>. ` +
      (st === "none"
        ? "The explainer judged it small enough that the level above says all there is."
        : st === "diving"
          ? "It is being explained right now; this page turns into its explanation when that lands."
          : "Nobody has explained it yet — here is what the level above already says about it.") +
      `</p>`
  );

  const section = (title) => {
    const box = document.createElement("section");
    box.className = "wf-part-section";
    box.appendChild(Object.assign(document.createElement("h3"), { textContent: title }));
    page.appendChild(box);
    return box;
  };

  const known = section("What we know");
  known.insertAdjacentHTML(
    "beforeend",
    `<p>${esc(part.summary || "The level above gives it no summary.")}</p>` +
      (part.critical && part.why ? `<p><b>Why it matters:</b> ${esc(part.why)}</p>` : "")
  );

  if (preview.incoming.length || preview.outgoing.length) {
    const links = section("How it connects");
    const row = (dir, e) => {
      const b = document.createElement("button");
      b.className = "wf-part-link";
      b.innerHTML =
        dir === "in"
          ? `<b>${esc(e.id)} ${esc(e.title)}</b> → <span>${esc(e.label || "talks to it")}</span> → this part`
          : `this part → <span>${esc(e.label || "talks to")}</span> → <b>${esc(e.id)} ${esc(e.title)}</b>`;
      b.title = `Open part ${e.id}`;
      b.onclick = () => wfExplainGo(root, item, ts, which, e.id);
      links.appendChild(b);
    };
    preview.incoming.forEach((e) => row("in", e));
    preview.outgoing.forEach((e) => row("out", e));
  }

  if (preview.files.length) {
    const where = section("Where it lives");
    const repo = (item.meta && (item.meta.worktree || item.meta.repoPath)) || "";
    for (const ref of preview.files) {
      const b = document.createElement("button");
      b.className = "wf-part-file";
      b.textContent = ref;
      b.title = repo ? "Open in an editor" : ref;
      b.disabled = !repo;
      b.onclick = (ev) =>
        openScratchInEditor(
          { path: `${repo}/${explainFilePath(ref)}`, title: ref },
          ev.clientX,
          ev.clientY
        );
      where.appendChild(b);
    }
  }

  // What is already readable, before spending anything.
  const read = section("Read what exists");
  const writeup = document.createElement("button");
  writeup.className = "wf-part-action";
  writeup.textContent = `☰ What the write-up of ${preview.parentId ? `part ${preview.parentId}` : "the overview"} says`;
  writeup.onclick = () => {
    ts.explainView = "text";
    ts.explainScrollTo = part.id;
    wfExplainGo(root, item, ts, which, preview.parentId);
  };
  read.appendChild(writeup);
  const back = document.createElement("button");
  back.className = "wf-part-action";
  back.textContent = `◫ Back to the drawing of ${preview.parentId ? `part ${preview.parentId}` : "the overview"}`;
  back.onclick = () => wfExplainGo(root, item, ts, which, preview.parentId);
  read.appendChild(back);

  if (st === "dive") {
    const more = section("Explain it deeper");
    more.insertAdjacentHTML(
      "beforeend",
      `<p class="hint">One more level: ${esc(preview.deeper)}. ${esc(WF_DIVE_COST)}</p>`
    );
    const ask = document.createElement("textarea");
    ask.className = "wf-part-focus";
    ask.rows = 2;
    ask.placeholder = "What do you want to understand about it? (optional — leads the explanation)";
    const chips = document.createElement("div");
    chips.className = "wf-part-chips";
    for (const q of explainFocusSuggestions(preview)) {
      const c = document.createElement("button");
      c.textContent = q;
      c.onclick = () => {
        ask.value = ask.value.trim() ? `${ask.value.trim()} ${q}` : q;
        ask.focus();
      };
      chips.appendChild(c);
    }
    const go = document.createElement("button");
    go.className = "primary";
    go.textContent = "⊕ Explain this part";
    go.onclick = () => busyButton(go, () => wfDive(item, root, target, [part], { focus: ask.value }));
    more.append(chips, ask, go);
  } else if (st === "diving") {
    const run = runningDive(item, target, part.id);
    if (run && run.sessionId) {
      const open = document.createElement("button");
      open.className = "wf-part-action";
      open.textContent = "▸ Watch the explainer work";
      open.onclick = () =>
        openSession(wfSid(item, run.sessionId), wfSessionName(item, `explain part ${part.id}`));
      section("Being explained").appendChild(open);
    }
  }

  if (preview.siblings.length) {
    const near = section("Next to it");
    for (const n of preview.siblings) {
      const b = document.createElement("button");
      b.className = "wf-part-link";
      b.textContent = `${n.critical ? "● " : ""}${n.id} ${n.title || ""}`;
      b.title = n.summary || "";
      b.onclick = () => wfExplainGo(root, item, ts, which, n.id);
      near.appendChild(b);
    }
  }
  body.appendChild(page);
}

/// Follow `<a href="#node-3">` links inside the drawn page. The frame runs no
/// script, so its clicks can't be listened to from inside; a followed link
/// changes the frame's fragment, which this side can read (same origin)
/// without anything executing in the page.
function wfWatchExplainFrame(frame, root, item, ts, which, target, tree) {
  // The last fragment acted on: if clearing it fails, the same part is not
  // re-opened every tick.
  let seen = "";
  const poll = setInterval(() => {
    if (!frame.isConnected) return clearInterval(poll);
    let w = null;
    try {
      w = frame.contentWindow;
    } catch (_) {
      return;
    }
    const hash = (w && w.location && w.location.hash) || "";
    if (hash === seen) return;
    seen = hash;
    const id = fragmentPartId(hash);
    if (!id) return;
    // Clear it so a second click on the same part (after a cancelled dive)
    // is seen again; the scroll position is kept.
    try {
      w.history.replaceState(null, "", w.location.href.split("#")[0]);
      seen = "";
    } catch (_) {
      /* kept in `seen` instead */
    }
    wfExplainActivate(root, item, ts, which, target, tree, id);
  }, 250);
}

/// Tie the write-up's `### 3. …` sections to their parts: each gets the same
/// way down as its chip in the strip.
function wfMarkExplainHeadings(md, root, item, ts, which, target, tree, level) {
  for (const h of md.querySelectorAll("h3")) {
    const id = headingPartId(h.textContent);
    const part = id && (level.nodes || []).find((n) => n.id === id);
    if (!part) continue;
    const st = explainPartState(item, target, part);
    if (st === "none") continue;
    const b = document.createElement("button");
    b.className = "wf-explain-inline";
    b.textContent = {
      open: "▸ inside",
      stale: "▸ inside (out of date)",
      diving: "… being explained",
      dive: "⊕ about this part",
    }[st];
    b.disabled = st === "diving";
    b.onclick = () => wfExplainActivate(root, item, ts, which, target, tree, id);
    h.appendChild(b);
  }
}

/// Explain one or more parts one level deeper. Each dive writes only that
/// part's level; when the session that drew the overview is still open the
/// backend queues the dive into it (it already holds the code), otherwise it
/// starts a fresh session.
/// `opts.focus` (a string, possibly empty) comes from the part page, which has
/// already shown the cost and asked for a focus, so nothing is asked again.
/// Signed-off waves with a kept copy of this tab's document, in plan order.
function wfKeptWaveDocs(item, which) {
  if (which !== "diff" && which !== "drift") return [];
  const docs = item.waveDocs || {};
  const key = which === "diff" ? "diff" : "drift";
  const order = ((item.waves && item.waves.waves) || []).map((w) => w.id);
  return Object.keys(docs)
    .filter((id) => docs[id][key] && (docs[id][key].md || docs[id][key].html))
    .sort((a, b) => (order.indexOf(a) + 1 || 999) - (order.indexOf(b) + 1 || 999));
}

/// What the current document covers, from the scope clash recorded at launch.
function wfDocScopeLabel(item, which) {
  const scope = (item.docScopes || {})[which === "diff" ? "explain-diff" : "drift"];
  if (!scope) return "Current";
  if (scope.whole) return "Whole project";
  if (scope.waves && scope.waves.length) return `Current · ${waveList(scope.waves)}`;
  return "Current · between waves";
}

/// The wave picker of a changes explanation / plan comparison on a waved
/// item: the current document, then each signed-off wave's kept copy.
function wfWaveDocPicker(item, which, kept, wave, onPick) {
  if (!kept.length && !(item.docScopes || {})[which === "diff" ? "explain-diff" : "drift"]) return null;
  const sel = document.createElement("select");
  sel.className = "wf-wave-doc-pick";
  sel.title = "Each wave's document is kept as it stood when the wave was signed off";
  const opt = (value, label) => {
    const o = document.createElement("option");
    o.value = value;
    o.textContent = label;
    sel.appendChild(o);
  };
  opt("", wfDocScopeLabel(item, which));
  for (const id of kept) opt(id, `${waveName(id)} · signed off`);
  sel.value = wave;
  sel.onchange = () => onPick(sel.value);
  return sel;
}

async function wfDive(item, root, target, parts, opts = {}) {
  if (wfFrozenDocView.get(root)) {
    flashToast("This is a signed-off wave's kept copy — switch to the current document to explain a part further");
    return;
  }
  const home = ws();
  const names = parts.map((p) => `${p.id} ${p.title || ""}`.trim());
  const cost = WF_DIVE_COST;
  let focus = "";
  if (typeof opts.focus === "string") {
    focus = opts.focus.trim();
  } else if (parts.length === 1) {
    const f = await uiPrompt(
      `Explain part ${names[0]} one level deeper?\n\n${cost}\n\nAnything specific to concentrate on? (optional)`,
      ""
    );
    if (f === null) return;
    focus = f.trim();
  } else if (
    !(await uiConfirm(`Explain ${parts.length} parts one level deeper?\n\n${names.join("\n")}\n\n${cost}`, "Explain"))
  ) {
    return;
  }
  const agent = await pickWfAgent(item, "explain");
  if (agent === null) return;
  let warm = 0;
  for (const part of parts) {
    try {
      const r = await invoke("start_workflow_dive", {
        project: item.project,
        slug: item.slug,
        target,
        node: part.id,
        focus: focus || null,
        agent,
        cols: 120,
        rows: 40,
      });
      if (r.warm) warm++;
      else {
        await refreshSessions();
        await openSession(r.sessionId, wfSessionName(item, `explain part ${part.id}`), { home });
      }
    } catch (e) {
      if (String(e).includes("already-launching:")) flashToast(String(e).replace(/^.*? — /, ""));
      else uiAlert(`Could not explain part ${part.id}: ${e}`);
    }
  }
  if (warm)
    flashToast(
      warm === 1
        ? "Queued into the explanation session — it already has the code in context"
        : `${warm} parts queued into the explanation session`
    );
  await refreshWorkflows();
  if (root) buildWorkflowView(root, item.project, item.slug);
}

/// Wrap the agent's HTML page in a document that inherits the app's theme.
///
/// The agent writes a fragment or a whole page; either works. The preamble
/// carries the *computed* theme colours (the iframe cannot see this document's
/// custom properties) and a neutral baseline, so a page that sets no colours
/// still reads as part of the app — and one that sets its own wins, because it
/// comes after.
function wfExplainFrameDoc(html) {
  const cs = getComputedStyle(document.documentElement);
  const v = (name, fallback) => (cs.getPropertyValue(name) || fallback).trim();
  const style = `
    :root { color-scheme: ${document.documentElement.classList.contains("theme-light") ? "light" : "dark"}; }
    body {
      margin: 0; padding: 18px;
      background: ${v("--bg", "#111")};
      color: ${v("--fg", "#eee")};
      font: 13px/1.55 -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
    }
    a { color: ${v("--accent", "#4a9")}; }
    svg { max-width: 100%; height: auto; }
    table { border-collapse: collapse; }
    td, th { border: 1px solid ${v("--border", "#333")}; padding: 4px 8px; }
    code, pre { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }
    pre { overflow-x: auto; }
    .box, .node {
      border: 1px solid ${v("--border", "#333")};
      border-radius: 8px; padding: 8px 10px;
      background: ${v("--bg-raised", "#1a1a1a")};
    }
    /* A part drawn as a link opens its own level (see wfWatchExplainFrame). */
    a[href^="#node-"] { color: inherit; text-decoration: none; cursor: pointer; }
    a[href^="#node-"]:hover > * { filter: brightness(1.25); }
  `;
  // `<base href="about:srcdoc">` comes first so it wins over any base the page
  // sets: a srcdoc frame otherwise resolves links against *this* page, so the
  // drawing's `#node-3` meant `tauri://localhost/#node-3` and following it
  // loaded clash itself inside the frame.
  const head =
    `<base href="about:srcdoc"><meta name="clash-explain" content="1">` +
    `<meta charset="utf-8"><style>${style}</style>`;
  return withBreathingRoom(wfFrameWithHead(html, head));
}

/// Put `head` at the start of the page's <head> — creating one when a full
/// page has none — or wrap a fragment in a page.
function wfFrameWithHead(html, head) {
  if (/<head(\s[^>]*)?>/i.test(html)) return html.replace(/<head(\s[^>]*)?>/i, (m) => `${m}${head}`);
  if (/<html[\s>]/i.test(html)) return html.replace(/<html(\s[^>]*)?>/i, (m) => `${m}<head>${head}</head>`);
  return `<!doctype html><html><head>${head}</head><body>${html}</body></html>`;
}

/// Keep a drawn page in its frame. Its links are answered from here: a part
/// (`#node-3`) opens or dives, a web link goes through `openLink`, anything
/// else does nothing. Should a navigation slip through anyway (the listener
/// cannot run, a link resolves elsewhere), the frame is put back on its
/// drawing instead of showing whatever it loaded.
function wfGuardExplainFrame(frame, srcdoc, onPart) {
  // A page that keeps navigating itself (a meta refresh) is restored a few
  // times, then left alone rather than looped on.
  let restores = 0;
  frame.addEventListener("load", () => {
    let href = "";
    let doc = null;
    try {
      href = frame.contentWindow.location.href;
      doc = frame.contentDocument;
    } catch (_) {
      href = "";
    }
    const ours = doc && doc.querySelector('meta[name="clash-explain"]');
    if ((!explainFrameIntact(href) || !ours) && restores < 3) {
      restores += 1;
      dlog(`explain frame navigated away (${href || "cross-origin"}); restoring the drawing`);
      const id = fragmentPartId((/#.*$/.exec(href) || [""])[0]);
      frame.srcdoc = srcdoc;
      if (id && onPart) onPart(id);
      return;
    }
    if (!doc) return;
    markWideDrawings(doc);
    doc.addEventListener(
      "click",
      (ev) => {
        const a = ev.target && ev.target.closest ? ev.target.closest("a") : null;
        if (!a) return;
        const raw = a.getAttribute("href") || a.getAttribute("xlink:href") || "";
        const id = fragmentPartId(raw);
        if (id && onPart) {
          ev.preventDefault();
          onPart(id);
          return;
        }
        // An in-page anchor scrolls as usual; nothing else may navigate.
        if (raw.startsWith("#")) return;
        ev.preventDefault();
        if (/^(https?:|mailto:)/i.test(raw)) openLink(raw);
      },
      true
    );
  });
}

/// A PR as a small state chip: opens on click, its own menu on right-click.
function wfPrStateChip(item, root, pr) {
  const b = document.createElement("button");
  const st = prStateLabel(pr) || "open";
  b.className = `wf-chip wf-pr-state wf-pr-state-${st}`;
  b.textContent = `${prChipLabel(pr)} · ${st}`;
  const healthEl = wfPrHealthEl(pr);
  if (healthEl) b.appendChild(healthEl);
  const health = prHealthTitle(pr);
  b.title =
    `${pr.url}${health ? ` · ${health}` : ""}${pr.error ? ` — not refreshed: ${pr.error}` : ""}` +
    "; right-click for this PR's actions";
  if (pr.error) b.classList.add("wf-pr-state-stale");
  b.onclick = () => openLink(pr.url);
  b.oncontextmenu = (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    showContextMenu(ev.clientX, ev.clientY, wfPrMenu(item, pr, root));
  };
  return b;
}

/// The wave decisions the bar offers, as buttons for the roadmap — the same
/// handlers, so the tab and the bar cannot disagree.
function wfWaveDecisionButtons(item, root) {
  const out = [];
  const bar = waveBarState(item);
  const parked = ["plan-review", "diff-review", "pr-draft", "pr-ready"].includes(item.meta.status);
  if (!bar || !parked) return out;
  const mk = (label, cls, fn, title) => {
    const b = document.createElement("button");
    if (cls) b.className = cls;
    b.textContent = label;
    b.title = title;
    b.onclick = () => busyButton(b, fn);
    out.push(b);
  };
  // Sign-offs belong to the code stages, like the backend says.
  const codeStage = item.meta.status !== "plan-review";
  if (bar.kind === "approve" && codeStage) {
    mk(`✓ Sign off ${waveList(bar.review)} → next waves…`, "primary", () => wfApproveWaves(item, root), "Seal and pick what starts next");
    mk(`✓ Sign off ${waveList(bar.review)} only`, "", () => wfApproveWaves(item, root, { next: false }), "Seal and start nothing yet");
  } else if (bar.kind === "approve-last" && codeStage) {
    mk(`✓ Sign off ${waveList(bar.review)}`, "primary", () => wfApproveWaves(item, root, { next: false }), "Seal the last waves — the item closes only once every wave is signed off");
  } else if (bar.kind === "start") {
    const label = item.meta.status === "plan-review" ? "✓ Approve plan → start waves…" : "▶ Start next waves…";
    mk(label, "primary", () => wfStartWaves(item, root), "Pick the waves of the next round — spends tokens");
  }
  return out;
}

/// The roadmap's live panel (pure model: `waveLive` in wf-waves.js). Empty
/// when no wave is running.
function wfRenderWaveLive(el, item) {
  const m = waveLive(item, state.sessions);
  el.innerHTML = "";
  el.hidden = !m;
  if (!m) return;
  el.className = `wf-waves-live wf-tl-card live-${m.kind}`;
  const head = document.createElement("div");
  head.className = "wf-waves-live-head";
  const pulse = document.createElement("span");
  pulse.className = "wf-live-pulse";
  const cap = document.createElement("span");
  cap.className = "wf-actions-caption";
  cap.textContent = "Live";
  const title = document.createElement("span");
  title.className = "wf-waves-live-title";
  title.textContent = m.title;
  head.append(pulse, cap, title);
  el.appendChild(head);
  const chips = document.createElement("div");
  chips.className = "wf-waves-live-waves";
  for (const w of m.waves) {
    const c = document.createElement("span");
    c.className = "wf-chip wf-wave-chip wf-wave-chip-active";
    c.textContent = w.label;
    if (w.start) c.title = `Started at ${w.start}`;
    chips.appendChild(c);
  }
  el.appendChild(chips);
  if (m.shared) {
    const p = document.createElement("p");
    p.className = "wf-waves-live-shared dim";
    p.textContent = m.shared;
    el.appendChild(p);
  }
  const row = document.createElement("div");
  row.className = "wf-waves-live-row";
  const line = document.createElement("span");
  line.className = "wf-waves-live-line";
  line.textContent = m.activity ? `${m.line} · ${m.activity}` : m.line;
  row.appendChild(line);
  if (m.agentId && m.kind !== "gone" && m.kind !== "queued") {
    const open = document.createElement("button");
    open.type = "button";
    open.className = "icon-btn wide";
    open.textContent = m.kind === "stopped" ? "▶ Resume" : "Open session";
    open.title = m.agentName || "The agent's session";
    open.onclick = () => openSession(wfSid(item, m.agentId));
    row.appendChild(open);
  }
  el.appendChild(row);
}

/// Repaint every open roadmap's live panel from the latest session list.
function syncWaveLive() {
  for (const el of document.querySelectorAll(".wf-waves-live[data-key]")) {
    const [project, ...rest] = el.dataset.key.split("/");
    const item = wfItem(project, rest.join("/"));
    if (item) wfRenderWaveLive(el, item);
  }
}

/// A step's "start these together" decision, offered once for the step
/// when its ready waves may share a round (`waveActions` decides the set).
function wfStepTogether(item, root, step, prs) {
  for (const w of step.waves) {
    const a = waveActions(item, w, prs).find((x) => x.id === "start" && (x.ids || []).length > 1);
    if (!a) continue;
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "primary";
    btn.textContent = a.label;
    btn.title = a.title;
    btn.onclick = () => busyButton(btn, () => wfStartWaves(item, root, { preselect: a.ids }));
    const row = document.createElement("div");
    row.className = "wf-inline-actions wf-actions-btns wf-step-together";
    row.appendChild(btn);
    return row;
  }
  return null;
}

/// One wave of the roadmap as a card: state, PR progress, summary, tickets,
/// PRs and its scheduling facts. `full` is the one-at-a-time view: the whole
/// summary and the facts unfolded.
function wfWaveCard(item, root, w, prs, { full = false, onShow = null, onDetails = null, grouped = false } = {}) {
  const c = wavePrs(w, prs);
  const wave = document.createElement("div");
  wave.className = `wf-tl-card wf-wave wf-wave-${w.state}`;
  wave.id = `wave-${w.id}`;
  const top = document.createElement("div");
  top.className = "wf-tl-head";
  const mark = document.createElement("span");
  mark.className = "wf-tl-dot";
  mark.textContent = w.state === "done" ? "✓" : w.state === "active" ? "◐" : w.state === "review" ? "●" : "○";
  const name = document.createElement("span");
  name.className = "wf-tl-title";
  name.textContent = waveLabel(w);
  const badge = document.createElement("span");
  badge.className = `wf-chip wf-wave-chip wf-wave-chip-${w.state}`;
  badge.textContent = waveStateLabel(w.state);
  const prog = document.createElement("span");
  prog.className = "wf-tl-date";
  prog.textContent = c.total ? `${c.merged}/${c.total} PRs merged` : "";
  top.append(mark, name, badge, prog);
  wave.appendChild(top);
  if (c.total) {
    const bar = document.createElement("div");
    bar.className = "wf-wave-progress";
    const fill = document.createElement("span");
    fill.style.width = `${Math.round((100 * (c.merged + c.closed)) / c.total)}%`;
    bar.appendChild(fill);
    wave.appendChild(bar);
  }
  if (w.summary) {
    const p = document.createElement("div");
    p.className = "wf-wave-summary";
    p.textContent = w.summary;
    // A planner's summary can run to a paragraph: three lines, then a
    // click shows the rest.
    if (!full && w.summary.length > 240) {
      p.classList.add("clamped");
      p.title = "Click to show the whole summary";
      p.onclick = () => {
        p.classList.toggle("clamped");
        p.title = p.classList.contains("clamped") ? "Click to show the whole summary" : "";
      };
    }
    wave.appendChild(p);
  }
  if (w.tickets && w.tickets.length) {
    const t = document.createElement("div");
    t.className = "wf-wave-tickets";
    for (const key of w.tickets) {
      const url = (w.ticketUrls || {})[key];
      const a = document.createElement(url ? "a" : "span");
      a.className = "wf-chip wf-wave-ticket";
      a.textContent = key;
      if (url) {
        a.href = url;
        a.onclick = (e) => {
          e.preventDefault();
          openLink(url);
        };
      }
      t.appendChild(a);
    }
    wave.appendChild(t);
  }
  // The overview lists only what still needs landing; the full view, all.
  const shown = full ? c.prs : c.prs.filter((p) => p.state !== "MERGED" && p.state !== "CLOSED");
  if (shown.length) {
    const list = document.createElement("div");
    list.className = "wf-wave-prs";
    for (const pr of shown) list.appendChild(wfPrStateChip(item, root, pr));
    wave.appendChild(list);
  }
  // What stands in its way, then what you can do about it — the same
  // handlers as the bar's buttons.
  // A signed-off wave says when, and where its work was sealed.
  if (w.state === "done" && (w.end || w.signedOffAt)) {
    const seal = document.createElement("div");
    seal.className = "wf-wave-seal";
    const when = w.signedOffAt ? new Date(w.signedOffAt).toLocaleString([], { dateStyle: "medium", timeStyle: "short" }) : "";
    const range = w.end ? `${w.start ? `${w.start.slice(0, 7)}..` : "up to "}${w.end.slice(0, 7)}` : "";
    seal.textContent = ["Signed off", when, range && `sealed ${range}`].filter(Boolean).join(" · ");
    seal.title = "Later agent rounds are told this work is accepted and to leave it alone";
    wave.appendChild(seal);
  }
  const blockers = waveBlockers(item, w, prs);
  // Waiting on another wave is the normal state of a chain: one quiet line,
  // the wave's name a link to it.
  for (const x of blockers.filter((b) => b.hard)) {
    const line = document.createElement("div");
    line.className = "wf-wave-wait";
    line.textContent = x.text;
    if (x.wave && onShow) {
      line.classList.add("link");
      line.title = `Go to ${waveName(x.wave)}`;
      line.onclick = () => onShow(x.wave);
    }
    wave.appendChild(line);
  }
  const soft = blockers.filter((b) => !b.hard);
  if (soft.length) {
    const box = document.createElement("div");
    box.className = `wf-wave-blockers${soft.some((x) => x.kind === "error") ? " err" : ""}`;
    const cap = document.createElement("div");
    cap.className = "wf-actions-caption";
    cap.textContent = w.state === "review" ? "Before you sign off" : "Needs attention";
    box.appendChild(cap);
    for (const x of soft) {
      const row = document.createElement("div");
      row.className = `wf-wave-blocker ${x.hard ? "hard" : "soft"} k-${x.kind}`;
      row.textContent = x.text;
      if (x.wave && onShow) {
        row.classList.add("link");
        row.onclick = () => onShow(x.wave);
      } else if (x.urls && x.urls.length) {
        row.classList.add("link");
        row.title = "Open them";
        row.onclick = () => openLinks(x.urls);
      }
      box.appendChild(row);
    }
    wave.appendChild(box);
  }
  // In a step that offers "together" once, each card keeps only its own.
  const acts = waveActions(item, w, prs).filter((a) => !(grouped && a.id === "start" && (a.ids || []).length > 1));
  if (grouped) for (const a of acts) if (a.id === "start") a.primary = false;
  if (!full && onDetails) {
    const more = document.createElement("button");
    more.type = "button";
    more.className = "wf-wave-details";
    more.textContent = "Details →";
    more.title = "This wave on its own, everything unfolded";
    more.onclick = () => onDetails(w.id);
    top.appendChild(more);
  }
  if (acts.length) {
    const row = document.createElement("div");
    row.className = "wf-inline-actions wf-actions-btns wf-wave-actions-row";
    for (const a of acts) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.textContent = a.label;
      if (a.primary) btn.className = "primary";
      if (a.title) btn.title = a.title;
      const run = {
        "approve-next": () => wfApproveWaves(item, root),
        approve: () => wfApproveWaves(item, root, { next: false }),
        start: () => wfStartWaves(item, root, { preselect: a.ids || [w.id] }),
        review: () => launchWfReview(item, root, { prUrls: a.urls }),
        "open-prs": () => openLinks(a.urls),
        session: () => item.meta.sessionId && openSession(wfSid(item, item.meta.sessionId)),
      }[a.id];
      btn.onclick = () => busyButton(btn, run);
      row.appendChild(btn);
    }
    wave.appendChild(row);
  }
  // The scheduling facts are reference, not the story: folded.
  const facts = [];
  if (w.blockedBy.length) facts.push(`Waits for ${waveList(w.blockedBy)}`);
  else if (w.dependsOn.length) facts.push(`After ${waveList(w.dependsOn)}`);
  if (w.compatibleWith.length) facts.push(`Can share a round with ${waveList(w.compatibleWith)}`);
  facts.push(w.areas.length ? `Touches ${w.areas.join(", ")}` : "No areas declared — runs alone");
  if (w.start) facts.push(`Started at ${w.start.slice(0, 8)}`);
  if (!full) return wave;
  const det = document.createElement("details");
  det.className = "wf-wave-facts";
  det.open = full;
  const sum = document.createElement("summary");
  sum.textContent = "Scheduling";
  det.appendChild(sum);
  for (const f of facts) {
    const d = document.createElement("div");
    d.className = "wf-wave-fact dim";
    d.textContent = f;
    det.appendChild(d);
  }
  wave.appendChild(det);
  return wave;
}

/// The Waves tab: a project's roadmap. It opens on what is happening and
/// what to do next (in sentences, `waveNarrative`), then walks the steps in
/// order — each wave with its state, what it delivers, its tickets and PRs
/// and how far those have landed — so the plan, the PRs and the decision in
/// front of you read as one story instead of three tabs.
function renderWfWavesView(body, root, item) {
  body.innerHTML = "";
  const prs = itemPrs(item.meta, item.prStack).map((p) => ({ ...p, error: (item.prErrors || {})[p.url] || "" }));
  const story = waveNarrative(item, prs);
  // All the waves as the steps they run in, or one at a time with the whole
  // of it unfolded — the tab remembers which, per item, across rebuilds.
  const ts = wfTabState.get(wfKey(item.project, item.slug)) || {};
  // Flow (steps left to right) is where a plan with parallel waves opens, a
  // straight chain reads best as a list; either way the choice is remembered.
  const parallelPlan = waveColumns(item).some((c) => c.waves.length > 1);
  const mode = ["flow", "all", "one"].includes(ts.waveMode) ? ts.waveMode : parallelPlan ? "flow" : "all";
  const focusId = mode === "one" ? waveFocus(item, ts.waveFocus) : null;
  // Cards like the Timeline's, so the tabs read as one product; the layout
  // follows the tab's own width (a container, not the window: a tab in a
  // split pane is narrow on a wide screen) — one column when narrow, the
  // now-panel beside the steps when there is room.
  body.classList.add("wf-wide-view");
  const layout = document.createElement("div");
  layout.className = "wf-waves-layout";
  body.appendChild(layout);
  const aside = document.createElement("div");
  aside.className = "wf-waves-aside";
  const main = document.createElement("div");
  main.className = "wf-waves-main";
  layout.append(aside, main);
  const card = document.createElement("div");
  card.className = "wf-tl-card wf-waves-now";
  if (story) {
    const now = document.createElement("p");
    now.className = "wf-waves-now-line";
    now.textContent = story.now;
    const next = document.createElement("p");
    next.className = "wf-waves-next-line";
    next.textContent = `Next: ${story.next}`;
    card.append(now, next);
  }
  const summary = waveSummary(item);
  if (summary) {
    const track = document.createElement("div");
    track.className = "wf-waves-track";
    for (const w of waveBoard(item).waves) {
      const dot = document.createElement("a");
      dot.className = `wf-chip wf-wave-chip wf-wave-chip-${w.state}`;
      dot.href = `#wave-${w.id}`;
      dot.title = `${waveLabel(w)} — ${waveStateLabel(w.state)}`;
      dot.textContent = waveName(w);
      dot.onclick = (e) => {
        e.preventDefault();
        if (mode === "one") {
          ts.waveFocus = w.id;
          renderWfWavesView(body, root, item);
          return;
        }
        body.querySelector(`#wave-${CSS.escape(w.id)}`)?.scrollIntoView({ behavior: "smooth", block: "start" });
      };
      if (mode === "one" && w.id === focusId) dot.classList.add("focused");
      track.appendChild(dot);
    }
    card.appendChild(track);
  }
  const buttons = wfWaveDecisionButtons(item, root);
  if (buttons.length) {
    // The action bar's own buttons, so a decision looks the same wherever it
    // is offered.
    const row = document.createElement("div");
    row.className = "wf-inline-actions wf-actions-btns";
    row.append(...buttons);
    card.appendChild(row);
  }
  aside.appendChild(card);
  if (wavesIssue(item) || !summary) return;
  // The PRs at a glance, beside the story they belong to.
  if (prs.length) {
    const stats = document.createElement("div");
    stats.className = "wf-tl-card wf-waves-stats";
    const line = document.createElement("div");
    line.className = "wf-tl-title";
    line.textContent = prCountsText(prCounts(prs));
    const fresh = document.createElement("div");
    fresh.className = "wf-tl-date";
    fresh.textContent = checkedAgo(item.prCheckedAt);
    stats.append(line, fresh);
    if (prs.length > 1) {
      const open = document.createElement("button");
      open.className = "icon-btn wide";
      open.innerHTML = `${svgIcon("pr", 12)}<span>All pull requests</span>`;
      open.onclick = () => {
        const ts = wfTabState.get(wfKey(item.project, item.slug));
        if (ts) ts.subView = "prs";
        if (root) buildWorkflowView(root, item.project, item.slug);
      };
      stats.appendChild(open);
    }
    aside.appendChild(stats);
  }
  // Said in every mode: a PR no wave claims is invisible on the cards.
  const loose = (waveBoard(item).unassignedPrs || []).length;
  if (loose) {
    const p = document.createElement("p");
    p.className = "dim wf-waves-loose";
    p.textContent = `${loose} PR${loose === 1 ? " belongs" : "s belong"} to no wave: list ${loose === 1 ? "it" : "them"} in a wave's "prs" (or name a wave's ticket in the branch) to place ${loose === 1 ? "it" : "them"}.`;
    aside.appendChild(p);
  }

  // How waves work is reference: one click away, not a paragraph above the
  // waves every time the tab opens.
  const how = document.createElement("details");
  how.className = "wf-doc-caption wf-waves-how";
  const howSum = document.createElement("summary");
  howSum.textContent = "How waves work";
  const howText = document.createElement("p");
  howText.textContent =
    "Waves come from waves.json, written by the planner. Each is implemented and approved on its own, after the waves it depends on; waves of one step can share a round when they touch different code. Each wave gets its own branch and PRs; a PR belongs to every wave that lists it, else to the wave its branch or ticket names.";
  how.append(howSum, howText);
  aside.appendChild(how);

  // What is being built right now — the waves of the round in flight and
  // the agent on them. Repainted on every session refresh (syncWaveLive), so
  // it follows the agent without a rebuild.
  const live = document.createElement("div");
  live.className = "wf-waves-live";
  live.dataset.key = wfKey(item.project, item.slug);
  main.appendChild(live);
  wfRenderWaveLive(live, item);

  const bar = document.createElement("div");
  bar.className = "wf-waves-modes";
  for (const [m, label, title] of [
    ["flow", "Flow", "The steps left to right — waves that can run in parallel side by side"],
    ["all", "List", "Every wave, one step under the other"],
    ["one", "One at a time", "One wave at a time, unfolded — step through them"],
  ]) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = `wf-seg${mode === m ? " on" : ""}`;
    b.textContent = label;
    b.title = title;
    b.setAttribute("aria-pressed", String(mode === m));
    b.onclick = () => {
      if (mode === m) return;
      ts.waveMode = m;
      renderWfWavesView(body, root, item);
    };
    bar.appendChild(b);
  }
  main.appendChild(bar);

  // A blocker's wave: scrolled to in the overview, opened on its own here.
  const details = (id) => {
    ts.waveMode = "one";
    ts.waveFocus = id;
    renderWfWavesView(body, root, item);
  };
  const show = (id) => {
    const el = body.querySelector(`#wave-${CSS.escape(id)}`);
    if (el) {
      el.scrollIntoView({ behavior: "smooth", block: "center", inline: "center" });
      el.classList.add("flash");
      setTimeout(() => el.classList.remove("flash"), 1200);
    }
  };
  if (mode === "one" && focusId) {
    const ws = waveBoard(item).waves;
    const i = ws.findIndex((w) => w.id === focusId);
    const w = ws[i];
    const nav = document.createElement("div");
    nav.className = "wf-waves-nav";
    const go = (j) => {
      ts.waveFocus = ws[j].id;
      renderWfWavesView(body, root, item);
    };
    const prev = document.createElement("button");
    prev.type = "button";
    prev.className = "icon-btn wide";
    prev.textContent = "← Previous";
    prev.disabled = i <= 0;
    prev.onclick = () => go(i - 1);
    const where = document.createElement("span");
    where.className = "wf-waves-nav-where";
    const step = waveColumns(item).find((c) => c.waves.some((x) => x.id === w.id));
    // The wave's own name, never its position: "Wave 3" is w3 even when the
    // plan lists it second.
    const name = waveName(w);
    const pos = /^Wave \d+$/.test(name) ? `${name} of ${ws.length}` : `${name} · ${i + 1} of ${ws.length}`;
    where.textContent = `${pos}${step ? ` · ${step.title}` : ""}`;
    const next = document.createElement("button");
    next.type = "button";
    next.className = "icon-btn wide";
    next.textContent = "Next →";
    next.disabled = i >= ws.length - 1;
    next.onclick = () => go(i + 1);
    nav.append(prev, where, next);
    main.appendChild(nav);
    main.appendChild(wfWaveCard(item, root, w, prs, { full: true, onShow: details }));
    return;
  }

  if (mode === "flow") {
    // Steps as columns, in order; a step's waves stack in its column, and a
    // step whose waves may share a round says so — starting them together or
    // one by one is the cards' choice.
    const flow = document.createElement("div");
    flow.className = "wf-waves-flow";
    for (const step of waveColumns(item)) {
      const col = document.createElement("section");
      const par = step.waves.length > 1 && step.detail && !/^One at a time/.test(step.detail);
      col.className = `wf-flow-col${par ? " parallel" : ""}`;
      const head = document.createElement("div");
      head.className = "wf-flow-head";
      const t = document.createElement("span");
      t.className = "wf-actions-caption";
      t.textContent = step.title;
      head.appendChild(t);
      if (par) {
        const b = document.createElement("span");
        b.className = "wf-chip wf-flow-par";
        b.textContent = "⇉ parallel";
        b.title = step.detail;
        head.appendChild(b);
      }
      col.appendChild(head);
      if (step.detail) {
        const d = document.createElement("div");
        d.className = "wf-flow-detail dim";
        d.textContent = step.detail;
        col.appendChild(d);
      }
      const together = wfStepTogether(item, root, step, prs);
      if (together) col.appendChild(together);
      for (const w of step.waves)
        col.appendChild(wfWaveCard(item, root, w, prs, { onShow: show, onDetails: details, grouped: !!together }));
      flow.appendChild(col);
    }
    main.appendChild(flow);
    return;
  }

  for (const step of waveColumns(item)) {
    const sec = document.createElement("section");
    sec.className = "wf-waves-step";
    const h = document.createElement("div");
    h.className = "wf-actions-caption wf-waves-step-title";
    h.textContent = step.title;
    if (step.detail) {
      const d = document.createElement("span");
      d.className = "dim";
      d.textContent = ` — ${step.detail}`;
      h.appendChild(d);
    }
    sec.appendChild(h);
    // A step's waves side by side when the tab is wide enough.
    const grid = document.createElement("div");
    grid.className = "wf-waves-grid";
    sec.appendChild(grid);
    const together = wfStepTogether(item, root, step, prs);
    if (together) sec.insertBefore(together, grid);
    for (const w of step.waves)
      grid.appendChild(wfWaveCard(item, root, w, prs, { onShow: show, onDetails: details, grouped: !!together }));
    main.appendChild(sec);
  }
}

/// The Pull requests tab: every PR of the item in one list, grouped by wave
/// (else one group), each row saying its state, its threads, its place in a
/// stack and whether the last refresh reached it. Refresh asks the forge
/// about all of them at once — the header can no longer show ten chips, and
/// a list that only one refresh feeds has to say how fresh it is.
/// The decisions the workflow agent's hand-offs asked for (decisions.json):
/// each open one with its options as buttons, a free answer and Drop; the
/// answered and dropped ones folded below. Model: wf-decisions.js; contract:
/// docs/workflows.md → Decisions.
/// Inline markdown of an agent's one-line question: `code` and **bold**,
/// over escaped text.
function wfInlineMd(text) {
  return escapeHtml(text || "")
    .replace(/`([^`]+)`/g, "<code>$1</code>")
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
}

/// The Decisions sub-view: every question the agents asked in their
/// hand-offs, answered here once and handed to the next round. Model in
/// gui/dist/wf-decisions.js; contract in docs/workflows.md → Decisions.
async function renderWfDecisionsView(body, root, item, ts = {}) {
  const { project, slug } = item;
  body.innerHTML = "";
  body.classList.add("wf-wide-view");
  const m = decisionsModel(item);
  const sum = decisionsSummary(m);
  const iteration = (item.meta && item.meta.iteration) || 0;
  ts.decFilter = ts.decFilter || (m.open.length ? "open" : "all");
  ts.decQuery = ts.decQuery || "";

  const save = async (cmd, args, done) => {
    try {
      wfSelfWriteAt = Date.now();
      await invoke(cmd, { project, slug, ...args });
    } catch (e) {
      uiAlert(`Saving the decision failed: ${e}`);
      return false;
    }
    if (done) flashToast(done);
    return true;
  };
  const rebuild = async () => {
    await refreshWorkflows();
    buildWorkflowView(root, project, slug);
  };
  const answer = async (id, text) => {
    if (await save("answer_workflow_decision", { id, answer: text }, `${id} answered — it goes to the next round`)) await rebuild();
  };
  const drop = async (id) => {
    if (await save("drop_workflow_decision", { id }, `${id} dropped`)) await rebuild();
  };

  // ── Header: where the decisions stand, and the one bulk action.
  const head = document.createElement("div");
  head.className = "wf-dec-head";
  head.innerHTML =
    `<div class="wf-dec-headline"><span class="wf-dec-title">${escapeHtml(sum.headline)}</span>` +
    `<span class="wf-dec-counts">` +
    `<span class="wf-chip wf-changes">${sum.open} open</span>` +
    `<span class="wf-chip wf-done">${sum.answered} answered</span>` +
    (sum.delegated ? `<span class="wf-chip wf-pr">${sum.delegated} left to the agent</span>` : "") +
    (sum.dropped ? `<span class="wf-chip">${sum.dropped} dropped</span>` : "") +
    `</span></div>` +
    (sum.total
      ? `<div class="wf-dec-progress" title="${sum.percent}% settled"><span style="width:${sum.percent}%"></span></div>`
      : "") +
    `<p class="wf-dec-explain dim">The questions agents asked in their hand-offs, kept across rounds. ` +
    `An answer reaches the next round twice: in its kickoff, and under <code>### Decisions</code> in your next change request.` +
    (sum.next ? ` <strong>${escapeHtml(sum.next)}.</strong>` : "") +
    `</p>`;
  const bulk = document.createElement("div");
  bulk.className = "wf-inline-actions wf-dec-bulk";
  if (sum.acceptable) {
    const actions = bulk;
    const all = document.createElement("button");
    all.className = "primary";
    all.textContent = `✓ Accept ${sum.acceptable === 1 ? "the recommendation" : `all ${sum.acceptable} recommendations`}`;
    all.title = "Answer every open decision that has a recommended option with that option";
    all.onclick = () =>
      busyButton(all, async () => {
        const picks = m.open
          .map((d) => [d, d.options.find((o) => o.recommended)])
          .filter(([, o]) => o);
        if (!(await uiConfirm(`Answer ${picks.map(([d, o]) => `${d.id} with ${o.key}`).join(", ")}?`, "Accept"))) return;
        let saved = 0;
        for (const [d, o] of picks) {
          if (!(await save("answer_workflow_decision", { id: d.id, answer: o.label }, ""))) break;
          saved += 1;
        }
        if (saved) flashToast(`${saved} decision${saved === 1 ? "" : "s"} answered`);
        await rebuild();
      });
    actions.appendChild(all);
  }
  // Jev's picks: shown on each card, and answered only by this click.
  const jevPicks = (item.jev && item.jev.decisions) || {};
  const jevAnswers = m.open
    .map((d) => [d, jevPicks[d.id] && d.options.find((o) => o.key === jevPicks[d.id].label)])
    .filter(([, o]) => o);
  if (jevAnswers.length) {
    const take = document.createElement("button");
    take.className = "wf-dec-jev";
    take.textContent = `🧭 Take Jev's ${jevAnswers.length === 1 ? "pick" : `${jevAnswers.length} picks`}`;
    take.title = "Answer each open decision Jev is confident about with the option it picked";
    take.onclick = () =>
      busyButton(take, async () => {
        if (
          !(await uiConfirm(
            `Answer ${jevAnswers.map(([d, o]) => `${d.id} with ${o.key}`).join(", ")}, as Jev picked?`,
            "Answer"
          ))
        )
          return;
        let saved = 0;
        for (const [d, o] of jevAnswers) {
          if (!(await save("answer_workflow_decision", { id: d.id, answer: o.label }, ""))) break;
          saved += 1;
        }
        if (saved) flashToast(`${saved} decision${saved === 1 ? "" : "s"} answered with Jev's picks`);
        await rebuild();
      });
    bulk.appendChild(take);
  }
  if (sum.open) {
    const leave = document.createElement("button");
    leave.className = "wf-dec-delegate";
    leave.textContent = `🤖 Let the agent decide ${sum.open === 1 ? "it" : `all ${sum.open}`}`;
    leave.title =
      "Hand every open decision back to the agent: the next round chooses (the recommendation unless what it learns argues otherwise) and says which and why in its hand-off";
    leave.onclick = () =>
      busyButton(leave, async () => {
        if (
          !(await uiConfirm(
            `Let the agent decide ${m.open.map((d) => d.id).join(", ")}? The next round chooses each one itself and reports its choice in the hand-off.`,
            "Let it decide"
          ))
        )
          return;
        let saved = 0;
        for (const d of m.open) {
          if (!(await save("answer_workflow_decision", { id: d.id, answer: AGENT_DECIDES }, ""))) break;
          saved += 1;
        }
        if (saved) flashToast(`${saved} decision${saved === 1 ? "" : "s"} left to the agent`);
        await rebuild();
      });
    bulk.appendChild(leave);
  }
  if (bulk.children.length) head.appendChild(bulk);
  body.appendChild(head);

  if (!sum.total) {
    const empty = document.createElement("div");
    empty.className = "wf-dec-empty";
    empty.innerHTML =
      `<div class="wf-dec-empty-mark">❓</div><p>No decisions yet.</p>` +
      `<p class="dim">When an agent needs you to choose, it lists the question in its hand-off as ` +
      `<code>- [D1] question — options: a) … b) … — recommended: a</code>, and it lands here.</p>`;
    body.appendChild(empty);
    return;
  }

  // ── Filter + search.
  const tools = document.createElement("div");
  tools.className = "wf-dec-tools";
  const seg = document.createElement("div");
  seg.className = "wf-seg";
  for (const [key, label] of [
    ["open", `Open (${sum.open})`],
    ["answered", `Settled (${sum.answered + sum.dropped})`],
    ["all", `All (${sum.total})`],
  ]) {
    const b = document.createElement("button");
    b.textContent = label;
    if (ts.decFilter === key) b.classList.add("on");
    b.onclick = () => {
      if (ts.decFilter === key) return;
      ts.decFilter = key;
      buildWorkflowView(root, project, slug);
    };
    seg.appendChild(b);
  }
  const search = document.createElement("input");
  search.type = "search";
  search.className = "wf-dec-search";
  search.placeholder = "Search decisions…";
  search.value = ts.decQuery;
  tools.append(seg, search);
  body.appendChild(tools);

  const list = document.createElement("div");
  list.className = "wf-decisions";
  body.appendChild(list);
  const paint = () => {
    list.innerHTML = "";
    const rows = filterDecisions(m, ts.decFilter, ts.decQuery);
    if (!rows.length) {
      const none = document.createElement("p");
      none.className = "hint";
      none.textContent = ts.decQuery
        ? "No decision matches."
        : ts.decFilter === "open"
          ? "Nothing is waiting on you — every decision is settled."
          : "Nothing here yet.";
      list.appendChild(none);
      return;
    }
    for (const d of rows) list.appendChild(d.status === "open" ? openCard(d) : settledCard(d));
  };
  search.oninput = () => {
    ts.decQuery = search.value;
    paint();
  };

  function cardHead(d, extra = "") {
    const age = decisionAge(d, iteration);
    const h = document.createElement("div");
    h.className = "wf-decision-head";
    h.innerHTML =
      `<span class="wf-decision-id">${escapeHtml(d.id)}</span>` +
      `<span class="wf-decision-text">${wfInlineMd(d.text)}</span>` +
      extra;
    const meta = document.createElement("div");
    meta.className = "wf-decision-meta";
    if (age.text) {
      const a = document.createElement("span");
      a.textContent = age.text;
      if (age.stale && d.status === "open") a.className = "wf-decision-stale";
      meta.appendChild(a);
    }
    return [h, meta];
  }

  function openCard(d) {
    const card = document.createElement("section");
    card.className = "wf-decision open";
    const [h, meta] = cardHead(d);
    card.append(h, meta);
    if (d.options.length) {
      const opts = document.createElement("div");
      opts.className = "wf-decision-options";
      for (const o of d.options) {
        const b = document.createElement("button");
        b.type = "button";
        b.className = `wf-decision-option${o.recommended ? " recommended" : ""}`;
        b.innerHTML =
          `<span class="wf-decision-key">${escapeHtml(o.key)}</span>` +
          `<span class="wf-decision-option-text">${wfInlineMd(o.text)}</span>` +
          (o.recommended ? `<span class="wf-chip wf-done">recommended</span>` : "") +
          (jevPicks[d.id] && jevPicks[d.id].label === o.key
            ? `<span class="wf-chip wf-jev" title="Jev picks this option">Jev · ${Math.round(jevPicks[d.id].p * 100)}%</span>`
            : "");
        b.title = `Answer ${d.id} with ${o.key}`;
        b.onclick = () => busyButton(b, () => answer(d.id, o.label));
        opts.appendChild(b);
      }
      card.appendChild(opts);
    }
    if (d.recommendedText) {
      const rec = document.createElement("div");
      rec.className = "wf-decision-rec";
      rec.innerHTML = `<span class="wf-chip wf-done">recommended</span> ${wfInlineMd(d.recommendedText)}`;
      card.appendChild(rec);
    }
    const free = document.createElement("div");
    free.className = "wf-decision-free";
    const ta = document.createElement("textarea");
    ta.rows = 2;
    ta.placeholder = d.options.length ? "Or answer in your own words… (⌘↵)" : "Your answer… (⌘↵)";
    free.appendChild(ta);
    card.appendChild(free);

    const actions = document.createElement("div");
    actions.className = "wf-inline-actions wf-decision-actions";
    const send = document.createElement("button");
    send.className = "primary";
    send.textContent = "Answer";
    send.disabled = true;
    ta.oninput = () => (send.disabled = !ta.value.trim());
    send.onclick = () => busyButton(send, () => answer(d.id, ta.value.trim()));
    ta.onkeydown = (ev) => {
      if (ev.key === "Enter" && (ev.metaKey || ev.ctrlKey) && ta.value.trim()) {
        ev.preventDefault();
        send.click();
      }
    };
    const recOpt = d.options.find((o) => o.recommended);
    if (recOpt || d.recommendedText) {
      const take = document.createElement("button");
      take.textContent = "✓ Take the recommendation";
      take.title = recOpt ? `Answer with ${recOpt.label}` : `Answer: ${d.recommendedText}`;
      take.onclick = () => busyButton(take, () => answer(d.id, recOpt ? recOpt.label : d.recommendedText));
      actions.appendChild(take);
    }
    actions.appendChild(send);
    const delegate = document.createElement("button");
    delegate.className = "wf-dec-delegate";
    delegate.textContent = "🤖 Let the agent decide";
    delegate.title = "The next round chooses itself — the recommendation unless what it learns argues otherwise — and says which and why";
    delegate.onclick = () => busyButton(delegate, () => answer(d.id, AGENT_DECIDES));
    actions.appendChild(delegate);
    const talk = document.createElement("button");
    talk.textContent = "💬 Discuss…";
    talk.title = "Open a discussion about this decision with an agent that knows the item";
    talk.onclick = () => busyButton(talk, () => wfDiscuss(item, { topic: decisionTopic(d) }));
    const dropBtn = document.createElement("button");
    dropBtn.className = "wf-decision-drop";
    dropBtn.textContent = "Drop";
    dropBtn.title = "Nobody needs to answer this any more — it stops being handed to rounds";
    dropBtn.onclick = () => busyButton(dropBtn, () => drop(d.id));
    actions.append(talk, dropBtn);
    card.appendChild(actions);
    return card;
  }

  function settledCard(d) {
    const card = document.createElement("section");
    card.className = `wf-decision settled ${d.status}`;
    const pill =
      d.status === "dropped"
        ? `<span class="wf-chip">dropped</span>`
        : d.delegated
          ? `<span class="wf-chip wf-pr">agent decides · ${escapeHtml(d.state)}</span>`
        : `<span class="wf-chip ${d.deliveredIteration || d.state !== "goes to the next round" ? "wf-done" : "wf-review"}">${escapeHtml(d.state)}</span>`;
    const [h, meta] = cardHead(d, pill);
    card.append(h, meta);
    if (d.status === "answered") {
      const a = document.createElement("div");
      a.className = `wf-decision-answer${d.delegated ? " delegated" : ""}`;
      a.innerHTML = d.delegated
        ? `<span class="wf-decision-answer-mark">🤖</span> Left to the agent — it chooses and reports its choice in the hand-off`
        : `<span class="wf-decision-answer-mark">→</span> ${wfInlineMd(d.answer)}`;
      card.appendChild(a);
    }
    const actions = document.createElement("div");
    actions.className = "wf-inline-actions wf-decision-actions";
    const change = document.createElement("button");
    change.textContent = d.status === "answered" ? (d.delegated ? "Decide it myself…" : "Change answer…") : "Answer it after all…";
    change.onclick = () =>
      busyButton(change, async () => {
        const text = await uiTextPrompt(`${d.id}: ${d.text}`, d.delegated ? "" : d.answer, "Answer");
        if (text && text.trim()) await answer(d.id, text.trim());
      });
    actions.appendChild(change);
    card.appendChild(actions);
    return card;
  }

  paint();
}

async function renderWfPrsView(body, root, item) {
  body.innerHTML = "";
  const board = prBoard(item);
  body.classList.add("wf-wide-view");
  const bar = document.createElement("div");
  bar.className = "wf-doc-tools wf-itemprs-bar";
  const line = document.createElement("span");
  line.className = "wf-itemprs-summary-line";
  line.textContent = `${prCountsText(board.counts)} · ${checkedAgo(board.checkedAt)}`;
  if (board.errors) {
    const w = document.createElement("span");
    w.className = "wf-warn";
    w.textContent = ` · ${board.errors} not reached on the last refresh`;
    line.appendChild(w);
  }
  const refresh = document.createElement("button");
  refresh.className = "icon-btn wide";
  refresh.innerHTML = `${svgIcon("reload", 12)}<span>Refresh all</span>`;
  refresh.title = "Ask GitHub about every PR of this item now, several at a time";
  refresh.onclick = () =>
    busyButton(refresh, async () => {
      try {
        await invoke("refresh_workflow_pr", { project: item.project, slug: item.slug, force: true });
      } catch (e) {
        flashToast(`Refresh failed: ${e}`);
      }
      await refreshWorkflows();
      const fresh = wfItem(item.project, item.slug) || item;
      renderWfPrsView(body, root, fresh);
    });
  const openAll = document.createElement("button");
  openAll.className = "icon-btn wide";
  const live = board.groups.flatMap((g) => g.prs).filter((p) => p.state !== "MERGED" && p.state !== "CLOSED");
  openAll.innerHTML = `${svgIcon("external-link", 12)}<span>Open ${live.length} open PR${live.length === 1 ? "" : "s"}</span>`;
  openAll.disabled = !live.length;
  openAll.onclick = () => openLinks(live.map((p) => p.url));
  bar.append(line, refresh, openAll);
  body.appendChild(bar);
  // Groups flow into columns when the tab is wide enough.
  const grid = document.createElement("div");
  grid.className = "wf-itemprs-grid";
  body.appendChild(grid);

  for (const g of board.groups) {
    const sec = document.createElement("section");
    sec.className = "wf-tl-card wf-itemprs-group";
    if (g.title) {
      const h = document.createElement("div");
      h.className = "wf-tl-head";
      const t = document.createElement("span");
      t.className = "wf-tl-title";
      t.textContent = g.title;
      h.appendChild(t);
      if (g.state) {
        const b = document.createElement("span");
        b.className = `wf-chip wf-wave-chip wf-wave-chip-${g.state}`;
        b.textContent = waveStateLabel(g.state);
        h.appendChild(b);
      }
      const n = document.createElement("span");
      n.className = "wf-tl-date";
      n.textContent = `${g.prs.length} PR${g.prs.length === 1 ? "" : "s"}`;
      h.appendChild(n);
      sec.appendChild(h);
    }
    if (!g.prs.length) {
      const p = document.createElement("p");
      p.className = "dim";
      p.textContent = "No PR yet.";
      sec.appendChild(p);
    }
    for (const pr of g.prs) {
      const row = document.createElement("div");
      row.className = "wf-itemprs-row";
      row.appendChild(wfPrStateChip(item, root, pr));
      const facts = document.createElement("span");
      facts.className = "wf-itemprs-facts dim";
      const bits = [pr.primary ? "primary" : "linked"];
      if (pr.stack) bits.push(`stack ${prStackLabel(pr)}`);
      if (pr.headRef) bits.push(pr.baseRef ? `${pr.headRef} → ${pr.baseRef}` : pr.headRef);
      facts.textContent = bits.join(" · ");
      row.appendChild(facts);
      if (pr.unanswered > 0) {
        const t = document.createElement("span");
        t.className = "wf-itemprs-threads";
        t.textContent = `${pr.unanswered} thread${pr.unanswered === 1 ? "" : "s"} to answer`;
        row.appendChild(t);
      }
      if (pr.error) {
        const e = document.createElement("span");
        e.className = "wf-warn wf-itemprs-error";
        e.textContent = `not refreshed: ${pr.error}`;
        row.appendChild(e);
      }
      const more = document.createElement("button");
      more.className = "icon-btn mini";
      more.innerHTML = svgIcon("kebab", 14);
      more.title = "This PR's actions";
      more.onclick = (ev) => {
        ev.stopPropagation();
        const r = more.getBoundingClientRect();
        showContextMenu(r.left, r.bottom, wfPrMenu(item, pr, root));
      };
      row.appendChild(more);
      sec.appendChild(row);
    }
    grid.appendChild(sec);
  }
}

async function renderWfSubView(body, root, item, ts) {
  const { project, slug } = item;
  // The plan is the one doc with versions, so it gets two readers of its own:
  // the live document, and its history.
  if (ts.subView === "plan") return renderWfPlanView(body, root, item, ts);
  if (ts.subView === "revisions") return renderWfRevisionsView(body, root, item, ts);
  if (ts.subView === "waves") return renderWfWavesView(body, root, item, ts);
  if (ts.subView === "prs") return renderWfPrsView(body, root, item, ts);
  if (ts.subView === "decisions") return renderWfDecisionsView(body, root, item, ts);
  if (ts.subView === "explainPlan") return renderWfExplainView(body, root, item, ts, "plan");
  if (ts.subView === "explainDiff") return renderWfExplainView(body, root, item, ts, "diff");
  if (ts.subView === "drift") return renderWfExplainView(body, root, item, ts, "drift");
  if (ts.subView === "review" || ts.subView === "agentReview" || ts.subView === "handoff") {
    const doc =
      ts.subView === "review"
        ? "review.md"
        : ts.subView === "handoff"
          ? "handoff.md"
          : "agent-review.md";
    body.innerHTML = "<p class='hint'>loading…</p>";
    let text = "";
    try {
      text = await invoke("get_workflow_doc", { project, slug, doc });
    } catch (e) {
      body.innerHTML = `<p class='hint'>failed: ${escapeHtml(e)}</p>`;
      return;
    }
    body.innerHTML = "";
    // What this document is and who writes it. The two review tabs are the
    // reason: their names alone left "which of these is which" to be inferred
    // from the contents.
    const caption = document.createElement("p");
    caption.className = "wf-doc-caption dim";
    caption.textContent =
      ts.subView === "review"
        ? "Your change requests, one section per round — written when you press ✎ Request changes, and the first thing the next agent round reads. clash appends; agents only read."
        : ts.subView === "handoff"
          ? "The workflow agent's note from the end of its last phase — what it did, what it is unsure about, what it checked, and the step it suggests next. Rewritten every phase; clash only reads it."
          : "What the agent review rounds found: verdict, findings and what each round published. Appended by the reviewer, never edited by clash — code findings also arrive as comments on the Diff tab.";
    body.appendChild(caption);

    const tools = document.createElement("div");
    tools.className = "wf-doc-tools";
    const edit = document.createElement("button");
    edit.className = "icon-btn wide";
    edit.innerHTML = `${svgIcon("pencil", 12)}<span>Edit ${doc}</span>`;
    edit.onclick = (ev) =>
      openScratchInEditor(
        { path: `${item.path}/${doc}`, title: `${slug} ${doc}` },
        ev.clientX,
        ev.clientY
      );
    tools.appendChild(edit);
    body.appendChild(tools);
    const md = document.createElement("div");
    md.className = "wf-md";
    if (text.trim()) {
      renderMarkdown(md, text);
      if (ts.subView === "agentReview") wfDecorateConfidence(md);
      // Structure documents carry mermaid diagrams; other docs may too.
      renderMermaidIn(md);
    } else
      md.innerHTML = `<p class="hint">${
        ts.subView === "review"
          ? "no review notes yet — they accumulate when you request changes"
          : ts.subView === "handoff"
            ? "no hand-off yet — the workflow agent writes one at the end of each phase"
            : "no agent reviews yet — each round appends its findings here"
      }</p>`;

    // Rounds accumulate top-down, so a long report opens on round 1 — the one
    // the user has already read. Jump chips per section + land on the latest.
    if (ts.subView === "agentReview" && text.trim()) {
      const heads = [...md.querySelectorAll("h2")];
      if (heads.length > 1) {
        const nav = document.createElement("div");
        nav.className = "wf-round-nav";
        heads.forEach((h) => {
          const chip = document.createElement("button");
          const m = /^Review (\d+)/.exec(h.textContent || "");
          chip.textContent = m ? `Round ${m[1]}` : wfShort(h.textContent, 24);
          chip.onclick = () => h.scrollIntoView({ block: "start" });
          nav.appendChild(chip);
        });
        body.appendChild(nav);
      }
      if (heads.length)
        requestAnimationFrame(() => heads[heads.length - 1].scrollIntoView({ block: "start" }));
    }
    body.appendChild(md);
    return;
  }

  // Timeline: one newest-first feed joining the change rounds (with the note
  // that caused each — the "why" the flat history list never showed), the
  // agent review rounds (verdict + published), the snapshots and the item's
  // creation. Merge/ordering is the pure timelineModel (wf-timeline.js).
  if (ts.subView === "history") {
    body.innerHTML = "<p class='hint'>loading timeline…</p>";
    let data = null;
    try {
      data = await invoke("get_workflow_timeline", { project, slug });
    } catch (e) {
      body.innerHTML = `<p class='hint'>failed: ${escapeHtml(e)}</p>`;
      return;
    }
    body.innerHTML = "";
    const events = timelineModel({
      iterations: data.iterations,
      reviews: data.reviews,
      history: data.history,
      planSnapshots: data.planSnapshots,
      hasPlanPhase: wfHasPlanPhase(item),
      createdAt: item.meta.createdAt || 0,
      mode: item.meta.mode || "full",
    });
    if (events.length <= 1) {
      body.innerHTML =
        "<p class='hint'>nothing here yet — each Request-changes and each agent review round adds a card (the diff, the plan and the note of every round stay reachable here)</p>";
      return;
    }
    const feed = document.createElement("div");
    feed.className = "wf-timeline";
    const current = item.meta.iteration || 1;
    const drill = (links, label, subView, iteration, title) => {
      const a = document.createElement("span");
      a.className = "wf-history-link";
      a.textContent = label;
      if (title) a.title = title;
      a.onclick = () => {
        ts.subView = subView;
        ts.iteration = iteration;
        buildWorkflowView(root, project, slug);
      };
      links.appendChild(a);
    };
    // A plan link opens the Plan tab at the revision that iteration ended
    // with. The mapping is resolved on click, not now: revisions are recorded
    // continuously, so the answer changes while this card is on screen, and
    // rendering it into every link would go stale.
    const planDrill = (links, label, iteration, compare, title) => {
      const a = document.createElement("span");
      a.className = "wf-history-link";
      a.textContent = label;
      if (title) a.title = title;
      a.onclick = async () => {
        let n = null;
        try {
          const versions = await invoke("list_workflow_plan_versions", { project, slug });
          n = planVersionForIteration(versions, iteration);
        } catch (e) {
          console.error("list_workflow_plan_versions failed:", e);
        }
        // Nothing recorded for that iteration: land on the live plan rather
        // than on an empty comparison.
        ts.subView = n == null ? "plan" : "revisions";
        ts.iteration = null;
        ts.planVersion = compare ? null : n;
        ts.planCompare = compare && n != null;
        ts.planBase = compare ? n : null;
        buildWorkflowView(root, project, slug);
      };
      links.appendChild(a);
    };
    for (const ev of events) {
      const card = document.createElement("div");
      card.className = `wf-tl-card ${ev.kind}`;
      const head = document.createElement("div");
      head.className = "wf-tl-head";
      card.appendChild(head);

      if (ev.kind === "change-round") {
        head.innerHTML =
          `<span class="wf-tl-dot">✎</span>` +
          `<span class="wf-tl-title">Change round — iteration ${ev.iteration}</span>` +
          `<span class="dim">${
            ev.iteration === current ? "current" : `superseded by it.${ev.iteration + 1}`
          }</span>` +
          `<span class="spacer"></span>` +
          `<span class="wf-tl-date">${escapeHtml(ev.date)}</span>`;
        if (ev.note.trim()) {
          const note = document.createElement("div");
          note.className = "wf-md wf-tl-note";
          renderMarkdown(note, ev.note);
          card.appendChild(note);
        } else {
          card.appendChild(
            Object.assign(document.createElement("p"), {
              className: "hint",
              textContent: "no note recorded for this round",
            })
          );
        }
        if (ev.annotations.length) {
          card.appendChild(
            Object.assign(document.createElement("div"), {
              className: "wf-tl-annotations dim",
              textContent: `💬 ${ev.annotations.length} annotation${
                ev.annotations.length > 1 ? "s" : ""
              } sent with this round`,
            })
          );
        }
        const links = document.createElement("div");
        links.className = "wf-tl-links";
        // Both plan links land on the Plan tab, selected at this version —
        // one reader for the plan, versions and all, instead of two
        // look-alike drill-downs that could drift apart.
        if (ev.hasPlanDiff)
          planDrill(
            links,
            "plan diff →",
            ev.iteration,
            true,
            "What this round changed in the plan"
          );
        if (ev.hasPlanSnapshot)
          planDrill(
            links,
            `plan @ it.${ev.iteration} →`,
            ev.iteration,
            false,
            "The full plan text as it stood at this iteration"
          );
        if (ev.hasCodeDiff)
          drill(links, "code diff →", "diff", ev.iteration, "The diff as reviewed at this iteration");
        if (links.childNodes.length) card.appendChild(links);
      } else if (ev.kind === "agent-review") {
        const what = [ev.target, ev.depth].filter(Boolean).join(" · ");
        head.innerHTML =
          `<span class="wf-tl-dot">⌕</span>` +
          `<span class="wf-tl-title">Agent review — round ${ev.round}${
            what ? ` · ${escapeHtml(what)}` : ""
          }</span>` +
          `<span class="spacer"></span>` +
          `<span class="wf-tl-date">${escapeHtml(ev.date)}</span>`;
        if (ev.verdict) {
          card.appendChild(
            Object.assign(document.createElement("div"), {
              className: "wf-tl-verdict",
              textContent: ev.verdict,
            })
          );
        }
        card.appendChild(
          Object.assign(document.createElement("div"), {
            className: "wf-tl-published dim",
            textContent: ev.published.length
              ? `Published: ${ev.published.join(" · ")}`
              : "Nothing published — findings are local to this item",
          })
        );
        const links = document.createElement("div");
        links.className = "wf-tl-links";
        const a = document.createElement("span");
        a.className = "wf-history-link";
        a.textContent = "open report →";
        a.onclick = () => {
          ts.subView = "agentReview";
          buildWorkflowView(root, project, slug);
        };
        links.appendChild(a);
        card.appendChild(links);
      } else {
        const when = ev.stamp ? new Date(ev.stamp).toLocaleString() : "";
        head.innerHTML =
          `<span class="wf-tl-dot">＋</span>` +
          `<span class="wf-tl-title">Item created — ${escapeHtml(ev.mode || "full")} mode</span>` +
          `<span class="spacer"></span>` +
          `<span class="wf-tl-date">${escapeHtml(when)}</span>`;
      }
      feed.appendChild(card);
    }
    body.appendChild(feed);
    return;
  }

  // Per-item settings: the knobs that differ item by item (global ones live
  // in the sidebar SETTINGS panel), plus the item's facts in one place.
  if (ts.subView === "settings") {
    body.innerHTML = "";
    const wrap = document.createElement("div");
    wrap.className = "wf-settings";

    // One patch command serves every knob on this tab. It deliberately does
    // NOT rebuild the view: nothing here is derived from the values being
    // edited (the session-name hint shows both cases), and a rebuild lands
    // after `change` has already moved focus to the next field — which would
    // then be torn out from under the caret. `committed` is what a failed save
    // reverts to; the `item.meta` this tab was built from goes stale the
    // moment any other knob saves.
    const committed = {
      title: item.meta.title || "",
      base: item.meta.base || "",
      description: item.meta.description || "",
      bareSessionNames: !!item.meta.bareSessionNames,
      interactionDefault: ["interactive", "autonomous"].includes(item.meta.interactionDefault)
        ? item.meta.interactionDefault
        : "",
      prSkill: item.meta.prSkill || "",
      ticket: item.meta.ticket || "",
      agentSetting: item.meta.agentSetting || "",
      workInPlace: !!item.meta.workInPlace,
      prStacking: item.meta.prStacking || "",
    };
    const save = async (patch, revert) => {
      try {
        const meta = await invoke("set_workflow_item_settings", { project, slug, ...patch });
        wfSelfWriteAt = Date.now();
        // The backend normalizes some values (title whitespace, an `origin/`
        // prefix on the base); commit what it stored.
        for (const k of Object.keys(patch)) if (k in meta) patch[k] = meta[k];
        Object.assign(committed, patch);
        await refreshWorkflows();
      } catch (e) {
        if (revert) revert();
        uiAlert(`Save failed: ${e}`);
      }
    };

    const intent = document.createElement("fieldset");
    intent.className = "wf-settings-group";
    const ilg = document.createElement("legend");
    ilg.textContent = "Intent";
    intent.appendChild(ilg);
    const titleRow = document.createElement("label");
    titleRow.className = "wf-settings-row";
    titleRow.appendChild(document.createTextNode("Title "));
    const titleInput = document.createElement("input");
    titleInput.type = "text";
    titleInput.className = "wf-settings-title";
    titleInput.spellcheck = false;
    titleInput.value = committed.title;
    titleInput.title =
      "The item's name — on its card, tab, header and the agent sessions launched from now on. The item's folder keeps the slug it was created with.";
    titleInput.onchange = () => {
      if (!titleInput.value.trim()) {
        titleInput.value = committed.title;
        return;
      }
      save({ title: titleInput.value }, () => (titleInput.value = committed.title)).then(() => {
        titleInput.value = committed.title;
        const tab = state.open.get(`view:workflow:${wfKey(project, slug)}`);
        if (tab) {
          tab.name = `⧉ ${committed.title}`;
          renderTabs();
          const h = tab.el.querySelector(".wf-head .wf-title");
          if (h) h.textContent = committed.title;
        }
      });
    };
    titleRow.appendChild(titleInput);
    intent.appendChild(titleRow);
    const desc = document.createElement("textarea");
    desc.className = "wf-settings-desc";
    desc.rows = 4;
    desc.spellcheck = false;
    desc.placeholder = "What is being built and why — the planning agent reads this first.";
    desc.value = item.meta.description || "";
    desc.title =
      "The item's free-form intent, in your words. The planning agent reads it before its requirements discussion; refine it any time before launching a plan round.";
    desc.onchange = () =>
      save({ description: desc.value.trim() }, () => (desc.value = committed.description));
    intent.appendChild(desc);
    wrap.appendChild(intent);

    const sessions = document.createElement("fieldset");
    sessions.className = "wf-settings-group";
    const lg = document.createElement("legend");
    lg.textContent = "Sessions";
    sessions.appendChild(lg);
    const row = document.createElement("label");
    row.className = "wf-settings-row";
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = !item.meta.bareSessionNames;
    cb.onchange = () =>
      save({ bareSessionNames: !cb.checked }, () => (cb.checked = !committed.bareSessionNames));
    row.appendChild(cb);
    row.appendChild(document.createTextNode(" Prefix agent sessions with the item title"));
    sessions.appendChild(row);
    const hint = document.createElement("p");
    hint.className = "hint";
    hint.textContent = `On: “${wfSessionName({ ...item, meta: { ...item.meta, bareSessionNames: false } }, "implement")}” · Off: “implement”. Applies to sessions launched from now on.`;
    sessions.appendChild(hint);
    wrap.appendChild(sessions);

    const agents = document.createElement("fieldset");
    agents.className = "wf-settings-group";
    const alg = document.createElement("legend");
    alg.textContent = "Agents";
    agents.appendChild(alg);

    const agentRow = document.createElement("label");
    agentRow.className = "wf-settings-row";
    agentRow.appendChild(document.createTextNode("Agent CLI "));
    const agentSel = document.createElement("select");
    for (const [v, l] of [
      ["", "inherit global setting"],
      ["ask", "ask at every step"],
      ["claude", "Claude Code"],
      ["omp", "OMP"],
      ["hermes", "Hermes"],
    ]) {
      const o = document.createElement("option");
      o.value = v;
      o.textContent = l;
      agentSel.appendChild(o);
    }
    agentSel.value = committed.agentSetting;
    agentSel.onchange = () =>
      save({ agentSetting: agentSel.value }, () => (agentSel.value = committed.agentSetting));
    agentSel.title =
      "Which agent CLI this item's sessions run on — per-item override of Settings → Workflows → Workflow agent. 'ask' asks at every start, pre-selecting the agent last used.";
    agentRow.appendChild(agentSel);
    agents.appendChild(agentRow);

    const modeRow = document.createElement("label");
    modeRow.className = "wf-settings-row";
    modeRow.appendChild(document.createTextNode("Rounds run "));
    const modeSel = document.createElement("select");
    for (const [v, l] of [
      ["", "ask me when they start (default)"],
      ["interactive", "interactive"],
      ["autonomous", "autonomous"],
    ]) {
      const o = document.createElement("option");
      o.value = v;
      o.textContent = l;
      modeSel.appendChild(o);
    }
    modeSel.value = ["interactive", "autonomous"].includes(item.meta.interactionDefault)
      ? item.meta.interactionDefault
      : "";
    modeSel.onchange = () =>
      save({ interactionDefault: modeSel.value }, () => (modeSel.value = committed.interactionDefault));
    modeSel.title =
      "How this item's agent rounds run unless chosen at launch: the review composer pre-selects it, and one-click launches (revise, explain, answer PR comments) apply it directly.";
    modeRow.appendChild(modeSel);
    agents.appendChild(modeRow);

    const prRow = document.createElement("label");
    prRow.className = "wf-settings-row";
    prRow.appendChild(document.createTextNode("PR skill "));
    const prInput = document.createElement("input");
    prInput.type = "text";
    prInput.spellcheck = false;
    prInput.placeholder = "inherit global setting";
    prInput.value = item.meta.prSkill || "";
    prInput.title =
      "Per-item override of Settings → Workflows → PR skill. Empty inherits the global value; “none” disables the skill for this item.";
    prInput.onchange = () =>
      save({ prSkill: prInput.value.trim() }, () => (prInput.value = committed.prSkill));
    prRow.appendChild(prInput);
    agents.appendChild(prRow);


    const stackRow = document.createElement("label");
    stackRow.className = "wf-settings-row";
    stackRow.appendChild(document.createTextNode("PR stacking "));
    const stackSel = document.createElement("select");
    for (const [v, l] of [
      ["", "inherit global setting"],
      ["on", "on — order the PRs into a stack"],
      ["off", "off"],
    ]) {
      const o = document.createElement("option");
      o.value = v;
      o.textContent = l;
      stackSel.appendChild(o);
    }
    stackSel.value = committed.prStacking;
    stackSel.onchange = () =>
      save({ prStacking: stackSel.value }, () => (stackSel.value = committed.prStacking));
    stackSel.title =
      "Per-item override of Settings → Workflows → PR stacking. On GitHub, PRs whose base branch is another's head are ordered base → tip: chips show the layer, PR actions default to the whole stack and reviews read each layer against its parent.";
    stackRow.appendChild(stackSel);
    agents.appendChild(stackRow);
    if (item.prStacking) {
      const stackHint = document.createElement("p");
      stackHint.className = "hint";
      stackHint.textContent = item.prStack
        ? `Stack: ${itemPrs(item.meta, item.prStack)
            .filter((p) => p.stack)
            .map((p) => prChipLabel(p))
            .join(" → ")}`
        : item.prStackIssue
          ? `Stack unclear: ${item.prStackIssue}.`
          : "No stack: none of this item's PRs builds on another (branches are read on each PR refresh).";
      agents.appendChild(stackHint);
    }
    wrap.appendChild(agents);

    // Where the agents work. Once a worktree exists it is the item's checkout,
    // so the choice is only offered before that (the backend refuses it too).
    const workspace = document.createElement("fieldset");
    workspace.className = "wf-settings-group";
    const wlg = document.createElement("legend");
    wlg.textContent = "Workspace";
    workspace.appendChild(wlg);
    const wsRow = document.createElement("label");
    wsRow.className = "wf-settings-row";
    const wsCb = document.createElement("input");
    wsCb.type = "checkbox";
    wsCb.checked = committed.workInPlace;
    const hasWorktree = !!(item.meta.worktree || "").trim();
    wsCb.disabled = hasWorktree;
    wsCb.onchange = () =>
      save({ workInPlace: wsCb.checked }, () => (wsCb.checked = committed.workInPlace));
    wsRow.appendChild(wsCb);
    wsRow.appendChild(document.createTextNode(" Work in the repository itself — never create a worktree"));
    workspace.appendChild(wsRow);
    const wsHint = document.createElement("p");
    wsHint.className = "hint";
    wsHint.textContent = hasWorktree
      ? `This item works in its worktree: ${item.meta.worktree}`
      : "Off: planning reads the repository in place, and the first round that writes code creates a worktree and branch. A directory that is not a git repository is always used in place.";
    workspace.appendChild(wsHint);
    wrap.appendChild(workspace);

    const diffGroup = document.createElement("fieldset");
    diffGroup.className = "wf-settings-group";
    const dlg = document.createElement("legend");
    dlg.textContent = "Diff";
    diffGroup.appendChild(dlg);
    const baseRow = document.createElement("label");
    baseRow.className = "wf-settings-row";
    baseRow.appendChild(document.createTextNode("Diff base "));
    const baseInput = document.createElement("input");
    baseInput.type = "text";
    baseInput.spellcheck = false;
    baseInput.placeholder = "origin default branch";
    baseInput.value = committed.base;
    baseInput.title =
      "The branch on origin the item's diff is taken against (from the merge-base). Empty uses the origin default branch; set it when the work targets another branch, e.g. a release branch.";
    baseInput.onchange = () =>
      save({ base: baseInput.value.trim() }, () => (baseInput.value = committed.base)).then(
        () => (baseInput.value = committed.base)
      );
    baseRow.appendChild(baseInput);
    diffGroup.appendChild(baseRow);
    wrap.appendChild(diffGroup);

    const sharing = document.createElement("fieldset");
    sharing.className = "wf-settings-group";
    const slg = document.createElement("legend");
    slg.textContent = "Sharing";
    sharing.appendChild(slg);
    const jiraRow = document.createElement("label");
    jiraRow.className = "wf-settings-row";
    jiraRow.appendChild(document.createTextNode("Ticket "));
    const jiraInput = document.createElement("input");
    jiraInput.type = "text";
    jiraInput.spellcheck = false;
    jiraInput.placeholder =
      detectTicketKey(item.meta.title, item.meta.branch, item.slug) || "PROJ-123";
    jiraInput.value = item.meta.ticket || "";
    jiraInput.title =
      "The ticket the share dialog's Post to Jira / Post to Linear pre-fills. Remembered automatically after a successful post; empty falls back to detecting one in the title/branch.";
    jiraInput.onchange = () =>
      save({ ticket: jiraInput.value.trim() }, () => (jiraInput.value = committed.ticket));
    jiraRow.appendChild(jiraInput);
    sharing.appendChild(jiraRow);
    wrap.appendChild(sharing);

    const facts = document.createElement("fieldset");
    facts.className = "wf-settings-group";
    const flg = document.createElement("legend");
    flg.textContent = "Item";
    facts.appendChild(flg);
    const dl = document.createElement("dl");
    dl.className = "wf-settings-facts";
    const fact = (label, value) => {
      if (!value) return;
      const dt = document.createElement("dt");
      dt.textContent = label;
      const dd = document.createElement("dd");
      dd.textContent = value;
      dl.append(dt, dd);
    };
    fact("Mode", item.meta.mode || "full");
    fact("Repository", item.meta.repoPath);
    fact("Branch", item.meta.branch);
    fact("Worktree", item.meta.worktree);
    fact("Created", item.meta.createdAt ? new Date(item.meta.createdAt).toLocaleString() : "");
    facts.appendChild(dl);
    wrap.appendChild(facts);

    body.appendChild(wrap);
    return;
  }

  // diff sub-view
  renderWfDiffView(body, root, item, ts);
}

// Collapse guards for big diffs: files above this many changed lines render
// collapsed; a whole diff above the total starts with every file collapsed.
const WF_FILE_COLLAPSE_LINES = 1500;
const WF_DIFF_COLLAPSE_TOTAL = 20000;

/// Diff sub-view: source/iteration switcher + per-file hunks with line
/// numbers. Sources are the item's own diff (live or a history iteration,
/// annotatable) and — multi-repo work — any linked PR's diff, fetched from
/// the forge and **view-only**: annotations anchor to the item's diff, never
/// to a repository clash has no checkout of.
/// Above a workspace item's diff: one row per repository it touches, each
/// worktree opening in the diff viewer (its changes since it left the base).
/// The diff below holds every repository, its files under the repository's
/// name, and takes comments like any item's.
function wfRepoStrip(item) {
  const body = document.createElement("div");
  body.className = "wf-repo-strip";
  const intro = document.createElement("p");
  intro.className = "hint";
  intro.textContent =
    "This item's code is in several repositories: below, every file is under its repository's name, and comments work as anywhere. Open one repository in the diff viewer:";
  body.appendChild(intro);
  const base = (item.meta.base || "").trim() || "origin/HEAD";
  for (const r of item.repos) {
    const row = document.createElement("div");
    row.className = "wf-repo-row";
    const name = document.createElement("strong");
    name.textContent = r.name;
    row.appendChild(name);
    const facts = document.createElement("span");
    facts.className = "hint";
    facts.textContent = r.worktrees.length
      ? ` ${r.worktrees.map((w) => w.branch).join(", ")}`
      : r.branches.length
        ? ` branch ${r.branches.join(", ")} (no worktree)`
        : " PRs only";
    row.appendChild(facts);
    for (const w of r.worktrees) {
      const b = document.createElement("button");
      b.textContent = r.worktrees.length > 1 ? `± ${w.branch}` : "± Open changes";
      b.title = `${w.path} — changes since it left ${base}`;
      b.onclick = () =>
        openDiffViewer({
          key: `view:changes:${w.path}@${base}`,
          title: `${r.name} · ${w.branch}`,
          dir: w.path,
          target: "merge-base",
          rev: base,
        });
      row.appendChild(b);
    }
    body.appendChild(row);
  }
  return body;
}

async function renderWfDiffView(body, root, item, ts) {
  const { project, slug } = item;
  const linkedPrs = itemPrs(item.meta).filter((p) => !p.primary);
  // A restored tab can point at a PR that has since been unlinked.
  if (ts.diffSource && !linkedPrs.some((p) => p.url === ts.diffSource)) ts.diffSource = null;
  const linkedView = !!ts.diffSource;
  body.innerHTML = "<p class='hint'>loading diff…</p>";
  let text = "";
  let anchored = [];
  try {
    if (linkedView) {
      text = await invoke("get_linked_pr_diff", { project, slug, url: ts.diffSource });
    } else {
      text = await invoke("get_workflow_diff", { project, slug, iteration: ts.iteration });
      anchored = await invoke("get_anchored_annotations", { project, slug, iteration: ts.iteration });
    }
  } catch (e) {
    body.innerHTML = `<p class='hint'>diff failed: ${escapeHtml(e)}</p>`;
    if (String(e).startsWith("worktree-missing:")) {
      const b = document.createElement("button");
      b.textContent = "Recreate the worktree…";
      b.onclick = () =>
        wfWorktreeRecovery(item, e, () => buildWorkflowView(root, project, slug)).catch((x) =>
          uiAlert(`${x}`)
        );
      body.appendChild(b);
    }
    return;
  }
  body.innerHTML = "";
  // A workspace item: the repositories in play, above their combined diff.
  if ((item.repos || []).length && !linkedView && ts.iteration == null) body.appendChild(wfRepoStrip(item));

  // Header controls: source/iteration switcher + unresolved count.
  const head = document.createElement("div");
  head.className = "wf-diff-head";
  const sel = document.createElement("select");
  const cur = document.createElement("option");
  cur.value = "";
  cur.textContent = `current (it.${item.meta.iteration || 1})`;
  sel.appendChild(cur);
  for (const it of [...item.historyIterations].reverse()) {
    const o = document.createElement("option");
    o.value = String(it);
    o.textContent = `iteration ${it}`;
    sel.appendChild(o);
  }
  for (const p of linkedPrs) {
    const o = document.createElement("option");
    o.value = `pr:${p.url}`;
    const state = prStateLabel(p);
    o.textContent = `PR ${prChipLabel(p)}${state ? ` · ${state}` : ""} (linked)`;
    sel.appendChild(o);
  }
  sel.value = linkedView ? `pr:${ts.diffSource}` : ts.iteration === null ? "" : String(ts.iteration);
  sel.onchange = () => {
    if (sel.value.startsWith("pr:")) {
      ts.diffSource = sel.value.slice(3);
    } else {
      ts.diffSource = null;
      ts.iteration = sel.value === "" ? null : parseInt(sel.value, 10);
    }
    buildWorkflowView(root, project, slug);
  };
  head.appendChild(sel);
  const openCount = anchored.filter((a) => a.annotation.status === "open").length;
  const count = document.createElement("span");
  count.className = "wf-diff-count";
  count.textContent = openCount > 0 ? `💬 ${openCount} unresolved` : "";
  head.appendChild(count);
  // Comment navigation: open comments scattered across a long diff were
  // effectively lost once written — these cycle through them (expanding
  // collapsed files on the way).
  if (openCount > 0) {
    const openIds = anchored
      .filter((a) => a.annotation.status === "open")
      .map((a) => a.annotation.id);
    let at = -1;
    const nav = (dir) => {
      at = (at + dir + openIds.length) % openIds.length;
      wfRevealAnnotation(body, openIds[at]);
    };
    const mk = (glyph, dir, tip) => {
      const b = document.createElement("button");
      b.className = "icon-btn";
      b.textContent = glyph;
      b.title = tip;
      b.onclick = () => nav(dir);
      head.appendChild(b);
    };
    mk("↑", -1, "Previous open comment");
    mk("↓", +1, "Next open comment");
  }
  body.appendChild(head);

  // Phase lock (review A2): the agent owns annotations.json while it works;
  // editing re-opens when the item returns to a review state. The backend
  // enforces the same rule — this banner just explains it. Linked-PR diffs
  // are always read-only: their repo has no local checkout, so a comment
  // could never become a fix round here.
  const locked = wfAnnotationsLocked(item) || linkedView;
  if (linkedView) {
    const banner = document.createElement("div");
    banner.className = "wf-lock-banner";
    banner.textContent =
      "linked PR — view only; comments belong on the item's own diff, or on the PR (⇄ Answer PR comments reads them)";
    body.appendChild(banner);
  } else if (locked) {
    const banner = document.createElement("div");
    banner.className = "wf-lock-banner";
    banner.textContent = "agent is working — comments are locked until it finishes";
    body.appendChild(banner);
  }

  const files = parseUnifiedDiff(text);
  if (!files.length) {
    body.appendChild(Object.assign(document.createElement("p"), {
      className: "hint",
      textContent: linkedView
        ? "the PR's diff is empty (or gh could not serve it)"
        : ts.iteration === null
          ? "no changes yet"
          : "empty snapshot",
    }));
    return;
  }
  const totalLines = files.reduce((n, f) => n + diffFileChangedLines(f), 0);
  const layout = document.createElement("div");
  layout.className = "wf-diff-layout" + (diffPrefs.nav ? "" : " dv-no-nav");
  layout.innerHTML = `<nav class="wf-diff-nav"><input class="dv-filter" type="search" placeholder="Filter files…" autocomplete="off" spellcheck="false" /><div class="dv-tree"></div></nav>`;
  const container = document.createElement("div");
  container.className = "wf-diff" + (locked ? " locked" : "") + (diffPrefs.wrap ? " dv-wrap" : "");
  layout.appendChild(container);
  body.appendChild(layout);
  wfDiffTools(head, layout, container, files);
  buildWorkflowDiff(container, files, anchored, {
    item,
    ts,
    root,
    locked,
    collapseAll: totalLines > WF_DIFF_COLLAPSE_TOTAL,
  });

  // Restore the scroll position a rebuild-after-mutation saved.
  if (ts.scrollTop) {
    body.scrollTop = ts.scrollTop;
    ts.scrollTop = 0;
  }
}

/// The workflow diff's navigator and view controls, shared with the diff
/// viewer (`renderDiffNav`, `diffPrefs`): filter, jump to a file, expand or
/// collapse every file, soft-wrap, hide the file list.
function wfDiffTools(head, layout, container, files) {
  const nav = { el: layout, files, navClosed: new Set(), query: "", active: null };
  const fileEl = (path) => [...container.querySelectorAll(".wf-file")].find((x) => x.dataset.file === path);
  const setOpen = (el, open) => {
    const bodyEl = el.querySelector(".wf-file-body");
    if (bodyEl.classList.contains("hidden") === open) el.querySelector(".wf-file-head").click();
  };
  nav.onPick = (path) => {
    const el = fileEl(path);
    if (!el) return;
    setOpen(el, true);
    el.scrollIntoView({ block: "start" });
  };
  const filter = layout.querySelector(".dv-filter");
  filter.addEventListener("input", () => {
    nav.query = filter.value.trim();
    renderDiffNav(nav);
    for (const el of container.querySelectorAll(".wf-file")) {
      el.classList.toggle("hidden", !DiffView.matchesQuery(el.dataset.file, nav.query));
    }
  });
  renderDiffNav(nav);
  const tool = (icon, title, fn, on) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "icon-btn mini" + (on ? " on" : "");
    b.innerHTML = svgIcon(icon, 13);
    b.title = title;
    b.onclick = () => fn(b);
    head.appendChild(b);
  };
  const spacer = document.createElement("span");
  spacer.className = "spacer";
  head.appendChild(spacer);
  tool("expand", "Expand all files", () => container.querySelectorAll(".wf-file").forEach((el) => setOpen(el, true)));
  tool("collapse", "Collapse all files", () => container.querySelectorAll(".wf-file").forEach((el) => setOpen(el, false)));
  tool("wrap", "Soft-wrap long lines", (b) => {
    diffPrefs.wrap = !diffPrefs.wrap;
    saveWorkspaces();
    b.classList.toggle("on", diffPrefs.wrap);
    container.classList.toggle("dv-wrap", diffPrefs.wrap);
  }, diffPrefs.wrap);
  tool("sidebar", "Show the file list", (b) => {
    diffPrefs.nav = !diffPrefs.nav;
    saveWorkspaces();
    b.classList.toggle("on", diffPrefs.nav);
    layout.classList.toggle("dv-no-nav", !diffPrefs.nav);
  }, diffPrefs.nav);
}

/// The agent owns annotations.json in these phases (review A2). Mirrors
/// `ensure_annotations_unlocked` — a review round writes its findings as
/// annotations, so the human's editor is locked while one runs.
function wfAnnotationsLocked(item) {
  return (
    item.meta.status === "changes-requested" ||
    item.meta.status === "implementing" ||
    item.meta.status === "reviewing"
  );
}

/// Build the diff DOM: .wf-file > head + hunks > numbered lines. One
/// delegated click listener on the container handles collapse (and, next
/// commit, comment composition/threads) — no per-line listeners, so large
/// diffs stay cheap.
function buildWorkflowDiff(container, files, anchored, opts) {
  container.innerHTML = "";
  opts._files = files;
  opts._anchored = anchored;
  container.onclick = (ev) => wfDiffClick(container, ev, opts);

  for (const f of files) {
    const path = diffFilePath(f);
    const changed = diffFileChangedLines(f);
    const fileAnns = anchored.filter((a) => a.currentFile === path);
    const openHere = fileAnns.filter((a) => a.annotation.status === "open").length;

    const fileEl = document.createElement("div");
    fileEl.className = "wf-file";
    fileEl.dataset.file = path;

    const collapsed = opts.collapseAll || changed > WF_FILE_COLLAPSE_LINES;
    const head = document.createElement("div");
    head.className = "wf-file-head";
    head.dataset.wfAct = "toggle-file";
    let adds = 0;
    let dels = 0;
    for (const h of f.hunks)
      for (const l of h.lines) {
        if (l.kind === "add") adds++;
        else if (l.kind === "del") dels++;
      }
    const status = DiffView.fileStatus(f);
    const blocks = DiffView.statBlocks(adds, dels)
      .map((b) => `<i class="dv-block ${b}"></i>`)
      .join("");
    head.innerHTML =
      `<span class="wf-file-caret">${collapsed ? "▸" : "▾"}</span>` +
      `<span class="dv-badge s-${status}" title="${status}">${DiffView.STATUS_LETTERS[status]}</span>` +
      `<span class="wf-file-path">${escapeHtml(path)}</span>` +
      (f.renamedFrom ? `<span class="dim">← ${escapeHtml(f.renamedFrom)}</span>` : "") +
      `<span class="wf-file-stats"><span class="add">+${adds}</span> <span class="del">−${dels}</span><span class="dv-blocks">${blocks}</span>` +
      (openHere ? ` · 💬${openHere}` : "") +
      (collapsed && changed > WF_FILE_COLLAPSE_LINES ? ` · big file (${changed} lines)` : "") +
      `</span>`;
    fileEl.appendChild(head);

    const bodyEl = document.createElement("div");
    bodyEl.className = "wf-file-body" + (collapsed ? " hidden" : "");
    if (!collapsed) wfFillFileBody(bodyEl, f, fileAnns, opts);
    else bodyEl.dataset.lazy = "1";
    fileEl.appendChild(bodyEl);
    container.appendChild(fileEl);
  }
  wfRenderOrphans(container, files, anchored, opts);
}

/// Fill a file's hunks (lazily for collapsed big files).
function wfFillFileBody(bodyEl, f, fileAnns, opts) {
  const frag = document.createDocumentFragment();
  const path = diffFilePath(f);
  for (const h of f.hunks) {
    const hunkEl = document.createElement("div");
    hunkEl.className = "wf-hunk";
    const hh = document.createElement("div");
    hh.className = "wf-hunk-head";
    hh.textContent = h.header;
    hunkEl.appendChild(hh);
    const marks = DiffView.hunkWordMarks(h.lines);
    for (const [k, l] of h.lines.entries()) {
      const side = l.kind === "del" ? "old" : "new";
      const lineNo = side === "old" ? l.oldNo : l.newNo;
      const row = document.createElement("div");
      row.className = `wf-line ${l.kind}`;
      row.dataset.file = path;
      row.dataset.side = side;
      row.dataset.line = String(lineNo ?? "");
      row.dataset.hunk = h.header;
      row.innerHTML =
        `<span class="wf-gut">${l.oldNo ?? ""}</span>` +
        `<span class="wf-gut">${l.newNo ?? ""}</span>` +
        `<span class="wf-plus" data-wf-act="compose" title="Comment on this line">+</span>` +
        `<span class="wf-text">${DiffView.markedHtml(l.text, marks.get(k))}</span>`;
      hunkEl.appendChild(row);
      // Threads anchored to this exact line render right under it.
      for (const a of fileAnns) {
        if (a.orphaned || a.currentLine !== lineNo) continue;
        if ((a.annotation.side === "old" ? "old" : "new") !== side) continue;
        hunkEl.appendChild(wfBuildThread(a, opts));
      }
    }
    frag.appendChild(hunkEl);
  }
  bodyEl.appendChild(frag);
}

/// Annotations whose anchor no longer resolves — never dropped, rendered in
/// a tray at the end of the diff with their stored context.
function wfRenderOrphans(container, files, anchored, opts) {
  const orphans = anchored.filter((a) => a.orphaned);
  if (!orphans.length) return;
  const tray = document.createElement("div");
  tray.className = "wf-orphans";
  tray.innerHTML = `<div class="wf-orphans-head">💬 ${orphans.length} comment${
    orphans.length > 1 ? "s" : ""
  } no longer anchored to the current diff</div>`;
  for (const a of orphans) {
    const wrap = document.createElement("div");
    wrap.className = "wf-orphan";
    wrap.innerHTML = `<div class="wf-orphan-ctx">${escapeHtml(a.annotation.file)}:${
      a.annotation.line
    } — <code>${escapeHtml(a.annotation.lineContent || "")}</code></div>`;
    wrap.appendChild(wfBuildThread(a, opts));
    tray.appendChild(wrap);
  }
  container.appendChild(tray);
}

/// A finding's confidence (`{ level, basis }`) as a small badge, the basis as
/// its tooltip. Null when there is none, so callers can append it blindly.
function wfConfidenceBadge(c) {
  if (!c) return null;
  const b = document.createElement("span");
  b.className = `wf-conf ${c.level}`;
  b.textContent = confidenceLabel(c.level);
  b.title = confidenceTooltip(c);
  return b;
}

/// Badge every `**Confidence:** <level> — <basis>` line of a rendered round
/// report: the level becomes a badge, the basis stays readable after it.
function wfDecorateConfidence(root) {
  for (const strong of root.querySelectorAll("strong")) {
    if (strong.textContent.trim() !== "Confidence:") continue;
    const text = strong.nextSibling;
    if (!text || text.nodeType !== Node.TEXT_NODE) continue;
    const c = parseConfidenceText(text.textContent);
    if (!c) continue;
    const badge = wfConfidenceBadge(c);
    // The badge carries the level; the text keeps only the basis.
    text.textContent = c.basis ? ` ${c.basis}` : "";
    strong.replaceWith(badge);
  }
}

/// Thread rendering + composer land in the next commit; the read-only view
/// shows existing comments inline.
function wfBuildThread(a, opts) {
  const ann = a.annotation;
  const t = document.createElement("div");
  t.className = `wf-thread ${ann.status}`;
  t.dataset.annId = ann.id;
  const moved =
    !a.orphaned && a.currentLine !== null && a.currentLine !== ann.line
      ? `<span class="dim" title="re-anchored by content">moved from L${ann.line}</span>`
      : "";
  t.innerHTML =
    `<div class="wf-thread-head"><span class="wf-ann-state ${ann.status}">${escapeHtml(
      ann.status
    )}</span><span class="wf-ann-author">${escapeHtml(ann.author || "user")}</span>` +
    `<span class="dim">it.${ann.iteration || 1}</span>${moved}</div>`;
  const conf = wfConfidenceBadge(annotationConfidence(ann));
  if (conf) t.querySelector(".wf-ann-author").after(conf);
  const bodyEl = document.createElement("div");
  bodyEl.className = "wf-thread-body wf-md";
  renderMarkdown(bodyEl, ann.body || "");
  t.appendChild(bodyEl);
  for (const r of ann.replies || []) {
    const rep = document.createElement("div");
    rep.className = "wf-reply";
    const repBody = document.createElement("span");
    repBody.className = "wf-md";
    renderMarkdown(repBody, r.body || "");
    rep.innerHTML = `<span class="wf-ann-author">${escapeHtml(r.author || "")}</span>`;
    rep.appendChild(repBody);
    t.appendChild(rep);
  }
  if (!opts.locked) {
    const actions = document.createElement("div");
    actions.className = "wf-thread-actions";
    const btn = (act, label, danger = false) =>
      `<button data-wf-act="${act}" data-ann-id="${escapeHtml(ann.id)}"${
        danger ? ' class="danger"' : ""
      }>${label}</button>`;
    actions.innerHTML =
      btn("ann-reply", "Reply") +
      btn("ann-edit", "Edit") +
      (ann.status === "open"
        ? btn("ann-resolve", "Resolve ✓") + btn("ann-wontfix", "Wontfix") + btn("ann-park", "Park")
        : btn("ann-reopen", "Reopen")) +
      btn("ann-delete", "Delete", true);
    t.appendChild(actions);
  }
  return t;
}

/// Delegated click handler for the whole diff container.
function wfDiffClick(container, ev, opts) {
  const act = ev.target.closest("[data-wf-act]");
  if (!act) return;
  const kind = act.dataset.wfAct;
  if (kind === "toggle-file") {
    const fileEl = act.closest(".wf-file");
    const bodyEl = fileEl.querySelector(".wf-file-body");
    const caret = act.querySelector(".wf-file-caret");
    const hidden = bodyEl.classList.toggle("hidden");
    caret.textContent = hidden ? "▸" : "▾";
    if (!hidden && bodyEl.dataset.lazy) {
      delete bodyEl.dataset.lazy;
      // Lazy-fill big files on first expand.
      const path = fileEl.dataset.file;
      const f = opts._files?.find((x) => diffFilePath(x) === path);
      if (f) wfFillFileBody(bodyEl, f, (opts._anchored || []).filter((a) => a.currentFile === path), opts);
    }
    return;
  }
  if (opts.locked) return;
  if (kind === "compose") {
    wfOpenComposer(container, act.closest(".wf-line"), opts);
    return;
  }
  if (kind.startsWith("ann-")) {
    const id = act.dataset.annId;
    const a = (opts._anchored || []).find((x) => x.annotation.id === id);
    if (a) wfThreadAction(container, kind, a, act.closest(".wf-thread"), opts);
  }
}

/// Scroll a comment thread into view, expanding the lazy-collapsed file that
/// holds it when needed, and flash it. Open comments in a long diff are
/// otherwise effectively lost once written.
function wfRevealAnnotation(container, annId) {
  const find = () => container.querySelector(`.wf-thread[data-ann-id="${CSS.escape(annId)}"]`);
  let el = find();
  if (!el) {
    // Big-diff files render collapsed and empty until first expand — the
    // thread may simply not be in the DOM yet. Expand lazy bodies until it is.
    for (const lazy of container.querySelectorAll(".wf-file-body[data-lazy]")) {
      const toggle = lazy.closest(".wf-file")?.querySelector('[data-wf-act="toggle-file"]');
      if (toggle) toggle.click();
      el = find();
      if (el) break;
    }
  }
  if (!el) return false;
  el.scrollIntoView({ block: "center" });
  el.classList.remove("flash");
  void el.offsetWidth; // restart the animation on repeat visits
  el.classList.add("flash");
  return true;
}

/// Jump from anywhere (the change-request composer, mainly) to a comment in
/// the diff sub-view: switch the tab there, then reveal once the async render
/// has produced the thread.
function wfJumpToAnnotation(root, project, slug, annId) {
  const ts = wfTabState.get(wfKey(project, slug));
  if (ts) {
    ts.subView = "diff";
    ts.iteration = null;
  }
  buildWorkflowView(root, project, slug);
  let tries = 0;
  const poll = () => {
    const body = root.querySelector(".wf-body");
    if (body && wfRevealAnnotation(body, annId)) return;
    if (++tries < 25) setTimeout(poll, 120);
  };
  setTimeout(poll, 120);
}

/// Rebuild the item tab after an annotation mutation, keeping the diff
/// sub-view scroll position (composer focus is gone by then by design).
function wfReloadAfterMutation(opts) {
  const body = opts.root.querySelector(".wf-body");
  if (body) opts.ts.scrollTop = body.scrollTop;
  refreshWorkflows();
  buildWorkflowView(opts.root, opts.item.project, opts.item.slug);
}

/// A single composer at a time, inserted right under the clicked line (or a
/// thread for replies/edits). `submit(text)` performs the save.
function wfComposer({ placeholder, initial = "", okLabel = "Comment", onSubmit }) {
  document.querySelectorAll(".wf-composer").forEach((el) => el.remove());
  const box = document.createElement("div");
  box.className = "wf-composer";
  const ta = document.createElement("textarea");
  ta.placeholder = placeholder;
  ta.value = initial;
  ta.rows = 3;
  const actions = document.createElement("div");
  actions.className = "wf-composer-actions";
  const ok = document.createElement("button");
  ok.className = "primary";
  ok.textContent = okLabel;
  const cancel = document.createElement("button");
  cancel.textContent = "Cancel";
  cancel.onclick = () => box.remove();
  ok.onclick = async () => {
    const text = ta.value.trim();
    if (!text) return;
    ok.disabled = true;
    try {
      await onSubmit(text);
    } catch (e) {
      ok.disabled = false;
      uiAlert(`Save failed: ${e}`);
      return;
    }
    box.remove();
  };
  ta.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) ok.click();
    else if (e.key === "Escape") box.remove();
  });
  actions.append(cancel, ok);
  box.append(ta, actions);
  setTimeout(() => ta.focus(), 0);
  return box;
}

/// New line-level comment on the clicked diff row.
function wfOpenComposer(container, row, opts) {
  if (!row) return;
  const { item } = opts;
  const box = wfComposer({
    placeholder: `Comment on ${row.dataset.file}:${row.dataset.line}…`,
    onSubmit: async (text) => {
      await invoke("save_workflow_annotation", {
        project: item.project,
        slug: item.slug,
        annotation: {
          id: "",
          file: row.dataset.file,
          side: row.dataset.side,
          line: parseInt(row.dataset.line || "0", 10),
          hunkHeader: row.dataset.hunk || "",
          lineContent: row.querySelector(".wf-text")?.textContent ?? "",
          lineContentHash: "", // backend computes — single hash impl in Rust
          body: text,
          status: "open",
          author: "user",
          iteration: opts.ts.iteration ?? item.meta.iteration ?? 1,
          createdAt: 0,
          updatedAt: 0,
          replies: [],
        },
      });
      wfReloadAfterMutation(opts);
    },
  });
  row.after(box);
}

/// Thread buttons: reply / edit / resolve / wontfix / reopen / delete.
async function wfThreadAction(container, kind, anchoredAnn, threadEl, opts) {
  const { item } = opts;
  const ann = anchoredAnn.annotation;
  const setStatus = async (status) => {
    await invoke("set_workflow_annotation_status", {
      project: item.project,
      slug: item.slug,
      id: ann.id,
      status,
    });
    wfReloadAfterMutation(opts);
  };
  switch (kind) {
    case "ann-resolve":
      return setStatus("addressed").catch((e) => uiAlert(`Update failed: ${e}`));
    case "ann-wontfix":
      return setStatus("wontfix").catch((e) => uiAlert(`Update failed: ${e}`));
    // Parked = kept but not sent: the agent acts on `open` comments only, so
    // a parked one waits without riding the next change round. Reopen unparks.
    case "ann-park":
      return setStatus("parked").catch((e) => uiAlert(`Update failed: ${e}`));
    case "ann-reopen":
      return setStatus("open").catch((e) => uiAlert(`Update failed: ${e}`));
    case "ann-delete": {
      if (!(await uiConfirm("Delete this comment thread?", "Delete"))) return;
      try {
        await invoke("delete_workflow_annotation", {
          project: item.project,
          slug: item.slug,
          id: ann.id,
        });
        wfReloadAfterMutation(opts);
      } catch (e) {
        uiAlert(`Delete failed: ${e}`);
      }
      return;
    }
    case "ann-edit": {
      const box = wfComposer({
        placeholder: "Edit comment…",
        initial: ann.body || "",
        okLabel: "Save",
        onSubmit: async (text) => {
          await invoke("save_workflow_annotation", {
            project: item.project,
            slug: item.slug,
            annotation: { ...ann, body: text },
          });
          wfReloadAfterMutation(opts);
        },
      });
      threadEl.after(box);
      return;
    }
    case "ann-reply": {
      const box = wfComposer({
        placeholder: "Reply…",
        okLabel: "Reply",
        onSubmit: async (text) => {
          const replies = [...(ann.replies || []), { author: "user", body: text, createdAt: Date.now() }];
          await invoke("save_workflow_annotation", {
            project: item.project,
            slug: item.slug,
            annotation: { ...ann, replies },
          });
          wfReloadAfterMutation(opts);
        },
      });
      threadEl.after(box);
      return;
    }
  }
}

// ── New session modal ───────────────────────────────────────────

let nsPresets = [];

function showNewSessionModal() {
  $("ns-error").classList.add("hidden");
  // Native browser webviews paint over all DOM regardless of z-index — every
  // dialog must drop them or it opens invisibly behind one. fitAll() restores.
  hideBrowserWebviews();
  $("modal-backdrop").classList.remove("hidden");
  // Prefill cwd fresh on every open — a stale value from a previous open
  // is never kept. The configured default directory (settings) wins, then
  // the focused session's project, then home. Never leaves the field empty.
  const cur = state.sessions.find((x) => x.id === state.activeTab);
  $("ns-cwd").value =
    state.settings.defaultCwd ||
    (cur && (cur.cwd || cur.project_path)) ||
    state.homeDir ||
    "";
  if ($("ns-cwd").value) loadPresetsForCwd();
  syncAgentPicker();
  setTimeout(() => $("ns-cwd").focus(), 0);
}

/// Pre-select the configured default agent on every open — the choice is
/// made per session, so a previous pick is not carried over — and grey out
/// an agent whose binary does not resolve, instead of letting the spawn fail.
async function syncAgentPicker() {
  const cfg = await wfAgentSettings();
  for (const c of wfAgentChoices(cfg)) {
    const input = document.querySelector(`input[name="ns-agent"][value="${c.value}"]`);
    const wrap = $(`ns-agent-${c.value}-wrap`);
    input.disabled = !c.available;
    wrap.classList.toggle("unavailable", !c.available);
    wrap.title = c.available ? AGENT_BADGES[c.value].name : c.reason;
  }
  const want = wfAgentDefault("", { ...cfg, workflowAgent: cfg.defaultAgent });
  document.querySelector(`input[name="ns-agent"][value="${want}"]`).checked = true;
}

function selectedAgent() {
  const el = document.querySelector('input[name="ns-agent"]:checked');
  return el ? el.value : "claude";
}

function hideNewSessionModal() {
  $("modal-backdrop").classList.add("hidden");
  fitAll(); // bring the browser webviews hidden by showNewSessionModal() back
}

/// Native folder picker (tauri-plugin-dialog) seeded from a starting path.
/// Returns the chosen absolute directory, or null when cancelled/unavailable.
async function pickDirectory(defaultPath, title = "Choose a working directory") {
  try {
    const picked = await invoke("plugin:dialog|open", {
      options: {
        directory: true,
        multiple: false,
        defaultPath: (defaultPath || "").trim() || state.homeDir || undefined,
        title,
      },
    });
    return typeof picked === "string" ? picked : null;
  } catch (e) {
    console.error("folder picker failed:", e);
    return null;
  }
}

/// Native file picker — the sibling of [`pickDirectory`] for the path fields
/// that name a *file* (a plan's markdown, the `claude` binary). `filters` is
/// tauri-plugin-dialog's shape: `[{ name, extensions }]`; omit it to accept
/// anything, which is what an executable with no extension needs.
///
/// The seed is a directory, so a field already holding a file path is trimmed
/// back to its parent — handing a file to `defaultPath` opens the wrong place
/// (or nothing) depending on the platform dialog.
async function pickFile(defaultPath, title = "Choose a file", filters = null) {
  const seed = (defaultPath || "").trim();
  const dir = seed.includes("/") ? seed.slice(0, seed.lastIndexOf("/")) : "";
  try {
    const picked = await invoke("plugin:dialog|open", {
      options: {
        directory: false,
        multiple: false,
        defaultPath: dir || state.homeDir || undefined,
        title,
        ...(filters ? { filters } : {}),
      },
    });
    return typeof picked === "string" ? picked : null;
  } catch (e) {
    console.error("file picker failed:", e);
    return null;
  }
}

/// Native save dialog. `defaultPath` is a full path the backend named;
/// returns the chosen path or null when cancelled.
async function pickSavePath(defaultPath, title, filters = null) {
  try {
    const picked = await invoke("plugin:dialog|save", {
      options: { defaultPath: defaultPath || undefined, title, ...(filters ? { filters } : {}) },
    });
    return typeof picked === "string" ? picked : null;
  } catch (e) {
    console.error("save dialog failed:", e);
    return null;
  }
}

async function loadPresetsForCwd() {
  const cwd = $("ns-cwd").value.trim();
  const wrap = $("ns-preset-wrap");
  const select = $("ns-preset");
  select.innerHTML = `<option value="">— none —</option>`;
  nsPresets = [];
  if (!cwd) {
    wrap.classList.add("hidden");
    return;
  }
  try {
    nsPresets = await invoke("list_presets", { projectDir: cwd });
  } catch (e) {
    console.error("list_presets failed:", e);
  }
  if (nsPresets.length === 0) {
    wrap.classList.add("hidden");
    return;
  }
  nsPresets.forEach((p, i) => {
    const opt = document.createElement("option");
    opt.value = String(i);
    opt.textContent = p.description ? `${p.name} — ${p.description}` : p.name;
    select.appendChild(opt);
  });
  wrap.classList.remove("hidden");
}

function selectedPreset() {
  const v = $("ns-preset").value;
  return v === "" ? null : nsPresets[Number(v)];
}

async function createSession() {
  const name = $("ns-name").value;
  let cwd = $("ns-cwd").value.trim();
  const preset = selectedPreset();
  let worktree = $("ns-worktree").checked;

  if (preset) {
    if (preset.directory && preset.directory !== ".") {
      cwd = `${cwd.replace(/\/$/, "")}/${preset.directory.replace(/^\.\//, "")}`;
    }
    if (preset.worktree === true) worktree = true;
  }

  // A worktree session runs the same checkout a workflow launch does, so it
  // reports itself the same way — under its own key, the session name.
  const wtKey = worktree ? (name || (preset ? preset.name : "")).trim() : null;
  try {
    let sid;
    if (worktree) {
      wfLaunching.add(wtKey);
      showProgress(`Setting up the worktree session “${wtKey}”…`);
      sid = await invoke("create_worktree_session", {
        name: wtKey,
        projectPath: cwd,
        cols: 120,
        rows: 40,
        agent: selectedAgent(),
      });
    } else {
      sid = await invoke("create_new_session", {
        name: name || (preset ? preset.name : ""),
        cwd,
        cols: 120,
        rows: 40,
        agent: selectedAgent(),
      });
    }
    hideNewSessionModal();
    $("ns-name").value = "";
    $("ns-worktree").checked = false;
    await refreshSessions();
    await openSession(sid);
    // Preset prompt: typed into the fresh session once the agent has started
    if (preset && preset.prompt) {
      setTimeout(() => {
        invoke("send_input", {
          sessionId: sid,
          text: preset.prompt + "\r",
        }).catch(console.error);
      }, 3000);
    }
  } catch (e) {
    const err = $("ns-error");
    err.textContent = String(e);
    err.classList.remove("hidden");
  } finally {
    if (wtKey !== null) {
      wfLaunching.delete(wtKey);
      if (!wfLaunching.size) hideProgress();
    }
  }
}

// ── PTY event stream ────────────────────────────────────────────

function base64ToBytes(b64) {
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return bytes;
}

// PR sniffing: the newest GitHub PR URL seen in each session's output
// (sidebar chip + tab context menu, cmux-style). A rolling tail buffers
// URLs split across output chunks.
const PR_RE = /https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/pull\/\d+/g;
const prTails = new Map(); // session id -> recent output text
state.prUrls = new Map(); // session id -> last PR url

function sniffPrUrl(sid, bytes) {
  let text;
  try {
    text = new TextDecoder().decode(bytes);
  } catch {
    return;
  }
  const tail = ((prTails.get(sid) || "") + text).slice(-4096);
  prTails.set(sid, tail);
  PR_RE.lastIndex = 0;
  let m;
  let last = null;
  while ((m = PR_RE.exec(tail))) last = m[0];
  if (last && state.prUrls.get(sid) !== last) {
    state.prUrls.set(sid, last);
    renderSidebar();
  }
}

function onPtyOutput(session_id, data) {
  const bytes = base64ToBytes(data);
  const entry = state.open.get(session_id);
  if (entry && entry.term) entry.term.write(bytes);
  sniffPrUrl(session_id, bytes);
}

/// Terminal output is pulled, never pushed as an event: tauri delivers an
/// event by evaluating a script that embeds its payload, and WebKit kept every
/// one alive — the web view grew by all the terminal output it ever received.
/// `pty_drain` long-polls (returns at once when output is queued, else after
/// 20s) and its reply evaluates nothing. Full rationale: docs/gui.md →
/// *Terminal output*.
async function pumpPtyOutput() {
  for (;;) {
    let items;
    try {
      items = await invoke("pty_drain");
    } catch (e) {
      dlog(`pty_drain failed: ${e} — retrying`);
      await new Promise((r) => setTimeout(r, 500));
      continue;
    }
    for (const it of items) {
      try {
        if (it.kind === "output") onPtyOutput(it.session_id, it.data);
        else if (it.kind === "exited") onPtyExited(it.session_id, it.exit_code);
      } catch (e) {
        console.error(e);
      }
    }
  }
}
pumpPtyOutput();

listen("session-attention", (event) => {
  const { session_id } = event.payload;
  // Badge unless the session is in a visible pane of the active workspace
  // and the window is focused (cmux-style suppression).
  const visible = ws().panes.includes(session_id) && document.hasFocus();
  if (!visible) {
    state.unread.add(session_id);
    renderSidebar();
  }
});

// A queued follow-up just went to a session's PTY (or failed to). The toast is
// the whole feedback loop for a delivery that happens while you are looking at
// something else — the badge dropping on its own is not an answer to "did it
// send?".
listen("keepers-changed", () => syncKeepersView());
listen("insights-changed", () => syncInsights(true));
listen("prompt-delivered", (event) => {
  const { name, remaining, error } = event.payload;
  if (error) flashToast(`Follow-up to ${name} failed: ${error}`);
  else
    flashToast(
      `Follow-up delivered to ${name}${remaining ? ` (${remaining} still queued)` : ""}`
    );
  refreshQueuedPrompts();
});

function onPtyExited(session_id, exit_code) {
  if (isShellTerm(session_id)) {
    // `exit` in a shell terminal closes its tab, like a real terminal.
    dropTerminal(session_id);
    return;
  }
  const entry = state.open.get(session_id);
  if (entry) {
    entry.term.writeln(
      `\r\n\x1b[33m── session exited (${exit_code ?? "?"}) ──\x1b[0m`
    );
  }
  refreshSessions();
}

// ── Wiring ──────────────────────────────────────────────────────

$("search").addEventListener("input", (e) => {
  state.query = e.target.value.trim();
  renderSidebar();
});

$("new-session-btn").onclick = showNewSessionModal;
$("ns-cancel").onclick = hideNewSessionModal;
$("ns-browse").innerHTML = svgIcon("folder", 14);
$("ns-browse").onclick = async () => {
  const dir = await pickDirectory($("ns-cwd").value);
  if (dir) {
    $("ns-cwd").value = dir;
    loadPresetsForCwd();
  }
};
$("ns-create").onclick = createSession;

// Fresh workspace: the "no session" overlay is a quick-start surface — click
// (or right-click) anywhere on it to open the unified new-tab menu and launch
// a terminal, browser, or Claude session straight into the focused pane.
{
  const quickStart = (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    showNewTabMenu(ev.clientX, ev.clientY);
  };
  $("empty-state").addEventListener("click", quickStart);
  $("empty-state").addEventListener("contextmenu", quickStart);
}
wireBackdropDismiss($("modal-backdrop"), hideNewSessionModal);
// Enter submits from ANY field in the modal (name, working directory, preset,
// or the worktree checkbox) — not just the working-directory input, which was
// the only field that used to react. Escape is handled by the global keydown
// handler (hideNewSessionModal). Modifier-Enter combos (e.g. ⌘⇧↩ zoom) fall
// through to the global handler untouched.
$("new-session-modal").addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.metaKey && !e.ctrlKey && !e.altKey) {
    e.preventDefault();
    createSession();
  }
});
$("ns-cwd").addEventListener("blur", loadPresetsForCwd);
$("ns-preset").addEventListener("change", () => {
  const p = selectedPreset();
  if (p && !$("ns-name").value) $("ns-name").value = p.name;
  if (p && p.worktree === true) $("ns-worktree").checked = true;
});

$("stash-all-btn").onclick = async () => {
  if (!(await uiConfirm("Stash all running sessions?", "Stash all"))) return;
  try {
    const n = await invoke("stash_all");
    for (const sid of [...state.open.keys()]) dropTerminal(sid);
    refreshSessions();
    console.log(`stashed ${n} sessions`);
  } catch (e) {
    uiAlert(`Stash all failed: ${e}`);
  }
};

$("notes-toggle").onclick = () => sidebarToggle("scratches");
// Manual refresh (re-list the scratch dir). A backend watcher also pushes
// `scratch-changed` on external edits, but the button is an always-works
// fallback (and expands the section if collapsed).
$("refresh-notes-btn").innerHTML = svgIcon("reload", 13);
$("refresh-notes-btn").onclick = (e) => {
  e.stopPropagation();
  spinButton($("refresh-notes-btn"), async () => {
    if (!state.notesOpen) await sidebarShow("scratches"); // opening already refreshes
    else await refreshNotes();
  });
};
// The list itself is a drop target → moving an entry to the scratch root.
// Wired once (the element persists across re-renders; rows are rebuilt each time).
wireNoteDropTarget($("notes-list"), "");
// Backend scratch-directory watcher: auto-refresh the tree when files change
// outside clash (an editor saving, the TUI, git…). Only re-list when the
// section is open — a collapsed section refreshes on next expand anyway.
listen("scratch-changed", () => {
  if (state.notesOpen) refreshNotes();
});
$("new-note-btn").onclick = (e) => {
  e.stopPropagation();
  // Make sure the section is expanded so the new entry is visible after refresh.
  if (!state.notesOpen) sidebarShow("scratches");
  // Offer a new note or a new folder at the scratch root.
  showContextMenu(e.clientX, e.clientY, [
    {
      label: "New scratch…",
      icon: "plus",
      action: () => newNotePrompt(e.clientX, e.clientY, ""),
    },
    {
      label: "New folder…",
      icon: "folder",
      action: () => newFolderPrompt(""),
    },
  ]);
};

function startUpdateFlow() {
  $("version").textContent = "checking…";
  invoke("start_update").catch(console.error);
}
$("update-btn").onclick = startUpdateFlow;

/// The release the background check found (`null`: none known), and whether
/// one was already installed this run — the running binary stays the old one
/// until the restart, so a later check would announce it again.
let updateAvailable = null;
let updateInstalled = false;
const UPDATE_RECHECK_MS = 6 * 60 * 60 * 1000;

/// Background release check (`general.update_check`, at boot and every 6h):
/// announce once per version, never install. The footer's version label is
/// the button because it is always visible — the ⟳ Update button sits in the
/// settings list, collapsed most of the time.
async function checkForUpdate() {
  if (updateInstalled) return;
  let found = null;
  try {
    found = await invoke("check_update");
  } catch {
    return;
  }
  if (!found || found === updateAvailable) return;
  updateAvailable = found;
  $("update-btn").textContent = `⟳ Update to v${found}`;
  setVersionLabel();
  syncSidebarRail();
  flashToast(`clash v${found} is available — click the version in the sidebar to install it`);
}
$("version").onclick = () => {
  if (updateAvailable && !updateInstalled) startUpdateFlow();
};

listen("update-phase", (event) => {
  const { phase, version, message } = event.payload;
  const v = $("version");
  switch (phase) {
    case "checking":
      v.textContent = "checking…";
      break;
    case "downloading":
      v.textContent = `downloading v${version}…`;
      break;
    case "extracting":
      v.textContent = "extracting…";
      break;
    case "installing":
      v.textContent = "installing…";
      break;
    case "done":
      updateInstalled = true;
      syncSidebarRail();
      v.classList.remove("has-update");
      v.textContent = `v${version} installed — restart`;
      uiDialog({
        message: `clash v${version} installed. Restart now? Running sessions will be closed.`,
        okLabel: "Restart",
      }).then(async (restart) => {
        if (!restart) return;
        // Persist "where we were" BEFORE the re-exec. app.restart() (see the
        // backend restart_app) replaces the process without firing any window
        // teardown events, so the blur/pagehide/beforeunload flushes never run
        // on this path — without this await, the restored layout is stale and
        // sessions don't come back where we left them.
        await flushWorkspaces();
        invoke("restart_app").catch((e) => uiAlert(`Restart failed: ${e}`));
      });
      break;
    case "failed":
      v.textContent = message || "update failed";
      setTimeout(setVersionLabel, 5000);
      break;
  }
});

async function setVersionLabel() {
  const v = $("version");
  const offer = updateAvailable && !updateInstalled;
  try {
    v.textContent = `v${await invoke("get_version")}` + (offer ? ` → v${updateAvailable}` : "");
  } catch {
    v.textContent = "";
  }
  v.classList.toggle("has-update", !!offer);
  v.title = offer ? `clash v${updateAvailable} is available — click to install it` : "";
}

$("split-btn").onclick = addPane;
$("unsplit-btn").onclick = removePane;
$("details-close").onclick = () => hideDetails();
// Rail shows one right panel at a time; each panel's header switches to the other.
for (const b of document.querySelectorAll(".panel-switch button")) {
  b.onclick = () => {
    if (b.dataset.panel === "files") toggleFilesPanel(true);
    else $("details-btn").click();
  };
}
// A right-panel drawer closes like Topbar's drop-down: a press outside it (and
// outside a menu or dialog it opened) puts it away.
document.addEventListener("mousedown", (ev) => {
  if (!rightDrawerOpen()) return;
  const t = ev.target;
  if (!(t instanceof Element)) return;
  if (
    t.closest(
      "#details, #files-panel, #details-btn, #files-btn, #context-menu, .dialog-backdrop, .settings-backdrop, #modal-backdrop, .tour-backdrop, .tour-tip"
    )
  )
    return;
  closeRightDrawers();
});
$("details-btn").onclick = () => {
  if ($("details").classList.contains("hidden")) {
    if (state.activeTab) showDetails(state.activeTab);
    else if (state.sessions[0]) showDetails(state.sessions[0].id);
  } else {
    hideDetails();
  }
};
$("keepers-toggle").onclick = () => sidebarToggle("keepers");
$("keepers-overview-btn").onclick = (e) => {
  e.stopPropagation();
  openKeepersTab();
};
$("new-keeper-btn").onclick = (e) => {
  e.stopPropagation();
  newKeeperFlow();
};

// SETTINGS section collapses like SCRATCHES; the choice persists. Collapsed
// by default — the footer rows (session count, version) stay visible.
function toggleSettings(open) {
  const want = open ?? $("settings-body").classList.contains("hidden");
  $("settings-body").classList.toggle("hidden", !want);
  saveWorkspaces();
  $("settings-caret").textContent = want ? "▾" : "▸";
  try {
    localStorage.setItem("clash-settings-open", want ? "1" : "0");
  } catch (e) {
    void e;
  }
}
$("settings-toggle").onclick = () => toggleSettings();
try {
  if (localStorage.getItem("clash-settings-open") === "1") toggleSettings(true);
} catch (e) {
  void e;
}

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
// Every other function key (Home, End, F1…) arrives the same way — never type it.
document.addEventListener(
  "beforeinput",
  (e) => {
    if (isFunctionKeyText(e.data)) e.preventDefault();
  },
  true
);

document.addEventListener("keydown", (e) => {
  const inInput =
    document.activeElement &&
    (document.activeElement.tagName === "INPUT" ||
      document.activeElement.classList.contains("xterm-helper-textarea"));

  if (e.metaKey && e.key === ",") {
    e.preventDefault();
    if (settingsOpen()) closeSettings();
    else openSettings();
    return;
  }
  if (e.key === "Escape") {
    if (settingsOpen()) {
      closeSettings();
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
  // Workspace shortcuts (cmux layout: ⌘N new, ⌘1-9 switch, ⌘⇧R rename, ⌘⇧W close)
  if (e.metaKey && !e.shiftKey && e.key === "n") {
    e.preventDefault();
    newWorkspace();
    return;
  }
  if (e.metaKey && !e.shiftKey && e.key >= "1" && e.key <= "9") {
    e.preventDefault();
    switchWorkspace(Number(e.key) - 1);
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
    if (!filesPanel.open) toggleFilesPanel(true);
    $("files-filter").focus();
    $("files-filter").select();
    return;
  }
  if (e.metaKey && e.key === "b") {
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
      if (e.key === "0") {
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
    if (entry && entry.kind === "claude") {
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
  if (e.metaKey && e.key === "f") {
    e.preventDefault();
    $("search").focus();
    return;
  }
  if (e.metaKey && !e.shiftKey && e.key.toLowerCase() === "i") {
    e.preventDefault();
    openInboxTab();
    return;
  }
  if (e.metaKey && !e.shiftKey && e.key === "k") {
    e.preventDefault();
    const entry = state.activeTab && state.open.get(state.activeTab);
    if (entry && entry.term) entry.term.clear();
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
$("refresh-wf-btn").innerHTML = svgIcon("reload", 13);
$("refresh-wf-btn").onclick = (e) => {
  e.stopPropagation();
  spinButton($("refresh-wf-btn"), async () => {
    if (!state.wfOpen) await sidebarShow("workflows"); // opening already refreshes
    else await refreshWorkflows();
  });
};
$("inbox-btn").onclick = (e) => {
  e.stopPropagation();
  openInboxTab();
};
$("insights-btn").innerHTML = svgIcon("bulb", 13);
$("insights-btn").onclick = (e) => {
  e.stopPropagation();
  openInsightsTab();
};
$("machines-btn").innerHTML = svgIcon("monitor", 13);
$("machines-btn").onclick = (e) => {
  e.stopPropagation();
  openMachinesTab();
};
$("new-wf-btn").onclick = (e) => {
  e.stopPropagation();
  newWorkflowFlow();
};
$("wf-select-btn").onclick = (e) => {
  e.stopPropagation();
  if (state.wfSelecting) wfEndSelection();
  else {
    state.wfSelecting = true;
    // Selecting is pointless on a collapsed list.
    if (!state.wfOpen) sidebarShow("workflows");
    renderWorkflows();
  }
};
$("wf-clean-btn").onclick = (e) => {
  e.stopPropagation();
  wfCleanWorktrees();
};
$("wf-board-btn").onclick = (e) => {
  e.stopPropagation();
  openWorkflowBoardTab();
};
$("wf-prs-btn").onclick = (e) => {
  e.stopPropagation();
  openWorkflowPrDashboardTab();
};
$("wf-explain-pr-btn").onclick = (e) => {
  e.stopPropagation();
  explainPrFlow();
};
$("wf-skills-btn").innerHTML = svgIcon("zap", 13);
$("wf-skills-btn").onclick = (e) => {
  e.stopPropagation();
  openSkillsTab();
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
  // Anywhere in an open comment composer (its buttons included — the draft
  // lives in the textarea either way), or any focused text field on the tab.
  const editing =
    !!active &&
    ((composer && composer.contains(active)) ||
      (el.contains(active) &&
        (active.tagName === "INPUT" ||
          active.tagName === "TEXTAREA" ||
          active.isContentEditable)));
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
    if (!itemPrs(item.meta).length) continue;
    const key = wfKey(item.project, item.slug);
    const visible =
      state.wfOpen ||
      state.open.has(`view:workflow:${key}`) ||
      state.open.has("view:wfprs") ||
      state.open.has("view:inbox");
    if (!visible) continue;
    invoke("refresh_workflow_pr", {
      project: item.project,
      slug: item.slug,
      force: false,
    }).catch(() => {}); // gh absent → buttons already degrade; polling stays quiet
  }
}, 60_000);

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
function makeBrowserEntry(id, url, name, renamed) {
  const entry = {
    kind: "browser",
    id,
    tabId: id.slice("browser-".length),
    url,
    name: name || (url === "about:blank" ? "New tab" : hostnameOf(url)),
    renamed: !!renamed,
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
    state.open.set(t.id, makeBrowserEntry(t.id, t.url, t.name, t.renamed));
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
        invoke("browser_open", { tab: entry.tabId, url: entry.url, ...rect })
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
// chosen in Settings → Appearance → Layout decides what each one looks like.
// The decisions are the pure SidebarLayout (layout.js); this adapter only
// applies them. `state.wfOpen` / `notesOpen` / `keepersOpen` stay the one answer
// to "is that list expanded", so every refresh path that reads them works the
// same under every layout. Full design: docs/gui.md → Layouts.

const SECTION_TOGGLES = {
  workflows: () => toggleWorkflows(),
  scratches: () => toggleNotes(),
  keepers: () => toggleKeepers(),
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
  for (const item of SidebarLayout.railItems(plan.active, { workflows: state.wfUnread.size, keepers: keepersNeedingYou() })) {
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
    if (stacks) {
      b.oncontextmenu = (ev) => stackSideMenu(ev, item.id);
      b.addEventListener("mousedown", (ev) => dragViewToSide(ev, item.id, b));
    }
  }
  rail.appendChild(Object.assign(document.createElement("div"), { className: "spacer" }));
  const inbox = attentionSummary(inboxActiveRows());
  button("rail-view", svgIcon("inbox", 18) + badge(inbox.total, inbox.blocking > 0), "Inbox (⌘I)", () =>
    $("inbox-btn").click()
  );
  button(
    "rail-view" + (state.insightsNew ? " has-news" : ""),
    svgIcon("bulb", 18),
    state.insightsNew ? `Insights — ${state.insightsNew.count} new suggestions` : "Insights",
    () => openInsightsTab()
  );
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
function applyStackWeights(on) {
  const grow = SidebarLayout.stackFlex(stackViews, stackSides, stackWeights);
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
  applyStackWeights(!!stacked);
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
  const next = SidebarLayout.stackToggle(stackViews, id, { solo, sides: stackSides });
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

/// A stacking rail icon's right-click: which sidebar the view sits in.
function stackSideMenu(ev, id) {
  ev.preventDefault();
  const here = stackSides[id];
  showContextMenu(ev.clientX, ev.clientY, [
    { label: "Move to left sidebar", hint: here === "left" ? "✓" : "", action: () => moveViewToSide(id, "left") },
    { label: "Move to right sidebar", hint: here === "right" ? "✓" : "", action: () => moveViewToSide(id, "right") },
  ]);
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
  for (const item of SidebarLayout.railItems(plan.active, { workflows: state.wfUnread.size, keepers: keepersNeedingYou() })) {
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

// ── Sidebar section heights (WORKFLOWS / KEEPERS / SCRATCHES) ───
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
initSectionResizer("notes-resizer", "notes-section", "notesHeight");
initSectionResizer("wf-resizer", "wf-section", "wfHeight");
reapplySectionHeights();
window.addEventListener("resize", reapplySectionHeights);

$("new-ws-btn").onclick = newWorkspace;

// ── Settings (sidebar footer) ───────────────────────────────────

$("default-cwd").addEventListener("change", () => {
  state.settings.defaultCwd = $("default-cwd").value.trim();
  persistSetting("defaultCwd");
});

/// Scratch directory lives in the shared config.toml (not gui-state) so the
/// TUI sees it too — persisted via the backend, which echoes back the
/// resolved absolute path. An empty value resets to the default.
$("set-scratch-dir").addEventListener("change", async () => {
  const el = $("set-scratch-dir");
  try {
    el.value = await invoke("set_scratch_dir", { path: el.value.trim() });
    if (state.notesOpen) await refreshNotes();
  } catch (e) {
    uiAlert(`Scratch directory: ${e}`);
    try {
      el.value = await invoke("get_scratch_dir");
    } catch (_) {}
  }
});

/// Same contract for the workflows directory (dedicated root, config.toml).
$("set-workflows-dir").addEventListener("change", async () => {
  const el = $("set-workflows-dir");
  try {
    el.value = await invoke("set_workflows_dir", { path: el.value.trim() });
    if (state.wfOpen) await refreshWorkflows();
  } catch (e) {
    uiAlert(`Workflows directory: ${e}`);
    try {
      el.value = await invoke("get_workflows_dir");
    } catch (_) {}
  }
});

/// Reflect the current scratch directory (from config) into the field at boot.
async function loadScratchDir() {
  try {
    $("set-scratch-dir").value = await invoke("get_scratch_dir");
  } catch (e) {
    console.error("get_scratch_dir failed:", e);
  }
  try {
    $("set-workflows-dir").value = await invoke("get_workflows_dir");
  } catch (e) {
    console.error("get_workflows_dir failed:", e);
  }
}

/// Reflect persisted settings into the footer controls.
function syncSettingsUi() {
  const s = state.settings;
  if ($("set-layout")) $("set-layout").value = SidebarLayout.layoutOf(s.layout).id;
  if ($("set-rail-stack")) $("set-rail-stack").checked = !!s.railStack;
  syncRailStackRow();
  if ($("set-wf-item-view")) $("set-wf-item-view").value = WfOutline.itemViewOf(s.workflowView).id;
  syncLayoutNote();
  const theme = $("set-theme");
  if (theme) {
    // Built once, from the theme table — dark first, then light, each group
    // alphabetical, with the two clash themes pinned to the top of theirs.
    if (!theme.options.length) {
      const rank = (id) => (id.startsWith("clash-") ? 0 : 1);
      const entries = Object.entries(THEMES).sort(
        (a, b) =>
          Number(b[1].dark) - Number(a[1].dark) ||
          rank(a[0]) - rank(b[0]) ||
          a[1].label.localeCompare(b[1].label)
      );
      for (const [id, t] of entries) {
        const o = document.createElement("option");
        o.value = id;
        o.textContent = `${t.label} ${t.dark ? "◐" : "◑"}`;
        theme.appendChild(o);
      }
    }
    theme.value = s.theme;
  }
  $("set-fontfamily").value = s.fontFamily;
  $("set-fontsize").value = s.fontSize;
  $("set-font-weight").value = s.fontWeight;
  $("set-font-weight-bold").value = s.fontWeightBold;
  $("set-line-height").value = s.lineHeight;
  $("set-letter-spacing").value = s.letterSpacing;
  $("set-cursor-style").value = s.cursorStyle;
  $("set-cursor-inactive").value = s.cursorInactiveStyle;
  $("set-cursor-width").value = s.cursorWidth;
  $("set-cursor-blink").checked = s.cursorBlink;
  $("set-min-contrast").value = s.minimumContrast;
  $("set-bright-bold").checked = s.brightBold;
  $("set-scrollback").value = s.scrollback;
  $("set-scroll-speed").value = s.scrollSpeed;
  $("set-smooth-scroll").value = s.smoothScroll;
  $("set-copy-select").checked = s.copyOnSelect;
  $("set-rclick-word").checked = s.rightClickWord;
  $("set-option-meta").checked = s.optionMeta;
  $("set-bell-toast").checked = s.bellToast;
  $("set-link-open").value = s.linkOpen;
  $("set-notify").checked = s.notifications;
  $("set-title-attention").checked = s.titleAttention;
  $("set-confirm-kill").checked = s.confirmKill;
  $("set-refresh-secs").value = s.refreshSecs;
  syncPickerSelects();
  syncQuickSettings();
}

/// Fill the shell / TUI-terminal selects from what the backend detected. Called
/// again once detection lands, since it resolves after the first sync.
function syncPickerSelects() {
  const shell = $("set-term-shell");
  if (shell) {
    shell.innerHTML = "";
    for (const [value, label] of [["", "Default ($SHELL)"], ...detectedShells.map((s) => [s, s])]) {
      const o = document.createElement("option");
      o.value = value;
      o.textContent = label;
      shell.appendChild(o);
    }
    shell.value = detectedShells.includes(state.settings.termShell)
      ? state.settings.termShell
      : "";
  }
  const tui = $("set-tui-terminal");
  if (tui) {
    tui.innerHTML = "";
    const opts = [["", "Auto — split pane or default"], ...detectedTerminals.map((t) => [t.id, t.name])];
    for (const [value, label] of opts) {
      const o = document.createElement("option");
      o.value = value;
      o.textContent = label;
      tui.appendChild(o);
    }
    tui.value = detectedTerminals.some((t) => t.id === state.settings.tuiTerminal)
      ? state.settings.tuiTerminal
      : "";
  }
}

// ── Settings modal (⌘,) ─────────────────────────────────────────
// Every setting, by topic. The sidebar's quick settings (`data-mirror`) are
// thin proxies of a few of these controls: the modal's control stays the one
// its binding listens to, so nothing is wired twice.

let settingsTab = "general";

function settingsTabs() {
  return [...document.querySelectorAll("#settings-pane .settings-tab")];
}

function renderSettingsTabs() {
  const nav = $("settings-tabs");
  nav.replaceChildren();
  for (const sec of settingsTabs()) {
    const b = document.createElement("button");
    b.type = "button";
    b.textContent = sec.dataset.label;
    b.dataset.tab = sec.dataset.tab;
    b.onclick = () => showSettingsTab(sec.dataset.tab);
    nav.appendChild(b);
  }
}

function showSettingsTab(tab) {
  settingsTab = tab;
  if ($("settings-filter").value) $("settings-filter").value = "";
  filterSettings("");
  $("settings-pane").scrollTop = 0;
}

function settingsOpen() {
  return !$("settings-modal").classList.contains("hidden");
}

function openSettings(tab) {
  if (railSettingsOpen) toggleRailSettings(false);
  hideBrowserWebviews();
  $("settings-modal").classList.remove("hidden");
  renderSettingsTabs();
  showSettingsTab(tab || settingsTab);
  setTimeout(() => $("settings-filter").focus(), 0);
}

function closeSettings() {
  if (!settingsOpen()) return;
  $("settings-modal").classList.add("hidden");
  syncQuickSettings();
  fitAll(); // brings back the browser webviews hidden on open
}
$("settings-open-btn").onclick = () => openSettings();
$("settings-close").onclick = closeSettings;
wireBackdropDismiss($("settings-modal"), closeSettings);

/// Search every tab at once: an empty query shows the current tab; a query
/// stacks the matching rows of every tab (each labelled with its tab) and
/// hides a group header with nothing matching under it. `filtered-out`, not
/// `hidden`: some rows are hidden by their own logic (sizing, transports),
/// and clearing a search must not reveal them.
function filterSettings(query) {
  const q = query.trim().toLowerCase();
  let any = false;
  for (const sec of settingsTabs()) {
    let group = null;
    let groupHit = false;
    let secHit = false;
    const flush = () => {
      if (group) group.classList.toggle("filtered-out", !!q && !groupHit);
    };
    for (const el of sec.children) {
      if (el.classList.contains("settings-group")) {
        flush();
        group = el;
        groupHit = false;
        continue;
      }
      const hit = !q || el.textContent.toLowerCase().includes(q);
      el.classList.toggle("filtered-out", !hit);
      if (hit) {
        groupHit = true;
        secHit = true;
      }
    }
    flush();
    sec.classList.toggle("hidden", q ? !secHit : sec.dataset.tab !== settingsTab);
    if (secHit) any = true;
  }
  $("settings-pane").classList.toggle("searching", !!q);
  $("settings-empty").classList.toggle("hidden", !q || any);
  for (const b of $("settings-tabs").children) b.classList.toggle("on", !q && b.dataset.tab === settingsTab);
}

/// The sidebar's quick settings: each proxies the modal control named by its
/// `data-mirror`. A change is forwarded as that control's own `change`, so its
/// binding (validation, persistence, live-apply) runs exactly as from the
/// modal; values are copied back whenever the control may have moved.
function syncQuickSettings() {
  for (const m of document.querySelectorAll("[data-mirror]")) {
    const t = $(m.dataset.mirror);
    if (!t) continue;
    if (m.tagName === "SELECT") {
      if (m.innerHTML !== t.innerHTML) m.innerHTML = t.innerHTML;
      m.value = t.value;
    } else if (m.type === "checkbox") {
      m.checked = t.checked;
    } else {
      m.value = t.value;
    }
  }
}
for (const m of document.querySelectorAll("[data-mirror]")) {
  const t = $(m.dataset.mirror);
  if (!t) continue;
  m.addEventListener("change", () => {
    if (m.type === "checkbox") t.checked = m.checked;
    else t.value = m.value;
    t.dispatchEvent(new Event("change"));
    setTimeout(syncQuickSettings, 0);
  });
  t.addEventListener("change", () => setTimeout(syncQuickSettings, 0));
}

/// Live-apply an xterm option to every open terminal, then persist.
// ── Live config reload ──────────────────────────────────────────
// config.toml is watched, so an edit by hand, by the TUI, or by another clash
// instance lands here without a restart.

/// Pending refit request, coalesced to one animation frame.
///
/// A reload fans out: re-read → diff → push xterm options → possibly refit every
/// open terminal. At the default 200 ms watcher debounce, an editor that saves on
/// every keystroke would otherwise turn one burst of saves into a burst of refits
/// across every pane. Only keys the schema marks `x-refit` (font, line height,
/// letter spacing) enter that path at all, and never more than once per frame.
let refitQueued = false;
function queueRefit() {
  if (refitQueued) return;
  refitQueued = true;
  requestAnimationFrame(() => {
    refitQueued = false;
    fitAll();
  });
}

/// Show a config load error as a toast. The backend keeps serving the last good
/// values, so this is the only signal that the file on disk is broken — the old
/// behaviour logged a warning nobody could see and silently used defaults.
function showConfigError(message) {
  flashToast(`Config error — ${message}`);
}

/// Apply a `config-changed` event: the changed dotted paths, the subset needing
/// a refit, and the new effective shared settings.
function applyConfigChange(payload) {
  const changed = (payload && payload.changed) || [];
  const settings = (payload && payload.settings) || {};
  if (!changed.length) return;

  Object.assign(state.settings, settings);
  syncSettingsUi();
  $("default-cwd").value = state.settings.defaultCwd;

  // Keys with a live effect beyond the settings panel.
  if (changed.includes("sessions.refresh_secs")) restartSessionPoll();
  if (changed.includes("notifications.enabled")) {
    invoke("set_notifications_enabled", { enabled: state.settings.notifications }).catch(
      console.error
    );
  }
  if (changed.includes("notifications.title_attention")) refreshSessions();
  if (changed.some((k) => k.startsWith("insights."))) {
    invoke("get_insights_settings").then(syncInsightsSettingsUi).catch(() => {});
    syncInsights(true);
  }

  if (payload && payload.refit && payload.refit.length) queueRefit();
  dlog(`config reloaded: ${changed.join(", ")}`);
}

function listenForConfigReload() {
  listen("config-changed", (e) => applyConfigChange(e.payload)).catch((err) =>
    console.error("config-changed listen failed:", err)
  );
  listen("config-error", (e) => showConfigError(e.payload)).catch((err) =>
    console.error("config-error listen failed:", err)
  );
}

function applyTermOption(key, value) {
  for (const entry of state.open.values()) {
    if (entry.term) entry.term.options[key] = value;
  }
  saveWorkspaces();
  pushRemoteAppearance();
}

$("set-fontsize").addEventListener("change", () => {
  const v = Math.round(Number($("set-fontsize").value));
  if (!Number.isFinite(v) || v < 9 || v > 24) {
    $("set-fontsize").value = state.settings.fontSize;
    return;
  }
  state.settings.fontSize = v;
  // Live-apply to every open terminal; refit so cols/rows track the metrics.
  for (const entry of state.open.values()) {
    if (entry.term) entry.term.options.fontSize = v;
  }
  fitAll();
  saveWorkspaces();
  pushRemoteAppearance();
});

$("set-scrollback").addEventListener("change", () => {
  const v = Math.round(Number($("set-scrollback").value));
  if (!Number.isFinite(v) || v < 0 || v > 200000) {
    $("set-scrollback").value = state.settings.scrollback;
    return;
  }
  state.settings.scrollback = v;
  applyTermOption("scrollback", v);
});

$("set-cursor-style").addEventListener("change", () => {
  state.settings.cursorStyle = $("set-cursor-style").value;
  applyTermOption("cursorStyle", state.settings.cursorStyle);
});

$("set-cursor-blink").addEventListener("change", () => {
  state.settings.cursorBlink = $("set-cursor-blink").checked;
  applyTermOption("cursorBlink", state.settings.cursorBlink);
});

$("set-copy-select").addEventListener("change", () => {
  state.settings.copyOnSelect = $("set-copy-select").checked;
  saveWorkspaces();
});

$("set-option-meta").addEventListener("change", () => {
  state.settings.optionMeta = $("set-option-meta").checked;
  applyTermOption("macOptionIsMeta", state.settings.optionMeta);
});

$("set-link-open").addEventListener("change", () => {
  state.settings.linkOpen = $("set-link-open").value;
  saveWorkspaces();
});

$("set-notify").addEventListener("change", () => {
  state.settings.notifications = $("set-notify").checked;
  invoke("set_notifications_enabled", { enabled: state.settings.notifications }).catch(console.error);
  persistSetting("notifications");
});

// ── Settings: generic wiring ────────────────────────────────────
// Everything below is declarative: one row per control, so a new setting is a
// line here plus a line in syncSettingsUi — no bespoke handler each time.

/// Bind a numeric input to a setting. Out-of-range or non-numeric input snaps
/// back to the stored value. `option` live-applies to open terminals (xterm
/// option name); `refit` re-measures the grid when metrics changed.
function bindNumberSetting(id, key, { min, max, step = 1, option = null, refit = false }) {
  const el = $(id);
  if (!el) return;
  el.addEventListener("change", () => {
    const raw = Number(el.value);
    const v = step < 1 ? Math.round(raw / step) * step : Math.round(raw);
    if (!Number.isFinite(v) || v < min || v > max) {
      el.value = state.settings[key];
      return;
    }
    // Floating-point steps (line height 1.05) accumulate noise — pin to 2dp.
    state.settings[key] = step < 1 ? Number(v.toFixed(2)) : v;
    el.value = state.settings[key];
    if (option) applyTermOption(option, state.settings[key]);
    else persistSetting(key);
    if (refit) fitAll();
  });
}

/// Bind a checkbox or select to a setting; `option` live-applies to terminals.
function bindChoiceSetting(id, key, { option = null, refit = false, onChange = null } = {}) {
  const el = $(id);
  if (!el) return;
  el.addEventListener("change", () => {
    state.settings[key] = el.type === "checkbox" ? el.checked : el.value;
    if (option) applyTermOption(option, state.settings[key]);
    else persistSetting(key);
    if (refit) fitAll();
    if (onChange) onChange(state.settings[key]);
  });
}

// Appearance
bindChoiceSetting("set-theme", "theme", {
  onChange: (id) => {
    applyTheme(id);
    // Terminal colours changed under the WebGL renderer's texture atlas.
    for (const entry of state.open.values()) {
      if (entry.term) entry.term.clearTextureAtlas?.();
    }
  },
});
// Workflow item view: every open item tab is rebuilt in the chosen view.
bindChoiceSetting("set-wf-item-view", "workflowView", { onChange: () => rebuildOpenWorkflowTabs() });

// Layout: the sidebar adapter re-arranges the window in place.
bindChoiceSetting("set-layout", "layout", {
  onChange: (id) => {
    syncLayoutNote();
    switchSidebarLayout(id);
  },
});
// Rail's Stack option: the right sidebar stacks its views instead of showing one.
bindChoiceSetting("set-rail-stack", "railStack", {
  onChange: () => {
    syncLayoutNote();
    setSidebarCollapsed(false, ["right"]);
    applySidebarLayout();
  },
});

/// The Layout setting's one-line description of the chosen layout.
function syncLayoutNote() {
  const note = $("set-layout-note");
  if (note) note.textContent = currentLayout().detail;
}

/// The Stack option shows only under a layout that has one (layout.js `stackable`).
function syncRailStackRow() {
  const stackable = !!SidebarLayout.layoutOf(state.settings.layout).stackable;
  for (const el of document.querySelectorAll(".rail-stack-row")) el.classList.toggle("hidden", !stackable);
}

// Terminal · text (metrics changes need a refit so cols/rows track the cell box)
bindChoiceSetting("set-font-weight", "fontWeight", { option: "fontWeight", refit: true });
bindChoiceSetting("set-font-weight-bold", "fontWeightBold", {
  option: "fontWeightBold",
  refit: true,
});
bindNumberSetting("set-line-height", "lineHeight", {
  min: 1,
  max: 2,
  step: 0.05,
  option: "lineHeight",
  refit: true,
});
bindNumberSetting("set-letter-spacing", "letterSpacing", {
  min: -2,
  max: 5,
  step: 0.5,
  option: "letterSpacing",
  refit: true,
});
// Terminal · cursor
bindChoiceSetting("set-cursor-inactive", "cursorInactiveStyle", {
  option: "cursorInactiveStyle",
});
bindNumberSetting("set-cursor-width", "cursorWidth", { min: 1, max: 5, option: "cursorWidth" });
// Terminal · colors
bindNumberSetting("set-min-contrast", "minimumContrast", {
  min: 1,
  max: 21,
  step: 0.5,
  option: "minimumContrastRatio",
});
bindChoiceSetting("set-bright-bold", "brightBold", { option: "drawBoldTextInBrightColors" });
// Terminal · scroll & input
bindNumberSetting("set-scroll-speed", "scrollSpeed", {
  min: 1,
  max: 10,
  option: "scrollSensitivity",
});
bindNumberSetting("set-smooth-scroll", "smoothScroll", {
  min: 0,
  max: 500,
  option: "smoothScrollDuration",
});
bindChoiceSetting("set-rclick-word", "rightClickWord", { option: "rightClickSelectsWord" });
bindChoiceSetting("set-bell-toast", "bellToast");
// clash
bindChoiceSetting("set-title-attention", "titleAttention", {
  // Drop a stale "(2!)" immediately when the marker is switched off.
  onChange: () => refreshSessions(),
});
bindChoiceSetting("set-confirm-kill", "confirmKill");
bindNumberSetting("set-refresh-secs", "refreshSecs", { min: 1, max: 30 });
// Second listener, after the bind above has validated and stored the value.
$("set-refresh-secs").addEventListener("change", restartSessionPoll);
bindChoiceSetting("set-term-shell", "termShell");
bindChoiceSetting("set-tui-terminal", "tuiTerminal");

/// The `claude` binary lives in config.toml (shared with the TUI), so it round
/// trips through the backend, which validates an absolute path and echoes the
/// effective value back.
$("set-claude-bin").addEventListener("change", async () => {
  const el = $("set-claude-bin");
  try {
    el.value = await invoke("set_claude_bin", { path: el.value.trim() });
  } catch (e) {
    uiAlert(`Claude binary: ${e}`);
    try {
      el.value = await invoke("get_claude_bin");
    } catch (_) {}
  }
});

/// Hermes sessions report their status through a plugin clash enables at
/// startup (through Hermes's own command). The note under the binary shows
/// only when that did not happen: the enable failed, or the plugin was
/// disabled in Hermes — which clash then leaves alone.
function syncHermesPluginNote(cfg) {
  const note = $("set-hermes-plugin-note");
  const state = cfg.hermesAvailable !== false ? cfg.hermesPlugin : "";
  const show = state === "off" || state === "disabled";
  note.classList.toggle("hidden", !show);
  if (!show || note.dataset.built === state) return;
  note.dataset.built = state;
  note.textContent = "";
  const cmd = "hermes plugins enable clash-status";
  note.append(
    state === "disabled"
      ? "clash's status plugin is disabled in Hermes, so Hermes sessions show no live status " +
          "(thinking, waiting, blocked on an approval). clash leaves your choice alone; to turn it back on, run: "
      : "clash could not enable its status plugin in Hermes (see clash.log), so Hermes sessions " +
          "show no live status. Run once: ",
  );
  const code = document.createElement("code");
  code.textContent = cmd;
  note.append(code, " ");
  const copy = document.createElement("button");
  copy.type = "button";
  copy.textContent = "Copy";
  copy.onclick = () => copyText(cmd, "the command — run it in a terminal");
  note.append(copy);
}

/// Agent-CLI settings live in config.toml (shared with the TUI) and round trip
/// through `set_agent_setting`, which validates and echoes the effective values.
function syncAgentSettingsUi(cfg) {
  $("set-omp-bin").value = cfg.ompBin;
  $("set-hermes-bin").value = cfg.hermesBin || "";
  syncHermesPluginNote(cfg);
  $("set-default-agent").value = cfg.defaultAgent;
  $("set-wf-agent").value = cfg.workflowAgent;
  $("set-wf-omp-model").value = cfg.ompModel;
  $("set-wf-hermes-model").value = cfg.hermesModel || "";
  $("set-wf-lead-model").value = cfg.leadModel;
  $("set-wf-delegation").value = cfg.delegation;
  $("set-wf-assist").value = cfg.assist || "suggest";
  $("set-wf-explain-detail").value = cfg.explainDetail || "critical";
  // Read by the action bar and the hand-back listener; a change repaints the
  // open items so the strip appears or goes at once.
  const assist = cfg.assist || "suggest";
  const repaint = state.wfAssist !== undefined && state.wfAssist !== assist;
  state.wfAssist = assist;
  if (repaint) rebuildOpenWorkflowTabs();
  $("set-wf-subagent-model").value = cfg.subagentModel;
  $("set-wf-omp-subagent-model").value = cfg.ompSubagentModel || "";
  $("set-wf-review-sizing").value = cfg.reviewSizing || "auto";
  $("set-wf-small-review-model").value = cfg.smallReviewModel || "";
  $("set-wf-large-review-subagent-model").value = cfg.largeReviewSubagentModel || "";
  // Solo launches no subagents, so their model is not in play — on either harness.
  for (const row of ["set-wf-subagent-row", "set-wf-omp-subagent-row"])
    $(row).classList.toggle("setting-inactive", cfg.delegation === "solo");
  // The tier models are only read while sizing is on (and large subagents only under Team).
  const sizing = cfg.reviewSizing !== "off";
  $("set-wf-small-review-row").classList.toggle("setting-inactive", !sizing);
  $("set-wf-large-review-row").classList.toggle("setting-inactive", !sizing || cfg.delegation === "solo");
  syncQuickSettings();
}
for (const [id, key] of [
  ["set-omp-bin", "general.omp_bin"],
  ["set-hermes-bin", "general.hermes_bin"],
  ["set-default-agent", "general.default_agent"],
  ["set-wf-agent", "workflows.agent"],
  ["set-wf-omp-model", "workflows.omp_model"],
  ["set-wf-hermes-model", "workflows.hermes_model"],
  ["set-wf-lead-model", "workflows.lead_model"],
  ["set-wf-delegation", "workflows.delegation"],
  ["set-wf-assist", "workflows.assist"],
  ["set-wf-explain-detail", "workflows.explain_detail"],
  ["set-wf-subagent-model", "workflows.subagent_model"],
  ["set-wf-omp-subagent-model", "workflows.omp_subagent_model"],
  ["set-wf-review-sizing", "workflows.review_sizing"],
  ["set-wf-small-review-model", "workflows.small_review_model"],
  ["set-wf-large-review-subagent-model", "workflows.large_review_subagent_model"],
]) {
  $(id).addEventListener("change", async () => {
    try {
      syncAgentSettingsUi(await invoke("set_agent_setting", { key, value: $(id).value }));
    } catch (e) {
      uiAlert(`${key}: ${e}`);
      invoke("get_agent_settings").then(syncAgentSettingsUi).catch(() => {});
    }
  });
}

/// `[jev]` (config.toml): the Decisions · Jev group of Settings → Models.
/// The key is write-only: the backend says whether one is set, never which.
function syncJevSettingsUi(cfg) {
  state.jev = cfg;
  $("set-jev-enabled").checked = !!cfg.enabled;
  $("set-jev-provider").value = cfg.provider || "openrouter";
  $("set-jev-base-url").value = cfg.baseUrl || "";
  $("set-jev-model").value = cfg.model || "";
  $("set-jev-threshold").value = String(cfg.threshold ?? 0.9);
  $("set-jev-next").checked = !!cfg.nextStep;
  $("set-jev-veto").checked = !!cfg.applyVeto;
  $("set-jev-decisions").checked = !!cfg.decisions;
  $("set-jev-depth").checked = !!cfg.reviewDepth;
  const key = $("set-jev-key");
  key.value = "";
  key.placeholder = cfg.keySet
    ? "set — type to replace"
    : cfg.keySource
      ? `from ${/^[A-Z_]+$/.test(cfg.keySource) ? cfg.keySource : `${cfg.keySource}'s key`} — type to override`
      : (cfg.provider || "openrouter") === "openrouter"
        ? "none found — not in OPENROUTER_API_KEY, Hermes or OMP"
        : "not set — sent without one";
  $("set-jev-url-row").classList.toggle("setting-inactive", cfg.provider !== "custom" && !cfg.baseUrl);
  for (const id of ["set-jev-provider", "set-jev-base-url", "set-jev-key", "set-jev-model", "set-jev-threshold", "set-jev-next", "set-jev-veto", "set-jev-decisions", "set-jev-depth"])
    $(id).closest(".setting-row, .setting-check").classList.toggle("setting-inactive", !cfg.enabled);
}
async function setJev(patch) {
  try {
    syncJevSettingsUi(await invoke("set_jev_settings", patch));
    rebuildOpenWorkflowTabs();
  } catch (e) {
    uiAlert(`Jev: ${e}`);
    invoke("get_jev_settings").then(syncJevSettingsUi).catch(() => {});
  }
}
for (const [id, arg] of [
  ["set-jev-enabled", "enabled"],
  ["set-jev-next", "nextStep"],
  ["set-jev-veto", "applyVeto"],
  ["set-jev-decisions", "decisions"],
  ["set-jev-depth", "reviewDepth"],
]) {
  $(id).addEventListener("change", () => setJev({ [arg]: $(id).checked }));
}
for (const [id, arg] of [
  ["set-jev-provider", "provider"],
  ["set-jev-base-url", "baseUrl"],
  ["set-jev-model", "model"],
]) {
  $(id).addEventListener("change", () => setJev({ [arg]: $(id).value }));
}
// A key is only ever written: an emptied field leaves the stored one alone.
$("set-jev-key").addEventListener("change", () => {
  const v = $("set-jev-key").value.trim();
  if (v) setJev({ apiKey: v });
});
$("set-jev-threshold").addEventListener("change", () => {
  const t = Number($("set-jev-threshold").value);
  if (Number.isFinite(t)) setJev({ threshold: t });
});
$("set-jev-test").onclick = () =>
  busyButton($("set-jev-test"), async () => {
    const out = $("set-jev-status");
    out.className = "setting-test-status";
    out.textContent = "asking…";
    try {
      out.textContent = `✓ ${await invoke("test_jev")}`;
      out.classList.add("ok");
    } catch (e) {
      out.textContent = `✕ ${e}`;
      out.classList.add("fail");
    }
  });
invoke("get_jev_settings").then(syncJevSettingsUi).catch(() => {});

/// `[insights]` (config.toml): Settings → Insights. The page and the inbox
/// row follow every change (`setInsightsSettings` → `syncInsights`).
function syncInsightsSettingsUi(cfg) {
  state.insightsSettings = cfg;
  $("set-insights-enabled").checked = !!cfg.enabled;
  $("set-insights-days").value = String(cfg.days ?? 14);
  const every = $("set-insights-every");
  const current = cfg.everyDays ?? 7;
  every.innerHTML = "";
  for (const c of everyChoices(current)) every.appendChild(new Option(c.label, String(c.value)));
  every.value = String(current);
  $("set-insights-exclude").value = Array.isArray(cfg.exclude) ? cfg.exclude.join(", ") : cfg.exclude || "";
  $("set-insights-agent").value = cfg.agent || "claude";
  for (const id of ["set-insights-days", "set-insights-every", "set-insights-exclude", "set-insights-agent"])
    $(id).closest(".setting-row").classList.toggle("setting-inactive", !cfg.enabled);
}
async function setInsightsSettings(patch) {
  try {
    syncInsightsSettingsUi(await invoke("set_insights_settings", patch));
  } catch (e) {
    uiAlert(`Insights: ${e}`);
    invoke("get_insights_settings").then(syncInsightsSettingsUi).catch(() => {});
  }
  await syncInsights(true);
}
$("set-insights-enabled").addEventListener("change", () => setInsightsSettings({ enabled: $("set-insights-enabled").checked }));
$("set-insights-days").addEventListener("change", () => {
  const days = cleanDays($("set-insights-days").value);
  if (days === null) {
    uiAlert("Look back takes a whole number of days, from 3 to 60.");
    $("set-insights-days").value = String((state.insightsSettings && state.insightsSettings.days) || 14);
    return;
  }
  setInsightsSettings({ days });
});
$("set-insights-every").addEventListener("change", () => setInsightsSettings({ everyDays: Number($("set-insights-every").value) }));
$("set-insights-exclude").addEventListener("change", () => setInsightsSettings({ exclude: $("set-insights-exclude").value.trim() }));
$("set-insights-agent").addEventListener("change", () => setInsightsSettings({ agent: $("set-insights-agent").value }));
invoke("get_insights_settings").then(syncInsightsSettingsUi).catch(() => {});

/// Ask Jev about an open item when something it would read changed. The
/// answers land in `jev.json`, whose write brings the item's tab back through
/// the watcher, so nothing here repaints. One request per item at a time.
const wfJevAsking = new Set();
let wfJevWarned = false;
function wfJevAdvise(project, slug) {
  if (!(state.jev && state.jev.enabled)) return;
  const key = wfKey(project, slug);
  if (wfJevAsking.has(key)) return;
  wfJevAsking.add(key);
  invoke("workflow_jev_advise", { project, slug })
    .catch((e) => {
      // Said once a session: a missing key or credits is a setting, not news.
      if (!wfJevWarned) flashToast(`Jev: ${e}`);
      wfJevWarned = true;
    })
    .finally(() => wfJevAsking.delete(key));
}

/// The workspace folder new workflow items live in (config.toml). clash
/// never creates it: the backend refuses a path that is not a folder.
$("set-wf-workspace").addEventListener("change", async () => {
  const el = $("set-wf-workspace");
  try {
    el.value = await invoke("set_workflow_workspace", { dir: el.value.trim() });
  } catch (e) {
    uiAlert(`Workspace: ${e}`);
    try {
      el.value = await invoke("get_workflow_workspace");
    } catch (_) {}
  }
});

/// The workflow PR skill lives in config.toml (shared with the TUI): when set,
/// the PR phase's kickoff carries it and the agent opens PRs through that
/// skill instead of raw `gh pr create`. Empty means repo conventions.
$("set-wf-pr-skill").addEventListener("change", async () => {
  const el = $("set-wf-pr-skill");
  try {
    el.value = await invoke("set_workflow_pr_skill", { skill: el.value.trim() });
  } catch (e) {
    uiAlert(`PR skill: ${e}`);
    try {
      el.value = await invoke("get_workflow_pr_skill");
    } catch (_) {}
  }
});

/// The background release check (`general.update_check`, config.toml).
$("set-update-check").addEventListener("change", async () => {
  const el = $("set-update-check");
  try {
    el.checked = await invoke("set_update_check", { enabled: el.checked });
    if (el.checked) checkForUpdate();
  } catch (e) {
    uiAlert(`Update check: ${e}`);
  }
});

/// The forge override lives in config.toml (shared with the TUI): auto
/// detects from the repo's origin remote, github forces the gh path, none
/// disables PR features for repos without a supported forge.
$("set-wf-forge").addEventListener("change", async () => {
  const el = $("set-wf-forge");
  try {
    el.value = await invoke("set_workflow_forge", { forge: el.value });
  } catch (e) {
    uiAlert(`Forge: ${e}`);
    try {
      el.value = await invoke("get_workflow_forge");
    } catch (_) {}
  }
});

/// The remote page (docs/remote.md) lives in config.toml; the backend starts,
/// moves or stops its server as soon as a value changes.
let remoteInfo = null;
function renderRemoteInfo(info) {
  remoteInfo = info || null;
  if (!info) return;
  $("set-remote-enabled").checked = !!info.enabled;
  $("set-remote-actions").checked = !!info.actions;
  $("set-remote-control").checked = !!info.control;
  $("set-remote-control").closest(".setting-check").classList.toggle("setting-inactive", !info.actions);
  renderRemoteDevices(info.devices || []);
  renderRemoteBlocked(info.blocked || []);
  if (document.activeElement !== $("set-remote-bind")) $("set-remote-bind").value = info.bind || "";
  if (document.activeElement !== $("set-remote-public-url")) $("set-remote-public-url").value = info.publicUrl || "";
  if (document.activeElement !== $("set-remote-max-devices")) $("set-remote-max-devices").value = info.maxDevices || "";
  const paired = (info.devices || []).length;
  const full = paired >= (info.maxDevices || Infinity);
  $("remote-devices-count").textContent = info.maxDevices
    ? `${paired} of ${info.maxDevices} paired${full ? " — unlink one, or raise the limit, to pair another" : ""}.`
    : "";
  $("remote-status").textContent = info.error
    ? `Not serving: ${info.error}`
    : info.listening
      ? `Serving on ${info.listening}. Pair a device below: it opens this page and types the code shown here.`
      : "Off.";
  $("remote-pair").disabled = !info.listening || full;
  $("remote-pair").title = full
    ? `${paired} of ${info.maxDevices} devices are paired: unlink one, or raise “Devices at most”, to pair another.`
    : "Pair a phone, tablet or another clash: this Mac shows a 6-digit code for two minutes, and the device types it.";
  renderRemoteTunnel(info);
  const choices = $("remote-choices");
  choices.textContent = "";
  for (const c of info.choices || []) {
    const b = document.createElement("button");
    b.className = "remote-choice" + (c.bind === info.bind ? " active" : "");
    b.textContent = c.label;
    b.title = `Listen on ${c.bind}` + (c.reach === "lan" ? " — anyone on this network can try the token, and traffic is not encrypted" : "");
    b.onclick = () => {
      $("set-remote-bind").value = c.bind;
      setRemote({ bind: c.bind });
    };
    choices.appendChild(b);
  }
}
/// The ngrok tunnel clash runs (`remote.tunnel`): what was found, what it
/// is doing, and the fields that only matter while it is on.
function remoteTunnelLine(info) {
  const t = info.tunnel || {};
  const st = t.status || {};
  if (t.mode !== "ngrok") return "";
  if (!info.enabled) return "Starts with the remote page — turn on “Serve the remote page” above.";
  switch (st.state) {
    case "missing":
      return t.pathSetting ? `No ngrok at ${t.pathSetting}.` : "ngrok is not installed: brew install ngrok, then Retry.";
    case "starting":
      return "Starting ngrok…";
    case "online":
      return `Online at ${st.url} — the QR code and address use it.${st.previous ? ` A new address: it was ${st.previous}, so devices paired there must pair again — set a static domain to keep one.` : ""}`;
    case "reconnecting":
      return `ngrok lost its connection and is retrying: ${st.error || "no answer"}.`;
    case "error":
      return `ngrok stopped: ${st.error || "it exited"}.`;
    default:
      return info.listening ? "Off." : "Waiting for the remote page to serve.";
  }
}
function renderRemoteTunnel(info) {
  const t = info.tunnel || {};
  const on = t.mode === "ngrok";
  $("set-remote-tunnel").checked = on;
  // What ngrok brings by itself; the fields below only override it.
  const found = [];
  if (t.found) found.push(`ngrok ${t.version ? t.version + " " : ""}found at ${t.found}`);
  if (t.found && t.authtokenSource) found.push(`authtoken from ${t.authtokenSource}`);
  if (t.found && t.lastUrl) found.push(`its address ${t.lastUrl}`);
  $("remote-ngrok-found").textContent = t.found
    ? `${found.join(" · ")}.${t.authtokenSource || t.authtokenSet ? "" : " No authtoken yet: run ngrok config add-authtoken once, or paste one below."}`
    : "ngrok is not installed (brew install ngrok, or name the binary below). Then sign up at ngrok.com and run ngrok config add-authtoken once.";
  $("remote-tunnel-fields").classList.toggle("setting-inactive", !on);
  if (document.activeElement !== $("set-remote-ngrok-domain")) $("set-remote-ngrok-domain").value = t.domain || "";
  $("set-remote-ngrok-domain").placeholder = t.lastUrl ? t.lastUrl.replace(/^https:\/\//, "") + " (ngrok's default)" : "ngrok's default for your account";
  if (document.activeElement !== $("set-remote-ngrok-path")) $("set-remote-ngrok-path").value = t.pathSetting || "";
  $("set-remote-ngrok-path").placeholder = t.found && !t.pathSetting ? t.found : "found on PATH";
  $("set-remote-ngrok-authtoken").placeholder = t.authtokenSet
    ? "•••••• (stored — overrides ngrok's)"
    : t.authtokenSource
      ? `from ${t.authtokenSource}`
      : "none found";
  $("remote-tunnel-status").textContent = remoteTunnelLine(info);
  const state = (t.status || {}).state;
  $("remote-tunnel-retry").hidden = !(on && info.listening && (state === "error" || state === "missing"));
  // The tunnel's address wins over the typed one while it is on.
  $("set-remote-public-url").disabled = on;
  $("set-remote-public-url").closest(".setting-row").classList.toggle("setting-inactive", on);
  $("remote-public-note").textContent = on
    ? "Not used while ngrok runs: its address goes in the QR code."
    : "For a tunnel or proxy you run yourself (tailscale serve, a reverse proxy) in front of the address above. Leave empty otherwise.";
}
async function setRemote(patch) {
  try {
    renderRemoteInfo(await invoke("set_remote_settings", { change: patch }));
  } catch (e) {
    uiAlert(`Remote: ${e}`);
    invoke("get_remote_info").then(renderRemoteInfo, () => {});
  }
}
$("set-remote-enabled").addEventListener("change", () => setRemote({ enabled: $("set-remote-enabled").checked }));
$("set-remote-bind").addEventListener("change", () => setRemote({ bind: $("set-remote-bind").value }));
$("set-remote-public-url").addEventListener("change", () => setRemote({ publicUrl: $("set-remote-public-url").value }));
$("set-remote-tunnel").addEventListener("change", async () => {
  const on = $("set-remote-tunnel").checked;
  if (
    on &&
    !(await uiConfirm(
      "Reach this clash from anywhere through ngrok? The page goes on the public internet: whoever finds its address can try a pairing code while you show one here, and a paired device's token works from anywhere — unlink a device as soon as you lose it.",
      "Use ngrok"
    ))
  ) {
    $("set-remote-tunnel").checked = false;
    return;
  }
  setRemote({ tunnel: on ? "ngrok" : "off" });
});
$("set-remote-ngrok-domain").addEventListener("change", () => setRemote({ ngrokDomain: $("set-remote-ngrok-domain").value }));
$("set-remote-ngrok-path").addEventListener("change", () => setRemote({ ngrokPath: $("set-remote-ngrok-path").value }));
// Write-only: the backend says whether one is stored, never what it is.
$("set-remote-ngrok-authtoken").addEventListener("change", async () => {
  const el = $("set-remote-ngrok-authtoken");
  const value = el.value;
  el.value = "";
  await setRemote({ ngrokAuthtoken: value });
});
$("remote-tunnel-retry").onclick = async () => {
  try {
    await invoke("retry_remote_tunnel");
  } catch (e) {
    uiAlert(`Remote: ${e}`);
  }
};
// ngrok's state changes on its own (online, dropped, refused).
listen("remote-tunnel", () => invoke("get_remote_info").then(renderRemoteInfo, () => {})).catch(() => {});
listen("remote-pair-blocked", (e) => {
  flashToast(`${e.payload || "A device"} was blocked for an hour after three wrong pairing codes — Settings → Remote`);
  invoke("get_remote_info").then(renderRemoteInfo, () => {});
}).catch(() => {});
$("set-remote-max-devices").addEventListener("change", () => {
  const n = Math.round(Number($("set-remote-max-devices").value));
  if (Number.isFinite(n) && n >= 1 && n <= 50) setRemote({ maxDevices: n });
  else renderRemoteInfo(remoteInfo);
});
$("set-remote-actions").addEventListener("change", async () => {
  const on = $("set-remote-actions").checked;
  if (
    on &&
    !(await uiConfirm(
      "Allow actions from paired devices? A paired device can then start sessions in your folders, send them prompts and answer their permission prompts — agents that run commands as you. Unlink a device as soon as you lose it.",
      "Allow actions"
    ))
  ) {
    $("set-remote-actions").checked = false;
    return;
  }
  setRemote({ actions: on });
});
$("set-remote-control").addEventListener("change", async () => {
  const on = $("set-remote-control").checked;
  if (
    on &&
    !(await uiConfirm(
      "Let paired devices type into sessions? Any device's token can then type commands into your sessions, including shells. Unlink a device as soon as you lose it.",
      "Allow typing"
    ))
  ) {
    $("set-remote-control").checked = false;
    return;
  }
  setRemote({ control: on });
});

/// The paired devices: one row each, with rename and unlink. A token never
/// reaches this page — the rows carry names and dates only.
function renderRemoteDevices(devices) {
  const box = $("remote-devices");
  box.textContent = "";
  if (!devices.length) {
    const p = document.createElement("p");
    p.className = "settings-note";
    p.textContent = "No device is paired.";
    box.appendChild(p);
  }
  for (const d of devices) {
    const row = document.createElement("div");
    row.className = "remote-device";
    const meta = document.createElement("div");
    meta.className = "remote-device-meta";
    const name = document.createElement("span");
    name.className = "remote-device-name";
    name.textContent = d.name;
    const sub = document.createElement("span");
    sub.className = "remote-device-sub";
    sub.textContent = [
      d.kind,
      d.createdAt ? `paired ${wfAgo(d.createdAt)}` : "",
      d.lastSeenAt ? `last seen ${wfAgo(d.lastSeenAt)}` : "never seen",
    ]
      .filter(Boolean)
      .join(" · ");
    meta.append(name, sub);
    const rename = document.createElement("button");
    rename.textContent = "Rename";
    rename.onclick = async () => {
      const next = await uiPrompt(`Rename “${d.name}”`, d.name);
      if (!next || !next.trim()) return;
      try {
        renderRemoteInfo(await invoke("rename_remote_device", { id: d.id, name: next }));
      } catch (e) {
        uiAlert(`Remote: ${e}`);
      }
    };
    const unlink = document.createElement("button");
    unlink.className = "remote-unlink";
    unlink.textContent = "Unlink";
    unlink.title = "Lock this device out at once; the others keep working";
    unlink.onclick = async () => {
      if (!(await uiConfirm(`Unlink “${d.name}”? It is locked out at once and has to pair again.`, "Unlink"))) return;
      try {
        renderRemoteInfo(await invoke("unlink_remote_device", { id: d.id }));
      } catch (e) {
        uiAlert(`Remote: ${e}`);
      }
    };
    row.append(meta, rename, unlink);
    box.appendChild(row);
  }
}

/// Callers that typed wrong pairing codes: blocked for an hour after three,
/// or for good once banned here. Unlock lifts either.
function renderRemoteBlocked(rows) {
  const box = $("remote-blocked");
  box.textContent = "";
  if (!rows.length) {
    const p = document.createElement("p");
    p.className = "settings-note";
    p.textContent = "No wrong codes recently.";
    box.appendChild(p);
    return;
  }
  const now = Date.now();
  for (const r of rows) {
    const row = document.createElement("div");
    row.className = "remote-device";
    const meta = document.createElement("div");
    meta.className = "remote-device-meta";
    const name = document.createElement("span");
    name.className = "remote-device-name";
    const blocked = r.banned || r.blockedUntil > now;
    name.textContent = `${r.kind || "Unknown device"} — ${
      r.banned
        ? "blocked for good"
        : blocked
          ? `blocked for ${Math.max(1, Math.ceil((r.blockedUntil - now) / 60000))} min`
          : `${r.failures} wrong code${r.failures === 1 ? "" : "s"}`
    }`;
    const sub = document.createElement("span");
    sub.className = "remote-device-sub";
    sub.textContent = [r.ip, r.mac ? `MAC ${r.mac}` : "", r.lastFailureAt ? `last try ${wfAgo(r.lastFailureAt)}` : ""]
      .filter(Boolean)
      .join(" · ");
    meta.append(name, sub);
    row.append(meta);
    const act = (label, cmd, title, cls = "") => {
      const b = document.createElement("button");
      b.textContent = label;
      b.title = title;
      if (cls) b.className = cls;
      b.onclick = async () => {
        try {
          renderRemoteInfo(await invoke(cmd, { id: r.id }));
        } catch (e) {
          uiAlert(`Remote: ${e}`);
        }
      };
      row.append(b);
    };
    act(blocked ? "Unlock" : "Forget", "unlock_remote_caller", "Let it try a code again — its count starts over");
    if (!r.banned)
      act("Block for good", "ban_remote_caller", "Refuse every pairing from it until you unlock it here", "remote-unlink");
    box.appendChild(row);
  }
}

/// Pairing like a TV: this Mac shows a 6-digit code for two minutes and the
/// device types it. The QR code and address carry no secret. While the
/// window is open the panel watches the device list to say who paired.
let remotePairing = null; // { url, expiresAt, known: Set<id>, timer }
function closePairingPanel() {
  if (remotePairing) clearInterval(remotePairing.timer);
  remotePairing = null;
  $("remote-code").textContent = "";
  $("remote-qr").innerHTML = "";
  $("remote-pairing").hidden = true;
}
async function watchPairing() {
  const p = remotePairing;
  if (!p) return;
  let info;
  try {
    info = await invoke("get_remote_info");
  } catch (_) {
    return;
  }
  if (remotePairing !== p) return;
  renderRemoteInfo(info);
  const fresh = (info.devices || []).find((d) => !p.known.has(d.id));
  const state = $("remote-pairing-state");
  if (fresh) {
    clearInterval(p.timer);
    $("remote-code").textContent = "✓";
    state.textContent = `Paired with ${fresh.name}.`;
    flashToast(`Paired with ${fresh.name}`);
    setTimeout(() => remotePairing === p && closePairingPanel(), 2500);
    return;
  }
  if (!info.pairing) {
    clearInterval(p.timer);
    $("remote-code").textContent = "—";
    state.textContent = "Pairing closed: the code expired or was typed wrong too often. Pair a new device to get a new code.";
    return;
  }
  const secs = Math.max(0, Math.round((info.pairing.expiresAt - Date.now()) / 1000));
  state.textContent = `Valid for ${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")} · ${info.pairing.attemptsLeft} tries left`;
}
$("remote-pair").onclick = async () => {
  try {
    const p = await invoke("open_remote_pairing");
    closePairingPanel();
    renderRemoteInfo(p.info);
    remotePairing = { url: p.url, known: new Set((p.info.devices || []).map((d) => d.id)), timer: null };
    $("remote-code").textContent = showCode(p.code);
    $("remote-qr").innerHTML = p.qr || ""; // an SVG the backend drew from the page's address
    $("remote-pairing-url").textContent = p.url;
    const open = reachOf(p.url) === "network";
    $("remote-pairing-warn").hidden = !open || /^https:/i.test(p.url);
    $("remote-pairing-public").hidden = !open || !/^https:/i.test(p.url);
    $("remote-pairing").hidden = false;
    remotePairing.timer = setInterval(watchPairing, 1000);
    watchPairing();
  } catch (e) {
    uiAlert(`Remote: ${e}`);
  }
};
$("remote-copy-link").onclick = () => {
  if (!remotePairing) return;
  copyText(remotePairing.url);
  flashToast("Address copied — it carries no secret; pairing needs the code");
};
$("remote-pairing-done").onclick = async () => {
  closePairingPanel();
  try {
    renderRemoteInfo(await invoke("close_remote_pairing"));
  } catch (_) {}
};
$("remote-unlink-all").onclick = async () => {
  if (!(await uiConfirm("Unlink every paired device? Each one has to pair again.", "Unlink all"))) return;
  try {
    renderRemoteInfo(await invoke("unlink_all_remote_devices"));
  } catch (e) {
    uiAlert(`Remote: ${e}`);
  }
};

/// PR stacking lives in config.toml (shared with the TUI); items override it.
$("set-wf-pr-stacking").addEventListener("change", async () => {
  const el = $("set-wf-pr-stacking");
  try {
    el.value = (await invoke("set_workflow_pr_stacking", { enabled: el.value === "on" })) ? "on" : "off";
  } catch (e) {
    uiAlert(`PR stacking: ${e}`);
    try {
      el.value = (await invoke("get_workflow_pr_stacking")) ? "on" : "off";
    } catch (_) {}
  }
  await refreshWorkflows();
});

/// Share/notify webhooks live in config.toml (shared with the TUI). Each
/// field patches its own key; the backend validates the URL / enum and echoes
/// the effective values back. Nothing is ever posted without an explicit
/// share action or the notify opt-in below.
/// What an empty share setting shows: the select defaults, else blank.
const SHARE_SETTING_DEFAULTS = {
  notifyWebhook: "off",
  primaryTracker: "jira",
  jiraTransport: "agent",
  linearTransport: "agent",
  chatTransport: "agent",
};
function bindShareWebhookSetting(id, sendKey, readKey) {
  $(id).addEventListener("change", async () => {
    const el = $(id);
    try {
      const s = await invoke("set_workflow_share_settings", { [sendKey]: el.value });
      el.value = s[readKey] || SHARE_SETTING_DEFAULTS[readKey] || "";
    } catch (e) {
      uiAlert(`Webhook setting: ${e}`);
      try {
        const s = await invoke("get_workflow_share_settings");
        el.value = s[readKey] || SHARE_SETTING_DEFAULTS[readKey] || "";
      } catch (_) {}
    }
  });
}
bindShareWebhookSetting("set-wf-slack-webhook", "slackWebhook", "slackWebhook");
bindShareWebhookSetting("set-wf-discord-webhook", "discordWebhook", "discordWebhook");
bindShareWebhookSetting("set-wf-notify-webhook", "notifyWebhook", "notifyWebhook");
bindShareWebhookSetting("set-wf-jira-url", "jiraSite", "jiraSite");
bindShareWebhookSetting("set-trk-primary", "primaryTracker", "primaryTracker");
bindShareWebhookSetting("set-trk-jira-prefixes", "jiraPrefixes", "jiraPrefixes");
bindShareWebhookSetting("set-trk-linear-workspace", "linearWorkspace", "linearWorkspace");
bindShareWebhookSetting("set-trk-linear-prefixes", "linearPrefixes", "linearPrefixes");
bindShareWebhookSetting("set-trk-linear-skill", "linearSkill", "linearSkill");
bindShareWebhookSetting("set-trk-linear-transport", "linearTransport", "linearTransport");
// Write-only like the Jira token below.
$("set-trk-linear-key").addEventListener("change", async () => {
  const el = $("set-trk-linear-key");
  try {
    const s = await invoke("set_workflow_share_settings", { linearApiKey: el.value });
    el.value = "";
    el.placeholder = s.linearKeySet ? "•••••• (stored)" : "lin_api_…";
  } catch (e) {
    uiAlert(`Linear API key: ${e}`);
  }
});
bindShareWebhookSetting("set-wf-jira-email", "jiraEmail", "jiraEmail");
// The token is write-only: the backend never sends it back, so the field
// clears on save and the placeholder carries the only state worth showing.
$("set-wf-jira-token").addEventListener("change", async () => {
  const el = $("set-wf-jira-token");
  try {
    const s = await invoke("set_workflow_share_settings", { jiraApiToken: el.value });
    el.value = "";
    el.placeholder = s.jiraTokenSet ? "•••••• (stored)" : "API token";
  } catch (e) {
    uiAlert(`Jira token: ${e}`);
  }
});
// Skill names go through the same patch command, but a skill name is not a
// URL, so the backend's URL validator must not see it.
bindShareWebhookSetting("set-wf-jira-skill", "jiraSkill", "jiraSkill");
bindShareWebhookSetting("set-wf-chat-skill", "chatSkill", "chatSkill");
bindShareWebhookSetting("set-wf-jira-transport", "jiraTransport", "jiraTransport");
bindShareWebhookSetting("set-wf-chat-transport", "chatTransport", "chatTransport");

/// Dim the rows the current transports don't use.
///
/// The complaint this group earned was that it was unreadable: a Jira token
/// and a Jira skill sat side by side with nothing saying that only one of them
/// was in play. Rows carry `data-transport="<family>:<value>"` and go inert
/// when their family is set to the other value — still visible (so switching
/// back is discoverable) but visibly not participating.
function syncShareTransportRows() {
  const chosen = {
    jira: $("set-wf-jira-transport").value || "agent",
    linear: $("set-trk-linear-transport").value || "agent",
    chat: $("set-wf-chat-transport").value || "agent",
  };
  for (const row of document.querySelectorAll("[data-transport]")) {
    const [family, value] = row.dataset.transport.split(":");
    row.classList.toggle("setting-inactive", chosen[family] !== value);
  }
}
$("set-wf-jira-transport").addEventListener("change", syncShareTransportRows);
$("set-wf-chat-transport").addEventListener("change", syncShareTransportRows);
$("set-trk-linear-transport").addEventListener("change", syncShareTransportRows);

/// Startup policy for changed skills: ask (popup) or one of the silent modes.
$("set-skills-update").addEventListener("change", async () => {
  const el = $("set-skills-update");
  try {
    el.value = await invoke("set_skills_update_mode", { mode: el.value });
  } catch (e) {
    uiAlert(`Skill updates: ${e}`);
    try {
      el.value = await invoke("get_skills_update_mode");
    } catch (_) {}
  }
});

/// Native pickers for every path setting — a folder picker for the directory
/// rows, a file picker for the ones naming an executable. Each fills the field
/// and then fires the same `change` handler typing would, so config-backed rows
/// still persist and validate exactly as before.
const PATH_SETTINGS = [
  { id: "default-cwd", kind: "dir", title: "Choose the default working directory" },
  { id: "set-scratch-dir", kind: "dir", title: "Choose the scratch directory" },
  { id: "set-workflows-dir", kind: "dir", title: "Choose the workflows directory" },
  // A binary has no extension to filter on, so this is an unfiltered file pick.
  { id: "set-claude-bin", kind: "file", title: "Choose the claude executable" },
  { id: "set-omp-bin", kind: "file", title: "Choose the omp executable" },
  { id: "set-remote-ngrok-path", kind: "file", title: "Choose the ngrok executable" },
  { id: "set-hermes-bin", kind: "file", title: "Choose the hermes executable" },
];
for (const { id, kind, title } of PATH_SETTINGS) {
  const btn = $(`${id}-browse`);
  if (!btn) continue;
  btn.innerHTML = svgIcon(kind === "file" ? "file" : "folder", 14);
  btn.onclick = async (e) => {
    e.preventDefault(); // inside the row's <label> — don't re-trigger the input
    e.stopPropagation();
    const picked =
      kind === "file"
        ? await pickFile($(id).value, title)
        : await pickDirectory($(id).value, title);
    if (!picked) return;
    $(id).value = picked;
    $(id).dispatchEvent(new Event("change"));
  };
}

$("settings-filter").addEventListener("input", () => filterSettings($("settings-filter").value));

$("tour-guide-btn").onclick = () => startGuiTour();
// The item tour walks a tab that is open: the focused one, else any.
$("tour-item-btn").onclick = () => {
  const focused = state.activeTab && state.activeTab.startsWith("view:workflow:") ? state.open.get(state.activeTab) : null;
  const entry = focused || [...state.open].find(([k]) => k.startsWith("view:workflow:"))?.[1];
  if (!entry) {
    flashToast("Open a workflow item first — the tour walks through its tab");
    return;
  }
  closeSettings();
  setTimeout(() => startItemTour(entry.el), 0);
};

// ── TUI launcher (sidebar header) ───────────────────────────────
// Gold when a clash TUI process is running somewhere, grey when not.
// Click opens a picker of terminals detected on the OS (plus Auto);
// the choice is remembered as the menu's "last used" marker.

let detectedTerminals = []; // populated at boot from list_terminals

async function refreshTuiIndicator() {
  try {
    const on = await invoke("tui_running");
    $("tui-btn").classList.toggle("on", !!on);
    const tip = on
      ? "clash TUI is running — click to open another"
      : "Launch the clash TUI in a terminal";
    $("tui-btn").title = tip;
    $("tui-btn").dataset.tip = tip;
  } catch (e) {
    void e;
  }
}

async function launchTui(terminalId) {
  state.settings.tuiTerminal = terminalId;
  saveWorkspaces();
  try {
    await invoke("launch_tui", { terminal: terminalId || null });
  } catch (e) {
    uiAlert(`Launch TUI failed: ${e}`);
  }
  setTimeout(refreshTuiIndicator, 1500);
}

$("tui-btn").onclick = (ev) => {
  ev.stopPropagation(); // the same click would bubble to hideContextMenu
  const r = $("tui-btn").getBoundingClientRect();
  const last = state.settings.tuiTerminal || "";
  showContextMenu(r.left, r.bottom + 4, [
    {
      label: "Auto — split pane or default terminal",
      icon: "columns",
      hint: last === "" ? "last used" : "",
      action: () => launchTui(""),
    },
    ...(detectedTerminals.length ? [null] : []),
    ...detectedTerminals.map((t) => ({
      label: t.name,
      icon: "terminal",
      hint: last === t.id ? "last used" : "",
      action: () => launchTui(t.id),
    })),
  ]);
};

// ── In-app shell terminals (topbar) ─────────────────────────────
// Full terminals inside the GUI: a daemon PTY running a login shell,
// rendered like any session pane. The picker lists the machine's shells
// (/etc/shells + $SHELL); the last choice is remembered.

let detectedShells = []; // populated at boot from list_shells

async function openShellTerminal(shell) {
  state.settings.termShell = shell;
  saveWorkspaces();
  // Open where you're working: focused session's project, then the
  // configured default directory, then home (backend fallback).
  const cur = state.sessions.find((x) => x.id === state.activeTab);
  const cwd =
    (cur && (cur.cwd || cur.project_path)) || state.settings.defaultCwd || null;
  const home = ws();
  try {
    const sid = await invoke("create_terminal", {
      shell: shell || null,
      cwd,
      cols: 120,
      rows: 40,
    });
    const base = (shell || detectedShells[0] || "shell").split("/").pop();
    await openSession(sid, `$ ${base}`, { home });
  } catch (e) {
    uiAlert(`New terminal failed: ${e}`);
  }
}

/// Unified new-tab menu: a terminal (per detected shell), a browser tab,
/// or a Claude session — everything a pane can hold, in one place.
function showNewTabMenu(x, y) {
  const last = state.settings.termShell || "";
  showContextMenu(x, y, [
    ...detectedShells.map((sh) => ({
      label: sh,
      icon: "terminal",
      hint: last === sh ? "last used" : "",
      action: () => openShellTerminal(sh),
    })),
    ...(detectedShells.length
      ? []
      : [{ label: "Default shell", icon: "terminal", action: () => openShellTerminal("") }]),
    null,
    {
      label: "New browser tab",
      icon: "external-link",
      hint: "⌘⇧B",
      action: () => openBrowserTab(null, "split"),
    },
    null,
    {
      label: "New session…",
      icon: "plus",
      hint: "⌘T",
      action: showNewSessionModal,
    },
  ]);
}

$("new-term-btn").onclick = (ev) => {
  ev.stopPropagation(); // the same click would bubble to hideContextMenu
  const r = $("new-term-btn").getBoundingClientRect();
  showNewTabMenu(r.left, r.bottom + 4);
};

// ── Icon button hover labels ────────────────────────────────────
// Instant tooltip for .icon-btn, replacing the native title tooltip
// (slow and unreliable in WKWebView). Delegated so dynamically created
// buttons (kill-all, browser new-tab) are covered. The label is moved
// from title to data-tip on first hover to suppress the native one.

const iconTip = document.createElement("div");
iconTip.id = "icon-tip";

document.addEventListener("mouseover", (e) => {
  const btn = e.target.closest?.(".icon-btn");
  if (!btn) return;
  if (btn.title) {
    btn.dataset.tip = btn.title;
    btn.removeAttribute("title");
  }
  const tip = btn.dataset.tip;
  if (!tip) return;
  iconTip.textContent = tip;
  document.body.appendChild(iconTip);
  const b = btn.getBoundingClientRect();
  const t = iconTip.getBoundingClientRect();
  let left = Math.min(Math.max(4, b.left + b.width / 2 - t.width / 2), window.innerWidth - t.width - 4);
  let top = b.bottom + 6;
  // Flip above when the label would fall off-screen or over an embedded
  // browser webview (native child webviews cover in-app DOM).
  let overlapsSlot = false;
  for (const s of document.querySelectorAll(".browser-pane .b-slot")) {
    const sr = s.getBoundingClientRect();
    if (sr.width <= 0 || sr.height <= 0) continue;
    if (top + t.height > sr.top && top < sr.bottom && left + t.width > sr.left && left < sr.right) {
      overlapsSlot = true;
      break;
    }
  }
  if (top + t.height > window.innerHeight - 4 || overlapsSlot) top = b.top - t.height - 6;
  iconTip.style.left = `${left}px`;
  iconTip.style.top = `${top}px`;
});

document.addEventListener("mouseout", (e) => {
  if (e.target.closest?.(".icon-btn")) iconTip.remove();
});
// Buttons often re-render the DOM under the cursor, which can swallow
// the mouseout — drop the label on any click.
document.addEventListener("click", () => iconTip.remove(), true);

// ── Guided tour ─────────────────────────────────────────────────
// The GUI twin of the TUI's tour widget: a scrim, a spotlight ring on one
// area at a time, and a tooltip placed by the pure `tourPlacement` (tour.js).
// Runs once on first launch (persisted top-level in gui-state.json) and any
// time from Settings → clash → "Show the tour".

/// The window tour (tour.js windowTourSteps): anchors are element ids, revealed
/// under the current layout first (`tourAnchorFor`).
function startGuiTour() {
  // The tour switches views and slides panels out to point at things; it
  // leaves the sidebar the way it found it.
  const layoutBefore = {
    view: sidebarView,
    stack: stackViews,
    panelOut,
    collapsed: $("sidebar").classList.contains("collapsed"),
  };
  // The steps' text follows the layout: chips or rail buttons, docked panels
  // or drawers (tour.js windowTourSteps).
  return runTour(windowTourSteps(currentLayout().stacking ? "railstack" : currentLayout().id), {
    exists: (step) => !!document.getElementById(step.target),
    resolve: (step) => {
      const a = tourAnchorFor(step.target);
      return { find: () => document.getElementById(a.id), revealed: a.revealed };
    },
    onEnd: () => {
      sidebarView = layoutBefore.view;
      stackViews = layoutBefore.stack;
      panelOut = layoutBefore.panelOut;
      setSidebarCollapsed(layoutBefore.collapsed);
      if (railSettingsOpen) toggleRailSettings(false);
      applySidebarLayout();
      // Completed or skipped, the tour has been seen — never auto-runs again.
      tourSeen = true;
    },
  });
}

/// The tour of one workflow item's tab (tour.js ITEM_TOUR_STEPS) in the view
/// it is showing. Anchors are found inside that tab: several items can be
/// open at once. Runs once on its own (the first item opened), and on the
/// **?** in the item header or Settings → General.
function startItemTour(root) {
  const view = root.classList.contains("wf-bench-view") ? "workbench" : "tabs";
  return runTour(itemTourSteps(view), {
    exists: (step) => !!root.querySelector(step.selector),
    resolve: (step) => ({ find: () => root.querySelector(step.selector), revealed: false }),
    onEnd: () => {
      itemTourSeen = true;
    },
  });
}

/// The spotlight overlay both tours share. `exists(step)` keeps the steps
/// whose anchor is there now; `resolve(step)` reveals it if it must
/// (`revealed`: measure next frame) and says how to `find` it; `onEnd` runs
/// once when the tour is completed or skipped. Returns whether it started —
/// one tour at a time.
function runTour(allSteps, { exists, resolve, onEnd }) {
  if (document.querySelector(".tour-backdrop")) return false; // one at a time
  // Steps whose anchor exists right now; a hidden/removed element would ring
  // nothing.
  const steps = allSteps.filter(exists);
  if (!steps.length) return false;

  const backdrop = document.createElement("div");
  backdrop.className = "tour-backdrop";
  backdrop.tabIndex = -1; // focusable, so Esc/arrows land here
  const ring = document.createElement("div");
  ring.className = "tour-ring";
  const tip = document.createElement("div");
  tip.className = "tour-tip";
  backdrop.append(ring, tip);

  let i = 0;
  let placeSeq = 0;
  const done = () => {
    window.removeEventListener("resize", show);
    document.removeEventListener("keydown", onKey, true);
    backdrop.remove();
    onEnd();
    saveWorkspaces();
    if (typeof fitAll === "function") fitAll();
  };
  const move = (delta) => {
    i = Math.min(Math.max(i + delta, 0), steps.length - 1);
    show();
  };
  const onKey = (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      done();
    } else if (e.key === "ArrowRight" || e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      e.stopPropagation();
      if (i === steps.length - 1) done();
      else move(1);
    } else if (e.key === "ArrowLeft") {
      e.preventDefault();
      e.stopPropagation();
      move(-1);
    }
  };

  const show = () => {
    const step = steps[i];
    const anchor = resolve(step);
    // When the layout had to change what is on screen, measure next frame —
    // unless a newer step has been shown meanwhile (Next pressed within a
    // frame), whose ring must not be overwritten by this stale one.
    const token = ++placeSeq;
    if (anchor.revealed) requestAnimationFrame(() => token === placeSeq && place(step, anchor.find));
    else place(step, anchor.find);
  };
  const place = (step, find) => {
    const target = find();
    if (!target) {
      if (i < steps.length - 1) move(1);
      else done();
      return;
    }
    const r = target.getBoundingClientRect();
    const pad = 6;
    ring.style.left = `${r.left - pad}px`;
    ring.style.top = `${r.top - pad}px`;
    ring.style.width = `${r.width + pad * 2}px`;
    ring.style.height = `${r.height + pad * 2}px`;

    tip.innerHTML =
      `<div class="tour-tip-title">${escapeHtml(step.title)}</div>` +
      `<div class="tour-tip-body">${escapeHtml(step.body)}</div>`;
    const nav = document.createElement("div");
    nav.className = "tour-tip-nav";
    const count = document.createElement("span");
    count.className = "dim";
    count.textContent = `${i + 1} / ${steps.length}`;
    nav.appendChild(count);
    const spacer = document.createElement("span");
    spacer.className = "spacer";
    nav.appendChild(spacer);
    const skip = document.createElement("button");
    skip.textContent = "Skip tour";
    skip.onclick = done;
    nav.appendChild(skip);
    if (i > 0) {
      const back = document.createElement("button");
      back.textContent = "← Back";
      back.onclick = () => move(-1);
      nav.appendChild(back);
    }
    const next = document.createElement("button");
    next.className = "primary";
    next.textContent = i === steps.length - 1 ? "Done" : "Next →";
    next.onclick = () => (i === steps.length - 1 ? done() : move(1));
    nav.appendChild(next);
    tip.appendChild(nav);

    // Place after the tooltip has a size: measure, then run the pure math.
    tip.style.visibility = "hidden";
    requestAnimationFrame(() => {
      const placed = tourPlacement(
        { left: r.left, top: r.top, width: r.width, height: r.height },
        { width: tip.offsetWidth, height: tip.offsetHeight },
        { width: window.innerWidth, height: window.innerHeight },
        "right"
      );
      tip.style.left = `${placed.left}px`;
      tip.style.top = `${placed.top}px`;
      tip.style.visibility = "visible";
      next.focus();
    });
  };

  // Native browser webviews paint over all DOM — same rule as every dialog.
  if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
  document.body.appendChild(backdrop);
  // Click on the scrim advances (the tooltip's own buttons stop propagation
  // by being children of `tip`); Esc / Skip end it.
  wireBackdropDismiss(
    backdrop,
    () => (i === steps.length - 1 ? done() : move(1)),
    (t) => t === backdrop || t === ring
  );
  document.addEventListener("keydown", onKey, true);
  window.addEventListener("resize", show);
  show();
  return true;
}

// ── Boot ────────────────────────────────────────────────────────

/// (Re)start the session-list poll at the configured cadence. One handle, so
/// changing the interval in Settings never leaves two timers running.
let sessionPoll = null;
function restartSessionPoll() {
  clearInterval(sessionPoll);
  sessionPoll = setInterval(refreshSessions, state.settings.refreshSecs * 1000);
}

(async () => {
  applyStaticIcons(); // before first paint — never show the unicode fallbacks
  initFilesPanel();
  await loadWorkspaces(); // disk-backed — must complete before first render
  // Settings come from the backend (config.toml + the schema-validated
  // GUI-local half), so this must land before anything reads state.settings.
  await loadSettings();
  listenForConfigReload();
  // Theme and mono font before the first render, so the window never flashes
  // the default palette on the way to the chosen one.
  applyTheme(state.settings.theme);
  applyMonoFont();
  restoreBrowserTabs(); // entries only — webviews materialize on first visibility
  $("default-cwd").value = state.settings.defaultCwd;
  syncSettingsUi();
  loadScratchDir();
  invoke("get_claude_bin")
    .then((b) => ($("set-claude-bin").value = b))
    .catch(() => {});
  invoke("get_agent_settings").then(syncAgentSettingsUi).catch(() => {});
  invoke("get_workflow_pr_skill")
    .then((s) => ($("set-wf-pr-skill").value = s))
    .catch(() => {});
  invoke("get_workflow_workspace")
    .then((s) => ($("set-wf-workspace").value = s))
    .catch(() => {});
  invoke("get_update_check")
    .then((on) => ($("set-update-check").checked = !!on))
    .catch(() => {});
  invoke("get_workflow_forge")
    .then((f) => ($("set-wf-forge").value = f || "auto"))
    .catch(() => {});
  invoke("get_remote_info")
    .then(renderRemoteInfo)
    .catch(() => {});
  invoke("get_workflow_pr_stacking")
    .then((on) => ($("set-wf-pr-stacking").value = on ? "on" : "off"))
    .catch(() => {});
  invoke("get_skills_update_mode")
    // `untouched` predates the split and now says exactly what `keep` says:
    // untouched skills are refreshed without asking either way.
    .then((m) => ($("set-skills-update").value = m === "untouched" ? "keep" : m || "ask"))
    .catch(() => {});
  invoke("get_workflow_share_settings")
    .then((s) => {
      $("set-wf-slack-webhook").value = s.slackWebhook || "";
      $("set-wf-discord-webhook").value = s.discordWebhook || "";
      $("set-wf-notify-webhook").value = s.notifyWebhook || "off";
      $("set-wf-jira-url").value = s.jiraSite || "";
      $("set-trk-primary").value = s.primaryTracker || "jira";
      $("set-trk-jira-prefixes").value = s.jiraPrefixes || "";
      $("set-trk-linear-workspace").value = s.linearWorkspace || "";
      $("set-trk-linear-prefixes").value = s.linearPrefixes || "";
      $("set-trk-linear-skill").value = s.linearSkill || "";
      $("set-trk-linear-transport").value = s.linearTransport || "agent";
      $("set-trk-linear-key").value = "";
      $("set-trk-linear-key").placeholder = s.linearKeySet ? "•••••• (stored)" : "lin_api_…";
      $("set-wf-jira-email").value = s.jiraEmail || "";
      $("set-wf-jira-skill").value = s.jiraSkill || "";
      $("set-wf-chat-skill").value = s.chatSkill || "";
      $("set-wf-jira-transport").value = s.jiraTransport || "agent";
      $("set-wf-chat-transport").value = s.chatTransport || "agent";
      syncShareTransportRows();
      // The token itself never comes back — only whether one is stored. Show
      // a placeholder for "set" rather than echoing a secret into the webview.
      $("set-wf-jira-token").value = "";
      $("set-wf-jira-token").placeholder = s.jiraTokenSet ? "•••••• (stored)" : "API token";
    })
    .catch(() => {});
  // Everything clash itself wrote (missing skills, untouched ones a new
  // release changed, retired dirs) was already synced by the backend — no
  // question there, nothing of the user's is at stake. What can reach here is
  // the real diff: skills edited by hand that an update would overwrite. Ask
  // (default), or apply the Settings policy silently.
  (async () => {
    try {
      const plan = await invoke("get_skills_plan");
      if (!plan || !plan.needsDecision) return;
      const apply = async (mode) => {
        const r = await invoke("apply_skills_decision", { mode });
        const bits = [];
        if (r.updated.length) bits.push(`updated: ${r.updated.join(", ")}`);
        if (r.locallyEdited.length)
          bits.push(`local edits overwritten: ${r.locallyEdited.join(", ")}`);
        if (r.kept.length) bits.push(`kept as-is: ${r.kept.join(", ")}`);
        if (r.removed.length) bits.push(`retired: ${r.removed.join(", ")}`);
        flashToast(`Skills — ${bits.join(" · ") || "nothing to change"}`);
        dlog(`skills decision applied: ${JSON.stringify(r)}`);
      };
      const policy = await invoke("get_skills_update_mode").catch(() => "ask");
      if (policy && policy !== "ask") {
        await apply(policy);
        return;
      }
      const parts = [];
      if (plan.locallyEdited.length)
        parts.push(`your edits: ${plan.locallyEdited.join(", ")}`);
      if (plan.retiredEdited.length)
        parts.push(`retired but edited: ${plan.retiredEdited.join(", ")}`);
      const how = await uiChoice({
        message: `clash v${plan.version} ships agent skills you have edited by hand — overwrite your edits?`,
        detail:
          parts.join(" · ") +
          ". Skills you never touched are already up to date. Choosing here settles it until the next upgrade; automate it in Settings → Workflows → Skill updates.",
        choices: [
          // Keeping is focused: the only reason this popup exists is that the
          // other answer destroys something.
          { label: "Keep my edits", value: "keep", primary: true },
          { label: "Overwrite with the new skills", value: "all" },
        ],
      });
      // Esc = decide later: asked again next launch.
      if (how) await apply(how);
    } catch (e) {
      dlog(`skills plan failed: ${e}`);
    }
  })();
  if (!state.settings.notifications) {
    invoke("set_notifications_enabled", { enabled: false }).catch(console.error);
  }
  state.homeDir = await invoke("get_home_dir").catch(() => "");
  if (state.homeDir) $("default-cwd").placeholder = state.homeDir;
  renderAll();
  await restoreSidebarState();
  await applySidebarLayout();
  setVersionLabel();
  refreshTuiIndicator();
  setInterval(refreshTuiIndicator, 5000);
  // Detection resolves after the first syncSettingsUi, so refill the selects
  // that are built from it once the lists land.
  invoke("list_terminals")
    .then((t) => {
      detectedTerminals = t;
      syncPickerSelects();
    })
    .catch(() => {});
  invoke("list_shells")
    .then((s) => {
      detectedShells = s;
      syncPickerSelects();
    })
    .catch(() => {});
  await refreshSessions();
  await restoreWorkspaceSessions();
  restartSessionPoll();
  // Check runs resume at boot whether or not the Workflows section is open:
  // the list refresh is what drives them (wfScheduleRunDrives).
  await refreshWorkflows();
  syncKeepersView();
  syncInsights();
  // First launch only: walk the window once the layout has settled. Skipping
  // or finishing persists the flag; Settings → clash → "Show the tour" reruns.
  if (!tourSeen) setTimeout(startGuiTour, 800);
  // One line in clash.log per launch saying the webview got all the way through
  // boot. Without it, a frontend that dies early is indistinguishable from a
  // backend problem: WKWebView has no visible console, so the only symptom is a
  // blank or half-drawn window and a log that looks perfectly healthy.
  dlog(
    `frontend booted: ${state.workspaces.length} workspace(s), ` +
      `${state.sessions.length} session(s), theme ${state.settings.theme} ` +
      `(bg ${getComputedStyle(document.documentElement).getPropertyValue("--bg").trim()}), ` +
      `font "${state.settings.fontFamily}" ${state.settings.fontSize}px, ` +
      `refresh ${state.settings.refreshSecs}s`
  );
  // Out of the way of boot: the check spawns curl and may wait on the network.
  setTimeout(checkForUpdate, 8000);
  setInterval(checkForUpdate, UPDATE_RECHECK_MS);
})();
