// ── Model picker ────────────────────────────────────────────────
// One control wherever a model is chosen (the keeper editor, Settings): the
// model on a button, and a click opens its list by provider with a filter
// field — type to narrow it, ↑↓ and Enter to pick. Hundreds of OMP and Hermes
// models in a native <select> were unreadable. Grouping and filtering are the
// pure `modelGroups` (gui/dist/keepers.js). docs/gui.md → *Choosing a model*.

/// `models`: rows `{ value, label, detail, group }`. `free`: a name typed in
/// the filter that no row lists may be picked too (Enter), for a setting the
/// agent CLI resolves itself. Returns the button, with `setModels(models)`
/// and `setValue(value)`; `onPick(value)` runs on a pick.
function modelPickerEl({ models = [], value = "", onPick, free = false, empty = "Default", title = "" }) {
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "model-pick-btn";
  if (title) btn.title = title;
  let list = models;
  let current = value;
  const paint = () => {
    const row = list.find((m) => m.value === current);
    const label = row ? row.label || row.name || row.value : current || empty;
    btn.replaceChildren(keeperEl("span", "model-pick-label", label), keeperEl("span", "model-pick-caret", "▾"));
  };
  btn.setModels = (m) => {
    list = m || [];
    paint();
  };
  btn.setValue = (v) => {
    current = v || "";
    paint();
  };
  btn.onclick = () =>
    openModelList(btn, list, current, free, (v) => {
      current = v;
      paint();
      onPick(v);
    });
  paint();
  return btn;
}

/// The list under `anchor`; `pick(value)` on a choice. Closes on a pick, Esc
/// or a press outside it.
function openModelList(anchor, models, current, free, pick) {
  document.querySelectorAll(".model-pick-pop").forEach((p) => p.remove());
  const pop = keeperEl("div", "model-pick-pop");
  const filter = Object.assign(document.createElement("input"), { type: "search", spellcheck: false });
  filter.className = "model-pick-filter";
  filter.placeholder = `Filter ${models.length} models${free ? ", or type a name" : ""}…`;
  const body = keeperEl("div", "model-pick-list");
  body.setAttribute("role", "listbox");
  pop.append(filter, body);
  let rows = [];
  let active = 0;
  const close = () => {
    pop.remove();
    document.removeEventListener("mousedown", outside, true);
  };
  const outside = (e) => {
    if (!pop.contains(e.target) && e.target !== anchor && !anchor.contains(e.target)) close();
  };
  const choose = (v) => {
    close();
    pick(v);
  };
  const mark = () =>
    rows.forEach((r, i) => {
      r.classList.toggle("active", i === active);
      if (i === active) r.scrollIntoView({ block: "nearest" });
    });
  const render = () => {
    const view = modelGroups(models, current, filter.value);
    body.replaceChildren();
    rows = [];
    for (const g of view.groups) {
      if (g.group) body.appendChild(keeperEl("div", "model-pick-group", `${g.label} · ${g.models.length}`));
      for (const m of g.models) {
        const r = keeperEl("button", "model-pick-row" + (m.value === current ? " current" : ""));
        r.type = "button";
        r.setAttribute("role", "option");
        r.appendChild(keeperEl("span", "model-pick-name", m.label));
        if (m.detail) r.appendChild(keeperEl("span", "model-pick-detail", m.detail));
        const i = rows.length;
        r.onmousemove = () => {
          if (active !== i) {
            active = i;
            mark();
          }
        };
        r.onclick = () => choose(m.value);
        rows.push(r);
        body.appendChild(r);
      }
    }
    const typed = filter.value.trim();
    if (!rows.length)
      body.appendChild(keeperEl("div", "model-pick-empty", free && typed ? `Enter uses “${typed}” as written` : "No model matches"));
    active = Math.max(0, Math.min(active, rows.length - 1));
    mark();
  };
  filter.oninput = () => {
    active = 0;
    render();
  };
  filter.onkeydown = (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (rows.length) active = (active + (e.key === "ArrowDown" ? 1 : -1) + rows.length) % rows.length;
      mark();
    } else if (e.key === "Enter") {
      e.preventDefault();
      const typed = filter.value.trim();
      if (rows[active]) rows[active].click();
      else if (free && typed) choose(typed);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      close();
      anchor.focus();
    }
  };
  const at = anchor.getBoundingClientRect();
  pop.style.left = `${Math.max(8, Math.min(at.left, window.innerWidth - 420))}px`;
  const below = window.innerHeight - at.bottom;
  if (below < 260 && at.top > below) pop.style.bottom = `${window.innerHeight - at.top + 4}px`;
  else pop.style.top = `${at.bottom + 4}px`;
  document.body.appendChild(pop);
  document.addEventListener("mousedown", outside, true);
  const i = models.findIndex((m) => m.value === current);
  render();
  if (i >= 0) {
    active = Math.max(0, rows.findIndex((r) => r.classList.contains("current")));
    mark();
  }
  filter.focus();
}
