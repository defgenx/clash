// The phone remote page (docs/remote.md): the desktop's inbox, sessions and
// workflow decisions as a phone app, painted with the desktop's own look.
// Decisions live in remote-model.js, attention.js (the inbox),
// status-info.js and wf-decisions.js — the same modules the desktop runs.
(function () {
  "use strict";

  const $ = (id) => document.getElementById(id);
  const store = (() => {
    try {
      return window.localStorage;
    } catch (_) {
      return null;
    }
  })();

  /// This page's own random id, sent with a pairing code so the desktop can hold
  /// off a device that guesses (`pair_guard`). Not a secret, not a token.
  function deviceId() {
    const key = "clash-remote-device";
    let id = store && store.getItem(key);
    if (!id || !/^[A-Za-z0-9-]{8,64}$/.test(id)) {
      const bytes = new Uint8Array(16);
      crypto.getRandomValues(bytes);
      id = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
      try {
        if (store) store.setItem(key, id);
      } catch (_) {}
    }
    return id;
  }

  let machines = loadInstances(store);
  const polls = new Map(); // url → poll record
  let selected = null; // url
  let data = null; // { url, sessions, workflows, workspaces, allow, at } of the selected machine
  let lookKey = ""; // the last look applied, as JSON
  let termLook = null; // the desktop terminal's palette and font
  let backdropLive = false; // the desktop's animated theme follows its agents
  const backdrop = Backdrop.create(document);
  // inbox | sessions | workflows | new | pairing | { kind: "session", id } | { kind: "item", key }
  let view = { kind: "inbox" };
  let tab = "inbox"; // the tab a session or item was opened from: Back returns there
  const inboxFilter = { filter: "all", query: "" };
  let sessionQuery = "";
  let wsPick = null; // the workspace shown: null = the desktop's own, -1 = all
  let pairingAnother = false; // the pairing screen, asked for from the drawer

  // Pairing goes by code. A token in the address (an old pairing link) is
  // not adopted, only dropped from the bar so history doesn't keep it.
  if (/token=/.test(location.hash)) {
    try {
      history.replaceState(null, "", location.pathname);
    } catch (_) {}
  }
  // What a notification's tap opens (`openFromHash`), on this page's own machine.
  let pendingOpen = openFromHash(location.hash);
  if (pendingOpen) {
    try {
      history.replaceState(null, "", location.pathname);
    } catch (_) {}
    if (machines.some((x) => x.url === location.origin)) selected = location.origin;
  }
  if (!selected && machines.length) selected = machines[0].url;

  // ── The page as an app (docs/remote.md → An app on the home screen) ──
  const TAB_KEY = "clash-remote-tab";
  const INSTALL_KEY = "clash-remote-install-dismissed";
  let installPrompt = null; // the browser's install dialog, held until asked for
  function appFacts() {
    const ua = navigator.userAgent || "";
    const touch = "ontouchend" in document;
    return {
      standalone: navigator.standalone === true || matchMedia("(display-mode: standalone), (display-mode: fullscreen)").matches,
      ios: /iPhone|iPad|iPod/.test(ua) || (/Macintosh/.test(ua) && touch),
      macSafari: /Macintosh/.test(ua) && !touch && /Safari\//.test(ua) && !/Chrome|Chromium|Edg|Firefox/.test(ua),
      canPrompt: !!installPrompt,
    };
  }
  document.body.classList.toggle("r-installed", appFacts().standalone);
  // A home-screen shortcut names a tab; an installed app reopens where it was.
  {
    const named = tabFromHash(location.hash);
    if (named) {
      try {
        history.replaceState(null, "", location.pathname);
      } catch (_) {}
    }
    const kept = appFacts().standalone && store ? store.getItem(TAB_KEY) : null;
    const first = named || (!pendingOpen && APP_TABS.includes(kept) ? kept : null);
    if (first) {
      tab = first;
      view = { kind: first };
    }
  }
  window.addEventListener("beforeinstallprompt", (e) => {
    e.preventDefault();
    installPrompt = e;
    renderInstall();
  });
  window.addEventListener("appinstalled", () => {
    installPrompt = null;
    renderInstall();
  });
  async function installNow() {
    const p = installPrompt;
    if (!p) return;
    installPrompt = null;
    p.prompt();
    try {
      await p.userChoice;
    } catch (_) {}
    renderInstall();
  }
  /// The install block: `banner` (dismissible, at the top of a list) or the
  /// drawer's card, which stays.
  function installBlock(v, banner) {
    const block = el("div", banner ? "r-install" : "r-push");
    const head = el("div", "r-push-head r-install-head");
    head.append(el("span", null, "📱 Get the app"));
    if (banner) {
      const close = button("✕", "icon-btn r-install-x", () => {
        try {
          if (store) store.setItem(INSTALL_KEY, "1");
        } catch (_) {}
        renderInstall();
      });
      close.setAttribute("aria-label", "Not now");
      head.append(close);
    }
    const text = el("div", "r-push-text", v.text);
    const row = el("div", "r-push-actions");
    if (v.offer === "prompt") row.append(button("Install", "r-btn sm", installNow));
    block.append(head, text);
    if (row.childNodes.length) block.append(row);
    return block;
  }
  function renderInstall() {
    const box = $("r-install");
    if (!box) return;
    const v = appView(appFacts());
    const dismissed = !!(store && store.getItem(INSTALL_KEY));
    const show = v.offer && !dismissed && !isDeep(view);
    box.replaceChildren();
    box.classList.toggle("hidden", !show);
    if (show) box.append(installBlock(v, true));
    if (document.body.classList.contains("drawer-open")) renderDrawer();
  }

  const current = () => machines.find((x) => x.url === selected);
  const buzz = (ms = 8) => {
    try {
      if (navigator.vibrate) navigator.vibrate(ms);
    } catch (_) {}
  };

  /// One request to `machine`; `signal` (optional) abandons it early.
  async function call(machine, path, body, timeoutMs = 4000, signal) {
    const ctl = new AbortController();
    const timer = setTimeout(() => ctl.abort(), timeoutMs);
    const give = () => ctl.abort();
    if (signal) signal.aborted ? give() : signal.addEventListener("abort", give, { once: true });
    try {
      // ngrok's free tier answers a browser's request with a warning page
      // unless it carries this header.
      const headers = { Authorization: `Bearer ${machine.token}`, "ngrok-skip-browser-warning": "1" };
      if (body !== undefined) headers["Content-Type"] = "application/json";
      const res = await fetch(machine.url + path, {
        method: body === undefined ? "GET" : "POST",
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
        cache: "no-store",
        signal: ctl.signal,
      });
      if (res.status === 401) return { unauthorized: true, status: 401 };
      // The refusal text (a 409 says why); shown as text, never markup.
      if (!res.ok) return { error: `HTTP ${res.status}`, status: res.status, message: await refusal(res) };
      if (res.status === 204) return { ok: true, body: null };
      return { ok: true, body: await res.json() };
    } catch (e) {
      if (signal && signal.aborted) return { error: "abandoned", abandoned: true };
      return { error: e && e.name === "AbortError" ? "timed out" : "no answer" };
    } finally {
      clearTimeout(timer);
      if (signal) signal.removeEventListener("abort", give);
    }
  }

  async function refusal(res) {
    try {
      return (await res.text()).slice(0, 300);
    } catch (_) {
      return "";
    }
  }

  /// A text GET (an item's markdown), capped.
  async function callText(machine, path, timeoutMs = 8000) {
    const ctl = new AbortController();
    const timer = setTimeout(() => ctl.abort(), timeoutMs);
    try {
      const res = await fetch(machine.url + path, {
        headers: { Authorization: `Bearer ${machine.token}`, "ngrok-skip-browser-warning": "1" },
        cache: "no-store",
        signal: ctl.signal,
      });
      if (!res.ok) return { error: `HTTP ${res.status}`, status: res.status };
      return { ok: true, text: (await res.text()).slice(0, 400000) };
    } catch (e) {
      return { error: e && e.name === "AbortError" ? "timed out" : "no answer" };
    } finally {
      clearTimeout(timer);
    }
  }

  async function pollOne(machine) {
    const r = await call(machine, "/api/status");
    const result = r.ok ? { ok: true, status: r.body } : r;
    polls.set(machine.url, recordPoll(polls.get(machine.url), result, Date.now()));
  }

  /// The version of the clash this page came from, as it first answered.
  let servedVersion = "";
  /// clash was updated under an open page: load its new code, once nothing
  /// is being typed. Only the clash that served the page counts.
  function reloadIfStale(m, status) {
    if (m.url !== location.origin || !status || status.closed) return;
    if (!servedVersion) servedVersion = typeof status.version === "string" ? status.version : "";
    if (!pageStale(servedVersion, status)) return;
    const at = document.activeElement;
    if (at && ["INPUT", "TEXTAREA"].includes(at.tagName) && at.value) return;
    location.reload();
  }

  /// Fold one `/api/state` answer of machine `m` into what the page shows.
  function applyState(m, r) {
    if (!r.ok) {
      polls.set(m.url, recordPoll(polls.get(m.url), r, Date.now()));
      return;
    }
    polls.set(m.url, recordPoll(polls.get(m.url), { ok: true, status: r.body.status }, Date.now()));
    reloadIfStale(m, r.body.status);
    setAgents(r.body.agents);
    data = {
      url: m.url,
      sessions: Array.isArray(r.body.sessions) ? r.body.sessions : [],
      workflows: Array.isArray(r.body.workflows) ? r.body.workflows : [],
      workspaces: r.body.workspaces || null,
      // Rows the desktop hides as read; null from a clash that does not say.
      read: Array.isArray(r.body.read) ? r.body.read.filter((k) => typeof k === "string") : null,
      insights: remoteInsights(r.body.insights),
      suggestions: remoteSuggestions(r.body.suggestions),
      usageDays: Number.isInteger(r.body.usageDays) && r.body.usageDays > 0 ? r.body.usageDays : 14,
      // `sessions.default_cwd`: the folder a new session starts in.
      defaultCwd: typeof r.body.defaultCwd === "string" ? r.body.defaultCwd.trim() : "",
      allow: r.body.allow || { actions: false, control: false },
      hash: typeof r.body.hash === "string" && /^[0-9a-f]{1,32}$/.test(r.body.hash) ? r.body.hash : "",
      at: Date.now(),
    };
    openPending();
  }

  /// Open what a notification named, once this machine's lists hold it.
  function openPending() {
    const p = pendingOpen;
    if (!p || !data || data.url !== location.origin || selected !== location.origin) return;
    const here = {
      session: () => data.sessions.some((x) => x.id === p.id),
      item: () => data.workflows.some((x) => `${x.project}/${x.slug}` === p.key),
      keeper: () => keeperViews().some((x) => x.keeper.id === p.id),
    }[p.kind]();
    if (!here) return;
    pendingOpen = null;
    setTimeout(() => (p.kind === "keeper" ? openKeeper(p.id, "needs") : open(p)), 0);
  }

  async function pollSelected() {
    const m = current();
    if (!m) return;
    const [r, look] = await Promise.all([call(m, "/api/state"), call(m, "/api/appearance")]);
    if (m.url !== selected) return;
    if (look.ok) applyLook(look.body);
    applyState(m, r);
  }

  /// The selected machine's lists, live: each request names the state shown
  /// and the machine answers as soon as it changes, so a status flips on the
  /// phone when it flips on the desktop. One loop; `watchState()` restarts it.
  let stateSeq = 0;
  function watchState() {
    stateSeq += 1;
    stateLoop(stateSeq);
  }
  async function stateLoop(seq) {
    while (seq === stateSeq) {
      const m = current();
      if (!m || document.visibilityState !== "visible") {
        await sleep(1000);
        continue;
      }
      const held = data && data.url === m.url && data.hash;
      const r = await call(m, `/api/state${held ? `?after=${data.hash}&wait=12` : ""}`, undefined, held ? 16000 : 6000);
      if (seq !== stateSeq) return;
      if (m.url !== selected) continue;
      const before = data && data.hash;
      applyState(m, r);
      if (!r.ok || !data || data.hash !== before || !held) render();
      // An older clash answers at once and without a hash: poll it instead.
      if (!r.ok) await sleep(2000);
      else if (!data.hash) await sleep(REMOTE_POLL_MS);
    }
  }

  /// The other machines' status and the selected one's look, every few
  /// seconds; `tick()` is also the "refresh now" after an action.
  async function tick() {
    await Promise.all(machines.filter((m) => m.url !== selected).map(pollOne));
    await pollSelected();
    await pollKeepers();
    render();
  }
  async function lookTick() {
    const m = current();
    await Promise.all(machines.filter((x) => x.url !== selected).map(pollOne));
    if (m) {
      const look = await call(m, "/api/appearance");
      if (look.ok && m.url === selected) applyLook(look.body);
    }
    await pollKeepers();
    renderDrawer();
    renderView(false);
  }

  // ── The desktop's look ──────────────────────────────────────────────

  /// Paint the page with the selected machine's theme, exactly as its window
  /// shows it: the same custom properties on the same stylesheet.
  function applyLook(look) {
    const key = JSON.stringify(look || {});
    if (key === lookKey) return;
    lookKey = key;
    const root = document.documentElement;
    for (const [k, v] of lookVars(look)) root.style.setProperty(k, v);
    root.classList.toggle("theme-light", !!(look && look.light));
    const bar = getComputedStyle(root).getPropertyValue("--bg-sidebar").trim();
    if (bar) $("theme-color").setAttribute("content", bar);
    termLook = (look && look.terminal) || null;
    const fx = look && look.vars && look.vars["--fx-back"];
    backdropLive = !!(look && look.backdropLive) && !!fx && fx !== "none";
    syncBackdrop();
    if (term) {
      dropTerminal();
      if (view.kind === "session") renderSession();
    }
  }

  // ── Building blocks: the desktop's own markup ───────────────────────

  function el(tag, cls, text) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  }

  function button(label, cls, onclick) {
    const b = el("button", cls || "r-btn", label);
    b.type = "button";
    if (onclick) b.onclick = onclick;
    return b;
  }

  let toastTimer = null;
  function flash(text) {
    const t = $("gui-toast");
    t.textContent = text;
    t.classList.add("show");
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => t.classList.remove("show"), 2200);
  }

  /// A session row, as the desktop's sidebar builds it.
  /// The desktop's crew row (sessionItem): the agent's orb, its name, where
  /// it stands in a sentence and how long since it moved, then the facts.
  function sessionRow(s) {
    const line = sessionLine(s);
    const move = moveOf(s);
    const needs = line.tone === "ask" || line.tone === "err";
    const item = el("div", `session-item crew tone-${line.tone} move-${move}${needs ? " needs" : ""}`);
    if (move === "you") item.style.setProperty("--heat", String(heatOf(s.last_modified)));
    item.append(el("span", "row-mark"));
    const badge = agentBadge(s.agent);
    const meta = el("div", "session-meta");
    const name = el("div", "session-name", displayName(s));
    if (showsAgent(s.agent)) {
      const tag = el("span", "agent-tag", badge.short);
      tag.title = badge.title;
      name.append(tag);
    }
    meta.append(name);
    const say = el("div", "row-say");
    say.append(el("b", "row-verb", line.say));
    if (line.more) say.append(el("span", "row-more", `· ${line.more}`));
    const st = statusInfo(s);
    if (st.detail) say.title = st.detail;
    meta.append(say);
    const sub = el("div", "session-sub");
    const mates = Number(s.teammates) || 0;
    if (mates > 0) sub.append(teamChip(mates));
    if (s.git_branch) sub.append(el("span", "branch", s.git_branch));
    if (sub.childNodes.length) meta.append(sub);
    item.append(meta, el("span", "row-ago", shortAgo(s.last_modified)));
    if (view.kind === "session" && view.id === s.id) item.classList.add("selected");
    item.onclick = () => open({ kind: "session", id: s.id });
    return item;
  }

  /// The desktop row's team chip (teamCountChip): the people icon and how
  /// many teammates the lead has. Built as nodes, like everything here.
  function teamChip(n) {
    const chip = el("span", "team-chip");
    chip.title = `Leads a team of ${n} teammate${n === 1 ? "" : "s"}`;
    const NS = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(NS, "svg");
    const attrs = { viewBox: "0 0 24 24", width: "10", height: "10", fill: "none", stroke: "currentColor", "stroke-width": "2", "stroke-linecap": "round", "stroke-linejoin": "round", "aria-hidden": "true" };
    for (const [k, v] of Object.entries(attrs)) svg.setAttribute(k, v);
    for (const d of ["M17 21v-2a4 4 0 0 0-4-4H5a4 4 0 0 0-4 4v2", "M23 21v-2a4 4 0 0 0-3-3.87", "M16 3.13a4 4 0 0 1 0 7.75"]) {
      const path = document.createElementNS(NS, "path");
      path.setAttribute("d", d);
      svg.appendChild(path);
    }
    const head = document.createElementNS(NS, "circle");
    for (const [k, v] of Object.entries({ cx: "9", cy: "7", r: "4" })) head.setAttribute(k, v);
    svg.appendChild(head);
    chip.append(svg, document.createTextNode(String(n)));
    return chip;
  }

  // ── Navigation ──────────────────────────────────────────────────────

  const isTab = (k) => APP_TABS.includes(k);
  const isDeep = (v) => v.kind === "session" || v.kind === "item";
  // A tablet (or a wide window, tall enough): the list and what is open from
  // it side by side, so a tab changes the list and leaves the open one. The
  // tab bar is a rail on the left on a wider set of screens. Both queries
  // are also index.html's.
  const wideQuery = window.matchMedia("(min-width: 900px) and (min-height: 561px)");
  const wide = () => wideQuery.matches;
  const railQuery = window.matchMedia("(min-width: 900px), (min-width: 600px) and (max-height: 560px)");
  const selectedKey = () => (view.kind === "session" ? `s:${view.id}` : view.kind === "item" ? `i:${view.key}` : "");

  /// Go to a tab, or open a session/item over (on a tablet: beside) it.
  function open(next) {
    pairingAnother = false;
    document.body.classList.remove("drawer-open");
    closeSheet();
    buzz(5);
    if (isTab(next.kind)) {
      tab = next.kind;
      try {
        if (store) store.setItem(TAB_KEY, tab);
      } catch (_) {}
      if (tab === "keepers") pollKeepers().then(() => renderView(false));
      if (wide() && isDeep(view)) {
        renderView(false, true);
        return;
      }
    }
    go(next);
  }

  function go(next) {
    if (view.kind === "session" && (next.kind !== "session" || next.id !== view.id)) releaseFit();
    view = next;
    // Another session's screen is never shown as this one's.
    screen = null;
    renderView(true);
    if (next.kind === "session") startScreen();
    else stopScreen();
  }

  /// Look at another machine (or none): its inbox, from scratch.
  function switchTo(url) {
    selected = url;
    // Another machine's figures are read from scratch.
    if (usageView) usageView.stop();
    usageView = null;
    data = null;
    lookKey = "";
    wsPick = null;
    tab = "inbox";
    pairingAnother = false;
    document.body.classList.remove("drawer-open");
    closeSheet();
    go({ kind: "inbox" });
    tick();
    watchState();
  }

  /// Close what is open: back to where it was opened from.
  const back = () => go(view.from || { kind: tab });

  // ── The whole page ──────────────────────────────────────────────────

  /// Is there a machine this device may talk to? Otherwise the page is the
  /// pairing screen — and once paired, no pairing form shows anywhere.
  function pairedHere() {
    const m = current();
    if (!m) return false;
    const v = instanceView(m, polls.get(m.url), Date.now());
    return v.state !== "unpaired";
  }

  function render() {
    renderDrawer();
    renderChrome();
    renderView(false);
    syncBackdrop();
  }

  /// The backdrop's tempo from the selected machine's sessions, as its window shows it.
  function syncBackdrop() {
    const live = backdropLive && data && data.url === selected;
    backdrop.update(live ? Backdrop.backdropMood(data.sessions) : null);
    backdrop.refresh();
  }

  function rows() {
    if (!data || data.url !== selected) return [];
    return attentionRows({ sessions: data.sessions, workflows: data.workflows, insights: data.insights, keepers: keeperInboxRows(keeperViews(), Date.now()) });
  }

  function renderDrawer() {
    const now = Date.now();
    const box = $("r-machines");
    box.replaceChildren();
    for (const m of machines) {
      const v = instanceView(m, polls.get(m.url), now);
      const card = el("div", `mx-card mx-${v.state}${v.url === selected ? " r-selected" : ""}`);
      const chip = { connected: "wf-done", reconnecting: "wf-active", checking: "wf-active", closed: "" }[v.state] ?? "mx-lost";
      const top = el("div", "mx-top");
      top.append(el("span", "mx-name", v.name), el("span", `wf-chip ${chip}`, v.state));
      if (v.needsYou != null) top.append(el("span", `mx-needs${v.needsYou ? " hot" : ""}`, `${v.needsYou} need you`));
      const forget = button("Forget", "mx-forget", (e) => {
        e.stopPropagation();
        machines = removeInstance(machines, v.url);
        saveInstances(store, machines);
        polls.delete(v.url);
        if (selected === v.url) selected = machines.length ? machines[0].url : null;
        switchTo(selected);
      });
      top.append(forget);
      card.append(top, el("div", "mx-detail", v.detail));
      if (v.facts.length) card.append(el("div", "mx-facts", v.facts.join(" · ")));
      card.onclick = () => {
        if (selected === v.url) {
          document.body.classList.remove("drawer-open");
          return;
        }
        switchTo(v.url);
      };
      box.append(card);
    }
    const note = $("r-side-note");
    note.replaceChildren();
    if (machines.length) {
      note.append(document.createTextNode(pairedHere() ? "✓ This device is paired." : ""));
      const another = button("＋ Pair another machine", "r-btn ghost sm r-side-link", () => {
        pairingAnother = true;
        view = { kind: "pairing" };
        document.body.classList.remove("drawer-open");
        renderView(true);
      });
      note.append(another);
      const app = appView(appFacts());
      if (app.offer) note.append(installBlock(app, false));
      renderPush(note);
    }
  }

  // ── Notifications (Web Push, docs/remote.md → Notifications) ──────────
  // Only the machine serving this page can notify it: a subscription is
  // bound to one origin's service worker and one machine's key.

  let pushInfo = null; // the page's own machine's GET /api/push
  let pushBusy = false;
  const ownMachine = () => machines.find((x) => x.url === location.origin);

  function pushFacts() {
    const ua = navigator.userAgent || "";
    return {
      here: !!ownMachine(),
      secure: !!window.isSecureContext,
      worker: "serviceWorker" in navigator,
      push: "PushManager" in window,
      ios: /iPhone|iPad|iPod/.test(ua),
      standalone: navigator.standalone === true || matchMedia("(display-mode: standalone)").matches,
      permission: "Notification" in window ? Notification.permission : "default",
      server: pushInfo,
    };
  }

  async function refreshPush() {
    const m = ownMachine();
    if (!m) return;
    const r = await call(m, "/api/push");
    pushInfo = r.ok && r.body ? r.body : null;
    if (document.body.classList.contains("drawer-open")) renderDrawer();
  }

  async function pushRegistration() {
    await navigator.serviceWorker.register("sw.js", { scope: "./" });
    return navigator.serviceWorker.ready;
  }

  async function pushOn() {
    const m = ownMachine();
    if ((await Notification.requestPermission()) !== "granted") return "Notifications were not allowed.";
    const reg = await pushRegistration();
    const old = await reg.pushManager.getSubscription();
    if (old) await old.unsubscribe();
    const sub = await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: keyBytes(pushInfo.key) });
    const r = await call(m, "/api/push/subscribe", sub.toJSON());
    return r.ok ? "" : r.message || r.error;
  }

  async function pushOff() {
    const reg = await navigator.serviceWorker.getRegistration("./");
    const sub = reg && (await reg.pushManager.getSubscription());
    if (sub) await sub.unsubscribe();
    const r = await call(ownMachine(), "/api/push/unsubscribe", {});
    return r.ok ? "" : r.message || r.error;
  }

  function renderPush(box) {
    const v = pushView(pushFacts());
    if (!v) return;
    const block = el("div", "r-push");
    block.append(el("div", "r-push-head", "🔔 Notifications"), el("div", "r-push-text", v.text));
    const act = async (fn, done) => {
      if (pushBusy) return;
      pushBusy = true;
      let why;
      try {
        why = await fn();
      } catch (e) {
        why = (e && e.message) || "it did not work";
      }
      pushBusy = false;
      flash(why ? `Notifications: ${why}` : done);
      await refreshPush();
    };
    const row = el("div", "r-push-actions");
    if (v.action === "on") row.append(button("Turn on", "r-btn sm", () => act(pushOn, "Notifications on")));
    if (v.action === "off") {
      row.append(
        button("Send a test", "r-btn ghost sm", () =>
          act(async () => {
            const r = await call(ownMachine(), "/api/push/test", {}, 15000);
            return r.ok ? "" : r.message || r.error;
          }, "Test sent")
        ),
        button("Turn off", "r-btn ghost sm", () => act(pushOff, "Notifications off"))
      );
    }
    if (row.childNodes.length) block.append(row);
    box.append(block);
  }

  if ("serviceWorker" in navigator) {
    navigator.serviceWorker.addEventListener("message", (e) => {
      const hash = e.data && typeof e.data.clashOpen === "string" ? new URL(e.data.clashOpen).hash : "";
      const named = tabFromHash(hash);
      if (named) return open({ kind: named });
      const to = openFromHash(hash);
      if (!to) return;
      pendingOpen = to;
      if (selected !== location.origin && ownMachine()) return switchTo(location.origin);
      openPending();
      // Newer than the lists held: the next answer opens it.
      if (pendingOpen) tick();
    });
  }

  /// Asks a closed machine's helper to open clash; the next poll finds it.
  async function startClosed(m, name, btn) {
    btn.disabled = true;
    const r = await call(m, "/api/launch", {});
    if (r.ok) flash(`Starting clash on ${name}…`);
    else flash(r.message || `Could not start clash (${r.error}).`);
    btn.disabled = false;
  }

  /// Top bar, tab bar and badges: where you are, and what waits on you.
  /// The tabs a phone's bar folds under More (the rail shows them itself).
  const MORE_TABS = [
    { tab: "keepers", ico: "◎", label: "Keepers", sub: "Standing jobs and what they found", badge: "r-badge-keepers" },
    { tab: "insights", ico: "✦", label: "Insights", sub: "Usage, and what to automate" },
  ];
  function renderChrome() {
    const m = current();
    const v = m ? instanceView(m, polls.get(selected), Date.now()) : null;
    const ind = connectionIndicator(v);
    const ring = { connected: "running", reconnecting: "waiting", lost: "errored", none: "done" }[ind.state] || "done";
    $("r-machine-ring").className = `status-ring ${ring}`;
    $("r-machine-name").textContent = v ? v.name : "No machine";
    $("r-machine").title = ind.text;
    const banner = connectionBanner(ind, data && data.url === selected ? data.at : 0, Date.now());
    const conn = $("r-conn");
    const offer = startOffer(ind, data && data.url === selected ? data.allow : null);
    const key = JSON.stringify([banner, offer]);
    if (conn.dataset.key !== key) {
      conn.dataset.key = key;
      conn.textContent = banner;
      if (offer && offer.start) {
        const go = document.createElement("button");
        go.className = "primary";
        go.textContent = "▶ Start clash";
        go.onclick = () => startClosed(m, v.name, go);
        conn.append(" ", go);
      } else if (offer && offer.hint) {
        const hint = document.createElement("div");
        hint.className = "r-conn-hint";
        hint.textContent = offer.hint;
        conn.append(hint);
      }
    }
    conn.classList.toggle("hidden", !banner);
    conn.classList.toggle("lost", ind.state === "lost");

    const names = { inbox: "Inbox", sessions: "Sessions", workflows: "Workflows", new: "New session", pairing: "Pair", keepers: "Keepers", insights: "Insights" };
    const deep = isDeep(view);
    let opened = "";
    if (view.kind === "session") {
      const s = data && data.sessions.find((x) => x.id === view.id);
      opened = s ? displayName(s) : "Session";
    } else if (view.kind === "item") {
      const it = findItem(view.key);
      opened = it ? (it.meta && it.meta.title) || it.slug : "Workflow item";
    }
    // Side by side, each pane has its own name: the list's over the list,
    // what is open over the detail pane.
    const split = wide() && deep;
    $("r-title").textContent = split ? names[tab] || "" : deep ? opened : names[view.kind] || "";
    $("r-open-title").textContent = split ? opened : "";
    // On a tablet the list stays beside what is open: Back only returns to
    // the item a terminal was opened from.
    $("r-back").classList.toggle("hidden", !(deep && (!wide() || view.from)) && !(view.kind === "pairing" && pairingAnother));
    $("r-mark").classList.toggle("hidden", !$("r-back").classList.contains("hidden") || view.kind === "pairing");
    renderInstall();
    document.body.classList.toggle("r-deep", deep);
    document.body.classList.toggle("r-session", view.kind === "session");
    document.body.classList.toggle("r-onboard", view.kind === "pairing");
    document.body.classList.toggle("r-nomachine", !machines.length);

    for (const b of document.querySelectorAll(".r-tab[data-tab]")) b.classList.toggle("on", b.dataset.tab === (view.kind === "pairing" ? "" : tab));
    $("r-tab-more").classList.toggle("on", view.kind !== "pairing" && MORE_TABS.some((t) => t.tab === tab));
    $("r-new").classList.toggle("on", view.kind === "new");
    // Cards marked as read or put off are not counted, as in the stream.
    const all = splitSnoozed(rows(), laterNow(), Date.now()).active;
    // Hot while anything sits in the inbox's "Needs you now" section.
    const blocking = all.filter((r) => groupOf(r).id === "now").length;
    const ib = $("r-badge-inbox");
    ib.textContent = all.length ? String(all.length) : "";
    ib.classList.toggle("hot", blocking > 0);
    const needs = data ? listOf("all").counts.needs : 0;
    $("r-badge-workflows").textContent = needs ? String(needs) : "";
    const prompting = data ? data.sessions.filter((s) => s.is_running && s.status === "Prompting").length : 0;
    const sb = $("r-badge-sessions");
    sb.textContent = prompting ? String(prompting) : "";
    sb.classList.toggle("hot", prompting > 0);
    // Keepers waiting for you (blocked on a prompt), as the desktop's sidebar counts them.
    // … plus the results of their runs that need you.
    const kNeeds =
      (data ? data.sessions.filter((s) => s.keeper && s.is_running && s.status === "Prompting").length : 0) +
      keeperViews().reduce((n, v) => n + keeperNeeds(v, Date.now()).length, 0);
    const kb = $("r-badge-keepers");
    kb.textContent = kNeeds ? String(kNeeds) : "";
    kb.classList.toggle("hot", kNeeds > 0);
    // More carries what its rows hold, so a keeper waiting still shows.
    const mb = $("r-badge-more");
    mb.textContent = kb.textContent;
    mb.classList.toggle("hot", kNeeds > 0);

    // The home-screen icon carries the count, as an installed app's would.
    document.title = all.length ? `(${all.length}) clash` : "clash remote";
    try {
      if (navigator.setAppBadge) all.length ? navigator.setAppBadge(all.length) : navigator.clearAppBadge();
    } catch (_) {}
  }

  // ── The main area ───────────────────────────────────────────────────

  let listFor = ""; // which list the list pane's DOM was built for
  let detailFor = null; // which session or item the detail pane's DOM was built for (null: not yet)

  // A finger on the view, or a glide still running: a poll's repaint waits,
  // since replacing what scrolls stops the glide and moves rows under it.
  let touching = false;
  let scrolledAt = 0;
  let settle = 0;
  const interacting = () => touching || performance.now() - scrolledAt < 450;
  /// A poll's repaint of `host` waits for the finger. An emptied pane has
  /// nothing under the finger, and `now` is the user's own tap: both paint.
  const holds = (host, now) => !now && host.hasChildNodes() && interacting();
  function repaintWhenStill() {
    clearTimeout(settle);
    settle = setTimeout(() => (interacting() ? repaintWhenStill() : renderView(false)), 250);
  }

  /// Has what a part of a view shows changed since it was painted? The PR
  /// poll's freshness stamp moves on every poll and shows nowhere here.
  const stable = (k, v) => (k === "prCheckedAt" ? undefined : v);
  function changed(sh, part, ...deps) {
    const key = JSON.stringify(deps, stable);
    sh._keys = sh._keys || {};
    if (sh._keys[part] === key) return false;
    sh._keys[part] = key;
    return true;
  }
  // Relative times ("5m ago") are repainted once a minute, not every poll.
  const minute = () => Math.floor(Date.now() / 60000);

  /// When you last looked at each machine (ms), kept on this device. The
  /// briefing measures from the visit before this one, so it is read once per
  /// visit and written when the page goes to the background.
  const SEEN_KEY = "clash-remote-seen";
  const briefSince = new Map(); // url → the previous visit, for this visit
  function seenMap() {
    try {
      return JSON.parse((store && store.getItem(SEEN_KEY)) || "{}") || {};
    } catch (_) {
      return {};
    }
  }
  function lastVisit(url) {
    if (!briefSince.has(url)) briefSince.set(url, Number(seenMap()[url]) || 0);
    return briefSince.get(url);
  }
  function markVisited() {
    if (!selected || !store) return;
    try {
      store.setItem(SEEN_KEY, JSON.stringify({ ...seenMap(), [selected]: Date.now() }));
    } catch (_) {}
    briefSince.clear();
  }

  /// The briefing card: a few sentences whose names and actions open what
  /// they name, like the inbox's rows.
  function openRef(ref) {
    if (!ref) return;
    if (ref.kind === "keeper") openKeeper(ref.id, "needs");
    else open(ref.kind === "session" ? { kind: "session", id: ref.id } : { kind: "item", key: ref.key });
  }
  function paintBriefing(box, b) {
    box.className = `r-brief mood-${b.mood}`;
    box.replaceChildren(el("div", "r-brief-lead", b.lead));
    for (const line of b.lines) {
      const p = el("p", `r-brief-line tone-${line.tone}`);
      for (const part of line.parts) {
        if (typeof part === "string") p.append(document.createTextNode(part));
        else if (part.ref) p.append(button(part.text, "r-brief-name", () => openRef(part.ref)));
        else p.append(el("b", null, part.text));
      }
      if (line.act) p.append(button(line.act.label, "r-brief-act", () => openRef(line.act.ref)));
      box.append(p);
    }
  }

  /// Paint both panes: the list (the tab, or pairing) and what is open from
  /// it. `rebuild`: a navigation, so the open pane starts over. `now`: the
  /// user's own tap, painted at once even right after a scroll.
  function renderView(rebuild, now) {
    if (!pairedHere() && view.kind !== "pairing") {
      releaseFit();
      stopScreen();
      view = { kind: "pairing" };
    }
    if (pairedHere() && view.kind === "pairing" && !pairingAnother) view = { kind: tab };
    renderChrome();
    const deep = isDeep(view);
    const list = view.kind === "pairing" ? "pairing" : tab;
    const listHost = $("r-view");
    // A phone shows the list only when nothing is open over it.
    if (!deep || wide()) {
      if (listFor !== list || (rebuild && !deep)) {
        if (list !== "insights" && usageView) usageView.stop();
        listFor = list;
        listHost.replaceChildren();
        listHost._built = null;
        listHost.scrollTop = 0;
      }
      if (list !== "pairing" && holds(listHost, now)) repaintWhenStill();
      else if (list === "pairing") renderPairing(listHost);
      else if (list === "inbox") renderInbox(listHost);
      else if (list === "sessions") renderSessions(listHost);
      else if (list === "workflows") renderWorkflows(listHost);
      else if (list === "new") renderNew(listHost);
      else if (list === "keepers") renderKeepers(listHost);
      else if (list === "insights") renderInsightsTab(listHost);
    }
    const detailHost = $("r-detail");
    const open = selectedKey();
    if (detailFor !== open || (rebuild && deep)) {
      detailFor = open;
      dropConversation();
      parts = null;
      detailHost.replaceChildren();
      detailHost._built = null;
      detailHost.scrollTop = 0;
      $("r-dock").replaceChildren();
      $("r-dock").classList.add("hidden");
      itemKey = "";
      if (view.kind === "session") buildSession(detailHost);
      else if (!deep) detailHost.append(nothingOpen());
    }
    if (view.kind === "item" && !holds(detailHost, now)) renderItem(detailHost, now);
    else if (view.kind === "item") repaintWhenStill();
    else if (view.kind === "session") renderSession();
    measureBottom();
  }

  /// The open pane of a tablet with nothing open.
  function nothingOpen() {
    const box = el("div", "r-detail-empty");
    box.append(el("span", "r-empty-ico", "◎"), el("b", null, "Nothing open"), el("span", null, "Pick a session, an item or an inbox row — its screen, prompt and decisions open here."));
    return box;
  }

  /// What sits at the bottom of the screen (the tab bar, the dock), so the
  /// toast shows above it.
  function measureBottom() {
    const tabs = $("r-tabs").offsetHeight && !railQuery.matches ? $("r-tabs").offsetHeight : 0;
    const dock = $("r-dock");
    const d = !dock.classList.contains("hidden") && (wide() || isDeep(view)) ? dock.offsetHeight : 0;
    document.documentElement.style.setProperty("--r-bottom", `${tabs + d}px`);
  }

  /// A view's root, built once per visit (kept across repaints so a search
  /// field keeps its focus), with the entrance animation.
  function shell(host, build) {
    if (!host._built) {
      host.replaceChildren();
      const root = el("div", "r-enter");
      host._built = build(root) || {};
      host._built.root = root;
      host.append(root);
    }
    return host._built;
  }

  const loading = () => {
    const box = el("div", "r-loading");
    box.innerHTML = loaderMarkup("Loading…");
    return box;
  };
  /// A workflow item's route.
  const itemPath = (item, what) => `/api/workflows/${encodeURIComponent(item.project)}/${encodeURIComponent(item.slug)}/${what}`;
  /// Why a list is empty, under an icon.
  function emptyNote(icon, text) {
    const note = el("div", "r-empty");
    note.append(el("span", "r-empty-ico", icon), document.createTextNode(text));
    return note;
  }

  // ── Inbox: the stream, or the desktop's inbox as a list ──────────────

  const MODE_KEY = "clash-remote-inbox";
  let inboxMode = (() => {
    try {
      return store && store.getItem(MODE_KEY) === "list" ? "list" : "stream";
    } catch (_) {
      return "stream";
    }
  })();
  function setInboxMode(mode, host) {
    inboxMode = mode;
    try {
      if (store) store.setItem(MODE_KEY, mode);
    } catch (_) {}
    buzz(4);
    host._built = null;
    host.replaceChildren();
    host.scrollTop = 0;
    renderInbox(host);
  }
  /// The switch between the two, at the top of either.
  function inboxModeBar(host) {
    const bar = el("div", "r-seg r-inbox-mode");
    for (const [m, label] of [["stream", "Stream"], ["list", "List"]]) bar.append(button(label, m === inboxMode ? "on" : "", () => m !== inboxMode && setInboxMode(m, host)));
    return bar;
  }

  function renderInbox(host) {
    if (inboxMode === "stream") renderStream(host);
    else renderInboxList(host);
  }

  function renderInboxList(host) {
    const sh = shell(host, (root) => {
      root.append(inboxModeBar(host));
      const hero = el("div", "r-brief");
      const stats = el("div", "r-stats");
      const filters = el("div", "r-filters");
      const search = el("input", "r-search");
      search.type = "search";
      search.placeholder = "Filter by title, project or reason…";
      search.value = inboxFilter.query;
      search.oninput = () => {
        inboxFilter.query = search.value;
        renderInbox(host);
      };
      const body = el("div", "inbox");
      root.append(hero, stats, filters, search, body);
      return { hero, stats, filters, body };
    });
    if (!data || data.url !== selected) {
      sh.body.replaceChildren(loading());
      sh._keys = {};
      return;
    }
    const all = rows();
    const v = inboxView(all, { ...inboxFilter, snoozes: {}, now: Date.now() });
    const running = data.sessions.filter((s) => s.is_running);
    if (!changed(sh, "all", v, running.map((s) => s.status), minute(), selectedKey())) return;
    // The headline counts what its "Needs you now" section lists.
    paintBriefing(sh.hero, briefingView({ rows: all, sessions: data.sessions, since: lastVisit(data.url), now: Date.now() }));
    const by = (st) => running.filter((s) => s.status === st).length;
    const stat = (ring, n, label) => {
      const s = el("span", "r-stat");
      s.append(el("span", `status-ring ${ring}`), el("b", null, String(n)), document.createTextNode(label));
      return s;
    };
    sh.stats.replaceChildren(
      stat("running", running.length, "running"),
      stat("thinking", by("Thinking"), "thinking"),
      stat("waiting", by("Waiting"), "idle at prompt"),
      stat("prompting", by("Prompting"), "asking")
    );
    sh.filters.replaceChildren();
    for (const fid of INBOX_FILTERS.filter((f) => f !== "snoozed")) {
      const label = fid === "all" ? "All" : (INBOX_GROUPS.find((g) => g.id === fid) || {}).label || fid;
      const b = button("", `r-chip${v.filter === fid ? " on" : ""}`, () => {
        inboxFilter.filter = fid;
        buzz(4);
        renderInbox(host);
      });
      b.append(document.createTextNode(label), el("span", "n", String(v.counts[fid] || 0)));
      sh.filters.append(b);
    }
    sh.body.replaceChildren();
    if (!v.groups.length) {
      sh.body.append(emptyNote(v.total ? "∅" : "☕", v.total ? "Nothing in this section." : "Nothing is waiting on you."));
      return;
    }
    for (const g of v.groups) {
      const label = el("div", "inbox-group", `${g.label} `);
      label.append(el("span", "wf-seg-n", String(g.rows.length)));
      sh.body.append(label);
      for (const r of g.rows) {
        const key = r.kind === "session" ? `s:${r.sessionId}` : r.kind === "keeper" || r.kind === "insights" ? "" : `i:${r.project}/${r.slug}`;
        const row = el("div", `inbox-row band-${r.band}${key && key === selectedKey() ? " selected" : ""}`);
        const s = r.kind === "session" && data.sessions.find((x) => x.id === r.sessionId);
        const info =
          r.kind === "session"
            ? statusInfo(s || { status: r.status })
            : r.kind === "keeper"
              ? { cls: r.status === "failed" ? "errored" : "wf-changes", label: r.status === "failed" ? "KEEPER · FAILED" : "KEEPER · NEEDS YOU" }
              : r.kind === "insights"
                ? { cls: "insights", label: "INSIGHTS" }
                : wfStatusInfo(r.status);
        row.append(el("span", `${r.kind === "session" ? "status-ring" : "status-ring wf-ring"} ${info.cls}`));
        const main = el("span", "inbox-main");
        main.append(el("span", "inbox-title", r.title));
        const sub = el("span", "inbox-sub");
        sub.append(el("span", `status-label ${info.cls}`, info.label), el("span", "dim", r.context || ""));
        main.append(sub, el("span", "inbox-why", r.reasons.join(" · ")));
        row.append(main, el("span", "inbox-age dim", agoWords(r.since)));
        row.onclick = () =>
          r.kind === "session"
            ? open({ kind: "session", id: r.sessionId })
            : r.kind === "keeper"
              ? openKeeper(r.keeperId, "needs")
              : r.kind === "insights"
                ? setInboxMode("stream", host) // a suggestion is decided on its card
                : open({ kind: "item", key: `${r.project}/${r.slug}` });
        sh.body.append(row);
      }
    }
  }

  // ── The stream (stream.js decides every card, stream-view.js paints it) ──

  /// Rows put off with a swipe, per machine: attention.js snoozes that last
  /// until the row changes.
  const LATER_KEY = "clash-remote-later";
  function laterAll() {
    try {
      return JSON.parse((store && store.getItem(LATER_KEY)) || "{}") || {};
    } catch (_) {
      return {};
    }
  }
  const laterFor = (url) => laterAll()[url] || {};
  /// The desktop keeps the list of rows marked as read when it says so and
  /// lets this device act; else the device keeps its own, as before.
  const readShared = () => !!(data && data.url === selected && data.read && actionsOn());
  /// What hides a card here: this device's own put-offs, and every row the
  /// desktop hides as read, as a snooze of the row as it stands.
  function laterNow() {
    const own = laterFor(selected);
    if (!data || data.url !== selected || !data.read) return own;
    const out = { ...own };
    const now = Date.now();
    for (const row of rows()) if (data.read.includes(row.key)) out[row.key] = snoozeEntry(row, "change", now);
    return out;
  }
  /// Tell the desktop a row is read (or not); shown here before it answers.
  function shareRead(key, read) {
    const m = current();
    data.read = data.read.filter((k) => k !== key).concat(read ? [key] : []);
    call(m, "/api/inbox/read", { key, read }).then((r) => {
      if (!r.ok) flash(r.message || "Could not reach your computer — try again");
    });
  }
  function saveLater(url, map) {
    try {
      if (store) store.setItem(LATER_KEY, JSON.stringify({ ...laterAll(), [url]: map }));
    } catch (_) {}
  }
  let newFirstMessage = ""; // what the talk box hands the New tab

  const repaintStream = () => {
    renderChrome();
    if (tab === "inbox" && inboxMode === "stream") renderInbox($("r-view"));
  };
  // The question cards of sessions whose question needs more than buttons.
  const streamQuestions = new Map(); // session id → mountQuestion's card
  function streamQuestion(sid) {
    let q = streamQuestions.get(sid);
    if (!q) {
      try {
        q = convView.mountQuestion({ sessionId: sid, openSession: () => open({ kind: "session", id: sid }), openLabel: "Open session" });
      } catch (_) {
        return null;
      }
      streamQuestions.set(sid, q);
    }
    return q.el;
  }
  function pruneStreamQuestions() {
    for (const [sid, q] of streamQuestions) {
      const s = data && data.sessions.find((x) => x.id === sid);
      if (s && s.is_running && s.status === "Prompting") continue;
      q.stop();
      streamQuestions.delete(sid);
    }
  }
  /// This page, as the stream's host (stream-view.js `HOST`).
  const streamHost = {
    invoke: convInvoke,
    decide: async (op) => {
      const r = await call(current(), decisionPath({ project: op.project, slug: op.slug }, op.id), { answer: op.answer });
      if (!r.ok) throw r.message || actionError(r.status);
      const item = data && data.workflows.find((i) => i.project === op.project && i.slug === op.slug);
      if (item) keepDecisions(item, r.body);
    },
    session: async (what, id) => {
      const r = await call(current(), sessionPath(what, id), {}, 20000);
      if (!r.ok) throw actionError(r.status);
    },
    open: (ref) => openRef(ref),
    insight: async (what, identity) => {
      const r = await call(current(), "/api/insights/act", { identity, what });
      if (!r.ok) throw r.message || actionError(r.status);
      return true;
    },
    newSession: (text) => {
      newFirstMessage = text;
      $("r-view")._built = null;
      open({ kind: "new" });
    },
    putOff: (row) => {
      if (readShared()) shareRead(row.key, true);
      else {
        const map = { ...laterFor(selected), [row.key]: snoozeEntry(row, "change", Date.now()) };
        saveLater(selected, pruneSnoozes(map, rows(), Date.now()));
      }
      repaintStream();
    },
    bringBack: (key) => {
      const map = { ...laterFor(selected) };
      delete map[key];
      saveLater(selected, map);
      if (readShared()) shareRead(key, false);
      repaintStream();
    },
    // Read at call time: `actionsOn` is declared further down.
    actionsOn: () => actionsOn(),
    talkHint: () => `Tell ${(current() && current().name) || "your computer"}…`,
    flash,
    repaint: repaintStream,
    refresh: () => tick(),
    question: (sid) => streamQuestion(sid),
    option: (label, cls, run) => twoTap(label, cls, "Tap again to answer", run),
    buzz,
  };
  const streams = new Map(); // machine url → its stream (what you did there is its own)
  const streamFor = (url) => streams.get(url) || streams.set(url, StreamView.create(streamHost)).get(url);

  function renderStream(host) {
    if (host._built && host._built.url !== selected) host._built = null;
    const sh = shell(host, (root) => {
      const top = el("div", "r-stream-top");
      top.append(inboxModeBar(host));
      root.append(top);
      return { url: selected, mount: streamFor(selected).mount(root, { page: "inbox", more: () => setInboxMode("list", host) }) };
    });
    if (!data || data.url !== selected) {
      sh.mount.body.replaceChildren(loading());
      sh.mount.last = "";
      return;
    }
    pruneStreamQuestions();
    streamFor(selected).paint(sh.mount, { rows: rows(), sessions: data.sessions, workflows: data.workflows, since: lastVisit(data.url), later: laterNow() });
  }

  // ── Sessions: the desktop's sidebar, by workspace ───────────────────

  function renderSessions(host) {
    const sh = shell(host, (root) => {
      const chips = el("div", "r-filters");
      const search = el("input", "r-search");
      search.type = "search";
      search.placeholder = "Search sessions…";
      search.value = sessionQuery;
      search.oninput = () => {
        sessionQuery = search.value;
        renderSessions(host);
      };
      const list = el("div", "r-list");
      const deep = el("div", "r-deep-search");
      root.append(chips, search, deep, list);
      return { chips, deep, list };
    });
    if (!data || data.url !== selected) {
      sh.list.replaceChildren(loading());
      sh._keys = {};
      return;
    }
    // The desktop's workspaces: each shows the sessions it owns, plus the
    // ones no workspace owns (UNASSIGNED), as the sidebar there does.
    const ws = (data.workspaces && Array.isArray(data.workspaces.list) && data.workspaces.list) || [];
    const pick = wsPick == null ? Number(data.workspaces && data.workspaces.active) || 0 : wsPick;
    if (!changed(sh, "all", ws, pick, sessionQuery, data.sessions, minute(), selectedKey())) return;
    sh.chips.replaceChildren();
    sh.chips.classList.toggle("hidden", ws.length < 2);
    if (ws.length > 1) {
      const chip = (label, i) => {
        const owned = i < 0 ? data.sessions.length : data.sessions.filter((s) => (ws[i].sessions || []).includes(s.id)).length;
        const c = button("", `r-chip${pick === i ? " on" : ""}`, () => {
          wsPick = i;
          buzz(4);
          renderSessions(host);
        });
        c.append(document.createTextNode(label), el("span", "n", String(owned)));
        return c;
      };
      ws.forEach((w, i) => sh.chips.append(chip(String(w.name || `Workspace ${i + 1}`).slice(0, 60), i)));
      sh.chips.append(chip("All", -1));
    }
    const owned = ws.length > 1 && pick >= 0 && ws[pick] ? new Set(ws[pick].sessions || []) : null;
    const ownedAnywhere = new Set(ws.flatMap((w) => w.sessions || []));
    const q = sessionQuery.trim().toLowerCase();
    const sessions = data.sessions.filter(
      (s) => !q || `${displayName(s)} ${s.git_branch || ""} ${s.project_path || ""}`.toLowerCase().includes(q)
    );
    const mine = owned ? sessions.filter((s) => owned.has(s.id)) : sessions;
    // The conversations themselves can be searched too.
    sh.deep.replaceChildren();
    const asked = sessionQuery.trim();
    if (actionsOn() && searchable(asked)) sh.deep.append(button(`Search every conversation for “${asked}”  ›`, "r-btn wide", () => searchSheet(asked)));
    const byKeeper = (s) => !!s.keeper || /^keeper:/.test(s.started_by || "");
    const unassigned = owned ? sessions.filter((s) => !ownedAnywhere.has(s.id) && !byKeeper(s)) : [];
    sh.list.replaceChildren();
    const section = (label, rowsOf, move) => {
      const head = el("div", `section-label${move ? ` move-${move}` : ""}`, label);
      head.append(el("span", "count", String(rowsOf.length)));
      sh.list.append(head);
      for (const s of rowsOf) sh.list.append(sessionRow(s));
    };
    for (const g of moveSections(mine)) section(g.label, g.rows, g.move);
    if (unassigned.length) section("UNASSIGNED", unassigned);
    if (!mine.length && !unassigned.length) {
      sh.list.append(emptyNote("❯_", q ? "No session matches." : "No sessions in this workspace."));
    }
  }

  // ── Workflows: what is parked on you first ──────────────────────────

  const RW = window.RemoteWf;
  const wfFilter = { filter: null, query: "" }; // null: "needs" while anything does, else "active"

  const wfRows = () => (data && data.url === selected ? data.workflows : []);
  const listOf = (filter) => RW.workflowList(wfRows(), { filter, query: wfFilter.query }, workflowReasons);
  const progressFor = (item) => RW.progressOf(wfPipelineModel(RW.pipelineInput(item)));

  /// A card of the Workflows tab: the desktop's row, with where it stands.
  function wfCard(c) {
    const info = wfStatusInfo(c.status);
    const card = el("div", `session-item wf-item r-wf-card move-${c.move}${c.reasons.length ? " needs" : ""}${c.status === "done" ? " done" : ""}${`i:${c.key}` === selectedKey() ? " selected" : ""}`);
    if (c.move === "you") card.style.setProperty("--heat", String(heatOf(c.since)));
    const top = el("div", "r-wf-top");
    top.append(el("span", `status-ring wf-ring ${info.cls}`), el("span", "session-name", c.title));
    if (c.live) top.append(el("span", "r-live-dot"));
    card.append(top);
    const sub = el("div", "session-sub");
    sub.append(el("span", `status-label ${info.cls}`, info.label), el("span", "proj", c.project));
    if (c.pr) {
      const pr = el("span", `wf-chip wf-pr-state-${c.pr.state}`, `⇄ #${c.pr.number}${c.prCount > 1 ? ` +${c.prCount - 1}` : ""}`);
      if (c.pr.checks === "fail") pr.classList.add("wf-pr-state-stale");
      sub.append(pr);
    }
    if (c.waves) sub.append(el("span", "wf-chip wf-wave-chip-active", `waves ${c.waves.done}/${c.waves.total}`));
    const asks = openDecisions(c.item).length;
    if (asks) sub.append(el("span", "wf-chip wf-changes", `❓ ${asks}`));
    card.append(sub);
    if (c.reasons.length) card.append(el("div", "r-wf-reason", c.reasons.join(" · ")));
    const bar = el("div", "r-prog");
    const fill = el("span");
    fill.style.setProperty("--p", `${progressFor(c.item).pct}%`);
    bar.append(fill);
    card.append(bar);
    card.onclick = () => open({ kind: "item", key: c.key });
    return card;
  }

  function renderWorkflows(host) {
    const sh = shell(host, (root) => {
      const hero = el("div", "r-hero");
      const filters = el("div", "r-filters");
      const search = el("input", "r-search");
      search.type = "search";
      search.placeholder = "Filter by title, project, branch or reason…";
      search.value = wfFilter.query;
      search.oninput = () => {
        wfFilter.query = search.value;
        renderWorkflows(host);
      };
      const list = el("div", "r-list r-wf-list");
      root.append(hero, filters, search, list);
      return { hero, filters, list };
    });
    if (!data || data.url !== selected) {
      sh.list.replaceChildren(loading());
      sh._keys = {};
      return;
    }
    const counts = listOf("all").counts;
    const filter = wfFilter.filter || (counts.needs ? "needs" : "active");
    const model = listOf(filter);
    if (!changed(sh, "all", filter, counts, model, minute(), selectedKey())) return;

    sh.hero.className = `r-hero${counts.needs ? "" : " calm"}`;
    sh.hero.replaceChildren(
      el("div", "r-hero-n", String(counts.needs || counts.active)),
      el("div", "r-hero-t", counts.needs ? `item${counts.needs === 1 ? "" : "s"} waiting on you` : counts.active ? `in progress, nothing waits on you` : "No open workflow items"),
      el("div", "r-hero-s", `${counts.active} open · ${counts.all} on this machine`),
    );
    sh.filters.replaceChildren();
    for (const [id, label, n] of [["needs", "Needs you", counts.needs], ["active", "Open", counts.active], ["all", "All", counts.all]]) {
      const chip = button("", `r-chip${filter === id ? " on" : ""}`, () => {
        wfFilter.filter = id;
        buzz(5);
        renderWorkflows(host);
      });
      chip.append(document.createTextNode(label), el("span", "n", String(n)));
      sh.filters.append(chip);
    }
    sh.list.replaceChildren();
    for (const s of model.sections) {
      const head = el("div", `section-label move-${s.move}`, s.label);
      head.append(el("span", "count", String(s.cards.length)));
      sh.list.append(head);
      for (const c of s.cards) sh.list.append(wfCard(c));
    }
    if (!model.sections.length) {
      const empty = el("div", "r-empty");
      const text = wfFilter.query
        ? "Nothing matches that filter."
        : filter === "needs"
          ? "Nothing waits on you. The agents are on it."
          : "No open workflow items on this machine.";
      empty.append(el("span", "r-empty-ico", filter === "needs" && !wfFilter.query ? "✓" : "⇶"), document.createTextNode(text));
      sh.list.append(empty);
    }
  }

  // ── A session: its screen, the prompt on it, keys and a composer ───────

  let screen = null; // { lines, prompt, view, hash, at }
  let screenOkAt = 0; // when the screen watch last answered
  let sessionError = "";
  let armed = null; // { id, at } — the key or choice waiting for its second tap
  let watchSeq = 0; // bumps to end the running screen watch
  let watchCtl = null; // aborts the running watch's held request
  // The session this page last started: unlisted for a few seconds, not gone.
  let started = null;
  const justStarted = (id) => !!started && started.id === id && Date.now() - started.at < 20000;
  let term = null; // { t, cols, rows, ansi, used }
  // The scrollback above the screen: its own xterm (`t`), sized to the rows
  // loaded (remote-model.js historyAsk decides what to ask for).
  let hist = null; // { key, t, want, rows, total, at, stale, busy, gone, timer }
  let stuck = true; // the screen is scrolled to its latest line
  // The terminal's zoom, kept per device: null fits the columns in use
  // (remote-model.js termScale), a number is the last pinch.
  const ZOOM_KEY = "clash-remote-term-zoom";
  let termZoom = (() => {
    const v = Number(store && store.getItem(ZOOM_KEY));
    return v > 0 ? v : null;
  })();
  let termK = 1; // the scale on screen
  function saveZoom() {
    try {
      if (store) termZoom == null ? store.removeItem(ZOOM_KEY) : store.setItem(ZOOM_KEY, String(Math.round(termZoom * 1000) / 1000));
    } catch (_) {}
  }
  const messages = new Map(); // session id → what its composer holds

  const sessionPath = (what, id = view.id) => `/api/sessions/${encodeURIComponent(id)}/${what}`;
  const sessionRowOf = (id) => data && data.sessions.find((x) => x.id === id);

  // ── Fit to the phone (docs/remote.md → Fit to the phone) ──
  // While this device shows a session (and may act), the session is sized to
  // its screen, so Claude Code lays itself out for it instead of being shrunk.
  // Leaving the session, hiding the page or ⇔ gives the desktop its size back
  // — and so does using that terminal on the desktop.
  const FIT_KEY = "clash-remote-fit";
  let fitOn = (() => {
    try {
      return !store || store.getItem(FIT_KEY) !== "off";
    } catch (_) {
      return true;
    }
  })();
  let fitted = null; // { url, id, cols, rows }: what this device asked for

  /// The columns and rows the screen's box holds at the desktop's terminal
  /// font. Not measured with the keyboard up: the box is shorter then, and
  /// resizing the session on every keyboard toggle would redraw it each time.
  function phoneSize() {
    if (!parts || !parts.box.isConnected || document.body.classList.contains("r-keyboard")) return null;
    const size = (termLook && termLook.fontSize) || 13;
    const family = `${(termLook && termLook.fontFamily) || "SF Mono"}, Menlo, "SF Mono", ui-monospace, monospace`;
    const ctx = document.createElement("canvas").getContext("2d");
    ctx.font = `${size}px ${family}`;
    const cell = ctx.measureText("W".repeat(20)).width / 20 || size * 0.6;
    const line = size * 1.2 * ((termLook && termLook.lineHeight) || 1);
    const cols = Math.floor((parts.box.clientWidth - 12) / cell);
    const rows = Math.floor((parts.box.clientHeight - 12) / line);
    if (cols <= 0 || rows <= 0) return null;
    return { cols: Math.max(30, Math.min(300, cols)), rows: Math.max(8, Math.min(200, rows)) };
  }

  /// Ask the machine for this screen's size, once per size.
  async function syncFit() {
    if (!fitOn || !actionsOn() || view.kind !== "session" || !parts) return;
    // The conversation has no screen to lay out: the desktop keeps its size.
    if (faceNow() === "conv") return;
    const s = sessionRowOf(view.id);
    if (!s || !s.is_running) return;
    const want = phoneSize();
    const m = current();
    if (!want || !m) return;
    if (fitted && fitted.url === m.url && fitted.id === view.id && fitted.cols === want.cols && fitted.rows === want.rows) return;
    const asked = { url: m.url, id: view.id, ...want };
    fitted = asked;
    // A machine without the route (an older clash) answers 404: `fitted`
    // stays, so it is not asked again for this session. No answer is asked again.
    const r = await sendFit(m, asked.id, want);
    if (!r.status && !r.ok && fitted === asked) fitted = null;
  }

  /// One size request at a time: a release overtaken by the next fit would
  /// leave the session at the desktop's size.
  let fitChain = Promise.resolve();
  function sendFit(m, id, size) {
    fitChain = fitChain.then(() => call(m, sessionPath("fit", id), size));
    return fitChain;
  }

  /// Give the desktop its size back.
  function releaseFit() {
    if (!fitted) return;
    const f = fitted;
    fitted = null;
    const m = machines.find((x) => x.url === f.url);
    if (m) sendFit(m, f.id, { release: true });
  }

  function toggleFit() {
    fitOn = !fitOn;
    try {
      if (store) fitOn ? store.removeItem(FIT_KEY) : store.setItem(FIT_KEY, "off");
    } catch (_) {}
    buzz(6);
    if (fitOn) {
      flash("Laid out for this screen");
      syncFit();
    } else {
      releaseFit();
      flash("The desktop's size");
    }
    renderSession();
  }

  let fitResize = 0;
  window.addEventListener("resize", () => {
    clearTimeout(fitResize);
    fitResize = setTimeout(syncFit, 250);
  });

  // May this device type freely into sessions (the machine's
  // `remote.control`)? Then the composer sends at once and every key goes
  // on the first tap; otherwise it queues a follow-up.
  const typing = () => !!(data && data.allow && data.allow.control);
  const isArmed = (id) => armed && armed.id === id && Date.now() - armed.at < ARM_MS;

  function startScreen() {
    screen = null;
    screenOkAt = 0;
    sessionError = "";
    sendNote = null;
    armed = null;
    stuck = true;
    watchSeq += 1;
    // A held watch is a slot on the machine and a connection here: let it go.
    if (watchCtl) watchCtl.abort();
    watchCtl = new AbortController();
    watchScreen(watchSeq, watchCtl.signal);
  }

  function stopScreen() {
    watchSeq += 1;
    if (watchCtl) watchCtl.abort();
    watchCtl = null;
    dropTerminal();
  }

  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  /// The screen, live: each request names the screen already shown and the
  /// machine answers as soon as it changes (or after a few seconds), so
  /// output appears as it comes. One loop per open session view; a stashed
  /// session has no screen, so it waits until it runs again.
  async function watchScreen(seq, signal) {
    while (seq === watchSeq && view.kind === "session") {
      const row = sessionRowOf(view.id);
      if (document.visibilityState !== "visible" || (row && !row.is_running) || faceNow() === "conv") {
        await sleep(800);
        continue;
      }
      const m = current();
      if (!m) return;
      const id = view.id;
      const after = screen && screen.hash ? `?after=${screen.hash}&wait=12` : "";
      const r = await call(m, sessionPath("screen") + after, undefined, 16000, signal);
      if (r.abandoned || seq !== watchSeq || view.kind !== "session" || view.id !== id) return;
      if (r.ok) {
        const before = screen && screen.prompt;
        screen = {
          lines: r.body.lines || [],
          prompt: r.body.prompt || null,
          view: r.body.view || null,
          hash: r.body.hash || "",
          at: Date.now(),
        };
        screenOkAt = Date.now();
        // A prompt just appeared: say so in the hand.
        if (screen.prompt && !before) buzz([12, 60, 12]);
        sessionError = "";
      } else {
        screenOkAt = 0;
        // A session this page just started is not listed yet: wait for it.
        sessionError = r.status === 404 && justStarted(id) ? "" : actionError(r.status);
      }
      renderSession();
      if (!r.ok) await sleep(1500);
    }
  }

  function dropTerminal() {
    if (term) term.t.dispose();
    term = null;
    dropHistory();
  }

  function dropHistory() {
    if (hist && hist.t) hist.t.dispose();
    if (hist) clearTimeout(hist.timer);
    hist = null;
  }

  let parts = null; // the session view's DOM

  function buildSession(host) {
    dropTerminal();
    dropConversation();
    const root = el("div", "r-sess");
    const bar = el("div", "r-sbar");
    const ring = el("span", "status-ring");
    const meta = el("div", "r-sbar-meta");
    const live = el("span", "r-live");
    const liveText = el("span");
    live.append(el("span", "r-live-dot"), liveText);
    const more = button("⋯", "icon-btn", () => sessionSheet());
    more.setAttribute("aria-label", "Session actions");
    // Conversation | Terminal: the two faces of the session, one tap apart.
    const faces = el("div", "keeper-seg r-face hidden");
    faces.setAttribute("role", "radiogroup");
    faces.setAttribute("aria-label", "Show as");
    const faceBtns = FACES.slice().reverse().map((f) => {
      const b = button("", "keeper-seg-btn", () => setFace(f.id));
      b.innerHTML = svgIcon(f.icon, 15);
      b.setAttribute("role", "radio");
      b.setAttribute("aria-label", f.label);
      b.title = f.title;
      b.dataset.face = f.id;
      faces.append(b);
      return b;
    });
    bar.append(ring, meta, live, faces, more);

    const err = el("p", "r-error hidden");
    err.setAttribute("role", "alert");
    const team = el("div", "team-note info hidden");
    const teamText = el("span");
    team.append(teamText);
    // Another session is asking: one tap goes there, no trip to the list.
    const next = button("", "r-next-up hidden", null);
    const stashed = el("div", "r-stashed hidden");
    stashed.append(el("span", null, "Not running. Starting it resumes its conversation where it stopped."), button("▶ Start", "r-btn primary", () => sessionAct("start")));

    const box = el("div", "r-term-box");
    const scroll = el("div", "r-term-scroll");
    const pan = el("div", "r-term-pan");
    const fit = el("div", "r-term-fit");
    const scale = el("div", "r-term-scale");
    fit.append(scale);
    pan.append(fit);
    scroll.append(pan);
    const zoomTag = el("div", "r-zoom-tag");
    // With typing on, a tap types straight into the screen: the keyboard
    // comes up on an input of the page's own, never xterm's.
    const liveIn = el("textarea", "r-live-in");
    for (const [k, v] of [
      ["autocapitalize", "off"],
      ["autocorrect", "off"],
      ["autocomplete", "off"],
      ["spellcheck", "false"],
      ["enterkeyhint", "enter"],
      ["aria-label", "Type into the session"],
    ])
      liveIn.setAttribute(k, v);
    wireLiveTyping(liveIn);
    // Focus stays until the click: a blur on press would hide the tag and
    // the tap would land on the screen under it, focusing it again.
    const liveTag = keepFocus(el("button", "r-live-tag hidden", "Typing live · Done"));
    liveTag.type = "button";
    liveTag.addEventListener("click", (e) => {
      e.stopPropagation();
      liveIn.blur();
    });
    box.append(scroll, zoomTag, liveIn, liveTag);
    // A double tap switches between the fit and the desktop's size.
    let lastTap = 0;
    box.addEventListener("click", () => {
      // Focus inside the tap itself, or iOS keeps its keyboard down.
      if (liveAllowed()) liveIn.focus({ preventScroll: true });
      const now = performance.now();
      if (now - lastTap < 320) {
        lastTap = 0;
        toggleZoom();
      } else lastTap = now;
    });
    scroll.addEventListener(
      "scroll",
      () => {
        stuck = scroll.scrollTop + scroll.clientHeight >= scroll.scrollHeight - 4;
        pumpHistory();
      },
      { passive: true }
    );
    wirePinch(box);
    wireWheel(box, scroll);
    // The box changes height with the dock, the keyboard and a rotation:
    // the latest line stays the one in view.
    if (window.ResizeObserver) new ResizeObserver(() => keepLatestInView()).observe(box);
    const conv = el("div", "r-conv conv-host hidden");
    root.append(bar, err, next, team, stashed, box, conv);
    host.append(root);

    // The dock: the prompt's answers, the keys, then the composer.
    const dock = $("r-dock");
    dock.replaceChildren();
    const sheet = el("section", "r-sheet r-pulse hidden");
    const question = el("div", "r-sheet-q");
    const choices = el("div", "wf-decision-options");
    sheet.append(question, choices);
    const keys = el("div", "r-keys");
    const form = el("form", "r-compose");
    const ta = el("textarea");
    ta.rows = 1;
    ta.setAttribute("enterkeyhint", touchKeyboard() ? "enter" : "send");
    ta.setAttribute("aria-label", "Message");
    ta.value = messages.get(view.id) || "";
    const send = keepFocus(button("", "r-btn primary", null));
    send.type = "submit";
    form.append(ta, send);
    const hint = el("p", "hint r-compose-hint");
    // What the last send became: sending, sent, or why it was not.
    const note = el("p", "r-send-note hidden");
    note.setAttribute("role", "status");
    const id = view.id;
    ta.oninput = () => {
      if (ta.value) messages.set(id, ta.value);
      else messages.delete(id);
      sizeComposer();
      paintComposer();
    };
    // Enter sends, as at Claude Code's own prompt; Shift+Enter is a new line.
    // An on-screen Return is one too: the button sends.
    ta.onkeydown = (e) => {
      const newLine = e.shiftKey || (touchKeyboard() && !e.metaKey && !e.ctrlKey);
      if (e.key === "Enter" && !newLine && !composingKey(e)) {
        e.preventDefault();
        submitMessage();
      }
    };
    form.onsubmit = (e) => {
      e.preventDefault();
      submitMessage();
    };
    dock.append(sheet, keys, note, form, hint);
    parts = { root, faces, faceBtns, conv, ring, meta, live, liveText, more, err, team, teamText, stashed, next, note, box, scroll, pan, fit, scale, zoomTag, liveIn, liveTag, dock, sheet, question, choices, keys, form, ta, send, hint };
    sizeComposer();
  }

  /// The composer grows with what it holds, up to five lines.
  function sizeComposer() {
    if (!parts) return;
    const ta = parts.ta;
    ta.style.height = "auto";
    ta.style.height = `${Math.min(ta.scrollHeight + 2, 132)}px`;
    measureBottom();
  }

  function paintComposer() {
    if (!parts) return;
    const text = parts.ta.value.trim();
    if (typing()) {
      parts.ta.placeholder = "Message, or tap the screen to type";
      parts.send.textContent = sendingMessage ? "…" : text ? "Send" : "⏎";
      parts.send.title = text ? "Send it now, then Enter" : "Press Enter";
      parts.send.disabled = sendingMessage;
      parts.hint.textContent = "";
    } else {
      parts.ta.placeholder = "Follow-up — sent when it is next idle";
      parts.send.textContent = sendingMessage ? "…" : "Queue";
      parts.send.title = "Queue it: sent when the session is next idle at its prompt";
      parts.send.disabled = sendingMessage || !text;
      parts.hint.textContent = "Typing into sessions is off on that clash, so a message waits for the session to be idle.";
    }
    parts.hint.classList.toggle("hidden", !parts.hint.textContent);
  }

  /// What the composer holds, to the session: at once with typing on (a
  /// paste, then Enter — an empty composer just presses Enter), else as a
  /// follow-up queued until the session is idle.
  let sendingMessage = false;
  // What the last send became, said in the dock where the thumb is:
  // { text, tone: "busy" | "ok" | "bad" }. An "ok" fades on its own.
  let sendNote = null;
  let sendNoteTimer = 0;
  function say(text, tone) {
    clearTimeout(sendNoteTimer);
    sendNote = text ? { text, tone } : null;
    if (tone === "ok") sendNoteTimer = setTimeout(() => say(""), 2200);
    renderSession();
  }
  /// Why a send did not go, in words. The text typed is never dropped.
  const notSent = (r, kept) => `Not sent — ${r.status === 400 ? r.message || "nothing to send." : r.status ? actionError(r.status) : `${r.error || "no answer"} from that clash.`}${kept ? " Your text is kept." : ""}`;

  async function submitMessage() {
    if (!parts || sendingMessage) return;
    const m = current();
    if (!m) return;
    const id = view.id;
    const text = parts.ta.value;
    const here = () => view.kind === "session" && view.id === id;
    if (typing() && !text.trim()) {
      buzz(12);
      const r = await afterLive(() => call(m, sessionPath("keys", id), { key: "enter" }));
      if (here()) say(r.ok ? "Enter sent ✓" : notSent(r, false), r.ok ? "ok" : "bad");
      return;
    }
    if (!text.trim()) return;
    sendingMessage = true;
    say(typing() ? "Sending…" : "Queuing…", "busy");
    const r = typing()
      ? await afterLive(() => call(m, sessionPath("input", id), { text, submit: true }, 10000))
      : await call(m, sessionPath("followup", id), { text: text.trim() }, 10000);
    sendingMessage = false;
    if (r.ok) {
      const left = leftToSend(messages.get(id) || "", text);
      if (left) messages.set(id, left);
      else messages.delete(id);
      buzz(15);
      if (parts && here()) parts.ta.value = left;
    }
    if (!here()) {
      if (!r.ok) flash(notSent(r, true));
      return;
    }
    sizeComposer();
    if (!r.ok) say(notSent(r, true), "bad");
    else say(typing() ? "Sent ✓" : `Queued ✓ ${r.body.queued} waiting — sent when the session is next idle`, "ok");
  }

  /// May a tap on the screen type into it now?
  function liveAllowed() {
    const row = view.kind === "session" && sessionRowOf(view.id);
    return typing() && actionsOn() && !!row && !row.wild_pid && !!row.is_running;
  }

  /// The live input: each key and each piece of text goes to the session as
  /// typed (`liveKey`/`liveInput`). Every edit is cancelled, so the field
  /// keeps one space — a Backspace always has something to delete — and the
  /// keyboard's autocorrect finds no word to rewrite.
  function wireLiveTyping(input) {
    const reset = () => {
      input.value = " ";
      input.setSelectionRange(1, 1);
    };
    reset();
    input.addEventListener("focus", () => {
      reset();
      stuck = true;
      keepLatestInView();
      renderSession();
    });
    input.addEventListener("blur", () => renderSession());
    input.addEventListener("keydown", (e) => {
      const bytes = liveKey(e);
      if (bytes == null) return;
      e.preventDefault();
      typeLive(bytes);
    });
    input.addEventListener("beforeinput", (e) => {
      // A composition (an IME) cannot be cancelled: it is sent when it ends.
      if (e.inputType === "insertCompositionText") return;
      const data = e.data != null ? e.data : e.dataTransfer ? e.dataTransfer.getData("text/plain") : "";
      e.preventDefault();
      const bytes = liveInput(e.inputType, data);
      if (bytes != null) typeLive(bytes);
    });
    input.addEventListener("compositionend", (e) => {
      if (e.data) typeLive(e.data);
      reset();
    });
    input.addEventListener("input", (e) => {
      if (!e.isComposing) reset();
    });
  }

  /// Keys typed live, sent in order: what is typed within 30 ms goes as one
  /// call, and one call waits for the one before it.
  let liveBuf = "";
  let liveFor = "";
  let liveTimer = 0;
  let liveChain = Promise.resolve();
  function typeLive(bytes) {
    if (liveFor !== view.id) flushLive();
    liveFor = view.id;
    liveBuf += bytes;
    stuck = true;
    clearTimeout(liveTimer);
    liveTimer = setTimeout(flushLive, 30);
  }
  function flushLive() {
    clearTimeout(liveTimer);
    const text = liveBuf;
    const id = liveFor;
    liveBuf = "";
    const m = current();
    if (!text || !m) return;
    // A piece that fails drops the rest: text with a hole in it is worse.
    let broke = false;
    for (const piece of liveChunks(text)) {
      liveChain = liveChain.then(async () => {
        if (broke) return;
        const r = await call(m, sessionPath("input", id), { text: piece }, 10000);
        if (r.ok) return;
        broke = true;
        if (view.kind === "session" && view.id === id) say(notSent(r, false), "bad");
      });
    }
  }
  /// `send` once everything typed live before it has gone, so a key or a
  /// message never overtakes the text typed ahead of it.
  function afterLive(send) {
    flushLive();
    const done = liveChain.then(send);
    liveChain = done.catch(() => {});
    return done;
  }

  /// The terminal, drawn by the desktop's xterm with the desktop's palette and
  /// font, then fitted to the phone's width (or shown at the desktop's size).
  /// xterm only shows: typing goes through the live input or the composer.
  function paintTerminal(v) {
    if (!v || !v.ansi || !window.Terminal) return;
    const { cols, rows: rowsN } = termSize(v);
    if (!term) {
      // Before the desktop's palette arrives, the page's own colours — never
      // xterm's black, which would frame the screen in another colour.
      const css = (k) => getComputedStyle(document.documentElement).getPropertyValue(k).trim();
      const theme = (termLook && termLook.theme) || { background: css("--bg"), foreground: css("--fg"), cursor: css("--accent") };
      const t = new Terminal({
        cols,
        rows: rowsN,
        disableStdin: true,
        cursorBlink: false,
        scrollback: 0,
        // The desktop's font first; a phone may not have it under that name.
        fontFamily: `${(termLook && termLook.fontFamily) || "SF Mono"}, Menlo, "SF Mono", ui-monospace, monospace`,
        fontSize: (termLook && termLook.fontSize) || 13,
        fontWeight: (termLook && termLook.fontWeight) || "normal",
        lineHeight: (termLook && termLook.lineHeight) || 1,
        letterSpacing: (termLook && termLook.letterSpacing) || 0,
        theme,
      });
      const histHost = el("div", "r-term-hist hidden");
      const screenHost = el("div");
      parts.scale.replaceChildren(histHost, screenHost);
      t.open(screenHost);
      // xterm focuses its hidden textarea on a tap, which would raise the
      // phone's keyboard over the screen for nothing.
      if (t.textarea) {
        t.textarea.readOnly = true;
        t.textarea.tabIndex = -1;
        t.textarea.setAttribute("inputmode", "none");
      }
      parts.box.style.background = theme.background || "";
      term = { t, cols, rows: rowsN, ansi: "", histHost, screenHost, opts: { fontFamily: t.options.fontFamily, fontSize: t.options.fontSize, fontWeight: t.options.fontWeight, lineHeight: t.options.lineHeight, letterSpacing: t.options.letterSpacing, theme } };
    }
    if (term.cols !== cols || term.rows !== rowsN) {
      term.t.resize(cols, rowsN);
      // Rows scrolled off a narrower or wider screen are another history.
      if (term.cols !== cols) dropHistory();
      term.cols = cols;
      term.rows = rowsN;
      term.ansi = "";
      term.used = 0;
    }
    const mouse = v.mouse || "";
    if (term.mouse !== mouse) {
      term.mouse = mouse;
      // An app that reads the mouse keeps its own history: the rows above
      // the screen are not what it shows, and a swipe turns its wheel.
      if (mouse) {
        dropHistory();
        term.histHost.replaceChildren();
        term.histHost.classList.add("hidden");
      }
    }
    if (term.ansi === v.ansi) return;
    term.ansi = v.ansi;
    if (hist) hist.stale = true;
    pumpHistory();
    const frame = screenFrame(v);
    if (!frame) return;
    term.t.write("\x1b[0m\x1b[H\x1b[2J");
    term.t.write(frame.bytes);
    term.t.write(`\x1b[${frame.row + 1};${frame.col + 1}H\x1b[?25${frame.hidden ? "l" : "h"}`, () => {
      fitTerminal();
      keepLatestInView();
    });
    syncFit();
  }

  /// Ask for the scrollback when historyAsk says so: its first page, more
  /// rows near the top, and again as the screen moves on.
  function pumpHistory() {
    if (!term || term.mouse || !parts || view.kind !== "session" || document.visibilityState !== "visible") return;
    const m = current();
    if (!m) return;
    const key = `${m.url} ${view.id}`;
    if (hist && hist.key !== key) dropHistory();
    const scroll = parts.scroll;
    // How far under the view the history ends (the screen's top edge).
    const junction = term.screenHost.getBoundingClientRect().top - scroll.getBoundingClientRect().bottom;
    const ask = historyAsk(hist, { now: Date.now(), nearLatest: junction < scroll.clientHeight, nearTop: scroll.scrollTop < scroll.clientHeight });
    if (!ask) return;
    if (!hist) hist = { key, t: null, want: 0, rows: 0, total: 0, at: 0, stale: false, busy: false, gone: false, timer: 0 };
    clearTimeout(hist.timer);
    if (ask.inMs > 0) {
      hist.timer = setTimeout(pumpHistory, ask.inMs);
      return;
    }
    fetchHistory(m, hist, ask.rows);
  }

  async function fetchHistory(m, h, want) {
    h.busy = true;
    h.stale = false;
    const r = await call(m, sessionPath("history") + `?rows=${want}`, undefined, 15000);
    if (hist !== h) return;
    h.busy = false;
    h.at = Date.now();
    h.want = want;
    // An older clash has no such route: the screen alone, as before.
    if (!r.ok) {
      if (r.status === 404) h.gone = true;
      else h.stale = true;
      return;
    }
    const v = historyView(r.body);
    if (!term || v.cols !== term.cols) {
      h.stale = true;
      return;
    }
    paintHistory(h, v);
  }

  /// The scrollback, drawn above the screen in the screen's own look. What
  /// the view shows stays in place: the loaded rows grow upwards.
  function paintHistory(h, v) {
    h.rows = v.rows;
    h.total = v.total;
    term.histHost.classList.toggle("hidden", !v.rows);
    if (!v.rows) return;
    if (!h.t) {
      h.t = new Terminal({ cols: term.cols, rows: v.rows, disableStdin: true, cursorBlink: false, scrollback: 0, ...term.opts });
      h.t.open(term.histHost);
      if (h.t.textarea) {
        h.t.textarea.readOnly = true;
        h.t.textarea.tabIndex = -1;
        h.t.textarea.setAttribute("inputmode", "none");
      }
    }
    const fromBottom = parts.scroll.scrollHeight - parts.scroll.scrollTop;
    const bin = atob(v.ansi);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    if (h.t.rows !== v.rows || h.t.cols !== term.cols) h.t.resize(term.cols, v.rows);
    // Cleared and redrawn in one write, so no frame shows it blank.
    h.t.write("\x1b[0m\x1b[H\x1b[2J\x1b[?25l");
    h.t.write(bytes, () => {
      if (hist !== h || !parts) return;
      fitTerminal();
      if (stuck) keepLatestInView();
      else parts.scroll.scrollTop = parts.scroll.scrollHeight - fromBottom;
      pumpHistory();
    });
  }

  /// The latest line stays in view unless the screen was scrolled up to read.
  function keepLatestInView() {
    if (parts && stuck) parts.scroll.scrollTop = parts.scroll.scrollHeight;
  }

  /// Scale the terminal: fitted to the columns in use, or to `zoom` (a pinch
  /// in progress; else the saved one). Wider than the box scrolls sideways.
  function fitTerminal(zoom) {
    if (!term || !parts || !parts.scale.querySelector(".xterm-screen")) return;
    if (!parts.box.clientWidth) return; // hidden: nothing to measure
    const fullWidth = parts.scale.offsetWidth;
    const cell = (fullWidth - 12) / term.cols;
    // The widest in use so far: the text must not change size as output streams.
    term.used = Math.max(term.used || 0, usedColumns(screen && screen.lines, term.cols));
    const k = termScale({
      boxWidth: parts.box.clientWidth,
      fullWidth,
      usedWidth: term.used * cell + 12,
      fontSize: term.t.options.fontSize,
      zoom: zoom !== undefined ? zoom : pinching ? termK : termZoom,
    });
    termK = k;
    parts.scale.style.transform = k !== 1 ? `scale(${k})` : "";
    parts.fit.style.width = `${Math.ceil(fullWidth * k)}px`;
    parts.fit.style.height = `${Math.ceil(parts.scale.offsetHeight * k)}px`;
  }

  function toggleZoom() {
    termZoom = termZoom == null ? 1 : null;
    saveZoom();
    buzz(6);
    fitTerminal();
    if (parts) parts.pan.scrollLeft = 0;
    keepLatestInView();
    showZoomTag();
    renderSession();
  }

  let zoomTagTimer = 0;
  function showZoomTag() {
    if (!parts) return;
    parts.zoomTag.textContent = termZoom == null && !pinching ? `Fit · ${Math.round(termK * 100)}%` : `${Math.round(termK * 100)}%`;
    parts.zoomTag.classList.add("on");
    clearTimeout(zoomTagTimer);
    zoomTagTimer = setTimeout(() => parts && parts.zoomTag.classList.remove("on"), 900);
  }

  /// A screen whose app reads the mouse (Claude Code's full-screen view)
  /// scrolls itself: a swipe past the edge of what the page scrolls, or a
  /// wheel, turns the session's wheel at the cell under it, and a flick
  /// glides on. docs/remote.md → Its history, above the screen.
  const TURN_ROWS = 2; // rows of finger travel per wheel turn
  function wireWheel(box, scroll) {
    let last = null; // the finger: { x, y, at, v, axis }
    let acc = 0; // travel not yet turned, in px
    let glide = 0;
    const cellAt = (x, y) => {
      const s = term && term.screenHost.querySelector(".xterm-screen");
      if (!s) return null;
      const r = s.getBoundingClientRect();
      const w = r.width / term.cols;
      const h = r.height / term.rows;
      if (!(w > 0 && h > 0)) return null;
      const at = (v, n) => Math.max(0, Math.min(n - 1, Math.floor(v)));
      return { col: at((x - r.left) / w, term.cols), row: at((y - r.top) / h, term.rows), h };
    };
    const atEdge = (older) => (older ? scroll.scrollTop <= 0 : scroll.scrollTop + scroll.clientHeight >= scroll.scrollHeight - 4);
    // The content moved `dy` px (> 0 brings older rows): true when it went
    // to the session's wheel.
    const move = (dy, x, y) => {
      if (!term || !term.mouse || !dy || !atEdge(dy > 0)) {
        acc = 0;
        return false;
      }
      const c = cellAt(x, y);
      if (!c) return false;
      acc += dy;
      const step = c.h * TURN_ROWS;
      const n = Math.trunc(acc / step);
      if (n) {
        acc -= n * step;
        turnWheel(-n, c.col, c.row);
      }
      return true;
    };
    box.addEventListener(
      "touchstart",
      (e) => {
        cancelAnimationFrame(glide);
        acc = 0;
        if (e.touches.length !== 1) {
          last = null;
          return;
        }
        const t = e.touches[0];
        last = { x: t.clientX, y: t.clientY, at: performance.now(), v: 0, axis: "" };
      },
      { passive: true }
    );
    box.addEventListener(
      "touchmove",
      (e) => {
        if (!last || e.touches.length !== 1) return;
        const t = e.touches[0];
        const dx = t.clientX - last.x;
        const dy = t.clientY - last.y;
        // A sideways pan of a zoomed screen is the page's.
        if (!last.axis) {
          if (Math.abs(dx) + Math.abs(dy) < 6) return;
          last.axis = Math.abs(dy) >= Math.abs(dx) ? "y" : "x";
        }
        const now = performance.now();
        if (last.axis === "y") {
          move(dy, t.clientX, t.clientY);
          // px/ms, capped: a flick glides, never flings the whole history.
          last.v = Math.max(-3, Math.min(3, dy / Math.max(1, now - last.at)));
        }
        Object.assign(last, { x: t.clientX, y: t.clientY, at: now });
      },
      { passive: true }
    );
    box.addEventListener(
      "touchend",
      () => {
        const f = last;
        last = null;
        if (!f || f.axis !== "y" || !term || !term.mouse || performance.now() - f.at > 80) return;
        let v = f.v;
        let at = performance.now();
        const step = (now) => {
          const dt = now - at;
          at = now;
          v *= Math.pow(0.995, dt);
          if (Math.abs(v) < 0.05 || !move(v * dt, f.x, f.y)) return;
          glide = requestAnimationFrame(step);
        };
        glide = requestAnimationFrame(step);
      },
      { passive: true }
    );
    box.addEventListener(
      "wheel",
      (e) => {
        if (!term || !term.mouse) return;
        const c = cellAt(e.clientX, e.clientY);
        const px = e.deltaMode === 1 ? e.deltaY * (c ? c.h : 16) : e.deltaMode === 2 ? e.deltaY * scroll.clientHeight : e.deltaY;
        if (move(-px, e.clientX, e.clientY)) e.preventDefault();
      },
      { passive: false }
    );
  }

  // Wheel turns on their way, one request at a time: { id, turns, col, row, busy }.
  let wheel = null;
  function turnWheel(turns, col, row) {
    const m = current();
    if (!m || view.kind !== "session") return;
    if (!wheel || wheel.id !== view.id) wheel = { id: view.id, turns: 0, col, row, busy: false };
    Object.assign(wheel, { turns: wheel.turns + turns, col, row });
    if (!wheel.busy) sendWheel(m, wheel);
  }
  async function sendWheel(m, w) {
    w.busy = true;
    while (w.turns && wheel === w) {
      const turns = Math.max(-30, Math.min(30, w.turns));
      w.turns -= turns;
      const r = await call(m, sessionPath("scroll", w.id), { turns, col: w.col, row: w.row });
      // Refused (an older clash, the screen gave up the mouse): what was
      // still to send is dropped, not piled up.
      if (!r.ok) w.turns = 0;
    }
    w.busy = false;
  }

  /// Two fingers zoom the terminal, keeping what is under them in place; the
  /// page itself never zooms over it (touch-action, iOS gesture events).
  let pinching = null;
  function wirePinch(box) {
    const span = (t) => Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY);
    const mid = (t) => [(t[0].clientX + t[1].clientX) / 2, (t[0].clientY + t[1].clientY) / 2];
    box.addEventListener(
      "touchstart",
      (e) => {
        if (e.touches.length !== 2 || !term) return;
        const r = parts.fit.getBoundingClientRect();
        const [mx, my] = mid(e.touches);
        pinching = { d0: span(e.touches) || 1, k0: termK, px: (mx - r.left) / (r.width || 1), py: (my - r.top) / (r.height || 1) };
      },
      { passive: true }
    );
    box.addEventListener(
      "touchmove",
      (e) => {
        if (!pinching || e.touches.length !== 2) return;
        if (e.cancelable) e.preventDefault();
        fitTerminal((pinching.k0 * span(e.touches)) / pinching.d0);
        const r = parts.fit.getBoundingClientRect();
        const [mx, my] = mid(e.touches);
        parts.pan.scrollLeft += r.left + pinching.px * r.width - mx;
        parts.scroll.scrollTop += r.top + pinching.py * r.height - my;
        showZoomTag();
      },
      { passive: false }
    );
    const end = (e) => {
      if (!pinching || e.touches.length >= 2) return;
      pinching = null;
      termZoom = termK;
      saveZoom();
      renderSession();
    };
    box.addEventListener("touchend", end);
    box.addEventListener("touchcancel", end);
    for (const g of ["gesturestart", "gesturechange"]) box.addEventListener(g, (e) => e.preventDefault());
  }

  /// Keep a tap on the dock from taking focus off the composer or the live
  /// screen: the phone keyboard stays up while you press Esc, an arrow or Send.
  function keepFocus(b) {
    b.addEventListener("mousedown", (e) => e.preventDefault());
    b.addEventListener("pointerdown", (e) => {
      if (parts && (document.activeElement === parts.ta || document.activeElement === parts.liveIn)) e.preventDefault();
    });
    return b;
  }

  // ── Conversation or terminal (docs/remote.md → Conversation) ──
  // The session's screen is the desktop's Conversation view (conv-view.js)
  // unless this device chose the terminal; the switch is in the session bar.

  let facePick = (() => {
    try {
      return store ? store.getItem(REMOTE_FACE_KEY) : null;
    } catch (_) {
      return null;
    }
  })();
  const faceOffered = () => {
    const row = view.kind === "session" ? sessionRowOf(view.id) : null;
    return !!row && remoteFace("conv", { actions: actionsOn(), wild: !!row.wild_pid }) === "conv";
  };
  const faceNow = () => (faceOffered() ? remoteFace(facePick, { actions: true, wild: false }) : "term");

  function setFace(face) {
    facePick = face;
    try {
      if (store) face === "term" ? store.setItem(REMOTE_FACE_KEY, "term") : store.removeItem(REMOTE_FACE_KEY);
    } catch (_) {}
    buzz(6);
    if (face === "term") startScreen();
    else releaseFit();
    renderSession();
    if (face !== "term") return;
    // Shown again: it may have turned or been resized since.
    syncFit();
    fitTerminal();
    keepLatestInView();
  }

  let convOpen = null; // { id, ctl }: the conversation mounted in the session view
  const convQueued = new Map(); // session id → its follow-ups waiting
  const convMemory = new Map();
  let convQueuedAt = 0;

  /// One conversation command, as the open machine's route for it.
  async function convInvoke(cmd, args) {
    const req = convRequest(cmd, args);
    if (!req) throw `not available from this device: ${cmd}`;
    if ("value" in req) return req.value;
    const m = current();
    if (!m) throw "no machine";
    const r = await call(m, sessionPath(req.path, args.sessionId), req.body, 15000);
    // The refusal's own text: the view reads its leading code.
    if (!r.ok) throw r.message || actionError(r.status);
    if (cmd === "get_session_turns" && r.body && r.body.caps) r.body.caps = deviceCaps(r.body.caps, typing());
    return r.body;
  }

  async function convRefreshQueued() {
    const m = current();
    const id = convOpen && convOpen.id;
    if (!m || !id) return;
    convQueuedAt = Date.now();
    const r = await call(m, sessionPath("queued", id));
    if (r.ok) convQueued.set(id, (r.body && r.body.queued) || []);
  }

  /// A button locked while its work runs, as the desktop's.
  async function convBusy(btn, work) {
    if (!btn) return work();
    if (btn.dataset.busy) return;
    btn.dataset.busy = "1";
    btn.classList.add("busy");
    btn.disabled = true;
    try {
      return await work();
    } finally {
      delete btn.dataset.busy;
      btn.classList.remove("busy");
      btn.disabled = false;
    }
  }

  /// Send each file to the open session's machine (`/upload`), which keeps it
  /// beside the files dropped on the desktop and answers its path there.
  async function uploadFiles(files) {
    const m = current();
    if (!m || !convOpen) throw new Error("no session open");
    const paths = [];
    for (const f of files) {
      const ctl = new AbortController();
      const timer = setTimeout(() => ctl.abort(), 120000);
      try {
        const res = await fetch(`${m.url}/api/sessions/${encodeURIComponent(convOpen.id)}/upload?name=${encodeURIComponent(f.name || "image")}`, {
          method: "POST",
          headers: { Authorization: `Bearer ${m.token}`, "ngrok-skip-browser-warning": "1", "Content-Type": "application/octet-stream" },
          body: f,
          signal: ctl.signal,
        });
        if (!res.ok) throw new Error(res.status === 403 ? "this device may not send to sessions" : (await refusal(res)) || `HTTP ${res.status}`);
        const body = await res.json();
        paths.push(String(body.path));
      } catch (e) {
        throw e && e.name === "AbortError" ? new Error("the upload timed out") : e;
      } finally {
        clearTimeout(timer);
      }
    }
    return paths;
  }

  const pictureViewer = ImageViewer.create({ svgIcon, overlay: () => {} });

  const convView = ConvView.create({
    invoke: convInvoke,
    keeperEl: el,
    svgIcon,
    renderMarkdown: (target, text) => {
      renderMd(target, text);
      dressMd(target);
    },
    busyButton: convBusy,
    flashToast: flash,
    uiAlert: (text) => flash(String(text)),
    dlog: () => {},
    // A phone drops no files on the page; it pastes or picks them.
    dragHasFiles: () => false,
    droppedPaths: (dt) => uploadFiles([...((dt && dt.files) || [])]),
    imageUrl: async () => "",
    showPictures: pictureViewer.show,
    // A long press, where the browser reports one, opens the viewer itself.
    pictureMenu: (_ev, pic) => pic.view(),
    refreshQueuedPrompts: convRefreshQueued,
    refreshSessions: () => void tick(),
    tabOpen: (key) => !!convOpen && convOpen.id === key && view.kind === "session" && view.id === key,
    tabActive: (key) => !!convOpen && convOpen.id === key,
    queuedFor: (sid) => convQueued.get(sid) || [],
    memory: () => convMemory,
  });

  /// Mount the session's conversation (once per visit), and keep its queue fresh.
  function showConversation(row) {
    const id = view.id;
    if (convOpen && convOpen.id !== id) dropConversation();
    if (!convOpen && row) {
      parts.conv.replaceChildren();
      convOpen = { id, ctl: null };
      convOpen.ctl = convView.mountConversation(parts.conv, {
        tabKey: id,
        project: row.project || "",
        sessionId: id,
        agentId: null,
        title: () => displayName(sessionRowOf(id) || row),
        kind: "Conversation",
        live: () => !!(sessionRowOf(id) || {}).is_running,
        session: () => sessionRowOf(id) || null,
        cwd: () => null,
        shell: false,
        composer: true,
        openLabel: "Terminal",
        openTitle: "Show this session's terminal instead",
        openSession: () => setFace("term"),
        openSubagent: (agentId, row) => subagentSheet(id, agentId, row),
        // The page's bars carry the title and status; the rail's 🔍 opens the search.
        tools: "hidden",
      });
    }
    if (convOpen && convOpen.ctl && convFindNext && convFindNext.id === id) {
      convOpen.ctl.find(convFindNext.query);
      convFindNext = null;
    }
    if (convOpen && Date.now() - convQueuedAt > 3000) convRefreshQueued();
  }

  /// One subagent of session `id`, read in full in a sheet over the
  /// conversation.
  function subagentSheet(id, agentId, row) {
    let reader = null;
    const working = () => ((convOpen && convOpen.ctl && convOpen.ctl.rawCards) || []).some((c) => c.id === agentId && c.state === "working");
    openSheet(
      (host) => {
        sheetHead(host, row.title, row.kind);
        const box = el("div", "r-sub conv-host");
        host.append(box);
        reader = convView.mountConversation(box, {
          tabKey: id,
          project: "",
          sessionId: id,
          agentId,
          title: row.title,
          kind: "Subagent",
          live: working,
          tools: "hidden",
        });
      },
      () => reader && reader.stop()
    );
  }

  function dropConversation() {
    if (convOpen && convOpen.ctl) convOpen.ctl.stop();
    convOpen = null;
    if (parts) parts.conv.replaceChildren();
  }

  function renderSession() {
    if (view.kind !== "session" || !parts) return;
    renderChrome();
    const row = sessionRowOf(view.id);
    const may = actionsOn() && !!row && !row.wild_pid;
    const running = !!(row && row.is_running);
    parts.ring.className = `status-ring ${row ? statusClass(row) : ""}`;
    const metaKey = row ? JSON.stringify([row.agent, row.status, row.is_running, row.git_branch, row.project_path]) : "";
    if (parts.metaKey !== metaKey) {
      parts.metaKey = metaKey;
      parts.meta.replaceChildren();
      if (row) {
        const st = statusInfo(row);
        // The session list's badge: the phone composer leaves the agent to it.
        const ag = agentBadge(row.agent);
        const badge = el("span", "agent-badge", ag.short);
        badge.title = ag.name;
        parts.meta.append(el("span", `status-label ${st.cls}`, `${st.icon} ${st.label}`), badge);
        if (row.git_branch) parts.meta.append(el("span", "branch", row.git_branch));
        if (row.project_path) parts.meta.append(el("span", "dim", String(row.project_path).split("/").pop()));
      }
    }
    // "Live" while the watch answers, whether or not the screen changed.
    const fresh = running && screenOkAt && Date.now() - screenOkAt < 20000;
    const face = faceNow();
    const asConv = face === "conv";
    parts.faces.classList.toggle("hidden", !faceOffered());
    for (const b of parts.faceBtns) {
      b.classList.toggle("on", b.dataset.face === face);
      b.setAttribute("aria-checked", String(b.dataset.face === face));
    }
    parts.conv.classList.toggle("hidden", !asConv);
    if (asConv) showConversation(row);
    else dropConversation();
    parts.live.classList.toggle("hidden", !running || asConv);
    parts.live.classList.toggle("off", !fresh);
    parts.liveText.textContent = fresh ? "Live" : "Connecting…";
    parts.more.classList.toggle("hidden", !row);

    // A running lead's team: how many teammates it has. Their tasks and
    // messages are on the desktop's team tab.
    const mates = running ? Number(row.teammates) || 0 : 0;
    parts.team.classList.toggle("hidden", !mates);
    parts.teamText.textContent = mates ? `Leads a team of ${mates} teammate${mates === 1 ? "" : "s"}. Stopping or reloading it ends them.` : "";
    const up = nextNeedingYou(data && data.sessions, view.id);
    const upRow = up && sessionRowOf(up.id);
    parts.next.classList.toggle("hidden", !upRow);
    if (upRow) {
      const label = `◆ ${displayName(upRow)} is asking${up.more ? ` · ${up.more} more` : ""}`;
      if (parts.next.dataset.to !== up.id || parts.next.firstChild.textContent !== label) {
        parts.next.dataset.to = up.id;
        parts.next.replaceChildren(el("span", null, label), el("b", null, "Go ›"));
        parts.next.onclick = () => open({ kind: "session", id: up.id });
      }
    }
    parts.note.textContent = sendNote ? sendNote.text : "";
    parts.note.className = `r-send-note ${sendNote ? sendNote.tone : "hidden"}`;
    parts.err.textContent = sessionError;
    parts.err.classList.toggle("hidden", !sessionError);
    // The conversation reads a stashed session and starts it on a message.
    parts.stashed.classList.toggle("hidden", !(row && !running && may) || asConv);
    // A session that is not running has no screen to show.
    parts.box.classList.toggle("hidden", (!!row && !running) || asConv);
    const liveOk = liveAllowed();
    if (!liveOk && document.activeElement === parts.liveIn) parts.liveIn.blur();
    const liveOn = liveOk && document.activeElement === parts.liveIn;
    parts.box.classList.toggle("live", liveOn);
    parts.liveTag.classList.toggle("hidden", !liveOn);

    // Never drawn while hidden: xterm would measure nothing and stay blank.
    const boxShown = !parts.box.classList.contains("hidden");
    if (boxShown && screen && screen.view && screen.view.ansi) paintTerminal(screen.view);
    else if (!term) {
      const wait = !row ? (justStarted(view.id) ? "Starting the session…" : "That session is gone.") : running ? (screen ? screenTail(screen.lines).join("\n") || "Empty screen." : "Loading the screen…") : "No screen: the session is not running.";
      if (parts.scale.textContent !== wait) parts.scale.replaceChildren(el("div", "r-term-wait", wait));
    }

    // The prompt on screen: its options as big buttons. Both rows are
    // rebuilt only when what they show changes (dockSignature).
    const armedNow = armed && Date.now() - armed.at < ARM_MS ? armed.id : null;
    const choices = running ? choiceButtons(screen && screen.prompt) : [];
    parts.sheet.classList.toggle("hidden", !choices.length || !may);
    const question = (screen && screen.prompt && screen.prompt.question) || "Choose an option";
    const choiceSig = dockSignature(choices, { question, typing: typing(), armed: armedNow });
    if (parts.choiceSig !== choiceSig) {
      parts.choiceSig = choiceSig;
      parts.question.replaceChildren(el("span", "r-sheet-tag", "ASKING"), el("span", null, question));
      parts.choices.replaceChildren(
        ...choices.map((c) => {
          const id = `choice-${c.key}`;
          const text = c.label.replace(/^\d · /, "");
          const b = button("", `wf-decision-option${isArmed(id) ? " armed" : ""}`, () => press(typing() ? { ...c, confirm: false } : c, id));
          b.append(el("span", "wf-decision-key", c.key), el("span", "wf-decision-option-text", isArmed(id) ? `Tap again: ${text}` : text));
          return keepFocus(b);
        })
      );
    }
    const keys = keyBar(typing());
    const keySig = dockSignature(keys, { typing: typing(), armed: armedNow });
    if (parts.keySig !== keySig) {
      parts.keySig = keySig;
      parts.keys.replaceChildren(
        ...keys.map((k) => {
          const id = `key-${k.key}`;
          const b = button(isArmed(id) ? `Tap again: ${k.label}` : k.label, `r-key${isArmed(id) ? " armed" : ""}`, () => press(k, id));
          return keepFocus(b);
        })
      );
    }
    parts.keys.classList.toggle("hidden", !running);
    parts.form.classList.toggle("hidden", !running);
    paintComposer();
    if (!running) parts.hint.classList.add("hidden");
    parts.dock.classList.toggle("hidden", !may || !running || asConv);
    measureBottom();
  }

  /// A tap on a key or choice: armed buttons send on the second tap.
  async function press(b, id) {
    const step = tapButton(b, armed, id, Date.now());
    armed = step.armed;
    if (step.do === "arm") {
      buzz(10);
      renderSession();
      setTimeout(renderSession, ARM_MS + 50);
      return;
    }
    buzz(18);
    const m = current();
    if (!m) return;
    const sid = view.id;
    const r = await afterLive(() => (b.shown ? call(m, sessionPath("conv-key", sid), { key: b.key, shown: b.shown }) : call(m, sessionPath("keys", sid), { key: b.key })));
    if (view.kind !== "session" || view.id !== sid) return;
    say(r.ok ? `${b.label} sent ✓` : notSent(r, false), r.ok ? "ok" : "bad");
  }

  /// How the screen is shown, as two switches that say what they do.
  function displayChoices() {
    const choice = (on, title, what, flip) => {
      const row = el("label", `r-check${on ? " on" : ""}`);
      const cb = el("input");
      cb.type = "checkbox";
      cb.checked = on;
      cb.onchange = () => {
        row.classList.toggle("on", cb.checked);
        flip();
      };
      const text = el("span", "r-check-t");
      text.append(el("b", null, title), el("span", "hint", what));
      row.append(cb, text);
      return row;
    };
    const out = [el("div", "section-label r-sheet-label", "SCREEN")];
    if (actionsOn()) out.push(choice(fitOn, "Lay it out for this device", "The session redraws at this screen's width while you look at it. The desktop gets its size back when you leave.", toggleFit));
    out.push(choice(termZoom == null, "Fit the text to the width", "Off: the desktop's text size, panned sideways. Pinch or double-tap the screen any time.", toggleZoom));
    return out;
  }

  /// A button that asks before it acts: the first tap arms it and shows
  /// `again`, the second (within ARM_MS) runs.
  function twoTap(label, cls, again, run) {
    let armedAt = 0;
    const b = button(label, cls, () => {
      if (Date.now() - armedAt <= ARM_MS) return run();
      armedAt = Date.now();
      b.textContent = again;
      b.classList.add("armed");
      buzz(10);
      setTimeout(() => {
        b.textContent = label;
        b.classList.remove("armed");
      }, ARM_MS);
    });
    return b;
  }

  /// The session's sheet: where it runs, and start / reload / stash /
  /// remove. What the desktop confirms (a turn in flight, a lead's
  /// teammates) takes a second tap.
  function sessionSheet() {
    const id = view.id;
    const row = sessionRowOf(id);
    if (!row) return;
    openSheet((host) => {
      const st = statusInfo(row);
      sheetHead(host, displayName(row), [st.label, row.git_branch, row.project_path].filter(Boolean).join(" · "));
      if (!actionsOn() || row.wild_pid) {
        host.append(el("p", "hint", row.wild_pid ? "This session runs outside clash: take it over from the desktop." : "Actions are off on that clash: turn on Settings › Remote access › Allow actions."));
        return;
      }
      if (row.is_running) host.append(...displayChoices());
      const list = el("div", "r-sheet-acts");
      const run = (what) => () => {
        closeSheet();
        sessionAct(what, id);
      };
      const mates = row.is_running ? Number(row.teammates) || 0 : 0;
      list.append(button("± See its changes", "r-btn wide", () => sessionChanges(row)));
      const guarded = (label, cls, what, extra) => {
        const why = mates ? `its ${mates === 1 ? "teammate stops" : `${mates} teammates stop`} for good.` : extra;
        return why ? twoTap(label, cls, `Tap again — ${why}`, run(what)) : button(label, cls, run(what));
      };
      if (row.is_running) {
        const busy = ["Thinking", "Prompting", "Waiting", "Starting"].includes(row.status) ? "a turn in flight is cut short." : "";
        list.append(guarded("⟳ Reload on the newest binary", "r-btn wide", "reload", busy), guarded("⏸ Stash — stop it, keep it resumable", "r-btn wide", "stash", ""));
      } else list.append(button("▶ Start — it resumes its conversation", "r-btn wide primary", run("start")));
      list.append(twoTap("✕ Remove", "r-btn wide danger", mates ? "Tap again — it and its team are removed" : "Tap again to remove it", run("kill")));
      host.append(list);
    });
  }

  /// Start, reload, stash or remove a session. Removing takes it off the
  /// list, so the view goes back; the others stay on it.
  async function sessionAct(what, id = view.id) {
    const m = current();
    if (!m) return;
    flash({ start: "Starting…", reload: "Reloading on the newest binary…", stash: "Stashing…", kill: "Removing…" }[what]);
    const r = await call(m, sessionPath(what, id), {}, 20000);
    const here = view.kind === "session" && view.id === id;
    if (!r.ok) {
      if (here) {
        sessionError = actionError(r.status);
        renderSession();
      } else flash(actionError(r.status));
      return;
    }
    flash({ start: "Started — it resumes its conversation", reload: "Reloaded on the newest binary", stash: "Stashed — it stays resumable", kill: "Removed" }[what]);
    if (here && what === "kill") back();
    else if (here && what !== "stash") startScreen();
    await tick();
  }

  // ── The changes, read only (diff-view.js, the desktop's diff viewer) ───

  const DIFF_OPEN_LINES = 400; // a longer file starts folded

  /// The changes at `path(since)` in a sheet: `faces` are the ways to look
  /// at them (`[value, label]`), none for a workflow item.
  function changesSheet(title, path, faces = []) {
    const DV = window.DiffView;
    let since = faces.length ? faces[0][0] : "";
    let seq = 0;
    openSheet((host) => {
      sheetHead(host, title);
      const seg = el("div", "r-seg r-diff-seg");
      const sum = el("div", "hint r-diff-sum");
      const files = el("div", "r-diff");
      if (faces.length) host.append(seg);
      host.append(sum, files);
      const load = async () => {
        const mine = ++seq;
        seg.replaceChildren(
          ...faces.map(([value, label]) =>
            button(label, value === since ? "on" : "", () => {
              since = value;
              load();
            })
          )
        );
        sum.textContent = "";
        files.replaceChildren(loading());
        const m = current();
        const r = m ? await call(m, path(since), undefined, 20000) : { error: "no machine" };
        if (mine !== seq || !files.isConnected) return;
        if (!r.ok) {
          const p = DV.diffProblem(r.message || actionError(r.status));
          files.replaceChildren(emptyNote("∅", `${p.title}. ${p.detail}`));
          return;
        }
        const list = parseUnifiedDiff(r.body.text);
        if (!list.length) {
          files.replaceChildren(emptyNote("✓", r.body.more ? "These changes are too large for the phone. Open them on the desktop." : since === "branch" ? "Nothing changed on this branch." : "No changes."));
          return;
        }
        const stats = list.map(DV.fileStats);
        const count = (key) => stats.reduce((n, s) => n + s[key], 0);
        const changed = list.length + r.body.more;
        sum.append(`${changed} file${changed === 1 ? "" : "s"} `, el("span", "add", `+${count("adds")}`), " ", el("span", "del", `−${count("dels")}`));
        files.replaceChildren(...list.map((f) => diffFileCard(f, list.length === 1)));
        if (r.body.more) files.append(el("p", "hint", `${r.body.more} more file${r.body.more === 1 ? " is" : "s are"} left out: too large for the phone. Open the changes on the desktop to see everything.`));
      };
      load();
    });
  }

  /// One changed file: its name and counts, its lines under it when open.
  function diffFileCard(f, only) {
    const DV = window.DiffView;
    const path = diffFilePath(f);
    const status = DV.fileStatus(f);
    const { adds, dels } = DV.fileStats(f);
    const card = el("section", "dv-file");
    const head = el("button", "dv-file-head");
    head.type = "button";
    const at = path.lastIndexOf("/") + 1;
    const name = el("span", "dv-file-path");
    name.append(el("b", null, path.slice(at)), el("span", "dim", at ? ` ${path.slice(0, at - 1)}` : ""));
    const stat = el("span", "dv-file-stat");
    stat.append(el("span", "add", `+${adds}`), el("span", "del", `−${dels}`));
    head.append(el("span", `dv-badge s-${status}`, DV.STATUS_LETTERS[status]), name, stat);
    const body = el("div", "dv-file-body");
    let shown = false;
    const show = (on) => {
      shown = on;
      if (on && !body.firstChild) body.innerHTML = DV.fileBodyHtml(f, status, "unified");
      body.classList.toggle("hidden", !on);
      card.classList.toggle("collapsed", !on);
      head.setAttribute("aria-expanded", String(on));
    };
    head.onclick = () => show(!shown);
    show(only || adds + dels <= DIFF_OPEN_LINES);
    card.append(head, body);
    return card;
  }

  const sessionChanges = (row) =>
    changesSheet(`Changes in ${displayName(row)}`, (since) => `${sessionPath("diff", row.id)}?since=${since}`, [
      ["head", "Not committed"],
      ["branch", "This branch"],
    ]);
  const itemChanges = (item) => changesSheet("Changes", () => itemPath(item, "diff"));

  // ── Search every past conversation ──────────────────────────────────

  let searchSeq = 0;
  /// What the conversations of that machine say about `query`, in a sheet.
  function searchSheet(query) {
    const mine = ++searchSeq;
    openSheet((host) => {
      sheetHead(host, `“${query}”`);
      const list = el("div", "r-found");
      const foot = el("p", "hint", "");
      host.append(list, foot);
      list.append(loading());
      (async () => {
        const m = current();
        const r = m ? await call(m, `/api/search?q=${encodeURIComponent(query)}`, undefined, 25000) : { error: "no machine" };
        if (mine !== searchSeq || !list.isConnected) return;
        if (!r.ok) {
          list.replaceChildren(emptyNote("∅", r.status === 404 ? "That clash is too old to search its conversations." : r.message || actionError(r.status)));
          return;
        }
        foot.textContent = foundSummary(r.body);
        list.replaceChildren(...r.body.found.map((f) => searchRow(f, query)));
      })();
    });
  }

  /// A result, which opens its session's conversation on what was found.
  function searchRow(f, query) {
    const s = sessionRowOf(f.id);
    const row = foundRow(f, query, s && displayName(s));
    // A conversation clash no longer lists has no route here to read it by.
    row.disabled = !s || !!s.wild_pid;
    if (row.disabled) row.append(el("span", "conv-find-where", "No longer in the list: open it from the desktop"));
    row.onclick = () => {
      convFindNext = { id: f.id, query };
      facePick = "conv"; // for this visit: the device keeps its own choice
      open({ kind: "session", id: f.id });
    };
    return row;
  }
  /// What the next conversation opened is to be searched for.
  let convFindNext = null;

  // ── A new session: a folder of that machine, a name, an agent ──────────

  /// The folders the machine's sessions use, most used first — what a new
  /// session is usually started in.
  function knownFolders() {
    const count = new Map();
    for (const s of (data && data.sessions) || []) {
      const dir = s.cwd || s.project_path;
      if (dir) count.set(dir, (count.get(dir) || 0) + 1);
    }
    return [...count.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])).map(([d]) => d);
  }

  /// A folder of that machine: one its sessions use, or a typed path.
  /// `first`: a folder to offer before the known ones (a preset's project);
  /// `changed` runs whenever the folder does.
  /// "Another folder…" starts from the default directory, where the next
  /// folder's name is typed.
  function folderPicker(first, changed = () => {}) {
    const folders = knownFolders();
    if (first && !folders.includes(first)) folders.unshift(first);
    const pick = el("select");
    for (const d of folders) {
      const o = el("option", null, d.replace(/^\/Users\/[^/]+/, "~"));
      o.value = d;
      pick.append(o);
    }
    const other = el("option", null, "Another folder…");
    other.value = "";
    pick.append(other);
    if (first) pick.value = first;
    const path = el("input");
    path.type = "text";
    path.placeholder = "/Users/you/code/project";
    path.autocapitalize = "off";
    path.autocomplete = "off";
    path.spellcheck = false;
    path.value = pick.value;
    path.classList.toggle("hidden", folders.length > 0);
    pick.onchange = () => {
      path.value = pick.value || folderPrefix(data.defaultCwd || first);
      path.classList.toggle("hidden", !!pick.value);
      if (!pick.value) {
        path.focus();
        path.setSelectionRange(path.value.length, path.value.length);
      }
      changed();
    };
    path.oninput = () => changed();
    return { nodes: [pick, path], value: () => (path.value || pick.value || "").trim().replace(/(.)\/+$/, "$1") };
  }

  /// Run a form's submit once: the button says it is busy, a second tap
  /// does nothing, and a refusal shows under the form.
  async function submitOnce(b, busy, err, run) {
    if (b.disabled) return;
    const label = b.textContent;
    b.disabled = true;
    b.textContent = busy;
    err.classList.add("hidden");
    const problem = await run();
    b.disabled = false;
    b.textContent = label;
    if (!problem) return;
    err.textContent = problem;
    err.classList.remove("hidden");
  }

  function renderNew(host) {
    if (host._built) return;
    if (!data || data.url !== selected) {
      host.replaceChildren(loading());
      return;
    }
    shell(host, (root) => {
      if (!actionsOn()) {
        root.append(emptyNote("🔒", "Actions are off on that clash: turn on Settings › Remote access › Allow actions."));
        return;
      }
      const session = newSessionForm();
      if (!data.allow.teams) {
        root.append(session);
        return;
      }
      // Teams are on over there: a session alone, or a lead with its team.
      const team = el("div", "r-form hidden");
      const seg = el("div", "r-seg r-new-seg");
      const kinds = [["session", "A session"], ["team", "A team"]].map(([k, label]) => {
        const b = button(label, k === "session" ? "on" : "", () => {
          buzz(4);
          for (const x of kinds) x.classList.toggle("on", x === b);
          session.classList.toggle("hidden", k !== "session");
          team.classList.toggle("hidden", k !== "team");
          if (k === "team" && !team._asked) loadTeamForm(team);
        });
        return b;
      });
      seg.append(...kinds);
      root.append(seg, session, team);
    });
  }

  function newSessionForm() {
    const form = el("form", "r-form");
    // The desktop workspace it is filed in: the one the folder's sessions
    // are in, re-chosen whenever the folder changes, else the list's pick.
    const wss = (data.workspaces && Array.isArray(data.workspaces.list) && data.workspaces.list) || [];
    const listed = wsPick == null || wsPick < 0 ? Number(data.workspaces && data.workspaces.active) || 0 : wsPick;
    let wsAt = listed;
    const wsRow = el("div", "r-wss");
    const wsChips = wss.map((w, i) => {
      const c = button(String((w && w.name) || "").trim() || `Workspace ${i + 1}`, "r-chip", () => {
        buzz(4);
        showWs(i);
      });
      return c;
    });
    wsRow.append(...wsChips);
    const showWs = (i) => {
      wsAt = i;
      wsChips.forEach((c, j) => c.classList.toggle("on", j === i));
    };
    const folder = folderPicker(data.defaultCwd, () => {
      const at = folderWorkspace(data && data.workspaces, data && data.sessions, folder.value());
      if (at != null) showWs(at);
    });
    showWs(folderWorkspace(data.workspaces, data.sessions, folder.value()) ?? listed);
    const name = el("input");
    name.type = "text";
    name.placeholder = "Name (optional)";
    name.maxLength = 120;
    let agent = baseAgent();
    const agents = el("div", "r-agents");
    const agentChips = agentChoices().map(({ value: v, label }) => {
      const c = button(label, `r-chip${v === agent ? " on" : ""}`, () => {
        agent = v;
        buzz(4);
        for (const x of agentChips) x.classList.toggle("on", x.dataset.v === v);
        loadModels();
        loadModes();
      });
      c.dataset.v = v;
      return c;
    });
    agents.append(...agentChips);
    // The agent's own models; hidden while none came (an older desktop).
    const model = el("select");
    const modelField = el("div", "r-model hidden");
    modelField.append(el("label", null, "MODEL"), model);
    const loadModels = async () => {
      const asked = agent;
      model.replaceChildren();
      modelField.classList.add("hidden");
      const m = current();
      const r = m && (await call(m, `/api/models/${encodeURIComponent(asked)}`, undefined, 20000));
      if (!r || !r.ok || !Array.isArray(r.body) || asked !== agent) return;
      for (const g of modelGroups(r.body, "", "").groups) {
        const opts = g.models.map((x) => {
          const o = el("option", null, x.label);
          o.value = x.value;
          return o;
        });
        if (!g.group) model.append(...opts);
        else {
          const box = el("optgroup");
          box.label = g.label;
          box.append(...opts);
          model.append(box);
        }
      }
      modelField.classList.toggle("hidden", model.options.length < 2);
    };
    loadModels();
    // The modes it can start in; hidden for an agent with none.
    let mode = "";
    const modes = el("div", "r-agents");
    const modeField = el("div", "r-model hidden");
    modeField.append(el("label", null, "MODE"), modes);
    const loadModes = () => {
      mode = "";
      const list = agentStartModes(agent);
      const chips = list.map((x) => {
        const c = button(x.label, `r-chip${x.name ? "" : " on"}`, () => {
          mode = x.name;
          buzz(4);
          for (const y of chips) y.classList.toggle("on", y === c);
        });
        c.title = x.detail;
        return c;
      });
      modes.replaceChildren(...chips);
      modeField.classList.toggle("hidden", !list.length);
    };
    loadModes();
    const first = el("textarea");
    first.rows = 3;
    first.placeholder = "First message (optional): it is sent once the session is ready";
    first.value = newFirstMessage;
    newFirstMessage = "";
    const err = el("p", "r-error hidden");
    const start = button("▶ Start session", "r-btn primary wide r-form-go", null);
    start.type = "submit";
    const wsField = wss.length > 1 ? [el("label", null, "WORKSPACE"), wsRow] : [];
    form.append(el("label", null, "FOLDER"), ...folder.nodes, ...wsField, el("label", null, "NAME"), name, el("label", null, "AGENT"), agents, modelField, modeField, el("label", null, "FIRST MESSAGE"), first, err, start);
    form.onsubmit = (e) => {
      e.preventDefault();
      const m = current();
      const cwd = folder.value();
      if (!cwd || !m) return;
      submitOnce(start, "Starting…", err, async () => {
        const workspace = data && data.url === selected ? pickedWorkspace(data.workspaces, wsAt) : null;
        const text = first.value.trim() || undefined;
        const r = await call(m, "/api/sessions", { cwd, name: name.value.trim(), agent, model: model.value, mode, workspace, first: text }, 20000);
        if (!r.ok) return r.status === 400 ? r.message || "That folder can't be used — is it a folder on that machine?" : actionError(r.status);
        await openStarted(r.body.id);
        if (text && !r.body.queued) flash("That machine's clash is too old to take a first message: send it here");
        return "";
      });
    };
    return form;
  }

  /// A session this device just started: on the list, then open.
  async function openStarted(id) {
    started = { id, at: Date.now() };
    buzz(15);
    await tick();
    tab = "sessions";
    open({ kind: "session", id });
  }

  /// The team half of the New tab: that machine's presets, asked for when
  /// the tab is first shown.
  async function loadTeamForm(box) {
    box._asked = true;
    box.replaceChildren(loading());
    const m = current();
    const r = m ? await call(m, "/api/teams", undefined, 8000) : { error: "no machine" };
    if (!r.ok) {
      box._asked = false;
      const retry = button("Try again", "r-btn sm", () => loadTeamForm(box));
      box.replaceChildren(el("p", "r-error", `The team presets did not load. ${actionError(r.status)}`), retry);
      return;
    }
    const { presets } = teamCards(r.body);
    if (!presets.length) {
      box.replaceChildren(emptyNote("⚇", "No team preset on that machine yet. Presets are made on the desktop: ⚇ Teams › New team."));
      return;
    }
    buildTeamForm(box, presets);
  }

  function buildTeamForm(box, presets) {
    const form = el("form", "r-form r-team-form");
    const pick = el("select");
    for (const p of presets) {
      const o = el("option", null, p.name);
      o.value = p.id;
      pick.append(o);
    }
    const about = el("p", "hint r-team-about");
    const roles = el("div", "team-roles");
    const promptLabel = el("label", null, "FIRST PROMPT");
    const prompts = el("div", "r-filters r-team-prompts");
    const ta = el("textarea", "r-ta r-team-ta");
    ta.placeholder = "What the lead is asked first (optional): it forms the team from this.";
    ta.maxLength = 8000;
    const folderLabel = el("label", null, "FOLDER");
    const folderBox = el("div", "r-team-folder");
    const cost = el("div", "team-note info");
    const costText = el("span");
    cost.append(costText);
    const err = el("p", "r-error hidden");
    const start = button("▶ Start the team", "r-btn primary wide r-form-go", null);
    start.type = "submit";
    let preset = presets[0];
    let promptId = "";
    let folder = null;
    const usePrompt = (q) => {
      promptId = q ? q.id : "";
      ta.value = q ? q.text : "";
      for (const c of prompts.children) c.classList.toggle("on", c.dataset.id === promptId);
    };
    const usePreset = () => {
      preset = presets.find((p) => p.id === pick.value) || presets[0];
      about.textContent = preset.about;
      about.classList.toggle("hidden", !preset.about);
      roles.replaceChildren(...preset.roles.map((r) => el("span", "team-role-chip team-c-none", r)));
      prompts.replaceChildren(
        ...preset.prompts.map((q) => {
          const c = button(q.label, "r-chip", () => {
            buzz(4);
            usePrompt(q);
          });
          c.dataset.id = q.id;
          return c;
        })
      );
      prompts.classList.toggle("hidden", !preset.prompts.length);
      usePrompt(preset.prompts[0] || null);
      folder = folderPicker(preset.project || data.defaultCwd);
      folderBox.replaceChildren(...folder.nodes);
      costText.textContent = teamCostLine(preset.roles.length);
    };
    pick.onchange = usePreset;
    usePreset();
    form.append(el("label", null, "TEAM"), pick, about, roles, promptLabel, prompts, ta, folderLabel, folderBox, cost, err, start);
    form.onsubmit = (e) => {
      e.preventDefault();
      const m = current();
      if (!m) return;
      submitOnce(start, "Starting the lead…", err, async () => {
        const body = teamStartBody(preset, { promptId, text: ta.value, cwd: folder.value() });
        const r = await call(m, `/api/teams/${encodeURIComponent(preset.id)}/start`, body, 30000);
        if (!r.ok) return r.status === 400 ? r.message || "That team can't be started." : actionError(r.status);
        flash(`${preset.name}: the lead is starting its team`);
        await openStarted(r.body.id);
        return "";
      });
    };
    box.replaceChildren(form);
  }

  // ── A workflow item: where it stands, and its decisions ────────────────

  function findItem(key) {
    return data && data.workflows.find((i) => `${i.project}/${i.slug}` === key);
  }

  let itemError = "";
  let itemKey = ""; // what the item view last drew, to skip repaints while typing
  let itemTab = "overview"; // overview | decisions | docs
  let itemTabFor = ""; // the item itemTab was picked on
  let docPick = ""; // the document the Docs tab shows

  function renderItem(host, now) {
    if (itemTabFor !== view.key) {
      itemTabFor = view.key;
      itemTab = "overview";
      itemError = "";
    }
    const item = findItem(view.key);
    if (!item) {
      host.replaceChildren(data ? el("div", "r-empty", "That workflow item is gone.") : loading());
      itemKey = "";
      return;
    }
    const typingHere = document.activeElement && ["TEXTAREA", "INPUT"].includes(document.activeElement.tagName) && host.contains(document.activeElement);
    const agent = RW.agentRow(item);
    const agentListed = !!(agent && data.sessions.some((s) => s.id === agent));
    const doc = docState(item);
    const key = JSON.stringify([view.key, item, itemError, itemTab, doc && [doc.name, doc.at, doc.error, doc.loading], agentListed, data.allow], stable);
    if ((typingHere && !now) || (key === itemKey && host.firstChild)) return;
    const fresh = !host.firstChild;
    itemKey = key;
    const scroll = host.scrollTop;
    host.replaceChildren();
    // One column on a phone; side by side on a tablet (index.html).
    const page = el("div", fresh ? "r-item r-enter" : "r-item");
    const lead = el("div", "r-item-lead");
    const root = el("div", "r-item-body");
    page.append(lead, root);
    host.append(page);

    const m = item.meta || {};
    const info = wfStatusInfo(m.status);
    const hero = el("div", "r-wf-hero");
    hero.append(el("h2", null, m.title || item.slug));
    const sub = el("div", "r-item-sub");
    sub.append(el("span", `wf-chip ${info.cls}`, info.label), el("span", "proj", item.project));
    if (m.branch) sub.append(el("span", "branch", m.branch));
    if (item.agentAlive && m.sessionId) {
      const live = el("span", "r-live");
      live.append(el("span", "r-live-dot"), document.createTextNode("agent at work"));
      sub.append(live);
    }
    hero.append(sub);
    hero.append(pipelineStrip(item));
    lead.append(hero);
    if (itemError) lead.append(el("p", "r-error", itemError));

    const { actions, notes } = RW.itemActions(item);
    const asks = openDecisions(item).length;
    lead.append(nextCard(item, actions, asks, agentListed ? agent : ""));

    const seg = el("div", "r-seg");
    const docList = RW.itemDocs(item);
    for (const [id, label] of [["overview", "Overview"], ["decisions", asks ? `Questions · ${asks}` : "Questions"], ["docs", docList.length ? `Docs · ${docList.length}` : "Docs"]]) {
      const b = button(label, itemTab === id ? "on" : "", () => {
        itemTab = id;
        buzz(5);
        itemKey = "";
        renderView(false, true);
      });
      seg.append(b);
    }
    root.append(seg);

    if (itemTab === "decisions") renderQuestions(root, item);
    else if (itemTab === "docs") renderDocs(root, item, docList);
    else renderOverview(root, item, actions, notes, agentListed ? agent : "");
    host.scrollTop = fresh ? 0 : scroll;
    centreIn(hero.querySelector(".r-wf-pipe"), ".wf-pipe-node.current");
    centreIn(root.querySelector(".r-filters"), ".on");
  }

  /// Scroll `strip` sideways to centre its `sel`, without scrollIntoView,
  /// which would scroll the page too.
  function centreIn(strip, sel) {
    const cur = strip && strip.querySelector(sel);
    if (!cur) return;
    const a = strip.getBoundingClientRect();
    const c = cur.getBoundingClientRect();
    strip.scrollLeft += c.left - a.left - (a.width - c.width) / 2;
  }

  /// An agent's one-line text, its `code` and **bold** drawn as on the desktop.
  function inlineMd(cls, text, tag = "span") {
    const e = el(tag, cls);
    e.innerHTML = wfInlineMd(text);
    return e;
  }

  /// The desktop's stepper, scrolling sideways on a phone.
  function pipelineStrip(item) {
    const model = wfPipelineModel(RW.pipelineInput(item));
    const strip = el("div", `wf-pipeline r-wf-pipe${model.dead ? " dead" : ""}`);
    model.nodes.forEach((n, i) => {
      if (i) strip.append(el("span", `wf-pipe-sep${n.state === "future" ? " future" : ""}`));
      const node = el("span", `wf-pipe-node ${n.state}`);
      node.append(el("span", "wf-pipe-dot", n.state === "done" ? "✓" : ""), el("span", "wf-pipe-label", n.label));
      if (n.sub) node.append(el("span", "wf-pipe-sub", n.sub));
      strip.append(node);
    });
    for (const c of model.chips) strip.append(el("span", "wf-pipe-chip", c));
    return strip;
  }

  /// What to do next, with the button that does it.
  function nextCard(item, actions, asks, agent) {
    const step = RW.nextStep(item, actions, asks);
    const card = el("section", "r-next");
    card.append(el("div", "r-next-tag", "NEXT"), el("div", "r-next-t", step.title));
    if (step.text) card.append(el("div", "r-next-s", step.text));
    if (step.go === "decisions") {
      const picks = RW.jevPicks(item, decisionsModel(item).open);
      if (picks.length) card.append(el("div", "r-next-s", `🧭 Jev has a pick for ${picks.length === asks ? (asks === 1 ? "it" : `all ${asks}`) : `${picks.length} of ${asks}`}.`));
    }
    let b = null;
    if (step.go === "session" && agent) b = button("Open the agent's terminal  ›", "r-btn primary wide", () => open({ kind: "session", id: agent, from: view }));
    else if (step.go === "decisions") {
      b = button(`Answer ${asks === 1 ? "it" : "them"}  ›`, "r-btn primary wide", () => {
        itemTab = "decisions";
        itemKey = "";
        renderView(false, true);
      });
    } else if (step.action) {
      const a = actions.find((x) => x.id === step.action);
      if (a) b = actionButton(item, a, "r-btn primary wide");
    }
    if (b) card.append(b);
    return card;
  }

  const actionsOn = () => !!(data && data.allow && data.allow.actions);

  /// A button for one of `itemActions`: a sheet opens, an op takes a second tap.
  function actionButton(item, a, cls) {
    const b = button(`${a.icon}  ${a.label}`, cls || `r-btn${a.tone ? ` ${a.tone}` : ""}`);
    b.disabled = !actionsOn();
    b.onclick = () => {
      if (a.sheet === "compose") composeSheet(item);
      else if (a.sheet === "checks") checksSheet(item);
      else runOp(item, a.op, a.done, b, a.id);
    };
    return b;
  }

  /// The first tap on `b` arms it and says so; true on the second, in time.
  function confirmTap(b, id) {
    const step = tapButton({ confirm: true }, armed, id, Date.now());
    armed = step.armed;
    if (step.do !== "arm") return true;
    buzz(10);
    b.classList.add("armed");
    const choice = b.querySelector(".wf-decision-option-text");
    const label = choice || b;
    const words = [...label.childNodes];
    if (choice) choice.prepend("Tap again: ");
    else b.textContent = b.classList.contains("sm") ? "Tap again" : "Tap again to confirm";
    setTimeout(() => {
      b.classList.remove("armed");
      label.replaceChildren(...words);
    }, ARM_MS);
    return false;
  }

  /// Post one op; the first tap arms, the second sends. The server decides.
  async function runOp(item, op, done, b, armId, onError) {
    if (!confirmTap(b, `wf-${view.key}-${armId}`)) return false;
    const m = current();
    if (!m) return false;
    b.disabled = true;
    const path = itemPath(item, "action");
    const r = await call(m, path, op, 20000);
    b.disabled = false;
    if (r.ok) {
      itemError = "";
      buzz(15);
      flash(done || "Done");
      await pollSelected();
    } else {
      const why = r.status === 409 || r.status === 400 ? r.message || actionError(r.status) : r.status === 404 ? "That workflow item is gone." : actionError(r.status);
      if (onError) onError(why);
      else itemError = why;
      buzz(30);
    }
    itemKey = "";
    renderView(false, true);
    return !!r.ok;
  }

  let prsUnfolded = ""; // the item whose merged and closed PRs are listed

  function renderOverview(root, item, actions, notes, agent) {
    const m = item.meta || {};
    if (actions.length || notes.length || !actionsOn()) {
      const card = el("section", "r-card");
      card.append(el("div", "r-card-h", "ACTIONS"));
      const grid = el("div", "r-wf-acts");
      for (const a of actions) grid.append(actionButton(item, a));
      const changes = actionsOn() && !["draft", "planning", "plan-review"].includes(m.status);
      if (changes) grid.append(button("±  See the changes", "r-btn", () => itemChanges(item)));
      if (actions.length || changes) card.append(grid);
      for (const n of notes) card.append(el("p", "hint r-card-note", n));
      if (!actionsOn()) card.append(el("p", "hint r-card-note", "Actions are off on that machine — turn on Settings › Remote access › Allow actions."));
      else if (!actions.length && !notes.length) card.append(el("p", "hint r-card-note", "Nothing to do here right now."));
      root.append(card);
    }

    if (m.sessionId) {
      const card = el("section", "r-card");
      card.append(el("div", "r-card-h", "AGENT"));
      const row = el("div", "r-row");
      const live = !!item.agentAlive;
      row.append(el("span", `status-ring ${live ? "running" : "done"}`), el("span", "r-row-main", live ? "Working on it" : item.agentResumable ? "Stopped — can be resumed" : "Not running"));
      if (agent) row.append(button("Terminal ›", "r-btn sm", () => open({ kind: "session", id: agent, from: view })));
      card.append(row);
      root.append(card);
    }

    if (item.handoff && (item.handoff.heading || item.handoff.next)) {
      const card = el("section", "r-card");
      card.append(el("div", "r-card-h", "LAST HAND-OFF"));
      if (item.handoff.heading) card.append(el("div", "r-row-main", item.handoff.heading));
      if (item.handoff.next) card.append(el("p", "hint r-card-note", `Suggests: ${item.handoff.next}${item.handoff.nextReason ? ` — ${item.handoff.nextReason}` : ""}`));
      root.append(card);
    }

    const run = RW.runRows(item);
    if (run) {
      const card = el("section", "r-card");
      card.append(el("div", "r-card-h", run.paused ? "CHECK RUN · PAUSED" : "CHECK RUN"));
      for (const p of run.passes) {
        const row = el("div", "r-row");
        const cls = { done: "wf-done", running: "wf-active", launching: "wf-active", failed: "wf-changes" }[p.state] || "";
        row.append(el("span", "r-row-main", p.label), el("span", `wf-chip ${cls}`, p.state));
        card.append(row);
        if (p.error) card.append(el("p", "hint r-card-note", p.error));
      }
      if (run.apply) card.append(el("p", "hint r-card-note", `Apply: ${run.apply}`));
      root.append(card);
    }

    const review = RW.lastReview(item);
    if (review) {
      const card = el("section", "r-card");
      card.append(el("div", "r-card-h", "LAST AGENT REVIEW"));
      const row = el("div", "r-row");
      row.append(el("span", "r-row-main", review.label));
      if (review.apply) row.append(el("span", `wf-chip ${review.apply === "worth applying" ? "wf-changes" : "wf-done"}`, review.apply));
      card.append(row);
      if (review.verdict) card.append(el("p", "r-card-note", review.verdict));
      if (review.reason) card.append(el("p", "hint r-card-note", review.reason));
      root.append(card);
    }

    const prs = RW.itemPrs(item);
    if (prs.length) {
      const card = el("section", "r-card");
      card.append(el("div", "r-card-h", prs.length > 1 ? `PULL REQUESTS · ${prs.length}` : "PULL REQUEST"));
      const over = prs.filter((pr) => pr.over);
      const fold = over.length > 3 && prsUnfolded !== view.key;
      for (const pr of fold ? prs.filter((p) => !p.over) : prs) {
        const row = el("div", "r-row r-tap");
        row.append(el("span", `wf-chip wf-pr-state-${pr.state}`, `#${pr.number} ${pr.state}`));
        row.append(el("span", "r-row-main proj", pr.repo));
        if (pr.checks) row.append(el("span", `wf-chip ${pr.checks === "fail" ? "wf-changes" : pr.checks === "pass" ? "wf-done" : ""}`, `CI ${pr.checks}`));
        if (pr.conflicts) row.append(el("span", "wf-chip wf-changes", "conflicts"));
        if (pr.behind) row.append(el("span", "wf-chip", "behind"));
        if (pr.review) row.append(el("span", `wf-chip ${pr.review === "approved" ? "wf-done" : ""}`, pr.review));
        if (pr.unanswered) row.append(el("span", "wf-chip wf-changes", `💬 ${pr.unanswered}`));
        row.onclick = () => openOutside(pr.url);
        card.append(row);
        if (pr.failing.length) card.append(el("p", "hint r-card-note", `Failing: ${pr.failing.join(", ")}`));
        if (pr.error) card.append(el("p", "hint r-card-note", pr.error));
      }
      if (over.length > 3) {
        card.append(
          button(fold ? `Show ${over.length} merged or closed` : "Hide the merged and closed", "r-btn wide", () => {
            prsUnfolded = fold ? view.key : "";
            itemKey = "";
            renderView(false, true);
          }),
        );
      }
      root.append(card);
    }

    const waves = item.waves && item.waves.waves;
    if (waves && waves.length) {
      const card = el("section", "r-card");
      const done = waves.filter((w) => w.state === "done").length;
      card.append(el("div", "r-card-h", `WAVES · ${done}/${waves.length} SIGNED OFF`));
      for (const w of waves) {
        const row = el("div", "r-row");
        row.append(el("span", "wf-decision-id", w.id), el("span", "r-row-main", w.title || w.summary || ""), el("span", `wf-chip wf-wave-chip-${w.state}`, w.state));
        card.append(row);
      }
      if (item.waves.issue) card.append(el("p", "hint r-card-note", item.waves.issue));
      root.append(card);
    }

    const facts = el("section", "r-card");
    facts.append(el("div", "r-card-h", "ITEM"));
    const fact = (k, v) => {
      if (!v && v !== 0) return;
      const row = el("div", "r-row");
      row.append(el("span", "r-row-k", k), el("span", "r-row-main", String(v)));
      facts.append(row);
    };
    fact("Round", m.iteration || 1);
    fact("Mode", m.mode || "full");
    fact("Agent reviews", m.reviewRound || 0);
    fact("Open comments", item.openAnnotations || 0);
    fact("Base", m.base);
    root.append(facts);
  }

  /// Open a link a peer handed over in the phone's browser — https only.
  function openOutside(url) {
    let u;
    try {
      u = new URL(url);
    } catch (_) {
      return;
    }
    if (u.protocol !== "https:") return;
    window.open(u.href, "_blank", "noopener,noreferrer");
  }

  function renderQuestions(root, item) {
    const m = decisionsModel(item);
    const sum = decisionsSummary(m);
    const dh = el("div", "wf-dec-head");
    const line = el("div", "wf-dec-headline");
    line.append(el("span", "wf-dec-title", sum.headline));
    dh.append(line);
    root.append(dh);
    const list = el("div", "wf-decisions");
    root.append(list);
    if (!m.open.length && !m.settled.length) {
      list.append(emptyNote("❓", "No questions — the agents haven't asked anything here."));
      return;
    }
    const iteration = (item.meta && item.meta.iteration) || 0;
    const picks = RW.jevPicks(item, m.open);
    if (picks.length) list.append(jevCard(item, picks));
    for (const d of m.open) list.append(openCard(item, d, iteration, picks.find((p) => p.id === d.id)));
    for (const d of m.settled.slice(0, 8)) {
      const card = el("section", `wf-decision settled${d.status === "dropped" ? " dropped" : ""}`);
      const h = el("div", "wf-decision-head");
      h.append(el("span", "wf-decision-id", d.id), inlineMd("wf-decision-text", d.text));
      card.append(h, inlineMd("wf-decision-meta", d.status === "dropped" ? "dropped" : `${d.answer} — ${d.state}`, "div"));
      list.append(card);
    }
  }

  // ── An item's documents: fetched on demand, drawn through DOMPurify ──

  const docs = new Map(); // `${machine} ${key}|${name}` → { name, text, at, error, loading }

  /// A document's cache key: two machines may hold the same project/slug.
  function docKey(m, name) {
    return `${m ? m.url : ""} ${view.key}|${name}`;
  }
  const DOC_FRESH_MS = 30000;

  function docState(item) {
    if (itemTab !== "docs") return null;
    const list = RW.itemDocs(item);
    if (!list.some((d) => d.name === docPick)) docPick = list.length ? list[0].name : "";
    if (!docPick) return null;
    const k = docKey(current(), docPick);
    const s = docs.get(k);
    if (!s || (!s.loading && Date.now() - s.at > DOC_FRESH_MS)) loadDoc(item, docPick);
    return docs.get(k);
  }

  async function loadDoc(item, name) {
    const m = current();
    const k = docKey(m, name);
    const prev = docs.get(k);
    docs.set(k, { ...(prev || { name, text: "", error: "" }), loading: true, at: Date.now() });
    const r = m ? await callText(m, itemPath(item, `docs/${encodeURIComponent(name)}`)) : { error: "no machine" };
    docs.set(k, {
      name,
      text: r.ok ? r.text : (prev && prev.text) || "",
      error: r.ok ? "" : r.status === 404 ? "Not written yet." : actionError(r.status),
      loading: false,
      at: Date.now(),
    });
    itemKey = "";
    if (view.kind === "item") renderView(false);
  }

  function renderDocs(root, item, list) {
    if (!list.length) {
      root.append(emptyNote("▤", "No documents yet — the plan and the reviews show here once written."));
      return;
    }
    const chips = el("div", "r-filters");
    for (const d of list) {
      chips.append(
        button(d.label, `r-chip${d.name === docPick ? " on" : ""}`, () => {
          docPick = d.name;
          buzz(5);
          itemKey = "";
          renderView(false, true);
        }),
      );
    }
    root.append(chips);
    const s = docs.get(docKey(current(), docPick));
    const box = el("article", "r-doc");
    if (!s || (s.loading && !s.text)) box.append(loading());
    else if (s.error && !s.text) box.append(el("p", "hint", s.error));
    else if (docPick.endsWith(".html")) {
      box.classList.add("r-doc-drawn");
      box.append(drawnFrame(s.text));
    } else {
      const md = el("div", "wf-md");
      renderMd(md, s.text);
      box.append(md);
      dressMd(md);
    }
    root.append(box);
    if (s && s.at && !s.loading) {
      const foot = el("div", "r-term-foot");
      foot.append(document.createTextNode(`Read ${new Date(s.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}`));
      const again = button("↻ Reload", "r-btn sm ghost", () => loadDoc(item, docPick));
      foot.append(again);
      root.append(foot);
    }
  }

  // The desktop's diagram and code libraries, fetched the first time a
  // document needs one; a failed load leaves the fence as readable code.
  const libs = new Map();
  function lib(src, there) {
    if (there()) return Promise.resolve(true);
    if (!libs.has(src)) {
      libs.set(
        src,
        new Promise((resolve) => {
          const s = document.createElement("script");
          s.src = src;
          s.onload = () => resolve(there());
          s.onerror = () => resolve(false);
          document.head.appendChild(s);
        }),
      );
    }
    return libs.get(src);
  }

  /// What the desktop adds to rendered markdown (code fences coloured, mermaid
  /// fences drawn: docs/remote.md → Security), and tables a phone can read.
  function dressMd(target) {
    for (const table of target.querySelectorAll("table")) {
      const names = [...table.querySelectorAll("thead th")].map((th) => th.textContent.trim());
      const box = el("div", `r-table${names.length > 2 ? " stack" : ""}`);
      for (const row of table.querySelectorAll("tbody tr")) [...row.children].forEach((td, i) => (td.dataset.label = names[i] || ""));
      table.replaceWith(box);
      box.append(table);
    }
    const fences = [...target.querySelectorAll("pre > code[class*='language-']")];
    const code = fences.filter((c) => !c.classList.contains("language-mermaid"));
    if (code.length) {
      lib("highlight.js", () => typeof hljs !== "undefined").then((ok) => {
        for (const c of ok ? code : []) {
          const lang = (/language-([\w+#-]+)/.exec(c.className) || [])[1];
          if (!lang || !hljs.getLanguage(lang) || !c.isConnected || c.textContent.length > 400000) continue;
          try {
            c.innerHTML = hljs.highlight(c.textContent, { language: lang, ignoreIllegals: true }).value;
            c.classList.add("hljs");
          } catch (_) {}
        }
      });
    }
    if (fences.length > code.length) drawDiagrams(target);
  }

  let diagramSeq = 0;
  async function drawDiagrams(target) {
    if (!(await lib("mermaid.js", () => typeof mermaid !== "undefined"))) return;
    mermaid.initialize({
      startOnLoad: false,
      securityLevel: "strict",
      theme: document.documentElement.classList.contains("theme-light") ? "default" : "dark",
      // A syntax error otherwise draws mermaid's own error under the page.
      suppressErrorRendering: true,
    });
    for (const code of target.querySelectorAll("pre > code.language-mermaid")) {
      if (!target.isConnected) return;
      const id = `r-mmd-${++diagramSeq}`;
      const src = code.textContent || "";
      const pre = code.closest("pre");
      try {
        if (!(await mermaid.parse(src, { suppressErrors: true }))) throw new Error("syntax");
        const { svg } = await mermaid.render(id, src);
        const fig = el("figure", "wf-mmd");
        const holder = el("div", "wf-mermaid");
        holder.innerHTML = svg;
        const drawn = holder.querySelector("svg");
        if (drawn) tapToZoom(holder, drawn);
        fig.append(holder);
        pre.replaceWith(fig);
      } catch (_) {
        pre.classList.add("wf-mermaid-bad");
      } finally {
        // mermaid stages its work in <body> and leaves it there on a throw.
        for (const stray of [id, `d${id}`, `i${id}`]) {
          const n = document.getElementById(stray);
          if (n && n.parentNode === document.body) n.remove();
        }
      }
    }
  }

  /// A drawing fitted to a phone is too small to read: a tap shows it at its
  /// own size, scrolling sideways in `holder`, and another fits it again.
  function tapToZoom(holder, svg) {
    const width = svg.viewBox.baseVal ? svg.viewBox.baseVal.width : 0;
    if (!width) return;
    let full = false;
    svg.style.cursor = "zoom-in";
    svg.addEventListener("click", (ev) => {
      if (ev.target.closest("a")) return;
      full = !full;
      holder.style.overflowX = "auto";
      holder.style.textAlign = full ? "left" : "";
      for (const [k, v] of [["width", `${Math.ceil(width)}px`], ["max-width", "none"], ["max-height", "none"]]) {
        if (full) svg.style.setProperty(k, v, "important");
        else svg.style.removeProperty(k);
      }
      svg.style.cursor = full ? "zoom-out" : "zoom-in";
    });
  }

  /// An agent's drawn page, in a frame that runs no script and never in this
  /// page's own markup (docs/remote.md → Security). The frame cannot read the
  /// page's colours, so they travel in its head.
  function drawnFrame(html) {
    const cs = getComputedStyle(document.documentElement);
    const v = (name, fallback) => (cs.getPropertyValue(name) || fallback).trim();
    const dark = !document.documentElement.classList.contains("theme-light");
    const head =
      `<base href="about:srcdoc"><meta name="clash-explain" content="1"><meta charset="utf-8">` +
      `<meta name="viewport" content="width=device-width, initial-scale=1">` +
      `<style>:root{color-scheme:${dark ? "dark" : "light"};overflow:auto hidden!important}body{margin:0;padding:14px;background:${v("--bg-sidebar", "#111")};color:${v("--fg", "#eee")};` +
      `font:14px/1.55 -apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif}a{color:${v("--accent", "#4a9")}}` +
      `svg{max-width:100%;height:auto}pre{overflow-x:auto}table{border-collapse:collapse}` +
      `td,th{border:1px solid ${v("--border", "#333")};padding:4px 8px}` +
      `code,pre{font-family:ui-monospace,SFMono-Regular,Menlo,monospace}` +
      `.box,.node{border:1px solid ${v("--border", "#333")};border-radius:8px;padding:8px 10px;background:${v("--bg-raised", "#1a1a1a")}}` +
      `a[href^="#node-"]{color:inherit;text-decoration:none}</style>`;
    const text = pinColorScheme(html, dark);
    const srcdoc = withBreathingRoom(
      /<head(\s[^>]*)?>/i.test(text)
        ? text.replace(/<head(\s[^>]*)?>/i, (m) => `${m}${head}`)
        : `<!doctype html><html><head>${head}</head><body>${text}</body></html>`,
    );
    const frame = el("iframe", "r-doc-frame");
    frame.setAttribute("sandbox", "allow-same-origin");
    frame.srcdoc = srcdoc;
    let restores = 0;
    frame.addEventListener("load", () => {
      let doc = null;
      try {
        doc = frame.contentDocument;
      } catch (_) {
        doc = null;
      }
      // A page that navigated itself away is put back on its drawing.
      if (!doc || !doc.querySelector('meta[name="clash-explain"]')) {
        if (restores++ < 3) frame.srcdoc = srcdoc;
        return;
      }
      markWideDrawings(doc);
      // As tall as its page, so the finger scrolls one thing. Several passes:
      // the drawings' own height limit follows the frame's.
      const fit = () => {
        frame.style.height = "";
        for (let i = 0; i < 4; i++) frame.style.height = `${doc.documentElement.scrollHeight + 1}px`;
      };
      for (const svg of doc.querySelectorAll("svg[data-clash-wide]")) {
        const holder = doc.createElement("div");
        svg.replaceWith(holder);
        holder.append(svg);
        tapToZoom(holder, svg);
        svg.addEventListener("click", fit);
      }
      // Fits now, and again when the phone is turned.
      let width = 0;
      new ResizeObserver(() => {
        if (frame.clientWidth === width) return;
        width = frame.clientWidth;
        requestAnimationFrame(fit);
      }).observe(frame);
      doc.addEventListener(
        "click",
        (ev) => {
          const a = ev.target && ev.target.closest ? ev.target.closest("a") : null;
          const href = a ? a.getAttribute("href") || a.getAttribute("xlink:href") || "" : "";
          if (!a || href.startsWith("#")) return;
          ev.preventDefault();
          openOutside(href);
        },
        true,
      );
    });
    return frame;
  }

  /// Markdown from the desktop, sanitized: no scripts, styles, forms or media,
  /// and a link leaves only as an https tab of its own.
  function renderMd(target, text) {
    let html;
    try {
      html = marked.parse(String(text || ""), { async: false });
    } catch (_) {
      target.textContent = text;
      return;
    }
    target.innerHTML = DOMPurify.sanitize(html, {
      FORBID_TAGS: ["style", "form", "input", "button", "img", "video", "audio", "iframe", "object", "embed", "svg", "math"],
      FORBID_ATTR: ["style"],
    });
    for (const a of target.querySelectorAll("a[href]")) {
      a.addEventListener("click", (ev) => {
        ev.preventDefault();
        openOutside(a.getAttribute("href") || "");
      });
    }
  }

  // ── Insights: the desktop's Usage view and open suggestions ─────────
  // usage-view.js and insight-card.js draw both, as on the desktop; this
  // page only reads and decides through the API (docs/remote.md → Insights).

  let insightsFace = "usage";
  let usageView = null;

  /// The usage routes' answer, or why there is none. `live`: a busy or
  /// abandoned read keeps what is shown.
  async function usageRead(path, live) {
    const r = await call(current(), path, undefined, live ? 15000 : 45000);
    if (r.ok) return r.body;
    if (live && (r.status === 429 || r.abandoned)) return null;
    if (r.status === 429) throw "Another usage read is running on that clash: Refresh in a moment.";
    throw r.message || actionError(r.status);
  }
  /// This page, as the Usage view's host (usage-view.js `HOST`).
  const usageHost = {
    read: (ask, filter) => {
      const q = new URLSearchParams(ask.day ? { day: ask.day } : { days: String(ask.days) });
      q.set("filter", JSON.stringify(filter));
      return usageRead(`/api/usage?${q}`, false);
    },
    readLive: (filter) => usageRead(`/api/usage/live?${new URLSearchParams({ filter: JSON.stringify(filter) })}`, true),
    defaultDays: () => (data && data.usageDays) || 14,
    listed: (id) => !!(data && data.sessions.some((s) => s.id === id)),
    openSession: (id) => open({ kind: "session", id, from: { kind: "insights" } }),
    overlay: () => buzz(4),
    // The filters open in the bottom sheet; pull to refresh reads the usage again.
    sheet: (title, fill, closed) => {
      openSheet((host) => {
        sheetHead(host, title);
        const node = el("div", "r-usage-sheet");
        host.append(node);
        fill(node);
      }, closed);
      return closeSheet;
    },
    pullToRefresh: true,
  };

  function renderInsightsTab(host) {
    const sh = shell(host, (root) => {
      const seg = el("div", "keeper-seg r-ins-face");
      const faces = [
        ["usage", "Usage"],
        ["suggestions", "Suggestions"],
      ].map(([id, label]) => {
        const b = button(label, "keeper-seg-btn", () => {
          if (insightsFace === id) return;
          insightsFace = id;
          buzz(4);
          renderInsightsTab(host);
        });
        b.dataset.face = id;
        seg.append(b);
        return b;
      });
      const body = el("div", "r-ins-body");
      root.classList.add("r-pad");
      root.append(seg, body);
      return { faces, body, mounted: "" };
    });
    for (const b of sh.faces) b.classList.toggle("on", b.dataset.face === insightsFace);
    if (insightsFace === "usage") {
      if (!usageView) usageView = UsageView.create(usageHost);
      if (sh.mounted !== "usage") {
        sh.mounted = "usage";
        usageView.mount(sh.body);
      } else usageView.paint();
      return;
    }
    if (usageView) usageView.stop();
    if (sh.mounted !== "suggestions") {
      sh.mounted = "suggestions";
      sh._keys = {};
    }
    const may = actionsOn();
    if (!changed(sh, "suggestions", data && data.suggestions, may, !data)) return;
    sh.body.replaceChildren();
    if (!data) return sh.body.append(loading());
    const list = data.suggestions;
    if (!list) {
      return sh.body.append(emptyNote("✦", "No open suggestion. Insights runs on the desktop; what it finds lists here."));
    }
    if (list.summary) {
      const box = el("div", "ins-summary");
      box.append(el("div", "ins-summary-label", "HOW YOU WORK"), el("p", "ins-summary-text", list.summary));
      const facts = [`${list.total} open suggestion${list.total === 1 ? "" : "s"}`];
      if (list.finishedAt) facts.unshift(`From the analysis of ${new Date(list.finishedAt).toLocaleDateString(undefined, { day: "numeric", month: "long" })}`);
      box.append(el("div", "ins-summary-facts", facts.join(" · ")));
      sh.body.append(box);
    }
    if (!may) sh.body.append(el("p", "hint r-side-note", "Deciding on a suggestion from here needs Settings › Remote access › Allow actions on the desktop."));
    for (const g of list.groups) {
      const head = el("div", "ins-group");
      head.append(el("b", null, g.label), el("span", null, `${g.cards.length} · ${g.hint}`));
      const grid = el("div", "ins-grid");
      for (const c of g.cards) grid.append(suggestionCard(c, may, host));
      sh.body.append(head, grid);
    }
  }

  /// One open suggestion: Done and Dismiss decide it on the desktop; its
  /// action only where the desktop marked it `remote` (no folder to pick).
  function suggestionCard(c, may, host) {
    const decide = (what, said) => async (b) => {
      b.disabled = true;
      const r = await call(current(), "/api/insights/act", { identity: c.identity, what });
      if (!r.ok) {
        b.disabled = false;
        return flash(r.message || actionError(r.status));
      }
      buzz(8);
      flash(said);
      // Gone from the list at once; the desktop's next push agrees.
      const list = data && data.suggestions;
      if (list && what !== "act") {
        for (const g of list.groups) g.cards = g.cards.filter((x) => x.identity !== c.identity);
        list.groups = list.groups.filter((g) => g.cards.length);
        list.total -= 1;
        if (!list.groups.length) data.suggestions = null;
        renderInsightsTab(host);
      }
    };
    return insightCardNode(c, {
      act: c.remote ? decide("act", `Starting “${c.title}” on the desktop`) : null,
      actNote: `${c.action.label || "Its action"} asks for a folder or a draft to check: do it from the desktop's Insights.`,
      done: decide("done", "Marked done — it will not be suggested again"),
      dismiss: decide("dismiss", "Dismissed — it will not be suggested again"),
      dismissLabel: "Dismiss",
      dismissTitle: "Not useful — it will not be suggested again",
      locked: may ? "" : "Needs Settings › Remote access › Allow actions on the desktop",
    });
  }

  // ── Keepers: the desktop's tiles and page (keepers.js decides every line)

  let keepers = null; // { url, settings, keepers, installed } of the selected machine

  async function pollKeepers() {
    const m = current();
    if (!m) return;
    const r = await call(m, "/api/keepers");
    if (r.ok && r.body) keepers = { url: m.url, settings: r.body.settings || {}, keepers: Array.isArray(r.body.keepers) ? r.body.keepers : [], installed: Array.isArray(r.body.installed) ? r.body.installed : [] };
    openPending();
  }

  /// The selected machine's keepers ([] until its list arrived).
  const keeperViews = () => (keepers && keepers.url === selected ? keepers.keepers : []);

  /// Open a keeper's sheet from anywhere, on `filter` ("needs": only the
  /// results waiting for you).
  function openKeeper(id, filter) {
    if (!data || !keeperViews().some((x) => x.keeper.id === id)) return;
    if (tab !== "keepers") open({ kind: "keepers" });
    keeperSheet(id, filter);
  }

  /// Ask the machine for `op` on keeper `id` (docs/remote.md → *API*), say how
  /// it went, and repaint the keepers. True when it was done.
  async function keeperAct(id, op, body, done) {
    const r = await call(current(), `/api/keepers/${encodeURIComponent(id)}/${op}`, body);
    flash(r.ok ? done : r.message || r.error);
    if (!r.ok) return false;
    await pollKeepers();
    renderView(false, true);
    return true;
  }

  /// A button that runs `run` once at a time.
  function keeperButton(label, cls, run) {
    return button(label, cls, async (e) => {
      const b = e.currentTarget;
      e.stopPropagation();
      b.disabled = true;
      try {
        await run();
      } finally {
        b.disabled = false;
      }
    });
  }

  /// Run it now, as its charter says: a call without a request.
  const runKeeper = (id, name) => keeperAct(id, "call", { text: "" }, `${name} runs at its next prompt`);

  /// "2 need you", as the desktop's tiles and hero say it.
  function needsButton(n, run) {
    const b = button(`${n} need${n === 1 ? "s" : ""} you`, "keeper-needs-btn", (e) => {
      e.stopPropagation();
      run();
    });
    return b;
  }

  /// One thing a run acted on, as the desktop draws it (keepers.js
  /// `keeperResultNode`); links leave through the https-only `openOutside`.
  /// With actions on, one that needs you is answered or marked done here.
  function keeperResultEl(r, id) {
    const live = r.sessionId && data ? data.sessions.find((x) => x.id === r.sessionId) : null;
    return keeperResultNode(el, r, {
      ring: live ? statusClass(live) : "stashed",
      openUrl: (url) => openOutside(url),
      // Only a session this machine lists can be opened from here.
      openSession: live ? () => open({ kind: "session", id: r.sessionId, from: { kind: "keepers" } }) : null,
      sessionTitle: live ? "Open this session" : "This machine does not list it",
      answer: actionsOn() ? () => keeperAnswerSheet(id, r) : null,
      settle: actionsOn() ? () => keeperAct(id, "settle", settleBody(r), "Marked done") : null,
    });
  }

  const settleBody = (r) => ({ call: r.callId, kind: r.kind, thing: r.thing });

  function renderKeepers(host) {
    const sh = shell(host, (root) => {
      const list = el("div", "r-list keepers-view");
      root.append(list);
      return { list };
    });
    if (!keepers || keepers.url !== selected || !data) {
      sh.list.replaceChildren(loading());
      sh._keys = {};
      return;
    }
    const may = actionsOn();
    paintOpenKeeper();
    if (!changed(sh, "all", keepers, may, data.sessions.filter((s) => s.keeper), minute())) return;
    sh.list.replaceChildren();
    const st = keepers.settings;
    if (!st.enabled) sh.list.append(el("p", "hint r-side-note", "Keepers are off on this machine: nothing is woken or delivered until they are turned on there."));
    if (!keepers.keepers.length) {
      sh.list.append(emptyNote("◉", "No keepers yet — make one on the desktop."));
      return;
    }
    if (!may) sh.list.append(el("p", "hint r-side-note", "Running a keeper or answering it from here needs Settings › Remote access › Allow actions on the desktop."));
    const now = Date.now();
    for (const sec of keepersOverview(keepers.keepers, data.sessions, st, now).sections) {
      const head = el("div", `section-label move-${sec.move}`, sec.label);
      head.append(el("span", "count", String(sec.tiles.length)));
      const grid = el("div", "keeper-grid");
      for (const t of sec.tiles) grid.append(keeperTileRemote(t.v, t.card, st, now, may, t.move));
      sh.list.append(head, grid);
    }
  }

  const autonomyLevel = (k) => KEEPER_AUTONOMY.find((a) => a.id === autonomyOf(k)) || KEEPER_AUTONOMY[1];

  function keeperMeterRemote(u) {
    const m = el("div", "keeper-meter" + (u.full ? " full" : ""));
    const bar = el("div", "keeper-meter-bar");
    const fill = el("div", "keeper-meter-fill");
    fill.style.width = `${Math.round(u.frac * 100)}%`;
    bar.append(fill);
    m.append(bar, el("span", "keeper-meter-text", u.limit ? `${u.used}/${u.limit} today` : `${u.used} today`));
    return m;
  }

  function keeperTileRemote(v, card, st, now, may, move) {
    const tile = el("div", `keeper-tile move-${move}`);
    if (move === "you") tile.style.setProperty("--heat", String(heatOf(keeperWaitSince(card, data.sessions), now)));
    tile.onclick = () => keeperSheet(card.id);
    const top = el("div", "keeper-tile-top");
    top.append(el("span", `keeper-orb big ${keeperOrb(card.state)}`));
    const name = el("div", "keeper-tile-name");
    name.append(el("span", "keeper-name", card.name), el("span", "keeper-tile-state", card.state.label));
    top.append(name, el("span", "agent-badge", agentBadge(card.agent).short));
    if (may && st.enabled) {
      const go = keeperButton("▶ Run", "r-btn sm", () => runKeeper(card.id, card.name));
      go.setAttribute("aria-label", `Run ${card.name} now`);
      top.append(go);
    }
    const facts = el("div", "keeper-tile-facts");
    const nw = nextWake(v, now);
    facts.append(el("span", null, nw ? `next ${nw}` : card.wakes.some((w) => w.enabled) ? "waits for a signal" : "only when called"), el("span", "keeper-pill", autonomyLevel(v.keeper).label));
    tile.append(top);
    if (card.about) tile.append(el("div", "keeper-tile-about", card.about));
    if (card.run) {
      const r = card.run;
      const doing = el("div", `keeper-tile-run ${r.status}`);
      // The count sits beside the line, so the line does not say it twice.
      const line = card.needs.length ? withoutNeeds(r.line) : r.line;
      doing.append(el("span", "keeper-tile-run-glyph", r.glyph), el("span", "keeper-tile-run-text", r.status === "working" ? line : `${r.label} ${r.when.split(" · ")[0]} — ${line}`));
      tile.append(doing);
    }
    if (card.needs.length) {
      const needs = el("div", "r-keeper-needs");
      needs.append(needsButton(card.needs.length, () => keeperSheet(card.id, "needs")));
      tile.append(needs);
    }
    tile.append(facts, keeperMeterRemote(usage(v, st)));
    if (card.pending) tile.append(el("span", "keeper-pending", `${card.pending} waiting to be delivered`));
    return tile;
  }

  /// The keeper sheet that is open, repainted on every poll: its run panel as
  /// the keeper works, the rest when something it shows changed.
  let keeperOpen = null; // { id, host, pick, sig, run }

  function paintOpenKeeper() {
    if (!keeperOpen || !data) return;
    const v = keeperViews().find((x) => x.keeper.id === keeperOpen.id);
    if (!v) return closeSheet();
    const sig = keeperSheetSig(v);
    // A button waiting for its second tap is not taken from under the finger.
    if (sig !== keeperOpen.sig && !keeperOpen.host.querySelector(".armed")) {
      const at = keeperOpen.host.scrollTop;
      keeperOpen.sig = sig;
      fillKeeperSheet(v);
      keeperOpen.host.scrollTop = at;
    }
    paintKeeperRunRemote(keeperOpen.run, v);
  }

  /// What the sheet shows beside the run panel. A run at work changes its
  /// line at every step, which only the run panel draws.
  function keeperSheetSig(v) {
    const now = Date.now();
    const card = keeperCard(v, data.sessions, keepers.settings, now);
    const fv = keeperFeedView(v, keeperRow(data.sessions, card.id), now, keeperOpen.pick);
    return JSON.stringify([
      v.keeper,
      card.state,
      card.pending,
      card.needs,
      card.wakes,
      v.callsToday,
      v.next,
      keeperClearPlan(v, keeperRow(data.sessions, card.id)).choices,
      fv.counts,
      fv.rows.map((c) => ({ ...c, run: c.run && [c.run.status, c.run.status === "working" ? "" : c.run.line] })),
      ruleProposals(v, now),
      keeperProposals(data.workflows, card.id).map((it) => [it.slug, it.meta.status, it.meta.title]),
      keeperStartedRows(data.sessions, card.id).map((s) => [s.id, s.status, displayName(s)]),
      keeperLimitOf(card),
      keepers.settings,
      keepers.installed,
      actionsOn(),
    ]);
  }

  /// The usage limit its run stopped on, while it holds.
  const keeperLimitOf = (card) => (card.rowId ? usageLimit(data.sessions.find((s) => s.id === card.rowId)) : null);

  function paintKeeperRunRemote(box, v) {
    const row = keeperRow(data.sessions, v.keeper.id);
    const run = keeperLatestRun(v);
    const rv = run ? keeperRunView(run, row, v.calls, Date.now(), keeperOutcomeOf(v, run)) : null;
    const sig = JSON.stringify([rv, actionsOn()]);
    if (box._sig === sig) return;
    box._sig = sig;
    box.className = `keeper-run ${rv ? rv.status : "none"}`;
    box.replaceChildren();
    if (!rv) {
      box.append(el("p", "hint keeper-run-empty", "No run yet. When a call wakes it, its steps show here as it takes them."));
      return;
    }
    const head = el("div", "keeper-run-head");
    head.append(el("span", `keeper-run-badge ${rv.status}`, `${rv.glyph} ${rv.label}`), el("span", "keeper-run-title", rv.status === "working" ? "Now" : "Latest run"), el("span", "keeper-run-when", rv.when));
    if ((rv.status === "failed" || rv.status === "stopped") && rv.callId && actionsOn())
      head.append(keeperButton("↻ Run again", "r-btn sm", () => keeperAct(v.keeper.id, "recall", { call: rv.callId }, `${v.keeper.name} called again`)));
    box.append(head);
    const asked = el("div", "keeper-run-asked");
    asked.append(el("span", "keeper-run-k", `Woken by ${rv.woke}`), el("span", "keeper-run-q", rv.asked));
    box.append(asked);
    if (rv.status === "working") {
      const now = el("div", "keeper-run-now");
      const t = el("div", "keeper-run-now-text");
      t.append(el("b", null, rv.line));
      if (stepAside(rv.current)) t.append(el("span", "hint", stepAside(rv.current)));
      now.append(el("span", "keeper-run-spin"), t);
      box.append(now);
    } else if (rv.status === "failed") {
      const err = el("div", "keeper-run-error");
      err.append(el("b", null, rv.error), el("span", "hint", rv.hint));
      box.append(err);
    }
    if (rv.results.length) {
      const res = el("div", "keeper-results");
      const sub = el("div", "keeper-run-sub", rv.status === "working" ? `SO FAR · ${rv.results.length}` : `WHAT IT DID · ${rv.results.length}`);
      // No report written for this run: these come from its commands.
      if (!rv.reported) sub.append(el("span", "keeper-results-from", "read from its commands"));
      res.append(sub);
      for (const r of rv.results) res.append(keeperResultEl(r, v.keeper.id));
      box.append(res);
    }
    const steps = el("ol", "keeper-steps");
    for (const s of rv.steps.slice(-6)) {
      const li = el("li", `keeper-step ${s.kind}${s.current ? " current" : ""}${s.failed ? " failed" : ""}`);
      li.append(el("span", "keeper-step-dot"), el("span", "keeper-step-text", s.text), el("span", "keeper-step-at", s.offset));
      steps.append(li);
    }
    if (rv.steps.length) box.append(el("div", "keeper-run-sub", `ITS STEPS · ${rv.tools} tool call${rv.tools === 1 ? "" : "s"}`), steps);
    if (rv.todos.length) {
      const plan = el("ul", "keeper-plan");
      for (const t of rv.todos) plan.append(el("li", `keeper-todo ${t.state}`, t.text));
      box.append(el("div", "keeper-run-sub", `ITS PLAN · ${rv.plan}`), plan);
    }
    if (rv.answer) {
      const ans = el("div", "keeper-run-answer wf-md");
      renderMd(ans, rv.answer);
      box.append(el("div", "keeper-run-sub", "ITS ANSWER"), ans);
    }
    if (rv.started.length) box.append(el("div", "keeper-run-sub", `STARTED · ${rv.started.join(", ")}`));
  }

  /// A keeper's page, as a sheet: what you can ask of it, its run, what waits
  /// for you, what wakes it, where its work goes, its calls.
  function keeperSheet(id, filter) {
    openSheet(
      (host) => {
        keeperOpen = { id, host, pick: filter === "needs" ? "needs" : "all", sig: "", run: null };
        paintOpenKeeper();
        host.scrollTop = 0;
        if (filter === "needs") showKeeperNeeds(false);
      },
      () => (keeperOpen = null)
    );
  }

  function showKeeperNeeds(smooth = true) {
    keeperOpen.pick = "needs";
    paintOpenKeeper();
    const feed = keeperOpen.host.querySelector(".r-keeper-calls");
    requestAnimationFrame(() => feed.scrollIntoView({ block: "start", behavior: smooth ? "smooth" : "auto" }));
  }

  /// What the user can do with a keeper now, its most used first.
  function keeperActions(v, card) {
    const st = keepers.settings;
    const box = el("div", "r-keeper-acts");
    const session = (wide) => button("Open session", `r-btn${wide ? " wide" : ""}`, () => open({ kind: "session", id: card.rowId, from: { kind: "keepers" } }));
    if (!actionsOn()) {
      if (card.rowId) box.append(session(true));
      box.append(el("p", "hint", "To run it or answer it from here, turn on Settings › Remote access › Allow actions on the desktop."));
      return box;
    }
    const limit = keeperLimitOf(card);
    if (limit) {
      box.append(el("p", "hint", `Stopped on its usage limit: ${limit.message}`));
      for (const agent of keepers.installed.filter((a) => a !== card.agent))
        box.append(
          twoTap(`Continue on ${agentLabel(agent)}`, "r-btn primary wide", "Tap again: its session stops", () =>
            keeperAct(card.id, "continue", { agent }, `${card.name} goes on with ${agentLabel(agent)}`)
          )
        );
    }
    const run = keeperButton("▶ Run now", limit ? "r-btn" : "r-btn primary", () => runKeeper(card.id, card.name));
    const ask = button("Ask it…", "r-btn", () => keeperCallSheet(card));
    run.disabled = ask.disabled = !st.enabled;
    if (!st.enabled) box.append(el("p", "hint", "Keepers are off on this machine: turn them on there to run one."));
    box.append(run, ask);
    const pauses = keeperPauseActions(v.keeper);
    for (const p of pauses) box.append(keeperButton(p.label, "r-btn", () => keeperAct(card.id, "pause", { mode: p.mode }, p.done)));
    // Alone on its row, it takes the row.
    if (card.rowId) box.append(session(pauses.length % 2 === 0));
    // Everything waiting: calls, start requests, results that need you — and its run, when one is going.
    const plan = keeperClearPlan(v, keeperRow(data.sessions, card.id));
    for (const c of plan.choices) {
      const stop = c.value === "stop";
      const done = keeperClearedLine({ cleared: plan.calls, starts: plan.starts, results: plan.results, skipped: plan.skipped, stopped: stop && plan.running });
      box.append(twoTap(c.label, `r-btn wide${c.danger ? " danger" : ""}`, "Tap again to confirm", () => keeperAct(card.id, "clear", { stop }, done)));
    }
    return box;
  }

  /// Standing rules it proposed for its charter, each answered here.
  function keeperRulesEl(v, card, now) {
    const list = ruleProposals(v, now);
    if (!list.length) return null;
    const box = el("section", "keeper-rules");
    const head = el("div", "keeper-section-head");
    head.append(el("span", null, "PROPOSED RULES"), el("span", "hint", `${list.length} waiting for you`));
    box.append(head);
    for (const p of list) {
      const row = el("div", "keeper-rule");
      const words = el("div", "keeper-rule-words");
      words.append(el("div", "keeper-rule-text", p.text), el("div", "hint", [p.why && `Why: ${p.why}`, p.when].filter(Boolean).join(" · ")));
      row.append(words);
      if (actionsOn()) {
        const answer = (label, cls, accept, done) => keeperButton(label, cls, () => keeperAct(card.id, "rule", { proposal: p.id, accept }, done));
        const tools = el("div", "keeper-rule-tools");
        tools.append(answer("Decline", "r-btn sm", false, "Rule declined"), answer("Accept", "r-btn sm primary", true, "Rule accepted — it is in the charter"));
        row.append(tools);
      }
      box.append(row);
    }
    return box;
  }

  function fillKeeperSheet(v) {
    const now = Date.now();
    const st = keepers.settings;
    const card = keeperCard(v, data.sessions, st, now);
    const host = keeperOpen.host;
    host.replaceChildren(el("div", "r-grab"));
    sheetHead(host, card.name);
    const page = el("div", "keeper-page r-keeper-page");
    const hero = el("div", `keeper-hero ${keeperOrb(card.state)}`);
    hero.append(el("span", `keeper-orb huge ${keeperOrb(card.state)}`));
    const main = el("div", "keeper-hero-main");
    const line = el("div", "keeper-hero-line");
    line.append(el("span", `wf-chip ${card.state.cls}`, card.state.label), el("span", "agent-badge", agentBadge(card.agent).short));
    const level = autonomyLevel(v.keeper);
    line.append(el("span", "keeper-pill", `${level.label}${v.keeper.model ? ` · ${v.keeper.model}` : ""}`));
    main.append(line);
    if (card.about) main.append(el("p", "keeper-hero-about", card.about));
    main.append(el("div", "hint", level.detail), keeperMeterRemote(usage(v, st)));
    hero.append(main);
    if (card.needs.length) line.append(needsButton(card.needs.length, () => showKeeperNeeds()));
    page.append(hero, keeperActions(v, card));
    const rules = keeperRulesEl(v, card, now);
    if (rules) page.append(rules);
    const runBox = el("section", "keeper-run");
    page.append(runBox);
    keeperOpen.run = runBox;

    const proposals = keeperProposals(data.workflows, card.id);
    const wiring = keeperWiring(v, st, proposals);
    const soonest = {};
    for (const lane of timelineLanes(v, now, 24 * 8)) soonest[lane.wake] = lane.marks[0].label;
    const col = (title, chips) => {
      const box = el("div", "keeper-feed");
      const head = el("div", "keeper-section-head");
      head.append(el("span", null, title));
      box.append(head);
      for (const c of chips) {
        const chip = el("div", "keeper-wire-chip" + (c.on ? "" : " off") + (c.fixed ? " fixed" : ""));
        chip.append(el("span", "keeper-wire-glyph", c.glyph), el("span", "keeper-wire-text", c.text));
        if (c.skill) chip.append(el("span", "keeper-wire-skill", c.skill));
        if (c.extra) chip.append(el("span", "hint", c.extra));
        box.append(chip);
      }
      return box;
    };
    page.append(
      col(
        "WAKES IT",
        wiring.triggers.map((t) => ({ ...t, extra: t.on ? soonest[t.id] || "" : "off" }))
      ),
      col("ITS WORK GOES", wiring.outputs)
    );

    if (proposals.length) {
      const box = el("div", "keeper-feed");
      const head = el("div", "keeper-section-head");
      head.append(el("span", null, "SUGGESTED WORK"), el("span", "hint", String(proposals.length)));
      box.append(head);
      for (const it of proposals) {
        const row = el("div", "keeper-proposal");
        row.append(
          el("span", "keeper-proposal-title", it.meta.title || it.slug),
          el("span", `wf-chip wf-${it.meta.status}`, it.meta.status),
          button("Open", "r-btn sm", () => open({ kind: "item", key: `${it.project}/${it.slug}` }))
        );
        box.append(row);
      }
      page.append(box);
    }

    const feed = el("div", "keeper-feed r-keeper-calls");
    page.append(feed);
    const krow = keeperRow(data.sessions, card.id);
    const latest = keeperLatestRun(v);
    // All / Needs you: the desktop's filter over the same model.
    const paintFeed = () => {
      const fv = keeperFeedView(v, krow, now, keeperOpen.pick);
      feed.replaceChildren();
      const head = el("div", "keeper-section-head");
      head.append(el("span", null, "CALLS"));
      if (fv.counts.needs) {
        const seg = el("div", "keeper-feed-filter");
        for (const [id, label] of [
          ["all", `All ${fv.counts.all}`],
          ["needs", `Needs you ${fv.counts.needs}`],
        ])
          seg.append(button(label, fv.filter === id ? "on" : "", () => {
            keeperOpen.pick = id;
            paintFeed();
          }));
        head.append(seg);
      } else head.append(el("span", "hint", card.pending ? `${card.pending} waiting to be delivered` : card.today));
      feed.append(head);
      if (!fv.rows.length) feed.append(el("p", "hint", "No calls yet. Each call lands here with what its run did."));
      for (const c of fv.rows) {
        const row = el("div", `keeper-call ${c.state}`);
        const body = el("div", "keeper-call-body");
        body.append(el("span", "keeper-call-text", `${c.text}${c.note ? ` — ${c.note}` : ""}`));
        if (c.reply) body.append(el("span", `keeper-reply${c.replyFailed ? " failed" : ""}`, c.reply));
        if (c.run) body.append(el("span", `keeper-call-run ${c.run.status}`, `${c.run.glyph} ${c.run.status === "working" || !c.run.line ? c.run.label : c.run.line}`));
        else if (c.line) body.append(el("span", "keeper-call-run finished", `✓ ${c.line}`));
        // The latest run's results are the run panel's, just above.
        row.append(el("span", "keeper-call-glyph", c.glyph), body, el("span", "hint", c.when));
        if (c.cancellable && actionsOn()) {
          const x = keeperButton("✕", "icon-btn", () => keeperAct(card.id, "cancel", { call: c.id }, "Call cancelled"));
          x.setAttribute("aria-label", "Cancel this call");
          row.append(x);
        }
        if (c.results.length && (fv.filter === "needs" || !latest || c.id !== latest.callId)) {
          const res = el("div", "keeper-results r-call-results");
          for (const r of c.results) res.append(keeperResultEl(r, card.id));
          row.append(res);
        }
        feed.append(row);
      }
    };
    paintFeed();
    const started = keeperStartedRows(data.sessions, card.id);
    if (started.length) {
      const box = el("div", "keeper-feed");
      const sh = el("div", "keeper-section-head");
      sh.append(el("span", null, "SESSIONS IT STARTED"), el("span", "hint", String(started.length)));
      box.append(sh);
      for (const s of started) box.append(sessionRow(s));
      page.append(box);
    }
    host.append(page);
  }

  /// A sheet with one text to write to a keeper; `send(text)` answers whether
  /// it went, and the keeper's page comes back once it did.
  function keeperTextSheet(id, { title, sub, placeholder, label, needsText, send }) {
    openSheet((host) => {
      sheetHead(host, title, sub);
      const ta = el("textarea", "r-ta");
      ta.maxLength = 4000;
      ta.placeholder = placeholder;
      const go = keeperButton(label, "r-btn primary wide", async () => {
        if (await send(ta.value.trim())) keeperSheet(id);
      });
      const ready = () => (go.disabled = needsText && !ta.value.trim());
      ta.oninput = ready;
      ready();
      host.append(ta, go);
      setTimeout(() => ta.focus(), 320);
    });
  }

  const keeperCallSheet = (card) =>
    keeperTextSheet(card.id, {
      title: `Ask ${card.name}`,
      sub: "Delivered at its next prompt, after your queued follow-ups — it wakes if it sleeps.",
      placeholder: "What should it do? Empty runs it as its charter says.",
      label: "Send",
      send: (text) => (text ? keeperAct(card.id, "call", { text }, `${card.name} will get it at its next prompt`) : runKeeper(card.id, card.name)),
    });

  /// Answer a result that needs you: your words go to the keeper as a call
  /// naming the result, which is then marked handled.
  function keeperAnswerSheet(id, r) {
    const v = keeperViews().find((x) => x.keeper.id === id);
    if (!v) return;
    keeperTextSheet(id, {
      title: `Answer ${v.keeper.name}`,
      sub: [`${r.did} ${r.thing}`.trim(), r.summary].filter(Boolean).join(" — "),
      placeholder: "What should it do?",
      label: "Send",
      needsText: true,
      send: async (text) =>
        (await keeperAct(id, "call", { text: keeperAnswerText(r, text) }, `${v.keeper.name} will get it at its next prompt`)) &&
        (await keeperAct(id, "settle", settleBody(r), `${v.keeper.name} will get it at its next prompt`)),
    });
  }

  // ── Bottom sheets: a change request, a check run ─────────────────────

  let sheetClosed = null; // what the open sheet runs however it closes

  function openSheet(build, closed = null) {
    closeSheet();
    sheetClosed = closed;
    const host = $("r-bsheet");
    host.replaceChildren(el("div", "r-grab"));
    build(host);
    document.body.classList.add("r-bsheet-open");
    buzz(6);
  }
  function closeSheet() {
    const was = sheetClosed;
    sheetClosed = null;
    if (was) was();
    document.body.classList.remove("r-bsheet-open");
    const a = document.activeElement;
    if (a && $("r-bsheet").contains(a)) a.blur();
  }

  function moreSheet() {
    openSheet((host) => {
      sheetHead(host, "More");
      const list = el("div", "r-more-list");
      for (const t of MORE_TABS) {
        const row = el("button", `r-more-row${t.tab === tab && view.kind !== "pairing" ? " on" : ""}`);
        row.type = "button";
        const text = el("span", "r-more-text");
        text.append(el("span", null, t.label), el("span", "r-more-sub", t.sub));
        row.append(el("span", "r-tab-ico", t.ico), text);
        const count = t.badge ? $(t.badge) : null;
        if (count && count.textContent) row.append(el("span", `r-badge${count.classList.contains("hot") ? " hot" : ""}`, count.textContent));
        row.onclick = () => {
          closeSheet();
          open({ kind: t.tab });
        };
        list.append(row);
      }
      host.append(list);
    });
  }

  function sheetHead(host, title, sub) {
    const h = el("div", "r-bsheet-h");
    h.append(el("span", null, title));
    h.append(button("✕", "icon-btn", closeSheet));
    host.append(h);
    if (sub) host.append(el("p", "hint r-bsheet-sub", sub));
  }

  const drafts = new Map(); // item key → the change request being typed

  function composeSheet(item) {
    const key = view.key;
    openSheet((host) => {
      sheetHead(host, "Request changes", (item.meta && item.meta.status) === "plan-review" ? "The note goes to the planner; it revises plan.md." : "The note goes to the executor; it changes the code.");
      const ta = el("textarea", "r-ta");
      ta.maxLength = RW.MAX_NOTE;
      ta.placeholder = "What to change, and why…";
      ta.value = drafts.get(key) || "";
      const count = el("div", "r-count");
      const paint = () => (count.textContent = `${[...ta.value].length} / ${RW.MAX_NOTE}`);
      ta.oninput = () => {
        drafts.set(key, ta.value);
        paint();
      };
      paint();
      const toggle = el("label", "r-toggle");
      const cb = el("input");
      cb.type = "checkbox";
      cb.checked = true;
      toggle.append(cb, el("span", null, "Launch the round now"));
      const err = el("p", "r-error hidden");
      const send = button("Send the change request", "r-btn primary wide", async () => {
        const v = RW.changeOp(ta.value, cb.checked);
        if (v.error) {
          err.textContent = v.error;
          err.classList.remove("hidden");
          return;
        }
        const ok = await runOp(item, v.op, cb.checked ? "Change request sent — round launched" : "Change request recorded", send, "compose", (why) => {
          err.textContent = why;
          err.classList.remove("hidden");
        });
        if (ok) {
          drafts.delete(key);
          closeSheet();
        }
      });
      host.append(ta, count, toggle, err, send);
      setTimeout(() => ta.focus(), 320);
    });
  }

  function checksSheet(item) {
    openSheet((host) => {
      sheetHead(host, "Run checks", "Picked checks run one after another on this round; nothing is posted anywhere.");
      const picks = RW.checkChoices(item);
      const ticked = new Set(picks.filter((p) => p.checked).map((p) => p.id));
      const err = el("p", "r-error hidden");
      const go = button("", "r-btn primary wide");
      const paintGo = () => (go.textContent = ticked.size ? `▶ Run ${ticked.size} check${ticked.size === 1 ? "" : "s"}` : "Pick a check");
      for (const p of picks) {
        const row = el("label", `r-check${ticked.has(p.id) ? " on" : ""}`);
        const cb = el("input");
        cb.type = "checkbox";
        cb.checked = ticked.has(p.id);
        cb.onchange = () => {
          cb.checked ? ticked.add(p.id) : ticked.delete(p.id);
          row.classList.toggle("on", cb.checked);
          paintGo();
        };
        const text = el("span", "r-check-t");
        text.append(el("b", null, p.label), el("span", "hint", p.what));
        row.append(cb, text);
        host.append(row);
      }
      // Nobody watches a session started from a phone, so it decides alone
      // unless asked otherwise.
      let mode = false;
      const modes = el("div", "r-seg r-seg-in");
      const paintModes = () => {
        for (const b of modes.children) b.classList.toggle("on", String(mode) === b.dataset.mode);
      };
      for (const [m, label] of [[false, "Autonomous"], [true, "Interactive"], [null, "Ask first"]]) {
        const b = button(label, "", () => {
          mode = m;
          paintModes();
        });
        b.dataset.mode = String(m);
        modes.append(b);
      }
      paintModes();
      host.append(el("div", "r-card-h r-sheet-gap", "HOW THE AGENTS WORK"), modes, err);
      go.onclick = async () => {
        const v = RW.checkOp([...ticked], mode);
        if (v.error) {
          err.textContent = v.error;
          err.classList.remove("hidden");
          return;
        }
        const ok = await runOp(item, v.op, "Checks started", go, "checks", (why) => {
          err.textContent = why;
          err.classList.remove("hidden");
        });
        if (ok) closeSheet();
      };
      paintGo();
      host.append(go);
    });
  }

  /// Jev's picks, as the desktop's Decisions tab offers them: shown, and
  /// answered only by this button (two taps).
  function jevCard(item, picks) {
    const card = el("section", "r-card r-jev");
    card.append(el("div", "r-card-h", "🧭 JEV"));
    for (const p of picks) {
      const row = el("div", "r-row");
      row.append(el("span", "wf-decision-id", p.id), inlineMd("r-row-main", p.answer), el("span", "wf-chip wf-jev", `${p.pct}%`));
      card.append(row);
    }
    card.append(el("p", "r-card-note dim", "Jev's confident picks. Nothing is answered until you take them."));
    const take = button(`Take Jev's ${picks.length === 1 ? "pick" : `${picks.length} picks`}`, "r-btn wide", (e) => takeJev(item, picks, e.currentTarget));
    take.style.marginTop = "10px";
    card.append(take);
    return card;
  }

  async function takeJev(item, picks, b) {
    if (!confirmTap(b, `jev-${item.project}/${item.slug}`)) return;
    const m = current();
    if (!m) return;
    b.disabled = true;
    let saved = 0;
    itemError = "";
    for (const p of picks) {
      const r = await call(m, decisionPath(item, p.id), { answer: p.answer });
      if (!r.ok) {
        itemError = r.status === 404 ? "That workflow item is gone." : actionError(r.status);
        flash(itemError);
        break;
      }
      keepDecisions(item, r.body);
      saved += 1;
    }
    if (saved) {
      buzz(15);
      flash(`${saved} answered with Jev's pick${saved === 1 ? "" : "s"}`);
    }
    itemKey = "";
    renderView(false, true);
  }

  const decisionPath = (item, id) => itemPath(item, `decisions/${encodeURIComponent(id)}`);

  /// Show `decisions` before the next poll. Every poll brings a new copy of
  /// the item, so the one a card was drawn with may no longer be shown.
  function keepDecisions(item, decisions) {
    item.decisions = decisions;
    const shown = findItem(`${item.project}/${item.slug}`);
    if (shown) shown.decisions = decisions;
  }

  // Answers being written, kept across repaints until sent.
  const answers = new Map();
  const draftKey = (id) => `${view.key} ${id}`;

  function openCard(item, d, iteration, jev) {
    const card = el("section", "wf-decision open");
    const h = el("div", "wf-decision-head");
    h.append(el("span", "wf-decision-id", d.id), inlineMd("wf-decision-text", d.text));
    card.append(h);
    const age = decisionAge(d, iteration);
    if (age.text) card.append(el("div", `wf-decision-meta${age.stale ? " wf-decision-stale" : ""}`, age.text));
    const answer = (text, b) => decide(item, d.id, text, b);
    if (d.options.length) {
      const opts = el("div", "wf-decision-options");
      for (const o of d.options) {
        const b = button("", `wf-decision-option${o.recommended ? " recommended" : ""}`);
        b.append(el("span", "wf-decision-key", o.key), inlineMd("wf-decision-option-text", o.text));
        if (o.recommended) b.append(el("span", "wf-chip wf-done", "recommended"));
        if (jev && jev.key === o.key) b.append(el("span", "wf-chip wf-jev", `Jev · ${jev.pct}%`));
        b.onclick = () => answer(o.label, b);
        opts.append(b);
      }
      card.append(opts);
    }
    if (d.recommendedText) {
      const rec = el("div", "wf-decision-rec");
      rec.append(el("span", "wf-chip wf-done", "recommended"), inlineMd("", d.recommendedText));
      card.append(rec);
    }
    const free = el("div", "wf-decision-free");
    const ta = el("textarea");
    ta.rows = 2;
    ta.placeholder = d.options.length ? "Or answer in your own words…" : "Your answer…";
    ta.value = answers.get(draftKey(d.id)) || "";
    ta.oninput = () => answers.set(draftKey(d.id), ta.value);
    free.append(ta);
    const actions = el("div", "wf-inline-actions");
    const own = button("Answer", "r-btn sm primary", (e) => (ta.value.trim() ? answer(ta.value.trim(), e.currentTarget) : ta.focus()));
    const leave = button("Let the agent decide", "r-btn sm", (e) => answer(AGENT_DECIDES, e.currentTarget));
    const drop = button("Drop", "r-btn sm ghost danger", (e) => runOp(item, { op: "drop-decision", id: d.id }, `${d.id} dropped`, e.currentTarget, `drop-${d.id}`));
    drop.disabled = !actionsOn();
    actions.append(own, leave, drop);
    card.append(free, actions);
    return card;
  }

  /// Answer a decision — the second tap sends, like every answer here.
  async function decide(item, id, answer, b) {
    if (!confirmTap(b, `dec-${view.key}-${id}-${answer}`)) return;
    const m = current();
    if (!m) return;
    b.disabled = true;
    const r = await call(m, decisionPath(item, id), { answer });
    if (r.ok) {
      keepDecisions(item, r.body);
      answers.delete(draftKey(id));
      itemError = "";
      buzz(15);
      flash(`${id} answered`);
    } else {
      itemError = r.status === 404 ? "That workflow item is gone." : actionError(r.status);
      flash(itemError); // the page's own line is above the questions, out of sight
    }
    itemKey = "";
    renderView(false, true);
  }

  // ── Pairing like a TV: the desktop shows a code, this device types it ──────

  function renderPairing(host) {
    shell(host, (root) => {
      const page = el("div", "r-pairing");
      const logo = document.querySelector("#sidebar-header .logo").cloneNode(true);
      logo.setAttribute("viewBox", LOGO_VIEWBOX.full);
      const unlinked = current() && !pairedHere();
      page.append(
        logo,
        el("h2", null, unlinked ? "Pair this device again" : pairingAnother ? "Pair another machine" : "Pair with your computer"),
        el(
          "p",
          null,
          unlinked
            ? `${current().name} no longer knows this device — it was unlinked there.`
            : "Your phone becomes a remote for clash: sessions, prompts and decisions, live."
        )
      );
      const steps = el("ol", "r-pair-steps");
      for (const [n, t] of [
        ["1", "In clash on your computer, open Settings › Remote access › Pair a new device."],
        ["2", "Type the 6-digit code it shows. It works once, for 2 minutes."],
      ]) {
        const li = el("li");
        li.append(el("b", null, n), el("span", null, t));
        steps.append(li);
      }
      page.append(steps);

      const code = el("div", "r-code");
      const cells = Array.from({ length: 6 }, () => el("div", "r-code-cell"));
      const input = el("input");
      input.type = "text";
      input.inputMode = "numeric";
      input.autocomplete = "one-time-code";
      input.maxLength = 7;
      input.setAttribute("aria-label", "Pairing code");
      code.append(...cells, input);
      const paint = () => {
        const digits = pairCode(input.value);
        cells.forEach((c, i) => {
          c.textContent = digits[i] || "";
          c.classList.toggle("full", i < digits.length);
          c.classList.toggle("cur", document.activeElement === input && i === Math.min(digits.length, 5));
        });
        return digits;
      };
      input.oninput = () => {
        const digits = paint();
        if (digits.length === 6) pair(digits);
      };
      input.onfocus = paint;
      input.onblur = paint;
      code.onclick = () => input.focus();
      page.append(code);

      const more = el("div", "r-pair-more");
      const addr = el("input");
      addr.type = "text";
      addr.inputMode = "url";
      addr.autocapitalize = "off";
      addr.spellcheck = false;
      addr.placeholder = "Address (100.64.1.2:7878)";
      addr.value = pairingAnother ? "" : location.origin;
      const name = el("input");
      name.type = "text";
      name.placeholder = "This device's name (optional)";
      more.append(addr, name);
      if (!pairingAnother) addr.classList.add("hidden");
      const change = button(`Pairing with ${location.host} · change`, "r-btn ghost sm", () => {
        addr.classList.remove("hidden");
        change.classList.add("hidden");
        addr.focus();
      });
      if (pairingAnother) change.classList.add("hidden");
      page.append(more, change);
      const note = el("p", "hint");
      note.id = "pair-note";
      page.append(note);
      root.append(page);

      async function pair(digits) {
        input.blur();
        const url = parseOrigin(addr.value) || location.origin;
        note.textContent = "Pairing…";
        const fail = (text) => {
          note.textContent = text;
          buzz([20, 40, 20]);
          code.classList.remove("shake");
          void code.offsetWidth;
          code.classList.add("shake");
          input.value = "";
          paint();
        };
        let res;
        try {
          res = await fetch(`${url}/api/pair`, {
            method: "POST",
            headers: { "Content-Type": "application/json", "ngrok-skip-browser-warning": "1" },
            body: JSON.stringify({ code: digits, name: name.value.trim(), device: deviceId() }),
            cache: "no-store",
          });
        } catch (_) {
          fail(`No answer from ${url}.`);
          return;
        }
        if (!res.ok) {
          fail((await res.text().catch(() => "")) || `Pairing failed (HTTP ${res.status}).`);
          return;
        }
        const answer = await res.json().catch(() => ({}));
        if (!answer.token) {
          fail("That machine answered without a token.");
          return;
        }
        machines = addInstance(machines, { url, token: answer.token, name: answer.host || "" });
        saveInstances(store, machines);
        polls.delete(url);
        buzz([15, 50, 30]);
        flash(`Paired with ${answer.host || url}`);
        switchTo(url);
      }
      setTimeout(() => input.focus(), 300);
      paint();
    });
  }

  // ── Wiring ──────────────────────────────────────────────────────────

  const openDrawer = () => {
    renderDrawer();
    refreshPush();
    document.body.classList.add("drawer-open");
  };
  const closeDrawer = () => document.body.classList.remove("drawer-open");
  $("r-machine").onclick = openDrawer;
  const mark = document.querySelector("#sidebar-header .logo").cloneNode(true);
  mark.setAttribute("viewBox", LOGO_VIEWBOX.mark);
  mark.removeAttribute("preserveAspectRatio");
  $("r-mark").append(mark);
  $("r-mark").onclick = openDrawer;
  $("r-close").onclick = closeDrawer;
  fitLogo(document.querySelector("#sidebar-header > .logo"));
  $("r-scrim").onclick = closeDrawer;
  $("r-bscrim").onclick = closeSheet;
  // A sheet dragged down by its handle or title, or with its content at the
  // top, follows the finger and closes (remote-model.js sheetDragCloses).
  // The move listener is not passive: it cancels iOS's own bounce.
  const bsheet = $("r-bsheet");
  let sheetDrag = null;
  bsheet.addEventListener(
    "touchstart",
    (e) => {
      const t = e.touches[0];
      const handle = e.target.closest(".r-grab, .r-bsheet-h") && !e.target.closest("button");
      const field = e.target.closest("textarea, input, select, [contenteditable]");
      // A thread that scrolls inside the sheet keeps the finger for itself.
      const thread = e.target.closest(".r-sub");
      sheetDrag = e.touches.length === 1 && (handle || (bsheet.scrollTop <= 0 && !field && !thread)) ? { x: t.clientX, y: t.clientY, at: performance.now(), dy: 0, lock: false } : null;
    },
    { passive: true }
  );
  bsheet.addEventListener(
    "touchmove",
    (e) => {
      if (!sheetDrag) return;
      const dx = e.touches[0].clientX - sheetDrag.x;
      const dy = e.touches[0].clientY - sheetDrag.y;
      // The first move decides: mostly down is a drag; a scroll up or a
      // sideways swipe on a strip of chips is left alone.
      if (!sheetDrag.lock) {
        if (dy <= 0 || Math.abs(dx) >= dy) {
          sheetDrag = null;
          return;
        }
        sheetDrag.lock = true;
        bsheet.classList.add("dragging");
      }
      if (e.cancelable) e.preventDefault();
      sheetDrag.dy = Math.max(0, dy);
      bsheet.style.transform = `translateY(${sheetDrag.dy}px)`;
    },
    { passive: false }
  );
  const sheetDragEnd = (e) => {
    const d = sheetDrag;
    sheetDrag = null;
    if (!d || !d.lock) return;
    bsheet.classList.remove("dragging");
    bsheet.style.removeProperty("transform");
    if (e.type === "touchend" && sheetDragCloses(d.dy, performance.now() - d.at, bsheet.offsetHeight)) closeSheet();
  };
  bsheet.addEventListener("touchend", sheetDragEnd);
  bsheet.addEventListener("touchcancel", sheetDragEnd);
  $("r-back").onclick = () => {
    if (view.kind === "pairing") {
      pairingAnother = false;
      open({ kind: tab });
    } else back();
  };
  for (const b of document.querySelectorAll(".r-tab[data-tab]")) b.onclick = () => open({ kind: b.dataset.tab });
  $("r-tab-more").onclick = moreSheet;
  $("r-new").onclick = () => open({ kind: "new" });

  // A swipe in from the left edge opens the machines; a swipe left closes them.
  let swipe = null;
  document.addEventListener(
    "touchstart",
    (e) => {
      const t = e.touches[0];
      // Two fingers are a pinch, never a swipe.
      swipe = e.touches.length > 1 ? null : { x: t.clientX, y: t.clientY, edge: t.clientX < 22, open: document.body.classList.contains("drawer-open") };
    },
    { passive: true }
  );
  document.addEventListener(
    "touchend",
    (e) => {
      if (!swipe) return;
      const t = e.changedTouches[0];
      const dx = t.clientX - swipe.x;
      const dy = Math.abs(t.clientY - swipe.y);
      if (swipe.edge && !swipe.open && dx > 60 && dy < 50) {
        if (isDeep(view) && !wide()) back();
        else openDrawer();
      } else if (swipe.open && dx < -60 && dy < 50) closeDrawer();
      swipe = null;
    },
    { passive: true }
  );

  // Pull to refresh on the lists: the list follows the finger and, past the
  // threshold, polls at once. The move listener is not passive: at the top it
  // cancels iOS's own bounce, which would move the list a second time.
  const ptr = $("r-ptr");
  const pane = $("r-list-pane");
  const PTR_AT = 64; // the pull that refreshes, in px the list moved
  const PTR_HOLD = 52; // the gap held open while it refreshes
  const PTR_MAX = 120;
  let pull = null;
  let refreshing = false;
  let ptrRest = 0;
  const viewEl = $("r-view");
  // Resistance, like a native list: the list lags the finger, more so past
  // the threshold.
  const ptrDistance = (dy) => {
    const d = Math.max(0, dy) * 0.55;
    return d <= PTR_AT ? d : Math.min(PTR_MAX, PTR_AT + (d - PTR_AT) * 0.45);
  };
  const ptrShow = (d) => {
    clearTimeout(ptrRest);
    const k = Math.min(1, d / PTR_AT);
    pane.classList.add("ptr-on", "pulling");
    pane.classList.toggle("ready", d >= PTR_AT);
    pane.style.setProperty("--ptr-d", `${d}px`);
    pane.style.setProperty("--ptr-o", String(k));
    pane.style.setProperty("--ptr-r", `${k * 270}deg`);
  };
  // The list slides back and the arrow fades at the angle it has; the angle
  // and the list's transform go once that is over, or it would turn back.
  const ptrHide = () => {
    pane.classList.remove("pulling", "ready");
    pane.style.removeProperty("--ptr-d");
    pane.style.removeProperty("--ptr-o");
    ptrRest = setTimeout(() => {
      pane.classList.remove("ptr-on");
      pane.style.removeProperty("--ptr-r");
    }, 320);
  };
  // One turn of `r-spin` (index.html): a spin stops on a whole turn, so it
  // ends at the angle it started from and never jumps.
  const PTR_TURN_MS = 700;
  viewEl.addEventListener(
    "touchstart",
    (e) => {
      touching = true;
      const list = view.kind !== "pairing";
      const t = e.touches[0];
      pull = !refreshing && list && e.touches.length === 1 && viewEl.scrollTop <= 0 ? { x: t.clientX, y: t.clientY, d: 0, armed: false, lock: false } : null;
    },
    { passive: true }
  );
  viewEl.addEventListener("scroll", () => (scrolledAt = performance.now()), { passive: true });
  viewEl.addEventListener(
    "touchmove",
    (e) => {
      if (!pull) return;
      const dx = e.touches[0].clientX - pull.x;
      const dy = e.touches[0].clientY - pull.y;
      // The first move decides: mostly down is a pull, anything else (a
      // sideways swipe on a strip of chips, a scroll up) is left alone.
      if (!pull.lock) {
        if (dy <= 0 || Math.abs(dx) >= dy) {
          pull = null;
          return;
        }
        pull.lock = true;
      }
      if (viewEl.scrollTop > 0 || (dy <= 0 && pull.d === 0)) {
        if (pull.d > 0) ptrHide();
        pull = null;
        return;
      }
      if (e.cancelable) e.preventDefault();
      pull.d = ptrDistance(dy);
      if (pull.d >= PTR_AT && !pull.armed) buzz(6);
      pull.armed = pull.d >= PTR_AT;
      ptrShow(pull.d);
    },
    { passive: false }
  );
  const ptrEnd = async (e) => {
    touching = e.touches.length > 0;
    if (!pull) return;
    const fire = e.type === "touchend" && pull.d >= PTR_AT;
    pull = null;
    if (!fire) {
      ptrHide();
      return;
    }
    refreshing = true;
    pane.classList.remove("pulling", "ready");
    pane.style.setProperty("--ptr-d", `${PTR_HOLD}px`);
    pane.style.setProperty("--ptr-o", "1");
    ptr.classList.add("spin");
    const t0 = performance.now();
    docs.clear();
    try {
      await Promise.all([tick(), tab === "insights" && insightsFace === "usage" && usageView ? usageView.refresh() : null]);
    } catch (err) {
      console.warn("refresh failed", err);
    }
    // At least one whole turn, so it is seen (a local poll answers in a
    // frame), and only whole turns.
    const turns = Math.max(1, Math.ceil((performance.now() - t0) / PTR_TURN_MS));
    await sleep(Math.max(0, t0 + turns * PTR_TURN_MS - performance.now()));
    ptr.classList.remove("spin");
    refreshing = false;
    ptrHide();
  };
  viewEl.addEventListener("touchend", ptrEnd);
  viewEl.addEventListener("touchcancel", ptrEnd);
  // The open pane's documents scroll too: a poll's repaint waits for them.
  const detailEl = $("r-detail");
  detailEl.addEventListener("touchstart", () => (touching = true), { passive: true });
  detailEl.addEventListener("scroll", () => (scrolledAt = performance.now()), { passive: true });
  for (const t of ["touchend", "touchcancel"]) detailEl.addEventListener(t, (e) => (touching = e.touches.length > 0), { passive: true });

  // The phone keyboard: the app is the visible viewport (index.html #r-app),
  // so with the keyboard up the dock and composer sit on it and the tab bar
  // steps aside. The full height is the tallest seen: iOS and Android disagree
  // on whether the layout shrinks with the keyboard.
  const KEYBOARD_SETTLE_MS = 500; // its slide is over
  let vvTallest = 0;
  let vvWidth = 0;
  /// With the keyboard up, a drag nothing under the finger can follow is
  /// dropped: iOS would slide the page, and its header, with it.
  let pinTouch = null;
  function pinStart(e) {
    pinTouch = e.touches.length === 1 ? { x: e.touches[0].clientX, y: e.touches[0].clientY } : null;
  }
  function pinMove(e) {
    if (!pinTouch || e.touches.length !== 1 || !e.cancelable) return;
    const dx = e.touches[0].clientX - pinTouch.x;
    const dy = e.touches[0].clientY - pinTouch.y;
    if (Math.abs(dx) >= Math.abs(dy)) return;
    const boxes = [];
    for (let n = e.target; n && n !== document.body; n = n.parentElement) {
      if (n.scrollHeight > n.clientHeight && /auto|scroll/.test(getComputedStyle(n).overflowY)) boxes.push({ top: n.scrollTop, height: n.clientHeight, full: n.scrollHeight });
    }
    if (!scrollsInside(boxes, dy)) e.preventDefault();
  }
  // Listening costs every scroll a wait for the page: only while it matters.
  function pinPage(on) {
    const set = on ? "addEventListener" : "removeEventListener";
    document[set]("touchstart", pinStart, { passive: true });
    document[set]("touchmove", pinMove, { passive: false });
  }
  function trackKeyboard() {
    const vv = window.visualViewport;
    if (!vv) return;
    const page = document.documentElement;
    if (page.clientWidth !== vvWidth) {
      vvWidth = page.clientWidth; // rotated: a new tallest
      vvTallest = 0;
    }
    vvTallest = Math.max(vvTallest, visibleHeight(vv), page.clientHeight);
    const typing = !!document.activeElement && document.activeElement.matches("input, textarea, [contenteditable]");
    const frame = keyboardFrame(vv, vvTallest, typing);
    const sizes = { "--r-vv-top": frame && frame.top, "--r-vv-h": frame && frame.height, "--r-vv-bottom": frame && frame.bottom };
    for (const [name, px] of Object.entries(sizes)) {
      if (frame) page.style.setProperty(name, `${px}px`);
      else page.style.removeProperty(name);
    }
    const was = document.body.classList.contains("r-keyboard");
    document.body.classList.toggle("r-keyboard", !!frame);
    // The keyboard is gone and the page is still slid: back to its top.
    if (!frame && (vv.scale || 1) < 1.01 && (vv.offsetTop > 0 || window.scrollY > 0)) window.scrollTo(0, 0);
    measureBottom();
    if (was === !!frame) return;
    pinPage(!!frame);
    requestAnimationFrame(() => {
      keepLatestInView();
      // The question card shrinks with the page: its own field stays in sight.
      if (frame && document.activeElement) document.activeElement.scrollIntoView({ block: "nearest" });
    });
  }
  if (window.visualViewport) {
    window.visualViewport.addEventListener("resize", trackKeyboard);
    window.visualViewport.addEventListener("scroll", trackKeyboard);
    // The keyboard can be up before the field has the focus, and no resize
    // follows. Not on focusout: a page that grew under a press would miss it.
    document.addEventListener("focusin", () => {
      trackKeyboard();
      setTimeout(trackKeyboard, KEYBOARD_SETTLE_MS);
    });
    trackKeyboard(); // the keyboard-down height, before any keyboard
  }
  window.addEventListener("resize", () => {
    fitTerminal();
    measureBottom();
  });
  wideQuery.addEventListener("change", () => renderView(false, true));
  railQuery.addEventListener("change", measureBottom);

  render();
  tick();
  watchState();
  setInterval(lookTick, REMOTE_POLL_MS);
  /// Back in front, or back on a network: every held request may be dead,
  /// so the lists and the open screen start over at once.
  function resume() {
    watchState();
    lookTick();
    if (view.kind === "session") startScreen();
  }
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState !== "visible") {
      markVisited();
      return releaseFit();
    }
    resume();
  });
  window.addEventListener("online", resume);
  window.addEventListener("pageshow", (e) => {
    if (e.persisted) resume();
  });
  window.addEventListener("pagehide", markVisited);
})();
