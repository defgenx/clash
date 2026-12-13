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
  if (!v.loaded) filesEl.innerHTML = loaderMarkup("Reading the changes…", { inline: true });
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
  // Outside git there is nothing to compare: only Refresh stays.
  el.classList.toggle("dv-no-repo", !!v.error && DiffView.diffProblem(v.error).kind !== "error");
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
    const p = DiffView.diffProblem(v.error);
    box.innerHTML = `<div class="dv-empty${p.kind === "error" ? " dv-failed" : ""}">${svgIcon(p.icon, 28)}<p>${escapeHtml(p.title)}</p><p class="dim">${escapeHtml(p.detail)}</p></div>`;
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
  pop.innerHTML = `<input type="search" placeholder="Branch, tag or commit…" autocomplete="off" spellcheck="false" /><div class="dv-picker-list">${loaderMarkup("Reading branches and commits…", { inline: true })}</div>`;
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
        <div class="dv-commit-list">${loaderMarkup("Reading the history…", { inline: true })}</div>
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
