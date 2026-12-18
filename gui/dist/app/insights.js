// ── Insights ────────────────────────────────────────────────────────
// What clash noticed you keep doing, and what could do it for you
// (docs/insights.md). The model is insights.js; this is the page and the
// actions behind its cards. Settings › Insights is bound with the settings.

/// The run whose suggestions the page has shown (gui-state.json
/// `insights.seenRun`); the inbox row lasts until then.
let insightsSeenRun = "";
let insightsLoading = null;
let insightsTimer = null;
/// Which face of the page is open: `suggestions` or `usage`.
let insightsTab = "suggestions";
/// The Usage tab's figures: the report in hand, the period and filter it
/// covers, the read in flight and its error; which view of time is open
/// (`daily` | `hourly` | `live`) and the day the hourly one shows.
const insightsUsage = { days: 0, filter: {}, read: "", report: null, loading: null, error: "", view: "daily", hourDay: "" };
/// The live view's last answer, its poll and the box it paints into.
const usageLiveState = { data: null, error: "", timer: null, busy: false, box: null };
const USAGE_LIVE_MS = 5000;

/// `insights_status`, then `insights_list` when the status moved, nothing
/// is cached yet, or `force`. One load at a time.
function loadInsights(force = false) {
  if (insightsLoading) return insightsLoading;
  insightsLoading = (async () => {
    try {
      const key = (st) =>
        st ? JSON.stringify([st.enabled, st.running && st.running.runId, st.lastRunAt, st.lastError, (st.runs || []).length]) : "";
      const before = key(state.insightsStatus);
      state.insightsStatus = await invoke("insights_status");
      if (force || !state.insightsList || before !== key(state.insightsStatus))
        state.insightsList = await invoke("insights_list");
    } catch (e) {
      console.error("insights failed:", e);
    }
  })().finally(() => {
    insightsLoading = null;
  });
  return insightsLoading;
}

/// Repaint what shows Insights — the page, the header button, the inbox
/// row — from the cache.
function paintInsights() {
  state.insightsNew = insightsNews(state.insightsList, insightsSeenRun, state.insightsStatus);
  const btn = $("insights-btn");
  const st = state.insightsStatus;
  const failed = !!(st && st.enabled && !st.running && (st.lastError || "").trim());
  if (btn) {
    btn.classList.toggle("has-news", !!state.insightsNew);
    btn.classList.toggle("has-error", failed);
    btn.title = failed
      ? "Insights — the last analysis failed: open it to see why and try again"
      : "Insights — what you keep doing, and what could do it for you";
  }
  if (insightsPage) renderInsights(insightsPage);
  syncInbox();
  publishRemoteInsights();
}

/// Tell the backend the new suggestions, when they changed: the phone's
/// Inbox shows the same cards (`/api/state` → `insights`, docs/remote.md).
/// `remote` marks those a device may start: an item whose folder is known.
let insightsPage = null;
let insightsSent = null;
async function publishRemoteInsights() {
  const news = state.insightsNew;
  const sig = JSON.stringify(news);
  if (sig === insightsSent) return;
  insightsSent = sig;
  const items = [];
  for (const it of (news && news.items) || []) {
    const s = insightByIdentity(it.identity);
    const { page: _page, ...rest } = it;
    items.push({ ...rest, remote: !!(it.act && s && (await insightsItemHome(s))) });
  }
  // A newer list was painted while the folders were looked up: it is sent instead.
  if (sig !== insightsSent) return;
  invoke("set_remote_insights", { news: news ? { runId: news.runId, finishedAt: news.finishedAt, items } : null }).catch(
    () => (insightsSent = null)
  );
}

function insightByIdentity(identity) {
  return ((state.insightsList && state.insightsList.suggestions) || []).find((x) => x.identity === identity) || null;
}

// A paired device decided on a suggestion: done here, as its card would.
listen("remote-insight", (ev) => {
  const { identity, what } = (ev && ev.payload) || {};
  const s = insightByIdentity(identity);
  if (!s) return;
  if (what === "done") insightsOutcome(s, "done");
  else if (what === "dismiss") insightsOutcome(s, "dismissed");
  else if (what === "act") insightsRemoteAct(s);
});

/// A device's *Start planning* / *Build it*: only where no folder is asked for.
async function insightsRemoteAct(s) {
  const repo = await insightsItemHome(s);
  if (!repo) return flashToast(`A phone asked to start “${s.title}”, but its folder has to be picked: start it from Insights`);
  const d = s.kind === "workflow" ? workflowItemDraft(s) : featureItemDraft(s);
  await insightsStartItem(s, { ...repo, title: d.title, description: d.description, home: ws() });
}

/// A stream card's action on a suggestion (stream-view.js `insight`);
/// answers whether the suggestion was decided.
async function streamInsight(what, identity) {
  const s = insightByIdentity(identity);
  if (!s) throw "That suggestion is gone.";
  if (what === "done") return insightsOutcome(s, "done");
  if (what === "dismiss") await insightsDismiss(s);
  else await insightsAct(s);
  return !insightByIdentity(identity);
}

async function syncInsights(force = false) {
  await loadInsights(force);
  markInsightsSeen();
  paintInsights();
}

/// The page is on screen with the latest run: that run's inbox row goes.
function markInsightsSeen() {
  const list = state.insightsList;
  if (!insightsPage || !list || !list.runId || list.runId === insightsSeenRun) return;
  insightsSeenRun = list.runId;
  saveWorkspaces();
}

/// Open the Insights page: a page over the workspace, like the Inbox
/// (docs/gui.md → Insights).
function openInsights() {
  closeInbox();
  closeMachines();
  const el = $("insights-page-body");
  $("insights-page").classList.remove("hidden");
  $("insights-btn").classList.add("open");
  if (!insightsPage) {
    insightsPage = el;
    // The shell built last time went with the page.
    el._insights = null;
    el._insightsSig = null;
  }
  renderInsights(el);
  syncInsights(true).then(pollInsights);
}

/// Put the Insights page away; what it led to is underneath.
function closeInsights() {
  if (!insightsPage) return;
  insightsPage = null;
  clearTimeout(insightsTimer);
  insightsTimer = null;
  stopUsageLive();
  $("insights-page").classList.add("hidden");
  $("insights-btn").classList.remove("open");
  $("insights-page-body").innerHTML = "";
}

function toggleInsights() {
  if (insightsPage) closeInsights();
  else openInsights();
}

/// While the page is open: every 5 s during a run, every 30 s otherwise.
function pollInsights() {
  clearTimeout(insightsTimer);
  insightsTimer = null;
  if (!insightsPage) return;
  const running = !!(state.insightsStatus && state.insightsStatus.running);
  insightsTimer = setTimeout(async () => {
    if (!insightsPage) return;
    if (!document.hidden) await syncInsights();
    pollInsights();
  }, running ? 5000 : 30000);
}

/// The header — built once and kept on the element, so a repaint never
/// rebuilds the buttons under the pointer — and the body it repaints.
function buildInsightsShell(el) {
  el.innerHTML = "";
  const head = keeperEl("div", "ins-head");
  const top = keeperEl("div", "ins-head-top");
  top.appendChild(keeperEl("h2", "", "Insights"));
  const status = keeperEl("span", "ins-status");
  top.appendChild(status);
  const tabs = keeperSegmented(
    [
      { id: "suggestions", label: "Suggestions", title: "What you keep doing, and what could do it for you" },
      { id: "usage", label: "Usage", title: "Figures: sessions, time, tokens and cost, by agent, provider, model and project" },
    ],
    insightsTab,
    (id) => setInsightsTab(id)
  );
  tabs.classList.add("ins-tabs");
  top.appendChild(tabs);
  top.appendChild(keeperEl("span", "spacer"));
  const period = document.createElement("select");
  period.className = "ins-period hidden";
  period.title = "How far back the figures go";
  period.onchange = () => loadInsightsUsage(Number(period.value), true);
  const refresh = keeperEl("button", "act-btn hidden", "Refresh");
  refresh.type = "button";
  refresh.title = "Read the transcripts again";
  refresh.onclick = () => busyButton(refresh, () => loadInsightsUsage(insightsUsage.days, true));
  const session = keeperEl("button", "act-btn hidden", "Open session");
  session.type = "button";
  session.onclick = () => busyButton(session, () => openInsightsSession());
  const end = keeperEl("button", "act-btn hidden", "End run");
  end.type = "button";
  end.title = "Stop the analysis that is running now";
  end.onclick = () => insightsEndRun(end);
  const settings = keeperEl("button", "act-btn", "Settings…");
  settings.type = "button";
  settings.title = "What Insights reads, how often it runs, and which agent writes the suggestions";
  settings.onclick = () => openSettings("insights");
  const run = keeperEl("button", "act-btn primary", "Analyze now");
  run.type = "button";
  run.onclick = () => runInsightsNow(run);
  top.append(period, refresh, session, end, settings, run);
  head.appendChild(top);
  const intro = keeperEl(
    "p",
    "ins-intro",
    "clash reads how you have worked lately, finds what you keep doing, and suggests what could do it for you: a keeper, a workflow item, a skill, an instruction for your agents, or an idea for clash itself. Nothing is created until you click."
  );
  head.appendChild(intro);
  const body = keeperEl("div", "ins-body");
  el.append(head, body);
  return { status, run, session, end, intro, body, tabs, period, refresh };
}

/// The page: the header's status and buttons on every paint, the summary
/// and the cards only when what they show changed.
function renderInsights(el) {
  if (!el._insights) el._insights = buildInsightsShell(el);
  const shell = el._insights;
  const usage = insightsTab === "usage";
  // The switch follows the tab however it was opened.
  const [suggestionsBtn, usageBtn] = shell.tabs.children;
  suggestionsBtn.classList.toggle("on", !usage);
  usageBtn.classList.toggle("on", usage);
  shell.period.classList.toggle("hidden", !usage);
  shell.refresh.classList.toggle("hidden", !usage);
  if (usage) return renderInsightsUsage(el, shell);
  const status = state.insightsStatus;
  const list = state.insightsList;
  const line = insightsStatusLine(status, Date.now(), state.sessions);
  const on = !!(status && status.enabled);
  const running = !!(status && status.running);
  // Off, the body says so and explains it; the header stays quiet.
  // A failure's reason is the body's note; the header keeps the headline.
  const headline = line.tone === "failed" ? line.text.replace(/: [\s\S]*$/, "") : line.text;
  shell.status.textContent = line.tone === "off" ? "" : headline;
  shell.status.title = line.tone === "off" ? "" : line.text;
  shell.status.className = `ins-status ${line.tone}`;
  shell.intro.classList.toggle("hidden", !!status && !on);
  // Off, or before a first analysis, the body's state card holds the one
  // action: the header does not offer it twice.
  const first = on && !running && !status.lastRunAt && !(list && list.runId) && !((list && list.suggestions) || []).length;
  shell.run.classList.toggle("hidden", !!status && (!on || first));
  if (!shell.run.dataset.busy) {
    shell.run.disabled = !on || running;
    shell.run.textContent = running ? "Analyzing…" : "Analyze now";
  }
  shell.run.title = !on
    ? "Turn Insights on first"
    : running
      ? "An analysis is running — Open session to watch it"
      : "Read your recent conversations now and ask an agent for suggestions";
  shell.end.classList.toggle("hidden", !running || !on);
  const act = insightsSessionAction(status, state.sessions);
  shell.session.classList.toggle("hidden", act.kind === "none" || !on);
  if (!shell.session.dataset.busy) shell.session.disabled = act.kind === "elsewhere";
  shell.session.title =
    act.kind === "elsewhere"
      ? "Another clash process runs this analysis (clash insights run in a terminal) — watch it there"
      : act.kind === "attach"
        ? "Watch the analysis as it runs"
        : "Reopen the agent that wrote these suggestions, to ask it about them";
  const days = state.insightsSettings && state.insightsSettings.days;
  const canOpen = act.kind === "attach" || act.kind === "resume";
  const history = insightsHistory(status, Date.now());
  const listed = history.runs.map((r) => (state.sessions || []).some((x) => x.id === r.sessionId));
  const sig = JSON.stringify([on, running, status && status.lastRunAt, days, list, canOpen, history, listed]);
  if (el._insightsSig === sig) return;
  el._insightsSig = sig;
  const body = shell.body;
  body.replaceChildren();
  if (!status) {
    body.innerHTML = loaderMarkup("Reading Insights…");
    return;
  }
  if (!on) {
    body.appendChild(insightsOffEl());
    return;
  }
  if (!running && (status.lastError || "").trim()) {
    const note = keeperEl("div", "team-note warn ins-failed");
    note.appendChild(keeperEl("span", "ins-failed-text", `The last analysis failed: ${status.lastError.trim()}`));
    const retry = keeperEl("button", "act-btn small", "Try again");
    retry.type = "button";
    retry.title = "Read your recent conversations again and start a new analysis";
    retry.onclick = () => runInsightsNow(retry);
    note.appendChild(retry);
    if (canOpen) {
      const open = keeperEl("button", "act-btn small", "See what the agent did");
      open.type = "button";
      open.title = "Reopen the failed analysis's session";
      open.onclick = () => busyButton(open, () => openInsightsSession());
      note.appendChild(open);
    }
    body.appendChild(note);
  }
  if (list && (list.summary || "").trim()) body.appendChild(insightsSummaryEl(list));
  const view = insightsView(list);
  if (!view.total) body.appendChild(insightsEmptyEl(status, list, history));
  for (const g of view.groups) {
    const head = keeperEl("div", "ins-group");
    head.appendChild(keeperEl("b", "", g.label));
    head.appendChild(keeperEl("span", "", `${g.cards.length} · ${g.hint}`));
    body.appendChild(head);
    const grid = keeperEl("div", "ins-grid");
    for (const { s, card } of g.cards) grid.appendChild(insightCardEl(s, card));
    body.appendChild(grid);
  }
  if (history.runs.length || history.decided.length) body.appendChild(insightsHistoryEl(history, el));
}

/// Past analyses and what became of the suggestions you decided on
/// (insights.js `insightsHistory`), folded: the page is about what is open.
function insightsHistoryEl(history, page) {
  const box = keeperEl("details", "ins-history");
  box.open = !!page._historyOpen;
  box.ontoggle = () => (page._historyOpen = box.open);
  const runs = history.runs.length;
  const tally = tallyWords(history.tally);
  box.appendChild(
    keeperEl("summary", "", ["History", runs ? `${runs} analys${runs === 1 ? "is" : "es"}` : "", tally ? `suggestions: ${tally}` : ""].filter(Boolean).join(" · "))
  );
  if (runs) {
    box.appendChild(keeperEl("div", "ins-history-label", "ANALYSES"));
    for (const r of history.runs) {
      const row = keeperEl("div", `ins-history-row ${r.tone}`);
      row.appendChild(keeperEl("span", "ins-history-glyph", r.tone === "failed" ? "✗" : "✓"));
      const text = keeperEl("span", "ins-history-text", r.text);
      text.title = r.text;
      row.append(text, keeperEl("span", "hint", r.when));
      if ((state.sessions || []).some((x) => x.id === r.sessionId)) {
        const open = keeperEl("button", "act-btn small", "Open session");
        open.type = "button";
        open.title = "Reopen this analysis's agent, to see what it did or ask it about its suggestions";
        open.onclick = () => openSession(r.sessionId, "Insights");
        row.appendChild(open);
      }
      box.appendChild(row);
    }
  }
  if (history.decided.length) {
    box.appendChild(keeperEl("div", "ins-history-label", "WHAT YOU DECIDED"));
    for (const d of history.decided) {
      const row = keeperEl("div", `ins-history-row ${d.what}`);
      row.appendChild(keeperEl("span", "ins-history-glyph", d.what === "dismissed" ? "–" : "✓"));
      const text = keeperEl("span", "ins-history-text", `${d.title}${d.reason ? ` — ${d.reason}` : ""}`);
      text.title = text.textContent;
      row.append(text, keeperEl("span", "ins-history-what", [d.kind, d.label].filter(Boolean).join(" · ")), keeperEl("span", "hint", d.when));
      box.appendChild(row);
    }
  }
  return box;
}

/// Insights is off: what it would do, what it reads, and the switch.
function insightsOffEl() {
  const days = (state.insightsSettings && state.insightsSettings.days) || 14;
  const turnOn = keeperEl("button", "act-btn primary", "Turn on Insights");
  turnOn.type = "button";
  turnOn.onclick = () => busyButton(turnOn, () => setInsightsSettings({ enabled: true }));
  return insightsStateEl(
    "bulb",
    "Insights is off",
    [
      `When it is on, clash reads your Claude Code conversations of the last ${days} days on this machine and counts what you keep asking for, restating or running. An agent then turns those patterns into a few suggestions you can act on in one click — or dismiss.`,
      "What it reads stays on this machine. The agent sees only a digest — counts, times of day and a few short examples with keys, tokens and e-mail addresses removed — in a session you can open like any other.",
    ],
    [turnOn],
    "insights"
  );
}

/// An off, empty or running page: a glyph, what it is, and at most one
/// action — the Teams page's state card. `where` names the settings page
/// the crumb under it opens.
function insightsStateEl(icon, title, texts, actions = [], where = null) {
  const card = keeperEl("div", "teams-state ins-state");
  const glyph = keeperEl("div", "teams-state-glyph");
  glyph.innerHTML = svgIcon(icon, 22);
  card.append(glyph, keeperEl("h3", "", title));
  for (const t of texts) card.appendChild(keeperEl("p", "", t));
  if (actions.length) {
    const acts = keeperEl("div", "ins-acts");
    acts.append(...actions);
    card.appendChild(acts);
  }
  if (where) {
    const crumb = keeperEl("button", "teams-state-where", "Settings › Automation › Insights");
    crumb.type = "button";
    crumb.title = "What Insights reads, how often it runs, and which agent writes the suggestions";
    crumb.onclick = () => openSettings(where);
    card.appendChild(crumb);
  }
  return card;
}

/// The analyst's summary of how you work, with where it comes from.
function insightsSummaryEl(list) {
  const box = keeperEl("div", "ins-summary");
  box.appendChild(keeperEl("div", "ins-summary-label", "HOW YOU WORK"));
  box.appendChild(keeperEl("p", "ins-summary-text", list.summary.trim()));
  const facts = [];
  if (list.finishedAt)
    facts.push(`From the analysis of ${new Date(list.finishedAt).toLocaleDateString(undefined, { day: "numeric", month: "long" })}`);
  const n = (list.suggestions || []).length;
  facts.push(`${n} open suggestion${n === 1 ? "" : "s"}`);
  if (list.dropped) facts.push(`${list.dropped} unreadable suggestion${list.dropped === 1 ? "" : "s"} left out`);
  box.appendChild(keeperEl("div", "ins-summary-facts", facts.join(" · ")));
  return box;
}

function insightsEmptyEl(status, list, history) {
  if (status.running) {
    const card = insightsStateEl("reload", "Analyzing your recent work", [
      "An agent is reading the digest of your recent conversations. Its suggestions appear here when it is done — usually within a few minutes. Open session to watch it.",
    ]);
    card.classList.add("running");
    return card;
  }
  if (!status.lastRunAt && !(list && list.runId)) {
    const run = keeperEl("button", "act-btn primary", "Analyze now");
    run.type = "button";
    run.onclick = () => runInsightsNow(run);
    return insightsStateEl(
      "bulb",
      "No analysis yet",
      ["Analyze now reads your recent conversations and asks an agent what could save you time. It takes a few minutes, and nothing is created until you click."],
      [run]
    );
  }
  const next = status.nextRunAt ? ` The next analysis runs ${untilWords(status.nextRunAt, Date.now())}.` : " Analyze now looks again.";
  const last = history.runs.find((r) => r.tone === "ok");
  const tally = tallyWords(history.tally);
  const what = tally
    ? `You have decided on every suggestion so far: ${tally}.`
    : last
      ? `The last analysis (${last.when}) found ${last.text.split(" · ")[0]}.`
      : "No analysis has finished yet.";
  return insightsStateEl("check", "Nothing open", [`${what}${next}`]);
}

/// One suggestion: what it is, why, the evidence, and what to do with it.
function insightCardEl(s, card) {
  const el = keeperEl("div", `ins-card kind-${card.kind}`);
  const top = keeperEl("div", "ins-card-top");
  const kind = keeperEl("span", "ins-kind");
  kind.appendChild(keeperEl("span", "ins-kind-glyph", card.glyph));
  kind.appendChild(keeperEl("span", "", card.kindLabel));
  top.appendChild(kind);
  top.appendChild(keeperEl("span", `ins-conf ${card.confidence.id}`, card.confidence.label));
  el.appendChild(top);
  el.appendChild(keeperEl("h3", "ins-title", card.title));
  if (card.why) el.appendChild(keeperEl("p", "ins-why", card.why));
  const facts = keeperEl("div", "ins-facts");
  const fact = (label, text) => {
    const f = keeperEl("span", "ins-fact");
    f.appendChild(keeperEl("b", "", label));
    f.appendChild(keeperEl("span", "", text));
    facts.appendChild(f);
  };
  if (card.evidence.line) fact("Seen", card.evidence.line);
  if (card.saves) fact("Saves", card.saves);
  if (facts.children.length) el.appendChild(facts);
  if (card.evidence.examples.length) {
    const ex = document.createElement("details");
    ex.className = "ins-examples";
    const sum = document.createElement("summary");
    sum.textContent = card.evidence.about ? `What it saw — ${card.evidence.about}` : "What it saw";
    ex.appendChild(sum);
    const ul = keeperEl("ul");
    for (const x of card.evidence.examples) ul.appendChild(keeperEl("li", "", x));
    ex.appendChild(ul);
    el.appendChild(ex);
  }
  el.appendChild(
    card.action.problem
      ? keeperEl("p", "ins-problem", `This one cannot be acted on: ${card.action.problem}. Dismiss it, or mark it done.`)
      : keeperEl("p", "ins-does", card.action.does)
  );
  const acts = keeperEl("div", "ins-acts");
  const go = keeperEl("button", "act-btn primary", card.action.label);
  go.type = "button";
  go.disabled = !!card.action.problem;
  go.onclick = () => busyButton(go, () => insightsAct(s));
  acts.appendChild(go);
  // The two that retire the card stay together, at the end, when the row wraps.
  const retire = keeperEl("span", "ins-acts-end");
  const done = keeperEl("button", "act-btn", "Done already");
  done.type = "button";
  done.title = "You already have this, or did it yourself — it will not be suggested again";
  done.onclick = () =>
    busyButton(done, async () => {
      if (await insightsOutcome(s, "done")) flashToast("Marked done — it will not be suggested again");
    });
  const dismiss = keeperEl("button", "act-btn", "Dismiss…");
  dismiss.type = "button";
  dismiss.title = "Not useful — it will not be suggested again. You can say why; the next analysis reads it";
  dismiss.onclick = () => busyButton(dismiss, () => insightsDismiss(s));
  retire.append(done, dismiss);
  acts.appendChild(retire);
  el.appendChild(acts);
  return el;
}

/// Start an analysis now. The button repaints as running once the busy
/// lock lets go of it.
async function runInsightsNow(btn) {
  const started = await busyButton(btn, async () => {
    try {
      const run = await invoke("insights_run", { cols: 120, rows: 40 });
      // clash's own session: listed in the main workspace from the start.
      if (run && run.sessionId) claimSession(run.sessionId, mainWorkspaceIndex(state.workspaces));
      return true;
    } catch (e) {
      uiAlert(`Could not start the analysis: ${e}`);
      return false;
    }
  });
  if (started) flashToast("Analysis started in the main workspace — Open session to watch it; the suggestions appear here when it is done");
  await syncInsights(true);
  pollInsights();
}

/// **End run**: stop the analysis in flight, after asking.
async function insightsEndRun(btn) {
  const run = state.insightsStatus && state.insightsStatus.running;
  if (!run) return;
  const ok = await uiConfirm(
    "End the running analysis? Its agent stops, and what it has not written yet is lost. Analyze now starts a new one.",
    "End run"
  );
  if (!ok) return;
  await busyButton(btn, async () => {
    try {
      await invoke("insights_end_run", { runId: run.runId });
      flashToast("Analysis ended");
    } catch (e) {
      uiAlert(`Could not end the analysis: ${e}`);
    }
  });
  await syncInsights(true);
  pollInsights();
}

/// Attach to the analyst, or reopen a finished run's — never start one. It
/// lives in the main workspace (unless moved), which openSession switches to.
async function openInsightsSession() {
  await refreshSessions();
  const act = insightsSessionAction(state.insightsStatus, state.sessions);
  if (act.kind === "attach" || act.kind === "resume") {
    claimSession(act.sid, mainWorkspaceIndex(state.workspaces));
    return openSession(act.sid, "Insights");
  }
  flashToast(
    act.kind === "elsewhere"
      ? "Another clash process runs this analysis (clash insights run in a terminal) — watch it there"
      : "The analysis session is no longer listed"
  );
  paintInsights();
}

/// Record what became of a suggestion; it leaves the page at once.
async function insightsOutcome(s, outcome, reason = null) {
  try {
    await invoke("insights_outcome", { identity: s.identity, outcome, reason });
  } catch (e) {
    uiAlert(`Insights: ${e}`);
    return false;
  }
  const list = state.insightsList;
  if (list) state.insightsList = { ...list, suggestions: (list.suggestions || []).filter((x) => x.identity !== s.identity) };
  paintInsights();
  return true;
}

async function insightsDismiss(s) {
  const reason = await uiDialog({
    message: `Dismiss “${s.title}”?`,
    detail: "It will not be suggested again. Saying why is optional — the next analysis reads it and suggests better.",
    input: "",
    placeholder: "Why not? (optional)",
    okLabel: "Dismiss",
  });
  if (reason === null) return;
  if (await insightsOutcome(s, "dismissed", reason.trim() || null)) flashToast("Dismissed — it will not be suggested again");
}

/// A card's primary action, by kind (docs/insights.md → Acting on a suggestion).
function insightsAct(s) {
  if (s.kind === "keeper") return insightsCreateKeeper(s);
  if (s.kind === "workflow") return insightsStartWorkflow(s);
  if (s.kind === "skill") return insightsInstallSkill(s);
  if (s.kind === "instruction") return insightsAddInstruction(s);
  if (s.kind === "clash-feature") return insightsBuildFeature(s);
}

/// The keeper editor, filled in; the suggestion is acted on once it is saved.
async function insightsCreateKeeper(s) {
  if (!state.keeperSettings) await loadKeepers();
  if (!(state.keeperSettings && state.keeperSettings.enabled)) {
    const pick = await uiChoice({
      message: "Keepers are off",
      detail:
        "A keeper you create now would not wake until keepers are on. Turn them on and continue, or open the keepers settings first.",
      choices: [
        { label: "Keepers settings…", value: "page" },
        { label: "Turn on and continue", value: "on", primary: true },
      ],
    });
    if (pick === "page") return openKeepersTab();
    if (pick !== "on") return;
    await setKeeperSettings({ enabled: true });
  }
  await editKeeperFlow(insightsKeeperView(s), { onSaved: () => insightsOutcome(s, "acted") });
}

/// *Start planning*: the item, where it was drafted for (else the
/// workspace), and its planning agent — one click, no dialogs.
async function insightsStartWorkflow(s) {
  const home = ws();
  const d = workflowItemDraft(s);
  const repo = (await insightsItemHome(s)) || (await pickWorkflowHome());
  if (!repo) return;
  await insightsStartItem(s, { ...repo, title: d.title, description: d.description, home });
}

/// Where a suggestion's item is created without asking (`{ project,
/// repoPath }`): a workflow's drafted folder, else the workflow workspace;
/// an idea for clash's checkout, found by its origin. Null when a folder has
/// to be picked, and for the other kinds.
async function insightsItemHome(s) {
  const known = wfRepoCandidates();
  const at = (dir) => ({ project: known.get(dir) || repoBaseName(dir), repoPath: dir });
  if (s.kind === "workflow") {
    const d = workflowItemDraft(s);
    if (d.repoPath) return at(d.repoPath);
    const wsDir = await invoke("get_workflow_workspace").catch(() => "");
    return wsDir ? { project: repoBaseName(wsDir), repoPath: "" } : null;
  }
  if (s.kind === "clash-feature") {
    const found = await invoke("insights_clash_checkout", { candidates: [...known.keys()] }).catch(() => null);
    return found ? at(found) : null;
  }
  return null;
}

/// *Build it*: the item in clash's own checkout, and its planning agent.
async function insightsBuildFeature(s) {
  const home = ws();
  const repo = await insightsClashCheckout(s);
  if (!repo) return;
  await insightsStartItem(s, { ...repo, ...featureItemDraft(s), home });
}

/// clash's checkout on this machine (`{ project, repoPath }`), found by its
/// origin; asked for only when none is found. Null when cancelled.
async function insightsClashCheckout(s) {
  const found = await insightsItemHome(s);
  if (found) return found;
  const repo = (state.insightsStatus && state.insightsStatus.featureRepo) || "clash";
  const ok = await uiConfirm(
    `No checkout of ${repo} was found among your sessions, workflow items and workspace. Pick the folder where clash's source is checked out — the item is built there.`,
    "Pick the folder…"
  );
  if (!ok) return null;
  const dir = await pickDirectory(state.settings.defaultCwd || state.homeDir || "", "The folder where clash's source is checked out");
  if (!dir) return null;
  const mine = await invoke("insights_clash_checkout", { candidates: [dir] }).catch(() => null);
  if (!mine) {
    uiAlert(`${dir} is not a checkout of ${repo} (its origin is another repository, or it is not a git repository).`);
    return null;
  }
  return { project: repoBaseName(mine), repoPath: mine };
}

/// Create the item, record the suggestion as acted on, open the item and
/// start its planning agent at once — autonomous, so it does not stop to ask
/// before writing the plan; the plan comes back for review. `home`: the
/// workspace the click happened in.
async function insightsStartItem(s, { project, repoPath, title, description, home }) {
  let item;
  try {
    item = await invoke("create_workflow_item", {
      project,
      title,
      repoPath,
      mode: "full",
      plan: null,
      planFile: null,
      description,
    });
  } catch (e) {
    uiAlert(`Could not create the item: ${e}`);
    return;
  }
  await insightsOutcome(s, "acted");
  await refreshWorkflows();
  openWorkflowTab(item);
  await launchWfAgent(wfItem(item.project, item.slug) || item, "plan", null, null, { agent: null, interactive: false, home });
  flashToast(`“${(item.meta && item.meta.title) || title}” is planning — its plan comes back to you for review`);
}

/// The SKILL.md, rendered and as source, and the agent it is installed for.
async function insightsInstallSkill(s) {
  const draft = s.skill;
  const harness = await keeperHarnessOptions().catch(() => null);
  const choice = insightsAgentChoices(harness, state.insightsStatus && state.insightsStatus.agent);
  let agent = choice.value;
  const d = keeperDialog(`Install the skill “${draft.name}”`);
  d.save.textContent = "Install";
  if (draft.description) d.body.appendChild(keeperEl("p", "ins-dialog-lead", draft.description));
  const where = keeperEl("p", "ins-dialog-note");
  const sayWhere = () => {
    const a = choice.items.find((x) => x.id === agent);
    where.textContent = `Written to ${a ? a.label : agent}'s skills folder as ${draft.name}/SKILL.md. A skill of that name already there is never replaced: the install is refused.`;
  };
  keeperField(d.body, "Install for", keeperSegmented(choice.items, agent, (id) => ((agent = id), sayWhere())));
  d.body.appendChild(where);
  sayWhere();
  const md = keeperEl("div", "wf-md ins-preview");
  renderMarkdown(md, skillFrontmatter(draft.body).body);
  const src = keeperEl("pre", "ins-preview ins-source hidden", draft.body);
  const show = (id) => {
    md.classList.toggle("hidden", id !== "read");
    src.classList.toggle("hidden", id !== "src");
  };
  keeperField(d.body, "What it says", keeperSegmented([{ id: "read", label: "Preview" }, { id: "src", label: "SKILL.md source" }], "read", show));
  d.body.append(md, src);
  d.save.onclick = () =>
    busyButton(d.save, async () => {
      try {
        const path = await invoke("insights_install_skill", { agent, name: draft.name, body: draft.body });
        d.close();
        flashToast(`Installed ${draft.name} — ${path}`);
        insightsOutcome(s, "acted");
      } catch (e) {
        d.fail(`${e}`);
      }
    });
}

/// The line and the CLAUDE.md it goes into; confirming appends it.
function insightsAddInstruction(s) {
  const draft = s.instruction;
  const form = { scope: draft.scope === "project" ? "project" : "user", project: draft.project || "", text: draft.text || "" };
  const d = keeperDialog("Add an instruction for your agents");
  d.save.textContent = "Append";
  d.body.appendChild(
    keeperEl("p", "ins-dialog-lead", "Your agents read CLAUDE.md at the start of every session, so this is something you will not have to say again.")
  );
  const text = document.createElement("textarea");
  text.rows = 3;
  text.className = "ins-instruction";
  text.value = form.text;
  text.oninput = () => (form.text = text.value);
  keeperField(d.body, "The line", text, "appended as written — edit it here if you like");
  const target = keeperEl("div", "ins-target");
  const projSlot = keeperEl("div");
  const sayTarget = () => {
    projSlot.classList.toggle("hidden", form.scope !== "project");
    const t = instructionTarget(form.scope, form.project);
    target.replaceChildren(
      ...(t ? [keeperEl("span", "", "Appends to"), keeperEl("code", "", t)] : [keeperEl("span", "", "Pick the project whose CLAUDE.md gets the line")])
    );
  };
  keeperField(
    d.body,
    "Read by",
    keeperSegmented(
      [
        { id: "user", label: "Every project", title: "~/.claude/CLAUDE.md — read in every session" },
        { id: "project", label: "One project", title: "The project's CLAUDE.md — read in that project's sessions" },
      ],
      form.scope,
      (id) => ((form.scope = id), sayTarget())
    )
  );
  const projRow = keeperEl("div", "input-with-btn");
  const proj = Object.assign(document.createElement("input"), { type: "text", value: form.project, placeholder: "the project's folder", spellcheck: false });
  proj.oninput = () => ((form.project = proj.value), sayTarget());
  const browse = keeperEl("button", "icon-btn");
  browse.type = "button";
  browse.title = "Choose a folder";
  browse.innerHTML = svgIcon("folder", 14);
  browse.onclick = async () => {
    const picked = await pickDirectory(proj.value, "The project whose CLAUDE.md gets the line");
    if (picked) {
      proj.value = picked;
      form.project = picked;
      sayTarget();
    }
  };
  projRow.append(proj, browse);
  keeperField(projSlot, "Project", projRow);
  d.body.append(projSlot, target);
  sayTarget();
  d.save.onclick = () =>
    busyButton(d.save, async () => {
      if (!form.text.trim()) return d.fail("The line is empty");
      if (form.scope === "project" && !form.project.trim()) return d.fail("Pick the project whose CLAUDE.md gets the line");
      try {
        const path = await invoke("insights_add_instruction", {
          scope: form.scope,
          project: form.scope === "project" ? form.project.trim() : null,
          text: form.text.trim(),
        });
        d.close();
        flashToast(`Added to ${path}`);
        insightsOutcome(s, "acted");
      } catch (e) {
        d.fail(`${e}`);
      }
    });
}

// ── Usage ───────────────────────────────────────────────────────────
// The page's second face: figures computed by clash from the transcripts
// (docs/insights.md → Usage). No agent runs; the model is insights-usage.js.

/// Switch the page between its suggestions and its figures.
function setInsightsTab(id) {
  insightsTab = id === "usage" ? "usage" : "suggestions";
  if (insightsTab !== "usage") stopUsageLive();
  if (!insightsPage) return;
  // Each face repaints from nothing: the other one's body is on screen.
  insightsPage._insightsSig = null;
  if (insightsTab === "usage" && !insightsUsage.report && !insightsUsage.loading)
    loadInsightsUsage((state.insightsSettings && state.insightsSettings.days) || 14);
  renderInsights(insightsPage);
}

/// Read the figures for `days` under the current filter; one read at a
/// time, the last asked wins.
function loadInsightsUsage(days, force = false) {
  const want = Math.round(Number(days)) || 14;
  const filter = usageFilterOf(insightsUsage.filter);
  const key = `${want}:${usageFilterKey(filter)}`;
  if (!force && insightsUsage.report && insightsUsage.read === key) return Promise.resolve();
  insightsUsage.days = want;
  insightsUsage.read = key;
  insightsUsage.error = "";
  const read = (async () => {
    try {
      const report = await invoke("insights_usage", { days: want, filter });
      if (insightsUsage.loading !== read) return;
      insightsUsage.report = report;
    } catch (e) {
      if (insightsUsage.loading !== read) return;
      insightsUsage.error = `${e}`;
    }
  })().finally(() => {
    if (insightsUsage.loading !== read) return;
    insightsUsage.loading = null;
    if (insightsPage) renderInsights(insightsPage);
  });
  insightsUsage.loading = read;
  if (insightsPage) renderInsights(insightsPage);
  return read;
}

/// The Usage face: the header's period and status, then the figures.
function renderInsightsUsage(el, shell) {
  const u = insightsUsage;
  for (const b of [shell.run, shell.end, shell.session]) b.classList.add("hidden");
  shell.intro.classList.add("hidden");
  const days = u.days || (state.insightsSettings && state.insightsSettings.days) || 14;
  const periods = usagePeriods(days);
  const periodSig = periods.map((p) => p.days).join();
  if (shell.period.dataset.sig !== periodSig) {
    shell.period.dataset.sig = periodSig;
    shell.period.innerHTML = "";
    for (const p of periods) shell.period.appendChild(new Option(`Last ${p.label}`, String(p.days)));
  }
  shell.period.value = String(days);
  shell.period.disabled = !!u.loading;
  if (!shell.refresh.dataset.busy) shell.refresh.disabled = !!u.loading;
  shell.status.className = `ins-status${u.loading ? " running" : u.error ? " failed" : ""}`;
  shell.status.textContent = u.loading ? "Reading transcripts…" : u.error ? "Could not read the usage" : usageHeadline(u.report);
  shell.status.title = u.error || "";
  const sig = JSON.stringify(["usage", !!u.loading, u.error, u.report, u.view, u.hourDay, usageFilterKey(u.filter)]);
  if (el._insightsSig === sig) return;
  el._insightsSig = sig;
  const body = shell.body;
  body.replaceChildren();
  if (u.error) {
    const note = keeperEl("div", "team-note warn ins-failed");
    note.appendChild(keeperEl("span", "ins-failed-text", `The usage could not be read: ${u.error}`));
    body.appendChild(note);
  }
  if (!u.report) {
    if (u.loading) body.innerHTML = loaderMarkup(`Reading the last ${days} days of transcripts…`, { rows: 4 });
    return;
  }
  if (u.loading) body.classList.add("ins-stale");
  else body.classList.remove("ins-stale");
  const filters = usageFilterBarEl(u.report);
  if (filters) body.appendChild(filters);
  if (usageEmpty(u.report)) {
    stopUsageLive();
    body.appendChild(
      usageFilterEmpty(u.filter)
        ? insightsStateEl("activity", "Nothing in this period", [`No agent session wrote anything in the last ${days} days. Pick a longer period, or come back after some work.`])
        : insightsStateEl("activity", "Nothing matches the filter", [`No session of the last ${days} days matches what the filter keeps. Take a filter off, or pick a longer period.`])
    );
    return;
  }
  body.appendChild(usageTilesEl(u.report));
  body.appendChild(usageTimeEl(u.report));
  body.appendChild(usageSpreadEl(u.report));
  const grid = keeperEl("div", "usage-grid");
  for (const t of usageTables(u.report)) grid.appendChild(usageTableEl(t.title, t.hint, t.rows));
  const tools = usageTools(u.report);
  if (tools.length) grid.appendChild(usageTableEl("Tools agents used most", "calls", tools));
  body.appendChild(grid);
  body.appendChild(usageRhythmEl(u.report));
  const lists = keeperEl("div", "usage-grid");
  for (const l of usageSessions(u.report)) lists.appendChild(usageSessionsEl(l));
  body.appendChild(lists);
  const unpriced = usageUnpriced(u.report);
  body.appendChild(
    keeperEl(
      "p",
      "usage-note",
      [
        "Cost is what the tokens are worth at each model's public API price: on a subscription you pay the plan's flat fee instead. Working time counts the stretches where a session kept writing, pauses over five minutes left out.",
        unpriced,
      ]
        .filter(Boolean)
        .join(" ")
    )
  );
}

/// A section's heading: its name and what qualifies it.
function usageHeadEl(title, hint) {
  const head = keeperEl("div", "ins-group");
  head.appendChild(keeperEl("b", "", title));
  if (hint) head.appendChild(keeperEl("span", "", hint));
  return head;
}

/// The headline figures, one tile each.
function usageTilesEl(report) {
  const row = keeperEl("div", "usage-tiles");
  for (const t of usageTiles(report)) {
    const tile = keeperEl("div", `usage-tile tile-${t.id}`);
    tile.title = t.title || "";
    tile.append(keeperEl("span", "usage-tile-label", t.label), keeperEl("b", "usage-tile-value", t.value));
    if (t.hint) tile.appendChild(keeperEl("span", "usage-tile-hint", t.hint));
    row.appendChild(tile);
  }
  return row;
}

/// Per session: the lowest, the median, the average, nine in ten, the highest.
function usageSpreadEl(report) {
  const box = keeperEl("div", "usage-box");
  box.appendChild(usageHeadEl("Per session", "sessions that called a model"));
  const table = keeperEl("div", "usage-spread");
  for (const h of ["", "Lowest", "Median", "Average", "90% under", "Highest"]) table.appendChild(keeperEl("span", "usage-spread-head", h));
  for (const r of usageSpread(report)) {
    table.appendChild(keeperEl("span", "usage-spread-label", r.label));
    for (const v of [r.min, r.median, r.avg, r.p90, r.max]) table.appendChild(keeperEl("span", "usage-spread-value", v));
  }
  box.appendChild(table);
  return box;
}

/// A row of columns: `bars` each a height (0–1), a tick and a hover line;
/// with `onPick`, a column is a button that passes its bar.
function usageColumnsEl(bars, cls = "", onPick = null) {
  const plot = keeperEl("div", `usage-cols ${cls}`.trim());
  for (const b of bars) {
    const col = keeperEl(onPick ? "button" : "div", "usage-col" + (b.now ? " now" : ""));
    col.title = b.title;
    if (onPick) {
      col.type = "button";
      col.onclick = () => onPick(b);
    }
    const bar = keeperEl("span", "usage-col-bar");
    bar.style.height = `${Math.round(b.height * 100)}%`;
    if (!b.height) bar.classList.add("none");
    col.append(bar, keeperEl("span", "usage-col-tick", b.tick));
    plot.appendChild(col);
  }
  return plot;
}

/// Over time: the window day by day, one day hour by hour, or the last
/// hour minute by minute (the live view, which polls on its own).
function usageTimeEl(report) {
  const u = insightsUsage;
  const box = keeperEl("div", "usage-box usage-time");
  const head = keeperEl("div", "usage-time-head");
  head.appendChild(keeperEl("b", "usage-time-title", "Over time"));
  const seg = keeperSegmented(
    [
      { id: "daily", label: "Daily", title: "The period, day by day" },
      { id: "hourly", label: "Hourly", title: "One day, hour by hour" },
      { id: "live", label: "Live", title: "The last hour, minute by minute, read again every few seconds" },
    ],
    u.view,
    (id) => setUsageView(id)
  );
  head.appendChild(seg);
  const what = keeperEl("div", "usage-time-what");
  head.appendChild(what);
  box.appendChild(head);
  const measure = (m) => (m === "cost" ? "cost at list prices" : "tokens");
  if (u.view === "live") {
    stopUsageLive(false);
    what.appendChild(keeperEl("span", "usage-live-dot", ""));
    what.appendChild(keeperEl("span", "usage-time-hint", "The last hour, read every 5 seconds"));
    const live = keeperEl("div", "usage-live");
    box.appendChild(live);
    usageLiveState.box = live;
    paintUsageLive();
    pollUsageLive();
    return box;
  }
  stopUsageLive();
  if (u.view === "hourly") {
    const h = usageHours(report, u.hourDay);
    const step = (date, label, title) => {
      const b = keeperEl("button", "act-btn usage-step", label);
      b.type = "button";
      b.title = title;
      b.disabled = !date;
      b.onclick = () => setUsageView("hourly", date);
      return b;
    };
    what.append(
      step(h.prev, "‹", "The day before"),
      keeperEl("b", "usage-time-day", h.title),
      step(h.next, "›", "The day after"),
      keeperEl("span", "usage-time-hint", `${measure(h.measure)} · ${h.total} · ${h.peak}`)
    );
    box.appendChild(usageColumnsEl(h.bars, "hours24"));
    return box;
  }
  const days = usageDays(report);
  what.appendChild(keeperEl("span", "usage-time-hint", `${measure(days.measure)} · highest ${days.max} · click a day for its hours`));
  box.appendChild(usageColumnsEl(days.bars, "days", (b) => setUsageView("hourly", b.date)));
  const rows = usageDayRows(report);
  if (rows.length) {
    const list = keeperEl("div", "usage-day-rows");
    for (const r of rows) {
      const row = keeperEl("button", "usage-day-row");
      row.type = "button";
      row.title = "Show this day hour by hour";
      row.onclick = () => setUsageView("hourly", r.date);
      row.append(keeperEl("span", "usage-day-label", r.label), keeperEl("span", "usage-row-value", r.value), keeperEl("span", "usage-row-facts", r.facts));
      list.appendChild(row);
    }
    box.appendChild(list);
  }
  return box;
}

/// Open a view of time; `day` picks the hourly view's day.
function setUsageView(view, day = null) {
  insightsUsage.view = ["hourly", "live"].includes(view) ? view : "daily";
  if (day) insightsUsage.hourDay = day;
  if (insightsPage) renderInsights(insightsPage);
}

/// Keep only what `filter` keeps: the period and, when open, the live view.
function setUsageFilter(filter) {
  insightsUsage.filter = usageFilterOf(filter);
  loadInsightsUsage(insightsUsage.days, true);
  if (insightsUsage.view === "live") {
    usageLiveState.data = null;
    pollUsageLive();
  }
}

/// The filter bar: billing and agent CLI as pills, the other dimensions as
/// pickers, then a chip per value kept. Null when nothing is worth filtering.
function usageFilterBarEl(report) {
  const f = usageFilterOf(insightsUsage.filter);
  const groups = usageFilterBar(report.facets, f, usageMeasure(report));
  if (!groups.length) return null;
  const wrap = keeperEl("div", "usage-filters");
  const bar = keeperEl("div", "usage-filter-bar");
  for (const g of groups) {
    const grp = keeperEl("div", "usage-filter" + (g.active ? " active" : ""));
    grp.appendChild(keeperEl("span", "usage-filter-label", g.label));
    const keys = g.options.map((o) => String(o.key));
    if (g.pills) {
      const all = keeperEl("button", "usage-pill" + (g.active ? "" : " on"), "All");
      all.type = "button";
      all.onclick = () => setUsageFilter(usageFilterSet(f, g.dim, []));
      grp.appendChild(all);
      for (const o of g.options) {
        const pill = keeperEl("button", "usage-pill" + (o.on ? " on" : ""), o.label);
        pill.type = "button";
        pill.title = o.value ? `${o.label}: ${o.value}` : o.label;
        const k = String(o.key);
        pill.onclick = () => setUsageFilter(usageFilterSet(f, g.dim, o.on ? f[g.dim].filter((x) => x !== k) : [...f[g.dim], k], keys));
        grp.appendChild(pill);
      }
    } else {
      const pick = keeperEl("button", "usage-pill usage-filter-pick" + (g.active ? " on" : ""), `${g.summary} ▾`);
      pick.type = "button";
      pick.title = `Choose which ${g.label.toLowerCase()} values to keep`;
      pick.onclick = async () => {
        const picked = await uiCheckChoice({
          message: `Keep only these — ${g.label.toLowerCase()}`,
          detail: "Figures for the period, before any filter.",
          items: g.options.map((o) => ({ label: o.label, detail: o.value, value: String(o.key), checked: !g.active || o.on })),
          allLabel: `Every ${g.label.toLowerCase()}`,
          okLabel: "Keep",
        });
        if (picked) setUsageFilter(usageFilterSet(f, g.dim, picked, keys));
      };
      grp.appendChild(pick);
    }
    bar.appendChild(grp);
  }
  wrap.appendChild(bar);
  const chips = usageFilterChips(report.facets, f);
  if (chips.length) {
    const line = keeperEl("div", "usage-chips");
    line.appendChild(keeperEl("span", "usage-chips-label", "Only"));
    for (const c of chips) {
      const chip = keeperEl("button", "usage-chip", `${c.label} ×`);
      chip.type = "button";
      chip.title = "Take this filter off";
      chip.onclick = () => setUsageFilter(usageFilterToggle(f, c.dim, c.key));
      line.appendChild(chip);
    }
    const clear = keeperEl("button", "act-btn usage-clear", "Clear filters");
    clear.type = "button";
    clear.onclick = () => setUsageFilter({});
    line.appendChild(clear);
    wrap.appendChild(line);
  }
  return wrap;
}

/// Whether the live view is on screen and should keep reading.
function usageLiveWanted() {
  return !!insightsPage && insightsTab === "usage" && insightsUsage.view === "live" && !!usageLiveState.box;
}

/// Stop reading the live view; `forget` also drops the box it paints into.
function stopUsageLive(forget = true) {
  clearTimeout(usageLiveState.timer);
  usageLiveState.timer = null;
  if (forget) usageLiveState.box = null;
}

/// Read the last hour now, then every USAGE_LIVE_MS while it is wanted:
/// one read at a time, none while the window is hidden.
async function pollUsageLive() {
  clearTimeout(usageLiveState.timer);
  usageLiveState.timer = null;
  if (!usageLiveWanted() || usageLiveState.busy) return;
  if (!document.hidden) {
    usageLiveState.busy = true;
    const key = usageFilterKey(insightsUsage.filter);
    try {
      const data = await invoke("insights_usage_live", { filter: usageFilterOf(insightsUsage.filter) });
      if (key === usageFilterKey(insightsUsage.filter)) {
        usageLiveState.data = data;
        usageLiveState.error = "";
      }
    } catch (e) {
      usageLiveState.error = `${e}`;
    } finally {
      usageLiveState.busy = false;
    }
    // The filter changed during the read: read again for the new one.
    if (key !== usageFilterKey(insightsUsage.filter)) return pollUsageLive();
    paintUsageLive();
  }
  clearTimeout(usageLiveState.timer);
  if (usageLiveWanted()) usageLiveState.timer = setTimeout(pollUsageLive, USAGE_LIVE_MS);
}

/// Paint the live view into its box; nothing else on the page repaints.
function paintUsageLive() {
  const box = usageLiveState.box;
  if (!box || box.isConnected === false) return;
  const v = usageLive(usageLiveState.data);
  box.replaceChildren();
  if (usageLiveState.error) {
    const note = keeperEl("div", "team-note warn");
    note.textContent = `The last hour could not be read: ${usageLiveState.error}`;
    box.appendChild(note);
  }
  if (!v) {
    box.insertAdjacentHTML("beforeend", loaderMarkup("Reading the last hour…", { rows: 2 }));
    return;
  }
  const tiles = keeperEl("div", "usage-tiles");
  for (const t of v.tiles) {
    const tile = keeperEl("div", `usage-tile tile-${t.id}`);
    tile.append(keeperEl("span", "usage-tile-label", t.label), keeperEl("b", "usage-tile-value", t.value));
    if (t.hint) tile.appendChild(keeperEl("span", "usage-tile-hint", t.hint));
    tiles.appendChild(tile);
  }
  box.appendChild(tiles);
  box.appendChild(usageHeadEl("Minute by minute", `${v.measure === "cost" ? "cost at list prices" : "tokens"} · highest ${v.max} · ${v.read}`));
  box.appendChild(usageColumnsEl(v.bars, "minutes"));
  if (v.empty) {
    box.appendChild(keeperEl("p", "usage-note", "No model call in the last hour. This view fills in as soon as an agent works."));
    return;
  }
  box.appendChild(usageHeadEl("Spending now", "sessions with a model call in the last hour, latest first"));
  for (const r of v.sessions) {
    const listed = (state.sessions || []).some((x) => x.id === r.id);
    const row = keeperEl(listed ? "button" : "div", "usage-session" + (r.hot ? " hot" : ""));
    if (listed) {
      row.type = "button";
      row.title = "Open this session";
      row.onclick = () => openSession(r.id, r.name);
    }
    const top = keeperEl("span", "usage-session-top");
    top.append(keeperEl("span", "usage-session-name", r.name), keeperEl("span", "usage-row-value", r.value));
    row.append(top, keeperEl("span", "usage-row-facts", [r.facts, r.when].filter(Boolean).join(" · ")));
    box.appendChild(row);
  }
}

/// When you work: by hour of the day, by day of the week.
function usageRhythmEl(report) {
  const r = usageRhythm(report);
  const box = keeperEl("div", "usage-box");
  box.appendChild(usageHeadEl("When you work", r.busiest));
  const pair = keeperEl("div", "usage-rhythm");
  pair.append(usageColumnsEl(r.hours, "hours"), usageColumnsEl(r.weekdays, "weekdays"));
  box.appendChild(pair);
  return box;
}

/// One breakdown: a row per entry, its bar against the largest; a row a
/// filter can name toggles that filter on a click.
function usageTableEl(title, hint, rows) {
  const box = keeperEl("div", "usage-box");
  box.appendChild(usageHeadEl(title, hint));
  const f = usageFilterOf(insightsUsage.filter);
  for (const r of rows) {
    const on = !!r.filter && f[r.filter.dim].includes(r.filter.key);
    const row = keeperEl(r.filter ? "button" : "div", "usage-row" + (on ? " on" : ""));
    row.title = [r.label, r.facts, r.filter ? (on ? "click to stop filtering on it" : "click to keep only this") : ""].filter(Boolean).join(" — ");
    if (r.filter) {
      row.type = "button";
      row.onclick = () => setUsageFilter(usageFilterToggle(f, r.filter.dim, r.filter.key));
    }
    row.style.setProperty("--share", `${Math.round(r.bar * 1000) / 10}%`);
    row.append(keeperEl("span", "usage-row-label", r.label), keeperEl("span", "usage-row-value", r.value));
    if (r.share) row.appendChild(keeperEl("span", "usage-row-share", r.share));
    if (r.facts) row.appendChild(keeperEl("span", "usage-row-facts", r.facts));
    box.appendChild(row);
  }
  return box;
}

/// A list of sessions; one still listed in the sidebar opens on a click.
function usageSessionsEl(list) {
  const box = keeperEl("div", "usage-box");
  box.appendChild(usageHeadEl(list.title, ""));
  for (const r of list.rows) {
    const listed = (state.sessions || []).some((x) => x.id === r.id);
    const row = keeperEl(listed ? "button" : "div", "usage-session");
    if (listed) {
      row.type = "button";
      row.title = "Open this session";
      row.onclick = () => openSession(r.id, r.name);
    }
    const top = keeperEl("span", "usage-session-top");
    top.append(keeperEl("span", "usage-session-name", r.name), keeperEl("span", "usage-row-value", r.value));
    row.append(top, keeperEl("span", "usage-row-facts", [r.facts, r.when].filter(Boolean).join(" · ")));
    box.appendChild(row);
  }
  return box;
}
