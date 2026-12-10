// ── Details panel ───────────────────────────────────────────────

// Session id whose shell is currently built in #details-body. The shell is
// rebuilt only when this changes; refresh cycles just update field values
// in place so #d-out (conversation, subagents, IDE picker…) is never wiped.
let detailsShellFor = null;

function showDetails(sid) {
  state.detailsFor = sid;
  openDetailsPanel("Session");
  renderDetails();
  syncTeamPolling();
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

// Render markdown into an element. DOMPurify is load-bearing, not cosmetic:
// there is no CSP and withGlobalTauri is on, so unsanitized agent-generated
// markdown (plan.md!) could reach window.__TAURI__.core.invoke via an
// injected handler. Everything markdown goes through here.
/// What an agent's own words may not carry into the page (`renderMarkdown`'s
/// `agent`): anything fetched on render, and anything that takes the app's
/// own classes, ids or styles.
const AGENT_MD = {
  FORBID_TAGS: ["style", "form", "input", "button", "img", "picture", "source", "video", "audio", "iframe", "object", "embed", "svg", "math", "link"],
  FORBID_ATTR: ["style", "id", "srcset", "background"],
};

/// `agent`: the text is an agent's reply, which a page or file it read may
/// have written — rendered without images (a URL fetched with no click) and
/// without the app's classes.
function renderMarkdown(el, md, { agent = false } = {}) {
  let html;
  try {
    html = marked.parse(md ?? "", { async: false });
  } catch (e) {
    el.textContent = md ?? "";
    return;
  }
  el.innerHTML = DOMPurify.sanitize(html, agent ? AGENT_MD : { FORBID_TAGS: ["style", "form"] });
  if (agent) {
    // Only a fence's language survives as a class.
    for (const node of el.querySelectorAll("[class]")) {
      const lang = /(?:^|\s)(language-[\w+#-]+)(?:\s|$)/.exec(node.getAttribute("class") || "");
      if (lang && node.tagName === "CODE") node.setAttribute("class", lang[1]);
      else node.removeAttribute("class");
    }
  }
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
      stEl.title = st.detail || "";
    }
    paintDetailsTeam(s);
    paintDetailsResources();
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
        <span class="status-label ${st.cls}" id="d-kv-status" title="${escapeHtml(st.detail || "")}">${st.icon} ${st.label}</span>
        <span class="ins-chip">${escapeHtml(agent)}</span>
        ${s.git_branch ? `<span class="ins-chip" title="Branch">⎇ ${escapeHtml(s.git_branch)}</span>` : ""}
        ${s.source === "Wild" ? `<span class="ins-chip" title="Started outside clash">🌿 Wild</span>` : ""}
      </div>
    </div>
    <div class="ins-actions">
      <button id="d-subs" title="Open its subagents as a tab">⛭<span>Subagents</span></button>
      <button id="d-diff" title="Open its working-tree diff as a tab">±<span>Diff</span></button>
      <button id="d-ide" title="Open the folder in an editor">⌘<span>Open in IDE</span></button>
      <button id="d-browser" title="Open its repository or PR in a browser">↗<span>Browser</span></button>
      <button id="d-ports" title="List the ports its processes listen on">⇆<span>Ports</span></button>
    </div>
    <div class="ins-face hidden" id="d-face" role="radiogroup" aria-label="Show this session as"></div>
    <section class="ins-card team-card hidden" id="d-team"></section>
    <section class="ins-card res-card hidden" id="d-res"></section>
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
  paintDetailsTeam(s);
  paintDetailsResources();
  $("d-browser").onclick = () => showBrowserOpenPicker(s);
  $("d-diff").onclick = () => openDiffTab(s);
  paintFaceSwitch(s.id);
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
