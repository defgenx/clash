#!/usr/bin/env node
// Render the desktop GUI (gui/dist) in Playwright's WebKit against the fake
// backend in gui/harness — no clash process — and take screenshots or check
// every scene. docs/gui-harness.md.
//
//   node scripts/gui-shot.mjs shot [--theme <id>|all] [--layout <id>|all] [--scene <name>|all] [--out <dir>]
//   node scripts/gui-shot.mjs check [--theme <id>|all] [--layout <id>|all]
//   node scripts/gui-shot.mjs serve        # the harness on a local URL, for any browser
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const DIST = path.join(ROOT, "gui", "dist");
const HARNESS = path.join(ROOT, "gui", "harness");
const VIEWPORT = { width: 1440, height: 900 };
const BOOT_TIMEOUT_MS = 20000;
// Long enough for the boot's deferred timers and a scene's first repaint.
const SETTLE_MS = 900;

const TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".json": "application/json",
  ".woff2": "font/woff2",
};
const INJECT = '<script src="/__harness/fixtures.js"></script><script src="/__harness/fake-tauri.js"></script>';

/// Scenes: what to open after boot, run in the page. Each name is a file name.
const SCENES = {
  main: () => {},
  settings: () => openSettings("appearance"),
  inbox: () => openInbox(),
  workflow: () => openWorkflowTab(state.workflows.find((w) => w.slug === "auth-refactor")),
  board: () => openWorkflowBoardTab(),
  // Insights on its Usage tab.
  usage: () => {
    openInsights();
    setInsightsTab("usage");
  },
  // The Skills page on one of yours, and on clash's edited one with its changes.
  skills: () => openSkills("deploy-check"),
  "skills-edited": async () => {
    skillsUi.agent = "omp";
    skillsUi.compare = true;
    await openSkills("clash-plan-review");
  },
  "skills-new": async () => {
    await openSkills();
    newSkillFlow();
  },
  // The New session dialog as it opens, on a picked start mode.
  "new-session-form": async () => {
    showNewSessionModal();
    await new Promise((r) => setTimeout(r, 300));
    document.querySelector('#ns-mode input[value="plan mode"]').click();
  },
  // The New session dialog, its model list open.
  "new-session": async () => {
    showNewSessionModal();
    await new Promise((r) => setTimeout(r, 300));
    document.querySelector("#ns-model-row .model-pick-btn").click();
  },
  // The top bar's right-click menu: what it shows, and the usage pill's figure.
  "topbar-menu": async () => {
    await new Promise((r) => setTimeout(r, 300));
    const bar = document.getElementById("topbar-actions");
    const r = bar.getBoundingClientRect();
    bar.dispatchEvent(new MouseEvent("contextmenu", { clientX: r.right - 260, clientY: r.bottom - 4, bubbles: true }));
  },
  // Usage filtered on two dimensions: the chips of what is kept, a menu open.
  "usage-filtered": async () => {
    openInsights();
    setInsightsTab("usage");
    insightsUsageView.setFilter({ agent: ["omp"], model: ["claude-opus-5-5"] });
    await new Promise((r) => setTimeout(r, 200));
    insightsUsageView.openMenu("model");
  },
  // Usage on one day hour by hour, filtered to the subscription.
  "usage-day": async () => {
    openInsights();
    setInsightsTab("usage");
    insightsUsageView.setFilter({ billing: ["subscription"] });
    insightsUsageView.setRange("day");
  },
  // Usage's live view, its Model filter menu open.
  "usage-live": async () => {
    openInsights();
    setInsightsTab("usage");
    insightsUsageView.setRange("live");
    await new Promise((r) => setTimeout(r, 200));
    insightsUsageView.openMenu("model");
  },
  keepers: () => openKeepersTab(),
  keeper: () => openKeeperTab("ci"),
  // A strip with a short title beside a long one, the short one inactive.
  tabs: () => {
    openViewTab("view:harness-short", "$ zsh", () => {});
    openViewTab("view:harness-long", "A tab whose title is far too long to fit", () => {});
  },
  // An agent session open as its terminal, with its switch to the conversation.
  terminal: () => openSession(state.sessions.find((s) => s.is_running && s.source !== "Wild").id),
  // A session read as its conversation, with a picture in a prompt and one a tool read.
  conversation: () => setSessionFace(state.sessions.find((s) => s.is_running && s.source !== "Wild").id, "conv"),
  // A conversation's picture in the viewer, zoomed in, and its right-click menu.
  "picture-viewer": async () => {
    setSessionFace(state.sessions.find((s) => s.is_running && s.source !== "Wild").id, "conv");
    await new Promise((r) => setTimeout(r, 900));
    document.querySelector(".conv-pic-open").click();
    await new Promise((r) => setTimeout(r, 300));
    const img = document.querySelector(".img-viewer-img");
    const fitted = img.clientWidth;
    document.querySelector('.img-viewer [aria-label^="Zoom in"]').click();
    if (!(img.clientWidth > fitted)) throw new Error("the viewer did not zoom in");
  },
  "picture-menu": async () => {
    setSessionFace(state.sessions.find((s) => s.is_running && s.source !== "Wild").id, "conv");
    await new Promise((r) => setTimeout(r, 900));
    const pic = document.querySelector(".conv-picture-box");
    const r = pic.getBoundingClientRect();
    pic.dispatchEvent(new MouseEvent("contextmenu", { clientX: r.left + 60, clientY: r.top + 40, bubbles: true, cancelable: true }));
    if (!document.querySelector("#context-menu .ctx-item")) throw new Error("no menu on the picture");
  },
  // The conversation while the terminal holds a panel (`/usage`): the bar that leaves it.
  "conversation-panel": async () => {
    const id = state.sessions.find((s) => s.is_running && s.source !== "Wild").id;
    window.HarnessFixtures.panels = { [id]: ["  Settings  Status   Config   Usage   Stats", "", "  Current session", "  ████        8% used"] };
    setSessionFace(id, "conv");
    await new Promise((r) => setTimeout(r, 2600));
    if (!document.querySelector(".conv-panel-bar:not(.hidden) button")) throw new Error("no way out of the open panel");
  },
  // The conversation's model menu, and its effort menu.
  "model-menu": async () => {
    setSessionFace(state.sessions.find((s) => s.is_running && s.source !== "Wild").id, "conv");
    await new Promise((r) => setTimeout(r, 900));
    document.querySelector(".conv-chip.model").click();
    await new Promise((r) => setTimeout(r, 300));
    if (!document.querySelector(".conv-palette:not(.hidden) .conv-pal-row")) throw new Error("the model menu did not stay open");
  },
  "effort-menu": async () => {
    setSessionFace(state.sessions.find((s) => s.is_running && s.source !== "Wild").id, "conv");
    await new Promise((r) => setTimeout(r, 900));
    document.querySelector(".conv-chip.effort").click();
    await new Promise((r) => setTimeout(r, 300));
    if (!document.querySelector(".conv-palette:not(.hidden) .conv-pal-row")) throw new Error("the effort menu did not stay open");
  },
  // The mode chip says the session's mode, and its menu lists the others.
  "mode-menu": async () => {
    setSessionFace(state.sessions.find((s) => s.is_running && s.source !== "Wild").id, "conv");
    await new Promise((r) => setTimeout(r, 900));
    const chip = document.querySelector("button.conv-mode");
    if (chip.textContent.trim() !== "Auto") throw new Error(`the mode chip says ${chip.textContent}`);
    chip.click();
    await new Promise((r) => setTimeout(r, 300));
    if (!document.querySelector(".conv-palette:not(.hidden) .conv-pal-row")) throw new Error("the mode menu did not stay open");
  },
  // Files searching a checkout, a hit open in the editor.
  editor: async () => {
    const F = window.HarnessFixtures.files;
    filesPanel.pinned = true;
    toggleFilesPanel(true);
    setFilesRoot(F.root);
    setFilesMode("search", "listen");
    await new Promise((r) => setTimeout(r, 300));
    filesPanel.selected = hitKey(F.search.hits[3]);
    openSearchHit(F.search.hits[3], true);
    renderFilesPanel();
  },
  // The command palette on a query.
  palette: () => {
    togglePalette();
    const input = document.querySelector("#palette input");
    input.value = "re";
    input.oninput();
  },
  // The search over every past conversation, and what opening a hit shows.
  search: async () => {
    openConversationSearch("retry tunnel");
    await new Promise((r) => setTimeout(r, 700));
    if (!document.querySelector(".conv-find-row mark")) throw new Error("the search shows no marked result");
  },
  // A hit opened: its conversation, searched, on the newest match.
  "search-open": async () => {
    openConversationSearch("light");
    await new Promise((r) => setTimeout(r, 700));
    document.querySelector(".conv-find-row").click();
    await new Promise((r) => setTimeout(r, 1200));
    if (document.querySelector(".conv-search").value !== "light") throw new Error("the conversation is not searched");
  },
  palette: () => {
    togglePalette();
    const input = document.querySelector("#palette input");
    input.value = "tunnel";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    const rows = document.querySelectorAll("#palette .palette-row");
    if (rows.length < 2 || !rows[0].classList.contains("selected")) throw new Error("the palette lists nothing");
  },
  // The "/" menu with saved prompts, and the form that edits one.
  "saved-prompts": async () => {
    setSessionFace(state.sessions.find((s) => s.is_running && s.source !== "Wild").id, "conv");
    await new Promise((r) => setTimeout(r, 900));
    const ta = document.querySelector(".conv-input");
    ta.focus();
    ta.value = "/";
    ta.dispatchEvent(new Event("input", { bubbles: true }));
    await new Promise((r) => setTimeout(r, 500));
    if (document.querySelectorAll(".conv-pal-line").length !== 2) throw new Error("the menu does not list the saved prompts");
  },
  "saved-prompt-form": async () => {
    setSessionFace(state.sessions.find((s) => s.is_running && s.source !== "Wild").id, "conv");
    await new Promise((r) => setTimeout(r, 900));
    const ta = document.querySelector(".conv-input");
    ta.focus();
    ta.value = "/";
    ta.dispatchEvent(new Event("input", { bubbles: true }));
    await new Promise((r) => setTimeout(r, 500));
    document.querySelector(".conv-pal-edit").click();
    await new Promise((r) => setTimeout(r, 200));
    if (!document.querySelector(".conv-prompt-form")) throw new Error("the form did not stay open");
  },
  // A session stopped on its usage limit, offering to go on when it resets.
  "usage-limit": async () => {
    const s = state.sessions.find((x) => x.is_running && x.source !== "Wild");
    const f = window.HarnessFixtures.sessions.find((x) => x.id === s.id);
    Object.assign(f, { status: "Waiting", limit: { message: "You've hit your 5-hour limit", resetsAt: Date.now() + 2 * 3600000 } });
    await refreshSessions();
    setSessionFace(s.id, "conv");
    await new Promise((r) => setTimeout(r, 900));
    if (!document.querySelector(".conv-limit button")) throw new Error("the conversation offers nothing on its usage limit");
  },
  // The keyboard shortcuts sheet.
  shortcuts: () => toggleShortcuts(),
  // A browser tab an agent session is using (`clash browser`).
  "browser-agent": () => {
    const s = state.sessions.find((x) => x.is_running && x.source !== "Wild");
    openBrowserTab("http://localhost:3000/signup", "split");
    const entry = [...state.open.values()].find((e) => e.kind === "browser");
    entry.agent = { session: s.id, op: "click", at: Date.now() };
    paintBrowserAgent(entry);
  },
  // The permission dialog a session's first `clash browser` command raises.
  "browser-ask": () => {
    const s = state.sessions.find((x) => x.is_running && x.source !== "Wild");
    uiChoice(agentAsk(s.id, state.sessions));
  },
  // Settings → General, where `browser.agents` is set.
  "settings-general": () => openSettings("browser.chrome_profile"),
  // Settings → Insights at the daily spending alert.
  "settings-insights": () => openSettings("insights.daily_alert"),
  // Both sidebars at the narrowest their resizers allow.
  narrow: () => {
    for (const [id, w] of [["sidebar", 180], ["sidebar-right", 220]]) {
      const el = document.getElementById(id);
      el.style.width = el.style.minWidth = `${w}px`;
    }
    fitAll();
  },
};

function parseArgs(argv) {
  const [cmd, ...rest] = argv;
  const opts = {};
  for (let i = 0; i < rest.length; i++) {
    const m = /^--(\w+)$/.exec(rest[i]);
    if (!m) fail(`unexpected argument: ${rest[i]}`);
    opts[m[1]] = rest[++i];
    if (opts[m[1]] === undefined) fail(`--${m[1]} needs a value`);
  }
  return { cmd, opts };
}

function fail(msg) {
  console.error(`gui-shot: ${msg}`);
  process.exit(2);
}

async function loadPlaywright() {
  const tries = [];
  if (process.env.PLAYWRIGHT_PATH) {
    const req = createRequire(pathToFileURL(path.join(process.env.PLAYWRIGHT_PATH, "package.json")));
    tries.push(() => req(process.env.PLAYWRIGHT_PATH));
  }
  tries.push(() => import("playwright"), () => import("playwright-core"));
  for (const t of tries) {
    try {
      const pw = await t();
      if (pw.webkit) return pw;
    } catch (_) {
      // next candidate
    }
  }
  fail(
    "Playwright not found: `npm install --prefix ~/.cache/clash-pw playwright && ~/.cache/clash-pw/node_modules/.bin/playwright install webkit`, " +
      "then PLAYWRIGHT_PATH=~/.cache/clash-pw/node_modules/playwright (docs/gui-harness.md)"
  );
}

/// The static server: gui/dist at `/`, gui/harness at `/__harness/`, and the
/// harness scripts injected ahead of index.html's own.
function startServer() {
  const server = http.createServer((req, res) => {
    const url = new URL(req.url, "http://x");
    let rel = decodeURIComponent(url.pathname);
    if (rel === "/") rel = "/index.html";
    const [base, sub] = rel.startsWith("/__harness/") ? [HARNESS, rel.slice(11)] : [DIST, rel.slice(1)];
    const file = path.resolve(base, sub);
    if (!file.startsWith(base + path.sep) || !fs.existsSync(file) || !fs.statSync(file).isFile()) {
      res.writeHead(404).end("not found");
      return;
    }
    let body = fs.readFileSync(file);
    if (file === path.join(DIST, "index.html")) {
      body = body.toString("utf8").replace(/<script\b/, `${INJECT}\n  <script`);
    }
    res.writeHead(200, { "content-type": TYPES[path.extname(file)] || "application/octet-stream" });
    res.end(body);
  });
  return new Promise((resolve) =>
    server.listen(0, "127.0.0.1", () => resolve({ server, base: `http://127.0.0.1:${server.address().port}` }))
  );
}

/// One booted window: a fresh page per scene, so no scene leaks into the next.
async function bootPage(browser, base, { theme, layout }) {
  const page = await browser.newPage({ viewport: VIEWPORT });
  const errors = [];
  // Uncaught errors and unhandled rejections both arrive here.
  page.on("pageerror", (e) => errors.push(`page error: ${e.message}`));
  const qs = new URLSearchParams({ theme, layout });
  await page.goto(`${base}/index.html?${qs}`);
  try {
    await page.waitForFunction(
      () => window.__HARNESS__.log.some((l) => l.startsWith("frontend booted:")),
      null,
      { timeout: BOOT_TIMEOUT_MS }
    );
  } catch (_) {
    errors.push("no `frontend booted:` line — the boot did not finish");
  }
  return { page, errors };
}

/// Visible buttons that look like the browser's own: the same appearance,
/// background and border as a bare <button> in a shadow root, where no app rule
/// reaches but the page's inherited color-scheme still does.
async function unstyledButtons(page) {
  return page.evaluate(() => {
    const look = (b) => {
      const cs = getComputedStyle(b);
      return [cs.appearance, cs.backgroundColor, cs.backgroundImage, cs.borderTopWidth, cs.borderTopStyle, cs.borderTopColor].join("|");
    };
    const host = document.body.appendChild(document.createElement("div"));
    host.attachShadow({ mode: "open" }).innerHTML = "<button>x</button>";
    const bare = look(host.shadowRoot.firstChild);
    host.remove();
    const describe = (b) => {
      const cls = b.getAttribute("class");
      const where = b.id ? `#${b.id}` : cls ? `button.${cls.trim().split(/\s+/).join(".")}` : "button";
      const parent = b.parentElement;
      const p = parent.id ? `#${parent.id}` : parent.className ? `.${String(parent.className).split(/\s+/)[0]}` : parent.tagName.toLowerCase();
      return `${where} in ${p} "${(b.textContent || b.title || "").trim().slice(0, 40)}"`;
    };
    return [...document.querySelectorAll("button")]
      .filter((b) => {
        const r = b.getBoundingClientRect();
        return r.width > 0 && r.height > 0 && b.checkVisibility({ visibilityProperty: true, opacityProperty: true });
      })
      .filter((b) => look(b) === bare)
      .map(describe);
  });
}

/// Visible elements that stick out of their sidebar with nothing between them
/// and it to clip them — content painted over the panes.
async function spills(page) {
  return page.evaluate(() => {
    const out = [];
    for (const bar of document.querySelectorAll("#sidebar, #sidebar-right")) {
      const edge = bar.getBoundingClientRect();
      if (!edge.width || !bar.checkVisibility()) continue;
      const clipped = (el) => {
        for (let a = el.parentElement; a && a !== bar; a = a.parentElement)
          if (getComputedStyle(a).overflowX !== "visible") return true;
        return false;
      };
      for (const el of bar.querySelectorAll("*")) {
        const r = el.getBoundingClientRect();
        if (!r.width || !r.height || !el.checkVisibility({ visibilityProperty: true })) continue;
        if (r.right <= edge.right + 1 && r.left >= edge.left - 1) continue;
        if (clipped(el)) continue;
        const where = el.id ? `#${el.id}` : `${el.tagName.toLowerCase()}.${String(el.getAttribute("class") || "").trim().split(/\s+/).join(".")}`;
        out.push(`${where} spills out of #${bar.id} by ${Math.round(Math.max(r.right - edge.right, edge.left - r.left))}px`);
      }
    }
    return out;
  });
}

/// Tabs whose ⋯ and ✕ overlap or leave the tab, checked on each tab hovered
/// (the hover is what shows an inactive tab's ⋯).
async function tabClashes(page) {
  const out = [];
  // Under a dialog no tab can be hovered; the scene without it checks them.
  if (await page.locator(".dialog-backdrop").count()) return out;
  const tabs = page.locator("#tabs .tab:not(.new-tab)");
  const count = await tabs.count();
  for (let i = 0; i < count; i++) {
    const tab = tabs.nth(i);
    if (!(await tab.isVisible())) continue;
    await tab.hover();
    const bad = await tab.evaluate((t) => {
      const box = (sel) => {
        const el = t.querySelector(sel);
        const r = el && el.getBoundingClientRect();
        return r && r.width ? r : null;
      };
      const tr = t.getBoundingClientRect();
      const more = box(".tab-more");
      const close = box(".close");
      const name = t.querySelector(".tab-label")?.textContent || "";
      const issues = [];
      if (more && close && more.right > close.left + 0.5 && close.right > more.left + 0.5) issues.push("⋯ overlaps ✕");
      for (const [what, r] of [["⋯", more], ["✕", close]])
        if (r && (r.left < tr.left - 0.5 || r.right > tr.right + 0.5)) issues.push(`${what} is outside the tab`);
      return issues.map((x) => `tab "${name}": ${x}`);
    });
    out.push(...bad);
  }
  return out;
}

async function renderScene(browser, base, { theme, layout, scene }) {
  const booted = await bootPage(browser, base, { theme, layout });
  if (!booted.errors.length) {
    try {
      await booted.page.evaluate(`(${SCENES[scene].toString()})()`);
    } catch (e) {
      booted.errors.push(`scene ${scene}: ${e.message}`);
    }
    await booted.page.waitForTimeout(SETTLE_MS);
  }
  return booted;
}

/// The themes and layouts the app ships, read from the app itself.
async function catalogueOf(browser, base) {
  const { page } = await bootPage(browser, base, { theme: "clash-dark", layout: "classic" });
  const out = await page.evaluate(() => ({
    themes: Object.entries(THEMES).map(([id, t]) => ({ id, dark: !!t.dark })),
    layouts: SidebarLayout.LAYOUTS.map((l) => l.id),
  }));
  await page.close();
  return out;
}

function pick(value, all, what) {
  if (!value) return null;
  if (value === "all") return all;
  if (!all.includes(value)) fail(`unknown ${what} "${value}" — one of: ${all.join(", ")}, all`);
  return [value];
}

async function shot(browser, base, opts, catalogue) {
  const themes = pick(opts.theme, catalogue.themes.map((t) => t.id), "theme") || ["clash-dark"];
  const layouts = pick(opts.layout, catalogue.layouts, "layout") || ["classic"];
  const scenes = pick(opts.scene, Object.keys(SCENES), "scene") || ["main"];
  const out = path.resolve(opts.out || "gui-shots");
  fs.mkdirSync(out, { recursive: true });
  for (const theme of themes)
    for (const layout of layouts)
      for (const scene of scenes) {
        const { page, errors } = await renderScene(browser, base, { theme, layout, scene });
        const file = path.join(out, `${theme}--${layout}--${scene}.png`);
        await page.screenshot({ path: file });
        await page.close();
        console.log(`${file}${errors.length ? `  (${errors.join("; ")})` : ""}`);
      }
}

async function check(browser, base, opts, catalogue) {
  const dark = catalogue.themes.find((t) => t.dark).id;
  const light = catalogue.themes.find((t) => !t.dark).id;
  const themes = pick(opts.theme, catalogue.themes.map((t) => t.id), "theme") || [dark, light];
  const layouts = pick(opts.layout, catalogue.layouts, "layout") || ["classic"];
  const problems = [];
  const unknown = new Set();
  for (const theme of themes)
    for (const layout of layouts)
      for (const scene of Object.keys(SCENES)) {
        const where = `${theme} / ${layout} / ${scene}`;
        const { page, errors } = await renderScene(browser, base, { theme, layout, scene });
        for (const e of errors) problems.push(`${where}: ${e}`);
        for (const b of await unstyledButtons(page)) problems.push(`${where}: unstyled button ${b}`);
        for (const s of await spills(page)) problems.push(`${where}: ${s}`);
        for (const s of await tabClashes(page)) problems.push(`${where}: ${s}`);
        // Settings is many pages behind one scene: every page gets looked at.
        if (scene === "settings")
          for (const id of await page.evaluate(() => settingsPages().map((p) => p.id))) {
            await page.evaluate((id) => showSettingsTab(id), id);
            await page.waitForTimeout(150);
            for (const b of await unstyledButtons(page)) problems.push(`${where} › ${id}: unstyled button ${b}`);
          }
        for (const c of await page.evaluate(() => [...window.__HARNESS__.unknown])) unknown.add(c);
        await page.close();
        console.log(`checked ${where}`);
      }
  if (unknown.size) console.log(`\ncommands the fake answered with null: ${[...unknown].sort().join(", ")}`);
  if (problems.length) {
    console.error(`\n${problems.length} problem(s):\n  ${problems.join("\n  ")}`);
    return 1;
  }
  console.log("\ncheck passed");
  return 0;
}

const { cmd, opts } = parseArgs(process.argv.slice(2));
if (!["shot", "check", "serve"].includes(cmd)) fail("usage: gui-shot.mjs shot|check|serve [--theme id|all] [--layout id|all] [--scene name|all] [--out dir]");
if (cmd === "serve") {
  const { base } = await startServer();
  console.log(`${base}/index.html?theme=clash-dark&layout=classic   (Ctrl+C to stop)`);
} else {
  const { webkit } = await loadPlaywright();
  const { server, base } = await startServer();
  const browser = await webkit.launch();
  let code = 0;
  try {
    const catalogue = await catalogueOf(browser, base);
    if (cmd === "shot") await shot(browser, base, opts, catalogue);
    else code = await check(browser, base, opts, catalogue);
  } finally {
    await browser.close();
    server.close();
  }
  process.exit(code);
}
