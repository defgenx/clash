// The phone remote page (docs/remote.md): the desktop's inbox, sessions and
// workflow decisions as a phone app, painted with the Mac's own look.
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

  let machines = loadInstances(store);
  const polls = new Map(); // url → poll record
  let selected = null; // url
  let data = null; // { url, sessions, workflows, workspaces, allow, at } of the selected machine
  let lookKey = ""; // the last look applied, as JSON
  let termLook = null; // the desktop terminal's palette and font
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
  if (!selected && machines.length) selected = machines[0].url;

  const current = () => machines.find((x) => x.url === selected);
  const buzz = (ms = 8) => {
    try {
      if (navigator.vibrate) navigator.vibrate(ms);
    } catch (_) {}
  };

  async function call(machine, path, body, timeoutMs = 4000) {
    const ctl = new AbortController();
    const timer = setTimeout(() => ctl.abort(), timeoutMs);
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
      if (!res.ok) return { error: `HTTP ${res.status}`, status: res.status };
      if (res.status === 204) return { ok: true, body: null };
      return { ok: true, body: await res.json() };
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

  async function pollSelected() {
    const m = current();
    if (!m) return;
    const [r, look] = await Promise.all([call(m, "/api/state"), call(m, "/api/appearance")]);
    if (look.ok) applyLook(look.body);
    if (!r.ok) {
      polls.set(m.url, recordPoll(polls.get(m.url), r, Date.now()));
      return;
    }
    polls.set(m.url, recordPoll(polls.get(m.url), { ok: true, status: r.body.status }, Date.now()));
    data = {
      url: m.url,
      sessions: Array.isArray(r.body.sessions) ? r.body.sessions : [],
      workflows: Array.isArray(r.body.workflows) ? r.body.workflows : [],
      workspaces: r.body.workspaces || null,
      allow: r.body.allow || { actions: false, control: false },
      at: Date.now(),
    };
  }

  async function tick() {
    await Promise.all(machines.filter((m) => m.url !== selected).map(pollOne));
    await pollSelected();
    render();
  }

  // ── The Mac's look ──────────────────────────────────────────────────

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
    if (term) {
      dropTerminal();
      if (view.kind === "session") renderView(true);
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
  function sessionRow(s) {
    const item = el("div", "session-item");
    item.append(el("div", `status-ring ${statusClass(s)}`));
    const meta = el("div", "session-meta");
    meta.append(el("div", "session-name", displayName(s)));
    const sub = el("div", "session-sub");
    sub.append(el("span", "agent-badge", (AGENT_BADGES[s.agent] || AGENT_BADGES.claude).short));
    const st = statusInfo(s);
    sub.append(el("span", `status-label ${st.cls}`, `${st.icon} ${st.label}`));
    if (s.git_branch) sub.append(el("span", "branch", s.git_branch));
    meta.append(sub);
    item.append(meta);
    item.onclick = () => open({ kind: "session", id: s.id });
    return item;
  }

  /// A workflow row, as the desktop's WORKFLOWS list builds it.
  function itemRow(item) {
    const key = `${item.project}/${item.slug}`;
    const info = wfStatusInfo(item.meta && item.meta.status);
    const row = el("div", "session-item wf-item");
    row.append(el("div", `status-ring wf-ring ${info.cls}`));
    const meta = el("div", "session-meta");
    meta.append(el("span", "session-name", (item.meta && item.meta.title) || item.slug));
    const sub = el("span", "session-sub");
    sub.append(el("span", `status-label ${info.cls}`, info.label));
    sub.append(el("span", "proj", item.project));
    const open_ = openDecisions(item).length;
    if (open_) sub.append(el("span", "wf-chip wf-changes", `❓ ${open_}`));
    meta.append(sub);
    row.append(meta);
    row.onclick = () => open({ kind: "item", key });
    return row;
  }

  // ── Navigation ──────────────────────────────────────────────────────

  const isTab = (k) => ["inbox", "sessions", "workflows", "new"].includes(k);

  /// Go to a tab or open a session/item on top of the current tab.
  function open(next) {
    if (isTab(next.kind)) tab = next.kind;
    view = next;
    pairingAnother = false;
    document.body.classList.remove("drawer-open");
    buzz(5);
    renderView(true);
    if (next.kind === "session") startScreen();
    else stopScreen();
  }

  const back = () => open({ kind: tab });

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
  }

  function rows() {
    return data && data.url === selected ? attentionRows({ sessions: data.sessions, workflows: data.workflows }) : [];
  }

  function renderDrawer() {
    const now = Date.now();
    const box = $("r-machines");
    box.replaceChildren();
    for (const m of machines) {
      const v = instanceView(m, polls.get(m.url), now);
      const card = el("div", `mx-card mx-${v.state}${v.url === selected ? " r-selected" : ""}`);
      const chip = { connected: "wf-done", reconnecting: "wf-active", checking: "wf-active" }[v.state] || "mx-lost";
      const top = el("div", "mx-top");
      top.append(el("span", "mx-name", v.name), el("span", `wf-chip ${chip}`, v.state));
      if (v.needsYou != null) top.append(el("span", `mx-needs${v.needsYou ? " hot" : ""}`, `${v.needsYou} need you`));
      const forget = button("Forget", "mx-forget", (e) => {
        e.stopPropagation();
        machines = removeInstance(machines, v.url);
        saveInstances(store, machines);
        polls.delete(v.url);
        if (selected === v.url) selected = machines.length ? machines[0].url : null;
        data = null;
        open({ kind: "inbox" });
        tick();
      });
      top.append(forget);
      card.append(top, el("div", "mx-detail", v.detail));
      if (v.facts.length) card.append(el("div", "mx-facts", v.facts.join(" · ")));
      card.onclick = () => {
        if (selected === v.url) {
          document.body.classList.remove("drawer-open");
          return;
        }
        selected = v.url;
        data = null;
        lookKey = "";
        wsPick = null;
        open({ kind: "inbox" });
        tick();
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
    }
  }

  /// Top bar, tab bar and badges: where you are, and what waits on you.
  function renderChrome() {
    const m = current();
    const v = m ? instanceView(m, polls.get(selected), Date.now()) : null;
    const ind = connectionIndicator(v);
    const ring = { connected: "running", reconnecting: "waiting", lost: "errored", none: "done" }[ind.state] || "done";
    $("r-machine-ring").className = `status-ring ${ring}`;
    $("r-machine-name").textContent = v ? v.name : "No machine";
    $("r-machine").title = ind.text;

    let title = { inbox: "Inbox", sessions: "Sessions", workflows: "Workflows", new: "New session", pairing: "Pair" }[view.kind] || "";
    if (view.kind === "session") {
      const s = data && data.sessions.find((x) => x.id === view.id);
      title = s ? displayName(s) : "Session";
    } else if (view.kind === "item") {
      const it = findItem(view.key);
      title = it ? (it.meta && it.meta.title) || it.slug : "Workflow item";
    }
    $("r-title").textContent = title;
    const deep = view.kind === "session" || view.kind === "item";
    $("r-back").classList.toggle("hidden", !deep && !(view.kind === "pairing" && pairingAnother));
    document.body.classList.toggle("r-session", view.kind === "session");
    document.body.classList.toggle("r-onboard", view.kind === "pairing");
    document.body.classList.toggle("r-nomachine", !machines.length);

    for (const b of document.querySelectorAll(".r-tab")) b.classList.toggle("on", b.dataset.tab === (deep ? tab : view.kind));
    const all = rows();
    // Hot while anything sits in the inbox's "Needs you now" section.
    const blocking = all.filter((r) => groupOf(r).id === "now").length;
    const ib = $("r-badge-inbox");
    ib.textContent = all.length ? String(all.length) : "";
    ib.classList.toggle("hot", blocking > 0);
    const decisions = data ? data.workflows.reduce((n, i) => n + openDecisions(i).length, 0) : 0;
    $("r-badge-workflows").textContent = decisions ? String(decisions) : "";
    const prompting = data ? data.sessions.filter((s) => s.is_running && s.status === "Prompting").length : 0;
    const sb = $("r-badge-sessions");
    sb.textContent = prompting ? String(prompting) : "";
    sb.classList.toggle("hot", prompting > 0);

    // The home-screen icon carries the count, as an installed app's would.
    document.title = all.length ? `(${all.length}) clash` : "clash remote";
    try {
      if (navigator.setAppBadge) all.length ? navigator.setAppBadge(all.length) : navigator.clearAppBadge();
    } catch (_) {}
  }

  // ── The main area ───────────────────────────────────────────────────

  let shellFor = ""; // which view the main area's DOM was built for

  function viewId() {
    if (view.kind === "session") return `s:${view.id}`;
    if (view.kind === "item") return `i:${view.key}`;
    return view.kind;
  }

  function renderView(rebuild) {
    if (!pairedHere() && view.kind !== "pairing") view = { kind: "pairing" };
    if (pairedHere() && view.kind === "pairing" && !pairingAnother) view = { kind: tab };
    renderChrome();
    const id = viewId();
    const host = $("r-view");
    if (rebuild || shellFor !== id) {
      shellFor = id;
      host.replaceChildren();
      host._built = null;
      host.scrollTop = 0;
      $("r-dock").classList.add("hidden");
      if (view.kind === "session") buildSession(host);
    }
    if (view.kind === "pairing") renderPairing(host);
    else if (view.kind === "inbox") renderInbox(host);
    else if (view.kind === "sessions") renderSessions(host);
    else if (view.kind === "workflows") renderWorkflows(host);
    else if (view.kind === "item") renderItem(host);
    else if (view.kind === "new") renderNew(host);
    else renderSession();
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

  const loading = () => el("div", "r-empty", "Loading…");

  // ── Inbox: the desktop's inbox tab (attention.js decides every row) ──

  function renderInbox(host) {
    const sh = shell(host, (root) => {
      const hero = el("div", "r-hero");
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
      return;
    }
    const all = rows();
    const v = inboxView(all, { ...inboxFilter, snoozes: {}, now: Date.now() });
    // The headline counts what its "Needs you now" section lists.
    const blocking = all.filter((r) => groupOf(r).id === "now").length;
    sh.hero.className = `r-hero${v.total ? "" : " calm"}`;
    sh.hero.replaceChildren(
      el("div", "r-hero-n", v.total ? String(blocking || v.total) : "✓"),
      el("div", "r-hero-t", v.total ? (blocking ? `${blocking === 1 ? "needs" : "need"} you now` : "waiting on you") : "All clear"),
      el(
        "div",
        "r-hero-s",
        v.total
          ? `${v.total} in the inbox${blocking ? ` · ${v.total - blocking} can wait` : ""}`
          : "Every session has been answered and no item is parked on a decision."
      )
    );
    const running = data.sessions.filter((s) => s.is_running);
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
      const empty = el("div", "r-empty");
      empty.append(el("span", "r-empty-ico", v.total ? "∅" : "☕"), document.createTextNode(v.total ? "Nothing in this section." : "Nothing is waiting on you."));
      sh.body.append(empty);
      return;
    }
    for (const g of v.groups) {
      const label = el("div", "inbox-group", `${g.label} `);
      label.append(el("span", "wf-seg-n", String(g.rows.length)));
      sh.body.append(label);
      for (const r of g.rows) {
        const row = el("div", `inbox-row band-${r.band}`);
        const s = r.kind === "session" && data.sessions.find((x) => x.id === r.sessionId);
        const info = r.kind === "session" ? statusInfo(s || { status: r.status }) : wfStatusInfo(r.status);
        row.append(el("span", `${r.kind === "session" ? "status-ring" : "status-ring wf-ring"} ${info.cls}`));
        const main = el("span", "inbox-main");
        main.append(el("span", "inbox-title", r.title));
        const sub = el("span", "inbox-sub");
        sub.append(el("span", `status-label ${info.cls}`, info.label), el("span", "dim", r.context || ""));
        main.append(sub, el("span", "inbox-why", r.reasons.join(" · ")));
        row.append(main, el("span", "inbox-age dim", wfAgo(r.since)));
        row.onclick = () =>
          r.kind === "session" ? open({ kind: "session", id: r.sessionId }) : open({ kind: "item", key: `${r.project}/${r.slug}` });
        sh.body.append(row);
      }
    }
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
      root.append(chips, search, list);
      return { chips, list };
    });
    if (!data || data.url !== selected) {
      sh.list.replaceChildren(loading());
      return;
    }
    // The desktop's workspaces: each shows the sessions it owns, plus the
    // ones no workspace owns (UNASSIGNED), as the sidebar there does.
    const ws = (data.workspaces && Array.isArray(data.workspaces.list) && data.workspaces.list) || [];
    const pick = wsPick == null ? Number(data.workspaces && data.workspaces.active) || 0 : wsPick;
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
    const unassigned = owned ? sessions.filter((s) => !ownedAnywhere.has(s.id)) : [];
    sh.list.replaceChildren();
    const section = (label, rowsOf) => {
      const head = el("div", "section-label", label);
      head.append(el("span", "count", String(rowsOf.length)));
      sh.list.append(head);
      for (const s of rowsOf) sh.list.append(sessionRow(s));
    };
    for (const g of sessionSections(mine, sectionOf)) section(g.label, g.rows);
    if (unassigned.length) section("UNASSIGNED", unassigned);
    if (!mine.length && !unassigned.length) {
      const empty = el("div", "r-empty");
      empty.append(el("span", "r-empty-ico", "❯_"), document.createTextNode(q ? "No session matches." : "No sessions in this workspace."));
      sh.list.append(empty);
    }
  }

  // ── Workflows: what is parked on you first ──────────────────────────

  function renderWorkflows(host) {
    const sh = shell(host, (root) => {
      const list = el("div", "r-list");
      root.append(list);
      return { list };
    });
    if (!data || data.url !== selected) {
      sh.list.replaceChildren(loading());
      return;
    }
    const live = data.workflows.filter((i) => !["done", "abandoned"].includes(i.meta && i.meta.status));
    const needs = live.filter((i) => workflowReasons(i).length);
    const rest = live.filter((i) => !workflowReasons(i).length);
    sh.list.replaceChildren();
    const section = (label, items) => {
      if (!items.length) return;
      const head = el("div", "section-label", label);
      head.append(el("span", "count", String(items.length)));
      sh.list.append(head);
      for (const i of items) sh.list.append(itemRow(i));
    };
    section("NEEDS YOU", needs);
    section("IN PROGRESS", rest);
    if (!live.length) {
      const empty = el("div", "r-empty");
      empty.append(el("span", "r-empty-ico", "⇶"), document.createTextNode("No open workflow items on this machine."));
      sh.list.append(empty);
    }
  }

  // ── A session: its terminal, the prompt, keys, a follow-up, stash ──────

  let screen = null; // { lines, prompt, view, hash, at }
  let sessionError = "";
  let armed = null; // { id, at } — the button waiting for its second tap
  let watchSeq = 0; // bumps to end the running screen watch
  let term = null; // { t, cols, rows, ansi }
  let actualSize = false;
  let followOpen = false;
  let termFocused = false;

  const sessionPath = (what) => `/api/sessions/${encodeURIComponent(view.id)}/${what}`;

  // May this device type freely into sessions (the machine's
  // `remote.control`)? Then the terminal is a keyboard.
  const typing = () => !!(data && data.allow && data.allow.control);
  const isArmed = (id) => armed && armed.id === id && Date.now() - armed.at < ARM_MS;

  function startScreen() {
    screen = null;
    sessionError = "";
    armed = null;
    followOpen = false;
    watchSeq += 1;
    watchScreen(watchSeq);
  }

  function stopScreen() {
    watchSeq += 1;
    dropTerminal();
  }

  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  /// The screen, live: each request names the screen already shown and the
  /// machine answers as soon as it changes (or after a few seconds), so
  /// output appears as it comes. One loop per open session view.
  async function watchScreen(seq) {
    while (seq === watchSeq && view.kind === "session") {
      if (document.visibilityState !== "visible") {
        await sleep(800);
        continue;
      }
      const m = current();
      if (!m) return;
      const id = view.id;
      const after = screen && screen.hash ? `?after=${screen.hash}&wait=12` : "";
      const r = await call(m, sessionPath("screen") + after, undefined, 16000);
      if (seq !== watchSeq || view.kind !== "session" || view.id !== id) return;
      if (r.ok) {
        const before = screen && screen.prompt;
        screen = {
          lines: r.body.lines || [],
          prompt: r.body.prompt || null,
          view: r.body.view || null,
          hash: r.body.hash || "",
          at: Date.now(),
        };
        // A prompt just appeared: say so in the hand.
        if (screen.prompt && !before) buzz([12, 60, 12]);
        sessionError = "";
      } else {
        sessionError = actionError(r.status);
      }
      renderSession();
      if (!r.ok) await sleep(1500);
    }
  }

  function dropTerminal() {
    if (term) term.t.dispose();
    term = null;
    termFocused = false;
  }

  let parts = null; // the session view's DOM

  function buildSession(host) {
    dropTerminal();
    const root = el("div", "r-enter");
    const head = el("div", "r-shead");
    const ring = el("span", "status-ring");
    const meta = el("div", "r-shead-meta");
    const sub = el("div", "r-shead-sub");
    meta.append(sub);
    head.append(ring, meta);

    // Running it, as on the desktop: start a stashed one, reload, stash, kill.
    const acts = el("div", "r-acts");
    const start = button("▶ Start", "r-btn sm primary", () => lifecycle("start"));
    const reload = button("⟳ Reload", "r-btn sm", () => lifecycle("reload"));
    const stash = button("⏸ Stash", "r-btn sm", () => stashNow());
    const kill = button("✕ Kill", "r-btn sm danger", () => lifecycle("kill"));
    acts.append(start, reload, stash, kill);

    const err = el("p", "r-error hidden");
    err.setAttribute("role", "alert");

    const box = el("div", "r-term-box");
    const fit = el("div", "r-term-fit");
    const scale = el("div", "r-term-scale");
    fit.append(scale);
    const zoom = button("⤢", "icon-btn r-term-zoom", (e) => {
      e.stopPropagation();
      actualSize = !actualSize;
      fitTerminal();
      renderSession();
    });
    const tapType = el("div", "r-tap-type hidden", "⌨  Tap to type");
    box.append(fit, zoom, tapType);
    // Typing goes into the terminal itself: tap it for the keyboard.
    box.onclick = () => {
      if (term && typing()) term.t.focus();
    };
    const foot = el("div", "r-term-foot");
    const dot = el("span", "r-live-dot");
    const age = el("span");
    foot.append(dot, age);
    const noteEl = el("p", "hint r-note");

    root.append(head, acts, err, box, foot, noteEl);
    host.append(root);

    // The dock: the prompt's answers, the keys and a follow-up, in reach.
    const dock = $("r-dock");
    dock.replaceChildren();
    const sheet = el("section", "r-sheet r-pulse hidden");
    const question = el("div", "r-sheet-q");
    const choices = el("div", "wf-decision-options");
    sheet.append(question, choices);
    const follow = el("div", "r-follow hidden");
    const ta = el("textarea");
    ta.placeholder = "Queued, then sent when the session is next idle at its prompt";
    const frow = el("div", "r-follow-row");
    const cancel = button("Cancel", "r-btn ghost", () => {
      followOpen = false;
      renderSession();
    });
    const send = button("Queue follow-up", "r-btn primary", () => sendFollowup(ta));
    frow.append(cancel, send);
    follow.append(ta, frow);
    const keys = el("div", "r-keys");
    dock.append(sheet, keys, follow);
    dock.classList.remove("hidden");
    parts = { head, ring, meta, sub, acts, start, reload, stash, kill, err, box, fit, scale, zoom, tapType, age, noteEl, dock, sheet, question, choices, follow, ta, keys };
  }

  /// The terminal, drawn by the desktop's xterm with the desktop's palette and
  /// font, then shrunk to the phone's width (or shown at the desktop's size).
  function paintTerminal(v) {
    if (!v || !v.ansi || !window.Terminal) return;
    const { cols, rows: rowsN } = termSize(v);
    if (!term) {
      // Before the Mac's palette arrives, the page's own colours — never
      // xterm's black, which would frame the screen in another colour.
      const css = (k) => getComputedStyle(document.documentElement).getPropertyValue(k).trim();
      const theme = (termLook && termLook.theme) || { background: css("--bg"), foreground: css("--fg"), cursor: css("--accent") };
      const t = new Terminal({
        cols,
        rows: rowsN,
        disableStdin: !typing(),
        cursorBlink: false,
        scrollback: 0,
        // The Mac's font first; a phone may not have it under that name.
        fontFamily: `${(termLook && termLook.fontFamily) || "SF Mono"}, Menlo, "SF Mono", ui-monospace, monospace`,
        fontSize: (termLook && termLook.fontSize) || 13,
        fontWeight: (termLook && termLook.fontWeight) || "normal",
        lineHeight: (termLook && termLook.lineHeight) || 1,
        letterSpacing: (termLook && termLook.letterSpacing) || 0,
        theme,
      });
      parts.scale.replaceChildren();
      t.open(parts.scale);
      // The phone's keyboard, straight into the session.
      t.onData(typeIntoSession);
      if (t.textarea) {
        t.textarea.addEventListener("focus", () => {
          termFocused = true;
          renderSession();
        });
        t.textarea.addEventListener("blur", () => {
          termFocused = false;
          renderSession();
        });
      }
      parts.box.style.background = theme.background || "";
      term = { t, cols, rows: rowsN, ansi: "" };
    }
    if (term.cols !== cols || term.rows !== rowsN) {
      term.t.resize(cols, rowsN);
      term.cols = cols;
      term.rows = rowsN;
      term.ansi = "";
    }
    if (term.ansi === v.ansi) return;
    term.ansi = v.ansi;
    const bin = atob(v.ansi);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const [cr, cc] = v.cursor || [0, 0];
    term.t.write("\x1b[0m\x1b[H\x1b[2J");
    term.t.write(bytes);
    term.t.write(`\x1b[${cr + 1};${cc + 1}H\x1b[?25${v.cursor_hidden ? "l" : "h"}`, fitTerminal);
  }

  function fitTerminal() {
    if (!term || !parts) return;
    const screenEl = parts.scale.querySelector(".xterm-screen");
    const w = screenEl ? screenEl.offsetWidth + 12 : 0;
    const k = actualSize ? 1 : fitScale(w, parts.box.clientWidth);
    parts.scale.style.transform = k < 1 ? `scale(${k})` : "";
    parts.box.classList.toggle("actual", actualSize);
    parts.fit.style.height = `${Math.ceil(parts.scale.offsetHeight * k)}px`;
  }

  /// Keep a tap on the dock from taking focus off the terminal: the phone
  /// keyboard stays up while you press Esc or an arrow.
  function keepFocus(b) {
    b.addEventListener("mousedown", (e) => e.preventDefault());
    b.addEventListener("pointerdown", (e) => {
      if (termFocused) e.preventDefault();
    });
    return b;
  }

  function renderSession() {
    if (view.kind !== "session" || !parts) return;
    renderChrome();
    const row = data && data.sessions.find((x) => x.id === view.id);
    parts.ring.className = `status-ring ${row ? statusClass(row) : ""}`;
    parts.sub.replaceChildren();
    if (row) {
      const st = statusInfo(row);
      parts.sub.append(
        el("span", "agent-badge", (AGENT_BADGES[row.agent] || AGENT_BADGES.claude).short),
        el("span", `status-label ${st.cls}`, `${st.icon} ${st.label}`)
      );
      if (row.git_branch) parts.sub.append(el("span", "branch", row.git_branch));
      if (row.project_path) parts.sub.append(el("span", "dim", String(row.project_path).split("/").pop()));
    }

    parts.err.textContent = sessionError;
    parts.err.classList.toggle("hidden", !sessionError);

    const may = !!(data && data.allow && data.allow.actions) && !!row && !row.wild_pid;
    parts.acts.classList.toggle("hidden", !may);
    parts.start.classList.toggle("hidden", !!(row && row.is_running));
    parts.reload.classList.toggle("hidden", !(row && row.is_running));
    parts.stash.classList.toggle("hidden", !(row && row.is_running));
    parts.kill.textContent = isArmed("kill") ? "Tap again to kill" : "✕ Kill";
    parts.kill.classList.toggle("armed", !!isArmed("kill"));
    parts.stash.textContent = isArmed("stash") ? "Tap again to stash" : "⏸ Stash";
    parts.stash.classList.toggle("armed", !!isArmed("stash"));

    if (screen && screen.view && screen.view.ansi) paintTerminal(screen.view);
    else if (!term) parts.scale.replaceChildren(el("p", "hint", screen ? screenTail(screen.lines).join("\n") || "Empty screen." : "Loading the screen…"));
    parts.age.textContent = screen ? `Live · updated ${wfAgo(screen.at)}` : "Connecting…";
    parts.zoom.textContent = actualSize ? "⤡" : "⤢";
    parts.zoom.title = actualSize ? "Fit width" : "Actual size";
    parts.box.classList.toggle("typing", termFocused);
    parts.tapType.classList.toggle("hidden", !(typing() && term && !termFocused));

    // The prompt on screen: its options as big buttons, in the dock.
    const choices = choiceButtons(screen && screen.prompt);
    parts.sheet.classList.toggle("hidden", !choices.length || !may);
    parts.question.replaceChildren(
      el("span", "r-sheet-tag", "ASKING"),
      el("span", null, (screen && screen.prompt && screen.prompt.question) || "Choose an option")
    );
    parts.choices.replaceChildren(
      ...choices.map((c) => {
        const id = `choice-${c.key}`;
        const text = c.label.replace(/^\d · /, "");
        const b = button("", `wf-decision-option${isArmed(id) ? " armed" : ""}`, () => press(typing() ? { ...c, confirm: false } : c, id));
        b.append(el("span", "wf-decision-key", c.key), el("span", "wf-decision-option-text", isArmed(id) ? `Tap again: ${text}` : text));
        return keepFocus(b);
      })
    );

    parts.keys.classList.toggle("hidden", !may);
    const followKey = button("✎ Follow-up", `r-key r-key-follow${followOpen ? " armed" : ""}`, () => {
      followOpen = !followOpen;
      renderSession();
      if (followOpen) parts.ta.focus();
    });
    parts.keys.replaceChildren(
      followKey,
      ...keyBar(typing()).map((k) => {
        const id = `key-${k.key}`;
        return keepFocus(button(isArmed(id) ? `Tap again: ${k.label}` : k.label, `r-key${isArmed(id) ? " armed" : ""}`, () => press(k, id)));
      })
    );
    parts.follow.classList.toggle("hidden", !followOpen || !may);
    parts.dock.classList.toggle("hidden", !may);
    measureDock();
  }

  function measureDock() {
    const dock = $("r-dock");
    const h = dock.classList.contains("hidden") ? 0 : dock.offsetHeight;
    document.documentElement.style.setProperty("--r-dock-h", `${h}px`);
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
    const r = await call(m, sessionPath("keys"), { key: b.key });
    sessionError = r.ok ? "" : actionError(r.status);
    renderSession();
  }

  // What the terminal was typed, sent in small batches: keystrokes a moment
  // apart go in one call, in order.
  let typed = [];
  let typedTimer = null;
  let sending = Promise.resolve();
  function typeIntoSession(text) {
    if (!text || !typing()) return;
    typed.push(text);
    if (typedTimer) return;
    typedTimer = setTimeout(() => {
      typedTimer = null;
      const batches = typedBatches(typed);
      typed = [];
      const m = current();
      if (!m || view.kind !== "session") return;
      const path = sessionPath("input");
      // Chained, so batches never overtake one another.
      sending = sending.then(async () => {
        for (const text of batches) {
          const r = await call(m, path, { text });
          if (!r.ok) {
            sessionError = actionError(r.status);
            renderSession();
            return;
          }
        }
      });
    }, 40);
  }

  /// Start, reload or kill the open session. Killing removes it from the
  /// list, so it takes a second tap and goes back.
  async function lifecycle(what) {
    if (what === "kill") {
      const step = tapButton({ confirm: true }, armed, "kill", Date.now());
      armed = step.armed;
      if (step.do === "arm") {
        buzz(10);
        renderSession();
        setTimeout(renderSession, ARM_MS + 50);
        return;
      }
    }
    const m = current();
    if (!m) return;
    flash(what === "start" ? "Starting…" : what === "reload" ? "Reloading on the newest binary…" : "Killing…");
    const r = await call(m, sessionPath(what), {}, 20000);
    if (!r.ok) {
      sessionError = actionError(r.status);
      renderSession();
      return;
    }
    if (what === "kill") {
      flash("Killed");
      back();
    } else {
      startScreen();
      flash(what === "start" ? "Started — it resumes its conversation" : "Reloaded on the newest binary");
      renderSession();
    }
    tick();
  }

  async function sendFollowup(ta) {
    const text = ta.value.trim();
    const m = current();
    if (!text || !m) return;
    const r = await call(m, sessionPath("followup"), { text });
    if (r.ok) {
      ta.value = "";
      followOpen = false;
      sessionError = "";
      buzz(15);
      flash(`Queued (${r.body.queued} waiting) — sent when the session is next idle`);
    } else {
      sessionError = actionError(r.status);
    }
    renderSession();
  }

  async function stashNow() {
    const step = tapButton({ confirm: true }, armed, "stash", Date.now());
    armed = step.armed;
    if (step.do === "arm") {
      buzz(10);
      renderSession();
      setTimeout(renderSession, ARM_MS + 50);
      return;
    }
    const m = current();
    if (!m) return;
    const r = await call(m, sessionPath("stash"), {});
    if (r.ok) {
      flash("Stashed — it stays resumable");
      back();
      tick();
    } else {
      sessionError = actionError(r.status);
      renderSession();
    }
  }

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

  function renderNew(host) {
    if (host._built) return;
    if (!data || data.url !== selected) {
      host.replaceChildren(loading());
      return;
    }
    shell(host, (root) => {
      const m = current();
      if (!(data.allow && data.allow.actions)) {
        const empty = el("div", "r-empty");
        empty.append(el("span", "r-empty-ico", "🔒"), document.createTextNode("Actions are off on that clash: turn on Settings → Remote → Allow actions."));
        root.append(empty);
        return;
      }
      const form = el("form", "r-form");
      const folders = knownFolders();
      const pick = el("select");
      for (const d of folders) {
        const o = el("option", null, d.replace(/^\/Users\/[^/]+/, "~"));
        o.value = d;
        pick.append(o);
      }
      const other = el("option", null, "Another folder…");
      other.value = "";
      pick.append(other);
      const path = el("input");
      path.type = "text";
      path.placeholder = "/Users/you/code/project";
      path.autocapitalize = "off";
      path.spellcheck = false;
      path.value = folders[0] || "";
      path.classList.toggle("hidden", folders.length > 0);
      pick.onchange = () => {
        path.value = pick.value;
        path.classList.toggle("hidden", !!pick.value);
        if (!pick.value) path.focus();
      };
      const name = el("input");
      name.type = "text";
      name.placeholder = "Name (optional)";
      let agent = "claude";
      const agents = el("div", "r-agents");
      const agentChips = [["claude", "Claude Code"], ["omp", "OMP"], ["hermes", "Hermes"]].map(([v, label]) => {
        const c = button(label, `r-chip${v === agent ? " on" : ""}`, () => {
          agent = v;
          buzz(4);
          for (const x of agentChips) x.classList.toggle("on", x.dataset.v === v);
        });
        c.dataset.v = v;
        return c;
      });
      agents.append(...agentChips);
      const err = el("p", "r-error hidden");
      const go_ = button("▶ Start session", "r-btn primary wide", null);
      go_.type = "submit";
      go_.style.marginTop = "14px";
      form.append(el("label", null, "FOLDER"), pick, path, el("label", null, "NAME"), name, el("label", null, "AGENT"), agents, err, go_);
      form.onsubmit = async (e) => {
        e.preventDefault();
        const cwd = (path.value || pick.value || "").trim();
        if (!cwd || !m) return;
        go_.disabled = true;
        go_.textContent = "Starting…";
        const r = await call(m, "/api/sessions", { cwd, name: name.value.trim(), agent }, 20000);
        go_.disabled = false;
        go_.textContent = "▶ Start session";
        if (!r.ok) {
          err.textContent = r.status === 400 ? "That folder can't be used — is it a folder on that machine?" : actionError(r.status);
          err.classList.remove("hidden");
          return;
        }
        buzz(15);
        await tick();
        tab = "sessions";
        open({ kind: "session", id: r.body.id });
      };
      root.append(form);
    });
  }

  // ── A workflow item: where it stands, and its decisions ────────────────

  function findItem(key) {
    return data && data.workflows.find((i) => `${i.project}/${i.slug}` === key);
  }

  let itemError = "";
  let itemKey = ""; // what the item view last drew, to skip repaints while typing

  function renderItem(host) {
    const item = findItem(view.key);
    if (!item) {
      host.replaceChildren(el("div", "r-empty", data ? "That workflow item is gone." : "Loading…"));
      return;
    }
    const typingHere = document.activeElement && document.activeElement.tagName === "TEXTAREA" && host.contains(document.activeElement);
    const key = JSON.stringify([item.meta, item.decisions, itemError]);
    if (typingHere || (key === itemKey && host.firstChild)) return;
    itemKey = key;
    host.replaceChildren();
    const root = el("div", "r-enter");
    host.append(root);
    const info = wfStatusInfo(item.meta.status);
    const head = el("div", "r-item-head");
    head.append(el("h2", null, item.meta.title || item.slug));
    const sub = el("div", "r-item-sub");
    sub.append(el("span", `wf-chip ${info.cls}`, info.label), el("span", "proj", item.project));
    if (item.meta.pr && item.meta.pr.url) sub.append(el("span", "pr-chip", `⇄ PR #${String(item.meta.pr.url).split("/").pop()}`));
    head.append(sub);
    const why = workflowReasons(item).map((r) => r.text);
    if (why.length) head.append(el("p", "hint", why.join(" · ")));
    root.append(head);
    if (itemError) root.append(el("p", "r-error", itemError));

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
      const empty = el("div", "r-empty");
      empty.append(el("span", "r-empty-ico", "❓"), document.createTextNode("No decisions — the agents haven't asked anything here."));
      list.append(empty);
      return;
    }
    const iteration = (item.meta && item.meta.iteration) || 0;
    for (const d of m.open) list.append(openCard(item, d, iteration));
    for (const d of m.settled.slice(0, 8)) {
      const card = el("section", `wf-decision settled${d.status === "dropped" ? " dropped" : ""}`);
      const h = el("div", "wf-decision-head");
      h.append(el("span", "wf-decision-id", d.id), el("span", "wf-decision-text", d.text));
      card.append(h, el("div", "wf-decision-meta", d.status === "dropped" ? "dropped" : `${d.answer} — ${d.state}`));
      list.append(card);
    }
  }

  function openCard(item, d, iteration) {
    const card = el("section", "wf-decision open");
    const h = el("div", "wf-decision-head");
    h.append(el("span", "wf-decision-id", d.id), el("span", "wf-decision-text", d.text));
    card.append(h);
    const age = decisionAge(d, iteration);
    if (age.text) card.append(el("div", `wf-decision-meta${age.stale ? " wf-decision-stale" : ""}`, age.text));
    const answer = (text, b) => decide(item, d.id, text, b);
    if (d.options.length) {
      const opts = el("div", "wf-decision-options");
      for (const o of d.options) {
        const b = button("", `wf-decision-option${o.recommended ? " recommended" : ""}`);
        b.append(el("span", "wf-decision-key", o.key), el("span", "wf-decision-option-text", o.text));
        if (o.recommended) b.append(el("span", "wf-chip wf-done", "recommended"));
        b.onclick = () => answer(o.label, b);
        opts.append(b);
      }
      card.append(opts);
    }
    if (d.recommendedText) {
      const rec = el("div", "wf-decision-rec");
      rec.append(el("span", "wf-chip wf-done", "recommended"), document.createTextNode(` ${d.recommendedText}`));
      card.append(rec);
    }
    const free = el("div", "wf-decision-free");
    const ta = el("textarea");
    ta.rows = 2;
    ta.placeholder = d.options.length ? "Or answer in your own words…" : "Your answer…";
    free.append(ta);
    const actions = el("div", "wf-inline-actions");
    const own = button("Answer", "r-btn sm primary", (e) => ta.value.trim() && answer(ta.value.trim(), e.currentTarget));
    const leave = button("Let the agent decide", "r-btn sm", (e) => answer(AGENT_DECIDES, e.currentTarget));
    actions.append(own, leave);
    card.append(free, actions);
    return card;
  }

  /// Answer a decision — the second tap sends, like every answer here.
  async function decide(item, id, answer, b) {
    const armId = `dec-${id}-${answer}`;
    const step = tapButton({ confirm: true }, armed, armId, Date.now());
    armed = step.armed;
    if (step.do === "arm") {
      buzz(10);
      b.classList.add("armed");
      setTimeout(() => b.classList.remove("armed"), ARM_MS);
      return;
    }
    const m = current();
    if (!m) return;
    const path = `/api/workflows/${encodeURIComponent(item.project)}/${encodeURIComponent(item.slug)}/decisions/${encodeURIComponent(id)}`;
    const r = await call(m, path, { answer });
    if (r.ok) {
      item.decisions = r.body;
      itemError = "";
      buzz(15);
      flash(`${id} answered`);
    } else {
      itemError = r.status === 404 ? "That workflow item is gone." : actionError(r.status);
    }
    itemKey = "";
    renderView(false);
  }

  // ── Pairing like a TV: the Mac shows a code, this device types it ──────

  function renderPairing(host) {
    shell(host, (root) => {
      const page = el("div", "r-pairing");
      const logo = document.querySelector("#sidebar-header .logo").cloneNode(true);
      const unlinked = current() && !pairedHere();
      page.append(
        logo,
        el("h2", null, unlinked ? "Pair this device again" : pairingAnother ? "Pair another machine" : "Pair with your Mac"),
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
        ["1", "On the Mac, open Settings → Remote → Pair a new device."],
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
            body: JSON.stringify({ code: digits, name: name.value.trim() }),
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
        selected = url;
        polls.delete(url);
        data = null;
        lookKey = "";
        buzz([15, 50, 30]);
        flash(`Paired with ${answer.host || url}`);
        pairingAnother = false;
        open({ kind: "inbox" });
        tick();
      }
      setTimeout(() => input.focus(), 300);
      paint();
    });
  }

  // ── Wiring ──────────────────────────────────────────────────────────

  const openDrawer = () => {
    renderDrawer();
    document.body.classList.add("drawer-open");
  };
  const closeDrawer = () => document.body.classList.remove("drawer-open");
  $("r-machine").onclick = openDrawer;
  $("r-close").onclick = closeDrawer;
  $("r-scrim").onclick = closeDrawer;
  $("r-back").onclick = () => {
    if (view.kind === "pairing") {
      pairingAnother = false;
      open({ kind: tab });
    } else back();
  };
  for (const b of document.querySelectorAll(".r-tab")) b.onclick = () => open({ kind: b.dataset.tab });

  // A swipe in from the left edge opens the machines; a swipe left closes them.
  let swipe = null;
  document.addEventListener(
    "touchstart",
    (e) => {
      const t = e.touches[0];
      swipe = { x: t.clientX, y: t.clientY, edge: t.clientX < 22, open: document.body.classList.contains("drawer-open") };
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
        if (view.kind === "session" || view.kind === "item") back();
        else openDrawer();
      } else if (swipe.open && dx < -60 && dy < 50) closeDrawer();
      swipe = null;
    },
    { passive: true }
  );

  // Pull to refresh on the lists: past the threshold, poll at once.
  const ptr = $("r-ptr");
  let pull = null;
  const viewEl = $("r-view");
  viewEl.addEventListener(
    "touchstart",
    (e) => {
      pull = viewEl.scrollTop <= 0 && view.kind !== "session" && view.kind !== "pairing" ? { y: e.touches[0].clientY, d: 0 } : null;
    },
    { passive: true }
  );
  viewEl.addEventListener(
    "touchmove",
    (e) => {
      if (!pull) return;
      pull.d = Math.max(0, e.touches[0].clientY - pull.y);
      const k = Math.min(1, pull.d / 80);
      ptr.style.opacity = String(k);
      ptr.style.transform = `translateY(${-40 + k * 48}px) rotate(${k * 270}deg)`;
    },
    { passive: true }
  );
  viewEl.addEventListener("touchend", async () => {
    if (!pull) return;
    const go_ = pull.d > 80;
    pull = null;
    ptr.style.opacity = "";
    ptr.style.transform = "";
    if (!go_) return;
    buzz(10);
    ptr.classList.add("spin");
    await tick();
    ptr.classList.remove("spin");
  });

  // The phone keyboard: the dock rides on top of it, the tab bar steps aside.
  function trackKeyboard() {
    const vv = window.visualViewport;
    if (!vv) return;
    const kb = Math.max(0, Math.round(window.innerHeight - vv.height - vv.offsetTop));
    document.documentElement.style.setProperty("--r-kb", `${kb > 80 ? kb : 0}px`);
    document.body.classList.toggle("r-keyboard", kb > 80);
    measureDock();
  }
  if (window.visualViewport) {
    window.visualViewport.addEventListener("resize", trackKeyboard);
    window.visualViewport.addEventListener("scroll", trackKeyboard);
  }
  window.addEventListener("resize", () => {
    fitTerminal();
    measureDock();
  });

  render();
  tick();
  setInterval(tick, REMOTE_POLL_MS);
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState !== "visible") return;
    tick();
    if (view.kind === "session") startScreen();
  });
})();
