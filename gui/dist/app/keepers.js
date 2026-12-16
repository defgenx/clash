// ── Keepers ─────────────────────────────────────────────────────────
//
// Sessions with a standing charter, woken by a schedule, by one of clash's
// signals or by you (docs/keepers.md). The backend runs them; this is the
// view: one card per keeper (model: keepers.js), the [keepers] settings, the
// editor, and calls you make yourself.

// The data both the sidebar section and the keeper tabs read: one load,
// cached on state, refreshed on `keepers-changed` and from the session
// refresh — every 2 s while a keeper works (its runs are read from its
// transcript, so that is how fast its steps appear), else every 15 s.
let keepersLoading = null;
let keepersLoadedAt = 0;
function loadKeepers() {
  if (keepersLoading) return keepersLoading;
  keepersLoading = (async () => {
    try {
      const [views, settings, proposals] = await Promise.all([
        invoke("list_keepers"),
        invoke("get_keeper_settings"),
        invoke("list_proposals").catch(() => state.proposals || []),
      ]);
      state.keeperViews = views;
      state.keeperSettings = settings;
      state.proposals = proposals;
    } catch (e) {
      console.error("list_keepers failed:", e);
      if (!state.keeperViews) state.keeperViews = [];
    }
    keepersLoadedAt = Date.now();
  })().finally(() => {
    keepersLoading = null;
  });
  return keepersLoading;
}

/// Repaint everything that shows keepers from the cache.
function paintKeepers() {
  renderKeepersList();
  renderTeamsSidebar();
  syncInbox();
  syncSidebarRail();
  syncKeeperSettingsUi();
  for (const [id, e] of state.open) {
    if (id === "view:keepers") renderKeepersView(e.el);
    else if (id.startsWith("view:keeper:")) renderKeeperTab(e.el, id.slice("view:keeper:".length));
  }
}

/// Reload, then repaint — the reaction to anything that changed a keeper.
async function syncKeepersView() {
  await loadKeepers();
  paintKeepers();
}

/// From the session refresh: repaint from the cache (states follow the
/// session rows), reloading when the cache is stale.
function keepersTick() {
  if (Date.now() - keepersLoadedAt > (keepersWorking() ? KEEPER_LIVE_MS : 15000)) syncKeepersView();
  else paintKeepers();
}

const KEEPER_LIVE_MS = 2000;

/// Whether a keeper is working now (its session, or its latest run).
function keepersWorking() {
  const settings = state.keeperSettings || {};
  return (state.keeperViews || []).some(
    (v) =>
      keeperCard(v, state.sessions, settings, Date.now()).state.id === "working" ||
      // A session it started is still at work: its results are moving.
      (v.outcomes || []).some((o) => o.working > 0)
  );
}

function keepersNeedingYou() {
  return keepersNeedingYouCount(state.keeperViews, state.sessions);
}

async function toggleKeepers() {
  state.keepersOpen = !state.keepersOpen;
  saveWorkspaces();
  $("keepers-caret").textContent = state.keepersOpen ? "▾" : "▸";
  $("keepers-list").classList.toggle("hidden", !state.keepersOpen);
  applySectionHeight("keepers-section", "keepers-resizer", state.keepersOpen, "keepersHeight");
  if (state.keepersOpen) {
    if (!state.keeperViews) await loadKeepers();
    renderKeepersList();
  }
}

/// The sidebar's KEEPERS section: one row per keeper, its state as an orb.
function renderKeepersList() {
  const out = $("keepers-list");
  const views = state.keeperViews || [];
  const settings = state.keeperSettings || {};
  const now = Date.now();
  // Whose move first, like the sessions above (a stable sort keeps their order).
  const rank = { you: 0, them: 1, rest: 2 };
  const lines = views.map((v) => keeperSidebarLine(v, state.sessions, settings, now)).sort((a, b) => rank[a.move] - rank[b.move]);
  const need = lines.filter((l) => l.state.id === "blocked").length;
  const badge = $("keepers-badge");
  badge.textContent = need ? String(need) : views.length ? String(views.length) : "";
  badge.classList.toggle("hidden", !views.length);
  badge.classList.toggle("hot", need > 0);
  badge.title = need ? `${need} keeper${need === 1 ? "" : "s"} waiting for you` : `${views.length} keeper${views.length === 1 ? "" : "s"}`;
  if (!state.keepersOpen) return;
  const sig = JSON.stringify([lines, settings.enabled, state.activeTab, proposalsOf("keeper"), Math.floor(now / 60000)]);
  if (out._sig === sig) return;
  out._sig = sig;
  out.innerHTML = "";
  appendProposalRows(out, "keeper");
  if (state.keeperViews && !views.length) {
    const empty = document.createElement("div");
    empty.className = "keepers-side-empty";
    empty.innerHTML =
      "<p>A keeper is a session with a job. clash wakes it on a schedule, when something happens, or when you or another session calls it.</p>";
    const b = document.createElement("button");
    b.className = "primary";
    b.textContent = "＋ New keeper…";
    b.onclick = () => newKeeperFlow();
    empty.appendChild(b);
    out.appendChild(empty);
    return;
  }
  if (!settings.enabled && views.length) {
    const off = document.createElement("div");
    off.className = "keepers-side-off hint";
    off.textContent = "Keepers are off — nothing is woken.";
    off.title = "Turn them on in Settings › Keepers";
    off.onclick = () => openSettings("keepers.enabled");
    out.appendChild(off);
  }
  for (const l of lines) {
    const row = document.createElement("div");
    row.className = `keeper-side-row move-${l.move}` + (state.activeTab === `view:keeper:${l.id}` ? " active" : "");
    if (l.move === "you") row.style.setProperty("--heat", String(heatOf(l.since, now)));
    row.title = `${l.name} — ${l.state.label}${l.about ? `\n${l.about}` : ""}`;
    const orb = document.createElement("span");
    orb.className = `keeper-orb ${l.orb}`;
    row.appendChild(orb);
    const text = document.createElement("span");
    text.className = "keeper-side-text";
    const name = document.createElement("span");
    name.className = "keeper-side-name";
    name.textContent = l.name;
    const sub = document.createElement("span");
    sub.className = "keeper-side-sub" + (l.state.id === "working" ? " live" : l.state.id === "failed" ? " failed" : "");
    // The badge beside the name counts what needs you.
    sub.textContent = l.needs ? withoutNeeds(l.sub) : l.sub;
    sub.title = l.sub;
    text.append(name, sub);
    row.appendChild(text);
    if (l.needs) {
      const n = document.createElement("span");
      n.className = "keeper-side-needs";
      n.textContent = String(l.needs);
      n.title = `${l.needs} result${l.needs === 1 ? "" : "s"} of its runs need${l.needs === 1 ? "s" : ""} you — click to see`;
      row.appendChild(n);
    }
    const badge = agentBadge(l.agent);
    const agent = document.createElement("span");
    agent.className = "agent-badge";
    agent.textContent = badge.short;
    agent.title = badge.title;
    row.appendChild(agent);
    row.onclick = () => openKeeperTab(l.id, l.needs ? { filter: "needs" } : {});
    row.oncontextmenu = (e) => {
      e.preventDefault();
      keeperMenu(e, l.id);
    };
    out.appendChild(row);
    const started = keeperStartedRows(state.sessions, l.id);
    const startedFor = keeperStartedFor(views.find((v) => v.keeper.id === l.id));
    for (const st of started.slice(0, 4)) {
      const child = document.createElement("div");
      child.className = "keeper-side-child" + (state.activeTab === st.id ? " active" : "");
      const why = startedFor[st.id];
      child.title = `Started by ${l.name}${why ? ` — ${why.did} ${why.ref || why.title}${why.sessionLine ? `\n${why.sessionLine}` : ""}` : ""}\nClick to open`;
      const ring = document.createElement("span");
      ring.className = "status-ring " + statusClass(st);
      const name = document.createElement("span");
      name.className = "keeper-side-sub";
      name.textContent = st.name || st.id.slice(0, 8);
      child.append(ring, name);
      child.onclick = () => openSession(st.id);
      out.appendChild(child);
    }
    if (started.length > 4) {
      const more = document.createElement("div");
      more.className = "keeper-side-child more hint";
      more.textContent = `+${started.length - 4} more on its page`;
      more.onclick = () => openKeeperTab(l.id);
      out.appendChild(more);
    }
  }
}

function keeperViewById(id) {
  return (state.keeperViews || []).find((v) => v.keeper.id === id) || null;
}

/// Pause a keeper fully, hold its calls or resume it — `p` is one of
/// `keeperPauseActions`.
/// The usage limit a keeper's run stopped on, while it holds; null otherwise.
function keeperLimit(card) {
  return card.rowId ? usageLimit(state.sessions.find((s) => s.id === card.rowId)) : null;
}

/// Move a keeper stopped by its provider's usage limit to another installed
/// agent; the call it was on is delivered again there (`switch_agent`).
async function continueKeeperFlow(card, view) {
  const from = view.keeper.agent || baseAgent();
  const options = (await keeperHarnessOptions()).filter((o) => o.agent !== from);
  if (!options.some((o) => o.installed)) {
    const others = options.map((o) => o.label).join(" or ");
    uiAlert(`No other agent CLI is installed — install ${others || "another one"}, or set its binary in Settings → Connections.`);
    return;
  }
  const first = options.find((o) => o.installed);
  const agent = await uiChoice({
    message: `Continue ${card.name} on which agent?`,
    detail: "Its session stops; the call it was on is delivered again to a new session on this agent, on its default model. Its charter and notebook carry over.",
    choices: options.map((o) => ({
      label: o.installed ? o.label : `${o.label} (not installed)`,
      value: o.agent,
      primary: o === first,
      disabled: !o.installed,
    })),
  });
  if (!agent) return;
  try {
    await invoke("continue_keeper_elsewhere", { id: card.id, agent });
    flashToast(`${card.name} goes on with ${options.find((o) => o.agent === agent).label}`);
  } catch (e) {
    uiAlert(`${e}`);
  }
  await refreshSessions();
  return syncKeepersView();
}

function setKeeperPause(id, p) {
  return invoke("set_keeper_pause", { id, mode: p.mode }).then(
    () => {
      flashToast(p.done);
      return syncKeepersView();
    },
    (e) => uiAlert(`${e}`)
  );
}

function keeperMenu(e, id) {
  const view = keeperViewById(id);
  if (!view) return;
  const card = keeperCard(view, state.sessions, state.keeperSettings || {}, Date.now());
  const sid = card.rowId || view.keeper.sessionId;
  showContextMenu(e.clientX, e.clientY, [
    { label: "Open", action: () => openKeeperTab(id) },
    { label: "Call…", action: () => callKeeperFlow(card) },
    ...(sid ? [{ label: "Open its session", action: () => openSession(sid) }] : []),
    ...keeperPauseActions(view.keeper).map((p) => ({ label: p.label, action: () => setKeeperPause(id, p) })),
    ...(keeperClearPlan(view, keeperRow(state.sessions, id)).choices.length ? [{ label: "Clear what is waiting…", action: () => clearKeeperFlow(id) }] : []),
    { label: "Edit…", action: () => editKeeperFlow(view) },
    null,
    { label: "Remove…", danger: true, action: () => removeKeeperFlow(card, view) },
  ]);
}

/// A keeper's own tab.
/// `filter: "needs"` opens (or turns) its calls feed to the results that
/// need you.
function openKeeperTab(id, { filter, tab } = {}) {
  if (tab) state.keeperTab = tab;
  const view = keeperViewById(id);
  const name = view ? view.keeper.name : id;
  openViewTab(`view:keeper:${id}`, `◉ ${name}`, (el) => {
    el._keeperSig = null;
    renderKeeperTab(el, id);
  });
  const open = state.open.get(`view:keeper:${id}`);
  if (filter && open && view) {
    open.el._feedFilter = filter;
    open.el._feedPage = 0;
    keeperShowActivity(open.el, id);
    paintKeeperFeed(open.el, view);
    if (open.el._feedBox) open.el._feedBox.scrollIntoView({ block: "nearest" });
  }
  renderKeepersList();
}

function openKeepersTab() {
  openViewTab("view:keepers", "◉ Keepers", (el) => {
    el._keeperSig = null;
    if (!state.keeperViews) loadKeepers().then(() => renderKeepersView(el));
    else renderKeepersView(el);
  });
}

/// True while a field inside `el` has focus, or, for a repaint nobody asked
/// for (the deliberate ones clear `_keeperSig` first), while a charter or
/// notebook edit is open there: a repaint would eat the edit.
function keeperEditing(el) {
  const f = document.activeElement;
  if (f && el.contains(f) && /^(INPUT|TEXTAREA|SELECT)$/.test(f.tagName)) return true;
  return el._keeperSig != null && !!el.querySelector("textarea.keeper-doc-edit");
}

function keeperEl(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

/// A labelled preset select; `fmt` turns a value into its label.
function keeperPresetSelect(values, current, fmt, onChange) {
  const sel = document.createElement("select");
  const all = values.includes(current) ? values : [...values, current].sort((a, b) => a - b);
  for (const v of all) sel.add(new Option(fmt(v), String(v), false, v === current));
  sel.onchange = () => onChange(Number(sel.value));
  return sel;
}

/// The keeper editor's "start them as" pick: one session per job, or a team
/// preset. Null while teams are off (a saved pick stays on the keeper).
function keeperStartTeamSelect(form) {
  if (!teamsOn()) return null;
  const sel = document.createElement("select");
  sel.title = "A team costs a session per role";
  const fill = () => {
    const ids = (state.teamPresets || []).map((p) => p.id);
    sel.innerHTML = "";
    sel.add(new Option("one session per job", "", false, !form.startTeam));
    sel.add(new Option("alone or as a team, the keeper decides", AUTO_TEAM, false, form.startTeam === AUTO_TEAM));
    for (const id of ids) sel.add(new Option(`as the ${id} team`, id, false, id === form.startTeam));
    if (form.startTeam && form.startTeam !== AUTO_TEAM && !ids.includes(form.startTeam)) {
      sel.add(new Option(`as the ${form.startTeam} team (deleted)`, form.startTeam, false, true));
    }
  };
  fill();
  if (!state.teamPresets) loadTeams().then(fill);
  sel.disabled = !form.mayStart;
  sel.onchange = () => (form.startTeam = sel.value);
  return sel;
}

/// ⊞ All keepers: the switch, the shared limits, the figures, and a tile per
/// keeper — the ones that need you first.
function renderKeepersView(el) {
  const views = state.keeperViews;
  const settings = state.keeperSettings;
  if (!views || !settings) {
    el.innerHTML = loaderMarkup("Reading your keepers…", { rows: 3 });
    return;
  }
  const now = Date.now();
  const { tiles, stats, sections, balance } = keepersOverview(views, state.sessions, settings, now);
  const sig = JSON.stringify([views, settings, tiles.map((t) => t.card.state.id), Math.floor(now / 60000)]);
  if (el._keeperSig === sig || keeperEditing(el)) return;
  el._keeperSig = sig;
  const scroll = el.scrollTop;
  el.classList.add("keepers-view");
  el.innerHTML = "";

  const head = keeperEl("div", "ins-head");
  const top = keeperEl("div", "ins-head-top");
  top.appendChild(keeperEl("h2", "", "Keepers"));
  top.appendChild(keeperEl("span", `keeper-pill ${settings.enabled ? "on" : "off"}`, settings.enabled ? "On" : "Off"));
  top.appendChild(
    keeperEl(
      "span",
      "keepers-head-facts",
      settings.enabled
        ? `${settings.dailyCalls ? `${settings.dailyCalls} calls a day each` : "no daily call limit"} · ${keeperSleepWords(settings)}`
        : "Nothing is woken or delivered."
    )
  );
  top.appendChild(keeperEl("span", "spacer"));
  const prefs = keeperEl("button", "act-btn", settings.enabled ? "Settings…" : "Turn on…");
  prefs.type = "button";
  prefs.title = "On or off, calls a day and when an idle keeper sleeps";
  prefs.onclick = () => openSettings("keepers.enabled");
  top.appendChild(prefs);
  const add = keeperEl("button", "primary", "＋ New keeper…");
  add.onclick = () => newKeeperFlow();
  top.appendChild(add);
  head.appendChild(top);
  el.appendChild(head);

  if (!views.length) {
    el.appendChild(keepersHowItWorks(settings));
    const empty = keeperEl("div", "keepers-empty");
    empty.innerHTML =
      "<p>A keeper is a session with a job: a charter that says what it is for, and a notebook it keeps between calls. " +
      "clash wakes it, hands it the reason, and stashes it again once it is idle, so a sleeping keeper costs nothing.</p>";
    el.appendChild(empty);
    el.scrollTop = scroll;
    return;
  }
  // Whose move first, then the facts the balance does not say.
  const figures = keeperEl("div", "keeper-balance");
  figures.appendChild(balanceBar(balance, "working"));
  const facts = keeperEl("div", "keeper-balance-facts");
  for (const st of stats.filter((x) => x.id !== "working" && x.id !== "needs")) {
    const f = keeperEl("span", "keeper-balance-fact");
    f.append(keeperEl("b", "", st.value), keeperEl("span", "", st.label));
    facts.appendChild(f);
  }
  figures.appendChild(facts);
  el.appendChild(figures);
  // The court: one column per move, each as wide as its tiles need.
  const court = keeperEl("div", "keeper-court");
  for (const sec of sections) {
    const col = keeperEl("section", `keeper-court-side move-${sec.move}`);
    col.style.setProperty("--tiles", String(sec.tiles.length));
    col.appendChild(keeperEl("div", `section-label move-${sec.move} keeper-move-label`, sec.label));
    const grid = keeperEl("div", "keeper-grid");
    for (const { v, card, move } of sec.tiles) grid.appendChild(keeperTile(v, card, settings, now, move));
    col.appendChild(grid);
    court.appendChild(col);
  }
  el.appendChild(court);
  const recent = keepersRecent(views, state.sessions, now);
  if (recent.length) {
    const box = keeperEl("section", "keeper-recent");
    const h = keeperEl("div", "keeper-recent-head");
    h.append(keeperEl("h3", "", "Recent calls"), keeperEl("span", "teams-section-count", "all keepers"));
    box.appendChild(h);
    for (const r of recent) {
      const row = keeperEl("button", `keeper-recent-row ${r.state}`);
      row.type = "button";
      row.title = r.title;
      row.onclick = () => openKeeperTab(r.keeper);
      row.appendChild(keeperEl("span", "keeper-recent-glyph", r.glyph));
      const text = keeperEl("span", "keeper-recent-text");
      const first = keeperEl("span", "keeper-recent-line");
      first.append(keeperEl("b", "", r.name), keeperEl("span", "", ` · ${r.text}`));
      text.appendChild(first);
      if (r.line) text.appendChild(keeperEl("span", "keeper-recent-out", r.line));
      row.append(text, keeperEl("span", "keeper-recent-when", r.when));
      box.appendChild(row);
    }
    el.appendChild(box);
  }
  el.scrollTop = scroll;
}

/// The three steps every keeper goes through, with where each is set.
function keepersHowItWorks(settings) {
  const box = keeperEl("div", "keeper-how");
  const step = (glyph, title, text) => {
    const s = keeperEl("div", "keeper-how-step");
    s.appendChild(keeperEl("span", "keeper-how-glyph", glyph));
    const t = keeperEl("div", "keeper-how-text");
    t.appendChild(keeperEl("b", "", title));
    t.appendChild(keeperEl("span", "", text));
    s.appendChild(t);
    return s;
  };
  box.appendChild(step("◎", "Something wakes it", "A time, an interval, something clash sees, a session event, another session asking, or a GitHub, tracker, Slack or webhook request."));
  box.appendChild(keeperEl("span", "keeper-how-arrow", "→"));
  box.appendChild(step("◉", "It works as a session", "With its charter, its notebook and the autonomy you chose. It approves no workflow step; it posts PR reviews only when you let it."));
  box.appendChild(keeperEl("span", "keeper-how-arrow", "→"));
  const slack =
    settings.slackBy === "webhook"
      ? "Slack replies go through clash's webhook."
      : "On Slack it uses its own tools (a Slack MCP, the browser).";
  box.appendChild(step("↩", "Its work goes somewhere", `A reply where it was asked, notes in its notebook, suggested work as draft items. ${slack}`));
  return box;
}

function keeperTile(view, card, settings, now, move) {
  const tile = keeperEl("div", `keeper-tile move-${move}`);
  if (move === "you") tile.style.setProperty("--heat", String(heatOf(keeperWaitSince(card, state.sessions), now)));
  tile.tabIndex = 0;
  tile.onclick = () => openKeeperTab(card.id);
  tile.onkeydown = (e) => {
    if (e.key === "Enter") openKeeperTab(card.id);
  };
  const top = keeperEl("div", "keeper-tile-top");
  top.appendChild(keeperEl("span", `keeper-orb big ${keeperOrb(card.state)}`));
  const name = keeperEl("div", "keeper-tile-name");
  name.appendChild(keeperEl("span", "keeper-name", card.name));
  name.appendChild(keeperEl("span", "keeper-tile-state", card.state.label));
  top.appendChild(name);
  const badge = agentBadge(card.agent);
  const agent = keeperEl("span", "agent-badge", badge.short);
  agent.title = badge.title;
  top.appendChild(agent);
  tile.appendChild(top);
  if (card.about) {
    const about = keeperEl("div", "keeper-tile-about", card.about);
    about.title = card.about;
    tile.appendChild(about);
  }
  if (card.run) {
    const r = card.run;
    const doing = keeperEl("div", `keeper-tile-run ${r.status}`);
    doing.appendChild(keeperEl("span", "keeper-tile-run-glyph", r.glyph));
    // A run with results reads as what it achieved; the chip below counts what needs you.
    const txt = keeperEl(
      "span",
      "keeper-tile-run-text",
      r.status === "working" ? r.line : r.results.length ? withoutNeeds(r.line) : `${r.label} ${r.when.split(" · ")[0]} — ${r.line}`
    );
    txt.title = r.status === "working" ? `${r.line} (${r.when})` : `${r.label} ${r.when}\n${r.line}`;
    doing.appendChild(txt);
    tile.appendChild(doing);
  }
  const wakes = keeperTileWakes(card);
  if (wakes.chips.length) {
    const row = keeperEl("div", "keeper-tile-wakes");
    for (const w of wakes.chips) {
      const chip = keeperEl("span", "keeper-tile-wake");
      chip.append(keeperEl("span", "keeper-tile-wake-glyph", w.glyph), keeperEl("span", "", w.text));
      chip.title = w.text;
      row.appendChild(chip);
    }
    if (wakes.more) row.appendChild(keeperEl("span", "keeper-tile-wake more", `+${wakes.more}`));
    tile.appendChild(row);
  }
  const level = KEEPER_AUTONOMY.find((a) => a.id === autonomyOf(view.keeper));
  const facts = keeperEl("div", "keeper-tile-facts");
  const nw = nextWake(view, now);
  facts.appendChild(keeperEl("span", "", nw ? `next ${nw}` : `${card.wakes.filter((w) => w.enabled).length ? "waits for a signal" : "only when called"}`));
  facts.appendChild(keeperEl("span", "keeper-pill", level.label));
  tile.appendChild(facts);
  tile.appendChild(keeperMeter(usage(view, settings)));
  const acts = keeperEl("div", "keeper-tile-acts");
  const call = keeperEl("button", "", "Call…");
  call.title = "Ask it something now — delivered at its next prompt, waking it if it sleeps";
  call.onclick = (e) => {
    e.stopPropagation();
    callKeeperFlow(card);
  };
  acts.appendChild(call);
  if (card.pending) acts.appendChild(keeperEl("span", "keeper-pending", `${card.pending} waiting`));
  if (card.needs.length) {
    const n = card.needs.length;
    const b = keeperEl("button", "keeper-needs-btn", `${n} need${n === 1 ? "s" : ""} you`);
    b.type = "button";
    b.title = card.needs.map((r) => `${r.did} ${r.ref || r.title} — ${r.sessionLine || r.summary || r.badge}`).join("\n");
    b.onclick = (e) => {
      e.stopPropagation();
      openKeeperTab(card.id, { filter: "needs" });
    };
    acts.appendChild(b);
  }
  tile.appendChild(acts);
  return tile;
}

/// Calls today against the daily limit.
function keeperMeter(u) {
  const m = keeperEl("div", "keeper-meter" + (u.full ? " full" : ""));
  m.title = u.limit ? `${u.used} of ${u.limit} calls today${u.full ? " — further calls are skipped until tomorrow" : ""}` : `${u.used} calls today`;
  const bar = keeperEl("div", "keeper-meter-bar");
  const fill = keeperEl("div", "keeper-meter-fill");
  fill.style.width = `${Math.round(u.frac * 100)}%`;
  bar.appendChild(fill);
  m.appendChild(bar);
  m.appendChild(keeperEl("span", "keeper-meter-text", u.limit ? `${u.used}/${u.limit} today` : `${u.used} today`));
  return m;
}

async function setKeeperSettings(patch) {
  try {
    await invoke("set_keeper_settings", { patch });
  } catch (e) {
    uiAlert(`Keepers: ${e}`);
  }
  syncKeepersView();
}

/// Settings › Keepers, from the cache paintKeepers repaints from.
function syncKeeperSettingsUi() {
  const s = state.keeperSettings;
  if (!s) return;
  $("set-keepers-enabled").checked = !!s.enabled;
  $("set-keepers-workspace").checked = !!s.workspace;
  $("set-keepers-webhooks").checked = !!s.webhooks;
  $("set-keepers-done").checked = !!s.stashWhenDone;
  const fill = (sel, values, current, fmt) => {
    const all = values.includes(current) ? values : [...values, current].sort((a, b) => a - b);
    const sig = all.join(",");
    if (sel.dataset.values !== sig) {
      sel.replaceChildren(...all.map((v) => new Option(fmt(v), String(v))));
      sel.dataset.values = sig;
    }
    sel.value = String(current);
  };
  fill($("set-keepers-daily"), SHARED_DAILY_LIMITS, s.dailyCalls, (n) => (n ? `${n} calls` : "No limit"));
  fill($("set-keepers-sleep"), SLEEP_PRESETS, s.sleepAfter, (m) => (m ? `${m} min` : "Never"));
  fill($("set-keepers-keep"), KEEP_PRESETS.filter(Boolean), s.keepCalls, (n) => `${n} calls`);
  fill($("set-keepers-page"), PAGE_PRESETS, s.pageSize, (n) => `${n} rows`);
  for (const id of ["set-keepers-daily", "set-keepers-sleep", "set-keepers-keep", "set-keepers-page"]) $(id).closest(".setting-row").classList.toggle("setting-inactive", !s.enabled);
  const n = (state.keeperViews || []).length;
  $("set-keepers-count").textContent = n ? `${n} keeper${n === 1 ? "" : "s"}, their state and their calls today.` : "None yet: the keepers page creates one from a template.";
  // The idle delay only counts while keepers are not stashed when done.
  $("set-keepers-sleep").closest(".setting-row").classList.toggle("setting-inactive", !s.enabled || (!!s.stashWhenDone && s.sleepAfter > 0));
  if (settingsOpen()) syncSettingsNavState();
}
$("set-keepers-done").addEventListener("change", () => setKeeperSettings({ stashWhenDone: $("set-keepers-done").checked }));
$("set-keepers-enabled").addEventListener("change", () => setKeeperSettings({ enabled: $("set-keepers-enabled").checked }));
$("set-keepers-workspace").addEventListener("change", () => setKeeperSettings({ workspace: $("set-keepers-workspace").checked }));
$("set-keepers-webhooks").addEventListener("change", () => setKeeperSettings({ webhooks: $("set-keepers-webhooks").checked }));
$("set-keepers-daily").addEventListener("change", () => setKeeperSettings({ dailyCalls: Number($("set-keepers-daily").value) }));
$("set-keepers-sleep").addEventListener("change", () => setKeeperSettings({ sleepAfter: Number($("set-keepers-sleep").value) }));
$("set-keepers-keep").addEventListener("change", () => setKeeperSettings({ keepCalls: Number($("set-keepers-keep").value) }));
$("set-keepers-page").addEventListener("change", () => setKeeperSettings({ pageSize: Number($("set-keepers-page").value) }));
// Built-in actions that belong to no one item live in Settings → Tools.
$("set-skills-open").onclick = () => {
  closeSettings();
  openSkillsTab();
};
$("set-worktrees-clean").onclick = () => {
  closeSettings();
  wfCleanWorktrees();
};
$("set-resources-open").onclick = () => {
  closeSettings();
  openResources("memory");
};
$("set-space-open").onclick = () => {
  closeSettings();
  openResources("disk");
};
$("set-keepers-open").onclick = () => {
  closeSettings();
  openKeepersTab();
};

/// Save a keeper changed in place (a toggled wake, a new output), keeping
/// everything else as it is.
async function saveKeeperPatch(view, patch, done) {
  try {
    const saved = await invoke("save_keeper", { keeper: { ...view.keeper, ...patch } });
    if (done) flashToast(done.replace("{name}", saved.name));
  } catch (e) {
    uiAlert(`Could not save ${view.keeper.name}: ${e}`);
  }
  syncKeepersView();
}

/// One keeper's tab: who it is, what wakes it, where its work goes, what
/// it did, and what it keeps.
function renderKeeperTab(el, id) {
  const view = keeperViewById(id);
  const settings = state.keeperSettings;
  if (!state.keeperViews || !settings) {
    el.innerHTML = loaderMarkup("Reading this keeper…");
    return;
  }
  if (!view) {
    el.replaceChildren();
    el.classList.add("keeper-page");
    el.appendChild(keeperEl("p", "hint", "This keeper no longer exists."));
    return;
  }
  const now = Date.now();
  const card = keeperCard(view, state.sessions, settings, now);
  const proposals = keeperProposals(state.workflows, id);
  // Runs are left out: the run panel repaints itself (paintKeeperRun), so a
  // working keeper's steps never rebuild the charter and notebook.
  // The same for the calls feed and the started sessions (paintKeeperFeed).
  const outcomes = (view.runs || []).map((r) => [r.callId, keeperRunStatus(r, keeperRow(state.sessions, id))]);
  const sig = JSON.stringify([
    { ...view, runs: outcomes, outcomes: null, calls: null, started: (view.started || []).length },
    settings,
    card.state,
    card.rowId,
    !!keeperLimit(card),
    proposals.map((p) => [p.slug, p.meta.status]),
    keeperPageTab(),
    Math.floor(now / 60000),
  ]);
  if (el._keeperSig === sig || keeperEditing(el)) {
    paintKeeperHeadline(el, card);
    paintKeeperRun(el, keeperPageView(el, view));
    paintKeeperFeed(el, view);
    return;
  }
  el._keeperSig = sig;
  const scroll = el.scrollTop;
  el.classList.add("keeper-page");
  el.replaceChildren();
  const hero = keeperHero(view, card, settings);
  el._nowBox = hero._now;
  el._askBox = hero._ask;
  el._moveBox = hero._move;
  el._heroEl = hero;
  el.appendChild(hero);
  paintKeeperHeadline(el, card);
  const tab = keeperPageTab();
  el.appendChild(
    keeperPageTabs(tab, (id) => {
      state.keeperTab = id;
      el._keeperSig = null;
      renderKeeperTab(el, view.keeper.id);
    })
  );
  // Only the open tab is built; the painters skip a box that is not there.
  el._runBox = el._feedBox = el._startedBox = null;
  if (tab === "setup") {
    el.appendChild(keeperWiringEl(view, card, settings, proposals));
    if (card.hasWebhook && settings.webhooks) el.appendChild(keeperHookRow(card, settings));
    if ((view.keeper.accepts || []).length) el.appendChild(keeperCliRow(card));
    // Side by side on a wide page (style.css, `keeperpage` queries).
    const more = keeperEl("div", "keeper-setup-more");
    more.append(keeperTimelineEl(view, now), keeperProposalsEl(view, proposals));
    el.appendChild(more);
  } else if (tab === "files") {
    el.appendChild(keeperFilesEl(card, view));
  } else {
    // The run beside its calls on a wide page, above them otherwise.
    const activity = keeperEl("div", "keeper-activity");
    el._runBox = keeperEl("section", "keeper-run");
    activity.appendChild(el._runBox);
    paintKeeperRun(el, keeperPageView(el, view));
    const cols = keeperEl("div", "keeper-cols");
    el._feedBox = keeperEl("div", "keeper-feed");
    el._startedBox = keeperEl("div", "keeper-feed");
    cols.append(el._feedBox, el._startedBox);
    paintKeeperFeed(el, view);
    activity.appendChild(cols);
    el.appendChild(activity);
  }
  el.scrollTop = scroll;
}

/// A keeper page's tabs: what it did, how it is set up, what it wrote.
const KEEPER_PAGE_TABS = [
  { id: "activity", label: "Activity", title: "What it is doing, its calls and what each one did, the sessions it started" },
  { id: "setup", label: "Setup", title: "What wakes it, where its work goes, its next wakes, the work it suggested" },
  { id: "files", label: "Charter & notebook", title: "What it is for, and the notes it keeps between calls" },
];

/// The tab every keeper page shows: the last one picked, Activity first.
function keeperPageTab() {
  return KEEPER_PAGE_TABS.some((t) => t.id === state.keeperTab) ? state.keeperTab : "activity";
}

function keeperPageTabs(current, pick) {
  const bar = keeperEl("div", "keeper-tabs");
  for (const t of KEEPER_PAGE_TABS) {
    const b = keeperEl("button", "keeper-tab" + (t.id === current ? " on" : ""), t.label);
    b.type = "button";
    b.title = t.title;
    b.onclick = () => pick(t.id);
    bar.appendChild(b);
  }
  return bar;
}

/// Show a keeper page's Activity tab (the run panel and the calls feed).
function keeperShowActivity(page, id) {
  if (keeperPageTab() === "activity" && page._feedBox) return;
  state.keeperTab = "activity";
  page._keeperSig = null;
  renderKeeperTab(page, id);
}

function keeperHero(view, card, settings) {
  const k = view.keeper;
  const hero = keeperEl("div", `keeper-hero ${keeperOrb(card.state)}`);
  hero.appendChild(keeperEl("span", `keeper-orb huge ${keeperOrb(card.state)}`));
  const main = keeperEl("div", "keeper-hero-main");
  // Whose move it is (paintKeeperHeadline).
  hero._move = keeperEl("div", "keeper-hero-move");
  main.appendChild(hero._move);
  const line = keeperEl("div", "keeper-hero-line");
  line.appendChild(keeperEl("h3", "keeper-hero-name", card.name));
  line.appendChild(keeperEl("span", `wf-chip ${card.state.cls}`, card.state.label));
  const badge = agentBadge(card.agent);
  const agent = keeperEl("span", "agent-badge", badge.short);
  agent.title = badge.title;
  line.appendChild(agent);
  const level = KEEPER_AUTONOMY.find((a) => a.id === autonomyOf(k));
  const pill = keeperEl("button", "keeper-pill btn", `${level.label}${k.model ? ` · ${k.model}` : ""}`);
  pill.title = `${level.detail}\nClick to change how freely it works.`;
  pill.onclick = () => editKeeperFlow(view, { focus: "harness" });
  line.appendChild(pill);
  main.appendChild(line);
  if (card.about) main.appendChild(keeperEl("p", "keeper-hero-about", card.about));
  else {
    const say = keeperEl("button", "keeper-hero-about-add", "Say what it is for…");
    say.type = "button";
    say.title = "One line other sessions read before calling it, shown here and on its tile";
    say.onclick = () => editKeeperFlow(view, { focus: "about" });
    main.appendChild(say);
  }
  // Painted on its own (paintKeeperHeadline).
  hero._now = keeperEl("div", "keeper-hero-now");
  main.appendChild(hero._now);
  // The question its session holds, answered here (paintKeeperHeadline).
  hero._ask = keeperEl("div", "keeper-hero-ask");
  main.appendChild(hero._ask);
  const where = keeperEl("div", "keeper-hero-where hint", `works in ${card.cwd}`);
  where.title = `Charter and notebook in ${card.home}`;
  main.appendChild(where);
  main.appendChild(keeperMeter(usage(view, settings)));
  hero.appendChild(main);
  const acts = keeperEl("div", "keeper-acts");
  const btn = (label, title, fn, cls = "") => {
    const b = keeperEl("button", cls, label);
    b.title = title;
    b.onclick = () => busyButton(b, fn);
    acts.appendChild(b);
    return b;
  };
  const limited = keeperLimit(card);
  if (limited)
    btn("↻ Continue on another agent…", "Its run stopped on its usage limit — move it to another agent CLI and run that call again", () => continueKeeperFlow(card, view), "primary");
  btn("▶ Call…", "Ask it something now — delivered at its next prompt, waking it if it sleeps", () => callKeeperFlow(card), limited ? "" : "primary");
  const sid = card.rowId || k.sessionId;
  btn("Open session", "Attach to its terminal (resumes it if it sleeps)", async () => openSession(sid)).disabled = !sid;
  for (const p of keeperPauseActions(k)) btn(p.label, p.title, () => setKeeperPause(card.id, p));
  btn("Edit…", "Name, folder, agent, model, autonomy, limits and wakes", () => editKeeperFlow(view));
  btn("Remove…", "Delete this keeper and stop its session", () => removeKeeperFlow(card, view), "danger");
  hero.appendChild(acts);
  return hero;
}

/// The hero's one line: what it is doing, or what its last run achieved and
/// what is left for you. Repainted on its own, like the run panel.
function paintKeeperHeadline(page, card) {
  const box = page._nowBox;
  if (!box) return;
  const view = keeperViewById(card.id);
  if (view && page._moveBox) {
    const ml = keeperMoveLine(view, card, state.sessions, Date.now());
    page._heroEl.classList.remove("move-you", "move-them", "move-rest");
    page._heroEl.classList.add(`move-${ml.move}`);
    if (ml.move === "you") page._heroEl.style.setProperty("--heat", String(heatOf(keeperWaitSince(card, state.sessions))));
    else page._heroEl.style.removeProperty("--heat");
    const label = keeperEl("span", `keeper-hero-move-label move-${ml.move}`, ml.label);
    page._moveBox.replaceChildren(label, ...(ml.detail ? [keeperEl("span", "keeper-hero-move-detail", ml.detail)] : []));
  }
  const ask = page._askBox && card.state.id === "blocked" && card.rowId ? questionCardFor(card.rowId, "keeper") : null;
  if (page._askBox && page._askBox.firstChild !== ask) page._askBox.replaceChildren(...(ask ? [ask] : []));
  const run = card.run;
  const needs = card.needs.length;
  const limited = keeperLimit(card);
  const text =
    card.state.id === "blocked"
      ? "Waiting for your answer in its session"
      : limited
        ? `Stopped on its usage limit: ${limited.message}`
        : run && run.status === "working"
        ? run.line
        : run
          ? `${run.line} · ${run.when.split(" · ")[0]}`
          : card.state.id === "off"
            ? "Keepers are off: nothing wakes it"
            : "No run yet";
  // The button beside it says how many need you.
  const shown = needs ? withoutNeeds(text) : text;
  const sig = JSON.stringify([shown, needs, run && run.status]);
  if (box._sig === sig) return;
  box._sig = sig;
  box.className = `keeper-hero-now ${run ? run.status : ""}`;
  const now = keeperEl("span", "keeper-hero-now-text", shown);
  now.title = shown;
  box.replaceChildren(now);
  if (needs) {
    const b = keeperEl("button", "keeper-needs-btn", `${needs} need${needs === 1 ? "s" : ""} you`);
    b.type = "button";
    b.title = "Show the results that need you";
    b.onclick = () => {
      page._feedFilter = "needs";
      page._feedPage = 0;
      keeperShowActivity(page, card.id);
      paintKeeperFeed(page, keeperViewById(card.id));
      page._feedBox.scrollIntoView({ block: "nearest", behavior: "smooth" });
    };
    box.appendChild(b);
  }
}

/// One thing a run acted on, as keepers.js `keeperResultNode` draws it.
function keeperResultEl(r, compact, keeperId) {
  const live = r.sessionId ? (state.sessions || []).find((x) => x.id === r.sessionId) : null;
  return keeperResultNode(keeperEl, r, {
    compact,
    answer: () => answerKeeperResult(keeperId, r),
    settle: () => settleKeeperResult(keeperId, r),
    ring: live ? statusClass(live) : "stashed",
    openUrl: openLink,
    openSession: r.sessionId ? () => openSession(r.sessionId, r.session) : null,
    sessionTitle: r.sessionId ? (live ? "Open this session" : "Open this session (resumes it)") : "clash has not started this session",
  });
}

/// Triggers → keeper → outputs, each chip live: toggle, edit, add.
function keeperWiringEl(view, card, settings, proposals) {
  const k = view.keeper;
  const w = keeperWiring(view, settings, proposals);
  const box = keeperEl("div", "keeper-wiring");
  const col = (title, cls) => {
    const c = keeperEl("div", `keeper-wire-col ${cls}`);
    c.appendChild(keeperEl("div", "keeper-wire-title", title));
    box.appendChild(c);
    return c;
  };
  const left = col("WAKES IT", "in");
  for (const t of w.triggers) {
    const chip = keeperEl("div", "keeper-wire-chip" + (t.on ? "" : " off") + (t.fixed ? " fixed" : ""));
    chip.appendChild(keeperEl("span", "keeper-wire-glyph", t.glyph));
    const text = keeperEl("span", "keeper-wire-text", t.text);
    if (t.fired) text.title = `last fired ${new Date(t.fired).toLocaleString()}`;
    chip.appendChild(text);
    if (t.skill) {
      const sk = keeperEl("span", "keeper-wire-skill", t.skill);
      sk.title = `Its calls run the ${t.skill} skill`;
      chip.appendChild(sk);
    }
    if (t.bus) chip.appendChild(keeperBusEdit(view, "Who may call it, and what it may do to their sessions"));
    if (!t.fixed) {
      const sw = keeperEl("label", "keeper-switch mini");
      sw.title = t.on ? "On — click to turn this wake off" : "Off — click to turn it on";
      sw.innerHTML = `<input type="checkbox" ${t.on ? "checked" : ""}/><span class="keeper-switch-track"></span>`;
      sw.querySelector("input").onchange = (e) => {
        const wakes = k.wakes.map((x, i) => (i === t.index ? { ...x, enabled: e.target.checked } : x));
        saveKeeperPatch(view, { wakes });
      };
      chip.appendChild(sw);
      const edit = keeperEl("button", "icon-btn mini");
      edit.innerHTML = svgIcon("pencil", 12);
      edit.title = "Edit this wake";
      edit.onclick = () => editOneWake(view, t.index);
      chip.appendChild(edit);
    }
    left.appendChild(chip);
  }
  const addWake = keeperEl("button", "keeper-wire-add", "＋ Add a wake");
  addWake.onclick = () => editOneWake(view, -1);
  left.appendChild(addWake);

  box.appendChild(keeperEl("div", "keeper-wire-link" + (card.state.id === "working" ? " live" : "")));
  const mid = col("KEEPER", "core");
  const core = keeperEl("div", `keeper-core ${keeperOrb(card.state)}`);
  core.appendChild(keeperEl("span", `keeper-orb big ${keeperOrb(card.state)}`));
  core.appendChild(keeperEl("b", "", card.name));
  const level = KEEPER_AUTONOMY.find((a) => a.id === autonomyOf(k));
  core.appendChild(keeperEl("span", "hint", level.label));
  mid.appendChild(core);
  box.appendChild(keeperEl("div", "keeper-wire-link" + (card.state.id === "working" ? " live" : "")));

  const right = col("ITS WORK GOES", "out");
  for (const o of w.outputs) {
    const chip = keeperEl("div", "keeper-wire-chip" + (o.on ? "" : " off"));
    chip.appendChild(keeperEl("span", "keeper-wire-glyph", o.glyph));
    chip.appendChild(keeperEl("span", "keeper-wire-text", o.text));
    if (o.id === "report") {
      const edit = keeperEl("button", "icon-btn mini");
      edit.innerHTML = svgIcon("pencil", 12);
      edit.title = "Where replies go for calls nobody outside asked";
      edit.onclick = () => pickKeeperReport(view);
      chip.appendChild(edit);
    } else if (o.id === "propose") {
      const sw = keeperEl("label", "keeper-switch mini");
      sw.title = "Let it suggest work as draft workflow items";
      sw.innerHTML = `<input type="checkbox" ${o.on ? "checked" : ""}/><span class="keeper-switch-track"></span>`;
      sw.querySelector("input").onchange = async (e) => {
        if (e.target.checked && !(await uiConfirm(PROPOSE_EXPLAINED, "Let it suggest work"))) {
          e.target.checked = false;
          return;
        }
        saveKeeperPatch(view, { propose: e.target.checked });
      };
      chip.appendChild(sw);
    } else if (o.id === "tell" || o.id === "start") {
      chip.appendChild(keeperBusEdit(view, o.id === "tell" ? "Which sessions it may type a follow-up into" : "Whether it may start sessions, and how many a day"));
    } else if (o.id === "notebook") {
      const open = keeperEl("button", "icon-btn mini");
      open.innerHTML = svgIcon("file-text", 12);
      open.title = "Show its notebook";
      open.onclick = () => {
        const page = open.closest(".keeper-page");
        if (!page) return;
        state.keeperTab = "files";
        page._keeperSig = null;
        renderKeeperTab(page, view.keeper.id);
        const tab = page.querySelector('[data-file="notebook.md"]');
        if (tab) tab.click();
      };
      chip.appendChild(open);
    }
    right.appendChild(chip);
  }
  return box;
}

/// The pencil that opens the editor at its Sessions section.
function keeperBusEdit(view, title) {
  const edit = keeperEl("button", "icon-btn mini");
  edit.innerHTML = svgIcon("pencil", 12);
  edit.title = title;
  edit.onclick = () => editKeeperFlow(view, { focus: "bus" });
  return edit;
}

const PROPOSE_EXPLAINED =
  "Let this keeper suggest work? When it finds something worth doing, it can file a workflow item. " +
  "clash creates it as a draft, marked “proposed by” this keeper, and starts nothing: no agent runs until you open it and start it. " +
  "At most 5 a day; they appear under Workflows and on this keeper's page.";

async function pickKeeperReport(view) {
  const choices = keeperReportChoices(state.keeperSettings || {}, view.keeper.report || "");
  const pick = await uiChoice({
    message: `Where should ${view.keeper.name} send its answers?`,
    detail: "For its scheduled calls, signals and your calls. A question asked on GitHub, a ticket or in Slack is always answered right there.",
    choices: choices.map((c) => ({ value: c.id || "-", label: c.label, disabled: c.disabled, title: c.title, primary: c.id === (view.keeper.report || "") })),
  });
  if (pick === null) return;
  let report = pick === "-" ? "" : pick;
  if (report === "slack:") {
    const ch = await uiTextPrompt("Slack channel for its replies (a name like team-ci, or an id)", (view.keeper.report || "").replace(/^slack:/, ""), "Use");
    if (!ch || !/^[#]?[A-Za-z0-9._-]{1,80}$/.test(ch.trim())) return;
    report = `slack:${ch.trim().replace(/^#/, "")}`;
  }
  saveKeeperPatch(view, { report }, "Replies of {name} updated");
}

/// The next 24 h of its own wakes: a lane per wake, a mark per firing.
function keeperTimelineEl(view, now) {
  const box = keeperEl("div", "keeper-timeline");
  const head = keeperEl("div", "keeper-section-head");
  head.appendChild(keeperEl("span", "", "NEXT 24 HOURS"));
  const lanes = timelineLanes(view, now, 24);
  const n = lanes.reduce((t, l) => t + l.marks.length, 0);
  head.appendChild(
    keeperEl("span", "hint", n ? `${n} wake${n === 1 ? "" : "s"} on their own` : view.keeper.paused ? "paused — nothing wakes it" : "nothing scheduled — it waits for signals and calls")
  );
  box.appendChild(head);
  if (!lanes.length) return box;
  const grid = keeperEl("div", "keeper-lanes");
  const scale = keeperEl("div", "keeper-lane scale");
  scale.appendChild(keeperEl("span", "keeper-lane-label"));
  const ticks = keeperEl("div", "keeper-track");
  for (let h = 0; h <= 24; h += 3) {
    const at = new Date(now + h * 3600000);
    const tick = keeperEl("span", "keeper-tick", h === 0 ? "now" : `${String(at.getHours()).padStart(2, "0")}:00`);
    tick.style.left = `${(h / 24) * 100}%`;
    ticks.appendChild(tick);
  }
  scale.appendChild(ticks);
  for (const lane of lanes) {
    const row = keeperEl("div", "keeper-lane" + (lane.marks.length > 16 ? " dense" : ""));
    const label = keeperEl("span", "keeper-lane-label", lane.text);
    label.title = lane.text;
    row.appendChild(label);
    const track = keeperEl("div", "keeper-track");
    for (const m of lane.marks) {
      const dot = keeperEl("span", `keeper-mark k-${m.kind}`);
      dot.style.left = `${m.pos * 100}%`;
      dot.title = `${m.label} — ${m.text}`;
      track.appendChild(dot);
    }
    if (lane.marks[0]) {
      const first = keeperEl("span", "keeper-mark-label", lane.marks[0].label);
      first.style.left = `${lane.marks[0].pos * 100}%`;
      track.appendChild(first);
    }
    row.appendChild(track);
    grid.appendChild(row);
  }
  grid.appendChild(scale);
  box.appendChild(grid);
  return box;
}

/// The calls, newest first; a delivered one says how the run it started
/// went, and a click shows that run in the run panel.
/// How many results a call's row lists before *+n more*.
const KEEPER_FEED_RESULTS = 6;

/// A keeper's view with the older calls its page has fetched so far.
function keeperPageView(page, view) {
  return withHistory(view, page._history);
}

/// *Newer* · "21–40 of 132" · *Older* under a list; nothing for one page.
function keeperPager(win, go) {
  const bar = keeperEl("div", "keeper-pager");
  if (win.pages < 2) return bar;
  const btn = (label, title, to, off) => {
    const b = keeperEl("button", "act-btn small", label);
    b.type = "button";
    b.title = title;
    b.disabled = off;
    b.onclick = () => busyButton(b, async () => go(to));
    bar.appendChild(b);
  };
  btn("‹ Newer", "The page before this one", win.page - 1, win.page === 0);
  bar.appendChild(keeperEl("span", "hint", win.label));
  btn("Older ›", "The page after this one", win.page + 1, win.page >= win.pages - 1);
  return bar;
}

/// Show page `to` of the calls, fetching the older calls it needs first.
async function keeperFeedGo(page, id, to) {
  const view = keeperViewById(id);
  if (!view) return;
  const size = (state.keeperSettings || {}).pageSize || 20;
  const merged = keeperPageView(page, view);
  const win = pageWindow(view.callsTotal || merged.calls.length, merged.calls.length, to, size);
  const last = merged.calls[merged.calls.length - 1];
  if (win.need && last) {
    try {
      const older = await invoke("keeper_calls_page", { id, before: last.id, limit: win.need });
      if (older) page._history = addHistory(page._history, view, older);
    } catch (e) {
      flashToast(`${e}`);
      return;
    }
  }
  page._feedPage = win.page;
  paintKeeperFeed(page, keeperViewById(id) || view);
}

/// The calls feed and the sessions it started, repainted on their own:
/// each call with what its run achieved (keepers.js `keeperFeedView`), one
/// line per thing it acted on; *Needs you* keeps only what is left for you.
function paintKeeperFeed(page, live) {
  const box = page._feedBox;
  if (!box || !live) return;
  const view = keeperPageView(page, live);
  const settings = state.keeperSettings || {};
  const now = Date.now();
  const card = keeperCard(view, state.sessions, settings, now);
  const row = keeperRow(state.sessions, card.id);
  const feed = keeperFeedView(view, row, now, page._feedFilter || "all");
  const rings = (view.started || []).map((st) => {
    const x = (state.sessions || []).find((y) => y.id === st.sid);
    return x ? statusClass(x) : "";
  });
  // "Needs you" lists what is loaded; "all" counts every call on disk.
  const total = feed.filter === "needs" ? feed.rows.length : Math.max(view.callsTotal || 0, feed.rows.length);
  const win = pageWindow(total, feed.rows.length, page._feedPage || 0, settings.pageSize);
  page._feedPage = win.page;
  const clear = keeperClearPlan(view, row);
  const sig = JSON.stringify([feed, win, page._startedPage || 0, card.pending, card.today, clear.choices.length, rings, view.started, view.startsRunning, view.startsWaiting, Math.floor(now / 60000)]);
  if (box._sig === sig) return;
  box._sig = sig;
  box.replaceChildren();
  const head = keeperEl("div", "keeper-section-head");
  head.appendChild(keeperEl("span", "", "CALLS AND WHAT THEY DID"));
  if (feed.counts.needs) {
    const seg = keeperEl("div", "keeper-feed-filter");
    for (const [id, label] of [
      ["all", `All ${Math.max(view.callsTotal || 0, feed.counts.all)}`],
      ["needs", `Needs you ${feed.counts.needs}`],
    ]) {
      const b = keeperEl("button", feed.filter === id ? "on" : "", label);
      b.type = "button";
      b.onclick = () => {
        page._feedFilter = id;
        page._feedPage = 0;
        paintKeeperFeed(page, live);
      };
      seg.appendChild(b);
    }
    head.appendChild(seg);
  } else {
    head.appendChild(keeperEl("span", "hint", card.pending ? `${card.pending} waiting to be delivered` : card.today));
  }
  if (clear.choices.length) {
    const b = keeperEl("button", "mini-btn", "Clear…");
    b.type = "button";
    b.title = clear.running ? "Clear every waiting call, start request, result that needs you and skipped call, or stop its run too" : "Clear every waiting call, start request, result that needs you and skipped call — paused or not";
    b.onclick = () => clearKeeperFlow(card.id);
    head.appendChild(b);
  }
  box.appendChild(head);
  if (!feed.rows.length)
    box.appendChild(keeperEl("p", "hint", "No calls yet. Each call lands here with what its run did: the PRs, issues or sessions it acted on, and how each went."));
  for (const c of feed.rows.slice(win.from, win.to)) {
    const line = keeperEl("div", `keeper-call ${c.state}`);
    line.title = c.title;
    line.appendChild(keeperEl("span", "keeper-call-glyph", c.glyph));
    const body = keeperEl("div", "keeper-call-body");
    body.appendChild(keeperEl("span", "keeper-call-text", `${c.text}${c.note ? ` — ${c.note}` : ""}`));
    if (c.reply) body.appendChild(keeperEl("span", "keeper-reply" + (c.replyFailed ? " failed" : ""), c.reply));
    const run = c.run;
    if (run) {
      body.appendChild(keeperEl("span", `keeper-call-run ${run.status}`, `${run.glyph} ${run.status === "finished" && run.line ? run.line : run.status === "working" || !run.line ? run.label : `${run.label} · ${run.line}`}`));
      line.classList.add("has-run");
      line.title = `${c.title}\nClick to see what this run did`;
      line.onclick = (ev) => {
        if (ev.target.closest("button")) return;
        keeperPickRun(page, card.id, c.id);
      };
    } else if (c.line) {
      body.appendChild(keeperEl("span", "keeper-call-run finished", `✓ ${c.line}`));
    } else if (c.state === "sent" && agentKeepsTranscript(card.agent)) {
      body.appendChild(keeperEl("span", "keeper-call-run none", "no run seen for it"));
    }
    for (const r of c.results.slice(0, KEEPER_FEED_RESULTS)) body.appendChild(keeperResultEl(r, true, card.id));
    if (c.results.length > KEEPER_FEED_RESULTS)
      body.appendChild(keeperEl("span", "hint", `+${c.results.length - KEEPER_FEED_RESULTS} more — click to see this run`));
    for (const st of c.started) {
      const b = keeperEl("button", "keeper-started-link", `started ${st.name || st.sid}`);
      b.type = "button";
      b.title = "Open the session this call started";
      b.onclick = () => openSession(st.sid, st.name);
      body.appendChild(b);
    }
    line.appendChild(body);
    line.appendChild(keeperEl("span", "hint", c.when));
    if (c.cancellable) {
      const x = keeperEl("button", "icon-btn mini");
      x.innerHTML = svgIcon("x", 12);
      x.title = "Cancel this call";
      x.onclick = () => invoke("cancel_keeper_call", { id: card.id, call: c.id }).then(syncKeepersView, (e) => flashToast(`${e}`));
      line.appendChild(x);
    }
    box.appendChild(line);
  }
  box.appendChild(keeperPager(win, (to) => keeperFeedGo(page, card.id, to)));
  paintKeeperStarted(page, view);
}

/// Clear everything waiting for keeper `id` (calls, start requests, results that need you)
/// and stop its run in progress when asked. Model: keeperClearPlan.
async function clearKeeperFlow(id) {
  const view = keeperViewById(id);
  if (!view) return;
  const plan = keeperClearPlan(view, keeperRow(state.sessions, id));
  if (!plan.choices.length) return flashToast(plan.message);
  const pick = await uiChoice({ message: plan.message, detail: plan.detail, choices: plan.choices });
  if (!pick) return;
  try {
    flashToast(keeperClearedLine(await invoke("clear_keeper_calls", { id, stop: pick === "stop" })));
  } catch (e) {
    uiAlert(`${e}`);
  }
  syncKeepersView();
}

/// Show the run of call `callId` in the run panel.
function keeperPickRun(page, id, callId) {
  const view = keeperViewById(id);
  if (!view) return;
  page._runPick = callId;
  paintKeeperRun(page, keeperPageView(page, view));
  page._runBox.scrollIntoView({ block: "nearest", behavior: "smooth" });
}

/// How many steps the run panel shows before *Show all*.
const KEEPER_RUN_STEPS = 8;

/// The run panel: what the keeper is doing right now, or how its latest run
/// went — or the run of the call picked in the feed. Model: keeperRunView.
function paintKeeperRun(page, view) {
  const box = page._runBox;
  if (!box) return;
  const k = view.keeper;
  const row = keeperRow(state.sessions, k.id);
  const now = Date.now();
  const runs = view.runs || [];
  const picked = page._runPick ? runs.find((r) => r.callId === page._runPick) : null;
  if (page._runPick && !picked) page._runPick = null;
  const run = picked || keeperLatestRun(view);
  const rv = run ? keeperRunView(run, row, view.calls, now, keeperOutcomeOf(view, run)) : null;
  const liveNow = rv ? rv.results.map((r) => r.sessionId && statusClass((state.sessions || []).find((x) => x.id === r.sessionId) || {})) : [];
  const sig = JSON.stringify([rv && { ...rv, when: "" }, rv && rv.when, !!picked, box._all, k.agent, (view.started || []).length, liveNow]);
  if (box._sig === sig) return;
  box._sig = sig;
  box.className = `keeper-run ${rv ? rv.status : "none"}`;
  box.replaceChildren();
  if (!rv) {
    const text =
      !agentKeepsTranscript(k.agent)
        ? `clash cannot follow a ${agentLabel(k.agent)} keeper's steps: ${agentLabel(k.agent)} keeps no transcript file. Its terminal shows them.`
        : "No run yet. When a call wakes it, this shows what it was asked, each step as it takes it, and what it achieved: the PRs, issues or sessions it acted on, and how each went.";
    box.appendChild(keeperEl("div", "keeper-section-head", "")).appendChild(keeperEl("span", "", "RUN"));
    box.appendChild(keeperEl("p", "hint keeper-run-empty", text));
    return;
  }
  const head = keeperEl("div", "keeper-run-head");
  head.appendChild(keeperEl("span", `keeper-run-badge ${rv.status}`, `${rv.glyph} ${rv.label}`));
  const title = keeperEl("span", "keeper-run-title", picked ? "This run" : rv.status === "working" ? "Now" : "Latest run");
  head.appendChild(title);
  head.appendChild(keeperEl("span", "keeper-run-when", rv.when));
  head.appendChild(keeperEl("span", "spacer"));
  if (picked) {
    const back = keeperEl("button", "act-btn small", "Latest run");
    back.type = "button";
    back.title = "Back to what it is doing now, or its latest run";
    back.onclick = () => {
      page._runPick = null;
      paintKeeperRun(page, view);
    };
    head.appendChild(back);
  }
  const sid = (row && row.id) || k.sessionId;
  if ((rv.status === "failed" || rv.status === "stopped") && rv.callId) {
    const again = keeperEl("button", "act-btn small", "↻ Run again");
    again.type = "button";
    again.title = "Call it again with the same request — delivered at its next prompt, waking it if it sleeps";
    again.onclick = () =>
      busyButton(again, () =>
        invoke("recall_keeper_call", { id: k.id, call: rv.callId }).then(
          () => {
            flashToast(`${k.name} called again`);
            page._runPick = null;
            return syncKeepersView();
          },
          (e) => uiAlert(`${e}`)
        )
      );
    head.appendChild(again);
  }
  if (sid) {
    const open = keeperEl("button", "act-btn small", rv.status === "working" ? "Watch its terminal" : "Open session");
    open.type = "button";
    open.title = "Attach to its terminal (resumes it if it sleeps)";
    open.onclick = () => openSession(sid);
    head.appendChild(open);
  }
  box.appendChild(head);

  const asked = keeperEl("div", "keeper-run-asked");
  asked.appendChild(keeperEl("span", "keeper-run-k", `Woken by ${rv.woke}`));
  const q = keeperEl("span", "keeper-run-q", rv.asked);
  q.title = rv.asked;
  asked.appendChild(q);
  box.appendChild(asked);

  if (rv.status === "working") {
    const nowEl = keeperEl("div", "keeper-run-now");
    nowEl.appendChild(keeperEl("span", "keeper-run-spin"));
    const t = keeperEl("div", "keeper-run-now-text");
    t.appendChild(keeperEl("b", "", rv.line));
    if (stepAside(rv.current)) t.appendChild(keeperEl("span", "hint", stepAside(rv.current)));
    nowEl.appendChild(t);
    box.appendChild(nowEl);
  } else if (rv.status === "failed") {
    const err = keeperEl("div", "keeper-run-error");
    err.appendChild(keeperEl("b", "", rv.error || "It could not go on"));
    err.appendChild(keeperEl("span", "hint", rv.hint));
    box.appendChild(err);
  } else if (rv.status === "stopped") {
    box.appendChild(keeperEl("div", "keeper-run-error stopped", "Stopped before it finished — its session ended or you interrupted it."));
  }

  if (rv.results.length) {
    const res = keeperEl("div", "keeper-results");
    const n = rv.results.length;
    const sub = keeperEl("div", "keeper-run-sub", rv.status === "working" ? `SO FAR · ${n}` : `WHAT IT DID · ${n}`);
    if (!rv.reported) {
      const from = keeperEl("span", "keeper-results-from", "read from its commands");
      from.title = "It wrote no report for this run: these are what its gh commands and start requests show. Its next call asks it for a report.";
      sub.appendChild(from);
    }
    res.appendChild(sub);
    for (const r of rv.results) res.appendChild(keeperResultEl(r, false, k.id));
    box.appendChild(res);
  }

  const cols = keeperEl("div", "keeper-run-cols");
  // Steps, the newest last; the current one pulses.
  const left = keeperEl("div", "keeper-run-col");
  const shown = box._all ? rv.steps : rv.steps.slice(-KEEPER_RUN_STEPS);
  const hidden = rv.skipped + rv.steps.length - shown.length;
  left.appendChild(keeperEl("div", "keeper-run-sub", rv.steps.length ? `ITS STEPS · ${rv.tools} tool call${rv.tools === 1 ? "" : "s"}` : "ITS STEPS"));
  if (hidden > 0) {
    const more = keeperEl("button", "keeper-run-more", box._all ? "Show fewer" : `Show ${rv.steps.length - shown.length > 0 ? `all ${rv.steps.length}` : "all"} steps${rv.skipped ? ` (${rv.skipped} older not kept)` : ""}`);
    more.type = "button";
    more.onclick = () => {
      box._all = !box._all;
      paintKeeperRun(page, view);
    };
    left.appendChild(more);
  }
  const list = keeperEl("ol", "keeper-steps");
  for (const st of shown) {
    const li = keeperEl("li", `keeper-step ${st.kind}${st.current ? " current" : ""}${st.failed ? " failed" : ""}`);
    li.appendChild(keeperEl("span", "keeper-step-dot"));
    const text = keeperEl("span", "keeper-step-text", st.text);
    text.title = [st.text, stepAside(st), st.failed ? "This step failed" : ""].filter(Boolean).join("\n");
    li.appendChild(text);
    li.appendChild(keeperEl("span", "keeper-step-at", st.offset));
    list.appendChild(li);
  }
  if (!shown.length) list.appendChild(keeperEl("li", "keeper-step none hint", rv.status === "working" ? "Reading its call…" : "It took no step."));
  left.appendChild(list);
  cols.appendChild(left);

  const right = keeperEl("div", "keeper-run-col");
  if (rv.todos.length) {
    right.appendChild(keeperEl("div", "keeper-run-sub", `ITS PLAN · ${rv.plan}`));
    const plan = keeperEl("ul", "keeper-plan");
    for (const t of rv.todos) plan.appendChild(keeperEl("li", `keeper-todo ${t.state}`, t.text));
    right.appendChild(plan);
  }
  if (rv.answer) {
    right.appendChild(keeperEl("div", "keeper-run-sub", "ITS ANSWER"));
    const ans = keeperEl("div", "keeper-run-answer wf-md");
    renderMarkdown(ans, rv.answer, { agent: true });
    right.appendChild(ans);
  }
  const outcome = keeperEl("div", "keeper-run-facts");
  // The results name the sessions it started; this line is for a run without any.
  if (!rv.results.length && (k.mayStart || rv.started.length)) {
    const startedLine = keeperEl("div", "keeper-run-fact");
    startedLine.appendChild(keeperEl("span", "keeper-run-k", "Sessions it started"));
    if (!rv.started.length) startedLine.appendChild(keeperEl("span", "hint", rv.status === "working" ? "none so far" : "none this run"));
    for (const name of rv.started) {
      const st = (view.started || []).find((x) => x.name === name);
      const chip = keeperEl("button", "keeper-run-chip", name);
      chip.type = "button";
      chip.disabled = !st;
      chip.title = st ? "Open it" : "clash has not started it yet (or refused: the day's starts are used up)";
      if (st) chip.onclick = () => openSession(st.sid);
      startedLine.appendChild(chip);
    }
    outcome.appendChild(startedLine);
  }
  if (rv.files.length) {
    const files = keeperEl("div", "keeper-run-fact");
    files.appendChild(keeperEl("span", "keeper-run-k", "Files it changed"));
    for (const f of rv.files.slice(0, 12)) files.appendChild(keeperEl("span", "keeper-run-chip file", f));
    outcome.appendChild(files);
  }
  if (outcome.children.length) right.appendChild(outcome);
  if (right.children.length) cols.appendChild(right);
  else cols.classList.add("single");
  box.appendChild(cols);
}

/// The sessions this keeper started, newest first: what each was for (the
/// PR its result names), how it stands, and a button to open it.
function paintKeeperStarted(page, view) {
  const box = page._startedBox;
  if (!box) return;
  const list = view.started || [];
  const now = Date.now();
  const win = pageWindow(list.length, list.length, page._startedPage || 0, (state.keeperSettings || {}).pageSize);
  page._startedPage = win.page;
  box.replaceChildren();
  box.classList.toggle("hidden", !list.length && !view.keeper.mayStart);
  if (!list.length && !view.keeper.mayStart) return;
  const head = keeperEl("div", "keeper-section-head");
  head.appendChild(keeperEl("span", "", "SESSIONS IT STARTED"));
  head.appendChild(keeperEl("span", "hint", startsNow(view)));
  box.appendChild(head);
  if (!list.length) box.appendChild(keeperEl("p", "hint", "None yet. A session it asks clash to start appears here with what it is for and how it is going."));
  const what = keeperStartedFor(view);
  for (const st of list.slice(win.from, win.to)) {
    const live = (state.sessions || []).find((s) => s.id === st.sid);
    const why = what[st.sid];
    const line = keeperEl("div", `keeper-call started ${why ? why.outcome : ""}`);
    line.appendChild(keeperEl("span", "status-ring " + (live ? statusClass(live) : "stashed")));
    const body = keeperEl("div", "keeper-call-body");
    body.appendChild(keeperEl("span", "keeper-call-text", st.name || st.sid));
    if (why) {
      const forWhat = keeperEl("span", "keeper-call-run", `for ${why.ref || why.title}${why.ref && why.title ? ` — ${why.title}` : ""}`);
      forWhat.title = forWhat.textContent;
      body.appendChild(forWhat);
      if (why.sessionLine) body.appendChild(keeperEl("span", `keeper-result-line ${why.outcome}`, why.sessionLine)).title = why.sessionLine;
    } else if (!live) {
      body.appendChild(keeperEl("span", "keeper-call-run none", "ended"));
    }
    const from = startedCall(view, st, now);
    if (from) {
      const b = keeperEl("button", "keeper-started-link", `from ${from.text}`);
      b.type = "button";
      b.disabled = !from.hasRun;
      b.title = from.hasRun ? "Show the run that started this session" : "The call that started this session; clash saw no run for it";
      b.onclick = () => keeperPickRun(page, view.keeper.id, from.id);
      body.appendChild(b);
    }
    line.appendChild(body);
    line.appendChild(keeperEl("span", "hint", st.at ? new Date(st.at).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }) : ""));
    const open = keeperEl("button", "", "Open");
    open.title = live ? "Attach to it" : "It is not running — opening it resumes its conversation";
    open.onclick = () => openSession(st.sid, st.name);
    line.appendChild(open);
    box.appendChild(line);
  }
  box.appendChild(
    keeperPager(win, (to) => {
      page._startedPage = to;
      paintKeeperStarted(page, view);
    })
  );
}

/// Charter and notebook, read rendered, edited in place.
/// Charter and notebook, side by side: what each is and who writes it, the
/// document, and its editor in place. The charter says whether it still
/// follows the keeper's settings.
function keeperFilesEl(card, view) {
  const wrap = keeperEl("div", "keeper-files-wrap");
  const rules = keeperRuleProposalsEl(card, view);
  if (rules) wrap.appendChild(rules);
  const box = keeperEl("div", "keeper-files");
  wrap.appendChild(box);
  const facts = notebookFacts(view);
  const doc = (file, title, caption) => {
    const pane = keeperEl("section", "keeper-file");
    const head = keeperEl("div", "keeper-file-head");
    const names = keeperEl("div", "keeper-file-names");
    const line = keeperEl("div", "keeper-file-title");
    line.appendChild(keeperEl("span", "", title));
    const chip = keeperEl("span", "keeper-file-chip hidden");
    line.appendChild(chip);
    if (file === "notebook.md") {
      chip.classList.remove("hidden");
      chip.classList.toggle("warn", facts.over);
      chip.textContent = facts.size;
      chip.title = facts.sizeTitle;
      const marks = keeperEl("span", "keeper-file-chip", facts.marks);
      marks.title = facts.marksTitle;
      line.appendChild(marks);
    }
    names.append(line, keeperEl("p", "keeper-explain", caption));
    const tools = keeperEl("div", "keeper-file-tools");
    head.append(names, tools);
    const body = keeperEl("div", "keeper-file-body");
    pane.append(head, body);
    const label = file === "charter.md" ? "Charter" : "Notebook";
    const show = async () => {
      tools.replaceChildren();
      body.innerHTML = loaderMarkup(`Reading the ${label.toLowerCase()}…`);
      let text = "";
      try {
        text = await invoke("read_keeper_file", { id: card.id, file });
      } catch (e) {
        body.textContent = `${e}`;
        return;
      }
      body.replaceChildren();
      const view = keeperEl("div", "keeper-doc wf-md");
      // The keeper writes its folder's files itself.
      if (text.trim()) renderMarkdown(view, text, { agent: true });
      else view.appendChild(keeperEl("p", "hint", file === "notebook.md" ? "Empty — it fills this in as it works." : "Empty."));
      body.appendChild(view);
      if (file === "charter.md") {
        const follows = await invoke("keeper_charter_follows", { id: card.id }).catch(() => null);
        chip.classList.toggle("hidden", follows === null);
        chip.classList.toggle("own", follows === false);
        chip.textContent = follows ? "follows its settings" : "edited by you";
        chip.title = follows
          ? "clash wrote it from the keeper's settings and rewrites it when you save the keeper"
          : "Your text stays. What the settings decide — its standing rules and what it may and never does — is still written again when you save the keeper";
        if (follows === false) {
          const reset = keeperEl("button", "", "Rewrite from settings…");
          reset.title = "Replace it with the charter clash writes from this keeper's settings";
          reset.onclick = async () => {
            if (!(await uiConfirm("Replace this charter with the one clash writes from the keeper's settings? It holds only what the settings say — steps you wrote here are not carried over. Your text is kept beside it as charter.before-rewrite.md."))) return;
            try {
              await invoke("reset_keeper_charter", { id: card.id });
              flashToast("Charter rewritten — your text is in charter.before-rewrite.md");
              show();
            } catch (e) {
              uiAlert(`${e}`);
            }
          };
          tools.appendChild(reset);
        }
      }
      const edit = keeperEl("button", "", "Edit");
      edit.title = `${card.home}/${file}`;
      edit.onclick = () => {
        tools.replaceChildren();
        body.replaceChildren();
        const ta = document.createElement("textarea");
        ta.className = "keeper-doc-edit";
        ta.value = text;
        ta.spellcheck = false;
        const cancel = keeperEl("button", "", "Cancel");
        cancel.onclick = show;
        const save = keeperEl("button", "primary", "Save");
        save.onclick = () =>
          busyButton(save, async () => {
            try {
              await invoke("write_keeper_file", { id: card.id, file, text: ta.value });
              flashToast(`${label} saved`);
              show();
            } catch (e) {
              uiAlert(`${e}`);
            }
          });
        ta.addEventListener("keydown", (e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) save.click();
          if (e.key === "Escape") cancel.click();
        });
        tools.append(cancel, save);
        body.appendChild(ta);
        ta.focus();
      };
      tools.appendChild(edit);
    };
    show();
    return pane;
  };
  box.append(
    doc("charter.md", "CHARTER", "Who it is, how it does its job, what it may and never does. Every call names it; it reads it again when it changes."),
    doc("notebook.md", "NOTEBOOK", "What it learned that stays true between calls. It writes this itself — edit it to correct what it believes. What it already handled is in its marks, not here."),
  );
  return wrap;
}

/// Standing rules the keeper proposed for its own charter, each answered
/// here; null when none waits.
function keeperRuleProposalsEl(card, view) {
  const list = ruleProposals(view, Date.now());
  if (!list.length) return null;
  const box = keeperEl("section", "keeper-rules");
  const head = keeperEl("div", "keeper-section-head");
  head.appendChild(keeperEl("span", "", "PROPOSED RULES"));
  head.appendChild(keeperEl("span", "hint", `${list.length} waiting for you`));
  box.appendChild(head);
  box.appendChild(keeperEl("p", "keeper-explain", `${card.name} asks to keep ${list.length === 1 ? "this" : "these"} for good. Accepted, a rule is written into its charter under Standing rules and listed in its editor; declined, it is dropped.`));
  for (const p of list) {
    const row = keeperEl("div", "keeper-rule");
    const words = keeperEl("div", "keeper-rule-words");
    words.appendChild(keeperEl("div", "keeper-rule-text", p.text));
    words.appendChild(keeperEl("div", "hint", [p.why && `Why: ${p.why}`, p.when].filter(Boolean).join(" · ")));
    const answer = (accept, button) =>
      busyButton(button, () =>
        invoke("answer_keeper_rule", { id: card.id, proposal: p.id, accept }).then(
          () => {
            flashToast(accept ? "Rule accepted — it is in the charter" : "Rule declined");
            return syncKeepersView();
          },
          (e) => uiAlert(`${e}`)
        )
      );
    const decline = keeperEl("button", "", "Decline");
    decline.onclick = () => answer(false, decline);
    const accept = keeperEl("button", "primary", "Accept");
    accept.onclick = () => answer(true, accept);
    const tools = keeperEl("div", "keeper-rule-tools");
    tools.append(decline, accept);
    row.append(words, tools);
    box.appendChild(row);
  }
  return box;
}

function keeperProposalsEl(view, proposals) {
  const box = keeperEl("div", "keeper-proposals");
  const head = keeperEl("div", "keeper-section-head");
  head.appendChild(keeperEl("span", "", "SUGGESTED WORK"));
  head.appendChild(keeperEl("span", "hint", view.keeper.propose ? `${proposals.length} draft item${proposals.length === 1 ? "" : "s"} · at most 5 a day` : "off"));
  box.appendChild(head);
  const explain = keeperEl("p", "keeper-explain");
  explain.textContent = view.keeper.propose
    ? "When it finds something worth doing, it files a workflow item. clash creates it as a draft marked “proposed by” this keeper and starts nothing — you read it, then start it or remove it."
    : "Off. Turned on, it may file what it finds as draft workflow items — nothing starts until you do.";
  box.appendChild(explain);
  for (const it of proposals) {
    const row = keeperEl("div", "keeper-proposal");
    row.appendChild(keeperEl("span", "keeper-proposal-title", it.meta.title || it.slug));
    row.appendChild(keeperEl("span", `wf-chip wf-${it.meta.status}`, it.meta.status));
    row.appendChild(keeperEl("span", "hint", `${it.project}`));
    const open = keeperEl("button", "", "Open");
    open.onclick = () => openWorkflowTab(it);
    row.appendChild(open);
    box.appendChild(row);
  }
  return box;
}

/// A keeper's webhook: its address and its secret, which is copied to the
/// clipboard by the backend and never shown here.
/// How a session calls this keeper: the command, with clash's own path.
function keeperCliRow(card) {
  const row = keeperEl("div", "keeper-hook");
  const text = keeperEl("span", "hint", "Sessions call it with: …");
  row.appendChild(text);
  let example = "";
  invoke("keeper_cli_hint", { id: card.id })
    .then((h) => {
      example = h.example;
      text.textContent = `Sessions call it with: ${h.example}`;
    })
    .catch(() => {});
  const b = keeperEl("button", "", "Copy command");
  b.title = "Agents know it through the clash-keepers skill; paste it into any other terminal";
  b.onclick = () => {
    if (!example) return;
    copyText(example);
    flashToast("Command copied");
  };
  row.appendChild(b);
  return row;
}

function keeperHookRow(card, settings) {
  const row = document.createElement("div");
  row.className = "keeper-hook";
  const text = document.createElement("span");
  text.className = "hint";
  text.textContent = settings.remoteOn ? "Webhook: …" : "Webhook: needs the remote page, which is off";
  row.appendChild(text);
  const btn = (label, title, fn) => {
    const b = document.createElement("button");
    b.textContent = label;
    b.title = title;
    b.onclick = () => busyButton(b, fn);
    row.appendChild(b);
    return b;
  };
  let url = null;
  invoke("keeper_hook_info", { id: card.id })
    .then((info) => {
      url = info.url;
      text.textContent = info.url ? `Webhook: ${info.url}` : text.textContent;
      secret.textContent = info.hasSecret ? "Copy secret" : "Make a secret";
    })
    .catch(() => {});
  btn("Copy address", "The URL to POST to", async () => {
    if (!url)
      return flashActionToast("The remote page is off, so the webhook has no address", [
        { label: "Turn it on…", run: () => openSettings("remote.enabled") },
      ]);
    copyText(url);
    flashToast("Webhook address copied");
  });
  const secret = btn("Copy secret", "Sign each body with HMAC-SHA256: X-Clash-Signature: sha256=<hex> (GitHub's X-Hub-Signature-256 works too)", async () => {
    try {
      await invoke("copy_keeper_hook_secret", { id: card.id, rotate: false });
      secret.textContent = "Copy secret";
      flashToast("Webhook secret copied — it is not shown anywhere");
    } catch (e) {
      uiAlert(`${e}`);
    }
  });
  btn("Rotate", "Make a new secret; the old one stops working", async () => {
    if (!(await uiConfirm("Make a new webhook secret? Senders using the old one are refused from now on.", "Rotate"))) return;
    try {
      await invoke("copy_keeper_hook_secret", { id: card.id, rotate: true });
      flashToast("New webhook secret copied");
    } catch (e) {
      uiAlert(`${e}`);
    }
  });
  return row;
}

async function callKeeperFlow(card) {
  const text = await uiTextPrompt(`Call ${card.name} — what should it do? Leave it empty to run it as its charter says.`, "", "Call");
  if (text == null) return;
  try {
    await invoke("call_keeper", { id: card.id, text });
    flashToast(text.trim() ? `${card.name} will get it at its next prompt` : `${card.name} runs at its next prompt`);
    refreshSessions();
  } catch (e) {
    uiAlert(`${e}`);
  }
}

function settleKeeperResult(id, r) {
  return invoke("settle_keeper_result", { id, call: r.callId, kind: r.kind, thing: r.thing }).then(syncKeepersView, (e) => uiAlert(`${e}`));
}

/// Answer a result that needs you: your words go to the keeper as a call
/// naming the result, and the result is marked handled.
async function answerKeeperResult(id, r) {
  const view = keeperViewById(id);
  if (!view) return;
  const about = `${r.did} ${r.thing}`.trim();
  const text = await uiTextPrompt(`${view.keeper.name} — ${about}${r.summary ? `\n${r.summary}` : ""}\n\nWhat should it do?`, "", "Send");
  if (text == null || !text.trim()) return;
  try {
    await invoke("call_keeper", { id, text: keeperAnswerText(r, text) });
    await settleKeeperResult(id, r);
    flashToast(`${view.keeper.name} will get it at its next prompt`);
    refreshSessions();
  } catch (e) {
    uiAlert(`${e}`);
  }
}

async function removeKeeperFlow(card, view) {
  const ok = await uiConfirm(
    `Remove ${card.name}? Its charter, notebook and calls are deleted and its session is stopped.`,
    "Remove"
  );
  if (!ok) return;
  const sid = card.rowId || view.keeper.sessionId;
  if (sid) await invoke("kill_session", { sessionId: sid }).catch(() => {});
  try {
    await invoke("remove_keeper", { id: card.id });
  } catch (e) {
    uiAlert(`${e}`);
  }
  refreshSessions();
}

let keeperHarness = null;
/// Per agent CLI: installed, models, what each autonomy level becomes.
async function keeperHarnessOptions() {
  if (!keeperHarness) keeperHarness = await invoke("keeper_harness_options");
  return keeperHarness;
}

/// The new-keeper picker: start from nothing (by hand, or with an agent
/// that designs it with you), or from a preset — searched, in sections.
/// Resolves `{ template }`, `{ assisted: <what you typed> }`, or null.
function pickKeeperTemplate() {
  return new Promise((resolve) => {
    const d = keeperDialog("New keeper", false);
    d.box.classList.add("keeper-picker");
    d.save.remove();
    let done = false;
    const finish = (pick) => {
      if (done) return;
      done = true;
      d.close();
      resolve(pick);
    };
    const card = (glyph, name, detail, level, run) => {
      const b = keeperEl("button", "keeper-tpl");
      b.type = "button";
      b.appendChild(keeperEl("span", "keeper-tpl-glyph", glyph));
      const text = keeperEl("span", "keeper-tpl-text");
      const head = keeperEl("span", "keeper-tpl-name", name);
      if (level) head.appendChild(keeperEl("span", "keeper-tpl-level", level));
      text.append(head, keeperEl("span", "keeper-tpl-detail", detail));
      b.appendChild(text);
      b.onclick = run;
      return b;
    };

    d.body.appendChild(keeperEl("div", "keeper-picker-head", "YOUR OWN"));
    const own = keeperEl("div", "keeper-tpl-grid");
    const assist = keeperEl("div", "keeper-assist hidden");
    const want = Object.assign(document.createElement("textarea"), { rows: 3, spellcheck: false, placeholder: "What should it do? e.g. every Friday, list the PRs I opened this week that nobody reviewed" });
    const go = keeperEl("button", "primary", "Design it with me");
    go.type = "button";
    go.onclick = () => finish({ assisted: want.value });
    want.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) go.click();
    });
    const foot = keeperEl("div", "keeper-assist-foot");
    foot.append(keeperEl("span", "hint", "A session opens and asks what it needs. Its proposal comes back here as a filled-in editor; nothing exists until you press Create."), go);
    assist.append(want, foot);
    const assisted = card("✦", "Assisted", "Say what you want in a sentence: an agent designs the keeper with you — wakes, charter, limits — and proposes it.", "", () => {
      assist.classList.toggle("hidden");
      assisted.classList.toggle("on", !assist.classList.contains("hidden"));
      if (!assist.classList.contains("hidden")) want.focus();
    });
    own.append(
      assisted,
      card("✎", "Manual", "An empty editor: you set what wakes it, how it runs and what its charter says.", "", () => finish({ template: "blank" })),
    );
    d.body.append(own, assist);

    const head = keeperEl("div", "keeper-picker-head");
    head.appendChild(keeperEl("span", "", "FROM A PRESET"));
    const search = Object.assign(document.createElement("input"), { type: "search", placeholder: "Search presets…", spellcheck: false });
    search.className = "keeper-picker-search";
    head.appendChild(search);
    d.body.appendChild(head);
    const list = keeperEl("div", "keeper-picker-list");
    const paint = () => {
      list.replaceChildren();
      const groups = keeperTemplatePicker(search.value);
      if (!groups.length) list.appendChild(keeperEl("p", "hint", "No preset matches — Assisted builds one from your own words."));
      for (const g of groups) {
        list.appendChild(keeperEl("div", "keeper-picker-group", g.label));
        const grid = keeperEl("div", "keeper-tpl-grid");
        for (const c of g.cards) grid.appendChild(card(c.glyph, c.label, c.detail, c.autonomy, () => finish({ template: c.id })));
        list.appendChild(grid);
      }
    };
    search.oninput = paint;
    paint();
    d.body.appendChild(list);
    d.onClose(() => finish(null));
    setTimeout(() => assisted.focus(), 0);
  });
}

/// Assisted: an ordinary session, first told to run the clash-automate skill
/// on what you typed. Its proposal opens the editor (Proposed keepers).
async function startAssistedKeeper(want) {
  const home = ws();
  const cur = state.sessions.find((x) => x.id === state.activeTab);
  const cwd = state.settings.defaultCwd || (cur && (cur.cwd || cur.project_path)) || state.homeDir || "";
  try {
    const sid = await invoke("create_new_session", { name: "New keeper", cwd, cols: 120, rows: 40, agent: baseAgent() });
    await invoke("queue_prompt", { sessionId: sid, text: assistedKeeperPrompt(want) });
    await refreshSessions();
    await openSession(sid, undefined, { home });
    flashToast("Designing your keeper — its proposal will show under KEEPERS");
  } catch (e) {
    uiAlert(`${e}`);
  }
}

// ── Proposed keepers and teams ──
// A session proposes one with `clash keeper propose` / `clash team propose`
// (the clash-automate skill), or asks for a team run with `clash team
// request`; it waits in <clash data>/proposals until you create (or start) it
// from its editor, pre-filled, or decline it. Nothing runs before.
// docs/keepers.md → Proposed by a session.

function proposalsOf(kind) {
  return (state.proposals || []).filter((p) => p.kind === kind);
}

function proposalName(p) {
  if (p.start) {
    const preset = (state.teamPresets || []).find((x) => x.id === p.start.preset);
    return `${(preset && preset.name) || p.start.preset} team`;
  }
  return (p.keeper && p.keeper.name) || (p.team && p.team.name) || "?";
}

/// Open a proposal in its editor; creating it removes the proposal.
async function reviewProposal(id) {
  const p = (state.proposals || []).find((x) => x.id === id);
  if (!p) return flashToast("That proposal is gone — created or declined already");
  if (p.kind === "team") {
    if (!state.teamPresets) await loadTeams();
    return editTeamFlow(p.team, { isNew: true, proposal: p });
  }
  if (p.kind === "start") return startTeamFlow(p.start.preset, { cwd: p.start.cwd, text: p.start.text, proposal: p });
  return editKeeperFlow({ keeper: { ...p.keeper, id: "" } }, { proposal: p });
}

async function declineProposal(p) {
  const what = p.kind === "start" ? `request to start the ${proposalName(p)}` : `proposed ${p.kind} “${proposalName(p)}”`;
  const ok = await uiConfirm(`Decline the ${what}? It is removed; ${p.by || "the session"} is not told.`, "Decline");
  if (!ok) return false;
  try {
    await invoke("remove_proposal", { id: p.id });
  } catch (e) {
    return uiAlert(`${e}`);
  }
  await syncKeepersView();
  flashToast(`Declined ${proposalName(p)}`);
  return true;
}

/// After the editor created it: the charter it proposed, then the proposal
/// goes.
async function proposalCreated(p, saved, charter) {
  try {
    if (p.kind === "keeper" && charter.trim()) await invoke("write_keeper_file", { id: saved.id, file: "charter.md", text: charter });
    await invoke("remove_proposal", { id: p.id });
  } catch (e) {
    uiAlert(`${saved.name || saved.id} was created, but: ${e}`);
  }
  await syncKeepersView();
}

/// A sidebar row per proposal of `kind`, above the section's own rows.
function appendProposalRows(out, kind) {
  for (const p of proposalsOf(kind)) {
    const row = keeperEl("div", "keeper-side-row proposal-row");
    const start = p.kind === "start";
    row.title = `${start ? "Asked" : "Proposed"} by ${p.by || "you"}${p.why ? ` — ${p.why}` : ""}\n${
      start ? "Click to start it; nothing runs until you do" : "Click to review it; nothing runs until you create it"
    }`;
    const mark = keeperEl("span", "proposal-mark");
    mark.innerHTML = svgIcon("bulb", 12);
    row.appendChild(mark);
    const text = keeperEl("span", "keeper-side-text");
    text.append(
      keeperEl("span", "keeper-side-name", proposalName(p)),
      keeperEl("span", "keeper-side-sub", `${start ? "asked" : "proposed"} by ${p.by || "you"} · ${agoWords(p.at)}`)
    );
    row.appendChild(text);
    row.appendChild(keeperEl("span", "proposal-chip", start ? "Start…" : "Review"));
    row.onclick = () => reviewProposal(p.id);
    row.oncontextmenu = (e) => {
      e.preventDefault();
      showContextMenu(e.clientX, e.clientY, [
        { label: start ? "Start…" : "Review…", icon: start ? "users" : "pencil", action: () => reviewProposal(p.id) },
        null,
        { label: "Decline…", icon: "x", danger: true, action: () => declineProposal(p) },
      ]);
    };
    out.appendChild(row);
  }
}

/// The top of an editor opened on a proposal: who proposed it and why, what
/// clash changed in it, and that nothing exists yet.
function proposalBanner(p, onDecline) {
  const box = keeperEl("div", "proposal-banner");
  const head = keeperEl("div", "proposal-banner-head");
  const mark = keeperEl("span", "proposal-mark");
  mark.innerHTML = svgIcon("bulb", 14);
  head.append(mark, keeperEl("b", "", `Proposed by ${p.by || "you"}`), keeperEl("span", "hint", agoWords(p.at)));
  head.appendChild(keeperEl("span", "spacer"));
  const decline = keeperEl("button", "act-btn small", "Decline…");
  decline.type = "button";
  decline.onclick = onDecline;
  head.appendChild(decline);
  box.appendChild(head);
  if (p.why) box.appendChild(keeperEl("p", "proposal-why", p.why));
  for (const n of p.notes || []) box.appendChild(keeperEl("p", "proposal-note", n));
  box.appendChild(
    keeperEl(
      "p",
      "hint",
      p.kind === "start"
        ? "Nothing has started. Check the folder and what the lead is asked, then start it."
        : "Nothing exists yet. Check every field — it runs as you leave it — then create it."
    )
  );
  return box;
}

async function newKeeperFlow() {
  const pick = await pickKeeperTemplate();
  if (!pick) return;
  if (pick.assisted !== undefined) return startAssistedKeeper(pick.assisted);
  newKeeperFromTemplate(pick.template);
}

/// The keeper editor filled in from the preset `id` (`KEEPER_TEMPLATES`).
function newKeeperFromTemplate(id) {
  const t = KEEPER_TEMPLATES.find((x) => x.id === id);
  editKeeperFlow({
    keeper: {
      id: "",
      name: t.name,
      agent: "",
      cwd: "",
      autonomy: t.autonomy || "",
      propose: !!t.propose,
      about: t.about || "",
      job: t.job || "",
      accepts: t.accepts || [],
      tell: t.tell || "",
      mayStart: !!t.mayStart,
      parallelStarts: t.parallelStarts || 0,
      startTeam: t.startTeam || "",
      mayReview: !!t.mayReview,
      mayClean: !!t.mayClean,
      skill: t.skill || "",
      // A preset may ship a wake switched off (a webhook nobody has set up yet).
      wakes: t.wakes.map((w) => ({ ...w, enabled: w.enabled !== false })),
    },
  }, { skillHints: t.skillHints || [] });
}

/// The skills an agent can run (`keeper_skills`), asked once per editor:
/// `fresh` starts a new cache, so a skill installed since shows up.
function keeperSkillCatalog(agent, fresh = false) {
  if (fresh || !keeperSkillCatalog.cache) keeperSkillCatalog.cache = new Map();
  const key = agent || baseAgent();
  if (!keeperSkillCatalog.cache.has(key))
    keeperSkillCatalog.cache.set(key, invoke("keeper_skills", { agent: key }).then((r) => (Array.isArray(r) ? r : []), () => []));
  return keeperSkillCatalog.cache.get(key);
}

/// A skill picker: none, the suggested ones, then clash's, yours, the
/// plugins' (model: `skillChoices`). With nothing picked, the suggestions
/// are one click away beneath it.
function keeperSkillPicker(current, catalog, hints, onPick, noneLabel) {
  const box = keeperEl("div", "keeper-skill-pick");
  const view = skillChoices(catalog, current, hints);
  const sel = document.createElement("select");
  sel.add(new Option(noneLabel || "No skill — it follows the prompt", "", false, !current));
  for (const g of view.groups) {
    const og = document.createElement("optgroup");
    og.label = g.label;
    for (const x of g.skills) {
      const opt = new Option(x.name, x.name, false, x.name === current);
      opt.title = x.description || "";
      og.appendChild(opt);
    }
    sel.appendChild(og);
  }
  const about = keeperEl("span", "hint keeper-skill-about");
  const describe = () => {
    const hit = (catalog || []).find((x) => x.name === sel.value);
    about.textContent = !sel.value ? "" : hit ? (hit.description || "").slice(0, 220) : "This agent has no such skill here — the call names it anyway.";
    about.classList.toggle("keeper-error-inline", !!sel.value && !hit);
  };
  sel.onchange = () => {
    onPick(sel.value);
    describe();
  };
  box.appendChild(sel);
  if (!current && view.suggested.length) {
    const sug = keeperEl("div", "keeper-skill-suggest");
    sug.appendChild(keeperEl("span", "hint", "A skill on this machine may fit:"));
    for (const name of view.suggested.slice(0, 4)) {
      const b = keeperEl("button", "keeper-chip-btn", `Use ${name}`);
      b.type = "button";
      b.onclick = () => {
        sel.value = name;
        sel.onchange();
        sug.remove();
      };
      sug.appendChild(b);
    }
    box.appendChild(sug);
  }
  box.appendChild(about);
  describe();
  return box;
}

/// A row of buttons, one lit: `items` = [{ id, label, title, disabled }].
function keeperSegmented(items, value, onPick) {
  const seg = keeperEl("div", "keeper-seg");
  for (const it of items) {
    const b = keeperEl("button", "keeper-seg-btn" + (it.id === value ? " on" : ""), it.label);
    b.type = "button";
    b.title = it.title || "";
    b.disabled = !!it.disabled;
    b.onclick = () => {
      for (const x of seg.children) x.classList.toggle("on", x === b);
      onPick(it.id);
    };
    seg.appendChild(b);
  }
  return seg;
}

/// A dialog shell shared by the editors: returns its parts and `close`.
function keeperDialog(titleText, wide = true) {
  const backdrop = document.createElement("div");
  backdrop.className = "dialog-backdrop";
  const box = keeperEl("div", "dialog-box keeper-dialog" + (wide ? " wide" : ""));
  box.appendChild(keeperEl("h3", "keeper-dialog-title", titleText));
  const body = keeperEl("div", "keeper-dialog-body");
  box.appendChild(body);
  // The footer stays put while the body scrolls, so Save is never off-screen.
  const foot = keeperEl("div", "keeper-dialog-foot");
  const err = keeperEl("p", "keeper-error hidden");
  const actions = keeperEl("div", "modal-actions");
  const cancel = keeperEl("button", "", "Cancel");
  const save = keeperEl("button", "primary", "Save");
  actions.append(cancel, save);
  foot.append(err, actions);
  box.appendChild(foot);
  backdrop.appendChild(box);
  hideBrowserWebviews();
  document.body.appendChild(backdrop);
  const onClosed = [];
  const close = () => {
    backdrop.remove();
    fitAll();
    for (const f of onClosed) f();
  };
  cancel.onclick = close;
  wireBackdropDismiss(backdrop, close);
  backdrop.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") close();
  });
  const fail = (msg) => {
    err.textContent = msg;
    err.classList.remove("hidden");
  };
  return { box, body, actions, save, close, fail, onClose: (f) => onClosed.push(f) };
}

function keeperSection(parent, title, hint) {
  const sec = keeperEl("div", "keeper-form-section");
  const head = keeperEl("div", "keeper-form-head");
  head.appendChild(keeperEl("b", "", title));
  if (hint) head.appendChild(keeperEl("span", "hint", hint));
  sec.appendChild(head);
  parent.appendChild(sec);
  return sec;
}

function keeperField(parent, label, control, hint) {
  const l = keeperEl("label", "keeper-field");
  l.appendChild(keeperEl("span", "keeper-field-label", label));
  l.appendChild(control);
  if (hint) l.appendChild(keeperEl("span", "keeper-field-hint hint", hint));
  parent.appendChild(l);
  return control;
}

/// The keeper editor: who, which agent and how freely, limits and outputs,
/// and its wakes. Every value that must be exact is a choice, and the
/// choices are the selected agent CLI's.
async function editKeeperFlow(view, opts = {}) {
  let harness;
  try {
    harness = await keeperHarnessOptions();
  } catch (e) {
    return uiAlert(`${e}`);
  }
  const settings = state.keeperSettings || (await invoke("get_keeper_settings"));
  const k = view.keeper;
  const firstInstalled = (harness.find((h) => h.installed) || harness[0]).agent;
  const form = {
    name: k.name || "",
    cwd: k.cwd || "",
    agent: k.agent || firstInstalled,
    model: k.model || "",
    autonomy: k.autonomy || k.permission || "",
    dailyCalls: k.dailyCalls || 0,
    keepCalls: k.keepCalls || 0,
    report: k.report || "",
    propose: !!k.propose,
    about: k.about || "",
    job: k.job || "",
    rules: [...(k.rules || [])],
    accepts: [...(k.accepts || [])],
    tell: k.tell || "",
    mayStart: !!k.mayStart,
    parallelStarts: k.parallelStarts || 0,
    startTeam: k.startTeam || "",
    mayReview: !!k.mayReview,
    mayClean: !!k.mayClean,
    skill: k.skill || "",
  };
  const hints = opts.skillHints || [];
  let catalog = await keeperSkillCatalog(form.agent, true);
  const optsFor = () => harness.find((h) => h.agent === form.agent) || harness[0];
  if (!form.autonomy) form.autonomy = optsFor().defaultAutonomy;
  form.autonomy = autonomyOf({ autonomy: form.autonomy });
  const drafts = (k.wakes || []).map(wakeDraft);
  const proposal = opts.proposal || null;
  const d = keeperDialog(k.id ? `Edit ${k.name}` : proposal ? `Review ${k.name}` : "New keeper");
  d.save.textContent = k.id ? "Save" : "Create";
  if (proposal)
    d.body.appendChild(
      proposalBanner(proposal, async () => {
        d.close();
        await declineProposal(proposal);
      })
    );
  // What the keeper will do, in one sentence, kept current as the form changes.
  const sentence = keeperEl("p", "keeper-sentence");
  d.body.appendChild(sentence);
  const resay = () => (sentence.textContent = keeperSentence(form, drafts, optsFor().label));
  d.body.addEventListener("input", () => setTimeout(resay, 0));
  d.body.addEventListener("change", () => setTimeout(resay, 0));
  d.body.addEventListener("click", () => setTimeout(resay, 0));

  const who = keeperSection(d.body, "Who it is", proposal ? "the charter below says what it may do" : "its charter is written from what you set here — edit it afterwards and it is yours");
  const name = keeperField(who, "Name", Object.assign(document.createElement("input"), { type: "text", value: form.name, placeholder: "CI watcher", spellcheck: false }));
  name.oninput = () => (form.name = name.value);
  const cwdRow = keeperEl("div", "input-with-btn");
  const cwd = Object.assign(document.createElement("input"), { type: "text", value: form.cwd, placeholder: "the folder it works in", spellcheck: false });
  cwd.oninput = () => (form.cwd = cwd.value);
  const browse = keeperEl("button", "icon-btn");
  browse.type = "button";
  browse.title = "Choose a folder";
  browse.innerHTML = svgIcon("folder", 14);
  browse.onclick = async () => {
    const picked = await pickDirectory(cwd.value, "Where the keeper works");
    if (picked) {
      cwd.value = picked;
      form.cwd = picked;
    }
  };
  cwdRow.append(cwd, browse);
  keeperField(who, "Works in", cwdRow, "its session starts here — pick the folder holding the repositories it looks at");
  const about = keeperField(
    who,
    "What it is for",
    Object.assign(document.createElement("input"), { type: "text", value: form.about, maxLength: 200, placeholder: "one line, e.g. “Watches CI on my PRs and says why a build broke”", spellcheck: true }),
    "other sessions read this line before calling it"
  );
  about.oninput = () => (form.about = about.value);
  const job = keeperField(
    who,
    "How it does its job",
    Object.assign(document.createElement("textarea"), { value: form.job, rows: 6, maxLength: 4000, placeholder: "1. Find …\n2. Check …\n3. Tell me …", spellcheck: true }),
    "steps written into its charter, so each wake only says what happened; optional"
  );
  job.classList.add("keeper-job");
  job.oninput = () => (form.job = job.value);
  const rules = keeperField(
    who,
    "Standing rules",
    Object.assign(document.createElement("textarea"), { value: form.rules.join("\n"), rows: 3, placeholder: "Never review a draft.\nSkip pull requests opened by bots.", spellcheck: true }),
    "one a line, at most 30; always in its charter, edited or not. It may propose one, which you accept on its Charter & notebook tab"
  );
  rules.classList.add("keeper-job", "keeper-rules-field");
  rules.oninput = () => (form.rules = rulesFromText(rules.value));

  const harnessSec = keeperSection(d.body, "How it runs", "which agent, which model, and how freely it may act");
  const agentSlot = keeperEl("div");
  const modelSlot = keeperEl("div");
  const autoSlot = keeperEl("div");
  harnessSec.append(agentSlot, modelSlot, autoSlot);
  const paintHarness = () => {
    const o = optsFor();
    agentSlot.innerHTML = "";
    keeperField(
      agentSlot,
      "Agent CLI",
      keeperSegmented(
        harness.map((h) => ({ id: h.agent, label: h.label, disabled: !h.installed && h.agent !== form.agent, title: h.installed ? "" : `${h.label} is not installed on this machine` })),
        form.agent,
        async (id) => {
          form.agent = id;
          if (!optsFor().models.some((m) => m.value === form.model)) form.model = "";
          paintHarness();
          // Skills are per agent: the pickers below offer the new agent's.
          catalog = await keeperSkillCatalog(id);
          paintWakes();
          paintCallSkill();
        }
      )
    );
    modelSlot.innerHTML = "";
    const choices = keeperModelChoices(o);
    const all = modelGroups(choices, form.model, "");
    const pick = modelPickerEl({ models: choices, value: form.model, onPick: (v) => (form.model = v) });
    keeperField(modelSlot, "Model", pick, all.catalog ? `clash's presets, then every model ${o.label} lists, by provider — type to filter` : "the models clash offers for this agent");
    autoSlot.innerHTML = "";
    const native = keeperEl("div", "keeper-native");
    const showNative = () => {
      const a = o.autonomy.find((x) => x.level === form.autonomy) || o.autonomy[0];
      native.innerHTML = "";
      native.appendChild(keeperEl("span", "", a.detail));
      const code = keeperEl("code", a.exact ? "" : "approx", a.exact ? `${o.label}: ${a.native}` : `≈ ${o.label} has no exact match — runs ${a.native}`);
      native.appendChild(code);
    };
    keeperField(
      autoSlot,
      "Autonomy",
      keeperSegmented(
        o.autonomy.map((a) => ({
          id: a.level,
          label: `${a.label}${a.exact ? "" : " ≈"}${a.level === o.defaultAutonomy ? " ★" : ""}`,
          title: `${a.detail}\n${a.exact ? "" : "≈ nearest safer mode: "}${a.native}${a.level === o.defaultAutonomy ? "\n★ the default for this agent" : ""}`,
        })),
        form.autonomy,
        (id) => {
          form.autonomy = id;
          showNative();
        }
      )
    );
    autoSlot.appendChild(native);
    showNative();
  };
  paintHarness();

  const wakesSec = keeperSection(d.body, "When it wakes", "besides these, you can always call it yourself (▶ Call… on its page)");
  const wakesBox = keeperEl("div", "keeper-wake-list");
  wakesSec.appendChild(wakesBox);
  const paintWakes = () => {
    wakesBox.innerHTML = "";
    if (!drafts.length) wakesBox.appendChild(keeperEl("p", "hint", "No wakes — it works only when you (or a session) call it."));
    drafts.forEach((dr, i) =>
      wakesBox.appendChild(
        wakeEditor(
          dr,
          () => {
            drafts.splice(i, 1);
            paintWakes();
          },
          paintWakes,
          settings,
          { catalog, hints }
        )
      )
    );
    const needs = connHintsEl(keeperConnNeeds(drafts, form.report), { backdrop: d.box.parentElement, repaint: paintWakes });
    if (needs) wakesBox.appendChild(needs);
  };
  const addWake = keeperEl("button", "keeper-add-wake", "＋ Add a wake");
  addWake.type = "button";
  addWake.onclick = () => {
    drafts.push(wakeDraft(null));
    paintWakes();
  };
  wakesSec.appendChild(addWake);
  const limit = keeperPresetSelect(DAILY_LIMITS, form.dailyCalls, (n) => dailyLimitWords(n, settings), (n) => (form.dailyCalls = n));
  keeperField(wakesSec, "At most", limit, "a safety limit on its wakes: past it, a call is skipped and recorded. Calls you make yourself never count");
  const keep = keeperPresetSelect(KEEP_PRESETS, form.keepCalls, (n) => (n ? `its last ${n} calls` : `the shared number (${settings.keepCalls} calls)`), (n) => (form.keepCalls = n));
  keeperField(wakesSec, "Keeps", keep, "how far back its page goes: older calls, with what each did, are dropped. One that wakes every few minutes fills this within a day");

  const out = keeperSection(d.body, "Where its answers go", "");
  const reportSel = document.createElement("select");
  const reportChoices = keeperReportChoices(settings, form.report);
  const isSlackChannel = isSlackChannelReport;
  const reportNow = reportChoices.some((c) => c.id === form.report) ? form.report : isSlackChannel(form.report) ? form.report : "";
  for (const c of reportChoices) {
    const opt = new Option(c.label + (c.disabled ? " — not set up" : ""), c.id, false, c.id === reportNow);
    opt.disabled = !!c.disabled;
    opt.title = c.title || "";
    reportSel.add(opt);
  }
  const slackCh = Object.assign(document.createElement("input"), {
    type: "text",
    placeholder: "channel, e.g. team-ci",
    value: isSlackChannel(form.report) ? form.report.slice(6) : "",
    spellcheck: false,
  });
  const reportRow = keeperEl("div", "input-with-btn");
  reportRow.append(reportSel, slackCh);
  const reportHint = keeperEl("span", "");
  const syncReport = () => {
    slackCh.classList.toggle("hidden", !isSlackChannel(reportSel.value));
    const c = reportChoices.find((x) => x.id === reportSel.value);
    reportHint.textContent = (c && c.title) || "";
  };
  reportSel.onchange = () => {
    form.report = reportSel.value;
    syncReport();
    paintWakes();
  };
  keeperField(out, "Answers go to", reportRow, "for its scheduled calls, signals and your calls. A question asked on GitHub, a ticket or in Slack is always answered right there");
  const reportBox = keeperEl("div", "keeper-native");
  reportBox.appendChild(reportHint);
  out.appendChild(reportBox);
  syncReport();
  const propose = keeperEl("label", "keeper-propose");
  propose.innerHTML =
    `<input type="checkbox" ${form.propose ? "checked" : ""}/>` +
    "<span><b>Can suggest work</b> — when it finds something worth doing, it files a workflow item. " +
    "clash creates it as a <i>draft</i> marked “proposed by” this keeper and starts nothing; you read it, then start or remove it. " +
    "At most 5 a day, listed under Workflows and on its page.</span>";
  propose.querySelector("input").onchange = (e) => (form.propose = e.target.checked);
  out.appendChild(propose);

  // Optional, and rarely needed by a keeper that only reports: folded until used.
  const busOpen = !!(form.accepts.length || form.tell || form.mayStart || form.mayReview || form.mayClean || form.skill || opts.focus === "bus");
  const busWrap = document.createElement("details");
  busWrap.className = "keeper-more";
  busWrap.open = busOpen;
  const busSum = document.createElement("summary");
  busSum.innerHTML = "<b>Working with other sessions</b> <span class='hint'>optional — let sessions call it, and let it message or start sessions</span>";
  busWrap.appendChild(busSum);
  d.body.appendChild(busWrap);
  const bus = keeperEl("div", "keeper-form-section");
  busWrap.appendChild(bus);
  const accepts = keeperEl("div", "keeper-seg multi");
  for (const a of KEEPER_ACCEPTS) {
    const b = keeperEl("button", "keeper-seg-btn" + (form.accepts.includes(a.id) ? " on" : ""), a.label);
    b.type = "button";
    b.title = a.detail;
    b.onclick = () => {
      form.accepts = form.accepts.includes(a.id) ? form.accepts.filter((x) => x !== a.id) : [...form.accepts, a.id];
      b.classList.toggle("on", form.accepts.includes(a.id));
    };
    accepts.appendChild(b);
  }
  keeperField(bus, "Who else may call it", accepts, "you always can. A session calls it with `clash keeper call` (the clash-keepers skill teaches agents how), and the answer goes back to that session");
  const callSkillSlot = keeperEl("div");
  bus.appendChild(callSkillSlot);
  const paintCallSkill = () => {
    callSkillSlot.innerHTML = "";
    keeperField(
      callSkillSlot,
      "Calls run the skill",
      keeperSkillPicker(form.skill, catalog, hints, (v) => (form.skill = v), "No skill — it follows the request"),
      "for calls from you and from sessions; each wake picks its own above"
    );
  };
  paintCallSkill();
  const tellHint = keeperEl("span", "");
  const tellSeg = keeperSegmented(
    KEEPER_TELL.map((t) => ({ id: t.id, label: t.label, title: t.detail })),
    form.tell,
    (id) => {
      form.tell = id;
      tellHint.textContent = KEEPER_TELL.find((t) => t.id === id).detail;
    }
  );
  tellHint.textContent = KEEPER_TELL.find((t) => t.id === form.tell).detail;
  keeperField(bus, "May message", tellSeg, "it can type a follow-up into these sessions, marked as coming from it");
  const tellBox = keeperEl("div", "keeper-native");
  tellBox.appendChild(tellHint);
  bus.appendChild(tellBox);
  const startRow = keeperEl("div", "keeper-start-row");
  const startOn = keeperEl("label", "keeper-propose");
  startOn.innerHTML =
    `<input type="checkbox" ${form.mayStart ? "checked" : ""}/>` +
    "<span><b>May start sessions</b> — for one job each (a review, a fix), with its agent and model, never freer than <i>Auto</i>. They appear under it in the sidebar and approve no workflow step.</span>";
  const starts = keeperPresetSelect(STARTS_PRESETS, form.parallelStarts || 3, startsLimitWords, (n) => (form.parallelStarts = n));
  starts.disabled = !form.mayStart;
  const startTeam = keeperStartTeamSelect(form);
  startOn.querySelector("input").onchange = (e) => {
    form.mayStart = e.target.checked;
    starts.disabled = !form.mayStart;
    if (startTeam) startTeam.disabled = !form.mayStart;
  };
  startRow.append(startOn, starts);
  if (startTeam) startRow.appendChild(startTeam);
  bus.appendChild(startRow);
  const reviewOn = keeperEl("label", "keeper-propose");
  reviewOn.innerHTML =
    `<input type="checkbox" ${form.mayReview ? "checked" : ""}/>` +
    "<span><b>May post pull-request reviews</b> — line comments and a verdict (approve or request changes), by itself and from the sessions it starts, without asking you. Claude Code only; it merges and closes nothing.</span>";
  reviewOn.querySelector("input").onchange = (e) => {
    form.mayReview = e.target.checked;
    resay();
  };
  bus.appendChild(reviewOn);
  const cleanOn = keeperEl("label", "keeper-propose");
  cleanOn.innerHTML =
    `<input type="checkbox" ${form.mayClean ? "checked" : ""}/>` +
    "<span><b>May delete files to free disk space</b> — what its steps name: build output, caches, unused worktrees, Docker leftovers. Its charter then says so, and on Claude Code the tools' own cleaners (cargo clean, docker … prune, clash worktrees clean) run without asking. Never a Docker volume.</span>";
  cleanOn.querySelector("input").onchange = (e) => {
    form.mayClean = e.target.checked;
    resay();
  };
  bus.appendChild(cleanOn);
  paintWakes();
  resay();
  // A proposal carries its charter: what it is for, its steps, what it never
  // does — the part worth reading most closely.
  let charter = null;
  if (proposal) {
    const sec = keeperSection(d.body, "Charter", "named in every call; edit it freely");
    charter = Object.assign(document.createElement("textarea"), { className: "proposal-charter", value: proposal.charter || "", spellcheck: true, rows: 12 });
    sec.appendChild(charter);
  }

  d.save.onclick = () =>
    busyButton(d.save, async () => {
      const wakes = [];
      for (const dr of drafts) {
        const r = wakeFromDraft(dr);
        if (r.error) return d.fail(r.error);
        wakes.push(r.wake);
      }
      const callSkill = cleanSkill(form.skill);
      if (callSkill.error) return d.fail(callSkill.error);
      let report = reportSel.value;
      if (isSlackChannel(report)) {
        const ch = slackCh.value.trim().replace(/^#/, "");
        if (!/^[A-Za-z0-9._-]{1,80}$/.test(ch)) return d.fail("Name the Slack channel its replies go to");
        report = `slack:${ch}`;
      }
      try {
        const saved = await invoke("save_keeper", {
          keeper: { ...k, name: form.name, cwd: form.cwd, agent: form.agent, model: form.model, autonomy: form.autonomy, dailyCalls: form.dailyCalls, keepCalls: form.keepCalls, report, propose: form.propose,
            about: form.about, job: form.job, rules: form.rules, accepts: form.accepts, tell: form.tell, mayStart: form.mayStart, parallelStarts: form.mayStart ? form.parallelStarts || 3 : form.parallelStarts, startTeam: form.startTeam, mayReview: form.mayReview, mayClean: form.mayClean, skill: callSkill.skill, wakes },
        });
        d.close();
        flashToast(k.id ? `${saved.name} saved` : `${saved.name} created — its charter says what it may do`);
        if (proposal) await proposalCreated(proposal, saved, charter.value);
        if (opts.onSaved) opts.onSaved(saved);
        await syncKeepersView();
        if (!k.id) openKeeperTab(saved.id);
      } catch (e) {
        d.fail(`${e}`);
      }
    });
  const focus = opts.focus === "harness" ? autoSlot.querySelector(".keeper-seg-btn.on") : opts.focus === "bus" ? accepts.querySelector("button") : opts.focus === "about" ? about : name;
  if (opts.focus === "bus") setTimeout(() => busWrap.scrollIntoView({ block: "start" }), 0);
  setTimeout(() => focus && focus.focus(), 0);
}

/// Edit (or add, `index` -1) one wake from the keeper's page.
async function editOneWake(view, index) {
  const settings = state.keeperSettings || {};
  const k = view.keeper;
  const draft = wakeDraft(index >= 0 ? k.wakes[index] : null);
  const catalog = await keeperSkillCatalog(k.agent, true);
  const d = keeperDialog(index >= 0 ? `${k.name} — wake` : `${k.name} — new wake`);
  const slot = keeperEl("div");
  d.body.appendChild(slot);
  const paint = () => {
    slot.innerHTML = "";
    slot.appendChild(wakeEditor(draft, null, paint, settings, { catalog }));
  };
  paint();
  if (index >= 0) {
    const del = keeperEl("button", "danger", "Remove this wake");
    del.onclick = async () => {
      d.close();
      await saveKeeperPatch(view, { wakes: k.wakes.filter((_, i) => i !== index) }, "Wake removed");
    };
    d.actions.insertBefore(del, d.actions.firstChild);
  }
  d.save.onclick = () =>
    busyButton(d.save, async () => {
      const r = wakeFromDraft(draft);
      if (r.error) return d.fail(r.error);
      const wakes = index >= 0 ? k.wakes.map((w, i) => (i === index ? r.wake : w)) : [...k.wakes, r.wake];
      d.close();
      await saveKeeperPatch(view, { wakes });
    });
}

/// Workflow projects and items, for the signal wake's pickers.
function keeperWorkflowScopes() {
  const projects = [...new Set((state.workflows || []).map((i) => i.project))].sort();
  return { projects, items: (p) => (state.workflows || []).filter((i) => i.project === p) };
}

/// owner/repo of every repository a workflow PR lives in, for suggestions.
function keeperKnownRepos() {
  const out = new Set();
  for (const it of state.workflows || []) {
    for (const n of Object.values(it.prNames || {})) out.add(n.repo);
  }
  return [...out].sort();
}

/// Folders sessions work in, for a hook wake's "under…" choice.
function keeperKnownFolders() {
  const out = new Set();
  for (const s of state.sessions || []) if (s.cwd && !s.keeper) out.add(s.cwd.replace(/\/+$/, ""));
  return [...out].sort().slice(0, 15);
}

/// One wake row. `repaint` redraws (a kind change swaps the fields).
/// One wake in the editor. `skills` = { catalog, hints } for its skill picker.
function wakeEditor(d, remove, repaint, settings = {}, skills = {}) {
  const row = keeperEl("div", "keeper-wake-edit");
  const line = keeperEl("div", "keeper-wake-line");
  const kind = document.createElement("select");
  // A webhook wake is offered only while keeper webhooks are on; a stored one stays listed.
  for (const k of KEEPER_KINDS) if (k.id !== "webhook" || settings.webhooks || d.kind === "webhook") kind.add(new Option(k.label, k.id, false, k.id === d.kind));
  kind.onchange = () => {
    d.kind = kind.value;
    repaint();
  };
  line.appendChild(kind);
  const sel = (options, value, onChange, title = "") => {
    const s = document.createElement("select");
    for (const [v, label] of options) s.add(new Option(label, v, false, v === value));
    s.title = title;
    s.onchange = () => onChange(s.value);
    line.appendChild(s);
    return s;
  };
  // How often a GitHub or tracker wake is polled.
  const pollSel = () => {
    const values = POLL_PRESETS.includes(Number(d.poll)) ? POLL_PRESETS : [...POLL_PRESETS, Number(d.poll)].sort((a, b) => a - b);
    sel(values.map((m) => [String(m), `looks every ${m} min`]), String(d.poll), (v) => (d.poll = Number(v)), "How often clash asks GitHub or the tracker. Each look is an API call or two, counted against your account's hourly limit");
  };
  const text = (value, placeholder, onInput, title = "", list = null) => {
    const i = Object.assign(document.createElement("input"), { type: "text", value: value || "", placeholder, spellcheck: false, title });
    if (list) {
      const id = `keeper-dl-${Math.random().toString(36).slice(2)}`;
      const dl = document.createElement("datalist");
      dl.id = id;
      for (const v of list) dl.appendChild(new Option(v, v));
      line.appendChild(dl);
      i.setAttribute("list", id);
    }
    i.oninput = () => onInput(i.value);
    line.appendChild(i);
    return i;
  };
  let schedule = null; // a daily wake's time panel and days, below the line
  if (d.kind === "daily") {
    // A time is two picks (hour, then minute) — never typed, so never mistyped.
    const at = keeperEl("button", "keeper-time-btn");
    at.type = "button";
    at.title = "When it wakes (local time)";
    const panel = keeperEl("div", "keeper-time-panel");
    panel.hidden = true;
    const paintTime = () => {
      const g = timeGrid(d.at);
      at.innerHTML = `${svgIcon("clock", 13)}<span>${g.label}</span>`;
      at.classList.toggle("open", !panel.hidden);
      panel.innerHTML = "";
      for (const [title, part, cells] of [["Hour", "h", g.hours], ["Minute", "m", g.minutes]]) {
        panel.appendChild(keeperEl("span", "keeper-time-label", title));
        const grid = keeperEl("div", `keeper-time-grid ${part === "h" ? "hours" : "minutes"}`);
        for (const c of cells) {
          const b = keeperEl("button", "keeper-time-cell" + (c.on ? " on" : ""), c.label);
          b.type = "button";
          b.onclick = () => {
            d.at = withTime(d.at, part, c.v);
            if (part === "m") panel.hidden = true;
            paintTime();
          };
          grid.appendChild(b);
        }
        panel.appendChild(grid);
      }
    };
    at.onclick = () => {
      panel.hidden = !panel.hidden;
      paintTime();
    };
    paintTime();
    line.appendChild(at);
    // Days: the editor's segmented control, the named sets beside it.
    const days = keeperEl("div", "keeper-schedule");
    const paintDays = () => {
      days.innerHTML = "";
      const seg = keeperEl("div", "keeper-seg multi keeper-days");
      for (const day of KEEPER_DAYS) {
        const b = keeperEl("button", "keeper-seg-btn" + (d.days.includes(day) ? " on" : ""), day[0].toUpperCase() + day.slice(1));
        b.type = "button";
        b.onclick = () => {
          d.days = d.days.includes(day) ? d.days.filter((x) => x !== day) : KEEPER_DAYS.filter((x) => x === day || d.days.includes(x));
          paintDays();
        };
        seg.appendChild(b);
      }
      const presets = keeperSegmented(DAY_PRESETS.map((p) => ({ id: p.id, label: p.label })), dayPresetOf(d.days), (id) => {
        d.days = [...DAY_PRESETS.find((p) => p.id === id).days];
        paintDays();
      });
      presets.classList.add("keeper-day-presets");
      days.append(seg, presets);
    };
    paintDays();
    schedule = { el: days, panel };
  } else if (d.kind === "every") {
    const values = EVERY_PRESETS.includes(Number(d.minutes)) ? EVERY_PRESETS : [...EVERY_PRESETS, Number(d.minutes)].sort((a, b) => a - b);
    sel(values.map((m) => [String(m), `every ${minutesLabel(m)}`]), String(d.minutes), (v) => (d.minutes = Number(v)));
  } else if (d.kind === "signal") {
    sel(KEEPER_SIGNALS.map((s) => [s.id, s.label]), d.signal, (v) => {
      d.signal = v;
      if (v === "session-errored") d.item = "";
      repaint();
    });
    if (d.signal !== "session-errored") {
      const scopes = keeperWorkflowScopes();
      const projects = scopes.projects.includes(d.project) || !d.project ? scopes.projects : [...scopes.projects, d.project];
      sel([["", "any project"], ...projects.map((p) => [p, p])], d.project, (v) => {
        d.project = v;
        d.item = "";
        repaint();
      }, "Only items of this workflow project");
      if (d.project) {
        const items = scopes.items(d.project).map((i) => [`${i.project}/${i.slug}`, i.meta.title || i.slug]);
        if (d.item && !items.some(([v]) => v === d.item)) items.push([d.item, d.item]);
        sel([["", "any item"], ...items], d.item, (v) => (d.item = v), "Only this item");
      }
    }
  } else if (d.kind === "github") {
    pollSel();
    text(d.repos, "owner/repo, owner/other", (v) => (d.repos = v), "Comments saying /keeper <its id> on issues and PRs here wake it", keeperKnownRepos());
    text(d.from, "only you", (v) => (d.from = v), "GitHub logins who may call it (empty = only the account gh is signed in as)");
  } else if (d.kind === "github-notifications") {
    pollSel();
    text(d.repos, "any repository", (v) => (d.repos = v), "Only notifications from these repositories (owner/repo); empty = any", keeperKnownRepos());
    // The reasons, below the line: none picked is any.
    const reasons = keeperEl("div", "keeper-schedule");
    const paintReasons = () => {
      reasons.innerHTML = "";
      const seg = keeperEl("div", "keeper-seg multi keeper-reasons");
      seg.title = "Only notifications for these reasons; none = any";
      for (const r of notificationReasonChoices(d.reasons)) {
        const b = keeperEl("button", "keeper-seg-btn" + (d.reasons.includes(r.id) ? " on" : ""), r.label);
        b.type = "button";
        if (r.title) b.title = r.title;
        b.onclick = () => {
          d.reasons = d.reasons.includes(r.id) ? d.reasons.filter((x) => x !== r.id) : [...d.reasons, r.id];
          paintReasons();
        };
        seg.appendChild(b);
      }
      reasons.appendChild(seg);
    };
    paintReasons();
    schedule = { el: reasons };
  } else if (d.kind === "tracker") {
    const trackers = settings.trackers || [];
    const names = { linear: "Linear", jira: "Jira" };
    if (!trackers.length) {
      line.appendChild(keeperEl("span", "keeper-error-inline", "No tracker is set up — Settings › Connections"));
    } else {
      if (!trackers.includes(d.tracker)) d.tracker = trackers[0];
      sel(trackers.map((t) => [t, names[t] || t]), d.tracker, (v) => (d.tracker = v));
      pollSel();
      text(d.label, "label", (v) => (d.label = v), "An issue that newly carries this label wakes it; the reply goes on the issue");
    }
  } else if (d.kind === "slack") {
    const values = SLACK_PRESETS.includes(Number(d.every)) ? SLACK_PRESETS : [...SLACK_PRESETS, Number(d.every)].sort((a, b) => a - b);
    sel(values.map((m) => [String(m), `every ${minutesLabel(m)}`]), String(d.every), (v) => (d.every = Number(v)));
    text(d.channels, "channels: team-ci, releases", (v) => (d.channels = v), "Channels where it answers messages meant for it; empty = none when an app is picked below");
    text(d.from, "anyone", (v) => (d.from = v), "Only messages from these people (names as Slack shows them); empty = anyone mentioning it");
    // The apps, below the line: what they send you is read, never answered.
    const apps = keeperEl("div", "keeper-schedule");
    const paintApps = () => {
      apps.innerHTML = "";
      apps.appendChild(keeperEl("span", "hint", "Read what these apps send you:"));
      const seg = keeperEl("div", "keeper-seg multi keeper-reasons");
      seg.title = "Their direct messages to you and their mentions of you, read with its Slack tools and never answered";
      for (const a of KEEPER_SLACK_APPS) {
        const b = keeperEl("button", "keeper-seg-btn" + (d.apps.includes(a.id) ? " on" : ""), a.label);
        b.type = "button";
        b.onclick = () => {
          d.apps = d.apps.includes(a.id) ? d.apps.filter((x) => x !== a.id) : [...d.apps, a.id];
          paintApps();
        };
        seg.appendChild(b);
      }
      apps.appendChild(seg);
    };
    paintApps();
    schedule = { el: apps };
  } else if (d.kind === "hook") {
    sel(KEEPER_HOOK_EVENTS.map((e) => [e.id, `a session ${e.label}`]), d.event, (v) => {
      d.event = v;
      if (v !== "tool-failed") d.tool = "";
      repaint();
    });
    if (d.event === "tool-failed") sel(HOOK_TOOLS.map((t) => [t, t ? `${t} fails` : "any tool"]), d.tool, (v) => (d.tool = v), "Only when this tool fails");
    const folders = keeperKnownFolders();
    if (d.cwd && !folders.includes(d.cwd)) folders.push(d.cwd);
    sel(
      [["", "anywhere"], ...folders.map((f) => [f, `under ${f.replace(/^\/Users\/[^/]+/, "~")}`]), ["__pick", "Choose a folder…"]],
      d.cwd,
      async (v) => {
        if (v === "__pick") {
          const picked = await pickDirectory(d.cwd, "Sessions working under this folder");
          if (picked) d.cwd = picked.replace(/\/+$/, "");
          repaint();
        } else d.cwd = v;
      },
      "Only sessions working under this folder"
    );
  } else {
    line.appendChild(
      keeperEl(
        "span",
        "hint",
        !settings.webhooks
          ? "never fires: keeper webhooks are off (Settings › Keepers)"
          : settings.remoteOn
            ? "a signed POST to its address — on its page once saved"
            : "needs the remote page on (Settings › Remote access) to be reachable"
      )
    );
  }
  const on = keeperEl("label", "keeper-switch mini");
  on.title = "On / off";
  on.innerHTML = `<input type="checkbox" ${d.enabled ? "checked" : ""}/><span class="keeper-switch-track"></span>`;
  on.querySelector("input").onchange = (e) => (d.enabled = e.target.checked);
  // The switch and × sit apart from the fields, so a wrapping line never strands them.
  const tools = keeperEl("div", "keeper-wake-tools");
  tools.appendChild(on);
  if (remove) {
    const x = keeperEl("button", "icon-btn mini danger");
    x.type = "button";
    x.innerHTML = svgIcon("x", 12);
    x.title = "Remove this wake";
    x.onclick = remove;
    tools.appendChild(x);
  }
  const head = keeperEl("div", "keeper-wake-head");
  head.append(line, tools);
  row.appendChild(head);
  const kindInfo = KEEPER_KINDS.find((x) => x.id === d.kind);
  if (kindInfo && kindInfo.detail) row.appendChild(keeperEl("p", "hint keeper-wake-detail", kindInfo.detail));
  if (schedule) row.append(...[schedule.panel, schedule.el].filter(Boolean));
  if (d.kind === "slack")
    row.appendChild(
      keeperEl(
        "p",
        "hint",
        !String(d.channels || "").trim()
          ? "It reads Slack with its own tools (a Slack MCP or the browser) and answers nothing there; what it does comes from its charter and this prompt."
          : settings.slackBy === "webhook"
            ? "It checks Slack with its own tools; its answers go through clash's Slack webhook."
            : `It checks Slack and answers there with its own tools${settings.slackSkill ? ` (${settings.slackSkill})` : " (a Slack MCP or the browser)"}.`
      )
    );
  if (d.kind === "hook")
    row.appendChild(
      keeperEl("p", "hint", "Claude Code sessions only, never a keeper's own. At most once per session every 5 minutes; what happened, and in which session, is added to the call.")
    );
  const prompt = document.createElement("textarea");
  prompt.rows = 3;
  const placeholder = () =>
    d.skill
      ? `What to hand ${d.skill} (optional) — e.g. a URL, “Depth: deep”, what to focus on`
      : d.kind === "daily" || d.kind === "every"
        ? "What it does when this wakes it"
        : "What it does with it (what happened, and who asked, is added)";
  const skillRow = keeperEl("div", "keeper-wake-skill");
  skillRow.appendChild(keeperEl("span", "keeper-field-label", "Runs"));
  skillRow.appendChild(
    keeperSkillPicker(d.skill, skills.catalog || [], skills.hints || [], (v) => {
      d.skill = v;
      prompt.placeholder = placeholder();
    })
  );
  row.appendChild(skillRow);
  prompt.placeholder = placeholder();
  prompt.value = d.prompt;
  prompt.oninput = () => (d.prompt = prompt.value);
  row.appendChild(prompt);
  return row;
}

/// The harness the skills viewer last showed — per window, so switching
/// skills keeps the comparison the reader is making.
let skillsViewerAgent = "";

/// ☰ Skills: one row per skill with a chip per agent CLI (model:
/// skills-view.js), and a viewer that switches between the harnesses' copies
/// and marks what clash wrote for the selected one only.
async function buildSkillsView(el, selectName) {
  el.classList.add("skills-view");
  el.innerHTML = loaderMarkup("Reading the skills…", { rows: 4 });
  let skills = [];
  let skillsVersion = "";
  try {
    skills = await invoke("list_skills");
    skillsVersion = (await invoke("get_skills_plan").catch(() => null))?.version || "";
  } catch (e) {
    el.innerHTML = `<h4>SKILLS</h4><p class='hint'>failed: ${escapeHtml(e)}</p>`;
    return;
  }
  el.innerHTML = "";
  const wrap = document.createElement("div");
  wrap.className = "skills-wrap";
  const list = document.createElement("div");
  list.className = "skills-list";
  const content = document.createElement("div");
  content.className = "skills-content";
  wrap.append(list, content);
  el.appendChild(wrap);

  if (!skills.length) {
    content.innerHTML =
      "<p class='hint'>no skills found — clash installs its own (clash-workflow, …) at startup</p>";
    return;
  }

  const chipsHtml = (skill) =>
    skillChips(skill)
      .map(
        (c) =>
          `<span class="skills-chip st-${c.state}" title="${escapeHtml(c.title)}">${c.short}${
            c.glyph ? ` ${c.glyph}` : ""
          }</span>`
      )
      .join("");

  let activeRow = null;
  const show = async (skill, row) => {
    if (activeRow) activeRow.classList.remove("active");
    activeRow = row;
    row.classList.add("active");
    const { agents, pick } = skillViewerChoice(skill, skillsViewerAgent);
    if (!pick) {
      content.innerHTML = "<p class='hint'>not installed for any agent CLI yet — clash installs it at the next start</p>";
      return;
    }
    content.innerHTML = loaderMarkup("Reading the skill…");
    let doc;
    try {
      doc = await invoke("get_skill", { name: skill.name, agent: pick });
    } catch (e) {
      content.innerHTML = `<p class='hint'>failed: ${escapeHtml(e)}</p>`;
      return;
    }
    const copy = (skill.copies || []).find((c) => c.agent === pick) || {};
    const tools = document.createElement("div");
    tools.className = "wf-doc-tools";
    if (agents.length > 1) {
      const sw = document.createElement("div");
      sw.className = "skills-switch";
      for (const h of agentList().filter((x) => agents.includes(x.id))) {
        const b = document.createElement("button");
        b.className = `icon-btn${h.id === pick ? " active" : ""}`;
        b.textContent = h.short;
        b.title = `Show the ${h.label} copy`;
        b.onclick = () => {
          skillsViewerAgent = h.id;
          show(skill, row);
        };
        sw.appendChild(b);
      }
      tools.appendChild(sw);
    }
    if (skill.managed) {
      const note = document.createElement("span");
      note.className = "skills-managed-note";
      const v = skillsVersion ? ` (v${skillsVersion})` : "";
      note.textContent =
        copy.state === "current"
          ? `managed by clash${v} — rendered for this agent CLI; updates are applied at startup`
          : copy.state === "outdated"
            ? `managed by clash${v} — an older rendering; refreshed at the next start`
            : `managed by clash${v} — hand-edited; the startup popup (or your Skill-updates policy) decides what happens`;
      tools.appendChild(note);
    }
    const open = document.createElement("button");
    open.className = "icon-btn wide";
    open.innerHTML = `${svgIcon("pencil", 12)}<span>Open in editor</span>`;
    open.onclick = (ev) => openScratchInEditor({ path: doc.path, title: skill.name }, ev.clientX, ev.clientY);
    tools.appendChild(open);
    // The frontmatter is the skill's identity card, not its first heading:
    // rendered as markdown it came out as one giant bold paragraph of YAML.
    const { name: fmName, description: fmDesc, body } = skillFrontmatter(doc.text);
    const head = document.createElement("div");
    head.className = "skills-head";
    const h = document.createElement("h2");
    h.textContent = fmName || skill.name;
    h.insertAdjacentHTML("beforeend", chipsHtml(skill));
    head.appendChild(h);
    if (fmDesc) {
      const d = document.createElement("p");
      d.className = "skills-head-desc";
      d.textContent = fmDesc;
      head.appendChild(d);
    }
    head.appendChild(tools);
    content.replaceChildren(head);
    if (doc.passages?.length) {
      const det = document.createElement("details");
      det.className = "skills-varies";
      const label = agentLabel(pick);
      det.innerHTML = `<summary>Written for ${escapeHtml(label)} only (${doc.passages.length})</summary>`;
      for (const passage of doc.passages) {
        const md = document.createElement("div");
        md.className = "wf-md skills-varies-passage";
        renderMarkdown(md, passage);
        det.appendChild(md);
      }
      content.appendChild(det);
    }
    const md = document.createElement("div");
    md.className = "wf-md";
    renderMarkdown(md, body);
    // Mark this harness's tool names where the text uses them.
    const tokens = new Set(doc.tokens || []);
    if (tokens.size) {
      for (const code of md.querySelectorAll("code")) {
        if (tokens.has(code.textContent.trim())) code.classList.add("skills-token");
      }
    }
    content.appendChild(md);
  };

  let first = null;
  for (const group of skillGroups(skills)) {
    const gh = document.createElement("div");
    gh.className = "skills-group";
    gh.textContent = group.title;
    list.appendChild(gh);
    for (const skill of group.skills) {
      const row = document.createElement("div");
      row.className = `skills-row${skillNeedsAttention(skill) ? " attention" : ""}`;
      row.innerHTML =
        `<div class="skills-row-name">${escapeHtml(skill.name)}</div>` +
        `<div class="skills-chips">${chipsHtml(skill)}</div>` +
        `<div class="skills-row-desc">${escapeHtml(
          (skill.description || "").replace(/^["']|["']$/g, "").slice(0, 140)
        )}</div>`;
      row.onclick = () => show(skill, row);
      list.appendChild(row);
      if (!first || skill.name === selectName) first = { skill, row };
    }
  }
  if (first) show(first.skill, first.row);
}

/// The board's filters — per window, kept across the rebuilds every workflow
/// change triggers, so a search survives an agent writing its meta.
const wfBoardFilter = { project: null, query: "", showDone: false };

/// Kanban-style board over all workflow items (singleton tab).
/// Board ⇄ Pull requests: the two views of the same items, one click apart.
function wfBoardSwitch(current) {
  const seg = document.createElement("div");
  seg.className = "wf-seg wf-board-switch";
  for (const [id, label, open] of [
    ["board", "Board", openWorkflowBoardTab],
    ["prs", "Pull requests", openWorkflowPrDashboardTab],
  ]) {
    const b = document.createElement("button");
    b.type = "button";
    b.textContent = label;
    b.classList.toggle("on", id === current);
    if (id !== current) b.onclick = () => open();
    seg.appendChild(b);
  }
  return seg;
}

function openWorkflowBoardTab() {
  openViewTab("view:wfboard", "⧉ Workflows", async (el) => {
    el.classList.add("wf-board-wrap");
    el.innerHTML = loaderMarkup("Reading the workflow items…", { rows: 4 });
    if (!state.workflows.length) await refreshWorkflows();
    renderWorkflowBoard(el);
  });
}

/// The board: a header (what needs you, project filter, search) over one
/// lane per stage, filling the tab's width. Decisions are the pure
/// `boardModel` (wf-board.js). The header is built once and only repainted,
/// so a rebuild never steals the search field's focus mid-word.
function renderWorkflowBoard(el) {
  let head = el.querySelector(".wf-board-head");
  let lanesEl = el.querySelector(".wf-board");
  if (!head || !lanesEl) {
    el.innerHTML = "";
    el.classList.add("wf-board-view");
    head = document.createElement("div");
    head.className = "wf-board-head";
    const top = document.createElement("div");
    top.className = "wf-board-top";
    const h = document.createElement("h2");
    h.textContent = "Workflows";
    const sum = document.createElement("div");
    sum.className = "wf-board-summary";
    const search = document.createElement("input");
    search.type = "search";
    search.className = "wf-board-search";
    search.placeholder = "Filter by title, project, branch, ticket…";
    search.value = wfBoardFilter.query;
    search.oninput = () => {
      wfBoardFilter.query = search.value;
      renderWorkflowBoard(el);
    };
    const add = document.createElement("button");
    add.type = "button";
    add.className = "icon-btn wide";
    add.innerHTML = `${svgIcon("plus", 12)}<span>New item</span>`;
    add.onclick = () => $("new-wf-btn")?.click();
    const swarm = document.createElement("button");
    swarm.type = "button";
    swarm.className = "icon-btn wide";
    swarm.title = "One goal split into parts that run side by side, with a last item that waits on all of them";
    swarm.innerHTML = `${svgIcon("plus", 12)}<span>New swarm</span>`;
    swarm.onclick = () => wfNewSwarm();
    top.append(wfBoardSwitch("board"), h, sum, search, add, swarm);
    const projects = document.createElement("div");
    projects.className = "wf-board-projects";
    head.append(top, projects);
    lanesEl = document.createElement("div");
    lanesEl.className = "wf-board";
    el.append(head, lanesEl);
  }
  const m = boardModel(state.workflows, { ...wfBoardFilter, assist: state.wfAssist });

  // What the board is for: whose move each item is on, then the rest.
  const sum = head.querySelector(".wf-board-summary");
  sum.innerHTML = "";
  sum.appendChild(balanceBar(m.balance, m.balance.them === 1 ? "agent" : "agents"));
  for (const [n, label, cls] of [
    [m.summary.inPr, "in PR", "pr"],
    [m.summary.done, "done", "done"],
  ]) {
    const pill = document.createElement("span");
    pill.className = `wf-board-pill k-${cls}${n ? "" : " zero"}`;
    pill.innerHTML = `<b>${n}</b> ${escapeHtml(label)}`;
    sum.appendChild(pill);
  }

  const projects = head.querySelector(".wf-board-projects");
  projects.innerHTML = "";
  const chip = (name, count, value) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = `wf-board-proj${wfBoardFilter.project === value ? " on" : ""}`;
    b.innerHTML = `${escapeHtml(name)} <span>${count}</span>`;
    b.onclick = () => {
      wfBoardFilter.project = wfBoardFilter.project === value ? null : value;
      renderWorkflowBoard(el);
    };
    projects.appendChild(b);
  };
  chip("All projects", state.workflows.length, null);
  for (const p of m.projects) chip(p.name, p.count, p.name);

  // Lanes fill the width; an empty one shrinks to a labelled strip.
  lanesEl.innerHTML = "";
  lanesEl.style.gridTemplateColumns = m.lanes
    .map((l) => (l.count ? "minmax(250px, 1fr)" : "44px"))
    .join(" ");
  for (const lane of m.lanes) {
    const col = document.createElement("section");
    col.className = `wf-lane k-${lane.kind}${lane.count ? "" : " empty"}`;
    const lh = document.createElement("div");
    lh.className = "wf-lane-head";
    lh.innerHTML = `<span class="wf-lane-dot"></span><span class="wf-lane-name">${escapeHtml(
      lane.label
    )}</span><span class="wf-lane-count">${lane.count}</span>`;
    col.appendChild(lh);
    const list = document.createElement("div");
    list.className = "wf-lane-cards";
    for (const c of lane.cards) {
      const item = state.workflows.find((w) => `${w.project}/${w.slug}` === c.key);
      if (item) list.appendChild(buildWorkflowCard(item, c));
    }
    if (lane.hidden) {
      const more = document.createElement("button");
      more.type = "button";
      more.className = "wf-lane-more";
      more.textContent = `Show ${lane.hidden} older`;
      more.onclick = () => {
        wfBoardFilter.showDone = true;
        renderWorkflowBoard(el);
      };
      list.appendChild(more);
    } else if (lane.id === "done" && wfBoardFilter.showDone && lane.count > DONE_SHOWN) {
      const less = document.createElement("button");
      less.type = "button";
      less.className = "wf-lane-more";
      less.textContent = "Show fewer";
      less.onclick = () => {
        wfBoardFilter.showDone = false;
        renderWorkflowBoard(el);
      };
      list.appendChild(less);
    }
    col.appendChild(list);
    lanesEl.appendChild(col);
  }
  if (!m.summary.total) {
    const none = document.createElement("p");
    none.className = "hint wf-board-none";
    none.textContent = state.workflows.length
      ? "No item matches the filter."
      : "No workflow items yet — + New item starts one.";
    lanesEl.appendChild(none);
  }
}

/// One board card (`c` is its `boardCard` model): stage and age, title,
/// project, then what it carries — waves, PRs, comments — and why it waits
/// on you, if it does.
function buildWorkflowCard(item, c = boardCard(item, Date.now(), state.wfAssist)) {
  const card = document.createElement("div");
  card.className =
    `wf-card move-${c.move}` + (c.needs.length ? " needs-you" : "") + (c.working ? " working" : "") + (c.gone ? " gone" : "");
  if (c.move === "you") card.style.setProperty("--heat", String(heatOf(c.updated)));
  card.dataset.status = c.status;
  const top = document.createElement("div");
  top.className = "wf-card-top";
  top.innerHTML =
    `<span class="wf-card-stage st-${escapeHtml(c.status)}">${c.working ? '<i class="wf-card-pulse"></i>' : ""}${escapeHtml(
      c.stage
    )}</span>` + `<span class="wf-card-ago">${escapeHtml(c.move === "you" ? shortAgo(c.updated) : c.ago)}</span>`;
  const title = document.createElement("div");
  title.className = "wf-card-title";
  title.textContent = c.title;
  const sub = document.createElement("div");
  sub.className = "wf-card-sub";
  sub.textContent = `${c.project} · it.${c.iteration}`;
  card.append(top, title, sub);
  // On the agents' move, the step its agent is on (`paintLive` keeps it current).
  const agent = c.move === "them" ? itemWorkingAgent(c.key) : null;
  if (agent) {
    const live = keeperEl("div", "wf-card-live", liveStepOf(agent.id));
    live.dataset.live = agent.id;
    card.appendChild(live);
  }
  if (c.waves) {
    const w = document.createElement("div");
    w.className = "wf-card-waves";
    w.title = c.waves.text;
    w.innerHTML = `<span class="wf-card-bar"><i style="width:${Math.round(
      (100 * c.waves.done) / Math.max(1, c.waves.total)
    )}%"></i></span><span>${c.waves.done}/${c.waves.total} waves</span>`;
    card.appendChild(w);
  }
  if (c.wait) card.appendChild(keeperEl("div", `wf-card-wait t-${c.wait.tone}`, c.wait.text));
  const facts = [];
  if (c.swarm) facts.push(`<span class="wf-card-fact wf-card-swarm" title="Part of this swarm">⁂ ${escapeHtml(c.swarm)}</span>`);
  if (c.drive)
    facts.push(
      `<span class="wf-card-fact wf-card-drive" title="${escapeHtml(DRIVES.find((d) => d.id === c.drive).hint)}">${
        c.drive === "auto" ? "▶▶ on its own" : "▶ reviews on their own"
      }</span>`
    );
  if (c.board)
    facts.push(`<span class="wf-card-fact" title="Cards on its agent's own task board">▦ ${c.board.done}/${c.board.total} cards</span>`);
  if (c.prs)
    facts.push(
      `<span class="wf-card-fact" title="${c.prs.total} PRs · ${c.prs.merged} merged · ${c.prs.open} open">${svgIcon(
        "pr",
        11
      )}${c.prs.total === 1 ? (c.prs.merged ? "merged" : c.prs.drafts ? "draft" : "open") : `${c.prs.merged}/${c.prs.total}`}</span>`
    );
  if (c.comments) facts.push(`<span class="wf-card-fact" title="Open diff comments">💬 ${c.comments}</span>`);
  if (c.running) facts.push(`<span class="wf-card-fact" title="A check run is in flight">◌ checks</span>`);
  if (c.jev) facts.push(`<span class="wf-card-fact wf-card-jev" title="What Jev is sure of — open the item for the rest">🧭 ${escapeHtml(c.jev)}</span>`);
  if (facts.length) {
    const f = document.createElement("div");
    f.className = "wf-card-facts";
    f.innerHTML = facts.join("");
    card.appendChild(f);
  }
  if (c.needs.length) {
    const n = document.createElement("div");
    n.className = "wf-card-needs";
    n.textContent = c.needs.join(" · ");
    card.appendChild(n);
  }
  card.onclick = () => openWorkflowTab(item);
  card.oncontextmenu = (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    workflowContextMenu(item, ev.clientX, ev.clientY);
  };
  return card;
}

/// Cross-project PR dashboard (singleton tab): every item holding at least
/// one PR — primary or linked — with state chips, unanswered counts and a
/// last-touched stamp. The ordering (decisions first, settled last) is the
/// pure `prDashboardModel` in wf-prs.js.
function openWorkflowPrDashboardTab() {
  openViewTab("view:wfprs", "⇄ PRs", async (el) => {
    el.classList.add("wf-board-wrap");
    el.innerHTML = loaderMarkup("Reading the pull requests…", { rows: 4 });
    if (!state.workflows.length) await refreshWorkflows();
    renderWorkflowPrDashboard(el);
  });
}

/// Compact "how long ago" for dashboard rows; empty for unknown stamps.

/// The PR dashboard's filters, kept across rebuilds like the board's.
const wfPrsFilter = { view: "active", project: null, query: "" };

/// The cross-project PR dashboard: a header (counts, Active / Needs you /
/// All, projects, search) over one section per item, one row per PR —
/// state, repo#number, branch, threads, actions. Filtering is the pure
/// `prDashboardView` over `prDashboardModel` (wf-prs.js); the header is built
/// once and repainted, so a rebuild never steals the search field's focus.
function renderWorkflowPrDashboard(el) {
  const all = prDashboardModel(state.workflows);
  // Passive state refresh for what's on screen: backend-throttled (30s/item,
  // write-on-change only), so redraws never churn gh or the FS watcher.
  for (const r of all) {
    if (r.allSettled) continue;
    invoke("refresh_workflow_pr", { project: r.project, slug: r.slug, force: false }).catch(() => {});
  }
  let head = el.querySelector(".wf-prd-head");
  let body = el.querySelector(".wf-prd-body");
  if (!head || !body) {
    el.innerHTML = "";
    el.classList.add("wf-board-view", "wf-prd-view");
    head = document.createElement("div");
    head.className = "wf-board-head wf-prd-head";
    const top = document.createElement("div");
    top.className = "wf-board-top";
    const h = document.createElement("h2");
    h.textContent = "Pull requests";
    const sum = document.createElement("div");
    sum.className = "wf-board-summary";
    const search = document.createElement("input");
    search.type = "search";
    search.className = "wf-board-search";
    search.placeholder = "Filter by item, repo, number, branch…";
    search.value = wfPrsFilter.query;
    search.oninput = () => {
      wfPrsFilter.query = search.value;
      renderWorkflowPrDashboard(el);
    };
    // A peer's PR is not an item yet; this is how it becomes one.
    const explain = document.createElement("button");
    explain.type = "button";
    explain.className = "icon-btn wide";
    explain.textContent = "◫ Explain a PR…";
    explain.title = "Paste any pull request URL — clash checks it out and explains what it does";
    explain.onclick = () => explainPrFlow();
    top.append(wfBoardSwitch("prs"), h, sum, search, explain);
    const bar = document.createElement("div");
    bar.className = "wf-prd-bar";
    const views = document.createElement("div");
    views.className = "wf-waves-modes wf-prd-views";
    const projects = document.createElement("div");
    projects.className = "wf-board-projects";
    bar.append(views, projects);
    head.append(top, bar);
    body = document.createElement("div");
    body.className = "wf-prd-body";
    el.append(head, body);
  }
  const v = prDashboardView(all, wfPrsFilter);

  const sum = head.querySelector(".wf-board-summary");
  sum.innerHTML = "";
  for (const [n, label, cls] of [
    [v.summary.open, "open", "agent"],
    [v.summary.drafts, v.summary.drafts === 1 ? "draft" : "drafts", "pr"],
    [v.summary.threads, v.summary.threads === 1 ? "thread waiting on you" : "threads waiting on you", "you"],
    [v.summary.merged, "merged", "done"],
  ]) {
    const pill = document.createElement("span");
    pill.className = `wf-board-pill k-${cls}${n ? "" : " zero"}`;
    pill.innerHTML = `<b>${n}</b> ${escapeHtml(label)}`;
    sum.appendChild(pill);
  }
  const views = head.querySelector(".wf-prd-views");
  views.innerHTML = "";
  for (const [id, label] of [
    ["active", "Active"],
    ["attention", "Needs you"],
    ["all", "All"],
  ]) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = `wf-seg${wfPrsFilter.view === id ? " on" : ""}`;
    b.innerHTML = `${escapeHtml(label)} <span class="wf-seg-n">${v.counts[id]}</span>`;
    b.onclick = () => {
      wfPrsFilter.view = id;
      renderWorkflowPrDashboard(el);
    };
    views.appendChild(b);
  }
  const projects = head.querySelector(".wf-board-projects");
  projects.innerHTML = "";
  const chip = (name, count, value) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = `wf-board-proj${wfPrsFilter.project === value ? " on" : ""}`;
    b.innerHTML = `${escapeHtml(name)} <span>${count}</span>`;
    b.onclick = () => {
      wfPrsFilter.project = wfPrsFilter.project === value ? null : value;
      renderWorkflowPrDashboard(el);
    };
    projects.appendChild(b);
  };
  chip("All projects", all.length, null);
  for (const p of v.projects) chip(p.name, p.count, p.name);

  body.innerHTML = "";
  if (!v.rows.length) {
    const empty = document.createElement("p");
    empty.className = "hint wf-prd-empty";
    empty.textContent = !all.length
      ? "No workflow item has a pull request yet — open one from an item's code review stage, or link existing PRs to an item."
      : wfPrsFilter.view === "attention"
        ? "Nothing waits on you: no open PR has unanswered threads or a decision pending."
        : "No item matches the filter.";
    body.appendChild(empty);
    return;
  }
  for (const r of v.rows) body.appendChild(wfPrdSection(r));
}

/// One item of the PR dashboard: its header (title, project, stage, age,
/// why it waits on you) and one row per PR, the open ones first and the
/// merged/closed folded behind a line while anything is open.
function wfPrdSection(r) {
  const item = wfItem(r.project, r.slug);
  const sec = document.createElement("section");
  sec.className = "wf-prd-item" + (r.allSettled ? " settled" : "") + (r.needsDecision || r.unanswered ? " needs-you" : "");
  const head = document.createElement("div");
  head.className = "wf-prd-item-head";
  const c = item ? boardCard(item) : null;
  head.innerHTML =
    `<span class="wf-card-stage st-${escapeHtml(r.status)}">${escapeHtml(c ? c.stage : r.status)}</span>` +
    `<span class="wf-prd-item-title">${escapeHtml(r.title)}</span>` +
    `<span class="wf-prd-item-meta">${escapeHtml(r.project)}${r.updatedAt ? ` · ${escapeHtml(agoWords(r.updatedAt))}` : ""}</span>` +
    (r.needsDecision && !r.allSettled ? `<span class="wf-prd-needs">your decision</span>` : "");
  head.title = "Open the item";
  head.onclick = () => item && openWorkflowTab(item);
  if (r.stackIssue) head.appendChild(wfStackIssueChip(r.stackIssue));
  sec.appendChild(head);
  const settledPr = (p) => p.state === "MERGED" || p.state === "CLOSED";
  const live = r.prs.filter((p) => !settledPr(p));
  const done = r.prs.filter(settledPr);
  const list = document.createElement("div");
  list.className = "wf-prd-rows";
  for (const pr of live.length ? live : r.prs) list.appendChild(wfPrdRow(item, pr));
  if (live.length && done.length) {
    const more = document.createElement("button");
    more.type = "button";
    more.className = "wf-prd-more";
    more.textContent = `${done.length} merged or closed`;
    more.onclick = () => {
      more.remove();
      for (const pr of done) list.appendChild(wfPrdRow(item, pr));
    };
    list.appendChild(more);
  }
  sec.appendChild(list);
  return sec;
}

/// A PR's health as small badges (`prHealthBadges`): CI ✓/✗/●, conflicts,
/// behind base, review decision — each with its own tooltip. Null when the
/// PR has none to show.
function wfPrHealthEl(pr) {
  const badges = prHealthBadges(pr);
  if (!badges.length) return null;
  const wrap = document.createElement("span");
  wrap.className = "wf-pr-health";
  for (const b of badges) {
    const el = document.createElement("span");
    el.className = `wf-ph wf-ph-${b.kind}`;
    el.textContent = b.text;
    el.title = b.title;
    wrap.appendChild(el);
  }
  return wrap;
}

/// One PR row: state, repo#number (and its place in a stack), health,
/// branch, threads waiting on you, then open and the PR's own menu.
function wfPrdRow(item, pr) {
  const st = prStateLabel(pr) || "open";
  const row = document.createElement("div");
  row.className = `wf-prd-row st-${st}`;
  const health = prHealthTitle(pr);
  row.title = `${pr.url}${pr.primary ? " · primary" : ""}${wfPrStackHint(pr)}${health ? ` · ${health}` : ""}`;
  row.innerHTML =
    `<span class="wf-prd-state">${escapeHtml(st)}</span>` +
    `<span class="wf-prd-name">${svgIcon("pr", 12)}<b>${escapeHtml(prChipLabel(pr))}</b>${
      pr.primary ? '<span class="wf-prd-tag">primary</span>' : ""
    }${pr.stack ? `<span class="wf-prd-tag">${escapeHtml(prStackLabel(pr))}</span>` : ""}</span>` +
    `<span class="wf-prd-branch">${escapeHtml(pr.headRef || "")}</span>` +
    `<span class="wf-prd-threads">${pr.unanswered > 0 ? `💬 ${pr.unanswered} waiting on you` : ""}</span>`;
  const healthEl = wfPrHealthEl(pr);
  if (healthEl) row.querySelector(".wf-prd-name").appendChild(healthEl);
  const menu = document.createElement("button");
  menu.type = "button";
  menu.className = "icon-btn mini wf-prd-menu";
  menu.textContent = "⋯";
  menu.title = "This PR's actions";
  menu.onclick = (ev) => {
    ev.stopPropagation();
    if (!item) return;
    const r = menu.getBoundingClientRect();
    showContextMenu(r.left, r.bottom + 2, wfPrMenu(item, pr, null));
  };
  row.appendChild(menu);
  row.onclick = () => openLink(pr.url);
  row.oncontextmenu = (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    if (item) showContextMenu(ev.clientX, ev.clientY, wfPrMenu(item, pr, null));
  };
  return row;
}
