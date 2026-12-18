// clash GUI frontend — sidebar + split terminal panes.
// No build step: plain JS against the Tauri global API (withGlobalTauri).

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const state = {
  sessions: [],
  query: "",
  open: new Map(), // session id -> { term, fitAddon, el, name }
  // Workspaces: each owns its pane layout AND its sessions —
  // the sidebar is scoped to the active workspace's sessions.
  workspaces: [{ name: "main", panes: [null], focused: 0, zoomed: false, sessions: [] }],
  activeWs: 0,
  activeTab: null, // session id highlighted in the tab bar
  detailsFor: null, // session id shown in the details panel, or null
  keepersOpen: false,
  teamsOpen: false,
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
  strayStreak: new Map(), // workflow session id -> consecutive refreshes owned by no workspace
  // Persisted with workspaces in gui-state.json. optionMeta: ⌥ sends
  // Esc (Meta) in terminals; off = ⌥ always composes characters.
  settings: {
    theme: "clash-dark", // key into THEMES — drives the chrome and the terminals
    themeFollow: false, // follow the system's light/dark with themeDark / themeLight instead
    themeDark: "clash-dark",
    themeLight: "clash-light",
    layout: "classic", // a SidebarLayout id (layout.js) — how the sidebar is arranged
    railStack: false, // Rail's Stack option: the right sidebar stacks its views
    workflowView: "workbench", // a WfOutline item view (wf-outline.js) — how an item tab is laid out
    // The top bar's items (topbar.js TOPBAR_ITEMS); false hides one.
    tbNewTab: true,
    tbStashAll: true,
    tbPanes: true,
    tbFiles: true,
    tbDetails: true,
    tbUsage: true,
    tbResources: true,
    tbShortcuts: true,
    tbUsageFigure: "hour", // hour | pace | recent — the usage pill's figure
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
    backdropLive: true, // an animated theme's backdrop follows the agents (backdrop.js)
    browserSignins: "off", // off | auto — bring the default browser's sign-ins into clash's browser
    browserAgents: "ask", // off | ask | on — may agent sessions drive clash's browser (`clash browser`)
    browserEngine: "auto", // auto | chrome | clash — the browser `clash browser` drives
    browserChromeProfile: "yours", // yours | separate — which profile of your Chrome agents use
    notifications: true,
    titleAttention: true, // "clash (2!)" window title when sessions need input
    confirmKill: true, // confirm dialog before removing a session (never for stash)
    showExternal: true, // show sessions started outside clash that no workspace holds (EXTERNAL, UNASSIGNED)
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
// Feather-style stroke icons: the table (`ICONS`) and `svgIcon` are
// gui/dist/icons.js, shared with the phone page.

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
  // Only until its first sample: never wipe the RAM and CPU figures painted.
  if (!$("resources-btn").classList.contains("res-pulse")) $("resources-btn").innerHTML = svgIcon("activity", 13);
  $("tui-btn").textContent = "TUI";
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
  detail = null,
  placeholder = "",
  input = null,
  okLabel = "OK",
  cancelable = true,
  danger = false,
  multiline = false,
  browse = false,
  browseFilters = null,
  secret = false,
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
    if (detail !== null) {
      const d = document.createElement("p");
      d.className = "dialog-detail";
      d.textContent = detail;
      box.appendChild(d);
    }
    let field = null;
    if (input !== null) {
      // A pasted plan is many lines: same dialog, textarea instead of input,
      // and Enter types a newline (⌘/Ctrl+Enter submits — see keydown below).
      field = document.createElement(multiline ? "textarea" : "input");
      if (!multiline) field.type = secret ? "password" : "text";
      else field.rows = 14;
      if (secret) field.autocomplete = "off";
      field.value = input;
      field.placeholder = placeholder;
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
const confirmKillSession = (message, okLabel = "Remove") =>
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
      if (c.danger) b.className = "danger-primary";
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
