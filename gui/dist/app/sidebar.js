// ── Session helpers ─────────────────────────────────────────────

// A session is "actively working" when a turn is in flight — its newest
// conversation id may not be persisted to disk yet, so restarting it would
// lose the exchange. Reload deliberately skips these (see `reloadSession`).
// The same set as `SessionStatus::is_mid_turn` (src/domain/entities.rs).
const WORKING_STATUSES = new Set(["Starting", "Running", "Thinking", "Waiting", "Prompting"]);
function isActivelyWorking(s) {
  return WORKING_STATUSES.has(s.status);
}

// Subsequence fuzzy match: every char of q appears in order in hay.
function fuzzyMatch(q, hay) {
  q = q.toLowerCase();
  hay = (hay || "").toLowerCase();
  if (hay.includes(q)) return true;
  let i = 0;
  for (const c of hay) {
    if (c === q[i]) i++;
    if (i === q.length) return true;
  }
  return false;
}

function visibleSessions() {
  if (!state.query) return state.sessions;
  return state.sessions.filter((s) =>
    fuzzyMatch(
      state.query,
      `${displayName(s)} ${s.git_branch} ${s.worktree_project || s.project} ${s.summary}`
    )
  );
}

/// Stash one session (stop it, keep it resumable), after the team guard.
async function stashSessionById(sid) {
  if ((await teamGuard(state.sessions.find((x) => x.id === sid), "stash")) === false) return;
  await invoke("stash_session", { sessionId: sid }).catch(console.error);
  dropTerminal(sid);
  refreshSessions();
}

// ── Sidebar ─────────────────────────────────────────────────────

/// A small ✕ button for a section header that mass-kills `ids` after one
/// confirmation. `what` is the pluralized noun phrase shown in the dialog.
function sectionKillAllButton(ids, what, title) {
  const btn = document.createElement("button");
  btn.className = "icon-btn mini danger";
  btn.innerHTML = svgIcon("x", 13);
  btn.title = title;
  btn.onclick = (ev) => {
    ev.stopPropagation();
    massKill(ids, what);
  };
  return btn;
}

/// A small ⟳ button for a section header that hot-reloads every session in
/// the group (skipping any that are actively working) after one confirm.
function sectionReloadAllButton(ids, what, title) {
  const btn = document.createElement("button");
  btn.className = "icon-btn mini";
  btn.innerHTML = svgIcon("reload", 13);
  btn.title = title;
  btn.onclick = (ev) => {
    ev.stopPropagation();
    reloadAll(ids, what);
  };
  return btn;
}

/// The sessions by whose move they are (`moveSections`), the net between
/// yours and theirs. Each header keeps a reload-all and a remove-all.
const MOVE_NOUNS = { you: "waiting on you", them: "working", rest: "resting" };
function renderStatusSections(list, items) {
  const sections = moveSections(items);
  sections.forEach(({ move, label, rows }, i) => {
    if (i > 0 && sections[i - 1].move === "you") list.appendChild(moveNet());
    const header = document.createElement("div");
    header.className = `section-label move-${move}`;
    header.innerHTML = `${label}<span class="count">${rows.length}</span>`;
    const noun = MOVE_NOUNS[move];
    const ids = rows.map((s) => s.id);
    const plural = `session${rows.length === 1 ? "" : "s"} ${noun}`;
    header.appendChild(
      sectionReloadAllButton(ids, plural, `Reload every session ${noun} on the latest agent binary (skips any still working)`)
    );
    header.appendChild(sectionKillAllButton(ids, plural, `Remove every session ${noun}`));
    list.appendChild(header);
    for (const s of rows) list.appendChild(sessionItem(s));
  });
}

/// The line between your move and theirs.
function moveNet() {
  const net = document.createElement("div");
  net.className = "move-net";
  net.innerHTML = `<span><em>▲ with you</em> · <u>with the agents ▼</u></span>`;
  return net;
}

/// Where the work is, above the list: how much waits on you, how much on the
/// agents, and for how long the oldest of yours has waited. `balanceOf`.
/// The balance of a list: `b.you` waiting on you against `b.them` at work
/// (`themWord` names them), and how long the oldest of yours waits.
function balanceBar(b, themWord) {
  const box = document.createElement("div");
  box.className = "move-balance";
  const total = b.you + b.them;
  const share = total ? Math.round((b.you / total) * 100) : 0;
  box.style.setProperty("--you", `${share}%`);
  box.title = total
    ? `${b.you} waiting on you, ${b.them} at work${b.oldest ? `; the oldest of yours since ${shortAgo(b.oldest)} ago` : ""}`
    : "Nothing waits on you and nothing is at work";
  box.innerHTML =
    `<span class="mb-you"><b>${b.you}</b> you</span>` +
    `<span class="mb-bar${total ? "" : " empty"}"><i></i><b></b></span>` +
    `<span class="mb-them"><b>${b.them}</b> ${escapeHtml(themWord)}</span>` +
    `<span class="mb-old">${b.oldest ? `oldest <b>${escapeHtml(shortAgo(b.oldest))}</b>` : total ? "nothing waits" : "all quiet"}</span>`;
  return box;
}

function renderExternalSection(list, items) {
  if (!items.length) return;
  const header = document.createElement("div");
  header.className = "section-label external";
  header.innerHTML = `⚡ EXTERNAL<span class="count">${items.length}</span>`;
  header.title = "Agent processes running outside clash — click to take over and attach";
  // Kill every associated (wild) claude process at once — each row's
  // dynamically-associated PID is signalled, same as a per-row kill.
  header.appendChild(
    sectionKillAllButton(
      items.map((s) => s.id),
      `associated claude process${items.length === 1 ? "" : "es"}`,
      "Kill all associated claude processes"
    )
  );
  list.appendChild(header);
  for (const s of items) list.appendChild(sessionItem(s));
}

function renderSidebar() {
  sidebarPaintKey = sidebarKey();
  const list = $("session-list");
  list.innerHTML = "";

  // Sessions started outside clash that no workspace holds, hidden while
  // `sessions.show_external` is off. One moved into a workspace stays shown.
  const outside = (s) => (s.source === "Wild" || !s.registered) && sessionWorkspace(s.id) === -1;
  const visible = visibleSessions().filter((s) => state.settings.showExternal || !outside(s));
  // External (wild) claudes are segregated at the bottom, like the TUI's
  // EXTERNAL section — never interleaved with clash-managed rows.
  const wild = visible.filter((s) => s.source === "Wild");
  const managed = visible.filter((s) => s.source !== "Wild");

  if (state.query) {
    // Searching: global, across all workspaces. Items owned by another
    // workspace carry a ⌘n badge; clicking switches there and opens.
    renderStatusSections(list, managed);
    renderExternalSection(list, wild);
  } else {
    // Scoped: the active workspace's sessions, then sessions no
    // workspace has claimed yet. Other workspaces' sessions live in
    // their own workspace (switch via chips / ⌘1-9 / search).
    const mine = managed.filter((s) => ws().sessions.includes(s.id));
    list.appendChild(balanceBar(balanceOf(mine, state.workflows || []), "agents"));
    // UNASSIGNED is for sessions started outside clash: clash's own are filed
    // in a workspace (`claimStartedSessions`), unowned keepers are in KEEPERS.
    const unassigned = managed.filter(
      (s) => !s.registered && !s.keeper && !startedByKeeper(s, state.keeperViews) && sessionWorkspace(s.id) === -1
    );
    renderStatusSections(list, mine);
    if (unassigned.length) {
      const header = document.createElement("div");
      header.className = "section-label unassigned";
      header.innerHTML = `UNASSIGNED<span class="count">${unassigned.length}</span>`;
      header.title = "Started outside clash, in no workspace — opening one claims it for this workspace";
      const ids = unassigned.map((s) => s.id);
      const plural = `unassigned session${unassigned.length === 1 ? "" : "s"}`;
      header.appendChild(
        sectionReloadAllButton(
          ids,
          plural,
          "Reload all unassigned sessions on the latest agent binary (skips any still working)"
        )
      );
      header.appendChild(
        sectionKillAllButton(ids, plural, "Remove all unassigned sessions")
      );
      list.appendChild(header);
      for (const s of unassigned) list.appendChild(sessionItem(s));
    }
    renderExternalSection(list, wild);
    if (mine.length === 0 && unassigned.length === 0 && wild.length === 0) {
      const empty = document.createElement("div");
      empty.className = "list-empty";
      empty.textContent = "no sessions in this workspace — / to search all";
      list.appendChild(empty);
    }
  }

  const scoped = state.query ? visible.length : null;
  const counts = sessionCounts(state.sessions);
  const countEl = $("session-count");
  countEl.textContent = scoped !== null ? `${scoped} match${scoped === 1 ? "" : "es"}` : counts.text;
  countEl.title = scoped !== null ? "" : counts.title;
  countEl.classList.toggle("has-active", scoped === null && counts.active > 0);
  paintLive(list);
}

function sessionItem(s) {
  const wild = s.source === "Wild";
  const line = sessionLine(s);
  const item = document.createElement("div");
  item.className =
    `session-item crew tone-${line.tone}` +
    (line.tone === "ask" || line.tone === "err" ? " needs" : "") +
    (s.id === state.activeTab ? " selected" : "") +
    (wild ? " wild" : "");
  // Wild claudes are owned by another process — clicking takes over
  // (one confirm: kill the outside process, resume its conversation
  // here, terminal opens). Synthetic PID-only rows (no conversation on
  // disk yet) fall back to details.
  item.onclick = () =>
    wild
      ? s.id.startsWith("wild-pid-")
        ? showDetails(s.id)
        : adoptWild(s)
      : openSession(s.id);

  // Its mark at the left edge: a wait's heat on your move, a live dot on theirs.
  const move = moveOf(s);
  item.classList.add(`move-${move}`);
  if (move === "you") item.style.setProperty("--heat", heatOf(s.last_modified));
  const mark = document.createElement("span");
  mark.className = "row-mark";
  const badge = agentBadge(s.agent);

  const meta = document.createElement("div");
  meta.className = "session-meta";

  const name = document.createElement("div");
  name.className = "session-name";
  if (state.renaming === s.id) {
    const input = document.createElement("input");
    input.value = s.name || "";
    input.onclick = (ev) => ev.stopPropagation();
    input.onkeydown = async (ev) => {
      if (ev.key === "Enter") {
        const v = input.value.trim();
        state.renaming = null;
        if (v) {
          try {
            await invoke("rename_session", { sessionId: s.id, name: v });
          } catch (e) {
            console.error("rename failed:", e);
          }
        }
        refreshSessions();
      } else if (ev.key === "Escape") {
        state.renaming = null;
        renderSidebar();
      }
    };
    input.onblur = () => {
      if (state.renaming === s.id) {
        state.renaming = null;
        renderSidebar();
      }
    };
    name.appendChild(input);
    setTimeout(() => input.focus(), 0);
  } else {
    name.textContent = displayName(s);
    if (showsAgent(s.agent)) {
      const tag = document.createElement("span");
      tag.className = "agent-tag";
      tag.textContent = badge.short;
      tag.title = badge.title;
      name.appendChild(tag);
    }
    name.ondblclick = (ev) => {
      ev.stopPropagation();
      startRename(s.id);
    };
  }

  // Where it stands, in a sentence; on their move, the step it is on
  // (`paintLive` fills it in place, from `liveSteps`).
  const say = document.createElement("div");
  say.className = "row-say";
  const verb = document.createElement("b");
  verb.className = "row-verb";
  verb.textContent = line.say;
  say.appendChild(verb);
  const more = document.createElement("span");
  more.className = "row-more";
  if (line.more) more.textContent = `· ${line.more}`;
  if (move === "them" && !wild) more.dataset.live = s.id;
  say.appendChild(more);
  const st = statusInfo(s);
  if (st.detail) say.title = st.detail;
  // How long since it last moved: on your move, how long it has waited.
  const ago = document.createElement("span");
  ago.className = "row-ago";
  ago.textContent = shortAgo(s.last_modified);
  ago.title = move === "you" ? "How long it has waited on you" : "Since it last moved";

  const sub = document.createElement("div");
  sub.className = "session-sub";
  if (s.keeper) {
    const kb = document.createElement("span");
    kb.className = "keeper-badge";
    kb.textContent = "◉";
    kb.title = "A keeper — clash wakes it and stashes it when idle (◉ Keepers view)";
    sub.appendChild(kb);
  }
  const startedBy = startedByKeeper(s, state.keeperViews);
  if (startedBy) {
    const kb = document.createElement("span");
    kb.className = "keeper-badge";
    kb.textContent = "◉→";
    kb.title = `Started by the keeper ${(keeperViewById(startedBy) || { keeper: { name: startedBy } }).keeper.name}`;
    sub.appendChild(kb);
  }
  const mates = Number(s.teammates) || 0;
  if (mates > 0) sub.appendChild(teamCountChip(s, mates));
  // Queued follow-ups: the whole point is to be visible while the session is
  // busy, which is exactly when you are looking at this list and not at the
  // terminal.
  const queuedCount = (state.queued[s.id] || []).length;
  if (queuedCount) {
    const chip = document.createElement("span");
    chip.className = "queued-chip";
    chip.textContent = `⧖${queuedCount}`;
    chip.title = `${queuedCount} follow-up${
      queuedCount === 1 ? "" : "s"
    } queued — delivered when this session is next idle. Click to review.`;
    chip.onclick = (ev) => {
      ev.stopPropagation();
      reviewFollowUps(s);
    };
    sub.appendChild(chip);
  }
  const owner = sessionWorkspace(s.id);
  if (owner >= 0 && owner !== state.activeWs) {
    const wsBadge = document.createElement("span");
    wsBadge.className = "ws-badge";
    wsBadge.textContent = `⌘${owner + 1} ${state.workspaces[owner].name}`;
    wsBadge.title = "Owned by another workspace — click opens it there";
    sub.appendChild(wsBadge);
  }
  const pr = state.prUrls.get(s.id);
  if (pr) {
    const chip = document.createElement("span");
    chip.className = "pr-chip";
    chip.textContent = `⇄ PR #${pr.split("/").pop()}`;
    chip.title = `${pr} — click to open in the browser panel`;
    chip.onclick = (ev) => {
      ev.stopPropagation();
      openLink(pr);
    };
    sub.appendChild(chip);
  }
  if (s.git_branch) {
    const branch = document.createElement("span");
    branch.className = "branch";
    branch.textContent = s.git_branch;
    sub.appendChild(branch);
  }
  const proj = document.createElement("span");
  proj.className = "proj";
  proj.textContent = s.worktree_project || folderName(s.cwd || s.project_path) || s.project;
  proj.title = s.cwd || s.project_path || s.project;
  sub.appendChild(proj);

  meta.append(name, say, sub);

  if (state.unread.has(s.id)) {
    const dot = document.createElement("span");
    dot.className = "unread-dot";
    dot.title = "Needs attention";
    meta.querySelector(".session-name").appendChild(dot);
  }

  // A single kebab replaces the row of hover buttons — every action
  // lives in the same menu UI as the tab/workspace context menus.
  // Right-clicking the row opens it too.
  const actions = document.createElement("div");
  actions.className = "session-actions";
  // Reload: restart this session on the latest Claude, resuming its
  // conversation. Wild (externally-owned) rows have nothing for us to
  // restart — take-over is their action instead.
  if (!wild) {
    const reload = document.createElement("button");
    reload.innerHTML = svgIcon("reload", 14);
    reload.title = "Reload — restart on the latest agent binary, resuming the conversation";
    reload.onclick = (ev) => {
      ev.stopPropagation();
      reloadSessionInteractive(s);
    };
    actions.appendChild(reload);
  }
  const kebab = document.createElement("button");
  kebab.innerHTML = svgIcon("kebab", 16);
  kebab.title = "Actions";
  kebab.onclick = (ev) => {
    ev.stopPropagation();
    const r = kebab.getBoundingClientRect();
    sessionMenu(s, r.left, r.bottom + 4);
  };
  actions.appendChild(kebab);
  item.oncontextmenu = (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    sessionMenu(s, ev.clientX, ev.clientY);
  };

  item.appendChild(mark);
  item.appendChild(meta);
  item.appendChild(ago);
  item.appendChild(actions);
  return item;
}

/// The last path component of `p`, for a row; "" without one.
function folderName(p) {
  return String(p || "").replace(/\/+$/, "").split("/").pop() || "";
}

// What each session on their move is doing: its newest step, read from its
// transcript. Session id → { stamp, text, at }.
const liveSteps = new Map();
const LIVE_EVERY_MS = 5000;

/// Read, at most every `LIVE_EVERY_MS`, the step each working session is on.
/// `get_session_turns` with the last stamp answers without turns while the
/// transcript has not moved.
function readLiveSteps(sessions) {
  const now = Date.now();
  const working = sessions.filter((s) => s.source !== "Wild" && s.is_running && moveOf(s, now) === "them");
  const ids = new Set(working.map((s) => s.id));
  for (const id of [...liveSteps.keys()]) if (!ids.has(id)) liveSteps.delete(id);
  for (const s of working) {
    const had = liveSteps.get(s.id);
    if (had && (had.reading || now - had.at < LIVE_EVERY_MS)) continue;
    const entry = { ...(had || { stamp: null, text: "" }), at: now, reading: true };
    liveSteps.set(s.id, entry);
    invoke("get_session_turns", { project: s.project, sessionId: s.id, count: 1, stamp: entry.stamp })
      .then((t) => {
        if (t && Array.isArray(t.turns)) {
          const turn = t.turns[t.turns.length - 1];
          const steps = (turn && turn.steps) || [];
          entry.text = stepLine(steps[steps.length - 1], turn && turn.end === "working");
          entry.stamp = t.stamp || null;
        }
      })
      .catch(() => {})
      .finally(() => {
        entry.reading = false;
        paintLive();
        syncInbox();
      });
  }
}

/// The step a working session is on, in words; "" while unknown.
function liveStepOf(id) {
  const e = liveSteps.get(id);
  return (e && e.text) || "";
}

/// The agent of workflow item `key` (`<project>/<slug>`) that is working
/// now, or null.
function itemWorkingAgent(key) {
  const now = Date.now();
  return (state.sessions || []).find((x) => x.workflow_item === key && x.is_running && moveOf(x, now) === "them") || null;
}

/// Write every row's live step in place.
function paintLive(root = document) {
  for (const el of root.querySelectorAll("[data-live]")) {
    const text = liveStepOf(el.dataset.live);
    if (el.textContent !== text) el.textContent = text;
  }
}

/// Sidebar session action menu (kebab button / right-click on the row).
function sessionMenu(s, x, y) {
  const pr = state.prUrls.get(s.id);
  showContextMenu(x, y, [
    { label: "Rename session…", icon: "pencil", action: () => startRename(s.id) },
    { label: "Details", icon: "info", action: () => showDetails(s.id) },
    ...faceMenuItems(s),
    ...(s.team ? [{ label: "Open team", icon: "users", action: () => openTeamTab(s) }] : []),
    ...(s.source !== "Wild"
      ? [
          {
            label: "Reload (restart on latest agent binary)",
            icon: "reload",
            action: () => reloadSessionInteractive(s),
          },
        ]
      : []),
    ...(pr
      ? [{ label: `Open PR #${pr.split("/").pop()}`, icon: "pr", action: () => openLink(pr) }]
      : []),
    ...(s.source === "Wild" && !s.id.startsWith("wild-pid-")
      ? [{ label: "Take over wild claude", icon: "zap", action: () => adoptWild(s) }]
      : []),
    // A wild row's id is the process's, not a session's — take it over first.
    ...(s.source !== "Wild" ? [null, ...moveToWorkspaceItems(s.id)] : []),
    null,
    ...(limitHold(s) ? [{ label: "Continue when its limit resets", icon: "clock", action: () => resumeAfterLimit(s) }] : []),
    ...(s.is_running
      ? [
          {
            label: "Queue follow-up…",
            icon: "pencil",
            action: () => queueFollowUp(s),
          },
        ]
      : []),
    ...((state.queued[s.id] || []).length
      ? [
          {
            label: `Cancel a queued follow-up… (${(state.queued[s.id] || []).length})`,
            icon: "x",
            action: () => reviewFollowUps(s),
          },
        ]
      : []),
    ...(s.is_running
      ? [
          {
            label: "Stash (stop, keep resumable)",
            icon: "pause",
            action: () => stashSessionById(s.id),
          },
        ]
      : []),
    {
      label: "Remove session…",
      icon: "alert",
      danger: true,
      action: async () => {
        const guard = await teamGuard(s, "kill");
        if (guard === false) return;
        if (guard === null && !(await confirmKillSession(`Remove session "${displayName(s)}"? It stops and leaves clash — Stash keeps it resumable.`))) return;
        await invoke("kill_session", { sessionId: s.id }).catch(console.error);
        dropTerminal(s.id);
        refreshSessions();
      },
    },
  ]);
}

// ── Queued follow-up prompts ────────────────────────────────────
// Type the next instruction while the agent is still working; the backend
// delivers it to the PTY the moment that session is idle at its input prompt
// (`clash::application::prompt_queue` owns the decision and the safety rules).
// The queue lives in the backend — this is a mirror for the row badges, so a
// delivery by the backend can never leave the UI claiming something is still
// pending.

/// Pull the whole queue map. `repaint` is false on the session-poll path,
/// where the caller repaints everything a moment later anyway.
async function refreshQueuedPrompts({ repaint = true } = {}) {
  try {
    state.queued = await invoke("list_queued_prompts");
  } catch (e) {
    console.error("list_queued_prompts failed:", e);
    return;
  }
  if (repaint) {
    renderSidebar();
    syncInbox();
  }
}

/// Compose a follow-up for one session. Multi-line by construction: this text
/// becomes a message to Claude, and a single-line field would make a prompt
/// with a list in it impossible to write (the change-request composer learned
/// the same lesson).
async function queueFollowUp(s) {
  const pending = (state.queued[s.id] || []).length;
  const text = await uiTextPrompt(
    `Follow-up for “${displayName(s)}” — delivered when this session is next idle` +
      (pending ? ` (${pending} already queued)` : ""),
    "",
    "Queue"
  );
  if (text === null) return;
  try {
    const n = await invoke("queue_prompt", { sessionId: s.id, text });
    flashToast(`Follow-up queued (${n}) — delivers when the session goes idle`);
  } catch (e) {
    uiAlert(`Queue failed: ${e}`);
  }
  await refreshQueuedPrompts();
}

/// *Continue when it resets* (`prompt_queue::enqueue_resume`). `ask`: the
/// caller shows a refusal itself.
async function resumeAfterLimit(s, { ask = false } = {}) {
  try {
    const at = await invoke("resume_after_limit", { sessionId: s.id });
    flashToast(`“${displayName(s)}” goes on at ${clockWords(at)}`);
  } catch (e) {
    if (ask) throw e;
    flashToast(String(e));
  }
  await refreshQueuedPrompts();
}

/// Review what is queued for a session and drop one entry. Cancelling by
/// position is why the list is worth showing at all: with three queued you
/// want to remove the second, not start over.
async function reviewFollowUps(s) {
  const pending = state.queued[s.id] || [];
  if (!pending.length) {
    flashToast("No follow-ups queued for this session");
    return;
  }
  const picked = await uiListChoice({
    message: `Cancel which follow-up for “${displayName(s)}”?`,
    items: pending.map((text, i) => ({
      label: `${i + 1}. ${text.split("\n")[0].slice(0, 80)}`,
      detail: text.includes("\n") ? `${text.split("\n").length} lines` : "",
      value: i,
    })),
  });
  if (picked === null) return;
  try {
    await invoke("cancel_queued_prompt", { sessionId: s.id, index: picked });
    flashToast("Follow-up cancelled");
  } catch (e) {
    // A delivery can land between rendering the list and the click; that is an
    // ordinary outcome, so say what happened rather than raising an alert.
    flashToast(String(e));
  }
  await refreshQueuedPrompts();
}

function startRename(id) {
  state.renaming = id;
  renderSidebar();
}

// One refresh at a time: a poll that lands while the previous one is still
// scanning is folded into a single follow-up instead of queueing behind it.
let sessionRefreshRunning = false;
let sessionRefreshAgain = false;
let sessionRefreshAt = 0;
async function refreshSessions() {
  if (sessionRefreshRunning) {
    sessionRefreshAgain = true;
    return;
  }
  sessionRefreshRunning = true;
  try {
    do {
      sessionRefreshAgain = false;
      sessionRefreshAt = Date.now();
      await refreshSessionsOnce();
    } while (sessionRefreshAgain);
  } finally {
    sessionRefreshRunning = false;
  }
}

// A status file changed: refresh now, but not within this long of the last
// refresh. A queued prompt is delivered only between two refreshes spaced by
// MIN_SAMPLE_GAP_MS (main.rs), so closer ones would hold it back.
const LIVE_REFRESH_GAP_MS = 1100;
let liveRefresh = null;
function refreshSessionsLive() {
  if (liveRefresh) return;
  const wait = Math.max(0, sessionRefreshAt + LIVE_REFRESH_GAP_MS - Date.now());
  liveRefresh = setTimeout(() => {
    liveRefresh = null;
    refreshSessions();
  }, wait);
}

/// Everything `renderSidebar` reads. A refresh whose key is unchanged skips
/// the rebuild; the minute keeps age labels moving.
let sidebarPaintKey = "";
function sidebarKey() {
  return JSON.stringify([
    Math.floor(Date.now() / 60000),
    state.sessions,
    state.query,
    state.renaming,
    state.queued,
    [...state.unread],
    [...state.prUrls],
    state.workspaces.map((w) => w.sessions),
    state.activeWs,
    state.activeTab,
    (state.workflows || []).map((i) => [wfMoveOf(i), i.meta && i.meta.updatedAt]),
  ]);
}

async function refreshSessionsOnce() {
  try {
    const sessions = await invoke("list_sessions");
    // Attention transitions: flash title when a session starts prompting
    let attention = 0;
    for (const s of sessions) {
      const prev = state.prevStatuses.get(s.id);
      if (s.status === "Prompting" || s.status === "Waiting") attention++;
      state.prevStatuses.set(s.id, s.status);
      void prev;
    }
    document.title =
      attention > 0 && state.settings.titleAttention ? `clash (${attention}!)` : "clash";
    state.sessions = sessions;
    readLiveSteps(sessions);
    await refreshQueuedPrompts({ repaint: false });

    // Prune workspace ownership of sessions gone from the list for 3
    // consecutive refreshes (killed/removed) — tolerates transient
    // daemon hiccups without orphaning the workspace's session list.
    const known = new Set(sessions.map((s) => s.id));
    const owned = state.workspaces.flatMap((w) => w.sessions);
    const missing = [];
    const vanished = new Set();
    for (const w of state.workspaces) {
      for (const id of [...w.sessions]) {
        // Shell terminals, browser and view tabs are never in the session list
        if (!isRealSessionId(id)) continue;
        if (known.has(id)) {
          state.missingStreak.delete(id);
          continue;
        }
        const streak = (state.missingStreak.get(id) || 0) + 1;
        state.missingStreak.set(id, streak);
        // An open tab stays owned while it is open — losing its owner would
        // show it in whichever workspace is on screen. It still gets its three
        // ticks to transfer; closing the tab is what lets it be dropped.
        if (state.open.has(id)) {
          if (streak <= 3) missing.push(id);
          continue;
        }
        missing.push(id);
        if (streak >= 3) vanished.add(id);
      }
    }
    // A missing id is not necessarily a dead session: a `/clear` (hook
    // re-key) or a resume fork moves the conversation to a NEW id, and the
    // old one simply stops being listed. Resolve each forward and transfer
    // ownership to the id it became, so the session stays in its workspace.
    //
    // The transfer does not wait for the 3-cycle grace, because by then the
    // damage is already on screen: the new id is in the list from the first
    // tick, owned by nobody, sitting under UNASSIGNED as a session the user
    // never started. A rename is evidence, not a guess. *Dropping* ownership
    // is the irreversible half and keeps the grace. Unowned rows are resolved
    // too, because a live row can move *back* to its older PTY id (see
    // `ownershipTransfers`).
    //
    // The probe is bounded: an id is either transferred or dropped within
    // three ticks (an open tab just stops being asked about), so `missing`
    // cannot keep asking forever. A failed resolve
    // defers everything to the next tick rather than guessing "dead".
    const unowned = sessions
      .filter((s) => s.source !== "Wild" && !owned.includes(s.id))
      .map((s) => s.id);
    if (vanished.size || (missing.length && unowned.length)) {
      try {
        const all = await invoke("resolve_session_ids", { ids: [...missing, ...unowned] });
        const resolved = all.slice(0, missing.length);
        const unownedResolved = all.slice(missing.length);
        const moved = ownershipTransfers(
          missing,
          resolved,
          known,
          owned,
          unowned,
          unownedResolved
        );
        // Anything that moved is applied now; only ids past the grace are
        // dropped. `pruneOwnership` replaces a `gone` id by its target, so
        // the union is exactly "rewrite the renamed, remove the expired".
        const gone = new Set([...vanished, ...moved.keys()]);
        const isOpen = (id) => state.open.has(id);
        if (pruneOwnership(state.workspaces, gone, moved, isOpen)) saveWorkspaces();
        for (const id of gone) if (!isOpen(id)) state.missingStreak.delete(id);
      } catch (e) {
        console.error("resolve_session_ids failed:", e);
      }
    }
    // clash's own sessions (the Insights analyst) are always listed: one no
    // workspace owns goes to the main workspace (ws-ownership.js).
    const claims = clashSessionClaims(sessions, state.workspaces);
    if (claims.length) {
      state.workspaces[mainWorkspaceIndex(state.workspaces)].sessions.push(...claims);
      saveWorkspaces();
    }
    claimKeeperSessions(sessions);
    claimStartedSessions(sessions);

    // Keep open-terminal labels (tabs, pane titles) in sync with the
    // authoritative names from the backend, so a rename made anywhere
    // (sidebar, tab menu, TUI) propagates to every view.
    let labelsChanged = false;
    for (const [id, entry] of state.open) {
      const s = sessions.find((x) => x.id === id);
      if (s && entry.term) {
        const label = displayName(s);
        if (entry.name !== label) {
          entry.name = label;
          labelsChanged = true;
        }
      }
    }
    if (labelsChanged) renderPanes();

    // While an inline rename is in progress, rebuilding the sidebar would
    // destroy the input mid-typing (value reset, focus stolen) — skip it;
    // the next tick after Enter/Escape repaints with fresh data.
    if (!state.renaming) {
      const key = sidebarKey();
      if (key !== sidebarPaintKey) renderSidebar();
    }
    paintLive($("session-list"));
    renderTabs();
    syncInbox();
    syncBackdrop();
    keepersTick();
    renderTeamsSidebar();
    if (state.detailsFor) renderDetails();
    syncTeamPolling();
    wfSyncAgentLiveness();
    wfDriveTurnEnds();
  } catch (e) {
    console.error("list_sessions failed:", e);
  }
}

/// Kill a batch of sessions after a single confirmation — used by the
/// workspace-chip context menu and the UNASSIGNED header. `what` is the
/// already-pluralized noun phrase shown in the confirm dialog.
async function massKill(ids, what) {
  if (!ids.length) return;
  const teams = teamBatchNote(ids.map((id) => state.sessions.find((s) => s.id === id)).filter(Boolean), { removes: true });
  if (
    !(await uiConfirm(
      `Remove ${ids.length} ${what}? They stop and leave clash.${teams ? ` ${teams}` : ""}`,
      "Remove all"
    ))
  )
    return;
  const results = await Promise.allSettled(
    ids.map((sid) => invoke("kill_session", { sessionId: sid }))
  );
  for (const sid of ids) dropTerminal(sid);
  // Drop workspace ownership now instead of waiting for the 3-refresh prune.
  for (const w of state.workspaces) {
    w.sessions = w.sessions.filter((sid) => !ids.includes(sid));
  }
  saveWorkspaces();
  const failed = results.filter((r) => r.status === "rejected").length;
  if (failed) uiAlert(`${failed} of ${ids.length} could not be removed.`);
  refreshSessions();
}

/// Hot-reload one session: stop its current process (kept resumable, waiting
/// for it to actually exit) and reopen it resuming its latest conversation id —
/// so it comes back on the newest `claude` binary without losing the
/// conversation. The backend `reload_session` does the stop-and-wait; then
/// `open_session` resolves the lineage forward (`resolve_resume_id`) and starts
/// fresh when no transcript survives, so "reopen on the latest id" is free.
/// Reopens in place for an open tab; opens (resumes) a currently-closed one.
async function reloadSession(sid) {
  const wasOpen = state.open.has(sid);
  const entry = wasOpen ? state.open.get(sid) : null;
  if (entry && entry.term) {
    entry.term.writeln("\r\n\x1b[90m⟳ reloading on the latest agent binary…\x1b[0m");
  }
  try {
    await invoke("reload_session", { sessionId: sid });
  } catch (e) {
    console.error("reload failed", e);
    if (entry && entry.term) entry.term.writeln(`\x1b[31mReload failed: ${e}\x1b[0m`);
    return;
  }
  if (wasOpen) {
    // Reopen in the same pane: openSession fills the focused one.
    const w = ws();
    const idx = w.panes.indexOf(sid);
    dropTerminal(sid);
    if (idx >= 0) w.focused = idx;
  }
  openSession(sid);
}

/// Reload one session with the "actively working" confirm guard — shared by
/// the sidebar row button, the tab button, the context menus, and the ⌘R
/// shortcut. No-ops on wild rows (take-over is their action) and returns
/// without reloading if the user cancels the confirm.
async function reloadSessionInteractive(s) {
  if (!s || s.source === "Wild") return;
  const guard = await teamGuard(s, "reload");
  if (guard === false) return;
  if (
    guard === null &&
    isActivelyWorking(s) &&
    !(await uiConfirm(
      `"${displayName(s)}" is working right now. Reload anyway? The in-flight turn may be lost.`,
      "Reload"
    ))
  )
    return;
  reloadSession(s.id);
}

/// Reload every non-actively-working session in `ids` after one confirm.
/// Actively-working sessions (a turn in flight) are skipped, per design.
/// `what` is the pluralized noun phrase for the dialog.
async function reloadAll(ids, what) {
  const sessions = ids
    .map((id) => state.sessions.find((s) => s.id === id))
    .filter(Boolean);
  const todo = sessions.filter((s) => !isActivelyWorking(s));
  const skipped = sessions.length - todo.length;
  if (!todo.length) {
    uiAlert(
      skipped
        ? `All ${skipped} ${what} are working right now — nothing reloaded.`
        : `No ${what} to reload.`
    );
    return;
  }
  const skipNote =
    (skipped ? ` ${skipped} working ${skipped === 1 ? "session is" : "sessions are"} left alone.` : "") +
    (teamBatchNote(todo) ? ` ${teamBatchNote(todo)}` : "");
  if (
    !(await uiConfirm(
      `Reload ${todo.length} ${what}? Each restarts on the latest agent binary, ` +
        `resuming its conversation.${skipNote}`,
      "Reload all"
    ))
  )
    return;
  // Sequential so we don't stampede the daemon with concurrent spawns.
  for (const s of todo) await reloadSession(s.id);
  refreshSessions();
}
