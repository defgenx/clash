// ── Keyboard shortcuts sheet ──
// What it lists is the pure gui/dist/shortcuts.js.

/// Open the shortcuts sheet, or close it when it is already up.
function toggleShortcuts() {
  const up = document.getElementById("shortcuts-sheet");
  if (up) return up.remove();
  const backdrop = document.createElement("div");
  backdrop.className = "dialog-backdrop";
  backdrop.id = "shortcuts-sheet";
  const box = document.createElement("div");
  box.className = "dialog-box shortcuts-box";
  const head = document.createElement("div");
  head.className = "shortcuts-head";
  const title = document.createElement("span");
  title.className = "shortcuts-title";
  title.textContent = "Keyboard shortcuts";
  const search = document.createElement("input");
  search.type = "text";
  search.placeholder = "Filter…";
  search.spellcheck = false;
  const close = document.createElement("button");
  close.className = "icon-btn";
  close.title = "Close (Esc)";
  close.innerHTML = svgIcon("x", 13);
  head.append(title, search, close);
  const body = document.createElement("div");
  body.className = "shortcuts-body";
  box.append(head, body);
  backdrop.appendChild(box);

  const mac = navigator.platform.startsWith("Mac");
  const paint = () => {
    const groups = shortcutGroups(search.value, mac);
    body.innerHTML = groups.length
      ? groups
          .map(
            (g) =>
              `<section class="shortcuts-group"><h4>${escapeHtml(g.title)}</h4>${g.rows
                .map(
                  (r) =>
                    `<div class="shortcuts-row"><span class="shortcuts-what">${escapeHtml(r.what)}</span><span class="shortcuts-keys">${r.keys
                      .map((k) => `<kbd>${escapeHtml(k)}</kbd>`)
                      .join("")}</span></div>`
                )
                .join("")}</section>`
          )
          .join("")
      : `<p class="shortcuts-none">No shortcut matches.</p>`;
  };
  const done = () => {
    backdrop.remove();
    if (typeof fitAll === "function") fitAll();
  };
  search.oninput = paint;
  close.onclick = done;
  wireBackdropDismiss(backdrop, done);
  backdrop.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape" || ((e.metaKey || e.ctrlKey) && e.key === "/")) {
      e.preventDefault();
      done();
    }
  });
  // Native browser webviews paint over the DOM; fitAll() brings them back.
  if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
  document.body.appendChild(backdrop);
  paint();
  setTimeout(() => search.focus(), 0);
}
