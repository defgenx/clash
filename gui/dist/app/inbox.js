// ── Attention inbox ─────────────────────────────────────────────
// The one surface that answers "what is waiting on me". Everything it shows
// is already signalled somewhere — a sidebar ring, a badge, a toast, the
// board — which is exactly the problem it solves: with a dozen agents in
// flight those signals live in five places and none of them is a list. The
// ordering model is `attention.js`; this is the view.

/// The Inbox page's body while the page is open, else null. The Inbox is
/// every workspace's, so it is a page over the window and not a tab of one.
let inboxPage = null;
function inboxPageEl() {
  return inboxPage;
}

/// Open the Inbox page (docs/gui.md → Attention inbox).
async function openInbox() {
  closePages("inbox");
  const el = $("inbox-page-body");
  $("inbox-page").classList.remove("hidden");
  $("inbox-btn").classList.add("open");
  if (inboxPage) return renderInbox(el);
  inboxPage = el;
  // The shell built last time went with the page.
  el._inbox = null;
  el.innerHTML = loaderMarkup("Gathering what needs you…", { rows: 4 });
  // Workflow items load lazily when the sidebar section is first opened.
  // The inbox is global, so it must not silently omit them just because
  // that section was never expanded.
  if (!state.workflows.length) await refreshWorkflows();
  if (inboxPage === el) renderInbox(el);
}

/// Put the Inbox page away; what it led to is underneath.
function closeInbox() {
  if (!inboxPage) return;
  inboxPage = null;
  $("inbox-page").classList.add("hidden");
  $("inbox-btn").classList.remove("open");
  $("inbox-page-body").innerHTML = "";
}

function toggleInbox() {
  if (inboxPage) closeInbox();
  else openInbox();
}

/// The rows, from live frontend state. Called on every session refresh and
/// every workflow change while the tab is open — cheap (a fold over two
/// arrays already in memory) and it has no text inputs to blur.
function inboxRows() {
  return attentionRows({
    sessions: state.sessions,
    workflows: state.workflows,
    unread: state.unread,
    wfUnread: state.wfUnread,
    insights: state.insightsNew || null,
    teams: teamNeeds(),
    proposals: state.proposals || [],
    keepers: keeperInboxRows(state.keeperViews, Date.now()),
  });
}

/// The inbox's filter and search survive repaints; its snoozes are saved
/// (gui-state.json `inbox.snoozes`, attention.js `normalizeSnoozes`), and
/// `inboxSelected` is the keyboard's row.
const inboxFilter = { filter: "all", query: "" };
let inboxSnoozes = {};
let inboxSelected = null;

/// What the badge and the rail count: the inbox minus what is snoozed.
function inboxActiveRows() {
  return splitSnoozed(inboxRows(), inboxSnoozes, Date.now()).active;
}

function snoozeInboxRow(row, kind) {
  inboxSnoozes = { ...inboxSnoozes, [row.key]: snoozeEntry(row, kind, Date.now()) };
  saveWorkspaces();
  syncInbox();
}

function unsnoozeInboxRow(row) {
  const next = { ...inboxSnoozes };
  delete next[row.key];
  inboxSnoozes = next;
  saveWorkspaces();
  syncInbox();
}

/// Tell the backend which rows are hidden as read, when that changed: the
/// phone hides the same ones (`/api/state` → `read`, docs/remote.md).
let inboxReadSent = null;
function publishInboxRead() {
  const keys = splitSnoozed(inboxRows(), inboxSnoozes, Date.now()).snoozed.map((r) => r.key).sort();
  const sig = keys.join("\n");
  if (sig === inboxReadSent) return;
  inboxReadSent = sig;
  invoke("set_remote_inbox_read", { keys }).catch(() => (inboxReadSent = null));
}

// A paired device marked a row read, or brought it back: done here, where
// the list is kept, so every screen agrees.
listen("remote-inbox-read", (ev) => {
  const { key, read } = (ev && ev.payload) || {};
  if (typeof key !== "string") return;
  if (!read) return unsnoozeInboxRow({ key });
  const row = inboxRows().find((r) => r.key === key);
  // A row this window does not list has nothing to hide: drop the claim.
  if (row) snoozeInboxRow(row, "change");
  else (inboxReadSent = null), publishInboxRead();
});

/// The snooze choice for a row, at the pointer.
function inboxSnoozeMenu(ev, row) {
  showContextMenu(ev.clientX, ev.clientY, [
    { label: "Snooze until it changes", icon: "pause", action: () => snoozeInboxRow(row, "change") },
    { label: "Snooze for an hour", icon: "history", action: () => snoozeInboxRow(row, "hour") },
  ]);
}

/// Open what a row is about: the session, the workflow item's tab, or Insights.
function openInboxRow(r) {
  if (r.kind === "session") {
    openSession(r.sessionId, r.title);
  } else if (r.kind === "insights") {
    openInsights();
  } else if (r.kind === "proposal") {
    reviewProposal(r.proposalId);
  } else if (r.kind === "keeper") {
    openKeeperTab(r.keeperId, r.rules ? { tab: "files" } : { filter: "needs" });
  } else {
    const item = wfItem(r.project, r.slug);
    if (item) openWorkflowTab(item);
  }
  // Jumping to a row is how you acknowledge it: the unread dot and the badge
  // must drop on this click, not on the next poll tick.
  syncInbox();
}

/// The buttons a row carries (attention.js `rowActions`), plus Snooze or,
/// in the Snoozed filter, Unsnooze.
function inboxRowButtons(r, snoozed) {
  const sess = r.kind === "session" ? state.sessions.find((x) => x.id === r.sessionId) : null;
  const item = r.kind === "workflow" ? wfItem(r.project, r.slug) : null;
  const prUrls = item ? problemPrUrls(item.meta) : [];
  const out = [];
  const add = (label, title, onclick) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "inbox-action";
    b.textContent = label;
    b.title = title;
    b.onclick = (ev) => {
      ev.stopPropagation();
      onclick(ev);
    };
    out.push(b);
  };
  for (const act of rowActions(r, { running: !!(sess && sess.is_running), hasPr: prUrls.length > 0, held: !!limitHold(sess) })) {
    if (act === "followup") {
      add("Queue follow-up…", "Type the next instruction now — delivered when this session is idle (f)", () =>
        queueFollowUp(sess)
      );
    } else if (act === "stash") {
      add("Stash", "Stop this session and keep it resumable", async () => {
        if ((await teamGuard(sess, "stash")) === false) return;
        await invoke("stash_session", { sessionId: sess.id }).catch(console.error);
        dropTerminal(sess.id);
        refreshSessions();
      });
    } else if (act === "resume-later") {
      add("Continue when it resets", "Have it go on by itself once its usage limit resets", () => resumeAfterLimit(sess));
    } else if (act === "open-team") {
      add("Open team", "Its teammates, tasks and messages", () => openTeamTab(sess));
    } else if (act === "reload") {
      add("Reload", "Restart this session on the latest agent binary", () =>
        reloadSessionInteractive(sess || { id: r.sessionId })
      );
    } else if (act === "open-pr") {
      add(prUrls.length > 1 ? `Open ${prUrls.length} PRs` : "Open PR", "The pull requests this row is about", () =>
        openLinks(prUrls)
      );
    }
  }
  if (snoozed) add("Unsnooze", "Bring this row back now", () => unsnoozeInboxRow(r));
  else add("Snooze ▾", "Hide this row until it changes, or for an hour (z / ⇧Z)", (ev) => inboxSnoozeMenu(ev, r));
  return out;
}

/// The tab's fixed parts — header, filter chips, search, body — built once
/// and kept on the element, so a repaint never steals the search field's
/// focus (the PR dashboard's pattern).
function buildInboxShell(el) {
  el.innerHTML = "";
  el.classList.add("wf-board-view");
  const head = document.createElement("div");
  head.className = "wf-board-head inbox-head";
  const top = document.createElement("div");
  top.className = "wf-board-top";
  const h = document.createElement("h2");
  h.textContent = "Inbox";
  const summary = document.createElement("div");
  summary.className = "wf-board-summary";
  const search = document.createElement("input");
  search.type = "search";
  search.className = "wf-board-search";
  search.placeholder = "Filter by title, project or reason…  ( / )";
  search.value = inboxFilter.query;
  search.oninput = () => {
    inboxFilter.query = search.value;
    renderInbox(el);
  };
  const modes = document.createElement("div");
  modes.className = "wf-waves-modes inbox-modes";
  for (const [id, label, title] of [
    ["stream", "Stream", "Cards you answer where they stand"],
    ["list", "List", "Every row, by section, with filters"],
  ]) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "wf-seg";
    b.dataset.mode = id;
    b.textContent = label;
    b.title = title;
    b.onclick = () => setInboxMode(id, el);
    modes.append(b);
  }
  top.append(h, modes, summary, search);
  const filters = document.createElement("div");
  filters.className = "wf-waves-modes inbox-filters";
  head.append(top, filters);
  const stream = document.createElement("div");
  stream.className = "inbox-stream";
  stream.tabIndex = 0;
  const body = document.createElement("div");
  body.className = "inbox";
  body.tabIndex = 0;
  body.addEventListener("keydown", (e) => inboxKey(e, el));
  search.addEventListener("keydown", (e) => {
    if (e.key === "Escape" || e.key === "ArrowDown") {
      e.preventDefault();
      e.stopPropagation();
      body.focus();
    }
  });
  el.append(head, stream, body);
  return { summary, search, filters, modes, stream, mount: null, body, keys: [], rows: new Map(), snoozed: false };
}

/// The inbox's keys while its list has focus: ↑/↓ or j/k move, Enter opens,
/// z snoozes until the row changes, ⇧Z for an hour, f queues a follow-up, /
/// searches. Handled keys stop here, before the window's own shortcuts.
function inboxKey(e, el) {
  if (e.metaKey || e.ctrlKey || e.altKey) return;
  const shell = el._inbox;
  const row = shell.rows.get(inboxSelected);
  const move = { ArrowDown: 1, j: 1, ArrowUp: -1, k: -1 }[e.key];
  if (move) {
    inboxSelected = inboxMove(shell.keys, inboxSelected, move);
    renderInbox(el);
  } else if (e.key === "Enter" && row) {
    openInboxRow(row);
  } else if ((e.key === "z" || e.key === "Z") && row) {
    if (shell.snoozed) unsnoozeInboxRow(row);
    else snoozeInboxRow(row, e.key === "Z" ? "hour" : "change");
  } else if (e.key === "f" && row && row.kind === "session") {
    const sess = state.sessions.find((x) => x.id === row.sessionId);
    if (sess && sess.is_running) queueFollowUp(sess);
  } else if (e.key === "/") {
    shell.search.focus();
  } else {
    return;
  }
  e.preventDefault();
  e.stopPropagation();
}

function renderInbox(el) {
  const rows = inboxRows();
  const now = Date.now();
  const kept = pruneSnoozes(inboxSnoozes, rows, now);
  if (Object.keys(kept).length !== Object.keys(inboxSnoozes).length) {
    inboxSnoozes = kept;
    saveWorkspaces();
  }
  const v = inboxView(rows, { ...inboxFilter, snoozes: inboxSnoozes, now });
  if (!el._inbox) el._inbox = buildInboxShell(el);
  const shell = el._inbox;

  shell.summary.textContent = v.total
    ? `${v.total} waiting on you${v.blocking ? ` · ${v.blocking} blocked` : ""}`
    : "all clear";
  const streaming = inboxMode === "stream";
  for (const b of shell.modes.children) b.classList.toggle("on", b.dataset.mode === inboxMode);
  shell.search.classList.toggle("hidden", streaming);
  shell.filters.classList.toggle("hidden", streaming);
  shell.body.classList.toggle("hidden", streaming);
  shell.stream.classList.toggle("hidden", !streaming);
  if (streaming) {
    // Mounted inside the scroll box: the stream's root grows with its cards.
    if (!shell.mount) shell.mount = deskStream().mount(shell.stream.appendChild(document.createElement("div")), { page: "inbox", more: () => setInboxMode("list", el) });
    paintStream(shell.mount, rows);
    return;
  }
  shell.filters.innerHTML = "";
  const labels = { all: "All" };
  for (const g of INBOX_GROUPS) labels[g.id] = g.label;
  labels.snoozed = "Snoozed";
  for (const id of INBOX_FILTERS) {
    if (id === "snoozed" && !v.counts.snoozed && v.filter !== "snoozed") continue;
    const b = document.createElement("button");
    b.type = "button";
    b.className = `wf-seg${v.filter === id ? " on" : ""}`;
    b.innerHTML = `${escapeHtml(labels[id])} <span class="wf-seg-n">${v.counts[id]}</span>`;
    b.onclick = () => {
      inboxFilter.filter = id;
      renderInbox(el);
    };
    shell.filters.appendChild(b);
  }

  const body = shell.body;
  body.innerHTML = "";
  shell.snoozed = v.filter === "snoozed";
  shell.rows = new Map();
  shell.keys = [];
  if (!v.groups.length) {
    const empty = document.createElement("p");
    empty.className = "hint";
    empty.textContent = inboxFilter.query.trim()
      ? "nothing here matches the filter"
      : v.filter === "snoozed"
        ? "nothing is snoozed"
        : v.total
          ? "nothing in this section — the other filters still hold rows"
          : "nothing is waiting on you — every session has been answered and no workflow item is parked on a decision";
    body.appendChild(empty);
    return;
  }
  // A selection whose row is briefly absent (a list reloading) is kept, not
  // cleared: it highlights nothing until the row is back.
  for (const g of v.groups) for (const r of g.rows) shell.keys.push(r.key);

  for (const g of v.groups) {
    const label = document.createElement("div");
    label.className = "inbox-group";
    label.innerHTML = `${escapeHtml(g.label)} <span class="wf-seg-n">${g.rows.length}</span>`;
    body.appendChild(label);
    for (const r of g.rows) {
      shell.rows.set(r.key, r);
      const row = document.createElement("div");
      row.className = `inbox-row band-${r.band}${r.key === inboxSelected ? " selected" : ""}`;
      const info =
        r.kind === "session"
          ? statusInfo(state.sessions.find((x) => x.id === r.sessionId) || { status: r.status })
          : r.kind === "insights"
            ? { cls: "insights", label: "INSIGHTS" }
            : r.kind === "proposal"
              ? { cls: "insights", label: "PROPOSED" }
              : r.kind === "keeper"
                ? { cls: r.status === "failed" ? "errored" : "wf-changes", label: r.status === "failed" ? "KEEPER · FAILED" : "KEEPER · NEEDS YOU" }
                : wfStatusInfo(r.status);
      const ringCls = r.kind === "session" ? "status-ring" : "status-ring wf-ring";
      row.innerHTML =
        `<span class="${ringCls} ${info.cls}" title="${info.label}"></span>` +
        `<span class="inbox-main">` +
        `<span class="inbox-title">${escapeHtml(r.title)}${
          r.unread ? '<span class="unread-dot"></span>' : ""
        }</span>` +
        `<span class="inbox-sub">` +
        `<span class="status-label ${info.cls}">${info.label}</span>` +
        `<span class="dim">${escapeHtml(r.context)}</span>` +
        `</span>` +
        `<span class="inbox-why">${escapeHtml(r.reasons.join(" · "))}</span>` +
        `</span>` +
        `<span class="inbox-age dim">${escapeHtml(agoWords(r.since))}</span>`;
      for (const b of inboxRowButtons(r, shell.snoozed)) row.appendChild(b);
      row.title =
        r.kind === "session"
          ? "Open this session (Enter)"
          : r.kind === "insights"
            ? "Open Insights (Enter)"
            : r.kind === "proposal"
              ? "Review it in its editor (Enter) — nothing runs until you create it"
              : r.kind === "keeper"
                ? "Open this keeper on the results that need you (Enter)"
                : "Open this workflow item (Enter)";
      row.onclick = () => {
        inboxSelected = r.key;
        openInboxRow(r);
      };
      body.appendChild(row);
      // A session holding a question: answered right here, as in its conversation.
      const ask = r.kind === "session" ? questionCardFor(r.sessionId, "inbox") : null;
      if (ask) body.appendChild(ask);
    }
  }
}

// ── The stream (stream-view.js), on the desktop ─────────────────
// The Inbox tab's Stream mode and the empty pane (home) paint the same
// stream, so what you did shows in both. `inboxMode` is saved as gui-state
// `inbox.mode`; `streamSeenAt` (`inbox.seenAt`) is when you last left the
// window, and `streamSince` the moment the stream speaks from while you look.
let inboxMode = "stream";
let streamSeenAt = 0;
let streamSince = 0;
let homeMount = null;
let deskStreamView = null;

/// Away for less than this (a dialog, a quick look elsewhere) is not away.
const STREAM_AWAY_MS = 2 * 60000;
window.addEventListener("blur", () => {
  streamSeenAt = Date.now();
});
window.addEventListener("focus", () => {
  if (Date.now() - streamSeenAt >= STREAM_AWAY_MS) streamSince = streamSeenAt;
  paintStreams();
});

function setInboxMode(mode, el) {
  inboxMode = mode;
  saveWorkspaces();
  renderInbox(el);
  if (mode === "stream" && el._inbox) el._inbox.stream.focus({ preventScroll: true });
}

/// Open what a card names when it has no inbox row (an orb, a name in a sentence).
function openStreamRef(ref) {
  if (!ref) return;
  if (ref.kind === "session") {
    const s = state.sessions.find((x) => x.id === ref.id);
    openSession(ref.id, s ? displayName(s) : undefined);
  } else if (ref.kind === "keeper") openKeeperTab(ref.id, { filter: "needs" });
  else if (ref.kind === "proposal") reviewProposal(ref.id);
  else if (ref.kind === "insights") openInsights();
  else if (ref.kind === "item") {
    const cut = ref.key.lastIndexOf("/");
    const item = wfItem(ref.key.slice(0, cut), ref.key.slice(cut + 1));
    if (item) openWorkflowTab(item);
  }
}

/// This window, as the stream's host (stream-view.js `HOST`).
function deskStream() {
  if (deskStreamView) return deskStreamView;
  deskStreamView = StreamView.create({
    invoke,
    decide: async (op) => {
      wfSelfWriteAt = Date.now();
      await invoke("answer_workflow_decision", { project: op.project, slug: op.slug, id: op.id, answer: op.answer });
    },
    session: async (what, id) => {
      const s = state.sessions.find((x) => x.id === id) || { id };
      if (what === "stash") {
        if ((await teamGuard(s, "stash")) === false) throw "Kept running.";
        await invoke("stash_session", { sessionId: id });
        dropTerminal(id);
      } else if (what === "resume-later") await resumeAfterLimit(s, { ask: true });
      else if (what === "reload") await reloadSession(id);
      else await openSession(id, displayName(s));
    },
    open: (ref, row) => (row ? openInboxRow(row) : openStreamRef(ref)),
    newSession: (text) => showNewSessionModal({ firstMessage: text }),
    putOff: (row) => snoozeInboxRow(row, "change"),
    bringBack: (key) => unsnoozeInboxRow({ key }),
    actionsOn: () => true,
    talkHint: () => "What should a new session do?",
    flash: flashToast,
    repaint: paintStreams,
    refresh: () => Promise.all([refreshSessions(), refreshWorkflows()]),
    question: (sid, page) => questionCardFor(sid, page),
    step: (id) => liveStepOf(id),
    insight: (what, identity) => streamInsight(what, identity),
  });
  return deskStreamView;
}

function paintStream(mount, rows) {
  deskStream().paint(mount, { rows, sessions: state.sessions, workflows: state.workflows, since: streamSince, later: inboxSnoozes });
}

/// Paint the home, while it shows (renderPanes shows it in a lone empty pane).
function paintHomeStream() {
  const box = $("home-stream");
  if (!box || $("empty-state").style.display === "none") return;
  if (!homeMount) homeMount = deskStream().mount(box, { page: "home", limit: 4, more: () => openInbox() });
  paintStream(homeMount, inboxRows());
}

/// Both streams, after anything they read changed.
function paintStreams() {
  paintHomeStream();
  if (inboxPageEl() && inboxMode === "stream") renderInbox(inboxPageEl());
}

/// The sidebar-header button: icon plus a count pill, `hot` when something is
/// actually blocked. Blocked and total are separate numbers because a long
/// tail of finished-turn sessions would otherwise keep one number permanently
/// high — a badge that never drops is a badge nobody reads.
function renderInboxBadge() {
  const btn = $("inbox-btn");
  if (!btn) return;
  const { total, blocking } = attentionSummary(inboxActiveRows());
  btn.innerHTML =
    svgIcon("inbox", 13) +
    (total ? `<span class="inbox-pill${blocking ? " hot" : ""}">${total}</span>` : "");
  btn.classList.toggle("has-attention", total > 0);
  btn.title = total
    ? `Inbox (⌘I) — ${total} waiting on you${blocking ? `, ${blocking} blocked` : ""}`
    : "Inbox (⌘I) — nothing waiting on you";
  if (typeof syncSidebarRail === "function") syncSidebarRail();
}

/// Repaint the badge, and the tab when it is open. One call after anything
/// that can change what the inbox holds.
function syncInbox() {
  pruneQuestionCards();
  publishInboxRead();
  renderInboxBadge();
  syncWaveLive();
  if (inboxPageEl()) renderInbox(inboxPageEl());
  paintHomeStream();
}
