// ── Workflows (plan → review → implement → PR pipeline) ────────

const wfKey = (project, slug) => `${project}/${slug}`;

// Status metadata — mirrors WorkflowStatus in src/domain/workflow.rs (the
// kebab-case strings are the shared vocabulary; keep both sites in sync).
// Mirrors WorkflowStatus::needs_attention — the decision-needed states.
const WF_DECISION = new Set(WF_DECISION_STATUSES);

// Mirrors WorkflowMode::is_review_only / has_plan_phase. An absent mode (items
// created before entry modes existed) is the full pipeline.
const wfIsReviewOnly = (item) => item.meta.mode === "review-only";
const wfHasPlanPhase = (item) => !wfIsReviewOnly(item);

// Mirrors WorkflowStatus::can_request_review — the states holding an artifact
// worth reviewing while parked on a human decision. Reviews are unbounded, so
// this gates only *where* a round can start, never how many.
const WF_REVIEWABLE = new Set(WF_PARKED_STATUSES);
const wfCanReview = (item) =>
  WF_REVIEWABLE.has(item.meta.status) && !!(item.meta.repoPath || "").trim();

// Mirrors ReviewTarget::for_status — a plan review only makes sense where a
// plan exists to read.
const wfReviewTarget = (item) =>
  item.meta.status === "plan-review" && wfHasPlanPhase(item) ? "plan" : "diff";

const wfHasPr = (item) => !!(item.meta.pr && item.meta.pr.url);

function wfGroup(item) {
  const st = item.meta.status;
  if (st === "done" || st === "abandoned") return "DONE";
  if (WF_DECISION.has(st)) return "NEEDS DECISION";
  if (st === "pr-ready") return "PR READY";
  return "IN FLIGHT";
}

async function toggleWorkflows() {
  state.wfOpen = !state.wfOpen;
  saveWorkspaces();
  $("wf-caret").textContent = state.wfOpen ? "▾" : "▸";
  $("wf-list").classList.toggle("hidden", !state.wfOpen);
  applySectionHeight("wf-section", "wf-resizer", state.wfOpen, "wfHeight");
  if (state.wfOpen) await refreshWorkflows();
}

async function refreshWorkflows() {
  const prev = state.workflows;
  try {
    state.workflows = await invoke("list_workflow_items");
  } catch (e) {
    // One failed read keeps the list it had: an empty one would blank every
    // workflow view and the inbox's rows until the next read.
    console.error("list_workflow_items failed:", e);
    return;
  }
  // An explainer finishes without a status change — it ran alongside the
  // item's other agents — so there is no workflow-attention event to say so.
  for (const { item, target, node } of explainersFinished(prev, state.workflows)) {
    const what = target === "explain-plan" ? "plan" : target === "drift" ? "plan vs changes" : "changes";
    flashToast(
      node
        ? `${item.meta.title || item.slug}: part ${node} of the ${what} explanation is ready`
        : `${item.meta.title || item.slug}: ${what} explanation ready`
    );
  }
  renderWorkflows();
  wfScheduleRunDrives();
}

function wfItem(project, slug) {
  return state.workflows.find((w) => w.project === project && w.slug === slug);
}

/// Count chip on the section label — visible even when collapsed, so a
/// pending decision is never invisible.
function updateWfBadge() {
  const badge = $("wf-badge");
  const n = state.wfUnread.size;
  badge.classList.toggle("hidden", n === 0);
  badge.textContent = n > 0 ? String(n) : "";
  if (typeof syncSidebarRail === "function") syncSidebarRail();
}

function renderWorkflows() {
  updateWfBadge();
  // Half the inbox is workflow items, so a list refresh repaints it too.
  syncInbox();
  const list = $("wf-list");
  list.innerHTML = "";
  // A selection never outlives its items.
  const keys = new Set(state.workflows.map((w) => wfKey(w.project, w.slug)));
  for (const k of [...state.wfSelected]) if (!keys.has(k)) state.wfSelected.delete(k);
  if (state.wfSelecting || state.wfSelected.size) list.appendChild(buildWfSelectBar());
  if (state.workflows.length === 0) {
    const empty = document.createElement("div");
    empty.className = "list-empty";
    empty.textContent = "no workflows — + to create one";
    list.appendChild(empty);
    return;
  }
  const groups = new Map([
    ["NEEDS DECISION", []],
    ["IN FLIGHT", []],
    ["PR READY", []],
    ["DONE", []],
  ]);
  for (const item of state.workflows) groups.get(wfGroup(item)).push(item);
  for (const [name, items] of groups) {
    if (!items.length) continue;
    const label = document.createElement("div");
    label.className = "wf-group-label";
    if (name === "DONE") {
      // Finished items collapse by default — history on demand.
      label.textContent = `${state.wfDoneOpen ? "▾" : "▸"} DONE (${items.length})`;
      label.classList.add("clickable");
      label.onclick = () => {
        state.wfDoneOpen = !state.wfDoneOpen;
        renderWorkflows();
      };
      list.appendChild(label);
      if (!state.wfDoneOpen) continue;
    } else {
      label.textContent = name;
      list.appendChild(label);
    }
    for (const item of items) list.appendChild(buildWorkflowRow(item));
  }
}

/// Items in the order the list shows them (for shift-click ranges).
function wfListOrder() {
  const order = ["NEEDS DECISION", "IN FLIGHT", "PR READY", "DONE"];
  return [...state.workflows].sort((a, b) => order.indexOf(wfGroup(a)) - order.indexOf(wfGroup(b)));
}

/// Tick or untick one item; with `range`, everything between the last click
/// and this one takes this item's new state.
function wfToggleSelected(item, range = false) {
  const key = wfKey(item.project, item.slug);
  const on = !state.wfSelected.has(key);
  if (range && state.wfSelectAnchor) {
    const keys = wfListOrder().map((w) => wfKey(w.project, w.slug));
    const a = keys.indexOf(state.wfSelectAnchor);
    const b = keys.indexOf(key);
    if (a >= 0 && b >= 0) {
      for (const k of keys.slice(Math.min(a, b), Math.max(a, b) + 1)) {
        if (on) state.wfSelected.add(k);
        else state.wfSelected.delete(k);
      }
    }
  } else if (on) state.wfSelected.add(key);
  else state.wfSelected.delete(key);
  state.wfSelectAnchor = key;
  renderWorkflows();
}

function wfEndSelection() {
  state.wfSelecting = false;
  state.wfSelected.clear();
  state.wfSelectAnchor = null;
  renderWorkflows();
}

/// The bar above a selection: count, quick picks, and the bulk delete.
function buildWfSelectBar() {
  const bar = document.createElement("div");
  bar.className = "wf-select-bar";
  const n = state.wfSelected.size;
  const count = document.createElement("span");
  count.className = "wf-select-count";
  count.textContent = n ? `${n} selected` : "Select items";
  bar.appendChild(count);
  const btn = (label, title, onclick, cls = "") => {
    const b = document.createElement("button");
    b.className = `mini-btn ${cls}`.trim();
    b.textContent = label;
    b.title = title;
    b.onclick = (e) => {
      e.stopPropagation();
      onclick();
    };
    bar.appendChild(b);
    return b;
  };
  const finished = state.workflows.filter((w) => wfGroup(w) === "DONE");
  if (finished.length)
    btn(`Done (${finished.length})`, "Select every done or abandoned item", () => {
      for (const w of finished) state.wfSelected.add(wfKey(w.project, w.slug));
      renderWorkflows();
    });
  btn("All", "Select every item", () => {
    for (const w of state.workflows) state.wfSelected.add(wfKey(w.project, w.slug));
    renderWorkflows();
  });
  if (n) {
    btn("None", "Clear the selection", () => {
      state.wfSelected.clear();
      renderWorkflows();
    });
    btn(`🗑 Delete ${n}…`, "Delete the selected items for good — asks what else to clean up first", () =>
      wfRemoveItems(wfSelectedItems()), "danger");
  }
  btn("✕", "Stop selecting", wfEndSelection);
  return bar;
}

/// "Clean up worktrees…": every git worktree under the workspace folder,
/// found by asking git (not by folder name), each with what removing it means.
/// Only the clean, pushed, unused ones can be ticked; branches always stay.
/// The verdicts are the backend's (`worktree_cleanup_preview`), and the run
/// re-checks each one, so a worktree that changed meanwhile is kept.
async function wfCleanWorktrees(root = null) {
  let preview;
  flashToast("Looking for worktrees…");
  try {
    preview = await invoke("worktree_cleanup_preview", { root });
  } catch (e) {
    if (String(e).startsWith("no-workspace:") && root === null) {
      // The same folder new items live in, so it is asked once and saved,
      // like `pickWorkflowHome` does. A saved one that is refused says why.
      flashToast(String(e).replace(/^no-workspace:\s*/, ""));
      const dir = await pickDirectory(
        state.settings.defaultCwd || state.homeDir || "",
        "Choose the folder that holds your repositories",
      );
      if (!dir) return;
      try {
        const ws = await invoke("set_workflow_workspace", { dir });
        const el = document.getElementById("set-wf-workspace");
        if (el) el.value = ws;
      } catch (err) {
        return uiAlert(`Workspace: ${err}`);
      }
      return wfCleanWorktrees(dir);
    }
    return uiAlert(`Could not list worktrees: ${e}`);
  }
  const dialog = wtCleanupDialog(preview);
  if (dialog.empty) return uiAlert(dialog.empty);
  const picked = await uiCheckChoice({
    message: dialog.message,
    detail: dialog.detail,
    items: dialog.items,
    allLabel: "Every worktree that can go",
    okLabel: "Remove",
  });
  if (!picked || !picked.length) return;
  try {
    const out = await invoke("worktree_cleanup_run", { root: preview.root, paths: picked });
    const report = wtRunReport(out, preview);
    flashToast(report.toast);
    if (report.failures) uiAlert(report.failures);
  } catch (e) {
    uiAlert(`Cleanup failed: ${e}`);
  }
}

function wfSelectedItems() {
  return state.workflows.filter((w) => state.wfSelected.has(wfKey(w.project, w.slug)));
}

function buildWorkflowRow(item) {
  const key = wfKey(item.project, item.slug);
  const info = wfStatusInfo(item.meta.status);
  const line = wfLine(item);
  const row = document.createElement("div");
  // A session row's anatomy: its move's mark at the left edge, and where the
  // item stands in its pipeline beside the stage.
  const move = wfMoveOf(item);
  row.className = `session-item crew wf-item tone-${line.tone} move-${move}${line.tone === "ask" || line.tone === "err" ? " needs" : ""}`;
  if (move === "you") row.style.setProperty("--heat", heatOf(item.meta.updatedAt));
  const bits = [escapeHtml(item.project), `it.${item.meta.iteration || 1}`];
  // Review-only items never planned or implemented from scratch — say so, or
  // their empty plan looks like a stalled full workflow.
  if (wfIsReviewOnly(item)) bits.push("review");
  if (item.openAnnotations > 0) bits.push(`💬${item.openAnnotations}`);
  {
    const prs = itemPrs(item.meta, null, item.prNames);
    if (prs.length > 1) bits.push(`PR×${prs.length}`);
    else if (prs.length) bits.push(prs[0].draft ? "PR·draft" : "PR");
  }
  const unread = state.wfUnread.has(key) ? `<span class="unread-dot"></span>` : "";
  const title = item.meta.title || item.slug;
  const stages = wfPipelineModel({ status: item.meta.status, mode: item.meta.mode || "full" });
  const pipe = `<span class="row-pipe${stages.dead ? " dead" : ""}" title="${escapeHtml(stages.nodes.map((n) => `${n.label}${n.state === "current" ? " ←" : ""}`).join(" → "))}">${stages.nodes.map((n) => `<i class="${n.state}"></i>`).join("")}</span>`;
  row.innerHTML =
    `<span class="row-mark"></span>` +
    `<span class="session-meta">` +
    `<span class="session-name">${escapeHtml(title)}${unread}</span>` +
    `<span class="row-say"><b class="row-verb">${escapeHtml(line.say)}</b>${line.more ? `<span class="row-more">· ${escapeHtml(line.more)}</span>` : ""}</span>` +
    `<span class="session-sub">${pipe}<span class="row-stage">${escapeHtml(info.label.toLowerCase())}</span><span class="dim">${bits.join(" · ")}</span></span>` +
    `</span>` +
    `<span class="row-ago" title="${move === "you" ? "How long it has waited on you" : "Since it last changed"}">${escapeHtml(shortAgo(item.meta.updatedAt))}</span>`;
  row.title = `${item.meta.title || item.slug} — ${info.label} (⌘-click or ⇧-click to select)`;
  const picked = state.wfSelected.has(key);
  if (picked) row.classList.add("wf-picked");
  if (state.wfSelecting || state.wfSelected.size) {
    const box = document.createElement("input");
    box.type = "checkbox";
    box.className = "wf-pick";
    box.checked = picked;
    box.onclick = (e) => {
      e.stopPropagation();
      e.preventDefault();
      wfToggleSelected(item, e.shiftKey);
    };
    row.prepend(box);
  }
  row.onclick = (e) => {
    // ⌘/⇧-click, or any click while selecting, ticks instead of opening.
    if (e.metaKey || e.ctrlKey || e.shiftKey || state.wfSelecting) {
      e.preventDefault();
      wfToggleSelected(item, e.shiftKey);
      return;
    }
    openWorkflowTab(item);
  };
  row.oncontextmenu = (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    workflowContextMenu(item, ev.clientX, ev.clientY);
  };
  return row;
}

/// The loaded item behind a `view:workflow:<project>/<slug>` tab key.
function wfItemForTabKey(key) {
  const rest = key.slice("view:workflow:".length);
  return state.workflows.find((w) => wfKey(w.project, w.slug) === rest) || null;
}

/// Rename an item: the title only. The slug is its on-disk identity (item
/// directory, tab key, recorded sessions), so it keeps the one it was created
/// with. Sessions launched from now on carry the new name.
async function renameWorkflowItem(item) {
  const current = item.meta.title || item.slug;
  const name = await uiPrompt("Rename workflow:", current);
  if (name === null || !name.trim() || name.trim() === current) return;
  try {
    const meta = await invoke("set_workflow_item_settings", {
      project: item.project,
      slug: item.slug,
      title: name,
    });
    wfSelfWriteAt = Date.now();
    item.meta.title = meta.title;
    const tab = state.open.get(`view:workflow:${wfKey(item.project, item.slug)}`);
    if (tab) {
      tab.name = `⧉ ${meta.title}`;
      renderTabs();
      buildWorkflowView(tab.el, item.project, item.slug);
    }
    await refreshWorkflows();
    flashToast(`Renamed to “${meta.title}”`);
  } catch (e) {
    uiAlert(`Rename failed: ${e}`);
  }
}

function workflowContextMenu(item, x, y) {
  // Right-click inside a selection acts on the selection.
  const sel = wfSelectedItems();
  if (sel.length > 1 && state.wfSelected.has(wfKey(item.project, item.slug))) {
    showContextMenu(x, y, [
      { label: `Delete ${sel.length} selected…`, icon: "x", danger: true, action: () => wfRemoveItems(sel) },
      { label: "Clear selection", icon: "x", action: wfEndSelection },
    ]);
    return;
  }
  const items = [
    { label: "Open", icon: "file", action: () => openWorkflowTab(item) },
    { label: "Rename…", icon: "pencil", action: () => renameWorkflowItem(item) },
  ];
  const prs = itemPrs(item.meta, null, item.prNames);
  if (prs.length) {
    items.push({
      label: prs.length > 1 ? `Copy PR URLs (${prs.length})` : "Copy PR URL",
      icon: "copy",
      action: async () => {
        try {
          await invoke("clipboard_write_text", { text: prs.map((p) => p.url).join("\n") });
          flashToast(prs.length > 1 ? "PR URLs copied" : "PR URL copied");
        } catch (e) {
          uiAlert(`Copy failed: ${e}`);
        }
      },
    });
  }
  items.push({
    label: "Share / Export…",
    icon: "file",
    action: () => wfShareDialog(item),
  });
  items.push(null);
  if (item.meta.status !== "abandoned") {
    items.push({
      label: "Abandon…",
      icon: "x",
      danger: true,
      action: async () => {
        if (!(await uiConfirm(`Abandon "${item.meta.title || item.slug}"? The files stay on disk.`)))
          return;
        try {
          await invoke("update_workflow_status", {
            project: item.project,
            slug: item.slug,
            status: "abandoned",
          });
          refreshWorkflows();
        } catch (e) {
          uiAlert(`Abandon failed: ${e}`);
        }
      },
    });
  }
  items.push({
    label: "Delete…",
    icon: "x",
    danger: true,
    action: () => wfRemoveItem(item),
  });
  items.push({
    label: "Select…",
    icon: "square",
    action: () => {
      state.wfSelecting = true;
      state.wfSelected.add(wfKey(item.project, item.slug));
      state.wfSelectAnchor = wfKey(item.project, item.slug);
      renderWorkflows();
    },
  });
  showContextMenu(x, y, items);
}

/// Remove an item for good: its directory and history, plus — each one a
/// tick box, read from disk first — its worktree, its local branch and its
/// agent sessions. The remote branch and the PRs are never touched.
async function wfRemoveItem(item) {
  return wfRemoveItems([item]);
}

/// Remove items for good, one dialog for all of them: each item's directory
/// and history, plus — ticked boxes, read from disk first — their worktrees,
/// local branches and agent sessions. Remote branches and PRs stay.
async function wfRemoveItems(items) {
  items = items.map((it) => wfItem(it.project, it.slug) || it);
  if (!items.length) return;
  const plural = (n, one) => `${n} ${one}${n === 1 ? "" : "s"}`;
  let previews;
  try {
    previews = await Promise.all(
      items.map((it) => invoke("workflow_cleanup_preview", { project: it.project, slug: it.slug }))
    );
  } catch (e) {
    uiAlert(`Could not inspect the items: ${e}`);
    return;
  }
  const keys = new Set(items.map((it) => wfKey(it.project, it.slug)));
  const sessions = (state.sessions || []).filter((s) => keys.has(s.workflow_item) && !s.wild_pid);
  const wts = previews.flatMap((p) => p.worktrees || []);
  const brs = previews.flatMap((p) => p.branches || []);
  const many = items.length > 1;
  const rows = [];
  if (wts.length) {
    const dirty = wts.reduce((n, w) => n + (w.dirty || 0), 0);
    rows.push({
      value: "worktree",
      label: wts.length > 1 ? `Remove ${many ? "their" : "its"} ${wts.length} worktrees` : "Remove its worktree",
      detail: `${wts.length > 3 ? `${wts.slice(0, 3).map((w) => w.path).join(", ")} and ${wts.length - 3} more` : wts.map((w) => w.path).join(", ")} — ${
        dirty ? `${plural(dirty, "uncommitted file")} will be lost` : "nothing uncommitted"
      }`,
      checked: true,
    });
  }
  if (brs.length) {
    const lost = brs.reduce((n, b) => n + (b.localOnly || 0), 0);
    const names = brs.map((b) => `${b.repo}: ${b.name}`);
    rows.push({
      value: "branch",
      label: brs.length > 1 ? `Delete ${many ? "their" : "its"} ${brs.length} local branches` : `Delete its local branch ${brs[0].name}`,
      detail: `${brs.length > 1 ? `${names.length > 3 ? `${names.slice(0, 3).join(", ")} and ${names.length - 3} more` : names.join(", ")} — ` : ""}${
        lost
          ? `${plural(lost, "commit")} exist only locally and will be lost`
          : "every commit is on a remote — the remote branches and the PRs stay"
      }`,
      checked: !lost,
    });
  }
  if (sessions.length)
    rows.push({
      value: "sessions",
      label: `Stop and forget ${many ? "their" : "its"} ${plural(sessions.length, "agent session")}`,
      detail: sessions.map((s) => s.name || s.id).join(", "),
      checked: true,
    });
  const titles = items.map((it) => it.meta.title || it.slug);
  const message = many
    ? `Remove ${items.length} items and their whole history from disk?`
    : `Remove "${titles[0]}" and its whole history from disk?`;
  const detail = many
    ? `${titles.slice(0, 6).join(", ")}${titles.length > 6 ? ` and ${titles.length - 6} more` : ""}.`
    : null;
  let pick = [];
  if (rows.length) {
    pick = await uiCheckChoice({
      message,
      detail: `${detail ? `${detail} ` : ""}Also clean up (untick to keep):`,
      items: rows,
      allLabel: "Everything below",
      okLabel: many ? `Remove ${items.length}` : "Remove",
      allowNone: true,
    });
    if (!pick) return;
  } else if (!(await uiConfirm(detail ? `${message}\n\n${detail}` : message, many ? `Remove ${items.length}` : "Remove")))
    return;
  if (pick.includes("sessions")) {
    for (const s of sessions) {
      await invoke("kill_session", { sessionId: s.id }).catch(console.error);
      dropTerminal(s.id);
    }
  }
  const warnings = [];
  const failed = [];
  let removed = 0;
  for (const it of items) {
    const key = wfKey(it.project, it.slug);
    try {
      const w = await invoke("remove_workflow_item", {
        project: it.project,
        slug: it.slug,
        worktree: pick.includes("worktree"),
        branch: pick.includes("branch"),
      });
      warnings.push(...w);
      removed += 1;
      state.wfSelected.delete(key);
      // Nothing of a removed item outlives it: its badge, its draft, its tab
      // state (a new item may reuse the slug).
      state.wfUnread.delete(key);
      wfDrafts.delete(key);
      wfTabState.delete(key);
      for (const ask of wfRunAsked) if (ask.startsWith(`${key}#`)) wfRunAsked.delete(ask);
      const tab = `view:workflow:${key}`;
      if (state.open.has(tab)) await closeTab(tab);
    } catch (e) {
      failed.push(`${it.meta.title || it.slug}: ${e}`);
    }
  }
  if (!state.wfSelected.size) state.wfSelecting = false;
  if (failed.length) uiAlert(`Removed ${removed} of ${items.length}.\n\n${failed.join("\n")}`);
  else
    flashToast(
      `${many ? `Removed ${removed} items` : `Removed "${titles[0]}"`}${warnings.length ? ` — ${warnings.join("; ")}` : ""}`
    );
  await refreshSessions();
  await refreshWorkflows();
}

/// Entry modes — mirrors WorkflowMode in src/domain/workflow.rs (the
/// kebab-case strings are the shared vocabulary; keep both sites in sync).
const WF_MODES = [
  {
    value: "full",
    label: "Full workflow",
    detail: "agent plans → you approve → agent implements → you review the diff → PR",
  },
  {
    value: "from-plan",
    label: "From a plan I already have",
    detail: "no planning agent — starts at plan review, one approval from implementation",
  },
  {
    value: "review-only",
    label: "Review only — an existing PR or branch",
    detail: "no plan, no first implementation: straight to diff review ⇄ changes requested",
  },
];

/// Sentinel value for the repo picker's "Browse…" row — a real repo path can
/// never collide with it.
///
/// A `Symbol` rather than a magic string: `uiListChoice` hands `item.value` back
/// through a closure (it never round-trips through the DOM), so identity
/// comparison is enough, and nothing a user could type can equal it. It used to
/// be `"\x00browse"`, whose literal NUL byte made `grep` treat this entire file
/// as binary — `grep -n BROWSE app.js` returned *nothing* without `-a`, which is
/// a debugging tax on every future reader. Plain `"browse"` would have been a
/// plausible path fragment, i.e. a weaker invariant than the one it replaced.
const BROWSE = Symbol("browse");

/// Folder name of a repo path, tolerating a trailing slash.
const repoBaseName = (p) => baseName(String(p || "").replace(/[\\/]+$/, ""));

/// Pick the repo + project an item belongs to (from existing workflow projects
/// and open sessions, browsed for, else typed in). Resolves to
/// `{ project, repoPath }`, or null when cancelled. Shared by every entry mode.
/// Repositories clash already knows about — every workflow item's repo, then
/// every session's cwd — as path → project name, deduped by path (two repos
/// can share a basename — dedupe by name silently dropped one of them).
function wfRepoCandidates() {
  const candidates = new Map();
  for (const w of state.workflows) {
    const dir = w.meta.repoPath || "";
    if (dir && !candidates.has(dir)) candidates.set(dir, w.project);
  }
  for (const s of state.sessions || []) {
    const dir = s.cwd || s.project_path || "";
    const name = repoBaseName(dir);
    if (dir && name && !candidates.has(dir)) candidates.set(dir, name);
  }
  return candidates;
}

/// Where a new item lives. The workspace is the default: the ticket and the
/// plan decide which repositories change, and agents create a worktree in
/// each. Tying the item to one repository stays available.
async function pickWorkflowHome() {
  let ws = "";
  try {
    ws = await invoke("get_workflow_workspace");
  } catch (_) {}
  const pick = await uiListChoice({
    message: "Where does this item's work happen?",
    items: [
      {
        label: ws ? `Workspace — ${ws}` : "Workspace…",
        detail: "Whatever repositories the ticket and the plan need — agents create a worktree in each",
        value: "ws",
      },
      {
        label: "One repository…",
        detail: "Tie the item to a single repository (its diff and PR buttons work on that one)",
        value: "repo",
      },
    ],
  });
  if (pick === null) return null;
  if (pick === "repo") return pickWorkflowRepo();
  if (!ws) {
    const dir = await pickDirectory(
      state.settings.defaultCwd || state.homeDir || "",
      "Choose the folder that holds your repositories"
    );
    if (!dir) return null;
    try {
      ws = await invoke("set_workflow_workspace", { dir });
    } catch (e) {
      uiAlert(`Workspace: ${e}`);
      return null;
    }
    const el = document.getElementById("set-wf-workspace");
    if (el) el.value = ws;
  }
  return { project: repoBaseName(ws), repoPath: "" };
}

async function pickWorkflowRepo() {
  const candidates = wfRepoCandidates();
  let project;
  let repoPath = "";
  if (candidates.size === 0) {
    project = null; // straight to manual entry
  } else {
    const items = [...candidates.entries()]
      .sort((a, b) => a[1].localeCompare(b[1]) || a[0].localeCompare(b[0]))
      .map(([dir, name]) => ({ label: name, detail: dir, value: dir }));
    items.push({ label: "Browse…", detail: "pick a repository folder", value: BROWSE });
    items.push({ label: "Other…", detail: "enter a project name and repo path", value: "" });
    const picked = await uiListChoice({
      message: "Repository for this workflow item",
      items,
    });
    if (picked === null) return null;
    if (picked === BROWSE) {
      const dir = await pickDirectory(
        state.settings.defaultCwd || state.homeDir || "",
        "Choose a repository folder"
      );
      if (!dir) return null;
      repoPath = dir;
      project = candidates.get(dir) || repoBaseName(dir);
    } else if (picked) {
      repoPath = picked;
      project = candidates.get(picked);
    } else {
      project = null;
    }
  }
  if (!project) {
    // Manual entry: the path first (with the folder picker, like the
    // new-session modal), then the project name pre-filled from the folder.
    repoPath = (
      (await uiPathPrompt(
        "Repository path (absolute)",
        repoPath || state.settings.defaultCwd || state.homeDir || ""
      )) || ""
    ).trim();
    if (!repoPath) return null;
    project = (
      (await uiPrompt("Project name (group under the workflows root)", repoBaseName(repoPath))) ||
      ""
    ).trim();
    if (!project) return null;
  }
  return { project, repoPath };
}

/// Ask where the plan comes from and resolve it to the backend's two seed
/// arguments: `plan` (pasted text) or `planFile` (a path the backend reads —
/// a markdown file, or a scratch note's file). Null = cancelled.
async function pickWorkflowPlan() {
  const src = await uiListChoice({
    message: "Where is the plan?",
    items: [
      { label: "Paste it", detail: "type or paste the plan markdown", value: "paste" },
      { label: "A markdown file", detail: "absolute path to a file on disk", value: "file" },
      { label: "A scratch note", detail: "pick one of your scratches", value: "note" },
    ],
  });
  if (src === null) return null;

  if (src === "paste") {
    const text = await uiTextPrompt("Plan (markdown) — ⌘⏎ / Ctrl+⏎ to save", "", "Use this plan");
    if (text === null || !text.trim()) return null;
    return { plan: text, planFile: null };
  }
  if (src === "file") {
    const path = (
      (await uiFilePrompt("Path to the plan file", "", [
        { name: "Markdown", extensions: ["md", "markdown", "mdx", "txt"] },
      ])) || ""
    ).trim();
    if (!path) return null;
    return { plan: null, planFile: path };
  }
  // Scratch note: the backend reads the note's file, so only the path travels.
  if (!state.notes || !state.notes.length) {
    try {
      state.notes = await invoke("list_scratch_notes");
    } catch (e) {
      uiAlert(`Could not list scratches: ${e}`);
      return null;
    }
  }
  const files = (state.notes || []).filter((n) => !n.isDir);
  if (!files.length) {
    uiAlert("No scratch notes yet — write one first, or paste the plan instead.");
    return null;
  }
  const path = await uiListChoice({
    message: "Which scratch note is the plan?",
    items: files.map((n) => ({ label: n.title, detail: n.id, value: n.path })),
  });
  if (path === null) return null;
  return { plan: null, planFile: path };
}

/// Review-only creation: pick the PR or branch, then let the backend resolve
/// it (gh) and materialize a checkout before the item exists.
async function newReviewWorkflow({ project, repoPath }) {
  const src = await uiListChoice({
    message: "What are you reviewing?",
    items: [
      { label: "A pull request", detail: "its GitHub URL or number", value: "pr" },
      { label: "A local branch", detail: "a branch in this repo", value: "branch" },
    ],
  });
  if (src === null) return;

  let pr = null;
  let branch = null;
  if (src === "pr") {
    pr = ((await uiPrompt("GitHub PR URL (or number)")) || "").trim();
    if (!pr) return;
  } else {
    let branches = [];
    try {
      branches = await invoke("list_repo_branches", { repoPath });
    } catch (e) {
      uiAlert(`Could not list branches: ${e}`);
      return;
    }
    if (!branches.length) {
      uiAlert("No local branches found in this repo.");
      return;
    }
    branch = await uiListChoice({
      message: "Which branch holds the feature?",
      items: branches.map((b) => ({
        label: b.name,
        detail: b.worktree ? `${b.lastCommit} · checked out in ${b.worktree}` : b.lastCommit,
        value: b.name,
      })),
    });
    if (branch === null) return;
  }

  // Resolving a PR and checking the branch out can take a few seconds (fetch).
  flashToast("Preparing the review…");
  try {
    const item = await invoke("create_workflow_review", {
      project,
      repoPath,
      pr,
      branch,
      title: null,
    });
    await refreshWorkflows();
    openWorkflowTab(item);
  } catch (e) {
    uiAlert(wfGhHint(e) || `Could not start the review: ${e}`);
  }
}

/// ◫ Explain a PR… — a peer's pull request explained in one step: paste the
/// URL, pick how much to open up front, and clash finds the local checkout
/// whose origin is that repository, creates the review-only item and starts
/// the explanation. The item is an ordinary review-only one, so a review of
/// the same PR — or a verdict on it — is one click away afterwards.
async function explainPrFlow() {
  await sidebarShow("workflows");
  const url = ((await uiPrompt("Pull request to explain — paste its URL")) || "").trim();
  if (!url) return;
  const pr = parsePrUrl(url);
  if (!pr) {
    uiAlert(`Not a pull request URL: ${url}`);
    return;
  }
  const setting = (await wfAgentSettings()).explainDetail || "critical";
  const detail = await uiListChoice({
    message: "How much should the explanation open up front?",
    items: explainDetailChoices(setting),
  });
  if (detail === null) return;

  const candidates = wfRepoCandidates();
  let repo = null;
  if (candidates.size) {
    const origins = await invoke("repo_origin_slugs", { paths: [...candidates.keys()] }).catch(
      () => []
    );
    const hit = matchRepoForPr(pr.repo, origins);
    if (hit) repo = { project: candidates.get(hit.path), repoPath: hit.path };
  }
  if (!repo) {
    flashToast(`Pick the local checkout of ${pr.repo}`);
    repo = await pickWorkflowRepo();
  }
  if (!repo) return;

  flashToast(`Checking out ${pr.repo}#${pr.number}…`);
  let item;
  try {
    item = await invoke("create_workflow_review", {
      project: repo.project,
      repoPath: repo.repoPath,
      pr: url,
      branch: null,
      title: null,
    });
  } catch (e) {
    uiAlert(wfGhHint(e) || `Could not check the PR out: ${e}`);
    return;
  }
  await refreshWorkflows();
  // Open straight on the explanation it is about to receive.
  wfTabState.set(wfKey(item.project, item.slug), { subView: "explainDiff", iteration: null });
  openWorkflowTab(item);
  await spawnWfExplainer(wfItem(item.project, item.slug) || item, null, "explain-diff", null, detail);
}

/// New-item flow: entry mode → repo/project → whatever that mode needs.
async function newWorkflowFlow() {
  await sidebarShow("workflows");
  const mode = await uiListChoice({
    message: "How does this workflow item start?",
    items: WF_MODES.map((m) => ({ label: m.label, detail: m.detail, value: m.value })),
  });
  if (mode === null) return;

  // A review starts from one PR or branch, so it needs its repository.
  const repo = mode === "review-only" ? await pickWorkflowRepo() : await pickWorkflowHome();
  if (!repo) return;

  // Review-only takes its title from the PR/branch, so it asks for neither.
  if (mode === "review-only") return newReviewWorkflow(repo);

  const title = await uiPrompt("Workflow item — title");
  if (!title || !title.trim()) return;

  // The intent in the human's words — the planning agent's primary source
  // (a bare title forces its requirements discussion to start from zero).
  // Optional, and skipped for from-plan items: there the plan IS the intent.
  let description = "";
  if (mode !== "from-plan") {
    const d = await uiTextPrompt(
      "What is this about? Goal, scope, constraints — the planning agent reads this first (optional)",
      "",
      "Continue"
    );
    if (d === null) return;
    description = (d || "").trim();
  }

  let seed = { plan: null, planFile: null };
  if (mode === "from-plan") {
    const picked = await pickWorkflowPlan();
    if (!picked) return;
    seed = picked;
  }

  try {
    const item = await invoke("create_workflow_item", {
      project: repo.project,
      title: title.trim(),
      repoPath: repo.repoPath,
      mode,
      plan: seed.plan,
      planFile: seed.planFile,
      description,
    });
    await refreshWorkflows();
    openWorkflowTab(item);
  } catch (e) {
    uiAlert(`Create failed: ${e}`);
  }
}

/// ⁂ New swarm… — one goal split into parts that run side by side, each an
/// ordinary item, plus an optional last item that waits on all of them.
async function wfNewSwarm() {
  const home = await pickWorkflowHome();
  if (!home) return;
  const spec = await wfSwarmDialog();
  if (!spec) return;
  try {
    const made = await invoke("create_workflow_swarm", {
      project: home.project,
      repoPath: home.repoPath,
      goal: spec.goal,
      brief: spec.brief,
      parts: spec.parts,
      last: spec.last,
      drive: spec.drive,
      agentSetting: spec.agent,
    });
    await refreshWorkflows();
    flashToast(`Swarm created: ${made.length} items`);
    openWorkflowBoardTab();
    wfScheduleRunDrives();
  } catch (e) {
    await refreshWorkflows();
    uiAlert(`Could not create the swarm: ${e}`);
  }
}

/// The swarm's form. Resolves to `swarmRequest`'s answer plus `drive` and
/// `agent`, or null when cancelled.
function wfSwarmDialog() {
  return new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = keeperEl("div", "dialog-box wf-swarm-box");
    box.appendChild(keeperEl("p", "", "New swarm"));
    box.appendChild(
      keeperEl("p", "dialog-detail", "One goal, split into parts that run side by side. Each part is an item of its own, with its plan, reviews and PR.")
    );
    const field = (placeholder, tag = "input") => {
      const el = document.createElement(tag);
      if (tag === "input") el.type = "text";
      el.placeholder = placeholder;
      el.spellcheck = false;
      return el;
    };
    const goal = field("The goal — what the whole swarm delivers");
    const brief = field("What every part should know: scope, constraints, links (optional)", "textarea");
    brief.rows = 3;
    box.append(goal, brief);

    box.appendChild(keeperEl("p", "dialog-detail", "Parts — at least two. They start together, as slots allow."));
    const partsBox = keeperEl("div", "");
    const rows = [];
    const addPart = () => {
      const row = keeperEl("div", "wf-swarm-part");
      const title = field(`Part ${rows.length + 1} — title`);
      const description = field("What this part does (optional)");
      const drop = keeperEl("button", "icon-btn", "✕");
      drop.type = "button";
      drop.title = "Remove this part";
      const entry = { title, description };
      drop.onclick = () => {
        if (rows.length <= 2) return;
        rows.splice(rows.indexOf(entry), 1);
        row.remove();
      };
      row.append(title, description, drop);
      rows.push(entry);
      partsBox.appendChild(row);
    };
    addPart();
    addPart();
    addPart();
    const more = keeperEl("button", "", "＋ Add a part");
    more.type = "button";
    more.onclick = () => rows.length < 10 && addPart();
    box.append(partsBox, more);

    box.appendChild(keeperEl("p", "dialog-detail", "Last item — starts once every part is done (optional): integration, a final check, the release."));
    const lastRow = keeperEl("div", "wf-swarm-part");
    const lastTitle = field("Title — leave empty for none");
    const lastDesc = field("What it does (optional)");
    lastRow.append(lastTitle, lastDesc, keeperEl("span", ""));
    box.appendChild(lastRow);

    const select = (choices, value) => {
      const sel = document.createElement("select");
      for (const [v, l] of choices) sel.appendChild(new Option(l, v));
      sel.value = value;
      return sel;
    };
    const drive = select(DRIVES.map((d) => [d.id, `${d.label} — ${d.hint}`]), "auto");
    const agent = select([["", "The default agent"], ...agentChoices().map((c) => [c.value, c.label])], "");
    const driveRow = keeperEl("label", "wf-swarm-row");
    driveRow.append(keeperEl("span", "", "Drive"), drive);
    const agentRow = keeperEl("label", "wf-swarm-row");
    agentRow.append(keeperEl("span", "", "Agent"), agent);
    box.append(driveRow, agentRow);

    const error = keeperEl("div", "wf-swarm-error");
    box.appendChild(error);
    const actions = keeperEl("div", "modal-actions");
    const cancel = keeperEl("button", "", "Cancel");
    const ok = keeperEl("button", "primary", "Create the swarm");
    actions.append(cancel, ok);
    box.appendChild(actions);
    backdrop.appendChild(box);
    if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
    document.body.appendChild(backdrop);

    const done = (val) => {
      backdrop.remove();
      resolve(val);
      if (typeof fitAll === "function") fitAll();
    };
    const submit = () => {
      const req = swarmRequest({
        goal: goal.value,
        brief: brief.value,
        parts: rows.map((r) => ({ title: r.title.value, description: r.description.value })),
        last: { title: lastTitle.value, description: lastDesc.value },
      });
      if (req.error) {
        error.textContent = req.error;
        return;
      }
      done({ ...req, drive: drive.value, agent: agent.value });
    };
    cancel.onclick = () => done(null);
    ok.onclick = submit;
    wireBackdropDismiss(backdrop, () => done(null));
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) submit();
      else if (e.key === "Escape") done(null);
    });
    setTimeout(() => goal.focus(), 0);
  });
}

/// Recreate a persisted workflow tab at boot (state.open entry + builder);
/// the saved sub-view is restored so the relaunch lands where we were.
/// Rebuild a saved view tab (`TabOrder.RESTORED_VIEWS`) from its key. Returns
/// a promise when the rebuild waits on a load.
function restoreViewTab(key, saved) {
  if (key === "view:wfboard") {
    openWorkflowBoardTab();
    return;
  }
  if (key === "view:wfprs") {
    openWorkflowPrDashboardTab();
    return;
  }
  if (key === "view:skills") {
    openSkillsTab();
    return;
  }
  if (key === "view:keepers") {
    openKeepersTab();
    return;
  }
  if (key.startsWith("view:keeper:")) {
    const id = key.slice("view:keeper:".length);
    return loadKeepers().then(() => openKeeperTab(id));
  }
  if (key === "view:inbox") {
    openInboxTab();
    return;
  }
  if (key === "view:insights") {
    openInsightsTab();
    return;
  }
  if (key === "view:teams") {
    openTeamsTab();
    return;
  }
  if (key.startsWith("view:team:")) {
    openTeamTab(state.sessions.find((s) => s.id === key.slice("view:team:".length)));
    return;
  }
  if (key === "view:machines") {
    openMachinesTab();
    return;
  }
  if (key.startsWith("view:subs:")) {
    const s = state.sessions.find((x) => x.id === tabSession(key));
    if (s) openSubagentsTab(s);
    return;
  }
  const rest = key.slice("view:workflow:".length);
  const slash = rest.indexOf("/");
  if (slash < 0) return;
  const project = rest.slice(0, slash);
  const slug = rest.slice(slash + 1);
  if (saved && saved.subView) {
    wfTabState.set(wfKey(project, slug), { subView: saved.subView, iteration: null });
  }
  openViewTab(key, (saved && saved.name) || `⧉ ${slug}`, (el) =>
    buildWorkflowView(el, project, slug)
  );
}

/// Open (or focus) an item's detail tab and clear its unread badge.
function openWorkflowTab(item, opts = {}) {
  const key = wfKey(item.project, item.slug);
  state.wfUnread.delete(key);
  renderWorkflows();
  openViewTab(`view:workflow:${key}`, `⧉ ${item.meta.title || item.slug}`, (el) =>
    buildWorkflowView(el, item.project, item.slug, opts)
  );
}

/// Split a SKILL.md into its frontmatter's `name` / `description` and the
/// markdown body. A file without frontmatter is all body.
function skillFrontmatter(text) {
  const m = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?/.exec(text || "");
  if (!m) return { name: "", description: "", body: text || "" };
  const field = (k) => {
    const f = new RegExp(`^${k}:\\s*(.*)$`, "m").exec(m[1]);
    return f ? f[1].trim().replace(/^["']|["']$/g, "") : "";
  };
  return { name: field("name"), description: field("description"), body: text.slice(m[0].length) };
}

/// Skills viewer: the Claude Code skills clash ships (managed, auto-updated
/// at startup) and any other skills under ~/.claude/skills. Singleton tab.
function openSkillsTab(selectName = null) {
  openViewTab("view:skills", "☰ Skills", (el) => buildSkillsView(el, selectName));
}
