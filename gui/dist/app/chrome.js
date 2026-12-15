// ── GUI/TUI switch (sidebar header) ─────────────────────────────
// GUI is where you are; TUI launches one, and takes the accent while a
// clash TUI is running somewhere. Click opens a picker of terminals detected on
// the OS (plus Auto); the choice is remembered as "last used".

let detectedTerminals = []; // populated at boot from list_terminals

async function refreshTuiIndicator() {
  try {
    const on = await invoke("tui_running");
    $("mode-switch").classList.toggle("tui-on", !!on);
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
    ...(teamsOn() ? [{ label: "Start team…", icon: "users", action: () => startTeamFlow(null) }] : []),
  ]);
}

$("new-term-btn").onclick = (ev) => {
  ev.stopPropagation(); // the same click would bubble to hideContextMenu
  const r = $("new-term-btn").getBoundingClientRect();
  showNewTabMenu(r.left, r.bottom + 4);
};
$("home-new").onclick = (ev) => {
  ev.stopPropagation();
  const r = $("home-new").getBoundingClientRect();
  showNewTabMenu(r.left, r.top - 4);
};

// ── Icon button hover labels ────────────────────────────────────
// Instant tooltip for .icon-btn and the GUI/TUI switch, replacing the native title tooltip
// (slow and unreliable in WKWebView). Delegated so dynamically created
// buttons (kill-all, browser new-tab) are covered. The label is moved
// from title to data-tip on first hover to suppress the native one.

const iconTip = document.createElement("div");
iconTip.id = "icon-tip";

document.addEventListener("mouseover", (e) => {
  const btn = e.target.closest?.(".icon-btn, .mode-seg");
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
  if (e.target.closest?.(".icon-btn, .mode-seg")) iconTip.remove();
});
// Buttons often re-render the DOM under the cursor, which can swallow
// the mouseout — drop the label on any click.
document.addEventListener("click", () => iconTip.remove(), true);
