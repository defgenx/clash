/// The id a session the item recorded is listed under now: a `/clear`, a
/// resume fork or a restart re-keys the row, so the recorded id alone opens a
/// second agent on the same conversation (`sessionRows`, backend-resolved).
function wfSid(item, sid) {
  return (sid && item.sessionRows && item.sessionRows[sid]) || sid;
}

/// The usage limit the item's agent stopped on, while it holds; null otherwise.
function wfAgentLimit(item) {
  const sid = item.meta.sessionId && wfSid(item, item.meta.sessionId);
  return sid ? usageLimit(state.sessions.find((s) => s.id === sid)) : null;
}

/// Carry the round in flight on another agent after its own stopped on its
/// usage limit: stop the stuck session, then the same phase (an executor) or
/// the same review round, told it takes over (`Taking over:`).
async function wfContinueElsewhere(item, root) {
  item = wfItem(item.project, item.slug) || item;
  const reviewing = item.meta.status === "reviewing";
  const r = item.meta.review || {};
  const phase = recordedPhase(item.meta, item.meta.status === "planning" ? "plan" : "implement");
  const job = reviewing ? wfRoundJob(r.target, r.publish) : phase;
  const agent = await pickOtherWfAgent(item, job);
  if (!agent) return;
  const home = ws();
  const owner = item.meta.sessionId ? wfSid(item, item.meta.sessionId) : null;
  try {
    if (owner) {
      await invoke("stash_session", { sessionId: owner, wait: true });
      dropTerminal(owner);
    }
    if (!reviewing) return await launchWfAgent(item, phase, root, null, { agent, takeover: true, home });
    showProgress(`Setting up ${wfSessionName(item, job)}…`);
    const sid = await invoke("continue_workflow_review", { project: item.project, slug: item.slug, agent });
    await refreshSessions();
    await openSession(sid, wfSessionName(item, job), { home });
  } catch (e) {
    uiAlert(`Could not continue on ${agent}: ${e}`);
  } finally {
    hideProgress();
  }
  await refreshWorkflows();
  if (root) buildWorkflowView(root, item.project, item.slug);
}

/// What an item's agent affordances (■ Stop agent, ⚠ Relaunch) are drawn from.
function wfAgentSig(item) {
  return `${item.agentAlive}|${item.agentResumable}|${wfLiveAgents(item).sort().join(",")}`;
}

/// Agent liveness comes from the session list, but item views are rebuilt on
/// file changes — and an agent that exits, is stashed or crashes writes no
/// file. Re-derive it on each session tick: re-list the items when a running
/// set they depend on moved (or one still rides its launch grace) and rebuild
/// only the tabs whose agent state changed.
let wfLivenessSig = null;
let wfLivenessBusy = false;
/// A run whose reviewer handed back while still in its turn waits for that
/// turn to end (the backend's rule), and nothing on disk announces the end — so
/// re-drive those runs whenever their reviewer's session status moves.
let wfTurnSig = "";
function wfDriveTurnEnds() {
  const waiting = [];
  for (const it of state.workflows) {
    if (!it.run || it.meta.status === "reviewing") continue;
    for (const p of it.run.passes || []) {
      if (p.state !== "running" || !p.sessionId) continue;
      const sid = wfSid(it, p.sessionId);
      const row = state.sessions.find((s) => s.id === sid);
      waiting.push([it, `${wfKey(it.project, it.slug)}=${row && row.is_running ? row.status : "gone"}`]);
    }
  }
  const sig = waiting.map(([, k]) => k).join(",");
  if (sig === wfTurnSig) return;
  wfTurnSig = sig;
  for (const [it] of waiting) wfDriveRun(it.project, it.slug);
}

async function wfSyncAgentLiveness() {
  if (wfLivenessBusy || !state.workflows.length) return;
  const running = new Set(state.sessions.filter((s) => s.is_running).map((s) => s.id));
  const refs = new Set();
  let graced = false;
  for (const it of state.workflows) {
    const sid = wfSid(it, it.meta.sessionId);
    if (sid) refs.add(sid);
    // agentAlive is only computed for working items; elsewhere it is a default.
    const working = ["planning", "implementing", "reviewing"].includes(it.meta.status);
    if (working && it.agentAlive && sid && !running.has(sid)) graced = true;
    for (const e of it.explainers || []) {
      const esid = wfSid(it, e.sessionId);
      refs.add(esid);
      if (e.running && !running.has(esid)) graced = true;
    }
  }
  const sig = state.sessions
    .filter((s) => s.is_running && (s.workflow_item || refs.has(s.id)))
    .map((s) => s.id)
    .sort()
    .join(",");
  if (sig === wfLivenessSig && !graced) return;
  wfLivenessSig = sig;
  wfLivenessBusy = true;
  try {
    const before = new Map(state.workflows.map((it) => [wfKey(it.project, it.slug), wfAgentSig(it)]));
    await refreshWorkflows();
    for (const it of state.workflows) {
      const key = wfKey(it.project, it.slug);
      if (before.get(key) === wfAgentSig(it)) continue;
      const entry = state.open.get(`view:workflow:${key}`);
      if (!entry) continue;
      if (entry.el.isConnected) rebuildViewTab(`view:workflow:${key}`, entry);
      else entry.rebuildWhenShown = true;
    }
  } finally {
    wfLivenessBusy = false;
  }
}

/// Stop every running agent of `item`, each kept resumable. A stash, never a
/// kill: a kill unregisters the session the item still records, and reopening
/// it then has nothing to resume.
async function wfStopAgents(item, root) {
  // The button's `item` is the snapshot it was drawn from.
  item = wfItem(item.project, item.slug) || item;
  const agents = wfLiveAgents(item);
  if (!agents.length) return;
  const one = agents.length === 1 && state.sessions.find((s) => s.id === agents[0]);
  const what = one
    ? `“${displayName(one)}”`
    : agents.length === 1
      ? "this item's agent"
      : `${agents.length} agent sessions`;
  // An executor or reviewer stopped mid-round leaves the item in a working
  // stage, so the stop is also where to say where the item goes next.
  const owner =
    ["planning", "implementing", "reviewing"].includes(item.meta.status) &&
    item.agentAlive &&
    item.meta.sessionId
      ? wfSid(item, item.meta.sessionId)
      : null;
  const moves = owner ? wfMoveTargets(item) : [];
  const teams = teamStopNote(agents.map((sid) => state.sessions.find((s) => s.id === sid)));
  const also = teams ? ` ${teams}` : "";
  if (moves.length) {
    const here = wfStatusInfo(item.meta.status).label;
    const pick = await uiListChoice({
      message: `Stop ${what}? The conversation is kept either way.${also}`,
      items: [
        {
          label: `Stop — keep it at ${here}`,
          detail: "Resume picks the agent up where it left off",
          value: "__keep",
        },
        ...moves.map((t) => ({
          label: `Stop and move to ${wfStatusInfo(t).label}`,
          detail: wfStageBlurb(t),
          value: t,
        })),
      ],
    });
    if (!pick) return;
    if (pick !== "__keep") {
      const others = agents.filter((sid) => sid !== owner);
      await Promise.allSettled(
        others.map((sid) => invoke("stash_session", { sessionId: sid, wait: true }))
      );
      for (const sid of others) dropTerminal(sid);
      await wfMoveTo(item, root, pick, owner);
      return;
    }
  } else if (
    !(await uiConfirm(
      `Stop ${what}? The item stays where it is and the conversation is kept — Resume picks it up where it left off.${also}`,
      "Stop"
    ))
  )
    return;
  const results = await Promise.allSettled(
    agents.map((sid) => invoke("stash_session", { sessionId: sid, wait: true }))
  );
  for (const sid of agents) dropTerminal(sid);
  const failed = results.filter((r) => r.status === "rejected").length;
  if (failed) uiAlert(`${failed} of ${agents.length} agents could not be stopped.`);
  await refreshSessions();
  await refreshWorkflows();
  if (root) buildWorkflowView(root, item.project, item.slug);
}

async function cancelWfReview(item, root) {
  if (
    !(await uiConfirm(
      "End this review round and unlock the item? Anything the agent already wrote is kept.",
      "End round"
    ))
  )
    return;
  try {
    await invoke("cancel_workflow_review", { project: item.project, slug: item.slug });
    await refreshWorkflows();
    buildWorkflowView(root, item.project, item.slug);
  } catch (e) {
    uiAlert(`Could not end the round: ${e}`);
  }
}

/// Human status transition + tab/sidebar refresh. Notes never ride a bare
/// transition — every change request goes through workflow_request_changes,
/// which snapshots the iteration first.
async function wfTransition(item, root, status) {
  try {
    // The item's own approval of a multi-wave item whose last waves wait:
    // those waves are approved by the same click. Not "pr-ready": that button
    // records GitHub's state, it approves nothing.
    const waves = waveBarState(item);
    if (waves && waves.kind === "approve-last" && ["done", "pr-draft"].includes(status))
      await invoke("approve_workflow_waves", { project: item.project, slug: item.slug });
    await invoke("update_workflow_status", {
      project: item.project,
      slug: item.slug,
      status,
    });
    await refreshWorkflows();
    buildWorkflowView(root, item.project, item.slug);
    return true;
  } catch (e) {
    uiAlert(`Transition failed: ${e}`);
    return false;
  }
}

/// Past this many PRs the item header summarizes instead of listing.
const WF_HEAD_PR_LIMIT = 3;

/// Pick the waves the next implementation round covers. Ready waves only;
/// the first is ticked (waves go in order), and ticking another is possible
/// only when the backend found the two compatible — no dependency between
/// them, disjoint areas — in which case the executor works them in parallel.
/// Resolves the ids, or null on cancel.
function wfPickWaves(item, { message = "Which waves does this round implement?", preselect = null } = {}) {
  return new Promise((resolve) => {
    const ready = new Set(wavePickRows(item, []).map((r) => r.id));
    const pre = (preselect || []).filter((id) => ready.has(id));
    let picked = pre.length ? pre : defaultWavePick(item);
    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = document.createElement("div");
    box.className = "dialog-box wf-review";
    const msg = document.createElement("p");
    msg.textContent = message;
    const intro = document.createElement("p");
    intro.className = "dialog-detail";
    intro.textContent =
      "Waves go one after another. Waves that don't depend on each other and touch different areas can run in the same round — the agent then works them in parallel, and you approve them together.";
    const body = document.createElement("div");
    body.className = "wf-review-body";
    box.append(msg, intro, body);
    const done = (val) => {
      backdrop.remove();
      resolve(val);
      if (typeof fitAll === "function") fitAll();
    };
    const go = document.createElement("button");
    go.className = "primary";
    const paint = () => {
      body.innerHTML = "";
      const rows = wavePickRows(item, picked);
      if (!rows.length) {
        const none = document.createElement("p");
        none.className = "dialog-detail";
        none.textContent = "No wave is ready: each one waits for a wave that isn't approved yet.";
        body.appendChild(none);
      }
      for (const r of rows) {
        const row = document.createElement("label");
        row.className = "wf-review-opt";
        const input = document.createElement("input");
        input.type = "checkbox";
        input.checked = r.checked;
        input.disabled = r.disabled;
        input.onchange = () => {
          picked = toggleWavePick(item, picked, r.id);
          paint();
        };
        const text = document.createElement("span");
        text.className = "wf-review-opt-text";
        const label = document.createElement("span");
        label.className = "wf-review-opt-label";
        label.textContent = r.label;
        const detail = document.createElement("span");
        detail.className = "wf-review-opt-detail";
        detail.textContent = r.reason ? `${r.reason}. ${r.detail}` : r.detail;
        text.append(label, detail);
        row.append(input, text);
        body.appendChild(row);
      }
      go.disabled = !picked.length;
      go.textContent =
        picked.length > 1 ? `Start ${picked.length} waves in parallel` : `Start ${picked[0] ? waveName(picked[0]) : "wave"}`;
    };
    const actions = document.createElement("div");
    actions.className = "modal-actions";
    const cancel = document.createElement("button");
    cancel.textContent = "Cancel";
    cancel.onclick = () => done(null);
    go.onclick = () => picked.length && done(picked);
    actions.append(cancel, go);
    box.appendChild(actions);
    backdrop.appendChild(box);
    paint();
    if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
    document.body.appendChild(backdrop);
    wireBackdropDismiss(backdrop, () => done(null));
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done(null);
    });
    setTimeout(() => go.focus(), 0);
  });
}

/// Start the next waves: pick them, then launch the implementation round
/// over exactly those (the backend validates the pick against the schedule).
async function wfStartWaves(item, root, opts = {}) {
  const home = opts.home || ws();
  const picks = await wfPickWaves(item, opts);
  if (!picks) return;
  const agent = await pickWfAgent(item, "implement");
  if (agent === null) return;
  const it = await wfOfferTeam(item, picks);
  if (!it) return;
  await launchWfAgent(it, "implement", root, null, { waves: picks, home, agent });
}

/// Items whose team offer was answered "One agent" in this run of the app.
const wfTeamDeclined = new Set();

/// Offer to run an implement round as a team where one pays (`teamOffer`);
/// a team picked is saved as the item's `meta.team`. Resolves to the item to
/// launch, or null when the question was dismissed.
async function wfOfferTeam(item, picks = []) {
  const key = wfKey(item.project, item.slug);
  if (wfTeamDeclined.has(key)) return item;
  if (!state.teamPresets || !state.teamsSettings) await loadTeams();
  const offer = teamOffer({
    item,
    presets: state.teamPresets || [],
    enabled: teamsOn(),
    picks,
  });
  if (!offer) return item;
  const pick = await uiChoice(offer);
  if (pick === null) return null;
  if (pick === "solo") {
    wfTeamDeclined.add(key);
    return item;
  }
  try {
    await invoke("set_workflow_item_settings", { project: item.project, slug: item.slug, team: pick });
  } catch (e) {
    uiAlert(`Could not save the team: ${e}`);
    return null;
  }
  await refreshWorkflows();
  return wfItem(item.project, item.slug) || item;
}

/// An item's keepers (docs/keepers.md → Keepers and workflows): pick one,
/// then ask it about the item or set what it watches the item for.
async function wfKeepersFlow(item) {
  const key = `${item.project}/${item.slug}`;
  let rows;
  try {
    rows = itemKeeperLines(await invoke("keepers_for_item", { item: key }));
  } catch (e) {
    return uiAlert(`${e}`);
  }
  if (!rows.length) {
    if (await uiConfirm("No keepers yet. A keeper is a session clash wakes for you — make one first?", "Open Keepers"))
      openKeepersTab();
    return;
  }
  const id = await uiChoice({
    message: `Keepers — ${item.meta.title || item.slug}`,
    detail: "A keeper reads the item and reports; moving or approving it stays yours.",
    choices: rows.map((r) => ({ value: r.id, label: `${r.name} — ${r.text}` })),
  });
  if (!id) return;
  const row = rows.find((r) => r.id === id);
  const act = await uiChoice({
    message: row.name,
    choices: [
      { value: "ask", label: "Ask it about this item…" },
      { value: "watch", label: row.watching ? "Change what it watches this item for…" : "Watch this item…" },
    ],
  });
  if (act === "ask") {
    const text = await uiTextPrompt(`Ask ${row.name} about ${item.meta.title || item.slug}`, "", "Call");
    if (!text || !text.trim()) return;
    try {
      await invoke("ask_keeper_about_item", { id, item: key, text });
      flashToast(`${row.name} will get it at its next prompt`);
    } catch (e) {
      uiAlert(`${e}`);
    }
  } else if (act === "watch") {
    const current = (await invoke("keepers_for_item", { item: key })).find((r) => r.id === id)?.watching || [];
    const picked = await uiCheckChoice({
      message: `${row.name} watches ${item.meta.title || item.slug} — wake it when:`,
      items: ITEM_SIGNALS.map((s) => ({ value: s.id, label: s.label, checked: current.includes(s.id) })),
      okLabel: "Save",
      allowNone: true,
    });
    if (!picked) return;
    try {
      await invoke("watch_item_with_keeper", { id, item: key, signals: picked });
      flashToast(picked.length ? `${row.name} watches this item` : `${row.name} stopped watching this item`);
      syncKeepersView();
    } catch (e) {
      uiAlert(`${e}`);
    }
  }
}

/// A conversation about an item (`start_workflow_discussion`): ask what it is
/// about (optional — an empty answer lets the agent open with where the item
/// stands), pick the agent, open the session. It parks nothing, so it runs
/// beside whatever the item is doing.
async function wfDiscuss(item, { topic: preset = null } = {}) {
  const home = ws();
  const topic =
    preset ??
    (await uiPrompt(
      "What do you want to talk about? (optional — leave empty and the agent opens with where the item stands)",
      ""
    ));
  if (topic === null) return;
  const agent = await pickWfAgent(item, "discuss");
  if (agent === null) return;
  try {
    const sid = await invoke("start_workflow_discussion", {
      project: item.project,
      slug: item.slug,
      topic: topic.trim() || null,
      agent,
      cols: 120,
      rows: 40,
    });
    await refreshSessions();
    await openSession(sid, wfSessionName(item, "discuss"), { home });
  } catch (e) {
    uiAlert(`Could not start the discussion: ${e}`);
  }
}

/// The sign-off dialog: what it does, what is still open, and the optional
/// hand-off of the waves' draft PRs to GitHub review. Resolves
/// `{ readyUrls }`, or null when cancelled.
function wfSignOffDialog(model) {
  return new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = document.createElement("div");
    box.className = "dialog-box wf-review wf-signoff";
    const title = document.createElement("p");
    title.textContent = model.title;
    box.appendChild(title);
    const list = (cls, lines) => {
      const ul = document.createElement("ul");
      ul.className = cls;
      for (const l of lines) {
        const li = document.createElement("li");
        li.textContent = l;
        ul.appendChild(li);
      }
      box.appendChild(ul);
    };
    list("wf-signoff-effects", model.effects);
    if (model.warnings.length) {
      const cap = document.createElement("div");
      cap.className = "wf-actions-caption wf-signoff-warn-cap";
      cap.textContent = "Still open";
      box.appendChild(cap);
      list("wf-signoff-warnings", model.warnings);
    }
    const boxes = [];
    if (model.drafts.length) {
      const fs = document.createElement("fieldset");
      fs.className = "wf-review-group";
      const lg = document.createElement("legend");
      lg.textContent = "Hand off to GitHub review (optional)";
      fs.appendChild(lg);
      for (const d of model.drafts) {
        const row = document.createElement("label");
        row.className = "wf-review-opt";
        const input = document.createElement("input");
        input.type = "checkbox";
        input.value = d.url;
        const text = document.createElement("span");
        text.className = "wf-review-opt-text";
        const label = document.createElement("span");
        label.className = "wf-review-opt-label";
        label.textContent = `Mark ${prChipLabel(d)} ready for review`;
        const detail = document.createElement("span");
        detail.className = "wf-review-opt-detail";
        detail.textContent = `${waveList(d.waves || [d.wave])} · a draft — reviewers are notified on GitHub`;
        text.append(label, detail);
        row.append(input, text);
        fs.appendChild(row);
        boxes.push(input);
      }
      box.appendChild(fs);
    }
    const done = (v) => {
      backdrop.remove();
      fitAll();
      resolve(v);
    };
    const actions = document.createElement("div");
    actions.className = "modal-actions";
    const cancel = document.createElement("button");
    cancel.textContent = "Cancel";
    cancel.onclick = () => done(null);
    const ok = document.createElement("button");
    ok.className = "primary";
    ok.textContent = model.okLabel;
    ok.onclick = () => done({ readyUrls: boxes.filter((b) => b.checked).map((b) => b.value) });
    if (model.confirmEmpty) {
      const row = document.createElement("label");
      row.className = "wf-review-opt wf-signoff-confirm";
      const tick = document.createElement("input");
      tick.type = "checkbox";
      const text = document.createElement("span");
      text.textContent = model.confirmEmpty;
      row.append(tick, text);
      box.appendChild(row);
      ok.disabled = true;
      tick.onchange = () => (ok.disabled = !tick.checked);
    }
    actions.append(cancel, ok);
    box.appendChild(actions);
    backdrop.appendChild(box);
    hideBrowserWebviews();
    document.body.appendChild(backdrop);
    wireBackdropDismiss(backdrop, () => done(null));
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done(null);
    });
    setTimeout(() => ok.focus(), 0);
  });
}

/// Sign off the waves of the round in review: seal their work (the backend
/// records the commit it ends at, and later executor kickoffs name it as
/// accepted), optionally hand their draft PRs to GitHub review, then offer
/// the waves that made ready. Signing off without starting is the other
/// button: the waves stay signed off either way.
async function wfApproveWaves(item, root, { next = true } = {}) {
  const home = ws();
  const prs = itemPrs(item.meta, item.prStack, item.prNames).map((p) => ({ ...p, error: (item.prErrors || {})[p.url] || "" }));
  let seals = null;
  try {
    seals = await invoke("workflow_wave_seal_preview", { project: item.project, slug: item.slug });
  } catch (e) {
    dlog(`wave seal preview failed: ${e}`);
  }
  const model = signOffModel(item, prs, seals);
  if (!model) return;
  const pick = await wfSignOffDialog(model);
  if (!pick) return;
  const names = waveList(waveBarState(item).review);
  try {
    await invoke("approve_workflow_waves", { project: item.project, slug: item.slug });
  } catch (e) {
    uiAlert(`Could not sign off the waves: ${e}`);
    return;
  }
  await refreshWorkflows();
  let fresh = wfItem(item.project, item.slug) || item;
  if (root) buildWorkflowView(root, fresh.project, fresh.slug);
  flashToast(`${names} signed off — sealed`);
  // The hand-off goes through the one mark-ready path (its toast and its
  // per-repo failures); the dialog's tick was the confirmation.
  if (pick.readyUrls.length) {
    await wfMarkPrReady(fresh, root, { scope: { all: false, urls: pick.readyUrls }, confirmed: true });
    fresh = wfItem(item.project, item.slug) || fresh;
  }
  if (next && waveBarState(fresh) && waveBarState(fresh).kind === "start")
    await wfStartWaves(fresh, root, { home, message: "Start the next waves?" });
}

/// Move an item to another stage — back from a parked one, or, while an agent
/// works, forward to where its round hands back or anywhere behind it.
///
/// Backwards is a normal move — a diff review that shows the plan was wrong, a
/// PR opened a stage too early, a done item that needs another look. The
/// picker names the stage *and* what it is for. Nothing is deleted or
/// rewritten; only the stage moves. From a working stage the item's agent is
/// stopped first (stashed, so its conversation stays resumable): it owns the
/// item's files while it works.
async function wfMoveBack(item, root, status = null) {
  item = wfItem(item.project, item.slug) || item;
  const m = item.meta;
  const working = ["planning", "implementing", "reviewing"].includes(m.status);
  const targets = wfAllMoveTargetsOf(item);
  if (!targets.length) return;
  const owner = working && item.agentAlive && m.sessionId ? wfSid(item, m.sessionId) : null;
  const title = m.title || item.slug;
  const teams = owner ? teamStopNote([state.sessions.find((s) => s.id === owner)]) : "";
  const also = teams ? ` ${teams}` : "";
  let pick = status;
  if (!pick) {
    pick = await uiListChoice({
      message: working
        ? `${owner ? "Stop the agent and move" : "Move"} "${title}" to which stage?${
            owner ? ` Its conversation is kept.${also}` : ""
          }`
        : `Move "${title}" to which stage? Nothing is deleted or rewritten.`,
      items: targets.map((t) => ({
        label: wfStatusInfo(t).label,
        detail: wfStageBlurb(t),
        value: t,
      })),
    });
  } else if (
    owner &&
    !(await uiConfirm(
      `Stop the agent and move "${title}" to ${wfStatusInfo(pick).label}? Its conversation is kept.${also}`,
      "Stop and move"
    ))
  )
    return;
  if (!pick) return;
  await wfMoveTo(item, root, pick, owner);
}

/// Every stage the picker offers, suggested ones first (see wfAllMoveTargets).
function wfAllMoveTargetsOf(item) {
  const m = item.meta;
  return wfAllMoveTargets(m.status, m.mode || "full", m.phase || "", m.review && m.review.returnStatus);
}

/// The suggested moves from the current stage — what a stepper click and the
/// stop dialog offer (see wfMoveBack).
function wfMoveTargets(item) {
  const m = item.meta;
  const mode = m.mode || "full";
  return ["planning", "implementing", "reviewing"].includes(m.status)
    ? wfStopTargets(m.status, mode, m.phase || "", m.review && m.review.returnStatus)
    : wfRewindTargets(m.status, mode);
}

async function wfMoveTo(item, root, pick, owner) {
  try {
    if (owner) {
      await invoke("stash_session", { sessionId: owner, wait: true });
      dropTerminal(owner);
    }
    await invoke("rewind_workflow_item", { project: item.project, slug: item.slug, status: pick });
    flashToast(`${owner ? "Agent stopped — moved" : "Moved"} to ${wfStatusInfo(pick).label}`);
  } catch (e) {
    uiAlert(`Move failed: ${e}`);
  }
  if (owner) await refreshSessions();
  await refreshWorkflows();
  if (root) buildWorkflowView(root, item.project, item.slug);
}

/// In-memory change-request drafts, keyed by item.
///
/// Guards the real failure: a stray Esc or backdrop click destroying a paragraph
/// you just wrote. Deliberately not localStorage — that is documented as
/// unreliable in this webview, and a draft is not state worth promising to
/// persist across a relaunch.
const wfDrafts = new Map();

/// Compose a change request, then send it.
///
/// This is a prompt-authoring surface, not a form field: the note is appended
/// verbatim to `review.md` under `## Iteration N`, and the agent's first
/// instruction is to read that section. It replaced a one-line `uiPrompt` — in
/// which a multi-paragraph instruction was simply not typeable, and a newline was
/// impossible.
///
/// `target` is "plan" (plan-review) or "diff" (diff-review). One composer serves
/// both; they used to be two divergent inline prompts.
///
/// Resolves `{ note, park, launch }` (or null on dismiss): `park` holds the
/// ids of open comments the human excluded from this round, `launch` is null
/// for "record only" or `{ interactive, skill }` when the fix round should
/// start right away. `onJump(annId)` closes the composer (keeping the draft)
/// and navigates to a comment in the diff.
function wfComposeChangeRequest({ item, target, annotations, onJump, prefill = "" }) {
  return new Promise((resolve) => {
    const key = draftKey(item.project, item.slug);
    // Live copies: rows can be deleted and un/checked while the dialog is up.
    const included = new Map(annotations.map((a) => [a.id, true]));
    let live = [...annotations];
    const includedAnnotations = () => live.filter((a) => included.get(a.id));
    // A kept draft always wins over a prefill: the prefill is clash's
    // suggestion, the draft is the human's unfinished sentence.
    const kept = draftOf(wfDrafts.get(key));
    const seeded = draftHasContent(wfDrafts.get(key)) ? "" : prefill;
    const changes = [...kept.changes];
    const guidance = { ...kept.guidance };
    let filter = "all";
    let previewing = false;
    const collapsed = new Set();

    const el = (tag, cls, text) => {
      const n = document.createElement(tag);
      if (cls) n.className = cls;
      if (text != null) n.textContent = text;
      return n;
    };
    const btn = (label, cls, title, onclick) => {
      const b = el("button", cls, label);
      b.type = "button";
      if (title) b.title = title;
      if (onclick) b.onclick = onclick;
      return b;
    };

    const backdrop = document.createElement("div");
    backdrop.className = "dialog-backdrop";
    const box = el("div", `dialog-box wf-compose wfc${live.length ? " wfc-wide" : ""}`);

    // ── Header: what this is, which round it becomes.
    const head = el("div", "wfc-head");
    const titleRow = el("div", "wfc-title-row");
    titleRow.append(
      el("span", "wfc-title", target === "plan" ? "Request changes to the plan" : "Request changes"),
      el("span", `wf-chip ${target === "plan" ? "wf-review" : "wf-changes"}`, target === "plan" ? "plan" : "code"),
      el("span", "wf-chip", `round ${(item.meta.iteration || 0) + 1}`)
    );
    head.appendChild(titleRow);
    head.appendChild(el("p", "wfc-intro", composerIntro(target, live.length)));
    const answers = unsentAnswersNote(item).trim();
    if (answers) head.appendChild(el("p", "wfc-note-line", `❓ ${answers}`));
    box.appendChild(head);

    const body = el("div", "wfc-body");
    box.appendChild(body);

    // ── Left: the instructions.
    const main = el("section", "wfc-main");
    body.appendChild(main);
    const mainHead = el("div", "wfc-section-head");
    mainHead.appendChild(el("span", "wfc-section-title", noteCaption(target, live.length)));
    const seg = el("div", "wfc-seg");
    const writeTab = btn("Write", "on", "Edit the note");
    const previewTab = btn("Preview", "", "Exactly what lands in review.md — note, changes, guidance and the comments that ride along");
    seg.append(writeTab, previewTab);
    mainHead.appendChild(seg);
    main.appendChild(mainHead);

    const inserts = el("div", "wfc-inserts");
    const tmplBtn = btn(
      "＋ What / Why / Out of scope",
      "wfc-insert",
      "Insert the three-section scaffold for a thorough request — most rounds are fine as one sentence"
    );
    inserts.appendChild(tmplBtn);
    let findingsBtn = null;
    if (item.hasAgentReview || item.meta.reviewRound) {
      findingsBtn = btn(
        "＋ Review findings…",
        "wfc-insert",
        "Paste an agent review round's findings here, to edit into this round's instructions"
      );
      inserts.appendChild(findingsBtn);
    }
    main.appendChild(inserts);

    let suggest = null;
    if (!seeded && item.lastAgentReview && !draftHasContent(wfDrafts.get(key))) {
      suggest = el("p", "wf-compose-suggest");
      const slink = btn("insert them as your starting point", "wf-compose-suggest-link");
      suggest.append(el("span", null, `${roundLabel(item.lastAgentReview)} left findings — `), slink);
      main.appendChild(suggest);
    }

    const field = el("textarea", "wf-compose-input wfc-input");
    field.rows = live.length ? 9 : 12;
    field.spellcheck = false;
    field.value = kept.text || seeded || "";
    field.placeholder = composerPlaceholder(target, live.length);
    main.appendChild(field);
    if (suggest) {
      suggest.querySelector("button").onclick = () => {
        if (findingsBtn) findingsBtn.onclick();
        suggest.remove();
      };
      field.addEventListener("input", () => {
        if (field.value.trim()) suggest.remove();
      });
    }
    const preview = el("div", "wf-md wf-compose-preview wfc-preview");
    preview.hidden = true;
    main.appendChild(preview);

    // The change list: one line per thing to do, numbered in the note so the
    // agent can report on each.
    const changesWrap = el("div", "wfc-changes");
    main.appendChild(changesWrap);
    const renderChanges = () => {
      changesWrap.innerHTML = "";
      const h = el("div", "wfc-section-head");
      h.appendChild(el("span", "wfc-section-title", "Changes"));
      h.appendChild(el("span", "wfc-hint", changes.length ? `${changes.length} — numbered in the note` : "one line per thing to do, optional"));
      changesWrap.appendChild(h);
      const list = el("ol", "wfc-change-list");
      changes.forEach((c, i) => {
        const li = el("li", "wfc-change");
        const num = el("span", "wfc-change-num", String(i + 1));
        const input = el("input", "wfc-change-text");
        input.type = "text";
        input.value = c;
        input.oninput = () => {
          changes[i] = input.value;
          paintSummary();
        };
        const up = btn("↑", "icon-btn wfc-mini", "Move up", () => {
          if (i === 0) return;
          [changes[i - 1], changes[i]] = [changes[i], changes[i - 1]];
          renderChanges();
        });
        up.disabled = i === 0;
        const rm = btn("✕", "icon-btn wfc-mini danger", "Remove this change", () => {
          changes.splice(i, 1);
          renderChanges();
        });
        li.append(num, input, up, rm);
        list.appendChild(li);
      });
      changesWrap.appendChild(list);
      const add = el("div", "wfc-change-add");
      const input = el("input", "wfc-change-text");
      input.type = "text";
      input.placeholder = "Add a change — e.g. rename the flag to match the API (Enter)";
      const addBtn = btn("＋ Add", "wfc-add-btn", "Add this change to the list");
      const commit = () => {
        const v = input.value.trim();
        if (!v) return;
        changes.push(v);
        renderChanges();
        const next = changesWrap.querySelector(".wfc-change-add input");
        if (next && next.focus) next.focus();
      };
      addBtn.onclick = commit;
      input.onkeydown = (e) => {
        if (e.key === "Enter" && !e.metaKey && !e.ctrlKey) {
          e.preventDefault();
          commit();
        }
      };
      add.append(input, addBtn);
      changesWrap.appendChild(add);
      paintSummary();
    };

    // ── Right: the comments to fix.
    const side = el("section", "wfc-side");
    if (live.length) body.appendChild(side);
    const renderAnnos = () => {
      side.innerHTML = "";
      if (!live.length) {
        side.remove();
        box.classList.remove("wfc-wide");
        paintSummary();
        return;
      }
      const inc = includedAnnotations().length;
      const sh = el("div", "wfc-section-head");
      sh.appendChild(el("span", "wfc-section-title", "Comments to fix"));
      sh.appendChild(el("span", `wf-chip ${inc === live.length ? "wf-done" : "wf-changes"}`, `${inc} of ${live.length}`));
      side.appendChild(sh);
      side.appendChild(
        el(
          "p",
          "wfc-hint wfc-side-hint",
          "Ticked comments go to the agent with this round. Untick one to park it — it stays on the diff for a later round."
        )
      );

      const bar = el("div", "wfc-side-tools");
      const fseg = el("div", "wfc-seg");
      const count = (f) => filterAnnotations(live, f).length;
      for (const [f, label] of [
        ["all", `All ${live.length}`],
        ["you", `Yours ${count("you")}`],
        ["agent", `Agent ${count("agent")}`],
      ]) {
        if (f !== "all" && !count(f)) continue;
        const b = btn(label, filter === f ? "on" : "", null, () => {
          filter = f;
          renderAnnos();
        });
        fseg.appendChild(b);
      }
      bar.appendChild(fseg);
      const shown = filterAnnotations(live, filter);
      bar.appendChild(
        btn("Include all", "wfc-mini-btn", "Send every listed comment with this round", () => {
          for (const a of shown) included.set(a.id, true);
          renderAnnos();
        })
      );
      bar.appendChild(
        btn("Park all", "wfc-mini-btn", "Keep every listed comment for a later round", () => {
          for (const a of shown) included.set(a.id, false);
          renderAnnos();
        })
      );
      side.appendChild(bar);

      const groups = el("div", "wfc-groups");
      for (const g of groupAnnotationsByFile(shown)) {
        const grp = el("div", "wfc-group");
        const gin = g.items.filter((a) => included.get(a.id)).length;
        const gh = btn("", "wfc-group-head", collapsed.has(g.file) ? "Show this file's comments" : "Hide this file's comments");
        gh.innerHTML =
          `<span class="wfc-caret">${collapsed.has(g.file) ? "▸" : "▾"}</span>` +
          `<span class="wfc-file">${escapeHtml(g.file)}</span>` +
          `<span class="wfc-group-count">${gin}/${g.items.length}</span>`;
        gh.onclick = () => {
          if (collapsed.has(g.file)) collapsed.delete(g.file);
          else collapsed.add(g.file);
          renderAnnos();
        };
        grp.appendChild(gh);
        if (!collapsed.has(g.file)) for (const a of g.items) grp.appendChild(annoCard(a));
        groups.appendChild(grp);
      }
      side.appendChild(groups);
      paintSummary();
    };

    function annoCard(a) {
      const on = !!included.get(a.id);
      const card = el("div", `wfc-anno${on ? "" : " parked"}`);
      const top = el("div", "wfc-anno-top");
      const tick = el("label", "wfc-tick");
      const cb = el("input");
      cb.type = "checkbox";
      cb.checked = on;
      cb.title = "Send this comment with the round (unticked = park it for a later round)";
      cb.onchange = () => {
        included.set(a.id, cb.checked);
        renderAnnos();
      };
      tick.append(cb, el("span", "wfc-line", `L${a.line}`));
      top.appendChild(tick);
      const who = annotationAuthor(a);
      top.appendChild(el("span", `wf-chip ${who === "agent" ? "wf-pr" : "wf-review"}`, who === "agent" ? "agent" : "you"));
      const grade = wfGradeBadge(a);
      if (grade) top.appendChild(grade);
      const conf = wfConfidenceBadge(annotationConfidence(a));
      if (conf) top.appendChild(conf);
      if (!on) top.appendChild(el("span", "wfc-parked", "parked"));
      top.appendChild(el("span", "spacer"));
      const hasGuide = !!(guidance[a.id] || "").trim();
      const guideBtn = btn(hasGuide ? "✎ How to fix" : "＋ How to fix", "wfc-mini-btn", "Tell the agent how you want this one fixed — added to the note", () => {
        guidance[a.id] = guidance[a.id] || "";
        card.classList.add("guiding");
        const g = card.querySelector(".wfc-guide");
        if (g && g.focus) g.focus();
      });
      const jump = btn("↗", "icon-btn wfc-mini", "Show this comment in the diff (the dialog closes; everything here is kept as a draft)", () => {
        keepDraft();
        done(null);
        if (onJump) onJump(a.id);
      });
      const del = btn("✕", "icon-btn wfc-mini danger", "Delete this comment thread", async () => {
        if (!(await uiConfirm(`Delete the comment on ${a.file}:${a.line}?`, "Delete"))) return;
        try {
          await invoke("delete_workflow_annotation", { project: item.project, slug: item.slug, id: a.id });
          live = live.filter((x) => x.id !== a.id);
          included.delete(a.id);
          delete guidance[a.id];
          renderAnnos();
        } catch (e) {
          uiAlert(`Delete failed: ${e}`);
        }
      });
      top.append(guideBtn, jump, del);
      card.appendChild(top);
      const text = el("div", "wfc-anno-body", (grade ? findingGrade(a.body).text : (a.body || "").trim()) || "(no text)");
      text.title = "Click to expand";
      text.onclick = () => text.classList.toggle("open");
      card.appendChild(text);
      if ((a.lineContent || "").trim()) card.appendChild(el("code", "wfc-anno-code", a.lineContent.trim()));
      const guide = el("textarea", "wfc-guide");
      guide.rows = 2;
      guide.placeholder = "How should this be fixed? (goes to the agent under “On the comments”)";
      guide.value = guidance[a.id] || "";
      guide.oninput = () => {
        guidance[a.id] = guide.value;
        paintSummary();
      };
      if (hasGuide || guidance[a.id] !== undefined) card.classList.add("guiding");
      card.appendChild(guide);
      return card;
    }

    // ── Footer: what happens after, what will be sent, send.
    const foot = el("div", "wfc-foot");
    box.appendChild(foot);
    const nextRow = el("div", "wfc-next");
    nextRow.appendChild(el("span", "wfc-section-title", "Then"));
    const nseg = el("div", "wfc-seg");
    const recordTab = btn("Record only", "on", "Record the round; launch the agent later from the action bar");
    const launchTab = btn("Record & launch the fix round", "", "Record the round and start the agent right away");
    nseg.append(recordTab, launchTab);
    nextRow.appendChild(nseg);
    foot.appendChild(nextRow);
    let launching = false;
    const launchRow = el("div", "wfc-launch");
    launchRow.hidden = true;
    const field2 = (label, control) => {
      const l = el("label", "wfc-field");
      l.append(el("span", "wfc-field-label", label), control);
      return l;
    };
    const interactionSel = el("select");
    interactionSel.title = "How the round runs — the agent asks in-session when you leave it on 'ask'";
    for (const [v, l] of [
      ["ask", "Ask me when it starts"],
      ["interactive", "Interactive"],
      ["autonomous", "Autonomous"],
    ]) {
      const o = el("option", null, l);
      o.value = v;
      interactionSel.appendChild(o);
    }
    const skillInput = el("input");
    skillInput.type = "text";
    skillInput.placeholder = "clash-workflow";
    skillInput.spellcheck = false;
    skillInput.title =
      "Executor skill for this round. Leave empty for clash-workflow; a custom skill must honor the same file contract (docs/workflows.md).";
    const agentSel = wfAgentSelect(item);
    launchRow.append(field2("Agent", agentSel), field2("Mode", interactionSel), field2("Skill", skillInput));
    foot.appendChild(launchRow);

    const error = el("p", "wf-compose-error");
    error.hidden = true;
    foot.appendChild(error);
    const footRow = el("div", "wfc-foot-row");
    const summary = el("p", "wfc-summary");
    const actions = el("div", "modal-actions");
    const cancel = btn("Cancel", "", "Close — everything typed here is kept as a draft");
    const send = btn(submitLabel(false), "primary", "⌘↵");
    actions.append(cancel, send);
    footRow.append(summary, actions);
    foot.appendChild(footRow);

    function paintSummary() {
      const guided = includedAnnotations().filter((a) => (guidance[a.id] || "").trim()).length;
      summary.textContent = composerSummary({
        text: field.value,
        changes,
        included: includedAnnotations().length,
        total: live.length,
        guided,
      });
    }
    const setLaunch = (on) => {
      launching = on;
      recordTab.classList.toggle("on", !on);
      launchTab.classList.toggle("on", on);
      launchRow.hidden = !on;
      send.textContent = submitLabel(on);
    };
    recordTab.onclick = () => setLaunch(false);
    launchTab.onclick = () => setLaunch(true);

    const composed = () =>
      composeChangeNote({ text: field.value, changes, guidance, annotations: includedAnnotations() });
    const showPreview = (on) => {
      previewing = on;
      writeTab.classList.toggle("on", !on);
      previewTab.classList.toggle("on", on);
      field.hidden = on;
      changesWrap.hidden = on;
      inserts.hidden = on;
      preview.hidden = !on;
      if (on) {
        const note = composed();
        const annos = annotationsMarkdown(includedAnnotations());
        const full = note + (annos ? `${note ? "\n\n" : ""}### Open annotations\n\n${annos}` : "");
        renderMarkdown(preview, full || "_(nothing to send yet)_");
      } else field.focus();
    };
    writeTab.onclick = () => showPreview(false);
    previewTab.onclick = () => showPreview(true);
    field.addEventListener("input", paintSummary);

    tmplBtn.onclick = () => {
      const tmpl = changeRequestTemplate(target);
      // Prepend rather than replace — never destroy what is already typed.
      field.value = field.value.trim() ? `${tmpl}\n${field.value}` : tmpl;
      if (previewing) showPreview(false);
      field.focus();
      field.setSelectionRange(0, 0);
      paintSummary();
    };
    if (findingsBtn) {
      findingsBtn.onclick = async () => {
        let md = "";
        try {
          md = await invoke("get_workflow_doc", { project: item.project, slug: item.slug, doc: "agent-review.md" });
        } catch (e) {
          dlog(`insert findings failed: ${e}`);
        }
        const rounds = agentReviewRounds(md);
        if (!rounds.length) {
          flashToast("No agent review rounds to insert from");
          return;
        }
        // Picked by *index*, not by number: numbers restart per target, so
        // "Review 1" can name two different rounds in one file.
        let index = rounds.length - 1;
        if (rounds.length > 1) {
          const picked = await uiChoice({
            message: "Insert which review round's findings?",
            choices: [...rounds].reverse().map((r, i) => {
              const tally = confidenceTally(findingConfidenceCounts((roundFindingsAt(md, r.index) || {}).text));
              return {
                label: `${roundLabel(r)}${r.heading ? ` — ${r.heading}` : ""}` + (tally ? ` · ${tally} confidence` : ""),
                value: String(r.index),
                primary: i === 0,
              };
            }),
          });
          if (!picked) return;
          index = Number(picked);
        }
        const found = roundFindingsAt(md, index);
        if (!found) {
          flashToast(`${roundLabel(rounds[index])} has no findings to insert`);
          return;
        }
        // Append rather than replace — the note frames the findings.
        field.value = field.value.trim() ? `${field.value.replace(/\s+$/, "")}\n\n${found.text}\n` : `${found.text}\n`;
        if (previewing) showPreview(false);
        field.focus();
        field.setSelectionRange(field.value.length, field.value.length);
        paintSummary();
      };
    }

    const done = (value) => {
      backdrop.remove();
      resolve(value);
      if (typeof fitAll === "function") fitAll();
    };
    const keepDraft = () => {
      const d = { text: field.value, changes: changes.filter((c) => (c || "").trim()), guidance };
      if (draftHasContent(d)) wfDrafts.set(key, d);
      else wfDrafts.delete(key);
    };
    const dismiss = () => {
      keepDraft();
      done(null);
    };
    const submit = () => {
      const note = composed().trim();
      const check = canSubmitChangeRequest({ note, openCount: includedAnnotations().length, target });
      if (!check.ok) {
        error.textContent = check.reason;
        error.hidden = false;
        field.focus();
        return;
      }
      // Kept until the round is recorded: a refused request must not cost
      // the note. The caller clears it on success.
      keepDraft();
      done({
        clearDraft: () => wfDrafts.delete(key),
        note,
        park: live.filter((a) => !included.get(a.id)).map((a) => a.id),
        launch: launching
          ? {
              interactive: interactiveParam(interactionSel.value),
              skill: skillInput.value.trim() || null,
              agent: agentSel.value,
            }
          : null,
      });
    };

    cancel.onclick = dismiss;
    send.onclick = submit;
    wireBackdropDismiss(backdrop, dismiss);
    backdrop.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") dismiss();
      // Enter types a newline; ⌘/Ctrl+Enter sends — the multiline uiDialog's
      // contract, so the muscle memory carries over.
      if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        submit();
      }
    });

    renderChanges();
    renderAnnos();
    backdrop.appendChild(box);
    if (typeof hideBrowserWebviews === "function") hideBrowserWebviews();
    document.body.appendChild(backdrop);
    setTimeout(() => {
      field.focus();
      // Cursor at the end, so a restored draft is continued rather than overwritten.
      field.setSelectionRange(field.value.length, field.value.length);
    }, 0);
  });
}

/// Fetch the open annotations for an item, so the composer can show them.
/// Failure is non-fatal: the composer still opens, just without the list.
async function wfOpenAnnotations(item) {
  try {
    const file = await invoke("get_workflow_annotations", {
      project: item.project,
      slug: item.slug,
    });
    const all = (file && file.annotations) || [];
    return all.filter((a) => a.status === "open");
  } catch (e) {
    dlog(`wfOpenAnnotations failed: ${e}`);
    return [];
  }
}

/// PR-button degradation: gh missing/unauthenticated disables PR flows with
/// a setup hint instead of a hard failure.
function wfGhHint(e) {
  const msg = String(e);
  if (msg.startsWith("gh-unavailable:"))
    return "GitHub CLI (gh) is not installed — `brew install gh`, then retry.";
  if (msg.startsWith("gh-unauthenticated:"))
    return "gh is not authenticated — run `gh auth login`, then retry.";
  if (msg.startsWith("forge-unsupported:"))
    return (
      "This repository's forge isn't supported for PR features — " +
      "Settings › Workflows › Forge can force GitHub if the detection is wrong."
    );
  return null;
}

/// Action bar — per-status primary/secondary actions. The Mark-ready confirm
/// IS the validation act (there is deliberately no separate 'validated'
/// state).
function renderWfActions(bar, root, item) {
  bar.innerHTML = "";
  const st = item.meta.status;
  // A finished review round nobody has acted on yet. While one is waiting,
  // *applying* it is the default action and the stage's own approve is
  // demoted — approving over the top of an unread review should take a
  // deliberate click.
  // A round that judged its own findings not worth applying is not a reason to
  // demote the stage's approve — there is nothing waiting to be done.
  const pendingRound = pendingReviewRound(item);
  // A check run whose findings wait for you counts the same way.
  const runApply = item.run && item.run.apply;
  const reviewPending =
    (!!pendingRound && pendingRound.apply !== false) ||
    !!(runApply && runApply.state === "pending" && !runApply.auto);
  // Three labeled zones instead of one undifferentiated row: actions ON the
  // current step's artifact (reviews, explain, open things — nothing moves),
  // the decisions that ADVANCE the pipeline, and item-lifecycle actions.
  // Mixed together, "which button moves this forward?" was a guessing game.
  const zones = {};
  // The captions carry the *rule* of the zone, not just its name: "which of
  // these moves the item?" was still a guess when they read "This step" and
  // "Continue" — three words each answers it before any button is read.
  for (const [key, label, why] of [
    ["step", "This step · stays here", "Work on the current stage — none of these moves the item"],
    ["advance", "Continue · moves the item", "The decisions that move this item to its next stage"],
    ["item", "Item · back, park, share", "The item as a whole: send it back a stage, park it, share it"],
  ]) {
    const g = document.createElement("div");
    g.className = `wf-actions-group wf-actions-${key}`;
    g.title = why;
    const cap = document.createElement("span");
    cap.className = "wf-actions-caption";
    cap.textContent = label;
    g.appendChild(cap);
    const btns = document.createElement("span");
    btns.className = "wf-actions-btns";
    g.appendChild(btns);
    bar.appendChild(g);
    zones[key] = { group: g, btns };
  }
  // A multi-wave item is approved wave by wave: its own approvals wait
  // until no wave remains (the last waves are approved by the same click —
  // see wfTransition).
  const holdApproval = wavesHoldApproval(item);
  const FINAL_ACTS = new Set(["approve-done", "approve-pr-draft", "mark-done"]);
  // `act` names the action for the next-step recommender (wf-next.js); an
  // action without one is never recommended.
  const add = (label, cls, fn, title = "", zone = "advance", act = "") => {
    const b = document.createElement("button");
    if (holdApproval && FINAL_ACTS.has(act)) return b;
    b.textContent = label;
    if (cls) b.className = cls;
    if (title) b.title = title;
    if (act) b.dataset.act = act;
    // Wrapped centrally rather than per-handler so a *new* action cannot ship
    // without feedback: a sync handler settles before paint and never shows the
    // spinner, an async one shows it for exactly as long as it runs. A human
    // click also hands the item back from autopilot's step budget.
    // `fn` gets the click: a handler that opens a menu must stop it, or the
    // same click reaches the document listener that closes every menu.
    b.onclick = (ev) => {
      if (item.autopilotSteps)
        invoke("workflow_run_reset_autopilot", { project: item.project, slug: item.slug }).catch(
          () => {}
        );
      return busyButton(b, () => fn(ev));
    };
    zones[zone].btns.appendChild(b);
    return b;
  };
  // A line of guidance among the buttons, for a decision the bar cannot offer.
  const note = (text, zone = "advance") => {
    const s = document.createElement("span");
    s.className = "wf-actions-note wf-waves-issue";
    s.textContent = text;
    zones[zone].btns.appendChild(s);
  };
  // The round's agent stopped on its provider's usage limit: going on with
  // another agent is the way forward, so it leads.
  const limited = wfAgentLimit(item);
  const limitButton = () => {
    if (!limited) return;
    note(`The agent stopped on its usage limit: ${limited.message}`, "step");
    add(
      "↻ Continue on another agent…",
      "primary",
      () => wfContinueElsewhere(item, root),
      "Stop this session and carry the round on with another agent CLI — it is told what was already done",
      "step",
      "continue-elsewhere"
    );
  };
  // The waves of a multi-wave item, at every parked code stage: sign off the
  // round in review (and start the next), or start the next when nothing
  // waits. Wave approvals come before the stage's own. An unreadable
  // waves.json holds the item's approvals (the backend still counts its waves
  // as open), so the bar says why and how to repair it.
  const waveButtons = () => {
    const issue = wavesIssueGuidance(item);
    if (issue) {
      note(issue);
      return;
    }
    const wv = waveBarState(item);
    if (!wv) return;
    if (wv.kind === "approve-last") {
      // The item's own approvals sign these off on the way, but that is not
      // obvious from "Mark PR ready" or a merge: the sign-off is a button too.
      add(
        `✓ Sign off ${waveList(wv.review)}`,
        reviewPending ? "" : "primary",
        () => wfApproveWaves(item, root, { next: false }),
        `Seal the work of ${waveList(wv.review)} — the last waves; the item closes only once every wave is signed off`,
        "advance",
        "approve-waves"
      );
    } else if (wv.kind === "approve") {
      add(
        `✓ Sign off ${waveList(wv.review)} → next waves…`,
        reviewPending ? "" : "primary",
        () => wfApproveWaves(item, root),
        `Seal the work of ${waveList(wv.review)} and pick the waves that start next — ${wv.text}`,
        "advance",
        "approve-waves"
      );
      add(
        `✓ Sign off ${waveList(wv.review)} only`,
        "",
        () => wfApproveWaves(item, root, { next: false }),
        "Approve these waves and start nothing yet",
        "advance"
      );
    } else if (wv.kind === "start") {
      add(
        "▶ Start next waves…",
        reviewPending ? "" : "primary",
        () => wfStartWaves(item, root),
        `Pick the next waves — ready: ${waveList(wv.ready)}. Compatible ones can run in parallel. Spends tokens.`,
        "advance",
        "start-waves"
      );
    }
  };
  // Empty zones vanish at the end of the render (see the tail of this fn).
  const abandon = () =>
    add(
      "Abandon",
      "",
      async () => {
        if (
          !(await uiConfirm(`Abandon "${item.meta.title || item.slug}"? The files stay on disk.`))
        )
          return;
        wfTransition(item, root, "abandoned");
      },
      "Park this item — nothing is deleted, and Reopen brings it back",
      "item"
    );

  // One flow for both targets: it snapshots the iteration (diff + plan +
  // annotations) into history/ and bumps the counter, so every change round
  // has a before/after — a plan revision used to leave no trace of what it
  // changed. The composer decides the round's whole shape: which comments
  // ride along (unchecked ones are parked), and whether the fix round
  // launches immediately (with interaction mode + optional skill override).
  const requestChanges = (target = "diff", prefill = "") =>
    wfRequestChanges(item, root, target, prefill);

  // Apply a finished review round in one click.
  //
  // The mechanism is deliberately the same one "Request changes" uses — record
  // a change round (which freezes the current plan as a version and appends
  // the note to review.md), then launch the agent to carry it out. What
  // changes is who writes the note: the round's own findings do. A review that
  // only takes effect once the human retypes it reads as a review that
  // evaporated, which is exactly how this felt before the button existed.
  //
  // Both ways out stay available in one dialog: apply as it stands, or open
  // the composer pre-filled and say something of your own first.
  const applyReview = async () => {
    const round = pendingReviewRound(item);
    if (!round) return;
    const isPlan = item.meta.status === "plan-review";
    const target = isPlan ? "plan" : "diff";
    const note = await wfApplyReviewNoteFor(item, round, target);
    const what = isPlan ? "the plan" : "the code";
    const pick = await uiChoice({
      message: `Apply agent review round ${round.round} to ${what}?`,
      detail:
        `The round's findings become iteration ${(item.meta.iteration || 0) + 1}'s instructions, ` +
        `and an agent session applies them (spends tokens). ` +
        (isPlan
          ? "The current plan is frozen as a version first, so the Plan tab can show exactly what the round changed. "
          : "The current diff is frozen first, so the Timeline keeps what you reviewed. ") +
        `The item comes back to ${isPlan ? "plan review" : "diff review"} when it is done.`,
      choices: [
        { label: "Apply now", value: "go", primary: true },
        { label: "Edit the note first…", value: "edit" },
      ],
    });
    if (!pick) return;
    if (pick === "edit") return requestChanges(target, note);
    const failed = (e) => uiAlert(`Apply review failed: ${e}`);
    try {
      await wfRecordAndRevise(item, root, note);
    } catch (e) {
      const retry = (fresh) => wfRecordAndRevise(fresh, root, note).catch(failed);
      if (!(await wfWorktreeRecovery(item, e, retry))) failed(e);
    }
  };

  // Offered at every decision state while a round is waiting to be acted on.
  // Primary there, and the pipeline's own "approve" is demoted while it is:
  // you asked for a review, it came back with findings, so acting on them is
  // the default — approving over the top of an unread review should be a
  // deliberate click, not the one your hand is already on.
  const applyReviewButton = () => {
    const round = pendingReviewRound(item);
    if (!round || !WF_REVIEWABLE.has(item.meta.status)) return;
    const isPlan = item.meta.status === "plan-review";
    // The round's own call rides the label: it either found work worth a round
    // or it didn't, and that is the single most useful thing to know before
    // spending tokens on one.
    const says =
      round.apply === true ? " · recommended" : round.apply === false ? " · not needed" : "";
    add(
      `↻ Apply ${roundLabel(round).toLowerCase()} → ${isPlan ? "revise plan" : "fix round"}${says}`,
      round.apply === false ? "" : "primary",
      () => applyReview(),
      (round.apply === true
        ? `Round ${round.round} recommends applying${round.applyReason ? `: ${round.applyReason}` : ""}. `
        : round.apply === false
          ? `Round ${round.round} says this is not worth a round${
              round.applyReason ? `: ${round.applyReason}` : ""
            }. You can still apply it. `
          : "") +
        `Turns the findings into the next round's instructions and launches the agent — ` +
        `${isPlan ? "the plan is versioned" : "the diff is frozen"} first, and you can edit the note before it goes`,
      "advance",
      "apply-review"
    );
  };

  // Offered wherever a PR and a finished round coexist: sharing an existing
  // round must never cost a new one.
  const postRoundButton = () => {
    // Any PR will do: a linked-only item's reviewers are reviewers.
    const prs = itemPrs(item.meta, null, item.prNames);
    if (!item.lastAgentReview || !prs.length) return;
    add(
      `↗ Post round ${item.lastAgentReview.round} to PR${prScopeSuffix(prs, "post")}`,
      "",
      () => publishWfReview(item),
      prs.length > 1
        ? `Post the latest agent review round as one comment — the click asks which of this item's ${prs.length} pull requests it goes to: any of them, or all. No agent, no tokens.`
        : "Post the latest agent review round to the pull request as one comment — no agent, no tokens",
      "step"
    );
  };

  // Every agent pass that judges or explains this item without moving it —
  // the stage's review (which may end in a verdict on the PR), plan vs
  // changes, the explanations, answering PR comments — goes through one launcher. `🔍 Check…` runs
  // any subset as one check run, whose findings become one change round; `▾`
  // runs one pass on its own. Catalogue and gates: wf-checks.js. The run:
  // run.json, see docs/workflows.md → Check runs.
  const checkButtons = () => {
    const ctx = wfChecksCtx(item);
    if (ctx.canReview && !item.run) {
      add(
        "🔍 Check…",
        "",
        () => wfComposeChecks(item),
        "Pick the agent checks to run on this iteration — any subset. Explanations run alongside, the rest one after another, and their findings become one change round. Spends tokens.",
        "step",
        "checks"
      );
    }
    const solo = wfSoloChecks(item, root, ctx);
    if (!solo.length) return;
    // A bare ▾ only reads as "more checks" beside 🔍 Check…; on its own (a
    // run in flight, an agent at work) it says what it opens.
    const beside = ctx.canReview && !item.run;
    const menu = add(
      beside ? "▾" : "Run one check ▾",
      beside ? "wf-caret-btn" : "",
      (ev) => {
        ev.stopPropagation(); // the same click would bubble to hideContextMenu
        const r = menu.getBoundingClientRect();
        showContextMenu(r.left, r.bottom + 2, solo);
      },
      item.run
        ? "A check run is in flight — an explanation can still run alongside it"
        : "Run one check on its own, with its own options",
      "step"
    );
  };

  // An explainer runs alongside whatever else the item is doing, so a running
  // one shows as its own button: open its session, or stop tracking it.
  const explainRunning = () => {
    for (const [target, what] of [
      ["explain-plan", "plan"],
      ["explain-diff", "changes"],
    ]) {
      const running = runningExplainer(item, target);
      if (!running) continue;
      add(
        `◫ Explaining ${what}… · open`,
        "",
        () => openSession(wfSid(item, running.sessionId)),
        `An agent is writing the ${what} explanation alongside this item's other work — open its session. The tab updates when it finishes.`,
        "step"
      );
      add(
        "✕",
        "",
        () => endWfExplainer(item, root, target),
        "Stop tracking this explanation round (its session is left alone) — use it when the session will never finish, then launch a fresh one",
        "step"
      );
    }
  };

  // The item's PRs are one set: multi-repo work means the primary is just one
  // of them — or absent entirely (this repo merges without a PR while the
  // linked ones exist). Offered wherever the item HAS PRs; gating it on
  // `meta.pr` stranded linked-only items with no way to open anything.
  const openPrsButton = (style = "") => {
    if (!itemPrs(item.meta, null, item.prNames).length) return;
    add(
      wfOpenPrLabel(item),
      style,
      () => openWorkflowPr(item),
      itemPrs(item.meta, null, item.prNames).length > 1
        ? "Open this item's pull requests in the browser panel — the click asks which of them; all are pre-selected"
        : "Open this item's pull request in the browser panel",
      "step",
      "open-prs"
    );
  };

  // Multi-repo work lands as several PRs (backend + frontend + contracts);
  // linking the others makes the item track/refresh/open all of them. The
  // linked list never drives status — that stays the primary PR's job.
  const linkPrButton = () => {
    if (!["diff-review", "pr-draft", "pr-ready"].includes(st)) return;
    add(
      "🔗 Link a PR…",
      "",
      async () => {
        const url = await uiPrompt(
          "PR URL in another repository — this item will track it alongside its own PR:"
        );
        if (!url || !url.trim()) return;
        try {
          await invoke("attach_workflow_linked_pr", {
            project: item.project,
            slug: item.slug,
            url: url.trim(),
          });
          flashToast("PR linked");
          await refreshWorkflows();
          buildWorkflowView(root, item.project, item.slug);
        } catch (e) {
          uiAlert(`Link failed: ${e}`);
        }
      },
      "Track a pull request from another repository on this item — multi-repo work lands as several PRs, and Open PRs opens them all",
      "step"
    );
  };

  // The agent's open questions, at every stage parked on you: answered here,
  // the answers ride into the next round. `decisions` makes it recommendable.
  const openDecisionCount = openDecisions(item).length;
  if (openDecisionCount && WF_REVIEWABLE.has(st)) {
    add(
      `❓ Decisions (${openDecisionCount})`,
      "",
      () => {
        const ts = wfTabState.get(wfKey(item.project, item.slug));
        if (ts) ts.subView = "decisions";
        buildWorkflowView(root, item.project, item.slug);
      },
      "The workflow agent asked questions only you can answer — answer them before the next round, which applies your answers",
      "step",
      "decisions"
    );
  }

  switch (st) {
    case "draft":
      add(
        "▶ Start planning",
        "primary",
        () => launchWfAgent(item, "plan", root),
        "Spend tokens: launch an agent session that explores the repo and writes plan.md, then hands it back for your review",
        "advance",
        "start-planning"
      );
      abandon();
      break;

    case "reviewing": {
      // Gated: no Approve while a round is in flight. The only ways out are the
      // agent finishing, ending the round, or abandoning the item.
      const r = item.meta.review || {};
      const via = r.returnStatus ? wfStatusInfo(r.returnStatus).label : "where it started";
      limitButton();
      if (item.agentResumable) {
        add("▶ Resume reviewer", "primary", () => openSession(wfSid(item, item.meta.sessionId)),
          "The reviewer was stopped — resume its session where it left off", "step",
          "open-session");
      } else if (item.agentAlive === false) {
        add("⚠ End review round", "primary", () => cancelWfReview(item, root),
          "The reviewer session is gone — unlock the item", "step", "end-round");
      } else if (item.meta.sessionId) {
        add("Open review session", limited ? "" : "primary", () => openSession(wfSid(item, item.meta.sessionId)),
          `Review round ${r.round || 1} — ${r.depth || "standard"} ${r.target || ""}`.trim(), "step",
          "open-session");
      }
      add("End round", "", () => cancelWfReview(item, root), `Returns the item to ${via}`, "step");
      abandon();
      break;
    }

    case "planning":
    case "implementing":
      limitButton();
      if (item.agentResumable) {
        add(
          "▶ Resume agent",
          "primary",
          () => openSession(wfSid(item, item.meta.sessionId)),
          "The agent was stopped — resume its conversation where it left off",
          "step",
          "open-session"
        );
      }
      if (item.agentAlive === false) {
        add(
          "⚠ Relaunch agent",
          item.agentResumable ? "" : "primary",
          () =>
            launchWfAgent(
              item,
              // The same phase, which is why clash records it: at
              // `implementing` the status cannot say whether the round was a
              // plan revision or a code round. Items mid-round across the
              // upgrade have no record, and `implement` is the safer guess
              // for them — an item only reaches `implementing` with an
              // approved plan, and the phase that cannot rewind the pipeline
              // fails visibly (code work from a plan note) instead of
              // silently (a rewritten plan and a PR left as it was).
              recordedPhase(item.meta, st === "planning" ? "plan" : "implement"),
              root
            ),
          item.agentResumable
            ? "Start over: spend tokens on a fresh session on the same phase — the stopped one's conversation is not carried over"
            : "The recorded agent session is gone — spend tokens to start a fresh one on the same phase",
          "step",
          "relaunch"
        );
      } else if (item.meta.sessionId) {
        add(
          "Open agent session",
          limited ? "" : "primary",
          () => openSession(wfSid(item, item.meta.sessionId)),
          "Open the running agent's terminal — watch it work or answer its questions",
          "step",
          "open-session"
        );
      }
      abandon();
      break;

    case "plan-review":
      applyReviewButton();
      // An unreadable waves.json cannot be approved: only a change request
      // can repair it, so that is the one decision on offer.
      if (wavesIssue(item)) {
        note(wavesIssueGuidance(item));
        add(
          "✎ Request changes…",
          "primary",
          () => requestChanges("plan"),
          "Say what should change — the planner repairs waves.json in the next round, and the current plan is frozen as a version first",
          "advance",
          "request-changes"
        );
        abandon();
        break;
      }
      // Every wave signed off: nothing to pick, the plan is approved as usual.
      if (waveBoard(item) && !waveSummary(item).allDone) {
        add(
          "✓ Approve plan → start waves…",
          reviewPending ? "" : "primary",
          () => wfStartWaves(item, root, { message: "Approve the plan and start which waves?" }),
          `Accept plan.md and its ${waveSummary(item).total} waves, and pick the first ones to implement — spends tokens`,
          "advance",
          "approve-plan"
        );
        add(
          "✎ Request changes…",
          "",
          () => requestChanges("plan"),
          "Say what should change in your own words — your note becomes the next round's instructions, and the current plan is frozen as a version first",
          "advance",
          "request-changes"
        );
        abandon();
        break;
      }
      add(
        "✓ Approve plan → implement",
        reviewPending ? "" : "primary",
        async () => {
          if (!(await uiConfirm("Approve this plan and move to implementation?", "Approve")))
            return;
          if (!(await wfTransition(item, root, "implementing"))) return;
          const go = await uiChoice({
            message: "Launch the implementation agent now?",
            choices: [{ label: "Launch agent", value: "go", primary: true }],
          });
          const fresh = wfItem(item.project, item.slug) || item;
          if (go !== "go") return;
          const agent = await pickWfAgent(fresh, "implement");
          if (agent === null) return;
          const it = await wfOfferTeam(fresh);
          if (it) launchWfAgent(it, "implement", root, null, { agent });
        },
        "Accept plan.md as written — the item moves to implementation (you choose whether to launch the agent right away)",
        "advance",
        "approve-plan"
      );
      add(
        "✎ Request changes…",
        "",
        () => requestChanges("plan"),
        "Say what should change in your own words — your note becomes the next round's instructions, and the current plan is frozen as a version first",
        "advance",
        "request-changes"
      );
      abandon();
      break;

    case "changes-requested":
      // A review-only item reaches this state without any agent having run
      // yet, so "relaunch" would be a lie on its first round.
      add(
        item.meta.sessionId ? "▶ Relaunch agent" : "▶ Launch agent",
        "primary",
        // The phase the request-changes call queued. This status says a round
        // is waiting without saying which artifact it is about, so it is read,
        // not derived — `revise` for an item that predates the field, which is
        // what it would have been launched on anyway.
        () => launchWfAgent(item, recordedPhase(item.meta, "revise"), root),
        "Spend tokens: launch the agent to apply the requested changes — it reads your latest note and every open annotation",
        "advance",
        "launch-round"
      );
      // Multi-repo items keep their PRs relevant mid-round (the fix round
      // pushes to them) — keep them one click away while composing.
      openPrsButton();
      abandon();
      break;

    case "diff-review": {
      // Approval at diff-review means one thing: the human is satisfied with
      // the diff. What happens *next* is their choice, so a draft PR is never a
      // precondition — it used to be, and for anyone who merges straight to
      // their default branch that made the only primary action a dead end.
      //
      // `→ done` is therefore always offered. The PR path stays primary only
      // when clash already knows about a PR (the item is evidently in a PR
      // flow); otherwise it is an opt-in secondary.
      const openWarning = () =>
        item.openAnnotations > 0
          ? ` ${item.openAnnotations} comment${item.openAnnotations > 1 ? "s are" : " is"} still open.`
          : "";
      const hasPr = !!(item.meta.pr && item.meta.pr.url);

      applyReviewButton();
      waveButtons();

      const approveDone = () =>
        add(
          "✓ Approve → done",
          hasPr || reviewPending ? "" : "primary",
          async () => {
            if (
              !(await uiConfirm(`Approve this diff and close the item?${openWarning()}`, "Approve"))
            )
              return;
            wfTransition(item, root, "done");
          },
          "Accept the diff as it stands and close the item — no PR required",
          "advance",
          "approve-done"
        );

      if (hasPr) {
        // Review-only items track a PR clash doesn't own, so there is no
        // draft-PR ceremony to advance into — only the full pipeline has one.
        if (!wfIsReviewOnly(item)) {
          add(
            "✓ Approve → PR draft",
            reviewPending ? "" : "primary",
            async () => {
              if (!(await uiConfirm(`Approve these changes?${openWarning()}`, "Approve"))) return;
              wfTransition(item, root, "pr-draft");
            },
            "Accept the diff and move to the PR stage — the draft PR becomes the thing under validation",
            "advance",
            "approve-pr-draft"
          );
        }
        approveDone();
      } else {
        approveDone();
        // Two ways to open the PR, because the description has two honest price
        // points: clash can transcribe plan.md for free and instantly, or a
        // Claude Code session can read the actual diff and write a real one.
        // Whether that is worth tokens is the human's call, not a default.
        add("Create draft PR…", "", async () => {
          // A workspace item's PRs are in several repositories: its agent
          // opens each from that repository's worktree.
          if (item.repos && item.repos.length) {
            if (
              await uiConfirm(
                "This item spans repositories, so its agent opens the PRs — one per repository (and per wave). It spends tokens. Start it?",
                "Start the agent"
              )
            )
              await launchWfAgent(item, "pr", root);
            return;
          }
          const how = await uiChoice({
            message: "Open a draft PR for this branch?",
            detail:
              "clash writes the description from this item's plan — free and instant. " +
              "The workflow agent reads the real diff and writes a proper one, in the repo's " +
              "PR conventions — spends tokens.",
            choices: [
              { label: "Open it now (from the plan)", value: "now", primary: true },
              { label: "Let the agent write it", value: "agent" },
            ],
          });
          if (!how) return;

          if (how === "agent") {
            // Same launcher as every other phase, so the session is registered,
            // named and status-stamped identically.
            await launchWfAgent(item, "pr", root);
            return;
          }
          const createNow = async (it) => {
            await invoke("workflow_create_pr", {
              project: it.project,
              slug: it.slug,
              title: null,
              body: null,
            });
            flashToast("Draft PR created");
            await refreshWorkflows();
            buildWorkflowView(root, it.project, it.slug);
          };
          try {
            await createNow(item);
          } catch (e) {
            if (await wfStackRecovery(item, e, createNow)) return;
            uiAlert(wfGhHint(e) || `Create PR failed: ${e}`);
          }
        }, "Open a draft PR for this branch — from the plan (free, instant) or written by the workflow agent (reads the real diff, spends tokens); you pick next",
        "advance", "create-pr");
      }
      openPrsButton();
      add(
        "✎ Request changes…",
        "",
        (ev) => requestChanges("diff", wfActPrefill(ev)),
        "Open the change-request composer — your note + the open annotations become the next fix round, and this iteration's diff is frozen into history first",
        "advance",
        "request-changes"
      );
      postRoundButton();
      linkPrButton();
      abandon();
      break;
    }

    case "pr-draft": {
      applyReviewButton();
      waveButtons();
      const prs = itemPrs(item.meta, null, item.prNames);
      // The primary is already ready-for-review while the item still says
      // draft — flipped on GitHub, or opened non-draft by a PR skill. The poll
      // moves the item within a minute; until then this stage's only forward
      // action (flip a draft) has nothing to flip, and a Continue zone with
      // nothing in it reads as a dead end. So offer the move itself: a status
      // write, no PR change, no tokens.
      const primaryReady = primaryPrReady(prs);
      if (primaryReady) {
        add(
          "✓ PR is ready → PR ready",
          reviewPending ? "" : "primary",
          () => wfTransition(item, root, "pr-ready"),
          "The primary PR is already ready-for-review on GitHub — record that and move the item to PR READY. Nothing changes on the PR; no tokens.",
          "advance",
          "pr-is-ready"
        );
      }
      // Gated on having a *draft* to flip, not on having a primary: a
      // linked-only item's drafts are just as flippable, they simply cannot
      // move the item's status.
      const drafts = prActionCandidates(prs, "markReady");
      if (drafts.length) {
        add(
          `✓ Mark PR ready${prScopeSuffix(prs, "markReady")}`,
          reviewPending || primaryReady ? "" : "primary",
          () => wfMarkPrReady(item, root),
          drafts.length > 1
            ? `Flip drafts to ready-for-review on GitHub — the validation step. This item tracks ${drafts.length} drafts across repositories, so the click asks which of them go up: any subset, or all. Only the primary moves this item to PR READY.`
            : `Flip PR ${drafts[0].number ? `#${drafts[0].number}` : drafts[0].url} from draft to ready-for-review on GitHub — the validation step`,
          "advance",
          "mark-ready"
        );
      }
      if (!wfHasPr(item)) {
        add(
          "Attach PR by URL…",
          drafts.length || primaryReady ? "" : "primary",
          async () => {
            const url = await uiPrompt("GitHub PR URL");
            if (!url || !url.trim()) return;
            try {
              await invoke("attach_workflow_pr", {
                project: item.project,
                slug: item.slug,
                url: url.trim(),
              });
              await refreshWorkflows();
              buildWorkflowView(root, item.project, item.slug);
            } catch (e) {
              uiAlert(`Attach failed: ${e}`);
            }
          },
          "Link an existing GitHub pull request to this item — clash then tracks its state and comments",
          "advance",
          "attach-pr"
        );
      }
      openPrsButton();
      // `pr-draft → done` has always been a legal move; the bar just never
      // offered it, so a PR that landed some other way (squashed by hand,
      // superseded, merged in a repo clash cannot poll) left the item with no
      // way to close. Secondary, like at PR READY: merging is the normal exit.
      add(
        "✓ Mark done",
        "",
        async () => {
          if (!(await uiConfirm("Mark this workflow item as done?", "Done"))) return;
          wfTransition(item, root, "done");
        },
        "Close the item without going through PR READY — a merged PR closes it automatically on the next refresh",
        "advance",
        "mark-done"
      );
      // Review feedback keeps arriving once a PR exists (agent rounds, GitHub
      // review comments) — without this the findings were a dead end here.
      add(
        "✎ Request changes…",
        "",
        (ev) => requestChanges("diff", wfActPrefill(ev)),
        "Open the change-request composer — your note + the open annotations become the next fix round (the agent pushes, so the PR picks up the fixes)",
        "advance",
        "request-changes"
      );
      postRoundButton();
      linkPrButton();
      abandon();
      break;
    }

    case "pr-ready":
      applyReviewButton();
      waveButtons();
      openPrsButton(reviewPending || waveBarState(item) ? "" : "primary");
      add(
        "✓ Mark done",
        "",
        async () => {
          if (!(await uiConfirm("Mark this workflow item as done?", "Done"))) return;
          wfTransition(item, root, "done");
        },
        "Close the item — merged PRs close it automatically on the next refresh",
        "advance",
        "mark-done"
      );
      // Same rationale as pr-draft: a ready PR still gets review comments and
      // agent-round findings; both need a way to become the next fix round.
      add(
        "✎ Request changes…",
        "",
        (ev) => requestChanges("diff", wfActPrefill(ev)),
        "Open the change-request composer — your note + the open annotations become the next fix round (the agent pushes, so the PR picks up the fixes)",
        "advance",
        "request-changes"
      );
      postRoundButton();
      linkPrButton();
      abandon();
      break;

    case "done":
    case "abandoned":
      openPrsButton();
      add(
        "↩ Reopen at diff review",
        "",
        () => wfTransition(item, root, "diff-review"),
        "Bring the item back at the DIFF REVIEW stage — no agent, no tokens. Move to… reopens it at any other stage.",
        "item"
      );
      add(
        "🗑 Remove…",
        "",
        () => wfRemoveItem(item),
        "Delete this item for good — its files and history, and if you tick them its worktree, local branch and agent sessions. The remote branch and PRs stay.",
        "item",
        "remove"
      );
      break;
  }

  // Sharing is stage-independent: a plan is shareable before any code
  // exists, a done item is shareable as a record. Always in the Item zone.
  add(
    "↗ Share…",
    "",
    () => wfShareDialog(item),
    "Compose a share document from this item — copy it, save it as .md/.html, or send it to Slack/Discord. The preview shows exactly what leaves the machine.",
    "item"
  );

  // Outside the switch on purpose: which checks a stage allows is one rule
  // (availablePasses), not a case per stage — per-case calls once left the
  // explanations missing from five of them.
  explainRunning();
  checkButtons();

  // Any agent working on this item — executor, reviewer, explainer — can be
  // stopped here and kept resumable. Without it the only stop was Kill, which
  // unregisters the session the item still records.
  {
    const live = wfLiveAgents(item);
    if (live.length) {
      add(
        live.length > 1 ? `■ Stop agents (${live.length})` : "■ Stop agent",
        "",
        () => wfStopAgents(item, root),
        "Stop this item's running agent — the item stays where it is and the conversation is kept, so Resume picks it up later",
        "step"
      );
    }
  }

  // Any stage, from any stage: one rule (wfAllMoveTargets), outside the
  // switch, so no stage is a one-way street.
  {
    const working = ["planning", "implementing", "reviewing"].includes(st);
    if (wfAllMoveTargetsOf(item).length) {
      add(
        "↩ Move to…",
        "",
        () => wfMoveBack(item, root),
        `${working ? "Stop the agent (its conversation is kept) and move" : "Move"} this item to any other stage — back, forward, done or abandoned. Nothing is deleted or rewritten; no tokens.`,
        "item"
      );
    }
  }

  // Talking about an item is not a change request: a question ("why this
  // order?", "what is left in w2?") gets a session with the item's context
  // that answers rather than acts. Every stage, finished items included.
  add(
    "💬 Discuss…",
    "",
    () => wfDiscuss(item),
    "Open a conversation about this item — an agent with its plan, reviews, waves and PRs in context. It changes nothing unless you ask; decisions go back through Request changes.",
    "step",
    "discuss"
  );
  add(
    "◉ Keepers…",
    "",
    () => wfKeepersFlow(item),
    "Ask a keeper about this item, or have one watch it — woken when an agent hands it back, its CI fails, new PR threads or decisions arrive. A keeper never moves or approves it.",
    "step",
    "keepers"
  );

  // A zone with no buttons would render as a floating caption.

  for (const { group, btns } of Object.values(zones)) {
    if (!btns.childNodes.length) group.remove();
  }

  const step = wfRenderNextStep(bar, item);
  wfRenderJevStrip(bar, item);
  wfRenderQueueStrip(bar, item);
  wfRenderMove(bar, item);
  return step;
}

/// What the item waits for before it starts, and the cards its agent keeps
/// on its own task board — each a line of the bar, absent when empty.
function wfRenderQueueStrip(bar, item) {
  const line = queueLine(item, state.wfAssist);
  if (line) {
    const strip = keeperEl("div", `wf-queue-strip t-${line.tone}`);
    strip.append(keeperEl("span", "wf-actions-caption", line.tone === "blocked" ? "Blocked" : "Queue"), keeperEl("span", "wf-next-why", line.text));
    bar.appendChild(strip);
  }
  const cards = item.board || [];
  if (!cards.length) return;
  const strip = keeperEl("div", "wf-queue-strip");
  const done = cards.filter((c) => c.status === "done").length;
  strip.appendChild(keeperEl("span", "wf-actions-caption", `Agent's board · ${done}/${cards.length}`));
  const chips = keeperEl("span", "wf-next-chips");
  for (const c of cards) {
    const chip = keeperEl("span", `wf-board-card s-${c.status}`, c.title || c.id);
    chip.title = [c.status, c.assignee, c.id].filter(Boolean).join(" · ");
    chips.appendChild(chip);
  }
  strip.appendChild(chips);
  bar.appendChild(strip);
}

/// The card's top band: whose move the item is on — how long it has waited
/// on you, or which of its agents works it and the step it is on.
function wfRenderMove(bar, item) {
  const m = wfMoveLine(item);
  bar.classList.remove("move-you", "move-them", "move-rest");
  bar.classList.add(`move-${m.move}`);
  if (m.move === "you") bar.style.setProperty("--heat", String(heatOf(m.since)));
  else bar.style.removeProperty("--heat");
  const band = document.createElement("div");
  band.className = `wf-move move-${m.move}`;
  const label = document.createElement("span");
  label.className = "wf-move-label";
  label.textContent = m.label;
  const say = document.createElement("span");
  say.className = "wf-move-say";
  say.textContent = m.say;
  band.append(label, say);
  const agent = m.move === "them" ? itemWorkingAgent(`${item.project}/${item.slug}`) : null;
  if (agent) {
    const who = document.createElement("button");
    who.type = "button";
    who.className = "wf-move-agent";
    who.title = "Open the agent's session";
    who.onclick = () => openSession(agent.id, displayName(agent));
    const name = document.createElement("b");
    name.textContent = displayName(agent);
    const live = document.createElement("span");
    live.className = "wf-move-live";
    live.dataset.live = agent.id;
    live.textContent = liveStepOf(agent.id);
    who.append(name, live);
    band.appendChild(who);
  }
  const waited = m.since ? shortAgo(m.since) : "";
  if (waited) {
    const ago = document.createElement("span");
    ago.className = "wf-move-ago";
    ago.textContent = waited === "now" ? "just now" : `waits ${waited}`;
    band.appendChild(ago);
  }
  bar.prepend(band);
}

/// Items whose 🧭 Jev details are unfolded under the strip (`<project>/<slug>`).
const wfJevOpen = new Set();

/// The 🧭 Jev strip under the next-step card: what Jev thinks, a chip per
/// answer (sure ones solid), and its details unfolded on demand. Shown with
/// a run in flight or assist off too: it is advice to read, not a step.
function wfRenderJevStrip(bar, item) {
  const view = jevView(item, { pending: pendingReviewRound(item) });
  if (!view) return;
  const key = `${item.project}/${item.slug}`;
  const strip = document.createElement("div");
  strip.className = "wf-jev-strip";
  const cap = document.createElement("span");
  cap.className = "wf-actions-caption";
  cap.textContent = "🧭 Jev";
  cap.title = `TypeSafe's decision model. Only answers at or past ${Math.round(view.threshold * 100)}% act on anything; the rest are shown dimmed.`;
  const chips = document.createElement("span");
  chips.className = "wf-next-chips";
  for (const c of jevStrip(view)) {
    const chip = document.createElement("span");
    chip.className = `wf-chip wf-jev${c.sure ? "" : " unsure"}`;
    chip.textContent = c.text;
    chip.title = c.title;
    chips.appendChild(chip);
  }
  const ago = document.createElement("span");
  ago.className = "wf-jev-ago";
  ago.textContent = view.askedAt ? agoWords(view.askedAt) : "";
  const more = document.createElement("button");
  more.className = "wf-jev-more";
  const decisionsBtn = bar.querySelector('button[data-act="decisions"]');
  const panel = wfJevRowsEl(view, decisionsBtn ? () => decisionsBtn.click() : null);
  const paint = () => {
    const open = wfJevOpen.has(key);
    more.textContent = open ? "Details ▴" : "Details ▾";
    more.setAttribute("aria-expanded", String(open));
    panel.classList.toggle("hidden", !open);
  };
  more.onclick = () => {
    if (wfJevOpen.has(key)) wfJevOpen.delete(key);
    else wfJevOpen.add(key);
    paint();
  };
  paint();
  strip.append(cap, chips, ago, more);
  const next = bar.querySelector(":scope > .wf-next");
  if (next) next.after(strip, panel);
  else bar.prepend(strip, panel);
}

/// Jev's answers as rows: what it was asked, its answer and how sure, what
/// that does — the strip's details and the rail's card. `openDecisions`
/// (or null) is what the decisions row's link does.
function wfJevRowsEl(view, openDecisions) {
  const box = document.createElement("div");
  box.className = "wf-jev-rows";
  for (const r of view.rows) {
    const row = document.createElement("div");
    row.className = `wf-jev-row${r.sure ? "" : " unsure"}`;
    const head = document.createElement("div");
    head.className = "wf-jev-row-head";
    head.innerHTML =
      `<span class="wf-jev-q">${escapeHtml(r.title)}</span>` +
      `<b>${escapeHtml(r.value)}</b>` +
      (r.pct ? `<span class="wf-jev-p">${escapeHtml(r.pct)}</span>` : "");
    if (typeof r.p === "number") {
      const bar2 = document.createElement("span");
      bar2.className = "wf-jev-bar";
      bar2.setAttribute("style", `--p: ${Math.round(r.p * 100)}%`);
      head.appendChild(bar2);
    }
    const detail = document.createElement("div");
    detail.className = "wf-jev-detail";
    detail.textContent =
      r.detail + (r.others && r.others.length ? ` · then ${r.others.map((o) => `${o.value} ${o.pct}`).join(", ")}` : "");
    row.append(head, detail);
    if (r.items) {
      const list = document.createElement("ul");
      list.className = "wf-jev-items";
      for (const d of r.items) {
        const li = document.createElement("li");
        li.className = d.sure ? "" : "unsure";
        li.innerHTML = `<b>${escapeHtml(d.id)}</b> ${escapeHtml(d.key)}) ${escapeHtml(d.text)} <span class="wf-jev-p">${escapeHtml(d.pct)}</span>`;
        list.appendChild(li);
      }
      row.appendChild(list);
      if (openDecisions) {
        const go = document.createElement("button");
        go.className = "wf-rail-link";
        go.textContent = "Open decisions →";
        go.onclick = openDecisions;
        row.appendChild(go);
      }
    }
    box.appendChild(row);
  }
  return box;
}
