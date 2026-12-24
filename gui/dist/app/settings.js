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

/// Fill a theme picker from the theme table, in the groups of `themeGroups`,
/// with the themes `keep` accepts.
function fillThemeSelect(select, keep) {
  for (const g of themeGroups(THEMES)) {
    const ids = g.ids.filter(keep);
    if (!ids.length) continue;
    const og = document.createElement("optgroup");
    og.label = g.label;
    for (const id of ids) {
      const o = document.createElement("option");
      o.value = id;
      o.textContent = g.label === "Gradient" || g.label === "Animated" ? `${THEMES[id].label} ${THEMES[id].dark ? "◐" : "◑"}` : THEMES[id].label;
      og.appendChild(o);
    }
    select.appendChild(og);
  }
}

/// The dark and light pickers show only while the theme follows the system.
function syncThemeFollowRows() {
  for (const row of document.querySelectorAll(".theme-follow-row")) row.classList.toggle("hidden", !state.settings.themeFollow);
}

/// Repaint after a theme setting changed, and show the pickers what is in force.
function themeChanged() {
  syncThemeFollowRows();
  paintTheme();
  $("set-theme").value = currentTheme();
  syncQuickSettings();
}

/// Reflect persisted settings into the footer controls.
function syncSettingsUi() {
  const s = state.settings;
  syncTopbar();
  if ($("set-layout")) $("set-layout").value = SidebarLayout.layoutOf(s.layout).id;
  if ($("set-rail-stack")) $("set-rail-stack").checked = !!s.railStack;
  if ($("set-backdrop-live")) $("set-backdrop-live").checked = s.backdropLive !== false;
  syncRailStackRow();
  if ($("set-wf-item-view")) $("set-wf-item-view").value = WfOutline.itemViewOf(s.workflowView).id;
  syncLayoutNote();
  const theme = $("set-theme");
  if (theme) {
    if (!theme.options.length) fillThemeSelect(theme, () => true);
    // While following, it shows the theme on screen.
    theme.value = currentTheme();
  }
  if ($("set-theme-follow")) $("set-theme-follow").checked = !!s.themeFollow;
  const dark = $("set-theme-dark");
  const light = $("set-theme-light");
  if (dark && !dark.options.length) fillThemeSelect(dark, (id) => THEMES[id].dark);
  if (light && !light.options.length) fillThemeSelect(light, (id) => !THEMES[id].dark);
  if (dark) dark.value = themeFor({ ...s, themeFollow: true }, true);
  if (light) light.value = themeFor({ ...s, themeFollow: true }, false);
  syncThemeFollowRows();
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
  $("set-browser-signins").value = s.browserSignins || "off";
  $("set-browser-agents").value = s.browserAgents || "ask";
  syncBrowserPick();
  $("set-notify").checked = s.notifications;
  $("set-title-attention").checked = s.titleAttention;
  $("set-confirm-kill").checked = s.confirmKill;
  $("set-show-external").checked = s.showExternal;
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
// Every setting, in pages the nav groups by their `data-group`. Rows carry
// their config key (`data-key`): search matches it, and openSettings(key)
// opens the row's page and flashes the row. The matching, marking and deep
// link rules are the pure settings-search.js. The sidebar's quick settings
// (`data-mirror`) are thin proxies of a few of these controls: the modal's
// control stays the one its binding listens to, so nothing is wired twice.

let settingsTab = "general";
let settingsCurrent = -1; // the search result ↑/↓ points at
let settingsHits = null; // while searching: page id → its matching rows
const SETTINGS_ROW = ".settings-card .setting-row, .settings-card .setting-check";

function settingsTabs() {
  return [...document.querySelectorAll("#settings-pane .settings-tab")];
}
function settingsPages() {
  return settingsTabs().map((sec) => ({ id: sec.dataset.tab, label: sec.dataset.label, group: sec.dataset.group }));
}
/// Config key → the page whose row sets it.
function settingsKeyPages() {
  const out = {};
  for (const row of document.querySelectorAll("#settings-pane [data-key]")) out[row.dataset.key] = row.closest(".settings-tab").dataset.tab;
  return out;
}

/// Once: each page's head and search crumb, the key tag on every row, the
/// search field's icon, and the links between pages.
function initSettingsPages() {
  const pane = $("settings-pane");
  if (pane.dataset.built) return;
  pane.dataset.built = "1";
  $("settings-filter").insertAdjacentHTML("beforebegin", svgIcon("search", 13));
  for (const sec of settingsTabs()) {
    const page = { id: sec.dataset.tab, label: sec.dataset.label, group: sec.dataset.group };
    const head = document.createElement("header");
    head.className = "settings-page-head";
    head.appendChild(keeperEl("div", "settings-page-crumb", page.group));
    head.appendChild(keeperEl("h2", "", page.label));
    if (sec.dataset.about) head.appendChild(keeperEl("p", "", sec.dataset.about));
    const crumb = keeperEl("button", "settings-result-crumb");
    crumb.type = "button";
    crumb.title = `Open ${settingsCrumb(page)}`;
    crumb.innerHTML = `<span>${escapeHtml(page.group)} ›</span> ${escapeHtml(page.label)} ${svgIcon("chevron", 12)}`;
    crumb.onclick = () => showSettingsTab(page.id);
    sec.prepend(head, crumb);
  }
  for (const row of pane.querySelectorAll("[data-key]")) {
    const label = row.querySelector(".setting-label");
    if (label) label.appendChild(keeperEl("code", "setting-key", row.dataset.key));
  }
  pane.addEventListener("click", (e) => {
    const link = e.target.closest("[data-open]");
    if (!link) return;
    e.preventDefault();
    openSettings(link.dataset.open);
  });
  // Programmatic changes (a backend answer) fire nothing; a user's do.
  pane.addEventListener("change", () => setTimeout(syncSettingsNavState, 0));
}

function renderSettingsTabs() {
  initSettingsPages();
  const nav = $("settings-tabs");
  nav.replaceChildren();
  const sections = new Map(settingsTabs().map((s) => [s.dataset.tab, s]));
  for (const g of settingsNavGroups(settingsPages())) {
    nav.appendChild(keeperEl("div", "settings-nav-group" + (g.group === "clash" ? " brand" : ""), g.group));
    for (const p of g.pages) {
      const sec = sections.get(p.id);
      const b = document.createElement("button");
      b.type = "button";
      b.dataset.tab = p.id;
      const badge = sec.dataset.agent && agentBadge(sec.dataset.agent);
      const icon = badge ? `<span class="agent-badge">${escapeHtml(badge.short)}</span>` : svgIcon(sec.dataset.icon, 15);
      b.innerHTML = `<span class="settings-nav-icon">${icon}</span><span class="settings-nav-label">${escapeHtml(p.label)}</span><span class="settings-nav-state hidden"></span>`;
      b.onclick = () => showSettingsTab(p.id);
      nav.appendChild(b);
    }
  }
  syncSettingsNavState();
}

/// The nav's "On" beside a page whose feature is switched on (`data-switch`
/// names the page's switch), and the nav's current page. While searching no
/// page is current: each page shows how many of its rows match instead, and
/// a page with none steps back.
function syncSettingsNavState() {
  const searching = $("settings-pane").classList.contains("searching");
  $("settings-tabs").classList.toggle("searching", searching);
  for (const b of $("settings-tabs").querySelectorAll("button")) {
    const sec = document.querySelector(`#settings-pane .settings-tab[data-tab="${b.dataset.tab}"]`);
    const sw = sec && sec.dataset.switch && $(sec.dataset.switch);
    const st = b.querySelector(".settings-nav-state");
    const on = !!(sw && sw.checked);
    const hits = searching && settingsHits ? settingsHits.get(b.dataset.tab) || 0 : null;
    b.classList.toggle("no-hits", hits === 0);
    st.classList.toggle("hits", hits !== null);
    st.classList.toggle("hidden", hits !== null ? !hits : !on);
    st.textContent = hits !== null ? (hits ? String(hits) : "") : on ? "On" : "";
    b.title = hits ? `${hits} matching setting${hits === 1 ? "" : "s"} — open ${sec.dataset.label}` : "";
    const current = !searching && b.dataset.tab === settingsTab;
    b.classList.toggle("on", current);
    b.tabIndex = b.dataset.tab === settingsTab ? 0 : -1;
    if (current) b.setAttribute("aria-current", "page");
    else b.removeAttribute("aria-current");
  }
}

function showSettingsTab(tab) {
  settingsTab = tab;
  if ($("settings-filter").value) $("settings-filter").value = "";
  filterSettings("");
  $("settings-pane").scrollTop = 0;
  if (tab === "workflows") paintWorkflowElsewhere();
}

/// The workflow settings that live on another page, as Settings › Workflows
/// lists them: each one's label and value read from its own row, and a link
/// to it there.
const WORKFLOW_ELSEWHERE = ["paths.workflows_dir", "workflows.workspace_dir", "workflows.forge", "workflows.pr_skill", "trackers.primary", "workflows.notify_webhook"];
function paintWorkflowElsewhere() {
  const box = $("set-wf-elsewhere");
  if (!box) return;
  box.replaceChildren();
  for (const key of WORKFLOW_ELSEWHERE) {
    const row = document.querySelector(`#settings-pane [data-key="${key}"]`);
    if (!row) continue;
    const sec = row.closest(".settings-tab");
    const label = row.querySelector(".setting-label");
    const control = row.querySelector("select, input:not([type=hidden])");
    const value =
      !control
        ? ""
        : control.tagName === "SELECT"
          ? (control.selectedOptions[0] || {}).textContent || control.value
          : control.type === "checkbox"
            ? control.checked
              ? "On"
              : "Off"
            : control.type === "password"
              ? control.value ? "set" : "not set"
              : control.value || control.placeholder || "";
    const line = keeperEl("div", "wf-elsewhere-row");
    line.appendChild(keeperEl("span", "wf-elsewhere-label", label ? label.firstChild.textContent.trim() : key));
    line.appendChild(keeperEl("span", "wf-elsewhere-value", value || "—"));
    const link = keeperEl("a", "settings-link", `${sec ? sec.dataset.label : ""} ›`);
    link.href = "#";
    link.dataset.open = key;
    link.title = `Change it on its page (${key})`;
    line.appendChild(link);
    box.appendChild(line);
  }
}

function settingsOpen() {
  return !$("settings-modal").classList.contains("hidden");
}

/// Open Settings on a page (`"insights"`) or on the row of a config key
/// (`"insights.days"`), which is scrolled to, flashed and focused. Anything
/// else opens the last page shown.
function openSettings(target) {
  if (railSettingsOpen) toggleRailSettings(false);
  hideBrowserWebviews();
  $("settings-modal").classList.remove("hidden");
  renderSettingsTabs();
  const hit = settingsTarget(target, settingsPages(), settingsKeyPages());
  showSettingsTab(hit ? hit.page : settingsTab);
  refreshConnections();
  syncAgentBrowserUi();
  // The own-server checklist ticks by itself: check when it is looked at.
  refreshSsh().then(() => {
    if (sshView && sshView.host && sshView.domain && Date.now() - sshCheckedAt > 60000) sshCheck();
  });
  const row = hit && hit.key && document.querySelector(`#settings-pane [data-key="${hit.key}"]`);
  setTimeout(() => (row ? revealSettingRow(row) : $("settings-filter").focus()), 0);
}

/// Scroll a row into view, flash it, and put the keyboard on its control.
function revealSettingRow(row) {
  // A row folded inside a connection, or its Advanced part, unfolds first.
  for (const fold of [row.closest(".conn"), row.closest(".conn-advanced")]) if (fold) fold.classList.add("open");
  row.scrollIntoView({ block: "center" });
  row.classList.remove("setting-flash");
  void row.offsetWidth; // restart the animation on a second link to the same row
  row.classList.add("setting-flash");
  row.addEventListener("animationend", () => row.classList.remove("setting-flash"), { once: true });
  const control = row.querySelector("input, select, button");
  if (control) control.focus({ preventScroll: true });
}

/// A dialog set aside while Settings shows one of its connections; it comes
/// back, repainted, when Settings closes.
let settingsParked = null;
function closeSettings() {
  if (!settingsOpen()) return;
  $("settings-modal").classList.add("hidden");
  syncQuickSettings();
  fitAll(); // brings back the browser webviews hidden on open
  if (settingsParked) {
    const { backdrop, repaint } = settingsParked;
    settingsParked = null;
    if (backdrop.isConnected) {
      hideBrowserWebviews();
      backdrop.classList.remove("hidden");
      refreshConnections().then(repaint);
    }
  }
}
$("settings-open-btn").onclick = () => openSettings();
$("settings-close").onclick = closeSettings;
wireBackdropDismiss($("settings-modal"), closeSettings);

/// Search every page at once: an empty query shows the current page; a
/// query shows each matching row under its page's crumb, marks what matched
/// and points ↑/↓ at the first hit. A row matches on its page, its set's
/// heading, its text and its config key. `filtered-out`, not `hidden`: some
/// rows are hidden by their own logic (sizing, transports), and clearing a
/// search must not reveal them.
function filterSettings(query) {
  const tokens = settingsTokens(query);
  const q = tokens.length > 0;
  const pane = $("settings-pane");
  unmarkSettings(pane);
  let any = false;
  const hits = new Map();
  for (const sec of settingsTabs()) {
    const page = `${sec.dataset.group} ${sec.dataset.label}`;
    let secHit = false;
    let secRows = 0;
    for (const set of sec.querySelectorAll(".settings-set")) {
      const heading = set.querySelector(".settings-group");
      let setHit = false;
      for (const row of set.querySelectorAll(SETTINGS_ROW)) {
        const hit = settingMatches(`${page} ${heading ? heading.textContent : ""} ${row.textContent}`, tokens);
        row.classList.toggle("filtered-out", !hit);
        if (hit && !row.classList.contains("hidden")) {
          setHit = true;
          secRows++;
        }
      }
      // Notes, lists and status lines are a page's context, not results.
      for (const el of set.querySelectorAll(
        ":scope > .settings-note, :scope > .settings-card-foot, .settings-card > :not(.setting-row):not(.setting-check):not(.setting-sub), .setting-sub > :not(.setting-row):not(.setting-check)"
      ))
        el.classList.toggle("filtered-out", q);
      for (const sub of set.querySelectorAll(".setting-sub"))
        sub.classList.toggle("filtered-out", q && !sub.querySelector(":is(.setting-row, .setting-check):not(.filtered-out)"));
      // A card left with no row (a connection none of whose settings match).
      for (const card of set.querySelectorAll(".settings-card"))
        card.classList.toggle("filtered-out", q && !card.querySelector(":is(.setting-row, .setting-check):not(.filtered-out)"));
      set.classList.toggle("filtered-out", q && !setHit);
      if (setHit) secHit = true;
    }
    sec.classList.toggle("hidden", q ? !secHit : sec.dataset.tab !== settingsTab);
    if (secHit) any = true;
    hits.set(sec.dataset.tab, secRows);
  }
  settingsHits = q ? hits : null;
  pane.classList.toggle("searching", q);
  renderSettingsResults(query, hits, q && any);
  if (q) for (const el of pane.querySelectorAll(".settings-tab:not(.hidden) :is(.settings-result-crumb, .settings-group, .setting-label, .setting-hint)")) markSettingText(el, tokens);
  const empty = $("settings-empty");
  empty.classList.toggle("hidden", !q || any);
  if (q && !any) {
    empty.innerHTML = `${svgIcon("search", 26)}<b>No setting matches “${escapeHtml(query.trim())}”</b><p>Try a shorter word, or a config key such as <code>terminal.font_size</code>.</p>`;
    const clear = keeperEl("button", "act-btn", "Clear search");
    clear.type = "button";
    clear.onclick = () => clearSettingsSearch();
    empty.appendChild(clear);
  }
  setSettingsCurrent(q && any ? 0 : -1);
  syncSettingsNavState();
}

/// The line over a search's results: how many, on how many pages, and the
/// keys that move through them.
function renderSettingsResults(query, hits, show) {
  const box = $("settings-results");
  box.classList.toggle("hidden", !show);
  if (!show) return box.replaceChildren();
  const rows = [...hits.values()].reduce((a, b) => a + b, 0);
  const pages = [...hits.values()].filter(Boolean).length;
  const what = keeperEl("span", "settings-results-count");
  what.innerHTML = `<b>${rows} setting${rows === 1 ? "" : "s"}</b> on ${pages} page${pages === 1 ? "" : "s"} match “${escapeHtml(query.trim())}”`;
  const keys = keeperEl("span", "settings-results-keys");
  keys.innerHTML = "<kbd>↑</kbd><kbd>↓</kbd> move <kbd>↵</kbd> open <kbd>esc</kbd> clear";
  box.replaceChildren(what, keys);
}

/// Wrap every token found in `el`'s own text in a mark; option labels and
/// buttons are left alone.
function markSettingText(el, tokens) {
  const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  const nodes = [];
  while (walker.nextNode()) {
    const n = walker.currentNode;
    if (!n.parentElement.closest("select, option, button:not(.settings-result-crumb), input")) nodes.push(n);
  }
  for (const n of nodes) {
    const ranges = settingsMarkRanges(n.data, tokens);
    if (!ranges.length) continue;
    const frag = document.createDocumentFragment();
    let at = 0;
    for (const [a, b] of ranges) {
      if (a > at) frag.appendChild(document.createTextNode(n.data.slice(at, a)));
      frag.appendChild(keeperEl("mark", "settings-mark", n.data.slice(a, b)));
      at = b;
    }
    if (at < n.data.length) frag.appendChild(document.createTextNode(n.data.slice(at)));
    n.replaceWith(frag);
  }
}
/// Undo the marks in place, so text a binding rewrote since is kept.
function unmarkSettings(root) {
  for (const m of root.querySelectorAll("mark.settings-mark")) {
    const parent = m.parentNode;
    m.replaceWith(document.createTextNode(m.textContent));
    parent.normalize();
  }
}

function settingsResults() {
  return [...document.querySelectorAll(`#settings-pane .settings-tab:not(.hidden) :is(${SETTINGS_ROW})`)].filter(
    (r) => r.getClientRects().length > 0
  );
}
function setSettingsCurrent(i) {
  for (const r of document.querySelectorAll("#settings-pane .setting-current")) r.classList.remove("setting-current");
  const rows = settingsResults();
  settingsCurrent = i >= 0 && i < rows.length ? i : -1;
  const row = rows[settingsCurrent];
  if (!row) return;
  row.classList.add("setting-current");
  row.scrollIntoView({ block: "nearest" });
}
function clearSettingsSearch() {
  $("settings-filter").value = "";
  filterSettings("");
  $("settings-filter").focus();
}
/// A search result opened: its page, the row flashed and focused.
function openSettingRow(row) {
  showSettingsTab(row.closest(".settings-tab").dataset.tab);
  revealSettingRow(row);
}

$("settings-filter").addEventListener("input", () => filterSettings($("settings-filter").value));
$("settings-filter").addEventListener("keydown", (e) => {
  const searching = !!$("settings-filter").value.trim();
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    if (!searching) {
      if (e.key === "ArrowDown") $("settings-tabs").querySelector(`button[data-tab="${settingsTab}"]`)?.focus();
      return;
    }
    setSettingsCurrent(settingsStep(settingsCurrent, e.key === "ArrowDown" ? 1 : -1, settingsResults().length));
  } else if (e.key === "Enter" && searching) {
    e.preventDefault();
    const rows = settingsResults();
    const row = rows[settingsCurrent] || rows[0];
    if (row) openSettingRow(row);
  }
});
// The nav is one tab stop: ↑/↓ (Home/End) move through the pages and show them.
$("settings-tabs").addEventListener("keydown", (e) => {
  if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
  const buttons = [...$("settings-tabs").querySelectorAll("button")];
  const at = buttons.indexOf(document.activeElement);
  if (at < 0) return;
  e.preventDefault();
  if (e.key === "ArrowUp" && at === 0) return $("settings-filter").focus();
  const next = e.key === "Home" ? 0 : e.key === "End" ? buttons.length - 1 : Math.min(buttons.length - 1, Math.max(0, at + (e.key === "ArrowDown" ? 1 : -1)));
  showSettingsTab(buttons[next].dataset.tab);
  $("settings-tabs").querySelector(`button[data-tab="${settingsTab}"]`).focus();
});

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
  if (changed.some((k) => k.startsWith("teams."))) syncTeams();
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
// Theme: a theme picked by hand is the theme, so it stops following the system.
bindChoiceSetting("set-theme", "theme", {
  onChange: (id) => {
    if (state.settings.themeFollow) {
      state.settings.themeFollow = false;
      $("set-theme-follow").checked = false;
      flashToast(`${THEMES[id].label} — no longer following the system's light and dark`);
    }
    themeChanged();
  },
});
bindChoiceSetting("set-theme-follow", "themeFollow", { onChange: themeChanged });
bindChoiceSetting("set-theme-dark", "themeDark", { onChange: themeChanged });
bindChoiceSetting("set-theme-light", "themeLight", { onChange: themeChanged });
// Living backdrop: the tempo follows the sessions, and the phone follows suit.
bindChoiceSetting("set-backdrop-live", "backdropLive", {
  onChange: () => {
    syncBackdrop();
    pushRemoteAppearance();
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

// The top bar: a row per item, and what the usage pill shows.
const TB_ROW_IDS = { new_tab: "set-tb-new-tab", stash_all: "set-tb-stash-all", panes: "set-tb-panes", files: "set-tb-files", details: "set-tb-details", usage: "set-tb-usage", resources: "set-tb-resources", shortcuts: "set-tb-shortcuts" };
for (const it of TopbarItems.TOPBAR_ITEMS) bindChoiceSetting(TB_ROW_IDS[it.id], it.key, { onChange: syncTopbar });
bindChoiceSetting("set-tb-usage-figure", "tbUsageFigure", { onChange: () => paintUsagePulse() });

/// Show the top bar's items the settings keep, and the separators between them.
function syncTopbar() {
  for (const it of TopbarItems.TOPBAR_ITEMS) {
    const shown = TopbarItems.topbarShown(state.settings, it);
    // An attribute, not a class: the pills' painters rewrite their className.
    for (const id of it.els) $(id)?.toggleAttribute("data-tb-off", !shown);
    if ($(TB_ROW_IDS[it.id])) $(TB_ROW_IDS[it.id]).checked = shown;
  }
  const bar = $("topbar-actions");
  if (bar) {
    const kids = [...bar.children];
    const seps = TopbarItems.topbarSeparators(kids.map((k) => ({ sep: k.classList.contains("tb-sep"), shown: !k.hasAttribute("data-tb-off") })));
    kids.filter((k) => k.classList.contains("tb-sep")).forEach((k, i) => k.toggleAttribute("data-tb-off", !seps[i]));
  }
  if ($("set-tb-usage-figure")) $("set-tb-usage-figure").value = state.settings.tbUsageFigure || "hour";
  syncUsagePulse();
}

/// Show or hide one top bar item from its menu, as its settings row does.
function toggleTopbarItem(it) {
  state.settings[it.key] = !TopbarItems.topbarShown(state.settings, it);
  persistSetting(it.key);
  syncTopbar();
}

// Right-click on the top bar: what it shows, ticked, and what the usage pill shows.
$("topbar-actions").addEventListener("contextmenu", (e) => {
  e.preventDefault();
  const s = state.settings;
  const items = TopbarItems.TOPBAR_ITEMS.map((it) => ({ label: it.label, icon: TopbarItems.topbarShown(s, it) ? "check" : null, action: () => toggleTopbarItem(it) }));
  const figures = s.tbUsage === false
    ? []
    : TopbarItems.USAGE_FIGURES.map((f) => ({
        label: `Usage: ${f.label.toLowerCase()}`,
        icon: (s.tbUsageFigure || "hour") === f.id ? "check" : null,
        action: () => {
          s.tbUsageFigure = f.id;
          persistSetting("tbUsageFigure");
          syncTopbar();
          paintUsagePulse();
        },
      }));
  showContextMenu(e.clientX, e.clientY, [...items, null, ...figures, null, { label: "Top bar settings…", action: () => openSettings("appearance.topbar_usage") }]);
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
bindChoiceSetting("set-show-external", "showExternal", { onChange: () => renderSidebar() });
bindChoiceSetting("set-browser-signins", "browserSignins");
bindChoiceSetting("set-browser-agents", "browserAgents", { onChange: pushBrowserAgentSettings });
$("set-browser-which").addEventListener("change", (ev) => {
  for (const [key, value] of Object.entries(browserPickSettings(ev.target.value))) {
    state.settings[key] = value;
    persistSetting(key);
  }
  syncBrowserPick();
  pushBrowserAgentSettings();
});

/// The "Browser they use" select, its hint, and Chrome's switch only where it is needed.
function syncBrowserPick() {
  const pick = browserPick(state.settings.browserEngine, state.settings.browserChromeProfile);
  $("set-browser-which").value = pick;
  $("set-browser-which-hint").textContent = BROWSER_PICK_HINTS[pick];
  $("set-browser-chrome-setup-row").classList.toggle("hidden", pick !== "yours");
}
$("set-browser-chrome-setup").onclick = openChromeSetup;

// ── Browser sign-ins (docs/gui.md → Browser sign-ins) ──
// Which browser they come from, and *Import now*; the first tab of a launch
// imports on its own when the setting says `auto` (browser_open).
async function syncBrowserSigninsUi() {
  try {
    const info = await invoke("browser_signins_info");
    $("set-browser-signins").disabled = !info.supported;
    $("set-browser-signins-from").textContent = !info.supported
      ? "Bringing in sign-ins works on macOS only."
      : info.browser
      ? `From ${info.browser}, your default browser${info.lastImport ? ` · last brought in ${agoWords(info.lastImport * 1000)}` : ""}.`
      : "Your default browser is not one clash can read sign-ins from (Chrome, Brave, Edge, Arc, Vivaldi or Chromium).";
    $("set-browser-signins-now").disabled = !info.browser;
  } catch (e) {
    dlog(`browser sign-ins info: ${e}`);
  }
}
$("set-browser-signins-now").onclick = () =>
  busyButton($("set-browser-signins-now"), async () => {
    try {
      const r = await invoke("browser_import_signins");
      flashToast(`Signed in like in ${r.browser} — ${r.imported.toLocaleString()} cookies${r.undecryptable ? ` (${r.undecryptable} unreadable)` : ""}`);
    } catch (e) {
      uiAlert(`Sign-ins not brought in: ${e}`);
    }
    syncBrowserSigninsUi();
  });
listen("browser-signins", (ev) => {
  const p = ev.payload;
  if (p === "importing") return flashToast("Bringing in your browser's sign-ins…");
  if (p && p.error) return flashToast(`Sign-ins not brought in: ${p.error}`);
  if (p && p.browser) flashToast(`Signed in like in ${p.browser} — ${p.imported.toLocaleString()} cookies`);
});
syncBrowserSigninsUi();
bindNumberSetting("set-refresh-secs", "refreshSecs", { min: 1, max: 30 });
// Second listener, after the bind above has validated and stored the value.
$("set-refresh-secs").addEventListener("change", () => restartSessionPoll());
bindChoiceSetting("set-term-shell", "termShell");
bindChoiceSetting("set-tui-terminal", "tuiTerminal");


/// An agent whose status plugin it loads itself (Hermes) reports nothing
/// until that plugin is on. The note under its binary shows only when that
/// did not happen: the enable failed, or the user disabled it — which clash
/// then leaves alone.
function syncPluginNotes() {
  for (const a of agentList()) {
    const sec = document.querySelector(`#settings-pane section[data-agent="${CSS.escape(a.id)}"]`);
    const card = sec && sec.querySelector(".settings-card");
    if (!card || !a.enable) continue;
    let note = card.querySelector(".agent-plugin-note");
    if (!note) {
      note = document.createElement("div");
      note.className = "setting-callout warn hidden agent-plugin-note";
      note.setAttribute("role", "note");
      card.appendChild(note);
    }
    const st = a.installed !== false ? a.plugin : "";
    const show = st === "off" || st === "disabled";
    note.classList.toggle("hidden", !show);
    if (!show || note.dataset.built === st) continue;
    note.dataset.built = st;
    note.textContent = "";
    note.append(
      st === "disabled"
        ? `clash's status plugin is disabled in ${a.label}, so ${a.label} sessions show no live status ` +
            "(thinking, waiting, blocked on an approval). clash leaves your choice alone; to turn it back on, run: "
        : `clash could not enable its status plugin in ${a.label} (see clash.log), so ${a.label} sessions ` +
            "show no live status. Run once: ",
    );
    const code = document.createElement("code");
    code.textContent = a.enable;
    note.append(code, " ");
    const copy = document.createElement("button");
    copy.type = "button";
    copy.textContent = "Copy";
    copy.onclick = () => copyText(a.enable, "the command — run it in a terminal");
    note.append(copy);
  }
}

/// A model setting's field shown as the model picker (`modelPickerEl`): the
/// field stays, hidden, and is what the setting reads and saves.
function modelFieldPicker(input) {
  if (input._picker) return input._picker;
  const p = modelPickerEl({
    value: input.value,
    free: true,
    empty: input.placeholder || "Default",
    onPick: (v) => {
      input.value = v;
      input.dispatchEvent(new Event("change"));
    },
  });
  input.classList.add("hidden");
  input.after(p);
  input._picker = p;
  return p;
}

/// A setting row's own field, by its config key.
const settingField = (key) => document.querySelector(`#settings-pane [data-key="${CSS.escape(key)}"] :is(input, select)`);

/// Every model field and the agent CLI whose models it lists: each agent's
/// lead and subagent rows, and any row marked with its agent (`data-agent`,
/// the review-sizing models).
function modelFields() {
  const out = [];
  for (const a of agentList())
    for (const key of [a.leadKey, a.subagentKey]) {
      const f = key && settingField(key);
      if (f) out.push([f, a.id]);
    }
  for (const row of document.querySelectorAll("#settings-pane .setting-row[data-agent][data-key]")) {
    const f = row.querySelector("input");
    if (f) out.push([f, row.dataset.agent]);
  }
  return out;
}
async function syncModelFields() {
  const fields = modelFields();
  for (const [f] of fields) modelFieldPicker(f).setValue(f.value);
  const harness = await keeperHarnessOptions().catch(() => null);
  if (!harness) return;
  for (const [f, agent] of fields) {
    const o = harness.find((h) => h.agent === agent);
    if (o) modelFieldPicker(f).setModels(o.models);
  }
}

/// A `<select>` of the agents, `extra` first, keeping its value.
function fillAgentSelect(sel, extra = []) {
  if (!sel) return;
  const value = sel.value;
  const choices = agentChoices(extra);
  if (sel.options.length === choices.length && choices.every((c, i) => sel.options[i].value === c.value)) return;
  sel.replaceChildren(...choices.map((c) => new Option(c.label, c.value)));
  if (choices.some((c) => c.value === value)) sel.value = value;
}

/// Every agent picker the page holds statically, filled from the registry.
function fillAgentPickers() {
  fillAgentSelect($("set-default-agent"));
  fillAgentSelect($("set-wf-agent"), [{ value: "ask", label: "Ask at every step" }]);
  fillAgentSelect($("set-insights-agent"));
  const group = document.querySelector("#new-session-modal .ns-agent:not(.ns-face)");
  if (group && group.dataset.agents !== agentList().map((a) => a.id).join(",")) {
    group.dataset.agents = agentList().map((a) => a.id).join(",");
    group.replaceChildren(
      ...agentList().map((a) => {
        const wrap = document.createElement("label");
        wrap.className = "ns-agent-opt";
        wrap.id = `ns-agent-${a.id}-wrap`;
        const input = document.createElement("input");
        input.type = "radio";
        input.name = "ns-agent";
        input.value = a.id;
        input.checked = !!a.base;
        wrap.append(input, ` ${a.label}`);
        return wrap;
      }),
    );
  }
}

/// An agent's own setting keys (its binary, its models): bound once to
/// `set_agent_setting`, which validates and echoes the effective values.
function bindAgentFields() {
  for (const a of agentList())
    for (const key of [a.binKey, a.leadKey, a.subagentKey]) {
      const f = key && settingField(key);
      if (!f || f.dataset.agentBound) continue;
      f.dataset.agentBound = "1";
      f.addEventListener("change", () => setAgentSetting(key, f.value));
    }
}

async function setAgentSetting(key, value) {
  try {
    syncAgentSettingsUi(await invoke("set_agent_setting", { key, value: value.trim() }));
  } catch (e) {
    uiAlert(`${key}: ${e}`);
    invoke("get_agent_settings").then(syncAgentSettingsUi).catch(() => {});
  }
}

/// Agent-CLI settings live in config.toml (shared with the TUI) and round trip
/// through `set_agent_setting`, which validates and echoes the effective values.
/// They also carry the registry (`agents.js`): every agent CLI as it stands.
function syncAgentSettingsUi(cfg) {
  setAgents(cfg.agents);
  fillAgentPickers();
  bindAgentFields();
  for (const a of agentList())
    for (const [key, value] of [
      [a.binKey, a.bin],
      [a.leadKey, a.lead],
      [a.subagentKey, a.subagent],
    ]) {
      const f = key && settingField(key);
      if (f) f.value = value || "";
    }
  syncPluginNotes();
  $("set-default-agent").value = cfg.defaultAgent;
  $("set-wf-agent").value = cfg.workflowAgent;
  $("set-wf-delegation").value = cfg.delegation;
  $("set-wf-assist").value = cfg.assist || "suggest";
  $("set-wf-explain-detail").value = cfg.explainDetail || "critical";
  // Read by the action bar and the hand-back listener; a change repaints the
  // open items so the strip appears or goes at once.
  const assist = cfg.assist || "suggest";
  const repaint = state.wfAssist !== undefined && state.wfAssist !== assist;
  state.wfAssist = assist;
  state.wfAutoLimit = cfg.autoLimit || 2;
  $("set-wf-auto-limit").value = String(state.wfAutoLimit);
  if (repaint) rebuildOpenWorkflowTabs();
  $("set-wf-review-sizing").value = cfg.reviewSizing || "auto";
  $("set-wf-small-review-model").value = cfg.smallReviewModel || "";
  $("set-wf-large-review-subagent-model").value = cfg.largeReviewSubagentModel || "";
  // Solo launches no subagents, so their model is not in play — on any agent.
  for (const a of agentList()) {
    const row = a.subagentKey && settingField(a.subagentKey);
    if (row) row.closest(".setting-row").classList.toggle("setting-inactive", cfg.delegation === "solo");
  }
  // The tier models are only read while sizing is on (and large subagents only while the lead delegates).
  const sizing = cfg.reviewSizing !== "off";
  $("set-wf-small-review-row").classList.toggle("setting-inactive", !sizing);
  $("set-wf-large-review-row").classList.toggle("setting-inactive", !sizing || cfg.delegation === "solo");
  syncModelFields();
  syncQuickSettings();
}
for (const [id, key] of [
  ["set-default-agent", "general.default_agent"],
  ["set-wf-agent", "workflows.agent"],
  ["set-wf-delegation", "workflows.delegation"],
  ["set-wf-assist", "workflows.assist"],
  ["set-wf-auto-limit", "workflows.auto_limit"],
  ["set-wf-explain-detail", "workflows.explain_detail"],
  ["set-wf-review-sizing", "workflows.review_sizing"],
  ["set-wf-small-review-model", "workflows.small_review_model"],
  ["set-wf-large-review-subagent-model", "workflows.large_review_subagent_model"],
]) {
  $(id).addEventListener("change", () => setAgentSetting(key, $(id).value));
}

/// `[jev]` (config.toml): Settings › Decisions.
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
    delete connLast.jev;
    scheduleConnRefresh();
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
invoke("get_jev_settings").then(syncJevSettingsUi).catch(() => {});

/// `[insights]` (config.toml): Settings › Insights. The page and the inbox
/// row follow every change (`setInsightsSettings` → `syncInsights`).
function syncInsightsSettingsUi(cfg) {
  state.insightsSettings = cfg;
  $("set-insights-enabled").checked = !!cfg.enabled;
  $("set-insights-days").value = String(cfg.days ?? 14);
  $("set-insights-alert").value = String(cfg.dailyAlert ?? 0);
  const every = $("set-insights-every");
  const current = cfg.everyDays ?? 7;
  every.innerHTML = "";
  for (const c of everyChoices(current)) every.appendChild(new Option(c.label, String(c.value)));
  every.value = String(current);
  $("set-insights-exclude").value = Array.isArray(cfg.exclude) ? cfg.exclude.join(", ") : cfg.exclude || "";
  $("set-insights-agent").value = cfg.agent || baseAgent();
  fillInsightsModels(cfg);
  for (const id of ["set-insights-days", "set-insights-every", "set-insights-exclude", "set-insights-agent", "set-insights-model"])
    $(id).closest(".setting-row").classList.toggle("setting-inactive", !cfg.enabled);
}
/// The models the chosen agent CLI offers (the keeper editor's list, by
/// provider), the saved one kept even when no longer offered.
async function fillInsightsModels(cfg) {
  const field = $("set-insights-model");
  field.value = cfg.model || "";
  const pick = modelFieldPicker(field);
  pick.setModels([{ value: "", label: "Default", detail: "the agent's own default model", group: "" }]);
  pick.setValue(field.value);
  const harness = await keeperHarnessOptions().catch(() => null);
  const o = harness && harness.find((h) => h.agent === (cfg.agent || baseAgent()));
  if (o && state.insightsSettings === cfg) pick.setModels(o.models);
}
async function setInsightsSettings(patch) {
  try {
    syncInsightsSettingsUi(await invoke("set_insights_settings", { patch }));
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
$("set-insights-alert").addEventListener("change", () => {
  const n = Number($("set-insights-alert").value);
  if (Number.isInteger(n) && n >= 0 && n <= 100000) return setInsightsSettings({ dailyAlert: n });
  uiAlert("The daily amount is a whole number of dollars, 0 for no alert.");
  $("set-insights-alert").value = String((state.insightsSettings && state.insightsSettings.dailyAlert) || 0);
});
$("set-insights-every").addEventListener("change", () => setInsightsSettings({ everyDays: Number($("set-insights-every").value) }));
$("set-insights-exclude").addEventListener("change", () => setInsightsSettings({ exclude: $("set-insights-exclude").value.trim() }));
$("set-insights-agent").addEventListener("change", async () => {
  // A model belongs to one agent CLI: keep it only where the new one offers it.
  const agent = $("set-insights-agent").value;
  const current = (state.insightsSettings && state.insightsSettings.model) || "";
  const harness = current ? await keeperHarnessOptions().catch(() => null) : null;
  const o = harness && harness.find((h) => h.agent === agent);
  const keep = !current || (o && o.models.some((m) => m.value === current));
  setInsightsSettings(keep ? { agent } : { agent, model: "" });
});
$("set-insights-model").addEventListener("change", () => setInsightsSettings({ model: $("set-insights-model").value }));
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
  $("set-remote-push").checked = !!info.push;
  const helper = $("set-remote-helper");
  helper.checked = !!info.helper;
  helper.disabled = !info.helperSupported;
  helper.closest(".setting-check").classList.toggle("setting-inactive", !info.helperSupported);
  const hint = $("remote-helper-hint");
  hint.dataset.text = hint.dataset.text || hint.textContent;
  hint.textContent = !info.helperSupported
    ? "macOS only: it runs as a login item, which this system's clash does not install."
    : info.helperError
      ? `The helper could not be set up: ${info.helperError}`
      : hint.dataset.text;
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
      ? `Serving on ${info.listening}${info.bindNote ? ` — ${info.bindNote}` : ""}. ` +
        (info.pageUrl
          ? `Devices open ${info.pageUrl} — pair one below: it opens that page and types the code shown here.`
          : `No device can reach it yet: ${info.unreachable}.`)
      : "Off.";
  $("remote-pair").disabled = !info.listening || full || !info.pageUrl;
  $("remote-pair").title = full
    ? `${paired} of ${info.maxDevices} devices are paired: unlink one, or raise “Devices at most”, to pair another.`
    : !info.pageUrl && info.listening
      ? `No device can reach this page yet: ${info.unreachable}.`
      : "Pair a phone, tablet or another clash: this computer shows a 6-digit code for two minutes, and the device types it.";
  renderRemoteTunnel(info);
  scheduleConnRefresh();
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
/// The tunnel cards (`[data-tunnel]`, one per `TUNNELS` descriptor in
/// tunnels.js): every card is painted by this one function.
let lastRemoteInfo = null;
function renderRemoteTunnel(info) {
  lastRemoteInfo = info;
  for (const card of document.querySelectorAll("[data-tunnel]")) {
    const v = tunnelCard(info, card.dataset.tunnel);
    const switchOn = card.querySelector(".tunnel-on");
    if (!switchOn.dataset.asking) switchOn.checked = v.on;
    card.querySelector(".tunnel-found").textContent = v.found;
    card.querySelector(".tunnel-status").textContent = v.status;
    card.querySelector(".remote-tunnel-state").classList.toggle("hidden", !v.status);
    card.querySelector(".tunnel-retry").hidden = !v.retry;
    const link = card.querySelector(".tunnel-link");
    link.hidden = !v.link;
    link.title = v.link || "";
    card.querySelector(".tunnel-fields").classList.toggle("setting-inactive", !v.on);
    for (const input of card.querySelectorAll("[data-patch]")) {
      const f = v.fields[input.dataset.patch] || {};
      // A box whose confirmation is open keeps the choice being confirmed.
      if (input.type === "checkbox") input.checked = input.dataset.asking ? input.checked : !!f.checked;
      else if (document.activeElement !== input) input.value = f.value || "";
      if (f.placeholder !== undefined) input.placeholder = f.placeholder;
      input.disabled = !!f.disabled;
    }
  }
  // A tunnel clash runs owns the public address while it is on.
  const reach = tunnelReach(info);
  $("set-remote-public-url").disabled = reach.publicTaken;
  $("set-remote-public-url").closest(".setting-row").classList.toggle("setting-inactive", reach.publicTaken);
  $("remote-public-note").textContent = reach.publicNote;
  $("remote-reach-status").textContent = reach.line;
}
/// Every tunnel card's controls, bound once.
for (const card of document.querySelectorAll("[data-tunnel]")) {
  const id = card.dataset.tunnel;
  const on = card.querySelector(".tunnel-on");
  on.addEventListener("change", async () => {
    // Read before the question: a refresh meanwhile repaints the switch.
    const want = on.checked;
    const question = want && tunnelConfirm(lastRemoteInfo, id);
    if (question && !(await askFor(on, question, `Use ${tunnelOf(id).name}`))) {
      on.checked = false;
      return;
    }
    setRemote({ tunnel: want ? id : "off" });
  });
  card.querySelector(".tunnel-retry").onclick = async () => {
    try {
      await invoke("retry_remote_tunnel");
    } catch (e) {
      uiAlert(`Remote: ${e}`);
    }
  };
  card.querySelector(".tunnel-link").onclick = (e) => openLink(e.currentTarget.title);
  for (const input of card.querySelectorAll("[data-patch]")) {
    const key = input.dataset.patch;
    input.addEventListener("change", async () => {
      if (input.type === "checkbox") {
        // Turning a running tunnel public asks first, like turning it on.
        const want = input.checked;
        const mode = ((lastRemoteInfo || {}).tunnel || {}).mode;
        const question = want && mode === id && tunnelConfirm(lastRemoteInfo, id, { [key]: true });
        if (question && !(await askFor(input, question, "Make it public"))) {
          input.checked = false;
          return;
        }
        return setRemote({ [key]: want });
      }
      const value = input.value;
      // Write-only: the backend says whether one is stored, never what it is.
      if (input.hasAttribute("data-secret")) input.value = "";
      setRemote({ [key]: value });
    });
  }
}
/// `uiConfirm` for a switch: while the question is open the card's repaints
/// leave the switch as the user set it (`data-asking`).
async function askFor(input, question, yes) {
  input.dataset.asking = "1";
  try {
    return await uiConfirm(question, yes);
  } finally {
    delete input.dataset.asking;
  }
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
// A tunnel's state changes on its own (online, dropped, refused).
listen("remote-tunnel", () => {
  invoke("get_remote_info").then(renderRemoteInfo, () => {});
  // The own-server tunnel came up or dropped: its checklist follows, and a
  // tunnel that just connected has its public address checked.
  refreshSsh().then(() => {
    const t = ((sshView && sshView.steps) || []).find((s) => s.id === "tunnel");
    if (sshView && sshView.on && t && t.state === "done" && Date.now() - sshCheckedAt > 5000) sshCheck();
  });
}).catch(() => {});
listen("remote-pair-blocked", (e) => {
  flashActionToast(`${e.payload || "A device"} was blocked for an hour after three wrong pairing codes`, [
    { label: "Review…", run: () => openSettings("remote") },
  ]);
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
$("set-remote-push").addEventListener("change", () => setRemote({ push: $("set-remote-push").checked }));
$("set-remote-helper").addEventListener("change", () => setRemote({ helper: $("set-remote-helper").checked }));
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
      d.createdAt ? `paired ${agoWords(d.createdAt)}` : "",
      d.lastSeenAt ? `last seen ${agoWords(d.lastSeenAt)}` : "never seen",
      d.push ? "🔔 notifications on" : "",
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
    sub.textContent = [r.ip, r.mac ? `MAC ${r.mac}` : "", r.lastFailureAt ? `last try ${agoWords(r.lastFailureAt)}` : ""]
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
  // The address follows the connection that runs: a tunnel coming up (or
  // going) while the code shows moves it, and its QR code with it.
  if (info.pageUrl && info.pageUrl !== p.url) {
    p.url = info.pageUrl;
    showPairingAddress(p.url, info.pairingQr);
  }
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
/// The pairing panel's address, its QR code (an SVG the backend drew from
/// it) and the notes on how open it is.
function showPairingAddress(url, qr) {
  $("remote-qr").innerHTML = qr || "";
  $("remote-pairing-url").textContent = url;
  const open = reachOf(url) === "network";
  $("remote-pairing-warn").hidden = !open || /^https:/i.test(url);
  $("remote-pairing-public").hidden = !open || !/^https:/i.test(url);
}

$("remote-pair").onclick = async () => {
  try {
    const p = await invoke("open_remote_pairing");
    closePairingPanel();
    renderRemoteInfo(p.info);
    remotePairing = { url: p.url, known: new Set((p.info.devices || []).map((d) => d.id)), timer: null };
    $("remote-code").textContent = showCode(p.code);
    showPairingAddress(p.url, p.qr);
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
